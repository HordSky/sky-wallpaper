//! Gắn cửa sổ nền động vào Desktop, phía SAU icon (SHELLDLL_DefView).
//!
//! Hai cấu trúc cây cửa sổ cần hỗ trợ (sau khi gửi thông điệp 0x052C tới Progman):
//!
//! * Windows 11 24H2+ ("mới"): `SHELLDLL_DefView` và `WorkerW` đều là cửa sổ CON của
//!   `Progman`. Ta đặt cửa sổ của mình làm con của `Progman`, ngay dưới `SHELLDLL_DefView`
//!   trong Z-order (nằm trên WorkerW chứa hình nền tĩnh nhưng dưới icon).
//! * Windows 10 / Windows 11 <= 23H2 ("cũ"): `SHELLDLL_DefView` nằm trong một `WorkerW`
//!   top-level; `WorkerW` top-level kế tiếp (phía sau) là nơi đặt hình nền.

use crate::util::log;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, ScreenToClient, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WALLPAPER_CLASS: PCWSTR = w!("RwpWallpaperWindow");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// DefView là con của Progman (Win11 24H2+).
    ProgmanChild,
    /// WorkerW top-level phía sau (Win10 / Win11 <= 23H2).
    LegacyWorkerW,
    /// Không tìm được WorkerW: dùng Progman làm cha.
    ProgmanFallback,
}

#[derive(Clone, Copy)]
pub struct Target {
    pub parent: HWND,
    /// Cửa sổ icon; cửa sổ nền động sẽ được xếp ngay dưới nó (nếu cùng cha).
    pub defview: Option<HWND>,
    pub layout: Layout,
}

pub fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

/// Hình chữ nhật (tọa độ màn hình, pixel vật lý) của màn hình chính.
pub fn primary_rect() -> RECT {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(primary_monitor(), &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
        }
    }
}

/// Thông tin một màn hình đang kết nối.
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub rect: RECT,
    pub is_primary: bool,
}

unsafe extern "system" fn enum_monitors_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<Monitor>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        out.push(Monitor {
            rect: mi.rcMonitor,
            is_primary: (mi.dwFlags & MONITORINFOF_PRIMARY) != 0,
        });
    }
    BOOL(1)
}

/// Liệt kê tất cả màn hình đang kết nối (màn hình chính đứng đầu).
pub fn all_monitors() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitors_cb),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list.sort_by_key(|m| (!m.is_primary, m.rect.left, m.rect.top));
    if list.is_empty() {
        list.push(Monitor {
            rect: primary_rect(),
            is_primary: true,
        });
    }
    list
}

/// Tần số quét hiện tại của màn hình chính (Hz), 0 nếu không đọc được.
pub fn display_hz() -> u32 {
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    unsafe {
        let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        if EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            dm.dmDisplayFrequency
        } else {
            0
        }
    }
}

struct EnumState {
    holder: Option<HWND>,
}

unsafe extern "system" fn enum_find_defview_holder(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let st = &mut *(lparam.0 as *mut EnumState);
    if FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None).is_ok() {
        st.holder = Some(hwnd);
        return BOOL(0); // dừng
    }
    BOOL(1)
}

pub fn find_target() -> Result<Target, String> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).map_err(|_| "Không tìm thấy cửa sổ Progman (Explorer chưa chạy?)".to_string())?;

        // Yêu cầu Explorer tạo WorkerW (hai biến thể tham số để tương thích nhiều bản Windows).
        let mut result = 0usize;
        for lp in [0isize, 1] {
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0xD),
                LPARAM(lp),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
        }

        // Kiểu mới: DefView là con của Progman.
        if let Ok(dv) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
            let workerw_child = FindWindowExW(Some(progman), None, w!("WorkerW"), None).ok();
            log(&format!(
                "Desktop: kiểu Progman-con. Progman={:?} DefView={:?} WorkerW(con)={:?}",
                progman.0, dv.0, workerw_child.map(|h| h.0)
            ));
            return Ok(Target { parent: progman, defview: Some(dv), layout: Layout::ProgmanChild });
        }

        // Kiểu cũ: tìm WorkerW top-level chứa DefView, rồi lấy WorkerW kế tiếp phía sau.
        let mut st = EnumState { holder: None };
        let _ = EnumWindows(Some(enum_find_defview_holder), LPARAM(&mut st as *mut _ as isize));
        if let Some(holder) = st.holder {
            if let Ok(target) = FindWindowExW(None, Some(holder), w!("WorkerW"), None) {
                log(&format!(
                    "Desktop: kiểu WorkerW cũ. Progman={:?} WorkerW(chứa DefView)={:?} WorkerW(đích)={:?}",
                    progman.0, holder.0, target.0
                ));
                return Ok(Target { parent: target, defview: None, layout: Layout::LegacyWorkerW });
            }
        }
        log(&format!(
            "Desktop: không thấy WorkerW, dùng Progman làm cha (Progman={:?})",
            progman.0
        ));
        Ok(Target { parent: progman, defview: None, layout: Layout::ProgmanFallback })
    }
}

unsafe extern "system" fn wallpaper_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT: chuột xuyên qua, không chặn icon desktop
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn register_class() {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wallpaper_proc),
            hInstance: hinst.into(),
            lpszClassName: WALLPAPER_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

pub fn create_window(width: i32, height: i32) -> Result<HWND, String> {
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOINHERITLAYOUT,
            WALLPAPER_CLASS,
            w!("Rust Wallpaper"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))
    }
}

/// Tính tọa độ client cho cửa sổ con phủ kín `rect` (tọa độ màn hình)
/// bên trong cửa sổ cha có cờ `WS_EX_LAYOUTRTL` (trục X tính từ mép phải).
fn client_pos_rtl(rect: RECT, parent_rect: RECT) -> POINT {
    POINT {
        x: parent_rect.right - rect.right,
        y: rect.top - parent_rect.top,
    }
}

/// Đặt `hwnd` làm con của `target.parent`, phủ kín `rect` (tọa độ màn hình).
pub fn attach(hwnd: HWND, target: &Target, rect: RECT) -> Result<(), String> {
    unsafe {
        SetParent(hwnd, Some(target.parent)).map_err(|e| format!("SetParent: {e}"))?;
        let style = (WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN).0 as isize;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);

        // Ngăn cửa sổ con kế thừa RTL (WS_EX_LAYOUTRTL) trên Windows tiếng Ả Rập / Do Thái.
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        ex |= WS_EX_NOINHERITLAYOUT.0;
        ex &= !WS_EX_LAYOUTRTL.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);

        let parent_ex = GetWindowLongPtrW(target.parent, GWL_EXSTYLE) as u32;
        let parent_rtl = (parent_ex & WS_EX_LAYOUTRTL.0) != 0;
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let mut pt = POINT { x: rect.left, y: rect.top };
        if parent_rtl {
            let mut pr = RECT::default();
            GetWindowRect(target.parent, &mut pr)
                .map_err(|e| format!("GetWindowRect(parent RTL): {e}"))?;
            pt = client_pos_rtl(rect, pr);
        } else {
            let _ = ScreenToClient(target.parent, &mut pt);
        }

        // Ngay dưới SHELLDLL_DefView (nếu cùng cha) để icon luôn nằm trên nền động.
        let after = match target.defview {
            Some(dv) => Some(dv),
            None => Some(HWND_TOP),
        };
        SetWindowPos(hwnd, after, pt.x, pt.y, w, h, SWP_NOACTIVATE | SWP_FRAMECHANGED)
            .map_err(|e| format!("SetWindowPos: {e}"))?;
        log(&format!(
            "Desktop attach: rect=({},{},{},{}) parent_rtl={} -> client=({},{}) {}x{}",
            rect.left, rect.top, rect.right, rect.bottom, parent_rtl, pt.x, pt.y, w, h
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtl_single_monitor() {
        let screen = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let pt = client_pos_rtl(screen, screen);
        assert_eq!((pt.x, pt.y), (0, 0));
    }

    #[test]
    fn rtl_dual_monitor_left_secondary() {
        let parent = RECT { left: -1920, top: 0, right: 1920, bottom: 1080 };
        let primary = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let left_mon = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        let p_pt = client_pos_rtl(primary, parent);
        let l_pt = client_pos_rtl(left_mon, parent);
        assert_eq!((p_pt.x, p_pt.y), (0, 0));
        assert_eq!((l_pt.x, l_pt.y), (1920, 0));
    }

    #[test]
    fn rtl_dual_monitor_right_secondary_and_vertical_offset() {
        let parent = RECT { left: 0, top: -200, right: 3840, bottom: 1080 };
        let primary = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let right_mon = RECT { left: 1920, top: -200, right: 3840, bottom: 880 };
        let p_pt = client_pos_rtl(primary, parent);
        let r_pt = client_pos_rtl(right_mon, parent);
        assert_eq!((p_pt.x, p_pt.y), (1920, 200));
        assert_eq!((r_pt.x, r_pt.y), (0, 0));
    }
}
