//! Đa ngôn ngữ cho giao diện (15 ngôn ngữ). Khóa tra cứu là chính chuỗi tiếng Việt gốc,
//! nên chuỗi nào chưa có bản dịch thì tự hiện tiếng Việt thay vì hiện trống.
//! Bảng dịch nằm trong `i18n.tsv` (cột 1 = tiếng Việt, rồi 14 cột theo thứ tự `ALL`, bỏ Vi).
//! Chỗ cần chèn giá trị dùng `{0}`, `{1}`… và gọi `trf`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Lang {
    Vi = 0,
    En,
    Zh,
    Es,
    Hi,
    Ar,
    Fr,
    Pt,
    Ru,
    Ja,
    De,
    Ko,
    Id,
    Tr,
    It,
}

/// Thứ tự cột trong `i18n.tsv`.
pub const ALL: [Lang; 15] = [
    Lang::Vi,
    Lang::En,
    Lang::Zh,
    Lang::Es,
    Lang::Hi,
    Lang::Ar,
    Lang::Fr,
    Lang::Pt,
    Lang::Ru,
    Lang::Ja,
    Lang::De,
    Lang::Ko,
    Lang::Id,
    Lang::Tr,
    Lang::It,
];

impl Lang {
    pub fn code(self) -> &'static str {
        ["vi", "en", "zh", "es", "hi", "ar", "fr", "pt", "ru", "ja", "de", "ko", "id", "tr", "it"][self as usize]
    }

    /// Tên ngôn ngữ viết bằng chính ngôn ngữ đó (để người dùng nhận ra trong danh sách chọn).
    pub fn native_name(self) -> &'static str {
        [
            "Tiếng Việt",
            "English",
            "简体中文",
            "Español",
            "हिन्दी",
            "العربية",
            "Français",
            "Português",
            "Русский",
            "日本語",
            "Deutsch",
            "한국어",
            "Bahasa Indonesia",
            "Türkçe",
            "Italiano",
        ][self as usize]
    }

    /// Nhận mã như `vi`, `en-US`, `zh_CN`, `pt-BR` (chỉ xét phần ngôn ngữ trước dấu `-`/`_`).
    pub fn from_code(code: &str) -> Option<Lang> {
        let head = code.trim().split(|c| c == '-' || c == '_').next()?.to_ascii_lowercase();
        ALL.iter().copied().find(|l| l.code() == head)
    }

    /// Ngôn ngữ viết từ phải sang trái.
    pub fn is_rtl(self) -> bool {
        self == Lang::Ar
    }

    /// Đổi từ mã ngôn ngữ chính của Windows (LANGID & 0x3FF).
    #[cfg_attr(not(windows), allow(dead_code))]
    fn from_primary_langid(p: u16) -> Option<Lang> {
        Some(match p {
            0x2A => Lang::Vi,
            0x09 => Lang::En,
            0x04 => Lang::Zh,
            0x0A => Lang::Es,
            0x39 => Lang::Hi,
            0x01 => Lang::Ar,
            0x0C => Lang::Fr,
            0x16 => Lang::Pt,
            0x19 => Lang::Ru,
            0x11 => Lang::Ja,
            0x07 => Lang::De,
            0x12 => Lang::Ko,
            0x21 => Lang::Id,
            0x1F => Lang::Tr,
            0x10 => Lang::It,
            _ => return None,
        })
    }
}

#[cfg(windows)]
mod sys {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetUserDefaultUILanguage() -> u16;
    }
}

/// Ngôn ngữ giao diện của Windows nếu thuộc 15 ngôn ngữ được hỗ trợ.
/// Ngoài danh sách → tiếng Anh (trên Windows) vì người dùng không đọc được tiếng Việt.
pub fn system_lang() -> Lang {
    #[cfg(windows)]
    {
        let id = unsafe { sys::GetUserDefaultUILanguage() };
        return Lang::from_primary_langid(id & 0x3FF).unwrap_or(Lang::En);
    }
    #[cfg(not(windows))]
    {
        std::env::var("LANG").ok().and_then(|v| Lang::from_code(&v)).unwrap_or(Lang::En)
    }
}

/// Ngôn ngữ theo cài đặt: chuỗi rỗng hoặc mã lạ = tự theo Windows.
pub fn resolve(setting: &str) -> Lang {
    Lang::from_code(setting).unwrap_or_else(system_lang)
}

static CUR: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CUR.store(lang as u8, Ordering::Relaxed);
}

pub fn get() -> Lang {
    ALL[CUR.load(Ordering::Relaxed) as usize]
}

const RAW: &str = include_str!("i18n.tsv");

fn table() -> &'static HashMap<&'static str, Vec<&'static str>> {
    static T: OnceLock<HashMap<&'static str, Vec<&'static str>>> = OnceLock::new();
    T.get_or_init(|| {
        RAW.lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| {
                let mut it = l.split('\t');
                let key = it.next()?;
                Some((key, it.collect::<Vec<_>>()))
            })
            .collect()
    })
}

/// Bản dịch của `vi` theo ngôn ngữ hiện tại; không có bản dịch thì trả lại chính `vi`.
pub fn tr(vi: &str) -> String {
    let lang = get();
    if lang == Lang::Vi {
        return vi.to_string();
    }
    table()
        .get(vi)
        .and_then(|cols| cols.get(lang as usize - 1))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| vi.to_string())
}

/// Như `tr` nhưng thay `{0}`, `{1}`… bằng các giá trị trong `args`.
pub fn trf<S: AsRef<str>>(vi: &str, args: &[S]) -> String {
    let mut s = tr(vi);
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a.as_ref());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(s: &str) -> Vec<String> {
        let mut v: Vec<String> = (0..10).map(|i| format!("{{{i}}}")).filter(|p| s.contains(p.as_str())).collect();
        v.sort();
        v
    }

    #[test]
    fn moi_hang_du_15_cot_va_khong_rong() {
        for (n, line) in RAW.lines().enumerate() {
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols.len(), 15, "dòng {} ({}) có {} cột", n + 1, cols[0], cols.len());
            assert!(cols.iter().all(|c| !c.trim().is_empty()), "dòng {} có ô trống", n + 1);
        }
    }

    #[test]
    fn placeholder_khop_moi_ngon_ngu() {
        for line in RAW.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            let want = placeholders(cols[0]);
            for (i, c) in cols.iter().enumerate().skip(1) {
                assert_eq!(placeholders(c), want, "{} / {}", cols[0], ALL[i].code());
            }
        }
    }

    #[test]
    fn khong_trung_khoa() {
        let mut seen = std::collections::HashSet::new();
        for line in RAW.lines() {
            assert!(seen.insert(line.split('\t').next().unwrap()), "trùng khóa: {line}");
        }
    }

    #[test]
    fn nhan_ma_ngon_ngu() {
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_code("zh_CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("pt-BR"), Some(Lang::Pt));
        assert_eq!(Lang::from_code("VI"), Some(Lang::Vi));
        assert_eq!(Lang::from_code(""), None);
        assert_eq!(Lang::from_code("xx"), None);
        for l in ALL {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
    }

    #[test]
    fn langid_windows() {
        assert_eq!(Lang::from_primary_langid(0x2A), Some(Lang::Vi));
        assert_eq!(Lang::from_primary_langid(0x04), Some(Lang::Zh));
        assert_eq!(Lang::from_primary_langid(0x7F), None);
    }

    // Một test duy nhất đổi ngôn ngữ toàn cục, để các test chạy song song không giẫm lên nhau.
    #[test]
    fn dich_va_thay_gia_tri() {
        set(Lang::Vi);
        assert_eq!(tr("Hủy"), "Hủy");
        set(Lang::En);
        assert_eq!(tr("Hủy"), "Cancel");
        assert_eq!(tr("chuỗi chưa có trong bảng"), "chuỗi chưa có trong bảng");
        assert_eq!(trf("Đã áp dụng: {0}", &["a.rwp"]), "Applied: a.rwp");
        assert_eq!(trf("Đã xóa {0} (giải phóng {1})", &["x", "2 MB"]), "Deleted x (freed 2 MB)");
        set(Lang::Ja);
        assert_eq!(tr("Hủy"), "キャンセル");
        set(Lang::It);
        assert_eq!(tr("Thoát hoàn toàn"), "Esci completamente");
        set(Lang::Vi);
    }
}
