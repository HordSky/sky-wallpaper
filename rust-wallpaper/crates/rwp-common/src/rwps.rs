//! Định dạng `.rwps` (Sky Scene v3 — tương thích ngược v1 & v2):
//! * v1/v2: scene 2D/parallax/particle (BC1/BC3 tight alpha-bbox crop + dedup + GPU emitters).
//! * v3   : scene 3D phối cảnh native (Perspective Camera + Depth Buffer + Mesh nén 24 B/vertex
//!          + ánh sáng mặt trời/bóng vành đai + quay/orbit trên GPU, 0 JS runtime, 0 d3dcompiler).
//!
//! ```text
//! offset 0      : header, đúng 4096 byte (little-endian)
//!     0..4    magic         = "RWPS"
//!     4..8    version       = 1 (legacy) | 2 (2D dedup + emitter) | 3 (native 3D scene)
//!     8..12   canvas_w      (pixel gốc, vd 3840)
//!     12..16  canvas_h      (pixel gốc, vd 2160)
//!     16..20  layer_count   (v1/v2; v3 = 0)
//!     20..24  parallax_amt  (f32)
//!     24..28  parallax_inf  (f32)
//!     28..32  parallax_del  (f32)
//!     32..36  layers_off    (4096)
//!     36..40  tex_off       (bội 4096, bắt đầu dữ liệu BC1/BC3)
//!     40..44  scene_flags
//!     44..48  tex_count     (v2/v3: số texture duy nhất sau dedup)
//!     48..52  textures_off  (v2/v3: offset bảng TexDesc)
//!     52..56  emitter_count (v2/v3: số particle emitter GPU)
//!     56..60  emitters_off  (v2/v3: offset bảng EmitterDesc)
//!     64..176 Scene3DHeader (chỉ khi version == 3)
//! ```

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const MAGIC_RWPS: [u8; 4] = *b"RWPS";
pub const VERSION_RWPS_V1: u32 = 1;
pub const VERSION_RWPS: u32 = 2;
pub const VERSION_RWPS_3D: u32 = 3;
pub const RWPS_HEADER_SIZE: usize = 4096;
/// Offset in the 4096-byte RWPS header reserved for per-emitter texture/blend table (`EMTX`, 12 bytes).
pub const EMTX_MAGIC: &[u8; 4] = b"EMTX";
pub const EMTX_HDR_OFF: usize = 4072;
pub const MAX_LAYERS: usize = 256;
pub const MAX_TEXTURES: usize = 256;
pub const MAX_EMITTERS: usize = 64;
pub const MAX_MESHES: usize = 128;
pub const MAX_NODES_3D: usize = 256;
pub const MAX_TEX_BYTES: u32 = 128 << 20;
pub const MAX_MESH_BYTES: u64 = 128 << 20;

pub const DXGI_BC1_UNORM: u32 = 71;
pub const DXGI_BC3_UNORM: u32 = 77;

/// Cờ hiệu ứng cấp scene (v1 legacy & fallback).
pub const SCENE_FLAG_SNOW: u32 = 1;
pub const SCENE_FLAG_LEAVES: u32 = 2;
pub const SCENE_FLAG_TRAIL: u32 = 4;
pub const SCENE_FLAG_RAIN: u32 = 8;
pub const SCENE_FLAG_SHOOTING_STARS: u32 = 16;

/// Cờ cấp layer (v1/v2).
pub const LAYER_FLAG_OPAQUE: u32 = 1;
pub const LAYER_FLAG_HOVER_SCALE: u32 = 2;
pub const LAYER_FLAG_WAVE: u32 = 4;
pub const LAYER_FLAG_PULSE: u32 = 8;
pub const LAYER_FLAG_BLUR: u32 = 16;
pub const LAYER_FLAG_FILMGRAIN: u32 = 32;
pub const LAYER_FLAG_GODRAYS: u32 = 64;
pub const LAYER_FLAG_SCROLL: u32 = 128;

/// Cờ cấp mesh (v3).
pub const MESH_FLAG_U32_INDEX: u32 = 1;

/// Cờ cấp node 3D (v3).
pub const NODE3D_FLAG_UNLIT: u32 = 1;
pub const NODE3D_FLAG_SKYBOX: u32 = 2;
pub const NODE3D_FLAG_DOUBLE_SIDED: u32 = 4;
pub const NODE3D_FLAG_RING_SHADOW: u32 = 8;
pub const NODE3D_FLAG_NO_DEPTH_WRITE: u32 = 16;
pub const NODE3D_FLAG_ALPHA_CUTOUT: u32 = 32;
pub const NODE3D_FLAG_RING: u32 = 64; // Vành đai trong suốt (chiếu sáng 2 mặt + tăng alpha)

/// Chế độ hòa trộn màu (blend mode).
pub const BLEND_OPAQUE: u32 = 0;
pub const BLEND_ALPHA: u32 = 1;
pub const BLEND_ADDITIVE: u32 = 2;
pub const BLEND_MULTIPLY: u32 = 3;

/// Kiểu particle emitter tổng quát (data-driven từ `particle.json` của WE).
pub const EMITTER_SPRITE: u32 = 0;
pub const EMITTER_STREAK: u32 = 1;
pub const EMITTER_VORTEX_ARC: u32 = 2;
pub const EMITTER_CURSOR_TRAIL: u32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct RwpsHeader {
    pub version: u32,
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub layer_count: u32,
    pub parallax_amt: f32,
    pub parallax_inf: f32,
    pub parallax_del: f32,
    pub layers_off: u32,
    pub tex_off: u32,
    pub scene_flags: u32,
    pub tex_count: u32,
    pub textures_off: u32,
    pub emitter_count: u32,
    pub emitters_off: u32,
    pub scene3d: Option<Scene3DHeader>,
}

/// Siêu dữ liệu camera & ánh sáng của scene 3D (ghi ở byte 64.. của header v3).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Scene3DHeader {
    pub mesh_count: u32,
    pub meshes_off: u32,
    pub node_count: u32,
    pub nodes_off: u32,
    pub cam_eye: [f32; 3],
    pub fov_deg: f32,
    pub cam_center: [f32; 3],
    pub near_z: f32,
    pub cam_up: [f32; 3],
    pub far_z: f32,
    pub sun_dir: [f32; 3],
    pub sun_intensity: f32,
    pub sun_color: [f32; 3],
    pub shadow_radius: f32,
    pub ambient_color: [f32; 3],
    pub _pad0: f32,
    pub clear_color: [f32; 3],
    pub _pad1: f32,
    pub shadow_center: [f32; 3], // Tâm hành tinh để tính bóng đổ của vành đai
    pub _pad2: f32,
}

impl Default for Scene3DHeader {
    fn default() -> Self {
        Self {
            mesh_count: 0,
            meshes_off: 0,
            node_count: 0,
            nodes_off: 0,
            cam_eye: [0.0, 1.0, 4.0],
            fov_deg: 50.0,
            cam_center: [0.0, 0.0, 0.0],
            near_z: 0.05,
            cam_up: [0.0, 1.0, 0.0],
            far_z: 5000.0,
            sun_dir: [0.8, 0.4, 0.45],
            sun_intensity: 1.8,
            sun_color: [1.0, 0.96, 0.9],
            shadow_radius: 0.0,
            ambient_color: [0.05, 0.06, 0.09],
            _pad0: 0.0,
            clear_color: [0.01, 0.01, 0.02],
            _pad1: 0.0,
            shadow_center: [0.0, 0.0, 0.0],
            _pad2: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TexDesc {
    pub offset_bytes: u64,
    pub size_bytes: u32,
    pub tex_w: u32,
    pub tex_h: u32,
    pub dxgi_format: u32,
}

/// Mô tả 1 mesh 3D nén (vertex = 24 byte: pos f32x3 + normal snorm16x4 + uv f16x2).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MeshDesc {
    pub vtx_off: u64,
    pub idx_off: u64,
    pub vtx_count: u32,
    pub idx_count: u32,
    pub flags: u32,
    pub _pad: u32,
}

/// Đỉnh 3D nén đúng 24 byte — khớp trực tiếp input layout phần cứng D3D11.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Vertex3D {
    pub pos: [f32; 3],
    pub normal: [i16; 4], // R16G16B16A16_SNORM
    pub uv: [u16; 2],     // R16G16_FLOAT
}

/// Node 3D (instance của 1 mesh + texture + transform + quay liên tục 0 JS).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Node3DDesc {
    pub mesh_index: u32,
    pub tex_index: u32, // u32::MAX nếu không có texture (màu trơn)
    pub blend_mode: u32,
    pub flags: u32,
    pub pos: [f32; 3],
    pub alpha: f32,
    pub rot_local: [f32; 3], // Euler radians (x, y, z)
    pub emissive: f32,
    pub scale: [f32; 3],
    pub roughness: f32,
    pub parent_rot: [f32; 9], // Ma trận xoay 3x3 (row-major) của chuỗi cha trong hierarchy WE
    pub metallic: f32,
    pub spin_vel: [f32; 3], // Tốc độ quay (rad/giây) quanh trục local/parent
    pub _pad0: f32,
    pub color: [f32; 3],
    pub _pad1: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct LayerDesc {
    pub tex_index: u32,
    pub blend_mode: u32,
    pub flags: u32,
    pub _pad0: u32,
    pub quad_cx: f32,
    pub quad_cy: f32,
    pub quad_w: f32,
    pub quad_h: f32,
    pub parallax_x: f32,
    pub parallax_y: f32,
    pub alpha: f32,
    pub wave_amp: f32,
    pub shake_amp: f32,
    pub rot_z: f32,
    pub tint_r: f32,
    pub tint_g: f32,
    pub tint_b: f32,
    pub _pad1: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct EmitterDesc {
    pub kind: u32,
    pub count: u32,
    pub seed: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub spread_x: f32,
    pub spread_y: f32,
    pub radius_min: f32,
    pub radius_max: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub speed: f32,
    pub size_min: f32,
    pub size_max: f32,
    pub arc_len: f32,
    pub lifetime: f32,
    pub alpha: f32,
    pub color0_r: f32,
    pub color0_g: f32,
    pub color0_b: f32,
    pub color1_r: f32,
    pub color1_g: f32,
    pub color1_b: f32,
    pub parallax: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LayerDescV1 {
    offset_bytes: u64,
    size_bytes: u32,
    tex_w: u32,
    tex_h: u32,
    dxgi_format: u32,
    flags: u32,
    quad_cx: f32,
    quad_cy: f32,
    quad_w: f32,
    quad_h: f32,
    parallax_x: f32,
    parallax_y: f32,
    alpha: f32,
    wave_amp: f32,
    shake_amp: f32,
    rot_z: f32,
}

pub const TEX_DESC_SIZE: usize = std::mem::size_of::<TexDesc>();
pub const LAYER_DESC_SIZE: usize = std::mem::size_of::<LayerDesc>();
pub const EMITTER_DESC_SIZE: usize = std::mem::size_of::<EmitterDesc>();
pub const SCENE3D_HEADER_SIZE: usize = std::mem::size_of::<Scene3DHeader>();
pub const MESH_DESC_SIZE: usize = std::mem::size_of::<MeshDesc>();
pub const VERTEX3D_SIZE: usize = std::mem::size_of::<Vertex3D>();
pub const NODE3D_DESC_SIZE: usize = std::mem::size_of::<Node3DDesc>();
const LAYER_DESC_V1_SIZE: usize = std::mem::size_of::<LayerDescV1>();

macro_rules! impl_pod_bytes {
    ($t:ty, $sz:ident) => {
        impl $t {
            pub fn to_bytes(&self) -> [u8; $sz] {
                let mut out = [0u8; $sz];
                unsafe {
                    std::ptr::copy_nonoverlapping(self as *const $t as *const u8, out.as_mut_ptr(), $sz);
                }
                out
            }
            pub fn from_bytes(raw: &[u8; $sz]) -> Self {
                unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const $t) }
            }
        }
    };
}

impl_pod_bytes!(TexDesc, TEX_DESC_SIZE);
impl_pod_bytes!(LayerDesc, LAYER_DESC_SIZE);
impl_pod_bytes!(EmitterDesc, EMITTER_DESC_SIZE);
impl_pod_bytes!(Scene3DHeader, SCENE3D_HEADER_SIZE);
impl_pod_bytes!(MeshDesc, MESH_DESC_SIZE);
impl_pod_bytes!(Vertex3D, VERTEX3D_SIZE);
impl_pod_bytes!(Node3DDesc, NODE3D_DESC_SIZE);

/// Nén `f32` sang IEEE 754 binary16 (`u16`) — dùng cho UV 3D.
pub fn f32_to_f16(v: f32) -> u16 {
    if !v.is_finite() {
        return if v.is_nan() { 0x7E00 } else if v.is_sign_negative() { 0xFC00 } else { 0x7C00 };
    }
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7C00;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - new_exp);
        return sign | ((m + 0x0000_1000) >> 13) as u16;
    }
    sign | ((new_exp as u16) << 10) | ((mant + 0x0000_1000) >> 13) as u16
}

/// Nén normal `[-1, 1]` sang `snorm16`.
pub fn f32_to_snorm16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub fn encode_header(h: &RwpsHeader) -> [u8; RWPS_HEADER_SIZE] {
    let mut buf = [0u8; RWPS_HEADER_SIZE];
    buf[0..4].copy_from_slice(&MAGIC_RWPS);
    buf[4..8].copy_from_slice(&h.version.to_le_bytes());
    buf[8..12].copy_from_slice(&h.canvas_w.to_le_bytes());
    buf[12..16].copy_from_slice(&h.canvas_h.to_le_bytes());
    buf[16..20].copy_from_slice(&h.layer_count.to_le_bytes());
    buf[20..24].copy_from_slice(&h.parallax_amt.to_le_bytes());
    buf[24..28].copy_from_slice(&h.parallax_inf.to_le_bytes());
    buf[28..32].copy_from_slice(&h.parallax_del.to_le_bytes());
    buf[32..36].copy_from_slice(&h.layers_off.to_le_bytes());
    buf[36..40].copy_from_slice(&h.tex_off.to_le_bytes());
    buf[40..44].copy_from_slice(&h.scene_flags.to_le_bytes());
    buf[44..48].copy_from_slice(&h.tex_count.to_le_bytes());
    buf[48..52].copy_from_slice(&h.textures_off.to_le_bytes());
    buf[52..56].copy_from_slice(&h.emitter_count.to_le_bytes());
    buf[56..60].copy_from_slice(&h.emitters_off.to_le_bytes());
    if h.version == VERSION_RWPS_3D {
        if let Some(s3) = h.scene3d {
            let b = s3.to_bytes();
            buf[64..64 + SCENE3D_HEADER_SIZE].copy_from_slice(&b);
        }
    }
    buf
}

pub fn parse_header(buf: &[u8; RWPS_HEADER_SIZE], file_len: u64) -> Result<RwpsHeader, String> {
    if &buf[0..4] != &MAGIC_RWPS {
        return Err("Không phải file .rwps (sai magic)".into());
    }
    let version = u32_at(buf, 4);
    if version != VERSION_RWPS_V1 && version != VERSION_RWPS && version != VERSION_RWPS_3D {
        return Err(format!("Phiên bản .rwps không hỗ trợ: {version}"));
    }
    let canvas_w = u32_at(buf, 8);
    let canvas_h = u32_at(buf, 12);
    let layer_count = u32_at(buf, 16);
    if canvas_w == 0 || canvas_h == 0 || canvas_w > 16384 || canvas_h > 16384 {
        return Err("Kích thước canvas .rwps không hợp lệ".into());
    }
    let layers_off = u32_at(buf, 32);
    let tex_off = u32_at(buf, 36);
    let parallax_amt = f32_at(buf, 20).clamp(0.0, 2.0);
    let parallax_inf = f32_at(buf, 24).clamp(0.0, 4.0);
    let parallax_del = f32_at(buf, 28).clamp(0.01, 10.0);
    let scene_flags = u32_at(buf, 40);

    if version == VERSION_RWPS_V1 {
        if layer_count == 0 || (layer_count as usize) > MAX_LAYERS {
            return Err("Số lượng layer .rwps không hợp lệ".into());
        }
        let end_layers = (layers_off as u64)
            .checked_add((layer_count as u64) * (LAYER_DESC_V1_SIZE as u64))
            .ok_or_else(|| "Tràn offset bảng layer".to_string())?;
        if (layers_off as usize) < RWPS_HEADER_SIZE || end_layers > tex_off as u64 || (tex_off as u64) > file_len {
            return Err("File .rwps bị lỗi hoặc cắt cụt".into());
        }
        return Ok(RwpsHeader {
            version,
            canvas_w,
            canvas_h,
            layer_count,
            parallax_amt,
            parallax_inf,
            parallax_del,
            layers_off,
            tex_off,
            scene_flags,
            tex_count: layer_count,
            textures_off: 0,
            emitter_count: 0,
            emitters_off: 0,
            scene3d: None,
        });
    }

    let tex_count = u32_at(buf, 44);
    let textures_off = u32_at(buf, 48);
    let emitter_count = u32_at(buf, 52);
    let emitters_off = u32_at(buf, 56);

    if version == VERSION_RWPS_3D {
        if (tex_count as usize) > MAX_TEXTURES || (emitter_count as usize) > MAX_EMITTERS {
            return Err("Số lượng texture/emitter .rwps v3 không hợp lệ".into());
        }
        let mut s3_raw = [0u8; SCENE3D_HEADER_SIZE];
        s3_raw.copy_from_slice(&buf[64..64 + SCENE3D_HEADER_SIZE]);
        let s3 = Scene3DHeader::from_bytes(&s3_raw);
        if s3.mesh_count == 0
            || (s3.mesh_count as usize) > MAX_MESHES
            || s3.node_count == 0
            || (s3.node_count as usize) > MAX_NODES_3D
        {
            return Err("Số lượng mesh/node 3D không hợp lệ".into());
        }
        let end_tex = (textures_off as u64) + (tex_count as u64) * (TEX_DESC_SIZE as u64);
        let end_mesh = (s3.meshes_off as u64) + (s3.mesh_count as u64) * (MESH_DESC_SIZE as u64);
        let end_node = (s3.nodes_off as u64) + (s3.node_count as u64) * (NODE3D_DESC_SIZE as u64);
        if (textures_off as usize) < RWPS_HEADER_SIZE
            || end_tex > file_len
            || (s3.meshes_off as usize) < RWPS_HEADER_SIZE
            || end_mesh > file_len
            || (s3.nodes_off as usize) < RWPS_HEADER_SIZE
            || end_node > file_len
            || (tex_off as u64) > file_len
        {
            return Err("File .rwps v3 bị lỗi hoặc cắt cụt".into());
        }
        return Ok(RwpsHeader {
            version,
            canvas_w,
            canvas_h,
            layer_count,
            parallax_amt,
            parallax_inf,
            parallax_del,
            layers_off,
            tex_off,
            scene_flags,
            tex_count,
            textures_off,
            emitter_count,
            emitters_off,
            scene3d: Some(s3),
        });
    }

    // v2
    if layer_count == 0 || (layer_count as usize) > MAX_LAYERS {
        return Err("Số lượng layer .rwps không hợp lệ".into());
    }
    if tex_count == 0 || (tex_count as usize) > MAX_TEXTURES || (emitter_count as usize) > MAX_EMITTERS {
        return Err("Số lượng texture/emitter .rwps không hợp lệ".into());
    }
    let end_layers = (layers_off as u64) + (layer_count as u64) * (LAYER_DESC_SIZE as u64);
    let end_tex = (textures_off as u64) + (tex_count as u64) * (TEX_DESC_SIZE as u64);
    let end_emit = (emitters_off as u64) + (emitter_count as u64) * (EMITTER_DESC_SIZE as u64);
    if (layers_off as usize) < RWPS_HEADER_SIZE
        || end_layers > textures_off as u64
        || end_tex > emitters_off as u64
        || end_emit > tex_off as u64
        || (tex_off as u64) > file_len
    {
        return Err("File .rwps v2 bị lỗi hoặc cắt cụt".into());
    }
    Ok(RwpsHeader {
        version,
        canvas_w,
        canvas_h,
        layer_count,
        parallax_amt,
        parallax_inf,
        parallax_del,
        layers_off,
        tex_off,
        scene_flags,
        tex_count,
        textures_off,
        emitter_count,
        emitters_off,
        scene3d: None,
    })
}

pub fn read_header(path: &Path) -> Result<RwpsHeader, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    if file_len < RWPS_HEADER_SIZE as u64 {
        return Err("File .rwps quá ngắn".into());
    }
    let mut buf = [0u8; RWPS_HEADER_SIZE];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    parse_header(&buf, file_len)
}

fn validate_tex(d: &TexDesc, file_len: u64) -> Result<(), String> {
    if d.dxgi_format != DXGI_BC1_UNORM && d.dxgi_format != DXGI_BC3_UNORM {
        return Err(format!("Định dạng texture không hỗ trợ: {}", d.dxgi_format));
    }
    if d.tex_w == 0 || d.tex_h == 0 || d.tex_w % 4 != 0 || d.tex_h % 4 != 0 {
        return Err("Kích thước texture BC phải chia hết cho 4".into());
    }
    let end = d.offset_bytes.checked_add(d.size_bytes as u64).ok_or_else(|| "Tràn offset texture".to_string())?;
    if d.size_bytes == 0 || d.size_bytes > MAX_TEX_BYTES || end > file_len {
        return Err("Dữ liệu texture .rwps bị lỗi hoặc vượt giới hạn file".into());
    }
    Ok(())
}

fn validate_mesh(m: &MeshDesc, file_len: u64) -> Result<(), String> {
    if m.vtx_count == 0 || m.idx_count < 3 || m.idx_count % 3 != 0 {
        return Err("Số lượng đỉnh/chỉ số mesh 3D không hợp lệ".into());
    }
    let v_bytes = (m.vtx_count as u64) * (VERTEX3D_SIZE as u64);
    let idx_stride = if (m.flags & MESH_FLAG_U32_INDEX) != 0 { 4u64 } else { 2u64 };
    let i_bytes = (m.idx_count as u64) * idx_stride;
    if v_bytes > MAX_MESH_BYTES || i_bytes > MAX_MESH_BYTES {
        return Err("Dữ liệu mesh 3D vượt quá giới hạn".into());
    }
    let v_end = m.vtx_off.checked_add(v_bytes).ok_or_else(|| "Tràn offset vertex".to_string())?;
    let i_end = m.idx_off.checked_add(i_bytes).ok_or_else(|| "Tràn offset index".to_string())?;
    if v_end > file_len || i_end > file_len {
        return Err("Dữ liệu mesh 3D vượt quá kích thước file".into());
    }
    Ok(())
}

pub struct ParsedScene {
    pub file: File,
    pub header: RwpsHeader,
    pub textures: Vec<TexDesc>,
    pub layers: Vec<LayerDesc>,
    pub emitters: Vec<EmitterDesc>,
    pub meshes: Vec<MeshDesc>,
    pub nodes3d: Vec<Node3DDesc>,
}

pub fn read_scene(path: &Path) -> Result<ParsedScene, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    if file_len < RWPS_HEADER_SIZE as u64 {
        return Err("File .rwps quá ngắn".into());
    }
    let mut buf = [0u8; RWPS_HEADER_SIZE];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let hdr = parse_header(&buf, file_len)?;

    if hdr.version == VERSION_RWPS_V1 {
        f.seek(SeekFrom::Start(hdr.layers_off as u64)).map_err(|e| e.to_string())?;
        let mut textures = Vec::with_capacity(hdr.layer_count as usize);
        let mut layers = Vec::with_capacity(hdr.layer_count as usize);
        for i in 0..hdr.layer_count {
            let mut raw = [0u8; LAYER_DESC_V1_SIZE];
            f.read_exact(&mut raw).map_err(|e| e.to_string())?;
            let v1: LayerDescV1 = unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const LayerDescV1) };
            let td = TexDesc {
                offset_bytes: v1.offset_bytes,
                size_bytes: v1.size_bytes,
                tex_w: v1.tex_w,
                tex_h: v1.tex_h,
                dxgi_format: v1.dxgi_format,
            };
            validate_tex(&td, file_len)?;
            textures.push(td);
            layers.push(LayerDesc {
                tex_index: i,
                blend_mode: if (v1.flags & LAYER_FLAG_OPAQUE) != 0 { BLEND_OPAQUE } else { BLEND_ALPHA },
                flags: v1.flags,
                _pad0: 0,
                quad_cx: v1.quad_cx,
                quad_cy: v1.quad_cy,
                quad_w: v1.quad_w,
                quad_h: v1.quad_h,
                parallax_x: v1.parallax_x,
                parallax_y: v1.parallax_y,
                alpha: v1.alpha,
                wave_amp: v1.wave_amp,
                shake_amp: v1.shake_amp,
                rot_z: v1.rot_z,
                tint_r: 1.0,
                tint_g: 1.0,
                tint_b: 1.0,
                _pad1: 0.0,
            });
        }
        return Ok(ParsedScene {
            file: f,
            header: hdr,
            textures,
            layers,
            emitters: Vec::new(),
            meshes: Vec::new(),
            nodes3d: Vec::new(),
        });
    }

    if hdr.version == VERSION_RWPS_3D {
        let s3 = hdr.scene3d.unwrap();
        f.seek(SeekFrom::Start(hdr.textures_off as u64)).map_err(|e| e.to_string())?;
        let mut textures = Vec::with_capacity(hdr.tex_count as usize);
        for _ in 0..hdr.tex_count {
            let mut raw = [0u8; TEX_DESC_SIZE];
            f.read_exact(&mut raw).map_err(|e| e.to_string())?;
            let td = TexDesc::from_bytes(&raw);
            validate_tex(&td, file_len)?;
            textures.push(td);
        }

        f.seek(SeekFrom::Start(s3.meshes_off as u64)).map_err(|e| e.to_string())?;
        let mut meshes = Vec::with_capacity(s3.mesh_count as usize);
        for _ in 0..s3.mesh_count {
            let mut raw = [0u8; MESH_DESC_SIZE];
            f.read_exact(&mut raw).map_err(|e| e.to_string())?;
            let md = MeshDesc::from_bytes(&raw);
            validate_mesh(&md, file_len)?;
            meshes.push(md);
        }

        f.seek(SeekFrom::Start(s3.nodes_off as u64)).map_err(|e| e.to_string())?;
        let mut nodes3d = Vec::with_capacity(s3.node_count as usize);
        for _ in 0..s3.node_count {
            let mut raw = [0u8; NODE3D_DESC_SIZE];
            f.read_exact(&mut raw).map_err(|e| e.to_string())?;
            let nd = Node3DDesc::from_bytes(&raw);
            if nd.mesh_index >= s3.mesh_count {
                return Err("mesh_index 3D vượt giới hạn".into());
            }
            if nd.tex_index != u32::MAX && nd.tex_index >= hdr.tex_count {
                return Err("tex_index 3D vượt giới hạn".into());
            }
            nodes3d.push(nd);
        }

        return Ok(ParsedScene {
            file: f,
            header: hdr,
            textures,
            layers: Vec::new(),
            emitters: Vec::new(),
            meshes,
            nodes3d,
        });
    }

    // v2
    f.seek(SeekFrom::Start(hdr.layers_off as u64)).map_err(|e| e.to_string())?;
    let mut layers = Vec::with_capacity(hdr.layer_count as usize);
    for _ in 0..hdr.layer_count {
        let mut raw = [0u8; LAYER_DESC_SIZE];
        f.read_exact(&mut raw).map_err(|e| e.to_string())?;
        let d = LayerDesc::from_bytes(&raw);
        if d.tex_index >= hdr.tex_count {
            return Err("tex_index vượt giới hạn".into());
        }
        layers.push(d);
    }

    f.seek(SeekFrom::Start(hdr.textures_off as u64)).map_err(|e| e.to_string())?;
    let mut textures = Vec::with_capacity(hdr.tex_count as usize);
    for _ in 0..hdr.tex_count {
        let mut raw = [0u8; TEX_DESC_SIZE];
        f.read_exact(&mut raw).map_err(|e| e.to_string())?;
        let td = TexDesc::from_bytes(&raw);
        validate_tex(&td, file_len)?;
        textures.push(td);
    }

    f.seek(SeekFrom::Start(hdr.emitters_off as u64)).map_err(|e| e.to_string())?;
    let mut emitters = Vec::with_capacity(hdr.emitter_count as usize);
    for _ in 0..hdr.emitter_count {
        let mut raw = [0u8; EMITTER_DESC_SIZE];
        f.read_exact(&mut raw).map_err(|e| e.to_string())?;
        emitters.push(EmitterDesc::from_bytes(&raw));
    }

    Ok(ParsedScene {
        file: f,
        header: hdr,
        textures,
        layers,
        emitters,
        meshes: Vec::new(),
        nodes3d: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_v2_roundtrip() {
        let h = RwpsHeader {
            version: VERSION_RWPS,
            canvas_w: 3840,
            canvas_h: 2160,
            layer_count: 2,
            parallax_amt: 0.15,
            parallax_inf: 0.2,
            parallax_del: 1.0,
            layers_off: 4096,
            tex_off: 8192,
            scene_flags: SCENE_FLAG_SNOW,
            tex_count: 1,
            textures_off: 4096 + (2 * LAYER_DESC_SIZE as u32),
            emitter_count: 3,
            emitters_off: 4096 + (2 * LAYER_DESC_SIZE as u32) + TEX_DESC_SIZE as u32,
            scene3d: None,
        };
        let bytes = encode_header(&h);
        let p = parse_header(&bytes, 16384).unwrap();
        assert_eq!(p.version, VERSION_RWPS);
        assert_eq!(p.tex_count, 1);
        assert_eq!(p.emitter_count, 3);
    }

    #[test]
    fn header_v3_roundtrip() {
        assert_eq!(VERTEX3D_SIZE, 24);
        assert_eq!(MESH_DESC_SIZE, 32);
        let s3 = Scene3DHeader {
            mesh_count: 4,
            meshes_off: 4096 + TEX_DESC_SIZE as u32,
            node_count: 5,
            nodes_off: 4096 + TEX_DESC_SIZE as u32 + 4 * MESH_DESC_SIZE as u32,
            ..Default::default()
        };
        let h = RwpsHeader {
            version: VERSION_RWPS_3D,
            canvas_w: 1920,
            canvas_h: 1080,
            layer_count: 0,
            parallax_amt: 0.15,
            parallax_inf: 0.2,
            parallax_del: 1.0,
            layers_off: 4096,
            tex_off: 8192,
            scene_flags: 0,
            tex_count: 1,
            textures_off: 4096,
            emitter_count: 0,
            emitters_off: 0,
            scene3d: Some(s3),
        };
        let bytes = encode_header(&h);
        let p = parse_header(&bytes, 65536).unwrap();
        assert_eq!(p.version, VERSION_RWPS_3D);
        assert_eq!(p.scene3d.unwrap().mesh_count, 4);
        assert_eq!(p.scene3d.unwrap().node_count, 5);
    }
}
