use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const APP_NAME: &str = "!Download";
pub const APP_DEVELOPER: &str = "Juan Corporation";
pub const APP_VERSION: &str = "2.1.0-beta.1";

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

pub const ALLOWED_COOKIE_BROWSERS: &[&str] = &[
    "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium", "safari",
];

fn default_true_opt() -> Option<bool> {
    Some(true)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppSettings {
    #[serde(default)]
    pub download_dir: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub cookies_browser: Option<String>,
    #[serde(default)]
    pub cookies_file: Option<String>,
    #[serde(default = "default_true_opt")]
    pub prefer_ytmusic_audio: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct SettingsPatch {
    pub download_dir: Option<String>,
    pub theme: Option<String>,
    pub cookies_browser: Option<String>,
    pub cookies_file: Option<String>,
    pub prefer_ytmusic_audio: Option<bool>,
}

pub fn hide_console_if_windows(cmd: &mut Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub fn hide_tokio_console_if_windows(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub fn project_root() -> Option<PathBuf> {
    if let Ok(exe) = env::current_exe() {
        let mut cur = exe.parent().map(Path::to_path_buf);
        while let Some(dir) = cur {
            if dir.join("static").join("index.html").is_file() {
                return Some(dir);
            }
            cur = dir.parent().map(Path::to_path_buf);
        }
    }
    if let Ok(cwd) = env::current_dir() {
        let mut cur = Some(cwd);
        while let Some(dir) = cur {
            if dir.join("static").join("index.html").is_file() {
                return Some(dir);
            }
            cur = dir.parent().map(Path::to_path_buf);
        }
    }
    None
}

pub fn static_dir() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("static");
            if sibling.join("index.html").is_file() {
                return sibling;
            }
        }
    }
    if let Some(root) = project_root() {
        let cand = root.join("static");
        if cand.join("index.html").is_file() {
            return cand;
        }
    }
    PathBuf::from("static")
}

pub fn user_data_dir() -> PathBuf {
    if let Ok(custom) = env::var("EXCLAIM_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if cfg!(windows) {
        if let Ok(local) = env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("ExclaimDownload");
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| env::temp_dir())
        .join("ExclaimDownload")
}

pub fn temp_downloads_dir() -> PathBuf {
    user_data_dir().join("tmp_jobs")
}

pub fn settings_file() -> PathBuf {
    user_data_dir().join("settings.json")
}

pub fn default_download_dir() -> PathBuf {
    dirs::download_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Downloads")
        })
        .join("!Download")
}

pub fn managed_cookies_file() -> PathBuf {
    user_data_dir().join("cookies.txt")
}

pub fn normalize_cookie_browser(raw: &str) -> Result<String, String> {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return Ok(String::new());
    }
    if ALLOWED_COOKIE_BROWSERS.contains(&clean.as_str()) {
        return Ok(clean);
    }
    Err(format!(
        "Navegador de cookies no soportado: {clean}. Usa firefox, chrome, edge, brave, opera, vivaldi, chromium o safari."
    ))
}

pub fn resolve_ytdlp_cookie_args() -> Vec<String> {
    let settings = load_settings();
    if let Some(cf) = settings.cookies_file.as_deref() {
        let trimmed = cf.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return vec!["--cookies".into(), p.to_string_lossy().to_string()];
            }
        }
    }
    let managed = managed_cookies_file();
    if managed.is_file() {
        return vec!["--cookies".into(), managed.to_string_lossy().to_string()];
    }
    if let Some(br) = settings.cookies_browser.as_deref() {
        let clean = br.trim().to_ascii_lowercase();
        if ALLOWED_COOKIE_BROWSERS.contains(&clean.as_str()) {
            return vec!["--cookies-from-browser".into(), clean];
        }
    }
    Vec::new()
}

pub fn is_cookie_extraction_error(stderr: &str) -> bool {
    let low = stderr.to_ascii_lowercase();
    [
        "could not copy",
        "dpapi",
        "cookie database",
        "failed to decrypt",
        "cookies from",
        "keyring",
        "secretstorage",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

pub fn cookies_status_summary() -> Value {
    let settings = load_settings();
    let mut source = "none";
    let mut active = false;
    let mut detail = Value::Null;

    if let Some(cf) = settings.cookies_file.as_deref() {
        let trimmed = cf.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_file() {
            source = "file";
            active = true;
            detail = json!(trimmed);
        }
    }
    if !active {
        let managed = managed_cookies_file();
        if managed.is_file() {
            source = "file";
            active = true;
            detail = json!(managed.to_string_lossy().to_string());
        }
    }
    if !active {
        if let Some(br) = settings.cookies_browser.as_deref() {
            let clean = br.trim().to_ascii_lowercase();
            if ALLOWED_COOKIE_BROWSERS.contains(&clean.as_str()) {
                source = "browser";
                active = true;
                detail = json!(clean);
            }
        }
    }

    json!({
        "active": active,
        "source": source,
        "detail": detail,
        "cookies_browser": settings.cookies_browser.unwrap_or_default(),
        "cookies_file": settings.cookies_file.unwrap_or_default(),
        "managed_file_exists": managed_cookies_file().is_file(),
    })
}

pub fn load_settings() -> AppSettings {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = settings_file();
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&raw) {
            if parsed.prefer_ytmusic_audio.is_none() {
                parsed.prefer_ytmusic_audio = Some(true);
            }
            return parsed;
        }
    }
    AppSettings {
        download_dir: None,
        theme: Some("dark".to_string()),
        cookies_browser: Some(String::new()),
        cookies_file: Some(String::new()),
        prefer_ytmusic_audio: Some(true),
    }
}

pub fn save_settings(patch: SettingsPatch) -> AppSettings {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = settings_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut current = if let Ok(raw) = fs::read_to_string(&path) {
        serde_json::from_str::<AppSettings>(&raw).unwrap_or_default()
    } else {
        AppSettings::default()
    };
    if let Some(dd) = patch.download_dir {
        current.download_dir = Some(dd);
    }
    if let Some(th) = patch.theme {
        current.theme = Some(th);
    }
    if let Some(br) = patch.cookies_browser {
        if let Ok(clean) = normalize_cookie_browser(&br) {
            current.cookies_browser = Some(clean);
        }
    }
    if let Some(cf) = patch.cookies_file {
        current.cookies_file = Some(cf.trim().to_string());
    }
    if let Some(pref) = patch.prefer_ytmusic_audio {
        current.prefer_ytmusic_audio = Some(pref);
    }
    if current.prefer_ytmusic_audio.is_none() {
        current.prefer_ytmusic_audio = Some(true);
    }
    if let Ok(body) = serde_json::to_string_pretty(&current) {
        let _ = fs::write(&path, body);
    }
    current
}

pub fn get_download_dir() -> PathBuf {
    let settings = load_settings();
    if let Some(custom) = settings.download_dir {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    let def = default_download_dir();
    let _ = fs::create_dir_all(&def);
    def
}

pub fn ensure_runtime_paths() {
    let _ = fs::create_dir_all(user_data_dir());
    let _ = fs::create_dir_all(temp_downloads_dir());
    let _ = get_download_dir();
}

pub fn resolve_binary(name: &str) -> Option<PathBuf> {
    let mut names = vec![name.to_string()];
    if cfg!(windows) && !name.to_lowercase().ends_with(".exe") {
        names.insert(0, format!("{name}.exe"));
    }

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    search_dirs.push(user_data_dir().join("bin"));
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            search_dirs.push(parent.join("bin"));
            search_dirs.push(parent.to_path_buf());
        }
    }
    if let Some(root) = project_root() {
        search_dirs.push(root.join("bin"));
        if cfg!(windows) {
            search_dirs.push(root.join(".venv").join("Scripts"));
        } else {
            search_dirs.push(root.join(".venv").join("bin"));
        }
    }
    if let Ok(path_env) = env::var("PATH") {
        for p in env::split_paths(&path_env) {
            search_dirs.push(p);
        }
    }

    for dir in search_dirs {
        for candidate_name in &names {
            let cand = dir.join(candidate_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn probe_tool_version(bin: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    hide_console_if_windows(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|s| s.chars().take(120).collect())
}

pub fn is_packaged_app() -> bool {
    if cfg!(target_os = "linux") && env::var_os("APPIMAGE").is_some() {
        return true;
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("static").join("index.html").is_file();
        }
    }
    false
}

pub fn get_runtime_status() -> Value {
    let mut tools: HashMap<&str, Value> = HashMap::new();
    let override_bin_dir = user_data_dir().join("bin");

    for (key, bin_name, args) in [
        ("yt_dlp", "yt-dlp", vec!["--version"]),
        ("ffmpeg", "ffmpeg", vec!["-version"]),
        ("ffprobe", "ffprobe", vec!["-version"]),
        ("deno", "deno", vec!["--version"]),
    ] {
        if let Some(path) = resolve_binary(bin_name) {
            let ver = probe_tool_version(&path, &args);
            let is_override = path.starts_with(&override_bin_dir);
            tools.insert(
                key,
                json!({
                    "available": true,
                    "version": ver.unwrap_or_else(|| "Disponible".to_string()),
                    "path": path.to_string_lossy(),
                    "using_override": is_override,
                }),
            );
        } else {
            tools.insert(
                key,
                json!({
                    "available": false,
                    "version": Value::Null,
                    "path": Value::Null,
                    "using_override": false,
                }),
            );
        }
    }

    let packaged = is_packaged_app();
    let can_update = crate::updater::can_self_update_now();
    let cookies_status = cookies_status_summary();
    let cookies_active = cookies_status
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cookies_source = cookies_status
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_string();

    json!({
        "name": APP_NAME,
        "developer": APP_DEVELOPER,
        "version": APP_VERSION,
        "platform": if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" },
        "desktop_mode": true,
        "frozen": packaged,
        "can_self_update": can_update,
        "portable": crate::updater::is_portable_windows_install(),
        "download_dir": get_download_dir().to_string_lossy(),
        "settings": load_settings(),
        "cookies_active": cookies_active,
        "cookies_source": cookies_source,
        "cookies_status": cookies_status,
        "tools": tools,
        "engine": "rust-native",
        "rust_beta": false,
        "metadata_engine": "lofty-native",
    })
}

pub fn reveal_in_file_manager(target: &Path) -> Result<(), String> {
    let resolved = target.canonicalize().unwrap_or_else(|_| target.to_path_buf());
    #[cfg(windows)]
    {
        let path_str = resolved.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if resolved.is_dir() {
            let mut cmd = Command::new("explorer");
            cmd.arg(&path_str);
            cmd.spawn().map_err(|e| e.to_string())?;
        } else {
            let mut cmd = Command::new("explorer");
            cmd.arg(format!("/select,{path_str}"));
            cmd.spawn().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if resolved.is_dir() {
            cmd.arg(&resolved);
        } else {
            cmd.arg("-R").arg(&resolved);
        }
        cmd.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let dir = if resolved.is_dir() {
            resolved
        } else {
            resolved.parent().unwrap_or(&resolved).to_path_buf()
        };
        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn open_path_in_os(target: &Path) -> Result<(), String> {
    let resolved = target.canonicalize().unwrap_or_else(|_| target.to_path_buf());
    #[cfg(windows)]
    {
        let path_str = resolved.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "start", "", &path_str]);
        hide_console_if_windows(&mut cmd);
        cmd.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&resolved)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(&resolved)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn clean_windows_prefix(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s
    }
}
