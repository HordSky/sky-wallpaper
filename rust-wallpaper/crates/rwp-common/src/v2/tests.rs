use super::*;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("rwp-v2-test-{}-{name}.rwp", std::process::id()));
    p
}

fn info() -> VideoInfo {
    VideoInfo {
        version: VERSION_V2,
        coded_width: 1920,
        coded_height: 1088,
        width: 1920,
        height: 1080,
        fps_num: 30,
        fps_den: 1,
        sps: vec![0x67, 1, 2, 3, 4],
        pps: vec![0x68, 9, 8],
        vps: Vec::new(),
    }
}

fn info_hevc() -> VideoInfo {
    VideoInfo {
        version: VERSION_V3,
        coded_width: 3840,
        coded_height: 2160,
        width: 3840,
        height: 2160,
        fps_num: 60,
        fps_den: 1,
        sps: vec![33 << 1, 1, 2, 3],
        pps: vec![34 << 1, 1, 9, 8],
        vps: vec![32 << 1, 1, 5, 6],
    }
}

/// Khung giả: 1 NAL slice, kích thước và nội dung phụ thuộc chỉ số.
fn frame(i: usize) -> Vec<u8> {
    let nal: Vec<u8> = std::iter::once(if i == 0 { 0x65 } else { 0x41 })
        .chain((0..(10 + i * 7)).map(|k| (k * 31 + i) as u8))
        .collect();
    join_nals(&[&nal])
}

fn write_sample(path: &Path, n: usize) -> HeaderV2 {
    let mut w = Writer::create(path, info()).unwrap();
    for i in 0..n {
        w.add_frame(&frame(i), i % 5 == 0).unwrap();
    }
    w.finish().unwrap()
}

#[test]
fn header_khop_dac_ta() {
    let p = tmp("hdr");
    let h = write_sample(&p, 7);
    assert_eq!(h.index_offset % 4096, 0);
    assert!(h.index_offset >= 4096 + h.data_size);
    assert_eq!(h.file_size(), std::fs::metadata(&p).unwrap().len());
    let b = h.encode().unwrap();
    assert_eq!(b.len(), HEADER_SIZE_V2);
    assert_eq!(&b[0..4], b"RWP2");
    assert_eq!(HeaderV2::decode(&b).unwrap(), h);
    let _ = std::fs::remove_file(p);
}

#[test]
fn ghi_roi_doc_lai_dung_tung_byte() {
    let p = tmp("rt");
    let n = 23;
    let h = write_sample(&p, n);
    assert_eq!(detect(&p), Ok(Kind::V2H264));
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.header, h);
    assert_eq!(r.entries().len(), n);
    let mut buf = Vec::new();
    for i in 0..n {
        let (idx, idr) = r.read_next(&mut buf).unwrap().unwrap();
        assert_eq!(idx as usize, i);
        assert_eq!(idr, i % 5 == 0);
        assert_eq!(buf, frame(i));
        assert_eq!(split_nals(&buf).unwrap().len(), 1);
    }
    assert!(r.read_next(&mut buf).unwrap().is_none());
    r.rewind().unwrap();
    assert_eq!(r.position(), 0);
    let (_, idr) = r.read_next(&mut buf).unwrap().unwrap();
    assert!(idr);
    assert_eq!(buf, frame(0));
    let _ = std::fs::remove_file(p);
}

#[test]
fn doc_tuan_tu_nhieu_khung_lon_qua_bo_dem() {
    // Khung lớn hơn bộ đệm 512 KB vẫn đọc đúng.
    let p = tmp("big");
    let mut w = Writer::create(&p, info()).unwrap();
    let mut frames = Vec::new();
    for i in 0..4usize {
        let len = 700_000 + i * 1000;
        let nal: Vec<u8> = std::iter::once(if i == 0 { 0x65 } else { 0x41 })
            .chain((0..len).map(|k| (k ^ i) as u8))
            .collect();
        let f = join_nals(&[&nal]);
        w.add_frame(&f, i == 0).unwrap();
        frames.push(f);
    }
    let h = w.finish().unwrap();
    assert_eq!(h.max_frame_size as usize, frames[3].len());
    let mut r = Reader::open(&p).unwrap();
    let mut buf = Vec::new();
    for f in &frames {
        r.read_next(&mut buf).unwrap().unwrap();
        assert_eq!(&buf, f);
    }
    let _ = std::fs::remove_file(p);
}

#[test]
fn tu_choi_header_sai() {
    let p = tmp("bad");
    let h = write_sample(&p, 3);
    let good = h.encode().unwrap();
    assert_eq!(HeaderV2::decode(&good[..100]), Err(V2Error::TooShort));
    let mut b = good.clone();
    b[0] = b'X';
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadMagic));
    let mut b = good.clone();
    b[4] = 9;
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::UnsupportedVersion(9)));
    let mut b = good.clone();
    b[8..12].copy_from_slice(&1918u32.to_le_bytes()); // không chia hết cho 16
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadDimensions));
    let mut b = good.clone();
    b[24..28].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadFps));
    let mut b = good.clone();
    b[56..60].copy_from_slice(&5000u32.to_le_bytes()); // sps_len vượt giới hạn
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadParamSet));
    let mut b = good.clone();
    b[64] = 6; // BT.601
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadColor));
    let mut b = good.clone();
    b[65] = 1; // dải đầy đủ
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::BadColor));
    let mut b = good.clone();
    b[32..36].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(HeaderV2::decode(&b), Err(V2Error::EmptyFile));
    let mut b = good.clone();
    b[40..48].copy_from_slice(&u64::MAX.to_le_bytes()); // data_size tràn số
    assert!(HeaderV2::decode(&b).is_err());
    let mut b = good;
    b[48..56].copy_from_slice(&u64::MAX.to_le_bytes()); // index_offset vô lý
    assert!(HeaderV2::decode(&b).is_err());
    let _ = std::fs::remove_file(p);
}

#[test]
fn tu_choi_file_cut_cut_va_chi_muc_hong() {
    let p = tmp("trunc");
    let h = write_sample(&p, 9);
    let full = std::fs::read(&p).unwrap();
    // Cắt ở mọi độ dài ngắn hơn đầy đủ: phải trả lỗi, không panic.
    let q = tmp("trunc2");
    for cut in (0..full.len()).step_by(97).chain([full.len() - 1]) {
        std::fs::write(&q, &full[..cut]).unwrap();
        assert!(Reader::open(&q).is_err(), "cắt ở {cut} phải bị từ chối");
    }
    // Sửa bảng chỉ mục: offset lệch, size 0, size quá lớn, tổng sai.
    let io = h.index_offset as usize;
    let patched = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut d = full.clone();
        f(&mut d);
        std::fs::write(&q, &d).unwrap();
        Reader::open(&q).err()
    };
    assert!(patched(&|d| d[io + 16] ^= 1).is_some(), "offset lệch");
    assert!(patched(&|d| d[io + 8..io + 12].copy_from_slice(&0u32.to_le_bytes())).is_some(), "size 0");
    assert!(patched(&|d| d[io + 8..io + 12].copy_from_slice(&u32::MAX.to_le_bytes())).is_some(), "size lớn");
    assert!(patched(&|d| d[io + 12] = 0).is_some(), "khung đầu không IDR");
    // Bản gốc vẫn mở được.
    std::fs::write(&q, &full).unwrap();
    assert!(Reader::open(&q).is_ok());
    let _ = std::fs::remove_file(p);
    let _ = std::fs::remove_file(q);
}

#[test]
fn sua_byte_ngau_nhien_khong_panic() {
    let p = tmp("fuzz");
    write_sample(&p, 6);
    let full = std::fs::read(&p).unwrap();
    let q = tmp("fuzz2");
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..400 {
        let mut d = full.clone();
        for _ in 0..3 {
            let at = (next() % 600) as usize; // vùng header
            d[at] = next() as u8;
        }
        let at = d.len() - 1 - (next() % 80) as usize; // vùng bảng chỉ mục
        d[at] = next() as u8;
        std::fs::write(&q, &d).unwrap();
        if let Ok(mut r) = Reader::open(&q) {
            let mut buf = Vec::new();
            while let Ok(Some(_)) = r.read_next(&mut buf) {}
        }
    }
    let _ = std::fs::remove_file(p);
    let _ = std::fs::remove_file(q);
}

#[test]
fn split_nals_kiem_tra_bien() {
    assert!(split_nals(&[]).is_err());
    assert!(split_nals(&[1, 0]).is_err());
    assert!(split_nals(&[0, 0, 0, 0]).is_err()); // NAL rỗng
    assert!(split_nals(&[9, 0, 0, 0, 1]).is_err()); // dài hơn khung
    assert!(split_nals(&[255, 255, 255, 255, 1]).is_err());
    let two = join_nals(&[&[0x65, 1, 2], &[0x65, 3]]);
    let v = split_nals(&two).unwrap();
    assert_eq!(v, vec![&[0x65u8, 1, 2][..], &[0x65u8, 3][..]]);
}

#[test]
fn writer_tu_choi_dau_vao_sai() {
    let p = tmp("wr");
    let mut w = Writer::create(&p, info()).unwrap();
    assert!(w.add_frame(&[], true).is_err());
    assert!(w.add_frame(&[1, 2, 3], true).is_err()); // không đúng cấu trúc
    assert_eq!(w.finish().err(), Some(V2Error::EmptyFile));
    let mut w = Writer::create(&p, info()).unwrap();
    w.add_frame(&frame(1), false).unwrap(); // khung đầu không phải IDR
    assert!(w.finish().is_err());
    let mut bad = info();
    bad.sps = vec![0x68, 1]; // SPS sai loại NAL
    let mut w = Writer::create(&p, bad).unwrap();
    w.add_frame(&frame(0), true).unwrap();
    assert_eq!(w.finish().err(), Some(V2Error::BadParamSet));
    let _ = std::fs::remove_file(p);
}

#[test]
fn nhan_dien_v1_va_loi() {
    let p = tmp("detect");
    std::fs::write(&p, crate::RwpHeader::new(1920, 1080, 60, 1).encode()).unwrap();
    assert_eq!(detect(&p), Ok(Kind::V1Bc1));
    std::fs::write(&p, b"ABCDxxxx").unwrap();
    assert_eq!(detect(&p), Err(V2Error::BadMagic));
    std::fs::write(&p, b"RW").unwrap();
    assert_eq!(detect(&p), Err(V2Error::TooShort));
    let _ = std::fs::remove_file(p);
}

#[test]
fn nhay_toi_khung_va_tim_idr() {
    let p = tmp("seek");
    write_sample(&p, 23); // IDR ở 0, 5, 10, 15, 20
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.idr_at_or_before(0), 0);
    assert_eq!(r.idr_at_or_before(4), 0);
    assert_eq!(r.idr_at_or_before(5), 5);
    assert_eq!(r.idr_at_or_before(22), 20);
    assert_eq!(r.idr_at_or_before(9999), 20);
    let mut buf = Vec::new();
    for target in [17u32, 3, 22, 0, 10] {
        r.seek_to(target).unwrap();
        assert_eq!(r.position(), target);
        let (i, idr) = r.read_next(&mut buf).unwrap().unwrap();
        assert_eq!(i, target);
        assert_eq!(idr, target % 5 == 0);
        assert_eq!(buf, frame(target as usize));
    }
    assert!(r.seek_to(23).is_err());
    // Sau khi nhảy, đọc tuần tự tiếp vẫn đúng.
    r.seek_to(20).unwrap();
    for i in 20..23 {
        let (idx, _) = r.read_next(&mut buf).unwrap().unwrap();
        assert_eq!(idx, i);
        assert_eq!(buf, frame(i as usize));
    }
    assert!(r.read_next(&mut buf).unwrap().is_none());
    assert_eq!(r.header.fps_rounded(), 30);
    let _ = std::fs::remove_file(p);
}

#[test]
fn doc_header_nhanh() {
    let p = tmp("hdr-only");
    let h = write_sample(&p, 5);
    assert_eq!(read_header(&p).unwrap(), h);
    let full = std::fs::read(&p).unwrap();
    std::fs::write(&p, &full[..full.len() - 10]).unwrap();
    assert!(matches!(read_header(&p), Err(V2Error::Truncated { .. })));
    std::fs::write(&p, &full[..100]).unwrap();
    assert_eq!(read_header(&p), Err(V2Error::TooShort));
    let _ = std::fs::remove_file(p);
}

#[test]
fn single_nal_va_tai_su_dung_buf() {
    let f1 = [4u8, 0, 0, 0, 0x41, 1, 2, 3];
    assert_eq!(single_nal(&f1), Ok(Some(&f1[4..8])));
    let f2 = [2u8, 0, 0, 0, 0x41, 1, 2, 0, 0, 0, 0x41, 2];
    assert_eq!(single_nal(&f2), Ok(None));
    assert!(single_nal(&[0, 0, 0, 0]).is_err());

    let p = tmp("reuse-buf");
    let big = frame(25); // 200+ byte
    let small = [3u8, 0, 0, 0, 0x41, 0xAA, 0xBB];
    let mut w = Writer::create(&p, info()).unwrap();
    w.add_frame(&big, true).unwrap();
    w.add_frame(&small, false).unwrap();
    w.finish().unwrap();

    let mut r = Reader::open(&p).unwrap();
    let mut buf = Vec::new();
    assert_eq!(r.read_next(&mut buf).unwrap(), Some((0, true)));
    assert_eq!(buf, big);
    assert_eq!(r.read_next(&mut buf).unwrap(), Some((1, false)));
    assert_eq!(buf, small);
    let _ = std::fs::remove_file(p);
}

#[test]
fn hevc_v3_roundtrip_va_kiem_tra_vps() {
    let p = tmp("hevc-v3");
    let mut w = Writer::create(&p, info_hevc()).unwrap();
    let f0 = join_nals(&[&[20 << 1, 1, 0xAA, 0xBB]]);
    let f1 = join_nals(&[&[1 << 1, 1, 0xCC]]);
    w.add_frame(&f0, true).unwrap();
    w.add_frame(&f1, false).unwrap();
    let h = w.finish().unwrap();
    assert_eq!(h.version, VERSION_V3);
    assert!(h.is_hevc());
    assert_eq!(detect(&p), Ok(Kind::V3Hevc));
    let mut r = Reader::open(&p).unwrap();
    assert_eq!(r.header, h);
    let mut buf = Vec::new();
    assert_eq!(r.read_next(&mut buf).unwrap(), Some((0, true)));
    assert_eq!(buf, f0);
    assert_eq!(r.read_next(&mut buf).unwrap(), Some((1, false)));
    assert_eq!(buf, f1);
    let _ = std::fs::remove_file(p);
}
