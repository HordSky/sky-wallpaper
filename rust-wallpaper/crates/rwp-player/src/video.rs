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
        let tdesc = D3D11_TEXTURE2D_DESC {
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
        device
            .CreateTexture2D(&tdesc, None, Some(&mut tex))
            .map_err(|e| format!("CreateTexture2D NV12: {e}"))?;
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

/// Phần hiện hình. Hủy trước decoder và device (thứ tự khai báo của `VideoGfx`).
struct Swap {
    sc: IDXGIDecodeSwapChain,
    // Thứ tự hủy: surface, visual, target, device, rồi mới tới swapchain.
    _surface: IUnknown,
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    _dcomp: IDCompositionDevice,
    handle: HANDLE,
}

impl Drop for Swap {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub struct VideoGfx {
    swap: Option<Swap>,
    decoder: Decoder,
    ctx: ID3D11DeviceContext,
    device: ID3D11Device,
    adapter3: Option<IDXGIAdapter3>,
    sync_interval: u32,
    pub description: String,
}

impl VideoGfx {
    /// Tạo device có hỗ trợ video và bộ giải mã (chưa hiện gì).
    pub fn new(coded_w: u32, coded_h: u32, hevc: bool) -> Result<VideoGfx, String> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
            let adapter: Option<IDXGIAdapter1> = factory.cast::<IDXGIFactory6>().ok().and_then(|f| {
                f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER).ok()
            });
            let mut name = String::from("mặc định");
            if let Some(d) = adapter.as_ref().and_then(|a| a.GetDesc1().ok()) {
                let n = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                name = String::from_utf16_lossy(&d.Description[..n]);
            }
            let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
            let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            if crate::measure::options().single_thread {
                flags |= D3D11_CREATE_DEVICE_SINGLETHREADED;
            }
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                adapter.as_deref(),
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
            let adapter3: Option<IDXGIAdapter3> = dxgi.GetAdapter().ok().and_then(|a| a.cast().ok());
            let decoder = Decoder::new(&device, &ctx, coded_w, coded_h, hevc)?;
            Ok(VideoGfx {
                swap: None,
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
    }

    /// Giải mã một khung (xem `Stream::advance_with`).
    pub fn advance(&mut self, video: &mut Video, target: u32) -> Result<u8, String> {
        let dec = &mut self.decoder;
        video.advance_with(target, &mut |surface, pp, slices| unsafe { dec.decode(surface, pp, slices) })
    }
/// Tạo decode swapchain trên mảng texture của decoder và gắn vào cửa sổ nền bằng DirectComposition.
    /// Phải gọi SAU khi đã giải mã khung đầu (đúng thứ tự đã kiểm chứng ở rwp-dxvatest).
    pub fn bind(&mut self, hwnd: HWND, win_w: u32, win_h: u32, vid_w: u32, vid_h: u32) -> Result<(), String> {
        unsafe {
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
                Ok(Swap { sc, _surface: surface, _visual: visual, _target: target, _dcomp: dc, handle })
            })();
            match built {
                Ok(s) => {
                    self.swap = Some(s);
                    Ok(())
                }
                Err(e) => {
                    let _ = CloseHandle(handle);
                    Err(e)
                }
            }
        }
    }

    /// Hiện mặt `surface` (đã giải mã xong) lên màn hình.
    pub fn present(&self, surface: u8) -> Result<FrameTiming, GfxError> {
        let sw = self.swap.as_ref().ok_or_else(|| GfxError::Other("chưa gắn bề mặt".into()))?;
        unsafe {
            let t0 = qpc_now();
            let stamp = measure::stamp();
            let hr = sw.sc.PresentBuffer(u32::from(surface), self.sync_interval, DXGI_PRESENT(0));
            let t1 = qpc_now();
            measure::record(call::PRESENT, stamp);
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                return Err(GfxError::DeviceLost);
            }
            if hr.is_err() {
                return Err(GfxError::Other(format!("PresentBuffer: {hr:?}")));
            }
            Ok(FrameTiming { submit: 0, present: t1 - t0 })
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
        self.swap = None; // hủy decode swapchain + DirectComposition trước
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
        }
        log("Đã nhả decoder, texture NV12 và device video");
    }
}
