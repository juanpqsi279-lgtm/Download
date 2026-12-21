use axum::body::{Body, Bytes};
use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::fs;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::broadcast;
use tokio_stream::wrappers::ReceiverStream;
use tower_http::services::ServeDir;

use crate::config::{
    cookies_status_summary, get_download_dir, get_runtime_status, hide_tokio_console_if_windows,
    is_cookie_extraction_error, managed_cookies_file, normalize_cookie_browser, open_path_in_os,
    resolve_binary, resolve_ytdlp_cookie_args, reveal_in_file_manager, save_settings, static_dir,
    SettingsPatch, APP_NAME, APP_VERSION,
};
use crate::jobs::{
    ConvertAudioRequest, DownloadRequest, JobManager, UsbYtmReplaceRequest, UsbYtmScanRequest,
};
use crate::library::{
    add_scan_folder, build_media_item, create_playlist, delete_playlist, extract_library_cover,
    get_track_lyrics, get_video_subtitles, guess_media_mime, is_allowed_media_path,
    list_extra_folders, list_playlists, register_external_paths, remove_scan_folder,
    save_track_lyrics, save_uploaded_media, scan_library, update_playlist,
};
use crate::media::{extract_media_info, validate_url, AnalyzeRequest};
use crate::metadata::{
    apply_audio_metadata_sync, lookup_lyrics_online, lookup_metadata_online, resolve_cover_input,
    MetadataUpdate,
};
use crate::usb::{
    apply_usb_metadata_sync, browse_usb_directory_in, copy_library_tracks_to_usb_in,
    create_usb_folder_in, delete_usb_entries_in, eject_usb_drive, get_usb_cover,
    get_usb_stream_file, is_path_in_any_usb, list_usb_drives, move_usb_entries_in,
    organize_usb_folder_in, rename_usb_entry_in,
};

#[derive(Clone)]
pub struct AppState {
    pub jobs: JobManager,
}

const TAURI_PYWEBVIEW_SHIM: &str = r#"<script>
(function(){
  if (!window.pywebview) {
    var inv = function(cmd, args) {
      var core = window.__TAURI__ && window.__TAURI__.core;
      if (!core || typeof core.invoke !== 'function') return Promise.resolve(null);
      return core.invoke(cmd, args || {});
    };
    window.pywebview = {
      api: {
        select_download_folder: function() { return inv('select_download_folder'); },
        select_media_files: function() { return inv('select_media_files'); },
        select_cookies_file: function() { return inv('select_cookies_file'); },
        open_external_url: function(url) { return inv('open_external_url', { url: url }); },
        set_window_theme: function(theme) { return inv('set_window_theme', { theme: theme }); },
        restart_app: function() { return inv('restart_app'); }
      }
    };
  }
})();
</script>"#;

pub fn build_router(state: AppState) -> Router {
    let sdir = static_dir();
    Router::new()
        .route("/", get(index_handler))
        .route("/api/health", get(health_handler))
        .route("/api/app-info", get(app_info_handler))
        .route("/api/settings", post(settings_handler))
        .route("/api/settings/cookies/upload", post(cookies_upload_handler))
        .route("/api/settings/cookies/clear", post(cookies_clear_handler))
        .route("/api/settings/cookies/test", post(cookies_test_handler))
        .route("/api/updates/check", get(check_updates_handler))
        .route("/api/updates/engine", post(update_engine_handler))
        .route("/api/updates/app", post(install_app_update_handler))
        .route("/api/system/open-folder", post(open_folder_handler))
        .route("/api/system/open-file", post(open_file_handler))
        .route("/api/info", post(analyze_handler))
        .route("/api/thumbnail", get(thumbnail_handler))
        .route("/api/downloads", post(create_download_handler).get(list_downloads_handler))
        .route("/api/downloads/{job_id}", get(get_download_handler))
        .route("/api/downloads/{job_id}/events", get(stream_events_handler))
        .route("/api/downloads/{job_id}/cancel", post(cancel_download_handler))
        .route("/api/library/files", get(library_files_handler))
        .route("/api/library/folders", post(library_add_folder_handler).delete(library_remove_folder_handler))
        .route("/api/library/register", post(library_register_handler))
        .route("/api/library/upload", post(library_upload_handler))
        .route("/api/library/stream", get(library_stream_handler))
        .route("/api/library/cover", get(library_cover_handler))
        .route("/api/library/metadata/auto", post(metadata_auto_handler))
        .route("/api/library/metadata/apply", post(metadata_apply_handler))
        .route("/api/library/playlists", get(playlists_list_handler).post(playlists_create_handler))
        .route("/api/library/playlists/{playlist_id}", axum::routing::put(playlists_update_handler).delete(playlists_delete_handler))
        .route("/api/library/lyrics", get(lyrics_get_handler).post(lyrics_save_handler))
        .route("/api/library/lyrics/auto", post(lyrics_auto_handler))
        .route("/api/library/subtitles", get(subtitles_get_handler))
        .route("/api/usb/drives", get(usb_drives_handler))
        .route("/api/usb/browse", get(usb_browse_handler))
        .route("/api/usb/mkdir", post(usb_mkdir_handler))
        .route("/api/usb/rename", post(usb_rename_handler))
        .route("/api/usb/delete", post(usb_delete_handler))
        .route("/api/usb/move", post(usb_move_handler))
        .route("/api/usb/organize", post(usb_organize_handler))
        .route("/api/usb/convert", post(usb_convert_handler))
        .route("/api/usb/ytmusic-scan", post(usb_ytm_scan_start_handler))
        .route("/api/usb/ytmusic-scan/{scan_id}", get(usb_ytm_scan_status_handler))
        .route("/api/usb/ytmusic-scan/{scan_id}/cancel", post(usb_ytm_scan_cancel_handler))
        .route("/api/usb/ytmusic-replace", post(usb_ytm_replace_handler))
        .route("/api/library/convert", post(library_convert_handler))
        .route("/api/usb/copy-from-library", post(usb_copy_library_handler))
        .route("/api/usb/metadata/apply", post(usb_metadata_apply_handler))
        .route("/api/usb/cover", get(usb_cover_handler))
        .route("/api/usb/stream", get(usb_stream_handler))
        .route("/api/usb/eject", post(usb_eject_handler))
        .nest_service("/static", ServeDir::new(sdir))
        .with_state(state)
}

fn err_response(msg: String) -> Response {
    let (status, detail) = if let Some(rest) = msg.strip_prefix("PERMISSION:") {
        (StatusCode::FORBIDDEN, rest.to_string())
    } else if let Some(rest) = msg.strip_prefix("NOTFOUND:") {
        (StatusCode::NOT_FOUND, rest.to_string())
    } else {
        (StatusCode::BAD_REQUEST, msg)
    };
    (status, Json(json!({ "detail": detail }))).into_response()
}

async fn index_handler() -> Response {
    let idx = static_dir().join("index.html");
    match fs::read_to_string(&idx) {
        Ok(html) => {
            let injected = if html.contains("</head>") {
                html.replacen("</head>", &format!("{TAURI_PYWEBVIEW_SHIM}\n</head>"), 1)
            } else {
                format!("{TAURI_PYWEBVIEW_SHIM}{html}")
            };
            Html(injected).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "index.html not found").into_response(),
    }
}

async fn health_handler() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "app": APP_NAME,
        "version": APP_VERSION,
        "engine": "rust-native-lofty",
    }))
}

async fn app_info_handler() -> Json<Value> {
    let info = tokio::task::spawn_blocking(get_runtime_status)
        .await
        .unwrap_or_else(|_| json!({ "name": APP_NAME, "version": APP_VERSION }));
    Json(info)
}

#[derive(Deserialize)]
struct SettingsPayload {
    download_dir: Option<String>,
    theme: Option<String>,
    cookies_browser: Option<String>,
    cookies_file: Option<String>,
    prefer_ytmusic_audio: Option<bool>,
}

async fn settings_handler(Json(req): Json<SettingsPayload>) -> Response {
    if let Some(dir) = &req.download_dir {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            return err_response("La carpeta de descarga no puede estar vacía.".into());
        }
        if let Err(e) = fs::create_dir_all(trimmed) {
            return err_response(format!("No se pudo usar esa carpeta: {e}"));
        }
    }
    let normalized_browser = if let Some(br) = &req.cookies_browser {
        match normalize_cookie_browser(br) {
            Ok(clean) => Some(clean),
            Err(e) => return err_response(e),
        }
    } else {
        None
    };
    if let Some(cf) = &req.cookies_file {
        let trimmed = cf.trim();
        if !trimmed.is_empty() && !Path::new(trimmed).is_file() {
            return err_response("El archivo cookies.txt indicado no existe.".into());
        }
    }
    let updated = save_settings(SettingsPatch {
        download_dir: req.download_dir,
        theme: req.theme,
        cookies_browser: normalized_browser,
        cookies_file: req.cookies_file,
        prefer_ytmusic_audio: req.prefer_ytmusic_audio,
    });
    let cs = cookies_status_summary();
    Json(json!({
        "settings": updated,
        "download_dir": get_download_dir().to_string_lossy(),
        "cookies_status": cs,
    }))
    .into_response()
}

async fn cookies_upload_handler(headers: HeaderMap, body: Bytes) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let text_content = if content_type.contains("multipart/form-data") {
        let req = axum::http::Request::builder()
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body))
            .ok();
        let Some(req) = req else {
            return err_response("Solicitud multipart inválida.".into());
        };
        let Ok(mut mp) = <Multipart as axum::extract::FromRequest<()>>::from_request(req, &()).await else {
            return err_response("No se pudo leer el archivo cookies.txt subido.".into());
        };
        let mut captured: Option<String> = None;
        while let Ok(Some(field)) = mp.next_field().await {
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    captured = Some(String::from_utf8_lossy(&bytes).into_owned());
                    break;
                }
            }
        }
        match captured {
            Some(s) => s,
            None => return err_response("No se recibió ningún archivo cookies.txt.".into()),
        }
    } else {
        let Ok(val) = serde_json::from_slice::<Value>(&body) else {
            return err_response("Formato inválido al subir cookies.txt.".into());
        };
        val.get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };

    if text_content.trim().is_empty() {
        return err_response("El archivo cookies.txt está vacío.".into());
    }
    let dest = managed_cookies_file();
    if let Some(parent) = dest.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return err_response(format!("No se pudo preparar carpeta de datos: {e}"));
        }
    }
    if let Err(e) = fs::write(&dest, text_content.as_bytes()) {
        return err_response(format!("No se pudo guardar cookies.txt: {e}"));
    }
    let dest_str = dest.to_string_lossy().to_string();
    let updated = save_settings(SettingsPatch {
        cookies_file: Some(dest_str.clone()),
        ..Default::default()
    });
    Json(json!({
        "ok": true,
        "path": dest_str,
        "settings": updated,
        "cookies_status": cookies_status_summary(),
        "message": "Archivo cookies.txt guardado correctamente.",
    }))
    .into_response()
}

#[derive(Deserialize, Default)]
struct CookiesClearReq {
    #[serde(default)]
    clear_browser: bool,
}

async fn cookies_clear_handler(body: Bytes) -> Response {
    let req: CookiesClearReq = serde_json::from_slice(&body).unwrap_or_default();
    let managed = managed_cookies_file();
    if managed.is_file() {
        let _ = fs::remove_file(&managed);
    }
    let patch = SettingsPatch {
        cookies_file: Some(String::new()),
        cookies_browser: if req.clear_browser {
            Some(String::new())
        } else {
            None
        },
        ..Default::default()
    };
    let updated = save_settings(patch);
    Json(json!({
        "ok": true,
        "settings": updated,
        "cookies_status": cookies_status_summary(),
        "message": "Cookies eliminadas correctamente.",
    }))
    .into_response()
}

async fn cookies_test_handler() -> Response {
    let cookie_args = resolve_ytdlp_cookie_args();
    if cookie_args.is_empty() {
        return Json(json!({
            "ok": false,
            "premium_detected": false,
            "max_audio_abr": 0,
            "source": "none",
            "message": "No hay navegador ni archivo cookies.txt configurado.",
        }))
        .into_response();
    }
    let Some(ytdlp) = resolve_binary("yt-dlp") else {
        return err_response("yt-dlp no está disponible para probar cookies.".into());
    };
    let source = if cookie_args[0] == "--cookies" {
        "file"
    } else {
        "browser"
    };

    let mut cmd = tokio::process::Command::new(ytdlp);
    cmd.args([
        "--dump-single-json",
        "--no-warnings",
        "--skip-download",
        "--socket-timeout",
        "15",
    ]);
    cmd.args(&cookie_args);
    if let Some(deno) = resolve_binary("deno") {
        cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
    }
    cmd.arg("https://music.youtube.com/watch?v=FXovf5dsRTw")
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null());
    hide_tokio_console_if_windows(&mut cmd);

    let output = match cmd.output().await {
        Ok(o) => o,
        Err(e) => {
            return Json(json!({
                "ok": false,
                "premium_detected": false,
                "max_audio_abr": 0,
                "source": source,
                "message": format!("No se pudo ejecutar yt-dlp: {e}"),
            }))
            .into_response();
        }
    };

    if !output.status.success() {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        let msg = if is_cookie_extraction_error(&stderr_str) {
            "No se pudieron leer las cookies del navegador (puede estar abierto o cifrado con DPAPI/Keyring). Recomendación: usa Firefox o exporta cookies.txt con una extensión Netscape.".to_string()
        } else {
            stderr_str
                .lines()
                .map(str::trim)
                .rfind(|l| l.contains("ERROR:"))
                .or_else(|| stderr_str.lines().map(str::trim).rfind(|l| !l.is_empty()))
                .unwrap_or("No se pudo verificar la sesión con YouTube Music.")
                .to_string()
        };
        return Json(json!({
            "ok": false,
            "premium_detected": false,
            "max_audio_abr": 0,
            "source": source,
            "message": msg,
        }))
        .into_response();
    }

    let Ok(info) = serde_json::from_slice::<Value>(&output.stdout) else {
        return Json(json!({
            "ok": false,
            "premium_detected": false,
            "max_audio_abr": 0,
            "source": source,
            "message": "Respuesta inválida al consultar formatos de YouTube Music.",
        }))
        .into_response();
    };

    let mut has_141 = false;
    let mut max_abr: u32 = 0;
    if let Some(formats) = info.get("formats").and_then(Value::as_array) {
        for f in formats {
            let fid = f.get("format_id").and_then(Value::as_str).unwrap_or("");
            let vcodec = f.get("vcodec").and_then(Value::as_str).unwrap_or("none");
            let acodec = f.get("acodec").and_then(Value::as_str).unwrap_or("none");
            if fid == "141" {
                has_141 = true;
            }
            if vcodec == "none" && acodec != "none" {
                let abr = f.get("abr").and_then(Value::as_f64).unwrap_or(0.0).round() as u32;
                if abr > max_abr {
                    max_abr = abr;
                }
            }
        }
    }
    let premium = has_141 || max_abr >= 200;
    let message = if premium {
        format!("¡Sesión Premium activa! Audio máximo detectado: {max_abr} kbps (incluye AAC 256k / itag 141).")
    } else {
        format!("Cookies leídas correctamente, pero no se detectó stream Premium 256k (audio máximo actual: ~{max_abr} kbps).")
    };

    Json(json!({
        "ok": true,
        "premium_detected": premium,
        "max_audio_abr": max_abr,
        "source": source,
        "message": message,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct AppUpdateReq {
    asset_url: String,
    #[serde(default)]
    asset_name: Option<String>,
}

async fn check_updates_handler() -> Json<Value> {
    Json(crate::updater::check_app_update().await)
}

async fn update_engine_handler() -> Response {
    match crate::updater::update_ytdlp_engine().await {
        Ok(v) => Json(v).into_response(),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "restart_required": false, "message": err })),
        )
            .into_response(),
    }
}

async fn install_app_update_handler(Json(req): Json<AppUpdateReq>) -> Response {
    match crate::updater::download_and_apply_app_update(&req.asset_url, req.asset_name.as_deref())
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "detail": err })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct OpenPathReq {
    path: String,
}

fn is_allowed_local_path(jobs: &JobManager, target: &Path) -> bool {
    if jobs.is_known_saved_file(target) || is_allowed_media_path(target) || is_path_in_any_usb(target) {
        return true;
    }
    if let (Ok(res), Ok(dl)) = (target.canonicalize(), get_download_dir().canonicalize()) {
        return res == dl || res.starts_with(&dl);
    }
    false
}

async fn open_folder_handler(State(state): State<AppState>, Json(req): Json<OpenPathReq>) -> Response {
    let p = PathBuf::from(&req.path);
    if !is_allowed_local_path(&state.jobs, &p) {
        return err_response("PERMISSION:Ruta fuera de las carpetas permitidas.".into());
    }
    if !p.exists() {
        return err_response("NOTFOUND:El archivo o carpeta ya no existe.".into());
    }
    match reveal_in_file_manager(&p) {
        Ok(_) => Json(json!({ "opened": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "detail": e }))).into_response(),
    }
}

async fn open_file_handler(State(state): State<AppState>, Json(req): Json<OpenPathReq>) -> Response {
    let p = PathBuf::from(&req.path);
    if !is_allowed_local_path(&state.jobs, &p) {
        return err_response("PERMISSION:Ruta fuera de las carpetas permitidas.".into());
    }
    if !p.exists() {
        return err_response("NOTFOUND:El archivo ya no existe.".into());
    }
    match open_path_in_os(&p) {
        Ok(_) => Json(json!({ "opened": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "detail": e }))).into_response(),
    }
}

async fn analyze_handler(Json(req): Json<AnalyzeRequest>) -> Response {
    match extract_media_info(&req.url, &req.playlist_mode).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "detail": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct ThumbQuery {
    url: String,
}

async fn thumbnail_handler(Query(q): Query<ThumbQuery>) -> Response {
    let Ok(cleaned) = validate_url(&q.url) else {
        return err_response("URL de miniatura inválida.".into());
    };
    let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build() else {
        return (StatusCode::BAD_GATEWAY, "Client error").into_response();
    };
    let Ok(resp) = client
        .get(cleaned)
        .header("User-Agent", "Mozilla/5.0 Chrome/131.0.0.0")
        .send()
        .await
    else {
        return (StatusCode::BAD_GATEWAY, "No se pudo descargar miniatura").into_response();
    };
    if !resp.status().is_success() {
        return (StatusCode::BAD_GATEWAY, "Error en miniatura").into_response();
    }
    let ctype = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    let Ok(bytes) = resp.bytes().await else {
        return (StatusCode::BAD_GATEWAY, "Lectura fallida").into_response();
    };
    ([(header::CONTENT_TYPE, ctype), (header::CACHE_CONTROL, "public, max-age=3600".into())], bytes).into_response()
}

async fn create_download_handler(
    State(state): State<AppState>,
    Json(req): Json<DownloadRequest>,
) -> Response {
    match state.jobs.create_job(req) {
        Ok(job) => Json(job).into_response(),
        Err(e) => err_response(e),
    }
}

async fn list_downloads_handler(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.jobs.list_recent_jobs(15)))
}

async fn get_download_handler(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    match state.jobs.get_job(&job_id) {
        Some(job) => Json(job).into_response(),
        None => err_response("NOTFOUND:Descarga no encontrada.".into()),
    }
}

async fn cancel_download_handler(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    match state.jobs.cancel_job(&job_id) {
        Some(job) => Json(job).into_response(),
        None => err_response("NOTFOUND:Descarga no encontrada.".into()),
    }
}

async fn stream_events_handler(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, StatusCode> {
    let Some((initial, rx)) = state.jobs.subscribe(&job_id) else {
        return Err(StatusCode::NOT_FOUND);
    };

    let stream = async_stream_channel(initial, rx);
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

fn async_stream_channel(
    initial: crate::jobs::JobStatusResponse,
    mut rx: broadcast::Receiver<crate::jobs::JobStatusResponse>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let (tx_mpsc, rx_mpsc) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(64);
    tokio::spawn(async move {
        let payload = serde_json::to_string(&initial).unwrap_or_default();
        if tx_mpsc.send(Ok(Event::default().data(payload))).await.is_err() {
            return;
        }
        if matches!(initial.status.as_str(), "completed" | "error" | "cancelled") {
            return;
        }
        loop {
            match rx.recv().await {
                Ok(snap) => {
                    let term = matches!(snap.status.as_str(), "completed" | "error" | "cancelled");
                    let data = serde_json::to_string(&snap).unwrap_or_default();
                    if tx_mpsc.send(Ok(Event::default().data(data))).await.is_err() {
                        break;
                    }
                    if term {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    tokio_stream::wrappers::ReceiverStream::new(rx_mpsc)
}

#[derive(Deserialize)]
struct ScopeQuery {
    #[serde(default = "default_all")]
    scope: String,
}
fn default_all() -> String { "all".into() }

async fn library_files_handler(Query(q): Query<ScopeQuery>) -> Json<Value> {
    let scope = q.scope;
    let res = tokio::task::spawn_blocking(move || {
        let items = scan_library(&scope);
        let folders = list_extra_folders();
        json!({
            "items": items,
            "extra_folders": folders,
            "download_dir": get_download_dir().to_string_lossy(),
        })
    })
    .await
    .unwrap_or_else(|_| json!({ "items": [], "extra_folders": [] }));
    Json(res)
}

#[derive(Deserialize)]
struct FolderPathQuery {
    path: String,
}

async fn library_add_folder_handler(Json(req): Json<OpenPathReq>) -> Response {
    match add_scan_folder(&req.path) {
        Ok(folders) => Json(json!({ "extra_folders": folders })).into_response(),
        Err(e) => err_response(e),
    }
}

async fn library_remove_folder_handler(Query(q): Query<FolderPathQuery>) -> Json<Value> {
    Json(json!({ "extra_folders": remove_scan_folder(&q.path) }))
}

#[derive(Deserialize)]
struct RegisterReq {
    paths: Vec<String>,
}

async fn library_register_handler(Json(req): Json<RegisterReq>) -> Json<Value> {
    let added = tokio::task::spawn_blocking(move || register_external_paths(&req.paths))
        .await
        .unwrap_or_default();
    Json(json!({ "items": added }))
}

async fn library_upload_handler(mut multipart: Multipart) -> Response {
    while let Ok(Some(field)) = multipart.next_field().await {
        let fname = field.file_name().unwrap_or("pista.mp3").to_string();
        if let Ok(bytes) = field.bytes().await {
            match save_uploaded_media(&fname, &bytes) {
                Ok(item) => return Json(json!({ "item": item })).into_response(),
                Err(e) => return err_response(e),
            }
        }
    }
    err_response("No se recibió ningún archivo.".into())
}

async fn serve_media_file_with_range(path: &Path, headers: &HeaderMap) -> Response {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return (StatusCode::NOT_FOUND, "Archivo no encontrado").into_response();
    };
    let total_len = meta.len();
    let mime = guess_media_mime(path);

    if total_len == 0 {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, mime.to_string()),
                (header::ACCEPT_RANGES, "bytes".into()),
                (header::CONTENT_LENGTH, "0".into()),
            ],
            Body::empty(),
        )
            .into_response();
    }

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = range_val.strip_prefix("bytes=") {
            let (s_str, e_str) = spec.split_once('-').unwrap_or((spec, ""));
            let (start, end) = if s_str.trim().is_empty() {
                let suffix = e_str.trim().parse::<u64>().unwrap_or(0).max(1);
                let s = total_len.saturating_sub(suffix);
                (s, total_len - 1)
            } else {
                let s = s_str.trim().parse::<u64>().unwrap_or(0);
                if s >= total_len {
                    return (
                        StatusCode::RANGE_NOT_SATISFIABLE,
                        [(header::CONTENT_RANGE, format!("bytes */{total_len}"))],
                    )
                        .into_response();
                }
                let max_chunk: u64 = 4 * 1024 * 1024;
                let e = e_str
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .map(|v| v.min(total_len - 1).min(s + max_chunk - 1))
                    .unwrap_or_else(|| (s + max_chunk - 1).min(total_len - 1));
                (s, e)
            };

            if end >= start {
                let len = (end - start + 1) as usize;
                if let Ok(mut f) = tokio::fs::File::open(path).await {
                    if f.seek(SeekFrom::Start(start)).await.is_ok() {
                        let mut buf = vec![0u8; len];
                        let mut read_total = 0usize;
                        while read_total < len {
                            match f.read(&mut buf[read_total..]).await {
                                Ok(0) => break,
                                Ok(n) => read_total += n,
                                Err(_) => {
                                    return (StatusCode::NOT_FOUND, "Error leyendo archivo")
                                        .into_response()
                                }
                            }
                        }
                        if read_total > 0 {
                            buf.truncate(read_total);
                            return (
                                StatusCode::PARTIAL_CONTENT,
                                [
                                    (header::CONTENT_TYPE, mime.to_string()),
                                    (header::ACCEPT_RANGES, "bytes".into()),
                                    (
                                        header::CONTENT_RANGE,
                                        format!(
                                            "bytes {start}-{}/{total_len}",
                                            start + read_total as u64 - 1
                                        ),
                                    ),
                                    (header::CONTENT_LENGTH, read_total.to_string()),
                                ],
                                Body::from(buf),
                            )
                                .into_response();
                        }
                    }
                }
            }
        }
    }

    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return (StatusCode::NOT_FOUND, "Error leyendo archivo").into_response();
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Ok(Bytes::copy_from_slice(&buf[..n]))).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    break;
                }
            }
        }
    });

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::ACCEPT_RANGES, "bytes".into()),
            (header::CONTENT_LENGTH, total_len.to_string()),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

async fn library_stream_handler(
    Query(q): Query<FolderPathQuery>,
    headers: HeaderMap,
) -> Response {
    let p = PathBuf::from(&q.path);
    if !is_allowed_media_path(&p) {
        return err_response("PERMISSION:Archivo fuera de carpetas permitidas.".into());
    }
    let Ok(res) = p.canonicalize() else {
        return err_response("NOTFOUND:Archivo no encontrado.".into());
    };
    serve_media_file_with_range(&res, &headers).await
}

async fn library_cover_handler(Query(q): Query<FolderPathQuery>) -> Response {
    let p = PathBuf::from(&q.path);
    let cov = tokio::task::spawn_blocking(move || extract_library_cover(&p))
        .await
        .ok()
        .flatten();
    match cov {
        Some((bytes, mime)) => (
            [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store".into())],
            bytes,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "Sin carátula").into_response(),
    }
}

#[derive(Deserialize)]
struct MetaAutoReq {
    query: String,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn default_limit() -> usize { 6 }

async fn metadata_auto_handler(Json(req): Json<MetaAutoReq>) -> Response {
    match lookup_metadata_online(&req.query, req.limit).await {
        Ok(results) => Json(json!({ "results": results })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "detail": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct MetaApplyReq {
    path: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    year: Option<String>,
    genre: Option<String>,
    track: Option<String>,
    cover_url: Option<String>,
    cover_base64: Option<String>,
}

async fn metadata_apply_handler(Json(req): Json<MetaApplyReq>) -> Response {
    let p = PathBuf::from(&req.path);
    if !is_allowed_media_path(&p) {
        return err_response("PERMISSION:Ruta de archivo fuera de las carpetas permitidas.".into());
    }
    let cover = match resolve_cover_input(req.cover_url.as_deref(), req.cover_base64.as_deref()).await {
        Ok(c) => c,
        Err(e) => return err_response(e),
    };
    let upd = MetadataUpdate {
        title: req.title,
        artist: req.artist,
        album: req.album,
        year: req.year,
        genre: req.genre,
        track: req.track,
        cover_bytes: cover,
        source_url: None,
    };
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let resolved = p.canonicalize().map_err(|_| "NOTFOUND:El archivo ya no existe.".to_string())?;
        apply_audio_metadata_sync(&resolved, upd)?;
        let parent_name = resolved.parent().and_then(|pr| pr.file_name()).and_then(|s| s.to_str()).unwrap_or("!Download").to_string();
        build_media_item(&resolved, "downloaded", &parent_name, Some(&parent_name))
            .ok_or_else(|| "No se pudo leer el archivo.".into())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);

    match res {
        Ok(item) => Json(json!({ "item": item })).into_response(),
        Err(e) => err_response(e),
    }
}

async fn playlists_list_handler() -> Json<Value> {
    Json(json!({ "playlists": list_playlists() }))
}

#[derive(Deserialize)]
struct PlaylistCreateReq {
    name: String,
    #[serde(default = "default_mixed")]
    kind: String,
    #[serde(default)]
    items: Vec<String>,
}
fn default_mixed() -> String { "mixed".into() }

async fn playlists_create_handler(Json(req): Json<PlaylistCreateReq>) -> Response {
    match create_playlist(&req.name, &req.kind, req.items) {
        Ok(pl) => Json(json!({ "playlist": pl })).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct PlaylistUpdateReq {
    name: Option<String>,
    kind: Option<String>,
    items: Option<Vec<String>>,
}

async fn playlists_update_handler(
    AxumPath(id): AxumPath<String>,
    Json(req): Json<PlaylistUpdateReq>,
) -> Response {
    match update_playlist(&id, req.name, req.kind, req.items) {
        Ok(Some(pl)) => Json(json!({ "playlist": pl })).into_response(),
        Ok(None) => err_response("NOTFOUND:Lista no encontrada.".into()),
        Err(e) => err_response(e),
    }
}

async fn playlists_delete_handler(AxumPath(id): AxumPath<String>) -> Response {
    if delete_playlist(&id) {
        Json(json!({ "deleted": true })).into_response()
    } else {
        err_response("NOTFOUND:Lista no encontrada.".into())
    }
}

async fn lyrics_get_handler(Query(q): Query<FolderPathQuery>) -> Response {
    match get_track_lyrics(Path::new(&q.path)) {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(format!("PERMISSION:{e}")),
    }
}

#[derive(Deserialize)]
struct LyricsSaveReq {
    path: String,
    lyrics: String,
}

async fn lyrics_save_handler(Json(req): Json<LyricsSaveReq>) -> Response {
    match save_track_lyrics(Path::new(&req.path), &req.lyrics) {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct LyricsAutoReq {
    #[serde(default)]
    query: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    album: String,
}

async fn lyrics_auto_handler(Json(req): Json<LyricsAutoReq>) -> Response {
    match lookup_lyrics_online(&req.query, &req.artist, &req.title, &req.album).await {
        Ok(results) => Json(json!({ "results": results })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "detail": e }))).into_response(),
    }
}

async fn subtitles_get_handler(Query(q): Query<FolderPathQuery>) -> Response {
    match get_video_subtitles(Path::new(&q.path)) {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(format!("PERMISSION:{e}")),
    }
}

// =========================================================================
// USB Endpoints
// =========================================================================

async fn usb_drives_handler() -> Json<Value> {
    let drives = tokio::task::spawn_blocking(list_usb_drives)
        .await
        .unwrap_or_default();
    Json(json!({ "drives": drives }))
}

#[derive(Deserialize)]
struct UsbBrowseQuery {
    root: String,
    #[serde(default)]
    path: String,
}

async fn usb_browse_handler(Query(q): Query<UsbBrowseQuery>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        browse_usb_directory_in(&q.root, &q.path, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbMkdirReq {
    root: String,
    #[serde(default)]
    parent_rel: String,
    name: String,
    #[serde(default)]
    car_safe: bool,
}

async fn usb_mkdir_handler(Json(req): Json<UsbMkdirReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        create_usb_folder_in(&req.root, &req.parent_rel, &req.name, req.car_safe, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbRenameReq {
    root: String,
    path: String,
    new_name: String,
    #[serde(default)]
    car_safe: bool,
}

async fn usb_rename_handler(Json(req): Json<UsbRenameReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        rename_usb_entry_in(&req.root, &req.path, &req.new_name, req.car_safe, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbDeleteReq {
    root: String,
    paths: Vec<String>,
}

async fn usb_delete_handler(Json(req): Json<UsbDeleteReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        delete_usb_entries_in(&req.root, &req.paths, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbMoveReq {
    root: String,
    paths: Vec<String>,
    #[serde(default)]
    dest_rel: String,
}

async fn usb_move_handler(Json(req): Json<UsbMoveReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        move_usb_entries_in(&req.root, &req.paths, &req.dest_rel, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbOrganizeReq {
    root: String,
    #[serde(default)]
    target_rel: String,
    strategy: String,
    #[serde(default)]
    car_safe: bool,
}

async fn usb_organize_handler(Json(req): Json<UsbOrganizeReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        organize_usb_folder_in(&req.root, &req.target_rel, &req.strategy, req.car_safe, &list_usb_drives())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

async fn usb_convert_handler(
    State(state): State<AppState>,
    Json(mut req): Json<ConvertAudioRequest>,
) -> Response {
    req.scope = "usb".into();
    match state.jobs.create_convert_job(req) {
        Ok(job) => Json(job).into_response(),
        Err(e) => err_response(e),
    }
}

async fn usb_ytm_scan_start_handler(
    State(state): State<AppState>,
    Json(req): Json<UsbYtmScanRequest>,
) -> Response {
    match state.jobs.create_usb_ytm_scan(req) {
        Ok(snap) => Json(snap).into_response(),
        Err(e) => err_response(e),
    }
}

async fn usb_ytm_scan_status_handler(
    State(state): State<AppState>,
    AxumPath(scan_id): AxumPath<String>,
) -> Response {
    match state.jobs.get_usb_ytm_scan(&scan_id) {
        Some(snap) => Json(snap).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": "Escaneo no encontrado." })),
        )
            .into_response(),
    }
}

async fn usb_ytm_scan_cancel_handler(
    State(state): State<AppState>,
    AxumPath(scan_id): AxumPath<String>,
) -> Response {
    match state.jobs.cancel_usb_ytm_scan(&scan_id) {
        Some(snap) => Json(snap).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": "Escaneo no encontrado." })),
        )
            .into_response(),
    }
}

async fn usb_ytm_replace_handler(
    State(state): State<AppState>,
    Json(req): Json<UsbYtmReplaceRequest>,
) -> Response {
    match state.jobs.create_usb_ytm_replace_job(req) {
        Ok(job) => Json(job).into_response(),
        Err(e) => err_response(e),
    }
}

async fn library_convert_handler(
    State(state): State<AppState>,
    Json(mut req): Json<ConvertAudioRequest>,
) -> Response {
    req.scope = "library".into();
    match state.jobs.create_convert_job(req) {
        Ok(job) => Json(job).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbCopyLibReq {
    root: String,
    #[serde(default)]
    dest_rel: String,
    source_paths: Vec<String>,
    #[serde(default)]
    car_safe: bool,
    #[serde(default)]
    renumber: bool,
}

async fn usb_copy_library_handler(Json(req): Json<UsbCopyLibReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || {
        copy_library_tracks_to_usb_in(
            &req.root,
            &req.dest_rel,
            &req.source_paths,
            req.car_safe,
            req.renumber,
            &list_usb_drives(),
        )
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbMetaApplyReq {
    root: String,
    path: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    year: Option<String>,
    genre: Option<String>,
    track: Option<String>,
    cover_url: Option<String>,
    cover_base64: Option<String>,
}

async fn usb_metadata_apply_handler(Json(req): Json<UsbMetaApplyReq>) -> Response {
    let cover = match resolve_cover_input(req.cover_url.as_deref(), req.cover_base64.as_deref()).await {
        Ok(c) => c,
        Err(e) => return err_response(e),
    };
    let upd = MetadataUpdate {
        title: req.title,
        artist: req.artist,
        album: req.album,
        year: req.year,
        genre: req.genre,
        track: req.track,
        cover_bytes: cover,
        source_url: None,
    };
    let res = tokio::task::spawn_blocking(move || apply_usb_metadata_sync(&req.root, &req.path, upd))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    match res {
        Ok(item) => Json(json!({ "item": item })).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbFileQuery {
    root: String,
    path: String,
}

async fn usb_cover_handler(Query(q): Query<UsbFileQuery>) -> Response {
    let res = tokio::task::spawn_blocking(move || get_usb_cover(&q.root, &q.path))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    match res {
        Ok(Some((bytes, mime))) => (
            [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store".into())],
            bytes,
        )
            .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "Sin carátula incrustada").into_response(),
        Err(e) => err_response(e),
    }
}

async fn usb_stream_handler(
    Query(q): Query<UsbFileQuery>,
    headers: HeaderMap,
) -> Response {
    match get_usb_stream_file(&q.root, &q.path) {
        Ok(path) => serve_media_file_with_range(&path, &headers).await,
        Err(e) => err_response(e),
    }
}

#[derive(Deserialize)]
struct UsbEjectReq {
    root: String,
}

async fn usb_eject_handler(Json(req): Json<UsbEjectReq>) -> Response {
    let res = tokio::task::spawn_blocking(move || eject_usb_drive(&req.root))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err_response(e),
    }
}
