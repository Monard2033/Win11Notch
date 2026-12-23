use std::mem::size_of;
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_LCONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
};

const GUID_LEN: usize = 16;
const MAX_REG_BINARY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualDesktopInfo {
    pub count: usize,
    pub current_index: usize,
}

/// Pure parser for Windows 11 `VirtualDesktopIDs` (concatenated 16-byte GUIDs)
/// and `CurrentVirtualDesktop` (16-byte GUID).
/// Always guarantees `count >= 1` and `current_index < count`.
pub fn parse_desktop_info(ids_bytes: &[u8], current_bytes: &[u8]) -> VirtualDesktopInfo {
    let count = (ids_bytes.len() / GUID_LEN).max(1);
    let current_index = if ids_bytes.len() >= GUID_LEN && current_bytes.len() >= GUID_LEN {
        let target = &current_bytes[..GUID_LEN];
        ids_bytes
            .chunks_exact(GUID_LEN)
            .position(|chunk| chunk == target)
            .unwrap_or(0)
            .min(count - 1)
    } else {
        0
    };

    VirtualDesktopInfo {
        count,
        current_index,
    }
}

/// Query current Windows 11 Virtual Desktop count and 0-based active index from HKCU registry.
/// Safe and crash-proof across Windows 11 22H2 / 23H2 / 24H2 / 25H2 (no undocumented COM vtables).
pub fn current_info() -> VirtualDesktopInfo {
    let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return VirtualDesktopInfo {
                count: 1,
                current_index: 0,
            };
        }

        let ids = read_reg_binary(hkey, w!("VirtualDesktopIDs")).unwrap_or_default();
        let current = read_reg_binary(hkey, w!("CurrentVirtualDesktop")).unwrap_or_default();
        let _ = RegCloseKey(hkey);

        parse_desktop_info(&ids, &current)
    }
}

unsafe fn read_reg_binary(hkey: HKEY, value_name: PCWSTR) -> Option<Vec<u8>> {
    let mut val_type = REG_VALUE_TYPE(0);
    let mut data_len: u32 = 0;

    if RegQueryValueExW(
        hkey,
        value_name,
        None,
        Some(&mut val_type),
        None,
        Some(&mut data_len),
    )
    .is_err()
    {
        return None;
    }

    if val_type != REG_BINARY || data_len == 0 || (data_len as usize) > MAX_REG_BINARY_BYTES {
        return None;
    }

    let mut buf = vec![0u8; data_len as usize];
    if RegQueryValueExW(
        hkey,
        value_name,
        None,
        Some(&mut val_type),
        Some(buf.as_mut_ptr()),
        Some(&mut data_len),
    )
    .is_err()
    {
        return None;
    }
    buf.truncate(data_len as usize);
    Some(buf)
}

/// Switch directly to the 0-based virtual desktop index `target_idx`.
pub fn switch_to_index(target_idx: usize) {
    let info = current_info();
    let clamped = target_idx.min(info.count.saturating_sub(1));
    let delta = clamped as isize - info.current_index as isize;
    step_desktop(delta as i32);
}

/// Step relative to the current virtual desktop (`+1` next, `-1` previous).
pub fn step_desktop(delta: i32) {
    if delta == 0 {
        return;
    }
    let steps = delta.unsigned_abs().min(32);
    let arrow = if delta > 0 { VK_RIGHT } else { VK_LEFT };

    for i in 0..steps {
        send_desktop_switch_chord(arrow);
        if i + 1 < steps {
            thread::sleep(Duration::from_millis(35));
        }
    }
}

fn send_desktop_switch_chord(arrow: VIRTUAL_KEY) {
    let keys: [(VIRTUAL_KEY, bool); 3] = [(VK_LCONTROL, false), (VK_LWIN, true), (arrow, true)];

    let mut inputs = Vec::with_capacity(keys.len() * 2);
    for &(vk, extended) in &keys {
        let mut flags = Default::default();
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
    }
    for &(vk, extended) in keys.iter().rev() {
        let mut flags = KEYEVENTF_KEYUP;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
    }

    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_guids_and_active_index() {
        let g0 = [0x01u8; 16];
        let g1 = [0x02u8; 16];
        let g2 = [0x03u8; 16];

        let mut ids = Vec::new();
        ids.extend_from_slice(&g0);
        ids.extend_from_slice(&g1);
        ids.extend_from_slice(&g2);

        assert_eq!(
            parse_desktop_info(&ids, &g0),
            VirtualDesktopInfo {
                count: 3,
                current_index: 0,
            }
        );
        assert_eq!(
            parse_desktop_info(&ids, &g1),
            VirtualDesktopInfo {
                count: 3,
                current_index: 1,
            }
        );
        assert_eq!(
            parse_desktop_info(&ids, &g2),
            VirtualDesktopInfo {
                count: 3,
                current_index: 2,
            }
        );
    }

    #[test]
    fn handles_empty_unknown_or_truncated_bytes_safely() {
        assert_eq!(
            parse_desktop_info(&[], &[]),
            VirtualDesktopInfo {
                count: 1,
                current_index: 0,
            }
        );

        let mut ids = Vec::new();
        ids.extend_from_slice(&[0xAAu8; 16]);
        ids.extend_from_slice(&[0xBBu8; 16]);
        ids.extend_from_slice(&[0xCCu8; 5]); // trailing partial bytes ignored

        let unknown = [0xFFu8; 16];
        assert_eq!(
            parse_desktop_info(&ids, &unknown),
            VirtualDesktopInfo {
                count: 2,
                current_index: 0,
            }
        );

        let short_cur = [0xBBu8; 8];
        assert_eq!(
            parse_desktop_info(&ids, &short_cur),
            VirtualDesktopInfo {
                count: 2,
                current_index: 0,
            }
        );
    }
}
