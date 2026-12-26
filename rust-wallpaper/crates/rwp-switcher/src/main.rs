//! Overlay đổi hình nền siêu nhẹ: Win32 + tự vẽ 3D bằng CPU, không egui/OpenGL.
#![windows_subsystem = "windows"]
#[cfg(windows)]
mod win;
fn main() {
    #[cfg(windows)]
    win::run(std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(1));
}
