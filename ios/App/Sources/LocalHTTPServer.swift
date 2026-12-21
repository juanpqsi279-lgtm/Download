import Foundation
import Network
import YTDLP

final class LocalHTTPServer {
    private let engine: DownloadManagerEngine
    private let library = MediaLibraryManager()
    private let onOpenShareSheet: (URL) -> Void
    private let onOpenStoreInstall: (_ sideStoreUrl: String, _ altStoreUrl: String) -> String?
    private var listener: NWListener?
    private let queue = DispatchQueue(label: "com.juancorporation.exclaimdownload.http", qos: .userInitiated)
    private(set) var port: UInt16 = 0

    init(
        engine: DownloadManagerEngine,
        onOpenShareSheet: @escaping (URL) -> Void,
        onOpenStoreInstall: @escaping (_ sideStoreUrl: String, _ altStoreUrl: String) -> String?
    ) {
        self.engine = engine
        self.onOpenShareSheet = onOpenShareSheet
        self.onOpenStoreInstall = onOpenStoreInstall
    }

    func start() throws -> UInt16 {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        let listener = try NWListener(using: params)
        self.listener = listener

        let readySem = DispatchSemaphore(value: 0)
        var startError: Error?

        listener.stateUpdateHandler = { [weak self] state in
            switch state {
            case .ready:
                self?.port = listener.port?.rawValue ?? 0
                readySem.signal()
            case .failed(let err):
                startError = err
                readySem.signal()
            default:
                break
            }
        }

        listener.newConnectionHandler = { [weak self] conn in
            self?.handleConnection(conn)
        }

        listener.start(queue: queue)
        readySem.wait()
        if let startError {
            throw startError
        }
        return port
    }

    func stop() {
        listener?.cancel()
        listener = nil
    }

    private func handleConnection(_ conn: NWConnection) {
        conn.start(queue: queue)
        receiveRequest(on: conn, buffer: Data())
    }

    private func receiveRequest(on conn: NWConnection, buffer: Data) {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, isComplete, error in
            guard let self else { return }
            if let error {
                conn.cancel()
                _ = error
                return
            }
            var acc = buffer
            if let data { acc.append(data) }

            let sep = Data("\r\n\r\n".utf8)
            if let headerRange = acc.range(of: sep) {
                let headerData = acc.subdata(in: 0..<headerRange.lowerBound)
                let bodyStart = headerRange.upperBound
                let headerText = String(decoding: headerData, as: UTF8.self)
                let lines = headerText.components(separatedBy: "\r\n")
                let firstParts = (lines.first ?? "").split(separator: " ")
                let method = firstParts.first.map { String($0).uppercased() } ?? "GET"
                let target = firstParts.count > 1 ? String(firstParts[1]) : "/"

                var headers: [String: String] = [:]
                for line in lines.dropFirst() {
                    if let colon = line.firstIndex(of: ":") {
                        let k = line[..<colon].trimmingCharacters(in: .whitespaces).lowercased()
                        let v = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
                        headers[k] = v
                    }
                }
                let contentLength = Int(headers["content-length"] ?? "0") ?? 0

                let availableBody = acc.count - bodyStart
                if availableBody >= contentLength {
                    let bodyData = contentLength > 0
                        ? acc.subdata(in: bodyStart..<(bodyStart + contentLength))
                        : Data()
                    DispatchQueue.global(qos: .userInitiated).async {
                        self.dispatch(method: method, rawTarget: target, headers: headers, body: bodyData, conn: conn)
                    }
                    return
                }
            }

            if isComplete {
                conn.cancel()
                return
            }
            self.receiveRequest(on: conn, buffer: acc)
        }
    }

    private func dispatch(method: String, rawTarget: String, headers: [String: String], body: Data, conn: NWConnection) {
        let qIdx = rawTarget.firstIndex(of: "?")
        let path = qIdx.map { String(rawTarget[..<$0]) } ?? rawTarget
        let query = qIdx.map { String(rawTarget[rawTarget.index(after: $0)...]) } ?? ""

        if method == "GET" && path == "/" {
            serveWebAsset("static/index.html", mime: "text/html; charset=utf-8", conn: conn)
            return
        }
        if method == "GET" && path.hasPrefix("/static/") {
            let rel = String(path.dropFirst("/static/".count))
            if rel.isEmpty || rel.contains("..") || rel.contains("\\") {
                sendJson(conn, status: 404, dict: ["detail": "No encontrado."])
                return
            }
            let mime: String
            if rel.hasSuffix(".css") { mime = "text/css; charset=utf-8" }
            else if rel.hasSuffix(".js") { mime = "application/javascript; charset=utf-8" }
            else if rel.hasSuffix(".png") { mime = "image/png" }
            else if rel.hasSuffix(".webmanifest") { mime = "application/manifest+json; charset=utf-8" }
            else if rel.hasSuffix(".html") { mime = "text/html; charset=utf-8" }
            else { mime = "application/octet-stream" }
            serveWebAsset("static/\(rel)", mime: mime, conn: conn)
            return
        }

        if method == "GET" && path == "/api/health" {
            sendJson(conn, status: 200, dict: ["status": "ok", "tools": AppUpdater.runtimeToolsJson()])
            return
        }

        if method == "GET" && path == "/api/app-info" {
            let defaults = UserDefaults.standard
            let theme = defaults.string(forKey: "exclaim_theme") ?? "dark"
            let preferYtm = defaults.object(forKey: "exclaim_prefer_ytm") as? Bool ?? true
            let cookiesURL = DownloadManagerEngine.managedCookiesURL()
            let hasCookies = FileManager.default.fileExists(atPath: cookiesURL.path)
            let cookiesStatus: [String: Any] = [
                "active": hasCookies,
                "source": hasCookies ? "file" : "none",
                "detail": hasCookies ? cookiesURL.lastPathComponent : NSNull(),
                "cookies_file": hasCookies ? cookiesURL.lastPathComponent : "",
                "cookies_browser": "",
            ]
            let payload: [String: Any] = [
                "name": "!Download",
                "developer": "Juan Corporation",
                "version": AppUpdater.appVersion(),
                "platform": "ios",
                "desktop_mode": true,
                "frozen": true,
                "can_self_update": true,
                "github_repo": AppUpdater.githubRepo,
                "download_dir": "Archivos/!Download",
                "settings": [
                    "theme": theme,
                    "download_dir": "Archivos/!Download",
                    "prefer_ytmusic_audio": preferYtm,
                    "cookies_file": hasCookies ? cookiesURL.lastPathComponent : "",
                    "cookies_browser": "",
                ],
                "cookies_status": cookiesStatus,
                "tools": AppUpdater.runtimeToolsJson(),
            ]
            sendJson(conn, status: 200, dict: payload)
            return
        }

        if method == "POST" && path == "/api/settings" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let defaults = UserDefaults.standard
            if let theme = req["theme"] as? String, ["dark", "light", "amoled", "system"].contains(theme) {
                defaults.set(theme, forKey: "exclaim_theme")
            }
            if let prefer = req["prefer_ytmusic_audio"] as? Bool {
                defaults.set(prefer, forKey: "exclaim_prefer_ytm")
            }
            let current = defaults.string(forKey: "exclaim_theme") ?? "dark"
            let preferYtm = defaults.object(forKey: "exclaim_prefer_ytm") as? Bool ?? true
            let cookiesURL = DownloadManagerEngine.managedCookiesURL()
            let hasCookies = FileManager.default.fileExists(atPath: cookiesURL.path)
            let settingsDict: [String: Any] = [
                "theme": current,
                "download_dir": "Archivos/!Download",
                "prefer_ytmusic_audio": preferYtm,
                "cookies_file": hasCookies ? cookiesURL.lastPathComponent : "",
            ]
            let cookiesStatusDict: [String: Any] = [
                "active": hasCookies,
                "source": hasCookies ? "file" : "none",
                "detail": hasCookies ? cookiesURL.lastPathComponent : NSNull(),
            ]
            let payload: [String: Any] = [
                "settings": settingsDict,
                "cookies_status": cookiesStatusDict,
                "download_dir": "Archivos/!Download",
            ]
            sendJson(conn, status: 200, dict: payload)
            return
        }

        if method == "POST" && path == "/api/settings/cookies/upload" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let content = (req["content"] as? String) ?? ""
            guard !content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                sendJson(conn, status: 400, dict: ["detail": "El archivo cookies.txt está vacío."])
                return
            }
            let cookiesURL = DownloadManagerEngine.managedCookiesURL()
            do {
                try content.write(to: cookiesURL, atomically: true, encoding: .utf8)
            } catch {
                sendJson(conn, status: 500, dict: ["detail": "No se pudo guardar cookies.txt."])
                return
            }
            let defaults = UserDefaults.standard
            let cookiesStatusDict: [String: Any] = [
                "active": true,
                "source": "file",
                "detail": cookiesURL.lastPathComponent,
            ]
            let settingsDict: [String: Any] = [
                "theme": defaults.string(forKey: "exclaim_theme") ?? "dark",
                "prefer_ytmusic_audio": defaults.object(forKey: "exclaim_prefer_ytm") as? Bool ?? true,
                "cookies_file": cookiesURL.lastPathComponent,
            ]
            let payload: [String: Any] = [
                "ok": true,
                "cookies_status": cookiesStatusDict,
                "settings": settingsDict,
                "message": "Archivo cookies.txt guardado correctamente.",
            ]
            sendJson(conn, status: 200, dict: payload)
            return
        }

        if method == "POST" && path == "/api/settings/cookies/clear" {
            let cookiesURL = DownloadManagerEngine.managedCookiesURL()
            try? FileManager.default.removeItem(at: cookiesURL)
            let defaults = UserDefaults.standard
            let cookiesStatusDict: [String: Any] = [
                "active": false,
                "source": "none",
                "detail": NSNull(),
            ]
            let settingsDict: [String: Any] = [
                "theme": defaults.string(forKey: "exclaim_theme") ?? "dark",
                "prefer_ytmusic_audio": defaults.object(forKey: "exclaim_prefer_ytm") as? Bool ?? true,
                "cookies_file": "",
            ]
            let payload: [String: Any] = [
                "ok": true,
                "cookies_status": cookiesStatusDict,
                "settings": settingsDict,
                "message": "Cookies eliminadas correctamente.",
            ]
            sendJson(conn, status: 200, dict: payload)
            return
        }

        if method == "POST" && path == "/api/settings/cookies/test" {
            let cookiesURL = DownloadManagerEngine.managedCookiesURL()
            guard FileManager.default.fileExists(atPath: cookiesURL.path) else {
                sendJson(conn, status: 200, dict: [
                    "ok": false,
                    "premium_detected": false,
                    "max_audio_abr": 0,
                    "source": "none",
                    "message": "No hay archivo cookies.txt cargado.",
                ])
                return
            }
            var responseDict: [String: Any] = [
                "ok": false,
                "premium_detected": false,
                "max_audio_abr": 0,
                "source": "file",
                "message": "No se pudo verificar la sesión.",
            ]
            do {
                let out = try YTDLP.shared.run([
                    "--dump-single-json",
                    "--no-warnings",
                    "--skip-download",
                    "--socket-timeout", "15",
                    "--cookies", cookiesURL.path,
                    "https://music.youtube.com/watch?v=FXovf5dsRTw",
                ], id: "cookie_test_\(UUID().uuidString)") { _, _ in }
                if out.code == 0,
                   let data = out.stdout.data(using: .utf8),
                   let info = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
                    let formats = (info["formats"] as? [[String: Any]]) ?? []
                    var has141 = false
                    var maxAbr = 0
                    for f in formats {
                        if "\(f["format_id"] ?? "")" == "141" { has141 = true }
                        let vcodec = (f["vcodec"] as? String) ?? "none"
                        let acodec = (f["acodec"] as? String) ?? "none"
                        if vcodec == "none" && acodec != "none" {
                            let abr = Int((f["abr"] as? Double ?? 0.0).rounded())
                            if abr > maxAbr { maxAbr = abr }
                        }
                    }
                    let premium = has141 || maxAbr >= 200
                    responseDict = [
                        "ok": true,
                        "premium_detected": premium,
                        "max_audio_abr": maxAbr,
                        "source": "file",
                        "message": premium
                            ? "¡Sesión Premium activa! Audio máximo detectado: \(maxAbr) kbps."
                            : "Cookies válidas, sin stream Premium 256k (máximo: ~\(maxAbr) kbps).",
                    ]
                } else {
                    responseDict["message"] = out.errorMessage ?? "No se pudo verificar la sesión en YouTube Music."
                }
            } catch {
                responseDict["message"] = "Error verificando cookies: \(error.localizedDescription)"
            }
            sendJson(conn, status: 200, dict: responseDict)
            return
        }

        if method == "POST" && path == "/api/info" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let rawUrl = (req["url"] as? String) ?? ""
            let url: String
            do {
                url = try MediaParser.validateUrl(rawUrl)
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
                return
            }
            let playlistMode = (req["playlist_mode"] as? String) ?? "auto"
            let canToggle = MediaParser.urlHasVideoAndList(url)
            let wantsPlaylist = MediaParser.shouldExtractPlaylist(url, playlistMode: playlistMode)

            do {
                var args = ["--dump-single-json"]
                if wantsPlaylist {
                    args += ["--flat-playlist", "--yes-playlist", "--playlist-end", "200", "--ignore-errors"]
                } else {
                    args += ["--no-playlist", "--playlist-items", "1"]
                }
                args += ["--skip-download", "--no-warnings", "--socket-timeout", "25", url]
                let out = try YTDLP.shared.run(args)
                guard out.code == 0 else {
                    sendJson(conn, status: 422, dict: ["detail": MediaParser.translateYtDlpError(out.errorMessage ?? out.stderr)])
                    return
                }
                let info = try MediaParser.parseMediaInfoJson(
                    rawUrl: url,
                    rawJson: out.stdout,
                    canTogglePlaylist: canToggle,
                    playlistMode: playlistMode
                )
                sendJson(conn, status: 200, dict: info)
            } catch {
                sendJson(conn, status: 422, dict: ["detail": MediaParser.translateYtDlpError(error.localizedDescription)])
            }
            return
        }

        if method == "GET" && path == "/api/thumbnail" {
            handleThumbnail(query: query, conn: conn)
            return
        }

        if method == "POST" && path == "/api/downloads" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let rawUrl = (req["url"] as? String) ?? ""
            let url: String
            do {
                url = try MediaParser.validateUrl(rawUrl)
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
                return
            }

            let height = (req["height"] as? Int) ?? (req["height"] as? NSNumber)?.intValue
            let isPlaylist = (req["is_playlist"] as? Bool) ?? false
            let rawItems = req["playlist_items"] as? [Any]
            let playlistItems: [Int]? = rawItems.map { arr in
                Array(Set(arr.compactMap { ($0 as? Int) ?? ($0 as? NSNumber)?.intValue }.filter { $0 >= 1 && $0 <= 1000 })).sorted()
            }
            var playlistUrls: [Int: (url: String, title: String?)]?
            if let rawPlUrls = req["playlist_urls"] as? [[String: Any]], !rawPlUrls.isEmpty {
                var map: [Int: (url: String, title: String?)] = [:]
                for entry in rawPlUrls {
                    if let idx = (entry["index"] as? Int) ?? (entry["index"] as? NSNumber)?.intValue,
                       let u = entry["url"] as? String, !u.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        map[idx] = (url: u.trimmingCharacters(in: .whitespacesAndNewlines), title: entry["title"] as? String)
                    }
                }
                if !map.isEmpty { playlistUrls = map }
            }
            let defaultPrefer = UserDefaults.standard.object(forKey: "exclaim_prefer_ytm") as? Bool ?? true
            let jobReq = DownloadManagerEngine.JobRequest(
                url: url,
                mode: (req["mode"] as? String) ?? "video",
                height: height,
                container: (req["container"] as? String) ?? "mp4",
                audioFormat: (req["audio_format"] as? String) ?? "m4a",
                audioBitrate: (req["audio_bitrate"] as? Int) ?? 192,
                embedMetadata: (req["embed_metadata"] as? Bool) ?? true,
                titleHint: (req["title_hint"] as? String),
                isPlaylist: isPlaylist,
                playlistItems: playlistItems,
                preferYtmAudio: (req["prefer_ytmusic_audio"] as? Bool) ?? defaultPrefer,
                playlistUrls: playlistUrls
            )
            let job = engine.createJob(jobReq)
            sendJson(conn, status: 200, dict: job.toJsonDict())
            return
        }

        if method == "GET" && path == "/api/downloads" {
            let data = (try? JSONSerialization.data(withJSONObject: engine.listRecentJobs())) ?? Data("[]".utf8)
            sendBytes(conn, status: 200, mime: "application/json; charset=utf-8", data: data)
            return
        }

        if method == "GET" && path.hasPrefix("/api/downloads/") && path.hasSuffix("/events") {
            let jobId = String(path.dropFirst("/api/downloads/".count).dropLast("/events".count))
            handleSse(jobId: jobId, conn: conn)
            return
        }

        if method == "POST" && path.hasPrefix("/api/downloads/") && path.hasSuffix("/cancel") {
            let jobId = String(path.dropFirst("/api/downloads/".count).dropLast("/cancel".count))
            if let job = engine.cancelJob(jobId) {
                sendJson(conn, status: 200, dict: job)
            } else {
                sendJson(conn, status: 404, dict: ["detail": "Descarga no encontrada."])
            }
            return
        }

        if method == "GET" && path.hasPrefix("/api/downloads/") {
            let jobId = String(path.dropFirst("/api/downloads/".count))
            if let job = engine.getJob(jobId) {
                sendJson(conn, status: 200, dict: job)
            } else {
                sendJson(conn, status: 404, dict: ["detail": "Descarga no encontrada."])
            }
            return
        }

        if method == "GET" && path == "/api/updates/check" {
            sendJson(conn, status: 200, dict: AppUpdater.checkAppUpdate())
            return
        }

        if method == "POST" && path == "/api/updates/app" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let assetUrl = (req["asset_url"] as? String) ?? ""
            let assetName = (req["asset_name"] as? String) ?? ""
            do {
                let urls = try MediaParser.buildSideStoreInstallUrls(assetUrl: assetUrl, assetName: assetName)
                let installer = onOpenStoreInstall(urls.sideStoreUrl, urls.altStoreUrl)
                if installer == "sidestore" {
                    sendJson(conn, status: 200, dict: [
                        "started": true,
                        "installer": "sidestore",
                        "message": "Abriendo SideStore para descargar y firmar la actualización...",
                    ])
                } else if installer == "altstore" {
                    sendJson(conn, status: 200, dict: [
                        "started": true,
                        "installer": "altstore",
                        "message": "Abriendo AltStore para instalar la actualización...",
                    ])
                } else {
                    sendJson(conn, status: 200, dict: [
                        "started": false,
                        "permission_required": true,
                        "message": "No se detectó SideStore en este iPhone. Instala SideStore desde sidestore.io y añade la fuente automática de abajo para actualizar sin PC.",
                    ])
                }
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "POST" && path == "/api/updates/engine" {
            let versions = (try? YTDLP.shared.versions()) ?? [:]
            let ver = versions["yt_dlp"] ?? "2026.10.26"
            sendJson(conn, status: 200, dict: [
                "updated": false,
                "current_version": ver,
                "latest_version": ver,
                "restart_required": false,
                "message": "En iOS el motor yt-dlp (\(ver)) + JavaScriptCore viene integrado y se actualiza junto con la app.",
            ])
            return
        }

        if method == "POST" && path == "/api/system/open-file" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let pathStr = (req["path"] as? String) ?? ""
            if let fileURL = engine.resolveSavedFile(path: pathStr) {
                DispatchQueue.main.async { self.onOpenShareSheet(fileURL) }
                sendJson(conn, status: 200, dict: ["opened": true])
            } else {
                sendJson(conn, status: 404, dict: ["detail": "Archivo no encontrado."])
            }
            return
        }

        if method == "POST" && path == "/api/system/open-folder" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let pathStr = (req["path"] as? String) ?? ""
            let target = engine.resolveSavedFile(path: pathStr) ?? DownloadManagerEngine.documentsDownloadDir()
            DispatchQueue.main.async { self.onOpenShareSheet(target) }
            sendJson(conn, status: 200, dict: ["opened": true])
            return
        }

        if method == "GET" && path == "/api/library/files" {
            sendJson(conn, status: 200, dict: [
                "items": library.scanLibrary(),
                "download_dir": "Archivos/!Download",
            ])
            return
        }

        if method == "POST" && path == "/api/library/upload" {
            let contentType = headers["content-type"] ?? ""
            var fileName = (headers["x-filename"] ?? "pista.mp3").removingPercentEncoding ?? "pista.mp3"
            var fileData = body
            if contentType.lowercased().contains("multipart/form-data"),
               let bRange = contentType.range(of: "boundary=") {
                let boundary = String(contentType[bRange.upperBound...]).trimmingCharacters(in: CharacterSet(charactersIn: " \""))
                if let parsed = extractMultipartFile(data: body, boundary: boundary) {
                    fileName = parsed.0
                    fileData = parsed.1
                }
            }
            do {
                let item = try library.saveImportedFile(filename: fileName, data: fileData)
                sendJson(conn, status: 200, dict: ["item": item])
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "GET" && path == "/api/library/stream" {
            let targetPath = parseQueryParam(query, key: "path") ?? ""
            if !library.streamMedia(path: targetPath, rangeHeader: headers["range"], conn: conn) {
                sendJson(conn, status: 404, dict: ["detail": "Archivo multimedia no encontrado."])
            }
            return
        }

        if method == "GET" && path == "/api/library/cover" {
            let targetPath = parseQueryParam(query, key: "path") ?? ""
            if let (imgData, mime) = library.extractCover(path: targetPath) {
                sendBytes(conn, status: 200, mime: mime, data: imgData, extraHeaders: ["Cache-Control": "no-cache"])
            } else {
                sendJson(conn, status: 404, dict: ["detail": "Sin carátula embebida."])
            }
            return
        }

        if method == "POST" && path == "/api/library/metadata/auto" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let q = (req["query"] as? String) ?? ""
            let limit = (req["limit"] as? Int) ?? 6
            sendJson(conn, status: 200, dict: ["results": library.lookupMetadataOnline(query: q, limit: limit)])
            return
        }

        if method == "POST" && path == "/api/library/metadata/apply" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            do {
                let updated = try library.applyMetadata(req)
                sendJson(conn, status: 200, dict: ["item": updated])
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "GET" && path == "/api/library/playlists" {
            sendJson(conn, status: 200, dict: ["playlists": library.listPlaylists()])
            return
        }

        if method == "POST" && path == "/api/library/playlists" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            do {
                let pl = try library.createPlaylist(req)
                sendJson(conn, status: 200, dict: ["playlist": pl])
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "PUT" && path.hasPrefix("/api/library/playlists/") {
            let id = String(path.dropFirst("/api/library/playlists/".count))
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            do {
                if let updated = try library.updatePlaylist(id: id, req: req) {
                    sendJson(conn, status: 200, dict: ["playlist": updated])
                } else {
                    sendJson(conn, status: 404, dict: ["detail": "Lista no encontrada."])
                }
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "DELETE" && path.hasPrefix("/api/library/playlists/") {
            let id = String(path.dropFirst("/api/library/playlists/".count))
            if library.deletePlaylist(id: id) {
                sendJson(conn, status: 200, dict: ["deleted": true])
            } else {
                sendJson(conn, status: 404, dict: ["detail": "Lista no encontrada."])
            }
            return
        }

        if method == "GET" && path == "/api/library/lyrics" {
            let targetPath = parseQueryParam(query, key: "path") ?? ""
            sendJson(conn, status: 200, dict: library.getTrackLyrics(path: targetPath))
            return
        }

        if method == "POST" && path == "/api/library/lyrics" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            do {
                let res = try library.saveTrackLyrics(
                    path: (req["path"] as? String) ?? "",
                    lyrics: (req["lyrics"] as? String) ?? ""
                )
                sendJson(conn, status: 200, dict: res)
            } catch {
                sendJson(conn, status: 400, dict: ["detail": error.localizedDescription])
            }
            return
        }

        if method == "POST" && path == "/api/library/lyrics/auto" {
            let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
            let results = library.lookupLyricsOnline(
                query: (req["query"] as? String) ?? "",
                artist: (req["artist"] as? String) ?? "",
                title: (req["title"] as? String) ?? "",
                album: (req["album"] as? String) ?? ""
            )
            sendJson(conn, status: 200, dict: ["results": results])
            return
        }

        sendJson(conn, status: 404, dict: ["detail": "Ruta no encontrada."])
    }

    private func handleThumbnail(query: String, conn: NWConnection) {
        guard let rawUrl = parseQueryParam(query, key: "url"),
              let validUrl = try? MediaParser.validateUrl(rawUrl),
              let url = URL(string: validUrl) else {
            sendJson(conn, status: 400, dict: ["detail": "URL de miniatura inválida."])
            return
        }

        var req = URLRequest(url: url, timeoutInterval: 10)
        req.setValue(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
            forHTTPHeaderField: "User-Agent"
        )
        let sem = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { [weak self] data, response, _ in
            defer { sem.signal() }
            guard let self else { return }
            let http = response as? HTTPURLResponse
            let mime = http?.value(forHTTPHeaderField: "Content-Type")?.split(separator: ";").first.map { String($0).lowercased() } ?? ""
            guard let data, (200...299).contains(http?.statusCode ?? 0), mime.hasPrefix("image/"), data.count <= 5 * 1024 * 1024 else {
                self.sendJson(conn, status: 502, dict: ["detail": "No se pudo cargar la miniatura."])
                return
            }
            self.sendBytes(conn, status: 200, mime: mime, data: data, extraHeaders: ["Cache-Control": "public, max-age=3600"])
        }.resume()
        sem.wait()
    }

    private func handleSse(jobId: String, conn: NWConnection) {
        guard let sub = engine.subscribe(jobId: jobId, handler: { [weak conn] payload in
            let frame = Data("data: \(payload)\n\n".utf8)
            conn?.send(content: frame, completion: .contentProcessed { _ in })
        }) else {
            sendJson(conn, status: 404, dict: ["detail": "Descarga no encontrada."])
            return
        }

        let (token, initial, isTerminal) = sub
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
        conn.send(content: Data(header.utf8), completion: .contentProcessed { _ in })
        conn.send(content: Data("data: \(initial)\n\n".utf8), completion: .contentProcessed { _ in })

        if isTerminal {
            engine.unsubscribe(jobId: jobId, token: token)
            conn.send(content: Data(), contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { _ in
                conn.cancel()
            })
            return
        }

        conn.stateUpdateHandler = { [weak self] state in
            if case .cancelled = state {
                self?.engine.unsubscribe(jobId: jobId, token: token)
            } else if case .failed = state {
                self?.engine.unsubscribe(jobId: jobId, token: token)
            }
        }
    }

    private func serveWebAsset(_ relPath: String, mime: String, conn: NWConnection) {
        guard let base = Bundle.main.resourceURL?.appendingPathComponent("WebAssets") else {
            sendJson(conn, status: 404, dict: ["detail": "WebAssets no encontrado."])
            return
        }
        let fileURL = base.appendingPathComponent(relPath)
        guard let data = try? Data(contentsOf: fileURL) else {
            sendJson(conn, status: 404, dict: ["detail": "Recurso no encontrado."])
            return
        }
        sendBytes(conn, status: 200, mime: mime, data: data)
    }

    private func sendJson(_ conn: NWConnection, status: Int, dict: [String: Any]) {
        let data = (try? JSONSerialization.data(withJSONObject: dict)) ?? Data("{}".utf8)
        sendBytes(conn, status: status, mime: "application/json; charset=utf-8", data: data)
    }

    private func sendBytes(
        _ conn: NWConnection,
        status: Int,
        mime: String,
        data: Data,
        extraHeaders: [String: String] = [:]
    ) {
        let reason: String
        switch status {
        case 200: reason = "OK"
        case 400: reason = "Bad Request"
        case 404: reason = "Not Found"
        case 422: reason = "Unprocessable Entity"
        case 502: reason = "Bad Gateway"
        default: reason = "Error"
        }
        var header = "HTTP/1.1 \(status) \(reason)\r\nContent-Type: \(mime)\r\nContent-Length: \(data.count)\r\nX-Content-Type-Options: nosniff\r\n"
        for (k, v) in extraHeaders {
            header += "\(k): \(v)\r\n"
        }
        header += "Connection: close\r\n\r\n"
        var full = Data(header.utf8)
        full.append(data)
        conn.send(content: full, contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { _ in
            conn.cancel()
        })
    }

    private func extractMultipartFile(data: Data, boundary: String) -> (String, Data)? {
        guard !boundary.isEmpty,
              let marker = "--\(boundary)".data(using: .ascii),
              let sep = "\r\n\r\n".data(using: .utf8) else { return nil }
        var searchStart = data.startIndex
        while let markerRange = data.range(of: marker, in: searchStart..<data.endIndex) {
            let headerStart = markerRange.upperBound + 2
            guard headerStart < data.endIndex,
                  let sepRange = data.range(of: sep, in: headerStart..<data.endIndex) else { break }
            let headerStr = String(decoding: data.subdata(in: headerStart..<sepRange.lowerBound), as: UTF8.self)
            let bodyStart = sepRange.upperBound
            guard let nextMarker = data.range(of: marker, in: bodyStart..<data.endIndex) else { break }
            let bodyEnd = max(bodyStart, nextMarker.lowerBound - 2)
            if let fnMatch = headerStr.range(of: #"filename="([^"]+)""#, options: .regularExpression) {
                let raw = String(headerStr[fnMatch])
                let name = raw.replacingOccurrences(of: #"filename="([^"]+)""#, with: "$1", options: .regularExpression)
                return (name, data.subdata(in: bodyStart..<bodyEnd))
            }
            searchStart = nextMarker.lowerBound
        }
        return nil
    }

    private func parseQueryParam(_ query: String, key: String) -> String? {
        for pair in query.split(separator: "&") {
            let parts = pair.split(separator: "=", maxSplits: 1)
            if parts.count == 2 {
                let k = String(parts[0]).removingPercentEncoding ?? String(parts[0])
                if k == key {
                    return String(parts[1]).removingPercentEncoding ?? String(parts[1])
                }
            }
        }
        return nil
    }
}
