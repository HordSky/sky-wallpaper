// Test bộ đọc MP4 HEVC, bộ phân tích VPS/SPS/PPS/slice và `Checker` với luồng thật của libx265.
//
// Mẫu (256x144, 30 khung, 30 FPS, IDR ở khung 0 và 15):
// * `mau_hevc.mp4`         P-only, 1 tham chiếu. libx265 khai báo `max_dec_pic_buffering_minus1 = 2`,
//                          nên VPS/SPS được đổi đúng trường đó về 1 (cùng 3 bit `ue(v)`) cho giống luồng của
//                          bộ mã hóa phần cứng AMD. Lưu ý: ở khung 2..14 x265 đưa 2 ảnh vào RPS (bộ mã hóa AMD
//                          chỉ 1), đủ để thử cả hai nhánh. ffmpeg vẫn giải mã sạch mẫu này.
// * `mau_hevc_bframes.mp4` có B-frame (`ctts` -> `has_reorder`).
// * `mau_hevc_dpb.mp4`     P-only nhưng SPS khai báo DPB lớn (nguyên bản x265, không chỉnh).
// * `mau_hevc_scaling.mp4` như `mau_hevc.mp4` (đã chỉnh DPB) nhưng bật `scaling_list_enabled` với bảng MẶC ĐỊNH.
//
// Giá trị kỳ vọng được đối chiếu với `ffmpeg -c copy -bsf:v trace_headers` (SPS, PPS, POC, loại slice,
// RPS và số bit `st_ref_pic_set` trong slice header).
use rwp_hevc::dxva::{is_slice, surface_size, Session};
use rwp_hevc::mp4::{self, Mp4};
use rwp_hevc::{is_idr, parse_pps, parse_slice, parse_sps, parse_vps, Checker, Pps, Report, ShortTermRps, Sps};
use std::io::Cursor;

fn mau(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Đọc từng mẫu, trả về các NAL của mẫu đó (sao chép ra để dễ dùng).
fn samples(m: &Mp4, bytes: &[u8]) -> Vec<Vec<Vec<u8>>> {
    let mut c = Cursor::new(bytes);
    let mut buf = Vec::new();
    (0..m.samples.len())
        .map(|i| {
            m.read_sample(&mut c, i, &mut buf).unwrap();
            m.nals(&buf).unwrap().into_iter().map(<[u8]>::to_vec).collect()
        })
        .collect()
}

fn check(name: &str) -> (Mp4, Report) {
    let bytes = mau(name);
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let mut chk = Checker::new();
    for ps in m.vps.iter().chain(&m.sps).chain(&m.pps) {
        chk.feed(ps).unwrap();
    }
    for nals in samples(&m, &bytes) {
        for nal in &nals {
            chk.feed(nal).unwrap();
        }
    }
    let rep = chk.finish().unwrap();
    (m, rep)
}

#[test]
fn mp4_sps_pps_khop_ffmpeg() {
    let bytes = mau("mau_hevc.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    assert_eq!((m.width, m.height, m.nal_len_size, m.has_reorder), (256, 144, 4, false));
    assert_eq!(m.samples.len(), 30);
    let sync: Vec<usize> = (0..30).filter(|&i| m.samples[i].sync).collect();
    assert_eq!(sync, [0, 15]);
    assert!(m.samples.windows(2).all(|w| w[0].dts < w[1].dts));
    assert!((m.average_fps() - 30.0).abs() < 0.01, "{}", m.average_fps());

    let vps = parse_vps(&m.vps[0]).unwrap();
    assert_eq!(vps.ptl.profile_idc, 1);
    let sps = parse_sps(&m.sps[0]).unwrap();
    assert_eq!((sps.width, sps.height, sps.pic_width, sps.pic_height), (256, 144, 256, 144));
    assert_eq!((sps.ptl.profile_idc, sps.chroma_format_idc, sps.bit_depth_luma_minus8), (1, 1, 0));
    assert!(sps.ptl.progressive_source && !sps.ptl.interlaced_source);
    assert_eq!((sps.max_dec_pic_buffering_minus1, sps.max_num_reorder_pics), (1, 0));
    assert_eq!(sps.log2_max_poc_lsb_minus4, 4);
    assert_eq!((sps.log2_min_luma_cb_size_minus3, sps.log2_diff_max_min_luma_cb_size), (0, 3));
    assert_eq!((sps.log2_min_transform_size_minus2, sps.log2_diff_max_min_transform_size), (0, 3));
    assert_eq!((sps.max_transform_hierarchy_depth_inter, sps.max_transform_hierarchy_depth_intra), (0, 0));
    assert!(!sps.scaling_list_enabled && !sps.amp_enabled && !sps.pcm_enabled);
    assert!(sps.sao_enabled && sps.sps_temporal_mvp_enabled && sps.strong_intra_smoothing_enabled);
    assert!(sps.short_term_rps.is_empty() && !sps.long_term_ref_pics_present);
    assert_eq!(sps.full_range, Some(false));

    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    assert_eq!(pps.num_ref_idx_l0_default_active_minus1, 0);
    assert!(pps.sign_data_hiding_enabled && pps.cu_qp_delta_enabled && pps.weighted_pred);
    assert_eq!(pps.diff_cu_qp_delta_depth, 1);
    assert!(pps.entropy_coding_sync_enabled && !pps.tiles_enabled && !pps.scaling_list_present);
    assert!(!pps.dependent_slice_segments_enabled && !pps.output_flag_present);
}

#[test]
fn slice_poc_rps_khop_ffmpeg() {
    let bytes = mau("mau_hevc.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    for (i, nals) in samples(&m, &bytes).iter().enumerate() {
        let slice = nals.iter().find(|n| (n[0] >> 1) & 0x3F < 32).expect("mỗi mẫu có slice");
        let s = parse_slice(slice, &sps, &pps).unwrap();
        let k = i % 15; // vị trí trong GOP
        assert!(s.first_slice && !s.dependent, "mẫu {i}");
        assert_eq!(s.idr, k == 0, "mẫu {i}");
        assert_eq!(s.idr, is_idr((slice[0] >> 1) & 0x3F), "mẫu {i}");
        assert_eq!(s.idr, m.samples[i].sync, "mẫu {i}");
        if k == 0 {
            assert_eq!(s.slice_type, 2, "IDR là slice I (mẫu {i})");
            continue;
        }
        assert_eq!(s.slice_type, 1, "khung P (mẫu {i})");
        assert_eq!(s.poc_lsb, k as u32, "POC lsb (mẫu {i})");
        assert_eq!(s.num_ref_idx_l0, 1, "mẫu {i}");
        // Khung đầu sau IDR chỉ có 1 ảnh trong RPS; các khung sau x265 giữ 2 ảnh.
        let (neg, bits) = if k == 1 { (1, 6) } else { (2, 8) };
        assert_eq!(s.rps.num_negative_pics, neg, "RPS (mẫu {i})");
        assert_eq!(s.rps.num_positive_pics, 0, "mẫu {i}");
        assert!(s.rps.used[..neg as usize].iter().all(|&u| u), "mẫu {i}");
        assert!(s.rps.delta_poc[..neg as usize].iter().enumerate().all(|(j, &d)| d.abs() == j as i32 + 1), "mẫu {i}: {:?}", &s.rps.delta_poc[..2]);
        assert_eq!(s.st_rps_bits, bits, "số bit st_ref_pic_set (mẫu {i})");
    }
}

#[test]
fn checker_nhan_mau_hop_le() {
    let (m, rep) = check("mau_hevc.mp4");
    assert!(rep.problems.is_empty(), "{:?}", rep.problems);
    assert_eq!((rep.pictures, rep.idr, rep.max_gop), (30, 2, 15));
    assert_eq!(rep.pictures as usize, m.samples.len());
}

#[test]
fn checker_tu_choi_sps_khai_bao_dpb_lon() {
    let (_, rep) = check("mau_hevc_dpb.mp4");
    assert!(rep.problems.contains(&"hơn 1 khung tham chiếu"), "{:?}", rep.problems);
}

#[test]
fn phat_hien_b_frame() {
    let bytes = mau("mau_hevc_bframes.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    assert!(m.has_reorder, "ctts có sắp xếp lại khung phải được phát hiện");
    let (_, rep) = check("mau_hevc_bframes.mp4");
    assert!(rep.problems.contains(&"có sắp xếp lại khung (B-frame)"), "{:?}", rep.problems);
}

/// Hồi quy lỗi bỏ sót `slice_sao_luma_flag`/`slice_sao_chroma_flag`: khi SAO bật, bit `slice_sao_luma_flag`
/// từng bị đọc nhầm thành `num_ref_idx_active_override_flag`, làm sai `num_ref_idx_l0` (và có thể báo lỗi
/// "giá trị vượt giới hạn"). Mẫu B-frame có SAO bật, 25/30 slice dùng override và 15 slice B.
/// Cột: (slice_type, poc_lsb, số ảnh âm, số ảnh dương, num_ref_idx_l0); giá trị lấy từ ffmpeg trace_headers.
#[test]
fn slice_header_co_sao_va_override_khop_ffmpeg() {
    let want: &[(u8, u32, u8, u8, u8)] = &[
    (2, 0, 0, 0, 0),
    (1, 2, 1, 0, 1),
    (0, 1, 1, 1, 1),
    (1, 5, 2, 0, 2),
    (0, 4, 2, 1, 2),
    (0, 3, 2, 2, 2),
    (1, 7, 4, 0, 2),
    (0, 6, 3, 1, 2),
    (1, 9, 4, 0, 2),
    (0, 8, 3, 1, 2),
    (1, 11, 4, 0, 2),
    (0, 10, 3, 1, 2),
    (1, 14, 4, 0, 2),
    (0, 13, 3, 1, 2),
    (0, 12, 2, 2, 2),
    (2, 0, 0, 0, 0),
    (1, 1, 1, 0, 1),
    (1, 4, 2, 0, 2),
    (0, 3, 2, 1, 2),
    (0, 2, 2, 2, 2),
    (1, 6, 4, 0, 2),
    (0, 5, 3, 1, 2),
    (1, 8, 4, 0, 2),
    (0, 7, 3, 1, 2),
    (1, 10, 4, 0, 2),
    (0, 9, 3, 1, 2),
    (1, 13, 4, 0, 2),
    (0, 12, 3, 1, 2),
    (0, 11, 2, 2, 2),
    (1, 14, 4, 0, 2),
];
    let bytes = mau("mau_hevc_bframes.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    assert!(sps.sao_enabled, "mẫu phải bật SAO để bài kiểm tra có ý nghĩa");
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    let mut got = Vec::new();
    for nals in samples(&m, &bytes) {
        for nal in nals.iter().filter(|n| (n[0] >> 1) & 0x3F < 32) {
            let s = parse_slice(nal, &sps, &pps).unwrap();
            got.push((s.slice_type, s.poc_lsb, s.rps.num_negative_pics, s.rps.num_positive_pics, s.num_ref_idx_l0));
        }
    }
    assert_eq!(got, want);
}

/// `scaling_list_enabled` với bảng mặc định (không có dữ liệu trong SPS) không phải ma trận phẳng, mà player
/// chỉ nộp ma trận phẳng: phải bị từ chối chứ không được giải mã ra hình sai.
#[test]
fn checker_tu_choi_bang_luong_tu_mac_dinh() {
    let bytes = mau("mau_hevc_scaling.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    assert!(sps.scaling_list_enabled && !sps.scaling_list_present, "mẫu phải là bảng mặc định");
    assert_eq!(sps.max_dec_pic_buffering_minus1, 1, "DPB đã chỉnh nên đây là vi phạm duy nhất");
    let (_, rep) = check("mau_hevc_scaling.mp4");
    assert_eq!(rep.problems, ["có bảng lượng tử riêng (chưa hỗ trợ)"]);
}

fn slices_of(nals: &[Vec<u8>]) -> Vec<&[u8]> {
    nals.iter().map(Vec::as_slice).filter(|n| is_slice(n)).collect()
}

/// Mọi luồng mà `Checker` nhận thì `Session` (player dùng) phải giải mã được hết. Mẫu x265 giữ 2 ảnh trong RPS
/// nhưng `num_ref_idx_l0 = 1` và không sửa danh sách, nên chỉ ảnh gần nhất được tham chiếu (H.265 8.3.4).
/// Đồng thời các cờ `PicParams` phải điền như `dxva2_hevc.c` của FFmpeg.
#[test]
fn session_chay_het_mau_va_dien_co_giong_ffmpeg() {
    let bytes = mau("mau_hevc.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    let mut sess = Session::new(sps, pps, 4).unwrap();
    for (i, nals) in samples(&m, &bytes).iter().enumerate() {
        let pic = sess.begin_picture(&slices_of(nals), &[]).unwrap_or_else(|e| panic!("khung {i}: {e}"));
        let pp = pic.pic;
        let (format, flags) = (pp.format_and_sequence_info_flags, pp.dw_coding_setting_picture_property_flags);
        assert_eq!(format >> 13, 0, "FFmpeg để NoPicReordering/NoBiPred = 0");
        assert_eq!((flags >> 9) & 1, 1, "không có tiles: uniform_spacing được suy ra = 1");
        assert_eq!((flags >> 10) & 1, 0, "không có tiles: loop_filter_across_tiles = 0");
        assert_eq!((flags >> 18) & 1, (flags >> 16) & 1, "IntraPicFlag = IRAP");
        let list = pp.ref_pic_set_st_curr_before;
        assert_eq!(list, if i % 15 == 0 { [0xFF; 8] } else { [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF] });
        sess.finish_picture(&pic);
    }
}

/// Slice lấy RPS từ SPS: FFmpeg để `ucNumDeltaPocsOfRefRpsIdx` và số bit RPS bằng 0.
#[test]
fn rps_lay_tu_sps_khong_bao_so_delta_poc() {
    let mut used = [false; 16];
    used[0] = true;
    let mut delta_poc = [0; 16];
    delta_poc[0] = -1;
    let rps = ShortTermRps { num_negative_pics: 1, num_delta_pocs: 1, delta_poc, used, ..Default::default() };
    let sps = Sps { pic_width: 64, pic_height: 64, log2_max_poc_lsb_minus4: 4, short_term_rps: vec![rps], ..Default::default() };
    // TRAIL_R | first_slice=1, pps_id=ue(0), slice_type=ue(1)=P, poc_lsb=1 (8 bit), rps_sps_flag=1, override=0, đệm
    let nal = [0x02, 0x01, 0b1101_0000, 0b0000_1101];
    let s = parse_slice(&nal, &sps, &Pps::default()).unwrap();
    assert_eq!((s.slice_type, s.poc_lsb, s.rps.num_delta_pocs), (1, 1, 1));
    assert_eq!((s.ref_rps_num_delta_pocs, s.st_rps_bits), (0, 0));
}

/// `.rwp` chỉ lưu một PPS: PPS đổi giữa chừng mà bỏ qua thì player giải mã sai âm thầm.
#[test]
fn checker_tu_choi_pps_doi_giua_chung() {
    let bytes = mau("mau_hevc.mp4");
    let m = mp4::parse(&mut Cursor::new(&bytes)).unwrap();
    let mut other = m.pps[0].clone();
    other[2] ^= 1; // lật sign_data_hiding_enabled_flag
    let mut chk = Checker::new();
    for ps in [&m.vps[0], &m.sps[0], &m.pps[0], &m.pps[0]] {
        chk.feed(ps).unwrap();
    }
    chk.feed(&other).unwrap();
    assert!(chk.finish().unwrap().problems.contains(&"PPS đổi giữa chừng"));
}

#[test]
fn mat_giai_ma_hevc_can_boi_128() {
    assert_eq!(surface_size(1920, 1080), (1920, 1152));
    assert_eq!(surface_size(2560, 1440), (2560, 1536));
    assert_eq!(surface_size(3840, 2160), (3840, 2176));
}
