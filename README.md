# PRESSURE

Cross-platform H.264 video compression desktop app built in Rust. Designed for static-content video — interviews, podcasts, talks — where you get massive compression ratios without visible quality loss.

Automatically detects the best available hardware encoder (NVENC on NVIDIA, VideoToolbox on macOS) and falls back to libx264 on CPU. Queue-based, drag & drop, live progress.

![Rust](https://img.shields.io/badge/rust-1.75+-orange) ![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue)

---

## Features

- **3 quality presets** — Alta (CQ 21 / CRF 19) · Balanceado (CQ 24 / CRF 22) · Máx. ahorro (CQ 27 / CRF 25)
- **Hardware encoder detection** — smoke-tests real frame encoding, not just capability listing. Falls back gracefully
  - NVENC `h264_nvenc` — NVIDIA, Linux + Windows
  - VideoToolbox `h264_videotoolbox` — macOS
  - libx264 — CPU fallback, all platforms
- **Video queue** — drag & drop or browse; processes sequentially
- **Live progress** — percentage, encode speed multiplier, ETA, output size so far
- **Live telemetry** — CPU% and RAM sampled every 2 s during encoding
- **Colored log panel** — per-level colors (INFO / OK / WARN / ERR / HW), collapsible, opens log folder
- **Desktop notifications** — on queue completion (Linux/macOS via libnotify; Windows skips gracefully)
- **Context menu integration** — Windows only, registered from inside the app (no admin required, HKCU)
- **CLI support** — pass video paths as arguments, pre-loads queue on startup
- **Config persistence** — remembers output folder across sessions (`~/.config/pressure/config.json`)
- **12 MB binary** — vs 170 MB Python + PyInstaller equivalent

---

## Requirements

- **Rust 1.75+** — [rustup.rs](https://rustup.rs)
- **ffmpeg** in PATH or alongside the binary
  - The installer can download it and embed it next to the binary if missing
  - Linux: `sudo apt install ffmpeg` / `sudo pacman -S ffmpeg`
  - macOS: `brew install ffmpeg`
  - Windows: `winget install ffmpeg` or drop `ffmpeg.exe` + `ffprobe.exe` next to `pressure.exe`
- NVIDIA GPU with driver ≥ 530 for NVENC (optional — libx264 fallback works without GPU)

---

## Install

### Linux / macOS

```bash
git clone https://github.com/matiassanmiguel/pressure.git
cd pressure
bash install.sh
```

Compiles a release binary, installs to `~/.local/bin/` (Linux) or `/Applications/PRESSURE.app` (macOS), and registers a `.desktop` entry so it appears in your app launcher.

To update: `bash install.sh --update`  
To uninstall: `bash install.sh --uninstall`

### Windows

```
git clone https://github.com/matiassanmiguel/pressure.git
cd pressure
install.bat
```

Compiles, installs to `%LOCALAPPDATA%\Programs\pressure\`, creates a desktop shortcut and Start Menu entry.
To update: `install.bat --update`

### From source (any platform)

```bash
cargo build --release
./target/release/pressure
```

---

## Usage

**GUI** — drag video files onto the window, pick a preset, click Comprimir.

**CLI** — pre-loads files into the queue on startup:

```bash
pressure video1.mp4 video2.mkv "path/to/video3.mov"
```

**Windows context menu** — open PRESSURE → ⚙ menu → Configuración → Registrar. Adds "Comprimir con PRESSURE" to right-click on 12 video extensions. No admin required.

---

## Encoding pipeline

**NVENC (GPU)**
```
ffmpeg -i input.mp4
  -c:v h264_nvenc -preset p7 -tune hq -profile:v high
  -rc vbr -cq <21|24|27> -b:v 0
  -multipass fullres -spatial-aq 1 -temporal-aq 1 -bf 3
  -c:a aac -b:a 128k -movflags +faststart
  output_pressure.mp4
```

**VideoToolbox (macOS)**
```
ffmpeg -i input.mp4
  -c:v h264_videotoolbox -profile:v high -q:v <65|50|35>
  -c:a aac -b:a 128k -movflags +faststart
  output_pressure.mp4
```

**libx264 (CPU fallback)**
```
ffmpeg -i input.mp4
  -c:v libx264 -preset medium -profile:v high -crf <19|22|25> -bf 3
  -c:a aac -b:a 128k -movflags +faststart
  output_pressure.mp4
```

---

## Project structure

```
src/
├── main.rs         entry point
├── app.rs          egui UI, state machine, message dispatch
├── ffmpeg.rs       encoder detection, ffprobe, encode loop, progress parsing
├── queue.rs        QueueItem, ItemState, Preset, size/duration formatters
├── config.rs       config.json load/save (~/.config/pressure/)
├── logger.rs       LogLine, LogLevel, per-level colors
├── telemetry.rs    CPU/RAM sampling via sysinfo, background loop
└── platform.rs     context menu (Windows), notifications, open_folder
```

---

## Dependencies

| Crate | Purpose |
|-------|---------|
| `eframe` + `egui` | Immediate-mode GUI, cross-platform |
| `rfd` | Native file dialogs |
| `serde` + `serde_json` | Config + ffprobe JSON parsing |
| `sysinfo` | CPU / RAM telemetry |
| `chrono` | Log timestamps |
| `anyhow` | Error handling |
| `notify-rust` | Desktop notifications (Linux / macOS) |
| `winreg` | Registry context menu (Windows) |

---

## License

MIT
