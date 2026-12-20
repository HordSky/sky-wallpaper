//! Tab "Mẫu": danh sách mẫu skin Rainmeter lấy từ kho GitHub của dự án (`rainmeter-index.json`)
//! kèm ảnh xem trước và bộ chuyển đổi `.ini` Rainmeter sang JSON động thời gian thực.
//!
//! - Tải danh sách, ảnh xem trước và gói mã nguồn repo bằng `curl.exe` (có sẵn Windows 10/11).
//! - Giải nén gói zip repo bằng `tar.exe` có sẵn Windows (dự phòng PowerShell `Expand-Archive`).
//! - Chuyển tệp `.ini` (từ GitHub hoặc chọn trực tiếp từ máy) sang JSON động lưu vào `widgets\skins\*.json`,
//!   giữ nguyên `measures` (Time, Calc, CPU, RAM, Uptime) để `rwp-widget.exe` tự cập nhật theo thời gian thực.

use crate::widget_ctl;
use eframe::egui::{self, Align2, Color32, FontId, RichText};
use rwp_skin::Tier;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Danh sách repo có skin chuyển được (quét 19/12/2026), nhúng sẵn để tab Mẫu luôn có nội dung, kể cả khi không tải được chỉ mục.
const CATALOG_JSON: &str = include_str!("catalog.json");

pub const INDEX_URL: &str = "https://raw.githubusercontent.com/HordSky/sky-wallpaper/main/rainmeter-index.json";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const THUMB_W: u32 = 240;
const THUMB_H: u32 = 150;
const MAX_PREVIEW_BYTES: u64 = 8_000_000;
const MAX_INDEX_BYTES: u64 = 20_000_000;
const MAX_REPO_ZIP_BYTES: u64 = 35_000_000;
const WORKERS: usize = 2;
const TOO_BIG: &str = "tệp quá lớn";

const PIC_W: f32 = 200.0;
const PIC_H: f32 = 120.0;
const CARD_INNER_H: f32 = 292.0;
/// Chiều rộng ngoài của một thẻ (200 + lề 2×10 + viền) và chiều cao một hàng (270 + 2×10 + viền).
const CARD_OUTER_W: f32 = 224.0;
const ROW_H: f32 = 316.0;

const MUTED: Color32 = Color32::from_rgb(158, 158, 164);
const SURFACE: Color32 = Color32::from_rgb(24, 24, 26);
const PANEL_BG: Color32 = Color32::from_rgb(30, 30, 34);
const FIELD: Color32 = Color32::from_rgb(8, 8, 9);
const LINE: Color32 = Color32::from_rgb(60, 60, 64);
const GREEN: Color32 = Color32::from_rgb(120, 210, 150);
const AMBER: Color32 = Color32::from_rgb(230, 170, 90);
const RED: Color32 = Color32::from_rgb(240, 110, 100);

/// Một dòng của `rainmeter-index.json` (trường lạ bị bỏ qua, trường thiếu lấy mặc định).
#[derive(Clone, Deserialize)]
pub struct Repo {
    pub repo: String,
    pub url: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub stars: u32,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub bundle_ok: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub preview: Option<String>,
    /// Số skin trong kho chuyển được mà không phát hiện phần nào bị bỏ qua / có phần làm gần đúng
    /// (từ danh mục nhúng sẵn; chỉ mục tải từ mạng không có các trường này).
    #[serde(default)]
    pub ung: u32,
    #[serde(default)]
    pub gan: u32,
    /// Trong số đó, skin có từ 3 phần tử vẽ trở lên (không phải skin quá đơn giản).
    #[serde(default)]
    pub rich: u32,
}

impl Repo {
    fn convertible(&self) -> u32 {
        self.ung + self.gan
    }
}

#[derive(Deserialize)]
struct IndexDoc {
    #[serde(default)]
    repos: Vec<Repo>,
}

/// Hai chế độ của tab Mẫu: widget dựng sẵn (mặc định, không cần mạng) và mẫu Rainmeter từ GitHub.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Builtin,
    Github,
}

struct Thumb {
    size: [usize; 2],
    rgba: Vec<u8>,
}

#[derive(Clone)]
struct IniCandidate {
    /// Nhãn hiển thị tương đối trong repo (vd. `CircularClock/CircularClock.ini`).
    label: String,
    path: PathBuf,
    /// Chuyển thử ra được ít nhất một phần tử vẽ (tệp rỗng/hỏng thì `false`).
    usable: bool,
    /// Bậc "chuyển hoặc từ chối" và lý do (thứ chưa làm được, rồi khóa bị bỏ qua).
    tier: Tier,
    reasons: Vec<String>,
}

#[derive(Clone)]
struct ConvertedInfo {
    skin_id: String,
    display_name: String,
    measures_ok: usize,
    elements_ok: usize,
    unsupported: usize,
    warnings: Vec<String>,
    tier: Tier,
    reasons: Vec<String>,
}

enum Msg {
    /// Danh sách repo và ghi chú (vd. đang dùng bản đã lưu vì không có mạng).
    Index(Result<(Vec<Repo>, Option<String>), String>),
    /// Ảnh xem trước của một repo; `None` = không lấy được ảnh.
    Thumb(String, Option<Thumb>),
    /// Kết quả tải & quét các tệp `.ini` từ một repo GitHub.
    RepoFetched {
        repo: String,
        result: Result<Vec<IniCandidate>, String>,
    },
    /// Kết quả chọn tệp `.ini` từ máy người dùng.
    LocalPicked(Option<PathBuf>),
}

pub struct Samples {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    req_tx: Option<Sender<(String, String)>>,
    started: bool,
    loading: bool,
    error: Option<String>,
    note: Option<String>,
    all: Vec<Repo>,
    haystack: Vec<String>,
    shown: Vec<usize>,
    dirty: bool,
    query: String,
    only_ok: bool,
    only_img: bool,
    /// Chỉ hiện kho có ít nhất một skin chuyển được (mặc định bật).
    only_convertible: bool,
    /// Đang chờ kết quả nhập .ini do nút ở tab Widget bắt đầu.
    import_waiting: bool,
    requested: HashSet<String>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,

    // Chế độ "Có sẵn" (widget JSON dựng sẵn trong chương trình)
    view: View,
    builtin_tex: HashMap<&'static str, Option<egui::TextureHandle>>,
    /// Id các widget đang có trong widgets.json (làm mới mỗi ~1,5 giây khi tab đang mở).
    builtin_enabled: HashSet<String>,
    builtin_checked: Option<Instant>,
    /// (thành công?, nội dung) của lần bấm "Bật" gần nhất.
    builtin_msg: Option<(bool, String)>,

    // Trạng thái bộ chuyển .ini -> JSON
    fetching_repo: Option<String>,
    picking_local: bool,
    active_repo: Option<String>,
    ini_candidates: Vec<IniCandidate>,
    /// Nhãn tệp .ini đang được dùng (tự chọn hoặc do người dùng đổi).
    picked_label: Option<String>,
    convert_error: Option<String>,
    last_converted: Option<ConvertedInfo>,
    status_notice: Option<String>,
}

impl Samples {
    pub fn new() -> Samples {
        let (tx, rx) = channel();
        Samples {
            tx,
            rx,
            req_tx: None,
            started: false,
            loading: false,
            error: None,
            note: None,
            all: Vec::new(),
            haystack: Vec::new(),
            shown: Vec::new(),
            dirty: false,
            query: String::new(),
            only_ok: false,
            only_img: false,
            only_convertible: true,
            import_waiting: false,
            requested: HashSet::new(),
            thumbs: HashMap::new(),
            view: View::Github,
            builtin_tex: HashMap::new(),
            builtin_enabled: HashSet::new(),
            builtin_checked: None,
            builtin_msg: None,
            fetching_repo: None,
            picking_local: false,
            active_repo: None,
            ini_candidates: Vec::new(),
            picked_label: None,
            convert_error: None,
            last_converted: None,
            status_notice: None,
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.started = true;
        let (req_tx, req_rx) = channel::<(String, String)>();
        self.req_tx = Some(req_tx);
        let req_rx = Arc::new(Mutex::new(req_rx));
        for _ in 0..WORKERS {
            let req_rx = req_rx.clone();
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || loop {
                let job = req_rx.lock().ok().and_then(|g| g.recv().ok());
                let Some((repo, url)) = job else { break };
                let t = make_thumb(&repo, &url);
                if tx.send(Msg::Thumb(repo, t)).is_err() {
                    break;
                }
                ctx.request_repaint();
            });
        }
        self.reload(ctx);
    }

    fn reload(&mut self, ctx: &egui::Context) {
        self.loading = true;
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Index(load_index()));
            ctx.request_repaint();
        });
    }

    fn start_fetch_repo(&mut self, repo: &Repo, ctx: &egui::Context) {
        self.fetching_repo = Some(repo.repo.clone());
        self.active_repo = Some(repo.repo.clone());
        self.ini_candidates.clear();
        self.picked_label = None;
        self.convert_error = None;
        self.last_converted = None;
        self.status_notice = None;
        let repo_name = repo.repo.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = fetch_repo_inis(&repo_name);
            let _ = tx.send(Msg::RepoFetched { repo: repo_name, result: res });
            ctx.request_repaint();
        });
    }

    fn start_pick_local_ini(&mut self, ctx: &egui::Context) {
        self.picking_local = true;
        self.convert_error = None;
        self.status_notice = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let f = rfd::FileDialog::new()
                .set_title("Chọn tệp .ini Rainmeter để chuyển sang JSON động")
                .add_filter("Rainmeter Skin (*.ini)", &["ini"])
                .pick_file();
            let _ = tx.send(Msg::LocalPicked(f));
            ctx.request_repaint();
        });
    }

    fn convert_and_save(&mut self, ini_path: &Path, source_hint: Option<&str>) -> bool {
        self.convert_error = None;
        self.status_notice = None;
        match rwp_skin::convert_ini_file(ini_path, source_hint) {
            Ok(res) => {
                if res.skin.elements.is_empty() {
                    self.convert_error = Some(
                        "Tệp .ini này không có phần tử nào chuyển được (có thể dùng toàn bộ Lua/Plugin hoặc ảnh rời)."
                            .to_string(),
                    );
                    return false;
                }
                let raw_id = match source_hint {
                    Some(src) => format!("{}_{}", src, res.skin.name),
                    None => res.skin.name.clone(),
                };
                let skin_id = sanitize_skin_id(&raw_id);
                let skins_dir = widget_ctl::dir().join("skins");
                if let Err(e) = std::fs::create_dir_all(&skins_dir) {
                    self.convert_error = Some(format!("Không tạo được thư mục skins: {e}"));
                    return false;
                }
                let out_path = skins_dir.join(format!("{skin_id}.json"));
                match serde_json::to_string_pretty(&res.skin) {
                    Ok(json) => {
                        if let Err(e) = std::fs::write(&out_path, json) {
                            self.convert_error = Some(format!("Không ghi được tệp JSON: {e}"));
                            return false;
                        }
                        let (tier, reasons) = verdict_of(ini_path);
                        self.last_converted = Some(ConvertedInfo {
                            tier,
                            reasons,
                            skin_id,
                            display_name: res.skin.name,
                            measures_ok: res.stats.measures_ok,
                            elements_ok: res.stats.elements_ok,
                            unsupported: res.stats.unsupported,
                            warnings: res.warnings,
                        });
                        true
                    }
                    Err(e) => {
                        self.convert_error = Some(format!("Lỗi xuất JSON: {e}"));
                        false
                    }
                }
            }
            Err(e) => {
                self.convert_error = Some(e);
                false
            }
        }
    }

    /// Chuyển, lưu và bật luôn trên màn hình: bấm một lần là xong.
    /// Trả về `true` nếu danh sách skin trên đĩa vừa thay đổi.
    fn convert_and_activate(&mut self, ini_path: &Path, source_hint: Option<&str>) -> bool {
        if !self.convert_and_save(ini_path, source_hint) {
            return false;
        }
        if let Some(id) = self.last_converted.as_ref().map(|i| i.skin_id.clone()) {
            self.activate_skin(&id);
        }
        true
    }

    fn activate_skin(&mut self, skin_id: &str) -> bool {
        widget_ctl::init_files();
        let mut cfg = widget_ctl::load_cfg();
        let exists = cfg.widgets.iter().any(|w| w.skin == skin_id);
        if !exists {
            if cfg.widgets.len() >= widget_ctl::MAX_WIDGETS {
                self.convert_error = Some(format!(
                    "Đã đạt tối đa {} widget. Hãy xóa bớt ở tab Widget trước khi thêm.",
                    widget_ctl::MAX_WIDGETS
                ));
                return false;
            }
            let idx = cfg.widgets.len();
            cfg.widgets.push(widget_ctl::Item::new(skin_id, idx));
            if let Err(e) = widget_ctl::save_cfg(&cfg) {
                self.convert_error = Some(e);
                return false;
            }
        }
        let r = if widget_ctl::is_running() {
            widget_ctl::restart()
        } else {
            widget_ctl::spawn()
        };
        match r {
            Ok(()) => {
                self.status_notice = Some(format!("Đã bật skin '{skin_id}' trên màn hình."));
                true
            }
            Err(e) => {
                self.convert_error = Some(e);
                false
            }
        }
    }

    /// Xử lý thông điệp nền. Trả về `true` nếu danh sách skin trên đĩa vừa thay đổi.
    fn drain(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Index(Ok((mut repos, note))) => {
                    self.loading = false;
                    self.error = None;
                    self.note = note;
                    apply_catalog(&mut repos);
                    self.haystack = repos
                        .iter()
                        .map(|r| format!("{} {}", r.repo, r.description.as_deref().unwrap_or("")).to_lowercase())
                        .collect();
                    self.all = repos;
                    self.dirty = true;
                }
                Msg::Index(Err(e)) => {
                    self.loading = false;
                    let repos = catalog_repos();
                    if repos.is_empty() {
                        self.error = Some(e);
                    } else {
                        // Không có mạng/chỉ mục: vẫn hiện danh sách nhúng sẵn (tải ảnh và skin vẫn cần mạng).
                        self.error = None;
                        self.note = Some(format!("Không tải được chỉ mục mới ({e}); đang dùng danh sách có sẵn trong chương trình."));
                        self.haystack = repos
                            .iter()
                            .map(|r| format!("{} {}", r.repo, r.description.as_deref().unwrap_or("")).to_lowercase())
                            .collect();
                        self.all = repos;
                        self.dirty = true;
                    }
                }
                Msg::Thumb(key, t) => {
                    let tex = t.map(|t| {
                        ctx.load_texture(
                            format!("prev:{key}"),
                            egui::ColorImage::from_rgba_unmultiplied(t.size, &t.rgba),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    self.thumbs.insert(key, tex);
                }
                Msg::RepoFetched { repo, result } => {
                    self.fetching_repo = None;
                    match result {
                        Ok(list) => {
                            if list.is_empty() {
                                self.convert_error = Some(format!(
                                    "Không tìm thấy tệp skin .ini có mục [Rainmeter] trong kho {repo}."
                                ));
                            } else if list[0].usable && list[0].tier != Tier::ChiLienKet {
                                // Danh sách đã xếp: skin chuyển được tốt nhất đứng đầu -> chuyển và bật luôn.
                                let p = list[0].path.clone();
                                self.picked_label = Some(list[0].label.clone());
                                self.ini_candidates = list;
                                changed |= self.convert_and_activate(&p, Some(&repo));
                            } else {
                                // Không có skin nào chuyển được đầy đủ: KHÔNG bật gì, nói rõ vì sao.
                                let why = list[0].reasons.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
                                self.ini_candidates = list;
                                self.convert_error = Some(format!(
                                    "Kho {repo} chưa có skin nào chuyển được đầy đủ (skin chính còn thiếu: {why}). Chưa bật gì. \
                                     Bạn vẫn có thể ép dùng một skin trong danh sách dưới đây (sẽ thiếu phần đã nêu), hoặc bấm \"Đóng\" rồi chọn mẫu khác."
                                ));
                            }
                        }
                        Err(e) => {
                            self.convert_error = Some(format!("Không tải được {repo}: {e}"));
                        }
                    }
                }
                Msg::LocalPicked(path) => {
                    self.picking_local = false;
                    if let Some(p) = path {
                        self.active_repo = None;
                        self.ini_candidates.clear();
                        self.picked_label = None;
                        changed |= self.convert_and_activate(&p, None);
                    }
                }
            }
        }
        changed
    }

    // ----- Dùng từ tab Widget: nhập .ini từ máy mà không cần mở tab Mẫu -----

    /// Mở hộp thoại chọn `.ini`; khi chọn xong sẽ chuyển và bật skin (xem `pump`, `take_import_result`).
    pub fn import_ini(&mut self, ctx: &egui::Context) {
        if self.picking_local {
            return;
        }
        self.import_waiting = true;
        self.last_converted = None;
        self.start_pick_local_ini(ctx);
    }

    /// Còn đang chờ hộp thoại hoặc kết quả của lần nhập bắt đầu từ `import_ini`.
    pub fn import_active(&self) -> bool {
        self.import_waiting
    }

    /// Xử lý thông điệp nền dù tab Mẫu không mở. Trả về `true` nếu danh sách skin trên đĩa vừa thay đổi.
    pub fn pump(&mut self, ctx: &egui::Context) -> bool {
        self.drain(ctx)
    }

    /// Kết quả (nội dung, là lỗi?) của lần nhập gần nhất; `None` nếu chưa xong hoặc người dùng hủy hộp thoại.
    pub fn take_import_result(&mut self) -> Option<(String, bool)> {
        if !self.import_waiting || self.picking_local {
            return None;
        }
        if let Some(e) = self.convert_error.clone() {
            self.import_waiting = false;
            return Some((e, true));
        }
        if let Some(info) = self.last_converted.clone() {
            self.import_waiting = false;
            let reasons = info.reasons.iter().take(4).cloned().collect::<Vec<_>>().join("; ");
            let tail = match info.tier {
                Tier::UngVien => " Không phát hiện phần nào bị bỏ qua (chưa so pixel với Rainmeter thật).".to_string(),
                Tier::GanDung => format!(" Gần đúng, bị bỏ qua hoặc làm gần đúng: {reasons}."),
                Tier::ChiLienKet => format!(" Chưa đúng, còn thiếu: {reasons}."),
            };
            return Some((
                format!("Đã nhập '{}' và bật trên màn hình: {} phần tử vẽ.{tail}", info.display_name, info.elements_ok),
                info.tier == Tier::ChiLienKet,
            ));
        }
        // Người dùng đóng hộp thoại mà không chọn tệp.
        self.import_waiting = false;
        None
    }

    fn refilter(&mut self) {
        let q = self.query.trim().to_lowercase();
        let v: Vec<usize> = (0..self.all.len())
            .filter(|&i| {
                let r = &self.all[i];
                (!self.only_ok || r.bundle_ok)
                    && (!self.only_convertible || r.convertible() > 0)
                    && (!self.only_img || r.preview.as_deref().map(|p| !p.is_empty()).unwrap_or(false))
                    && (q.is_empty() || self.haystack[i].contains(&q))
            })
            .collect();
        let mut v = v;
        if self.only_convertible {
            // Nhiều skin chuyển được (và không quá đơn giản) lên trước; bằng nhau thì theo số sao.
            v.sort_by(|&a, &b| {
                let (ra, rb) = (&self.all[a], &self.all[b]);
                (rb.rich, rb.convertible(), rb.stars).cmp(&(ra.rich, ra.convertible(), ra.stars))
            });
        }
        self.shown = v;
        self.dirty = false;
    }

    /// Vẽ tab Mẫu. Trả về `true` nếu vừa chuyển đổi hoặc bật skin mới (để Studio cập nhật tab Widget).
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, View::Github, "Rainmeter (GitHub)");
            ui.selectable_value(&mut self.view, View::Builtin, "Có sẵn");
        });
        ui.add_space(4.0);
        // Chế độ "Có sẵn" không đụng mạng: chỉ khi sang Rainmeter mới tải danh sách.
        if self.view == View::Builtin {
            return self.ui_builtin(ui, &ctx);
        }
        if !self.started {
            self.start(&ctx);
        }
        let mut skins_changed = self.drain(&ctx);

        ui.label(RichText::new("Mẫu widget (Rainmeter trên GitHub)").strong().size(16.0));
        ui.label(
            RichText::new(
                "Bấm \"Chọn\" để tải kho từ GitHub, chuyển skin .ini sang JSON động và bật luôn. Chỉ skin chuyển được \
                 mới được tự bật; phần nào bị bỏ qua hoặc làm gần đúng sẽ được liệt kê rõ. Chưa so pixel với Rainmeter thật.",
            )
            .small()
            .color(MUTED),
        );

        let mut reload = false;
        let mut pick_local = false;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .add(egui::TextEdit::singleline(&mut self.query).hint_text("Tìm theo tên hoặc mô tả").desired_width(210.0))
                .changed();
            changed |= ui.checkbox(&mut self.only_convertible, "Chỉ kho có skin chuyển được").changed();
            changed |= ui.checkbox(&mut self.only_ok, "Chỉ giấy phép cho dùng lại").changed();
            changed |= ui.checkbox(&mut self.only_img, "Chỉ mẫu có ảnh").changed();
            if ui.add_enabled(!self.loading, egui::Button::new("Tải lại danh sách")).clicked() {
                reload = true;
            }
            if ui
                .add_enabled(!self.picking_local && self.fetching_repo.is_none(), egui::Button::new("Nhập tệp .ini từ máy…"))
                .clicked()
            {
                pick_local = true;
            }
        });
        if reload {
            self.reload(&ctx);
        }
        if pick_local {
            self.start_pick_local_ini(&ctx);
        }
        if changed || self.dirty {
            self.refilter();
        }

        // Khung hiển thị tiến trình / kết quả chuyển .ini -> JSON
        skins_changed |= self.ui_converter_panel(ui);

        if self.loading {
            ui.label(RichText::new("Đang tải danh sách…").color(MUTED));
        }
        if let Some(e) = &self.error {
            ui.colored_label(RED, e);
        }
        if let Some(n) = &self.note {
            ui.label(RichText::new(n).small().color(AMBER));
        }
        if !self.all.is_empty() {
            ui.label(RichText::new(format!("{} / {} mẫu", self.shown.len(), self.all.len())).small().color(MUTED));
        }
        ui.add_space(4.0);

        let total = self.shown.len();
        if total == 0 {
            return skins_changed;
        }
        let gap = ui.spacing().item_spacing.x;
        let cols = (((ui.available_width() + gap) / (CARD_OUTER_W + gap)).floor() as usize).max(1);
        let rows = total.div_ceil(cols);
        let mut pick_repo: Option<Repo> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW_H, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for c in 0..cols {
                        let k = row * cols + c;
                        if k >= total {
                            break;
                        }
                        let idx = self.shown[k];
                        if let Some(r) = self.card(ui, idx) {
                            pick_repo = Some(r);
                        }
                    }
                });
            }
        });
        if let Some(r) = pick_repo {
            self.start_fetch_repo(&r, &ctx);
        }
        skins_changed
    }

    fn ui_converter_panel(&mut self, ui: &mut egui::Ui) -> bool {
        let show = self.fetching_repo.is_some()
            || !self.ini_candidates.is_empty()
            || self.convert_error.is_some()
            || self.last_converted.is_some()
            || self.status_notice.is_some();
        if !show {
            return false;
        }

        let mut skins_changed = false;
        let mut close_panel = false;
        let mut convert_path: Option<PathBuf> = None;
        let mut new_label: Option<String> = None;
        let mut activate_id: Option<String> = None;

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(PANEL_BG)
            .stroke(egui::Stroke::new(1.0, LINE))
            .corner_radius(10.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let title = match &self.active_repo {
                        Some(r) => format!("Chuyển đổi skin từ {r}"),
                        None => "Chuyển đổi tệp .ini sang JSON động".to_string(),
                    };
                    ui.label(RichText::new(title).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Đóng").clicked() {
                            close_panel = true;
                        }
                    });
                });

                if let Some(r) = &self.fetching_repo {
                    ui.label(RichText::new(format!("Đang tải và giải nén kho {r}…")).color(AMBER));
                }

                if let Some(e) = &self.convert_error {
                    ui.colored_label(RED, e);
                }
                if let Some(ok) = &self.status_notice {
                    ui.colored_label(GREEN, ok);
                }

                if let Some(info) = &self.last_converted {
                    ui.add_space(4.0);
                    ui.colored_label(
                        GREEN,
                        format!(
                            "Đã lưu skin JSON động: '{}' ({}.json) — {} measure động, {} phần tử vẽ.",
                            info.display_name, info.skin_id, info.measures_ok, info.elements_ok
                        ),
                    );
                    let reasons = info.reasons.iter().take(5).cloned().collect::<Vec<_>>().join("; ");
                    match info.tier {
                        Tier::UngVien => {
                            ui.label(
                                RichText::new("Không phát hiện phần nào bị bỏ qua (chưa so pixel với Rainmeter thật).")
                                    .small()
                                    .color(GREEN),
                            );
                        }
                        Tier::GanDung => {
                            ui.label(RichText::new(format!("Gần đúng. Bị bỏ qua hoặc làm gần đúng: {reasons}")).small().color(AMBER));
                        }
                        Tier::ChiLienKet => {
                            ui.label(RichText::new(format!("Chưa đúng, còn thiếu: {reasons}")).small().color(RED));
                        }
                    }
                    if !info.warnings.is_empty() {
                        let shown_w = info.warnings.iter().take(4).cloned().collect::<Vec<_>>().join(" · ");
                        ui.label(
                            RichText::new(format!(
                                "Lưu ý ({} mục chưa hỗ trợ hoàn toàn): {shown_w}",
                                info.unsupported.max(info.warnings.len())
                            ))
                            .small()
                            .color(AMBER),
                        );
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Bật ngay trên màn hình").clicked() {
                            activate_id = Some(info.skin_id.clone());
                        }
                        if ui.small_button("Mở thư mục skins").clicked() {
                            widget_ctl::open_folder();
                        }
                    });
                }

                if self.ini_candidates.len() > 1 || (self.picked_label.is_none() && !self.ini_candidates.is_empty()) {
                    ui.add_space(4.0);
                    if let Some(cur) = &self.picked_label {
                        ui.label(
                            RichText::new(format!(
                                "Đã tự chọn skin chính: {cur}. Nếu chưa đúng ý, đổi sang skin khác trong kho ({}):",
                                self.ini_candidates.len() - 1
                            ))
                            .small()
                            .color(MUTED),
                        );
                    } else {
                        ui.label(
                            RichText::new("Các skin trong kho (skin chuyển được đứng trước):").small().color(MUTED),
                        );
                    }
                    egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                        for cand in &self.ini_candidates {
                            if self.picked_label.as_deref() == Some(cand.label.as_str()) {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                let (btn, chip, col) = match cand.tier {
                                    Tier::UngVien => ("Dùng skin này", "đủ", GREEN),
                                    Tier::GanDung => ("Dùng (gần đúng)", "gần đúng", AMBER),
                                    Tier::ChiLienKet => ("Dùng (còn thiếu)", "còn thiếu", RED),
                                };
                                let why = cand.reasons.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
                                let b = ui
                                    .add_enabled(cand.usable, egui::Button::new(RichText::new(btn).small()))
                                    .on_hover_text(if why.is_empty() { "Không phát hiện phần nào bị bỏ qua".to_string() } else { why.clone() });
                                if b.clicked() {
                                    convert_path = Some(cand.path.clone());
                                    new_label = Some(cand.label.clone());
                                }
                                if cand.usable {
                                    ui.label(RichText::new(chip).small().color(col));
                                }
                                let mut t = RichText::new(&cand.label).small();
                                if !cand.usable {
                                    t = t.color(MUTED);
                                }
                                ui.label(t).on_hover_text(why);
                            });
                        }
                    });
                }
            });
        ui.add_space(6.0);

        if let Some(p) = convert_path {
            let src = self.active_repo.clone();
            if new_label.is_some() {
                self.picked_label = new_label;
            }
            skins_changed |= self.convert_and_activate(&p, src.as_deref());
        }
        if let Some(id) = activate_id {
            skins_changed |= self.activate_skin(&id);
        }
        if close_panel {
            self.active_repo = None;
            self.ini_candidates.clear();
            self.picked_label = None;
            self.convert_error = None;
            self.last_converted = None;
            self.status_notice = None;
        }
        skins_changed
    }

    /// Bảng widget dựng sẵn: bấm "Bật" là ghi skin, thêm vào widgets.json và chạy widget.
    /// Trả về `true` nếu vừa thêm widget (để Studio cập nhật tab Widget).
    fn ui_builtin(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        use rwp_skin::builtin::{Builtin, ALL};

        let stale = self.builtin_checked.map(|t| t.elapsed() > Duration::from_millis(1500)).unwrap_or(true);
        if stale {
            self.builtin_enabled = widget_ctl::load_cfg().widgets.into_iter().map(|w| w.skin).collect();
            self.builtin_checked = Some(Instant::now());
        }
        for b in ALL {
            if !self.builtin_tex.contains_key(b.id) {
                let tex = image::load_from_memory(b.preview).ok().map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    ctx.load_texture(
                        format!("builtin:{}", b.id),
                        egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
                        egui::TextureOptions::LINEAR,
                    )
                });
                self.builtin_tex.insert(b.id, tex);
            }
        }

        ui.label(RichText::new("Widget có sẵn").strong().size(16.0));
        ui.label(
            RichText::new(
                "Bấm \"Bật\" là hiện ngay trên màn hình, không cần tải gì. Chạy thật theo giờ, CPU và RAM của máy, \
                 rất nhẹ. Ảnh chỉ để xem trước (phông trên máy thật là Segoe UI). Chỉnh vị trí, cỡ hoặc xóa ở tab Widget.",
            )
            .small()
            .color(MUTED),
        );
        if let Some((ok, msg)) = &self.builtin_msg {
            ui.colored_label(if *ok { GREEN } else { RED }, msg);
        }
        ui.add_space(4.0);

        let gap = ui.spacing().item_spacing.x;
        let cols = (((ui.available_width() + gap) / (CARD_OUTER_W + gap)).floor() as usize).max(1);
        let mut pick: Option<&'static Builtin> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for row in ALL.chunks(cols) {
                ui.horizontal(|ui| {
                    for b in row {
                        let on = self.builtin_enabled.contains(b.id);
                        egui::Frame::new()
                            .fill(SURFACE)
                            .stroke(egui::Stroke::new(1.0, LINE))
                            .corner_radius(12.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(PIC_W);
                                    let (rect, _) = ui.allocate_exact_size(egui::vec2(PIC_W, PIC_H), egui::Sense::hover());
                                    ui.painter().rect_filled(rect, 8.0, FIELD);
                                    if let Some(Some(tex)) = self.builtin_tex.get(b.id) {
                                        let sz = tex.resolution_vec2();
                                        let k = (PIC_W / sz.x).min(PIC_H / sz.y);
                                        let fit = egui::Rect::from_center_size(rect.center(), sz * k);
                                        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                                        ui.painter().image(tex.id(), fit, uv, Color32::WHITE);
                                    }
                                    ui.add(egui::Label::new(RichText::new(b.title).strong()).truncate());
                                    ui.add_sized(
                                        [PIC_W, 34.0],
                                        egui::Label::new(RichText::new(b.desc).small().color(MUTED)).wrap(),
                                    );
                                    ui.horizontal(|ui| {
                                        if on {
                                            ui.label(RichText::new("Đang bật").small().color(GREEN));
                                        } else if ui.button("Bật").clicked() {
                                            pick = Some(b);
                                        }
                                    });
                                });
                            });
                    }
                });
            }
        });

        let mut changed = false;
        if let Some(b) = pick {
            match enable_builtin(b) {
                Ok(()) => {
                    self.builtin_msg = Some((true, format!("Đã bật '{}' trên màn hình.", b.title)));
                    self.builtin_enabled.insert(b.id.to_string());
                    changed = true;
                }
                Err(e) => self.builtin_msg = Some((false, e)),
            }
        }
        changed
    }

    fn card(&mut self, ui: &mut egui::Ui, idx: usize) -> Option<Repo> {
        let r = self.all[idx].clone();
        let mut chosen = None;

        // Chỉ xin tải ảnh khi thẻ hiện ra lần đầu.
        if !self.requested.contains(&r.repo) {
            self.requested.insert(r.repo.clone());
            match r.preview.as_deref() {
                Some(u) if !u.is_empty() => {
                    if let Some(tx) = &self.req_tx {
                        let _ = tx.send((r.repo.clone(), u.to_string()));
                    }
                }
                _ => {
                    self.thumbs.insert(r.repo.clone(), None);
                }
            }
        }

        let busy = self.fetching_repo.is_some();

        egui::Frame::new()
            .fill(SURFACE)
            .stroke(egui::Stroke::new(1.0, LINE))
            .corner_radius(12.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(PIC_W);
                    ui.set_height(CARD_INNER_H);

                    let (rect, _) = ui.allocate_exact_size(egui::vec2(PIC_W, PIC_H), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 8.0, FIELD);
                    match self.thumbs.get(&r.repo) {
                        Some(Some(tex)) => {
                            let sz = tex.resolution_vec2();
                            let s = (PIC_W / sz.x).min(PIC_H / sz.y);
                            let fit = egui::Rect::from_center_size(rect.center(), sz * s);
                            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                            ui.painter().image(tex.id(), fit, uv, Color32::WHITE);
                        }
                        Some(None) => {
                            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Không có ảnh", FontId::proportional(13.0), MUTED);
                        }
                        None => {
                            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Đang tải ảnh…", FontId::proportional(13.0), MUTED);
                        }
                    }

                    let name = r.repo.split('/').nth(1).unwrap_or(&r.repo).to_string();
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                    let desc = r.description.clone().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| "(không có mô tả)".to_string());
                    ui.add(egui::Label::new(RichText::new(desc).small().color(MUTED)).truncate());

                    let lic = match r.license.as_str() {
                        "KHONG-GHI" => "không ghi giấy phép",
                        "NOASSERTION" => "giấy phép khác/không rõ",
                        "" => "không rõ giấy phép",
                        other => other,
                    };
                    let archived = if r.archived { " · đã lưu trữ" } else { "" };
                    ui.add(egui::Label::new(RichText::new(format!("★ {} · {}{}", r.stars, lic, archived)).small().color(MUTED)).truncate());
                    if r.convertible() > 0 {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{} skin chuyển được ({} không quá đơn giản)", r.convertible(), r.rich))
                                    .small()
                                    .color(GREEN),
                            )
                            .truncate(),
                        );
                    } else {
                        ui.label(RichText::new("Chưa có số liệu skin chuyển được").small().color(MUTED));
                    }
                    if r.bundle_ok {
                        ui.label(RichText::new("Có thể dùng lại (ghi công)").small().color(GREEN));
                    } else {
                        ui.label(RichText::new("Chỉ liên kết, tải từ nguồn gốc").small().color(AMBER));
                    }

                    ui.horizontal(|ui| {
                        if ui.small_button("Xem trên GitHub").clicked() {
                            open_url(&r.url);
                        }
                        let btn = ui.add_enabled(!busy, egui::Button::new("Chọn").small());
                        if btn.clicked() {
                            chosen = Some(r.clone());
                        }
                    });
                });
            });
        chosen
    }
}

/// Ghi skin dựng sẵn ra `widgets\\skins\\` (không ghi đè tệp đã có), thêm vào `widgets.json` ở vị trí mặc định
/// của nó rồi chạy hoặc khởi động lại widget. Cố ý không gọi `init_files`: lệnh đó tạo thêm widget mặc định
/// (đồng hồ viên thuốc) khiến người dùng bấm một widget mà hiện hai.
fn enable_builtin(b: &rwp_skin::builtin::Builtin) -> Result<(), String> {
    let skins_dir = widget_ctl::dir().join("skins");
    std::fs::create_dir_all(&skins_dir).map_err(|e| format!("Không tạo được thư mục skins: {e}"))?;
    let path = skins_dir.join(format!("{}.json", b.id));
    if !path.exists() {
        std::fs::write(&path, b.json).map_err(|e| format!("Không ghi được {}: {e}", path.display()))?;
    }
    let mut cfg = widget_ctl::load_cfg();
    if !cfg.widgets.iter().any(|w| w.skin == b.id) {
        if cfg.widgets.len() >= widget_ctl::MAX_WIDGETS {
            return Err(format!(
                "Đã đạt tối đa {} widget. Hãy xóa bớt ở tab Widget trước khi thêm.",
                widget_ctl::MAX_WIDGETS
            ));
        }
        cfg.widgets.push(widget_ctl::Item {
            skin: b.id.to_string(),
            anchor: b.anchor.to_string(),
            dx: b.dx,
            dy: b.dy,
            scale: 1.0,
        });
        widget_ctl::save_cfg(&cfg)?;
    }
    if widget_ctl::is_running() {
        widget_ctl::restart()
    } else {
        widget_ctl::spawn()
    }
}

// ------------------------------------------------------------ tải & giải nén repo GitHub

fn sanitize_skin_id(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        "rainmeter-skin".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn fetch_repo_inis(repo: &str) -> Result<Vec<IniCandidate>, String> {
    if !repo
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '/' || c == '-' || c == '_' || c == '.')
        || repo.matches('/').count() != 1
    {
        return Err("tên kho GitHub không hợp lệ".to_string());
    }
    let dl_root = cache_dir().join("repos");
    std::fs::create_dir_all(&dl_root).map_err(|e| format!("Không tạo được thư mục đệm: {e}"))?;
    let key = file_key(repo);
    let extract_dir = dl_root.join(&key);

    if !extract_dir.is_dir() {
        let zip_path = dl_root.join(format!("{key}.zip"));
        let url = format!("https://github.com/{repo}/archive/HEAD.zip");
        curl(&url, &zip_path, MAX_REPO_ZIP_BYTES, 60)?;

        let tmp_dir = dl_root.join(format!("{key}.tmp"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("Không tạo được thư mục giải nén: {e}"))?;

        let ok_tar = std::process::Command::new("tar.exe")
            .args(["-xf"])
            .arg(&zip_path)
            .arg("-C")
            .arg(&tmp_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if !ok_tar {
            // Dự phòng dùng PowerShell Expand-Archive nếu tar.exe gặp zip đặc biệt.
            let ps_cmd = format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                zip_path.display().to_string().replace('\'', "''"),
                tmp_dir.display().to_string().replace('\'', "''"),
            );
            let ok_ps = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-Command", &ps_cmd])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok_ps {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                let _ = std::fs::remove_file(&zip_path);
                return Err("không giải nén được tệp zip từ GitHub".to_string());
            }
        }
        let _ = std::fs::remove_file(&zip_path);
        std::fs::rename(&tmp_dir, &extract_dir).map_err(|e| format!("Không lưu được thư mục giải nén: {e}"))?;
    }

    let mut out = Vec::new();
    collect_rainmeter_inis(&extract_dir, &extract_dir, &mut out, 0);
    // Sắp theo tên trước (để điểm bằng nhau có thứ tự ổn định), rồi xếp hạng: skin chính đứng đầu.
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    let items: Vec<(String, PathBuf)> = out.iter().map(|c| (c.label.clone(), c.path.clone())).collect();
    let ranked = rwp_skin::pick::rank_judged(&items);
    let sorted = ranked
        .into_iter()
        .map(|r| {
            let mut reasons = r.blockers.clone();
            reasons.extend(r.approx.iter().cloned());
            IniCandidate {
                usable: r.score > rwp_skin::pick::SCORE_UNUSABLE,
                tier: r.tier,
                reasons,
                ..out[r.index].clone()
            }
        })
        .collect();
    Ok(sorted)
}

fn collect_rainmeter_inis(root: &Path, dir: &Path, out: &mut Vec<IniCandidate>, depth: usize) {
    if depth > 7 || out.len() >= 80 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if name.eq_ignore_ascii_case("@Resources") || name.starts_with('.') {
                continue;
            }
            collect_rainmeter_inis(root, &p, out, depth + 1);
            continue;
        }
        if !p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ini"))
            .unwrap_or(false)
        {
            continue;
        }
        if name.eq_ignore_ascii_case("Rainstaller.ini") || name.eq_ignore_ascii_case("RMSKIN.ini") {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&p) {
            let txt = rwp_skin::ini::decode_ini_bytes(&bytes);
            if txt.to_ascii_lowercase().contains("[rainmeter]") {
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                // Bỏ thư mục cấp 1 do GitHub tự bọc (vd. repo-main/...)
                let clean_label = rel.split_once('/').map(|x| x.1.to_string()).unwrap_or(rel);
                out.push(IniCandidate { label: clean_label, path: p, usable: false, tier: Tier::ChiLienKet, reasons: Vec::new() });
            }
        }
    }
}

// ------------------------------------------------------------ mạng + ảnh (chạy ở luồng nền)

fn cache_dir() -> PathBuf {
    widget_ctl::dir().join("library")
}

/// Tải một URL https về tệp bằng curl.exe (có sẵn từ Windows 10). Chỉ nhận https.
fn curl(url: &str, out: &Path, max_bytes: u64, secs: u32) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("chỉ cho phép liên kết https".to_string());
    }
    let status = std::process::Command::new("curl.exe")
        .args(["-sL", "--fail", "--proto", "=https", "--proto-redir", "=https", "--max-time"])
        .arg(secs.to_string())
        .arg("--max-filesize")
        .arg(max_bytes.to_string())
        .args(["-A", "SkyWallpaper"])
        .arg("-o")
        .arg(out)
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("không chạy được curl.exe: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(out);
        if status.code() == Some(63) {
            return Err(TOO_BIG.to_string());
        }
        return Err(format!("curl.exe lỗi ({})", status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into())));
    }
    if std::fs::metadata(out).map(|m| m.len() > max_bytes).unwrap_or(true) {
        let _ = std::fs::remove_file(out);
        return Err(TOO_BIG.to_string());
    }
    Ok(())
}

fn load_index() -> Result<(Vec<Repo>, Option<String>), String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    let target = dir.join("index.json");
    let part = dir.join("index.json.part");
    let mut note = None;
    match curl(INDEX_URL, &part, MAX_INDEX_BYTES, 40) {
        Ok(()) => {
            std::fs::rename(&part, &target).map_err(|e| format!("Không lưu được danh sách: {e}"))?;
        }
        Err(e) => {
            if !target.is_file() {
                return Err(format!("Không tải được danh sách mẫu: {e}. Kiểm tra mạng, hoặc rainmeter-index.json đã được đẩy lên kho chưa."));
            }
            note = Some(format!("Không tải được danh sách mới ({e}); đang dùng bản đã lưu."));
        }
    }
    let text = std::fs::read_to_string(&target).map_err(|e| format!("Không đọc được danh sách: {e}"))?;
    let doc: IndexDoc = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("Danh sách mẫu hỏng: {e}"))?;
    Ok((doc.repos, note))
}

/// Danh mục repo có skin chuyển được (nhúng sẵn). Hỏng thì trả danh sách rỗng chứ không làm sập Studio.
fn catalog_repos() -> Vec<Repo> {
    serde_json::from_str::<Vec<Repo>>(CATALOG_JSON).unwrap_or_default()
}

/// Gắn số liệu "skin chuyển được" từ danh mục nhúng vào danh sách tải từ mạng.
fn apply_catalog(repos: &mut [Repo]) {
    let cat: HashMap<String, Repo> = catalog_repos().into_iter().map(|r| (r.repo.clone(), r)).collect();
    for r in repos.iter_mut() {
        if let Some(c) = cat.get(&r.repo) {
            r.ung = c.ung;
            r.gan = c.gan;
            r.rich = c.rich;
        }
    }
}

/// Bậc "chuyển hoặc từ chối" của một tệp .ini và lý do (thứ chưa làm được, rồi khóa bị bỏ qua).
fn verdict_of(path: &Path) -> (Tier, Vec<String>) {
    match rwp_skin::census_ini_file(path) {
        Ok(c) => {
            let j = rwp_skin::judge(&c);
            let mut reasons = j.blockers;
            reasons.extend(j.approx);
            (j.tier, reasons)
        }
        Err(e) => (Tier::ChiLienKet, vec![e]),
    }
}

fn file_key(repo: &str) -> String {
    repo.replace('/', "__")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect()
}

fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(12_000);
    lim.max_image_height = Some(12_000);
    lim.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(lim);
    reader.decode().ok()
}

/// Thu nhỏ còn tối đa THUMB_W×THUMB_H và trộn nền tối cho ảnh có độ trong suốt.
fn to_thumb(img: &image::DynamicImage) -> Thumb {
    let small = img.thumbnail(THUMB_W, THUMB_H).to_rgba8();
    let (w, h) = small.dimensions();
    let mut rgba = small.into_raw();
    const BG: [u32; 3] = [24, 24, 26];
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a < 255 {
            for i in 0..3 {
                px[i] = ((px[i] as u32 * a + BG[i] * (255 - a)) / 255) as u8;
            }
            px[3] = 255;
        }
    }
    Thumb { size: [w as usize, h as usize], rgba }
}

fn save_cache(path: &Path, t: &Thumb) {
    if let Some(buf) = image::RgbaImage::from_raw(t.size[0] as u32, t.size[1] as u32, t.rgba.clone()) {
        let _ = image::DynamicImage::ImageRgba8(buf).to_rgb8().save(path);
    }
}

fn make_thumb(repo: &str, url: &str) -> Option<Thumb> {
    let dir = cache_dir().join("previews");
    let _ = std::fs::create_dir_all(&dir);
    let key = file_key(repo);
    let jpg = dir.join(format!("{key}.jpg"));
    let bad = dir.join(format!("{key}.bad"));

    if let Ok(b) = std::fs::read(&jpg) {
        if let Some(img) = decode(&b) {
            return Some(to_thumb(&img));
        }
        let _ = std::fs::remove_file(&jpg);
    }
    if bad.exists() {
        return None;
    }
    let part = dir.join(format!("{key}.part"));
    if let Err(e) = curl(url, &part, MAX_PREVIEW_BYTES, 25) {
        if e == TOO_BIG {
            let _ = std::fs::write(&bad, b"");
        }
        return None;
    }
    let img = std::fs::read(&part).ok().and_then(|b| decode(&b));
    let _ = std::fs::remove_file(&part);
    match img {
        Some(img) => {
            let t = to_thumb(&img);
            save_cache(&jpg, &t);
            Some(t)
        }
        None => {
            let _ = std::fs::write(&bad, b"");
            None
        }
    }
}

/// Mở trang repo bằng trình duyệt mặc định. Chỉ nhận liên kết github.com.
fn open_url(url: &str) {
    if url.starts_with("https://github.com/") {
        let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
    }
}
