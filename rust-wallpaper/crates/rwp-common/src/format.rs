//! Đặc tả định dạng nhị phân `.rwp`.
//!
//! ```text
//! offset 0      : header, đúng 4096 byte (phần sau 32 byte đầu điền 0)
//!     0..4   magic              = "RWP1"
//!     4..8   version            = 1
//!     8..12  width              (chia hết cho 4)
//!     12..16 height             (chia hết cho 4)
//!     16..20 fps
//!     20..24 frame_count
//!     24..28 raw_bc1_size       = (width/4) * (height/4) * 8
//!     28..32 aligned_frame_size = raw_bc1_size làm tròn lên bội của 4096
//! offset 4096   : frame_count khung BC1, mỗi khung đúng aligned_frame_size byte
//! ```
//!
//! Mọi offset và kích thước đều là bội của 4096 để có thể đọc bằng
//! `FILE_FLAG_NO_BUFFERING`.

use std::fmt;
use std::io::Read;
use std::path::Path;

pub const MAGIC: [u8; 4] = *b"RWP1";
pub const VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 4096;
pub const SECTOR_SIZE: u32 = 4096;
pub const DEFAULT_WIDTH: u32 = 1920;
pub const DEFAULT_HEIGHT: u32 = 1080;
pub const DEFAULT_FPS: u32 = 60;

/// Số byte thật sự dùng bởi phần đã được định nghĩa của header.
const HEADER_FIELDS_LEN: usize = 32;

#[inline]
pub const fn align_up(value: u64, align: u64) -> u64 {
    (value + align - 1) / align * align
}

/// Kích thước một khung BC1 (DXT1): mỗi khối 4x4 pixel = 8 byte.
#[inline]
pub const fn bc1_size(width: u32, height: u32) -> u32 {
    (width / 4) * (height / 4) * 8
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    Io(String),
    TooShort,
    BadMagic,
    UnsupportedVersion(u32),
    BadDimensions { width: u32, height: u32 },
    BadFps(u32),
    EmptyFile,
    InconsistentSizes,
    Truncated { expected: u64, actual: u64 },
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Io(e) => write!(f, "Không đọc được tệp: {e}"),
            FormatError::TooShort => write!(f, "Tệp .rwp quá ngắn (hỏng header)"),
            FormatError::BadMagic => write!(f, "Không phải tệp .rwp hợp lệ (sai chữ ký RWP1)"),
            FormatError::UnsupportedVersion(v) => write!(f, "Phiên bản .rwp {v} chưa được hỗ trợ"),
            FormatError::BadDimensions { width, height } => write!(
                f,
                "Kích thước {width}x{height} không hợp lệ (phải > 0 và chia hết cho 4)"
            ),
            FormatError::BadFps(v) => write!(f, "FPS {v} không hợp lệ"),
            FormatError::EmptyFile => write!(f, "Tệp .rwp không có khung hình nào"),
            FormatError::InconsistentSizes => write!(f, "Kích thước khung trong header không nhất quán"),
            FormatError::Truncated { expected, actual } => write!(
                f,
                "Tệp .rwp bị cắt cụt (cần {expected} byte, chỉ có {actual} byte)"
            ),
        }
    }
}

impl std::error::Error for FormatError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RwpHeader {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frame_count: u32,
    pub raw_bc1_size: u32,
    pub aligned_frame_size: u32,
}

impl RwpHeader {
    pub fn new(width: u32, height: u32, fps: u32, frame_count: u32) -> Self {
        let raw = bc1_size(width, height);
        RwpHeader {
            version: VERSION,
            width,
            height,
            fps,
            frame_count,
            raw_bc1_size: raw,
            aligned_frame_size: align_up(raw as u64, SECTOR_SIZE as u64) as u32,
        }
    }

    /// Mã hóa thành đúng 4096 byte.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0u8; HEADER_SIZE];
        out[0..4].copy_from_slice(&MAGIC);
        let fields = [
            self.version,
            self.width,
            self.height,
            self.fps,
            self.frame_count,
            self.raw_bc1_size,
            self.aligned_frame_size,
        ];
        for (i, v) in fields.iter().enumerate() {
            let o = 4 + i * 4;
            out[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Giải mã và kiểm tra tính hợp lệ từ ít nhất 32 byte đầu của file.
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        if bytes.len() < HEADER_FIELDS_LEN {
            return Err(FormatError::TooShort);
        }
        if bytes[0..4] != MAGIC {
            return Err(FormatError::BadMagic);
        }
        let rd = |i: usize| -> u32 {
            let o = 4 + i * 4;
            u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
        };
        let h = RwpHeader {
            version: rd(0),
            width: rd(1),
            height: rd(2),
            fps: rd(3),
            frame_count: rd(4),
            raw_bc1_size: rd(5),
            aligned_frame_size: rd(6),
        };
        h.validate()?;
        Ok(h)
    }

    pub fn validate(&self) -> Result<(), FormatError> {
        if self.version != VERSION {
            return Err(FormatError::UnsupportedVersion(self.version));
        }
        if self.width == 0 || self.height == 0 || self.width % 4 != 0 || self.height % 4 != 0
            || self.width > 16384 || self.height > 16384
        {
            return Err(FormatError::BadDimensions { width: self.width, height: self.height });
        }
        if self.fps == 0 || self.fps > 240 {
            return Err(FormatError::BadFps(self.fps));
        }
        if self.frame_count == 0 {
            return Err(FormatError::EmptyFile);
        }
        let raw = bc1_size(self.width, self.height);
        if self.raw_bc1_size != raw
            || self.aligned_frame_size as u64 != align_up(raw as u64, SECTOR_SIZE as u64)
        {
            return Err(FormatError::InconsistentSizes);
        }
        Ok(())
    }

    /// Offset (byte) của khung thứ `index` trong file.
    #[inline]
    pub fn frame_offset(&self, index: u32) -> u64 {
        HEADER_SIZE as u64 + index as u64 * self.aligned_frame_size as u64
    }

    /// Tổng dung lượng file khi đầy đủ.
    #[inline]
    pub fn file_size(&self) -> u64 {
        self.frame_offset(self.frame_count)
    }

    pub fn duration_secs(&self) -> f64 {
        self.frame_count as f64 / self.fps.max(1) as f64
    }

    /// Đọc và kiểm tra header của một file `.rwp` (chỉ đọc vài byte đầu).
    pub fn read_from_path(path: &Path) -> Result<Self, FormatError> {
        let mut f = std::fs::File::open(path).map_err(|e| FormatError::Io(e.to_string()))?;
        let mut buf = [0u8; HEADER_FIELDS_LEN];
        f.read_exact(&mut buf).map_err(|_| FormatError::TooShort)?;
        Self::decode(&buf)
    }

    /// Như [`read_from_path`] nhưng còn kiểm tra file không bị cắt cụt.
    pub fn read_and_check_size(path: &Path) -> Result<Self, FormatError> {
        let h = Self::read_from_path(path)?;
        let actual = std::fs::metadata(path).map_err(|e| FormatError::Io(e.to_string()))?.len();
        if actual < h.file_size() {
            return Err(FormatError::Truncated { expected: h.file_size(), actual });
        }
        Ok(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_1080p_matches_spec() {
        let h = RwpHeader::new(1920, 1080, 60, 10);
        assert_eq!(h.raw_bc1_size, 1_036_800);
        assert_eq!(h.aligned_frame_size, 1_040_384);
        assert_eq!(h.aligned_frame_size % 4096, 0);
        assert_eq!(h.frame_offset(0), 4096);
        assert_eq!(h.file_size(), 4096 + 10 * 1_040_384);
    }

    #[test]
    fn roundtrip() {
        let h = RwpHeader::new(1920, 1080, 30, 123);
        let b = h.encode();
        assert_eq!(b.len(), HEADER_SIZE);
        assert!(b[32..].iter().all(|&x| x == 0));
        assert_eq!(RwpHeader::decode(&b).unwrap(), h);
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(RwpHeader::decode(&[0u8; 100]), Err(FormatError::BadMagic));
        assert_eq!(RwpHeader::decode(b"RWP1"), Err(FormatError::TooShort));
        let mut h = RwpHeader::new(1920, 1080, 60, 1);
        h.width = 1918;
        assert!(RwpHeader::decode(&h.encode()).is_err());
    }
}
