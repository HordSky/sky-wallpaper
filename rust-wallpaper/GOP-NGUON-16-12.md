# Ghép mã nguồn đầy đủ, 16/12/2026

Nền: `sky-wallpaper-hevc2.zip` (cả cây, 157 tệp, ngày 14/12). Các bản sửa sau đó đè lên theo thời điểm sửa mới nhất:

| Tệp | Lấy từ |
|---|---|
| `crates/rwp-player/src/app.rs` | sky-wallpaper-code-moi-nhat (15/12 02:51) |
| `crates/rwp-common/src/ipc.rs` | sky-wallpaper-code-moi-nhat (15/12 02:51) |
| `crates/rwp-studio/src/sys.rs` | sky-wallpaper-gop-da-sua (15/12 11:39, đã sửa `.get()` thành `.join()`) |
| `crates/rwp-studio/icon.rgba` | sky-wallpaper-logo-moi (15/12 11:46) |
| `crates/rwp-studio/src/worker.rs` | sky-wallpaper-den-bo-bc1 (15/12 11:59) |
| `crates/rwp-studio/src/app.rs` | sky-wallpaper-den-bo-bc1 (16/12 10:27) |
| `crates/rwp-studio/Cargo.toml` | tự thêm các feature windows: Foundation, Storage, Storage_Streams, System_UserProfile, Win32_UI_Shell |

## Chưa có trong bản ghép
- `sky-wallpaper-bc1-xoa-het.zip` (player và Studio từ chối file BC1 cũ) chưa được gửi, nên chưa nằm trong cây này.

## Lưu ý
- CHƯA biên dịch (không có Rust ở nơi ghép). Mới kiểm tra tĩnh: tham chiếu giữa các tệp, tệp `mod`, thành viên workspace đều khớp.
- Đừng giải nén đè lên thư mục đang build trên máy: các tệp trong zip này có thể cũ hơn bản trên máy.
