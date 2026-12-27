import UIKit
import WebKit

/// This overlay is a sibling of the local document. Its configuration never
/// receives the JS bridge, file access, scripts, cookies or history of the app.
@MainActor
final class ForwardedBrowser: UIView, WKNavigationDelegate, WKUIDelegate {
    let route: BrowserRoute
    var onClose: ((Bool) -> Void)?
    private var web: WKWebView?
    private let loading = UIActivityIndicatorView(style: .medium)
    private let notice = UILabel()
    private let back = UIButton(type: .system)
    private let nextButton = UIButton(type: .system)
    private let reload = UIButton(type: .system)
    private var zh: Bool { route.chinese }

    init(route: BrowserRoute) {
        self.route = route
        super.init(frame: .zero)
        accessibilityViewIsModal = true
        backgroundColor = .systemBackground
        translatesAutoresizingMaskIntoConstraints = false

        let title = UILabel()
        title.text = zh ? "SSH 浏览器" : "SSH browser"
        title.font = .preferredFont(forTextStyle: .subheadline)
        title.textAlignment = .center
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let close = UIButton(type: .system)
        func setup(_ button: UIButton, _ symbol: String, _ label: String, _ perform: @escaping () -> Void) {
            button.setImage(UIImage(systemName: symbol), for: .normal)
            button.accessibilityLabel = label
            button.widthAnchor.constraint(equalToConstant: 44).isActive = true
            button.addAction(UIAction { _ in perform() }, for: .touchUpInside)
        }
        setup(back, "chevron.left", zh ? "后退" : "Back") { [weak self] in self?.web?.goBack() }
        setup(nextButton, "chevron.right", zh ? "前进" : "Forward") { [weak self] in self?.web?.goForward() }
        setup(reload, "arrow.clockwise", zh ? "刷新" : "Reload") { [weak self] in self?.retry() }
        setup(close, "xmark", zh ? "关闭浏览器" : "Close browser") { [weak self] in self?.onClose?(false) }
        back.isEnabled = false
        nextButton.isEnabled = false
        reload.isEnabled = false
        let bar = UIStackView(arrangedSubviews: [back, nextButton, title, loading, reload, close])
        bar.translatesAutoresizingMaskIntoConstraints = false
        addSubview(bar)
        notice.translatesAutoresizingMaskIntoConstraints = false
        notice.font = .preferredFont(forTextStyle: .footnote)
        notice.textAlignment = .center
        notice.numberOfLines = 2
        notice.textColor = .systemOrange
        addSubview(notice)
        let safe = safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            bar.topAnchor.constraint(equalTo: safe.topAnchor),
            bar.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            bar.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            bar.heightAnchor.constraint(equalToConstant: 48),
            notice.topAnchor.constraint(equalTo: bar.bottomAnchor),
            notice.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 8),
            notice.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -8)
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(in container: UIView) {
        container.endEditing(true)
        container.addSubview(self)
        NSLayoutConstraint.activate([
            topAnchor.constraint(equalTo: container.topAnchor),
            bottomAnchor.constraint(equalTo: container.bottomAnchor),
            leadingAnchor.constraint(equalTo: container.leadingAnchor),
            trailingAnchor.constraint(equalTo: container.trailingAnchor)
        ])
        loading.startAnimating()
        guard let store = WKContentRuleListStore.default() else { onClose?(true); return }
        store.compileContentRuleList(
            forIdentifier: "TermFerry.SSH", encodedContentRuleList: route.contentRules
        ) { [weak self] rules, _ in
            guard let self, self.superview != nil else { return }
            guard let rules else { self.onClose?(true); return }
            self.start(rules)
        }
    }

    private func start(_ rules: WKContentRuleList) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(rules)
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.allowsAirPlayForMediaPlayback = false
        let page = WKWebView(frame: .zero, configuration: config)
        page.allowsLinkPreview = false
        page.navigationDelegate = self
        page.uiDelegate = self
        page.translatesAutoresizingMaskIntoConstraints = false
        page.scrollView.contentInsetAdjustmentBehavior = .never
        web = page
        addSubview(page)
        NSLayoutConstraint.activate([
            page.topAnchor.constraint(equalTo: notice.bottomAnchor),
            page.bottomAnchor.constraint(equalTo: keyboardLayoutGuide.topAnchor),
            page.leadingAnchor.constraint(equalTo: safeAreaLayoutGuide.leadingAnchor),
            page.trailingAnchor.constraint(equalTo: safeAreaLayoutGuide.trailingAnchor)
        ])
        reload.isEnabled = true
        page.load(URLRequest(url: route.url))
    }

    private func retry() {
        guard let web else { return }
        if route.permits(web.url) { web.reload() }
        else { web.load(URLRequest(url: route.url)) }
    }

    func close() {
        onClose = nil
        web?.stopLoading()
        web?.navigationDelegate = nil
        web?.uiDelegate = nil
        web?.removeFromSuperview()
        web = nil
        removeFromSuperview()
    }

    override func accessibilityPerformEscape() -> Bool {
        onClose?(false)
        return true
    }

    private func update(_ message: String? = nil) {
        loading.stopAnimating()
        notice.text = message
        back.isEnabled = web?.canGoBack == true
        nextButton.isEnabled = web?.canGoForward == true
    }

    private func blocked() {
        update(zh ? "此浏览器仅允许访问当前 SSH 转发的站点。" : "Only this forwarded site can open here.")
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        let allowed = action.targetFrame != nil && !action.shouldPerformDownload && route.permits(action.request.url)
        if !allowed { blocked() }
        decisionHandler(allowed ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
                 decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
        let allowed = response.canShowMIMEType && route.permits(response.response.url)
        if !allowed { blocked() }
        decisionHandler(allowed ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        notice.text = nil
        loading.startAnimating()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { update() }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        if (error as? URLError)?.code == .cancelled { return }
        update(zh ? "无法加载网页，请检查远端服务和证书后刷新。" :
                     "Could not load the page. Check the remote service and certificate, then reload.")
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        self.webView(webView, didFail: navigation, withError: error)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        update(zh ? "网页已停止，请刷新。" : "The page stopped. Reload to continue.")
    }

    func webView(_ webView: WKWebView, contextMenuConfigurationForElement elementInfo: WKContextMenuElementInfo,
                 completionHandler: @escaping (UIContextMenuConfiguration?) -> Void) {
        completionHandler(nil)
    }

    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin,
                 initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType,
                 decisionHandler: @escaping (WKPermissionDecision) -> Void) {
        decisionHandler(.deny)
    }
}
