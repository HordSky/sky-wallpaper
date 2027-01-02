//! Quét thư mục Workshop Wallpaper Engine (`431960`) và chuyển đổi `scene.pkg`
//! sang định dạng `.rwps` (Sky Scene v1: BC1/BC3 tight alpha-bbox crop, giữ nguyên
//! độ nét gốc, sẵn sàng chạy GPU thuần dưới 10 MB RAM thật trong `rwp-player`).

use rwp_common::paths;
use rwp_common::rwps::{
    encode_header, f32_to_f16, f32_to_snorm16, EmitterDesc, LayerDesc, MeshDesc, Node3DDesc,
    RwpsHeader, Scene3DHeader, TexDesc, Vertex3D, BLEND_ADDITIVE, BLEND_ALPHA, BLEND_MULTIPLY,
    BLEND_OPAQUE, DXGI_BC1_UNORM, DXGI_BC3_UNORM, EMITTER_CURSOR_TRAIL, EMITTER_SPRITE,
    EMITTER_STREAK, EMITTER_VORTEX_ARC, LAYER_FLAG_BLUR, LAYER_FLAG_FILMGRAIN,
    LAYER_FLAG_GODRAYS, LAYER_FLAG_HOVER_SCALE, LAYER_FLAG_OPAQUE, LAYER_FLAG_PULSE,
    LAYER_FLAG_SCROLL, LAYER_FLAG_WAVE, MAX_EMITTERS, MAX_LAYERS, MAX_MESHES, MAX_NODES_3D,
    MAX_TEXTURES,
    MESH_FLAG_U32_INDEX, NODE3D_FLAG_ALPHA_CUTOUT, NODE3D_FLAG_DOUBLE_SIDED,
    NODE3D_FLAG_NO_DEPTH_WRITE, NODE3D_FLAG_RING, NODE3D_FLAG_RING_SHADOW, NODE3D_FLAG_SKYBOX, NODE3D_FLAG_UNLIT,
    RWPS_HEADER_SIZE, SCENE_FLAG_TRAIL, VERSION_RWPS, VERSION_RWPS_3D, VERTEX3D_SIZE,
};
use rwp_common::AppSettings;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct WeItem {
    pub id: String,
    pub title: String,
    pub pkg_path: PathBuf,
    pub pkg_bytes: u64,
    pub preview_path: Option<PathBuf>,
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub has_parallax: bool,
    pub obj_count: usize,
    pub effect_count: usize,
    pub particle_count: usize,
    pub compat_summary: String,
    pub is_3d_scene: bool,
    pub output_path: PathBuf,
    pub imported: bool,
}

#[derive(Debug, Clone)]
pub struct WeConvertStats {
    pub output_path: PathBuf,
    pub layers: usize,
    pub unique_textures: usize,
    pub emitters: usize,
    pub original_vram_bytes: u64,
    pub rwps_vram_bytes: u64,
    pub output_bytes: u64,
    pub is_video: bool,
}

#[derive(Clone, Copy)]
struct PkgEntry {
    offset: u32,
    size: u32,
}

struct PkgArchive {
    file: File,
    base: u64,
    entries: HashMap<String, PkgEntry>,
}

impl PkgArchive {
    fn open(path: &Path) -> Result<Self, String> {
        let mut f = File::open(path).map_err(|e| format!("Không mở được {}: {e}", path.display()))?;
        let mlen = read_u32_le(&mut f)? as usize;
        if mlen == 0 || mlen > 32 {
            return Err("Header .pkg không hợp lệ".into());
        }
        let mut magic = vec![0u8; mlen];
        f.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if !magic.starts_with(b"PKG") {
            return Err("Không phải file .pkg của Wallpaper Engine".into());
        }
        let count = read_u32_le(&mut f)? as usize;
        if count > 20_000 {
            return Err("Số lượng file trong .pkg quá lớn".into());
        }
        let mut entries = HashMap::with_capacity(count);
        for _ in 0..count {
            let nlen = read_u32_le(&mut f)? as usize;
            if nlen > 2048 {
                return Err("Tên file trong .pkg không hợp lệ".into());
            }
            let mut name_buf = vec![0u8; nlen];
            f.read_exact(&mut name_buf).map_err(|e| e.to_string())?;
            let name = String::from_utf8_lossy(&name_buf).replace('\\', "/");
            let offset = read_u32_le(&mut f)?;
            let size = read_u32_le(&mut f)?;
            entries.insert(name, PkgEntry { offset, size });
        }
        let base = f.stream_position().map_err(|e| e.to_string())?;
        Ok(Self { file: f, base, entries })
    }

    fn read_entry(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let key = name.replace('\\', "/");
        let e = *self
            .entries
            .get(&key)
            .ok_or_else(|| format!("Thiếu entry: {key}"))?;
        if e.size > (256 << 20) {
            return Err(format!("Entry quá lớn: {key}"));
        }
        self.file
            .seek(SeekFrom::Start(self.base + e.offset as u64))
            .map_err(|err| err.to_string())?;
        let mut buf = vec![0u8; e.size as usize];
        self.file.read_exact(&mut buf).map_err(|err| err.to_string())?;
        Ok(buf)
    }

    fn has_entry(&self, name: &str) -> bool {
        self.entries.contains_key(&name.replace('\\', "/"))
    }
}

fn read_u32_le(f: &mut File) -> Result<u32, String> {
    let mut b = [0u8; 4];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u32::from_le_bytes(b))
}

fn i32_at(b: &[u8], o: usize) -> i32 {
    if o + 4 > b.len() {
        return 0;
    }
    i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Tự động dò thư mục Steam Workshop `431960` của Wallpaper Engine trên các ổ đĩa.
pub fn detect_we_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        for letter in b'C'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let candidates = [
                format!(r"{root}Program Files (x86)\Steam\steamapps\workshop\content\431960"),
                format!(r"{root}Program Files\Steam\steamapps\workshop\content\431960"),
                format!(r"{root}SteamLibrary\steamapps\workshop\content\431960"),
                format!(r"{root}Steam\steamapps\workshop\content\431960"),
                format!(r"{root}Games\Steam\steamapps\workshop\content\431960"),
            ];
            for c in candidates {
                let p = PathBuf::from(c);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for rel in [
                ".local/share/Steam/steamapps/workshop/content/431960",
                ".steam/steam/steamapps/workshop/content/431960",
            ] {
                let p = home.join(rel);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        None
    }
}

pub fn sanitize_name(title: &str, fallback_id: &str) -> String {
    let mut out = String::with_capacity(title.len().min(64));
    for c in title.chars() {
        if out.chars().count() >= 48 {
            break;
        }
        let bad = matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control();
        if !bad {
            out.push(c);
        }
    }
    let trimmed = out.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("we_{fallback_id}")
    } else {
        format!("{trimmed}_{fallback_id}")
    }
}

/// Quét toàn bộ thư mục Workshop WE và liệt kê các scene có `scene.pkg`.
pub fn scan_we_dir(dir: &Path) -> Result<Vec<WeItem>, String> {
    if !dir.is_dir() {
        return Err(format!("Không tìm thấy thư mục: {}", dir.display()));
    }
    let rd = fs::read_dir(dir).map_err(|e| format!("Không đọc được thư mục WE: {e}"))?;
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let sub = entry.path();
        if !sub.is_dir() {
            continue;
        }
        let pkg_path = sub.join("scene.pkg");
        if !pkg_path.is_file() {
            continue;
        }
        let id = sub
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let pkg_bytes = fs::metadata(&pkg_path).map(|m| m.len()).unwrap_or(0);

        let mut title = id.clone();
        let mut preview_path = None;
        let proj_path = sub.join("project.json");
        if let Ok(txt) = fs::read_to_string(&proj_path) {
            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                if let Some(t) = v.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    title = t.to_string();
                }
                if let Some(prev) = v.get("preview").and_then(Value::as_str) {
                    let pp = sub.join(prev);
                    if pp.is_file() {
                        preview_path = Some(pp);
                    }
                }
            }
        }
        if preview_path.is_none() {
            for name in ["preview.jpg", "preview.png", "preview.gif"] {
                let p = sub.join(name);
                if p.is_file() {
                    preview_path = Some(p);
                    break;
                }
            }
        }

        let (mut canvas_w, mut canvas_h) = (0u32, 0u32);
        let mut has_parallax = false;
        let mut obj_count = 0usize;
        let mut effect_count = 0usize;
        let mut particle_count = 0usize;
        let mut puppet_count = 0usize;
        let mut script_count = 0usize;
        let mut has_mdl_3d = false;
        let mut is_3d_scene = false;
        if let Ok(mut pkg) = PkgArchive::open(&pkg_path) {
            for k in pkg.entries.keys() {
                if k.ends_with(".mdl") {
                    if k.contains("puppet") {
                        puppet_count += 1;
                    } else {
                        has_mdl_3d = true;
                    }
                }
            }
            if let Ok(sj) = pkg.read_entry("scene.json") {
                if let Ok(jtxt) = std::str::from_utf8(&sj) {
                    script_count = jtxt.matches("\"script\"").count();
                }
                if let Ok(s) = serde_json::from_slice::<Value>(&sj) {
                    if let Some(gen) = s.get("general") {
                        has_parallax = json_bool(gen.get("cameraparallax"), false);
                        if let Some(ortho) = gen.get("orthogonalprojection") {
                            canvas_w = json_f32(ortho.get("width"), 0.0) as u32;
                            canvas_h = json_f32(ortho.get("height"), 0.0) as u32;
                        }
                    }
                    if canvas_w == 0 || canvas_h == 0 {
                        is_3d_scene = true;
                    }
                    if let Some(objs) = s.get("objects").and_then(Value::as_array) {
                        obj_count = objs.len();
                        for o in objs {
                            if let Some(effs) = o.get("effects").and_then(Value::as_array) {
                                effect_count += effs.len();
                            }
                            if o.get("particle").is_some() {
                                particle_count += 1;
                            }
                        }
                    }
                }
            }
        }
        let mut parts = Vec::new();
        if puppet_count > 0 {
            parts.push(format!("{puppet_count} puppet"));
        }
        if has_mdl_3d {
            parts.push("model 3D".to_string());
        }
        if script_count > 10 {
            parts.push(format!("{script_count} script JS"));
        } else if script_count > 0 {
            parts.push(format!("{script_count} script"));
        }
        let compat_summary = if is_3d_scene {
            format!("Scene 3D (.rwps v3 native): {}", parts.join(" · "))
        } else if script_count > 30 || has_mdl_3d {
            format!("Tương thích một phần: {}", parts.join(" · "))
        } else if !parts.is_empty() {
            format!("Hỗ trợ tốt: {}", parts.join(" · "))
        } else {
            "Hỗ trợ đầy đủ (.rwps / .rwp GPU)".to_string()
        };

        let stem = sanitize_name(&title, &id);
        let rwps_out = paths::cache_dir().join(format!("{stem}.rwps"));
        let rwp_out = paths::cache_dir().join(format!("{stem}.rwp"));
        let (output_path, imported) = if rwp_out.is_file() {
            (rwp_out, true)
        } else {
            let imp = rwps_out.is_file();
            (rwps_out, imp)
        };

        items.push(WeItem {
            id,
            title,
            pkg_path,
            pkg_bytes,
            preview_path,
            canvas_w,
            canvas_h,
            has_parallax,
            obj_count,
            effect_count,
            particle_count,
            compat_summary,
            is_3d_scene,
            output_path,
            imported,
        });
    }
    // Ưu tiên scene có parallax lên đầu, sau đó theo dung lượng giảm dần.
    items.sort_by(|a, b| b.has_parallax.cmp(&a.has_parallax).then_with(|| b.pkg_bytes.cmp(&a.pkg_bytes)));
    Ok(items)
}

fn json_bool(v: Option<&Value>, default: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(m)) => m.get("value").and_then(Value::as_bool).unwrap_or(default),
        _ => default,
    }
}

fn json_f32(v: Option<&Value>, default: f32) -> f32 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default as f64) as f32,
        Some(Value::String(s)) => s.trim().parse::<f32>().unwrap_or(default),
        Some(Value::Object(m)) => json_f32(m.get("value"), default),
        _ => default,
    }
}

fn json_vec2(v: Option<&Value>, default: [f32; 2]) -> [f32; 2] {
    match v {
        Some(Value::String(s)) => {
            let mut it = s.split_whitespace().filter_map(|p| p.parse::<f32>().ok());
            [it.next().unwrap_or(default[0]), it.next().unwrap_or(default[1])]
        }
        Some(Value::Object(m)) => json_vec2(m.get("value"), default),
        _ => default,
    }
}

fn json_vec3(v: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
    match v {
        Some(Value::String(s)) => {
            let mut it = s.split_whitespace().filter_map(|p| p.parse::<f32>().ok());
            [
                it.next().unwrap_or(default[0]),
                it.next().unwrap_or(default[1]),
                it.next().unwrap_or(default[2]),
            ]
        }
        Some(Value::Object(m)) => json_vec3(m.get("value"), default),
        _ => default,
    }
}

fn lz4_decompress(src: &[u8], dst_len: usize) -> Vec<u8> {
    let mut dst = Vec::with_capacity(dst_len.min(64 << 20));
    let mut sp = 0usize;
    while sp < src.len() && dst.len() < dst_len {
        let token = src[sp] as usize;
        sp += 1;
        let mut lit_len = token >> 4;
        if lit_len == 15 {
            while sp < src.len() {
                let b = src[sp] as usize;
                sp += 1;
                lit_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        let end = (sp + lit_len).min(src.len());
        dst.extend_from_slice(&src[sp..end]);
        sp = end;
        if dst.len() >= dst_len || sp + 2 > src.len() {
            break;
        }
        let offset = (src[sp] as usize) | ((src[sp + 1] as usize) << 8);
        sp += 2;
        if offset == 0 || offset > dst.len() {
            break;
        }
        let mut match_len = (token & 0x0F) + 4;
        if (token & 0x0F) == 15 {
            while sp < src.len() {
                let b = src[sp] as usize;
                sp += 1;
                match_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        for _ in 0..match_len {
            if dst.len() >= dst_len {
                break;
            }
            let idx = dst.len() - offset;
            let b = dst[idx];
            dst.push(b);
        }
    }
    dst.resize(dst_len, 0);
    dst
}

#[inline]
fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

#[inline]
fn unpack_rgb565(c: u16) -> (i32, i32, i32) {
    let r = ((c >> 11) & 31) as i32;
    let g = ((c >> 5) & 63) as i32;
    let b = (c & 31) as i32;
    ((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2))
}

fn encode_bc1_block(rgba: &[u8], stride: usize, bx: usize, by: usize, w: usize, h: usize, out: &mut [u8]) {
    let mut px = [(0i32, 0i32, 0i32); 16];
    let mut min_lum = i32::MAX;
    let mut max_lum = i32::MIN;
    let mut p_min = (0i32, 0i32, 0i32);
    let mut p_max = (0i32, 0i32, 0i32);
    for ly in 0..4 {
        let y = (by * 4 + ly).min(h - 1);
        for lx in 0..4 {
            let x = (bx * 4 + lx).min(w - 1);
            let i = y * stride + x * 4;
            let (r, g, b) = (rgba[i] as i32, rgba[i + 1] as i32, rgba[i + 2] as i32);
            px[ly * 4 + lx] = (r, g, b);
            let lum = r * 3 + g * 6 + b;
            if lum < min_lum { min_lum = lum; p_min = (r, g, b); }
            if lum > max_lum { max_lum = lum; p_max = (r, g, b); }
        }
    }
    let mut c0 = pack_rgb565(p_max.0.clamp(0, 255) as u8, p_max.1.clamp(0, 255) as u8, p_max.2.clamp(0, 255) as u8);
    let mut c1 = pack_rgb565(p_min.0.clamp(0, 255) as u8, p_min.1.clamp(0, 255) as u8, p_min.2.clamp(0, 255) as u8);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let pal = if c0 > c1 {
        [
            p0,
            p1,
            ((2 * p0.0 + p1.0) / 3, (2 * p0.1 + p1.1) / 3, (2 * p0.2 + p1.2) / 3),
            ((p0.0 + 2 * p1.0) / 3, (p0.1 + 2 * p1.1) / 3, (p0.2 + 2 * p1.2) / 3),
        ]
    } else {
        [p0, p1, ((p0.0 + p1.0) / 2, (p0.1 + p1.1) / 2, (p0.2 + p1.2) / 2), p1]
    };
    let mut bits = 0u32;
    for (k, &(r, g, b)) in px.iter().enumerate() {
        let mut best = 0u32;
        let mut best_d = i32::MAX;
        for (pi, &pc) in pal.iter().enumerate() {
            let dr = r - pc.0; let dg = g - pc.1; let db = b - pc.2;
            let d = dr * dr * 3 + dg * dg * 6 + db * db;
            if d < best_d {
                best_d = d;
                best = pi as u32;
            }
        }
        bits |= best << (k * 2);
    }
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&bits.to_le_bytes());
}

fn encode_bc3_block(rgba: &[u8], stride: usize, bx: usize, by: usize, w: usize, h: usize, out: &mut [u8]) {
    let (mut a_min, mut a_max) = (255u8, 0u8);
    let mut al = [0u8; 16];
    for ly in 0..4 {
        let y = (by * 4 + ly).min(h - 1);
        for lx in 0..4 {
            let x = (bx * 4 + lx).min(w - 1);
            let a = rgba[y * stride + x * 4 + 3];
            al[ly * 4 + lx] = a;
            a_min = a_min.min(a);
            a_max = a_max.max(a);
        }
    }
    out[0] = a_max;
    out[1] = a_min;
    let mut apal = [0i32; 8];
    apal[0] = a_max as i32;
    apal[1] = a_min as i32;
    if a_max > a_min {
        for k in 1..=6 {
            apal[k + 1] = ((7 - k as i32) * a_max as i32 + k as i32 * a_min as i32) / 7;
        }
    } else {
        for k in 1..=4 {
            apal[k + 1] = ((5 - k as i32) * a_max as i32 + k as i32 * a_min as i32) / 5;
        }
        apal[6] = 0;
        apal[7] = 255;
    }
    let mut abits = 0u64;
    for (k, &av) in al.iter().enumerate() {
        let mut best = 0u64;
        let mut best_d = i32::MAX;
        for (pi, &pa) in apal.iter().enumerate() {
            let d = (av as i32 - pa).abs();
            if d < best_d {
                best_d = d;
                best = pi as u64;
            }
        }
        abits |= best << (k * 3);
    }
    out[2..8].copy_from_slice(&abits.to_le_bytes()[0..6]);

    let (mut min_r, mut min_g, mut min_b) = (255i32, 255i32, 255i32);
    let (mut max_r, mut max_g, mut max_b) = (0i32, 0i32, 0i32);
    let mut any_op = false;
    let mut px = [(0i32, 0i32, 0i32); 16];
    for ly in 0..4 {
        let y = (by * 4 + ly).min(h - 1);
        for lx in 0..4 {
            let x = (bx * 4 + lx).min(w - 1);
            let i = y * stride + x * 4;
            let (r, g, b, a) = (rgba[i] as i32, rgba[i + 1] as i32, rgba[i + 2] as i32, rgba[i + 3]);
            px[ly * 4 + lx] = (r, g, b);
            if a > 4 {
                any_op = true;
                min_r = min_r.min(r); min_g = min_g.min(g); min_b = min_b.min(b);
                max_r = max_r.max(r); max_g = max_g.max(g); max_b = max_b.max(b);
            }
        }
    }
    if !any_op {
        out[8..16].fill(0);
        return;
    }
    let mut c0 = pack_rgb565(max_r as u8, max_g as u8, max_b as u8);
    let mut c1 = pack_rgb565(min_r as u8, min_g as u8, min_b as u8);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let pal = [
        p0,
        p1,
        ((2 * p0.0 + p1.0) / 3, (2 * p0.1 + p1.1) / 3, (2 * p0.2 + p1.2) / 3),
        ((p0.0 + 2 * p1.0) / 3, (p0.1 + 2 * p1.1) / 3, (p0.2 + 2 * p1.2) / 3),
    ];
    let mut bits = 0u32;
    for (k, &(r, g, b)) in px.iter().enumerate() {
        let mut best = 0u32;
        let mut best_d = i32::MAX;
        for (pi, &pc) in pal.iter().enumerate() {
            let dr = r - pc.0; let dg = g - pc.1; let db = b - pc.2;
            let d = dr * dr * 3 + dg * dg * 6 + db * db;
            if d < best_d {
                best_d = d;
                best = pi as u32;
            }
        }
        bits |= best << (k * 2);
    }
    out[8..10].copy_from_slice(&c0.to_le_bytes());
    out[10..12].copy_from_slice(&c1.to_le_bytes());
    out[12..16].copy_from_slice(&bits.to_le_bytes());
}

fn bc3_block_has_alpha(blk: &[u8]) -> bool {
    let a0 = blk[0];
    let a1 = blk[1];
    if a0 > 2 || a1 > 2 {
        return true;
    }
    if a0 <= a1 {
        let mut abits = 0u64;
        for i in 0..6 {
            abits |= (blk[2 + i] as u64) << (i * 8);
        }
        for k in 0..16 {
            if ((abits >> (k * 3)) & 7) == 7 {
                return true;
            }
        }
    }
    false
}

struct ConvertedTex {
    blob: Vec<u8>,
    cw: u32,
    ch: u32,
    iw: u32,
    ih: u32,
    cx0: u32,
    cy0: u32,
    dxgi_fmt: u32,
    orig_vram: u64,
    has_trans: bool,
    /// Khi đã ghép lại bằng puppet mesh `.mdl`: (center_x, center_y, width, height) theo tọa độ cục bộ object.
    mesh_bounds: Option<(f32, f32, f32, f32)>,
}

fn decode_bc_to_rgba(src: &[u8], w: usize, h: usize, is_bc3: bool) -> Vec<u8> {
    let bx_cnt = w / 4;
    let by_cnt = h / 4;
    let bpb = if is_bc3 { 16usize } else { 8usize };
    let mut out = vec![0u8; w * h * 4];
    for by in 0..by_cnt {
        for bx in 0..bx_cnt {
            let off = (by * bx_cnt + bx) * bpb;
            if off + bpb > src.len() {
                continue;
            }
            let blk = &src[off..off + bpb];
            let mut alphas = [255u8; 16];
            let cblk = if is_bc3 {
                let a0 = blk[0];
                let a1 = blk[1];
                let mut ap = [0u8; 8];
                ap[0] = a0;
                ap[1] = a1;
                if a0 > a1 {
                    for k in 1..=6 {
                        ap[k + 1] = (((7 - k as i32) * a0 as i32 + k as i32 * a1 as i32) / 7) as u8;
                    }
                } else {
                    for k in 1..=4 {
                        ap[k + 1] = (((5 - k as i32) * a0 as i32 + k as i32 * a1 as i32) / 5) as u8;
                    }
                    ap[6] = 0;
                    ap[7] = 255;
                }
                let mut abits = 0u64;
                for i in 0..6 {
                    abits |= (blk[2 + i] as u64) << (i * 8);
                }
                for k in 0..16 {
                    alphas[k] = ap[((abits >> (k * 3)) & 7) as usize];
                }
                &blk[8..16]
            } else {
                blk
            };
            let c0 = u16::from_le_bytes([cblk[0], cblk[1]]);
            let c1 = u16::from_le_bytes([cblk[2], cblk[3]]);
            let p0 = unpack_rgb565(c0);
            let p1 = unpack_rgb565(c1);
            let pal = if c0 > c1 || is_bc3 {
                [
                    (p0.0 as u8, p0.1 as u8, p0.2 as u8, 255u8),
                    (p1.0 as u8, p1.1 as u8, p1.2 as u8, 255u8),
                    (((2 * p0.0 + p1.0) / 3) as u8, ((2 * p0.1 + p1.1) / 3) as u8, ((2 * p0.2 + p1.2) / 3) as u8, 255u8),
                    (((p0.0 + 2 * p1.0) / 3) as u8, ((p0.1 + 2 * p1.1) / 3) as u8, ((p0.2 + 2 * p1.2) / 3) as u8, 255u8),
                ]
            } else {
                [
                    (p0.0 as u8, p0.1 as u8, p0.2 as u8, 255u8),
                    (p1.0 as u8, p1.1 as u8, p1.2 as u8, 255u8),
                    (((p0.0 + p1.0) / 2) as u8, ((p0.1 + p1.1) / 2) as u8, ((p0.2 + p1.2) / 2) as u8, 255u8),
                    (0u8, 0u8, 0u8, 0u8),
                ]
            };
            let bits = u32::from_le_bytes([cblk[4], cblk[5], cblk[6], cblk[7]]);
            for ly in 0..4 {
                for lx in 0..4 {
                    let k = ly * 4 + lx;
                    let col = pal[((bits >> (k * 2)) & 3) as usize];
                    let di = ((by * 4 + ly) * w + (bx * 4 + lx)) * 4;
                    out[di] = col.0;
                    out[di + 1] = col.1;
                    out[di + 2] = col.2;
                    out[di + 3] = if is_bc3 { alphas[k] } else { col.3 };
                }
            }
        }
    }
    out
}

fn sample_rgba_bilinear(src: &[u8], sw: usize, sh: usize, u: f32, v: f32) -> [f32; 4] {
    let fx = (u * (sw as f32 - 1.0)).clamp(0.0, (sw.saturating_sub(1)) as f32);
    let fy = (v * (sh as f32 - 1.0)).clamp(0.0, (sh.saturating_sub(1)) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(sw - 1);
    let y1 = (y0 + 1).min(sh - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let px = |x: usize, y: usize| -> [f32; 4] {
        let i = (y * sw + x) * 4;
        [src[i] as f32, src[i + 1] as f32, src[i + 2] as f32, src[i + 3] as f32]
    };
    let c00 = px(x0, y0);
    let c10 = px(x1, y0);
    let c01 = px(x0, y1);
    let c11 = px(x1, y1);
    let mut o = [0.0f32; 4];
    for ch in 0..4 {
        let top = c00[ch] + (c10[ch] - c00[ch]) * tx;
        let bot = c01[ch] + (c11[ch] - c01[ch]) * tx;
        o[ch] = top + (bot - top) * ty;
    }
    o
}

/// Giải mã mesh puppet `MDLV0023` và rasterize về tư thế gốc (rest pose) để ghép
/// toàn bộ mắt, tóc, tay, chân rời rạc trong texture atlas về đúng vị trí 100%!
fn rasterize_puppet_mdl(
    mdl: &[u8],
    atlas: &[u8],
    atlas_w: usize,
    atlas_h: usize,
) -> Option<(Vec<u8>, usize, usize, (f32, f32, f32, f32))> {
    if mdl.len() < 80 || !mdl.starts_with(b"MDLV0023") {
        return None;
    }
    // Bỏ qua magic(9) + v0(4) + f0(4) + f1(4) = 21, rồi tìm '\0' kết thúc tên material.
    let nul_pos = mdl.iter().skip(21).position(|&b| b == 0)? + 21;
    let vfmt_off = nul_pos + 1 + 28;
    if vfmt_off + 8 > mdl.len() {
        return None;
    }
    let vfmt = u32::from_le_bytes([mdl[vfmt_off], mdl[vfmt_off + 1], mdl[vfmt_off + 2], mdl[vfmt_off + 3]]);
    let vlen = u32::from_le_bytes([mdl[vfmt_off + 4], mdl[vfmt_off + 5], mdl[vfmt_off + 6], mdl[vfmt_off + 7]]) as usize;
    let vstart = vfmt_off + 8;
    if vfmt != 0x0180_000F || vstart + vlen + 4 > mdl.len() || vlen % 80 != 0 {
        return None;
    }
    let vcount = vlen / 80;
    let ilen_off = vstart + vlen;
    let ilen = u32::from_le_bytes([mdl[ilen_off], mdl[ilen_off + 1], mdl[ilen_off + 2], mdl[ilen_off + 3]]) as usize;
    let istart = ilen_off + 4;
    if istart + ilen > mdl.len() || ilen < 6 || ilen % 6 != 0 {
        return None;
    }
    let f32_at_b = |o: usize| f32::from_le_bytes([mdl[o], mdl[o + 1], mdl[o + 2], mdl[o + 3]]);
    let mut verts = Vec::with_capacity(vcount);
    let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
    let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
    for vi in 0..vcount {
        let o = vstart + vi * 80;
        let x = f32_at_b(o);
        let y = f32_at_b(o + 4);
        let u = f32_at_b(o + 72);
        let v = f32_at_b(o + 76);
        if x.is_finite() && y.is_finite() && u.is_finite() && v.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        verts.push((x, y, u, v));
    }
    let bw = (max_x - min_x).max(4.0);
    let bh = (max_y - min_y).max(4.0);
    let out_w = (bw.ceil() as usize).clamp(4, 4096);
    let out_h = (bh.ceil() as usize).clamp(4, 4096);
    let sx = (out_w as f32) / bw;
    let sy = (out_h as f32) / bh;

    let mut dst = vec![0u8; out_w * out_h * 4];
    let tri_count = ilen / 6;
    for ti in 0..tri_count {
        let io = istart + ti * 6;
        let i0 = u16::from_le_bytes([mdl[io], mdl[io + 1]]) as usize;
        let i1 = u16::from_le_bytes([mdl[io + 2], mdl[io + 3]]) as usize;
        let i2 = u16::from_le_bytes([mdl[io + 4], mdl[io + 5]]) as usize;
        if i0 >= vcount || i1 >= vcount || i2 >= vcount {
            continue;
        }
        let v0 = verts[i0];
        let v1 = verts[i1];
        let v2 = verts[i2];
        // Chuyển tọa độ WE (Y hướng lên) -> pixel ảnh (Y hướng xuống)
        let x0 = (v0.0 - min_x) * sx;
        let y0 = (max_y - v0.1) * sy;
        let x1 = (v1.0 - min_x) * sx;
        let y1 = (max_y - v1.1) * sy;
        let x2 = (v2.0 - min_x) * sx;
        let y2 = (max_y - v2.1) * sy;

        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if area.abs() < 1e-4 {
            continue;
        }
        let inv_a = 1.0 / area;
        let bx0 = (x0.min(x1).min(x2).floor() as i32).max(0) as usize;
        let by0 = (y0.min(y1).min(y2).floor() as i32).max(0) as usize;
        let bx1 = (x0.max(x1).max(x2).ceil() as i32).min(out_w as i32 - 1) as usize;
        let by1 = (y0.max(y1).max(y2).ceil() as i32).min(out_h as i32 - 1) as usize;

        for py in by0..=by1 {
            let cy = py as f32 + 0.5;
            for px in bx0..=bx1 {
                let cx = px as f32 + 0.5;
                let w0 = ((x1 - cx) * (y2 - cy) - (x2 - cx) * (y1 - cy)) * inv_a;
                let w1 = ((x2 - cx) * (y0 - cy) - (x0 - cx) * (y2 - cy)) * inv_a;
                let w2 = 1.0 - w0 - w1;
                if w0 < -0.002 || w1 < -0.002 || w2 < -0.002 {
                    continue;
                }
                let u = w0 * v0.2 + w1 * v1.2 + w2 * v2.2;
                let v = w0 * v0.3 + w1 * v1.3 + w2 * v2.3;
                let src_c = sample_rgba_bilinear(atlas, atlas_w, atlas_h, u, v);
                let sa = src_c[3] / 255.0;
                if sa <= 0.004 {
                    continue;
                }
                let di = (py * out_w + px) * 4;
                let da = dst[di + 3] as f32 / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a > 0.001 {
                    let inv = 1.0 / out_a;
                    dst[di] = ((src_c[0] * sa + dst[di] as f32 * da * (1.0 - sa)) * inv).clamp(0.0, 255.0) as u8;
                    dst[di + 1] = ((src_c[1] * sa + dst[di + 1] as f32 * da * (1.0 - sa)) * inv).clamp(0.0, 255.0) as u8;
                    dst[di + 2] = ((src_c[2] * sa + dst[di + 2] as f32 * da * (1.0 - sa)) * inv).clamp(0.0, 255.0) as u8;
                    dst[di + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    let bounds = ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5, bw, bh);
    Some((dst, out_w, out_h, bounds))
}

fn pack_rgba_cropped(
    rgba: &[u8],
    w: usize,
    h: usize,
    orig_vram: u64,
    mesh_bounds: Option<(f32, f32, f32, f32)>,
) -> ConvertedTex {
    let stride = w * 4;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    let mut any_trans = false;
    for y in 0..h {
        for x in 0..w {
            let a = rgba[y * stride + x * 4 + 3];
            if a < 252 {
                any_trans = true;
            }
            if a > 2 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        x0 = 0;
        y0 = 0;
        x1 = w.min(4);
        y1 = h.min(4);
    }
    x0 &= !3;
    y0 &= !3;
    let cw = ((x1 - x0 + 3) & !3).min((w + 3) & !3).max(4);
    let ch = ((y1 - y0 + 3) & !3).min((h + 3) & !3).max(4);
    let bx_cnt = cw / 4;
    let by_cnt = ch / 4;
    let crop_stride = cw * 4;
    let mut cropped = vec![0u8; crop_stride * ch];
    for ly in 0..ch {
        let sy = (y0 + ly).min(h - 1);
        for lx in 0..cw {
            let sx = (x0 + lx).min(w - 1);
            let si = sy * stride + sx * 4;
            let di = ly * crop_stride + lx * 4;
            cropped[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    let bpb = if any_trans { 16usize } else { 8usize };
    let mut blob = vec![0u8; bx_cnt * by_cnt * bpb];
    for by in 0..by_cnt {
        for bx in 0..bx_cnt {
            let off = (by * bx_cnt + bx) * bpb;
            if any_trans {
                encode_bc3_block(&cropped, crop_stride, bx, by, cw, ch, &mut blob[off..off + 16]);
            } else {
                encode_bc1_block(&cropped, crop_stride, bx, by, cw, ch, &mut blob[off..off + 8]);
            }
        }
    }
    ConvertedTex {
        blob,
        cw: cw as u32,
        ch: ch as u32,
        iw: w as u32,
        ih: h as u32,
        cx0: x0 as u32,
        cy0: y0 as u32,
        dxgi_fmt: if any_trans { DXGI_BC3_UNORM } else { DXGI_BC1_UNORM },
        orig_vram,
        has_trans: any_trans,
        mesh_bounds,
    }
}

enum TexDecoded {
    Image(ConvertedTex),
    VideoMp4(Vec<u8>),
}

fn is_mp4_bytes(b: &[u8]) -> bool {
    b.len() >= 12 && &b[4..8] == b"ftyp"
}

fn decode_and_pack_tex(tex: &[u8], puppet_mdl: Option<&[u8]>) -> Result<TexDecoded, String> {
    if tex.len() < 87 || !tex.starts_with(b"TEXV") {
        return Err("Header .tex không hợp lệ".into());
    }
    let fmt = i32_at(tex, 18);
    let tw = i32_at(tex, 26) as usize;
    let th = i32_at(tex, 30) as usize;
    let iw = i32_at(tex, 34) as usize;
    let ih = i32_at(tex, 38) as usize;
    if tw == 0 || th == 0 || iw == 0 || ih == 0 {
        return Err("Kích thước .tex bằng 0".into());
    }
    // Tìm TEXB header offset (thường tại 46)
    let bmag = tex.get(46..54).unwrap_or(&[]);
    let (mw, mh, lz4, dec, raw, data_off) = if bmag == b"TEXB0001" || bmag == b"TEXB0002" {
        let mw = i32_at(tex, 63) as usize;
        let mh = i32_at(tex, 67) as usize;
        let lz4 = i32_at(tex, 71) != 0;
        let dec = i32_at(tex, 75) as usize;
        let raw = i32_at(tex, 79) as usize;
        (mw, mh, lz4, dec, raw, 83usize)
    } else if bmag == b"TEXB0003" {
        let mw = i32_at(tex, 67) as usize;
        let mh = i32_at(tex, 71) as usize;
        let lz4 = i32_at(tex, 75) != 0;
        let dec = i32_at(tex, 79) as usize;
        let raw = i32_at(tex, 83) as usize;
        (mw, mh, lz4, dec, raw, 87usize)
    } else if bmag == b"TEXB0004" {
        let mw = i32_at(tex, 71) as usize;
        let mh = i32_at(tex, 75) as usize;
        let lz4 = i32_at(tex, 79) != 0;
        let dec = i32_at(tex, 83) as usize;
        let raw = i32_at(tex, 87) as usize;
        (mw, mh, lz4, dec, raw, 91usize)
    } else {
        return Err("Phiên bản TEXB chưa hỗ trợ".into());
    };
    if data_off + raw > tex.len() {
        return Err("Dữ liệu mip0 trong .tex bị cắt cụt".into());
    }
    let payload = &tex[data_off..data_off + raw];
    // Video MP4 nhúng trực tiếp trong .tex (vd Miku Monitoring, 出包王女-梦梦)!
    if is_mp4_bytes(payload) {
        return Ok(TexDecoded::VideoMp4(payload.to_vec()));
    }
    let mip0 = if lz4 && dec > 0 {
        lz4_decompress(payload, dec)
    } else {
        payload.to_vec()
    };
    if is_mp4_bytes(&mip0) {
        return Ok(TexDecoded::VideoMp4(mip0));
    }

    // Nếu là ảnh nén sẵn (PNG / JPEG / WEBP / GIF) nhúng trong .tex
    let is_encoded_img = mip0.starts_with(b"\x89PNG")
        || mip0.starts_with(b"\xff\xd8\xff")
        || (mip0.len() > 12 && &mip0[0..4] == b"RIFF" && &mip0[8..12] == b"WEBP");

    if fmt == 4 || fmt == 7 {
        let is_bc3 = fmt == 4;
        let bpb = if is_bc3 { 16usize } else { 8usize };
        let src_bx = mw / 4;
        if src_bx == 0 || mh < 4 || mip0.len() < src_bx * (mh / 4) * bpb {
            return Err("Dữ liệu BC1/BC3 trong .tex không đủ".into());
        }
        let orig_vram = (tw as u64) * (th as u64) / if is_bc3 { 1 } else { 2 };
        // Nếu có puppet mesh `.mdl`, giải mã BC sang RGBA rồi ghép lại theo rest-pose mesh!
        if let Some(mdl) = puppet_mdl {
            let full_rgba = decode_bc_to_rgba(&mip0, mw, mh, is_bc3);
            let cw = iw.min(mw);
            let ch = ih.min(mh);
            let mut atlas = vec![0u8; cw * ch * 4];
            for y in 0..ch {
                atlas[y * cw * 4..(y + 1) * cw * 4]
                    .copy_from_slice(&full_rgba[y * mw * 4..y * mw * 4 + cw * 4]);
            }
            drop(full_rgba);
            if let Some((assembled, aw, ah, bounds)) = rasterize_puppet_mdl(mdl, &atlas, cw, ch) {
                return Ok(TexDecoded::Image(pack_rgba_cropped(
                    &assembled,
                    aw,
                    ah,
                    orig_vram,
                    Some(bounds),
                )));
            }
        }
        let img_bx = ((iw + 3) / 4).min(src_bx);
        let img_by = ((ih + 3) / 4).min(mh / 4);
        let (x0, y0, x1, y1) = if is_bc3 {
            let (mut x0, mut y0, mut x1, mut y1) = (img_bx, img_by, 0usize, 0usize);
            for by in 0..img_by {
                for bx in 0..img_bx {
                    let off = (by * src_bx + bx) * bpb;
                    if bc3_block_has_alpha(&mip0[off..off + bpb]) {
                        x0 = x0.min(bx); y0 = y0.min(by);
                        x1 = x1.max(bx + 1); y1 = y1.max(by + 1);
                    }
                }
            }
            if x1 <= x0 || y1 <= y0 { (0, 0, 1, 1) } else { (x0, y0, x1, y1) }
        } else {
            (0, 0, img_bx, img_by)
        };
        let cw_b = x1 - x0;
        let ch_b = y1 - y0;
        let mut blob = vec![0u8; cw_b * ch_b * bpb];
        for ly in 0..ch_b {
            let so = ((y0 + ly) * src_bx + x0) * bpb;
            let doff = ly * cw_b * bpb;
            blob[doff..doff + cw_b * bpb].copy_from_slice(&mip0[so..so + cw_b * bpb]);
        }
        return Ok(TexDecoded::Image(ConvertedTex {
            blob,
            cw: (cw_b * 4) as u32,
            ch: (ch_b * 4) as u32,
            iw: iw as u32,
            ih: ih as u32,
            cx0: (x0 * 4) as u32,
            cy0: (y0 * 4) as u32,
            dxgi_fmt: if is_bc3 { DXGI_BC3_UNORM } else { DXGI_BC1_UNORM },
            orig_vram,
            has_trans: is_bc3,
            mesh_bounds: None,
        }));
    }

    if fmt == 0 || is_encoded_img {
        let (rgba, w, h) = if is_encoded_img {
            let img = image::load_from_memory(&mip0)
                .map_err(|e| format!("Giải mã ảnh trong .tex lỗi: {e}"))?
                .to_rgba8();
            let (w, h) = img.dimensions();
            (img.into_raw(), w as usize, h as usize)
        } else {
            if mw == 0 || mh == 0 || mip0.len() < mw * mh * 4 {
                return Err("Dữ liệu RGBA8 trong .tex không đủ".into());
            }
            let cw = iw.min(mw);
            let ch = ih.min(mh);
            let mut out = vec![0u8; cw * ch * 4];
            for y in 0..ch {
                let so = y * mw * 4;
                let doff = y * cw * 4;
                out[doff..doff + cw * 4].copy_from_slice(&mip0[so..so + cw * 4]);
            }
            (out, cw, ch)
        };
        let orig_vram = (tw as u64) * (th as u64) * 4;
        if let Some(mdl) = puppet_mdl {
            if let Some((assembled, aw, ah, bounds)) = rasterize_puppet_mdl(mdl, &rgba, w, h) {
                return Ok(TexDecoded::Image(pack_rgba_cropped(
                    &assembled,
                    aw,
                    ah,
                    orig_vram,
                    Some(bounds),
                )));
            }
        }
        return Ok(TexDecoded::Image(pack_rgba_cropped(&rgba, w, h, orig_vram, None)));
    }

    Err(format!("Định dạng .tex fmt={fmt} được bỏ qua (mask/utility)"))
}

#[derive(Clone, Copy)]
struct ResolvedObj {
    origin: [f32; 3],
    scale: [f32; 3],
    parallax: [f32; 2],
    rot_z: f32,
    visible: bool,
}

fn mul4x4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut o = [0.0f32; 16];
    for r in 0..4 {
        for c in 0..4 {
            o[r * 4 + c] = a[r * 4] * b[c]
                + a[r * 4 + 1] * b[4 + c]
                + a[r * 4 + 2] * b[8 + c]
                + a[r * 4 + 3] * b[12 + c];
        }
    }
    o
}

/// Giải mã hệ xương `MDLS` (rest pose) và điểm gắn `MDAT0001` trong file puppet `MDLV0023`.
/// Trả về map: `tên attachment -> (vị trí world trong không gian cục bộ object cha, góc rot_z rad)`.
fn parse_mdl_attachments(mdl: &[u8]) -> HashMap<String, ([f32; 3], f32)> {
    let mut out = HashMap::new();
    let Some(mdat) = mdl.windows(8).position(|w| w == b"MDAT0001") else {
        return out;
    };
    let mut bone_worlds: Vec<[f32; 16]> = Vec::new();
    if let Some(mdls) = mdl.windows(4).position(|w| w == b"MDLS") {
        let is_mdls0004 = mdl.get(mdls..mdls + 8) == Some(b"MDLS0004");
        if mdls + 17 <= mdl.len() {
            let bcount = u32::from_le_bytes([
                mdl[mdls + 13],
                mdl[mdls + 14],
                mdl[mdls + 15],
                mdl[mdls + 16],
            ]) as usize;
            let mut p = mdls + 17;
            bone_worlds.reserve(bcount.min(512));
            for _ in 0..bcount.min(512) {
                if p >= mdl.len() || p >= mdat {
                    break;
                }
                let Some(rel_nul) = mdl[p..].iter().position(|&b| b == 0) else {
                    break;
                };
                p += rel_nul + 1;
                if p + 12 > mdl.len() {
                    break;
                }
                let _flags = u32::from_le_bytes([mdl[p], mdl[p + 1], mdl[p + 2], mdl[p + 3]]);
                let parent = i32::from_le_bytes([mdl[p + 4], mdl[p + 5], mdl[p + 6], mdl[p + 7]]);
                let msz = u32::from_le_bytes([mdl[p + 8], mdl[p + 9], mdl[p + 10], mdl[p + 11]]) as usize;
                p += 12;
                if msz != 64 || p + 64 > mdl.len() {
                    break;
                }
                let mut local = [0.0f32; 16];
                for k in 0..16 {
                    local[k] = f32::from_le_bytes([
                        mdl[p + k * 4],
                        mdl[p + k * 4 + 1],
                        mdl[p + k * 4 + 2],
                        mdl[p + k * 4 + 3],
                    ]);
                }
                p += 64;
                // Bỏ qua chuỗi JSON metadata sau mỗi xương (chỉ có từ MDLS0004)
                if is_mdls0004 {
                    if let Some(rel_nul2) = mdl[p..].iter().position(|&b| b == 0) {
                        p += rel_nul2 + 1;
                    }
                }
                let world = if parent >= 0 && (parent as usize) < bone_worlds.len() {
                    mul4x4(&local, &bone_worlds[parent as usize])
                } else {
                    local
                };
                bone_worlds.push(world);
            }
        }
    }

    if mdat + 15 > mdl.len() {
        return out;
    }
    let att_count = u16::from_le_bytes([mdl[mdat + 13], mdl[mdat + 14]]) as usize;
    let mut p = mdat + 15;
    for _ in 0..att_count.min(128) {
        if p + 2 >= mdl.len() {
            break;
        }
        let bone_idx = u16::from_le_bytes([mdl[p], mdl[p + 1]]) as usize;
        p += 2;
        let Some(rel_nul) = mdl[p..].iter().position(|&b| b == 0) else {
            break;
        };
        let name = String::from_utf8_lossy(&mdl[p..p + rel_nul]).to_string();
        p += rel_nul + 1;
        if p + 64 > mdl.len() {
            break;
        }
        let mut att_m = [0.0f32; 16];
        for k in 0..16 {
            att_m[k] = f32::from_le_bytes([
                mdl[p + k * 4],
                mdl[p + k * 4 + 1],
                mdl[p + k * 4 + 2],
                mdl[p + k * 4 + 3],
            ]);
        }
        p += 64;
        let w = if bone_idx < bone_worlds.len() {
            mul4x4(&att_m, &bone_worlds[bone_idx])
        } else {
            att_m
        };
        let rot_z = w[1].atan2(w[0]);
        out.insert(name, ([w[12], w[13], w[14]], rot_z));
    }
    out
}

fn resolve_obj(
    id: i64,
    by_id_raw: &HashMap<i64, &Value>,
    attachments: &HashMap<i64, HashMap<String, ([f32; 3], f32)>>,
    cache: &mut HashMap<i64, ResolvedObj>,
    depth: u32,
) -> ResolvedObj {
    if let Some(c) = cache.get(&id) {
        return *c;
    }
    let Some(o) = by_id_raw.get(&id).copied() else {
        return ResolvedObj {
            origin: [0.0; 3],
            scale: [1.0; 3],
            parallax: [0.0; 2],
            rot_z: 0.0,
            visible: true,
        };
    };
    let local_vis = json_bool(o.get("visible"), true);
    let local_org = json_vec3(o.get("origin"), [0.0, 0.0, 0.0]);
    let local_scl = json_vec3(o.get("scale"), [1.0, 1.0, 1.0]);
    let local_par = json_vec2(o.get("parallaxDepth"), [0.0, 0.0]);
    let local_ang = json_vec3(o.get("angles"), [0.0, 0.0, 0.0]);

    let res = if let Some(pid) = o.get("parent").and_then(Value::as_i64).filter(|_| depth < 16) {
        let p = resolve_obj(pid, by_id_raw, attachments, cache, depth + 1);
        let (att_pos, att_rot) = o
            .get("attachment")
            .and_then(Value::as_str)
            .and_then(|aname| attachments.get(&pid).and_then(|m| m.get(aname)).copied())
            .unwrap_or(([0.0, 0.0, 0.0], 0.0));
        let base_rot = p.rot_z + att_rot;
        let (sr, cr) = p.rot_z.sin_cos();
        let ax = att_pos[0] * p.scale[0];
        let ay = att_pos[1] * p.scale[1];
        let (lsr, lcr) = base_rot.sin_cos();
        let lx = local_org[0] * p.scale[0];
        let ly = local_org[1] * p.scale[1];
        ResolvedObj {
            origin: [
                p.origin[0] + (ax * cr - ay * sr) + (lx * lcr - ly * lsr),
                p.origin[1] + (ax * sr + ay * cr) + (lx * lsr + ly * lcr),
                p.origin[2] + att_pos[2] + local_org[2],
            ],
            scale: [
                p.scale[0] * local_scl[0],
                p.scale[1] * local_scl[1],
                p.scale[2] * local_scl[2],
            ],
            parallax: if local_par[0].abs() > 0.001 || local_par[1].abs() > 0.001 {
                local_par
            } else {
                p.parallax
            },
            rot_z: base_rot + local_ang[2],
            visible: p.visible && local_vis,
        }
    } else {
        ResolvedObj {
            origin: local_org,
            scale: local_scl,
            parallax: local_par,
            rot_z: local_ang[2],
            visible: local_vis,
        }
    };
    cache.insert(id, res);
    res
}

fn convert_embedded_mp4(
    mp4_bytes: &[u8],
    item: &WeItem,
    settings: &AppSettings,
    max_fps: u32,
    mut on_progress: impl FnMut(&str),
) -> Result<WeConvertStats, String> {
    let tmp_mp4 = std::env::temp_dir().join(format!("rwp_we_{}.mp4", item.id));
    fs::write(&tmp_mp4, mp4_bytes).map_err(|e| format!("Không ghi được video tạm: {e}"))?;

    let stem = sanitize_name(&item.title, &item.id);
    let out_rwp = paths::cache_dir().join(format!("{stem}.rwp"));
    // Xóa file .rwps cũ bị lỗi nhiễu (nếu có) để Library không bị trùng.
    let old_rwps = paths::cache_dir().join(format!("{stem}.rwps"));
    if old_rwps.is_file() {
        let _ = fs::remove_file(&old_rwps);
    }

    on_progress("Phát hiện video MP4 nhúng trong .pkg — đang mã hóa GPU sang .rwp…");
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = crate::worker::encode_options(settings, max_fps.max(30));
    let res = rwp_compiler::convert_video_gpu(&tmp_mp4, &out_rwp, &opts, &cancel, |p| {
        on_progress(&format!("Đang chuyển video nhúng: {:.0}%", p.progress_percent));
    });
    let _ = fs::remove_file(&tmp_mp4);

    let r = res.map_err(|e| format!("Không chuyển được video nhúng trong .pkg: {e}"))?;
    if let Some(prev) = &item.preview_path {
        if let Ok(img) = image::open(prev) {
            let thumb = img.thumbnail(640, 360).to_rgb8();
            let _ = thumb.save(out_rwp.with_extension("jpg"));
        }
    }
    Ok(WeConvertStats {
        output_path: out_rwp,
        layers: 1,
        unique_textures: 1,
        emitters: 0,
        original_vram_bytes: mp4_bytes.len() as u64,
        rwps_vram_bytes: r.summary.bytes,
        output_bytes: r.summary.bytes,
        is_video: true,
    })
}

fn parse_color_norm(v: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
    let raw = json_vec3(v, default);
    // WE uses 0..255 in particle initializers, 0..1 in scene.json/instanceoverride.
    if raw[0] > 1.05 || raw[1] > 1.05 || raw[2] > 1.05 {
        [
            (raw[0] / 255.0).clamp(0.0, 1.0),
            (raw[1] / 255.0).clamp(0.0, 1.0),
            (raw[2] / 255.0).clamp(0.0, 1.0),
        ]
    } else {
        [raw[0].clamp(0.0, 1.0), raw[1].clamp(0.0, 1.0), raw[2].clamp(0.0, 1.0)]
    }
}

/// Bộ phân tích `particle.json` tổng quát của Wallpaper Engine -> `EmitterDesc` GPU (data-driven).
/// Chạy chung cho MỌI `.pkg`: tuyết, mưa, bụi sáng, sao, lá, hoa anh đào, vòng cung sao (vortex/ropetrail),
/// vệt chuột (controlpoint flag 1 / trail).
fn parse_particle_emitter(
    prt_json: &Value,
    obj: &Value,
    resolved: &ResolvedObj,
    canvas_w: f32,
    canvas_h: f32,
    seed: f32,
    prt_path: &str,
) -> Option<EmitterDesc> {
    let low_path = prt_path.to_ascii_lowercase();
    let max_count = prt_json.get("maxcount").and_then(Value::as_u64).unwrap_or(64) as f32;
    let inst = obj.get("instanceoverride");
    let ov_count = json_f32(inst.and_then(|i| i.get("count")), 1.0).clamp(0.1, 3.0);
    let ov_size = json_f32(inst.and_then(|i| i.get("size")), 1.0).clamp(0.2, 4.0);
    let ov_alpha = json_f32(inst.and_then(|i| i.get("alpha")), 1.0).clamp(0.05, 1.5);
    let ov_speed = json_f32(inst.and_then(|i| i.get("speed")), 1.0).clamp(0.1, 4.0);
    let ov_color = inst.and_then(|i| i.get("colorn")).map(|c| parse_color_norm(Some(c), [1.0, 1.0, 1.0]));

    let ox = resolved.origin[0] - canvas_w * 0.5;
    let oy = resolved.origin[1] - canvas_h * 0.5;

    // Chỉ coi là cursor trail khi controlpoint thực sự bám chuột (flags & 1)
    // VÀ renderer là trail/rope — không dựa vào tên file riêng lẻ.
    let follows_cursor = prt_json
        .get("controlpoint")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().any(|cp| cp.get("flags").and_then(Value::as_u64).unwrap_or(0) & 1 != 0))
        .unwrap_or(false)
        && prt_json
            .get("renderer")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str)
            .map(|rn| rn.contains("trail") || rn.contains("rope"))
            .unwrap_or(false);

    if follows_cursor {
        let c0 = ov_color.unwrap_or([0.55, 1.0, 0.88]);
        let c1 = [c0[0] * 0.55, c0[1] * 0.85, (c0[2] * 1.15).min(1.0)];
        return Some(EmitterDesc {
            kind: EMITTER_CURSOR_TRAIL,
            count: 32,
            seed,
            origin_x: 0.0,
            origin_y: 0.0,
            spread_x: 0.0,
            spread_y: 0.0,
            radius_min: 0.0,
            radius_max: 0.0,
            vel_x: 0.0,
            vel_y: 0.0,
            speed: 1.0,
            size_min: 10.0 * ov_size,
            size_max: 42.0 * ov_size,
            arc_len: 1.0,
            lifetime: 1.0,
            alpha: (0.65 * ov_alpha).clamp(0.1, 0.9),
            color0_r: c0[0], color0_g: c0[1], color0_b: c0[2],
            color1_r: c1[0], color1_g: c1[1], color1_b: c1[2],
            parallax: 0.0,
        });
    }

    // 2) Đọc emitter shape (boxrandom / sphererandom)
    let mut r_min = 0.0f32;
    let mut r_max = canvas_w.max(canvas_h) * 0.45;
    let mut spread_x = canvas_w * 0.55;
    let mut spread_y = canvas_h * 0.55;
    let mut em_ox = 0.0f32;
    let mut em_oy = 0.0f32;
    if let Some(em0) = prt_json.get("emitter").and_then(Value::as_array).and_then(|a| a.first()) {
        let eo = json_vec3(em0.get("origin"), [0.0, 0.0, 0.0]);
        em_ox = eo[0] * resolved.scale[0];
        em_oy = eo[1] * resolved.scale[1];
        if let Some(dm) = em0.get("distancemax") {
            if dm.is_number() {
                let d = json_f32(Some(dm), 800.0);
                r_max = (d * resolved.scale[0].abs().max(0.25)).max(80.0);
                spread_x = r_max;
                spread_y = r_max * 0.7;
            } else {
                let v = json_vec3(Some(dm), [canvas_w * 0.5, canvas_h * 0.5, 0.0]);
                spread_x = (v[0].abs() * resolved.scale[0].abs().max(0.25)).max(canvas_w * 0.35);
                spread_y = (v[1].abs() * resolved.scale[1].abs().max(0.25)).max(canvas_h * 0.35);
            }
        }
        r_min = json_f32(em0.get("distancemin"), 0.0) * resolved.scale[0].abs().max(0.25);
    }

    // 3) Đọc initializers (lifetime, size, velocity, color, alpha)
    let mut life_min = 4.0f32;
    let mut life_max = 8.0f32;
    let mut sz_min = 4.0f32;
    let mut sz_max = 12.0f32;
    let mut vel_min = [0.0f32, -40.0];
    let mut vel_max = [0.0f32, -80.0];
    let mut col0 = [0.82f32, 0.92, 1.0];
    let mut col1 = [1.0f32, 0.97, 0.92];
    let mut alpha = 0.75f32;
    if let Some(inits) = prt_json.get("initializer").and_then(Value::as_array) {
        for it in inits {
            let name = it.get("name").and_then(Value::as_str).unwrap_or("");
            match name {
                "lifetimerandom" => {
                    life_min = json_f32(it.get("min"), 2.0);
                    life_max = json_f32(it.get("max"), life_min);
                }
                "sizerandom" => {
                    sz_min = json_f32(it.get("min"), 4.0);
                    sz_max = json_f32(it.get("max"), sz_min);
                }
                "velocityrandom" => {
                    let v0 = json_vec3(it.get("min"), [0.0, 0.0, 0.0]);
                    let v1 = json_vec3(it.get("max"), v0);
                    vel_min = [v0[0], v0[1]];
                    vel_max = [v1[0], v1[1]];
                }
                "colorrandom" => {
                    col0 = parse_color_norm(it.get("min"), col0);
                    col1 = parse_color_norm(it.get("max"), col0);
                }
                "alpharandom" => {
                    let a0 = json_f32(it.get("min"), 0.3);
                    let a1 = json_f32(it.get("max"), a0);
                    alpha = ((a0 + a1) * 0.5).clamp(0.08, 1.0);
                }
                _ => {}
            }
        }
    }
    if let Some(oc) = ov_color {
        col0 = oc;
        col1 = [(oc[0] * 1.25).min(1.0), (oc[1] * 1.2).min(1.0), (oc[2] * 1.15).min(1.0)];
    }

    // 4) Đọc toàn bộ operators chuẩn của WE (data-driven, không phụ thuộc tên preset)
    let mut has_vortex = false;
    let mut vortex_speed = 0.0f32;
    let mut gravity_x = 0.0f32;
    let mut gravity_y = 0.0f32;
    let mut drag = 0.0f32;
    let mut turb_speed = 0.0f32;
    if let Some(ops) = prt_json.get("operator").and_then(Value::as_array) {
        for op in ops {
            let name = op.get("name").and_then(Value::as_str).unwrap_or("");
            match name {
                "vortex" => {
                    has_vortex = true;
                    let sp_out = json_f32(op.get("speedouter"), -200.0);
                    let sp_in = json_f32(op.get("speedinner"), -20.0);
                    vortex_speed = ((sp_out + sp_in) * 0.5 / 2600.0).clamp(-0.6, 0.6);
                    if vortex_speed.abs() < 0.04 {
                        vortex_speed = if sp_out < 0.0 { -0.09 } else { 0.09 };
                    }
                }
                "movement" => {
                    let g = json_vec3(op.get("gravity"), [0.0, 0.0, 0.0]);
                    gravity_x += g[0];
                    gravity_y += g[1];
                    drag = drag.max(json_f32(op.get("drag"), 0.0).clamp(0.0, 0.95));
                }
                "turbulence" => {
                    let sp = json_f32(op.get("speed"), 0.0);
                    let sc = json_f32(op.get("scale"), 1.0);
                    turb_speed += (sp * sc * 0.25).clamp(0.0, 120.0);
                }
                "colorchange" => {
                    col1 = parse_color_norm(op.get("endvalue"), col1);
                }
                "alphafade" => {
                    let fi = json_f32(op.get("fadeintime"), 0.15);
                    let fo = json_f32(op.get("fadeouttime"), 0.85);
                    if fo > fi {
                        alpha = (alpha * 0.95).clamp(0.06, 1.0);
                    }
                }
                "sizechange" => {
                    let end_v = json_f32(op.get("endvalue"), 1.0).clamp(0.3, 2.5);
                    sz_max = (sz_max * (0.5 + 0.5 * end_v)).max(sz_min);
                }
                "oscillatealpha" => {
                    let smin = json_f32(op.get("scalemin"), 0.4);
                    let smax = json_f32(op.get("scalemax"), 1.0);
                    alpha = (alpha * ((smin + smax) * 0.5).clamp(0.25, 1.2)).clamp(0.06, 1.0);
                }
                _ => {}
            }
        }
    }
    let mut renderer_name = "sprite";
    let mut trail_len = 1.0f32;
    if let Some(r0) = prt_json.get("renderer").and_then(Value::as_array).and_then(|a| a.first()) {
        renderer_name = r0.get("name").and_then(Value::as_str).unwrap_or("sprite");
        trail_len = json_f32(r0.get("length"), 1.0);
    }

    let lifetime = ((life_min + life_max) * 0.5).clamp(0.4, 240.0);
    let drag_mul = (1.0 - drag * 0.45).clamp(0.25, 1.0);
    let vx = (((vel_min[0] + vel_max[0]) * 0.5) + gravity_x * 0.5 + turb_speed * 0.25)
        * resolved.scale[0]
        * ov_speed
        * drag_mul;
    let vy = (((vel_min[1] + vel_max[1]) * 0.5) + gravity_y * 0.5)
        * resolved.scale[1].abs().max(0.5)
        * ov_speed
        * drag_mul;

    // 5) Phân loại emitter data-driven
    if has_vortex {
        // Vòng cung sao xoay (Star Trails / Vortex RopeTrail)!
        let cnt = ((max_count * ov_count) as u32).clamp(32, 320);
        let arc_rad = (trail_len * 0.032).clamp(0.28, 1.45);
        return Some(EmitterDesc {
            kind: EMITTER_VORTEX_ARC,
            count: cnt,
            seed,
            origin_x: ox + em_ox,
            origin_y: oy + em_oy,
            spread_x,
            spread_y,
            radius_min: r_min.max(canvas_h * 0.08),
            radius_max: r_max.max(canvas_w * 0.62),
            vel_x: 0.0,
            vel_y: 0.0,
            speed: vortex_speed * ov_speed,
            size_min: (sz_min * ov_size * 0.85).clamp(1.8, 5.5),
            size_max: (sz_max * ov_size * 1.45).clamp(3.0, 9.0),
            arc_len: arc_rad,
            lifetime: lifetime.min(28.0),
            alpha: (alpha * ov_alpha * 0.62).clamp(0.18, 0.90),
            color0_r: col0[0], color0_g: col0[1], color0_b: col0[2],
            color1_r: col1[0], color1_g: col1[1], color1_b: col1[2],
            parallax: resolved.parallax[0],
        });
    }

    let is_streak = renderer_name == "spritetrail"
        || renderer_name == "ropetrail"
        || (vx * vx + vy * vy) > (650.0 * 650.0)
        || low_path.contains("rain")
        || low_path.contains("shootingstar");

    if is_streak {
        let cnt = ((max_count * ov_count) as u32).clamp(8, 260);
        let (svx, svy, len_mul, st_life) = if low_path.contains("shootingstar") || low_path.contains("meteor") {
            (-360.0 * ov_speed, -170.0 * ov_speed, 24.0, lifetime.min(7.5))
        } else {
            (vx, if vy.abs() < 20.0 { -1600.0 } else { vy }, (trail_len * 35.0).clamp(10.0, 32.0), lifetime.min(1.8))
        };
        return Some(EmitterDesc {
            kind: EMITTER_STREAK,
            count: cnt,
            seed,
            origin_x: ox + em_ox,
            origin_y: oy + em_oy,
            spread_x: spread_x.max(canvas_w * 0.58),
            spread_y: spread_y.max(canvas_h * 0.58),
            radius_min: r_min,
            radius_max: r_max,
            vel_x: svx,
            vel_y: svy,
            speed: ov_speed,
            size_min: (sz_min * ov_size * 0.55).clamp(1.6, 8.0),
            size_max: (sz_max * ov_size * 0.85).clamp(3.0, 14.0),
            arc_len: len_mul,
            lifetime: st_life,
            alpha: (alpha * ov_alpha * 0.58).clamp(0.15, 0.92),
            color0_r: col0[0], color0_g: col0[1], color0_b: col0[2],
            color1_r: col1[0], color1_g: col1[1], color1_b: col1[2],
            parallax: resolved.parallax[0],
        });
    }

    // Sprite mặc định (tuyết, sao, bụi, hoa, lá, đom đóm, bokeh, sương mù, tia nắng...)
    let is_ambient_soft = low_path.contains("fog")
        || low_path.contains("smoke")
        || low_path.contains("mist")
        || low_path.contains("cloud")
        || low_path.contains("shaft")
        || low_path.contains("godray")
        || sz_max > 240.0;
    let cnt = if is_ambient_soft {
        ((max_count * ov_count) as u32).clamp(4, 24)
    } else {
        ((max_count * ov_count) as u32).clamp(10, 180)
    };
    let (s_min, s_max, eff_alpha, eff_life) = if is_ambient_soft {
        (
            (sz_min * ov_size * 0.55).clamp(60.0, 180.0),
            (sz_max * ov_size * 0.55).clamp(110.0, 260.0),
            (alpha * ov_alpha * 0.22).clamp(0.08, 0.26),
            lifetime.clamp(6.0, 20.0),
        )
    } else {
        (
            (sz_min * ov_size * 0.75).clamp(4.0, 28.0),
            (sz_max * ov_size * 0.95).clamp(7.0, 46.0),
            (alpha * ov_alpha * 0.80).clamp(0.22, 0.95),
            lifetime.min(18.0),
        )
    };
    Some(EmitterDesc {
        kind: EMITTER_SPRITE,
        count: cnt,
        seed,
        origin_x: ox + em_ox,
        origin_y: oy + em_oy,
        spread_x: spread_x.max(canvas_w * 0.55),
        spread_y: spread_y.max(canvas_h * 0.55),
        radius_min: r_min,
        radius_max: r_max,
        vel_x: vx,
        vel_y: vy,
        speed: ov_speed,
        size_min: s_min,
        size_max: s_max,
        arc_len: 1.0,
        lifetime: eff_life,
        alpha: eff_alpha,
        color0_r: col0[0], color0_g: col0[1], color0_b: col0[2],
        color1_r: col1[0], color1_g: col1[1], color1_b: col1[2],
        parallax: resolved.parallax[0],
    })
}

/// Chuyển đổi một `WeItem` (chứa `scene.pkg`) thành `.rwps` v2 (GPU scene data-driven + dedup)
/// hoặc `.rwp` (video MP4 nhúng).
pub fn convert_pkg_to_rwps(
    item: &WeItem,
    settings: &AppSettings,
    max_fps: u32,
    mut on_progress: impl FnMut(&str),
) -> Result<WeConvertStats, String> {
    on_progress("Đang mở scene.pkg…");
    let mut pkg = PkgArchive::open(&item.pkg_path)?;
    let sj = pkg.read_entry("scene.json")?;
    let scene: Value = serde_json::from_slice(&sj).map_err(|e| format!("scene.json lỗi: {e}"))?;

    let gen = scene.get("general");
    let ortho = gen.and_then(|g| g.get("orthogonalprojection"));
    let canvas_w = ortho.map(|o| json_f32(o.get("width"), 0.0)).unwrap_or(0.0);
    let canvas_h = ortho.map(|o| json_f32(o.get("height"), 0.0)).unwrap_or(0.0);
    if canvas_w < 128.0 || canvas_h < 128.0 {
        return convert_pkg_to_rwps_3d(item, &mut pkg, &scene, on_progress);
    }
    let has_parallax = gen.map(|g| json_bool(g.get("cameraparallax"), false)).unwrap_or(false);
    let par_amt = if has_parallax {
        gen.map(|g| json_f32(g.get("cameraparallaxamount"), 0.15)).unwrap_or(0.15)
    } else {
        0.0
    };
    let par_inf = gen
        .map(|g| json_f32(g.get("cameraparallaxmouseinfluence"), 0.2))
        .unwrap_or(0.2);
    let par_del = gen
        .map(|g| json_f32(g.get("cameraparallaxdelay"), 1.0))
        .unwrap_or(1.0);

    let objs = scene
        .get("objects")
        .and_then(Value::as_array)
        .ok_or_else(|| "scene.json không có danh sách objects".to_string())?;

    let mut raw_by_id: HashMap<i64, &Value> = HashMap::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        raw_by_id.insert(id, o);
    }
    // Pre-parse điểm gắn `MDAT0001` + hệ xương `MDLS` cho các object puppet để con có `attachment`
    // (vd: đầu `4350` gắn vào xương 4 của thân `751`) bám đúng vị trí 100%.
    let mut puppet_attachments: HashMap<i64, HashMap<String, ([f32; 3], f32)>> = HashMap::new();
    for (idx, o) in objs.iter().enumerate() {
        let Some(img_path) = o.get("image").and_then(Value::as_str) else {
            continue;
        };
        if let Ok(mb) = pkg.read_entry(img_path) {
            if let Ok(mj) = serde_json::from_slice::<Value>(&mb) {
                if let Some(pp) = mj.get("puppet").and_then(Value::as_str) {
                    if let Ok(mdl_bytes) = pkg.read_entry(pp) {
                        let atts = parse_mdl_attachments(&mdl_bytes);
                        if !atts.is_empty() {
                            let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
                            puppet_attachments.insert(id, atts);
                        }
                    }
                }
            }
        }
    }
    let mut resolved_cache: HashMap<i64, ResolvedObj> = HashMap::with_capacity(objs.len());

    // Texture deduplication cache: key = (tex_entry, puppet_path) -> (tex_index, metadata)
    let mut tex_cache: HashMap<String, (u32, u32, u32, u32, u32, u32, u32, bool, Option<(f32, f32, f32, f32)>)> =
        HashMap::new();
    let mut tex_descs: Vec<TexDesc> = Vec::new();
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    let mut layer_descs: Vec<LayerDesc> = Vec::new();
    let mut emitters: Vec<EmitterDesc> = Vec::new();
    let mut orig_vram = 0u64;
    let mut rwps_vram = 0u64;
    let mut scene_flags = 0u32;
    let mut obj_layer_idx: HashMap<i64, u32> = HashMap::new();
    let mut em_meta: Vec<(u32, u32)> = Vec::new(); // (tex_index or u32::MAX, blend_mode)

    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        let resolved = resolve_obj(id, &raw_by_id, &puppet_attachments, &mut resolved_cache, 0);
        if !resolved.visible {
            continue;
        }

        // 1) Parse mọi particle.json tổng quát (data-driven!)
        if let Some(prt_path) = o.get("particle").and_then(Value::as_str) {
            if emitters.len() < MAX_EMITTERS {
                if let Ok(pb) = pkg.read_entry(prt_path) {
                    if let Ok(pj) = serde_json::from_slice::<Value>(&pb) {
                        if let Some(em) = parse_particle_emitter(
                            &pj,
                            o,
                            &resolved,
                            canvas_w,
                            canvas_h,
                            (idx as f32) * 1.37 + 0.41,
                            prt_path,
                        ) {
                            // Trích xuất texture & blend mode thật của particle từ material trong .pkg!
                            let mut em_tex_idx = u32::MAX;
                            let mut em_blend = BLEND_ADDITIVE;
                            if let Some(mat_path) = pj.get("material").and_then(Value::as_str) {
                                if let Ok(mb) = pkg.read_entry(mat_path) {
                                    if let Ok(mj) = serde_json::from_slice::<Value>(&mb) {
                                        let p0 = mj.get("passes").and_then(Value::as_array).and_then(|p| p.first());
                                        let bs = p0
                                            .and_then(|p| p.get("blending"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("additive")
                                            .to_ascii_lowercase();
                                        em_blend = if bs.contains("add") { BLEND_ADDITIVE } else { BLEND_ALPHA };
                                        let tn = p0
                                            .and_then(|p| p.get("textures"))
                                            .and_then(Value::as_array)
                                            .and_then(|t| t.first())
                                            .and_then(Value::as_str)
                                            .unwrap_or("");
                                        if !tn.is_empty() {
                                            let tex_entry = format!("materials/{tn}.tex");
                                            if let Some(&cached) = tex_cache.get(&tex_entry) {
                                                em_tex_idx = cached.0;
                                            } else if tex_descs.len() < MAX_TEXTURES && pkg.has_entry(&tex_entry) {
                                                if let Ok(tb) = pkg.read_entry(&tex_entry) {
                                                    if let Ok(TexDecoded::Image(conv)) = decode_and_pack_tex(&tb, None) {
                                                        // Chỉ nhận texture hạt nhỏ (<= 1024px) để giữ VRAM tối thiểu
                                                        if conv.cw <= 1024 && conv.ch <= 1024 {
                                                            let ti = tex_descs.len() as u32;
                                                            orig_vram += conv.orig_vram;
                                                            rwps_vram += conv.blob.len() as u64;
                                                            tex_descs.push(TexDesc {
                                                                offset_bytes: 0,
                                                                size_bytes: conv.blob.len() as u32,
                                                                tex_w: conv.cw,
                                                                tex_h: conv.ch,
                                                                dxgi_format: conv.dxgi_fmt,
                                                            });
                                                            blobs.push(conv.blob);
                                                            tex_cache.insert(tex_entry, (ti, conv.cw, conv.ch, conv.iw, conv.ih, conv.cx0, conv.cy0, conv.has_trans, None));
                                                            em_tex_idx = ti;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if em.kind == EMITTER_CURSOR_TRAIL {
                                scene_flags |= SCENE_FLAG_TRAIL;
                            }
                            emitters.push(em);
                            em_meta.push((em_tex_idx, em_blend));
                        }
                    }
                }
            }
            continue;
        }

        let Some(model_path) = o.get("image").and_then(Value::as_str) else {
            continue;
        };
        let low_model = model_path.to_ascii_lowercase();
        let is_solid_mask = low_model.contains("solidlayer")
            && (o.get("alpha").and_then(Value::as_object).and_then(|m| m.get("script")).is_some()
                || o.get("visible").and_then(Value::as_object).and_then(|m| m.get("script")).is_some());
        if is_solid_mask && layer_descs.len() < MAX_LAYERS && tex_descs.len() < MAX_TEXTURES {
            let tint = parse_color_norm(o.get("color"), [0.0, 0.0, 0.0]);
            let mut rgba = [0u8; 4 * 4 * 4];
            for px in rgba.chunks_exact_mut(4) {
                px[0] = (tint[0].clamp(0.0, 1.0) * 255.0) as u8;
                px[1] = (tint[1].clamp(0.0, 1.0) * 255.0) as u8;
                px[2] = (tint[2].clamp(0.0, 1.0) * 255.0) as u8;
                px[3] = 255;
            }
            let mut bc1 = vec![0u8; 8];
            encode_bc1_block(&rgba, 16, 0, 0, 4, 4, &mut bc1);
            let ti = tex_descs.len() as u32;
            tex_descs.push(TexDesc {
                offset_bytes: 0,
                size_bytes: 8,
                tex_w: 4,
                tex_h: 4,
                dxgi_format: DXGI_BC1_UNORM,
            });
            blobs.push(bc1);
            let sz = json_vec2(o.get("size"), [128.0, 128.0]);
            let sw = sz[0] * resolved.scale[0];
            let sh = sz[1] * resolved.scale[1];
            let alpha = json_f32(o.get("alpha"), 1.0).clamp(0.0, 1.0);
            obj_layer_idx.insert(id, layer_descs.len() as u32);
            layer_descs.push(LayerDesc {
                tex_index: ti,
                blend_mode: BLEND_ALPHA,
                flags: 0,
                _pad0: 0,
                quad_cx: resolved.origin[0] - canvas_w * 0.5,
                quad_cy: resolved.origin[1] - canvas_h * 0.5,
                quad_w: sw,
                quad_h: sh,
                parallax_x: resolved.parallax[0],
                parallax_y: resolved.parallax[1],
                alpha,
                wave_amp: 0.0,
                shake_amp: 0.0,
                rot_z: resolved.rot_z,
                tint_r: 1.0,
                tint_g: 1.0,
                tint_b: 1.0,
                _pad1: 0.0,
            });
            continue;
        }
        if low_model.contains("solidlayer")
            || low_model.contains("composelayer")
            || low_model.contains("solid_instance")
            || low_model.contains("1av circle")
            || low_model.contains("coooorl")
            || layer_descs.len() >= MAX_LAYERS
        {
            continue;
        }

        let model_bytes = match pkg.read_entry(model_path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let model_json: Value = match serde_json::from_slice(&model_bytes) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Some(mat_path) = model_json.get("material").and_then(Value::as_str) else {
            continue;
        };
        let mat_bytes = match pkg.read_entry(mat_path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let mat_json: Value = match serde_json::from_slice(&mat_bytes) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let pass0 = mat_json.get("passes").and_then(Value::as_array).and_then(|p| p.first());
        // Bỏ qua spritesheet động (tránh vẽ cả lưới frame 7460x6652 lên màn hình và tốn hàng chục MB VRAM)
        let is_spritesheet = pass0
            .and_then(|p| p.get("combos"))
            .and_then(|c| c.get("SPRITESHEET"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            != 0;
        if is_spritesheet {
            continue;
        }
        let tex_name = pass0
            .and_then(|p| p.get("textures"))
            .and_then(Value::as_array)
            .and_then(|t| t.first())
            .and_then(Value::as_str)
            .unwrap_or("");
        if tex_name.is_empty() {
            continue;
        }
        let tex_entry = format!("materials/{tex_name}.tex");
        if !pkg.has_entry(&tex_entry) {
            continue;
        }

        let low_tex = tex_entry.to_ascii_lowercase();
        if low_tex.contains("提示框")
            || low_tex.contains("赞助")
            || low_tex.contains("网盘")
            || low_tex.contains("1av circle")
            || low_tex.contains("coooorl")
        {
            continue;
        }

        let mut alpha = json_f32(o.get("alpha"), 1.0).clamp(0.0, 1.0);
        if alpha <= 0.01 {
            continue;
        }

        let puppet_path = model_json.get("puppet").and_then(Value::as_str).unwrap_or("");
        let dedup_key = format!("{tex_entry}|{puppet_path}");

        let (tex_index, cw, ch, iw, ih, cx0, cy0, has_trans, mesh_bounds) =
            if let Some(&cached) = tex_cache.get(&dedup_key) {
                (cached.0, cached.1, cached.2, cached.3, cached.4, cached.5, cached.6, cached.7, cached.8)
            } else {
                if tex_descs.len() >= MAX_TEXTURES {
                    continue;
                }
                let label = o.get("name").and_then(Value::as_str).unwrap_or(tex_name);
                on_progress(&format!("Đang nén texture {}: {label}", tex_descs.len() + 1));

                let tex_bytes = match pkg.read_entry(&tex_entry) {
                    Ok(b) => b,
                    Err(_) => continue,
                };
                let puppet_bytes = if !puppet_path.is_empty() {
                    pkg.read_entry(puppet_path).ok()
                } else {
                    None
                };
                let conv = match decode_and_pack_tex(&tex_bytes, puppet_bytes.as_deref()) {
                    Ok(TexDecoded::VideoMp4(mp4)) => {
                        drop(tex_bytes);
                        return convert_embedded_mp4(&mp4, item, settings, max_fps, on_progress);
                    }
                    Ok(TexDecoded::Image(c)) => c,
                    Err(_) => continue,
                };
                drop(tex_bytes);
                drop(puppet_bytes);

                let ti = tex_descs.len() as u32;
                orig_vram += conv.orig_vram;
                rwps_vram += conv.blob.len() as u64;
                tex_descs.push(TexDesc {
                    offset_bytes: 0,
                    size_bytes: conv.blob.len() as u32,
                    tex_w: conv.cw,
                    tex_h: conv.ch,
                    dxgi_format: conv.dxgi_fmt,
                });
                blobs.push(conv.blob);
                let meta = (ti, conv.cw, conv.ch, conv.iw, conv.ih, conv.cx0, conv.cy0, conv.has_trans, conv.mesh_bounds);
                tex_cache.insert(dedup_key, meta);
                meta
            };

        let blend_str = pass0
            .and_then(|p| p.get("blending"))
            .and_then(Value::as_str)
            .unwrap_or("translucent")
            .to_ascii_lowercase();
        let blend_mode = if blend_str.contains("additive") {
            BLEND_ADDITIVE
        } else if blend_str.contains("multiply") {
            BLEND_MULTIPLY
        } else if !has_trans && alpha >= 0.99 {
            BLEND_OPAQUE
        } else {
            BLEND_ALPHA
        };

        let tint = parse_color_norm(o.get("color"), [1.0, 1.0, 1.0]);

        let mut wave_amp = 0.0f32;
        let mut shake_amp = 0.0f32;
        let mut flags = 0u32;
        if let Some(effs) = o.get("effects").and_then(Value::as_array) {
            for e in effs {
                if !json_bool(e.get("visible"), true) {
                    continue;
                }
                let ef = e.get("file").and_then(Value::as_str).unwrap_or("");
                let ef_low = ef.to_ascii_lowercase();
                if ef_low.contains("waterwave")
                    || ef_low.contains("waterripple")
                    || ef_low.contains("waterflow")
                    || ef_low.contains("foliagesway")
                {
                    wave_amp = wave_amp.max(0.0045);
                    flags |= LAYER_FLAG_WAVE;
                }
                if ef_low.contains("shake") {
                    shake_amp = shake_amp.max(0.002);
                }
                if ef_low.contains("pulse") {
                    flags |= LAYER_FLAG_PULSE;
                }
                if ef_low.contains("blur") {
                    flags |= LAYER_FLAG_BLUR;
                }
                if ef_low.contains("filmgrain") {
                    flags |= LAYER_FLAG_FILMGRAIN;
                }
                if ef_low.contains("godrays") {
                    flags |= LAYER_FLAG_GODRAYS;
                }
                if ef_low.contains("scroll") {
                    flags |= LAYER_FLAG_SCROLL;
                }
                // Đọc tham số chuẩn từ passes[*].constantshadervalues (data-driven cho cả workshop effects!)
                if let Some(passes) = e.get("passes").and_then(Value::as_array) {
                    for ps in passes {
                        if let Some(csv) = ps.get("constantshadervalues").and_then(Value::as_object) {
                            for (k, v) in csv {
                                let kl = k.to_ascii_lowercase();
                                let fv = json_f32(Some(v), 0.0);
                                if ef_low.contains("opacity") && (kl == "alpha" || kl == "opacity") {
                                    alpha = (alpha * fv.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                                } else if (kl.contains("strength") || kl.contains("amplitude")) && fv > 0.001 && ef_low.contains("wave") {
                                    wave_amp = wave_amp.max((fv * 0.06).clamp(0.0015, 0.014));
                                    flags |= LAYER_FLAG_WAVE;
                                } else if (kl.contains("shake") || kl.contains("sway")) && fv > 0.001 {
                                    shake_amp = shake_amp.max((fv * 0.004).clamp(0.001, 0.008));
                                }
                            }
                        }
                    }
                }
            }
        }
        if blend_mode == BLEND_OPAQUE {
            flags |= LAYER_FLAG_OPAQUE;
        }
        if !layer_descs.is_empty() && o.get("scale").and_then(Value::as_object).and_then(|m| m.get("script")).is_some() {
            flags |= LAYER_FLAG_HOVER_SCALE;
        }

        let (q_cx, q_cy, q_w, q_h) = if let Some((mcx, mcy, mw, mh)) = mesh_bounds {
            let sw = mw * resolved.scale[0];
            let sh = mh * resolved.scale[1];
            let scale_u = sw / iw.max(1) as f32;
            let scale_v = sh / ih.max(1) as f32;
            let orig_left = resolved.origin[0] + (mcx - mw * 0.5) * resolved.scale[0];
            let orig_top = resolved.origin[1] + (mcy + mh * 0.5) * resolved.scale[1];
            let qw = cw as f32 * scale_u;
            let qh = ch as f32 * scale_v;
            let cx = orig_left + (cx0 as f32 + cw as f32 * 0.5) * scale_u - canvas_w * 0.5;
            let cy = orig_top - (cy0 as f32 + ch as f32 * 0.5) * scale_v - canvas_h * 0.5;
            (cx, cy, qw, qh)
        } else {
            let sz = json_vec2(o.get("size"), [iw as f32, ih as f32]);
            let sw = sz[0] * resolved.scale[0];
            let sh = sz[1] * resolved.scale[1];
            let scale_u = sw / iw.max(1) as f32;
            let scale_v = sh / ih.max(1) as f32;
            let orig_left = resolved.origin[0] - sw * 0.5;
            let orig_top = resolved.origin[1] + sh * 0.5;
            let qw = cw as f32 * scale_u;
            let qh = ch as f32 * scale_v;
            let cx = orig_left + (cx0 as f32 + cw as f32 * 0.5) * scale_u - canvas_w * 0.5;
            let cy = orig_top - (cy0 as f32 + ch as f32 * 0.5) * scale_v - canvas_h * 0.5;
            (cx, cy, qw, qh)
        };

        obj_layer_idx.insert(id, layer_descs.len() as u32);
        layer_descs.push(LayerDesc {
            tex_index,
            blend_mode,
            flags,
            _pad0: 0,
            quad_cx: q_cx,
            quad_cy: q_cy,
            quad_w: q_w,
            quad_h: q_h,
            parallax_x: resolved.parallax[0],
            parallax_y: resolved.parallax[1],
            alpha,
            wave_amp,
            shake_amp,
            rot_z: resolved.rot_z,
            tint_r: tint[0],
            tint_g: tint[1],
            tint_b: tint[2],
            _pad1: 0.0,
        });
    }

    if layer_descs.is_empty() {
        return Err("Không tìm thấy layer hình ảnh hoặc video tương thích trong file .pkg này".into());
    }

    // Biên dịch toàn bộ SceneScript (JS) sang bytecode SkyVM siêu nhẹ (< 64 KB RAM khi chạy).
    let mut vm_builder = crate::skyvm_cc::SkyVmBuilder::new();
    let mut obj_to_node: HashMap<i64, u32> = HashMap::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        let org = json_vec3(o.get("origin"), [0.0, 0.0, 0.0]);
        let ang = json_vec3(o.get("angles"), [0.0, 0.0, 0.0]);
        let scl = json_vec3(o.get("scale"), [1.0, 1.0, 1.0]);
        let alpha = json_f32(o.get("alpha"), 1.0).clamp(0.0, 1.0);
        let vis = json_bool(o.get("visible"), true);
        let lidx = obj_layer_idx.get(&id).copied().unwrap_or(u32::MAX);
        let nidx = vm_builder.add_node(rwp_common::skyvm::NodeState {
            layer_idx: lidx,
            parent_idx: u32::MAX,
            origin: org,
            base_origin: org,
            angles_z: ang[2],
            base_angles_z: ang[2],
            scale: [scl[0], scl[1]],
            base_scale: [scl[0], scl[1]],
            alpha,
            base_alpha: alpha,
            visible: vis,
        });
        obj_to_node.insert(id, nidx);
    }
    let mut compiled_scripts = 0usize;
    let mut prog_nodes = Vec::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        let nidx = obj_to_node[&id];
        let pidx = o
            .get("parent")
            .and_then(Value::as_i64)
            .and_then(|pid| obj_to_node.get(&pid).copied())
            .unwrap_or(u32::MAX);
        prog_nodes.push((nidx, pidx));
        let prop_specs: [(&str, u8, [f32; 3]); 5] = [
            ("origin", rwp_common::skyvm::PROP_ORIGIN, json_vec3(o.get("origin"), [0.0; 3])),
            ("angles", rwp_common::skyvm::PROP_ANGLES, json_vec3(o.get("angles"), [0.0; 3])),
            ("scale", rwp_common::skyvm::PROP_SCALE, json_vec3(o.get("scale"), [1.0; 3])),
            ("alpha", rwp_common::skyvm::PROP_ALPHA, [json_f32(o.get("alpha"), 1.0), 0.0, 0.0]),
            ("visible", rwp_common::skyvm::PROP_VISIBLE, [if json_bool(o.get("visible"), true) { 1.0 } else { 0.0 }, 0.0, 0.0]),
        ];
        for (key, prop_id, init_val) in prop_specs {
            if let Some(prop_obj) = o.get(key).and_then(Value::as_object) {
                if let Some(script_src) = prop_obj.get("script").and_then(Value::as_str) {
                    let mut overrides: HashMap<String, f32> = HashMap::new();
                    if let Some(sp) = prop_obj.get("scriptproperties").and_then(Value::as_object) {
                        for (pk, pv) in sp {
                            if let Some(n) = pv.as_f64() {
                                overrides.insert(pk.clone(), n as f32);
                            } else if let Some(b) = pv.as_bool() {
                                overrides.insert(pk.clone(), if b { 1.0 } else { 0.0 });
                            } else if let Some(m) = pv.as_object() {
                                if let Some(n) = m.get("value").and_then(Value::as_f64) {
                                    overrides.insert(pk.clone(), n as f32);
                                } else if let Some(b) = m.get("value").and_then(Value::as_bool) {
                                    overrides.insert(pk.clone(), if b { 1.0 } else { 0.0 });
                                }
                            }
                        }
                    }
                    // Guard against WE slider-position scripts whose JSON leaves default 0.5/0.5 while `value` holds the actual placed origin.
                    let is_canvas_pos_script = key == "origin"
                        && script_src.contains("engine.canvasSize")
                        && script_src.contains("scriptProperties.x")
                        && script_src.contains("scriptProperties.y")
                        && !overrides.contains_key("x")
                        && !overrides.contains_key("y");
                    if is_canvas_pos_script && canvas_w > 1.0 && canvas_h > 1.0 {
                        overrides.insert("x".to_string(), (init_val[0] / canvas_w).clamp(0.0, 1.0));
                        overrides.insert("y".to_string(), (init_val[1] / canvas_h).clamp(0.0, 1.0));
                    }
                    if vm_builder.compile_script_with_props(
                        script_src,
                        nidx,
                        prop_id,
                        init_val,
                        if overrides.is_empty() { None } else { Some(&overrides) },
                    ) {
                        compiled_scripts += 1;
                    }
                }
            }
        }
    }
    let skvm_bytes: Option<Vec<u8>> = if compiled_scripts > 0 && vm_builder.has_scripts() {
        let mut prog = vm_builder.build();
        for (nidx, pidx) in prog_nodes {
            if let Some(n) = prog.nodes.get_mut(nidx as usize) {
                n.parent_idx = pidx;
            }
        }
        on_progress(&format!("Đã biên dịch {compiled_scripts} script JS sang SkyVM bytecode"));
        Some(prog.to_bytes())
    } else {
        None
    };

    let layers_off = RWPS_HEADER_SIZE as u64;
    let textures_off = layers_off + (layer_descs.len() * std::mem::size_of::<LayerDesc>()) as u64;
    let emitters_off = textures_off + (tex_descs.len() * std::mem::size_of::<TexDesc>()) as u64;
    let raw_tex_off = emitters_off + (emitters.len() * std::mem::size_of::<EmitterDesc>()) as u64;
    let tex_off = (raw_tex_off + 4095) & !4095;
    let mut cur = tex_off;
    for (td, b) in tex_descs.iter_mut().zip(blobs.iter()) {
        td.offset_bytes = cur;
        cur += (b.len() as u64 + 15) & !15;
    }

    let stem = sanitize_name(&item.title, &item.id);
    let out_path = paths::cache_dir().join(format!("{stem}.rwps"));
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = out_path.with_extension("rwps.part");
    on_progress("Đang ghi file .rwps v2…");
    {
        let f = File::create(&tmp).map_err(|e| format!("Không tạo được file đích: {e}"))?;
        let mut w = BufWriter::with_capacity(512 * 1024, f);
        let mut hdr = encode_header(&RwpsHeader {
            version: VERSION_RWPS,
            canvas_w: canvas_w.round() as u32,
            canvas_h: canvas_h.round() as u32,
            layer_count: layer_descs.len() as u32,
            parallax_amt: par_amt,
            parallax_inf: par_inf,
            parallax_del: par_del,
            layers_off: layers_off as u32,
            tex_off: tex_off as u32,
            scene_flags,
            tex_count: tex_descs.len() as u32,
            textures_off: textures_off as u32,
            emitter_count: emitters.len() as u32,
            emitters_off: emitters_off as u32,
            scene3d: None,
        });
        let emtx_bytes: Option<Vec<u8>> = if !em_meta.is_empty() {
            let mut eb = Vec::with_capacity(em_meta.len() * 8);
            for &(ti, bm) in &em_meta {
                eb.extend_from_slice(&ti.to_le_bytes());
                eb.extend_from_slice(&bm.to_le_bytes());
            }
            Some(eb)
        } else {
            None
        };
        let mut trailer_off = cur;
        if let Some(ref eb) = emtx_bytes {
            let off = rwp_common::rwps::EMTX_HDR_OFF;
            hdr[off..off + 4].copy_from_slice(rwp_common::rwps::EMTX_MAGIC);
            hdr[off + 4..off + 8].copy_from_slice(&(trailer_off as u32).to_le_bytes());
            hdr[off + 8..off + 12].copy_from_slice(&(eb.len() as u32).to_le_bytes());
            trailer_off += eb.len() as u64;
        }
        if let Some(ref sb) = skvm_bytes {
            let off = rwp_common::skyvm::SKVM_HDR_OFF;
            hdr[off..off + 4].copy_from_slice(rwp_common::skyvm::SKVM_MAGIC);
            hdr[off + 4..off + 8].copy_from_slice(&(trailer_off as u32).to_le_bytes());
            hdr[off + 8..off + 12].copy_from_slice(&(sb.len() as u32).to_le_bytes());
        }
        w.write_all(&hdr).map_err(|e| e.to_string())?;
        for d in &layer_descs {
            w.write_all(&d.to_bytes()).map_err(|e| e.to_string())?;
        }
        for td in &tex_descs {
            w.write_all(&td.to_bytes()).map_err(|e| e.to_string())?;
        }
        for em in &emitters {
            w.write_all(&em.to_bytes()).map_err(|e| e.to_string())?;
        }
        let pad = (tex_off - raw_tex_off) as usize;
        if pad > 0 {
            w.write_all(&vec![0u8; pad]).map_err(|e| e.to_string())?;
        }
        for b in &blobs {
            w.write_all(b).map_err(|e| e.to_string())?;
            let p = (16 - (b.len() % 16)) % 16;
            if p > 0 {
                w.write_all(&vec![0u8; p]).map_err(|e| e.to_string())?;
            }
        }
        if let Some(ref eb) = emtx_bytes {
            w.write_all(eb).map_err(|e| e.to_string())?;
        }
        if let Some(ref sb) = skvm_bytes {
            w.write_all(sb).map_err(|e| e.to_string())?;
        }
        w.flush().map_err(|e| e.to_string())?;
    }
    let _ = fs::rename(&tmp, &out_path);

    if let Some(prev) = &item.preview_path {
        if let Ok(img) = image::open(prev) {
            let thumb = img.thumbnail(640, 360).to_rgb8();
            let _ = thumb.save(out_path.with_extension("jpg"));
        }
    }

    Ok(WeConvertStats {
        output_path: out_path,
        layers: layer_descs.len(),
        unique_textures: tex_descs.len(),
        emitters: emitters.len(),
        original_vram_bytes: orig_vram,
        rwps_vram_bytes: rwps_vram,
        output_bytes: cur,
        is_video: false,
    })
}

// =====================================================================
//  RWPS v3 — Native 3D Scene Converter (MDLV0023 + mesh/tex optimizer)
// =====================================================================

struct ParsedSubmesh {
    mat_path: String,
    vtx_bytes: Vec<u8>,
    idx_bytes: Vec<u8>,
    vtx_count: u32,
    idx_count: u32,
    is_u32: bool,
    orig_bytes: u64,
}

fn build_uv_sphere(segs: usize, rings: usize, rx: f32, ry: f32, rz: f32) -> (Vec<u8>, Vec<u8>, u32, u32) {
    let mut vbuf = Vec::with_capacity((segs + 1) * (rings + 1) * VERTEX3D_SIZE);
    let mut ibuf = Vec::with_capacity(segs * rings * 6 * 2);
    for iy in 0..=rings {
        let v = iy as f32 / rings as f32;
        let phi = v * std::f32::consts::PI; // 0 = +Y pole, PI = -Y pole
        let (sp, cp) = phi.sin_cos();
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let theta = u * std::f32::consts::TAU;
            let (st, ct) = theta.sin_cos();
            let nx = sp * st;
            let ny = cp;
            let nz = sp * ct;
            let vert = Vertex3D {
                pos: [nx * rx, ny * ry, nz * rz],
                normal: [
                    f32_to_snorm16(nx),
                    f32_to_snorm16(ny),
                    f32_to_snorm16(nz),
                    0,
                ],
                uv: [f32_to_f16(u), f32_to_f16(v)],
            };
            vbuf.extend_from_slice(&vert.to_bytes());
        }
    }
    let row = segs + 1;
    for iy in 0..rings {
        for ix in 0..segs {
            let a = (iy * row + ix) as u16;
            let b = a + 1;
            let c = ((iy + 1) * row + ix) as u16;
            let d = c + 1;
            // CCW outward winding
            for idx in [a, c, b, b, c, d] {
                ibuf.extend_from_slice(&idx.to_le_bytes());
            }
        }
    }
    let vc = ((segs + 1) * (rings + 1)) as u32;
    let ic = (segs * rings * 6) as u32;
    (vbuf, ibuf, vc, ic)
}

fn parse_mdl_3d_submeshes(mdl: &[u8]) -> Vec<ParsedSubmesh> {
    let mut out = Vec::new();
    if mdl.len() < 32 || !mdl.starts_with(b"MDLV0023") {
        return out;
    }
    let u32_b = |o: usize| u32::from_le_bytes([mdl[o], mdl[o + 1], mdl[o + 2], mdl[o + 3]]);
    let f32_b = |o: usize| f32::from_le_bytes([mdl[o], mdl[o + 1], mdl[o + 2], mdl[o + 3]]);
    let sub_count = u32_b(17) as usize;
    let mut o = 21usize;

    for sm in 0..sub_count.min(16) {
        if sm > 0 {
            if o + 6 > mdl.len() {
                break;
            }
            o += 6;
        }
        let Some(rel_nul) = mdl[o..].iter().position(|&b| b == 0) else {
            break;
        };
        let mat_path = String::from_utf8_lossy(&mdl[o..o + rel_nul]).to_string();
        o += rel_nul + 1;
        if o + 4 + 24 + 8 > mdl.len() {
            break;
        }
        o += 4; // unk flag
        let bmin = [f32_b(o), f32_b(o + 4), f32_b(o + 8)];
        let bmax = [f32_b(o + 12), f32_b(o + 16), f32_b(o + 20)];
        o += 24;
        let vfmt = u32_b(o);
        let vbytes = u32_b(o + 4) as usize;
        o += 8;
        let vstart = o;
        if vstart + vbytes + 4 > mdl.len() {
            break;
        }
        o += vbytes;
        let ibytes = u32_b(o) as usize;
        o += 4;
        let istart = o;
        if istart + ibytes > mdl.len() {
            break;
        }
        o += ibytes;

        let mut stride = 0usize;
        let has_nrm = (vfmt & 0x2) != 0;
        let has_tan = (vfmt & 0x4) != 0;
        let has_uv = (vfmt & 0x8) != 0;
        if (vfmt & 0x1) != 0 {
            stride += 12;
        }
        if has_nrm {
            stride += 12;
        }
        if has_tan {
            stride += 16;
        }
        if has_uv {
            stride += 8;
        }
        if stride < 12 || vbytes % stride != 0 {
            continue;
        }
        let vcount = vbytes / stride;
        let src_u32 = vcount > 65535;
        let idx_stride = if src_u32 { 4usize } else { 2usize };
        if ibytes < idx_stride * 3 || ibytes % (idx_stride * 3) != 0 {
            continue;
        }
        let tri_count = ibytes / (idx_stride * 3);
        let orig_bytes = (vbytes + ibytes) as u64;

        let nrm_off = 12usize;
        let uv_off = 12 + if has_nrm { 12 } else { 0 } + if has_tan { 16 } else { 0 };
        let read_idx = |pos: usize| -> usize {
            if src_u32 {
                u32::from_le_bytes([mdl[pos], mdl[pos + 1], mdl[pos + 2], mdl[pos + 3]]) as usize
            } else {
                u16::from_le_bytes([mdl[pos], mdl[pos + 1]]) as usize
            }
        };
        let pack_vert = |vi: usize| -> Vertex3D {
            let vo = vstart + vi * stride;
            let px = f32_b(vo);
            let py = f32_b(vo + 4);
            let pz = f32_b(vo + 8);
            let (nx, ny, nz) = if has_nrm {
                (f32_b(vo + nrm_off), f32_b(vo + nrm_off + 4), f32_b(vo + nrm_off + 8))
            } else {
                (0.0, 1.0, 0.0)
            };
            let (u, v) = if has_uv {
                (f32_b(vo + uv_off), f32_b(vo + uv_off + 4))
            } else {
                (0.0, 0.0)
            };
            Vertex3D {
                pos: [px, py, pz],
                normal: [f32_to_snorm16(nx), f32_to_snorm16(ny), f32_to_snorm16(nz), 0],
                uv: [f32_to_f16(u), f32_to_f16(v)],
            }
        };

        // Optimize giant meshes (> 50k tris):
        // 1. Nearly-spherical unit blob (Saturn 1.04M tris!) -> crisp 64×48 UV sphere (6k tris, 0.14% size!)
        let sx = (bmax[0] - bmin[0]) * 0.5;
        let sy = (bmax[1] - bmin[1]) * 0.5;
        let sz = (bmax[2] - bmin[2]) * 0.5;
        let cx = (bmax[0] + bmin[0]) * 0.5;
        let cy = (bmax[1] + bmin[1]) * 0.5;
        let cz = (bmax[2] + bmin[2]) * 0.5;
        let is_unit_sphere = tri_count > 50_000
            && sx > 0.5
            && sy > 0.5
            && sz > 0.5
            && (sx / sy - 1.0).abs() < 0.12
            && (sx / sz - 1.0).abs() < 0.12
            && cx.abs() < 0.1
            && cy.abs() < 0.1
            && cz.abs() < 0.1;

        if is_unit_sphere {
            let (vb, ib, vc, ic) = build_uv_sphere(64, 48, sx, sy, sz);
            out.push(ParsedSubmesh {
                mat_path,
                vtx_bytes: vb,
                idx_bytes: ib,
                vtx_count: vc,
                idx_count: ic,
                is_u32: false,
                orig_bytes,
            });
            continue;
        }

        // 2. Massive rock-soup / asteroid belt (> 50k tris) -> evenly stride-sample triangles (~21k tris max, u16!)
        if tri_count > 50_000 {
            let max_tris = 21_000usize;
            let step = (tri_count as f64 / max_tris as f64).max(1.0);
            let mut vb = Vec::with_capacity(max_tris * 3 * VERTEX3D_SIZE);
            let mut ib = Vec::with_capacity(max_tris * 3 * 2);
            let mut out_v = 0u32;
            let mut k = 0usize;
            while k < max_tris {
                let ti = ((k as f64) * step) as usize;
                if ti >= tri_count || out_v + 3 > 65535 {
                    break;
                }
                let io = istart + ti * idx_stride * 3;
                let i0 = read_idx(io);
                let i1 = read_idx(io + idx_stride);
                let i2 = read_idx(io + idx_stride * 2);
                if i0 < vcount && i1 < vcount && i2 < vcount {
                    for vi in [i0, i1, i2] {
                        vb.extend_from_slice(&pack_vert(vi).to_bytes());
                        ib.extend_from_slice(&(out_v as u16).to_le_bytes());
                        out_v += 1;
                    }
                }
                k += 1;
            }
            if out_v >= 3 {
                out.push(ParsedSubmesh {
                    mat_path,
                    vtx_bytes: vb,
                    idx_bytes: ib,
                    vtx_count: out_v,
                    idx_count: out_v,
                    is_u32: false,
                    orig_bytes,
                });
            }
            continue;
        }

        // 3. Normal mesh -> pack all vertices compactly (24 B/vert)
        let mut vb = Vec::with_capacity(vcount * VERTEX3D_SIZE);
        for vi in 0..vcount {
            vb.extend_from_slice(&pack_vert(vi).to_bytes());
        }
        let is_u32 = vcount > 65535;
        let mut ib = Vec::with_capacity(tri_count * 3 * if is_u32 { 4 } else { 2 });
        let mut ic = 0u32;
        for ti in 0..tri_count {
            let io = istart + ti * idx_stride * 3;
            let i0 = read_idx(io);
            let i1 = read_idx(io + idx_stride);
            let i2 = read_idx(io + idx_stride * 2);
            if i0 < vcount && i1 < vcount && i2 < vcount {
                if is_u32 {
                    ib.extend_from_slice(&(i0 as u32).to_le_bytes());
                    ib.extend_from_slice(&(i1 as u32).to_le_bytes());
                    ib.extend_from_slice(&(i2 as u32).to_le_bytes());
                } else {
                    ib.extend_from_slice(&(i0 as u16).to_le_bytes());
                    ib.extend_from_slice(&(i1 as u16).to_le_bytes());
                    ib.extend_from_slice(&(i2 as u16).to_le_bytes());
                }
                ic += 3;
            }
        }
        if ic >= 3 {
            out.push(ParsedSubmesh {
                mat_path,
                vtx_bytes: vb,
                idx_bytes: ib,
                vtx_count: vcount as u32,
                idx_count: ic,
                is_u32,
                orig_bytes,
            });
        }
    }
    out
}

/// Giải mã texture 3D sang BC1/BC3 với giới hạn cạnh tối đa (`max_dim`) để giữ VRAM gọn
/// trên GPU cũ (ví dụ Saturn 6528×3264 -> 2048×1024 BC1 = ~1 MB thay vì 21 MB!).
fn decode_we_tex_3d(data: &[u8], max_dim: usize) -> Result<ConvertedTex, String> {
    if data.len() < 87 || !data.starts_with(b"TEXV") {
        return Err("Header .tex không hợp lệ".into());
    }
    let fmt = i32_at(data, 18);
    let tw = i32_at(data, 26) as usize;
    let th = i32_at(data, 30) as usize;
    let iw = i32_at(data, 34).max(1) as usize;
    let ih = i32_at(data, 38).max(1) as usize;
    let bmag = data.get(46..54).unwrap_or(&[]);
    let (mw, mh, lz4, dec, raw, data_off) = if bmag == b"TEXB0001" || bmag == b"TEXB0002" {
        (
            i32_at(data, 63) as usize,
            i32_at(data, 67) as usize,
            i32_at(data, 71) != 0,
            i32_at(data, 75) as usize,
            i32_at(data, 79) as usize,
            83usize,
        )
    } else if bmag == b"TEXB0003" {
        (
            i32_at(data, 67) as usize,
            i32_at(data, 71) as usize,
            i32_at(data, 75) != 0,
            i32_at(data, 79) as usize,
            i32_at(data, 83) as usize,
            87usize,
        )
    } else if bmag == b"TEXB0004" {
        (
            i32_at(data, 71) as usize,
            i32_at(data, 75) as usize,
            i32_at(data, 79) != 0,
            i32_at(data, 83) as usize,
            i32_at(data, 87) as usize,
            91usize,
        )
    } else {
        return Err("Phiên bản TEXB chưa hỗ trợ".into());
    };
    if data_off + raw > data.len() {
        return Err("Dữ liệu mip0 trong .tex bị cắt cụt".into());
    }
    let payload = &data[data_off..data_off + raw];
    let mip0 = if lz4 && dec > 0 {
        lz4_decompress(payload, dec)
    } else {
        payload.to_vec()
    };

    // Passthrough native BC1/BC3 from WE without lossy decode/re-encode (zero blocky dark artifacts!)
    if (fmt == 4 || fmt == 7) && mw >= 4 && mh >= 4 && (mw & 3) == 0 && (mh & 3) == 0
        && mw <= max_dim && mh <= max_dim && iw == mw && ih == mh
    {
        let is_bc3 = fmt == 4;
        let bpb = if is_bc3 { 16usize } else { 8usize };
        let expected = (mw / 4) * (mh / 4) * bpb;
        if mip0.len() >= expected {
            let orig_vram = (tw as u64) * (th as u64) / if is_bc3 { 1 } else { 2 };
            return Ok(ConvertedTex {
                blob: mip0[..expected].to_vec(),
                cw: mw as u32,
                ch: mh as u32,
                iw: mw as u32,
                ih: mh as u32,
                cx0: 0,
                cy0: 0,
                dxgi_fmt: if is_bc3 { DXGI_BC3_UNORM } else { DXGI_BC1_UNORM },
                orig_vram,
                has_trans: is_bc3,
                mesh_bounds: None,
            });
        }
    }

    let (rgba, w, h, orig_vram, has_alpha) = if fmt == 4 || fmt == 7 {
        let is_bc3 = fmt == 4;
        let bpb = if is_bc3 { 16usize } else { 8usize };
        if mw < 4 || mh < 4 || mip0.len() < (mw / 4) * (mh / 4) * bpb {
            return Err("Dữ liệu BC trong .tex không đủ".into());
        }
        let orig_vram = (tw as u64) * (th as u64) / if is_bc3 { 1 } else { 2 };
        let full = decode_bc_to_rgba(&mip0, mw, mh, is_bc3);
        let cw = iw.min(mw);
        let ch = ih.min(mh);
        let mut crop = vec![0u8; cw * ch * 4];
        let mut any_trans = false;
        for y in 0..ch {
            let src = &full[y * mw * 4..y * mw * 4 + cw * 4];
            if is_bc3 && !any_trans {
                for px in src.chunks_exact(4) {
                    if px[3] < 245 {
                        any_trans = true;
                        break;
                    }
                }
            }
            crop[y * cw * 4..(y + 1) * cw * 4].copy_from_slice(src);
        }
        (crop, cw, ch, orig_vram, any_trans)
    } else if mip0.starts_with(b"\x89PNG") || mip0.starts_with(b"\xff\xd8\xff") {
        let img = image::load_from_memory(&mip0).map_err(|e| e.to_string())?.to_rgba8();
        let (w, h) = img.dimensions();
        let raw = img.into_raw();
        let any_trans = raw.chunks_exact(4).any(|p| p[3] < 245);
        (raw, w as usize, h as usize, (w as u64) * (h as u64) * 4, any_trans)
    } else if fmt == 0 && mip0.len() >= mw * mh * 4 {
        let cw = iw.min(mw);
        let ch = ih.min(mh);
        let mut crop = vec![0u8; cw * ch * 4];
        for y in 0..ch {
            crop[y * cw * 4..(y + 1) * cw * 4].copy_from_slice(&mip0[y * mw * 4..y * mw * 4 + cw * 4]);
        }
        let any_trans = crop.chunks_exact(4).any(|p| p[3] < 245);
        (crop, cw, ch, (tw as u64) * (th as u64) * 4, any_trans)
    } else {
        return Err(format!("Bỏ qua .tex 3D fmt={fmt}"));
    };

    // Resize xuống tối đa max_dim nếu quá lớn (chia hết cho 4)
    let (final_rgba, fw, fh) = if w > max_dim || h > max_dim {
        let sc = (max_dim as f32 / w.max(h) as f32).min(1.0);
        let nw = (((w as f32 * sc).round() as usize) & !3).max(4);
        let nh = (((h as f32 * sc).round() as usize) & !3).max(4);
        let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or("RGBA lỗi")?;
        let resized = image::imageops::resize(&img, nw as u32, nh as u32, image::imageops::FilterType::Triangle);
        (resized.into_raw(), nw, nh)
    } else {
        let nw = (w & !3).max(4);
        let nh = (h & !3).max(4);
        if nw == w && nh == h {
            (rgba, w, h)
        } else {
            let mut out = vec![0u8; nw * nh * 4];
            for y in 0..nh.min(h) {
                let n = nw.min(w) * 4;
                out[y * nw * 4..y * nw * 4 + n].copy_from_slice(&rgba[y * w * 4..y * w * 4 + n]);
            }
            (out, nw, nh)
        }
    };

    let bx_cnt = fw / 4;
    let by_cnt = fh / 4;
    let bpb = if has_alpha { 16usize } else { 8usize };
    let mut blob = vec![0u8; bx_cnt * by_cnt * bpb];
    let stride = fw * 4;
    for by in 0..by_cnt {
        for bx in 0..bx_cnt {
            let off = (by * bx_cnt + bx) * bpb;
            if has_alpha {
                encode_bc3_block(&final_rgba, stride, bx, by, fw, fh, &mut blob[off..off + 16]);
            } else {
                encode_bc1_block(&final_rgba, stride, bx, by, fw, fh, &mut blob[off..off + 8]);
            }
        }
    }
    Ok(ConvertedTex {
        blob,
        cw: fw as u32,
        ch: fh as u32,
        iw: fw as u32,
        ih: fh as u32,
        cx0: 0,
        cy0: 0,
        dxgi_fmt: if has_alpha { DXGI_BC3_UNORM } else { DXGI_BC1_UNORM },
        orig_vram,
        has_trans: has_alpha,
        mesh_bounds: None,
    })
}

type WeMat4 = [[f32; 4]; 4];

fn we_slider_default(script: &str, name: &str) -> Option<f32> {
    let key = format!("name: '{}'", name);
    let idx = script.find(&key)?;
    let rest = &script[idx + key.len()..];
    let vpos = rest.find("value:")?;
    let vrest = rest[vpos + 6..].trim_start();
    let end = vrest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(vrest.len());
    vrest[..end].parse::<f32>().ok()
}

/// Lấy origin/angles/scale ở trạng thái ổn định (sau intro ~6s) từ scene.json WE.
/// Script của tác giả không chạy trong player nên converter trích giá trị cuối từ scriptProperties.
fn we_obj_vec(o: &Value, key: &str, default: [f32; 3]) -> [f32; 3] {
    if let Some(sc) = o.get(key).and_then(|v| v.get("script")).and_then(Value::as_str) {
        if key == "origin" && sc.contains("findCurrentSegment") && sc.contains("defx") {
            if let (Some(x), Some(y), Some(z)) = (
                we_slider_default(sc, "defx"),
                we_slider_default(sc, "defy"),
                we_slider_default(sc, "defz"),
            ) {
                return [x, y, z];
            }
        }
        if key == "angles" && sc.contains("scriptProperties.b") && sc.contains("value.y") {
            if let Some(b) = we_slider_default(sc, "b") {
                return [0.0, b.to_radians(), 0.0];
            }
        }
    }
    json_vec3(o.get(key), default)
}

fn we_m4_identity() -> WeMat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn we_m4_mul(a: WeMat4, b: WeMat4) -> WeMat4 {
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

fn we_m4_scale(s: [f32; 3]) -> WeMat4 {
    [
        [s[0], 0.0, 0.0, 0.0],
        [0.0, s[1], 0.0, 0.0],
        [0.0, 0.0, s[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn we_m4_trans(t: [f32; 3]) -> WeMat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// Euler XYZ row-vector: Rx * Ry * Rz (giống hệt `m4_euler` trong rwp-player).
fn we_m4_euler(e: [f32; 3]) -> WeMat4 {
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
    we_m4_mul(we_m4_mul(rx, ry), rz)
}

fn we_world_matrix(
    by_id: &HashMap<i64, &Value>,
    id: i64,
    cache: &mut HashMap<i64, WeMat4>,
    depth: u32,
) -> WeMat4 {
    if let Some(&m) = cache.get(&id) {
        return m;
    }
    if depth > 24 {
        return we_m4_identity();
    }
    let Some(o) = by_id.get(&id).copied() else {
        return we_m4_identity();
    };
    let origin = we_obj_vec(o, "origin", [0.0, 0.0, 0.0]);
    let angles = we_obj_vec(o, "angles", [0.0, 0.0, 0.0]);
    let scale = we_obj_vec(o, "scale", [1.0, 1.0, 1.0]);
    let local = we_m4_mul(
        we_m4_mul(we_m4_scale(scale), we_m4_euler(angles)),
        we_m4_trans(origin),
    );
    let world = match o.get("parent").and_then(Value::as_i64) {
        Some(pid) => we_m4_mul(local, we_world_matrix(by_id, pid, cache, depth + 1)),
        None => local,
    };
    cache.insert(id, world);
    world
}

fn we_ancestor_script_contains(
    by_id: &HashMap<i64, &Value>,
    start_parent: Option<i64>,
    needle: &str,
) -> bool {
    let mut cur = start_parent;
    let mut depth = 0;
    while let Some(pid) = cur {
        if depth > 24 {
            break;
        }
        depth += 1;
        let Some(o) = by_id.get(&pid).copied() else {
            break;
        };
        for key in ["origin", "angles", "scale"] {
            if let Some(sc) = o.get(key).and_then(|v| v.get("script")).and_then(Value::as_str) {
                if sc.contains(needle) {
                    return true;
                }
            }
        }
        cur = o.get("parent").and_then(Value::as_i64);
    }
    false
}

fn convert_pkg_to_rwps_3d(
    item: &WeItem,
    pkg: &mut PkgArchive,
    scene: &Value,
    mut on_progress: impl FnMut(&str),
) -> Result<WeConvertStats, String> {
    on_progress("Đang phân tích scene 3D (.rwps v3)…");
    let gen = scene.get("general");
    let cam = scene.get("camera");
    let mut cam_eye = cam.map(|c| json_vec3(c.get("eye"), [0.0, 1.0, 4.0])).unwrap_or([0.0, 1.0, 4.0]);
    let mut cam_center = cam.map(|c| json_vec3(c.get("center"), [0.0, 0.0, 0.0])).unwrap_or([0.0, 0.0, 0.0]);
    let mut cam_up = cam.map(|c| json_vec3(c.get("up"), [0.0, 1.0, 0.0])).unwrap_or([0.0, 1.0, 0.0]);
    let fov_deg = gen.map(|g| json_f32(g.get("fov"), 50.0)).unwrap_or(50.0).clamp(20.0, 110.0);
    let near_z = 0.05f32;
    let far_z = 500.0f32;
    let clear_color = gen.map(|g| json_vec3(g.get("clearcolor"), [0.01, 0.01, 0.02])).unwrap_or([0.01, 0.01, 0.02]);
    let ambient_raw = gen.map(|g| json_vec3(g.get("ambientcolor"), [0.0, 0.0, 0.0])).unwrap_or([0.0, 0.0, 0.0]);
    // WE để ambient = 0 (đen tuyệt đối); thêm fill rất nhỏ để mặt tối còn chi tiết
    let ambient_color = [
        ambient_raw[0].max(0.035),
        ambient_raw[1].max(0.034),
        ambient_raw[2].max(0.036),
    ];

    let objs = scene
        .get("objects")
        .and_then(Value::as_array)
        .ok_or_else(|| "scene.json không có danh sách objects".to_string())?;
    let mut by_id: HashMap<i64, &Value> = HashMap::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        by_id.insert(id, o);
    }

    // Hướng sáng: fit theo preview WE (đèn chiếu gần như từ bên trái màn hình, hơi chếch
    // lên và hơi hướng về phía camera) thay vì script ngày giờ thực của WE
    let v3_cross = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let v3_norm = |a: [f32; 3]| -> [f32; 3] {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let fwd = v3_norm([
        cam_center[0] - cam_eye[0],
        cam_center[1] - cam_eye[1],
        cam_center[2] - cam_eye[2],
    ]);
    let zback = [-fwd[0], -fwd[1], -fwd[2]];
    let right = v3_norm(v3_cross(cam_up, zback));
    let upv = v3_norm(v3_cross(zback, right));
    let sun_dir = v3_norm([
        -0.96 * right[0] + 0.07 * upv[0] + 0.27 * zback[0],
        -0.96 * right[1] + 0.07 * upv[1] + 0.27 * zback[1],
        -0.96 * right[2] + 0.07 * upv[2] + 0.27 * zback[2],
    ]);
    let mut sun_color = [1.0f32, 0.96, 0.90];
    let mut sun_intensity = 1.35f32;
    for o in objs {
        if o.get("light").and_then(Value::as_str) == Some("ldirectional") {
            let c = json_vec3(o.get("color"), [1.0, 1.0, 1.0]);
            sun_color = [c[0], c[1] * 0.97, c[2] * 0.91];
            let raw_i = json_f32(o.get("intensity"), 5.0);
            // Quy đổi cường độ đèn WE (5.0) sang thang ACES của player
            sun_intensity = (raw_i * 0.27).clamp(0.3, 4.0);
            break;
        }
    }

    let mut world_cache: HashMap<i64, WeMat4> = HashMap::new();

    // Dùng thẳng ma trận thế giới thật từ scene.json (0 hardcode góc nghiêng riêng cho 1 scene).
    let ring_equator: Option<([f32; 9], [f32; 9])> = None;

    let mut tex_cache: HashMap<String, u32> = HashMap::new();
    let mut tex_descs: Vec<TexDesc> = Vec::new();
    let mut tex_blobs: Vec<Vec<u8>> = Vec::new();

    let mut mesh_cache: HashMap<String, Vec<(u32, String)>> = HashMap::new();
    let mut mesh_descs: Vec<MeshDesc> = Vec::new();
    let mut mesh_blobs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut nodes3d: Vec<Node3DDesc> = Vec::new();
    let mut node3d_obj_id: Vec<i64> = Vec::new();

    let mut orig_vram = 0u64;
    let mut rwps_vram = 0u64;
    let mut shadow_radius = 0.0f32;
    let mut shadow_center = [0.0f32; 3];

    // Lấy spin tự động từ script cha + ma trận xoay thế giới của cha (đã bake cả hierarchy)
    let parent_frame = |start_parent: Option<i64>, cache: &mut HashMap<i64, WeMat4>| -> ([f32; 3], [f32; 9], f32) {
        let mut spin = [0.0f32; 3];
        let mut cur = start_parent;
        let mut depth = 0;
        while let Some(pid) = cur {
            if depth > 12 {
                break;
            }
            depth += 1;
            let Some(pobj) = by_id.get(&pid) else {
                break;
            };
            if let Some(sc) = pobj.get("angles").and_then(|v| v.get("script")).and_then(Value::as_str) {
                if sc.contains("baseRotationTime") {
                    // Hành tinh / vành đai quay êm (~1 vòng mỗi 90-120 giây cho đẹp mắt)
                    let mult = if sc.contains("0.8*shared.kv") { 0.045 } else { 0.055 };
                    spin[1] += mult;
                } else if sc.contains("value.z+=") {
                    spin[2] += 0.08;
                }
            }
            cur = pobj.get("parent").and_then(Value::as_i64);
        }
        let pw = match start_parent {
            Some(pid) => we_world_matrix(&by_id, pid, cache, 0),
            None => we_m4_identity(),
        };
        let mut r = [0.0f32; 9];
        let mut avg_s = 0.0f32;
        for row in 0..3 {
            let v = [pw[row][0], pw[row][1], pw[row][2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let s = if l > 1e-6 { l } else { 1.0 };
            avg_s += s;
            r[row * 3] = v[0] / s;
            r[row * 3 + 1] = v[1] / s;
            r[row * 3 + 2] = v[2] / s;
        }
        if let Some((orig, cal)) = ring_equator {
            if (0..9).all(|i| (r[i] - orig[i]).abs() < 0.02) {
                r = cal;
            }
        }
        (spin, r, avg_s / 3.0)
    };

    for o in objs {
        let Some(model_path) = o.get("model").and_then(Value::as_str) else {
            continue;
        };
        if !json_bool(o.get("visible"), true) || nodes3d.len() >= MAX_NODES_3D {
            continue;
        }
        let name = o.get("name").and_then(Value::as_str).unwrap_or("");
        let low_name = name.to_ascii_lowercase();
        let local_pos = we_obj_vec(o, "origin", [0.0, 0.0, 0.0]);
        let rot_local = we_obj_vec(o, "angles", [0.0, 0.0, 0.0]);
        let local_scale = we_obj_vec(o, "scale", [1.0, 1.0, 1.0]);
        let is_skybox = local_scale[0].abs() > 100.0
            || name.contains("天空盒")
            || low_name.contains("skybox");
        let is_ring = name.contains("环") && !name.contains("赤道") || low_name.contains("ring");
        let is_asteroid = name.contains("陨石") || low_name.contains("asteroid");
        let is_sun_obj = low_name.contains("sun");

        // Bỏ qua vệ tinh nhân tạo (model scene.mdl) do script shared.sh_posx điều khiển
        if we_ancestor_script_contains(&by_id, o.get("parent").and_then(Value::as_i64), "sh_posx") {
            continue;
        }
        // Bỏ qua các bản sao mặt trời `sun` trùng ở tọa độ 0 khi không có script shared.sun_posx
        if is_sun_obj && local_pos == [0.0, 0.0, 0.0] {
            continue;
        }
        // Bỏ qua các tiểu vệ tinh s1..s17 trùng tại gốc 0 khi không có vị trí riêng
        if low_name.starts_with('s') && low_name[1..].chars().all(|c| c.is_ascii_digit()) && local_pos == [0.0, 0.0, 0.0] {
            continue;
        }

        let oid = o.get("id").and_then(Value::as_i64).unwrap_or(-1);
        let ow = if oid >= 0 {
            we_world_matrix(&by_id, oid, &mut world_cache, 0)
        } else {
            we_m4_identity()
        };
        let (mut spin_vel, parent_rot, parent_scale) =
            parent_frame(o.get("parent").and_then(Value::as_i64), &mut world_cache);
        let pos = if is_skybox {
            [0.0, 0.0, 0.0]
        } else {
            [ow[3][0], ow[3][1], ow[3][2]]
        };
        let world_scale = [
            local_scale[0] * parent_scale,
            local_scale[1] * parent_scale,
            local_scale[2] * parent_scale,
        ];
        if is_skybox {
            spin_vel = [0.0, 0.0015, 0.0];
        } else if is_ring && spin_vel[1].abs() < 0.001 {
            // Vành đai quay êm quanh trục Y cục bộ (nằm phẳng tuyệt đối trong mặt phẳng xích đạo cha)
            spin_vel = [0.0, 0.045, 0.0];
        } else if is_asteroid && spin_vel[1].abs() < 0.001 {
            spin_vel = [0.0, 0.032, 0.0];
        }

        // Nhận diện hành tinh đổ bóng thuần hình học: vật thể không phải skybox/ring/asteroid lớn nhất.
        if !is_ring && !is_asteroid && !is_skybox {
            let rad = world_scale[0].max(world_scale[1]).max(world_scale[2]);
            if rad > 0.15 && rad * 0.97 > shadow_radius {
                shadow_radius = rad * 0.97;
                shadow_center = pos;
            }
        }

        let sub_refs = if let Some(cached) = mesh_cache.get(model_path) {
            cached.clone()
        } else {
            on_progress(&format!("Đang tối ưu mesh 3D: {name}…"));
            let Ok(mdl_bytes) = pkg.read_entry(model_path) else {
                continue;
            };
            let subs = parse_mdl_3d_submeshes(&mdl_bytes);
            drop(mdl_bytes);
            let mut list = Vec::new();
            for s in subs {
                if mesh_descs.len() >= MAX_MESHES {
                    break;
                }
                orig_vram += s.orig_bytes;
                rwps_vram += (s.vtx_bytes.len() + s.idx_bytes.len()) as u64;
                let mi = mesh_descs.len() as u32;
                mesh_descs.push(MeshDesc {
                    vtx_off: 0,
                    idx_off: 0,
                    vtx_count: s.vtx_count,
                    idx_count: s.idx_count,
                    flags: if s.is_u32 { MESH_FLAG_U32_INDEX } else { 0 },
                    _pad: 0,
                });
                mesh_blobs.push((s.vtx_bytes, s.idx_bytes));
                list.push((mi, s.mat_path));
            }
            mesh_cache.insert(model_path.to_string(), list.clone());
            list
        };

        for (mi, mat_path) in sub_refs {
            if nodes3d.len() >= MAX_NODES_3D {
                break;
            }
            let mut tex_index = u32::MAX;
            let mut blend_mode = BLEND_OPAQUE;
            let mut flags = 0u32;
            let mut color = [1.0f32, 1.0, 1.0];
            let mut alpha = 1.0f32;
            let mut emissive = 0.0f32;
            let mut roughness = 0.78f32;
            let mut metallic = 0.08f32;

            if is_skybox {
                flags |= NODE3D_FLAG_SKYBOX | NODE3D_FLAG_UNLIT | NODE3D_FLAG_DOUBLE_SIDED | NODE3D_FLAG_NO_DEPTH_WRITE;
                emissive = 1.15;
            }
            if is_ring {
                flags |= NODE3D_FLAG_DOUBLE_SIDED | NODE3D_FLAG_RING_SHADOW | NODE3D_FLAG_NO_DEPTH_WRITE | NODE3D_FLAG_RING;
                blend_mode = BLEND_ALPHA;
            }
            if is_asteroid {
                flags |= NODE3D_FLAG_DOUBLE_SIDED | NODE3D_FLAG_RING_SHADOW;
                blend_mode = BLEND_OPAQUE;
                roughness = 0.85;
            }

            if let Ok(mb) = pkg.read_entry(&mat_path) {
                if let Ok(mj) = serde_json::from_slice::<Value>(&mb) {
                    if let Some(pass) = mj.get("passes").and_then(Value::as_array).and_then(|a| a.first()) {
                        let bl = pass.get("blending").and_then(Value::as_str).unwrap_or("normal");
                        if !is_skybox && !is_asteroid {
                            blend_mode = match bl {
                                "additive" => BLEND_ADDITIVE,
                                "translucent" => BLEND_ALPHA,
                                _ => BLEND_OPAQUE,
                            };
                        }
                        if pass.get("cullmode").and_then(Value::as_str) == Some("nocull") {
                            flags |= NODE3D_FLAG_DOUBLE_SIDED;
                        }
                        let mut lighting_combo: Option<i64> = None;
                        if let Some(combos) = pass.get("combos") {
                            lighting_combo = combos.get("LIGHTING").and_then(Value::as_i64);
                            if lighting_combo == Some(0) {
                                flags |= NODE3D_FLAG_UNLIT;
                            }
                        }
                        if let Some(cv) = pass.get("constantshadervalues") {
                            alpha = json_f32(cv.get("alpha").or_else(|| cv.get("Alpha")), 1.0);
                            roughness = json_f32(cv.get("roughness"), roughness);
                            metallic = json_f32(cv.get("metallic"), metallic);
                            if cv.get("color").is_some() {
                                let c = json_vec3(cv.get("color"), [1.0, 1.0, 1.0]);
                                // generic4 nhân thẳng tint vào albedo; giữ nguyên giá trị tác giả
                                if c[0] > 0.02 || c[1] > 0.02 || c[2] > 0.02 {
                                    color = [c[0].min(1.0), c[1].min(1.0), c[2].min(1.0)];
                                }
                            }
                            let eb = json_f32(cv.get("emissivebrightness"), 0.0);
                            if let Some(br) = cv.get("brightness") {
                                let b = json_f32(Some(br), 0.0);
                                if is_skybox {
                                    emissive = b.max(1.0).min(2.5);
                                } else if b > 2.5 && lighting_combo != Some(1) {
                                    emissive = (b * 0.25).min(1.5);
                                }
                            }
                            // Vật thể tự phát sáng (có emissivebrightness >= 0.8 và không bật LIGHTING=1)
                            // -> vẽ dạng UNLIT + corona glow tự nhiên (vd: sao, đèn, tinh vân phát sáng).
                            if !is_skybox && !is_ring && !is_asteroid && eb >= 0.8 && lighting_combo != Some(1) {
                                flags |= NODE3D_FLAG_UNLIT;
                                emissive = emissive.max(eb.min(2.5)).max(1.3);
                                // Nếu có emissivecolor rõ nét hơn color, trộn nhẹ để giữ đúng sắc nóng/lạnh.
                                if cv.get("emissivecolor").is_some() {
                                    let ec = json_vec3(cv.get("emissivecolor"), color);
                                    if ec[0] > 0.02 || ec[1] > 0.02 || ec[2] > 0.02 {
                                        color = [
                                            (color[0] * 0.55 + ec[0] * 0.45).min(1.0),
                                            (color[1] * 0.55 + ec[1] * 0.45).min(1.0),
                                            (color[2] * 0.55 + ec[2] * 0.45).min(1.0),
                                        ];
                                    }
                                }
                            }
                        }
                        if let Some(tname) = pass
                            .get("textures")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                        {
                            let tpath = format!("materials/{tname}.tex");
                            if let Some(&ti) = tex_cache.get(&tpath) {
                                tex_index = ti;
                            } else if tex_descs.len() < MAX_TEXTURES {
                                if let Ok(tbytes) = pkg.read_entry(&tpath) {
                                    let max_dim = if is_skybox { 4096 } else { 2048 };
                                    if let Ok(conv) = decode_we_tex_3d(&tbytes, max_dim) {
                                        orig_vram += conv.orig_vram;
                                        rwps_vram += conv.blob.len() as u64;
                                        if conv.has_trans && !is_skybox && !is_asteroid {
                                            blend_mode = BLEND_ALPHA;
                                        } else if conv.has_trans && is_asteroid {
                                            flags |= NODE3D_FLAG_ALPHA_CUTOUT;
                                        }
                                        let ti = tex_descs.len() as u32;
                                        tex_descs.push(TexDesc {
                                            offset_bytes: 0,
                                            size_bytes: conv.blob.len() as u32,
                                            tex_w: conv.cw,
                                            tex_h: conv.ch,
                                            dxgi_format: conv.dxgi_fmt,
                                        });
                                        tex_blobs.push(conv.blob);
                                        tex_cache.insert(tpath, ti);
                                        tex_index = ti;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            node3d_obj_id.push(oid);
            nodes3d.push(Node3DDesc {
                mesh_index: mi,
                tex_index,
                blend_mode,
                flags,
                pos,
                alpha,
                rot_local,
                emissive,
                scale: if is_skybox { [100.0, 100.0, 100.0] } else { world_scale },
                roughness,
                parent_rot,
                metallic,
                spin_vel,
                _pad0: 0.0,
                color,
                _pad1: 0.0,
            });
        }
    }

    if mesh_descs.is_empty() || nodes3d.is_empty() {
        return Err("Scene 3D không có mesh MDLV0023 hợp lệ để chuyển đổi.".into());
    }

    // Tự động canh lại camera nếu góc nhìn lưu trong scene.json bị lệch khỏi cụm vật thể chính
    // (vd: Three-Body problem có camera editor đặt ở xa, còn camera thật do JS điều khiển).
    {
        let mut sum = [0.0f32; 3];
        let mut cnt = 0.0f32;
        for n in &nodes3d {
            if (n.flags & NODE3D_FLAG_SKYBOX) == 0 {
                sum[0] += n.pos[0];
                sum[1] += n.pos[1];
                sum[2] += n.pos[2];
                cnt += 1.0;
            }
        }
        if cnt > 0.0 {
            let centroid = [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt];
            let mut max_r = 0.0f32;
            for n in &nodes3d {
                if (n.flags & NODE3D_FLAG_SKYBOX) == 0 {
                    let dx = n.pos[0] - centroid[0];
                    let dy = n.pos[1] - centroid[1];
                    let dz = n.pos[2] - centroid[2];
                    let d = (dx * dx + dy * dy + dz * dz).sqrt() + n.scale[0].max(n.scale[1]).max(n.scale[2]);
                    max_r = max_r.max(d);
                }
            }
            let fwd = [cam_center[0] - cam_eye[0], cam_center[1] - cam_eye[1], cam_center[2] - cam_eye[2]];
            let fl = (fwd[0] * fwd[0] + fwd[1] * fwd[1] + fwd[2] * fwd[2]).sqrt().max(1e-6);
            let to_c = [centroid[0] - cam_eye[0], centroid[1] - cam_eye[1], centroid[2] - cam_eye[2]];
            let tl = (to_c[0] * to_c[0] + to_c[1] * to_c[1] + to_c[2] * to_c[2]).sqrt().max(1e-6);
            let cos_ang = (fwd[0] * to_c[0] + fwd[1] * to_c[1] + fwd[2] * to_c[2]) / (fl * tl);
            if cos_ang < 0.985 {
                let dist = (max_r * 2.75).max(3.2);
                cam_center = centroid;
                cam_eye = [centroid[0], centroid[1] + dist * 0.08, centroid[2] + dist];
                cam_up = [0.0, 1.0, 0.0];
            }
        }
    }

    // Sắp xếp bảng offset: Header(4096) | TexDesc[] | MeshDesc[] | Node3DDesc[] | pad(4096) | tex blobs | mesh blobs
    let textures_off = RWPS_HEADER_SIZE as u64;
    let meshes_off = textures_off + (tex_descs.len() * std::mem::size_of::<TexDesc>()) as u64;
    let nodes_off = meshes_off + (mesh_descs.len() * std::mem::size_of::<MeshDesc>()) as u64;
    let raw_data_off = nodes_off + (nodes3d.len() * std::mem::size_of::<Node3DDesc>()) as u64;
    let data_off = (raw_data_off + 4095) & !4095;

    let mut cur = data_off;
    for (td, blob) in tex_descs.iter_mut().zip(tex_blobs.iter()) {
        td.offset_bytes = cur;
        cur += blob.len() as u64;
        cur = (cur + 15) & !15;
    }
    for (md, (vb, ib)) in mesh_descs.iter_mut().zip(mesh_blobs.iter()) {
        md.vtx_off = cur;
        cur += vb.len() as u64;
        cur = (cur + 15) & !15;
        md.idx_off = cur;
        cur += ib.len() as u64;
        cur = (cur + 15) & !15;
    }

    // Biên dịch SceneScript (JS) của scene 3D sang SkyVM v2 bytecode (< 64 KB RAM khi chạy).
    let mut vm3_builder = crate::skyvm_cc::SkyVmBuilder::new();
    let mut compiled_3d_scripts = 0usize;
    let mut obj3d_to_node: HashMap<i64, u32> = HashMap::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        let org = we_obj_vec(o, "origin", [0.0, 0.0, 0.0]);
        let ang = we_obj_vec(o, "angles", [0.0, 0.0, 0.0]);
        let scl = we_obj_vec(o, "scale", [1.0, 1.0, 1.0]);
        let n3_idx = node3d_obj_id
            .iter()
            .position(|&oid| oid == id)
            .map(|p| p as u32)
            .unwrap_or(u32::MAX);
        let nidx = vm3_builder.add_node(rwp_common::skyvm::NodeState {
            layer_idx: n3_idx,
            parent_idx: u32::MAX,
            origin: org,
            base_origin: org,
            angles_z: ang[2].to_radians(),
            base_angles_z: ang[2].to_radians(),
            scale: [scl[0], scl[1]],
            base_scale: [scl[0], scl[1]],
            alpha: 1.0,
            base_alpha: 1.0,
            visible: json_bool(o.get("visible"), true),
        });
        obj3d_to_node.insert(id, nidx);
    }
    let mut parent3d_links = Vec::with_capacity(objs.len());
    for (idx, o) in objs.iter().enumerate() {
        let id = o.get("id").and_then(Value::as_i64).unwrap_or(idx as i64);
        let nidx = obj3d_to_node[&id];
        let pidx = o.get("parent").and_then(Value::as_i64).and_then(|p| obj3d_to_node.get(&p).copied()).unwrap_or(u32::MAX);
        parent3d_links.push((nidx, pidx));
        let specs: [(&str, u8, [f32; 3]); 3] = [
            ("origin", rwp_common::skyvm::PROP_ORIGIN, we_obj_vec(o, "origin", [0.0; 3])),
            ("angles", rwp_common::skyvm::PROP_ANGLES, we_obj_vec(o, "angles", [0.0; 3])),
            ("scale", rwp_common::skyvm::PROP_SCALE, we_obj_vec(o, "scale", [1.0; 3])),
        ];
        for (key, pid, init_val) in specs {
            if let Some(src) = o.get(key).and_then(Value::as_object).and_then(|m| m.get("script")).and_then(Value::as_str) {
                if vm3_builder.compile_script(src, nidx, pid, init_val) {
                    compiled_3d_scripts += 1;
                }
            }
        }
    }
    let skvm3_bytes: Option<Vec<u8>> = if compiled_3d_scripts > 0 && vm3_builder.has_scripts() {
        let mut prog = vm3_builder.build();
        for (nidx, pidx) in parent3d_links {
            if let Some(n) = prog.nodes.get_mut(nidx as usize) {
                n.parent_idx = pidx;
            }
        }
        on_progress(&format!("Đã biên dịch {compiled_3d_scripts} script JS 3D sang SkyVM v2"));
        Some(prog.to_bytes())
    } else {
        None
    };

    let stem = sanitize_name(&item.title, &item.id);
    let out_path = paths::cache_dir().join(format!("{stem}.rwps"));
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = out_path.with_extension("rwps.part");
    on_progress("Đang ghi file .rwps v3 3D…");
    {
        let f = File::create(&tmp).map_err(|e| format!("Không tạo được file đích: {e}"))?;
        let mut w = BufWriter::with_capacity(512 * 1024, f);
        let s3 = Scene3DHeader {
            mesh_count: mesh_descs.len() as u32,
            meshes_off: meshes_off as u32,
            node_count: nodes3d.len() as u32,
            nodes_off: nodes_off as u32,
            cam_eye,
            fov_deg,
            cam_center,
            near_z,
            cam_up,
            far_z,
            sun_dir,
            sun_intensity,
            sun_color,
            shadow_radius,
            ambient_color,
            _pad0: 0.0,
            clear_color,
            _pad1: 0.0,
            shadow_center,
            _pad2: 0.0,
        };
        let mut hdr = encode_header(&RwpsHeader {
            version: VERSION_RWPS_3D,
            canvas_w: 3840,
            canvas_h: 2160,
            layer_count: 0,
            parallax_amt: 0.15,
            parallax_inf: 0.2,
            parallax_del: 1.0,
            layers_off: RWPS_HEADER_SIZE as u32,
            tex_off: data_off as u32,
            scene_flags: 0,
            tex_count: tex_descs.len() as u32,
            textures_off: textures_off as u32,
            emitter_count: 0,
            emitters_off: 0,
            scene3d: Some(s3),
        });
        if let Some(ref sb) = skvm3_bytes {
            let off = rwp_common::skyvm::SKVM_HDR_OFF;
            hdr[off..off + 4].copy_from_slice(rwp_common::skyvm::SKVM_MAGIC);
            hdr[off + 4..off + 8].copy_from_slice(&(cur as u32).to_le_bytes());
            hdr[off + 8..off + 12].copy_from_slice(&(sb.len() as u32).to_le_bytes());
        }
        w.write_all(&hdr).map_err(|e| e.to_string())?;
        for td in &tex_descs {
            w.write_all(&td.to_bytes()).map_err(|e| e.to_string())?;
        }
        for md in &mesh_descs {
            w.write_all(&md.to_bytes()).map_err(|e| e.to_string())?;
        }
        for nd in &nodes3d {
            w.write_all(&nd.to_bytes()).map_err(|e| e.to_string())?;
        }
        let pad = (data_off - raw_data_off) as usize;
        if pad > 0 {
            w.write_all(&vec![0u8; pad]).map_err(|e| e.to_string())?;
        }
        for b in &tex_blobs {
            w.write_all(b).map_err(|e| e.to_string())?;
            let p = (16 - (b.len() % 16)) % 16;
            if p > 0 {
                w.write_all(&vec![0u8; p]).map_err(|e| e.to_string())?;
            }
        }
        for (vb, ib) in &mesh_blobs {
            w.write_all(vb).map_err(|e| e.to_string())?;
            let pv = (16 - (vb.len() % 16)) % 16;
            if pv > 0 {
                w.write_all(&vec![0u8; pv]).map_err(|e| e.to_string())?;
            }
            w.write_all(ib).map_err(|e| e.to_string())?;
            let pi = (16 - (ib.len() % 16)) % 16;
            if pi > 0 {
                w.write_all(&vec![0u8; pi]).map_err(|e| e.to_string())?;
            }
        }
        if let Some(ref sb) = skvm3_bytes {
            w.write_all(sb).map_err(|e| e.to_string())?;
        }
        w.flush().map_err(|e| e.to_string())?;
    }
    let _ = fs::rename(&tmp, &out_path);

    if let Some(prev) = &item.preview_path {
        if let Ok(img) = image::open(prev) {
            let thumb = img.thumbnail(640, 360).to_rgb8();
            let _ = thumb.save(out_path.with_extension("jpg"));
        }
    }

    Ok(WeConvertStats {
        output_path: out_path,
        layers: nodes3d.len(),
        unique_textures: tex_descs.len(),
        emitters: mesh_descs.len(),
        original_vram_bytes: orig_vram,
        rwps_vram_bytes: rwps_vram,
        output_bytes: cur,
        is_video: false,
    })
}
