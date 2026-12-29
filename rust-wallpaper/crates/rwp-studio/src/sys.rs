//! Chức năng riêng của Windows: single-instance, khởi chạy player, tự khởi động cùng Windows.

use rwp_common::i18n::{tr, trf};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Storage::StorageFile;
use windows::System::UserProfile::LockScreen;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR, MB_OK, SW_RESTORE, SW_SHOWNORMAL,
};

pub const WINDOW_TITLE: &str = "Sky Wallpaper";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("RustWallpaperPlayer");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Trả về `false` nếu đã có Studio khác đang chạy (và đưa nó lên trước).
pub fn acquire_single_instance() -> bool {
    unsafe {
        let _ = CreateMutexW(None, true, w!("Local\\RustWallpaperStudio_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let title = wide(WINDOW_TITLE);
            if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return false;
        }
    }
    true
}

pub fn player_exe() -> PathBuf {
    std::env::current_exe()
        .map(|p| p.with_file_name("rwp-player.exe"))
        .unwrap_or_else(|_| PathBuf::from("rwp-player.exe"))
}

/// `reported` (đường dẫn do player báo qua IPC) có phải đúng `rwp-player.exe` nằm cạnh Studio này không.
/// Chuỗi rỗng (player cũ không báo) coi như không khớp.
pub fn is_own_player(reported: &str) -> bool {
    fn norm(p: &std::path::Path) -> String {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        c.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()
    }
    !reported.is_empty() && norm(std::path::Path::new(reported)) == norm(&player_exe())
}

/// Khởi chạy rwp-player ngầm (không cửa sổ).
pub fn spawn_player() -> Result<(), String> {
    let exe = player_exe();
    if !exe.is_file() {
        return Err(trf("Không tìm thấy {0}", &[exe.display().to_string()]));
    }
    std::process::Command::new(&exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| trf("Không chạy được rwp-player: {0}", &[e.to_string()]))
}

/// Đọc chuỗi giá trị của khóa `Run\RustWallpaperPlayer` (None nếu chưa có).
fn read_run_value() -> Option<String> {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return None;
        }
        let mut bytes: u32 = 0;
        let q = RegQueryValueExW(key, RUN_VALUE, None, None, None, Some(&mut bytes));
        if q.is_err() || bytes == 0 {
            let _ = RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; bytes as usize];
        let r = RegQueryValueExW(key, RUN_VALUE, None, None, Some(buf.as_mut_ptr()), Some(&mut bytes));
        let _ = RegCloseKey(key);
        if r.is_err() {
            return None;
        }
        buf.truncate(bytes as usize);
        let units: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }
}

/// Lệnh tự khởi động đúng cho bản đang cài (player nằm cạnh Studio).
fn run_command() -> String {
    format!("\"{}\"", player_exe().display())
}

/// Khóa `Run` có đang bật đúng bản đang cài không. Nếu khóa trỏ đường dẫn cũ
/// (bản cài cũ / file đã bị xóa) hoặc lệch bản mới cài thì tự sửa lại ngay.
pub fn autostart_enabled() -> bool {
    let Some(value) = read_run_value() else {
        return false;
    };
    let want = run_command();
    if value == want {
        return true;
    }
    // Khóa lệch/không còn tồn tại trên đĩa: sửa lại cho đúng bản hiện tại.
    set_autostart(true).is_ok()
}

/// Ghi/xóa `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\RustWallpaperPlayer`.
pub fn set_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key)
            .ok()
            .map_err(|e| trf("Không mở được khóa Run: {0}", &[e.to_string()]))?;
        let result = if enable {
            let cmd: Vec<u16> = std::ffi::OsString::from(run_command())
                .encode_wide()
                .chain(Some(0))
                .collect();
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            RegSetValueExW(key, RUN_VALUE, None, REG_SZ, Some(bytes)).ok()
        } else {
            let r = RegDeleteValueW(key, RUN_VALUE);
            // Không có giá trị sẵn cũng coi như thành công. Không gọi
            // `autostart_enabled()` ở đây: hàm đó có thể ghi lại khóa Run.
            if r == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                r.ok()
            }
        };
        let _ = RegCloseKey(key);
        result.map_err(|e| trf("Không ghi được khóa Run: {0}", &[e.to_string()]))
    }
}

/// Ghi một dòng chẩn đoán vào `studio.log` (cùng thư mục `settings.json`).
pub fn log_studio(msg: &str) -> String {
    let dir = rwp_common::paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("studio.log");
    if std::fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "[{h:02}:{m:02}:{s:02} UTC] rwp-studio {}: {msg}", env!("CARGO_PKG_VERSION"));
    }
    path.display().to_string()
}

/// Hộp thoại lỗi gốc của Windows — dùng khi cửa sổ GUI (OpenGL) không khởi tạo được.
pub fn show_error_box(text: &str) {
    let title = wide(WINDOW_TITLE);
    let body = wide(text);
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

// ------------------------------------------------------------ Ảnh màn hình khóa (CHƯA biên dịch, chưa chạy thử)

/// Đặt một ảnh TĨNH làm hình nền màn hình khóa, bằng API chính thức của Windows
/// (`Windows.System.UserProfile.LockScreen`). Không cần quyền admin.
///
/// ĐÂY KHÔNG PHẢI NỀN ĐỘNG: Windows không cho phát video ở màn hình khóa qua API này,
/// chỉ đặt được một ảnh tĩnh. Dùng để thay cho việc chờ mod Windhawk, trong lúc bước
/// "nền động thật ở màn hình khóa" (xem relaunch_as_admin bên dưới) còn đang xem xét.
///
/// Ghi chú để biên dịch: crate rwp-studio cần bật thêm các feature sau của crate `windows`
/// trong Cargo.toml (cùng chỗ đã bật Win32_UI_WindowsAndMessaging...): "Storage", "Foundation",
/// "System_UserProfile". Nếu lỗi kiểu dữ liệu ở dòng SetImageFileAsync (đòi IStorageFile),
/// đổi `&file` thành `&file.cast::<windows::Storage::IStorageFile>().map_err(|e| e.to_string())?`.
pub fn set_lock_screen_image(image_path: &Path) -> Result<String, String> {
    let path_hstr = HSTRING::from(image_path.to_string_lossy().as_ref());
    let file = StorageFile::GetFileFromPathAsync(&path_hstr)
        .map_err(|e| trf("Không mở được ảnh: {0}", &[e.to_string()]))?
        .join()
        .map_err(|e| trf("Không mở được ảnh: {0}", &[e.to_string()]))?;
    LockScreen::SetImageFileAsync(&file)
        .map_err(|e| trf("Không đặt được ảnh màn hình khóa: {0}", &[e.to_string()]))?
        .join()
        .map_err(|e| trf("Không đặt được ảnh màn hình khóa: {0}", &[e.to_string()]))?;
    Ok(tr("Đã đặt ảnh màn hình khóa."))
}

// ------------------------------------------------------------ Yêu cầu quyền admin (chưa dùng ở đâu)

/// Khởi chạy lại CHÍNH Studio với quyền admin (hộp thoại UAC chuẩn của Windows, verb "runas").
/// Tiến trình hiện tại không tự có quyền admin — cái mới mở ra mới có; `args` là tham số dòng
/// lệnh truyền cho lần chạy đó (ví dụ để Studio biết đang chạy ở "chế độ cài đặt nâng cao" và
/// làm xong thì tự thoát, thay vì mở cả cửa sổ Studio dưới quyền admin).
///
/// Hàm này CHƯA được gắn vào nút nào trong giao diện — xem phần "nền động ở màn hình khóa"
/// trong ghi chú kỹ thuật: việc nó sẽ làm sau khi có quyền admin (nạp mã vào LogonUI.exe) chưa viết,
/// vì cách làm duy nhất hiện biết (AppInit_DLLs hoặc Debugger key trong Image File Execution
/// Options) là đúng kỹ thuật mà phần mềm độc hại hay dùng để bám vào máy, nên dễ bị Windows
/// Defender chặn và nếu làm sai có thể làm hỏng luôn màn hình đăng nhập.
#[allow(dead_code)]
pub fn relaunch_as_admin(args: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Không lấy được đường dẫn Studio: {e}"))?;
    let exe_w = wide(&exe.to_string_lossy());
    let args_w = wide(args);
    unsafe {
        let r = ShellExecuteW(None, w!("runas"), PCWSTR(exe_w.as_ptr()), PCWSTR(args_w.as_ptr()), None, SW_SHOWNORMAL);
        // ShellExecuteW trả về giá trị > 32 nếu thành công; <= 32 là lỗi (kể cả khi người dùng bấm "Không" ở hộp UAC).
        if (r.0 as usize) <= 32 {
            return Err("Không có quyền admin (có thể đã bấm Không ở hộp thoại UAC).".to_string());
        }
    }
    Ok(())
}

/// Mở địa chỉ https bằng trình duyệt mặc định (eframe ở đây không bật tính năng mở link).
pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let url_w = wide(url);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(url_w.as_ptr()), PCWSTR::null(), None, SW_SHOWNORMAL);
    }
}
