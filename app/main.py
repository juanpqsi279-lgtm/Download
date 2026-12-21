"""FastAPI application and REST/SSE endpoints for !Download by Juan Corporation."""

from __future__ import annotations

import asyncio
import json
import sys
from contextlib import asynccontextmanager, suppress
from pathlib import Path
from typing import AsyncGenerator

import httpx
from fastapi import FastAPI, HTTPException, Query, Request
from fastapi.responses import FileResponse, Response, StreamingResponse
from fastapi.staticfiles import StaticFiles

from app.config import (
    APP_DEVELOPER,
    APP_NAME,
    APP_VERSION,
    GITHUB_REPO,
    IS_FROZEN,
    STATIC_DIR,
    can_self_update,
    cookies_status_summary,
    ensure_runtime_paths,
    get_download_dir,
    get_runtime_status,
    is_cookie_extraction_error,
    is_desktop_mode,
    load_settings,
    managed_cookies_file,
    normalize_cookie_browser,
    resolve_ytdlp_cookie_config,
    save_settings,
)
from app.jobs import TERMINAL_STATUSES, job_manager, translate_ytdlp_error
from app.library_service import (
    add_scan_folder,
    apply_audio_metadata,
    create_playlist,
    delete_playlist,
    extract_embedded_cover,
    generate_video_subtitles,
    get_track_lyrics,
    get_video_subtitles,
    guess_media_mime,
    is_allowed_media_path,
    list_extra_folders,
    list_playlists,
    lookup_lyrics_online,
    lookup_metadata_online,
    register_external_paths,
    remove_scan_folder,
    save_track_lyrics,
    save_uploaded_media,
    scan_library,
    update_playlist,
)
from app.media_service import extract_media_info, format_content_disposition, validate_url
from app.platform_utils import open_path_in_os, reveal_in_file_manager
from app.schemas import (
    AnalyzeRequest,
    AppUpdateRequest,
    AudioConvertRequest,
    DownloadRequest,
    JobStatusResponse,
    LibraryRegisterRequest,
    LyricsLookupRequest,
    LyricsSaveRequest,
    MediaInfoResponse,
    MetadataApplyRequest,
    MetadataLookupRequest,
    OpenPathRequest,
    PlaylistCreateRequest,
    PlaylistUpdateRequest,
    SettingsUpdateRequest,
    SubtitleGenerateRequest,
    UsbCopyLibraryRequest,
    UsbDeleteRequest,
    UsbEjectRequest,
    UsbMetadataApplyRequest,
    UsbMkdirRequest,
    UsbMoveRequest,
    UsbOrganizeRequest,
    UsbRenameRequest,
    UsbYtmReplaceRequest,
    UsbYtmScanRequest,
)
from app.updater import check_app_update, download_and_apply_app_update, update_ytdlp_engine
from app.usb_service import (
    apply_usb_metadata,
    browse_usb_directory,
    copy_library_tracks_to_usb,
    create_usb_folder,
    delete_usb_entries,
    eject_usb_drive,
    get_usb_cover,
    get_usb_stream_file,
    is_path_in_any_usb,
    list_usb_drives,
    move_usb_entries,
    organize_usb_folder,
    rename_usb_entry,
)

MAX_THUMBNAIL_BYTES = 5 * 1024 * 1024
CLEANUP_INTERVAL_SECONDS = 300


async def _periodic_cleanup() -> None:
    while True:
        await asyncio.sleep(CLEANUP_INTERVAL_SECONDS)
        await asyncio.to_thread(job_manager.cleanup_expired_jobs)


@asynccontextmanager
async def lifespan(_: FastAPI) -> AsyncGenerator[None, None]:
    ensure_runtime_paths()
    job_manager.ensure_started()
    job_manager.cleanup_stale_directories()
    cleanup_task = asyncio.create_task(_periodic_cleanup())
    try:
        yield
    finally:
        cleanup_task.cancel()
        with suppress(asyncio.CancelledError):
            await cleanup_task
        job_manager.shutdown()


app = FastAPI(
    title=APP_NAME,
    description=f"{APP_NAME} by {APP_DEVELOPER}",
    version=APP_VERSION,
    lifespan=lifespan,
)


@app.get("/", include_in_schema=False)
async def serve_index() -> FileResponse:
    return FileResponse(STATIC_DIR / "index.html")


@app.get("/api/health")
async def health_check() -> dict[str, object]:
    return {"status": "ok", "tools": get_runtime_status()}


@app.get("/api/app-info")
async def app_info() -> dict[str, object]:
    return {
        "name": APP_NAME,
        "developer": APP_DEVELOPER,
        "version": APP_VERSION,
        "platform": sys.platform,
        "desktop_mode": is_desktop_mode(),
        "frozen": IS_FROZEN,
        "can_self_update": can_self_update(),
        "github_repo": GITHUB_REPO,
        "download_dir": str(get_download_dir()),
        "settings": load_settings(),
        "cookies_status": cookies_status_summary(),
        "tools": get_runtime_status(),
    }


@app.post("/api/settings")
async def update_settings(req: SettingsUpdateRequest) -> dict[str, object]:
    patch: dict[str, object] = {}
    if req.theme is not None:
        patch["theme"] = req.theme
    if req.download_dir is not None:
        candidate = Path(req.download_dir.strip())
        if not req.download_dir.strip():
            raise HTTPException(status_code=400, detail="La carpeta de descarga no puede estar vacía.")
        try:
            candidate.mkdir(parents=True, exist_ok=True)
        except Exception as exc:
            raise HTTPException(status_code=400, detail=f"No se pudo usar esa carpeta: {exc}") from exc
        patch["download_dir"] = str(candidate.resolve())
    if req.cookies_browser is not None:
        try:
            patch["cookies_browser"] = normalize_cookie_browser(req.cookies_browser)
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
    if req.cookies_file is not None:
        cleaned_cf = req.cookies_file.strip()
        if cleaned_cf and not Path(cleaned_cf).is_file():
            raise HTTPException(status_code=400, detail="El archivo cookies.txt indicado no existe.")
        patch["cookies_file"] = cleaned_cf
    if req.prefer_ytmusic_audio is not None:
        patch["prefer_ytmusic_audio"] = req.prefer_ytmusic_audio

    updated = save_settings(patch)
    return {
        "settings": updated,
        "download_dir": str(get_download_dir()),
        "cookies_status": cookies_status_summary(),
    }


@app.post("/api/settings/cookies/upload")
async def upload_cookies_file(request: Request) -> dict[str, object]:
    ctype = (request.headers.get("content-type") or "").lower()
    raw_text = ""
    if "multipart/form-data" in ctype:
        form = await request.form()
        upload = form.get("file")
        if upload is None or not hasattr(upload, "read"):
            raise HTTPException(status_code=400, detail="No se recibió ningún archivo cookies.txt.")
        raw_bytes = await upload.read()
        raw_text = raw_bytes.decode("utf-8", errors="ignore")
    else:
        data = await request.json()
        raw_text = str(data.get("content") or "")

    if not raw_text.strip():
        raise HTTPException(status_code=400, detail="El archivo cookies.txt está vacío.")

    dest = managed_cookies_file()
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(raw_text, encoding="utf-8")
    updated = save_settings({"cookies_file": str(dest)})
    return {
        "ok": True,
        "path": str(dest),
        "settings": updated,
        "cookies_status": cookies_status_summary(),
        "message": "Archivo cookies.txt guardado correctamente.",
    }


@app.post("/api/settings/cookies/clear")
async def clear_cookies_settings(request: Request) -> dict[str, object]:
    clear_browser = False
    try:
        payload = await request.json()
        clear_browser = bool(payload.get("clear_browser"))
    except Exception:
        pass
    managed = managed_cookies_file()
    if managed.is_file():
        with suppress(OSError):
            managed.unlink()
    patch: dict[str, object] = {"cookies_file": ""}
    if clear_browser:
        patch["cookies_browser"] = ""
    updated = save_settings(patch)
    return {
        "ok": True,
        "settings": updated,
        "cookies_status": cookies_status_summary(),
        "message": "Cookies eliminadas correctamente.",
    }


@app.post("/api/settings/cookies/test")
async def test_cookies_settings() -> dict[str, object]:
    cookie_cfg = resolve_ytdlp_cookie_config()
    if not cookie_cfg:
        return {
            "ok": False,
            "premium_detected": False,
            "max_audio_abr": 0,
            "source": "none",
            "message": "No hay navegador ni archivo cookies.txt configurado.",
        }
    source = "file" if "cookiefile" in cookie_cfg else "browser"

    def _probe() -> dict[str, object]:
        from yt_dlp import YoutubeDL
        from app.media_service import build_base_ydl_opts

        opts = {**build_base_ydl_opts(), **cookie_cfg, "skip_download": True, "socket_timeout": 15}
        try:
            with YoutubeDL(opts) as ydl:
                info = ydl.extract_info("https://music.youtube.com/watch?v=FXovf5dsRTw", download=False)
        except Exception as exc:
            err_text = str(exc)
            if is_cookie_extraction_error(err_text):
                msg = (
                    "No se pudieron leer las cookies del navegador (puede estar abierto o cifrado con "
                    "DPAPI/Keyring). Recomendación: usa Firefox o exporta cookies.txt en formato Netscape."
                )
            else:
                msg = f"No se pudo verificar la sesión con YouTube Music: {err_text}"
            return {
                "ok": False,
                "premium_detected": False,
                "max_audio_abr": 0,
                "source": source,
                "message": msg,
            }

        has_141 = False
        max_abr = 0
        for fmt in (info.get("formats") or []) if isinstance(info, dict) else []:
            if str(fmt.get("format_id") or "") == "141":
                has_141 = True
            if (fmt.get("vcodec") or "none") == "none" and (fmt.get("acodec") or "none") != "none":
                abr = int(round(float(fmt.get("abr") or 0)))
                if abr > max_abr:
                    max_abr = abr
        premium = has_141 or max_abr >= 200
        message = (
            f"¡Sesión Premium activa! Audio máximo detectado: {max_abr} kbps (incluye AAC 256k / itag 141)."
            if premium
            else f"Cookies leídas correctamente, pero no se detectó stream Premium 256k (audio máximo actual: ~{max_abr} kbps)."
        )
        return {
            "ok": True,
            "premium_detected": premium,
            "max_audio_abr": max_abr,
            "source": source,
            "message": message,
        }

    return await asyncio.to_thread(_probe)


@app.get("/api/updates/check")
async def api_check_updates() -> dict[str, object]:
    return await asyncio.to_thread(check_app_update)


@app.post("/api/updates/engine")
async def api_update_engine() -> dict[str, object]:
    return await asyncio.to_thread(update_ytdlp_engine)


@app.post("/api/updates/app")
async def api_update_app(req: AppUpdateRequest) -> dict[str, object]:
    try:
        return await asyncio.to_thread(download_and_apply_app_update, req.asset_url, req.asset_name)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=502, detail=f"No se pudo descargar la actualización: {exc}") from exc


def _is_allowed_local_path(target: Path) -> bool:
    if job_manager.is_known_saved_file(target) or is_allowed_media_path(target) or is_path_in_any_usb(target):
        return True
    try:
        resolved = target.resolve()
        dl_dir = get_download_dir().resolve()
        return resolved == dl_dir or dl_dir in resolved.parents
    except Exception:
        return False


@app.post("/api/system/open-folder")
async def api_open_folder(req: OpenPathRequest) -> dict[str, bool]:
    if not is_desktop_mode():
        raise HTTPException(status_code=403, detail="Solo disponible en la aplicación de escritorio.")

    target = Path(req.path)
    if not _is_allowed_local_path(target):
        raise HTTPException(status_code=403, detail="Ruta fuera de las carpetas permitidas.")
    if not target.exists():
        raise HTTPException(status_code=404, detail="El archivo o carpeta ya no existe.")

    try:
        reveal_in_file_manager(target)
    except (RuntimeError, OSError) as exc:
        raise HTTPException(status_code=500, detail=f"No se pudo abrir la carpeta: {exc}") from exc
    return {"opened": True}


@app.post("/api/system/open-file")
async def api_open_file(req: OpenPathRequest) -> dict[str, bool]:
    if not is_desktop_mode():
        raise HTTPException(status_code=403, detail="Solo disponible en la aplicación de escritorio.")

    target = Path(req.path)
    if not _is_allowed_local_path(target):
        raise HTTPException(status_code=403, detail="Ruta fuera de las carpetas permitidas.")
    if not target.exists():
        raise HTTPException(status_code=404, detail="El archivo ya no existe.")

    try:
        open_path_in_os(target)
    except (RuntimeError, OSError) as exc:
        raise HTTPException(status_code=500, detail=f"No se pudo abrir el archivo: {exc}") from exc
    return {"opened": True}


@app.post("/api/info", response_model=MediaInfoResponse)
async def analyze_media(req: AnalyzeRequest) -> MediaInfoResponse:
    try:
        return await asyncio.to_thread(extract_media_info, req.url, req.playlist_mode)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=422, detail=translate_ytdlp_error(exc)) from exc


@app.get("/api/thumbnail")
async def proxy_thumbnail(url: str = Query(..., min_length=1, max_length=2048)) -> Response:
    try:
        cleaned_url = validate_url(url)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc

    headers = {
        "User-Agent": (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
            "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
        )
    }

    try:
        async with httpx.AsyncClient(timeout=10.0, follow_redirects=True) as client:
            resp = await client.get(cleaned_url, headers=headers)
    except httpx.HTTPError as exc:
        raise HTTPException(status_code=502, detail="No se pudo descargar la miniatura.") from exc

    if resp.status_code != 200:
        raise HTTPException(status_code=502, detail="La plataforma rechazó la carga de la miniatura.")

    content_type = resp.headers.get("content-type", "").split(";")[0].strip().lower()
    if not content_type.startswith("image/"):
        raise HTTPException(status_code=415, detail="El recurso no corresponde a una imagen válida.")

    if len(resp.content) > MAX_THUMBNAIL_BYTES:
        raise HTTPException(status_code=413, detail="La miniatura supera el tamaño permitido.")

    return Response(
        content=resp.content,
        media_type=content_type,
        headers={
            "Cache-Control": "public, max-age=3600",
            "X-Content-Type-Options": "nosniff",
        },
    )


@app.post("/api/downloads", response_model=JobStatusResponse)
async def create_download(req: DownloadRequest) -> JobStatusResponse:
    if req.usb_drive_root and not is_desktop_mode():
        raise HTTPException(status_code=403, detail="El modo USB solo está disponible en la aplicación de escritorio.")
    try:
        cleaned_url = validate_url(req.url)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc

    normalized_req = req.model_copy(update={"url": cleaned_url})
    try:
        job = job_manager.create_job(normalized_req)
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    return job.to_response()


@app.get("/api/downloads", response_model=list[JobStatusResponse])
async def list_downloads() -> list[JobStatusResponse]:
    return job_manager.list_recent_jobs()


@app.get("/api/downloads/{job_id}", response_model=JobStatusResponse)
async def get_download_status(job_id: str) -> JobStatusResponse:
    job = job_manager.get_job(job_id)
    if not job:
        raise HTTPException(status_code=404, detail="Descarga no encontrada.")
    return job


@app.get("/api/downloads/{job_id}/events")
async def stream_download_events(job_id: str) -> StreamingResponse:
    loop = asyncio.get_running_loop()
    subscription = job_manager.subscribe(job_id, loop)
    if subscription is None:
        raise HTTPException(status_code=404, detail="Descarga no encontrada.")

    queue, initial_snapshot = subscription

    async def event_generator() -> AsyncGenerator[str, None]:
        try:
            yield f"data: {json.dumps(initial_snapshot.model_dump())}\n\n"
            if initial_snapshot.status in TERMINAL_STATUSES:
                return

            while True:
                try:
                    event_data = await asyncio.wait_for(queue.get(), timeout=15.0)
                except asyncio.TimeoutError:
                    yield ": ping\n\n"
                    continue

                yield f"data: {json.dumps(event_data)}\n\n"
                if event_data.get("status") in TERMINAL_STATUSES:
                    break
        finally:
            job_manager.unsubscribe(job_id, queue)

    return StreamingResponse(
        event_generator(),
        media_type="text/event-stream",
        headers={
            "Cache-Control": "no-cache",
            "Connection": "keep-alive",
            "X-Accel-Buffering": "no",
        },
    )


@app.post("/api/downloads/{job_id}/cancel", response_model=JobStatusResponse)
async def cancel_download(job_id: str) -> JobStatusResponse:
    job = job_manager.cancel_job(job_id)
    if not job:
        raise HTTPException(status_code=404, detail="Descarga no encontrada.")
    return job


@app.get("/api/downloads/{job_id}/file")
async def download_completed_file(job_id: str) -> FileResponse:
    status, output_path = job_manager.get_job_file(job_id)
    if status == "missing":
        raise HTTPException(status_code=404, detail="Descarga no encontrada o expirada.")
    if status != "completed":
        raise HTTPException(status_code=409, detail="El archivo aún no está listo para descargar.")
    if output_path is None or not output_path.is_file():
        raise HTTPException(status_code=410, detail="El archivo temporal ya expiró o fue eliminado.")

    return FileResponse(
        path=output_path,
        media_type="application/octet-stream",
        headers={
            "Content-Disposition": format_content_disposition(output_path.name),
            "X-Content-Type-Options": "nosniff",
        },
    )


@app.get("/api/library/files")
async def api_library_files(scope: str = Query(default="all")) -> dict[str, object]:
    items = await asyncio.to_thread(scan_library, scope)
    return {
        "items": items,
        "download_dir": str(get_download_dir()),
        "extra_folders": list_extra_folders(),
        "media_permission_granted": True,
    }


@app.post("/api/library/folders")
async def api_library_add_folder(req: OpenPathRequest) -> dict[str, object]:
    try:
        folders = await asyncio.to_thread(add_scan_folder, req.path)
        return {"extra_folders": folders}
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@app.delete("/api/library/folders")
async def api_library_remove_folder(path: str = Query(..., min_length=1, max_length=1024)) -> dict[str, object]:
    folders = await asyncio.to_thread(remove_scan_folder, path)
    return {"extra_folders": folders}


@app.post("/api/library/register")
async def api_library_register(req: LibraryRegisterRequest) -> dict[str, object]:
    items = await asyncio.to_thread(register_external_paths, req.paths)
    return {"added": items}


@app.post("/api/library/upload")
async def api_library_upload(request: Request) -> dict[str, object]:
    from urllib.parse import unquote
    import re

    raw = await request.body()
    content_type = request.headers.get("content-type", "")
    filename = unquote(request.headers.get("x-filename", "pista.mp3"))

    if "multipart/form-data" in content_type.lower() and "boundary=" in content_type:
        boundary = content_type.split("boundary=", 1)[1].split(";", 1)[0].strip().strip('"')
        marker = f"--{boundary}".encode("ascii", errors="ignore")
        parts = raw.split(marker)
        extracted_bytes: bytes | None = None
        for part in parts:
            if b"Content-Disposition:" in part and b"\r\n\r\n" in part:
                hdr, _, body = part.partition(b"\r\n\r\n")
                hdr_text = hdr.decode("utf-8", errors="ignore")
                m = re.search(r'filename="([^"]+)"', hdr_text)
                if m:
                    filename = m.group(1)
                    extracted_bytes = body.removesuffix(b"\r\n")
                    break
        if extracted_bytes is None:
            raise HTTPException(status_code=400, detail="No se recibió ningún archivo en la petición.")
        raw = extracted_bytes

    try:
        item = await asyncio.to_thread(save_uploaded_media, filename, raw)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    return {"item": item}


@app.get("/api/library/stream")
async def api_library_stream(path: str = Query(..., min_length=1, max_length=1024)) -> FileResponse:
    target = Path(path)
    if not is_allowed_media_path(target):
        raise HTTPException(status_code=403, detail="Archivo fuera de las carpetas permitidas.")
    if not target.is_file():
        raise HTTPException(status_code=404, detail="El archivo multimedia no existe.")
    return FileResponse(
        path=target,
        media_type=guess_media_mime(target),
        headers={"X-Content-Type-Options": "nosniff", "Accept-Ranges": "bytes"},
    )


@app.get("/api/library/cover")
async def api_library_cover(path: str = Query(..., min_length=1, max_length=1024)) -> Response:
    target = Path(path)
    if not is_allowed_media_path(target):
        raise HTTPException(status_code=403, detail="Archivo fuera de las carpetas permitidas.")
    cover = await asyncio.to_thread(extract_embedded_cover, target)
    if cover is None:
        raise HTTPException(status_code=404, detail="Sin carátula embebida.")
    img_bytes, mime_type = cover
    return Response(
        content=img_bytes,
        media_type=mime_type,
        headers={"Cache-Control": "no-cache", "X-Content-Type-Options": "nosniff"},
    )


@app.post("/api/library/metadata/auto")
async def api_metadata_auto(req: MetadataLookupRequest) -> dict[str, object]:
    try:
        candidates = await asyncio.to_thread(lookup_metadata_online, req.query, req.limit)
        return {"results": candidates}
    except Exception as exc:
        raise HTTPException(status_code=502, detail=f"No se pudo buscar metadatos en línea: {exc}") from exc


@app.post("/api/library/metadata/apply")
async def api_metadata_apply(req: MetadataApplyRequest) -> dict[str, object]:
    target = Path(req.path)
    try:
        updated = await asyncio.to_thread(
            apply_audio_metadata,
            target,
            title=req.title,
            artist=req.artist,
            album=req.album,
            year=req.year,
            genre=req.genre,
            track=req.track,
            cover_url=req.cover_url,
            cover_base64=req.cover_base64,
        )
        return {"item": updated}
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except Exception as exc:
        raise HTTPException(status_code=500, detail=f"No se pudieron guardar los metadatos: {exc}") from exc


@app.get("/api/library/playlists")
async def api_library_playlists() -> dict[str, object]:
    return {"playlists": list_playlists()}


@app.post("/api/library/playlists")
async def api_library_create_playlist(req: PlaylistCreateRequest) -> dict[str, object]:
    try:
        created = create_playlist(req.name, req.kind, req.items)
        return {"playlist": created}
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@app.put("/api/library/playlists/{playlist_id}")
async def api_library_update_playlist(playlist_id: str, req: PlaylistUpdateRequest) -> dict[str, object]:
    try:
        updated = update_playlist(playlist_id, name=req.name, kind=req.kind, items=req.items)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    if updated is None:
        raise HTTPException(status_code=404, detail="Lista de reproducción no encontrada.")
    return {"playlist": updated}


@app.delete("/api/library/playlists/{playlist_id}")
async def api_library_delete_playlist(playlist_id: str) -> dict[str, bool]:
    if not delete_playlist(playlist_id):
        raise HTTPException(status_code=404, detail="Lista de reproducción no encontrada.")
    return {"deleted": True}


@app.get("/api/library/lyrics")
async def api_library_get_lyrics(path: str = Query(..., min_length=1, max_length=1024)) -> dict[str, object]:
    try:
        return await asyncio.to_thread(get_track_lyrics, Path(path))
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc


@app.post("/api/library/lyrics")
async def api_library_save_lyrics(req: LyricsSaveRequest) -> dict[str, object]:
    try:
        return await asyncio.to_thread(save_track_lyrics, Path(req.path), req.lyrics)
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@app.post("/api/library/lyrics/auto")
async def api_library_auto_lyrics(req: LyricsLookupRequest) -> dict[str, object]:
    try:
        results = await asyncio.to_thread(
            lookup_lyrics_online,
            req.query,
            req.artist,
            req.title,
            req.album,
        )
        return {"results": results}
    except Exception as exc:
        raise HTTPException(status_code=502, detail=f"No se pudo buscar la letra en línea: {exc}") from exc


@app.get("/api/library/subtitles")
async def api_library_get_subtitles(path: str = Query(..., min_length=1, max_length=1024)) -> dict[str, object]:
    try:
        return await asyncio.to_thread(get_video_subtitles, Path(path))
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc


@app.post("/api/library/subtitles/generate")
async def api_library_generate_subtitles(req: SubtitleGenerateRequest) -> dict[str, object]:
    try:
        return await asyncio.to_thread(generate_video_subtitles, Path(req.path), req.language)
    except PermissionError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
    except RuntimeError as exc:
        raise HTTPException(status_code=501, detail=str(exc)) from exc


def _require_desktop_usb() -> None:
    if not is_desktop_mode():
        raise HTTPException(status_code=403, detail="El Modo USB solo está disponible en la aplicación de escritorio.")


def _raise_usb_http_error(exc: Exception) -> None:
    if isinstance(exc, PermissionError):
        raise HTTPException(status_code=403, detail=str(exc)) from exc
    if isinstance(exc, FileNotFoundError):
        raise HTTPException(status_code=404, detail=str(exc)) from exc
    if isinstance(exc, ValueError):
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    raise HTTPException(status_code=500, detail=str(exc)) from exc


@app.get("/api/usb/drives")
async def api_usb_drives() -> dict[str, object]:
    _require_desktop_usb()
    drives = await asyncio.to_thread(list_usb_drives)
    return {"drives": drives}


@app.get("/api/usb/browse")
async def api_usb_browse(
    root: str = Query(..., min_length=1, max_length=512),
    path: str = Query(default="", max_length=512),
) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(browse_usb_directory, root, path)
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/mkdir")
async def api_usb_mkdir(req: UsbMkdirRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(
            create_usb_folder,
            req.root,
            req.parent_rel,
            req.name,
            car_safe=req.car_safe,
        )
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/rename")
async def api_usb_rename(req: UsbRenameRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(
            rename_usb_entry,
            req.root,
            req.path,
            req.new_name,
            car_safe=req.car_safe,
        )
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/delete")
async def api_usb_delete(req: UsbDeleteRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(delete_usb_entries, req.root, req.paths)
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/move")
async def api_usb_move(req: UsbMoveRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(move_usb_entries, req.root, req.paths, req.dest_rel)
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/organize")
async def api_usb_organize(req: UsbOrganizeRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(
            organize_usb_folder,
            req.root,
            req.target_rel,
            req.strategy,
            car_safe=req.car_safe,
        )
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/convert")
async def api_usb_convert(req: AudioConvertRequest) -> JobStatusResponse:
    _require_desktop_usb()
    try:
        req_usb = req.model_copy(update={"scope": "usb"})
        job = job_manager.create_convert_job(req_usb)
        return job.to_response()
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/ytmusic-scan")
async def api_usb_ytm_scan_start(req: UsbYtmScanRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return job_manager.create_usb_ytm_scan(req)
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.get("/api/usb/ytmusic-scan/{scan_id}")
async def api_usb_ytm_scan_status(scan_id: str) -> dict[str, object]:
    _require_desktop_usb()
    snap = job_manager.get_usb_ytm_scan(scan_id)
    if snap is None:
        raise HTTPException(status_code=404, detail="Escaneo no encontrado.")
    return snap


@app.post("/api/usb/ytmusic-scan/{scan_id}/cancel")
async def api_usb_ytm_scan_cancel(scan_id: str) -> dict[str, object]:
    _require_desktop_usb()
    snap = job_manager.cancel_usb_ytm_scan(scan_id)
    if snap is None:
        raise HTTPException(status_code=404, detail="Escaneo no encontrado.")
    return snap


@app.post("/api/usb/ytmusic-replace")
async def api_usb_ytm_replace(req: UsbYtmReplaceRequest) -> JobStatusResponse:
    _require_desktop_usb()
    try:
        job = job_manager.create_usb_ytm_replace_job(req)
        return job.to_response()
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/library/convert")
async def api_library_convert(req: AudioConvertRequest) -> JobStatusResponse:
    try:
        req_lib = req.model_copy(update={"scope": "library"})
        job = job_manager.create_convert_job(req_lib)
        return job.to_response()
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    except RuntimeError as exc:
        raise HTTPException(status_code=503, detail=str(exc)) from exc


@app.post("/api/usb/copy-from-library")
async def api_usb_copy_from_library(req: UsbCopyLibraryRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(
            copy_library_tracks_to_usb,
            req.root,
            req.dest_rel,
            req.source_paths,
            car_safe=req.car_safe,
            renumber=req.renumber,
        )
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.post("/api/usb/metadata/apply")
async def api_usb_metadata_apply(req: UsbMetadataApplyRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        item = await asyncio.to_thread(
            apply_usb_metadata,
            req.root,
            req.path,
            title=req.title,
            artist=req.artist,
            album=req.album,
            year=req.year,
            genre=req.genre,
            track=req.track,
            cover_url=req.cover_url,
            cover_base64=req.cover_base64,
        )
        return {"item": item}
    except Exception as exc:
        _raise_usb_http_error(exc)


@app.get("/api/usb/cover")
async def api_usb_cover(
    root: str = Query(..., min_length=1, max_length=512),
    path: str = Query(..., min_length=1, max_length=1024),
) -> Response:
    _require_desktop_usb()
    try:
        cover = await asyncio.to_thread(get_usb_cover, root, path)
    except Exception as exc:
        _raise_usb_http_error(exc)
    if cover is None:
        raise HTTPException(status_code=404, detail="Carátula incrustada no encontrada.")
    data, mime = cover
    return Response(
        content=data,
        media_type=mime,
        headers={
            "Cache-Control": "no-store",
            "X-Content-Type-Options": "nosniff",
        },
    )


@app.get("/api/usb/stream")
async def api_usb_stream(
    root: str = Query(..., min_length=1, max_length=512),
    path: str = Query(..., min_length=1, max_length=1024),
) -> FileResponse:
    _require_desktop_usb()
    try:
        resolved = await asyncio.to_thread(get_usb_stream_file, root, path)
    except Exception as exc:
        _raise_usb_http_error(exc)
    return FileResponse(
        path=resolved,
        media_type=guess_media_mime(resolved),
        headers={"Accept-Ranges": "bytes"},
    )


@app.post("/api/usb/eject")
async def api_usb_eject(req: UsbEjectRequest) -> dict[str, object]:
    _require_desktop_usb()
    try:
        return await asyncio.to_thread(eject_usb_drive, req.root)
    except Exception as exc:
        _raise_usb_http_error(exc)


app.mount("/static", StaticFiles(directory=STATIC_DIR), name="static")
