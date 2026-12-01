use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::state::{ScratchTab, ScratchpadState};

#[derive(Debug, Serialize, Deserialize)]
struct ScratchTabDto {
    title: String,
    content: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ScratchpadDto {
    tabs: Vec<ScratchTabDto>,
    active_tab: usize,
}

/// Path to `%APPDATA%\NotchMonard\scratchpad.json`.
pub fn scratchpad_path() -> PathBuf {
    AppConfig::config_dir().join("scratchpad.json")
}

/// Load scratchpad tabs from disk, falling back cleanly to defaults if missing or invalid.
pub fn load_scratchpad() -> ScratchpadState {
    let path = scratchpad_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(dto) = serde_json::from_str::<ScratchpadDto>(&raw) {
            if !dto.tabs.is_empty() {
                let tabs: Vec<ScratchTab> = dto
                    .tabs
                    .into_iter()
                    .take(12)
                    .map(|t| ScratchTab {
                        title: if t.title.trim().is_empty() {
                            "Note".to_string()
                        } else {
                            t.title
                        },
                        content: t.content,
                    })
                    .collect();
                let active_tab = dto.active_tab.min(tabs.len().saturating_sub(1));
                return ScratchpadState { tabs, active_tab };
            }
        }
    }
    ScratchpadState::default()
}

/// Atomically persist scratchpad tabs to `%APPDATA%\NotchMonard\scratchpad.json`.
pub fn save_scratchpad(pad: &ScratchpadState) -> Result<(), String> {
    let dir = AppConfig::config_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create scratchpad dir: {e}"))?;

    let dto = ScratchpadDto {
        tabs: pad
            .tabs
            .iter()
            .map(|t| ScratchTabDto {
                title: t.title.clone(),
                content: t.content.clone(),
            })
            .collect(),
        active_tab: pad.active_tab.min(pad.tabs.len().saturating_sub(1)),
    };

    let json = serde_json::to_string_pretty(&dto)
        .map_err(|e| format!("Failed to serialize scratchpad: {e}"))?;

    let path = scratchpad_path();
    let tmp_path = dir.join("scratchpad.json.tmp");
    fs::write(&tmp_path, json).map_err(|e| format!("Failed to write temp scratchpad: {e}"))?;

    if fs::rename(&tmp_path, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp_path, &path)
            .map_err(|e| format!("Failed to replace scratchpad file: {e}"))?;
    }
    Ok(())
}
