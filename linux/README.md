# Sky Wallpaper — Linux Support Architecture (Ultra-light)

Goal: keep the exact same **low-RAM, zero-bloat** design as Windows (**no `ffmpeg`/`mpv`/`GStreamer` inside the background player**).

## Component Mapping

| Layer | Windows | Linux (Target) |
|---|---|---|
| Core container & parsers | `rwp-common`, `rwp-h264`, `rwp-hevc` | **Shared 100%** (same crates) |
| Data directory | `%LOCALAPPDATA%\RustWallpaper` | `$XDG_DATA_HOME/sky-wallpaper` (`~/.local/share/sky-wallpaper`) |
| IPC (Studio ↔ Player) | Named Pipe `\\.\pipe\rwp_daemon_ipc` | Unix Domain Socket `$XDG_RUNTIME_DIR/sky-wallpaper.sock` |
| One-time conversion | Media Foundation | `ffmpeg` CLI (exits after convert → **0 MB** background RAM) |
| Hardware video decode | D3D11 Video / DXVA | Direct **`libva` (VA-API)** consuming `rwp-h264` / `rwp-hevc` slices |
| Zero-copy display | DirectComposition | **Wayland `wlr-layer-shell` + `zwp_linux_dmabuf_v1`** (zero CPU copy) |
| Studio UI | `rwp-studio` (`egui` / `eframe`) | Same `rwp-studio` (`egui` supports Wayland & X11) |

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

## Current Status

- [x] `rwp-common`: Linux XDG data paths (`paths.rs`) and Unix Domain Socket IPC client (`ipc.rs`).
- [x] `linux/install.sh`: Auto-detects `apt` / `pacman` / `dnf` (with confirmation for RPM Fusion) and verifies VA-API H.264 / H.265 profiles.
- [x] `.github/workflows/linux.yml`: CI verification on `ubuntu-latest` for `rwp-common`, `rwp-h264`, and `rwp-hevc`.
- [ ] `rwp-player` Linux backend: `libva` direct slice decode + Wayland `wlr-layer-shell` DMA-BUF presenter.
- [ ] `rwp-compiler` Linux backend: `ffmpeg` one-shot converter.
