//! "Open at startup" support via the per-user Run key:
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Run -> "TrayVolumeMixer".

use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::PCWSTR;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "TrayVolumeMixer";

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn win32_err(code: windows::Win32::Foundation::WIN32_ERROR) -> String {
    format!("Win32 hata kodu {}", code.0)
}

/// Reads the live registry state: true if our Run value currently exists.
pub fn is_enabled() -> bool {
    let subkey = wide(RUN_KEY);
    let value = wide(VALUE_NAME);
    let mut size: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS
}

/// Command line stored in the Run value: quoted exe path + `--tray-only`.
pub fn run_command_line() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Exe yolu bulunamadı: {e}"))?;
    Ok(format!("\"{}\" --tray-only", exe.display()))
}

/// Enables (writes the Run value) or disables (deletes it) startup launch.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let subkey = wide(RUN_KEY);
    let value = wide(VALUE_NAME);

    if enabled {
        let cmd = run_command_line()?;
        let cmd_w = wide(&cmd);
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value.as_ptr()),
                REG_SZ.0,
                Some(cmd_w.as_ptr() as *const core::ffi::c_void),
                (cmd_w.len() * std::mem::size_of::<u16>()) as u32,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Başlangıç kaydı yazılamadı: {}",
                win32_err(status)
            ));
        }
        Ok(())
    } else {
        let status = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value.as_ptr()),
            )
        };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(format!(
                "Başlangıç kaydı silinemedi: {}",
                win32_err(status)
            ));
        }
        Ok(())
    }
}
