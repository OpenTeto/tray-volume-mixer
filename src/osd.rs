use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DeleteDC, DeleteObject, DrawTextW, EndPaint, FW_MEDIUM, FW_SEMIBOLD,
    InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW,
    DrawIconEx, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HICON, HWND_TOPMOST, KillTimer,
    LWA_ALPHA, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SPI_GETWORKAREA, SW_HIDE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, WM_APP, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

const OSD_W: i32 = 196;
const OSD_H: i32 = 44;
const OSD_MARGIN: i32 = 14;
const MAX_ALPHA: u8 = 238;
const HOLD_MS: u128 = 1350;
const FADE_MS: u128 = 260;
const TIMER_ID: usize = 1;

const WM_OSD_SHOW: u32 = WM_APP + 30;
const WM_OSD_QUIT: u32 = WM_APP + 31;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[derive(Debug, Clone)]
pub struct OsdData {
    pub display_name: String,
    pub exe_path: Option<String>,
    pub volume: f32,
    pub muted: bool,
    pub muted_label: String,
}

#[derive(Clone)]
pub struct OsdOverlay {
    hwnd_raw: isize,
    pending: Arc<Mutex<Option<OsdData>>>,
}

impl OsdOverlay {
    pub fn spawn() -> Option<Self> {
        let pending: Arc<Mutex<Option<OsdData>>> = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel::<Option<isize>>();
        let pending_bg = Arc::clone(&pending);

        thread::Builder::new()
            .name("win32-osd-overlay".into())
            .spawn(move || osd_thread_main(tx, pending_bg))
            .ok()?;

        let hwnd_raw = rx.recv().ok()??;
        Some(Self { hwnd_raw, pending })
    }

    pub fn show(&self, data: OsdData) {
        if let Ok(mut guard) = self.pending.lock() {
            *guard = Some(data);
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd_raw as *mut core::ffi::c_void)),
                WM_OSD_SHOW,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn shutdown(&self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd_raw as *mut core::ffi::c_void)),
                WM_OSD_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

struct OsdWindowState {
    pending: Arc<Mutex<Option<OsdData>>>,
    current: Option<OsdData>,
    shown_at: Option<Instant>,
    icon_cache: HashMap<String, Option<HICON>>,
}

impl Drop for OsdWindowState {
    fn drop(&mut self) {
        for hicon in self.icon_cache.values().flatten() {
            unsafe {
                let _ = DestroyIcon(*hicon);
            }
        }
    }
}

impl OsdWindowState {
    fn get_or_load_icon(&mut self, exe_path: Option<&str>) -> Option<HICON> {
        let path = exe_path?.trim();
        if path.is_empty() {
            return None;
        }
        let key = path.to_ascii_lowercase();
        if let Some(cached) = self.icon_cache.get(&key) {
            return *cached;
        }

        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut sfi = SHFILEINFOW::default();
        let ret = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut sfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON,
            )
        };

        let icon = if ret != 0 && !sfi.hIcon.is_invalid() {
            Some(sfi.hIcon)
        } else {
            None
        };
        self.icon_cache.insert(key, icon);
        icon
    }
}

fn osd_thread_main(tx: mpsc::Sender<Option<isize>>, pending: Arc<Mutex<Option<OsdData>>>) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    let hwnd = match unsafe { create_osd_window(pending) } {
        Some(h) => h,
        None => {
            let _ = tx.send(None);
            if com_ok {
                unsafe { CoUninitialize() };
            }
            return;
        }
    };

    let _ = tx.send(Some(hwnd.0 as isize));

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if com_ok {
        unsafe { CoUninitialize() };
    }
}

unsafe fn create_osd_window(pending: Arc<Mutex<Option<OsdData>>>) -> Option<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None).ok()? };
    let class_name = w!("TrayVolumeMixerOsdClass");

    let wc = WNDCLASSW {
        lpfnWndProc: Some(osd_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let ex_style = WS_EX_TOPMOST
        | WS_EX_TOOLWINDOW
        | WS_EX_NOACTIVATE
        | WS_EX_TRANSPARENT
        | WS_EX_LAYERED;

    let (x, y) = get_bottom_right_pos();

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            w!("Volume OSD"),
            WS_POPUP,
            x,
            y,
            OSD_W,
            OSD_H,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;

    let state = Box::new(OsdWindowState {
        pending,
        current: None,
        shown_at: None,
        icon_cache: HashMap::new(),
    });
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let rgn = CreateRoundRectRgn(0, 0, OSD_W + 1, OSD_H + 1, 12, 12);
        if !rgn.is_invalid() && SetWindowRgn(hwnd, Some(rgn), false) == 0 {
            let _ = DeleteObject(rgn.into());
        }
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), MAX_ALPHA, LWA_ALPHA);
    }

    Some(hwnd)
}

fn get_bottom_right_pos() -> (i32, i32) {
    let mut work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok && work.right > OSD_W && work.bottom > OSD_H {
        (work.right - OSD_W - OSD_MARGIN, work.bottom - OSD_H - OSD_MARGIN)
    } else {
        (24, 24)
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_OSD_SHOW => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OsdWindowState };
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let incoming = state.pending.lock().ok().and_then(|mut g| g.take());
                if let Some(data) = incoming {
                    state.current = Some(data);
                    state.shown_at = Some(Instant::now());

                    let (x, y) = get_bottom_right_pos();
                    unsafe {
                        let _ =
                            SetLayeredWindowAttributes(hwnd, COLORREF(0), MAX_ALPHA, LWA_ALPHA);
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            x,
                            y,
                            OSD_W,
                            OSD_H,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        SetTimer(Some(hwnd), TIMER_ID, 16, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OsdWindowState };
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if let Some(shown_at) = state.shown_at {
                    let elapsed = shown_at.elapsed().as_millis();
                    if elapsed >= HOLD_MS + FADE_MS {
                        state.shown_at = None;
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_ID);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    } else if elapsed > HOLD_MS {
                        let fade_progress = (elapsed - HOLD_MS) as f32 / FADE_MS as f32;
                        let alpha = ((1.0 - fade_progress).clamp(0.0, 1.0) * MAX_ALPHA as f32)
                            .round() as u8;
                        unsafe {
                            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OsdWindowState };
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                unsafe { paint_osd(hdc, state) };
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_OSD_QUIT => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OsdWindowState };
            if !ptr.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe fn paint_osd(hdc: windows::Win32::Graphics::Gdi::HDC, state: &mut OsdWindowState) {
    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let mem_bmp = unsafe { CreateCompatibleBitmap(hdc, OSD_W, OSD_H) };
    let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };

    // Neutral matte dark charcoal surface + hairline border
    let bg_brush = unsafe { CreateSolidBrush(rgb(26, 26, 29)) };
    let border_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(50, 50, 55)) };
    let old_brush = unsafe { SelectObject(mem_dc, bg_brush.into()) };
    let old_pen = unsafe { SelectObject(mem_dc, border_pen.into()) };
    let _ = unsafe { RoundRect(mem_dc, 0, 0, OSD_W, OSD_H, 11, 11) };
    unsafe {
        SelectObject(mem_dc, old_brush);
        SelectObject(mem_dc, old_pen);
        let _ = DeleteObject(bg_brush.into());
        let _ = DeleteObject(border_pen.into());
    }

    let Some(data) = state.current.clone() else {
        let _ = unsafe { BitBlt(hdc, 0, 0, OSD_W, OSD_H, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe {
            SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(mem_bmp.into());
            let _ = DeleteDC(mem_dc);
        }
        return;
    };

    // Compact 18x18 app icon on the left
    if let Some(hicon) = state.get_or_load_icon(data.exe_path.as_deref()) {
        let _ = unsafe { DrawIconEx(mem_dc, 12, 13, hicon, 18, 18, 0, None, DI_NORMAL) };
    } else {
        unsafe { draw_fallback_icon(mem_dc, 12, 13, data.muted) };
    }

    let _ = unsafe { SetBkMode(mem_dc, TRANSPARENT) };

    let name_font = unsafe {
        CreateFontW(
            -12,
            0,
            0,
            0,
            FW_MEDIUM.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI"),
        )
    };
    let val_font = unsafe {
        CreateFontW(
            -12,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI"),
        )
    };

    // Top row: App name + %XX / Sessiz
    let old_font = unsafe { SelectObject(mem_dc, name_font.into()) };
    unsafe { SetTextColor(mem_dc, rgb(228, 228, 232)) };
    let mut name_wide: Vec<u16> = data.display_name.encode_utf16().collect();
    let mut name_rect = RECT {
        left: 38,
        top: 8,
        right: OSD_W - 48,
        bottom: 23,
    };
    let _ = unsafe {
        DrawTextW(
            mem_dc,
            &mut name_wide,
            &mut name_rect,
            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        )
    };

    unsafe { SelectObject(mem_dc, val_font.into()) };
    let pct = (data.volume * 100.0).round().clamp(0.0, 100.0) as u32;
    let (val_text, val_color) = if data.muted {
        (data.muted_label.clone(), rgb(180, 110, 110))
    } else {
        (format!("{pct}%"), rgb(200, 200, 206))
    };
    unsafe { SetTextColor(mem_dc, val_color) };
    let mut val_wide: Vec<u16> = val_text.encode_utf16().collect();
    let mut val_rect = RECT {
        left: OSD_W - 50,
        top: 8,
        right: OSD_W - 12,
        bottom: 23,
    };
    let _ = unsafe {
        DrawTextW(
            mem_dc,
            &mut val_wide,
            &mut val_rect,
            DT_RIGHT | DT_SINGLELINE | DT_NOPREFIX,
        )
    };

    unsafe {
        SelectObject(mem_dc, old_font);
        let _ = DeleteObject(name_font.into());
        let _ = DeleteObject(val_font.into());
    }

    // Minimalist thin 5px bar
    let bar_left = 38;
    let bar_top = 29;
    let bar_right = OSD_W - 12;
    let bar_bottom = 34;
    let bar_width = bar_right - bar_left;

    let track_brush = unsafe { CreateSolidBrush(rgb(52, 52, 57)) };
    let track_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(52, 52, 57)) };
    let ob = unsafe { SelectObject(mem_dc, track_brush.into()) };
    let op = unsafe { SelectObject(mem_dc, track_pen.into()) };
    let _ = unsafe { RoundRect(mem_dc, bar_left, bar_top, bar_right, bar_bottom, 5, 5) };
    unsafe {
        SelectObject(mem_dc, ob);
        SelectObject(mem_dc, op);
        let _ = DeleteObject(track_brush.into());
        let _ = DeleteObject(track_pen.into());
    }

    let fill_w = ((bar_width as f32) * data.volume.clamp(0.0, 1.0)).round() as i32;
    if fill_w > 0 {
        let fill_color = if data.muted {
            rgb(155, 92, 92)
        } else {
            rgb(232, 232, 236)
        };
        let fill_brush = unsafe { CreateSolidBrush(fill_color) };
        let fill_pen = unsafe { CreatePen(PS_SOLID, 1, fill_color) };
        let ob = unsafe { SelectObject(mem_dc, fill_brush.into()) };
        let op = unsafe { SelectObject(mem_dc, fill_pen.into()) };
        let draw_right = (bar_left + fill_w.max(4)).min(bar_right);
        let _ = unsafe { RoundRect(mem_dc, bar_left, bar_top, draw_right, bar_bottom, 5, 5) };
        unsafe {
            SelectObject(mem_dc, ob);
            SelectObject(mem_dc, op);
            let _ = DeleteObject(fill_brush.into());
            let _ = DeleteObject(fill_pen.into());
        }
    }

    let _ = unsafe { BitBlt(hdc, 0, 0, OSD_W, OSD_H, Some(mem_dc), 0, 0, SRCCOPY) };

    unsafe {
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

unsafe fn draw_fallback_icon(
    dc: windows::Win32::Graphics::Gdi::HDC,
    x: i32,
    y: i32,
    muted: bool,
) {
    let bar_color = if muted {
        rgb(155, 92, 92)
    } else {
        rgb(220, 220, 226)
    };
    let bar_brush = unsafe { CreateSolidBrush(bar_color) };
    let bar_pen = unsafe { CreatePen(PS_SOLID, 1, bar_color) };
    let ob = unsafe { SelectObject(dc, bar_brush.into()) };
    let op = unsafe { SelectObject(dc, bar_pen.into()) };
    let _ = unsafe { RoundRect(dc, x + 2, y + 8, x + 5, y + 16, 1, 1) };
    let _ = unsafe { RoundRect(dc, x + 7, y + 3, x + 10, y + 16, 1, 1) };
    let _ = unsafe { RoundRect(dc, x + 12, y + 10, x + 15, y + 16, 1, 1) };
    unsafe {
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(bar_brush.into());
        let _ = DeleteObject(bar_pen.into());
    }
}
