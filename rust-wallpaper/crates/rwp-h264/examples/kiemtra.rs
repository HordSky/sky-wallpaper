//! Công cụ dòng lệnh chạy trên Linux/Windows: kiểm tra một luồng H.264 Annex B.
//! Dùng: cargo run --example kiemtra -- <file.h264>
fn main() {
    let path = std::env::args().nth(1).expect("cần đường dẫn file .h264 (Annex B)");
    let data = std::fs::read(&path).expect("không đọc được file");
    match rwp_h264::check(&data) {
        Ok(r) => {
            println!("{:#?}", r.sps);
            println!("số khung: {}, IDR: {}, GOP dài nhất: {}", r.pictures, r.idr, r.max_gop);
            if r.problems.is_empty() {
                println!("KẾT QUẢ: đạt yêu cầu");
            } else {
                println!("KẾT QUẢ: KHÔNG đạt: {:?}", r.problems);
            }
        }
        Err(e) => println!("LỖI đọc luồng: {e}"),
    }
}
