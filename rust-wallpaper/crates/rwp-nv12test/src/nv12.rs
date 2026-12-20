//! Phần thuần tính toán của bản thử NV12 (không phụ thuộc Windows, có unit test).
//!
//! Mặt NV12 dùng kích thước mã hóa 1920x1088 (như H.264 1080p thật), chỉ 1920x1080 phía trên
//! là hình hiển thị. 8 dòng đệm phía dưới được tô đỏ tươi: nếu thấy vạch đỏ ở mép dưới màn hình
//! nghĩa là hình chữ nhật nguồn (source rect) KHÔNG được áp dụng.

pub const CODED_W: usize = 1920;
pub const CODED_H: usize = 1088;
pub const VIEW_W: usize = 1920;
pub const VIEW_H: usize = 1080;
/// Số dòng ở đầu hình dành cho dải xám chuyển dần (kiểm tra mặt Y đọc đúng pitch).
pub const RAMP_H: usize = 96;
/// Số vạch màu ở phần thân hình.
pub const BARS: usize = 8;

/// RGB 8-bit -> (Y, Cb, Cr) theo BT.709, dải giới hạn 16..235 (Y) và 16..240 (Cb, Cr).
pub fn ycbcr709(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = (b - y) / 1.8556;
    let cr = (r - y) / 1.5748;
    let q = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    (q(16.0 + 219.0 * y), q(128.0 + 224.0 * cb), q(128.0 + 224.0 * cr))
}

/// 8 vạch màu chuẩn: trắng, vàng, lục lam, xanh lá, tím, đỏ, xanh dương, đen.
fn bar_colors() -> [(u8, u8, u8); BARS] {
    [
        ycbcr709(255, 255, 255),
        ycbcr709(255, 255, 0),
        ycbcr709(0, 255, 255),
        ycbcr709(0, 255, 0),
        ycbcr709(255, 0, 255),
        ycbcr709(255, 0, 0),
        ycbcr709(0, 0, 255),
        ycbcr709(0, 0, 0),
    ]
}

/// Màu của vùng đệm (dòng 1080..1088): đỏ tươi.
pub fn padding_color() -> (u8, u8, u8) {
    ycbcr709(255, 0, 0)
}

/// Chỉ số vạch màu tại cột `x` cho biến thể `variant` (biến thể 1 dịch 3 vạch so với biến thể 0).
fn bar_index(x: usize, variant: usize) -> usize {
    (x / (VIEW_W / BARS) + variant * 3) % BARS
}

/// Tô một mặt NV12 vào hai mảng: `y` (pitch `y_pitch`, đủ CODED_H dòng) và `uv`
/// (pitch `uv_pitch`, đủ CODED_H/2 dòng, mỗi dòng CODED_W byte dạng CbCr xen kẽ).
/// Trả về Err nếu mảng quá nhỏ hoặc pitch nhỏ hơn bề rộng.
pub fn fill(y: &mut [u8], y_pitch: usize, uv: &mut [u8], uv_pitch: usize, variant: usize) -> Result<(), String> {
    if y_pitch < CODED_W || uv_pitch < CODED_W {
        return Err(format!("pitch quá nhỏ (Y {y_pitch}, UV {uv_pitch}, cần ít nhất {CODED_W})"));
    }
    if y.len() < y_pitch * CODED_H || uv.len() < uv_pitch * (CODED_H / 2) {
        return Err("vùng nhớ NV12 quá nhỏ".into());
    }
    let bars = bar_colors();
    let pad = padding_color();

    for row in 0..CODED_H {
        let line = &mut y[row * y_pitch..row * y_pitch + CODED_W];
        if row >= VIEW_H {
            line.fill(pad.0);
        } else if row < RAMP_H {
            for (x, v) in line.iter_mut().enumerate() {
                *v = 16 + (219 * x / (CODED_W - 1)) as u8;
            }
        } else {
            for (x, v) in line.iter_mut().enumerate() {
                *v = bars[bar_index(x, variant)].0;
            }
        }
    }
    for row in 0..CODED_H / 2 {
        let line = &mut uv[row * uv_pitch..row * uv_pitch + CODED_W];
        let luma_row = row * 2;
        for pair in 0..CODED_W / 2 {
            let (cb, cr) = if luma_row >= VIEW_H {
                (pad.1, pad.2)
            } else if luma_row < RAMP_H {
                (128, 128)
            } else {
                let c = bars[bar_index(pair * 2, variant)];
                (c.1, c.2)
            };
            line[2 * pair] = cb;
            line[2 * pair + 1] = cr;
        }
    }
    Ok(())
}

/// Hình chữ nhật nguồn (left, top, right, bottom) để phủ kín cửa sổ `dst` kiểu "cover":
/// giữ tỷ lệ, cắt phần thừa ở giữa. Cạnh được làm chẵn vì NV12 là 4:2:0.
pub fn cover_source_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (i32, i32, i32, i32) {
    let full = (0, 0, src_w as i32, src_h as i32);
    if dst_w == 0 || dst_h == 0 || src_w == 0 || src_h == 0 {
        return full;
    }
    let (sw, sh, dw, dh) = (src_w as u64, src_h as u64, dst_w as u64, dst_h as u64);
    if dw * sh > sw * dh {
        // Cửa sổ rộng hơn video: cắt bớt chiều cao.
        let h = ((sw * dh / dw) & !1).clamp(2, sh);
        let top = (((sh - h) / 2) & !1) as i32;
        (0, top, src_w as i32, top + h as i32)
    } else {
        // Cửa sổ cao hơn hoặc bằng tỷ lệ video: cắt bớt chiều rộng.
        let w = ((sh * dw / dh) & !1).clamp(2, sw);
        let left = (((sw - w) / 2) & !1) as i32;
        (left, 0, left + w as i32, src_h as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mau_bt709_gioi_han() {
        assert_eq!(ycbcr709(255, 255, 255), (235, 128, 128));
        assert_eq!(ycbcr709(0, 0, 0), (16, 128, 128));
        assert_eq!(ycbcr709(255, 0, 0), (63, 102, 240));
        assert_eq!(ycbcr709(0, 255, 0), (173, 42, 26));
        assert_eq!(ycbcr709(0, 0, 255), (32, 240, 118));
    }

    #[test]
    fn to_mau_dung_vi_tri_va_do_dai() {
        let (yp, uvp) = (CODED_W + 64, CODED_W + 32); // pitch lớn hơn bề rộng, như driver thật
        let mut y = vec![0xEEu8; yp * CODED_H];
        let mut uv = vec![0xEEu8; uvp * (CODED_H / 2)];
        fill(&mut y, yp, &mut uv, uvp, 0).unwrap();
        let bars = bar_colors();
        // Giữa vạch đầu tiên (trắng) và vạch thứ tư (xanh lá), ở dòng 500.
        assert_eq!(y[500 * yp + 100], bars[0].0);
        assert_eq!(y[500 * yp + 3 * 240 + 100], bars[3].0);
        assert_eq!(uv[250 * uvp + 2 * 50], bars[0].1);
        assert_eq!(uv[250 * uvp + 2 * 50 + 1], bars[0].2);
        // Dải xám trên cùng: tăng dần từ 16 đến 235, chroma trung tính.
        assert_eq!(y[0], 16);
        assert_eq!(y[CODED_W - 1], 235);
        assert_eq!(uv[10 * uvp], 128);
        // Dòng đệm 1080..1088 là đỏ.
        let pad = padding_color();
        assert_eq!(y[1085 * yp + 7], pad.0);
        assert_eq!(uv[541 * uvp], pad.1);
        assert_eq!(uv[541 * uvp + 1], pad.2);
        // Phần đệm của pitch (ngoài bề rộng) không bị ghi.
        assert_eq!(y[500 * yp + CODED_W], 0xEE);
        assert_eq!(uv[250 * uvp + CODED_W], 0xEE);
    }

    #[test]
    fn bien_the_khac_nhau() {
        let mut y0 = vec![0u8; CODED_W * CODED_H];
        let mut uv0 = vec![0u8; CODED_W * CODED_H / 2];
        let mut y1 = y0.clone();
        let mut uv1 = uv0.clone();
        fill(&mut y0, CODED_W, &mut uv0, CODED_W, 0).unwrap();
        fill(&mut y1, CODED_W, &mut uv1, CODED_W, 1).unwrap();
        assert_ne!(y0[500 * CODED_W + 100], y1[500 * CODED_W + 100]);
        assert_eq!(y0[10 * CODED_W + 100], y1[10 * CODED_W + 100]); // dải xám giống nhau
    }

    #[test]
    fn tu_choi_vung_nho_sai() {
        let mut y = vec![0u8; 100];
        let mut uv = vec![0u8; 100];
        assert!(fill(&mut y, CODED_W, &mut uv, CODED_W, 0).is_err());
        let mut y = vec![0u8; CODED_W * CODED_H];
        let mut uv = vec![0u8; CODED_W * CODED_H / 2];
        assert!(fill(&mut y, CODED_W - 2, &mut uv, CODED_W, 0).is_err());
    }

    #[test]
    fn cat_cover() {
        assert_eq!(cover_source_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(cover_source_rect(1920, 1080, 3840, 2160), (0, 0, 1920, 1080));
        assert_eq!(cover_source_rect(1920, 1080, 2560, 1600), (96, 0, 1824, 1080));
        assert_eq!(cover_source_rect(1920, 1080, 3440, 1440), (0, 138, 1920, 940));
        assert_eq!(cover_source_rect(1920, 1080, 1280, 1024), (284, 0, 1634, 1080));
        assert_eq!(cover_source_rect(1920, 1080, 0, 0), (0, 0, 1920, 1080));
    }

    #[test]
    fn cat_cover_luon_chan_va_nam_trong_hinh() {
        for (dw, dh) in [(1366, 768), (1600, 900), (2560, 1080), (1080, 1920), (1000, 1000), (3840, 1100)] {
            let (l, t, r, b) = cover_source_rect(1920, 1080, dw, dh);
            assert!(l >= 0 && t >= 0 && r <= 1920 && b <= 1080, "{dw}x{dh}");
            assert!(l % 2 == 0 && t % 2 == 0 && (r - l) % 2 == 0 && (b - t) % 2 == 0, "{dw}x{dh}");
            assert!(r > l && b > t);
        }
    }
}
