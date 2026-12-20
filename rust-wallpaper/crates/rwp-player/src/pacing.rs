//! Toán nhịp khung: lưới thời gian neo vào một mốc gốc và chỉ số khung theo thời gian.
//!
//! Thuần tính toán (không gọi Windows) nên chạy được unit test ở mọi hệ điều hành.
//! Mọi phép tính dùng số nguyên 128 bit: không trôi do làm tròn `tần số / fps`.

/// Thời điểm (đơn vị QPC) của khe thứ `n` trên lưới: `gốc + n × num/den` giây.
pub fn slot_time(origin: i64, n: i128, freq: i64, num: i64, den: i64) -> i64 {
    origin + (n * freq as i128 * num as i128 / den.max(1) as i128) as i64
}

/// Khe kế tiếp nằm SAU thời điểm `t`.
///
/// Nếu xử lý một khung quá lâu (vượt một chu kỳ), các khe đã lỡ bị bỏ qua thay vì
/// cộng thêm trọn một chu kỳ vào sau thời điểm xử lý xong. Cách cũ
/// (`now + interval`) biến mọi lần "vừa quá hạn" thành chu kỳ gấp đôi.
pub fn next_slot_after(origin: i64, t: i64, freq: i64, num: i64, den: i64) -> i64 {
    let elapsed = (t - origin).max(0) as i128;
    let denom = (freq as i128 * num as i128).max(1);
    let mut n = elapsed * den.max(1) as i128 / denom; // ước lượng số khe đã trôi qua
    // `slot_time` làm tròn xuống nên ước lượng có thể thiếu 1: chỉnh cho tới khi mốc nằm sau `t`.
    loop {
        let next = slot_time(origin, n + 1, freq, num, den);
        if next > t {
            return next;
        }
        n += 1;
    }
}

/// Chỉ số khung cho thời gian phát `elapsed_100ns` (đơn vị 100 ns), lặp vòng theo `frame_count`.
///
/// `nearest = true`: lấy khung GẦN nhất theo thời gian (làm tròn). Timer luôn kích hoạt
/// trễ một chút, nên với `floor` chỉ cần độ trễ dao động quanh ranh giới là khung bị
/// lặp rồi bị nhảy; làm tròn chịu được độ trễ tới nửa chu kỳ.
/// `nearest = false`: `floor` như bản cũ (để so sánh A/B).
pub fn frame_index(elapsed_100ns: i64, fps: u32, frame_count: u32, nearest: bool) -> u32 {
    if frame_count == 0 {
        return 0;
    }
    let e = elapsed_100ns.max(0) as i128;
    let scaled = e * fps as i128; // đơn vị: khung × 1e7
    let n = if nearest { (scaled + 5_000_000) / 10_000_000 } else { scaled / 10_000_000 };
    (n % frame_count as i128) as u32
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
    fn slot_grid_has_no_drift() {
        // 60 fps: F/60 không chia hết, khe 600 000 phải rơi đúng 10 000 000 tick (1000 s).
        assert_eq!(slot_time(0, 600_000, F, 1, 60), 100_000_000_000);
        assert_eq!(slot_time(1234, 60, F, 1, 60), 1234 + F);
    }

    #[test]
    fn next_slot_basic() {
        let i = F / 60; // 166 666,67
        // Vừa qua gốc: khe kế là khe 1.
        assert_eq!(next_slot_after(0, 0, F, 1, 60), slot_time(0, 1, F, 1, 60));
        // Đang ở giữa khe 3: khe kế là khe 4.
        assert_eq!(next_slot_after(0, 3 * i + 1000, F, 1, 60), slot_time(0, 4, F, 1, 60));
        // Đúng trên một khe: sang khe sau (không trả về chính nó).
        let s5 = slot_time(0, 5, F, 1, 60);
        assert!(next_slot_after(0, s5, F, 1, 60) > s5);
    }

    #[test]
    fn overrun_skips_missed_slots_instead_of_doubling_period() {
        // Xử lý xong ở 1,2 chu kỳ sau khe 0: cách cũ hẹn tại 1,2 + 1 = 2,2 chu kỳ,
        // lưới mới hẹn ở khe 2 (đúng 2,0 chu kỳ).
        let i = F as f64 / 60.0;
        let after = (1.2 * i) as i64;
        let next = next_slot_after(0, after, F, 1, 60);
        assert_eq!(next, slot_time(0, 2, F, 1, 60));
        assert!((next as f64) < after as f64 + i);
    }

    #[test]
    fn slow_cadence_400ms() {
        assert_eq!(next_slot_after(0, F / 10, F, 2, 5), F * 4 / 10);
    }

    #[test]
    fn frame_index_nearest_survives_timer_lateness() {
        // Tick thứ k vào lúc k×I + trễ; trễ dao động 0..7 ms (< nửa chu kỳ 8,33 ms).
        let i_100ns = 10_000_000i64 / 60;
        for k in 0..600i64 {
            for late_ms in [0i64, 1, 3, 5, 7] {
                let t = k * 10_000_000 / 60 + late_ms * 10_000;
                assert_eq!(frame_index(t, 60, 100_000, true), k as u32, "k={k} late={late_ms}");
            }
        }
        // `floor` thì trễ âm (tick tới sớm hơn khe vài tick làm tròn) làm lặp khung.
        let t_early = 5 * i_100ns - 1;
        assert_eq!(frame_index(t_early, 60, 100_000, false), 4);
        assert_eq!(frame_index(t_early, 60, 100_000, true), 5);
    }

    #[test]
    fn frame_index_wraps_and_handles_degenerate() {
        assert_eq!(frame_index(10_000_000, 60, 60, true), 0); // đúng 1 s = hết 60 khung => về 0
        assert_eq!(frame_index(10_000_000 + 166_667, 60, 60, true), 1);
        assert_eq!(frame_index(5, 60, 0, true), 0);
        assert_eq!(frame_index(-100, 60, 10, true), 0);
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
}
