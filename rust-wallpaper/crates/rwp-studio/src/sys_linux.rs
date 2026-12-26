//! Linux / Unix platform helpers for `rwp-studio`.

use rwp_common::paths;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const WINDOW_TITLE: &str = "Sky Wallpaper";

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
    Command::new(&exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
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
