import UIKit
import WebKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication,
                     configurationForConnecting session: UISceneSession,
                     options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: nil, sessionRole: session.role)
        configuration.delegateClass = SceneDelegate.self
        return configuration
    }

    func applicationWillTerminate(_ application: UIApplication) {
        for scene in application.connectedScenes {
            (scene.delegate as? SceneDelegate)?.reset()
        }
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession,
               options connectionOptions: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = TerminalController()
        self.window = window
        window.makeKeyAndVisible()
    }

    // Hide sensitive snapshots without blanking a visible, unfocused iPad window.
    func sceneWillResignActive(_ scene: UIScene) {
        (window?.rootViewController as? TerminalController)?.bridge.hideRecovery()
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        window?.rootViewController?.view.isHidden = true
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        window?.rootViewController?.view.isHidden = false
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        (window?.rootViewController as? TerminalController)?.resumeSync()
    }

    func reset() {
        (window?.rootViewController as? TerminalController)?.bridge.reset()
    }

    func sceneDidDisconnect(_ scene: UIScene) {
        reset()
        window = nil
    }
}

final class TerminalController: UIViewController, WKNavigationDelegate {
    private let entry = Bundle.main.url(forResource: "index", withExtension: "html",
                                        subdirectory: "dist")!

    private(set) lazy var bridge = Bridge(entry: entry, host: self)
    private weak var page: WKWebView?

    func resumeSync() {
        guard let page, page.url == entry else { return }
        page.evaluateJavaScript("window.dispatchEvent(new Event('termferryResume'))", completionHandler: nil)
    }

    @objc private func keyboardDidHide(_ notification: Notification) {
        // Notifications are process-wide. Ignore inactive iPad windows and
        // keyboard changes in another application.
        guard let page, page.url == entry, let window = page.window, window.isKeyWindow,
              window.windowScene?.activationState == .foregroundActive,
              notification.userInfo?[UIResponder.keyboardIsLocalUserInfoKey] as? Bool != false
        else { return }
        page.evaluateJavaScript("window.dispatchEvent(new Event('termferryImeHidden'))", completionHandler: nil)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardDidHide(_:)),
                                               name: UIResponder.keyboardDidHideNotification, object: nil)
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.userContentController.addScriptMessageHandler(
            bridge, contentWorld: .page, name: "termferry")
        let web = WKWebView(frame: .zero, configuration: configuration)
        page = web
        web.navigationDelegate = self
        web.isOpaque = false
        web.allowsLinkPreview = false
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.bounces = false
        web.translatesAutoresizingMaskIntoConstraints = false
        view.backgroundColor = UIColor(red: 11 / 255, green: 17 / 255, blue: 32 / 255, alpha: 1)
        view.addSubview(web)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            web.topAnchor.constraint(equalTo: safe.topAnchor),
            web.leftAnchor.constraint(equalTo: safe.leftAnchor),
            web.rightAnchor.constraint(equalTo: safe.rightAnchor),
            web.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])
        load(web)
    }

    private func load(_ web: WKWebView) {
        web.loadFileURL(entry, allowingReadAccessTo: entry.deletingLastPathComponent())
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let local = action.targetFrame?.isMainFrame == true && action.request.url == entry
        decisionHandler(local ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        bridge.reset()
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        bridge.reset()
        load(webView)
    }
}
