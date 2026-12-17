//! Global keyboard shortcuts on this PC, persisted locally and registered through Win32
//! `RegisterHotKey` on the resident UI thread so they work even when the WebView is closed.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::{current, end_recording, set_recording, start, update};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutKey {
    /// Windows virtual-key code (e.g. `0x4C` for `L`, `0x41` for `A`).
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl ShortcutKey {
    pub fn is_valid(self) -> bool {
        let has_primary = self.ctrl || self.alt || self.win;
        has_primary && vk_label(self.vk).is_some()
    }

    pub fn display(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        if self.win {
            parts.push("Win".to_owned());
        }
        parts.push(vk_label(self.vk).unwrap_or_else(|| format!("Key({:#X})", self.vk)));
        parts.join("+")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutPreferences {
    pub toggle_window: Option<ShortcutKey>,
    pub capture_screenshot: Option<ShortcutKey>,
}

impl Default for ShortcutPreferences {
    fn default() -> Self {
        Self {
            // Ctrl+Alt+L
            toggle_window: Some(ShortcutKey {
                vk: 0x4C,
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
            }),
            // Ctrl+Alt+A
            capture_screenshot: Some(ShortcutKey {
                vk: 0x41,
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
            }),
        }
    }
}

impl ShortcutPreferences {
    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("Could not read shortcut settings. {e}")),
        };
        let saved: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Could not read shortcut settings. {e}"))?;
        saved.validate()?;
        Ok(saved)
    }

    pub fn validate(self) -> Result<(), String> {
        if let Some(key) = self.toggle_window {
            if !key.is_valid() {
                return Err(format!("{} is not a valid shortcut.", key.display()));
            }
        }
        if let Some(key) = self.capture_screenshot {
            if !key.is_valid() {
                return Err(format!("{} is not a valid shortcut.", key.display()));
            }
        }
        if let (Some(a), Some(b)) = (self.toggle_window, self.capture_screenshot) {
            if a == b {
                return Err("Choose two different shortcuts.".into());
            }
        }
        Ok(())
    }

    pub fn save(self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec(&self).map_err(|e| e.to_string())?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, bytes)
            .and_then(|()| std::fs::rename(temp, path))
            .map_err(|e| format!("Could not save shortcut settings. {e}"))
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutState {
    pub preferences: ShortcutPreferences,
    pub toggle_error: Option<String>,
    pub capture_error: Option<String>,
}

pub fn vk_label(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some((vk as u8 as char).to_string()),
        0x70..=0x7B => Some(format!("F{}", vk - 0x6F)),
        0x20 => Some("Space".into()),
        0xBA => Some(";".into()),
        0xBB => Some("=".into()),
        0xBC => Some(",".into()),
        0xBD => Some("-".into()),
        0xBE => Some(".".into()),
        0xBF => Some("/".into()),
        0xC0 => Some("`".into()),
        0xDB => Some("[".into()),
        0xDC => Some("\\".into()),
        0xDD => Some("]".into()),
        0xDE => Some("'".into()),
        _ => None,
    }
}

#[cfg(not(windows))]
use std::sync::Mutex;
#[cfg(not(windows))]
static FALLBACK: Mutex<Option<(std::path::PathBuf, ShortcutPreferences)>> = Mutex::new(None);

#[cfg(not(windows))]
pub fn start(app: &tauri::AppHandle, dir: std::path::PathBuf) -> Result<(), String> {
    let path = dir.join("hotkeys.json");
    let prefs = ShortcutPreferences::read(&path).unwrap_or_else(|error| {
        crate::resident::problem(app, format!("{error} Using default shortcuts."));
        ShortcutPreferences::default()
    });
    *FALLBACK.lock().expect("hotkeys lock") = Some((path, prefs));
    Ok(())
}

#[cfg(not(windows))]
pub async fn current(_: &tauri::AppHandle) -> Result<ShortcutState, String> {
    let guard = FALLBACK.lock().expect("hotkeys lock");
    let preferences = guard.as_ref().map_or_else(ShortcutPreferences::default, |(_, p)| *p);
    Ok(ShortcutState { preferences, toggle_error: None, capture_error: None })
}

#[cfg(not(windows))]
pub async fn update(
    _: &tauri::AppHandle,
    next: ShortcutPreferences,
) -> Result<ShortcutState, String> {
    next.validate()?;
    let mut guard = FALLBACK.lock().expect("hotkeys lock");
    if let Some((path, prefs)) = guard.as_mut() {
        next.save(path)?;
        *prefs = next;
    }
    Ok(ShortcutState { preferences: next, toggle_error: None, capture_error: None })
}

#[cfg(not(windows))]
pub async fn set_recording(_: &tauri::AppHandle, _: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn end_recording(_: &tauri::AppHandle) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_validation_work() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hotkeys.json");
        let defaults = ShortcutPreferences::read(&path).unwrap();
        assert_eq!(defaults.toggle_window.unwrap().display(), "Ctrl+Alt+L");
        assert_eq!(defaults.capture_screenshot.unwrap().display(), "Ctrl+Alt+A");

        defaults.save(&path).unwrap();
        assert_eq!(ShortcutPreferences::read(&path).unwrap(), defaults);

        let same = ShortcutPreferences {
            toggle_window: defaults.toggle_window,
            capture_screenshot: defaults.toggle_window,
        };
        assert!(same.validate().is_err());

        let shift_only = ShortcutKey { vk: 0x41, ctrl: false, alt: false, shift: true, win: false };
        assert!(!shift_only.is_valid());
    }
}
