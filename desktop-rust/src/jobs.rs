use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};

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
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::config::{
    clean_windows_prefix, get_download_dir, hide_tokio_console_if_windows, resolve_binary,
    temp_downloads_dir,
};
use crate::media::{
    build_video_format_selector, find_output_files, move_to_unique_destination,
    move_to_unique_destination_named, validate_url,
};
use crate::metadata::{apply_audio_metadata_sync, is_audio_ext, probe_media_tags, MetadataUpdate};
use crate::usb::{
    get_next_usb_track_number, resolve_usb_drive, resolve_usb_rel_path, sanitize_usb_name,
    strip_track_number_prefix, USB_TMP_DIRNAME,
};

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
    pub usb_drive_root: Option<String>,
    #[serde(default)]
    pub usb_target_rel: Option<String>,
    #[serde(default, deserialize_with = "de_bool_false")]
    pub usb_car_safe: bool,
    #[serde(default, deserialize_with = "de_bool_false")]
    pub usb_numbering: bool,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub usb_create_playlist_folder: bool,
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

#[derive(Clone, Default)]
pub struct JobManager {
    jobs: Arc<Mutex<HashMap<String, JobRecord>>>,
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
            PathBuf::from(&drive.root_path).join(USB_TMP_DIRNAME).join(&job_id)
        } else {
            temp_downloads_dir().join(&job_id)
        };

        fs::create_dir_all(&job_dir).map_err(|e| e.to_string())?;
        let total_items = if req.is_playlist {
            req.playlist_items.as_ref().map(|v| v.len()).unwrap_or(1).max(1)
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

    async fn run_job(
        &self,
        job_id: String,
        req: DownloadRequest,
        job_dir: PathBuf,
        cancel_flag: Arc<AtomicBool>,
    ) {
        let is_usb_job = req.usb_drive_root.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
        let usb_tmp_base = if is_usb_job { job_dir.parent().map(Path::to_path_buf) } else { None };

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

        let mut cmd = tokio::process::Command::new(ytdlp);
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
            "--progress-template",
            "download:__EXCLAIM__%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.playlist_autonumber)s|%(info.n_entries)s|%(info.title)s",
        ]);
        if let Some(deno) = resolve_binary("deno") {
            cmd.args(["--js-runtimes", &format!("deno:{}", deno.to_string_lossy())]);
        }
        if let Some(ffmpeg) = resolve_binary("ffmpeg") {
            if let Some(dir) = ffmpeg.parent() {
                cmd.args(["--ffmpeg-location", &dir.to_string_lossy()]);
            }
        }

        if req.is_playlist {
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
                cmd.args(["--playlist-items", "1-200"]);
            }
            let tpl = if is_usb_job { "%(autonumber)03d - %(title).80B.%(ext)s" } else { "%(autonumber)02d - %(title).100B.%(ext)s" };
            cmd.args(["-o", &job_dir.join(tpl).to_string_lossy()]);
        } else {
            cmd.arg("--no-playlist");
            let tpl = if is_usb_job { "%(title).90B.%(ext)s" } else { "%(title).120B.%(ext)s" };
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
            cmd.args(["-f", "bestaudio/best", "-x", "--audio-format", &req.audio_format, "--audio-quality", &q]);
            if req.embed_metadata {
                cmd.args(["--write-thumbnail", "--embed-metadata"]);
                if req.audio_format != "wav" {
                    cmd.arg("--embed-thumbnail");
                }
            }
        }

        cmd.arg(&req.url)
            .env("PYTHONUTF8", "1")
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
        let err_buf = Arc::new(Mutex::new(Vec::<String>::new()));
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
            if let Some(base) = &usb_tmp_base {
                let _ = fs::remove_dir(base);
            }
            self.update_job(&job_id, |rec| {
                rec.snapshot.status = "cancelled".into();
                rec.snapshot.stage = "Descarga cancelada".into();
                rec.snapshot.speed = None;
                rec.snapshot.eta = None;
            });
            return;
        }

        let exit_ok = status.map(|s| s.success()).unwrap_or(false);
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
                if let Some(base) = &usb_tmp_base {
                    let _ = fs::remove_dir(base);
                }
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
            rec.snapshot.stage = if is_usb_job {
                "Incrustando metadatos y grabando en USB...".into()
            } else {
                "Guardando en tu carpeta...".into()
            };
        });

        let req_clone = req.clone();
        let job_dir_clone = job_dir.clone();
        let usb_tmp_clone = usb_tmp_base.clone();

        let finalize_res: Result<(PathBuf, Vec<PathBuf>, String, String, u64), String> =
            tokio::task::spawn_blocking(move || {
                // Finalize WAV/MP3 metadata & embedded thumbnails via native Lofty before moving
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
                        let needs_thumb = !probed.has_cover && matched_thumb.is_some();
                        let needs_mp3_id3v23 = is_usb_job && ext.eq_ignore_ascii_case("mp3");
                        if needs_thumb || needs_mp3_id3v23 {
                            let cover = if needs_thumb {
                                matched_thumb.and_then(|t| fs::read(t).ok().map(|b| (b, String::new())))
                            } else {
                                None
                            };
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

                if is_usb_job {
                    let res: Result<(PathBuf, Vec<PathBuf>), String> = (|| {
                        let drive = resolve_usb_drive(req_clone.usb_drive_root.as_deref().unwrap_or(""))?;
                        let base_dest = resolve_usb_rel_path(&drive.root_path, req_clone.usb_target_rel.as_deref().unwrap_or(""))?;
                        let dest_dir = if req_clone.is_playlist && req_clone.usb_create_playlist_folder {
                            let fname = sanitize_usb_name(
                                req_clone.title_hint.as_deref().unwrap_or("Playlist"),
                                true,
                                req_clone.usb_car_safe,
                                80,
                            );
                            base_dest.join(fname)
                        } else {
                            base_dest
                        };
                        fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
                        let next_num = if req_clone.usb_numbering { get_next_usb_track_number(&dest_dir) } else { 0 };
                        let width = if next_num + files.len() >= 100 { 3 } else { 2 };
                        let mut moved = Vec::new();
                        for (idx, src) in files.iter().enumerate() {
                            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("pista");
                            let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
                            let orig_name = src.file_name().unwrap_or_default().to_string_lossy().to_string();
                            let raw_name = if req_clone.usb_numbering {
                                format!("{:0width$} - {}.{ext}", next_num + idx, strip_track_number_prefix(stem), width = width)
                            } else if req_clone.is_playlist {
                                format!("{}.{ext}", strip_track_number_prefix(stem))
                            } else {
                                orig_name
                            };
                            let clean_name = sanitize_usb_name(&raw_name, false, req_clone.usb_car_safe, 80);
                            moved.push(move_to_unique_destination_named(src, &dest_dir, &clean_name)?);
                        }
                        Ok((dest_dir, moved))
                    })();

                    let _ = fs::remove_dir_all(&job_dir_clone);
                    if let Some(base) = &usb_tmp_clone {
                        let _ = fs::remove_dir(base);
                    }

                    let (dest_dir, moved) = res?;
                    let count = moved.len();
                    let total_size: u64 = moved.iter().filter_map(|p| fs::metadata(p).ok().map(|m| m.len())).sum();
                    let (ref_path, fname, stage) = if req_clone.is_playlist {
                        let dname = dest_dir.file_name().unwrap_or_default().to_string_lossy().to_string();
                        (dest_dir, dname.clone(), format!("¡{count} pistas grabadas en USB ({dname})!"))
                    } else {
                        let first = moved[0].clone();
                        let fnm = first.file_name().unwrap_or_default().to_string_lossy().to_string();
                        (first, fnm, "¡Grabado directo en USB!".to_string())
                    };
                    Ok((ref_path, moved, fname, stage, total_size))
                } else {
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
                }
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
                if let Some(base) = &usb_tmp_base {
                    let _ = fs::remove_dir(base);
                }
                self.update_job(&job_id, |rec| {
                    rec.snapshot.status = "error".into();
                    rec.snapshot.stage = if is_usb_job {
                        "Error grabando en USB".into()
                    } else {
                        "Error guardando descarga".into()
                    };
                    rec.snapshot.error = Some(err);
                });
            }
        }
    }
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
