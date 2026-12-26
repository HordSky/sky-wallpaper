//! rwp-studio: Sky Wallpaper Studio GUI (egui/eframe).
//! Closing the window exits the Studio process completely (0 MB RAM); rwp-player stays in background.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg_attr(not(windows), path = "online_linux.rs")]
mod online;
#[cfg_attr(not(windows), path = "sys_linux.rs")]
mod sys;
mod worker;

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
        let dir = rwp_common::paths::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("studio-error.log"), format!("Failed to open Studio UI: {e}\n"));
    }
    std::process::exit(0);
}
