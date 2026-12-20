//! Bộ đánh giá thời gian thực cho skin JSON:
//! - Định dạng thời gian `strftime` của Rainmeter (`Measure=Time`)
//! - Bộ phân tích & tính toán biểu thức toán học (`Measure=Calc`)
//! - CPU, RAM, Uptime (`SysSample`)
//! - Mở rộng chuỗi động `[MeasureName]` và các biến nhanh `{HH}`, `{mm}`, `{cpu}`, `{ram}`...

use crate::model::{MeasureKind, MemoryMode, Skin};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub day: u32,
    pub month: u32,
    pub year: u32,
    /// 0 = Chủ nhật.
    pub dow: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SysSample {
    /// Phần trăm CPU tổng thể (0.0..=100.0).
    pub cpu_pct: f64,
    /// RAM đang dùng (byte).
    pub mem_used: u64,
    /// Tổng RAM vật lý (byte).
    pub mem_total: u64,
    /// Thời gian máy đã chạy (giây).
    pub uptime_secs: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MeasureVal {
    pub num: f64,
    /// Tỷ lệ chuẩn hóa 0.0..=1.0 (dùng cho Bar, Arc, Hand, và `[Measure:%]`).
    pub pct: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct RuntimeState {
    /// Khóa chữ thường -> giá trị đo hiện tại.
    pub values: HashMap<String, MeasureVal>,
}

const DOW_VI: [&str; 7] = ["Chủ nhật", "Thứ hai", "Thứ ba", "Thứ tư", "Thứ năm", "Thứ sáu", "Thứ bảy"];
const DOWS_VI: [&str; 7] = ["CN", "T2", "T3", "T4", "T5", "T6", "T7"];
const DOW_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DOWS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MON_EN: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const MONS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

impl Clock {
    /// Mở rộng nhanh các biến kiểu `{HH}:{mm}` (giữ tương thích ngược 100% với 3 skin cũ).
    pub fn expand(&self, s: &str) -> String {
        if !s.contains('{') {
            return s.to_string();
        }
        let h12 = if self.hour % 12 == 0 { 12 } else { self.hour % 12 };
        let d = (self.dow % 7) as usize;
        s.replace("{HH}", &format!("{:02}", self.hour))
            .replace("{hh}", &format!("{:02}", h12))
            .replace("{mm}", &format!("{:02}", self.minute))
            .replace("{ss}", &format!("{:02}", self.second))
            .replace("{dd}", &format!("{:02}", self.day))
            .replace("{MM}", &format!("{:02}", self.month))
            .replace("{yyyy}", &format!("{:04}", self.year))
            .replace("{ampm}", if self.hour < 12 { "AM" } else { "PM" })
            .replace("{dows}", DOWS_VI[d])
            .replace("{dow}", DOW_VI[d])
    }
}

/// Định dạng thời gian theo tập con phổ biến của `strftime` (chuẩn Rainmeter `Measure=Time`).
pub fn format_strftime(fmt: &str, clk: &Clock) -> String {
    let h12 = if clk.hour % 12 == 0 { 12 } else { clk.hour % 12 };
    let d = (clk.dow % 7) as usize;
    let m = clk.month.saturating_sub(1).min(11) as usize;
    let mut out = String::with_capacity(fmt.len() + 8);
    let bytes = fmt.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            let mut no_pad = false;
            let mut j = i + 1;
            if bytes[j] == b'#' || bytes[j] == b'-' {
                no_pad = true;
                j += 1;
            }
            if j < bytes.len() {
                match bytes[j] {
                    b'H' => out.push_str(&if no_pad { format!("{}", clk.hour) } else { format!("{:02}", clk.hour) }),
                    b'I' => out.push_str(&if no_pad { format!("{}", h12) } else { format!("{:02}", h12) }),
                    b'M' => out.push_str(&if no_pad { format!("{}", clk.minute) } else { format!("{:02}", clk.minute) }),
                    b'S' => out.push_str(&if no_pad { format!("{}", clk.second) } else { format!("{:02}", clk.second) }),
                    b'p' => out.push_str(if clk.hour < 12 { "AM" } else { "PM" }),
                    b'd' => out.push_str(&if no_pad { format!("{}", clk.day) } else { format!("{:02}", clk.day) }),
                    b'm' => out.push_str(&if no_pad { format!("{}", clk.month) } else { format!("{:02}", clk.month) }),
                    b'Y' => out.push_str(&format!("{:04}", clk.year)),
                    b'y' => out.push_str(&format!("{:02}", clk.year % 100)),
                    b'A' => out.push_str(DOW_EN[d]),
                    b'a' => out.push_str(DOWS_EN[d]),
                    b'B' => out.push_str(MON_EN[m]),
                    b'b' | b'h' => out.push_str(MONS_EN[m]),
                    b'w' => out.push_str(&clk.dow.to_string()),
                    b'X' => out.push_str(&format!("{:02}:{:02}:{:02}", clk.hour, clk.minute, clk.second)),
                    b'x' => out.push_str(&format!("{:02}/{:02}/{:04}", clk.day, clk.month, clk.year)),
                    b'c' => out.push_str(&format!(
                        "{} {:02}/{:02}/{:04} {:02}:{:02}:{:02}",
                        DOWS_EN[d], clk.day, clk.month, clk.year, clk.hour, clk.minute, clk.second
                    )),
                    b'%' => out.push('%'),
                    other => {
                        out.push('%');
                        out.push(other as char);
                    }
                }
                i = j + 1;
                continue;
            }
        }
        // Giữ nguyên UTF-8 đầy đủ (tiếng Việt, ký tự đặc biệt).
        let ch = fmt[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Định dạng Uptime kiểu Rainmeter (`%4!i!` = ngày, `%3!02i!` = giờ, `%2!02i!` = phút, `%1!02i!` = giây).
pub fn format_uptime(fmt: &str, secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    let rem_s = secs % 60;

    let mut out = fmt.to_string();
    for (pat, val) in [
        ("%4!02i!", format!("{days:02}")),
        ("%4!i!", format!("{days}")),
        ("%3!02i!", format!("{hours:02}")),
        ("%3!i!", format!("{hours}")),
        ("%2!02i!", format!("{mins:02}")),
        ("%2!i!", format!("{mins}")),
        ("%1!02i!", format!("{rem_s:02}")),
        ("%1!i!", format!("{rem_s}")),
    ] {
        out = out.replace(pat, &val);
    }
    out
}

/// Ước lượng giá trị số và tỷ lệ 0..1 tự nhiên cho một `Measure=Time` (giúp `Rotator`/`Roundline`/`Bar` chạy động).
fn time_numeric_and_pct(fmt: &str, clk: &Clock) -> (f64, f64) {
    let f = fmt.trim();
    if f == "%S" || f == "%#S" {
        return (clk.second as f64, clk.second as f64 / 60.0);
    }
    if f == "%M" || f == "%#M" {
        return (clk.minute as f64, (clk.minute as f64 + clk.second as f64 / 60.0) / 60.0);
    }
    if f == "%H" || f == "%#H" {
        return (clk.hour as f64, (clk.hour as f64 + clk.minute as f64 / 60.0) / 24.0);
    }
    if f == "%I" || f == "%#I" {
        let h12 = if clk.hour % 12 == 0 { 12 } else { clk.hour % 12 };
        return (h12 as f64, ((clk.hour % 12) as f64 + clk.minute as f64 / 60.0) / 12.0);
    }
    if f == "%d" || f == "%#d" {
        return (clk.day as f64, (clk.day as f64 / 31.0).clamp(0.0, 1.0));
    }
    if f == "%m" || f == "%#m" {
        return (clk.month as f64, (clk.month as f64 / 12.0).clamp(0.0, 1.0));
    }
    if f == "%Y" {
        return (clk.year as f64, 1.0);
    }
    let day_secs = (clk.hour * 3600 + clk.minute * 60 + clk.second) as f64;
    (day_secs, day_secs / 86_400.0)
}

impl RuntimeState {
    pub fn get(&self, name: &str) -> Option<&MeasureVal> {
        self.values.get(&name.trim().to_ascii_lowercase())
    }

    pub fn num(&self, name: &str) -> f64 {
        self.get(name).map(|v| v.num).unwrap_or(0.0)
    }

    pub fn pct(&self, name: &str) -> f64 {
        self.get(name).map(|v| v.pct).unwrap_or(0.0)
    }

    /// Đánh giá toàn bộ `measures` của skin theo thứ tự khai báo (cho phép measure sau đọc giá trị measure trước).
    pub fn evaluate(skin: &Skin, clk: &Clock, sys: &SysSample) -> RuntimeState {
        let mut rt = RuntimeState::default();
        for m in &skin.measures {
            let val = match &m.kind {
                MeasureKind::Time { format } => {
                    let text = format_strftime(format, clk);
                    let (num, pct) = time_numeric_and_pct(format, clk);
                    MeasureVal { num, pct, text }
                }
                MeasureKind::Cpu => {
                    let c = sys.cpu_pct.clamp(0.0, 100.0);
                    MeasureVal { num: c, pct: c / 100.0, text: format!("{:.0}", c) }
                }
                MeasureKind::Memory { invert, mode } => {
                    let total = sys.mem_total.max(1) as f64;
                    let used = sys.mem_used.min(sys.mem_total) as f64;
                    let free = (total - used).max(0.0);
                    let used_pct = (used / total * 100.0).clamp(0.0, 100.0);
                    let pct_val = if *invert { 100.0 - used_pct } else { used_pct };
                    let (num, text) = match mode {
                        MemoryMode::Percent => (pct_val, format!("{:.0}", pct_val)),
                        MemoryMode::UsedMb => {
                            let v = (if *invert { free } else { used }) / (1024.0 * 1024.0);
                            (v, format!("{:.0}", v))
                        }
                        MemoryMode::FreeMb => {
                            let v = free / (1024.0 * 1024.0);
                            (v, format!("{:.0}", v))
                        }
                        MemoryMode::TotalMb => {
                            let v = total / (1024.0 * 1024.0);
                            (v, format!("{:.0}", v))
                        }
                        MemoryMode::UsedGb => {
                            let v = (if *invert { free } else { used }) / (1024.0 * 1024.0 * 1024.0);
                            (v, format!("{:.1}", v))
                        }
                        MemoryMode::FreeGb => {
                            let v = free / (1024.0 * 1024.0 * 1024.0);
                            (v, format!("{:.1}", v))
                        }
                        MemoryMode::TotalGb => {
                            let v = total / (1024.0 * 1024.0 * 1024.0);
                            (v, format!("{:.1}", v))
                        }
                    };
                    MeasureVal { num, pct: (pct_val / 100.0).clamp(0.0, 1.0), text }
                }
                MeasureKind::Uptime { format } => {
                    let text = format_uptime(format, sys.uptime_secs);
                    MeasureVal { num: sys.uptime_secs as f64, pct: 1.0, text }
                }
                MeasureKind::Calc { formula, min, max } => {
                    let num = eval_expr(formula, &rt, clk, sys);
                    let pct = match (min, max) {
                        (Some(lo), Some(hi)) if (*hi - *lo).abs() > 1e-9 => ((num - lo) / (hi - lo)).clamp(0.0, 1.0),
                        (None, Some(hi)) if hi.abs() > 1e-9 => (num / hi).clamp(0.0, 1.0),
                        _ => num.clamp(0.0, 1.0),
                    };
                    let text = if (num - num.round()).abs() < 1e-6 {
                        format!("{}", num.round() as i64)
                    } else {
                        format!("{:.1}", num)
                    };
                    MeasureVal { num, pct, text }
                }
                MeasureKind::String { text } => {
                    let expanded = expand_text(text, clk, sys, &rt);
                    let num = expanded.trim().parse::<f64>().unwrap_or(0.0);
                    MeasureVal { num, pct: (num / 100.0).clamp(0.0, 1.0), text: expanded }
                }
            };
            rt.values.insert(m.name.to_ascii_lowercase(), val);
        }
        rt
    }

    /// Đánh giá giá trị 0.0..=1.0 cho Bar / Arc / Hand động.
    pub fn eval_fraction(&self, expr: &str, clk: &Clock, sys: &SysSample) -> f32 {
        let trimmed = expr.trim();
        let clean = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(trimmed);
        if let Some(m) = self.get(clean) {
            return m.pct.clamp(0.0, 1.0) as f32;
        }
        let v = eval_expr(trimmed, self, clk, sys);
        if !v.is_finite() {
            return 0.0;
        }
        v.clamp(0.0, 1.0) as f32
    }
}

/// Mở rộng mẫu chuỗi chứa `[MeasureName]`, `[MeasureName:%]`, `[MeasureName:1]` và `{HH}`, `{cpu}`, `{ram}`, `{uptime}`.
pub fn expand_text(template: &str, clk: &Clock, sys: &SysSample, rt: &RuntimeState) -> String {
    let mut s = if template.contains('[') {
        let mut out = String::with_capacity(template.len() + 16);
        let mut rest = template;
        while let Some(open) = rest.find('[') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            if let Some(close) = after.find(']') {
                let token = after[..close].trim();
                let (name, fmt) = match token.split_once(':') {
                    Some((n, f)) => (n.trim(), Some(f.trim())),
                    None => (token, None),
                };
                if let Some(val) = rt.get(name) {
                    match fmt {
                        Some("%") => out.push_str(&format!("{:.0}", val.pct * 100.0)),
                        Some(d) if d.chars().all(|c| c.is_ascii_digit()) => {
                            let prec: usize = d.parse().unwrap_or(0).min(6);
                            out.push_str(&format!("{:.*}", prec, val.num));
                        }
                        _ => out.push_str(&val.text),
                    }
                } else {
                    // Giữ nguyên nếu không khớp tên measure nào (ví dụ dấu ngoặc vuông bình thường).
                    out.push('[');
                    out.push_str(token);
                    out.push(']');
                }
                rest = &after[close + 1..];
            } else {
                out.push_str(&rest[open..]);
                rest = "";
                break;
            }
        }
        out.push_str(rest);
        out
    } else {
        template.to_string()
    };

    if s.contains('{') {
        s = clk.expand(&s);
        if s.contains("{cpu}") {
            s = s.replace("{cpu}", &format!("{:.0}", sys.cpu_pct.clamp(0.0, 100.0)));
        }
        if s.contains("{ram}") {
            let pct = if sys.mem_total > 0 {
                (sys.mem_used as f64 / sys.mem_total as f64 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            s = s.replace("{ram}", &format!("{:.0}", pct));
        }
        if s.contains("{uptime}") {
            s = s.replace("{uptime}", &format_uptime("%4!i!d %3!02i!:%2!02i!", sys.uptime_secs));
        }
    }
    s
}

// ------------------------------------------------------------ Bộ tính biểu thức toán học (Calc)

/// Tính giá trị biểu thức số học kiểu Rainmeter (hỗ trợ `+ - * / % ^ () ? : < > = && ||`, hàm toán, `[Measure]`).
pub fn eval_expr(expr: &str, rt: &RuntimeState, clk: &Clock, sys: &SysSample) -> f64 {
    let mut p = ExprParser { src: expr.as_bytes(), pos: 0, rt, clk, sys, strict: false, failed: false, depth: 0 };
    let v = p.parse_ternary();
    if v.is_finite() { v } else { 0.0 }
}

/// Tính biểu thức tĩnh (dùng khi phân tích tọa độ/kích thước lúc chuyển file `.ini`).
pub fn eval_static_expr(expr: &str) -> Option<f64> {
    let t = expr.trim();
    if t.is_empty() {
        return None;
    }
    let rt = RuntimeState::default();
    let clk = Clock::default();
    let sys = SysSample::default();
    let mut p = ExprParser { src: t.as_bytes(), pos: 0, rt: &rt, clk: &clk, sys: &sys, strict: true, failed: false, depth: 0 };
    let v = p.parse_ternary();
    p.skip_ws();
    if p.pos == p.src.len() && v.is_finite() && !p.failed {
        Some(v)
    } else {
        None
    }
}

struct ExprParser<'a> {
    src: &'a [u8],
    pos: usize,
    rt: &'a RuntimeState,
    clk: &'a Clock,
    sys: &'a SysSample,
    /// Chế độ tĩnh (lúc chuyển .ini): tên measure/biến lạ là LỖI, không được ngầm hiểu là 0.
    strict: bool,
    failed: bool,
    /// Độ sâu đệ quy hiện tại; vượt `MAX_DEPTH` thì dừng (chống tràn ngăn xếp với biểu thức lồng quá sâu).
    depth: u32,
}

/// Biểu thức Rainmeter thật hiếm khi lồng quá vài lớp; giới hạn này chặn chuỗi biến tự tham chiếu.
const MAX_DEPTH: u32 = 64;

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.get(self.pos).copied()
    }

    fn eat(&mut self, s: &[u8]) -> bool {
        self.skip_ws();
        if self.src.len() >= self.pos + s.len() && &self.src[self.pos..self.pos + s.len()] == s {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    /// Vào một lớp đệ quy. Trả về `false` (và đánh dấu lỗi, bỏ qua phần còn lại) nếu quá sâu.
    fn enter(&mut self) -> bool {
        if self.depth >= MAX_DEPTH {
            self.failed = true;
            self.pos = self.src.len();
            return false;
        }
        self.depth += 1;
        true
    }

    fn parse_ternary(&mut self) -> f64 {
        if !self.enter() {
            return 0.0;
        }
        let v = self.parse_ternary_inner();
        self.depth -= 1;
        v
    }

    fn parse_ternary_inner(&mut self) -> f64 {
        let cond = self.parse_or();
        if self.eat(b"?") {
            let a = self.parse_ternary();
            if self.eat(b":") {
                let b = self.parse_ternary();
                return if cond != 0.0 { a } else { b };
            }
            return a;
        }
        cond
    }

    fn parse_or(&mut self) -> f64 {
        let mut lhs = self.parse_and();
        while self.eat(b"||") {
            let rhs = self.parse_and();
            lhs = if lhs != 0.0 || rhs != 0.0 { 1.0 } else { 0.0 };
        }
        lhs
    }

    fn parse_and(&mut self) -> f64 {
        let mut lhs = self.parse_cmp();
        while self.eat(b"&&") {
            let rhs = self.parse_cmp();
            lhs = if lhs != 0.0 && rhs != 0.0 { 1.0 } else { 0.0 };
        }
        lhs
    }

    fn parse_cmp(&mut self) -> f64 {
        let mut lhs = self.parse_add();
        loop {
            if self.eat(b"<=") {
                lhs = if lhs <= self.parse_add() { 1.0 } else { 0.0 };
            } else if self.eat(b">=") {
                lhs = if lhs >= self.parse_add() { 1.0 } else { 0.0 };
            } else if self.eat(b"<>") || self.eat(b"!=") {
                lhs = if (lhs - self.parse_add()).abs() > 1e-9 { 1.0 } else { 0.0 };
            } else if self.eat(b"==") || self.eat(b"=") {
                lhs = if (lhs - self.parse_add()).abs() <= 1e-9 { 1.0 } else { 0.0 };
            } else if self.eat(b"<") {
                lhs = if lhs < self.parse_add() { 1.0 } else { 0.0 };
            } else if self.eat(b">") {
                lhs = if lhs > self.parse_add() { 1.0 } else { 0.0 };
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_add(&mut self) -> f64 {
        let mut lhs = self.parse_mul();
        loop {
            if self.eat(b"+") {
                lhs += self.parse_mul();
            } else if self.eat(b"-") {
                lhs -= self.parse_mul();
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_mul(&mut self) -> f64 {
        let mut lhs = self.parse_pow();
        loop {
            if self.eat(b"*") {
                lhs *= self.parse_pow();
            } else if self.eat(b"/") {
                let d = self.parse_pow();
                lhs = if d.abs() < 1e-12 { 0.0 } else { lhs / d };
            } else if self.eat(b"%") {
                let d = self.parse_pow();
                lhs = if d.abs() < 1e-12 { 0.0 } else { lhs % d };
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_pow(&mut self) -> f64 {
        let base = self.parse_unary();
        if self.eat(b"**") || self.eat(b"^") {
            let exp = self.parse_pow();
            base.powf(exp)
        } else {
            base
        }
    }

    fn parse_unary(&mut self) -> f64 {
        if !self.enter() {
            return 0.0;
        }
        let v = self.parse_unary_inner();
        self.depth -= 1;
        v
    }

    fn parse_unary_inner(&mut self) -> f64 {
        if self.eat(b"-") {
            return -self.parse_unary();
        }
        if self.eat(b"+") {
            return self.parse_unary();
        }
        if self.eat(b"!") {
            return if self.parse_unary() == 0.0 { 1.0 } else { 0.0 };
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> f64 {
        let Some(c) = self.peek() else { return 0.0 };
        if c == b'(' {
            self.pos += 1;
            let v = self.parse_ternary();
            let _ = self.eat(b")");
            return v;
        }
        if c == b'[' {
            if self.strict {
                self.failed = true;
            }
            self.pos += 1;
            let start = self.pos;
            while self.pos < self.src.len() && self.src[self.pos] != b']' {
                self.pos += 1;
            }
            let raw = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("").trim();
            if self.pos < self.src.len() && self.src[self.pos] == b']' {
                self.pos += 1;
            }
            if let Some((name, kind)) = raw.split_once(':') {
                if kind.trim() == "%" {
                    return self.rt.pct(name) * 100.0;
                }
                return self.rt.num(name);
            }
            return self.rt.num(raw);
        }
        if c.is_ascii_digit() || c == b'.' {
            let start = self.pos;
            while self.pos < self.src.len() && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'.') {
                self.pos += 1;
            }
            let s = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("0");
            return s.parse::<f64>().unwrap_or(0.0);
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
            {
                self.pos += 1;
            }
            let ident = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("");
            let lower = ident.to_ascii_lowercase();
            if self.eat(b"(") {
                let mut args = Vec::new();
                if !self.eat(b")") {
                    loop {
                        args.push(self.parse_ternary());
                        if !self.eat(b",") {
                            break;
                        }
                    }
                    let _ = self.eat(b")");
                }
                return self.call_fn(&lower, &args);
            }
            if self.strict && lower != "pi" && lower != "e" {
                self.failed = true;
            }
            return match lower.as_str() {
                "pi" => std::f64::consts::PI,
                "e" => std::f64::consts::E,
                "hour" => self.clk.hour as f64,
                "minute" => self.clk.minute as f64,
                "second" => self.clk.second as f64,
                "cpu" => self.sys.cpu_pct,
                "ram" => {
                    if self.sys.mem_total > 0 {
                        self.sys.mem_used as f64 / self.sys.mem_total as f64 * 100.0
                    } else {
                        0.0
                    }
                }
                _ => self.rt.num(ident),
            };
        }
        if self.strict {
            self.failed = true;
        }
        self.pos += 1;
        0.0
    }

    fn call_fn(&self, name: &str, a: &[f64]) -> f64 {
        let x = a.first().copied().unwrap_or(0.0);
        let y = a.get(1).copied().unwrap_or(0.0);
        let z = a.get(2).copied().unwrap_or(0.0);
        match name {
            "abs" => x.abs(),
            "floor" => x.floor(),
            "ceil" => x.ceil(),
            "round" => {
                if a.len() >= 2 {
                    let f = 10_f64.powi(y as i32);
                    (x * f).round() / f
                } else {
                    x.round()
                }
            }
            "trunc" => x.trunc(),
            "frac" => x.fract(),
            "sqrt" => x.max(0.0).sqrt(),
            "sin" => x.sin(),
            "cos" => x.cos(),
            "tan" => x.tan(),
            "asin" => x.clamp(-1.0, 1.0).asin(),
            "acos" => x.clamp(-1.0, 1.0).acos(),
            "atan" => x.atan(),
            "atan2" => x.atan2(y),
            "rad" => x.to_radians(),
            "deg" => x.to_degrees(),
            "ln" => x.max(1e-12).ln(),
            "log" => x.max(1e-12).log10(),
            "exp" => x.exp(),
            "min" => x.min(y),
            "max" => x.max(y),
            "clamp" => x.clamp(y.min(z), y.max(z)),
            "sign" => {
                if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }
            }
            "mod" => {
                if y.abs() < 1e-12 { 0.0 } else { x % y }
            }
            _ => 0.0,
        }
    }
}
