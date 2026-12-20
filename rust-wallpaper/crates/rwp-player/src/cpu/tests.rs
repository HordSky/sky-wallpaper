use super::*;

fn s(tid: u32, cycles: u64) -> ThreadSample {
    ThreadSample { tid, cycles }
}

#[test]
fn chua_co_moc_dau_thi_khong_co_so() {
    let mut t = ThreadTracker::default();
    assert_eq!(t.update(&[s(1, 100)], 100), None);
    // Lần gọi đầu đã đặt mốc, lần sau mới có chênh lệch.
    let b = t.update(&[s(1, 150)], 160).unwrap();
    assert_eq!(b.threads, vec![ThreadDelta { tid: 1, cycles: 50, is_new: false }]);
    assert_eq!(b.process, 60);
    assert_eq!(b.unattributed, 10);
}

#[test]
fn chenh_lech_luong_moi_luong_thoat_va_sap_xep() {
    let mut t = ThreadTracker::default();
    t.prime(&[s(1, 1000), s(2, 500), s(3, 200)], 1700);
    // Luồng 3 thoát, luồng 4 mới (đã dùng 300 chu kỳ từ lúc sinh ra), luồng 2 dùng nhiều nhất.
    let b = t.update(&[s(1, 1100), s(2, 900), s(4, 300)], 2600).unwrap();
    assert_eq!(
        b.threads,
        vec![
            ThreadDelta { tid: 2, cycles: 400, is_new: false },
            ThreadDelta { tid: 4, cycles: 300, is_new: true },
            ThreadDelta { tid: 1, cycles: 100, is_new: false },
        ]
    );
    assert_eq!(b.threads_sum, 800);
    assert_eq!(b.process, 900);
    assert_eq!(b.unattributed, 100); // phần của luồng 3 trước khi thoát
    assert_eq!(b.exited, 1);
}

#[test]
fn bang_nhau_thi_xep_theo_ma_luong_va_bo_dem_giam_khong_tran_so() {
    let mut t = ThreadTracker::default();
    t.prime(&[s(7, 500), s(5, 500)], 1000);
    // Bộ đếm của luồng 7 nhỏ đi (không nên xảy ra): coi là 0, không tràn số.
    let b = t.update(&[s(7, 400), s(5, 600)], 1000).unwrap();
    assert_eq!(b.threads[0], ThreadDelta { tid: 5, cycles: 100, is_new: false });
    assert_eq!(b.threads[1], ThreadDelta { tid: 7, cycles: 0, is_new: false });
    assert_eq!(b.process, 0);
    assert_eq!(b.unattributed, 0);
}

#[test]
fn tan_so_hieu_dung_va_phan_tram() {
    // 6,3 tỷ chu kỳ trong 3 giây CPU = 2,1 GHz.
    let hz = effective_hz(6_300_000_000, 30_000_000).unwrap();
    assert!((hz - 2.1e9).abs() < 1.0, "{hz}");
    // Dưới 3 giây CPU thì chưa ước tính.
    assert_eq!(effective_hz(1_000_000_000, 29_999_999), None);
    // 21 triệu chu kỳ trong 1 giây ở 2,1 GHz = 1% một nhân.
    let p = core_percent(21_000_000, 1.0, Some(2.1e9)).unwrap();
    assert!((p - 1.0).abs() < 1e-9, "{p}");
    assert_eq!(core_percent(1, 1.0, None), None);
    assert_eq!(core_percent(1, 0.0, Some(1e9)), None);
    assert_eq!(core_percent(1, 1.0, Some(0.0)), None);
}

#[test]
fn thong_ke_lenh_cong_don_va_lay_ra_thi_ve_khong() {
    let mut c = CallStat::ZERO;
    c.add(100, 1000);
    c.add(300, 3000);
    assert_eq!(c, CallStat { n: 2, wall: 400, max_wall: 300, cycles: 4000 });

    // Biến toàn cục chỉ do test này dùng.
    let _ = take_calls();
    record(call::BEGIN, 50, 500);
    record(call::BEGIN, 70, 700);
    record(call::buf(2, call::FILL), 10, 20);
    record(call::COUNT + 5, 1, 1); // ngoài phạm vi: bỏ qua, không panic
    let t = take_calls();
    assert_eq!(t[call::BEGIN], CallStat { n: 2, wall: 120, max_wall: 70, cycles: 1200 });
    assert_eq!(t[call::buf(2, call::FILL)].n, 1);
    assert_eq!(t[call::END], CallStat::ZERO);
    assert_eq!(take_calls()[call::BEGIN], CallStat::ZERO);
}

#[test]
fn chi_so_lenh_khong_trung_nhau_va_co_nhan() {
    let mut seen = std::collections::HashSet::new();
    for slot in 0..call::BUFFERS {
        for step in [call::GET, call::FILL, call::RELEASE] {
            assert!(seen.insert(call::buf(slot, step)));
        }
    }
    for i in [call::TICK, call::ADVANCE, call::BEGIN, call::SUBMIT, call::END, call::PRESENT] {
        assert!(seen.insert(i));
    }
    assert!(seen.insert(call::CALIB));
    assert_eq!(seen.len(), call::COUNT);
    assert_eq!(*seen.iter().max().unwrap(), call::COUNT - 1);
    // Mọi chỉ số đều có nhãn riêng.
    let labels: std::collections::HashSet<String> = (0..call::COUNT).map(call::label).collect();
    assert_eq!(labels.len(), call::COUNT);
    assert_eq!(call::label(call::buf(2, call::FILL)), "bộ đệm điền: bitstream");
}

#[test]
fn dinh_dang_dong_log() {
    // 60 lần trong 5 giây, mỗi lần 100 µs (QPC 10 MHz = 1000 ticks) và 210 nghìn chu kỳ, lớn nhất 400 µs.
    let st = CallStat { n: 300, wall: 300 * 1000, max_wall: 4000, cycles: 300 * 210_000 };
    let line = call_line("DecoderBeginFrame", &st, 5.0, 10_000_000, Some(2.1e9));
    assert!(line.contains("60.0/s"), "{line}");
    assert!(line.contains("100.0 µs"), "{line}");
    assert!(line.contains("lớn nhất 400"), "{line}");
    assert!(line.contains("210.0 nghìn chu kỳ"), "{line}");
    assert!(line.contains("12.60 Mchu kỳ/s"), "{line}");
    assert!(line.contains("= 0.60% một nhân"), "{line}");
    // Không biết tần số: không có phần trăm. Không có lần gọi nào: không chia cho 0.
    assert!(!call_line("x", &st, 5.0, 10_000_000, None).contains('%'));
    let zero = call_line("x", &CallStat::ZERO, 5.0, 10_000_000, Some(2.1e9));
    assert!(!zero.contains("NaN") && !zero.contains("inf"), "{zero}");

    let d = ThreadDelta { tid: 4242, cycles: 105_000_000, is_new: true };
    let t = thread_line(&d, "amdxx64.dll+0x10", false, 5.0, Some(2.1e9));
    assert!(t.contains("4242") && t.contains("(mới)") && !t.contains("(chính)"), "{t}");
    assert!(t.contains("21.00 Mchu kỳ/s") && t.contains("1.00% một nhân"), "{t}");
    assert!(thread_line(&d, "m", true, 5.0, None).contains("(chính)"));

    let b = Breakdown { threads: vec![d], threads_sum: 105_000_000, process: 110_000_000, unattributed: 5_000_000, exited: 2 };
    let sline = summary_line(&b, 5.0, Some(2.1e9));
    assert!(sline.contains("22.00 Mchu kỳ/s") && sline.contains("1 luồng còn sống, 2 luồng đã thoát"), "{sline}");
    assert!(sline.contains("2100 MHz"), "{sline}");
    assert!(summary_line(&b, 5.0, None).contains("chưa đủ thời gian CPU"));
}
