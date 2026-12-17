//! Native Win32 full-virtual-screen frozen capture, HiDPI selection overlay, and Fluent floating
//! toolbar. Runs without spinning up a WebView2 window so screenshots open instantaneously and keep
//! idle memory minimal.

use super::{
    current_settings, encode, filename, update_settings, ScreenshotPreset, ScreenshotScale,
    ScreenshotSettings,
};
use crate::{clock, device::Shared, ocr::OcrResult, resident};
use image::{DynamicImage, RgbaImage};
use selfecho_core::api::{Device, FilePreview};
use std::{
    cell::RefCell,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::Arc,
};
use tauri::{AppHandle, Manager};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{
                BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
                CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
                Ellipse, EndPaint, FillRect, GetDC, GetStockObject, InvalidateRect,
                MonitorFromPoint, Rectangle, ReleaseDC, RoundRect, SelectObject, SetBkMode,
                SetTextColor, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
                DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
                DT_WORDBREAK, MONITOR_DEFAULTTONEAREST, NULL_BRUSH, PS_SOLID, SRCCOPY, TRANSPARENT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_RETURN,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, EnumWindows, GetSystemMetrics, GetWindowLongW, IsIconic,
                IsWindowVisible, LoadCursorW, PostMessageW, RegisterClassW, SetCursor,
                SetForegroundWindow, ShowWindow, TrackPopupMenu, CS_HREDRAW, CS_VREDRAW,
                GWL_EXSTYLE, GWL_STYLE, IDC_ARROW, IDC_CROSS, MF_CHECKED, MF_SEPARATOR, MF_STRING,
                SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
                SW_SHOW, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, WM_APP, WM_ERASEBKGND,
                WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
                WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
            },
        },
    },
};

const WM_OCR_DONE: u32 = WM_APP + 41;

thread_local! {
    static SESSION: RefCell<Option<Box<OverlaySession>>> = const { RefCell::new(None) };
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragState {
    Idle,
    Drawing { start: POINT },
    Moving { start: POINT, initial: RECT },
}

struct OverlaySession {
    app: AppHandle,
    hwnd: HWND,
    desktop: CapturedDesktop,
    settings: ScreenshotSettings,
    devices: Vec<Device>,
    selection: Option<RECT>,
    hovered: Option<RECT>,
    drag: DragState,
    pointer: POINT,
    buttons: Vec<ToolbarButton>,
    ocr_open: bool,
    ocr_loading: bool,
    ocr_markdown_mode: bool,
    ocr_result: Option<OcrResult>,
    ocr_error: Option<String>,
    pending_ocr: Arc<std::sync::Mutex<Option<Result<Option<OcrResult>, String>>>>,
}

pub fn start_capture(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        if SESSION.with(|s| s.borrow().is_some()) {
            return;
        }
        let devices = handle
            .state::<Shared>()
            .core()
            .and_then(|c| c.devices().ok())
            .unwrap_or_default();
        let desktop = match capture_virtual_desktop() {
            Ok(d) => d,
            Err(error) => {
                resident::problem(&handle, error);
                return;
            }
        };
        if let Err(error) = open_overlay(handle.clone(), desktop, devices) {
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
        let ok = BitBlt(mem_dc, 0, 0, width, height, screen_dc, origin_x, origin_y, SRCCOPY | CAPTUREBLT);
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

        // Pre-dimmed background (~56% brightness) for instant crisp scrim rendering.
        let mut dimmed_bgra = bgra.clone();
        for px in dimmed_bgra.chunks_exact_mut(4) {
            px[0] = ((u16::from(px[0]) * 145) >> 8) as u8;
            px[1] = ((u16::from(px[1]) * 145) >> 8) as u8;
            px[2] = ((u16::from(px[2]) * 145) >> 8) as u8;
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
    devices: Vec<Device>,
) -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = w!("selfEchoScreenshotOverlay");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpszClassName: class_name,
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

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

        let session = Box::new(OverlaySession {
            app,
            hwnd,
            desktop,
            settings: current_settings(),
            devices,
            selection: None,
            hovered: None,
            drag: DragState::Idle,
            pointer: POINT { x: 0, y: 0 },
            buttons: Vec::new(),
            ocr_open: false,
            ocr_loading: false,
            ocr_markdown_mode: true,
            ocr_result: None,
            ocr_error: None,
            pending_ocr: Arc::new(std::sync::Mutex::new(None)),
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
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 && dpi_x > 0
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
                // BGRA -> RGBA (opaque)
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

    fn close(&self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }

    fn start_instant_ocr(&mut self) {
        let Some(rect) = self.selection else { return };
        let Some(rgba) = self.crop_rgba(rect) else { return };
        self.ocr_open = true;
        self.ocr_loading = true;
        self.ocr_error = None;
        let slot = Arc::clone(&self.pending_ocr);
        let hwnd_raw = self.hwnd as isize;
        let lang = self.settings.ocr_language.clone();
        std::thread::spawn(move || {
            let res = crate::ocr::recognize_rgba(rgba.width(), rgba.height(), rgba.as_raw(), lang.as_deref());
            *slot.lock().expect("ocr result lock") = Some(res);
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_OCR_DONE, 0, 0);
            }
        });
        self.invalidate();
    }

    fn finish_instant_ocr(&mut self) {
        self.ocr_loading = false;
        let taken = self.pending_ocr.lock().expect("ocr result lock").take();
        match taken {
            Some(Ok(Some(res))) => {
                self.ocr_result = Some(res);
                self.ocr_error = None;
            }
            Some(Ok(None)) => {
                self.ocr_result = None;
                self.ocr_error = Some("No text was detected in this selection.".into());
            }
            Some(Err(err)) => {
                self.ocr_result = None;
                self.ocr_error = Some(err);
            }
            None => {}
        }
        self.invalidate();
    }

    fn send_image(&self, to: Option<String>) {
        let Some(rect) = self.selection else { return };
        let Some(rgba) = self.crop_rgba(rect) else { return };
        let dpi_scale = self.dpi_scale_for(rect);
        let settings = self.settings.clone();
        let cached_ocr = self.ocr_result.clone();
        let app = self.app.clone();
        self.close();

        tauri::async_runtime::spawn(async move {
            let shared = app.state::<Shared>().inner().clone();
            let core = match crate::device::core(&shared) {
                Ok(c) => c,
                Err(e) => return resident::problem(&app, e),
            };
            let result = crate::background(move || -> Result<(), String> {
                let dynamic = DynamicImage::ImageRgba8(rgba.clone());
                let encoded = encode(&dynamic, dpi_scale, &settings)?;
                let preview = crate::preview::of_image(&dynamic, "the screenshot")?;
                let name = filename(clock::local(clock::now_ms()?)?, encoded.extension);
                let sent = core
                    .send_data(name, encoded.bytes, Some(FilePreview::Image(preview)), to)
                    .map_err(|e| e.to_string())?;
                if let Some(ocr) = cached_ocr {
                    let _ = core.set_image_ocr(sent.id, Some(ocr.text), Some(ocr.markdown));
                } else if settings.auto_ocr_screenshots {
                    if let Ok(Some(ocr)) = crate::ocr::recognize_rgba(
                        rgba.width(),
                        rgba.height(),
                        rgba.as_raw(),
                        settings.ocr_language.as_deref(),
                    ) {
                        let _ = core.set_image_ocr(sent.id, Some(ocr.text), Some(ocr.markdown));
                    }
                }
                Ok(())
            })
            .await;
            match result {
                Ok(Ok(())) => {}
                Ok(Err(err)) | Err(err) => resident::problem(&app, err),
            }
        });
    }

    fn copy_image(&self) {
        let Some(rect) = self.selection else { return };
        let Some(rgba) = self.crop_rgba(rect) else { return };
        let dpi_scale = self.dpi_scale_for(rect);
        let settings = self.settings.clone();
        let app = self.app.clone();
        self.close();

        tauri::async_runtime::spawn(async move {
            let res = crate::background(move || -> Result<(), String> {
                let dynamic = DynamicImage::ImageRgba8(rgba);
                let encoded = encode(&dynamic, dpi_scale, &settings)?;
                let decoded = image::load_from_memory(&encoded.bytes)
                    .map_err(|e| format!("Could not prepare clipboard image: {e}"))?
                    .to_rgba8();
                let mut clip =
                    arboard::Clipboard::new().map_err(|e| format!("Could not open clipboard: {e}"))?;
                clip.set_image(arboard::ImageData {
                    width: decoded.width() as usize,
                    height: decoded.height() as usize,
                    bytes: std::borrow::Cow::Owned(decoded.into_raw()),
                })
                .map_err(|e| format!("Could not copy screenshot: {e}"))
            })
            .await;
            match res {
                Ok(Ok(())) => {}
                Ok(Err(err)) | Err(err) => resident::problem(&app, err),
            }
        });
    }

    fn copy_text(&self, text: String) {
        if let Err(err) = crate::files::copy_text(&self.app, text) {
            resident::problem(&self.app, err);
        }
    }

    fn send_text(&self, text: String) {
        let app = self.app.clone();
        self.close();
        tauri::async_runtime::spawn(async move {
            let shared = app.state::<Shared>().inner().clone();
            let res = crate::device::core(&shared)
                .and_then(|core| core.send_text(text, None).map_err(|e| e.to_string()));
            if let Err(err) = res {
                resident::problem(&app, err);
            }
        });
    }

    fn open_quality_menu(&mut self, anchor: POINT) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let flag = |on: bool| MF_STRING | if on { MF_CHECKED } else { 0 };
            AppendMenuW(menu, flag(self.settings.scale == ScreenshotScale::Native), 1, wide("Native (HiDPI)").as_ptr());
            AppendMenuW(menu, flag(self.settings.scale == ScreenshotScale::Logical1x), 2, wide("Standard (1x)").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, flag(self.settings.preset == ScreenshotPreset::Lossless), 10, wide("Lossless (PNG)").as_ptr());
            AppendMenuW(menu, flag(self.settings.preset == ScreenshotPreset::High), 11, wide("High (JPEG 92%)").as_ptr());
            AppendMenuW(menu, flag(self.settings.preset == ScreenshotPreset::Balanced), 12, wide("Balanced (JPEG 80%)").as_ptr());
            AppendMenuW(menu, flag(self.settings.preset == ScreenshotPreset::Compact), 13, wide("Compact (JPEG 65%)").as_ptr());

            let screen_x = self.desktop.origin_x + anchor.x;
            let screen_y = self.desktop.origin_y + anchor.y;
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
                screen_x,
                screen_y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);

            let mut next = self.settings.clone();
            match cmd {
                1 => next.scale = ScreenshotScale::Native,
                2 => next.scale = ScreenshotScale::Logical1x,
                10 => next.preset = ScreenshotPreset::Lossless,
                11 => {
                    next.preset = ScreenshotPreset::High;
                    next.jpeg_quality = 92;
                }
                12 => {
                    next.preset = ScreenshotPreset::Balanced;
                    next.jpeg_quality = 80;
                }
                13 => {
                    next.preset = ScreenshotPreset::Compact;
                    next.jpeg_quality = 65;
                }
                _ => return,
            }
            if let Ok(saved) = update_settings(next) {
                self.settings = saved;
                self.invalidate();
            }
        }
    }

    fn open_send_menu(&self, anchor: POINT) {
        let others: Vec<&Device> = self.devices.iter().filter(|d| !d.is_this).collect();
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            AppendMenuW(menu, MF_STRING, 1, wide("Everyone").as_ptr());
            if !others.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                for (idx, device) in others.iter().enumerate() {
                    let label = if device.online {
                        format!("{} (online)", device.name)
                    } else {
                        device.name.clone()
                    };
                    AppendMenuW(menu, MF_STRING, idx + 2, wide(&label).as_ptr());
                }
            }
            let screen_x = self.desktop.origin_x + anchor.x;
            let screen_y = self.desktop.origin_y + anchor.y;
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
                screen_x,
                screen_y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);

            if cmd == 1 {
                self.send_image(None);
            } else if cmd >= 2 {
                if let Some(device) = others.get((cmd - 2) as usize) {
                    self.send_image(Some(device.id.clone()));
                }
            }
        }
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

            // 1. Draw pre-dimmed desktop background.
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
            let active = self.selection.or(self.hovered);
            if let Some(r) = active {
                // 2. Blit crisp undimmed original pixels inside the selection rect.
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

                // 3. Crisp Fluent accent border (#005FB8 -> BGR 0x00B85F00).
                let pen = CreatePen(PS_SOLID, if self.selection.is_some() { 2 } else { 1 }, 0x00B8_5F00);
                let old_pen = SelectObject(mem, pen);
                let null_brush = GetStockObject(NULL_BRUSH);
                let old_brush = SelectObject(mem, null_brush);
                Rectangle(mem, r.left, r.top, r.right, r.bottom);
                SelectObject(mem, old_brush);
                SelectObject(mem, old_pen);
                DeleteObject(pen);

                if let Some(sel) = self.selection {
                    self.draw_handles(mem, sel);
                    self.draw_size_badge(mem, sel);
                    if self.drag == DragState::Idle {
                        self.draw_toolbar(mem, sel);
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

    unsafe fn draw_handles(&self, hdc: *mut std::ffi::c_void, r: RECT) {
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
        let brush = CreateSolidBrush(0x00FF_FFFF);
        let pen = CreatePen(PS_SOLID, 2, 0x00B8_5F00);
        let old_b = SelectObject(hdc, brush);
        let old_p = SelectObject(hdc, pen);
        for (x, y) in pts {
            Ellipse(hdc, x - 4, y - 4, x + 5, y + 5);
        }
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(brush);
        DeleteObject(pen);
    }

    unsafe fn draw_size_badge(&self, hdc: *mut std::ffi::c_void, r: RECT) {
        let dpi = self.dpi_scale_for(r);
        let scale_factor = if self.settings.scale == ScreenshotScale::Native { 1.0 } else { 1.0 / dpi.max(1.0) };
        let px_w = (((r.right - r.left) as f32 * scale_factor).round() as i32).max(1);
        let px_h = (((r.bottom - r.top) as f32 * scale_factor).round() as i32).max(1);
        let scale_label = if self.settings.scale == ScreenshotScale::Native {
            format!("{}% HiDPI", (dpi * 100.0).round() as i32)
        } else {
            "1x Logical".into()
        };
        let label = format!("{px_w} x {px_h} px · {scale_label}");
        let badge_w = 210;
        let badge_h = 26;
        let bx = r.left.clamp(8, (self.desktop.width - badge_w - 8).max(8));
        let by = if r.top >= badge_h + 10 { r.top - badge_h - 8 } else { r.top + 8 };
        let box_rect = RECT { left: bx, top: by, right: bx + badge_w, bottom: by + badge_h };
        draw_rounded_pill(hdc, box_rect, 0x0024_2424, 0x004A_4A4A, &label, 0x00FF_FFFF, 14);
    }

    unsafe fn draw_toolbar(&mut self, hdc: *mut std::ffi::c_void, r: RECT) {
        let dpi = self.dpi_scale_for(r);
        let scale_text = if self.settings.scale == ScreenshotScale::Native {
            format!("{}%", (dpi * 100.0).round() as i32)
        } else {
            "1x".into()
        };
        let quality_label = if self.settings.is_lossless() {
            format!("PNG · {scale_text} ▾")
        } else {
            format!("JPG {}% · {scale_text} ▾", self.settings.effective_jpeg_quality())
        };

        let bar_h = 38;
        let bar_w = 408;
        let bx = (r.right - bar_w).clamp(10, (self.desktop.width - bar_w - 10).max(10));
        let by = if r.bottom + bar_h + 12 <= self.desktop.height {
            r.bottom + 10
        } else if r.top >= bar_h + 12 {
            r.top - bar_h - 10
        } else {
            (r.bottom - bar_h - 10).max(10)
        };
        let bar = RECT { left: bx, top: by, right: bx + bar_w, bottom: by + bar_h };
        draw_rounded_pill(hdc, bar, 0x0026_2626, 0x0048_4848, "", 0x00FF_FFFF, 14);

        let mut x = bx + 6;
        let pad_y = 5;
        let mut add_btn = |hit: ToolbarHit, w: i32, bg: u32, fg: u32, text: &str| {
            let rect = RECT { left: x, top: by + pad_y, right: x + w, bottom: by + bar_h - pad_y };
            draw_rounded_pill(hdc, rect, bg, bg, text, fg, 14);
            self.buttons.push(ToolbarButton { hit, rect });
            x += w + 6;
        };

        add_btn(ToolbarHit::Quality, 118, 0x0036_3636, 0x00FF_FFFF, &quality_label);
        add_btn(ToolbarHit::Ocr, 78, 0x0036_3636, 0x00FF_FFFF, "OCR / MD");
        add_btn(ToolbarHit::Copy, 56, 0x0036_3636, 0x00FF_FFFF, "Copy");
        // Concise "Send" button + split dropdown chevron for direct single-device send.
        add_btn(ToolbarHit::Send, 66, 0x00B8_5F00, 0x00FF_FFFF, "Send");
        x -= 4;
        add_btn(ToolbarHit::SendMenu, 26, 0x00A0_5200, 0x00FF_FFFF, "▾");
        add_btn(ToolbarHit::Cancel, 28, 0x0036_3636, 0x00CC_CCCC, "✕");

        if self.ocr_open {
            self.draw_ocr_panel(hdc, bar);
        }
    }

    unsafe fn draw_ocr_panel(&mut self, hdc: *mut std::ffi::c_void, bar: RECT) {
        let pw = 360;
        let ph = 220;
        let px = bar.left.clamp(10, (self.desktop.width - pw - 10).max(10));
        let py = if bar.bottom + ph + 10 <= self.desktop.height {
            bar.bottom + 8
        } else {
            (bar.top - ph - 8).max(10)
        };
        let panel = RECT { left: px, top: py, right: px + pw, bottom: py + ph };
        draw_rounded_pill(hdc, panel, 0x0022_2222, 0x004C_4C4C, "", 0x00FF_FFFF, 14);

        let mode_label = if self.ocr_markdown_mode { "Mode: Markdown" } else { "Mode: Plain" };
        let toggle_rect = RECT { left: px + pw - 124, top: py + 10, right: px + pw - 12, bottom: py + 34 };
        draw_rounded_pill(hdc, toggle_rect, 0x0036_3636, 0x004C_4C4C, mode_label, 0x00FF_FFFF, 13);
        self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrToggleMode, rect: toggle_rect });

        let title_rect = RECT { left: px + 14, top: py + 12, right: px + pw - 130, bottom: py + 34 };
        draw_text(hdc, title_rect, "Recognized text (Windows OCR)", 0x00EE_EEEE, 14, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        let body_rect = RECT { left: px + 12, top: py + 42, right: px + pw - 12, bottom: py + ph - 48 };
        let body_bg = CreateSolidBrush(0x0018_1818);
        FillRect(hdc, &body_rect, body_bg);
        DeleteObject(body_bg);

        let body_text = if self.ocr_loading {
            "Recognizing offline…".to_owned()
        } else if let Some(err) = &self.ocr_error {
            err.clone()
        } else if let Some(res) = &self.ocr_result {
            if self.ocr_markdown_mode { res.markdown.clone() } else { res.text.clone() }
        } else {
            String::new()
        };
        let text_pad = RECT {
            left: body_rect.left + 8,
            top: body_rect.top + 6,
            right: body_rect.right - 8,
            bottom: body_rect.bottom - 6,
        };
        draw_text(hdc, text_pad, &body_text, 0x00E8_E8E8, 13, DT_LEFT | DT_WORDBREAK);

        if self.ocr_result.is_some() {
            let y1 = py + ph - 38;
            let y2 = py + ph - 10;
            let b1 = RECT { left: px + 12, top: y1, right: px + 128, bottom: y2 };
            let b2 = RECT { left: px + 136, top: y1, right: px + 224, bottom: y2 };
            let b3 = RECT { left: px + 232, top: y1, right: px + pw - 12, bottom: y2 };
            draw_rounded_pill(hdc, b1, 0x00B8_5F00, 0x00B8_5F00, "Copy Markdown", 0x00FF_FFFF, 13);
            draw_rounded_pill(hdc, b2, 0x0036_3636, 0x004C_4C4C, "Copy text", 0x00FF_FFFF, 13);
            draw_rounded_pill(hdc, b3, 0x0036_3636, 0x004C_4C4C, "Send text", 0x00FF_D080, 13);
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrCopyMd, rect: b1 });
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrCopyText, rect: b2 });
            self.buttons.push(ToolbarButton { hit: ToolbarHit::OcrSendText, rect: b3 });
        }
    }
}

unsafe fn draw_rounded_pill(
    hdc: *mut std::ffi::c_void,
    r: RECT,
    fill_bgr: u32,
    border_bgr: u32,
    text: &str,
    fg_bgr: u32,
    font_px: i32,
) {
    let brush = CreateSolidBrush(fill_bgr);
    let pen = CreatePen(PS_SOLID, 1, border_bgr);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    RoundRect(hdc, r.left, r.top, r.right, r.bottom, 10, 10);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
    if !text.is_empty() {
        draw_text(hdc, r, text, fg_bgr, font_px, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }
}

unsafe fn draw_text(
    hdc: *mut std::ffi::c_void,
    mut r: RECT,
    text: &str,
    fg_bgr: u32,
    font_px: i32,
    flags: u32,
) {
    let font = CreateFontW(
        -font_px,
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        w!("Segoe UI"),
    );
    let old_f = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, fg_bgr);
    let wide_text = wide(text);
    DrawTextW(hdc, wide_text.as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
    SelectObject(hdc, old_f);
    DeleteObject(font);
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

fn point_in_rect(p: POINT, r: RECT) -> bool {
    p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom
}

fn lparam_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            SESSION.with(|slot| {
                if let Some(session) = slot.borrow_mut().as_mut() {
                    session.paint();
                }
            });
            let mut ps = std::mem::zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            0
        }
        WM_OCR_DONE => {
            SESSION.with(|slot| {
                if let Some(session) = slot.borrow_mut().as_mut() {
                    session.finish_instant_ocr();
                }
            });
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            SESSION.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(session) = borrow.as_mut() else { return };
                if vk == VK_ESCAPE {
                    if session.ocr_open {
                        session.ocr_open = false;
                        session.invalidate();
                    } else {
                        session.close();
                    }
                } else if vk == VK_RETURN && session.selection.is_some() {
                    session.send_image(None);
                } else if vk == b'C' as u16
                    && (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0
                    && session.selection.is_some()
                {
                    session.copy_image();
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let pt = lparam_point(lparam);
            SESSION.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(session) = borrow.as_mut() else { return };
                session.pointer = pt;
                match session.drag {
                    DragState::Idle => {
                        if session.buttons.iter().any(|b| point_in_rect(pt, b.rect)) {
                            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
                            return;
                        }
                        if session.selection.is_none() {
                            let next = session.desktop.window_rects.iter().copied().find(|r| point_in_rect(pt, *r));
                            if next.map(|r| (r.left, r.top, r.right, r.bottom))
                                != session.hovered.map(|r| (r.left, r.top, r.right, r.bottom))
                            {
                                session.hovered = next;
                                session.invalidate();
                            }
                            SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                        }
                    }
                    DragState::Drawing { start } => {
                        let r = RECT {
                            left: start.x.min(pt.x).clamp(0, session.desktop.width),
                            top: start.y.min(pt.y).clamp(0, session.desktop.height),
                            right: start.x.max(pt.x).clamp(0, session.desktop.width),
                            bottom: start.y.max(pt.y).clamp(0, session.desktop.height),
                        };
                        if r.right - r.left >= 4 || r.bottom - r.top >= 4 {
                            session.selection = Some(r);
                            session.hovered = None;
                            session.invalidate();
                        }
                    }
                    DragState::Moving { start, initial } => {
                        let dx = pt.x - start.x;
                        let dy = pt.y - start.y;
                        let w = initial.right - initial.left;
                        let h = initial.bottom - initial.top;
                        let left = (initial.left + dx).clamp(0, (session.desktop.width - w).max(0));
                        let top = (initial.top + dy).clamp(0, (session.desktop.height - h).max(0));
                        session.selection = Some(RECT { left, top, right: left + w, bottom: top + h });
                        session.invalidate();
                    }
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let pt = lparam_point(lparam);
            let mut action = None;
            SESSION.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(session) = borrow.as_mut() else { return };
                if let Some(btn) = session.buttons.iter().find(|b| point_in_rect(pt, b.rect)) {
                    action = Some((btn.hit, POINT { x: btn.rect.left, y: btn.rect.bottom }));
                    return;
                }
                if let Some(sel) = session.selection {
                    if point_in_rect(pt, sel) {
                        session.drag = DragState::Moving { start: pt, initial: sel };
                        session.ocr_open = false;
                        SetCapture(hwnd);
                        session.invalidate();
                        return;
                    }
                }
                session.ocr_open = false;
                session.ocr_result = None;
                session.ocr_error = None;
                session.drag = DragState::Drawing { start: pt };
                SetCapture(hwnd);
                session.invalidate();
            });

            if let Some((hit, anchor)) = action {
                SESSION.with(|slot| {
                    let mut borrow = slot.borrow_mut();
                    let Some(session) = borrow.as_mut() else { return };
                    match hit {
                        ToolbarHit::Quality => session.open_quality_menu(anchor),
                        ToolbarHit::Ocr => {
                            if session.ocr_open {
                                session.ocr_open = false;
                                session.invalidate();
                            } else if session.ocr_result.is_some() {
                                session.ocr_open = true;
                                session.invalidate();
                            } else {
                                session.start_instant_ocr();
                            }
                        }
                        ToolbarHit::Copy => session.copy_image(),
                        ToolbarHit::Send => session.send_image(None),
                        ToolbarHit::SendMenu => session.open_send_menu(anchor),
                        ToolbarHit::Cancel => session.close(),
                        ToolbarHit::OcrToggleMode => {
                            session.ocr_markdown_mode = !session.ocr_markdown_mode;
                            session.invalidate();
                        }
                        ToolbarHit::OcrCopyMd => {
                            if let Some(res) = &session.ocr_result {
                                session.copy_text(res.markdown.clone());
                            }
                        }
                        ToolbarHit::OcrCopyText => {
                            if let Some(res) = &session.ocr_result {
                                session.copy_text(res.text.clone());
                            }
                        }
                        ToolbarHit::OcrSendText => {
                            if let Some(res) = &session.ocr_result {
                                let text = if session.ocr_markdown_mode {
                                    res.markdown.clone()
                                } else {
                                    res.text.clone()
                                };
                                session.send_text(text);
                            }
                        }
                    }
                });
            }
            0
        }
        WM_LBUTTONUP => {
            let pt = lparam_point(lparam);
            ReleaseCapture();
            SESSION.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(session) = borrow.as_mut() else { return };
                if let DragState::Drawing { start } = session.drag {
                    if (pt.x - start.x).abs() < 5 && (pt.y - start.y).abs() < 5 {
                        if let Some(win_rect) = session.hovered.take() {
                            session.selection = Some(win_rect);
                        } else {
                            session.selection = None;
                        }
                    }
                }
                session.drag = DragState::Idle;
                session.invalidate();
            });
            0
        }
        WM_RBUTTONDOWN => {
            SESSION.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(session) = borrow.as_mut() else { return };
                if session.selection.is_some() {
                    session.selection = None;
                    session.ocr_open = false;
                    session.ocr_result = None;
                    session.invalidate();
                } else {
                    session.close();
                }
            });
            0
        }
        WM_NCDESTROY => {
            SESSION.with(|slot| {
                *slot.borrow_mut() = None;
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
