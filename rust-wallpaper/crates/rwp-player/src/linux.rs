//! Minimal Linux daemon for `rwp-player`.
//!
//! Uses a Unix Domain Socket (`$XDG_RUNTIME_DIR/sky-wallpaper.sock`), zero external media
//! frameworks (no ffmpeg/mpv/GStreamer), validates `.rwp` v2/v3 streams via `rwp-h264`/`rwp-hevc`,
//! tracks RSS via `/proc/self/status`, and checks battery state via `/sys/class/power_supply`.
//!
//! Note: Direct GPU rendering via `libva` (VA-API) + Wayland `wlr-layer-shell` DMA-BUF is
//! the next milestone to be wired and verified on live Linux GPU hardware.

use crate::stream::Stream;
use rwp_common::v2::{self, Kind};
use rwp_common::{paths, AppSettings, IpcCommand, IpcResponse, PauseReason, PlayerState, StatusInfo};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_REQUEST: usize = 64 * 1024;

struct Daemon {
    settings: AppSettings,
    wallpaper: Option<PathBuf>,
    stream: Option<Stream>,
    state: PlayerState,
    last_error: String,
    quit: bool,
}

impl Daemon {
    fn new() -> Self {
        let mut d = Daemon {
            settings: AppSettings::load(),
            wallpaper: None,
            stream: None,
            state: PlayerState::Idle,
            last_error: String::new(),
            quit: false,
        };
        if let Some(p) = d.settings.current_wallpaper.clone() {
            if let Err(e) = d.load_wallpaper(Path::new(&p)) {
                eprintln!("sky-wallpaper: could not load saved wallpaper: {e}");
                d.last_error = e;
            }
        }
        d
    }

    fn load_wallpaper(&mut self, path: &Path) -> Result<(), String> {
        let kind = v2::detect(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match kind {
            Kind::V2H264 | Kind::V3Hevc => {
                let s = Stream::open(path)?;
                self.stream = Some(s);
                self.wallpaper = Some(path.to_path_buf());
                self.last_error = String::new();
                self.state = self.desired_state();
                Ok(())
            }
            Kind::V1Bc1 => Err("v1 BC1 wallpapers are not supported on Linux".into()),
        }
    }

    fn desired_state(&self) -> PlayerState {
        if self.wallpaper.is_none() {
            PlayerState::Idle
        } else if self.settings.pause_on_battery && on_battery() {
            PlayerState::HardPause(PauseReason::Battery)
        } else {
            // Daemon keeps the validated stream ready; Wayland wlr-layer-shell + VA-API
            // presentation backend will transition this to active GPU output.
            PlayerState::ManualPause
        }
    }

    fn handle(&mut self, cmd: IpcCommand) -> IpcResponse {
        match cmd {
            IpcCommand::LoadWallpaper { path } => match self.load_wallpaper(Path::new(&path)) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => {
                    self.last_error = message.clone();
                    IpcResponse::Error { message }
                }
            },
            IpcCommand::UpdateSettings { settings } => {
                self.settings = settings.normalized();
                self.state = self.desired_state();
                IpcResponse::Ok
            }
            IpcCommand::StopAndUnload => {
                self.stream = None;
                self.wallpaper = None;
                self.state = PlayerState::Idle;
                self.last_error = String::new();
                IpcResponse::Ok
            }
            IpcCommand::GetStatus => {
                let (frame_count, codec) = match &self.stream {
                    Some(s) => (s.frame_count, if s.is_hevc() { "H.265" } else { "H.264" }.to_string()),
                    None => (0, String::new()),
                };
                IpcResponse::Status(StatusInfo {
                    state: self.state,
                    wallpaper: self.wallpaper.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    ram_bytes: rss_bytes(),
                    fps: self.settings.fps,
                    frame: 0,
                    frame_count,
                    codec,
                    exe: std::env::current_exe()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    error: self.last_error.clone(),
                })
            }
            IpcCommand::Shutdown => {
                self.quit = true;
                IpcResponse::Ok
            }
        }
    }
}

/// Read current resident set size (VmRSS) from `/proc/self/status` with zero heap allocations.
fn rss_bytes() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                return kb * 1024;
            }
        }
    }
    0
}

/// Return `true` if a system battery exists and no mains AC adapter is online.
fn on_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    let mut has_battery = false;
    let mut ac_online = false;
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Battery" => has_battery = true,
            "Mains" => {
                if std::fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1" {
                    ac_online = true;
                }
            }
            _ => {}
        }
    }
    has_battery && !ac_online
}

fn handle_client(stream: UnixStream, daemon: &mut Daemon) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    let resp = match reader.read_line(&mut line) {
        Ok(0) | Err(_) => IpcResponse::Error { message: "empty request".into() },
        Ok(n) if n > MAX_REQUEST => IpcResponse::Error { message: "request too large".into() },
        Ok(_) => match serde_json::from_str::<IpcCommand>(line.trim()) {
            Ok(cmd) => daemon.handle(cmd),
            Err(e) => IpcResponse::Error { message: format!("invalid command: {e}") },
        },
    };
    if let Ok(mut bytes) = serde_json::to_vec(&resp) {
        bytes.push(b'\n');
        let mut writer = &stream;
        let _ = writer.write_all(&bytes);
        let _ = writer.flush();
    }
}

pub fn run() {
    let sock_path = paths::socket_path();
    if let Some(parent) = sock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    // Remove stale socket if no live daemon answers.
    if sock_path.exists() {
        if UnixStream::connect(&sock_path).is_ok() {
            eprintln!("rwp-player is already running ({})", sock_path.display());
            return;
        }
        let _ = std::fs::remove_file(&sock_path);
    }

    let listener = match UnixListener::bind(&sock_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("rwp-player: failed to bind {}: {e}", sock_path.display());
            return;
        }
    };
    eprintln!(
        "rwp-player {} (Linux daemon, Unix socket: {}, RSS: {:.1} MB)",
        env!("CARGO_PKG_VERSION"),
        sock_path.display(),
        rss_bytes() as f64 / 1_048_576.0
    );
    eprintln!("Note: Wayland wlr-layer-shell + VA-API DMA-BUF display backend is not yet enabled in this build.");

    let mut daemon = Daemon::new();
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => handle_client(stream, &mut daemon),
            Err(e) => eprintln!("rwp-player: accept error: {e}"),
        }
        if daemon.quit {
            break;
        }
    }
    let _ = std::fs::remove_file(&sock_path);
}
