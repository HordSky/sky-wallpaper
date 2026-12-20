// Gọi D3DCompile trong d3dcompiler_47.dll (chỉ dùng lúc BUILD, trên máy Windows).
// Được `include!` vào build.rs.

use std::ffi::c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

type D3DCompileFn = unsafe extern "system" fn(
    *const c_void, usize, *const u8, *const c_void, *const c_void,
    *const u8, *const u8, u32, u32, *mut *mut c_void, *mut *mut c_void,
) -> i32;

#[repr(C)]
struct BlobVtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_buffer_pointer: unsafe extern "system" fn(*mut c_void) -> *mut c_void,
    get_buffer_size: unsafe extern "system" fn(*mut c_void) -> usize,
}

unsafe fn take_blob(blob: *mut c_void) -> Vec<u8> {
    if blob.is_null() {
        return Vec::new();
    }
    let vtbl = *(blob as *const *const BlobVtbl);
    let ptr = ((*vtbl).get_buffer_pointer)(blob) as *const u8;
    let len = ((*vtbl).get_buffer_size)(blob);
    let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
    ((*vtbl).release)(blob);
    bytes
}

/// Biên dịch HLSL -> DXBC bằng d3dcompiler_47.dll.
pub fn fxc_compile(source: &[u8], entry: &str, target: &str) -> Result<Vec<u8>, String> {
    unsafe {
        let dll = LoadLibraryA(b"d3dcompiler_47.dll\0".as_ptr());
        if dll.is_null() {
            return Err("không nạp được d3dcompiler_47.dll".into());
        }
        let f = GetProcAddress(dll, b"D3DCompile\0".as_ptr());
        if f.is_null() {
            FreeLibrary(dll);
            return Err("không tìm thấy D3DCompile".into());
        }
        let d3d_compile: D3DCompileFn = std::mem::transmute(f);
        let entry_c = format!("{entry}\0");
        let target_c = format!("{target}\0");
        let mut code: *mut c_void = std::ptr::null_mut();
        let mut errors: *mut c_void = std::ptr::null_mut();
        // D3DCOMPILE_ENABLE_STRICTNESS (1<<11) | D3DCOMPILE_OPTIMIZATION_LEVEL3 (1<<15)
        let hr = d3d_compile(
            source.as_ptr() as *const c_void,
            source.len(),
            b"fullscreen.hlsl\0".as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            entry_c.as_ptr(),
            target_c.as_ptr(),
            (1 << 11) | (1 << 15),
            0,
            &mut code,
            &mut errors,
        );
        let err_text = String::from_utf8_lossy(&take_blob(errors)).into_owned();
        let bytes = take_blob(code);
        FreeLibrary(dll);
        if hr < 0 || bytes.is_empty() {
            return Err(format!("D3DCompile({entry}, {target}) lỗi 0x{:08X}: {err_text}", hr as u32));
        }
        Ok(bytes)
    }
}
