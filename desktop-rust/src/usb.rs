use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::config::{clean_windows_prefix, hide_console_if_windows};
use crate::library::{build_media_item, is_allowed_media_path};
use crate::metadata::{
    apply_audio_metadata_sync, extract_embedded_cover_only, is_audio_ext, is_media_ext,
    probe_media_tags, MetadataUpdate,
};

pub const USB_TMP_DIRNAME: &str = ".exclaim_usb_tmp";

const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

#[derive(Debug, Clone, Serialize)]
pub struct UsbDriveInfo {
    pub id: String,
    pub root_path: String,
    pub label: String,
    pub display_name: String,
    pub filesystem: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
    pub writable: bool,
    pub device: String,
}

fn normalize_drive_key(path: &Path) -> String {
    let s = clean_windows_prefix(&path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
    if cfg!(windows) {
        let trimmed = if s.len() > 3 { s.trim_end_matches(['\\', '/']) } else { s.as_str() };
        trimmed.to_ascii_lowercase()
    } else {
        s
    }
}

fn build_drive_record(
    root_path: &Path,
    label: String,
    filesystem: String,
    writable: bool,
    device: String,
    total_bytes: u64,
    free_bytes: u64,
) -> Option<UsbDriveInfo> {
    let resolved = root_path.canonicalize().ok()?;
    if !resolved.is_dir() {
        return None;
    }
    let root_str = clean_windows_prefix(&resolved);
    let used_bytes = total_bytes.saturating_sub(free_bytes);
    let used_percent = if total_bytes > 0 {
        ((used_bytes as f64 / total_bytes as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let clean_label = if label.trim().is_empty() {
        "USB".to_string()
    } else {
        label.trim().to_string()
    };
    let short_tag = if cfg!(windows) {
        root_str.trim_end_matches('\\').to_string()
    } else {
        root_str.clone()
    };
    let display_name = if clean_label != short_tag {
        format!("{clean_label} ({short_tag})")
    } else {
        short_tag
    };

    Some(UsbDriveInfo {
        id: normalize_drive_key(&resolved),
        root_path: root_str,
        label: clean_label,
        display_name,
        filesystem: if filesystem.trim().is_empty() {
            "USB".to_string()
        } else {
            filesystem.trim().to_ascii_uppercase()
        },
        total_bytes,
        free_bytes,
        used_bytes,
        used_percent,
        writable,
        device,
    })
}

#[cfg(windows)]
pub fn list_usb_drives() -> Vec<UsbDriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const FILE_READ_ONLY_VOLUME: u32 = 0x0008_0000;

    let mut drives = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for idx in 0..26u32 {
        if (mask & (1 << idx)) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root_str = format!("{letter}:\\");
        let wide: Vec<u16> = root_str.encode_utf16().chain(std::iter::once(0)).collect();
        if unsafe { GetDriveTypeW(wide.as_ptr()) } != DRIVE_REMOVABLE {
            continue;
        }

        let mut vol_buf = [0u16; 261];
        let mut fs_buf = [0u16; 64];
        let mut serial: u32 = 0;
        let mut max_comp: u32 = 0;
        let mut fs_flags: u32 = 0;
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                vol_buf.as_mut_ptr(),
                vol_buf.len() as u32,
                &mut serial,
                &mut max_comp,
                &mut fs_flags,
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            )
        };
        if ok == 0 {
            continue;
        }
        let mut free_avail: u64 = 0;
        let mut total_bytes: u64 = 0;
        let mut total_free: u64 = 0;
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                &mut total_free,
            )
        };
        if space_ok == 0 {
            continue;
        }
        let vol_len = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
        let fs_len = fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len());
        let label = String::from_utf16_lossy(&vol_buf[..vol_len]).trim().to_string();
        let fs_name = String::from_utf16_lossy(&fs_buf[..fs_len]).trim().to_string();
        let writable = (fs_flags & FILE_READ_ONLY_VOLUME) == 0;
        if let Some(rec) = build_drive_record(
            Path::new(&root_str),
            if label.is_empty() {
                "USB".to_string()
            } else {
                label
            },
            if fs_name.is_empty() {
                "FAT32".to_string()
            } else {
                fs_name
            },
            writable,
            format!("{letter}:"),
            total_bytes,
            free_avail,
        ) {
            drives.push(rec);
        }
    }
    drives
}

#[cfg(target_os = "linux")]
pub fn list_usb_drives() -> Vec<UsbDriveInfo> {
    let mut drives = Vec::new();
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return drives;
    };
    let mut seen = std::collections::HashSet::new();

    for line in mounts.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let dev = parts[0];
        let mount_str = parts[1].replace("\\040", " ").replace("\\011", "\t");
        let fstype = parts[2];
        let opts = parts[3];
        if !dev.starts_with("/dev/") {
            continue;
        }
        if matches!(mount_str.as_str(), "/" | "/boot" | "/boot/efi")
            || mount_str.starts_with("/snap/")
            || mount_str.starts_with("/sys/")
            || mount_str.starts_with("/proc/")
            || mount_str.starts_with("/dev/")
        {
            continue;
        }

        let clean_dev = dev.trim_start_matches("/dev/");
        let base_dev = clean_dev.trim_end_matches(char::is_numeric);
        let sys_block = PathBuf::from("/sys/block").join(base_dev);
        let is_removable = fs::read_to_string(sys_block.join("removable"))
            .map(|s| s.trim() == "1")
            .unwrap_or(false)
            || sys_block
                .canonicalize()
                .map(|p| p.to_string_lossy().to_ascii_lowercase().contains("/usb"))
                .unwrap_or(false);
        if !is_removable {
            continue;
        }

        let mount_path = PathBuf::from(&mount_str);
        let key = normalize_drive_key(&mount_path);
        if !seen.insert(key) {
            continue;
        }
        let label = mount_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("USB")
            .to_string();
        let writable = !opts.split(',').any(|o| o == "ro");
        let (total, free) = linux_statvfs(&mount_path).unwrap_or((0, 0));
        if let Some(rec) = build_drive_record(
            &mount_path,
            label,
            fstype.to_string(),
            writable,
            dev.to_string(),
            total,
            free,
        ) {
            drives.push(rec);
        }
    }
    drives
}

#[cfg(target_os = "linux")]
fn linux_statvfs(path: &Path) -> Option<(u64, u64)> {
    let out = Command::new("df").args(["-B1", "--output=size,avail"]).arg(path).output().ok()?;
    let txt = String::from_utf8_lossy(&out.stdout);
    let line = txt.lines().nth(1)?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .filter_map(|w| w.parse::<u64>().ok())
        .collect();
    if nums.len() >= 2 {
        Some((nums[0], nums[1]))
    } else {
        None
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn list_usb_drives() -> Vec<UsbDriveInfo> {
    Vec::new()
}

pub fn resolve_usb_drive_in(drive_root: &str, drives: &[UsbDriveInfo]) -> Result<UsbDriveInfo, String> {
    let cleaned = drive_root.trim();
    if cleaned.is_empty() {
        return Err("Selecciona primero una unidad USB.".into());
    }
    let req_key = normalize_drive_key(Path::new(cleaned));
    for d in drives {
        if d.id == req_key || normalize_drive_key(Path::new(&d.root_path)) == req_key {
            return Ok(d.clone());
        }
    }
    Err("PERMISSION:La unidad USB seleccionada ya no está conectada o no es extraíble.".into())
}

pub fn resolve_usb_drive(drive_root: &str) -> Result<UsbDriveInfo, String> {
    resolve_usb_drive_in(drive_root, &list_usb_drives())
}

pub fn assert_path_in_usb_drives(
    target: &Path,
    drive_root: &str,
    allow_root: bool,
    drives: &[UsbDriveInfo],
) -> Result<PathBuf, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    let root_res = Path::new(&drive.root_path)
        .canonicalize()
        .map_err(|_| "PERMISSION:Unidad USB inaccesible.".to_string())?;
    let candidate = target
        .canonicalize()
        .or_else(|_| {
            // Handle non-existent target (e.g. creating a new file/folder)
            let parent = target.parent().and_then(|p| p.canonicalize().ok()).ok_or(())?;
            let fname = target.file_name().ok_or(())?;
            Ok::<PathBuf, ()>(parent.join(fname))
        })
        .map_err(|_| "PERMISSION:Ruta inválida dentro de la USB.".to_string())?;

    if candidate == root_res {
        if !allow_root {
            return Err("PERMISSION:No se permite modificar ni eliminar la raíz de la USB.".into());
        }
        return Ok(candidate);
    }
    if !candidate.starts_with(&root_res) {
        return Err("PERMISSION:Operación bloqueada: la ruta está fuera de la memoria USB.".into());
    }
    if let Ok(rel) = candidate.strip_prefix(&root_res) {
        for comp in rel.components() {
            let s = comp.as_os_str().to_string_lossy();
            if s.eq_ignore_ascii_case(USB_TMP_DIRNAME) {
                return Err("PERMISSION:Acceso denegado a la carpeta temporal interna.".into());
            }
        }
    }
    Ok(candidate)
}

pub fn assert_path_in_usb(target: &Path, drive_root: &str, allow_root: bool) -> Result<PathBuf, String> {
    assert_path_in_usb_drives(target, drive_root, allow_root, &list_usb_drives())
}

pub fn resolve_usb_rel_path_in(
    drive_root: &str,
    rel_path: &str,
    drives: &[UsbDriveInfo],
) -> Result<PathBuf, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    let root_res = Path::new(&drive.root_path)
        .canonicalize()
        .map_err(|_| "PERMISSION:Unidad USB inaccesible.".to_string())?;
    let normalized = rel_path.trim().replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(root_res);
    }
    let mut candidate = root_res;
    for part in trimmed.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            return Err("PERMISSION:Ruta relativa no permitida fuera de la USB.".into());
        }
        candidate = candidate.join(part);
    }
    assert_path_in_usb_drives(&candidate, &drive.root_path, true, drives)
}

pub fn resolve_usb_rel_path(drive_root: &str, rel_path: &str) -> Result<PathBuf, String> {
    resolve_usb_rel_path_in(drive_root, rel_path, &list_usb_drives())
}

pub fn is_path_in_any_usb(target: &Path) -> bool {
    let Ok(res) = target.canonicalize() else {
        return false;
    };
    list_usb_drives().into_iter().any(|d| {
        Path::new(&d.root_path)
            .canonicalize()
            .map(|r| res == r || res.starts_with(&r))
            .unwrap_or(false)
    })
}

pub fn sanitize_usb_name(name: &str, is_folder: bool, car_safe: bool, max_len: usize) -> String {
    let raw = name.trim();
    if raw.is_empty() {
        return if is_folder { "Carpeta".into() } else { "pista".into() };
    }
    let (stem_raw, ext) = if !is_folder {
        let p = Path::new(raw);
        if let Some(e) = p.extension().and_then(|s| s.to_str()) {
            if !e.is_empty() && e.len() <= 10 {
                let s = p.file_stem().and_then(|st| st.to_str()).unwrap_or(raw);
                let clean_ext: String = e
                    .chars()
                    .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control() && !c.is_whitespace())
                    .collect();
                (s.to_string(), format!(".{clean_ext}"))
            } else {
                (raw.to_string(), String::new())
            }
        } else {
            (raw.to_string(), String::new())
        }
    } else {
        (raw.to_string(), String::new())
    };

    let mut cleaned: String = stem_raw
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();

    if car_safe {
        cleaned = cleaned
            .nfkd()
            .filter(|&c| c.is_ascii() && (c.is_ascii_alphanumeric() || " _().,&+-".contains(c)))
            .collect();
    }

    let mut collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed = collapsed.trim_matches([' ', '.']).to_string();
    if collapsed.is_empty() {
        collapsed = if is_folder { "Carpeta".into() } else { "Pista".into() };
    }
    if WINDOWS_RESERVED.contains(&collapsed.to_ascii_lowercase().as_str()) {
        collapsed.push('_');
    }
    if collapsed.chars().count() > max_len {
        collapsed = collapsed.chars().take(max_len).collect::<String>().trim_end_matches([' ', '.', '_', '-']).to_string();
        if collapsed.is_empty() {
            collapsed = if is_folder { "Carpeta".into() } else { "Pista".into() };
        }
    }
    if is_folder {
        collapsed
    } else {
        format!("{collapsed}{ext}")
    }
}

pub fn strip_track_number_prefix(stem: &str) -> String {
    let bytes = stem.trim_start();
    let digits_len = bytes.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=3).contains(&digits_len) {
        let rest = &bytes[digits_len..];
        let rest_trim = rest.trim_start();
        if let Some(first) = rest_trim.chars().next() {
            if matches!(first, '-' | '.' | '_' | ')') {
                let after = rest_trim[first.len_utf8()..].trim();
                if !after.is_empty() {
                    return after.to_string();
                }
            }
        }
    }
    stem.trim().to_string()
}

pub fn get_next_usb_track_number(dest_dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dest_dir) else {
        return 1;
    };
    let mut max_num = 0usize;
    let mut audio_cnt = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !is_audio_ext(ext) {
            continue;
        }
        audio_cnt += 1;
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let digits: String = stem.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        if (1..=3).contains(&digits.len()) {
            let after = stem.trim_start()[digits.len()..].trim_start();
            if after.starts_with(['-', '.', '_', ')']) {
                if let Ok(n) = digits.parse::<usize>() {
                    max_num = max_num.max(n);
                }
            }
        }
    }
    if max_num > 0 { max_num + 1 } else { audio_cnt + 1 }
}

pub fn is_ignored_entry(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    matches!(
        low.as_str(),
        ".exclaim_usb_tmp"
            | "system volume information"
            | "$recycle.bin"
            | ".trashes"
            | ".trash-1000"
            | ".spotlight-v100"
            | ".fseventsd"
            | "found.000"
            | "thumbs.db"
            | "desktop.ini"
    ) || low.starts_with("._")
        || low.starts_with(".exclaim_")
}

fn to_rel_posix(resolved: &Path, root_res: &Path) -> String {
    if resolved == root_res {
        return String::new();
    }
    resolved
        .strip_prefix(root_res)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

pub fn unique_target_path(dest_dir: &Path, filename: &str) -> PathBuf {
    let cand = dest_dir.join(filename);
    if !cand.exists() {
        return cand;
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
    let ext = p.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let mut i = 1usize;
    loop {
        let alt = dest_dir.join(format!("{stem} ({i}){ext}"));
        if !alt.exists() {
            return alt;
        }
        i += 1;
    }
}

fn collect_all_usb_folders(root_res: &Path) -> Vec<Value> {
    let mut out = vec![json!({ "name": "Raíz de la USB", "rel_path": "", "depth": 0 })];
    let mut queue = VecDeque::new();
    queue.push_back((root_res.to_path_buf(), 0usize));

    while let Some((cur, depth)) = queue.pop_front() {
        if out.len() >= 200 || depth >= 4 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        let mut children: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && !is_ignored_entry(&p.file_name().unwrap_or_default().to_string_lossy())
            })
            .collect();
        children.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase());
        for child in children {
            let rel = to_rel_posix(&child, root_res);
            out.push(json!({
                "name": child.file_name().unwrap_or_default().to_string_lossy(),
                "rel_path": rel,
                "depth": depth + 1,
            }));
            if out.len() >= 200 {
                break;
            }
            queue.push_back((child, depth + 1));
        }
    }
    out
}

pub fn browse_usb_directory_in(
    drive_root: &str,
    rel_path: &str,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    let root_res = Path::new(&drive.root_path).canonicalize().map_err(|e| e.to_string())?;
    let current_dir = resolve_usb_rel_path_in(&drive.root_path, rel_path, drives)?;
    if !current_dir.is_dir() {
        return Err("NOTFOUND:La carpeta seleccionada no existe en la USB.".into());
    }
    let current_rel = to_rel_posix(&current_dir, &root_res);

    let mut breadcrumbs = vec![json!({ "name": drive.label, "rel_path": "" })];
    if !current_rel.is_empty() {
        let mut acc = Vec::new();
        for part in current_rel.split('/') {
            acc.push(part);
            breadcrumbs.push(json!({ "name": part, "rel_path": acc.join("/") }));
        }
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&current_dir)
        .map_err(|e| format!("No se pudo leer la USB: {e}"))?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase());

    let mut folders = Vec::new();
    let mut files = Vec::new();
    let mut other_files_count = 0usize;
    let mut total_media_bytes = 0u64;

    for entry in entries {
        let name = entry.file_name().unwrap_or_default().to_string_lossy().to_string();
        if is_ignored_entry(&name) {
            continue;
        }
        if assert_path_in_usb_drives(&entry, &drive.root_path, false, drives).is_err() {
            continue;
        }
        if entry.is_dir() {
            let (mut audio_cnt, mut item_cnt) = (0usize, 0usize);
            if let Ok(sub) = fs::read_dir(&entry) {
                for ch in sub.flatten().map(|e| e.path()) {
                    if is_ignored_entry(&ch.file_name().unwrap_or_default().to_string_lossy()) {
                        continue;
                    }
                    if ch.is_dir() {
                        item_cnt += 1;
                    } else if ch.is_file() {
                        let ext = ch.extension().and_then(|s| s.to_str()).unwrap_or("");
                        if is_media_ext(ext) {
                            item_cnt += 1;
                            if is_audio_ext(ext) {
                                audio_cnt += 1;
                            }
                        }
                    }
                }
            }
            let res = entry.canonicalize().unwrap_or(entry);
            folders.push(json!({
                "type": "folder",
                "name": name,
                "path": clean_windows_prefix(&res),
                "rel_path": to_rel_posix(&res, &root_res),
                "audio_count": audio_cnt,
                "item_count": item_cnt,
            }));
        } else if entry.is_file() {
            let ext = entry.extension().and_then(|s| s.to_str()).unwrap_or("");
            if is_media_ext(ext) {
                let res = entry.canonicalize().unwrap_or(entry);
                let rel = to_rel_posix(&res, &root_res);
                let rel_parent = to_rel_posix(res.parent().unwrap_or(&root_res), &root_res);
                let fp = if rel_parent.is_empty() { drive.label.as_str() } else { rel_parent.as_str() };
                if let Some(mut item) = build_media_item(&res, "usb", fp, Some(&drive.label)) {
                    item["rel_path"] = json!(rel);
                    item["usb_root"] = json!(drive.root_path);
                    total_media_bytes += item.get("size").and_then(Value::as_u64).unwrap_or(0);
                    files.push(item);
                }
            } else {
                other_files_count += 1;
            }
        }
    }

    Ok(json!({
        "drive": drive,
        "current_rel": current_rel,
        "current_path": clean_windows_prefix(&current_dir),
        "breadcrumbs": breadcrumbs,
        "folders": folders,
        "files": files,
        "all_folders": collect_all_usb_folders(&root_res),
        "other_files_count": other_files_count,
        "total_media_bytes": total_media_bytes,
    }))
}

pub fn create_usb_folder_in(
    drive_root: &str,
    parent_rel: &str,
    folder_name: &str,
    car_safe: bool,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let parent_dir = resolve_usb_rel_path_in(&drive.root_path, parent_rel, drives)?;
    if !parent_dir.is_dir() {
        return Err("NOTFOUND:La carpeta padre no existe.".into());
    }
    let clean_name = sanitize_usb_name(folder_name, true, car_safe, 80);
    let target = parent_dir.join(&clean_name);
    assert_path_in_usb_drives(&target, &drive.root_path, false, drives)?;
    if target.exists() {
        return Err(format!("Ya existe '{clean_name}' en esa carpeta."));
    }
    fs::create_dir(&target).map_err(|e| e.to_string())?;
    let root_res = Path::new(&drive.root_path).canonicalize().map_err(|e| e.to_string())?;
    let res = target.canonicalize().unwrap_or(target);
    Ok(json!({
        "folder": {
            "type": "folder",
            "name": clean_name,
            "path": clean_windows_prefix(&res),
            "rel_path": to_rel_posix(&res, &root_res),
            "audio_count": 0,
            "item_count": 0,
        },
        "drive": drive,
    }))
}

pub fn rename_usb_entry_in(
    drive_root: &str,
    target_path: &str,
    new_name: &str,
    car_safe: bool,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let resolved = assert_path_in_usb_drives(Path::new(target_path), &drive.root_path, false, drives)?;
    if !resolved.exists() {
        return Err("NOTFOUND:El archivo o carpeta ya no existe en la USB.".into());
    }
    let is_folder = resolved.is_dir();
    let mut raw = new_name.trim().to_string();
    if raw.is_empty() {
        return Err("Escribe un nombre válido.".into());
    }
    if !is_folder && Path::new(&raw).extension().is_none() {
        if let Some(ext) = resolved.extension().and_then(|s| s.to_str()) {
            raw = format!("{raw}.{ext}");
        }
    }
    let clean_name = sanitize_usb_name(&raw, is_folder, car_safe, 80);
    let dest = resolved.with_file_name(&clean_name);
    assert_path_in_usb_drives(&dest, &drive.root_path, false, drives)?;
    let same_ci = dest.file_name().map(|s| s.to_string_lossy().to_ascii_lowercase())
        == resolved.file_name().map(|s| s.to_string_lossy().to_ascii_lowercase());
    if dest.exists() && !same_ci {
        return Err(format!("Ya existe '{clean_name}' en esta carpeta."));
    }
    fs::rename(&resolved, &dest).map_err(|e| e.to_string())?;
    let root_res = Path::new(&drive.root_path).canonicalize().map_err(|e| e.to_string())?;
    let dest_res = dest.canonicalize().unwrap_or(dest);
    Ok(json!({
        "renamed": true,
        "path": clean_windows_prefix(&dest_res),
        "name": clean_name,
        "rel_path": to_rel_posix(&dest_res, &root_res),
    }))
}

pub fn delete_usb_entries_in(
    drive_root: &str,
    paths: &[String],
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let mut deleted = 0usize;
    let mut errors = Vec::new();
    for raw in paths {
        let resolved = assert_path_in_usb_drives(Path::new(raw), &drive.root_path, false, drives)?;
        if !resolved.exists() {
            continue;
        }
        let res = if resolved.is_dir() {
            fs::remove_dir_all(&resolved)
        } else {
            fs::remove_file(&resolved)
        };
        match res {
            Ok(_) => deleted += 1,
            Err(e) => errors.push(format!("{}: {e}", resolved.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    Ok(json!({ "deleted_count": deleted, "errors": errors, "drive": drive }))
}

pub fn move_usb_entries_in(
    drive_root: &str,
    paths: &[String],
    dest_rel: &str,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let dest_dir = resolve_usb_rel_path_in(&drive.root_path, dest_rel, drives)?;
    if !dest_dir.is_dir() {
        return Err("NOTFOUND:La carpeta de destino no existe.".into());
    }
    let mut moved = 0usize;
    let mut errors = Vec::new();
    for raw in paths {
        let src = assert_path_in_usb_drives(Path::new(raw), &drive.root_path, false, drives)?;
        if !src.exists() {
            continue;
        }
        if src.parent() == Some(dest_dir.as_path()) {
            continue;
        }
        if src.is_dir() && (dest_dir == src || dest_dir.starts_with(&src)) {
            errors.push("No puedes mover una carpeta dentro de sí misma.".into());
            continue;
        }
        let name = src.file_name().unwrap_or_default().to_string_lossy().to_string();
        let target = unique_target_path(&dest_dir, &name);
        if fs::rename(&src, &target).is_ok() {
            moved += 1;
        } else if src.is_file() && fs::copy(&src, &target).is_ok() {
            let _ = fs::remove_file(&src);
            moved += 1;
        } else {
            errors.push(format!("No se pudo mover '{name}'."));
        }
    }
    Ok(json!({ "moved_count": moved, "errors": errors, "drive": drive }))
}

pub fn natural_track_sort_key(path: &Path) -> (u32, String) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let bytes = stem.trim_start();
    let digits_len = bytes.bytes().take_while(|b| b.is_ascii_digit()).count();
    let num = if (1..=4).contains(&digits_len) {
        bytes[..digits_len].parse::<u32>().unwrap_or(u32::MAX)
    } else {
        u32::MAX
    };
    (num, name.to_ascii_lowercase())
}

pub fn sattolo_derangement_indices(n: usize) -> Vec<usize> {
    if n < 2 {
        return (0..n).collect();
    }
    let mut perm: Vec<usize> = (0..n).collect();
    let mut state = Uuid::new_v4().as_u128() as u64 ^ (Uuid::new_v4().as_u128() >> 64) as u64;
    if state == 0 {
        state = 0x9e37_79b9_7f4a_7c15;
    }
    for i in (1..n).rev() {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let rand_val = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
        let j = (rand_val as usize) % i; // strictly < i => single-cycle derangement (0 fixed points)
        perm.swap(i, j);
    }
    perm
}

pub fn organize_usb_folder_in(
    drive_root: &str,
    target_rel: &str,
    strategy: &str,
    car_safe: bool,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let target_dir = resolve_usb_rel_path_in(&drive.root_path, target_rel, drives)?;
    if !target_dir.is_dir() {
        return Err("NOTFOUND:La carpeta seleccionada no existe.".into());
    }
    let audio_files: Vec<PathBuf> = fs::read_dir(&target_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !is_ignored_entry(&p.file_name().unwrap_or_default().to_string_lossy())
                && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
        })
        .collect();

    let mut affected = 0usize;
    match strategy {
        "renumber" => {
            if audio_files.is_empty() {
                return Ok(json!({ "affected": 0, "strategy": strategy }));
            }
            let mut items: Vec<(PathBuf, u32, String)> = audio_files
                .into_iter()
                .map(|p| {
                    let meta = probe_media_tags(&p);
                    let trk = meta
                        .track
                        .as_deref()
                        .and_then(|s| s.split('/').next())
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(u32::MAX);
                    let name_low = p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
                    (p, trk, name_low)
                })
                .collect();
            items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
            let width = if items.len() >= 100 { 3 } else { 2 };

            let mut staged = Vec::new();
            for (idx, (src, _, _)) in items.into_iter().enumerate() {
                let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
                let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
                let base = strip_track_number_prefix(stem);
                let final_name = sanitize_usb_name(
                    &format!("{:0width$} - {base}.{ext}", idx + 1, width = width),
                    false,
                    car_safe,
                    80,
                );
                let tmp = target_dir.join(format!(".exclaim_renum_{}.{ext}", Uuid::new_v4().simple()));
                if fs::rename(&src, &tmp).is_ok() {
                    staged.push((tmp, final_name));
                }
            }
            for (tmp, final_name) in staged {
                let dst = unique_target_path(&target_dir, &final_name);
                if fs::rename(&tmp, &dst).is_ok() {
                    affected += 1;
                }
            }
            Ok(json!({ "affected": affected, "strategy": strategy }))
        }
        "by_artist" | "by_artist_album" => {
            for src in audio_files {
                let meta = probe_media_tags(&src);
                let artist = sanitize_usb_name(
                    meta.artist.as_deref().unwrap_or("Artista Desconocido"),
                    true,
                    car_safe,
                    80,
                );
                let mut sub = target_dir.join(artist);
                if strategy == "by_artist_album" {
                    let album = sanitize_usb_name(
                        meta.album.as_deref().unwrap_or("Sin Album"),
                        true,
                        car_safe,
                        80,
                    );
                    sub = sub.join(album);
                }
                fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
                let fname = src.file_name().unwrap_or_default().to_string_lossy().to_string();
                let dst = unique_target_path(&sub, &fname);
                if fs::rename(&src, &dst).is_ok() {
                    affected += 1;
                }
            }
            Ok(json!({ "affected": affected, "strategy": strategy }))
        }
        "shuffle_derangement" => {
            if audio_files.len() < 2 {
                return Ok(json!({
                    "affected": 0,
                    "strategy": strategy,
                    "algorithm": "sattolo_derangement",
                    "fixed_points": 0,
                    "errors": [],
                    "message": "Se necesitan al menos 2 canciones en esta carpeta para aleatorizar sin repetir posiciones.",
                }));
            }
            let mut sorted_files = audio_files;
            sorted_files.sort_by_key(|p| natural_track_sort_key(p));

            let perm = sattolo_derangement_indices(sorted_files.len());
            let ordered: Vec<PathBuf> = perm.iter().map(|&idx| sorted_files[idx].clone()).collect();
            let width = if ordered.len() >= 100 { 3 } else { 2 };

            let stage_dir = target_dir.join(format!(".exclaim_shuf_{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&stage_dir).map_err(|e| e.to_string())?;

            let mut staged: Vec<(PathBuf, PathBuf, String)> = Vec::with_capacity(ordered.len());
            let mut errors: Vec<String> = Vec::new();
            for (idx, src) in ordered.into_iter().enumerate() {
                let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
                let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
                let base = strip_track_number_prefix(stem);
                let final_name = sanitize_usb_name(
                    &format!("{:0width$} - {base}.{ext}", idx + 1, width = width),
                    false,
                    car_safe,
                    80,
                );
                let tmp = stage_dir.join(format!("slot_{idx}.{ext}"));
                match fs::rename(&src, &tmp) {
                    Ok(_) => staged.push((src, tmp, final_name)),
                    Err(e) => errors.push(format!(
                        "No se pudo preparar '{}': {e}",
                        src.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
            }
            for (orig_src, tmp, final_name) in staged {
                let dst = unique_target_path(&target_dir, &final_name);
                match fs::rename(&tmp, &dst) {
                    Ok(_) => affected += 1,
                    Err(e) => {
                        let _ = fs::rename(&tmp, &orig_src);
                        errors.push(format!("No se pudo restaurar destino '{final_name}': {e}"));
                    }
                }
            }
            if let Ok(mut rd) = fs::read_dir(&stage_dir) {
                if rd.next().is_none() {
                    let _ = fs::remove_dir(&stage_dir);
                }
            }

            Ok(json!({
                "affected": affected,
                "strategy": strategy,
                "algorithm": "sattolo_derangement",
                "fixed_points": 0,
                "errors": errors,
                "message": format!("Se aleatorizaron {affected} canciones con algoritmo Sattolo (ninguna conservó su posición anterior)."),
            }))
        }
        "fat32_clean" => {
            for src in audio_files {
                let cur_name = src.file_name().unwrap_or_default().to_string_lossy().to_string();
                let clean = sanitize_usb_name(&cur_name, false, true, 80);
                if clean != cur_name {
                    let dst = unique_target_path(&target_dir, &clean);
                    if fs::rename(&src, &dst).is_ok() {
                        affected += 1;
                    }
                }
            }
            Ok(json!({ "affected": affected, "strategy": strategy }))
        }
        _ => Err("Estrategia de organización no reconocida.".into()),
    }
}

pub fn copy_library_tracks_to_usb_in(
    drive_root: &str,
    dest_rel: &str,
    source_paths: &[String],
    car_safe: bool,
    renumber: bool,
    drives: &[UsbDriveInfo],
) -> Result<Value, String> {
    let drive = resolve_usb_drive_in(drive_root, drives)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let dest_dir = resolve_usb_rel_path_in(&drive.root_path, dest_rel, drives)?;
    if !dest_dir.is_dir() {
        return Err("NOTFOUND:La carpeta de destino no existe.".into());
    }

    let mut valid_sources = Vec::new();
    let mut total_bytes = 0u64;
    for raw in source_paths {
        let p = Path::new(raw);
        if !is_allowed_media_path(p) {
            return Err("PERMISSION:Ruta de biblioteca no permitida.".into());
        }
        let res = p.canonicalize().map_err(|_| "NOTFOUND:El archivo ya no existe.".to_string())?;
        total_bytes += fs::metadata(&res).map(|m| m.len()).unwrap_or(0);
        valid_sources.push(res);
    }
    if total_bytes + (4 * 1024 * 1024) > drive.free_bytes {
        return Err("No hay suficiente espacio libre en la USB.".into());
    }

    let next_num = if renumber { get_next_usb_track_number(&dest_dir) } else { 0 };
    let width = if next_num + valid_sources.len() >= 100 { 3 } else { 2 };
    let mut copied = Vec::new();

    for (idx, src) in valid_sources.iter().enumerate() {
        let orig_name = src.file_name().unwrap_or_default().to_string_lossy().to_string();
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
        let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
        let cand_name = if renumber {
            let base = strip_track_number_prefix(stem);
            format!("{:0width$} - {base}.{ext}", next_num + idx, width = width)
        } else {
            orig_name
        };
        let clean = sanitize_usb_name(&cand_name, false, car_safe, 80);
        let dst = unique_target_path(&dest_dir, &clean);
        fs::copy(src, &dst).map_err(|e| e.to_string())?;
        copied.push(clean_windows_prefix(&dst));
    }

    Ok(json!({
        "copied_count": copied.len(),
        "copied_paths": copied,
        "drive": drive,
    }))
}

pub fn apply_usb_metadata_sync(
    drive_root: &str,
    target_path: &str,
    update: MetadataUpdate,
) -> Result<Value, String> {
    let drive = resolve_usb_drive(drive_root)?;
    if !drive.writable {
        return Err("PERMISSION:La unidad USB está protegida contra escritura.".into());
    }
    let resolved = assert_path_in_usb(Path::new(target_path), &drive.root_path, false)?;
    apply_audio_metadata_sync(&resolved, update)?;

    let root_res = Path::new(&drive.root_path).canonicalize().map_err(|e| e.to_string())?;
    let rel = to_rel_posix(&resolved, &root_res);
    let rel_parent = to_rel_posix(resolved.parent().unwrap_or(&root_res), &root_res);
    let fp = if rel_parent.is_empty() { drive.label.as_str() } else { rel_parent.as_str() };
    let mut item = build_media_item(&resolved, "usb", fp, Some(&drive.label))
        .ok_or_else(|| "No se pudo releer el archivo USB.".to_string())?;
    item["has_cover"] = json!(probe_media_tags(&resolved).has_cover);
    item["rel_path"] = json!(rel);
    item["usb_root"] = json!(drive.root_path);
    Ok(item)
}

pub fn get_usb_cover(drive_root: &str, target_path: &str) -> Result<Option<(Vec<u8>, String)>, String> {
    let drive = resolve_usb_drive(drive_root)?;
    let resolved = assert_path_in_usb(Path::new(target_path), &drive.root_path, false)?;
    Ok(extract_embedded_cover_only(&resolved))
}

pub fn get_usb_stream_file(drive_root: &str, target_path: &str) -> Result<PathBuf, String> {
    let drive = resolve_usb_drive(drive_root)?;
    let resolved = assert_path_in_usb(Path::new(target_path), &drive.root_path, false)?;
    let ext = resolved.extension().and_then(|s| s.to_str()).unwrap_or("");
    if !resolved.is_file() || !is_media_ext(ext) {
        return Err("NOTFOUND:El archivo multimedia no existe en la USB.".into());
    }
    Ok(resolved)
}

pub fn eject_usb_drive(drive_root: &str) -> Result<Value, String> {
    let drive = resolve_usb_drive(drive_root)?;
    #[cfg(windows)]
    {
        let letter = drive.device.trim_end_matches(['\\', '/']);
        if letter.len() != 2 {
            return Err("No se pudo determinar la letra de la unidad USB.".into());
        }
        let ps = format!(
            "$shell = New-Object -ComObject Shell.Application; \
             $item = $shell.Namespace(17).ParseName('{letter}'); \
             if ($null -eq $item) {{ throw 'Unidad no encontrada' }}; \
             $item.InvokeVerb('Eject'); Start-Sleep -Milliseconds 900"
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
        hide_console_if_windows(&mut cmd);
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("Windows no pudo expulsar {letter} porque algún archivo sigue en uso."));
        }
        return Ok(json!({
            "ejected": true,
            "message": format!("Solicitud de expulsión enviada para {}. Ya puedes desconectarla con seguridad.", drive.display_name),
        }));
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("sync").status();
        let dev = &drive.device;
        let ok = if dev.starts_with("/dev/") {
            Command::new("udisksctl")
                .args(["unmount", "-b", dev])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            false
        };
        let unmounted = ok
            || Command::new("umount")
                .arg(&drive.root_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        if !unmounted {
            return Err("No se pudo desmontar la USB; verifica que ningún programa la esté usando.".into());
        }
        return Ok(json!({
            "ejected": true,
            "message": format!("{} desmontada con seguridad.", drive.display_name),
        }));
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    {
        let _ = drive;
        Err("Expulsión USB no disponible en esta plataforma.".into())
    }
}
