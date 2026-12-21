"""Automated tests for !Download backend endpoints, updater, format selectors, and helpers."""

from __future__ import annotations

import sys
import time
import zipfile
from pathlib import Path

from fastapi.testclient import TestClient

from app.config import APP_DEVELOPER, APP_NAME, APP_VERSION
from app.jobs import JobManager, JobState
from app.main import app
from app.media_service import (
    build_video_format_selector,
    format_content_disposition,
    move_to_unique_destination,
    parse_video_options,
    validate_url,
)
from app.schemas import DownloadRequest
from app.updater import ZipOverrideFinder, parse_semver


def test_index_returns_html() -> None:
    with TestClient(app) as client:
        resp = client.get("/")
    assert resp.status_code == 200
    assert APP_NAME in resp.text
    assert APP_DEVELOPER in resp.text


def test_health_and_app_info_report_tools_and_branding() -> None:
    with TestClient(app) as client:
        health = client.get("/api/health")
        info = client.get("/api/app-info")

    assert health.status_code == 200
    tools = health.json()["tools"]
    assert tools["yt_dlp"]["available"] is True
    assert tools["ffmpeg"]["available"] is True
    assert tools["ffprobe"]["available"] is True
    assert tools["deno"]["available"] is True

    assert info.status_code == 200
    payload = info.json()
    assert payload["name"] == APP_NAME
    assert payload["developer"] == APP_DEVELOPER
    assert payload["version"] == APP_VERSION
    assert payload["platform"] == sys.platform
    assert isinstance(payload["can_self_update"], bool)


def test_info_rejects_invalid_and_local_urls() -> None:
    with TestClient(app) as client:
        for bad_url in [
            "not-a-url",
            "file:///etc/passwd",
            "http://127.0.0.1:8000/test",
            "http://localhost:8000/test",
            "http://192.168.1.10/video.mp4",
        ]:
            resp = client.post("/api/info", json={"url": bad_url})
            assert resp.status_code == 400, f"Expected 400 for {bad_url}, got {resp.status_code}"


def test_validate_url_accepts_public_http_https() -> None:
    assert validate_url("  https://www.youtube.com/watch?v=jNQXAC9IVRw  ") == (
        "https://www.youtube.com/watch?v=jNQXAC9IVRw"
    )


def test_parse_video_options_extracts_rich_metadata_and_adds_audio_size() -> None:
    raw_formats = [
        {"ext": "mhtml", "format_note": "storyboard", "vcodec": "none", "height": 180},
        {"ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 128, "filesize": 1_600_000},
        {
            "ext": "mp4",
            "width": 1920,
            "height": 1080,
            "fps": 30,
            "vcodec": "avc1.640028",
            "acodec": "none",
            "tbr": 2500,
            "filesize": 20_000_000,
            "dynamic_range": "SDR",
        },
        {
            "ext": "webm",
            "width": 1920,
            "height": 1080,
            "fps": 60,
            "vcodec": "vp09.00.41",
            "acodec": "none",
            "tbr": 3200,
            "filesize": 24_000_000,
            "dynamic_range": "SDR",
        },
        {
            "ext": "webm",
            "width": 3840,
            "height": 2160,
            "fps": 60,
            "vcodec": "vp09.02.51",
            "acodec": "none",
            "tbr": 12000,
            "filesize": 80_000_000,
            "dynamic_range": "HDR10",
        },
        {
            "ext": "mp4",
            "width": 1280,
            "height": 720,
            "fps": 30,
            "vcodec": "avc1.4d401f",
            "acodec": "mp4a.40.2",
            "tbr": 1500,
            "filesize": 14_000_000,
        },
    ]
    options, abr, acodec = parse_video_options(raw_formats, duration=100)

    assert abr == 128
    assert acodec == "Opus"
    assert [opt.height for opt in options] == [2160, 1080, 720]
    assert options[0].label == "4K (2160p)"
    assert options[0].width == 3840
    assert options[0].dynamic_range == "HDR"
    assert options[0].tbr == 12000
    assert options[0].fps == 60
    assert options[0].filesize_approx == 81_600_000
    assert options[1].label == "Full HD (1080p)"
    assert options[1].fps == 60
    assert options[1].dynamic_range is None
    assert options[2].filesize_approx == 14_000_000


def test_parse_video_options_fallback_when_height_missing() -> None:
    raw_formats = [
        {"ext": "mp4", "vcodec": "h264", "acodec": "aac", "tbr": 1200},
    ]
    options, _, _ = parse_video_options(raw_formats, duration=10)
    assert len(options) == 1
    assert options[0].height is None
    assert options[0].label == "Mejor calidad disponible"
    assert options[0].filesize_approx == 1_500_000


def test_build_video_format_selector_preserves_exact_height_before_fallback() -> None:
    sel_4k_mp4 = build_video_format_selector(2160, "mp4")
    assert sel_4k_mp4.index("height=2160") < sel_4k_mp4.index("height<=2160")
    assert "bestvideo[height=2160]+bestaudio" in sel_4k_mp4

    sel_1080_mp4 = build_video_format_selector(1080, "mp4")
    assert sel_1080_mp4.startswith("bestvideo[height=1080][vcodec^=avc1]+bestaudio[ext=m4a]")

    sel_mkv = build_video_format_selector(1440, "mkv")
    assert sel_mkv.startswith("bestvideo[height=1440]+bestaudio")

    sel_webm = build_video_format_selector(720, "webm")
    assert sel_webm.startswith("bestvideo[height=720][ext=webm]+bestaudio[ext=webm]")


def test_format_content_disposition_is_pure_ascii_with_utf8_filename() -> None:
    header = format_content_disposition("Canción de prueba — ñandú 🎵.mp3")
    header.encode("latin-1")
    assert "attachment;" in header
    assert "filename*=UTF-8''" in header
    assert "%C3%B1and%C3%BA" in header


def test_missing_job_endpoints_return_404() -> None:
    with TestClient(app) as client:
        assert client.get("/api/downloads/doesnotexist").status_code == 404
        assert client.post("/api/downloads/doesnotexist/cancel").status_code == 404
        assert client.get("/api/downloads/doesnotexist/file").status_code == 404


def test_cancel_queued_job_marks_cancelled(monkeypatch) -> None:
    manager = JobManager(max_workers=1)
    monkeypatch.setattr(manager._executor, "submit", lambda *args, **kwargs: None)

    req = DownloadRequest(url="https://example.com/video", mode="audio", audio_format="mp3")
    job = manager.create_job(req)
    cancelled = manager.cancel_job(job.job_id)

    assert cancelled is not None
    assert cancelled.status == "cancelled"
    assert not job.job_dir.exists()
    manager.shutdown()


def test_move_to_unique_destination_and_persistent_cleanup(tmp_path: Path) -> None:
    dest_dir = tmp_path / "UserDownloads"
    dest_dir.mkdir()
    (dest_dir / "clip.mp4").write_bytes(b"existing")

    temp_job_dir = tmp_path / "job_123"
    temp_job_dir.mkdir()
    src = temp_job_dir / "clip.mp4"
    src.write_bytes(b"new-video")

    moved = move_to_unique_destination(src, dest_dir)
    assert moved.name == "clip (1).mp4"
    assert moved.read_bytes() == b"new-video"
    assert (dest_dir / "clip.mp4").read_bytes() == b"existing"

    manager = JobManager(max_workers=1)
    req = DownloadRequest(url="https://example.com/v", mode="video")
    state = JobState(
        job_id="job_123",
        request=req,
        job_dir=temp_job_dir,
        mode="video",
        quality_label="1080p · MP4",
        status="completed",
        output_path=moved,
        saved_path=str(moved),
        is_persistent_file=True,
        updated_at=time.time() - 9999,
    )
    manager._jobs["job_123"] = state
    removed = manager.cleanup_expired_jobs(ttl_seconds=60)
    assert removed == 1
    assert not temp_job_dir.exists()
    assert moved.is_file()  # Persistent desktop download must NEVER be deleted
    manager.shutdown()


def test_parse_semver_and_zip_override_finder(tmp_path: Path) -> None:
    assert parse_semver("v1.2.3") > parse_semver("1.2.0")
    assert parse_semver("2026.11.24") > parse_semver("2026.11.23")

    zip_path = tmp_path / "override.zip"
    with zipfile.ZipFile(zip_path, "w") as zf:
        zf.writestr("dummy_override_pkg/__init__.py", 'VERSION = "9.9.9"\n')

    finder = ZipOverrideFinder(zip_path, prefixes=("dummy_override_pkg",))
    sys.meta_path.insert(0, finder)
    try:
        import dummy_override_pkg  # type: ignore[import-not-found]

        assert dummy_override_pkg.VERSION == "9.9.9"
    finally:
        sys.meta_path.remove(finder)
        sys.modules.pop("dummy_override_pkg", None)


def test_xdg_user_download_dir_parses_user_dirs(tmp_path: Path, monkeypatch) -> None:
    from app.config import _xdg_user_download_dir

    monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
    config_dir = tmp_path / ".config"
    config_dir.mkdir()
    target_dl = tmp_path / "Descargas"
    target_dl.mkdir()
    (config_dir / "user-dirs.dirs").write_text(
        '# comment\nXDG_DOWNLOAD_DIR="$HOME/Descargas"\n',
        encoding="utf-8",
    )

    assert _xdg_user_download_dir(tmp_path) == target_dl


def test_resolve_binary_posix_ignores_exe_and_non_executable(tmp_path: Path, monkeypatch) -> None:
    import app.config as cfg

    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "ffmpeg.exe").write_bytes(b"win")
    non_exec = bin_dir / "ffmpeg"
    non_exec.write_bytes(b"linux-no-exec")

    monkeypatch.setattr(cfg.sys, "platform", "linux")
    monkeypatch.setattr(cfg, "_candidate_bin_dirs", lambda: [bin_dir])
    monkeypatch.setattr(cfg.shutil, "which", lambda name: None)
    monkeypatch.setattr(cfg.os, "access", lambda path, mode: False)

    assert cfg.resolve_binary("ffmpeg") is None

    monkeypatch.setattr(
        cfg.os,
        "access",
        lambda path, mode: Path(path) == non_exec,
    )
    assert cfg.resolve_binary("ffmpeg") == str(non_exec)


def test_linux_open_path_and_reveal_file_manager(tmp_path: Path, monkeypatch) -> None:
    import app.platform_utils as pu

    sample_file = tmp_path / "video prueba.mp4"
    sample_file.write_bytes(b"data")

    monkeypatch.setattr(pu.sys, "platform", "linux")

    popen_calls: list[list[str]] = []

    class DummyProc:
        pass

    def fake_popen(cmd, **kwargs):
        popen_calls.append(list(cmd))
        return DummyProc()

    monkeypatch.setattr(pu.subprocess, "Popen", fake_popen)

    # 1) open_path_in_os uses xdg-open when available
    monkeypatch.setattr(pu.shutil, "which", lambda name: "/usr/bin/xdg-open" if name == "xdg-open" else None)
    pu.open_path_in_os(sample_file)
    assert popen_calls[-1] == ["/usr/bin/xdg-open", str(sample_file)]

    # 2) reveal_in_file_manager uses gdbus ShowItems when available and returning 0
    run_calls: list[list[str]] = []

    class DummyCompleted:
        def __init__(self, returncode: int) -> None:
            self.returncode = returncode

    def fake_run(cmd, **kwargs):
        run_calls.append(list(cmd))
        return DummyCompleted(0)

    monkeypatch.setattr(pu.subprocess, "run", fake_run)
    monkeypatch.setattr(
        pu.shutil,
        "which",
        lambda name: f"/usr/bin/{name}" if name in {"gdbus", "xdg-open"} else None,
    )
    pu.reveal_in_file_manager(sample_file)
    assert run_calls
    assert "org.freedesktop.FileManager1.ShowItems" in run_calls[-1]

    # 3) reveal_in_file_manager falls back to opening parent folder when gdbus fails
    monkeypatch.setattr(pu.subprocess, "run", lambda cmd, **kwargs: DummyCompleted(1))
    pu.reveal_in_file_manager(sample_file)
    assert popen_calls[-1] == ["/usr/bin/xdg-open", str(sample_file.parent)]


def test_pick_release_asset_windows_and_linux() -> None:
    from app.updater import _pick_release_asset

    assets = [
        {"name": "Download-Setup-v1.1.0.exe", "browser_download_url": "https://github.com/a/setup.exe"},
        {"name": "Download-Portable-v1.1.0.zip", "browser_download_url": "https://github.com/a/portable.zip"},
        {"name": "Download-v1.1.0-linux-aarch64.AppImage", "browser_download_url": "https://github.com/a/arm.AppImage"},
        {"name": "Download-v1.1.0-linux-x86_64.AppImage", "browser_download_url": "https://github.com/a/x64.AppImage"},
        {"name": "Download-Portable-v1.1.0-linux-x86_64.tar.gz", "browser_download_url": "https://github.com/a/x64.tar.gz"},
        {"name": "Download-v1.1.0-linux-amd64.deb", "browser_download_url": "https://github.com/a/amd64.deb"},
    ]

    win_pick = _pick_release_asset(assets, platform_name="win32")
    assert win_pick is not None and win_pick["name"] == "Download-Setup-v1.1.0.exe"

    linux_appimage = _pick_release_asset(
        assets, platform_name="linux", arch="x86_64", is_appimage=True, writable_app_dir=False
    )
    assert linux_appimage is not None and linux_appimage["name"] == "Download-v1.1.0-linux-x86_64.AppImage"

    linux_tar = _pick_release_asset(
        assets, platform_name="linux", arch="x86_64", is_appimage=False, writable_app_dir=True
    )
    assert linux_tar is not None and linux_tar["name"] == "Download-Portable-v1.1.0-linux-x86_64.tar.gz"

    linux_arm = _pick_release_asset(
        assets, platform_name="linux", arch="aarch64", is_appimage=True, writable_app_dir=False
    )
    assert linux_arm is not None and linux_arm["name"] == "Download-v1.1.0-linux-aarch64.AppImage"

    # When only x86_64 binaries exist, aarch64 must not select an x86_64 binary
    only_x64 = [a for a in assets if "x86_64" in a["name"] or "amd64" in a["name"]]
    assert (
        _pick_release_asset(
            only_x64, platform_name="linux", arch="aarch64", is_appimage=True, writable_app_dir=False
        )
        is None
    )


def test_desktop_gui_backend_and_restart_command(monkeypatch) -> None:
    import desktop_main

    monkeypatch.delenv("DOWNLOAD_GUI", raising=False)
    assert desktop_main._resolve_gui_backend("win32") == "edgechromium"
    assert desktop_main._resolve_gui_backend("darwin") == "cocoa"

    # Linux Qt detection
    monkeypatch.setattr(
        desktop_main.importlib.util,
        "find_spec",
        lambda name: object() if name in {"qtpy", "PyQt6.QtWebEngineWidgets"} else None,
    )
    assert desktop_main._resolve_gui_backend("linux") == "qt"

    # Linux GTK fallback detection
    monkeypatch.setattr(
        desktop_main.importlib.util,
        "find_spec",
        lambda name: object() if name == "gi" else None,
    )
    assert desktop_main._resolve_gui_backend("linux") == "gtk"

    # Explicit override
    monkeypatch.setenv("DOWNLOAD_GUI", "gtk")
    assert desktop_main._resolve_gui_backend("linux") == "gtk"
    monkeypatch.delenv("DOWNLOAD_GUI", raising=False)

    # Restart command variants
    monkeypatch.setattr(desktop_main.sys, "argv", ["desktop_main.py", "--flag"])
    monkeypatch.setenv("APPIMAGE", "/tmp/Download.AppImage")
    assert desktop_main._build_restart_command() == ["/tmp/Download.AppImage", "--flag"]

    monkeypatch.delenv("APPIMAGE", raising=False)
    monkeypatch.setattr(desktop_main, "IS_FROZEN", True)
    assert desktop_main._build_restart_command() == [sys.executable, "--flag"]

    monkeypatch.setattr(desktop_main, "IS_FROZEN", False)
    assert desktop_main._build_restart_command() == [sys.executable, "desktop_main.py", "--flag"]

    bridge = desktop_main.DesktopBridge(object())  # type: ignore[arg-type]
    public_attrs = [name for name in dir(bridge) if not name.startswith("_")]
    assert "window" not in public_attrs
    assert "server" not in public_attrs
    assert "select_media_files" in public_attrs
    assert all(callable(getattr(bridge, name)) for name in public_attrs)


def test_playlist_detection_parsing_and_download_options(tmp_path: Path) -> None:
    from app.media_service import (
        _parse_playlist_response,
        build_download_ydl_opts,
        sanitize_folder_name,
        should_extract_playlist,
        url_has_video_and_list,
    )

    normal_pl = "https://www.youtube.com/playlist?list=PL123456"
    assert url_has_video_and_list(normal_pl) is False
    assert should_extract_playlist(normal_pl, "auto") is True

    video_plus_list = "https://www.youtube.com/watch?v=abc123&list=PL123456"
    assert url_has_video_and_list(video_plus_list) is True
    assert should_extract_playlist(video_plus_list, "auto") is True
    assert should_extract_playlist(video_plus_list, "single") is False

    rd_mix = "https://www.youtube.com/watch?v=abc123&list=RDabc123"
    assert url_has_video_and_list(rd_mix) is True
    assert should_extract_playlist(rd_mix, "auto") is False
    assert should_extract_playlist(rd_mix, "playlist") is True

    raw_info = {
        "_type": "playlist",
        "title": "Mi Lista: Favoritos / 2026?",
        "uploader": "Juan",
        "extractor_key": "YoutubeTab",
        "entries": [
            {"id": "vid11111111", "title": "Pista 1", "duration": 120},
            {"id": "priv2222222", "title": "[Private video]", "duration": 90},
            None,
            {"id": "vid44444444", "title": "Pista 4", "duration": 180},
        ],
    }
    parsed = _parse_playlist_response(normal_pl, raw_info, can_toggle=False)
    assert parsed.is_playlist is True
    assert parsed.playlist_count == 2
    assert [e.index for e in parsed.playlist_entries] == [1, 4]
    assert parsed.playlist_entries[0].url == "https://www.youtube.com/watch?v=vid11111111"
    assert sanitize_folder_name("Mi Lista: Favoritos / 2026?") == "Mi Lista_ Favoritos _ 2026_"

    req = DownloadRequest(
        url=normal_pl,
        mode="audio",
        audio_format="mp3",
        audio_bitrate=192,
        is_playlist=True,
        playlist_items=[4, 1, 4],
    )
    opts = build_download_ydl_opts(req, tmp_path, lambda _: None, lambda _: None)
    assert opts["noplaylist"] is False
    assert opts["playlist_items"] == "1,4"
    assert "%(autonumber)02d" in opts["outtmpl"]


def test_altstore_source_generator_deduplicates_and_sorts() -> None:
    from scripts.generate_altstore_source import BUNDLE_ID, build_altstore_source

    v15 = build_altstore_source("v1.5.0", ipa_size=25_000_000, release_date="2026-11-25T00:00:00Z")
    v16 = build_altstore_source(
        "1.6.0",
        ipa_size=26_123_456,
        existing_data=v15,
        release_date="2026-11-26T00:00:00Z",
    )
    app_entry = v16["apps"][0]
    assert app_entry["bundleIdentifier"] == BUNDLE_ID
    assert [v["version"] for v in app_entry["versions"]] == ["1.6.0", "1.5.0"]
    assert app_entry["versions"][0]["size"] == 26_123_456
    assert app_entry["versions"][0]["downloadURL"].endswith("/v1.6.0/Download-v1.6.0-ios.ipa")


def test_library_playlists_upload_stream_and_metadata_tagging(tmp_path: Path, monkeypatch) -> None:
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    monkeypatch.setattr(lib, "get_download_dir", lambda: tmp_path / "downloads")
    (tmp_path / "downloads").mkdir()

    assert lib.clean_track_query("01 - Mi Cancion (Official Video) [HD].mp3") == "Mi Cancion"
    assert lib.is_allowed_media_path(tmp_path / "outside.mp3") is False

    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None
    sample_mp3 = tmp_path / "src.mp3"
    proc = subprocess.run(
        [ffmpeg, "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "0.5", "-q:a", "9", str(sample_mp3)],
        capture_output=True,
        check=False,
    )
    assert proc.returncode == 0 and sample_mp3.is_file()

    with TestClient(app) as client:
        # 1) Upload external audio file
        upload = client.post(
            "/api/library/upload",
            files={"file": ("track externo.mp3", sample_mp3.read_bytes(), "audio/mpeg")},
        )
        assert upload.status_code == 200
        item = upload.json()["item"]
        track_path = item["path"]
        assert item["source"] == "imported"

        # 2) HTTP Range streaming returns 206 Partial Content
        stream_resp = client.get(
            "/api/library/stream",
            params={"path": track_path},
            headers={"Range": "bytes=0-127"},
        )
        assert stream_resp.status_code == 206
        assert len(stream_resp.content) == 128

        # 3) Apply manual metadata + tiny PNG cover
        tiny_png_b64 = (
            "data:image/png;base64,"
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2Z0AAAAASUVORK5CYII="
        )
        tag_resp = client.post(
            "/api/library/metadata/apply",
            json={
                "path": track_path,
                "title": "Nueva Pista",
                "artist": "Artista Prueba",
                "album": "Album 2026",
                "year": "2026",
                "genre": "Pop",
                "track": "1/10",
                "cover_base64": tiny_png_b64,
            },
        )
        assert tag_resp.status_code == 200
        tagged = tag_resp.json()["item"]
        assert tagged["title"] == "Nueva Pista"
        assert tagged["artist"] == "Artista Prueba"
        assert tagged["album"] == "Album 2026"
        assert tagged["year"] == "2026"
        assert tagged["has_cover"] is True

        cover_resp = client.get("/api/library/cover", params={"path": track_path})
        assert cover_resp.status_code == 200
        assert cover_resp.headers["content-type"].startswith("image/")

        # 4) Playlist CRUD
        pl_create = client.post(
            "/api/library/playlists",
            json={"name": "Mix Audio", "kind": "audio", "items": [track_path]},
        )
        assert pl_create.status_code == 200
        pl_id = pl_create.json()["playlist"]["id"]

        pl_list = client.get("/api/library/playlists").json()["playlists"]
        assert len(pl_list) == 1 and pl_list[0]["name"] == "Mix Audio"

        pl_upd = client.put(f"/api/library/playlists/{pl_id}", json={"name": "Mix Editado"})
        assert pl_upd.status_code == 200
        assert pl_upd.json()["playlist"]["name"] == "Mix Editado"

        pl_del = client.delete(f"/api/library/playlists/{pl_id}")
        assert pl_del.status_code == 200
        assert client.get("/api/library/playlists").json()["playlists"] == []


def test_wav_sidecar_cover_and_device_folder_discovery(tmp_path: Path, monkeypatch) -> None:
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    dl_dir = tmp_path / "downloads"
    album_dir = dl_dir / "El Buen Ejemplo"
    album_dir.mkdir(parents=True)
    device_music = tmp_path / "DeviceMusic"
    device_music.mkdir()
    monkeypatch.setattr(lib, "get_download_dir", lambda: dl_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [(device_music, "Música")])

    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None
    wav_path = album_dir / "Aguaje Activado.wav"
    proc = subprocess.run(
        [ffmpeg, "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "0.3", str(wav_path)],
        capture_output=True,
        check=False,
    )
    assert proc.returncode == 0 and wav_path.is_file()

    dev_mp3 = device_music / "Externo.mp3"
    proc2 = subprocess.run(
        [ffmpeg, "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "0.3", "-q:a", "9", str(dev_mp3)],
        capture_output=True,
        check=False,
    )
    assert proc2.returncode == 0 and dev_mp3.is_file()

    with TestClient(app) as client:
        tiny_png_b64 = (
            "data:image/png;base64,"
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2Z0AAAAASUVORK5CYII="
        )
        tag_resp = client.post(
            "/api/library/metadata/apply",
            json={
                "path": str(wav_path),
                "title": "Aguaje Activado",
                "artist": "Calibre 50",
                "album": "El Buen Ejemplo",
                "year": "2012",
                "cover_base64": tiny_png_b64,
            },
        )
        assert tag_resp.status_code == 200
        tagged = tag_resp.json()["item"]
        assert tagged["has_cover"] is True

        cov_resp = client.get("/api/library/cover", params={"path": str(wav_path)})
        assert cov_resp.status_code == 200
        assert cov_resp.headers["content-type"].startswith("image/")

        all_items = client.get("/api/library/files", params={"scope": "all"}).json()["items"]
        paths = {it["path"] for it in all_items}
        assert str(wav_path.resolve()) in paths
        assert str(dev_mp3.resolve()) in paths

        app_items = client.get("/api/library/files", params={"scope": "app"}).json()["items"]
        app_paths = {it["path"] for it in app_items}
        assert str(wav_path.resolve()) in app_paths
        assert str(dev_mp3.resolve()) not in app_paths


def test_lyrics_adjacent_lrc_and_sidecar_persistence(tmp_path: Path, monkeypatch) -> None:
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    dl_dir = tmp_path / "downloads"
    dl_dir.mkdir()
    monkeypatch.setattr(lib, "get_download_dir", lambda: dl_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])

    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None
    track_path = dl_dir / "Cancion.mp3"
    proc = subprocess.run(
        [ffmpeg, "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "0.3", "-q:a", "9", str(track_path)],
        capture_output=True,
        check=False,
    )
    assert proc.returncode == 0 and track_path.is_file()

    with TestClient(app) as client:
        # Initially empty
        empty = client.get("/api/library/lyrics", params={"path": str(track_path)}).json()
        assert empty["found"] is False

        # Save synced lyrics into sidecar
        saved = client.post(
            "/api/library/lyrics",
            json={"path": str(track_path), "lyrics": "[00:01.00] Hola mundo\n[00:05.50] Segunda linea"},
        )
        assert saved.status_code == 200
        assert saved.json()["found"] is True
        assert saved.json()["synced"] is True
        assert saved.json()["source"] == "saved"

        fetched = client.get("/api/library/lyrics", params={"path": str(track_path)}).json()
        assert fetched["found"] is True and fetched["synced"] is True

        # Adjacent .lrc file takes precedence over sidecar
        track_path.with_suffix(".lrc").write_text("[00:02.00] Local LRC override", encoding="utf-8")
        fetched_local = client.get("/api/library/lyrics", params={"path": str(track_path)}).json()
        assert fetched_local["source"] == "local_lrc"
        assert "Local LRC override" in fetched_local["lyrics"]


def test_windows_updater_exe_priority_portable_zip_and_no_cmd_window(tmp_path: Path, monkeypatch) -> None:
    import types
    import zipfile
    from app import config, platform_utils as pu, updater

    # 1) spawn_detached with hide_window=True must NEVER mix DETACHED_PROCESS + CREATE_NO_WINDOW
    popen_calls: list[dict[str, object]] = []

    class DummyStartupInfo:
        def __init__(self) -> None:
            self.dwFlags = 0
            self.wShowWindow = 0

    fake_subproc = types.SimpleNamespace(
        DEVNULL=pu.subprocess.DEVNULL,
        CREATE_NO_WINDOW=0x08000000,
        CREATE_NEW_PROCESS_GROUP=0x00000200,
        DETACHED_PROCESS=0x00000008,
        STARTF_USESHOWWINDOW=0x00000001,
        SW_HIDE=0,
        STARTUPINFO=DummyStartupInfo,
        Popen=lambda cmd, **kw: popen_calls.append({"cmd": list(cmd), "kwargs": kw}) or object(),
    )
    monkeypatch.setattr(pu.sys, "platform", "win32")
    monkeypatch.setattr(pu, "subprocess", fake_subproc)

    pu.spawn_detached(["powershell.exe", "-File", "test.ps1"], hide_window=True)
    kw = popen_calls[-1]["kwargs"]
    flags = int(kw["creationflags"])  # type: ignore[index]
    assert flags & 0x08000000  # CREATE_NO_WINDOW
    assert not (flags & 0x00000008)  # NOT DETACHED_PROCESS
    si = kw["startupinfo"]  # type: ignore[index]
    assert si.wShowWindow == 0 and (si.dwFlags & 0x00000001)

    # 2) Windows asset selection: Setup .exe for installed/legacy runtime; Portable .zip for portable .exe
    assets = [
        {"name": "Download-Setup-v1.7.3.exe", "browser_download_url": "https://github.com/a/setup.exe"},
        {"name": "Download-Portable-v1.7.3.zip", "browser_download_url": "https://github.com/a/portable.zip"},
        {"name": "Download-Portable-v1.7.3-linux-x86_64.tar.gz", "browser_download_url": "https://github.com/a/linux.tar.gz"},
    ]

    monkeypatch.setattr(config, "IS_FROZEN", False)
    monkeypatch.setattr(config, "IS_MANAGED_WINDOWS_RUNTIME", True)
    monkeypatch.setattr(config.sys, "platform", "win32")
    assert config.can_self_update() is True
    assert config.is_portable_windows_exe() is False

    monkeypatch.setattr(updater, "is_portable_windows_exe", lambda: False)
    picked_legacy = updater._pick_release_asset(assets, platform_name="win32")
    assert picked_legacy is not None and picked_legacy["name"] == "Download-Setup-v1.7.3.exe"

    monkeypatch.setattr(updater, "is_portable_windows_exe", lambda: True)
    picked_portable = updater._pick_release_asset(assets, platform_name="win32")
    assert picked_portable is not None and picked_portable["name"] == "Download-Portable-v1.7.3.zip"

    # 3) Safe zip extraction rejects zip-slip paths
    bad_zip = tmp_path / "bad.zip"
    with zipfile.ZipFile(bad_zip, "w") as zf:
        zf.writestr("../evil.txt", "nope")
    try:
        updater._safe_extract_zip(bad_zip, tmp_path / "out_bad")
        raise AssertionError("Expected ValueError for zip-slip entry")
    except ValueError:
        pass

    # 4) Portable zip updater writes PowerShell script targeting !Download.exe (and cleaning legacy subdirs)
    good_zip = tmp_path / "Download-Portable-v1.7.3.zip"
    with zipfile.ZipFile(good_zip, "w") as zf:
        zf.writestr("!Download/!Download.exe", "mz")
        zf.writestr("!Download/app/config.py", 'APP_VERSION = "1.7.3"\n')

    updates_dir = tmp_path / "updates"
    updates_dir.mkdir()
    app_dir = tmp_path / "app"
    app_dir.mkdir()
    monkeypatch.setattr(updater, "UPDATES_DIR", updates_dir)
    monkeypatch.setattr(updater, "APP_DIR", app_dir)

    spawned: list[list[str]] = []
    monkeypatch.setattr(updater, "spawn_detached", lambda cmd, **kwargs: spawned.append(list(cmd)))

    updater._apply_windows_update(good_zip, good_zip.name)
    ps_script = updates_dir / "apply_update.ps1"
    assert ps_script.is_file()
    ps_text = ps_script.read_text(encoding="utf-8")
    assert "!Download.exe" in ps_text
    assert "_internal" in ps_text
    assert spawned and spawned[0][0] == "powershell.exe" and "-NonInteractive" in spawned[0] and str(ps_script) in spawned[0]

    # 5) Stale yt-dlp zipapp override (<= bundled version) must be discarded, never downgrade bundled yt-dlp
    stale_yt = tmp_path / "stale-yt-dlp.zip"
    with zipfile.ZipFile(stale_yt, "w") as zf:
        zf.writestr("yt_dlp/__init__.py", "")
        zf.writestr("yt_dlp/version.py", '__version__ = "2024.01.01"\n')
    monkeypatch.setattr(updater, "_get_bundled_ytdlp_version", lambda: "2026.11.23")
    assert updater.install_ytdlp_override(stale_yt) is False
    assert not stale_yt.exists()

    newer_yt = tmp_path / "newer-yt-dlp.zip"
    with zipfile.ZipFile(newer_yt, "w") as zf:
        zf.writestr("yt_dlp/__init__.py", "")
        zf.writestr("yt_dlp/version.py", '__version__ = "2099.01.01"\n')
    orig_meta_path = updater.sys.meta_path[:]
    try:
        assert updater.install_ytdlp_override(newer_yt) is True
        assert any(isinstance(f, updater.ZipOverrideFinder) and f.zip_path == newer_yt for f in updater.sys.meta_path)
    finally:
        updater.sys.meta_path[:] = orig_meta_path


def test_v173_player_ui_whats_new_and_clean_release_notes(tmp_path: Path) -> None:
    import json
    import subprocess
    import sys

    assert APP_VERSION == "2.1.0"
    root = Path(__file__).resolve().parent.parent

    html_text = (root / "static" / "index.html").read_text(encoding="utf-8")
    for required_id in (
        'id="nowPlayingSheet"',
        'id="playerNavStrip"',
        'id="playerTabHome"',
        'id="playerTabVideos"',
        'id="videosCinemaGrid"',
        'id="trackActionSheet"',
        'id="whatsNewModal"',
        'id="openWhatsNewBtn"',
        'id="videoFitBtn"',
        'id="viewUsb"',
        'id="sidebarUsbBtn"',
    ):
        assert required_id in html_text, f"Missing {required_id} in index.html"

    app_js = (root / "static" / "app.js").read_text(encoding="utf-8")
    assert "exclaim_download_whats_new_seen_version" in app_js

    notes_path = root / "scripts" / "release_notes.json"
    notes_data = json.loads(notes_path.read_text(encoding="utf-8"))
    expected_versions = ["2.1.0", "2.0.0", "1.8.0", "1.7.3", "1.7.2", "1.7.1", "1.7.0", "1.6.1", "1.6.0", "1.5.0", "1.4.0", "1.3.0", "1.2.0", "1.1.0", "1.0.0"]
    for ver in expected_versions:
        assert ver in notes_data, f"Missing {ver} in release_notes.json"
        assert ver in app_js, f"Missing {ver} in WHATS_NEW_HISTORY"
        for field in ("title", "summary", "body"):
            val = notes_data[ver][field]
            assert val.strip(), f"Empty {field} for {ver}"
            assert "oto music" not in val.lower()
            assert "liquid glass" not in val.lower()

    altstore_text = (root / "altstore-source.json").read_text(encoding="utf-8")
    altstore_json = json.loads(altstore_text)
    assert "oto music" not in altstore_text.lower()
    assert "liquid glass" not in altstore_text.lower()
    assert [v["version"] for v in altstore_json["apps"][0]["versions"]] == ["2.1.0", "2.0.0", "1.8.0", "1.7.3", "1.7.2", "1.7.1", "1.7.0", "1.6.1", "1.6.0", "1.5.0"]

    out_json = tmp_path / "altstore.json"
    out_body = tmp_path / "body.md"
    out_title = tmp_path / "title.txt"
    proc = subprocess.run(
        [
            sys.executable,
            str(root / "scripts" / "generate_altstore_source.py"),
            "--tag",
            "v2.1.0",
            "--size",
            "123456",
            "--existing",
            str(root / "altstore-source.json"),
            "--output",
            str(out_json),
            "--write-body",
            str(out_body),
            "--write-title",
            str(out_title),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    generated = json.loads(out_json.read_text(encoding="utf-8"))
    assert generated["apps"][0]["versions"][0]["version"] == "2.1.0"
    assert "oto music" not in out_json.read_text(encoding="utf-8").lower()
    assert "liquid glass" not in out_json.read_text(encoding="utf-8").lower()
    assert "2.1.0" in out_title.read_text(encoding="utf-8")
    assert "2.1.0" in out_body.read_text(encoding="utf-8")


def test_video_subtitles_srt_to_vtt_and_cinema_drawer_markup(tmp_path: Path, monkeypatch) -> None:
    from app import library_service as lib

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    dl_dir = tmp_path / "downloads"
    dl_dir.mkdir()
    monkeypatch.setattr(lib, "get_download_dir", lambda: dl_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])

    vtt = lib.srt_to_vtt("1\n00:00:01,200 --> 00:00:03,500\nHola mundo\n")
    assert vtt.startswith("WEBVTT")
    assert "00:00:01.200 --> 00:00:03.500" in vtt

    video_path = dl_dir / "clip.mp4"
    video_path.write_bytes(b"0000")
    srt_path = dl_dir / "clip.srt"
    srt_path.write_text("1\n00:00:00,500 --> 00:00:02,000\nSubtitulo de prueba\n", encoding="utf-8")

    with TestClient(app) as client:
        resp = client.get("/api/library/subtitles", params={"path": str(video_path)})
        assert resp.status_code == 200
        payload = resp.json()
        assert payload["found"] is True
        assert payload["source"] == "local_file"
        assert "00:00:00.500 --> 00:00:02.000" in payload["vtt"]

    root = Path(__file__).resolve().parent.parent
    html_text = (root / "static" / "index.html").read_text(encoding="utf-8")
    for token in (
        'id="videoGestureLayer"',
        'id="videoSubtitleOverlay"',
        'id="videoLiveCcBtn"',
        'id="videoUpNextDrawer"',
        "glass-drawer-sheet",
    ):
        assert token in html_text, f"Missing {token} in index.html"


def test_real_embedded_metadata_and_cover_across_formats(tmp_path: Path, monkeypatch) -> None:
    import base64
    import json
    import shutil
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    dl_dir = tmp_path / "downloads"
    dl_dir.mkdir(parents=True)
    monkeypatch.setattr(lib, "get_download_dir", lambda: dl_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])

    ffmpeg = resolve_binary("ffmpeg")
    ffprobe = resolve_binary("ffprobe")
    assert ffmpeg is not None and ffprobe is not None

    cover_jpg = tmp_path / "cover.jpg"
    proc_cov = subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=crimson:s=64x64:d=0.1", "-frames:v", "1", str(cover_jpg)],
        capture_output=True,
        check=False,
    )
    assert proc_cov.returncode == 0 and cover_jpg.is_file()
    cover_b64 = "data:image/jpeg;base64," + base64.b64encode(cover_jpg.read_bytes()).decode("ascii")

    specs = [
        ("track.wav", []),
        ("track.mp3", ["-c:a", "libmp3lame", "-q:a", "6"]),
        ("track.flac", ["-c:a", "flac"]),
        ("track.m4a", ["-c:a", "aac", "-b:a", "128k"]),
        ("track.opus", ["-c:a", "libopus", "-b:a", "96k"]),
    ]

    for fname, codec_args in specs:
        fpath = dl_dir / fname
        proc = subprocess.run(
            [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.4", *codec_args, str(fpath)],
            capture_output=True,
            check=False,
        )
        assert proc.returncode == 0 and fpath.is_file(), f"Failed generating {fname}"

        item = lib.apply_audio_metadata(
            fpath,
            title="Cancion Real",
            artist="Calibre Test",
            album="Album Real",
            year="2025",
            genre="Regional",
            track="2/12",
            cover_base64=cover_b64,
        )
        assert item["title"] == "Cancion Real", fname
        assert item["artist"] == "Calibre Test", fname
        assert item["album"] == "Album Real", fname
        assert item["year"] == "2025", fname
        assert item["genre"] == "Regional", fname
        assert item["track"] == "2/12", fname
        assert item["has_cover"] is True, fname

        # Delete any sidecar covers to prove metadata + cover live inside the file itself
        shutil.rmtree(lib.USER_DATA_DIR / "covers", ignore_errors=True)
        lib._invalidate_caches_for(fpath.resolve())

        probe_proc = subprocess.run(
            [ffprobe, "-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", str(fpath)],
            capture_output=True,
            check=False,
        )
        assert probe_proc.returncode == 0
        probe = json.loads(probe_proc.stdout.decode("utf-8"))
        streams = probe.get("streams") or []
        has_embedded_pic = any(
            (s.get("disposition") or {}).get("attached_pic") == 1 or s.get("codec_type") == "video"
            for s in streams
        )
        assert has_embedded_pic, f"{fname} missing embedded cover stream in ffprobe"

        extracted = lib.extract_embedded_cover(fpath)
        assert extracted is not None and len(extracted[0]) > 64, f"{fname} extract_embedded_cover failed without sidecar"

        # Batch edit (title=None, track=None, cover=None) must preserve embedded cover & existing title/track
        if fpath.suffix.lower() in {".wav", ".opus"}:
            re_item = lib.apply_audio_metadata(fpath, album="Album Editado")
            assert re_item["album"] == "Album Editado", fname
            assert re_item["title"] == "Cancion Real", fname
            assert re_item["track"] == "2/12", fname
            re_cov = lib.extract_embedded_cover(fpath)
            assert re_cov is not None and len(re_cov[0]) > 64, f"{fname} lost cover after text-only edit"


def test_download_options_embed_thumbnail_and_wav_finalize(tmp_path: Path, monkeypatch) -> None:
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary
    from app.media_service import build_download_ydl_opts

    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "PLAYLISTS_FILE", tmp_path / "userdata" / "playlists.json")
    monkeypatch.setattr(lib, "get_download_dir", lambda: tmp_path / "downloads")
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])
    (tmp_path / "downloads").mkdir()

    for fmt in ("mp3", "m4a", "flac", "opus"):
        req = DownloadRequest(
            url="https://www.youtube.com/watch?v=abc123",
            mode="audio",
            audio_format=fmt,
            audio_bitrate=192,
            embed_metadata=True,
        )
        opts = build_download_ydl_opts(req, tmp_path, lambda _: None, lambda _: None)
        assert opts.get("writethumbnail") is True
        pp_keys = [p["key"] for p in opts.get("postprocessors", [])]
        assert "FFmpegMetadata" in pp_keys
        assert "EmbedThumbnail" in pp_keys
        if fmt == "mp3":
            assert opts.get("postprocessor_args", {}).get("metadata") == ["-id3v2_version", "3", "-write_id3v1", "1"]

    wav_req = DownloadRequest(
        url="https://www.youtube.com/watch?v=abc123",
        mode="audio",
        audio_format="wav",
        embed_metadata=True,
    )
    wav_opts = build_download_ydl_opts(wav_req, tmp_path, lambda _: None, lambda _: None)
    assert wav_opts.get("writethumbnail") is True
    assert "EmbedThumbnail" not in [p["key"] for p in wav_opts.get("postprocessors", [])]

    # Test finalize_downloaded_wav_metadata converts .webp thumb and writes ID3v2 + APIC into WAV
    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None
    job_dir = tmp_path / "job"
    job_dir.mkdir()
    wav_file = job_dir / "01 - Pista Descargada.wav"
    thumb_file = job_dir / "01 - Pista Descargada.jpg"
    subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.3", str(wav_file)],
        check=True,
    )
    subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=navy:s=64x64:d=0.1", "-frames:v", "1", str(thumb_file)],
        check=True,
    )

    info_payload = {
        "title": "Pista Descargada",
        "artist": "Artista YT",
        "album": "Disco Demo",
        "upload_date": "20240510",
        "genre": "Latin",
        "track_number": 1,
    }
    lib.finalize_downloaded_wav_metadata(job_dir, [wav_file], info_payload)
    assert not thumb_file.exists()

    # Point get_download_dir to job_dir so is_allowed_media_path allows probing cover directly
    monkeypatch.setattr(lib, "get_download_dir", lambda: job_dir)
    st = wav_file.stat()
    probed = lib._probe_media_tags(wav_file.resolve(), st.st_mtime_ns, st.st_size)
    assert probed["title"] == "Pista Descargada"
    assert probed["artist"] == "Artista YT"
    assert probed["album"] == "Disco Demo"
    assert probed["year"] == "2024"
    assert probed["track"] == "1"
    assert probed["has_cover"] is True
    cov = lib.extract_embedded_cover(wav_file)
    assert cov is not None and len(cov[0]) > 64


def test_generate_altstore_source_includes_sidestore_fields() -> None:
    from scripts.generate_altstore_source import build_altstore_source

    manifest = build_altstore_source(
        version="v2.0.0",
        ipa_size=25_000_000,
        release_notes="SideStore update test",
        release_date="2026-12-01T12:00:00Z",
    )

    assert manifest["identifier"] == "com.juancorporation.exclaimdownload.source"
    assert manifest["sourceURL"].endswith("/releases/latest/download/altstore-source.json")

    app_entry = manifest["apps"][0]
    assert app_entry["version"] == "2.0.0"
    assert app_entry["size"] == 25_000_000
    assert app_entry["versionDate"] == "2026-12-01T12:00:00Z"
    assert app_entry["versionDescription"] == "SideStore update test"
    assert app_entry["downloadURL"] == app_entry["versions"][0]["downloadURL"]
    assert app_entry["downloadURL"].endswith("/releases/download/v2.0.0/Download-v2.0.0-ios.ipa")


def _make_fake_usb_drive(usb_root: Path) -> dict[str, object]:
    usb_root.mkdir(parents=True, exist_ok=True)
    return {
        "id": str(usb_root.resolve()).lower(),
        "root_path": str(usb_root.resolve()),
        "label": "MI_USB",
        "display_name": "MI_USB (U:)",
        "filesystem": "FAT32",
        "total_bytes": 16 * 1024 * 1024 * 1024,
        "free_bytes": 12 * 1024 * 1024 * 1024,
        "used_bytes": 4 * 1024 * 1024 * 1024,
        "used_percent": 25.0,
        "writable": True,
        "device": "U:",
    }


def _generate_test_audio(path: Path, codec_args: list[str] | None = None) -> None:
    import subprocess
    from app.config import resolve_binary

    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None
    path.parent.mkdir(parents=True, exist_ok=True)
    proc = subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.35", *(codec_args or []), str(path)],
        capture_output=True,
        check=False,
    )
    assert proc.returncode == 0 and path.is_file(), proc.stderr


def test_usb_security_and_non_desktop_guard(tmp_path: Path, monkeypatch) -> None:
    from app import main as main_mod
    from app import usb_service

    usb_root = tmp_path / "usb_drive"
    outside_dir = tmp_path / "pc_system"
    outside_dir.mkdir()
    outside_secret = outside_dir / "secret.mp3"
    outside_secret.write_bytes(b"secret")

    fake_drive = _make_fake_usb_drive(usb_root)
    monkeypatch.setattr(usb_service, "list_usb_drives", lambda: [fake_drive])

    with TestClient(app) as client:
        # Non-desktop mode must deny all USB routes and USB downloads
        monkeypatch.setattr(main_mod, "is_desktop_mode", lambda: False)
        assert client.get("/api/usb/drives").status_code == 403
        dl_resp = client.post(
            "/api/downloads",
            json={"url": "https://example.com/song", "mode": "audio", "usb_drive_root": str(usb_root)},
        )
        assert dl_resp.status_code == 403

        # Desktop mode: allow inside USB, reject path traversal and USB root modification
        monkeypatch.setattr(main_mod, "is_desktop_mode", lambda: True)
        assert client.get("/api/usb/browse", params={"root": str(usb_root), "path": "../pc_system"}).status_code == 403
        assert client.post(
            "/api/usb/delete",
            json={"root": str(usb_root), "paths": [str(outside_secret)]},
        ).status_code == 403
        assert client.post(
            "/api/usb/delete",
            json={"root": str(usb_root), "paths": [str(usb_root)]},
        ).status_code == 403
        assert client.post(
            "/api/usb/rename",
            json={"root": str(usb_root), "path": str(usb_root), "new_name": "hacked"},
        ).status_code == 403
        assert client.post(
            "/api/usb/rename",
            json={"root": str(usb_root), "path": str(outside_secret), "new_name": "pwn.mp3"},
        ).status_code == 403


def test_usb_crud_organize_and_copy_from_library(tmp_path: Path, monkeypatch) -> None:
    from app import library_service as lib
    from app import main as main_mod
    from app import usb_service

    usb_root = tmp_path / "usb_drive"
    lib_dir = tmp_path / "pc_library"
    lib_dir.mkdir()
    fake_drive = _make_fake_usb_drive(usb_root)

    monkeypatch.setattr(main_mod, "is_desktop_mode", lambda: True)
    monkeypatch.setattr(main_mod, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setattr(usb_service, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "get_download_dir", lambda: lib_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])

    _generate_test_audio(usb_root / "Cumbia 🔥 Song.mp3", ["-c:a", "libmp3lame", "-q:a", "6"])
    _generate_test_audio(lib_dir / "Mi Cancion Local.mp3", ["-c:a", "libmp3lame", "-q:a", "6"])

    with TestClient(app) as client:
        drives_resp = client.get("/api/usb/drives")
        assert drives_resp.status_code == 200
        assert len(drives_resp.json()["drives"]) == 1

        # Create folder
        mk_resp = client.post(
            "/api/usb/mkdir",
            json={"root": str(usb_root), "parent_rel": "", "name": "Musica Fiesta 🎉", "car_safe": True},
        )
        assert mk_resp.status_code == 200
        folder_rel = mk_resp.json()["folder"]["rel_path"]
        assert folder_rel == "Musica Fiesta"

        # Rename file omitting extension must preserve .mp3
        ren_file = client.post(
            "/api/usb/rename",
            json={
                "root": str(usb_root),
                "path": str(usb_root / "Cumbia 🔥 Song.mp3"),
                "new_name": "Cumbia Buena 🎶",
                "car_safe": True,
            },
        )
        assert ren_file.status_code == 200
        renamed_path = ren_file.json()["path"]
        assert renamed_path.endswith("Cumbia Buena.mp3")

        # Move file into subfolder
        mv_resp = client.post(
            "/api/usb/move",
            json={"root": str(usb_root), "paths": [renamed_path], "dest_rel": folder_rel},
        )
        assert mv_resp.status_code == 200 and mv_resp.json()["moved_count"] == 1

        # Copy track from PC library into USB folder with numbering + car_safe
        cp_resp = client.post(
            "/api/usb/copy-from-library",
            json={
                "root": str(usb_root),
                "dest_rel": folder_rel,
                "source_paths": [str(lib_dir / "Mi Cancion Local.mp3")],
                "car_safe": True,
                "renumber": True,
            },
        )
        assert cp_resp.status_code == 200 and cp_resp.json()["copied_count"] == 1

        # Renumber folder
        org_resp = client.post(
            "/api/usb/organize",
            json={"root": str(usb_root), "target_rel": folder_rel, "strategy": "renumber", "car_safe": True},
        )
        assert org_resp.status_code == 200 and org_resp.json()["affected"] == 2

        browse_resp = client.get("/api/usb/browse", params={"root": str(usb_root), "path": folder_rel})
        assert browse_resp.status_code == 200
        filenames = [f["filename"] for f in browse_resp.json()["files"]]
        assert filenames[0].startswith("01 - ") and filenames[1].startswith("02 - ")

        # Embed artist metadata on one track then group by_artist
        first_track = browse_resp.json()["files"][0]["path"]
        client.post(
            "/api/usb/metadata/apply",
            json={"root": str(usb_root), "path": first_track, "artist": "Los Ángeles Azules", "album": "Éxitos"},
        )
        org_artist = client.post(
            "/api/usb/organize",
            json={"root": str(usb_root), "target_rel": folder_rel, "strategy": "by_artist", "car_safe": True},
        )
        assert org_artist.status_code == 200 and org_artist.json()["affected"] == 2
        assert (usb_root / folder_rel / "Los Angeles Azules").is_dir()

        # Rename folder & delete folder
        ren_fld = client.post(
            "/api/usb/rename",
            json={"root": str(usb_root), "path": str(usb_root / folder_rel), "new_name": "Fiesta 2026"},
        )
        assert ren_fld.status_code == 200
        fiesta_path = ren_fld.json()["path"]

        del_resp = client.post("/api/usb/delete", json={"root": str(usb_root), "paths": [fiesta_path]})
        assert del_resp.status_code == 200 and del_resp.json()["deleted_count"] == 1
        assert not (usb_root / "Fiesta 2026").exists()


def test_usb_real_embedded_metadata_and_cover(tmp_path: Path, monkeypatch) -> None:
    import base64
    import json
    import shutil
    import subprocess
    from app import library_service as lib
    from app import main as main_mod
    from app import usb_service
    from app.config import resolve_binary

    usb_root = tmp_path / "usb_drive"
    fake_drive = _make_fake_usb_drive(usb_root)

    monkeypatch.setattr(main_mod, "is_desktop_mode", lambda: True)
    monkeypatch.setattr(main_mod, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setattr(usb_service, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "get_download_dir", lambda: tmp_path / "pc_dl")
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])

    ffmpeg = resolve_binary("ffmpeg")
    ffprobe = resolve_binary("ffprobe")
    assert ffmpeg is not None and ffprobe is not None

    cover_png = tmp_path / "cov.png"
    subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=teal:s=64x64:d=0.1", "-frames:v", "1", str(cover_png)],
        check=True,
    )
    cover_b64 = "data:image/png;base64," + base64.b64encode(cover_png.read_bytes()).decode("ascii")

    specs = [
        ("usb_track.mp3", ["-c:a", "libmp3lame", "-q:a", "6"]),
        ("usb_track.flac", ["-c:a", "flac"]),
        ("usb_track.wav", []),
    ]

    with TestClient(app) as client:
        for fname, codec_args in specs:
            fpath = usb_root / fname
            _generate_test_audio(fpath, codec_args)

            resp = client.post(
                "/api/usb/metadata/apply",
                json={
                    "root": str(usb_root),
                    "path": str(fpath),
                    "title": "USB Real Title",
                    "artist": "USB Artist",
                    "album": "USB Album",
                    "year": "2026",
                    "genre": "Pop",
                    "track": "3/10",
                    "cover_base64": cover_b64,
                },
            )
            assert resp.status_code == 200, resp.text
            item = resp.json()["item"]
            assert item["has_cover"] is True
            assert item["title"] == "USB Real Title"
            assert item["artist"] == "USB Artist"

            # Verify zero PC sidecar covers exist and cover/tags live inside USB binary itself
            assert not (tmp_path / "userdata" / "covers").exists()
            lib._invalidate_caches_for(fpath.resolve())

            cov_resp = client.get("/api/usb/cover", params={"root": str(usb_root), "path": str(fpath)})
            assert cov_resp.status_code == 200 and len(cov_resp.content) > 64

            embedded = lib.extract_embedded_cover_only(fpath.resolve())
            assert embedded is not None and len(embedded[0]) > 64

            probe_proc = subprocess.run(
                [ffprobe, "-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", str(fpath)],
                capture_output=True,
                check=False,
            )
            assert probe_proc.returncode == 0
            probe_data = json.loads(probe_proc.stdout.decode("utf-8"))
            tags = {str(k).lower(): str(v) for k, v in (probe_data.get("format") or {}).get("tags", {}).items()}
            assert tags.get("title") == "USB Real Title"
            assert tags.get("artist") == "USB Artist"
            assert tags.get("album") == "USB Album"
            shutil.rmtree(tmp_path / "userdata", ignore_errors=True)


def test_usb_direct_download_writes_only_to_usb(tmp_path: Path, monkeypatch) -> None:
    import subprocess
    import time
    from app import jobs as jobs_mod
    from app import library_service as lib
    from app import main as main_mod
    from app import usb_service
    from app.config import resolve_binary

    usb_root = tmp_path / "usb_drive"
    pc_dl_dir = tmp_path / "pc_downloads"
    pc_dl_dir.mkdir()
    internal_dl_dir = tmp_path / "internal_tmp_downloads"
    internal_dl_dir.mkdir()
    fake_drive = _make_fake_usb_drive(usb_root)
    (usb_root / "Musica").mkdir()

    monkeypatch.setattr(main_mod, "is_desktop_mode", lambda: True)
    monkeypatch.setattr(jobs_mod, "is_desktop_mode", lambda: True)
    monkeypatch.setattr(jobs_mod, "DOWNLOADS_DIR", internal_dl_dir)
    monkeypatch.setattr(jobs_mod, "get_download_dir", lambda: pc_dl_dir)
    monkeypatch.setattr(lib, "get_download_dir", lambda: pc_dl_dir)
    monkeypatch.setattr(usb_service, "list_usb_drives", lambda: [fake_drive])

    ffmpeg = resolve_binary("ffmpeg")
    assert ffmpeg is not None

    class FakeUsbYoutubeDL:
        def __init__(self, opts: dict) -> None:
            self.opts = opts

        def __enter__(self):
            return self

        def __exit__(self, exc_type, exc, tb) -> bool:
            return False

        def extract_info(self, url: str, download: bool = True):
            outtmpl = Path(str(self.opts["outtmpl"]))
            job_dir = outtmpl.parent
            # Verify temp build happens inside USB hidden temp dir, NEVER PC downloads
            assert str(usb_root.resolve()) in str(job_dir.resolve())
            assert str(pc_dl_dir.resolve()) not in str(job_dir.resolve())

            mp3_path = job_dir / "Mi Canción Épica 🔥.mp3"
            thumb_path = job_dir / "Mi Canción Épica 🔥.png"
            _generate_test_audio(mp3_path, ["-c:a", "libmp3lame", "-q:a", "6"])
            subprocess.run(
                [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=0.1", "-frames:v", "1", str(thumb_path)],
                check=True,
            )
            return {
                "title": "Mi Canción Épica 🔥",
                "artist": "Artista Prueba",
                "album": "Disco USB",
                "upload_date": "20260715",
            }

    monkeypatch.setattr(jobs_mod, "YoutubeDL", FakeUsbYoutubeDL)

    with TestClient(app) as client:
        create_resp = client.post(
            "/api/downloads",
            json={
                "url": "https://www.youtube.com/watch?v=usb_demo_1",
                "mode": "audio",
                "audio_format": "mp3",
                "audio_bitrate": 320,
                "embed_metadata": True,
                "usb_drive_root": str(usb_root),
                "usb_target_rel": "Musica",
                "usb_car_safe": True,
                "usb_numbering": True,
            },
        )
        assert create_resp.status_code == 200, create_resp.text
        job_id = create_resp.json()["job_id"]

        final_job = None
        for _ in range(80):
            st_resp = client.get(f"/api/downloads/{job_id}")
            assert st_resp.status_code == 200
            final_job = st_resp.json()
            if final_job["status"] in {"completed", "error", "cancelled"}:
                break
            time.sleep(0.05)

        assert final_job is not None and final_job["status"] == "completed", final_job
        saved_files = list((usb_root / "Musica").glob("*.mp3"))
        assert len(saved_files) == 1
        final_mp3 = saved_files[0]
        assert final_mp3.name.startswith("01 - Mi Cancion Epica")
        assert not (usb_root / usb_service.USB_TMP_DIRNAME).exists()

        # Verify ZERO files were written to PC download folders
        assert list(pc_dl_dir.iterdir()) == []
        assert list(internal_dl_dir.iterdir()) == []

        # Verify real embedded tags + cover exist inside final USB MP3
        probed = lib.probe_media_tags_direct(final_mp3)
        assert probed["title"] == "Mi Canción Épica 🔥"
        assert probed["artist"] == "Artista Prueba"
        assert probed["album"] == "Disco USB"
        assert probed["year"] == "2026"
        assert probed["has_cover"] is True
        cov = lib.extract_embedded_cover_only(final_mp3.resolve())
        assert cov is not None and len(cov[0]) > 64


def test_mutagen_fast_probe_and_real_embedded_metadata(tmp_path: Path, monkeypatch) -> None:
    import json
    import subprocess
    from app import library_service as lib
    from app.config import resolve_binary

    ffmpeg = resolve_binary("ffmpeg")
    ffprobe = resolve_binary("ffprobe")
    assert ffmpeg is not None and ffprobe is not None

    cover_jpg = tmp_path / "fast_cover.jpg"
    subprocess.run(
        [ffmpeg, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=purple:s=64x64:d=0.1", "-frames:v", "1", str(cover_jpg)],
        check=True,
    )
    cover_bytes = cover_jpg.read_bytes()

    work_dir = tmp_path / "fast_tracks"
    work_dir.mkdir()
    specs = [
        ("fast.mp3", ["-c:a", "libmp3lame", "-q:a", "6"]),
        ("fast.m4a", ["-c:a", "aac", "-b:a", "128k"]),
        ("fast.flac", ["-c:a", "flac"]),
        ("fast.opus", ["-c:a", "libopus", "-b:a", "96k"]),
        ("fast.wav", []),
    ]
    paths: list[Path] = []
    for fname, args in specs:
        fpath = work_dir / fname
        _generate_test_audio(fpath, args)
        paths.append(fpath)

    # Disable ffmpeg/ffprobe resolution to prove in-memory mutagen/WAV engine needs zero subprocesses
    monkeypatch.setattr(lib, "USER_DATA_DIR", tmp_path / "userdata")
    monkeypatch.setattr(lib, "IMPORTED_MEDIA_DIR", tmp_path / "userdata" / "imported_media")
    monkeypatch.setattr(lib, "LIBRARY_REGISTRY_FILE", tmp_path / "userdata" / "library_registry.json")
    monkeypatch.setattr(lib, "get_download_dir", lambda: work_dir)
    monkeypatch.setattr(lib, "get_device_media_dirs", lambda: [])
    monkeypatch.setattr(lib, "resolve_binary", lambda _name: None)

    for fpath in paths:
        item = lib.apply_audio_metadata(
            fpath,
            title="Turbo Tag",
            artist="Mutagen Artist",
            album="Fast Album",
            year="2026",
            genre="Electronic",
            track="4/10",
            cover_base64="data:image/jpeg;base64," + __import__("base64").b64encode(cover_bytes).decode("ascii"),
        )
        assert item["title"] == "Turbo Tag", fpath.name
        assert item["artist"] == "Mutagen Artist", fpath.name
        assert item["album"] == "Fast Album", fpath.name
        assert item["year"] == "2026", fpath.name
        assert item["genre"] == "Electronic", fpath.name
        assert item["track"] == "4/10", fpath.name
        assert item["has_cover"] is True, fpath.name
        cov = lib.extract_embedded_cover_only(fpath.resolve())
        assert cov is not None and len(cov[0]) > 64, fpath.name

    # Re-verify externally with real ffprobe so every external player sees all embedded tags & pictures
    for fpath in paths:
        probe_proc = subprocess.run(
            [ffprobe, "-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", str(fpath)],
            capture_output=True,
            check=False,
        )
        assert probe_proc.returncode == 0
        probe = json.loads(probe_proc.stdout.decode("utf-8"))
        tags: dict[str, str] = {}
        for s in probe.get("streams") or []:
            if s.get("codec_type") == "audio":
                for k, v in (s.get("tags") or {}).items():
                    tags[str(k).lower()] = str(v)
        for k, v in (probe.get("format") or {}).get("tags", {}).items():
            tags[str(k).lower()] = str(v)
        assert tags.get("title") == "Turbo Tag", fpath.name
        assert tags.get("artist") == "Mutagen Artist", fpath.name
        assert tags.get("album") == "Fast Album", fpath.name
        if fpath.suffix.lower() != ".wav":
            has_pic = any(
                (s.get("disposition") or {}).get("attached_pic") == 1 or s.get("codec_type") == "video"
                for s in (probe.get("streams") or [])
            )
            assert has_pic, f"Missing embedded pic stream for {fpath.name}"


def test_ytmusic_resolver_matching_and_guards() -> None:
    from app.ytmusic_service import (
        extract_youtube_video_id,
        normalize_match_text,
        parse_clock_duration,
        score_ytm_candidate,
    )

    assert extract_youtube_video_id("https://music.youtube.com/watch?v=kJQP7kiw5Fk&list=PL1") == "kJQP7kiw5Fk"
    assert extract_youtube_video_id("https://youtu.be/fJ9rUzIMcZQ?t=30") == "fJ9rUzIMcZQ"
    assert extract_youtube_video_id("https://www.youtube.com/shorts/FXovf5dsRTw") == "FXovf5dsRTw"
    assert extract_youtube_video_id("https://vimeo.com/123456") is None
    assert parse_clock_duration("3:48") == 228
    assert parse_clock_duration("1:02:03") == 3723
    assert normalize_match_text("Canción (Official Music Video) [4K]") == "cancion"

    assert (
        score_ytm_candidate(
            "Despacito (Official Video)",
            "Luis Fonsi & Daddy Yankee",
            281,
            "Despacito",
            "Luis Fonsi & Daddy Yankee",
            228,
        )
        is not None
    )
    assert (
        score_ytm_candidate(
            "Despacito",
            "Luis Fonsi",
            228,
            "Despacito (Karaoke Version)",
            "Luis Fonsi",
            228,
        )
        is None
    )


def test_cookies_settings_upload_clear_and_error_detection(tmp_path: Path, monkeypatch) -> None:
    import pytest
    from app import config as cfg

    monkeypatch.setattr(cfg, "USER_DATA_DIR", tmp_path)
    monkeypatch.setattr(cfg, "SETTINGS_FILE", tmp_path / "settings.json")

    assert cfg.normalize_cookie_browser(" Firefox ") == "firefox"
    assert cfg.normalize_cookie_browser("") == ""
    with pytest.raises(ValueError):
        cfg.normalize_cookie_browser("unsupported")

    assert cfg.is_cookie_extraction_error("ERROR: Could not copy Chrome cookie database.")
    assert cfg.is_cookie_extraction_error("Failed to decrypt with DPAPI")
    assert not cfg.is_cookie_extraction_error("ERROR: Video unavailable")

    from fastapi.testclient import TestClient
    from app.main import app

    client = TestClient(app)
    resp = client.post("/api/settings", json={"cookies_browser": "firefox", "prefer_ytmusic_audio": False})
    assert resp.status_code == 200
    body = resp.json()
    assert body["settings"]["cookies_browser"] == "firefox"
    assert body["settings"]["prefer_ytmusic_audio"] is False
    assert body["cookies_status"]["source"] == "browser"

    up = client.post(
        "/api/settings/cookies/upload",
        json={"content": "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tTEST\t1\n"},
    )
    assert up.status_code == 200
    assert up.json()["cookies_status"]["source"] == "file"
    assert (tmp_path / "cookies.txt").is_file()

    clr = client.post("/api/settings/cookies/clear", json={"clear_browser": True})
    assert clr.status_code == 200
    assert clr.json()["cookies_status"]["active"] is False
    assert not (tmp_path / "cookies.txt").is_file()


def test_usb_shuffle_derangement_moves_every_track(tmp_path: Path, monkeypatch) -> None:
    from fastapi.testclient import TestClient
    from app import usb_service as usb
    from app.main import app

    for n in (2, 3, 5, 25, 100):
        for _ in range(50):
            perm = usb.sattolo_derangement_indices(n)
            assert len(perm) == n
            assert set(perm) == set(range(n))
            assert all(pos != orig for pos, orig in enumerate(perm))

    usb_root = tmp_path / "usb"
    names = [
        "01 - Alpha.mp3",
        "02 - Beta.mp3",
        "03 - Gamma.mp3",
        "04 - Delta.mp3",
        "05 - Epsilon.mp3",
        "06 - Zeta.mp3",
    ]
    usb_root.mkdir(parents=True, exist_ok=True)
    for name in names:
        (usb_root / name).write_bytes(b"AUDIO")

    fake_drive = _make_fake_usb_drive(usb_root)
    monkeypatch.setattr(usb, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setenv("DOWNLOAD_DESKTOP", "1")

    client = TestClient(app)
    resp = client.post(
        "/api/usb/organize",
        json={
            "root": str(usb_root),
            "target_rel": "",
            "strategy": "shuffle_derangement",
            "car_safe": True,
        },
    )
    assert resp.status_code == 200
    data = resp.json()
    assert data["affected"] == 6
    assert data["fixed_points"] == 0
    assert data["algorithm"] == "sattolo_derangement"

    after = sorted(p.name for p in usb_root.iterdir() if p.is_file() and p.suffix.lower() == ".mp3")
    assert len(after) == len(names)
    for idx, (orig, cur) in enumerate(zip(names, after)):
        assert usb.strip_track_number_prefix(Path(orig).stem) != usb.strip_track_number_prefix(Path(cur).stem), (
            f"Track stayed at slot {idx}: {cur}"
        )


def test_usb_and_library_batch_audio_convert_preserves_tags(tmp_path: Path, monkeypatch) -> None:
    import base64
    import json
    import subprocess
    import time
    from fastapi.testclient import TestClient
    from app import config as cfg
    from app import library_service as lib
    from app import usb_service as usb
    from app.main import app

    ffmpeg = cfg.resolve_binary("ffmpeg")
    ffprobe = cfg.resolve_binary("ffprobe")
    if not ffmpeg or not ffprobe:
        return

    assert usb.natural_track_sort_key(Path("2 - B.mp3")) < usb.natural_track_sort_key(Path("10 - J.mp3"))

    usb_root = tmp_path / "usb"
    usb_root.mkdir(parents=True, exist_ok=True)
    src = usb_root / "01 - Track Test.m4a"
    subprocess.run(
        [ffmpeg, "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:a", "aac", "-b:a", "128k", str(src)],
        check=True,
        capture_output=True,
    )
    png_bytes = bytes([
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
        0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00,
        0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
        0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ])
    lib._apply_audio_metadata_core(
        src,
        title="Conv Title",
        artist="Conv Artist",
        album="Conv Album",
        cover_base64=base64.b64encode(png_bytes).decode("ascii"),
        allow_sidecar_fallback=False,
        source="usb",
    )

    fake_drive = _make_fake_usb_drive(usb_root)
    monkeypatch.setattr(usb, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setenv("DOWNLOAD_DESKTOP", "1")

    client = TestClient(app)
    resp = client.post(
        "/api/usb/convert",
        json={
            "scope": "usb",
            "root": str(usb_root),
            "target_rel": "",
            "target_format": "mp3",
            "bitrate": 192,
            "delete_originals": True,
            "car_safe": True,
        },
    )
    assert resp.status_code == 200
    job_id = resp.json()["job_id"]

    job = resp.json()
    for _ in range(80):
        time.sleep(0.1)
        poll = client.get(f"/api/downloads/{job_id}")
        assert poll.status_code == 200
        job = poll.json()
        if job["status"] in {"completed", "error", "cancelled"}:
            break

    assert job["status"] == "completed", job
    assert not src.exists(), "Original .m4a should be deleted"
    out_mp3 = usb_root / "01 - Track Test.mp3"
    assert out_mp3.is_file()

    probe_proc = subprocess.run(
        [ffprobe, "-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", str(out_mp3)],
        capture_output=True,
        check=True,
    )
    probe = json.loads(probe_proc.stdout.decode("utf-8"))
    fmt_tags = {k.lower(): str(v) for k, v in (probe.get("format") or {}).get("tags", {}).items()}
    assert fmt_tags.get("title") == "Conv Title"
    assert fmt_tags.get("artist") == "Conv Artist"
    assert fmt_tags.get("album") == "Conv Album"
    assert any(
        (s.get("disposition") or {}).get("attached_pic") == 1 or s.get("codec_type") == "video"
        for s in (probe.get("streams") or [])
    )


def test_usb_ytmusic_scan_and_replace_security(tmp_path: Path, monkeypatch) -> None:
    import struct
    import time
    import zlib
    import shutil
    import subprocess
    from app import main as app_main
    from app import usb_service, ytmusic_service
    from app.library_service import _apply_audio_metadata_core

    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        from app.config import resolve_binary
        ffmpeg = str(resolve_binary("ffmpeg") or "")
    if not ffmpeg:
        pytest.skip("ffmpeg no disponible")

    def _make_png(w: int, h: int) -> bytes:
        def _chunk(ctype: bytes, data: bytes) -> bytes:
            return struct.pack(">I", len(data)) + ctype + data + struct.pack(">I", zlib.crc32(ctype + data) & 0xFFFFFFFF)
        raw_row = b"\x00" + b"\x20\x60\xc0" * w
        ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
        return b"\x89PNG\r\n\x1a\n" + _chunk(b"IHDR", ihdr) + _chunk(b"IDAT", zlib.compress(raw_row * h)) + _chunk(b"IEND", b"")

    usb_root = tmp_path / "usb_ytm"
    usb_root.mkdir()
    outside = tmp_path / "outside.mp3"
    outside.write_bytes(b"0000")

    vid_mp3 = usb_root / "04 - Luis Fonsi - Despacito (Video Oficial).mp3"
    ok_mp3 = usb_root / "05 - Clean Song.mp3"
    for p, dur in ((vid_mp3, "10"), (ok_mp3, "2")):
        subprocess.run(
            [ffmpeg, "-y", "-f", "lavfi", "-i", f"sine=frequency=440:duration={dur}", "-c:a", "libmp3lame", "-b:a", "128k", str(p)],
            check=True,
            capture_output=True,
        )

    import base64
    _apply_audio_metadata_core(
        vid_mp3,
        title="Despacito (Video Oficial)",
        artist="LuisFonsiVEVO",
        cover_base64="data:image/png;base64," + base64.b64encode(_make_png(320, 180)).decode("ascii"),
        allow_sidecar_fallback=False,
        source="usb",
    )
    _apply_audio_metadata_core(
        ok_mp3,
        title="Clean Song",
        artist="Studio Artist",
        cover_base64="data:image/png;base64," + base64.b64encode(_make_png(120, 120)).decode("ascii"),
        allow_sidecar_fallback=False,
        source="usb",
    )

    fake_drive = {
        "id": "fake_usb_ytm",
        "root_path": str(usb_root.resolve()),
        "label": "USB",
        "display_name": "USB",
        "filesystem": "FAT32",
        "total_bytes": 1_000_000_000,
        "free_bytes": 900_000_000,
        "used_bytes": 100_000_000,
        "used_percent": 10.0,
        "writable": True,
        "device": "",
    }
    monkeypatch.setattr(usb_service, "list_usb_drives", lambda: [fake_drive])
    monkeypatch.setattr(app_main, "is_desktop_mode", lambda: True)

    def _fake_search(title: str, artist: str = "", duration_secs: int | None = None):
        if "despacito" in title.lower():
            return ytmusic_service.YtmSearchCandidate(
                video_id="FXovf5dsRTw",
                url="https://music.youtube.com/watch?v=FXovf5dsRTw",
                title="Despacito",
                artist="Luis Fonsi",
                album="VIDA",
                duration=2,
                square_thumbnail=None,
                score=0.95,
            )
        return ytmusic_service.YtmSearchCandidate(
            video_id="BSTsnWoslP4",
            url="https://music.youtube.com/watch?v=BSTsnWoslP4",
            title="Clean Song",
            artist="Studio Artist",
            album="Studio Album",
            duration=2,
            square_thumbnail=None,
            score=0.97,
        )

    monkeypatch.setattr(ytmusic_service, "search_official_audio_by_metadata", _fake_search)

    assert ytmusic_service.probe_image_dimensions(_make_png(320, 180)) == (320, 180)
    assert ytmusic_service.extract_track_number_prefix("04 - Despacito") == "04 - "

    client = TestClient(app)
    resp = client.post(
        "/api/usb/ytmusic-scan",
        json={"root": str(usb_root), "target_rel": "", "include_subfolders": False},
    )
    assert resp.status_code == 200, resp.text
    scan_id = resp.json()["scan_id"]

    snap = resp.json()
    for _ in range(50):
        time.sleep(0.05)
        poll = client.get(f"/api/usb/ytmusic-scan/{scan_id}")
        assert poll.status_code == 200
        snap = poll.json()
        if snap["status"] in {"completed", "cancelled", "error"}:
            break

    assert snap["status"] == "completed", snap
    assert snap["detected_count"] == 1
    assert snap["official_count"] == 1
    by_name = {it["filename"]: it for it in snap["items"]}
    vid_item = by_name[vid_mp3.name]
    ok_item = by_name[ok_mp3.name]
    assert vid_item["status"] == "video_detected"
    assert vid_item["confidence"] == "high"
    assert vid_item["match_video_id"] == "FXovf5dsRTw"
    assert vid_item["cover_width"] == 320 and vid_item["cover_height"] == 180
    assert ok_item["status"] == "already_official"

    # Security: reject path outside USB root
    bad = client.post(
        "/api/usb/ytmusic-replace",
        json={
            "root": str(usb_root),
            "items": [{"path": str(outside), "ytm_url": "https://music.youtube.com/watch?v=FXovf5dsRTw"}],
        },
    )
    assert bad.status_code in (400, 403), bad.text









