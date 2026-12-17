use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Tr,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "EN",
            Language::Tr => "TR",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Language::En => Language::Tr,
            Language::Tr => Language::En,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HotkeyStatusSnapshot {
    pub registered_count: usize,
    /// Key format: "{exe_lower}|{action_code}" -> conflict error code
    pub errors: HashMap<String, String>,
}

impl HotkeyStatusSnapshot {
    pub fn status_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("tray-volume-mixer").join("hotkey_status.json")
    }

    pub fn load() -> Self {
        let path = Self::status_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::status_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(self) {
            let _ = fs::write(path, json);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
    pub key_name: String,
}

impl Hotkey {
    pub fn display_string(&self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(self.key_name.clone());
        parts.join(" + ")
    }

    pub fn normalized_tuple(&self) -> (bool, bool, bool, bool, u32) {
        (self.ctrl, self.alt, self.shift, self.win, self.vk)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppBinding {
    pub exe_name: String,
    pub display_name: String,
    pub vol_down: Option<Hotkey>,
    pub vol_up: Option<Hotkey>,
    #[serde(default)]
    pub mute: Option<Hotkey>,
}

impl AppBinding {
    pub fn new(exe_name: String, display_name: String) -> Self {
        Self {
            exe_name,
            display_name,
            vol_down: None,
            vol_up: None,
            mute: None,
        }
    }

    pub fn has_any_hotkey(&self) -> bool {
        self.vol_down.is_some() || self.vol_up.is_some() || self.mute.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub language: Language,
    /// Mirrors the HKCU Run entry state; registry remains the source of truth.
    #[serde(default)]
    pub open_at_startup: bool,
    pub step_percent: u8,
    pub apps: Vec<AppBinding>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: Language::En,
            open_at_startup: false,
            step_percent: 5,
            apps: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("tray-volume-mixer").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.step_percent = cfg.step_percent.clamp(1, 50);
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Ayar klasörü oluşturulamadı: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Ayarlar JSON'a çevrilemedi: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("Ayar dosyası yazılamadı: {e}"))?;
        Ok(())
    }

    pub fn get_binding(&self, exe_name: &str) -> Option<&AppBinding> {
        self.apps
            .iter()
            .find(|b| b.exe_name.eq_ignore_ascii_case(exe_name))
    }

    pub fn get_or_insert_binding_mut(
        &mut self,
        exe_name: &str,
        display_name: &str,
    ) -> &mut AppBinding {
        if let Some(idx) = self
            .apps
            .iter()
            .position(|b| b.exe_name.eq_ignore_ascii_case(exe_name))
        {
            if !display_name.is_empty() {
                self.apps[idx].display_name = display_name.to_string();
            }
            return &mut self.apps[idx];
        }
        self.apps
            .push(AppBinding::new(exe_name.to_string(), display_name.to_string()));
        self.apps.last_mut().unwrap()
    }

    pub fn remove_binding(&mut self, exe_name: &str) {
        self.apps
            .retain(|b| !b.exe_name.eq_ignore_ascii_case(exe_name));
    }

    /// Removes any duplicate usage of `hotkey` from other slots before assigning.
    pub fn clear_duplicate_hotkey(&mut self, hotkey: &Hotkey) {
        let target = hotkey.normalized_tuple();
        for app in &mut self.apps {
            if app
                .vol_down
                .as_ref()
                .is_some_and(|h| h.normalized_tuple() == target)
            {
                app.vol_down = None;
            }
            if app
                .vol_up
                .as_ref()
                .is_some_and(|h| h.normalized_tuple() == target)
            {
                app.vol_up = None;
            }
            if app
                .mute
                .as_ref()
                .is_some_and(|h| h.normalized_tuple() == target)
            {
                app.mute = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_display_and_dedup() {
        let hk = Hotkey {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            vk: 0x26,
            key_name: "↑".into(),
        };
        assert_eq!(hk.display_string(), "Ctrl + Alt + ↑");

        let mut cfg = AppConfig::default();
        cfg.get_or_insert_binding_mut("Spotify.exe", "Spotify").vol_up = Some(hk.clone());
        cfg.clear_duplicate_hotkey(&hk);
        assert!(cfg.get_binding("spotify.exe").unwrap().vol_up.is_none());
    }
}
