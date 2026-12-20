//! Thư viện dùng chung cho widget Sky Wallpaper:
//! - `model`: định dạng JSON động (tương thích ngược 100% với 3 skin đồng hồ cũ, mở rộng thêm `measures`, `bar`, `arc`, `hand` động).
//! - `eval`: tính toán biểu thức `Calc`, định dạng giờ `strftime`, CPU/RAM/Uptime và mở rộng mẫu chữ `[Measure]` / `{HH}` theo thời gian thực.
//! - `builtin`: các widget JSON dựng sẵn nhúng trong chương trình (bảng "Có sẵn" của Studio).
//! - `ini`: bộ chuyển đổi tệp `.ini` Rainmeter (hỗ trợ UTF-16/UTF-8, `@Include`, `[Variables]`, `MeterStyle`, tọa độ tương đối `r`/`R`) sang JSON động.

pub mod builtin;
pub mod eval;
pub mod ini;
pub mod model;
pub mod pick;

pub use eval::{Clock, MeasureVal, RuntimeState, SysSample};
pub use ini::{
    census_ini_file, convert_ini_file, convert_ini_str, judge, Census, ConvertResult, ConvertStats, Tier, Verdict,
};
pub use model::{parse_color, Element, Measure, MeasureKind, MemoryMode, Rgba, Skin};
