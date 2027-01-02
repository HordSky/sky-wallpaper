//! rwp-player: daemon phát hình nền .rwp. GUI subsystem (không có cửa sổ console).
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg_attr(not(windows), allow(dead_code))]
mod cpu;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod ipc_server;
#[cfg(windows)]
mod measure;
// Thuần tính toán, không phụ thuộc Windows: để test chạy được ở mọi nền tảng.
#[cfg_attr(not(windows), allow(dead_code))]
mod pacing;
#[cfg(windows)]
mod reader;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod thread_cpu;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod util;
// Thứ tự giải mã H.264 (không đụng GPU): để test chạy được ở mọi nền tảng.
#[cfg_attr(not(windows), allow(dead_code))]
mod stream;
#[cfg(windows)]
mod video;
// Thuần tính toán: để test chạy được ở mọi nền tảng.
#[cfg_attr(not(windows), allow(dead_code))]
mod view;
#[cfg(windows)]
mod watch;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_wayland;

#[cfg(target_os = "linux")]
fn main() {
    linux::run();
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("rwp-player currently supports Windows and Linux.");
}

#[cfg(windows)]
fn main() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe {
        // Single-instance: Named Mutex trong phiên đăng nhập hiện tại.
        let _mutex = CreateMutexW(None, true, w!("Local\\RustWallpaperPlayer_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        // Tọa độ/kích thước theo pixel vật lý (không bị Windows co giãn DPI).
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        util::log(&format!("rwp-player {} khởi động", env!("CARGO_PKG_VERSION")));

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        desktop::register_class();

        // Cửa sổ ẩn (top-level, KHÔNG phải message-only để nhận "TaskbarCreated") cho tray + IPC.
        let class = w!("RwpPlayerMain");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(app::main_wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let main_hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                util::log(&format!("Không tạo được cửa sổ chính: {e}"));
                return;
            }
        };

        app::TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), std::sync::atomic::Ordering::Relaxed);

        let icon = tray::create_icon();
        tray::add(main_hwnd, icon);
        ipc_server::spawn(main_hwnd);

        let mut app = app::App::new(main_hwnd, icon);
        app.startup_load();

        let mut msg = MSG::default();
        'outer: loop {
            let timer: HANDLE = app.timer;
            let r = windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx(
                Some(&[timer]),
                u32::MAX,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if r.0 == 0 {
                app.on_timer();
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            app.process_events();
            if app.quit {
                break;
            }
        }

        app.shutdown();
        util::log("rwp-player thoát");
    }
}
