//! Tự chọn skin chính trong một kho Rainmeter có nhiều tệp `.ini`.
//!
//! Một kho thường chứa skin chính cùng skin phụ: thông báo cập nhật, cài đặt, hướng dẫn...
//! Hàm ở đây chấm điểm từng tệp (tên + kết quả chuyển thật) để bấm "Chọn" là ra đúng skin chính.

use crate::ini::{convert_ini_file, ConvertResult};
use std::path::{Path, PathBuf};

/// Điểm của tệp không chuyển được hoặc không có phần tử nào (không bao giờ được chọn nếu còn tệp khác).
pub const SCORE_UNUSABLE: i64 = i64::MIN / 4;

/// Từ trong tên tệp/thư mục cho thấy đây là skin phụ, gần như chắc chắn không phải skin chính.
const SECONDARY_HEAVY: &[&str] = &[
    "update", "updater", "updates", "notice", "notification", "welcome", "readme", "changelog", "rainstaller",
    "installer", "install", "setup", "uninstall", "license", "licence", "credits", "credit", "donate",
    "tutorial", "debug", "test", "tests", "newversion",
];

/// Từ gợi ý skin phụ ở mức nhẹ hơn (bảng cài đặt, ví dụ...).
const SECONDARY_LIGHT: &[&str] = &[
    "settings", "setting", "config", "options", "about", "help", "intro", "example", "sample", "demo", "popup",
    "popups", "tooltip", "menu", "background", "bg",
];

/// Từ gợi ý skin chính.
const MAIN_WORDS: &[&str] = &["main", "clock", "time", "skin", "widget", "player", "weather", "calendar", "system", "cpu", "ram", "music", "date"];

/// Tách tên thành các từ thường: theo ký tự không phải chữ/số và theo chỗ đổi từ thường sang HOA
/// (`UpdateNotice` -> `update`, `notice`).
pub fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Điểm chỉ dựa vào đường dẫn tương đối trong kho (vd. `Clock/Clock.ini`).
pub fn score_label(label: &str) -> i64 {
    let norm = label.replace('\\', "/");
    let mut parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
    let Some(file) = parts.pop() else { return 0 };
    let stem = file.rsplit_once('.').map(|x| x.0).unwrap_or(file);
    let parent = parts.last().copied();

    let mut s: i64 = 0;
    let stem_words = words(stem);
    // Tên tệp quyết định nhiều nhất; thư mục chứa chỉ phạt nhẹ hơn (vd. `Update/Main.ini`).
    for w in &stem_words {
        if SECONDARY_HEAVY.contains(&w.as_str()) {
            s -= 1000;
        } else if SECONDARY_LIGHT.contains(&w.as_str()) {
            s -= 300;
        } else if MAIN_WORDS.contains(&w.as_str()) {
            s += 40;
        }
    }
    for dir in &parts {
        for w in words(dir) {
            if SECONDARY_HEAVY.contains(&w.as_str()) {
                s -= 400;
            } else if SECONDARY_LIGHT.contains(&w.as_str()) {
                s -= 120;
            }
        }
    }
    if let Some(p) = parent {
        if !squash(p).is_empty() && squash(p) == squash(stem) {
            s += 60;
        }
    }
    s -= 4 * parts.len() as i64;
    s
}

/// Điểm cộng/trừ theo kết quả chuyển thật.
pub fn score_result(r: &ConvertResult) -> i64 {
    let n = r.skin.elements.len();
    if n == 0 {
        return SCORE_UNUSABLE;
    }
    // Skin chính thường nhiều phần tử hơn hẳn skin phụ (nền, thông báo, bảng cài đặt).
    let mut s = (n.min(60) as i64) * 6;
    if !r.skin.measures.is_empty() {
        s += 30;
    }
    s -= (r.stats.unsupported as i64 * 3).min(60);
    if r.skin.w * r.skin.h < 2500.0 {
        s -= 50;
    }
    s
}

/// Chấm điểm một tệp: đường dẫn + chuyển thử trong bộ nhớ (không ghi gì ra đĩa).
pub fn score_file(label: &str, path: &Path) -> i64 {
    match convert_ini_file(path, None) {
        Ok(r) => {
            let base = score_result(&r);
            if base == SCORE_UNUSABLE {
                SCORE_UNUSABLE
            } else {
                base + score_label(label)
            }
        }
        Err(_) => SCORE_UNUSABLE,
    }
}

/// Xếp hạng các tệp, tốt nhất trước. Trả về `(chỉ số trong danh sách gốc, điểm)`.
/// Điểm bằng nhau thì giữ thứ tự gốc (danh sách đã sắp theo tên).
pub fn rank(items: &[(String, PathBuf)]) -> Vec<(usize, i64)> {
    let mut v: Vec<(usize, i64)> = items.iter().enumerate().map(|(i, (l, p))| (i, score_file(l, p))).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// Chỉ số của skin chính, hoặc `None` nếu không tệp nào chuyển ra phần tử nào.
pub fn pick_main(items: &[(String, PathBuf)]) -> Option<usize> {
    rank(items).into_iter().next().filter(|(_, s)| *s > SCORE_UNUSABLE).map(|(i, _)| i)
}

// ---------------------------------------------------------------------------------------------
// Xếp hạng kèm bậc "chuyển hoặc từ chối": skin chuyển được đứng trước skin có thứ chưa hỗ trợ.
// ---------------------------------------------------------------------------------------------

use crate::ini::{census_ini_file, judge, Tier};

/// Kết quả xếp hạng một tệp, kèm lý do bậc.
#[derive(Clone, Debug)]
pub struct Ranked {
    /// Chỉ số trong danh sách gốc.
    pub index: usize,
    pub score: i64,
    pub tier: Tier,
    /// Các thứ chưa làm được (khi `tier` là `ChiLienKet`).
    pub blockers: Vec<String>,
    /// Các khóa bị bỏ qua hoặc làm gần đúng.
    pub approx: Vec<String>,
}

impl Ranked {
    /// Có thể bật tự động mà không bỏ sót phần nào chưa hiểu.
    pub fn is_convertible(&self) -> bool {
        self.score > SCORE_UNUSABLE && self.tier != Tier::ChiLienKet
    }
}

/// Như [`rank`], nhưng tệp chuyển được (ứng viên hoặc gần đúng) luôn đứng trước tệp còn thứ chưa hỗ trợ.
/// Trong cùng nhóm vẫn xếp theo điểm "skin chính". Tệp không có phần tử nào xuống cuối.
pub fn rank_judged(items: &[(String, PathBuf)]) -> Vec<Ranked> {
    let mut v: Vec<Ranked> = items
        .iter()
        .enumerate()
        .map(|(index, (label, path))| {
            let score = score_file(label, path);
            let (mut tier, mut blockers, approx) = match census_ini_file(path) {
                Ok(c) => {
                    let j = judge(&c);
                    (j.tier, j.blockers, j.approx)
                }
                Err(e) => (Tier::ChiLienKet, vec![e], Vec::new()),
            };
            if score == SCORE_UNUSABLE {
                tier = Tier::ChiLienKet;
                if blockers.is_empty() {
                    blockers.push("không có phần tử nào chuyển được".to_string());
                }
            }
            Ranked { index, score, tier, blockers, approx }
        })
        .collect();
    v.sort_by(|a, b| {
        b.is_convertible()
            .cmp(&a.is_convertible())
            .then(b.score.cmp(&a.score))
            .then(a.index.cmp(&b.index))
    });
    v
}
