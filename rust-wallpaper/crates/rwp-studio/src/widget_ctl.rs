//! Điều khiển rwp-widget từ Studio: bật/tắt tiến trình, tự chạy cùng Windows, đọc/ghi
//! `widgets.json`, liệt kê skin. Chỉ đụng tiến trình rwp-widget và tệp cấu hình của nó,
//! không đụng rwp-player.

use rwp_common::paths;
use serde::{Deserialize, Serialize};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};

pub const MAX_WIDGETS: usize = 10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("RustWallpaperWidget");
const WIDGET_CLASS: PCWSTR = w!("RwpWidgetWindow");

/// Mã vị trí (khớp `anchor_pos` trong rwp-widget) và nhãn tiếng Việt.
pub const ANCHORS: [(&str, &str); 9] = [
    ("tl", "Trên trái"),
    ("tc", "Trên giữa"),
    ("tr", "Trên phải"),
    ("cl", "Giữa trái"),
    ("c", "Chính giữa"),
    ("cr", "Giữa phải"),
    ("bl", "Dưới trái"),
    ("bc", "Dưới giữa"),
    ("br", "Dưới phải"),
];

fn d_anchor() -> String {
    "tc".to_string()
}
fn d_scale() -> f32 {
    1.0
}

/// Một dòng trong `widgets.json` (cùng định dạng với rwp-widget đọc).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub skin: String,
    #[serde(default = "d_anchor")]
    pub anchor: String,
    #[serde(default)]
    pub dx: i32,
    #[serde(default)]
    pub dy: i32,
    #[serde(default = "d_scale")]
    pub scale: f32,
}

impl Item {
    pub fn new(skin: &str, index: usize) -> Item {
        Item { skin: skin.to_string(), anchor: d_anchor(), dx: 0, dy: 28 + 12 * index as i32, scale: 1.0 }
    }
}

#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Cfg {
    #[serde(default)]
    pub widgets: Vec<Item>,
}

pub fn dir() -> PathBuf {
    paths::data_dir().join("widgets")
}

pub fn exe() -> PathBuf {
    std::env::current_exe()
        .map(|p| p.with_file_name("rwp-widget.exe"))
        .unwrap_or_else(|_| PathBuf::from("rwp-widget.exe"))
}

pub fn is_running() -> bool {
    unsafe { FindWindowW(WIDGET_CLASS, PCWSTR::null()).is_ok() }
}

pub fn spawn() -> Result<(), String> {
    let exe = exe();
    if !exe.is_file() {
        return Err(format!("Không tìm thấy {}", exe.display()));
    }
    std::process::Command::new(&exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Không chạy được rwp-widget: {e}"))
}

/// Đóng widget nhẹ nhàng (gửi WM_CLOSE tới cửa sổ của nó); tiến trình tự thoát. Đợi tối đa ~1,5 giây.
pub fn stop() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(WIDGET_CLASS, PCWSTR::null()) {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    let t0 = Instant::now();
    while is_running() && t0.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn restart() -> Result<(), String> {
    stop();
    spawn()
}

/// Nhờ rwp-widget tạo thư mục, skin mẫu và widgets.json nếu chưa có (chạy rồi thoát ngay).
pub fn init_files() {
    let exe = exe();
    if exe.is_file() {
        let _ = std::process::Command::new(&exe).arg("--init").creation_flags(CREATE_NO_WINDOW).status();
    }
}

pub fn load_cfg() -> Cfg {
    std::fs::read_to_string(dir().join("widgets.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Cfg>(&s).ok())
        .unwrap_or_default()
}

pub fn save_cfg(cfg: &Cfg) -> Result<(), String> {
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| format!("Không tạo được {}: {e}", d.display()))?;
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(d.join("widgets.json"), text).map_err(|e| format!("Không ghi được widgets.json: {e}"))
}

/// Danh sách skin: (tên tệp không đuôi, tên hiển thị lấy từ trường `name` nếu có).
pub fn list_skins() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir().join("skins")) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("json")) != Some(true) {
                continue;
            }
            let Some(id) = p.file_stem().and_then(|x| x.to_str()).map(|x| x.to_string()) else { continue };
            // rwp-widget chỉ nhận tên skin gồm chữ, số, '-' và '_'.
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                continue;
            }
            let name = std::fs::read_to_string(&p)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|j| j.get("name").and_then(|n| n.as_str()).map(|n| n.to_string()))
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            v.push((id, name));
        }
    }
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    v
}

pub fn open_folder() {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::process::Command::new("explorer.exe").arg(&d).spawn();
}

// ------------------------------------------------------------ Tự chạy cùng Windows

pub fn autostart_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return false;
        }
        let r = RegQueryValueExW(key, RUN_VALUE, None, None, None, None);
        let _ = RegCloseKey(key);
        r.is_ok()
    }
}

/// Ghi/xóa `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\RustWallpaperWidget`.
pub fn set_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key)
            .ok()
            .map_err(|e| format!("Không mở được khóa Run: {e}"))?;
        let result = if enable {
            let cmd: Vec<u16> = std::ffi::OsString::from(format!("\"{}\"", exe().display()))
                .encode_wide()
                .chain(Some(0))
                .collect();
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            RegSetValueExW(key, RUN_VALUE, None, REG_SZ, Some(bytes)).ok()
        } else {
            let r = RegDeleteValueW(key, RUN_VALUE);
            // Không có giá trị sẵn cũng coi như thành công.
            if r.is_err() && !autostart_enabled() {
                Ok(())
            } else {
                r.ok()
            }
        };
        let _ = RegCloseKey(key);
        result.map_err(|e| format!("Không ghi được khóa Run: {e}"))
    }
}
