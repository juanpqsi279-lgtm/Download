use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::config::{clean_windows_prefix, get_download_dir, user_data_dir};
use crate::metadata::{
    extract_embedded_cover_only, is_audio_ext, is_media_ext, probe_media_tags,
};

static LIB_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub items: Vec<String>,
    pub created_at: f64,
    pub updated_at: f64,
}

fn imported_media_dir() -> PathBuf {
    user_data_dir().join("imported_media")
}

fn registry_file() -> PathBuf {
    user_data_dir().join("library_registry.json")
}

fn extra_folders_file() -> PathBuf {
    user_data_dir().join("scan_folders.json")
}

fn playlists_file() -> PathBuf {
    user_data_dir().join("playlists.json")
}

fn lyrics_dir() -> PathBuf {
    user_data_dir().join("lyrics")
}

fn sidecar_key(path: &Path) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    clean_windows_prefix(path).to_ascii_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn path_key(path: &Path) -> String {
    let s = clean_windows_prefix(path);
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

pub fn guess_media_mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "opus" => "audio/opus",
        "ogg" => "audio/ogg",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

fn load_string_list(file: &Path) -> Vec<String> {
    if let Ok(raw) = fs::read_to_string(file) {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
            return list;
        }
    }
    Vec::new()
}

fn save_string_list(file: &Path, items: &[String]) {
    if let Some(p) = file.parent() {
        let _ = fs::create_dir_all(p);
    }
    if let Ok(body) = serde_json::to_string_pretty(items) {
        let _ = fs::write(file, body);
    }
}

pub fn list_extra_folders() -> Vec<String> {
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_string_list(&extra_folders_file())
        .into_iter()
        .filter(|p| Path::new(p).is_dir())
        .collect()
}

pub fn add_scan_folder(folder_path: &str) -> Result<Vec<String>, String> {
    let p = Path::new(folder_path.trim());
    if !p.is_dir() {
        return Err("La carpeta seleccionada no existe.".into());
    }
    let resolved = clean_windows_prefix(&p.canonicalize().map_err(|e| e.to_string())?);
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut existing = load_string_list(&extra_folders_file());
    let key = path_key(Path::new(&resolved));
    if !existing.iter().any(|x| path_key(Path::new(x)) == key) {
        existing.push(resolved);
        save_string_list(&extra_folders_file(), &existing);
    }
    Ok(existing)
}

pub fn remove_scan_folder(folder_path: &str) -> Vec<String> {
    let target_key = path_key(Path::new(folder_path.trim()));
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let filtered: Vec<String> = load_string_list(&extra_folders_file())
        .into_iter()
        .filter(|x| path_key(Path::new(x)) != target_key)
        .collect();
    save_string_list(&extra_folders_file(), &filtered);
    filtered
}

pub fn get_device_media_dirs() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let dl_key = path_key(&get_download_dir().canonicalize().unwrap_or_else(|_| get_download_dir()));
    seen.insert(dl_key);

    for (dir_opt, label) in [
        (dirs::audio_dir(), "Música"),
        (dirs::video_dir(), "Videos"),
        (dirs::download_dir(), "Descargas"),
    ] {
        if let Some(d) = dir_opt {
            if d.is_dir() {
                let res = d.canonicalize().unwrap_or(d);
                if seen.insert(path_key(&res)) {
                    out.push((res, label.to_string()));
                }
            }
        }
    }
    for extra in list_extra_folders() {
        let p = PathBuf::from(&extra);
        if p.is_dir() {
            let res = p.canonicalize().unwrap_or(p);
            if seen.insert(path_key(&res)) {
                let name = res
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Carpeta")
                    .to_string();
                out.push((res, name));
            }
        }
    }
    out
}

pub fn is_allowed_media_path(target: &Path) -> bool {
    let Ok(resolved) = target.canonicalize() else {
        return false;
    };
    let ext = resolved
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if !is_media_ext(ext) {
        return false;
    }

    let mut roots = vec![get_download_dir(), imported_media_dir()];
    for (d, _) in get_device_media_dirs() {
        roots.push(d);
    }
    for root in roots {
        if let Ok(root_res) = root.canonicalize() {
            if resolved == root_res || resolved.starts_with(&root_res) {
                return true;
            }
        }
    }

    let key = path_key(&resolved);
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_string_list(&registry_file())
        .into_iter()
        .any(|reg| Path::new(&reg).canonicalize().map(|r| path_key(&r) == key).unwrap_or(false))
}

pub fn build_media_item(
    path: &Path,
    source: &str,
    folder_path: &str,
    folder_group: Option<&str>,
) -> Option<Value> {
    let meta_fs = fs::metadata(path).ok()?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = if is_audio_ext(&ext) { "audio" } else { "video" };
    let tags = probe_media_tags(path);

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Pista")
        .to_string();
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("pista")
        .to_string();
    let mtime = meta_fs
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    let has_cover = if source == "usb" {
        tags.has_cover
    } else {
        tags.has_cover || find_folder_cover(path.parent()).is_some()
    };

    Some(json!({
        "path": clean_windows_prefix(path),
        "filename": filename,
        "title": tags.title.unwrap_or(stem),
        "artist": tags.artist.unwrap_or_default(),
        "album": tags.album.unwrap_or_default(),
        "year": tags.year.unwrap_or_default(),
        "genre": tags.genre.unwrap_or_default(),
        "track": tags.track.unwrap_or_default(),
        "kind": kind,
        "ext": ext.to_ascii_uppercase(),
        "mime": guess_media_mime(path),
        "duration": tags.duration,
        "bitrate": tags.bitrate,
        "codec": tags.codec,
        "size": meta_fs.len(),
        "mtime": mtime,
        "has_cover": has_cover,
        "source": source,
        "folder_path": if folder_path.is_empty() { folder_group.unwrap_or("!Download") } else { folder_path },
        "folder_group": folder_group,
    }))
}

fn find_folder_cover(dir: Option<&Path>) -> Option<PathBuf> {
    let d = dir?;
    for name in ["cover.jpg", "folder.jpg", "front.jpg", "album.jpg", "cover.png", "folder.png"] {
        let cand = d.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn extract_library_cover(path: &Path) -> Option<(Vec<u8>, String)> {
    if !is_allowed_media_path(path) || !path.is_file() {
        return None;
    }
    let resolved = path.canonicalize().ok()?;
    if let Some(embedded) = extract_embedded_cover_only(&resolved) {
        return Some(embedded);
    }
    if let Some(fc) = find_folder_cover(resolved.parent()) {
        if let Ok(bytes) = fs::read(&fc) {
            let mime = if fc.extension().and_then(|s| s.to_str()) == Some("png") {
                "image/png"
            } else {
                "image/jpeg"
            };
            return Some((bytes, mime.to_string()));
        }
    }
    None
}

fn should_skip_dir(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    matches!(
        low.as_str(),
        ".git" | ".svn" | ".venv" | "venv" | "node_modules" | "__pycache__"
            | "$recycle.bin" | "system volume information" | "appdata"
    )
}

fn collect_dir_into(
    root: &Path,
    source: &str,
    root_label: &str,
    max_files: usize,
    seen_keys: &mut HashSet<String>,
    items: &mut Vec<Value>,
) {
    if !root.is_dir() {
        return;
    }
    let Ok(root_res) = root.canonicalize() else {
        return;
    };
    let mut count = 0usize;
    let walker = WalkDir::new(&root_res)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                return !should_skip_dir(&e.file_name().to_string_lossy());
            }
            true
        });

    for entry in walker.flatten() {
        if count >= max_files {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !is_media_ext(ext) {
            continue;
        }
        let Ok(res) = path.canonicalize() else {
            continue;
        };
        let key = path_key(&res);
        if !seen_keys.insert(key) {
            continue;
        }
        let rel_parent = res
            .parent()
            .and_then(|p| p.strip_prefix(&root_res).ok())
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let folder_path = if rel_parent.is_empty() || rel_parent == "." {
            root_label.to_string()
        } else {
            format!("{root_label}/{rel_parent}")
        };
        if let Some(item) = build_media_item(&res, source, &folder_path, Some(root_label)) {
            items.push(item);
            count += 1;
        }
    }
}

pub fn scan_library(scope: &str) -> Vec<Value> {
    let include_device = !scope.eq_ignore_ascii_case("app");
    let dl_dir = get_download_dir();
    let mut seen_keys = HashSet::new();
    let mut items = Vec::new();

    collect_dir_into(&dl_dir, "downloaded", "!Download", 1500, &mut seen_keys, &mut items);
    collect_dir_into(&imported_media_dir(), "imported", "Importados", 1500, &mut seen_keys, &mut items);

    {
        let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for reg in load_string_list(&registry_file()) {
            let p = PathBuf::from(&reg);
            if p.is_file() {
                if let Ok(res) = p.canonicalize() {
                    if seen_keys.insert(path_key(&res)) {
                        let parent_name = res
                            .parent()
                            .and_then(|pr| pr.file_name())
                            .and_then(|s| s.to_str())
                            .unwrap_or("Local")
                            .to_string();
                        if let Some(item) =
                            build_media_item(&res, "registered", &parent_name, Some(&parent_name))
                        {
                            items.push(item);
                        }
                    }
                }
            }
        }
    }

    if include_device {
        for (dir, label) in get_device_media_dirs() {
            collect_dir_into(&dir, "device", &label, 1500, &mut seen_keys, &mut items);
        }
    }

    items.sort_by(|a, b| {
        let ma = a.get("mtime").and_then(Value::as_f64).unwrap_or(0.0);
        let mb = b.get("mtime").and_then(Value::as_f64).unwrap_or(0.0);
        mb.partial_cmp(&ma).unwrap_or(std::cmp::Ordering::Equal)
    });
    items
}

pub fn register_external_paths(paths: &[String]) -> Vec<Value> {
    let mut added = Vec::new();
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut reg = load_string_list(&registry_file());
    let mut keys: HashSet<String> = reg
        .iter()
        .filter_map(|p| Path::new(p).canonicalize().ok().map(|r| path_key(&r)))
        .collect();

    for raw in paths {
        let p = Path::new(raw.trim());
        if !p.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !is_media_ext(ext) {
            continue;
        }
        if let Ok(res) = p.canonicalize() {
            let k = path_key(&res);
            let clean = clean_windows_prefix(&res);
            if keys.insert(k) {
                reg.push(clean.clone());
            }
            let parent_name = res
                .parent()
                .and_then(|pr| pr.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("Local")
                .to_string();
            if let Some(item) = build_media_item(&res, "registered", &parent_name, Some(&parent_name))
            {
                added.push(item);
            }
        }
    }
    save_string_list(&registry_file(), &reg);
    added
}

pub fn save_uploaded_media(filename: &str, bytes: &[u8]) -> Result<Value, String> {
    if bytes.is_empty() {
        return Err("El archivo está vacío.".into());
    }
    if bytes.len() > 500 * 1024 * 1024 {
        return Err("El archivo supera el límite de 500 MB.".into());
    }
    let clean_name = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("pista.mp3");
    let ext = Path::new(clean_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if !is_media_ext(ext) {
        return Err(format!("Formato no compatible ({ext})."));
    }

    let dir = imported_media_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut target = dir.join(clean_name);
    if target.exists() {
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("pista")
            .to_string();
        let mut idx = 1usize;
        loop {
            let cand = dir.join(format!("{stem} ({idx}).{ext}"));
            if !cand.exists() {
                target = cand;
                break;
            }
            idx += 1;
        }
    }
    fs::write(&target, bytes).map_err(|e| e.to_string())?;
    let res = target.canonicalize().unwrap_or(target);
    build_media_item(&res, "imported", "Importados", Some("Importados"))
        .ok_or_else(|| "No se pudo leer el archivo importado.".into())
}

fn load_playlists_raw() -> Vec<PlaylistEntry> {
    if let Ok(raw) = fs::read_to_string(playlists_file()) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(arr) = val.get("playlists") {
                if let Ok(parsed) = serde_json::from_value::<Vec<PlaylistEntry>>(arr.clone()) {
                    return parsed;
                }
            }
        }
    }
    Vec::new()
}

fn save_playlists_raw(playlists: &[PlaylistEntry]) {
    if let Some(p) = playlists_file().parent() {
        let _ = fs::create_dir_all(p);
    }
    if let Ok(body) = serde_json::to_string_pretty(&json!({ "playlists": playlists })) {
        let _ = fs::write(playlists_file(), body);
    }
}

pub fn list_playlists() -> Vec<PlaylistEntry> {
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_playlists_raw()
}

pub fn create_playlist(name: &str, kind: &str, items: Vec<String>) -> Result<PlaylistEntry, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Escribe un nombre para la lista.".into());
    }
    let clean_kind = match kind {
        "audio" | "video" | "mixed" => kind,
        _ => "mixed",
    };
    let now = now_secs();
    let entry = PlaylistEntry {
        id: Uuid::new_v4().simple().to_string()[..10].to_string(),
        name: clean.chars().take(80).collect(),
        kind: clean_kind.to_string(),
        items: items.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        created_at: now,
        updated_at: now,
    };
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load_playlists_raw();
    all.insert(0, entry.clone());
    save_playlists_raw(&all);
    Ok(entry)
}

pub fn update_playlist(
    id: &str,
    name: Option<String>,
    kind: Option<String>,
    items: Option<Vec<String>>,
) -> Result<Option<PlaylistEntry>, String> {
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load_playlists_raw();
    for pl in &mut all {
        if pl.id == id {
            if let Some(n) = name {
                let c = n.trim();
                if c.is_empty() {
                    return Err("El nombre no puede estar vacío.".into());
                }
                pl.name = c.chars().take(80).collect();
            }
            if let Some(k) = kind {
                if matches!(k.as_str(), "audio" | "video" | "mixed") {
                    pl.kind = k;
                }
            }
            if let Some(it) = items {
                pl.items = it.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            }
            pl.updated_at = now_secs();
            let updated = pl.clone();
            save_playlists_raw(&all);
            return Ok(Some(updated));
        }
    }
    Ok(None)
}

pub fn delete_playlist(id: &str) -> bool {
    let _g = LIB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load_playlists_raw();
    let orig_len = all.len();
    all.retain(|p| p.id != id);
    if all.len() == orig_len {
        return false;
    }
    save_playlists_raw(&all);
    true
}

pub fn get_track_lyrics(path: &Path) -> Result<Value, String> {
    if !is_allowed_media_path(path) {
        return Err("Archivo fuera de las carpetas permitidas.".into());
    }
    let resolved = path.canonicalize().map_err(|_| "Archivo no encontrado.".to_string())?;
    let adj = resolved.with_extension("lrc");
    if adj.is_file() {
        let text = fs::read_to_string(&adj).unwrap_or_default().trim().to_string();
        if !text.is_empty() {
            return Ok(json!({ "found": true, "source": "local_lrc", "synced": text.contains('['), "lyrics": text }));
        }
    }
    let sc = lyrics_dir().join(format!("{}.lrc", sidecar_key(&resolved)));
    if sc.is_file() {
        let text = fs::read_to_string(&sc).unwrap_or_default().trim().to_string();
        if !text.is_empty() {
            return Ok(json!({ "found": true, "source": "saved", "synced": text.contains('['), "lyrics": text }));
        }
    }
    Ok(json!({ "found": false, "source": "none", "synced": false, "lyrics": "" }))
}

pub fn save_track_lyrics(path: &Path, lyrics: &str) -> Result<Value, String> {
    if !is_allowed_media_path(path) {
        return Err("Archivo fuera de las carpetas permitidas.".into());
    }
    let resolved = path.canonicalize().map_err(|_| "El archivo ya no existe.".to_string())?;
    let sc = lyrics_dir().join(format!("{}.lrc", sidecar_key(&resolved)));
    let cleaned = lyrics.trim();
    if cleaned.is_empty() {
        let _ = fs::remove_file(&sc);
        return Ok(json!({ "saved": true, "cleared": true, "synced": false }));
    }
    fs::create_dir_all(lyrics_dir()).map_err(|e| e.to_string())?;
    fs::write(&sc, cleaned).map_err(|e| e.to_string())?;
    Ok(json!({ "saved": true, "cleared": false, "synced": cleaned.contains('[') }))
}

pub fn srt_to_vtt(raw: &str) -> String {
    let cleaned = raw.trim().replace("\r\n", "\n");
    if cleaned.is_empty() {
        return String::new();
    }
    if cleaned.to_ascii_uppercase().starts_with("WEBVTT") {
        return cleaned;
    }
    let converted = cleaned
        .lines()
        .map(|line| {
            if line.contains("-->") {
                line.replace(',', ".")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("WEBVTT\n\n{converted}")
}

pub fn get_video_subtitles(path: &Path) -> Result<Value, String> {
    if !is_allowed_media_path(path) {
        return Err("Archivo fuera de las carpetas permitidas.".into());
    }
    let resolved = path.canonicalize().map_err(|_| "Archivo no encontrado.".to_string())?;
    let stem = resolved.with_extension("");
    let candidates = [
        resolved.with_extension("vtt"),
        resolved.with_extension("srt"),
        PathBuf::from(format!("{}.es.vtt", stem.to_string_lossy())),
        PathBuf::from(format!("{}.es.srt", stem.to_string_lossy())),
        PathBuf::from(format!("{}.en.vtt", stem.to_string_lossy())),
        PathBuf::from(format!("{}.en.srt", stem.to_string_lossy())),
    ];
    for cand in candidates {
        if cand.is_file() {
            if let Ok(raw) = fs::read_to_string(&cand) {
                let vtt = srt_to_vtt(&raw);
                if !vtt.is_empty() {
                    return Ok(json!({ "found": true, "source": "local_file", "vtt": vtt }));
                }
            }
        }
    }
    Ok(json!({ "found": false, "source": Value::Null, "vtt": "" }))
}
