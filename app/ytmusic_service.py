"""Resolve YouTube / YouTube Music URLs to official studio Art Tracks (ATV)."""

from __future__ import annotations

import re
import unicodedata
from dataclasses import dataclass
from typing import Any
from urllib.parse import parse_qs, urlparse

import httpx

YTM_BASE_URL = "https://music.youtube.com/youtubei/v1"
YTM_SONGS_PARAMS = "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"
YTM_HEADERS = {
    "User-Agent": (
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
        "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
    ),
    "Content-Type": "application/json",
    "Origin": "https://music.youtube.com",
    "Referer": "https://music.youtube.com/",
}
YTM_CONTEXT = {
    "client": {
        "clientName": "WEB_REMIX",
        "clientVersion": "1.20260101.01.00",
        "hl": "en",
        "gl": "US",
    }
}

_YT_ID_RE = re.compile(r"^[A-Za-z0-9_-]{11}$")
_THUMB_SIZE_RE = re.compile(r"=w\d+-h\d+[^?&#]*$")

_NOISE_PHRASES = (
    "official music video",
    "official video",
    "video oficial",
    "official audio",
    "audio oficial",
    "official lyric video",
    "lyric video",
    "video clip",
    "videoclip",
    "music video",
    "visualizer",
    "remastered",
    "remaster",
    "lyrics",
    "letra",
    "topic",
    "feat.",
    "feat",
    "ft.",
    "ft",
    "hd",
    "4k",
    "mv",
)

_UNWANTED_VARIANTS = (
    "karaoke",
    "instrumental",
    "tribute",
    "cover",
    "slowed",
    "reverb",
    "sped up",
    "nightcore",
    "8d",
    "remix",
    "live",
    "en vivo",
    "acoustic",
    "acustico",
)


@dataclass
class ResolvedYtmTrack:
    video_id: str
    url: str
    resolved: bool
    original_video_id: str
    title: str | None = None
    artist: str | None = None
    album: str | None = None
    square_thumbnail: str | None = None


@dataclass
class YtmSearchCandidate:
    video_id: str
    url: str
    title: str
    artist: str | None = None
    album: str | None = None
    duration: int | None = None
    square_thumbnail: str | None = None
    score: float = 0.0


@dataclass
class YtmIdCheck:
    video_id: str
    is_atv: bool
    title: str | None = None
    artist: str | None = None
    duration: int | None = None
    square_thumbnail: str | None = None
    counterpart: YtmSearchCandidate | None = None


_VIDEO_SIGNAL_PHRASES = (
    "official music video",
    "official video",
    "video oficial",
    "music video",
    "video clip",
    "videoclip",
    "official lyric video",
    "lyric video",
    "visualizer",
    "official audio",
    "audio oficial",
    "m/v",
    "mv",
)

_TRACK_PREFIX_RE = re.compile(r"^\s*(\d{1,4})(?:\s*-\s*|\.\s+|\)\s+|_|-|\.)(?=\S)")


def probe_image_dimensions(data: bytes) -> tuple[int, int] | None:
    """Parse (width, height) from PNG, JPEG, or WebP cover bytes without external dependencies."""
    if len(data) >= 24 and data[:8] == b"\x89PNG\r\n\x1a\n":
        w = int.from_bytes(data[16:20], "big")
        h = int.from_bytes(data[20:24], "big")
        return (w, h) if w > 0 and h > 0 else None

    if len(data) >= 4 and data[0] == 0xFF and data[1] == 0xD8:
        i = 2
        n = len(data)
        while i + 3 < n:
            if data[i] != 0xFF:
                i += 1
                continue
            while i < n and data[i] == 0xFF:
                i += 1
            if i >= n:
                break
            marker = data[i]
            i += 1
            if marker in (0xD8, 0xD9, 0x01) or 0xD0 <= marker <= 0xD7:
                continue
            if i + 2 > n:
                break
            seg_len = int.from_bytes(data[i : i + 2], "big")
            if seg_len < 2 or i + seg_len > n:
                break
            if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                if seg_len >= 7 and i + 7 <= n:
                    h = int.from_bytes(data[i + 3 : i + 5], "big")
                    w = int.from_bytes(data[i + 5 : i + 7], "big")
                    return (w, h) if w > 0 and h > 0 else None
                return None
            i += seg_len
        return None

    if len(data) >= 30 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        chunk = data[12:16]
        if chunk == b"VP8X":
            w = 1 + int.from_bytes(data[24:27] + b"\x00", "little")
            h = 1 + int.from_bytes(data[27:30] + b"\x00", "little")
            return (w, h) if w > 0 and h > 0 else None
        if chunk == b"VP8 " and len(data) >= 30:
            w = int.from_bytes(data[26:28], "little") & 0x3FFF
            h = int.from_bytes(data[28:30], "little") & 0x3FFF
            return (w, h) if w > 0 and h > 0 else None
        if chunk == b"VP8L" and len(data) >= 25:
            bits = int.from_bytes(data[21:25], "little")
            w = (bits & 0x3FFF) + 1
            h = ((bits >> 14) & 0x3FFF) + 1
            return (w, h) if w > 0 and h > 0 else None

    return None


def find_youtube_id_in_text(raw: str) -> str | None:
    """Find an 11-char YouTube video ID inside a bare URL or arbitrary tag text."""
    text = (raw or "").strip()
    if not text:
        return None
    direct = extract_youtube_video_id(text)
    if direct:
        return direct
    for m in re.finditer(r"https?://[^\s\"'<>)\]]+", text):
        cand = extract_youtube_video_id(m.group(0))
        if cand:
            return cand
    return None


def extract_track_number_prefix(stem: str) -> str | None:
    """Return normalized leading track prefix such as '04 - ' if present."""
    m = _TRACK_PREFIX_RE.match(stem or "")
    if not m:
        return None
    rest = (stem or "")[m.end() :]
    if not rest.strip():
        return None
    return f"{m.group(1)} - "


def _strip_leading_track_num(stem: str) -> str:
    m = _TRACK_PREFIX_RE.match(stem or "")
    if not m:
        return (stem or "").strip()
    rest = (stem or "")[m.end() :].strip()
    return rest if rest else (stem or "").strip()


def _strip_noise_brackets(raw: str) -> str:
    def _repl(match: re.Match[str]) -> str:
        inner = match.group(1) or match.group(2) or ""
        inner_low = _strip_accents_lower(inner)
        is_noise = any(p in inner_low for p in _VIDEO_SIGNAL_PHRASES) or any(
            k in inner_low for k in ("official", "oficial", "hd", "4k", "lyrics", "letra")
        )
        has_variant = any(_contains_variant_token(inner, v) for v in _UNWANTED_VARIANTS)
        if is_noise and not has_variant:
            return " "
        return match.group(0)

    cleaned = re.sub(r"\(([^)]*)\)|\[([^\]]*)\]", _repl, raw or "")
    return " ".join(cleaned.split())


def _clean_artist_name(raw: str) -> str:
    s = (raw or "").strip()
    low = s.lower()
    if low.endswith(" - topic") and len(s) > 8:
        s = s[:-8].strip()
    elif low.endswith("vevo") and len(s) > 4:
        s = s[:-4].strip()
        if " " not in s:
            s = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", s).strip()
    return s


def clean_query_parts(
    filename_stem: str,
    tag_title: str | None = None,
    tag_artist: str | None = None,
) -> tuple[str, str]:
    """Derive clean (title, artist) search terms while keeping real variants (Remix/Live/Acoustic)."""
    raw_stem = _strip_leading_track_num(filename_stem)
    title = (tag_title or "").strip() or raw_stem
    artist = _clean_artist_name(tag_artist) if (tag_artist or "").strip() else ""

    if not artist and " - " in title:
        left, right = title.split(" - ", 1)
        a_clean = _clean_artist_name(left)
        t_clean = right.strip()
        if a_clean and t_clean:
            artist, title = a_clean, t_clean

    title = _strip_noise_brackets(title)
    for phrase in (
        "official music video",
        "official video",
        "video oficial",
        "music video",
        "official audio",
        "audio oficial",
    ):
        low = _strip_accents_lower(title)
        idx = low.find(phrase)
        if idx >= 0 and idx + len(phrase) <= len(title):
            title = title[:idx] + " " + title[idx + len(phrase) :]
    title = " ".join(title.strip(" -|•").split())
    return title, artist


def detect_local_video_signals(
    filename_stem: str,
    tag_title: str | None = None,
    tag_artist: str | None = None,
    cover_dims: tuple[int, int] | None = None,
) -> list[tuple[str, str]]:
    """Return local (code, spanish_label) indicators suggesting a music video download."""
    signals: list[tuple[str, str]] = []
    combined = f"{filename_stem or ''} {tag_title or ''}"
    low_title = _strip_accents_lower(combined)
    padded_words = " " + " ".join(
        "".join(ch if (ch.isalnum() or ch == "/") else " " for ch in low_title).split()
    ) + " "
    matched_marker = any(
        (f" {p} " in padded_words) if p in ("mv", "m/v") else (p in low_title)
        for p in _VIDEO_SIGNAL_PHRASES
    )
    if matched_marker:
        signals.append(("video_title_marker", "Título de video oficial"))

    artist_clean = (tag_artist or "").strip()
    if len(artist_clean) > 4 and artist_clean.lower().endswith("vevo"):
        signals.append(("vevo_artist", "Canal VEVO"))

    if cover_dims and cover_dims[1] > 0 and (cover_dims[0] / cover_dims[1]) >= 1.22:
        signals.append(("landscape_cover", f"Carátula panorámica ({cover_dims[0]}×{cover_dims[1]})"))

    return signals


def classify_usb_track_against_ytm(
    local_signals: list[tuple[str, str]],
    local_dur: int | None,
    embedded_id_check: YtmIdCheck | None,
    matched: YtmSearchCandidate | None,
) -> tuple[str, str, list[str]]:
    """Classify a USB track into ('video_detected'|'already_official'|'not_found', confidence, reasons)."""
    reasons = [lbl for _, lbl in local_signals]
    has_keyword = any(c in ("video_title_marker", "vevo_artist") for c, _ in local_signals)
    has_landscape = any(c == "landscape_cover" for c, _ in local_signals)

    if embedded_id_check is not None:
        if embedded_id_check.is_atv:
            return ("already_official", "high", ["Ya es audio oficial de YouTube Music"])
        reasons.insert(0, "Origen de video en metadatos")

    if matched is None:
        return ("not_found", "low", reasons)

    dur_diff: int | None = None
    has_dur_mismatch = False
    if local_dur is not None and matched.duration is not None:
        dur_diff = abs(local_dur - matched.duration)
        if dur_diff >= 6:
            has_dur_mismatch = True
            sign = "+" if local_dur > matched.duration else "-"
            reasons.append(f"Duración distinta ({sign}{dur_diff}s vs estudio)")

    embedded_is_video = embedded_id_check is not None and not embedded_id_check.is_atv
    if embedded_is_video or has_landscape or has_keyword or has_dur_mismatch:
        confidence = (
            "high"
            if embedded_is_video
            or (has_landscape and (has_keyword or has_dur_mismatch))
            or (has_keyword and has_dur_mismatch)
            else "medium"
        )
        return ("video_detected", confidence, reasons)

    return ("already_official", "medium", ["Coincide con pista de estudio"])


def extract_youtube_video_id(raw_url: str) -> str | None:
    """Extract an 11-character YouTube video ID from watch, music, shorts, or youtu.be URLs."""
    text = (raw_url or "").strip()
    if _YT_ID_RE.match(text):
        return text
    parsed = urlparse(text)
    host = (parsed.hostname or "").lower()
    is_yt = host in {"youtu.be", "youtube.com", "youtube-nocookie.com"} or host.endswith(
        (".youtube.com", ".youtube-nocookie.com")
    )
    if not is_yt:
        return None
    parts = [p for p in parsed.path.split("/") if p]
    if host == "youtu.be":
        if parts and _YT_ID_RE.match(parts[0]):
            return parts[0]
        return None
    qs = parse_qs(parsed.query)
    if "v" in qs and qs["v"]:
        cand = qs["v"][0].strip()
        if _YT_ID_RE.match(cand):
            return cand
    if len(parts) >= 2 and parts[0] in {"shorts", "embed", "live", "v"} and _YT_ID_RE.match(parts[1]):
        return parts[1]
    return None


def parse_clock_duration(text: str | None) -> int | None:
    """Parse M:SS or H:MM:SS text into seconds."""
    if not text or ":" not in text:
        return None
    pieces = text.strip().split(":")
    try:
        nums = [int(p.strip()) for p in pieces]
    except ValueError:
        return None
    if len(nums) == 2:
        return nums[0] * 60 + nums[1]
    if len(nums) == 3:
        return nums[0] * 3600 + nums[1] * 60 + nums[2]
    return None


def _strip_accents_lower(raw: str) -> str:
    nfkd = unicodedata.normalize("NFKD", raw or "")
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch)).lower()


def normalize_match_text(raw: str) -> str:
    """Normalize track title or artist for fuzzy YouTube Music matching."""
    text = _strip_accents_lower(raw)
    text = re.sub(r"[()\[\]{}\"'|/\\\-_•·:;,.\u2022]+", " ", text)
    padded = f" {' '.join(text.split())} "
    for phrase in _NOISE_PHRASES:
        needle = f" {phrase} "
        while needle in padded:
            padded = padded.replace(needle, " ")
    return " ".join(padded.split())


def _contains_variant_token(text: str, token: str) -> bool:
    cleaned = "".join(
        ch if ch.isalnum() else " " for ch in _strip_accents_lower(text)
    )
    hay = f" {' '.join(cleaned.split())} "
    return f" {token} " in hay


def score_ytm_candidate(
    orig_title: str,
    orig_artist: str,
    orig_dur: int | None,
    cand_title: str,
    cand_artist: str,
    cand_dur: int | None,
) -> float | None:
    """Score a YouTube Music ATV candidate; returns None if unsafe or low confidence."""
    norm_orig = normalize_match_text(orig_title)
    norm_cand = normalize_match_text(cand_title)
    if not norm_orig or not norm_cand:
        return None

    for variant in _UNWANTED_VARIANTS:
        in_cand = _contains_variant_token(cand_title, variant) or _contains_variant_token(
            cand_artist, variant
        )
        in_orig = _contains_variant_token(orig_title, variant)
        if in_cand and not in_orig:
            return None

    if orig_dur is not None and cand_dur is not None:
        if cand_dur > orig_dur + 45:
            return None
        if orig_dur > cand_dur + 150:
            return None

    orig_tokens = set(norm_orig.split())
    cand_tokens = set(norm_cand.split())
    if not orig_tokens or not cand_tokens:
        return None

    inter = len(orig_tokens & cand_tokens)
    recall = inter / len(orig_tokens)
    union = len(orig_tokens | cand_tokens)
    jaccard = inter / union if union else 0.0
    substr = norm_orig in norm_cand or norm_cand in norm_orig

    title_sim = max(recall, jaccard, 0.85) if substr else max(recall, jaccard)
    if title_sim < 0.55:
        return None

    score = title_sim * 0.7
    norm_oa = normalize_match_text(orig_artist)
    norm_ca = normalize_match_text(cand_artist)
    if norm_oa and norm_ca:
        oa_tok = set(norm_oa.split())
        ca_tok = set(norm_ca.split())
        a_inter = len(oa_tok & ca_tok)
        if a_inter > 0:
            score += 0.25 * min(1.0, a_inter / min(len(oa_tok), len(ca_tok)))
        elif norm_ca in norm_orig:
            score += 0.15
        else:
            score -= 0.12
    else:
        score += 0.12

    if orig_dur is not None and cand_dur is not None:
        diff = abs(orig_dur - cand_dur)
        if diff <= 10:
            score += 0.15
        elif diff <= 30:
            score += 0.10
        elif diff <= 75:
            score += 0.04
    else:
        score += 0.05

    if norm_cand == norm_orig:
        score += 0.05

    return score if score >= 0.65 else None


def _find_first(obj: Any, key: str) -> Any:
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        for v in obj.values():
            found = _find_first(v, key)
            if found is not None:
                return found
    elif isinstance(obj, list):
        for v in obj:
            found = _find_first(v, key)
            if found is not None:
                return found
    return None


def _collect_key(obj: Any, key: str, out: list[Any]) -> None:
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k == key:
                out.append(v)
            _collect_key(v, key, out)
    elif isinstance(obj, list):
        for v in obj:
            _collect_key(v, key, out)


def _runs_text(node: Any) -> str:
    if not isinstance(node, dict):
        return ""
    runs = node.get("runs")
    if not isinstance(runs, list):
        return ""
    return "".join(str(r.get("text") or "") for r in runs if isinstance(r, dict))


def _upgrade_square_thumb(raw_url: str | None) -> str | None:
    if not raw_url:
        return None
    if _THUMB_SIZE_RE.search(raw_url):
        return _THUMB_SIZE_RE.sub("=w600-h600-l90-rj", raw_url)
    return raw_url


def _post_ytm(client: httpx.Client, endpoint: str, payload: dict[str, Any]) -> dict[str, Any] | None:
    try:
        resp = client.post(
            f"{YTM_BASE_URL}/{endpoint}?prettyPrint=false",
            json=payload,
            headers=YTM_HEADERS,
        )
        if resp.status_code != 200:
            return None
        data = resp.json()
        return data if isinstance(data, dict) else None
    except Exception:
        return None


_SHARED_HTTP_CLIENT: httpx.Client | None = None


def _get_http_client() -> httpx.Client:
    global _SHARED_HTTP_CLIENT
    if _SHARED_HTTP_CLIENT is None or _SHARED_HTTP_CLIENT.is_closed:
        _SHARED_HTTP_CLIENT = httpx.Client(timeout=8.0)
    return _SHARED_HTTP_CLIENT


def resolve_official_audio(raw_url: str, title_hint: str | None = None) -> ResolvedYtmTrack | None:
    """Resolve a YouTube or YouTube Music video URL to its official studio Art Track."""
    original_id = extract_youtube_video_id(raw_url)
    if not original_id:
        return None

    orig_title = ""
    orig_artist = ""
    orig_dur: int | None = None

    client = _get_http_client()
    for _ in (0,):
        next_data = _post_ytm(
            client,
            "next",
            {
                "context": YTM_CONTEXT,
                "videoId": original_id,
                "enablePersistentPlaylistPanel": True,
                "isAudioOnly": True,
                "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
            },
        )
        if next_data:
            renderers: list[Any] = []
            _collect_key(next_data, "playlistPanelVideoRenderer", renderers)
            if renderers:
                first = renderers[0]
                mvt = _find_first(first, "musicVideoType") or ""
                orig_title = _runs_text(first.get("title")).strip()
                byline = _runs_text(first.get("longBylineText"))
                orig_artist = byline.split("•")[0].strip() if byline else ""
                orig_dur = parse_clock_duration(_runs_text(first.get("lengthText")))
                if mvt == "MUSIC_VIDEO_TYPE_ATV":
                    thumbs = (first.get("thumbnail") or {}).get("thumbnails") or []
                    sq_thumb = _upgrade_square_thumb(thumbs[-1].get("url")) if thumbs else None
                    return ResolvedYtmTrack(
                        video_id=original_id,
                        url=f"https://music.youtube.com/watch?v={original_id}",
                        resolved=False,
                        original_video_id=original_id,
                        title=orig_title or None,
                        artist=orig_artist or None,
                        square_thumbnail=sq_thumb,
                    )

            counterparts: list[Any] = []
            _collect_key(next_data, "counterpart", counterparts)
            for cp in counterparts:
                if _find_first(cp, "musicVideoType") == "MUSIC_VIDEO_TYPE_ATV":
                    cp_vid = _find_first(cp, "videoId")
                    if isinstance(cp_vid, str) and _YT_ID_RE.match(cp_vid):
                        return ResolvedYtmTrack(
                            video_id=cp_vid,
                            url=f"https://music.youtube.com/watch?v={cp_vid}",
                            resolved=True,
                            original_video_id=original_id,
                            title=_runs_text(cp.get("title")).strip() or None,
                            artist=(_runs_text(cp.get("longBylineText")).split("•")[0].strip() or None),
                        )

        if orig_title:
            query = f"{orig_artist} {orig_title}".strip() if orig_artist else orig_title
        elif title_hint and title_hint.strip():
            orig_title = title_hint.strip()
            query = orig_title
        else:
            return None

        search_data = _post_ytm(
            client,
            "search",
            {
                "context": YTM_CONTEXT,
                "query": query,
                "params": YTM_SONGS_PARAMS,
            },
        )
        if not search_data:
            return None

        items: list[Any] = []
        _collect_key(search_data, "musicResponsiveListItemRenderer", items)

        best_score = -1.0
        best_track: ResolvedYtmTrack | None = None
        for item in items[:6]:
            if _find_first(item, "musicVideoType") != "MUSIC_VIDEO_TYPE_ATV":
                continue
            vid = _find_first(item, "videoId")
            if not isinstance(vid, str) or not _YT_ID_RE.match(vid):
                continue
            flex = item.get("flexColumns") or []
            if not flex:
                continue
            c_title = _runs_text(
                (flex[0].get("musicResponsiveListItemFlexColumnRenderer") or {}).get("text")
            ).strip()
            if not c_title:
                continue
            meta_raw = ""
            if len(flex) > 1:
                meta_raw = _runs_text(
                    (flex[1].get("musicResponsiveListItemFlexColumnRenderer") or {}).get("text")
                )
            c_artist = ""
            c_album: str | None = None
            c_dur: int | None = None
            for part in (p.strip() for p in meta_raw.split("•") if p.strip()):
                if c_dur is None:
                    d = parse_clock_duration(part)
                    if d is not None:
                        c_dur = d
                        continue
                if part.lower() in {"song", "video", "single", "ep"}:
                    continue
                if not c_artist:
                    c_artist = part
                elif c_album is None:
                    c_album = part

            score = score_ytm_candidate(orig_title, orig_artist, orig_dur, c_title, c_artist, c_dur)
            if score is None or score <= best_score:
                continue

            thumbs = (
                ((item.get("thumbnail") or {}).get("musicThumbnailRenderer") or {})
                .get("thumbnail", {})
                .get("thumbnails")
                or []
            )
            sq_thumb = _upgrade_square_thumb(thumbs[-1].get("url")) if thumbs else None
            best_score = score
            best_track = ResolvedYtmTrack(
                video_id=vid,
                url=f"https://music.youtube.com/watch?v={vid}",
                resolved=(vid != original_id),
                original_video_id=original_id,
                title=c_title,
                artist=c_artist or None,
                album=c_album,
                square_thumbnail=sq_thumb,
            )

        return best_track


def inspect_ytm_video_id(video_id: str) -> YtmIdCheck | None:
    """Check via YouTube Music /next whether a video ID is an official studio Art Track (ATV)."""
    if not _YT_ID_RE.match(video_id or ""):
        return None
    client = _get_http_client()
    next_data = _post_ytm(
        client,
        "next",
        {
            "context": YTM_CONTEXT,
            "videoId": video_id,
            "enablePersistentPlaylistPanel": True,
            "isAudioOnly": True,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
        },
    )
    if not next_data:
        return None

    renderers: list[Any] = []
    _collect_key(next_data, "playlistPanelVideoRenderer", renderers)
    if not renderers:
        return None

    first = renderers[0]
    mvt = _find_first(first, "musicVideoType") or ""
    is_atv = mvt == "MUSIC_VIDEO_TYPE_ATV"
    title = _runs_text(first.get("title")).strip() or None
    byline = _runs_text(first.get("longBylineText"))
    artist = (byline.split("•")[0].strip() or None) if byline else None
    duration = parse_clock_duration(_runs_text(first.get("lengthText")))
    thumbs = (first.get("thumbnail") or {}).get("thumbnails") or []
    sq_thumb = _upgrade_square_thumb(thumbs[-1].get("url")) if thumbs else None

    counterpart: YtmSearchCandidate | None = None
    if not is_atv:
        cps: list[Any] = []
        _collect_key(next_data, "counterpart", cps)
        for cp in cps:
            if _find_first(cp, "musicVideoType") == "MUSIC_VIDEO_TYPE_ATV":
                cp_vid = _find_first(cp, "videoId")
                if isinstance(cp_vid, str) and _YT_ID_RE.match(cp_vid):
                    cp_thumbs = (cp.get("thumbnail") or {}).get("thumbnails") or []
                    cp_byline = _runs_text(cp.get("longBylineText"))
                    counterpart = YtmSearchCandidate(
                        video_id=cp_vid,
                        url=f"https://music.youtube.com/watch?v={cp_vid}",
                        title=_runs_text(cp.get("title")).strip() or (title or ""),
                        artist=(cp_byline.split("•")[0].strip() or None) if cp_byline else None,
                        duration=parse_clock_duration(_runs_text(cp.get("lengthText"))),
                        square_thumbnail=_upgrade_square_thumb(cp_thumbs[-1].get("url")) if cp_thumbs else None,
                        score=1.0,
                    )
                    break

    return YtmIdCheck(
        video_id=video_id,
        is_atv=is_atv,
        title=title,
        artist=artist,
        duration=duration,
        square_thumbnail=sq_thumb,
        counterpart=counterpart,
    )


def search_official_audio_by_metadata(
    title: str,
    artist: str = "",
    duration_secs: int | None = None,
) -> YtmSearchCandidate | None:
    """Search YouTube Music Songs (ATV only) by local track title/artist metadata."""
    t = (title or "").strip()
    a = (artist or "").strip()
    if not t:
        return None
    query = f"{a} {t}".strip() if a else t
    client = _get_http_client()
    search_data = _post_ytm(
        client,
        "search",
        {
            "context": YTM_CONTEXT,
            "query": query,
            "params": YTM_SONGS_PARAMS,
        },
    )
    if not search_data:
        return None

    items: list[Any] = []
    _collect_key(search_data, "musicResponsiveListItemRenderer", items)

    best: YtmSearchCandidate | None = None
    for item in items[:6]:
        if _find_first(item, "musicVideoType") != "MUSIC_VIDEO_TYPE_ATV":
            continue
        vid = _find_first(item, "videoId")
        if not isinstance(vid, str) or not _YT_ID_RE.match(vid):
            continue
        flex = item.get("flexColumns") or []
        if not flex:
            continue
        c_title = _runs_text(
            (flex[0].get("musicResponsiveListItemFlexColumnRenderer") or {}).get("text")
        ).strip()
        if not c_title:
            continue
        meta_raw = ""
        if len(flex) > 1:
            meta_raw = _runs_text(
                (flex[1].get("musicResponsiveListItemFlexColumnRenderer") or {}).get("text")
            )
        c_artist = ""
        c_album: str | None = None
        c_dur: int | None = None
        for part in (p.strip() for p in meta_raw.split("•") if p.strip()):
            if c_dur is None:
                d = parse_clock_duration(part)
                if d is not None:
                    c_dur = d
                    continue
            if part.lower() in {"song", "video", "single", "ep"}:
                continue
            if not c_artist:
                c_artist = part
            elif c_album is None:
                c_album = part

        score = score_ytm_candidate(t, a, duration_secs, c_title, c_artist, c_dur)
        if score is None or score < 0.68:
            continue
        if best is not None and best.score >= score:
            continue

        thumbs = (
            ((item.get("thumbnail") or {}).get("musicThumbnailRenderer") or {})
            .get("thumbnail", {})
            .get("thumbnails")
            or []
        )
        sq_thumb = _upgrade_square_thumb(thumbs[-1].get("url")) if thumbs else None
        best = YtmSearchCandidate(
            video_id=vid,
            url=f"https://music.youtube.com/watch?v={vid}",
            title=c_title,
            artist=c_artist or None,
            album=c_album,
            duration=c_dur,
            square_thumbnail=sq_thumb,
            score=score,
        )
    return best
