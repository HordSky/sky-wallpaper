//! Toán nhịp khung: playhead tất định trên timeline, không cộng dồn sai số.
//!
//! Thuần tính toán (không gọi Windows) nên chạy được unit test ở mọi hệ điều hành.
//! Mọi phép tính dùng số nguyên 128 bit: không trôi do làm tròn `tần số / fps`,
//! và không phụ thuộc độ trễ (jitter) của timer.

/// 1 giây tính bằng đơn vị 100 ns (đơn vị thời gian của QPC/Windows).
pub const UNITS: i128 = 10_000_000;

/// Vị trí phát (playhead) chính xác tuyệt đối.
///
/// Tại thời điểm QPC `t`, vị trí phát là `num_at(t) / fps` (đơn vị 100 ns).
/// Vì chỉ neo vào một mốc `origin` duy nhất và tính bằng số nguyên phân số,
/// vị trí **không trôi** dù chạy bao lâu và **không phụ thuộc** lúc timer kêu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playhead {
    /// Vị trí (đơn vị: 100 ns × fps) tại mốc `origin`.
    num: i128,
    /// Thời điểm QPC (tick) của mốc đo hiện tại.
    origin: i64,
}

impl Playhead {
    /// Playhead đứng ở đầu video (khung 0) tại thời điểm `now`.
    pub fn new(now: i64) -> Self {
        Self { num: 0, origin: now }
    }

    /// Đặt lại về đầu video (khung 0) tại `now`.
    pub fn reset(&mut self, now: i64) {
        self.num = 0;
        self.origin = now;
    }

    /// Dời mốc đo về `now`, **giữ nguyên vị trí** (dùng khi tiếp tục phát).
    pub fn reanchor(&mut self, now: i64) {
        self.origin = now;
    }

    /// Vị trí tại thời điểm `t` (đơn vị 100 ns × fps).
    pub fn num_at(&self, t: i64, freq: i64, fps: u32) -> i128 {
        let dt = (t - self.origin).max(0) as i128;
        self.num + dt * UNITS * fps.max(1) as i128 / freq.max(1) as i128
    }

    /// Chỉ số khung của file cần hiển thị tại thời điểm `t` (làm tròn xuống, lặp theo `frame_count`).
    /// Khung `n` bắt đầu đúng tại vị trí `n × 10^7` nên ranh giới khung không bao giờ bị làm tròn lệch.
    pub fn frame_index(&self, t: i64, freq: i64, fps: u32, frame_count: u32) -> u32 {
        if frame_count == 0 {
            return 0;
        }
        let n = self.num_at(t, freq, fps) / UNITS;
        (n % frame_count as i128) as u32
    }

    /// Đóng băng tại khung `shown` vừa hiển thị xong: đặt vị trí đúng tại ranh giới đầu khung
    /// `shown + 1`. Khi tiếp tục phát, khung kế tiếp hiển thị là `shown + 1` — không lặp lại
    /// khung cũ, không nhảy khung.
    pub fn freeze_after(&mut self, shown: u32, frame_count: u32) {
        let fc = frame_count.max(1) as i128;
        let next = (shown as i128 + 1) % fc;
        self.num = next * UNITS;
    }

    /// Thời điểm QPC của khe hiển thị kế tiếp sau `t` (sau ranh giới gần nhất), với
    /// chu kỳ hiển thị `1 / play_fps` giây. Làm tròn lên nên timer không bao giờ kêu sớm.
    pub fn next_tick(&self, t: i64, freq: i64, file_fps: u32, play_fps: u32) -> i64 {
        let ff = file_fps.max(1) as i128;
        let pf = play_fps.max(1) as i128;
        let f = freq.max(1) as i128;
        let unit = UNITS * ff; // một khung file, quy về đơn vị num
        let num_t = self.num_at(t, freq, file_fps);
        // Khe thứ `n` (n ≥ 1) rơi tại num = n × unit / pf (đúng chu kỳ 1/play_fps giây).
        let n = num_t * pf / unit + 1;
        // t_n = origin + ceil((n×unit/pf − num) × freq / unit)
        //     = origin + ceil((n×unit − num×pf) × freq / (unit × pf))
        let delta = (n * unit - self.num * pf).max(1);
        let den = unit * pf;
        let ticks = (delta * f + den - 1) / den;
        self.origin + ticks as i64
    }
}

/// Số khung bị nhảy qua giữa hai lần vẽ liên tiếp (`prev` → `cur`), có tính vòng lặp.
/// `step` = số khung của tệp ứng với một lần hiển thị (FPS tệp / FPS phát, tối thiểu 1).
pub fn skipped_frames(prev: u32, cur: u32, frame_count: u32, step: u32) -> u32 {
    if frame_count == 0 {
        return 0;
    }
    let delta = (cur + frame_count - prev % frame_count) % frame_count;
    delta.saturating_sub(step.max(1))
}

/// Cách đưa bộ giải mã H.264 tới khung đích.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodePlan {
    /// Đã ở đúng khung đó.
    Same,
    /// Đi tiếp: giải mã từ khung này tới khung đích (khung lỡ nhịp cũng phải giải mã).
    Continue(u32),
    /// Lùi (lặp video) hoặc bắt đầu lại: nhảy về IDR gần nhất rồi giải mã tới khung đích.
    Restart,
}

/// `decoded`: khung đã giải mã gần nhất (nếu có). `target`: khung cần hiện.
pub fn decode_plan(decoded: Option<u32>, target: u32) -> DecodePlan {
    match decoded {
        Some(d) if target == d => DecodePlan::Same,
        Some(d) if target > d => DecodePlan::Continue(d + 1),
        _ => DecodePlan::Restart,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: i64 = 10_000_000; // 10 MHz, tần số QPC thường gặp trên Windows 11

    #[test]
    fn frame_index_is_exact_after_ten_hours_no_drift() {
        // 10 giờ phát liên tục: vị trí phải rơi đúng từng khung, sai số = 0.
        for fps in [24u32, 30, 60, 120, 240] {
            let ph = Playhead::new(12345);
            let t = 12345 + 10 * 3600 * F;
            let total_frames = 10 * 3600 * fps as i64;
            assert_eq!(ph.frame_index(t, F, fps, 100_000), (total_frames % 100_000) as u32, "fps={fps}");
            // Lệch sớm 1 tick (100 ns) so với ranh giới khung ⇒ vẫn là khung trước đó.
            assert_eq!(
                ph.frame_index(t - 1, F, fps, 100_000),
                ((total_frames - 1) % 100_000) as u32,
                "fps={fps} (sớm 1 tick)"
            );
        }
    }

    #[test]
    fn next_tick_matches_rational_period() {
        let ph = Playhead::new(1000);
        // 60 fps, QPC 10 MHz: chu kỳ = 166 666,67 tick ⇒ khe 1 tại ceil = 166 667, khe 2 tại 333 334.
        let t1 = ph.next_tick(1000, F, 60, 60);
        assert_eq!(t1, 1000 + 166_667);
        let t2 = ph.next_tick(t1, F, 60, 60);
        assert_eq!(t2, 1000 + 333_334);
        // Khe 60 (đúng 1 giây) rơi đúng 10 000 000 tick.
        let mut t = 1000;
        for _ in 0..60 {
            t = ph.next_tick(t, F, 60, 60);
        }
        assert_eq!(t, 1000 + F);
        // Chu kỳ không chia hết: play 30 fps trên file 60 fps ⇒ mỗi khe 1/30 s.
        let ph = Playhead::new(0);
        assert_eq!(ph.next_tick(0, F, 60, 30), 333_334);
        // Tần số QPC lạ (3 579 545 Hz): vẫn không trôi sau 1 giờ.
        let freq = 3_579_545i64;
        let ph = Playhead::new(0);
        let mut t = 0;
        for _ in 0..(3600 * 60) {
            t = ph.next_tick(t, freq, 60, 60);
        }
        assert!((t - 3600 * freq).abs() <= 1, "t={t} 3600*freq={}", 3600 * freq);
    }

    #[test]
    fn timer_jitter_never_repeats_or_skips_frames() {
        // Giả lập timer kêu trễ ngẫu nhiên 0..7 ms trong 600 khung liên tiếp.
        let ph = Playhead::new(0);
        let mut t = 0i64;
        let mut shown: Option<u32> = None;
        let mut seed = 0x1234_5678u64;
        for _ in 0..600 {
            t = ph.next_tick(t, F, 60, 60);
            let jitter = ((seed >> 33) % 7_000 + 1) as i64; // 1..7000 đơn vị 100 ns = 0,1..0,7 ms
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let idx = ph.frame_index(t + jitter, F, 60, 100_000);
            if let Some(prev) = shown {
                assert_eq!(idx, (prev + 1) % 100_000, "lặp hoặc nhảy khung");
            }
            shown = Some(idx);
        }
    }

    #[test]
    fn pause_resume_continues_at_next_frame_without_phase_shift() {
        let fps = 60u32;
        let fc = 100_000u32;
        let mut ph = Playhead::new(0);
        let mut t = 0i64;
        // Phát tới khung 100 (tick trễ nhẹ mỗi lần).
        let mut shown = 0u32;
        for _ in 0..100 {
            t = ph.next_tick(t, F, fps, fps);
            shown = ph.frame_index(t + 300, F, fps, fc);
        }
        assert_eq!(shown, 100);
        // Pause: đóng băng sau khung vừa hiển thị (vị trí đứng yên suốt lúc pause).
        ph.freeze_after(shown, fc);
        // Nằm pause 3,7 giây rồi resume: neo tại thời điểm resume ⇒ vị trí không đổi dù pause bao lâu.
        let resumed_at = t + 37_000_000;
        ph.reanchor(resumed_at);
        assert_eq!(ph.frame_index(resumed_at, F, fps, fc), 101, "khung kế tiếp phải là 101");
        // Tick đầu tiên ngay lúc resume hiện 101 (app đánh thức vòng lặp tức thì),
        // khe kế tiếp mới là 102, 103... đúng chu kỳ 1/60 s.
        let t1 = ph.next_tick(resumed_at, F, fps, fps);
        assert_eq!(ph.frame_index(t1 + 300, F, fps, fc), 102);
        let t2 = ph.next_tick(t1, F, fps, fps);
        assert_eq!(ph.frame_index(t2 + 300, F, fps, fc), 103);
        // Độ dài một chu kỳ sau resume vẫn đúng 1/60 s.
        assert_eq!(t1 - resumed_at, 166_667);
        assert_eq!(t2 - t1, 166_667);
    }

    #[test]
    fn pause_at_loop_wrap_continues_at_frame_zero() {
        let mut ph = Playhead::new(0);
        ph.freeze_after(999, 1000);
        assert_eq!(ph.frame_index(0, F, 60, 1000), 0);
    }

    #[test]
    fn play_below_file_fps_keeps_constant_step() {
        // File 60 fps nhưng phát 30 fps: mỗi khe nhảy đúng 2 khung file, không lặp.
        let ph = Playhead::new(0);
        let mut t = 0i64;
        let mut prev: Option<u32> = None;
        for _ in 0..120 {
            t = ph.next_tick(t, F, 60, 30);
            let idx = ph.frame_index(t + 300, F, 60, 10_000);
            if let Some(p) = prev {
                assert_eq!(idx, (p + 2) % 10_000);
            }
            prev = Some(idx);
        }
    }

    #[test]
    fn degenerate_inputs_are_safe() {
        let ph = Playhead::new(0);
        assert_eq!(ph.frame_index(123, F, 60, 0), 0);
        assert!(ph.next_tick(0, F, 0, 0) > 0);
        assert_eq!(Playhead::new(50).frame_index(10, F, 60, 10), 0); // t trước origin
    }

    #[test]
    fn skipped_frames_counts_only_unexpected_jumps() {
        assert_eq!(skipped_frames(10, 11, 100, 1), 0); // bình thường
        assert_eq!(skipped_frames(10, 10, 100, 1), 0); // lặp khung: không tính là nhảy
        assert_eq!(skipped_frames(10, 13, 100, 1), 2); // bỏ 11, 12
        assert_eq!(skipped_frames(10, 12, 100, 2), 0); // phát 30 trên tệp 60: bước 2 là đúng
        assert_eq!(skipped_frames(99, 0, 100, 1), 0); // qua ranh giới vòng lặp
        assert_eq!(skipped_frames(98, 1, 100, 1), 2); // vòng lặp + bỏ 99, 0
        assert_eq!(skipped_frames(0, 0, 0, 1), 0);
    }

    #[test]
    fn changing_play_fps_mid_playback_keeps_monotonic_timeline() {
        let file_fps = 120u32;
        let fc = 100_000u32;
        let ph = Playhead::new(0);
        let mut t = 0i64;
        let mut idx = 0u32;
        for _ in 0..50 {
            t = ph.next_tick(t, F, file_fps, 60);
            idx = ph.frame_index(t, F, file_fps, fc);
        }
        assert_eq!(idx, 100);

        // Đổi play_fps sang 30 rồi 120 mà không reanchor: khe kế tiếp luôn tiến lên,
        // chỉ số khung tiếp tục tăng từ 100 và không bao giờ nhảy lùi về 0.
        let mut prev_t = t;
        let mut prev_idx = idx;
        for play_fps in [30u32, 30, 120, 120] {
            let next_t = ph.next_tick(prev_t, F, file_fps, play_fps);
            assert!(next_t > prev_t, "next_tick phải tăng nghiêm ngặt khi đổi play_fps={play_fps}");
            let next_idx = ph.frame_index(next_t, F, file_fps, fc);
            assert!(next_idx > prev_idx, "frame_index không được nhảy lùi: {prev_idx} -> {next_idx}");
            prev_t = next_t;
            prev_idx = next_idx;
        }
    }
}
