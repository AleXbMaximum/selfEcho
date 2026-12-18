//! Native Win32 full-virtual-screen frozen capture, HiDPI selection overlay, and Fluent floating
//! toolbar. Runs without spinning up a WebView2 window so screenshots open instantaneously and keep
//! idle memory minimal.
//!
//! Coordinates and pixels here are physical because tao makes the process Per-Monitor V2 DPI aware
//! when its event loop starts; this host never sets the awareness itself.

use super::{
    current_settings, encode, filename, logical_size, scaled, update_settings, ScreenshotScale,
    ScreenshotSettings,
};
use crate::{clock, device::Shared, resident};
use image::{DynamicImage, RgbaImage};
use selfecho_core::api::{
    screenshot_jpeg_quality, Device, FilePreview, OcrDocument, ScreenshotPreset, SelfEcho,
};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::mpsc,
};
use tauri::{AppHandle, Manager};
use windows_sys::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{
                BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
                CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
                Ellipse, EndPaint, FillRect, GetDC, GetStockObject, IntersectClipRect,
                InvalidateRect, MonitorFromPoint, Rectangle, ReleaseDC, RestoreDC, RoundRect,
                SaveDC, SelectObject, SetBkMode, SetTextColor, StretchDIBits, BITMAPINFO,
                BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER,
                DT_EDITCONTROL, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HDC,
                MONITOR_DEFAULTTONEAREST, NULL_BRUSH, PS_SOLID, SRCCOPY, TRANSPARENT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE,
                VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, EnumWindows, GetCursorPos, GetSystemMetrics, GetWindowLongW,
                IsIconic, IsWindowVisible, LoadCursorW, PostMessageW, RegisterClassW, SetCursor,
                SetForegroundWindow, ShowWindow, TrackPopupMenu, CS_HREDRAW, CS_VREDRAW,
                GWL_EXSTYLE, GWL_STYLE, HMENU, HTCLIENT, IDC_ARROW, IDC_CROSS, MF_CHECKED,
                MF_GRAYED, MF_SEPARATOR, MF_STRING, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, TPM_LEFTALIGN, TPM_RETURNCMD,
                TPM_TOPALIGN, WM_APP, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR,
                WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
            },
        },
    },
};

const WM_OCR_DONE: u32 = WM_APP + 41;

/// Fluent's accent, #005FB8; GDI colors are 0x00BBGGRR.
const ACCENT: u32 = 0x00B8_5F00;
const WHITE: u32 = 0x00FF_FFFF;
const BUTTON: u32 = 0x0036_3636;

const QUALITY_NATIVE: usize = 1;
const QUALITY_LOGICAL: usize = 2;
const QUALITY_PRESETS: usize = 10;
static PRESETS: [(ScreenshotPreset, &str); 5] = [
    (ScreenshotPreset::Lossless, "Lossless"),
    (ScreenshotPreset::High, "High"),
    (ScreenshotPreset::Balanced, "Balanced"),
    (ScreenshotPreset::Compact, "Compact"),
    (ScreenshotPreset::Custom, "Custom"),
];
const SEND_EVERYONE: usize = 1;
const SEND_DEVICES: usize = 2;

thread_local! {
    /// Never borrowed across a call that can dispatch messages to the overlay (`DestroyWindow`,
    /// `TrackPopupMenu`, the clipboard, a notification): `wnd_proc` would borrow it again, and a
    /// panic inside an `extern "system"` function aborts the process. Handlers return an `After`
    /// for those instead.
    static SESSION: RefCell<Option<Box<OverlaySession>>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

struct CapturedDesktop {
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
    /// Top-down 32-bit BGRA physical pixels of the entire virtual screen.
    bgra: Vec<u8>,
    /// Pre-darkened BGRA copy for instant flicker-free scrim compositing.
    dimmed_bgra: Vec<u8>,
    window_rects: Vec<RECT>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolbarHit {
    Quality,
    Ocr,
    Copy,
    Send,
    SendMenu,
    Cancel,
    OcrCopyMd,
    OcrCopyText,
    OcrSendText,
    OcrToggleMode,
}

#[derive(Clone, Copy)]
struct ToolbarButton {
    hit: ToolbarHit,
    rect: RECT,
}

#[derive(Clone, Copy)]
enum DragState {
    Idle,
    Drawing { start: POINT },
    Moving { start: POINT, initial: RECT },
}

enum Ocr {
    Idle,
    /// Job `job` reads the current selection.
    Reading {
        job: u64,
    },
    Read(OcrDocument),
    Failed(String),
}

type OcrAnswer = (u64, Result<Option<OcrDocument>, String>);

/// What a handler leaves for after it lets go of `SESSION`: each of these can dispatch messages
/// to the overlay.
enum After {
    Nothing,
    Capture,
    Close,
    Menu(Menu),
    CopyText(AppHandle, String),
    Problem(AppHandle, String),
}

#[derive(Clone, Copy)]
enum MenuKind {
    Quality,
    Send,
}

struct Menu {
    kind: MenuKind,
    handle: HMENU,
    /// In screen coordinates.
    at: POINT,
}

impl Menu {
    fn new(kind: MenuKind, at: POINT) -> Result<Self, String> {
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            return Err(menu_error());
        }
        Ok(Self { kind, handle, at })
    }

    fn append(&self, id: usize, label: &str, checked: bool) -> Result<(), String> {
        self.item(id, label, MF_STRING | if checked { MF_CHECKED } else { 0 })
    }

    /// A line that cannot be chosen.
    fn note(&self, label: &str) -> Result<(), String> {
        self.item(0, label, MF_STRING | MF_GRAYED)
    }

    fn item(&self, id: usize, label: &str, flags: u32) -> Result<(), String> {
        // A single `&` would underline the next letter instead of showing, as in "Q&A PC".
        let label = wide(&label.replace('&', "&&"));
        if unsafe { AppendMenuW(self.handle, flags, id, label.as_ptr()) } == 0 {
            return Err(menu_error());
        }
        Ok(())
    }

    fn separator(&self) -> Result<(), String> {
        if unsafe { AppendMenuW(self.handle, MF_SEPARATOR, 0, null()) } == 0 {
            return Err(menu_error());
        }
        Ok(())
    }

    /// The chosen item's id, or 0 when the menu is dismissed. Runs a modal message loop.
    unsafe fn track(&self, owner: HWND) -> usize {
        let flags = TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD;
        TrackPopupMenu(self.handle, flags, self.at.x, self.at.y, 0, owner, null()) as usize
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.handle);
        }
    }
}

fn menu_error() -> String {
    format!("Could not open the menu. {}", std::io::Error::last_os_error())
}

struct OverlaySession {
    app: AppHandle,
    hwnd: HWND,
    desktop: CapturedDesktop,
    settings: ScreenshotSettings,
    /// `settings.jpeg()`, kept beside them so painting cannot fail.
    jpeg: Option<u8>,
    /// Every device of the group for the send menu, or why they could not be read.
    devices: Result<Vec<Device>, String>,
    selection: Option<RECT>,
    hovered: Option<RECT>,
    drag: DragState,
    buttons: Vec<ToolbarButton>,
    /// The toolbar and the text panel: a press there between buttons is not a new selection.
    panels: Vec<RECT>,
    ocr_open: bool,
    ocr_markdown_mode: bool,
    ocr_offset: i32,
    ocr_max: i32,
    ocr_page: i32,
    ocr: Ocr,
    ocr_jobs: u64,
    ocr_sender: mpsc::Sender<OcrAnswer>,
    ocr_answers: mpsc::Receiver<OcrAnswer>,
}

pub fn start_capture(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        if SESSION.with(|slot| slot.borrow().is_some()) {
            return;
        }
        let devices = crate::device::core(&handle.state::<Shared>())
            .and_then(|core| core.devices().map_err(|e| e.to_string()));
        let opened = capture_virtual_desktop()
            .and_then(|desktop| open_overlay(handle.clone(), desktop, devices));
        if let Err(error) = opened {
            resident::problem(&handle, error);
        }
    }) {
        resident::problem(app, format!("Could not start screenshot capture. {error}"));
    }
}

fn capture_virtual_desktop() -> Result<CapturedDesktop, String> {
    unsafe {
        let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            return Err("No active display was found to capture.".into());
        }

        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("Could not access the screen display context.".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err("Could not create memory graphics context.".into());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height requests a top-down DIB matching standard image coordinates.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err("Could not allocate screenshot pixel buffer.".into());
        }

        let old = SelectObject(mem_dc, dib);
        let ok = BitBlt(
            mem_dc,
            0,
            0,
            width,
            height,
            screen_dc,
            origin_x,
            origin_y,
            SRCCOPY | CAPTUREBLT,
        );
        let len = (width as usize) * (height as usize) * 4;
        let bgra = if ok != 0 {
            std::slice::from_raw_parts(bits as *const u8, len).to_vec()
        } else {
            Vec::new()
        };

        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        if bgra.is_empty() {
            return Err("Windows could not capture the screen pixels.".into());
        }

        let mut dimmed_bgra = bgra.clone();
        for pixel in dimmed_bgra.as_chunks_mut::<4>().0 {
            pixel[0] = ((u16::from(pixel[0]) * 145) >> 8) as u8;
            pixel[1] = ((u16::from(pixel[1]) * 145) >> 8) as u8;
            pixel[2] = ((u16::from(pixel[2]) * 145) >> 8) as u8;
        }

        let window_rects = visible_windows(origin_x, origin_y, width, height);
        Ok(CapturedDesktop { origin_x, origin_y, width, height, bgra, dimmed_bgra, window_rects })
    }
}

fn visible_windows(origin_x: i32, origin_y: i32, width: i32, height: i32) -> Vec<RECT> {
    struct Collector {
        origin_x: i32,
        origin_y: i32,
        width: i32,
        height: i32,
        rects: Vec<RECT>,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        let col = &mut *(lparam as *mut Collector);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        // Windows on another virtual desktop, and suspended UWP apps, count as visible but are
        // cloaked, so not on the screen.
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        );
        if hr != 0 || cloaked != 0 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if style == 0 {
            return 1;
        }
        let mut r: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 {
            return 1;
        }
        let local = RECT {
            left: (r.left - col.origin_x).clamp(0, col.width),
            top: (r.top - col.origin_y).clamp(0, col.height),
            right: (r.right - col.origin_x).clamp(0, col.width),
            bottom: (r.bottom - col.origin_y).clamp(0, col.height),
        };
        if local.right - local.left >= 40 && local.bottom - local.top >= 40 {
            col.rects.push(local);
        }
        1
    }

    let mut collector = Collector { origin_x, origin_y, width, height, rects: Vec::new() };
    unsafe {
        EnumWindows(Some(enum_cb), &mut collector as *mut Collector as LPARAM);
    }
    collector.rects
}

fn open_overlay(
    app: AppHandle,
    desktop: CapturedDesktop,
    devices: Result<Vec<Device>, String>,
) -> Result<(), String> {
    let settings = current_settings();
    let jpeg = settings.jpeg()?;
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = w!("selfEchoScreenshotOverlay");
        if !CLASS_REGISTERED.get() {
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_CROSS),
                lpszClassName: class_name,
                ..std::mem::zeroed()
            };
            if RegisterClassW(&class) == 0 {
                return Err(format!(
                    "Could not prepare the screenshot overlay. {}",
                    std::io::Error::last_os_error()
                ));
            }
            CLASS_REGISTERED.set(true);
        }

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("selfEcho Capture"),
            WS_POPUP | WS_VISIBLE,
            desktop.origin_x,
            desktop.origin_y,
            desktop.width,
            desktop.height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(format!(
                "Could not open screenshot overlay. {}",
                std::io::Error::last_os_error()
            ));
        }

        let (ocr_sender, ocr_answers) = mpsc::channel();
        let session = Box::new(OverlaySession {
            app,
            hwnd,
            desktop,
            settings,
            jpeg,
            devices,
            selection: None,
            hovered: None,
            drag: DragState::Idle,
            buttons: Vec::new(),
            panels: Vec::new(),
            ocr_open: false,
            ocr_markdown_mode: true,
            ocr_offset: 0,
            ocr_max: 0,
            ocr_page: 0,
            ocr: Ocr::Idle,
            ocr_jobs: 0,
            ocr_sender,
            ocr_answers,
        });

        SESSION.with(|slot| {
            *slot.borrow_mut() = Some(session);
        });

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        InvalidateRect(hwnd, null(), 0);
        Ok(())
    }
}

impl OverlaySession {
    fn dpi_scale_for(&self, rect: RECT) -> f32 {
        let cx = self.desktop.origin_x + (rect.left + rect.right) / 2;
        let cy = self.desktop.origin_y + (rect.top + rect.bottom) / 2;
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST);
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0
                && dpi_x > 0
            {
                return dpi_x as f32 / 96.0;
            }
        }
        1.0
    }

    fn crop_rgba(&self, rect: RECT) -> Option<RgbaImage> {
        let x0 = rect.left.clamp(0, self.desktop.width) as usize;
        let y0 = rect.top.clamp(0, self.desktop.height) as usize;
        let x1 = rect.right.clamp(0, self.desktop.width) as usize;
        let y1 = rect.bottom.clamp(0, self.desktop.height) as usize;
        if x1 <= x0 + 2 || y1 <= y0 + 2 {
            return None;
        }
        let w = x1 - x0;
        let h = y1 - y0;
        let stride = self.desktop.width as usize * 4;
        let mut rgba = vec![0u8; w * h * 4];
        for row in 0..h {
            let src_start = (y0 + row) * stride + x0 * 4;
            let dst_start = row * w * 4;
            for col in 0..w {
                let s = src_start + col * 4;
                let d = dst_start + col * 4;
                rgba[d] = self.desktop.bgra[s + 2];
                rgba[d + 1] = self.desktop.bgra[s + 1];
                rgba[d + 2] = self.desktop.bgra[s];
                rgba[d + 3] = 255;
            }
        }
        RgbaImage::from_raw(w as u32, h as u32, rgba)
    }

    fn invalidate(&self) {
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn problem(&self, text: String) -> After {
        After::Problem(self.app.clone(), text)
    }

    /// Every change of the selection goes through here, so recognized text never outlives the
    /// pixels it was read from.
    fn select(&mut self, next: Option<RECT>) {
        if next.map(corners) == self.selection.map(corners) {
            return;
        }
        self.selection = next;
        self.ocr = Ocr::Idle;
        self.ocr_offset = 0;
        self.ocr_open = false;
    }

    fn screen_point(&self, local: POINT) -> POINT {
        POINT { x: self.desktop.origin_x + local.x, y: self.desktop.origin_y + local.y }
    }

    fn cursor(&self, screen: POINT) -> PCWSTR {
        let at = POINT { x: screen.x - self.desktop.origin_x, y: screen.y - self.desktop.origin_y };
        let on_button = self.buttons.iter().any(|button| point_in_rect(at, button.rect));
        if matches!(self.drag, DragState::Idle) && on_button {
            IDC_ARROW
        } else {
            IDC_CROSS
        }
    }

    fn start_ocr(&mut self) {
        let Some(rect) = self.selection else { return };
        let Some(rgba) = self.crop_rgba(rect) else { return };
        self.ocr_jobs += 1;
        let job = self.ocr_jobs;
        let answers = self.ocr_sender.clone();
        let hwnd = self.hwnd as isize;
        let language = self.settings.ocr_language.clone();
        let started = std::thread::Builder::new().name("selfecho-ocr".into()).spawn(move || {
            let answer = crate::ocr::recognize(&rgba, language.as_deref());
            // Fails only when the overlay has closed, which wants no text any more.
            if answers.send((job, answer)).is_ok() {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_OCR_DONE, 0, 0);
                }
            }
        });
        self.ocr = match started {
            Ok(_) => Ocr::Reading { job },
            Err(error) => Ocr::Failed(format!("Could not start reading the text. {error}")),
        };
        self.ocr_open = true;
        self.invalidate();
    }

    fn take_ocr_answers(&mut self) {
        while let Ok((job, answer)) = self.ocr_answers.try_recv() {
            if !matches!(self.ocr, Ocr::Reading { job: current } if current == job) {
                continue;
            }
            self.ocr = match answer {
                Ok(Some(document)) => Ocr::Read(document),
                Ok(None) => Ocr::Failed("No text was detected in this selection.".into()),
                Err(error) => Ocr::Failed(error),
            };
        }
        self.invalidate();
    }

    fn send_image(&mut self, to: Option<String>) -> After {
        let Some(rect) = self.selection else { return After::Nothing };
        let Some(rgba) = self.crop_rgba(rect) else { return After::Nothing };
        let dpi_scale = self.dpi_scale_for(rect);
        let settings = self.settings.clone();
        let read = match std::mem::replace(&mut self.ocr, Ocr::Idle) {
            Ocr::Read(document) => Some(document),
            Ocr::Idle | Ocr::Reading { .. } | Ocr::Failed(_) => None,
        };
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let shared = app.state::<Shared>().inner().clone();
            let core = match crate::device::core(&shared) {
                Ok(core) => core,
                Err(error) => return resident::problem(&app, error),
            };
            let sent = crate::background(move || {
                send_screenshot(&core, rgba, dpi_scale, &settings, read, to)
            })
            .await;
            match sent {
                Ok(Ok(())) => {}
                Ok(Err(error)) | Err(error) => resident::problem(&app, error),
            }
        });
        After::Close
    }

    fn copy_image(&self) -> After {
        let Some(rect) = self.selection else { return After::Nothing };
        let Some(rgba) = self.crop_rgba(rect) else { return After::Nothing };
        let dpi_scale = self.dpi_scale_for(rect);
        let scale = self.settings.scale;
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let copied = crate::background(move || {
                crate::files::copy_pixels(scaled(rgba, dpi_scale, scale))
            })
            .await;
            match copied {
                Ok(Ok(())) => {}
                Ok(Err(error)) | Err(error) => resident::problem(&app, error),
            }
        });
        After::Close
    }

    fn send_text(&self, text: String) -> After {
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let shared = app.state::<Shared>().inner().clone();
            let sent = crate::device::core(&shared)
                .and_then(|core| core.send_text(text, None).map_err(|e| e.to_string()));
            if let Err(error) = sent {
                resident::problem(&app, error);
            }
        });
        After::Close
    }

    fn others(&self) -> Result<Vec<&Device>, String> {
        let devices = self.devices.as_ref().map_err(Clone::clone)?;
        Ok(devices.iter().filter(|device| !device.is_this).collect())
    }

    fn quality_menu(&self, anchor: POINT) -> Result<Menu, String> {
        let menu = Menu::new(MenuKind::Quality, self.screen_point(anchor))?;
        let scale = self.settings.scale;
        menu.append(QUALITY_NATIVE, "Native (HiDPI)", scale == ScreenshotScale::Native)?;
        menu.append(QUALITY_LOGICAL, "Standard (1x)", scale == ScreenshotScale::Logical1x)?;
        menu.separator()?;
        for (index, &(preset, name)) in PRESETS.iter().enumerate() {
            let quality = screenshot_jpeg_quality(preset, self.settings.jpeg_quality)
                .map_err(|e| e.to_string())?;
            let label = match quality {
                None => format!("{name} (PNG)"),
                Some(quality) => format!("{name} (JPEG {quality}%)"),
            };
            menu.append(QUALITY_PRESETS + index, &label, preset == self.settings.preset)?;
        }
        Ok(menu)
    }

    fn send_menu(&self, anchor: POINT) -> Result<Menu, String> {
        let menu = Menu::new(MenuKind::Send, self.screen_point(anchor))?;
        menu.append(SEND_EVERYONE, "Everyone", false)?;
        match self.others() {
            // Sending to everyone needs no list, so a list that could not be read costs only the
            // devices.
            Err(error) => {
                menu.separator()?;
                menu.note(&format!("Devices could not be read. {error}"))?;
            }
            Ok(others) if others.is_empty() => {}
            Ok(others) => {
                menu.separator()?;
                for (index, device) in others.iter().enumerate() {
                    let label = if device.online {
                        format!("{} (online)", device.name)
                    } else {
                        device.name.clone()
                    };
                    menu.append(SEND_DEVICES + index, &label, false)?;
                }
            }
        }
        Ok(menu)
    }

    fn menu(&self, menu: Result<Menu, String>) -> After {
        match menu {
            Ok(menu) => After::Menu(menu),
            Err(error) => self.problem(error),
        }
    }

    fn chosen(&mut self, kind: MenuKind, id: usize) -> After {
        if id == 0 {
            return After::Nothing;
        }
        match kind {
            MenuKind::Quality => self.choose_quality(id),
            MenuKind::Send if id == SEND_EVERYONE => self.send_image(None),
            MenuKind::Send => {
                let to = match self.others() {
                    Ok(others) => id
                        .checked_sub(SEND_DEVICES)
                        .and_then(|index| others.get(index))
                        .map(|device| device.id.clone()),
                    Err(error) => return self.problem(error),
                };
                match to {
                    Some(to) => self.send_image(Some(to)),
                    None => After::Nothing,
                }
            }
        }
    }

    fn choose_quality(&mut self, id: usize) -> After {
        let mut next = self.settings.clone();
        match id {
            QUALITY_NATIVE => next.scale = ScreenshotScale::Native,
            QUALITY_LOGICAL => next.scale = ScreenshotScale::Logical1x,
            _ => {
                let chosen = id.checked_sub(QUALITY_PRESETS).and_then(|index| PRESETS.get(index));
                let Some(&(preset, _)) = chosen else { return After::Nothing };
                next.preset = preset;
                // The custom quality follows the chosen preset, as in the settings window.
                match screenshot_jpeg_quality(preset, next.jpeg_quality) {
                    Ok(Some(quality)) => next.jpeg_quality = quality,
                    Ok(None) => {}
                    Err(error) => return self.problem(error.to_string()),
                }
            }
        }
        let saved = update_settings(next).and_then(|saved| Ok((saved.jpeg()?, saved)));
        match saved {
            Ok((jpeg, saved)) => {
                self.jpeg = jpeg;
                self.settings = saved;
                self.invalidate();
                After::Nothing
            }
            Err(error) => self.problem(format!("Could not change the screenshot quality. {error}")),
        }
    }

    fn clicked(&mut self, hit: ToolbarHit, anchor: POINT) -> After {
        match hit {
            ToolbarHit::Quality => self.menu(self.quality_menu(anchor)),
            ToolbarHit::SendMenu => self.menu(self.send_menu(anchor)),
            ToolbarHit::Ocr => {
                if self.ocr_open {
                    self.ocr_open = false;
                } else if matches!(self.ocr, Ocr::Idle | Ocr::Failed(_)) {
                    self.start_ocr();
                } else {
                    self.ocr_open = true;
                }
                self.invalidate();
                After::Nothing
            }
            ToolbarHit::Copy => self.copy_image(),
            ToolbarHit::Send => self.send_image(None),
            ToolbarHit::Cancel => After::Close,
            ToolbarHit::OcrToggleMode => {
                self.ocr_markdown_mode = !self.ocr_markdown_mode;
                self.ocr_offset = 0;
                self.invalidate();
                After::Nothing
            }
            ToolbarHit::OcrCopyMd | ToolbarHit::OcrCopyText | ToolbarHit::OcrSendText => {
                let Ocr::Read(document) = &self.ocr else { return After::Nothing };
                let markdown = match hit {
                    ToolbarHit::OcrCopyMd => true,
                    ToolbarHit::OcrCopyText => false,
                    _ => self.ocr_markdown_mode,
                };
                let text = if markdown { document.markdown.clone() } else { document.text.clone() };
                if hit == ToolbarHit::OcrSendText {
                    self.send_text(text)
                } else {
                    After::CopyText(self.app.clone(), text)
                }
            }
        }
    }

    fn scroll_ocr(&mut self, delta: i32) -> After {
        if self.ocr_open {
            self.ocr_offset = self.ocr_offset.saturating_add(delta).clamp(0, self.ocr_max);
            self.invalidate();
        }
        After::Nothing
    }

    fn key(&mut self, vk: u16) -> After {
        if self.ocr_open {
            match vk {
                VK_UP => return self.scroll_ocr(-self.ocr_page / 5),
                VK_DOWN => return self.scroll_ocr(self.ocr_page / 5),
                VK_PRIOR => return self.scroll_ocr(-self.ocr_page * 4 / 5),
                VK_NEXT => return self.scroll_ocr(self.ocr_page * 4 / 5),
                VK_HOME => return self.scroll_ocr(-self.ocr_max),
                VK_END => return self.scroll_ocr(self.ocr_max),
                _ => {}
            }
        }
        if vk == VK_ESCAPE {
            if !self.ocr_open {
                return After::Close;
            }
            self.ocr_open = false;
            self.invalidate();
            return After::Nothing;
        }
        if self.selection.is_none() {
            return After::Nothing;
        }
        // The high bit, which makes the state negative, says the key is down.
        let control = unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0;
        if vk == VK_RETURN {
            self.send_image(None)
        } else if vk == u16::from(b'C') && control {
            self.copy_image()
        } else {
            After::Nothing
        }
    }

    fn pointer_moved(&mut self, pt: POINT) {
        match self.drag {
            DragState::Idle => {
                if self.selection.is_none() {
                    let next =
                        self.desktop.window_rects.iter().copied().find(|r| point_in_rect(pt, *r));
                    if next.map(corners) != self.hovered.map(corners) {
                        self.hovered = next;
                        self.invalidate();
                    }
                }
            }
            DragState::Drawing { start } => {
                let r = RECT {
                    left: start.x.min(pt.x).clamp(0, self.desktop.width),
                    top: start.y.min(pt.y).clamp(0, self.desktop.height),
                    right: start.x.max(pt.x).clamp(0, self.desktop.width),
                    bottom: start.y.max(pt.y).clamp(0, self.desktop.height),
                };
                if r.right - r.left >= 4 || r.bottom - r.top >= 4 {
                    self.select(Some(r));
                    self.hovered = None;
                    self.invalidate();
                }
            }
            DragState::Moving { start, initial } => {
                let dx = pt.x - start.x;
                let dy = pt.y - start.y;
                let w = initial.right - initial.left;
                let h = initial.bottom - initial.top;
                let left = (initial.left + dx).clamp(0, (self.desktop.width - w).max(0));
                let top = (initial.top + dy).clamp(0, (self.desktop.height - h).max(0));
                self.select(Some(RECT { left, top, right: left + w, bottom: top + h }));
                self.invalidate();
            }
        }
    }

    fn press(&mut self, pt: POINT) -> After {
        let button = self.buttons.iter().find(|button| point_in_rect(pt, button.rect)).copied();
        if let Some(button) = button {
            let anchor = POINT { x: button.rect.left, y: button.rect.bottom };
            return self.clicked(button.hit, anchor);
        }
        if self.panels.iter().any(|&panel| point_in_rect(pt, panel)) {
            return After::Nothing;
        }
        self.drag = match self.selection {
            Some(sel) if point_in_rect(pt, sel) => DragState::Moving { start: pt, initial: sel },
            _ => DragState::Drawing { start: pt },
        };
        self.ocr_open = false;
        self.invalidate();
        After::Capture
    }

    fn release(&mut self, pt: POINT) {
        if let DragState::Drawing { start } = self.drag {
            if (pt.x - start.x).abs() < 5 && (pt.y - start.y).abs() < 5 {
                let window = self.hovered.take();
                self.select(window);
            }
        }
        self.drag = DragState::Idle;
        self.invalidate();
    }

    fn right_click(&mut self) -> After {
        if self.selection.is_none() {
            return After::Close;
        }
        self.select(None);
        self.invalidate();
        After::Nothing
    }

    fn paint(&mut self) {
        unsafe {
            let hdc = GetDC(self.hwnd);
            if hdc.is_null() {
                return;
            }
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, self.desktop.width, self.desktop.height);
            let old_bmp = SelectObject(mem, bmp);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.desktop.width,
                    biHeight: -self.desktop.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                bmiColors: [std::mem::zeroed()],
            };

            StretchDIBits(
                mem,
                0,
                0,
                self.desktop.width,
                self.desktop.height,
                0,
                0,
                self.desktop.width,
                self.desktop.height,
                self.desktop.dimmed_bgra.as_ptr() as *const _,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );

            self.buttons.clear();
            self.panels.clear();
            if let Some(r) = self.selection.or(self.hovered) {
                let scale = self.dpi_scale_for(r);
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                if w > 0 && h > 0 {
                    let src_y = self.desktop.height - r.bottom;
                    StretchDIBits(
                        mem,
                        r.left,
                        r.top,
                        w,
                        h,
                        r.left,
                        src_y,
                        w,
                        h,
                        self.desktop.bgra.as_ptr() as *const _,
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }

                let border = px(if self.selection.is_some() { 2 } else { 1 }, scale);
                let pen = CreatePen(PS_SOLID, border, ACCENT);
                let old_pen = SelectObject(mem, pen);
                let null_brush = GetStockObject(NULL_BRUSH);
                let old_brush = SelectObject(mem, null_brush);
                Rectangle(mem, r.left, r.top, r.right, r.bottom);
                SelectObject(mem, old_brush);
                SelectObject(mem, old_pen);
                DeleteObject(pen);

                if let Some(sel) = self.selection {
                    draw_handles(mem, sel, scale);
                    self.draw_size_badge(mem, sel, scale);
                    if matches!(self.drag, DragState::Idle) {
                        self.draw_toolbar(mem, sel, scale);
                    }
                }
            }

            BitBlt(hdc, 0, 0, self.desktop.width, self.desktop.height, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old_bmp);
            DeleteObject(bmp);
            DeleteDC(mem);
            ReleaseDC(self.hwnd, hdc);
        }
    }

    unsafe fn draw_size_badge(&self, hdc: HDC, r: RECT, scale: f32) {
        let (width, height) = ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32);
        let (width, height) =
            logical_size(width, height, scale, self.settings.scale).unwrap_or((width, height));
        let scale_label = if self.settings.scale == ScreenshotScale::Native {
            format!("{}% HiDPI", (scale * 100.0).round() as i32)
        } else {
            "1x Logical".into()
        };
        let label = format!("{width} x {height} px · {scale_label}");
        let (badge_w, badge_h, margin) = (px(210, scale), px(26, scale), px(8, scale));
        let bx = r.left.clamp(margin, (self.desktop.width - badge_w - margin).max(margin));
        let by = if r.top >= badge_h + px(10, scale) {
            r.top - badge_h - margin
        } else {
            r.top + margin
        };
        let badge = RECT { left: bx, top: by, right: bx + badge_w, bottom: by + badge_h };
        draw_rounded_pill(hdc, badge, 0x0024_2424, 0x004A_4A4A, &label, WHITE, 14, scale);
    }

    unsafe fn draw_toolbar(&mut self, hdc: HDC, r: RECT, scale: f32) {
        let scale_text = if self.settings.scale == ScreenshotScale::Native {
            format!("{}%", (scale * 100.0).round() as i32)
        } else {
            "1x".into()
        };
        let quality_label = match self.jpeg {
            None => format!("PNG · {scale_text} ▾"),
            Some(quality) => format!("JPG {quality}% · {scale_text} ▾"),
        };

        let (bar_w, bar_h, margin, room) =
            (px(436, scale), px(38, scale), px(10, scale), px(12, scale));
        let bx = (r.right - bar_w).clamp(margin, (self.desktop.width - bar_w - margin).max(margin));
        let by = if r.bottom + bar_h + room <= self.desktop.height {
            r.bottom + margin
        } else if r.top >= bar_h + room {
            r.top - bar_h - margin
        } else {
            (r.bottom - bar_h - margin).max(margin)
        };
        let bar = RECT { left: bx, top: by, right: bx + bar_w, bottom: by + bar_h };
        draw_rounded_pill(hdc, bar, 0x0026_2626, 0x0048_4848, "", WHITE, 14, scale);
        self.panels.push(bar);

        // The gap before each button and its width, at 100%.
        let buttons: [(ToolbarHit, i32, i32, u32, u32, &str); 6] = [
            (ToolbarHit::Quality, 6, 118, BUTTON, WHITE, quality_label.as_str()),
            (ToolbarHit::Ocr, 6, 78, BUTTON, WHITE, "OCR / MD"),
            (ToolbarHit::Copy, 6, 56, BUTTON, WHITE, "Copy"),
            (ToolbarHit::Send, 6, 94, ACCENT, WHITE, "Send to all"),
            (ToolbarHit::SendMenu, 2, 26, 0x00A0_5200, WHITE, "▾"),
            (ToolbarHit::Cancel, 6, 28, BUTTON, 0x00CC_CCCC, "✕"),
        ];
        let pad = px(5, scale);
        let mut x = bx;
        for (hit, gap, width, fill, text_color, label) in buttons {
            x += px(gap, scale);
            let rect = RECT {
                left: x,
                top: by + pad,
                right: x + px(width, scale),
                bottom: by + bar_h - pad,
            };
            draw_rounded_pill(hdc, rect, fill, fill, label, text_color, 14, scale);
            self.buttons.push(ToolbarButton { hit, rect });
            x = rect.right;
        }

        if self.ocr_open {
            self.draw_ocr_panel(hdc, bar, scale);
        }
    }

    unsafe fn draw_ocr_panel(&mut self, hdc: HDC, bar: RECT, scale: f32) {
        let p = |length: i32| px(length, scale);
        let (pw, ph) = (p(360), p(220));
        let left = bar.left.clamp(p(10), (self.desktop.width - pw - p(10)).max(p(10)));
        let top = if bar.bottom + ph + p(10) <= self.desktop.height {
            bar.bottom + p(8)
        } else {
            (bar.top - ph - p(8)).max(p(10))
        };
        let panel = RECT { left, top, right: left + pw, bottom: top + ph };
        draw_rounded_pill(hdc, panel, 0x0022_2222, 0x004C_4C4C, "", WHITE, 14, scale);
        self.panels.push(panel);

        let mode_label = if self.ocr_markdown_mode { "Mode: Markdown" } else { "Mode: Plain" };
        let toggle = RECT {
            left: left + pw - p(124),
            top: top + p(10),
            right: left + pw - p(12),
            bottom: top + p(34),
        };
        draw_rounded_pill(hdc, toggle, BUTTON, 0x004C_4C4C, mode_label, WHITE, 13, scale);
        self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrToggleMode, rect: toggle });

        let title = RECT {
            left: left + p(14),
            top: top + p(12),
            right: left + pw - p(130),
            bottom: top + p(34),
        };
        let title_flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE;

        let body = RECT {
            left: left + p(12),
            top: top + p(42),
            right: left + pw - p(12),
            bottom: top + ph - p(48),
        };
        let body_bg = CreateSolidBrush(0x0018_1818);
        FillRect(hdc, &body, body_bg);
        DeleteObject(body_bg);

        let body_text = match &self.ocr {
            Ocr::Idle => "",
            Ocr::Reading { .. } => "Recognizing offline…",
            Ocr::Failed(error) => error.as_str(),
            Ocr::Read(document) if self.ocr_markdown_mode => document.markdown.as_str(),
            Ocr::Read(document) => document.text.as_str(),
        };
        let text_pad = RECT {
            left: body.left + p(8),
            top: body.top + p(6),
            right: body.right - p(8),
            bottom: body.bottom - p(6),
        };
        let flags = DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL;
        let height = draw_text(hdc, text_pad, body_text, WHITE, p(13), flags | DT_CALCRECT);
        self.ocr_page = text_pad.bottom - text_pad.top;
        self.ocr_max = (height - self.ocr_page).max(0);
        self.ocr_offset = self.ocr_offset.min(self.ocr_max);
        let caption =
            if self.ocr_max == 0 { "Recognized text" } else { "Scroll or use PgUp / PgDn" };
        draw_text(hdc, title, caption, 0x00EE_EEEE, p(14), title_flags);
        let saved = SaveDC(hdc);
        if saved != 0 {
            IntersectClipRect(hdc, text_pad.left, text_pad.top, text_pad.right, text_pad.bottom);
            let top = text_pad.top - self.ocr_offset;
            let rect = RECT { top, bottom: top + height.max(self.ocr_page), ..text_pad };
            draw_text(hdc, rect, body_text, 0x00E8_E8E8, p(13), flags);
            RestoreDC(hdc, saved);
        }
        if self.ocr_max > 0 {
            let thumb = ((self.ocr_page as i64).pow(2) / i64::from(height)) as i32;
            let travel = self.ocr_page - thumb.max(p(12));
            let y = text_pad.top
                + (i64::from(travel) * i64::from(self.ocr_offset) / i64::from(self.ocr_max)) as i32;
            let bar = RECT {
                left: body.right - p(5),
                right: body.right - p(2),
                top: y,
                bottom: y + self.ocr_page - travel,
            };
            let brush = CreateSolidBrush(0x00CC_CCCC);
            FillRect(hdc, &bar, brush);
            DeleteObject(brush);
        }

        if matches!(self.ocr, Ocr::Read(_)) {
            let (y1, y2) = (top + ph - p(38), top + ph - p(10));
            let b1 = RECT { left: left + p(12), top: y1, right: left + p(128), bottom: y2 };
            let b2 = RECT { left: left + p(136), top: y1, right: left + p(224), bottom: y2 };
            let b3 = RECT { left: left + p(232), top: y1, right: left + pw - p(12), bottom: y2 };
            draw_rounded_pill(hdc, b1, ACCENT, ACCENT, "Copy Markdown", WHITE, 13, scale);
            draw_rounded_pill(hdc, b2, BUTTON, 0x004C_4C4C, "Copy text", WHITE, 13, scale);
            draw_rounded_pill(
                hdc,
                b3,
                BUTTON,
                0x004C_4C4C,
                "Send text to all",
                0x00FF_D080,
                13,
                scale,
            );
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrCopyMd, rect: b1 });
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrCopyText, rect: b2 });
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrSendText, rect: b3 });
        }
    }
}

/// Sends the screenshot first and reads its text after, so the picture never waits for OCR.
fn send_screenshot(
    core: &SelfEcho,
    rgba: RgbaImage,
    dpi_scale: f32,
    settings: &ScreenshotSettings,
    read: Option<OcrDocument>,
    to: Option<String>,
) -> Result<(), String> {
    let image = DynamicImage::ImageRgba8(rgba);
    let encoded = encode(&image, dpi_scale, settings)?;
    let preview = crate::preview::of_image(&image, "the screenshot")?;
    let name = filename(clock::local(clock::now_ms()?)?, encoded.extension);
    let sent = core
        .send_data(name, encoded.bytes, Some(FilePreview::Image(preview)), to)
        .map_err(|e| e.to_string())?;
    let language = settings.ocr_language.as_deref();
    let added = match read {
        Some(document) => crate::ocr::save(core, sent.id, document),
        None if settings.auto_ocr_screenshots => {
            crate::ocr::add_text(core, sent.id, &image.into_rgba8(), language)
        }
        None => Ok(()),
    };
    added.map_err(|error| format!("The screenshot was sent without its text. {error}"))
}

/// A length given at 100% scaling, on a display at `scale`.
fn px(length: i32, scale: f32) -> i32 {
    (length as f32 * scale).round() as i32
}

unsafe fn draw_handles(hdc: HDC, r: RECT, scale: f32) {
    let mid_x = (r.left + r.right) / 2;
    let mid_y = (r.top + r.bottom) / 2;
    let pts = [
        (r.left, r.top),
        (mid_x, r.top),
        (r.right, r.top),
        (r.left, mid_y),
        (r.right, mid_y),
        (r.left, r.bottom),
        (mid_x, r.bottom),
        (r.right, r.bottom),
    ];
    let radius = px(4, scale);
    let brush = CreateSolidBrush(WHITE);
    let pen = CreatePen(PS_SOLID, px(2, scale), ACCENT);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    for (x, y) in pts {
        Ellipse(hdc, x - radius, y - radius, x + radius + 1, y + radius + 1);
    }
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
}

/// `font` is the text size at 100%.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_rounded_pill(
    hdc: HDC,
    r: RECT,
    fill_bgr: u32,
    border_bgr: u32,
    text: &str,
    fg_bgr: u32,
    font: i32,
    scale: f32,
) {
    let brush = CreateSolidBrush(fill_bgr);
    let pen = CreatePen(PS_SOLID, px(1, scale), border_bgr);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    let radius = px(10, scale);
    RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
    if !text.is_empty() {
        let flags = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
        draw_text(hdc, r, text, fg_bgr, px(font, scale), flags);
    }
}

unsafe fn draw_text(
    hdc: HDC,
    mut r: RECT,
    text: &str,
    fg_bgr: u32,
    font_px: i32,
    flags: u32,
) -> i32 {
    let font = CreateFontW(-font_px, 0, 0, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
    let old_f = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, fg_bgr);
    let wide_text = wide(text);
    let height = DrawTextW(hdc, wide_text.as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
    SelectObject(hdc, old_f);
    DeleteObject(font);
    height
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

fn point_in_rect(p: POINT, r: RECT) -> bool {
    p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom
}

fn corners(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

fn lparam_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 }
}

/// Runs `handle` on the open session, if any, and returns what it leaves for after.
fn with_session(handle: impl FnOnce(&mut OverlaySession) -> After) -> After {
    SESSION
        .with(|slot| slot.borrow_mut().as_mut().map_or(After::Nothing, |session| handle(session)))
}

/// Does what a handler left for once `SESSION` is free again.
unsafe fn finish(hwnd: HWND, after: After) {
    match after {
        After::Nothing => {}
        After::Capture => {
            SetCapture(hwnd);
        }
        After::Close => {
            if DestroyWindow(hwnd) == 0 {
                let error = std::io::Error::last_os_error();
                log::error!("Could not close the screenshot overlay: {error}");
            }
        }
        After::Menu(menu) => {
            let id = menu.track(hwnd);
            let kind = menu.kind;
            drop(menu);
            // `chosen` never leaves another menu, so this goes one level deep.
            finish(hwnd, with_session(|session| session.chosen(kind, id)));
        }
        After::CopyText(app, text) => {
            if let Err(error) = crate::files::copy_text(&app, text) {
                resident::problem(&app, error);
            }
        }
        After::Problem(app, text) => resident::problem(&app, text),
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let after = match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            with_session(|session| {
                session.paint();
                After::Nothing
            });
            let mut ps = std::mem::zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_SETCURSOR if (lparam as u32 & 0xFFFF) == HTCLIENT => {
            let mut at = POINT::default();
            let cursor = if GetCursorPos(&mut at) != 0 {
                SESSION.with(|slot| slot.borrow().as_ref().map(|session| session.cursor(at)))
            } else {
                None
            };
            return match cursor {
                Some(cursor) => {
                    SetCursor(LoadCursorW(null_mut(), cursor));
                    1
                }
                None => DefWindowProcW(hwnd, msg, wparam, lparam),
            };
        }
        WM_OCR_DONE => with_session(|session| {
            session.take_ocr_answers();
            After::Nothing
        }),
        WM_MOUSEWHEEL => with_session(|session| {
            let delta = (wparam >> 16) as i16 as i32;
            session.scroll_ocr(-delta * session.ocr_page / 360)
        }),
        WM_KEYDOWN => with_session(|session| session.key(wparam as u16)),
        WM_MOUSEMOVE => with_session(|session| {
            session.pointer_moved(lparam_point(lparam));
            After::Nothing
        }),
        WM_LBUTTONDOWN => with_session(|session| session.press(lparam_point(lparam))),
        WM_LBUTTONUP => {
            ReleaseCapture();
            with_session(|session| {
                session.release(lparam_point(lparam));
                After::Nothing
            })
        }
        WM_RBUTTONDOWN => with_session(OverlaySession::right_click),
        WM_NCDESTROY => {
            let closed = SESSION.with(|slot| slot.borrow_mut().take());
            drop(closed);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    };
    finish(hwnd, after);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_overflow_is_measured_past_the_panel_at_each_scale() {
        let hdc = unsafe { CreateCompatibleDC(null_mut()) };
        assert!(!hdc.is_null());
        let flags = DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_CALCRECT;
        for scale in [1.0, 1.5, 2.0] {
            let p = |v| px(v, scale);
            let panel = RECT { left: 0, top: 0, right: p(320), bottom: p(118) };
            let height = |text| unsafe { draw_text(hdc, panel, text, WHITE, p(13), flags) };
            assert!((1..panel.bottom).contains(&height("One line")));
            assert!(height(&"A wrapped paragraph with many words. ".repeat(100)) > panel.bottom);
        }
        unsafe { DeleteDC(hdc) };
    }
}
