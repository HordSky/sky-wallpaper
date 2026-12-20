//! Quét hàng loạt: `cargo run --release -p rwp-skin --example scan -- <thư mục gốc chứa các repo>`
//! Mỗi skin in một dòng JSON ra stdout (đã flush) để tổng hợp ngoài.
use std::io::Write;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().map(|x| x.eq_ignore_ascii_case("ini")).unwrap_or(false) {
            out.push(p);
        }
    }
}

fn main() {
    let root = std::env::args().nth(1).expect("thiếu thư mục gốc");
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    files.sort();
    let stdout = std::io::stdout();
    let mut o = stdout.lock();
    for p in files {
        let rel = p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().to_string();
        if std::env::var_os("SCAN_TRACE").is_some() {
            eprintln!("{}", p.display());
        }
        let census = std::panic::catch_unwind(|| rwp_skin::census_ini_file(&p));
        let census = match census {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                let _ = writeln!(o, "{}", serde_json::json!({"f": rel, "err": e}));
                continue;
            }
            Err(_) => {
                let _ = writeln!(o, "{}", serde_json::json!({"f": rel, "panic": "census"}));
                continue;
            }
        };
        if !census.is_skin {
            continue;
        }
        let conv = std::panic::catch_unwind(|| rwp_skin::convert_ini_file(&p, None));
        let (stats, warns, w, h, lic, nm, ne) = match conv {
            Ok(Ok(r)) => (
                (r.stats.measures_ok, r.stats.elements_ok, r.stats.unsupported),
                r.warnings,
                r.skin.w,
                r.skin.h,
                r.skin.license.unwrap_or_default(),
                r.skin.measures.len(),
                r.skin.elements.len(),
            ),
            Ok(Err(e)) => {
                let _ = writeln!(o, "{}", serde_json::json!({"f": rel, "cerr": e}));
                continue;
            }
            Err(_) => {
                let _ = writeln!(o, "{}", serde_json::json!({"f": rel, "panic": "convert"}));
                continue;
            }
        };
        let verdict = rwp_skin::judge(&census);
        let tier = match verdict.tier {
            rwp_skin::Tier::UngVien => "ungvien",
            rwp_skin::Tier::GanDung => "gandung",
            rwp_skin::Tier::ChiLienKet => "lienket",
        };
        let meters: Vec<_> = census.meters.iter().map(|m| serde_json::json!([m.kind, m.hidden, m.keys])).collect();
        let measures: Vec<_> = census.measures.iter().map(|m| serde_json::json!([m.kind, m.keys])).collect();
        let _ = writeln!(
            o,
            "{}",
            serde_json::json!({
                "f": rel, "ok": stats, "w": w, "h": h, "lic": lic, "nm": nm, "ne": ne,
                "warn": warns, "rm": census.rainmeter_keys, "meters": meters, "measures": measures,
                "loadw": census.load_warnings, "tier": tier, "blk": verdict.blockers, "apx": verdict.approx
            })
        );
        let _ = o.flush();
    }
}
