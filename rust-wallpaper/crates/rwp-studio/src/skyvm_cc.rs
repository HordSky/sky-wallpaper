//! Lightweight Wallpaper Engine SceneScript (JS) -> SkyVM bytecode compiler.
//! Zero external crates, handles expressions, locals, shared.*, scriptProperties,
//! engine.frametime, input.cursorWorldPosition, Math.*, if/else, ternary, return.

use std::collections::HashMap;
use rwp_common::skyvm::{Op, ScriptEntry, SkyVmProgram, NodeState};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Ident(String),
    Str(String),
    LParen, RParen, LBrace, RBrace, LBracket, RBracket,
    Dot, Comma, Semi, Colon, Question,
    Plus, Minus, Star, Slash, Percent,
    Eq, EqEq, Ne, Lt, Le, Gt, Ge,
    And, Or, Bang,
    PlusEq, MinusEq, StarEq, SlashEq,
    PlusPlus, MinusMinus,
    Eof,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut out = Vec::new();
    while i < n {
        let c = b[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Comments
        if c == '/' && i + 1 < n && b[i + 1] == b'/' {
            while i < n && b[i] != b'\n' { i += 1; }
            continue;
        }
        if c == '/' && i + 1 < n && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') { i += 1; }
            i = (i + 2).min(n);
            continue;
        }
        // Strings
        if c == '\'' || c == '"' {
            let q = b[i];
            i += 1;
            let start = i;
            while i < n && b[i] != q {
                if b[i] == b'\\' && i + 1 < n { i += 2; } else { i += 1; }
            }
            out.push(Tok::Str(String::from_utf8_lossy(&b[start..i]).to_string()));
            if i < n { i += 1; }
            continue;
        }
        // Numbers
        if c.is_ascii_digit() || (c == '.' && i + 1 < n && b[i + 1].is_ascii_digit()) {
            let start = i;
            while i < n && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b'e' || b[i] == b'E') {
                i += 1;
            }
            let s = String::from_utf8_lossy(&b[start..i]);
            out.push(Tok::Num(s.parse::<f32>().unwrap_or(0.0)));
            continue;
        }
        // Identifiers
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                i += 1;
            }
            out.push(Tok::Ident(String::from_utf8_lossy(&b[start..i]).to_string()));
            continue;
        }
        // Multi-char operators
        let next = if i + 1 < n { b[i + 1] as char } else { '\0' };
        let next2 = if i + 2 < n { b[i + 2] as char } else { '\0' };
        match (c, next, next2) {
            ('=', '=', '=') => { out.push(Tok::EqEq); i += 3; }
            ('!', '=', '=') => { out.push(Tok::Ne); i += 3; }
            ('=', '=', _) => { out.push(Tok::EqEq); i += 2; }
            ('!', '=', _) => { out.push(Tok::Ne); i += 2; }
            ('<', '=', _) => { out.push(Tok::Le); i += 2; }
            ('>', '=', _) => { out.push(Tok::Ge); i += 2; }
            ('&', '&', _) => { out.push(Tok::And); i += 2; }
            ('|', '|', _) => { out.push(Tok::Or); i += 2; }
            ('+', '=', _) => { out.push(Tok::PlusEq); i += 2; }
            ('-', '=', _) => { out.push(Tok::MinusEq); i += 2; }
            ('*', '=', _) => { out.push(Tok::StarEq); i += 2; }
            ('/', '=', _) => { out.push(Tok::SlashEq); i += 2; }
            ('+', '+', _) => { out.push(Tok::PlusPlus); i += 2; }
            ('-', '-', _) => { out.push(Tok::MinusMinus); i += 2; }
            _ => {
                i += 1;
                match c {
                    '(' => out.push(Tok::LParen),
                    ')' => out.push(Tok::RParen),
                    '{' => out.push(Tok::LBrace),
                    '}' => out.push(Tok::RBrace),
                    '[' => out.push(Tok::LBracket),
                    ']' => out.push(Tok::RBracket),
                    '.' => out.push(Tok::Dot),
                    ',' => out.push(Tok::Comma),
                    ';' => out.push(Tok::Semi),
                    ':' => out.push(Tok::Colon),
                    '?' => out.push(Tok::Question),
                    '+' => out.push(Tok::Plus),
                    '-' => out.push(Tok::Minus),
                    '*' => out.push(Tok::Star),
                    '/' => out.push(Tok::Slash),
                    '%' => out.push(Tok::Percent),
                    '=' => out.push(Tok::Eq),
                    '<' => out.push(Tok::Lt),
                    '>' => out.push(Tok::Gt),
                    '!' => out.push(Tok::Bang),
                    _ => {}
                }
            }
        }
    }
    out.push(Tok::Eof);
    out
}

/// Extract default numeric/bool values from `createScriptProperties().addSlider({...}).addCheckbox({...})`.
fn extract_script_props(src: &str) -> HashMap<String, f32> {
    let mut map = HashMap::new();
    let toks = tokenize(src);
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Ident(ref id) = toks[i] {
            if id == "addSlider" || id == "addCheckbox" {
                let mut cur_name: Option<String> = None;
                let mut cur_val: Option<f32> = None;
                let mut depth = 0i32;
                let mut j = i + 1;
                while j < toks.len() {
                    match &toks[j] {
                        Tok::LParen | Tok::LBrace => depth += 1,
                        Tok::RParen | Tok::RBrace => {
                            depth -= 1;
                            if depth <= 0 { break; }
                        }
                        Tok::Ident(k) if k == "name" && matches!(toks.get(j + 1), Some(Tok::Colon)) => {
                            if let Some(Tok::Str(s)) = toks.get(j + 2) {
                                cur_name = Some(s.clone());
                            }
                        }
                        Tok::Ident(k) if k == "value" && matches!(toks.get(j + 1), Some(Tok::Colon)) => {
                            match toks.get(j + 2) {
                                Some(Tok::Num(v)) => cur_val = Some(*v),
                                Some(Tok::Minus) => {
                                    if let Some(Tok::Num(v)) = toks.get(j + 3) {
                                        cur_val = Some(-*v);
                                    }
                                }
                                Some(Tok::Ident(b)) if b == "true" => cur_val = Some(1.0),
                                Some(Tok::Ident(b)) if b == "false" => cur_val = Some(0.0),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                if let (Some(n), Some(v)) = (cur_name, cur_val) {
                    map.insert(n, v);
                }
                i = j;
            }
        }
        i += 1;
    }
    map
}

#[derive(Clone)]
enum LValue {
    Local(u16),
    Shared(u16),
    ValX,
    ValY,
    ValZ,
}

pub struct SkyVmBuilder {
    shared_map: HashMap<String, u16>,
    const_map: HashMap<u32, u16>,
    consts: Vec<f32>,
    next_local: u16,
    nodes: Vec<NodeState>,
    scripts: Vec<ScriptEntry>,
}

impl SkyVmBuilder {
    pub fn new() -> Self {
        Self {
            shared_map: HashMap::new(),
            const_map: HashMap::new(),
            consts: Vec::new(),
            next_local: 0,
            nodes: Vec::new(),
            scripts: Vec::new(),
        }
    }

    pub fn add_node(&mut self, node: NodeState) -> u32 {
        let idx = self.nodes.len() as u32;
        self.nodes.push(node);
        idx
    }

    pub fn has_scripts(&self) -> bool {
        !self.scripts.is_empty()
    }

    pub fn build(self) -> SkyVmProgram {
        SkyVmProgram {
            num_shared: self.shared_map.len() as u16,
            num_locals: self.next_local,
            consts: self.consts,
            nodes: self.nodes,
            scripts: self.scripts,
        }
    }

    fn intern_const(&mut self, v: f32) -> u16 {
        let k = v.to_bits();
        if let Some(&idx) = self.const_map.get(&k) {
            return idx;
        }
        let idx = self.consts.len() as u16;
        self.consts.push(v);
        self.const_map.insert(k, idx);
        idx
    }

    fn intern_shared(&mut self, name: &str) -> u16 {
        if let Some(&idx) = self.shared_map.get(name) {
            return idx;
        }
        let idx = self.shared_map.len() as u16;
        self.shared_map.insert(name.to_string(), idx);
        idx
    }

    fn alloc_local(&mut self) -> u16 {
        let id = self.next_local;
        self.next_local = self.next_local.saturating_add(1);
        id
    }

    pub fn compile_script(&mut self, src: &str, target_node: u32, prop: u8, init_val: [f32; 3]) -> bool {
        self.compile_script_with_props(src, target_node, prop, init_val, None)
    }

    pub fn compile_script_with_props(
        &mut self,
        src: &str,
        target_node: u32,
        prop: u8,
        init_val: [f32; 3],
        overrides: Option<&HashMap<String, f32>>,
    ) -> bool {
        let mut props = extract_script_props(src);
        if let Some(ov) = overrides {
            for (k, &v) in ov {
                props.insert(k.clone(), v);
            }
        }

        // Pattern A (catalog-wide WE preset): cursor-follow Vec3 origin script
        // (`input.cursorWorldPosition` + `.subtract(` + `.normalize(` + `maxDistance` + `distanceScale`).
        if prop == rwp_common::skyvm::PROP_ORIGIN
            && src.contains("cursorWorldPosition")
            && src.contains(".subtract(")
            && src.contains(".normalize(")
        {
            let max_dist = props.get("maxDistance").copied().unwrap_or(50.0).max(0.0);
            let dist_scale = props.get("distanceScale").copied().unwrap_or(0.1).clamp(0.0, 2.0);
            let bx = self.intern_const(init_val[0]);
            let by = self.intern_const(init_val[1]);
            let eps = self.intern_const(1e-3);
            let c_max = self.intern_const(max_dist);
            let c_scl = self.intern_const(dist_scale);
            let slot_len = self.alloc_local();
            let slot_d = self.alloc_local();
            let mut code = Vec::new();
            let push_k = |c: &mut Vec<u8>, k: u16| {
                c.push(Op::PushConst as u8);
                c.extend_from_slice(&k.to_le_bytes());
            };
            let ld = |c: &mut Vec<u8>, s: u16| {
                c.push(Op::LoadLocal as u8);
                c.extend_from_slice(&s.to_le_bytes());
            };
            let st = |c: &mut Vec<u8>, s: u16| {
                c.push(Op::StoreLocal as u8);
                c.extend_from_slice(&s.to_le_bytes());
            };
            // len = hypot(cx, cy) + eps
            code.push(Op::LoadCursorX as u8);
            code.push(Op::LoadCursorY as u8);
            code.push(Op::MathHypot as u8);
            push_k(&mut code, eps);
            code.push(Op::Add as u8);
            st(&mut code, slot_len);
            // d = min(max_dist, len * dist_scale)
            push_k(&mut code, c_max);
            ld(&mut code, slot_len);
            push_k(&mut code, c_scl);
            code.push(Op::Mul as u8);
            code.push(Op::MathMin as u8);
            st(&mut code, slot_d);
            // val.x = bx + (cx / len) * d
            push_k(&mut code, bx);
            code.push(Op::LoadCursorX as u8);
            ld(&mut code, slot_len);
            code.push(Op::Div as u8);
            ld(&mut code, slot_d);
            code.push(Op::Mul as u8);
            code.push(Op::Add as u8);
            code.push(Op::StoreValX as u8);
            // val.y = by + (cy / len) * d
            push_k(&mut code, by);
            code.push(Op::LoadCursorY as u8);
            ld(&mut code, slot_len);
            code.push(Op::Div as u8);
            ld(&mut code, slot_d);
            code.push(Op::Mul as u8);
            code.push(Op::Add as u8);
            code.push(Op::StoreValY as u8);
            code.push(Op::Return as u8);
            self.scripts.push(ScriptEntry {
                target_node,
                prop,
                init_val,
                init_code: Vec::new(),
                update_code: code,
                enter_code: Vec::new(),
                leave_code: Vec::new(),
                click_code: Vec::new(),
            });
            return true;
        }

        // Pattern B (catalog-wide WE preset): cursor-distance scale script (e.g. mouth / breathing)
        // (`input.cursorWorldPosition` + `.length()` + `minY` + `maxY` + `ratio`).
        if prop == rwp_common::skyvm::PROP_SCALE
            && src.contains("cursorWorldPosition")
            && src.contains(".length(")
            && (src.contains("minY") || props.contains_key("minY"))
        {
            let min_y = props.get("minY").copied().unwrap_or(0.35).max(0.2);
            let max_y = props.get("maxY").copied().unwrap_or(1.0).max(0.1);
            let ratio = props.get("ratio").copied().unwrap_or(0.08).max(0.0);
            let k_min = self.intern_const(min_y);
            let k_max = self.intern_const(max_y);
            let k_zero = self.intern_const(0.0);
            let k_gain = self.intern_const(ratio * 0.01);
            let k_sx = self.intern_const(init_val[0].max(0.01));
            let mut code = Vec::new();
            let push_k = |c: &mut Vec<u8>, k: u16| {
                c.push(Op::PushConst as u8);
                c.extend_from_slice(&k.to_le_bytes());
            };
            push_k(&mut code, k_sx);
            code.push(Op::StoreValX as u8);
            // val.y = minY + max(min(hypot(cx, cy) * ratio * 0.01, maxY), 0)
            push_k(&mut code, k_min);
            code.push(Op::LoadCursorX as u8);
            code.push(Op::LoadCursorY as u8);
            code.push(Op::MathHypot as u8);
            push_k(&mut code, k_gain);
            code.push(Op::Mul as u8);
            push_k(&mut code, k_max);
            code.push(Op::MathMin as u8);
            push_k(&mut code, k_zero);
            code.push(Op::MathMax as u8);
            code.push(Op::Add as u8);
            code.push(Op::StoreValY as u8);
            code.push(Op::Return as u8);
            self.scripts.push(ScriptEntry {
                target_node,
                prop,
                init_val,
                init_code: Vec::new(),
                update_code: code,
                enter_code: Vec::new(),
                leave_code: Vec::new(),
                click_code: Vec::new(),
            });
            return true;
        }

        // Pattern C (catalog-wide WE preset): cursor-tilt Z rotation script
        // (`input.cursorWorldPosition.x` + `zScaleFactor` + `lerpFactor`).
        if prop == rwp_common::skyvm::PROP_ANGLES
            && src.contains("cursorWorldPosition")
            && (props.contains_key("zScaleFactor") || src.contains("zScaleFactor"))
        {
            let z_scale_deg = props.get("zScaleFactor").copied().unwrap_or(-0.005);
            // SkyVM's PROP_ANGLES applies `.to_radians()` at runtime, so Pattern C outputs DEGREES!
            // Negate sign so moving cursor left leans top of head left, moving right leans right.
            let z_scale_out = -z_scale_deg * 1.4;
            let lerp_f = props.get("lerpFactor").copied().unwrap_or(0.14).clamp(0.02, 1.0);
            let one_m_lerp = 1.0 - lerp_f;
            let k_scale = self.intern_const(z_scale_out);
            let k_half = self.intern_const(0.5);
            let k_lerp = self.intern_const(lerp_f);
            let k_oml = self.intern_const(one_m_lerp);
            let k_min = self.intern_const(-10.0);
            let k_max = self.intern_const(10.0);
            let slot_cur = self.alloc_local();
            let mut code = Vec::new();
            let push_k = |c: &mut Vec<u8>, k: u16| {
                c.push(Op::PushConst as u8);
                c.extend_from_slice(&k.to_le_bytes());
            };
            let ld = |c: &mut Vec<u8>, s: u16| {
                c.push(Op::LoadLocal as u8);
                c.extend_from_slice(&s.to_le_bytes());
            };
            let st = |c: &mut Vec<u8>, s: u16| {
                c.push(Op::StoreLocal as u8);
                c.extend_from_slice(&s.to_le_bytes());
            };
            // cx_centered = cursorWorldPosition.x - canvasW * 0.5
            // target = clamp(cx_centered * z_scale_rad, -0.21, 0.21)
            // cur = cur * (1 - lerp) + target * lerp
            ld(&mut code, slot_cur);
            push_k(&mut code, k_oml);
            code.push(Op::Mul as u8);
            code.push(Op::LoadCursorX as u8);
            code.push(Op::LoadCanvasW as u8);
            push_k(&mut code, k_half);
            code.push(Op::Mul as u8);
            code.push(Op::Sub as u8);
            push_k(&mut code, k_scale);
            code.push(Op::Mul as u8);
            push_k(&mut code, k_min);
            code.push(Op::MathMax as u8);
            push_k(&mut code, k_max);
            code.push(Op::MathMin as u8);
            push_k(&mut code, k_lerp);
            code.push(Op::Mul as u8);
            code.push(Op::Add as u8);
            st(&mut code, slot_cur);
            ld(&mut code, slot_cur);
            code.push(Op::StoreValZ as u8);
            code.push(Op::Return as u8);
            self.scripts.push(ScriptEntry {
                target_node,
                prop,
                init_val,
                init_code: Vec::new(),
                update_code: code,
                enter_code: Vec::new(),
                leave_code: Vec::new(),
                click_code: Vec::new(),
            });
            return true;
        }

        // Skip scripts depending on unsupported runtime APIs (e.g. audio buffers, cross-layer lookup, or Vec3 methods)
        // so layers keep their author-placed origin/scale instead of collapsing to (0,0) or 0x0.
        if src.contains("getLayer(")
            || src.contains("registerAudioBuffers")
            || src.contains("getAudioSamples")
            || src.contains("createAudioBuffer")
            || src.contains(".subtract(")
            || src.contains(".normalize(")
        {
            return false;
        }
        let toks = tokenize(src);
        let mut init_code = Vec::new();
        let mut update_code = Vec::new();
        let mut enter_code = Vec::new();
        let mut leave_code = Vec::new();
        let mut click_code = Vec::new();
        let mut locals: HashMap<String, u16> = HashMap::new();

        // Pre-pass: collect all helper functions so `update()` can call helpers declared below it
        let mut helpers: HashMap<String, (Vec<String>, Vec<Tok>)> = HashMap::new();
        {
            let mut k = 0;
            while k < toks.len() && toks[k] != Tok::Eof {
                if matches!(&toks[k], Tok::Ident(s) if s == "function") {
                    let fname = match toks.get(k + 1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => String::new(),
                    };
                    let mut params = Vec::new();
                    while k < toks.len() && toks[k] != Tok::LParen && toks[k] != Tok::LBrace && toks[k] != Tok::Eof { k += 1; }
                    if toks.get(k) == Some(&Tok::LParen) {
                        k += 1;
                        while k < toks.len() && toks[k] != Tok::RParen {
                            if let Tok::Ident(pn) = &toks[k] { params.push(pn.clone()); }
                            k += 1;
                        }
                        if k < toks.len() { k += 1; }
                    }
                    while k < toks.len() && toks[k] != Tok::LBrace && toks[k] != Tok::Eof { k += 1; }
                    if toks.get(k) != Some(&Tok::LBrace) { break; }
                    let body_start = k + 1;
                    let mut depth = 1i32;
                    k += 1;
                    while k < toks.len() && depth > 0 {
                        if toks[k] == Tok::LBrace { depth += 1; }
                        else if toks[k] == Tok::RBrace { depth -= 1; }
                        k += 1;
                    }
                    let body_end = k.saturating_sub(1);
                    if !matches!(fname.as_str(), "" | "update" | "cursorEnter" | "cursorLeave" | "cursorClick")
                        && body_end > body_start
                        && body_end - body_start <= 256
                    {
                        helpers.insert(fname, (params, toks[body_start..body_end].to_vec()));
                    }
                    continue;
                }
                k += 1;
            }
        }
        // Main pass: scan top-level var/let/const, shared assignments, and exported hooks
        let mut i = 0;
        let mut found_any = false;
        while i < toks.len() && toks[i] != Tok::Eof {
            // Skip `export`
            if matches!(&toks[i], Tok::Ident(s) if s == "export") {
                i += 1;
                continue;
            }
            // Skip `import ...;`
            if matches!(&toks[i], Tok::Ident(s) if s == "import") {
                while i < toks.len() && toks[i] != Tok::Semi && toks[i] != Tok::Eof { i += 1; }
                i += 1;
                continue;
            }
            // Function declaration
            if matches!(&toks[i], Tok::Ident(s) if s == "function") {
                let fname = match toks.get(i + 1) {
                    Some(Tok::Ident(n)) => n.clone(),
                    _ => String::new(),
                };
                // Collect parameter names inside `(...)`
                let mut params = Vec::new();
                while i < toks.len() && toks[i] != Tok::LParen && toks[i] != Tok::LBrace && toks[i] != Tok::Eof { i += 1; }
                if toks.get(i) == Some(&Tok::LParen) {
                    i += 1;
                    while i < toks.len() && toks[i] != Tok::RParen {
                        if let Tok::Ident(pn) = &toks[i] {
                            params.push(pn.clone());
                        }
                        i += 1;
                    }
                    if i < toks.len() { i += 1; }
                }
                // Skip to opening `{`
                while i < toks.len() && toks[i] != Tok::LBrace && toks[i] != Tok::Eof { i += 1; }
                if toks.get(i) != Some(&Tok::LBrace) { break; }
                let body_start = i + 1;
                let mut depth = 1i32;
                i += 1;
                while i < toks.len() && depth > 0 {
                    if toks[i] == Tok::LBrace { depth += 1; }
                    else if toks[i] == Tok::RBrace { depth -= 1; }
                    i += 1;
                }
                let body_end = i.saturating_sub(1);
                let target_buf = match fname.as_str() {
                    "update" => Some(&mut update_code),
                    "cursorEnter" => Some(&mut enter_code),
                    "cursorLeave" => Some(&mut leave_code),
                    "cursorClick" => Some(&mut click_code),
                    _ => None,
                };
                if let Some(buf) = target_buf {
                    let mut p = Parser {
                        toks: &toks[body_start..body_end],
                        pos: 0,
                        code: buf,
                        builder: self,
                        locals: &mut locals,
                        props: &props,
                        helpers: &helpers,
                        break_stack: Vec::new(),
                        inline_depth: 0,
                        ret_slot: None,
                        ret_jmps: Vec::new(),
                    };
                    p.parse_stmts();
                    buf.push(Op::Return as u8);
                    found_any = true;
                }
                continue;
            }
            // Top-level variable init (`let/var/const x = expr;`) — skip scriptProperties
            if matches!(&toks[i], Tok::Ident(s) if s == "let" || s == "var" || s == "const") {
                if let Some(Tok::Ident(vname)) = toks.get(i + 1) {
                    if vname == "scriptProperties" {
                        while i < toks.len() && toks[i] != Tok::Semi && toks[i] != Tok::Eof { i += 1; }
                        i += 1;
                        continue;
                    }
                    let stmt_start = i;
                    while i < toks.len() && toks[i] != Tok::Semi && toks[i] != Tok::Eof {
                        if toks[i] == Tok::LBrace {
                            let mut d = 1i32;
                            i += 1;
                            while i < toks.len() && d > 0 {
                                if toks[i] == Tok::LBrace { d += 1; }
                                else if toks[i] == Tok::RBrace { d -= 1; }
                                i += 1;
                            }
                            continue;
                        }
                        i += 1;
                    }
                    let stmt_end = i;
                    let mut p = Parser {
                        toks: &toks[stmt_start..stmt_end],
                        pos: 0,
                        code: &mut init_code,
                        builder: self,
                        locals: &mut locals,
                        props: &props,
                        helpers: &helpers,
                        break_stack: Vec::new(),
                        inline_depth: 0,
                        ret_slot: None,
                        ret_jmps: Vec::new(),
                    };
                    p.parse_stmt();
                    i += 1;
                    continue;
                }
            }
            // Top-level `shared.foo = expr;`
            if matches!(&toks[i], Tok::Ident(s) if s == "shared") {
                let stmt_start = i;
                while i < toks.len() && toks[i] != Tok::Semi && toks[i] != Tok::Eof { i += 1; }
                let mut p = Parser {
                    toks: &toks[stmt_start..i],
                    pos: 0,
                    code: &mut init_code,
                    builder: self,
                    locals: &mut locals,
                    props: &props,
                    helpers: &helpers,
                    break_stack: Vec::new(),
                    inline_depth: 0,
                    ret_slot: None,
                    ret_jmps: Vec::new(),
                };
                p.parse_stmt();
                i += 1;
                continue;
            }
            i += 1;
        }

        if found_any {
            if !init_code.is_empty() {
                init_code.push(Op::Return as u8);
            }
            self.scripts.push(ScriptEntry {
                target_node,
                prop,
                init_val,
                init_code,
                update_code,
                enter_code,
                leave_code,
                click_code,
            });
            true
        } else {
            false
        }
    }
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
    code: &'a mut Vec<u8>,
    builder: &'a mut SkyVmBuilder,
    locals: &'a mut HashMap<String, u16>,
    props: &'a HashMap<String, f32>,
    helpers: &'a HashMap<String, (Vec<String>, Vec<Tok>)>,
    break_stack: Vec<Vec<usize>>,
    inline_depth: u8,
    ret_slot: Option<u16>,
    ret_jmps: Vec<usize>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).unwrap_or(&Tok::Eof)
    }
    fn peek_at(&self, off: usize) -> &Tok {
        self.toks.get(self.pos + off).unwrap_or(&Tok::Eof)
    }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos < self.toks.len() { self.pos += 1; }
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == t { self.pos += 1; true } else { false }
    }
    fn emit(&mut self, op: Op) {
        self.code.push(op as u8);
    }
    fn emit_u16(&mut self, v: u16) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }
    fn emit_const(&mut self, v: f32) {
        let idx = self.builder.intern_const(v);
        self.emit(Op::PushConst);
        self.emit_u16(idx);
    }
    fn emit_jump(&mut self, op: Op) -> usize {
        self.emit(op);
        let at = self.code.len();
        self.code.extend_from_slice(&0i32.to_le_bytes());
        at
    }
    fn patch_jump(&mut self, at: usize) {
        let rel = (self.code.len() as i64) - ((at + 4) as i64);
        self.code[at..at + 4].copy_from_slice(&(rel as i32).to_le_bytes());
    }
    fn get_or_alloc_local(&mut self, name: &str) -> u16 {
        if let Some(&id) = self.locals.get(name) {
            return id;
        }
        let id = self.builder.alloc_local();
        self.locals.insert(name.to_string(), id);
        id
    }
    fn store_lv(&mut self, lv: &LValue) {
        match *lv {
            LValue::Local(id) => { self.emit(Op::StoreLocal); self.emit_u16(id); }
            LValue::Shared(id) => { self.emit(Op::StoreShared); self.emit_u16(id); }
            LValue::ValX => self.emit(Op::StoreValX),
            LValue::ValY => self.emit(Op::StoreValY),
            LValue::ValZ => self.emit(Op::StoreValZ),
        }
    }
    fn load_lv(&mut self, lv: &LValue) {
        match *lv {
            LValue::Local(id) => { self.emit(Op::LoadLocal); self.emit_u16(id); }
            LValue::Shared(id) => { self.emit(Op::LoadShared); self.emit_u16(id); }
            LValue::ValX => self.emit(Op::LoadValX),
            LValue::ValY => self.emit(Op::LoadValY),
            LValue::ValZ => self.emit(Op::LoadValZ),
        }
    }

    fn parse_stmts(&mut self) {
        while self.peek() != &Tok::Eof && self.peek() != &Tok::RBrace {
            let before = self.pos;
            self.parse_stmt();
            if self.pos == before { self.pos += 1; }
        }
    }

    fn parse_block(&mut self) {
        if self.eat(&Tok::LBrace) {
            self.parse_stmts();
            self.eat(&Tok::RBrace);
        } else {
            self.parse_stmt();
        }
    }

    fn parse_stmt(&mut self) {
        while self.eat(&Tok::Semi) {}
        match self.peek().clone() {
            Tok::Eof | Tok::RBrace => {}
            Tok::LBrace => self.parse_block(),
            Tok::Ident(s) if s == "let" || s == "var" || s == "const" => {
                self.next();
                loop {
                    let Tok::Ident(name) = self.next() else { break };
                    if self.eat(&Tok::Eq) {
                        if self.peek() == &Tok::LBrace {
                            // Object literal `{ x: expr, y: expr }` -> flatten to `name.x`, `name.y`
                            self.next();
                            while self.peek() != &Tok::RBrace && self.peek() != &Tok::Eof {
                                if let Tok::Ident(field) = self.next() {
                                    self.eat(&Tok::Colon);
                                    let slot = self.get_or_alloc_local(&format!("{name}.{field}"));
                                    self.parse_expr();
                                    self.emit(Op::StoreLocal);
                                    self.emit_u16(slot);
                                }
                                self.eat(&Tok::Comma);
                            }
                            self.eat(&Tok::RBrace);
                        } else {
                            let slot = self.get_or_alloc_local(&name);
                            self.parse_expr();
                            self.emit(Op::StoreLocal);
                            self.emit_u16(slot);
                        }
                    } else {
                        let _ = self.get_or_alloc_local(&name);
                    }
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.eat(&Tok::Semi);
            }
            Tok::Ident(s) if s == "if" => {
                self.next();
                self.eat(&Tok::LParen);
                self.parse_expr();
                self.eat(&Tok::RParen);
                let jf = self.emit_jump(Op::JumpIfFalse);
                self.parse_block();
                if matches!(self.peek(), Tok::Ident(e) if e == "else") {
                    self.next();
                    let jend = self.emit_jump(Op::Jump);
                    self.patch_jump(jf);
                    self.parse_block();
                    self.patch_jump(jend);
                } else {
                    self.patch_jump(jf);
                }
            }
            Tok::Ident(s) if s == "switch" => {
                self.next();
                self.eat(&Tok::LParen);
                let disc_slot = self.builder.alloc_local();
                self.parse_expr();
                self.emit(Op::StoreLocal);
                self.emit_u16(disc_slot);
                self.eat(&Tok::RParen);
                if self.eat(&Tok::LBrace) {
                    self.break_stack.push(Vec::new());
                    let mut next_case_jmp: Option<usize> = None;
                    while self.peek() != &Tok::RBrace && self.peek() != &Tok::Eof {
                        if matches!(self.peek(), Tok::Ident(c) if c == "case") {
                            if let Some(jf) = next_case_jmp.take() {
                                self.patch_jump(jf);
                            }
                            self.next();
                            self.emit(Op::LoadLocal);
                            self.emit_u16(disc_slot);
                            self.parse_expr();
                            self.emit(Op::Eq);
                            self.eat(&Tok::Colon);
                            next_case_jmp = Some(self.emit_jump(Op::JumpIfFalse));
                        } else if matches!(self.peek(), Tok::Ident(c) if c == "default") {
                            if let Some(jf) = next_case_jmp.take() {
                                self.patch_jump(jf);
                            }
                            self.next();
                            self.eat(&Tok::Colon);
                        } else {
                            self.parse_stmt();
                        }
                    }
                    if let Some(jf) = next_case_jmp.take() {
                        self.patch_jump(jf);
                    }
                    self.eat(&Tok::RBrace);
                    if let Some(breaks) = self.break_stack.pop() {
                        for b in breaks {
                            self.patch_jump(b);
                        }
                    }
                }
            }
            Tok::Ident(s) if s == "while" => {
                self.next();
                let loop_start = self.code.len();
                self.eat(&Tok::LParen);
                self.parse_expr();
                self.eat(&Tok::RParen);
                let jf = self.emit_jump(Op::JumpIfFalse);
                self.break_stack.push(Vec::new());
                self.parse_block();
                let back = self.emit_jump(Op::Jump);
                let rel = (loop_start as i64) - ((back + 4) as i64);
                self.code[back..back + 4].copy_from_slice(&(rel as i32).to_le_bytes());
                self.patch_jump(jf);
                if let Some(breaks) = self.break_stack.pop() {
                    for b in breaks {
                        self.patch_jump(b);
                    }
                }
            }
            Tok::Ident(s) if s == "for" => {
                self.next();
                self.eat(&Tok::LParen);
                // Init clause
                if self.peek() != &Tok::Semi {
                    self.parse_stmt();
                } else {
                    self.eat(&Tok::Semi);
                }
                let cond_pos = self.code.len();
                // Condition clause
                let jf = if self.peek() != &Tok::Semi {
                    self.parse_expr();
                    self.eat(&Tok::Semi);
                    Some(self.emit_jump(Op::JumpIfFalse))
                } else {
                    self.eat(&Tok::Semi);
                    None
                };
                // Save step tokens until matching `)`
                let mut step_toks = Vec::new();
                let mut pdepth = 1i32;
                while self.peek() != &Tok::Eof {
                    let t = self.next();
                    if t == Tok::LParen { pdepth += 1; }
                    else if t == Tok::RParen {
                        pdepth -= 1;
                        if pdepth == 0 { break; }
                    }
                    step_toks.push(t);
                }
                self.break_stack.push(Vec::new());
                self.parse_block();
                // Emit step clause
                if !step_toks.is_empty() {
                    let mut sp = Parser {
                        toks: &step_toks,
                        pos: 0,
                        code: self.code,
                        builder: self.builder,
                        locals: self.locals,
                        props: self.props,
                        helpers: self.helpers,
                        break_stack: Vec::new(),
                        inline_depth: self.inline_depth,
                        ret_slot: self.ret_slot,
                        ret_jmps: Vec::new(),
                    };
                    sp.parse_stmts();
                }
                let back = self.emit_jump(Op::Jump);
                let rel = (cond_pos as i64) - ((back + 4) as i64);
                self.code[back..back + 4].copy_from_slice(&(rel as i32).to_le_bytes());
                if let Some(j) = jf {
                    self.patch_jump(j);
                }
                if let Some(breaks) = self.break_stack.pop() {
                    for b in breaks {
                        self.patch_jump(b);
                    }
                }
            }
            Tok::Ident(s) if s == "break" => {
                self.next();
                let j = self.emit_jump(Op::Jump);
                if let Some(top) = self.break_stack.last_mut() {
                    top.push(j);
                }
                self.eat(&Tok::Semi);
            }
            Tok::Ident(s) if s == "return" => {
                self.next();
                if self.peek() != &Tok::Semi && self.peek() != &Tok::RBrace && self.peek() != &Tok::Eof {
                    self.parse_expr();
                    if let Some(rs) = self.ret_slot {
                        self.emit(Op::StoreLocal);
                        self.emit_u16(rs);
                        let j = self.emit_jump(Op::Jump);
                        self.ret_jmps.push(j);
                    } else {
                        self.emit(Op::Pop);
                    }
                }
                self.eat(&Tok::Semi);
            }
            _ => {
                // Check for assignment or `++`/`--`
                if let Some((lv, op_tok)) = self.try_parse_lvalue_assign() {
                    match op_tok {
                        Tok::Eq => {
                            self.parse_expr();
                            self.store_lv(&lv);
                        }
                        Tok::PlusEq => {
                            self.load_lv(&lv);
                            self.parse_expr();
                            self.emit(Op::Add);
                            self.store_lv(&lv);
                        }
                        Tok::MinusEq => {
                            self.load_lv(&lv);
                            self.parse_expr();
                            self.emit(Op::Sub);
                            self.store_lv(&lv);
                        }
                        Tok::StarEq => {
                            self.load_lv(&lv);
                            self.parse_expr();
                            self.emit(Op::Mul);
                            self.store_lv(&lv);
                        }
                        Tok::SlashEq => {
                            self.load_lv(&lv);
                            self.parse_expr();
                            self.emit(Op::Div);
                            self.store_lv(&lv);
                        }
                        Tok::PlusPlus => {
                            self.load_lv(&lv);
                            self.emit_const(1.0);
                            self.emit(Op::Add);
                            self.store_lv(&lv);
                        }
                        Tok::MinusMinus => {
                            self.load_lv(&lv);
                            self.emit_const(1.0);
                            self.emit(Op::Sub);
                            self.store_lv(&lv);
                        }
                        _ => {}
                    }
                    self.eat(&Tok::Semi);
                } else {
                    self.parse_expr();
                    self.emit(Op::Pop);
                    self.eat(&Tok::Semi);
                }
            }
        }
    }

    fn try_parse_lvalue_assign(&mut self) -> Option<(LValue, Tok)> {
        let save = self.pos;
        let name = match self.peek().clone() {
            Tok::Ident(s) => s,
            _ => return None,
        };
        self.next();
        let lv = if self.eat(&Tok::Dot) {
            let field = match self.next() {
                Tok::Ident(f) => f,
                _ => { self.pos = save; return None; }
            };
            if name == "shared" {
                LValue::Shared(self.builder.intern_shared(&field))
            } else if name == "value" {
                match field.as_str() {
                    "x" => LValue::ValX,
                    "y" => LValue::ValY,
                    "z" => LValue::ValZ,
                    _ => { self.pos = save; return None; }
                }
            } else {
                LValue::Local(self.get_or_alloc_local(&format!("{name}.{field}")))
            }
        } else if name == "value" {
            LValue::ValX
        } else {
            LValue::Local(self.get_or_alloc_local(&name))
        };
        match self.peek().clone() {
            op @ (Tok::Eq | Tok::PlusEq | Tok::MinusEq | Tok::StarEq | Tok::SlashEq | Tok::PlusPlus | Tok::MinusMinus) => {
                self.next();
                Some((lv, op))
            }
            _ => {
                self.pos = save;
                None
            }
        }
    }

    fn parse_expr(&mut self) {
        self.parse_or();
        if self.eat(&Tok::Question) {
            let jf = self.emit_jump(Op::JumpIfFalse);
            self.parse_expr();
            self.eat(&Tok::Colon);
            let jend = self.emit_jump(Op::Jump);
            self.patch_jump(jf);
            self.parse_expr();
            self.patch_jump(jend);
        }
    }

    fn parse_or(&mut self) {
        self.parse_and();
        while self.eat(&Tok::Or) {
            self.parse_and();
            self.emit(Op::Or);
        }
    }

    fn parse_and(&mut self) {
        self.parse_eq();
        while self.eat(&Tok::And) {
            self.parse_eq();
            self.emit(Op::And);
        }
    }

    fn parse_eq(&mut self) {
        self.parse_cmp();
        loop {
            if self.eat(&Tok::EqEq) { self.parse_cmp(); self.emit(Op::Eq); }
            else if self.eat(&Tok::Ne) { self.parse_cmp(); self.emit(Op::Ne); }
            else { break; }
        }
    }

    fn parse_cmp(&mut self) {
        self.parse_add();
        loop {
            if self.eat(&Tok::Lt) { self.parse_add(); self.emit(Op::Lt); }
            else if self.eat(&Tok::Le) { self.parse_add(); self.emit(Op::Le); }
            else if self.eat(&Tok::Gt) { self.parse_add(); self.emit(Op::Gt); }
            else if self.eat(&Tok::Ge) { self.parse_add(); self.emit(Op::Ge); }
            else { break; }
        }
    }

    fn parse_add(&mut self) {
        self.parse_mul();
        loop {
            if self.eat(&Tok::Plus) { self.parse_mul(); self.emit(Op::Add); }
            else if self.eat(&Tok::Minus) { self.parse_mul(); self.emit(Op::Sub); }
            else { break; }
        }
    }

    fn parse_mul(&mut self) {
        self.parse_unary();
        loop {
            if self.eat(&Tok::Star) { self.parse_unary(); self.emit(Op::Mul); }
            else if self.eat(&Tok::Slash) { self.parse_unary(); self.emit(Op::Div); }
            else if self.eat(&Tok::Percent) { self.parse_unary(); self.emit(Op::Mod); }
            else { break; }
        }
    }

    fn parse_unary(&mut self) {
        if self.eat(&Tok::Minus) { self.parse_unary(); self.emit(Op::Neg); }
        else if self.eat(&Tok::Plus) { self.parse_unary(); }
        else if self.eat(&Tok::Bang) { self.parse_unary(); self.emit(Op::Not); }
        else { self.parse_primary(); }
    }

    fn parse_primary(&mut self) {
        match self.next() {
            Tok::Num(v) => self.emit_const(v),
            Tok::LParen => {
                self.parse_expr();
                self.eat(&Tok::RParen);
            }
            Tok::Ident(name) => {
                if name == "true" { self.emit_const(1.0); return; }
                if name == "false" { self.emit_const(0.0); return; }
                // Handle `typeof shared.foo === 'undefined'` / `!== 'undefined'`
                if name == "typeof" {
                    let is_shared_ident = matches!(self.peek(), Tok::Ident(s) if s == "shared");
                    let mut shared_id: Option<u16> = None;
                    if is_shared_ident && matches!(self.peek_at(1), Tok::Dot) {
                        self.next(); // shared
                        self.next(); // .
                        if let Tok::Ident(f) = self.next() {
                            shared_id = Some(self.builder.intern_shared(&f));
                        }
                    } else {
                        let _ = self.next();
                    }
                    let cmp_op = match self.peek() {
                        Tok::EqEq => { self.next(); Some(true) }
                        Tok::Ne => { self.next(); Some(false) }
                        _ => None,
                    };
                    if let Some(is_eq) = cmp_op {
                        let is_undef_str = matches!(self.peek(), Tok::Str(s) if s == "undefined");
                        let _ = self.next();
                        if let Some(sid) = shared_id {
                            self.emit(Op::LoadSharedInit);
                            self.emit_u16(sid);
                            if is_undef_str == is_eq {
                                self.emit(Op::Not);
                            }
                            return;
                        }
                        self.emit_const(if is_undef_str == !is_eq { 1.0 } else { 0.0 });
                        return;
                    }
                    self.emit_const(1.0);
                    return;
                }
                // `WEMath.mix(a, b, t)`
                if name == "WEMath" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(m) = self.next() {
                        if self.eat(&Tok::LParen) {
                            let mut argc = 0u32;
                            while self.peek() != &Tok::RParen && self.peek() != &Tok::Eof {
                                self.parse_expr();
                                argc += 1;
                                self.eat(&Tok::Comma);
                            }
                            self.eat(&Tok::RParen);
                            if m == "mix" && argc >= 3 {
                                self.emit(Op::MathMix);
                            }
                            return;
                        }
                    }
                    self.emit_const(0.0);
                    return;
                }
                if name == "Math" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(m) = self.next() {
                        if m == "PI" { self.emit_const(std::f32::consts::PI); return; }
                        if m == "E" { self.emit_const(std::f32::consts::E); return; }
                        if self.eat(&Tok::LParen) {
                            let mut argc = 0u32;
                            while self.peek() != &Tok::RParen && self.peek() != &Tok::Eof {
                                self.parse_expr();
                                argc += 1;
                                self.eat(&Tok::Comma);
                            }
                            self.eat(&Tok::RParen);
                            match m.as_str() {
                                "abs" => self.emit(Op::MathAbs),
                                "sin" => self.emit(Op::MathSin),
                                "cos" => self.emit(Op::MathCos),
                                "tan" => self.emit(Op::MathTan),
                                "exp" => self.emit(Op::MathExp),
                                "log" => self.emit(Op::MathLog),
                                "sqrt" => self.emit(Op::MathSqrt),
                                "cbrt" => self.emit(Op::MathCbrt),
                                "atan" => self.emit(Op::MathAtan),
                                "floor" => self.emit(Op::MathFloor),
                                "ceil" => self.emit(Op::MathCeil),
                                "round" => self.emit(Op::MathRound),
                                "random" => self.emit(Op::MathRandom),
                                "sign" => self.emit(Op::MathSign),
                                "atan2" if argc >= 2 => self.emit(Op::MathAtan2),
                                "hypot" if argc >= 2 => self.emit(Op::MathHypot),
                                "mix" if argc >= 3 => self.emit(Op::MathMix),
                                "min" if argc >= 2 => {
                                    for _ in 1..argc { self.emit(Op::MathMin); }
                                }
                                "max" if argc >= 2 => {
                                    for _ in 1..argc { self.emit(Op::MathMax); }
                                }
                                "pow" if argc >= 2 => self.emit(Op::MathPow),
                                _ => {}
                            }
                            return;
                        }
                    }
                    self.emit_const(0.0);
                    return;
                }
                if name == "shared" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(f) = self.next() {
                        let id = self.builder.intern_shared(&f);
                        self.emit(Op::LoadShared);
                        self.emit_u16(id);
                        return;
                    }
                }
                if name == "scriptProperties" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(f) = self.next() {
                        let v = self.props.get(&f).copied().unwrap_or(0.0);
                        self.emit_const(v);
                        return;
                    }
                }
                if name == "engine" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(f) = self.next() {
                        match f.as_str() {
                            "frametime" => { self.emit(Op::LoadFrametime); return; }
                            "runtime" => { self.emit(Op::LoadRuntime); return; }
                            "canvasSize" | "screenResolution" if self.eat(&Tok::Dot) => {
                                if let Tok::Ident(c) = self.next() {
                                    if c == "x" { self.emit(Op::LoadCanvasW); return; }
                                    if c == "y" { self.emit(Op::LoadCanvasH); return; }
                                }
                            }
                            _ => {}
                        }
                    }
                    self.emit_const(0.0);
                    return;
                }
                if name == "input" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(f) = self.next() {
                        if f == "cursorWorldPosition" || f == "cursorScreenPosition" {
                            if self.eat(&Tok::Dot) {
                                if let Tok::Ident(c) = self.next() {
                                    if c == "x" { self.emit(Op::LoadCursorX); return; }
                                    if c == "y" { self.emit(Op::LoadCursorY); return; }
                                }
                            } else {
                                // Used as truthiness check `if (input.cursorWorldPosition)`
                                self.emit_const(1.0);
                                return;
                            }
                        }
                    }
                    self.emit_const(0.0);
                    return;
                }
                if name == "value" {
                    if self.eat(&Tok::Dot) {
                        if let Tok::Ident(c) = self.next() {
                            match c.as_str() {
                                "x" => self.emit(Op::LoadValX),
                                "y" => self.emit(Op::LoadValY),
                                "z" => self.emit(Op::LoadValZ),
                                _ => self.emit_const(0.0),
                            }
                            return;
                        }
                    }
                    self.emit(Op::LoadValX);
                    return;
                }
                // Inline user helper function call (`smoothstep(t)`, `computeForce(...)`)
                if self.peek() == &Tok::LParen && self.inline_depth < 3 {
                    if let Some((params, body)) = self.helpers.get(&name).cloned() {
                        self.next(); // consume `(`
                        let mut arg_slots = Vec::with_capacity(params.len());
                        for p in &params {
                            let slot = self.builder.alloc_local();
                            if self.peek() != &Tok::RParen && self.peek() != &Tok::Eof {
                                self.parse_expr();
                                self.emit(Op::StoreLocal);
                                self.emit_u16(slot);
                                self.eat(&Tok::Comma);
                            }
                            arg_slots.push((p.clone(), slot));
                        }
                        while self.peek() != &Tok::RParen && self.peek() != &Tok::Eof {
                            self.parse_expr();
                            self.emit(Op::Pop);
                            self.eat(&Tok::Comma);
                        }
                        self.eat(&Tok::RParen);

                        let rs = self.builder.alloc_local();
                        let mut saved_params = Vec::with_capacity(arg_slots.len());
                        for (pn, slot) in arg_slots {
                            let prev = self.locals.insert(pn.clone(), slot);
                            saved_params.push((pn, prev));
                        }
                        let mut hp = Parser {
                            toks: &body,
                            pos: 0,
                            code: self.code,
                            builder: self.builder,
                            locals: self.locals,
                            props: self.props,
                            helpers: self.helpers,
                            break_stack: Vec::new(),
                            inline_depth: self.inline_depth + 1,
                            ret_slot: Some(rs),
                            ret_jmps: Vec::new(),
                        };
                        hp.parse_stmts();
                        let rjmps = std::mem::take(&mut hp.ret_jmps);
                        for j in rjmps {
                            hp.patch_jump(j);
                        }
                        for (pn, prev) in saved_params {
                            match prev {
                                Some(old) => { self.locals.insert(pn, old); }
                                None => { self.locals.remove(&pn); }
                            }
                        }
                        self.emit(Op::LoadLocal);
                        self.emit_u16(rs);
                        return;
                    }
                }
                // `thisLayer.origin.x/.y/.z`
                if name == "thisLayer" && self.eat(&Tok::Dot) {
                    if let Tok::Ident(field) = self.next() {
                        if field == "origin" && self.eat(&Tok::Dot) {
                            if let Tok::Ident(c) = self.next() {
                                match c.as_str() {
                                    "x" => self.emit(Op::LoadValX),
                                    "y" => self.emit(Op::LoadValY),
                                    "z" => self.emit(Op::LoadValZ),
                                    _ => self.emit_const(0.0),
                                }
                                return;
                            }
                        }
                    }
                    self.emit_const(0.0);
                    return;
                }
                // Dotted local (e.g. `velocity.x`)
                if self.peek() == &Tok::Dot && matches!(self.peek_at(1), Tok::Ident(_)) {
                    self.next();
                    if let Tok::Ident(field) = self.next() {
                        let slot = self.get_or_alloc_local(&format!("{name}.{field}"));
                        self.emit(Op::LoadLocal);
                        self.emit_u16(slot);
                        return;
                    }
                }
                // Plain local variable
                let slot = self.get_or_alloc_local(&name);
                self.emit(Op::LoadLocal);
                self.emit_u16(slot);
            }
            _ => self.emit_const(0.0),
        }
    }
}
