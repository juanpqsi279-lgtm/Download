use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader as StdBufReader, BufWriter as StdBufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast, Semaphore};
use uuid::Uuid;

pub(crate) async fn read_lossy_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    buf.clear();
    let n = reader.read_until(b'\n', buf).await?;
    if n == 0 {
        return Ok(None);
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    Ok(Some(String::from_utf8_lossy(buf).into_owned()))
}
use crate::config::{
    clean_windows_prefix, get_download_dir, hide_tokio_console_if_windows,
    is_cookie_extraction_error, resolve_binary, resolve_ytdlp_cookie_args, temp_downloads_dir,
};
use crate::media::{
    build_video_format_selector, extract_media_info, find_output_files, move_to_unique_destination,
    validate_url,
};
use crate::library::is_allowed_media_path;
use crate::metadata::{
    apply_audio_metadata_sync, extract_embedded_cover_only, inspect_audio_for_ytm_scan,
    is_audio_ext, probe_media_tags, resolve_cover_input, MetadataUpdate,
};
use crate::usb::{
    assert_path_in_usb_drives, get_next_usb_track_number, is_ignored_entry, list_usb_drives,
    resolve_usb_drive, resolve_usb_drive_in, resolve_usb_rel_path, resolve_usb_rel_path_in,
    sanitize_usb_name, strip_track_number_prefix, UsbDriveInfo,
};

#[derive(Debug, Clone, Deserialize)]
pub struct PlaylistTrackTarget {
    pub index: u32,
    pub url: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub mode: String,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default = "default_container", deserialize_with = "de_container")]
    pub container: String,
    #[serde(default = "default_audio_format", deserialize_with = "de_audio_format")]
    pub audio_format: String,
    #[serde(default = "default_bitrate", deserialize_with = "de_audio_bitrate")]
    pub audio_bitrate: u32,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub embed_metadata: bool,
    #[serde(default)]
    pub title_hint: Option<String>,
    #[serde(default, deserialize_with = "de_bool_false")]
    pub is_playlist: bool,
    #[serde(default)]
    pub playlist_items: Option<Vec<u32>>,
    #[serde(default)]
    pub playlist_urls: Option<Vec<PlaylistTrackTarget>>,
    #[serde(default)]
    pub usb_drive_root: Option<String>,
    #[serde(default)]
    pub usb_target_rel: Option<String>,
    #[serde(default, deserialize_with = "de_bool_false")]
    pub usb_car_safe: bool,
    #[serde(default, deserialize_with = "de_bool_false")]
    pub usb_numbering: bool,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub usb_create_playlist_folder: bool,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub prefer_ytmusic_audio: bool,
}

fn default_container() -> String { "mp4".into() }
fn default_audio_format() -> String { "mp3".into() }
fn default_bitrate() -> u32 { 192 }
fn default_true() -> bool { true }

fn de_container<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.trim().is_empty()).unwrap_or_else(default_container))
}
fn de_audio_format<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.trim().is_empty()).unwrap_or_else(default_audio_format))
}
fn de_audio_bitrate<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(Option::<u32>::deserialize(d)?.unwrap_or_else(default_bitrate))
}
fn de_bool_false<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(false))
}
fn de_bool_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(true))
}

#[derive(Debug, Clone, Serialize)]
pub struct JobStatusResponse {
    pub job_id: String,
    pub status: String,
    pub stage: String,
    pub percent: f64,
    pub speed: Option<f64>,
    pub eta: Option<i64>,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub filename: Option<String>,
    pub filesize: Option<u64>,
    pub saved_path: Option<String>,
    pub title: Option<String>,
    pub mode: String,
    pub quality_label: String,
    pub error: Option<String>,
    pub created_at: f64,
    pub is_playlist: bool,
    pub completed_items: usize,
    pub total_items: usize,
}

pub struct JobRecord {
    pub snapshot: JobStatusResponse,
    pub output_path: Option<PathBuf>,
    pub cancel_flag: Arc<AtomicBool>,
    pub tx: broadcast::Sender<JobStatusResponse>,
}

pub struct YtmScanRecord {
    pub snapshot: UsbYtmScanSnapshot,
    pub cancel_flag: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub struct JobManager {
    jobs: Arc<Mutex<HashMap<String, JobRecord>>>,
    ytm_scans: Arc<Mutex<HashMap<String, YtmScanRecord>>>,
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn format_quality_label(req: &DownloadRequest) -> String {
    if req.mode == "video" {
        let res = req.height.map(|h| format!("{h}p")).unwrap_or_else(|| "Mejor".into());
        format!("{res} · {}", req.container.to_ascii_uppercase())
    } else if matches!(req.audio_format.as_str(), "flac" | "wav") {
        format!("{} · Sin pérdida", req.audio_format.to_ascii_uppercase())
    } else {
        format!("{} · {} kbps", req.audio_format.to_ascii_uppercase(), req.audio_bitrate)
    }
}

impl JobManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_job(&self, raw_req: DownloadRequest) -> Result<JobStatusResponse, String> {
        let cleaned_url = validate_url(&raw_req.url)?;
        let mut req = raw_req;
        req.url = cleaned_url;

        let job_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let job_dir = if let Some(usb_root) = req.usb_drive_root.as_deref().filter(|s| !s.trim().is_empty()) {
            let drive = resolve_usb_drive(usb_root)?;
            if !drive.writable {
                return Err("PERMISSION:La memoria USB está protegida contra escritura.".into());
            }
            if drive.free_bytes < 15 * 1024 * 1024 {
                return Err("La memoria USB tiene menos de 15 MB libres.".into());
            }
            resolve_usb_rel_path(&drive.root_path, req.usb_target_rel.as_deref().unwrap_or(""))?;
            temp_downloads_dir().join("usb_buf").join(&job_id)
        } else {
            temp_downloads_dir().join(&job_id)
        };

        fs::create_dir_all(&job_dir).map_err(|e| e.to_string())?;
        let total_items = if req.is_playlist {
            req.playlist_urls
                .as_ref()
                .map(|v| v.len())
                .filter(|&n| n > 0)
                .or_else(|| req.playlist_items.as_ref().map(|v| v.len()))
                .unwrap_or(1)
                .max(1)
        } else {
            1
        };

        let snapshot = JobStatusResponse {
            job_id: job_id.clone(),
            status: "queued".into(),
            stage: "En cola...".into(),
            percent: 0.0,
            speed: None,
            eta: None,
            downloaded_bytes: None,
            total_bytes: None,
            filename: None,
            filesize: None,
            saved_path: None,
            title: req.title_hint.clone(),
            mode: req.mode.clone(),
            quality_label: format_quality_label(&req),
            error: None,
            created_at: now_secs(),
            is_playlist: req.is_playlist,
            completed_items: 0,
            total_items,
        };

        let (tx, _rx) = broadcast::channel(256);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(
                job_id.clone(),
                JobRecord {
                    snapshot: snapshot.clone(),
                    output_path: None,
                    cancel_flag: cancel_flag.clone(),
                    tx,
                },
            );
        }

        let manager = self.clone();
        let jid = job_id.clone();
        tokio::spawn(async move {
            manager.run_job(jid, req, job_dir, cancel_flag).await;
        });

        Ok(snapshot)
    }

    pub fn get_job(&self, job_id: &str) -> Option<JobStatusResponse> {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(job_id).map(|r| r.snapshot.clone())
    }

    pub fn list_recent_jobs(&self, limit: usize) -> Vec<JobStatusResponse> {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut all: Vec<JobStatusResponse> = guard.values().map(|r| r.snapshot.clone()).collect();
        all.sort_by(|a, b| b.created_at.partial_cmp(&a.created_at).unwrap_or(std::cmp::Ordering::Equal));
        all.truncate(limit);
        all
    }

    pub fn subscribe(&self, job_id: &str) -> Option<(JobStatusResponse, broadcast::Receiver<JobStatusResponse>)> {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let rec = guard.get(job_id)?;
        Some((rec.snapshot.clone(), rec.tx.subscribe()))
    }

    pub fn cancel_job(&self, job_id: &str) -> Option<JobStatusResponse> {
        let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let rec = guard.get_mut(job_id)?;
        if matches!(rec.snapshot.status.as_str(), "completed" | "error" | "cancelled") {
            return Some(rec.snapshot.clone());
        }
        rec.cancel_flag.store(true, Ordering::SeqCst);
        rec.snapshot.stage = "Cancelando descarga...".into();
        let snap = rec.snapshot.clone();
        let _ = rec.tx.send(snap.clone());
        Some(snap)
    }

    pub fn is_known_saved_file(&self, candidate: &Path) -> bool {
        let Ok(res) = candidate.canonicalize() else {
            return false;
        };
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        guard.values().any(|r| {
            r.output_path
                .as_ref()
                .and_then(|p| p.canonicalize().ok())
                .map(|p| p == res)
                .unwrap_or(false)
        })
    }

    fn update_job(&self, job_id: &str, f: impl FnOnce(&mut JobRecord)) {
        let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = guard.get_mut(job_id) {
            f(rec);
            let _ = rec.tx.send(rec.snapshot.clone());
        }
    }

    async fn run_usb_turbo_job(
        &self,
        job_id: String,
        req: DownloadRequest,
        job_dir: PathBuf,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let Some(ytdlp) = resolve_binary("yt-dlp") else {
            let _ = fs::remove_dir_all(&job_dir);
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error en la descarga".into();
                rec.snapshot.error = Some("yt-dlp no está disponible en el sistema.".into());
            });
            return;
        };

        let usb_setup: Result<(PathBuf, usize), String> = (|| {
            let drive = resolve_usb_drive(req.usb_drive_root.as_deref().unwrap_or(""))?;
            let base_dest = resolve_usb_rel_path(&drive.root_path, req.usb_target_rel.as_deref().unwrap_or(""))?;
            let dest_dir = if req.is_playlist && req.usb_create_playlist_folder {
                let fname = sanitize_usb_name(
                    req.title_hint.as_deref().unwrap_or("Playlist"),
                    true,
                    req.usb_car_safe,
                    80,
                );
                base_dest.join(fname)
            } else {
                base_dest
            };
            fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
            let next_num = if req.usb_numbering {
                get_next_usb_track_number(&dest_dir)
            } else {
                0
            };
            Ok((dest_dir, next_num))
        })();

        let (dest_dir, base_next_num) = match usb_setup {
            Ok(v) => v,
            Err(err) => {
                let _ = fs::remove_dir_all(&job_dir);
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "error".into();
                    rec.snapshot.stage = "Error grabando en USB".into();
                    rec.snapshot.error = Some(err);
                });
                return;
            }
        };

        let tracks: Vec<(usize, String, Option<String>)> = if !req.is_playlist {
            vec![(0, req.url.clone(), req.title_hint.clone())]
        } else {
            let mut from_client: Vec<PlaylistTrackTarget> = req
                .playlist_urls
                .clone()
                .unwrap_or_default()
                .into_iter()
                .filter(|t| {
                    let u = t.url.trim();
                    u.starts_with("http://") || u.starts_with("https://")
                })
                .collect();
            from_client.sort_by_key(|t| t.index);

            if !from_client.is_empty() {
                from_client
                    .into_iter()
                    .enumerate()
                    .map(|(slot_idx, t)| (slot_idx, t.url, t.title))
                    .collect()
            } else {
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "downloading".into();
                    rec.snapshot.stage = "Obteniendo pistas de la playlist...".into();
                });
                match extract_media_info(&req.url, "playlist").await {
                    Ok(info) => {
                        let wanted: Option<HashSet<u32>> = req
                            .playlist_items
                            .as_ref()
                            .filter(|v| !v.is_empty())
                            .map(|v| v.iter().copied().collect());
                        let mut filtered: Vec<(usize, String, Option<String>)> = info
                            .playlist_entries
                            .into_iter()
                            .filter(|e| {
                                wanted.as_ref().map(|w| w.contains(&e.index)).unwrap_or(true)
                            })
                            .filter_map(|e| {
                                let u = e.url?.trim().to_string();
                                if u.starts_with("http://") || u.starts_with("https://") {
                                    Some((e.title, u))
                                } else {
                                    None
                                }
                            })
                            .enumerate()
                            .map(|(slot_idx, (title, u))| (slot_idx, u, Some(title)))
                            .collect();
                        if filtered.is_empty() {
                            let _ = fs::remove_dir_all(&job_dir);
                            self.update_job(&job_id, |rec| {
                                rec.snapshot.status = "error".into();
                                rec.snapshot.stage = "Error en la descarga".into();
                                rec.snapshot.error = Some("No se encontraron pistas válidas en la playlist.".into());
                            });
                            return;
                        }
                        filtered.truncate(1000);
                        filtered
                    }
                    Err(err) => {
                        let _ = fs::remove_dir_all(&job_dir);
                        self.update_job(&job_id, |rec| {
                            rec.snapshot.status = "error".into();
                            rec.snapshot.stage = "Error analizando playlist".into();
                            rec.snapshot.error = Some(err);
                        });
                        return;
                    }
                }
            }
        };

        let total = tracks.len();
        let num_width = if base_next_num + total >= 100 { 3 } else { 2 };
        let concurrency = if total > 1 { total.min(4) } else { 1 };
        let deno_path = resolve_binary("deno");
        let ffmpeg_dir = resolve_binary("ffmpeg").and_then(|p| p.parent().map(Path::to_path_buf));
        let fmt_selector = build_usb_audio_format_selector(&req.audio_format);

        self.update_job(&job_id, |rec| {
            rec.snapshot.status = "downloading".into();
            rec.snapshot.total_items = total;
            rec.snapshot.completed_items = 0;
            rec.snapshot.stage = if total > 1 {
                format!("⚡ Iniciando descarga paralela de {total} pistas hacia USB...")
            } else {
                "Descargando pista hacia USB...".into()
            };
        });

        let sem = Arc::new(Semaphore::new(concurrency));
        let usb_write_lock = Arc::new(Mutex::new(()));
        let completed_count = Arc::new(AtomicUsize::new(0));
        let total_bytes_written = Arc::new(AtomicU64::new(0));
        let first_saved_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let last_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let fatal_usb_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let mut handles = Vec::with_capacity(total);
        for (slot_idx, track_url, track_title) in tracks {
            let sem = sem.clone();
            let manager = self.clone();
            let job_id = job_id.clone();
            let ytdlp = ytdlp.clone();
            let deno_path = deno_path.clone();
            let ffmpeg_dir = ffmpeg_dir.clone();
            let job_dir = job_dir.clone();
            let dest_dir = dest_dir.clone();
            let cancel_flag = cancel_flag.clone();
            let usb_write_lock = usb_write_lock.clone();
            let completed_count = completed_count.clone();
            let total_bytes_written = total_bytes_written.clone();
            let first_saved_path = first_saved_path.clone();
            let last_err = last_err.clone();
            let fatal_usb_error = fatal_usb_error.clone();
            let audio_format = req.audio_format.clone();
            let audio_bitrate = req.audio_bitrate;
            let embed_metadata = req.embed_metadata;
            let usb_car_safe = req.usb_car_safe;
            let usb_numbering = req.usb_numbering;
            let is_playlist = req.is_playlist;
            let prefer_ytmusic_audio = req.prefer_ytmusic_audio;

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }
                if fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                    return;
                }

                let track_dir = job_dir.join(format!("t_{slot_idx}"));
                if let Err(e) = fs::create_dir_all(&track_dir) {
                    *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.to_string());
                    return;
                }

                let mut effective_track_url = track_url.clone();
                if prefer_ytmusic_audio {
                    if let Some(resolved) =
                        crate::ytmusic::resolve_official_audio(&track_url, track_title.as_deref())
                            .await
                    {
                        effective_track_url = resolved.url;
                    }
                }

                let cookie_args = resolve_ytdlp_cookie_args();
                let mut exit_ok = false;
                let mut track_errs = Arc::new(Mutex::new(Vec::<String>::new()));

                for attempt in 0..2 {
                    if cancel_flag.load(Ordering::SeqCst)
                        || fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()).is_some()
                    {
                        let _ = fs::remove_dir_all(&track_dir);
                        return;
                    }
                    let use_cookies = attempt == 0 && !cookie_args.is_empty();
                    let mut cmd = tokio::process::Command::new(&ytdlp);
                    cmd.args([
                        "--newline",
                        "--no-warnings",
                        "--windows-filenames",
                        "--force-overwrites",
                        "--retries",
                        "3",
                        "--fragment-retries",
                        "3",
                        "--socket-timeout",
                        "25",
                        "--concurrent-fragments",
                        "4",
                        "--no-playlist",
                        "--progress-template",
                        "download:__EXCLAIM__%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.playlist_autonumber)s|%(info.n_entries)s|%(info.title)s",
                    ]);
                    if let Some(deno) = &deno_path {
                        cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
                    }
                    if let Some(ff) = &ffmpeg_dir {
                        cmd.args(["--ffmpeg-location", &ff.to_string_lossy()]);
                    }
                    if use_cookies {
                        cmd.args(&cookie_args);
                    }
                    cmd.args(["-o", &track_dir.join("%(title).90B.%(ext)s").to_string_lossy()]);
                    let q = if matches!(audio_format.as_str(), "flac" | "wav") {
                        "0".to_string()
                    } else {
                        format!("{audio_bitrate}K")
                    };
                    cmd.args([
                        "-f",
                        fmt_selector,
                        "-x",
                        "--audio-format",
                        &audio_format,
                        "--audio-quality",
                        &q,
                    ]);
                    if embed_metadata {
                        cmd.args(["--write-info-json", "--write-thumbnail"]);
                    }
                    cmd.arg(&effective_track_url)
                        .env("PYTHONUTF8", "1")
                        .env("PYTHONIOENCODING", "utf-8:replace")
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped());
                    hide_tokio_console_if_windows(&mut cmd);

                    let Ok(mut child) = cmd.spawn() else {
                        *last_err.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some("No se pudo iniciar yt-dlp.".into());
                        let _ = fs::remove_dir_all(&track_dir);
                        return;
                    };

                    let stdout = child.stdout.take();
                    let stderr = child.stderr.take();
                    track_errs = Arc::new(Mutex::new(Vec::<String>::new()));
                    let track_errs_clone = track_errs.clone();
                    let stderr_task = tokio::spawn(async move {
                        if let Some(se) = stderr {
                            let mut reader = BufReader::new(se);
                            let mut buf = Vec::new();
                            while let Ok(Some(line)) = read_lossy_line(&mut reader, &mut buf).await {
                                let t = line.trim().to_string();
                                if !t.is_empty() {
                                    track_errs_clone.lock().unwrap_or_else(|e| e.into_inner()).push(t);
                                }
                            }
                        }
                    });

                    let mut last_emit = Instant::now() - Duration::from_secs(1);
                    if let Some(so) = stdout {
                        let mut reader = BufReader::new(so);
                        let mut buf = Vec::new();
                        while let Ok(Some(line)) = read_lossy_line(&mut reader, &mut buf).await {
                            if cancel_flag.load(Ordering::SeqCst)
                                || fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()).is_some()
                            {
                                let _ = child.kill().await;
                                break;
                            }
                            if total == 1 {
                                if let Some(payload) = line.strip_prefix("__EXCLAIM__") {
                                    let cols: Vec<&str> = payload.splitn(8, '|').collect();
                                    if cols.len() >= 8 && last_emit.elapsed() >= Duration::from_millis(150) {
                                        last_emit = Instant::now();
                                        let dl = cols[0].parse::<u64>().ok();
                                        let tot = cols[1].parse::<u64>().ok().or_else(|| cols[2].parse::<u64>().ok());
                                        let speed = cols[3].parse::<f64>().ok();
                                        let eta = cols[4].parse::<f64>().ok().map(|e| e.round() as i64);
                                        let title_line = cols[7].trim();
                                        let item_pct = match (dl, tot) {
                                            (Some(d), Some(t)) if t > 0 => ((d as f64 / t as f64) * 92.0).clamp(0.0, 92.0),
                                            _ => 0.0,
                                        };
                                        manager.update_job(&job_id, |rec| {
                                            rec.snapshot.status = "downloading".into();
                                            rec.snapshot.downloaded_bytes = dl;
                                            rec.snapshot.total_bytes = tot;
                                            rec.snapshot.speed = speed;
                                            rec.snapshot.eta = eta;
                                            rec.snapshot.percent = item_pct;
                                            rec.snapshot.stage = "Descargando audio hacia USB...".into();
                                            if !title_line.is_empty() && title_line != "NA" {
                                                rec.snapshot.title = Some(title_line.to_string());
                                            }
                                        });
                                    }
                                } else if line.contains("[ExtractAudio]") {
                                    manager.update_job(&job_id, |rec| {
                                        rec.snapshot.status = "processing".into();
                                        rec.snapshot.percent = 94.0;
                                        rec.snapshot.stage = "Convirtiendo e incrustando metadatos...".into();
                                    });
                                }
                            }
                        }
                    }

                    let status = child.wait().await;
                    let _ = stderr_task.await;

                    if cancel_flag.load(Ordering::SeqCst)
                        || fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()).is_some()
                    {
                        let _ = fs::remove_dir_all(&track_dir);
                        return;
                    }

                    exit_ok = status.map(|s| s.success()).unwrap_or(false);
                    if exit_ok {
                        break;
                    }
                    let joined_err = track_errs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .join("\n");
                    if use_cookies && is_cookie_extraction_error(&joined_err) {
                        continue;
                    }
                    break;
                }

                if !exit_ok {
                    let g = track_errs.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(msg) = g.iter().rfind(|l| l.contains("ERROR:")).or_else(|| g.last()) {
                        *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
                    }
                    let _ = fs::remove_dir_all(&track_dir);
                    return;
                }

                let track_dir_b = track_dir.clone();
                let dest_dir_b = dest_dir.clone();
                let title_hint_b = track_title.clone();
                let usb_write_lock_b = usb_write_lock.clone();

                let blk: Result<(PathBuf, u64, String), String> = tokio::task::spawn_blocking(move || {
                    let found = find_output_files(&track_dir_b)?;
                    let audio_file = found
                        .into_iter()
                        .find(|p| {
                            p.extension()
                                .and_then(|s| s.to_str())
                                .map(is_audio_ext)
                                .unwrap_or(false)
                        })
                        .ok_or_else(|| "No se generó archivo de audio válido.".to_string())?;

                    let stem = audio_file
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("pista");
                    let clean_stem = strip_track_number_prefix(stem);
                    let ext = audio_file
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("mp3");

                    let mut display_title = title_hint_b.unwrap_or_else(|| clean_stem.clone());

                    if embed_metadata {
                        let entries: Vec<PathBuf> = fs::read_dir(&track_dir_b)
                            .into_iter()
                            .flatten()
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_file())
                            .collect();

                        let info_val = entries
                            .iter()
                            .find(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.ends_with(".info.json")).unwrap_or(false))
                            .and_then(|p| fs::read_to_string(p).ok())
                            .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
                            .unwrap_or(serde_json::Value::Null);

                        let thumb_exts: HashSet<&str> = ["jpg", "jpeg", "png", "webp"].into_iter().collect();
                        let cover_bytes = entries
                            .iter()
                            .find(|p| {
                                p.extension()
                                    .and_then(|s| s.to_str())
                                    .map(|e| thumb_exts.contains(e.to_ascii_lowercase().as_str()))
                                    .unwrap_or(false)
                            })
                            .and_then(|p| fs::read(p).ok().map(|b| (b, String::new())));

                        let upd = build_metadata_from_info_json(
                            &info_val,
                            &clean_stem,
                            if is_playlist { Some((slot_idx + 1, total)) } else { None },
                            cover_bytes,
                        );
                        if let Some(t) = &upd.title {
                            display_title = t.clone();
                        }
                        let _ = apply_audio_metadata_sync(&audio_file, upd);
                    }

                    let raw_name = if usb_numbering {
                        format!(
                            "{:0width$} - {clean_stem}.{ext}",
                            base_next_num + slot_idx,
                            width = num_width
                        )
                    } else {
                        format!("{clean_stem}.{ext}")
                    };
                    let clean_name = sanitize_usb_name(&raw_name, false, usb_car_safe, 80);

                    let _usb_guard = usb_write_lock_b.lock().unwrap_or_else(|e| e.into_inner());
                    let final_path = stream_copy_to_usb_unique(&audio_file, &dest_dir_b, &clean_name)
                        .map_err(|e| format!("USB_IO:{e}"))?;
                    let bytes_len = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
                    drop(_usb_guard);

                    let _ = fs::remove_dir_all(&track_dir_b);
                    Ok((final_path, bytes_len, display_title))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = fs::remove_dir_all(&track_dir);
                match blk {
                    Ok((dest_path, bytes_len, display_title)) => {
                        let done = completed_count.fetch_add(1, Ordering::SeqCst) + 1;
                        total_bytes_written.fetch_add(bytes_len, Ordering::SeqCst);
                        {
                            let mut f = first_saved_path.lock().unwrap_or_else(|e| e.into_inner());
                            if f.is_none() {
                                *f = Some(dest_path);
                            }
                        }
                        manager.update_job(&job_id, |rec| {
                            rec.snapshot.completed_items = done;
                            rec.snapshot.total_items = total;
                            rec.snapshot.percent = ((done as f64 / total as f64) * 100.0).min(99.5);
                            rec.snapshot.status = if done < total { "downloading".into() } else { "processing".into() };
                            rec.snapshot.stage = format!("⚡ {done}/{total} en USB · {display_title}");
                        });
                    }
                    Err(err) => {
                        if let Some(usb_err) = err.strip_prefix("USB_IO:") {
                            *fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(usb_err.to_string());
                        } else {
                            *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
                        }
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }

        let _ = fs::remove_dir_all(&job_dir);
        if let Some(parent) = job_dir.parent() {
            let _ = fs::remove_dir(parent);
        }

        let done = completed_count.load(Ordering::SeqCst);
        if cancel_flag.load(Ordering::SeqCst) {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "cancelled".into();
                rec.snapshot.stage = if done > 0 {
                    format!("Cancelado ({done} pistas ya grabadas en USB)")
                } else {
                    "Descarga cancelada".into()
                };
                rec.snapshot.speed = None;
                rec.snapshot.eta = None;
            });
            return;
        }

        if let Some(usb_err) = fatal_usb_error.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error grabando en USB".into();
                rec.snapshot.error = Some(usb_err);
            });
            return;
        }

        if done > 0 {
            let total_size = total_bytes_written.load(Ordering::SeqCst);
            let first = first_saved_path.lock().unwrap_or_else(|e| e.into_inner()).take();
            let ref_path = if req.is_playlist {
                dest_dir.clone()
            } else {
                first.unwrap_or_else(|| dest_dir.clone())
            };
            let fname = ref_path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let stage = if req.is_playlist {
                format!("⚡ ¡{done} pistas grabadas en USB ({fname})!")
            } else {
                "⚡ ¡Grabado directo en USB!".to_string()
            };
            let cleaned_saved = clean_windows_prefix(&ref_path);
            self.update_job(&job_id, |rec| {
                rec.output_path = Some(ref_path.clone());
                rec.snapshot.status = "completed".into();
                rec.snapshot.stage = stage;
                rec.snapshot.percent = 100.0;
                rec.snapshot.speed = None;
                rec.snapshot.eta = Some(0);
                rec.snapshot.filename = Some(fname);
                rec.snapshot.filesize = Some(total_size);
                rec.snapshot.saved_path = Some(cleaned_saved);
                rec.snapshot.completed_items = done;
                rec.snapshot.total_items = done;
            });
        } else {
            let msg = last_err
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap_or_else(|| "Error descargando el enlace hacia la USB.".into());
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error en la descarga".into();
                rec.snapshot.error = Some(msg);
            });
        }
    }

    async fn run_job(
        &self,
        job_id: String,
        req: DownloadRequest,
        job_dir: PathBuf,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let is_usb_job = req.usb_drive_root.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
        if is_usb_job {
            self.run_usb_turbo_job(job_id, req, job_dir, cancel_flag).await;
            return;
        }

        self.update_job(&job_id, |rec| {
            rec.snapshot.status = "downloading".into();
            rec.snapshot.stage = "Preparando descarga...".into();
        });

        let Some(ytdlp) = resolve_binary("yt-dlp") else {
            let _ = fs::remove_dir_all(&job_dir);
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error en la descarga".into();
                rec.snapshot.error = Some("yt-dlp no está disponible en el sistema.".into());
            });
            return;
        };

        let mut effective_url = req.url.clone();
        let mut batch_file_path: Option<PathBuf> = None;

        if req.mode == "audio" && req.prefer_ytmusic_audio {
            if req.is_playlist {
                if let Some(ref targets) = req.playlist_urls {
                    if !targets.is_empty() {
                        self.update_job(&job_id, |rec| {
                            rec.snapshot.status = "downloading".into();
                            rec.snapshot.stage =
                                "Resolviendo pistas oficiales de YouTube Music...".into();
                        });
                        let sem = Arc::new(Semaphore::new(4));
                        let mut sorted_targets = targets.clone();
                        sorted_targets.sort_by_key(|t| t.index);
                        let mut r_handles = Vec::with_capacity(sorted_targets.len());
                        for t in sorted_targets {
                            let sem = sem.clone();
                            let cf = cancel_flag.clone();
                            r_handles.push(tokio::spawn(async move {
                                let Ok(_permit) = sem.acquire_owned().await else {
                                    return t.url;
                                };
                                if cf.load(Ordering::SeqCst) {
                                    return t.url;
                                }
                                if let Some(res) = crate::ytmusic::resolve_official_audio(
                                    &t.url,
                                    t.title.as_deref(),
                                )
                                .await
                                {
                                    res.url
                                } else {
                                    t.url
                                }
                            }));
                        }
                        let mut resolved_urls = Vec::with_capacity(r_handles.len());
                        for h in r_handles {
                            if let Ok(u) = h.await {
                                resolved_urls.push(u);
                            }
                        }
                        if cancel_flag.load(Ordering::SeqCst) {
                            let _ = fs::remove_dir_all(&job_dir);
                            self.update_job(&job_id, |rec| {
                                rec.snapshot.status = "cancelled".into();
                                rec.snapshot.stage = "Descarga cancelada".into();
                                rec.snapshot.speed = None;
                                rec.snapshot.eta = None;
                            });
                            return;
                        }
                        if !resolved_urls.is_empty() {
                            let bf = job_dir.join("ytm_batch.txt");
                            if fs::write(&bf, resolved_urls.join("\n")).is_ok() {
                                batch_file_path = Some(bf);
                            }
                        }
                    }
                }
            } else {
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "downloading".into();
                    rec.snapshot.stage = "Buscando audio oficial de YouTube Music...".into();
                });
                if let Some(res) = crate::ytmusic::resolve_official_audio(
                    &req.url,
                    req.title_hint.as_deref(),
                )
                .await
                {
                    effective_url = res.url;
                }
            }
        }

        let cookie_args = resolve_ytdlp_cookie_args();
        let deno_bin = resolve_binary("deno");
        let ffmpeg_dir = resolve_binary("ffmpeg").and_then(|p| p.parent().map(Path::to_path_buf));

        let mut exit_ok = false;
        let mut err_buf = Arc::new(Mutex::new(Vec::<String>::new()));

        for attempt in 0..2 {
            let use_cookies = attempt == 0 && !cookie_args.is_empty();
            let mut cmd = tokio::process::Command::new(&ytdlp);
            cmd.args([
                "--newline",
                "--no-warnings",
                "--windows-filenames",
                "--force-overwrites",
                "--retries",
                "3",
                "--fragment-retries",
                "3",
                "--socket-timeout",
                "25",
                "--concurrent-fragments",
                "4",
                "--progress-template",
                "download:__EXCLAIM__%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.playlist_autonumber)s|%(info.n_entries)s|%(info.title)s",
            ]);
            if let Some(deno) = &deno_bin {
                cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
            }
            if let Some(dir) = &ffmpeg_dir {
                cmd.args(["--ffmpeg-location", &dir.to_string_lossy()]);
            }
            if use_cookies {
                cmd.args(&cookie_args);
            }

            if req.is_playlist {
                if let Some(bf) = &batch_file_path {
                    cmd.args([
                        "--no-playlist",
                        "--batch-file",
                        &bf.to_string_lossy(),
                        "--ignore-errors",
                        "--no-abort-on-error",
                    ]);
                } else {
                    cmd.args(["--yes-playlist", "--ignore-errors", "--no-abort-on-error"]);
                    let valid_items: Vec<u32> = req
                        .playlist_items
                        .as_ref()
                        .map(|items| {
                            items
                                .iter()
                                .copied()
                                .filter(|&i| (1..=1000).contains(&i))
                                .collect::<BTreeSet<u32>>()
                                .into_iter()
                                .collect()
                        })
                        .unwrap_or_default();
                    if !valid_items.is_empty() {
                        let s = valid_items.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
                        cmd.args(["--playlist-items", &s]);
                    } else {
                        cmd.args(["--playlist-items", "1-1000"]);
                    }
                }
                let tpl = "%(autonumber)02d - %(title).100B.%(ext)s";
                cmd.args(["-o", &job_dir.join(tpl).to_string_lossy()]);
            } else {
                cmd.arg("--no-playlist");
                let tpl = "%(title).120B.%(ext)s";
                cmd.args(["-o", &job_dir.join(tpl).to_string_lossy()]);
            }

            if req.mode == "video" {
                let sel = build_video_format_selector(req.height, &req.container);
                cmd.args(["-f", &sel, "--merge-output-format", &req.container]);
                if req.embed_metadata {
                    cmd.arg("--embed-metadata");
                }
            } else {
                let q = if matches!(req.audio_format.as_str(), "flac" | "wav") {
                    "0".to_string()
                } else {
                    format!("{}K", req.audio_bitrate)
                };
                let sel = build_usb_audio_format_selector(&req.audio_format);
                cmd.args(["-f", sel, "-x", "--audio-format", &req.audio_format, "--audio-quality", &q]);
                if req.embed_metadata {
                    cmd.args(["--write-thumbnail", "--embed-metadata"]);
                    if req.audio_format != "wav" {
                        cmd.arg("--embed-thumbnail");
                    }
                }
            }

            if batch_file_path.is_none() {
                cmd.arg(&effective_url);
            }
            cmd.env("PYTHONUTF8", "1")
                .env("PYTHONIOENCODING", "utf-8:replace")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            hide_tokio_console_if_windows(&mut cmd);

            let Ok(mut child) = cmd.spawn() else {
                let _ = fs::remove_dir_all(&job_dir);
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "error".into();
                    rec.snapshot.stage = "Error en la descarga".into();
                    rec.snapshot.error = Some("No se pudo iniciar yt-dlp.".into());
                });
                return;
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            err_buf = Arc::new(Mutex::new(Vec::<String>::new()));
            let err_buf_clone = err_buf.clone();

            let stderr_task = tokio::spawn(async move {
                if let Some(se) = stderr {
                    let mut reader = BufReader::new(se);
                    let mut buf = Vec::new();
                    while let Ok(Some(line)) = read_lossy_line(&mut reader, &mut buf).await {
                        let trimmed = line.trim().to_string();
                        if !trimmed.is_empty() {
                            let mut g = err_buf_clone.lock().unwrap_or_else(|e| e.into_inner());
                            g.push(trimmed);
                        }
                    }
                }
            });

            let mut last_emit = Instant::now() - Duration::from_secs(1);
            if let Some(so) = stdout {
                let mut reader = BufReader::new(so);
                let mut buf = Vec::new();
                while let Ok(Some(line)) = read_lossy_line(&mut reader, &mut buf).await {
                    if cancel_flag.load(Ordering::SeqCst) {
                        let _ = child.kill().await;
                        break;
                    }
                    if let Some(payload) = line.strip_prefix("__EXCLAIM__") {
                        let cols: Vec<&str> = payload.splitn(8, '|').collect();
                        if cols.len() >= 8 {
                            let dl = cols[0].parse::<u64>().ok();
                            let tot = cols[1].parse::<u64>().ok().or_else(|| cols[2].parse::<u64>().ok());
                            let speed = cols[3].parse::<f64>().ok();
                            let eta = cols[4].parse::<f64>().ok().map(|e| e.round() as i64);
                            let item_num = cols[5].parse::<usize>().ok().unwrap_or(1);
                            let n_entries = cols[6].parse::<usize>().ok().unwrap_or(1);
                            let title = cols[7].trim();
                            let item_pct = match (dl, tot) {
                                (Some(d), Some(t)) if t > 0 => ((d as f64 / t as f64) * 100.0).clamp(0.0, 99.0),
                                _ => 0.0,
                            };
                            if last_emit.elapsed() >= Duration::from_millis(150) {
                                last_emit = Instant::now();
                                self.update_job(&job_id, |rec| {
                                    rec.snapshot.status = "downloading".into();
                                    rec.snapshot.downloaded_bytes = dl;
                                    rec.snapshot.total_bytes = tot;
                                    rec.snapshot.speed = speed;
                                    rec.snapshot.eta = eta;
                                    if req.is_playlist {
                                        let total_items = n_entries.max(rec.snapshot.total_items).max(item_num);
                                        rec.snapshot.total_items = total_items;
                                        rec.snapshot.completed_items = item_num.saturating_sub(1);
                                        rec.snapshot.percent = (((item_num.saturating_sub(1) as f64) + item_pct / 100.0) / (total_items as f64) * 100.0).min(99.0);
                                        rec.snapshot.stage = if !title.is_empty() && title != "NA" {
                                            format!("Elemento {item_num} de {total_items} · {title}")
                                        } else {
                                            format!("Elemento {item_num} de {total_items}")
                                        };
                                    } else {
                                        rec.snapshot.percent = item_pct;
                                        rec.snapshot.stage = if req.mode == "video" { "Descargando video y audio...".into() } else { "Descargando audio...".into() };
                                        if !title.is_empty() && title != "NA" {
                                            rec.snapshot.title = Some(title.to_string());
                                        }
                                    }
                                });
                            }
                        }
                    } else if line.contains("[ExtractAudio]") || line.contains("[Merger]") {
                        last_emit = Instant::now();
                        self.update_job(&job_id, |rec| {
                            rec.snapshot.status = "processing".into();
                            if req.is_playlist {
                                rec.snapshot.stage = "Procesando pista con FFmpeg...".into();
                            } else {
                                rec.snapshot.percent = 99.0;
                                rec.snapshot.stage = "Procesando archivo con FFmpeg...".into();
                            }
                        });
                    }
                }
            }

            let status = child.wait().await;
            let _ = stderr_task.await;

            if cancel_flag.load(Ordering::SeqCst) {
                let _ = fs::remove_dir_all(&job_dir);
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "cancelled".into();
                    rec.snapshot.stage = "Descarga cancelada".into();
                    rec.snapshot.speed = None;
                    rec.snapshot.eta = None;
                });
                return;
            }

            exit_ok = status.map(|s| s.success()).unwrap_or(false);
            if exit_ok {
                break;
            }
            let joined_err = err_buf
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .join("\n");
            if use_cookies && is_cookie_extraction_error(&joined_err) {
                self.update_job(&job_id, |rec| {
                    rec.snapshot.stage = "Cookies bloqueadas; reintentando sin cookies...".into();
                });
                continue;
            }
            break;
        }

        if let Some(bf) = &batch_file_path {
            let _ = fs::remove_file(bf);
        }

        let found_files = find_output_files(&job_dir);
        let files = match found_files {
            Ok(f) if exit_ok || (req.is_playlist && !f.is_empty()) => f,
            _ => {
                let msg = {
                    let g = err_buf.lock().unwrap_or_else(|e| e.into_inner());
                    g.iter()
                        .rfind(|l| l.contains("ERROR:"))
                        .or_else(|| g.last())
                        .cloned()
                        .unwrap_or_else(|| "Error descargando el enlace.".into())
                };
                let _ = fs::remove_dir_all(&job_dir);
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "error".into();
                    rec.snapshot.stage = "Error en la descarga".into();
                    rec.snapshot.error = Some(msg);
                });
                return;
            }
        };

        self.update_job(&job_id, |rec| {
            rec.snapshot.status = "processing".into();
            rec.snapshot.stage = "Guardando en tu carpeta...".into();
        });

        let req_clone = req.clone();
        let job_dir_clone = job_dir.clone();

        let finalize_res: Result<(PathBuf, Vec<PathBuf>, String, String, u64), String> =
            tokio::task::spawn_blocking(move || {
                // Finalize WAV/audio embedded thumbnails via native Lofty before moving
                if req_clone.mode == "audio" && req_clone.embed_metadata {
                    let thumb_exts: HashSet<&str> = ["jpg", "jpeg", "png", "webp"].into_iter().collect();
                    let thumbs: Vec<PathBuf> = fs::read_dir(&job_dir_clone)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.is_file()
                                && thumb_exts.contains(
                                    p.extension()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("")
                                        .to_ascii_lowercase()
                                        .as_str(),
                                )
                        })
                        .collect();

                    for media in &files {
                        let ext = media.extension().and_then(|s| s.to_str()).unwrap_or("");
                        if !is_audio_ext(ext) {
                            continue;
                        }
                        let probed = probe_media_tags(media);
                        let matched_thumb = thumbs
                            .iter()
                            .find(|t| t.file_stem() == media.file_stem())
                            .or_else(|| if thumbs.len() == 1 && files.len() == 1 { Some(&thumbs[0]) } else { None });
                        if !probed.has_cover && matched_thumb.is_some() {
                            let cover = matched_thumb.and_then(|t| fs::read(t).ok().map(|b| (b, String::new())));
                            let upd = MetadataUpdate {
                                title: probed.title.or_else(|| {
                                    media.file_stem().and_then(|s| s.to_str()).map(strip_track_number_prefix)
                                }),
                                cover_bytes: cover,
                                ..Default::default()
                            };
                            let _ = apply_audio_metadata_sync(media, upd);
                        }
                    }
                    for t in thumbs {
                        let _ = fs::remove_file(t);
                    }
                }

                let dest_base = get_download_dir();
                let dest_dir = if req_clone.is_playlist {
                    let folder = sanitize_usb_name(
                        req_clone.title_hint.as_deref().unwrap_or("Playlist"),
                        true,
                        false,
                        80,
                    );
                    dest_base.join(folder)
                } else {
                    dest_base
                };

                let mut moved = Vec::new();
                for f in &files {
                    moved.push(move_to_unique_destination(f, &dest_dir)?);
                }
                let _ = fs::remove_dir_all(&job_dir_clone);

                let total_size: u64 = moved.iter().filter_map(|p| fs::metadata(p).ok().map(|m| m.len())).sum();
                let ref_path = if req_clone.is_playlist {
                    dest_dir
                } else {
                    moved.first().cloned().unwrap_or(dest_dir)
                };
                let fname = ref_path.file_name().unwrap_or_default().to_string_lossy().to_string();
                Ok((ref_path, moved, fname, "¡Guardado en tu carpeta!".to_string(), total_size))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);

        match finalize_res {
            Ok((ref_path, moved, fname, stage, total_size)) => {
                let count = moved.len();
                let cleaned_saved = clean_windows_prefix(&ref_path);
                self.update_job(&job_id, |rec| {
                    rec.output_path = Some(ref_path.clone());
                    rec.snapshot.status = "completed".into();
                    rec.snapshot.stage = stage;
                    rec.snapshot.percent = 100.0;
                    rec.snapshot.speed = None;
                    rec.snapshot.eta = Some(0);
                    rec.snapshot.filename = Some(fname);
                    rec.snapshot.filesize = Some(total_size);
                    rec.snapshot.saved_path = Some(cleaned_saved);
                    rec.snapshot.completed_items = count;
                    rec.snapshot.total_items = count;
                });
            }
            Err(err) => {
                let _ = fs::remove_dir_all(&job_dir);
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "error".into();
                    rec.snapshot.stage = "Error guardando descarga".into();
                    rec.snapshot.error = Some(err);
                });
            }
        }
    }

    pub fn create_convert_job(&self, req: ConvertAudioRequest) -> Result<JobStatusResponse, String> {
        let drives = list_usb_drives();
        self.create_convert_job_with_drives(req, &drives)
    }

    pub fn create_convert_job_with_drives(
        &self,
        req: ConvertAudioRequest,
        drives: &[UsbDriveInfo],
    ) -> Result<JobStatusResponse, String> {
        let target_fmt = req.target_format.trim().to_ascii_lowercase();
        if !matches!(target_fmt.as_str(), "mp3" | "m4a" | "opus" | "flac" | "wav") {
            return Err(format!("Formato de destino no soportado: {target_fmt}"));
        }
        let fmt_upper = target_fmt.to_ascii_uppercase();
        let ffmpeg = resolve_binary("ffmpeg")
            .ok_or_else(|| "FFmpeg no está disponible para convertir archivos.".to_string())?;
        let scope = req.scope.trim().to_ascii_lowercase();
        if scope != "usb" && scope != "library" {
            return Err("Ámbito de conversión inválido (usa 'usb' o 'library').".into());
        }
        let bitrate = if matches!(req.bitrate, 96 | 128 | 192 | 256 | 320) {
            req.bitrate
        } else {
            192
        };

        let mut candidates: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut push_unique = |p: PathBuf| {
            let key = clean_windows_prefix(&p).to_ascii_lowercase();
            if seen.insert(key) {
                candidates.push(p);
            }
        };

        let (label_root, dest_drive_root) = if scope == "usb" {
            let usb_root = req
                .root
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Debes seleccionar una unidad USB.".to_string())?;
            let drive = resolve_usb_drive_in(usb_root, drives)?;
            if !drive.writable {
                return Err("PERMISSION:La memoria USB está protegida contra escritura.".into());
            }
            if let Some(paths) = req.paths.as_ref().filter(|v| !v.is_empty()) {
                for raw in paths {
                    let res = assert_path_in_usb_drives(Path::new(raw), &drive.root_path, false, drives)?;
                    if res.is_file()
                        && is_audio_ext(res.extension().and_then(|s| s.to_str()).unwrap_or(""))
                    {
                        push_unique(res);
                    }
                }
            } else {
                let target_dir = resolve_usb_rel_path_in(
                    &drive.root_path,
                    req.target_rel.as_deref().unwrap_or(""),
                    drives,
                )?;
                if !target_dir.is_dir() {
                    return Err("NOTFOUND:La carpeta seleccionada no existe en la USB.".into());
                }
                if req.include_subfolders {
                    for entry in walkdir::WalkDir::new(&target_dir)
                        .follow_links(false)
                        .into_iter()
                        .filter_entry(|e| {
                            if e.depth() == 0 {
                                return true;
                            }
                            !is_ignored_entry(&e.file_name().to_string_lossy())
                        })
                        .flatten()
                    {
                        let p = entry.path();
                        if p.is_file()
                            && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                        {
                            if let Ok(res) = assert_path_in_usb_drives(p, &drive.root_path, false, drives) {
                                push_unique(res);
                            }
                        }
                    }
                } else {
                    for entry in fs::read_dir(&target_dir).map_err(|e| e.to_string())?.flatten() {
                        let p = entry.path();
                        if p.is_file()
                            && !is_ignored_entry(&entry.file_name().to_string_lossy())
                            && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                        {
                            if let Ok(res) = assert_path_in_usb_drives(&p, &drive.root_path, false, drives) {
                                push_unique(res);
                            }
                        }
                    }
                }
            }
            (drive.display_name.clone(), Some(drive.root_path))
        } else {
            let paths = req
                .paths
                .as_ref()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| "No se indicaron archivos para convertir.".to_string())?;
            for raw in paths {
                let p = PathBuf::from(raw);
                if is_allowed_media_path(&p)
                    && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                {
                    if let Ok(res) = p.canonicalize() {
                        push_unique(res);
                    }
                }
            }
            ("Biblioteca".to_string(), None)
        };

        let mut to_convert = Vec::new();
        let mut skipped = 0usize;
        for src in candidates {
            let ext = src
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == target_fmt {
                skipped += 1;
            } else {
                to_convert.push(src);
            }
        }

        let job_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let quality_label = if matches!(target_fmt.as_str(), "flac" | "wav") {
            format!("Convertir → {fmt_upper} (Sin pérdida)")
        } else {
            format!("Convertir → {fmt_upper} ({bitrate} kbps)")
        };
        let total = to_convert.len();
        let (tx, _rx) = broadcast::channel(256);
        let cancel_flag = Arc::new(AtomicBool::new(false));

        if total == 0 {
            let stage = if skipped > 0 {
                format!("Todas las pistas ({skipped}) ya están en formato {fmt_upper}.")
            } else {
                "No se encontraron pistas de audio válidas para convertir.".into()
            };
            let snapshot = JobStatusResponse {
                job_id: job_id.clone(),
                status: "completed".into(),
                stage,
                percent: 100.0,
                speed: None,
                eta: Some(0),
                downloaded_bytes: None,
                total_bytes: None,
                filename: None,
                filesize: None,
                saved_path: dest_drive_root.clone(),
                title: Some(format!("Conversión → {fmt_upper}")),
                mode: "audio".into(),
                quality_label,
                error: None,
                created_at: now_secs(),
                is_playlist: skipped > 1,
                completed_items: 0,
                total_items: 0,
            };
            let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(
                job_id.clone(),
                JobRecord {
                    snapshot: snapshot.clone(),
                    output_path: dest_drive_root.map(PathBuf::from),
                    cancel_flag,
                    tx,
                },
            );
            return Ok(snapshot);
        }

        let snapshot = JobStatusResponse {
            job_id: job_id.clone(),
            status: "downloading".into(),
            stage: format!("Preparando conversión de {total} pistas → {fmt_upper}..."),
            percent: 0.0,
            speed: None,
            eta: None,
            downloaded_bytes: None,
            total_bytes: None,
            filename: None,
            filesize: None,
            saved_path: dest_drive_root.clone(),
            title: Some(format!("Convertir {total} → {fmt_upper} ({label_root})")),
            mode: "audio".into(),
            quality_label,
            error: None,
            created_at: now_secs(),
            is_playlist: total > 1,
            completed_items: 0,
            total_items: total,
        };
        {
            let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(
                job_id.clone(),
                JobRecord {
                    snapshot: snapshot.clone(),
                    output_path: dest_drive_root.as_deref().map(PathBuf::from),
                    cancel_flag: cancel_flag.clone(),
                    tx,
                },
            );
        }

        let manager = self.clone();
        let job_id_bg = job_id.clone();
        let is_usb = scope == "usb";
        let delete_originals = req.delete_originals;
        let car_safe = req.car_safe;
        tokio::spawn(async move {
            manager
                .run_convert_job(
                    job_id_bg,
                    ffmpeg,
                    to_convert,
                    skipped,
                    target_fmt,
                    bitrate,
                    delete_originals,
                    car_safe,
                    is_usb,
                    dest_drive_root,
                    cancel_flag,
                )
                .await;
        });

        Ok(snapshot)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_convert_job(
        self,
        job_id: String,
        ffmpeg: PathBuf,
        files: Vec<PathBuf>,
        skipped: usize,
        target_fmt: String,
        bitrate: u32,
        delete_originals: bool,
        car_safe: bool,
        is_usb: bool,
        dest_drive_root: Option<String>,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let total = files.len();
        let fmt_upper = target_fmt.to_ascii_uppercase();
        let conv_dir = temp_downloads_dir().join(format!("conv_{job_id}"));
        if let Err(e) = fs::create_dir_all(&conv_dir) {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error preparando conversión".into();
                rec.snapshot.error = Some(e.to_string());
            });
            return;
        }

        let concurrency = total.min(4).max(1);
        let sem = Arc::new(Semaphore::new(concurrency));
        let dest_write_lock = Arc::new(Mutex::new(()));
        let done_ok = Arc::new(AtomicUsize::new(0));
        let done_fail = Arc::new(AtomicUsize::new(0));
        let total_bytes_written = Arc::new(AtomicU64::new(0));
        let first_written: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let last_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let mut handles = Vec::with_capacity(total);
        for (slot_idx, src) in files.into_iter().enumerate() {
            let sem = sem.clone();
            let manager = self.clone();
            let job_id = job_id.clone();
            let ffmpeg = ffmpeg.clone();
            let conv_dir = conv_dir.clone();
            let target_fmt = target_fmt.clone();
            let fmt_upper = fmt_upper.clone();
            let dest_write_lock = dest_write_lock.clone();
            let done_ok = done_ok.clone();
            let done_fail = done_fail.clone();
            let total_bytes_written = total_bytes_written.clone();
            let first_written = first_written.clone();
            let last_err = last_err.clone();
            let cancel_flag = cancel_flag.clone();

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }
                let src_name = src
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pista")
                    .to_string();
                let slot_dir = conv_dir.join(format!("c_{slot_idx}"));
                let _ = fs::create_dir_all(&slot_dir);
                let tmp_out = slot_dir.join(format!("out.{target_fmt}"));

                let src_probe = src.clone();
                let (probed_tags, cover_bytes) = tokio::task::spawn_blocking(move || {
                    let tags = probe_media_tags(&src_probe);
                    let cov = extract_embedded_cover_only(&src_probe);
                    (tags, cov)
                })
                .await
                .unwrap_or_default();

                let mut cmd = tokio::process::Command::new(&ffmpeg);
                cmd.args(["-y", "-loglevel", "error", "-i", &src.to_string_lossy(), "-vn", "-map_metadata", "0"]);
                match target_fmt.as_str() {
                    "mp3" => {
                        cmd.args([
                            "-c:a", "libmp3lame",
                            "-b:a", &format!("{bitrate}k"),
                            "-id3v2_version", "3",
                            "-write_id3v1", "1",
                        ]);
                    }
                    "m4a" => {
                        cmd.args([
                            "-c:a", "aac",
                            "-b:a", &format!("{bitrate}k"),
                            "-movflags", "+faststart",
                        ]);
                    }
                    "opus" => {
                        cmd.args(["-c:a", "libopus", "-b:a", &format!("{bitrate}k")]);
                    }
                    "flac" => {
                        cmd.args(["-c:a", "flac"]);
                    }
                    _ => {
                        cmd.args(["-c:a", "pcm_s16le"]);
                    }
                }
                cmd.arg(&tmp_out)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());
                hide_tokio_console_if_windows(&mut cmd);

                let ff_res = cmd.output().await;
                if cancel_flag.load(Ordering::SeqCst) {
                    let _ = fs::remove_dir_all(&slot_dir);
                    return;
                }
                let ok_ff = ff_res
                    .as_ref()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
                    && tmp_out.is_file()
                    && fs::metadata(&tmp_out).map(|m| m.len() > 0).unwrap_or(false);
                if !ok_ff {
                    let err_txt = ff_res
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("FFmpeg falló convirtiendo {src_name}."));
                    *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(err_txt);
                    let _ = fs::remove_dir_all(&slot_dir);
                    let f = done_fail.fetch_add(1, Ordering::SeqCst) + 1;
                    let ok_n = done_ok.load(Ordering::SeqCst);
                    let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                    manager.update_job(&job_id, |rec| {
                        rec.snapshot.completed_items = ok_n;
                        rec.snapshot.percent = pct;
                        rec.snapshot.stage = format!("Convirtiendo {} de {total} · {src_name} (error)", ok_n + f);
                    });
                    return;
                }

                let tmp_out_meta = tmp_out.clone();
                let src_for_meta = src.clone();
                let target_fmt_meta = target_fmt.clone();
                let dest_write_lock_b = dest_write_lock.clone();
                let write_res: Result<(PathBuf, u64), String> = tokio::task::spawn_blocking(move || {
                    let update = MetadataUpdate {
                        title: probed_tags.title,
                        artist: probed_tags.artist,
                        album: probed_tags.album,
                        year: probed_tags.year,
                        genre: probed_tags.genre,
                        track: probed_tags.track,
                        cover_bytes,
                        source_url: None,
                    };
                    let _ = apply_audio_metadata_sync(&tmp_out_meta, update);

                    let src_parent = src_for_meta
                        .parent()
                        .ok_or_else(|| "No se pudo resolver la carpeta origen.".to_string())?;
                    let stem = src_for_meta
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("pista");
                    let raw_name = format!("{stem}.{target_fmt_meta}");
                    let desired_name = if is_usb {
                        sanitize_usb_name(&raw_name, false, car_safe, 80)
                    } else {
                        raw_name
                    };

                    let _g = dest_write_lock_b.lock().unwrap_or_else(|e| e.into_inner());
                    let written = stream_copy_to_usb_unique(&tmp_out_meta, src_parent, &desired_name)?;
                    let written_len = fs::metadata(&written).map(|m| m.len()).unwrap_or(0);
                    if written_len == 0 {
                        let _ = fs::remove_file(&written);
                        return Err("El archivo convertido quedó vacío.".into());
                    }
                    if delete_originals && written != src_for_meta {
                        let _ = fs::remove_file(&src_for_meta);
                    }
                    Ok((written, written_len))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = fs::remove_dir_all(&slot_dir);

                match write_res {
                    Ok((written, sz)) => {
                        total_bytes_written.fetch_add(sz, Ordering::SeqCst);
                        {
                            let mut fw = first_written.lock().unwrap_or_else(|e| e.into_inner());
                            if fw.is_none() {
                                *fw = Some(written);
                            }
                        }
                        let ok_n = done_ok.fetch_add(1, Ordering::SeqCst) + 1;
                        let f = done_fail.load(Ordering::SeqCst);
                        let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                        manager.update_job(&job_id, |rec| {
                            rec.snapshot.completed_items = ok_n;
                            rec.snapshot.percent = pct;
                            rec.snapshot.stage = format!("Convirtiendo {} de {total} · {src_name} → {fmt_upper}", ok_n + f);
                        });
                    }
                    Err(err) => {
                        *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
                        let f = done_fail.fetch_add(1, Ordering::SeqCst) + 1;
                        let ok_n = done_ok.load(Ordering::SeqCst);
                        let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                        manager.update_job(&job_id, |rec| {
                            rec.snapshot.completed_items = ok_n;
                            rec.snapshot.percent = pct;
                            rec.snapshot.stage = format!("Convirtiendo {} de {total} · {src_name} (error)", ok_n + f);
                        });
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }
        let _ = fs::remove_dir_all(&conv_dir);

        if cancel_flag.load(Ordering::SeqCst) {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "cancelled".into();
                rec.snapshot.stage = "Conversión cancelada".into();
            });
            return;
        }

        let ok_n = done_ok.load(Ordering::SeqCst);
        let fail_n = done_fail.load(Ordering::SeqCst);
        let bytes = total_bytes_written.load(Ordering::SeqCst);
        let saved_ref = first_written
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .or_else(|| dest_drive_root.as_deref().map(PathBuf::from));

        if ok_n == 0 && fail_n > 0 {
            let err_msg = last_err
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| "No se pudo convertir ningún archivo.".into());
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error en la conversión".into();
                rec.snapshot.error = Some(err_msg);
            });
            return;
        }

        let mut summary = format!("¡{ok_n} pista(s) convertidas a {fmt_upper}!");
        if skipped > 0 {
            summary.push_str(&format!(" ({skipped} omitidas, ya estaban en {fmt_upper})"));
        }
        if fail_n > 0 {
            summary.push_str(&format!(" · {fail_n} con error"));
        }

        self.update_job(&job_id, |rec| {
            rec.snapshot.status = "completed".into();
            rec.snapshot.stage = summary;
            rec.snapshot.percent = 100.0;
            rec.snapshot.eta = Some(0);
            rec.snapshot.completed_items = ok_n;
            rec.snapshot.filesize = Some(bytes);
            if let Some(p) = saved_ref.clone() {
                rec.snapshot.saved_path = Some(clean_windows_prefix(&p));
                rec.output_path = Some(p);
            }
        });
    }

    pub fn create_usb_ytm_scan(&self, req: UsbYtmScanRequest) -> Result<UsbYtmScanSnapshot, String> {
        let drives = list_usb_drives();
        self.create_usb_ytm_scan_in(req, &drives)
    }

    pub fn create_usb_ytm_scan_in(
        &self,
        req: UsbYtmScanRequest,
        drives: &[UsbDriveInfo],
    ) -> Result<UsbYtmScanSnapshot, String> {
        let drive = resolve_usb_drive_in(&req.root, drives)?;
        let mut candidates: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        let mut push_unique = |p: PathBuf| {
            let key = clean_windows_prefix(&p).to_ascii_lowercase();
            if seen.insert(key) {
                candidates.push(p);
            }
        };

        if let Some(paths) = req.paths.as_ref().filter(|v| !v.is_empty()) {
            for raw in paths {
                let p = PathBuf::from(raw);
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if p.is_file()
                    && !is_ignored_entry(fname)
                    && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                {
                    if let Ok(res) = assert_path_in_usb_drives(&p, &drive.root_path, false, drives) {
                        push_unique(res);
                    }
                }
            }
        } else {
            let target_dir = resolve_usb_rel_path_in(
                &drive.root_path,
                req.target_rel.as_deref().unwrap_or(""),
                drives,
            )?;
            if !target_dir.is_dir() {
                return Err("NOTFOUND:La carpeta seleccionada no existe en la USB.".into());
            }
            if req.include_subfolders {
                for entry in walkdir::WalkDir::new(&target_dir)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|e| {
                        let name = e.file_name().to_string_lossy();
                        !is_ignored_entry(&name)
                    })
                    .flatten()
                {
                    let p = entry.path();
                    if p.is_file()
                        && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                    {
                        if let Ok(res) = assert_path_in_usb_drives(p, &drive.root_path, false, drives) {
                            push_unique(res);
                        }
                    }
                }
            } else if let Ok(rd) = fs::read_dir(&target_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if p.is_file()
                        && !is_ignored_entry(fname)
                        && is_audio_ext(p.extension().and_then(|s| s.to_str()).unwrap_or(""))
                    {
                        if let Ok(res) = assert_path_in_usb_drives(&p, &drive.root_path, false, drives) {
                            push_unique(res);
                        }
                    }
                }
            }
        }

        candidates.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));

        let scan_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let total = candidates.len();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let snapshot = UsbYtmScanSnapshot {
            scan_id: scan_id.clone(),
            status: if total == 0 { "completed".into() } else { "scanning".into() },
            stage: if total == 0 {
                "No se encontraron pistas de audio en esta ubicación.".into()
            } else {
                format!("Escaneando 0 de {total} pistas...")
            },
            total,
            scanned: 0,
            detected_count: 0,
            official_count: 0,
            not_found_count: 0,
            items: Vec::new(),
            error: None,
        };

        {
            let mut guard = self.ytm_scans.lock().unwrap_or_else(|e| e.into_inner());
            if guard.len() >= 12 {
                let oldest_key = guard.keys().next().cloned();
                if let Some(k) = oldest_key {
                    guard.remove(&k);
                }
            }
            guard.insert(
                scan_id.clone(),
                YtmScanRecord {
                    snapshot: snapshot.clone(),
                    cancel_flag: cancel_flag.clone(),
                },
            );
        }

        if total > 0 {
            let manager = self.clone();
            let sid = scan_id.clone();
            let root_norm = drive.root_path.clone();
            tokio::spawn(async move {
                manager.run_usb_ytm_scan(sid, root_norm, candidates, cancel_flag).await;
            });
        }

        Ok(snapshot)
    }

    pub fn get_usb_ytm_scan(&self, scan_id: &str) -> Option<UsbYtmScanSnapshot> {
        let guard = self.ytm_scans.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(scan_id).map(|r| r.snapshot.clone())
    }

    pub fn cancel_usb_ytm_scan(&self, scan_id: &str) -> Option<UsbYtmScanSnapshot> {
        let mut guard = self.ytm_scans.lock().unwrap_or_else(|e| e.into_inner());
        let rec = guard.get_mut(scan_id)?;
        rec.cancel_flag.store(true, Ordering::SeqCst);
        if rec.snapshot.status == "scanning" {
            rec.snapshot.status = "cancelled".into();
            rec.snapshot.stage = "Escaneo detenido.".into();
        }
        Some(rec.snapshot.clone())
    }

    async fn run_usb_ytm_scan(
        self,
        scan_id: String,
        root_path: String,
        files: Vec<PathBuf>,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let total = files.len();
        let sem = Arc::new(Semaphore::new(6.min(total.max(1))));
        let root_pb = PathBuf::from(&root_path);

        let mut handles = Vec::with_capacity(total);
        for path in files {
            let sem = sem.clone();
            let manager = self.clone();
            let sid = scan_id.clone();
            let cancel_flag = cancel_flag.clone();
            let root_pb = root_pb.clone();

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }

                let p_clone = path.clone();
                let inspection = tokio::task::spawn_blocking(move || inspect_audio_for_ytm_scan(&p_clone))
                    .await
                    .unwrap_or_default();

                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }

                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pista")
                    .to_string();
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pista")
                    .to_string();
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let rel_path = path
                    .strip_prefix(&root_pb)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| file_name.clone());

                let local_dur = inspection.tags.duration.map(|d| d.round() as u64);
                let local_signals = crate::ytmusic::detect_local_video_signals(
                    &stem,
                    inspection.tags.title.as_deref(),
                    inspection.tags.artist.as_deref(),
                    inspection.cover_dims,
                );

                let embedded_check = if let Some(ref vid) = inspection.embedded_youtube_id {
                    crate::ytmusic::inspect_ytm_video_id(vid).await
                } else {
                    None
                };

                let matched = if let Some(ref chk) = embedded_check {
                    if chk.is_atv {
                        None
                    } else if let Some(ref cp) = chk.counterpart {
                        Some(cp.clone())
                    } else {
                        let (q_title, q_artist) = crate::ytmusic::clean_query_parts(
                            &stem,
                            chk.title.as_deref().or(inspection.tags.title.as_deref()),
                            chk.artist.as_deref().or(inspection.tags.artist.as_deref()),
                        );
                        crate::ytmusic::search_official_audio_by_metadata(
                            &q_title,
                            &q_artist,
                            chk.duration.or(local_dur),
                        )
                        .await
                    }
                } else {
                    let (q_title, q_artist) = crate::ytmusic::clean_query_parts(
                        &stem,
                        inspection.tags.title.as_deref(),
                        inspection.tags.artist.as_deref(),
                    );
                    crate::ytmusic::search_official_audio_by_metadata(&q_title, &q_artist, local_dur)
                        .await
                };

                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }

                let (status, confidence, reasons) = crate::ytmusic::classify_usb_track_against_ytm(
                    &local_signals,
                    local_dur,
                    embedded_check.as_ref(),
                    matched.as_ref(),
                );

                let item = UsbYtmScanItem {
                    path: clean_windows_prefix(&path),
                    rel_path,
                    filename: file_name.clone(),
                    ext,
                    title: inspection.tags.title,
                    artist: inspection.tags.artist,
                    duration: local_dur,
                    cover_width: inspection.cover_dims.map(|(w, _)| w),
                    cover_height: inspection.cover_dims.map(|(_, h)| h),
                    embedded_youtube_id: inspection.embedded_youtube_id,
                    status: status.clone(),
                    confidence,
                    reasons,
                    match_video_id: matched.as_ref().map(|m| m.video_id.clone()),
                    match_url: matched.as_ref().map(|m| m.url.clone()),
                    match_title: matched.as_ref().map(|m| m.title.clone()),
                    match_artist: matched.as_ref().and_then(|m| m.artist.clone()),
                    match_album: matched.as_ref().and_then(|m| m.album.clone()),
                    match_duration: matched.as_ref().and_then(|m| m.duration),
                    match_thumbnail: matched.as_ref().and_then(|m| m.square_thumbnail.clone()),
                    match_score: matched.as_ref().map(|m| (m.score * 100.0).round() / 100.0),
                };

                let mut guard = manager.ytm_scans.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rec) = guard.get_mut(&sid) {
                    rec.snapshot.scanned += 1;
                    match status.as_str() {
                        "video_detected" => rec.snapshot.detected_count += 1,
                        "already_official" => rec.snapshot.official_count += 1,
                        _ => rec.snapshot.not_found_count += 1,
                    }
                    rec.snapshot.stage = format!(
                        "Escaneando {} de {total} · {file_name}",
                        rec.snapshot.scanned
                    );
                    rec.snapshot.items.push(item);
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }

        let mut guard = self.ytm_scans.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = guard.get_mut(&scan_id) {
            if cancel_flag.load(Ordering::SeqCst) {
                rec.snapshot.status = "cancelled".into();
                rec.snapshot.stage = format!(
                    "Escaneo detenido ({}/{} revisadas · {} videos detectados).",
                    rec.snapshot.scanned, total, rec.snapshot.detected_count
                );
            } else {
                rec.snapshot.items.sort_by(|a, b| {
                    let rank = |s: &str| match s {
                        "video_detected" => 0,
                        "not_found" => 1,
                        _ => 2,
                    };
                    rank(&a.status)
                        .cmp(&rank(&b.status))
                        .then_with(|| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()))
                });
                rec.snapshot.status = "completed".into();
                rec.snapshot.stage = format!(
                    "Listo: {} video(s) detectados · {} ya oficiales · {} sin coincidencia.",
                    rec.snapshot.detected_count,
                    rec.snapshot.official_count,
                    rec.snapshot.not_found_count
                );
            }
        }
    }

    pub fn create_usb_ytm_replace_job(
        &self,
        req: UsbYtmReplaceRequest,
    ) -> Result<JobStatusResponse, String> {
        let drives = list_usb_drives();
        let drive = resolve_usb_drive_in(&req.root, &drives)?;
        if !drive.writable {
            return Err("PERMISSION:La memoria USB está protegida contra escritura.".into());
        }
        if req.items.is_empty() {
            return Err("No seleccionaste ninguna canción para reemplazar.".into());
        }
        let target_fmt = req.audio_format.trim().to_ascii_lowercase();
        if !matches!(target_fmt.as_str(), "keep" | "mp3" | "m4a" | "opus" | "flac" | "wav") {
            return Err(format!("Formato no soportado: {target_fmt}"));
        }
        let bitrate = if matches!(req.audio_bitrate, 96 | 128 | 192 | 256 | 320) {
            req.audio_bitrate
        } else {
            192
        };

        let mut validated: Vec<(PathBuf, UsbYtmReplaceItem)> = Vec::new();
        for item in req.items {
            let p = PathBuf::from(&item.path);
            let resolved = assert_path_in_usb_drives(&p, &drive.root_path, false, &drives)?;
            if !resolved.is_file() {
                continue;
            }
            let url = validate_url(&item.ytm_url)?;
            if crate::ytmusic::extract_youtube_video_id(&url).is_none() {
                return Err(format!("URL de YouTube Music inválida: {url}"));
            }
            let mut clean_item = item;
            clean_item.ytm_url = url;
            validated.push((resolved, clean_item));
        }
        if validated.is_empty() {
            return Err("Los archivos seleccionados ya no existen en la USB.".into());
        }

        let job_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let total = validated.len();
        let quality_label = if target_fmt == "keep" {
            format!("YT Music oficial · Formato original ({bitrate} kbps)")
        } else if matches!(target_fmt.as_str(), "flac" | "wav") {
            format!("YT Music oficial → {} (Sin pérdida)", target_fmt.to_ascii_uppercase())
        } else {
            format!("YT Music oficial → {} ({bitrate} kbps)", target_fmt.to_ascii_uppercase())
        };
        let (tx, _rx) = broadcast::channel(256);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let snapshot = JobStatusResponse {
            job_id: job_id.clone(),
            status: "downloading".into(),
            stage: format!("Preparando reemplazo de {total} canción(es) con YT Music oficial..."),
            percent: 0.0,
            speed: None,
            eta: None,
            downloaded_bytes: None,
            total_bytes: None,
            filename: None,
            filesize: None,
            saved_path: Some(drive.root_path.clone()),
            title: Some(format!("YT Music oficial ({total} pistas)")),
            mode: "audio".into(),
            quality_label,
            error: None,
            created_at: now_secs(),
            is_playlist: total > 1,
            completed_items: 0,
            total_items: total,
        };

        {
            let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(
                job_id.clone(),
                JobRecord {
                    snapshot: snapshot.clone(),
                    output_path: Some(PathBuf::from(&drive.root_path)),
                    cancel_flag: cancel_flag.clone(),
                    tx,
                },
            );
        }

        let manager = self.clone();
        let job_id_bg = job_id.clone();
        let root_str = drive.root_path.clone();
        let car_safe = req.car_safe;
        let preserve_numbering = req.preserve_numbering;
        tokio::spawn(async move {
            manager
                .run_usb_ytm_replace_job(
                    job_id_bg,
                    root_str,
                    validated,
                    target_fmt,
                    bitrate,
                    car_safe,
                    preserve_numbering,
                    cancel_flag,
                )
                .await;
        });

        Ok(snapshot)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_usb_ytm_replace_job(
        self,
        job_id: String,
        root_path: String,
        items: Vec<(PathBuf, UsbYtmReplaceItem)>,
        target_fmt: String,
        bitrate: u32,
        car_safe: bool,
        preserve_numbering: bool,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let Some(ytdlp) = resolve_binary("yt-dlp") else {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Falta yt-dlp".into();
                rec.snapshot.error = Some("No se encontró yt-dlp para descargar desde YouTube Music.".into());
            });
            return;
        };
        let deno_path = resolve_binary("deno");
        let ffmpeg_dir = resolve_binary("ffmpeg").and_then(|p| p.parent().map(Path::to_path_buf));
        let cookie_args = resolve_ytdlp_cookie_args();

        let total = items.len();
        let job_dir = temp_downloads_dir().join(format!("ytm_rep_{job_id}"));
        if let Err(e) = fs::create_dir_all(&job_dir) {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error preparando carpeta temporal".into();
                rec.snapshot.error = Some(e.to_string());
            });
            return;
        }

        let sem = Arc::new(Semaphore::new(4.min(total.max(1))));
        let usb_write_lock = Arc::new(Mutex::new(()));
        let done_ok = Arc::new(AtomicUsize::new(0));
        let done_fail = Arc::new(AtomicUsize::new(0));
        let total_bytes_written = Arc::new(AtomicU64::new(0));
        let first_written: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let last_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let mut handles = Vec::with_capacity(total);
        for (slot_idx, (src_path, item)) in items.into_iter().enumerate() {
            let sem = sem.clone();
            let manager = self.clone();
            let job_id = job_id.clone();
            let ytdlp = ytdlp.clone();
            let deno_path = deno_path.clone();
            let ffmpeg_dir = ffmpeg_dir.clone();
            let cookie_args = cookie_args.clone();
            let job_dir = job_dir.clone();
            let target_fmt = target_fmt.clone();
            let usb_write_lock = usb_write_lock.clone();
            let done_ok = done_ok.clone();
            let done_fail = done_fail.clone();
            let total_bytes_written = total_bytes_written.clone();
            let first_written = first_written.clone();
            let last_err = last_err.clone();
            let cancel_flag = cancel_flag.clone();

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                if cancel_flag.load(Ordering::SeqCst) {
                    return;
                }

                let orig_name = src_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pista")
                    .to_string();
                let orig_ext = src_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("mp3")
                    .to_ascii_lowercase();
                let out_ext = if target_fmt == "keep" {
                    if is_audio_ext(&orig_ext) { orig_ext.clone() } else { "mp3".into() }
                } else {
                    target_fmt.clone()
                };

                let slot_dir = job_dir.join(format!("r_{slot_idx}"));
                let _ = fs::create_dir_all(&slot_dir);
                let fmt_selector = build_usb_audio_format_selector(&out_ext);
                let q = if matches!(out_ext.as_str(), "flac" | "wav") {
                    "0".to_string()
                } else {
                    format!("{bitrate}K")
                };

                let mut exit_ok = false;
                let mut track_errs = Arc::new(Mutex::new(Vec::<String>::new()));

                for attempt in 0..2 {
                    if cancel_flag.load(Ordering::SeqCst) {
                        let _ = fs::remove_dir_all(&slot_dir);
                        return;
                    }
                    let use_cookies = attempt == 0 && !cookie_args.is_empty();
                    let mut cmd = tokio::process::Command::new(&ytdlp);
                    cmd.args([
                        "--newline",
                        "--no-warnings",
                        "--no-playlist",
                        "--windows-filenames",
                        "--force-overwrites",
                        "--retries",
                        "3",
                        "--fragment-retries",
                        "3",
                        "--socket-timeout",
                        "25",
                        "--concurrent-fragments",
                        "4",
                    ]);
                    if let Some(deno) = &deno_path {
                        cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
                    }
                    if let Some(ff) = &ffmpeg_dir {
                        cmd.args(["--ffmpeg-location", &ff.to_string_lossy()]);
                    }
                    if use_cookies {
                        cmd.args(&cookie_args);
                    }
                    cmd.args([
                        "-o",
                        &slot_dir.join("track.%(ext)s").to_string_lossy(),
                        "-f",
                        fmt_selector,
                        "-x",
                        "--audio-format",
                        &out_ext,
                        "--audio-quality",
                        &q,
                        "--write-info-json",
                        "--write-thumbnail",
                    ])
                    .arg(&item.ytm_url)
                    .env("PYTHONUTF8", "1")
                    .env("PYTHONIOENCODING", "utf-8:replace")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());
                    hide_tokio_console_if_windows(&mut cmd);

                    let Ok(mut child) = cmd.spawn() else {
                        *last_err.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some("No se pudo iniciar yt-dlp.".into());
                        let _ = fs::remove_dir_all(&slot_dir);
                        done_fail.fetch_add(1, Ordering::SeqCst);
                        return;
                    };

                    let stderr = child.stderr.take();
                    track_errs = Arc::new(Mutex::new(Vec::<String>::new()));
                    let te_clone = track_errs.clone();
                    let stderr_task = tokio::spawn(async move {
                        if let Some(se) = stderr {
                            let mut reader = BufReader::new(se);
                            let mut buf = Vec::new();
                            while let Ok(Some(line)) = read_lossy_line(&mut reader, &mut buf).await {
                                let t = line.trim().to_string();
                                if !t.is_empty() {
                                    te_clone.lock().unwrap_or_else(|e| e.into_inner()).push(t);
                                }
                            }
                        }
                    });

                    let status = child.wait().await;
                    let _ = stderr_task.await;
                    if cancel_flag.load(Ordering::SeqCst) {
                        let _ = fs::remove_dir_all(&slot_dir);
                        return;
                    }
                    exit_ok = status.map(|s| s.success()).unwrap_or(false);
                    if exit_ok {
                        break;
                    }
                    let joined = track_errs.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
                    if use_cookies && is_cookie_extraction_error(&joined) {
                        continue;
                    }
                    break;
                }

                if !exit_ok {
                    let g = track_errs.lock().unwrap_or_else(|e| e.into_inner());
                    let msg = g
                        .iter()
                        .rfind(|l| l.contains("ERROR:"))
                        .or_else(|| g.last())
                        .cloned()
                        .unwrap_or_else(|| format!("No se pudo descargar reemplazo para {orig_name}."));
                    *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                    let _ = fs::remove_dir_all(&slot_dir);
                    let f = done_fail.fetch_add(1, Ordering::SeqCst) + 1;
                    let ok_n = done_ok.load(Ordering::SeqCst);
                    let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                    manager.update_job(&job_id, |rec| {
                        rec.snapshot.completed_items = ok_n;
                        rec.snapshot.percent = pct;
                        rec.snapshot.stage = format!("Reemplazando {} de {total} · {orig_name} (error)", ok_n + f);
                    });
                    return;
                }

                let sq_cover = resolve_cover_input(item.ytm_thumbnail.as_deref(), None)
                    .await
                    .ok()
                    .flatten();

                let slot_dir_b = slot_dir.clone();
                let src_b = src_path.clone();
                let item_b = item.clone();
                let out_ext_b = out_ext.clone();
                let usb_lock_b = usb_write_lock.clone();

                let write_res: Result<(PathBuf, u64), String> = tokio::task::spawn_blocking(move || {
                    let found = find_output_files(&slot_dir_b)?;
                    let audio_file = found
                        .into_iter()
                        .find(|p| {
                            p.extension()
                                .and_then(|s| s.to_str())
                                .map(is_audio_ext)
                                .unwrap_or(false)
                        })
                        .ok_or_else(|| "No se generó archivo de audio válido.".to_string())?;

                    let entries: Vec<PathBuf> = fs::read_dir(&slot_dir_b)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_file())
                        .collect();
                    let info_val = entries
                        .iter()
                        .find(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| n.ends_with(".info.json"))
                                .unwrap_or(false)
                        })
                        .and_then(|p| fs::read_to_string(p).ok())
                        .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
                        .unwrap_or(serde_json::Value::Null);

                    let thumb_exts: HashSet<&str> = ["jpg", "jpeg", "png", "webp"].into_iter().collect();
                    let local_cover = sq_cover.or_else(|| {
                        entries
                            .iter()
                            .find(|p| {
                                p.extension()
                                    .and_then(|s| s.to_str())
                                    .map(|e| thumb_exts.contains(e.to_ascii_lowercase().as_str()))
                                    .unwrap_or(false)
                            })
                            .and_then(|p| fs::read(p).ok().map(|b| (b, String::new())))
                    });

                    let orig_stem = src_b.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
                    let old_tags = probe_media_tags(&src_b);
                    let mut upd = build_metadata_from_info_json(&info_val, orig_stem, None, local_cover);
                    if let Some(t) = item_b.ytm_title.as_deref().filter(|s| !s.trim().is_empty()) {
                        upd.title = Some(t.trim().to_string());
                    }
                    if let Some(a) = item_b.ytm_artist.as_deref().filter(|s| !s.trim().is_empty()) {
                        upd.artist = Some(a.trim().to_string());
                    }
                    if let Some(al) = item_b.ytm_album.as_deref().filter(|s| !s.trim().is_empty()) {
                        upd.album = Some(al.trim().to_string());
                    }
                    if upd.track.is_none() {
                        upd.track = old_tags.track;
                    }
                    upd.source_url = Some(item_b.ytm_url.clone());

                    let clean_title = upd
                        .title
                        .clone()
                        .unwrap_or_else(|| strip_track_number_prefix(orig_stem));
                    let clean_artist = upd.artist.clone().unwrap_or_default();
                    let _ = apply_audio_metadata_sync(&audio_file, upd);

                    let prefix = if preserve_numbering {
                        crate::ytmusic::extract_track_number_prefix(orig_stem).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let base_name = if !clean_artist.is_empty() && !clean_title.to_lowercase().contains(&clean_artist.to_lowercase()) {
                        format!("{prefix}{clean_artist} - {clean_title}.{out_ext_b}")
                    } else {
                        format!("{prefix}{clean_title}.{out_ext_b}")
                    };
                    let desired_name = sanitize_usb_name(&base_name, false, car_safe, 90);
                    let parent = src_b
                        .parent()
                        .ok_or_else(|| "No se pudo resolver la carpeta original.".to_string())?;

                    let _g = usb_lock_b.lock().unwrap_or_else(|e| e.into_inner());
                    let tmp_dest = parent.join(format!(".exclaim_ytm_{}.tmp.{out_ext_b}", Uuid::new_v4().simple()));
                    let copy_res: Result<u64, String> = (|| {
                        let sf = File::open(&audio_file).map_err(|e| e.to_string())?;
                        let df = File::create(&tmp_dest).map_err(|e| e.to_string())?;
                        let mut reader = StdBufReader::with_capacity(256 * 1024, sf);
                        let mut writer = StdBufWriter::with_capacity(256 * 1024, df);
                        let bytes = std::io::copy(&mut reader, &mut writer).map_err(|e| e.to_string())?;
                        writer.flush().map_err(|e| e.to_string())?;
                        Ok(bytes)
                    })();
                    let written_len = match copy_res {
                        Ok(n) if n > 0 => n,
                        Ok(_) => {
                            let _ = fs::remove_file(&tmp_dest);
                            return Err("El archivo descargado quedó vacío.".into());
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&tmp_dest);
                            return Err(e);
                        }
                    };

                    if src_b.exists() {
                        fs::remove_file(&src_b).map_err(|e| {
                            let _ = fs::remove_file(&tmp_dest);
                            format!("No se pudo reemplazar el archivo original: {e}")
                        })?;
                    }

                    let mut final_dest = parent.join(&desired_name);
                    if final_dest.exists() {
                        let np = Path::new(&desired_name);
                        let st = np.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
                        let ex = np.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
                        let mut idx = 1usize;
                        while parent.join(format!("{st} ({idx}){ex}")).exists() {
                            idx += 1;
                        }
                        final_dest = parent.join(format!("{st} ({idx}){ex}"));
                    }
                    fs::rename(&tmp_dest, &final_dest).map_err(|e| e.to_string())?;
                    Ok((final_dest, written_len))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = fs::remove_dir_all(&slot_dir);

                match write_res {
                    Ok((written, sz)) => {
                        total_bytes_written.fetch_add(sz, Ordering::SeqCst);
                        {
                            let mut fw = first_written.lock().unwrap_or_else(|e| e.into_inner());
                            if fw.is_none() {
                                *fw = Some(written);
                            }
                        }
                        let ok_n = done_ok.fetch_add(1, Ordering::SeqCst) + 1;
                        let f = done_fail.load(Ordering::SeqCst);
                        let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                        manager.update_job(&job_id, |rec| {
                            rec.snapshot.completed_items = ok_n;
                            rec.snapshot.percent = pct;
                            rec.snapshot.stage = format!("Reemplazando {} de {total} · {orig_name}", ok_n + f);
                        });
                    }
                    Err(err) => {
                        *last_err.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
                        let f = done_fail.fetch_add(1, Ordering::SeqCst) + 1;
                        let ok_n = done_ok.load(Ordering::SeqCst);
                        let pct = ((ok_n + f) as f64 / total as f64 * 100.0).min(99.0);
                        manager.update_job(&job_id, |rec| {
                            rec.snapshot.completed_items = ok_n;
                            rec.snapshot.percent = pct;
                            rec.snapshot.stage = format!("Reemplazando {} de {total} · {orig_name} (error)", ok_n + f);
                        });
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }
        let _ = fs::remove_dir_all(&job_dir);

        if cancel_flag.load(Ordering::SeqCst) {
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "cancelled".into();
                rec.snapshot.stage = "Reemplazo cancelado".into();
            });
            return;
        }

        let ok_n = done_ok.load(Ordering::SeqCst);
        let fail_n = done_fail.load(Ordering::SeqCst);
        let bytes = total_bytes_written.load(Ordering::SeqCst);
        let saved_ref = first_written
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| PathBuf::from(&root_path));

        if ok_n == 0 && fail_n > 0 {
            let err_msg = last_err
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| "No se pudo reemplazar ninguna canción.".into());
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "error".into();
                rec.snapshot.stage = "Error reemplazando canciones".into();
                rec.snapshot.error = Some(err_msg);
            });
            return;
        }

        let mut summary = format!("¡{ok_n} canción(es) actualizadas a YouTube Music oficial!");
        if fail_n > 0 {
            summary.push_str(&format!(" · {fail_n} con error"));
        }
        self.update_job(&job_id, |rec| {
            rec.snapshot.status = "completed".into();
            rec.snapshot.stage = summary;
            rec.snapshot.percent = 100.0;
            rec.snapshot.eta = Some(0);
            rec.snapshot.completed_items = ok_n;
            rec.snapshot.filesize = Some(bytes);
            rec.snapshot.saved_path = Some(clean_windows_prefix(&saved_ref));
            rec.output_path = Some(saved_ref);
        });
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsbYtmScanRequest {
    pub root: String,
    #[serde(default)]
    pub target_rel: Option<String>,
    #[serde(default)]
    pub paths: Option<Vec<String>>,
    #[serde(default)]
    pub include_subfolders: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsbYtmScanItem {
    pub path: String,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration: Option<u64>,
    pub cover_width: Option<u32>,
    pub cover_height: Option<u32>,
    pub embedded_youtube_id: Option<String>,
    pub status: String,
    pub confidence: String,
    pub reasons: Vec<String>,
    pub match_video_id: Option<String>,
    pub match_url: Option<String>,
    pub match_title: Option<String>,
    pub match_artist: Option<String>,
    pub match_album: Option<String>,
    pub match_duration: Option<u64>,
    pub match_thumbnail: Option<String>,
    pub match_score: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsbYtmScanSnapshot {
    pub scan_id: String,
    pub status: String,
    pub stage: String,
    pub total: usize,
    pub scanned: usize,
    pub detected_count: usize,
    pub official_count: usize,
    pub not_found_count: usize,
    pub items: Vec<UsbYtmScanItem>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsbYtmReplaceItem {
    pub path: String,
    pub ytm_url: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub ytm_video_id: Option<String>,
    #[serde(default)]
    pub ytm_title: Option<String>,
    #[serde(default)]
    pub ytm_artist: Option<String>,
    #[serde(default)]
    pub ytm_album: Option<String>,
    #[serde(default)]
    pub ytm_thumbnail: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsbYtmReplaceRequest {
    pub root: String,
    pub items: Vec<UsbYtmReplaceItem>,
    #[serde(default = "default_keep_format")]
    pub audio_format: String,
    #[serde(default = "default_bitrate")]
    pub audio_bitrate: u32,
    #[serde(default)]
    pub car_safe: bool,
    #[serde(default = "default_true")]
    pub preserve_numbering: bool,
}

fn default_keep_format() -> String {
    "keep".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConvertAudioRequest {
    #[serde(default = "default_convert_scope")]
    pub scope: String,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub target_rel: Option<String>,
    #[serde(default)]
    pub paths: Option<Vec<String>>,
    #[serde(default = "default_audio_format")]
    pub target_format: String,
    #[serde(default = "default_bitrate")]
    pub bitrate: u32,
    #[serde(default = "default_true")]
    pub delete_originals: bool,
    #[serde(default)]
    pub car_safe: bool,
    #[serde(default)]
    pub include_subfolders: bool,
}

fn default_convert_scope() -> String {
    "usb".into()
}

pub(crate) fn build_usb_audio_format_selector(audio_format: &str) -> &'static str {
    match audio_format.trim().to_ascii_lowercase().as_str() {
        "m4a" => "bestaudio[ext=m4a]/bestaudio/best",
        "opus" => "bestaudio[acodec=opus]/bestaudio/best",
        _ => "bestaudio/best",
    }
}

fn strip_topic_suffix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().ends_with(" - topic") && trimmed.len() > 8 {
        trimmed[..trimmed.len() - 8].trim().to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn build_metadata_from_info_json(
    info: &serde_json::Value,
    fallback_title: &str,
    track_num: Option<(usize, usize)>,
    cover_bytes: Option<(Vec<u8>, String)>,
) -> MetadataUpdate {
    let non_empty = |k: &str| -> Option<String> {
        info.get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let title = non_empty("track")
        .or_else(|| non_empty("title"))
        .or_else(|| {
            let t = fallback_title.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        });

    let artist = non_empty("artist")
        .or_else(|| {
            info.get("artists")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
        })
        .or_else(|| non_empty("creator"))
        .or_else(|| non_empty("uploader"))
        .or_else(|| non_empty("channel"))
        .map(|a| strip_topic_suffix(&a))
        .filter(|a| !a.is_empty());

    let album = non_empty("album");

    let year = info
        .get("release_year")
        .and_then(|v| {
            v.as_u64()
                .map(|n| n.to_string())
                .or_else(|| v.as_i64().map(|n| n.to_string()))
                .or_else(|| v.as_str().map(|s| s.trim().to_string()))
        })
        .filter(|s| !s.is_empty())
        .or_else(|| {
            non_empty("release_date")
                .or_else(|| non_empty("upload_date"))
                .and_then(|d| {
                    let digits: String = d.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
                    if digits.len() == 4 { Some(digits) } else { None }
                })
        });

    let genre = non_empty("genre").or_else(|| {
        info.get("categories")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.iter().filter_map(|x| x.as_str().map(str::trim)).find(|s| !s.is_empty()))
            .map(str::to_string)
    });

    let track = track_num.map(|(idx, tot)| format!("{idx}/{tot}"));

    MetadataUpdate {
        title,
        artist,
        album,
        year,
        genre,
        track,
        cover_bytes,
        source_url: non_empty("webpage_url"),
    }
}

pub(crate) fn stream_copy_to_usb_unique(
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
        let np = Path::new(&name);
        let stem = np.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
        let ext = np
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

    let copy_res: Result<(), String> = (|| {
        let src_file = File::open(src).map_err(|e| e.to_string())?;
        let dst_file = File::create(&target).map_err(|e| e.to_string())?;
        let mut reader = StdBufReader::with_capacity(256 * 1024, src_file);
        let mut writer = StdBufWriter::with_capacity(256 * 1024, dst_file);
        std::io::copy(&mut reader, &mut writer).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();

    if let Err(e) = copy_res {
        let _ = fs::remove_file(&target);
        return Err(e);
    }
    Ok(target)
}

pub fn cleanup_stale_temp_dirs() {
    let base = temp_downloads_dir();
    if let Ok(rd) = fs::read_dir(base) {
        for entry in rd.flatten() {
            if entry.path().is_dir() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}
