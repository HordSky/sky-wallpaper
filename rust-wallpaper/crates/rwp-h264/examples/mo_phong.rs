//! Chạy cả file mp4 qua `dxva::Session` như player sẽ làm (chưa có GPU): kiểm tra POC, tham chiếu, mặt đích.
use rwp_h264::{dxva, mp4, parse_pps, parse_sps};
fn main() {
    let path = std::env::args().nth(1).expect("đường dẫn mp4");
    let mut f = std::fs::File::open(&path).unwrap();
    let m = mp4::parse(&mut f).unwrap();
    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    let mut s = dxva::Session::new(sps, pps, 4).unwrap();
    let (mut shown, mut buf): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let (mut idr, mut max_bs, mut bad) = (0, 0usize, 0);
    let mut used = [0u32; 4];
    let mut last_poc = -1;
    for i in 0..m.samples.len() {
        m.read_sample(&mut f, i, &mut buf).unwrap();
        let nals = m.nals(&buf).unwrap();
        let slices: Vec<&[u8]> = nals.iter().copied().filter(|n| dxva::is_slice(n)).collect();
        let in_use: Vec<u8> = shown.iter().rev().take(2).copied().collect();
        let pic = s.begin_picture(&slices, &in_use).unwrap();
        let ref_before = s.reference().map(|r| r.surface);
        if !pic.idr && (Some(pic.surface) == ref_before || in_use.contains(&pic.surface)) { bad += 1; }
        if !pic.idr && pic.poc[0] != last_poc + 2 { bad += 1; }
        if pic.idr { idr += 1; }
        last_poc = pic.poc[0];
        used[pic.surface as usize] += 1;
        max_bs = max_bs.max(dxva::bitstream_len(&slices));
        s.finish_picture(&pic);
        shown.push(pic.surface);
    }
    println!("{} khung, {} IDR, bitstream lớn nhất {} byte, dùng mặt {:?}, lỗi logic {}", m.samples.len(), idr, max_bs, used, bad);
}
