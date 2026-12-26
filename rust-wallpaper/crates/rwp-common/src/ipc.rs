//! Giao thức Named Pipe `\\.\pipe\rwp_daemon_ipc` giữa Studio và Player.
//!
//! Mỗi kết nối = 1 yêu cầu + 1 phản hồi, mỗi thông điệp là một dòng JSON kết
//! thúc bằng `\n` (pipe chế độ byte).

use crate::settings::AppSettings;
use serde::{Deserialize, Serialize};

pub const PIPE_NAME: &str = r"\\.\pipe\rwp_daemon_ipc";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcCommand {
    /// Nạp và phát một file `.rwp`.
    LoadWallpaper { path: String },
    /// Áp dụng cài đặt mới (FPS, các tùy chọn Hard Pause...).
    UpdateSettings { settings: AppSettings },
    /// Dừng phát và nhả ngay handle file `.rwp` + tài nguyên GPU, trả lời `Ok`
    /// khi đã xong để Studio có thể xóa file mà không bị lỗi "file in use".
    StopAndUnload,
    GetStatus,
    /// Thoát hẳn tiến trình nền.
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PauseReason {
    Fullscreen,
    Maximized,
    Battery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerState {
    /// Chưa có hình nền nào được nạp.
    Idle,
    Playing,
    /// Tự động dừng cứng (đã nhả GPU + file handle).
    HardPause(PauseReason),
    /// Người dùng chọn "Tạm dừng" ở System Tray.
    ManualPause,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusInfo {
    pub state: PlayerState,
    pub wallpaper: Option<String>,
    /// Private Working Set của rwp-player (byte).
    pub ram_bytes: u64,
    pub fps: u32,
    pub frame: u32,
    pub frame_count: u32,
    /// Định dạng hình nền đang nạp: BC1, H.264 hoặc rỗng. Bản player cũ không gửi trường này.
    #[serde(default)]
    pub codec: String,
    /// Đường dẫn `rwp-player.exe` đang chạy, để Studio biết có đang nói chuyện với đúng bản không.
    /// Bản player cũ không gửi trường này (rỗng).
    #[serde(default)]
    pub exe: String,
    /// Lỗi phát gần nhất (rỗng = không có).
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcResponse {
    Ok,
    Error { message: String },
    Status(StatusInfo),
}

#[cfg(windows)]
pub mod client {
    //! Phía Studio: gửi một lệnh tới daemon.

    use super::{IpcCommand, IpcResponse, PIPE_NAME};
    use std::fmt;
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    #[derive(Debug, Clone)]
    pub enum IpcError {
        /// Daemon chưa chạy (pipe chưa tồn tại).
        NotRunning,
        Timeout,
        Io(String),
        Protocol(String),
    }

    impl fmt::Display for IpcError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                IpcError::NotRunning => write!(f, "{}", crate::i18n::tr("rwp-player chưa chạy")),
                IpcError::Timeout => write!(f, "{}", crate::i18n::tr("rwp-player không phản hồi kịp")),
                IpcError::Io(e) => write!(f, "{}", crate::i18n::trf("Lỗi IPC: {0}", &[e.as_str()])),
                IpcError::Protocol(e) => write!(f, "{}", crate::i18n::trf("Phản hồi IPC không hợp lệ: {0}", &[e.as_str()])),
            }
        }
    }

    impl std::error::Error for IpcError {}

    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PIPE_BUSY: i32 = 231;

    pub fn send(cmd: &IpcCommand, timeout: Duration) -> Result<IpcResponse, IpcError> {
        let deadline = Instant::now() + timeout;
        let mut pipe = loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
                Ok(f) => break f,
                Err(e) => match e.raw_os_error() {
                    Some(ERROR_FILE_NOT_FOUND) => return Err(IpcError::NotRunning),
                    Some(ERROR_PIPE_BUSY) => {
                        if Instant::now() >= deadline {
                            return Err(IpcError::Timeout);
                        }
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    _ => return Err(IpcError::Io(e.to_string())),
                },
            }
        };

        let mut line = serde_json::to_vec(cmd).map_err(|e| IpcError::Protocol(e.to_string()))?;
        line.push(b'\n');
        pipe.write_all(&line).map_err(|e| IpcError::Io(e.to_string()))?;
        pipe.flush().ok();

        let mut buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.contains(&b'\n') || buf.len() > 256 * 1024 {
                        break;
                    }
                }
                Err(e) => {
                    // Server đóng pipe sau khi đã ghi xong: coi như hết dữ liệu.
                    if buf.is_empty() {
                        return Err(IpcError::Io(e.to_string()));
                    }
                    break;
                }
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let text = text.trim();
        if text.is_empty() {
            return Err(IpcError::Protocol("phản hồi rỗng".into()));
        }
        serde_json::from_str(text).map_err(|e| IpcError::Protocol(e.to_string()))
    }
}

#[cfg(unix)]
pub mod client {
    //! Phía Studio trên Linux/Unix: gửi một lệnh tới daemon qua Unix Domain Socket.

    use super::{IpcCommand, IpcResponse};
    use std::fmt;
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    #[derive(Debug, Clone)]
    pub enum IpcError {
        NotRunning,
        Timeout,
        Io(String),
        Protocol(String),
    }

    impl fmt::Display for IpcError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                IpcError::NotRunning => write!(f, "{}", crate::i18n::tr("rwp-player chưa chạy")),
                IpcError::Timeout => write!(f, "{}", crate::i18n::tr("rwp-player không phản hồi kịp")),
                IpcError::Io(e) => write!(f, "{}", crate::i18n::trf("Lỗi IPC: {0}", &[e.as_str()])),
                IpcError::Protocol(e) => write!(f, "{}", crate::i18n::trf("Phản hồi IPC không hợp lệ: {0}", &[e.as_str()])),
            }
        }
    }

    impl std::error::Error for IpcError {}

    pub fn send(cmd: &IpcCommand, timeout: Duration) -> Result<IpcResponse, IpcError> {
        let sock = crate::paths::socket_path();
        let mut stream = UnixStream::connect(&sock).map_err(|e| match e.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => IpcError::NotRunning,
            _ => IpcError::Io(e.to_string()),
        })?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));

        let mut line = serde_json::to_vec(cmd).map_err(|e| IpcError::Protocol(e.to_string()))?;
        line.push(b'\n');
        stream.write_all(&line).map_err(|e| IpcError::Io(e.to_string()))?;
        stream.flush().ok();

        let mut buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.contains(&b'\n') || buf.len() > 256 * 1024 {
                        break;
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(IpcError::Timeout);
                }
                Err(e) => {
                    if buf.is_empty() {
                        return Err(IpcError::Io(e.to_string()));
                    }
                    break;
                }
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let text = text.trim();
        if text.is_empty() {
            return Err(IpcError::Protocol("phản hồi rỗng".into()));
        }
        serde_json::from_str(text).map_err(|e| IpcError::Protocol(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip() {
        let c = IpcCommand::LoadWallpaper { path: r"C:\a\b.rwp".into() };
        let s = serde_json::to_string(&c).unwrap();
        let back: IpcCommand = serde_json::from_str(&s).unwrap();
        assert!(matches!(back, IpcCommand::LoadWallpaper { path } if path == r"C:\a\b.rwp"));
        let r = IpcResponse::Status(StatusInfo {
            state: PlayerState::HardPause(PauseReason::Maximized),
            wallpaper: None,
            ram_bytes: 1,
            fps: 60,
            frame: 0,
            frame_count: 2,
            codec: String::from("H.264"),
            error: String::new(), exe: String::from(r"C:\rwp\rwp-player.exe"),
        });
        let s = serde_json::to_string(&r).unwrap();
        assert!(!s.contains('\n'));
        let _: IpcResponse = serde_json::from_str(&s).unwrap();
    }

    #[test]
    fn player_cu_khong_co_codec_van_doc_duoc() {
        let old = include_str!("ipc_status_cu.json");
        match serde_json::from_str::<IpcResponse>(old).unwrap() {
            IpcResponse::Status(s) => {
                assert_eq!(s.codec, "");
                assert_eq!(s.exe, "");
            }
            _ => panic!("sai loại phản hồi"),
        }
    }
}
