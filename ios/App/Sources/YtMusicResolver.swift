import Foundation

final class YtMusicResolver {
    struct ResolvedTrack {
        let videoId: String
        let url: String
        let resolved: Bool
        let title: String?
        let artist: String?
    }

    private static let baseURL = "https://music.youtube.com/youtubei/v1"
    private static let songsParams = "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"
    private static let userAgent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"

    private static let noisePhrases = [
        "official music video", "official video", "video oficial", "official audio",
        "audio oficial", "official lyric video", "lyric video", "video clip", "videoclip",
        "music video", "visualizer", "remastered", "remaster", "lyrics", "letra",
        "topic", "feat.", "feat", "ft.", "ft", "hd", "4k", "mv",
    ]

    private static let unwantedVariants = [
        "karaoke", "instrumental", "tribute", "cover", "slowed", "reverb",
        "sped up", "nightcore", "8d", "remix", "live", "en vivo", "acoustic", "acustico",
    ]

    static func isValidVideoId(_ raw: String) -> Bool {
        guard raw.count == 11 else { return false }
        return raw.unicodeScalars.allSatisfy { scalar in
            let v = scalar.value
            return (v >= 48 && v <= 57) || (v >= 65 && v <= 90) || (v >= 97 && v <= 122) || v == 95 || v == 45
        }
    }

    static func extractYoutubeVideoId(_ rawUrl: String) -> String? {
        let trimmed = rawUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        if isValidVideoId(trimmed) { return trimmed }
        guard let comp = URLComponents(string: trimmed), let host = comp.host?.lowercased() else { return nil }
        let isYt = host == "youtu.be" || host == "youtube.com" || host.hasSuffix(".youtube.com")
            || host == "youtube-nocookie.com" || host.hasSuffix(".youtube-nocookie.com")
        guard isYt else { return nil }
        let segs = comp.path.split(separator: "/").map(String.init)
        if host == "youtu.be" {
            if let first = segs.first, isValidVideoId(first) { return first }
            return nil
        }
        if let v = comp.queryItems?.first(where: { $0.name == "v" })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
           isValidVideoId(v) {
            return v
        }
        if segs.count >= 2, ["shorts", "embed", "live", "v"].contains(segs[0]), isValidVideoId(segs[1]) {
            return segs[1]
        }
        return nil
    }

    private static func parseClockDuration(_ text: String?) -> Int? {
        guard let text, text.contains(":") else { return nil }
        let parts = text.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ":").compactMap { Int($0.trimmingCharacters(in: .whitespaces)) }
        if parts.count == 2 { return parts[0] * 60 + parts[1] }
        if parts.count == 3 { return parts[0] * 3600 + parts[1] * 60 + parts[2] }
        return nil
    }

    private static func normalize(_ raw: String) -> String {
        let folded = raw.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "en_US_POSIX"))
        let cleaned = folded.unicodeScalars.map { CharacterSet.alphanumerics.contains($0) ? Character($0) : " " }
        var padded = " " + String(cleaned).split(separator: " ").joined(separator: " ") + " "
        for phrase in noisePhrases {
            let needle = " \(phrase) "
            while padded.contains(needle) {
                padded = padded.replacingOccurrences(of: needle, with: " ")
            }
        }
        return padded.split(separator: " ").joined(separator: " ")
    }

    private static func containsVariant(_ text: String, _ token: String) -> Bool {
        let folded = text.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "en_US_POSIX"))
        let cleaned = String(folded.unicodeScalars.map { CharacterSet.alphanumerics.contains($0) ? Character($0) : " " })
        let padded = " " + cleaned.split(separator: " ").joined(separator: " ") + " "
        return padded.contains(" \(token) ")
    }

    private static func scoreCandidate(
        origTitle: String,
        origArtist: String,
        origDur: Int?,
        candTitle: String,
        candArtist: String,
        candDur: Int?
    ) -> Double? {
        let normOrig = normalize(origTitle)
        let normCand = normalize(candTitle)
        guard !normOrig.isEmpty, !normCand.isEmpty else { return nil }

        for v in unwantedVariants {
            if (containsVariant(candTitle, v) || containsVariant(candArtist, v)) && !containsVariant(origTitle, v) {
                return nil
            }
        }
        if let od = origDur, let cd = candDur {
            if cd > od + 45 || od > cd + 150 { return nil }
        }
        let ot = Set(normOrig.split(separator: " ").map(String.init))
        let ct = Set(normCand.split(separator: " ").map(String.init))
        guard !ot.isEmpty, !ct.isEmpty else { return nil }
        let inter = Double(ot.intersection(ct).count)
        let recall = inter / Double(ot.count)
        let jaccard = inter / Double(ot.union(ct).count)
        let substr = normOrig.contains(normCand) || normCand.contains(normOrig)
        let titleSim = substr ? max(recall, jaccard, 0.85) : max(recall, jaccard)
        guard titleSim >= 0.55 else { return nil }

        var score = titleSim * 0.7
        let noa = normalize(origArtist)
        let nca = normalize(candArtist)
        if !noa.isEmpty && !nca.isEmpty {
            let oa = Set(noa.split(separator: " ").map(String.init))
            let ca = Set(nca.split(separator: " ").map(String.init))
            let ai = Double(oa.intersection(ca).count)
            if ai > 0 {
                score += 0.25 * min(1.0, ai / Double(min(oa.count, ca.count)))
            } else if normOrig.contains(nca) {
                score += 0.15
            } else {
                score -= 0.12
            }
        } else {
            score += 0.12
        }
        if let od = origDur, let cd = candDur {
            let diff = abs(od - cd)
            if diff <= 10 { score += 0.15 }
            else if diff <= 30 { score += 0.10 }
            else if diff <= 75 { score += 0.04 }
        } else {
            score += 0.05
        }
        if normCand == normOrig { score += 0.05 }
        return score >= 0.65 ? score : nil
    }

    private static func ytmContext() -> [String: Any] {
        [
            "client": [
                "clientName": "WEB_REMIX",
                "clientVersion": "1.20260101.01.00",
                "hl": "en",
                "gl": "US",
            ]
        ]
    }

    private static func postYtm(endpoint: String, payload: [String: Any]) -> [String: Any]? {
        guard let url = URL(string: "\(baseURL)/\(endpoint)?prettyPrint=false"),
              let body = try? JSONSerialization.data(withJSONObject: payload) else { return nil }
        var req = URLRequest(url: url, timeoutInterval: 8.0)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue(userAgent, forHTTPHeaderField: "User-Agent")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("https://music.youtube.com", forHTTPHeaderField: "Origin")
        req.setValue("https://music.youtube.com/", forHTTPHeaderField: "Referer")

        var result: [String: Any]?
        let sem = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            defer { sem.signal() }
            guard let http = resp as? HTTPURLResponse, http.statusCode == 200, let data else { return }
            result = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        }.resume()
        _ = sem.wait(timeout: .now() + 9.0)
        return result
    }

    private static func findFirst(_ obj: Any, key: String) -> Any? {
        if let dict = obj as? [String: Any] {
            if let v = dict[key] { return v }
            for v in dict.values {
                if let f = findFirst(v, key: key) { return f }
            }
        } else if let arr = obj as? [Any] {
            for v in arr {
                if let f = findFirst(v, key: key) { return f }
            }
        }
        return nil
    }

    private static func collectKey(_ obj: Any, key: String, out: inout [Any]) {
        if let dict = obj as? [String: Any] {
            for (k, v) in dict {
                if k == key { out.append(v) }
                collectKey(v, key: key, out: &out)
            }
        } else if let arr = obj as? [Any] {
            for v in arr {
                collectKey(v, key: key, out: &out)
            }
        }
    }

    private static func runsText(_ node: Any?) -> String {
        guard let dict = node as? [String: Any], let runs = dict["runs"] as? [[String: Any]] else { return "" }
        return runs.compactMap { $0["text"] as? String }.joined()
    }

    static func resolveOfficialAudio(_ rawUrl: String, titleHint: String? = nil) -> ResolvedTrack? {
        guard let originalId = extractYoutubeVideoId(rawUrl) else { return nil }
        var origTitle = ""
        var origArtist = ""
        var origDur: Int?

        if let nextData = postYtm(endpoint: "next", payload: [
            "context": ytmContext(),
            "videoId": originalId,
            "enablePersistentPlaylistPanel": true,
            "isAudioOnly": true,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
        ]) {
            var renderers: [Any] = []
            collectKey(nextData, key: "playlistPanelVideoRenderer", out: &renderers)
            if let first = renderers.first as? [String: Any] {
                let mvt = (findFirst(first, key: "musicVideoType") as? String) ?? ""
                origTitle = runsText(first["title"]).trimmingCharacters(in: .whitespacesAndNewlines)
                origArtist = runsText(first["longBylineText"]).components(separatedBy: "•").first?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                origDur = parseClockDuration(runsText(first["lengthText"]))
                if mvt == "MUSIC_VIDEO_TYPE_ATV" {
                    return ResolvedTrack(
                        videoId: originalId,
                        url: "https://music.youtube.com/watch?v=\(originalId)",
                        resolved: false,
                        title: origTitle.isEmpty ? nil : origTitle,
                        artist: origArtist.isEmpty ? nil : origArtist
                    )
                }
            }
            var cps: [Any] = []
            collectKey(nextData, key: "counterpart", out: &cps)
            for cp in cps {
                if let cpDict = cp as? [String: Any],
                   (findFirst(cpDict, key: "musicVideoType") as? String) == "MUSIC_VIDEO_TYPE_ATV",
                   let cpVid = findFirst(cpDict, key: "videoId") as? String,
                   isValidVideoId(cpVid) {
                    return ResolvedTrack(
                        videoId: cpVid,
                        url: "https://music.youtube.com/watch?v=\(cpVid)",
                        resolved: true,
                        title: nil,
                        artist: nil
                    )
                }
            }
        }

        let query: String
        if !origTitle.isEmpty {
            query = origArtist.isEmpty ? origTitle : "\(origArtist) \(origTitle)"
        } else if let hint = titleHint?.trimmingCharacters(in: .whitespacesAndNewlines), !hint.isEmpty {
            origTitle = hint
            query = hint
        } else {
            return nil
        }

        guard let searchData = postYtm(endpoint: "search", payload: [
            "context": ytmContext(),
            "query": query,
            "params": songsParams,
        ]) else { return nil }

        var items: [Any] = []
        collectKey(searchData, key: "musicResponsiveListItemRenderer", out: &items)
        var bestScore = -1.0
        var bestTrack: ResolvedTrack?
        for rawItem in items.prefix(6) {
            guard let item = rawItem as? [String: Any],
                  (findFirst(item, key: "musicVideoType") as? String) == "MUSIC_VIDEO_TYPE_ATV",
                  let vid = findFirst(item, key: "videoId") as? String,
                  isValidVideoId(vid),
                  let flex = item["flexColumns"] as? [[String: Any]] else { continue }
            let cTitle = runsText((flex.first?["musicResponsiveListItemFlexColumnRenderer"] as? [String: Any])?["text"])
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cTitle.isEmpty else { continue }
            let meta = flex.count > 1
                ? runsText((flex[1]["musicResponsiveListItemFlexColumnRenderer"] as? [String: Any])?["text"])
                : ""
            var cArtist = ""
            var cDur: Int?
            for part in meta.components(separatedBy: "•").map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) }).filter({ !$0.isEmpty }) {
                if cDur == nil, let d = parseClockDuration(part) {
                    cDur = d
                    continue
                }
                if ["song", "video", "single", "ep"].contains(part.lowercased()) { continue }
                if cArtist.isEmpty { cArtist = part }
            }
            guard let score = scoreCandidate(origTitle: origTitle, origArtist: origArtist, origDur: origDur, candTitle: cTitle, candArtist: cArtist, candDur: cDur) else { continue }
            if score > bestScore {
                bestScore = score
                bestTrack = ResolvedTrack(
                    videoId: vid,
                    url: "https://music.youtube.com/watch?v=\(vid)",
                    resolved: vid != originalId,
                    title: cTitle,
                    artist: cArtist.isEmpty ? nil : cArtist
                )
            }
        }
        return bestTrack
    }
}
