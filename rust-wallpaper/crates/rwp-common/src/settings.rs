//! Cài đặt người dùng, lưu tại `%LOCALAPPDATA%\RustWallpaper\settings.json`.

use crate::paths;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ResolutionPreset {
    P720,
    #[default]
    P1080,
    P1440,
    P2160,
    Custom,
}

impl ResolutionPreset {
    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            ResolutionPreset::P720 => Some((1280, 720)),
            ResolutionPreset::P1080 => Some((1920, 1080)),
            ResolutionPreset::P1440 => Some((2560, 1440)),
            ResolutionPreset::P2160 => Some((3840, 2160)),
            ResolutionPreset::Custom => None,
        }
    }

    /// Nhãn ngắn hiển thị trên giao diện (không kèm codec).
    pub fn label(self) -> &'static str {
        match self {
            ResolutionPreset::P720 => "720p",
            ResolutionPreset::P1080 => "1080p",
            ResolutionPreset::P1440 => "2K",
            ResolutionPreset::P2160 => "4K",
            ResolutionPreset::Custom => "Tùy chọn",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CustomCodec {
    #[default]
    Auto,
    H264,
    Hevc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Tốc độ khung hình phát: 15 / 30 / 60 / 120 / 240.
    pub fps: u32,
    /// Hard Pause khi có cửa sổ khác phủ kín màn hình.
    pub pause_on_fullscreen: bool,
    /// Hard Pause khi có cửa sổ đang phóng to (maximized).
    pub pause_on_maximized: bool,
    /// Hard Pause khi laptop dùng pin.
    pub pause_on_battery: bool,
    /// Khởi động cùng Windows (do Studio ghi HKCU\...\Run).
    pub autostart: bool,
    /// Đường dẫn `.rwp` đang áp dụng; daemon tự nạp lại khi khởi động.
    pub current_wallpaper: Option<String>,
    /// Mức độ phân giải khi chuyển đổi video trong Studio: 720p / 1080p / 2K / 4K / Tùy chọn.
    pub convert_preset: ResolutionPreset,
    /// Chiều rộng tùy chọn (chẵn, 128..=4096) khi `convert_preset == Custom` và không dùng kích thước gốc.
    pub custom_width: u32,
    /// Chiều cao tùy chọn (chẵn, 128..=4096) khi `convert_preset == Custom` và không dùng kích thước gốc.
    pub custom_height: u32,
    /// Ở chế độ Tùy chọn: giữ nguyên kích thước gốc của video nguồn.
    pub custom_native: bool,
    /// Ở chế độ Tùy chọn: Auto (tự chọn H.264/H.265 tối ưu theo độ phân giải), hoặc ép H.264 / H.265.
    pub custom_codec: CustomCodec,
    /// Ngôn ngữ giao diện: mã như `vi`, `en`, `zh`… Rỗng = tự theo ngôn ngữ Windows.
    pub language: String,
    /// Studio tự hỏi GitHub xem có bản mới không.
    pub check_updates: bool,
    /// Phát cùng một hình nền đồng bộ trên tất cả các màn hình.
    pub sync_all_monitors: bool,
    /// Màn hình hiển thị: `-1` = tất cả màn hình (mặc định), `0` = Display 1, `1` = Display 2, ...
    #[serde(default = "default_target_display")]
    pub target_display: i32,
    /// Hướng video: `"auto"` / `"landscape"` / `"rot90"` / `"rot180"` / `"rot270"`.
    #[serde(default = "default_video_orientation")]
    pub video_orientation: String,
    /// Tỷ lệ khung hình video: `"fill"` (cover) / `"fit"` (contain) / `"stretch"`.
    #[serde(default = "default_video_fit")]
    pub video_fit: String,
    /// Hình nền riêng cho từng màn hình (`0` = Display 1, `1` = Display 2, ...). Rỗng = dùng chung `current_wallpaper`.
    #[serde(default)]
    pub display_wallpapers: std::collections::BTreeMap<u32, String>,
    /// Phím tắt chuyển sang hình nền kế tiếp trong thư viện (không cần mở Studio). Rỗng = tắt.
    pub hotkey_next: String,
    /// Phím tắt quay lại hình nền trước đó trong thư viện. Rỗng = tắt.
    pub hotkey_prev: String,
    /// Màu nền và màu chữ của Studio.
    pub bg_color: [u8; 3],
    pub text_color: [u8; 3],
    /// Thư mục Workshop Wallpaper Engine (`...\steamapps\workshop\content\431960`). Rỗng = tự dò.
    pub we_dir: String,
}

fn default_target_display() -> i32 {
    -1
}
fn default_video_orientation() -> String {
    "auto".to_string()
}
fn default_video_fit() -> String {
    "fill".to_string()
}

pub const DEFAULT_BG_COLOR: [u8; 3] = [13, 15, 22];
pub const DEFAULT_TEXT_COLOR: [u8; 3] = [225, 225, 230];

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            fps: 60,
            pause_on_fullscreen: true,
            pause_on_maximized: true,
            pause_on_battery: false,
            autostart: false,
            current_wallpaper: None,
            convert_preset: ResolutionPreset::P1080,
            custom_width: 1920,
            custom_height: 1080,
            custom_native: false,
            custom_codec: CustomCodec::Auto,
            language: String::new(),
            check_updates: true,
            sync_all_monitors: true,
            target_display: -1,
            video_orientation: "auto".to_string(),
            video_fit: "fill".to_string(),
            display_wallpapers: std::collections::BTreeMap::new(),
            hotkey_next: "Ctrl+Alt+Right".to_string(),
            hotkey_prev: "Ctrl+Alt+Left".to_string(),
            bg_color: DEFAULT_BG_COLOR,
            text_color: DEFAULT_TEXT_COLOR,
            we_dir: String::new(),
        }
    }
}

fn norm_dim(v: u32, fallback: u32) -> u32 {
    let v = if v == 0 { fallback } else { v };
    (v.clamp(128, 4096) / 2) * 2
}

/// Làm tròn kích thước xuống bội số của 4 (BC1 nén theo khối 4×4), tối thiểu 128.
pub fn align4(v: u32) -> u32 {
    (v.max(128) / 4) * 4
}

impl AppSettings {
    /// Kích thước đầu ra khi chuyển đổi video theo cài đặt.
    /// `None` = giữ nguyên kích thước gốc của video nguồn (chỉ ở chế độ Tùy chọn).
    pub fn convert_size(&self) -> Option<(u32, u32)> {
        match self.convert_preset {
            ResolutionPreset::Custom if self.custom_native => None,
            ResolutionPreset::Custom => {
                Some((norm_dim(self.custom_width, 1920), norm_dim(self.custom_height, 1080)))
            }
            preset => preset.dimensions(),
        }
    }

    /// Ép giá trị về miền hợp lệ.
    pub fn normalized(mut self) -> Self {
        if !matches!(self.fps, 15 | 30 | 60 | 120 | 240) {
            self.fps = 60;
        }
        if self.target_display < -1 {
            self.target_display = -1;
        }
        if !matches!(self.video_orientation.as_str(), "auto" | "landscape" | "rot90" | "rot180" | "rot270") {
            self.video_orientation = "auto".to_string();
        }
        if !matches!(self.video_fit.as_str(), "fill" | "fit" | "stretch") {
            self.video_fit = "fill".to_string();
        }
        self.custom_width = norm_dim(self.custom_width, 1920);
        self.custom_height = norm_dim(self.custom_height, 1080);
        self
    }

    pub fn load() -> Self {
        Self::load_from(&paths::settings_path())
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .unwrap_or_default()
            .normalized()
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&paths::settings_path())
    }

    /// Ghi nguyên tử (ghi file tạm rồi đổi tên) để tránh hỏng file khi mất điện.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_use_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"fps":30}"#).unwrap();
        assert_eq!(s.fps, 30);
        assert!(s.pause_on_fullscreen);
        assert_eq!(s.current_wallpaper, None);
    }

    #[test]
    fn bad_fps_normalized() {
        let s = AppSettings { fps: 47, custom_width: 1921, custom_height: 10, ..Default::default() }.normalized();
        assert_eq!(s.fps, 60);
        assert_eq!(s.custom_width, 1920);
        assert_eq!(s.custom_height, 128);
    }

    #[test]
    fn convert_size_theo_preset() {
        let mut s = AppSettings::default();
        assert_eq!(s.convert_size(), Some((1920, 1080)));
        for (p, want) in [
            (ResolutionPreset::P720, (1280, 720)),
            (ResolutionPreset::P1080, (1920, 1080)),
            (ResolutionPreset::P1440, (2560, 1440)),
            (ResolutionPreset::P2160, (3840, 2160)),
        ] {
            s.convert_preset = p;
            assert_eq!(s.convert_size(), Some(want), "{}", p.label());
        }
    }

    #[test]
    fn convert_size_tuy_chon() {
        let mut s = AppSettings {
            convert_preset: ResolutionPreset::Custom,
            custom_width: 3001,
            custom_height: 99999,
            custom_native: false,
            ..Default::default()
        };
        // Ép chẵn và nằm trong 128..=4096.
        assert_eq!(s.convert_size(), Some((3000, 4096)));
        s.custom_native = true;
        assert_eq!(s.convert_size(), None);
        // Giữ gốc chỉ có nghĩa ở chế độ Tùy chọn.
        s.convert_preset = ResolutionPreset::P1440;
        assert_eq!(s.convert_size(), Some((2560, 1440)));
    }

    #[test]
    fn align4_lam_tron_xuong_boi_4() {
        assert_eq!(align4(1920), 1920);
        assert_eq!(align4(1922), 1920);
        assert_eq!(align4(2), 128);
        assert_eq!(align4(4096), 4096);
    }

    #[test]
    fn cai_dat_cu_thieu_truong_moi_van_doc_duoc() {
        let s: AppSettings = serde_json::from_str(r#"{"fps":30,"pause_on_battery":true}"#).unwrap();
        assert_eq!(s.convert_preset, ResolutionPreset::P1080);
        assert_eq!(s.custom_codec, CustomCodec::Auto);
        assert!(!s.custom_native);
        assert!(!s.sync_all_monitors);
    }
}
