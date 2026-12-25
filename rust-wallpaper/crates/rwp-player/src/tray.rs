//! Icon System Tray + menu chuột phải. Icon dùng chung `sky.ico` với exe.

use crate::util::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ID_OPEN: usize = 1001;
pub const ID_PAUSE: usize = 1002;
pub const ID_EXIT: usize = 1003;
pub const TRAY_UID: u32 = 1;

/// Icon khay lấy từ `sky.ico` đã nhúng trong exe (tài nguyên số 1), đúng cỡ của khay.
pub fn create_icon() -> HICON {
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(
            Some(module.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    }
}

fn nid(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: crate::app::WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let tip = wide("Sky Wallpaper");
    let n = tip.len().min(d.szTip.len() - 1);
    d.szTip[..n].copy_from_slice(&tip[..n]);
    d
}

pub fn add(hwnd: HWND, icon: HICON) {
    unsafe {
        let d = nid(hwnd, icon);
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

pub fn remove(hwnd: HWND, icon: HICON) {
    unsafe {
        let d = nid(hwnd, icon);
        let _ = Shell_NotifyIconW(NIM_DELETE, &d);
    }
}

/// Hiện menu chuột phải; trả về ID lệnh được chọn (0 nếu hủy).
pub fn show_menu(hwnd: HWND, at: POINT, paused: bool) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        // Đọc lại ngôn ngữ từ settings.json mỗi lần mở menu: đổi ngôn ngữ trong Studio có hiệu lực ngay.
        rwp_common::i18n::set(rwp_common::i18n::resolve(&rwp_common::AppSettings::load().language));
        let open = wide(&rwp_common::i18n::tr("Mở giao diện (Studio)"));
        let pause = wide(&rwp_common::i18n::tr(if paused { "Tiếp tục" } else { "Tạm dừng" }));
        let exit = wide(&rwp_common::i18n::tr("Thoát hoàn toàn"));
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_PAUSE, PCWSTR(pause.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, PCWSTR(exit.as_ptr()));
        // Bắt buộc để menu tự đóng khi bấm ra ngoài.
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, Some(0), hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        cmd.0 as usize
    }
}
