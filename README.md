# Sky Wallpaper

A lightweight live wallpaper engine for Windows. Plays a video as your desktop background using the GPU decoder, with memory usage far below other live-wallpaper apps.

## Why Sky Wallpaper

Most live wallpaper apps keep a large render engine resident just to loop a video. Sky Wallpaper's background player is a minimal Win32/DXVA2 process that does one job: decode a pre-converted GPU video and present it. There is no browser engine, no general scripting runtime, and no extra render layers.

| App | Typical RAM |
|---|---|
| Wallpaper Engine | ~20–60 MB |
| Lively Wallpaper | ~150–330 MB |
| **Sky Wallpaper** | **~3–5 MB** |

(Wallpaper Engine / Lively figures are commonly reported numbers, not measured on the same machine side-by-side — treat them as context, not a lab benchmark.)

## Features

- **Add any video as wallpaper** — pick an `.mp4`/`.mkv`/etc. file and Sky Wallpaper converts it once into a GPU-ready format (H.264 or H.265), then plays that converted copy on loop as your desktop background.
- **Resolution control** — convert at 720p, 1080p, 2K, 4K, or a custom resolution. Higher resolutions look sharper but take more disk space; H.265 keeps files smaller than H.264 at the same resolution (falls back to H.264 automatically if your PC can't encode H.265).
- **Adjustable playback frame rate** — 15 / 30 / 60 FPS. Lower frame rates save CPU/GPU, useful on laptops running on battery.
- **Library management** — see every converted wallpaper, how much disk space each one uses, switch the active one with one click ("In use"), or delete wallpapers you no longer want (individually or all at once).
- **Minimal footprint, measured live** — the status bar at the bottom of the app shows the current playback frame and the background player's actual RAM usage in real time, so you can see exactly what it costs rather than take a number on faith.
- **English / Vietnamese UI** — switch the interface language from Settings.
- **Runs as a background process** — the player is a separate lightweight process from the Studio UI; closing the Studio window doesn't stop the wallpaper.

## Screenshots

**Library — add a video, pick format/resolution/FPS, manage converted wallpapers:**

![Library screen](screenshots/library-screen.png)

**Settings — language switch, frame rate, and resolution presets:**

![Settings screen](screenshots/settings-screen.png)

**Real-world memory usage in Windows Task Manager** — the background wallpaper process (`Sky Wallpaper - Background`) sitting at **3.9 MB** of memory and ~1% CPU while actively rendering:

![Task Manager showing ~3.9 MB RAM usage](screenshots/ram-task-manager.png)

The in-app status bar in the screenshots above independently reports the same order of magnitude (3.1–4.9 MB for the player process), confirming the number from two different sources.

## Installation

1. Download `SkyWallpaper-1.0.0-setup.exe` from the [Releases](../../releases) page.
2. Run it — no administrator rights required, installs to your user profile.
3. Open **Sky Wallpaper**, go to **Library → Add video...**, pick a video file, choose your target resolution/FPS, and it becomes your wallpaper once conversion finishes.

## Building from source

Source code is included as a release asset (`sky-wallpaper-source-code.zip`) and in this repository. Requirements: Rust (stable, 2021 edition) and NSIS (for building the installer). See the build notes inside the source package for exact commands.

## Status

Version 1.0.0 — core video-wallpaper engine (convert, play, manage library, settings). Planned for later versions: desktop widgets, weather, now-playing info, and a community skin library.

## License

MIT
