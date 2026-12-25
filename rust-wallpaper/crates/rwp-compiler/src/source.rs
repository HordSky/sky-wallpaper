//! Trừu tượng hóa nguồn khung hình để phần nén/ghi file không phụ thuộc
//! Media Foundation (và kiểm thử được trên mọi nền tảng).

use crate::error::CompileError;

#[derive(Debug, Clone)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    /// FPS gốc của video (nếu biết).
    pub fps: Option<f64>,
    /// Thời lượng theo đơn vị 100 ns (nếu biết).
    pub duration_100ns: Option<u64>,
    /// Tên codec để hiển thị, ví dụ "H264".
    pub codec: String,
}

impl SourceInfo {
    pub fn duration_secs(&self) -> Option<f64> {
        self.duration_100ns.map(|d| d as f64 / 1e7)
    }
}

/// Một khung đã giải mã: BGRA, từ trên xuống dưới, pitch = width * 4.
pub struct FrameRef<'a> {
    pub bgra: &'a [u8],
    pub width: u32,
    pub height: u32,
    /// Mốc thời gian (100 ns); `None` nếu nguồn không cung cấp.
    pub timestamp_100ns: Option<i64>,
}

pub trait FrameSource {
    fn info(&self) -> &SourceInfo;
    /// Trả về `Ok(None)` khi hết video.
    fn next_frame(&mut self) -> Result<Option<FrameRef<'_>>, CompileError>;
}

/// Thu nhỏ `(w, h)` theo đúng tỉ lệ sao cho cạnh dài nhất `<= max_side`, rồi ép chẵn và `>= 128`.
/// Dùng cho chế độ "giữ kích thước gốc": kẹp riêng từng cạnh sẽ làm méo tỉ lệ khung hình.
pub fn fit_even_size(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let (mut w, mut h) = (u64::from(w.max(1)), u64::from(h.max(1)));
    let m = u64::from(max_side.max(128));
    let big = w.max(h);
    if big > m {
        w = (w * m + big / 2) / big;
        h = (h * m + big / 2) / big;
    }
    let even = |v: u64| ((v.clamp(128, m) / 2) * 2) as u32;
    (even(w), even(h))
}

/// Kích thước đầu ra cho video nguồn `sw×sh` khi người dùng chọn đích `tw×th`.
/// Cùng tỉ lệ (lệch không quá 1%): đúng bằng đích. Khác tỉ lệ: giữ tỉ lệ của nguồn, đủ lớn để phủ
/// đích nhưng không phóng to nguồn và không vượt 4096×2304; player tự cắt phần thừa khi hiện.
pub fn output_size_for(sw: u32, sh: u32, tw: u32, th: u32) -> (u32, u32) {
    let even = |v: f64| ((v.round() as u32).clamp(128, 4096) / 2) * 2;
    let (lhs, rhs) = (u64::from(sw) * u64::from(th), u64::from(sh) * u64::from(tw));
    if lhs.abs_diff(rhs) * 100 <= rhs {
        return (even(f64::from(tw)), even(f64::from(th)));
    }
    let (w, h) = (f64::from(sw.max(1)), f64::from(sh.max(1)));
    let scale = (f64::from(tw) / w)
        .max(f64::from(th) / h)
        .min(1.0)
        .min(4096.0 / w)
        .min(2304.0 / h);
    (even(w * scale), even(h * scale))
}

#[cfg(test)]
mod tests {
    use super::{fit_even_size, output_size_for};

    #[test]
    fn cung_ti_le_thi_dung_kich_thuoc_dich() {
        assert_eq!(output_size_for(3840, 2160, 1920, 1080), (1920, 1080));
        assert_eq!(output_size_for(1280, 720, 1920, 1080), (1920, 1080));
    }

    #[test]
    fn khac_ti_le_thi_giu_ti_le_nguon() {
        assert_eq!(output_size_for(3840, 1600, 1920, 1080), (2592, 1080)); // phim 2.4:1
        assert_eq!(output_size_for(1920, 1200, 1920, 1080), (1920, 1200)); // 16:10
        assert_eq!(output_size_for(1080, 1920, 1920, 1080), (1080, 1920)); // video dọc
        assert_eq!(output_size_for(2160, 3840, 1920, 1080), (1296, 2304));
    }

    #[test]
    fn giu_nguyen_khi_trong_gioi_han() {
        assert_eq!(fit_even_size(1920, 1080, 4096), (1920, 1080));
        assert_eq!(fit_even_size(1921, 1081, 4096), (1920, 1080));
        assert_eq!(fit_even_size(4096, 2304, 4096), (4096, 2304));
    }

    #[test]
    fn thu_nho_giu_ti_le_khi_vuot_gioi_han() {
        assert_eq!(fit_even_size(7680, 4320, 4096), (4096, 2304)); // 8K -> 16:9 4096 rộng
        assert_eq!(fit_even_size(5120, 2880, 4096), (4096, 2304)); // 5K
        assert_eq!(fit_even_size(4320, 7680, 4096), (2304, 4096)); // video dọc
    }
}
