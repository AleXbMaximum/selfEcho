//! Both shortcuts live on Tauri's UI thread, independent of the chat WebView. When that
//! window closes a minimized native window takes its place on the taskbar.

use super::{
    settings::{Anchor, Area, Preferences, Side},
    Launchers,
};
use crate::resident;
use std::{
    cell::{Cell, OnceCell},
    path::PathBuf,
    ptr::{null, null_mut},
};
use tauri::{AppHandle, Manager};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

thread_local! {
    // Windows can reenter the window procedure synchronously during ShowWindow and ReleaseCapture.
    static DESKTOP: OnceCell<Desktop> = const { OnceCell::new() };
}

struct Desktop {
    app: AppHandle,
    path: PathBuf,
    prefs: Cell<Preferences>,
    taskbar: HWND,
    edge: HWND,
    press: Cell<Option<POINT>>,
    dragging: Cell<bool>,
    expanded: Cell<bool>,
    last_frame: Cell<Option<Area>>,
}

pub fn start(app: &AppHandle, dir: PathBuf, at_login: bool) -> Result<(), String> {
    let path = dir.join("launchers.json");
    let saved = Preferences::read(&path).unwrap_or_else(|error| {
        resident::problem(app, format!("{error} Using the taskbar until you choose again."));
        Preferences::default()
    });
    let desktop = Desktop {
        app: app.clone(),
        path,
        prefs: Cell::new(saved),
        taskbar: create(false)?,
        edge: create(true)?,
        press: Cell::new(None),
        dragging: Cell::new(false),
        expanded: Cell::new(false),
        last_frame: Cell::new(None),
    };
    DESKTOP.with(|slot| {
        slot.set(desktop).map_err(|_| "The shortcuts already exist.")?;
        let desktop = slot.get().expect("desktop just set");
        if saved.locations.edge {
            if let Err(error) = desktop.show_edge(saved.anchor) {
                resident::problem(
                    app,
                    format!("{error} Using the taskbar until you choose again."),
                );
                desktop.prefs.set(Preferences { anchor: saved.anchor, ..Preferences::default() });
            }
        }
        if at_login {
            desktop.taskbar_button(false)?;
        }
        Ok(())
    })
}

pub fn main_changed(app: &AppHandle, open: bool) -> tauri::Result<()> {
    app.run_on_main_thread(move || {
        DESKTOP.with(|slot| {
            if let Some(desktop) = slot.get() {
                if let Err(error) = desktop.taskbar_button(open) {
                    resident::problem(&desktop.app, error);
                }
            }
        })
    })
}

pub async fn locations(app: &AppHandle, next: Option<Launchers>) -> Result<Launchers, String> {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        DESKTOP.with(|slot| {
            let result = slot
                .get()
                .ok_or_else(|| "The shortcuts are unavailable.".to_string())
                .and_then(|desktop| {
                    if let Some(locations) = next {
                        desktop.change(locations)?;
                    }
                    Ok(desktop.prefs.get().locations)
                });
            // The window can close before the answer arrives.
            let _ = tx.try_send(result);
        })
    })
    .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("The shortcut settings could not be read.")?
}

impl Desktop {
    fn taskbar_button(&self, open: bool) -> Result<(), String> {
        let enabled = self.prefs.get().locations.taskbar;
        unsafe {
            ShowWindow(self.taskbar, if enabled && !open { SW_SHOWMINNOACTIVE } else { SW_HIDE });
        }
        if open && !enabled {
            if let Some(window) = self.app.get_webview_window(resident::MAIN) {
                window
                    .set_skip_taskbar(true)
                    .map_err(|e| format!("Could not update the taskbar. {e}"))?;
            }
        }
        Ok(())
    }

    fn change(&self, locations: Launchers) -> Result<(), String> {
        let old = self.prefs.get();
        let next = Preferences { locations, ..old };
        next.validate()?;
        let window = self
            .app
            .get_webview_window(resident::MAIN)
            .ok_or("The settings window was closed. Open it to change these shortcuts.")?;
        if locations.edge && !old.locations.edge {
            self.show_edge(next.anchor)?;
        }
        let update_taskbar = |enabled: bool| {
            window
                .set_skip_taskbar(!enabled)
                .map_err(|e| format!("Could not update the taskbar. {e}"))
        };
        let taskbar_changed = locations.taskbar != old.locations.taskbar;
        if taskbar_changed {
            if let Err(error) = update_taskbar(locations.taskbar) {
                if !old.locations.edge {
                    unsafe {
                        ShowWindow(self.edge, SW_HIDE);
                    }
                }
                return Err(error);
            }
        }
        if let Err(error) = next.save(&self.path) {
            if !old.locations.edge {
                unsafe {
                    ShowWindow(self.edge, SW_HIDE);
                }
            }
            if taskbar_changed {
                update_taskbar(old.locations.taskbar).map_err(|undo| format!("{error} {undo}"))?;
            }
            return Err(error);
        }
        self.prefs.set(next);
        if !locations.edge {
            unsafe {
                ShowWindow(self.edge, SW_HIDE);
            }
        }
        Ok(())
    }

    fn show_edge(&self, anchor: Anchor) -> Result<(), String> {
        self.draw(anchor, false)?;
        unsafe {
            ShowWindow(self.edge, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    fn draw(&self, anchor: Anchor, expanded: bool) -> Result<(), String> {
        let (area, size) = screen(anchor.display)?;
        let frame = area.frame(anchor, size, expanded);
        let source = POINT {
            x: if anchor.side == Side::Left { size - frame.width } else { 0 },
            y: if anchor.side == Side::Top { size - frame.height } else { 0 },
        };
        // The full icon follows a drag without decoding or rescaling the image on every move.
        if expanded
            && self.expanded.get()
            && self.last_frame.get().is_some_and(|last| last.width == size)
        {
            if self.last_frame.get() != Some(frame)
                && unsafe {
                    SetWindowPos(
                        self.edge,
                        null_mut(),
                        frame.x,
                        frame.y,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                    )
                } == 0
            {
                return Err(failed());
            }
        } else {
            paint(self.edge, frame, size, source)?;
        }
        self.last_frame.set(Some(frame));
        self.expanded.set(expanded);
        Ok(())
    }

    fn edge_event(&self, msg: u32) -> Result<(), String> {
        let mut prefs = self.prefs.get();
        let mut point = POINT::default();
        if matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP)
            && unsafe { GetCursorPos(&mut point) } == 0
        {
            return Err(failed());
        }
        match msg {
            WM_LBUTTONDOWN => {
                self.press.set(Some(point));
                unsafe {
                    // Windows only delivers a captured drag outside the window to the foreground thread.
                    SetForegroundWindow(self.edge);
                    SetCapture(self.edge);
                }
            }
            WM_MOUSEMOVE => {
                if let Some(start) = self.press.get() {
                    if !self.dragging.get()
                        && point.x.abs_diff(start.x).max(point.y.abs_diff(start.y)) < 4
                    {
                        return Ok(());
                    }
                    self.dragging.set(true);
                    let (area, _) = screen(Some((point.x, point.y)))?;
                    return self.draw(area.nearest(point.x, point.y), true);
                }
                if !self.expanded.get() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.edge,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut track) } == 0 {
                        return Err(failed());
                    }
                    self.draw(prefs.anchor, true)?;
                }
            }
            WM_MOUSELEAVE if self.press.get().is_none() => self.draw(prefs.anchor, false)?,
            WM_LBUTTONUP if self.press.take().is_some() => {
                unsafe {
                    ReleaseCapture();
                }
                if self.dragging.replace(false) {
                    let (area, _) = screen(Some((point.x, point.y)))?;
                    prefs.anchor = area.nearest(point.x, point.y);
                    if let Err(error) = prefs.save(&self.path) {
                        self.draw(self.prefs.get().anchor, false)?;
                        return Err(error);
                    }
                    self.prefs.set(prefs);
                } else {
                    resident::open_window(&self.app);
                }
                self.draw(prefs.anchor, false)?;
            }
            WM_CAPTURECHANGED if self.press.take().is_some() => {
                self.dragging.set(false);
                self.draw(prefs.anchor, false)?;
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED
                if prefs.locations.edge && !self.dragging.get() =>
            {
                self.draw(prefs.anchor, false)?;
            }
            _ => {}
        }
        Ok(())
    }
}

fn failed() -> String {
    format!("Windows could not show the selfEcho shortcut. {}", std::io::Error::last_os_error())
}

fn create(edge: bool) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let icon_id = tauri::utils::platform::WINDOWS_APP_ICON_RESOURCE_ID;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, icon_id as usize as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: if edge { w!("selfEchoEdge") } else { w!("selfEchoTaskbar") },
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(failed());
        }
        let (style, extra) = if edge {
            (WS_POPUP, WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST)
        } else {
            (WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, WS_EX_APPWINDOW)
        };
        let hwnd = CreateWindowExW(
            extra,
            class.lpszClassName,
            w!("selfEcho"),
            style,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(failed());
        }
        Ok(hwnd)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = DESKTOP.with(|slot| {
        let Some(desktop) = slot.get() else {
            return false;
        };
        if msg == WM_CLOSE {
            if hwnd == desktop.taskbar {
                resident::quit(&desktop.app);
            }
            return true;
        }
        if hwnd == desktop.taskbar {
            if (msg == WM_SYSCOMMAND && w as u32 & 0xfff0 == SC_RESTORE)
                || (msg == WM_SIZE
                    && w as u32 == SIZE_RESTORED
                    && unsafe { IsWindowVisible(hwnd) } != 0)
            {
                resident::open_window(&desktop.app);
                return true;
            }
        } else if hwnd == desktop.edge
            && matches!(
                msg,
                WM_LBUTTONDOWN
                    | WM_MOUSEMOVE
                    | WM_MOUSELEAVE
                    | WM_LBUTTONUP
                    | WM_CAPTURECHANGED
                    | WM_DISPLAYCHANGE
                    | WM_SETTINGCHANGE
                    | WM_DPICHANGED
            )
        {
            if let Err(error) = desktop.edge_event(msg) {
                resident::problem(&desktop.app, error);
            }
            return true;
        }
        false
    });
    if handled {
        0
    } else {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
}

fn screen(point: Option<(i32, i32)>) -> Result<(Area, i32), String> {
    let (x, y) = point.unwrap_or((0, 0));
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(failed());
    }
    let mut dpi = (0, 0);
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1) } < 0 {
        return Err("Windows could not read the display scale.".into());
    }
    let r = info.rcWork;
    let area = Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top };
    let size = (52 * dpi.0 as i32 / 96).min(area.width).min(area.height) & !1;
    if size < 2 {
        return Err("There is no room for the icon on this display.".into());
    }
    Ok((area, size))
}

/// A cropped layered window leaves the other half free for clicks on an adjacent monitor.
fn paint(hwnd: HWND, frame: Area, size: i32, source: POINT) -> Result<(), String> {
    let position = POINT { x: frame.x, y: frame.y };
    let extent = SIZE { cx: frame.width, cy: frame.height };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = image::load_from_memory(include_bytes!("../../icons/128x128.png"))
        .map_err(|e| format!("Could not read the selfEcho icon. {e}"))?
        .resize_exact(size as u32, size as u32, image::imageops::FilterType::Triangle)
        .into_rgba8();
    for pixel in pixels.pixels_mut() {
        // Windows expects premultiplied BGRA. Completely clear pixels pass the mouse through,
        // which would make the icon repeatedly collapse and expand at its transparent margin.
        let [r, g, b, a] = pixel.0;
        let multiply = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
        pixel.0 = [multiply(b), multiply(g), multiply(r), a.max(1)];
    }
    unsafe {
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            return Err(failed());
        }
        // A 32-bit row has no padding; this top-down DIB is exactly size * size * 4 bytes.
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            let error = failed();
            DeleteObject(bitmap);
            return Err(error);
        }
        let previous = SelectObject(dc, bitmap);
        let result = if previous.is_null()
            || UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &position,
                &extent,
                dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
        {
            Err(failed())
        } else {
            Ok(())
        };
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        DeleteDC(dc);
        DeleteObject(bitmap);
        result
    }
}

#[test]
fn native_shortcuts_without_a_webview() {
    use windows_sys::Win32::Foundation::RECT;
    let taskbar = create(false).unwrap();
    let edge = create(true).unwrap();
    unsafe {
        assert_ne!(GetWindowLongW(taskbar, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW, 0);
        assert_ne!(GetWindowLongW(edge, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW, 0);
    }
    for (width, offset) in [(26, 26), (52, 0), (26, 0)] {
        let frame = Area { x: 0, y: 20, width, height: 52 };
        paint(edge, frame, 52, POINT { x: offset, y: 0 }).unwrap();
        let mut rect = RECT::default();
        assert_ne!(unsafe { GetWindowRect(edge, &mut rect) }, 0);
        assert_eq!((rect.right - rect.left, rect.bottom - rect.top), (width, 52));
    }
    unsafe {
        assert_eq!(IsWindowVisible(edge), 0);
        DestroyWindow(edge);
        DestroyWindow(taskbar);
    }
}
