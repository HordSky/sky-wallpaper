# Bàn giao: Sky Wallpaper, sau bước 5a (13/12/2026)

Dán nội dung này kèm `sky-wallpaper-buoc4f.zip` (`prebuilt\rwp-player.exe` phải dài 567808 byte) cho phiên làm việc mới. Mã thật đúng hơn tài liệu này nếu hai bên khác nhau.
Người dùng đồng ý cho viết mã ("làm đi, cố đừng để lỗi"). Hướng đã chọn: **đường 2** (player tự giải mã H.264 bằng GPU qua D3D11/DXVA, không Media Foundation, mục tiêu Memory dưới 10 MB). Chữ giao diện, ghi chú, báo cáo bằng tiếng Việt, ngắn gọn. Không ghi "đã đạt" khi chưa đo.

## 1. Trạng thái

| Việc | Trạng thái |
|---|---|
| Mục 1: hiện mặt NV12 sau icon bằng decode swapchain | **Đã xác nhận trên máy người dùng** (thấy vạch màu sau icon). |
| Mục 2: đọc và kiểm tra luồng H.264 (`rwp-h264`) + bộ đọc MP4 thuần Rust | **Xong, kiểm chứng trên video thật** (khớp từng byte với ffmpeg). |
| Mục 3a: cấu trúc DXVA, POC, khung tham chiếu, bitstream slice ngắn | Xong, test đối chiếu `dxva.h`. |
| Mục 3b: giải mã thật trên GPU (`rwp-dxvatest`) | **Đã chạy thật trên máy người dùng, đạt:** 204/204 khung trùng từng bit với ffmpeg, 559 khung/s, phát 30,0 khung/s không trễ nhịp, Memory 2,7 MB sau trim khi giải mã liên tục. **Còn chờ người dùng xác nhận bằng mắt video nằm SAU icon.** |
| **Bước 4a: định dạng `.rwp` v2** (`rwp-common::v2`) | **Xong, 9 test đạt** (ghi/đọc lại từng byte, từ chối header/chỉ mục hỏng, cắt cụt ở mọi độ dài, sửa byte ngẫu nhiên không panic). |
| **Bước 4b: bộ chuyển đổi sang v2** (`rwp-compiler::h264`, `mf_h264`) | Phần Rust thuần (mp4 -> v2): **xong, kiểm chứng trên video thật** (xem mục 9). Phần Media Foundation (video bất kỳ -> mp4 tạm): **biên dịch chéo + clippy sạch, CHƯA chạy trên Windows.** |
| Công cụ thử `rwp-pack` (`prebuilt\\rwp-pack.exe`) | Chờ người dùng chạy (mục 6). |
| **Bước 4c: player phát `.rwp` v2** | **Người dùng đã chạy trên Windows, nhận xét "ổn"**, có số `--measure` (mục 11). Chưa xác nhận rõ: hình nằm sau icon, Hard Pause rồi phát tiếp, đổi màn hình. |
| **Bước 4d: Studio chọn H.264/BC1, IPC báo định dạng** | Mã xong, biên dịch chéo + clippy không lỗi. **Chưa xác nhận từng phần trên Windows** (mục 6). |
| Điều tra CPU | **Đã có số (mục 13):** đặt FPS phát 30 trong Cài đặt giảm CPU từ khoảng 9% xuống 3,75% một nhân. Chờ người dùng xem chuyển động 30 FPS có ổn không. |

Nợ từ các bước trước (chưa xác nhận): BC1 đạt 60/60 FPS (vẽ từ 59 khung/s); số Cached giảm khi player tạm dừng (bản 1c); nút Thử H.264 trong Studio và nhận xét chất lượng hình; đo bộ nhớ đồ họa (Private Working Set không tính VRAM/bộ nhớ GPU dùng chung) và Memory khi `--no-trim`; chưa thử clip 60 FPS thật (hai video thử đều 30 FPS).

## 2. Số đo thật của người dùng
* GPU: AMD Radeon(TM) Graphics, feature level 11.1. Driver báo 29 profile, có `H264_VLD_NOFGT`, đầu ra NV12.
* 9 cấu hình decoder cho 1920x1088 NV12, **tất cả `ConfigBitstreamRaw=2`** (slice ngắn; theo FFmpeg: 1 = dài, 2 = ngắn). Chỉ cần đường slice ngắn.
* Decode swapchain tạo được với cờ texture `DECODER|SHADER_RESOURCE`, gắn DirectComposition trên desktop kiểu `ProgmanChild` (Win11 24H2). Memory: 3,4 MB sau device video, 8,5 MB sau decode swapchain, 0,5 MB sau `EmptyWorkingSet` (chưa giải mã gì, chưa nói được gì về mục tiêu 10 MB).
* Video thử (do `rwp-spike` mã hóa): `thu-h264.mp4` 1080p 30 FPS 204 khung 6,9 MB (8,1 Mbps); `anime-girl...h264-1.mp4` (= `gui-claude.mp4`, nguồn 4K thu về 1080p) 280 khung 13,3 MB (11,4 Mbps).

* **Kết quả `dxva-test.txt` (rwp-dxvatest, 1080p 30 FPS 204 khung):** khung 0 đúng ngay với `Reserved16Bits=3` (mã 3e106a29), 204/204 khung trùng từng bit; giải mã tối đa 559 khung/s; phát 25 giây đúng 30,0 khung/s, trễ nhịp 0, lỗi Present 0. Memory (Private WS): 0,9 MB lúc đầu, 3,3 sau device video, 4,8 sau decoder + 4 mặt NV12, 22,3 sau decode swapchain (trước trim), **2,7 MB sau trim 3 giây khi đang giải mã liên tục**, 2,6 lúc kết thúc.
* Hai video 4K `abby-and-boar-...-h264-1/-2.mp4` (do `rwp-spike` mã hóa) thực chất 1080p/30 FPS/204 khung, 6,9 MB; hai file giải mã ra đúng cùng 204 khung.

## 3. Điều đã kiểm chứng về luồng của bộ mã hóa Media Foundation
Phân tích bằng `rwp-h264`, đối chiếu ffprobe/ffmpeg `trace_headers`:
* High profile, level 4.0, mã hóa 1920x1088 cắt về 1080, progressive, 4:2:0 8-bit. **Không B-frame, 1 khung tham chiếu**, `pic_order_cnt_type = 2`, GOP 30 (IDR mỗi giây), khung đầu là IDR.
* **CAVLC** (không CABAC), `transform_8x8_mode = 0`, không bảng lượng tử riêng. Có thể thử bật CABAC để nén tốt hơn (không bắt buộc).
* **Mỗi khung đúng 1 slice**, mọi khung đều là khung tham chiếu (`nal_ref_idc = 3`).
* Khung lớn nhất 281 KB (khung IDR), nên bộ đệm 512 KB đủ.
* Giải mã sạch bằng ffmpeg (không lỗi). Xem một khung: không vỡ khối, màu tự nhiên.
* Bitrate thật thấp hơn 20 Mbps đã đặt vì VBR và cảnh ít chi tiết, không phải do bỏ qua thiết lập.
* **VUI không khai báo màu** (`video_signal_type_present_flag = 0`): luồng không tự mang BT.709. Player phải tự biết "BT.709, dải 16 đến 235" (từ header .rwp v2 và `SetColorSpace`). **Chưa xác nhận** Source Reader của `rwp-spike` thật sự đổi RGB sang YUV theo BT.709 (mã có đặt `MF_MT_YUV_MATRIX=BT709`). Cách kiểm: so màu video giải mã với video gốc, hoặc cho `rwp-spike` mã hóa một clip có màu thuần đã biết rồi đo Y/Cb/Cr.
* PSNR/SSIM so với nguồn **chưa đo** (không có video gốc trong phiên này).

## 4. Việc đã làm ở bước 3a (file nào, vì sao)
* `crates/rwp-h264` (đã đưa vào workspace):
  * `src/lib.rs`: SPS, PPS, slice header, `check()`. Sửa gợi ý clippy, thêm `pub mod mp4; pub mod dxva;`.
  * `src/mp4.rs` (mới): đọc MP4. Từ chối MP4 phân mảnh, chặn mọi kích thước/offset/tràn số, duyệt `stsc` một lượt.
  * `src/dxva.rs` + `src/dxva/tests.rs` (mới): `PicParams`, `Qmatrix`, `SliceShort` (đóng gói 1 byte), `Session` (POC kiểu 0 và 2, 1 khung tham chiếu, `pick_surface`), `write_bitstream`. Tham số ảnh điền theo `dxva2_h264.c` của FFmpeg (`Reserved16Bits = 3`, `ContinuationFlag = 1`, bit `MinLumaBipredSize8x8` khi level >= 3.1, `IntraPicFlag` khi mọi slice là I).
  * `tests/mau.mp4`, `tests/mp4.rs`, `examples/`: dữ liệu và công cụ kiểm tra.
* `crates/rwp-dxvatest` (mới): `gpu.rs` (decoder, nạp 4 buffer, đọc ngược), `run.rs` (3 giai đoạn), `adler.rs`, `view.rs`, `util.rs`. Dùng lại `desktop.rs` của player qua `#[path]`.
* `prebuilt/rwp-dxvatest.exe` (mới), `prebuilt/*.adler.txt` (mã chuẩn ffmpeg cho `thu-h264` và `gui-claude`). 4 exe cũ giữ nguyên từng byte.
* Đã đổi Cargo.toml (workspace, thêm 2 crate, opt-level 3 cho chúng) và README.

## 5. Quyết định thiết kế cần giữ
* Bộ chuyển đổi: Media Foundation ghi mp4 tạm, rồi **bộ đọc mp4 thuần Rust** lấy mẫu ghi vào .rwp v2. Player không bao giờ nạp Media Foundation.
* 4 mặt NV12 trong **một mảng texture** `BIND_DECODER|SHADER_RESOURCE`, dùng chung cho decoder và decode swapchain (không bộ đệm BGRA). Mặt đích phải khác mặt tham chiếu và **2 mặt vừa hiện** (màn hình còn đọc mặt cũ thêm tối đa một nhịp quét). Với luồng hiện tại luân phiên 3 mặt, mặt thứ 4 dành cho khung không tham chiếu.
* Bitstream slice ngắn: mỗi slice là `00 00 01` + NAL, đệm 0 cho tròn 128 byte, slice cuối cộng cả phần đệm vào `SliceBytesInBuffer`. `NumMBsInBuffer = mb_count` cho bitstream và điều khiển slice. Thứ tự nộp: tham số ảnh, ma trận lượng tử (phẳng 16), bitstream, điều khiển slice.
* Decoder tạo với kích thước mã hóa 1920x1088; chỉ lấy vùng hiển thị 1080 bằng source rect của swapchain.
* `rwp-dxvatest` tự kiểm chứng: Adler-32 khởi đầu 0 (đúng `av_adler32_update(0, ...)` của FFmpeg) trên 1920x1080 luma rồi 1920x540 chroma, so với bảng `ffmpeg -pix_fmt nv12 -f framecrc`. Nếu khung IDR đầu sai, tự thử `Reserved16Bits = 0`.

## 6. Việc đang dở và việc tiếp theo

**Đang dở:** chờ người dùng nhận xét chuyển động ở FPS phát 30. Nếu ổn thì không cần sửa mã vì CPU. Tùy chọn thêm: chuyển đổi lại video với "FPS tối đa 30" (khác với FPS phát trong Cài đặt) để giảm số khung phải giải mã, chưa đo. Công tắc thử "không cho driver tạo luồng riêng" mới chỉ đề xuất, chưa làm, cần người dùng đồng ý.

**Còn chờ xác nhận trên Windows:**
1. Đã rõ: tệp đang phát nằm trong cache của Studio và là H.264, nên `mf_h264.rs` đã chạy được trên máy người dùng.
2. Hình H.264 nằm SAU icon.
3. Mở ứng dụng toàn màn hình rồi thoát: RAM giảm, hình hiện lại không vỡ, không đứng. Đổi màn hình.
4. Studio: video không 16:9 ở chế độ H.264 báo tự chuyển sang BC1; BC1 cũ vẫn phát; thanh trạng thái ghi "Đang phát H.264".
5. Memory khi `--no-trim`.

**Sau đó:** cắt hình cho nguồn không 16:9, kiểm tra màu BT.709 (mục 3), thử CABAC, đo bộ nhớ đồ họa. Lỗi `0xC00D36C4` trong `thu-h264.txt` chưa rõ chương trình nào tạo, chưa điều tra.

## 6b. Nếu lần chạy sau có sự cố

* Khung 0 sai khi chạy `rwp-dxvatest`: xem trung bình Y/Cb/Cr và mã đo được (file `dxva-adler-<tên>.txt` ghi mã mọi khung). Toàn 0 = chưa giải mã; Y=0, Cb=Cr=0 = khung xanh. Đối chiếu từng trường `PicParams` với `dxva2_h264.c`. Khung 0 đúng nhưng khung P sai: nghi `RefFrameList`, `FrameNumList`, `FieldOrderCntList`, `UsedForReferenceFlags`.
* `rwp-pack pack` báo "không có bộ giải mã Windows": codec nguồn (ví dụ HEVC) chưa cài trên máy; thử video H.264.
* `rwp-pack pack` báo luồng không đạt: dòng lỗi liệt kê đúng điều kiện nào trong mục 6.1 bị vi phạm.

## 7. Dựng và kiểm tra (Linux)
* Rust: `micromamba create -n rs -c conda-forge rust rust-std-x86_64-pc-windows-gnu`; `apt-get install gcc-mingw-w64-x86-64 binutils-mingw-w64-x86-64`; mạng cần cho crates.io, conda.anaconda.org, github.com.
* Lấy micromamba: tải `https://conda.anaconda.org/conda-forge/linux-64/micromamba-2.10.0-0.tar.bz2`, giải nén `bin/micromamba`.
* `cargo test -p rwp-common -p rwp-h264 -p rwp-compiler -p rwp-dxvatest -p rwp-player -p rwp-nv12test -p rwp-pack` (số test: 18/15/7/20/6/6/13).
* Dựng exe: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc cargo build --release -p rwp-dxvatest --target x86_64-pc-windows-gnu` (khoảng 40 giây), đặt `CARGO_TARGET_DIR` ngoài dự án.
* ffmpeg chỉ để tạo mẫu và đối chiếu, không nằm trong app. Cấu trúc DXVA đối chiếu bằng `/usr/share/mingw-w64/include/dxva.h`.

## 8. Ghi chú phiên khôi phục (12/12/2026)
* Zip 3a của phiên gốc không còn: `rwp-h264` và phần tính toán của `rwp-dxvatest` được dựng lại từ bản ghi hội thoại (26 test đạt, mô phỏng 2 video ra đúng số cũ).
* `gpu.rs` và `run.rs` được VIẾT LẠI (ngắn hơn bản gốc), biên dịch chéo và clippy sạch, chưa chạy trên Windows.

## 9. Bước 4a và 4b: đã làm gì, kiểm chứng ra sao (12/12/2026)
* `rwp-common/src/v2.rs` (+ `v2/tests.rs`): `HeaderV2` (header 4096 byte: kích thước mã hóa và hiển thị, FPS dạng phân số, số khung, SPS/PPS, BT.709 dải giới hạn), `Writer` (ghi tuần tự, bảng chỉ mục ghi cuối file), `Reader` (kiểm tra chỉ mục: các khung liền nhau, khung đầu là IDR, tổng khớp `data_size`; đọc tuần tự qua `BufReader` 512 KB), `split_nals`/`join_nals`, `detect` (v1 hay v2). Khung lưu dạng lặp [u32 độ dài][NAL slice]; SPS/PPS chỉ nằm ở header. Mọi kích thước và offset đều kiểm tra biên.
* `rwp-h264`: tách `Checker` (kiểm tra từng NAL) ra khỏi `check()` để kiểm tra video dài theo luồng. 20 + 6 test cũ vẫn đạt.
* `rwp-compiler/src/h264.rs`: `mp4_to_rwp2` (đọc mp4 bằng `rwp_h264::mp4`, kiểm tra mọi NAL, ghi v2 vào `.part` rồi đổi tên; hủy hoặc lỗi thì xóa `.part`); `fps_fraction` (ưu tiên 24/30/60/120 kiểu NTSC 1000/1001). `mf_h264.rs` (Windows): mã hóa bằng Media Foundation theo thiết lập của `rwp-spike`, bỏ bớt khung khi nguồn > 60 FPS, từ chối nguồn không 16:9. Player không nạp Media Foundation.
* **Đã kiểm chứng trên video thật** (`thu-h264.mp4` 204 khung, `gui-claude.mp4` 280 khung): đổi sang `.rwp`, dựng lại luồng Annex B từ `.rwp` (`cargo run --example rwp2_tool -- annexb`), cho ffmpeg giải mã, so md5 NV12 từng khung với giải mã mp4 gốc: **204/204 và 280/280 khung giống hệt**. `rwp-pack info` đọc lại cả hai file đạt.
* **Chưa kiểm chứng:** `mf_h264.rs` chưa chạy trên Windows (chỉ biên dịch chéo + clippy); tốc độ mã hóa; nguồn > 60 FPS và nguồn NTSC thật; chưa có clip 60 FPS.
* Test: `cargo test -p rwp-common -p rwp-h264 -p rwp-compiler -p rwp-dxvatest -p rwp-player -p rwp-nv12test`. Test video thật của compiler chỉ chạy khi đặt biến `RWP_TEST_MP4=<đường dẫn mp4>`, không thì bỏ qua.

## 10. Bước 4c và 4d: đã làm gì, kiểm chứng ra sao (13/12/2026)

**Bước 4c (player):**
* `rwp-player/src/video.rs` (mới, chỉ Windows): `VideoGfx` = device video + decoder + mảng 4 mặt NV12 + decode swapchain gắn DirectComposition, lấy từ `rwp-dxvatest` (đã chạy thật). Thứ tự khởi động giữ như đã kiểm chứng: giải mã khung đầu, rồi mới tạo swapchain và hiện. `SYNC_INTERVAL = 1` (giá trị đã chạy đúng ở 30 FPS; **chưa đo ở 60 FPS**).
* `rwp-player/src/stream.rs` (mới, không đụng GPU): `Stream` đọc khung từ `rwp_common::v2::Reader`, chọn mặt NV12 (mặt đích khác mặt tham chiếu và khác 2 mặt vừa hiện), đi tiếp thì giải mã cả khung lỡ nhịp (khung sau tham chiếu khung trước), lùi hoặc bắt đầu lại thì nhảy về IDR gần nhất, và bỏ qua mọi khung trước một IDR nằm giữa khung hiện tại và khung đích. `pacing::decode_plan` quyết định kế hoạch đó.
* `rwp-common::v2`: thêm `fps_rounded`, `idr_at_or_before`, `seek_to`, `read_header` (đọc nhanh 4096 byte đầu cho thư viện Studio).
* `rwp-player/src/app.rs`: nhận diện v1/v2 bằng `v2::detect`; `Info` dùng chung cho BC1 và H.264; Hard Pause và `drop_gfx` nhả cả `vgfx` lẫn `video` (đóng tệp, bộ đệm đọc, trạng thái giải mã). `--no-dcomp` làm hình nền H.264 báo lỗi (cần DirectComposition). Đường BC1 giữ nguyên.
* Test: `cargo test -p rwp-player` có 13 test. Hai test chạy trên video thật chỉ chạy khi đặt `RWP_TEST_RWP=<tệp .rwp v2>` (tạo bằng `rwp-pack mp4`): 5 chuỗi nhảy khung ngẫu nhiên (đều, lỡ nhịp, lặp vòng, tiếp tục ở chỗ bất kỳ), kiểm tra không giải mã đè mặt đang hiện, `RefFrameList` luôn trỏ đúng mặt khung trước, số khung giải mã mỗi lần nhảy không vượt một GOP. Đạt với `thu-h264` (204 khung) và `gui-claude` (280 khung). Đây chỉ kiểm tra THỨ TỰ và CHỌN MẶT; việc giải mã thật trên GPU chỉ kiểm chứng ở `rwp-dxvatest`.

**Bước 4d (Studio + IPC):**
* `StatusInfo.codec` (mới, `#[serde(default)]`): player báo "BC1"/"H.264"; bản player cũ không gửi trường này vẫn đọc được (có test với JSON cũ).
* `rwp-studio`: `worker::read_meta` (v1 hoặc v2), `worker::convert` với `ConvMode::{H264, Bc1}` (mặc định H.264). Ở chế độ H.264 nếu `rwp_compiler::convert_video_h264` trả `Unsupported` (ví dụ không 16:9) thì tự chuyển sang BC1 và hiện ghi chú. Dọn thêm tệp dở dang `.rwp.enc.mp4`. Bỏ module `h264.rs` (nút "Thử H.264" của bước 2b).
* `mf_h264.rs` (Media Foundation) vẫn **chưa chạy trên Windows**: đường H.264 trong Studio phụ thuộc vào nó. Nếu mã hóa lỗi, thử `rwp-pack pack` để xem thông báo chi tiết, hoặc dùng BC1.

**Dựng:** `prebuilt\\rwp-player.exe`, `rwp-studio.exe`, `rwp-pack.exe` dựng lại ở bước này (biên dịch chéo Linux, release). `rwp-dxvatest.exe`, `rwp-nv12test.exe`, `rwp-spike.exe` giữ nguyên từng byte.

**Ghi chú phiên khôi phục (13/12/2026):** thư mục làm việc của phiên trước (đã làm 4c và 4d dở) bị mất. Phần mã 4c/4d được áp lại lên đúng `sky-wallpaper-buoc4b.zip` từ bản ghi các lệnh của phiên đó (heredoc và các script vá). Có vài dòng bị mất thụt lề trong bản ghi và đã sửa tay; không đổi logic. Đối chiếu: số test mỗi crate khớp bản phiên trước (18/15/7/20/6/6/13) và kích thước `rwp-player.exe` (565.760 byte) và `rwp-pack.exe` (515.140 byte) trùng từng byte với bản phiên trước dựng. Đó là bằng chứng gián tiếp, không phải so sánh từng byte mã nguồn.

## 11. Số đo CPU trong `--measure` (13/12/2026)

Người dùng thấy Task Manager ghi rwp-player 0,6% CPU, 4,0 MB, GPU 0% và hỏi vì sao tốn CPU. Đã thêm vào `--measure` một dòng `[đo] CPU của tiến trình` mỗi 5 giây: % trên MỘT nhân, tách "người dùng" và "hệ thống/driver", và quy ra số Task Manager (chia cho số luồng logic). Kèm một type alias `DecodeFn` trong `stream.rs` (không đổi hành vi).

**Số đo thật của người dùng (3 báo cáo liên tiếp, bản chưa có dòng CPU):** file 60 FPS (phát 60/60), vẽ 60,0 khung/s, 0 khung nhảy, 0 lần xử lý quá chu kỳ. ReadFile 2,3 đến 3,0 MB/s. Private WS 1,9 đến 4,7 MB (có trim mỗi 30 giây), Working Set 3,6 đến 7,5 MB, GPU local 22,0 MB. Mỗi tick 0,9 đến 1,0 ms trung bình (lớn nhất 4,4 đến 6,0 ms); "đọc" (đọc + nộp khung cho decoder) 0,82 đến 0,95 ms, Present 0,07 ms. Đo riêng ở Linux, phần mã của ta (đọc, tách NAL, ghi bitstream) khoảng 0,09 đến 0,11 ms mỗi khung, nên phần còn lại **có thể** nằm trong driver (chưa xác nhận).

## 12. Phiên khôi phục 13/12/2026 (lần 2)
* Zip `sky-wallpaper-buoc4d.zip` gửi vào phiên này là bản 4d ĐẦU TIÊN (`rwp-player.exe` 565.760 byte), chưa có dòng CPU: hai bản cùng tên. Đã áp lại bản vá từ bản ghi `handoff.md`; dựng ra `rwp-player.exe` **567.808 byte**, đúng bằng bản mới nhất. Test 18/15/7/20/6/6/13 đạt (2 test trên video thật tự bỏ qua vì phiên này không có video mẫu).
* Từ đây đặt tên `sky-wallpaper-buoc4e.zip` để không trùng.

## 13. Số đo CPU khi đang phát (13/12/2026, máy 8 luồng logic)
Tệp H.264 1080p 60 FPS, 480 khung, do Studio tạo.

| | Phát 60 | Phát 30 (Cài đặt), tệp vẫn 60 |
|---|---|---|
| CPU một nhân | khoảng 9,2% (8,1 đến 10,3; 5 báo cáo) | 3,75% (2 báo cáo) |
| Quy ra cả CPU | khoảng 1,2% | 0,47% |
| Vẽ / nhảy / quá chu kỳ | 60,0 / 0 / 0 | 30,0 / 0 / 0 |
| "đọc" mỗi tick | 0,73 đến 0,88 ms (1 khung) | 1,28 đến 1,39 ms (2 khung) |
| Private WS (có trim) | tối đa 5,0 MB | 2,6 đến 4,7 MB |

Dự đoán trước đó "hạ FPS phát gần như không giảm CPU" là **SAI**: vẫn giải mã 60 khung/s nhưng CPU giảm khoảng 60%. Suy luận (chưa chứng minh): phần lớn chi phí đi theo số lần thức dậy và Present, không theo số khung giải mã.



## 14. Bản 5a: bộ đo CPU theo luồng và theo lệnh DXVA (13/12/2026) - ĐỌC PHẦN NÀY TRƯỚC
**Yêu cầu gốc của người dùng:** player ăn khoảng 1,6% CPU (Task Manager), muốn xuống 0,1 đến 0,2% mà không giảm chất lượng. Đánh giá đã nói: ở 60 FPS khó đạt nếu chi phí nằm trong driver; cách chắc chắn duy nhất là giảm số khung. Người dùng đã đồng ý làm bản ĐO trước ("ok"), chưa sửa cách phát.

**Đã làm (mã trong zip này, không đổi cách phát):**
* `crates/rwp-player/src/cpu.rs` + `cpu/tests.rs` (mới, thuần tính toán): bảng chênh lệch chu kỳ theo luồng (`ThreadTracker`, dùng BTreeMap, KHÔNG dùng HashMap vì làm exe nạp thêm bcryptprimitives.dll), tần số hiệu dụng ước tính, thống kê từng lệnh (`call::*`, `record`, `take_calls`), hàm định dạng dòng log. 7 test mới.
* `thread_cpu.rs` (mới, Windows): `QueryThreadCycleTime`, `QueryProcessCycleTime`, liệt kê luồng bằng Toolhelp, nhãn "module+offset" qua `NtQueryInformationThread`.
* `measure.rs`: `stamp()`/`record()`, `Metrics::prime()` (mốc đầu + đo chi phí chính phép đo), `report_detail()`. `app.rs`: đo `on_timer` và `advance`. `video.rs`: đo Begin, Get/Fill/Release 4 bộ đệm, Submit, End, Present. `Cargo.toml`: thêm feature `Win32_System_Diagnostics_ToolHelp`, `Win32_System_WindowsProgramming`.
* Test: test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;  . Player có 20 test (13 cũ + 7 mới). Cảnh báo clippy ở các tệp mới: 0 dòng. `rwp-player.exe` mới: 591360 byte (bản 4f: 567808). Danh sách DLL nhập trùng bản 4f.

**CHƯA kiểm chứng:** phần gọi API Windows của `thread_cpu.rs` chưa chạy lần nào (Wine lỗi trong sandbox); `--measure` mới chưa chạy trên máy người dùng; chưa có số nào về nơi CPU đi vào.

**Việc tiếp theo:**
1. Người dùng thoát player từ khay, chạy `prebuilt\rwp-player.exe --measure` với video 60 FPS khoảng 60 giây, gửi các dòng chứa `[đo` trong `%LOCALAPPDATA%\RustWallpaper\player.log` (dòng "Nạp ..." có đường dẫn người dùng, xóa nếu ngại).
2. Đọc log: bảng luồng (luồng chính hay luồng driver), dòng "chi phí từng lệnh", dòng "luồng chính ngoài on_timer" (chi phí thức dậy). Số % chỉ đáng tin khi dòng tổng báo "tần số hiệu dụng ước tính" (cần trên 3 giây CPU).
3. Dựa vào số đo mới đề xuất: giảm số lần thức dậy/Present, công tắc thử "không cho driver tạo luồng riêng" (cần người dùng đồng ý), hoặc chuyển đổi video với FPS tối đa 30. Không ghi "đã đạt" khi chưa đo.

**Ghi chú phiên:** zip 4f người dùng gửi là bản gốc (TIEP-TUC cũ, mã trùng 4e). Bản này đã sửa ba chỗ lỗi thời: Media Foundation (`mf_h264.rs`) đã chạy được trên máy người dùng qua Studio; nút "Thử H.264" đã bỏ ở 4d. `ket-qua-do.txt` là số đo cũ của bước 1b (11/12), BC1. Dựng/kiểm tra: xem mục 7. Máy người dùng: Ryzen 5 3500U, Radeon Vega, Win11 build 26200, 8 luồng logic.
