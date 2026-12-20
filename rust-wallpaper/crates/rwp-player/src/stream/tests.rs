use super::*;
use std::path::PathBuf;
fn sample() -> Option<PathBuf> {
    std::env::var_os("RWP_TEST_RWP").map(PathBuf::from)
}

/// Dãy chỉ số khung giả lập: phát đều, lỡ nhịp (nhảy vài khung), lặp vòng, tạm dừng rồi tiếp tục.
fn pattern(n: u32, seed: u64) -> Vec<u32> {
    let mut x = seed | 1;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut cur = 0u32;
    let mut out = vec![0];
    for _ in 0..1500 {
        match next() % 10 {
            0..=5 => cur = (cur + 1) % n,                    // đều
            6 | 7 => cur = (cur + 2 + (next() % 4) as u32) % n, // lỡ nhịp
            8 => cur = (next() % u64::from(n)) as u32,       // tiếp tục sau Hard Pause ở chỗ bất kỳ
            _ => {}                                           // cùng khung: không gọi gì
        }
        if out.last() != Some(&cur) {
            out.push(cur);
        }
    }
    out
}

#[test]
fn ke_hoach_giai_ma() {
    assert_eq!(decode_plan(None, 7), DecodePlan::Restart);
    assert_eq!(decode_plan(Some(7), 7), DecodePlan::Same);
    assert_eq!(decode_plan(Some(7), 8), DecodePlan::Continue(8));
    assert_eq!(decode_plan(Some(7), 12), DecodePlan::Continue(8));
    assert_eq!(decode_plan(Some(7), 3), DecodePlan::Restart);
    assert_eq!(decode_plan(Some(203), 0), DecodePlan::Restart);
}

/// Với video thật: mọi kiểu nhảy khung đều phải giải mã được, mặt đích không trùng mặt tham chiếu
/// hay hai mặt vừa hiển thị, và khung P luôn có đủ khung tham chiếu.
#[test]
fn nhay_khung_tren_video_that() {
    let Some(path) = sample() else { return };
    for seed in [1u64, 7, 99, 12345, 0xdead_beef] {
        let mut st = Stream::open(&path).unwrap();
        let n = st.frame_count;
        let mut decoded_log: Vec<(u32, u8)> = Vec::new();
        // Mặt của khung vừa giải mã trước đó (đã nộp xong): khung P kế tiếp phải tham chiếu đúng mặt này.
        let mut last: Option<u8> = None;
        for &target in &pattern(n, seed) {
            let shown_before = st.shown().to_vec();
            let mut chosen = Vec::new();
            let surface = st
                .advance_with(target, &mut |s, pp, nals| {
                    assert!(!nals.is_empty());
                    let r0 = match pp {
                        FrameParams::H264(p) => p.ref_frame_list[0],
                        FrameParams::Hevc(p) => p.ref_pic_list[0],
                    };
                    // Ô 0 là 0xFF (IDR, không tham chiếu) hoặc đúng mặt khung đứng ngay trước trong luồng giải mã.
                    assert!(r0 == 0xFF || Some(r0) == last, "tham chiếu sai (seed {seed}, khung {target})");
                    assert_ne!(r0, s, "mặt đích trùng mặt tham chiếu");
                    last = Some(s);
                    chosen.push(s);
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("seed {seed}, khung {target}: {e}"));
            assert!(surface < SURFACES);
            for s in &chosen {
                assert!(!shown_before.contains(s), "giải mã đè lên mặt đang hiển thị (seed {seed}, khung {target})");
            }
            // Từ mặt thứ hai trở đi trong một lần bù, không được đè lên mặt tham chiếu (mặt vừa giải mã trước đó).
            for w in chosen.windows(2) {
                assert_ne!(w[0], w[1], "mặt đích trùng mặt tham chiếu (seed {seed}, khung {target})");
            }
            st.mark_shown(surface);
            decoded_log.push((target, surface));
        }
        assert!(decoded_log.len() > 500);
    }
}

/// Số khung được giải mã cho mỗi lần gọi không được vượt quá một GOP khi nhảy bất kỳ.
#[test]
fn nhay_ve_idr_khong_giai_ma_qua_nhieu() {
    let Some(path) = sample() else { return };
    let mut st = Stream::open(&path).unwrap();
    let n = st.frame_count;
    let reader_idr: Vec<u32> = {
        let r = Reader::open(&path).unwrap();
        r.entries().iter().enumerate().filter(|(_, e)| e.is_idr()).map(|(i, _)| i as u32).collect()
    };
    let max_gop = reader_idr.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(n).max(n - reader_idr.last().copied().unwrap_or(0));
    for target in [n - 1, 0, n / 2, 3, n - 2, 1] {
        let mut count = 0u32;
        st.advance_with(target, &mut |_, _, _| {
            count += 1;
            Ok(())
        })
        .unwrap();
        assert!(count <= max_gop, "nhảy tới {target} phải giải mã {count} khung, GOP dài nhất chỉ {max_gop}");
    }
}

#[test]
fn tu_choi_tep_khong_phai_v2() {
    let p = std::env::temp_dir().join(format!("rwp-stream-{}.rwp", std::process::id()));
    std::fs::write(&p, b"RWP1xxxxxxxxxxxxxxxxxxxxxxxxxxxx").unwrap();
    assert!(Stream::open(&p).is_err());
    let _ = std::fs::remove_file(p);
}
