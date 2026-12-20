//! Phần tính toán thuần của bộ đo CPU theo luồng và theo từng lệnh DXVA (chỉ dùng khi `--measure`).
//!
//! Việc gọi Windows (`QueryThreadCycleTime`, liệt kê luồng) nằm ở `thread_cpu.rs`; ở đây chỉ có số
//! học và định dạng dòng log, nên chạy test được ở mọi hệ điều hành.
//!
//! Vì sao đo bằng chu kỳ CPU (cycle time) thay vì `GetProcessTimes`: `GetProcessTimes` cộng theo nhịp
//! đồng hồ 15,625 ms nên 5 giây chỉ có độ phân giải 0,3%, không đủ để thấy mục tiêu 0,1 đến 0,2%.
//! Chu kỳ CPU của từng luồng thì chính xác tới từng chu kỳ. Đổi chu kỳ ra phần trăm cần tần số CPU
//! thật sự đang chạy, mà tần số đó đổi liên tục; nên tần số hiệu dụng được ước tính từ cả tiến
//! trình (tổng chu kỳ chia tổng thời gian CPU từ lúc khởi động), xem `effective_hz`.

use std::collections::BTreeMap;
use std::sync::Mutex;

// ---------------------------------------------------------------------------
// CPU theo luồng
// ---------------------------------------------------------------------------

/// Chu kỳ CPU tích lũy của một luồng tại một thời điểm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadSample {
    pub tid: u32,
    pub cycles: u64,
}

/// Chu kỳ một luồng đã dùng trong khoảng giữa hai lần báo cáo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadDelta {
    pub tid: u32,
    pub cycles: u64,
    /// Luồng mới xuất hiện trong khoảng này (chu kỳ tính từ lúc nó sinh ra).
    pub is_new: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Breakdown {
    /// Các luồng còn sống, nhiều chu kỳ nhất trước.
    pub threads: Vec<ThreadDelta>,
    /// Tổng chu kỳ của các luồng còn sống trong khoảng này.
    pub threads_sum: u64,
    /// Chu kỳ cả tiến trình trong khoảng này (kể cả luồng đã thoát).
    pub process: u64,
    /// `process - threads_sum`: chu kỳ không quy được vào luồng còn sống (luồng vừa thoát, hoặc
    /// hai lần đọc không cùng lúc).
    pub unattributed: u64,
    /// Số luồng có ở lần trước mà lần này không còn.
    pub exited: usize,
}

/// Nhớ mẫu lần trước để tính chênh lệch. Dùng `BTreeMap` thay `HashMap` có chủ ý: `HashMap` của
/// std cần khóa ngẫu nhiên từ hệ điều hành, làm exe nạp thêm `bcryptprimitives.dll` ngay cả khi không đo.
#[derive(Default)]
pub struct ThreadTracker {
    prev: BTreeMap<u32, u64>,
    prev_process: u64,
    primed: bool,
}

impl ThreadTracker {
    fn store(&mut self, samples: &[ThreadSample], process_cycles: u64) {
        self.prev = samples.iter().map(|s| (s.tid, s.cycles)).collect();
        self.prev_process = process_cycles;
    }

    /// Đặt mốc đầu. Chưa có mốc thì `update` không có gì để so sánh.
    pub fn prime(&mut self, samples: &[ThreadSample], process_cycles: u64) {
        self.store(samples, process_cycles);
        self.primed = true;
    }

    /// Tính chênh lệch so với lần trước rồi lấy mẫu này làm mốc. `None` nếu chưa có mốc đầu
    /// (khi đó mẫu này trở thành mốc đầu).
    pub fn update(&mut self, samples: &[ThreadSample], process_cycles: u64) -> Option<Breakdown> {
        if !self.primed {
            self.prime(samples, process_cycles);
            return None;
        }
        let mut threads: Vec<ThreadDelta> = samples
            .iter()
            .map(|s| match self.prev.get(&s.tid) {
                Some(&p) => ThreadDelta { tid: s.tid, cycles: s.cycles.saturating_sub(p), is_new: false },
                None => ThreadDelta { tid: s.tid, cycles: s.cycles, is_new: true },
            })
            .collect();
        threads.sort_by(|a, b| b.cycles.cmp(&a.cycles).then(a.tid.cmp(&b.tid)));
        let exited = self.prev.keys().filter(|t| !samples.iter().any(|s| s.tid == **t)).count();
        let threads_sum: u64 = threads.iter().map(|t| t.cycles).sum();
        let process = process_cycles.saturating_sub(self.prev_process);
        let unattributed = process.saturating_sub(threads_sum);
        self.store(samples, process_cycles);
        Some(Breakdown { threads, threads_sum, process, unattributed, exited })
    }
}

/// Cần ít nhất chừng này thời gian CPU (đơn vị 100 ns, tức 3 giây) thì số ước tính mới đủ ổn định:
/// `GetProcessTimes` sai lệch tới một nhịp 15,625 ms mỗi lần đọc.
pub const MIN_CPU_100NS_FOR_HZ: u64 = 30_000_000;

/// Tần số hiệu dụng (Hz) = tổng chu kỳ của tiến trình / tổng thời gian CPU của nó, cả hai tính từ lúc
/// tiến trình khởi động. `None` nếu thời gian CPU còn quá ít.
pub fn effective_hz(process_cycles: u64, cpu_100ns: u64) -> Option<f64> {
    if cpu_100ns < MIN_CPU_100NS_FOR_HZ {
        return None;
    }
    Some(process_cycles as f64 / (cpu_100ns as f64 / 1.0e7))
}

/// Phần trăm của MỘT nhân: `cycles` chu kỳ trong `secs` giây ở tần số `hz`.
pub fn core_percent(cycles: u64, secs: f64, hz: Option<f64>) -> Option<f64> {
    let hz = hz.filter(|h| *h > 0.0)?;
    if secs <= 0.0 {
        return None;
    }
    Some(cycles as f64 / secs / hz * 100.0)
}

// ---------------------------------------------------------------------------
// Thời gian từng lệnh DXVA
// ---------------------------------------------------------------------------

/// Chỉ số các loại lệnh được đo.
pub mod call {
    /// Cả một lần `on_timer` (xử lý một tick).
    pub const TICK: usize = 0;
    /// `vg.advance`: đọc tệp, tách NAL, ghi bitstream và gọi driver giải mã.
    pub const ADVANCE: usize = 1;
    pub const BEGIN: usize = 2;
    pub const SUBMIT: usize = 3;
    pub const END: usize = 4;
    pub const PRESENT: usize = 5;
    const BUF0: usize = 6;
    /// Bốn bộ đệm của driver: tham số ảnh, ma trận lượng tử, bitstream, điều khiển slice.
    pub const BUFFERS: usize = 4;
    pub const GET: usize = 0;
    pub const FILL: usize = 1;
    pub const RELEASE: usize = 2;
    /// Chỉ số của (bộ đệm `slot`, bước `step` = GET, FILL hoặc RELEASE).
    pub const fn buf(slot: usize, step: usize) -> usize {
        BUF0 + slot * 3 + step
    }
    /// Chỉ dùng để hiệu chuẩn chi phí của chính phép đo.
    pub const CALIB: usize = BUF0 + BUFFERS * 3;
    pub const COUNT: usize = CALIB + 1;
    /// Số cặp mốc đo mỗi khung khi giải mã một khung (TICK, ADVANCE, BEGIN, 12 bộ đệm, SUBMIT, END, PRESENT).
    pub const PAIRS_PER_FRAME: u64 = 18;

    const BUF_NAMES: [&str; BUFFERS] = ["tham số ảnh", "ma trận lượng tử", "bitstream", "điều khiển slice"];

    pub fn label(i: usize) -> String {
        match i {
            TICK => "on_timer (cả một tick)".into(),
            ADVANCE => "advance (đọc+tách+nộp khung)".into(),
            BEGIN => "DecoderBeginFrame".into(),
            SUBMIT => "SubmitDecoderBuffers".into(),
            END => "DecoderEndFrame".into(),
            PRESENT => "PresentBuffer".into(),
            _ if (BUF0..CALIB).contains(&i) => {
                let k = i - BUF0;
                let what = ["xin", "điền", "trả"][k % 3];
                format!("bộ đệm {what}: {}", BUF_NAMES[k / 3])
            }
            _ => "(hiệu chuẩn)".into(),
        }
    }
}

/// Thống kê một loại lệnh trong một khoảng báo cáo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallStat {
    pub n: u64,
    /// Tổng thời gian đồng hồ (QPC ticks), gồm cả lúc luồng bị chặn chờ.
    pub wall: i64,
    pub max_wall: i64,
    /// Tổng chu kỳ CPU của luồng gọi (chỉ tính lúc luồng thật sự chạy, cả chế độ người dùng lẫn nhân).
    pub cycles: u64,
}

impl CallStat {
    pub const ZERO: CallStat = CallStat { n: 0, wall: 0, max_wall: 0, cycles: 0 };

    pub fn add(&mut self, wall: i64, cycles: u64) {
        self.n += 1;
        self.wall += wall;
        self.max_wall = self.max_wall.max(wall);
        self.cycles += cycles;
    }
}

static CALLS: Mutex<[CallStat; call::COUNT]> = Mutex::new([CallStat::ZERO; call::COUNT]);

/// Ghi một lần gọi loại `i`.
pub fn record(i: usize, wall: i64, cycles: u64) {
    if let Some(slot) = CALLS.lock().unwrap_or_else(|e| e.into_inner()).get_mut(i) {
        slot.add(wall, cycles);
    }
}

/// Lấy toàn bộ thống kê và đặt lại về 0.
pub fn take_calls() -> [CallStat; call::COUNT] {
    std::mem::replace(&mut *CALLS.lock().unwrap_or_else(|e| e.into_inner()), [CallStat::ZERO; call::COUNT])
}

// ---------------------------------------------------------------------------
// Định dạng dòng log
// ---------------------------------------------------------------------------

fn pct_text(cycles: u64, secs: f64, hz: Option<f64>) -> String {
    core_percent(cycles, secs, hz).map(|p| format!(" = {p:.2}% một nhân")).unwrap_or_default()
}

/// Một dòng cho một loại lệnh: số lần/giây, thời gian trung bình (lớn nhất), chu kỳ mỗi lần, tổng.
pub fn call_line(label: &str, s: &CallStat, secs: f64, qpc_freq: i64, hz: Option<f64>) -> String {
    let n = s.n.max(1) as f64;
    let us = qpc_freq.max(1) as f64 / 1.0e6; // QPC ticks mỗi micro giây
    format!(
        "{label:<34} {:6.1}/s | {:7.1} µs (lớn nhất {:.0}) | {:7.1} nghìn chu kỳ | {:6.2} Mchu kỳ/s{}",
        s.n as f64 / secs,
        s.wall as f64 / n / us,
        s.max_wall as f64 / us,
        s.cycles as f64 / n / 1.0e3,
        s.cycles as f64 / secs / 1.0e6,
        pct_text(s.cycles, secs, hz),
    )
}

/// Một dòng cho một luồng.
pub fn thread_line(d: &ThreadDelta, label: &str, is_main: bool, secs: f64, hz: Option<f64>) -> String {
    format!(
        "luồng {:>6}{}{} {label:<32} | {:7.2} Mchu kỳ/s{}",
        d.tid,
        if is_main { " (chính)" } else { "" },
        if d.is_new { " (mới)" } else { "" },
        d.cycles as f64 / secs / 1.0e6,
        pct_text(d.cycles, secs, hz),
    )
}

/// Dòng tổng cho cả bảng luồng.
pub fn summary_line(b: &Breakdown, secs: f64, hz: Option<f64>) -> String {
    let hz_txt = match hz {
        Some(h) => format!("tần số hiệu dụng ước tính {:.0} MHz", h / 1.0e6),
        None => "chưa đủ thời gian CPU để ước tính tần số, nên chưa đổi ra phần trăm".to_string(),
    };
    format!(
        "CPU theo luồng (chu kỳ CPU): cả tiến trình {:.2} Mchu kỳ/s{} | {} luồng còn sống, {} luồng đã thoát | {hz_txt}",
        b.process as f64 / secs / 1.0e6,
        pct_text(b.process, secs, hz),
        b.threads.len(),
        b.exited,
    )
}

#[cfg(test)]
mod tests;
