use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::config::{
    hide_tokio_console_if_windows, is_cookie_extraction_error, resolve_binary,
    resolve_ytdlp_cookie_args,
};

#[derive(Debug, Clone, Deserialize)]
pub struct AnalyzeRequest {
    pub url: String,
    #[serde(default = "default_playlist_mode")]
    pub playlist_mode: String,
}

fn default_playlist_mode() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct VideoOption {
    pub id: String,
    pub height: Option<u32>,
    pub width: Option<u32>,
    pub label: String,
    pub quality_tag: String,
    pub fps: Option<u32>,
    pub vcodec: Option<String>,
    pub dynamic_range: Option<String>,
    pub tbr: Option<u32>,
    pub filesize_approx: Option<u64>,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioFormatOption {
    pub format: String,
    pub label: String,
    pub description: String,
    pub lossless: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioBitrateOption {
    pub bitrate: u32,
    pub label: String,
    pub estimated_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlaylistEntryInfo {
    pub index: u32,
    pub id: Option<String>,
    pub title: String,
    pub duration: Option<u64>,
    pub duration_text: Option<String>,
    pub uploader: Option<String>,
    pub thumbnail: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaInfoResponse {
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration: Option<u64>,
    pub duration_text: Option<String>,
    pub upload_date: Option<String>,
    pub like_count: Option<u64>,
    pub description: Option<String>,
    pub webpage_url: Option<String>,
    pub thumbnail: Option<String>,
    pub platform: String,
    pub view_count: Option<u64>,
    pub video_options: Vec<VideoOption>,
    pub video_containers: Vec<Value>,
    pub audio_formats: Vec<AudioFormatOption>,
    pub audio_bitrates: Vec<AudioBitrateOption>,
    pub source_audio_abr: Option<u32>,
    pub source_audio_codec: Option<String>,
    pub subtitle_languages: Vec<String>,
    pub is_live: bool,
    pub is_playlist: bool,
    pub playlist_title: Option<String>,
    pub playlist_count: usize,
    pub playlist_entries: Vec<PlaylistEntryInfo>,
    pub can_toggle_playlist: bool,
}

pub fn validate_url(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("Pega un enlace válido para continuar.".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "El formato del enlace no es válido.".to_string())?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("Solo se permiten enlaces HTTP o HTTPS.".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "El enlace no contiene un dominio válido.".to_string())?;
    let host_low = host.to_ascii_lowercase();
    if host_low == "localhost"
        || host_low.ends_with(".local")
        || host_low.ends_with(".localhost")
        || host_low == "127.0.0.1"
        || host_low == "::1"
    {
        return Err("Los enlaces locales o privados no están permitidos.".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        let bad = match ip {
            IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
        if bad {
            return Err("Las direcciones IP privadas o locales no están permitidas.".into());
        }
    }
    Ok(trimmed.to_string())
}

fn is_yt_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn normalize_entry_url(ent: &Value) -> Option<String> {
    if let Some(raw) = ent
        .get("webpage_url")
        .or_else(|| ent.get("url"))
        .and_then(Value::as_str)
    {
        let s = raw.trim();
        if s.starts_with("http://") || s.starts_with("https://") {
            return Some(s.to_string());
        }
        if is_yt_video_id(s) {
            return Some(format!("https://www.youtube.com/watch?v={s}"));
        }
    }
    if let Some(id) = ent.get("id").and_then(Value::as_str) {
        let s = id.trim();
        if is_yt_video_id(s) {
            return Some(format!("https://www.youtube.com/watch?v={s}"));
        }
    }
    None
}

pub fn format_duration(seconds: Option<u64>) -> Option<String> {
    let total = seconds?;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        Some(format!("{h}:{m:02}:{s:02}"))
    } else {
        Some(format!("{m}:{s:02}"))
    }
}

pub fn url_has_video_and_list(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let params: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let has_list = params.iter().any(|(k, v)| k == "list" && !v.is_empty());
    let has_v = params.iter().any(|(k, v)| k == "v" && !v.is_empty())
        || parsed.host_str().unwrap_or("").contains("youtu.be");
    has_list && has_v
}

pub fn should_extract_playlist(url: &str, playlist_mode: &str) -> bool {
    match playlist_mode.trim().to_ascii_lowercase().as_str() {
        "playlist" => true,
        "single" => false,
        _ => {
            let Ok(parsed) = Url::parse(url.trim()) else {
                return false;
            };
            let list_id = parsed
                .query_pairs()
                .find(|(k, _)| k == "list")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            if url_has_video_and_list(url) {
                return !list_id.trim().to_ascii_uppercase().starts_with("RD");
            }
            let path = parsed.path().to_ascii_lowercase();
            !list_id.trim().is_empty()
                || path.contains("/playlist")
                || path.contains("/sets/")
                || path.contains("/album/")
        }
    }
}

fn format_vcodec(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.starts_with("avc1") || low.starts_with("h264") {
        "H.264".into()
    } else if low.starts_with("vp09") || low.starts_with("vp9") {
        "VP9".into()
    } else if low.starts_with("av01") {
        "AV1".into()
    } else if low.starts_with("hev1") || low.starts_with("hvc1") {
        "HEVC".into()
    } else {
        raw.split('.').next().unwrap_or(raw).to_ascii_uppercase()
    }
}

fn quality_tag_for_height(h: u32) -> &'static str {
    if h >= 4320 { "8K" }
    else if h >= 2160 { "4K" }
    else if h >= 1440 { "2K" }
    else if h >= 1080 { "Full HD" }
    else if h >= 720 { "HD" }
    else { "SD" }
}

fn default_audio_formats() -> Vec<AudioFormatOption> {
    vec![
        AudioFormatOption {
            format: "mp3".into(),
            label: "MP3".into(),
            description: "Compatibilidad universal".into(),
            lossless: false,
        },
        AudioFormatOption {
            format: "m4a".into(),
            label: "M4A (AAC)".into(),
            description: "Nativo Apple / Alta eficiencia".into(),
            lossless: false,
        },
        AudioFormatOption {
            format: "opus".into(),
            label: "Opus".into(),
            description: "Máxima calidad por megabyte".into(),
            lossless: false,
        },
        AudioFormatOption {
            format: "flac".into(),
            label: "FLAC".into(),
            description: "Audio sin pérdida (comprimido)".into(),
            lossless: true,
        },
        AudioFormatOption {
            format: "wav".into(),
            label: "WAV".into(),
            description: "Audio PCM sin compresión".into(),
            lossless: true,
        },
    ]
}

fn default_video_containers() -> Vec<Value> {
    vec![
        json!({ "value": "mp4", "label": "MP4", "description": "Máxima compatibilidad" }),
        json!({ "value": "mkv", "label": "MKV", "description": "Mantiene códec original" }),
        json!({ "value": "webm", "label": "WebM", "description": "VP9 / Opus ligero" }),
    ]
}

fn build_audio_bitrates(duration: Option<u64>) -> Vec<AudioBitrateOption> {
    [(320, "320 kbps · Estudio"), (256, "256 kbps · Muy alta"), (192, "192 kbps · Recomendada"), (128, "128 kbps · Estándar")]
        .into_iter()
        .map(|(br, label)| AudioBitrateOption {
            bitrate: br,
            label: label.to_string(),
            estimated_bytes: duration.map(|d| (d * (br as u64) * 1000) / 8),
        })
        .collect()
}

pub async fn extract_media_info(raw_url: &str, playlist_mode: &str) -> Result<MediaInfoResponse, String> {
    let cleaned_url = validate_url(raw_url)?;
    let ytdlp = resolve_binary("yt-dlp")
        .ok_or_else(|| "yt-dlp no está disponible para analizar enlaces.".to_string())?;
    let use_playlist = should_extract_playlist(&cleaned_url, playlist_mode);
    let can_toggle = url_has_video_and_list(&cleaned_url);

    let run_extract = |include_cookies: bool| {
        let mut cmd = tokio::process::Command::new(&ytdlp);
        cmd.args(["--dump-single-json", "--no-warnings", "--skip-download", "--socket-timeout", "25"]);
        if let Some(deno) = resolve_binary("deno") {
            cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
        }
        if let Some(ffmpeg) = resolve_binary("ffmpeg") {
            if let Some(dir) = ffmpeg.parent() {
                cmd.args(["--ffmpeg-location", &dir.to_string_lossy()]);
            }
        }
        if include_cookies {
            let cookie_args = resolve_ytdlp_cookie_args();
            if !cookie_args.is_empty() {
                cmd.args(cookie_args);
            }
        }
        if use_playlist {
            cmd.args(["--flat-playlist", "--playlist-items", "1-1000", "--ignore-errors", "--no-abort-on-error"]);
        } else {
            cmd.arg("--no-playlist");
        }
        cmd.arg(&cleaned_url)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8:replace")
            .stdin(std::process::Stdio::null());
        hide_tokio_console_if_windows(&mut cmd);
        cmd
    };

    let had_cookies = !resolve_ytdlp_cookie_args().is_empty();
    let mut output = run_extract(had_cookies)
        .output()
        .await
        .map_err(|e| format!("Error ejecutando yt-dlp: {e}"))?;

    if !output.status.success() && had_cookies {
        let stderr_first = String::from_utf8_lossy(&output.stderr);
        if is_cookie_extraction_error(&stderr_first) {
            output = run_extract(false)
                .output()
                .await
                .map_err(|e| format!("Error ejecutando yt-dlp: {e}"))?;
        }
    }

    let parsed_json: Option<Value> = serde_json::from_slice(&output.stdout).ok();
    let has_playlist_payload = parsed_json
        .as_ref()
        .map(|v| {
            v.get("_type").and_then(Value::as_str) == Some("playlist")
                && v.get("entries").and_then(Value::as_array).is_some()
        })
        .unwrap_or(false);

    if !output.status.success() && !(use_playlist && has_playlist_payload) {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        let err = stderr_str
            .lines()
            .map(str::trim)
            .rfind(|l| l.contains("ERROR:"))
            .or_else(|| stderr_str.lines().map(str::trim).rfind(|l| !l.is_empty()))
            .unwrap_or("No se pudo obtener información del enlace.")
            .to_string();
        return Err(err);
    }

    let raw_info = parsed_json
        .ok_or_else(|| "Respuesta inválida de yt-dlp al analizar.".to_string())?;

    let is_playlist_payload = raw_info.get("_type").and_then(Value::as_str) == Some("playlist")
        && raw_info.get("entries").and_then(Value::as_array).is_some();

    let info = if !use_playlist && is_playlist_payload {
        raw_info
            .get("entries")
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find(|e| e.is_object()).cloned())
            .ok_or_else(|| "La lista no contiene elementos disponibles.".to_string())?
    } else {
        raw_info
    };

    let is_playlist = use_playlist
        && info.get("_type").and_then(Value::as_str) == Some("playlist")
        && info.get("entries").and_then(Value::as_array).is_some();

    if is_playlist {
        let raw_entries = info.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut entries = Vec::new();
        let mut total_dur = 0u64;
        let mut first_thumb = info.get("thumbnail").and_then(Value::as_str).map(str::to_string);

        for (idx, ent) in raw_entries.into_iter().enumerate() {
            if !ent.is_object() {
                continue;
            }
            let title = ent.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if title.is_empty()
                || matches!(
                    title.as_str(),
                    "[Private video]" | "[Deleted video]" | "[Unavailable video]"
                )
            {
                continue;
            }
            let dur = ent.get("duration").and_then(Value::as_f64).map(|d| d.max(0.0).round() as u64);
            if let Some(d) = dur {
                total_dur += d;
            }
            let thumb = ent.get("thumbnail").and_then(Value::as_str).map(str::to_string);
            if first_thumb.is_none() {
                first_thumb = thumb.clone();
            }
            entries.push(PlaylistEntryInfo {
                index: (idx + 1) as u32,
                id: ent.get("id").and_then(Value::as_str).map(str::to_string),
                title,
                duration: dur,
                duration_text: format_duration(dur),
                uploader: ent
                    .get("uploader")
                    .or_else(|| ent.get("channel"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                thumbnail: thumb,
                url: normalize_entry_url(&ent),
            });
        }
        if entries.is_empty() {
            return Err("La lista no contiene elementos disponibles.".into());
        }
        let pl_title = info
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Playlist")
            .trim()
            .to_string();
        return Ok(MediaInfoResponse {
            url: info
                .get("webpage_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&cleaned_url)
                .to_string(),
            title: pl_title.clone(),
            uploader: info.get("uploader").or_else(|| info.get("channel")).and_then(Value::as_str).map(str::to_string),
            duration: if total_dur > 0 { Some(total_dur) } else { None },
            duration_text: format_duration(if total_dur > 0 { Some(total_dur) } else { None }),
            upload_date: None,
            like_count: None,
            description: None,
            webpage_url: info.get("webpage_url").and_then(Value::as_str).map(str::to_string),
            thumbnail: first_thumb,
            platform: info.get("extractor_key").and_then(Value::as_str).unwrap_or("YouTube").to_string(),
            view_count: None,
            video_options: vec![
                VideoOption { id: "2160p".into(), height: Some(2160), width: None, label: "2160p".into(), quality_tag: "4K".into(), fps: None, vcodec: None, dynamic_range: None, tbr: None, filesize_approx: None, has_audio: false },
                VideoOption { id: "1080p".into(), height: Some(1080), width: None, label: "1080p".into(), quality_tag: "Full HD".into(), fps: None, vcodec: None, dynamic_range: None, tbr: None, filesize_approx: None, has_audio: false },
                VideoOption { id: "720p".into(), height: Some(720), width: None, label: "720p".into(), quality_tag: "HD".into(), fps: None, vcodec: None, dynamic_range: None, tbr: None, filesize_approx: None, has_audio: false },
            ],
            video_containers: default_video_containers(),
            audio_formats: default_audio_formats(),
            audio_bitrates: build_audio_bitrates(None),
            source_audio_abr: None,
            source_audio_codec: None,
            subtitle_languages: Vec::new(),
            is_live: false,
            is_playlist: true,
            playlist_title: Some(pl_title),
            playlist_count: entries.len(),
            playlist_entries: entries,
            can_toggle_playlist: can_toggle,
        });
    }

    let duration = info.get("duration").and_then(Value::as_f64).map(|d| d.max(0.0).round() as u64);
    let formats = info.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();

    let mut best_audio_bytes = 0u64;
    let mut best_audio_abr: Option<u32> = None;
    let mut best_audio_codec: Option<String> = None;
    let mut best_by_height: BTreeMap<u32, (u64, VideoOption)> = BTreeMap::new();

    for fmt in &formats {
        let vcodec = fmt.get("vcodec").and_then(Value::as_str).unwrap_or("none");
        let acodec = fmt.get("acodec").and_then(Value::as_str).unwrap_or("none");
        let ext = fmt.get("ext").and_then(Value::as_str).unwrap_or("");
        if ext == "mhtml" {
            continue;
        }
        let abr = fmt.get("abr").and_then(Value::as_f64).map(|x| x.round() as u32);
        let fsize = fmt
            .get("filesize")
            .or_else(|| fmt.get("filesize_approx"))
            .and_then(Value::as_u64);

        if vcodec == "none" && acodec != "none" {
            if abr.unwrap_or(0) >= best_audio_abr.unwrap_or(0) {
                best_audio_abr = abr;
                best_audio_codec = Some(acodec.split('.').next().unwrap_or(acodec).to_ascii_uppercase());
                if let Some(sz) = fsize {
                    best_audio_bytes = sz;
                }
            }
            continue;
        }

        if let Some(h) = fmt.get("height").and_then(Value::as_u64).map(|x| x as u32) {
            if vcodec == "none" || h == 0 {
                continue;
            }
            let fps = fmt.get("fps").and_then(Value::as_f64).map(|f| f.round() as u32);
            let tbr = fmt.get("tbr").and_then(Value::as_f64).map(|t| t.round() as u32).unwrap_or(0);
            let score = (tbr as u64) + if acodec != "none" { 10 } else { 0 };
            let total_size = fsize.map(|sz| if acodec == "none" { sz + best_audio_bytes } else { sz });
            let opt = VideoOption {
                id: fmt.get("format_id").and_then(Value::as_str).unwrap_or(&format!("{h}p")).to_string(),
                height: Some(h),
                width: fmt.get("width").and_then(Value::as_u64).map(|x| x as u32),
                label: format!("{h}p"),
                quality_tag: quality_tag_for_height(h).to_string(),
                fps,
                vcodec: Some(format_vcodec(vcodec)),
                dynamic_range: fmt.get("dynamic_range").and_then(Value::as_str).filter(|s| *s != "SDR").map(str::to_string),
                tbr: if tbr > 0 { Some(tbr) } else { None },
                filesize_approx: total_size,
                has_audio: acodec != "none",
            };
            match best_by_height.get(&h) {
                Some((prev_s, _)) if *prev_s >= score => {}
                _ => {
                    best_by_height.insert(h, (score, opt));
                }
            }
        }
    }

    let mut video_options: Vec<VideoOption> = best_by_height.into_values().rev().map(|(_, v)| v).collect();
    if video_options.is_empty() {
        video_options.push(VideoOption {
            id: "best".into(),
            height: None,
            width: None,
            label: "Mejor disponible".into(),
            quality_tag: "Auto".into(),
            fps: None,
            vcodec: None,
            dynamic_range: None,
            tbr: None,
            filesize_approx: None,
            has_audio: true,
        });
    }

    let subtitle_languages: Vec<String> = info
        .get("subtitles")
        .and_then(Value::as_object)
        .map(|obj| obj.keys().cloned().collect())
        .unwrap_or_default();

    Ok(MediaInfoResponse {
        url: cleaned_url.clone(),
        title: info.get("title").and_then(Value::as_str).unwrap_or("Sin título").to_string(),
        uploader: info.get("uploader").or_else(|| info.get("channel")).and_then(Value::as_str).map(str::to_string),
        duration,
        duration_text: format_duration(duration),
        upload_date: info.get("upload_date").and_then(Value::as_str).map(str::to_string),
        like_count: info.get("like_count").and_then(Value::as_u64),
        description: info.get("description").and_then(Value::as_str).map(|s| s.chars().take(400).collect()),
        webpage_url: info.get("webpage_url").and_then(Value::as_str).map(str::to_string),
        thumbnail: info.get("thumbnail").and_then(Value::as_str).map(str::to_string),
        platform: info.get("extractor_key").and_then(Value::as_str).unwrap_or("Web").to_string(),
        view_count: info.get("view_count").and_then(Value::as_u64),
        video_options,
        video_containers: default_video_containers(),
        audio_formats: default_audio_formats(),
        audio_bitrates: build_audio_bitrates(duration),
        source_audio_abr: best_audio_abr,
        source_audio_codec: best_audio_codec,
        subtitle_languages,
        is_live: info.get("is_live").and_then(Value::as_bool).unwrap_or(false),
        is_playlist: false,
        playlist_title: None,
        playlist_count: 0,
        playlist_entries: Vec::new(),
        can_toggle_playlist: can_toggle,
    })
}

pub fn build_video_format_selector(height: Option<u32>, container: &str) -> String {
    let cont = container.to_ascii_lowercase();
    if let Some(h) = height {
        if cont == "mp4" {
            return format!(
                "bestvideo[height={h}][vcodec^=avc1]+bestaudio[ext=m4a]/bestvideo[height={h}][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height={h}]+bestaudio/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best"
            );
        }
        return format!(
            "bestvideo[height={h}]+bestaudio/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best"
        );
    }
    if cont == "mp4" {
        "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio[ext=m4a]/bestvideo+bestaudio/best".into()
    } else {
        "bestvideo+bestaudio/best".into()
    }
}

pub fn move_to_unique_destination_named(
    src: &Path,
    dest_dir: &Path,
    desired_name: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let trimmed = desired_name.trim();
    let name = if trimmed.is_empty() {
        src.file_name().unwrap_or_default().to_string_lossy().to_string()
    } else {
        trimmed.to_string()
    };
    let mut target = dest_dir.join(&name);
    if target.exists() {
        let name_path = Path::new(&name);
        let stem = name_path.file_stem().and_then(|s| s.to_str()).unwrap_or("archivo");
        let ext = name_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let mut i = 1usize;
        loop {
            let cand = dest_dir.join(format!("{stem} ({i}){ext}"));
            if !cand.exists() {
                target = cand;
                break;
            }
            i += 1;
        }
    }
    if fs::rename(src, &target).is_err() {
        fs::copy(src, &target).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(src);
    }
    Ok(target)
}

pub fn move_to_unique_destination(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let name = src.file_name().unwrap_or_default().to_string_lossy().to_string();
    move_to_unique_destination_named(src, dest_dir, &name)
}

pub fn find_output_files(job_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let ignored_exts: HashSet<&str> = ["part", "ytdl", "temp", "tmp", "jpg", "jpeg", "png", "webp", "json", "description", "vtt", "srt", "lrc", "txt"]
        .into_iter()
        .collect();
    let mut files: Vec<PathBuf> = fs::read_dir(job_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            if !p.is_file() {
                return false;
            }
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            !ignored_exts.contains(ext.as_str())
        })
        .collect();
    if files.is_empty() {
        return Err("No se encontró el archivo resultante tras la descarga.".into());
    }
    files.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase());
    Ok(files)
}
