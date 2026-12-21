"""Pydantic v2 request and response schemas for !Download."""

from __future__ import annotations

from typing import Literal

from pydantic import BaseModel, Field


class AnalyzeRequest(BaseModel):
    url: str = Field(..., min_length=1, max_length=2048)
    playlist_mode: Literal["auto", "playlist", "single"] = "auto"


class VideoOption(BaseModel):
    id: str
    height: int | None
    width: int | None = None
    label: str
    quality_tag: str
    fps: int | None = None
    vcodec: str | None = None
    dynamic_range: str | None = None
    tbr: int | None = None
    filesize_approx: int | None = None
    has_audio: bool = False


class AudioFormatOption(BaseModel):
    format: str
    label: str
    description: str
    lossless: bool = False


class AudioBitrateOption(BaseModel):
    bitrate: int
    label: str
    estimated_bytes: int | None = None


class PlaylistEntryInfo(BaseModel):
    index: int
    id: str | None = None
    title: str
    duration: int | None = None
    duration_text: str | None = None
    uploader: str | None = None
    thumbnail: str | None = None
    url: str | None = None


class MediaInfoResponse(BaseModel):
    url: str
    title: str
    uploader: str | None = None
    duration: int | None = None
    duration_text: str | None = None
    upload_date: str | None = None
    like_count: int | None = None
    description: str | None = None
    webpage_url: str | None = None
    thumbnail: str | None = None
    platform: str
    view_count: int | None = None
    video_options: list[VideoOption]
    video_containers: list[dict[str, str]]
    audio_formats: list[AudioFormatOption]
    audio_bitrates: list[AudioBitrateOption]
    source_audio_abr: int | None = None
    source_audio_codec: str | None = None
    subtitle_languages: list[str] = Field(default_factory=list)
    is_live: bool = False
    is_playlist: bool = False
    playlist_title: str | None = None
    playlist_count: int = 0
    playlist_entries: list[PlaylistEntryInfo] = Field(default_factory=list)
    can_toggle_playlist: bool = False


class DownloadRequest(BaseModel):
    url: str = Field(..., min_length=1, max_length=2048)
    mode: Literal["video", "audio"]
    height: int | None = Field(default=None, ge=1, le=16384)
    container: Literal["mp4", "mkv", "webm"] = "mp4"
    audio_format: Literal["mp3", "m4a", "opus", "flac", "wav"] = "mp3"
    audio_bitrate: Literal[96, 128, 192, 256, 320] = 192
    embed_metadata: bool = True
    title_hint: str | None = Field(default=None, max_length=300)
    is_playlist: bool = False
    playlist_items: list[int] | None = Field(default=None, max_length=1000)
    playlist_urls: list[dict[str, object]] | None = Field(default=None, max_length=1000)
    usb_drive_root: str | None = Field(default=None, max_length=512)
    usb_target_rel: str | None = Field(default=None, max_length=512)
    usb_car_safe: bool = False
    usb_numbering: bool = False
    usb_create_playlist_folder: bool = True
    prefer_ytmusic_audio: bool = True


class JobStatusResponse(BaseModel):
    job_id: str
    status: Literal["queued", "downloading", "processing", "completed", "error", "cancelled"]
    stage: str
    percent: float = 0.0
    speed: float | None = None
    eta: int | None = None
    downloaded_bytes: int | None = None
    total_bytes: int | None = None
    filename: str | None = None
    filesize: int | None = None
    saved_path: str | None = None
    title: str | None = None
    mode: str
    quality_label: str
    error: str | None = None
    created_at: float
    is_playlist: bool = False
    completed_items: int = 0
    total_items: int = 0


class SettingsUpdateRequest(BaseModel):
    download_dir: str | None = Field(default=None, max_length=512)
    theme: Literal["dark", "light", "amoled", "system"] | None = None
    cookies_browser: str | None = Field(default=None, max_length=32)
    cookies_file: str | None = Field(default=None, max_length=1024)
    prefer_ytmusic_audio: bool | None = None


class OpenPathRequest(BaseModel):
    path: str = Field(..., min_length=1, max_length=1024)


class AppUpdateRequest(BaseModel):
    asset_url: str = Field(..., min_length=1, max_length=2048)
    asset_name: str = Field(..., min_length=1, max_length=256)


class LibraryRegisterRequest(BaseModel):
    paths: list[str] = Field(..., min_length=1, max_length=200)


class MetadataLookupRequest(BaseModel):
    query: str = Field(..., min_length=1, max_length=300)
    limit: int = Field(default=6, ge=1, le=12)


class MetadataApplyRequest(BaseModel):
    path: str = Field(..., min_length=1, max_length=1024)
    title: str | None = Field(default=None, max_length=300)
    artist: str | None = Field(default=None, max_length=300)
    album: str | None = Field(default=None, max_length=300)
    year: str | None = Field(default=None, max_length=32)
    genre: str | None = Field(default=None, max_length=120)
    track: str | None = Field(default=None, max_length=32)
    cover_url: str | None = Field(default=None, max_length=2048)
    cover_base64: str | None = Field(default=None, max_length=8_000_000)


class PlaylistCreateRequest(BaseModel):
    name: str = Field(..., min_length=1, max_length=80)
    kind: Literal["audio", "video", "mixed"] = "mixed"
    items: list[str] = Field(default_factory=list, max_length=500)


class PlaylistUpdateRequest(BaseModel):
    name: str | None = Field(default=None, max_length=80)
    kind: Literal["audio", "video", "mixed"] | None = None
    items: list[str] | None = Field(default=None, max_length=500)


class LyricsSaveRequest(BaseModel):
    path: str = Field(..., min_length=1, max_length=1024)
    lyrics: str = Field(default="", max_length=200_000)


class LyricsLookupRequest(BaseModel):
    query: str = Field(default="", max_length=300)
    artist: str = Field(default="", max_length=300)
    title: str = Field(default="", max_length=300)
    album: str = Field(default="", max_length=300)


class SubtitleGenerateRequest(BaseModel):
    path: str = Field(..., min_length=1, max_length=1024)
    language: str = Field(default="es", max_length=16)


class UsbMkdirRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    parent_rel: str = Field(default="", max_length=512)
    name: str = Field(..., min_length=1, max_length=120)
    car_safe: bool = False


class UsbRenameRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    path: str = Field(..., min_length=1, max_length=1024)
    new_name: str = Field(..., min_length=1, max_length=200)
    car_safe: bool = False


class UsbDeleteRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    paths: list[str] = Field(..., min_length=1, max_length=300)


class UsbMoveRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    paths: list[str] = Field(..., min_length=1, max_length=300)
    dest_rel: str = Field(default="", max_length=512)


class UsbOrganizeRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    target_rel: str = Field(default="", max_length=512)
    strategy: Literal["renumber", "by_artist", "by_artist_album", "fat32_clean", "shuffle_derangement"]
    car_safe: bool = False


class AudioConvertRequest(BaseModel):
    scope: Literal["usb", "library"] = "usb"
    root: str | None = Field(default=None, max_length=512)
    target_rel: str = Field(default="", max_length=512)
    paths: list[str] | None = Field(default=None, max_length=2000)
    target_format: Literal["mp3", "m4a", "opus", "flac", "wav"] = "mp3"
    bitrate: Literal[96, 128, 192, 256, 320] = 192
    delete_originals: bool = True
    car_safe: bool = False
    include_subfolders: bool = False


class UsbCopyLibraryRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    dest_rel: str = Field(default="", max_length=512)
    source_paths: list[str] = Field(..., min_length=1, max_length=300)
    car_safe: bool = False
    renumber: bool = False


class UsbMetadataApplyRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    path: str = Field(..., min_length=1, max_length=1024)
    title: str | None = Field(default=None, max_length=300)
    artist: str | None = Field(default=None, max_length=300)
    album: str | None = Field(default=None, max_length=300)
    year: str | None = Field(default=None, max_length=32)
    genre: str | None = Field(default=None, max_length=120)
    track: str | None = Field(default=None, max_length=32)
    cover_url: str | None = Field(default=None, max_length=2048)
    cover_base64: str | None = Field(default=None, max_length=8_000_000)


class UsbEjectRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)


class UsbYtmScanRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    target_rel: str = Field(default="", max_length=512)
    paths: list[str] | None = Field(default=None, max_length=2000)
    include_subfolders: bool = False


class UsbYtmReplaceItem(BaseModel):
    path: str = Field(..., min_length=1, max_length=1024)
    ytm_url: str = Field(..., min_length=1, max_length=2048)
    ytm_video_id: str | None = Field(default=None, max_length=32)
    ytm_title: str | None = Field(default=None, max_length=300)
    ytm_artist: str | None = Field(default=None, max_length=300)
    ytm_album: str | None = Field(default=None, max_length=300)
    ytm_thumbnail: str | None = Field(default=None, max_length=2048)


class UsbYtmReplaceRequest(BaseModel):
    root: str = Field(..., min_length=1, max_length=512)
    items: list[UsbYtmReplaceItem] = Field(..., min_length=1, max_length=1000)
    audio_format: Literal["keep", "mp3", "m4a", "opus", "flac", "wav"] = "keep"
    audio_bitrate: Literal[96, 128, 192, 256, 320] = 192
    car_safe: bool = False
    preserve_numbering: bool = True
