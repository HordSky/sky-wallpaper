//! Công cụ kiểm tra trên Linux/Windows.
//!   rwp2_tool pack <vao.mp4> <ra.rwp>      chuyển mp4 H.264 sang .rwp v2
//!   rwp2_tool annexb <vao.rwp> <ra.h264>   dựng lại luồng Annex B (để ffmpeg giải mã đối chiếu)
use rwp_common::v2::{self, Reader};
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match (a.get(1).map(String::as_str), a.get(2), a.get(3)) {
        (Some("pack"), Some(i), Some(o)) => {
            let cancel = Arc::new(AtomicBool::new(false));
            match rwp_compiler::mp4_to_rwp2(i.as_ref(), o.as_ref(), &cancel, |_| {}) {
                Ok(s) => println!(
                    "OK: {} khung, {:.3} FPS, {} IDR, khung lớn nhất {} byte, file {} byte",
                    s.frame_count, s.fps, s.idr, s.max_frame, s.bytes
                ),
                Err(e) => println!("LỖI: {e}"),
            }
        }
        (Some("annexb"), Some(i), Some(o)) => {
            let mut r = Reader::open(i.as_ref()).expect("mở .rwp");
            let mut out = std::io::BufWriter::new(std::fs::File::create(o).expect("tạo file"));
            let (sps, pps) = (r.header.sps.clone(), r.header.pps.clone());
            let mut buf = Vec::new();
            while let Some((_, idr)) = r.read_next(&mut buf).expect("đọc khung") {
                if idr {
                    for ps in [&sps, &pps] {
                        out.write_all(&[0, 0, 0, 1]).unwrap();
                        out.write_all(ps).unwrap();
                    }
                }
                for nal in v2::split_nals(&buf).expect("tách NAL") {
                    out.write_all(&[0, 0, 0, 1]).unwrap();
                    out.write_all(nal).unwrap();
                }
            }
        }
        _ => println!("Cách dùng: rwp2_tool pack <vao.mp4> <ra.rwp> | annexb <vao.rwp> <ra.h264>"),
    }
}
