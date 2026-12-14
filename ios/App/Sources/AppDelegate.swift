import UIKit
import YTDLP

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    var window: UIWindow?
    private let downloadEngine = DownloadManagerEngine()
    private var localServer: LocalHTTPServer?
    private weak var rootController: WebViewController?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        DispatchQueue.global(qos: .userInitiated).async {
            try? YTDLP.shared.start()
        }

        let server = LocalHTTPServer(
            engine: downloadEngine,
            onOpenShareSheet: { [weak self] targetURL in
                self?.rootController?.presentShareSheet(for: targetURL)
            },
            onOpenStoreInstall: { sideStoreUrl, altStoreUrl in
                var installedBy: String?
                let work = {
                    if let ssProbe = URL(string: "sidestore://"),
                       UIApplication.shared.canOpenURL(ssProbe),
                       let url = URL(string: sideStoreUrl) {
                        UIApplication.shared.open(url)
                        installedBy = "sidestore"
                    } else if let asProbe = URL(string: "altstore://"),
                              UIApplication.shared.canOpenURL(asProbe),
                              let url = URL(string: altStoreUrl) {
                        UIApplication.shared.open(url)
                        installedBy = "altstore"
                    }
                }
                if Thread.isMainThread {
                    work()
                } else {
                    DispatchQueue.main.sync(execute: work)
                }
                return installedBy
            }
        )
        let port = (try? server.start()) ?? 0
        self.localServer = server

        let controller = WebViewController(serverPort: port)
        self.rootController = controller

        let win = UIWindow(frame: UIScreen.main.bounds)
        win.rootViewController = controller
        win.makeKeyAndVisible()
        self.window = win
        return true
    }

    func applicationWillTerminate(_ application: UIApplication) {
        localServer?.stop()
    }
}
