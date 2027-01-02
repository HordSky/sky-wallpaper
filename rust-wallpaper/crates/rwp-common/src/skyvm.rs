//! SkyVM: Ultra-lightweight bytecode format and zero-GC stack VM for Wallpaper Engine
//! SceneScript (JS). Runs reactive cursor-tracking, physics, shared state, and animation
//! scripts in `rwp-player` with < 64 KB RAM overhead (no JS engine, no GC).

use std::io::{Cursor, Read};

pub const SKVM_MAGIC: &[u8; 4] = b"SKVM";
pub const SKVM_VERSION: u32 = 2;
/// Offset in the 4096-byte RWPS header reserved for SkyVM pointer (12 bytes total).
pub const SKVM_HDR_OFF: usize = 4084;

pub const PROP_CONTROLLER: u8 = 0; // Runs for side effects (shared.*, timers)
pub const PROP_ORIGIN: u8 = 1;
pub const PROP_ANGLES: u8 = 2;
pub const PROP_SCALE: u8 = 3;
pub const PROP_ALPHA: u8 = 4;
pub const PROP_VISIBLE: u8 = 5;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Nop = 0,
    PushConst = 1,    // u16 const_idx
    LoadLocal = 2,    // u16 slot
    StoreLocal = 3,   // u16 slot
    LoadShared = 4,   // u16 slot
    StoreShared = 5,  // u16 slot
    LoadValX = 6,
    LoadValY = 7,
    LoadValZ = 8,
    StoreValX = 9,
    StoreValY = 10,
    StoreValZ = 11,
    LoadFrametime = 12,
    LoadRuntime = 13,
    LoadCursorX = 14,
    LoadCursorY = 15,
    LoadCanvasW = 16,
    LoadCanvasH = 17,
    LoadSharedInit = 18, // u16 slot -> 1.0 if written at least once, else 0.0

    Add = 20,
    Sub = 21,
    Mul = 22,
    Div = 23,
    Mod = 24,
    Neg = 25,
    Not = 26,

    Eq = 30,
    Ne = 31,
    Lt = 32,
    Le = 33,
    Gt = 34,
    Ge = 35,
    And = 36,
    Or = 37,

    MathAbs = 40,
    MathSin = 41,
    MathCos = 42,
    MathExp = 43,
    MathSqrt = 44,
    MathFloor = 45,
    MathCeil = 46,
    MathRound = 47,
    MathRandom = 48,
    MathAtan2 = 49,
    MathHypot = 50,
    MathMin = 51,
    MathMax = 52,
    MathPow = 53,
    MathSign = 54,
    MathLog = 55,
    MathTan = 56,
    MathCbrt = 57,
    MathAtan = 58,
    MathMix = 59,

    Jump = 60,        // i32 rel offset from end of instruction
    JumpIfFalse = 61, // i32 rel offset from end of instruction
    Pop = 62,
    Dup = 63,
    Return = 64,
}

impl Op {
    fn from_u8(b: u8) -> Option<Self> {
        Some(match b {
            0 => Self::Nop,
            1 => Self::PushConst,
            2 => Self::LoadLocal,
            3 => Self::StoreLocal,
            4 => Self::LoadShared,
            5 => Self::StoreShared,
            6 => Self::LoadValX,
            7 => Self::LoadValY,
            8 => Self::LoadValZ,
            9 => Self::StoreValX,
            10 => Self::StoreValY,
            11 => Self::StoreValZ,
            12 => Self::LoadFrametime,
            13 => Self::LoadRuntime,
            14 => Self::LoadCursorX,
            15 => Self::LoadCursorY,
            16 => Self::LoadCanvasW,
            17 => Self::LoadCanvasH,
            18 => Self::LoadSharedInit,
            20 => Self::Add,
            21 => Self::Sub,
            22 => Self::Mul,
            23 => Self::Div,
            24 => Self::Mod,
            25 => Self::Neg,
            26 => Self::Not,
            30 => Self::Eq,
            31 => Self::Ne,
            32 => Self::Lt,
            33 => Self::Le,
            34 => Self::Gt,
            35 => Self::Ge,
            36 => Self::And,
            37 => Self::Or,
            40 => Self::MathAbs,
            41 => Self::MathSin,
            42 => Self::MathCos,
            43 => Self::MathExp,
            44 => Self::MathSqrt,
            45 => Self::MathFloor,
            46 => Self::MathCeil,
            47 => Self::MathRound,
            48 => Self::MathRandom,
            49 => Self::MathAtan2,
            50 => Self::MathHypot,
            51 => Self::MathMin,
            52 => Self::MathMax,
            53 => Self::MathPow,
            54 => Self::MathSign,
            55 => Self::MathLog,
            56 => Self::MathTan,
            57 => Self::MathCbrt,
            58 => Self::MathAtan,
            59 => Self::MathMix,
            60 => Self::Jump,
            61 => Self::JumpIfFalse,
            62 => Self::Pop,
            63 => Self::Dup,
            64 => Self::Return,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ScriptEntry {
    /// Target object index in `node_states`, or `u32::MAX` for pure controller scripts.
    pub target_node: u32,
    pub prop: u8,
    pub init_val: [f32; 3],
    pub init_code: Vec<u8>,
    pub update_code: Vec<u8>,
    pub enter_code: Vec<u8>,
    pub leave_code: Vec<u8>,
    pub click_code: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct NodeState {
    pub layer_idx: u32, // u32::MAX if virtual group node (not rendered directly)
    pub parent_idx: u32, // u32::MAX if root
    pub origin: [f32; 3],
    pub base_origin: [f32; 3],
    pub angles_z: f32,
    pub base_angles_z: f32,
    pub scale: [f32; 2],
    pub base_scale: [f32; 2],
    pub alpha: f32,
    pub base_alpha: f32,
    pub visible: bool,
}

#[derive(Debug, Clone)]
pub struct SkyVmProgram {
    pub num_shared: u16,
    pub num_locals: u16,
    pub consts: Vec<f32>,
    pub nodes: Vec<NodeState>,
    pub scripts: Vec<ScriptEntry>,
}

impl SkyVmProgram {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256 + self.consts.len() * 4 + self.scripts.len() * 64);
        out.extend_from_slice(SKVM_MAGIC);
        out.extend_from_slice(&SKVM_VERSION.to_le_bytes());
        out.extend_from_slice(&self.num_shared.to_le_bytes());
        out.extend_from_slice(&self.num_locals.to_le_bytes());
        out.extend_from_slice(&(self.consts.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.scripts.len() as u32).to_le_bytes());
        for &c in &self.consts {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for n in &self.nodes {
            out.extend_from_slice(&n.layer_idx.to_le_bytes());
            out.extend_from_slice(&n.parent_idx.to_le_bytes());
            for v in n.base_origin {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&n.base_angles_z.to_le_bytes());
            for v in n.base_scale {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&n.base_alpha.to_le_bytes());
            out.push(if n.visible { 1 } else { 0 });
        }
        for s in &self.scripts {
            out.extend_from_slice(&s.target_node.to_le_bytes());
            out.push(s.prop);
            for v in s.init_val {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&(s.init_code.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.init_code);
            out.extend_from_slice(&(s.update_code.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.update_code);
            out.extend_from_slice(&(s.enter_code.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.enter_code);
            out.extend_from_slice(&(s.leave_code.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.leave_code);
            out.extend_from_slice(&(s.click_code.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.click_code);
        }
        out
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        if data.len() < 24 || &data[0..4] != SKVM_MAGIC {
            return Err("Invalid SKVM header".into());
        }
        let mut r = Cursor::new(&data[4..]);
        let rd_u32 = |r: &mut Cursor<&[u8]>| -> Result<u32, String> {
            let mut b = [0u8; 4];
            r.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(u32::from_le_bytes(b))
        };
        let rd_u16 = |r: &mut Cursor<&[u8]>| -> Result<u16, String> {
            let mut b = [0u8; 2];
            r.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(u16::from_le_bytes(b))
        };
        let rd_f32 = |r: &mut Cursor<&[u8]>| -> Result<f32, String> {
            Ok(f32::from_bits(rd_u32(r)?))
        };

        let ver = rd_u32(&mut r)?;
        if ver != SKVM_VERSION {
            return Err(format!("Unsupported SKVM version {ver}"));
        }
        let num_shared = rd_u16(&mut r)?;
        let num_locals = rd_u16(&mut r)?;
        let c_cnt = rd_u32(&mut r)? as usize;
        let n_cnt = rd_u32(&mut r)? as usize;
        let s_cnt = rd_u32(&mut r)? as usize;
        if c_cnt > 16384 || n_cnt > 4096 || s_cnt > 4096 {
            return Err("SKVM table out of bounds".into());
        }

        let mut consts = Vec::with_capacity(c_cnt);
        for _ in 0..c_cnt {
            consts.push(rd_f32(&mut r)?);
        }
        let mut nodes = Vec::with_capacity(n_cnt);
        for _ in 0..n_cnt {
            let layer_idx = rd_u32(&mut r)?;
            let parent_idx = rd_u32(&mut r)?;
            let base_origin = [rd_f32(&mut r)?, rd_f32(&mut r)?, rd_f32(&mut r)?];
            let base_angles_z = rd_f32(&mut r)?;
            let base_scale = [rd_f32(&mut r)?, rd_f32(&mut r)?];
            let base_alpha = rd_f32(&mut r)?;
            let mut vb = [0u8; 1];
            r.read_exact(&mut vb).map_err(|e| e.to_string())?;
            nodes.push(NodeState {
                layer_idx,
                parent_idx,
                origin: base_origin,
                base_origin,
                angles_z: base_angles_z,
                base_angles_z,
                scale: base_scale,
                base_scale,
                alpha: base_alpha,
                base_alpha,
                visible: vb[0] != 0,
            });
        }
        let mut scripts = Vec::with_capacity(s_cnt);
        for _ in 0..s_cnt {
            let target_node = rd_u32(&mut r)?;
            let mut pb = [0u8; 1];
            r.read_exact(&mut pb).map_err(|e| e.to_string())?;
            let init_val = [rd_f32(&mut r)?, rd_f32(&mut r)?, rd_f32(&mut r)?];
            let ilen = rd_u32(&mut r)? as usize;
            if ilen > 65536 {
                return Err("SKVM init code too large".into());
            }
            let mut init_code = vec![0u8; ilen];
            r.read_exact(&mut init_code).map_err(|e| e.to_string())?;
            let ulen = rd_u32(&mut r)? as usize;
            if ulen > 65536 {
                return Err("SKVM update code too large".into());
            }
            let mut update_code = vec![0u8; ulen];
            r.read_exact(&mut update_code).map_err(|e| e.to_string())?;
            let elen = rd_u32(&mut r)? as usize;
            if elen > 65536 { return Err("SKVM enter code too large".into()); }
            let mut enter_code = vec![0u8; elen];
            r.read_exact(&mut enter_code).map_err(|e| e.to_string())?;
            let llen = rd_u32(&mut r)? as usize;
            if llen > 65536 { return Err("SKVM leave code too large".into()); }
            let mut leave_code = vec![0u8; llen];
            r.read_exact(&mut leave_code).map_err(|e| e.to_string())?;
            let clen = rd_u32(&mut r)? as usize;
            if clen > 65536 { return Err("SKVM click code too large".into()); }
            let mut click_code = vec![0u8; clen];
            r.read_exact(&mut click_code).map_err(|e| e.to_string())?;
            scripts.push(ScriptEntry {
                target_node,
                prop: pb[0],
                init_val,
                init_code,
                update_code,
                enter_code,
                leave_code,
                click_code,
            });
        }
        Ok(Self {
            num_shared,
            num_locals,
            consts,
            nodes,
            scripts,
        })
    }
}

pub struct SkyVmRuntime {
    pub prog: SkyVmProgram,
    pub shared: Vec<f32>,
    pub shared_init: Vec<bool>,
    pub locals: Vec<f32>,
    pub stack: Vec<f32>,
    pub script_vals: Vec<[f32; 3]>,
    pub script_hover: Vec<bool>,
    pub prev_mouse_down: bool,
    pub rng_state: u64,
    pub runtime_sec: f32,
}

impl SkyVmRuntime {
    pub fn new(prog: SkyVmProgram) -> Self {
        let shared = vec![0.0f32; prog.num_shared as usize];
        let shared_init = vec![false; prog.num_shared as usize];
        let locals = vec![0.0f32; prog.num_locals as usize];
        let script_vals: Vec<[f32; 3]> = prog.scripts.iter().map(|s| s.init_val).collect();
        let script_hover = vec![false; prog.scripts.len()];
        let mut vm = Self {
            prog,
            shared,
            shared_init,
            locals,
            stack: Vec::with_capacity(64),
            script_vals,
            script_hover,
            prev_mouse_down: false,
            rng_state: 0x9E37_79B9_7F4A_7C15,
            runtime_sec: 0.0,
        };
        // Run init bytecode once for every script
        for i in 0..vm.prog.scripts.len() {
            if !vm.prog.scripts[i].init_code.is_empty() {
                let mut val = vm.script_vals[i];
                let code = std::mem::take(&mut vm.prog.scripts[i].init_code);
                vm.exec(&code, &mut val, 1.0 / 60.0, 0.0, 0.0, 1920.0, 1080.0);
                vm.script_vals[i] = val;
                vm.prog.scripts[i].init_code = code;
            }
        }
        vm
    }

    #[inline]
    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        ((x >> 40) as f32) / (1u64 << 24) as f32
    }

    pub fn step(&mut self, dt: f32, cursor_wx: f32, cursor_wy: f32, canvas_w: f32, canvas_h: f32) {
        self.step_with_click(dt, cursor_wx, cursor_wy, false, canvas_w, canvas_h);
    }

    pub fn step_with_click(
        &mut self,
        dt: f32,
        cursor_wx: f32,
        cursor_wy: f32,
        mouse_down: bool,
        canvas_w: f32,
        canvas_h: f32,
    ) {
        let dt = dt.clamp(0.001, 0.05);
        self.runtime_sec += dt;
        // Convert centered cursor coords (-w/2..+w/2) to WE world coords (0..w, 0..h)
        let wx = cursor_wx + canvas_w * 0.5;
        let wy = cursor_wy + canvas_h * 0.5;
        let clicked = mouse_down && !self.prev_mouse_down;
        self.prev_mouse_down = mouse_down;

        let n_scripts = self.prog.scripts.len();
        for i in 0..n_scripts {
            let has_events = !self.prog.scripts[i].enter_code.is_empty()
                || !self.prog.scripts[i].leave_code.is_empty()
                || !self.prog.scripts[i].click_code.is_empty();
            let target = self.prog.scripts[i].target_node;
            if has_events && (target as usize) < self.prog.nodes.len() {
                let (org, _rot, scl, _a, _v) = self.resolve_node(target as usize, canvas_w, canvas_h);
                let hx = (canvas_w * 0.14 * scl[0].abs()).max(180.0);
                let hy = (canvas_h * 0.22 * scl[1].abs()).max(180.0);
                let inside = (cursor_wx - org[0]).abs() <= hx && (cursor_wy - org[1]).abs() <= hy;
                let was_in = self.script_hover[i];
                self.script_hover[i] = inside;
                if inside && !was_in && !self.prog.scripts[i].enter_code.is_empty() {
                    let mut val = self.script_vals[i];
                    let code = std::mem::take(&mut self.prog.scripts[i].enter_code);
                    self.exec(&code, &mut val, dt, wx, wy, canvas_w, canvas_h);
                    self.script_vals[i] = val;
                    self.prog.scripts[i].enter_code = code;
                } else if !inside && was_in && !self.prog.scripts[i].leave_code.is_empty() {
                    let mut val = self.script_vals[i];
                    let code = std::mem::take(&mut self.prog.scripts[i].leave_code);
                    self.exec(&code, &mut val, dt, wx, wy, canvas_w, canvas_h);
                    self.script_vals[i] = val;
                    self.prog.scripts[i].leave_code = code;
                }
                if inside && clicked && !self.prog.scripts[i].click_code.is_empty() {
                    let mut val = self.script_vals[i];
                    let code = std::mem::take(&mut self.prog.scripts[i].click_code);
                    self.exec(&code, &mut val, dt, wx, wy, canvas_w, canvas_h);
                    self.script_vals[i] = val;
                    self.prog.scripts[i].click_code = code;
                }
            }
            let mut val = self.script_vals[i];
            let prop = self.prog.scripts[i].prop;
            if !self.prog.scripts[i].update_code.is_empty() {
                let code = std::mem::take(&mut self.prog.scripts[i].update_code);
                self.exec(&code, &mut val, dt, wx, wy, canvas_w, canvas_h);
                self.prog.scripts[i].update_code = code;
            }
            self.script_vals[i] = val;
            if (target as usize) < self.prog.nodes.len() {
                let node = &mut self.prog.nodes[target as usize];
                match prop {
                    PROP_ORIGIN => {
                        if val[0].is_finite() { node.origin[0] = val[0]; }
                        if val[1].is_finite() { node.origin[1] = val[1]; }
                        if val[2].is_finite() { node.origin[2] = val[2]; }
                    }
                    PROP_ANGLES => {
                        if val[2].is_finite() {
                            node.angles_z = val[2].to_radians();
                        }
                    }
                    PROP_SCALE => {
                        if val[0].is_finite() { node.scale[0] = val[0]; }
                        if val[1].is_finite() { node.scale[1] = val[1]; }
                    }
                    PROP_ALPHA => {
                        if val[0].is_finite() { node.alpha = val[0].clamp(0.0, 1.0); }
                    }
                    PROP_VISIBLE => {
                        node.visible = val[0] > 0.5;
                    }
                    _ => {}
                }
            }
        }
    }

    /// Resolve world origin (centered), rot_z, scale, alpha, visible for a node by walking parents.
    pub fn resolve_node(&self, node_idx: usize, canvas_w: f32, canvas_h: f32) -> ([f32; 2], f32, [f32; 2], f32, bool) {
        let mut ox = 0.0f32;
        let mut oy = 0.0f32;
        let mut rot = 0.0f32;
        let mut sx = 1.0f32;
        let mut sy = 1.0f32;
        let mut alpha = 1.0f32;
        let mut vis = true;
        let mut cur = node_idx;
        let mut depth = 0u32;
        while cur < self.prog.nodes.len() && depth < 16 {
            let n = &self.prog.nodes[cur];
            ox += n.origin[0];
            oy += n.origin[1];
            rot += n.angles_z;
            sx *= n.scale[0];
            sy *= n.scale[1];
            // Only apply the node's own alpha! In Wallpaper Engine, dummy/anchor parents
            // commonly use `alpha: 0.0` while keeping their children fully visible (`alpha: 1.0`).
            if cur == node_idx {
                alpha = n.alpha;
            }
            vis &= n.visible;
            if n.parent_idx == u32::MAX {
                break;
            }
            cur = n.parent_idx as usize;
            depth += 1;
        }
        ([ox - canvas_w * 0.5, oy - canvas_h * 0.5], rot, [sx, sy], alpha, vis)
    }

    fn exec(
        &mut self,
        code: &[u8],
        val: &mut [f32; 3],
        dt: f32,
        wx: f32,
        wy: f32,
        cw: f32,
        ch: f32,
    ) {
        self.stack.clear();
        let mut ip = 0usize;
        let mut steps = 0u32;
        while ip < code.len() && steps < 16384 {
            steps += 1;
            let Some(op) = Op::from_u8(code[ip]) else { break };
            ip += 1;
            match op {
                Op::Nop => {}
                Op::PushConst => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = self.prog.consts.get(idx).copied().unwrap_or(0.0);
                    self.stack.push(v);
                }
                Op::LoadLocal => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = self.locals.get(idx).copied().unwrap_or(0.0);
                    self.stack.push(v);
                }
                Op::StoreLocal => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = self.stack.pop().unwrap_or(0.0);
                    if let Some(slot) = self.locals.get_mut(idx) {
                        *slot = v;
                    }
                }
                Op::LoadShared => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = self.shared.get(idx).copied().unwrap_or(0.0);
                    self.stack.push(v);
                }
                Op::StoreShared => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = self.stack.pop().unwrap_or(0.0);
                    if let Some(slot) = self.shared.get_mut(idx) {
                        *slot = v;
                    }
                    if let Some(flag) = self.shared_init.get_mut(idx) {
                        *flag = true;
                    }
                }
                Op::LoadSharedInit => {
                    if ip + 2 > code.len() { break; }
                    let idx = u16::from_le_bytes([code[ip], code[ip + 1]]) as usize;
                    ip += 2;
                    let v = if self.shared_init.get(idx).copied().unwrap_or(false) { 1.0 } else { 0.0 };
                    self.stack.push(v);
                }
                Op::LoadValX => self.stack.push(val[0]),
                Op::LoadValY => self.stack.push(val[1]),
                Op::LoadValZ => self.stack.push(val[2]),
                Op::StoreValX => val[0] = self.stack.pop().unwrap_or(val[0]),
                Op::StoreValY => val[1] = self.stack.pop().unwrap_or(val[1]),
                Op::StoreValZ => val[2] = self.stack.pop().unwrap_or(val[2]),
                Op::LoadFrametime => self.stack.push(dt),
                Op::LoadRuntime => self.stack.push(self.runtime_sec),
                Op::LoadCursorX => self.stack.push(wx),
                Op::LoadCursorY => self.stack.push(wy),
                Op::LoadCanvasW => self.stack.push(cw),
                Op::LoadCanvasH => self.stack.push(ch),
                Op::Add => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a + b); }
                Op::Sub => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a - b); }
                Op::Mul => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a * b); }
                Op::Div => {
                    let b = self.stack.pop().unwrap_or(1.0);
                    let a = self.stack.pop().unwrap_or(0.0);
                    self.stack.push(if b.abs() < 1e-6 { 0.0 } else { a / b });
                }
                Op::Mod => {
                    let b = self.stack.pop().unwrap_or(1.0);
                    let a = self.stack.pop().unwrap_or(0.0);
                    self.stack.push(if b.abs() < 1e-6 { 0.0 } else { a % b });
                }
                Op::Neg => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(-a); }
                Op::Not => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a == 0.0 { 1.0 } else { 0.0 }); }
                Op::Eq => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if (a - b).abs() < 1e-5 { 1.0 } else { 0.0 }); }
                Op::Ne => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if (a - b).abs() >= 1e-5 { 1.0 } else { 0.0 }); }
                Op::Lt => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a < b { 1.0 } else { 0.0 }); }
                Op::Le => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a <= b { 1.0 } else { 0.0 }); }
                Op::Gt => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a > b { 1.0 } else { 0.0 }); }
                Op::Ge => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a >= b { 1.0 } else { 0.0 }); }
                Op::And => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a != 0.0 && b != 0.0 { 1.0 } else { 0.0 }); }
                Op::Or => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a != 0.0 || b != 0.0 { 1.0 } else { 0.0 }); }
                Op::MathAbs => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.abs()); }
                Op::MathSin => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.sin()); }
                Op::MathCos => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.cos()); }
                Op::MathExp => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.exp()); }
                Op::MathSqrt => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.max(0.0).sqrt()); }
                Op::MathFloor => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.floor()); }
                Op::MathCeil => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.ceil()); }
                Op::MathRound => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.round()); }
                Op::MathRandom => { let r = self.next_rand(); self.stack.push(r); }
                Op::MathAtan2 => { let x = self.stack.pop().unwrap_or(0.0); let y = self.stack.pop().unwrap_or(0.0); self.stack.push(y.atan2(x)); }
                Op::MathHypot => { let y = self.stack.pop().unwrap_or(0.0); let x = self.stack.pop().unwrap_or(0.0); self.stack.push(x.hypot(y)); }
                Op::MathMin => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.min(b)); }
                Op::MathMax => { let b = self.stack.pop().unwrap_or(0.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.max(b)); }
                Op::MathPow => { let b = self.stack.pop().unwrap_or(1.0); let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.powf(b)); }
                Op::MathSign => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(if a > 0.0 { 1.0 } else if a < 0.0 { -1.0 } else { 0.0 }); }
                Op::MathLog => { let a = self.stack.pop().unwrap_or(1.0); self.stack.push(if a > 1e-8 { a.ln() } else { 0.0 }); }
                Op::MathTan => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.tan().clamp(-1e4, 1e4)); }
                Op::MathCbrt => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.cbrt()); }
                Op::MathAtan => { let a = self.stack.pop().unwrap_or(0.0); self.stack.push(a.atan()); }
                Op::MathMix => {
                    let t = self.stack.pop().unwrap_or(0.0);
                    let b = self.stack.pop().unwrap_or(0.0);
                    let a = self.stack.pop().unwrap_or(0.0);
                    self.stack.push(a + (b - a) * t);
                }
                Op::Jump => {
                    if ip + 4 > code.len() { break; }
                    let rel = i32::from_le_bytes([code[ip], code[ip + 1], code[ip + 2], code[ip + 3]]);
                    ip += 4;
                    let next = (ip as i64) + (rel as i64);
                    if next < 0 || next > code.len() as i64 { break; }
                    ip = next as usize;
                }
                Op::JumpIfFalse => {
                    if ip + 4 > code.len() { break; }
                    let rel = i32::from_le_bytes([code[ip], code[ip + 1], code[ip + 2], code[ip + 3]]);
                    ip += 4;
                    let cond = self.stack.pop().unwrap_or(0.0);
                    if cond == 0.0 {
                        let next = (ip as i64) + (rel as i64);
                        if next < 0 || next > code.len() as i64 { break; }
                        ip = next as usize;
                    }
                }
                Op::Pop => { let _ = self.stack.pop(); }
                Op::Dup => { if let Some(&top) = self.stack.last() { self.stack.push(top); } }
                Op::Return => break,
            }
        }
    }
}
