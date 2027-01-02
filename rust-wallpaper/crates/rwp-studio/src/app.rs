//! Giao diện egui: tab Thư viện + tab Cài đặt + thanh trạng thái.

use rwp_common::i18n::{self, tr, trf, Lang};
use crate::online::{self, Sample};
use crate::we_pkg::{self, WeConvertStats, WeItem};
use crate::worker::{self, fmt_bytes};
use eframe::egui::{self, Color32, RichText};
use crate::worker::{ConvMode, Converted, Meta};
use rwp_common::{paths, AppSettings, CustomCodec, PauseReason, PlayerState, ResolutionPreset, StatusInfo};
use rwp_compiler::{optimal_codec_for_size, CompileError, Progress};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    WeImport,
    Samples,
    Profile,
    Settings,
}

struct LibEntry {
    path: PathBuf,
    name: String,
    header: Result<Meta, String>,
    size: u64,
    /// Khóa cache thumbnail (đường dẫn .rwp dạng chuỗi), tính sẵn một lần.
    key: String,
    /// Dòng thông số hiện khi rê chuột lên thẻ, tính sẵn một lần.
    info: String,
}

struct ConvJob {
    input_name: String,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
    done: Arc<AtomicBool>,
    started: Instant,
}

enum UiMsg {
    Update(Option<String>),
    Profile(String, Result<online::Profile, String>),
    Updating(Result<(), String>),
    LoginCode(String),
    LoggedIn(Result<String, String>),
    Samples(Result<Vec<Sample>, String>),
    Stats(online::Stats),
    Liked(String, bool, Result<u64, String>),
    NameSaved(Result<String, String>),
    Downloaded(Result<PathBuf, String>),
    /// Kết quả tải ảnh thu nhỏ của video mẫu (`None` = lỗi mạng).
    Thumb(String, Option<Vec<u8>>),
    Submitted(Result<(), String>),
    Status(Result<StatusInfo, String>),
    Picked(Option<PathBuf>),
    /// Kết quả chuyển đổi và ghi chú (nếu có).
    ConvertDone(Result<Converted, CompileError>, Option<String>),
    Applied(Result<PathBuf, String>),
    Info(Result<String, String>),
    /// Kết quả đặt ảnh màn hình khóa. Chuỗi `Ok` rỗng = người dùng bấm Hủy, không hiện thông báo.
    LockImageSet(Result<String, String>),
    WeDirPicked(Option<PathBuf>),
    WeScanned(Result<Vec<WeItem>, String>),
    WeProgress(String),
    WeConverted(Result<WeConvertStats, String>, bool),
}

pub struct StudioApp {
    logo: Option<egui::TextureHandle>,
    tab: Tab,
    settings: AppSettings,
    lib: Vec<LibEntry>,
    cache_bytes: u64,
    status: Option<Result<StatusInfo, String>>,
    job: Option<ConvJob>,
    notice: Option<(String, bool)>, // (nội dung, là lỗi?)
    confirm_delete_all: bool,
    picking: bool,
    /// Đang chọn ảnh cho màn hình khóa (riêng với `picking`, vì đó là chọn video).
    picking_lock: bool,
    busy: bool,
    /// FPS tối đa của tệp .rwp khi chuyển đổi (15/30/60): thấp hơn = ít tốn ổ cứng hơn.
    convert_fps: u32,
    convert_mode: ConvMode,
    /// Cài đặt đã đổi nhưng chưa ghi ra đĩa (đang kéo chuột trên ô số).
    settings_dirty: bool,
    user: Option<String>,
    login_code: Option<String>,
    /// Hồ sơ đã tải (tên tài khoản, nội dung, ảnh đại diện).
    /// Hồ sơ công khai đã tải trong phiên này, theo id GitHub.
    people: std::collections::HashMap<String, Person>,
    /// Đang xem hồ sơ của ai trong tab Mẫu.
    viewing: Option<String>,
    stats: online::Stats,
    stats_loaded: bool,
    liking: std::collections::HashSet<String>,
    name_draft: Option<String>,
    saving_name: bool,
    logging_in: bool,
    samples: Option<Result<Vec<Sample>, String>>,
    downloading: bool,
    /// Thumbnail thư viện (khóa theo đường dẫn .rwp), có giới hạn LRU.
    thumbs: std::collections::HashMap<String, egui::TextureHandle>,
    /// Thứ tự dùng gần nhất của thumbnail thư viện (cũ nhất ở đầu).
    thumb_order: Vec<String>,
    /// Thumbnail video mẫu online đang giữ trên GPU (khóa theo URL ảnh), tách khỏi cache thư viện.
    online_thumbs: std::collections::HashMap<String, egui::TextureHandle>,
    /// Thứ tự dùng gần nhất của thumbnail mẫu (cũ nhất ở đầu).
    online_thumb_order: Vec<String>,
    /// Bytes ảnh nén của thumbnail mẫu đã tải (~15–25 KB/ảnh) để dựng lại texture khi cuộn lại.
    online_bytes: std::collections::HashMap<String, Vec<u8>>,
    /// URL thumbnail mẫu đang tải.
    online_pending: std::collections::HashSet<String>,
    /// URL thumbnail mẫu tải lỗi (chỉ thử lại khi bấm "Tải lại danh sách").
    online_failed: std::collections::HashSet<String>,
    /// Thứ tự dùng gần nhất của ảnh đại diện (cũ nhất ở đầu).
    avatar_order: Vec<String>,
    /// Ảnh nền cỡ lớn của video đang chọn (chỉ giữ một texture).
    hero_thumb: Option<egui::TextureHandle>,
    hero_for: Option<PathBuf>,
    default_bg: Option<egui::TextureHandle>,
    /// Đang ghi phím tắt cho dòng nào: Some(0) = kế tiếp, Some(1) = trước đó.
    recording_hotkey: Option<u8>,
    /// Ba ô cam kết khi cửa sổ điều khoản đang mở.
    terms: Option<[bool; 3]>,
    submitting: bool,
    /// Video đã chọn để gửi và tên đang gõ.
    submit_draft: Option<(PathBuf, String)>,
    update: Option<String>,
    updating: bool,
    tx: Sender<UiMsg>,
    rx: Receiver<UiMsg>,
    /// Mốc vẽ thêm một khung sau khung đầu để driver nhả buffer tạm (ảnh nền, font...).
    settle_until: Option<Instant>,
    /// Đã vẽ khung dọn dẹp sau khởi động chưa.
    settled: bool,
    /// Danh sách file `.pkg` quét từ thư mục Workshop Wallpaper Engine.
    we_items: Option<Result<Vec<WeItem>, String>>,
    we_thumbs: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    we_scanning: bool,
    we_converting: Option<String>,
    we_progress: String,
    we_status: Option<(String, bool)>,
}

const DEFAULT_BG: &[u8] = include_bytes!("../assets/default_bg.jpg");
// Phông chữ viết tay Great Vibes (giấy phép OFL, xem assets/GreatVibes-OFL.txt).
const SCRIPT_FONT: &[u8] = include_bytes!("../assets/GreatVibes-Regular.ttf");
const NIGHT: Color32 = Color32::from_rgb(17, 18, 24);
const SURFACE: Color32 = Color32::from_rgba_premultiplied(20, 21, 24, 26);
const SKY: Color32 = Color32::from_rgb(225, 225, 230);

const FIELD: Color32 = Color32::from_rgb(8, 8, 9);
const MUTED: Color32 = Color32::from_rgb(158, 158, 164);

/// Giới hạn số thumbnail thư viện giữ trong bộ nhớ đệm (LRU). Mỗi thumbnail là
/// một egui texture; không giới hạn thì thư viện lớn làm RAM dồn liên tục.
const MAX_LIB_THUMBS: usize = 24;
/// Kích thước tối đa của thumbnail thư viện khi nạp lên texture. Ảnh .jpg gốc
/// thường 1600×900 (~5,8 MB RGBA); thu về 640×360 (~0,9 MB) tiết kiệm ~6 lần.
const THUMB_MAX_W: u32 = 640;
const THUMB_MAX_H: u32 = 360;
/// Số thumbnail video mẫu giữ trên GPU (LRU). Ảnh mẫu 320×181 RGBA ≈ 0,23 MB; giữ tối đa
/// chừng này để cuộn lên/xuống vẫn mượt mà RAM không phình theo số video mẫu.
const MAX_ONLINE_THUMBS: usize = 16;
/// Số ảnh đại diện giữ trên GPU (LRU). Bytes ảnh vẫn nhớ trong `people` để dựng lại nhanh.
const MAX_AVATARS: usize = 16;
/// Icon trên thanh tiêu đề chỉ hiện ở 32×32 điểm ảnh: dùng bản thu nhỏ 64×64 của `icon.rgba`
/// (đủ nét cả trên màn hình 2x) thay vì đưa cả ảnh 256×256 lên GPU.
const ICON_UI_W: u32 = 64;
const ICON_UI_H: u32 = 64;

/// Cửa sổ không có viền Windows nên tự bắt kéo cạnh để đổi cỡ.
fn resize_edges(ui: &egui::Ui) {
    use egui::{CursorIcon as C, ResizeDirection as D};
    let r = ui.max_rect();
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else { return };
    if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let (w, e, n, s) = (p.x < r.left() + 5.0, p.x > r.right() - 5.0, p.y < r.top() + 5.0, p.y > r.bottom() - 5.0);
    let (dir, cursor) = match (w, e, n, s) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNwSe),
        (_, true, true, _) => (D::NorthEast, C::ResizeNeSw),
        (true, _, _, true) => (D::SouthWest, C::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, C::ResizeNwSe),
        (true, ..) => (D::West, C::ResizeHorizontal),
        (_, true, ..) => (D::East, C::ResizeHorizontal),
        (_, _, true, _) => (D::North, C::ResizeVertical),
        (_, _, _, true) => (D::South, C::ResizeVertical),
        _ => return,
    };
    ui.ctx().set_cursor_icon(cursor);
    if ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

fn bar() -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 10))
}

/// Khung bọc một nhóm cài đặt.
fn section(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    card(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(4.0);
}

fn size_input(ui: &mut egui::Ui, name: &str, value: &mut u32) {
    ui.label(RichText::new(name).color(MUTED));
    ui.add_sized([120.0, 36.0], egui::DragValue::new(value).range(128..=4096).speed(2.0).suffix(" px"));
}

fn apply_button(label: &str, current: bool) -> egui::Button<'static> {
    let (fg, bg) = if current {
        (Color32::from_rgb(190, 245, 210), Color32::from_rgb(34, 90, 70))
    } else {
        (NIGHT, SKY)
    };
    egui::Button::new(RichText::new(label).color(fg).strong()).fill(bg).min_size(egui::vec2(112.0, 32.0))
}

fn card(active: bool) -> egui::Frame {
    let line = if active { SKY } else { Color32::TRANSPARENT };
    egui::Frame::new().fill(SURFACE).stroke(egui::Stroke::new(if active { 2.0 } else { 1.0 }, line)).corner_radius(14.0).inner_margin(14.0)
}

/// Dòng chào khi thư viện còn trống, theo thứ tự ngôn ngữ của `i18n::ALL`.
fn start_title() -> &'static str {
    [
        "Bắt đầu hành trình của bạn",
        "Start your journey",
        "开启你的旅程",
        "Comienza tu viaje",
        "अपनी यात्रा शुरू करें",
        "ابدأ رحلتك",
        "Commencez votre voyage",
        "Comece sua jornada",
        "Начните своё путешествие",
        "あなたの旅を始めよう",
        "Beginne deine Reise",
        "여정을 시작하세요",
        "Mulai perjalananmu",
        "Yolculuğuna başla",
        "Inizia il tuo viaggio",
    ][i18n::get() as usize]
}

/// Dòng chào chữ lớn ở nửa phải của ảnh, tự xuống dòng và co theo bề ngang cửa sổ.
fn paint_start_title(ui: &egui::Ui, hero: egui::Rect) {
    let area = egui::Rect::from_min_max(egui::pos2(hero.left() + hero.width() * 0.40, hero.top() + 60.0), egui::pos2(hero.right() - 32.0, hero.bottom() - 40.0));
    let mut size = (hero.width() * 0.075).clamp(56.0, 144.0);
    // Phông thường (dùng cho các chữ Great Vibes không có) trông to hơn nên thu lại.
    if matches!(i18n::get(), Lang::Zh | Lang::Hi | Lang::Ar | Lang::Ja | Lang::Ko) {
        size *= 0.65;
    }
    let layout = |size: f32| {
        let font = egui::FontId::new(size, egui::FontFamily::Name("script".into()));
        let mut job = egui::text::LayoutJob::simple(start_title().to_owned(), font, Color32::WHITE, area.width());
        job.halign = egui::Align::Center;
        ui.painter().layout_job(job)
    };
    let mut galley = layout(size);
    while size > 36.0 && (galley.rect.height() > area.height() || galley.rect.width() > area.width()) {
        size *= 0.9;
        galley = layout(size);
    }
    let pos = egui::pos2(area.center().x, area.center().y - galley.rect.height() / 2.0);
    ui.painter().galley_with_override_text_color(pos + egui::vec2(0.0, 3.0), galley.clone(), Color32::from_black_alpha(190));
    ui.painter().galley(pos, galley, Color32::WHITE);
}

// Theo thứ tự ngôn ngữ của `i18n::ALL`.
const NAME_LABEL: [&str; 15] = ["Tên hiển thị", "Display name", "显示名称", "Nombre visible", "प्रदर्शित नाम", "الاسم المعروض", "Nom affiché", "Nome de exibição", "Отображаемое имя", "表示名", "Anzeigename", "표시 이름", "Nama tampilan", "Görünen ad", "Nome visualizzato"];
const SAVE_LABEL: [&str; 15] = ["Lưu", "Save", "保存", "Guardar", "सहेजें", "حفظ", "Enregistrer", "Salvar", "Сохранить", "保存", "Speichern", "저장", "Simpan", "Kaydet", "Salva"];

#[derive(Default)]
struct Person {
    data: Option<Result<online::Profile, String>>,
    texture: Option<egui::TextureHandle>,
    /// Ảnh đại diện rỗng/hỏng: không thử giải mã lại mỗi khung hình.
    no_avatar: bool,
}

/// Ảnh đại diện chỉ hiện tối đa 72×72 điểm ảnh (đủ nét trên màn hình 2x); GitHub có thể trả
/// ảnh 420×420 (~0,7 MB RGBA) nên thu nhỏ trước khi đưa lên GPU.
const AVATAR_MAX: u32 = 160;

fn load_avatar(ctx: &egui::Context, login: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > AVATAR_MAX || img.height() > AVATAR_MAX {
        img.thumbnail(AVATAR_MAX, AVATAR_MAX)
    } else {
        img
    };
    let img = img.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(format!("avatar:{login}"), egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR))
}

/// Đưa `key` về cuối hàng LRU (mới dùng nhất); chưa có trong hàng thì thêm vào cuối.
fn touch_order(order: &mut Vec<String>, key: &str) {
    if let Some(pos) = order.iter().position(|k| k == key) {
        let k = order.remove(pos);
        order.push(k);
    } else {
        order.push(key.to_owned());
    }
}

fn paint_avatar(ui: &egui::Ui, r: egui::Rect, texture: Option<&egui::TextureHandle>, login: &str) {
    match texture {
        Some(t) => egui::Image::new(t).corner_radius(r.width() / 2.0).paint_at(ui, r),
        None => {
            ui.painter().circle_filled(r.center(), r.width() / 2.0, Color32::from_white_alpha(28));
            let first: String = login.chars().take(1).flat_map(char::to_uppercase).collect();
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, first, egui::FontId::proportional(r.width() * 0.45), Color32::WHITE);
        }
    }
}

/// Nạp phông Windows với đầy đủ dự phòng để không bao giờ bị lỗi ô vuông (tofu) ở mọi ngôn ngữ
/// và mọi tên hình nền (Việt, Tây Ban Nha, Trung, Nhật, Hàn, Hindi, Ả Rập, Cyrillic...).
/// Chỉ chạy trong Studio (egui), không ảnh hưởng RAM của rwp-player.exe (< 5 MB).
pub(crate) fn setup_fonts(ctx: &egui::Context, lang: Lang) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut wanted: Vec<(&str, Vec<&str>)> =
        vec![("segoeui", vec!["segoeui.ttf"]), ("seguisym", vec!["seguisym.ttf"])];
    // Ưu tiên phông đúng ngôn ngữ hiện tại lên trước, nhưng luôn nạp các phông dự phòng CJK/KR/Indic
    // để tên hình nền Workshop (nhật/trung/hàn...) không bao giờ bị lỗi font khi dùng tiếng Anh/Việt/TBN.
    if lang == Lang::Ja {
        wanted.push(("ja", vec!["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"]));
        wanted.push(("cjk", vec!["msyh.ttc", "msyh.ttf", "simsun.ttc"]));
    } else {
        wanted.push(("cjk", vec!["msyh.ttc", "msyh.ttf", "simsun.ttc"]));
        wanted.push(("ja", vec!["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"]));
    }
    wanted.push(("ko", vec!["malgun.ttf", "gulim.ttc"]));
    wanted.push(("indic", vec!["Nirmala.ttf", "Nirmala.ttc", "NirmalaUI.ttf"]));
    wanted.push(("tahoma", vec!["tahoma.ttf", "arial.ttf"]));
    for (key, files) in wanted {
        let found = files.iter().find_map(|f| std::fs::read(PathBuf::from(&windir).join("Fonts").join(f)).ok());
        let Some(bytes) = found else { continue };
        fonts.font_data.insert(key.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let list = fonts.families.entry(fam).or_default();
            if key == "segoeui" {
                list.insert(0, key.to_owned());
            } else {
                list.push(key.to_owned());
            }
        }
    }
    // Họ phông "script": Great Vibes trước, chữ nào nó không có (Việt có dấu, Hán, Hàn, Hindi…) thì lấy phông thường.
    fonts.font_data.insert("script".to_owned(), Arc::new(egui::FontData::from_static(SCRIPT_FONT)));
    let mut script = vec!["script".to_owned()];
    script.extend(fonts.families.get(&egui::FontFamily::Proportional).into_iter().flatten().cloned());
    fonts.families.insert(egui::FontFamily::Name("script".into()), script);
    ctx.set_fonts(fonts);
}

/// Tên phím trong chuỗi phím tắt (khớp với `rwp_common::hotkey::key_code`).
fn hotkey_key_name(k: egui::Key) -> Option<&'static str> {
    use egui::Key as K;
    Some(match k {
        K::ArrowLeft => "Left",
        K::ArrowRight => "Right",
        K::ArrowUp => "Up",
        K::ArrowDown => "Down",
        K::Space => "Space",
        K::Enter => "Enter",
        K::Tab => "Tab",
        K::Home => "Home",
        K::End => "End",
        K::PageUp => "PageUp",
        K::PageDown => "PageDown",
        K::Insert => "Insert",
        K::Delete => "Delete",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        K::A => "A",
        K::B => "B",
        K::C => "C",
        K::D => "D",
        K::E => "E",
        K::F => "F",
        K::G => "G",
        K::H => "H",
        K::I => "I",
        K::J => "J",
        K::K => "K",
        K::L => "L",
        K::M => "M",
        K::N => "N",
        K::O => "O",
        K::P => "P",
        K::Q => "Q",
        K::R => "R",
        K::S => "S",
        K::T => "T",
        K::U => "U",
        K::V => "V",
        K::W => "W",
        K::X => "X",
        K::Y => "Y",
        K::Z => "Z",
        K::Num0 => "0",
        K::Num1 => "1",
        K::Num2 => "2",
        K::Num3 => "3",
        K::Num4 => "4",
        K::Num5 => "5",
        K::Num6 => "6",
        K::Num7 => "7",
        K::Num8 => "8",
        K::Num9 => "9",
        _ => return None,
    })
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(windows)]
        let _ = window_vibrancy::apply_acrylic(cc, Some((14, 16, 24, 120)));
        let lang = i18n::resolve(&AppSettings::load().language);
        i18n::set(lang);
        setup_fonts(&cc.egui_ctx, lang);
        let mut v = egui::Visuals::dark();
        v.panel_fill = NIGHT;
        v.window_fill = Color32::from_rgba_premultiplied(26, 29, 42, 240);
        v.selection.bg_fill = Color32::from_rgb(70, 70, 76);
        v.selection.stroke.color = Color32::WHITE;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.corner_radius = 16.0.into();
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgba_premultiplied(26, 26, 28, 30);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgba_premultiplied(52, 52, 56, 60);
        v.extreme_bg_color = FIELD;
        v.widgets.inactive.bg_fill = FIELD;
        v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, SKY);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.5, SKY);
        v.window_corner_radius = 14.0.into();
        v.menu_corner_radius = 10.0.into();
        v.widgets.noninteractive.corner_radius = 16.0.into();
        v.widgets.open.corner_radius = 16.0.into();
        cc.egui_ctx.set_visuals(v);
        cc.egui_ctx.all_styles_mut(|s| {
            s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
            s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
            s.spacing.interact_size.y = 30.0;
            s.spacing.button_padding = egui::vec2(14.0, 7.0);
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        });

        let (tx, rx) = channel();
        let mut settings = AppSettings::load();
        settings.autostart = crate::sys::autostart_enabled();

        worker::cleanup_partials();

        // Luồng thăm dò trạng thái daemon (và khởi chạy ngầm nếu chưa chạy). Chỉ báo vẽ lại khi
        // trạng thái thực sự đổi, để lúc rảnh Studio không tốn CPU/GPU vẽ lại mỗi giây.
        {
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                if let Err(e) = worker::ensure_player() {
                    let _ = tx.send(UiMsg::Info(Err(e)));
                }
                let mut last: Option<Result<StatusInfo, String>> = None;
                loop {
                    let r = worker::get_status().map_err(|e| e.to_string());
                    if last.as_ref() != Some(&r) {
                        if tx.send(UiMsg::Status(r.clone())).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                        last = Some(r);
                    }
                    std::thread::sleep(Duration::from_millis(1000));
                }
            });
        }

        if settings.check_updates {
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(UiMsg::Update(online::check_update()));
                ctx.request_repaint();
            });
        }

        let mut app = StudioApp {
            user: online::saved_user(),
            login_code: None,
            people: Default::default(),
            viewing: None,
            stats: Default::default(),
            stats_loaded: false,
            liking: Default::default(),
            name_draft: None,
            saving_name: false,
            logging_in: false,
            samples: None,
            downloading: false,
            thumbs: Default::default(),
            thumb_order: Vec::new(),
            online_thumbs: Default::default(),
            online_thumb_order: Vec::new(),
            online_bytes: Default::default(),
            online_pending: Default::default(),
            online_failed: Default::default(),
            avatar_order: Vec::new(),
            hero_thumb: None,
            hero_for: None,
            default_bg: None,
            recording_hotkey: None,
            terms: None,
            submitting: false,
            submit_draft: None,
            update: None,
            updating: false,
            logo: None,
            tab: Tab::Library,
            settings,
            lib: Vec::new(),
            cache_bytes: 0,
            status: None,
            job: None,
            notice: None,
            confirm_delete_all: false,
            picking: false,
            picking_lock: false,
            busy: false,
            convert_fps: 60,
            convert_mode: ConvMode::Gpu,
            settings_dirty: false,
            tx,
            rx,
            settle_until: None,
            settled: false,
            we_items: None,
            we_thumbs: Default::default(),
            we_scanning: false,
            we_converting: None,
            we_progress: String::new(),
            we_status: None,
        };
        app.refresh_library();
        app
    }

    fn refresh_library(&mut self) {
        self.lib = paths::list_rwp_files()
            .into_iter()
            .map(|p| {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let header = worker::read_meta(&p);
                let key = p.to_string_lossy().into_owned();
                let info = match &header {
                    Ok(h) if h.codec == "RWPS" || h.codec == "RWPS3D" => {
                        let kind = if h.codec == "RWPS3D" { "RWPS 3D Scene" } else { "RWPS Scene" };
                        if h.codec == "RWPS3D" {
                            format!("{}×{} · {} · {}", h.width, h.height, kind, fmt_bytes(size))
                        } else {
                            format!("{}×{} · {} · {:.0} layer · {}", h.width, h.height, kind, h.fps, fmt_bytes(size))
                        }
                    }
                    Ok(h) => format!("{}×{} · {} · {:.0} FPS · {:.1}s · {}", h.width, h.height, h.codec, h.fps, h.duration, fmt_bytes(size)),
                    Err(err) => err.clone(),
                };
                LibEntry { name: worker::file_label(&p), path: p, header, size, key, info }
            })
            .collect();
        self.cache_bytes = self.lib.iter().map(|e| e.size).sum();
        // Trong lúc đang chuyển đổi, cộng thêm file .part để thấy dung lượng tăng.
        if let Some(job) = &self.job {
            if let Some(p) = job.progress.lock().ok().and_then(|g| *g) {
                self.cache_bytes += p.bytes_written;
            }
        }
    }

    fn change_language(&mut self, lang: Lang, ctx: &egui::Context) {
        i18n::set(lang);
        self.settings.language = lang.code().to_string();
        setup_fonts(ctx, lang);
        ctx.request_repaint();
    }

    fn set_notice(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some((text.into(), error));
    }

    // ------------------------------------------------------------ thao tác nền

    fn pick_file(&mut self, ctx: &egui::Context) {
        self.picking = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let f = rfd::FileDialog::new()
                .set_title(tr("Chọn video để làm hình nền"))
                .add_filter("Video (MP4, MOV, MKV, WMV...)", &["mp4", "m4v", "mov", "mkv", "wmv", "avi", "webm"])
                .pick_file();
            let _ = tx.send(UiMsg::Picked(f));
            ctx.request_repaint();
        });
    }

    /// Chọn một ảnh và đặt làm hình nền màn hình khóa (ảnh tĩnh, API chính thức của Windows).
    fn pick_lock_image(&mut self, ctx: &egui::Context) {
        self.picking_lock = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let f = rfd::FileDialog::new()
                .set_title(tr("Chọn ảnh làm màn hình khóa"))
                .add_filter(tr("Ảnh (PNG, JPG)"), &["png", "jpg", "jpeg"])
                .pick_file();
            // Chuỗi rỗng = người dùng bấm Hủy, không coi là lỗi, không hiện thông báo.
            let r = f.map(|p| crate::sys::set_lock_screen_image(&p)).unwrap_or_else(|| Ok(String::new()));
            let _ = tx.send(UiMsg::LockImageSet(r));
            ctx.request_repaint();
        });
    }

    fn start_convert(&mut self, input: PathBuf, ctx: &egui::Context) {
        let output = worker::output_path_for(&input);
        let cancel = Arc::new(AtomicBool::new(false));
        let progress: Arc<Mutex<Option<Progress>>> = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        self.job = Some(ConvJob {
            input_name: input.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            cancel: cancel.clone(),
            progress: progress.clone(),
            done: done.clone(),
            started: Instant::now(),
        });
        self.notice = None;

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let (mode, max_fps) = (self.convert_mode, self.convert_fps);
        let settings = self.settings.clone().normalized();
        std::thread::spawn(move || {
            let ctx2 = ctx.clone();
            let (res, note) = worker::convert(&input, &output, mode, &settings, max_fps, &cancel, move |p| {
                if let Ok(mut g) = progress.lock() {
                    *g = Some(p);
                }
                ctx2.request_repaint();
            });
            if res.is_ok() {
                online::save_thumb(&input, &output);
                ctx.request_repaint();
            }
            done.store(true, Ordering::SeqCst);
            let _ = tx.send(UiMsg::ConvertDone(res, note));
            ctx.request_repaint();
        });
    }

    fn apply(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.busy = true;
        let path_str = path.to_string_lossy().into_owned();
        if self.settings.target_display >= 0 {
            let mon_count = crate::sys::list_monitors().len().max(1);
            if let Some(prev) = self.settings.current_wallpaper.clone() {
                for i in 0..mon_count {
                    self.settings
                        .display_wallpapers
                        .entry(i as u32)
                        .or_insert_with(|| prev.clone());
                }
            }
            self.settings
                .display_wallpapers
                .insert(self.settings.target_display as u32, path_str.clone());
            self.settings.sync_all_monitors = false;
            if self.settings.current_wallpaper.is_none() {
                self.settings.current_wallpaper = Some(path_str);
            }
        } else {
            self.settings.display_wallpapers.clear();
            self.settings.current_wallpaper = Some(path_str);
            self.settings.sync_all_monitors = true;
        }
        let _ = self.settings.save();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        let per_display = !settings.display_wallpapers.is_empty();
        std::thread::spawn(move || {
            let r = if per_display {
                worker::push_settings(&settings)
                    .and_then(|_| {
                        let main_wp = settings
                            .display_wallpapers
                            .get(&0)
                            .cloned()
                            .or_else(|| settings.current_wallpaper.clone())
                            .unwrap_or_else(|| path.to_string_lossy().into_owned());
                        let _ = worker::send(&rwp_common::ipc::IpcCommand::LoadWallpaper { path: main_wp });
                        Ok(path)
                    })
            } else {
                worker::apply_wallpaper(&path, &settings).map(|_| path)
            };
            let _ = tx.send(UiMsg::Applied(r));
            ctx.request_repaint();
        });
    }

    /// "Bỏ áp dụng": dừng hình nền đang chạy và quên nó, để áp dụng lại được cùng video đó.
    fn unapply(&mut self, ctx: &egui::Context) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = worker::unapply_wallpaper(&settings);
            let _ = tx.send(UiMsg::Info(r));
            ctx.request_repaint();
        });
    }

    /// Thoát rwp-player đang chạy (bản khác/bản cũ) rồi chạy bản nằm cạnh Studio này.
    fn restart_player(&mut self, ctx: &egui::Context) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = worker::restart_player().map(|_| tr("Đã chạy lại rwp-player bản nằm cạnh Studio này."));
            let _ = tx.send(UiMsg::Info(r));
            ctx.request_repaint();
        });
    }

    fn delete_one(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = worker::delete_one(&path, &settings);
            let _ = tx.send(UiMsg::Info(r));
            ctx.request_repaint();
        });
    }

    fn delete_all(&mut self, ctx: &egui::Context) {
        for e in &self.lib {
            let _ = std::fs::remove_file(e.path.with_extension("jpg"));
        }
        // Bỏ hết texture thumbnail thư viện; TextureHandle::drop tự giải phóng texture trên GPU.
        // Thumbnail video mẫu online (online_thumbs) không bị xóa theo.
        self.thumbs.clear();
        self.thumb_order.clear();
        self.hero_thumb = None;
        self.hero_for = None;
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = worker::delete_all(&settings);
            let _ = tx.send(UiMsg::Info(r));
            ctx.request_repaint();
        });
    }

    /// Lưu settings.json + ghi/xóa khóa Run + báo cho daemon.
    fn commit_settings(&mut self, autostart_changed: bool, ctx: &egui::Context) {
        self.settings = self.settings.clone().normalized();
        // Hình nền có thể vừa được đổi bằng phím tắt (rwp-player ghi file): dùng bản trên đĩa.
        self.settings.current_wallpaper = AppSettings::load().current_wallpaper;
        if let Err(e) = self.settings.save() {
            self.set_notice(trf("Không lưu được cài đặt: {0}", &[e.to_string()]), true);
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            if autostart_changed {
                if let Err(e) = crate::sys::set_autostart(settings.autostart) {
                    let _ = tx.send(UiMsg::Info(Err(e)));
                }
            }
            if let Err(e) = worker::push_settings(&settings) {
                let _ = tx.send(UiMsg::Info(Err(e)));
            }
            ctx.request_repaint();
        });
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::Status(s) => self.status = Some(s),
                UiMsg::Update(v) => self.update = v,
                UiMsg::Profile(login, r) => {
                    let (texture, no_avatar) = match &r {
                        Ok(p) => match load_avatar(&ctx, &login, &p.avatar) {
                            Some(t) => (Some(t), false),
                            None => (None, true),
                        },
                        Err(_) => (None, false),
                    };
                    let has_texture = texture.is_some();
                    self.people.insert(login.clone(), Person { data: Some(r), texture, no_avatar });
                    if has_texture {
                        touch_order(&mut self.avatar_order, &login);
                    } else {
                        self.avatar_order.retain(|k| k != &login);
                    }
                }
                UiMsg::Updating(Ok(())) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                UiMsg::Updating(Err(e)) => {
                    self.updating = false;
                    self.set_notice(trf("Không cập nhật được: {0}", &[e]), true);
                }
                UiMsg::LoginCode(code) => {
                    ctx.copy_text(code.clone());
                    crate::sys::open_url("https://github.com/login/device");
                    self.login_code = Some(code);
                }
                UiMsg::LoggedIn(r) => {
                    self.logging_in = false;
                    self.login_code = None;
                    match r {
                        Ok(name) => {
                            self.people.remove(&name); // tải lại hồ sơ bằng token vừa có
                            self.avatar_order.retain(|k| k != &name);
                            self.user = Some(name);
                            self.samples = None; // tải lại để biết đã tim video nào
                            self.stats_loaded = false;
                            if matches!(self.notice, Some((_, true))) {
                                self.notice = None;
                            }
                        }
                        Err(e) => self.set_notice(e, true),
                    }
                }
                UiMsg::Samples(r) => {
                    // Chỉ tải ảnh của những thẻ đang nằm gần vùng nhìn thấy (xem `ui_samples`),
                    // không tải/giải mã cả danh sách mẫu ngay khi mở tab.
                    self.samples = Some(r);
                }
                UiMsg::Thumb(url, bytes) => {
                    self.online_pending.remove(&url);
                    match bytes {
                        // Giữ bytes nén (nhỏ) và chỉ dựng texture khi thẻ thật sự hiện ra.
                        Some(b) => {
                            self.online_bytes.insert(url, b);
                        }
                        None => {
                            self.online_failed.insert(url);
                        }
                    }
                }
                UiMsg::Stats(mut stats) => {
                    if let Some(user) = &self.user {
                        if stats.known {
                            online::save_likes(user, &stats.mine);
                        } else {
                            stats.mine.extend(online::load_likes(user));
                        }
                    }
                    // Tim đang gửi dở thì giữ nguyên, không để số liệu cũ ghi đè.
                    for id in &self.liking {
                        if self.stats.mine.contains(id) {
                            stats.mine.insert(id.clone());
                        } else {
                            stats.mine.remove(id);
                        }
                        if let Some(n) = self.stats.likes.get(id) {
                            stats.likes.insert(id.clone(), *n);
                        }
                    }
                    self.stats = stats;
                    self.sort_samples();
                }
                UiMsg::Liked(id, on, r) => {
                    self.liking.remove(&id);
                    match r {
                        Ok(n) => {
                            self.stats.likes.insert(id, n);
                            if let Some(user) = &self.user {
                                online::save_likes(user, &self.stats.mine);
                            }
                        }
                        Err(e) => {
                            self.apply_like(&id, !on); // hoàn lại
                            self.account_error(e);
                        }
                    }
                }
                UiMsg::NameSaved(r) => {
                    self.saving_name = false;
                    match r {
                        Ok(name) => {
                            if let Some(login) = self.user.clone() {
                                if name.is_empty() {
                                    self.stats.names.remove(&login);
                                } else {
                                    self.stats.names.insert(login, name);
                                }
                            }
                            self.name_draft = None;
                        }
                        Err(e) => self.account_error(e),
                    }
                }
                UiMsg::Submitted(r) => {
                    self.submitting = false;
                    match r {
                        Ok(()) => self.set_notice(tr("Đã gửi. Video đang chờ duyệt."), false),
                        Err(e) => {
                            if e.contains("Cần đăng nhập GitHub lại") {
                                online::logout();
                            }
                            if !online::has_token() {
                                self.user = None;
                            }
                            self.set_notice(e, true);
                        }
                    }
                }
                UiMsg::Downloaded(r) => {
                    self.downloading = false;
                    match r {
                        Ok(video) if self.job.is_none() => {
                            self.tab = Tab::Library;
                            self.start_convert(video, ctx);
                        }
                        Ok(_) => {}
                        Err(e) => self.set_notice(e, true),
                    }
                }
                UiMsg::Picked(f) => {
                    self.picking = false;
                    if let Some(p) = f {
                        self.start_convert(p, ctx);
                    }
                }
                UiMsg::WeDirPicked(dir) => {
                    if let Some(d) = dir {
                        self.settings.we_dir = d.to_string_lossy().into_owned();
                        let _ = self.settings.save();
                        self.scan_we_folder(ctx);
                    }
                }
                UiMsg::WeScanned(res) => {
                    self.we_scanning = false;
                    self.we_items = Some(res);
                }
                UiMsg::WeProgress(txt) => {
                    self.we_progress = txt;
                }
                UiMsg::WeConverted(res, apply_now) => {
                    self.we_converting = None;
                    self.we_progress.clear();
                    match res {
                        Ok(stats) => {
                            let msg = if stats.is_video {
                                trf(
                                    "Đã chuyển video MP4 nhúng sang .rwp GPU · {0} (từ {1} gốc)",
                                    &[fmt_bytes(stats.output_bytes), fmt_bytes(stats.original_vram_bytes)],
                                )
                            } else {
                                let ratio = if stats.rwps_vram_bytes > 0 {
                                    stats.original_vram_bytes as f64 / stats.rwps_vram_bytes as f64
                                } else {
                                    1.0
                                };
                                trf(
                                    "Đã chuyển {0} layer ({1} tex duy nhất, {2} emitter GPU) · VRAM {3} MB → {4} MB ({5}×) · File {6}",
                                    &[
                                        stats.layers.to_string(),
                                        stats.unique_textures.to_string(),
                                        stats.emitters.to_string(),
                                        format!("{:.1}", stats.original_vram_bytes as f64 / (1024.0 * 1024.0)),
                                        format!("{:.1}", stats.rwps_vram_bytes as f64 / (1024.0 * 1024.0)),
                                        format!("{ratio:.1}"),
                                        fmt_bytes(stats.output_bytes),
                                    ],
                                )
                            };
                            self.we_status = Some((msg.clone(), false));
                            self.set_notice(msg, false);
                            self.refresh_library();
                            if apply_now {
                                self.apply(stats.output_path, ctx);
                            }
                            self.scan_we_folder(ctx);
                        }
                        Err(e) => {
                            self.we_status = Some((e.clone(), true));
                            self.set_notice(e, true);
                        }
                    }
                }
                UiMsg::ConvertDone(res, note) => {
                    self.job = None;
                    match res {
                        Ok(s) => {
                            let mut text = trf(
                                "Đã chuyển đổi xong ({0}): {1} khung, {2} FPS, {3}",
                                &[
                                    s.format.to_string(),
                                    s.summary.frame_count.to_string(),
                                    s.summary.fps.to_string(),
                                    fmt_bytes(s.summary.bytes),
                                ],
                            );
                            if let Some(n) = note {
                                text = format!("{n} {text}");
                            }
                            self.set_notice(text, false);
                        }
                        Err(CompileError::Cancelled) => self.set_notice(tr("Đã hủy chuyển đổi và xóa tệp dở dang."), false),
                        Err(e) => self.set_notice(e.to_string(), true),
                    }
                    self.refresh_library();
                }
                UiMsg::Applied(r) => {
                    self.busy = false;
                    match r {
                        Ok(p) => {
                            self.settings.current_wallpaper = Some(p.to_string_lossy().into_owned());
                            self.set_notice(trf("Đã áp dụng: {0}", &[worker::file_label(&p)]), false);
                        }
                        Err(e) => self.set_notice(trf("Không áp dụng được: {0}", &[e.to_string()]), true),
                    }
                }
                UiMsg::LockImageSet(r) => {
                    self.picking_lock = false;
                    match r {
                        Ok(t) if t.is_empty() => {} // đã bấm Hủy
                        Ok(t) => self.set_notice(t, false),
                        Err(e) => self.set_notice(e, true),
                    }
                }
                UiMsg::Info(r) => {
                    self.busy = false;
                    match r {
                        Ok(t) => self.set_notice(t, false),
                        Err(e) => self.set_notice(e, true),
                    }
                    self.settings = {
                        let mut s = AppSettings::load();
                        s.autostart = crate::sys::autostart_enabled();
                        s
                    };
                    self.refresh_library();
                }
            }
        }
    }

    // ------------------------------------------------------------ mạng

    fn spawn(&self, ctx: &egui::Context, work: impl FnOnce(Sender<UiMsg>, egui::Context) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            work(tx, ctx.clone());
            ctx.request_repaint();
        });
    }

    fn start_login(&mut self, ctx: &egui::Context) {
        if self.logging_in {
            return;
        }
        self.logging_in = true;
        // Hiện cửa sổ ngay để thấy nút bấm có tác dụng; mã thật về sau.
        self.login_code = Some("…".into());
        self.spawn(ctx, |tx, ctx| {
            let show = tx.clone();
            let r = online::login(move |code| {
                let _ = show.send(UiMsg::LoginCode(code));
                ctx.request_repaint();
            });
            let _ = tx.send(UiMsg::LoggedIn(r));
        });
    }

    /// Góc phải thanh trên: cập nhật và tài khoản GitHub.
    /// Cụm tab; trả về bề rộng đã vẽ.
    fn ui_tabs(&mut self, ui: &mut egui::Ui) -> f32 {
                return egui::Frame::new().fill(Color32::from_black_alpha(130)).corner_radius(20.0).inner_margin(3.0).show(ui, |ui| ui.horizontal(|ui| {
                for (tab, name) in [(Tab::Library, tr("Thư viện")), (Tab::WeImport, "WE .pkg".to_string()), (Tab::Samples, tr("Mẫu")), (Tab::Profile, tr("Hồ sơ")), (Tab::Settings, tr("Cài đặt"))] {
                    let on = self.tab == tab;
                    let text = RichText::new(name).strong().color(if on { NIGHT } else { Color32::from_white_alpha(205) });
                    let button = egui::Button::new(text)
                        .fill(if on { SKY } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(16.0)
                        .min_size(egui::vec2(78.0, 32.0));
                    if ui.add(button).clicked() {
                        if self.tab == Tab::Samples && tab != Tab::Samples {
                            // Rời tab Mẫu: nhả texture GPU mẫu ngay để hạ RAM/VRAM Studio (bytes nén vẫn giữ để quay lại nhanh).
                            self.online_thumbs.clear();
                            self.online_thumb_order.clear();
                        }
                        self.tab = tab;
                        self.viewing = None;
                        if tab == Tab::WeImport && self.we_items.is_none() && !self.we_scanning {
                            let c = ui.ctx().clone();
                            self.scan_we_folder(&c);
                        }
                    }
                }
                })).response.rect.width();
    }

    fn ui_account(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(name) = self.user.clone() {
            ui.menu_button(format!("GitHub: {name}"), |ui| {
                if ui.button(tr("Hồ sơ")).clicked() {
                    self.tab = Tab::Profile;
                }
                if ui.button(tr("Đăng xuất")).clicked() {
                    online::logout();
                    self.user = None;
                }
            });
        } else if ui.add_enabled(!self.logging_in, egui::Button::new(tr("Đăng nhập GitHub"))).clicked() {
            self.start_login(&ctx);
        }
        if let Some(v) = self.update.clone() {
            let idle = self.job.is_none() && !self.updating;
            let label = if self.updating { tr("Đang cập nhật…") } else { trf("Cập nhật {0}", &[v]) };
            if ui.add_enabled(idle, apply_button(&label, false)).clicked() {
                self.updating = true;
                self.spawn(&ctx, |tx, _| {
                    let _ = tx.send(UiMsg::Updating(online::install_update()));
                });
            }
        }
    }

    /// Tải hồ sơ công khai, mỗi id chỉ tải một lần (GitHub giới hạn số lần hỏi mỗi giờ).
    fn want_person(&mut self, ctx: &egui::Context, login: &str) {
        let valid = !login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !valid || self.people.contains_key(login) {
            return;
        }
        self.people.insert(login.to_owned(), Person::default());
        let who = login.to_owned();
        self.spawn(ctx, move |tx, _| {
            let r = online::profile(&who);
            let _ = tx.send(UiMsg::Profile(who, r));
        });
    }

    /// Tên hiển thị trên GitHub; chưa đặt hoặc chưa tải được thì dùng id.
    fn display_name(&self, login: &str) -> String {
        if let Some(n) = self.stats.names.get(login) {
            return n.clone();
        }
        match self.people.get(login).and_then(|p| p.data.as_ref()) {
            Some(Ok(p)) if !p.name.is_empty() => p.name.clone(),
            _ => login.to_owned(),
        }
    }

    /// Nhiều tim + lượt tải nhất lên đầu; bằng nhau thì mới nhất trước.
    fn sort_samples(&mut self) {
        let st = &self.stats;
        if let Some(Ok(list)) = &mut self.samples {
            list.sort_by_key(|s| {
                let id = online::sample_id(&s.url);
                std::cmp::Reverse(st.likes.get(id).copied().unwrap_or(0) + st.downloads.get(id).copied().unwrap_or(0))
            });
        }
    }

    fn apply_like(&mut self, id: &str, on: bool) {
        let changed = if on { self.stats.mine.insert(id.to_owned()) } else { self.stats.mine.remove(id) };
        if changed {
            let n = self.stats.likes.entry(id.to_owned()).or_default();
            *n = if on { *n + 1 } else { n.saturating_sub(1) };
        }
    }

    fn account_error(&mut self, e: String) {
        if e.contains("Cần đăng nhập GitHub lại") {
            online::logout();
        }
        if !online::has_token() {
            self.user = None;
        }
        self.set_notice(e, true);
    }

    /// Một hàng bấm được: avatar, tên và @id của người đăng.
    fn person_row(&self, ui: &mut egui::Ui, login: &str) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(egui::vec2(220.0, 36.0), egui::Sense::click());
        let avatar = egui::Rect::from_min_size(r.min + egui::vec2(0.0, 2.0), egui::vec2(32.0, 32.0));
        paint_avatar(ui, avatar, self.people.get(login).and_then(|p| p.texture.as_ref()), login);
        let text = ui.painter().with_clip_rect(r);
        let x = avatar.right() + 8.0;
        text.text(egui::pos2(x, r.top() + 10.0), egui::Align2::LEFT_CENTER, self.display_name(login), egui::FontId::proportional(14.0), Color32::WHITE);
        text.text(egui::pos2(x, r.top() + 27.0), egui::Align2::LEFT_CENTER, format!("@{login}"), egui::FontId::proportional(11.5), MUTED);
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn ui_profile(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(login) = self.user.clone() else {
            ui.label(tr("Đăng nhập để xem hồ sơ."));
            if ui.add_enabled(!self.logging_in, egui::Button::new(tr("Đăng nhập GitHub"))).clicked() {
                self.start_login(&ctx);
            }
            return;
        };
        self.want_person(&ctx, &login);
        if !self.stats_loaded {
            self.stats_loaded = true;
            self.spawn(&ctx, |tx, _| {
                let _ = tx.send(UiMsg::Stats(online::stats()));
            });
        }
        let mut save_name = None;
        let texture = self.use_avatar(&ctx, &login);
        let keep = [login.clone()];
        self.evict_avatars(&keep);
        let profile_err = self.people.get(&login).and_then(|p| match &p.data {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        });
        let mut my_samples = false;
        let mut sign_out = false;
        let mut reload = false;
        card(false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if let Some(t) = &texture {
                    ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(72.0, 72.0)).corner_radius(36.0));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(self.display_name(&login)).strong().size(18.0));
                    ui.label(RichText::new(format!("@{login}")).color(MUTED));
                    if ui.link(tr("Mở trang GitHub")).clicked() {
                        crate::sys::open_url(&format!("https://github.com/{login}"));
                    }
                });
            });
            if let Some(e) = &profile_err {
                ui.colored_label(Color32::from_rgb(240, 110, 100), trf("Không tải được hồ sơ: {0}", &[e.clone()]));
                reload = ui.button(tr("Thử lại")).clicked();
            }
            ui.separator();
            ui.label(NAME_LABEL[i18n::get() as usize]);
            ui.horizontal(|ui| {
                let mut text = self.name_draft.clone().unwrap_or_else(|| self.display_name(&login));
                if ui.add(egui::TextEdit::singleline(&mut text).char_limit(40).desired_width(260.0)).changed() {
                    self.name_draft = Some(text.clone());
                }
                let ready = !self.saving_name && self.name_draft.is_some();
                if ui.add_enabled(ready, egui::Button::new(SAVE_LABEL[i18n::get() as usize])).clicked() {
                    save_name = Some(text.trim().to_owned());
                }
            });
            if let Some((e, true)) = &self.notice {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            }
            ui.separator();
            ui.label(trf("Hình nền trong thư viện: {0}", &[self.lib.len().to_string()]));
            ui.horizontal(|ui| {
                my_samples = ui.button(tr("Mẫu")).clicked();
                sign_out = ui.button(tr("Đăng xuất")).clicked();
            });
        });
        if let Some(name) = save_name {
            self.saving_name = true;
            self.notice = None;
            self.spawn(&ctx, move |tx, _| {
                let _ = tx.send(UiMsg::NameSaved(online::set_name(&name)));
            });
        }
        if reload {
            self.people.remove(&login);
            self.avatar_order.retain(|k| k != &login);
        }
        if my_samples {
            self.viewing = Some(login.clone());
            self.tab = Tab::Samples;
        }
        if sign_out {
            online::logout();
            self.user = None;
        }
    }

    fn start_submit(&mut self, ctx: &egui::Context) {
        if online::terms_accepted().is_none() {
            self.terms = Some([false; 3]);
        } else if self.user.is_none() || !online::has_token() {
            self.set_notice(tr("Đăng nhập GitHub xong, hãy bấm gửi lại."), false);
            self.start_login(ctx);
        } else if let Some(path) = rfd::FileDialog::new().add_filter("MP4", &["mp4"]).pick_file() {
            let name = path.file_stem().map(|s| s.to_string_lossy().chars().take(60).collect()).unwrap_or_default();
            self.submit_draft = Some((path, name));
        }
    }

    /// Cửa sổ đặt tên trước khi gửi (điền sẵn tên tệp).
    fn ui_submit_name(&mut self, ctx: &egui::Context) {
        let Some((path, mut name)) = self.submit_draft.take() else { return };
        let (mut send, mut cancel) = (false, false);
        egui::Window::new(tr("Gửi video của bạn")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(tr("Tên video"));
            let edit = ui.add(egui::TextEdit::singleline(&mut name).char_limit(60).desired_width(320.0));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                let ok = !name.trim().is_empty();
                send = ui.add_enabled(ok, egui::Button::new(tr("Gửi"))).clicked() || (enter && ok);
                cancel = ui.button(tr("Hủy")).clicked();
            });
        });
        if send {
            self.submitting = true;
            self.set_notice(tr("Đang gửi video…"), false);
            self.spawn(ctx, move |tx, _| {
                let _ = tx.send(UiMsg::Submitted(online::submit(&path, &name)));
            });
        } else if !cancel {
            self.submit_draft = Some((path, name));
        }
    }

    fn ui_terms(&mut self, ctx: &egui::Context) {
        let Some(mut boxes) = self.terms else { return };
        let (mut agree, mut cancel) = (false, false);
        egui::Window::new(tr("Điều khoản gửi video")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.checkbox(&mut boxes[0], tr("Tôi sở hữu video này hoặc được phép chia sẻ công khai."));
            ui.checkbox(&mut boxes[1], tr("Video không có nội dung khiêu dâm, bạo lực, thù ghét, hay người thật chưa đồng ý."));
            ui.checkbox(&mut boxes[2], tr("Tôi chịu trách nhiệm về video. Tên GitHub của tôi và video sẽ công khai khi được duyệt."));
            ui.horizontal(|ui| {
                agree = ui.add_enabled(boxes.iter().all(|b| *b), egui::Button::new(tr("Đồng ý"))).clicked();
                cancel = ui.button(tr("Hủy")).clicked();
            });
        });
        self.terms = Some(boxes);
        if cancel {
            self.terms = None;
        }
        if agree {
            online::accept_terms();
            self.terms = None;
            self.start_submit(ctx);
        }
    }

    fn pick_we_folder(&mut self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let title = tr("Chọn thư mục Wallpaper Engine Workshop (431960)");
        std::thread::spawn(move || {
            let f = rfd::FileDialog::new()
                .set_title(&title)
                .pick_folder();
            let _ = tx.send(UiMsg::WeDirPicked(f));
            ctx.request_repaint();
        });
    }

    fn effective_we_dir(&self) -> Option<PathBuf> {
        if !self.settings.we_dir.trim().is_empty() {
            return Some(PathBuf::from(self.settings.we_dir.trim()));
        }
        we_pkg::detect_we_dir()
    }

    fn scan_we_folder(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.effective_we_dir() else {
            self.we_items = Some(Err(tr("Không tự tìm thấy thư mục Wallpaper Engine Workshop (431960). Hãy bấm “Chọn thư mục…” để liên kết thủ công.")));
            return;
        };
        if self.settings.we_dir.trim().is_empty() {
            self.settings.we_dir = dir.to_string_lossy().into_owned();
            let _ = self.settings.save();
        }
        self.we_scanning = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = we_pkg::scan_we_dir(&dir);
            let _ = tx.send(UiMsg::WeScanned(res));
            ctx.request_repaint();
        });
    }

    fn start_we_convert(&mut self, item: WeItem, apply_now: bool, ctx: &egui::Context) {
        self.we_converting = Some(item.id.clone());
        self.we_progress = tr("Đang chuẩn bị…");
        self.we_status = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone().normalized();
        let max_fps = self.convert_fps;
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let res = we_pkg::convert_pkg_to_rwps(&item, &settings, max_fps, move |msg| {
                let _ = tx2.send(UiMsg::WeProgress(msg.to_string()));
                ctx2.request_repaint();
            });
            let _ = tx.send(UiMsg::WeConverted(res, apply_now));
            ctx.request_repaint();
        });
    }

    fn load_we_thumb(ctx: &egui::Context, cache: &mut std::collections::HashMap<String, Option<egui::TextureHandle>>, key: &str, path: Option<&PathBuf>) -> Option<egui::TextureHandle> {
        if let Some(entry) = cache.get(key) {
            return entry.clone();
        }
        let Some(p) = path else {
            cache.insert(key.to_owned(), None);
            return None;
        };
        let tex = std::fs::read(p)
            .ok()
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|img| {
                let thumb = if img.width() > 360 {
                    img.thumbnail(360, 203)
                } else {
                    img
                };
                let rgba = thumb.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                ctx.load_texture(format!("we:{key}"), egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::LINEAR)
            });
        cache.insert(key.to_owned(), tex.clone());
        tex
    }

    fn localize_compat(raw: &str) -> String {
        if let Some(rest) = raw.strip_prefix("Scene 3D (.rwps v3 native): ") {
            format!("{}: {rest}", tr("Scene 3D (.rwps v3 native)"))
        } else if let Some(rest) = raw.strip_prefix("Tương thích một phần: ") {
            format!("{}: {rest}", tr("Tương thích một phần"))
        } else if let Some(rest) = raw.strip_prefix("Hỗ trợ tốt: ") {
            format!("{}: {rest}", tr("Hỗ trợ tốt"))
        } else if raw == "Hỗ trợ đầy đủ (.rwps / .rwp GPU)" {
            tr("Hỗ trợ đầy đủ (.rwps / .rwp GPU)")
        } else {
            raw.to_string()
        }
    }

    fn ui_we_import(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Wallpaper Engine (.pkg → .rwps)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.we_scanning, egui::Button::new(tr("Quét lại"))).clicked() {
                    self.we_thumbs.clear();
                    self.scan_we_folder(&ctx);
                }
                if ui.button(tr("Chọn thư mục…")).clicked() {
                    self.pick_we_folder(&ctx);
                }
            });
        });
        let dir_txt = if self.settings.we_dir.trim().is_empty() {
            tr("Chưa liên kết thư mục Workshop 431960")
        } else {
            self.settings.we_dir.clone()
        };
        ui.label(RichText::new(dir_txt).small().color(MUTED));
        ui.label(
            RichText::new(tr(
                "Chuyển giữ nguyên độ phân giải gốc (BC1/BC3 + cắt vùng trong suốt thừa + shader DXBC). Chạy nền ~1.8 MB RAM thật, giảm mạnh VRAM.",
            ))
            .small()
            .color(MUTED),
        );
        ui.add_space(6.0);

        if let Some((txt, is_err)) = &self.we_status {
            let col = if *is_err { Color32::from_rgb(240, 110, 100) } else { Color32::from_rgb(120, 210, 150) };
            ui.colored_label(col, txt);
            ui.add_space(4.0);
        }
        if let Some(ref cid) = self.we_converting {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(trf("Đang chuyển #{0}: {1}", &[cid.as_str(), self.we_progress.as_str()]));
            });
            ui.add_space(4.0);
        }

        if self.we_scanning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Đang quét các file scene.pkg đã tải…"));
            });
            return;
        }

        let mut action: Option<(WeItem, bool)> = None;
        let mut apply_existing: Option<PathBuf> = None;
        let busy_conv = self.we_converting.is_some();

        match &self.we_items {
            None => {
                ui.label(RichText::new(tr("Nhấn “Quét lại” để tải danh sách scene.pkg.")).color(MUTED));
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            }
            Some(Ok(items)) if items.is_empty() => {
                ui.label(RichText::new(tr("Không tìm thấy file scene.pkg nào trong thư mục này.")).color(MUTED));
            }
            Some(Ok(items)) => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let gap = 12.0;
                    let avail = ui.available_width();
                    let cols = ((avail + gap) / (250.0 + gap)).floor().max(1.0) as usize;
                    let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                    let inner_w = (card_w - 30.0).max(160.0);
                    let size = egui::vec2(inner_w, (inner_w * 9.0 / 16.0).floor());
                    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                    let clip = ui.clip_rect();
                    for row in items.chunks(cols) {
                        ui.horizontal(|ui| {
                            for item in row {
                                card(item.imported).show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(inner_w);
                                        let (thumb_rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                        let near = thumb_rect.expand2(egui::vec2(40.0, 200.0)).intersects(clip);
                                        if near {
                                            if let Some(tex) = Self::load_we_thumb(&ctx, &mut self.we_thumbs, &item.id, item.preview_path.as_ref()) {
                                                egui::Image::new(&tex).fit_to_exact_size(size).corner_radius(10.0).paint_at(ui, thumb_rect);
                                            } else {
                                                ui.painter().rect_filled(thumb_rect, 10.0, Color32::from_black_alpha(110));
                                            }
                                        } else {
                                            ui.painter().rect_filled(thumb_rect, 10.0, Color32::from_black_alpha(90));
                                        }
                                        if item.imported {
                                            let badge_pos = thumb_rect.right_top() + egui::vec2(-8.0, 8.0);
                                            let badge_txt = tr("Đã nhập");
                                            let galley = ui.painter().layout_no_wrap(badge_txt, egui::FontId::proportional(11.0), Color32::WHITE);
                                            let br = egui::Rect::from_min_size(
                                                badge_pos - egui::vec2(galley.size().x + 12.0, 0.0),
                                                galley.size() + egui::vec2(12.0, 6.0),
                                            );
                                            ui.painter().rect_filled(br, 6.0, Color32::from_rgba_unmultiplied(28, 145, 96, 225));
                                            ui.painter().galley(br.min + egui::vec2(6.0, 3.0), galley, Color32::WHITE);
                                        }

                                        let title_resp = ui.add(egui::Label::new(RichText::new(&item.title).strong().color(SKY)).truncate());
                                        title_resp.on_hover_text(format!("{} (ID {})", item.title, item.id));

                                        let mut tags = Vec::new();
                                        if item.canvas_w > 0 && item.canvas_h > 0 {
                                            tags.push(format!("{}×{}", item.canvas_w, item.canvas_h));
                                        }
                                        tags.push(fmt_bytes(item.pkg_bytes));
                                        if item.has_parallax {
                                            tags.push(tr("Parallax chuột"));
                                        }
                                        if item.particle_count > 0 {
                                            tags.push(trf("{0} hạt", &[item.particle_count.to_string()]));
                                        }
                                        ui.add(egui::Label::new(RichText::new(format!("#{} · {}", item.id, tags.join(" · "))).small().color(MUTED)).truncate());

                                        let compat_col = if item.is_3d_scene {
                                            Color32::from_rgb(100, 210, 255)
                                        } else if item.compat_summary.starts_with("Tương thích") {
                                            Color32::from_rgb(245, 196, 105)
                                        } else {
                                            Color32::from_rgb(130, 214, 158)
                                        };
                                        ui.add(egui::Label::new(RichText::new(Self::localize_compat(&item.compat_summary)).small().color(compat_col)).truncate());

                                        ui.horizontal(|ui| {
                                            let can_conv = !busy_conv;
                                            let lbl = if item.imported {
                                                tr("Chuyển lại & Áp dụng")
                                            } else if item.is_3d_scene {
                                                tr("Chuyển 3D & Áp dụng")
                                            } else {
                                                tr("Chuyển & Áp dụng")
                                            };
                                            if ui.add_enabled(can_conv, apply_button(&lbl, false)).clicked() {
                                                action = Some((item.clone(), true));
                                            }
                                            if item.imported {
                                                if ui.add_enabled(can_conv, egui::Button::new(tr("Dùng luôn"))).clicked() {
                                                    apply_existing = Some(item.output_path.clone());
                                                }
                                            } else if ui.add_enabled(can_conv, egui::Button::new(tr("Chuyển"))).clicked() {
                                                action = Some((item.clone(), false));
                                            }
                                        });
                                    });
                                });
                            }
                        });
                    }
                });
            }
        }

        if let Some((item, apply_now)) = action {
            self.start_we_convert(item, apply_now, &ctx);
        }
        if let Some(p) = apply_existing {
            self.apply(p, &ctx);
        }
    }

    fn ui_samples(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some((text, is_err)) = self.notice.clone() {
            let color = if is_err { Color32::from_rgb(240, 110, 100) } else { Color32::from_rgb(120, 210, 150) };
            ui.colored_label(color, text);
        }
        let mut send = false;
        ui.horizontal(|ui| {
            if ui.button(tr("Tải lại danh sách")).clicked() {
                self.samples = None;
                self.online_failed.clear(); // thử lại ảnh từng tải lỗi
            }
            send = ui.add_enabled(!self.submitting, apply_button(&tr("Gửi video của bạn"), false)).clicked();
            if self.submitting {
                ui.spinner();
            }
        });
        if send {
            self.start_submit(&ctx);
        }
        let list = match self.samples.take() {
            Some(Ok(list)) => list,
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), trf("Không tải được danh sách: {0}", &[e.clone()]));
                self.samples = Some(Err(e));
                return;
            }
            None => {
                // Đặt danh sách rỗng ngay để chỉ tải một lần.
                self.samples = Some(Ok(Vec::new()));
                self.stats_loaded = true;
                self.spawn(&ctx, |tx, ctx| {
                    let _ = tx.send(UiMsg::Samples(online::samples()));
                    ctx.request_repaint(); // hiện danh sách trước, số liệu đến sau
                    let _ = tx.send(UiMsg::Stats(online::stats()));
                });
                return;
            }
        };
        // Chỉ thẻ gần vùng nhìn thấy mới tải ảnh/hồ sơ; dùng danh sách tham chiếu thay vì sao
        // chép toàn bộ danh sách mẫu mỗi khung hình.
        let mut near_thumbs: Vec<String> = Vec::new();
        let mut visible_people: Vec<String> = Vec::new();
        let mut preview_back = false;
        {
            let shown: Vec<&Sample> = match &self.viewing {
                Some(who) => list.iter().filter(|s| s.author.eq_ignore_ascii_case(who)).collect(),
                None => list.iter().collect(),
            };
            if let Some(who) = self.viewing.clone() {
                self.want_person(&ctx, &who);
                let texture = self.use_avatar(&ctx, &who);
                visible_people.push(who.clone());
                let name = self.display_name(&who);
                let mut back = false;
                card(false).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        back = ui.button(format!("← {}", tr("Mẫu"))).clicked();
                        let (r, _) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), egui::Sense::hover());
                        paint_avatar(ui, r, texture.as_ref(), &who);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&name).strong().size(18.0));
                            ui.label(RichText::new(format!("@{who} · {}: {}", tr("Mẫu"), shown.len())).color(MUTED));
                            if ui.link(tr("Mở trang GitHub")).clicked() {
                                crate::sys::open_url(&format!("https://github.com/{who}"));
                            }
                        });
                    });
                });
                if back {
                    preview_back = true;
                }
            }
            if shown.is_empty() {
                ui.label(RichText::new(tr("Chưa có video mẫu.")).color(MUTED));
            }
            let busy = self.downloading || self.job.is_some();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let gap = 12.0;
                let avail = ui.available_width();
                let cols = ((avail + gap) / (250.0 + gap)).floor().max(1.0) as usize;
                let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                let inner_w = (card_w - 30.0).max(160.0);
                let size = egui::vec2(inner_w, (inner_w * 9.0 / 16.0).floor());
                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                let clip = ui.clip_rect();
                for row in shown.chunks(cols) {
                    ui.horizontal(|ui| {
                        for s in row {
                            card(false).show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_w);
                                    let (thumb_rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                    // Thẻ ở xa vùng nhìn thấy: giữ chỗ nhưng không tải ảnh/hồ sơ,
                                    // để RAM và mạng không phình theo số video mẫu.
                                    let has_thumb = s.thumb.starts_with("https://github.com/");
                                    let near = has_thumb && thumb_rect.expand2(egui::vec2(40.0, 160.0)).intersects(clip);
                                    if near {
                                        near_thumbs.push(s.thumb.clone());
                                        if !self.online_thumbs.contains_key(&s.thumb) && !self.online_failed.contains(&s.thumb) {
                                            if let Some(bytes) = self.online_bytes.get(&s.thumb).cloned() {
                                                self.make_online_thumb(&ctx, &s.thumb, &bytes);
                                            }
                                        }
                                    }
                                    match self.online_thumbs.get(&s.thumb) {
                                        Some(t) if near => {
                                            egui::Image::new(t).fit_to_exact_size(size).corner_radius(12.0).paint_at(ui, thumb_rect);
                                        }
                                        _ => {
                                            ui.painter().rect_filled(thumb_rect, 8.0, Color32::from_black_alpha(90));
                                        }
                                    }
                                    ui.add(egui::Label::new(RichText::new(&s.name).strong()).truncate());
                                    if s.author.is_empty() {
                                        ui.label(RichText::new(&s.license).small().color(MUTED));
                                    } else {
                                        if near {
                                            self.want_person(&ctx, &s.author);
                                            self.use_avatar(&ctx, &s.author);
                                            visible_people.push(s.author.clone());
                                        }
                                        if self.person_row(ui, &s.author).clicked() {
                                            self.viewing = Some(s.author.clone());
                                        }
                                    }
                                    let id = online::sample_id(&s.url).to_owned();
                                    ui.horizontal(|ui| {
                                        let mine = self.user.is_some() && self.stats.mine.contains(&id);
                                        let color = if mine { Color32::from_rgb(255, 95, 120) } else { MUTED };
                                        let heart = RichText::new(format!("♥ {}", self.stats.likes.get(&id).copied().unwrap_or(0))).color(color);
                                        if ui.add_enabled(!self.liking.contains(&id), egui::Button::new(heart)).clicked() {
                                            if self.user.is_none() || !online::has_token() {
                                                self.start_login(&ctx);
                                            } else {
                                                let (id, on) = (id.clone(), !mine);
                                                self.apply_like(&id, on); // đổi ngay, máy chủ trả lời sau
                                                self.liking.insert(id.clone());
                                                self.spawn(&ctx, move |tx, _| {
                                                    let r = online::set_like(&id, on);
                                                    let _ = tx.send(UiMsg::Liked(id, on, r));
                                                });
                                            }
                                        }
                                        ui.label(RichText::new(format!("↓ {}", self.stats.downloads.get(&id).copied().unwrap_or(0))).color(MUTED));
                                    });
                                    if ui.add_enabled(!busy, apply_button(&tr("Thêm"), false)).clicked() {
                                        if self.user.is_none() {
                                            self.set_notice(tr("Hãy đăng nhập GitHub để thêm video mẫu."), false);
                                            self.start_login(&ctx);
                                        } else {
                                            self.downloading = true;
                                            let sample = (**s).clone();
                                            self.spawn(&ctx, move |tx, _| {
                                                let _ = tx.send(UiMsg::Downloaded(online::download_sample(&sample)));
                                            });
                                        }
                                    }
                                });
                            });
                        }
                    });
                }
            });
        }
        if preview_back {
            self.viewing = None;
        }
        if self.downloading {
            ui.label(tr("Đang tải…"));
        }

        // Dựng/đẩy texture mẫu cho các thẻ gần vùng nhìn thấy, đẩy bớt texture cũ khỏi LRU.
        let mut near: Vec<String> = Vec::new();
        let mut fetch_thumbs: Vec<String> = Vec::new();
        for url in near_thumbs {
            if near.iter().any(|u| u == &url) {
                continue;
            }
            near.push(url.clone());
            if !self.online_thumbs.contains_key(&url) && !self.online_failed.contains(&url) {
                if let Some(bytes) = self.online_bytes.get(&url).cloned() {
                    self.make_online_thumb(&ctx, &url, &bytes);
                } else if !self.online_pending.contains(&url) {
                    self.online_pending.insert(url.clone());
                    fetch_thumbs.push(url);
                }
            }
        }
        for url in &near {
            if self.online_thumbs.contains_key(url) {
                touch_order(&mut self.online_thumb_order, url);
            }
        }
        while self.online_thumb_order.len() > MAX_ONLINE_THUMBS {
            let Some(pos) = self.online_thumb_order.iter().position(|k| !near.iter().any(|v| v == k)) else { break };
            let old = self.online_thumb_order.remove(pos);
            self.online_thumbs.remove(&old);
        }
        self.evict_avatars(&visible_people);
        if !fetch_thumbs.is_empty() {
            self.spawn(&ctx, move |tx, ctx| {
                for url in fetch_thumbs {
                    let bytes = online::image_bytes(&url);
                    if tx.send(UiMsg::Thumb(url, bytes)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }

        self.samples = Some(Ok(list));
    }

    // ------------------------------------------------------------ vẽ giao diện

    fn status_text(&self) -> (String, Color32) {
        match &self.status {
            None => (tr("Đang kết nối tới rwp-player…"), MUTED),
            Some(Err(e)) => (format!("rwp-player: {e}"), Color32::from_rgb(230, 120, 90)),
            Some(Ok(s)) if s.state == PlayerState::Idle && !s.error.is_empty() => {
                    (trf("Không phát được: {0}", &[s.error.clone()]), Color32::from_rgb(240, 110, 100))
            }
            Some(Ok(s)) => {
                let ram = format!("RAM rwp-player: {}", fmt_bytes(s.ram_bytes));
                let (t, c) = match s.state {
                    PlayerState::Idle => (tr("Chưa phát hình nền"), MUTED),
                    PlayerState::Playing => (
                        if s.codec.is_empty() {
                            trf("Đang phát (khung {0}/{1})", &[s.frame.to_string(), s.frame_count.to_string()])
                        } else {
                            trf("Đang phát {0} (khung {1}/{2})", &[s.codec.to_string(), s.frame.to_string(), s.frame_count.to_string()])
                        },
                        Color32::from_rgb(110, 210, 140),
                    ),
                    PlayerState::ManualPause => (tr("Đã tạm dừng (từ khay hệ thống)"), Color32::from_rgb(230, 200, 100)),
                    PlayerState::HardPause(r) => (
                        trf(
                            "Hard Pause – {0} (đã nhả GPU và tệp)",
                            &[tr(match r {
                                PauseReason::Fullscreen => "có ứng dụng toàn màn hình",
                                PauseReason::Maximized => "có cửa sổ đang phóng to",
                                PauseReason::Battery => "đang dùng pin",
                            })],
                        ),
                        Color32::from_rgb(230, 200, 100),
                    ),
                };
                (format!("{t}   •   {ram}"), c)
            }
        }
    }

    /// Video đang được chọn để xem ở ảnh lớn.
    fn selected_path(&self, ctx: &egui::Context) -> Option<PathBuf> {
        let picked: Option<PathBuf> = ctx.data(|d| d.get_temp(egui::Id::unique("sel")));
        let current = self.status.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.wallpaper.clone()).map(PathBuf::from);
        [picked, current].into_iter().flatten().find(|p| self.lib.iter().any(|e| &e.path == p)).or_else(|| self.lib.first().map(|e| e.path.clone()))
    }

    fn paint_backdrop(&mut self, ui: &egui::Ui) {
        let rect = ui.max_rect();
        // Màu mặc định giữ nguyên độ trong của acrylic; màu tự chọn thì gần đặc để thấy đúng màu.
        let [r, g, b] = self.settings.bg_color;
        let alpha = if self.settings.bg_color == rwp_common::settings::DEFAULT_BG_COLOR { 175 } else { 240 };
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, alpha));
        if !matches!(self.tab, Tab::Library) {
            return;
        }
        // Ảnh mặc định khi chưa có video nào được chọn.
        if self.default_bg.is_none() {
            if let Ok(img) = image::load_from_memory(DEFAULT_BG) {
                let img = img.to_rgba8();
                let dim = [img.width() as usize, img.height() as usize];
                self.default_bg = Some(ui.ctx().load_texture("default_bg", egui::ColorImage::from_rgba_unmultiplied(dim, &img), egui::TextureOptions::LINEAR));
            }
        }
        // Ảnh nền lớn của video đang chọn: giữ một texture gốc riêng (sắc nét),
        // chỉ nạp lại khi đổi lựa chọn; texture cũ tự được giải phóng khi thay.
        let sel = self.selected_path(ui.ctx());
        if self.hero_for != sel {
            self.hero_thumb = sel.as_ref().and_then(|p| {
                let img = image::open(p.with_extension("jpg")).ok()?.to_rgba8();
                let dim = [img.width() as usize, img.height() as usize];
                Some(ui.ctx().load_texture(
                    format!("hero:{}", p.to_string_lossy()),
                    egui::ColorImage::from_rgba_unmultiplied(dim, &img),
                    egui::TextureOptions::LINEAR,
                ))
            });
            self.hero_for = sel;
        }
        let Some(t) = self.hero_thumb.as_ref().or(self.default_bg.as_ref()) else { return };
        let hero = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), (rect.height() * 0.72).min(480.0)));
        let r = t.resolution_vec2().x / t.resolution_vec2().y / (hero.width() / hero.height());
        let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), egui::vec2((1.0 / r).min(1.0), r.min(1.0)));
        let mid = hero.top() + hero.height() * 0.45;
        let split = uv.top() + uv.height() * 0.45;
        let mut img = egui::Mesh::with_texture(t.id());
        for (y, v, c) in [(hero.top(), uv.top(), Color32::from_gray(210)), (mid, split, Color32::from_gray(190)), (hero.bottom(), uv.bottom(), Color32::TRANSPARENT)] {
            for (x, u) in [(hero.left(), uv.left()), (hero.right(), uv.right())] {
                img.vertices.push(egui::epaint::Vertex { pos: egui::pos2(x, y), uv: egui::pos2(u, v), color: c });
            }
        }
        for row in [0, 2] {
            img.add_triangle(row, row + 1, row + 3);
            img.add_triangle(row, row + 3, row + 2);
        }
        ui.painter().add(img);
        // Mờ dần xuống nền và sang trái để chữ dễ đọc.
        let fade = |area: egui::Rect, c: [Color32; 4]| {
            let mut m = egui::Mesh::default();
            for (p, c) in [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom()].into_iter().zip(c) {
                m.colored_vertex(p, c);
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            ui.painter().add(m);
        };
        let none = Color32::TRANSPARENT;
        let mut left = hero;
        left.max.x = hero.left() + hero.width() * 0.6;
        let dark = Color32::from_black_alpha(170);
        fade(left, [dark, none, none, none]);
        if self.lib.is_empty() {
            paint_start_title(ui, hero);
        }
    }

    /// Đánh dấu thumbnail thư viện vừa được dùng (đưa về cuối hàng LRU).
    fn touch_lib_thumb(&mut self, key: &str) {
        touch_order(&mut self.thumb_order, key);
    }

    /// Dựng texture cho thumbnail video mẫu từ bytes nén đã tải. Trả về `true` nếu vừa tạo.
    fn make_online_thumb(&mut self, ctx: &egui::Context, url: &str, bytes: &[u8]) -> bool {
        if self.online_thumbs.contains_key(url) {
            return false;
        }
        let Ok(img) = image::load_from_memory(bytes) else {
            self.online_failed.insert(url.to_owned());
            self.online_bytes.remove(url);
            return false;
        };
        let img = img.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let tex = ctx.load_texture(format!("sample:{url}"), egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR);
        self.online_thumbs.insert(url.to_owned(), tex);
        touch_order(&mut self.online_thumb_order, url);
        true
    }

    /// Trả về texture ảnh đại diện, dựng lại từ bytes đã nhớ nếu texture từng bị đẩy khỏi LRU.
    fn use_avatar(&mut self, ctx: &egui::Context, login: &str) -> Option<egui::TextureHandle> {
        let (mut texture, no_avatar) = match self.people.get(login) {
            Some(p) => (p.texture.clone(), p.no_avatar),
            None => return None,
        };
        if texture.is_none() && !no_avatar {
            let bytes = match self.people.get(login).and_then(|p| p.data.as_ref()) {
                Some(Ok(p)) if !p.avatar.is_empty() => Some(p.avatar.clone()),
                Some(_) => None, // không có ảnh: đánh dấu để khỏi thử lại
                None => return None, // còn đang tải hồ sơ
            };
            let made = bytes.as_deref().and_then(|b| load_avatar(ctx, login, b));
            if made.is_some() {
                texture = made.clone();
            }
            if let Some(p) = self.people.get_mut(login) {
                p.texture = made;
                p.no_avatar = p.texture.is_none();
            }
        }
        if texture.is_some() {
            touch_order(&mut self.avatar_order, login);
        }
        texture
    }

    /// Giữ số ảnh đại diện trên GPU trong hạn LRU; `keep` là người đang hiển thị.
    fn evict_avatars(&mut self, keep: &[String]) {
        while self.avatar_order.len() > MAX_AVATARS {
            let Some(pos) = self.avatar_order.iter().position(|k| !keep.iter().any(|v| v == k)) else { break };
            let old = self.avatar_order.remove(pos);
            if let Some(p) = self.people.get_mut(&old) {
                p.texture = None;
            }
        }
    }

    /// Nạp thumbnail thư viện (đã thu nhỏ) và giữ hạn `MAX_LIB_THUMBS` bằng LRU.
    /// `keep` là các khóa đang hiển thị: không bị đẩy ra, và nếu vùng nhìn thấy
    /// nhiều hơn giới hạn thì cache tạm vượt hạn thay vì nạp lại liên tục.
    /// Trả về `true` nếu vừa nạp texture mới.
    fn load_lib_thumb(&mut self, key: &str, path: &std::path::Path, ctx: &egui::Context, keep: &[String]) -> bool {
        if self.thumbs.contains_key(key) {
            self.touch_lib_thumb(key);
            return false;
        }
        let Ok(img) = image::open(path.with_extension("jpg")) else { return false };
        let img = if img.width() > THUMB_MAX_W || img.height() > THUMB_MAX_H {
            img.thumbnail(THUMB_MAX_W, THUMB_MAX_H)
        } else {
            img
        };
        let img = img.to_rgba8();
        let dim = [img.width() as usize, img.height() as usize];
        let tex = ctx.load_texture(key.to_owned(), egui::ColorImage::from_rgba_unmultiplied(dim, &img), egui::TextureOptions::LINEAR);
        self.thumbs.insert(key.to_owned(), tex);
        self.thumb_order.push(key.to_owned());
        while self.thumb_order.len() > MAX_LIB_THUMBS {
            let Some(pos) = self.thumb_order.iter().position(|k| !keep.iter().any(|v| v == k)) else { break };
            let old = self.thumb_order.remove(pos);
            // Bỏ handle cuối cùng → TextureHandle::drop tự free texture trên GPU.
            self.thumbs.remove(&old);
        }
        true
    }

    fn ui_library(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let converting = self.job.is_some();

        // Khung tiến trình chuyển đổi
        let mut cancel_clicked = false;
        if let Some(job) = &self.job {
            ui.add_space(8.0);
            card(true).show(ui, |ui| {
                ui.label(RichText::new(trf("Đang chuyển đổi: {0}", &[job.input_name.clone()])).strong());
                let p = job.progress.lock().ok().and_then(|g| *g);
                match p {
                    Some(p) => {
                        ui.add(
                            egui::ProgressBar::new((p.progress_percent / 100.0).clamp(0.0, 1.0))
                                .text(format!("{:.1}%", p.progress_percent))
                                .desired_height(22.0),
                        );
                        let total = if p.estimated_total_frames > 0 {
                            format!("{}", p.estimated_total_frames)
                        } else {
                            "?".into()
                        };
                        ui.label(trf(
                            "Khung đã xử lý: {0} / ~{1}   •   Dung lượng: {2} / ~{3}   •   {4} giây",
                            &[
                                p.current_frame.to_string(),
                                total,
                                fmt_bytes(p.bytes_written),
                                if p.estimated_total_bytes > 0 { fmt_bytes(p.estimated_total_bytes) } else { "?".into() },
                                job.started.elapsed().as_secs().to_string(),
                            ],
                        ));
                    }
                    None => {
                        ui.add(egui::ProgressBar::new(0.0).text(tr("Đang mở video…")).desired_height(22.0));
                    }
                }
                if ui.button(tr("Hủy")).clicked() {
                    cancel_clicked = true;
                }
            });
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if cancel_clicked {
            if let Some(job) = &self.job {
                job.cancel.store(true, Ordering::SeqCst);
            }
        }

        if let Some((text, is_err)) = self.notice.clone() {
            ui.add_space(6.0);
            let color = if is_err { Color32::from_rgb(240, 110, 100) } else { Color32::from_rgb(120, 210, 150) };
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(color, text);
                if ui.small_button("✕").clicked() {
                    self.notice = None;
                }
            });
        }

        ui.add_space(10.0);

        let current = self.status.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.wallpaper.clone());
        let player_state = self.status.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.state);
        let mut to_apply: Option<PathBuf> = None;
        let mut to_delete: Option<PathBuf> = None;
        let mut to_unapply = false;
        // Thumbnail đang nằm trong vùng nhìn thấy (dải ảnh nhỏ + lưới thư viện).
        // Chỉ nạp những cái này sau khi bố cục xong, không nạp cả thư viện mỗi khung hình.
        let mut visible_thumbs: Vec<String> = Vec::new();
        let mut missing_thumbs: Vec<(String, PathBuf)> = Vec::new();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Chiều cao một thẻ, để co bố cục sao cho cửa sổ nhỏ không phải cuộn.
            let n = ((ui.available_width() + 12.0) / 272.0).floor().max(1.0);
            let card_h = (ui.available_width() - 12.0 * (n - 1.0)) / n * 9.0 / 16.0;
            let view_h = ui.clip_rect().height();
            let mut want_add = false;
            if self.lib.is_empty() {
                let bottom = card_h + 130.0;
                if view_h < 351.0 + bottom {
                    ui.add_space((view_h - bottom).max(0.0));
                } else {
                // Giữ đúng khung bố cục như khi đã có video, để ô thêm không nhảy lên trên.
                ui.add_space(130.0);
                ui.label(RichText::new(" ").size(34.0).strong()); // giữ chỗ của tên video
                let line = ui.text_style_height(&egui::TextStyle::Body);
                ui.allocate_space(egui::vec2(1.0, line)); // chỗ của dòng thông số
                ui.allocate_space(egui::vec2(1.0, 33.0)); // chỗ của hàng nút
                ui.add_space(14.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(104.0, 60.0), egui::Sense::hover());
                if let Some(t) = &self.default_bg {
                    let k = t.resolution_vec2().x / t.resolution_vec2().y / (r.width() / r.height());
                    let uv = egui::vec2((1.0 / k).min(1.0), k.min(1.0));
                    egui::Image::new(t).uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), uv)).corner_radius(10.0).paint_at(ui, r);
                }
                ui.painter().rect_stroke(r, 10.0, egui::Stroke::new(2.0, SKY), egui::StrokeKind::Outside);
                ui.add_space(18.0);
                }
                ui.label(RichText::new(tr("Thư viện")).size(18.0).strong());
            }
            let sel = self.selected_path(ui.ctx());
            if let Some(e) = self.lib.iter().find(|e| Some(&e.path) == sel.as_ref()) {
                let active_for_target = if self.settings.target_display >= 0 {
                    self.settings
                        .display_wallpapers
                        .get(&(self.settings.target_display as u32))
                        .map(|s| s.as_str())
                        .or(current.as_deref())
                } else {
                    current.as_deref()
                };
                let is_loaded = active_for_target == Some(e.key.as_str());
                let is_current = is_loaded && player_state != Some(PlayerState::Idle);
                ui.add_space((view_h - 330.0 - card_h).clamp(0.0, 130.0));
                ui.label(RichText::new(&e.name).size(34.0).strong().color(Color32::WHITE));
                if let Ok(h) = &e.header {
                    ui.label(RichText::new(format!("{}×{} · {} · {:.0} FPS · {}", h.width, h.height, h.codec, h.fps, fmt_bytes(e.size))).color(Color32::from_white_alpha(170)));
                }
                ui.horizontal(|ui| {
                    let label = if is_current { tr("Đang dùng") } else if is_loaded { tr("Áp dụng lại") } else { tr("Áp dụng") };
                    if ui.add_enabled(e.header.is_ok() && !is_current && !self.busy && !converting, apply_button(&label, is_current)).clicked() {
                        to_apply = Some(e.path.clone());
                    }
                    if is_loaded && ui.add_enabled(!self.busy, egui::Button::new(tr("Bỏ áp dụng"))).clicked() {
                        to_unapply = true;
                    }
                    if ui.add_enabled(!converting && !self.busy, egui::Button::new(tr("Xóa"))).clicked() {
                        to_delete = Some(e.path.clone());
                    }
                });
                ui.add_space(14.0);
                // Cửa sổ thấp thì ẩn dải ảnh nhỏ (lưới bên dưới đã có đủ).
                if view_h >= 470.0 { egui::ScrollArea::horizontal().id_salt("strip").show(ui, |ui| ui.horizontal(|ui| {
                    for x in &self.lib {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(104.0, 60.0), egui::Sense::click());
                        if ui.is_rect_visible(r) {
                            visible_thumbs.push(x.key.clone());
                            if !self.thumbs.contains_key(&x.key) && !missing_thumbs.iter().any(|(k, _)| k == &x.key) {
                                missing_thumbs.push((x.key.clone(), x.path.clone()));
                            }
                            ui.painter().rect_filled(r, 10.0, SURFACE);
                            if let Some(t) = self.thumbs.get(&x.key) {
                                egui::Image::new(t).corner_radius(10.0).paint_at(ui, r);
                            }
                            if x.path == e.path {
                                ui.painter().rect_stroke(r, 10.0, egui::Stroke::new(2.0, SKY), egui::StrokeKind::Outside);
                            }
                            if resp.on_hover_text(&x.name).clicked() {
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("sel"), x.path.clone()));
                            }
                        }
                    }
                })); }
                ui.add_space(18.0);
                ui.label(RichText::new(tr("Thư viện")).size(18.0).strong());
            }
            let cols = ((ui.available_width() + 12.0) / 272.0).floor().max(1.0);
            let w = ((ui.available_width() - 12.0 * (cols - 1.0)) / cols).floor();
            let size = egui::vec2(w, (w * 9.0 / 16.0).floor());
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            ui.horizontal_wrapped(|ui| {
                for e in &self.lib {
                    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                    let visible = ui.is_rect_visible(rect);
                    if visible {
                        visible_thumbs.push(e.key.clone());
                        if !self.thumbs.contains_key(&e.key) && !missing_thumbs.iter().any(|(k, _)| k == &e.key) {
                            missing_thumbs.push((e.key.clone(), e.path.clone()));
                        }
                    }
                    let is_loaded = current.as_deref() == Some(e.key.as_str());
                    let is_current = is_loaded && player_state != Some(PlayerState::Idle);
                    let can_apply = e.header.is_ok() && !is_current && !self.busy;
                    // Thẻ ngoài vùng nhìn thấy: chỉ giữ chỗ, khỏi vẽ ảnh/chữ và khỏi tạo tooltip.
                    if visible {
                        ui.painter().rect_filled(rect, 14.0, SURFACE);
                        if let Some(t) = self.thumbs.get(&e.key) {
                            // Cắt cho vừa khung 16:9, không bóp méo.
                            let r = t.resolution_vec2().x / t.resolution_vec2().y / (16.0 / 9.0);
                            let uv = egui::vec2((1.0 / r).min(1.0), r.min(1.0));
                            egui::Image::new(t).uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), uv)).corner_radius(14.0).paint_at(ui, rect);
                        }
                        let shade = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 34.0), rect.max);
                        ui.painter().rect_filled(shade, egui::CornerRadius { nw: 0, ne: 0, sw: 14, se: 14 }, Color32::from_black_alpha(150));
                        ui.painter().with_clip_rect(shade).text(shade.left_center() + egui::vec2(12.0, 0.0), egui::Align2::LEFT_CENTER, &e.name, egui::FontId::proportional(14.5), Color32::WHITE);
                        let edge = if is_loaded { egui::Stroke::new(2.0, SKY) } else { egui::Stroke::NONE };
                        ui.painter().rect_stroke(rect, 14.0, edge, egui::StrokeKind::Inside);
                    }
                    let resp = if visible { resp.on_hover_text(e.info.as_str()) } else { resp };
                    if resp.clicked() && can_apply && !converting {
                        to_apply = Some(e.path.clone());
                    }
                    if visible && (is_loaded || ui.rect_contains_pointer(rect)) {
                        let at = |x: f32, width: f32| egui::Rect::from_min_size(rect.min + egui::vec2(x, 8.0), egui::vec2(width, 30.0));
                        let label = if is_current { tr("Đang dùng") } else if is_loaded { tr("Áp dụng lại") } else { tr("Áp dụng") };
                        if ui.place(at(8.0, 110.0), |ui: &mut egui::Ui| ui.add_enabled(can_apply, apply_button(&label, is_current))).clicked() {
                            to_apply = Some(e.path.clone());
                        }
                        if is_loaded && ui.place(at(126.0, 100.0), |ui: &mut egui::Ui| ui.add_enabled(!self.busy, egui::Button::new(tr("Bỏ áp dụng")))).clicked() {
                            to_unapply = true;
                        }
                        if ui.place(at(size.x - 62.0, 54.0), |ui: &mut egui::Ui| ui.add_enabled(!converting && !self.busy, egui::Button::new(tr("Xóa")))).clicked() {
                            to_delete = Some(e.path.clone());
                        }
                    }
                }
                // Ô thêm video luôn nằm cuối lưới, cùng cỡ với thẻ video.
                let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                let can_add = self.job.is_none() && !self.picking && !self.busy;
                let hot = can_add && resp.hovered();
                ui.painter().rect_filled(rect, 14.0, SURFACE);
                ui.painter().rect_stroke(rect, 14.0, egui::Stroke::new(1.0, Color32::from_white_alpha(if hot { 120 } else { 60 })), egui::StrokeKind::Inside);
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("＋ Thêm video…").replace('＋', "+"), egui::FontId::proportional(18.0), if hot { Color32::WHITE } else { MUTED });
                if resp.clicked() && can_add {
                    want_add = true;
                }
            });
            if want_add {
                self.tab = Tab::Library;
                self.pick_file(&ui.ctx().clone());
            }
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button(worker::target_text(&self.settings, self.convert_mode)).on_hover_text(tr("Đổi độ phân giải…")).clicked() {
                    self.tab = Tab::Settings;
                }
                for fps in [15u32, 30, 60, 120, 240] {
                    ui.selectable_value(&mut self.convert_fps, fps, format!("{fps} FPS"));
                }
                if ui.add_enabled(!converting && !self.busy, egui::Button::new(tr("Xóa hết dữ liệu"))).on_hover_text(fmt_bytes(self.cache_bytes)).clicked() {
                    self.confirm_delete_all = true;
                }
            });
        });

        // Cập nhật LRU và chỉ nạp thumbnail còn thiếu cho những thẻ vừa hiển thị.
        // Chỉ đụng hàng LRU khi texture thật sự có (ảnh lỗi không chiếm chỗ cache).
        for key in &visible_thumbs {
            if self.thumbs.contains_key(key) {
                self.touch_lib_thumb(key);
            }
        }
        let mut loaded_thumb = false;
        for (key, path) in &missing_thumbs {
            if self.load_lib_thumb(key, path, &ctx, &visible_thumbs) {
                loaded_thumb = true;
            }
        }
        if loaded_thumb {
            // Ảnh vừa nạp sẽ được vẽ ở khung kế tiếp.
            ctx.request_repaint();
        }

        if let Some(p) = to_apply {
            self.apply(p, &ctx);
        }
        if let Some(p) = to_delete {
            let _ = std::fs::remove_file(p.with_extension("jpg"));
            let key = p.to_string_lossy().into_owned();
            self.thumbs.remove(&key);
            self.thumb_order.retain(|k| k != &key);
            if self.hero_for.as_deref() == Some(p.as_path()) {
                self.hero_thumb = None;
                self.hero_for = None;
            }
            self.delete_one(p, &ctx);
        }
        if to_unapply {
            self.unapply(&ctx);
        }
    }

    /// Nhóm "Độ phân giải chuyển đổi": 720p / 1080p / 2K / 4K / Tùy chọn.
    fn ui_resolution(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(tr("Độ phân giải chuyển đổi")).strong().size(15.0));
        let idle = self.job.is_none();
        ui.add_enabled_ui(idle, |ui| {
            for preset in [ResolutionPreset::P720, ResolutionPreset::P1080, ResolutionPreset::P1440, ResolutionPreset::P2160] {
                let (w, h) = preset.dimensions().unwrap_or((1920, 1080));
                // 720p và 1080p luôn H.264; 2K và 4K lấy codec tối ưu đã chốt trong rwp-compiler.
                let codec = match preset {
                    ResolutionPreset::P720 | ResolutionPreset::P1080 => "H.264",
                    _ => optimal_codec_for_size(w, h).label(),
                };
                ui.radio_value(&mut self.settings.convert_preset, preset, format!("{} ({w}×{h} – {codec})", preset.label()));
            }
            ui.radio_value(&mut self.settings.convert_preset, ResolutionPreset::Custom, tr("Tùy chọn"));

            if self.settings.convert_preset == ResolutionPreset::Custom {
                ui.indent("custom_resolution", |ui| {
                    ui.checkbox(&mut self.settings.custom_native, tr("Giữ kích thước gốc của video nguồn"));
                    if !self.settings.custom_native {
                        ui.horizontal(|ui| {
                            size_input(ui, &tr("Rộng"), &mut self.settings.custom_width);
                            ui.label(RichText::new("×").size(18.0).color(MUTED));
                            size_input(ui, &tr("Cao"), &mut self.settings.custom_height);
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Codec:");
                        ui.radio_value(&mut self.settings.custom_codec, CustomCodec::Auto, tr("Tự động (tối ưu)"));
                        ui.radio_value(&mut self.settings.custom_codec, CustomCodec::H264, "H.264");
                        ui.radio_value(&mut self.settings.custom_codec, CustomCodec::Hevc, "H.265");
                    });
                });
            }
        });
        if !idle {
            ui.label(RichText::new(tr("Đang chuyển đổi, chưa đổi được độ phân giải.")).small().color(MUTED));
        }
    }

    fn set_hotkey(&mut self, which: u8, combo: String) {
        if which == 0 {
            self.settings.hotkey_next = combo;
        } else {
            self.settings.hotkey_prev = combo;
        }
    }

    /// Một dòng gán phím tắt: nút hiện tổ hợp đang dùng; bấm rồi nhấn tổ hợp mới để ghi.
    fn ui_hotkey_row(&mut self, ui: &mut egui::Ui, label: String, which: u8) {
        let current = if which == 0 { self.settings.hotkey_next.clone() } else { self.settings.hotkey_prev.clone() };
        let recording = self.recording_hotkey == Some(which);
        let mut clear = false;
        let mut toggle = false;
        ui.horizontal(|ui| {
            ui.label(label);
            let text = if recording {
                tr("Nhấn tổ hợp phím…")
            } else if current.is_empty() {
                tr("Chưa đặt")
            } else {
                current.clone()
            };
            if ui.button(RichText::new(text).monospace()).clicked() {
                toggle = true;
            }
            if !current.is_empty() && ui.small_button(tr("Xóa")).clicked() {
                clear = true;
            }
        });
        if toggle {
            self.recording_hotkey = if recording { None } else { Some(which) };
        }
        if clear {
            self.set_hotkey(which, String::new());
        }
        if self.recording_hotkey == Some(which) {
            let captured = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, m)) = captured {
                if key == egui::Key::Escape {
                    self.recording_hotkey = None;
                } else if let Some(name) = hotkey_key_name(key) {
                    // Phím thường phải kèm Ctrl/Alt/Shift để không chiếm phím toàn hệ thống; F1–F12 đứng một mình được.
                    let is_fn = name.len() > 1 && name.starts_with('F') && name[1..].chars().all(|c| c.is_ascii_digit());
                    if m.ctrl || m.alt || m.shift || is_fn {
                        let mut parts: Vec<&str> = Vec::new();
                        if m.ctrl {
                            parts.push("Ctrl");
                        }
                        if m.alt {
                            parts.push("Alt");
                        }
                        if m.shift {
                            parts.push("Shift");
                        }
                        parts.push(name);
                        self.set_hotkey(which, parts.join("+"));
                        self.recording_hotkey = None;
                    }
                }
            }
        }
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let before = self.settings.clone();

        let mut pick_lang: Option<Lang> = None;
        section(ui, |ui| {
            ui.label(RichText::new(tr("Ngôn ngữ")).strong().size(16.0));
            let cur = i18n::get();
            egui::ComboBox::from_id_salt("language").selected_text(cur.native_name()).show_ui(ui, |ui| {
                for l in i18n::ALL {
                    if ui.selectable_label(l == cur, l.native_name()).clicked() {
                        pick_lang = Some(l);
                    }
                }
            });
        });
        if let Some(l) = pick_lang {
            self.change_language(l, &ctx);
        }
        section(ui, |ui| {
            ui.label(RichText::new(tr("Tốc độ khung hình phát")).strong().size(16.0));
            ui.horizontal(|ui| {
                for fps in [15u32, 30, 60, 120, 240] {
                    ui.radio_value(&mut self.settings.fps, fps, format!("{fps} FPS"));
                }
            });
        });
        section(ui, |ui| self.ui_resolution(ui));
        section(ui, |ui| {
            ui.label(RichText::new(tr("Tự dừng cứng (Hard Pause) – nhả GPU và tệp")).strong().size(16.0));
            ui.checkbox(&mut self.settings.pause_on_fullscreen, tr("Khi có ứng dụng toàn màn hình (game, video)"));
            ui.checkbox(&mut self.settings.pause_on_maximized, tr("Khi có cửa sổ đang phóng to (maximized)"));
            ui.checkbox(&mut self.settings.pause_on_battery, tr("Khi laptop dùng pin (rút sạc)"));
        });
        section(ui, |ui| {
            ui.label(RichText::new(tr("Hệ thống")).strong().size(16.0));
            let mons = crate::sys::list_monitors();
            ui.horizontal(|ui| {
                ui.label(tr("Màn hình hiển thị:"));
                let cur_label = if self.settings.target_display < 0 {
                    if mons.len() >= 2 {
                        format!("{} ({} {})", tr("Cả hai / Tất cả"), mons.len(), tr("màn hình"))
                    } else {
                        tr("Tất cả màn hình").to_string()
                    }
                } else {
                    let idx = self.settings.target_display as usize;
                    if let Some(m) = mons.get(idx) {
                        format!("Display {} ({}×{})", idx + 1, m.width, m.height)
                    } else {
                        format!("Display {}", idx + 1)
                    }
                };
                egui::ComboBox::from_id_salt("display_target").selected_text(cur_label).show_ui(ui, |ui| {
                    let all_lbl = if mons.len() >= 2 {
                        format!("{} ({} {})", tr("Cả hai / Tất cả"), mons.len(), tr("màn hình"))
                    } else {
                        tr("Tất cả màn hình").to_string()
                    };
                    if ui.selectable_label(self.settings.target_display < 0, all_lbl).clicked() {
                        self.settings.target_display = -1;
                        self.settings.sync_all_monitors = true;
                    }
                    for (i, m) in mons.iter().enumerate() {
                        let name_tag = if m.label.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", m.label)
                        };
                        let state_tag = if m.is_mirrored {
                            format!(" ({})", tr("Nhân bản"))
                        } else if m.is_primary {
                            format!(" · {}", tr("Chính"))
                        } else {
                            String::new()
                        };
                        let lbl = format!("Display {} · {}×{}{}{}", i + 1, m.width, m.height, name_tag, state_tag);
                        if ui.selectable_label(self.settings.target_display == i as i32, lbl).clicked() {
                            self.settings.target_display = i as i32;
                            self.settings.sync_all_monitors = false;
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(tr("Hướng video:"));
                let orient_lbl = match self.settings.video_orientation.as_str() {
                    "landscape" => tr("Nằm ngang (0°)"),
                    "rot90" => tr("Xoay 90° (dọc phải)"),
                    "rot180" => tr("Xoay 180° (ngược)"),
                    "rot270" => tr("Xoay 270° (dọc trái)"),
                    _ => tr("Tự động"),
                };
                egui::ComboBox::from_id_salt("video_orientation").selected_text(orient_lbl).show_ui(ui, |ui| {
                    for (val, lbl) in [
                        ("auto", tr("Tự động")),
                        ("landscape", tr("Nằm ngang (0°)")),
                        ("rot90", tr("Xoay 90° (dọc phải)")),
                        ("rot180", tr("Xoay 180° (ngược)")),
                        ("rot270", tr("Xoay 270° (dọc trái)")),
                    ] {
                        if ui.selectable_label(self.settings.video_orientation == val, lbl).clicked() {
                            self.settings.video_orientation = val.to_string();
                        }
                    }
                });
                ui.add_space(10.0);
                ui.label(tr("Tỷ lệ:"));
                let fit_lbl = match self.settings.video_fit.as_str() {
                    "fit" => tr("Vừa khung (Fit)"),
                    "stretch" => tr("Kéo dãn (Stretch)"),
                    _ => tr("Phủ kín (Cover)"),
                };
                egui::ComboBox::from_id_salt("video_fit").selected_text(fit_lbl).show_ui(ui, |ui| {
                    for (val, lbl) in [
                        ("fill", tr("Phủ kín (Cover)")),
                        ("fit", tr("Vừa khung (Fit)")),
                        ("stretch", tr("Kéo dãn (Stretch)")),
                    ] {
                        if ui.selectable_label(self.settings.video_fit == val, lbl).clicked() {
                            self.settings.video_fit = val.to_string();
                        }
                    }
                });
            });
            ui.checkbox(&mut self.settings.sync_all_monitors, tr("Đồng bộ hình nền trên tất cả màn hình"));
            ui.checkbox(&mut self.settings.autostart, tr("Khởi động nền động cùng Windows"));
            ui.checkbox(&mut self.settings.check_updates, tr("Tự kiểm tra bản cập nhật (mỗi ngày một lần)"));
            ui.horizontal(|ui| {
                if ui.button(tr("Mở thư mục cache")).clicked() {
                    let _ = std::process::Command::new("explorer").arg(paths::cache_dir()).spawn();
                }
            });
        });
        section(ui, |ui| {
            ui.label(RichText::new(tr("Màn hình khóa")).strong().size(16.0));
            if ui.add_enabled(!self.picking_lock, egui::Button::new(tr("Chọn ảnh làm màn hình khóa…"))).clicked() {
                self.pick_lock_image(&ctx);
            }
            if self.picking_lock {
                ui.label(RichText::new(tr("Đang mở hộp chọn ảnh…")).small().color(MUTED));
            }
        });

        section(ui, |ui| {
            ui.label(RichText::new(tr("Giao diện")).strong().size(16.0));
            ui.horizontal(|ui| {
                ui.color_edit_button_srgb(&mut self.settings.bg_color);
                ui.label(tr("Màu nền"));
                ui.add_space(12.0);
                ui.color_edit_button_srgb(&mut self.settings.text_color);
                ui.label(tr("Màu chữ"));
                ui.add_space(12.0);
                if ui.button(tr("Màu mặc định")).clicked() {
                    self.settings.bg_color = rwp_common::settings::DEFAULT_BG_COLOR;
                    self.settings.text_color = rwp_common::settings::DEFAULT_TEXT_COLOR;
                }
            });
        });
        section(ui, |ui| {
            ui.label(RichText::new(tr("Phím tắt đổi hình nền")).strong().size(16.0));
            ui.label(
                RichText::new(tr("Đổi hình nền ngay cả khi không mở Studio. Bấm nút rồi nhấn tổ hợp phím mới; Esc để hủy."))
                    .small()
                    .color(MUTED),
            );
            self.ui_hotkey_row(ui, tr("Hình nền kế tiếp"), 0);
            self.ui_hotkey_row(ui, tr("Hình nền trước đó"), 1);
        });

        if self.settings != before {
            self.settings_dirty = true;
        }
        // Đang kéo ô số bằng chuột thì chờ nhả chuột rồi mới ghi, tránh ghi đĩa mỗi khung hình.
        if self.settings_dirty && !ui.input(|i| i.pointer.any_down()) {
            self.settings_dirty = false;
            let auto_changed = self.settings.autostart != before.autostart;
            self.commit_settings(auto_changed, &ctx);
        }

        if let Some((text, is_err)) = self.notice.clone() {
            ui.add_space(10.0);
            let color = if is_err { Color32::from_rgb(240, 110, 100) } else { Color32::from_rgb(120, 210, 150) };
            ui.colored_label(color, text);
        }

        ui.add_space(18.0);
        ui.separator();
    }

    fn ui_confirm_delete_all(&mut self, ctx: &egui::Context) {
        if !self.confirm_delete_all {
            return;
        }
        let mut close = false;
        let mut confirm = false;
        egui::Window::new(tr("Xóa hết dữ liệu?"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(trf(
                    "Sẽ dừng hình nền hiện tại và xóa toàn bộ {0} tệp .rwp ({1}).",
                    &[self.lib.len().to_string(), fmt_bytes(self.cache_bytes)],
                ));
                ui.label(tr("Hành động này không thể hoàn tác."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let del = egui::Button::new(RichText::new(tr("Xóa hết")).color(Color32::WHITE).strong())
                        .fill(Color32::from_rgb(190, 45, 45));
                    if ui.add(del).clicked() {
                        confirm = true;
                    }
                    if ui.button(tr("Hủy")).clicked() {
                        close = true;
                    }
                });
            });
        if confirm {
            self.confirm_delete_all = false;
            self.delete_all(ctx);
        } else if close {
            self.confirm_delete_all = false;
        }
    }
}

impl eframe::App for StudioApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.settings.text_color != rwp_common::settings::DEFAULT_TEXT_COLOR {
            let [r, g, b] = self.settings.text_color;
            ui.visuals_mut().override_text_color = Some(Color32::from_rgb(r, g, b));
        }
        self.paint_backdrop(ui);
        resize_edges(ui);
        let ctx = ui.ctx().clone();
        self.drain_messages(&ctx);

        egui::Panel::top("tabs").frame(bar()).show_separator_line(false).show(ui, |ui| {
            // Đăng ký trước các nút để nút vẫn được ưu tiên bấm.
            let area = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(ui.max_rect().width(), 54.0));
            let drag = ui.interact(area, egui::Id::unique("drag"), egui::Sense::click_and_drag());
            if drag.double_clicked() {
                let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
            } else if drag.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            ui.add_space(10.0);
            let total = ui.max_rect().width();
            let widths = egui::Id::unique("bar_widths");
            let (tabs_w, right_w): (f32, f32) = ui.data(|d| d.get_temp(widths)).unwrap_or((400.0, 300.0));
            let mut new_w = (tabs_w, right_w);
            let mut one_row = true;
            ui.horizontal(|ui| {
                // Ảnh logo chỉ hiện 32×32 điểm ảnh: dùng bản thu nhỏ 64×64 (đủ nét trên màn hình 2x)
                // thay vì đưa cả ảnh 256×256 lên GPU.
                let tex = self.logo.get_or_insert_with(|| ui.ctx().load_texture("logo",
                    egui::ColorImage::from_rgba_unmultiplied([ICON_UI_W as usize, ICON_UI_H as usize], include_bytes!("../icon_ui.rgba")), egui::TextureOptions::LINEAR));
                ui.image((tex.id(), egui::vec2(32.0, 32.0)));
                ui.label(RichText::new("Sky Wallpaper").size(22.0).strong());
                // Tab chỉ nằm cùng hàng khi đủ chỗ, không thì xuống hàng dưới.
                let left = ui.min_rect().width();
                one_row = left + tabs_w + right_w + 40.0 <= total;
                if one_row {
                    let room = total - left - tabs_w - right_w - 24.0;
                    ui.add_space(((total - tabs_w) / 2.0 - left).min(room).max(16.0));
                    new_w.0 = self.ui_tabs(ui);
                }
                new_w.1 = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                    for (icon, cmd) in [("✕", egui::ViewportCommand::Close), ("□", egui::ViewportCommand::Maximized(!max)), ("–", egui::ViewportCommand::Minimized(true))] {
                        if ui.add(egui::Button::new(icon).frame(false).min_size(egui::vec2(30.0, 30.0))).clicked() {
                            ui.ctx().send_viewport_cmd(cmd);
                        }
                    }
                    let can_add = self.job.is_none() && !self.picking && !self.busy;
                    let plus = egui::Button::new(RichText::new("+").size(18.0)).min_size(egui::vec2(34.0, 34.0));
                    if ui.add_enabled(can_add, plus).on_hover_text(tr("＋ Thêm video…").replace('＋', "+")).clicked() {
                        self.tab = Tab::Library;
                        self.pick_file(&ui.ctx().clone());
                    }
                    self.ui_account(ui);
                }).response.rect.width();
            });
            if !one_row {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(((total - tabs_w) / 2.0).max(0.0));
                    new_w.0 = self.ui_tabs(ui);
                });
            }
            // Bề rộng đo được dùng cho khung hình sau (đổi ngôn ngữ, tên dài, nút cập nhật).
            if new_w != (tabs_w, right_w) {
                ui.data_mut(|d| d.insert_temp(widths, new_w));
                ui.ctx().request_repaint();
            }
            ui.add_space(6.0);
        });

        // rwp-player đang chạy có phải đúng bản nằm cạnh Studio này không (sau khi khởi động lại máy,
        // Windows có thể chạy bản cũ do mục "Khởi động cùng Windows" trỏ tới).
        let player_note: Option<String> = match &self.status {
            Some(Ok(s)) if !crate::sys::is_own_player(&s.exe) => Some(if s.exe.is_empty() {
                tr("rwp-player đang chạy là bản cũ (không báo đường dẫn), có thể không phát được H.265.")
            } else {
                trf("rwp-player đang chạy từ {0}, khác bản nằm cạnh Studio này, có thể không phát được H.265.", &[s.exe.to_string()])
            }),
            _ => None,
        };
        let mut do_restart_player = false;

        egui::Panel::bottom("status").frame(bar()).show_separator_line(false).show(ui, |ui| {
            let (text, color) = self.status_text();
            ui.add_space(4.0);
            // Thanh điều khiển màn hình / hướng video / tỷ lệ nằm gọn ở phía dưới (trên thanh trạng thái).
            if self.tab == Tab::Library {
                let before_quick = self.settings.clone();
                let mons = crate::sys::list_monitors();
                let mirrored = mons.iter().any(|m| m.is_mirrored);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(tr("Màn hình:")).strong().small());
                    let cur_label = if self.settings.target_display < 0 {
                        if mons.len() >= 2 {
                            format!("{} ({})", tr("Cả hai / Tất cả"), mons.len())
                        } else {
                            tr("Tất cả màn hình")
                        }
                    } else {
                        let idx = self.settings.target_display as usize;
                        if let Some(m) = mons.get(idx) {
                            if m.label.is_empty() {
                                format!("Display {} ({}×{})", idx + 1, m.width, m.height)
                            } else {
                                format!("Display {} · {} ({}×{})", idx + 1, m.label, m.width, m.height)
                            }
                        } else {
                            format!("Display {}", idx + 1)
                        }
                    };
                    egui::ComboBox::from_id_salt("main_display_target")
                        .selected_text(cur_label)
                        .show_ui(ui, |ui| {
                            let all_lbl = if mons.len() >= 2 {
                                format!("{} ({})", tr("Cả hai / Tất cả"), mons.len())
                            } else {
                                tr("Tất cả màn hình")
                            };
                            if ui.selectable_label(self.settings.target_display < 0, all_lbl).clicked() {
                                self.settings.target_display = -1;
                                self.settings.sync_all_monitors = true;
                                self.settings.display_wallpapers.clear();
                            }
                            for (i, m) in mons.iter().enumerate() {
                                let name_tag = if m.label.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · {}", m.label)
                                };
                                let state_tag = if m.is_mirrored {
                                    format!(" ({})", tr("Nhân bản"))
                                } else if m.is_primary {
                                    format!(" · {}", tr("Chính"))
                                } else {
                                    String::new()
                                };
                                let lbl = format!("Display {} · {}×{}{}{}", i + 1, m.width, m.height, name_tag, state_tag);
                                if ui.selectable_label(self.settings.target_display == i as i32, lbl).clicked() {
                                    // Preserve existing wallpaper on every other display so selecting Display 1/2 never wipes it!
                                    if let Some(prev) = self.settings.current_wallpaper.clone() {
                                        for k in 0..mons.len() {
                                            self.settings
                                                .display_wallpapers
                                                .entry(k as u32)
                                                .or_insert_with(|| prev.clone());
                                        }
                                    }
                                    self.settings.target_display = i as i32;
                                    self.settings.sync_all_monitors = false;
                                }
                            }
                        });

                    ui.add_space(8.0);
                    ui.label(RichText::new(tr("Hướng:")).strong().small());
                    let orient_lbl = match self.settings.video_orientation.as_str() {
                        "landscape" => tr("Nằm ngang"),
                        "rot90" => tr("Xoay 90°"),
                        "rot180" => tr("Xoay 180°"),
                        "rot270" => tr("Xoay 270°"),
                        _ => tr("Tự động"),
                    };
                    egui::ComboBox::from_id_salt("main_video_orientation")
                        .selected_text(orient_lbl)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("auto", tr("Tự động")),
                                ("landscape", tr("Nằm ngang (0°)")),
                                ("rot90", tr("Xoay 90° (dọc phải)")),
                                ("rot180", tr("Xoay 180° (ngược)")),
                                ("rot270", tr("Xoay 270° (dọc trái)")),
                            ] {
                                if ui.selectable_label(self.settings.video_orientation == val, lbl).clicked() {
                                    self.settings.video_orientation = val.to_string();
                                }
                            }
                        });

                    ui.add_space(8.0);
                    ui.label(RichText::new(tr("Tỷ lệ:")).strong().small());
                    let fit_lbl = match self.settings.video_fit.as_str() {
                        "fit" => tr("Vừa khung"),
                        "stretch" => tr("Kéo dãn"),
                        _ => tr("Phủ kín"),
                    };
                    egui::ComboBox::from_id_salt("main_video_fit")
                        .selected_text(fit_lbl)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("fill", tr("Phủ kín (Cover)")),
                                ("fit", tr("Vừa khung (Fit)")),
                                ("stretch", tr("Kéo dãn (Stretch)")),
                            ] {
                                if ui.selectable_label(self.settings.video_fit == val, lbl).clicked() {
                                    self.settings.video_fit = val.to_string();
                                }
                            }
                        });

                    if mirrored {
                        ui.add_space(8.0);
                        if ui.small_button(tr("Tách 2 màn (Extend)"))
                            .on_hover_text(tr("Windows đang nhân bản 2 màn hình. Bấm để mở rộng thành 2 màn hình độc lập."))
                            .clicked()
                        {
                            let _ = std::process::Command::new("DisplaySwitch.exe").arg("/extend").spawn();
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(tr("Mở cache")).clicked() {
                            let _ = std::process::Command::new("explorer").arg(paths::cache_dir()).spawn();
                        }
                        if ui.small_button(tr("Phím tắt")).on_hover_text(tr("Phím tắt đổi hình nền")).clicked() {
                            self.tab = Tab::Settings;
                        }
                    });
                });
                if self.settings != before_quick {
                    self.settings_dirty = true;
                    let _ = self.settings.save();
                    let s = self.settings.clone();
                    std::thread::spawn(move || {
                        let _ = worker::push_settings(&s);
                    });
                }
                ui.add_space(3.0);
            }
            if let Some(note) = &player_note {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(230, 120, 90), note);
                    if ui.add_enabled(!self.busy, egui::Button::new(tr("Chạy lại bằng bản này"))).clicked() {
                        do_restart_player = true;
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.colored_label(color, "●");
                ui.label(text);
                let not_running = matches!(&self.status, Some(Err(_)));
                if not_running && ui.small_button(tr("Khởi động rwp-player")).clicked() {
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = worker::ensure_player() {
                            let _ = tx.send(UiMsg::Info(Err(e)));
                        }
                    });
                }
            });
            ui.add_space(4.0);
        });

        if let Some(code) = self.login_code.clone() {
            egui::Window::new(tr("Đăng nhập GitHub")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(&ctx, |ui| {
                ui.label(tr("Nhập mã này trên trang GitHub vừa mở (đã chép sẵn):"));
                ui.label(RichText::new(code).size(30.0).strong().monospace());
                if ui.button(tr("Mở trang GitHub")).clicked() {
                    crate::sys::open_url("https://github.com/login/device");
                }
                if ui.button(tr("Ẩn")).clicked() {
                    self.login_code = None;
                }
            });
        }

        self.ui_terms(&ctx);
        self.ui_submit_name(&ctx);

        let middle = egui::Frame::new().inner_margin(18.0);
        egui::CentralPanel::default().frame(middle).show(ui, |ui| match self.tab {
            Tab::Library => self.ui_library(ui),
            Tab::WeImport => self.ui_we_import(ui),
            Tab::Samples => self.ui_samples(ui),
            Tab::Profile => {
                if let Some((text, is_err)) = &self.notice {
                    let color = if *is_err { Color32::from_rgb(240, 110, 100) } else { Color32::from_rgb(120, 210, 150) };
                    ui.colored_label(color, text);
                }
                self.ui_profile(ui);
            }
            Tab::Settings => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.ui_settings(ui));
            }
        });

        self.ui_confirm_delete_all(&ctx);

        if do_restart_player {
            self.restart_player(&ctx);
        }
        // Vẽ thêm một khung sau ~1,5 giây kể từ khung đầu để driver nhả buffer tạm (ảnh nền, font...);
        // sau đó Studio nghỉ hẳn, không vẽ lại mỗi giây khi trạng thái player không đổi.
        // Hẹn giờ từ khung đầu (không phải lúc tạo app) để máy khởi động chậm vẫn có khung dọn dẹp.
        if !self.settled {
            let now = Instant::now();
            let until = *self.settle_until.get_or_insert(now + Duration::from_millis(1500));
            if now >= until {
                self.settled = true;
                self.settle_until = None;
            } else {
                ctx.request_repaint_after(until - now);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Đang chuyển đổi mà đóng cửa sổ: hủy và đợi (tối đa 3 giây) để file dở được xóa sạch.
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::SeqCst);
            let t0 = Instant::now();
            while !job.done.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}
