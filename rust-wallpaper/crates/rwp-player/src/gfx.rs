//! D3D11 + DirectComposition: một texture BC1 duy nhất + tam giác phủ màn hình.
//!
//! Toàn bộ tài nguyên GPU nằm trong `Gfx`; hủy `Gfx` (Hard Pause) trả lại gần
//! như toàn bộ Shared GPU Memory.

use std::ffi::c_void;
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

// Bytecode DXBC được build.rs biên dịch trước (không cần d3dcompiler lúc chạy).
static VS_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs.cso"));
static PS_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps.cso"));

pub enum GfxError {
    DeviceLost,
    Other(String),
}

impl From<windows::core::Error> for GfxError {
    fn from(e: windows::core::Error) -> Self {
        GfxError::Other(format!("{e}"))
    }
}

fn err<T>(what: &str, e: windows::core::Error) -> Result<T, String> {
    Err(format!("{what}: {e}"))
}

#[allow(dead_code)]
struct DComp {
    device: IDCompositionDevice,
    target: IDCompositionTarget,
    visual: IDCompositionVisual,
}

pub struct Gfx {
    ctx: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    rtv: ID3D11RenderTargetView,
    tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    sampler: ID3D11SamplerState,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    _device: ID3D11Device,
    _dcomp: Option<DComp>,
    viewport: D3D11_VIEWPORT,
    row_pitch: u32,
    depth_pitch: u32,
    sync_interval: u32,
    adapter3: Option<IDXGIAdapter3>,
    pub description: String,
}

/// Thời gian (đơn vị QPC) của hai pha trong một khung, để chế độ đo biết thời gian đi đâu.
#[derive(Clone, Copy, Default)]
pub struct FrameTiming {
    /// UpdateSubresource + các lệnh vẽ (phía CPU, chưa tính GPU chạy xong).
    pub submit: i64,
    /// Present (có thể chờ DWM nếu hàng đợi khung đầy).
    pub present: i64,
}

impl Gfx {
    /// `win_w/win_h`: kích thước cửa sổ (pixel). `tex_w/tex_h`: kích thước khung BC1.
    pub fn new(
        hwnd: HWND,
        win_w: u32,
        win_h: u32,
        tex_w: u32,
        tex_h: u32,
        use_dcomp: bool,
    ) -> Result<Gfx, String> {
        unsafe {
            // 1) iGPU / GPU tiết kiệm điện nhất
            let factory1: IDXGIFactory1 = match CreateDXGIFactory1() {
                Ok(f) => f,
                Err(e) => return err("CreateDXGIFactory1", e),
            };
            let adapter: Option<IDXGIAdapter1> = factory1
                .cast::<IDXGIFactory6>()
                .ok()
                .and_then(|f6| f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER).ok());
            let mut adapter_name = String::from("mặc định");
            if let Some(a) = &adapter {
                if let Ok(d) = a.GetDesc1() {
                    let n = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                    adapter_name = String::from_utf16_lossy(&d.Description[..n]);
                }
            }

            // 2) Thiết bị D3D11
            let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            let mut fl = D3D_FEATURE_LEVEL_10_0;
            let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
            if let Err(e) = D3D11CreateDevice(
                adapter.as_deref(),
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut fl),
                Some(&mut ctx),
            ) {
                return err("D3D11CreateDevice", e);
            }
            let device = device.ok_or("D3D11CreateDevice không trả về device")?;
            let ctx = ctx.ok_or("D3D11CreateDevice không trả về context")?;

            let dxgi_dev: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
            let opts = crate::measure::options();
            if let Ok(d1) = dxgi_dev.cast::<IDXGIDevice1>() {
                let _ = d1.SetMaximumFrameLatency(opts.max_latency);
            }
            let dxgi_adapter = dxgi_dev.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
            let adapter3: Option<IDXGIAdapter3> = dxgi_adapter.cast().ok();
            let factory2: IDXGIFactory2 = dxgi_adapter.GetParent().map_err(|e| format!("IDXGIFactory2: {e}"))?;

            // 3) Swapchain FLIP_DISCARD, 2 buffer, B8G8R8A8
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: win_w,
                Height: win_h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };

            let mut dcomp: Option<DComp> = None;
            let mut swapchain: Option<IDXGISwapChain1> = None;
            let mut mode = String::new();

            if use_dcomp {
                let attempt = (|| -> Result<(IDXGISwapChain1, DComp), String> {
                    let sc = factory2
                        .CreateSwapChainForComposition(&device, &desc, None)
                        .map_err(|e| format!("CreateSwapChainForComposition: {e}"))?;
                    let dev: IDCompositionDevice =
                        DCompositionCreateDevice(&dxgi_dev).map_err(|e| format!("DCompositionCreateDevice: {e}"))?;
                    let target = dev
                        .CreateTargetForHwnd(hwnd, true)
                        .map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
                    let visual = dev.CreateVisual().map_err(|e| format!("CreateVisual: {e}"))?;
                    visual.SetContent(&sc).map_err(|e| format!("SetContent: {e}"))?;
                    target.SetRoot(&visual).map_err(|e| format!("SetRoot: {e}"))?;
                    dev.Commit().map_err(|e| format!("Commit: {e}"))?;
                    Ok((sc, DComp { device: dev, target, visual }))
                })();
                match attempt {
                    Ok((sc, d)) => {
                        swapchain = Some(sc);
                        dcomp = Some(d);
                        mode = "DirectComposition".into();
                    }
                    Err(e) => crate::util::log(&format!("DirectComposition không dùng được ({e}); chuyển sang swapchain HWND")),
                }
            }
            let swapchain = match swapchain {
                Some(s) => s,
                None => {
                    mode = "swapchain HWND".into();
                    match factory2.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None) {
                        Ok(s) => s,
                        Err(e) => return err("CreateSwapChainForHwnd", e),
                    }
                }
            };
            let _ = factory1.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);

            // 4) RTV của back buffer
            let back: ID3D11Texture2D = swapchain.GetBuffer(0).map_err(|e| format!("GetBuffer: {e}"))?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            if let Err(e) = device.CreateRenderTargetView(&back, None, Some(&mut rtv)) {
                return err("CreateRenderTargetView", e);
            }
            let rtv = rtv.ok_or("không tạo được RTV")?;

            // 5) Texture BC1 duy nhất + SRV
            let tdesc = D3D11_TEXTURE2D_DESC {
                Width: tex_w,
                Height: tex_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_BC1_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            if let Err(e) = device.CreateTexture2D(&tdesc, None, Some(&mut tex)) {
                return err("CreateTexture2D(BC1)", e);
            }
            let tex = tex.ok_or("không tạo được texture BC1")?;
            let mut srv: Option<ID3D11ShaderResourceView> = None;
            if let Err(e) = device.CreateShaderResourceView(&tex, None, Some(&mut srv)) {
                return err("CreateShaderResourceView", e);
            }
            let srv = srv.ok_or("không tạo được SRV")?;

            // 6) Sampler, shader, constant buffer
            let sdesc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                ..Default::default()
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            if let Err(e) = device.CreateSamplerState(&sdesc, Some(&mut sampler)) {
                return err("CreateSamplerState", e);
            }
            let sampler = sampler.ok_or("không tạo được sampler")?;

            let mut vs: Option<ID3D11VertexShader> = None;
            if let Err(e) = device.CreateVertexShader(VS_BYTES, None, Some(&mut vs)) {
                return err("CreateVertexShader", e);
            }
            let vs = vs.ok_or("không tạo được vertex shader")?;
            let mut ps: Option<ID3D11PixelShader> = None;
            if let Err(e) = device.CreatePixelShader(PS_BYTES, None, Some(&mut ps)) {
                return err("CreatePixelShader", e);
            }
            let ps = ps.ok_or("không tạo được pixel shader")?;

            // Chế độ "cover": giữ tỷ lệ 16:9 của video, cắt phần thừa khi màn hình khác tỷ lệ.
            let tex_aspect = tex_w as f32 / tex_h as f32;
            let win_aspect = win_w as f32 / win_h.max(1) as f32;
            let (mut sx, mut sy) = (1.0f32, 1.0f32);
            if win_aspect > tex_aspect {
                sy = tex_aspect / win_aspect;
            } else {
                sx = win_aspect / tex_aspect;
            }
            let params: [f32; 4] = [sx, sy, (1.0 - sx) * 0.5, (1.0 - sy) * 0.5];
            let bdesc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: params.as_ptr() as *const c_void,
                SysMemPitch: 0,
                SysMemSlicePitch: 0,
            };
            let mut cb: Option<ID3D11Buffer> = None;
            if let Err(e) = device.CreateBuffer(&bdesc, Some(&init), Some(&mut cb)) {
                return err("CreateBuffer", e);
            }
            let cb = cb.ok_or("không tạo được constant buffer")?;

            let row_pitch = (tex_w / 4) * 8;
            let depth_pitch = row_pitch * (tex_h / 4);

            crate::util::log(&format!(
                "GPU: {adapter_name}, feature level 0x{:X}, chế độ: {mode}, cửa sổ {win_w}x{win_h}, texture {tex_w}x{tex_h}, màn hình {} Hz, frame latency {}, Present sync {}",
                fl.0,
                crate::desktop::display_hz(),
                opts.max_latency,
                opts.sync_interval
            ));

            Ok(Gfx {
                ctx,
                swapchain,
                rtv,
                tex,
                srv,
                sampler,
                vs,
                ps,
                cb,
                _device: device,
                _dcomp: dcomp,
                viewport: D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: win_w as f32,
                    Height: win_h as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                },
                row_pitch,
                depth_pitch,
                sync_interval: opts.sync_interval,
                adapter3,
                description: mode,
            })
        }
    }

    /// Nạp dữ liệu BC1 từ vùng đệm 4 KB-aligned lên texture rồi vẽ + Present.
    pub fn upload_and_present(&self, frame: *const c_void) -> Result<FrameTiming, GfxError> {
        unsafe {
            let t0 = crate::util::qpc_now();
            self.ctx.UpdateSubresource(&self.tex, 0, None, frame, self.row_pitch, self.depth_pitch);
            self.ctx.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
            self.ctx.RSSetViewports(Some(&[self.viewport]));
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx.PSSetShaderResources(0, Some(&[Some(self.srv.clone())]));
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.ctx.Draw(3, 0);
            let t1 = crate::util::qpc_now();
            let hr = self.swapchain.Present(self.sync_interval, DXGI_PRESENT(0));
            let t2 = crate::util::qpc_now();
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                return Err(GfxError::DeviceLost);
            }
            if hr.is_err() {
                return Err(GfxError::Other(format!("Present: {hr:?}")));
            }
            Ok(FrameTiming { submit: t1 - t0, present: t2 - t1 })
        }
    }

    /// Yêu cầu driver GPU nhả staging/temp buffer khỏi RAM chia sẻ ngay.
    pub fn trim(&self) {
        use windows::Win32::Graphics::Dxgi::IDXGIDevice3;
        unsafe {
            if let Ok(d) = self._device.cast::<IDXGIDevice3>() {
                d.Trim();
            }
        }
    }

    /// Bộ nhớ đồ họa mà TIẾN TRÌNH NÀY đang dùng theo DXGI: (local, non-local) tính bằng byte.
    /// Chỉ để đối chiếu với cột "Dedicated/Shared GPU memory" của Task Manager.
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

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
        }
        // Các COM object còn lại tự Release khi hủy struct (DComp trước, rồi swapchain, device).
    }
}
