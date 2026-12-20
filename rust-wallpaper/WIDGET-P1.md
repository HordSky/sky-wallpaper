# Widget giai đoạn 1 (đồng hồ offline), 18/12/2026

## Trạng thái kiểm chứng
- ĐÃ làm: `cargo check --workspace --target x86_64-pc-windows-msvc` qua (toolchain Rust 1.100.1 cài trong môi trường AI, chỉ kiểm kiểu/mượn, không liên kết, không chạy). Cây ghép (player, Studio, compiler...) cũng qua.
- ĐÃ làm: chạy thử trên Linux phần logic thuần (đọc 3 skin JSON, thay `{HH}:{mm}`..., tách màu `#RRGGBBAA`, đọc `widgets.json`).
- ĐÃ làm: ảnh xem trước hình học (bản port Python của phần SDF; chữ chỉ để hình dung).
- CHƯA làm: chạy thật trên Windows, đo RAM/CPU, thử thứ tự cửa sổ (xem "Rủi ro").

## Thành phần
- `crates/rwp-widget` (tiến trình riêng, `rwp-widget.exe`): cửa sổ layered trong suốt từng điểm ảnh (`UpdateLayeredWindow`), chuột xuyên qua, vẽ hình bằng SDF tự viết + chữ bằng GDI (Segoe UI hệ thống). Không nạp Direct2D/GDI+.
  - Skin: `%LOCALAPPDATA%\RustWallpaper\widgets\skins\*.json` (3 skin mẫu được ghi ra lần đầu, không ghi đè tệp có sẵn). Phần tử: `rrect`, `circle`, `line`, `text`, `hand`, `ticks`. Biến chữ: `{HH} {hh} {mm} {ss} {dd} {MM} {yyyy} {ampm} {dow} {dows}`.
  - Cấu hình: `...\widgets\widgets.json` (tối đa 10 widget; `anchor` = tl tc tr cl c cr bl bc br; `dx`,`dy` lề pixel; `scale`).
  - Vẽ lại: mỗi phút (mỗi giây nếu skin có `{ss}` hoặc kim giây); đúng ranh giới phút/giây.
  - Cứ 3 giây hỏi `rwp-player` qua pipe `GetStatus`: nếu `HardPause` thì ngừng vẽ và tắt timer; hết thì vẽ lại ngay.
  - Cờ: `--top` (luôn trên cùng, để thử), `--init` (chỉ tạo tệp mẫu rồi thoát). Nhật ký: `...\widgets\widget.log`.
- Studio: tab "Widget" (bật/tắt, tự chạy cùng Windows qua khóa Run `RustWallpaperWidget`, thêm/xóa/sửa tối đa 10 dòng, mở thư mục skin). Mã nằm trong `widget_ctl.rs` + vài chỗ gắn trong `app.rs`/`main.rs`.
- KHÔNG sửa dòng nào của `rwp-player` và `rwp-common`.

## Rủi ro cần thử trên máy
1. Thứ tự cửa sổ: widget là cửa sổ top-level đặt NGAY TRÊN cửa sổ chứa icon desktop (Progman/WorkerW) và dưới mọi cửa sổ thường. Hệ quả: widget nằm TRÊN icon (không xen giữa nền và icon). Chuột xuyên qua nên icon vẫn bấm được. Cứ 3 giây widget tự đặt lại thứ tự. Nếu sai: chạy `rwp-widget.exe --top` để so sánh.
2. Gọi `GetStatus` mỗi 3 giây đánh thức player một chút kể cả lúc Hard Pause (player vốn đứng yên). Cần đo bằng `--measure` xem có đáng kể không.
3. Vừa thu nhỏ cửa sổ phóng to: đồng hồ có thể hiện giờ cũ tối đa ~3 giây rồi tự cập nhật.
4. Dùng nhiều màn hình: hiện chỉ đặt trên màn hình chính.

## Đo RAM (Private WS, cùng cách đo player)
```powershell
(Get-Counter '\Process(rwp-widget)\Working Set - Private').CounterSamples.CookedValue / 1MB
```
