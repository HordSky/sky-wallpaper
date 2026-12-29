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
    use std::ffi::c_void;
    use std::fmt;
    use std::io::{Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::time::{Duration, Instant};

    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(
            hnamedpipe: *mut c_void,
            lpbuffer: *mut c_void,
            nbuffersize: u32,
            lpbytesread: *mut u32,
            lptotalbytesavail: *mut u32,
            lpbytesleftthismessage: *mut u32,
        ) -> i32;
    }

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
        send_to(PIPE_NAME, cmd, timeout)
    }

    pub(super) fn send_to(pipe_name: &str, cmd: &IpcCommand, timeout: Duration) -> Result<IpcResponse, IpcError> {
        let deadline = Instant::now() + timeout;
        let mut pipe = loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(pipe_name) {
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

        let handle = pipe.as_raw_handle() as *mut c_void;
        let mut buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 1024];
        loop {
            // Named pipes opened with std::fs have no read timeout. Poll with
            // PeekNamedPipe so a hung daemon cannot block Studio forever.
            let mut avail: u32 = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                // Server đóng pipe: coi dữ liệu đã đọc là toàn bộ phản hồi.
                if buf.is_empty() {
                    return Err(IpcError::Io(std::io::Error::last_os_error().to_string()));
                }
                break;
            }
            if avail == 0 {
                if Instant::now() >= deadline {
                    return Err(IpcError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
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

    #[cfg(windows)]
    #[test]
    fn client_tra_ve_timeout_khi_daemon_khong_tra_loi() {
        use std::ffi::c_void;
        use std::time::Instant;

        type Handle = *mut c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateNamedPipeW(
                name: *const u16,
                open_mode: u32,
                pipe_mode: u32,
                max_instances: u32,
                out_buffer_size: u32,
                in_buffer_size: u32,
                default_timeout: u32,
                security_attributes: *mut c_void,
            ) -> Handle;
            fn ConnectNamedPipe(handle: Handle, overlapped: *mut c_void) -> i32;
            fn DisconnectNamedPipe(handle: Handle) -> i32;
            fn CloseHandle(handle: Handle) -> i32;
            fn ReadFile(handle: Handle, buf: *mut c_void, n: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
        }

        let name = format!("\\\\.\\pipe\\rwp_ipc_timeout_test_{}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || unsafe {
            // PIPE_ACCESS_DUPLEX (3), byte mode + PIPE_WAIT (0), 1 instance.
            let h = CreateNamedPipeW(wide.as_ptr(), 3, 0, 1, 4096, 4096, 0, std::ptr::null_mut());
            assert!(h != (-1isize as Handle) && !h.is_null(), "CreateNamedPipeW failed");
            let _ = tx.send(());
            let _ = ConnectNamedPipe(h, std::ptr::null_mut());
            let mut req = [0u8; 1024];
            let mut n = 0u32;
            let _ = ReadFile(h, req.as_mut_ptr() as *mut c_void, 1024, &mut n, std::ptr::null_mut());
            // Không gửi phản hồi; giữ pipe mở lâu hơn timeout của client.
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = DisconnectNamedPipe(h);
            let _ = CloseHandle(h);
        });
        rx.recv().unwrap();

        let start = Instant::now();
        let r = client::send_to(&name, &IpcCommand::GetStatus, std::time::Duration::from_millis(150));
        let elapsed = start.elapsed();
        assert!(matches!(r, Err(client::IpcError::Timeout)), "unexpected: {r:?}");
        assert!(elapsed >= std::time::Duration::from_millis(120), "returned too early: {elapsed:?}");
        assert!(elapsed < std::time::Duration::from_millis(450), "did not respect timeout: {elapsed:?}");
        server.join().unwrap();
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
