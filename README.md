# sky-wallpaper: thư viện skin

Thư viện skin widget cho Sky Wallpaper. Mỗi skin là một tệp JSON khai báo (không có mã),
được rwp-widget vẽ trên màn hình.

## Cấu trúc
- `index.json`: danh mục toàn bộ skin (app đọc tệp này đầu tiên).
- `skins/<id>/skin.json`: khai báo của từng skin.
- `scripts/validate.py`: kiểm tra định dạng. Chạy: `python3 scripts/validate.py`.

## Thêm skin
1. Tạo `skins/<id>/skin.json` với `schema: 1`, `id` trùng tên thư mục.
2. Thêm mục tương ứng vào `index.json` (name, w, h, tags khớp với skin.json).
3. Chạy `scripts/validate.py` và sửa đến khi báo OK.
4. Mở pull request.

## Giới hạn v1
Phần tử được hỗ trợ: `rrect`, `circle`, `line`, `text`, `hand`, `ticks`.
Tối đa 200 phần tử, kích thước tối đa 2000 px, file tối đa 64 KB.

## Giấy phép
Chưa chọn. Trước khi nhận đóng góp, cần thêm tệp LICENSE.
