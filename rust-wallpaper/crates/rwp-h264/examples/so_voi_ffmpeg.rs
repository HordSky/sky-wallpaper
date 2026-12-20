//! So bộ đọc MP4 của dự án với luồng Annex B do ffmpeg tách ra từ cùng file.
//! Dùng: cargo run --example so_voi_ffmpeg -- <file.mp4> <ffmpeg.h264>
use rwp_h264::{mp4, nal_units};
use std::fs::File;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut f = File::open(&a[1]).expect("mở mp4");
    let m = mp4::parse(&mut f).expect("đọc mp4");
    println!(
        "{}x{}  timescale {}  mẫu {}  điểm vào {}  fps trung bình {:.3}  NAL {} byte  reorder {}",
        m.width, m.height, m.timescale, m.samples.len(),
        m.samples.iter().filter(|s| s.sync).count(), m.average_fps(), m.nal_len_size, m.has_reorder
    );

    // phía ffmpeg: chỉ lấy NAL slice (loại 1, 5) theo thứ tự
    let h264 = std::fs::read(&a[2]).expect("đọc h264");
    let ff: Vec<&[u8]> = nal_units(&h264).into_iter().filter(|n| matches!(n[0] & 31, 1 | 5)).collect();
    let ff_ps: Vec<&[u8]> = nal_units(&h264).into_iter().filter(|n| matches!(n[0] & 31, 7 | 8)).collect();

    // phía mp4
    let mut buf = Vec::new();
    let mut mine: Vec<Vec<u8>> = Vec::new();
    let mut sync_ok = true;
    for i in 0..m.samples.len() {
        m.read_sample(&mut f, i, &mut buf).expect("đọc mẫu");
        for n in m.nals(&buf).expect("tách NAL") {
            if matches!(n[0] & 31, 1 | 5) {
                mine.push(n.to_vec());
                // cờ sync phải trùng với NAL IDR
                if (n[0] & 31 == 5) != m.samples[i].sync {
sync_ok = false;
                }
            }
        }
    }
    let same = mine.len() == ff.len() && mine.iter().zip(&ff).all(|(x, y)| x.as_slice() == *y);
    println!("slice mp4: {}  slice ffmpeg: {}  GIỐNG TỪNG BYTE: {}  cờ sync khớp IDR: {}", mine.len(), ff.len(), same, sync_ok);
    let ps_same = ff_ps.iter().any(|n| n[0] & 31 == 7 && m.sps.iter().any(|s| s.as_slice() == *n))
        && ff_ps.iter().any(|n| n[0] & 31 == 8 && m.pps.iter().any(|s| s.as_slice() == *n));
    println!("SPS/PPS trong avcC trùng luồng ffmpeg: {ps_same}");

    // dựng luồng Annex B từ chính mp4 rồi kiểm tra theo mục 6.1
    let mut stream = Vec::new();
    for n in m.sps.iter().chain(&m.pps).chain(&mine) {
        stream.extend_from_slice(&[0, 0, 0, 1]);
        stream.extend_from_slice(n);
    }
    let r = rwp_h264::check(&stream).expect("check");
    println!("check(): khung {}  IDR {}  GOP {}  vấn đề {:?}", r.pictures, r.idr, r.max_gop, r.problems);
}
