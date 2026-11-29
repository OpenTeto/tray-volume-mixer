use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use eframe::egui;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, UnregisterHotKey, VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_LWIN, VK_MULTIPLY,
    VK_NUMPAD0, VK_NUMPAD9, VK_RWIN, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
};

use crate::audio::{AudioController, SYSTEM_SOUNDS_KEY};
use crate::config::{AppConfig, Hotkey, HotkeyStatusSnapshot, Language};
use crate::i18n;
use crate::osd::{OsdData, OsdOverlay};

const WM_RELOAD_HOTKEYS: u32 = WM_APP + 10;
const WM_QUIT_HOTKEYS: u32 = WM_APP + 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    VolumeDown,
    VolumeUp,
    ToggleMute,
}

impl HotkeyAction {
    pub fn key_code(self) -> &'static str {
        match self {
            HotkeyAction::VolumeDown => "down",
            HotkeyAction::VolumeUp => "up",
            HotkeyAction::ToggleMute => "mute",
        }
    }
}

pub fn slot_status_key(exe_name: &str, action: HotkeyAction) -> String {
    format!("{}|{}", exe_name.to_ascii_lowercase(), action.key_code())
}

#[derive(Debug, Clone)]
struct DesiredBinding {
    exe_name: String,
    action: HotkeyAction,
    hotkey: Hotkey,
}

#[derive(Default)]
struct SharedHotkeyState {
    language: Language,
    step_percent: u8,
    suspended: bool,
    desired: Vec<DesiredBinding>,
}

#[derive(Clone)]
pub struct HotkeyManager {
    thread_id: u32,
    state: Arc<Mutex<SharedHotkeyState>>,
}

impl HotkeyManager {
    pub fn spawn(
        audio: AudioController,
        osd: Option<OsdOverlay>,
        initial_config: &AppConfig,
    ) -> Self {
        let state = Arc::new(Mutex::new(SharedHotkeyState {
            language: initial_config.language,
            step_percent: initial_config.step_percent,
            suspended: false,
            desired: build_desired(initial_config),
        }));

        let (tid_tx, tid_rx) = mpsc::channel::<u32>();

        let state_bg = Arc::clone(&state);
        thread::Builder::new()
            .name("win32-hotkey-loop".into())
            .spawn(move || hotkey_thread_loop(tid_tx, state_bg, audio, osd))
            .expect("Failed to spawn Win32 hotkey thread");

        let thread_id = tid_rx
            .recv()
            .expect("Hotkey thread failed to initialize");

        Self { thread_id, state }
    }

    pub fn sync_config(&self, config: &AppConfig) {
        if let Ok(mut st) = self.state.lock() {
            st.language = config.language;
            st.step_percent = config.step_percent;
            st.desired = build_desired(config);
        }
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_RELOAD_HOTKEYS, WPARAM(0), LPARAM(0));
        }
    }

    pub fn set_suspended(&self, suspended: bool) {
        let changed = if let Ok(mut st) = self.state.lock() {
            if st.suspended != suspended {
                st.suspended = suspended;
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_RELOAD_HOTKEYS, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn shutdown(&self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT_HOTKEYS, WPARAM(0), LPARAM(0));
        }
    }
}

fn build_desired(config: &AppConfig) -> Vec<DesiredBinding> {
    let mut out = Vec::new();
    for app in &config.apps {
        if let Some(hk) = &app.vol_down {
            out.push(DesiredBinding {
                exe_name: app.exe_name.clone(),
                action: HotkeyAction::VolumeDown,
                hotkey: hk.clone(),
            });
        }
        if let Some(hk) = &app.vol_up {
            out.push(DesiredBinding {
                exe_name: app.exe_name.clone(),
                action: HotkeyAction::VolumeUp,
                hotkey: hk.clone(),
            });
        }
        if let Some(hk) = &app.mute {
            out.push(DesiredBinding {
                exe_name: app.exe_name.clone(),
                action: HotkeyAction::ToggleMute,
                hotkey: hk.clone(),
            });
        }
    }
    out
}

fn hotkey_modifiers_to_win32(hk: &Hotkey, no_repeat: bool) -> HOT_KEY_MODIFIERS {
    let mut mods = HOT_KEY_MODIFIERS(0);
    if hk.alt {
        mods |= MOD_ALT;
    }
    if hk.ctrl {
        mods |= MOD_CONTROL;
    }
    if hk.shift {
        mods |= MOD_SHIFT;
    }
    if hk.win {
        mods |= MOD_WIN;
    }
    if no_repeat {
        mods |= MOD_NOREPEAT;
    }
    mods
}

fn reload_registrations(
    state: &Arc<Mutex<SharedHotkeyState>>,
    active_map: &mut HashMap<i32, DesiredBinding>,
) {
    for &id in active_map.keys() {
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
    active_map.clear();

    let (suspended, desired) = state
        .lock()
        .map(|st| (st.suspended, st.desired.clone()))
        .unwrap_or((false, Vec::new()));

    if suspended {
        return;
    }

    let mut errors = HashMap::new();
    let mut next_id: i32 = 1;

    for binding in desired {
        let id = next_id;
        next_id += 1;

        let mods =
            hotkey_modifiers_to_win32(&binding.hotkey, binding.action == HotkeyAction::ToggleMute);
        let res = unsafe { RegisterHotKey(None, id, mods, binding.hotkey.vk) };
        match res {
            Ok(()) => {
                active_map.insert(id, binding);
            }
            Err(_) => {
                let key = slot_status_key(&binding.exe_name, binding.action);
                errors.insert(key, "conflict".to_string());
            }
        }
    }

    let snapshot = HotkeyStatusSnapshot {
        registered_count: active_map.len(),
        errors,
    };
    snapshot.save();
}

fn hotkey_thread_loop(
    tid_tx: mpsc::Sender<u32>,
    state: Arc<Mutex<SharedHotkeyState>>,
    audio: AudioController,
    osd: Option<OsdOverlay>,
) {
    unsafe {
        let mut init_msg = MSG::default();
        let _ = PeekMessageW(&mut init_msg, None, 0, 0, PM_NOREMOVE);

        let tid = GetCurrentThreadId();
        let _ = tid_tx.send(tid);
    }

    let mut active_map: HashMap<i32, DesiredBinding> = HashMap::new();
    reload_registrations(&state, &mut active_map);

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }

        match msg.message {
            WM_RELOAD_HOTKEYS => {
                reload_registrations(&state, &mut active_map);
            }
            WM_QUIT_HOTKEYS => {
                break;
            }
            WM_HOTKEY => {
                let id = msg.wParam.0 as i32;
                if let Some(binding) = active_map.get(&id) {
                    let result = match binding.action {
                        HotkeyAction::VolumeUp | HotkeyAction::VolumeDown => {
                            let step = state
                                .lock()
                                .map(|st| st.step_percent.clamp(1, 50))
                                .unwrap_or(5);
                            let delta_percent: i32 = match binding.action {
                                HotkeyAction::VolumeUp => step as i32,
                                HotkeyAction::VolumeDown => -(step as i32),
                                HotkeyAction::ToggleMute => 0,
                            };
                            let delta = delta_percent as f32 / 100.0;
                            audio.adjust_volume(&binding.exe_name, delta)
                        }
                        HotkeyAction::ToggleMute => audio.toggle_mute(&binding.exe_name),
                    };

                    if let Ok(Some(res)) = result
                        && let Some(ref overlay) = osd
                    {
                        let lang = state.lock().map(|st| st.language).unwrap_or_default();
                        let s = i18n::strings(lang);
                        let display_name = if binding.exe_name.eq_ignore_ascii_case(SYSTEM_SOUNDS_KEY)
                        {
                            s.system_sounds.to_string()
                        } else {
                            res.display_name
                        };
                        overlay.show(OsdData {
                            display_name,
                            exe_path: res.exe_path,
                            volume: res.new_volume,
                            muted: res.muted,
                            muted_label: s.muted.to_string(),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    for &id in active_map.keys() {
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
}

fn is_vk_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

/// Converts an `egui::Key` + modifiers (with Win32 Numpad/Win key precision) into a `Hotkey`.
pub fn capture_hotkey_from_egui(key: egui::Key, modifiers: egui::Modifiers) -> Option<Hotkey> {
    if key == egui::Key::Escape {
        return None;
    }

    let win_down = is_vk_down(VK_LWIN.0 as i32) || is_vk_down(VK_RWIN.0 as i32);

    let numpad_override = detect_pressed_numpad_vk();
    let (vk, key_name) = if let Some(pair) = numpad_override {
        pair
    } else {
        egui_key_to_vk(key)?
    };

    Some(Hotkey {
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        win: win_down,
        vk,
        key_name: key_name.to_string(),
    })
}

fn detect_pressed_numpad_vk() -> Option<(u32, &'static str)> {
    const NUMPAD_NAMES: [&str; 10] = [
        "Num 0", "Num 1", "Num 2", "Num 3", "Num 4", "Num 5", "Num 6", "Num 7", "Num 8", "Num 9",
    ];
    for i in 0..=9u16 {
        let vk = (VK_NUMPAD0.0 + i) as i32;
        if vk <= VK_NUMPAD9.0 as i32 && is_vk_down(vk) {
            return Some((vk as u32, NUMPAD_NAMES[i as usize]));
        }
    }
    if is_vk_down(VK_ADD.0 as i32) {
        return Some((VK_ADD.0 as u32, "Num +"));
    }
    if is_vk_down(VK_SUBTRACT.0 as i32) {
        return Some((VK_SUBTRACT.0 as u32, "Num -"));
    }
    if is_vk_down(VK_MULTIPLY.0 as i32) {
        return Some((VK_MULTIPLY.0 as u32, "Num *"));
    }
    if is_vk_down(VK_DIVIDE.0 as i32) {
        return Some((VK_DIVIDE.0 as u32, "Num /"));
    }
    if is_vk_down(VK_DECIMAL.0 as i32) {
        return Some((VK_DECIMAL.0 as u32, "Num ."));
    }
    None
}

fn egui_key_to_vk(key: egui::Key) -> Option<(u32, &'static str)> {
    use egui::Key;
    let mapped = match key {
        Key::A => (0x41, "A"),
        Key::B => (0x42, "B"),
        Key::C => (0x43, "C"),
        Key::D => (0x44, "D"),
        Key::E => (0x45, "E"),
        Key::F => (0x46, "F"),
        Key::G => (0x47, "G"),
        Key::H => (0x48, "H"),
        Key::I => (0x49, "I"),
        Key::J => (0x4A, "J"),
        Key::K => (0x4B, "K"),
        Key::L => (0x4C, "L"),
        Key::M => (0x4D, "M"),
        Key::N => (0x4E, "N"),
        Key::O => (0x4F, "O"),
        Key::P => (0x50, "P"),
        Key::Q => (0x51, "Q"),
        Key::R => (0x52, "R"),
        Key::S => (0x53, "S"),
        Key::T => (0x54, "T"),
        Key::U => (0x55, "U"),
        Key::V => (0x56, "V"),
        Key::W => (0x57, "W"),
        Key::X => (0x58, "X"),
        Key::Y => (0x59, "Y"),
        Key::Z => (0x5A, "Z"),

        Key::Num0 => (0x30, "0"),
        Key::Num1 => (0x31, "1"),
        Key::Num2 => (0x32, "2"),
        Key::Num3 => (0x33, "3"),
        Key::Num4 => (0x34, "4"),
        Key::Num5 => (0x35, "5"),
        Key::Num6 => (0x36, "6"),
        Key::Num7 => (0x37, "7"),
        Key::Num8 => (0x38, "8"),
        Key::Num9 => (0x39, "9"),

        Key::F1 => (0x70, "F1"),
        Key::F2 => (0x71, "F2"),
        Key::F3 => (0x72, "F3"),
        Key::F4 => (0x73, "F4"),
        Key::F5 => (0x74, "F5"),
        Key::F6 => (0x75, "F6"),
        Key::F7 => (0x76, "F7"),
        Key::F8 => (0x77, "F8"),
        Key::F9 => (0x78, "F9"),
        Key::F10 => (0x79, "F10"),
        Key::F11 => (0x7A, "F11"),
        Key::F12 => (0x7B, "F12"),
        Key::F13 => (0x7C, "F13"),
        Key::F14 => (0x7D, "F14"),
        Key::F15 => (0x7E, "F15"),
        Key::F16 => (0x7F, "F16"),
        Key::F17 => (0x80, "F17"),
        Key::F18 => (0x81, "F18"),
        Key::F19 => (0x82, "F19"),
        Key::F20 => (0x83, "F20"),
        Key::F21 => (0x84, "F21"),
        Key::F22 => (0x85, "F22"),
        Key::F23 => (0x86, "F23"),
        Key::F24 => (0x87, "F24"),

        Key::ArrowUp => (0x26, "↑"),
        Key::ArrowDown => (0x28, "↓"),
        Key::ArrowLeft => (0x25, "←"),
        Key::ArrowRight => (0x27, "→"),

        Key::PageUp => (0x21, "PgUp"),
        Key::PageDown => (0x22, "PgDn"),
        Key::Home => (0x24, "Home"),
        Key::End => (0x23, "End"),
        Key::Insert => (0x2D, "Ins"),
        Key::Delete => (0x2E, "Del"),
        Key::Space => (0x20, "Space"),
        Key::Tab => (0x09, "Tab"),
        Key::Enter => (0x0D, "Enter"),
        Key::Backspace => (0x08, "Bksp"),

        Key::Plus | Key::Equals => (0xBB, "+"),
        Key::Minus => (0xBD, "-"),
        Key::OpenBracket => (0xDB, "["),
        Key::CloseBracket => (0xDD, "]"),
        Key::Backslash => (0xDC, "\\"),
        Key::Semicolon => (0xBA, ";"),
        Key::Quote => (0xDE, "'"),
        Key::Comma => (0xBC, ","),
        Key::Period => (0xBE, "."),
        Key::Slash => (0xBF, "/"),
        Key::Backtick => (0xC0, "`"),

        _ => return None,
    };
    Some(mapped)
}
