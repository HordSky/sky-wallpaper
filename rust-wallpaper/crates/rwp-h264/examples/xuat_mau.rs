//! In SPS, PPS và phần đầu các slice của một file mp4 dưới dạng hex (để làm dữ liệu test).
use rwp_h264::{mp4, parse_pps, parse_slice, parse_sps};
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut f = std::fs::File::open(&a[1]).unwrap();
    let m = mp4::parse(&mut f).unwrap();
    println!("SPS {}", hex(&m.sps[0]));
    println!("PPS {}", hex(&m.pps[0]));
    let sps = parse_sps(&m.sps[0]).unwrap();
    let pps = parse_pps(&m.pps[0], &sps).unwrap();
    println!("{pps:?}");
    let mut buf = Vec::new();
    let mut fns = Vec::new();
    for i in 0..m.samples.len() {
        m.read_sample(&mut f, i, &mut buf).unwrap();
        for n in m.nals(&buf).unwrap() {
            if matches!(n[0] & 31, 1 | 5) {
                let s = parse_slice(n, &sps, &pps).unwrap();
                fns.push((s.frame_num, s.idr, s.nal_ref_idc, s.slice_type, s.first_mb));
                if i < 2 { println!("slice{} {}", i, hex(&n[..n.len().min(24)])); }
            }
        }
    }
    println!("frame_num đầu: {:?}", &fns[..8]);
    println!("frame_num quanh IDR thứ 2: {:?}", &fns[28..33]);
    println!("mọi slice first_mb=0, ref_idc!=0: {}", fns.iter().all(|f| f.4 == 0 && f.2 != 0));
}
