//! rwp-studio: Sky Wallpaper Studio GUI (egui/eframe).
//! Closing the window exits the Studio process completely (0 MB RAM); rwp-player stays in background.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg_attr(not(windows), path = "online_linux.rs")]
mod online;
#[cfg_attr(not(windows), path = "sys_linux.rs")]
mod sys;
mod skyvm_cc;
mod we_pkg;
mod worker;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--convert-we") {
        let target_id = args.get(pos + 1).map(String::as_str).unwrap_or("");
        let log_path = rwp_common::paths::data_dir().join("studio_cli.log");
        let run = (|| -> Result<String, String> {
            let dir = we_pkg::detect_we_dir()
                .ok_or_else(|| "Không tìm thấy thư mục Wallpaper Engine Workshop".to_string())?;
            let items = we_pkg::scan_we_dir(&dir)?;
            let item = items
                .iter()
                .find(|i| i.id == target_id)
                .ok_or_else(|| format!("Không tìm thấy WE item id={target_id}"))?;
            let settings = rwp_common::AppSettings::load();
            let stats = we_pkg::convert_pkg_to_rwps(item, &settings, settings.fps, |msg| {
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, format!("[prog] {msg}\n").as_bytes()));
            })?;
            Ok(format!(
                "OK {} | layers={} tex={} emitters={} size={:.2}MB vram={:.2}MB (orig {:.2}MB)",
                stats.output_path.display(),
                stats.layers,
                stats.unique_textures,
                stats.emitters,
                stats.output_bytes as f64 / (1024.0 * 1024.0),
                stats.rwps_vram_bytes as f64 / (1024.0 * 1024.0),
                stats.original_vram_bytes as f64 / (1024.0 * 1024.0),
            ))
        })();
        let msg = match run {
            Ok(s) => s,
            Err(e) => format!("ERR: {e}"),
        };
        let _ = std::fs::write(&log_path, format!("{msg}\n"));
        println!("{msg}");
        std::process::exit(if msg.starts_with("OK ") { 0 } else { 1 });
    }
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
        // GUI (OpenGL/eframe) không khởi tạo được: ghi studio.log + hiện hộp thoại dễ hiểu
        // thay vì chỉ có biểu tượng trên khay mà không có cửa sổ (GPU cũ / driver Basic Display).
        let log_path = sys::log_studio(&format!("Không khởi tạo được cửa sổ Studio: {e}"));
        sys::show_error_box(&format!(
            "Sky Wallpaper Studio không mở được giao diện.\n\n\
             Chi tiết: {e}\n\n\
             Nguyên nhân thường gặp: driver đồ họa quá cũ, hoặc máy đang dùng Microsoft Basic Display Adapter \
             (chỉ có OpenGL 1.1) nên không đủ cho giao diện OpenGL của Studio.\n\
             Hãy cài driver GPU mới nhất từ trang của Intel / AMD / NVIDIA rồi thử lại.\n\n\
             Nhật ký chi tiết đã ghi vào:\n{log_path}"
        ));
    }
    std::process::exit(0);
}
