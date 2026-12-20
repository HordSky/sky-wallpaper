//! Test bộ đọc MP4. `mau.mp4` do libx264 tạo (64x48, 12 khung, GOP 6, không B-frame).
use rwp_h264::{mp4, parse_pps, parse_slice, parse_sps};
use std::io::Cursor;

fn mau() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mau.mp4")).unwrap()
}

#[test]
fn mau_ffmpeg_thuc_te() {
    let bytes = mau();
    let mut c = Cursor::new(&bytes);
    let m = mp4::parse(&mut c).unwrap();
    assert_eq!((m.width, m.height, m.nal_len_size, m.has_reorder), (64, 48, 4, false));
    assert_eq!(m.samples.len(), 12);
    let sync: Vec<usize> = (0..12).filter(|&i| m.samples[i].sync).collect();
    assert_eq!(sync, [0, 6]);
    assert!(m.samples.windows(2).all(|w| w[0].dts < w[1].dts));
    assert!((m.average_fps() - 30.0).abs() < 0.01, "{}", m.average_fps());

    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
assert_eq!((sps.profile_idc, sps.width, sps.height, sps.max_num_ref_frames), (100, 64, 48, 1));

    let mut buf = Vec::new();
    for i in 0..m.samples.len() {
        m.read_sample(&mut c, i, &mut buf).unwrap();
        let nals = m.nals(&buf).unwrap();
        let slice = nals.iter().find(|n| matches!(n[0] & 31, 1 | 5)).expect("mỗi mẫu có slice");
        let s = parse_slice(slice, &sps, &pps).unwrap();
        assert_eq!(s.idr, m.samples[i].sync, "mẫu {i}");
        assert_eq!(s.first_mb, 0);
    }
}

// ---- mp4 tự dựng để thử nhiều chunk, co64, không có stss ----

fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(payload);
    v
}

fn fullbox(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    bx(kind, &[&[0u8; 4][..], body].concat())
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// 5 mẫu cỡ 5, 7, 9, 11, 13; 3 chunk: (2, 2, 1 mẫu).
fn tu_dung(co64: bool, with_stss: bool) -> Vec<u8> {
let sizes = [5u32, 7, 9, 11, 13];
    let mut mdat = Vec::new();
    for (i, &sz) in sizes.iter().enumerate() {
        mdat.extend_from_slice(&(sz - 4).to_be_bytes());
        mdat.push(if i == 0 { 0x65 } else { 0x41 });
        mdat.extend(std::iter::repeat_n(0xAB, sz as usize - 5));
    }
    let ftyp = bx(b"ftyp", b"isom\0\0\0\0isom");
    let mdat_box = bx(b"mdat", &mdat);
    let base = (ftyp.len() + 8) as u64;
    let chunk_offsets = [base, base + 12, base + 12 + 20];

    let sps = [0x67u8, 100, 0, 40, 0xAC, 0xB4, 0x03, 0xC0, 0x11, 0x3F, 0x2E, 0x02, 0x20];
    let pps = [0x68u8, 0xEF, 0x3C, 0xB0];
    let mut avcc = vec![1, 100, 0, 40, 0xFF, 0xE1];
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&sps);
    avcc.push(1);
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&pps);
    let mut avc1 = vec![0u8; 78];
    avc1[24..26].copy_from_slice(&64u16.to_be_bytes());
    avc1[26..28].copy_from_slice(&48u16.to_be_bytes());
    avc1.extend(bx(b"avcC", &avcc));
    let stsd = fullbox(b"stsd", &[&u32s(&[1])[..], &bx(b"avc1", &avc1)[..]].concat());

    let mut stbl = stsd;
    stbl.extend(fullbox(b"stts", &u32s(&[1, 5, 1000])));
    stbl.extend(fullbox(b"stsz", &[&u32s(&[0, 5])[..], &u32s(&sizes)[..]].concat()));
    stbl.extend(fullbox(b"stsc", &u32s(&[2, 1, 2, 1, 3, 1, 1, 1])));
    if co64 {
        let offs: Vec<u8> = chunk_offsets.iter().flat_map(|o| o.to_be_bytes()).collect();
stbl.extend(fullbox(b"co64", &[&u32s(&[3])[..], &offs[..]].concat()));
    } else {
        let offs: Vec<u32> = chunk_offsets.iter().map(|&o| o as u32).collect();
        stbl.extend(fullbox(b"stco", &[&u32s(&[3])[..], &u32s(&offs)[..]].concat()));
    }
    if with_stss {
        stbl.extend(fullbox(b"stss", &u32s(&[2, 1, 4])));
    }
    let minf = bx(b"minf", &bx(b"stbl", &stbl));
    let mdhd = fullbox(b"mdhd", &u32s(&[0, 0, 30000, 5000, 0]));
    let hdlr = fullbox(b"hdlr", &[&[0u8; 4][..], b"vide", &[0u8; 13][..]].concat());
    let trak = bx(b"trak", &bx(b"mdia", &[mdhd, hdlr, minf].concat()));
    [ftyp, mdat_box, bx(b"moov", &trak)].concat()
}

#[test]
fn tu_dung_nhieu_chunk() {
    for co64 in [false, true] {
        let bytes = tu_dung(co64, true);
        let mut c = Cursor::new(&bytes);
        let m = mp4::parse(&mut c).unwrap();
        assert_eq!(m.samples.len(), 5);
        let offs: Vec<u64> = m.samples.iter().map(|s| s.offset).collect();
        let base = offs[0];
        assert_eq!(offs, [base, base + 5, base + 12, base + 21, base + 32], "co64={co64}");
        assert_eq!(m.samples.iter().map(|s| s.dts).collect::<Vec<_>>(), [0, 1000, 2000, 3000, 4000]);
        assert_eq!(m.samples.iter().map(|s| s.sync).collect::<Vec<_>>(), [true, false, false, true, false]);
        let mut buf = Vec::new();
        m.read_sample(&mut c, 2, &mut buf).unwrap();
        assert_eq!(buf.len(), 9);
        assert_eq!(m.nals(&buf).unwrap()[0].len(), 5);
        assert_eq!((m.sps.len(), m.pps.len(), m.width, m.height), (1, 1, 64, 48));
}
}

#[test]
fn khong_co_stss_thi_moi_mau_la_diem_vao() {
    let bytes = tu_dung(false, false);
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    assert!(m.samples.iter().all(|s| s.sync));
}

#[test]
fn tu_choi_file_xau() {
    let good = tu_dung(false, true);
    // MP4 phân mảnh
    let frag = [bx(b"ftyp", b"isom\0\0\0\0"), bx(b"moof", &[0; 8])].concat();
    assert!(mp4::parse(&mut Cursor::new(&frag)).is_err());
    // box lớn hơn file
    let mut big = good.clone();
    big[0..4].copy_from_slice(&0x7FFF_FFFFu32.to_be_bytes());
    assert!(mp4::parse(&mut Cursor::new(&big)).is_err());
    // số mẫu trong stsz lớn giả, không có dữ liệu đi kèm: phải báo lỗi, không cấp phát bừa
    let pos = good.windows(4).position(|w| w == b"stsz").unwrap() + 4 + 4 + 4; // sau tên, version, sample_size
    let mut fake = good.clone();
    fake[pos..pos + 4].copy_from_slice(&0x0FFF_FFFFu32.to_be_bytes());
    assert!(mp4::parse(&mut Cursor::new(&fake)).is_err());
    // chunk trỏ ngoài file
    let pos = good.windows(4).position(|w| w == b"stco").unwrap() + 4 + 4 + 4;
    let mut out = good.clone();
    out[pos..pos + 4].copy_from_slice(&0xFFFF_0000u32.to_be_bytes());
    assert!(mp4::parse(&mut Cursor::new(&out)).is_err());
    // rỗng
    assert!(mp4::parse(&mut Cursor::new(Vec::<u8>::new())).is_err());
}

#[test]
fn nals_khong_tin_cay() {
    let m = mp4::Mp4 { nal_len_size: 4, ..Default::default() };
    assert!(m.nals(&[0, 0, 0, 9, 1, 2]).is_err()); // dài hơn dữ liệu
    assert!(m.nals(&[0, 0, 0]).is_err()); // cụt
    assert!(m.nals(&[0, 0, 0, 0]).is_err()); // NAL rỗng
    assert!(m.nals(&[0xFF, 0xFF, 0xFF, 0xFF, 1]).is_err()); // tràn số
    assert_eq!(m.nals(&[0, 0, 0, 1, 7]).unwrap().len(), 1);
}

/// Cắt ngắn ở mọi độ dài và sửa byte ngẫu nhiên: không được panic.
#[test]
fn bi_cat_va_bi_sua_khong_panic() {
    let mut seeds = vec![mau(), tu_dung(false, true), tu_dung(true, false)];
    for bytes in &seeds {
        for n in 0..bytes.len() {
            let _ = mp4::parse(&mut Cursor::new(&bytes[..n]));
        }
    }
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut ok = 0;
    for round in 0..6000 {
        let seed = &mut seeds[round % 3];
        let orig = seed.clone();
for _ in 0..1 + next() % 4 {
            let at = (next() as usize) % seed.len();
            seed[at] = next() as u8;
        }
        let mut c = Cursor::new(&seed[..]);
        if let Ok(m) = mp4::parse(&mut c) {
            ok += 1;
            let mut buf = Vec::new();
            for i in 0..m.samples.len().min(64) {
                if m.read_sample(&mut c, i, &mut buf).is_ok() {
                    let _ = m.nals(&buf);
                }
            }
        }
        *seed = orig;
    }
    assert!(ok > 0, "ít nhất vài lần sửa nhẹ vẫn đọc được");
}
