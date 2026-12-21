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
