//! rwp-nv12test (bước 2c): thử rủi ro lớn nhất của đường 2, chưa giải mã.
//!
//! Hiện một mặt NV12 tô sẵn (vạch màu) lên desktop, phía SAU icon, bằng decode swapchain
//! của DXGI gắn vào DirectComposition. Kết quả ghi vào `%LOCALAPPDATA%\RustWallpaper\nv12-test.log`.
//! Dùng lại nguyên file `desktop.rs` của rwp-player để gắn cửa sổ giống hệt player thật.
#![windows_subsystem = "windows"]

mod nv12;

#[cfg(windows)]
#[allow(dead_code)]
#[path = "../../rwp-player/src/desktop.rs"]
mod desktop;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod util;

#[cfg(not(windows))]
fn main() {
    eprintln!("rwp-nv12test chỉ chạy trên Windows.");
}

#[cfg(windows)]
fn main() {
    probe::run();
}
