//! Kiểm thử: biến tự tham chiếu, biểu thức lồng sâu (không được sập) và bộ phân loại "chuyển hoặc từ chối".
use rwp_skin::{census_ini_file, convert_ini_str, judge, Element, Tier};
use std::path::PathBuf;

fn tmp_ini(name: &str, text: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rwp-audit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("skin.ini");
    std::fs::write(&p, text).unwrap();
    p
}

fn x_of_first_text(text: &str) -> Option<f32> {
    let r = convert_ini_str(text, "t", None);
    r.skin.elements.iter().find_map(|e| match e {
        Element::Text { x, .. } => Some(*x),
        _ => None,
    })
}

#[test]
fn bien_tu_tham_chieu_dung_gia_tri_truoc_do() {
    let t = "[Variables]\nScale=2\nScale=(#Scale#*3)\n[M]\nMeter=String\nText=hi\nX=(10*#Scale#)\nY=0\n";
    assert_eq!(x_of_first_text(t), Some(60.0));
}

#[test]
fn bien_tu_tham_chieu_khong_co_gia_tri_truoc_khong_sap() {
    // Trường hợp thật từ skin Campania: Scale chỉ khai báo bằng chính nó. Trước đây tràn ngăn xếp.
    let t = "[Rainmeter]\n[Variables]\nScale = (#Scale#*#MainScale#)\n[M]\nMeter=Image\nX=(10*#Scale#)\n";
    let _ = convert_ini_str(t, "t", None);
}

#[test]
fn bieu_thuc_long_rat_sau_khong_sap() {
    let deep = format!("{}1{}", "(".repeat(50_000), ")".repeat(50_000));
    let t = format!("[M]\nMeter=String\nText=hi\nX={deep}\nY=0\n");
    let _ = convert_ini_str(&t, "t", None);
    let minus = "-".repeat(50_000);
    let t = format!("[M]\nMeter=String\nText=hi\nX={minus}1\nY=0\n");
    let _ = convert_ini_str(&t, "t", None);
}

#[test]
fn bar_va_nen_solidcolor_khong_bo_goc() {
    let t = "[A]\nMeter=Bar\nMeasureName=C\nW=100\nH=10\n[B]\nMeter=Image\nSolidColor=0,0,0,255\nW=50\nH=20\n";
    let r = convert_ini_str(t, "t", None);
    for e in &r.skin.elements {
        match e {
            Element::Bar { r, .. } | Element::Rrect { r, .. } => assert_eq!(*r, 0.0),
            _ => {}
        }
    }
}

const DONG_HO: &str = "[Rainmeter]\nUpdate=1000\n[mTime]\nMeasure=Time\nFormat=%H:%M\n\
[Gio]\nMeter=String\nMeasureName=mTime\nX=10\nY=10\nW=200\nH=40\nFontSize=20\nFontColor=255,255,255\nAntiAlias=1\nLeftMouseUpAction=[\"calc.exe\"]\n";

#[test]
fn dong_ho_don_gian_la_ung_vien() {
    let p = tmp_ini("dongho", DONG_HO);
    let c = census_ini_file(&p).unwrap();
    assert!(c.is_skin);
    let v = judge(&c);
    assert_eq!(v.tier, Tier::UngVien, "{:?} {:?}", v.blockers, v.approx);
}

#[test]
fn anh_png_roi_la_chi_lien_ket() {
    let t = format!("{DONG_HO}[Logo]\nMeter=Image\nImageName=#@#logo.png\nX=0\nY=0\n");
    let v = judge(&census_ini_file(&tmp_ini("anh", &t)).unwrap());
    assert_eq!(v.tier, Tier::ChiLienKet);
    assert!(v.blockers.iter().any(|b| b.contains("Image")), "{:?}", v.blockers);
}

#[test]
fn khoa_la_bi_ghi_lai_la_gan_dung_khong_im_lang() {
    let t = DONG_HO.replace("AntiAlias=1", "StringCase=Upper");
    let v = judge(&census_ini_file(&tmp_ini("khoala", &t)).unwrap());
    assert_eq!(v.tier, Tier::GanDung);
    assert!(v.approx.iter().any(|a| a == "string.stringcase"), "{:?}", v.approx);
}

#[test]
fn shape_path_va_plugin_la_chi_lien_ket() {
    let t = "[Rainmeter]\n[mLua]\nMeasure=Script\nScriptFile=a.lua\n[S]\nMeter=Shape\nShape=Path P | Fill Color 255,0,0\nP=0,0 | LineTo 10,10\n";
    let v = judge(&census_ini_file(&tmp_ini("path", t)).unwrap());
    assert_eq!(v.tier, Tier::ChiLienKet);
    assert!(v.blockers.iter().any(|b| b == "shape path"), "{:?}", v.blockers);
    assert!(v.blockers.iter().any(|b| b == "measure script"), "{:?}", v.blockers);
}

#[test]
fn shape_extend_khong_tinh_la_khoa_la() {
    let t = "[Rainmeter]\n[S]\nMeter=Shape\nMyFill=Fill Color 10,20,30 | StrokeWidth 0\nShape=Rectangle 0,0,100,20,4 | Extend MyFill\n";
    let v = judge(&census_ini_file(&tmp_ini("extend", t)).unwrap());
    assert_eq!(v.tier, Tier::UngVien, "{:?} {:?}", v.blockers, v.approx);
}

#[test]
fn toa_do_tuong_doi_sau_chu_tu_do_kich_thuoc_la_gan_dung() {
    let t = "[Rainmeter]\n[A]\nMeter=String\nText=hello\nX=0\nY=0\n[B]\nMeter=String\nText=world\nX=0\nY=2R\n";
    let v = judge(&census_ini_file(&tmp_ini("rel", t)).unwrap());
    assert_eq!(v.tier, Tier::GanDung);
    assert!(v.approx.iter().any(|a| a.contains("tương đối")), "{:?}", v.approx);
}

#[test]
fn xep_hang_dua_skin_chuyen_duoc_len_truoc_skin_dung_anh() {
    use rwp_skin::pick::rank_judged;
    let dir = std::env::temp_dir().join(format!("rwp-rank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Skin "Main" có nhiều phần tử nhưng dùng ảnh PNG: điểm cao hơn, nhưng KHÔNG chuyển được.
    let mut main = String::from("[Rainmeter]\n[Logo]\nMeter=Image\nImageName=logo.png\nX=0\nY=0\n");
    for i in 0..10 {
        main.push_str(&format!("[T{i}]\nMeter=String\nText=Hello\nX=0\nY={}\nFontSize=14\n", i * 20));
    }
    std::fs::write(dir.join("Main.ini"), main).unwrap();
    std::fs::write(dir.join("Clock.ini"), DONG_HO).unwrap();
    let items = vec![("Main.ini".to_string(), dir.join("Main.ini")), ("Clock.ini".to_string(), dir.join("Clock.ini"))];
    let r = rank_judged(&items);
    assert_eq!(r[0].index, 1, "skin đồng hồ chuyển được phải đứng đầu: {r:?}");
    assert!(r[0].is_convertible());
    assert_eq!(r[1].tier, Tier::ChiLienKet);
    assert!(!r[1].is_convertible());
    assert!(r[1].blockers.iter().any(|b| b.contains("Image")));
}
