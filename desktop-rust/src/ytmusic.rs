use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;
use url::Url;

const YTM_BASE_URL: &str = "https://music.youtube.com/youtubei/v1";
const YTM_SONGS_PARAMS: &str = "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D";
const YTM_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const NOISE_PHRASES: &[&str] = &[
    "official music video",
    "official video",
    "video oficial",
    "official audio",
    "audio oficial",
    "official lyric video",
    "lyric video",
    "video clip",
    "videoclip",
    "music video",
    "visualizer",
    "remastered",
    "remaster",
    "lyrics",
    "letra",
    "topic",
    "feat.",
    "feat",
    "ft.",
    "ft",
    "hd",
    "4k",
    "mv",
];

const UNWANTED_VARIANTS: &[&str] = &[
    "karaoke",
    "instrumental",
    "tribute",
    "cover",
    "slowed",
    "reverb",
    "sped up",
    "nightcore",
    "8d",
    "remix",
    "live",
    "en vivo",
    "acoustic",
    "acustico",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedYtmTrack {
    pub video_id: String,
    pub url: String,
    pub resolved: bool,
    pub original_video_id: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub square_thumbnail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YtmSearchCandidate {
    pub video_id: String,
    pub url: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<u64>,
    pub square_thumbnail: Option<String>,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YtmIdCheck {
    pub video_id: String,
    pub is_atv: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration: Option<u64>,
    pub square_thumbnail: Option<String>,
    pub counterpart: Option<YtmSearchCandidate>,
}

const VIDEO_SIGNAL_PHRASES: &[&str] = &[
    "official music video",
    "official video",
    "video oficial",
    "music video",
    "video clip",
    "videoclip",
    "official lyric video",
    "lyric video",
    "visualizer",
    "official audio",
    "audio oficial",
    "m/v",
    "mv",
];

pub fn extract_track_number_prefix(stem: &str) -> Option<String> {
    let trimmed = stem.trim_start();
    let mut digit_end = 0usize;
    let bytes = trimmed.as_bytes();
    while digit_end < bytes.len() && digit_end < 4 && bytes[digit_end].is_ascii_digit() {
        digit_end += 1;
    }
    if digit_end == 0 || digit_end >= trimmed.len() {
        return None;
    }
    let rest = &trimmed[digit_end..];
    let after_sep = rest
        .strip_prefix(" - ")
        .or_else(|| rest.strip_prefix(". "))
        .or_else(|| rest.strip_prefix(") "))
        .or_else(|| rest.strip_prefix('_'))
        .or_else(|| rest.strip_prefix('-'))
        .or_else(|| rest.strip_prefix('.'))?;
    if after_sep.trim().is_empty() {
        return None;
    }
    let num = &trimmed[..digit_end];
    Some(format!("{num} - "))
}

fn strip_leading_track_num(stem: &str) -> &str {
    let trimmed = stem.trim_start();
    let mut digit_end = 0usize;
    let bytes = trimmed.as_bytes();
    while digit_end < bytes.len() && digit_end < 4 && bytes[digit_end].is_ascii_digit() {
        digit_end += 1;
    }
    if digit_end == 0 || digit_end >= trimmed.len() {
        return stem.trim();
    }
    let rest = &trimmed[digit_end..];
    if let Some(after) = rest
        .strip_prefix(" - ")
        .or_else(|| rest.strip_prefix(". "))
        .or_else(|| rest.strip_prefix(") "))
        .or_else(|| rest.strip_prefix('_'))
        .or_else(|| rest.strip_prefix('-'))
        .or_else(|| rest.strip_prefix('.'))
    {
        if !after.trim().is_empty() {
            return after.trim();
        }
    }
    stem.trim()
}

fn strip_noise_brackets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close = if ch == '(' { ')' } else { ']' };
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close) {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                let inner_low = strip_accents_lower(&inner);
                let is_noise = VIDEO_SIGNAL_PHRASES.iter().any(|p| inner_low.contains(p))
                    || inner_low.contains("official")
                    || inner_low.contains("oficial")
                    || inner_low.contains("hd")
                    || inner_low.contains("4k")
                    || inner_low.contains("lyrics")
                    || inner_low.contains("letra");
                let has_variant = UNWANTED_VARIANTS.iter().any(|v| contains_variant_token(&inner, v));
                if is_noise && !has_variant {
                    i = i + 1 + rel_end + 1;
                    out.push(' ');
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_artist_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    let low = s.to_ascii_lowercase();
    if low.ends_with(" - topic") && s.len() > 8 {
        s = s[..s.len() - 8].trim().to_string();
    } else if low.ends_with("vevo") && s.len() > 4 {
        s = s[..s.len() - 4].trim().to_string();
        if !s.contains(' ') {
            let mut spaced = String::with_capacity(s.len() + 4);
            let mut prev_lower_or_digit = false;
            for ch in s.chars() {
                if prev_lower_or_digit && ch.is_uppercase() {
                    spaced.push(' ');
                }
                spaced.push(ch);
                prev_lower_or_digit = ch.is_lowercase() || ch.is_ascii_digit();
            }
            s = spaced;
        }
    }
    s
}

pub fn clean_query_parts(
    filename_stem: &str,
    tag_title: Option<&str>,
    tag_artist: Option<&str>,
) -> (String, String) {
    let raw_stem = strip_leading_track_num(filename_stem);
    let mut title = tag_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(raw_stem)
        .to_string();
    let mut artist = tag_artist
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(clean_artist_name)
        .unwrap_or_default();

    if artist.is_empty() {
        if let Some((a, t)) = title.split_once(" - ") {
            let a_clean = clean_artist_name(a);
            let t_clean = t.trim().to_string();
            if !a_clean.is_empty() && !t_clean.is_empty() {
                artist = a_clean;
                title = t_clean;
            }
        }
    }
    title = strip_noise_brackets(&title);
    for phrase in ["official music video", "official video", "video oficial", "music video", "official audio", "audio oficial"] {
        let low = strip_accents_lower(&title);
        if let Some(idx) = low.find(phrase) {
            if idx + phrase.len() <= title.len() {
                title = format!("{} {}", &title[..idx], &title[idx + phrase.len()..]);
            }
        }
    }
    let title_clean = title
        .trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '|' || c == '•')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (title_clean, artist)
}

pub fn detect_local_video_signals(
    filename_stem: &str,
    tag_title: Option<&str>,
    tag_artist: Option<&str>,
    cover_dims: Option<(u32, u32)>,
) -> Vec<(String, String)> {
    let mut signals = Vec::new();
    let combined_title = format!(
        "{} {}",
        filename_stem,
        tag_title.unwrap_or("")
    );
    let low_title = strip_accents_lower(&combined_title);
    let padded_words = format!(
        " {} ",
        low_title
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '/' { c } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    );
    let matched_marker = VIDEO_SIGNAL_PHRASES.iter().any(|p| {
        if *p == "mv" || *p == "m/v" {
            padded_words.contains(&format!(" {p} "))
        } else {
            low_title.contains(p)
        }
    });
    if matched_marker {
        signals.push((
            "video_title_marker".to_string(),
            "Título de video oficial".to_string(),
        ));
    }

    if let Some(artist) = tag_artist {
        if artist.trim().to_ascii_lowercase().ends_with("vevo") && artist.trim().len() > 4 {
            signals.push(("vevo_artist".to_string(), "Canal VEVO".to_string()));
        }
    }

    if let Some((w, h)) = cover_dims {
        if h > 0 && (w as f64 / h as f64) >= 1.22 {
            signals.push((
                "landscape_cover".to_string(),
                format!("Carátula panorámica ({w}×{h})"),
            ));
        }
    }

    signals
}

pub fn classify_usb_track_against_ytm(
    local_signals: &[(String, String)],
    local_dur: Option<u64>,
    embedded_id_check: Option<&YtmIdCheck>,
    matched: Option<&YtmSearchCandidate>,
) -> (String, String, Vec<String>) {
    let mut reasons: Vec<String> = local_signals.iter().map(|(_, lbl)| lbl.clone()).collect();
    let has_keyword = local_signals.iter().any(|(c, _)| c == "video_title_marker" || c == "vevo_artist");
    let has_landscape = local_signals.iter().any(|(c, _)| c == "landscape_cover");

    if let Some(check) = embedded_id_check {
        if check.is_atv {
            return (
                "already_official".to_string(),
                "high".to_string(),
                vec!["Ya es audio oficial de YouTube Music".to_string()],
            );
        }
        reasons.insert(0, "Origen de video en metadatos".to_string());
    }

    let Some(cand) = matched else {
        return ("not_found".to_string(), "low".to_string(), reasons);
    };

    let dur_diff = match (local_dur, cand.duration) {
        (Some(ld), Some(cd)) => Some(ld.abs_diff(cd)),
        _ => None,
    };
    let has_dur_mismatch = dur_diff.map(|d| d >= 6).unwrap_or(false);
    if let (Some(ld), Some(cd), Some(diff)) = (local_dur, cand.duration, dur_diff) {
        if diff >= 6 {
            let sign = if ld > cd { "+" } else { "-" };
            reasons.push(format!("Duración distinta ({sign}{diff}s vs estudio)"));
        }
    }

    let embedded_is_video = embedded_id_check.map(|c| !c.is_atv).unwrap_or(false);
    if embedded_is_video || has_landscape || has_keyword || has_dur_mismatch {
        let confidence = if embedded_is_video || (has_landscape && (has_keyword || has_dur_mismatch)) || (has_keyword && has_dur_mismatch) {
            "high"
        } else {
            "medium"
        };
        ("video_detected".to_string(), confidence.to_string(), reasons)
    } else {
        (
            "already_official".to_string(),
            "medium".to_string(),
            vec!["Coincide con pista de estudio".to_string()],
        )
    }
}

fn is_yt_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn extract_youtube_video_id(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if is_yt_video_id(trimmed) {
        return Some(trimmed.to_string());
    }
    let parsed = Url::parse(trimmed).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_yt_host = host == "youtu.be"
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com");
    if !is_yt_host {
        return None;
    }

    if host == "youtu.be" {
        let seg = parsed.path_segments()?.next()?.trim();
        if is_yt_video_id(seg) {
            return Some(seg.to_string());
        }
        return None;
    }

    for (k, v) in parsed.query_pairs() {
        if k == "v" {
            let candidate = v.trim();
            if is_yt_video_id(candidate) {
                return Some(candidate.to_string());
            }
        }
    }

    let segs: Vec<&str> = parsed.path_segments()?.collect();
    if segs.len() >= 2 && matches!(segs[0], "shorts" | "embed" | "live" | "v") {
        let candidate = segs[1].trim();
        if is_yt_video_id(candidate) {
            return Some(candidate.to_string());
        }
    }
    None
}

pub fn parse_clock_duration(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.contains(':') {
        return None;
    }
    let parts: Vec<u64> = trimmed
        .split(':')
        .map(|p| p.trim().parse::<u64>().ok())
        .collect::<Option<Vec<u64>>>()?;
    match parts.as_slice() {
        [m, s] => Some(m * 60 + s),
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

fn strip_accents_lower(raw: &str) -> String {
    raw.nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

pub fn normalize_match_text(raw: &str) -> String {
    let mut s = strip_accents_lower(raw);
    for ch in ['(', ')', '[', ']', '{', '}', '"', '\'', '|', '/', '\\', '-', '_', '•', '·', ':', ';', ',', '.'] {
        s = s.replace(ch, " ");
    }
    for phrase in NOISE_PHRASES {
        let padded_needle = format!(" {phrase} ");
        let mut padded_hay = format!(" {s} ");
        while padded_hay.contains(&padded_needle) {
            padded_hay = padded_hay.replace(&padded_needle, " ");
        }
        s = padded_hay.trim().to_string();
    }
    s.split_whitespace()
        .filter(|tok| !tok.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn contains_variant_token(text: &str, token: &str) -> bool {
    let hay = format!(" {} ", strip_accents_lower(text)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" "));
    let needle = format!(" {token} ");
    hay.contains(&needle)
}

fn token_set(normalized: &str) -> HashSet<&str> {
    normalized
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .collect()
}

pub fn score_ytm_candidate(
    orig_title: &str,
    orig_artist: &str,
    orig_dur: Option<u64>,
    cand_title: &str,
    cand_artist: &str,
    cand_dur: Option<u64>,
) -> Option<f64> {
    let norm_orig_title = normalize_match_text(orig_title);
    let norm_cand_title = normalize_match_text(cand_title);
    if norm_orig_title.is_empty() || norm_cand_title.is_empty() {
        return None;
    }

    for variant in UNWANTED_VARIANTS {
        let in_cand = contains_variant_token(cand_title, variant)
            || contains_variant_token(cand_artist, variant);
        let in_orig = contains_variant_token(orig_title, variant);
        if in_cand && !in_orig {
            return None;
        }
    }

    if let (Some(od), Some(cd)) = (orig_dur, cand_dur) {
        if cd > od + 45 {
            return None;
        }
        if od > cd + 150 {
            return None;
        }
    }

    let orig_tokens = token_set(&norm_orig_title);
    let cand_tokens = token_set(&norm_cand_title);
    if orig_tokens.is_empty() || cand_tokens.is_empty() {
        return None;
    }

    let inter = orig_tokens.intersection(&cand_tokens).count() as f64;
    let recall = inter / orig_tokens.len() as f64;
    let union = orig_tokens.union(&cand_tokens).count() as f64;
    let jaccard = if union > 0.0 { inter / union } else { 0.0 };
    let substr_match =
        norm_orig_title.contains(&norm_cand_title) || norm_cand_title.contains(&norm_orig_title);

    let title_sim = if substr_match {
        recall.max(jaccard).max(0.85)
    } else {
        recall.max(jaccard)
    };
    if title_sim < 0.55 {
        return None;
    }

    let mut score = title_sim * 0.7;

    let norm_orig_artist = normalize_match_text(orig_artist);
    let norm_cand_artist = normalize_match_text(cand_artist);
    if !norm_orig_artist.is_empty() && !norm_cand_artist.is_empty() {
        let oa = token_set(&norm_orig_artist);
        let ca = token_set(&norm_cand_artist);
        let a_inter = oa.intersection(&ca).count() as f64;
        if a_inter > 0.0 {
            let a_recall = a_inter / oa.len().min(ca.len()) as f64;
            score += 0.25 * a_recall.min(1.0);
        } else if norm_orig_title.contains(&norm_cand_artist) {
            score += 0.15;
        } else {
            score -= 0.12;
        }
    } else {
        score += 0.12;
    }

    if let (Some(od), Some(cd)) = (orig_dur, cand_dur) {
        let diff = od.abs_diff(cd) as f64;
        if diff <= 10.0 {
            score += 0.15;
        } else if diff <= 30.0 {
            score += 0.10;
        } else if diff <= 75.0 {
            score += 0.04;
        }
    } else {
        score += 0.05;
    }

    if norm_cand_title == norm_orig_title {
        score += 0.05;
    }

    if score >= 0.65 {
        Some(score)
    } else {
        None
    }
}

fn find_first_value<'a>(obj: &'a Value, target: &str) -> Option<&'a Value> {
    match obj {
        Value::Object(map) => {
            if let Some(v) = map.get(target) {
                return Some(v);
            }
            for v in map.values() {
                if let Some(found) = find_first_value(v, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_first_value(v, target) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_values<'a>(obj: &'a Value, target: &str, out: &mut Vec<&'a Value>) {
    match obj {
        Value::Object(map) => {
            for (k, v) in map {
                if k == target {
                    out.push(v);
                }
                collect_values(v, target, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_values(v, target, out);
            }
        }
        _ => {}
    }
}

fn upgrade_square_thumb(raw_url: &str) -> String {
    if let Some(eq_idx) = raw_url.rfind("=w") {
        let tail = &raw_url[eq_idx + 2..];
        let mut digits_end = 0;
        let bytes = tail.as_bytes();
        while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() {
            digits_end += 1;
        }
        if digits_end > 0 && tail[digits_end..].starts_with("-h") {
            let mut h_end = digits_end + 2;
            while h_end < bytes.len() && bytes[h_end].is_ascii_digit() {
                h_end += 1;
            }
            if h_end > digits_end + 2 {
                return format!("{}=w600-h600-l90-rj", &raw_url[..eq_idx]);
            }
        }
    }
    raw_url.to_string()
}

fn ytm_context() -> Value {
    json!({
        "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": "1.20260101.01.00",
            "hl": "en",
            "gl": "US"
        }
    })
}

async fn post_ytm(client: &Client, endpoint: &str, payload: Value) -> Option<Value> {
    let url = format!("{YTM_BASE_URL}/{endpoint}?prettyPrint=false");
    let resp = client
        .post(&url)
        .header("User-Agent", YTM_USER_AGENT)
        .header("Content-Type", "application/json")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&payload)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

fn runs_text(val: &Value) -> String {
    val.get("runs")
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn extract_artist_before_bullet(byline: &Value) -> String {
    let full = runs_text(byline);
    full.split('•')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

fn parse_search_item(item: &Value) -> Option<(String, String, String, Option<String>, Option<u64>, Option<String>)> {
    let mvt = find_first_value(item, "musicVideoType").and_then(Value::as_str)?;
    if mvt != "MUSIC_VIDEO_TYPE_ATV" {
        return None;
    }
    let vid = find_first_value(item, "videoId").and_then(Value::as_str)?;
    if !is_yt_video_id(vid) {
        return None;
    }
    let flex = item.get("flexColumns").and_then(Value::as_array)?;
    let title = flex
        .first()
        .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .map(runs_text)
        .unwrap_or_default()
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }

    let meta_full = flex
        .get(1)
        .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .map(runs_text)
        .unwrap_or_default();
    let meta_parts: Vec<&str> = meta_full
        .split('•')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut artist = String::new();
    let mut album: Option<String> = None;
    let mut dur: Option<u64> = None;

    for part in meta_parts {
        if dur.is_none() {
            if let Some(d) = parse_clock_duration(part) {
                dur = Some(d);
                continue;
            }
        }
        let low = part.to_ascii_lowercase();
        if low == "song" || low == "video" || low == "single" || low == "ep" {
            continue;
        }
        if artist.is_empty() {
            artist = part.to_string();
        } else if album.is_none() {
            album = Some(part.to_string());
        }
    }

    let square_thumb = item
        .get("thumbnail")
        .and_then(|t| t.get("musicThumbnailRenderer"))
        .and_then(|r| r.get("thumbnail"))
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .map(upgrade_square_thumb);

    Some((vid.to_string(), title, artist, album, dur, square_thumb))
}

fn ytm_http_client() -> &'static Client {
    static YTM_CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    YTM_CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

pub async fn resolve_official_audio(raw_url: &str, title_hint: Option<&str>) -> Option<ResolvedYtmTrack> {
    let original_id = extract_youtube_video_id(raw_url)?;
    let client = ytm_http_client();

    let mut orig_title = String::new();
    let mut orig_artist = String::new();
    let mut orig_dur: Option<u64> = None;

    if let Some(next_data) = post_ytm(
        client,
        "next",
        json!({
            "context": ytm_context(),
            "videoId": original_id,
            "enablePersistentPlaylistPanel": true,
            "isAudioOnly": true,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"
        }),
    )
    .await
    {
        let mut renderers = Vec::new();
        collect_values(&next_data, "playlistPanelVideoRenderer", &mut renderers);
        if let Some(first) = renderers.first() {
            let mvt = find_first_value(first, "musicVideoType")
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(t) = first.get("title") {
                orig_title = runs_text(t).trim().to_string();
            }
            if let Some(b) = first.get("longBylineText") {
                orig_artist = extract_artist_before_bullet(b);
            }
            if let Some(l) = first.get("lengthText") {
                orig_dur = parse_clock_duration(&runs_text(l));
            }
            if mvt == "MUSIC_VIDEO_TYPE_ATV" {
                let thumb = first
                    .get("thumbnail")
                    .and_then(|t| t.get("thumbnails"))
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.last())
                    .and_then(|t| t.get("url"))
                    .and_then(Value::as_str)
                    .map(upgrade_square_thumb);
                return Some(ResolvedYtmTrack {
                    video_id: original_id.clone(),
                    url: format!("https://music.youtube.com/watch?v={original_id}"),
                    resolved: false,
                    original_video_id: original_id,
                    title: if orig_title.is_empty() { None } else { Some(orig_title) },
                    artist: if orig_artist.is_empty() { None } else { Some(orig_artist) },
                    album: None,
                    square_thumbnail: thumb,
                });
            }
        }

        let mut counterparts = Vec::new();
        collect_values(&next_data, "counterpart", &mut counterparts);
        for cp in counterparts {
            let cp_mvt = find_first_value(cp, "musicVideoType")
                .and_then(Value::as_str)
                .unwrap_or("");
            if cp_mvt == "MUSIC_VIDEO_TYPE_ATV" {
                if let Some(cp_vid) = find_first_value(cp, "videoId").and_then(Value::as_str) {
                    if is_yt_video_id(cp_vid) {
                        let cp_title = cp.get("title").map(runs_text).filter(|s| !s.trim().is_empty());
                        let cp_artist = cp
                            .get("longBylineText")
                            .map(extract_artist_before_bullet)
                            .filter(|s| !s.trim().is_empty());
                        return Some(ResolvedYtmTrack {
                            video_id: cp_vid.to_string(),
                            url: format!("https://music.youtube.com/watch?v={cp_vid}"),
                            resolved: true,
                            original_video_id: original_id,
                            title: cp_title,
                            artist: cp_artist,
                            album: None,
                            square_thumbnail: None,
                        });
                    }
                }
            }
        }
    }

    let query = if !orig_title.is_empty() {
        let cleaned_artist = orig_artist.trim();
        if !cleaned_artist.is_empty() {
            format!("{cleaned_artist} {orig_title}")
        } else {
            orig_title.clone()
        }
    } else if let Some(hint) = title_hint {
        orig_title = hint.trim().to_string();
        hint.trim().to_string()
    } else {
        return None;
    };

    if query.trim().is_empty() {
        return None;
    }

    let search_data = post_ytm(
        client,
        "search",
        json!({
            "context": ytm_context(),
            "query": query,
            "params": YTM_SONGS_PARAMS
        }),
    )
    .await?;

    let mut items = Vec::new();
    collect_values(&search_data, "musicResponsiveListItemRenderer", &mut items);

    let mut best: Option<(f64, ResolvedYtmTrack)> = None;
    for item in items.into_iter().take(6) {
        let Some((vid, c_title, c_artist, c_album, c_dur, c_thumb)) = parse_search_item(item) else {
            continue;
        };
        let Some(score) = score_ytm_candidate(
            &orig_title,
            &orig_artist,
            orig_dur,
            &c_title,
            &c_artist,
            c_dur,
        ) else {
            continue;
        };
        let track = ResolvedYtmTrack {
            url: format!("https://music.youtube.com/watch?v={vid}"),
            resolved: vid != original_id,
            video_id: vid,
            original_video_id: original_id.clone(),
            title: Some(c_title),
            artist: if c_artist.is_empty() { None } else { Some(c_artist) },
            album: c_album,
            square_thumbnail: c_thumb,
        };
        match &best {
            Some((prev, _)) if *prev >= score => {}
            _ => best = Some((score, track)),
        }
    }

    best.map(|(_, track)| track)
}

pub async fn inspect_ytm_video_id(video_id: &str) -> Option<YtmIdCheck> {
    if !is_yt_video_id(video_id) {
        return None;
    }
    let client = ytm_http_client();
    let next_data = post_ytm(
        client,
        "next",
        json!({
            "context": ytm_context(),
            "videoId": video_id,
            "enablePersistentPlaylistPanel": true,
            "isAudioOnly": true,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"
        }),
    )
    .await?;

    let mut renderers = Vec::new();
    collect_values(&next_data, "playlistPanelVideoRenderer", &mut renderers);
    let Some(first) = renderers.first() else {
        return None;
    };
    let mvt = find_first_value(first, "musicVideoType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_atv = mvt == "MUSIC_VIDEO_TYPE_ATV";
    let title = first.get("title").map(runs_text).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let artist = first
        .get("longBylineText")
        .map(extract_artist_before_bullet)
        .filter(|s| !s.is_empty());
    let duration = first.get("lengthText").and_then(|l| parse_clock_duration(&runs_text(l)));
    let square_thumbnail = first
        .get("thumbnail")
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .map(upgrade_square_thumb);

    let mut counterpart: Option<YtmSearchCandidate> = None;
    if !is_atv {
        let mut counterparts = Vec::new();
        collect_values(&next_data, "counterpart", &mut counterparts);
        for cp in counterparts {
            let cp_mvt = find_first_value(cp, "musicVideoType")
                .and_then(Value::as_str)
                .unwrap_or("");
            if cp_mvt == "MUSIC_VIDEO_TYPE_ATV" {
                if let Some(cp_vid) = find_first_value(cp, "videoId").and_then(Value::as_str) {
                    if is_yt_video_id(cp_vid) {
                        let cp_title = cp
                            .get("title")
                            .map(runs_text)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| title.clone().unwrap_or_default());
                        let cp_artist = cp
                            .get("longBylineText")
                            .map(extract_artist_before_bullet)
                            .filter(|s| !s.is_empty());
                        let cp_dur = cp
                            .get("lengthText")
                            .and_then(|l| parse_clock_duration(&runs_text(l)));
                        let cp_thumb = cp
                            .get("thumbnail")
                            .and_then(|t| t.get("thumbnails"))
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.last())
                            .and_then(|t| t.get("url"))
                            .and_then(Value::as_str)
                            .map(upgrade_square_thumb);
                        counterpart = Some(YtmSearchCandidate {
                            video_id: cp_vid.to_string(),
                            url: format!("https://music.youtube.com/watch?v={cp_vid}"),
                            title: cp_title,
                            artist: cp_artist,
                            album: None,
                            duration: cp_dur,
                            square_thumbnail: cp_thumb,
                            score: 1.0,
                        });
                        break;
                    }
                }
            }
        }
    }

    Some(YtmIdCheck {
        video_id: video_id.to_string(),
        is_atv,
        title,
        artist,
        duration,
        square_thumbnail,
        counterpart,
    })
}

pub async fn search_official_audio_by_metadata(
    title: &str,
    artist: &str,
    duration_secs: Option<u64>,
) -> Option<YtmSearchCandidate> {
    let t = title.trim();
    let a = artist.trim();
    if t.is_empty() {
        return None;
    }
    let query = if a.is_empty() {
        t.to_string()
    } else {
        format!("{a} {t}")
    };
    let client = ytm_http_client();
    let search_data = post_ytm(
        client,
        "search",
        json!({
            "context": ytm_context(),
            "query": query,
            "params": YTM_SONGS_PARAMS
        }),
    )
    .await?;

    let mut items = Vec::new();
    collect_values(&search_data, "musicResponsiveListItemRenderer", &mut items);

    let mut best: Option<YtmSearchCandidate> = None;
    for item in items.into_iter().take(6) {
        let Some((vid, c_title, c_artist, c_album, c_dur, c_thumb)) = parse_search_item(item) else {
            continue;
        };
        let Some(score) = score_ytm_candidate(t, a, duration_secs, &c_title, &c_artist, c_dur) else {
            continue;
        };
        if score < 0.68 {
            continue;
        }
        let cand = YtmSearchCandidate {
            url: format!("https://music.youtube.com/watch?v={vid}"),
            video_id: vid,
            title: c_title,
            artist: if c_artist.is_empty() { None } else { Some(c_artist) },
            album: c_album,
            duration: c_dur,
            square_thumbnail: c_thumb,
            score,
        };
        match &best {
            Some(prev) if prev.score >= cand.score => {}
            _ => best = Some(cand),
        }
    }
    best
}
