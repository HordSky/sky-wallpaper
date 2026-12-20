//! Device D3D11, bộ giải mã H.264 / H.265 (DXVA slice ngắn) và đọc ngược khung để kiểm chứng.

use crate::adler;
use crate::nguon::{Params, SURFACES};
use rwp_h264::dxva;
use rwp_hevc::dxva as hevc_dxva;
use std::ffi::c_void;
use std::time::Duration;
use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

/// 0x8000000A: bộ giải mã đang bận, thử lại sau.
const E_PENDING: HRESULT = HRESULT(0x8000_000Au32 as i32);
/// `DXVA2_NoEncrypt`.
const NO_ENCRYPT: GUID = GUID::from_u128(0x1b81bed0_a0c7_11d3_b984_00c04f2e73c5);

pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub name: String,
}

pub unsafe fn create_device() -> Result<Gpu, String> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
    let adapter: Option<IDXGIAdapter1> = factory.cast::<IDXGIFactory6>().ok().and_then(|f| {
        f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
            .ok()
    });
    let mut name = String::from("mặc định");
    if let Some(d) = adapter.as_ref().and_then(|a| a.GetDesc1().ok()) {
        let n = d
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(d.Description.len());
        name = String::from_utf16_lossy(&d.Description[..n]);
    }
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    let (mut device, mut ctx) = (None, None);
    D3D11CreateDevice(
        adapter.as_deref(),
        driver,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut ctx),
    )
    .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
    Ok(Gpu {
        device: device.ok_or("không có device")?,
        ctx: ctx.ok_or("không có context")?,
        name,
    })
}

unsafe fn nv12_texture(
    g: &Gpu,
    w: u32,
    h: u32,
    array: u32,
    usage: D3D11_USAGE,
    bind: u32,
    cpu: u32,
) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: array,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let mut t = None;
    g.device
        .CreateTexture2D(&desc, None, Some(&mut t))
        .map_err(|e| format!("CreateTexture2D NV12 x{array}: {e}"))?;
    t.ok_or_else(|| "CreateTexture2D không trả về texture".into())
}

pub struct Decoder {
    vctx: ID3D11VideoContext,
    dec: ID3D11VideoDecoder,
    views: Vec<ID3D11VideoDecoderOutputView>,
    /// Mảng texture NV12, dùng chung với decode swapchain.
    pub tex: ID3D11Texture2D,
    mb_count: u32,
    /// Kích thước mặt NV12 (HEVC: bội 128, như player).
    pub tex_w: u32,
    pub tex_h: u32,
}

impl Decoder {
    /// `w`, `h`: kích thước mã hóa.
    pub unsafe fn new(g: &Gpu, w: u32, h: u32, hevc: bool) -> Result<Decoder, String> {
        let vd: ID3D11VideoDevice = g.device.cast().map_err(|e| format!("ID3D11VideoDevice: {e}"))?;
        let vctx: ID3D11VideoContext = g.ctx.cast().map_err(|e| format!("ID3D11VideoContext: {e}"))?;
        let profile = if hevc { D3D11_DECODER_PROFILE_HEVC_VLD_MAIN } else { D3D11_DECODER_PROFILE_H264_VLD_NOFGT };
        let (tex_w, tex_h) = if hevc { hevc_dxva::surface_size(w, h) } else { (w, h) };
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
            let ok = |raw: u32| if hevc { raw == 1 || raw == 2 } else { raw == 2 };
            if vd.GetVideoDecoderConfig(&desc, i, &mut c).is_ok() && ok(c.ConfigBitstreamRaw) {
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

        let bind = D3D11_BIND_DECODER.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let tex = nv12_texture(g, tex_w, tex_h, u32::from(SURFACES), D3D11_USAGE_DEFAULT, bind, 0)?;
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
            mb_count: if hevc { 0 } else { (w / 16) * (h / 16) },
            tex_w,
            tex_h,
        })
    }

    pub unsafe fn decode(&self, surface: u8, pp: Params<'_>, slices: &[&[u8]]) -> Result<(), String> {
        let view = self.views.get(usize::from(surface)).ok_or("mặt ngoài mảng")?;
        let mut tries = 0;
        while let Err(e) = self.vctx.DecoderBeginFrame(&self.dec, view, 0, None) {
            tries += 1;
            if e.code() != E_PENDING || tries > 50 {
                return Err(format!("DecoderBeginFrame: {e}"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        // Đã BeginFrame thì luôn phải EndFrame, kể cả khi nộp lỗi.
        let submitted = match pp {
            Params::H264(pp) => self.submit(pp, slices),
            Params::Hevc(pp) => self.submit_hevc(pp, slices),
        };
        let ended = self
            .vctx
            .DecoderEndFrame(&self.dec)
            .map_err(|e| format!("DecoderEndFrame: {e}"));
        submitted.and(ended)
    }

    /// Giống `Decoder::submit` của player: không nộp ma trận lượng tử trừ khi `RWP_HEVC_QMATRIX=1`.
    unsafe fn submit_hevc(&self, pp: &hevc_dxva::PicParams, slices: &[&[u8]]) -> Result<(), String> {
        let mut bufs = vec![self.put(D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, |d| copy(d, pp.as_bytes()))?];
        if std::env::var_os("RWP_HEVC_QMATRIX").is_some_and(|v| v == "1") {
            bufs.push(self.put(D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, |d| {
                copy(d, hevc_dxva::FLAT_QMATRIX.as_bytes())
            })?);
        }
        let mut ctrl = Vec::new();
        bufs.push(self.put(D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, |d| {
            hevc_dxva::write_bitstream_into(d, slices, &mut ctrl).map_err(str::to_string)
        })?);
        bufs.push(self.put(D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, |d| {
            copy(d, hevc_dxva::slices_as_bytes(&ctrl))
        })?);
        self.vctx
            .SubmitDecoderBuffers(&self.dec, &bufs)
            .map_err(|e| format!("SubmitDecoderBuffers: {e}"))
    }

    unsafe fn submit(&self, pp: &dxva::PicParams, slices: &[&[u8]]) -> Result<(), String> {
        let qm = dxva::flat_qmatrix();
        let a = self.put(D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, |d| {
            copy(d, pp.as_bytes())
        })?;
        let b = self.put(D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, |d| {
            copy(d, qm.as_bytes())
        })?;
        let mut ctrl = Vec::new();
        let mut c = self.put(D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, |d| {
            let (len, s) = dxva::write_bitstream(d, slices)?;
            ctrl = s;
            Ok(len)
        })?;
        c.NumMBsInBuffer = self.mb_count;
        let mut e = self.put(D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, |d| {
            copy(d, dxva::slices_as_bytes(&ctrl))
        })?;
        e.NumMBsInBuffer = self.mb_count;
        self.vctx
            .SubmitDecoderBuffers(&self.dec, &[a, b, c, e])
            .map_err(|e| format!("SubmitDecoderBuffers: {e}"))
    }

    /// Xin bộ đệm của driver, ghi bằng `fill` (trả về số byte), trả lại.
    unsafe fn put(
        &self,
        kind: D3D11_VIDEO_DECODER_BUFFER_TYPE,
        fill: impl FnOnce(&mut [u8]) -> Result<usize, String>,
    ) -> Result<D3D11_VIDEO_DECODER_BUFFER_DESC, String> {
        let (mut size, mut ptr) = (0u32, std::ptr::null_mut::<c_void>());
        self.vctx
            .GetDecoderBuffer(&self.dec, kind, &mut size, &mut ptr)
            .map_err(|e| format!("GetDecoderBuffer({}): {e}", kind.0))?;
        let written = if ptr.is_null() {
            Err("bộ đệm rỗng".to_string())
        } else {
            fill(std::slice::from_raw_parts_mut(ptr.cast::<u8>(), size as usize))
        };
        let released = self.vctx.ReleaseDecoderBuffer(&self.dec, kind);
        let len = written?;
        released.map_err(|e| format!("ReleaseDecoderBuffer({}): {e}", kind.0))?;
        Ok(D3D11_VIDEO_DECODER_BUFFER_DESC {
            BufferType: kind,
            DataSize: len as u32,
            ..Default::default()
        })
    }
}

fn copy(dst: &mut [u8], src: &[u8]) -> Result<usize, String> {
    dst.get_mut(..src.len())
        .ok_or("bộ đệm driver quá nhỏ")?
        .copy_from_slice(src);
    Ok(src.len())
}

pub struct Readback {
    staging: ID3D11Texture2D,
    w: usize,
    h: usize,
    coded_h: usize,
}

impl Readback {
    pub unsafe fn new(g: &Gpu, coded_w: u32, coded_h: u32, w: u32, h: u32) -> Result<Readback, String> {
        let cpu = D3D11_CPU_ACCESS_READ.0 as u32;
        let staging = nv12_texture(g, coded_w, coded_h, 1, D3D11_USAGE_STAGING, 0, cpu)?;
        Ok(Readback {
            staging,
            w: w as usize,
            h: h as usize,
            coded_h: coded_h as usize,
        })
    }

    /// (Adler-32 của vùng hiển thị, trung bình Y/Cb/Cr). Map chờ GPU giải mã xong.
    pub unsafe fn read(&self, g: &Gpu, dec: &Decoder, surface: u8) -> Result<(u32, (f64, f64, f64)), String> {
        g.ctx
            .CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &dec.tex, u32::from(surface), None);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        g.ctx
            .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut m))
            .map_err(|e| format!("Map: {e}"))?;
        let pitch = m.RowPitch as usize;
        let out = if m.pData.is_null() || pitch < self.w {
            Err("Map trả về dữ liệu không dùng được".to_string())
        } else {
            let base = m.pData as *const u8;
            let y = std::slice::from_raw_parts(base, pitch * self.coded_h);
            let uv = std::slice::from_raw_parts(base.add(pitch * self.coded_h), pitch * self.coded_h / 2);
            adler::nv12_adler(y, pitch, uv, pitch, self.w, self.h)
                .and_then(|a| Ok((a, adler::nv12_means(y, pitch, uv, pitch, self.w, self.h)?)))
        };
        g.ctx.Unmap(&self.staging, 0);
        out
    }
}
