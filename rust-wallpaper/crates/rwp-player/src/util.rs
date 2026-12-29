//! Tiện ích nhỏ: chuỗi UTF-16, đồng hồ QPC, nhật ký `player.log`.

use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Đường dẫn file thực thi, chỉ hỏi hệ thống một lần cho cả đời tiến trình.
pub fn exe_path() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Chuỗi đường dẫn file thực thi (cache sẵn) cho phản hồi IPC GetStatus.
pub fn exe_display() -> &'static str {
    static EXE_TEXT: OnceLock<String> = OnceLock::new();
    EXE_TEXT.get_or_init(|| exe_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

pub fn qpc_now() -> i64 {
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn qpc_freq() -> i64 {
    static F: OnceLock<i64> = OnceLock::new();
    *F.get_or_init(|| {
        let mut v = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut v);
        }
        v.max(1)
    })
}

/// QPC ticks -> đơn vị 100 ns.
pub fn qpc_to_100ns(ticks: i64) -> i64 {
    (ticks as i128 * 10_000_000 / qpc_freq() as i128) as i64
}

pub fn ms_to_qpc(ms: i64) -> i64 {
    (ms as i128 * qpc_freq() as i128 / 1000) as i64
}

const LOG_MAX: u64 = 256 * 1024;

/// Ghi một dòng vào `%LOCALAPPDATA%\RustWallpaper\player.log`. Chỉ gọi ở các
/// thời điểm hiếm (khởi động, đổi trạng thái, lỗi), không gọi mỗi khung hình.
pub fn log(msg: &str) {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    let path = PATH.get_or_init(|| {
        let dir = rwp_common::paths::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("player.log");
        if std::fs::metadata(&path).map(|m| m.len() > LOG_MAX).unwrap_or(false) {
            let _ = std::fs::remove_file(&path);
        }
        path
    });
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    // Chế độ đo ghi đều đặn: chặn log phình vô hạn trong một lần chạy dài.
    if std::fs::metadata(path).map(|m| m.len() > LOG_MAX * 8).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{h:02}:{m:02}:{s:02} UTC] {msg}");
    }
}
