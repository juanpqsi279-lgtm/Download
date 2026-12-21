"""Background download job manager with progress tracking, SSE push, and desktop file saving."""

from __future__ import annotations

import asyncio
import shutil
import threading
import time
import uuid
import zipfile
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from yt_dlp import YoutubeDL

from app.config import (
    DOWNLOADS_DIR,
    FILE_TTL_SECONDS,
    MAX_CONCURRENT_DOWNLOADS,
    get_download_dir,
    is_desktop_mode,
)
from app.media_service import (
    build_download_ydl_opts,
    find_output_file,
    find_output_files,
    move_to_unique_destination,
    sanitize_folder_name,
)
from app.schemas import (
    AudioConvertRequest,
    DownloadRequest,
    JobStatusResponse,
    UsbYtmReplaceRequest,
    UsbYtmScanRequest,
)

TERMINAL_STATUSES = {"completed", "error", "cancelled"}


class DownloadCancelledError(Exception):
    """Raised inside yt-dlp hooks when a user cancels an active job."""


def translate_ytdlp_error(exc: Exception) -> str:
    """Convert raw yt-dlp/network exceptions into clear Spanish messages."""
    raw = str(exc or "").strip()
    lower = raw.lower()

    if "unsupported url" in lower:
        return "Este enlace o plataforma no es compatible por el momento."
    if "private video" in lower or "this video is private" in lower:
        return "Este video es privado y no se puede descargar sin acceso."
    if "drm" in lower or "widevine" in lower:
        return "Este contenido está protegido con DRM y no se puede descargar."
    if (
        "sign in to confirm" in lower
        or "login required" in lower
        or "confirm you’re not a bot" in lower
        or "not a bot" in lower
    ):
        return "La plataforma pidió inicio de sesión o verificación anti-bot para este enlace."
    if "age" in lower and ("sign in" in lower or "verify" in lower):
        return "El video tiene restricción de edad y requiere cookies de sesión."
    if "video unavailable" in lower or "this content isn't available" in lower or "not available" in lower:
        return "El contenido no está disponible, fue eliminado o está bloqueado en tu región."
    if "timed out" in lower or "timeout" in lower:
        return "La conexión tardó demasiado tiempo. Intenta nuevamente."
    if "http error 429" in lower or "too many requests" in lower:
        return "La plataforma limitó temporalmente las solicitudes (HTTP 429). Intenta en unos minutos."

    cleaned = raw.removeprefix("ERROR:").strip()
    return cleaned or "Ocurrió un error inesperado al procesar el enlace."


def _format_quality_label(req: DownloadRequest) -> str:
    if req.mode == "video":
        res = f"{req.height}p" if req.height else "Mejor"
        return f"{res} · {req.container.upper()}"
    if req.audio_format in {"flac", "wav"}:
        return f"{req.audio_format.upper()} · Sin pérdida"
    return f"{req.audio_format.upper()} · {req.audio_bitrate} kbps"


@dataclass
class JobState:
    job_id: str
    request: DownloadRequest
    job_dir: Path
    mode: str
    quality_label: str
    title: str | None = None
    status: str = "queued"
    stage: str = "En cola..."
    percent: float = 0.0
    speed: float | None = None
    eta: int | None = None
    downloaded_bytes: int | None = None
    total_bytes: int | None = None
    filename: str | None = None
    filesize: int | None = None
    saved_path: str | None = None
    is_persistent_file: bool = False
    error: str | None = None
    output_path: Path | None = None
    is_playlist: bool = False
    completed_items: int = 0
    total_items: int = 0
    created_at: float = field(default_factory=time.time)
    updated_at: float = field(default_factory=time.time)
    cancel_event: threading.Event = field(default_factory=threading.Event)
    subscribers: list[tuple[asyncio.AbstractEventLoop, asyncio.Queue[dict[str, Any]]]] = field(
        default_factory=list
    )

    def to_response(self) -> JobStatusResponse:
        return JobStatusResponse(
            job_id=self.job_id,
            status=self.status,  # type: ignore[arg-type]
            stage=self.stage,
            percent=round(self.percent, 1),
            speed=self.speed,
            eta=self.eta,
            downloaded_bytes=self.downloaded_bytes,
            total_bytes=self.total_bytes,
            filename=self.filename,
            filesize=self.filesize,
            saved_path=self.saved_path,
            title=self.title,
            mode=self.mode,
            quality_label=self.quality_label,
            error=self.error,
            created_at=self.created_at,
            is_playlist=self.is_playlist,
            completed_items=self.completed_items,
            total_items=self.total_items,
        )


class JobManager:
    """Thread-safe download job orchestrator with SSE push support and TTL cleanup."""

    def __init__(self, max_workers: int = MAX_CONCURRENT_DOWNLOADS) -> None:
        self._max_workers = max_workers
        self._executor = ThreadPoolExecutor(max_workers=max_workers, thread_name_prefix="exclaim-dl-job")
        self._lock = threading.Lock()
        self._jobs: dict[str, JobState] = {}

    def ensure_started(self) -> None:
        """Ensure the background worker executor is active (supports server restarts / test reuse)."""
        with self._lock:
            if getattr(self._executor, "_shutdown", False):
                self._executor = ThreadPoolExecutor(
                    max_workers=self._max_workers,
                    thread_name_prefix="exclaim-dl-job",
                )

    def create_job(self, req: DownloadRequest) -> JobState:
        job_id = uuid.uuid4().hex[:12]
        if req.usb_drive_root:
            from app.usb_service import USB_TMP_DIRNAME, resolve_usb_drive, resolve_usb_rel_path

            drive = resolve_usb_drive(req.usb_drive_root)
            if not drive["writable"]:
                raise PermissionError("La memoria USB está protegida contra escritura.")
            if drive["free_bytes"] < 15 * 1024 * 1024:
                raise ValueError("La memoria USB tiene muy poco espacio libre (menos de 15 MB).")
            resolve_usb_rel_path(drive["root_path"], req.usb_target_rel or "")
            job_dir = Path(drive["root_path"]).resolve() / USB_TMP_DIRNAME / job_id
        else:
            job_dir = DOWNLOADS_DIR / job_id
        job_dir.mkdir(parents=True, exist_ok=True)

        total_items = (
            len({int(i) for i in (req.playlist_items or []) if 1 <= int(i) <= 1000})
            if req.is_playlist
            else 1
        )
        job = JobState(
            job_id=job_id,
            request=req,
            job_dir=job_dir,
            mode=req.mode,
            quality_label=_format_quality_label(req),
            title=req.title_hint,
            is_playlist=req.is_playlist,
            total_items=total_items,
        )
        with self._lock:
            self._jobs[job_id] = job

        self._executor.submit(self._run_job, job_id)
        return job

    def get_job(self, job_id: str) -> JobStatusResponse | None:
        with self._lock:
            job = self._jobs.get(job_id)
            return job.to_response() if job else None

    def get_job_file(self, job_id: str) -> tuple[str, Path | None]:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return "missing", None
            if job.status != "completed":
                return job.status, None
            return "completed", job.output_path

    def is_known_saved_file(self, candidate: Path) -> bool:
        try:
            resolved = candidate.resolve()
        except Exception:
            return False
        with self._lock:
            for job in self._jobs.values():
                if job.output_path and job.output_path.resolve() == resolved:
                    return True
        return False

    def list_recent_jobs(self, limit: int = 15) -> list[JobStatusResponse]:
        with self._lock:
            jobs = sorted(self._jobs.values(), key=lambda j: j.created_at, reverse=True)[:limit]
            return [job.to_response() for job in jobs]

    def cancel_job(self, job_id: str) -> JobStatusResponse | None:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return None
            if job.status in TERMINAL_STATUSES:
                return job.to_response()

            job.cancel_event.set()
            if job.status == "queued":
                job.status = "cancelled"
                job.stage = "Descarga cancelada"
                job.updated_at = time.time()
                shutil.rmtree(job.job_dir, ignore_errors=True)
            else:
                job.stage = "Cancelando descarga..."
                job.updated_at = time.time()

            snapshot = job.to_response().model_dump()
            subs = list(job.subscribers)

        self._notify_subscribers(subs, snapshot)
        return JobStatusResponse(**snapshot)

    def subscribe(
        self, job_id: str, loop: asyncio.AbstractEventLoop
    ) -> tuple[asyncio.Queue[dict[str, Any]], JobStatusResponse] | None:
        queue: asyncio.Queue[dict[str, Any]] = asyncio.Queue(maxsize=64)
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return None
            snapshot = job.to_response()
            if job.status not in TERMINAL_STATUSES:
                job.subscribers.append((loop, queue))
        return queue, snapshot

    def unsubscribe(self, job_id: str, queue: asyncio.Queue[dict[str, Any]]) -> None:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return
            job.subscribers = [(lp, q) for lp, q in job.subscribers if q is not queue]

    def _notify_subscribers(
        self,
        subscribers: list[tuple[asyncio.AbstractEventLoop, asyncio.Queue[dict[str, Any]]]],
        payload: dict[str, Any],
    ) -> None:
        for loop, queue in subscribers:
            if loop.is_closed():
                continue

            def _enqueue(q: asyncio.Queue[dict[str, Any]] = queue, data: dict[str, Any] = payload) -> None:
                if q.full():
                    try:
                        q.get_nowait()
                    except asyncio.QueueEmpty:
                        pass
                try:
                    q.put_nowait(data)
                except asyncio.QueueFull:
                    pass

            try:
                loop.call_soon_threadsafe(_enqueue)
            except RuntimeError:
                pass

    def _update_job(
        self,
        job_id: str,
        *,
        force_notify: bool = False,
        last_emit: list[float] | None = None,
        **fields: Any,
    ) -> None:
        now = time.monotonic()
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return
            for key, value in fields.items():
                setattr(job, key, value)
            job.updated_at = time.time()

            is_terminal = job.status in TERMINAL_STATUSES
            should_emit = force_notify or is_terminal
            if not should_emit and last_emit is not None:
                if now - last_emit[0] >= 0.15:
                    last_emit[0] = now
                    should_emit = True
            elif not should_emit:
                should_emit = True

            if not should_emit:
                return

            snapshot = job.to_response().model_dump()
            subs = list(job.subscribers)
            if is_terminal:
                job.subscribers.clear()

        self._notify_subscribers(subs, snapshot)

    def _finalize_usb_files(
        self,
        req: DownloadRequest,
        job_dir: Path,
        files: list[Path],
        info: dict[str, Any] | None,
    ) -> tuple[Path, list[Path]]:
        from app.usb_service import (
            get_next_usb_track_number,
            resolve_usb_drive,
            resolve_usb_rel_path,
            sanitize_usb_name,
            strip_track_number_prefix,
        )

        drive = resolve_usb_drive(req.usb_drive_root or "")
        base_dest = resolve_usb_rel_path(drive["root_path"], req.usb_target_rel or "")
        if req.is_playlist and req.usb_create_playlist_folder:
            folder_name = sanitize_usb_name(
                (info.get("title") if isinstance(info, dict) else None) or req.title_hint or "Playlist",
                is_folder=True,
                car_safe=req.usb_car_safe,
            )
            dest_folder = base_dest / folder_name
        else:
            dest_folder = base_dest
        dest_folder.mkdir(parents=True, exist_ok=True)

        next_num = get_next_usb_track_number(dest_folder) if req.usb_numbering else 0
        width = 3 if (next_num + len(files)) >= 100 else 2
        moved_files: list[Path] = []

        for idx, src in enumerate(files):
            base_stem = strip_track_number_prefix(src.stem) if (req.usb_numbering or req.is_playlist) else src.stem
            if req.usb_numbering:
                raw_name = f"{next_num + idx:0{width}d} - {base_stem}{src.suffix}"
            elif req.is_playlist:
                raw_name = f"{base_stem}{src.suffix}"
            else:
                raw_name = src.name

            clean_name = sanitize_usb_name(raw_name, is_folder=False, car_safe=req.usb_car_safe)
            staged = job_dir / clean_name
            if staged.resolve() != src.resolve():
                if staged.exists():
                    counter = 1
                    while True:
                        alt = job_dir / f"{Path(clean_name).stem} ({counter}){src.suffix}"
                        if not alt.exists():
                            staged = alt
                            break
                        counter += 1
                src.rename(staged)
            else:
                staged = src
            moved_files.append(move_to_unique_destination(staged, dest_folder))

        return dest_folder, moved_files

    def _run_job(self, job_id: str) -> None:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return
            if job.cancel_event.is_set() or job.status == "cancelled":
                shutil.rmtree(job.job_dir, ignore_errors=True)
                return
            req = job.request
            job_dir = job.job_dir
            cancel_event = job.cancel_event

        job_dir.mkdir(parents=True, exist_ok=True)
        last_emit = [0.0]
        last_postprocessed_file: list[str | None] = [None]
        stream_index = [0]
        last_stream_filename = [""]

        self._update_job(
            job_id,
            force_notify=True,
            status="downloading",
            stage="Preparando descarga...",
            percent=0.0,
        )

        def progress_hook(data: dict[str, Any]) -> None:
            if cancel_event.is_set():
                raise DownloadCancelledError("Descarga cancelada por el usuario.")

            status = data.get("status")
            filename = str(data.get("filename") or "")
            if filename and filename != last_stream_filename[0]:
                last_stream_filename[0] = filename
                stream_index[0] += 1

            info_dict = data.get("info_dict") or {}
            title = info_dict.get("title")

            if status == "downloading":
                downloaded = data.get("downloaded_bytes")
                total = data.get("total_bytes") or data.get("total_bytes_estimate")
                item_percent = 0.0
                if isinstance(downloaded, (int, float)) and isinstance(total, (int, float)) and total > 0:
                    item_percent = min(99.0, (float(downloaded) / float(total)) * 100.0)

                updates: dict[str, Any] = {
                    "status": "downloading",
                    "speed": data.get("speed"),
                    "eta": data.get("eta"),
                    "downloaded_bytes": int(downloaded) if isinstance(downloaded, (int, float)) else None,
                    "total_bytes": int(total) if isinstance(total, (int, float)) else None,
                }

                if req.is_playlist:
                    item_num = int(info_dict.get("playlist_autonumber") or info_dict.get("autonumber") or 1)
                    n_total = max(int(info_dict.get("n_entries") or 0), len(req.playlist_items or []), item_num, 1)
                    overall = min(99.0, (((item_num - 1) + (item_percent / 100.0)) / float(n_total)) * 100.0)
                    updates["percent"] = overall
                    updates["completed_items"] = max(0, item_num - 1)
                    updates["total_items"] = n_total
                    item_title = f" · {title}" if title else ""
                    updates["stage"] = f"Elemento {item_num} de {n_total}{item_title}"
                else:
                    if req.mode == "video":
                        stage = (
                            "Descargando pista de video..."
                            if stream_index[0] <= 1
                            else "Descargando pista de audio..."
                        )
                    else:
                        stage = "Descargando audio..."
                    updates["percent"] = item_percent
                    updates["stage"] = stage
                    if title:
                        updates["title"] = title
                self._update_job(job_id, last_emit=last_emit, **updates)

            elif status == "finished":
                total = data.get("total_bytes") or data.get("downloaded_bytes")
                if req.is_playlist:
                    item_num = int(info_dict.get("playlist_autonumber") or info_dict.get("autonumber") or 1)
                    n_total = max(int(info_dict.get("n_entries") or 0), len(req.playlist_items or []), item_num, 1)
                    overall = min(99.0, (float(item_num) / float(n_total)) * 100.0)
                    updates = {
                        "status": "processing",
                        "stage": f"Procesando elemento {item_num} de {n_total}...",
                        "percent": overall,
                        "completed_items": item_num,
                        "total_items": n_total,
                        "speed": None,
                        "eta": 0,
                        "downloaded_bytes": int(total) if isinstance(total, (int, float)) else None,
                        "total_bytes": int(total) if isinstance(total, (int, float)) else None,
                    }
                else:
                    updates = {
                        "status": "processing",
                        "stage": "Procesando archivo con FFmpeg...",
                        "percent": 99.0,
                        "speed": None,
                        "eta": 0,
                        "downloaded_bytes": int(total) if isinstance(total, (int, float)) else None,
                        "total_bytes": int(total) if isinstance(total, (int, float)) else None,
                    }
                    if title:
                        updates["title"] = title
                self._update_job(job_id, force_notify=True, **updates)

        def postprocessor_hook(data: dict[str, Any]) -> None:
            if cancel_event.is_set():
                raise DownloadCancelledError("Descarga cancelada por el usuario.")

            pp_status = data.get("status")
            postprocessor = (data.get("postprocessor") or "").lower()
            info_dict = data.get("info_dict") or {}
            filepath = info_dict.get("filepath")
            if filepath:
                last_postprocessed_file[0] = filepath

            if pp_status == "started":
                if "extractaudio" in postprocessor:
                    stage = f"Convirtiendo audio a {req.audio_format.upper()}..."
                elif "merger" in postprocessor:
                    stage = f"Uniendo video y audio en {req.container.upper()}..."
                elif "embedthumbnail" in postprocessor:
                    stage = "Incrustando carátula..."
                elif "metadata" in postprocessor:
                    stage = "Escribiendo metadatos..."
                else:
                    stage = "Finalizando archivo..."
                self._update_job(
                    job_id,
                    force_notify=True,
                    status="processing",
                    stage=stage,
                    percent=99.0,
                )

        is_usb_job = bool(req.usb_drive_root)
        usb_tmp_base = job_dir.parent if is_usb_job else None
        try:
            target_input: str | list[str] = req.url
            if req.mode == "audio" and req.prefer_ytmusic_audio:
                from concurrent.futures import ThreadPoolExecutor
                from app.ytmusic_service import resolve_official_audio

                if req.is_playlist and req.playlist_urls:
                    self._update_job(
                        job_id,
                        force_notify=True,
                        status="downloading",
                        stage="Resolviendo pistas oficiales de YouTube Music...",
                    )
                    sorted_entries = sorted(
                        (e for e in req.playlist_urls if isinstance(e, dict) and e.get("url")),
                        key=lambda e: int(e.get("index") or 0),
                    )
                    def _resolve_entry(entry: dict[str, Any]) -> str:
                        raw_u = str(entry.get("url") or "").strip()
                        title_h = str(entry.get("title") or "").strip() or None
                        resolved = resolve_official_audio(raw_u, title_h)
                        return resolved.url if resolved else raw_u

                    with ThreadPoolExecutor(max_workers=4) as pool:
                        resolved_list = list(pool.map(_resolve_entry, sorted_entries))
                    if resolved_list:
                        target_input = resolved_list
                elif not req.is_playlist:
                    self._update_job(
                        job_id,
                        force_notify=True,
                        status="downloading",
                        stage="Buscando audio oficial de YouTube Music...",
                    )
                    resolved_single = resolve_official_audio(req.url, req.title_hint)
                    if resolved_single:
                        target_input = resolved_single.url

            ydl_opts = build_download_ydl_opts(req, job_dir, progress_hook, postprocessor_hook)
            from app.config import is_cookie_extraction_error

            def _run_ydl(opts: dict[str, Any]) -> Any:
                with YoutubeDL(opts) as ydl:
                    if isinstance(target_input, list):
                        return ydl.download(target_input)
                    return ydl.extract_info(target_input, download=True)

            try:
                info = _run_ydl(ydl_opts)
            except Exception as exc:
                if "cookiesfrombrowser" in ydl_opts and is_cookie_extraction_error(str(exc)):
                    retry_opts = {k: v for k, v in ydl_opts.items() if k != "cookiesfrombrowser"}
                    info = _run_ydl(retry_opts)
                else:
                    raise

            if cancel_event.is_set():
                raise DownloadCancelledError("Descarga cancelada por el usuario.")

            if req.is_playlist:
                files = find_output_files(job_dir)
                if req.mode == "audio" and req.embed_metadata:
                    if is_usb_job:
                        from app.library_service import finalize_downloaded_audio_metadata

                        finalize_downloaded_audio_metadata(
                            job_dir,
                            files,
                            info if isinstance(info, dict) else None,
                            force_mp3_id3v23=(req.usb_car_safe or req.audio_format == "mp3"),
                        )
                    elif req.audio_format == "wav":
                        from app.library_service import finalize_downloaded_wav_metadata

                        finalize_downloaded_wav_metadata(job_dir, files, info if isinstance(info, dict) else None)

                folder_name = sanitize_folder_name(
                    (info.get("title") if isinstance(info, dict) else None) or req.title_hint or "Playlist"
                )
                is_persistent = False
                saved_path: str | None = None

                if is_usb_job:
                    dest_folder, moved_files = self._finalize_usb_files(
                        req, job_dir, files, info if isinstance(info, dict) else None
                    )
                    shutil.rmtree(job_dir, ignore_errors=True)
                    is_persistent = True
                    saved_path = str(dest_folder)
                    filesize = sum(f.stat().st_size for f in moved_files)
                    output_ref: Path = dest_folder
                    filename_val = dest_folder.name
                    count = len(moved_files)
                    stage_msg = f"¡{count} pistas grabadas en USB ({dest_folder.name})!"
                elif is_desktop_mode():
                    dest_folder = get_download_dir() / folder_name
                    dest_folder.mkdir(parents=True, exist_ok=True)
                    moved_files = [move_to_unique_destination(f, dest_folder) for f in files]
                    shutil.rmtree(job_dir, ignore_errors=True)
                    is_persistent = True
                    saved_path = str(dest_folder)
                    filesize = sum(f.stat().st_size for f in moved_files)
                    output_ref = dest_folder
                    filename_val = dest_folder.name
                    count = len(moved_files)
                    stage_msg = f"¡{count} archivos guardados en {dest_folder.name}!"
                else:
                    zip_path = job_dir / f"{folder_name}.zip"
                    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_STORED) as zf:
                        for f in files:
                            zf.write(f, arcname=f"{folder_name}/{f.name}")
                    for f in files:
                        f.unlink(missing_ok=True)
                    filesize = zip_path.stat().st_size
                    output_ref = zip_path
                    filename_val = zip_path.name
                    count = len(files)
                    stage_msg = f"¡Playlist lista ({count} archivos en ZIP)!"

                final_title = (
                    (info.get("title") if isinstance(info, dict) else None)
                    or req.title_hint
                    or folder_name
                )
                self._update_job(
                    job_id,
                    force_notify=True,
                    status="completed",
                    stage=stage_msg,
                    percent=100.0,
                    speed=None,
                    eta=0,
                    title=final_title,
                    filename=filename_val,
                    filesize=filesize,
                    saved_path=saved_path,
                    is_persistent_file=is_persistent,
                    output_path=output_ref,
                    completed_items=count,
                    total_items=count,
                )
                return

            if isinstance(info, dict) and info.get("_type") == "playlist":
                entries = [entry for entry in (info.get("entries") or []) if entry]
                if entries:
                    info = entries[0]

            output_file = find_output_file(job_dir, last_postprocessed_file[0])
            if req.mode == "audio" and req.embed_metadata:
                if is_usb_job:
                    from app.library_service import finalize_downloaded_audio_metadata

                    finalize_downloaded_audio_metadata(
                        job_dir,
                        [output_file],
                        info if isinstance(info, dict) else None,
                        force_mp3_id3v23=(req.usb_car_safe or req.audio_format == "mp3"),
                    )
                elif req.audio_format == "wav":
                    from app.library_service import finalize_downloaded_wav_metadata

                    finalize_downloaded_wav_metadata(job_dir, [output_file], info if isinstance(info, dict) else None)

            is_persistent = False
            saved_path = None

            if is_usb_job:
                _, moved_files = self._finalize_usb_files(
                    req, job_dir, [output_file], info if isinstance(info, dict) else None
                )
                output_file = moved_files[0]
                shutil.rmtree(job_dir, ignore_errors=True)
                is_persistent = True
                saved_path = str(output_file)
            elif is_desktop_mode():
                output_file = move_to_unique_destination(output_file, get_download_dir())
                shutil.rmtree(job_dir, ignore_errors=True)
                is_persistent = True
                saved_path = str(output_file)

            filesize = output_file.stat().st_size
            final_title = (
                (info.get("title") if isinstance(info, dict) else None)
                or req.title_hint
                or output_file.stem
            )

            done_stage = "¡Grabado directo en USB!" if is_usb_job else ("¡Guardado en tu carpeta!" if is_persistent else "¡Descarga lista!")
            self._update_job(
                job_id,
                force_notify=True,
                status="completed",
                stage=done_stage,
                percent=100.0,
                speed=None,
                eta=0,
                title=final_title,
                filename=output_file.name,
                filesize=filesize,
                saved_path=saved_path,
                is_persistent_file=is_persistent,
                output_path=output_file,
                completed_items=1,
                total_items=1,
            )

        except DownloadCancelledError:
            shutil.rmtree(job_dir, ignore_errors=True)
            self._update_job(
                job_id,
                force_notify=True,
                status="cancelled",
                stage="Descarga cancelada",
                speed=None,
                eta=None,
            )

        except Exception as exc:
            shutil.rmtree(job_dir, ignore_errors=True)
            self._update_job(
                job_id,
                force_notify=True,
                status="error",
                stage="Error en la descarga",
                speed=None,
                eta=None,
                error=translate_ytdlp_error(exc),
            )
        finally:
            if is_usb_job and usb_tmp_base is not None:
                try:
                    usb_tmp_base.rmdir()
                except OSError:
                    pass

    def create_convert_job(self, req: AudioConvertRequest) -> JobState:
        """Create and launch a 4-worker parallel FFmpeg batch audio format conversion job."""
        from app.config import resolve_binary
        from app.library_service import AUDIO_EXTS, is_allowed_media_path
        from app.usb_service import (
            _is_ignored_entry,
            assert_path_in_usb,
            resolve_usb_drive,
            resolve_usb_rel_path,
        )

        target_fmt = req.target_format.strip().lower()
        if target_fmt not in {"mp3", "m4a", "opus", "flac", "wav"}:
            raise ValueError(f"Formato de destino no soportado: {target_fmt}")
        fmt_upper = target_fmt.upper()
        ffmpeg_bin = resolve_binary("ffmpeg")
        if not ffmpeg_bin:
            raise RuntimeError("FFmpeg no está disponible para convertir archivos.")

        candidates: list[Path] = []
        seen: set[str] = set()

        def _push(p: Path) -> None:
            key = str(p.resolve()).lower()
            if key not in seen:
                seen.add(key)
                candidates.append(p.resolve())

        dest_drive_root: str | None = None
        if req.scope == "usb":
            if not req.root or not req.root.strip():
                raise ValueError("Debes seleccionar una unidad USB.")
            drive = resolve_usb_drive(req.root)
            if not drive["writable"]:
                raise PermissionError("La memoria USB está protegida contra escritura.")
            dest_drive_root = str(drive["root_path"])
            label_root = str(drive["display_name"])

            if req.paths:
                for raw in req.paths:
                    p = Path(raw)
                    assert_path_in_usb(p, dest_drive_root)
                    if p.is_file() and p.suffix.lower() in AUDIO_EXTS:
                        _push(p)
            else:
                target_dir = resolve_usb_rel_path(dest_drive_root, req.target_rel or "")
                if not target_dir.is_dir():
                    raise FileNotFoundError("La carpeta seleccionada no existe en la USB.")
                if req.include_subfolders:
                    for dirpath, dirnames, filenames in os.walk(target_dir, followlinks=False):
                        cur = Path(dirpath)
                        dirnames[:] = [d for d in dirnames if not _is_ignored_entry(cur / d)]
                        for fname in filenames:
                            cand = cur / fname
                            if not _is_ignored_entry(cand) and cand.suffix.lower() in AUDIO_EXTS:
                                try:
                                    assert_path_in_usb(cand, dest_drive_root)
                                    _push(cand)
                                except PermissionError:
                                    continue
                else:
                    for cand in target_dir.iterdir():
                        if cand.is_file() and not _is_ignored_entry(cand) and cand.suffix.lower() in AUDIO_EXTS:
                            try:
                                assert_path_in_usb(cand, dest_drive_root)
                                _push(cand)
                            except PermissionError:
                                continue
        else:
            if not req.paths:
                raise ValueError("No se indicaron archivos para convertir.")
            label_root = "Biblioteca"
            for raw in req.paths:
                p = Path(raw)
                if p.is_file() and p.suffix.lower() in AUDIO_EXTS and is_allowed_media_path(p):
                    _push(p)

        to_convert: list[Path] = []
        skipped = 0
        for src in candidates:
            if src.suffix.lower().lstrip(".") == target_fmt:
                skipped += 1
            else:
                to_convert.append(src)

        job_id = uuid.uuid4().hex[:12]
        conv_dir = DOWNLOADS_DIR / f"conv_{job_id}"
        conv_dir.mkdir(parents=True, exist_ok=True)
        quality_label = (
            f"Convertir → {fmt_upper} (Sin pérdida)"
            if target_fmt in {"flac", "wav"}
            else f"Convertir → {fmt_upper} ({req.bitrate} kbps)"
        )
        dummy_req = DownloadRequest(
            url="https://localhost/convert",
            mode="audio",
            audio_format=target_fmt,  # type: ignore[arg-type]
            audio_bitrate=req.bitrate,  # type: ignore[arg-type]
            is_playlist=len(to_convert) > 1,
            usb_drive_root=dest_drive_root,
        )

        if not to_convert:
            shutil.rmtree(conv_dir, ignore_errors=True)
            stage = (
                f"Todas las pistas ({skipped}) ya están en formato {fmt_upper}."
                if skipped > 0
                else "No se encontraron pistas de audio válidas para convertir."
            )
            job = JobState(
                job_id=job_id,
                request=dummy_req,
                job_dir=conv_dir,
                mode="audio",
                quality_label=quality_label,
                title=f"Conversión → {fmt_upper}",
                status="completed",
                stage=stage,
                percent=100.0,
                eta=0,
                saved_path=dest_drive_root,
                is_persistent_file=True,
                is_playlist=skipped > 1,
            )
            with self._lock:
                self._jobs[job_id] = job
            return job

        job = JobState(
            job_id=job_id,
            request=dummy_req,
            job_dir=conv_dir,
            mode="audio",
            quality_label=quality_label,
            title=f"Convertir {len(to_convert)} → {fmt_upper} ({label_root})",
            status="downloading",
            stage=f"Preparando conversión de {len(to_convert)} pistas → {fmt_upper}...",
            is_persistent_file=True,
            is_playlist=len(to_convert) > 1,
            total_items=len(to_convert),
        )
        with self._lock:
            self._jobs[job_id] = job

        self.ensure_started()
        self._executor.submit(
            self._run_convert_job,
            job_id,
            ffmpeg_bin,
            to_convert,
            skipped,
            target_fmt,
            int(req.bitrate),
            bool(req.delete_originals),
            bool(req.car_safe),
            req.scope == "usb",
            dest_drive_root,
            conv_dir,
            job.cancel_event,
        )
        return job

    def _run_convert_job(
        self,
        job_id: str,
        ffmpeg_bin: str,
        files: list[Path],
        skipped: int,
        target_fmt: str,
        bitrate: int,
        delete_originals: bool,
        car_safe: bool,
        is_usb: bool,
        dest_drive_root: str | None,
        conv_dir: Path,
        cancel_event: threading.Event,
    ) -> None:
        import base64
        import subprocess
        import sys
        from concurrent.futures import ThreadPoolExecutor

        from app.library_service import (
            _apply_audio_metadata_core,
            _invalidate_caches_for,
            extract_embedded_cover_only,
            probe_media_tags_direct,
        )
        from app.usb_service import _unique_target_path, sanitize_usb_name

        total = len(files)
        fmt_upper = target_fmt.upper()
        write_lock = threading.Lock()
        count_lock = threading.Lock()
        done_ok = 0
        done_fail = 0
        total_bytes = 0
        first_written: Path | None = None
        last_err: str | None = None

        def _convert_one(slot_and_src: tuple[int, Path]) -> None:
            nonlocal done_ok, done_fail, total_bytes, first_written, last_err
            slot_idx, src = slot_and_src
            if cancel_event.is_set():
                return
            slot_dir = conv_dir / f"c_{slot_idx}"
            slot_dir.mkdir(parents=True, exist_ok=True)
            tmp_out = slot_dir / f"out.{target_fmt}"
            try:
                tags = probe_media_tags_direct(src)
                cov = extract_embedded_cover_only(src)

                cmd = [ffmpeg_bin, "-y", "-loglevel", "error", "-i", str(src), "-vn", "-map_metadata", "0"]
                if target_fmt == "mp3":
                    cmd.extend(["-c:a", "libmp3lame", "-b:a", f"{bitrate}k", "-id3v2_version", "3", "-write_id3v1", "1"])
                elif target_fmt == "m4a":
                    cmd.extend(["-c:a", "aac", "-b:a", f"{bitrate}k", "-movflags", "+faststart"])
                elif target_fmt == "opus":
                    cmd.extend(["-c:a", "libopus", "-b:a", f"{bitrate}k"])
                elif target_fmt == "flac":
                    cmd.extend(["-c:a", "flac"])
                else:
                    cmd.extend(["-c:a", "pcm_s16le"])
                cmd.append(str(tmp_out))

                kw: dict[str, Any] = {"capture_output": True, "check": False}
                if sys.platform == "win32":
                    kw["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
                proc = subprocess.run(cmd, **kw)
                if cancel_event.is_set():
                    return
                if proc.returncode != 0 or not tmp_out.is_file() or tmp_out.stat().st_size == 0:
                    err_txt = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
                    raise RuntimeError(err_txt or f"FFmpeg falló convirtiendo {src.name}.")

                cov_b64 = base64.b64encode(cov[0]).decode("ascii") if cov else None
                try:
                    _apply_audio_metadata_core(
                        tmp_out,
                        title=tags.get("title") or None,
                        artist=tags.get("artist") or None,
                        album=tags.get("album") or None,
                        year=str(tags.get("year") or "") or None,
                        genre=tags.get("genre") or None,
                        track=str(tags.get("track") or "") or None,
                        cover_base64=cov_b64,
                        allow_sidecar_fallback=False,
                        source="usb" if is_usb else "downloaded",
                    )
                except Exception:
                    pass

                raw_name = f"{src.stem}.{target_fmt}"
                desired_name = sanitize_usb_name(raw_name, is_folder=False, car_safe=car_safe) if is_usb else raw_name

                with write_lock:
                    dest_path = _unique_target_path(src.parent, desired_name)
                    with tmp_out.open("rb") as rf, dest_path.open("wb") as wf:
                        while True:
                            chunk = rf.read(256 * 1024)
                            if not chunk:
                                break
                            wf.write(chunk)
                        wf.flush()
                    if not dest_path.is_file() or dest_path.stat().st_size == 0:
                        if dest_path.exists():
                            dest_path.unlink(missing_ok=True)
                        raise RuntimeError("El archivo convertido quedó vacío.")
                    sz = dest_path.stat().st_size
                    if delete_originals and dest_path.resolve() != src.resolve():
                        src.unlink(missing_ok=True)
                        _invalidate_caches_for(src)
                    _invalidate_caches_for(dest_path)

                with count_lock:
                    done_ok += 1
                    total_bytes += sz
                    if first_written is None:
                        first_written = dest_path
                    cur_ok, cur_fail = done_ok, done_fail
                self._update_job(
                    job_id,
                    status="downloading",
                    completed_items=cur_ok,
                    percent=min(99.0, (cur_ok + cur_fail) / total * 100.0),
                    stage=f"Convirtiendo {cur_ok + cur_fail} de {total} · {src.name} → {fmt_upper}",
                )
            except Exception as exc:
                with count_lock:
                    done_fail += 1
                    last_err = str(exc)
                    cur_ok, cur_fail = done_ok, done_fail
                self._update_job(
                    job_id,
                    status="downloading",
                    completed_items=cur_ok,
                    percent=min(99.0, (cur_ok + cur_fail) / total * 100.0),
                    stage=f"Convirtiendo {cur_ok + cur_fail} de {total} · {src.name} (error)",
                )
            finally:
                shutil.rmtree(slot_dir, ignore_errors=True)

        try:
            with ThreadPoolExecutor(max_workers=min(4, max(1, total))) as pool:
                list(pool.map(_convert_one, enumerate(files)))
        finally:
            shutil.rmtree(conv_dir, ignore_errors=True)

        if cancel_event.is_set():
            self._update_job(job_id, force_notify=True, status="cancelled", stage="Conversión cancelada")
            return

        if done_ok == 0 and done_fail > 0:
            self._update_job(
                job_id,
                force_notify=True,
                status="error",
                stage="Error en la conversión",
                error=last_err or "No se pudo convertir ningún archivo.",
            )
            return

        summary = f"¡{done_ok} pista(s) convertidas a {fmt_upper}!"
        if skipped > 0:
            summary += f" ({skipped} omitidas, ya estaban en {fmt_upper})"
        if done_fail > 0:
            summary += f" · {done_fail} con error"
        saved_ref = str(first_written or dest_drive_root or "") or None
        self._update_job(
            job_id,
            force_notify=True,
            status="completed",
            stage=summary,
            percent=100.0,
            eta=0,
            completed_items=done_ok,
            filesize=total_bytes,
            saved_path=saved_ref,
            output_path=first_written,
        )

    def create_usb_ytm_scan(self, req: UsbYtmScanRequest) -> dict[str, Any]:
        """Start an async 6-worker USB scan detecting tracks downloaded from official videos."""
        import os
        from app.library_service import AUDIO_EXTS
        from app.usb_service import (
            _is_ignored_entry,
            assert_path_in_usb,
            resolve_usb_drive,
            resolve_usb_rel_path,
        )

        drive = resolve_usb_drive(req.root)
        drive_root = str(drive["root_path"])
        candidates: list[Path] = []
        seen: set[str] = set()

        def _push(p: Path) -> None:
            key = str(p.resolve()).lower()
            if key not in seen:
                seen.add(key)
                candidates.append(p.resolve())

        if req.paths:
            for raw in req.paths:
                p = Path(raw)
                assert_path_in_usb(p, drive_root)
                if p.is_file() and not _is_ignored_entry(p) and p.suffix.lower() in AUDIO_EXTS:
                    _push(p)
        else:
            target_dir = resolve_usb_rel_path(drive_root, req.target_rel or "")
            if not target_dir.is_dir():
                raise FileNotFoundError("La carpeta seleccionada no existe en la USB.")
            if req.include_subfolders:
                for dirpath, dirnames, filenames in os.walk(target_dir, followlinks=False):
                    cur = Path(dirpath)
                    dirnames[:] = [d for d in dirnames if not _is_ignored_entry(cur / d)]
                    for fname in filenames:
                        cand = cur / fname
                        if not _is_ignored_entry(cand) and cand.suffix.lower() in AUDIO_EXTS:
                            try:
                                assert_path_in_usb(cand, drive_root)
                                _push(cand)
                            except PermissionError:
                                continue
            else:
                for cand in target_dir.iterdir():
                    if cand.is_file() and not _is_ignored_entry(cand) and cand.suffix.lower() in AUDIO_EXTS:
                        try:
                            assert_path_in_usb(cand, drive_root)
                            _push(cand)
                        except PermissionError:
                            continue

        candidates.sort(key=lambda p: str(p).lower())
        scan_id = uuid.uuid4().hex[:12]
        total = len(candidates)
        cancel_ev = threading.Event()
        snapshot: dict[str, Any] = {
            "scan_id": scan_id,
            "status": "completed" if total == 0 else "scanning",
            "stage": (
                "No se encontraron pistas de audio en esta ubicación."
                if total == 0
                else f"Escaneando 0 de {total} pistas..."
            ),
            "total": total,
            "scanned": 0,
            "detected_count": 0,
            "official_count": 0,
            "not_found_count": 0,
            "items": [],
            "error": None,
        }

        if not hasattr(self, "_ytm_scans"):
            self._ytm_scans: dict[str, tuple[dict[str, Any], threading.Event]] = {}
        with self._lock:
            if len(self._ytm_scans) >= 12:
                oldest = next(iter(self._ytm_scans))
                self._ytm_scans.pop(oldest, None)
            self._ytm_scans[scan_id] = (snapshot, cancel_ev)

        if total > 0:
            self._executor.submit(self._run_usb_ytm_scan, scan_id, drive_root, candidates, cancel_ev)

        return dict(snapshot, items=list(snapshot["items"]))

    def get_usb_ytm_scan(self, scan_id: str) -> dict[str, Any] | None:
        if not hasattr(self, "_ytm_scans"):
            return None
        with self._lock:
            rec = self._ytm_scans.get(scan_id)
            if not rec:
                return None
            snap = rec[0]
            return dict(snap, items=list(snap["items"]))

    def cancel_usb_ytm_scan(self, scan_id: str) -> dict[str, Any] | None:
        if not hasattr(self, "_ytm_scans"):
            return None
        with self._lock:
            rec = self._ytm_scans.get(scan_id)
            if not rec:
                return None
            snap, ev = rec
            ev.set()
            if snap["status"] == "scanning":
                snap["status"] = "cancelled"
                snap["stage"] = "Escaneo detenido."
            return dict(snap, items=list(snap["items"]))

    def _run_usb_ytm_scan(
        self,
        scan_id: str,
        root_path: str,
        files: list[Path],
        cancel_ev: threading.Event,
    ) -> None:
        from app.usb_service import inspect_audio_for_ytm_scan
        from app.ytmusic_service import (
            classify_usb_track_against_ytm,
            clean_query_parts,
            detect_local_video_signals,
            inspect_ytm_video_id,
            search_official_audio_by_metadata,
        )

        root_pb = Path(root_path).resolve()
        total = len(files)

        def _scan_one(path: Path) -> None:
            if cancel_ev.is_set():
                return
            try:
                info = inspect_audio_for_ytm_scan(path)
                if cancel_ev.is_set():
                    return
                stem = path.stem
                cover_dims = info.get("cover_dims")
                local_dur = info.get("duration")
                embedded_id = info.get("embedded_youtube_id")
                try:
                    rel_path = str(path.resolve().relative_to(root_pb)).replace("\\", "/")
                except Exception:
                    rel_path = path.name

                signals = detect_local_video_signals(stem, info.get("title"), info.get("artist"), cover_dims)
                id_check = inspect_ytm_video_id(embedded_id) if embedded_id else None

                if id_check is not None:
                    if id_check.is_atv:
                        matched = None
                    elif id_check.counterpart is not None:
                        matched = id_check.counterpart
                    else:
                        qt, qa = clean_query_parts(
                            stem,
                            id_check.title or info.get("title"),
                            id_check.artist or info.get("artist"),
                        )
                        matched = search_official_audio_by_metadata(qt, qa, id_check.duration or local_dur)
                else:
                    qt, qa = clean_query_parts(stem, info.get("title"), info.get("artist"))
                    matched = search_official_audio_by_metadata(qt, qa, local_dur)

                if cancel_ev.is_set():
                    return

                status, confidence, reasons = classify_usb_track_against_ytm(
                    signals, local_dur, id_check, matched
                )
                item: dict[str, Any] = {
                    "path": str(path),
                    "rel_path": rel_path,
                    "filename": path.name,
                    "ext": path.suffix.lower().lstrip("."),
                    "title": info.get("title"),
                    "artist": info.get("artist"),
                    "duration": local_dur,
                    "cover_width": cover_dims[0] if cover_dims else None,
                    "cover_height": cover_dims[1] if cover_dims else None,
                    "embedded_youtube_id": embedded_id,
                    "status": status,
                    "confidence": confidence,
                    "reasons": reasons,
                    "match_video_id": matched.video_id if matched else None,
                    "match_url": matched.url if matched else None,
                    "match_title": matched.title if matched else None,
                    "match_artist": matched.artist if matched else None,
                    "match_album": matched.album if matched else None,
                    "match_duration": matched.duration if matched else None,
                    "match_thumbnail": matched.square_thumbnail if matched else None,
                    "match_score": round(matched.score, 2) if matched else None,
                }
            except Exception as exc:
                status = "not_found"
                item = {
                    "path": str(path),
                    "rel_path": path.name,
                    "filename": path.name,
                    "ext": path.suffix.lower().lstrip("."),
                    "title": None,
                    "artist": None,
                    "duration": None,
                    "cover_width": None,
                    "cover_height": None,
                    "embedded_youtube_id": None,
                    "status": status,
                    "confidence": "low",
                    "reasons": [f"Error analizando: {exc}"],
                    "match_video_id": None,
                    "match_url": None,
                    "match_title": None,
                    "match_artist": None,
                    "match_album": None,
                    "match_duration": None,
                    "match_thumbnail": None,
                    "match_score": None,
                }

            with self._lock:
                rec = self._ytm_scans.get(scan_id)
                if not rec:
                    return
                snap = rec[0]
                snap["scanned"] += 1
                if status == "video_detected":
                    snap["detected_count"] += 1
                elif status == "already_official":
                    snap["official_count"] += 1
                else:
                    snap["not_found_count"] += 1
                snap["stage"] = f"Escaneando {snap['scanned']} de {total} · {path.name}"
                snap["items"].append(item)

        with ThreadPoolExecutor(max_workers=min(6, max(1, total))) as pool:
            list(pool.map(_scan_one, files))

        with self._lock:
            rec = self._ytm_scans.get(scan_id)
            if not rec:
                return
            snap = rec[0]
            if cancel_ev.is_set():
                snap["status"] = "cancelled"
                snap["stage"] = (
                    f"Escaneo detenido ({snap['scanned']}/{total} revisadas · "
                    f"{snap['detected_count']} videos detectados)."
                )
            else:
                order = {"video_detected": 0, "not_found": 1, "already_official": 2}
                snap["items"].sort(key=lambda x: (order.get(x["status"], 3), x["rel_path"].lower()))
                snap["status"] = "completed"
                snap["stage"] = (
                    f"Listo: {snap['detected_count']} video(s) detectados · "
                    f"{snap['official_count']} ya oficiales · "
                    f"{snap['not_found_count']} sin coincidencia."
                )

    def create_usb_ytm_replace_job(self, req: UsbYtmReplaceRequest) -> JobState:
        """Create and launch a 4-worker parallel job replacing USB video tracks with YT Music ATV audio."""
        from app.media_service import validate_url
        from app.usb_service import assert_path_in_usb, resolve_usb_drive
        from app.ytmusic_service import extract_youtube_video_id

        drive = resolve_usb_drive(req.root)
        if not drive["writable"]:
            raise PermissionError("La memoria USB está protegida contra escritura.")
        root_str = str(drive["root_path"])

        validated: list[tuple[Path, Any]] = []
        for item in req.items:
            p = assert_path_in_usb(item.path, root_str)
            if not p.is_file():
                continue
            url = validate_url(item.ytm_url)
            if not extract_youtube_video_id(url):
                raise ValueError(f"URL de YouTube Music inválida: {url}")
            validated.append((p, item.model_copy(update={"ytm_url": url})))

        if not validated:
            raise ValueError("Los archivos seleccionados ya no existen en la USB.")

        job_id = uuid.uuid4().hex[:12]
        job_dir = DOWNLOADS_DIR / f"ytm_rep_{job_id}"
        job_dir.mkdir(parents=True, exist_ok=True)
        fmt = req.audio_format
        quality_label = (
            f"YT Music oficial · Formato original ({req.audio_bitrate} kbps)"
            if fmt == "keep"
            else (
                f"YT Music oficial → {fmt.upper()} (Sin pérdida)"
                if fmt in {"flac", "wav"}
                else f"YT Music oficial → {fmt.upper()} ({req.audio_bitrate} kbps)"
            )
        )
        dummy_req = DownloadRequest(
            url="https://music.youtube.com/replace",
            mode="audio",
            audio_format="mp3" if fmt == "keep" else fmt,  # type: ignore[arg-type]
            audio_bitrate=req.audio_bitrate,
            is_playlist=len(validated) > 1,
            usb_drive_root=root_str,
        )
        job = JobState(
            job_id=job_id,
            request=dummy_req,
            job_dir=job_dir,
            mode="audio",
            quality_label=quality_label,
            title=f"YT Music oficial ({len(validated)} pistas)",
            status="downloading",
            stage=f"Preparando reemplazo de {len(validated)} canción(es) con YT Music oficial...",
            is_persistent_file=True,
            is_playlist=len(validated) > 1,
            total_items=len(validated),
        )
        with self._lock:
            self._jobs[job_id] = job

        self._executor.submit(
            self._run_usb_ytm_replace_job,
            job_id,
            root_str,
            job_dir,
            validated,
            fmt,
            req.audio_bitrate,
            req.car_safe,
            req.preserve_numbering,
            job.cancel_event,
        )
        return job

    def _run_usb_ytm_replace_job(
        self,
        job_id: str,
        root_str: str,
        job_dir: Path,
        items: list[tuple[Path, Any]],
        target_fmt: str,
        bitrate: int,
        car_safe: bool,
        preserve_numbering: bool,
        cancel_event: threading.Event,
    ) -> None:
        from app.config import is_cookie_extraction_error, resolve_ytdlp_cookie_config
        from app.library_service import (
            AUDIO_EXTS,
            _apply_audio_metadata_core,
            _invalidate_caches_for,
            _probe_tags_mutagen,
        )
        from app.usb_service import sanitize_usb_filename
        from app.ytmusic_service import extract_track_number_prefix

        total = len(items)
        usb_lock = threading.Lock()
        count_lock = threading.Lock()
        done_ok = 0
        done_fail = 0
        total_bytes = 0
        first_written: Path | None = None
        last_err: str | None = None

        def _replace_one(pair: tuple[int, tuple[Path, Any]]) -> None:
            nonlocal done_ok, done_fail, total_bytes, first_written, last_err
            idx, (src, item) = pair
            if cancel_event.is_set():
                return
            slot_dir = job_dir / f"r_{idx}"
            slot_dir.mkdir(parents=True, exist_ok=True)
            orig_ext = src.suffix.lower().lstrip(".")
            out_ext = (
                (orig_ext if f".{orig_ext}" in AUDIO_EXTS else "mp3")
                if target_fmt == "keep"
                else target_fmt
            )

            try:
                old_meta = _probe_tags_mutagen(src) or {}
                dummy = DownloadRequest(
                    url=item.ytm_url,
                    mode="audio",
                    audio_format=out_ext,  # type: ignore[arg-type]
                    audio_bitrate=bitrate,  # type: ignore[arg-type]
                    embed_metadata=True,
                )
                cookie_cfg = resolve_ytdlp_cookie_config()
                for attempt in range(2):
                    opts = build_download_ydl_opts(dummy, slot_dir, lambda _d: None)
                    opts["noplaylist"] = True
                    opts["outtmpl"] = str(slot_dir / "track.%(ext)s")
                    if attempt == 1 or not cookie_cfg:
                        opts.pop("cookiesfrombrowser", None)
                        opts.pop("cookiefile", None)
                    try:
                        with YoutubeDL(opts) as ydl:
                            ydl.download([item.ytm_url])
                        break
                    except Exception as exc:
                        if attempt == 0 and cookie_cfg and is_cookie_extraction_error(exc):
                            continue
                        raise

                if cancel_event.is_set():
                    return

                outputs = [
                    p
                    for p in find_output_files(slot_dir)
                    if p.suffix.lower() in AUDIO_EXTS
                ]
                if not outputs:
                    raise RuntimeError("No se generó archivo de audio válido.")
                audio_file = outputs[0]

                _apply_audio_metadata_core(
                    audio_file,
                    title=item.ytm_title,
                    artist=item.ytm_artist,
                    album=item.ytm_album,
                    track=old_meta.get("track"),
                    cover_url=item.ytm_thumbnail,
                    allow_sidecar_fallback=False,
                    source="usb",
                )

                clean_title = (item.ytm_title or "").strip() or src.stem
                clean_artist = (item.ytm_artist or "").strip()
                prefix = (extract_track_number_prefix(src.stem) or "") if preserve_numbering else ""
                if clean_artist and clean_artist.lower() not in clean_title.lower():
                    raw_name = f"{prefix}{clean_artist} - {clean_title}.{out_ext}"
                else:
                    raw_name = f"{prefix}{clean_title}.{out_ext}"
                desired_name = sanitize_usb_filename(raw_name, is_dir=False, car_safe=car_safe, max_stem=90)
                parent = src.parent

                with usb_lock:
                    tmp_dest = parent / f".exclaim_ytm_{uuid.uuid4().hex}.tmp.{out_ext}"
                    try:
                        with open(audio_file, "rb") as rf, open(tmp_dest, "wb") as wf:
                            while True:
                                chunk = rf.read(256 * 1024)
                                if not chunk:
                                    break
                                wf.write(chunk)
                            wf.flush()
                        if not tmp_dest.is_file() or tmp_dest.stat().st_size == 0:
                            tmp_dest.unlink(missing_ok=True)
                            raise RuntimeError("El archivo descargado quedó vacío.")
                        sz = tmp_dest.stat().st_size
                        if src.exists():
                            src.unlink()
                            _invalidate_caches_for(src)
                        final_dest = parent / desired_name
                        if final_dest.exists():
                            stem = Path(desired_name).stem
                            ext = Path(desired_name).suffix
                            n = 1
                            while (parent / f"{stem} ({n}){ext}").exists():
                                n += 1
                            final_dest = parent / f"{stem} ({n}){ext}"
                        tmp_dest.replace(final_dest)
                        _invalidate_caches_for(final_dest)
                    except Exception:
                        tmp_dest.unlink(missing_ok=True)
                        raise

                with count_lock:
                    done_ok += 1
                    total_bytes += sz
                    if first_written is None:
                        first_written = final_dest
                    cur_ok, cur_fail = done_ok, done_fail
                self._update_job(
                    job_id,
                    status="downloading",
                    completed_items=cur_ok,
                    percent=min(99.0, (cur_ok + cur_fail) / total * 100.0),
                    stage=f"Reemplazando {cur_ok + cur_fail} de {total} · {src.name}",
                )
            except Exception as exc:
                with count_lock:
                    done_fail += 1
                    last_err = str(exc)
                    cur_ok, cur_fail = done_ok, done_fail
                self._update_job(
                    job_id,
                    status="downloading",
                    completed_items=cur_ok,
                    percent=min(99.0, (cur_ok + cur_fail) / total * 100.0),
                    stage=f"Reemplazando {cur_ok + cur_fail} de {total} · {src.name} (error)",
                )
            finally:
                shutil.rmtree(slot_dir, ignore_errors=True)

        try:
            with ThreadPoolExecutor(max_workers=min(4, max(1, total))) as pool:
                list(pool.map(_replace_one, enumerate(items)))
        finally:
            shutil.rmtree(job_dir, ignore_errors=True)

        if cancel_event.is_set():
            self._update_job(job_id, force_notify=True, status="cancelled", stage="Reemplazo cancelado")
            return

        if done_ok == 0 and done_fail > 0:
            self._update_job(
                job_id,
                force_notify=True,
                status="error",
                stage="Error reemplazando canciones",
                error=last_err or "No se pudo reemplazar ninguna canción.",
            )
            return

        summary = f"¡{done_ok} canción(es) actualizadas a YouTube Music oficial!"
        if done_fail > 0:
            summary += f" · {done_fail} con error"
        self._update_job(
            job_id,
            force_notify=True,
            status="completed",
            stage=summary,
            percent=100.0,
            eta=0,
            completed_items=done_ok,
            filesize=total_bytes,
            saved_path=str(first_written or root_str),
            output_path=first_written,
        )

    def cleanup_expired_jobs(self, ttl_seconds: int = FILE_TTL_SECONDS) -> int:
        """Delete expired job entries and temp folders without touching persistent user files."""
        cutoff = time.time() - ttl_seconds
        removed = 0
        dirs_to_delete: list[Path] = []

        with self._lock:
            expired_ids = [
                job_id
                for job_id, job in self._jobs.items()
                if job.status in TERMINAL_STATUSES and job.updated_at < cutoff
            ]
            for job_id in expired_ids:
                job = self._jobs.pop(job_id)
                dirs_to_delete.append(job.job_dir)
                removed += 1

        for job_dir in dirs_to_delete:
            shutil.rmtree(job_dir, ignore_errors=True)

        return removed

    def cleanup_stale_directories(self) -> None:
        """Remove leftover temp job directories from previous runs on startup."""
        if not DOWNLOADS_DIR.is_dir():
            return
        with self._lock:
            active_ids = set(self._jobs.keys())
        for child in DOWNLOADS_DIR.iterdir():
            if child.is_dir() and child.name not in active_ids:
                shutil.rmtree(child, ignore_errors=True)

    def shutdown(self) -> None:
        with self._lock:
            for job in self._jobs.values():
                job.cancel_event.set()
        self._executor.shutdown(wait=False, cancel_futures=True)


job_manager = JobManager()
