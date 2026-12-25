//! rwp-studio: giao diện quản lý Nền Động. GUI subsystem (không có cửa sổ console).
//! Đóng cửa sổ (nút X) = thoát hẳn tiến trình (0 MB RAM); rwp-player vẫn chạy nền.
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod online;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod worker;

#[cfg(not(windows))]
fn main() {
    eprintln!("rwp-studio chỉ chạy trên Windows.");
}

#[cfg(windows)]
fn main() {
    if !sys::acquire_single_instance() {
        return;
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(sys::WINDOW_TITLE)
            .with_icon(eframe::egui::IconData { rgba: include_bytes!("../icon.rgba").to_vec(), width: 256, height: 256 })
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size([680.0, 560.0])
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        sys::WINDOW_TITLE,
        options,
        Box::new(|cc| Ok(Box::new(app::StudioApp::new(cc)))),
    ) {
        // GUI subsystem không có console: ghi lỗi (vd. thiếu OpenGL) ra tệp để còn biết đường sửa.
        let dir = rwp_common::paths::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("studio-error.log"), format!("Không mở được giao diện: {e}\n"));
    }
    // Thoát cứng: không để luồng nền nào giữ tiến trình lại.
    std::process::exit(0);
}
