# Sky Wallpaper

A lightweight live wallpaper engine for Windows. Sky Wallpaper plays a video as your desktop background using the GPU video decoder, with memory usage far below other live-wallpaper apps â€” typically a few megabytes, not hundreds.

## Table of contents

- [Why Sky Wallpaper](#why-sky-wallpaper)
- [Features](#features)
- [Screenshots](#screenshots)
- [System requirements](#system-requirements)
- [Installation](#installation)
- [How to use it](#how-to-use-it)
- [How the low memory usage works](#how-the-low-memory-usage-works)
- [Building from source](#building-from-source)
- [FAQ](#faq)
- [Status / roadmap](#status--roadmap)
- [License](#license)

## Why Sky Wallpaper

Most live-wallpaper apps keep a large, general-purpose render engine resident in memory the entire time, even when all they're actually doing is looping a video clip. That engine usually brings along a browser renderer, a scripting runtime, a physics/particle system, or all three â€” useful for interactive wallpapers, but pure overhead for the common case of "just play this video on my desktop."

Sky Wallpaper's background player is a minimal, purpose-built Win32 process built directly on DXVA2/Media Foundation. It does exactly one job: decode a pre-converted, GPU-ready video and present each frame to the desktop. There is no browser engine, no general scripting runtime, no physics engine, and no extra compositing layers â€” which is why its memory footprint is measured in single-digit megabytes instead of tens or hundreds.

| App | Typical RAM (background/player process) |
|---|---|
| Wallpaper Engine | ~20â€“60 MB |
| Lively Wallpaper | ~150â€“330 MB |
| **Sky Wallpaper** | **~3â€“5 MB** |

Notes on that table:
- The Wallpaper Engine / Lively figures are commonly reported public numbers for those apps, not measured side-by-side on the identical machine in this repo â€” treat them as context for scale, not a controlled lab benchmark.
- The Sky Wallpaper number *is* measured on the developer's machine (see [Screenshots](#screenshots) below) and is reproducible: both Windows Task Manager and the app's own in-app status readout report the same order of magnitude independently.

## Features

- **Add any video as wallpaper.** Pick an `.mp4`, `.mkv`, or other video file Windows can decode, and Sky Wallpaper converts it once into a GPU-ready format (H.264 or H.265). The converted copy â€” not the original file â€” is what gets played on loop as your desktop background, so playback is smooth and cheap on CPU regardless of the source file's original codec or container.
- **Resolution control.** Convert at 720p, 1080p, 2K, 4K, or set a custom resolution. Higher resolutions look sharper on large/high-DPI monitors but use more disk space per video. H.265 produces smaller files than H.264 at the same resolution and quality; if your PC's GPU can't encode H.265, the converter automatically falls back to H.264 so conversion still succeeds.
- **Adjustable playback frame rate.** Choose 15, 30, or 60 FPS for playback. Lower frame rates reduce CPU/GPU load, which is useful on laptops running on battery or on lower-powered machines.
- **Library management.** Every video you've converted shows up in the Library tab with its resolution, codec, frame rate, duration, and disk space used. You can:
  - Switch which one is active as your current wallpaper with a single click ("In use").
  - Delete a single wallpaper you no longer want, freeing its disk space immediately (the app shows you how much space was freed).
  - Delete all converted data at once if you want to start fresh.
- **Transparent about disk and memory usage.** The Library screen shows total disk space in use and where the cache folder lives on disk (`%LOCALAPPDATA%\RustWallpaper\cache`). The status bar at the bottom of the window shows the current playback frame position and the background player's live RAM usage in real time â€” the number isn't just a marketing claim, you can watch it yourself while it's running.
- **English / Vietnamese interface.** Switch the display language from Settings at any time; takes effect immediately.
- **Runs as a separate background process.** The video player that actually renders the wallpaper is a different, lightweight process from the Studio window you interact with. Closing the Studio UI does not stop the wallpaper â€” it keeps playing in the background using its own small footprint.
- **No administrator rights required.** The installer installs to your user profile (`%LOCALAPPDATA%\Programs\Sky Wallpaper`), so it works on managed/restricted Windows accounts too.

## Screenshots

**Library â€” add a video, pick format/resolution/FPS, and manage every converted wallpaper you have:**

![Library screen](screenshots/library-screen.png)

In this screenshot: a 3840Ã—2160 (4K) H.265 video at 60 FPS, 18.8 seconds long, taking 62.7 MB of disk space, currently marked "In use." The bottom status bar reports `Playing H.265 (frame 237/1130) Â· RAM rwp-player: 3.1 MB` â€” the player process's own self-reported memory use while actively decoding and presenting 4K video.

**Settings â€” language switch, frame rate presets, and resolution presets:**

![Settings screen](screenshots/settings-screen.png)

Language is set to **English** here; the same screen in Vietnamese shows the identical controls with translated labels. Frame rate and resolution are both changeable at any time â€” resolution changes apply to videos converted from that point on, not retroactively to already-converted files.

**Real-world memory usage in Windows Task Manager**, filtered to "sky", while the wallpaper is actively playing:

![Task Manager showing ~3.9 MB RAM usage](screenshots/ram-task-manager.png)

`Sky Wallpaper - Background` â€” the actual rendering process â€” sits at **3.9 MB** memory, **1% CPU**, and effectively 0% disk/network. This is Windows' own accounting (Working Set in Task Manager), independent of anything the app reports about itself, which is why it's included as a second, independent confirmation of the in-app RAM readout shown above.

## System requirements

- Windows 10 or Windows 11, 64-bit.
- A GPU with hardware video decode support (practically any GPU from the last decade qualifies; this is the same decoder Windows itself uses to play video).
- No specific RAM/CPU minimums beyond what's needed to run Windows itself â€” the app's own footprint is a few megabytes.

## Installation

1. Go to the [Releases](../../releases) page and download `SkyWallpaper-1.0.0-setup.exe`.
2. Run the installer. It does **not** require administrator rights and installs under your own user profile.
3. Launch **Sky Wallpaper** from the Start menu (or let the installer's finish screen launch it for you).
4. Go to **Library â†’ Add video...**, pick a video file from your PC.
5. Choose the target resolution and max FPS (or use the defaults) and confirm. The app converts the video once â€” this can take anywhere from a few seconds to a couple of minutes depending on the video's length and your chosen resolution.
6. Once conversion finishes, the video is applied as your desktop wallpaper automatically and marked "In use" in the Library.

## How to use it

- **Switch wallpapers:** open Library, click "In use" on any other converted video in your list to make it the active wallpaper.
- **Free up disk space:** click "Delete" on a video you no longer want, or "Delete all data" to clear everything in the cache folder and start over.
- **Change playback smoothness vs. battery life:** go to Settings â†’ Playback frame rate, pick 15/30/60 FPS.
- **Change quality vs. disk space for future conversions:** go to Settings â†’ Conversion resolution.
- **Change the app's display language:** go to Settings â†’ Language.
- **Check it's actually running and how much it's using:** look at the status bar at the bottom of the Studio window, or open Task Manager and search "sky" â€” you should see `Sky Wallpaper - Background` as a separate process from the Studio window.

## How the low memory usage works

The architecture that gets Sky Wallpaper's memory down to single-digit megabytes:

1. **Conversion happens once, up front**, not on every playback. When you add a video, it's transcoded immediately into a GPU-friendly H.264/H.265 stream sized to your target resolution. All the expensive work (decoding the original container/codec, scaling, re-encoding) happens during this one-time conversion step, not during normal playback.
2. **The player is a dedicated, minimal process.** `rwp-player` does nothing except open the converted video via Media Foundation/DXVA2 (Windows' own hardware video decode APIs) and present the decoded frames directly â€” no browser engine, no scripting runtime, no general-purpose UI toolkit loaded into that process.
3. **The Studio UI is a separate process.** The window you interact with to manage your library and settings is a different process from the one actually rendering your wallpaper. You can close the Studio window to get it out of your way, and the wallpaper keeps playing from the lightweight player process alone.
4. **Decoding is GPU-accelerated**, so the CPU and system RAM aren't doing the heavy lifting of video decode â€” that work happens on dedicated hardware on your GPU, which is also why CPU usage stays low (around 1% in the Task Manager screenshot above) even while actively playing 4K video.

## Building from source

The source code is available both as a release asset (`sky-wallpaper-source-code.zip` on the [Releases](../../releases) page) and directly in this repository.

Requirements:
- [Rust](https://www.rust-lang.org/) (stable toolchain, 2021 edition), installed via `rustup`.
- [NSIS](https://nsis.sourceforge.io/) (Nullsoft Scriptable Install System), only needed if you want to produce the `.exe` installer rather than just the raw binaries. Installable via `winget install NSIS.NSIS`.

Build steps (PowerShell, from the repository root):

```powershell
cargo build --release -p rwp-studio -p rwp-player
```

This produces `rwp-studio.exe` and `rwp-player.exe` under `target\release\`. To also produce the installer:

```powershell
$bin  = (Resolve-Path "target\release").Path
$icon = (Resolve-Path "crates\rwp-studio\sky.ico").Path
$out  = Join-Path (Get-Location) "SkyWallpaper-1.0.0-setup.exe"
& "C:\Program Files (x86)\NSIS\makensis.exe" "-DBIN=$bin" "-DICON=$icon" "-DOUT=$out" installer\sky-wallpaper.nsi
```

## FAQ

**Does it work with any video file?**
Any video Windows itself can decode (via its built-in codecs) can be added â€” Sky Wallpaper converts it to its own internal format before playback, so the original file's format doesn't need to match what the player understands directly. Audio in the source video is dropped (wallpapers play silently); the converted video must have the same aspect ratio as your chosen target resolution, or the app shows an error asking you to adjust it.

**How long does conversion take?**
Roughly proportional to the video's length and chosen resolution â€” as a reference point, an 18.8-second clip converted to 4K/H.265 took under a minute on the developer's machine. Longer videos and higher resolutions take proportionally longer.

**Does closing the app stop the wallpaper?**
Closing the Studio window does not stop playback â€” the wallpaper is driven by a separate background process. Use the Library to switch to a different wallpaper or stop the current one if you want to change what's shown.

**Why is memory usage so much lower than other wallpaper apps?**
See [How the low memory usage works](#how-the-low-memory-usage-works) above â€” in short, no general-purpose render/scripting engine is kept resident; the player process only knows how to decode and present one pre-converted video stream.

**Is this open source?**
The source is public for anyone to view, but it is not open source in the permissive sense â€” all rights are reserved. Using, copying, modifying, or redistributing it requires the author's written permission. See [License](#license).

## Status / roadmap

**Shipped in 1.0.0:** video-to-wallpaper conversion (H.264/H.265, multiple resolution presets), adjustable playback frame rate, library management (switch/delete/delete-all), live RAM/frame readout, English/Vietnamese UI, no-admin-required installer.

**Planned for later versions:** desktop widgets (clock and similar small overlays), weather display, now-playing music info, and a community-contributed skin library.

## License

All rights reserved â€” see [LICENSE](LICENSE). The source is public for viewing/reference; using, copying, modifying, or redistributing it requires the author's written permission first.

