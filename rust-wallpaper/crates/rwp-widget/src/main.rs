//! rwp-widget: widget desktop siêu nhẹ cho Sky Wallpaper (đồng hồ, CPU/RAM/Uptime, skin Rainmeter JSON động).
//!
//! * Tiến trình RIÊNG, không đụng tới rwp-player. Tắt widget = kết thúc tiến trình này.
//! * Tối ưu RAM (< 500 KB/widget): không giữ bitmap thường trực trên mỗi widget; chỉ cấp phát tạm lúc vẽ
//!   rồi giải phóng ngay sau `UpdateLayeredWindow` và thu gọn Working Set khi nghỉ.
//! * Hỗ trợ chạy động thời gian thực theo `measures` (Time, Calc, CPU, PhysicalMemory, Uptime, String)
//!   chuyển đổi từ tệp `.ini` Rainmeter.
//! * Cờ `--top`: luôn nằm trên cùng; `--init`: chỉ tạo thư mục & skin mẫu rồi thoát ngay.

#![windows_subsystem = "windows"]

mod render;
mod skin;

use rwp_common::ipc::{client, IpcCommand, IpcResponse, PlayerState};
use serde::Deserialize;
use skin::{Clock, Skin, SysSample};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, FILETIME, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{
    GetLocalTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetSystemTimes};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("RwpWidgetWindow");
const TIMER_CLOCK: usize = 1;
const TIMER_STATUS: usize = 2;

fn d_anchor() -> String {
    "tc".to_string()
}
fn d_scale() -> f32 {
    1.0
}

#[derive(Deserialize)]
struct Item {
    skin: String,
    #[serde(default = "d_anchor")]
    anchor: String,
    #[serde(default)]
    dx: i32,
    #[serde(default)]
    dy: i32,
    #[serde(default = "d_scale")]
    scale: f32,
}

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default)]
    widgets: Vec<Item>,
}

struct SysSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    has_prev: bool,
    last: SysSample,
}

impl SysSampler {
    fn new() -> SysSampler {
        let mut s = SysSampler {
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            has_prev: false,
            last: SysSample::default(),
        };
        let _ = s.sample();
        s
    }

    fn sample(&mut self) -> SysSample {
        let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        unsafe {
            let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                let (i, k, u) = (ft(idle), ft(kernel), ft(user));
                if self.has_prev {
                    let di = i.saturating_sub(self.prev_idle);
                    let dk = k.saturating_sub(self.prev_kernel);
                    let du = u.saturating_sub(self.prev_user);
                    let total = dk.saturating_add(du);
                    if total > 0 {
                        let busy = total.saturating_sub(di);
                        self.last.cpu_pct = (busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0);
                    }
                }
                self.prev_idle = i;
                self.prev_kernel = k;
                self.prev_user = u;
                self.has_prev = true;
            }

            let mut ms = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut ms).is_ok() {
                self.last.mem_total = ms.ullTotalPhys;
                self.last.mem_used = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);
            }
            self.last.uptime_secs = GetTickCount64() / 1000;
        }
        self.last
    }
}

struct Widget {
    hwnd: HWND,
    skin: Skin,
    ds: f32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    /// Chu kỳ vẽ lại (ms). `0` = chỉ vẽ đúng ranh giới phút.
    interval_ms: u32,
    uses_sys: bool,
    last_key: u64,
    last_draw: Instant,
    anchor: String,
    mx: i32,
    my: i32,
}

struct App {
    dir: PathBuf,
    widgets: Vec<Widget>,
    sampler: SysSampler,
    hard_paused: bool,
    top_mode: bool,
    last_trim: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
}

impl App {
    fn min_fast_interval(&self) -> Option<u32> {
        self.widgets.iter().filter(|w| w.interval_ms > 0).map(|w| w.interval_ms).min()
    }
    fn any_sys(&self) -> bool {
        self.widgets.iter().any(|w| w.uses_sys)
    }
    fn owner(&self) -> HWND {
        self.widgets[0].hwnd
    }
}

impl Widget {
    fn redraw(&mut self, dir: &PathBuf, clk: &Clock, sys: &SysSample) {
        if let Err(e) = render::draw_and_present(self.hwnd, &self.skin, self.ds, self.x, self.y, self.w, self.h, clk, sys) {
            log(dir, &format!("Lỗi vẽ widget '{}': {e}", self.skin.name));
        }
        self.last_key = clk_key(clk, self.interval_ms > 0);
        self.last_draw = Instant::now();
    }
}

fn clk_key(c: &Clock, secs: bool) -> u64 {
    let minutes = ((c.year as u64 * 12 + c.month as u64) * 31 + c.day as u64) * 1440
        + c.hour as u64 * 60
        + c.minute as u64;
    minutes * 60 + if secs { c.second as u64 } else { 0 }
}

fn now() -> Clock {
    let t = unsafe { GetLocalTime() };
    Clock {
        hour: t.wHour as u32,
        minute: t.wMinute as u32,
        second: t.wSecond as u32,
        day: t.wDay as u32,
        month: t.wMonth as u32,
        year: t.wYear as u32,
        dow: t.wDayOfWeek as u32,
    }
}

unsafe fn trim_working_set() {
    let p = GetCurrentProcess();
    let _ = EmptyWorkingSet(p);
    let _ = SetProcessWorkingSetSizeEx(p, usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0));
}

fn log(dir: &PathBuf, msg: &str) {
    use std::io::Write;
    let p = dir.join("widget.log");
    if std::fs::metadata(&p).map(|m| m.len() > 200_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{msg}");
    }
}

/// Tạo thư mục, ghi skin mẫu và widgets.json mặc định nếu chưa có (không ghi đè tệp của người dùng).
fn prepare_files(dir: &PathBuf) {
    let skins = dir.join("skins");
    let _ = std::fs::create_dir_all(&skins);
    let builtin: [(&str, &str); 3] = [
        ("pill-clock", include_str!("../skins/pill-clock.json")),
        ("analog-minimal", include_str!("../skins/analog-minimal.json")),
        ("big-time", include_str!("../skins/big-time.json")),
    ];
    for (name, content) in builtin {
        let p = skins.join(format!("{name}.json"));
        if !p.exists() {
            let _ = std::fs::write(&p, content);
        }
    }
    let cfg = dir.join("widgets.json");
    if !cfg.exists() {
        let _ = std::fs::write(
            &cfg,
            "{\n  \"widgets\": [\n    { \"skin\": \"pill-clock\", \"anchor\": \"tc\", \"dx\": 0, \"dy\": 28, \"scale\": 1.0 }\n  ]\n}\n",
        );
    }
}

fn load_cfg(dir: &PathBuf) -> Cfg {
    let parsed = std::fs::read_to_string(dir.join("widgets.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Cfg>(&s).ok());
    match parsed {
        Some(c) if !c.widgets.is_empty() => c,
        _ => Cfg {
            widgets: vec![Item {
                skin: "pill-clock".to_string(),
                anchor: "tc".to_string(),
                dx: 0,
                dy: 28,
                scale: 1.0,
            }],
        },
    }
}

unsafe fn primary_work_rect() -> RECT {
    let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(mon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1040 }
    }
}

/// Anchor: `tl tc tr cl c cr bl bc br`. `mx`, `my` là lề (pixel vật lý) tính từ mép tương ứng.
fn anchor_pos(r: RECT, w: i32, h: i32, anchor: &str, mx: i32, my: i32) -> (i32, i32) {
    let a = anchor.to_ascii_lowercase();
    let v = if a.starts_with('t') { 0 } else if a.starts_with('b') { 2 } else { 1 };
    let hz = if a.ends_with('l') { 0 } else if a.ends_with('r') { 2 } else { 1 };
    let (mw, mh) = (r.right - r.left, r.bottom - r.top);
    let x = match hz {
        0 => r.left + mx,
        2 => r.right - w - mx,
        _ => r.left + (mw - w) / 2 + mx,
    };
    let y = match v {
        0 => r.top + my,
        2 => r.bottom - h - my,
        _ => r.top + (mh - h) / 2 + my,
    };
    (x, y)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(-1),  // HTTRANSPARENT: chuột xuyên qua
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            on_timer(wp.0);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            on_display_change();
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn register_class() {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: hinst.into(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);
}

unsafe fn create_window(w: i32, h: i32, x: i32, y: i32, top: bool) -> Result<HWND, String> {
    let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
    let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
    if top {
        ex |= WS_EX_TOPMOST;
    }
    CreateWindowExW(
        ex,
        CLASS,
        w!("Sky Wallpaper Widget"),
        WS_POPUP,
        x,
        y,
        w,
        h,
        None,
        None,
        Some(hinst.into()),
        None,
    )
    .map_err(|e| format!("CreateWindowExW: {e}"))
}

unsafe fn build_widget(dir: &PathBuf, it: &Item, dpi: f32, rect: RECT, top: bool) -> Result<Widget, String> {
    if !it.skin.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("tên skin không hợp lệ".to_string());
    }
    let path = dir.join("skins").join(format!("{}.json", it.skin));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let skin: Skin = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("JSON skin: {e}"))?;
    let ds = dpi * it.scale.clamp(0.25, 4.0);
    let w = ((skin.w * ds).ceil() as i32).clamp(16, 4096);
    let h = ((skin.h * ds).ceil() as i32).clamp(16, 4096);
    let (mx, my) = ((it.dx as f32 * dpi) as i32, (it.dy as f32 * dpi) as i32);
    let (x, y) = anchor_pos(rect, w, h, &it.anchor, mx, my);
    let hwnd = create_window(w, h, x, y, top)?;
    let interval_ms = skin.effective_interval_ms();
    let uses_sys = skin.uses_sys_stats();
    Ok(Widget {
        hwnd,
        skin,
        ds,
        x,
        y,
        w,
        h,
        interval_ms,
        uses_sys,
        last_key: u64::MAX,
        last_draw: Instant::now() - Duration::from_secs(3600),
        anchor: it.anchor.clone(),
        mx,
        my,
    })
}

// ---------------- Z-order: ngay trên cửa sổ desktop ----------------

unsafe extern "system" fn enum_holder(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = &mut *(lparam.0 as *mut Option<HWND>);
    if FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None).is_ok() {
        *out = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

/// Cửa sổ top-level chứa icon desktop: Progman (Win11 24H2+) hoặc WorkerW (Win10 / Win11 cũ).
unsafe fn desktop_host() -> Option<HWND> {
    let progman = FindWindowW(w!("Progman"), None).ok()?;
    if FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).is_ok() {
        return Some(progman);
    }
    let mut holder: Option<HWND> = None;
    let _ = EnumWindows(Some(enum_holder), LPARAM(&mut holder as *mut Option<HWND> as isize));
    holder.or(Some(progman))
}

unsafe fn place_above_desktop(ours: &[HWND], top_mode: bool) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if top_mode {
        for &h in ours {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
        return;
    }
    let Some(host) = desktop_host() else { return };
    let mut prev = GetWindow(host, GW_HWNDPREV).ok();
    while let Some(p) = prev {
        if ours.contains(&p) {
            prev = GetWindow(p, GW_HWNDPREV).ok();
        } else {
            break;
        }
    }
    let after = match prev {
        Some(p) if (GetWindowLongPtrW(p, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) == 0 => p,
        _ => HWND_NOTOPMOST,
    };
    for &h in ours {
        let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, flags);
    }
}

unsafe fn place_all(app: &App) {
    let ours: Vec<HWND> = app.widgets.iter().map(|w| w.hwnd).collect();
    place_above_desktop(&ours, app.top_mode);
}

// ---------------- Timer và trạng thái player ----------------

unsafe fn arm_clock(owner: HWND, fast_ms: Option<u32>) {
    let ms = match fast_ms {
        Some(interval) if interval != 1000 => interval.clamp(500, 60_000),
        Some(_) => {
            let t = GetLocalTime();
            (1000 - t.wMilliseconds as u32) + 20
        }
        None => {
            let t = GetLocalTime();
            (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 20
        }
    };
    let _ = SetTimer(Some(owner), TIMER_CLOCK, ms, None);
}

fn poll_hard_pause() -> bool {
    match client::send(&IpcCommand::GetStatus, Duration::from_millis(250)) {
        Ok(IpcResponse::Status(s)) => matches!(s.state, PlayerState::HardPause(_)),
        _ => false,
    }
}

unsafe fn on_timer(id: usize) {
    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(app) = guard.as_mut() else { return };
        match id {
            TIMER_CLOCK => {
                if app.hard_paused {
                    return;
                }
                let clk = now();
                let sys = if app.any_sys() { app.sampler.sample() } else { app.sampler.last };
                let dir = app.dir.clone();
                let mut drew_any = false;
                for w in app.widgets.iter_mut() {
                    let due = if w.interval_ms == 0 {
                        clk_key(&clk, false) != w.last_key
                    } else if w.uses_sys || w.interval_ms != 1000 {
                        w.last_draw.elapsed() >= Duration::from_millis(w.interval_ms.saturating_sub(30) as u64)
                    } else {
                        clk_key(&clk, true) != w.last_key
                    };
                    if due {
                        w.redraw(&dir, &clk, &sys);
                        drew_any = true;
                    }
                }
                if drew_any && app.last_trim.elapsed() >= Duration::from_secs(30) {
                    trim_working_set();
                    app.last_trim = Instant::now();
                }
                arm_clock(app.owner(), app.min_fast_interval());
            }
            TIMER_STATUS => {
                let hp = poll_hard_pause();
                let was = app.hard_paused;
                app.hard_paused = hp;
                if hp && !was {
                    let _ = KillTimer(Some(app.owner()), TIMER_CLOCK);
                    trim_working_set();
                    app.last_trim = Instant::now();
                }
                if was && !hp {
                    let clk = now();
                    let sys = if app.any_sys() { app.sampler.sample() } else { app.sampler.last };
                    let dir = app.dir.clone();
                    for w in app.widgets.iter_mut() {
                        w.redraw(&dir, &clk, &sys);
                    }
                    arm_clock(app.owner(), app.min_fast_interval());
                }
                if !hp {
                    place_all(app);
                }
            }
            _ => {}
        }
    });
}

unsafe fn on_display_change() {
    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(app) = guard.as_mut() else { return };
        let rect = primary_work_rect();
        let clk = now();
        let sys = if app.any_sys() { app.sampler.sample() } else { app.sampler.last };
        let dir = app.dir.clone();
        for w in app.widgets.iter_mut() {
            let (x, y) = anchor_pos(rect, w.w, w.h, &w.anchor, w.mx, w.my);
            w.x = x;
            w.y = y;
            w.redraw(&dir, &clk, &sys);
        }
        place_all(app);
    });
}

fn main() {
    // --init: Studio gọi khi mở tab Widget lần đầu để tạo skin mẫu và widgets.json rồi thoát ngay.
    if std::env::args().any(|a| a == "--init") {
        let dir = rwp_common::paths::data_dir().join("widgets");
        prepare_files(&dir);
        return;
    }
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\RustWallpaperWidget_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        run();
    }
}

unsafe fn run() {
    let top_mode = std::env::args().any(|a| a == "--top");
    let dir = rwp_common::paths::data_dir().join("widgets");
    prepare_files(&dir);
    let cfg = load_cfg(&dir);
    register_class();
    let dpi = GetDpiForSystem().max(96) as f32 / 96.0;
    let rect = primary_work_rect();

    let mut widgets: Vec<Widget> = Vec::new();
    for it in cfg.widgets.iter().take(10) {
        match build_widget(&dir, it, dpi, rect, top_mode) {
            Ok(w) => widgets.push(w),
            Err(e) => log(&dir, &format!("Bỏ qua widget '{}': {e}", it.skin)),
        }
    }
    if widgets.is_empty() {
        log(&dir, "Không có widget hợp lệ nào, thoát.");
        return;
    }

    let mut sampler = SysSampler::new();
    let clk = now();
    let sys = sampler.sample();
    for w in widgets.iter_mut() {
        w.redraw(&dir, &clk, &sys);
        let _ = ShowWindow(w.hwnd, SW_SHOWNOACTIVATE);
    }
    trim_working_set();

    let app = App {
        dir,
        widgets,
        sampler,
        hard_paused: false,
        top_mode,
        last_trim: Instant::now(),
    };
    place_all(&app);
    let owner = app.owner();
    let fast_ms = app.min_fast_interval();
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    arm_clock(owner, fast_ms);
    let _ = SetTimer(Some(owner), TIMER_STATUS, 3000, None);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
