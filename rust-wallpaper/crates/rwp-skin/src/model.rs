//! Mô hình dữ liệu JSON cho skin widget (chạy động theo thời gian thực, không chứa mã thực thi).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// `#RRGGBB` hoặc `#RRGGBBAA`. Sai định dạng thì trả về màu trắng.
pub fn parse_color(s: &str) -> Rgba {
    let h = s.trim().trim_start_matches('#');
    let byte = |i: usize| -> Option<f32> {
        h.get(i..i + 2)
            .and_then(|x| u8::from_str_radix(x, 16).ok())
            .map(|v| v as f32 / 255.0)
    };
    match (byte(0), byte(2), byte(4)) {
        (Some(r), Some(g), Some(b)) => Rgba { r, g, b, a: byte(6).unwrap_or(1.0) },
        _ => Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
    }
}

fn d_one() -> f32 {
    1.0
}
fn d_white() -> String {
    "#FFFFFF".to_string()
}
fn d_center() -> String {
    "center".to_string()
}
fn d_middle() -> String {
    "middle".to_string()
}
fn d_400() -> i32 {
    400
}
fn d_minute() -> String {
    "minute".to_string()
}
fn d_12() -> u32 {
    12
}
fn d_horizontal() -> String {
    "horizontal".to_string()
}
fn d_360() -> f32 {
    360.0
}
fn d_time_fmt() -> String {
    "%H:%M".to_string()
}
fn d_uptime_fmt() -> String {
    "%4!i!d %3!02i!:%2!02i!:%1!02i!".to_string()
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn is_middle(s: &str) -> bool {
    s == "middle"
}
fn is_horizontal(s: &str) -> bool {
    s == "horizontal"
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMode {
    #[default]
    Percent,
    UsedMb,
    FreeMb,
    TotalMb,
    UsedGb,
    FreeGb,
    TotalGb,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum MeasureKind {
    /// Định dạng thời gian theo kiểu strftime của Rainmeter (`%H`, `%M`, `%S`, `%A`, ...).
    Time {
        #[serde(default = "d_time_fmt")]
        format: String,
    },
    /// Biểu thức toán học động (`+ - * / % ^ () sin cos ...` và tham chiếu `[MeasureKhac]`).
    Calc {
        formula: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
    },
    /// Tải CPU tổng thể (0..100%).
    Cpu,
    /// RAM vật lý.
    Memory {
        #[serde(default, skip_serializing_if = "is_false")]
        invert: bool,
        #[serde(default)]
        mode: MemoryMode,
    },
    /// Thời gian máy đã chạy (Uptime).
    Uptime {
        #[serde(default = "d_uptime_fmt")]
        format: String,
    },
    /// Chuỗi ghép từ các measure khác hoặc chuỗi cố định.
    String {
        text: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Measure {
    pub name: String,
    #[serde(flatten)]
    pub kind: MeasureKind,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Element {
    Rrect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        r: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default = "d_one")]
        sw: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default = "d_one")]
        sw: f32,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default = "d_one")]
        width: f32,
        #[serde(default = "d_white")]
        color: String,
    },
    Text {
        x: f32,
        y: f32,
        size: f32,
        #[serde(default = "d_400")]
        weight: i32,
        #[serde(default = "d_white")]
        color: String,
        #[serde(default = "d_center")]
        align: String,
        #[serde(default = "d_middle", skip_serializing_if = "is_middle")]
        valign: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        italic: bool,
        text: String,
    },
    Hand {
        cx: f32,
        cy: f32,
        len: f32,
        #[serde(default = "d_one")]
        width: f32,
        #[serde(default = "d_white")]
        color: String,
        #[serde(rename = "of", default = "d_minute")]
        unit: String,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tail: f32,
        /// Nếu có: dùng giá trị động (tên measure hoặc biểu thức 0..1) thay vì `of` (`hour`/`minute`/`second`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        /// Góc bắt đầu (độ, 0 = 12 giờ, tăng theo chiều kim đồng hồ).
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        start_deg: f32,
        /// Góc quét toàn thang (mặc định 360 độ).
        #[serde(default = "d_360")]
        sweep_deg: f32,
    },
    Ticks {
        cx: f32,
        cy: f32,
        r1: f32,
        r2: f32,
        #[serde(default = "d_12")]
        count: u32,
        #[serde(default = "d_one")]
        width: f32,
        #[serde(default = "d_white")]
        color: String,
    },
    /// Thanh tiến trình động (tương ứng Meter=Bar trong Rainmeter).
    Bar {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        r: f32,
        /// Tên measure (vd. `MeasureCPU`) hoặc biểu thức trả về 0..1.
        value: String,
        #[serde(default = "d_horizontal", skip_serializing_if = "is_horizontal")]
        orientation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bg: Option<String>,
        #[serde(default = "d_white")]
        fill: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default = "d_one")]
        sw: f32,
    },
    /// Cung tròn động (tương ứng Meter=Roundline trong Rainmeter).
    Arc {
        cx: f32,
        cy: f32,
        r_in: f32,
        r_out: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        start_deg: f32,
        #[serde(default = "d_360")]
        sweep_deg: f32,
        /// Tên measure hoặc biểu thức trả về 0..1 (mặc định "1" = vẽ cả cung).
        #[serde(default = "d_one_str")]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bg: Option<String>,
        #[serde(default = "d_white")]
        fill: String,
    },
}

fn d_one_str() -> String {
    "1".to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Skin {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub w: f32,
    pub h: f32,
    /// Chu kỳ cập nhật (ms). Nếu `None`, tự suy ra từ phần tử/measure (1000ms nếu có giây/CPU/RAM/Uptime, ngược lại 60000ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<Measure>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

impl Skin {
    /// Skin có cần đọc thông số hệ thống (CPU/RAM/Uptime) hay không.
    pub fn uses_sys_stats(&self) -> bool {
        let m_sys = self.measures.iter().any(|m| {
            matches!(m.kind, MeasureKind::Cpu | MeasureKind::Memory { .. } | MeasureKind::Uptime { .. })
        });
        if m_sys {
            return true;
        }
        self.elements.iter().any(|e| match e {
            Element::Text { text, .. } => {
                text.contains("{cpu}") || text.contains("{ram}") || text.contains("{uptime}")
            }
            _ => false,
        })
    }

    /// Skin có hiển thị giây hoặc thông số thay đổi từng giây không.
    pub fn uses_fast_tick(&self) -> bool {
        if self.uses_sys_stats() {
            return true;
        }
        if self.measures.iter().any(|m| match &m.kind {
            MeasureKind::Time { format } => format.contains("%S") || format.contains("%X") || format.contains("%c"),
            MeasureKind::Calc { .. } => true,
            _ => false,
        }) {
            return true;
        }
        self.elements.iter().any(|e| match e {
            Element::Text { text, .. } => text.contains("{ss}"),
            Element::Hand { unit, value, .. } => unit == "second" || value.is_some(),
            Element::Bar { .. } | Element::Arc { .. } => true,
            _ => false,
        })
    }

    /// Chu kỳ cập nhật thực tế (ms). Nếu chỉ hiện giờ/phút: 0 nghĩa là chỉ thức dậy đúng ranh giới phút.
    pub fn effective_interval_ms(&self) -> u32 {
        if let Some(ms) = self.update_ms {
            if self.uses_fast_tick() {
                return ms.clamp(500, 60_000);
            }
            if ms >= 10_000 {
                return 0; // đồng bộ theo ranh giới phút
            }
            return ms.clamp(500, 60_000);
        }
        if self.uses_fast_tick() {
            1000
        } else {
            0
        }
    }
}
