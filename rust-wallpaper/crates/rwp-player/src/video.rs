//! Phát `.rwp` v2 (H.264): giải mã bằng GPU (D3D11 Video / DXVA, slice ngắn) rồi hiện bằng
//! decode swapchain gắn DirectComposition. Không dùng Media Foundation.
//!
//! Phần giải mã và phần hiện hình lấy nguyên từ `rwp-dxvatest` (đã chạy thật trên máy người dùng:
//! 204/204 khung trùng từng bit với ffmpeg, phát đúng nhịp), chỉ đổi nguồn khung sang `.rwp` v2
//! và thêm: nhảy về IDR khi tiếp tục phát, giải mã bù khi lỡ nhịp, nhả toàn bộ tài nguyên khi Hard Pause.

use crate::cpu::call;
use crate::gfx::{FrameTiming, GfxError};
use crate::measure;
use crate::stream::{FrameParams, SURFACES};
use crate::util::{log, qpc_now};
use rwp_h264::dxva as h264_dxva;
use rwp_hevc::dxva as hevc_dxva;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::{IUnknown, Interface, GUID, HRESULT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

/// SyncInterval của PresentBuffer: giá trị đã chạy đúng nhịp ở rwp-dxvatest (30 FPS). Chưa đo ở 60 FPS.
const SYNC_INTERVAL: u32 = 1;
/// 0x8000000A: bộ giải mã đang bận, thử lại sau.
const E_PENDING: HRESULT = HRESULT(0x8000_000Au32 as i32);
/// `DXVA2_NoEncrypt`.
const NO_ENCRYPT: GUID = GUID::from_u128(0x1b81bed0_a0c7_11d3_b984_00c04f2e73c5);
/// Bật khi decode swapchain đã từng lỗi lúc hiện khung: các lần gắn sau dùng Video Processor.
static DECODE_SWAPCHAIN_BROKEN: AtomicBool = AtomicBool::new(false);
pub use crate::stream::Stream as Video;

// ---------------------------------------------------------------------------
// Bộ giải mã (lấy từ rwp-dxvatest/src/gpu.rs)
// ---------------------------------------------------------------------------

pub struct Decoder {
    vctx: ID3D11VideoContext,
    dec: ID3D11VideoDecoder,
    views: Vec<ID3D11VideoDecoderOutputView>,
    /// Mảng texture NV12, dùng chung với decode swapchain.
    tex: ID3D11Texture2D,
    mb_count: u32,
    h264_ctrl: Vec<h264_dxva::SliceShort>,
    hevc_ctrl: Vec<hevc_dxva::SliceShort>,
    /// HEVC: nộp thêm buffer ma trận lượng tử phẳng. Mặc định tắt, giống FFmpeg khi `scaling_list_enabled == 0`
    /// (Checker đã loại mọi luồng có bảng lượng tử). Bật bằng biến môi trường `RWP_HEVC_QMATRIX=1` để so sánh
    /// trên driver thật nếu khung HEVC giải mã sai.
    hevc_send_qm: bool,
}

impl Decoder {
    /// `w`, `h`: kích thước mã hóa.
    unsafe fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        w: u32,
        h: u32,
        hevc: bool,
    ) -> Result<Decoder, String> {
        let vd: ID3D11VideoDevice = device.cast().map_err(|e| format!("ID3D11VideoDevice: {e}"))?;
        let vctx: ID3D11VideoContext = ctx.cast().map_err(|e| format!("ID3D11VideoContext: {e}"))?;
        let profile = if hevc {
            D3D11_DECODER_PROFILE_HEVC_VLD_MAIN
        } else {
            D3D11_DECODER_PROFILE_H264_VLD_NOFGT
        };
        let desc = D3D11_VIDEO_DECODER_DESC {
            Guid: profile,
            SampleWidth: w,
            SampleHeight: h,
            OutputFormat: DXGI_FORMAT_NV12,
        };
        let n = vd
            .GetVideoDecoderConfigCount(&desc)
            .map_err(|e| format!("GetVideoDecoderConfigCount: {e}"))?;
        let mut best: Option<D3D11_VIDEO_DECODER_CONFIG> = None;
        for i in 0..n {
            let mut c = D3D11_VIDEO_DECODER_CONFIG::default();
            if vd.GetVideoDecoderConfig(&desc, i, &mut c).is_ok()
                && if hevc {
                    c.ConfigBitstreamRaw == 1 || c.ConfigBitstreamRaw == 2
                } else {
                    c.ConfigBitstreamRaw == 2
                }
            {
                let plain = c.guidConfigBitstreamEncryption == NO_ENCRYPT;
                if best.is_none() || plain {
                    best = Some(c);
                }
                if plain {
                    break;
                }
            }
        }
        let cfg = best.ok_or("driver không có cấu hình slice ngắn")?;

        // HEVC: mặt giải mã phải là bội 128 (đặc tả DXVA HEVC, FFmpeg cũng vậy); vùng đệm bị
        // `SetSourceRect` cắt bỏ khi hiện.
        let (tw, th) = if hevc { hevc_dxva::surface_size(w, h) } else { (w, h) };
        let mut tdesc = D3D11_TEXTURE2D_DESC {
            Width: tw,
            Height: th,
            MipLevels: 1,
            ArraySize: u32::from(SURFACES),
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_DECODER.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        if let Err(first) = device.CreateTexture2D(&tdesc, None, Some(&mut tex)) {
            // Một số driver không nhận mảng NV12 có thêm cờ SHADER_RESOURCE (player không cần cờ này).
            log(&format!("CreateTexture2D NV12 (DECODER|SHADER_RESOURCE) lỗi: {first}; thử chỉ DECODER"));
            tdesc.BindFlags = D3D11_BIND_DECODER.0 as u32;
            device
                .CreateTexture2D(&tdesc, None, Some(&mut tex))
                .map_err(|e| format!("CreateTexture2D NV12: {e}"))?;
        }
        let tex: ID3D11Texture2D = tex.ok_or("CreateTexture2D không trả về texture")?;
        let mut views = Vec::new();
        for slice in 0..u32::from(SURFACES) {
            let vdesc = D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC {
                DecodeProfile: profile,
                ViewDimension: D3D11_VDOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VDOV { ArraySlice: slice },
                },
            };
            let mut v = None;
            vd.CreateVideoDecoderOutputView(&tex, &vdesc, Some(&mut v))
                .map_err(|e| format!("CreateVideoDecoderOutputView({slice}): {e}"))?;
            views.push(v.ok_or("không có output view")?);
        }
        let dec = vd
            .CreateVideoDecoder(&desc, &cfg)
            .map_err(|e| format!("CreateVideoDecoder: {e}"))?;
        Ok(Decoder {
            vctx,
            dec,
            views,
            tex,
            mb_count: w.div_ceil(16) * h.div_ceil(16),
            h264_ctrl: Vec::with_capacity(if hevc { 0 } else { 4 }),
            hevc_ctrl: Vec::with_capacity(if hevc { 4 } else { 0 }),
            hevc_send_qm: hevc && std::env::var_os("RWP_HEVC_QMATRIX").is_some_and(|v| v == "1"),
        })
    }

    unsafe fn decode(&mut self, surface: u8, pp: FrameParams<'_>, slices: &[&[u8]]) -> Result<(), String> {
        let view = self.views.get(usize::from(surface)).ok_or("mặt ngoài mảng")?;
        let mut tries = 0;
        let stamp = measure::stamp();
        while let Err(e) = self.vctx.DecoderBeginFrame(&self.dec, view, 0, None) {
            tries += 1;
            if e.code() != E_PENDING || tries > 50 {
                return Err(format!("DecoderBeginFrame: {e}"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        measure::record(call::BEGIN, stamp);
        // Đã BeginFrame thì luôn phải EndFrame, kể cả khi nộp lỗi.
        let submitted = self.submit(pp, slices);
        let stamp = measure::stamp();
        let ended = self.vctx.DecoderEndFrame(&self.dec).map_err(|e| format!("DecoderEndFrame: {e}"));
        measure::record(call::END, stamp);
        submitted.and(ended)
    }

    unsafe fn submit(&mut self, pp: FrameParams<'_>, slices: &[&[u8]]) -> Result<(), String> {
        let mb_count = self.mb_count;
        let send_qm = self.hevc_send_qm;
        let vctx = &self.vctx;
        let dec = &self.dec;
        let (bufs, n_bufs): ([D3D11_VIDEO_DECODER_BUFFER_DESC; 4], usize) = match pp {
            FrameParams::H264(pp) => {
                let a = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, |d| {
                    copy(d, pp.as_bytes())
                })?;
                let b = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, |d| {
                    copy(d, h264_dxva::FLAT_QMATRIX.as_bytes())
                })?;
                let ctrl = &mut self.h264_ctrl;
                let mut c = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, |d| {
                    h264_dxva::write_bitstream_into(d, slices, ctrl).map_err(str::to_string)
                })?;
                c.NumMBsInBuffer = mb_count;
                let mut e = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, |d| {
                    copy(d, h264_dxva::slices_as_bytes(ctrl))
                })?;
                e.NumMBsInBuffer = mb_count;
                ([a, b, c, e], 4)
            }
            FrameParams::Hevc(pp) => {
                let a = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, |d| {
                    copy(d, pp.as_bytes())
                })?;
                let b = if send_qm {
                    Some(Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, |d| {
                        copy(d, hevc_dxva::FLAT_QMATRIX.as_bytes())
                    })?)
                } else {
                    None
                };
                let ctrl = &mut self.hevc_ctrl;
                let mut c = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, |d| {
                    hevc_dxva::write_bitstream_into(d, slices, ctrl).map_err(str::to_string)
                })?;
                c.NumMBsInBuffer = 0; // HEVC không có macroblock: FFmpeg nộp 0
                let e = Self::put(vctx, dec, D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, |d| {
                    copy(d, hevc_dxva::slices_as_bytes(ctrl))
                })?;
                match b {
                    Some(b) => ([a, b, c, e], 4),
                    None => ([a, c, e, D3D11_VIDEO_DECODER_BUFFER_DESC::default()], 3),
                }
            }
        };
        let stamp = measure::stamp();
        let submitted = vctx
            .SubmitDecoderBuffers(dec, &bufs[..n_bufs])
            .map_err(|e| format!("SubmitDecoderBuffers: {e}"));
        measure::record(call::SUBMIT, stamp);
        submitted
    }

    /// Xin bộ đệm của driver, ghi bằng `fill` (trả về số byte), trả lại.
    unsafe fn put(
        vctx: &ID3D11VideoContext,
        dec: &ID3D11VideoDecoder,
        kind: D3D11_VIDEO_DECODER_BUFFER_TYPE,
        fill: impl FnOnce(&mut [u8]) -> Result<usize, String>,
    ) -> Result<D3D11_VIDEO_DECODER_BUFFER_DESC, String> {
        let slot = buf_slot(kind);
        let (mut size, mut ptr) = (0u32, std::ptr::null_mut::<c_void>());
        let stamp = measure::stamp();
        vctx.GetDecoderBuffer(dec, kind, &mut size, &mut ptr)
            .map_err(|e| format!("GetDecoderBuffer({}): {e}", kind.0))?;
        measure::record(call::buf(slot, call::GET), stamp);
        let stamp = measure::stamp();
        let written = if ptr.is_null() {
            Err("bộ đệm rỗng".to_string())
        } else {
            fill(std::slice::from_raw_parts_mut(ptr.cast::<u8>(), size as usize))
        };
        measure::record(call::buf(slot, call::FILL), stamp);
        let stamp = measure::stamp();
        let released = vctx.ReleaseDecoderBuffer(dec, kind);
        measure::record(call::buf(slot, call::RELEASE), stamp);
        let len = written?;
        released.map_err(|e| format!("ReleaseDecoderBuffer({}): {e}", kind.0))?;
        Ok(D3D11_VIDEO_DECODER_BUFFER_DESC { BufferType: kind, DataSize: len as u32, ..Default::default() })
    }
}

/// Vị trí bộ đệm trong bảng đo `cpu::call` (chỉ để thống kê, không ảnh hưởng giải mã).
fn buf_slot(kind: D3D11_VIDEO_DECODER_BUFFER_TYPE) -> usize {
    if kind == D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS {
        0
    } else if kind == D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX {
        1
    } else if kind == D3D11_VIDEO_DECODER_BUFFER_BITSTREAM {
        2
    } else {
        3
    }
}

fn copy(dst: &mut [u8], src: &[u8]) -> Result<usize, String> {
    dst.get_mut(..src.len()).ok_or("bộ đệm driver quá nhỏ")?.copy_from_slice(src);
    Ok(src.len())
}

// ---------------------------------------------------------------------------
// Device + decoder + decode swapchain gắn DirectComposition
// ---------------------------------------------------------------------------

/// Cách đưa khung NV12 đã giải mã lên màn hình.
enum Path {
    /// Đường chính: decode swapchain (không sao chép khung, tốn ít tài nguyên nhất).
    Decode { sc: IDXGIDecodeSwapChain, _surface: IUnknown, handle: HANDLE },
    /// Đường dự phòng khi driver/màn hình không nhận decode swapchain:
    /// Video Processor đổi NV12 sang BGRA rồi hiện bằng swapchain thường.
    Blit {
        sc: IDXGISwapChain1,
        vctx: ID3D11VideoContext,
        vp: ID3D11VideoProcessor,
        inputs: Vec<ID3D11VideoProcessorInputView>,
        output: ID3D11VideoProcessorOutputView,
    },
}

/// Phần hiện hình. Hủy trước decoder và device (thứ tự khai báo của `VideoGfx`).
struct Swap {
    path: Path,
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    _dcomp: IDCompositionDevice,
}

impl Drop for Swap {
    fn drop(&mut self) {
        if let Path::Decode { handle, .. } = &self.path {
            unsafe {
                let _ = CloseHandle(*handle);
            }
        }
    }
}

/// Gắn nội dung (decode surface hoặc swapchain) vào cửa sổ nền bằng DirectComposition.
unsafe fn attach_visual(
    dxgi: &IDXGIDevice,
    hwnd: HWND,
    content: &IUnknown,
) -> Result<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual), String> {
    let dc: IDCompositionDevice = DCompositionCreateDevice(dxgi).map_err(|e| format!("DComposition: {e}"))?;
    let target = dc.CreateTargetForHwnd(hwnd, true).map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
    let visual = dc.CreateVisual().map_err(|e| format!("CreateVisual: {e}"))?;
    visual.SetContent(content).map_err(|e| format!("SetContent: {e}"))?;
    target.SetRoot(&visual).map_err(|e| format!("SetRoot: {e}"))?;
    dc.Commit().map_err(|e| format!("Commit: {e}"))?;
    Ok((dc, target, visual))
}

pub struct VideoGfx {
    swaps: Vec<Swap>,
    decoder: Decoder,
    ctx: ID3D11DeviceContext,
    device: ID3D11Device,
    adapter3: Option<IDXGIAdapter3>,
    sync_interval: u32,
    pub description: String,
}

impl VideoGfx {
    /// Tạo device có hỗ trợ video và bộ giải mã (chưa hiện gì).
    /// Thử GPU tiết kiệm điện trước; nếu GPU đó không giải mã được thì thử GPU mặc định.
    pub fn new(coded_w: u32, coded_h: u32, hevc: bool) -> Result<VideoGfx, String> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
            let low_power: Option<IDXGIAdapter1> = factory.cast::<IDXGIFactory6>().ok().and_then(|f| {
                f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER).ok()
            });
            let result = match low_power {
                Some(a) => match Self::on_adapter(Some(&a), coded_w, coded_h, hevc) {
                    Ok(v) => Ok(v),
                    Err(first) => {
                        log(&format!("GPU tiết kiệm điện không dùng được ({first}); thử GPU mặc định"));
                        Self::on_adapter(None, coded_w, coded_h, hevc)
                    }
                },
                None => Self::on_adapter(None, coded_w, coded_h, hevc),
            };
            result.map_err(|e| {
                if hevc {
                    format!("GPU này không giải mã được video H.265. Hãy thêm lại video và chọn 1080p (H.264). Chi tiết: {e}")
                } else {
                    e
                }
            })
        }
    }

    unsafe fn on_adapter(
        adapter: Option<&IDXGIAdapter1>,
        coded_w: u32,
        coded_h: u32,
        hevc: bool,
    ) -> Result<VideoGfx, String> {
        let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        if crate::measure::options().single_thread {
            flags |= D3D11_CREATE_DEVICE_SINGLETHREADED;
        }
        let base: Option<IDXGIAdapter> = adapter.and_then(|a| a.cast().ok());
        let (mut device, mut ctx) = (None, None);
        D3D11CreateDevice(
            base.as_ref(),
            driver,
            HMODULE::default(),
            flags,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
        .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        let device: ID3D11Device = device.ok_or("không có device")?;
        let ctx: ID3D11DeviceContext = ctx.ok_or("không có context")?;
        let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
        let used = dxgi.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
        let mut name = String::from("mặc định");
        if let Ok(d) = used.GetDesc() {
            let n = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
            name = String::from_utf16_lossy(&d.Description[..n]);
        }
        let adapter3: Option<IDXGIAdapter3> = used.cast().ok();
        let decoder = Decoder::new(&device, &ctx, coded_w, coded_h, hevc)?;
        Ok(VideoGfx {
            swaps: Vec::new(),
            decoder,
            ctx,
            device,
            adapter3,
            sync_interval: SYNC_INTERVAL,
            description: format!(
                "giải mã {} bằng GPU ({name})",
                if hevc { "H.265/HEVC" } else { "H.264" }
            ),
        })
    }

    /// Giải mã một khung (xem `Stream::advance_with`).
    pub fn advance(&mut self, video: &mut Video, target: u32) -> Result<u8, String> {
        let dec = &mut self.decoder;
        video.advance_with(target, &mut |surface, pp, slices| unsafe { dec.decode(surface, pp, slices) })
    }
    /// Gắn hình vào một cửa sổ nền.
    #[allow(dead_code)]
    pub fn bind(&mut self, hwnd: HWND, win_w: u32, win_h: u32, vid_w: u32, vid_h: u32) -> Result<(), String> {
        self.bind_many(&[(hwnd, win_w, win_h)], vid_w, vid_h)
    }

    /// Gắn cùng một khung hình NV12 đã giải mã lên một hoặc nhiều cửa sổ màn hình.
    /// Chỉ giải mã một lần nên các màn hình luôn đồng bộ khung hình và tiết kiệm bộ nhớ.
    /// Phải gọi SAU khi đã giải mã khung đầu (đúng thứ tự đã kiểm chứng ở rwp-dxvatest).
    pub fn bind_many(&mut self, targets: &[(HWND, u32, u32)], vid_w: u32, vid_h: u32) -> Result<(), String> {
        self.bind_many_opts(targets, vid_w, vid_h, "fill", "auto")
    }

    /// Gắn cùng một khung hình NV12 lên một hoặc nhiều màn hình kèm tùy chọn hướng & tỷ lệ.
    pub fn bind_many_opts(
        &mut self,
        targets: &[(HWND, u32, u32)],
        vid_w: u32,
        vid_h: u32,
        fit: &str,
        orientation: &str,
    ) -> Result<(), String> {
        if targets.is_empty() {
            return Err("không có màn hình nào để hiển thị".into());
        }
        self.swaps.clear();
        // Chỉ dùng decode swapchain khi phủ kín & không xoay; các chế độ fit/stretch/xoay đi qua Video Processor phần cứng.
        let need_vp = fit != "fill" || !matches!(orientation, "auto" | "landscape");
        // RWP_FORCE_VP=1: ép dùng đường dự phòng để thử nó trên máy vốn chạy được đường chính.
        let forced = std::env::var_os("RWP_FORCE_VP").is_some_and(|v| v == "1");
        let skip = need_vp || forced || DECODE_SWAPCHAIN_BROKEN.load(Ordering::Relaxed);
        let mut swaps = Vec::with_capacity(targets.len());
        let (mut n_decode, mut n_blit) = (0usize, 0usize);

        unsafe {
            for (i, &(hwnd, win_w, win_h)) in targets.iter().enumerate() {
                let mut first_error = String::new();
                let mut bound: Option<Swap> = None;
                if !skip {
                    match self.bind_decode(hwnd, win_w, win_h, vid_w, vid_h) {
                        Ok(s) => {
                            bound = Some(s);
                            n_decode += 1;
                        }
                        Err(e) => {
                            log(&format!("Màn hình {i}: decode swapchain không dùng được ({e}); chuyển sang Video Processor"));
                            first_error = e;
                        }
                    }
                }
                let sw = match bound {
                    Some(s) => s,
                    None => match self.bind_blit(hwnd, win_w, win_h, vid_w, vid_h, fit, orientation) {
                        Ok(s) => {
                            n_blit += 1;
                            s
                        }
                        Err(e) if first_error.is_empty() => return Err(format!("Màn hình {i}: {e}")),
                        Err(e) => return Err(format!("Màn hình {i}: {first_error}; đường dự phòng cũng lỗi: {e}")),
                    },
                };
                swaps.push(sw);
            }
        }
        self.swaps = swaps;
        if targets.len() == 1 {
            if n_decode == 1 {
                log("Cách hiện: decode swapchain");
            } else {
                log("Cách hiện: Video Processor (dự phòng)");
            }
        } else {
            log(&format!(
                "Cách hiện: đồng bộ {} màn hình ({n_decode} decode swapchain, {n_blit} Video Processor)",
                targets.len()
            ));
        }
        Ok(())
    }

    unsafe fn bind_decode(&self, hwnd: HWND, win_w: u32, win_h: u32, vid_w: u32, vid_h: u32) -> Result<Swap, String> {
        // 0x0003 = COMPOSITIONOBJECT_ALL_ACCESS
        let handle = DCompositionCreateSurfaceHandle(0x0003, None).map_err(|e| format!("surface handle: {e}"))?;
        let built = (|| -> Result<Swap, String> {
            let dxgi: IDXGIDevice = self.device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
            let adapter = dxgi.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
            let media: IDXGIFactoryMedia = adapter.GetParent().map_err(|e| format!("IDXGIFactoryMedia: {e}"))?;
            let res: IDXGIResource = self.decoder.tex.cast().map_err(|e| format!("IDXGIResource: {e}"))?;
            let sc = media
                .CreateDecodeSwapChainForCompositionSurfaceHandle(
                    &self.device,
                    Some(handle),
                    &DXGI_DECODE_SWAP_CHAIN_DESC { Flags: 0 },
                    &res,
                    None::<&IDXGIOutput>,
                )
                .map_err(|e| format!("CreateDecodeSwapChain: {e}"))?;
            let (l, t, r, b) = crate::view::cover_source_rect(vid_w, vid_h, win_w, win_h);
            sc.SetSourceRect(&RECT { left: l, top: t, right: r, bottom: b })
                .map_err(|e| format!("SetSourceRect: {e}"))?;
            sc.SetTargetRect(&RECT { left: 0, top: 0, right: win_w as i32, bottom: win_h as i32 })
                .map_err(|e| format!("SetTargetRect: {e}"))?;
            sc.SetDestSize(win_w, win_h).map_err(|e| format!("SetDestSize: {e}"))?;
            sc.SetColorSpace(DXGI_MULTIPLANE_OVERLAY_YCbCr_FLAG_BT709)
                .map_err(|e| format!("SetColorSpace: {e}"))?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&dxgi).map_err(|e| format!("DComposition: {e}"))?;
            let target = dc.CreateTargetForHwnd(hwnd, true).map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
            let visual = dc.CreateVisual().map_err(|e| format!("CreateVisual: {e}"))?;
            let surface = dc.CreateSurfaceFromHandle(handle).map_err(|e| format!("CreateSurfaceFromHandle: {e}"))?;
            visual.SetContent(&surface).map_err(|e| format!("SetContent: {e}"))?;
            target.SetRoot(&visual).map_err(|e| format!("SetRoot: {e}"))?;
            dc.Commit().map_err(|e| format!("Commit: {e}"))?;
            Ok(Swap { path: Path::Decode { sc, _surface: surface, handle }, _visual: visual, _target: target, _dcomp: dc })
        })();
        if built.is_err() {
            let _ = CloseHandle(handle);
        }
        built
    }

    unsafe fn bind_blit(
        &self,
        hwnd: HWND,
        win_w: u32,
        win_h: u32,
        vid_w: u32,
        vid_h: u32,
        fit: &str,
        orientation: &str,
    ) -> Result<Swap, String> {
        let dxgi: IDXGIDevice = self.device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
        let adapter = dxgi.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
        let factory: IDXGIFactory2 = adapter.GetParent().map_err(|e| format!("IDXGIFactory2: {e}"))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: win_w,
            Height: win_h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let sc = factory
            .CreateSwapChainForComposition(&self.device, &desc, None)
            .map_err(|e| format!("CreateSwapChainForComposition: {e}"))?;

        let vd: ID3D11VideoDevice = self.device.cast().map_err(|e| format!("ID3D11VideoDevice: {e}"))?;
        let vctx = self.decoder.vctx.clone();
        let mut tdesc = D3D11_TEXTURE2D_DESC::default();
        self.decoder.tex.GetDesc(&mut tdesc);
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
            InputWidth: tdesc.Width,
            InputHeight: tdesc.Height,
            OutputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
            OutputWidth: win_w,
            OutputHeight: win_h,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let en = vd
            .CreateVideoProcessorEnumerator(&content)
            .map_err(|e| format!("CreateVideoProcessorEnumerator: {e}"))?;
        let vp = vd.CreateVideoProcessor(&en, 0).map_err(|e| format!("CreateVideoProcessor: {e}"))?;

        let mut inputs = Vec::new();
        for slice in 0..u32::from(SURFACES) {
            let idesc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: slice },
                },
            };
            let mut v = None;
            vd.CreateVideoProcessorInputView(&self.decoder.tex, &en, &idesc, Some(&mut v))
                .map_err(|e| format!("CreateVideoProcessorInputView({slice}): {e}"))?;
            inputs.push(v.ok_or("không có input view")?);
        }
        let back: ID3D11Texture2D = sc.GetBuffer(0).map_err(|e| format!("GetBuffer: {e}"))?;
        let odesc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
        };
        let mut output = None;
        vd.CreateVideoProcessorOutputView(&back, &en, &odesc, Some(&mut output))
            .map_err(|e| format!("CreateVideoProcessorOutputView: {e}"))?;
        let output = output.ok_or("không có output view")?;

        let ((sl, st, sr, sb), (dl, dt, dr, db)) =
            crate::view::video_rects(vid_w, vid_h, win_w, win_h, fit, orientation);
        let src = RECT { left: sl, top: st, right: sr, bottom: sb };
        let dst = RECT { left: dl, top: dt, right: dr, bottom: db };
        let full = RECT { left: 0, top: 0, right: win_w as i32, bottom: win_h as i32 };
        let rot = match orientation {
            "rot90" => D3D11_VIDEO_PROCESSOR_ROTATION_90,
            "rot180" => D3D11_VIDEO_PROCESSOR_ROTATION_180,
            "rot270" => D3D11_VIDEO_PROCESSOR_ROTATION_270,
            _ => D3D11_VIDEO_PROCESSOR_ROTATION_IDENTITY,
        };
        vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        vctx.VideoProcessorSetStreamRotation(&vp, 0, rot != D3D11_VIDEO_PROCESSOR_ROTATION_IDENTITY, rot);
        vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&src));
        vctx.VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&dst));
        vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&full));
        // Bit 2 = ma trận BT.709, bit 4..5 = dải danh định (1: 16..235, 2: 0..255).
        let input_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) };
        let output_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 };
        vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &input_cs);
        vctx.VideoProcessorSetOutputColorSpace(&vp, &output_cs);

        let content: IUnknown = sc.cast().map_err(|e| format!("IUnknown: {e}"))?;
        let (dc, target, visual) = attach_visual(&dxgi, hwnd, &content)?;
        Ok(Swap { path: Path::Blit { sc, vctx, vp, inputs, output }, _visual: visual, _target: target, _dcomp: dc })
    }

    /// Hiện mặt `surface` (đã giải mã xong) đồng bộ lên tất cả màn hình đã gắn.
    pub fn present(&self, surface: u8) -> Result<FrameTiming, GfxError> {
        if self.swaps.is_empty() {
            return Err(GfxError::Other("chưa gắn bề mặt".into()));
        }
        unsafe {
            let t0 = qpc_now();
            let stamp = measure::stamp();
            for (i, sw) in self.swaps.iter().enumerate() {
                // Chỉ màn hình đầu chờ vsync; các màn hình phụ hiện ngay cùng khung để không kẹt nhịp khi khác Hz.
                let sync = if i == 0 { self.sync_interval } else { 0 };
                let (hr, what) = match &sw.path {
                    Path::Decode { sc, .. } => {
                        (sc.PresentBuffer(u32::from(surface), sync, DXGI_PRESENT(0)), "PresentBuffer")
                    }
                    Path::Blit { sc, vctx, vp, inputs, output } => {
                        let view = inputs
                            .get(usize::from(surface))
                            .ok_or_else(|| GfxError::Other("mặt ngoài mảng".into()))?;
                        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                            Enable: true.into(),
                            pInputSurface: ManuallyDrop::new(Some(view.clone())),
                            ..Default::default()
                        };
                        let blt = vctx.VideoProcessorBlt(vp, output, 0, std::slice::from_ref(&stream));
                        ManuallyDrop::drop(&mut stream.pInputSurface);
                        match blt {
                            Ok(()) => (sc.Present(sync, DXGI_PRESENT(0)), "Present"),
                            Err(e) => (e.code(), "VideoProcessorBlt"),
                        }
                    }
                };
                if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                    return Err(GfxError::DeviceLost);
                }
                if hr.is_err() {
                    if matches!(sw.path, Path::Decode { .. }) {
                        DECODE_SWAPCHAIN_BROKEN.store(true, Ordering::Relaxed);
                    }
                    return Err(GfxError::Other(format!("màn hình {i} {what}: {hr:?}")));
                }
            }
            let t1 = qpc_now();
            measure::record(call::PRESENT, stamp);
            Ok(FrameTiming { submit: 0, present: t1 - t0 })
        }
    }

    /// Yêu cầu driver GPU nhả staging/temp buffer khỏi RAM chia sẻ ngay.
    pub fn trim(&self) {
        use windows::Win32::Graphics::Dxgi::IDXGIDevice3;
        unsafe {
            if let Ok(d) = self.device.cast::<IDXGIDevice3>() {
                d.Trim();
            }
        }
    }

    /// Bộ nhớ đồ họa mà tiến trình này đang dùng theo DXGI: (local, non-local) byte.
    pub fn video_memory(&self) -> Option<(u64, u64)> {
        let a = self.adapter3.as_ref()?;
        unsafe {
            let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local).ok()?;
            a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local).ok()?;
            Some((local.CurrentUsage, non_local.CurrentUsage))
        }
    }
}

impl Drop for VideoGfx {
    fn drop(&mut self) {
        self.swaps.clear(); // hủy toàn bộ decode swapchain + DirectComposition trước
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
        }
        log("Đã nhả decoder, texture NV12 và device video");
    }
}
