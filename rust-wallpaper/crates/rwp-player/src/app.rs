//! Trạng thái và vòng đời của daemon: Playing / Hard Pause / Manual Pause / Idle.

use crate::cpu::call;
use crate::desktop::{self, Target};
use crate::gfx::{Gfx, GfxError};
use crate::measure::{self, Mem, Metrics};
use crate::pacing;
use crate::reader::FrameReader;
use crate::scene::SceneGfx;
use crate::util::{log, ms_to_qpc, qpc_freq, qpc_now, qpc_to_100ns};
use crate::video::{Video, VideoGfx};
use crate::{tray, watch};
use rwp_common::v2::{self, Kind};
use rwp_common::{AppSettings, IpcCommand, IpcResponse, PlayerState, StatusInfo};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::ProcessStatus::{EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Memory::{GetProcessHeap, HeapCompact, SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, GetCurrentProcess, GetCurrentProcessId, ProcessPowerThrottling,
    SetProcessInformation, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_IPC: u32 = WM_APP + 1;
pub const WM_TRAY: u32 = WM_APP + 2;
/// Id của hai phím tắt đổi hình nền (đăng ký với cửa sổ chính).
const HK_NEXT: i32 = 0x5257;
const HK_PREV: i32 = 0x5258;

pub static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Sự kiện từ WndProc, được xử lý NGOÀI WndProc (tránh gọi lồng nhau).
pub enum Event {
    TrayDoubleClick,
    TrayMenu(POINT),
    TaskbarCreated,
    DisplayChanged,
    /// Có thay đổi foreground / cửa sổ / nguồn điện: kiểm tra lại trạng thái pause ngay.
    Recheck,
    /// Đã bấm một phím tắt đổi hình nền (id `HK_NEXT` hoặc `HK_PREV`).
    Hotkey(i32),
}

/// Tín hiệu từ WinEvent hook (pause tức thì theo sự kiện, không chờ poll 400 ms).
pub fn request_recheck() {
    push_event(Event::Recheck);
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static HAS_EVENTS: AtomicBool = AtomicBool::new(false);

fn push_event(e: Event) {
    if let Ok(mut v) = EVENTS.lock() {
        v.push(e);
        HAS_EVENTS.store(true, Ordering::Release);
    }
}

pub unsafe extern "system" fn main_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match (lparam.0 as u32) & 0xFFFF {
                WM_LBUTTONDBLCLK => push_event(Event::TrayDoubleClick),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    push_event(Event::TrayMenu(pt));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            push_event(Event::DisplayChanged);
            LRESULT(0)
        }
        WM_HOTKEY => {
            push_event(Event::Hotkey(wparam.0 as i32));
            LRESULT(0)
        }
        // Cắm/rút sạc hoặc chuẩn bị ngủ: kiểm tra lại pause ngay (không đợi poll 400 ms).
        WM_POWERBROADCAST => {
            push_event(Event::Recheck);
            LRESULT(1)
        }
        WM_APP_IPC => LRESULT(0),
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            push_event(Event::TaskbarCreated);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[repr(C)]
#[derive(Default)]
struct PmcEx2 {
    cb: u32,
    page_fault_count: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_usage: usize,
    private_working_set: usize,
    shared_commit: u64,
}

/// Bộ nhớ của tiến trình: Private Working Set (cột "Bộ nhớ" của Task Manager),
/// Working Set tổng, và Commit (PrivateUsage).
pub fn memory_counters() -> Mem {
    unsafe {
        let mut c = PmcEx2 { cb: std::mem::size_of::<PmcEx2>() as u32, ..Default::default() };
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut PmcEx2 as *mut PROCESS_MEMORY_COUNTERS, c.cb).is_ok()
            && c.private_working_set != 0
        {
            return Mem {
                private_ws: c.private_working_set as u64,
                working_set: c.working_set as u64,
                commit: c.private_usage as u64,
            };
        }
        let mut p = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb).is_ok() {
            return Mem {
                private_ws: p.WorkingSetSize as u64,
                working_set: p.WorkingSetSize as u64,
                commit: p.PagefileUsage as u64,
            };
        }
        Mem { private_ws: 0, working_set: 0, commit: 0 }
    }
}

/// Private Working Set của tiến trình (giá trị Task Manager hiển thị ở cột "Bộ nhớ").
pub fn private_working_set() -> u64 {
    memory_counters().private_ws
}

/// Bật/tắt Efficiency mode (EcoQoS) của Windows để giữ RAM/điện năng thấp khi chạy nền.
/// Tự tắt khi đang phát ở 120 FPS để không bị đẩy sang E-core gây hụt khung hình.
pub fn set_efficiency_mode(on: bool) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// Thu nhỏ Working Set về mức tối thiểu và gộp/trả lại trang heap rảnh cho OS.
pub fn trim_memory() {
    if measure::options().no_trim {
        return; // chế độ đo bộ nhớ thật: không để trim che số liệu
    }
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, windows::Win32::System::Memory::HEAP_FLAGS(0));
        }
        let p = GetCurrentProcess();
        let _ = EmptyWorkingSet(p);
        let _ = SetProcessWorkingSetSizeEx(p, usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0));
    }
}

/// Mức RAM mục tiêu (Private Working Set): siết chặt ở 4 MB để luôn giữ dưới 5 MB RAM thật.
const SOFT_RAM_CAP: u64 = 4 * 1024 * 1024;

/// Thông tin của hình nền đang nạp, dùng chung cho BC1 (v1) và H.264 (v2).
#[derive(Clone, Copy)]
struct Info {
    fps: u32,
    frame_count: u32,
    codec: &'static str,
}

pub struct App {
    pub main_hwnd: HWND,
    pub timer: HANDLE,
    pub quit: bool,
    icon: HICON,
    settings: AppSettings,
    wallpaper: Option<PathBuf>,
    reader: Option<FrameReader>,
    /// Hình nền v2 (H.264): nguồn khung + trạng thái giải mã, và phần GPU tương ứng.
    video: Option<Video>,
    vgfx: Option<VideoGfx>,
    /// Hình nền v4 (`.rwps`): scene GPU BC1/BC3 + shader DXBC biên dịch sẵn.
    scene: Option<SceneGfx>,
    /// Scene độc lập cho từng màn hình phụ khi `settings.display_wallpapers` có nhiều màn.
    extra_scenes: Vec<SceneGfx>,
    scene_trimmed: bool,
    info: Option<Info>,
    windows: Vec<HWND>,
    gfx: Option<Gfx>,
    state: PlayerState,
    manual_pause: bool,
    /// Playhead tất định: vị trí phát + mốc neo, không cộng dồn theo lúc timer kêu.
    playhead: pacing::Playhead,
    last_frame: Option<u32>,
    /// Đã thu gọn RAM ngay sau khi phát xong vòng đầu tiên của hình nền hiện tại chưa.
    first_loop_trimmed: bool,
    /// Thời điểm QPC của lần tick kế tiếp.
    next_deadline: i64,
    next_watch: i64,
    next_trim: i64,
    retry_at: i64,
    last_error: Option<String>,
    /// Số lần liên tiếp không bắt đầu phát được.
    failures: u32,
    use_dcomp: bool,
    own_pid: u32,
    metrics: Option<Metrics>,
    /// WinEvent hook (foreground/minimize/move-size) — gỡ tự động khi App bị hủy.
    _hooks: watch::Hooks,
}

fn dcomp_disabled() -> bool {
    std::env::args().any(|a| a == "--no-dcomp")
        || std::env::var_os("RWP_NO_DCOMP").is_some()
        || rwp_common::paths::data_dir().join("no-dcomp").exists()
}

impl App {
    pub fn new(main_hwnd: HWND, icon: HICON) -> App {
        // Timer độ phân giải cao; nếu hệ thống từ chối thì dùng timer thường (trước đây
        // thất bại sẽ cho handle rỗng và vòng lặp không bao giờ được đánh thức).
        let (timer, high_res) = unsafe {
            match CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x1F0003) {
                Ok(h) => (h, true),
                Err(_) => (CreateWaitableTimerExW(None, None, 0, 0x1F0003).unwrap_or_default(), false),
            }
        };
        let opts = measure::options();
        if opts.measure || !high_res {
            log(&format!(
                "Timer: {} | tùy chọn: {opts:?}",
                if high_res { "độ phân giải cao" } else { "thường (KHÔNG có độ phân giải cao)" }
            ));
        }
        let now = qpc_now();
        let use_dcomp = !dcomp_disabled();
        if !use_dcomp {
            log("Chế độ swapchain HWND (đã tắt DirectComposition)");
        }
        App {
            main_hwnd,
            timer,
            quit: false,
            icon,
            settings: AppSettings::load(),
            wallpaper: None,
            reader: None,
            video: None,
            vgfx: None,
            scene: None,
            extra_scenes: Vec::new(),
            scene_trimmed: false,
            info: None,
            windows: Vec::new(),
            gfx: None,
            state: PlayerState::Idle,
            manual_pause: false,
            playhead: pacing::Playhead::new(now),
            last_frame: None,
            first_loop_trimmed: false,
            next_deadline: now,
            next_watch: now,
            next_trim: now + ms_to_qpc(30_000),
            retry_at: 0,
            last_error: None,
            failures: 0,
            use_dcomp,
            own_pid: unsafe { GetCurrentProcessId() },
            metrics: opts.measure.then(|| {
                let mut m = Metrics::new(now);
                m.prime();
                m
            }),
            _hooks: watch::Hooks::install(),
        }
    }

    /// Nạp hình nền đã lưu trong settings.json (khi khởi động).
    pub fn startup_load(&mut self) {
        self.register_hotkeys();
        if let Some(p) = self.settings.current_wallpaper.clone() {
            if let Err(e) = self.load_wallpaper(Path::new(&p)) {
                log(&format!("Không nạp được hình nền đã lưu: {e}"));
            }
        }
        self.rearm();
        set_efficiency_mode(self.state != PlayerState::Playing || self.settings.fps <= 60);
        trim_memory();
    }

    // ---------------------------------------------------------------- trạng thái

    fn desired_state(&self) -> PlayerState {
        if self.wallpaper.is_none() {
            PlayerState::Idle
        } else if self.manual_pause {
            PlayerState::ManualPause
        } else if let Some(r) = watch::decide(&self.settings, self.own_pid, desktop::primary_monitor()) {
            PlayerState::HardPause(r)
        } else {
            PlayerState::Playing
        }
    }

    /// Đưa trạng thái thực về trạng thái mong muốn.
    fn sync_state(&mut self) {
        let want = self.desired_state();
        let now = qpc_now();
        match want {
            PlayerState::Playing => {
                if self.state == PlayerState::Playing && self.has_surface() {
                    return;
                }
                if self.has_surface() {
                    self.state = PlayerState::Playing;
                    self.last_error = None;
                    log("Trạng thái: tiếp tục phát (khung kế tiếp, không lặp/nhảy khung)");
                    set_efficiency_mode(self.settings.fps <= 60);
                    self.resume_clock(now);
                    return;
                }
                if now < self.retry_at {
                    return;
                }
                match self.start_playing() {
                    Ok(()) => {
                        self.state = PlayerState::Playing;
                        self.last_error = None;
                        self.failures = 0;
                        log("Trạng thái: đang phát");
                        set_efficiency_mode(self.settings.fps <= 60);
                        self.trim_gpu();
                        trim_memory();
                    }
                    Err(e) => {
                        // Chỉ ghi khi lỗi đổi, tránh spam log mỗi 3 giây.
                        if self.last_error.as_deref() != Some(e.as_str()) {
                            log(&format!("Không bắt đầu phát được: {e} (thử lại mỗi 3 giây, tối đa 10 lần)"));
                        }
                        self.last_error = Some(e);
                        self.stop_surface();
                        self.state = PlayerState::Idle;
                        // Lỗi kéo dài (driver/GPU): thôi thử, chờ người dùng áp dụng lại hoặc màn hình đổi.
                        self.failures += 1;
                        self.retry_at = if self.failures >= 10 { i64::MAX } else { now + ms_to_qpc(3000) };
                        if self.failures == 10 {
                            log("Dừng thử lại sau 10 lần không phát được");
                        }
                    }
                }
            }
            other => {
                if other == self.state {
                    return;
                }
                if other == PlayerState::Idle {
                    self.stop_surface();
                    log(&format!("Trạng thái: {other:?} (đã nhả GPU + file handle)"));
                } else {
                    // Sắp rời trạng thái Playing (HardPause / ManualPause): đóng băng playhead
                    // đúng tại ranh giới đầu khung `shown + 1` — khi tiếp tục sẽ phát tiếp đúng
                    // khung đó, không lặp lại khung đang giữ và không nhảy khung.
                    if self.state == PlayerState::Playing {
                        if let Some(info) = self.info {
                            let shown = self.last_frame.unwrap_or_else(|| self.frame_index(now));
                            self.playhead.freeze_after(shown, info.frame_count);
                        }
                    }
                    // Giữ nguyên khung hình hiện tại trên desktop,
                    // dừng vòng vẽ để CPU về ~0% và tiếp tục ngay khi hết tạm dừng.
                    log(&format!("Trạng thái: {other:?} (giữ khung hình hiện tại)"));
                }
                self.state = other;
                set_efficiency_mode(true);
                self.trim_gpu();
                trim_memory();
            }
        }
        self.reset_clock();
    }

    /// Neo lại playhead tại `now` (không đổi vị trí) và hẹn lần tick kế tiếp:
    /// đang phát → đúng khe hiển thị kế tiếp; đang dừng → 400 ms/lần để theo dõi trạng thái.
    fn reset_clock(&mut self) {
        let now = qpc_now();
        self.playhead.reanchor(now);
        self.next_deadline = self.next_deadline_after(now);
        self.rearm_at(now);
    }

    /// Tiếp tục phát: playhead đang đứng đúng ở ranh giới khung kế tiếp; đánh thức vòng lặp
    /// ngay lập tức để hiện khung đó rồi mới chạy theo khe 1/fps.
    fn resume_clock(&mut self, now: i64) {
        self.playhead.reanchor(now);
        self.next_deadline = now;
        self.rearm_at(now);
    }

    /// FPS hiển thị thực tế (không vượt quá FPS của file).
    fn play_fps(&self) -> u32 {
        let file = self.info.map(|i| i.fps).unwrap_or(1).max(1);
        self.settings.fps.min(file).max(1)
    }

    fn next_deadline_after(&self, now: i64) -> i64 {
        match (self.state, self.info) {
            (PlayerState::Playing, Some(i)) => {
                self.playhead.next_tick(now, qpc_freq(), i.fps, self.play_fps())
            }
            _ => now + ms_to_qpc(400),
        }
    }

    /// Nhả toàn bộ tài nguyên GPU + file handle và ẩn các cửa sổ nền.
    fn stop_surface(&mut self) {
        for &w in &self.windows {
            unsafe {
                let _ = ShowWindow(w, SW_HIDE);
            }
        }
        self.gfx = None; // hủy swapchain, texture, device, DirectComposition
        self.vgfx = None; // v2: hủy decode swapchain, decoder, texture NV12, device
        self.scene = None; // v4: hủy scene textures, shader, DComp
        self.extra_scenes.clear();
        self.scene_trimmed = false;
        self.reader = None; // đóng handle file + giải phóng vùng đệm 4 KB-aligned
        self.video = None; // v2: đóng file + bộ đệm đọc + trạng thái giải mã
        self.last_frame = None;
        self.first_loop_trimmed = false;
        if let Some(m) = self.metrics.as_mut() {
            m.forget_position();
        }
    }

    fn trim_gpu(&self) {
        if let Some(g) = &self.gfx {
            g.trim();
        }
        if let Some(v) = &self.vgfx {
            v.trim();
        }
        if let Some(s) = &self.scene {
            s.trim();
        }
        for s in &self.extra_scenes {
            s.trim();
        }
    }

    fn has_surface(&self) -> bool {
        self.gfx.is_some() || self.vgfx.is_some() || self.scene.is_some() || !self.extra_scenes.is_empty()
    }

    /// Hủy phần GPU nhưng giữ hình nền (mất thiết bị, đổi màn hình).
    fn drop_gfx(&mut self) {
        for &w in &self.windows {
            unsafe {
                let _ = ShowWindow(w, SW_HIDE);
            }
        }
        self.gfx = None;
        self.vgfx = None;
        self.scene = None;
        self.extra_scenes.clear();
        self.scene_trimmed = false;
        self.video = None; // trạng thái giải mã gắn với decoder cũ nên phải bỏ; nạp lại khi bắt đầu phát
        self.first_loop_trimmed = false;
    }

    fn ensure_windows(&mut self, all: bool) -> Result<(Vec<(HWND, u32, u32)>, desktop::Layout), String> {
        let all_mons = desktop::all_monitors();
        let monitors = if all || !self.settings.display_wallpapers.is_empty() {
            all_mons
        } else if self.settings.target_display >= 0 {
            let idx = self.settings.target_display as usize;
            if let Some(m) = all_mons.get(idx).copied() {
                vec![m]
            } else {
                vec![all_mons[0]]
            }
        } else {
            all_mons
        };
        // Giữ lại các cửa sổ còn hợp lệ; hủy cửa sổ thừa khi rút màn hình hoặc tắt đồng bộ.
        self.windows.retain(|h| unsafe { IsWindow(Some(*h)).as_bool() });
        while self.windows.len() > monitors.len() {
            if let Some(h) = self.windows.pop() {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
        while self.windows.len() < monitors.len() {
            let m = monitors[self.windows.len()];
            let (w, h) = (m.rect.right - m.rect.left, m.rect.bottom - m.rect.top);
            let hwnd = desktop::create_window(w, h)?;
            self.windows.push(hwnd);
        }
        let target: Target = desktop::find_target()?;
        let mut out = Vec::with_capacity(monitors.len());
        for (&hwnd, m) in self.windows.iter().zip(monitors.iter()) {
            desktop::attach(hwnd, &target, m.rect)?;
            let w = (m.rect.right - m.rect.left).max(1) as u32;
            let h = (m.rect.bottom - m.rect.top).max(1) as u32;
            out.push((hwnd, w, h));
        }
        Ok((out, target.layout))
    }

    fn ensure_window(&mut self) -> Result<(HWND, i32, i32, desktop::Layout), String> {
        let (wins, layout) = self.ensure_windows(false)?;
        let (hwnd, w, h) = wins[0];
        Ok((hwnd, w as i32, h as i32, layout))
    }

    fn start_playing(&mut self) -> Result<(), String> {
        let path = self.wallpaper.clone().ok_or("chưa có hình nền")?;
        match v2::detect(&path).map_err(|e| e.to_string())? {
            Kind::V2H264 | Kind::V3Hevc => return self.start_playing_v2(&path),
            Kind::V4Rwps => return self.start_playing_rwps(&path),
            Kind::V1Bc1 => {}
        }
        if self.reader.is_none() {
            self.reader = Some(FrameReader::open(&path)?);
        }
        let header = self.reader.as_ref().unwrap().header;
        let (hwnd, w, h, layout) = self.ensure_window()?;
        let gfx = Gfx::new(hwnd, w as u32, h as u32, header.width, header.height, self.use_dcomp)?;
        log(&format!("Bề mặt sẵn sàng: kiểu desktop {layout:?}, {}", gfx.description));
        self.gfx = Some(gfx);
        self.last_frame = None;
        self.first_loop_trimmed = false;
        // Bắt đầu phát (chưa có bề mặt) luôn từ khung 0 tại thời điểm này: playhead có thể
        // đã trôi từ lúc nạp file (vd. đang HardPause vì Studio maximized / app fullscreen),
        // lấy frame_index(now) sẽ ra khung giữa video và buộc decoder giải mã bù hàng nghìn
        // khung → màn hình đứng (lỗi "áp dụng nhưng không lên màn" của bản 1.2.5).
        let now = qpc_now();
        self.playhead.reset(now);
        let idx = self.frame_index(now);
        self.render_current(idx).map_err(|e| match e {
            GfxError::DeviceLost => "thiết bị đồ họa bị mất".to_string(),
            GfxError::Other(s) => s,
        })?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        Ok(())
    }

    fn start_playing_rwps(&mut self, path: &Path) -> Result<(), String> {
        if !self.use_dcomp {
            return Err("scene .rwps cần DirectComposition (đang tắt bằng --no-dcomp)".into());
        }
        if !self.settings.display_wallpapers.is_empty() {
            // Chế độ hình nền độc lập từng màn hình: mỗi màn giữ nguyên hình nền của riêng nó!
            let (targets, layout) = self.ensure_windows(true)?;
            let mut created: Vec<SceneGfx> = Vec::new();
            for (i, target) in targets.iter().enumerate() {
                // When Windows is mirrored/single-monitor (`targets.len() == 1`), show the wallpaper
                // the user just applied to `target_display` instead of snapping back to slot 0.
                let slot = if targets.len() == 1 && self.settings.target_display >= 0 {
                    self.settings.target_display as u32
                } else {
                    i as u32
                };
                let mon_path = self
                    .settings
                    .display_wallpapers
                    .get(&slot)
                    .or_else(|| self.settings.display_wallpapers.get(&(i as u32)))
                    .map(PathBuf::from)
                    .filter(|p| p.is_file());
                let Some(mp) = mon_path else {
                    continue;
                };
                if rwp_common::v2::detect(&mp).ok() != Some(rwp_common::v2::Kind::V4Rwps) {
                    continue;
                }
                let mut sc = SceneGfx::new(&mp, &[*target])?;
                sc.render().map_err(|e| match e {
                    GfxError::DeviceLost => "thiết bị đồ họa bị mất".to_string(),
                    GfxError::Other(s) => s,
                })?;
                log(&format!("Màn hình {i}: sẵn sàng ({layout:?}), {}", sc.description));
                sc.trim();
                unsafe {
                    let _ = ShowWindow(target.0, SW_SHOWNA);
                }
                created.push(sc);
            }
            if !created.is_empty() {
                let primary = created.remove(0);
                self.scene = Some(primary);
                self.extra_scenes = created;
                self.scene_trimmed = false;
                self.last_frame = Some(0);
                self.playhead.reset(qpc_now());
                return Ok(());
            }
        }
        let (targets, layout) = self.ensure_windows(self.settings.sync_all_monitors)?;
        let mut sc = SceneGfx::new(path, &targets)?;
        sc.render().map_err(|e| match e {
            GfxError::DeviceLost => "thiết bị đồ họa bị mất".to_string(),
            GfxError::Other(s) => s,
        })?;
        log(&format!(
            "Bề mặt sẵn sàng: kiểu desktop {layout:?}, {} màn hình, {}",
            targets.len(),
            sc.description
        ));
        sc.trim();
        self.scene = Some(sc);
        self.extra_scenes.clear();
        self.scene_trimmed = false;
        self.last_frame = Some(0);
        let now = qpc_now();
        self.playhead.reset(now);
        for (hwnd, _, _) in targets {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
        }
        Ok(())
    }

    fn start_playing_v2(&mut self, path: &Path) -> Result<(), String> {
        if !self.use_dcomp {
            return Err("hình nền H.264 cần DirectComposition (đang tắt bằng --no-dcomp)".into());
        }
        if self.video.is_none() {
            self.video = Some(Video::open(path)?);
        }
        let (vw, vh, cw, ch, is_hevc) = {
            let v = self.video.as_ref().unwrap();
            (v.width, v.height, v.coded_w, v.coded_h, v.is_hevc())
        };
        let (targets, layout) = self.ensure_windows(self.settings.sync_all_monitors)?;
        let mut vg = VideoGfx::new(cw, ch, is_hevc)?;
        // Đúng thứ tự đã kiểm chứng ở rwp-dxvatest: giải mã khung đầu, rồi mới tạo swapchain và hiện.
        // Luôn bắt đầu từ khung 0 (playhead neo lại tại đây), không lấy khung trôi từ lúc nạp file.
        let now = qpc_now();
        self.playhead.reset(now);
        let idx = self.frame_index(now);
        let surface = vg.advance(self.video.as_mut().unwrap(), idx)?;
        vg.bind_many_opts(&targets, vw, vh, &self.settings.video_fit, &self.settings.video_orientation)?;
        log(&format!(
            "Bề mặt sẵn sàng: kiểu desktop {layout:?}, {} màn hình, {}",
            targets.len(),
            vg.description
        ));
        match vg.present(surface) {
            Ok(_) => {}
            Err(GfxError::DeviceLost) => return Err("thiết bị đồ họa bị mất".into()),
            Err(GfxError::Other(s)) => return Err(s),
        }
        self.video.as_mut().unwrap().mark_shown(surface);
        self.vgfx = Some(vg);
        self.last_frame = Some(idx);
        for (hwnd, _, _) in targets {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
        }
        Ok(())
    }

    fn frame_index(&self, now: i64) -> u32 {
        let i = self.info.unwrap_or(Info { fps: 1, frame_count: 0, codec: "" });
        self.playhead.frame_index(now, qpc_freq(), i.fps, i.frame_count)
    }

    /// Giải mã (nếu cần) và hiện khung `idx` của hình nền v2.
    fn render_v2(&mut self, idx: u32) -> Result<(), GfxError> {
        let play_fps = self.settings.fps;
        let (Some(video), Some(vg)) = (self.video.as_mut(), self.vgfx.as_mut()) else {
            return Err(GfxError::Other("chưa khởi tạo".into()));
        };
        let (frame_count, file_fps) = (video.frame_count, video.fps);
        let t0 = qpc_now();
        let stamp = measure::stamp();
        let surface = vg.advance(video, idx).map_err(GfxError::Other)?;
        measure::record(call::ADVANCE, stamp);
        let t1 = qpc_now();
        let timing = vg.present(surface)?;
        video.mark_shown(surface);
        let wrapped = self.last_frame.is_some_and(|prev| idx < prev);
        self.last_frame = Some(idx);
        if !self.first_loop_trimmed && wrapped {
            self.first_loop_trimmed = true;
            trim_memory();
        }
        if let Some(m) = self.metrics.as_mut() {
            let step = (file_fps / play_fps.min(file_fps).max(1)).max(1);
            m.frame(idx, frame_count, step, t1 - t0, timing.submit, timing.present);
        }
        Ok(())
    }

    fn render_current(&mut self, idx: u32) -> Result<(), GfxError> {
        if self.vgfx.is_some() {
            return self.render_v2(idx);
        }
        let play_fps = self.settings.fps;
        let (Some(reader), Some(gfx)) = (self.reader.as_mut(), self.gfx.as_ref()) else {
            return Err(GfxError::Other("chưa khởi tạo".into()));
        };
        let (frame_count, file_fps) = (reader.header.frame_count, reader.header.fps);
        let t0 = qpc_now();
        let ptr: *const c_void = reader.read_frame(idx).map_err(GfxError::Other)?;
        let t1 = qpc_now();
        let timing = gfx.upload_and_present(ptr)?;
        let wrapped = self.last_frame.is_some_and(|prev| idx < prev);
        self.last_frame = Some(idx);
        if !self.first_loop_trimmed && wrapped {
            self.first_loop_trimmed = true;
            trim_memory();
        }
        if let Some(m) = self.metrics.as_mut() {
            let step = (file_fps / play_fps.min(file_fps).max(1)).max(1);
            m.frame(idx, frame_count, step, t1 - t0, timing.submit, timing.present);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- vòng lặp

    fn interval_qpc(&self) -> i64 {
        match (self.state, self.info) {
            (PlayerState::Playing, Some(r)) => {
                let fps = self.settings.fps.min(r.fps).max(1) as i64;
                qpc_freq() / fps
            }
            _ => ms_to_qpc(400),
        }
    }

    /// Đặt lại waitable timer tới `next_deadline`.
    fn rearm(&mut self) {
        self.rearm_at(qpc_now());
    }

    fn rearm_at(&mut self, now: i64) {
        if self.next_deadline <= now && measure::options().old_pacing {
            self.next_deadline = now + self.interval_qpc(); // cách cũ: cộng trọn một chu kỳ
        }
        // Mốc đã qua (cách mới): hẹn gần như tức thì, on_timer sẽ tự xếp lại vào khe kế tiếp.
        let due = -(qpc_to_100ns(self.next_deadline - now).max(1));
        unsafe {
            let _ = SetWaitableTimer(self.timer, &due, 0, None, None, false);
        }
    }

    pub fn on_timer(&mut self) {
        let now = qpc_now();
        let tick_stamp = measure::stamp();
        let old_pacing = measure::options().old_pacing;
        let interval = self.interval_qpc();
        if let Some(m) = self.metrics.as_mut() {
            m.tick((now - self.next_deadline).max(0));
        }

        if now >= self.next_watch {
            self.next_watch = now + ms_to_qpc(400);
            let t0 = qpc_now();
            self.sync_state();
            if let Some(m) = self.metrics.as_mut() {
                m.watch.add(qpc_now() - t0);
            }
        }

        if self.state == PlayerState::Playing && self.has_surface() {
            if let Some(sc) = self.scene.as_mut() {
                let mut err_opt: Option<GfxError> = sc.render().err();
                if err_opt.is_none() {
                    for ex in self.extra_scenes.iter_mut() {
                        if let Err(e) = ex.render() {
                            err_opt = Some(e);
                            break;
                        }
                    }
                }
                match err_opt {
                    None => {
                        if !self.scene_trimmed {
                            self.scene_trimmed = true;
                            sc.trim();
                            for ex in self.extra_scenes.iter() {
                                ex.trim();
                            }
                            trim_memory();
                        }
                    }
                    Some(GfxError::DeviceLost) => {
                        log("Thiết bị đồ họa bị mất/reset: khởi tạo lại scene");
                        self.drop_gfx();
                        self.state = PlayerState::Idle;
                        self.retry_at = 0;
                    }
                    Some(GfxError::Other(e)) => {
                        log(&format!("Lỗi khi vẽ scene: {e}"));
                        self.stop_surface();
                        self.state = PlayerState::Idle;
                        self.retry_at = now + ms_to_qpc(3000);
                    }
                }
            } else {
                // Khung đích tính trực tiếp từ playhead tại thời điểm `now` (làm tròn xuống):
                // timer kêu trễ bao nhiêu cũng không làm lệch/sai khung, chỉ có thể hiện trễ.
                let idx = self.frame_index(now);
                if Some(idx) == self.last_frame {
                    if let Some(m) = self.metrics.as_mut() {
                        m.same_frame();
                    }
                } else {
                    match self.render_current(idx) {
                        Ok(()) => {}
                        Err(GfxError::DeviceLost) => {
                            log("Thiết bị đồ họa bị mất/reset: khởi tạo lại");
                            self.drop_gfx();
                            self.state = PlayerState::Idle;
                            self.retry_at = 0;
                        }
                        Err(GfxError::Other(e)) => {
                            log(&format!("Lỗi khi vẽ khung: {e}"));
                            self.stop_surface();
                            self.state = PlayerState::Idle;
                            self.retry_at = now + ms_to_qpc(3000);
                        }
                    }
                }
            }
        }

        if now >= self.next_trim {
            self.next_trim = now + ms_to_qpc(10_000);
            if private_working_set() >= SOFT_RAM_CAP {
                self.trim_gpu();
                trim_memory();
            }
        }

        let after = qpc_now();
        if old_pacing {
            self.next_deadline += interval;
            if self.next_deadline <= now {
                self.next_deadline = now + interval;
            }
        } else {
            // Khe kế tiếp là ranh giới hiển thị kế tiếp tính từ playhead và mốc neo `origin`:
            // không trôi, không phụ thuộc jitter của timer, không cộng dồn sai số.
            self.next_deadline = self.next_deadline_after(after);
        }
        self.rearm_at(after);
        measure::record(call::TICK, tick_stamp);

        if self.metrics.as_ref().is_some_and(|m| m.due(after)) {
            self.report_metrics(after);
        }
        let interval_now = self.interval_qpc();
        if let Some(m) = self.metrics.as_mut() {
            m.end_tick(after - now, interval_now);
        }
    }

    fn report_metrics(&mut self, now: i64) {
        let mem = memory_counters();
        let gpu = self
            .gfx
            .as_ref()
            .and_then(|g| g.video_memory())
            .or_else(|| self.vgfx.as_ref().and_then(|g| g.video_memory()));
        let file_fps = self.info.map(|i| i.fps).unwrap_or(0);
        let play_fps = self.settings.fps.min(file_fps);
        let (state, interval) = (self.state, self.interval_qpc());
        if let Some(m) = self.metrics.as_mut() {
            m.report(now, state, play_fps, file_fps, interval, &mem, gpu);
        }
    }

    // ---------------------------------------------------------------- sự kiện & IPC

    pub fn process_events(&mut self) {
        if HAS_EVENTS.swap(false, Ordering::AcqRel) {
            let events = match EVENTS.lock() {
                Ok(mut v) => std::mem::take(&mut *v),
                Err(_) => Vec::new(),
            };
            for e in events {
                match e {
                    Event::TrayDoubleClick => launch_studio(),
                    Event::TrayMenu(pt) => {
                        let paused = self.manual_pause;
                        match tray::show_menu(self.main_hwnd, pt, paused) {
                            tray::ID_OPEN => launch_studio(),
                            tray::ID_PAUSE => {
                                self.manual_pause = !self.manual_pause;
                                self.sync_state();
                            }
                            tray::ID_EXIT => self.quit = true,
                            _ => {}
                        }
                    }
                    Event::TaskbarCreated => {
                        log("Explorer khởi động lại: gắn lại tray và cửa sổ nền");
                        tray::add(self.main_hwnd, self.icon);
                        self.destroy_window();
                        self.failures = 0;
                        self.retry_at = 0;
                        self.sync_state();
                    }
                    Event::Hotkey(id) => {
                        let dir = match id {
                            HK_NEXT => 1,
                            HK_PREV => -1,
                            _ => 0,
                        };
                        if dir != 0 {
                            // Đang có game/ứng dụng fullscreen: đổi thẳng, KHÔNG mở lớp phủ
                            // topmost (lớp phủ cướp foreground dễ làm game rớt khỏi chế độ
                            // toàn màn hình thành cửa sổ nhỏ, nền động lộ ra xung quanh).
                            if watch::foreground_fullscreen(self.own_pid) || !open_switcher(dir) {
                                self.cycle_wallpaper(dir);
                            }
                        }
                    }
                    Event::Recheck => self.sync_state(),
                    Event::DisplayChanged => {
                        log("Độ phân giải/màn hình thay đổi: khởi tạo lại bề mặt");
                        if self.has_surface() {
                            self.drop_gfx();
                            self.state = PlayerState::Idle;
                            self.failures = 0;
                            self.retry_at = 0;
                            self.sync_state();
                        }
                    }
                }
            }
        }

        if crate::ipc_server::HAS_QUEUE.swap(false, Ordering::AcqRel) {
            loop {
                let item = ipc_pop();
                let Some((cmd, tx)) = item else { break };
                let resp = self.handle_ipc(cmd);
                let _ = tx.send(resp);
                if self.quit {
                    std::thread::sleep(std::time::Duration::from_millis(150)); // để phản hồi kịp tới client
                    break;
                }
            }
        }
    }

    fn destroy_window(&mut self) {
        self.stop_surface();
        for w in self.windows.drain(..) {
            unsafe {
                let _ = DestroyWindow(w);
            }
        }
        self.state = PlayerState::Idle;
    }

    /// Đăng ký (lại) hai phím tắt theo settings. Phím sai cú pháp bị bỏ qua;
    /// phím đã bị ứng dụng khác chiếm thì chỉ ghi log, không làm daemon lỗi.
    fn register_hotkeys(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey};
        let hwnd = Some(self.main_hwnd);
        let bindings = [(HK_NEXT, self.settings.hotkey_next.clone()), (HK_PREV, self.settings.hotkey_prev.clone())];
        unsafe {
            for (id, combo) in &bindings {
                let _ = UnregisterHotKey(hwnd, *id);
                let Some((mods, vk)) = rwp_common::hotkey::parse(combo) else { continue };
                let mods = HOT_KEY_MODIFIERS(mods | rwp_common::hotkey::MOD_NOREPEAT);
                if let Err(e) = RegisterHotKey(hwnd, *id, mods, vk) {
                    log(&format!("Không đăng ký được phím tắt \"{combo}\" (có thể đã bị ứng dụng khác dùng): {e}"));
                }
            }
        }
    }

    /// Chuyển sang hình nền kế tiếp (`dir` = 1) hoặc trước đó (`dir` = -1) trong thư viện.
    /// Chạy ngay trong daemon nên dùng được cả khi Studio đã đóng.
    fn cycle_wallpaper(&mut self, dir: i32) {
        let list = rwp_common::paths::list_rwp_files();
        if list.is_empty() {
            log("Phím tắt đổi nền: thư viện đang trống");
            return;
        }
        let n = list.len() as i32;
        let cur = self.wallpaper.as_ref().and_then(|w| list.iter().position(|p| p == w)).map(|i| i as i32);
        let idx = (match cur {
            Some(i) => (i + dir).rem_euclid(n),
            None if dir > 0 => 0,
            None => n - 1,
        }) as usize;
        let path = list[idx].clone();
        match self.load_wallpaper(&path) {
            Ok(()) => {
                // Ghi lại để lần khởi động sau vẫn giữ hình nền vừa chọn.
                self.settings.current_wallpaper = Some(path.to_string_lossy().into_owned());
                if let Err(e) = self.settings.save() {
                    log(&format!("Không lưu được hình nền hiện tại: {e}"));
                }
            }
            Err(e) => log(&format!("Phím tắt đổi nền: không nạp được {}: {e}", path.display())),
        }
    }

    fn load_wallpaper(&mut self, path: &Path) -> Result<(), String> {
        let kind = v2::detect(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (info, reader, video) = match kind {
            Kind::V1Bc1 => {
                let reader = FrameReader::open(path)?;
                log(&format!(
                    "Nạp {} (BC1 {}x{} @ {} fps, {} khung), đọc file: {}",
                    path.display(),
                    reader.header.width,
                    reader.header.height,
                    reader.header.fps,
                    reader.header.frame_count,
                    if measure::options().unbuffered { "KHÔNG đệm (NO_BUFFERING)" } else { "qua bộ đệm Windows" }
                ));
                (Info { fps: reader.header.fps, frame_count: reader.header.frame_count, codec: "BC1" }, Some(reader), None)
            }
            Kind::V4Rwps => {
                let hdr = rwp_common::rwps::read_header(path).map_err(|e| format!("{}: {e}", path.display()))?;
                if let Some(s3) = hdr.scene3d {
                    log(&format!(
                        "Nạp scene 3D {} ({}×{}, {} mesh, {} node, {} tex, .rwps v3 + DXBC)",
                        path.display(),
                        hdr.canvas_w,
                        hdr.canvas_h,
                        s3.mesh_count,
                        s3.node_count,
                        hdr.tex_count
                    ));
                } else {
                    log(&format!(
                        "Nạp scene {} ({}×{}, {} layer, BC1/BC3 + DXBC)",
                        path.display(),
                        hdr.canvas_w,
                        hdr.canvas_h,
                        hdr.layer_count
                    ));
                }
                let codec = if hdr.scene3d.is_some() { "RWPS3D" } else { "RWPS" };
                (Info { fps: self.settings.fps, frame_count: hdr.layer_count, codec }, None, None)
            }
            Kind::V2H264 | Kind::V3Hevc => {
                let video = Video::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let codec = if video.is_hevc() { "H.265" } else { "H.264" };
                log(&format!(
                    "Nạp {} ({codec} {}x{} @ {} fps, {} khung), giải mã bằng GPU",
                    path.display(),
                    video.width,
                    video.height,
                    video.fps,
                    video.frame_count
                ));
                (Info { fps: video.fps, frame_count: video.frame_count, codec }, None, Some(video))
            }
        };
        self.stop_surface();
        self.reader = reader;
        self.video = video;
        self.info = Some(info);
        self.wallpaper = Some(path.to_path_buf());
        self.playhead.reset(qpc_now());
        self.manual_pause = false;
        self.state = PlayerState::Idle;
        self.failures = 0;
        self.retry_at = 0;
        self.last_error = None;
        self.sync_state();
        if self.state == PlayerState::Idle {
            if let Some(e) = self.last_error.clone() {
                return Err(e);
            }
        }
        Ok(())
    }

    fn unload(&mut self) {
        self.stop_surface();
        self.wallpaper = None;
        self.info = None;
        self.state = PlayerState::Idle;
        self.playhead.reset(qpc_now());
        log("Đã dừng và nhả hình nền (StopAndUnload)");
        trim_memory();
        self.reset_clock();
    }

    fn handle_ipc(&mut self, cmd: IpcCommand) -> IpcResponse {
        match cmd {
            IpcCommand::LoadWallpaper { path } => match self.load_wallpaper(Path::new(&path)) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error { message },
            },
            IpcCommand::UpdateSettings { settings } => {
                let next = settings.normalized();
                let sync_changed = self.settings.sync_all_monitors != next.sync_all_monitors
                    || self.settings.target_display != next.target_display
                    || self.settings.display_wallpapers != next.display_wallpapers
                    || self.settings.video_orientation != next.video_orientation
                    || self.settings.video_fit != next.video_fit;
                self.settings = next;
                self.register_hotkeys();
                if sync_changed && self.has_surface() {
                    log(&format!(
                        "Cài đặt màn hình/video đổi (display={}, fit={}, rot={}); khởi tạo lại bề mặt",
                        self.settings.target_display, self.settings.video_fit, self.settings.video_orientation
                    ));
                    self.drop_gfx();
                    self.state = PlayerState::Idle;
                    self.failures = 0;
                    self.retry_at = 0;
                }
                self.sync_state();
                set_efficiency_mode(self.state != PlayerState::Playing || self.settings.fps <= 60);
                self.reset_clock();
                IpcResponse::Ok
            }
            IpcCommand::StopAndUnload => {
                self.unload();
                IpcResponse::Ok
            }
            IpcCommand::GetStatus => IpcResponse::Status(StatusInfo {
                state: self.state,
                wallpaper: self.wallpaper.as_ref().map(|p| p.to_string_lossy().into_owned()),
                ram_bytes: private_working_set(),
                fps: self.settings.fps,
                frame: self.last_frame.unwrap_or(0),
                frame_count: self.info.map(|i| i.frame_count).unwrap_or(0),
                codec: self.info.map(|i| i.codec.to_string()).unwrap_or_default(),
                error: self.last_error.clone().unwrap_or_default(),
                exe: crate::util::exe_display().to_owned(),
            }),
            IpcCommand::Shutdown => {
                self.quit = true;
                IpcResponse::Ok
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.destroy_window();
        tray::remove(self.main_hwnd, self.icon);
    }
}

fn ipc_pop() -> Option<(IpcCommand, crate::ipc_server::Reply)> {
    crate::ipc_server::QUEUE.lock().ok().and_then(|mut q| q.pop_front())
}

/// Mở overlay 3D (tiến trình Studio riêng). `false` = không mở được, dùng cách đổi thẳng.
fn open_switcher(dir: i32) -> bool {
    // Lớp phủ là cửa sổ topmost duy nhất của bộ app: không bao giờ để nó sống quá lâu
    // (kẹt trên màn hình vì không giành được foreground) — quá hạn thì đóng cưỡng bức.
    const MAX_OVERLAY: std::time::Duration = std::time::Duration::from_secs(20);
    static CHILD: Mutex<Option<(std::process::Child, std::time::Instant)>> = Mutex::new(None);
    let Ok(mut child) = CHILD.lock() else { return false };
    if let Some((c, started)) = child.as_mut() {
        if matches!(c.try_wait(), Ok(None)) {
            if started.elapsed() < MAX_OVERLAY {
                return true; // overlay đang mở
            }
            let _ = c.kill();
            let _ = c.wait();
            log("Overlay đổi nền chạy quá lâu: đã đóng cưỡng bức");
        }
    }
    let Some(exe) = crate::util::exe_path() else { return false };
    let studio = exe.with_file_name("rwp-switcher.exe");
    match std::process::Command::new(&studio).arg(dir.to_string()).spawn() {
        Ok(c) => {
            unsafe {
                let _ = AllowSetForegroundWindow(c.id());
            }
            *child = Some((c, std::time::Instant::now()));
            true
        }
        Err(e) => {
            log(&format!("Không mở được overlay đổi nền: {e}"));
            false
        }
    }
}

pub fn launch_studio() {
    let Some(exe) = crate::util::exe_path() else { return };
    let studio = exe.with_file_name("rwp-studio.exe");
    if let Err(e) = std::process::Command::new(&studio).spawn() {
        log(&format!("Không mở được {}: {e}", studio.display()));
    }
}

