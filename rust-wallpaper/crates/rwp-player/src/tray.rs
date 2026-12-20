//! Icon System Tray + menu chuột phải. Icon được vẽ bằng code (không cần file .ico/.rc).

use crate::util::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ID_OPEN: usize = 1001;
pub const ID_PAUSE: usize = 1002;
pub const ID_EXIT: usize = 1003;
pub const TRAY_UID: u32 = 1;

/// Vẽ icon 32x32: hình vuông bo góc chuyển màu xanh→tím có nút "play" trắng.
pub fn create_icon() -> HICON {
    const N: usize = 32;
    let mut px = vec![0u8; N * N * 4];
    let inside_round = |x: f32, y: f32| -> bool {
        let r = 7.0f32;
        let (cx, cy) = (x.clamp(r, N as f32 - r), y.clamp(r, N as f32 - r));
        ((x - cx).powi(2) + (y - cy).powi(2)) <= r * r
    };
    let in_tri = |x: f32, y: f32| -> bool {
        // tam giác (12,9) (12,23) (24,16)
        let (ax, ay, bx, by, cx, cy) = (12.0, 9.0, 12.0, 23.0, 24.0, 16.0);
        let d = |px: f32, py: f32, qx: f32, qy: f32, rx: f32, ry: f32| (px - rx) * (qy - ry) - (qx - rx) * (py - ry);
        let (d1, d2, d3) = (d(x, y, ax, ay, bx, by), d(x, y, bx, by, cx, cy), d(x, y, cx, cy, ax, ay));
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    };
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let o = (y * N + x) * 4;
            if !inside_round(fx, fy) {
                continue;
            }
            let t = y as f32 / N as f32;
            let (r, g, b) = if in_tri(fx, fy) {
                (255u8, 255u8, 255u8)
            } else {
                ((45.0 + 95.0 * t) as u8, (107.0 - 45.0 * t) as u8, (255.0 - 3.0 * t) as u8)
            };
            px[o] = b;
            px[o + 1] = g;
            px[o + 2] = r;
            px[o + 3] = 255;
        }
    }
    let mask = vec![0u8; N * 4]; // 1bpp, mỗi hàng 4 byte
    unsafe {
        let color = CreateBitmap(N as i32, N as i32, 1, 32, Some(px.as_ptr() as *const _));
        let mask_bmp = CreateBitmap(N as i32, N as i32, 1, 1, Some(mask.as_ptr() as *const _));
        let ii = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask_bmp, hbmColor: color };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask_bmp.into());
        icon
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
