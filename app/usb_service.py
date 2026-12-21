"""Cross-platform removable USB drive detection, safe path containment, file/folder manager, and direct metadata editor."""

from __future__ import annotations

import ctypes
import os
import re
import secrets
import shutil
import subprocess
import sys
import unicodedata
import uuid
from pathlib import Path
from typing import Any

from app.library_service import (
    AUDIO_EXTS,
    MEDIA_EXTS,
    _apply_audio_metadata_core,
    _build_media_item,
    _invalidate_caches_for,
    extract_embedded_cover_only,
    is_allowed_media_path,
    probe_media_tags_direct,
)
from app.media_service import move_to_unique_destination

USB_TMP_DIRNAME = ".exclaim_usb_tmp"

IGNORED_USB_ENTRIES = {
    USB_TMP_DIRNAME.lower(),
    "system volume information",
    "$recycle.bin",
    ".trashes",
    ".trash-1000",
    ".spotlight-v100",
    ".fseventsd",
    "found.000",
    "thumbs.db",
    "desktop.ini",
}

WINDOWS_RESERVED_NAMES = {
    "con",
    "prn",
    "aux",
    "nul",
    *(f"com{i}" for i in range(1, 10)),
    *(f"lpt{i}" for i in range(1, 10)),
}

_NUMBER_PREFIX_RE = re.compile(r"^\s*(\d{1,3})\s*[-._)]\s*")
_FORBIDDEN_FILENAME_CHARS_RE = re.compile(r'[<>:"/\\|?*\x00-\x1f]')


def _subprocess_kwargs() -> dict[str, Any]:
    kwargs: dict[str, Any] = {
        "capture_output": True,
        "timeout": 20,
        "check": False,
    }
    if sys.platform == "win32":
        kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    return kwargs


def _normalize_drive_key(path: Path | str) -> str:
    text = str(Path(path).resolve())
    if sys.platform == "win32":
        return text.rstrip("\\/").lower() if len(text) > 3 else text.lower()
    return text


def _build_drive_record(
    *,
    root_path: Path,
    label: str,
    filesystem: str,
    writable: bool,
    device: str = "",
) -> dict[str, Any] | None:
    try:
        resolved = root_path.resolve()
        if not resolved.exists() or not resolved.is_dir():
            return None
        usage = shutil.disk_usage(resolved)
    except OSError:
        return None

    total = max(0, int(usage.total))
    free = max(0, int(usage.free))
    used = max(0, int(usage.used))
    used_percent = round((used / total) * 100.0, 1) if total > 0 else 0.0
    clean_label = (label or "").strip() or (resolved.drive.rstrip("\\") if sys.platform == "win32" else resolved.name) or "USB"
    short_tag = resolved.drive.rstrip("\\") if sys.platform == "win32" else str(resolved)
    display_name = f"{clean_label} ({short_tag})" if clean_label != short_tag else short_tag

    return {
        "id": _normalize_drive_key(resolved),
        "root_path": str(resolved),
        "label": clean_label,
        "display_name": display_name,
        "filesystem": (filesystem or "").strip().upper() or "USB",
        "total_bytes": total,
        "free_bytes": free,
        "used_bytes": used,
        "used_percent": used_percent,
        "writable": bool(writable),
        "device": device,
    }


def _list_windows_usb_drives() -> list[dict[str, Any]]:
    drives: list[dict[str, Any]] = []
    kernel32 = ctypes.windll.kernel32
    drive_removable = 2
    file_read_only_volume = 0x00080000
    bitmask = int(kernel32.GetLogicalDrives())

    for idx in range(26):
        if not (bitmask & (1 << idx)):
            continue
        letter = chr(ord("A") + idx)
        root = f"{letter}:\\"
        if int(kernel32.GetDriveTypeW(root)) != drive_removable:
            continue

        vol_buf = ctypes.create_unicode_buffer(261)
        fs_buf = ctypes.create_unicode_buffer(64)
        fs_flags = ctypes.c_uint32(0)
        serial = ctypes.c_uint32(0)
        max_comp = ctypes.c_uint32(0)
        ok = kernel32.GetVolumeInformationW(
            root,
            vol_buf,
            len(vol_buf),
            ctypes.byref(serial),
            ctypes.byref(max_comp),
            ctypes.byref(fs_flags),
            fs_buf,
            len(fs_buf),
        )
        if not ok:
            continue

        label = vol_buf.value.strip() or f"USB ({letter}:)"
        filesystem = fs_buf.value.strip() or "FAT32"
        writable = not bool(fs_flags.value & file_read_only_volume)
        rec = _build_drive_record(
            root_path=Path(root),
            label=label,
            filesystem=filesystem,
            writable=writable,
            device=f"{letter}:",
        )
        if rec:
            drives.append(rec)
    return drives


def _linux_base_block_name(dev_name: str) -> str:
    clean = dev_name.removeprefix("/dev/")
    if clean.startswith(("nvme", "mmcblk")) and "p" in clean:
        base, _, tail = clean.rpartition("p")
        if tail.isdigit():
            return base
    return re.sub(r"\d+$", "", clean)


def _linux_is_usb_block(dev_path: str) -> bool:
    if not dev_path.startswith("/dev/"):
        return False
    base = _linux_base_block_name(dev_path)
    sys_block = Path("/sys/block") / base
    if not sys_block.exists():
        return False
    try:
        rem_file = sys_block / "removable"
        if rem_file.is_file() and rem_file.read_text(encoding="utf-8", errors="ignore").strip() == "1":
            return True
    except OSError:
        pass
    try:
        resolved_sys = str(sys_block.resolve()).lower()
        return "/usb" in resolved_sys
    except OSError:
        return False


def _linux_disk_labels_map() -> dict[str, str]:
    labels: dict[str, str] = {}
    by_label = Path("/dev/disk/by-label")
    if not by_label.is_dir():
        return labels
    try:
        for entry in by_label.iterdir():
            try:
                target = str(entry.resolve())
                raw_name = entry.name.replace("\\x20", " ").replace("\\x2f", "/")
                labels[target] = raw_name
            except OSError:
                continue
    except OSError:
        pass
    return labels


def _list_linux_usb_drives() -> list[dict[str, Any]]:
    drives: list[dict[str, Any]] = []
    mounts_file = Path("/proc/mounts")
    if not mounts_file.is_file():
        return drives

    labels_map = _linux_disk_labels_map()
    seen_roots: set[str] = set()
    try:
        lines = mounts_file.read_text(encoding="utf-8", errors="ignore").splitlines()
    except OSError:
        return drives

    for line in lines:
        parts = line.split()
        if len(parts) < 4:
            continue
        dev_raw, mount_raw, fstype, options_raw = parts[0], parts[1], parts[2], parts[3]
        mount_str = mount_raw.replace("\\040", " ").replace("\\011", "\t")
        if not dev_raw.startswith("/dev/"):
            continue
        if mount_str in {"/", "/boot", "/boot/efi"} or mount_str.startswith(("/snap/", "/sys/", "/proc/", "/dev/")):
            continue
        if not _linux_is_usb_block(dev_raw):
            continue

        mount_path = Path(mount_str)
        norm_key = _normalize_drive_key(mount_path)
        if norm_key in seen_roots:
            continue
        seen_roots.add(norm_key)

        try:
            dev_resolved = str(Path(dev_raw).resolve())
        except OSError:
            dev_resolved = dev_raw
        label = labels_map.get(dev_resolved) or labels_map.get(dev_raw) or mount_path.name or "USB"
        opts = {opt.strip() for opt in options_raw.split(",")}
        writable = ("ro" not in opts) and os.access(mount_path, os.W_OK)
        rec = _build_drive_record(
            root_path=mount_path,
            label=label,
            filesystem=fstype,
            writable=writable,
            device=dev_resolved,
        )
        if rec:
            drives.append(rec)
    return drives


def _list_macos_usb_drives() -> list[dict[str, Any]]:
    drives: list[dict[str, Any]] = []
    volumes_dir = Path("/Volumes")
    if not volumes_dir.is_dir():
        return drives
    try:
        for entry in volumes_dir.iterdir():
            if not entry.is_dir() or entry.is_symlink():
                continue
            try:
                if entry.resolve() == Path("/"):
                    continue
            except OSError:
                continue
            rec = _build_drive_record(
                root_path=entry,
                label=entry.name,
                filesystem="USB",
                writable=os.access(entry, os.W_OK),
                device=str(entry),
            )
            if rec:
                drives.append(rec)
    except OSError:
        pass
    return drives


def list_usb_drives() -> list[dict[str, Any]]:
    """Return currently mounted removable USB storage drives across Windows, Linux, and macOS."""
    if sys.platform == "win32":
        return _list_windows_usb_drives()
    if sys.platform.startswith("linux"):
        return _list_linux_usb_drives()
    if sys.platform == "darwin":
        return _list_macos_usb_drives()
    return []


def resolve_usb_drive(drive_root: str) -> dict[str, Any]:
    """Validate that drive_root corresponds to a mounted removable USB drive."""
    cleaned = (drive_root or "").strip()
    if not cleaned:
        raise ValueError("Selecciona primero una unidad USB.")
    try:
        req_key = _normalize_drive_key(cleaned)
    except Exception as exc:
        raise PermissionError("La ruta de la unidad USB no es válida.") from exc

    for drive in list_usb_drives():
        if drive["id"] == req_key or _normalize_drive_key(drive["root_path"]) == req_key:
            return drive
    raise PermissionError("La unidad USB seleccionada ya no está conectada o no es extraíble.")


def assert_path_in_usb(
    target: Path | str,
    drive_root: str,
    *,
    allow_root: bool = False,
) -> Path:
    """Resolve target and ensure it resides strictly inside the verified USB drive."""
    drive = resolve_usb_drive(drive_root)
    root_res = Path(drive["root_path"]).resolve()
    try:
        candidate = Path(target).resolve()
    except Exception as exc:
        raise PermissionError("Ruta inválida dentro de la USB.") from exc

    if candidate == root_res:
        if not allow_root:
            raise PermissionError("No se permite modificar ni eliminar la raíz de la unidad USB.")
        return candidate

    if root_res not in candidate.parents:
        raise PermissionError("Operación bloqueada: la ruta está fuera de la memoria USB.")

    rel_parts = candidate.relative_to(root_res).parts
    if any(part.lower() == USB_TMP_DIRNAME.lower() for part in rel_parts):
        raise PermissionError("Acceso denegado a la carpeta temporal interna.")

    return candidate


def resolve_usb_rel_path(drive_root: str, rel_path: str = "") -> Path:
    """Resolve a forward/backslash relative path inside a mounted USB drive safely."""
    drive = resolve_usb_drive(drive_root)
    root_res = Path(drive["root_path"]).resolve()
    normalized = (rel_path or "").strip().replace("\\", "/").strip("/")
    if not normalized:
        return root_res

    parts = [p for p in normalized.split("/") if p and p != "."]
    if any(p == ".." for p in parts):
        raise PermissionError("Ruta relativa no permitida fuera de la USB.")
    candidate = root_res.joinpath(*parts)
    return assert_path_in_usb(candidate, drive["root_path"], allow_root=True)


def is_path_in_any_usb(target: Path | str) -> bool:
    """Return True if target resides inside any currently connected removable USB drive."""
    try:
        resolved = Path(target).resolve()
    except Exception:
        return False

    for drive in list_usb_drives():
        try:
            root_res = Path(drive["root_path"]).resolve()
        except Exception:
            continue
        if resolved == root_res or root_res in resolved.parents:
            return True
    return False


def _to_rel_posix(resolved: Path, root_res: Path) -> str:
    if resolved == root_res:
        return ""
    return resolved.relative_to(root_res).as_posix()


def sanitize_usb_name(
    name: str,
    *,
    is_folder: bool = False,
    car_safe: bool = False,
    max_len: int = 80,
) -> str:
    """Sanitize a file or folder name for FAT32 / exFAT and optional car-stereo compatibility."""
    raw = (name or "").strip()
    if not raw:
        return "Carpeta" if is_folder else "pista"

    ext = ""
    stem = raw
    if not is_folder:
        p = Path(raw)
        if p.suffix and len(p.suffix) <= 10:
            ext = re.sub(r'[<>:"/\\|?*\x00-\x1f\s]', "", p.suffix)
            stem = p.stem

    cleaned = _FORBIDDEN_FILENAME_CHARS_RE.sub("_", stem)
    if car_safe:
        nfkd = unicodedata.normalize("NFKD", cleaned)
        ascii_chars = [ch for ch in nfkd if not unicodedata.combining(ch) and 32 <= ord(ch) < 127]
        cleaned = "".join(ascii_chars)
        cleaned = re.sub(r"[^A-Za-z0-9 _().,&+\-]", "", cleaned)

    cleaned = re.sub(r"\s{2,}", " ", cleaned).strip(" .")
    if not cleaned:
        cleaned = "Carpeta" if is_folder else "Pista"

    if cleaned.lower() in WINDOWS_RESERVED_NAMES:
        cleaned = f"{cleaned}_"

    if len(cleaned) > max_len:
        cleaned = cleaned[:max_len].rstrip(" ._-") or ("Carpeta" if is_folder else "Pista")

    return cleaned if is_folder else f"{cleaned}{ext}"


def strip_track_number_prefix(stem: str) -> str:
    """Strip leading '01 - ', '001. ', etc. prefixes cleanly."""
    stripped = _NUMBER_PREFIX_RE.sub("", stem or "").strip()
    return stripped or (stem or "").strip()


def get_next_usb_track_number(dest_dir: Path) -> int:
    """Return next sequential track number based on audio tracks already inside dest_dir."""
    if not dest_dir.is_dir():
        return 1
    max_num = 0
    audio_count = 0
    for item in dest_dir.iterdir():
        if not item.is_file() or item.suffix.lower() not in AUDIO_EXTS:
            continue
        audio_count += 1
        match = _NUMBER_PREFIX_RE.match(item.stem)
        if match:
            try:
                max_num = max(max_num, int(match.group(1)))
            except ValueError:
                pass
    if max_num > 0:
        return max_num + 1
    return audio_count + 1


def _unique_target_path(dest_dir: Path, filename: str, *, skip_resolved: Path | None = None) -> Path:
    candidate = dest_dir / filename
    if not candidate.exists():
        return candidate
    if skip_resolved is not None:
        try:
            if candidate.resolve() == skip_resolved:
                return candidate
        except OSError:
            pass
    p = Path(filename)
    stem = p.stem
    suffix = p.suffix
    counter = 1
    while True:
        alt = dest_dir / f"{stem} ({counter}){suffix}"
        if not alt.exists():
            return alt
        counter += 1


def _is_ignored_entry(entry: Path) -> bool:
    name_low = entry.name.lower()
    return name_low in IGNORED_USB_ENTRIES or name_low.startswith("._") or name_low.startswith(".exclaim_")


def _collect_all_usb_folders(root_res: Path, *, max_depth: int = 4, limit: int = 200) -> list[dict[str, Any]]:
    folders: list[dict[str, Any]] = [{"name": "Raíz de la USB", "rel_path": "", "depth": 0}]
    queue: list[tuple[Path, int]] = [(root_res, 0)]

    while queue and len(folders) < limit:
        current, depth = queue.pop(0)
        if depth >= max_depth:
            continue
        try:
            children = sorted(
                (c for c in current.iterdir() if c.is_dir() and not _is_ignored_entry(c)),
                key=lambda p: p.name.lower(),
            )
        except OSError:
            continue

        for child in children:
            if child.is_symlink():
                try:
                    if root_res not in child.resolve().parents:
                        continue
                except OSError:
                    continue
            rel = _to_rel_posix(child, root_res)
            folders.append({
                "name": child.name,
                "rel_path": rel,
                "depth": depth + 1,
            })
            if len(folders) >= limit:
                break
            queue.append((child, depth + 1))

    return folders


def _count_folder_contents(folder: Path) -> tuple[int, int]:
    audio_count = 0
    item_count = 0
    try:
        for child in folder.iterdir():
            if _is_ignored_entry(child):
                continue
            if child.is_dir():
                item_count += 1
            elif child.is_file() and child.suffix.lower() in MEDIA_EXTS:
                item_count += 1
                if child.suffix.lower() in AUDIO_EXTS:
                    audio_count += 1
    except OSError:
        pass
    return audio_count, item_count


def _build_usb_media_item(path: Path, root_res: Path) -> dict[str, Any]:
    rel = _to_rel_posix(path, root_res)
    rel_parent = _to_rel_posix(path.parent, root_res)
    item = _build_media_item(
        path,
        source="usb",
        folder_path=rel_parent or root_res.name,
        folder_group=root_res.name,
    )
    item["rel_path"] = rel
    item["usb_root"] = str(root_res)
    return item


def browse_usb_directory(drive_root: str, rel_path: str = "") -> dict[str, Any]:
    """List folders and media files inside a USB directory with real embedded metadata."""
    drive = resolve_usb_drive(drive_root)
    root_res = Path(drive["root_path"]).resolve()
    current_dir = resolve_usb_rel_path(drive["root_path"], rel_path)
    if not current_dir.is_dir():
        raise FileNotFoundError("La carpeta seleccionada no existe en la USB.")

    current_rel = _to_rel_posix(current_dir, root_res)
    breadcrumbs: list[dict[str, str]] = [{"name": drive["label"], "rel_path": ""}]
    if current_rel:
        acc: list[str] = []
        for part in current_rel.split("/"):
            acc.append(part)
            breadcrumbs.append({"name": part, "rel_path": "/".join(acc)})

    folders: list[dict[str, Any]] = []
    files: list[dict[str, Any]] = []
    other_files_count = 0
    total_media_bytes = 0

    try:
        entries = list(current_dir.iterdir())
    except OSError as exc:
        raise RuntimeError(f"No se pudo leer el contenido de la USB: {exc}") from exc

    for entry in sorted(entries, key=lambda p: p.name.lower()):
        if _is_ignored_entry(entry):
            continue
        try:
            assert_path_in_usb(entry, drive["root_path"])
        except PermissionError:
            continue

        if entry.is_dir():
            audio_cnt, item_cnt = _count_folder_contents(entry)
            folders.append({
                "type": "folder",
                "name": entry.name,
                "path": str(entry.resolve()),
                "rel_path": _to_rel_posix(entry.resolve(), root_res),
                "audio_count": audio_cnt,
                "item_count": item_cnt,
            })
        elif entry.is_file():
            if entry.suffix.lower() in MEDIA_EXTS:
                item = _build_usb_media_item(entry.resolve(), root_res)
                total_media_bytes += int(item.get("size") or 0)
                files.append(item)
            else:
                other_files_count += 1

    return {
        "drive": drive,
        "current_rel": current_rel,
        "current_path": str(current_dir),
        "breadcrumbs": breadcrumbs,
        "folders": folders,
        "files": files,
        "all_folders": _collect_all_usb_folders(root_res),
        "other_files_count": other_files_count,
        "total_media_bytes": total_media_bytes,
    }


def create_usb_folder(
    drive_root: str,
    parent_rel: str,
    folder_name: str,
    *,
    car_safe: bool = False,
) -> dict[str, Any]:
    """Create a new subfolder on the mounted USB drive."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    parent_dir = resolve_usb_rel_path(drive["root_path"], parent_rel)
    if not parent_dir.is_dir():
        raise FileNotFoundError("La carpeta padre no existe.")

    clean_name = sanitize_usb_name(folder_name, is_folder=True, car_safe=car_safe)
    target = parent_dir / clean_name
    assert_path_in_usb(target, drive["root_path"])
    if target.exists():
        raise ValueError(f"Ya existe una carpeta o archivo llamado '{clean_name}'.")
    target.mkdir(parents=False, exist_ok=False)

    root_res = Path(drive["root_path"]).resolve()
    return {
        "folder": {
            "type": "folder",
            "name": target.name,
            "path": str(target.resolve()),
            "rel_path": _to_rel_posix(target.resolve(), root_res),
            "audio_count": 0,
            "item_count": 0,
        },
        "drive": resolve_usb_drive(drive["root_path"]),
    }


def rename_usb_entry(
    drive_root: str,
    target_path: str,
    new_name: str,
    *,
    car_safe: bool = False,
) -> dict[str, Any]:
    """Rename a file or subfolder strictly inside the USB drive."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    resolved = assert_path_in_usb(target_path, drive["root_path"], allow_root=False)
    if not resolved.exists():
        raise FileNotFoundError("El archivo o carpeta ya no existe en la USB.")

    is_folder = resolved.is_dir()
    cleaned_raw = (new_name or "").strip()
    if not cleaned_raw:
        raise ValueError("Escribe un nombre válido.")

    if not is_folder and not Path(cleaned_raw).suffix and resolved.suffix:
        cleaned_raw = f"{cleaned_raw}{resolved.suffix}"

    clean_name = sanitize_usb_name(cleaned_raw, is_folder=is_folder, car_safe=car_safe)
    dest = resolved.with_name(clean_name)
    assert_path_in_usb(dest, drive["root_path"], allow_root=False)

    if dest == resolved:
        return {"renamed": False, "path": str(resolved), "name": resolved.name}
    # Allow case-only rename on Windows/FAT32 (where dest.exists() is True for same file)
    same_case_target = dest.name.lower() == resolved.name.lower()
    if dest.exists() and not same_case_target:
        raise ValueError(f"Ya existe un elemento llamado '{clean_name}' en esta carpeta.")

    _invalidate_caches_for(resolved)
    resolved.rename(dest)
    _invalidate_caches_for(dest)
    return {
        "renamed": True,
        "path": str(dest.resolve()),
        "name": dest.name,
        "rel_path": _to_rel_posix(dest.resolve(), Path(drive["root_path"]).resolve()),
    }


def delete_usb_entries(drive_root: str, paths: list[str]) -> dict[str, Any]:
    """Delete files or folders strictly inside the USB drive."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")

    deleted = 0
    errors: list[str] = []
    for raw_path in paths:
        resolved = assert_path_in_usb(raw_path, drive["root_path"], allow_root=False)
        if not resolved.exists():
            continue
        try:
            _invalidate_caches_for(resolved)
            if resolved.is_dir():
                shutil.rmtree(resolved)
            else:
                resolved.unlink()
            deleted += 1
        except OSError as exc:
            errors.append(f"{resolved.name}: {exc}")

    return {
        "deleted_count": deleted,
        "errors": errors,
        "drive": resolve_usb_drive(drive["root_path"]),
    }


def move_usb_entries(drive_root: str, paths: list[str], dest_rel: str) -> dict[str, Any]:
    """Move files or folders to another folder on the same USB drive."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    dest_dir = resolve_usb_rel_path(drive["root_path"], dest_rel)
    if not dest_dir.is_dir():
        raise FileNotFoundError("La carpeta de destino no existe en la USB.")
    dest_res = dest_dir.resolve()

    moved = 0
    errors: list[str] = []
    for raw_path in paths:
        src = assert_path_in_usb(raw_path, drive["root_path"], allow_root=False)
        if not src.exists():
            continue
        if src.parent.resolve() == dest_res:
            continue
        if src.is_dir() and (dest_res == src or src in dest_res.parents):
            errors.append(f"No puedes mover '{src.name}' dentro de sí misma.")
            continue
        try:
            target = _unique_target_path(dest_res, src.name)
            _invalidate_caches_for(src)
            shutil.move(str(src), str(target))
            _invalidate_caches_for(target)
            moved += 1
        except OSError as exc:
            errors.append(f"{src.name}: {exc}")

    return {
        "moved_count": moved,
        "errors": errors,
        "drive": resolve_usb_drive(drive["root_path"]),
    }


def _track_sort_key(item: Path, meta: dict[str, Any]) -> tuple[int, int, str]:
    raw_track = str(meta.get("track") or "").split("/")[0].strip()
    if raw_track.isdigit():
        return (0, int(raw_track), item.name.lower())
    m = _NUMBER_PREFIX_RE.match(item.stem)
    if m:
        return (1, int(m.group(1)), item.name.lower())
    return (2, 0, item.name.lower())


def natural_track_sort_key(path: Path) -> tuple[int, str]:
    """Sort key honoring numeric track prefixes (1, 2, ..., 10) before filename."""
    stem = path.stem.lstrip()
    match = re.match(r"^(\d{1,4})\b", stem)
    num = int(match.group(1)) if match else 10**9
    return (num, path.name.lower())


def sattolo_derangement_indices(n: int) -> list[int]:
    """Generate a uniform single-cycle derangement (zero fixed points for n >= 2)."""
    if n < 2:
        return list(range(n))
    perm = list(range(n))
    for i in range(n - 1, 0, -1):
        j = secrets.randbelow(i)  # strictly < i => no index stays in its own slot
        perm[i], perm[j] = perm[j], perm[i]
    return perm


def organize_usb_folder(
    drive_root: str,
    target_rel: str,
    strategy: str,
    *,
    car_safe: bool = False,
) -> dict[str, Any]:
    """Organize audio tracks inside a USB folder (renumber, by_artist, by_artist_album, fat32_clean)."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    target_dir = resolve_usb_rel_path(drive["root_path"], target_rel)
    if not target_dir.is_dir():
        raise FileNotFoundError("La carpeta seleccionada no existe.")

    audio_files = [
        p.resolve()
        for p in target_dir.iterdir()
        if p.is_file() and not _is_ignored_entry(p) and p.suffix.lower() in AUDIO_EXTS
    ]

    affected = 0
    if strategy == "renumber":
        if not audio_files:
            return {"affected": 0, "strategy": strategy}
        probed_pairs = [(p, probe_media_tags_direct(p)) for p in audio_files]
        probed_pairs.sort(key=lambda pair: _track_sort_key(pair[0], pair[1]))
        width = 3 if len(probed_pairs) >= 100 else 2

        # Two-pass rename prevents collisions like 02 -> 01 overwriting 01
        staged: list[tuple[Path, str]] = []
        for idx, (src, _) in enumerate(probed_pairs, start=1):
            base_stem = strip_track_number_prefix(src.stem)
            clean_name = sanitize_usb_name(f"{idx:0{width}d} - {base_stem}{src.suffix}", car_safe=car_safe)
            tmp_path = src.with_name(f".exclaim_renum_{uuid.uuid4().hex[:8]}{src.suffix}")
            _invalidate_caches_for(src)
            src.rename(tmp_path)
            staged.append((tmp_path, clean_name))

        for tmp_path, final_name in staged:
            final_target = _unique_target_path(target_dir, final_name)
            tmp_path.rename(final_target)
            _invalidate_caches_for(final_target)
            affected += 1
        return {"affected": affected, "strategy": strategy}

    if strategy in {"by_artist", "by_artist_album"}:
        for src in audio_files:
            meta = probe_media_tags_direct(src)
            artist_name = sanitize_usb_name(
                str(meta.get("artist") or "Artista Desconocido"),
                is_folder=True,
                car_safe=car_safe,
            )
            dest_sub = target_dir / artist_name
            if strategy == "by_artist_album":
                album_name = sanitize_usb_name(
                    str(meta.get("album") or "Sin Album"),
                    is_folder=True,
                    car_safe=car_safe,
                )
                dest_sub = dest_sub / album_name
            dest_sub.mkdir(parents=True, exist_ok=True)
            _invalidate_caches_for(src)
            move_to_unique_destination(src, dest_sub)
            affected += 1
        return {"affected": affected, "strategy": strategy}

    if strategy == "shuffle_derangement":
        if len(audio_files) < 2:
            return {
                "affected": 0,
                "strategy": strategy,
                "algorithm": "sattolo_derangement",
                "fixed_points": 0,
                "errors": [],
                "message": "Se necesitan al menos 2 canciones en esta carpeta para aleatorizar sin repetir posiciones.",
            }
        sorted_files = sorted(audio_files, key=natural_track_sort_key)
        perm = sattolo_derangement_indices(len(sorted_files))
        ordered = [sorted_files[i] for i in perm]
        width = 3 if len(ordered) >= 100 else 2

        stage_dir = target_dir / f".exclaim_shuf_{uuid.uuid4().hex}"
        stage_dir.mkdir(parents=True, exist_ok=True)
        staged: list[tuple[Path, Path, str]] = []
        errors: list[str] = []
        for idx, src in enumerate(ordered, start=1):
            base_stem = strip_track_number_prefix(src.stem)
            final_name = sanitize_usb_name(
                f"{idx:0{width}d} - {base_stem}{src.suffix}",
                car_safe=car_safe,
            )
            tmp_path = stage_dir / f"slot_{idx - 1}{src.suffix}"
            try:
                _invalidate_caches_for(src)
                src.rename(tmp_path)
                staged.append((src, tmp_path, final_name))
            except OSError as exc:
                errors.append(f"No se pudo preparar '{src.name}': {exc}")

        for orig_src, tmp_path, final_name in staged:
            final_target = _unique_target_path(target_dir, final_name)
            try:
                tmp_path.rename(final_target)
                _invalidate_caches_for(final_target)
                affected += 1
            except OSError as exc:
                try:
                    tmp_path.rename(orig_src)
                except OSError:
                    pass
                errors.append(f"No se pudo mover '{final_name}': {exc}")
        try:
            if not any(stage_dir.iterdir()):
                stage_dir.rmdir()
        except OSError:
            pass
        return {
            "affected": affected,
            "strategy": strategy,
            "algorithm": "sattolo_derangement",
            "fixed_points": 0,
            "errors": errors,
            "message": f"Se aleatorizaron {affected} canciones con algoritmo Sattolo (ninguna conservó su posición anterior).",
        }

    if strategy == "fat32_clean":
        for src in audio_files:
            cleaned = sanitize_usb_name(src.name, is_folder=False, car_safe=True)
            if cleaned != src.name:
                target = _unique_target_path(target_dir, cleaned, skip_resolved=src)
                if target != src:
                    _invalidate_caches_for(src)
                    src.rename(target)
                    _invalidate_caches_for(target)
                    affected += 1
        return {"affected": affected, "strategy": strategy}

    raise ValueError("Estrategia de organización no reconocida.")


def copy_library_tracks_to_usb(
    drive_root: str,
    dest_rel: str,
    source_paths: list[str],
    *,
    car_safe: bool = False,
    renumber: bool = False,
) -> dict[str, Any]:
    """Copy allowed local library tracks directly onto a folder on the USB drive."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    dest_dir = resolve_usb_rel_path(drive["root_path"], dest_rel)
    if not dest_dir.is_dir():
        raise FileNotFoundError("La carpeta de destino no existe en la USB.")

    valid_sources: list[Path] = []
    total_bytes = 0
    for raw in source_paths:
        src = Path(raw)
        if not is_allowed_media_path(src):
            raise PermissionError(f"Ruta no permitida para copiar: {src.name}")
        resolved = src.resolve()
        if not resolved.is_file():
            raise FileNotFoundError(f"El archivo ya no existe: {resolved.name}")
        valid_sources.append(resolved)
        total_bytes += resolved.stat().st_size

    reserve = 4 * 1024 * 1024
    if total_bytes + reserve > drive["free_bytes"]:
        raise ValueError("No hay suficiente espacio libre en la memoria USB para copiar estas canciones.")

    next_num = get_next_usb_track_number(dest_dir) if renumber else 0
    width = 3 if (next_num + len(valid_sources)) >= 100 else 2
    copied: list[str] = []

    for offset, src in enumerate(valid_sources):
        base_stem = strip_track_number_prefix(src.stem) if renumber else src.stem
        candidate_name = f"{next_num + offset:0{width}d} - {base_stem}{src.suffix}" if renumber else src.name
        clean_name = sanitize_usb_name(candidate_name, is_folder=False, car_safe=car_safe)
        dest_file = _unique_target_path(dest_dir, clean_name)
        shutil.copy2(src, dest_file)
        copied.append(str(dest_file.resolve()))

    return {
        "copied_count": len(copied),
        "copied_paths": copied,
        "drive": resolve_usb_drive(drive["root_path"]),
    }


def apply_usb_metadata(
    drive_root: str,
    target_path: str,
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
    """Write real embedded tags and cover art directly into a USB audio file."""
    drive = resolve_usb_drive(drive_root)
    if not drive["writable"]:
        raise PermissionError("La unidad USB está protegida contra escritura.")
    resolved = assert_path_in_usb(target_path, drive["root_path"], allow_root=False)
    item = _apply_audio_metadata_core(
        resolved,
        title=title,
        artist=artist,
        album=album,
        year=year,
        genre=genre,
        track=track,
        cover_url=cover_url,
        cover_base64=cover_base64,
        allow_sidecar_fallback=False,
        delete_sidecar=False,
        source="usb",
    )
    root_res = Path(drive["root_path"]).resolve()
    item["rel_path"] = _to_rel_posix(resolved, root_res)
    item["usb_root"] = str(root_res)
    return item


def get_usb_cover(drive_root: str, target_path: str) -> tuple[bytes, str] | None:
    """Read cover art stored strictly inside a media file on the mounted USB."""
    drive = resolve_usb_drive(drive_root)
    resolved = assert_path_in_usb(target_path, drive["root_path"], allow_root=False)
    return extract_embedded_cover_only(resolved)


def get_usb_stream_file(drive_root: str, target_path: str) -> Path:
    """Validate and return a media file path on the USB for local playback streaming."""
    drive = resolve_usb_drive(drive_root)
    resolved = assert_path_in_usb(target_path, drive["root_path"], allow_root=False)
    if not resolved.is_file() or resolved.suffix.lower() not in MEDIA_EXTS:
        raise FileNotFoundError("El archivo multimedia no existe en la USB.")
    return resolved


def eject_usb_drive(drive_root: str) -> dict[str, Any]:
    """Safely flush caches and eject/unmount a removable USB drive."""
    drive = resolve_usb_drive(drive_root)
    root_str = drive["root_path"]
    device = drive.get("device") or ""

    if sys.platform == "win32":
        letter = Path(root_str).drive.rstrip("\\/")
        if not letter or len(letter) != 2 or letter[1] != ":":
            raise RuntimeError("No se pudo determinar la letra de la unidad USB.")
        ps_script = (
            f"$shell = New-Object -ComObject Shell.Application; "
            f"$item = $shell.Namespace(17).ParseName('{letter}'); "
            f"if ($null -eq $item) {{ throw 'Unidad no encontrada' }}; "
            f"$item.InvokeVerb('Eject'); "
            f"Start-Sleep -Milliseconds 900"
        )
        proc = subprocess.run(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", ps_script],
            **_subprocess_kwargs(),
        )
        if proc.returncode != 0:
            err = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
            raise RuntimeError(err or f"Windows no pudo expulsar {letter} porque algún archivo sigue en uso.")
        return {
            "ejected": True,
            "message": f"Solicitud de expulsión enviada para {drive['display_name']}. Ya puedes desconectar la memoria con seguridad.",
        }

    if sys.platform.startswith("linux"):
        try:
            os.sync()
        except OSError:
            pass
        unmounted = False
        last_err = ""
        if device.startswith("/dev/"):
            proc = subprocess.run(["udisksctl", "unmount", "-b", device], **_subprocess_kwargs())
            if proc.returncode == 0:
                unmounted = True
                base_dev = f"/dev/{_linux_base_block_name(device)}"
                subprocess.run(["udisksctl", "power-off", "-b", base_dev], **_subprocess_kwargs())
            else:
                last_err = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
        if not unmounted:
            proc2 = subprocess.run(["umount", root_str], **_subprocess_kwargs())
            if proc2.returncode == 0:
                unmounted = True
            else:
                last_err = (proc2.stderr or b"").decode("utf-8", errors="ignore").strip() or last_err
        if not unmounted:
            raise RuntimeError(last_err or "No se pudo desmontar la USB; verifica que ningún programa la esté usando.")
        return {
            "ejected": True,
            "message": f"{drive['display_name']} desmontada con seguridad. Ya puedes desconectarla.",
        }

    if sys.platform == "darwin":
        proc = subprocess.run(["diskutil", "eject", root_str], **_subprocess_kwargs())
        if proc.returncode != 0:
            err = (proc.stderr or b"").decode("utf-8", errors="ignore").strip()
            raise RuntimeError(err or "No se pudo expulsar la unidad USB.")
        return {
            "ejected": True,
            "message": f"{drive['display_name']} expulsada con seguridad.",
        }

    raise RuntimeError("Expulsión USB no compatible en esta plataforma.")


def inspect_audio_for_ytm_scan(path: Path) -> dict[str, Any]:
    """Read tags, duration, cover art dimensions, and any embedded YouTube video ID from an audio file."""
    from app.library_service import _probe_tags_mutagen, extract_embedded_cover_only
    from app.ytmusic_service import find_youtube_id_in_text, probe_image_dimensions

    meta = _probe_tags_mutagen(path) or {}
    cover_dims: tuple[int, int] | None = None
    embedded_youtube_id: str | None = None

    try:
        import mutagen  # type: ignore

        mf = mutagen.File(str(path))
        if mf is not None and getattr(mf, "tags", None) is not None:
            for key, val in mf.tags.items():
                if embedded_youtube_id is None:
                    text_candidates: list[str] = []
                    if hasattr(val, "url") and isinstance(val.url, str):
                        text_candidates.append(val.url)
                    if hasattr(val, "text"):
                        tv = val.text
                        if isinstance(tv, (list, tuple)):
                            text_candidates.extend(str(x) for x in tv)
                        elif tv is not None:
                            text_candidates.append(str(tv))
                    elif isinstance(val, (list, tuple)):
                        text_candidates.extend(str(x) for x in val)
                    elif isinstance(val, str):
                        text_candidates.append(val)
                    for cand in text_candidates:
                        found = find_youtube_id_in_text(cand)
                        if found:
                            embedded_youtube_id = found
                            break
    except Exception:
        pass

    try:
        cov = extract_embedded_cover_only(path)
        if cov and cov[0]:
            cover_dims = probe_image_dimensions(cov[0])
    except Exception:
        pass

    raw_dur = meta.get("duration")
    dur_int = int(round(float(raw_dur))) if isinstance(raw_dur, (int, float)) and raw_dur > 0 else None
    return {
        "title": meta.get("title"),
        "artist": meta.get("artist"),
        "album": meta.get("album"),
        "track": meta.get("track"),
        "duration": dur_int,
        "cover_dims": cover_dims,
        "embedded_youtube_id": embedded_youtube_id,
    }
