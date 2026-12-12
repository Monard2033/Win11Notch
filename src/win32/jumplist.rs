//! Read an app's Jump List (the native taskbar's right-click menu) from
//! `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\*.customDestinations-ms`.
//!
//! The native taskbar is disabled while NotchMonard replaces it, so it cannot
//! show jump lists itself; these files hold what an app published through
//! `ICustomDestinationList`: its Tasks ("New window", "New private window")
//! and custom categories (Brave/Chrome "Recently closed", "Most visited").
//!
//! File layout (version 2): header `u32 version, u32 category_count, u32`;
//! per category a `u32` type — 0 = custom (`u16` name length, UTF-16 name,
//! `u32` entry count, entries), 1 = known Frequent/Recent (`u32` id, no
//! entries), 2 = Tasks (`u32` entry count, entries) — and a `0xBABFFBAB`
//! footer. Each entry is a 16-byte CLSID followed by that object's
//! `IPersistStream` data (a shell link or shell item), so the objects
//! themselves are loaded through COM and the stream position says where the
//! next entry starts.

use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistStream, IStream,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STREAM_SEEK_CUR,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    IShellItem, IShellLinkW, SHCreateMemStream, SHLoadIndirectString, ShellExecuteW, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const FOOTER: u32 = 0xBABF_FBAB;
const MAX_ITEMS_PER_CATEGORY: usize = 10;

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
const PKEY_APPUSERMODEL_IS_DEST_LIST_SEPARATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 6,
};

/// One jump list entry.
#[derive(Debug, Clone)]
pub struct JumpItem {
    pub title: String,
    pub path: String,
    pub args: String,
    pub workdir: String,
}

/// A titled group of entries ("Tasks", "Recently closed", ...).
#[derive(Debug, Clone)]
pub struct JumpCategory {
    pub name: String,
    pub items: Vec<JumpItem>,
}

impl JumpItem {
    /// Run the entry the way the shell would.
    pub fn launch(&self) {
        let file: Vec<u16> = self.path.encode_utf16().chain(std::iter::once(0)).collect();
        let args: Vec<u16> = self.args.encode_utf16().chain(std::iter::once(0)).collect();
        let dir: Vec<u16> = self.workdir.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                None,
                windows::core::w!("open"),
                PCWSTR(file.as_ptr()),
                if self.args.is_empty() { PCWSTR::null() } else { PCWSTR(args.as_ptr()) },
                if self.workdir.is_empty() { PCWSTR::null() } else { PCWSTR(dir.as_ptr()) },
                SW_SHOWNORMAL,
            );
        }
    }
}

fn custom_destinations_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(Path::new(&appdata).join(r"Microsoft\Windows\Recent\CustomDestinations"))
}

fn file_name_lower(p: &str) -> String {
    Path::new(p.trim_matches('"'))
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Jump list categories published by the app whose executable is `exe_path`.
/// The file is picked by which one's entries launch that executable (the
/// file name is a hash of the app's AppUserModelID, which desktop apps often
/// leave implicit).
pub fn jump_list_for_exe(exe_path: &str) -> Vec<JumpCategory> {
    let exe_name = file_name_lower(exe_path);
    if exe_name.is_empty() {
        return Vec::new();
    }
    let Some(dir) = custom_destinations_dir() else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let _com = ComGuard::new();
    let mut best: Option<(usize, std::time::SystemTime, Vec<JumpCategory>)> = None;
    for entry in read.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("customDestinations-ms"))
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let cats = parse(&bytes);
        let hits = cats
            .iter()
            .flat_map(|c| c.items.iter())
            .filter(|i| file_name_lower(&i.path) == exe_name)
            .count();
        if hits == 0 {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let better = match &best {
            None => true,
            Some((h, t, _)) => hits > *h || (hits == *h && mtime > *t),
        };
        if better {
            best = Some((hits, mtime, cats));
        }
    }
    best.map(|(_, _, c)| c).unwrap_or_default()
}

struct ComGuard(bool);
impl ComGuard {
    fn new() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u16(&mut self) -> Option<u16> {
        let b = self.data.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn utf16(&mut self, chars: usize) -> Option<String> {
        let b = self.data.get(self.pos..self.pos + chars * 2)?;
        self.pos += chars * 2;
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(String::from_utf16_lossy(&w))
    }
    fn guid(&mut self) -> Option<GUID> {
        let b = self.data.get(self.pos..self.pos + 16)?;
        self.pos += 16;
        let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let d2 = u16::from_le_bytes([b[4], b[5]]);
        let d3 = u16::from_le_bytes([b[6], b[7]]);
        let mut d4 = [0u8; 8];
        d4.copy_from_slice(&b[8..16]);
        Some(GUID::from_values(d1, d2, d3, d4))
    }
}

/// Parse a `.customDestinations-ms` file. Stops at the first malformed part
/// and returns what was read up to there.
pub fn parse(data: &[u8]) -> Vec<JumpCategory> {
    let mut out = Vec::new();
    let mut r = Reader { data, pos: 0 };
    let (Some(_version), Some(count), Some(_)) = (r.u32(), r.u32(), r.u32()) else {
        return out;
    };
    for _ in 0..count.min(64) {
        let Some(kind) = r.u32() else { break };
        let (name, entries) = match kind {
            0 => {
                let Some(len) = r.u16() else { break };
                let Some(name) = r.utf16(len as usize) else { break };
                let Some(n) = r.u32() else { break };
                (name, n)
            }
            1 => {
                // Known category (Frequent / Recent): content lives elsewhere.
                if r.u32().is_none() {
                    break;
                }
                if r.u32() != Some(FOOTER) {
                    break;
                }
                continue;
            }
            2 => {
                let Some(n) = r.u32() else { break };
                ("Tasks".to_string(), n)
            }
            _ => break,
        };
        let mut items = Vec::new();
        let mut ok = true;
        for _ in 0..entries.min(256) {
            match read_entry(&mut r) {
                Some(Some(item)) => {
                    if items.len() < MAX_ITEMS_PER_CATEGORY {
                        items.push(item);
                    }
                }
                Some(None) => {} // separator / unusable entry
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !items.is_empty() {
            out.push(JumpCategory { name, items });
        }
        if !ok || r.u32() != Some(FOOTER) {
            break;
        }
    }
    out
}

/// `None` = cannot continue parsing; `Some(None)` = entry skipped.
fn read_entry(r: &mut Reader<'_>) -> Option<Option<JumpItem>> {
    let clsid = r.guid()?;
    let rest = r.data.get(r.pos..)?;
    unsafe {
        let stream: IStream = SHCreateMemStream(Some(rest))?;
        let obj: IPersistStream = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER).ok()?;
        obj.Load(&stream).ok()?;
        let mut consumed = 0u64;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut consumed)).ok()?;
        if consumed == 0 {
            return None;
        }
        r.pos += consumed as usize;
        Some(describe(&obj))
    }
}

unsafe fn describe(obj: &IPersistStream) -> Option<JumpItem> {
    if let Ok(store) = obj.cast::<IPropertyStore>() {
        if prop_string(&store, &PKEY_APPUSERMODEL_IS_DEST_LIST_SEPARATOR)
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "-1" || v == "1")
        {
            return None;
        }
    }
    if let Ok(link) = obj.cast::<IShellLinkW>() {
        let mut path = [0u16; 1024];
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), 0);
        let mut args = [0u16; 2048];
        let _ = link.GetArguments(&mut args);
        let mut dir = [0u16; 1024];
        let _ = link.GetWorkingDirectory(&mut dir);
        let path = wide_to_string(&path);
        let args = wide_to_string(&args);
        let mut title = obj
            .cast::<IPropertyStore>()
            .ok()
            .and_then(|s| prop_string(&s, &PKEY_TITLE))
            .unwrap_or_default();
        if title.is_empty() {
            let mut desc = [0u16; 512];
            let _ = link.GetDescription(&mut desc);
            title = wide_to_string(&desc);
        }
        let title = resolve_indirect(&title);
        let title = if title.is_empty() {
            Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            title
        };
        if path.is_empty() && args.is_empty() {
            return None;
        }
        return Some(JumpItem {
            title,
            path,
            args,
            workdir: wide_to_string(&dir),
        });
    }
    if let Ok(item) = obj.cast::<IShellItem>() {
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()
            .map(|p| take_pwstr(p))
            .unwrap_or_default();
        let title = item
            .GetDisplayName(SIGDN_NORMALDISPLAY)
            .ok()
            .map(|p| take_pwstr(p))
            .unwrap_or_default();
        if path.is_empty() {
            return None;
        }
        return Some(JumpItem {
            title,
            path,
            args: String::new(),
            workdir: String::new(),
        });
    }
    None
}

unsafe fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let mut v = store.GetValue(key).ok()?;
    let s = PropVariantToStringAlloc(&v).ok().map(|p| take_pwstr(p));
    let _ = PropVariantClear(&mut v);
    s.filter(|s| !s.is_empty())
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
    s
}

fn wide_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Resolve `@C:\path\file.dll,-123` / `ms-resource:` titles to their text.
fn resolve_indirect(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let src: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = [0u16; 512];
    unsafe {
        if SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut out, None).is_ok() {
            return wide_to_string(&out);
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_garbage() {
        assert!(parse(&[]).is_empty());
        assert!(parse(&[2, 0, 0, 0, 1, 0, 0, 0]).is_empty());
    }

    /// Prints the jump list Windows keeps for an installed browser.
    #[test]
    #[ignore]
    fn live_jump_list() {
        for exe in [
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Users\Monard\AppData\Roaming\Telegram Desktop\Telegram.exe",
        ] {
            let cats = jump_list_for_exe(exe);
            eprintln!("== {exe}");
            for c in &cats {
                eprintln!("  [{}]", c.name);
                for i in &c.items {
                    eprintln!("    {} | {} {}", i.title, i.path, i.args);
                }
            }
        }
    }
}
