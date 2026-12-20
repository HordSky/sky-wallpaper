// Mẫu tạo bằng libx264; giá trị mong đợi lấy từ `ffmpeg -bsf:v trace_headers`.
// Slice chỉ giữ 20 byte đầu, đủ cho phần header.
use super::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn annexb(nals: &[&str]) -> Vec<u8> {
    nals.iter().flat_map(|n| [vec![0, 0, 0, 1], hex(n)].concat()).collect()
}

// 1920x1080, không B-frame, 1 khung tham chiếu
const SPS: &str = "67640028acb403c0113f2e0220000003002000000781e30654";
const PPS: &str = "68ef3cb0";
const IDR: &str = "65888411ffd2acfdd09bd9d0bf8df7f38368a63e";
const P1: &str = "419a2622bfccd478bf92fa3b76a76d54b3c7f131";
const P2: &str = "419a46233f44afaff71f5fa768fee71752c6ad73";

#[test]
fn luong_dat_yeu_cau() {
    let r = check(&annexb(&[SPS, PPS, IDR, P1, P2])).unwrap();
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!((r.pictures, r.idr, r.max_gop), (3, 1, 3));
    let s = r.sps.unwrap();
    assert_eq!((s.width, s.height, s.height_in_mbs), (1920, 1080, 68));
    assert_eq!((s.level_idc, s.poc_type, s.max_num_ref_frames), (40, 2, 1));
}

#[test]
fn slice_p() {
    let sps = parse_sps(&hex(SPS)).unwrap();
    let pps = parse_pps(&hex(PPS), &sps).unwrap();
    assert!(pps.entropy_coding_mode && pps.weighted_pred && pps.transform_8x8_mode);
    let s = parse_slice(&hex(P2), &sps, &pps).unwrap();
    assert_eq!((s.slice_type, s.frame_num, s.num_ref_idx_l0, s.mmco), (0, 2, 1, false));
}

#[test]
fn phat_hien_b_frame() {
    let nals = [
        "6764000dacd94141fb0110000003001000000303c0f1429960",
        "68ebef300c",
        "6588840057d3d666e7691ca1b52d80eff7db80ef",
        "419a236c421fd53888ffda77c9fd291fb0f52dba",
        "419e41788efffecae436bb971fc994c71b0872e5",
        "019e626a421ffeec4af531ae802692382707e7b9",
    ];
    let sps = parse_sps(&hex(nals[0])).unwrap();
    let pps = parse_pps(&hex(nals[1]), &sps).unwrap();
    assert_eq!((sps.width, sps.height, sps.poc_type, sps.max_num_ref_frames), (320, 240, 0, 4));
    assert_eq!((pps.num_ref_idx_l0, pps.weighted_bipred_idc, pps.scaling_matrix), (3, 2, true));
    let p = parse_slice(&hex(nals[3]), &sps, &pps).unwrap();
    assert_eq!((p.frame_num, p.poc_lsb, p.num_ref_idx_l0), (1, 6, 1));
    let b = parse_slice(&hex(nals[5]), &sps, &pps).unwrap();
    assert_eq!((b.slice_type, b.nal_ref_idc, b.frame_num, b.poc_lsb), (1, 0, 3, 4));
    assert!(check(&annexb(&nals)).unwrap().problems.contains(&"có B-frame"));
}

#[test]
fn bang_luong_tu_va_mau() {
    let sps = parse_sps(&hex("6764000dacd94141fb016e02020280000003008000001e078a14cb")).unwrap();
    assert_eq!((sps.full_range, sps.matrix), (Some(true), Some(1)));
    let pps = parse_pps(&hex("68efb34c4a3a3b087118a8a2100430802134"), &sps).unwrap();
    assert!(pps.scaling_matrix);
    assert_eq!((pps.chroma_qp_index_offset, pps.second_chroma_qp_index_offset), (3, 3));
}

#[test]
fn du_lieu_cut_khong_panic() {
    let full = hex(SPS);
    for n in 0..full.len() {
        let _ = parse_sps(&full[..n]);
    }
    assert!(parse_sps(&full[..4]).is_err());
    assert!(parse_sps(&[0x67, 100, 0, 40, 0, 0, 0, 0, 0, 0]).is_err());
}

/// Sửa byte ngẫu nhiên trong SPS, PPS, slice thật: không được panic hay treo.
#[test]
fn du_lieu_bi_sua_khong_panic() {
    let sps0 = parse_sps(&hex(SPS)).unwrap();
    let pps0 = parse_pps(&hex(PPS), &sps0).unwrap();
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..20_000 {
        for (src, kind) in [(SPS, 0), (PPS, 1), (IDR, 2), (P1, 2), (P2, 2)] {
            let mut d = hex(src);
            for _ in 0..1 + next() % 3 {
                let at = (next() as usize) % d.len();
                d[at] = next() as u8;
            }
            match kind {
                0 => {
                    let _ = parse_sps(&d);
                }
                1 => {
                    let _ = parse_pps(&d, &sps0);
                }
                _ => {
                    let _ = parse_slice(&d, &sps0, &pps0);
                }
            }
}
        let mut stream = annexb(&[SPS, PPS, IDR, P1]);
        let stream_at = (next() as usize) % stream.len();
        stream[stream_at] = next() as u8;
        let _ = check(&stream);
    }
}

#[test]
fn rbsp_bits_khop_tung_bit_voi_rbsp() {
    let samples = [
        hex(SPS),
        hex(PPS),
        hex(IDR),
        vec![0x41, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x03, 0x00, 0x00, 0x00, 0x03, 0x9a, 0xff],
        vec![0x65, 0x00, 0x00, 0x03],
        vec![0x41],
    ];
    for nal in &samples {
        let expected = rbsp(nal);
        let mut r = BitReader { src: RbspBits::new(nal) };
        let mut got = Vec::new();
        while let Ok(b0) = r.u(8) {
            got.push(b0 as u8);
        }
        assert_eq!(got, expected);
    }
}

#[test]
fn chap_nhan_720p_va_2k_tu_choi_qua_nho() {
    let mut c = Checker::new();
    // mau.mp4 SPS 64x48 phải bị từ chối vì quá nhỏ (< 128)
    let mau = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mau.mp4")).unwrap();
    let m = mp4::parse(&mut std::io::Cursor::new(&mau)).unwrap();
    c.feed(&m.sps[0]).unwrap();
    c.feed(&m.pps[0]).unwrap();
    let mut buf = Vec::new();
    m.read_sample(&mut std::io::Cursor::new(&mau), 0, &mut buf).unwrap();
    for n in m.nals(&buf).unwrap() {
        c.feed(n).unwrap();
    }
    assert!(!c.finish().unwrap().problems.is_empty());
}
