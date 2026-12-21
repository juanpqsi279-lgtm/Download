package com.juancorporation.exclaimdownload

import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.text.Normalizer
import java.util.Locale

object YtMusicResolver {
    private const val YTM_BASE_URL = "https://music.youtube.com/youtubei/v1"
    private const val YTM_SONGS_PARAMS = "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"
    private const val USER_AGENT =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"

    private val ytIdRegex = Regex("""^[A-Za-z0-9_-]{11}$""")
    private val noisePhrases = listOf(
        "official music video", "official video", "video oficial", "official audio",
        "audio oficial", "official lyric video", "lyric video", "video clip", "videoclip",
        "music video", "visualizer", "remastered", "remaster", "lyrics", "letra",
        "topic", "feat.", "feat", "ft.", "ft", "hd", "4k", "mv",
    )
    private val unwantedVariants = listOf(
        "karaoke", "instrumental", "tribute", "cover", "slowed", "reverb",
        "sped up", "nightcore", "8d", "remix", "live", "en vivo", "acoustic", "acustico",
    )

    data class ResolvedTrack(
        val videoId: String,
        val url: String,
        val resolved: Boolean,
        val title: String? = null,
        val artist: String? = null,
    )

    fun extractYoutubeVideoId(rawUrl: String): String? {
        val text = rawUrl.trim()
        if (ytIdRegex.matches(text)) return text
        val uri = runCatching { URI(text) }.getOrNull() ?: return null
        val host = uri.host?.lowercase(Locale.ROOT) ?: return null
        val isYt = host == "youtu.be" || host == "youtube.com" || host.endsWith(".youtube.com") ||
            host == "youtube-nocookie.com" || host.endsWith(".youtube-nocookie.com")
        if (!isYt) return null
        val segs = (uri.path ?: "").split('/').filter { it.isNotBlank() }
        if (host == "youtu.be") {
            return segs.firstOrNull()?.takeIf { ytIdRegex.matches(it) }
        }
        val query = uri.rawQuery ?: ""
        for (pair in query.split('&')) {
            val idx = pair.indexOf('=')
            if (idx > 0 && pair.substring(0, idx) == "v") {
                val cand = pair.substring(idx + 1).trim()
                if (ytIdRegex.matches(cand)) return cand
            }
        }
        if (segs.size >= 2 && segs[0] in setOf("shorts", "embed", "live", "v") && ytIdRegex.matches(segs[1])) {
            return segs[1]
        }
        return null
    }

    private fun parseClockDuration(text: String?): Int? {
        if (text.isNullOrBlank() || !text.contains(':')) return null
        val parts = text.trim().split(':').map { it.trim().toIntOrNull() ?: return null }
        return when (parts.size) {
            2 -> parts[0] * 60 + parts[1]
            3 -> parts[0] * 3600 + parts[1] * 60 + parts[2]
            else -> null
        }
    }

    private fun stripAccentsLower(raw: String): String {
        val nfkd = Normalizer.normalize(raw, Normalizer.Form.NFKD)
        return nfkd.replace(Regex("""\p{InCombiningDiacriticalMarks}+"""), "").lowercase(Locale.ROOT)
    }

    private fun normalizeMatchText(raw: String): String {
        var text = stripAccentsLower(raw)
        text = text.replace(Regex("""[()\[\]{}"'|/\\\-_•·:;,.\u2022]+"""), " ")
        var padded = " ${text.split(Regex("""\s+""")).filter { it.isNotBlank() }.joinToString(" ")} "
        for (phrase in noisePhrases) {
            val needle = " $phrase "
            while (padded.contains(needle)) {
                padded = padded.replace(needle, " ")
            }
        }
        return padded.trim().split(Regex("""\s+""")).filter { it.isNotBlank() }.joinToString(" ")
    }

    private fun containsVariant(text: String, token: String): Boolean {
        val cleaned = stripAccentsLower(text).replace(Regex("""[^\p{L}\p{N}]+"""), " ")
        return " ${cleaned.trim()} ".contains(" $token ")
    }

    private fun scoreCandidate(
        origTitle: String,
        origArtist: String,
        origDur: Int?,
        candTitle: String,
        candArtist: String,
        candDur: Int?,
    ): Double? {
        val normOrig = normalizeMatchText(origTitle)
        val normCand = normalizeMatchText(candTitle)
        if (normOrig.isBlank() || normCand.isBlank()) return null

        for (v in unwantedVariants) {
            if ((containsVariant(candTitle, v) || containsVariant(candArtist, v)) && !containsVariant(origTitle, v)) {
                return null
            }
        }
        if (origDur != null && candDur != null) {
            if (candDur > origDur + 45 || origDur > candDur + 150) return null
        }

        val ot = normOrig.split(' ').filter { it.isNotBlank() }.toSet()
        val ct = normCand.split(' ').filter { it.isNotBlank() }.toSet()
        if (ot.isEmpty() || ct.isEmpty()) return null
        val inter = ot.intersect(ct).size.toDouble()
        val recall = inter / ot.size
        val jaccard = inter / ot.union(ct).size
        val substr = normOrig.contains(normCand) || normCand.contains(normOrig)
        val titleSim = if (substr) maxOf(recall, jaccard, 0.85) else maxOf(recall, jaccard)
        if (titleSim < 0.55) return null

        var score = titleSim * 0.7
        val noa = normalizeMatchText(origArtist)
        val nca = normalizeMatchText(candArtist)
        if (noa.isNotBlank() && nca.isNotBlank()) {
            val oa = noa.split(' ').filter { it.isNotBlank() }.toSet()
            val ca = nca.split(' ').filter { it.isNotBlank() }.toSet()
            val ai = oa.intersect(ca).size.toDouble()
            score += when {
                ai > 0 -> 0.25 * minOf(1.0, ai / minOf(oa.size, ca.size))
                normOrig.contains(nca) -> 0.15
                else -> -0.12
            }
        } else {
            score += 0.12
        }

        if (origDur != null && candDur != null) {
            val diff = kotlin.math.abs(origDur - candDur)
            score += when {
                diff <= 10 -> 0.15
                diff <= 30 -> 0.10
                diff <= 75 -> 0.04
                else -> 0.0
            }
        } else {
            score += 0.05
        }
        if (normCand == normOrig) score += 0.05
        return if (score >= 0.65) score else null
    }

    private fun ytmContext(): JSONObject = JSONObject().put(
        "client",
        JSONObject()
            .put("clientName", "WEB_REMIX")
            .put("clientVersion", "1.20260101.01.00")
            .put("hl", "en")
            .put("gl", "US"),
    )

    private fun postYtm(endpoint: String, payload: JSONObject): JSONObject? = runCatching {
        val conn = (URL("$YTM_BASE_URL/$endpoint?prettyPrint=false").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 8000
            readTimeout = 8000
            doOutput = true
            setRequestProperty("User-Agent", USER_AGENT)
            setRequestProperty("Content-Type", "application/json")
            setRequestProperty("Origin", "https://music.youtube.com")
            setRequestProperty("Referer", "https://music.youtube.com/")
        }
        conn.outputStream.use { it.write(payload.toString().toByteArray(Charsets.UTF_8)) }
        if (conn.responseCode != 200) return@runCatching null
        val text = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        JSONObject(text)
    }.getOrNull()

    private fun findFirst(obj: Any?, key: String): Any? {
        when (obj) {
            is JSONObject -> {
                if (obj.has(key)) return obj.opt(key)
                val it = obj.keys()
                while (it.hasNext()) {
                    val found = findFirst(obj.opt(it.next()), key)
                    if (found != null) return found
                }
            }
            is JSONArray -> {
                for (i in 0 until obj.length()) {
                    val found = findFirst(obj.opt(i), key)
                    if (found != null) return found
                }
            }
        }
        return null
    }

    private fun collectKey(obj: Any?, key: String, out: MutableList<Any>) {
        when (obj) {
            is JSONObject -> {
                val it = obj.keys()
                while (it.hasNext()) {
                    val k = it.next()
                    val v = obj.opt(k)
                    if (k == key && v != null) out.add(v)
                    collectKey(v, key, out)
                }
            }
            is JSONArray -> {
                for (i in 0 until obj.length()) {
                    collectKey(obj.opt(i), key, out)
                }
            }
        }
    }

    private fun runsText(node: JSONObject?): String {
        val runs = node?.optJSONArray("runs") ?: return ""
        val sb = StringBuilder()
        for (i in 0 until runs.length()) {
            sb.append(runs.optJSONObject(i)?.optString("text") ?: "")
        }
        return sb.toString()
    }

    fun resolveOfficialAudio(rawUrl: String, titleHint: String? = null): ResolvedTrack? {
        val originalId = extractYoutubeVideoId(rawUrl) ?: return null
        var origTitle = ""
        var origArtist = ""
        var origDur: Int? = null

        val nextData = postYtm(
            "next",
            JSONObject()
                .put("context", ytmContext())
                .put("videoId", originalId)
                .put("enablePersistentPlaylistPanel", true)
                .put("isAudioOnly", true)
                .put("tunerSettingValue", "AUTOMIX_SETTING_NORMAL"),
        )
        if (nextData != null) {
            val renderers = mutableListOf<Any>()
            collectKey(nextData, "playlistPanelVideoRenderer", renderers)
            val first = renderers.firstOrNull() as? JSONObject
            if (first != null) {
                val mvt = findFirst(first, "musicVideoType") as? String ?: ""
                origTitle = runsText(first.optJSONObject("title")).trim()
                origArtist = runsText(first.optJSONObject("longBylineText")).split('•').firstOrNull()?.trim() ?: ""
                origDur = parseClockDuration(runsText(first.optJSONObject("lengthText")))
                if (mvt == "MUSIC_VIDEO_TYPE_ATV") {
                    return ResolvedTrack(originalId, "https://music.youtube.com/watch?v=$originalId", false, origTitle.ifBlank { null }, origArtist.ifBlank { null })
                }
            }
            val cps = mutableListOf<Any>()
            collectKey(nextData, "counterpart", cps)
            for (cp in cps) {
                val obj = cp as? JSONObject ?: continue
                if (findFirst(obj, "musicVideoType") == "MUSIC_VIDEO_TYPE_ATV") {
                    val cpVid = findFirst(obj, "videoId") as? String
                    if (cpVid != null && ytIdRegex.matches(cpVid)) {
                        return ResolvedTrack(cpVid, "https://music.youtube.com/watch?v=$cpVid", true)
                    }
                }
            }
        }

        val query = when {
            origTitle.isNotBlank() -> if (origArtist.isNotBlank()) "$origArtist $origTitle" else origTitle
            !titleHint.isNullOrBlank() -> {
                origTitle = titleHint.trim()
                origTitle
            }
            else -> return null
        }

        val searchData = postYtm(
            "search",
            JSONObject()
                .put("context", ytmContext())
                .put("query", query)
                .put("params", YTM_SONGS_PARAMS),
        ) ?: return null

        val items = mutableListOf<Any>()
        collectKey(searchData, "musicResponsiveListItemRenderer", items)

        var bestScore = -1.0
        var bestTrack: ResolvedTrack? = null
        for (rawItem in items.take(6)) {
            val item = rawItem as? JSONObject ?: continue
            if (findFirst(item, "musicVideoType") != "MUSIC_VIDEO_TYPE_ATV") continue
            val vid = findFirst(item, "videoId") as? String ?: continue
            if (!ytIdRegex.matches(vid)) continue
            val flex = item.optJSONArray("flexColumns") ?: continue
            val cTitle = runsText(flex.optJSONObject(0)?.optJSONObject("musicResponsiveListItemFlexColumnRenderer")?.optJSONObject("text")).trim()
            if (cTitle.isBlank()) continue
            val meta = runsText(flex.optJSONObject(1)?.optJSONObject("musicResponsiveListItemFlexColumnRenderer")?.optJSONObject("text"))
            var cArtist = ""
            var cDur: Int? = null
            for (part in meta.split('•').map { it.trim() }.filter { it.isNotBlank() }) {
                if (cDur == null) {
                    val d = parseClockDuration(part)
                    if (d != null) {
                        cDur = d
                        continue
                    }
                }
                if (part.lowercase(Locale.ROOT) in setOf("song", "video", "single", "ep")) continue
                if (cArtist.isBlank()) cArtist = part
            }
            val score = scoreCandidate(origTitle, origArtist, origDur, cTitle, cArtist, cDur) ?: continue
            if (score > bestScore) {
                bestScore = score
                bestTrack = ResolvedTrack(vid, "https://music.youtube.com/watch?v=$vid", vid != originalId, cTitle, cArtist.ifBlank { null })
            }
        }
        return bestTrack
    }
}
