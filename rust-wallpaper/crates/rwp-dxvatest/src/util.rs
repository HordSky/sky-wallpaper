//! Nhật ký `dxva-test.log` và đo bộ nhớ của tiến trình.
//! Tên `log` được `desktop.rs` (dùng chung với player) gọi qua `crate::util::log`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;
use windows::Win32::System::Memory::{SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS};
use windows::Win32::System::ProcessStatus::{EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

fn started() -> &'static Instant {
    static T: OnceLock<Instant> = OnceLock::new();
    T.get_or_init(Instant::now)
}

pub fn log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("RustWallpaper").join("dxva-test.log")
}

/// Tạo mới (xóa nội dung cũ) tệp nhật ký.
pub fn init_log() {
    let _ = started();
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::File::create(&path);
}

pub fn log(msg: &str) {
    let t = started().elapsed().as_secs_f64();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(f, "[{t:7.2}s] {msg}");
    }
}

/// Bố cục PROCESS_MEMORY_COUNTERS_EX2 (có PrivateWorkingSetSize), giống player.
#[repr(C)]
#[derive(Default)]
struct PmcEx2 {
    cb: u32,
    page_fault_count: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_usage: usize,
    private_working_set: usize,
    shared_commit: u64,
}

/// Private Working Set (cột "Bộ nhớ" của Task Manager) tính bằng MB; 0.0 nếu không đọc được.
pub fn private_ws_mb() -> f64 {
    unsafe {
        let mut c = PmcEx2 { cb: std::mem::size_of::<PmcEx2>() as u32, ..Default::default() };
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut PmcEx2 as *mut PROCESS_MEMORY_COUNTERS, c.cb).is_ok()
            && c.private_working_set != 0
        {
            return c.private_working_set as f64 / 1_048_576.0;
        }
    }
    0.0
}

/// Thu nhỏ Working Set như player vẫn làm.
pub fn trim() {
    unsafe {
        let p = GetCurrentProcess();
        let _ = EmptyWorkingSet(p);
        let _ = SetProcessWorkingSetSizeEx(p, usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0));
    }
}
