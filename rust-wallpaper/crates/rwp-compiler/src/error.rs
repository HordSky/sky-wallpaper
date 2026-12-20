use std::fmt;

#[derive(Debug, Clone)]
pub enum CompileError {
    /// Người dùng bấm Hủy.
    Cancelled,
    /// Codec/định dạng mà Windows Media Foundation không giải mã được.
    Unsupported(String),
    /// Lỗi trong lúc đọc/giải mã video.
    Media(String),
    Io(String),
    DiskSpace { needed: u64, free: u64 },
    NoFrames,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::Cancelled => write!(f, "Đã hủy chuyển đổi"),
            CompileError::Unsupported(s) => write!(f, "Video không được hỗ trợ: {s}"),
            CompileError::Media(s) => write!(f, "Lỗi đọc video: {s}"),
            CompileError::Io(s) => write!(f, "Lỗi ghi tệp: {s}"),
            CompileError::DiskSpace { needed, free } => write!(
                f,
                "Không đủ dung lượng ổ đĩa: cần khoảng {:.1} GB, còn trống {:.1} GB",
                *needed as f64 / 1e9,
                *free as f64 / 1e9
            ),
            CompileError::NoFrames => write!(f, "Video không có khung hình nào để chuyển đổi"),
        }
    }
}

impl std::error::Error for CompileError {}

impl From<std::io::Error> for CompileError {
    fn from(e: std::io::Error) -> Self {
        CompileError::Io(e.to_string())
    }
}
