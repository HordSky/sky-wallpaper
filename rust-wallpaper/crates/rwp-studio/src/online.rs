//! Phần cần mạng: kiểm tra/cài bản cập nhật, đăng nhập GitHub (Device Flow), tải video mẫu.
//! Token nằm trong Windows Credential Manager, không ghi ra tệp.
use rwp_common::paths;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use rwp_compiler::{mf::MfSource, FrameSource};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Đặt biến môi trường SKY_GH_CLIENT_ID trước khi build. Không hiện trên giao diện.
pub const CLIENT_ID: Option<&str> = option_env!("SKY_GH_CLIENT_ID");
const LATEST: &str = "https://api.github.com/repos/HordSky/sky-wallpaper/releases/latest";
const SAMPLES: &str = "https://raw.githubusercontent.com/HordSky/sky-wallpaper/main/samples.json";
const MAX_BYTES: usize = 500 * 1024 * 1024;

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Gửi yêu cầu HTTPS. `body` có giá trị = POST dạng form. Chuyển hướng do WinHTTP tự theo.
fn http(url: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let form = "Content-Type: application/x-www-form-urlencoded\r\n";
    request(if body.is_some() { "POST" } else { "GET" }, url, form, body.unwrap_or("").as_bytes())
}

fn http_auth(url: &str, token: &str) -> Result<Vec<u8>, String> {
    request("GET", url, &format!("Authorization: Bearer {token}\r\n"), &[])
}

fn request(verb: &str, url: &str, extra: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("URL phải là https")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let err = |e: windows::core::Error| e.message();
    unsafe {
        let session = Handle(WinHttpOpen(&HSTRING::from("sky-wallpaper"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(err(windows::core::Error::from_thread()));
        }
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 600_000, 120_000).map_err(err)?;
        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0));
        if conn.0.is_null() {
            return Err(err(windows::core::Error::from_thread()));
        }
        let req = Handle(WinHttpOpenRequest(conn.0, &HSTRING::from(verb), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() {
            return Err(err(windows::core::Error::from_thread()));
        }
        // Apps Script trả 302 sau POST: không để WinHTTP tự theo, tự đọc Location rồi GET.
        let inbox_post = verb == "POST" && url == INBOX;
        if inbox_post {
            WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes())).map_err(err)?;
        }
        let headers = wide(&format!("Accept: application/json\r\n{extra}"));
        WinHttpSendRequest(req.0, Some(&headers[..headers.len() - 1]), Some(data.as_ptr() as *const c_void), data.len() as u32, data.len() as u32, 0).map_err(err)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(err)?;
        let (mut code, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut c_void), &mut len, std::ptr::null_mut()).map_err(err)?;
        if inbox_post && matches!(code, 301..=303) {
            let mut location = vec![0u16; 4096];
            let mut bytes = (location.len() * 2) as u32;
            WinHttpQueryHeaders(req.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(location.as_mut_ptr() as *mut c_void), &mut bytes, std::ptr::null_mut()).map_err(err)?;
            let next = String::from_utf16_lossy(&location[..bytes as usize / 2]).trim_end_matches('\0').to_string();
            return http(&next, None);
        }
        if code != 200 && code != 201 {
            return Err(format!("HTTP {code} ({host})"));
        }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).map_err(err)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > MAX_BYTES {
                return Err("Tệp quá lớn".into());
            }
        }
    }
}

fn json<T: serde::de::DeserializeOwned>(url: &str, body: Option<&str>) -> Result<T, String> {
    serde_json::from_slice(&http(url, body)?).map_err(|e| e.to_string())
}

/// Tải tệp và chỉ ghi ra đĩa khi SHA-256 khớp.
fn download(url: &str, sha256: &str, to: PathBuf) -> Result<PathBuf, String> {
    let data = http(url, None)?;
    let mut hash = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &data, &mut hash) }.ok().map_err(|e| e.message())?;
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    if !hex.eq_ignore_ascii_case(sha256.trim()) {
        return Err("SHA-256 không khớp".into());
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&to, data).map_err(|e| e.to_string())?;
    Ok(to)
}

// ------------------------------------------------------------ cập nhật

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Serialize, Deserialize, Default)]
struct UpdateState {
    checked_at: u64,
    found: Option<String>,
}

fn parse_ver(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

fn newer(v: &str) -> bool {
    matches!((parse_ver(v), parse_ver(VERSION)), (Some(a), Some(b)) if a > b)
}

/// Hỏi GitHub tối đa mỗi ngày một lần; đã thấy bản mới thì nhớ lại và không hỏi nữa.
pub fn check_update() -> Option<String> {
    let file = paths::data_dir().join("update.json");
    let mut st: UpdateState = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if let Some(v) = st.found.clone().filter(|v| newer(v)) {
        return Some(v);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs();
    if now.saturating_sub(st.checked_at) < 86_400 {
        return None;
    }
    // Mất mạng thì im lặng, lần mở sau thử lại.
    let rel: Release = json(LATEST, None).ok()?;
    st.checked_at = now;
    st.found = Some(rel.tag_name.trim_start_matches('v').to_string()).filter(|v| newer(v));
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(&file, serde_json::to_vec(&st).ok()?);
    st.found
}

/// Tải bộ cài mới nhất, kiểm tra SHA-256 do GitHub công bố rồi chạy cài im lặng.
pub fn install_update() -> Result<(), String> {
    let rel: Release = json(LATEST, None)?;
    let ver = rel.tag_name.trim_start_matches('v');
    if !newer(ver) {
        return Err("Đang là bản mới nhất".into());
    }
    let name = format!("SkyWallpaper-{ver}-setup.exe");
    let asset = rel.assets.iter().find(|a| a.name == name).ok_or("Bản phát hành không có bộ cài")?;
    let sha = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).ok_or("Bản phát hành không có SHA-256")?;
    let exe = download(&asset.browser_download_url, sha, paths::data_dir().join("update").join(&name))?;
    std::process::Command::new(exe).arg("/S").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

// ------------------------------------------------------------ đăng nhập GitHub

fn user_file() -> PathBuf {
    paths::data_dir().join("github-user.txt")
}

pub fn saved_user() -> Option<String> {
    std::fs::read_to_string(user_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn logout() {
    delete_token();
    clear_token_cache();
    let _ = std::fs::remove_file(user_file());
}

#[derive(Deserialize)]
struct Device {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}
#[derive(Deserialize)]
struct Token {
    access_token: Option<String>,
    refresh_token: Option<String>,
    error: Option<String>,
}

/// GitHub trả 404 khi Client ID không tồn tại (vd. build với chữ mẫu "Iv23...").
fn auth_err(e: String) -> String {
    if e.starts_with("HTTP 404") {
        "Client ID của bản build này không đúng, hãy build lại".into()
    } else {
        e
    }
}

/// Device Flow: `show` nhận mã để hiện lên màn hình; trả về tên tài khoản.
pub fn login(show: impl FnOnce(String)) -> Result<String, String> {
    let id = CLIENT_ID.filter(|s| !s.is_empty()).ok_or("Bản build này chưa có Client ID (SKY_GH_CLIENT_ID)")?;
    let dev: Device = json("https://github.com/login/device/code", Some(&format!("client_id={id}"))).map_err(auth_err)?;
    show(dev.user_code.clone());
    let body = format!("client_id={id}&device_code={}&grant_type=urn:ietf:params:oauth:grant-type:device_code", dev.device_code);
    let mut wait = dev.interval.max(5);
    let mut spent = 0;
    while spent < dev.expires_in {
        std::thread::sleep(Duration::from_secs(wait));
        spent += wait;
        let t: Token = json("https://github.com/login/oauth/access_token", Some(&body))?;
        if let Some(token) = t.access_token {
            let name = user_name(&token)?;
            store_token(&token, &t.refresh_token.unwrap_or_default())?;
            let _ = std::fs::create_dir_all(paths::data_dir());
            std::fs::write(user_file(), &name).map_err(|e| e.to_string())?;
            return Ok(name);
        }
        match t.error.as_deref() {
            Some("authorization_pending") => {}
            Some("slow_down") => wait += 5,
            other => return Err(other.unwrap_or("Đăng nhập thất bại").to_string()),
        }
    }
    Err("Mã đã hết hạn".into())
}

/// Lấy tên tài khoản bằng token (token chỉ nằm trong bộ nhớ rồi bỏ).
fn user_name(token: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    let u: User = serde_json::from_slice(&http_auth("https://api.github.com/user", token)?).map_err(|e| e.to_string())?;
    Ok(u.login)
}

// ------------------------------------------------------------ video mẫu

#[derive(Deserialize, Clone)]
pub struct Sample {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub license: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub thumb: String,
}
#[derive(Deserialize)]
struct SampleList {
    samples: Vec<Sample>,
}

pub fn samples() -> Result<Vec<Sample>, String> {
    // Chưa duyệt video nào thì main chưa có samples.json: coi là danh sách trống.
    match json::<SampleList>(SAMPLES, None) {
        Ok(list) => Ok(list.samples),
        Err(e) if e.starts_with("HTTP 404") => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn download_sample(s: &Sample) -> Result<PathBuf, String> {
    if !["https://github.com/", "https://raw.githubusercontent.com/"].iter().any(|p| s.url.starts_with(p)) {
        return Err("Chỉ tải video mẫu từ GitHub".into());
    }
    let safe: String = s.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).take(60).collect();
    download(&s.url, &s.sha256, paths::data_dir().join("samples").join(format!("{safe}.mp4")))
}

// ------------------------------------------------------------ hồ sơ

#[derive(Default, Clone)]
pub struct Profile {
    pub name: String,
    pub avatar: Vec<u8>,
}

const PROFILE_TTL: u64 = 7 * 24 * 3600;

#[derive(Serialize, Deserialize)]
struct ProfileCache {
    name: String,
    avatar_url: String,
    fetched_at: u64,
}

fn valid_login(login: &str) -> bool {
    !login.is_empty() && login.len() <= 39 && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn profile_paths(login: &str) -> (PathBuf, PathBuf) {
    let dir = paths::data_dir().join("profiles");
    (dir.join(format!("{login}.json")), dir.join(format!("{login}.img")))
}

fn read_profile_cache(login: &str) -> (Option<ProfileCache>, Vec<u8>) {
    let (meta_path, img_path) = profile_paths(login);
    let meta = std::fs::read(&meta_path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let img = std::fs::read(&img_path).unwrap_or_default();
    (meta, img)
}

fn write_profile_cache(login: &str, meta: &ProfileCache, img: &[u8]) {
    let (meta_path, img_path) = profile_paths(login);
    if let Some(dir) = meta_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if !img.is_empty() {
        let _ = std::fs::write(&img_path, img);
    }
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let _ = std::fs::write(&meta_path, bytes);
    }
}

/// Hồ sơ công khai: có token thì gọi API (5000 lượt/giờ) và nhớ đĩa 7 ngày; chưa đăng nhập thì
/// chỉ tải avatar qua `github.com/<user>.png` — không đụng API ẩn danh (60 lượt/giờ theo IP).
pub fn profile(login: &str) -> Result<Profile, String> {
    #[derive(Deserialize)]
    struct User {
        name: Option<String>,
        avatar_url: String,
    }
    if !valid_login(login) {
        return Err("Tên tài khoản GitHub không hợp lệ".into());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs();
    let (cached, cached_img) = read_profile_cache(login);
    if let Some(c) = &cached {
        if now.saturating_sub(c.fetched_at) < PROFILE_TTL && !cached_img.is_empty() {
            return Ok(Profile { name: c.name.clone(), avatar: cached_img });
        }
    }
    if let Ok(token) = valid_token() {
        let url = format!("https://api.github.com/users/{login}");
        if let Ok(u) = http_auth(&url, &token).and_then(|b| serde_json::from_slice::<User>(&b).map_err(|e| e.to_string())) {
            let sep = if u.avatar_url.contains('?') { '&' } else { '?' };
            let avatar = http(&format!("{}{sep}s=128", u.avatar_url), None).unwrap_or_else(|_| cached_img.clone());
            let meta = ProfileCache { name: u.name.unwrap_or_default(), avatar_url: u.avatar_url, fetched_at: now };
            write_profile_cache(login, &meta, &avatar);
            return Ok(Profile { name: meta.name, avatar });
        }
    }
    if let (Some(c), false) = (&cached, cached_img.is_empty()) {
        return Ok(Profile { name: c.name.clone(), avatar: cached_img });
    }
    let name = cached.map(|c| c.name).unwrap_or_default();
    let avatar = http(&format!("https://github.com/{login}.png?size=128"), None).unwrap_or(cached_img);
    Ok(Profile { name, avatar })
}

// ------------------------------------------------------------ token trong Windows Credential Manager

const CRED: &str = "SkyWallpaper.GitHub";

/// Tuần tự hóa việc kiểm tra/làm mới token: refresh token của GitHub chỉ dùng một lần và bị xoay
/// vòng, nên hai luồng cùng refresh sẽ làm hỏng token của nhau (lỗi "Cần đăng nhập GitHub lại").
static TOKEN_LOCK: Mutex<()> = Mutex::new(());
/// Token vừa xác minh còn hạn (tránh gọi /user lặp lại cho từng hồ sơ).
static TOKEN_CHECK: Mutex<Option<(String, Instant)>> = Mutex::new(None);

fn clear_token_cache() {
    *TOKEN_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn store_token(access: &str, refresh: &str) -> Result<(), String> {
    let mut name = wide(CRED);
    let mut blob = format!("{access}\n{refresh}").into_bytes();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| e.message())
}

fn read_token() -> Option<(String, String)> {
    unsafe {
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&HSTRING::from(CRED), CRED_TYPE_GENERIC, None, &mut p).ok()?;
        let bytes = std::slice::from_raw_parts((*p).CredentialBlob, (*p).CredentialBlobSize as usize);
        let text = String::from_utf8_lossy(bytes).into_owned();
        CredFree(p as *const c_void);
        text.split_once('\n').map(|(a, r)| (a.to_string(), r.to_string()))
    }
}

fn delete_token() {
    unsafe {
        let _ = CredDeleteW(&HSTRING::from(CRED), CRED_TYPE_GENERIC, None);
    }
}

/// Token còn dùng được; hết hạn thì tự làm mới. Có khóa để nhiều luồng không refresh chồng nhau.
fn valid_token() -> Result<String, String> {
    const AGAIN: &str = "Cần đăng nhập GitHub lại";
    let _guard = TOKEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (access, refresh) = read_token().ok_or(AGAIN)?;
    if let Some((cached, at)) = TOKEN_CHECK.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        if cached == access && at.elapsed() < Duration::from_secs(120) {
            return Ok(access);
        }
    }
    if user_name(&access).is_ok() {
        *TOKEN_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some((access.clone(), Instant::now()));
        return Ok(access);
    }
    if refresh.is_empty() {
        return Err(AGAIN.into());
    }
    let id = CLIENT_ID.ok_or(AGAIN)?;
    let body = format!("client_id={id}&grant_type=refresh_token&refresh_token={refresh}");
    let t: Token = json("https://github.com/login/oauth/access_token", Some(&body)).map_err(auth_err)?;
    let access = t.access_token.ok_or(AGAIN)?;
    // GitHub xoay vòng refresh token; nếu phản hồi không kèm token mới thì giữ token cũ,
    // không ghi đè bằng chuỗi rỗng.
    let next_refresh = t.refresh_token.filter(|s| !s.is_empty()).unwrap_or(refresh);
    store_token(&access, &next_refresh)?;
    *TOKEN_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some((access.clone(), Instant::now()));
    Ok(access)
}

/// Bỏ qua cache kiểm tra token rồi xác minh/làm mới lại; trả về token mới nếu đã đổi.
fn refresh_if_rotated(old: &str) -> Result<Option<String>, String> {
    clear_token_cache();
    let t = valid_token()?;
    Ok((t != old).then_some(t))
}

fn server_auth_msg(e: String) -> String {
    if e.contains("Cần đăng nhập GitHub lại") {
        "GitHub chưa xác nhận được đăng nhập, thử lại sau".into()
    } else {
        e
    }
}

/// Gửi yêu cầu cần token; máy chủ báo token hết hạn (vd. token vừa hết hạn ngay sau lần kiểm
/// tra trước) thì làm mới rồi thử lại một lần thay vì đăng xuất người dùng.
fn with_token_retry<T>(token: &str, call: impl Fn(&str) -> Result<T, String>) -> Result<T, String> {
    match call(token) {
        Err(e) if e.contains("Cần đăng nhập GitHub lại") => {
            let Some(t) = refresh_if_rotated(token).map_err(|e| format!("Đăng nhập: {e}"))? else {
                return Err(server_auth_msg(e));
            };
            call(&t).map_err(server_auth_msg)
        }
        other => other,
    }
}

pub fn has_token() -> bool {
    read_token().is_some()
}

// ------------------------------------------------------------ gửi video chờ duyệt

/// Trang nhận video (không phải mật khẩu). Có thể đổi bằng SKY_INBOX_URL lúc build.
const INBOX: &str = match option_env!("SKY_INBOX_URL") {
    Some(u) => u,
    None => "https://script.google.com/macros/s/AKfycbyPftRnq0xJ-8pR24jeMT2zJPA-d2wSY7H--qS_q0IebD9d5M77syYIhwnUrbF_9KV6/exec",
};
pub const MAX_SUBMIT: u64 = 50 * 1000 * 1000;

fn terms_file() -> PathBuf {
    paths::data_dir().join("terms-accepted.txt")
}

pub fn terms_accepted() -> Option<String> {
    std::fs::read_to_string(terms_file()).ok().filter(|s| !s.trim().is_empty())
}

pub fn accept_terms() {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs();
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(terms_file(), format!("unix {secs}"));
}

/// Bốn ảnh JPEG nhỏ (base64) lấy ở 1/8, 3/8, 5/8, 7/8 thời lượng.
fn thumbnails(path: &Path) -> Result<Vec<String>, String> {
    let mut src = MfSource::open(path).map_err(|e| e.to_string())?;
    let total = src.info().duration_100ns.unwrap_or(0) as i64;
    let mut out = Vec::new();
    while out.len() < 4 {
        let target = total * (2 * out.len() as i64 + 1) / 8;
        let Some(f) = src.next_frame().map_err(|e| e.to_string())? else { break };
        if f.timestamp_100ns.unwrap_or(i64::MAX) < target {
            continue;
        }
        let rgb: Vec<u8> = f.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let img = image::RgbImage::from_raw(f.width, f.height, rgb).ok_or("Khung hình không hợp lệ")?;
        let small = image::DynamicImage::ImageRgb8(img).thumbnail(320, 320);
        let mut jpg = std::io::Cursor::new(Vec::new());
        small.write_to(&mut jpg, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
        out.push(base64(jpg.get_ref()));
    }
    Ok(out)
}

/// Ảnh bìa cho Thư viện: khung hình ở 1/4 video, lưu cạnh tệp .rwp.
pub fn save_thumb(video: &Path, rwp: &Path) -> Option<()> {
    let mut src = MfSource::open(video).ok()?;
    let target = src.info().duration_100ns.unwrap_or(0) as i64 / 4;
    loop {
        let f = src.next_frame().ok()??;
        if f.timestamp_100ns.unwrap_or(i64::MAX) < target {
            continue;
        }
        let rgb: Vec<u8> = f.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(f.width, f.height, rgb)?);
        return img.thumbnail(1600, 1600).to_rgb8().save(rwp.with_extension("jpg")).ok();
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    error: Option<String>,
    id: Option<String>,
    upload_url: Option<String>,
}

fn inbox(q: serde_json::Value) -> Result<Reply, String> {
    let data = request("POST", INBOX, "Content-Type: text/plain;charset=utf-8\r\n", q.to_string().as_bytes())?;
    let r: Reply = serde_json::from_slice(&data).map_err(|_| "Trang nhận video trả lời không đúng".to_string())?;
    if r.ok {
        Ok(r)
    } else {
        Err(r.error.unwrap_or_else(|| "Gửi thất bại".into()))
    }
}

pub fn submit(path: &Path, name: &str) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size == 0 || size > MAX_SUBMIT {
        return Err("Video phải nhỏ hơn 50 MB".into());
    }
    let agreed = terms_accepted().ok_or("Chưa đồng ý điều khoản")?;
    let token = valid_token().map_err(|e| format!("Đăng nhập: {e}"))?;
    let thumbs = thumbnails(path).map_err(|e| format!("Đọc video: {e}"))?;
    let video = std::fs::read(path).map_err(|e| e.to_string())?;
    let start = with_token_retry(&token, |t| {
        inbox(serde_json::json!({
            "action": "begin", "github_token": t, "name": name.trim(), "size": video.len(),
            "thumbs": &thumbs, "agreed_at": &agreed,
        }))
    })
    .map_err(|e| format!("Xin link tải: {e}"))?;
    let url = start.upload_url.ok_or("Thiếu link tải lên")?;
    request("PUT", &url, "Content-Type: video/mp4\r\n", &video).map_err(|e| format!("Tải lên Drive: {e}"))?;
    let sub_id = start.id;
    with_token_retry(&token, |t| {
        inbox(serde_json::json!({ "action": "finish", "github_token": t, "id": &sub_id }))
    })
    .map_err(|e| format!("Tạo bài chờ duyệt: {e}"))?;
    Ok(())
}

// ------------------------------------------------------------ tim, lượt tải, tên hiển thị

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub likes: std::collections::HashMap<String, u64>,
    pub mine: std::collections::HashSet<String>,
    /// Máy chủ có nhận ra người đăng nhập không; không thì `mine` chưa đáng tin.
    pub known: bool,
    pub names: std::collections::HashMap<String, String>,
    /// Lượt tải từng video mẫu (mã video ⇒ số lượt). Máy chủ trả kèm nếu có; không thì tự hỏi GitHub.
    pub downloads: std::collections::HashMap<String, u64>,
}

fn likes_file(login: &str) -> PathBuf {
    paths::data_dir().join(format!("likes-{login}.txt"))
}

/// Video đã tim, nhớ trên máy để mở lại app vẫn hiện đúng.
pub fn load_likes(login: &str) -> Vec<String> {
    std::fs::read_to_string(likes_file(login)).map(|s| s.lines().map(str::to_owned).collect()).unwrap_or_default()
}

pub fn save_likes(login: &str, mine: &std::collections::HashSet<String>) {
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(likes_file(login), mine.iter().map(String::as_str).collect::<Vec<_>>().join("\n"));
}

/// Mã video mẫu = tên tệp mp4 trên Release.
pub fn sample_id(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or_default().trim_end_matches(".mp4")
}

fn inbox_value(q: serde_json::Value) -> Result<serde_json::Value, String> {
    let data = request("POST", INBOX, "Content-Type: text/plain;charset=utf-8\r\n", q.to_string().as_bytes())?;
    let v: serde_json::Value = serde_json::from_slice(&data).map_err(|_| "Trang nhận video trả lời không đúng".to_string())?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v)
    } else {
        Err(v["error"].as_str().unwrap_or("Gửi thất bại").to_string())
    }
}

fn downloads_file() -> PathBuf {
    paths::data_dir().join("downloads.json")
}

/// Số lượt tải lấy được lần trước (để vẫn hiện khi GitHub tạm không cho hỏi).
pub fn load_downloads() -> std::collections::HashMap<String, u64> {
    std::fs::read(downloads_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_downloads(d: &std::collections::HashMap<String, u64>) {
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(downloads_file(), serde_json::to_vec(d).unwrap_or_default());
}

fn parse_downloads(r: &serde_json::Value) -> std::collections::HashMap<String, u64> {
    let mut out = std::collections::HashMap::new();
    for a in r["assets"].as_array().into_iter().flatten() {
        if let (Some(id), Some(n)) = (a["name"].as_str().and_then(|s| s.strip_suffix(".mp4")), a["download_count"].as_u64()) {
            out.insert(id.to_owned(), n);
        }
    }
    out
}

/// Hỏi API GitHub. Có token người dùng ⇒ 5000 lượt/giờ thay vì 60 lượt/giờ dùng chung theo IP.
fn fetch_downloads(token: Option<&str>) -> Result<std::collections::HashMap<String, u64>, String> {
    const URL: &str = "https://api.github.com/repos/HordSky/sky-wallpaper/releases/tags/samples";
    let data = match token {
        Some(t) => http_auth(URL, t)?,
        None => http(URL, None)?,
    };
    let r: serde_json::Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    Ok(parse_downloads(&r))
}

/// Lỗi phần nào thì phần đó để trống, danh sách mẫu vẫn hiện.
pub fn stats() -> Stats {
    let token = if has_token() { valid_token().ok() } else { None };
    let mut out: Stats = inbox_value(serde_json::json!({ "action": "stats", "github_token": token }))
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    // Lượt tải: ưu tiên số liệu máy chủ trả kèm (Apps Script dùng token riêng, không bị giới hạn
    // 60 lượt/giờ theo IP của API công khai); chưa có thì hỏi GitHub bằng token người dùng nếu
    // đã đăng nhập, cuối cùng mới hỏi ẩn danh.
    if out.downloads.is_empty() {
        let fetched = match token.as_deref() {
            Some(t) => fetch_downloads(Some(t)).or_else(|_| fetch_downloads(None)),
            None => fetch_downloads(None),
        };
        if let Some(d) = fetched.ok().filter(|d| !d.is_empty()) {
            out.downloads = d;
        }
    }
    // Lấy được số mới thì nhớ lại; API lỗi/hết lượt thì vẫn hiện số lần trước thay vì 0.
    if out.downloads.is_empty() {
        out.downloads = load_downloads();
    } else {
        save_downloads(&out.downloads);
    }
    out
}

/// Bật/tắt tim, trả về tổng tim mới.
pub fn set_like(id: &str, on: bool) -> Result<u64, String> {
    let token = valid_token().map_err(|e| format!("Đăng nhập: {e}"))?;
    let v = with_token_retry(&token, |t| {
        inbox_value(serde_json::json!({ "action": "like", "github_token": t, "id": id, "on": on }))
    })?;
    Ok(v["likes"].as_u64().unwrap_or_default())
}

pub fn set_name(name: &str) -> Result<String, String> {
    let token = valid_token().map_err(|e| format!("Đăng nhập: {e}"))?;
    let v = with_token_retry(&token, |t| {
        inbox_value(serde_json::json!({ "action": "set_name", "github_token": t, "name": name }))
    })?;
    Ok(v["name"].as_str().unwrap_or_default().to_string())
}

pub fn image_bytes(url: &str) -> Option<Vec<u8>> {
    http(url, None).ok()
}
