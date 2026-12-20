# Sky Wallpaper

Hình nền động cho Windows 11 (24H2+ và ReviOS 11 26.10), viết 100% Rust, **không FFmpeg / WebView / Electron**.

```
rust-wallpaper/
├── Cargo.toml                 # workspace + profile release (lto, panic=abort, strip)
├── build_and_run.bat          # kiểm tra Rust, build release, mở Studio
├── crates/
│   ├── rwp-common/            # định dạng .rwp, settings.json, giao thức Named Pipe
│   ├── rwp-compiler/          # MP4 -> .rwp (Media Foundation + nén BC1 đa luồng bằng rayon)
│   ├── rwp-player/            # daemon nền: Win32 + D3D11 + DirectComposition + tray + IPC
│   └── rwp-studio/            # giao diện egui/eframe (bấm X = thoát hẳn)
└── prebuilt/                  # (nếu có) 2 file .exe dựng sẵn để chạy thử nhanh
```

## Build và chạy

PowerShell, trong thư mục này:

```powershell
.\build_and_run.bat
# hoặc thủ công:
cargo build --release --workspace
Start-Process .\target\release\rwp-studio.exe
```

Cần Rust (`winget install Rustlang.Rustup`) và một trong hai:

* toolchain **MSVC** + *Visual Studio Build Tools* (workload "Desktop development with C++"): `rustup default stable-x86_64-pc-windows-msvc`;
* toolchain **GNU** + MinGW-w64 trong PATH (cần `as`, `gcc`, `dlltool`), ví dụ qua MSYS2:
  ```powershell
  winget install --id MSYS2.MSYS2 -e
  C:\msys64\usr\bin\bash.exe -lc "pacman -S --needed --noconfirm mingw-w64-x86_64-toolchain"
  $env:Path = "C:\msys64\mingw64\bin;" + $env:Path
  ```
  Thiếu MinGW sẽ gặp lỗi `dlltool could not create import library ... CreateProcess` (các crate `windows` mới dùng raw-dylib).

Không muốn build: dùng ngay `prebuilt\rwp-studio.exe` (kèm `rwp-player.exe` cùng thư mục).
`rwp-player.exe` và `rwp-studio.exe` nằm cùng thư mục `target\release\`.
Khi build trên Windows, `build.rs` của rwp-player dùng `d3dcompiler_47.dll` của hệ thống để biên dịch `shaders\fullscreen.hlsl`
sang DXBC rồi nhúng vào exe (`include_bytes!`); lúc chạy không nạp d3dcompiler. Nếu không biên dịch được thì dùng
`shaders\precompiled\*.cso` có sẵn.

## Cách dùng

1. Mở `rwp-studio.exe` → **Thêm video…** → chọn MP4. Có thanh %, số khung, dung lượng ước tính và nút **Hủy**.
2. Vào danh sách **Thư viện** → **Áp dụng**. Đóng Studio bằng nút X: Studio thoát hẳn, `rwp-player` tiếp tục chạy ở khay hệ thống.
3. Khay hệ thống: nhấp đúp = mở Studio; chuột phải = Mở giao diện / Tạm dừng–Tiếp tục / Thoát hoàn toàn.
4. **Xóa hết dữ liệu** (màu đỏ): dừng hình nền, đợi player nhả file, xóa sạch `%LOCALAPPDATA%\RustWallpaper\cache`.

### Dung lượng ổ cứng (đánh đổi để tiết kiệm RAM)

Mỗi khung 1080p BC1 = **1.040.384 byte**. Ví dụ: 60 FPS ≈ 62 MB/giây (1 phút ≈ 3,7 GB); 30 FPS ≈ 31 MB/giây; 15 FPS ≈ 15,6 MB/giây.
Studio cho chọn "FPS tệp" (15/30/60) trước khi chuyển đổi; FPS thực của tệp = min(FPS video gốc, giá trị đã chọn).
Lúc phát, FPS tối đa = min(cài đặt FPS, FPS của tệp).

## Định dạng `.rwp`

Header đúng 4096 byte (`RWP1`, version, width, height, fps, frame_count, raw_bc1_size, aligned_frame_size), sau đó
`frame_count` khung BC1, mỗi khung đúng `aligned_frame_size` (1080p = 1.040.384) byte để đọc bằng `FILE_FLAG_NO_BUFFERING`.

## Xử lý sự cố

* Nhật ký player: `%LOCALAPPDATA%\RustWallpaper\player.log` (ghi kiểu cây cửa sổ Desktop tìm được, GPU, chế độ DirectComposition/HWND, lỗi).
* Studio không mở: xem `%LOCALAPPDATA%\RustWallpaper\studio-error.log` (thường là thiếu OpenGL).
* Hình nền không hiện / bị đen: tạo tệp rỗng `%LOCALAPPDATA%\RustWallpaper\no-dcomp` (hoặc chạy `rwp-player.exe --no-dcomp`) để dùng swapchain HWND thay cho DirectComposition, rồi thoát player từ khay và chạy lại.
* Hard Pause: player kiểm tra cửa sổ foreground (và các cửa sổ top-level còn lại) mỗi 400 ms; khi pause sẽ đóng file `.rwp`, hủy texture/swapchain/device D3D11/DirectComposition và gọi `EmptyWorkingSet`.

## Trạng thái kiểm thử (trung thực)

Đã làm:
* `cargo build --release --workspace` **biên dịch chéo thành công** (target `x86_64-pc-windows-gnu`, không cảnh báo); 16 unit test (định dạng .rwp, cài đặt, IPC JSON, bộ nén BC1, co giãn, pipeline ghi file, hủy xóa file dở) đều đạt.
* Chạy `rwp-player.exe` dưới Wine + Xvfb: Named Pipe (GetStatus / UpdateSettings / LoadWallpaper / StopAndUnload / Shutdown), chặn instance thứ hai, đọc file `.rwp` không đệm, nhận diện cây cửa sổ kiểu Win11 24H2 (Progman-con) với Progman giả, vẽ texture BC1 màu đỏ ra đúng màu và icon (SHELLDLL_DefView giả) vẫn nằm trên.
* Cả hai exe là GUI subsystem; `rwp-player.exe` không tham chiếu `d3dcompiler`.

**Chưa** làm được (không có máy Windows thật ở đây) — cần bạn kiểm tra:
* Chạy trên Windows 11 24H2 / ReviOS thật: hình nền có hiện sau icon không, DirectComposition trên cửa sổ con của Progman, Hard Pause thật.
* Giải mã video bằng Windows Media Foundation (MP4 H.264/HEVC) – phần này chỉ biên dịch được, chưa chạy.
* **Mức RAM < 10 MB chưa được đo.** Bộ nhớ riêng của driver đồ họa/DXGI có thể làm vượt mức này; Studio hiển thị RAM thực (Private Working Set) của player ở thanh trạng thái để bạn đối chiếu.
* Build bằng toolchain MSVC trên Windows (mới chỉ build bằng toolchain GNU).

## Bản thử bước 2c: `rwp-nv12test` (chưa giải mã H.264)

Thử rủi ro lớn nhất của đường 2: hiện một mặt NV12 tô sẵn lên desktop, SAU icon, bằng decode swapchain
(`IDXGIFactoryMedia::CreateDecodeSwapChainForCompositionSurfaceHandle`) gắn vào DirectComposition.
Dùng lại nguyên `rwp-player/src/desktop.rs` để gắn cửa sổ giống player thật; không sửa mã của player, Studio hay spike.

* Chạy: `rwp-nv12test.exe [--seconds N]` (mặc định 25 giây, nhớ thoát `rwp-player` trước). Thoát xong cửa sổ biến mất.
* Hình thấy được: 8 vạch màu đứng, dải xám chuyển dần ở trên cùng, màu vạch đổi mỗi giây; không được có vạch đỏ ở mép dưới.
* Kết quả ghi vào `%LOCALAPPDATA%\RustWallpaper\nv12-test.log`: GPU, driver có H264_VLD_NOFGT không, các cấu hình decoder driver báo,
  biến thể cờ texture nào tạo được decode swapchain, Memory (Private WS) trước và sau khi có swapchain và sau trim.
* Đã chạy thật trên máy người dùng (AMD Radeon Graphics): decode swapchain gắn DirectComposition thấy 8 vạch màu NẰM SAU icon, PresentBuffer 25/25 lần không lỗi. Có 6 unit test phần tính toán.

## `rwp-h264` (bước 2 mục 2 và bước 3a) — đã biên dịch, 26 test đạt

Thư viện Rust thuần, không phụ thuộc Windows, chạy test được trên Linux:

* Đọc SPS, PPS, slice header; `check()` báo nếu luồng có B-frame, hơn 1 khung tham chiếu, sai kích thước hoặc sai màu.
* `mp4`: đọc mp4 thuần Rust (SPS/PPS từ avcC, bảng mẫu, cờ điểm vào). Mọi kích thước và vị trí đều được kiểm tra (file từ người khác là dữ liệu không tin cậy). Đã so từng byte với ffmpeg trên hai video do máy người dùng mã hóa.
* `dxva`: cấu trúc `DXVA_PicParams_H264` (1040 byte), `DXVA_Qmatrix_H264` (224), `DXVA_Slice_H264_Short` (10), đóng gói 1 byte; test đối chiếu từng offset với `sizeof/offsetof` do mingw-gcc tính trên `dxva.h`. Có tính POC (kiểu 0 và 2), theo dõi khung tham chiếu, chọn mặt đích và dựng bộ đệm bitstream slice ngắn (start code 00 00 01, đệm cho tròn 128 byte).

Test: `cargo test -p rwp-h264`. Ví dụ dòng lệnh: `kiemtra` (kiểm tra luồng Annex B), `so_voi_ffmpeg`, `mo_phong`, `xuat_mau`.

## Bản thử bước 3a: `rwp-dxvatest` (giải mã H.264 bằng GPU)

Chạy: `rwp-dxvatest.exe <video.mp4> [--seconds N] [--sync N]` (nhớ thoát `rwp-player` trước). Video là mp4 do `rwp-spike` tạo.

1. Giải mã từng khung bằng D3D11 Video (DXVA, slice ngắn), đọc ngược và so mã Adler-32 với bảng `<tên video>.adler.txt` do `ffmpeg -f framecrc` tạo (có sẵn cho `thu-h264` và `gui-claude` trong `prebuilt\\`). H.264 giải mã chuẩn nên kết quả phải trùng từng bit.
2. Đo tốc độ giải mã tối đa.
3. Hiện video sau icon desktop bằng decode swapchain trên chính mảng texture dùng để giải mã (không có bộ đệm BGRA).

Nhật ký: `%LOCALAPPDATA%\\RustWallpaper\\dxva-test.log`.

## Bước 4a/4b: định dạng `.rwp` v2 và `rwp-pack`

`.rwp` v2 (chữ ký `RWP2`) chứa luồng H.264 đã kiểm tra thay cho khung BC1: header 4096 byte (kèm SPS/PPS), các khung liền nhau (đọc tuần tự), bảng chỉ mục ở cuối. Đặc tả đầy đủ ở đầu `crates/rwp-common/src/v2.rs`; v1 (BC1) giữ nguyên. Từ bước 4c player phát được v2.

`rwp-pack.exe` (dòng lệnh, thử đường chuyển đổi; ghi báo cáo vào `<tệp ra>.txt`):
* `rwp-pack pack <video 16:9> <ra.rwp>`: mã hóa bằng Media Foundation rồi đổi sang v2 (Windows, **chưa chạy thật**).
* `rwp-pack mp4 <vao.mp4> <ra.rwp>`: chỉ đổi mp4 H.264 đạt yêu cầu (đã kiểm chứng với ffmpeg trên 2 video thật).
* `rwp-pack info <tep.rwp>`: đọc và kiểm tra toàn bộ tệp.

## Bước 4c/4d: player phát H.264, Studio chọn định dạng (4c đã chạy trên Windows; 4d chưa xác nhận từng phần)

* `rwp-player` tự nhận `.rwp` v1 (BC1) hay v2 (H.264). v2: giải mã bằng GPU (D3D11 Video/DXVA, slice ngắn) rồi hiện bằng decode swapchain, dùng lại phần đã chạy thật của `rwp-dxvatest`. Không dùng Media Foundation. Hard Pause nhả decoder, texture, device và đóng tệp; tiếp tục phát thì nhảy về IDR gần nhất rồi giải mã tới khung cần hiện.
* `rwp-studio`: chọn **H.264 (nhẹ ổ cứng)** hoặc **BC1 (cũ)** khi thêm video; video không 16:9 ở chế độ H.264 tự chuyển sang BC1 và báo rõ. Thư viện và thanh trạng thái hiện thêm định dạng; thanh trạng thái vẫn hiện Memory thật của player. Nút "Thử H.264" cũ đã bỏ (đã được thay bằng lựa chọn này).
* Phần thứ tự giải mã (`rwp-player/src/stream.rs`) không đụng GPU nên đã được test trên video thật ở Linux: 13 test đạt cho cả `thu-h264` và `gui-claude`. Trên máy người dùng, player phát file H.264 60 FPS với `--measure`: 60,0 khung/s, 0 khung nhảy, Private WS 1,9 đến 4,7 MB (có trim). Hard Pause và đổi màn hình chưa xác nhận.
* `--measure` ghi thêm dòng CPU của tiến trình mỗi 5 giây (chưa có số đo thật).

