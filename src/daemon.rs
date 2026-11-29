use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::mpsc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, HICON, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SW_RESTORE, SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

use crate::audio::AudioController;
use crate::config::AppConfig;
use crate::hotkeys::HotkeyManager;
use crate::i18n;
use crate::icon::create_win32_hicon;
use crate::osd::OsdOverlay;

pub const DAEMON_WINDOW_CLASS: windows::core::PCWSTR = w!("TrayVolumeMixerDaemonClass");
pub const UI_WINDOW_TITLE: windows::core::PCWSTR = w!("Tray Volume Mixer");

pub const WM_DAEMON_OPEN_UI: u32 = WM_APP + 50;
pub const WM_DAEMON_RELOAD_CONFIG: u32 = WM_APP + 51;
pub const WM_DAEMON_SUSPEND_HOTKEYS: u32 = WM_APP + 52;
pub const WM_DAEMON_QUIT: u32 = WM_APP + 53;
const WM_TRAY_CALLBACK: u32 = WM_APP + 54;

const TRAY_ICON_UID: u32 = 1;
const MENU_ID_OPEN_UI: usize = 1001;
const MENU_ID_QUIT: usize = 1002;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// If the background tray daemon is already running, returns its window handle.
pub fn find_running_daemon() -> Option<HWND> {
    let hwnd = unsafe { FindWindowW(DAEMON_WINDOW_CLASS, None) }.ok()?;
    if hwnd.is_invalid() {
        None
    } else {
        Some(hwnd)
    }
}

/// Posts a message to the running daemon (if present).
pub fn notify_daemon(msg: u32, wparam: usize) -> bool {
    if let Some(hwnd) = find_running_daemon() {
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0)).is_ok() }
    } else {
        false
    }
}

/// Attempts to focus an already-open settings UI window.
pub fn focus_existing_ui_window() -> bool {
    let Ok(hwnd) = (unsafe { FindWindowW(None, UI_WINDOW_TITLE) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

fn close_existing_ui_window() {
    if let Ok(hwnd) = unsafe { FindWindowW(None, UI_WINDOW_TITLE) }
        && !hwnd.is_invalid()
    {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

enum DaemonEvent {
    OpenUi,
    ReloadConfig,
    SetSuspended(bool),
    Quit,
}

struct DaemonWndContext {
    tx: mpsc::Sender<DaemonEvent>,
    hicon: HICON,
    taskbar_created_msg: u32,
}

static mut DAEMON_CTX_PTR: *mut DaemonWndContext = std::ptr::null_mut();

pub fn run_daemon(open_ui_on_start: bool) -> Result<(), String> {
    if let Some(existing) = find_running_daemon() {
        if open_ui_on_start {
            unsafe {
                let _ = PostMessageW(Some(existing), WM_DAEMON_OPEN_UI, WPARAM(0), LPARAM(0));
            }
        }
        return Ok(());
    }

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    let res = run_daemon_inner(open_ui_on_start);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    res
}

fn run_daemon_inner(open_ui_on_start: bool) -> Result<(), String> {
    let config = AppConfig::load();
    let audio = AudioController::spawn();
    let osd = OsdOverlay::spawn();
    let hotkeys = HotkeyManager::spawn(audio.clone(), osd.clone(), &config);

    let hicon = create_win32_hicon()?;
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

    let (tx, rx) = mpsc::channel::<DaemonEvent>();
    let ctx_ptr = Box::into_raw(Box::new(DaemonWndContext {
        tx,
        hicon,
        taskbar_created_msg,
    }));

    let daemon_hwnd = match unsafe { create_daemon_window(ctx_ptr) } {
        Ok(h) => h,
        Err(e) => {
            unsafe {
                let _ = DestroyIcon(hicon);
                drop(Box::from_raw(ctx_ptr));
            }
            hotkeys.shutdown();
            if let Some(ref overlay) = osd {
                overlay.shutdown();
            }
            audio.shutdown();
            return Err(e);
        }
    };

    // Add tray icon if taskbar is present; if Explorer isn't ready yet, TaskbarCreated will add it.
    let _ = unsafe { add_tray_icon(daemon_hwnd, hicon) };

    let mut ui_child: Option<Child> = None;
    if open_ui_on_start {
        spawn_or_focus_ui(&mut ui_child);
    }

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

        while let Ok(ev) = rx.try_recv() {
            match ev {
                DaemonEvent::OpenUi => {
                    spawn_or_focus_ui(&mut ui_child);
                }
                DaemonEvent::ReloadConfig => {
                    let latest = AppConfig::load();
                    hotkeys.sync_config(&latest);
                }
                DaemonEvent::SetSuspended(suspended) => {
                    hotkeys.set_suspended(suspended);
                }
                DaemonEvent::Quit => {
                    close_existing_ui_window();
                    if let Some(mut child) = ui_child.take() {
                        let _ = child.try_wait();
                    }
                    unsafe {
                        remove_tray_icon(daemon_hwnd);
                        let _ = DestroyWindow(daemon_hwnd);
                    }
                }
            }
        }
    }

    hotkeys.shutdown();
    if let Some(ref overlay) = osd {
        overlay.shutdown();
    }
    audio.shutdown();

    unsafe {
        let _ = DestroyIcon(hicon);
        DAEMON_CTX_PTR = std::ptr::null_mut();
        drop(Box::from_raw(ctx_ptr));
    }

    Ok(())
}

fn spawn_or_focus_ui(ui_child: &mut Option<Child>) {
    if let Some(child) = ui_child.as_mut()
        && matches!(child.try_wait(), Ok(Some(_)))
    {
        *ui_child = None;
    }

    if focus_existing_ui_window() {
        return;
    }

    if let Ok(exe) = std::env::current_exe()
        && let Ok(child) = Command::new(exe)
            .arg("--ui")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    {
        *ui_child = Some(child);
    }
}

unsafe fn add_tray_icon(hwnd: HWND, hicon: HICON) -> bool {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };

    let tip: Vec<u16> = "Tray Volume Mixer".encode_utf16().collect();
    let max_len = nid.szTip.len().saturating_sub(1);
    let copy_len = tip.len().min(max_len);
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        ..Default::default()
    };
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

unsafe fn show_context_menu(hwnd: HWND) {
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    let s = i18n::strings(AppConfig::load().language);
    let open_wide: Vec<u16> = s
        .tray_open_settings
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let quit_wide: Vec<u16> = s
        .tray_quit
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let _ = unsafe {
        AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_ID_OPEN_UI,
            windows::core::PCWSTR(open_wide.as_ptr()),
        )
    };
    let _ = unsafe { AppendMenuW(hmenu, MF_SEPARATOR, 0, None) };
    let _ = unsafe {
        AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_ID_QUIT,
            windows::core::PCWSTR(quit_wide.as_ptr()),
        )
    };

    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let _ = unsafe {
        TrackPopupMenu(
            hmenu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        )
    };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
    let _ = unsafe { DestroyMenu(hmenu) };
}

unsafe fn create_daemon_window(ctx_ptr: *mut DaemonWndContext) -> Result<HWND, String> {
    let hinstance = unsafe { GetModuleHandleW(None) }
        .map_err(|e| format!("GetModuleHandleW hatası: {e}"))?;

    unsafe {
        DAEMON_CTX_PTR = ctx_ptr;
    }

    let wc = WNDCLASSW {
        lpfnWndProc: Some(daemon_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: DAEMON_WINDOW_CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            DAEMON_WINDOW_CLASS,
            w!("TrayVolumeMixerDaemon"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|e| format!("Daemon penceresi oluşturulamadı: {e}"))?;

    Ok(hwnd)
}

unsafe extern "system" fn daemon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() }
        && ctx.taskbar_created_msg != 0
        && msg == ctx.taskbar_created_msg
    {
        let _ = unsafe { add_tray_icon(hwnd, ctx.hicon) };
        return LRESULT(0);
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let mouse_msg = lparam.0 as u32;
            match mouse_msg {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                        let _ = ctx.tx.send(DaemonEvent::OpenUi);
                    }
                }
                WM_RBUTTONUP => {
                    unsafe { show_context_menu(hwnd) };
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                if id == MENU_ID_OPEN_UI {
                    let _ = ctx.tx.send(DaemonEvent::OpenUi);
                } else if id == MENU_ID_QUIT {
                    let _ = ctx.tx.send(DaemonEvent::Quit);
                }
            }
            LRESULT(0)
        }
        WM_DAEMON_OPEN_UI => {
            if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                let _ = ctx.tx.send(DaemonEvent::OpenUi);
            }
            LRESULT(0)
        }
        WM_DAEMON_RELOAD_CONFIG => {
            if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                let _ = ctx.tx.send(DaemonEvent::ReloadConfig);
            }
            LRESULT(0)
        }
        WM_DAEMON_SUSPEND_HOTKEYS => {
            if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                let _ = ctx.tx.send(DaemonEvent::SetSuspended(wparam.0 != 0));
            }
            LRESULT(0)
        }
        WM_DAEMON_QUIT => {
            if let Some(ctx) = unsafe { DAEMON_CTX_PTR.as_ref() } {
                let _ = ctx.tx.send(DaemonEvent::Quit);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
