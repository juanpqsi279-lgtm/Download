use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag, TimestampFrame};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::items::Timestamp;
use lofty::tag::{Accessor, ItemKey, Tag, TagExt, TagType};
use lofty::TextEncoding;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::config::{hide_console_if_windows, resolve_binary};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProbedTags {
    pub duration: Option<f64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub track: Option<String>,
    pub bitrate: Option<u32>,
    pub codec: Option<String>,
    pub has_cover: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MetadataUpdate {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub track: Option<String>,
    pub cover_bytes: Option<(Vec<u8>, String)>,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UsbTrackInspection {
    pub tags: ProbedTags,
    pub cover_dims: Option<(u32, u32)>,
    pub embedded_youtube_id: Option<String>,
}

pub fn probe_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
        return None;
    }

    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 3 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 && i + 7 <= bytes.len() {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
                return None;
            }
            i += seg_len;
        }
        return None;
    }

    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk = &bytes[12..16];
        if chunk == b"VP8X" {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        } else if chunk == b"VP8 " && bytes.len() >= 30 {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        } else if chunk == b"VP8L" && bytes.len() >= 25 {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
    }

    None
}

fn find_youtube_id_in_text(raw: &str) -> Option<String> {
    if let Some(id) = crate::ytmusic::extract_youtube_video_id(raw) {
        return Some(id);
    }
    for scheme in ["https://", "http://"] {
        let mut search_from = 0usize;
        while let Some(rel) = raw[search_from..].find(scheme) {
            let start = search_from + rel;
            let tail = &raw[start..];
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']'))
                .unwrap_or(tail.len());
            let cand = &tail[..end];
            if let Some(id) = crate::ytmusic::extract_youtube_video_id(cand) {
                return Some(id);
            }
            search_from = start + scheme.len();
        }
    }
    None
}

pub fn inspect_audio_for_ytm_scan(path: &Path) -> UsbTrackInspection {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_audio_ext(&ext) {
        if let Ok(tagged) = Probe::open(path).and_then(|p| p.read()) {
            let mut tags = probe_audio_lofty(path, &ext).unwrap_or_default();
            let mut cover_dims: Option<(u32, u32)> = None;
            let mut embedded_youtube_id: Option<String> = None;

            for tag in tagged.tags() {
                if cover_dims.is_none() {
                    if let Some(pic) = tag.pictures().iter().find(|p| p.data().len() > 32) {
                        cover_dims = probe_image_dimensions(pic.data());
                        tags.has_cover = true;
                    }
                }
                if embedded_youtube_id.is_none() {
                    for item in tag.items() {
                        if let Some(txt) = item.value().text() {
                            if let Some(id) = find_youtube_id_in_text(txt) {
                                embedded_youtube_id = Some(id);
                                break;
                            }
                        }
                    }
                }
                if cover_dims.is_some() && embedded_youtube_id.is_some() {
                    break;
                }
            }

            return UsbTrackInspection {
                tags,
                cover_dims,
                embedded_youtube_id,
            };
        }
    }

    UsbTrackInspection {
        tags: probe_media_tags(path),
        cover_dims: None,
        embedded_youtube_id: None,
    }
}

pub fn is_audio_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "m4a" | "flac" | "wav" | "opus" | "ogg" | "aac"
    )
}

pub fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mkv" | "webm" | "mov" | "m4v"
    )
}

pub fn is_media_ext(ext: &str) -> bool {
    is_audio_ext(ext) || is_video_ext(ext)
}

fn codec_label_from_filetype(ft: FileType, ext: &str) -> Option<String> {
    match ft {
        FileType::Mpeg => Some("MP3".into()),
        FileType::Mp4 => Some("AAC".into()),
        FileType::Flac => Some("FLAC".into()),
        FileType::Opus => Some("OPUS".into()),
        FileType::Vorbis => Some("VORBIS".into()),
        FileType::Wav => Some("PCM_S16LE".into()),
        _ => match ext.to_ascii_lowercase().as_str() {
            "mp3" => Some("MP3".into()),
            "m4a" | "aac" => Some("AAC".into()),
            "flac" => Some("FLAC".into()),
            "opus" => Some("OPUS".into()),
            "ogg" => Some("VORBIS".into()),
            "wav" => Some("PCM_S16LE".into()),
            _ => None,
        },
    }
}

pub fn probe_media_tags(path: &Path) -> ProbedTags {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_audio_ext(&ext) {
        if let Some(fast) = probe_audio_lofty(path, &ext) {
            return fast;
        }
    }
    probe_media_ffprobe(path, &ext)
}

fn probe_audio_lofty(path: &Path, ext: &str) -> Option<ProbedTags> {
    let tagged = Probe::open(path).ok()?.read().ok()?;
    let props = tagged.properties();
    let dur = props.duration().as_secs_f64();
    let duration = if dur > 0.0 { Some(dur) } else { None };
    let bitrate = props.audio_bitrate().or_else(|| props.overall_bitrate());
    let codec = codec_label_from_filetype(tagged.file_type(), ext);

    let mut out = ProbedTags {
        duration,
        bitrate,
        codec,
        ..Default::default()
    };

    let tag_opt = tagged.primary_tag().or_else(|| tagged.first_tag());
    if let Some(tag) = tag_opt {
        out.title = tag
            .title()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.artist = tag
            .artist()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                tag.get_string(&ItemKey::AlbumArtist)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        out.album = tag
            .album()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.year = tag
            .year()
            .map(|y| y.to_string())
            .or_else(|| tag.get_string(&ItemKey::Year).and_then(extract_4_digits))
            .or_else(|| tag.get_string(&ItemKey::RecordingDate).and_then(extract_4_digits));
        out.genre = tag
            .genre()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.track = match (tag.track(), tag.track_total()) {
            (Some(t), Some(tot)) if tot > 0 => Some(format!("{t}/{tot}")),
            (Some(t), _) => Some(t.to_string()),
            _ => tag
                .get_string(&ItemKey::TrackNumber)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        };
        out.has_cover = tag.pictures().iter().any(|p| p.data().len() > 32);
    }

    if !out.has_cover && tagged.tags().iter().any(|t| !t.pictures().is_empty()) {
        out.has_cover = true;
    }

    Some(out)
}

fn extract_4_digits(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    for win in bytes.windows(4) {
        if win.iter().all(|b| b.is_ascii_digit()) {
            return String::from_utf8(win.to_vec()).ok();
        }
    }
    None
}

fn probe_media_ffprobe(path: &Path, ext: &str) -> ProbedTags {
    let mut out = ProbedTags::default();
    let Some(ffprobe) = resolve_binary("ffprobe") else {
        return out;
    };
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(path);
    hide_console_if_windows(&mut cmd);

    let Ok(proc_out) = cmd.output() else {
        return out;
    };
    if !proc_out.status.success() {
        return out;
    }
    let Ok(data) = serde_json::from_slice::<Value>(&proc_out.stdout) else {
        return out;
    };

    let fmt = data.get("format").and_then(Value::as_object);
    let streams = data
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut tags_map = std::collections::HashMap::<String, String>::new();
    for st in &streams {
        if st.get("codec_type").and_then(Value::as_str) == Some("audio") {
            if let Some(t) = st.get("tags").and_then(Value::as_object) {
                for (k, v) in t {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        tags_map.entry(k.to_ascii_lowercase()).or_insert_with(|| s.to_string());
                    }
                }
            }
        }
    }
    if let Some(f) = fmt {
        if let Some(d) = f.get("duration").and_then(Value::as_str) {
            if let Ok(val) = d.parse::<f64>() {
                out.duration = Some(val.max(0.0));
            }
        }
        if let Some(b) = f.get("bit_rate").and_then(Value::as_str) {
            if let Ok(val) = b.parse::<f64>() {
                out.bitrate = Some(((val / 1000.0).round() as u32).max(1));
            }
        }
        if let Some(t) = f.get("tags").and_then(Value::as_object) {
            for (k, v) in t {
                if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    tags_map.insert(k.to_ascii_lowercase(), s.to_string());
                }
            }
        }
    }

    out.title = tags_map.get("title").cloned();
    out.artist = tags_map
        .get("artist")
        .or_else(|| tags_map.get("album_artist"))
        .cloned();
    out.album = tags_map.get("album").cloned();
    out.year = tags_map
        .get("date")
        .or_else(|| tags_map.get("year"))
        .and_then(|d| extract_4_digits(d).or_else(|| Some(d.chars().take(16).collect())));
    out.genre = tags_map.get("genre").cloned();
    out.track = tags_map
        .get("track")
        .or_else(|| tags_map.get("tracknumber"))
        .cloned();

    let is_audio = is_audio_ext(ext);
    for st in &streams {
        let ct = st.get("codec_type").and_then(Value::as_str).unwrap_or("");
        let attached = st
            .get("disposition")
            .and_then(|d| d.get("attached_pic"))
            .and_then(Value::as_i64)
            == Some(1);
        if attached || (is_audio && ct == "video") {
            out.has_cover = true;
        }
        if out.codec.is_none() && ((is_audio && ct == "audio") || (!is_audio && ct == "video")) {
            out.codec = st
                .get("codec_name")
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_uppercase());
        }
    }

    out
}

pub fn detect_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else {
        "image/jpeg"
    }
}

pub fn extract_embedded_cover_only(path: &Path) -> Option<(Vec<u8>, String)> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_audio_ext(&ext) {
        if let Ok(tagged) = Probe::open(path).and_then(|p| p.read()) {
            for tag in tagged.tags() {
                if let Some(pic) = tag.pictures().iter().find(|p| p.data().len() > 32) {
                    let mime = pic
                        .mime_type()
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_else(|| detect_image_mime(pic.data()).to_string());
                    return Some((pic.data().to_vec(), mime));
                }
            }
        }
    }

    let ffmpeg = resolve_binary("ffmpeg")?;
    if is_video_ext(&ext) {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-v", "error", "-ss", "1", "-i"])
            .arg(path)
            .args([
                "-an",
                "-vcodec",
                "mjpeg",
                "-vf",
                "scale=640:-2",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-",
            ]);
        hide_console_if_windows(&mut cmd);
        if let Ok(out) = cmd.output() {
            if out.status.success() && out.stdout.len() > 64 {
                return Some((out.stdout, "image/jpeg".to_string()));
            }
        }
    }

    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args(["-an", "-vcodec", "mjpeg", "-frames:v", "1", "-f", "image2pipe", "-"]);
    hide_console_if_windows(&mut cmd);
    let out = cmd.output().ok()?;
    if out.status.success() && out.stdout.len() > 64 {
        return Some((out.stdout, "image/jpeg".to_string()));
    }
    None
}

pub async fn resolve_cover_input(
    cover_url: Option<&str>,
    cover_base64: Option<&str>,
) -> Result<Option<(Vec<u8>, String)>, String> {
    if let Some(raw_b64) = cover_base64.map(str::trim).filter(|s| !s.is_empty()) {
        let mut hint_png = false;
        let payload = if raw_b64.starts_with("data:") {
            let (hdr, body) = raw_b64.split_once(',').unwrap_or(("", raw_b64));
            hint_png = hdr.to_ascii_lowercase().contains("png");
            body
        } else {
            raw_b64
        };
        let decoded = B64
            .decode(payload.trim())
            .map_err(|_| "Imagen base64 inválida.".to_string())?;
        if decoded.len() < 32 || decoded.len() > 5 * 1024 * 1024 {
            return Err("La carátula es inválida o supera 5 MB.".to_string());
        }
        let mime = if hint_png || decoded.starts_with(b"\x89PNG") {
            "image/png".to_string()
        } else {
            "image/jpeg".to_string()
        };
        return Ok(Some((decoded, mime)));
    }

    if let Some(url) = cover_url.map(str::trim).filter(|s| !s.is_empty()) {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(url)
            .header("User-Agent", "!Download-RustBeta/2.0")
            .send()
            .await
            .map_err(|_| "No se pudo descargar la carátula.".to_string())?;
        if !resp.status().is_success() {
            return Err("El servidor rechazó la carátula.".to_string());
        }
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_ascii_lowercase();
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        if bytes.len() < 32 || bytes.len() > 5 * 1024 * 1024 {
            return Err("La imagen de carátula supera 5 MB o está vacía.".to_string());
        }
        let mime = if ctype.contains("png") {
            "image/png".to_string()
        } else {
            "image/jpeg".to_string()
        };
        return Ok(Some((bytes.to_vec(), mime)));
    }

    Ok(None)
}

pub(crate) fn ensure_jpeg_or_png(bytes: Vec<u8>, _mime: &str) -> Result<(Vec<u8>, MimeType), String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok((bytes, MimeType::Png));
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Ok((bytes, MimeType::Jpeg));
    }
    let ffmpeg = resolve_binary("ffmpeg")
        .ok_or_else(|| "FFmpeg es necesario para convertir esa imagen a JPEG.".to_string())?;
    let tmp = tempfile::Builder::new()
        .prefix("exclaim_cov_")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let src = tmp.path().join("cover.img");
    let dst = tmp.path().join("cover.jpg");
    fs::write(&src, &bytes).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-v", "error", "-i"])
        .arg(&src)
        .args([
            "-vf",
            "scale='min(600,iw)':'min(600,ih)':force_original_aspect_ratio=decrease",
            "-frames:v",
            "1",
            "-q:v",
            "4",
        ])
        .arg(&dst);
    hide_console_if_windows(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() || !dst.is_file() {
        return Err("No se pudo convertir la carátula a JPEG.".to_string());
    }
    let jpeg = fs::read(&dst).map_err(|e| e.to_string())?;
    Ok((jpeg, MimeType::Jpeg))
}

pub fn apply_audio_metadata_sync(path: &Path, update: MetadataUpdate) -> Result<(), String> {
    if !path.is_file() {
        return Err("El archivo de audio ya no existe.".to_string());
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !is_audio_ext(&ext) {
        return Err("Solo se pueden editar metadatos en archivos de audio.".to_string());
    }

    let mut tagged = Probe::open(path)
        .map_err(|e| format!("No se pudo abrir el audio: {e}"))?
        .read()
        .map_err(|e| format!("No se pudieron leer etiquetas del archivo: {e}"))?;

    let primary_type = tagged.primary_tag_type();
    if tagged.tag(primary_type).is_none() {
        tagged.insert_tag(Tag::new(primary_type));
    }

    let target_tag_type = if tagged.file_type() == FileType::Wav {
        if tagged.tag(TagType::Id3v2).is_none() {
            tagged.insert_tag(Tag::new(TagType::Id3v2));
        }
        TagType::Id3v2
    } else {
        primary_type
    };

    let clear_year = update
        .year
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(false);
    let mut effective_year: Option<u16> = None;

    if let Some(tag) = tagged.tag_mut(target_tag_type) {
        if let Some(t) = update.title {
            let trimmed = t.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_title();
            } else {
                tag.set_title(trimmed);
            }
        }
        if let Some(a) = update.artist {
            let trimmed = a.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_artist();
                tag.remove_key(&ItemKey::AlbumArtist);
            } else {
                tag.set_artist(trimmed.clone());
                tag.insert_text(ItemKey::AlbumArtist, trimmed);
            }
        }
        if let Some(al) = update.album {
            let trimmed = al.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_album();
            } else {
                tag.set_album(trimmed);
            }
        }
        if let Some(y) = update.year {
            let trimmed = y.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_year();
                tag.remove_key(&ItemKey::Year);
                tag.remove_key(&ItemKey::RecordingDate);
            } else if let Some(digits) = extract_4_digits(&trimmed).and_then(|d| d.parse::<u32>().ok()) {
                tag.set_year(digits);
            } else {
                tag.insert_text(ItemKey::Year, trimmed);
            }
        }
        if let Some(g) = update.genre {
            let trimmed = g.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_genre();
            } else {
                tag.set_genre(trimmed);
            }
        }
        if let Some(tr) = update.track {
            let trimmed = tr.trim().to_string();
            if trimmed.is_empty() {
                tag.remove_track();
                tag.remove_track_total();
            } else {
                let mut parts = trimmed.splitn(2, '/');
                if let Some(Ok(n)) = parts.next().map(|s| s.trim().parse::<u32>()) {
                    tag.set_track(n);
                }
                if let Some(Ok(tot)) = parts.next().map(|s| s.trim().parse::<u32>()) {
                    tag.set_track_total(tot);
                }
            }
        }

        if let Some(src_url) = update.source_url {
            let trimmed = src_url.trim().to_string();
            if !trimmed.is_empty() {
                tag.insert_text(ItemKey::AudioSourceUrl, trimmed);
            }
        }

        if let Some((cov_bytes, cov_mime)) = update.cover_bytes {
            let (final_bytes, mime_type) = ensure_jpeg_or_png(cov_bytes, &cov_mime)?;
            let pic = Picture::new_unchecked(
                PictureType::CoverFront,
                Some(mime_type),
                Some("Cover (front)".to_string()),
                final_bytes,
            );
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(pic);
        }

        effective_year = tag.year().and_then(|y| u16::try_from(y).ok());
    }

    let write_opts = WriteOptions::default().use_id3v23(true);
    if target_tag_type == TagType::Id3v2 {
        if let Some(tag) = tagged.remove(TagType::Id3v2) {
            let mut id3 = Id3v2Tag::from(tag);
            let tdrc_id = FrameId::Valid(Cow::Borrowed("TDRC"));
            let tyer_id = FrameId::Valid(Cow::Borrowed("TYER"));
            if clear_year {
                let _ = id3.remove(&tdrc_id).count();
                let _ = id3.remove(&tyer_id).count();
            } else if let Some(yr) = effective_year {
                let _ = id3.remove(&tdrc_id).count();
                let _ = id3.remove(&tyer_id).count();
                id3.insert(Frame::Timestamp(TimestampFrame::new(
                    tdrc_id,
                    TextEncoding::UTF8,
                    Timestamp {
                        year: yr,
                        ..Timestamp::default()
                    },
                )));
            }
            id3.save_to_path(path, write_opts)
                .map_err(|e| format!("No se pudieron guardar los metadatos: {e}"))?;
            return Ok(());
        }
    }

    tagged
        .save_to_path(path, write_opts)
        .map_err(|e| format!("No se pudieron guardar los metadatos: {e}"))?;

    Ok(())
}

pub async fn lookup_metadata_online(query: &str, limit: usize) -> Result<Vec<Value>, String> {
    let cleaned = clean_track_query(query);
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    let lim = limit.clamp(1, 12).to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get("https://itunes.apple.com/search")
        .query(&[
            ("term", cleaned.as_str()),
            ("media", "music"),
            ("entity", "song"),
            ("limit", lim.as_str()),
        ])
        .header("User-Agent", "!Download-RustBeta/2.0")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err("Error consultando iTunes Search.".to_string());
    }
    let payload: Value = resp.json().await.map_err(|e| e.to_string())?;
    let results = payload
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for entry in results {
        let title = entry
            .get("trackName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let artist = entry
            .get("artistName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() && artist.is_empty() {
            continue;
        }
        let mut art = entry
            .get("artworkUrl100")
            .or_else(|| entry.get("artworkUrl60"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if art.contains("100x100bb.") {
            art = art.replace("100x100bb.", "600x600bb.");
        } else if art.contains("60x60bb.") {
            art = art.replace("60x60bb.", "600x600bb.");
        }
        let rel_date = entry
            .get("releaseDate")
            .and_then(Value::as_str)
            .unwrap_or("");
        let year = extract_4_digits(rel_date).unwrap_or_default();
        let trk = entry.get("trackNumber").and_then(Value::as_u64);
        let cnt = entry.get("trackCount").and_then(Value::as_u64);
        let track_str = match (trk, cnt) {
            (Some(t), Some(c)) if c > 0 => format!("{t}/{c}"),
            (Some(t), _) => t.to_string(),
            _ => String::new(),
        };
        let dur = entry
            .get("trackTimeMillis")
            .and_then(Value::as_f64)
            .map(|ms| (ms / 100.0).round() / 10.0);

        out.push(json!({
            "title": title,
            "artist": artist,
            "album": entry.get("collectionName").and_then(Value::as_str).unwrap_or("").trim(),
            "year": year,
            "genre": entry.get("primaryGenreName").and_then(Value::as_str).unwrap_or("").trim(),
            "track": track_str,
            "cover_url": art,
            "duration": dur,
        }));
    }
    Ok(out)
}

pub async fn lookup_lyrics_online(
    query: &str,
    artist: &str,
    title: &str,
    album: &str,
) -> Result<Vec<Value>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let q_clean = if !query.trim().is_empty() {
        clean_track_query(query)
    } else {
        format!("{} {}", artist.trim(), title.trim()).trim().to_string()
    };
    if q_clean.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .get("https://lrclib.net/api/search")
        .query(&[("q", q_clean.as_str())])
        .header("User-Agent", "!Download-RustBeta/2.0")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err("Error consultando LRCLIB.".to_string());
    }
    let rows: Vec<Value> = resp.json().await.unwrap_or_default();
    let _ = album;
    let out: Vec<Value> = rows
        .into_iter()
        .take(8)
        .filter_map(|item| {
            let synced = item.get("syncedLyrics").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let plain = item.get("plainLyrics").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if synced.is_empty() && plain.is_empty() {
                return None;
            }
            Some(json!({
                "title": item.get("trackName").and_then(Value::as_str).unwrap_or(""),
                "artist": item.get("artistName").and_then(Value::as_str).unwrap_or(""),
                "album": item.get("albumName").and_then(Value::as_str).unwrap_or(""),
                "duration": item.get("duration"),
                "synced": !synced.is_empty(),
                "lyrics": if !synced.is_empty() { synced } else { plain },
            }))
        })
        .collect();
    Ok(out)
}

pub fn clean_track_query(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some((stem, ext)) = s.rsplit_once('.') {
        if ext.len() <= 5 && is_media_ext(ext) && !stem.is_empty() {
            s = stem.to_string();
        }
    }
    s = s.replace('_', " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
