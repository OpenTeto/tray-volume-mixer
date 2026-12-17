#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod daemon;
mod hotkeys;
mod i18n;
mod icon;
mod osd;
mod startup;

use std::sync::Arc;

use eframe::egui;

use crate::app::MixerApp;
use crate::audio::AudioController;
use crate::config::AppConfig;
use crate::icon::build_egui_window_icon;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let ui_mode = args.iter().any(|a| a == "--ui");
    let tray_only = args.iter().any(|a| a == "--tray-only");

    if ui_mode {
        if daemon::focus_existing_ui_window() {
            return;
        }
        if let Err(e) = run_ui_window() {
            eprintln!("UI error: {e}");
        }
    } else if let Err(e) = daemon::run_daemon(!tray_only) {
        eprintln!("Daemon error: {e}");
    }
}

fn run_ui_window() -> eframe::Result<()> {
    let config = AppConfig::load();
    let audio = AudioController::spawn();

    let viewport = egui::ViewportBuilder::default()
        .with_title("Tray Volume Mixer")
        .with_inner_size([680.0, 560.0])
        .with_min_inner_size([580.0, 420.0])
        .with_icon(Arc::new(build_egui_window_icon()));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Tray Volume Mixer",
        options,
        Box::new(move |cc| Ok(Box::new(MixerApp::new(cc, audio, config)))),
    )
}
