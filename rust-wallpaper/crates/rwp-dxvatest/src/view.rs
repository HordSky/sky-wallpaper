//! Cắt kiểu "cover" (giống rwp-nv12test, đã chạy đúng trên máy người dùng).

/// Hình chữ nhật nguồn (left, top, right, bottom) để phủ kín cửa sổ `dst` kiểu "cover":
/// giữ tỷ lệ, cắt phần thừa ở giữa. Cạnh được làm chẵn vì NV12 là 4:2:0.
pub fn cover_source_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (i32, i32, i32, i32) {
    let full = (0, 0, src_w as i32, src_h as i32);
    if dst_w == 0 || dst_h == 0 || src_w == 0 || src_h == 0 {
        return full;
    }
    let (sw, sh, dw, dh) = (u64::from(src_w), u64::from(src_h), u64::from(dst_w), u64::from(dst_h));
    if dw * sh > sw * dh {
        let h = ((sw * dh / dw) & !1).clamp(2, sh);
        let top = (((sh - h) / 2) & !1) as i32;
        (0, top, src_w as i32, top + h as i32)
    } else {
        let w = ((sh * dw / dh) & !1).clamp(2, sw);
        let left = (((sw - w) / 2) & !1) as i32;
        (left, 0, left + w as i32, src_h as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cung_ty_le_khong_cat() {
        assert_eq!(cover_source_rect(1920, 1080, 2560, 1440), (0, 0, 1920, 1080));
        assert_eq!(cover_source_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
    }

    #[test]
    fn man_hinh_sieu_rong_va_man_hinh_doc() {
        // 21:9 -> cắt chiều cao, giữ giữa
        let (l, t, r, b) = cover_source_rect(1920, 1080, 3440, 1440);
        assert_eq!((l, r), (0, 1920));
        assert!(t > 0 && b < 1080 && t % 2 == 0 && (b - t) % 2 == 0 && (t - (1080 - b)).abs() <= 2);
        // 16:10 -> cắt chiều rộng
        let (l, t, r, b) = cover_source_rect(1920, 1080, 1920, 1200);
        assert_eq!((t, b), (0, 1080));
        assert!(l > 0 && l % 2 == 0 && (r - l) % 2 == 0);
    }
}
