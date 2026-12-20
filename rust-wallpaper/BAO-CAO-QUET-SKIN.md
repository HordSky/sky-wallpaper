# Báo cáo quét skin Rainmeter (19/12/2026)

Mục đích: biết bộ chuyển `.ini` → JSON thật sự hiểu được bao nhiêu skin, thay vì hứa "100%".
Mọi số dưới đây đo bằng `crates/rwp-skin/examples/scan.rs` trên môi trường Linux của AI. **Chưa so với Rainmeter thật, chưa chạy trên Windows.**

## Dữ liệu
- Chỉ mục có 765 repo; tải được 718 repo (bỏ 47 repo > 50 MB), nhánh mặc định. 550 repo có ít nhất một skin (tệp `.ini` có `[Rainmeter]` và ≥ 1 meter).
- Tổng **11.266 skin** (tệp `.ini`), 0 lần sập hay treo sau khi sửa lỗi bên dưới.
- Số skin bị thổi phồng bởi vài repo: `quantoflx` 4.386, `SAShapIconPlus` 899, `Ringmeister`/`Rainmeter` 545, `dotfiles` 379, `HoneycombNG` 368... Phần lớn là gói biểu tượng hoặc bản nhân đôi, không phải widget riêng biệt.

## Phân loại ("chuyển hoặc từ chối")
| Bậc | Nghĩa | Skin | Repo |
|---|---|---|---|
| Ứng viên | không phát hiện phần nào bị bỏ qua / làm gần đúng | 430 | 27 |
| Gần đúng | chuyển được nhưng có khóa bị bỏ qua (có liệt kê) | 362 | 92 |
| Chỉ liên kết | có thứ bộ chuyển chưa làm được | 10.474 | 532 |

"Ứng viên" chưa phải "Đầy đủ": chưa so pixel với Rainmeter. Trong 430 ứng viên chỉ 13 skin có từ 3 phần tử trở lên (10 repo); phần còn lại là skin rất nhỏ.

## Vì sao bị chặn (số skin)
- Meter=Image dùng ảnh PNG (ImageName): **7.988**; riêng lý do này chặn 5.208 skin, nhưng 5.208 skin đó thuộc 77 repo và 3.996 nằm ở một repo (`quantoflx`).
- ActionTimer 1.348, Lua Script 1.190, Shape Path 1.134, ifcondition/iftrueaction ~910, WebParser 655, Chameleon 596, Shape Combine 559, InputText 501, FreeDiskSpace 499, RunCommand 491, Registry 477, SysInfo 457, Meter=Line 313, NetIn/NetOut ~250, Meter=Histogram 215.
- Nếu làm xong ảnh PNG kèm tint/alpha/giữ tỉ lệ: chỉ 349 trong 5.208 skin đó hết lý do. Phần còn lại vướng `Container` (~4.000), `BackgroundMode` (~4.100), `Greyscale`. Tức là ảnh phải đi cùng Container thì mới mở khóa được số lượng lớn.

Lý do "gần đúng" hay gặp: `BackgroundMode`, `StringCase`, `StringEffect`/`FontEffectColor`, tọa độ tương đối sau chữ tự đo kích thước, `InlineSetting`, `ClipString`, Fill LinearGradient, Time `TimeZone`/`Substitute`.

## Lỗi thật đã tìm và sửa
1. Biến tự tham chiếu (`Scale = (#Scale#*#MainScale#)`, gặp ở skin Campania) làm chuỗi phình hàng nghìn lớp ngoặc rồi tràn ngăn xếp. Nếu bấm "Chọn" trên Windows thì Studio sập. Sửa: biến tự tham chiếu dùng giá trị TRƯỚC đó (đúng nghĩa Rainmeter, kể cả qua `@Include`), giới hạn độ dài 8.192 và độ sâu biểu thức 64.
2. Meter=Bar và nền SolidColor bị bo góc tự thêm (0,4×cạnh nhỏ tối đa 6 px; 6 px) trong khi Rainmeter vẽ hình chữ nhật vuông góc.

## Việc bộ chuyển CHƯA đúng và đã được ghi nhận (không sửa trong gói này)
- Chữ tự đo kích thước: chiều rộng ước bằng `0,58 × cỡ chữ × số ký tự`. Mọi meter dùng tọa độ tương đối (`2R`) sau chữ như vậy sẽ lệch. Muốn đúng pixel thì tọa độ tương đối phải tính lúc chạy bằng kích thước chữ đo thật.
- Roundline không `Solid=1` (đường mảnh/kim) bị vẽ thành cung dày.
- Meter=Bar bỏ `MinValue`, `MaxValue`, `BarImage`, `Flip`.
- Measure=SwapMemory đang hiện RAM vật lý.

## Cách chạy lại
`cargo run --release -p rwp-skin --example scan -- <thư mục chứa các repo đã giải nén>` in một dòng JSON mỗi skin (bậc, lý do chặn, khóa bị bỏ qua).
