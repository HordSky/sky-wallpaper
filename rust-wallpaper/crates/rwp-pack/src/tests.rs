use super::*;

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn mac_dinh_la_1080p_tu_dong() {
    let s = parse_pack_spec(&[]).unwrap();
    assert_eq!(s, PackSpec { size: Some((1920, 1080)), codec: CodecArg::Auto });
}

#[test]
fn doc_preset_va_codec_theo_thu_tu_tuy_y() {
    let a = parse_pack_spec(&v(&["4k", "hevc"])).unwrap();
    let b = parse_pack_spec(&v(&["HEVC", "4K"])).unwrap();
    assert_eq!(a, b);
    assert_eq!(a, PackSpec { size: Some((3840, 2160)), codec: CodecArg::Hevc });
    assert_eq!(parse_pack_spec(&v(&["2k", "h264"])).unwrap().size, Some((2560, 1440)));
    assert_eq!(parse_pack_spec(&v(&["720p"])).unwrap().size, Some((1280, 720)));
    assert_eq!(parse_pack_spec(&v(&["native"])).unwrap().size, None);
}

#[test]
fn kich_thuoc_tu_nhap_va_gioi_han() {
    assert_eq!(parse_pack_spec(&v(&["2560x1440"])).unwrap().size, Some((2560, 1440)));
    assert!(parse_pack_spec(&v(&["64x64"])).is_err());
    assert!(parse_pack_spec(&v(&["8000x4500"])).is_err());
    assert!(parse_pack_spec(&v(&["abc"])).is_err());
}

#[test]
fn khong_cho_chon_trung() {
    assert!(parse_pack_spec(&v(&["4k", "2k"])).is_err());
    assert!(parse_pack_spec(&v(&["h264", "hevc"])).is_err());
}
