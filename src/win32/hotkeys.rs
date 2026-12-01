use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT,
    VK_SPACE,
};

use crate::config::TaskbarPosition;

/// `Alt+Space` — Toggle Dynamic Island expanded/collapsed state.
pub const HOTKEY_TOGGLE_ISLAND: i32 = 1;
/// `Alt+Shift+T` — Cycle taskbar dock position (Top -> Detached -> Bottom -> Left -> Right).
pub const HOTKEY_CYCLE_TASKBAR: i32 = 2;
/// `Alt+Shift+S` — Open Settings window.
pub const HOTKEY_OPEN_SETTINGS: i32 = 3;
/// `Alt+Shift+C` — Activate screen Color Picker tool.
pub const HOTKEY_COLOR_PICKER: i32 = 4;
/// `Alt+Shift+X` — Activate Snip / Screenshot tool.
pub const HOTKEY_SNIP: i32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleIsland,
    CycleTaskbar,
    OpenSettings,
    ColorPicker,
    Snip,
}

impl HotkeyAction {
    /// Map a `WM_HOTKEY` `wparam` ID to a typed `HotkeyAction`.
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            HOTKEY_TOGGLE_ISLAND => Some(Self::ToggleIsland),
            HOTKEY_CYCLE_TASKBAR => Some(Self::CycleTaskbar),
            HOTKEY_OPEN_SETTINGS => Some(Self::OpenSettings),
            HOTKEY_COLOR_PICKER => Some(Self::ColorPicker),
            HOTKEY_SNIP => Some(Self::Snip),
            _ => None,
        }
    }
}

/// Cycle taskbar position in the canonical shortcut order:
/// `Top -> Detached -> Bottom -> Left -> Right -> Top`.
pub fn cycle_taskbar_position(pos: TaskbarPosition) -> TaskbarPosition {
    match pos {
        TaskbarPosition::Top => TaskbarPosition::Detached,
        TaskbarPosition::Detached => TaskbarPosition::Bottom,
        TaskbarPosition::Bottom => TaskbarPosition::Left,
        TaskbarPosition::Left => TaskbarPosition::Right,
        TaskbarPosition::Right => TaskbarPosition::Top,
    }
}

struct HotkeySpec {
    id: i32,
    modifiers: HOT_KEY_MODIFIERS,
    vk: u32,
}

const HOTKEY_SPECS: &[HotkeySpec] = &[
    HotkeySpec {
        id: HOTKEY_TOGGLE_ISLAND,
        modifiers: HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0),
        vk: VK_SPACE.0 as u32,
    },
    HotkeySpec {
        id: HOTKEY_CYCLE_TASKBAR,
        modifiers: HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
        vk: b'T' as u32,
    },
    HotkeySpec {
        id: HOTKEY_OPEN_SETTINGS,
        modifiers: HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
        vk: b'S' as u32,
    },
    HotkeySpec {
        id: HOTKEY_COLOR_PICKER,
        modifiers: HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
        vk: b'C' as u32,
    },
    HotkeySpec {
        id: HOTKEY_SNIP,
        modifiers: HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
        vk: b'X' as u32,
    },
];

/// RAII guard that registers NotchMonard's global hotkeys on `hwnd` and automatically
/// unregisters all successfully registered hotkeys on drop.
pub struct HotkeyGuard {
    hwnd: HWND,
    registered_ids: Vec<i32>,
}

impl HotkeyGuard {
    /// Register all NotchMonard global hotkeys on the given window.
    /// Individual failures (e.g. conflict with another app) are skipped gracefully.
    pub fn register(hwnd: HWND) -> Self {
        let mut registered_ids = Vec::with_capacity(HOTKEY_SPECS.len());
        if !hwnd.0.is_null() {
            unsafe {
                for spec in HOTKEY_SPECS {
                    if RegisterHotKey(hwnd, spec.id, spec.modifiers, spec.vk).is_ok() {
                        registered_ids.push(spec.id);
                    }
                }
            }
        }
        Self {
            hwnd,
            registered_ids,
        }
    }

    /// Return the slice of hotkey IDs that were successfully registered.
    pub fn registered_ids(&self) -> &[i32] {
        &self.registered_ids
    }

    /// Explicitly unregister all hotkeys held by this guard.
    pub fn unregister_all(&mut self) {
        if self.hwnd.0.is_null() {
            self.registered_ids.clear();
            return;
        }
        unsafe {
            for &id in &self.registered_ids {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        self.registered_ids.clear();
    }
}

impl Drop for HotkeyGuard {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

/// Register all NotchMonard global hotkeys directly without an RAII guard.
pub fn register_hotkeys(hwnd: HWND) -> Vec<i32> {
    let mut ids = Vec::with_capacity(HOTKEY_SPECS.len());
    if hwnd.0.is_null() {
        return ids;
    }
    unsafe {
        for spec in HOTKEY_SPECS {
            if RegisterHotKey(hwnd, spec.id, spec.modifiers, spec.vk).is_ok() {
                ids.push(spec.id);
            }
        }
    }
    ids
}

/// Unregister all NotchMonard global hotkeys from `hwnd`.
pub fn unregister_hotkeys(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        for spec in HOTKEY_SPECS {
            let _ = UnregisterHotKey(hwnd, spec.id);
        }
    }
}
