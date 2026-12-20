//! Chế độ đo (bước 0) và các công tắc thử nghiệm A/B.
//!
//! Mỗi công tắc bật bằng MỘT trong ba cách (giống `--no-dcomp` hiện có):
//! đối số dòng lệnh `--tên`, biến môi trường `RWP_TÊN`, hoặc tệp rỗng `tên` trong
//! `%LOCALAPPDATA%\RustWallpaper`. Giá trị số dùng `--tên=giá_trị` hoặc `RWP_TÊN=giá_trị`.
//!
//! | công tắc        | tác dụng                                                              |
//! |-----------------|-----------------------------------------------------------------------|
//! | `measure`       | ghi số đo vào player.log mỗi 5 giây (có CPU theo luồng và theo lệnh DXVA) |
//! | `no-trim`       | tắt mọi lần EmptyWorkingSet (đo bộ nhớ thật, không bị trim che)        |
//! | `old-pacing`    | dùng lại cách hẹn giờ + chọn khung của bản cũ (để so sánh)            |
//! | `unbuffered`    | đọc file KHÔNG qua bộ đệm Windows như bản cũ (mặc định: có đệm)       |
//! | `latency=N`     | SetMaximumFrameLatency(N), mặc định 1 như bản cũ                      |
//! | `sync=N`        | khoảng đồng bộ của Present (0 hoặc 1), mặc định 0 như bản cũ          |
//! | `single-thread` | bật `D3D11_CREATE_DEVICE_SINGLETHREADED` cho VideoGfx (thử nghiệm)    |
//!
//! Khi tắt `measure`, chi phí chỉ là vài lần đọc QPC mỗi khung.

use crate::cpu::{self, call};
use crate::pacing;
use crate::thread_cpu;
use crate::util::{log, qpc_freq, qpc_now};
use rwp_common::PlayerState;
use std::sync::OnceLock;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub measure: bool,
    pub no_trim: bool,
    pub old_pacing: bool,
    pub unbuffered: bool,
    pub max_latency: u32,
    pub sync_interval: u32,
    pub single_thread: bool,
}

fn env_name(name: &str) -> String {
    format!("RWP_{}", name.to_uppercase().replace('-', "_"))
}

fn flag(name: &str) -> bool {
    let arg = format!("--{name}");
    std::env::args().any(|a| a == arg)
        || std::env::var_os(env_name(name)).is_some()
        || rwp_common::paths::data_dir().join(name).exists()
}

fn value(name: &str, default: u32, lo: u32, hi: u32) -> u32 {
    let prefix = format!("--{name}=");
    std::env::args()
        .find_map(|a| a.strip_prefix(&prefix).and_then(|v| v.parse::<u32>().ok()))
        .or_else(|| std::env::var(env_name(name)).ok().and_then(|v| v.parse().ok()))
        .unwrap_or(default)
        .clamp(lo, hi)
}

pub fn options() -> &'static Options {
    static O: OnceLock<Options> = OnceLock::new();
    O.get_or_init(|| Options {
        measure: flag("measure"),
        no_trim: flag("no-trim"),
        old_pacing: flag("old-pacing"),
        unbuffered: flag("unbuffered"),
        max_latency: value("latency", 1, 1, 16),
        sync_interval: value("sync", 0, 0, 1),
        single_thread: flag("single-thread"),
    })
}

/// Tổng số byte tiến trình đã đọc (kể cả đọc từ bộ đệm nếu có; với NO_BUFFERING là đọc ổ thật).
pub fn io_read_bytes() -> u64 {
    let mut c = IO_COUNTERS::default();
    unsafe {
        if GetProcessIoCounters(GetCurrentProcess(), &mut c).is_ok() {
            return c.ReadTransferCount;
        }
    }
    0
}

/// Thời gian CPU của tiến trình đã dùng tới nay, đơn vị 100 ns: (người dùng, hệ thống). Phần "hệ thống"
/// gồm cả thời gian chạy trong nhân và driver đồ họa thay mặt tiến trình (gọi DXVA, Present).
pub fn process_cpu_times() -> (u64, u64) {
    let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_ok() {
            return (ft(u), ft(k));
        }
    }
    (0, 0)
}

/// Mốc đo thời gian và chu kỳ CPU của luồng gọi, để tính chi phí một lệnh (xem `record`).
#[derive(Clone, Copy)]
pub struct Stamp {
    t: i64,
    c: u64,
}

/// Lấy mốc. Khi không bật `--measure` thì không gọi gì vào hệ thống (chỉ một phép kiểm tra cờ).
#[inline]
pub fn stamp() -> Stamp {
    if options().measure {
        Stamp { t: qpc_now(), c: thread_cpu::current_thread_cycles() }
    } else {
        Stamp { t: 0, c: 0 }
    }
}

/// Ghi chi phí (đồng hồ và chu kỳ CPU của luồng này) từ `since` tới giờ vào loại lệnh `which`
/// (`cpu::call::*`). Không làm gì khi không bật `--measure`.
#[inline]
pub fn record(which: usize, since: Stamp) {
    if !options().measure {
        return;
    }
    let c = thread_cpu::current_thread_cycles();
    let t = qpc_now();
    cpu::record(which, t - since.t, c.saturating_sub(since.c));
}

#[derive(Default, Clone, Copy)]
pub struct Acc {
    n: u64,
    sum: i64,
    max: i64,
}

impl Acc {
    pub fn add(&mut self, ticks: i64) {
        self.n += 1;
        self.sum += ticks;
        self.max = self.max.max(ticks);
    }

    /// "trung bình/lớn nhất" tính bằng ms.
    fn show(&self) -> String {
        if self.n == 0 {
            return "-".into();
        }
        let f = qpc_freq() as f64 / 1000.0;
        format!("{:.2}/{:.2}", self.sum as f64 / self.n as f64 / f, self.max as f64 / f)
    }
}

/// Bộ nhớ tiến trình, lấy từ app.rs.
pub struct Mem {
    pub private_ws: u64,
    pub working_set: u64,
    pub commit: u64,
}

pub struct Metrics {
    start: i64,
    io_prev: u64,
    cpu_prev: (u64, u64),
    ticks: u64,
    drawn: u64,
    same: u64,
    skipped: u64,
    overruns: u64,
    pub late: Acc,
    pub read: Acc,
    pub submit: Acc,
    pub present: Acc,
    pub work: Acc,
    pub watch: Acc,
    last_idx: Option<u32>,
    /// Mốc chu kỳ CPU từng luồng giữa hai lần báo cáo.
    threads: cpu::ThreadTracker,
    /// Luồng của vòng phát (luồng tạo `Metrics`).
    main_tid: u32,
    /// Chi phí của chính lần báo cáo trước (QPC ticks, chu kỳ), in ở lần sau.
    report_cost: (i64, u64),
}

const REPORT_SECS: i64 = 5;

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

impl Metrics {
    pub fn new(now: i64) -> Metrics {
        Metrics {
            start: now,
            io_prev: io_read_bytes(),
            cpu_prev: process_cpu_times(),
            ticks: 0,
            drawn: 0,
            same: 0,
            skipped: 0,
            overruns: 0,
            late: Acc::default(),
            read: Acc::default(),
            submit: Acc::default(),
            present: Acc::default(),
            work: Acc::default(),
            watch: Acc::default(),
            last_idx: None,
            threads: cpu::ThreadTracker::default(),
            main_tid: thread_cpu::current_tid(),
            report_cost: (0, 0),
        }
    }

    /// Đặt mốc đầu cho bảng CPU theo luồng và đo chi phí của chính phép đo. Gọi một lần ngay sau `new`.
    pub fn prime(&mut self) {
        self.threads.prime(&thread_cpu::sample_threads(), thread_cpu::process_cycles());
        const N: i64 = 2000;
        let t0 = qpc_now();
        for _ in 0..N {
            let s = stamp();
            record(call::CALIB, s);
        }
        let us = (qpc_now() - t0) as f64 * 1.0e6 / qpc_freq() as f64 / N as f64;
        let _ = cpu::take_calls(); // bỏ số hiệu chuẩn
        log(&format!(
            "[đo] chi phí một cặp mốc đo (QPC + QueryThreadCycleTime hai lần): {us:.2} µs; mỗi khung có khoảng {} cặp, tức khoảng {:.0} µs mỗi khung nằm sẵn trong số đo bên dưới",
            call::PAIRS_PER_FRAME,
            us * call::PAIRS_PER_FRAME as f64,
        ));
    }

    /// Một lần timer kích hoạt, `late` = trễ so với mốc hẹn (ticks).
    pub fn tick(&mut self, late: i64) {
        self.ticks += 1;
        self.late.add(late);
    }

    /// Tick mà chỉ số khung không đổi nên không vẽ.
    pub fn same_frame(&mut self) {
        self.same += 1;
    }

    /// Kết thúc xử lý một tick: `work` = thời gian xử lý, `interval` = chu kỳ hiện hành.
    pub fn end_tick(&mut self, work: i64, interval: i64) {
        self.work.add(work);
        if work > interval {
            self.overruns += 1;
        }
    }

    pub fn frame(&mut self, idx: u32, frame_count: u32, step: u32, read: i64, submit: i64, present: i64) {
        self.drawn += 1;
        if let Some(prev) = self.last_idx {
            self.skipped += pacing::skipped_frames(prev, idx, frame_count, step) as u64;
        }
        self.last_idx = Some(idx);
        self.read.add(read);
        self.submit.add(submit);
        self.present.add(present);
    }

    /// Gọi khi bề mặt bị nhả/dựng lại để không tính nhảy khung giả.
    pub fn forget_position(&mut self) {
        self.last_idx = None;
    }

    pub fn due(&self, now: i64) -> bool {
        now - self.start >= REPORT_SECS * qpc_freq()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn report(
        &mut self,
        now: i64,
        state: PlayerState,
        play_fps: u32,
        file_fps: u32,
        interval_ticks: i64,
        mem: &Mem,
        gpu: Option<(u64, u64)>,
    ) {
        let secs = (now - self.start) as f64 / qpc_freq() as f64;
        let io_now = io_read_bytes();
        let io_rate = mb(io_now.saturating_sub(self.io_prev)) / secs;
        let interval_ms = interval_ticks as f64 * 1000.0 / qpc_freq() as f64;

        log(&format!(
            "[đo {secs:.1}s] {state:?} | phát {play_fps}/{file_fps} fps | vẽ {:.1} khung/s | tick {:.1}/s | tick trùng {} | khung nhảy {} | xử lý quá chu kỳ {} lần (chu kỳ {interval_ms:.2} ms)",
            self.drawn as f64 / secs,
            self.ticks as f64 / secs,
            self.same,
            self.skipped,
            self.overruns,
        ));
        log(&format!(
            "[đo] ms trung bình/lớn nhất: trễ timer {} | đọc {} | nạp+vẽ {} | Present {} | tổng/tick {} | giám sát cửa sổ {}",
            self.late.show(),
            self.read.show(),
            self.submit.show(),
            self.present.show(),
            self.work.show(),
            self.watch.show(),
        ));
        // CPU: số trên một nhân (100% = chiếm trọn một nhân) và số Task Manager hiện (chia cho số luồng logic).
        let cpu_now = process_cpu_times();
        let wall = secs * 1.0e7; // đơn vị 100 ns
        let user = cpu_now.0.saturating_sub(self.cpu_prev.0) as f64 / wall * 100.0;
        let kern = cpu_now.1.saturating_sub(self.cpu_prev.1) as f64 / wall * 100.0;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        log(&format!(
            "[đo] CPU của tiến trình: {:.2}% của MỘT nhân (người dùng {user:.2}%, hệ thống/driver {kern:.2}%) = {:.2}% theo Task Manager ({threads} luồng logic)",
            user + kern,
            (user + kern) / threads as f64,
        ));
        self.report_detail(secs);
        let gpu_txt = match gpu {
            Some((local, non_local)) => format!("GPU local {:.1} MB, non-local {:.1} MB", mb(local), mb(non_local)),
            None => "GPU: chưa có số liệu".to_string(),
        };
        log(&format!(
            "[đo] ReadFile của tiến trình {io_rate:.1} MB/s (gồm cả phần lấy từ bộ đệm, KHÔNG phải số đọc ổ thật) | Private WS {:.1} MB | Working Set {:.1} MB | Commit {:.1} MB | {gpu_txt}",
            mb(mem.private_ws),
            mb(mem.working_set),
            mb(mem.commit),
        ));

        *self = Metrics {
            last_idx: self.last_idx,
            io_prev: io_now,
            cpu_prev: cpu_now,
            threads: std::mem::take(&mut self.threads),
            report_cost: self.report_cost,
            ..Metrics::new(now)
        };
    }

    /// CPU theo từng luồng (chu kỳ CPU) và chi phí từng lệnh DXVA trong khoảng vừa qua.
    fn report_detail(&mut self, secs: f64) {
        let t0 = stamp();
        let calls = cpu::take_calls();
        let samples = thread_cpu::sample_threads();
        let proc_cycles = thread_cpu::process_cycles();
        let (user, kern) = process_cpu_times();
        let hz = cpu::effective_hz(proc_cycles, user + kern);
        let freq = qpc_freq();

        // Chi phí của chính lần báo cáo trước đã nằm trong số của luồng chính ở khoảng này.
        let (cw, cc) = self.report_cost;
        if cw > 0 {
            log(&format!(
                "[đo] chi phí của chính lần báo cáo trước: {:.2} ms, {:.2} Mchu kỳ (liệt kê luồng + ghi log; đã nằm trong số luồng chính bên dưới, không phải chi phí phát)",
                cw as f64 * 1000.0 / freq as f64,
                cc as f64 / 1.0e6,
            ));
        }

        let mut main_cycles = None;
        match self.threads.update(&samples, proc_cycles) {
            None => log("[đo] CPU theo luồng: chưa có mốc đầu, báo cáo sau sẽ có"),
            Some(b) => {
                log(&format!("[đo] {}", cpu::summary_line(&b, secs, hz)));
                for d in b.threads.iter().take(8) {
                    let is_main = d.tid == self.main_tid;
                    if is_main {
                        main_cycles = Some(d.cycles);
                    }
                    let label = thread_cpu::thread_label(d.tid);
                    log(&format!("[đo]   {}", cpu::thread_line(d, &label, is_main, secs, hz)));
                }
                if main_cycles.is_none() {
                    main_cycles = b.threads.iter().find(|d| d.tid == self.main_tid).map(|d| d.cycles);
                }
                if b.threads.len() > 8 {
                    let rest: u64 = b.threads.iter().skip(8).map(|d| d.cycles).sum();
                    log(&format!(
                        "[đo]   {} luồng còn lại cộng chung: {:.2} Mchu kỳ/s{}",
                        b.threads.len() - 8,
                        rest as f64 / secs / 1.0e6,
                        cpu::core_percent(rest, secs, hz).map(|p| format!(" = {p:.2}% một nhân")).unwrap_or_default(),
                    ));
                }
                log(&format!(
                    "[đo]   chưa quy được vào luồng còn sống (luồng vừa thoát, hoặc hai lần đọc lệch nhau): {:.2} Mchu kỳ/s{}",
                    b.unattributed as f64 / secs / 1.0e6,
                    cpu::core_percent(b.unattributed, secs, hz).map(|p| format!(" = {p:.2}% một nhân")).unwrap_or_default(),
                ));
            }
        }

        let frames = calls[call::BEGIN].n;
        let ticks = calls[call::TICK].n;
        if ticks > 0 {
            log(&format!(
                "[đo] chi phí từng lệnh (luồng chính; \"nghìn chu kỳ\" là chu kỳ CPU thật, \"µs\" là thời gian đồng hồ gồm cả lúc bị chặn chờ): {ticks} tick, {frames} khung giải mã"
            ));
            let row = |i: usize| {
                if calls[i].n > 0 {
                    log(&format!("[đo]   {}", cpu::call_line(&call::label(i), &calls[i], secs, freq, hz)));
                }
            };
            for i in [call::TICK, call::ADVANCE, call::BEGIN] {
                row(i);
            }
            for slot in 0..call::BUFFERS {
                for step in [call::GET, call::FILL, call::RELEASE] {
                    row(call::buf(slot, step));
                }
            }
            for i in [call::SUBMIT, call::END, call::PRESENT] {
                row(i);
            }
            // Phần nằm trong `advance` mà không phải lệnh driver = mã của ta (đọc tệp, tách NAL,
            // ghi bitstream vào bộ đệm driver). Bước "điền" tính là của ta vì nó là ta ghi vào bộ nhớ driver.
            let driver: u64 = calls[call::BEGIN].cycles
                + calls[call::SUBMIT].cycles
                + calls[call::END].cycles
                + (0..call::BUFFERS)
                    .map(|k| calls[call::buf(k, call::GET)].cycles + calls[call::buf(k, call::RELEASE)].cycles)
                    .sum::<u64>();
            let ours = calls[call::ADVANCE].cycles.saturating_sub(driver);
            log(&format!(
                "[đo]   trong advance: lệnh driver (Begin, xin/trả bộ đệm, Submit, End) {:.2} Mchu kỳ/s{} | còn lại là mã của ta (đọc tệp, tách NAL, điền bộ đệm) {:.2} Mchu kỳ/s{}",
                driver as f64 / secs / 1.0e6,
                cpu::core_percent(driver, secs, hz).map(|p| format!(" = {p:.2}%")).unwrap_or_default(),
                ours as f64 / secs / 1.0e6,
                cpu::core_percent(ours, secs, hz).map(|p| format!(" = {p:.2}%")).unwrap_or_default(),
            ));
            if let Some(mc) = main_cycles {
                let outside = mc.saturating_sub(calls[call::TICK].cycles);
                log(&format!(
                    "[đo]   luồng chính ngoài on_timer (thức dậy, vòng thông điệp, MsgWaitForMultipleObjectsEx): {:.2} Mchu kỳ/s{} | mỗi tick {:.1} nghìn chu kỳ",
                    outside as f64 / secs / 1.0e6,
                    cpu::core_percent(outside, secs, hz).map(|p| format!(" = {p:.2}% một nhân")).unwrap_or_default(),
                    outside as f64 / ticks as f64 / 1.0e3,
                ));
            }
        }

        let c = thread_cpu::current_thread_cycles();
        self.report_cost = (qpc_now() - t0.t, c.saturating_sub(t0.c));
    }
}
