//! Bản thử bước 2c. Mọi bước đều ghi nhật ký; lỗi ở một bước không làm mất kết quả các bước trước.

use crate::util::{self, log};
use crate::{desktop, nv12};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::{Interface, IUnknown};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Số mặt trong mảng texture NV12 (prompt: bắt đầu 4 đến 5 mặt).
const SURFACES: u32 = 4;
/// COMPOSITIONOBJECT_ALL_ACCESS của dcomp.h.
const COMPOSITIONOBJECT_ALL_ACCESS: u32 = 0x0003;
/// Cờ bind/misc thử lần lượt cho texture của decode swapchain.
const VARIANTS: [(&str, u32, u32); 3] = [
    ("DECODER|SHADER_RESOURCE", D3D11_BIND_DECODER.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32, 0),
    ("DECODER", D3D11_BIND_DECODER.0 as u32, 0),
    (
        "DECODER|SHADER_RESOURCE|SHARED",
        D3D11_BIND_DECODER.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32,
        D3D11_RESOURCE_MISC_SHARED.0 as u32,
    ),
];

struct Env<'a> {
    device: &'a ID3D11Device,
    ctx: &'a ID3D11DeviceContext,
    dxgi_dev: &'a IDXGIDevice,
    media: &'a IDXGIFactoryMedia,
    hwnd: HWND,
    win_w: u32,
    win_h: u32,
}

/// Mọi thứ phải còn sống trong lúc hiển thị.
#[allow(dead_code)]
struct Active {
    name: &'static str,
    fill_path: &'static str,
    dsc: IDXGIDecodeSwapChain,
    tex: ID3D11Texture2D,
    dcomp_device: IDCompositionDevice,
    dcomp_target: IDCompositionTarget,
    dcomp_visual: IDCompositionVisual,
    dcomp_surface: IUnknown,
    handle: HANDLE,
}

impl Drop for Active {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub fn run() {
    util::init_log();
    let mut secs = 25u64;
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--seconds") {
        if let Some(n) = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) {
            secs = n.clamp(8, 300);
        }
    }
    log(&format!("=== rwp-nv12test (bước 2c) {} — chạy {secs} giây ===", env!("CARGO_PKG_VERSION")));
    match unsafe { go(secs) } {
        Ok(s) => log(&format!("KẾT QUẢ: {s}")),
        Err(e) => log(&format!("KẾT QUẢ: LỖI — {e}")),
    }
    log("kết thúc");
}

unsafe fn go(secs: u64) -> Result<String, String> {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    log(&format!("Memory (Private WS) lúc bắt đầu: {:.1} MB", util::private_ws_mb()));

    // 1) Cửa sổ nền, gắn vào desktop đúng như player.
    desktop::register_class();
    let rect = desktop::primary_rect();
    let (win_w, win_h) = ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32);
    let hwnd = desktop::create_window(win_w as i32, win_h as i32)?;
    let target = desktop::find_target()?;
    desktop::attach(hwnd, &target, rect)?;
    log(&format!("Cửa sổ {win_w}x{win_h} đã gắn vào desktop, kiểu {:?}", target.layout));

    // 2) Device D3D11 có hỗ trợ video, cùng adapter tiết kiệm điện như player.
    let factory1: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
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
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut ctx: Option<ID3D11DeviceContext> = None;
    let mut fl = D3D_FEATURE_LEVEL_11_0;
    let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
    D3D11CreateDevice(
        adapter.as_deref(),
        driver,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        Some(&mut fl),
        Some(&mut ctx),
    )
    .map_err(|e| format!("D3D11CreateDevice (có VIDEO_SUPPORT): {e}"))?;
    let device = device.ok_or("D3D11CreateDevice không trả về device")?;
    let ctx = ctx.ok_or("D3D11CreateDevice không trả về context")?;
    log(&format!("GPU: {adapter_name}, feature level 0x{:X}", fl.0));
    log(&format!("Memory sau khi tạo device video: {:.1} MB", util::private_ws_mb()));

    log_decoder_caps(&device);

    let dxgi_dev: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
    let dxgi_adapter = dxgi_dev.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
    let factory2: IDXGIFactory2 = dxgi_adapter.GetParent().map_err(|e| format!("IDXGIFactory2: {e}"))?;
    let media: IDXGIFactoryMedia = factory2
        .cast()
        .map_err(|e| format!("IDXGIFactoryMedia (không có decode swapchain trên hệ thống này): {e}"))?;

    // 3) Thử lần lượt các biến thể cờ cho texture NV12 + decode swapchain.
    let env = Env { device: &device, ctx: &ctx, dxgi_dev: &dxgi_dev, media: &media, hwnd, win_w, win_h };
    let mut active: Option<Active> = None;
    let mut failures: Vec<String> = Vec::new();
    for (name, bind, misc) in VARIANTS {
        match try_variant(&env, name, bind, misc) {
            Ok(a) => {
                log(&format!("[OK] decode swapchain tạo được với cờ texture {name} (tô màu bằng: {})", a.fill_path));
                active = Some(a);
                break;
            }
            Err(e) => {
                log(&format!("[LỖI] cờ texture {name}: {e}"));
                failures.push(format!("{name}: {e}"));
            }
        }
    }
    let Some(active) = active else {
        return Err(format!(
            "không biến thể nào tạo được decode swapchain gắn vào DirectComposition ({})",
            failures.join(" | ")
        ));
    };
    log(&format!("Memory sau khi có decode swapchain: {:.1} MB", util::private_ws_mb()));
    let _ = ShowWindow(hwnd, SW_SHOWNA);
    log("Đã hiện cửa sổ. Bạn nhìn desktop: phải thấy 8 vạch màu NẰM SAU icon, dải xám chuyển dần ở trên cùng, màu vạch đổi mỗi giây, và KHÔNG có vạch đỏ ở mép dưới.");

    // 4) Vòng hiển thị: mỗi giây đổi giữa mặt 0 và mặt 1.
    let start = Instant::now();
    let total = Duration::from_secs(secs);
    let mut next_flip = start + Duration::from_secs(1);
    let (mut idx, mut presents, mut present_errors) = (0u32, 1u32, 0u32);
    let (mut trimmed, mut read_after_trim) = (false, false);
    let mut msg = MSG::default();
    while start.elapsed() < total {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let now = Instant::now();
        if now >= next_flip {
            idx ^= 1;
            let hr = active.dsc.PresentBuffer(idx, 1, DXGI_PRESENT(0));
            if hr.is_err() {
                present_errors += 1;
                if present_errors <= 5 {
                    log(&format!("PresentBuffer({idx}) lỗi: {hr:?}"));
                }
            } else {
                presents += 1;
            }
            next_flip += Duration::from_secs(1);
        }
        let t = start.elapsed();
        if !trimmed && t >= Duration::from_secs(5) {
            util::trim();
            trimmed = true;
            log("Đã thu nhỏ Working Set (EmptyWorkingSet) như player");
        }
        if trimmed && !read_after_trim && t >= Duration::from_secs(8) {
            log(&format!("Memory sau trim 3 giây: {:.1} MB (player BC1 bạn đo được khoảng 7 MB)", util::private_ws_mb()));
            read_after_trim = true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let end_mb = util::private_ws_mb();
    log(&format!("Memory lúc kết thúc: {end_mb:.1} MB"));
    let layout = target.layout;
    let name = active.name;
    drop(active);
    let _ = ShowWindow(hwnd, SW_HIDE);
    Ok(format!(
        "decode swapchain chạy (cờ texture {name}), PresentBuffer thành công {presents} lần, lỗi {present_errors} lần, kiểu desktop {layout:?}. Việc nhìn thấy hình sau icon do bạn xác nhận bằng mắt."
    ))
}

/// Ghi vào nhật ký: GPU có giải mã được H.264 không, và các cấu hình decoder driver báo.
unsafe fn log_decoder_caps(device: &ID3D11Device) {
    let vd: ID3D11VideoDevice = match device.cast() {
        Ok(v) => v,
        Err(e) => {
            log(&format!("Decoder: không lấy được ID3D11VideoDevice: {e}"));
            return;
        }
    };
    let n = vd.GetVideoDecoderProfileCount();
    let mut found = false;
    for i in 0..n {
        if let Ok(g) = vd.GetVideoDecoderProfile(i) {
            if g == D3D11_DECODER_PROFILE_H264_VLD_NOFGT {
                found = true;
            }
        }
    }
    log(&format!("Decoder: driver báo {n} profile, H264_VLD_NOFGT: {}", if found { "CÓ" } else { "KHÔNG" }));
    if !found {
        return;
    }
    match vd.CheckVideoDecoderFormat(&D3D11_DECODER_PROFILE_H264_VLD_NOFGT, DXGI_FORMAT_NV12) {
        Ok(b) => log(&format!("Decoder: đầu ra NV12 cho H264_VLD_NOFGT: {}", if b.as_bool() { "CÓ" } else { "KHÔNG" })),
        Err(e) => log(&format!("Decoder: CheckVideoDecoderFormat lỗi: {e}")),
    }
    let desc = D3D11_VIDEO_DECODER_DESC {
        Guid: D3D11_DECODER_PROFILE_H264_VLD_NOFGT,
        SampleWidth: nv12::CODED_W as u32,
        SampleHeight: nv12::CODED_H as u32,
        OutputFormat: DXGI_FORMAT_NV12,
    };
    let count = match vd.GetVideoDecoderConfigCount(&desc) {
        Ok(c) => c,
        Err(e) => {
            log(&format!("Decoder: GetVideoDecoderConfigCount(1920x1088) lỗi: {e}"));
            return;
        }
    };
    log(&format!("Decoder: {count} cấu hình cho 1920x1088 NV12"));
    for i in 0..count {
        let mut cfg: D3D11_VIDEO_DECODER_CONFIG = std::mem::zeroed();
        match vd.GetVideoDecoderConfig(&desc, i, &mut cfg) {
            Ok(()) => log(&format!(
                "Decoder: cấu hình {i}: ConfigBitstreamRaw={} MBcontrolRasterOrder={} ResidDiffHost={} MinRenderTargetBuffCount={}",
                cfg.ConfigBitstreamRaw, cfg.ConfigMBcontrolRasterOrder, cfg.ConfigResidDiffHost, cfg.ConfigMinRenderTargetBuffCount
            )),
            Err(e) => log(&format!("Decoder: GetVideoDecoderConfig({i}) lỗi: {e}")),
        }
    }
}

unsafe fn try_variant(env: &Env, name: &'static str, bind: u32, misc: u32) -> Result<Active, String> {
    // Mảng texture NV12 1920x1088 như bộ giải mã thật sẽ dùng.
    let desc = D3D11_TEXTURE2D_DESC {
        Width: nv12::CODED_W as u32,
        Height: nv12::CODED_H as u32,
        MipLevels: 1,
        ArraySize: SURFACES,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: misc,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    env.device
        .CreateTexture2D(&desc, None, Some(&mut tex))
        .map_err(|e| format!("CreateTexture2D(NV12 x{SURFACES}): {e}"))?;
    let tex = tex.ok_or("CreateTexture2D không trả về texture")?;

    let fill_path = fill_surfaces(env, &tex)?;

    // Decode swapchain gắn vào một surface handle của DirectComposition.
    let handle = DCompositionCreateSurfaceHandle(COMPOSITIONOBJECT_ALL_ACCESS, None)
        .map_err(|e| format!("DCompositionCreateSurfaceHandle: {e}"))?;
    let built = build_swapchain(env, &tex, handle);
    match built {
        Ok((dsc, dev, target, visual, surface)) => Ok(Active {
            name,
            fill_path,
            dsc,
            tex,
            dcomp_device: dev,
            dcomp_target: target,
            dcomp_visual: visual,
            dcomp_surface: surface,
            handle,
        }),
        Err(e) => {
            let _ = CloseHandle(handle);
            Err(e)
        }
    }
}

type Built = (IDXGIDecodeSwapChain, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual, IUnknown);

unsafe fn build_swapchain(env: &Env, tex: &ID3D11Texture2D, handle: HANDLE) -> Result<Built, String> {
    let res: IDXGIResource = tex.cast().map_err(|e| format!("IDXGIResource: {e}"))?;
    let sc_desc = DXGI_DECODE_SWAP_CHAIN_DESC { Flags: 0 };
    let dsc = env
        .media
        .CreateDecodeSwapChainForCompositionSurfaceHandle(env.device, Some(handle), &sc_desc, &res, None::<&IDXGIOutput>)
        .map_err(|e| format!("CreateDecodeSwapChainForCompositionSurfaceHandle: {e}"))?;

    // Cắt kiểu "cover" bằng hình chữ nhật nguồn; đích phủ kín cửa sổ.
    let (l, t, r, b) = nv12::cover_source_rect(nv12::VIEW_W as u32, nv12::VIEW_H as u32, env.win_w, env.win_h);
    let src = RECT { left: l, top: t, right: r, bottom: b };
    let dst = RECT { left: 0, top: 0, right: env.win_w as i32, bottom: env.win_h as i32 };
    dsc.SetSourceRect(&src).map_err(|e| format!("SetSourceRect: {e}"))?;
    dsc.SetTargetRect(&dst).map_err(|e| format!("SetTargetRect: {e}"))?;
    dsc.SetDestSize(env.win_w, env.win_h).map_err(|e| format!("SetDestSize: {e}"))?;
    // BT.709, dải giới hạn (không đặt cờ NOMINAL_RANGE = dải 16..235).
    dsc.SetColorSpace(DXGI_MULTIPLANE_OVERLAY_YCbCr_FLAG_BT709)
        .map_err(|e| format!("SetColorSpace: {e}"))?;
    log(&format!("Source rect ({l},{t})-({r},{b}) -> đích {}x{}", env.win_w, env.win_h));

    let dev: IDCompositionDevice =
        DCompositionCreateDevice(env.dxgi_dev).map_err(|e| format!("DCompositionCreateDevice: {e}"))?;
    let target = dev.CreateTargetForHwnd(env.hwnd, true).map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
    let visual = dev.CreateVisual().map_err(|e| format!("CreateVisual: {e}"))?;
    let surface = dev.CreateSurfaceFromHandle(handle).map_err(|e| format!("CreateSurfaceFromHandle: {e}"))?;
    visual.SetContent(&surface).map_err(|e| format!("SetContent: {e}"))?;
    target.SetRoot(&visual).map_err(|e| format!("SetRoot: {e}"))?;
    dev.Commit().map_err(|e| format!("Commit: {e}"))?;

    let hr = dsc.PresentBuffer(0, 1, DXGI_PRESENT(0));
    if hr.is_err() {
        return Err(format!("PresentBuffer(0) đầu tiên: {hr:?}"));
    }
    Ok((dsc, dev, target, visual, surface))
}

/// Tô mặt 0 (biến thể 0) và mặt 1 (biến thể 1). Cách 1: texture STAGING + Map + copy.
/// Cách 2 (nếu cách 1 lỗi): UpdateSubresource từ bộ nhớ thường.
unsafe fn fill_surfaces(env: &Env, tex: &ID3D11Texture2D) -> Result<&'static str, String> {
    match fill_via_staging(env, tex) {
        Ok(()) => Ok("staging + CopySubresourceRegion"),
        Err(e1) => {
            log(&format!("Tô màu bằng staging không được ({e1}); thử UpdateSubresource"));
            let mut buf = vec![0u8; nv12::CODED_W * nv12::CODED_H * 3 / 2];
            for (slice, variant) in [(0u32, 0usize), (1, 1)] {
                let (y, uv) = buf.split_at_mut(nv12::CODED_W * nv12::CODED_H);
                nv12::fill(y, nv12::CODED_W, uv, nv12::CODED_W, variant)?;
                env.ctx.UpdateSubresource(tex, slice, None, buf.as_ptr() as *const c_void, nv12::CODED_W as u32, 0);
            }
            env.ctx.Flush();
            Ok("UpdateSubresource")
        }
    }
}

unsafe fn fill_via_staging(env: &Env, tex: &ID3D11Texture2D) -> Result<(), String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: nv12::CODED_W as u32,
        Height: nv12::CODED_H as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    env.device
        .CreateTexture2D(&desc, None, Some(&mut staging))
        .map_err(|e| format!("tạo staging NV12: {e}"))?;
    let staging = staging.ok_or("không tạo được staging NV12")?;

    for (slice, variant) in [(0u32, 0usize), (1, 1)] {
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        env.ctx
            .Map(&staging, 0, D3D11_MAP_WRITE, 0, Some(&mut m))
            .map_err(|e| format!("Map staging NV12: {e}"))?;
        let pitch = m.RowPitch as usize;
        let base = m.pData as *mut u8;
        let result = if base.is_null() || pitch < nv12::CODED_W {
            Err(format!("Map trả về dữ liệu không dùng được (pitch {pitch})"))
        } else {
            // Mặt Y: pitch x 1088 byte; mặt UV nằm ngay sau, pitch x 544 byte.
            let y = std::slice::from_raw_parts_mut(base, pitch * nv12::CODED_H);
            let uv = std::slice::from_raw_parts_mut(base.add(pitch * nv12::CODED_H), pitch * nv12::CODED_H / 2);
            nv12::fill(y, pitch, uv, pitch, variant)
        };
        env.ctx.Unmap(&staging, 0);
        result?;
        env.ctx.CopySubresourceRegion(tex, slice, 0, 0, 0, &staging, 0, None);
    }
    env.ctx.Flush();
    Ok(())
}
