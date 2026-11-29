# Tray Volume Mixer

An ultra-lightweight Windows system tray volume mixer written in Rust. Assign dedicated global shortcuts (**Volume Down**, **Volume Up**, and **Mute**) to any individual application.

## Features

- **Per-Application WASAPI Control:** Independently adjusts the volume and mute state of any running application (Spotify, Discord, Chrome, games, System Sounds, etc.) using Windows Core Audio API. Multiple audio sessions from the same executable are controlled together.
- **3 Global Shortcuts per App:** Bind separate **Down**, **Up**, and **Mute** shortcuts per application (supports modifiers, function keys, arrow keys, and Numpad keys).
- **Logarithmic (Perceptual) Volume Curve:** Maps UI and hotkey percentages through a `^2.2` audio taper curve so volume steps sound even to human ears — fine control at low volumes (`0%–20%`) and balanced steps up to `100%`.
- **Minimalist Corner OSD:** Displays a compact (`196×44 px`), non-focus-stealing, click-through overlay in the bottom-right corner with the target app's real icon whenever its volume or mute state changes via hotkey, then fades out smoothly.
- **Ultra-Low Resource Footprint:** Runs in the background as a pure Win32 tray daemon with **0.0% CPU** and **~2 MB private RAM** (no GPU/OpenGL driver kept loaded). The minimalist monochrome settings window spawns on demand when you click the tray icon and releases all memory when closed.
- **Bilingual UI (EN / TR):** Switch between English and Turkish directly from the header bar — updates the settings window, tray menu, and OSD immediately.
- **Persistent Config:** Saved automatically to `%APPDATA%\tray-volume-mixer\config.json`, including pre-configured bindings for apps that aren't currently running.

## Resource Usage (Tray Background Daemon)

| Metric | Measurement |
|---|---|
| Idle CPU | **0.00%** |
| Private RAM | **~2.0 MB** |
| Working Set | **~9.7 MB** |
| Binary Size | **~4.4 MB** |

## Build & Install

Requires Rust (`1.85+` / Edition 2024) on Windows.

```powershell
# Build release binary (no console window)
cargo build --release

# Install to %LOCALAPPDATA%\TrayVolumeMixer and add a Start Menu shortcut
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

After installation, open **Start Menu** and search for **Tray Volume Mixer**.

### CLI Flags

- `TrayVolumeMixer.exe` — Starts the tray daemon (or reuses the running one) and opens the settings window.
- `TrayVolumeMixer.exe --tray-only` — Starts silently in the system tray without opening the settings window (ideal for Windows startup).
- `TrayVolumeMixer.exe --ui` — Opens or focuses the settings window.

## License

MIT
