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
| Background daemon | `rwp-player.exe` (D3D11/DXVA + DirectComposition) | **`rwp-player`** daemon (Unix socket IPC + `.rwp` v2/v3 validation + `/proc/self/status` RSS + `/sys/class/power_supply` battery check) |
| Hardware video decode | D3D11 Video / DXVA | *Planned:* direct **`libva` (VA-API)** consuming `rwp-h264` / `rwp-hevc` slices |
| Zero-copy display | DirectComposition | *Planned:* **Wayland `wlr-layer-shell` + `zwp_linux_dmabuf_v1`** |
| Studio UI | `rwp-studio.exe` (`egui` / `eframe`) | *Planned:* same `rwp-studio` (`egui` supports Wayland & X11) |

## Setup H.264 / H.265 Codecs on Linux

Run the interactive helper script (installs from your distro's official repos, or asks before enabling RPM Fusion on Fedora):

```bash
chmod +x linux/install.sh
./linux/install.sh
```

For Flatpak packaging, add the standard runtime extension:

```json
"org.freedesktop.Platform.ffmpeg-full"
```

## Convert & Inspect `.rwp` Files on Linux

```bash
cd rust-wallpaper
cargo build --release -p rwp-pack -p rwp-player

# Convert any video to .rwp v2 (H.264) or v3 (H.265 with automatic H.264 fallback)
./target/release/rwp-pack pack input.mp4 wallpaper.rwp 1080p auto
./target/release/rwp-pack info wallpaper.rwp
```

## Current Status

- [x] `rwp-common`: Linux XDG data paths (`paths.rs`) and Unix Domain Socket IPC client (`ipc.rs`).
- [x] `rwp-compiler` + `rwp-pack`: One-shot `ffmpeg` conversion backend (`ffmpeg.rs`) with automatic H.265 → H.264 fallback.
- [x] `rwp-player` Linux daemon (`linux.rs`): Unix socket IPC server, single-instance lock, `.rwp` v2/v3 loading, `/proc/self/status` VmRSS reading, and `/sys/class/power_supply` battery check.
- [x] `linux/install.sh`: Auto-detects `apt` / `pacman` / `dnf` (with confirmation for RPM Fusion) and verifies VA-API H.264 / H.265 profiles.
- [x] `.github/workflows/linux.yml`: Tests and builds `rwp-pack` and `rwp-player` on `ubuntu-latest` and uploads the `sky-wallpaper-linux-preview` artifact.
- [ ] `rwp-player` Linux GPU presentation: `libva` direct slice decode + Wayland `wlr-layer-shell` DMA-BUF presenter (needs live Linux GPU verification).
- [ ] `rwp-studio` Linux build: cross-platform `sys.rs` / `online.rs` / `worker.rs`.
