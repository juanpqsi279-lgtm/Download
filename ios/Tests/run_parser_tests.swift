import Foundation

func expect(_ condition: Bool, _ message: String) {
    if !condition {
        fputs("TEST FAILED: \(message)\n", stderr)
        exit(1)
    }
}

@main
struct ParserTestRunner {
    static func main() {
        do {
            let cleaned = try MediaParser.validateUrl("  https://www.youtube.com/watch?v=jNQXAC9IVRw  ")
            expect(cleaned == "https://www.youtube.com/watch?v=jNQXAC9IVRw", "valid URL normalization")
        } catch {
            expect(false, "valid URL threw \(error)")
        }

        for bad in ["", "not-a-url", "file:///etc/passwd", "http://localhost:8000", "http://127.0.0.1:8000", "http://192.168.1.2/v.mp4"] {
            var didFail = false
            do {
                _ = try MediaParser.validateUrl(bad)
            } catch {
                didFail = true
            }
            expect(didFail, "invalid URL \(bad) should throw")
        }

        let rawInfo: [String: Any] = [
            "title": "Video iOS Test",
            "uploader": "Juan",
            "duration": 100.0,
            "upload_date": "20260423",
            "like_count": 500,
            "view_count": 2000,
            "extractor_key": "Youtube",
            "subtitles": ["es": [], "en": []],
            "formats": [
                ["ext": "mhtml", "format_note": "storyboard", "vcodec": "none", "height": 180],
                ["ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 128, "filesize": 1_600_000],
                ["ext": "mp4", "width": 1920, "height": 1080, "fps": 60, "vcodec": "avc1.640028", "acodec": "none", "tbr": 3000, "filesize": 24_000_000],
                ["ext": "mp4", "width": 3840, "height": 2160, "fps": 60, "vcodec": "avc1.640033", "acodec": "none", "tbr": 12000, "filesize": 80_000_000, "dynamic_range": "HDR10"],
            ],
        ]
        let rawData = try! JSONSerialization.data(withJSONObject: rawInfo)
        let parsed = try! MediaParser.parseMediaInfoJson(rawUrl: "https://www.youtube.com/watch?v=test", rawJson: String(decoding: rawData, as: UTF8.self))

        expect((parsed["platform"] as? String) == "YouTube", "platform mapping")
        expect((parsed["upload_date"] as? String) == "23 abr 2026", "upload_date formatting")
        expect((parsed["source_audio_abr"] as? Int) == 128, "source audio abr")
        expect((parsed["source_audio_codec"] as? String) == "AAC", "source audio codec")

        let videoOptions = parsed["video_options"] as! [[String: Any]]
        expect(videoOptions.count == 2, "deduplicated video options")
        expect((videoOptions[0]["height"] as? Int) == 2160, "4K first")
        expect((videoOptions[0]["dynamic_range"] as? String) == "HDR", "HDR detection")
        expect((videoOptions[0]["filesize_approx"] as? Int64) == 81_600_000, "audio size added")

        let sel = MediaParser.buildVideoSelectors(height: 1080)
        expect(sel.videoSelector.contains("height=1080"), "exact height video selector")
        expect(sel.muxedFallback.contains("height=1080"), "exact height muxed fallback")

        expect(MediaParser.compareSemver(MediaParser.parseSemver("v1.3.0"), MediaParser.parseSemver("1.2.0")) > 0, "semver compare")
        let ipaPick = MediaParser.pickIOSIpaAsset([
            ["name": "Download-Setup-v1.3.0.exe"],
            ["name": "Download-v1.3.0-ios.ipa"],
        ])
        expect((ipaPick?["name"] as? String) == "Download-v1.3.0-ios.ipa", "pickIOSIpaAsset")

        let mixUrl = "https://www.youtube.com/watch?v=abc&list=RDabc"
        expect(MediaParser.urlHasVideoAndList(mixUrl), "urlHasVideoAndList mix")
        expect(!MediaParser.shouldExtractPlaylist(mixUrl, playlistMode: "auto"), "RD mix auto stays single")
        expect(MediaParser.shouldExtractPlaylist(mixUrl, playlistMode: "playlist"), "RD mix forced playlist")
        expect(MediaParser.sanitizeFolderName("  Lista:2026/  ") == "Lista_2026_", "sanitizeFolderName")

        let plInfo: [String: Any] = [
            "_type": "playlist",
            "title": "Lista iOS",
            "extractor_key": "YoutubeTab",
            "entries": [
                ["id": "aaa11111111", "title": "Uno", "duration": 60.0],
                ["id": "bbb22222222", "title": "[Private video]"],
                ["id": "ccc33333333", "title": "Tres", "duration": 90.0],
            ],
        ]
        let plData = try! JSONSerialization.data(withJSONObject: plInfo)
        let plParsed = try! MediaParser.parseMediaInfoJson(
            rawUrl: "https://www.youtube.com/playlist?list=PL99",
            rawJson: String(decoding: plData, as: UTF8.self)
        )
        expect((plParsed["is_playlist"] as? Bool) == true, "is_playlist true")
        expect((plParsed["playlist_count"] as? Int) == 2, "playlist_count 2")
        let plEntries = plParsed["playlist_entries"] as! [[String: Any]]
        expect((plEntries[0]["index"] as? Int) == 1 && (plEntries[1]["index"] as? Int) == 3, "preserve 1-based indices")

        let ssUrls = try! MediaParser.buildSideStoreInstallUrls(
            assetUrl: "https://github.com/juanpqsi279-lgtm/Download/releases/download/v1.7.4/Download-v1.7.4-ios.ipa",
            assetName: "Download-v1.7.4-ios.ipa"
        )
        expect(ssUrls.sideStoreUrl.hasPrefix("sidestore://install?url=https%3A%2F%2Fgithub.com%2F"), "sidestore install url")
        expect(ssUrls.altStoreUrl.hasPrefix("altstore://install?url=https%3A%2F%2Fgithub.com%2F"), "altstore install url")

        var threwBadHost = false
        do {
            _ = try MediaParser.buildSideStoreInstallUrls(
                assetUrl: "https://evil.example.com/Download-v1.7.4-ios.ipa",
                assetName: "Download-v1.7.4-ios.ipa"
            )
        } catch {
            threwBadHost = true
        }
        expect(threwBadHost, "reject non-GitHub release host")

        var threwNonIpa = false
        do {
            _ = try MediaParser.buildSideStoreInstallUrls(
                assetUrl: "https://github.com/juanpqsi279-lgtm/Download/releases/download/v1.7.4/Download-Setup-v1.7.4.exe",
                assetName: "Download-Setup-v1.7.4.exe"
            )
        } catch {
            threwNonIpa = true
        }
        expect(threwNonIpa, "reject non-ipa asset")

        print("IOS MEDIA PARSER TESTS OK")
    }
}
