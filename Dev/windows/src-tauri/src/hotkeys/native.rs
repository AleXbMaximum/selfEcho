//! Resident Win32 `RegisterHotKey` host window living on Tauri's main thread.

use super::{ShortcutKey, ShortcutPreferences, ShortcutState};
use crate::resident;
use std::{
    cell::{Cell, OnceCell},
    path::PathBuf,
    ptr::{null, null_mut},
};
use tauri::AppHandle;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
                MOD_WIN,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, RegisterClassW, HWND_MESSAGE, WM_HOTKEY, WNDCLASSW,
            },
        },
    },
};

const ID_TOGGLE: i32 = 1;
const ID_CAPTURE: i32 = 2;

thread_local! {
    static HOST: OnceCell<HotKeyHost> = const { OnceCell::new() };
}

struct HotKeyHost {
    app: AppHandle,
    path: PathBuf,
    hwnd: HWND,
    prefs: Cell<ShortcutPreferences>,
    suspended: Cell<bool>,
    toggle_error: Cell<Option<&'static str>>,
    capture_error: Cell<Option<&'static str>>,
}

pub fn start(app: &AppHandle, dir: PathBuf) -> Result<(), String> {
    let path = dir.join("hotkeys.json");
    let prefs = ShortcutPreferences::read(&path).unwrap_or_else(|error| {
        resident::problem(app, format!("{error} Using default shortcuts."));
        ShortcutPreferences::default()
    });
    let hwnd = create_message_window()?;
    let host = HotKeyHost {
        app: app.clone(),
        path,
        hwnd,
        prefs: Cell::new(prefs),
        suspended: Cell::new(false),
        toggle_error: Cell::new(None),
        capture_error: Cell::new(None),
    };
    HOST.with(|slot| {
        slot.set(host).map_err(|_| "Global shortcuts are already initialized.")?;
        let host = slot.get().expect("just set");
        host.apply(prefs);
        let state = host.state();
        // Another app may hold a default (QQ takes Ctrl+Alt+A), and nothing else would say so.
        for error in [state.toggle_error, state.capture_error].into_iter().flatten() {
            resident::problem(app, format!("{error} Choose another shortcut in Settings."));
        }
        Ok(())
    })
}

pub async fn current(app: &AppHandle) -> Result<ShortcutState, String> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        HOST.with(|slot| {
            let result = slot
                .get()
                .ok_or_else(|| "Shortcuts are unavailable.".to_owned())
                .map(HotKeyHost::state);
            let _ = tx.try_send(result);
        });
    })
    .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("Could not read shortcuts.")?
}

pub async fn update(app: &AppHandle, next: ShortcutPreferences) -> Result<ShortcutState, String> {
    next.validate()?;
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        HOST.with(|slot| {
            let result = slot
                .get()
                .ok_or_else(|| "Shortcuts are unavailable.".to_owned())
                .and_then(|host| host.change(next));
            let _ = tx.try_send(result);
        });
    })
    .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("Could not update shortcuts.")?
}

/// For a window that closed and cannot end its recording itself.
pub fn end_recording(app: &AppHandle) -> Result<(), String> {
    app.run_on_main_thread(|| {
        HOST.with(|slot| {
            if let Some(host) = slot.get() {
                host.set_suspended(false);
            }
        });
    })
    .map_err(|e| format!("Could not turn the shortcuts back on. {e}"))
}

pub async fn set_recording(app: &AppHandle, recording: bool) -> Result<(), String> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        HOST.with(|slot| {
            if let Some(host) = slot.get() {
                host.set_suspended(recording);
            }
            let _ = tx.try_send(Ok(()));
        });
    })
    .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("Could not pause shortcuts.")?
}

impl HotKeyHost {
    fn state(&self) -> ShortcutState {
        let prefs = self.prefs.get();
        ShortcutState {
            preferences: prefs,
            toggle_error: self.format_error(prefs.toggle_window, self.toggle_error.get()),
            capture_error: self.format_error(prefs.capture_screenshot, self.capture_error.get()),
        }
    }

    fn format_error(&self, key: Option<ShortcutKey>, err: Option<&'static str>) -> Option<String> {
        let reason = err?;
        match key {
            Some(key) => Some(format!("Could not register {} {reason}", key.display())),
            None => Some(reason.to_owned()),
        }
    }

    fn set_suspended(&self, suspended: bool) {
        if self.suspended.get() == suspended {
            return;
        }
        self.suspended.set(suspended);
        if suspended {
            self.unregister_all();
        } else {
            self.apply(self.prefs.get());
        }
    }

    /// A change ends any recording, so a shortcut saved while the window still records is
    /// registered and checked now. A changed shortcut that cannot be registered keeps the old
    /// ones, and only this answer names its error; an unchanged one that fails is kept and stays
    /// reported, so it does not block changing the other.
    fn change(&self, next: ShortcutPreferences) -> Result<ShortcutState, String> {
        self.suspended.set(false);
        let old = self.prefs.get();
        let (toggle_err, capture_err) = self.apply(next);
        let refused = (next.toggle_window != old.toggle_window && toggle_err.is_some())
            || (next.capture_screenshot != old.capture_screenshot && capture_err.is_some());
        if refused {
            self.apply(old);
            return Ok(ShortcutState {
                preferences: old,
                toggle_error: self.format_error(next.toggle_window, toggle_err),
                capture_error: self.format_error(next.capture_screenshot, capture_err),
            });
        }
        if let Err(error) = next.save(&self.path) {
            self.apply(old);
            return Err(error);
        }
        self.prefs.set(next);
        Ok(self.state())
    }

    /// Registers `prefs` unless a window is recording a shortcut, and keeps their errors for
    /// `state`.
    fn apply(&self, prefs: ShortcutPreferences) -> (Option<&'static str>, Option<&'static str>) {
        self.unregister_all();
        if self.suspended.get() {
            return (None, None);
        }
        let toggle_err = prefs.toggle_window.and_then(|k| self.register(ID_TOGGLE, k));
        let capture_err = prefs.capture_screenshot.and_then(|k| self.register(ID_CAPTURE, k));
        self.toggle_error.set(toggle_err);
        self.capture_error.set(capture_err);
        (toggle_err, capture_err)
    }

    fn register(&self, id: i32, key: ShortcutKey) -> Option<&'static str> {
        let mut mods = MOD_NOREPEAT;
        if key.ctrl {
            mods |= MOD_CONTROL;
        }
        if key.alt {
            mods |= MOD_ALT;
        }
        if key.shift {
            mods |= MOD_SHIFT;
        }
        if key.win {
            mods |= MOD_WIN;
        }
        let ok = unsafe { RegisterHotKey(self.hwnd, id, mods, key.vk) };
        if ok != 0 {
            return None;
        }
        let code = std::io::Error::last_os_error().raw_os_error().unwrap_or_default() as u32;
        if code == ERROR_HOTKEY_ALREADY_REGISTERED {
            Some("because another app is using it.")
        } else {
            Some("with Windows.")
        }
    }

    fn unregister_all(&self) {
        unsafe {
            UnregisterHotKey(self.hwnd, ID_TOGGLE);
            UnregisterHotKey(self.hwnd, ID_CAPTURE);
        }
    }
}

fn create_message_window() -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = w!("selfEchoHotKeys");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class_name,
            w!("selfEcho HotKeys"),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(format!(
                "Could not initialize global shortcuts. {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(hwnd)
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_HOTKEY {
        let id = wparam as i32;
        HOST.with(|slot| {
            if let Some(host) = slot.get() {
                match id {
                    ID_TOGGLE => resident::toggle_window(&host.app),
                    ID_CAPTURE => crate::screenshot::start_capture(&host.app),
                    _ => {}
                }
            }
        });
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
