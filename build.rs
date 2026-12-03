use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits_bin) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort();
        if let Some(last) = candidates.pop() {
            return Some(last);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    println!("cargo:rerun-if-changed=assets/app_icon.rc");
    println!("cargo:rerun-if-changed=assets/app_icon_uiaccess.rc");
    println!("cargo:rerun-if-changed=assets/Win11Notch.uiaccess.manifest");
    println!("cargo:rerun-if-env-changed=WIN11NOTCH_UIACCESS");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    // Opt-in uiAccess="true" for code-signed builds installed in C:\Program Files\.
    // Unsigned portable builds keep uiAccess="false" because Windows blocks unsigned uiAccess binaries.
    let enable_uiaccess = env::var("CARGO_FEATURE_UIACCESS").is_ok()
        || env::var("WIN11NOTCH_UIACCESS").as_deref() == Ok("1");
    let rc_input = if enable_uiaccess {
        "assets/app_icon_uiaccess.rc"
    } else {
        "assets/app_icon.rc"
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let res_path = out_dir.join(if enable_uiaccess {
        "app_icon_uiaccess.res"
    } else {
        "app_icon.res"
    });

    let rc_exe = find_rc_exe().unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/I", "assets", "/fo"])
        .arg(&res_path)
        .arg(rc_input)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe exited with status {s}; exe icon skipped");
        }
        Err(e) => {
            println!("cargo:warning=Failed to invoke rc.exe ({e}); exe icon skipped");
        }
    }
}
