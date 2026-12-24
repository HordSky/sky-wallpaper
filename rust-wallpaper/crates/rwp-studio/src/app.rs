//! Giao diện egui: tab Thư viện + tab Cài đặt + thanh trạng thái.

use rwp_common::i18n::{self, tr, trf, Lang};
use crate::online::{self, Sample};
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
    Samples,
    Profile,
    Settings,
}

struct LibEntry {
    path: PathBuf,
    name: String,
    header: Result<Meta, String>,
    size: u64,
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
    Downloaded(Result<PathBuf, String>),
    Thumb(String, Vec<u8>),
    Submitted(Result<(), String>),
    Status(Result<StatusInfo, String>),
    Picked(Option<PathBuf>),
    /// Kết quả chuyển đổi và ghi chú (nếu có).
    ConvertDone(Result<Converted, CompileError>, Option<String>),
    Applied(Result<PathBuf, String>),
    Info(Result<String, String>),
    /// Kết quả đặt ảnh màn hình khóa. Chuỗi `Ok` rỗng = người dùng bấm Hủy, không hiện thông báo.
    LockImageSet(Result<String, String>),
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
    profile: Option<(String, Result<online::Profile, String>, Option<egui::TextureHandle>)>,
    logging_in: bool,
    samples: Option<Result<Vec<Sample>, String>>,
    downloading: bool,
    thumbs: std::collections::HashMap<String, egui::TextureHandle>,
    /// Ba ô cam kết khi cửa sổ điều khoản đang mở.
    terms: Option<[bool; 3]>,
    submitting: bool,
    /// Video đã chọn để gửi và tên đang gõ.
    submit_draft: Option<(PathBuf, String)>,
    update: Option<String>,
    updating: bool,
    tx: Sender<UiMsg>,
    rx: Receiver<UiMsg>,
}

const NIGHT: Color32 = Color32::from_rgb(12, 12, 13);
const SURFACE: Color32 = Color32::from_rgb(24, 24, 26);
const SKY: Color32 = Color32::from_rgb(225, 225, 230);

const FIELD: Color32 = Color32::from_rgb(8, 8, 9);
const LINE: Color32 = Color32::from_rgb(60, 60, 64);
const MUTED: Color32 = Color32::from_rgb(158, 158, 164);

fn bar() -> egui::Frame {
    egui::Frame::new().fill(SURFACE).inner_margin(egui::Margin::symmetric(18, 4))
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
    let line = if active { SKY } else { LINE };
    egui::Frame::new().fill(SURFACE).stroke(egui::Stroke::new(if active { 2.0 } else { 1.0 }, line)).corner_radius(12.0).inner_margin(14.0)
}

/// Nạp phông Windows. Segoe UI phủ Latin/Việt/Cyrillic/Hy Lạp/Ả Rập; chữ Hán, Nhật, Hàn và
/// Devanagari cần phông riêng nên chỉ nạp khi đúng ngôn ngữ đó đang dùng (đỡ tốn RAM).
fn setup_fonts(ctx: &egui::Context, lang: Lang) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut wanted: Vec<(&str, Vec<&str>)> =
        vec![("segoeui", vec!["segoeui.ttf"]), ("seguisym", vec!["seguisym.ttf"])];
    match lang {
        Lang::Zh => wanted.push(("cjk", vec!["msyh.ttc", "msyh.ttf", "simsun.ttc"])),
        Lang::Ja => wanted.push(("cjk", vec!["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"])),
        Lang::Ko => wanted.push(("cjk", vec!["malgun.ttf", "gulim.ttc"])),
        Lang::Hi => wanted.push(("indic", vec!["Nirmala.ttf", "Nirmala.ttc", "NirmalaUI.ttf"])),
        _ => {}
    }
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
    ctx.set_fonts(fonts);
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let lang = i18n::resolve(&AppSettings::load().language);
        i18n::set(lang);
        setup_fonts(&cc.egui_ctx, lang);
        let mut v = egui::Visuals::dark();
        v.panel_fill = NIGHT;
        v.window_fill = SURFACE;
        v.selection.bg_fill = Color32::from_rgb(70, 70, 76);
        v.selection.stroke.color = Color32::WHITE;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.corner_radius = 8.0.into();
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(34, 34, 37);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(46, 46, 50);
        v.extreme_bg_color = FIELD;
        v.widgets.inactive.bg_fill = FIELD;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, LINE);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, SKY);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.5, SKY);
        v.window_corner_radius = 14.0.into();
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

        // Luồng thăm dò trạng thái daemon (và khởi chạy ngầm nếu chưa chạy).
        {
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                if let Err(e) = worker::ensure_player() {
                    let _ = tx.send(UiMsg::Info(Err(e)));
                }
                loop {
                    let r = worker::get_status().map_err(|e| e.to_string());
                    if tx.send(UiMsg::Status(r)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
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
            profile: None,
            logging_in: false,
            samples: None,
            downloading: false,
            thumbs: Default::default(),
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
                LibEntry { name: worker::file_label(&p), path: p, header, size }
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
            done.store(true, Ordering::SeqCst);
            let _ = tx.send(UiMsg::ConvertDone(res, note));
            ctx.request_repaint();
        });
    }

    fn apply(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let r = worker::apply_wallpaper(&path, &settings).map(|_| path);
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
                    let texture = r.as_ref().ok().and_then(|p| image::load_from_memory(&p.avatar).ok()).map(|img| {
                        let img = img.to_rgba8();
                        let size = [img.width() as usize, img.height() as usize];
                        ctx.load_texture("avatar", egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR)
                    });
                    self.profile = Some((login, r, texture));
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
                            self.user = Some(name);
                            if matches!(self.notice, Some((_, true))) {
                                self.notice = None;
                            }
                        }
                        Err(e) => self.set_notice(e, true),
                    }
                }
                UiMsg::Samples(r) => {
                    let urls: Vec<String> = r.iter().flatten().map(|s| s.thumb.clone()).filter(|u| u.starts_with("https://github.com/")).collect();
                    self.samples = Some(r);
                    self.spawn(ctx, move |tx, ctx| {
                        for url in urls {
                            if let Some(bytes) = online::image_bytes(&url) {
                                let _ = tx.send(UiMsg::Thumb(url, bytes));
                                ctx.request_repaint();
                            }
                        }
                    });
                }
                UiMsg::Thumb(url, bytes) => {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let img = img.to_rgba8();
                        let size = [img.width() as usize, img.height() as usize];
                        let tex = ctx.load_texture(url.clone(), egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR);
                        self.thumbs.insert(url, tex);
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

    fn ui_profile(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(login) = self.user.clone() else {
            ui.label(tr("Đăng nhập để xem hồ sơ."));
            if ui.add_enabled(!self.logging_in, egui::Button::new(tr("Đăng nhập GitHub"))).clicked() {
                self.start_login(&ctx);
            }
            return;
        };
        if self.profile.as_ref().is_none_or(|p| p.0 != login) {
            // Đánh dấu trước để chỉ tải một lần.
            self.profile = Some((login.clone(), Ok(Default::default()), None));
            let who = login.clone();
            self.spawn(&ctx, move |tx, _| {
                let r = online::profile(&who);
                let _ = tx.send(UiMsg::Profile(who, r));
            });
        }
        let Some((_, data, texture)) = &self.profile else { return };
        let mut sign_out = false;
        let mut reload = false;
        card(false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if let Some(t) = texture {
                    ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(72.0, 72.0)).corner_radius(36.0));
                }
                ui.vertical(|ui| {
                    if let Ok(p) = data {
                        if !p.name.is_empty() {
                            ui.label(RichText::new(&p.name).strong().size(18.0));
                        }
                    }
                    ui.label(RichText::new(format!("@{login}")).color(MUTED));
                    if ui.link(tr("Mở trang GitHub")).clicked() {
                        crate::sys::open_url(&format!("https://github.com/{login}"));
                    }
                });
            });
            if let Err(e) = data {
                ui.colored_label(Color32::from_rgb(240, 110, 100), trf("Không tải được hồ sơ: {0}", &[e.clone()]));
                reload = ui.button(tr("Thử lại")).clicked();
            }
            ui.separator();
            ui.label(trf("Hình nền trong thư viện: {0}", &[self.lib.len().to_string()]));
            sign_out = ui.button(tr("Đăng xuất")).clicked();
        });
        if reload {
            self.profile = None;
        }
        if sign_out {
            online::logout();
            self.user = None;
            self.profile = None;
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
            }
            send = ui.add_enabled(!self.submitting, apply_button(&tr("Gửi video của bạn"), false)).clicked();
            if self.submitting {
                ui.spinner();
            }
        });
        if send {
            self.start_submit(&ctx);
        }
        let list = match &self.samples {
            Some(Ok(list)) => list.clone(),
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), trf("Không tải được danh sách: {0}", &[e.clone()]));
                return;
            }
            None => {
                // Đặt danh sách rỗng ngay để chỉ tải một lần.
                self.samples = Some(Ok(Vec::new()));
                self.spawn(&ctx, |tx, _| {
                    let _ = tx.send(UiMsg::Samples(online::samples()));
                });
                return;
            }
        };
        if list.is_empty() {
            ui.label(RichText::new(tr("Chưa có video mẫu.")).color(MUTED));
        }
        let busy = self.downloading || self.job.is_some();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for s in &list {
                    card(false).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(220.0);
                            let size = egui::vec2(220.0, 124.0);
                            match self.thumbs.get(&s.thumb) {
                                Some(t) => {
                                    ui.add(egui::Image::new(t).fit_to_exact_size(size).corner_radius(8.0));
                                }
                                None => {
                                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                    ui.painter().rect_filled(rect, 8.0, Color32::from_black_alpha(90));
                                }
                            }
                            ui.add(egui::Label::new(RichText::new(&s.name).strong()).truncate());
                            let by = if s.author.is_empty() { s.license.clone() } else { format!("@{}", s.author) };
                            ui.label(RichText::new(by).small().color(MUTED));
                            if ui.add_enabled(!busy, apply_button(&tr("Thêm"), false)).clicked() {
                                if self.user.is_none() {
                                    self.set_notice(tr("Hãy đăng nhập GitHub để thêm video mẫu."), false);
                                    self.start_login(&ctx);
                                } else {
                                    self.downloading = true;
                                    let sample = s.clone();
                                    self.spawn(&ctx, move |tx, _| {
                                        let _ = tx.send(UiMsg::Downloaded(online::download_sample(&sample)));
                                    });
                                }
                            }
                        });
                    });
                }
            });
        });
        if self.downloading {
            ui.label(tr("Đang tải…"));
        }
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

    fn ui_library(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let converting = self.job.is_some();

        ui.horizontal_wrapped(|ui| {
            let can_add = !converting && !self.picking && !self.busy;
            if ui.add_enabled(can_add, egui::Button::new(RichText::new(tr("＋ Thêm video…")).size(15.0).strong().color(NIGHT)).fill(SKY).min_size(egui::vec2(170.0, 38.0))).clicked() {
                self.pick_file(&ctx);
            }
            ui.separator();
            ui.label(RichText::new(tr("Định dạng: Video GPU (H.264 / H.265)")).color(MUTED));
            ui.separator();
            ui.label(tr("FPS tối đa:"));
            ui.add_enabled_ui(!converting, |ui| {
                for fps in [15u32, 30, 60] {
                    ui.radio_value(&mut self.convert_fps, fps, fps.to_string());
                }
            });
        });
        let target = worker::target_text(&self.settings, self.convert_mode);
        let per_sec = worker::bytes_per_sec(&self.settings, self.convert_mode, self.convert_fps)
            .map_or_else(|| tr("tùy kích thước video"), |b| trf("khoảng {0}", &[fmt_bytes(b)]));
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(trf("Đích: {0}", &[target.clone()])).strong());
            if ui.small_button(tr("Đổi độ phân giải…")).clicked() {
                self.tab = Tab::Settings;
            }
        });
        ui.label(
            RichText::new(trf(
                "Video bất kỳ Windows giải mã được, bỏ âm thanh. Player giải mã bằng GPU; video phải cùng tỉ lệ khung hình với đích, khác tỉ lệ sẽ báo lỗi. Mỗi giây video chiếm {0} ổ cứng.",
                &[per_sec],
            ))
            .small()
            .color(MUTED),
        );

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
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new(trf("Dung lượng ổ cứng đang dùng: {0}", &[fmt_bytes(self.cache_bytes)])).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can = !converting && !self.busy;
                let btn = egui::Button::new(RichText::new(tr("Xóa hết dữ liệu")).color(Color32::WHITE).strong())
                    .fill(Color32::from_rgb(190, 45, 45));
                if ui.add_enabled(can, btn).clicked() {
                    self.confirm_delete_all = true;
                }
            });
        });
        ui.label(
            RichText::new(trf("Thư mục: {0}", &[paths::cache_dir().display().to_string()]))
                .small()
                .color(MUTED),
        );
        ui.add_space(6.0);

        let current = self.status.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.wallpaper.clone());
        let player_state = self.status.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.state);
        let mut to_apply: Option<PathBuf> = None;
        let mut to_delete: Option<PathBuf> = None;
        let mut to_unapply = false;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.lib.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tr("Chưa có hình nền nào. Bấm “Thêm video…” để bắt đầu.")).color(MUTED));
                });
            }
            for e in &self.lib {
                let active = current.as_deref() == Some(&e.path.to_string_lossy());
                card(active).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&e.name).strong().size(16.5));
                            match &e.header {
                                Ok(h) => ui.label(trf(
                                    "{0}×{1}  •  {2}  •  {3} FPS  •  {4} giây  •  {5}",
                                    &[
                                        h.width.to_string(),
                                        h.height.to_string(),
                                        h.codec.to_string(),
                                        if (h.fps - h.fps.round()).abs() < 0.01 {
                                            format!("{:.0}", h.fps)
                                        } else {
                                            format!("{:.2}", h.fps)
                                        },
                                        format!("{:.1}", h.duration),
                                        fmt_bytes(e.size),
                                    ],
                                )),
                                Err(err) => ui.colored_label(Color32::from_rgb(240, 110, 100), err),
                            };
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // Player đã nạp video này (kể cả khi chưa phát được).
                            let is_loaded = current.as_deref() == Some(&e.path.to_string_lossy());
                            // "Đang dùng" chỉ khi player thật sự đang giữ hình: phát hoặc tạm dừng.
                            // Nạp rồi mà vẫn Idle nghĩa là chưa phát được, phải cho áp dụng lại.
                            let is_current = is_loaded && player_state != Some(PlayerState::Idle);
                            if ui.add_enabled(!converting && !self.busy, egui::Button::new(tr("Xóa"))).clicked() {
                                to_delete = Some(e.path.clone());
                            }
                            let label = if is_current {
                                tr("Đang dùng")
                            } else if is_loaded {
                                tr("Áp dụng lại")
                            } else {
                                tr("Áp dụng")
                            };
                            if ui
                                .add_enabled(e.header.is_ok() && !is_current && !self.busy, apply_button(&label, is_current))
                                .clicked()
                            {
                                to_apply = Some(e.path.clone());
                            }
                            if is_loaded && ui.add_enabled(!self.busy, egui::Button::new(tr("Bỏ áp dụng"))).clicked() {
                                to_unapply = true;
                            }
                        });
                    });
                });
            }
        });

        if let Some(p) = to_apply {
            self.apply(p, &ctx);
        }
        if let Some(p) = to_delete {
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
                        ui.label(RichText::new(tr("Bấm vào ô để gõ số, hoặc kéo chuột. Số chẵn, 128 đến 4096.")).small().color(MUTED));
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
        ui.label(
            RichText::new(trf(
                "Đích hiện tại: {0}. Áp dụng cho video thêm từ lần sau. H.265 nhẹ ổ cứng hơn ở độ phân giải cao; nếu máy không mã hóa được H.265 sẽ tự dùng H.264. Video phải cùng tỉ lệ khung hình với đích.",
                &[worker::target_text(&self.settings, ConvMode::Gpu)],
            ))
            .small()
            .color(MUTED),
        );
        if !idle {
            ui.label(RichText::new(tr("Đang chuyển đổi, chưa đổi được độ phân giải.")).small().color(MUTED));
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
                for fps in [15u32, 30, 60] {
                    ui.radio_value(&mut self.settings.fps, fps, format!("{fps} FPS"));
                }
            });
            ui.label(RichText::new(tr("Mặc định 60 FPS. 15/30 FPS tiết kiệm CPU/GPU hơn trên laptop.")).small().color(MUTED));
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
            ui.checkbox(&mut self.settings.autostart, tr("Khởi động nền động cùng Windows"));
            ui.checkbox(&mut self.settings.check_updates, tr("Tự kiểm tra bản cập nhật (mỗi ngày một lần)"));
        });
        section(ui, |ui| {
            ui.label(RichText::new(tr("Màn hình khóa")).strong().size(16.0));
            ui.label(
                RichText::new(tr(
                    "Windows không cho phát video ở màn hình khóa qua cách thông thường. Nút dưới chỉ đặt MỘT ảnh tĩnh làm hình nền khóa, không phải nền động.",
                ))
                .small()
                .color(MUTED),
            );
            if ui.add_enabled(!self.picking_lock, egui::Button::new(tr("Chọn ảnh làm màn hình khóa…"))).clicked() {
                self.pick_lock_image(&ctx);
            }
            if self.picking_lock {
                ui.label(RichText::new(tr("Đang mở hộp chọn ảnh…")).small().color(MUTED));
            }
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
        ui.label(
            RichText::new(trf(
                "Nhật ký của rwp-player: {0}",
                &[paths::data_dir().join("player.log").display().to_string()],
            ))
            .small()
            .color(MUTED),
        );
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_messages(&ctx);

        egui::Panel::top("tabs").frame(bar()).show_separator_line(false).show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let tex = self.logo.get_or_insert_with(|| ui.ctx().load_texture("logo",
                    egui::ColorImage::from_rgba_unmultiplied([256, 256], include_bytes!("../icon.rgba")), egui::TextureOptions::LINEAR));
                ui.image((tex.id(), egui::vec2(32.0, 32.0)));
                ui.label(RichText::new("Sky Wallpaper").size(22.0).strong());
                ui.add_space(16.0);
                for (tab, name) in [(Tab::Library, tr("Thư viện")), (Tab::Samples, tr("Mẫu")), (Tab::Profile, tr("Hồ sơ")), (Tab::Settings, tr("Cài đặt"))] {
                    let on = self.tab == tab;
                    let text = RichText::new(name).strong().color(if on { NIGHT } else { MUTED });
                    let button = egui::Button::new(text)
                        .fill(if on { SKY } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(16.0)
                        .min_size(egui::vec2(92.0, 32.0));
                    if ui.add(button).clicked() {
                        self.tab = tab;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.ui_account(ui));
            });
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

        let middle = egui::Frame::new().fill(NIGHT).inner_margin(18.0);
        egui::CentralPanel::default().frame(middle).show(ui, |ui| match self.tab {
            Tab::Library => self.ui_library(ui),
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
