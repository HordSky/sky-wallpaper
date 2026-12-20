//! Đọc file `.rwp` bằng Win32.
//!
//! * Mặc định (bước 1): đọc QUA bộ đệm file của Windows, không cờ đặc biệt. Vòng lặp thứ hai
//!   trở đi lấy từ RAM nếu cả file còn nằm trong bộ đệm (cần RAM trống đủ chứa file).
//!   Phần đệm thuộc System Cache/Standby, không tính vào Bộ nhớ của tiến trình.
//! * `--unbuffered`: quay về cách cũ `FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN`
//!   (mỗi vòng đều đọc lại từ ổ, không làm phình System File Cache).
//! * Chỉ có DUY NHẤT một vùng đệm (VirtualAlloc, căn lề trang 4096 byte) dài đúng
//!   `aligned_frame_size`; mỗi khung được đọc thẳng vào đó rồi đẩy lên texture D3D11.

use crate::util::wide_path;
use rwp_common::{RwpHeader, HEADER_SIZE};
use std::ffi::c_void;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileSizeEx, ReadFile, SetFilePointerEx, FILE_ATTRIBUTE_NORMAL, FILE_BEGIN,
    FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_READ, OPEN_EXISTING,
    FILE_SHARE_DELETE, FILE_SHARE_WRITE,
};
use windows::Win32::System::Memory::{
    VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};

#[repr(align(4096))]
struct Page([u8; HEADER_SIZE]);

pub struct FrameReader {
    handle: HANDLE,
    pub header: RwpHeader,
    buf: *mut u8,
    buf_len: usize,
    /// Chỉ số khung mà con trỏ file đang đứng trước (để đọc tuần tự không cần seek).
    next_index: u32,
    /// Đường dẫn dạng wide, để nhả phần đệm khi đóng tệp.
    wpath: Vec<u16>,
}

/// Nhả phần đệm Windows của tệp: mở lại với NO_BUFFERING rồi đóng ngay. Đây là hành vi
/// thường gặp của NTFS nhưng không được tài liệu hóa là bảo đảm; lỗi thì bỏ qua.
fn purge_cache(wpath: &[u16]) {
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(wpath.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_NO_BUFFERING,
            None,
        ) {
            let _ = CloseHandle(h);
        }
    }
}

impl FrameReader {
    pub fn open(path: &Path) -> Result<Self, String> {
        let wpath = wide_path(path);
        let flags = if crate::measure::options().unbuffered {
            FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wpath.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        }
        .map_err(|e| format!("Không mở được {}: {e}", path.display()))?;
        if handle == INVALID_HANDLE_VALUE {
            return Err(format!("Không mở được {}", path.display()));
        }

        // Từ đây mọi lỗi phải đóng handle: bọc tạm trong một guard.
        struct Guard(HANDLE, bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                if self.1 {
                    unsafe {
                        let _ = CloseHandle(self.0);
                    }
                }
            }
        }
        let mut guard = Guard(handle, true);

        // Đọc header (4096 byte, căn lề 4096) bằng một trang tạm.
        let mut page = Box::new(Page([0u8; HEADER_SIZE]));
        let mut read = 0u32;
        unsafe {
            ReadFile(handle, Some(&mut page.0[..]), Some(&mut read), None)
                .map_err(|e| format!("Không đọc được header .rwp: {e}"))?;
        }
        if read as usize != HEADER_SIZE {
            return Err("Tệp .rwp quá ngắn".into());
        }
        let header = RwpHeader::decode(&page.0).map_err(|e| e.to_string())?;
        drop(page);

        let mut size = 0i64;
        unsafe { GetFileSizeEx(handle, &mut size) }.map_err(|e| format!("GetFileSizeEx: {e}"))?;
        if (size as u64) < header.file_size() {
            return Err(format!(
                "Tệp .rwp bị cắt cụt (cần {} byte, có {size} byte)",
                header.file_size()
            ));
        }

        let buf_len = header.aligned_frame_size as usize;
        let buf = unsafe { VirtualAlloc(None, buf_len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as *mut u8;
        if buf.is_null() {
            return Err("Không cấp phát được vùng đệm khung hình".into());
        }

        guard.1 = false; // chuyển quyền sở hữu handle cho FrameReader
        Ok(FrameReader { handle, header, buf, buf_len, next_index: 0, wpath })
    }

    /// Đọc khung `index` vào vùng đệm duy nhất và trả về con trỏ tới dữ liệu BC1.
    pub fn read_frame(&mut self, index: u32) -> Result<*const c_void, String> {
        if index >= self.header.frame_count {
            return Err("Chỉ số khung vượt quá số khung".into());
        }
        unsafe {
            if index != self.next_index {
                SetFilePointerEx(self.handle, self.header.frame_offset(index) as i64, None, FILE_BEGIN)
                    .map_err(|e| format!("SetFilePointerEx: {e}"))?;
            }
            let mut read = 0u32;
            let slice = std::slice::from_raw_parts_mut(self.buf, self.buf_len);
            ReadFile(self.handle, Some(slice), Some(&mut read), None)
                .map_err(|e| format!("ReadFile: {e}"))?;
            if read as usize != self.buf_len {
                return Err("Đọc thiếu dữ liệu khung hình".into());
            }
        }
        self.next_index = index + 1;
        Ok(self.buf as *const c_void)
    }
}

impl Drop for FrameReader {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
            purge_cache(&self.wpath); // phải sau khi đóng handle có đệm
            if !self.buf.is_null() {
                let _ = VirtualFree(self.buf as *mut c_void, 0, MEM_RELEASE);
            }
        }
    }
}
