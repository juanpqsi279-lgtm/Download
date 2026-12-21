package com.juancorporation.exclaimdownload

import android.content.Context
import android.os.Build
import com.yausername.youtubedl_android.YoutubeDL
import com.yausername.youtubedl_android.YoutubeDLRequest
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class LocalApiServer(
    private val app: DownloadApp,
    private val engine: DownloadManagerEngine,
) {
    private val prefs = app.getSharedPreferences("exclaim_download_prefs", Context.MODE_PRIVATE)
    val library = MediaLibraryManager(app)
    private val clientPool = Executors.newCachedThreadPool()
    private val serverSocket = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
    @Volatile private var running = true

    val port: Int = serverSocket.localPort

    fun start() {
        Thread({
            while (running && !serverSocket.isClosed) {
                try {
                    val socket = serverSocket.accept()
                    clientPool.submit { handleClient(socket) }
                } catch (_: Exception) {
                    if (!running) break
                }
            }
        }, "exclaim-http-accept").apply {
            isDaemon = true
            start()
        }
    }

    fun stop() {
        running = false
        runCatching { serverSocket.close() }
        clientPool.shutdownNow()
    }

    private fun handleClient(socket: Socket) {
        socket.use { sock ->
            sock.soTimeout = 30_000
            val input = BufferedInputStream(sock.getInputStream())
            val output = sock.getOutputStream()

            val requestLine = readLineAscii(input) ?: return
            val parts = requestLine.split(" ")
            if (parts.size < 2) return
            val method = parts[0].uppercase(Locale.ROOT)
            val rawTarget = parts[1]

            val headers = mutableMapOf<String, String>()
            while (true) {
                val line = readLineAscii(input) ?: break
                if (line.isEmpty()) break
                val colon = line.indexOf(':')
                if (colon > 0) {
                    headers[line.substring(0, colon).trim().lowercase(Locale.ROOT)] =
                        line.substring(colon + 1).trim()
                }
            }

            val queryIdx = rawTarget.indexOf('?')
            val path = if (queryIdx >= 0) rawTarget.substring(0, queryIdx) else rawTarget
            val query = if (queryIdx >= 0) rawTarget.substring(queryIdx + 1) else ""

            if (method == "POST" && path == "/api/library/upload") {
                val rawLen = headers["content-length"]?.toLongOrNull() ?: 0L
                val maxUpload = 250L * 1024L * 1024L
                if (rawLen <= 0L || rawLen > maxUpload) {
                    sendJson(output, 400, JSONObject().put("detail", "Tamaño de archivo no permitido."))
                    return
                }
                val contentType = headers["content-type"].orEmpty()
                if (contentType.contains("multipart/form-data", ignoreCase = true)) {
                    val boundary = contentType.substringAfter("boundary=", "").trim().trim('"')
                    val uploadData = readExactBytes(input, rawLen.toInt())
                    val extracted = extractMultipartFile(uploadData, boundary)
                    if (extracted == null) {
                        sendJson(output, 400, JSONObject().put("detail", "No se recibió el archivo multipart."))
                        return
                    }
                    try {
                        val saved = library.saveImportedFile(extracted.first, extracted.second.inputStream(), extracted.second.size.toLong())
                        sendJson(output, 200, JSONObject().put("item", saved))
                    } catch (exc: Exception) {
                        sendJson(output, 400, JSONObject().put("detail", exc.message ?: "Error al importar archivo."))
                    }
                } else {
                    val rawName = URLDecoder.decode(headers["x-filename"] ?: "pista.mp3", "UTF-8")
                    try {
                        val saved = library.saveImportedFile(rawName, input, rawLen)
                        sendJson(output, 200, JSONObject().put("item", saved))
                    } catch (exc: Exception) {
                        sendJson(output, 400, JSONObject().put("detail", exc.message ?: "Error al importar archivo."))
                    }
                }
                return
            }

            val contentLength = headers["content-length"]?.toIntOrNull()?.coerceIn(0, 8 * 1024 * 1024) ?: 0
            val bodyBytes = if (contentLength > 0) readExactBytes(input, contentLength) else ByteArray(0)

            try {
                route(method, path, query, headers, bodyBytes, sock, output)
            } catch (exc: Exception) {
                sendJson(output, 500, JSONObject().put("detail", exc.message ?: "Error interno del servidor."))
            }
        }
    }

    private fun route(
        method: String,
        path: String,
        query: String,
        headers: Map<String, String>,
        bodyBytes: ByteArray,
        socket: Socket,
        output: OutputStream,
    ) {
        if (method == "GET" && path == "/") {
            serveAsset(output, "static/index.html", "text/html; charset=utf-8")
            return
        }
        if (method == "GET" && path.startsWith("/static/")) {
            val rel = path.removePrefix("/static/")
            if (rel.isEmpty() || ".." in rel || rel.contains('\\')) {
                sendJson(output, 404, JSONObject().put("detail", "No encontrado."))
                return
            }
            val mime = when {
                rel.endsWith(".css") -> "text/css; charset=utf-8"
                rel.endsWith(".js") -> "application/javascript; charset=utf-8"
                rel.endsWith(".png") -> "image/png"
                rel.endsWith(".html") -> "text/html; charset=utf-8"
                else -> "application/octet-stream"
            }
            serveAsset(output, "static/$rel", mime)
            return
        }

        if (method == "GET" && path == "/api/health") {
            val status = runBlocking { withTimeoutOrNull(2000L) { app.ensureEngineReady() } }
            val ready = status?.ready == true
            sendJson(output, 200, JSONObject().put("status", "ok").put("tools", buildToolsJson(ready)))
            return
        }

        if (method == "GET" && path == "/api/app-info") {
            val status = runBlocking { withTimeoutOrNull(2500L) { app.ensureEngineReady() } }
            val ready = status?.ready == true
            val theme = prefs.getString("theme", "dark") ?: "dark"
            val preferYtm = prefs.getBoolean("prefer_ytmusic_audio", true)
            val cookiesFile = File(app.filesDir, "cookies.txt")
            val cookiesStatus = JSONObject()
                .put("active", cookiesFile.isFile)
                .put("source", if (cookiesFile.isFile) "file" else "none")
                .put("detail", if (cookiesFile.isFile) cookiesFile.name else JSONObject.NULL)
                .put("cookies_file", if (cookiesFile.isFile) cookiesFile.name else "")
                .put("cookies_browser", "")
            val payload = JSONObject().apply {
                put("name", "!Download")
                put("developer", "Juan Corporation")
                put("version", BuildConfig.VERSION_NAME)
                put("platform", "android")
                put("desktop_mode", true)
                put("frozen", true)
                put("can_self_update", true)
                put("github_repo", AppUpdater.GITHUB_REPO)
                put("download_dir", "Download/!Download")
                put(
                    "settings",
                    JSONObject()
                        .put("theme", theme)
                        .put("download_dir", "Download/!Download")
                        .put("prefer_ytmusic_audio", preferYtm)
                        .put("cookies_file", if (cookiesFile.isFile) cookiesFile.name else "")
                        .put("cookies_browser", ""),
                )
                put("cookies_status", cookiesStatus)
                put("tools", buildToolsJson(ready))
            }
            sendJson(output, 200, payload)
            return
        }

        if (method == "POST" && path == "/api/settings") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val theme = req.optString("theme", "").trim()
            val editor = prefs.edit()
            if (theme in setOf("dark", "light", "amoled", "system")) {
                editor.putString("theme", theme)
            }
            if (req.has("prefer_ytmusic_audio")) {
                editor.putBoolean("prefer_ytmusic_audio", req.optBoolean("prefer_ytmusic_audio", true))
            }
            editor.apply()
            val currentTheme = prefs.getString("theme", "dark") ?: "dark"
            val preferYtm = prefs.getBoolean("prefer_ytmusic_audio", true)
            val cookiesFile = File(app.filesDir, "cookies.txt")
            val cookiesStatus = JSONObject()
                .put("active", cookiesFile.isFile)
                .put("source", if (cookiesFile.isFile) "file" else "none")
                .put("detail", if (cookiesFile.isFile) cookiesFile.name else JSONObject.NULL)
            val resp = JSONObject()
                .put(
                    "settings",
                    JSONObject()
                        .put("theme", currentTheme)
                        .put("download_dir", "Download/!Download")
                        .put("prefer_ytmusic_audio", preferYtm)
                        .put("cookies_file", if (cookiesFile.isFile) cookiesFile.name else ""),
                )
                .put("cookies_status", cookiesStatus)
                .put("download_dir", "Download/!Download")
            sendJson(output, 200, resp)
            return
        }

        if (method == "POST" && path == "/api/settings/cookies/upload") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val content = req.optString("content", "")
            if (content.isBlank()) {
                sendJson(output, 400, JSONObject().put("detail", "El archivo cookies.txt está vacío."))
                return
            }
            val cookiesFile = File(app.filesDir, "cookies.txt")
            cookiesFile.writeText(content, Charsets.UTF_8)
            val cookiesStatus = JSONObject()
                .put("active", true)
                .put("source", "file")
                .put("detail", cookiesFile.name)
            sendJson(
                output,
                200,
                JSONObject()
                    .put("ok", true)
                    .put("cookies_status", cookiesStatus)
                    .put(
                        "settings",
                        JSONObject()
                            .put("theme", prefs.getString("theme", "dark") ?: "dark")
                            .put("prefer_ytmusic_audio", prefs.getBoolean("prefer_ytmusic_audio", true))
                            .put("cookies_file", cookiesFile.name),
                    )
                    .put("message", "Archivo cookies.txt guardado correctamente."),
            )
            return
        }

        if (method == "POST" && path == "/api/settings/cookies/clear") {
            val cookiesFile = File(app.filesDir, "cookies.txt")
            if (cookiesFile.isFile) cookiesFile.delete()
            sendJson(
                output,
                200,
                JSONObject()
                    .put("ok", true)
                    .put(
                        "cookies_status",
                        JSONObject()
                            .put("active", false)
                            .put("source", "none")
                            .put("detail", JSONObject.NULL),
                    )
                    .put(
                        "settings",
                        JSONObject()
                            .put("theme", prefs.getString("theme", "dark") ?: "dark")
                            .put("prefer_ytmusic_audio", prefs.getBoolean("prefer_ytmusic_audio", true))
                            .put("cookies_file", ""),
                    )
                    .put("message", "Cookies eliminadas correctamente."),
            )
            return
        }

        if (method == "POST" && path == "/api/settings/cookies/test") {
            val cookiesFile = File(app.filesDir, "cookies.txt")
            if (!cookiesFile.isFile) {
                sendJson(
                    output,
                    200,
                    JSONObject()
                        .put("ok", false)
                        .put("premium_detected", false)
                        .put("max_audio_abr", 0)
                        .put("source", "none")
                        .put("message", "No hay archivo cookies.txt cargado."),
                )
                return
            }
            val result = runCatching {
                val request = com.yausername.youtubedl_android.YoutubeDLRequest("https://music.youtube.com/watch?v=FXovf5dsRTw").apply {
                    addOption("--dump-single-json")
                    addOption("--no-warnings")
                    addOption("--skip-download")
                    addOption("--socket-timeout", "15")
                    addOption("--cookies", cookiesFile.absolutePath)
                }
                val out = com.yausername.youtubedl_android.YoutubeDL.getInstance().execute(request)
                val info = JSONObject(out.out)
                val formats = info.optJSONArray("formats") ?: org.json.JSONArray()
                var has141 = false
                var maxAbr = 0
                for (i in 0 until formats.length()) {
                    val f = formats.optJSONObject(i) ?: continue
                    if (f.optString("format_id") == "141") has141 = true
                    if (f.optString("vcodec", "none") == "none" && f.optString("acodec", "none") != "none") {
                        val abr = kotlin.math.round(f.optDouble("abr", 0.0)).toInt()
                        if (abr > maxAbr) maxAbr = abr
                    }
                }
                val premium = has141 || maxAbr >= 200
                JSONObject()
                    .put("ok", true)
                    .put("premium_detected", premium)
                    .put("max_audio_abr", maxAbr)
                    .put("source", "file")
                    .put(
                        "message",
                        if (premium) "¡Sesión Premium activa! Audio máximo detectado: $maxAbr kbps."
                        else "Cookies válidas, sin stream Premium 256k (máximo: ~$maxAbr kbps).",
                    )
            }.getOrElse { exc ->
                JSONObject()
                    .put("ok", false)
                    .put("premium_detected", false)
                    .put("max_audio_abr", 0)
                    .put("source", "file")
                    .put("message", "No se pudo verificar la sesión: ${exc.message}")
            }
            sendJson(output, 200, result)
            return
        }

        if (method == "POST" && path == "/api/info") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val url = try {
                MediaParser.validateUrl(req.optString("url", ""))
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
                return
            }
            val playlistMode = req.optString("playlist_mode", "auto").ifBlank { "auto" }
            val canToggle = MediaParser.urlHasVideoAndList(url)
            val wantsPlaylist = MediaParser.shouldExtractPlaylist(url, playlistMode)

            val engineStatus = runBlocking { app.ensureEngineReady() }
            if (!engineStatus.ready) {
                sendJson(output, 503, JSONObject().put("detail", engineStatus.error ?: "Inicializando motor multimedia..."))
                return
            }

            try {
                val ydlReq = YoutubeDLRequest(url).apply {
                    addOption("--dump-single-json")
                    if (wantsPlaylist) {
                        addOption("--flat-playlist")
                        addOption("--yes-playlist")
                        addOption("--playlist-end", "200")
                        addOption("--ignore-errors")
                    } else {
                        addOption("--no-playlist")
                        addOption("--playlist-items", "1")
                    }
                    addOption("--skip-download")
                    addOption("--no-warnings")
                    addOption("--socket-timeout", "25")
                }
                val resp = YoutubeDL.getInstance().execute(ydlReq)
                val infoJson = MediaParser.parseMediaInfoJson(url, resp.out, canToggle, playlistMode)
                sendJson(output, 200, infoJson)
            } catch (exc: Exception) {
                sendJson(output, 422, JSONObject().put("detail", MediaParser.translateYtDlpError(exc.message)))
            }
            return
        }

        if (method == "GET" && path == "/api/thumbnail") {
            handleThumbnail(query, output)
            return
        }

        if (method == "POST" && path == "/api/downloads") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val url = try {
                MediaParser.validateUrl(req.optString("url", ""))
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
                return
            }

            val height = if (req.has("height") && !req.isNull("height")) req.optInt("height") else null
            val isPlaylist = req.optBoolean("is_playlist", false)
            val playlistItemsJson = req.optJSONArray("playlist_items")
            val playlistItems = if (playlistItemsJson != null) {
                (0 until playlistItemsJson.length())
                    .mapNotNull { idx -> playlistItemsJson.optInt(idx, -1).takeIf { it in 1..1000 } }
                    .distinct()
                    .sorted()
            } else {
                null
            }
            val playlistUrlsJson = req.optJSONArray("playlist_urls")
            val playlistUrls = if (playlistUrlsJson != null) {
                (0 until playlistUrlsJson.length()).mapNotNull { idx ->
                    val obj = playlistUrlsJson.optJSONObject(idx) ?: return@mapNotNull null
                    val u = obj.optString("url", "").trim()
                    if (u.isBlank()) null else (u to obj.optString("title", "").ifBlank { null })
                }.takeIf { it.isNotEmpty() }
            } else {
                null
            }
            val jobReq = DownloadManagerEngine.JobRequest(
                url = url,
                mode = req.optString("mode", "video"),
                height = height,
                container = req.optString("container", "mp4"),
                audioFormat = req.optString("audio_format", "mp3"),
                audioBitrate = req.optInt("audio_bitrate", 192),
                embedMetadata = req.optBoolean("embed_metadata", true),
                titleHint = req.optString("title_hint", "").ifBlank { null },
                isPlaylist = isPlaylist,
                playlistItems = playlistItems,
                preferYtmAudio = req.optBoolean("prefer_ytmusic_audio", prefs.getBoolean("prefer_ytmusic_audio", true)),
                playlistUrls = playlistUrls,
            )
            val job = engine.createJob(jobReq)
            sendJson(output, 200, job.toJson())
            return
        }

        if (method == "GET" && path == "/api/downloads") {
            sendBytes(output, 200, "application/json; charset=utf-8", engine.listRecentJobs().toString().toByteArray())
            return
        }

        if (method == "GET" && path.startsWith("/api/downloads/") && path.endsWith("/events")) {
            val jobId = path.removePrefix("/api/downloads/").removeSuffix("/events")
            handleSse(jobId, socket, output)
            return
        }

        if (method == "POST" && path.startsWith("/api/downloads/") && path.endsWith("/cancel")) {
            val jobId = path.removePrefix("/api/downloads/").removeSuffix("/cancel")
            val job = engine.cancelJob(jobId)
            if (job == null) {
                sendJson(output, 404, JSONObject().put("detail", "Descarga no encontrada."))
            } else {
                sendJson(output, 200, job.toJson())
            }
            return
        }

        if (method == "GET" && path.startsWith("/api/downloads/")) {
            val jobId = path.removePrefix("/api/downloads/")
            val job = engine.getJob(jobId)
            if (job == null) {
                sendJson(output, 404, JSONObject().put("detail", "Descarga no encontrada."))
            } else {
                sendJson(output, 200, job.toJson())
            }
            return
        }

        if (method == "GET" && path == "/api/updates/check") {
            sendJson(output, 200, AppUpdater.checkAppUpdate())
            return
        }

        if (method == "POST" && path == "/api/updates/engine") {
            val res = runBlocking { AppUpdater.updateEngine(app) }
            sendJson(output, 200, res)
            return
        }

        if (method == "POST" && path == "/api/updates/app") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val assetUrl = req.optString("asset_url", "")
            val assetName = req.optString("asset_name", "")
            try {
                val res = AppUpdater.downloadAndInstallApk(app, assetUrl, assetName)
                sendJson(output, 200, res)
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
            } catch (exc: Exception) {
                sendJson(output, 502, JSONObject().put("detail", "No se pudo descargar la actualización: ${exc.message}"))
            }
            return
        }

        if (method == "POST" && path == "/api/system/open-file") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val opened = engine.openSavedFile(req.optString("path", ""))
            if (opened) {
                sendJson(output, 200, JSONObject().put("opened", true))
            } else {
                sendJson(output, 404, JSONObject().put("detail", "No se encontró el archivo para abrir."))
            }
            return
        }

        if (method == "POST" && path == "/api/system/open-folder") {
            val opened = engine.openDownloadsFolder()
            sendJson(output, 200, JSONObject().put("opened", opened))
            return
        }

        if (method == "GET" && path == "/api/library/files") {
            val scope = parseQueryParam(query, "scope") ?: "all"
            val hasPerm = MainActivity.currentActivity?.get()?.hasMediaReadPermission() ?: true
            sendJson(
                output,
                200,
                JSONObject()
                    .put("items", library.scanLibrary(scope))
                    .put("download_dir", "Download/!Download")
                    .put("media_permission_granted", hasPerm),
            )
            return
        }

        if (method == "GET" && path == "/api/library/stream") {
            val targetPath = parseQueryParam(query, "path") ?: ""
            try {
                library.streamMedia(targetPath, headers["range"], output)
            } catch (_: java.io.FileNotFoundException) {
                sendJson(output, 404, JSONObject().put("detail", "Archivo no encontrado."))
            } catch (exc: Exception) {
                sendJson(output, 500, JSONObject().put("detail", exc.message ?: "Error al reproducir."))
            }
            return
        }

        if (method == "GET" && path == "/api/library/cover") {
            val targetPath = parseQueryParam(query, "path") ?: ""
            val cover = library.extractCoverBytes(targetPath)
            if (cover == null) {
                sendJson(output, 404, JSONObject().put("detail", "Sin carátula embebida."))
            } else {
                sendBytes(output, 200, cover.second, cover.first, mapOf("Cache-Control" to "no-cache"))
            }
            return
        }

        if (method == "POST" && path == "/api/library/metadata/auto") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            val q = req.optString("query", "")
            val limit = req.optInt("limit", 6)
            try {
                sendJson(output, 200, JSONObject().put("results", library.lookupMetadataOnline(q, limit)))
            } catch (exc: Exception) {
                sendJson(output, 502, JSONObject().put("detail", "No se pudo consultar metadatos: ${exc.message}"))
            }
            return
        }

        if (method == "POST" && path == "/api/library/metadata/apply") {
            runBlocking { withTimeoutOrNull(8000L) { app.ensureEngineReady() } }
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            try {
                val updated = library.applyMetadata(req)
                sendJson(output, 200, JSONObject().put("item", updated))
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
            } catch (exc: Exception) {
                sendJson(output, 500, JSONObject().put("detail", exc.message ?: "No se pudieron aplicar metadatos."))
            }
            return
        }

        if (method == "GET" && path == "/api/library/playlists") {
            sendJson(output, 200, JSONObject().put("playlists", library.listPlaylists()))
            return
        }

        if (method == "POST" && path == "/api/library/playlists") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            try {
                sendJson(output, 200, JSONObject().put("playlist", library.createPlaylist(req)))
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
            }
            return
        }

        if (method == "PUT" && path.startsWith("/api/library/playlists/")) {
            val id = path.removePrefix("/api/library/playlists/")
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            try {
                val updated = library.updatePlaylist(id, req)
                if (updated == null) {
                    sendJson(output, 404, JSONObject().put("detail", "Lista no encontrada."))
                } else {
                    sendJson(output, 200, JSONObject().put("playlist", updated))
                }
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
            }
            return
        }

        if (method == "DELETE" && path.startsWith("/api/library/playlists/")) {
            val id = path.removePrefix("/api/library/playlists/")
            if (library.deletePlaylist(id)) {
                sendJson(output, 200, JSONObject().put("deleted", true))
            } else {
                sendJson(output, 404, JSONObject().put("detail", "Lista no encontrada."))
            }
            return
        }

        if (method == "GET" && path == "/api/library/lyrics") {
            val targetPath = parseQueryParam(query, "path") ?: ""
            sendJson(output, 200, library.getTrackLyrics(targetPath))
            return
        }

        if (method == "POST" && path == "/api/library/lyrics") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            try {
                sendJson(output, 200, library.saveTrackLyrics(req.optString("path", ""), req.optString("lyrics", "")))
            } catch (exc: IllegalArgumentException) {
                sendJson(output, 400, JSONObject().put("detail", exc.message))
            }
            return
        }

        if (method == "POST" && path == "/api/library/lyrics/auto") {
            val req = JSONObject(bodyBytes.toString(StandardCharsets.UTF_8))
            try {
                val results = library.lookupLyricsOnline(
                    req.optString("query", ""),
                    req.optString("artist", ""),
                    req.optString("title", ""),
                    req.optString("album", ""),
                )
                sendJson(output, 200, JSONObject().put("results", results))
            } catch (exc: Exception) {
                sendJson(output, 502, JSONObject().put("detail", "No se pudo buscar la letra: ${exc.message}"))
            }
            return
        }

        sendJson(output, 404, JSONObject().put("detail", "Ruta no encontrada."))
    }

    private fun buildToolsJson(ready: Boolean): JSONObject {
        val ytdlpVer = if (ready) runCatching { YoutubeDL.getInstance().version(app) }.getOrNull() else null
        return JSONObject().apply {
            put(
                "yt_dlp",
                JSONObject()
                    .put("available", ready)
                    .put("version", ytdlpVer ?: if (ready) "Listo" else JSONObject.NULL)
                    .put("using_override", false),
            )
            put(
                "ffmpeg",
                JSONObject()
                    .put("available", ready)
                    .put("version", if (ready) "FFmpeg Android (${Build.SUPPORTED_ABIS.firstOrNull() ?: "arm64"})" else JSONObject.NULL),
            )
            put(
                "ffprobe",
                JSONObject()
                    .put("available", ready)
                    .put("version", if (ready) "Integrado" else JSONObject.NULL),
            )
            put(
                "deno",
                JSONObject()
                    .put("available", ready)
                    .put("version", if (ready) "Motor Python nativo" else JSONObject.NULL),
            )
        }
    }

    private fun handleThumbnail(query: String, output: OutputStream) {
        val rawUrl = parseQueryParam(query, "url")
        val cleaned = try {
            MediaParser.validateUrl(rawUrl ?: "")
        } catch (exc: IllegalArgumentException) {
            sendJson(output, 400, JSONObject().put("detail", exc.message))
            return
        }

        val conn = (URL(cleaned).openConnection() as HttpURLConnection).apply {
            instanceFollowRedirects = true
            connectTimeout = 10_000
            readTimeout = 10_000
            setRequestProperty(
                "User-Agent",
                "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            )
        }
        if (conn.responseCode !in 200..299) {
            sendJson(output, 502, JSONObject().put("detail", "No se pudo descargar la miniatura."))
            return
        }

        val contentType = conn.contentType?.substringBefore(';')?.trim()?.lowercase(Locale.ROOT).orEmpty()
        if (!contentType.startsWith("image/")) {
            sendJson(output, 415, JSONObject().put("detail", "Imagen no válida."))
            return
        }

        val bytes = conn.inputStream.use { input ->
            val buf = ByteArrayOutputStream()
            val tmp = ByteArray(8192)
            var total = 0
            while (true) {
                val read = input.read(tmp)
                if (read <= 0) break
                total += read
                if (total > 5 * 1024 * 1024) {
                    sendJson(output, 413, JSONObject().put("detail", "Miniatura demasiado grande."))
                    return
                }
                buf.write(tmp, 0, read)
            }
            buf.toByteArray()
        }

        sendBytes(
            output,
            200,
            contentType,
            bytes,
            extraHeaders = mapOf("Cache-Control" to "public, max-age=3600"),
        )
    }

    private fun handleSse(jobId: String, socket: Socket, output: OutputStream) {
        val sub = engine.subscribe(jobId)
        if (sub == null) {
            sendJson(output, 404, JSONObject().put("detail", "Descarga no encontrada."))
            return
        }
        val (queue, initial) = sub
        socket.soTimeout = 0

        val header = buildString {
            append("HTTP/1.1 200 OK\r\n")
            append("Content-Type: text/event-stream; charset=utf-8\r\n")
            append("Cache-Control: no-cache\r\n")
            append("Connection: close\r\n\r\n")
        }
        output.write(header.toByteArray(StandardCharsets.UTF_8))
        output.write("data: ${initial}\n\n".toByteArray(StandardCharsets.UTF_8))
        output.flush()

        if (initial.optString("status") in DownloadManagerEngine.TERMINAL_STATUSES) {
            return
        }

        try {
            while (running) {
                val frame = queue.poll(15, TimeUnit.SECONDS)
                if (frame == null) {
                    output.write(": ping\n\n".toByteArray(StandardCharsets.UTF_8))
                    output.flush()
                    continue
                }
                output.write("data: $frame\n\n".toByteArray(StandardCharsets.UTF_8))
                output.flush()
                val status = runCatching { JSONObject(frame).optString("status") }.getOrDefault("")
                if (status in DownloadManagerEngine.TERMINAL_STATUSES) {
                    break
                }
            }
        } catch (_: IOException) {
            // Client disconnected
        } finally {
            engine.unsubscribe(jobId, queue)
        }
    }

    private fun serveAsset(output: OutputStream, assetPath: String, contentType: String) {
        val bytes = try {
            app.assets.open(assetPath).use { it.readBytes() }
        } catch (_: IOException) {
            sendJson(output, 404, JSONObject().put("detail", "Recurso no encontrado."))
            return
        }
        sendBytes(output, 200, contentType, bytes)
    }

    private fun sendJson(output: OutputStream, status: Int, json: JSONObject) {
        sendBytes(output, status, "application/json; charset=utf-8", json.toString().toByteArray(StandardCharsets.UTF_8))
    }

    private fun sendBytes(
        output: OutputStream,
        status: Int,
        contentType: String,
        body: ByteArray,
        extraHeaders: Map<String, String> = emptyMap(),
    ) {
        val reason = when (status) {
            200 -> "OK"
            400 -> "Bad Request"
            403 -> "Forbidden"
            404 -> "Not Found"
            413 -> "Payload Too Large"
            415 -> "Unsupported Media Type"
            422 -> "Unprocessable Entity"
            502 -> "Bad Gateway"
            503 -> "Service Unavailable"
            else -> "Internal Server Error"
        }
        val headers = buildString {
            append("HTTP/1.1 $status $reason\r\n")
            append("Content-Type: $contentType\r\n")
            append("Content-Length: ${body.size}\r\n")
            append("X-Content-Type-Options: nosniff\r\n")
            extraHeaders.forEach { (k, v) -> append("$k: $v\r\n") }
            append("Connection: close\r\n\r\n")
        }
        output.write(headers.toByteArray(StandardCharsets.UTF_8))
        output.write(body)
        output.flush()
    }

    private fun parseQueryParam(query: String, key: String): String? {
        if (query.isBlank()) return null
        for (pair in query.split("&")) {
            val eq = pair.indexOf('=')
            if (eq <= 0) continue
            val k = URLDecoder.decode(pair.substring(0, eq), "UTF-8")
            if (k == key) {
                return URLDecoder.decode(pair.substring(eq + 1), "UTF-8")
            }
        }
        return null
    }

    private fun extractMultipartFile(data: ByteArray, boundary: String): Pair<String, ByteArray>? {
        if (boundary.isBlank()) return null
        val marker = "--$boundary".toByteArray(StandardCharsets.US_ASCII)
        val sep = "\r\n\r\n".toByteArray(StandardCharsets.US_ASCII)
        var pos = indexOfBytes(data, marker, 0)
        while (pos >= 0) {
            val headerStart = pos + marker.size + 2
            if (headerStart >= data.size) break
            val headerEnd = indexOfBytes(data, sep, headerStart)
            if (headerEnd < 0) break
            val headerStr = String(data, headerStart, headerEnd - headerStart, StandardCharsets.UTF_8)
            val bodyStart = headerEnd + sep.size
            val nextMarker = indexOfBytes(data, marker, bodyStart)
            if (nextMarker < 0) break
            val bodyEnd = (nextMarker - 2).coerceAtLeast(bodyStart)
            val match = Regex("""filename="([^"]+)"""").find(headerStr)
            if (match != null) {
                val name = match.groupValues[1]
                return name to data.copyOfRange(bodyStart, bodyEnd)
            }
            pos = nextMarker
        }
        return null
    }

    private fun indexOfBytes(haystack: ByteArray, needle: ByteArray, fromIndex: Int): Int {
        if (needle.isEmpty()) return fromIndex
        outer@ for (i in fromIndex..(haystack.size - needle.size)) {
            for (j in needle.indices) {
                if (haystack[i + j] != needle[j]) continue@outer
            }
            return i
        }
        return -1
    }

    private fun readLineAscii(input: InputStream): String? {
        val buf = ByteArrayOutputStream()
        var b = input.read()
        if (b == -1) return null
        while (b != -1 && b != '\n'.code) {
            if (b != '\r'.code) {
                buf.write(b)
            }
            b = input.read()
        }
        return buf.toString(StandardCharsets.US_ASCII.name())
    }

    private fun readExactBytes(input: InputStream, length: Int): ByteArray {
        val out = ByteArray(length)
        var offset = 0
        while (offset < length) {
            val read = input.read(out, offset, length - offset)
            if (read <= 0) break
            offset += read
        }
        return if (offset == length) out else out.copyOf(offset)
    }
}
