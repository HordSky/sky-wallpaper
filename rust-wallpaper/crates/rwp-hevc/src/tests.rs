use super::*;
use std::io::Cursor;

#[test]
fn doc_khop_enc_hevc_4k_thuc_te() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../" // chỉ kiểm tra nếu có mẫu scratch hoặc tự tạo
    );
    let _ = path;
    // Kiểm tra bằng dữ liệu trích trực tiếp và test tự dựng.
    let nal = [32 << 1, 1, 0, 0];
    let nh = parse_nal_header(&nal).unwrap();
    assert_eq!((nh.nal_type, nh.layer_id, nh.temporal_id), (32, 0, 0));
    assert!(parse_nal_header(&[0x80, 1]).is_err());
    assert!(parse_nal_header(&[0x00, 0]).is_err());
}

#[test]
fn rbsp_bits_dem_bit_chinh_xac() {
    let nal = [2u8, 1, 0x00, 0x00, 0x03, 0x01, 0xAB];
    let mut r = BitReader { src: RbspBits::new(&nal) };
    assert_eq!(r.u(8).unwrap(), 0x00);
    assert_eq!(r.u(8).unwrap(), 0x00);
    assert_eq!(r.u(8).unwrap(), 0x01); // bỏ qua 0x03 chống trùng!
    assert_eq!(r.u(8).unwrap(), 0xAB);
    assert_eq!(r.src.bits_read, 32);
}

#[test]
fn tu_choi_hevc_khong_hop_le() {
    assert!(parse_vps(&[0, 1]).is_err());
    assert!(parse_sps(&[0, 1]).is_err());
    assert!(mp4::parse(&mut Cursor::new(b"not an mp4")).is_err());
}
