//! Mã kiểm tra khung hình. Dùng đúng công thức `av_adler32_update(0, ...)` của FFmpeg (giá trị
//! khởi đầu a=0, b=0, khác Adler-32 chuẩn của zlib là a=1), để so với `ffmpeg -f framecrc`.

pub struct Adler32 {
    a: u32,
    b: u32,
}

impl Default for Adler32 {
    fn default() -> Self {
        Self::new()
    }
}

impl Adler32 {
    pub fn new() -> Self {
        Adler32 { a: 0, b: 0 }
    }

    pub fn update(&mut self, data: &[u8]) {
        // 5552 là số byte tối đa trước khi cần lấy dư mà không tràn u32.
        for chunk in data.chunks(5552) {
            for &x in chunk {
                self.a += u32::from(x);
                self.b += self.a;
            }
            self.a %= 65521;
            self.b %= 65521;
        }
    }
pub fn finish(&self) -> u32 {
        (self.b << 16) | self.a
    }
}

fn check_planes(y: &[u8], y_pitch: usize, uv: &[u8], uv_pitch: usize, w: usize, h: usize) -> Result<(), String> {
    if w == 0 || h == 0 || (h | w) & 1 != 0 {
        return Err(format!("kích thước {w}x{h} không hợp lệ cho NV12"));
    }
    if y_pitch < w || uv_pitch < w {
        return Err(format!("pitch ({y_pitch}, {uv_pitch}) nhỏ hơn chiều rộng {w}"));
    }
    if y.len() < y_pitch * (h - 1) + w || uv.len() < uv_pitch * (h / 2 - 1) + w {
        return Err("vùng nhớ ngắn hơn khung hình".into());
    }
    Ok(())
}

/// Mã kiểm tra của khung NV12 đã cắt về `w` x `h`: các dòng Y, rồi các dòng UV, theo đúng thứ tự
/// mà `ffmpeg -pix_fmt nv12 -f rawvideo` ghi ra.
pub fn nv12_adler(y: &[u8], y_pitch: usize, uv: &[u8], uv_pitch: usize, w: usize, h: usize) -> Result<u32, String> {
    check_planes(y, y_pitch, uv, uv_pitch, w, h)?;
    let mut a = Adler32::new();
    for r in 0..h {
        a.update(&y[r * y_pitch..r * y_pitch + w]);
    }
    for r in 0..h / 2 {
        a.update(&uv[r * uv_pitch..r * uv_pitch + w]);
    }
    Ok(a.finish())
}
/// Trung bình (Y, Cb, Cr) của khung: để chẩn đoán khi sai (toàn 0 = không giải mã được,
/// Y=0 Cb=0 Cr=0 là khung xanh lá...).
pub fn nv12_means(y: &[u8], y_pitch: usize, uv: &[u8], uv_pitch: usize, w: usize, h: usize) -> Result<(f64, f64, f64), String> {
    check_planes(y, y_pitch, uv, uv_pitch, w, h)?;
    let (mut sy, mut su, mut sv) = (0u64, 0u64, 0u64);
    for r in 0..h {
        sy += y[r * y_pitch..r * y_pitch + w].iter().map(|&x| u64::from(x)).sum::<u64>();
    }
    for r in 0..h / 2 {
        let row = &uv[r * uv_pitch..r * uv_pitch + w];
        for c in (0..w).step_by(2) {
            su += u64::from(row[c]);
            sv += u64::from(row[c + 1]);
        }
    }
    let (ny, nc) = ((w * h) as f64, (w / 2 * h / 2) as f64);
    Ok((sy as f64 / ny, su as f64 / nc, sv as f64 / nc))
}

/// Đọc bảng mã kỳ vọng: mỗi dòng một số thập lục phân (có hoặc không có `0x`).
pub fn parse_expected(text: &str) -> Result<Vec<u32>, String> {
    let mut v = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut t = line.trim();
        // Dòng của `ffmpeg -f framecrc`: "stream, dts, pts, duration, size, 0xCRC[, ...]".
        if t.starts_with('#') {
            continue;
        }
        if t.contains(',') {
            t = t.split(',').nth(5).map_or("", str::trim);
            if t.is_empty() {
                return Err(format!("dòng {} thiếu cột CRC: {line:?}", i + 1));
            }
        }
        let t = t.trim_start_matches("0x").trim_start_matches("0X");
        if t.is_empty() {
            continue;
        }
        v.push(u32::from_str_radix(t, 16).map_err(|_| format!("dòng {} không phải số hex: {line:?}", i + 1))?);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adler0_naive(d: &[u8]) -> u32 {
        let (mut a, mut b) = (0u64, 0u64);
        for &x in d {
            a = (a + u64::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        ((b << 16) | a) as u32
    }

    #[test]
    fn gia_tri_mau() {
        assert_eq!(Adler32::new().finish(), 0);
        let mut a = Adler32::new();
        a.update(b"Wikipedia");
        assert_eq!(a.finish(), 0x11dd_0397); // khởi đầu 0 (zlib chuẩn, khởi đầu 1, cho 0x11E60398)
    }

    #[test]
    fn khop_cach_tinh_don_gian_tren_du_lieu_lon() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut a = Adler32::new();
        a.update(&data[..70_001]);
        a.update(&data[70_001..]);
        assert_eq!(a.finish(), adler0_naive(&data));
        let ff = vec![0xFFu8; 1_000_000];
        let mut a = Adler32::new();
        a.update(&ff);
        assert_eq!(a.finish(), adler0_naive(&ff), "toàn 0xFF không được tràn");
    }
#[test]
    fn nv12_cat_dung_va_bo_qua_byte_dem_cua_pitch() {
        // khung 4x4, pitch 8 (4 byte đệm mỗi dòng, giá trị rác 0xEE), cao 6 dòng Y như bộ đệm có thêm dòng
        let (w, h, pitch) = (4usize, 4usize, 8usize);
        let mut y = vec![0xEEu8; pitch * 6];
        let mut uv = vec![0xEEu8; pitch * 3];
        let mut flat = Vec::new();
        for r in 0..h {
            for c in 0..w {
                y[r * pitch + c] = (r * 10 + c) as u8;
                flat.push((r * 10 + c) as u8);
            }
        }
        for r in 0..h / 2 {
            for c in 0..w {
                uv[r * pitch + c] = (100 + r * 10 + c) as u8;
                flat.push((100 + r * 10 + c) as u8);
            }
        }
        assert_eq!(nv12_adler(&y, pitch, &uv, pitch, w, h).unwrap(), adler0_naive(&flat));
        let (my, mu, mv) = nv12_means(&y, pitch, &uv, pitch, w, h).unwrap();
        assert!((my - 16.5).abs() < 1e-9, "{my}");
        // hàng UV 0: Cb 100,102 Cr 101,103; hàng 1: Cb 110,112 Cr 111,113
        assert!((mu - 106.0).abs() < 1e-9 && (mv - 107.0).abs() < 1e-9, "{mu} {mv}");
    }

    #[test]
    fn nv12_tu_choi_dau_vao_xau() {
        let big = vec![0u8; 1000];
        assert!(nv12_adler(&big, 8, &big, 8, 16, 4).is_err(), "pitch < rộng");
        assert!(nv12_adler(&big[..10], 8, &big, 8, 8, 4).is_err(), "Y ngắn");
        assert!(nv12_adler(&big, 8, &big[..5], 8, 8, 4).is_err(), "UV ngắn");
assert!(nv12_adler(&big, 8, &big, 8, 8, 3).is_err(), "cao lẻ");
        assert!(nv12_adler(&big, 8, &big, 8, 0, 4).is_err());
    }

    #[test]
    fn doc_bang_ky_vong() {
        assert_eq!(parse_expected("3e106a29\n0x51F6CFAD\n\n  354c0df0 \n").unwrap(), [0x3e10_6a29, 0x51f6_cfad, 0x354c_0df0]);
        assert!(parse_expected("zz\n").is_err());
        assert!(parse_expected("").unwrap().is_empty());
    }
}

#[cfg(test)]
mod framecrc_tests {
    #[test]
    fn doc_thang_dau_ra_framecrc() {
        let text = "#format: frame checksums\n0,          0,          0,        1,    55296, 0x1a2b3c4d\n0,          1,          1,        1,    55296, 0x00000002, F=0x0\n";
        assert_eq!(super::parse_expected(text).unwrap(), [0x1a2b_3c4d, 2]);
        assert_eq!(super::parse_expected("3e106a29\n").unwrap(), [0x3e10_6a29]);
        assert!(super::parse_expected("0, 1, 2\n").is_err());
}
}
