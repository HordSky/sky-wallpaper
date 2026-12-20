//! Chỉ Windows, chỉ dùng khi `--measure`: đọc chu kỳ CPU của từng luồng trong tiến trình
//! (`QueryThreadCycleTime`) và cho biết luồng đó khởi đầu từ module nào (để phân biệt luồng của
//! ta với luồng do driver đồ họa tạo ra). Phần số học nằm ở `cpu.rs`.

use crate::cpu::ThreadSample;
use std::ffi::c_void;
use windows::core::{s, w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, OpenThread, THREAD_QUERY_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::{QueryProcessCycleTime, QueryThreadCycleTime};

/// Chu kỳ CPU tích lũy của luồng đang chạy (chế độ người dùng + chế độ nhân, kể cả driver chạy
/// thay mặt luồng này). Không tính lúc luồng bị chặn chờ.
pub fn current_thread_cycles() -> u64 {
    let mut c = 0u64;
    unsafe {
        let _ = QueryThreadCycleTime(GetCurrentThread(), &mut c);
    }
    c
}

pub fn current_tid() -> u32 {
    unsafe { GetCurrentThreadId() }
}

/// Chu kỳ CPU tích lũy của cả tiến trình, kể cả các luồng đã thoát.
pub fn process_cycles() -> u64 {
    let mut c = 0u64;
    unsafe {
        let _ = QueryProcessCycleTime(GetCurrentProcess(), &mut c);
    }
    c
}

/// Chu kỳ tích lũy của mọi luồng đang sống trong tiến trình này. Luồng nào không mở được thì bỏ qua.
pub fn sample_threads() -> Vec<ThreadSample> {
    let mut out = Vec::new();
    unsafe {
        let pid = GetCurrentProcessId();
        // Với TH32CS_SNAPTHREAD, tham số pid bị bỏ qua: ảnh chụp chứa luồng của cả hệ thống.
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else {
            return out;
        };
        let size = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut e = THREADENTRY32 { dwSize: size, ..Default::default() };
        let mut more = Thread32First(snap, &mut e).is_ok();
        while more {
            if e.th32OwnerProcessID == pid {
                if let Some(cycles) = thread_cycles(e.th32ThreadID) {
                    out.push(ThreadSample { tid: e.th32ThreadID, cycles });
                }
            }
            e.dwSize = size;
            more = Thread32Next(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

unsafe fn thread_cycles(tid: u32) -> Option<u64> {
    let h = OpenThread(THREAD_QUERY_INFORMATION, false, tid).ok()?;
    let mut c = 0u64;
    let ok = QueryThreadCycleTime(h, &mut c).is_ok();
    let _ = CloseHandle(h);
    ok.then_some(c)
}

/// "tên_module+0xoffset" của hàm khởi đầu luồng (chỉ lấy tên tệp, không có đường dẫn).
pub fn thread_label(tid: u32) -> String {
    unsafe {
        let Ok(h) = OpenThread(THREAD_QUERY_INFORMATION, false, tid) else {
            return "(không mở được luồng)".into();
        };
        let addr = start_address(h);
        let _ = CloseHandle(h);
        match addr {
            Some(a) if a != 0 => describe_address(a),
            _ => "(không rõ nơi khởi đầu)".into(),
        }
    }
}

/// Địa chỉ hàm khởi đầu theo `NtQueryInformationThread(ThreadQuerySetWin32StartAddress)`.
unsafe fn start_address(h: HANDLE) -> Option<usize> {
    type NtQueryInformationThread = unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32;
    const THREAD_QUERY_SET_WIN32_START_ADDRESS: u32 = 9;
    let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
    let f = GetProcAddress(ntdll, s!("NtQueryInformationThread"))?;
    let f: NtQueryInformationThread = std::mem::transmute(f);
    let mut addr: usize = 0;
    let status = f(
        h,
        THREAD_QUERY_SET_WIN32_START_ADDRESS,
        (&mut addr as *mut usize).cast(),
        std::mem::size_of::<usize>() as u32,
        std::ptr::null_mut(),
    );
    (status >= 0).then_some(addr)
}

unsafe fn describe_address(addr: usize) -> String {
    let mut m = HMODULE::default();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    if GetModuleHandleExW(flags, PCWSTR(addr as *const u16), &mut m).is_err() {
        return format!("0x{addr:x} (không thuộc module nào)");
    }
    let mut buf = [0u16; 260];
    let n = (GetModuleFileNameW(Some(m), &mut buf) as usize).min(buf.len());
    let path = String::from_utf16_lossy(&buf[..n]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    format!("{name}+0x{:x}", addr.wrapping_sub(m.0 as usize))
}
