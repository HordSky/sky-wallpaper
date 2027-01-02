//! Đường dẫn dữ liệu:
//! - Windows: `%LOCALAPPDATA%\RustWallpaper`
//! - Linux / Unix: `$XDG_DATA_HOME/sky-wallpaper` (mặc định `~/.local/share/sky-wallpaper`)

use std::path::PathBuf;

#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("RustWallpaper")
}

#[cfg(not(windows))]
pub fn data_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(xdg).join("sky-wallpaper");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join(".local").join("share").join("sky-wallpaper");
    }
    std::env::temp_dir().join("sky-wallpaper")
}

/// Đường dẫn Unix Domain Socket dùng cho IPC trên Linux/Unix.
#[cfg(unix)]
pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir).join("sky-wallpaper.sock");
    }
    std::env::temp_dir().join("sky-wallpaper.sock")
}

/// Thư mục chứa các file `.rwp` đã chuyển đổi.
pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// Liệt kê các file `.rwp` và `.rwps` trong thư mục cache (không đệ quy), sắp theo tên.
pub fn list_rwp_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match std::fs::read_dir(cache_dir()) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .map(|x| x.eq_ignore_ascii_case("rwp") || x.eq_ignore_ascii_case("rwps"))
                        .unwrap_or(false)
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

/// Tổng dung lượng (byte) của thư mục cache.
pub fn cache_size_bytes() -> u64 {
    list_rwp_files()
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum()
}
