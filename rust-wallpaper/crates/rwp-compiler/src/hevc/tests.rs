use super::*;
use crate::fallback::{fallback_reason, Stage};
use rwp_common::v2::{self, Kind, Reader};
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("rwp-hevc-{}-{name}.rwp", std::process::id()));
    p
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

/// Mẫu thật do libx265 tạo, nằm trong `rwp-hevc/tests` (xem chú thích ở đó).
fn mau(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rwp-hevc/tests").join(name)
}

fn sach(out: &Path) -> bool {
    !out.exists() && !part_path(out).exists()
}

#[test]
fn mp4_hevc_sang_rwp3_va_doc_lai_dung_tung_khung() {
    let input = mau("mau_hevc.mp4");
    let out = tmp("ok");
    let s = mp4_to_rwp3(&input, &out, &no_cancel(), |_| {}).unwrap();
    assert_eq!((s.frame_count, s.idr), (30, 2));
    assert!((s.fps - 30.0).abs() < 0.01, "{}", s.fps);
    assert!(!part_path(&out).exists(), "không được để lại file .part");
    assert_eq!(v2::detect(&out).unwrap(), Kind::V3Hevc);

    let mut file = std::io::BufReader::new(File::open(&input).unwrap());
    let m = mp4::parse(&mut file).unwrap();
    let mut r = Reader::open(&out).unwrap();
    let h = r.header.clone();
    assert!(h.is_hevc());
    assert_eq!((h.width, h.height, h.frame_count), (256, 144, 30));
    assert_eq!((&h.vps, &h.sps, &h.pps), (&m.vps[0], &m.sps[0], &m.pps[0]));

    // Mỗi khung trong .rwp phải đúng bằng các slice NAL của mẫu mp4 tương ứng (bỏ SEI/VPS/SPS/PPS lặp).
    let (mut buf, mut sample) = (Vec::new(), Vec::new());
    let mut n = 0usize;
    while let Some((i, idr)) = r.read_next(&mut buf).unwrap() {
        m.read_sample(&mut file, i as usize, &mut sample).unwrap();
        let slices: Vec<&[u8]> = m.nals(&sample).unwrap().into_iter().filter(|x| (x[0] >> 1) & 0x3F < 32).collect();
        assert_eq!(buf, v2::join_nals(&slices), "khung {i}");
        assert_eq!(idr, m.samples[i as usize].sync, "cờ IDR khung {i}");
        assert!(v2::split_nals(&buf).unwrap().iter().all(|x| is_idr((x[0] >> 1) & 0x3F) || (x[0] >> 1) & 0x3F < 32));
        n += 1;
    }
    assert_eq!(n, 30);
    let _ = std::fs::remove_file(out);
}

#[test]
fn tu_choi_b_frame_la_unsupported_va_khong_de_lai_file() {
    let out = tmp("bframes");
    let err = mp4_to_rwp3(&mau("mau_hevc_bframes.mp4"), &out, &no_cancel(), |_| {}).unwrap_err();
    assert!(matches!(&err, CompileError::Unsupported(m) if m.contains("B-frame")), "{err}");
    assert!(sach(&out));
    // Lỗi này đến từ luồng do bộ mã hóa tạo ra nên phải đủ điều kiện lùi sang H.264.
    assert!(fallback_reason(true, true, Stage::Encoder, &err).is_some());
}

#[test]
fn tu_choi_sps_khai_bao_dpb_lon_la_unsupported() {
    let out = tmp("dpb");
    let err = mp4_to_rwp3(&mau("mau_hevc_dpb.mp4"), &out, &no_cancel(), |_| {}).unwrap_err();
    assert!(matches!(&err, CompileError::Unsupported(m) if m.contains("hơn 1 khung tham chiếu")), "{err}");
    assert!(sach(&out));
    assert!(fallback_reason(true, true, Stage::Encoder, &err).is_some());
}

#[test]
fn tu_choi_file_khong_phai_mp4() {
    let p = tmp("junk-in");
    std::fs::write(&p, b"khong phai mp4 chut nao ca").unwrap();
    let out = tmp("junk-out");
    assert!(mp4_to_rwp3(&p, &out, &no_cancel(), |_| {}).is_err());
    assert!(sach(&out));
    let _ = std::fs::remove_file(p);
}

#[test]
fn huy_xoa_file_tam_va_khong_phai_loi_bo_ma_hoa() {
    // Tiến độ chỉ được báo mỗi 40 ms nên clip nhỏ xong trước khi kịp hủy giữa chừng: đặt cờ hủy từ đầu.
    let out = tmp("cancel");
    let cancel = Arc::new(AtomicBool::new(true));
    let err = mp4_to_rwp3(&mau("mau_hevc.mp4"), &out, &cancel, |_| {}).unwrap_err();
    assert!(matches!(err, CompileError::Cancelled), "{err}");
    assert!(sach(&out), "phải xóa file .part khi hủy");
    // Hủy không phải lỗi bộ mã hóa: tuyệt đối không được chạy lại bằng H.264.
    assert!(fallback_reason(true, true, Stage::Encoder, &err).is_none());
}

#[test]
fn loi_tham_chieu_dai_han_hevc_la_unsupported_de_lui_h264() {
    for msg in [
        "chưa hỗ trợ tham chiếu dài hạn trong HEVC",
        "quá nhiều ảnh tham chiếu ngắn hạn",
        "chỉ số RPS ngoài phạm vi",
    ] {
        let err = unsupported(msg);
        assert!(matches!(&err, CompileError::Unsupported(m) if m == msg), "{err}");
        assert!(fallback_reason(true, true, Stage::Encoder, &err).is_some(), "{msg}");
    }
}
