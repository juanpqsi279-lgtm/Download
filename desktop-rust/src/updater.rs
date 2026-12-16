use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use url::Url;

use crate::config::{is_packaged_app, user_data_dir, APP_VERSION};

pub const GITHUB_REPO: &str = "juanpqsi279-lgtm/Download";

const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
];

fn app_user_agent() -> String {
    format!("ExclaimDownload/{APP_VERSION}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Semver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

pub fn parse_semver(raw: &str) -> Option<Semver> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, prerelease) = match trimmed.split_once('-') {
        Some((c, pre)) => (c, Some(pre.trim().to_string()).filter(|s| !s.is_empty())),
        None => (trimmed, None),
    };
    let core = core.split('+').next().unwrap_or(core);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(Semver {
        major,
        minor,
        patch,
        prerelease,
    })
}

pub fn compare_semver(left: &str, right: &str) -> Ordering {
    match (parse_semver(left), parse_semver(right)) {
        (Some(a), Some(b)) => {
            let core_cmp = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
            if core_cmp != Ordering::Equal {
                return core_cmp;
            }
            match (&a.prerelease, &b.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(pa), Some(pb)) => pa.cmp(pb),
            }
        }
        _ => left.trim().cmp(right.trim()),
    }
}

pub fn is_allowed_github_url(raw_url: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw_url.trim())
        .map_err(|e| format!("URL de actualización inválida: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Solo se permiten URLs HTTPS para actualizaciones.".to_string());
    }
    let host = parsed
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .ok_or_else(|| "La URL de actualización no contiene host.".to_string())?;
    let allowed = ALLOWED_GITHUB_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    if !allowed {
        return Err(format!("Host de descarga no permitido: {host}"));
    }
    Ok(parsed)
}

pub fn probe_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(".write-probe-{}", std::process::id()));
    match fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn is_portable_windows_install() -> bool {
    if cfg!(not(target_os = "windows")) || !is_packaged_app() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(exe_dir) = exe.parent() else {
        return false;
    };
    !exe_dir.join("unins000.exe").is_file()
}

pub fn can_self_update_now() -> bool {
    if !is_packaged_app() {
        return false;
    }
    if cfg!(target_os = "windows") {
        return true;
    }
    if cfg!(target_os = "linux") {
        if let Some(appimage_path) = std::env::var_os("APPIMAGE") {
            let p = PathBuf::from(appimage_path);
            return p.parent().map(probe_dir_writable).unwrap_or(false);
        }
        return std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(probe_dir_writable))
            .unwrap_or(false);
    }
    false
}

pub fn pick_release_asset<'a>(
    assets: &'a [Value],
    target_os: &str,
    target_arch: &str,
    is_portable: bool,
    has_appimage: bool,
) -> Option<&'a Value> {
    let name_of = |a: &Value| {
        a.get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };

    if target_os == "windows" {
        if is_portable {
            if let Some(a) = assets.iter().find(|a| {
                let n = name_of(a);
                n.contains("portable") && n.ends_with(".zip")
            }) {
                return Some(a);
            }
        }
        if let Some(a) = assets.iter().find(|a| {
            let n = name_of(a);
            n.ends_with(".exe") && (n.contains("setup") || n.contains("download"))
        }) {
            return Some(a);
        }
        return assets.iter().find(|a| {
            let n = name_of(a);
            n.ends_with(".zip") && n.contains("download")
        });
    }

    if target_os == "linux" {
        let arch_tokens: &[&str] = match target_arch {
            "aarch64" => &["aarch64", "arm64"],
            _ => &["x86_64", "amd64"],
        };
        let matches_arch = |n: &str| arch_tokens.iter().any(|t| n.contains(t));

        if has_appimage {
            if let Some(a) = assets.iter().find(|a| {
                let n = name_of(a);
                n.ends_with(".appimage") && matches_arch(&n)
            }) {
                return Some(a);
            }
            if let Some(a) = assets
                .iter()
                .find(|a| name_of(a).ends_with(".appimage"))
            {
                return Some(a);
            }
        }

        let writable_portable = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(probe_dir_writable))
            .unwrap_or(false)
            && !has_appimage;

        if writable_portable {
            if let Some(a) = assets.iter().find(|a| {
                let n = name_of(a);
                n.ends_with(".tar.gz") && n.contains("linux") && matches_arch(&n)
            }) {
                return Some(a);
            }
        }

        if let Some(a) = assets.iter().find(|a| {
            let n = name_of(a);
            n.ends_with(".appimage") && matches_arch(&n)
        }) {
            return Some(a);
        }
        if let Some(a) = assets.iter().find(|a| {
            let n = name_of(a);
            n.ends_with(".deb") && matches_arch(&n)
        }) {
            return Some(a);
        }
        return assets.iter().find(|a| {
            let n = name_of(a);
            n.ends_with(".tar.gz") && n.contains("linux")
        });
    }

    None
}

fn http_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(app_user_agent())
        .build()
        .map_err(|e| format!("No se pudo inicializar el cliente HTTP: {e}"))
}

fn check_error_json(err: String, can_update: bool, packaged: bool, releases_url: &str) -> Value {
    json!({
        "ok": false,
        "current_version": APP_VERSION,
        "latest_version": APP_VERSION,
        "update_available": false,
        "message": &err,
        "release_url": releases_url,
        "html_url": releases_url,
        "can_self_update": can_update,
        "packaged": packaged,
        "error": err,
    })
}

pub async fn check_app_update() -> Value {
    let packaged = is_packaged_app();
    let can_update = can_self_update_now();
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let releases_fallback = format!("https://github.com/{GITHUB_REPO}/releases");

    let client = match http_client(15) {
        Ok(c) => c,
        Err(err) => return check_error_json(err, can_update, packaged, &releases_fallback),
    };

    let resp = match client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            return check_error_json(
                format!("No se pudo consultar GitHub Releases: {err}"),
                can_update,
                packaged,
                &releases_fallback,
            );
        }
    };

    if !resp.status().is_success() {
        return check_error_json(
            format!("GitHub Releases respondió con estado {}", resp.status()),
            can_update,
            packaged,
            &releases_fallback,
        );
    }

    let payload: Value = match resp.json().await {
        Ok(v) => v,
        Err(err) => {
            return check_error_json(
                format!("Respuesta inválida de GitHub Releases: {err}"),
                can_update,
                packaged,
                &releases_fallback,
            );
        }
    };

    let tag_name = payload
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let latest_version = tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let assets = payload
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let is_portable = is_portable_windows_install();
    let has_appimage = std::env::var_os("APPIMAGE").is_some();
    let selected = pick_release_asset(
        &assets,
        std::env::consts::OS,
        std::env::consts::ARCH,
        is_portable,
        has_appimage,
    );

    let asset_name = selected
        .and_then(|a| a.get("name").and_then(|v| v.as_str()))
        .map(str::to_string);
    let asset_url = selected
        .and_then(|a| a.get("browser_download_url").and_then(|v| v.as_str()))
        .filter(|u| is_allowed_github_url(u).is_ok())
        .map(str::to_string);
    let asset_size = selected
        .and_then(|a| a.get("size").and_then(|v| v.as_u64()))
        .unwrap_or(0);

    let update_available =
        !latest_version.is_empty() && compare_semver(&latest_version, APP_VERSION) == Ordering::Greater;
    let release_url = payload
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(releases_fallback);
    let message = if update_available {
        format!("Nueva versión v{latest_version} disponible.")
    } else {
        format!("Ya tienes la última versión (v{APP_VERSION}).")
    };

    json!({
        "ok": true,
        "current_version": APP_VERSION,
        "latest_version": if latest_version.is_empty() { APP_VERSION.to_string() } else { latest_version },
        "tag_name": tag_name,
        "release_name": payload.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        "release_notes": payload.get("body").and_then(|v| v.as_str()).unwrap_or(""),
        "published_at": payload.get("published_at").and_then(|v| v.as_str()).unwrap_or(""),
        "release_url": release_url,
        "html_url": release_url,
        "message": message,
        "update_available": update_available,
        "asset_name": asset_name,
        "asset_url": asset_url,
        "asset_size": asset_size,
        "can_self_update": can_update,
        "packaged": packaged,
        "portable": is_portable,
    })
}

async fn download_url_to_file(url: &Url, dest: &Path, min_bytes: u64) -> Result<u64, String> {
    let client = http_client(300)?;
    let mut resp = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| format!("Error descargando archivo: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "La descarga falló con código HTTP {}",
            resp.status()
        ));
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("No se pudo crear carpeta temporal de actualización: {e}"))?;
    }
    let tmp_path = dest.with_extension("part");
    let mut file = File::create(&tmp_path)
        .map_err(|e| format!("No se pudo crear archivo de actualización: {e}"))?;

    let mut total: u64 = 0;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Error leyendo flujo de descarga: {e}"))?
    {
        file.write_all(&chunk)
            .map_err(|e| format!("Error escribiendo archivo descargado: {e}"))?;
        total += chunk.len() as u64;
    }
    file.flush()
        .map_err(|e| format!("Error finalizando archivo descargado: {e}"))?;
    drop(file);

    if total < min_bytes {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "El archivo descargado parece incompleto ({total} bytes)."
        ));
    }

    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp_path, dest)
        .map_err(|e| format!("No se pudo mover la descarga al destino final: {e}"))?;
    Ok(total)
}

pub async fn update_ytdlp_engine() -> Result<Value, String> {
    let (file_name, url_str) = if cfg!(target_os = "windows") {
        (
            "yt-dlp.exe",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
        )
    } else if cfg!(target_arch = "aarch64") {
        (
            "yt-dlp",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux_aarch64",
        )
    } else {
        (
            "yt-dlp",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux",
        )
    };

    let url = is_allowed_github_url(url_str)?;
    let bin_dir = user_data_dir().join("bin");
    let dest = bin_dir.join(file_name);
    let bytes = download_url_to_file(&url, &dest, 1_000_000).await?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(&dest, perms)
            .map_err(|e| format!("No se pudo asignar permiso ejecutable a yt-dlp: {e}"))?;
    }

    let version_out = Command::new(&dest)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        });

    let ver_label = version_out.as_deref().unwrap_or("última versión");
    Ok(json!({
        "ok": true,
        "restart_required": false,
        "version": version_out,
        "path": dest.to_string_lossy(),
        "bytes": bytes,
        "message": format!("Motor yt-dlp actualizado a {ver_label}. Ya está activo sin necesidad de reiniciar."),
    }))
}

pub async fn download_and_apply_app_update(
    asset_url: &str,
    asset_name: Option<&str>,
) -> Result<Value, String> {
    if !can_self_update_now() {
        return Err(
            "Esta instalación no admite auto-actualización directa. Descarga la nueva versión desde GitHub Releases."
                .to_string(),
        );
    }

    let url = is_allowed_github_url(asset_url)?;
    let fallback_name = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|s| !s.is_empty())
        .unwrap_or("update.bin");
    let chosen_name = asset_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);
    let safe_name: String = chosen_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();

    let updates_dir = user_data_dir().join("updates");
    let dest = updates_dir.join(&safe_name);
    download_url_to_file(&url, &dest, 512_000).await?;

    let lower = safe_name.to_ascii_lowercase();

    #[cfg(target_os = "windows")]
    {
        if lower.ends_with(".exe") {
            let header = fs::read(&dest)
                .ok()
                .and_then(|b| b.get(0..2).map(|s| s.to_vec()))
                .unwrap_or_default();
            if header.as_slice() != b"MZ" {
                let _ = fs::remove_file(&dest);
                return Err("El instalador descargado no es un ejecutable PE válido.".to_string());
            }
            Command::new(&dest)
                .args([
                    "/SILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CLOSEAPPLICATIONS",
                    "/RESTARTAPPLICATIONS",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("No se pudo lanzar el instalador: {e}"))?;

            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(650)).await;
                std::process::exit(0);
            });

            return Ok(json!({
                "ok": true,
                "started": true,
                "message": "Instalador descargado. Cerrando la app para aplicar la actualización...",
            }));
        }

        if lower.ends_with(".zip") {
            let exe = std::env::current_exe()
                .map_err(|e| format!("No se pudo localizar el ejecutable actual: {e}"))?;
            let app_dir = exe
                .parent()
                .ok_or_else(|| "No se pudo resolver la carpeta de la app.".to_string())?
                .to_path_buf();
            let extract_dir = updates_dir.join("portable_extract");
            if extract_dir.exists() {
                let _ = fs::remove_dir_all(&extract_dir);
            }
            fs::create_dir_all(&extract_dir)
                .map_err(|e| format!("No se pudo crear carpeta de extracción: {e}"))?;

            let status = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    &format!(
                        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                        dest.to_string_lossy().replace('\'', "''"),
                        extract_dir.to_string_lossy().replace('\'', "''")
                    ),
                ])
                .status()
                .map_err(|e| format!("No se pudo extraer el paquete portable: {e}"))?;
            if !status.success() {
                return Err("No se pudo descomprimir el paquete portable.".to_string());
            }

            let source_root = if extract_dir.join("!Download").is_dir() {
                extract_dir.join("!Download")
            } else {
                extract_dir.clone()
            };
            let exe_name = exe
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "!Download.exe".to_string());
            if !source_root.join(&exe_name).is_file() {
                return Err("El ZIP portable no contiene el ejecutable esperado.".to_string());
            }

            let script_path = updates_dir.join("apply_portable_update.cmd");
            let script = format!(
                "@echo off\r\n\
                 timeout /t 2 /nobreak >nul\r\n\
                 robocopy \"{src}\" \"{dst}\" /E /R:5 /W:1 >nul\r\n\
                 start \"\" \"{dst}\\{exe_name}\"\r\n\
                 rmdir /s /q \"{extract}\" >nul 2>&1\r\n\
                 del \"%~f0\" >nul 2>&1\r\n",
                src = source_root.to_string_lossy(),
                dst = app_dir.to_string_lossy(),
                exe_name = exe_name,
                extract = extract_dir.to_string_lossy()
            );
            fs::write(&script_path, script)
                .map_err(|e| format!("No se pudo escribir script de actualización portable: {e}"))?;

            Command::new("cmd")
                .args(["/C", &script_path.to_string_lossy()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("No se pudo lanzar el actualizador portable: {e}"))?;

            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(650)).await;
                std::process::exit(0);
            });

            return Ok(json!({
                "ok": true,
                "started": true,
                "message": "Paquete portable listo. Reiniciando !Download...",
            }));
        }
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;

        if lower.ends_with(".appimage") {
            let target_appimage = std::env::var_os("APPIMAGE")
                .map(PathBuf::from)
                .ok_or_else(|| "Variable APPIMAGE no definida para auto-actualización.".to_string())?;
            let header = fs::read(&dest)
                .ok()
                .and_then(|b| b.get(0..4).map(|s| s.to_vec()))
                .unwrap_or_default();
            if header.as_slice() != b"\x7fELF" {
                let _ = fs::remove_file(&dest);
                return Err("El archivo AppImage descargado no es un binario ELF válido.".to_string());
            }
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("No se pudieron asignar permisos al AppImage: {e}"))?;

            let staged = target_appimage.with_extension("AppImage.new");
            fs::copy(&dest, &staged)
                .map_err(|e| format!("No se pudo copiar el nuevo AppImage: {e}"))?;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("No se pudieron asignar permisos al nuevo AppImage: {e}"))?;
            fs::rename(&staged, &target_appimage)
                .map_err(|e| format!("No se pudo reemplazar el AppImage actual: {e}"))?;

            Command::new(&target_appimage)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("No se pudo relanzar el AppImage actualizado: {e}"))?;

            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(650)).await;
                std::process::exit(0);
            });

            return Ok(json!({
                "ok": true,
                "started": true,
                "message": "AppImage actualizado. Reiniciando !Download...",
            }));
        }

        if lower.ends_with(".tar.gz") {
            let exe = std::env::current_exe()
                .map_err(|e| format!("No se pudo localizar el binario actual: {e}"))?;
            let app_dir = exe
                .parent()
                .ok_or_else(|| "No se pudo resolver la carpeta instalada.".to_string())?
                .to_path_buf();
            let status = Command::new("tar")
                .args([
                    "-xzf",
                    &dest.to_string_lossy(),
                    "-C",
                    &app_dir.to_string_lossy(),
                    "--strip-components=1",
                ])
                .status()
                .map_err(|e| format!("No se pudo extraer tar.gz: {e}"))?;
            if !status.success() {
                return Err("Falló la extracción del paquete .tar.gz.".to_string());
            }
            Command::new(&exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("No se pudo relanzar la app actualizada: {e}"))?;

            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(650)).await;
                std::process::exit(0);
            });

            return Ok(json!({
                "ok": true,
                "started": true,
                "message": "Actualización portable instalada. Reiniciando !Download...",
            }));
        }
    }

    Err(format!(
        "Formato de actualización no compatible para instalación automática: {safe_name}"
    ))
}
