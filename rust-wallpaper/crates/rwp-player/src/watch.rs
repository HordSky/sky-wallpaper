//! Phát hiện khi nào nên Hard Pause: app fullscreen / cửa sổ phóng to / dùng pin.

use rwp_common::{AppSettings, PauseReason};
use std::ffi::c_void;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::WindowsAndMessaging::*;

const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "SHELLDLL_DefView",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "RwpWallpaperWindow",
];

struct Ctx<'a> {
    settings: &'a AppSettings,
    own_pid: u32,
    primary: HMONITOR,
    found: Option<PauseReason>,
}

fn is_shell_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 96];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    let slice = &buf[..n];
    SHELL_CLASSES.iter().any(|cls| cls.len() == slice.len() && cls.encode_utf16().eq(slice.iter().copied()))
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut v: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4).is_ok() && v != 0
    }
}

fn covers(r: &RECT, m: &RECT) -> bool {
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

/// Cửa sổ `hwnd` có đang che màn hình chính theo cách mà cài đặt yêu cầu dừng không?
fn classify(hwnd: HWND, c: &Ctx) -> Option<PauseReason> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        if is_cloaked(hwnd) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == c.own_pid {
            return None;
        }
        // Lớp phủ trong suốt/không kích hoạt (vd. overlay của card đồ họa) không tính.
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 {
            return None;
        }
        if is_shell_class(hwnd) {
            return None;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon != c.primary {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return None;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        if c.settings.pause_on_fullscreen && covers(&r, &mi.rcMonitor) {
            return Some(PauseReason::Fullscreen);
        }
        if c.settings.pause_on_maximized && IsZoomed(hwnd).as_bool() {
            return Some(PauseReason::Maximized);
        }
        None
    }
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let c = &mut *(lparam.0 as *mut Ctx);
    if let Some(r) = classify(hwnd, c) {
        // Ưu tiên Fullscreen hơn Maximized.
        if c.found != Some(PauseReason::Fullscreen) {
            c.found = Some(r);
        }
        if r == PauseReason::Fullscreen {
            return BOOL(0);
        }
    }
    BOOL(1)
}

pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 0 }
}

/// Quyết định có nên Hard Pause hay không (None = tiếp tục phát).
///
/// Kiểm tra cửa sổ foreground trước (rẻ nhất); nếu foreground không chặn (vd. đang
/// bấm vào taskbar/desktop) thì duyệt các cửa sổ top-level để thấy cửa sổ phóng to
/// còn nằm phía sau — nhờ đó Win+D (thu nhỏ hết) sẽ tự tiếp tục phát.
pub fn decide(settings: &AppSettings, own_pid: u32, primary: HMONITOR) -> Option<PauseReason> {
    if settings.pause_on_battery && on_battery() {
        return Some(PauseReason::Battery);
    }
    if !settings.pause_on_fullscreen && !settings.pause_on_maximized {
        return None;
    }
    let mut ctx = Ctx { settings, own_pid, primary, found: None };
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_invalid() {
            if let Some(r) = classify(fg, &ctx) {
                return Some(r);
            }
        }
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}
