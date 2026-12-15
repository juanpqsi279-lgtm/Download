"""Local media library scanning, custom playlists, cover extraction, and metadata tagging."""

from __future__ import annotations

import base64
import hashlib
import json
import mimetypes
import os
import re
import struct
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import httpx

from app.config import USER_DATA_DIR, get_download_dir, resolve_binary
from app.jobs import job_manager
from app.media_service import validate_url

AUDIO_EXTS = {".mp3", ".m4a", ".flac", ".wav", ".opus", ".ogg", ".aac"}
VIDEO_EXTS = {".mp4", ".mkv", ".webm", ".mov", ".m4v"}
MEDIA_EXTS = AUDIO_EXTS | VIDEO_EXTS

IMPORTED_MEDIA_DIR = USER_DATA_DIR / "imported_media"
LIBRARY_REGISTRY_FILE = USER_DATA_DIR / "library_registry.json"
PLAYLISTS_FILE = USER_DATA_DIR / "playlists.json"

MAX_UPLOAD_BYTES = 500 * 1024 * 1024
MAX_COVER_BYTES = 5 * 1024 * 1024
MAX_DEVICE_MEDIA_FILES = 1500

SKIP_DIR_NAMES = {
    ".git",
    ".svn",
    ".venv",
    "venv",
    "node_modules",
    "__pycache__",
    "$recycle.bin",
    "system volume information",
    "appdata",
    "library",
}

COVER_FILENAMES = ("cover.jpg", "folder.jpg", "front.jpg", "album.jpg", "cover.png", "folder.png")

MIME_BY_EXT = {
    ".mp3": "audio/mpeg",
    ".m4a": "audio/mp4",
    ".aac": "audio/aac",
    ".flac": "audio/flac",
    ".wav": "audio/wav",
    ".opus": "audio/opus",
    ".ogg": "audio/ogg",
    ".mp4": "video/mp4",
    ".m4v": "video/mp4",
    ".mkv": "video/x-matroska",
    ".webm": "video/webm",
    ".mov": "video/quicktime",
}

_NOISE_TAG_RE = re.compile(
    r"(\(|\[)\s*(official\s*(music\s*)?video|official\s*audio|lyric(s)?(\s*video)?|"
    r"visualizer|audio|video\s*oficial|letra|hd|4k|hq|explicit|remastered(\s*\d{4})?|"
    r"feat\.?[^\)\]]*)\s*(\)|\])",
    re.IGNORECASE,
)
_INDEX_PREFIX_RE = re.compile(r"^\s*\d{1,3}\s*[-._)]\s*")

_state_lock = threading.Lock()
_probe_cache: dict[tuple[str, int, int], dict[str, Any]] = {}
_probe_cache_loaded = False
_cover_cache: dict[tuple[str, int], tuple[bytes, str] | None] = {}


def _covers_dir() -> Path:
    return USER_DATA_DIR / "covers"


def _lyrics_dir() -> Path:
    return USER_DATA_DIR / "lyrics"


def _subtitles_dir() -> Path:
    return USER_DATA_DIR / "subtitles"


def _probe_cache_file() -> Path:
    return USER_DATA_DIR / "probe_cache.json"


def _subprocess_kwargs() -> dict[str, Any]:
    kwargs: dict[str, Any] = {
        "capture_output": True,
        "timeout": 25,
        "check": False,
    }
    if sys.platform == "win32":
        kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    return kwargs


def guess_media_mime(path: Path) -> str:
    ext = path.suffix.lower()
    if ext in MIME_BY_EXT:
        return MIME_BY_EXT[ext]
    guessed, _ = mimetypes.guess_type(str(path))
    return guessed or "application/octet-stream"


def _path_key(path: Path | str) -> str:
    s = str(path)
    return s.lower() if sys.platform == "win32" else s


def _sidecar_cover_key(resolved: Path) -> str:
    return hashlib.sha256(_path_key(resolved).encode("utf-8")).hexdigest()[:24]


def _find_sidecar_cover(resolved: Path) -> Path | None:
    cdir = _covers_dir()
    key = _sidecar_cover_key(resolved)
    for ext in (".jpg", ".png"):
        cand = cdir / f"{key}{ext}"
        if cand.is_file() and cand.stat().st_size > 32:
            return cand
    return None


def _save_sidecar_cover(resolved: Path, image_bytes: bytes, ext_hint: str = ".jpg") -> Path:
    cdir = _covers_dir()
    cdir.mkdir(parents=True, exist_ok=True)
    key = _sidecar_cover_key(resolved)
    for old_ext in (".jpg", ".png"):
        old = cdir / f"{key}{old_ext}"
        if old.is_file():
            try:
                old.unlink()
            except OSError:
                pass
    ext = ".png" if "png" in ext_hint.lower() else ".jpg"
    target = cdir / f"{key}{ext}"
    target.write_bytes(image_bytes)
    return target


def _delete_sidecar_cover(resolved: Path) -> None:
    cdir = _covers_dir()
    key = _sidecar_cover_key(resolved)
    for ext in (".jpg", ".png"):
        cand = cdir / f"{key}{ext}"
        if cand.is_file():
            try:
                cand.unlink()
            except OSError:
                pass


def _find_folder_cover(dir_path: Path) -> Path | None:
    for fname in COVER_FILENAMES:
        cand = dir_path / fname
        if cand.is_file() and 64 < cand.stat().st_size <= MAX_COVER_BYTES:
            return cand
    return None


def _load_registry_data() -> dict[str, list[str]]:
    data: dict[str, list[str]] = {"imported_files": [], "extra_folders": []}
    if not LIBRARY_REGISTRY_FILE.is_file():
        return data
    try:
        raw = json.loads(LIBRARY_REGISTRY_FILE.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            for key in ("imported_files", "extra_folders"):
                vals = raw.get(key)
                if isinstance(vals, list):
                    data[key] = [str(p) for p in vals if isinstance(p, str) and p.strip()]
    except Exception:
        pass
    return data


def _save_registry_data(data: dict[str, list[str]]) -> None:
    USER_DATA_DIR.mkdir(parents=True, exist_ok=True)
    cleaned: dict[str, list[str]] = {}
    for key in ("imported_files", "extra_folders"):
        unique: list[str] = []
        seen: set[str] = set()
        for p in data.get(key, []):
            k = _path_key(p)
            if k not in seen:
                seen.add(k)
                unique.append(p)
        cleaned[key] = unique
    LIBRARY_REGISTRY_FILE.write_text(json.dumps(cleaned, indent=2, ensure_ascii=False), encoding="utf-8")


def _load_registry() -> list[str]:
    return _load_registry_data()["imported_files"]


def _save_registry(paths: list[str]) -> None:
    reg = _load_registry_data()
    reg["imported_files"] = paths
    _save_registry_data(reg)


def list_extra_folders() -> list[str]:
    with _state_lock:
        return [str(p) for p in _load_registry_data()["extra_folders"] if Path(p).is_dir()]


def add_scan_folder(raw_path: str) -> list[str]:
    candidate = Path((raw_path or "").strip()).resolve()
    if not candidate.is_dir():
        raise ValueError("La carpeta seleccionada no existe.")
    with _state_lock:
        reg = _load_registry_data()
        reg["extra_folders"].append(str(candidate))
        _save_registry_data(reg)
        return [str(p) for p in reg["extra_folders"] if Path(p).is_dir()]


def remove_scan_folder(raw_path: str) -> list[str]:
    target_key = _path_key(Path((raw_path or "").strip()).resolve()) if raw_path.strip() else ""
    with _state_lock:
        reg = _load_registry_data()
        reg["extra_folders"] = [
            p for p in reg["extra_folders"] if _path_key(Path(p).resolve()) != target_key
        ]
        _save_registry_data(reg)
        return [str(p) for p in reg["extra_folders"] if Path(p).is_dir()]


def _parse_xdg_dir(var_name: str) -> Path | None:
    if sys.platform == "win32":
        return None
    home = Path.home()
    xdg_config = os.getenv("XDG_CONFIG_HOME")
    user_dirs = (Path(xdg_config) if xdg_config else (home / ".config")) / "user-dirs.dirs"
    if not user_dirs.is_file():
        return None
    try:
        for line in user_dirs.read_text(encoding="utf-8", errors="ignore").splitlines():
            m = re.match(rf"^{re.escape(var_name)}\s*=\s*(.+)$", line.strip())
            if m:
                val = m.group(1).strip().strip('"').strip("'")
                val = val.replace("${HOME}", str(home)).replace("$HOME", str(home))
                p = Path(val).expanduser()
                if p.is_dir():
                    return p
    except Exception:
        pass
    return None


def get_device_media_dirs() -> list[tuple[Path, str]]:
    """Discover standard Music / Videos / Movies / Downloads folders for automatic library scan."""
    home = Path.home()
    dl_resolved = get_download_dir().resolve()
    candidates: list[tuple[Path | None, str]] = [
        (_parse_xdg_dir("XDG_MUSIC_DIR"), "Música"),
        (_parse_xdg_dir("XDG_VIDEOS_DIR"), "Videos"),
        (_parse_xdg_dir("XDG_DOWNLOAD_DIR"), "Descargas"),
        (home / "Music", "Música"),
        (home / "Música", "Música"),
        (home / "Videos", "Videos"),
        (home / "Vídeos", "Videos"),
        (home / "Movies", "Películas"),
        (home / "Downloads", "Descargas"),
        (home / "Descargas", "Descargas"),
    ]
    out: list[tuple[Path, str]] = []
    seen: set[str] = {_path_key(dl_resolved)}
    try:
        seen.add(_path_key(IMPORTED_MEDIA_DIR.resolve()))
    except Exception:
        pass

    for path_opt, label in candidates:
        if path_opt is None:
            continue
        try:
            res = path_opt.resolve()
        except Exception:
            continue
        if not res.is_dir():
            continue
        k = _path_key(res)
        if k in seen:
            continue
        seen.add(k)
        out.append((res, label))
    return out


def register_external_paths(raw_paths: list[str]) -> list[dict[str, Any]]:
    """Validate and register user-selected local audio/video paths into the library."""
    with _state_lock:
        current = _load_registry()
        existing_keys = {_path_key(p) for p in current}
        added: list[Path] = []
        for raw in raw_paths:
            candidate = Path(str(raw).strip())
            try:
                resolved = candidate.resolve()
            except Exception:
                continue
            if not resolved.is_file() or resolved.suffix.lower() not in MEDIA_EXTS:
                continue
            resolved_str = str(resolved)
            key = _path_key(resolved_str)
            if key not in existing_keys:
                existing_keys.add(key)
                current.append(resolved_str)
            added.append(resolved)
        _save_registry(current)
    return [_build_media_item(path, source="imported", folder_path="Importados", folder_group="Importados") for path in added]


def save_uploaded_media(filename: str, content: bytes) -> dict[str, Any]:
    """Store an uploaded audio/video file inside USER_DATA_DIR/imported_media."""
    if not content:
        raise ValueError("El archivo está vacío.")
    if len(content) > MAX_UPLOAD_BYTES:
        raise ValueError("El archivo supera el límite de 500 MB.")

    safe_name = Path(filename or "pista.mp3").name
    safe_name = re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", safe_name).strip() or "pista.mp3"
    ext = Path(safe_name).suffix.lower()
    if ext not in MEDIA_EXTS:
        raise ValueError(f"Formato no compatible ({ext or 'sin extensión'}).")

    IMPORTED_MEDIA_DIR.mkdir(parents=True, exist_ok=True)
    target = IMPORTED_MEDIA_DIR / safe_name
    if target.exists():
        stem = target.stem
        counter = 1
        while target.exists():
            target = IMPORTED_MEDIA_DIR / f"{stem} ({counter}){ext}"
            counter += 1

    target.write_bytes(content)
    return _build_media_item(target.resolve(), source="imported", folder_path="Importados", folder_group="Importados")


def _parse_track_tuple(raw: str) -> list[tuple[int, int]] | None:
    cleaned = (raw or "").strip()
    if not cleaned:
        return None
    parts = cleaned.split("/", 1)
    try:
        num = int(parts[0].strip())
    except ValueError:
        return None
    total = 0
    if len(parts) > 1:
        try:
            total = int(parts[1].strip())
        except ValueError:
            total = 0
    return [(max(0, num), max(0, total))]


def _probe_tags_mutagen(path: Path) -> dict[str, Any] | None:
    """Fast in-memory tag and artwork probe via mutagen (no subprocess)."""
    if path.suffix.lower() not in AUDIO_EXTS:
        return None
    try:
        import mutagen
        from mutagen.flac import Picture
        from mutagen.id3 import ID3
        from mutagen.mp4 import MP4

        mf = mutagen.File(str(path))
    except Exception:
        return None
    if mf is None:
        return None

    ext = path.suffix.lower()
    codec_map = {
        ".mp3": "MP3",
        ".m4a": "AAC",
        ".aac": "AAC",
        ".flac": "FLAC",
        ".opus": "OPUS",
        ".ogg": "VORBIS",
        ".wav": "PCM_S16LE",
    }

    result: dict[str, Any] = {
        "duration": None,
        "title": None,
        "artist": None,
        "album": None,
        "year": None,
        "genre": None,
        "track": None,
        "bitrate": None,
        "codec": codec_map.get(ext),
        "has_cover": False,
    }

    info = getattr(mf, "info", None)
    if info is not None:
        length = getattr(info, "length", None)
        if isinstance(length, (int, float)) and length > 0:
            result["duration"] = float(length)
        bitrate = getattr(info, "bitrate", None)
        if isinstance(bitrate, (int, float)) and bitrate > 0:
            result["bitrate"] = max(1, int(round(float(bitrate) / 1000.0)))

    tags = getattr(mf, "tags", None)
    if isinstance(mf, MP4) and tags is not None:
        def _mp4_first(key: str) -> str | None:
            vals = tags.get(key)
            if vals:
                s = str(vals[0]).strip()
                return s or None
            return None

        result["title"] = _mp4_first("\xa9nam")
        result["artist"] = _mp4_first("\xa9ART") or _mp4_first("aART")
        result["album"] = _mp4_first("\xa9alb")
        raw_date = _mp4_first("\xa9day") or ""
        if raw_date:
            ym = re.search(r"\d{4}", raw_date)
            result["year"] = ym.group(0) if ym else raw_date[:16]
        result["genre"] = _mp4_first("\xa9gen")
        trkn = tags.get("trkn")
        if trkn and isinstance(trkn[0], tuple):
            num, tot = trkn[0][0], trkn[0][1]
            if num:
                result["track"] = f"{num}/{tot}" if tot else str(num)
        result["has_cover"] = bool(tags.get("covr"))
        return result

    if isinstance(tags, ID3):
        def _id3_text(*keys: str) -> str | None:
            for key in keys:
                frame = tags.get(key)
                if frame is not None:
                    text = getattr(frame, "text", None)
                    val = str(text[0] if text else frame).strip()
                    if val:
                        return val
            return None

        result["title"] = _id3_text("TIT2")
        result["artist"] = _id3_text("TPE1", "TPE2")
        result["album"] = _id3_text("TALB")
        raw_date = _id3_text("TDRC", "TYER") or ""
        if raw_date:
            ym = re.search(r"\d{4}", raw_date)
            result["year"] = ym.group(0) if ym else raw_date[:16]
        result["genre"] = _id3_text("TCON")
        result["track"] = _id3_text("TRCK")
        result["has_cover"] = any(str(k).startswith("APIC") for k in tags.keys())
        return result

    if ext == ".wav" and tags is None:
        # WAV files without an 'id3 ' chunk may still carry RIFF INFO metadata read by ffprobe
        return None

    if tags is not None:
        lower_tags: dict[str, list[str]] = {}
        try:
            for k, v in tags.items():
                vals = [str(item).strip() for item in (v if isinstance(v, list) else [v]) if str(item).strip()]
                if vals:
                    lower_tags[str(k).lower()] = vals
        except Exception:
            return None

        def _v_first(*keys: str) -> str | None:
            for key in keys:
                vals = lower_tags.get(key)
                if vals:
                    return vals[0]
            return None

        result["title"] = _v_first("title")
        result["artist"] = _v_first("artist", "album_artist", "albumartist")
        result["album"] = _v_first("album")
        raw_date = _v_first("date", "year") or ""
        if raw_date:
            ym = re.search(r"\d{4}", raw_date)
            result["year"] = ym.group(0) if ym else raw_date[:16]
        result["genre"] = _v_first("genre")
        result["track"] = _v_first("tracknumber", "track")

        if getattr(mf, "pictures", None):
            result["has_cover"] = True
        else:
            for b64_pic in lower_tags.get("metadata_block_picture", []):
                try:
                    pic = Picture(base64.b64decode(b64_pic))
                    if len(pic.data) > 32:
                        result["has_cover"] = True
                        break
                except Exception:
                    continue
        return result

    return result


def _extract_cover_mutagen(resolved: Path) -> tuple[bytes, str] | None:
    """Extract embedded cover art directly in-memory using mutagen."""
    if resolved.suffix.lower() not in AUDIO_EXTS:
        return None
    try:
        import mutagen
        from mutagen.flac import Picture
        from mutagen.id3 import ID3
        from mutagen.mp4 import MP4, MP4Cover

        mf = mutagen.File(str(resolved))
    except Exception:
        return None
    if mf is None:
        return None

    tags = getattr(mf, "tags", None)
    if isinstance(mf, MP4) and tags is not None:
        covr = tags.get("covr")
        if covr:
            raw = bytes(covr[0])
            if len(raw) > 32:
                fmt = getattr(covr[0], "imageformat", None)
                mime = "image/png" if fmt == MP4Cover.FORMAT_PNG else _detect_image_mime(raw)
                return (raw, mime)
        return None

    if isinstance(tags, ID3):
        for k, frame in tags.items():
            if str(k).startswith("APIC") and getattr(frame, "data", None) and len(frame.data) > 32:
                mime = (getattr(frame, "mime", "") or _detect_image_mime(frame.data)).strip().lower()
                return (bytes(frame.data), mime)
        return None

    pics = getattr(mf, "pictures", None)
    if pics:
        pic = pics[0]
        if getattr(pic, "data", None) and len(pic.data) > 32:
            return (bytes(pic.data), (pic.mime or _detect_image_mime(pic.data)).strip().lower())

    if tags is not None:
        for b64_pic in tags.get("metadata_block_picture", []):
            try:
                pic = Picture(base64.b64decode(b64_pic))
                if len(pic.data) > 32:
                    return (bytes(pic.data), (pic.mime or _detect_image_mime(pic.data)).strip().lower())
            except Exception:
                continue
    return None


def _apply_metadata_mutagen(
    resolved: Path,
    *,
    title: str | None = None,
    artist: str | None = None,
    album: str | None = None,
    year: str | None = None,
    genre: str | None = None,
    track: str | None = None,
    cover_bytes: bytes | None = None,
    cover_mime: str | None = None,
) -> bool:
    """Write real embedded tags and cover art directly in-memory via mutagen for speed."""
    ext = resolved.suffix.lower()
    if ext not in {".mp3", ".m4a", ".flac", ".opus", ".ogg"}:
        return False

    try:
        import mutagen
        from mutagen.flac import FLAC, Picture
        from mutagen.id3 import APIC, ID3, TALB, TCON, TDRC, TIT2, TPE1, TPE2, TRCK, TYER
        from mutagen.mp4 import MP4, MP4Cover
    except Exception:
        return False

    prepared_cov_bytes = cover_bytes
    prepared_cov_mime = (cover_mime or "").strip().lower()
    if prepared_cov_bytes is not None and len(prepared_cov_bytes) > 32:
        if not prepared_cov_mime:
            prepared_cov_mime = _detect_image_mime(prepared_cov_bytes)
        if prepared_cov_mime not in {"image/jpeg", "image/png"}:
            converted = _convert_image_to_jpeg(prepared_cov_bytes)
            if not converted:
                return False
            prepared_cov_bytes = converted
            prepared_cov_mime = "image/jpeg"

    try:
        if ext == ".mp3":
            try:
                id3 = ID3(str(resolved))
            except Exception:
                id3 = ID3()

            def _set_id3(frame_cls: Any, frame_id: str, val: str | None) -> None:
                if val is None:
                    return
                id3.delall(frame_id)
                cleaned = val.strip()
                if cleaned:
                    id3.add(frame_cls(encoding=3, text=[cleaned]))

            _set_id3(TIT2, "TIT2", title)
            _set_id3(TPE1, "TPE1", artist)
            _set_id3(TPE2, "TPE2", artist)
            _set_id3(TALB, "TALB", album)
            if year is not None:
                id3.delall("TDRC")
                id3.delall("TYER")
                cleaned_yr = year.strip()
                if cleaned_yr:
                    ym = re.search(r"\d{4}", cleaned_yr)
                    yr_str = ym.group(0) if ym else cleaned_yr[:16]
                    id3.add(TDRC(encoding=3, text=[yr_str]))
                    id3.add(TYER(encoding=3, text=[yr_str]))
            _set_id3(TCON, "TCON", genre)
            _set_id3(TRCK, "TRCK", track)

            if prepared_cov_bytes is not None:
                id3.delall("APIC")
                id3.add(
                    APIC(
                        encoding=3,
                        mime=prepared_cov_mime or "image/jpeg",
                        type=3,
                        desc="Cover (front)",
                        data=prepared_cov_bytes,
                    )
                )
            id3.save(str(resolved), v2_version=3, v1=2)
            return True

        if ext == ".m4a":
            mp4 = MP4(str(resolved))
            if mp4.tags is None:
                mp4.add_tags()

            def _set_mp4(key: str, val: str | None) -> None:
                if val is None:
                    return
                cleaned = val.strip()
                if cleaned:
                    mp4.tags[key] = [cleaned]
                else:
                    mp4.tags.pop(key, None)

            _set_mp4("\xa9nam", title)
            _set_mp4("\xa9ART", artist)
            _set_mp4("aART", artist)
            _set_mp4("\xa9alb", album)
            _set_mp4("\xa9day", year)
            _set_mp4("\xa9gen", genre)
            if track is not None:
                parsed_trkn = _parse_track_tuple(track)
                if parsed_trkn:
                    mp4.tags["trkn"] = parsed_trkn
                else:
                    mp4.tags.pop("trkn", None)
            if prepared_cov_bytes is not None:
                img_fmt = (
                    MP4Cover.FORMAT_PNG
                    if prepared_cov_mime == "image/png"
                    else MP4Cover.FORMAT_JPEG
                )
                mp4.tags["covr"] = [MP4Cover(prepared_cov_bytes, imageformat=img_fmt)]
            mp4.save()
            return True

        if ext in {".flac", ".opus", ".ogg"}:
            mf = FLAC(str(resolved)) if ext == ".flac" else mutagen.File(str(resolved))
            if mf is None:
                return False
            if mf.tags is None:
                mf.add_tags()

            def _set_vorbis(key: str, val: str | None) -> None:
                if val is None:
                    return
                cleaned = val.strip()
                if cleaned:
                    mf.tags[key] = [cleaned]
                else:
                    mf.tags.pop(key, None)

            _set_vorbis("TITLE", title)
            _set_vorbis("ARTIST", artist)
            _set_vorbis("ALBUM_ARTIST", artist)
            _set_vorbis("ALBUM", album)
            _set_vorbis("DATE", year)
            _set_vorbis("GENRE", genre)
            _set_vorbis("TRACKNUMBER", track)

            if prepared_cov_bytes is not None:
                pic = Picture()
                pic.type = 3
                pic.mime = prepared_cov_mime or "image/jpeg"
                pic.desc = "Cover (front)"
                pic.data = prepared_cov_bytes
                if ext == ".flac":
                    mf.clear_pictures()
                    mf.add_picture(pic)
                else:
                    mf.tags["METADATA_BLOCK_PICTURE"] = [
                        base64.b64encode(pic.write()).decode("ascii")
                    ]
            mf.save()
            return True
    except Exception:
        return False
    return False


def is_allowed_media_path(target: Path) -> bool:
    """Allow local streaming/tagging for download dir, device media dirs, extra folders, or registered tracks."""
    try:
        resolved = target.resolve()
    except Exception:
        return False

    if resolved.suffix.lower() not in MEDIA_EXTS:
        return False
    if job_manager.is_known_saved_file(resolved):
        return True

    allowed_roots: list[Path] = [get_download_dir(), IMPORTED_MEDIA_DIR]
    allowed_roots.extend(p for p, _ in get_device_media_dirs())
    allowed_roots.extend(Path(p) for p in list_extra_folders())

    for root in allowed_roots:
        try:
            root_res = root.resolve()
            if resolved == root_res or root_res in resolved.parents:
                return True
        except Exception:
            continue

    target_key = _path_key(resolved)
    with _state_lock:
        for reg in _load_registry():
            try:
                if _path_key(Path(reg).resolve()) == target_key:
                    return True
            except Exception:
                continue
    return False


def _ensure_disk_cache_loaded() -> None:
    global _probe_cache_loaded
    if _probe_cache_loaded:
        return
    _probe_cache_loaded = True
    cache_file = _probe_cache_file()
    if not cache_file.is_file():
        return
    try:
        raw = json.loads(cache_file.read_text(encoding="utf-8"))
        if isinstance(raw, list):
            for entry in raw[-1500:]:
                if isinstance(entry, dict) and isinstance(entry.get("k"), list) and len(entry["k"]) == 3:
                    key = (str(entry["k"][0]), int(entry["k"][1]), int(entry["k"][2]))
                    if isinstance(entry.get("v"), dict):
                        _probe_cache[key] = entry["v"]
    except Exception:
        pass


def _flush_disk_cache() -> None:
    try:
        cache_file = _probe_cache_file()
        cache_file.parent.mkdir(parents=True, exist_ok=True)
        with _state_lock:
            items = [{"k": [k[0], k[1], k[2]], "v": v} for k, v in list(_probe_cache.items())[-1500:]]
        cache_file.write_text(json.dumps(items, ensure_ascii=False), encoding="utf-8")
    except Exception:
        pass


def _probe_media_tags(path: Path, st_mtime_ns: int, st_size: int) -> dict[str, Any]:
    cache_key = (str(path), st_mtime_ns, st_size)
    with _state_lock:
        _ensure_disk_cache_loaded()
        cached = _probe_cache.get(cache_key)
    if cached is not None:
        return dict(cached)

    fast_result = _probe_tags_mutagen(path)
    if fast_result is not None:
        if not fast_result.get("has_cover") and path.suffix.lower() == ".wav":
            try:
                if _extract_existing_wav_apic(path.read_bytes()) is not None:
                    fast_result["has_cover"] = True
            except OSError:
                pass
        with _state_lock:
            if len(_probe_cache) > 1500:
                _probe_cache.clear()
            _probe_cache[cache_key] = dict(fast_result)
        return fast_result

    result: dict[str, Any] = {
        "duration": None,
        "title": None,
        "artist": None,
        "album": None,
        "year": None,
        "genre": None,
        "track": None,
        "bitrate": None,
        "codec": None,
        "has_cover": False,
    }

    ffprobe = resolve_binary("ffprobe")
    if ffprobe:
        cmd = [
            ffprobe,
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            str(path),
        ]
        try:
            proc = subprocess.run(cmd, **_subprocess_kwargs())
            if proc.returncode == 0 and proc.stdout:
                data = json.loads(proc.stdout.decode("utf-8", errors="ignore"))
                fmt = data.get("format") or {}
                streams = data.get("streams") or []
                tags: dict[str, str] = {}
                for stream in streams:
                    if stream.get("codec_type") == "audio":
                        for k, v in (stream.get("tags") or {}).items():
                            if v is not None and str(v).strip():
                                tags.setdefault(str(k).lower(), str(v).strip())
                for k, v in (fmt.get("tags") or {}).items():
                    if v is not None and str(v).strip():
                        tags[str(k).lower()] = str(v).strip()

                dur_raw = fmt.get("duration")
                if dur_raw is not None:
                    try:
                        result["duration"] = max(0.0, float(dur_raw))
                    except (TypeError, ValueError):
                        pass
                br_raw = fmt.get("bit_rate")
                if br_raw is not None:
                    try:
                        result["bitrate"] = max(1, int(round(int(br_raw) / 1000)))
                    except (TypeError, ValueError):
                        pass

                result["title"] = tags.get("title") or None
                result["artist"] = tags.get("artist") or tags.get("album_artist") or None
                result["album"] = tags.get("album") or None
                raw_date = tags.get("date") or tags.get("year") or ""
                if raw_date:
                    year_match = re.search(r"\d{4}", raw_date)
                    result["year"] = year_match.group(0) if year_match else raw_date[:16]
                result["genre"] = tags.get("genre") or None
                result["track"] = tags.get("track") or tags.get("tracknumber") or None

                is_audio = path.suffix.lower() in AUDIO_EXTS
                for stream in streams:
                    disp = stream.get("disposition") or {}
                    codec_type = stream.get("codec_type")
                    if disp.get("attached_pic") == 1 or (is_audio and codec_type == "video"):
                        result["has_cover"] = True
                    if result["codec"] is None:
                        if is_audio and codec_type == "audio":
                            result["codec"] = str(stream.get("codec_name") or "").upper() or None
                        elif not is_audio and codec_type == "video":
                            result["codec"] = str(stream.get("codec_name") or "").upper() or None
        except Exception:
            pass

    with _state_lock:
        if len(_probe_cache) > 1500:
            _probe_cache.clear()
        _probe_cache[cache_key] = dict(result)
    return result


def _build_media_item(
    path: Path,
    source: str,
    folder_path: str = "",
    folder_group: str | None = None,
) -> dict[str, Any]:
    stat = path.stat()
    ext = path.suffix.lower()
    kind = "audio" if ext in AUDIO_EXTS else "video"
    meta = probe_media_tags_direct(path, stat_mtime_ns=stat.st_mtime_ns, stat_size=stat.st_size)

    if source == "usb":
        has_cover = bool(meta["has_cover"])
    else:
        has_cover = bool(meta["has_cover"]) or (_find_sidecar_cover(path) is not None) or (_find_folder_cover(path.parent) is not None)

    return {
        "path": str(path),
        "filename": path.name,
        "title": meta["title"] or path.stem,
        "artist": meta["artist"] or "",
        "album": meta["album"] or "",
        "year": meta["year"] or "",
        "genre": meta["genre"] or "",
        "track": meta["track"] or "",
        "kind": kind,
        "ext": ext.lstrip(".").upper(),
        "mime": guess_media_mime(path),
        "duration": meta["duration"],
        "bitrate": meta["bitrate"],
        "codec": meta["codec"],
        "size": stat.st_size,
        "mtime": stat.st_mtime,
        "has_cover": has_cover,
        "source": source,
        "folder_path": folder_path or (folder_group or "!Download"),
        "folder_group": folder_group,
    }


def scan_library(scope: str = "all") -> list[dict[str, Any]]:
    """Scan download_dir, imported_media, registered tracks, and (when scope='all') OS media dirs."""
    include_device = (scope or "all").lower() != "app"
    dl_dir = get_download_dir()
    candidates: list[tuple[Path, str, str, str | None]] = []
    seen_keys: set[str] = set()

    def _collect(file_path: Path, source: str, root_dir: Path | None, root_label: str) -> None:
        try:
            resolved = file_path.resolve()
        except Exception:
            return
        if not resolved.is_file() or resolved.suffix.lower() not in MEDIA_EXTS:
            return
        if resolved.name.startswith(".") or ".tagging_tmp" in resolved.name:
            return
        key = _path_key(resolved)
        if key in seen_keys:
            return
        seen_keys.add(key)

        folder_path = root_label
        group: str | None = root_label
        if root_dir is not None:
            try:
                rel_dir = resolved.parent.relative_to(root_dir.resolve())
                rel_parts = [p for p in rel_dir.parts if p != "."]
                if rel_parts:
                    folder_path = f"{root_label}/" + "/".join(rel_parts)
                    group = rel_parts[-1]
                elif source == "downloaded":
                    folder_path = root_label
                    group = None
            except Exception:
                pass
        candidates.append((resolved, source, folder_path, group))

    def _walk_limited(root: Path, source: str, root_label: str, max_depth: int = 3, max_total: int = 2500) -> None:
        if not root.is_dir():
            return
        root_res = root.resolve()
        for current_root, dirs, files in os.walk(root_res):
            if len(candidates) >= max_total:
                break
            curr_path = Path(current_root)
            try:
                depth = len(curr_path.relative_to(root_res).parts)
            except ValueError:
                depth = 0
            dirs[:] = [
                d
                for d in dirs
                if not d.startswith(".") and d.lower() not in SKIP_DIR_NAMES and depth < max_depth
            ]
            for name in files:
                if len(candidates) >= max_total:
                    break
                _collect(curr_path / name, source=source, root_dir=root_res, root_label=root_label)

    _walk_limited(dl_dir, source="downloaded", root_label=dl_dir.name or "!Download", max_depth=3)
    _walk_limited(IMPORTED_MEDIA_DIR, source="imported", root_label="Importados", max_depth=2)

    with _state_lock:
        registered = _load_registry()
    valid_registered: list[str] = []
    changed_registry = False
    for reg_str in registered:
        p = Path(reg_str)
        if p.is_file():
            valid_registered.append(reg_str)
            _collect(p, source="imported", root_dir=None, root_label=p.parent.name or "Importados")
        else:
            changed_registry = True
    if changed_registry:
        with _state_lock:
            _save_registry(valid_registered)

    if include_device:
        for dev_dir, dev_label in get_device_media_dirs():
            _walk_limited(dev_dir, source="device", root_label=dev_label, max_depth=4, max_total=MAX_DEVICE_MEDIA_FILES)
        for extra_str in list_extra_folders():
            extra_p = Path(extra_str)
            _walk_limited(extra_p, source="device", root_label=extra_p.name or extra_str, max_depth=4, max_total=MAX_DEVICE_MEDIA_FILES)

    def _build_safe(entry: tuple[Path, str, str, str | None]) -> dict[str, Any] | None:
        p, src, fpath, fgrp = entry
        try:
            return _build_media_item(p, source=src, folder_path=fpath, folder_group=fgrp)
        except OSError:
            return None

    with ThreadPoolExecutor(max_workers=6) as pool:
        built = [res for res in pool.map(_build_safe, candidates) if res is not None]

    _flush_disk_cache()
    built.sort(key=lambda item: float(item.get("mtime") or 0.0), reverse=True)
    return built


def extract_embedded_cover(path: Path) -> tuple[bytes, str] | None:
    """Extract cover art from embedded tags first, falling back to sidecar store or folder cover."""
    if not is_allowed_media_path(path) or not path.is_file():
        return None
    resolved = path.resolve()
    mtime_ns = resolved.stat().st_mtime_ns

    cache_key = (str(resolved), mtime_ns)
    with _state_lock:
        if cache_key in _cover_cache and _cover_cache[cache_key] is not None:
            return _cover_cache[cache_key]

    cover_result: tuple[bytes, str] | None = _extract_cover_mutagen(resolved)
    if cover_result is None and resolved.suffix.lower() == ".wav":
        try:
            cover_result = _extract_existing_wav_apic(resolved.read_bytes())
        except OSError:
            cover_result = None

    ffmpeg = resolve_binary("ffmpeg")
    if cover_result is None and ffmpeg:
        is_video = resolved.suffix.lower() in VIDEO_EXTS
        candidates_cmds: list[list[str]] = []
        if is_video:
            candidates_cmds.append([
                ffmpeg,
                "-v",
                "error",
                "-ss",
                "1",
                "-i",
                str(resolved),
                "-an",
                "-vcodec",
                "mjpeg",
                "-vf",
                "scale=640:-2",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-",
            ])
        candidates_cmds.append([
            ffmpeg,
            "-v",
            "error",
            "-i",
            str(resolved),
            "-an",
            "-vcodec",
            "mjpeg",
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-",
        ])
        for cmd in candidates_cmds:
            try:
                proc = subprocess.run(cmd, **_subprocess_kwargs())
                if proc.returncode == 0 and proc.stdout and len(proc.stdout) > 64:
                    cover_result = (proc.stdout, "image/jpeg")
                    break
            except Exception:
                cover_result = None

    if cover_result is None:
        sidecar = _find_sidecar_cover(resolved)
        if sidecar is not None:
            mime = "image/png" if sidecar.suffix.lower() == ".png" else "image/jpeg"
            cover_result = (sidecar.read_bytes(), mime)

    if cover_result is None:
        folder_cov = _find_folder_cover(resolved.parent)
        if folder_cov is not None:
            mime = "image/png" if folder_cov.suffix.lower() == ".png" else "image/jpeg"
            cover_result = (folder_cov.read_bytes(), mime)

    with _state_lock:
        if len(_cover_cache) > 256:
            _cover_cache.clear()
        _cover_cache[cache_key] = cover_result
    return cover_result


def clean_track_query(raw: str) -> str:
    """Clean noisy YouTube/filename tokens into a search-friendly song query."""
    text = (raw or "").strip()
    if "." in text:
        stem = Path(text).stem
        if stem:
            text = stem
    text = _INDEX_PREFIX_RE.sub("", text)
    text = _NOISE_TAG_RE.sub(" ", text)
    text = text.replace("_", " ")
    text = re.sub(r"\s{2,}", " ", text).strip(" -–—|")
    return text or (raw or "").strip()


def lookup_metadata_online(query: str, limit: int = 6) -> list[dict[str, Any]]:
    """Query Apple iTunes Search API for matching song metadata and cover art."""
    cleaned = clean_track_query(query)
    if not cleaned:
        return []

    resp = httpx.get(
        "https://itunes.apple.com/search",
        params={
            "term": cleaned,
            "media": "music",
            "entity": "song",
            "limit": max(1, min(12, int(limit))),
        },
        timeout=10.0,
        headers={"User-Agent": "!Download-Metadata/1.6.1"},
    )
    resp.raise_for_status()
    payload = resp.json()
    raw_results = payload.get("results") or []

    candidates: list[dict[str, Any]] = []
    for entry in raw_results:
        if not isinstance(entry, dict):
            continue
        title = str(entry.get("trackName") or "").strip()
        artist = str(entry.get("artistName") or "").strip()
        if not title and not artist:
            continue
        art = str(entry.get("artworkUrl100") or entry.get("artworkUrl60") or "").strip()
        if art:
            art = re.sub(r"\d+x\d+bb\.", "600x600bb.", art)
        rel_date = str(entry.get("releaseDate") or "")
        year_match = re.search(r"\d{4}", rel_date)
        track_num = entry.get("trackNumber")
        track_count = entry.get("trackCount")
        if track_num and track_count:
            track_str = f"{track_num}/{track_count}"
        elif track_num:
            track_str = str(track_num)
        else:
            track_str = ""
        dur_ms = entry.get("trackTimeMillis")
        duration = round(float(dur_ms) / 1000.0, 1) if isinstance(dur_ms, (int, float)) else None

        candidates.append(
            {
                "title": title,
                "artist": artist,
                "album": str(entry.get("collectionName") or "").strip(),
                "year": year_match.group(0) if year_match else "",
                "genre": str(entry.get("primaryGenreName") or "").strip(),
                "track": track_str,
                "cover_url": art,
                "duration": duration,
            }
        )
    return candidates


def _resolve_cover_temp_file(
    cover_url: str | None,
    cover_base64: str | None,
    work_dir: Path,
) -> Path | None:
    if cover_base64 and cover_base64.strip():
        raw_b64 = cover_base64.strip()
        ext = ".jpg"
        if raw_b64.startswith("data:"):
            header, _, b64_part = raw_b64.partition(",")
            if "png" in header.lower():
                ext = ".png"
            raw_b64 = b64_part
        decoded = base64.b64decode(raw_b64, validate=False)
        if not decoded or len(decoded) > MAX_COVER_BYTES:
            raise ValueError("La imagen de carátula no es válida o supera los 5 MB.")
        out = work_dir / f"cover_{uuid.uuid4().hex[:8]}{ext}"
        out.write_bytes(decoded)
        return out

    if cover_url and cover_url.strip():
        cleaned_url = validate_url(cover_url.strip())
        resp = httpx.get(
            cleaned_url,
            timeout=12.0,
            follow_redirects=True,
            headers={"User-Agent": "!Download-Cover/1.6.1"},
        )
        if resp.status_code != 200:
            raise ValueError("No se pudo descargar la imagen de carátula seleccionada.")
        ctype = resp.headers.get("content-type", "").split(";")[0].strip().lower()
        if not ctype.startswith("image/"):
            raise ValueError("El enlace de carátula no apunta a una imagen válida.")
        if len(resp.content) > MAX_COVER_BYTES:
            raise ValueError("La imagen de carátula supera los 5 MB.")
        ext = ".png" if "png" in ctype else ".jpg"
        out = work_dir / f"cover_{uuid.uuid4().hex[:8]}{ext}"
        out.write_bytes(resp.content)
        return out

    return None


def _invalidate_caches_for(resolved: Path) -> None:
    path_str = str(resolved)
    with _state_lock:
        for k in [k for k in _probe_cache if k[0] == path_str]:
            _probe_cache.pop(k, None)
        for k in [k for k in _cover_cache if k[0] == path_str]:
            _cover_cache.pop(k, None)


def _detect_image_mime(image_bytes: bytes, fallback_ext: str = ".jpg") -> str:
    if image_bytes.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if image_bytes.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if image_bytes.startswith(b"RIFF") and image_bytes[8:12] == b"WEBP":
        return "image/webp"
    return "image/png" if "png" in fallback_ext.lower() else "image/jpeg"


def _convert_image_to_jpeg(image_bytes: bytes, src_ext: str = ".webp") -> bytes | None:
    ffmpeg = resolve_binary("ffmpeg")
    if not ffmpeg:
        return None
    tmp_dir = Path(tempfile.mkdtemp(prefix="exclaim_cov_"))
    try:
        src = tmp_dir / f"in{src_ext if src_ext.startswith('.') else '.' + src_ext}"
        dst = tmp_dir / "out.jpg"
        src.write_bytes(image_bytes)
        proc = subprocess.run(
            [ffmpeg, "-y", "-v", "error", "-i", str(src), "-frames:v", "1", "-q:v", "2", str(dst)],
            **_subprocess_kwargs(),
        )
        if proc.returncode == 0 and dst.is_file() and dst.stat().st_size > 32:
            return dst.read_bytes()
    except Exception:
        pass
    finally:
        for child in tmp_dir.glob("*"):
            try:
                child.unlink()
            except OSError:
                pass
        try:
            tmp_dir.rmdir()
        except OSError:
            pass
    return None


def _replace_file_with_retry(src_tmp: Path, dst_target: Path) -> None:
    last_exc: PermissionError | None = None
    for attempt in range(4):
        try:
            os.replace(src_tmp, dst_target)
            return
        except PermissionError as exc:
            last_exc = exc
            if attempt < 3:
                time.sleep(0.15)
    raise RuntimeError("El archivo está en uso; pausa la reproducción e inténtalo de nuevo.") from last_exc


def _decode_synchsafe(raw4: bytes) -> int:
    return ((raw4[0] & 0x7F) << 21) | ((raw4[1] & 0x7F) << 14) | ((raw4[2] & 0x7F) << 7) | (raw4[3] & 0x7F)


def _encode_synchsafe(size: int) -> bytes:
    return bytes([
        (size >> 21) & 0x7F,
        (size >> 14) & 0x7F,
        (size >> 7) & 0x7F,
        size & 0x7F,
    ])


def _extract_apic_from_id3(tag_bytes: bytes) -> tuple[bytes, str] | None:
    if len(tag_bytes) < 10 or tag_bytes[:3] != b"ID3":
        return None
    major_ver = tag_bytes[3]
    if major_ver not in (3, 4):
        return None
    tag_size = _decode_synchsafe(tag_bytes[6:10])
    pos = 10
    if tag_bytes[5] & 0x40 and pos + 4 <= len(tag_bytes):
        ext_hdr = _decode_synchsafe(tag_bytes[pos : pos + 4]) if major_ver == 4 else struct.unpack_from(">I", tag_bytes, pos)[0]
        pos += ext_hdr if major_ver == 4 else ext_hdr + 4
    limit = min(len(tag_bytes), 10 + tag_size)

    while pos + 10 <= limit:
        fid = tag_bytes[pos : pos + 4]
        if fid == b"\x00\x00\x00\x00" or not all(65 <= b <= 90 or 48 <= b <= 57 for b in fid):
            break
        raw_sz = tag_bytes[pos + 4 : pos + 8]
        frame_size = _decode_synchsafe(raw_sz) if major_ver == 4 else struct.unpack_from(">I", raw_sz, 0)[0]
        pos += 10
        if frame_size <= 0 or pos + frame_size > limit:
            break
        payload = tag_bytes[pos : pos + frame_size]
        pos += frame_size
        if fid != b"APIC" or len(payload) < 5:
            continue

        enc = payload[0]
        nul_mime = payload.find(b"\x00", 1)
        if nul_mime < 0 or nul_mime + 2 >= len(payload):
            continue
        mime = payload[1:nul_mime].decode("ascii", errors="ignore").strip().lower() or "image/jpeg"
        dpos = nul_mime + 2  # skip \x00 + picture type byte
        if enc in (1, 2):
            end_desc = dpos
            found = False
            while end_desc + 1 < len(payload):
                if payload[end_desc] == 0 and payload[end_desc + 1] == 0:
                    dpos = end_desc + 2
                    found = True
                    break
                end_desc += 2
            if not found:
                continue
        else:
            nul_desc = payload.find(b"\x00", dpos)
            if nul_desc < 0:
                continue
            dpos = nul_desc + 1
        img = payload[dpos:]
        if len(img) > 32:
            return (img, mime)
    return None


def _extract_existing_wav_apic(wav_bytes: bytes) -> tuple[bytes, str] | None:
    if len(wav_bytes) < 12 or wav_bytes[:4] != b"RIFF" or wav_bytes[8:12] != b"WAVE":
        return None
    pos = 12
    total = len(wav_bytes)
    while pos + 8 <= total:
        cid = wav_bytes[pos : pos + 4]
        csize = struct.unpack_from("<I", wav_bytes, pos + 4)[0]
        cstart = pos + 8
        cend = min(total, cstart + csize)
        if cid.lower() == b"id3 ":
            apic = _extract_apic_from_id3(wav_bytes[cstart:cend])
            if apic is not None:
                return apic
        pos = cend + (csize & 1)
    return None


def _build_id3v23_tag(
    *,
    title: str | None = None,
    artist: str | None = None,
    album: str | None = None,
    year: str | None = None,
    genre: str | None = None,
    track: str | None = None,
    cover_bytes: bytes | None = None,
    cover_mime: str | None = None,
) -> bytes:
    frames = bytearray()

    def _append_frame(fid: str, payload: bytes) -> None:
        frames.extend(fid.encode("ascii"))
        frames.extend(struct.pack(">I", len(payload)))
        frames.extend(b"\x00\x00")
        frames.extend(payload)

    def _add_text(fid: str, value: str | None) -> None:
        cleaned = (value or "").strip()
        if not cleaned:
            return
        _append_frame(fid, b"\x01" + cleaned.encode("utf-16"))

    _add_text("TIT2", title)
    _add_text("TPE1", artist)
    _add_text("TPE2", artist)
    _add_text("TALB", album)
    year_cleaned = (year or "").strip()
    if year_cleaned:
        ym = re.search(r"\d{4}", year_cleaned)
        _add_text("TYER", ym.group(0) if ym else year_cleaned[:16])
    _add_text("TCON", genre)
    _add_text("TRCK", track)

    if cover_bytes and len(cover_bytes) > 32:
        mime = (cover_mime or _detect_image_mime(cover_bytes)).strip().lower()
        if mime not in {"image/jpeg", "image/png"}:
            converted = _convert_image_to_jpeg(cover_bytes)
            if converted:
                cover_bytes = converted
                mime = "image/jpeg"
        apic_payload = b"\x00" + mime.encode("ascii", errors="ignore") + b"\x00\x03\x00" + cover_bytes
        _append_frame("APIC", apic_payload)

    return b"ID3\x03\x00\x00" + _encode_synchsafe(len(frames)) + bytes(frames)


def embed_id3v2_into_wav(
    wav_path: Path,
    *,
    title: str | None = None,
    artist: str | None = None,
    album: str | None = None,
    year: str | None = None,
    genre: str | None = None,
    track: str | None = None,
    cover_bytes: bytes | None = None,
    cover_mime: str | None = None,
) -> None:
    """Write or replace an ID3v2.3 RIFF 'id3 ' chunk (text tags + APIC cover) in a WAV file."""
    raw = wav_path.read_bytes()
    if len(raw) < 12 or raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
        raise ValueError("El archivo WAV no tiene una cabecera RIFF válida.")

    if cover_bytes is None:
        existing_apic = _extract_existing_wav_apic(raw)
        if existing_apic is not None:
            cover_bytes, cover_mime = existing_apic

    out = bytearray(raw[:12])
    pos = 12
    total = len(raw)
    while pos + 8 <= total:
        cid = raw[pos : pos + 4]
        csize = struct.unpack_from("<I", raw, pos + 4)[0]
        cstart = pos + 8
        cend = min(total, cstart + csize)
        padded_end = min(total, cend + (csize & 1))
        if cid.lower() != b"id3 ":
            chunk_body = raw[cstart:cend]
            out.extend(cid)
            out.extend(struct.pack("<I", len(chunk_body)))
            out.extend(chunk_body)
            if len(chunk_body) % 2 == 1:
                out.append(0)
        pos = padded_end

    id3_tag = _build_id3v23_tag(
        title=title,
        artist=artist,
        album=album,
        year=year,
        genre=genre,
        track=track,
        cover_bytes=cover_bytes,
        cover_mime=cover_mime,
    )
    if len(out) % 2 == 1:
        out.append(0)
    out.extend(b"id3 ")
    out.extend(struct.pack("<I", len(id3_tag)))
    out.extend(id3_tag)
    if len(id3_tag) % 2 == 1:
        out.append(0)

    struct.pack_into("<I", out, 4, len(out) - 8)

    tmp_wav = wav_path.with_name(f"{wav_path.stem}.id3_tmp{wav_path.suffix}")
    try:
        tmp_wav.write_bytes(bytes(out))
        _replace_file_with_retry(tmp_wav, wav_path)
    finally:
        if tmp_wav.exists():
            try:
                tmp_wav.unlink()
            except OSError:
                pass


def probe_media_tags_direct(
    path: Path,
    *,
    stat_mtime_ns: int | None = None,
    stat_size: int | None = None,
) -> dict[str, Any]:
    """Probe media tags directly from a file without checking library allowlists."""
    resolved = path.resolve()
    if stat_mtime_ns is None or stat_size is None:
        st = resolved.stat()
        stat_mtime_ns = st.st_mtime_ns
        stat_size = st.st_size
    meta = _probe_media_tags(resolved, stat_mtime_ns, stat_size)
    if not meta.get("has_cover") and resolved.suffix.lower() == ".wav":
        try:
            if _extract_existing_wav_apic(resolved.read_bytes()) is not None:
                meta["has_cover"] = True
        except OSError:
            pass
    return meta


def extract_embedded_cover_only(resolved: Path) -> tuple[bytes, str] | None:
    """Extract cover art stored strictly inside the media file binary (no sidecar files)."""
    if not resolved.is_file():
        return None
    fast_cover = _extract_cover_mutagen(resolved)
    if fast_cover is not None:
        return fast_cover
    ext = resolved.suffix.lower()
    if ext == ".wav":
        try:
            apic = _extract_existing_wav_apic(resolved.read_bytes())
            if apic is not None:
                return apic
        except OSError:
            pass
    if ext in VIDEO_EXTS:
        ffmpeg = resolve_binary("ffmpeg")
        if ffmpeg:
            try:
                proc = subprocess.run(
                    [
                        ffmpeg,
                        "-v",
                        "error",
                        "-ss",
                        "1",
                        "-i",
                        str(resolved),
                        "-an",
                        "-vcodec",
                        "mjpeg",
                        "-vf",
                        "scale=640:-2",
                        "-frames:v",
                        "1",
                        "-f",
                        "image2pipe",
                        "-",
                    ],
                    **_subprocess_kwargs(),
                )
                if proc.returncode == 0 and proc.stdout and len(proc.stdout) > 64:
                    return (proc.stdout, "image/jpeg")
            except Exception:
                pass
    return _extract_ffmpeg_cover_bytes(resolved)


def _match_download_entry(
    media_path: Path,
    entries: list[dict[str, Any]],
) -> dict[str, Any]:
    if len(entries) == 1:
        return entries[0]
    stem_lower = media_path.stem.lower()
    for idx, entry in enumerate(entries, start=1):
        entry_title = str(entry.get("title") or "").strip().lower()
        if entry_title and entry_title in stem_lower:
            return entry
        if stem_lower.startswith(f"{idx:02d} - ") or stem_lower.startswith(f"{idx:03d} - "):
            return entry
    return {}


def _extract_entry_metadata_fallbacks(
    media_path: Path,
    probed: dict[str, Any],
    matched_entry: dict[str, Any],
    playlist_album: str,
) -> dict[str, str]:
    rel_year = ""
    if matched_entry.get("release_year"):
        rel_year = str(matched_entry["release_year"])
    elif matched_entry.get("upload_date"):
        rel_year = str(matched_entry["upload_date"])[:4]

    track_fallback = ""
    if matched_entry.get("track_number"):
        track_fallback = str(matched_entry["track_number"])
    elif matched_entry.get("playlist_index"):
        track_fallback = str(matched_entry["playlist_index"])

    return {
        "title": str(probed.get("title") or matched_entry.get("track") or matched_entry.get("title") or media_path.stem).strip(),
        "artist": str(
            probed.get("artist")
            or matched_entry.get("artist")
            or matched_entry.get("creator")
            or matched_entry.get("uploader")
            or matched_entry.get("channel")
            or ""
        ).strip(),
        "album": str(probed.get("album") or matched_entry.get("album") or playlist_album or "").strip(),
        "year": str(probed.get("year") or rel_year or "").strip(),
        "genre": str(probed.get("genre") or matched_entry.get("genre") or "").strip(),
        "track": str(probed.get("track") or track_fallback or "").strip(),
    }


def finalize_downloaded_wav_metadata(
    job_dir: Path,
    files: list[Path],
    info: dict[str, Any] | None = None,
) -> None:
    """Embed downloaded thumbnails and fallback tags as ID3v2.3 ('id3 ') chunks into WAV downloads."""
    finalize_downloaded_audio_metadata(job_dir, files, info, wav_only=True)


def finalize_downloaded_audio_metadata(
    job_dir: Path,
    files: list[Path],
    info: dict[str, Any] | None = None,
    *,
    force_mp3_id3v23: bool = False,
    wav_only: bool = False,
) -> None:
    """Embed real tags and downloaded thumbnails directly inside finished audio files."""
    if not job_dir.is_dir():
        return

    thumb_exts = {".jpg", ".jpeg", ".png", ".webp"}
    thumb_files = [
        p for p in job_dir.iterdir()
        if p.is_file() and p.suffix.lower() in thumb_exts
    ]
    thumb_by_stem: dict[str, Path] = {p.stem: p for p in thumb_files}

    entries: list[dict[str, Any]] = []
    playlist_album = ""
    if isinstance(info, dict):
        if info.get("_type") == "playlist":
            playlist_album = str(info.get("title") or "").strip()
            entries = [e for e in (info.get("entries") or []) if isinstance(e, dict)]
        else:
            entries = [info]

    for media_path in files:
        if not media_path.is_file():
            continue
        ext = media_path.suffix.lower()
        if ext not in AUDIO_EXTS:
            continue
        if wav_only and ext != ".wav":
            continue

        matched_thumb = thumb_by_stem.get(media_path.stem)
        if matched_thumb is None and len(thumb_files) == 1 and len(files) == 1:
            matched_thumb = thumb_files[0]

        probed = probe_media_tags_direct(media_path)
        matched_entry = _match_download_entry(media_path, entries)
        fields = _extract_entry_metadata_fallbacks(media_path, probed, matched_entry, playlist_album)

        if ext == ".wav":
            cover_bytes: bytes | None = None
            cover_mime: str | None = None
            if matched_thumb is not None and matched_thumb.is_file():
                raw_img = matched_thumb.read_bytes()
                if len(raw_img) > 32:
                    detected_mime = _detect_image_mime(raw_img, matched_thumb.suffix)
                    if detected_mime in {"image/jpeg", "image/png"}:
                        cover_bytes = raw_img
                        cover_mime = detected_mime
                    else:
                        converted = _convert_image_to_jpeg(raw_img, matched_thumb.suffix)
                        if converted:
                            cover_bytes = converted
                            cover_mime = "image/jpeg"
            embed_id3v2_into_wav(
                media_path,
                title=fields["title"],
                artist=fields["artist"],
                album=fields["album"],
                year=fields["year"],
                genre=fields["genre"],
                track=fields["track"],
                cover_bytes=cover_bytes,
                cover_mime=cover_mime,
            )
            continue

        needs_cover = (not probed.get("has_cover")) and (matched_thumb is not None and matched_thumb.is_file())
        needs_missing_tags = any(
            (not probed.get(k)) and bool(fields.get(k))
            for k in ("title", "artist", "album", "year", "track")
        )
        if needs_cover or needs_missing_tags or (force_mp3_id3v23 and ext == ".mp3"):
            try:
                _apply_audio_metadata_core(
                    media_path,
                    title=fields["title"],
                    artist=fields["artist"],
                    album=fields["album"],
                    year=fields["year"],
                    genre=fields["genre"],
                    track=fields["track"],
                    cover_file_override=matched_thumb if needs_cover else None,
                    allow_sidecar_fallback=False,
                    delete_sidecar=False,
                    source="usb",
                )
            except Exception:
                # Never fail a completed download if optional tag re-muxing fails
                pass

    for tfile in thumb_files:
        try:
            tfile.unlink()
        except OSError:
            pass


def _build_flac_picture_b64(cover_bytes: bytes, cover_mime: str) -> str:
    mime = (cover_mime or _detect_image_mime(cover_bytes)).strip().lower()
    if mime not in {"image/jpeg", "image/png"}:
        converted = _convert_image_to_jpeg(cover_bytes)
        if converted:
            cover_bytes = converted
            mime = "image/jpeg"
    mime_b = mime.encode("ascii", errors="ignore")
    block = (
        struct.pack(">II", 3, len(mime_b))
        + mime_b
        + struct.pack(">I", 0)
        + struct.pack(">IIIII", 0, 0, 0, 0, len(cover_bytes))
        + cover_bytes
    )
    return base64.b64encode(block).decode("ascii")


def _escape_ffmetadata(value: str) -> str:
    out: list[str] = []
    for ch in value:
        if ch in {"\\", "=", ";", "#", "\n"}:
            out.append("\\" + ch)
        elif ch == "\r":
            continue
        else:
            out.append(ch)
    return "".join(out)


def _write_ffmetadata_file(dest: Path, tags: dict[str, str]) -> None:
    lines = [";FFMETADATA1"]
    for key, val in tags.items():
        cleaned = (val or "").strip()
        if cleaned:
            lines.append(f"{_escape_ffmetadata(key)}={_escape_ffmetadata(cleaned)}")
    dest.write_text("\n".join(lines) + "\n", encoding="utf-8")


def _extract_ffmpeg_cover_bytes(media_path: Path) -> tuple[bytes, str] | None:
    ffmpeg = resolve_binary("ffmpeg")
    if not ffmpeg:
        return None
    try:
        proc = subprocess.run(
            [
                ffmpeg,
                "-v",
                "error",
                "-i",
                str(media_path),
                "-an",
                "-vcodec",
                "mjpeg",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-",
            ],
            **_subprocess_kwargs(),
        )
        if proc.returncode == 0 and proc.stdout and len(proc.stdout) > 64:
            return (proc.stdout, "image/jpeg")
    except Exception:
        pass
    return None


def apply_audio_metadata(
    path: Path,
    *,
    title: str | None = None,
    artist: str | None = None,
    album: str | None = None,
    year: str | None = None,
    genre: str | None = None,
    track: str | None = None,
    cover_url: str | None = None,
    cover_base64: str | None = None,
) -> dict[str, Any]:
    """Write ID3 / MP4 / Vorbis / RIFF tags and embed cover art directly inside a local audio file."""
    if not is_allowed_media_path(path):
        raise PermissionError("Ruta de archivo fuera de las carpetas permitidas.")
    resolved = path.resolve()
    source = "imported" if IMPORTED_MEDIA_DIR.resolve() in resolved.parents else "downloaded"
    return _apply_audio_metadata_core(
        resolved,
        title=title,
        artist=artist,
        album=album,
        year=year,
        genre=genre,
        track=track,
        cover_url=cover_url,
        cover_base64=cover_base64,
        allow_sidecar_fallback=True,
        delete_sidecar=True,
        source=source,
    )


def _apply_audio_metadata_core(
    resolved: Path,
    *,
    title: str | None = None,
    artist: str | None = None,
    album: str | None = None,
    year: str | None = None,
    genre: str | None = None,
    track: str | None = None,
    cover_url: str | None = None,
    cover_base64: str | None = None,
    cover_file_override: Path | None = None,
    allow_sidecar_fallback: bool = True,
    delete_sidecar: bool = True,
    source: str = "downloaded",
) -> dict[str, Any]:
    """Write real embedded tags and cover art directly into a resolved audio file."""
    if not resolved.is_file():
        raise FileNotFoundError("El archivo de audio ya no existe.")
    ext = resolved.suffix.lower()
    if ext not in AUDIO_EXTS:
        raise ValueError("Solo se pueden editar metadatos en archivos de audio (.mp3, .m4a, .flac, .opus, .ogg, .wav).")

    stat = resolved.stat()
    existing_tags = probe_media_tags_direct(resolved, stat_mtime_ns=stat.st_mtime_ns, stat_size=stat.st_size)

    def _pick(new_val: str | None, existing_key: str) -> str:
        if new_val is not None:
            return new_val.strip()
        return str(existing_tags.get(existing_key) or "").strip()

    merged_title = _pick(title, "title")
    merged_artist = _pick(artist, "artist")
    merged_album = _pick(album, "album")
    merged_year = _pick(year, "year")
    merged_genre = _pick(genre, "genre")
    merged_track = _pick(track, "track")

    tmp_dir = Path(tempfile.mkdtemp(prefix="exclaim_tag_"))
    tmp_out = resolved.parent / f".exclaim_tag_{uuid.uuid4().hex[:8]}{resolved.suffix}"

    try:
        cover_file = _resolve_cover_temp_file(cover_url, cover_base64, tmp_dir)
        if cover_file is None and cover_file_override is not None and cover_file_override.is_file():
            raw_override = cover_file_override.read_bytes()
            if len(raw_override) > 32:
                cov_ext = cover_file_override.suffix.lower() or ".jpg"
                copied = tmp_dir / f"override_{uuid.uuid4().hex[:8]}{cov_ext}"
                copied.write_bytes(raw_override)
                cover_file = copied

        cover_bytes: bytes | None = None
        cover_mime: str | None = None

        if cover_file is not None:
            cover_bytes = cover_file.read_bytes()
            cover_mime = _detect_image_mime(cover_bytes, cover_file.suffix)
        elif allow_sidecar_fallback:
            # Preserve or migrate any legacy sidecar cover when editing text fields
            if not existing_tags.get("has_cover"):
                sidecar = _find_sidecar_cover(resolved)
                if sidecar is not None:
                    cover_bytes = sidecar.read_bytes()
                    cover_mime = _detect_image_mime(cover_bytes, sidecar.suffix)
                    cover_file = tmp_dir / f"migrated{sidecar.suffix.lower()}"
                    cover_file.write_bytes(cover_bytes)

        wrote_fast = _apply_metadata_mutagen(
            resolved,
            title=title,
            artist=artist,
            album=album,
            year=year,
            genre=genre,
            track=track,
            cover_bytes=cover_bytes,
            cover_mime=cover_mime,
        )
        if not wrote_fast and ext == ".wav":
            if cover_bytes is None:
                raw_orig = resolved.read_bytes()
                existing_apic = _extract_existing_wav_apic(raw_orig)
                if existing_apic is not None:
                    cover_bytes, cover_mime = existing_apic
            embed_id3v2_into_wav(
                resolved,
                title=merged_title,
                artist=merged_artist,
                album=merged_album,
                year=merged_year,
                genre=merged_genre,
                track=merged_track,
                cover_bytes=cover_bytes,
                cover_mime=cover_mime,
            )
            wrote_fast = True

        if wrote_fast:
            if delete_sidecar and cover_bytes is not None:
                _delete_sidecar_cover(resolved)
            _invalidate_caches_for(resolved)
            _flush_disk_cache()
            return _build_media_item(
                resolved,
                source=source,
                folder_path=resolved.parent.name,
                folder_group=resolved.parent.name,
            )

        ffmpeg = resolve_binary("ffmpeg")
        if not ffmpeg:
            raise RuntimeError("FFmpeg no está disponible para guardar metadatos.")

        if ext in {".opus", ".ogg"}:
            if cover_bytes is None:
                extracted = _extract_ffmpeg_cover_bytes(resolved)
                if extracted is not None:
                    cover_bytes, cover_mime = extracted
            vorbis_tags: dict[str, str] = {
                "TITLE": merged_title,
                "ARTIST": merged_artist,
                "ALBUM_ARTIST": merged_artist,
                "ALBUM": merged_album,
                "DATE": merged_year,
                "GENRE": merged_genre,
                "TRACKNUMBER": merged_track,
            }
            if cover_bytes is not None:
                vorbis_tags["METADATA_BLOCK_PICTURE"] = _build_flac_picture_b64(
                    cover_bytes, cover_mime or "image/jpeg"
                )
            meta_txt = tmp_dir / "vorbis_meta.txt"
            _write_ffmetadata_file(meta_txt, vorbis_tags)
            cmd = [
                ffmpeg,
                "-y",
                "-v",
                "error",
                "-i",
                str(resolved),
                "-i",
                str(meta_txt),
                "-map",
                "0:a:0",
                "-c:a",
                "copy",
                "-map_metadata:s:a:0",
                "1",
                str(tmp_out),
            ]
            proc = subprocess.run(cmd, **_subprocess_kwargs())
            if proc.returncode != 0 or not tmp_out.is_file() or tmp_out.stat().st_size == 0:
                err_msg = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
                raise RuntimeError(err_msg or "FFmpeg no pudo actualizar los metadatos del archivo.")
        else:
            supports_ffmpeg_cover = ext in {".mp3", ".m4a", ".aac", ".flac"}
            cmd = [ffmpeg, "-y", "-v", "error", "-i", str(resolved)]
            if supports_ffmpeg_cover and cover_file is not None:
                is_jpeg = cover_file.suffix.lower() in {".jpg", ".jpeg"}
                vcodec_args = ["-c:v", "copy"] if is_jpeg else ["-c:v", "mjpeg", "-pix_fmt", "yuvj420p"]
                cmd.extend([
                    "-i",
                    str(cover_file),
                    "-map",
                    "0:a:0",
                    "-map",
                    "1:v:0",
                    "-c:a",
                    "copy",
                    *vcodec_args,
                    "-disposition:v:0",
                    "attached_pic",
                ])
                if ext == ".mp3":
                    cmd.extend(["-metadata:s:v", "title=Album cover", "-metadata:s:v", "comment=Cover (front)"])
            elif supports_ffmpeg_cover:
                cmd.extend(["-map", "0:a:0", "-map", "0:v?", "-c:a", "copy", "-c:v", "copy"])
            else:
                cmd.extend(["-map", "0:a:0", "-c:a", "copy"])

            meta_pairs = [
                ("title", title),
                ("artist", artist),
                ("album", album),
                ("date", year),
                ("genre", genre),
                ("track", track),
            ]
            for key, value in meta_pairs:
                if value is not None:
                    cmd.extend(["-metadata", f"{key}={value.strip()}"])
            if artist is not None and artist.strip():
                cmd.extend(["-metadata", f"album_artist={artist.strip()}"])

            if ext == ".mp3":
                cmd.extend(["-write_id3v1", "1", "-id3v2_version", "3"])
            elif ext in {".m4a", ".aac"}:
                cmd.extend(["-movflags", "+faststart"])

            cmd.append(str(tmp_out))

            proc = subprocess.run(cmd, **_subprocess_kwargs())
            if proc.returncode != 0 or not tmp_out.is_file() or tmp_out.stat().st_size == 0:
                err_msg = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
                raise RuntimeError(err_msg or "FFmpeg no pudo actualizar los metadatos del archivo.")

            if ext == ".wav":
                if cover_bytes is None:
                    raw_orig = resolved.read_bytes()
                    existing_apic = _extract_existing_wav_apic(raw_orig)
                    if existing_apic is not None:
                        cover_bytes, cover_mime = existing_apic
                embed_id3v2_into_wav(
                    tmp_out,
                    title=merged_title,
                    artist=merged_artist,
                    album=merged_album,
                    year=merged_year,
                    genre=merged_genre,
                    track=merged_track,
                    cover_bytes=cover_bytes,
                    cover_mime=cover_mime,
                )

        _replace_file_with_retry(tmp_out, resolved)
        if delete_sidecar and cover_bytes is not None:
            _delete_sidecar_cover(resolved)
        _invalidate_caches_for(resolved)
        _flush_disk_cache()
        return _build_media_item(
            resolved,
            source=source,
            folder_path=resolved.parent.name,
            folder_group=resolved.parent.name,
        )
    finally:
        if tmp_out.exists():
            try:
                tmp_out.unlink()
            except OSError:
                pass
        for leftover in tmp_dir.glob("*"):
            try:
                leftover.unlink()
            except OSError:
                pass
        try:
            tmp_dir.rmdir()
        except OSError:
            pass


def _load_playlists_raw() -> list[dict[str, Any]]:
    if not PLAYLISTS_FILE.is_file():
        return []
    try:
        raw = json.loads(PLAYLISTS_FILE.read_text(encoding="utf-8"))
        playlists = raw.get("playlists") if isinstance(raw, dict) else []
        if isinstance(playlists, list):
            return [p for p in playlists if isinstance(p, dict) and p.get("id")]
    except Exception:
        pass
    return []


def _save_playlists_raw(playlists: list[dict[str, Any]]) -> None:
    USER_DATA_DIR.mkdir(parents=True, exist_ok=True)
    PLAYLISTS_FILE.write_text(
        json.dumps({"playlists": playlists}, indent=2, ensure_ascii=False),
        encoding="utf-8",
    )


def list_playlists() -> list[dict[str, Any]]:
    with _state_lock:
        return _load_playlists_raw()


def create_playlist(name: str, kind: str = "mixed", items: list[str] | None = None) -> dict[str, Any]:
    clean_name = (name or "").strip()
    if not clean_name:
        raise ValueError("Escribe un nombre para la lista.")
    clean_kind = kind if kind in {"audio", "video", "mixed"} else "mixed"
    clean_items = [str(p).strip() for p in (items or []) if str(p).strip()]
    now = time.time()
    entry = {
        "id": uuid.uuid4().hex[:10],
        "name": clean_name[:80],
        "kind": clean_kind,
        "items": clean_items,
        "created_at": now,
        "updated_at": now,
    }
    with _state_lock:
        all_lists = _load_playlists_raw()
        all_lists.insert(0, entry)
        _save_playlists_raw(all_lists)
    return entry


def update_playlist(
    playlist_id: str,
    *,
    name: str | None = None,
    kind: str | None = None,
    items: list[str] | None = None,
) -> dict[str, Any] | None:
    with _state_lock:
        all_lists = _load_playlists_raw()
        for pl in all_lists:
            if pl.get("id") == playlist_id:
                if name is not None:
                    cleaned = name.strip()
                    if not cleaned:
                        raise ValueError("El nombre de la lista no puede estar vacío.")
                    pl["name"] = cleaned[:80]
                if kind is not None and kind in {"audio", "video", "mixed"}:
                    pl["kind"] = kind
                if items is not None:
                    pl["items"] = [str(p).strip() for p in items if str(p).strip()]
                pl["updated_at"] = time.time()
                _save_playlists_raw(all_lists)
                return pl
    return None


def delete_playlist(playlist_id: str) -> bool:
    with _state_lock:
        all_lists = _load_playlists_raw()
        filtered = [pl for pl in all_lists if pl.get("id") != playlist_id]
        if len(filtered) == len(all_lists):
            return False
        _save_playlists_raw(filtered)
        return True


_LRC_TIMESTAMP_RE = re.compile(r"\[\d{1,2}:\d{2}(?:\.\d{1,3})?\]")


def _sidecar_lyrics_path(resolved: Path) -> Path:
    return _lyrics_dir() / f"{_sidecar_cover_key(resolved)}.lrc"


def get_track_lyrics(path: Path) -> dict[str, Any]:
    """Return local .lrc or saved sidecar lyrics for an allowed track path."""
    if not is_allowed_media_path(path):
        raise PermissionError("Archivo fuera de las carpetas permitidas.")
    resolved = path.resolve()
    adjacent_lrc = resolved.with_suffix(".lrc")
    sidecar_lrc = _sidecar_lyrics_path(resolved)

    text = ""
    source = "none"
    if adjacent_lrc.is_file():
        text = adjacent_lrc.read_text(encoding="utf-8", errors="ignore").strip()
        if text:
            source = "local_lrc"
    if not text and sidecar_lrc.is_file():
        text = sidecar_lrc.read_text(encoding="utf-8", errors="ignore").strip()
        if text:
            source = "saved"

    return {
        "found": bool(text),
        "synced": bool(_LRC_TIMESTAMP_RE.search(text)) if text else False,
        "lyrics": text,
        "source": source,
    }


def save_track_lyrics(path: Path, lyrics: str) -> dict[str, Any]:
    """Persist plain or synced (.lrc) lyrics into sidecar storage for an allowed track."""
    if not is_allowed_media_path(path):
        raise PermissionError("Archivo fuera de las carpetas permitidas.")
    resolved = path.resolve()
    if not resolved.is_file():
        raise FileNotFoundError("El archivo multimedia no existe.")

    cleaned = (lyrics or "").replace("\r\n", "\n").strip()
    sidecar = _sidecar_lyrics_path(resolved)
    if not cleaned:
        if sidecar.is_file():
            sidecar.unlink()
        return {"found": False, "synced": False, "lyrics": "", "source": "none"}

    _lyrics_dir().mkdir(parents=True, exist_ok=True)
    sidecar.write_text(cleaned, encoding="utf-8")
    return {
        "found": True,
        "synced": bool(_LRC_TIMESTAMP_RE.search(cleaned)),
        "lyrics": cleaned,
        "source": "saved",
    }


def lookup_lyrics_online(
    query: str = "",
    artist: str = "",
    title: str = "",
    album: str = "",
) -> list[dict[str, Any]]:
    """Query LRCLIB free public API for synced and plain lyrics."""
    params: dict[str, str] = {}
    clean_title = clean_track_query(title or query)
    clean_artist = (artist or "").strip()
    if clean_artist and clean_title:
        params["track_name"] = clean_title
        params["artist_name"] = clean_artist
    elif clean_title:
        params["q"] = clean_title
    else:
        return []
    if (album or "").strip():
        params["album_name"] = album.strip()

    resp = httpx.get(
        "https://lrclib.net/api/search",
        params=params,
        timeout=10.0,
        headers={"User-Agent": "!Download/1.7.0 (https://github.com/juanpqsi279-lgtm/Download)"},
    )
    resp.raise_for_status()
    raw_items = resp.json()
    if not isinstance(raw_items, list):
        return []

    out: list[dict[str, Any]] = []
    for entry in raw_items[:10]:
        if not isinstance(entry, dict):
            continue
        synced = str(entry.get("syncedLyrics") or "").strip()
        plain = str(entry.get("plainLyrics") or "").strip()
        if not synced and not plain:
            continue
        out.append(
            {
                "id": entry.get("id"),
                "title": str(entry.get("trackName") or entry.get("name") or "").strip(),
                "artist": str(entry.get("artistName") or "").strip(),
                "album": str(entry.get("albumName") or "").strip(),
                "duration": entry.get("duration"),
                "synced_lyrics": synced,
                "plain_lyrics": plain,
                "has_synced": bool(synced),
            }
        )
    out.sort(key=lambda item: bool(item.get("has_synced")), reverse=True)
    return out[:6]


_SRT_TIMING_RE = re.compile(r"(\d{2}:\d{2}:\d{2}),(\d{3})")


def srt_to_vtt(raw_text: str) -> str:
    """Convert .srt subtitle text (or plain WebVTT) into clean WebVTT."""
    cleaned = (raw_text or "").lstrip("\ufeff").replace("\r\n", "\n").strip()
    if not cleaned:
        return ""
    if cleaned.upper().startswith("WEBVTT"):
        return cleaned
    converted = _SRT_TIMING_RE.sub(r"\1.\2", cleaned)
    return "WEBVTT\n\n" + converted


def _format_vtt_ts(seconds: float) -> str:
    total_ms = max(0, int(round(seconds * 1000)))
    hrs = total_ms // 3_600_000
    mins = (total_ms % 3_600_000) // 60_000
    secs = (total_ms % 60_000) // 1000
    ms = total_ms % 1000
    return f"{hrs:02d}:{mins:02d}:{secs:02d}.{ms:03d}"


def _sidecar_subtitle_path(resolved: Path) -> Path:
    return _subtitles_dir() / f"{_sidecar_cover_key(resolved)}.vtt"


def get_video_subtitles(path: Path) -> dict[str, Any]:
    """Locate adjacent .vtt/.srt, cached sidecar, or embedded subtitle stream via FFmpeg."""
    if not is_allowed_media_path(path):
        raise PermissionError("Archivo fuera de las carpetas permitidas.")
    resolved = path.resolve()
    if not resolved.is_file():
        return {"found": False, "source": None, "vtt": ""}

    stem = resolved.with_suffix("")
    adjacent_candidates = [
        resolved.with_suffix(".vtt"),
        resolved.with_suffix(".srt"),
        Path(f"{stem}.es.vtt"),
        Path(f"{stem}.es.srt"),
        Path(f"{stem}.en.vtt"),
        Path(f"{stem}.en.srt"),
    ]
    for cand in adjacent_candidates:
        if cand.is_file():
            raw = cand.read_text(encoding="utf-8", errors="ignore")
            vtt = srt_to_vtt(raw)
            if vtt:
                return {"found": True, "source": "local_file", "vtt": vtt}

    sidecar = _sidecar_subtitle_path(resolved)
    if sidecar.is_file():
        vtt = srt_to_vtt(sidecar.read_text(encoding="utf-8", errors="ignore"))
        if vtt:
            return {"found": True, "source": "saved", "vtt": vtt}

    ffmpeg = resolve_binary("ffmpeg")
    if ffmpeg:
        cmd = [
            ffmpeg,
            "-v",
            "error",
            "-i",
            str(resolved),
            "-map",
            "0:s:0",
            "-f",
            "webvtt",
            "-",
        ]
        try:
            proc = subprocess.run(cmd, **_subprocess_kwargs())
            if proc.returncode == 0 and proc.stdout:
                vtt = srt_to_vtt(proc.stdout.decode("utf-8", errors="ignore"))
                if vtt:
                    return {"found": True, "source": "embedded", "vtt": vtt}
        except Exception:
            pass

    return {"found": False, "source": None, "vtt": ""}


def generate_video_subtitles(path: Path, language: str = "es") -> dict[str, Any]:
    """Generate WebVTT subtitles offline when faster-whisper/whisper is available."""
    if not is_allowed_media_path(path):
        raise PermissionError("Archivo fuera de las carpetas permitidas.")
    resolved = path.resolve()
    if not resolved.is_file():
        raise FileNotFoundError("El archivo multimedia no existe.")

    lang_code = (language or "es").split("-")[0].strip().lower() or "es"
    try:
        from faster_whisper import WhisperModel  # type: ignore[import-not-found]

        backend = ("faster_whisper", WhisperModel)
    except Exception:
        try:
            import whisper  # type: ignore[import-not-found]

            backend = ("whisper", whisper)
        except Exception as exc:
            raise RuntimeError(
                "Para transcribir archivos completos instala faster-whisper, o usa "
                "'Subtítulos en vivo (tiempo real)' o carga un .srt/.vtt."
            ) from exc

    ffmpeg = resolve_binary("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("FFmpeg no está disponible para extraer el audio del video.")

    with tempfile.TemporaryDirectory(prefix="exclaim_sub_") as tmp_dir:
        wav_path = Path(tmp_dir) / "audio16k.wav"
        proc = subprocess.run(
            [ffmpeg, "-v", "error", "-y", "-i", str(resolved), "-vn", "-ac", "1", "-ar", "16000", str(wav_path)],
            capture_output=True,
            timeout=120,
            check=False,
        )
        if proc.returncode != 0 or not wav_path.is_file():
            raise RuntimeError("No se pudo extraer la pista de audio del video.")

        lines = ["WEBVTT", ""]
        if backend[0] == "faster_whisper":
            model = backend[1]("base", device="cpu", compute_type="int8")
            segments, _ = model.transcribe(str(wav_path), language=lang_code)
            for seg in segments:
                txt = str(seg.text or "").strip()
                if txt:
                    lines.append(f"{_format_vtt_ts(float(seg.start))} --> {_format_vtt_ts(float(seg.end))}")
                    lines.append(txt)
                    lines.append("")
        else:
            model = backend[1].load_model("base")
            res = model.transcribe(str(wav_path), language=lang_code)
            for seg in res.get("segments") or []:
                txt = str(seg.get("text") or "").strip()
                if txt:
                    lines.append(
                        f"{_format_vtt_ts(float(seg.get('start', 0.0)))} --> "
                        f"{_format_vtt_ts(float(seg.get('end', 0.0)))}"
                    )
                    lines.append(txt)
                    lines.append("")

    vtt_text = "\n".join(lines).strip()
    _subtitles_dir().mkdir(parents=True, exist_ok=True)
    _sidecar_subtitle_path(resolved).write_text(vtt_text, encoding="utf-8")
    return {"found": True, "source": "ai_generated", "vtt": vtt_text}

