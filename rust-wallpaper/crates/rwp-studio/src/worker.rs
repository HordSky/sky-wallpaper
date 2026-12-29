//! Việc chạy nền của Studio: IPC với daemon, chuyển đổi video, xóa dữ liệu.

use rwp_common::i18n::{tr, trf};
use rwp_common::ipc::client::{self, IpcError};
use rwp_common::v2::{self, Kind};
use rwp_common::{
    paths, AppSettings, CustomCodec, IpcCommand, IpcResponse, ResolutionPreset, RwpHeader, StatusInfo,
};
use rwp_compiler::{
    estimated_bytes_per_sec, optimal_codec_for_size, CompileError, ConvertSummary, GpuCodec, Progress,
    VideoEncodeOptions,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// Cách chuyển video thành `.rwp`.
/// BC1 (v1) đã bỏ hẳn (15/12): không còn tạo file BC1 mới. Vẫn đọc được file BC1 cũ đã có
/// sẵn trong thư viện (xem `read_meta`), chỉ là không tạo thêm được nữa.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConvMode {
    /// Video GPU: H.264 (v2) hoặc H.265 (v3) tùy độ phân giải/cài đặt; player giải mã bằng GPU.
    Gpu,
}

/// Thông tin một tệp `.rwp` (v1, v2 hoặc v3) để hiện trong thư viện.
pub struct Meta {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub codec: &'static str,
}

pub fn read_meta(path: &Path) -> Result<Meta, String> {
    match v2::detect(path).map_err(|e| e.to_string())? {
        Kind::V1Bc1 => {
            let h = RwpHeader::read_from_path(path).map_err(|e| e.to_string())?;
            Ok(Meta { width: h.width, height: h.height, fps: f64::from(h.fps), duration: h.duration_secs(), codec: "BC1" })
        }
        kind @ (Kind::V2H264 | Kind::V3Hevc) => {
            let h = v2::read_header(path).map_err(|e| e.to_string())?;
            let codec = if kind == Kind::V3Hevc { "H.265" } else { "H.264" };
            Ok(Meta { width: h.width, height: h.height, fps: h.fps(), duration: h.duration_secs(), codec })
        }
    }
}

/// Kết quả một lần chuyển đổi thành công.
pub struct Converted {
    pub summary: ConvertSummary,
    /// Định dạng đã tạo, ví dụ `"H.265 3840×2160"` hoặc `"BC1 1920×1080"`.
    pub format: String,
}

/// Codec bắt buộc/ép theo cài đặt; `None` = để `optimal_codec_for_size` chọn.
/// 720p và 1080p luôn giữ H.264 (tương thích tối đa).
pub fn codec_for(settings: &AppSettings) -> Option<GpuCodec> {
    match settings.convert_preset {
        ResolutionPreset::P720 | ResolutionPreset::P1080 => Some(GpuCodec::H264),
        ResolutionPreset::P1440 | ResolutionPreset::P2160 => None,
        ResolutionPreset::Custom => match settings.custom_codec {
            CustomCodec::Auto => None,
            CustomCodec::H264 => Some(GpuCodec::H264),
            CustomCodec::Hevc => Some(GpuCodec::Hevc),
        },
    }
}

/// Tùy chọn mã hóa GPU dựng từ cài đặt của Studio.
pub fn encode_options(settings: &AppSettings, max_fps: u32) -> VideoEncodeOptions {
    let size = settings.convert_size();
    VideoEncodeOptions {
        width: size.map(|s| s.0),
        height: size.map(|s| s.1),
        max_fps,
        codec: codec_for(settings),
        allow_fallback: true,
    }
}

/// Mô tả đích chuyển đổi hiện tại, ví dụ `"1080p · 1920×1080 · H.264"`.
pub fn target_text(settings: &AppSettings, mode: ConvMode) -> String {
    let ConvMode::Gpu = mode;
    let preset = settings.convert_preset.label();
    let Some((w, h)) = settings.convert_size() else {
        return format!("{preset} · giữ kích thước gốc");
    };
    let codec = codec_for(settings).unwrap_or_else(|| optimal_codec_for_size(w, h));
    format!("{preset} · {w}×{h} · {}", codec.label())
}

/// Ước tính dung lượng mỗi giây video (byte) cho đích hiện tại; `None` nếu chưa biết kích thước.
#[allow(dead_code)]
pub fn bytes_per_sec(settings: &AppSettings, mode: ConvMode, fps: u32) -> Option<u64> {
    let _ = fps; // giữ tham số để không phải sửa nơi gọi; không còn nhánh BC1 cần fps riêng
    let ConvMode::Gpu = mode;
    let (w, h) = settings.convert_size()?;
    let codec = codec_for(settings).unwrap_or_else(|| optimal_codec_for_size(w, h));
    Some(estimated_bytes_per_sec(w, h, codec))
}

/// Chuyển `input` thành `.rwp` theo `settings` (độ phân giải + codec), bằng GPU (H.264/H.265).
/// Nếu video không hợp lệ cho đường GPU (ví dụ lệch tỉ lệ khung hình) thì báo lỗi thẳng —
/// không còn tự chuyển sang BC1 nữa (BC1 đã bỏ hẳn, xem ghi chú ở `ConvMode`).
pub fn convert(
    input: &Path,
    output: &Path,
    mode: ConvMode,
    settings: &AppSettings,
    max_fps: u32,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(Progress),
) -> (Result<Converted, CompileError>, Option<String>) {
    let ConvMode::Gpu = mode;
    let opts = encode_options(settings, max_fps);
    let r = rwp_compiler::convert_video_gpu(input, output, &opts, cancel, |p| {
        on_progress(Progress {
            current_frame: p.current_frame,
            estimated_total_frames: p.total_frames,
            progress_percent: p.progress_percent,
            bytes_written: p.bytes_written,
            estimated_total_bytes: 0,
        })
    });
    match r {
        Ok(r) => {
            let summary = ConvertSummary { frame_count: r.summary.frame_count, fps: r.summary.fps.round() as u32, bytes: r.summary.bytes };
            (Ok(Converted { summary, format: format!("{} {}×{}", r.codec.label(), r.width, r.height) }), r.note)
        }
        Err(e) => (Err(e), None),
    }
}

fn is_partial(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.ends_with(".rwp.part") || s.ends_with(".rwp.enc.mp4")
}

pub fn send(cmd: &IpcCommand) -> Result<IpcResponse, IpcError> {
    client::send(cmd, Duration::from_secs(10))
}

fn expect_ok(r: Result<IpcResponse, IpcError>) -> Result<(), String> {
    match r {
        Ok(IpcResponse::Ok) => Ok(()),
        Ok(IpcResponse::Error { message }) => Err(message),
        Ok(IpcResponse::Status(_)) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn get_status() -> Result<StatusInfo, IpcError> {
    match send(&IpcCommand::GetStatus)? {
        IpcResponse::Status(s) => Ok(s),
        IpcResponse::Error { message } => Err(IpcError::Protocol(message)),
        IpcResponse::Ok => Err(IpcError::Protocol(tr("thiếu trạng thái"))),
    }
}

/// Đảm bảo daemon đang chạy: nếu chưa thì khởi chạy ngầm và đợi pipe sẵn sàng.
pub fn ensure_player() -> Result<(), String> {
    if get_status().is_ok() {
        return Ok(());
    }
    crate::sys::spawn_player()?;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if get_status().is_ok() {
            return Ok(());
        }
    }
    let msg = tr("rwp-player đã được chạy nhưng chưa phản hồi (xem player.log trong %LOCALAPPDATA%\\RustWallpaper)");
    // Bản dịch dùng chung đường dẫn Windows; trên Linux thay bằng thư mục dữ liệu thật
    // (mặc định ~/.local/share/sky-wallpaper) để người dùng tìm đúng player.log.
    #[cfg(windows)]
    {
        Err(msg)
    }
    #[cfg(not(windows))]
    {
        let dir = paths::data_dir().display().to_string();
        Err(msg.replace("%LOCALAPPDATA%\\RustWallpaper", &dir))
    }
}

pub fn push_settings(settings: &AppSettings) -> Result<(), String> {
    ensure_player()?;
    expect_ok(send(&IpcCommand::UpdateSettings { settings: settings.clone() }))
}

/// Áp dụng một file `.rwp`: đồng bộ cài đặt, nạp hình nền, lưu `current_wallpaper`.
pub fn apply_wallpaper(path: &Path, settings: &AppSettings) -> Result<(), String> {
    ensure_player()?;
    expect_ok(send(&IpcCommand::UpdateSettings { settings: settings.clone() }))?;
    expect_ok(send(&IpcCommand::LoadWallpaper { path: path.to_string_lossy().into_owned() }))?;
    let mut s = settings.clone();
    s.current_wallpaper = Some(path.to_string_lossy().into_owned());
    s.save().map_err(|e| trf("Không lưu được settings.json: {0}", &[e.to_string()]))
}

/// Bảo daemon nhả file/GPU. Nếu daemon không chạy thì không có gì để nhả.
pub fn stop_and_unload() -> Result<(), String> {
    match send(&IpcCommand::StopAndUnload) {
        Ok(IpcResponse::Ok) | Ok(IpcResponse::Status(_)) => Ok(()),
        Ok(IpcResponse::Error { message }) => Err(message),
        Err(IpcError::NotRunning) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// "Bỏ áp dụng": dừng hình nền, nhả file và GPU, xóa `current_wallpaper` để lần khởi động sau không tự nạp lại.
pub fn unapply_wallpaper(settings: &AppSettings) -> Result<String, String> {
    stop_and_unload()?;
    let mut s = settings.clone();
    s.current_wallpaper = None;
    s.save().map_err(|e| trf("Không lưu được settings.json: {0}", &[e.to_string()]))?;
    Ok(tr("Đã bỏ áp dụng hình nền, desktop về hình nền Windows."))
}

/// Thoát rwp-player đang chạy (bản cũ hoặc ở thư mục khác) rồi chạy bản nằm cạnh Studio này.
pub fn restart_player() -> Result<(), String> {
    // Lỗi gửi lệnh không quan trọng: player có thể đã thoát trước khi kịp trả lời.
    let _ = send(&IpcCommand::Shutdown);
    let mut gone = false;
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if matches!(get_status(), Err(IpcError::NotRunning)) {
            gone = true;
            break;
        }
    }
    if !gone {
        return Err(tr("rwp-player đang chạy không chịu thoát. Hãy chọn Thoát ở biểu tượng khay hệ thống rồi thử lại."));
    }
    // Đợi tiến trình cũ thoát hẳn để nhả khóa single-instance trước khi chạy bản mới.
    std::thread::sleep(Duration::from_millis(600));
    ensure_player()
}

/// Xóa file, thử lại vài lần phòng khi Windows còn giữ khóa trong thoáng chốc.
pub fn remove_with_retry(path: &Path) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..10 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(trf("Không xóa được {0}: {1}", &[path.display().to_string(), last]))
}

fn same_path(a: &Path, b: &Path) -> bool {
    fn norm(p: &Path) -> String {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let s = c.to_string_lossy();
        #[cfg(windows)]
        {
            s.trim_start_matches(r"\\?\").to_lowercase()
        }
        #[cfg(not(windows))]
        {
            s.into_owned()
        }
    }
    norm(a) == norm(b)
}

pub fn delete_one(path: &Path) -> Result<String, String> {
    let mut disk = AppSettings::load();
    let running = get_status().ok().and_then(|s| s.wallpaper);
    let is_running = running.as_deref().is_some_and(|w| same_path(Path::new(w), path));
    let is_saved = disk.current_wallpaper.as_deref().is_some_and(|w| same_path(Path::new(w), path));
    if is_running || (running.is_none() && is_saved) {
        stop_and_unload()?;
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    remove_with_retry(path)?;
    let _ = std::fs::remove_file(path.with_extension("jpg"));
    if is_saved || is_running {
        disk.current_wallpaper = None;
        let _ = disk.save();
    }
    Ok(trf("Đã xóa {0} (giải phóng {1})", &[file_label(path), fmt_bytes(size)]))
}

/// "Xóa hết dữ liệu": dừng hình nền, đợi daemon nhả file, rồi xóa sạch cache.
pub fn delete_all(settings: &AppSettings) -> Result<String, String> {
    stop_and_unload()?;
    let mut freed = 0u64;
    let mut count = 0usize;
    let mut files: Vec<PathBuf> = paths::list_rwp_files();
    // Cả file .rwp.part còn sót lại.
    if let Ok(rd) = std::fs::read_dir(paths::cache_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if is_partial(&p) {
                files.push(p);
            }
        }
    }
    for p in files {
        freed += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        remove_with_retry(&p)?;
        count += 1;
    }
    let mut s = settings.clone();
    s.current_wallpaper = None;
    let _ = s.save();
    Ok(trf("Đã xóa {0} tệp, giải phóng {1}", &[count.to_string(), fmt_bytes(freed)]))
}

/// Dọn các file `.part` bị bỏ dở (vd. Studio bị tắt đột ngột khi đang chuyển đổi).
pub fn cleanup_partials() {
    if let Ok(rd) = std::fs::read_dir(paths::cache_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if is_partial(&p) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

pub fn file_label(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Tạo đường dẫn `.rwp` trong cache từ tên video, không đè file cũ.
pub fn output_path_for(input: &Path) -> PathBuf {
    let stem: String = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into())
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' || c == '.' { c } else { '_' })
        // Tên quá dài làm đường dẫn tệp tạm vượt giới hạn 260 ký tự của Windows.
        .take(60)
        .collect();
    let stem = stem.trim_end_matches([' ', '.']);
    let dir = paths::cache_dir();
    let mut p = dir.join(format!("{stem}.rwp"));
    let mut n = 2;
    while p.exists() || crate::worker::part_exists(&p) {
        p = dir.join(format!("{stem} ({n}).rwp"));
        n += 1;
    }
    p
}

pub fn part_exists(p: &Path) -> bool {
    rwp_compiler::part_path(p).exists() || {
        let mut t = p.as_os_str().to_owned();
        t.push(".enc.mp4");
        PathBuf::from(t).exists()
    }
}

pub fn fmt_bytes(b: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    const MB: f64 = 1_048_576.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.2} GB", f / GB)
    } else if f >= MB {
        format!("{:.1} MB", f / MB)
    } else {
        format!("{:.0} KB", f / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_handles_identical_and_different_paths() {
        let a = Path::new("foo/bar.rwp");
        assert!(same_path(a, Path::new("foo/bar.rwp")));
        assert!(!same_path(a, Path::new("foo/baz.rwp")));
    }

    #[cfg(windows)]
    #[test]
    fn same_path_ignores_case_and_verbatim_prefix_on_windows() {
        let a = Path::new(r"\\?\C:\Cache\WallPaper.RWP");
        let b = Path::new(r"C:\cache\wallpaper.rwp");
        assert!(same_path(a, b));
    }
}
