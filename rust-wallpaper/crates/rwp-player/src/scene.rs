//! Bộ vẽ `.rwps` v3 (tương thích ngược v1 & v2) siêu nhẹ bằng D3D11 + DirectComposition + DXBC.
//!
//! * v1/v2: scene 2D/parallax/particle (BC1/BC3 tight alpha-bbox crop + dedup + GPU emitters).
//! * v3   : scene 3D phối cảnh native (Perspective Camera + Depth Buffer + Mesh nén 24 B/vertex
//!          + ánh sáng mặt trời/bóng vành đai + quay/orbit trên GPU, 0 JS runtime, 0 d3dcompiler).
//! * Không giữ bất kỳ bản sao mesh/texture nào trên RAM CPU sau khi upload `IMMUTABLE` lên VRAM.

use crate::gfx::GfxError;
use rwp_common::rwps::{
    self, EmitterDesc, LayerDesc, Node3DDesc, RwpsHeader, BLEND_ADDITIVE, BLEND_ALPHA,
    BLEND_MULTIPLY, BLEND_OPAQUE, DXGI_BC1_UNORM, EMITTER_CURSOR_TRAIL, EMITTER_VORTEX_ARC,
    LAYER_FLAG_HOVER_SCALE, MESH_FLAG_U32_INDEX, NODE3D_FLAG_DOUBLE_SIDED,
    NODE3D_FLAG_NO_DEPTH_WRITE, NODE3D_FLAG_SKYBOX, NODE3D_FLAG_UNLIT, SCENE_FLAG_LEAVES, SCENE_FLAG_RAIN,
    SCENE_FLAG_SHOOTING_STARS, SCENE_FLAG_SNOW, SCENE_FLAG_TRAIL, VERSION_RWPS_3D, VERTEX3D_SIZE,
};
use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom};
use std::mem::size_of;
use std::path::Path;
use windows::core::{s, Interface};
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA,
    D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO,
    D3D11_BUFFER_DESC, D3D11_CLEAR_DEPTH, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_LESS_EQUAL,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CULL_BACK, D3D11_CULL_NONE, D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ALL,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R16G16B16A16_SNORM, DXGI_FORMAT_R16G16_FLOAT,
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32_UINT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

static LAYER_VS: &[u8] = include_bytes!("../shaders/precompiled/scene_layer_vs.cso");
static LAYER_PS: &[u8] = include_bytes!("../shaders/precompiled/scene_layer_ps.cso");
static FX_VS: &[u8] = include_bytes!("../shaders/precompiled/scene_fx_vs.cso");
static FX_PS: &[u8] = include_bytes!("../shaders/precompiled/scene_fx_ps.cso");
static EMIT_VS: &[u8] = include_bytes!("../shaders/precompiled/scene_emit_vs.cso");
static EMIT_PS: &[u8] = include_bytes!("../shaders/precompiled/scene_emit_ps.cso");
static S3D_VS: &[u8] = include_bytes!("../shaders/precompiled/scene3d_vs.cso");
static S3D_PS: &[u8] = include_bytes!("../shaders/precompiled/scene3d_ps.cso");

#[repr(C)]
#[derive(Clone, Copy)]
struct LayerCB {
    canvas: [f32; 2],
    mouse: [f32; 2],
    quad_center: [f32; 2],
    quad_size: [f32; 2],
    parallax: [f32; 2],
    time: f32,
    alpha: f32,
    wave_amp: f32,
    shake_amp: f32,
    hover: f32,
    seed: f32,
    rot_z: f32,
    tint_r: f32,
    tint_g: f32,
    tint_b: f32,
    flags: u32,
    _cb_pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FxCB {
    res: [f32; 2],
    mouse: [f32; 2],
    time: f32,
    snow: f32,
    leaves: f32,
    trail_on: f32,
    rain: f32,
    stars: f32,
    pad1: f32,
    pad2: f32,
    trail: [[f32; 4]; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EmitterCB {
    canvas: [f32; 2],
    mouse: [f32; 2],
    time: f32,
    kind: f32,
    seed: f32,
    parallax: f32,
    origin: [f32; 2],
    spread: [f32; 2],
    radius: [f32; 2],
    vel: [f32; 2],
    speed: f32,
    size_min: f32,
    size_max: f32,
    arc_len: f32,
    lifetime: f32,
    alpha: f32,
    par_amt: f32,
    par_inf: f32,
    color0: [f32; 3],
    pad0: f32,
    color1: [f32; 3],
    pad1: f32,
    trail: [[f32; 4]; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Scene3DCB {
    world: [[f32; 4]; 4],
    view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 3],
    time: f32,
    sun_dir: [f32; 3],
    sun_intensity: f32,
    sun_color: [f32; 3],
    shadow_radius: f32,
    ambient: [f32; 3],
    emissive: f32,
    tint: [f32; 3],
    alpha: f32,
    roughness: f32,
    metallic: f32,
    flags: f32,
    has_tex: f32,
    shadow_center: [f32; 3],
    shadow_pad: f32,
}

struct GpuMesh {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    idx_count: u32,
    idx_fmt: DXGI_FORMAT,
}

struct Scene3DState {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    sampler_wrap: ID3D11SamplerState,
    ds_on: ID3D11DepthStencilState,
    ds_read_only: ID3D11DepthStencilState,
    rast_back: ID3D11RasterizerState,
    rast_none: ID3D11RasterizerState,
    dsvs: Vec<ID3D11DepthStencilView>,
    meshes: Vec<GpuMesh>,
    nodes: Vec<Node3DDesc>,
    orbit_indices: Vec<usize>,
    orbit_pos: Vec<[f32; 3]>,
    orbit_vel: Vec<[f32; 3]>,
    orbit_center: [f32; 3],
    has_skybox: bool,
    last_orbit_t: f32,
}

struct OutputTarget {
    hwnd: HWND,
    swapchain: IDXGISwapChain1,
    rtv: ID3D11RenderTargetView,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    width: u32,
    height: u32,
}

pub struct SceneGfx {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dcomp: IDCompositionDevice,
    layer_vs: ID3D11VertexShader,
    layer_ps: ID3D11PixelShader,
    fx_vs: ID3D11VertexShader,
    fx_ps: ID3D11PixelShader,
    emit_vs: ID3D11VertexShader,
    emit_ps: ID3D11PixelShader,
    alpha_blend: ID3D11BlendState,
    add_blend: ID3D11BlendState,
    mul_blend: ID3D11BlendState,
    sampler: ID3D11SamplerState,
    layer_cb: ID3D11Buffer,
    fx_cb: ID3D11Buffer,
    emit_cb: ID3D11Buffer,
    textures: Vec<ID3D11ShaderResourceView>,
    layers: Vec<LayerDesc>,
    layer_hover: Vec<f32>,
    emitters: Vec<EmitterDesc>,
    emitter_meta: Vec<(u32, u32)>, // (tex_index or u32::MAX, blend_mode)
    scene3d: Option<Scene3DState>,
    skyvm: Option<rwp_common::skyvm::SkyVmRuntime>,
    layer_to_node: Vec<u32>,
    outputs: Vec<OutputTarget>,
    pub header: RwpsHeader,
    pub description: String,
    smooth_mouse: [f32; 2],
    trail_pts: [[f32; 2]; 32],
    trail_inited: bool,
    has_trail_emitter: bool,
    start_qpc: i64,
    last_qpc: i64,
    qpc_freq: i64,
}

// ---------- Stack-only 3D matrix math (0 heap allocations) ----------

#[inline]
fn v3_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn v3_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn v3_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn v3_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
#[inline]
fn v3_norm(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l < 1e-6 { [0.0, 0.0, 1.0] } else { [a[0] / l, a[1] / l, a[2] / l] }
}

/// Nhân ma trận row-vector: `v' = v * (a * b)` khớp `row_major float4x4` HLSL.
fn m4_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut o = [[0.0f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            o[r][c] = a[r][0] * b[0][c]
                + a[r][1] * b[1][c]
                + a[r][2] * b[2][c]
                + a[r][3] * b[3][c];
        }
    }
    o
}

fn m4_scale(s: [f32; 3]) -> [[f32; 4]; 4] {
    [
        [s[0], 0.0, 0.0, 0.0],
        [0.0, s[1], 0.0, 0.0],
        [0.0, 0.0, s[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn m4_trans(t: [f32; 3]) -> [[f32; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// Euler XYZ (row-vector convention: Rx * Ry * Rz).
fn m4_euler(e: [f32; 3]) -> [[f32; 4]; 4] {
    let (sx, cx) = e[0].sin_cos();
    let (sy, cy) = e[1].sin_cos();
    let (sz, cz) = e[2].sin_cos();
    let rx = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, cx, sx, 0.0],
        [0.0, -sx, cx, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let ry = [
        [cy, 0.0, -sy, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sy, 0.0, cy, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let rz = [
        [cz, sz, 0.0, 0.0],
        [-sz, cz, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    m4_mul(m4_mul(rx, ry), rz)
}

fn m4_look_at_rh(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [[f32; 4]; 4] {
    let z = v3_norm(v3_sub(eye, target)); // forward away from target
    let x = v3_norm(v3_cross(up, z));
    let y = v3_cross(z, x);
    [
        [x[0], y[0], z[0], 0.0],
        [x[1], y[1], z[1], 0.0],
        [x[2], y[2], z[2], 0.0],
        [-v3_dot(x, eye), -v3_dot(y, eye), -v3_dot(z, eye), 1.0],
    ]
}

fn m4_perspective_rh(fov_rad: f32, aspect: f32, zn: f32, zf: f32) -> [[f32; 4]; 4] {
    // Chuẩn D3D11 / Wallpaper Engine: `general.fov` là FOV DỌC (vertical FOV).
    let f = 1.0 / (fov_rad * 0.5).tan().max(1e-4);
    let q = zf / (zn - zf);
    [
        [f / aspect.max(0.1), 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, q, -1.0],
        [0.0, 0.0, q * zn, 0.0],
    ]
}

fn rotate_vec_by_axis(v: [f32; 3], axis: [f32; 3], ang: f32) -> [f32; 3] {
    let (s, c) = ang.sin_cos();
    let k = v3_norm(axis);
    let kxv = v3_cross(k, v);
    let kdv = v3_dot(k, v);
    [
        v[0] * c + kxv[0] * s + k[0] * kdv * (1.0 - c),
        v[1] * c + kxv[1] * s + k[1] * kdv * (1.0 - c),
        v[2] * c + kxv[2] * s + k[2] * kdv * (1.0 - c),
    ]
}

impl SceneGfx {
    pub fn new(path: &Path, targets: &[(HWND, u32, u32)]) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("Không có màn hình đích".into());
        }
        let parsed = rwps::read_scene(path)?;
        let mut file = parsed.file;
        let header = parsed.header;
        let tex_descs = parsed.textures;
        let layers = parsed.layers;
        let emitters = parsed.emitters;
        let mesh_descs = parsed.meshes;
        let nodes3d = parsed.nodes3d;
        let has_trail_emitter = emitters.iter().any(|e| e.kind == EMITTER_CURSOR_TRAIL)
            || (header.scene_flags & SCENE_FLAG_TRAIL) != 0;

        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
            let device = device.unwrap();
            let ctx = ctx.unwrap();

            let dxgi_dev: IDXGIDevice = device.cast().map_err(|e| e.to_string())?;
            let adapter = dxgi_dev.GetAdapter().map_err(|e| e.to_string())?;
            let factory: IDXGIFactory2 = adapter.GetParent().map_err(|e| e.to_string())?;
            let dcomp: IDCompositionDevice =
                DCompositionCreateDevice(&dxgi_dev).map_err(|e| format!("DCompositionCreateDevice: {e}"))?;

            let mut outputs = Vec::with_capacity(targets.len());
            for &(hwnd, w, h) in targets {
                let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: w.max(1),
                    Height: h.max(1),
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
                    .CreateSwapChainForComposition(&device, &sc_desc, None)
                    .map_err(|e| format!("CreateSwapChainForComposition: {e}"))?;
                let target = dcomp
                    .CreateTargetForHwnd(hwnd, false)
                    .map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
                let visual = dcomp.CreateVisual().map_err(|e| e.to_string())?;
                visual.SetContent(&sc).map_err(|e| e.to_string())?;
                target.SetRoot(&visual).map_err(|e| e.to_string())?;
                let back: ID3D11Texture2D = sc.GetBuffer(0).map_err(|e| e.to_string())?;
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                device
                    .CreateRenderTargetView(&back, None, Some(&mut rtv))
                    .map_err(|e| e.to_string())?;
                outputs.push(OutputTarget {
                    hwnd,
                    swapchain: sc,
                    rtv: rtv.unwrap(),
                    _target: target,
                    _visual: visual,
                    width: w.max(1),
                    height: h.max(1),
                });
            }
            dcomp.Commit().map_err(|e| e.to_string())?;
            drop(factory);
            drop(adapter);
            drop(dxgi_dev);

            let mut layer_vs: Option<ID3D11VertexShader> = None;
            device.CreateVertexShader(LAYER_VS, None, Some(&mut layer_vs)).map_err(|e| e.to_string())?;
            let mut layer_ps: Option<ID3D11PixelShader> = None;
            device.CreatePixelShader(LAYER_PS, None, Some(&mut layer_ps)).map_err(|e| e.to_string())?;
            let mut fx_vs: Option<ID3D11VertexShader> = None;
            device.CreateVertexShader(FX_VS, None, Some(&mut fx_vs)).map_err(|e| e.to_string())?;
            let mut fx_ps: Option<ID3D11PixelShader> = None;
            device.CreatePixelShader(FX_PS, None, Some(&mut fx_ps)).map_err(|e| e.to_string())?;
            let mut emit_vs: Option<ID3D11VertexShader> = None;
            device.CreateVertexShader(EMIT_VS, None, Some(&mut emit_vs)).map_err(|e| e.to_string())?;
            let mut emit_ps: Option<ID3D11PixelShader> = None;
            device.CreatePixelShader(EMIT_PS, None, Some(&mut emit_ps)).map_err(|e| e.to_string())?;

            let make_blend = |src: _, dst: _| -> Result<ID3D11BlendState, String> {
                let mut rt = D3D11_RENDER_TARGET_BLEND_DESC::default();
                rt.BlendEnable = true.into();
                rt.SrcBlend = src;
                rt.DestBlend = dst;
                rt.BlendOp = D3D11_BLEND_OP_ADD;
                rt.SrcBlendAlpha = D3D11_BLEND_ONE;
                rt.DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
                rt.BlendOpAlpha = D3D11_BLEND_OP_ADD;
                rt.RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
                let mut bd = D3D11_BLEND_DESC::default();
                bd.RenderTarget[0] = rt;
                let mut bs: Option<ID3D11BlendState> = None;
                device.CreateBlendState(&bd, Some(&mut bs)).map_err(|e| e.to_string())?;
                Ok(bs.unwrap())
            };
            let alpha_blend = make_blend(D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA)?;
            let add_blend = make_blend(D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ONE)?;
            let mul_blend = make_blend(D3D11_BLEND_DEST_COLOR, D3D11_BLEND_ZERO)?;

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            device.CreateSamplerState(&samp_desc, Some(&mut sampler)).map_err(|e| e.to_string())?;

            let make_cb = |bytes: usize| -> Result<ID3D11Buffer, String> {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: ((bytes + 15) & !15) as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    MiscFlags: 0,
                    StructureByteStride: 0,
                };
                let mut b: Option<ID3D11Buffer> = None;
                device.CreateBuffer(&desc, None, Some(&mut b)).map_err(|e| e.to_string())?;
                Ok(b.unwrap())
            };
            let layer_cb = make_cb(size_of::<LayerCB>())?;
            let fx_cb = make_cb(size_of::<FxCB>())?;
            let emit_cb = make_cb(size_of::<EmitterCB>())?;

            // Upload mọi texture BC1/BC3 qua DUY NHẤT 1 scratch buffer rồi giải phóng ngay!
            let mut scratch: Vec<u8> = Vec::new();
            let mut textures = Vec::with_capacity(tex_descs.len());
            let mut total_tex_bytes = 0u64;
            for td in tex_descs {
                scratch.resize(td.size_bytes as usize, 0);
                file.seek(SeekFrom::Start(td.offset_bytes)).map_err(|e| e.to_string())?;
                file.read_exact(&mut scratch).map_err(|e| e.to_string())?;
                total_tex_bytes += td.size_bytes as u64;

                let bpb = if td.dxgi_format == DXGI_BC1_UNORM { 8u32 } else { 16u32 };
                let pitch = (td.tex_w / 4) * bpb;
                let tdesc = D3D11_TEXTURE2D_DESC {
                    Width: td.tex_w,
                    Height: td.tex_h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT(td.dxgi_format as i32),
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let init = D3D11_SUBRESOURCE_DATA {
                    pSysMem: scratch.as_ptr() as *const c_void,
                    SysMemPitch: pitch,
                    SysMemSlicePitch: 0,
                };
                let mut tex: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&tdesc, Some(&init), Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D: {e}"))?;
                let tex = tex.unwrap();
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                device
                    .CreateShaderResourceView(&tex, None, Some(&mut srv))
                    .map_err(|e| e.to_string())?;
                textures.push(srv.unwrap());
            }

            // Upload mesh 3D (chỉ khi version == 3) thẳng lên VRAM IMMUTABLE qua cùng scratch buffer!
            let mut total_mesh_bytes = 0u64;
            let scene3d = if header.version == VERSION_RWPS_3D {
                let mut vs: Option<ID3D11VertexShader> = None;
                device.CreateVertexShader(S3D_VS, None, Some(&mut vs)).map_err(|e| e.to_string())?;
                let mut ps: Option<ID3D11PixelShader> = None;
                device.CreatePixelShader(S3D_PS, None, Some(&mut ps)).map_err(|e| e.to_string())?;

                let elems = [
                    D3D11_INPUT_ELEMENT_DESC {
                        SemanticName: s!("POSITION"),
                        SemanticIndex: 0,
                        Format: DXGI_FORMAT_R32G32B32_FLOAT,
                        InputSlot: 0,
                        AlignedByteOffset: 0,
                        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                        InstanceDataStepRate: 0,
                    },
                    D3D11_INPUT_ELEMENT_DESC {
                        SemanticName: s!("NORMAL"),
                        SemanticIndex: 0,
                        Format: DXGI_FORMAT_R16G16B16A16_SNORM,
                        InputSlot: 0,
                        AlignedByteOffset: 12,
                        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                        InstanceDataStepRate: 0,
                    },
                    D3D11_INPUT_ELEMENT_DESC {
                        SemanticName: s!("TEXCOORD"),
                        SemanticIndex: 0,
                        Format: DXGI_FORMAT_R16G16_FLOAT,
                        InputSlot: 0,
                        AlignedByteOffset: 20,
                        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                        InstanceDataStepRate: 0,
                    },
                ];
                let mut layout: Option<ID3D11InputLayout> = None;
                device
                    .CreateInputLayout(&elems, S3D_VS, Some(&mut layout))
                    .map_err(|e| format!("CreateInputLayout: {e}"))?;

                let cb = make_cb(size_of::<Scene3DCB>())?;

                let ws_desc = D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                    AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
                    AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
                    MipLODBias: 0.0,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    BorderColor: [0.0; 4],
                    MinLOD: 0.0,
                    MaxLOD: f32::MAX,
                };
                let mut sampler_wrap: Option<ID3D11SamplerState> = None;
                device.CreateSamplerState(&ws_desc, Some(&mut sampler_wrap)).map_err(|e| e.to_string())?;

                let make_ds = |write: bool| -> Result<ID3D11DepthStencilState, String> {
                    let mut dd = D3D11_DEPTH_STENCIL_DESC::default();
                    dd.DepthEnable = true.into();
                    dd.DepthWriteMask = if write { D3D11_DEPTH_WRITE_MASK_ALL } else { D3D11_DEPTH_WRITE_MASK_ZERO };
                    dd.DepthFunc = D3D11_COMPARISON_LESS_EQUAL;
                    let mut st: Option<ID3D11DepthStencilState> = None;
                    device.CreateDepthStencilState(&dd, Some(&mut st)).map_err(|e| e.to_string())?;
                    Ok(st.unwrap())
                };
                let ds_on = make_ds(true)?;
                let ds_read_only = make_ds(false)?;

                let make_rast = |cull| -> Result<ID3D11RasterizerState, String> {
                    let rd = D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: cull,
                        FrontCounterClockwise: true.into(), // WE MDLV0023 dùng CCW
                        DepthClipEnable: true.into(),
                        ..Default::default()
                    };
                    let mut rs: Option<ID3D11RasterizerState> = None;
                    device.CreateRasterizerState(&rd, Some(&mut rs)).map_err(|e| e.to_string())?;
                    Ok(rs.unwrap())
                };
                let rast_back = make_rast(D3D11_CULL_BACK)?;
                let rast_none = make_rast(D3D11_CULL_NONE)?;

                let mut dsvs = Vec::with_capacity(outputs.len());
                for out in &outputs {
                    let ddesc = D3D11_TEXTURE2D_DESC {
                        Width: out.width,
                        Height: out.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    };
                    let mut dt: Option<ID3D11Texture2D> = None;
                    device.CreateTexture2D(&ddesc, None, Some(&mut dt)).map_err(|e| e.to_string())?;
                    let dt = dt.unwrap();
                    let mut dsv: Option<ID3D11DepthStencilView> = None;
                    device.CreateDepthStencilView(&dt, None, Some(&mut dsv)).map_err(|e| e.to_string())?;
                    dsvs.push(dsv.unwrap());
                }

                let mut meshes = Vec::with_capacity(mesh_descs.len());
                for md in mesh_descs {
                    let v_bytes = (md.vtx_count as usize) * VERTEX3D_SIZE;
                    scratch.resize(v_bytes, 0);
                    file.seek(SeekFrom::Start(md.vtx_off)).map_err(|e| e.to_string())?;
                    file.read_exact(&mut scratch).map_err(|e| e.to_string())?;
                    let vdesc = D3D11_BUFFER_DESC {
                        ByteWidth: v_bytes as u32,
                        Usage: D3D11_USAGE_IMMUTABLE,
                        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                        StructureByteStride: 0,
                    };
                    let vinit = D3D11_SUBRESOURCE_DATA {
                        pSysMem: scratch.as_ptr() as *const c_void,
                        SysMemPitch: 0,
                        SysMemSlicePitch: 0,
                    };
                    let mut vb: Option<ID3D11Buffer> = None;
                    device.CreateBuffer(&vdesc, Some(&vinit), Some(&mut vb)).map_err(|e| format!("CreateVB: {e}"))?;

                    let is_u32 = (md.flags & MESH_FLAG_U32_INDEX) != 0;
                    let i_bytes = (md.idx_count as usize) * if is_u32 { 4 } else { 2 };
                    scratch.resize(i_bytes, 0);
                    file.seek(SeekFrom::Start(md.idx_off)).map_err(|e| e.to_string())?;
                    file.read_exact(&mut scratch).map_err(|e| e.to_string())?;
                    let idesc = D3D11_BUFFER_DESC {
                        ByteWidth: i_bytes as u32,
                        Usage: D3D11_USAGE_IMMUTABLE,
                        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                        StructureByteStride: 0,
                    };
                    let iinit = D3D11_SUBRESOURCE_DATA {
                        pSysMem: scratch.as_ptr() as *const c_void,
                        SysMemPitch: 0,
                        SysMemSlicePitch: 0,
                    };
                    let mut ib: Option<ID3D11Buffer> = None;
                    device.CreateBuffer(&idesc, Some(&iinit), Some(&mut ib)).map_err(|e| format!("CreateIB: {e}"))?;

                    total_mesh_bytes += (v_bytes + i_bytes) as u64;
                    meshes.push(GpuMesh {
                        vb: vb.unwrap(),
                        ib: ib.unwrap(),
                        idx_count: md.idx_count,
                        idx_fmt: if is_u32 { DXGI_FORMAT_R32_UINT } else { DXGI_FORMAT_R16_UINT },
                    });
                }

                // Generic multi-body orbital detector (zero hardcoded scene names):
                // >= 2 small luminous non-skybox bodies => symplectic N-body orbit + soft glow coronas.
                let has_skybox = nodes3d.iter().any(|n| (n.flags & NODE3D_FLAG_SKYBOX) != 0);
                let mut orbit_indices = Vec::new();
                for (ni, n) in nodes3d.iter().enumerate() {
                    let is_lum = (n.flags & NODE3D_FLAG_UNLIT) != 0
                        && (n.flags & NODE3D_FLAG_SKYBOX) == 0
                        && n.emissive > 1.2
                        && n.scale[0].max(n.scale[1]).max(n.scale[2]) < 0.25;
                    if is_lum && orbit_indices.len() < 8 {
                        orbit_indices.push(ni);
                    }
                }
                let mut orbit_pos = Vec::new();
                let mut orbit_vel = Vec::new();
                let mut orbit_center = [0.0f32; 3];
                if orbit_indices.len() >= 2 {
                    let inv = 1.0 / (orbit_indices.len() as f32);
                    for &ni in &orbit_indices {
                        let p = nodes3d[ni].pos;
                        orbit_pos.push(p);
                        orbit_center[0] += p[0] * inv;
                        orbit_center[1] += p[1] * inv;
                        orbit_center[2] += p[2] * inv;
                    }
                    // Thu gọn nhẹ bán kính ban đầu về cụm trung tâm cân đối (~0.32 lần)
                    // để các thiên thể chuyển động gần nhau gọn gàng trong vùng vàng khung hình.
                    for p in &mut orbit_pos {
                        p[0] = orbit_center[0] + (p[0] - orbit_center[0]) * 0.32;
                        p[1] = orbit_center[1] + (p[1] - orbit_center[1]) * 0.32;
                        p[2] = orbit_center[2] + (p[2] - orbit_center[2]) * 0.32;
                    }
                    let n_b = orbit_indices.len() as f32;
                    for (bi, &p) in orbit_pos.iter().enumerate() {
                        let rx = p[0] - orbit_center[0];
                        let ry = p[1] - orbit_center[1];
                        let rz = p[2] - orbit_center[2];
                        let phase = (bi as f32) * 2.0943951; // 120° spread
                        let vx = -ry * 0.36 + phase.cos() * 0.04 + rz * 0.06;
                        let vy = rx * 0.36 + phase.sin() * 0.04;
                        let vz = (-rx * 0.14 + ry * 0.12) * 0.5;
                        orbit_vel.push([vx, vy, vz]);
                    }
                    let mut mean = [0.0f32; 3];
                    for v in &orbit_vel {
                        mean[0] += v[0] / n_b;
                        mean[1] += v[1] / n_b;
                        mean[2] += v[2] / n_b;
                    }
                    for v in &mut orbit_vel {
                        v[0] -= mean[0];
                        v[1] -= mean[1];
                        v[2] -= mean[2];
                    }
                } else {
                    orbit_indices.clear();
                }

                Some(Scene3DState {
                    vs: vs.unwrap(),
                    ps: ps.unwrap(),
                    layout: layout.unwrap(),
                    cb,
                    sampler_wrap: sampler_wrap.unwrap(),
                    ds_on,
                    ds_read_only,
                    rast_back,
                    rast_none,
                    dsvs,
                    meshes,
                    nodes: nodes3d,
                    orbit_indices,
                    orbit_pos,
                    orbit_vel,
                    orbit_center,
                    has_skybox,
                    last_orbit_t: 0.0,
                })
            } else {
                None
            };

            // Nạp bảng EMTX (texture thật + blend mode thật cho từng emitter particle).
            let mut emitter_meta = vec![(u32::MAX, BLEND_ADDITIVE); emitters.len()];
            {
                let mut em_hdr = [0u8; 12];
                if file.seek(SeekFrom::Start(rwp_common::rwps::EMTX_HDR_OFF as u64)).is_ok()
                    && file.read_exact(&mut em_hdr).is_ok()
                    && &em_hdr[0..4] == rwp_common::rwps::EMTX_MAGIC
                {
                    let off = u32::from_le_bytes([em_hdr[4], em_hdr[5], em_hdr[6], em_hdr[7]]) as u64;
                    let len = u32::from_le_bytes([em_hdr[8], em_hdr[9], em_hdr[10], em_hdr[11]]) as usize;
                    if len == emitters.len() * 8 && file.seek(SeekFrom::Start(off)).is_ok() {
                        let mut eb = vec![0u8; len];
                        if file.read_exact(&mut eb).is_ok() {
                            for i in 0..emitters.len() {
                                let o = i * 8;
                                let ti = u32::from_le_bytes([eb[o], eb[o + 1], eb[o + 2], eb[o + 3]]);
                                let bm = u32::from_le_bytes([eb[o + 4], eb[o + 5], eb[o + 6], eb[o + 7]]);
                                emitter_meta[i] = (ti, bm);
                            }
                        }
                    }
                }
            }

            // Nạp SkyVM bytecode (nếu có trong trailer .rwps) — < 64 KB RAM, 0 JS engine.
            let mut skyvm: Option<rwp_common::skyvm::SkyVmRuntime> = None;
            let mut layer_to_node = vec![u32::MAX; layers.len()];
            {
                let mut hdr_tail = [0u8; 12];
                if file.seek(SeekFrom::Start(rwp_common::skyvm::SKVM_HDR_OFF as u64)).is_ok()
                    && file.read_exact(&mut hdr_tail).is_ok()
                    && &hdr_tail[0..4] == rwp_common::skyvm::SKVM_MAGIC
                {
                    let sk_off = u32::from_le_bytes([hdr_tail[4], hdr_tail[5], hdr_tail[6], hdr_tail[7]]) as u64;
                    let sk_len = u32::from_le_bytes([hdr_tail[8], hdr_tail[9], hdr_tail[10], hdr_tail[11]]) as usize;
                    if sk_len >= 24 && sk_len <= (4 << 20) && file.seek(SeekFrom::Start(sk_off)).is_ok() {
                        let mut sb = vec![0u8; sk_len];
                        if file.read_exact(&mut sb).is_ok() {
                            if let Ok(prog) = rwp_common::skyvm::SkyVmProgram::from_bytes(&sb) {
                                for (ni, n) in prog.nodes.iter().enumerate() {
                                    if (n.layer_idx as usize) < layer_to_node.len() {
                                        layer_to_node[n.layer_idx as usize] = ni as u32;
                                    }
                                }
                                skyvm = Some(rwp_common::skyvm::SkyVmRuntime::new(prog));
                            }
                        }
                    }
                }
            }

            // Giải phóng triệt để RAM tạm & file handle ngay sau khi upload VRAM!
            scratch.clear();
            scratch.shrink_to_fit();
            drop(scratch);
            drop(file);

            let description = if let Some(ref s3) = scene3d {
                format!(
                    "RWPS v3 3D ({} mesh, {} node, {} tex, {:.1} MB mesh + {:.1} MB BC1/BC3 VRAM, {} màn hình)",
                    s3.meshes.len(),
                    s3.nodes.len(),
                    textures.len(),
                    total_mesh_bytes as f64 / (1024.0 * 1024.0),
                    total_tex_bytes as f64 / (1024.0 * 1024.0),
                    outputs.len()
                )
            } else {
                format!(
                    "RWPS v{} {}×{} ({} layer, {} tex duy nhất, {} emitter GPU, {:.1} MB BC1/BC3, {} màn hình)",
                    header.version,
                    header.canvas_w,
                    header.canvas_h,
                    layers.len(),
                    textures.len(),
                    emitters.len(),
                    total_tex_bytes as f64 / (1024.0 * 1024.0),
                    outputs.len()
                )
            };

            let layer_hover = vec![0.0f32; layers.len()];
            let qpc_now = crate::util::qpc_now();
            let res = Self {
                device,
                ctx,
                dcomp,
                layer_vs: layer_vs.unwrap(),
                layer_ps: layer_ps.unwrap(),
                fx_vs: fx_vs.unwrap(),
                fx_ps: fx_ps.unwrap(),
                emit_vs: emit_vs.unwrap(),
                emit_ps: emit_ps.unwrap(),
                alpha_blend,
                add_blend,
                mul_blend,
                sampler: sampler.unwrap(),
                layer_cb,
                fx_cb,
                emit_cb,
                textures,
                layers,
                layer_hover,
                emitters,
                emitter_meta,
                scene3d,
                skyvm,
                layer_to_node,
                outputs,
                header,
                description,
                smooth_mouse: [0.0, 0.0],
                trail_pts: [[-10.0, -10.0]; 32],
                trail_inited: false,
                has_trail_emitter,
                start_qpc: qpc_now,
                last_qpc: qpc_now,
                qpc_freq: crate::util::qpc_freq(),
            };
            res.trim();
            Ok(res)
        }
    }

    pub fn trim(&self) {
        unsafe {
            if let Ok(dxgi3) = self.device.cast::<IDXGIDevice3>() {
                dxgi3.Trim();
            }
        }
    }

    unsafe fn render_3d(&mut self, s3: &mut Scene3DState, t: f32) -> Result<(), GfxError> {
        let Some(cam) = self.header.scene3d else {
            return Ok(());
        };
        if let Some(ref mut vm) = self.skyvm {
            let now_qpc = crate::util::qpc_now();
            let dt = ((now_qpc - self.last_qpc).max(0) as f32) / (self.qpc_freq.max(1) as f32);
            self.last_qpc = now_qpc;
            let mouse_down = (windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) as u16 & 0x8000) != 0;
            vm.step_with_click(dt, self.smooth_mouse[0], self.smooth_mouse[1], mouse_down, 1920.0, 1080.0);
        }

        // Advance generic symplectic N-body orbit for multi-star 3D systems (0 heap alloc, ~200 B RAM).
        let n_orb = s3.orbit_indices.len();
        if n_orb >= 2 {
            let dt_total = (t - s3.last_orbit_t).clamp(0.0, 0.05);
            s3.last_orbit_t = t;
            let substeps = 4;
            let h = dt_total / (substeps as f32);
            let g_const = 0.032f32;
            let eps2 = 0.06f32; // Plummer softening prevents slingshot explosions
            let k_spring = 0.42f32; // Tight harmonic cage keeps cluster gracefully near center
            let mut acc = [[0.0f32; 3]; 8];
            for _ in 0..substeps {
                for i in 0..n_orb {
                    let pi = s3.orbit_pos[i];
                    let mut ax = -(pi[0] - s3.orbit_center[0]) * k_spring;
                    let mut ay = -(pi[1] - s3.orbit_center[1]) * k_spring;
                    let mut az = -(pi[2] - s3.orbit_center[2]) * k_spring;
                    for j in 0..n_orb {
                        if i == j { continue; }
                        let pj = s3.orbit_pos[j];
                        let dx = pj[0] - pi[0];
                        let dy = pj[1] - pi[1];
                        let dz = pj[2] - pi[2];
                        let r2 = dx * dx + dy * dy + dz * dz + eps2;
                        let inv_r3 = g_const / (r2 * r2.sqrt());
                        ax += dx * inv_r3;
                        ay += dy * inv_r3;
                        az += dz * inv_r3;
                    }
                    acc[i] = [ax, ay, az];
                }
                for i in 0..n_orb {
                    s3.orbit_vel[i][0] += acc[i][0] * h;
                    s3.orbit_vel[i][1] += acc[i][1] * h;
                    s3.orbit_vel[i][2] += acc[i][2] * h;
                    let sp2 = s3.orbit_vel[i][0] * s3.orbit_vel[i][0]
                        + s3.orbit_vel[i][1] * s3.orbit_vel[i][1]
                        + s3.orbit_vel[i][2] * s3.orbit_vel[i][2];
                    if sp2 > 0.25 {
                        let d = 1.0 - 0.04 * h;
                        s3.orbit_vel[i][0] *= d;
                        s3.orbit_vel[i][1] *= d;
                        s3.orbit_vel[i][2] *= d;
                    }
                    s3.orbit_pos[i][0] += s3.orbit_vel[i][0] * h;
                    s3.orbit_pos[i][1] += s3.orbit_vel[i][1] * h;
                    s3.orbit_pos[i][2] += s3.orbit_vel[i][2] * h;
                }
            }
            for (bi, &ni) in s3.orbit_indices.iter().enumerate() {
                s3.nodes[ni].pos = s3.orbit_pos[bi];
            }
        }
        let base_eye = cam.cam_eye;
        let base_dir = v3_norm(v3_sub(cam.cam_center, base_eye));
        let right = v3_norm(v3_cross(base_dir, cam.cam_up));
        // Subtle cursor-driven camera look/orbit (0 JS runtime!)
        let yaw = -self.smooth_mouse[0] * 0.14;
        let pitch = self.smooth_mouse[1] * 0.09;
        let dir1 = rotate_vec_by_axis(base_dir, cam.cam_up, yaw);
        let dir2 = v3_norm(rotate_vec_by_axis(dir1, right, pitch));
        let eye_off = [
            right[0] * (self.smooth_mouse[0] * 0.18),
            self.smooth_mouse[1] * 0.10,
            right[2] * (self.smooth_mouse[0] * 0.18),
        ];
        let eye = v3_add(base_eye, eye_off);
        let target = v3_add(eye, dir2);
        let clear = [cam.clear_color[0], cam.clear_color[1], cam.clear_color[2], 1.0];
        let sun_dir = if !s3.orbit_pos.is_empty() {
            v3_norm(v3_sub(s3.orbit_pos[0], s3.orbit_center))
        } else {
            v3_norm(cam.sun_dir)
        };
        let view = m4_look_at_rh(eye, target, cam.cam_up);

        self.ctx.IASetInputLayout(&s3.layout);
        self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.VSSetShader(&s3.vs, None);
        self.ctx.PSSetShader(&s3.ps, None);
        self.ctx.VSSetConstantBuffers(0, Some(&[Some(s3.cb.clone())]));
        self.ctx.PSSetConstantBuffers(0, Some(&[Some(s3.cb.clone())]));
        self.ctx.PSSetSamplers(0, Some(&[Some(s3.sampler_wrap.clone())]));

        let resolve_live = |node_idx: usize, n: &Node3DDesc| -> ([f32; 3], [f32; 3], [f32; 3], f32, bool) {
            let mut pos = n.pos;
            let mut spin = [
                n.rot_local[0] + n.spin_vel[0] * t,
                n.rot_local[1] + n.spin_vel[1] * t,
                n.rot_local[2] + n.spin_vel[2] * t,
            ];
            let mut scl = n.scale;
            let mut alpha = n.alpha;
            let owned_by_orbit = s3.orbit_indices.contains(&node_idx);
            if let Some(ref vm) = self.skyvm {
                if let Some(vm_node) = vm.prog.nodes.iter().find(|nd| nd.layer_idx == node_idx as u32) {
                    if !vm_node.visible {
                        return (pos, spin, scl, 0.0, false);
                    }
                    // Tránh cộng trùng offset SkyVM lên node đang do bộ tích phân N-body điều khiển
                    // (trước đó sinh 2 vị trí lệch nhau: quả cầu ở chỗ này, halo ở chỗ kia -> 3 thành 6!).
                    if !owned_by_orbit {
                        pos[0] += vm_node.origin[0] - vm_node.base_origin[0];
                        pos[1] += vm_node.origin[1] - vm_node.base_origin[1];
                        pos[2] += vm_node.origin[2] - vm_node.base_origin[2];
                    }
                    spin[2] += vm_node.angles_z - vm_node.base_angles_z;
                    if vm_node.base_scale[0].abs() > 1e-4 { scl[0] *= vm_node.scale[0] / vm_node.base_scale[0]; }
                    if vm_node.base_scale[1].abs() > 1e-4 { scl[1] *= vm_node.scale[1] / vm_node.base_scale[1]; }
                    alpha = (alpha * vm_node.alpha).clamp(0.0, 1.0);
                }
            }
            (pos, spin, scl, alpha, true)
        };

        let draw_node = |node_idx: usize, n: &Node3DDesc, vp: [[f32; 4]; 4]| {
            let Some(mesh) = s3.meshes.get(n.mesh_index as usize) else {
                return;
            };
            let (pos, spin, scl, alpha, vis) = resolve_live(node_idx, n);
            if !vis {
                return;
            }
            // Row-vector: v' = ((v * S) * R_spin) * R_parent + pos_world
            let mut pr = [[0.0f32; 4]; 4];
            pr[0] = [n.parent_rot[0], n.parent_rot[1], n.parent_rot[2], 0.0];
            pr[1] = [n.parent_rot[3], n.parent_rot[4], n.parent_rot[5], 0.0];
            pr[2] = [n.parent_rot[6], n.parent_rot[7], n.parent_rot[8], 0.0];
            pr[3] = [0.0, 0.0, 0.0, 1.0];
            let rot = m4_mul(m4_mul(m4_scale(scl), m4_euler(spin)), pr);
            let world = m4_mul(rot, m4_trans(pos));

            let has_tex = if n.tex_index != u32::MAX && (n.tex_index as usize) < self.textures.len() {
                1.0
            } else {
                0.0
            };
            let cb = Scene3DCB {
                world,
                view_proj: vp,
                cam_pos: eye,
                time: t,
                sun_dir,
                sun_intensity: cam.sun_intensity,
                sun_color: cam.sun_color,
                shadow_radius: cam.shadow_radius,
                ambient: cam.ambient_color,
                emissive: n.emissive,
                tint: n.color,
                alpha,
                roughness: n.roughness,
                metallic: n.metallic,
                flags: n.flags as f32,
                has_tex,
                shadow_center: cam.shadow_center,
                shadow_pad: 0.0,
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&s3.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                std::ptr::copy_nonoverlapping(&cb, mapped.pData as *mut Scene3DCB, 1);
                self.ctx.Unmap(&s3.cb, 0);
            }

            let ds = if (n.flags & NODE3D_FLAG_NO_DEPTH_WRITE) != 0 {
                &s3.ds_read_only
            } else {
                &s3.ds_on
            };
            self.ctx.OMSetDepthStencilState(ds, 0);

            let rast = if (n.flags & NODE3D_FLAG_DOUBLE_SIDED) != 0 {
                &s3.rast_none
            } else {
                &s3.rast_back
            };
            self.ctx.RSSetState(rast);

            match n.blend_mode {
                BLEND_OPAQUE => self.ctx.OMSetBlendState(None, None, 0xFFFF_FFFF),
                BLEND_ADDITIVE => self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF),
                BLEND_MULTIPLY => self.ctx.OMSetBlendState(&self.mul_blend, None, 0xFFFF_FFFF),
                _ => self.ctx.OMSetBlendState(&self.alpha_blend, None, 0xFFFF_FFFF),
            }

            if has_tex > 0.5 {
                let srv = &self.textures[n.tex_index as usize];
                self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            }
            let stride = VERTEX3D_SIZE as u32;
            let offset = 0u32;
            self.ctx.IASetVertexBuffers(0, 1, Some(&Some(mesh.vb.clone())), Some(&stride), Some(&offset));
            self.ctx.IASetIndexBuffer(&mesh.ib, mesh.idx_fmt, 0);
            self.ctx.DrawIndexed(mesh.idx_count, 0, 0);
        };

        for (oi, out) in self.outputs.iter().enumerate() {
            let vp_d = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: out.width as f32,
                Height: out.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            self.ctx.RSSetViewports(Some(&[vp_d]));
            let dsv = &s3.dsvs[oi];
            self.ctx.OMSetRenderTargets(Some(&[Some(out.rtv.clone())]), dsv);
            self.ctx.ClearRenderTargetView(&out.rtv, &clear);
            self.ctx.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0 as u32, 1.0, 0);

            let aspect = out.width as f32 / out.height.max(1) as f32;
            let proj = m4_perspective_rh(cam.fov_deg.clamp(15.0, 120.0).to_radians(), aspect, cam.near_z.max(0.01), cam.far_z.max(50.0));
            let view_proj = m4_mul(view, proj);

            // Pass 1: Skybox (far plane, no depth write)
            for (ni, n) in s3.nodes.iter().enumerate() {
                if (n.flags & NODE3D_FLAG_SKYBOX) != 0 {
                    draw_node(ni, n, view_proj);
                }
            }
            // Pass 2: Opaque geometry (depth test + depth write)
            for (ni, n) in s3.nodes.iter().enumerate() {
                if (n.flags & NODE3D_FLAG_SKYBOX) == 0 && n.blend_mode == BLEND_OPAQUE {
                    draw_node(ni, n, view_proj);
                }
            }
            // Pass 3: Translucent / additive (rings, asteroids haze, glow)
            for (ni, n) in s3.nodes.iter().enumerate() {
                if (n.flags & NODE3D_FLAG_SKYBOX) == 0 && n.blend_mode != BLEND_OPAQUE {
                    draw_node(ni, n, view_proj);
                }
            }

            // Pass 4: Generic starfield dust + luminous 3D corona glow halos (reuses emit_vs/emit_ps, 0 extra RAM!)
            let mut glow_pts: [([f32; 2], [f32; 3], f32); 12] = [([0.0; 2], [1.0; 3], 0.0); 12];
            let mut glow_cnt = 0usize;
            for (ni, n) in s3.nodes.iter().enumerate() {
                let is_lum = (n.flags & NODE3D_FLAG_UNLIT) != 0
                    && (n.flags & NODE3D_FLAG_SKYBOX) == 0
                    && n.emissive > 1.2;
                if is_lum && glow_cnt < glow_pts.len() {
                    let (p, _spin, scl, _a, vis) = resolve_live(ni, n);
                    if !vis {
                        continue;
                    }
                    let cx = p[0] * view_proj[0][0] + p[1] * view_proj[1][0] + p[2] * view_proj[2][0] + view_proj[3][0];
                    let cy = p[0] * view_proj[0][1] + p[1] * view_proj[1][1] + p[2] * view_proj[2][1] + view_proj[3][1];
                    let cw = p[0] * view_proj[0][3] + p[1] * view_proj[1][3] + p[2] * view_proj[2][3] + view_proj[3][3];
                    if cw > 0.1 {
                        let ndc = [cx / cw, cy / cw];
                        if ndc[0].abs() < 1.35 && ndc[1].abs() < 1.35 {
                            let rad = scl[0].max(scl[1]).max(scl[2]).max(0.01);
                            let sz = ((rad / cw) * out.height as f32 * 3.0).clamp(20.0, 160.0);
                            glow_pts[glow_cnt] = (ndc, n.color, sz);
                            glow_cnt += 1;
                        }
                    }
                }
            }
            if s3.has_skybox || glow_cnt > 0 {
                self.ctx.OMSetRenderTargets(Some(&[Some(out.rtv.clone())]), None);
                self.ctx.IASetInputLayout(None);
                self.ctx.RSSetState(&s3.rast_none);
                self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF);
                self.ctx.VSSetShader(&self.emit_vs, None);
                self.ctx.PSSetShader(&self.emit_ps, None);
                self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.emit_cb.clone())]));

                // Subtle drifting starfield depth layer for space/skybox 3D scenes
                if s3.has_skybox && !s3.orbit_indices.is_empty() {
                    let ecb = EmitterCB {
                        canvas: [out.width as f32, out.height as f32],
                        mouse: self.smooth_mouse,
                        time: t,
                        kind: 0.0, // EMITTER_SPRITE
                        seed: 3.17,
                        parallax: 0.15,
                        origin: [0.0, 0.0],
                        spread: [out.width as f32 * 0.65, out.height as f32 * 0.65],
                        radius: [0.0, 0.0],
                        vel: [-12.0, 3.0],
                        speed: 1.0,
                        size_min: 1.8,
                        size_max: 6.5,
                        arc_len: 1.0,
                        lifetime: 18.0,
                        alpha: 0.55,
                        par_amt: 0.25,
                        par_inf: 0.35,
                        color0: [1.0, 0.9, 0.78],
                        pad0: 0.0,
                        color1: [0.72, 0.85, 1.0],
                        pad1: 0.0,
                        trail: [[0.0; 4]; 16],
                    };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self.ctx.Map(&self.emit_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                        std::ptr::copy_nonoverlapping(&ecb, mapped.pData as *mut EmitterCB, 1);
                        self.ctx.Unmap(&self.emit_cb, 0);
                    }
                    self.ctx.DrawInstanced(6, 110, 0, 0);
                }

                // Multi-layer glowing corona halos + 4-point diffraction flares around every luminous 3D star/sun.
                for &(ndc, col, sz) in &glow_pts[..glow_cnt] {
                    let mut trail = [[-10.0f32; 4]; 16];
                    trail[0] = [ndc[0], ndc[1], -10.0, -10.0];
                    // Single crisp saturated corona + flare (has_tex sentinel = -1.0)
                    let ecb = EmitterCB {
                        canvas: [out.width as f32, out.height as f32],
                        mouse: [0.0, 0.0],
                        time: t,
                        kind: 3.0, // single-point NDC draw via trail[0]
                        seed: 0.0,
                        parallax: 0.0,
                        origin: [0.0, 0.0],
                        spread: [0.0, 0.0],
                        radius: [0.0, 0.0],
                        vel: [0.0, 0.0],
                        speed: 1.0,
                        size_min: sz * 2.6,
                        size_max: sz * 2.6,
                        arc_len: 1.0,
                        lifetime: 1.0,
                        alpha: 0.85,
                        par_amt: 0.0,
                        par_inf: 0.0,
                        color0: col,
                        pad0: -1.0, // sentinel: corona + 4-point star flare
                        color1: col,
                        pad1: 0.0,
                        trail,
                    };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self.ctx.Map(&self.emit_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                        std::ptr::copy_nonoverlapping(&ecb, mapped.pData as *mut EmitterCB, 1);
                        self.ctx.Unmap(&self.emit_cb, 0);
                    }
                    self.ctx.DrawInstanced(6, 1, 0, 0);
                }
            }

            let hr = out.swapchain.Present(0, DXGI_PRESENT(0));
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                return Err(GfxError::DeviceLost);
            }
        }
        let _ = self.dcomp.Commit();
        Ok(())
    }

    unsafe fn draw_emitters_filtered(
        &self,
        eff_w: f32,
        eff_h: f32,
        t: f32,
        par_amt: f32,
        par_inf: f32,
        packed_trail: &[[f32; 4]; 16],
        only_vortex: bool,
    ) {
        self.ctx.VSSetShader(&self.emit_vs, None);
        self.ctx.PSSetShader(&self.emit_ps, None);
        self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.emit_cb.clone())]));
        for (ei, em) in self.emitters.iter().enumerate() {
            let is_vortex = em.kind == EMITTER_VORTEX_ARC;
            if is_vortex != only_vortex {
                continue;
            }
            let (tex_idx, em_blend) = self.emitter_meta.get(ei).copied().unwrap_or((u32::MAX, BLEND_ADDITIVE));
            let real_srv = if tex_idx != u32::MAX {
                self.textures.get(tex_idx as usize)
            } else {
                None
            };
            let has_tex = real_srv.is_some();
            if has_tex {
                if em_blend == BLEND_ADDITIVE {
                    self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF);
                } else {
                    self.ctx.OMSetBlendState(&self.alpha_blend, None, 0xFFFF_FFFF);
                }
                self.ctx.PSSetShaderResources(0, Some(&[Some(real_srv.unwrap().clone())]));
            } else {
                self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF);
            }
            let ecb = EmitterCB {
                canvas: [eff_w, eff_h],
                mouse: self.smooth_mouse,
                time: t,
                kind: em.kind as f32,
                seed: em.seed,
                parallax: em.parallax,
                origin: [em.origin_x, em.origin_y],
                spread: [em.spread_x, em.spread_y],
                radius: [em.radius_min, em.radius_max],
                vel: [em.vel_x, em.vel_y],
                speed: em.speed,
                size_min: em.size_min,
                size_max: em.size_max,
                arc_len: em.arc_len,
                lifetime: em.lifetime,
                alpha: em.alpha,
                par_amt,
                par_inf,
                color0: [em.color0_r, em.color0_g, em.color0_b],
                pad0: if has_tex { 1.0 } else { 0.0 },
                color1: [em.color1_r, em.color1_g, em.color1_b],
                pad1: 0.0,
                trail: *packed_trail,
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.emit_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                std::ptr::copy_nonoverlapping(&ecb, mapped.pData as *mut EmitterCB, 1);
                self.ctx.Unmap(&self.emit_cb, 0);
            }
            let verts_per_inst = if is_vortex { 96 } else { 6 };
            self.ctx.DrawInstanced(verts_per_inst, em.count.max(1), 0, 0);
        }
    }

    pub fn render(&mut self) -> Result<(), GfxError> {
        unsafe {
            let now = crate::util::qpc_now();
            let t = ((now - self.start_qpc).max(0) as f64 / self.qpc_freq.max(1) as f64) as f32;

            let mut pt = POINT::default();
            let mut cur_ndc = self.smooth_mouse;
            if GetCursorPos(&mut pt).is_ok() {
                if let Some(out) = self.outputs.first() {
                    let mut local = pt;
                    if ScreenToClient(out.hwnd, &mut local).as_bool() {
                        let ow = out.width.max(1) as f32;
                        let oh = out.height.max(1) as f32;
                        let inside = local.x >= 0 && local.x < out.width as i32
                            && local.y >= 0 && local.y < out.height as i32;
                        if inside {
                            let tx = (local.x as f32 / ow) * 2.0 - 1.0;
                            let ty = 1.0 - (local.y as f32 / oh) * 2.0;
                            cur_ndc = [tx.clamp(-1.0, 1.0), ty.clamp(-1.0, 1.0)];
                            let lerp = (0.09 / self.header.parallax_del.max(0.2)).clamp(0.03, 0.25);
                            self.smooth_mouse[0] += (cur_ndc[0] - self.smooth_mouse[0]) * lerp;
                            self.smooth_mouse[1] += (cur_ndc[1] - self.smooth_mouse[1]) * lerp;
                        }
                    }
                } else {
                    let scr_w = GetSystemMetrics(SM_CXSCREEN).max(1) as f32;
                    let scr_h = GetSystemMetrics(SM_CYSCREEN).max(1) as f32;
                    let tx = (pt.x as f32 / scr_w) * 2.0 - 1.0;
                    let ty = 1.0 - (pt.y as f32 / scr_h) * 2.0;
                    cur_ndc = [tx.clamp(-1.0, 1.0), ty.clamp(-1.0, 1.0)];
                    let lerp = (0.09 / self.header.parallax_del.max(0.2)).clamp(0.03, 0.25);
                    self.smooth_mouse[0] += (cur_ndc[0] - self.smooth_mouse[0]) * lerp;
                    self.smooth_mouse[1] += (cur_ndc[1] - self.smooth_mouse[1]) * lerp;
                }
            }
            if !self.trail_inited {
                self.trail_pts = [cur_ndc; 32];
                self.smooth_mouse = cur_ndc;
                self.trail_inited = true;
            }

            // Native 3D path (`.rwps` v3)
            if let Some(mut s3) = self.scene3d.take() {
                let res = self.render_3d(&mut s3, t);
                self.scene3d = Some(s3);
                return res;
            }

            if self.has_trail_emitter {
                // Smooth flowing ribbon chain (zero stiff bunching under the cursor)
                for k in (1..32).rev() {
                    self.trail_pts[k] = [
                        self.trail_pts[k - 1][0] * 0.36 + self.trail_pts[k][0] * 0.64,
                        self.trail_pts[k - 1][1] * 0.36 + self.trail_pts[k][1] * 0.64,
                    ];
                }
                self.trail_pts[0] = [
                    cur_ndc[0] * 0.55 + self.trail_pts[0][0] * 0.45,
                    cur_ndc[1] * 0.55 + self.trail_pts[0][1] * 0.45,
                ];
            }

            let mut packed_trail = [[0.0f32; 4]; 16];
            if self.has_trail_emitter {
                for k in 0..16 {
                    packed_trail[k] = [
                        self.trail_pts[k * 2][0],
                        self.trail_pts[k * 2][1],
                        self.trail_pts[k * 2 + 1][0],
                        self.trail_pts[k * 2 + 1][1],
                    ];
                }
            }

            let use_v2_emitters = !self.emitters.is_empty();
            let snow = if (self.header.scene_flags & SCENE_FLAG_SNOW) != 0 { 1.0 } else { 0.0 };
            let leaves = if (self.header.scene_flags & SCENE_FLAG_LEAVES) != 0 { 1.0 } else { 0.0 };
            let trail_on = if (self.header.scene_flags & SCENE_FLAG_TRAIL) != 0 { 1.0 } else { 0.0 };
            let rain = if (self.header.scene_flags & SCENE_FLAG_RAIN) != 0 { 1.0 } else { 0.0 };
            let stars = if (self.header.scene_flags & SCENE_FLAG_SHOOTING_STARS) != 0 { 1.0 } else { 0.0 };
            let has_legacy_fx = !use_v2_emitters && (snow > 0.5 || leaves > 0.5 || trail_on > 0.5 || rain > 0.5 || stars > 0.5);

            let can_w = self.header.canvas_w as f32;
            let can_h = self.header.canvas_h as f32;
            let can_aspect = can_w / can_h.max(1.0);
            let par_amt = self.header.parallax_amt;
            let par_inf = self.header.parallax_inf;
            let clear_col = [0.0f32, 0.0, 0.0, 1.0];

            self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

            for out in &self.outputs {
                let vp = D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: out.width as f32,
                    Height: out.height as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                self.ctx.RSSetViewports(Some(&[vp]));
                self.ctx.OMSetRenderTargets(Some(&[Some(out.rtv.clone())]), None);
                self.ctx.ClearRenderTargetView(&out.rtv, &clear_col);

                let scr_aspect = out.width as f32 / out.height.max(1) as f32;
                let (eff_w, eff_h) = if scr_aspect > can_aspect {
                    (can_w, can_w / scr_aspect)
                } else {
                    (can_h * scr_aspect, can_h)
                };
                let cursor_wx = cur_ndc[0] * eff_w * 0.5;
                let cursor_wy = cur_ndc[1] * eff_h * 0.5;

                // Chạy SkyVM bytecode 1 lần mỗi frame (cập nhật shared.*, sự kiện enter/leave/click, vị trí, góc, scale, alpha, visible).
                if let Some(ref mut vm) = self.skyvm {
                    let now_qpc = crate::util::qpc_now();
                    let dt = ((now_qpc - self.last_qpc).max(0) as f32) / (self.qpc_freq.max(1) as f32);
                    self.last_qpc = now_qpc;
                    let mouse_down = (windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) as u16 & 0x8000) != 0;
                    vm.step_with_click(dt, cursor_wx, cursor_wy, mouse_down, can_w, can_h);
                }

                self.ctx.VSSetShader(&self.layer_vs, None);
                self.ctx.PSSetShader(&self.layer_ps, None);
                self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.layer_cb.clone())]));
                self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.layer_cb.clone())]));

                let mut vortex_drawn = false;
                let has_vortex = use_v2_emitters && self.emitters.iter().any(|e| e.kind == EMITTER_VORTEX_ARC);

                for (li, d) in self.layers.iter().enumerate() {
                    if has_vortex && !vortex_drawn && li > 0 && (d.quad_w < can_w * 0.9 || d.quad_h < can_h * 0.9) {
                        self.draw_emitters_filtered(eff_w, eff_h, t, par_amt, par_inf, &packed_trail, true);
                        vortex_drawn = true;
                        self.ctx.VSSetShader(&self.layer_vs, None);
                        self.ctx.PSSetShader(&self.layer_ps, None);
                        self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.layer_cb.clone())]));
                        self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.layer_cb.clone())]));
                    }

                    if (d.flags & LAYER_FLAG_HOVER_SCALE) != 0 {
                        let dx = (cursor_wx - d.quad_cx).abs();
                        let dy = (cursor_wy - d.quad_cy).abs();
                        let target_h = if dx < d.quad_w * 0.55 && dy < d.quad_h * 0.55 { 1.0 } else { 0.0 };
                        self.layer_hover[li] += (target_h - self.layer_hover[li]) * 0.1;
                    }
                    let (mut qcx, mut qcy, mut qw, mut qh, mut rot_z, mut alpha) =
                        (d.quad_cx, d.quad_cy, d.quad_w, d.quad_h, d.rot_z, d.alpha);
                    if let Some(ref vm) = self.skyvm {
                        let ni = self.layer_to_node.get(li).copied().unwrap_or(u32::MAX);
                        if ni != u32::MAX && (ni as usize) < vm.prog.nodes.len() {
                            let (live_org, live_rot, live_scl, live_alpha, live_vis) =
                                vm.resolve_node(ni as usize, can_w, can_h);
                            if !live_vis || live_alpha <= 0.005 {
                                continue;
                            }
                            // Tính delta so với base để giữ nguyên tight alpha-bbox crop offset!
                            let mut base_ox = 0.0f32;
                            let mut base_oy = 0.0f32;
                            let mut base_rot = 0.0f32;
                            let mut base_sx = 1.0f32;
                            let mut base_sy = 1.0f32;
                            let mut cur = ni as usize;
                            let mut depth = 0u32;
                            while cur < vm.prog.nodes.len() && depth < 16 {
                                let nd = &vm.prog.nodes[cur];
                                base_ox += nd.base_origin[0];
                                base_oy += nd.base_origin[1];
                                base_rot += nd.base_angles_z;
                                base_sx *= nd.base_scale[0];
                                base_sy *= nd.base_scale[1];
                                if nd.parent_idx == u32::MAX { break; }
                                cur = nd.parent_idx as usize;
                                depth += 1;
                            }
                            qcx += (live_org[0] + can_w * 0.5) - base_ox;
                            qcy += (live_org[1] + can_h * 0.5) - base_oy;
                            // Orbit child quad center around any rotating ancestor pivot so parent-child
                            // head/limb rigs tilt as one solid rigid body (matches WE hierarchy).
                            let mut piv_cur = ni as usize;
                            let mut piv_depth = 0u32;
                            let mut anc_drot = 0.0f32;
                            let mut piv_node: Option<usize> = None;
                            while piv_cur < vm.prog.nodes.len() && piv_depth < 16 {
                                let nd = &vm.prog.nodes[piv_cur];
                                if piv_cur != ni as usize {
                                    let dr = nd.angles_z - nd.base_angles_z;
                                    if dr.abs() > 1e-4 {
                                        anc_drot += dr;
                                        piv_node = Some(piv_cur);
                                    }
                                }
                                if nd.parent_idx == u32::MAX { break; }
                                piv_cur = nd.parent_idx as usize;
                                piv_depth += 1;
                            }
                            if let Some(pni) = piv_node {
                                let (p_org, _, _, _, _) = vm.resolve_node(pni, can_w, can_h);
                                let dx = qcx - p_org[0];
                                let dy = qcy - p_org[1];
                                let (sr, cr) = anc_drot.sin_cos();
                                qcx = p_org[0] + dx * cr - dy * sr;
                                qcy = p_org[1] + dx * sr + dy * cr;
                            }
                            rot_z += live_rot - base_rot;
                            if base_sx.abs() > 1e-4 { qw *= live_scl[0] / base_sx; }
                            if base_sy.abs() > 1e-4 { qh *= live_scl[1] / base_sy; }
                            alpha = live_alpha.clamp(0.0, 1.0);
                        }
                    }
                    let lcb = LayerCB {
                        canvas: [eff_w, eff_h],
                        mouse: self.smooth_mouse,
                        quad_center: [qcx, qcy],
                        quad_size: [qw, qh],
                        parallax: [
                            d.parallax_x * par_amt * (1.0 + par_inf),
                            d.parallax_y * par_amt * (1.0 + par_inf),
                        ],
                        time: t,
                        alpha,
                        wave_amp: d.wave_amp,
                        shake_amp: d.shake_amp,
                        hover: self.layer_hover[li],
                        seed: (li as f32) * 0.73 + 0.19,
                        rot_z,
                        tint_r: d.tint_r,
                        tint_g: d.tint_g,
                        tint_b: d.tint_b,
                        flags: d.flags,
                        _cb_pad: [0.0; 3],
                    };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self.ctx.Map(&self.layer_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                        std::ptr::copy_nonoverlapping(&lcb, mapped.pData as *mut LayerCB, 1);
                        self.ctx.Unmap(&self.layer_cb, 0);
                    }
                    match d.blend_mode {
                        BLEND_OPAQUE => self.ctx.OMSetBlendState(None, None, 0xFFFF_FFFF),
                        BLEND_ADDITIVE => self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF),
                        BLEND_MULTIPLY => self.ctx.OMSetBlendState(&self.mul_blend, None, 0xFFFF_FFFF),
                        BLEND_ALPHA | _ => self.ctx.OMSetBlendState(&self.alpha_blend, None, 0xFFFF_FFFF),
                    }
                    if let Some(srv) = self.textures.get(d.tex_index as usize) {
                        self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                        self.ctx.Draw(6, 0);
                    }
                }

                if use_v2_emitters {
                    if has_vortex && !vortex_drawn {
                        self.draw_emitters_filtered(eff_w, eff_h, t, par_amt, par_inf, &packed_trail, true);
                    }
                    self.draw_emitters_filtered(eff_w, eff_h, t, par_amt, par_inf, &packed_trail, false);
                } else if has_legacy_fx {
                    let fcb = FxCB {
                        res: [out.width as f32, out.height as f32],
                        mouse: self.smooth_mouse,
                        time: t,
                        snow,
                        leaves,
                        trail_on,
                        rain,
                        stars,
                        pad1: 0.0,
                        pad2: 0.0,
                        trail: packed_trail,
                    };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self.ctx.Map(&self.fx_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                        std::ptr::copy_nonoverlapping(&fcb, mapped.pData as *mut FxCB, 1);
                        self.ctx.Unmap(&self.fx_cb, 0);
                    }
                    self.ctx.OMSetBlendState(&self.add_blend, None, 0xFFFF_FFFF);
                    self.ctx.VSSetShader(&self.fx_vs, None);
                    self.ctx.PSSetShader(&self.fx_ps, None);
                    self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.fx_cb.clone())]));
                    let inst_count = if stars > 0.5 { 522 } else if rain > 0.5 { 416 } else { 224 };
                    self.ctx.DrawInstanced(6, inst_count, 0, 0);
                }

                let hr = out.swapchain.Present(0, DXGI_PRESENT(0));
                if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                    return Err(GfxError::DeviceLost);
                }
            }
            let _ = self.dcomp.Commit();
            Ok(())
        }
    }
}
