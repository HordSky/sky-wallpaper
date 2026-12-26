//! Phím tắt toàn cục: chuyển chuỗi như `Ctrl+Alt+Right` thành (modifiers, mã phím ảo Win32).
//! Thuần tính toán, không phụ thuộc Windows nên có thể test ở mọi nền tảng.

/// Giá trị giống hệt `MOD_*` của Win32 `RegisterHotKey`.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
/// Không gửi lại khi giữ phím, để không đổi hình nền liên tục.
pub const MOD_NOREPEAT: u32 = 0x4000;

/// Tên phím trong chuỗi phím tắt → mã phím ảo Win32.
pub fn key_code(name: &str) -> Option<u32> {
    let vk = match name {
        "Left" | "ArrowLeft" => 0x25,
        "Up" | "ArrowUp" => 0x26,
        "Right" | "ArrowRight" => 0x27,
        "Down" | "ArrowDown" => 0x28,
        "Space" => 0x20,
        "Enter" => 0x0D,
        "Tab" => 0x09,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        _ => {
            let b = name.as_bytes();
            if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) {
                // Mã phím ảo của A–Z và 0–9 trùng với mã ASCII.
                return Some(b[0] as u32);
            }
            let n: u32 = name.strip_prefix('F')?.parse().ok()?;
            if !(1..=12).contains(&n) {
                return None;
            }
            0x70 + n - 1
        }
    };
    Some(vk)
}

/// Phím chức năng F1–F12 được phép đứng một mình; các phím khác phải kèm ít nhất một modifier.
fn is_function_key(vk: u32) -> bool {
    (0x70..=0x7B).contains(&vk)
}

/// Phân tích chuỗi phím tắt. Trả về `None` nếu sai cú pháp hoặc không có modifier (trừ phím F).
pub fn parse(s: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let (key, mods) = parts.split_last()?;
    let mut m = 0;
    for p in mods {
        m |= match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" => MOD_WIN,
            _ => return None,
        };
    }
    let vk = key_code(key)?;
    if m == 0 && !is_function_key(vk) {
        return None;
    }
    Some((m, vk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phim_tat_co_ban() {
        assert_eq!(parse("Ctrl+Alt+Right"), Some((MOD_CONTROL | MOD_ALT, 0x27)));
        assert_eq!(parse("Ctrl+Alt+Left"), Some((MOD_CONTROL | MOD_ALT, 0x25)));
        assert_eq!(parse("Shift+F5"), Some((MOD_SHIFT, 0x74)));
        assert_eq!(parse("Ctrl+K"), Some((MOD_CONTROL, b'K' as u32)));
        assert_eq!(parse("ctrl+alt+9"), Some((MOD_CONTROL | MOD_ALT, b'9' as u32)));
    }

    #[test]
    fn tu_choi_phim_khong_hop_le() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("Right"), None, "phím đơn không modifier sẽ chiếm phím toàn hệ thống");
        assert_eq!(parse("Ctrl+Foo"), None);
        assert_eq!(parse("Hyper+K"), None);
        assert_eq!(parse("F13"), None);
        assert_eq!(parse("Ctrl+"), None);
    }
}
