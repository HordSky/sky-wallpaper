//! Linux / Unix platform helpers for `rwp-studio`.

use rwp_common::paths;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const WINDOW_TITLE: &str = "Sky Wallpaper";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    pub is_mirrored: bool,
    pub left: i32,
    pub top: i32,
    pub label: String,
}

pub fn list_monitors() -> Vec<MonitorInfo> {
    let mut out = Vec::new();
    if let Ok(output) = Command::new("xrandr").arg("--query").output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                if !line.contains(" connected ") {
                    continue;
                }
                let mut parts = line.split_whitespace();
                let name = parts.next().unwrap_or("Display").to_string();
                let is_primary = line.contains(" primary ");
                for tok in parts {
                    if let Some((wh, pos)) = tok.split_once('+') {
                        if let Some((ws, hs)) = wh.split_once('x') {
                            if let (Ok(width), Ok(height)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                                let mut coords = pos.split('+');
                                let left = coords.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                                let top = coords.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                                out.push(MonitorInfo {
                                    width,
                                    height,
                                    is_primary,
                                    is_mirrored: false,
                                    left,
                                    top,
                                    label: name,
                                });
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    if out.is_empty() {
        out.push(MonitorInfo {
            width: 1920,
            height: 1080,
            is_primary: true,
            is_mirrored: false,
            left: 0,
            top: 0,
            label: "Display 1".into(),
        });
    }
    out
}

pub fn acquire_single_instance() -> bool {
    true
}

pub fn player_exe() -> PathBuf {
    std::env::current_exe()
        .map(|p| p.with_file_name("rwp-player"))
        .unwrap_or_else(|_| PathBuf::from("rwp-player"))
}

pub fn is_own_player(reported: &str) -> bool {
    fn norm(p: &Path) -> String {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        c.to_string_lossy().into_owned()
    }
    !reported.is_empty() && norm(Path::new(reported)) == norm(&player_exe())
}

pub fn spawn_player() -> Result<(), String> {
    let exe = player_exe();
    if !exe.is_file() {
        return Err(format!("Could not find {}", exe.display()));
    }
    // Keep the daemon's stderr/stdout in player.log instead of discarding it with
    // Stdio::null(): dynamic-loader failures (e.g. missing libva.so.2) and startup
    // panics used to leave no trace when Studio reported "not responding".
    let log_path = paths::data_dir().join("player.log");
    let log_file = std::fs::create_dir_all(paths::data_dir())
        .ok()
        .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok());
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null());
    match log_file {
        Some(file) => match file.try_clone() {
            Ok(err_file) => {
                cmd.stdout(Stdio::from(file));
                cmd.stderr(Stdio::from(err_file));
            }
            Err(_) => {
                cmd.stdout(Stdio::from(file));
                cmd.stderr(Stdio::null());
            }
        },
        None => {
            cmd.stdout(Stdio::null());
            cmd.stderr(Stdio::null());
        }
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to start rwp-player: {e}"))
}

fn autostart_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("autostart").join("sky-wallpaper.desktop"))
}

pub fn autostart_enabled() -> bool {
    autostart_file().is_some_and(|p| p.is_file())
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    let path = autostart_file().ok_or("Could not determine XDG autostart directory")?;
    if enable {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=Sky Wallpaper\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
            player_exe().display()
        );
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
    } else if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    let _ = paths::data_dir();
    Ok(())
}

pub fn log_studio(msg: &str) -> String {
    eprintln!("rwp-studio: {msg}");
    paths::data_dir().join("studio.log").display().to_string()
}

pub fn show_error_box(text: &str) {
    eprintln!("rwp-studio: {text}");
}

pub fn set_lock_screen_image(_image_path: &Path) -> Result<String, String> {
    Err("Lock screen wallpaper API is currently Windows-only.".into())
}

pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
