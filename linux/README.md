# Sky Wallpaper — Linux Support Architecture (Ultra-light)

Goal: keep the exact same **low-RAM, zero-bloat** design as Windows (**no `ffmpeg`/`mpv`/`GStreamer` inside the background player**).

## Component Mapping

| Layer | Windows | Linux |
|---|---|---|
| Core container & parsers | `rwp-common`, `rwp-h264`, `rwp-hevc` | **Shared 100%** (same crates) |
| Data directory | `%LOCALAPPDATA%\RustWallpaper` | `$XDG_DATA_HOME/sky-wallpaper` (`~/.local/share/sky-wallpaper`) |
| IPC (Studio ↔ Player) | Named Pipe `\\.\pipe\rwp_daemon_ipc` | Unix Domain Socket `$XDG_RUNTIME_DIR/sky-wallpaper.sock` |
| One-time conversion | Media Foundation | One-shot `ffmpeg` CLI (`rwp-compiler::ffmpeg`, **0 MB** background RAM) |
| CLI pack & verify tool | `rwp-pack.exe` | **`rwp-pack`** (`pack`, `mp4`, `hevc`, `info`, `annexb`) |
| Studio GUI | `rwp-studio.exe` (`egui` / `eframe`) | **`rwp-studio`** (same `egui`/`eframe` UI, `sys_linux.rs`, `online_linux.rs`) |
| Background daemon | `rwp-player.exe` (D3D11/DXVA + DirectComposition) | **`rwp-player`** daemon (Unix socket IPC + `.rwp` v2/v3 validation + `/proc/self/status` RSS + `/sys/class/power_supply` battery check) |
| Hardware video decode | D3D11 Video / DXVA | Direct **`libva` (VA-API)** C shim (`src/linux_va.c`) consuming `rwp-h264` / `rwp-hevc` slices |
| Zero-copy display | DirectComposition | **Wayland `zwlr_layer_shell_v1` + `zwp_linux_dmabuf_v1` + `wp_viewporter`** (multi-monitor + cover-crop) with **X11 VA-API `vaPutSurface` fallback** |

## Setup H.264 / H.265 Codecs & Install on Linux

```bash
chmod +x linux/install.sh
./linux/install.sh            # Installs VA-API codecs (+ copies binaries to ~/.local/bin if present)
./linux/install.sh --codecs   # Installs codecs only
./linux/install.sh --app      # Installs binaries + desktop entry only
```

For Flatpak packaging, add the standard runtime extension:

```json
"org.freedesktop.Platform.ffmpeg-full"
```

## Build from Source on Linux

```bash
# Ubuntu/Debian build dependencies:
sudo apt-get install -y pkg-config libgtk-3-dev libxkbcommon-dev libwayland-dev \
  libgl1-mesa-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libva-dev libdrm-dev

cd rust-wallpaper
cargo build --release -p rwp-studio -p rwp-player -p rwp-pack

# Convert any video to .rwp v2 (H.264) or v3 (H.265 with automatic H.264 fallback)
./target/release/rwp-pack pack input.mp4 wallpaper.rwp 1080p auto
./target/release/rwp-pack info wallpaper.rwp
```

## Current Status

- [x] `rwp-common`: Linux XDG data paths (`paths.rs`) and Unix Domain Socket IPC client (`ipc.rs`).
- [x] `rwp-compiler` + `rwp-pack`: One-shot `ffmpeg` conversion backend (`ffmpeg.rs`) with automatic H.265 → H.264 fallback.
- [x] `rwp-studio`: Full Linux port (`sys_linux.rs`, `online_linux.rs`, XDG autostart, `xdg-open`, `curl` + `sha256sum` + `ffmpeg` thumbnails).
- [x] `rwp-player` Linux GPU backend (`linux_va.c`, `linux_wayland.rs`, `linux.rs`): direct `libva` (VA-API) H.264/HEVC slice decode with `DRM_PRIME_2` DMA-BUF export, Wayland `zwlr_layer_shell_v1` (`Layer::Background`, empty input region, multi-monitor `sync_all_monitors`) + `wp_viewporter` cover-crop + `zwp_linux_dmabuf_v1` zero-copy display, X11 VA-API `vaPutSurface` fallback, Unix socket IPC, `/proc/self/status` `VmRSS`, and `/sys/class/power_supply` battery hard-pause.
- [x] `linux/install.sh` + `linux/sky-wallpaper.desktop`: Auto-detects `apt` / `pacman` / `dnf` (with confirmation for RPM Fusion) and installs binaries/desktop entry.
- [x] `.github/workflows/linux.yml`: Tests and builds `rwp-studio` (9.5 MB), `rwp-player` (737 KB), and `rwp-pack` (549 KB) on `ubuntu-latest`.
- [ ] Live Linux GPU verification: Test actual Wayland display rendering and measure real `VmRSS` on Hyprland / Sway / KDE Wayland before publishing as a stable Linux release (not attached to the Windows `v1.2.3` `latest` release yet).
