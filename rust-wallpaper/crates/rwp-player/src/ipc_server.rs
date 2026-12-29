//! Named Pipe server `\\.\pipe\rwp_daemon_ipc` (luồng riêng, chặn I/O).
//!
//! Luồng này chỉ đọc/ghi pipe: lệnh được đẩy vào hàng đợi và luồng chính xử lý
//! (nên mọi thao tác Win32/D3D vẫn nằm trên một luồng), kết quả trả về qua kênh.

use crate::util::{log, wide};
use rwp_common::{IpcCommand, IpcResponse, PIPE_NAME};
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub type Reply = Sender<IpcResponse>;

pub static QUEUE: Mutex<VecDeque<(IpcCommand, Reply)>> = Mutex::new(VecDeque::new());
pub static HAS_QUEUE: AtomicBool = AtomicBool::new(false);

const MAX_REQUEST: usize = 64 * 1024;

fn create_instance() -> Option<HANDLE> {
    let name = wide(PIPE_NAME);
    let h = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            4,
            8192,
            8192,
            0,
            None,
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_invalid() {
        None
    } else {
        Some(h)
    }
}

fn read_line(h: HANDLE, data: &mut Vec<u8>) -> bool {
    data.clear();
    let mut chunk = [0u8; 1024];
    loop {
        let mut n = 0u32;
        let ok = unsafe { ReadFile(h, Some(&mut chunk), Some(&mut n), None) };
        if ok.is_err() || n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n as usize]);
        if data.contains(&b'\n') || data.len() > MAX_REQUEST {
            break;
        }
    }
    !data.is_empty()
}

fn write_all(h: HANDLE, bytes: &[u8]) {
    let mut off = 0usize;
    while off < bytes.len() {
        let mut n = 0u32;
        if unsafe { WriteFile(h, Some(&bytes[off..]), Some(&mut n), None) }.is_err() || n == 0 {
            return;
        }
        off += n as usize;
    }
}

fn handle_client(h: HANDLE, main_hwnd: isize, raw: &mut Vec<u8>, line: &mut Vec<u8>) {
    let response = if !read_line(h, raw) {
        IpcResponse::Error { message: "yêu cầu rỗng".into() }
    } else {
        match serde_json::from_slice::<IpcCommand>(raw.split(|&b| b == b'\n').next().unwrap_or(raw)) {
            Err(e) => IpcResponse::Error { message: format!("lệnh không hợp lệ: {e}") },
            Ok(cmd) => {
                let (tx, rx) = channel();
                QUEUE.lock().unwrap().push_back((cmd, tx));
                HAS_QUEUE.store(true, Ordering::Release);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(main_hwnd as *mut _)),
                        crate::app::WM_APP_IPC,
                        Default::default(),
                        Default::default(),
                    );
                }
                rx.recv_timeout(Duration::from_secs(15))
                    .unwrap_or(IpcResponse::Error { message: "luồng chính không phản hồi".into() })
            }
        }
    };
    line.clear();
    if serde_json::to_writer(&mut *line, &response).is_err() {
        line.clear();
        line.extend_from_slice(b"\"Ok\"");
    }
    line.push(b'\n');
    write_all(h, line);
    unsafe {
        let _ = FlushFileBuffers(h); // đợi client đọc hết trước khi ngắt
        let _ = DisconnectNamedPipe(h);
    }
}

fn run(main_hwnd: isize) {
    let mut cur = loop {
        match create_instance() {
            Some(h) => break h,
            None => std::thread::sleep(Duration::from_millis(500)),
        }
    };
    let mut raw = Vec::with_capacity(512);
    let mut line = Vec::with_capacity(512);
    loop {
        let connected = unsafe { ConnectNamedPipe(cur, None) };
        let ok = connected.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        // Luôn giữ sẵn một instance đang lắng nghe để client không thấy "pipe không tồn tại".
        let next = create_instance();
        if ok {
            handle_client(cur, main_hwnd, &mut raw, &mut line);
        }
        unsafe {
            let _ = CloseHandle(cur);
        }
        cur = match next {
            Some(h) => h,
            None => loop {
                match create_instance() {
                    Some(h) => break h,
                    None => std::thread::sleep(Duration::from_millis(500)),
                }
            },
        };
    }
}

pub fn spawn(main_hwnd: HWND) {
    let raw = main_hwnd.0 as isize;
    if let Err(e) = std::thread::Builder::new()
        .name("rwp-ipc".into())
        .stack_size(256 * 1024)
        .spawn(move || run(raw))
    {
        log(&format!("Không tạo được luồng IPC: {e}"));
    }
}
