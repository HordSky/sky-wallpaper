//! Linux / Unix online features for `rwp-studio` (zero heavy TLS/HTTP crate dependencies).
//! Uses system `curl`, `sha256sum`, and `ffmpeg` CLI on demand when the user interacts with online tabs.

use rwp_common::paths;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CLIENT_ID: Option<&str> = option_env!("SKY_GH_CLIENT_ID");
const LATEST: &str = "https://api.github.com/repos/HordSky/sky-wallpaper/releases/latest";
const SAMPLES: &str = "https://raw.githubusercontent.com/HordSky/sky-wallpaper/main/samples.json";
const INBOX: &str = match option_env!("SKY_INBOX_URL") {
    Some(u) => u,
    None => "https://script.google.com/macros/s/AKfycbyPftRnq0xJ-8pR24jeMT2zJPA-d2wSY7H--qS_q0IebD9d5M77syYIhwnUrbF_9KV6/exec",
};
pub const MAX_SUBMIT: u64 = 50 * 1000 * 1000;

fn curl_get(url: &str, token: Option<&str>) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-fsSL", "--max-time", "60", "-H", "Accept: application/json", "-A", "sky-wallpaper"]);
    if let Some(t) = token {
        cmd.args(["-H", &format!("Authorization: Bearer {t}")]);
    }
    let out = cmd.arg(url).output().map_err(|e| format!("curl not found: {e}"))?;
    if !out.status.success() {
        return Err(format!("HTTP error ({})", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

fn curl_post(url: &str, content_type: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "60",
            "-X",
            "POST",
            "-H",
            "Accept: application/json",
            "-H",
            &format!("Content-Type: {content_type}"),
            "-A",
            "sky-wallpaper",
            "--data-binary",
            "@-",
            url,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl not found: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(body);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("HTTP error ({})", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

fn curl_put_file(url: &str, path: &Path, content_type: &str) -> Result<(), String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "300",
            "-X",
            "PUT",
            "-H",
            &format!("Content-Type: {content_type}"),
            "-T",
        ])
        .arg(path)
        .arg(url)
        .output()
        .map_err(|e| format!("curl not found: {e}"))?;
    if !out.status.success() {
        return Err(format!("Upload failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|e| format!("sha256sum not found: {e}"))?;
    if !out.status.success() {
        return Err("sha256sum failed".into());
    }
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "Empty sha256sum output".into())
}

fn json_get<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    serde_json::from_slice(&curl_get(url, None)?).map_err(|e| e.to_string())
}

fn json_post_form<T: serde::de::DeserializeOwned>(url: &str, body: &str) -> Result<T, String> {
    serde_json::from_slice(&curl_post(url, "application/x-www-form-urlencoded", body.as_bytes())?)
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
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
    let rel: Release = json_get(LATEST).ok()?;
    st.checked_at = now;
    st.found = Some(rel.tag_name.trim_start_matches('v').to_string()).filter(|v| newer(v));
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(&file, serde_json::to_vec(&st).ok()?);
    st.found
}

pub fn install_update() -> Result<(), String> {
    crate::sys::open_url("https://github.com/HordSky/sky-wallpaper/releases/latest");
    Ok(())
}

fn user_file() -> PathBuf {
    paths::data_dir().join("github-user.txt")
}

fn token_file() -> PathBuf {
    paths::data_dir().join("github-token")
}

pub fn saved_user() -> Option<String> {
    std::fs::read_to_string(user_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn logout() {
    let _ = std::fs::remove_file(token_file());
    let _ = std::fs::remove_file(user_file());
}

fn store_token(access: &str, refresh: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(paths::data_dir());
    let p = token_file();
    std::fs::write(&p, format!("{access}\n{refresh}")).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn read_token() -> Option<(String, String)> {
    let text = std::fs::read_to_string(token_file()).ok()?;
    text.split_once('\n').map(|(a, r)| (a.to_string(), r.to_string()))
}

pub fn has_token() -> bool {
    read_token().is_some()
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

fn user_name(token: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    let u: User = serde_json::from_slice(&curl_get("https://api.github.com/user", Some(token))?)
        .map_err(|e| e.to_string())?;
    Ok(u.login)
}

fn valid_token() -> Result<String, String> {
    const AGAIN: &str = "Please sign in to GitHub again";
    let (access, refresh) = read_token().ok_or(AGAIN)?;
    if user_name(&access).is_ok() {
        return Ok(access);
    }
    let id = CLIENT_ID.ok_or(AGAIN)?;
    let body = format!("client_id={id}&grant_type=refresh_token&refresh_token={refresh}");
    let t: Token = json_post_form("https://github.com/login/oauth/access_token", &body)?;
    let access = t.access_token.ok_or(AGAIN)?;
    store_token(&access, &t.refresh_token.unwrap_or_default())?;
    Ok(access)
}

pub fn login(show: impl FnOnce(String)) -> Result<String, String> {
    let id = CLIENT_ID.filter(|s| !s.is_empty()).ok_or("This build has no GitHub Client ID (SKY_GH_CLIENT_ID)")?;
    let dev: Device = json_post_form("https://github.com/login/device/code", &format!("client_id={id}"))?;
    show(dev.user_code.clone());
    let body = format!(
        "client_id={id}&device_code={}&grant_type=urn:ietf:params:oauth:grant-type:device_code",
        dev.device_code
    );
    let mut wait = dev.interval.max(5);
    let mut spent = 0;
    while spent < dev.expires_in {
        std::thread::sleep(Duration::from_secs(wait));
        spent += wait;
        let t: Token = json_post_form("https://github.com/login/oauth/access_token", &body)?;
        if let Some(token) = t.access_token {
            let name = user_name(&token)?;
            store_token(&token, &t.refresh_token.unwrap_or_default())?;
            let _ = std::fs::write(user_file(), &name);
            return Ok(name);
        }
        match t.error.as_deref() {
            Some("authorization_pending") => {}
            Some("slow_down") => wait += 5,
            other => return Err(other.unwrap_or("Sign-in failed").to_string()),
        }
    }
    Err("Device code expired".into())
}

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
    match json_get::<SampleList>(SAMPLES) {
        Ok(list) => Ok(list.samples),
        Err(e) => Err(e),
    }
}

pub fn download_sample(s: &Sample) -> Result<PathBuf, String> {
    if !["https://github.com/", "https://raw.githubusercontent.com/"].iter().any(|p| s.url.starts_with(p)) {
        return Err("Only GitHub sample URLs are allowed".into());
    }
    let safe: String = s.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).take(60).collect();
    let to = paths::data_dir().join("samples").join(format!("{safe}.mp4"));
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let data = curl_get(&s.url, None)?;
    std::fs::write(&to, data).map_err(|e| e.to_string())?;
    let hex = sha256_file(&to)?;
    if !hex.eq_ignore_ascii_case(s.sha256.trim()) {
        let _ = std::fs::remove_file(&to);
        return Err("SHA-256 mismatch".into());
    }
    Ok(to)
}

#[derive(Default, Clone)]
pub struct Profile {
    pub name: String,
    pub avatar: Vec<u8>,
}

pub fn profile(login: &str) -> Result<Profile, String> {
    #[derive(Deserialize)]
    struct User {
        name: Option<String>,
        avatar_url: String,
    }
    let u: User = json_get(&format!("https://api.github.com/users/{login}"))?;
    let sep = if u.avatar_url.contains('?') { '&' } else { '?' };
    let avatar = curl_get(&format!("{}{sep}s=128", u.avatar_url), None).unwrap_or_default();
    Ok(Profile { name: u.name.unwrap_or_default(), avatar })
}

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

/// Extract a cover thumbnail at 1s using `ffmpeg`.
pub fn save_thumb(video: &Path, rwp: &Path) -> Option<()> {
    let jpg = rwp.with_extension("jpg");
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "1", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale='min(1600,iw)':'-2'", "-q:v", "3"])
        .arg(&jpg)
        .status()
        .ok()?;
    status.success().then_some(())
}

fn inbox_value(q: serde_json::Value) -> Result<serde_json::Value, String> {
    let data = curl_post(INBOX, "text/plain;charset=utf-8", q.to_string().as_bytes())?;
    let v: serde_json::Value = serde_json::from_slice(&data).map_err(|_| "Invalid inbox response".to_string())?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v)
    } else {
        Err(v["error"].as_str().unwrap_or("Request failed").to_string())
    }
}

pub fn submit(path: &Path, name: &str) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size == 0 || size > MAX_SUBMIT {
        return Err("Video must be smaller than 50 MB".into());
    }
    let agreed = terms_accepted().ok_or("Terms not accepted")?;
    let token = valid_token()?;
    let start = inbox_value(serde_json::json!({
        "action": "begin",
        "github_token": token,
        "name": name.trim(),
        "size": size,
        "thumbs": [],
        "agreed_at": agreed,
    }))?;
    let id = start["id"].as_str().ok_or("Missing submission id")?;
    let url = start["upload_url"].as_str().ok_or("Missing upload URL")?;
    curl_put_file(url, path, "video/mp4")?;
    inbox_value(serde_json::json!({ "action": "finish", "github_token": token, "id": id }))?;
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub likes: std::collections::HashMap<String, u64>,
    pub mine: std::collections::HashSet<String>,
    pub known: bool,
    pub names: std::collections::HashMap<String, String>,
    #[serde(skip)]
    pub downloads: std::collections::HashMap<String, u64>,
}

fn likes_file(login: &str) -> PathBuf {
    paths::data_dir().join(format!("likes-{login}.txt"))
}

pub fn load_likes(login: &str) -> Vec<String> {
    std::fs::read_to_string(likes_file(login)).map(|s| s.lines().map(str::to_owned).collect()).unwrap_or_default()
}

pub fn save_likes(login: &str, mine: &std::collections::HashSet<String>) {
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(likes_file(login), mine.iter().map(String::as_str).collect::<Vec<_>>().join("\n"));
}

pub fn sample_id(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or_default().trim_end_matches(".mp4")
}

pub fn stats() -> Stats {
    let token = if has_token() { valid_token().ok() } else { None };
    let mut out: Stats = inbox_value(serde_json::json!({ "action": "stats", "github_token": token }))
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if let Ok(r) = json_get::<serde_json::Value>("https://api.github.com/repos/HordSky/sky-wallpaper/releases/tags/samples") {
        for a in r["assets"].as_array().into_iter().flatten() {
            if let (Some(id), Some(n)) = (a["name"].as_str().and_then(|s| s.strip_suffix(".mp4")), a["download_count"].as_u64()) {
                out.downloads.insert(id.to_owned(), n);
            }
        }
    }
    out
}

pub fn set_like(id: &str, on: bool) -> Result<u64, String> {
    let token = valid_token()?;
    let v = inbox_value(serde_json::json!({ "action": "like", "github_token": token, "id": id, "on": on }))?;
    Ok(v["likes"].as_u64().unwrap_or_default())
}

pub fn set_name(name: &str) -> Result<String, String> {
    let token = valid_token()?;
    let v = inbox_value(serde_json::json!({ "action": "set_name", "github_token": token, "name": name }))?;
    Ok(v["name"].as_str().unwrap_or_default().to_string())
}

pub fn image_bytes(url: &str) -> Option<Vec<u8>> {
    curl_get(url, None).ok()
}
