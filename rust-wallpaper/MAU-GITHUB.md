# Tab Mẫu hiện skin GitHub + nút nhập .ini ở tab Widget (20/12/2026)

Gói này GỘP cả gói `sky-wallpaper-quet-skin.zip` (sửa lỗi sập, bộ phân loại) nên chỉ cần ghi đè gói này.

## Đổi gì
- **Tab Mẫu**: mở thẳng chế độ "Rainmeter (GitHub)" (trước là "Có sẵn"). Danh sách mặc định chỉ gồm 88 kho có skin chuyển được (từ lần quét 19/12), nhiều skin chuyển được đứng trước. Bỏ tích "Chỉ kho có skin chuyển được" để xem cả 765 kho.
- Danh sách nhúng sẵn trong chương trình (`catalog.json`): mất mạng hoặc chưa đẩy `rainmeter-index.json` lên GitHub thì tab vẫn có nội dung. Tải ảnh xem trước và tải skin vẫn cần mạng.
- **"Chọn" không bật bừa nữa**: chỉ tự bật khi kho có skin chuyển được. Kho nào skin chính còn thứ chưa hỗ trợ (ảnh PNG, Lua, Shape Path...) thì KHÔNG bật gì, nói rõ còn thiếu gì, và cho ép dùng từng skin ("Dùng (còn thiếu)"). Mỗi skin trong danh sách có nhãn đủ / gần đúng / còn thiếu (rê chuột để xem lý do).
- Sau khi chuyển, bảng kết quả ghi rõ phần nào bị bỏ qua hoặc làm gần đúng.
- **Tab Widget**: thêm nút "Nhập tệp .ini…" cạnh "+ Thêm widget": chọn .ini trên máy, chuyển, bật luôn; kết quả (kèm phần bị bỏ qua) hiện ở thông báo dưới cùng tab Widget.

## Đã kiểm chứng (Linux, AI)
- `cargo test -p rwp-skin`: 40/40 qua. `cargo check --workspace --target x86_64-pc-windows-msvc`: 0 lỗi, 0 cảnh báo.

## CHƯA kiểm chứng (cần chạy trên Windows)
- Giao diện thật: chiều cao thẻ đã tăng (270 -> 292, hàng 294 -> 316) để chứa thêm một dòng, chưa xem bằng mắt.
- Nút nhập .ini ở tab Widget, hộp thoại chọn tệp, bật widget sau khi chuyển.
- Số liệu "skin chuyển được" là từ lần quét 19/12; Studio vẫn tự đánh giá lại từng skin sau khi tải về.
- Chưa so pixel với Rainmeter. "Đủ" nghĩa là không phát hiện phần nào bị bỏ qua, không phải đã đúng từng pixel.
