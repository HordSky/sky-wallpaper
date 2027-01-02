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

/// Tính `(source_rect, dest_rect)` theo chế độ `fit` (`"fill"` / `"fit"` / `"stretch"`)
/// và `orientation` (`"auto"` / `"landscape"` / `"rot90"` / `"rot180"` / `"rot270"`).
/// Tọa độ nguồn luôn làm chẵn để tương thích NV12 4:2:0.
pub fn video_rects(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    fit: &str,
    orientation: &str,
) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    let full_src = (0, 0, src_w as i32, src_h as i32);
    let full_dst = (0, 0, dst_w as i32, dst_h as i32);
    if dst_w == 0 || dst_h == 0 || src_w == 0 || src_h == 0 {
        return (full_src, full_dst);
    }
    let swap = matches!(orientation, "rot90" | "rot270");
    let (eff_sw, eff_sh) = if swap { (src_h, src_w) } else { (src_w, src_h) };
    match fit {
        "stretch" => (full_src, full_dst),
        "fit" => {
            let (sw, sh, dw, dh) = (u64::from(eff_sw), u64::from(eff_sh), u64::from(dst_w), u64::from(dst_h));
            if dw * sh > sw * dh {
                let w = ((dh * sw / sh) & !1).clamp(2, dw);
                let left = (((dw - w) / 2) & !1) as i32;
                (full_src, (left, 0, left + w as i32, dst_h as i32))
            } else {
                let h = ((dw * sh / sw) & !1).clamp(2, dh);
                let top = (((dh - h) / 2) & !1) as i32;
                (full_src, (0, top, dst_w as i32, top + h as i32))
            }
        }
        _ => {
            if swap {
                let (l, t, r, b) = cover_source_rect(eff_sw, eff_sh, dst_w, dst_h);
                // Map cropped aspect back to pre-rotation source dimensions
                let _ = (l, t, r, b);
                let (sw, sh, dw, dh) = (u64::from(eff_sw), u64::from(eff_sh), u64::from(dst_w), u64::from(dst_h));
                if dw * sh > sw * dh {
                    // crop effective height => crop source width
                    let cw = ((u64::from(src_h) * dh / dw) & !1).clamp(2, u64::from(src_w));
                    let left = (((u64::from(src_w) - cw) / 2) & !1) as i32;
                    ((left, 0, left + cw as i32, src_h as i32), full_dst)
                } else {
                    // crop effective width => crop source height
                    let ch = ((u64::from(src_w) * dw / dh) & !1).clamp(2, u64::from(src_h));
                    let top = (((u64::from(src_h) - ch) / 2) & !1) as i32;
                    ((0, top, src_w as i32, top + ch as i32), full_dst)
                }
            } else {
                (cover_source_rect(src_w, src_h, dst_w, dst_h), full_dst)
            }
        }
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
