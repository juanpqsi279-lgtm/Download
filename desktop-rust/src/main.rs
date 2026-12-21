#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod updater;
mod jobs;
mod library;
mod media;
mod metadata;
mod server;
mod usb;
mod ytmusic;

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
async fn select_cookies_file(app: tauri::AppHandle) -> Option<String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Cookies Netscape", &["txt"])
        .blocking_pick_file();
    picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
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
            println!("SELF-CHECK OK ({APP_VERSION})");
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
            select_cookies_file,
            open_external_url,
            set_window_theme,
            restart_app,
        ])
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(launch_url.clone()))
                .title(format!("!Download v{APP_VERSION}"))
                .inner_size(1220.0, 840.0)
                .min_inner_size(820.0, 640.0)
                .center()
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Error while running !Download");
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
                source_url: None,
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

    #[test]
    fn test_should_extract_playlist_rules() {
        use crate::media::should_extract_playlist;

        assert!(should_extract_playlist("https://www.youtube.com/watch?v=abc123&list=PLxyz987", "auto"));
        assert!(!should_extract_playlist("https://www.youtube.com/watch?v=abc123&list=RDxyz987", "auto"));
        assert!(!should_extract_playlist("https://www.youtube.com/watch?v=abc123&list=rdxyz987", "auto"));
        assert!(should_extract_playlist("https://www.youtube.com/playlist?list=PLxyz987", "auto"));
        assert!(should_extract_playlist("https://soundcloud.com/artist/sets/summer", "auto"));
        assert!(should_extract_playlist("https://artist.bandcamp.com/album/demo", "auto"));
        assert!(!should_extract_playlist("https://www.youtube.com/watch?v=abc123", "auto"));

        assert!(should_extract_playlist("https://www.youtube.com/watch?v=abc123&list=RDxyz987", "playlist"));
        assert!(!should_extract_playlist("https://www.youtube.com/watch?v=abc123&list=PLxyz987", "single"));
    }

    #[test]
    fn test_download_request_deserializes_null_defaults() {
        use crate::jobs::DownloadRequest;

        let raw = serde_json::json!({
            "url": "https://www.youtube.com/playlist?list=PLxyz",
            "mode": "audio",
            "height": null,
            "container": null,
            "audio_format": null,
            "audio_bitrate": null,
            "embed_metadata": null,
            "title_hint": null,
            "is_playlist": true,
            "playlist_items": null,
            "usb_drive_root": null,
            "usb_target_rel": null,
            "usb_car_safe": null,
            "usb_numbering": null,
            "usb_create_playlist_folder": null
        });
        let req: DownloadRequest = serde_json::from_value(raw).unwrap();
        assert_eq!(req.container, "mp4");
        assert_eq!(req.audio_format, "mp3");
        assert_eq!(req.audio_bitrate, 192);
        assert!(req.embed_metadata);
        assert!(req.is_playlist);
        assert!(!req.usb_car_safe);
        assert!(!req.usb_numbering);
        assert!(req.usb_create_playlist_folder);
    }

    #[test]
    fn test_ensure_jpeg_or_png_checks_magic_bytes_not_mime() {
        use crate::metadata::ensure_jpeg_or_png;
        use lofty::picture::MimeType;

        let png_bytes = b"\x89PNG\r\n\x1a\nfake".to_vec();
        let (_, mime_p) = ensure_jpeg_or_png(png_bytes, "image/jpeg").unwrap();
        assert_eq!(mime_p, MimeType::Png);

        let jpg_bytes = b"\xff\xd8\xff\xe0fake".to_vec();
        let (_, mime_j) = ensure_jpeg_or_png(jpg_bytes, "").unwrap();
        assert_eq!(mime_j, MimeType::Jpeg);

        let bogus_webp = b"RIFF\x10\x00\x00\x00WEBPfake".to_vec();
        let res = ensure_jpeg_or_png(bogus_webp, "image/jpeg");
        // Must NOT bypass conversion by trusting image/jpeg on WebP bytes
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn test_read_lossy_line_handles_cp1252_non_utf8_bytes() {
        use crate::jobs::read_lossy_line;

        let raw: &[u8] = b"[download] Downloading playlist: Lo m\xe1s escuchado y Me gusta 2026\r\n__EXCLAIM__100|200|NA|50|2|1|2|Canci\xf3n\r\n";
        let mut reader = tokio::io::BufReader::new(raw);
        let mut buf = Vec::new();

        let line1 = read_lossy_line(&mut reader, &mut buf).await.unwrap();
        assert!(line1.as_deref().unwrap().contains("Lo m"));
        let line2 = read_lossy_line(&mut reader, &mut buf).await.unwrap();
        assert!(line2.as_deref().unwrap().starts_with("__EXCLAIM__100|200|"));
        let eof = read_lossy_line(&mut reader, &mut buf).await.unwrap();
        assert!(eof.is_none());
    }

    #[test]
    fn test_build_metadata_from_info_json_extracts_full_tags() {
        use crate::jobs::build_metadata_from_info_json;

        let info = serde_json::json!({
            "title": "Femme Fatale (Official)",
            "track": "Femme Fatale",
            "artist": "",
            "artists": ["Mon Laferte", "Nathy Peluso"],
            "uploader": "Mon Laferte - Topic",
            "album": "FEMME FATALE",
            "release_year": null,
            "release_date": "",
            "upload_date": "20251023",
            "genre": "",
            "categories": ["Music"]
        });
        let meta = build_metadata_from_info_json(&info, "Fallback", Some((3, 12)), None);
        assert_eq!(meta.title.as_deref(), Some("Femme Fatale"));
        assert_eq!(meta.artist.as_deref(), Some("Mon Laferte, Nathy Peluso"));
        assert_eq!(meta.album.as_deref(), Some("FEMME FATALE"));
        assert_eq!(meta.year.as_deref(), Some("2025"));
        assert_eq!(meta.genre.as_deref(), Some("Music"));
        assert_eq!(meta.track.as_deref(), Some("3/12"));

        let topic_only = serde_json::json!({
            "title": "Cancion Demo",
            "uploader": "Juan Pqsi - Topic",
            "release_year": 2026
        });
        let meta2 = build_metadata_from_info_json(&topic_only, "Fallback", None, None);
        assert_eq!(meta2.artist.as_deref(), Some("Juan Pqsi"));
        assert_eq!(meta2.year.as_deref(), Some("2026"));
        assert!(meta2.track.is_none());
    }

    #[test]
    fn test_usb_audio_format_selector_and_sequential_copy() {
        use crate::jobs::{build_usb_audio_format_selector, stream_copy_to_usb_unique};

        assert_eq!(build_usb_audio_format_selector("m4a"), "bestaudio[ext=m4a]/bestaudio/best");
        assert_eq!(build_usb_audio_format_selector("opus"), "bestaudio[acodec=opus]/bestaudio/best");
        assert_eq!(build_usb_audio_format_selector("mp3"), "bestaudio/best");

        let td = tempfile::tempdir().unwrap();
        let src1 = td.path().join("tmp1.mp3");
        let src2 = td.path().join("tmp2.mp3");
        let usb = td.path().join("usb_dest");
        std::fs::write(&src1, b"ID3track1data").unwrap();
        std::fs::write(&src2, b"ID3track2data").unwrap();

        let p1 = stream_copy_to_usb_unique(&src1, &usb, "song.mp3").unwrap();
        let p2 = stream_copy_to_usb_unique(&src2, &usb, "song.mp3").unwrap();
        assert_eq!(p1.file_name().unwrap().to_string_lossy(), "song.mp3");
        assert_eq!(p2.file_name().unwrap().to_string_lossy(), "song (1).mp3");
        assert_eq!(std::fs::read(&p1).unwrap(), b"ID3track1data");
        assert_eq!(std::fs::read(&p2).unwrap(), b"ID3track2data");
    }

    #[test]
    fn test_updater_semver_and_asset_selection() {
        use crate::updater::{compare_semver, is_allowed_github_url, pick_release_asset};
        use std::cmp::Ordering;

        assert_eq!(compare_semver("v2.0.0", "1.8.0"), Ordering::Greater);
        assert_eq!(compare_semver("2.0.0", "2.0.0-beta.1"), Ordering::Greater);
        assert_eq!(compare_semver("1.8.0", "v1.8.0"), Ordering::Equal);
        assert!(is_allowed_github_url("https://github.com/juanpqsi279-lgtm/Download/releases/download/v2.0.0/Download-Setup-v2.0.0.exe").is_ok());
        assert!(is_allowed_github_url("http://github.com/evil.exe").is_err());

        let assets = vec![
            serde_json::json!({ "name": "Download-Setup-v2.0.0.exe" }),
            serde_json::json!({ "name": "Download-Portable-v2.0.0.zip" }),
            serde_json::json!({ "name": "Download-v2.0.0-linux-x86_64.AppImage" }),
            serde_json::json!({ "name": "Download-v2.0.0-linux-amd64.deb" }),
            serde_json::json!({ "name": "Download-Portable-v2.0.0-linux-x86_64.tar.gz" }),
        ];

        assert_eq!(
            pick_release_asset(&assets, "windows", "x86_64", false, false)
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str()),
            Some("Download-Setup-v2.0.0.exe")
        );
        assert_eq!(
            pick_release_asset(&assets, "windows", "x86_64", true, false)
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str()),
            Some("Download-Portable-v2.0.0.zip")
        );
        assert_eq!(
            pick_release_asset(&assets, "linux", "x86_64", false, true)
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str()),
            Some("Download-v2.0.0-linux-x86_64.AppImage")
        );
    }

    #[test]
    fn test_ytmusic_video_id_and_candidate_scoring() {
        use crate::ytmusic::{
            extract_youtube_video_id, normalize_match_text, parse_clock_duration,
            score_ytm_candidate,
        };

        assert_eq!(
            extract_youtube_video_id("https://music.youtube.com/watch?v=kJQP7kiw5Fk&list=PL123"),
            Some("kJQP7kiw5Fk".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/fJ9rUzIMcZQ?t=10"),
            Some("fJ9rUzIMcZQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/shorts/FXovf5dsRTw"),
            Some("FXovf5dsRTw".to_string())
        );
        assert_eq!(extract_youtube_video_id("https://vimeo.com/123456"), None);
        assert_eq!(parse_clock_duration("3:48"), Some(228));
        assert_eq!(parse_clock_duration("1:02:03"), Some(3723));
        assert_eq!(
            normalize_match_text("Canción (Official Music Video) [HD]"),
            "cancion"
        );
        assert!(score_ytm_candidate(
            "Despacito (Official Video)",
            "Luis Fonsi & Daddy Yankee",
            Some(281),
            "Despacito",
            "Luis Fonsi & Daddy Yankee",
            Some(228),
        )
        .is_some());
        assert!(score_ytm_candidate(
            "Despacito",
            "Luis Fonsi",
            Some(228),
            "Despacito (Karaoke Version)",
            "Luis Fonsi",
            Some(228),
        )
        .is_none());
    }

    #[test]
    fn test_cookie_settings_and_error_detection() {
        use crate::config::{
            is_cookie_extraction_error, normalize_cookie_browser, save_settings, SettingsPatch,
        };

        assert_eq!(normalize_cookie_browser(" Firefox ").unwrap(), "firefox");
        assert_eq!(normalize_cookie_browser("").unwrap(), "");
        assert!(normalize_cookie_browser("invalid_browser").is_err());
        assert!(is_cookie_extraction_error("ERROR: Could not copy Chrome cookie database."));
        assert!(is_cookie_extraction_error("Failed to decrypt with DPAPI"));
        assert!(!is_cookie_extraction_error("ERROR: Video unavailable"));

        let td = tempfile::tempdir().unwrap();
        std::env::set_var("EXCLAIM_DATA_DIR", td.path());
        let saved = save_settings(SettingsPatch {
            cookies_browser: Some("firefox".into()),
            prefer_ytmusic_audio: Some(false),
            ..Default::default()
        });
        assert_eq!(saved.cookies_browser.as_deref(), Some("firefox"));
        assert_eq!(saved.prefer_ytmusic_audio, Some(false));
        std::env::remove_var("EXCLAIM_DATA_DIR");
    }

    #[test]
    fn test_usb_sattolo_derangement_moves_every_track() {
        use crate::usb::{
            organize_usb_folder_in, sattolo_derangement_indices, strip_track_number_prefix,
            UsbDriveInfo,
        };
        use std::collections::HashSet;

        for n in [2usize, 3, 5, 25, 100] {
            for _ in 0..50 {
                let perm = sattolo_derangement_indices(n);
                assert_eq!(perm.len(), n);
                let unique: HashSet<usize> = perm.iter().copied().collect();
                assert_eq!(unique.len(), n);
                for (pos, &orig) in perm.iter().enumerate() {
                    assert_ne!(pos, orig, "Fixed point detected at {pos} for n={n}");
                }
            }
        }

        let td = tempfile::tempdir().unwrap();
        let names = [
            "01 - Alpha.mp3",
            "02 - Beta.mp3",
            "03 - Gamma.mp3",
            "04 - Delta.mp3",
            "05 - Epsilon.mp3",
            "06 - Zeta.mp3",
        ];
        for name in &names {
            std::fs::write(td.path().join(name), b"AUDIO").unwrap();
        }
        let fake_drive = UsbDriveInfo {
            id: "test".into(),
            root_path: td.path().to_string_lossy().to_string(),
            label: "USB".into(),
            display_name: "USB".into(),
            filesystem: "FAT32".into(),
            total_bytes: 1_000_000_000,
            free_bytes: 900_000_000,
            used_bytes: 100_000_000,
            used_percent: 10.0,
            writable: true,
            device: "TEST".into(),
        };
        let root_str = fake_drive.root_path.clone();
        let res = organize_usb_folder_in(
            &root_str,
            "",
            "shuffle_derangement",
            true,
            &[fake_drive],
        )
        .unwrap();
        assert_eq!(res.get("affected").and_then(|v| v.as_u64()), Some(6));
        assert_eq!(res.get("fixed_points").and_then(|v| v.as_u64()), Some(0));

        let mut after: Vec<String> = std::fs::read_dir(td.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.to_ascii_lowercase().ends_with(".mp3"))
            .collect();
        after.sort();
        assert_eq!(after.len(), names.len());

        for (idx, (orig, cur)) in names.iter().zip(after.iter()).enumerate() {
            let orig_stem = strip_track_number_prefix(orig.trim_end_matches(".mp3"));
            let cur_stem = strip_track_number_prefix(cur.trim_end_matches(".mp3"));
            assert_ne!(orig_stem, cur_stem, "Track stayed at slot {idx}: {cur}");
        }
    }

    #[tokio::test]
    async fn test_batch_audio_convert_m4a_to_mp3_preserves_tags_and_replaces() {
        use crate::config::resolve_binary;
        use crate::jobs::{ConvertAudioRequest, JobManager};
        use crate::metadata::{apply_audio_metadata_sync, probe_media_tags, MetadataUpdate};
        use crate::usb::{natural_track_sort_key, UsbDriveInfo};

        assert!(natural_track_sort_key(std::path::Path::new("2 - B.mp3")) < natural_track_sort_key(std::path::Path::new("10 - J.mp3")));

        let Some(ffmpeg) = resolve_binary("ffmpeg") else {
            return;
        };

        let td = tempfile::tempdir().unwrap();
        let src = td.path().join("01 - Demo Song.m4a");
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1",
                "-c:a", "aac", "-b:a", "128k",
            ])
            .arg(&src)
            .status()
            .unwrap();
        assert!(status.success());

        // 1x1 PNG cover
        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
            0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
            0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00,
            0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
            0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
            0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        apply_audio_metadata_sync(
            &src,
            MetadataUpdate {
                title: Some("Convert Title".into()),
                artist: Some("Convert Artist".into()),
                album: Some("Convert Album".into()),
                cover_bytes: Some((png_bytes, "image/png".into())),
                ..Default::default()
            },
        )
        .unwrap();

        let fake_drive = UsbDriveInfo {
            id: "conv_test".into(),
            root_path: td.path().to_string_lossy().to_string(),
            label: "USB".into(),
            display_name: "USB".into(),
            filesystem: "FAT32".into(),
            total_bytes: 1_000_000_000,
            free_bytes: 900_000_000,
            used_bytes: 100_000_000,
            used_percent: 10.0,
            writable: true,
            device: "TEST".into(),
        };

        let mgr = JobManager::new();
        let job = mgr
            .create_convert_job_with_drives(
                ConvertAudioRequest {
                    scope: "usb".into(),
                    root: Some(fake_drive.root_path.clone()),
                    target_rel: Some("".into()),
                    paths: None,
                    target_format: "mp3".into(),
                    bitrate: 192,
                    delete_originals: true,
                    car_safe: true,
                    include_subfolders: false,
                },
                &[fake_drive],
            )
            .unwrap();

        let mut final_snap = job;
        for _ in 0..80 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if let Some(s) = mgr.get_job(&final_snap.job_id) {
                final_snap = s;
                if matches!(final_snap.status.as_str(), "completed" | "error" | "cancelled") {
                    break;
                }
            }
        }
        assert_eq!(final_snap.status, "completed", "Conversion failed: {:?}", final_snap.error);
        assert!(!src.exists(), "Original .m4a should be replaced when delete_originals=true");

        let mp3 = td.path().join("01 - Demo Song.mp3");
        assert!(mp3.is_file(), "Converted .mp3 missing");
        let tags = probe_media_tags(&mp3);
        assert_eq!(tags.title.as_deref(), Some("Convert Title"));
        assert_eq!(tags.artist.as_deref(), Some("Convert Artist"));
        assert_eq!(tags.album.as_deref(), Some("Convert Album"));
        assert!(tags.has_cover, "Embedded cover lost during conversion");
    }

    #[test]
    fn test_ytm_usb_video_detection_and_cover_dimensions() {
        use crate::metadata::probe_image_dimensions;
        use crate::ytmusic::{
            classify_usb_track_against_ytm, clean_query_parts, detect_local_video_signals,
            extract_track_number_prefix, YtmIdCheck, YtmSearchCandidate,
        };

        // Synthetic 16:9 PNG header (1280x720)
        let mut png_16_9 = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png_16_9.extend_from_slice(&13u32.to_be_bytes());
        png_16_9.extend_from_slice(b"IHDR");
        png_16_9.extend_from_slice(&1280u32.to_be_bytes());
        png_16_9.extend_from_slice(&720u32.to_be_bytes());
        assert_eq!(probe_image_dimensions(&png_16_9), Some((1280, 720)));

        // Synthetic 1:1 JPEG SOF0 header (600x600)
        let jpg_sq = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08,
            0x02, 0x58, // height = 600
            0x02, 0x58, // width = 600
            0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01,
        ];
        assert_eq!(probe_image_dimensions(&jpg_sq), Some((600, 600)));

        assert_eq!(extract_track_number_prefix("04 - Luis Fonsi - Despacito").as_deref(), Some("04 - "));
        assert_eq!(extract_track_number_prefix("Despacito"), None);

        let (qt, qa) = clean_query_parts(
            "04 - LuisFonsiVEVO - Despacito (Video Oficial)",
            None,
            None,
        );
        assert_eq!(qa, "Luis Fonsi");
        assert_eq!(qt, "Despacito");

        // Keeps real variants like (Remix)
        let (qt_r, qa_r) = clean_query_parts(
            "Despacito (Remix) (Official Video)",
            Some("Despacito (Remix) (Official Video)"),
            Some("Luis Fonsi"),
        );
        assert_eq!(qa_r, "Luis Fonsi");
        assert!(qt_r.to_lowercase().contains("remix"));

        let vid_sigs = detect_local_video_signals(
            "01 - Despacito (Video Oficial)",
            Some("Despacito (Video Oficial)"),
            Some("LuisFonsiVEVO"),
            Some((1280, 720)),
        );
        assert!(vid_sigs.iter().any(|(c, _)| c == "video_title_marker"));
        assert!(vid_sigs.iter().any(|(c, _)| c == "vevo_artist"));
        assert!(vid_sigs.iter().any(|(c, _)| c == "landscape_cover"));

        let matched = YtmSearchCandidate {
            video_id: "FXovf5dsRTw".into(),
            url: "https://music.youtube.com/watch?v=FXovf5dsRTw".into(),
            title: "Despacito".into(),
            artist: Some("Luis Fonsi".into()),
            album: Some("VIDA".into()),
            duration: Some(228),
            square_thumbnail: None,
            score: 0.96,
        };
        let (st, conf, reasons) = classify_usb_track_against_ytm(&vid_sigs, Some(281), None, Some(&matched));
        assert_eq!(st, "video_detected");
        assert_eq!(conf, "high");
        assert!(reasons.iter().any(|r| r.contains("+53s")));

        // Clean 1:1 track with matching duration -> already_official
        let clean_sigs = detect_local_video_signals("Despacito", Some("Despacito"), Some("Luis Fonsi"), Some((600, 600)));
        let (st2, _, _) = classify_usb_track_against_ytm(&clean_sigs, Some(229), None, Some(&matched));
        assert_eq!(st2, "already_official");

        // Embedded ATV ID short-circuits as already_official
        let atv_check = YtmIdCheck {
            video_id: "FXovf5dsRTw".into(),
            is_atv: true,
            title: Some("Despacito".into()),
            artist: Some("Luis Fonsi".into()),
            duration: Some(228),
            square_thumbnail: None,
            counterpart: None,
        };
        let (st3, _, _) = classify_usb_track_against_ytm(&vid_sigs, Some(281), Some(&atv_check), None);
        assert_eq!(st3, "already_official");

        // No match -> not_found
        let (st4, _, _) = classify_usb_track_against_ytm(&vid_sigs, Some(281), None, None);
        assert_eq!(st4, "not_found");
    }
}
