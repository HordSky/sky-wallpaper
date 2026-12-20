//! rwp-dxvatest (bước 3): giải mã H.264 / H.265 bằng GPU (D3D11 Video / DXVA) và hiện sau icon desktop.
//!
//! Chạy: `rwp-dxvatest.exe <tep.rwp | video.mp4> [--seconds N] [--sync N]`.
//! Tự kiểm chứng: so mã của từng khung giải mã với bảng `<tên tệp>.adler.txt` (cạnh exe hoặc cạnh tệp),
//! tạo bằng `ffmpeg -i <clip> -fps_mode passthrough -pix_fmt nv12 -f framecrc <tên>.adler.txt`
//! (với `.rwp`, xuất `<clip>` bằng `rwp-pack annexb`). Với H.265 có thể đặt `RWP_HEVC_QMATRIX=1`.
//! Kết quả ghi vào `%LOCALAPPDATA%\RustWallpaper\dxva-test.log`.
#![windows_subsystem = "windows"]

mod adler;
#[cfg_attr(not(windows), allow(dead_code))]
mod nguon;
mod view;

#[cfg(windows)]
#[allow(dead_code)]
#[path = "../../rwp-player/src/desktop.rs"]
mod desktop;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod util;

#[cfg(not(windows))]
fn main() {
    eprintln!("rwp-dxvatest chỉ chạy trên Windows.");
}

#[cfg(windows)]
fn main() {
    run::run();
}
