//! Bộ chuyển tệp `.ini` Rainmeter sang JSON động (`Skin`).
//!
//! Hỗ trợ:
//! - Đọc đúng mã hóa UTF-16 LE/BE, UTF-8 (có/không BOM), Windows-1252.
//! - Giải `@Include*` đệ quy (tự tìm `@Resources`), `[Variables]` (`#Biến#`), `MeterStyle`.
//! - Chuyển `Measure`: `Time`, `Calc`, `CPU`, `PhysicalMemory`, `Uptime`, `String`.
//! - Chuyển `Meter`: `String`, `Shape` (`Rectangle`/`Ellipse`/`Line`), `Bar`, `Roundline`, `Image` (`SolidColor`). `Rotator` (xoay ảnh) báo không hỗ trợ.
//! - Tọa độ tương đối kiểu Rainmeter (`10r`, `10R`) và biểu thức tọa độ tĩnh (`(#W#/2)`).
//! - Cảnh báo rõ ràng nếu skin dùng `Plugin`, `Lua`, `WebParser`, ảnh bitmap rời... mà chưa tự động hóa hoàn toàn.

use crate::eval::eval_static_expr;
use crate::model::{Element, Measure, MeasureKind, MemoryMode, Skin};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod audit;
pub use audit::{census_ini_file, judge, Census, MeasureUse, MeterUse, Tier, Verdict};

#[derive(Clone, Debug, Default)]
pub struct ConvertStats {
    pub measures_ok: usize,
    pub elements_ok: usize,
    pub unsupported: usize,
}

#[derive(Clone, Debug)]
pub struct ConvertResult {
    pub skin: Skin,
    pub warnings: Vec<String>,
    pub stats: ConvertStats,
}

/// Đọc tệp văn bản Rainmeter (hỗ trợ UTF-16 LE/BE, UTF-8 BOM, UTF-8, Latin-1/Windows-1252).
pub fn decode_ini_bytes(raw: &[u8]) -> String {
    if raw.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if raw.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&raw[3..]).into_owned();
    }
    // Nhận diện UTF-16 LE không BOM (rất nhiều byte 0 ở vị trí lẻ).
    if raw.len() >= 8 {
        let sample = &raw[..raw.len().min(128)];
        let zeros_odd = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        if zeros_odd * 4 >= sample.len() {
            let u16s: Vec<u16> = raw
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16_lossy(&u16s);
        }
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    raw.iter().map(|&b| b as char).collect()
}

/// Tìm thư mục gốc chứa `@Resources` từ vị trí tệp `.ini` (leo lên tối đa 4 cấp).
fn find_resources_dir(ini_dir: &Path) -> PathBuf {
    let mut cur = Some(ini_dir);
    for _ in 0..5 {
        if let Some(d) = cur {
            let cand = d.join("@Resources");
            if cand.is_dir() {
                return cand;
            }
            cur = d.parent();
        }
    }
    ini_dir.join("@Resources")
}

#[derive(Clone, Debug)]
struct RawSection {
    name: String,
    kv: Vec<(String, String)>,
}

fn parse_ini_sections(text: &str) -> Vec<RawSection> {
    let mut sections: Vec<RawSection> = Vec::new();
    let mut cur_idx: Option<usize> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
            let name = line[1..line.len() - 1].trim().to_string();
            if let Some(pos) = sections.iter().position(|s| s.name.eq_ignore_ascii_case(&name)) {
                cur_idx = Some(pos);
            } else {
                sections.push(RawSection { name, kv: Vec::new() });
                cur_idx = Some(sections.len() - 1);
            }
            continue;
        }
        if let Some(eq) = line.find('=') {
            if let Some(idx) = cur_idx {
                let k = line[..eq].trim().to_string();
                let v = line[eq + 1..].trim().to_string();
                if !k.is_empty() {
                    sections[idx].kv.push((k, v));
                }
            }
        }
    }
    sections
}

fn merge_sections(base: &mut Vec<RawSection>, extra: Vec<RawSection>) {
    for sec in extra {
        if let Some(pos) = base.iter().position(|s| s.name.eq_ignore_ascii_case(&sec.name)) {
            let is_vars = sec.name.eq_ignore_ascii_case("Variables");
            for (k, v) in sec.kv {
                if let Some(existing) = base[pos].kv.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(&k)) {
                    let pat = format!("#{}#", k.to_ascii_lowercase());
                    existing.1 = if is_vars && v.to_ascii_lowercase().contains(&pat) {
                        replace_ci(&v, &pat, &existing.1)
                    } else {
                        v
                    };
                } else {
                    base[pos].kv.push((k, v));
                }
            }
        } else {
            base.push(sec);
        }
    }
}

fn resolve_include_path(raw: &str, ini_dir: &Path, res_dir: &Path, vars: &HashMap<String, String>) -> PathBuf {
    let expanded = expand_vars(raw, vars);
    let mut norm = expanded.trim().trim_matches('"').to_string();
    let res_str = res_dir.to_string_lossy().replace('\\', "/");
    let dir_str = ini_dir.to_string_lossy().replace('\\', "/");
    // Đường dẫn đã thay `#@#`/`#CURRENTPATH#` thì đã gắn sẵn thư mục gốc; KHÔNG nối thêm `ini_dir`
    // (nếu không, đường dẫn tương đối bị nhân đôi tiền tố).
    let mut anchored = false;
    for (tok, rep) in [("#@#", format!("{res_str}/")), ("#CURRENTPATH#", format!("{dir_str}/")), ("#ROOTCONFIGPATH#", format!("{dir_str}/"))] {
        let n2 = replace_ci(&norm, tok, &rep);
        if n2 != norm {
            anchored = true;
            norm = n2;
        }
    }
    let p = PathBuf::from(norm.replace('\\', "/"));
    if anchored || p.is_absolute() { p } else { ini_dir.join(p) }
}

/// Windows không phân biệt hoa/thường trong đường dẫn, nhiều skin viết `#@#variables.inc` cho tệp `Variables.inc`.
/// Hàm này tìm lại từng thành phần không phân biệt hoa/thường để cùng chạy đúng trên hệ thống phân biệt (kiểm thử Linux).
fn resolve_ci(p: &Path) -> Option<PathBuf> {
    if p.exists() {
        return Some(p.to_path_buf());
    }
    let mut cur = PathBuf::new();
    for comp in p.components() {
        match comp {
            std::path::Component::Normal(name) => {
                let direct = cur.join(name);
                if direct.exists() {
                    cur = direct;
                    continue;
                }
                let base = if cur.as_os_str().is_empty() { PathBuf::from(".") } else { cur.clone() };
                let want = name.to_string_lossy().to_ascii_lowercase();
                let found = std::fs::read_dir(&base)
                    .ok()?
                    .flatten()
                    .find(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == want)?;
                cur = cur.join(found.file_name());
            }
            other => cur.push(other.as_os_str()),
        }
    }
    cur.exists().then_some(cur)
}

fn load_with_includes(
    path: &Path,
    res_dir: &Path,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
    warnings: &mut Vec<String>,
) -> Result<Vec<RawSection>, String> {
    if depth > 8 {
        return Ok(Vec::new());
    }
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canon) {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Không đọc được {}: {e}", path.display()))?;
    let text = decode_ini_bytes(&bytes);
    let ini_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut own = parse_ini_sections(&text);

    // Thu thập biến sơ bộ trước để giải đường dẫn @Include có chứa #Biến#.
    let mut prelim_vars: HashMap<String, String> = HashMap::new();
    for s in &own {
        if s.name.eq_ignore_ascii_case("Variables") {
            for (k, v) in &s.kv {
                if !k.to_ascii_lowercase().starts_with("@include") {
                    prelim_vars.insert(k.to_ascii_lowercase(), v.clone());
                }
            }
        }
    }

    let mut included_all: Vec<RawSection> = Vec::new();
    for s in &own {
        for (k, v) in &s.kv {
            if k.to_ascii_lowercase().starts_with("@include") {
                let inc_path = resolve_include_path(v, ini_dir, res_dir, &prelim_vars);
                let inc_path = resolve_ci(&inc_path).unwrap_or(inc_path);
                if inc_path.is_file() {
                    if let Ok(sub) = load_with_includes(&inc_path, res_dir, visited, depth + 1, warnings) {
                        for ss in &sub {
                            if ss.name.eq_ignore_ascii_case("Variables") {
                                for (kk, vv) in &ss.kv {
                                    let kl = kk.to_ascii_lowercase();
                                    if !kl.starts_with("@include") {
                                        prelim_vars.entry(kl).or_insert_with(|| vv.clone());
                                    }
                                }
                            }
                        }
                        merge_sections(&mut included_all, sub);
                    }
                } else {
                    warnings.push(format!("Không tìm thấy tệp @Include: {}", v));
                }
            }
        }
    }

    // Gộp tệp include vào trước, rồi tệp chính ghi đè sau (đúng thứ tự ưu tiên Rainmeter).
    if !included_all.is_empty() {
        let mut combined = included_all;
        merge_sections(&mut combined, own);
        own = combined;
    }
    Ok(own)
}

/// Chuyển một tệp `.ini` Rainmeter trên đĩa (hỗ trợ `@Include` đầy đủ) sang `Skin` JSON động.
pub fn convert_ini_file(path: &Path, source_hint: Option<&str>) -> Result<ConvertResult, String> {
    let ini_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let res_dir = find_resources_dir(ini_dir);
    let mut visited = HashSet::new();
    let mut warnings = Vec::new();
    let sections = load_with_includes(path, &res_dir, &mut visited, 0, &mut warnings)?;
    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Rainmeter skin")
        .to_string();
    Ok(convert_sections(&sections, &fallback_name, source_hint, warnings))
}

/// Chuyển trực tiếp nội dung chuỗi `.ini` (không tải `@Include` từ đĩa).
pub fn convert_ini_str(text: &str, fallback_name: &str, source_hint: Option<&str>) -> ConvertResult {
    let sections = parse_ini_sections(text);
    convert_sections(&sections, fallback_name, source_hint, Vec::new())
}

fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower_h = haystack.to_ascii_lowercase();
    let lower_n = needle.to_ascii_lowercase();
    if !lower_h.contains(&lower_n) {
        return haystack.to_string();
    }
    // Chỉ dùng khi haystack và needle đồng bộ chiều dài byte ASCII.
    let mut out = String::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack.is_char_boundary(i)
            && i + needle.len() <= haystack.len()
            && haystack.is_char_boundary(i + needle.len())
            && haystack[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            out.push_str(replacement);
            i += needle.len();
        } else {
            let ch = haystack[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Giải `[#Tên]` (biến viết trong ngoặc vuông, lồng nhau được). Biến chưa khai báo thì giữ nguyên.
fn expand_bracket_vars(s: &str, vars: &HashMap<String, String>) -> String {
    if !s.contains("[#") {
        return s.to_string();
    }
    let mut cur = s.to_string();
    for _ in 0..6 {
        let mut out = String::with_capacity(cur.len());
        let mut i = 0;
        let mut changed = false;
        while i < cur.len() {
            if cur[i..].starts_with("[#") {
                if let Some(end) = cur[i + 2..].find(']') {
                    let name = &cur[i + 2..i + 2 + end];
                    if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        if let Some(v) = vars.get(&name.to_ascii_lowercase()) {
                            out.push_str(v);
                            i += 2 + end + 1;
                            changed = true;
                            continue;
                        }
                    }
                }
            }
            let ch = cur[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
        cur = out;
        if !changed {
            break;
        }
    }
    cur
}

/// Độ dài tối đa của một giá trị sau khi giải biến. Quá mức này là biến tự tham chiếu/vòng lặp.
const MAX_EXPANDED_LEN: usize = 8192;

/// Gán biến theo đúng thứ tự Rainmeter: giá trị mới được phép nhắc lại chính biến đó
/// (`Scale=(#Scale#*#MainScale#)`) và khi đó `#Scale#` nghĩa là giá trị TRƯỚC khi gán.
pub(crate) fn set_var(vars: &mut HashMap<String, String>, key: &str, value: &str) {
    let kl = key.to_ascii_lowercase();
    let pat = format!("#{kl}#");
    let val = if value.to_ascii_lowercase().contains(&pat) {
        match vars.get(&kl) {
            Some(prev) => replace_ci(value, &pat, prev),
            None => value.to_string(),
        }
    } else {
        value.to_string()
    };
    vars.insert(kl, val);
}

fn expand_vars(s: &str, vars: &HashMap<String, String>) -> String {
    if !s.contains('#') {
        return s.to_string();
    }
    let mut cur = expand_bracket_vars(s, vars);
    for _ in 0..6 {
        if cur.len() > MAX_EXPANDED_LEN {
            break;
        }
        let mut next = String::with_capacity(cur.len());
        let mut rest = cur.as_str();
        let mut changed = false;
        while let Some(a) = rest.find('#') {
            next.push_str(&rest[..a]);
            let after = &rest[a + 1..];
            if let Some(b) = after.find('#') {
                let key = after[..b].trim();
                if !key.is_empty() && !key.contains(' ') {
                    if let Some(val) = vars.get(&key.to_ascii_lowercase()) {
                        next.push_str(val);
                        rest = &after[b + 1..];
                        changed = true;
                        continue;
                    }
                }
            }
            next.push('#');
            rest = after;
        }
        next.push_str(rest);
        cur = next;
        if !changed {
            break;
        }
    }
    cur
}

fn get_val<'a>(map: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    map.get(&key.to_ascii_lowercase()).map(|s| s.as_str())
}

/// Chuyển màu Rainmeter (`R,G,B[,A]` hoặc `RRGGBB[AA]`) sang `#RRGGBBAA`.
pub fn parse_rm_color(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('"');
    if s.is_empty() {
        return None;
    }
    // Dạng R,G,B hoặc R,G,B,A
    if s.contains(',') {
        let parts: Vec<u8> = s
            .split(',')
            .filter_map(|p| eval_static_expr(p.trim()).map(|v| v.round().clamp(0.0, 255.0) as u8))
            .collect();
        if parts.len() >= 3 {
            let a = parts.get(3).copied().unwrap_or(255);
            return Some(format!("#{:02X}{:02X}{:02X}{:02X}", parts[0], parts[1], parts[2], a));
        }
    }
    // Dạng hex RRGGBB hoặc RRGGBBAA
    let hex = s.trim_start_matches('#');
    if (hex.len() == 6 || hex.len() == 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        if hex.len() == 6 {
            return Some(format!("#{}FF", hex.to_ascii_uppercase()));
        }
        return Some(format!("#{}", hex.to_ascii_uppercase()));
    }
    None
}

fn parse_num(raw: Option<&str>, default: f32) -> f32 {
    let Some(s) = raw else { return default };
    let clean = s.trim().trim_end_matches(|c| c == 'r' || c == 'R');
    if clean.is_empty() {
        return default;
    }
    eval_static_expr(clean).map(|v| v as f32).unwrap_or(default)
}

fn parse_coord(raw: Option<&str>, prev_pos: f32, prev_size: f32) -> f32 {
    let Some(s) = raw else { return 0.0 };
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    if let Some(sub) = t.strip_suffix('R') {
        let off = if sub.trim().is_empty() { 0.0 } else { parse_num(Some(sub), 0.0) };
        return prev_pos + prev_size + off;
    }
    if let Some(sub) = t.strip_suffix('r') {
        let off = if sub.trim().is_empty() { 0.0 } else { parse_num(Some(sub), 0.0) };
        return prev_pos + off;
    }
    parse_num(Some(t), 0.0)
}

fn convert_sections(
    sections: &[RawSection],
    fallback_name: &str,
    source_hint: Option<&str>,
    mut warnings: Vec<String>,
) -> ConvertResult {
    // 1. Thu thập [Variables]
    let mut vars: HashMap<String, String> = HashMap::new();
    vars.insert("workareawidth".into(), "1920".into());
    vars.insert("workareaheight".into(), "1040".into());
    vars.insert("screenareawidth".into(), "1920".into());
    vars.insert("screenareaheight".into(), "1040".into());
    vars.insert("crlf".into(), " ".into());
    for s in sections {
        if s.name.eq_ignore_ascii_case("Variables") {
            for (k, v) in &s.kv {
                if !k.to_ascii_lowercase().starts_with("@include") {
                    set_var(&mut vars, k, v);
                }
            }
        }
    }
    // Mở rộng biến tham chiếu lẫn nhau
    let keys: Vec<String> = vars.keys().cloned().collect();
    for _ in 0..4 {
        for k in &keys {
            if let Some(v) = vars.get(k).cloned() {
                let nv = expand_vars(&v, &vars);
                vars.insert(k.clone(), nv);
            }
        }
    }

    // 2. Xây dựng bảng thuộc tính đã giải biến cho từng section (giữ thứ tự xuất hiện)
    let mut expanded_secs: Vec<(String, HashMap<String, String>)> = Vec::with_capacity(sections.len());
    let mut sec_lookup: HashMap<String, HashMap<String, String>> = HashMap::new();
    for s in sections {
        let mut map = HashMap::new();
        for (k, v) in &s.kv {
            let kl = k.to_ascii_lowercase();
            if kl.starts_with("@include") {
                continue;
            }
            map.insert(kl, expand_vars(v, &vars));
        }
        sec_lookup.insert(s.name.to_ascii_lowercase(), map.clone());
        expanded_secs.push((s.name.clone(), map));
    }

    // 3. Đọc [Rainmeter] và [Metadata]
    let mut update_ms: Option<u32> = None;
    let mut skin_w: Option<f32> = None;
    let mut skin_h: Option<f32> = None;
    let mut name = fallback_name.to_string();
    let mut author: Option<String> = None;
    let mut license: Option<String> = None;

    if let Some(rm) = sec_lookup.get("rainmeter") {
        if let Some(u) = get_val(rm, "update") {
            if let Some(v) = eval_static_expr(u) {
                if v > 0.0 {
                    update_ms = Some((v.round() as u32).clamp(500, 60_000));
                }
            }
        }
        if let Some(w) = get_val(rm, "skinwidth") {
            let v = parse_num(Some(w), 0.0);
            if v > 8.0 {
                skin_w = Some(v);
            }
        }
        if let Some(h) = get_val(rm, "skinheight") {
            let v = parse_num(Some(h), 0.0);
            if v > 8.0 {
                skin_h = Some(v);
            }
        }
    }
    if let Some(meta) = sec_lookup.get("metadata") {
        if let Some(n) = get_val(meta, "name").filter(|s| !s.trim().is_empty()) {
            name = n.trim().to_string();
        }
        if let Some(a) = get_val(meta, "author").filter(|s| !s.trim().is_empty()) {
            author = Some(a.trim().to_string());
        }
        if let Some(l) = get_val(meta, "license").filter(|s| !s.trim().is_empty()) {
            license = Some(l.trim().to_string());
        }
    }

    let mut stats = ConvertStats::default();
    let mut measures: Vec<Measure> = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut unsupported_kinds: HashSet<String> = HashSet::new();

    // 4. Chuyển các [Measure*]
    for (sec_name, map) in &expanded_secs {
        let Some(mtype) = get_val(map, "measure") else { continue };
        let mt = mtype.trim().to_ascii_lowercase();
        match mt.as_str() {
            "time" => {
                let fmt = get_val(map, "format")
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("%H:%M:%S")
                    .to_string();
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::Time { format: fmt } });
                stats.measures_ok += 1;
            }
            "calc" => {
                let formula = get_val(map, "formula").unwrap_or("0").to_string();
                let min = get_val(map, "minvalue").and_then(eval_static_expr);
                let max = get_val(map, "maxvalue").and_then(eval_static_expr);
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::Calc { formula, min, max } });
                stats.measures_ok += 1;
            }
            "cpu" => {
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::Cpu });
                stats.measures_ok += 1;
            }
            "physicalmemory" | "memory" | "swapmemory" => {
                let invert = get_val(map, "invertmeasure").map(|v| v == "1").unwrap_or(false);
                let total = get_val(map, "total").map(|v| v == "1").unwrap_or(false);
                let mode = if total { MemoryMode::TotalGb } else { MemoryMode::Percent };
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::Memory { invert, mode } });
                stats.measures_ok += 1;
            }
            "uptime" => {
                let fmt = get_val(map, "format")
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("%4!i!d %3!02i!:%2!02i!:%1!02i!")
                    .to_string();
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::Uptime { format: fmt } });
                stats.measures_ok += 1;
            }
            "string" => {
                let text = get_val(map, "string").unwrap_or("").to_string();
                measures.push(Measure { name: sec_name.clone(), kind: MeasureKind::String { text } });
                stats.measures_ok += 1;
            }
            other => {
                stats.unsupported += 1;
                let tag = if other == "plugin" {
                    format!("Plugin:{}", get_val(map, "plugin").unwrap_or("?"))
                } else if other == "script" {
                    "Lua Script".to_string()
                } else {
                    format!("Measure={other}")
                };
                if unsupported_kinds.insert(tag.clone()) {
                    warnings.push(format!("Chưa hỗ trợ tự động: {tag}"));
                }
            }
        }
    }

    // 5. Chuyển các [Meter*] theo thứ tự vẽ (có hỗ trợ MeterStyle và tọa độ tương đối r/R)
    let mut prev_x = 0.0f32;
    let mut prev_y = 0.0f32;
    let mut prev_w = 0.0f32;
    let mut prev_h = 0.0f32;

    for (_sec_name, raw_map) in &expanded_secs {
        let Some(meter_type_raw) = get_val(raw_map, "meter") else { continue };

        // Gộp MeterStyle (kiểu cha bị ghi đè bởi thuộc tính riêng của meter)
        let mut map: HashMap<String, String> = HashMap::new();
        if let Some(styles) = get_val(raw_map, "meterstyle") {
            for st in styles.split('|') {
                let st_key = st.trim().to_ascii_lowercase();
                if let Some(st_map) = sec_lookup.get(&st_key) {
                    for (k, v) in st_map {
                        map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        for (k, v) in raw_map {
            map.insert(k.clone(), v.clone());
        }

        if get_val(&map, "hidden").map(|v| v == "1").unwrap_or(false) {
            continue;
        }

        let mt = meter_type_raw.trim().to_ascii_lowercase();
        let x = parse_coord(get_val(&map, "x"), prev_x, prev_w);
        let y = parse_coord(get_val(&map, "y"), prev_y, prev_h);
        let mut cur_w = parse_num(get_val(&map, "w"), 0.0);
        let mut cur_h = parse_num(get_val(&map, "h"), 0.0);

        match mt.as_str() {
            "string" => {
                // Nếu meter có nền SolidColor, vẽ hình chữ nhật nền trước
                if let Some(bg) = get_val(&map, "solidcolor").and_then(parse_rm_color) {
                    if cur_w > 0.0 && cur_h > 0.0 {
                        elements.push(Element::Rrect {
                            x,
                            y,
                            w: cur_w,
                            h: cur_h,
                            r: 0.0,
                            fill: Some(bg),
                            stroke: None,
                            sw: 1.0,
                        });
                    }
                }
                let size_pt = parse_num(get_val(&map, "fontsize"), 16.0).clamp(6.0, 240.0);
                // Rainmeter FontSize tính theo point (~1.33 px ở 96 DPI)
                let size_px = (size_pt * 1.33).round();
                let color = get_val(&map, "fontcolor")
                    .and_then(parse_rm_color)
                    .unwrap_or_else(|| "#F4F1EAFF".to_string());
                let font = get_val(&map, "fontface")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                let style_str = get_val(&map, "stringstyle").unwrap_or("").to_ascii_lowercase();
                let italic = style_str.contains("italic");
                let weight = if let Some(fw) = get_val(&map, "fontweight") {
                    parse_num(Some(fw), 400.0).round() as i32
                } else if style_str.contains("bold") {
                    700
                } else {
                    400
                };

                let align_raw = get_val(&map, "stringalign").unwrap_or("left").to_ascii_lowercase();
                let align = if align_raw.contains("right") {
                    "right"
                } else if align_raw.contains("center") {
                    "center"
                } else {
                    "left"
                }
                .to_string();
                let valign = if align_raw.contains("bottom") {
                    "bottom"
                } else if align_raw.contains("center") && (align_raw.ends_with("center") && align_raw != "center") {
                    "middle"
                } else {
                    "top"
                }
                .to_string();

                let text = build_string_template(&map);
                if cur_w <= 0.0 {
                    cur_w = (text.chars().count().max(4) as f32 * size_px * 0.58).min(900.0);
                }
                if cur_h <= 0.0 {
                    cur_h = size_px * 1.25;
                }
                if !text.is_empty() {
                    elements.push(Element::Text {
                        x,
                        y,
                        size: size_px,
                        weight,
                        color,
                        align,
                        valign,
                        font,
                        italic,
                        text,
                    });
                    stats.elements_ok += 1;
                }
            }
            "shape" => {
                let mut shape_keys: Vec<(&String, &String)> = map
                    .iter()
                    .filter(|(k, _)| {
                        *k == "shape"
                            || (k.starts_with("shape")
                                && k[5..].chars().all(|c| c.is_ascii_digit()))
                    })
                    .collect();
                shape_keys.sort_by_key(|(k, _)| {
                    if *k == "shape" { 1u32 } else { k[5..].parse::<u32>().unwrap_or(999) }
                });
                let mut any = false;
                for (_, def) in shape_keys {
                    if let Some((el, bw, bh)) = parse_shape_def(def, x, y, &map) {
                        cur_w = cur_w.max(bw);
                        cur_h = cur_h.max(bh);
                        elements.push(el);
                        stats.elements_ok += 1;
                        any = true;
                    }
                }
                if !any {
                    stats.unsupported += 1;
                    if unsupported_kinds.insert("Shape phức tạp (Path/Combine)".into()) {
                        warnings.push("Một số hình Shape nâng cao (Path/Combine) chưa hỗ trợ đầy đủ".into());
                    }
                }
            }
            "bar" => {
                if cur_w <= 0.0 { cur_w = 160.0; }
                if cur_h <= 0.0 { cur_h = 10.0; }
                let value = get_val(&map, "measurename").unwrap_or("0").to_string();
                let orientation = get_val(&map, "barorientation")
                    .map(|s| if s.eq_ignore_ascii_case("vertical") { "vertical" } else { "horizontal" })
                    .unwrap_or("horizontal")
                    .to_string();
                let fill = get_val(&map, "barcolor")
                    .and_then(parse_rm_color)
                    .unwrap_or_else(|| "#FFD27AFF".to_string());
                let bg = get_val(&map, "solidcolor").and_then(parse_rm_color);
                elements.push(Element::Bar {
                    x,
                    y,
                    w: cur_w,
                    h: cur_h,
                    r: 0.0, // Meter=Bar của Rainmeter là hình chữ nhật vuông góc
                    value,
                    orientation,
                    bg,
                    fill,
                    stroke: None,
                    sw: 1.0,
                });
                stats.elements_ok += 1;
            }
            "roundline" => {
                if cur_w <= 0.0 { cur_w = 120.0; }
                if cur_h <= 0.0 { cur_h = cur_w; }
                let cx = x + cur_w * 0.5;
                let cy = y + cur_h * 0.5;
                let r_out = parse_num(get_val(&map, "linelength"), cur_w.min(cur_h) * 0.45);
                let r_in = parse_num(get_val(&map, "linestart"), (r_out - 6.0).max(0.0));
                // Rainmeter góc tính theo radian, 0 = hướng 3 giờ -> đổi sang độ với 0 = 12 giờ
                let start_rad = parse_num(get_val(&map, "startangle"), 0.0);
                let rot_rad = parse_num(get_val(&map, "rotationangle"), std::f32::consts::TAU);
                let start_deg = start_rad.to_degrees() + 90.0;
                let sweep_deg = rot_rad.to_degrees();
                let value = get_val(&map, "measurename").unwrap_or("1").to_string();
                let fill = get_val(&map, "linecolor")
                    .and_then(parse_rm_color)
                    .unwrap_or_else(|| "#FFD27AFF".to_string());
                let bg = get_val(&map, "solidcolor").and_then(parse_rm_color);
                elements.push(Element::Arc {
                    cx,
                    cy,
                    r_in,
                    r_out,
                    start_deg,
                    sweep_deg,
                    value,
                    bg,
                    fill,
                });
                stats.elements_ok += 1;
            }
            "rotator" => {
                // Meter=Rotator xoay một ẢNH theo giá trị measure. Skin JSON không mang ảnh rời
                // (giữ RAM < 500 KB), nên không vẽ kim giả để tránh hiển thị sai so với skin gốc.
                stats.unsupported += 1;
                if unsupported_kinds.insert("Meter=Rotator".into()) {
                    warnings.push("Chưa hỗ trợ: Meter=Rotator (xoay ảnh PNG; không thay bằng kim giả để khỏi sai hình)".into());
                }
            }
            "image" => {
                if let Some(bg) = get_val(&map, "solidcolor").and_then(parse_rm_color) {
                    if cur_w <= 0.0 { cur_w = 120.0; }
                    if cur_h <= 0.0 { cur_h = 40.0; }
                    elements.push(Element::Rrect {
                        x,
                        y,
                        w: cur_w,
                        h: cur_h,
                        r: 0.0, // SolidColor của Rainmeter là hình chữ nhật vuông góc
                        fill: Some(bg),
                        stroke: None,
                        sw: 1.0,
                    });
                    stats.elements_ok += 1;
                } else {
                    stats.unsupported += 1;
                    if unsupported_kinds.insert("Meter=Image (ảnh rời)".into()) {
                        warnings.push("Skin có Meter=Image dùng ảnh PNG rời (chỉ giữ nền SolidColor để RAM < 500 KB)".into());
                    }
                }
            }
            other => {
                stats.unsupported += 1;
                let tag = format!("Meter={other}");
                if unsupported_kinds.insert(tag.clone()) {
                    warnings.push(format!("Chưa hỗ trợ tự động: {tag}"));
                }
            }
        }

        prev_x = x;
        prev_y = y;
        prev_w = cur_w;
        prev_h = cur_h;
    }

    // 6. Tính khung bao (w, h) tự động nếu [Rainmeter] không khai báo SkinWidth/SkinHeight
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for e in &elements {
        let (x0, y0, x1, y1) = element_bounds(e);
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }

    // Dịch chuyển nếu có phần tử âm tọa độ
    let shift_x = if min_x < 0.0 && min_x.is_finite() { -min_x + 4.0 } else { 0.0 };
    let shift_y = if min_y < 0.0 && min_y.is_finite() { -min_y + 4.0 } else { 0.0 };
    if shift_x > 0.0 || shift_y > 0.0 {
        for e in &mut elements {
            shift_element(e, shift_x, shift_y);
        }
        max_x += shift_x;
        max_y += shift_y;
    }

    let w = skin_w
        .unwrap_or_else(|| if max_x.is_finite() { (max_x + 12.0).ceil() } else { 320.0 })
        .clamp(64.0, 1920.0);
    let h = skin_h
        .unwrap_or_else(|| if max_y.is_finite() { (max_y + 12.0).ceil() } else { 120.0 })
        .clamp(32.0, 1200.0);

    if let Some(l) = &license {
        // Bỏ dấu cách/gạch nối để bắt cả "Non - Commercial", "Non-Commercial", "BY-NC-SA".
        let norm: String = l.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let nc = norm.contains("noncommercial") || norm.contains("bync");
        if nc {
            warnings.push(format!(
                "Giấy phép của skin: \"{l}\" (phi thương mại). Chỉ dùng cá nhân, KHÔNG đưa bản chuyển vào kho/bộ cài công khai."
            ));
        }
    }
    let skin = Skin {
        name,
        author,
        license,
        source: source_hint.map(|s| s.to_string()),
        w,
        h,
        update_ms,
        measures,
        elements,
    };

    ConvertResult { skin, warnings, stats }
}

fn build_string_template(map: &HashMap<String, String>) -> String {
    let mut mnames: Vec<String> = Vec::new();
    if let Some(m1) = get_val(map, "measurename") {
        mnames.push(m1.trim().to_string());
    }
    for i in 2..=8 {
        if let Some(mi) = get_val(map, &format!("measurename{i}")) {
            mnames.push(mi.trim().to_string());
        }
    }
    let percent = get_val(map, "percentual").map(|v| v == "1").unwrap_or(false);
    let decimals = get_val(map, "numofdecimals").and_then(|s| s.trim().parse::<u32>().ok());
    let fmt_token = |name: &str| -> String {
        if percent {
            format!("[{name}:%]")
        } else if let Some(d) = decimals {
            format!("[{name}:{d}]")
        } else {
            format!("[{name}]")
        }
    };

    let prefix = get_val(map, "prefix").unwrap_or("");
    let postfix = get_val(map, "postfix").unwrap_or("");

    let body = if let Some(raw_text) = get_val(map, "text") {
        let mut t = raw_text.to_string();
        for (i, mn) in mnames.iter().enumerate() {
            let ph = format!("%{}", i + 1);
            t = t.replace(&ph, &fmt_token(mn));
        }
        t
    } else if let Some(first) = mnames.first() {
        fmt_token(first)
    } else {
        String::new()
    };

    format!("{prefix}{body}{postfix}")
}

fn parse_shape_def(def: &str, ox: f32, oy: f32, map: &HashMap<String, String>) -> Option<(Element, f32, f32)> {
    let parts: Vec<&str> = def.split('|').map(|s| s.trim()).collect();
    let geom = parts.first().copied()?.trim();

    let mut fill: Option<String> = Some("#FFFFFFCC".to_string());
    let mut stroke: Option<String> = None;
    let mut sw: f32 = 1.0;

    // Thu thập danh sách modifier (có xử lý `Extend StyleName`)
    let mut mods: Vec<String> = Vec::new();
    for p in parts.iter().skip(1) {
        if let Some(rest) = strip_prefix_ci(p, "extend ") {
            for ext_name in rest.split_whitespace() {
                if let Some(ext_val) = get_val(map, ext_name) {
                    for ep in ext_val.split('|') {
                        mods.push(ep.trim().to_string());
                    }
                }
            }
        } else {
            mods.push((*p).to_string());
        }
    }

    for m in &mods {
        let ml = m.to_ascii_lowercase();
        if let Some(c) = strip_prefix_ci(m, "fill color ") {
            fill = parse_rm_color(c);
        } else if let Some(c) = strip_prefix_ci(m, "stroke color ") {
            stroke = parse_rm_color(c);
        } else if let Some(w) = strip_prefix_ci(m, "strokewidth ") {
            sw = parse_num(Some(w), 1.0);
        } else if ml.contains("strokewidth 0") {
            sw = 0.0;
            stroke = None;
        }
    }
    if sw <= 0.0 {
        stroke = None;
    }

    if let Some(args) = strip_prefix_ci(geom, "rectangle ") {
        let nums: Vec<f32> = args.split(',').map(|a| parse_num(Some(a), 0.0)).collect();
        if nums.len() >= 4 {
            let (rx, ry, w, h) = (ox + nums[0], oy + nums[1], nums[2].max(1.0), nums[3].max(1.0));
            let r = nums.get(4).copied().unwrap_or(0.0).max(0.0);
            return Some((Element::Rrect { x: rx, y: ry, w, h, r, fill, stroke, sw }, nums[0] + w, nums[1] + h));
        }
    }
    if let Some(args) = strip_prefix_ci(geom, "ellipse ") {
        let nums: Vec<f32> = args.split(',').map(|a| parse_num(Some(a), 0.0)).collect();
        if nums.len() >= 3 {
            let cx = ox + nums[0];
            let cy = oy + nums[1];
            let r = if nums.len() >= 4 { (nums[2] + nums[3]) * 0.5 } else { nums[2] }.max(1.0);
            return Some((Element::Circle { cx, cy, r, fill, stroke, sw }, nums[0] + r, nums[1] + r));
        }
    }
    if let Some(args) = strip_prefix_ci(geom, "line ") {
        let nums: Vec<f32> = args.split(',').map(|a| parse_num(Some(a), 0.0)).collect();
        if nums.len() >= 4 {
            let color = stroke.or(fill).unwrap_or_else(|| "#FFFFFFFF".to_string());
            return Some((
                Element::Line {
                    x1: ox + nums[0],
                    y1: oy + nums[1],
                    x2: ox + nums[2],
                    y2: oy + nums[3],
                    width: sw.max(1.0),
                    color,
                },
                nums[0].max(nums[2]),
                nums[1].max(nums[3]),
            ));
        }
    }
    None
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(s[prefix.len()..].trim())
    } else {
        None
    }
}

fn element_bounds(e: &Element) -> (f32, f32, f32, f32) {
    match e {
        Element::Rrect { x, y, w, h, .. } | Element::Bar { x, y, w, h, .. } => (*x, *y, *x + *w, *y + *h),
        Element::Circle { cx, cy, r, .. } => (*cx - *r, *cy - *r, *cx + *r, *cy + *r),
        Element::Line { x1, y1, x2, y2, width, .. } => (
            x1.min(*x2) - *width,
            y1.min(*y2) - *width,
            x1.max(*x2) + *width,
            y1.max(*y2) + *width,
        ),
        Element::Text { x, y, size, align, valign, text, .. } => {
            let est_w = (text.chars().count().max(4) as f32 * *size * 0.62).min(960.0);
            let est_h = *size * 1.25;
            let x0 = match align.as_str() {
                "left" => *x,
                "right" => *x - est_w,
                _ => *x - est_w * 0.5,
            };
            let y0 = match valign.as_str() {
                "top" => *y,
                "bottom" => *y - est_h,
                _ => *y - est_h * 0.5,
            };
            (x0, y0, x0 + est_w, y0 + est_h)
        }
        Element::Hand { cx, cy, len, tail, .. } => {
            let r = len.max(*tail) + 4.0;
            (*cx - r, *cy - r, *cx + r, *cy + r)
        }
        Element::Ticks { cx, cy, r1, r2, .. } => {
            let r = r1.max(*r2) + 4.0;
            (*cx - r, *cy - r, *cx + r, *cy + r)
        }
        Element::Arc { cx, cy, r_out, .. } => (*cx - *r_out - 2.0, *cy - *r_out - 2.0, *cx + *r_out + 2.0, *cy + *r_out + 2.0),
    }
}

fn shift_element(e: &mut Element, dx: f32, dy: f32) {
    match e {
        Element::Rrect { x, y, .. } | Element::Bar { x, y, .. } | Element::Text { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        Element::Circle { cx, cy, .. }
        | Element::Hand { cx, cy, .. }
        | Element::Ticks { cx, cy, .. }
        | Element::Arc { cx, cy, .. } => {
            *cx += dx;
            *cy += dy;
        }
        Element::Line { x1, y1, x2, y2, .. } => {
            *x1 += dx;
            *y1 += dy;
            *x2 += dx;
            *y2 += dy;
        }
    }
}
