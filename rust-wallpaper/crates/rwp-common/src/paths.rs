//! Đường dẫn dữ liệu: `%LOCALAPPDATA%\RustWallpaper`.

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("RustWallpaper")
}

/// Thư mục chứa các file `.rwp` đã chuyển đổi.
pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// Liệt kê các file `.rwp` trong thư mục cache (không đệ quy), sắp theo tên.
pub fn list_rwp_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match std::fs::read_dir(cache_dir()) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().map(|x| x.eq_ignore_ascii_case("rwp")).unwrap_or(false)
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
