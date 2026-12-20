# Bàn giao chi tiết dự án Sky Wallpaper (`rust-wallpaper`) — Đang làm dở H.265/HEVC & Đa độ phân giải (14/12/2026)

> Tài liệu này đi kèm tệp zip nhẹ `rust-wallpaper-hevc-wip.zip` (chỉ chứa dự án `rust-wallpaper/`, **đã loại bỏ thư mục `target/` ~1,4 GB** và không chứa dự án Remotion `node_modules/` ~775 MB nằm bên ngoài). Nếu tài liệu và mã nguồn thật khác nhau, **mã nguồn trong zip là chuẩn xác nhất**.
>
> Ngôn ngữ giao diện, chú thích, báo cáo: **tiếng Việt**, ngắn gọn, trung thực (chỉ báo cáo "đạt" sau khi chạy đo/test thực tế trên bản dựng cuối).

---

## CẬP NHẬT 14/12/2026, LẦN 2 (mới nhất, đọc trước)

Mục 3 và 4 bên dưới là trạng thái CŨ; đã được mục 0 và mục này thay thế.

### Đã sửa / thêm
- `rwp-player/video.rs`: mặt giải mã HEVC là bội 128 (1920×1080 -> 1920×1152); `NumMBsInBuffer = 0` cho HEVC.
- `rwp-hevc`: cờ `PicParams` điền theo `dxva2_hevc.c` của FFmpeg; luồng x265 giữ 2 ảnh trong RPS không còn lỗi ở khung thứ 3;
  cột/hàng tile cuối được suy ra; `Checker` từ chối PPS đổi giữa chừng.
- `rwp-compiler/hevc.rs`: chạy thử `Session` khi chuyển đổi, luồng player không phát được bị từ chối ngay.
- `rwp-dxvatest`: nhận `.rwp` v2/v3 hoặc mp4, giải mã được H.265 (mô-đun mới `nguon.rs`), đọc thẳng bảng `framecrc`.
- `rwp-pack`: lệnh `annexb <tep.rwp> <ra.h264|ra.hevc>`.

### Đã kiểm (trên Linux)
- 106 test đạt, 0 lỗi (common, compiler, h264, hevc, pack, dxvatest).
- `cargo clippy --target x86_64-pc-windows-msvc`: không lỗi, không cảnh báo mới (19 -> 17).
- CRC khung của luồng `annexb` trùng mp4 gốc: H.264 1080p, HEVC 1080p/1440p/2160p (60 khung mỗi loại).
  Phép này chỉ kiểm việc đóng gói, KHÔNG kiểm giải mã GPU.

### Chưa làm
- Chưa biên dịch ra .exe; `prebuilt\\*.exe` vẫn là bản trước HEVC.
- Chưa chạy trên GPU thật: DXVA HEVC, `convert_video_gpu`, giao diện Studio, benchmark 2K H.264 và H.265
  (2K vẫn tạm chọn HEVC).

### So từng bit trên máy Windows (cần ffmpeg)
1. `rwp-pack annexb thu-2k.rwp thu-2k.hevc`
2. `ffmpeg -i thu-2k.hevc -fps_mode passthrough -pix_fmt nv12 -f framecrc thu-2k.adler.txt`
3. Chạy `rwp-dxvatest thu-2k.rwp` (bảng đặt cạnh tệp). Nếu khung sai, thử `RWP_HEVC_QMATRIX=1`.

---

## 0. CẬP NHẬT PHIÊN 14/12/2026 (làm tiếp từ bản bàn giao bên dưới)

Phiên này làm trên Linux (không có Windows/GPU), nên **mọi thứ cần GPU thật vẫn chưa kiểm chứng**. Cách kiểm tra đã dùng:
`cargo test` trên Linux cho các crate thuần Rust, và `cargo check`/`cargo clippy --target x86_64-pc-windows-msvc --workspace --all-targets`
cho phần Windows (biên dịch sạch, **0 lỗi, 0 cảnh báo mới**; cảnh báo clippy còn lại đều là mã có từ trước). Tổng **93 test đạt**
(common 24, compiler 26, h264 28, hevc 11, pack 4). Xem chi tiết từng mục 3.2 dưới đây.

### 0.1. Đã xong
| Mục | Kết quả |
|---|---|
| 3.2.1 `dxva::tests` | Đã gắn `#[cfg(test)] mod tests;`; test bố cục 232/1000/10 byte + 24 offset **đạt**. |
| 3.2.2 `worker.rs` | Thêm `Kind::V3Hevc` (`"H.265"`); `convert` nhận `AppSettings`, dựng `VideoEncodeOptions`, gọi `convert_video_gpu`. `ConvMode::H264` đổi tên `ConvMode::Gpu`. Kết quả trả `Converted { summary, format }` (vd. `"H.265 3840×2160"`). |
| 3.2.3 `app.rs` | Mục **"Độ phân giải chuyển đổi"** (720p / 1080p / 2K / 4K / Tùy chọn + giữ kích thước gốc / Rộng×Cao / codec) trong Cài đặt; Thư viện hiện "Đích: …" kèm nút đổi, nhãn "Video GPU (H.264 / H.265)", ước tính MB/giây. Ô số Rộng/Cao chỉ ghi `settings.json` khi nhả chuột. Nhãn 2K lấy từ `optimal_codec_for_size` nên tự đổi khi chốt benchmark. |
| 3.2.4 `allow_fallback` | Sửa: chỉ lùi H.264 khi lỗi `Unsupported` xảy ra **sau** khi mở/giải mã được nguồn (module mới `rwp-compiler/src/fallback.rs`, có test). Hủy/lỗi nguồn/lệch tỉ lệ không còn chạy lại. |
| 3.2.7 `rwp-pack` | `info` đọc v2 và v3 (in thêm bitrate trung bình, MB/giây); lệnh mới `hevc`; `pack <vào> <ra> [720p\|1080p\|2k\|4k\|native\|WxH] [auto\|h264\|hevc]`. |
| Test HEVC thật | Mẫu MP4 HEVC nhỏ trong `crates/rwp-hevc/tests/` + test đối chiếu **từng giá trị với `ffmpeg trace_headers`** (SPS, PPS, POC, loại slice, RPS, `st_rps_bits`). Test end-to-end `mp4_to_rwp3` ở `rwp-compiler` (từng khung `.rwp` = đúng slice gốc). |

### 0.2. Lỗi thật đã tìm và sửa (nhờ test với luồng HEVC thật)
1. **`rwp-hevc::parse_slice` bỏ sót `slice_sao_luma_flag`/`slice_sao_chroma_flag`** (H.265 §7.3.6.1). Khi SPS bật SAO, bit `slice_sao_luma_flag` bị đọc nhầm thành `num_ref_idx_active_override_flag` → `num_ref_idx_l0` sai hoặc lỗi "giá trị vượt giới hạn" (kiểu lỗi `Media`, **không** kích hoạt fallback H.264). Đã sửa, kèm test hồi quy đối chiếu 30 slice với FFmpeg; xác nhận test **thất bại** khi gỡ bản sửa.
2. **Bảng lượng tử mặc định lọt qua `Checker`**: `scaling_list_present` chỉ bật khi SPS có *dữ liệu* bảng; SPS bật `scaling_list_enabled` với bảng *mặc định* (không phẳng) vẫn được nhận, trong khi player chỉ nộp ma trận phẳng → hình sai. Đã chặn cả ở `Checker` và `Session::new`, có test.
3. **Chế độ "Giữ kích thước gốc" với nguồn > 4096**: kẹp riêng từng cạnh làm méo tỉ lệ rồi bị từ chối. Thêm `fit_even_size` (thu nhỏ đúng tỉ lệ), có test.

### 0.3. Quyết định thiết kế cần bạn biết
* **BC1 chỉ làm phương án lùi khi đích ≤ 1080p.** Ở 2K/4K một giây BC1 nặng khoảng 110 / 250 MB, nên thay vì lặng lẽ đầy ổ cứng, Studio báo lỗi rõ ràng.
* **`video.rs` HEVC: mặc định KHÔNG nộp buffer ma trận lượng tử** (3 buffer, giống FFmpeg khi `scaling_list_enabled == 0`; nguồn: FFmpeg `d3d12va_hevc.c` truyền `scale ? &ctx_pic->qm : NULL`). Vì `Checker` giờ loại mọi luồng có bảng lượng tử nên điều kiện này luôn đúng. **Chưa thử trên driver AMD.** Nếu khung HEVC giải mã sai, chạy lại với biến môi trường `RWP_HEVC_QMATRIX=1` (nộp thêm ma trận phẳng như bản cũ) để so sánh, không cần dựng lại.
* **Rủi ro chưa kiểm chứng:** `Checker` yêu cầu SPS khai báo `max_dec_pic_buffering_minus1 <= 1` (đúng với AMD). Bộ mã hóa phần cứng hãng khác (NVIDIA/Intel) có thể khai báo lớn hơn → luồng bị từ chối → tự lùi H.264 (đã đúng logic). Nếu muốn nhận cả luồng đó cần nới `Checker`/`Session` và kiểm chứng DXVA.

### 0.4. CHƯA làm (cần máy Windows + GPU thật)
* **3.2.6 `rwp-dxvatest` cho HEVC** (so Adler-32 từng bit với ffmpeg) và **mục 5 bước 2**: chưa viết vì không chạy/kiểm chứng được ở đây; viết mà không chạy được thì không phân biệt được lỗi công cụ với lỗi player.
* **Benchmark 2K H.264 vs H.265** (mục 5 bước 3): `optimal_codec_for_size(2560, 1440)` **vẫn tạm trả `Hevc`**, chưa có số đo. Đừng chốt khi chưa đo.
* Chưa chạy `convert_video_gpu` thật qua Media Foundation (1080p/2K/4K, `custom_native`, fallback, cắt FPS), chưa dựng lại `prebuilt\*.exe` (vẫn là bản trước HEVC), chưa thử giao diện Studio.
* Chưa kiểm chứng DXVA HEVC trên Radeon Vega: `PicParams`, số buffer nộp, 2K/4K ở 60 FPS.

### 0.5. Việc tiếp theo, theo thứ tự
1. Trên máy Windows có mạng: `cargo test --workspace --target x86_64-pc-windows-msvc` rồi `cargo build --release ...` (mục 6).
2. Tạo clip thử đạt yêu cầu `Checker` không cần encoder phần cứng: `tools/hevc-mau/tao-mau.sh` (cần ffmpeg + python3) rồi `rwp-pack hevc ...` và `rwp-pack info ...`. Clip x265 có RPS 2 ảnh ở nhiều khung nên **không thay được mẫu thật của AMD** cho kiểm chứng bit-chính-xác.
3. Làm `rwp-dxvatest` HEVC (mục 3.2.6) với mẫu thật do `convert_video_gpu` tạo trên máy; thử `RWP_HEVC_QMATRIX=1` nếu khung sai.
4. Benchmark 2K/4K (mục 5 bước 3), chốt `optimal_codec_for_size`, dựng lại `prebuilt\`.

---

## 1. Bức tranh tổng thể: Dự án đang làm gì & Mục tiêu siêu chi tiết

### 1.1. Dự án là gì?
**Sky Wallpaper (`rust-wallpaper`)** là bộ ứng dụng hình nền động cho **Windows 11** viết **100% bằng Rust** (không FFmpeg, không WebView, không Electron), ưu tiên siêu nhẹ tài nguyên:
- **`rwp-player.exe`** (daemon nền, khay hệ thống): đọc `.rwp`, tự giải mã trực tiếp bằng **GPU D3D11 Video / DXVA (slice ngắn)** ra mảng 4 mặt `NV12` (`BIND_DECODER | BIND_SHADER_RESOURCE`), gắn **Decode SwapChain** (`IDXGIFactoryMedia::CreateDecodeSwapChainForCompositionSurfaceHandle`) + **DirectComposition** ra sau icon desktop. **Không nạp Media Foundation**.
- **`rwp-studio.exe`** (giao diện `egui`/`eframe`, đóng cửa sổ là thoát hẳn): chuyển đổi video nguồn -> `.rwp`, quản lý thư viện, cấu hình FPS/Hard Pause/độ phân giải, giao tiếp daemon qua Named Pipe `\\.\pipe\rwp_daemon_ipc`.
- **`rwp-common`**, **`rwp-compiler`**, **`rwp-h264`**, **`rwp-hevc`**, **`rwp-pack`**, **`rwp-dxvatest`**, **`rwp-nv12test`**, **`rwp-spike`**: các crate thư viện và công cụ thử nghiệm/kiểm chứng.

### 1.2. Mục tiêu gốc + Yêu cầu hiện tại (cần hoàn thiện tiếp)
1. **Tiết kiệm ổ cứng nhưng giữ nguyên RAM, chất lượng, tốc độ & giảm tải GPU codec**:
   - Đã chuyển từ `RWP1` (BC1 ~62 MB/giây ở 1080p60) sang `RWP2` nén bit-stream GPU giải mã (~1–3 MB/giây).
   - Hiện tại khi chạy 1080p60 H.264 trên máy người dùng (AMD Ryzen 5 3500U, Radeon Vega, Windows 11), người dùng đo được: RAM `local usage: 26.5 MB` (VRAM/GPU local), `video codec 0: 41%` — mục tiêu là tối ưu cho **nhiều mức độ phân giải tới 2K/4K 60fps** mà file vẫn nhẹ và không làm nghẽn bộ giải mã `video codec 0`.
2. **Đa độ phân giải + H.264 / H.265 (HEVC) tối ưu theo độ phân giải (chỉ tiêu chính đang triển khai)**:
   - Trong tab **Cài đặt** của `rwp-studio`, thêm mục **"Độ phân giải chuyển đổi"** gồm **5 lựa chọn**:
     1. **`720p`** (`1280×720`)
     2. **`1080p`** (`1920×1080`)
     3. **`2K`** (`2560×1440`)
     4. **`4K`** (`3840×2160`)
     5. **`Tùy chọn`** (`Custom`): cho phép bật *"Giữ kích thước gốc của video nguồn"* hoặc nhập tay `Rộng × Cao` (chẵn, `128..=4096`), đồng thời chọn codec `Tự động tối ưu` / `H.264` / `H.265`.
   - **Chiến lược chọn codec theo độ phân giải**:
     - **`<= 1080p` (`720p`, `1080p`)**: **Bắt buộc giữ H.264 (`.rwp` v2)** để đảm bảo tương thích tối đa, nhẹ và ổn định.
     - **`2K` (`2560×1440`)**: **Phải đo/benchmark thực tế H.264 vs H.265 trên GPU thật** (xem mục 5), rồi đặt mặc định trong `optimal_codec_for_size(2560, 1440)` dùng codec **nào nhẹ hơn / tối ưu hơn** (CPU, `video codec 0` %, VRAM, RAM, dung lượng ổ cứng, tốc độ giải mã tối đa). *(Hiện code đang tạm gán `Hevc`, chưa đo 2K!).*
     - **`4K` (`3840×2160`)**: Dùng **H.265/HEVC (`.rwp` v3)**, có phương án lùi về H.264 nếu máy người dùng không mã hóa được HEVC phần cứng.
3. **Mục tiêu bảo toàn hiệu năng & hành vi player đã có**:
   - **Hard Pause** / **Manual Pause**: giữ khung hình hiện tại trên desktop, dừng vòng vẽ để CPU về ~0%, và nhả tài nguyên khi Idle (`Idle` gọi `stop_surface()`).
   - **RAM Private Working Set** thấp (mục tiêu `< 10 MB`), giữ tối ưu hot-path (không cấp phát mỗi khung), `prebuilt\rwp-player.exe` build release với `RUSTFLAGS="-C target-feature=+crt-static"` để không lệ thuộc VC++ Redistributable DLL bên ngoài.

---

## 2. Những phát hiện phần cứng / Windows 11 đã kiểm chứng trực tiếp

Trên máy thật (AMD Radeon Graphics / Vega, Windows 11 SDK `10.0.26100.0`, MSVC `14.44.35207`):
1. **D3D11 DXVA Decoder Probe** (đã biên dịch & chạy `probe.exe` trên máy):
   - **`H264_VLD_NOFGT`**: tại `2560×1440` và `3840×2176` đều trả `hr=0x00000000 configs=9`, tất cả có **`ConfigBitstreamRaw = 2`** (slice ngắn), `hostResid=1`.
   - **`HEVC_VLD_MAIN`**: tại `1920×1088`, `2560×1440` và `3840×2176` đều trả `hr=0x00000000 configs=4`, tất cả có **`ConfigBitstreamRaw = 1`** (`hostResid=0`, `spec=0x0`, config `[0]` dùng `NO_ENCRYPT 1B81BED0-A0C7`).
   - **Điểm then chốt**: Driver AMD trả **`ConfigBitstreamRaw = 1`** cho HEVC (khác H.264 là `2`)! `rwp-player/src/video.rs` đã sửa để nhận `1 || 2`.
2. **Kích thước cấu trúc DXVA HEVC (đối chiếu `dxva.h` SDK `10.0.26100.0`)**:
   - `sizeof(DXVA_PicParams_HEVC) = 232` byte
   - `sizeof(DXVA_Qmatrix_HEVC) = 1000` byte
   - `sizeof(DXVA_Slice_HEVC_Short) = 10` byte
3. **Media Foundation Encoder & Decoder trên Windows 11**:
   - Khi tạo `MFCreateSinkWriterFromURL` cho **HEVC**: **BẮT BUỘC** truyền thuộc tính **`MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = 1`** để dùng hardware MFT (`AMDh265Encoder`). Nếu không đặt cờ này, MF không tìm thấy encoder HEVC (`0xc00d6d72` / không có encoder phần mềm sẵn). Với `hw=1`, `probe.exe` đã ghi thử thành công (`0x00000000` cho `AddStream`, `SetInputMediaType`, `BeginWriting`, `WriteSample`, `Finalize`) cả ở `2560×1440` và `3840×2160` @ 60fps.
   - Phân tích bitstream của `AMDh265Encoder` (`test_mf_hevc_hw.mp4` qua `ffmpeg -bsf:v trace_headers`): `Main 8-bit 4:2:0` (`profile_idc = 1`), `progressive_source_flag = 1`, `interlaced_source_flag = 0`, `vps_max_dec_pic_buffering_minus1[0] = 1`, `vps_max_num_reorder_pics[0] = 0` (không có B-frame reorder).
   - **Lưu ý quan trọng**: Máy Windows 11 sạch không có sẵn bộ giải mã MF HEVC của Microsoft (nếu mở video **nguồn** bản thân là HEVC bằng `MFCreateSourceReaderFromURL` sẽ báo lỗi nếu người dùng chưa cài "HEVC Video Extensions" từ Microsoft Store). Tuy nhiên việc **phát `.rwp` v3 trong `rwp-player` dùng D3D11 DXVA của driver GPU nên KHÔNG cần Store extension**.

---

## 3. Hiện trạng từng phần: Đã làm gì vs Những đoạn code ĐANG LÀM DỞ / LỖI

So với bản nền (`buoc4f` / `TIEP-TUC.md`), đây là danh sách chính xác toàn bộ tệp đã tạo mới hoặc thay đổi và tình trạng thực tế của chúng:

### 3.1. Các phần đã sửa/thêm trong phần lõi (Cần tiếp tục kiểm chứng)
1. **Tối ưu CPU & CRT-static có từ đầu phiên** (đã build thành `prebuilt\rwp-player.exe` = 640,512 byte **trước khi thêm HEVC**):
   - `crates/rwp-h264/src/dxva.rs`: thêm `FLAT_QMATRIX` `const`, `write_bitstream_into` tái sử dụng buffer `ctrl`.
   - `crates/rwp-common/src/v2.rs`: thêm fast-path `single_nal()` tránh `Vec` khi khung chỉ có 1 NAL.
   - `crates/rwp-player/src/ipc_server.rs`: cờ nguyên tử `HAS_QUEUE`.
   - `crates/rwp-player/src/app.rs`: cờ `HAS_EVENTS`, cơ chế Hard/Manual Pause giữ khung hình.
2. **`crates/rwp-common`** — *Định dạng `.rwp` v3 & Settings*:
   - `src/v2.rs`, `src/v2/tests.rs`: thêm `VERSION_V3 = 3`, `Kind::V3Hevc`, `HeaderV2.vps` (offset `68..72` = `vps_len`, `2304..` = `VPS`), `HeaderV2::is_hevc()`, `VideoInfo.version` & `VideoInfo.vps`, `validate()` cho cả v2 (bội 16, NAL 7/8) và v3 (bội 8, NAL 32/33/34), test `hevc_v3_roundtrip_va_kiem_tra_vps`.
   - `src/settings.rs`, `src/lib.rs`: thêm enum `ResolutionPreset::{P720, P1080, P1440, P2160, Custom}`, `CustomCodec::{Auto, H264, Hevc}` và 5 trường trong `AppSettings` (`convert_preset`, `custom_width`, `custom_height`, `custom_native`, `custom_codec`) kèm `#[serde(default)]` + `.normalized()`.
3. **`crates/rwp-h264`** — *Mở khóa đa độ phân giải*:
   - `src/lib.rs`, `src/tests.rs`: `Checker::feed` mở khóa từ `(1920, 1080)` cố định lên `128..=8192` (chẵn, khớp macroblock `< 16`), cho phép `matrix: None | Some(1 | 2)`. Thêm test `chap_nhan_720p_va_2k_tu_choi_qua_nho`.
4. **`crates/rwp-hevc`** — *Crate mới hoàn toàn (đã thêm vào root `Cargo.toml`)*:
   - `Cargo.toml`
   - `src/lib.rs` (974 dòng): `RbspBits` đọc bit trực tiếp có `bits_read`, `parse_nal_header`, `parse_vps`, `parse_sps` (có `parse_st_rps` hỗ trợ inter-RPS prediction), `parse_pps` (tiles), `parse_slice`, `Checker`, `check()`.
   - `src/mp4.rs` (335 dòng): đọc MP4 `hvc1`/`hev1` + `hvcC` + phát hiện `ctts` reorder (`has_reorder`).
   - `src/dxva.rs` (405 dòng) & `src/dxva/tests.rs` (41 dòng): `PicParams`, `Qmatrix`, `FLAT_QMATRIX`, `SliceShort`, `PocState`, `Session`, `write_bitstream_into`.
   - `src/tests.rs` (35 dòng): 3 unit test cơ bản.
5. **`crates/rwp-compiler`** — *Hỗ trợ v3 HEVC & đa độ phân giải*:
   - `Cargo.toml`: thêm `rwp-hevc`.
   - `src/h264.rs`: truyền `version: v2::VERSION_V2`, `vps: Vec::new()` vào `VideoInfo`.
   - `src/hevc.rs` (mới, 130 dòng): `mp4_to_rwp3()` đọc MP4 HEVC -> kiểm tra qua `rwp_hevc::Checker` -> xuất `.rwp` v3.
   - `src/mf_h264.rs` (396 dòng) & `src/lib.rs`: thêm `GpuCodec`, `VideoEncodeOptions`, `VideoCompileResult`, `optimal_codec_for_size()`, `bitrates_for()`, `probe_native_size()`, `convert_video_gpu()`, giữ wrapper `convert_video_h264()`.
6. **`crates/rwp-player`** — *Giải mã HEVC trong `Stream` & `VideoGfx`*:
   - `Cargo.toml`: thêm `rwp-hevc`.
   - `src/stream.rs`, `src/stream/tests.rs`: thêm `DecoderSession::{H264, Hevc}`, `FrameParams::{H264, Hevc}`, `is_hevc()`, đọc `VERSION_V2 | VERSION_V3`.
   - `src/video.rs`: `Decoder::new(..., hevc: bool)` chọn `D3D11_DECODER_PROFILE_HEVC_VLD_MAIN`, chấp nhận `ConfigBitstreamRaw == 1 || 2`, `Decoder::submit` xử lý cả H264 và HEVC.
   - `src/app.rs`: `start_playing`, `start_playing_v2`, `load_wallpaper` nhận `Kind::V2H264 | Kind::V3Hevc` và báo codec `"H.265"`/`"H.264"`.

---

### 3.2. CHI TIẾT CÁC ĐOẠN CODE ĐANG LÀM DỞ / CHƯA SỬA / LỖI BIÊN DỊCH

Đây là danh sách cụ thể những gì **chưa hoàn thiện hoặc đang gây lỗi**, người nhận bàn giao cần xử lý ngay:

#### (1) `crates/rwp-hevc/src/dxva.rs` — Quên gắn `#[cfg(test)] mod tests;`
- **Thực trạng**: Đã viết sẵn `crates/rwp-hevc/src/dxva/tests.rs` (kiểm tra `size_of` = 232/1000/10 và 24 `offset_of!` đối chiếu `dxva.h`), nhưng cuối `crates/rwp-hevc/src/dxva.rs` (sau dòng 405) **thiếu** dòng:
  ```rust
  #[cfg(test)]
  mod tests;
  ```
- **Hậu quả**: Khi chạy `cargo test -p rwp-hevc`, test bố cục struct `bo_cuc_khop_dxva_h` **không được chạy** (hiện chỉ chạy 3 test ở `src/tests.rs`).
- **Cũng còn thiếu test thật**: `crates/rwp-hevc/src/tests.rs` mới test NAL tự tạo (`doc_khop_enc_hevc_4k_thuc_te` đang để path rỗng), chưa có test end-to-end với mẫu MP4 HEVC thật (parsing VPS/SPS/PPS/slice + `PocState` + `Session` + `mp4_to_rwp3`).

#### (2) `crates/rwp-studio/src/worker.rs` — **LỖI BIÊN DỊCH** (`Kind::V3Hevc` chưa xử lý) & Chưa nối đa độ phân giải
- **Thực trạng**:
  - Dòng 31–40 (`read_meta`):
    ```rust
    match v2::detect(path).map_err(|e| e.to_string())? {
        Kind::V1Bc1 => ...
        Kind::V2H264 => ...
        // THIẾU Kind::V3Hevc! -> SẼ LỖI COMPILE `rwp-studio`!
    }
    ```
  - Dòng 45–74 (`convert`): tham số hàm vẫn là `mode: ConvMode, max_fps: u32` (chỉ có `ConvMode::H264` và `ConvMode::Bc1`), gọi `rwp_compiler::convert_video_h264(...)` (bị khóa 1080p H.264!) và `ConvertOptions { max_fps, ..Default::default() }` (BC1 cũng khóa 1080p).
- **Cần làm**:
  - Thêm nhánh `Kind::V3Hevc` trong `read_meta` trả `codec: "H.265"`.
  - Đổi `worker::convert` nhận thêm cấu hình từ `AppSettings` (`convert_preset`, `custom_width`, `custom_height`, `custom_native`, `custom_codec`):
    - Khi chọn GPU video (`H.264`/`H.265`): dựng `VideoEncodeOptions` từ `AppSettings` và gọi `rwp_compiler::convert_video_gpu(...)`. Nếu thành công và `result.note` có ghi chú (vd. lùi về H.264) thì ghép vào `note`; nếu lỗi `CompileError::Unsupported` (vd. khác tỉ lệ 16:9 khi đang dùng preset cố định) thì có thể thông báo rõ hoặc fallback BC1 theo lựa chọn an toàn.
    - Khi chọn `Bc1` (hoặc fallback BC1): tôn trọng kích thước từ preset (`720p`/`1080p`/`2K`/`4K`/`Custom`; nếu `Custom` + `custom_native` thì gọi `rwp_compiler::probe_video` lấy kích thước gốc làm tròn bội 4 vì `convert_source` dòng 92 bắt buộc `% 4 == 0`).

#### (3) `crates/rwp-studio/src/app.rs` — **CHƯA làm giao diện 5 mức độ phân giải trong Cài đặt**
- **Thực trạng**:
  - `ui_settings` (dòng 550–594) chưa có phần chọn độ phân giải.
  - `ui_library` (dòng 388–412) vẫn ghi nhãn `"H.264 (nhẹ ổ cứng)"` và đoạn giải thích cũ của 1080p (`"chỉ nhận video 16:9 ..."`). `start_convert` (dòng 197–226) chưa truyền `self.settings` vào `worker::convert`.
  - Dòng 331–335 (`UiMsg::Info`): khi reload `AppSettings::load()`, cần đảm bảo giữ đồng bộ UI nếu sửa cài đặt.
- **Cần làm**:
  - Trong `ui_settings`: thêm nhóm **"Độ phân giải chuyển đổi"** với 5 radio button gắn `self.settings.convert_preset`:
    - `720p (1280×720 – H.264)`
    - `1080p (1920×1080 – H.264)`
    - `2K (2560×1440 – ...)` *(điền tên codec tối ưu sau khi benchmark!)*
    - `4K (3840×2160 – H.265)`
    - `Tùy chọn` (`ResolutionPreset::Custom`)
  - Khi `self.settings.convert_preset == ResolutionPreset::Custom`: hiển thị thêm:
    - Checkbox `"Giữ kích thước gốc của video"` (`self.settings.custom_native`)
    - Khi tắt `custom_native`: ô chỉnh số `Rộng` (`custom_width`) × `Cao` (`custom_height`) trong `128..=4096` (làm tròn chẵn khi `normalized()`).
    - Radio chọn codec `custom_codec`: `Tự động (tối ưu)` / `H.264` / `H.265`.
  - Trong `ui_library`: đổi nhãn nút radio từ `"H.264 (nhẹ ổ cứng)"` thành `"Video GPU (H.264 / H.265)"` (hoặc giữ tên ngắn gọn, hiển thị preset hiện tại đang chọn trong Cài đặt và gợi ý nút sang Cài đặt để đổi độ phân giải). `ConvertDone` nên hiển thị cả độ phân giải & codec nếu cần.

#### (4) `crates/rwp-compiler/src/mf_h264.rs` — Lỗi logic `allow_fallback` & Chưa chốt `2K`
- **Thực trạng 1 (`allow_fallback` ở dòng 369–381)**:
  ```rust
  Err(CompileError::Unsupported(why)) if chosen == GpuCodec::Hevc && opts.allow_fallback => {
      ...
      let (summary, width, height) = convert_single(input, output, opts, GpuCodec::H264, cancel, &mut on_progress)?;
  ```
  - **Vấn đề**: Hàm `encode()` cũng trả `CompileError::Unsupported(...)` khi **không mở được video nguồn** (dòng 152), không có video stream (dòng 159), kích thước lạ (dòng 165), **lệch tỉ lệ khung hình `sw×dh != sh×dw`** (dòng 173), hoặc không giải mã được nguồn (dòng 195). Những lỗi này không liên quan gì đến encoder HEVC — nhưng code hiện tại vẫn chạy lại `encode()` với `GpuCodec::H264` lần thứ hai rồi mới chết!
  - **Cách sửa**: Chỉ fallback khi lỗi phát sinh từ bước khởi tạo/chạy encoder HEVC (hoặc tạo helper phân biệt `Err::EncoderUnsupported` vs lỗi đầu vào trước khi gọi `convert_single`).
- **Thực trạng 2 (`optimal_codec_for_size` ở dòng 64–71)**:
  - Hiện đang viết tạm: nếu `px <= 1920 * 1088` thì `H264`, còn lại (cả `2K` và `4K`) trả `Hevc`.
  - **Chưa benchmark 2K H.264 vs 2K H.265**: phải đo thật rồi mới chốt nhánh `<= 2560 * 1440` dùng `H264` hay `Hevc`!
- **Thực trạng 3**: Chưa test chạy thật `convert_video_gpu` trên Windows với file MP4 thật (1080p, 2K, 4K, `custom_native`, `allow_fallback`, cắt FPS > 60fps).

#### (5) `crates/rwp-player/src/video.rs` — Điểm nghi vấn DXVA HEVC chưa kiểm chứng trên GPU thật
- **Thực trạng**:
  - Dòng 186–188 trong `Decoder::submit` đang luôn xin và nộp buffer `D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX` (`FLAT_QMATRIX` 1000 byte) cho HEVC dù `sps.scaling_list_enabled == false`.
  - **Rủi ro chưa kiểm chứng**: Một số driver DXVA HEVC (hoặc cụ thể Radeon Vega) có thể hoạt động đúng với 4 buffer (`FLAT_QMATRIX`), hoặc ngược lại chỉ nhận 3 buffer khi `scaling_list_enabled == false` (giống cách FFmpeg `dxva2_hevc.c` chỉ nộp `Qmatrix` khi `scaling_list_enable_flag != 0`). Đồng thời chưa kiểm tra toàn bộ bit của `PicParams` (`format_and_sequence_info_flags`, `dw_coding_param_tool_flags`, `dw_coding_setting_picture_property_flags`, `ref_pic_set_st_curr_before`, `w_num_bits_for_short_term_rps_in_slice`) bằng giải mã thật trên GPU!
  - Ngoài ra ở dòng 25: `SYNC_INTERVAL: u32 = 1`, chưa đo `2K` và `4K` ở `60 FPS` thật trên Desktop (decode swapchain) xem có bị rớt nhịp / nghẽn `video codec 0` hay không.

#### (6) `crates/rwp-dxvatest` — **CHƯA cập nhật HEVC để kiểm chứng từng bit**
- **Thực trạng**: `Cargo.toml`, `src/gpu.rs`, `src/run.rs` mới chỉ dùng `rwp-h264`, khóa cứng `H264_VLD_NOFGT` và `ConfigBitstreamRaw == 2`, chỉ đọc `.mp4` `avc1`.
- **Cần làm**: Mở rộng `rwp-dxvatest` để:
  1. Tự nhận MP4 H.264 / MP4 HEVC (hoặc đọc trực tiếp `.rwp` v2/v3), chọn đúng profile H.264 (`raw=2`) hoặc HEVC (`raw=1`).
  2. Giải mã toàn bộ khung -> readback NV12 -> tính Adler-32 so với bảng `.adler.txt` do `ffmpeg -pix_fmt nv12 -f framecrc -` tạo ra (phải đạt **ĐÚNG N/N khung trùng từng bit**!).
  3. Đo **tốc độ giải mã tối đa (`khung/s`)** và mức RAM khi chạy 2K H.264, 2K H.265, 4K H.265.

#### (7) `crates/rwp-pack/src/main.rs` — **CHƯA cập nhật v3 HEVC**
- **Thực trạng**:
  - `info()` (dòng 15–53) chỉ kiểm tra `x[0] & 31` của H.264 và luôn in `"v2 H.264"`. Sẽ báo lỗi `"khung N chứa NAL không phải slice"` với mọi tệp `.rwp` v3 (HEVC)!
  - `pack` (dòng 76) chỉ gọi `convert_video_h264` 1080p, chưa có tùy chọn preset (`720p`, `1080p`, `2k`, `4k`, `h264`, `hevc`) phục vụ test CLI nhanh.

#### (8) `prebuilt\*.exe` — Bản dựng cũ hơn mã nguồn hiện tại
- `prebuilt\rwp-player.exe` (640,512 B) và `prebuilt\rwp-studio.exe` (6,806,232 B) trong zip là từ `12/13/2026` **trước** các sửa đổi HEVC (`v3`, `rwp-hevc`, `mf_h264` v3, `video.rs` HEVC). Cần build lại sau khi sửa xong `rwp-studio` và kiểm chứng HEVC.

---

## 4. Trạng thái biên dịch & test kiểm tra tại thời điểm bàn giao (14/12/2026)

Kết quả chạy lệnh thực tế ngay trước khi đóng gói zip:
1. **`cargo test --offline -p rwp-h264 -p rwp-hevc --target x86_64-pc-windows-msvc`**:
   - **`rwp-h264`**: **ĐẠT** — `22 passed` (unit tests trong `src/lib.rs` + `src/dxva/tests.rs`) + `6 passed` (`tests/mp4.rs`) = **28 passed, 0 failed**.
   - **`rwp-hevc`**: **ĐẠT** (nhưng thiếu module `dxva::tests` như đã nêu ở mục 3.2.1!) — **3 passed, 0 failed**, **0 warnings**.
2. **Các crate có phụ thuộc bên ngoài (`rwp-common`, `rwp-compiler`, `rwp-player`) với `--offline`**:
   - Trên máy hiện tại, thư mục `C:\Users\Hord_\.cargo\registry\cache` đã bị dọn bớt các file `.crate` cũ từ lúc `12/13/2026 4:20 PM` (dù `C:\Users\Hord_\.cargo\registry\src` vẫn còn 594 thư mục giải nén), nên chạy `--offline` báo `error: failed to download cc v1.13.0` / `crossbeam-deque v0.8.8` / `serde v1.0.229`.
   - Khi chạy bình thường **có kết nối mạng** (bỏ `--offline`), Cargo sẽ tải lại cache và biên dịch bình thường.
   - *(Lưu ý: `rwp-common`, `rwp-compiler`, `rwp-player` đã từng biên dịch & test qua trong các bước trước đó khi cache còn đủ, tuy nhiên sau sửa đổi cuối cần chạy lại toàn bộ ở môi trường có mạng sau khi fix các mục 3.2).*
3. **`rwp-studio`**: Chưa biên dịch được cho đến khi thêm nhánh `Kind::V3Hevc` vào `worker.rs` (và hoàn thiện UI trong `app.rs`).

---

## 5. Kế hoạch từng bước để hoàn thành & đo đạc (Cho AI / phiên tiếp theo)

### Bước 1: Vá nhanh lỗi nhỏ & kiểm chứng unit test
1. Thêm `#[cfg(test)] mod tests;` vào cuối `crates/rwp-hevc/src/dxva.rs`.
2. Sửa `allow_fallback` trong `crates/rwp-compiler/src/mf_h264.rs` để không chạy lại H.264 khi lỗi đến từ nguồn vào / lệch tỉ lệ khung hình.
3. Chạy `cargo test -p rwp-common -p rwp-h264 -p rwp-hevc -p rwp-compiler -p rwp-player --target x86_64-pc-windows-msvc` (có mạng để khôi phục Cargo cache).

### Bước 2: Kiểm chứng giải mã GPU HEVC từng bit (`rwp-dxvatest`)
1. Cập nhật `crates/rwp-dxvatest` (`Cargo.toml`, `gpu.rs`, `run.rs`) để hỗ trợ cả H.264 (`raw=2`) và HEVC (`raw=1`).
2. Dùng `ffmpeg` (nếu có sẵn trên máy) tạo video mẫu chuyển động (ví dụ `mandelbrot` hoặc `testsrc2` kết hợp `rotate`/chuyển động, **không đứng yên** để kiểm tra thật bitrate & tham chiếu P-frame):
   - 1080p60 (`1920×1080`)
   - 2K60 (`2560×1440`) — tạo cả H.264 và HEVC
   - 4K60 (`3840×2160`) — HEVC
3. Tạo bảng chuẩn bằng `ffmpeg -i <clip> -pix_fmt nv12 -f framecrc -` (cột CRC là Adler-32 kiểu FFmpeg khởi đầu `a=0,b=0`) và chạy `rwp-dxvatest`:
   - Kiểm tra đạt **ĐÚNG N/N khung** cho HEVC!
   - Nếu khung 0 hoặc khung P sai: kiểm tra thử nộp 3 buffer (bỏ `Qmatrix` khi `scaling_list_enabled == false`) vs 4 buffer (`FLAT_QMATRIX`), kiểm tra `PicParams` đối chiếu `dxva2_hevc.c` của FFmpeg.
   - Bổ sung test mẫu MP4 HEVC vào `rwp-hevc` và `rwp-compiler` (`mp4_to_rwp3`).

### Bước 3: Benchmark **2K H.264 vs 2K H.265** và **4K H.265** -> Chốt kiến trúc
Chạy đo thực tế trên máy Windows 11 (Radeon Vega, 8 luồng logic):
1. Cập nhật `rwp-pack` hỗ trợ `.rwp` v3 và CLI `pack <in> <out> [720p|1080p|2k|4k] [h264|hevc]`.
2. Dùng `rwp-compiler` / `rwp-pack` đóng gói 3 bản `.rwp` có thời lượng đủ dài (~15–30s, 60 FPS):
   - **2K (`2560×1440`) H.264** vs **2K (`2560×1440`) H.265**
   - **4K (`3840×2160`) H.265**
3. Đo song song:
   - Dung lượng file (MB) & bitrate trung bình (MB/s đọc đĩa).
   - Tốc độ giải mã tối đa (`khung/s`) trong `rwp-dxvatest`.
   - Khi chạy `rwp-player.exe --measure` phát nền thật:
     - `% CPU` (1 nhân và toàn CPU) từ log `[đo]`.
     - `Private Working Set` (có trim & `--no-trim`), `GPU local` / `non-local` (DXGI trong log `[đo]`).
     - `% GPU Video Codec 0` qua PowerShell `Get-Counter '\GPU Engine(*codec*)\Utilization Percentage'`.
     - Thời gian `decode` / `Present` mỗi tick ở 60 FPS.
4. Dựa trên số đo thật, quyết định **2K dùng H.264 hay H.265** và cập nhật `optimal_codec_for_size(2560, 1440)` trong `crates/rwp-compiler/src/mf_h264.rs` (kèm chỉnh bitrate VBR nếu cần giảm nghẽn `video codec 0`).

### Bước 4: Hoàn thiện `rwp-studio` & Build bàn giao
1. Cập nhật `crates/rwp-studio/src/worker.rs` (`Kind::V3Hevc` + nối `VideoEncodeOptions` từ `AppSettings`).
2. Cập nhật `crates/rwp-studio/src/app.rs` (mục **"Độ phân giải chuyển đổi"** 5 lựa chọn `720p / 1080p / 2K / 4K / Tùy chọn` trong Cài đặt + bảng chọn phụ cho `Tùy chọn` + hiển thị rõ định dạng ở Thư viện).
3. Chạy `cargo test --workspace` và `cargo clippy --workspace --all-targets`.
4. Build release với `crt-static`, copy sang `prebuilt/`, chạy kiểm tra `dumpbin /dependents prebuilt\rwp-player.exe` (xác nhận không phụ thuộc DLL runtime ngoài hệ thống), và test trực tiếp giao diện Studio + phát hình nền sau icon desktop + Hard Pause.

---

## 6. Môi trường biên dịch & lệnh chuẩn trên máy này

Toolchain Windows MSVC đã xác nhận có trên máy:
```powershell
$env:PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64;C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64;C:\Users\Hord_\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" + $env:PATH
$env:LIB = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207\lib\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\ucrt\x64"
$env:INCLUDE = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207\include;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\ucrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\um;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\shared"
$env:RUSTFLAGS = "-C target-feature=+crt-static"

cargo test --workspace --target x86_64-pc-windows-msvc
cargo build --release --workspace --target x86_64-pc-windows-msvc
```

> Lưu ý kiểm tra nhanh file nặng trong workspace gốc: `node_modules/` (775,76 MB) và `rust-wallpaper/target/` (1396,14 MB) không bao giờ đóng gói vào zip bàn giao. Zip bàn giao chỉ chứa `rust-wallpaper/` sạch (~4–5 MB khi kèm `prebuilt/`, hoặc ~0,3 MB nếu bỏ `prebuilt/`).
