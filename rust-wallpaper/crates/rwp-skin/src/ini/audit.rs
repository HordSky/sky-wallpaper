//! Thống kê chỉ đọc: một skin dùng những kiểu Meter/Measure nào và những khóa nào.
//!
//! Không ghi, không đổi kết quả của `convert_ini_file`. Dùng để biết bộ chuyển đang bỏ qua
//! khóa nào mà không báo, từ đó xếp hạng skin (đầy đủ / gần đúng / chỉ liên kết).

use super::{expand_vars, find_resources_dir, get_val, load_with_includes, set_var, RawSection};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Một Meter sau khi gộp `MeterStyle`.
#[derive(Clone, Debug, Default)]
pub struct MeterUse {
    /// Kiểu viết thường (`string`, `image`, `bar`, ...).
    pub kind: String,
    /// Các khóa (viết thường, đã sắp xếp) sau khi gộp MeterStyle.
    pub keys: Vec<String>,
    pub hidden: bool,
    /// X hoặc Y dùng tọa độ tương đối (`12r`, `0R`): vị trí phụ thuộc kích thước meter trước.
    pub rel: bool,
    /// Đặc điểm cần xét riêng: hình học/bộ chỉnh của Shape (`geom:path`, `mod:rotate`), `roundline:notsolid`...
    pub features: Vec<String>,
}

/// Một Measure (plugin được ghi dạng `plugin:tên`).
#[derive(Clone, Debug, Default)]
pub struct MeasureUse {
    pub kind: String,
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Census {
    /// Có phần `[Rainmeter]` và ít nhất một Meter: đây mới là skin chạy được.
    pub is_skin: bool,
    pub rainmeter_keys: Vec<String>,
    pub n_variables: usize,
    pub meters: Vec<MeterUse>,
    pub measures: Vec<MeasureUse>,
    /// Số cảnh báo thiếu tệp `@Include` khi nạp.
    pub load_warnings: Vec<String>,
}

fn sorted_keys(map: &HashMap<String, String>) -> Vec<String> {
    let mut k: Vec<String> = map.keys().cloned().collect();
    k.sort();
    k
}

fn is_rel_coord(v: &str) -> bool {
    let t = v.trim();
    match t.chars().last() {
        Some('r') | Some('R') => t[..t.len() - 1].trim().parse::<f32>().is_ok() || t.len() == 1,
        _ => false,
    }
}

fn is_shape_key(k: &str) -> bool {
    k == "shape" || (k.starts_with("shape") && k[5..].chars().all(|c| c.is_ascii_digit()))
}

/// Tách một định nghĩa Shape thành (hình học, các bộ chỉnh); `Extend Tên` được bung từ chính meter.
/// Trả thêm danh sách tên khóa được `Extend` dùng (để không tính là khóa lạ).
fn shape_features(def: &str, map: &HashMap<String, String>, feats: &mut Vec<String>, ext_used: &mut Vec<String>) {
    let parts: Vec<&str> = def.split('|').map(|p| p.trim()).collect();
    let geom = parts.first().and_then(|g| g.split_whitespace().next()).unwrap_or("").to_ascii_lowercase();
    if !geom.is_empty() {
        feats.push(format!("geom:{geom}"));
    }
    let mut mods: Vec<String> = Vec::new();
    for p in parts.iter().skip(1) {
        let lower = p.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("extend ") {
            for name in rest.split_whitespace() {
                ext_used.push(name.to_string());
                if let Some(v) = map.get(name) {
                    for ep in v.split('|') {
                        mods.push(ep.trim().to_ascii_lowercase());
                    }
                }
            }
        } else {
            mods.push(lower);
        }
    }
    for m in mods {
        let mut it = m.split_whitespace();
        let w1 = it.next().unwrap_or("");
        let name = match w1 {
            "fill" | "stroke" => format!("{w1} {}", it.next().unwrap_or("")),
            other => other.to_string(),
        };
        if !name.trim().is_empty() {
            feats.push(format!("mod:{}", name.trim()));
        }
    }
}

/// Nạp `.ini` (kèm `@Include`) giống `convert_ini_file`, rồi thống kê.
pub fn census_ini_file(path: &Path) -> Result<Census, String> {
    let ini_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let res_dir = find_resources_dir(ini_dir);
    let mut visited = HashSet::new();
    let mut warnings = Vec::new();
    let sections: Vec<RawSection> = load_with_includes(path, &res_dir, &mut visited, 0, &mut warnings)?;

    // Biến: sao chép đúng cách convert_sections dựng, để giải `#Biến#` giống nhau.
    let mut vars: HashMap<String, String> = HashMap::new();
    vars.insert("workareawidth".into(), "1920".into());
    vars.insert("workareaheight".into(), "1040".into());
    vars.insert("screenareawidth".into(), "1920".into());
    vars.insert("screenareaheight".into(), "1040".into());
    vars.insert("crlf".into(), " ".into());
    let mut n_variables = 0usize;
    for s in &sections {
        if s.name.eq_ignore_ascii_case("Variables") {
            for (k, v) in &s.kv {
                if !k.to_ascii_lowercase().starts_with("@include") {
                    set_var(&mut vars, k, v);
                    n_variables += 1;
                }
            }
        }
    }
    let keys: Vec<String> = vars.keys().cloned().collect();
    for _ in 0..4 {
        for k in &keys {
            if let Some(v) = vars.get(k).cloned() {
                let nv = expand_vars(&v, &vars);
                vars.insert(k.clone(), nv);
            }
        }
    }

    let mut expanded: Vec<(String, HashMap<String, String>)> = Vec::with_capacity(sections.len());
    let mut lookup: HashMap<String, HashMap<String, String>> = HashMap::new();
    for s in &sections {
        let mut map = HashMap::new();
        for (k, v) in &s.kv {
            let kl = k.to_ascii_lowercase();
            if kl.starts_with("@include") {
                continue;
            }
            map.insert(kl, expand_vars(v, &vars));
        }
        lookup.insert(s.name.to_ascii_lowercase(), map.clone());
        expanded.push((s.name.clone(), map));
    }

    let mut census = Census { n_variables, load_warnings: warnings, ..Default::default() };
    if let Some(rm) = lookup.get("rainmeter") {
        census.rainmeter_keys = sorted_keys(rm);
    }

    for (_name, raw) in &expanded {
        if let Some(mtype) = get_val(raw, "measure") {
            let mt = mtype.trim().to_ascii_lowercase();
            let kind = if mt == "plugin" {
                format!("plugin:{}", get_val(raw, "plugin").unwrap_or("?").trim().to_ascii_lowercase())
            } else {
                mt
            };
            census.measures.push(MeasureUse { kind, keys: sorted_keys(raw) });
            continue;
        }
        let Some(meter_type) = get_val(raw, "meter") else { continue };
        let mut map: HashMap<String, String> = HashMap::new();
        if let Some(styles) = get_val(raw, "meterstyle") {
            for st in styles.split('|') {
                if let Some(st_map) = lookup.get(&st.trim().to_ascii_lowercase()) {
                    for (k, v) in st_map {
                        map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        for (k, v) in raw {
            map.insert(k.clone(), v.clone());
        }
        let hidden = get_val(&map, "hidden").map(|v| v.trim() == "1").unwrap_or(false);
        let kind = meter_type.trim().to_ascii_lowercase();
        let rel = get_val(&map, "x").map(is_rel_coord).unwrap_or(false)
            || get_val(&map, "y").map(is_rel_coord).unwrap_or(false);
        let mut features: Vec<String> = Vec::new();
        let mut ext_used: Vec<String> = Vec::new();
        if kind == "shape" {
            let defs: Vec<String> = map.iter().filter(|(k, _)| is_shape_key(k)).map(|(_, v)| v.clone()).collect();
            for d in defs {
                shape_features(&d, &map, &mut features, &mut ext_used);
            }
        }
        if kind == "roundline" && get_val(&map, "solid").map(|v| v.trim() != "1").unwrap_or(true) {
            features.push("roundline:notsolid".into());
        }
        features.sort();
        features.dedup();
        let mut keys = sorted_keys(&map);
        keys.retain(|k| !ext_used.contains(k));
        census.meters.push(MeterUse { kind, keys, hidden, rel, features });
    }
    census.is_skin = lookup.contains_key("rainmeter") && !census.meters.is_empty();
    Ok(census)
}

// ---------------------------------------------------------------------------------------------
// Phân loại: "chuyển hoặc từ chối". Chỉ xét những gì bộ chuyển hiện thật sự hiểu; gặp thứ lạ thì
// ghi lý do, không âm thầm bỏ qua.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Không phát hiện phần nào bị bỏ qua hay làm gần đúng. Vẫn cần đối chiếu pixel với Rainmeter mới được ghi "Đầy đủ".
    UngVien,
    /// Chuyển được nhưng có phần bị bỏ qua hoặc làm gần đúng (xem `approx`).
    GanDung,
    /// Có thứ bộ chuyển chưa làm được (xem `blockers`): chỉ nên cho liên kết tới skin gốc.
    ChiLienKet,
}

#[derive(Clone, Debug)]
pub struct Verdict {
    pub tier: Tier,
    pub blockers: Vec<String>,
    pub approx: Vec<String>,
}

/// Khóa không ảnh hưởng hình vẽ của widget (widget xuyên chuột nên hành động chuột vô nghĩa).
fn is_harmless_key(k: &str) -> bool {
    const HARMLESS: &[&str] = &[
        "meter", "meterstyle", "hidden", "x", "y", "w", "h", "group", "updatedivider", "antialias",
        "dynamicvariables", "tooltiptext", "tooltiptitle", "tooltipicon", "tooltipwidth", "tooltipheight",
        "tooltiptype", "tooltiphidden", "mouseactioncursor", "mouseactioncursorname",
    ];
    if HARMLESS.contains(&k) {
        return true;
    }
    k.ends_with("action")
        && ["leftmouse", "rightmouse", "middlemouse", "x1mouse", "x2mouse", "mouse"].iter().any(|p| k.starts_with(p))
}

fn meter_handled_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "string" => &[
            "text", "fontsize", "fontcolor", "fontface", "stringalign", "stringstyle", "fontweight", "solidcolor",
            "measurename", "measurename2", "measurename3", "measurename4", "measurename5", "measurename6",
            "measurename7", "measurename8", "percentual", "numofdecimals", "prefix", "postfix",
        ],
        "image" => &["solidcolor"],
        "bar" => &["measurename", "barorientation", "barcolor", "solidcolor"],
        "roundline" => &[
            "measurename", "linelength", "linestart", "startangle", "rotationangle", "linecolor", "solidcolor",
            "solid", "linewidth",
        ],
        _ => &[],
    }
}

fn measure_handled_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "time" => &["format"],
        "calc" => &["formula", "minvalue", "maxvalue"],
        "physicalmemory" | "memory" => &["total", "invertmeasure"],
        "uptime" => &["format"],
        "string" => &["string"],
        _ => &[],
    }
}

fn is_state_change_key(k: &str) -> bool {
    ["ifcondition", "iftrueaction", "iffalseaction", "ifequal", "ifabove", "ifbelow", "ifmatch", "onchangeaction"]
        .iter()
        .any(|p| k.starts_with(p))
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !v.contains(&s) {
        v.push(s);
    }
}

/// Phân loại một skin theo những gì bộ chuyển hiện tại hiểu thật sự.
pub fn judge(c: &Census) -> Verdict {
    let mut blockers: Vec<String> = Vec::new();
    let mut approx: Vec<String> = Vec::new();

    // Khóa cấp skin có thể đổi hình vẽ.
    for k in &c.rainmeter_keys {
        if ["background", "backgroundmode", "blur", "blurregion", "onrefreshaction", "onupdateaction"].contains(&k.as_str()) {
            push_unique(&mut approx, format!("skin:{k}"));
        }
    }

    // Measure.
    for m in &c.measures {
        let kind = m.kind.as_str();
        match kind {
            "time" | "calc" | "cpu" | "physicalmemory" | "memory" | "uptime" | "string" => {
                let ok = measure_handled_keys(kind);
                for k in &m.keys {
                    if is_state_change_key(k) {
                        push_unique(&mut blockers, format!("hành động tự động: {k}"));
                    } else if k == "measure" || k == "group" || k == "updatedivider" || k == "dynamicvariables" || ok.contains(&k.as_str()) {
                    } else {
                        push_unique(&mut approx, format!("measure {kind}.{k}"));
                    }
                }
            }
            "swapmemory" => push_unique(&mut approx, "measure swapmemory (đang hiện RAM vật lý)".into()),
            "plugin:frostedglass" => push_unique(&mut approx, "plugin:frostedglass (không làm mờ nền)".into()),
            other => push_unique(&mut blockers, format!("measure {other}")),
        }
    }

    // Meter hiện (meter hidden=1 bị bỏ qua đúng như bộ chuyển).
    let visible: Vec<&MeterUse> = c.meters.iter().filter(|m| !m.hidden).collect();
    if visible.is_empty() {
        push_unique(&mut blockers, "không có meter hiện".into());
    }
    let mut auto_text_prev = false;
    for m in &visible {
        let kind = m.kind.as_str();
        match kind {
            "string" | "image" | "shape" | "bar" | "roundline" => {
                if kind == "image" && m.keys.iter().any(|k| k == "imagename") {
                    push_unique(&mut blockers, "Meter=Image dùng ảnh (ImageName)".into());
                }
                let ok = meter_handled_keys(kind);
                for k in &m.keys {
                    if is_harmless_key(k) || ok.contains(&k.as_str()) || (kind == "shape" && is_shape_key(k)) {
                        continue;
                    }
                    if is_state_change_key(k) {
                        push_unique(&mut blockers, format!("hành động tự động: {k}"));
                    } else if kind == "image" && k == "imagename" {
                    } else {
                        push_unique(&mut approx, format!("{kind}.{k}"));
                    }
                }
                for f in &m.features {
                    if let Some(g) = f.strip_prefix("geom:") {
                        if !["rectangle", "ellipse", "line"].contains(&g) {
                            push_unique(&mut blockers, format!("shape {g}"));
                        }
                    } else if let Some(md) = f.strip_prefix("mod:") {
                        if !["fill color", "stroke color", "strokewidth"].contains(&md) {
                            push_unique(&mut approx, format!("shape mod {md}"));
                        }
                    } else if f == "roundline:notsolid" {
                        push_unique(&mut approx, "roundline không Solid (đường mảnh/kim)".into());
                    }
                }
            }
            other => push_unique(&mut blockers, format!("Meter={other}")),
        }
        if m.rel && auto_text_prev {
            push_unique(&mut approx, "tọa độ tương đối sau chữ tự đo kích thước".into());
        }
        let has_w = m.keys.iter().any(|k| k == "w");
        let has_h = m.keys.iter().any(|k| k == "h");
        auto_text_prev = kind == "string" && !(has_w && has_h);
    }

    blockers.sort();
    approx.sort();
    let tier = if !blockers.is_empty() {
        Tier::ChiLienKet
    } else if !approx.is_empty() {
        Tier::GanDung
    } else {
        Tier::UngVien
    };
    Verdict { tier, blockers, approx }
}
