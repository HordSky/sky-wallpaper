use super::*;
use rwp_common::v2::Reader;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("rwp-h264c-{}-{name}.rwp", std::process::id()));
    p
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn phan_so_fps() {
    assert_eq!(fps_fraction(30.0), Some((30, 1)));
    assert_eq!(fps_fraction(29.99), Some((30, 1)));
    assert_eq!(fps_fraction(60.0), Some((60, 1)));
    assert_eq!(fps_fraction(23.976), Some((24000, 1001)));
    assert_eq!(fps_fraction(29.97), Some((30000, 1001)));
    assert_eq!(fps_fraction(59.94), Some((60000, 1001)));
    assert_eq!(fps_fraction(0.5), None);
    assert_eq!(fps_fraction(f64::NAN), None);
    assert_eq!(fps_fraction(1000.0), None);
    let (n, d) = fps_fraction(47.3).unwrap();
    assert!((f64::from(n) / f64::from(d) - 47.3).abs() < 0.01);
}

#[test]
fn tu_choi_mp4_khong_dat_yeu_cau_va_khong_de_lai_file() {
    // mau.mp4 là clip 64x48: không phải 1080p, phải bị từ chối với lý do rõ ràng.
    let input = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rwp-h264/tests/mau.mp4");
    let out = tmp("mau");
    let err = mp4_to_rwp2(&input, &out, &no_cancel(), |_| {}).unwrap_err();
    assert!(matches!(err, CompileError::Unsupported(_) | CompileError::Media(_)), "{err}");
    assert!(!out.exists());
    assert!(!part_path(&out).exists(), "không được để lại file .part");
}

#[test]
fn tu_choi_file_khong_phai_mp4() {
    let p = tmp("junk-in");
    std::fs::write(&p, b"khong phai mp4 chut nao ca").unwrap();
    let out = tmp("junk-out");
    assert!(mp4_to_rwp2(&p, &out, &no_cancel(), |_| {}).is_err());
    assert!(!out.exists() && !part_path(&out).exists());
    let _ = std::fs::remove_file(p);
}

#[test]
fn huy_giua_chung_xoa_file_tam() {
    // Dùng video thật nếu có (biến RWP_TEST_MP4), nếu không thì bỏ qua.
    let Some(input) = std::env::var_os("RWP_TEST_MP4").map(PathBuf::from) else { return };
    let out = tmp("cancel");
    let cancel = no_cancel();
    let c2 = cancel.clone();
    let err = mp4_to_rwp2(&input, &out, &cancel, move |p| {
        if p.current_frame >= 10 {
            c2.store(true, Ordering::Relaxed);
        }
    })
    .unwrap_err();
    assert!(matches!(err, CompileError::Cancelled));
    assert!(!out.exists() && !part_path(&out).exists());
}

#[test]
fn video_that_chuyen_va_doc_lai() {
    let Some(input) = std::env::var_os("RWP_TEST_MP4").map(PathBuf::from) else { return };
    let out = tmp("real");
    let mut last = 0;
    let sum = mp4_to_rwp2(&input, &out, &no_cancel(), |p| last = p.current_frame).unwrap();
    assert_eq!(last, sum.frame_count);
    assert!(sum.idr >= 1);
    let mut r = Reader::open(&out).unwrap();
    assert_eq!(r.header.width, 1920);
    assert_eq!(r.header.height, 1080);
    assert_eq!(r.header.coded_height, 1088);
    assert_eq!(r.header.frame_count, sum.frame_count);
    // Mọi khung đọc ra được và chỉ chứa NAL slice loại 1 hoặc 5.
    let mut buf = Vec::new();
    let mut n = 0;
    while let Some((_, idr)) = r.read_next(&mut buf).unwrap() {
        for nal in v2::split_nals(&buf).unwrap() {
            let t = nal[0] & 31;
            assert!(t == 1 || t == 5);
            assert_eq!(t == 5, idr);
        }
        n += 1;
    }
    assert_eq!(n, sum.frame_count);
    let _ = std::fs::remove_file(out);
}
