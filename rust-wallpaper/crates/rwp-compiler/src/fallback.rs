//! Quyết định có nên tự lùi từ H.265 về H.264 hay không.
//!
//! Thuần logic (không phụ thuộc Media Foundation) để test được trên mọi nền tảng.
//! Chỉ lùi khi lỗi đến từ **bộ mã hóa/luồng HEVC**; lỗi do tệp nguồn (không mở được,
//! không có video, lệch tỉ lệ, không giải mã được...) sẽ không chạy lại bằng H.264,
//! vì chạy lại chỉ tốn thời gian rồi chết đúng lỗi cũ.

use crate::error::CompileError;

/// Giai đoạn của một lần chuyển đổi tại thời điểm xảy ra lỗi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Đang mở/đọc/kiểm tra tệp nguồn và dựng bộ giải mã.
    Input,
    /// Đã mở được nguồn; đang khởi tạo bộ mã hóa hoặc kiểm tra luồng mã hóa ra.
    Encoder,
}

/// Trả về lý do để ghi chú cho người dùng nếu **nên** lùi sang H.264, ngược lại `None`.
pub fn fallback_reason(
    hevc_chosen: bool,
    allow_fallback: bool,
    stage: Stage,
    err: &CompileError,
) -> Option<&str> {
    match err {
        CompileError::Unsupported(why) if hevc_chosen && allow_fallback && stage == Stage::Encoder => {
            Some(why)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsupported() -> CompileError {
        CompileError::Unsupported("x".into())
    }

    #[test]
    fn loi_bo_ma_hoa_hevc_thi_lui() {
        assert_eq!(fallback_reason(true, true, Stage::Encoder, &unsupported()), Some("x"));
    }

    #[test]
    fn loi_dau_vao_khong_lui() {
        // Mở nguồn / lệch tỉ lệ / không giải mã được: chạy lại H.264 vô nghĩa.
        assert_eq!(fallback_reason(true, true, Stage::Input, &unsupported()), None);
    }

    #[test]
    fn khong_lui_khi_tat_tuy_chon_hoac_khong_phai_hevc() {
        assert_eq!(fallback_reason(true, false, Stage::Encoder, &unsupported()), None);
        assert_eq!(fallback_reason(false, true, Stage::Encoder, &unsupported()), None);
    }

    #[test]
    fn chi_lui_voi_unsupported() {
        for e in [
            CompileError::Cancelled,
            CompileError::Media("m".into()),
            CompileError::Io("i".into()),
            CompileError::NoFrames,
            CompileError::DiskSpace { needed: 2, free: 1 },
        ] {
            assert_eq!(fallback_reason(true, true, Stage::Encoder, &e), None, "{e}");
        }
    }
}
