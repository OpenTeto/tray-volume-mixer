use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

use crate::audio::{
    AudioAppSession, AudioController, SYSTEM_SOUNDS_KEY, pretty_name_from_exe,
    process_families_for_exe,
};
use crate::config::{AppBinding, AppConfig, Hotkey, HotkeyStatusSnapshot};
use crate::daemon::{WM_DAEMON_RELOAD_CONFIG, WM_DAEMON_SUSPEND_HOTKEYS, notify_daemon};
use crate::hotkeys::{HotkeyAction, capture_hotkey_from_egui, slot_status_key};
use crate::i18n;
use crate::startup;

// Pure neutral monochrome dark palette (no blue tints, no neon)
const BG_CANVAS: Color32 = Color32::from_rgb(20, 20, 22);
const BG_SURFACE: Color32 = Color32::from_rgb(27, 27, 30);
const BG_CONTROL: Color32 = Color32::from_rgb(36, 36, 40);
const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(46, 46, 51);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 46, 51);
const BORDER_ACTIVE: Color32 = Color32::from_rgb(160, 160, 168);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 236, 239);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 154, 162);
const TEXT_MUTED: Color32 = Color32::from_rgb(104, 104, 112);

const ACCENT_WHITE: Color32 = Color32::from_rgb(228, 228, 232);
const ACCENT_MUTED_RED: Color32 = Color32::from_rgb(208, 108, 108);

#[derive(Debug, Clone)]
struct RecordingTarget {
    exe_name: String,
    display_name: String,
    action: HotkeyAction,
}

pub struct MixerApp {
    audio: AudioController,
    config: AppConfig,
    hotkey_status: HotkeyStatusSnapshot,
    sessions: Vec<AudioAppSession>,
    /// UI-held volume/mute for config-only (inactive) cards that have no live WASAPI session yet.
    inactive_volumes: HashMap<String, f32>,
    inactive_mutes: HashMap<String, bool>,
    last_refresh: Instant,
    recording: Option<RecordingTarget>,
    manual_exe_input: String,
    status_message: String,
    status_is_error: bool,
}

impl MixerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, audio: AudioController, config: AppConfig) -> Self {
        apply_minimal_theme(&cc.egui_ctx);

        let mut config = config;
        // Registry is the source of truth for the startup checkbox.
        config.open_at_startup = startup::is_enabled();

        let mut app = Self {
            audio,
            config,
            hotkey_status: HotkeyStatusSnapshot::load(),
            sessions: Vec::new(),
            inactive_volumes: HashMap::new(),
            inactive_mutes: HashMap::new(),
            last_refresh: Instant::now() - Duration::from_secs(10),
            recording: None,
            manual_exe_input: String::new(),
            status_message: String::new(),
            status_is_error: false,
        };

        app.refresh_sessions();
        let _ = app.config.save();
        app
    }

    fn set_open_at_startup(&mut self, enabled: bool) {
        self.config.open_at_startup = enabled;
        match startup::set_enabled(enabled) {
            Ok(()) => {
                self.status_message.clear();
                self.status_is_error = false;
            }
            Err(err) => {
                self.status_message = err;
                self.status_is_error = true;
            }
        }
        if let Err(err) = self.config.save() {
            self.status_message = err;
            self.status_is_error = true;
        }
    }

    fn localized_app_name(&self, exe_name: &str, fallback: &str) -> String {
        if exe_name.eq_ignore_ascii_case(SYSTEM_SOUNDS_KEY) {
            i18n::strings(self.config.language)
                .system_sounds
                .to_string()
        } else {
            fallback.to_string()
        }
    }

    fn refresh_sessions(&mut self) {
        self.last_refresh = Instant::now();
        self.hotkey_status = HotkeyStatusSnapshot::load();
        match self.audio.list_sessions() {
            Ok(list) => self.sessions = list,
            Err(err) => {
                self.status_message = err;
                self.status_is_error = true;
            }
        }
    }

    fn save_and_sync(&mut self) {
        if let Err(err) = self.config.save() {
            self.status_message = err;
            self.status_is_error = true;
        }
        notify_daemon(WM_DAEMON_RELOAD_CONFIG, 0);
        self.last_refresh = Instant::now() - Duration::from_millis(1700);
    }

    fn start_recording(&mut self, exe_name: String, display_name: String, action: HotkeyAction) {
        self.recording = Some(RecordingTarget {
            exe_name,
            display_name,
            action,
        });
        notify_daemon(WM_DAEMON_SUSPEND_HOTKEYS, 1);
    }

    fn stop_recording(&mut self) {
        if self.recording.take().is_some() {
            notify_daemon(WM_DAEMON_SUSPEND_HOTKEYS, 0);
        }
    }

    fn assign_hotkey(&mut self, target: RecordingTarget, hotkey: Hotkey) {
        let s = i18n::strings(self.config.language);
        let combo_label = hotkey.display_string();
        self.config.clear_duplicate_hotkey(&hotkey);

        let binding = self
            .config
            .get_or_insert_binding_mut(&target.exe_name, &target.display_name);
        match target.action {
            HotkeyAction::VolumeDown => binding.vol_down = Some(hotkey),
            HotkeyAction::VolumeUp => binding.vol_up = Some(hotkey),
            HotkeyAction::ToggleMute => binding.mute = Some(hotkey),
        }

        let action_label = match target.action {
            HotkeyAction::VolumeDown => s.down,
            HotkeyAction::VolumeUp => s.up,
            HotkeyAction::ToggleMute => s.mute,
        };
        self.status_message = format!("{} · {action_label}: {combo_label}", target.display_name);
        self.status_is_error = false;

        self.recording = None;
        notify_daemon(WM_DAEMON_SUSPEND_HOTKEYS, 0);
        self.save_and_sync();
    }

    fn clear_hotkey(&mut self, exe_name: &str, action: HotkeyAction) {
        let mut should_prune = false;
        if let Some(binding) = self
            .config
            .apps
            .iter_mut()
            .find(|b| b.exe_name.eq_ignore_ascii_case(exe_name))
        {
            match action {
                HotkeyAction::VolumeDown => binding.vol_down = None,
                HotkeyAction::VolumeUp => binding.vol_up = None,
                HotkeyAction::ToggleMute => binding.mute = None,
            }
            if !binding.has_any_hotkey() {
                should_prune = true;
            }
        }
        if should_prune {
            let is_active_session = self
                .sessions
                .iter()
                .any(|s| s.exe_name.eq_ignore_ascii_case(exe_name));
            if is_active_session {
                self.config.remove_binding(exe_name);
            }
        }
        self.status_message = i18n::strings(self.config.language).cleared.to_string();
        self.status_is_error = false;
        self.save_and_sync();
    }

    fn handle_recording_input(&mut self, ctx: &egui::Context) {
        let Some(target) = self.recording.clone() else {
            return;
        };

        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = ev
            {
                if key == egui::Key::Escape {
                    self.stop_recording();
                    self.status_message = i18n::strings(self.config.language).cancelled.to_string();
                    self.status_is_error = false;
                    return;
                }

                if let Some(hk) = capture_hotkey_from_egui(key, modifiers) {
                    self.assign_hotkey(target, hk);
                    return;
                }
            }
        }
    }

    fn add_manual_app(&mut self) {
        let raw = self.manual_exe_input.trim();
        if raw.is_empty() {
            return;
        }
        let exe_name = if raw.eq_ignore_ascii_case(SYSTEM_SOUNDS_KEY)
            || raw.to_ascii_lowercase().ends_with(".exe")
        {
            raw.to_string()
        } else {
            format!("{raw}.exe")
        };
        let display_name = self.localized_app_name(&exe_name, &pretty_name_from_exe(&exe_name));
        self.config
            .get_or_insert_binding_mut(&exe_name, &display_name);
        self.manual_exe_input.clear();
        let suffix = i18n::strings(self.config.language).added_suffix;
        self.status_message = format!("{display_name} {suffix}");
        self.status_is_error = false;
        self.save_and_sync();
    }

    fn render_header(&mut self, ui: &mut egui::Ui) {
        let s = i18n::strings(self.config.language);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Volume Mixer")
                    .size(16.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let refresh_btn = egui::Button::new(
                    RichText::new("↻").size(13.0).color(TEXT_SECONDARY),
                )
                .fill(BG_CONTROL)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(28.0, 26.0));
                if ui.add(refresh_btn).on_hover_text(s.refresh).clicked() {
                    self.refresh_sessions();
                }

                ui.add_space(4.0);

                // Minimalist EN / TR language toggle
                let lang_btn = egui::Button::new(
                    RichText::new(self.config.language.code())
                        .size(11.0)
                        .color(TEXT_SECONDARY),
                )
                .fill(BG_CONTROL)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(32.0, 26.0));
                if ui.add(lang_btn).clicked() {
                    self.config.language = self.config.language.toggle();
                    self.status_message.clear();
                    self.status_is_error = false;
                    self.save_and_sync();
                }

                ui.add_space(4.0);

                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if ui
                                .small_button(RichText::new("+").color(TEXT_PRIMARY))
                                .clicked()
                                && self.config.step_percent < 25
                            {
                                self.config.step_percent += 1;
                                self.save_and_sync();
                            }
                            ui.label(
                                RichText::new(format!("{}%", self.config.step_percent))
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                            if ui
                                .small_button(RichText::new("−").color(TEXT_PRIMARY))
                                .clicked()
                                && self.config.step_percent > 1
                            {
                                self.config.step_percent -= 1;
                                self.save_and_sync();
                            }
                            ui.label(RichText::new(s.step).size(11.5).color(TEXT_MUTED));
                        });
                    });
            });
        });
    }

    fn render_shortcut_slot(
        &mut self,
        ui: &mut egui::Ui,
        exe_name: &str,
        display_name: &str,
        action: HotkeyAction,
        current: Option<Hotkey>,
    ) {
        let s = i18n::strings(self.config.language);
        let is_recording = self.recording.as_ref().is_some_and(|r| {
            r.exe_name.eq_ignore_ascii_case(exe_name) && r.action == action
        });

        let status_key = slot_status_key(exe_name, action);
        let has_conflict = self.hotkey_status.errors.contains_key(&status_key);

        let label = match action {
            HotkeyAction::VolumeDown => s.down,
            HotkeyAction::VolumeUp => s.up,
            HotkeyAction::ToggleMute => s.mute,
        };

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(label).size(11.0).color(TEXT_MUTED));

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (btn_text, fill, border_color, text_color) = if is_recording {
                    (
                        s.press_key.to_string(),
                        BG_CONTROL_HOVER,
                        ACCENT_WHITE,
                        TEXT_PRIMARY,
                    )
                } else if let Some(ref hk) = current {
                    (
                        hk.display_string(),
                        BG_CONTROL,
                        if has_conflict {
                            ACCENT_MUTED_RED
                        } else {
                            BORDER_SUBTLE
                        },
                        if has_conflict {
                            ACCENT_MUTED_RED
                        } else {
                            TEXT_PRIMARY
                        },
                    )
                } else {
                    ("—".to_string(), BG_CANVAS, BORDER_SUBTLE, TEXT_MUTED)
                };

                let btn_width = if current.is_some() && !is_recording {
                    (ui.available_width() - 28.0).max(96.0)
                } else {
                    ui.available_width().max(96.0)
                };

                let btn = egui::Button::new(RichText::new(btn_text).size(11.5).color(text_color))
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, border_color))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(btn_width, 26.0));

                if ui.add(btn).clicked() {
                    if is_recording {
                        self.stop_recording();
                    } else {
                        self.start_recording(
                            exe_name.to_string(),
                            display_name.to_string(),
                            action,
                        );
                    }
                }

                if current.is_some() && !is_recording {
                    let clear_btn = egui::Button::new(
                        RichText::new("×").size(12.0).color(TEXT_MUTED),
                    )
                    .fill(BG_CONTROL)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(24.0, 26.0));
                    if ui.add(clear_btn).on_hover_text(s.clear).clicked() {
                        self.clear_hotkey(exe_name, action);
                    }
                }
            });

            if has_conflict {
                ui.label(
                    RichText::new(s.hotkey_conflict)
                        .size(10.0)
                        .color(ACCENT_MUTED_RED),
                );
            }
        });
    }

    fn render_active_session_card(&mut self, ui: &mut egui::Ui, idx: usize) {
        let exe_name = self.sessions[idx].exe_name.clone();
        let display_name = self.sessions[idx].display_name.clone();
        self.render_active_session_card_for(ui, idx, &exe_name, &display_name);
    }

    fn render_active_session_card_for(
        &mut self,
        ui: &mut egui::Ui,
        idx: usize,
        target_exe: &str,
        raw_display_name: &str,
    ) {
        let s = i18n::strings(self.config.language);
        let session = self.sessions[idx].clone();
        let display_name = self.localized_app_name(target_exe, raw_display_name);
        let binding = self.config.get_binding(target_exe).cloned();
        let vol_down = binding.as_ref().and_then(|b| b.vol_down.clone());
        let vol_up = binding.as_ref().and_then(|b| b.vol_up.clone());
        let vol_mute = binding.as_ref().and_then(|b| b.mute.clone());

        egui::Frame::new()
            .fill(BG_SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&display_name)
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    if target_exe != SYSTEM_SOUNDS_KEY {
                        ui.label(
                            RichText::new(target_exe)
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (mute_label, mute_text, mute_border) = if session.muted {
                            (s.muted, ACCENT_MUTED_RED, ACCENT_MUTED_RED)
                        } else {
                            (s.mute, TEXT_SECONDARY, BORDER_SUBTLE)
                        };
                        let mute_btn = egui::Button::new(
                            RichText::new(mute_label).size(11.0).color(mute_text),
                        )
                        .fill(BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, mute_border))
                        .corner_radius(CornerRadius::same(4));

                        if ui.add(mute_btn).clicked() {
                            let next_muted = !session.muted;
                            if self.audio.set_mute(target_exe, next_muted).is_ok() {
                                self.sessions[idx].muted = next_muted;
                            }
                        }
                    });
                });

                ui.add_space(5.0);

                ui.horizontal(|ui| {
                    let mut pct = (session.volume * 100.0).round() as u32;
                    let slider_width = (ui.available_width() - 44.0).max(160.0);
                    ui.spacing_mut().slider_width = slider_width;

                    let slider = egui::Slider::new(&mut pct, 0..=100)
                        .show_value(false)
                        .trailing_fill(true);
                    if ui.add(slider).changed() {
                        let new_vol = pct as f32 / 100.0;
                        self.sessions[idx].volume = new_vol;
                        let _ = self.audio.set_volume(target_exe, new_vol);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{pct}%"))
                                .size(12.0)
                                .color(if session.muted {
                                    TEXT_MUTED
                                } else {
                                    TEXT_SECONDARY
                                }),
                        );
                    });
                });

                ui.add_space(6.0);

                ui.columns(3, |cols| {
                    self.render_shortcut_slot(
                        &mut cols[0],
                        target_exe,
                        &display_name,
                        HotkeyAction::VolumeDown,
                        vol_down,
                    );
                    self.render_shortcut_slot(
                        &mut cols[1],
                        target_exe,
                        &display_name,
                        HotkeyAction::VolumeUp,
                        vol_up,
                    );
                    self.render_shortcut_slot(
                        &mut cols[2],
                        target_exe,
                        &display_name,
                        HotkeyAction::ToggleMute,
                        vol_mute,
                    );
                });
            });
    }

    fn render_inactive_saved_card(&mut self, ui: &mut egui::Ui, exe_name: String) {
        let s = i18n::strings(self.config.language);
        let Some(binding) = self.config.get_binding(&exe_name).cloned() else {
            return;
        };
        let display_name = self.localized_app_name(&binding.exe_name, &binding.display_name);

        egui::Frame::new()
            .fill(Color32::from_rgb(23, 23, 26))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 38, 43)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&display_name)
                            .size(13.0)
                            .color(TEXT_SECONDARY),
                    );
                    if binding.exe_name != SYSTEM_SOUNDS_KEY {
                        ui.label(
                            RichText::new(&binding.exe_name)
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let del_btn = egui::Button::new(
                            RichText::new(s.remove).size(11.0).color(TEXT_MUTED),
                        )
                        .fill(BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(4));
                        if ui.add(del_btn).clicked() {
                            self.config.remove_binding(&binding.exe_name);
                            self.status_message = format!("{display_name} {}", s.removed_suffix);
                            self.status_is_error = false;
                            self.save_and_sync();
                        }

                        let muted = self
                            .inactive_mutes
                            .get(&binding.exe_name)
                            .copied()
                            .unwrap_or(false);
                        let (mute_label, mute_text, mute_border) = if muted {
                            (s.muted, ACCENT_MUTED_RED, ACCENT_MUTED_RED)
                        } else {
                            (s.mute, TEXT_SECONDARY, BORDER_SUBTLE)
                        };
                        let mute_btn = egui::Button::new(
                            RichText::new(mute_label).size(11.0).color(mute_text),
                        )
                        .fill(BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, mute_border))
                        .corner_radius(CornerRadius::same(4));
                        if ui.add(mute_btn).clicked() {
                            let next_muted = !muted;
                            // WASAPI accepts SetMute on inactive sessions; remember the choice
                            // for when the app starts playing again.
                            if self.audio.set_mute(&binding.exe_name, next_muted).is_ok() {
                                self.inactive_mutes
                                    .insert(binding.exe_name.clone(), next_muted);
                            }
                        }
                    });
                });

                ui.add_space(5.0);

                // Same volume slider as active cards; works on inactive sessions too.
                ui.horizontal(|ui| {
                    let mut vol = self
                        .inactive_volumes
                        .get(&binding.exe_name)
                        .copied()
                        .unwrap_or(1.0);
                    let mut pct = (vol * 100.0).round() as u32;
                    let slider_width = (ui.available_width() - 44.0).max(160.0);
                    ui.spacing_mut().slider_width = slider_width;

                    let slider = egui::Slider::new(&mut pct, 0..=100)
                        .show_value(false)
                        .trailing_fill(true);
                    if ui.add(slider).changed() {
                        vol = pct as f32 / 100.0;
                        self.inactive_volumes
                            .insert(binding.exe_name.clone(), vol);
                        let _ = self.audio.set_volume(&binding.exe_name, vol);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{pct}%"))
                                .size(12.0)
                                .color(if self
                                    .inactive_mutes
                                    .get(&binding.exe_name)
                                    .copied()
                                    .unwrap_or(false)
                                {
                                    TEXT_MUTED
                                } else {
                                    TEXT_SECONDARY
                                }),
                        );
                    });
                });

                ui.add_space(6.0);

                ui.columns(3, |cols| {
                    self.render_shortcut_slot(
                        &mut cols[0],
                        &binding.exe_name,
                        &display_name,
                        HotkeyAction::VolumeDown,
                        binding.vol_down,
                    );
                    self.render_shortcut_slot(
                        &mut cols[1],
                        &binding.exe_name,
                        &display_name,
                        HotkeyAction::VolumeUp,
                        binding.vol_up,
                    );
                    self.render_shortcut_slot(
                        &mut cols[2],
                        &binding.exe_name,
                        &display_name,
                        HotkeyAction::ToggleMute,
                        binding.mute,
                    );
                });
            });
    }
}

impl eframe::App for MixerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_recording_input(ctx);

        if self.last_refresh.elapsed() >= Duration::from_secs(2) {
            self.refresh_sessions();
        }
        ctx.request_repaint_after(Duration::from_secs(2));

        let s = i18n::strings(self.config.language);

        egui::TopBottomPanel::top("header_panel")
            .frame(
                egui::Frame::new()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                self.render_header(ui);
            });

        egui::TopBottomPanel::bottom("footer_panel")
            .frame(
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut self.manual_exe_input)
                        .hint_text(s.add_app_hint)
                        .desired_width(195.0);
                    let resp = ui.add(edit);
                    let enter_pressed =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    let add_btn = egui::Button::new(
                        RichText::new(s.add).size(11.5).color(TEXT_PRIMARY),
                    )
                    .fill(BG_CONTROL)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(5));
                    if ui.add(add_btn).clicked() || enter_pressed {
                        self.add_manual_app();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let right_text = if !self.status_message.is_empty() {
                            self.status_message.clone()
                        } else {
                            format!(
                                "{} {}",
                                self.hotkey_status.registered_count, s.active_hotkeys_suffix
                            )
                        };
                        let color = if self.status_is_error {
                            ACCENT_MUTED_RED
                        } else {
                            TEXT_MUTED
                        };
                        ui.label(RichText::new(right_text).size(11.5).color(color));

                        ui.add_space(8.0);

                        let mut open_at_startup = self.config.open_at_startup;
                        let checkbox = ui.checkbox(
                            &mut open_at_startup,
                            RichText::new(s.open_at_startup)
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        if checkbox.changed() {
                            self.set_open_at_startup(open_at_startup);
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let resolution = resolve_binding_sessions(
                            &self.sessions,
                            &self.config.apps,
                            process_families_for_exe,
                        );

                        if self.sessions.is_empty() {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(s.no_active_apps)
                                        .size(13.0)
                                        .color(TEXT_SECONDARY),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(s.no_active_apps_hint)
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                            });
                        } else {
                            for idx in 0..self.sessions.len() {
                                if resolution.absorbed_session_indices.contains(&idx) {
                                    continue;
                                }
                                self.render_active_session_card(ui, idx);
                                ui.add_space(7.0);
                            }
                            for (binding_exe, helper_idx) in &resolution.absorbed_bindings {
                                let raw_name = pretty_name_from_exe(binding_exe);
                                self.render_active_session_card_for(
                                    ui,
                                    *helper_idx,
                                    binding_exe,
                                    &raw_name,
                                );
                                ui.add_space(7.0);
                            }
                        }

                        if !resolution.inactive_exes.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(s.inactive_section)
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);

                            for exe in resolution.inactive_exes {
                                self.render_inactive_saved_card(ui, exe);
                                ui.add_space(7.0);
                            }
                        }
                    });
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.recording.take().is_some() {
            notify_daemon(WM_DAEMON_SUSPEND_HOTKEYS, 0);
        }
        self.audio.shutdown();
    }
}

fn apply_minimal_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_SURFACE;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.faint_bg_color = BG_SURFACE;

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = BG_CONTROL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.hovered.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_ACTIVE);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 56, 62);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_WHITE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.selection.bg_fill = ACCENT_WHITE;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_WHITE);

    ctx.set_visuals(visuals);
}

struct BindingResolution {
    absorbed_bindings: Vec<(String, usize)>,
    absorbed_session_indices: HashSet<usize>,
    inactive_exes: Vec<String>,
}

/// Resolves saved bindings that have no direct audio session against running
/// helper sessions sharing the same MSIX package family.
fn resolve_binding_sessions<F>(
    sessions: &[AudioAppSession],
    bindings: &[AppBinding],
    mut families_for_exe: F,
) -> BindingResolution
where
    F: FnMut(&str) -> HashSet<String>,
{
    let mut absorbed_bindings = Vec::new();
    let mut absorbed_session_indices = HashSet::new();
    let mut inactive_exes = Vec::new();

    for binding in bindings {
        let has_direct = sessions
            .iter()
            .any(|s| s.exe_name.eq_ignore_ascii_case(&binding.exe_name));
        if has_direct {
            continue;
        }

        let fams = families_for_exe(&binding.exe_name);
        let helper_idx = if fams.is_empty() {
            None
        } else {
            sessions.iter().position(|s| {
                s.package_family
                    .as_ref()
                    .is_some_and(|fam| fams.contains(fam))
            })
        };

        if let Some(idx) = helper_idx {
            absorbed_bindings.push((binding.exe_name.clone(), idx));
            absorbed_session_indices.insert(idx);
        } else {
            inactive_exes.push(binding.exe_name.clone());
        }
    }

    BindingResolution {
        absorbed_bindings,
        absorbed_session_indices,
        inactive_exes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_session(exe: &str, family: Option<&str>) -> AudioAppSession {
        AudioAppSession {
            exe_name: exe.to_string(),
            display_name: exe.to_string(),
            volume: 0.5,
            muted: false,
            active: true,
            session_count: 1,
            package_family: family.map(str::to_string),
        }
    }

    fn make_binding(exe: &str) -> AppBinding {
        AppBinding {
            exe_name: exe.to_string(),
            display_name: exe.to_string(),
            vol_down: None,
            vol_up: None,
            mute: None,
        }
    }

    #[test]
    fn binding_absorbs_same_family_helper_session() {
        let sessions = vec![make_session(
            "AMPLibraryAgent.exe",
            Some("AppleInc.AppleMusicWin_nzyj5cx40ttqa"),
        )];
        let bindings = vec![make_binding("AppleMusic.exe")];

        let res = resolve_binding_sessions(&sessions, &bindings, |exe| {
            let mut set = HashSet::new();
            if exe.eq_ignore_ascii_case("AppleMusic.exe") {
                set.insert("AppleInc.AppleMusicWin_nzyj5cx40ttqa".to_string());
            }
            set
        });

        assert_eq!(res.absorbed_bindings, vec![("AppleMusic.exe".to_string(), 0)]);
        assert!(res.absorbed_session_indices.contains(&0));
        assert!(res.inactive_exes.is_empty());
    }

    #[test]
    fn binding_with_direct_session_does_not_absorb() {
        let sessions = vec![make_session("spotify.exe", None)];
        let bindings = vec![make_binding("spotify.exe")];

        let res = resolve_binding_sessions(&sessions, &bindings, |_| HashSet::new());

        assert!(res.absorbed_bindings.is_empty());
        assert!(res.absorbed_session_indices.is_empty());
        assert!(res.inactive_exes.is_empty());
    }

    #[test]
    fn non_running_binding_leaves_helper_unabsorbed_and_stays_inactive() {
        let sessions = vec![make_session(
            "AMPLibraryAgent.exe",
            Some("AppleInc.AppleMusicWin_nzyj5cx40ttqa"),
        )];
        let bindings = vec![make_binding("AppleMusic.exe")];

        let res = resolve_binding_sessions(&sessions, &bindings, |_| HashSet::new());

        assert!(res.absorbed_bindings.is_empty());
        assert!(res.absorbed_session_indices.is_empty());
        assert_eq!(res.inactive_exes, vec!["AppleMusic.exe".to_string()]);
    }
}
