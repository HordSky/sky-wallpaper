use super::*;
use crate::{mp4, parse_pps, parse_sps};
use std::io::Cursor;
use std::mem::{offset_of, size_of};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

// Lấy từ video do rwp-spike (Media Foundation trên máy người dùng) mã hóa: 1920x1080, CAVLC.
const SPS: &str = "67640028ac2b403c0113f2e022000003000200000300781b41108d40";
const PPS: &str = "68ce3c30";
const IDR: &str = "6588804bfffff04514000407bfafbddf7abefbefbffd7027";
const P1: &str = "619a03978ce5eee6e4abef9bc2260e26a27c922c3f43f93a";

fn session() -> Session {
    let sps = parse_sps(&hex(SPS)).unwrap();
    let pps = parse_pps(&hex(PPS), &sps).unwrap();
    Session::new(sps, pps, 4).unwrap()
}

// ---- Bố cục cấu trúc: số liệu lấy từ sizeof/offsetof do mingw-gcc tính trên dxva.h ----

#[test]
fn bo_cuc_khop_dxva_h() {
assert_eq!(size_of::<PicParams>(), 1040);
    assert_eq!(size_of::<Qmatrix>(), 224);
    assert_eq!(size_of::<SliceShort>(), 10);

    let expect = [
        (offset_of!(PicParams, frame_width_in_mbs_minus1), 0),
        (offset_of!(PicParams, frame_height_in_mbs_minus1), 2),
        (offset_of!(PicParams, curr_pic), 4),
        (offset_of!(PicParams, num_ref_frames), 5),
        (offset_of!(PicParams, bit_fields), 6),
        (offset_of!(PicParams, bit_depth_luma_minus8), 8),
        (offset_of!(PicParams, bit_depth_chroma_minus8), 9),
        (offset_of!(PicParams, reserved16_bits), 10),
        (offset_of!(PicParams, status_report_feedback_number), 12),
        (offset_of!(PicParams, ref_frame_list), 16),
        (offset_of!(PicParams, curr_field_order_cnt), 32),
        (offset_of!(PicParams, field_order_cnt_list), 40),
        (offset_of!(PicParams, pic_init_qs_minus26), 168),
        (offset_of!(PicParams, chroma_qp_index_offset), 169),
        (offset_of!(PicParams, second_chroma_qp_index_offset), 170),
        (offset_of!(PicParams, continuation_flag), 171),
        (offset_of!(PicParams, pic_init_qp_minus26), 172),
        (offset_of!(PicParams, num_ref_idx_l0_active_minus1), 173),
        (offset_of!(PicParams, num_ref_idx_l1_active_minus1), 174),
        (offset_of!(PicParams, reserved8_bits_a), 175),
        (offset_of!(PicParams, frame_num_list), 176),
        (offset_of!(PicParams, used_for_reference_flags), 208),
        (offset_of!(PicParams, non_existing_frame_flags), 212),
        (offset_of!(PicParams, frame_num), 214),
        (offset_of!(PicParams, log2_max_frame_num_minus4), 216),
        (offset_of!(PicParams, pic_order_cnt_type), 217),
        (offset_of!(PicParams, log2_max_pic_order_cnt_lsb_minus4), 218),
(offset_of!(PicParams, delta_pic_order_always_zero_flag), 219),
        (offset_of!(PicParams, direct_8x8_inference_flag), 220),
        (offset_of!(PicParams, entropy_coding_mode_flag), 221),
        (offset_of!(PicParams, pic_order_present_flag), 222),
        (offset_of!(PicParams, num_slice_groups_minus1), 223),
        (offset_of!(PicParams, slice_group_map_type), 224),
        (offset_of!(PicParams, deblocking_filter_control_present_flag), 225),
        (offset_of!(PicParams, redundant_pic_cnt_present_flag), 226),
        (offset_of!(PicParams, reserved8_bits_b), 227),
        (offset_of!(PicParams, slice_group_change_rate_minus1), 228),
        (offset_of!(PicParams, slice_group_map), 230),
        (offset_of!(Qmatrix, lists_4x4), 0),
        (offset_of!(Qmatrix, lists_8x8), 96),
        (offset_of!(SliceShort, bs_nal_unit_data_location), 0),
        (offset_of!(SliceShort, slice_bytes_in_buffer), 4),
        (offset_of!(SliceShort, bad_slice_chopping), 8),
    ];
    for (i, (got, want)) in expect.iter().enumerate() {
        assert_eq!(got, want, "mục {i}");
    }
}

#[test]
fn as_bytes_dung_kich_thuoc_va_vi_tri() {
    let pp = PicParams {
        frame_height_in_mbs_minus1: 0x0143,
        frame_num: 0xA1B2,
curr_field_order_cnt: [1, -2],
        ..PicParams::default()
    };
    let b = pp.as_bytes();
    assert_eq!(b.len(), 1040);
    assert_eq!(&b[2..4], &[0x43, 0x01]); // little endian
    assert_eq!(&b[214..216], &[0xB2, 0xA1]);
assert_eq!(&b[32..40], &[1, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF]);
    assert!(b[16..32].iter().all(|&x| x == 0xFF), "ref_frame_list mặc định là 0xFF (không dùng)");
    let q = flat_qmatrix();
    assert_eq!(q.as_bytes().len(), 224);
    assert!(q.as_bytes().iter().all(|&x| x == 16));
}

// ---- POC ----

fn slice(frame_num: u32, idr: bool, ref_idc: u8) -> Slice {
    Slice { frame_num, idr, nal_ref_idc: ref_idc, ..Slice::default() }
}

#[test]
fn poc_kieu_2() {
    let sps = Sps { poc_type: 2, log2_max_frame_num: 4, ..Sps::default() };
    let mut p = PocState::default();
    assert_eq!(p.next(&sps, &slice(0, true, 3)).unwrap(), [0, 0]);
    assert_eq!(p.next(&sps, &slice(1, false, 3)).unwrap(), [2, 2]);
    assert_eq!(p.next(&sps, &slice(2, false, 3)).unwrap(), [4, 4]);
    // khung không tham chiếu: 2*frame_num - 1
    assert_eq!(p.next(&sps, &slice(3, false, 0)).unwrap(), [5, 5]);
    for n in 4..16 {
        p.next(&sps, &slice(n, false, 3)).unwrap();
    }
    // frame_num quay vòng 15 -> 0: FrameNumOffset tăng 16
    assert_eq!(p.next(&sps, &slice(0, false, 3)).unwrap(), [32, 32]);
    assert_eq!(p.next(&sps, &slice(1, false, 3)).unwrap(), [34, 34]);
    // IDR đặt lại
    assert_eq!(p.next(&sps, &slice(0, true, 3)).unwrap(), [0, 0]);
}
#[test]
fn poc_kieu_0_quay_vong_lsb() {
    let sps = Sps { poc_type: 0, log2_max_poc_lsb: 4, ..Sps::default() }; // lsb 0..15
    let mut p = PocState::default();
    let at = |lsb: u32, idr: bool| Slice { poc_lsb: lsb, idr, nal_ref_idc: 3, ..Slice::default() };
    assert_eq!(p.next(&sps, &at(0, true)).unwrap(), [0, 0]);
    for lsb in [2, 4, 6, 8, 10, 12, 14] {
        assert_eq!(p.next(&sps, &at(lsb, false)).unwrap(), [lsb as i32; 2]);
    }
    // lsb về 0 sau 14: msb tăng 16
    assert_eq!(p.next(&sps, &at(0, false)).unwrap(), [16, 16]);
    assert_eq!(p.next(&sps, &at(2, false)).unwrap(), [18, 18]);
    // delta_poc_bottom cộng vào trường dưới
    let mut with_delta = at(4, false);
    with_delta.delta_poc_bottom = 1;
    assert_eq!(p.next(&sps, &with_delta).unwrap(), [20, 21]);
}

#[test]
fn poc_kieu_1_bi_tu_choi() {
    let sps = Sps { poc_type: 1, ..Sps::default() };
    assert!(PocState::default().next(&sps, &slice(0, true, 3)).is_err());
}

// ---- Phiên giải mã trên dữ liệu thật ----

#[test]
fn idr_roi_p_dien_dung_tham_so() {
    let mut s = session();
    let (idr, p1) = (hex(IDR), hex(P1));

    let a = s.begin_picture(&[&idr], &[]).unwrap();
assert_eq!((a.surface, a.idr, a.is_ref, a.intra, a.poc, a.frame_num), (0, true, true, true, [0, 0], 0));
    let pp = a.pic;
    // IDR: chroma 4:2:0, tham chiếu, liên tiếp, frame_mbs_only, level>=3.1, ảnh nội
    assert_eq!({ pp.bit_fields }, 0xD850);
    assert_eq!(
        ({ pp.frame_width_in_mbs_minus1 }, { pp.frame_height_in_mbs_minus1 }, pp.curr_pic, pp.num_ref_frames),
        (119, 67, 0, 1)
    );
    assert_eq!(pp.ref_frame_list, [0xFF; 16], "IDR không có tham chiếu");
    assert_eq!(({ pp.used_for_reference_flags }, { pp.status_report_feedback_number }, { pp.reserved16_bits }), (0, 1, 3));
    assert_eq!((pp.entropy_coding_mode_flag, pp.deblocking_filter_control_present_flag, pp.continuation_flag), (0, 1, 1));
    assert_eq!((pp.pic_order_cnt_type, pp.log2_max_frame_num_minus4, pp.direct_8x8_inference_flag), (2, 4, 1));
    assert_eq!((pp.num_ref_idx_l0_active_minus1, pp.num_ref_idx_l1_active_minus1, pp.pic_init_qp_minus26), (0, 0, 0));
    s.finish_picture(&a);
    assert_eq!(s.reference().unwrap().surface, 0);

    // P: tham chiếu mặt 0; đích phải khác mặt 0 và khác mặt đang hiện (0)
    let b = s.begin_picture(&[&p1], &[0]).unwrap();
    let pp = b.pic;
    assert_eq!((b.surface, b.idr, b.intra, b.poc, b.frame_num), (1, false, false, [2, 2], 1));
    assert_eq!({ pp.bit_fields }, 0x5850, "khung P: bỏ cờ ảnh nội");
    assert_eq!(pp.ref_frame_list[0], 0);
    assert!(pp.ref_frame_list[1..].iter().all(|&x| x == 0xFF));
    assert_eq!(({ pp.field_order_cnt_list }[0], { pp.frame_num_list }[0]), ([0, 0], 0));
    assert_eq!(({ pp.used_for_reference_flags }, { pp.frame_num }, { pp.status_report_feedback_number }), (0b11, 1, 2));
    assert_eq!({ pp.curr_field_order_cnt }, [2, 2]);
}

#[test]
fn khong_co_tham_chieu_thi_bao_loi() {
    let mut s = session();
    assert!(s.begin_picture(&[&hex(P1)], &[]).is_err(), "P đầu tiên không có IDR");
let mut s = session();
    let a = s.begin_picture(&[&hex(IDR)], &[]).unwrap();
    s.finish_picture(&a);
    s.reset();
    assert!(s.begin_picture(&[&hex(P1)], &[0]).is_err(), "sau reset phải bắt đầu từ IDR");
    assert!(s.begin_picture(&[&hex(IDR)], &[]).is_ok());
}

#[test]
fn chon_mat_khong_trung_tham_chieu_va_hai_mat_dang_hien() {
    let mut s = session();
    let mut shown: Vec<u8> = Vec::new(); // các mặt vừa hiển thị, mới nhất ở cuối
let mut ref_surface: Option<u8> = None;
    let (idr, p1) = (hex(IDR), hex(P1));
    let mut used = [0u32; 4];
    for i in 0..40 {
        let nal = if i == 0 || i == 20 { &idr } else { &p1 };
        let in_use: Vec<u8> = shown.iter().rev().take(2).copied().collect();
        let pic = s.begin_picture(&[nal], &in_use).unwrap();
        assert!(!in_use.contains(&pic.surface), "khung {i}: ghi đè mặt màn hình còn đọc");
        if !pic.idr {
            assert_ne!(Some(pic.surface), ref_surface, "khung {i}: ghi đè mặt tham chiếu");
            assert_eq!(Some(pic.pic.ref_frame_list[0]), ref_surface);
        }
        s.finish_picture(&pic);
        used[pic.surface as usize] += 1;
        shown.push(pic.surface);
        ref_surface = Some(pic.surface);
    }
    // khung tham chiếu luôn là mặt vừa hiện nên luân phiên 3 mặt; mặt thứ 4 dành cho khung không tham chiếu
    assert!(used.iter().filter(|&&n| n > 0).count() >= 3, "luân phiên ít nhất 3 mặt: {used:?}");
    // chỉ còn 3 mặt thì hết chỗ khi cần tránh 2 mặt hiển thị + 1 mặt tham chiếu
    let mut s3 = Session::new(
        parse_sps(&hex(SPS)).unwrap(),
        parse_pps(&hex(PPS), &parse_sps(&hex(SPS)).unwrap()).unwrap(),
        3,
    )
    .unwrap();
    let a = s3.begin_picture(&[&idr], &[]).unwrap();
    s3.finish_picture(&a);
    assert!(s3.begin_picture(&[&p1], &[1, 2]).is_err());
}

#[test]
fn tu_choi_luong_khong_ho_tro() {
    let sps = parse_sps(&hex(SPS)).unwrap();
    let pps = parse_pps(&hex(PPS), &sps).unwrap();
assert!(Session::new(sps.clone(), pps.clone(), 2).is_err(), "ít hơn 3 mặt");
    assert!(Session::new(Sps { max_num_ref_frames: 2, ..sps.clone() }, pps.clone(), 4).is_err());
    assert!(Session::new(Sps { poc_type: 1, ..sps.clone() }, pps.clone(), 4).is_err());
    assert!(Session::new(Sps { scaling_matrix: true, ..sps.clone() }, pps.clone(), 4).is_err());
    assert!(Session::new(Sps { frame_mbs_only: false, ..sps }, pps, 4).is_err());
}

/// Chạy cả `mau.mp4` (libx264, GOP 6) qua phiên giải mã như player sẽ làm.
#[test]
fn chay_het_mau_mp4() {
    let bytes = include_bytes!("../../tests/mau.mp4");
    let mut c = Cursor::new(&bytes[..]);
    let m = mp4::parse(&mut c).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    let mut s = Session::new(sps, pps, 4).unwrap();
    let (mut shown, mut buf): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    for i in 0..m.samples.len() {
        m.read_sample(&mut c, i, &mut buf).unwrap();
        let nals = m.nals(&buf).unwrap();
        let slices: Vec<&[u8]> = nals.iter().copied().filter(|n| is_slice(n)).collect();
        let in_use: Vec<u8> = shown.iter().rev().take(2).copied().collect();
        let pic = s.begin_picture(&slices, &in_use).unwrap();
        assert_eq!(pic.idr, m.samples[i].sync, "mẫu {i}");
        let fn_in_gop = (i % 6) as u32;
        assert_eq!(pic.frame_num, fn_in_gop, "mẫu {i}");
        assert_eq!(pic.poc, [2 * fn_in_gop as i32; 2], "mẫu {i}");
        s.finish_picture(&pic);
        shown.push(pic.surface);
    }
}

// ---- Bộ đệm bitstream ----
#[test]
fn bitstream_slice_ngan() {
    let a: Vec<u8> = (1..=100).collect();
    let b: Vec<u8> = (101..=150).collect();
    assert_eq!(bitstream_len(&[&a, &b]), 256); // 103 + 53 = 156, đệm 100 -> 256
    let mut dst = vec![0xEEu8; 300];
    let (len, ctrl) = write_bitstream(&mut dst, &[&a, &b]).unwrap();
    assert_eq!(len, 256);
    assert_eq!(len % 128, 0);
assert_eq!(&dst[..3], &[0, 0, 1]);
    assert_eq!(&dst[3..103], &a[..]);
    assert_eq!(&dst[103..106], &[0, 0, 1]);
    assert_eq!(&dst[106..156], &b[..]);
    assert!(dst[156..256].iter().all(|&x| x == 0), "phần đệm phải là 0");
    assert_eq!(dst[256], 0xEE, "không ghi quá phần cần");
    assert_eq!(ctrl.len(), 2);
    let c0 = ctrl[0];
    let c1 = ctrl[1];
    assert_eq!(({ c0.bs_nal_unit_data_location }, { c0.slice_bytes_in_buffer }, { c0.bad_slice_chopping }), (0, 103, 0));
    assert_eq!(({ c1.bs_nal_unit_data_location }, { c1.slice_bytes_in_buffer }), (103, 53 + 100), "slice cuối gồm cả phần đệm");
}

/// Dữ liệu vừa tròn 128 byte vẫn đệm thêm 128 byte 0, đúng như FFmpeg.
#[test]
fn bitstream_vua_tron_128_van_dem_them_nhu_ffmpeg() {
    let a = vec![7u8; 125]; // 3 + 125 = 128
    assert_eq!(bitstream_len(&[&a]), 256);
    let mut dst = vec![0xEEu8; 256];
    let (len, ctrl) = write_bitstream(&mut dst, &[&a]).unwrap();
    assert_eq!(len, 256);
    assert_eq!({ ctrl[0].slice_bytes_in_buffer }, 256);
    assert!(dst[128..].iter().all(|&x| x == 0));
}

/// Vùng nhớ driver cấp ít chỗ hơn mức đệm thì đệm đến hết chỗ, không báo lỗi (như FFmpeg).
#[test]
fn bitstream_dem_bi_gioi_han_boi_cho_trong() {
    let a = vec![7u8; 125];
    let mut dst = vec![0xEEu8; 128];
    let (len, ctrl) = write_bitstream(&mut dst, &[&a]).unwrap();
    assert_eq!((len, { ctrl[0].slice_bytes_in_buffer }), (128, 128));
let b = vec![1u8; 10];
    let mut dst = vec![0xEEu8; 200]; // cần 128, đệm 115 -> còn dư
    let (len, _) = write_bitstream(&mut dst, &[&b]).unwrap();
    assert_eq!(len, 128);
    assert_eq!(dst[128], 0xEE);
    let mut dst = vec![0xEEu8; 100]; // đệm bị cắt: 13 + đệm tối đa 87 = 100
    let (len, ctrl) = write_bitstream(&mut dst, &[&b]).unwrap();
    assert_eq!((len, { ctrl[0].slice_bytes_in_buffer }), (100, 100));
}

#[test]
fn bitstream_tu_choi_dau_vao_xau() {
    let a = vec![1u8; 10];
    assert!(write_bitstream(&mut [0u8; 12], &[&a]).is_err(), "nhỏ hơn dữ liệu thô 13 byte");
    assert!(write_bitstream(&mut [0u8; 128], &[]).is_err());
    assert!(write_bitstream(&mut [0u8; 128], &[&[]]).is_err());
}
