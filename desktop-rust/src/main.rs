#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod jobs;
mod library;
mod media;
mod metadata;
mod server;
mod usb;

use std::env;
use tauri::{Theme, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;

use crate::config::{ensure_runtime_paths, open_path_in_os, APP_VERSION};
use crate::jobs::{cleanup_stale_temp_dirs, JobManager};
use crate::server::{build_router, AppState};

#[tauri::command]
async fn select_download_folder(app: tauri::AppHandle) -> Option<String> {
    let picked = app.dialog().file().blocking_pick_folder();
    picked.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().to_string())
}

#[tauri::command]
async fn select_media_files(app: tauri::AppHandle) -> Vec<String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Multimedia", &["mp3", "m4a", "flac", "wav", "opus", "ogg", "mp4", "mkv", "webm", "mov"])
        .blocking_pick_files();
    picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

#[tauri::command]
fn open_external_url(url: String) -> bool {
    let trimmed = url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return open_path_in_os(std::path::Path::new(trimmed)).is_ok();
    }
    false
}

#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, theme: String) {
    let target = if theme.eq_ignore_ascii_case("light") {
        Some(Theme::Light)
    } else {
        Some(Theme::Dark)
    };
    let _ = window.set_theme(target);
}

#[tauri::command]
fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

async fn start_local_server() -> Result<u16, String> {
    ensure_runtime_paths();
    cleanup_stale_temp_dirs();

    let state = AppState {
        jobs: JobManager::new(),
    };
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("No se pudo enlazar puerto local: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    Ok(port)
}

fn run_self_check(rt: &tokio::runtime::Runtime) -> i32 {
    let res: Result<(), String> = rt.block_on(async {
        let port = start_local_server().await?;
        let health_url = format!("http://127.0.0.1:{port}/api/health");
        let resp = reqwest::get(&health_url)
            .await
            .map_err(|e| format!("Health request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Unexpected health status: {}", resp.status()));
        }
        let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        if body.get("version").and_then(|v| v.as_str()) != Some(APP_VERSION) {
            return Err(format!("Version mismatch: {body}"));
        }
        Ok(())
    });

    match res {
        Ok(_) => {
            println!("RUST-BETA SELF-CHECK OK ({APP_VERSION})");
            0
        }
        Err(err) => {
            eprintln!("RUST-BETA SELF-CHECK FAILED: {err}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    if args.iter().any(|a| a == "--self-check") {
        let code = run_self_check(&rt);
        std::process::exit(code);
    }

    let _guard = rt.enter();
    let port = rt
        .block_on(start_local_server())
        .expect("Failed to start embedded axum server");
    let launch_url: url::Url = format!("http://127.0.0.1:{port}")
        .parse()
        .expect("Invalid local URL");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            select_download_folder,
            select_media_files,
            open_external_url,
            set_window_theme,
            restart_app,
        ])
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(launch_url.clone()))
                .title(format!("!Download Beta v{APP_VERSION} (Rust + Tauri)"))
                .inner_size(1220.0, 840.0)
                .min_inner_size(820.0, 640.0)
                .center()
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Error while running !Download Rust Beta");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::path::PathBuf;
    use tower::ServiceExt;

    use crate::metadata::{apply_audio_metadata_sync, extract_embedded_cover_only, probe_media_tags, MetadataUpdate};
    use crate::usb::{
        assert_path_in_usb_drives, create_usb_folder_in, organize_usb_folder_in,
        resolve_usb_rel_path_in, sanitize_usb_name, UsbDriveInfo,
    };

    fn fake_drive(root: &std::path::Path) -> UsbDriveInfo {
        let res = root.canonicalize().unwrap();
        UsbDriveInfo {
            id: crate::config::clean_windows_prefix(&res).to_ascii_lowercase(),
            root_path: crate::config::clean_windows_prefix(&res),
            label: "USB_TEST".into(),
            display_name: "USB_TEST (U:)".into(),
            filesystem: "FAT32".into(),
            total_bytes: 16_000_000_000,
            free_bytes: 12_000_000_000,
            used_bytes: 4_000_000_000,
            used_percent: 25.0,
            writable: true,
            device: "U:".into(),
        }
    }

    #[test]
    fn test_usb_sanitization_and_containment() {
        assert_eq!(sanitize_usb_name("Mi Canción 🔥: Live?.mp3", false, true, 80), "Mi Cancion _ Live_.mp3");
        assert_eq!(sanitize_usb_name("CON", true, true, 80), "CON_");

        let td = tempfile::tempdir().unwrap();
        let usb = td.path().join("usb");
        let outside = td.path().join("secret");
        std::fs::create_dir_all(&usb).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let drives = vec![fake_drive(&usb)];
        assert!(resolve_usb_rel_path_in(&usb.to_string_lossy(), "../secret", &drives).is_err());
        assert!(assert_path_in_usb_drives(&usb, &usb.to_string_lossy(), false, &drives).is_err());
        assert!(create_usb_folder_in(&usb.to_string_lossy(), "", "Musica 🎉", true, &drives).is_ok());
        assert!(usb.join("Musica").is_dir());
    }

    #[test]
    fn test_lofty_metadata_and_cover_roundtrip_if_ffmpeg_available() {
        let Some(ffmpeg) = crate::config::resolve_binary("ffmpeg") else {
            return;
        };
        let td = tempfile::tempdir().unwrap();
        let mp3 = td.path().join("demo.mp3");
        let cov = td.path().join("cov.jpg");
        assert!(std::process::Command::new(&ffmpeg)
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", "sine=f=440:d=0.3", "-c:a", "libmp3lame", "-q:a", "6"])
            .arg(&mp3)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new(&ffmpeg)
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=0.1", "-frames:v", "1"])
            .arg(&cov)
            .status()
            .unwrap()
            .success());

        let cov_bytes = std::fs::read(&cov).unwrap();
        apply_audio_metadata_sync(
            &mp3,
            MetadataUpdate {
                title: Some("Rust Lofty Song".into()),
                artist: Some("Juan Beta".into()),
                album: Some("Test Album".into()),
                year: Some("2026".into()),
                genre: Some("Synth".into()),
                track: Some("1/5".into()),
                cover_bytes: Some((cov_bytes, "image/jpeg".into())),
            },
        )
        .unwrap();

        let probed = probe_media_tags(&mp3);
        assert_eq!(probed.title.as_deref(), Some("Rust Lofty Song"));
        assert_eq!(probed.artist.as_deref(), Some("Juan Beta"));
        assert_eq!(probed.album.as_deref(), Some("Test Album"));
        assert_eq!(probed.year.as_deref(), Some("2026"));
        assert!(probed.has_cover);

        let pic = extract_embedded_cover_only(&mp3);
        assert!(pic.is_some());
        assert!(pic.unwrap().0.len() > 64);

        // Verify renumbering organize on folder
        let drives = vec![fake_drive(td.path())];
        let org = organize_usb_folder_in(&td.path().to_string_lossy(), "", "renumber", true, &drives).unwrap();
        assert_eq!(org["affected"], 1);
        assert!(td.path().join("01 - demo.mp3").is_file());
    }

    #[tokio::test]
    async fn test_axum_health_and_usb_guard() {
        let app = build_router(AppState {
            jobs: JobManager::new(),
        });
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), axum::http::StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let val: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["version"], APP_VERSION);

        let usb_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/usb/browse?root=Z:/DoesNotExist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(usb_resp.status(), axum::http::StatusCode::FORBIDDEN);
        let _: PathBuf = PathBuf::from(".");
    }
}
