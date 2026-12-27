import Foundation
import WebKit
import UIKit

private enum NativeRequests {
    private static let maxBytes = 1024 * 1024
    private static let storageError = #"{"ok":false,"error":"storage"}"#
    private static let invalidRequest = #"{"ok":false,"error":"invalid"}"#

    /// Keep the account database, SQLite journals and preferences out of backups.
    private static func storageURL(_ file: String = "preferences.json") throws -> URL {
        let files = FileManager.default
        let root = try files.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                 appropriateFor: nil, create: true)
        var directory = root.appendingPathComponent("TermFerry", isDirectory: true)
        try files.createDirectory(at: directory, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try directory.setResourceValues(values)
        return directory.appendingPathComponent(file)
    }

    private static func load() throws -> String {
        let url = try storageURL()
        let data: Data
        do {
            data = try Data(contentsOf: url)
        } catch CocoaError.fileReadNoSuchFile {
            return #"{"ok":true,"value":null}"#
        }
        guard data.count <= maxBytes, let value = String(data: data, encoding: .utf8) else {
            return storageError
        }
        let response = try JSONSerialization.data(withJSONObject: ["ok": true, "value": value])
        return String(decoding: response, as: UTF8.self)
    }

    static func rust(_ json: String) -> String {
        guard let result = json.withCString({ tf_request($0) }) else { return invalidRequest }
        defer { tf_free(result) }
        return String(validatingCString: result) ?? invalidRequest
    }

    private static func prepareKey(_ json: String) -> String {
        guard let result = json.withCString({ tf_identity($0) }) else { return invalidRequest }
        defer { tf_free(result) }
        return String(validatingCString: result) ?? invalidRequest
    }

    private static func sync(_ json: String) -> String {
        guard let result = json.withCString({ tf_sync($0) }) else { return invalidRequest }
        defer { tf_free(result) }
        return String(validatingCString: result) ?? invalidRequest
    }

    static func handle(_ json: String, files: FileTransfers, ports: BrowserPorts) -> (SyncVault.Reply, PageAction?) {
        // Each byte in a saved string can expand to a six-byte JSON escape.
        guard json.utf8.count <= 6 * maxBytes + 512,
              let request = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
              let op = request["op"] as? String, request["local"] == nil else {
            return (SyncVault.Reply(text: invalidRequest), nil)
        }
        if op == "selectionHaptic" {
            guard request.count == 1 else { return (SyncVault.Reply(text: invalidRequest), nil) }
            return (SyncVault.Reply(text: #"{"ok":true}"#), .selectionHaptic)
        }
        if op == "sync" {
            guard let url = try? storageURL("account.sqlite3") else { return (SyncVault.Reply(text: storageError), nil) }
            return (SyncVault.handle(request, database: url, rust: sync), nil)
        }
        if op == "browse" {
            guard let route = ports.open(request) else { return (SyncVault.Reply(text: invalidRequest), nil) }
            return (SyncVault.Reply(text: #"{"ok":true}"#), .open(route))
        }
        if op == "closeBrowser" {
            guard let owner = BrowserOwner(request) else { return (SyncVault.Reply(text: invalidRequest), nil) }
            return (SyncVault.Reply(text: #"{"ok":true}"#), .close(owner))
        }
        let text = local(json, op: op, request: request, files: files)
        return (SyncVault.Reply(text: text), ports.observe(op, request, text))
    }

    private static func local(_ json: String, op: String, request: [String: Any], files: FileTransfers) -> String {
        do {
            switch op {
            case "load":
                return try load()
            case "save":
                guard let value = request["value"] as? String, value.utf8.count <= maxBytes else {
                    return storageError
                }
                try Data(value.utf8).write(to: storageURL(), options: [.atomic, .completeFileProtection])
                return #"{"ok":true}"#
            case "vaultInfo", "vaultSave", "vaultDelete", "connectSaved",
                 "identityCreate", "identityList", "identityDelete", "connectIdentity":
                return CredentialVault.handle(request, rust: rust, prepareKey: prepareKey)
            case "pickUpload", "exportDownload", "discardFile", "download", "upload":
                return files.handle(op, request, rust: rust)
            case "poll":
                let response = rust(json)
                files.observe(response)
                return response
            case "close":
                if let id = request["id"] as? String { files.close(session: id) }
                return rust(json)
            case "reset":
                files.reset()
                return rust(json)
            case "probe", "connect", "input", "resize", "list", "preview", "cancel",
                 "manage", "answer", "forward", "unforward":
                return rust(json)
            default:
                return invalidRequest
            }
        } catch {
            return storageError
        }
    }
}

@MainActor
final class Bridge: NSObject, WKScriptMessageHandlerWithReply {
    // Preserve input order across messages, document reloads and scene teardown.
    private static let queue = DispatchQueue(label: "io.termferry.mobile.requests", qos: .userInitiated)
    let entry: URL

    private let picker: DocumentPicker
    private let files: FileTransfers
    private let ports = BrowserPorts(queue: Bridge.queue)
    private var browser: ForwardedBrowser?
    private weak var host: UIViewController?
    private var page = UUID()
    private var loginTask = UIBackgroundTaskIdentifier.invalid
    private weak var recoveryAlert: UIAlertController?
    private var recoveryTicket = UUID()

    init(entry: URL, host: UIViewController) {
        self.entry = entry
        self.host = host
        picker = DocumentPicker(host: host, entry: entry)
        files = FileTransfers(queue: Self.queue, picker: picker)
    }

    func reset() {
        page = UUID()
        hideRecovery()
        endLogin()
        browser?.close()
        browser = nil
        Self.queue.async { [files, ports] in
            ports.reset()
            _ = NativeRequests.rust(#"{"op":"reset"}"#)
            files.reset()
        }
    }

    private func apply(_ action: PageAction, web: WKWebView?) -> Bool {
        switch action {
        case .selectionHaptic:
            guard browser == nil, let host, host.presentedViewController == nil,
                  let web, web.url == entry, let window = web.window, window.isKeyWindow,
                  window.windowScene?.activationState == .foregroundActive else { return true }
            UISelectionFeedbackGenerator().selectionChanged()
        case .open(let route):
            guard browser == nil, let host, host.presentedViewController == nil, let web,
                  web.url == entry, let container = host.viewIfLoaded,
                  container.window?.windowScene?.activationState == .foregroundActive else { return false }
            let panel = ForwardedBrowser(route: route)
            browser = panel
            let current = page
            panel.onClose = { [weak self, weak panel, weak web] failed in
                guard let self, self.page == current, let panel, self.browser === panel else { return }
                panel.close()
                self.browser = nil
                guard let web, web.url == self.entry else { return }
                var result = ["id": route.owner.id, "rule": route.owner.rule]
                if failed { result["error"] = "browser" }
                web.callAsyncJavaScript("window.termferryBrowserClosed?.(result)", arguments: ["result": result],
                                        in: nil, in: .page, completionHandler: nil)
            }
            panel.show(in: container)
        case .close(let owner):
            guard owner == browser?.route.owner else { return true }
            browser?.close()
            browser = nil
        case .invalidate(let owners):
            guard let owner = browser?.route.owner, owners.contains(owner) else { return true }
            browser?.close()
            browser = nil
        }
        return true
    }

    private func endLogin() {
        guard loginTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(loginTask)
        loginTask = .invalid
    }

    private func openLogin(_ url: URL, completion: @escaping (Bool) -> Void) {
        guard host?.viewIfLoaded?.window?.windowScene?.activationState == .foregroundActive else {
            completion(false)
            return
        }
        endLogin()
        // The OAuth listener is in this process. Request a finite grace period
        // while the user is in the system browser, ending it on the first idle poll.
        let app = UIApplication.shared
        loginTask = app.beginBackgroundTask(withName: "TermFerry sign-in") { [weak self] in
            self?.endLogin()
        }
        let task = loginTask
        app.open(url, options: [:]) { [weak self] opened in
            if !opened && self?.loginTask == task { self?.endLogin() }
            completion(opened)
        }
    }

    func hideRecovery() {
        recoveryTicket = UUID()
        recoveryAlert?.message = nil
        recoveryAlert?.dismiss(animated: false)
        recoveryAlert = nil
    }

    private func confirmRecovery(_ code: String, chinese: Bool) {
        guard let host, host.presentedViewController == nil,
              host.viewIfLoaded?.window?.windowScene?.activationState == .foregroundActive else { return }
        let ticket = recoveryTicket
        let alert = UIAlertController(
            title: chinese ? "显示恢复码？" : "Show recovery code?",
            message: chinese ? "恢复码可用于授权新设备。请避开旁人和屏幕共享，妥善离线保存。"
                             : "This code can authorize a new device. Stop screen sharing and keep it offline.",
            preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: chinese ? "取消" : "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: chinese ? "显示" : "Show", style: .default) { [weak self] _ in
            guard let self, self.recoveryTicket == ticket, let host = self.host,
                  host.viewIfLoaded?.window?.windowScene?.activationState == .foregroundActive else { return }
            let reveal = UIAlertController(title: chinese ? "恢复码" : "Recovery code",
                                          message: code, preferredStyle: .alert)
            reveal.addAction(UIAlertAction(title: chinese ? "关闭" : "Close", style: .cancel))
            self.recoveryAlert = reveal
            host.present(reveal, animated: true)
        })
        recoveryAlert = alert
        host.present(alert, animated: true)
    }

    func userContentController(_ userContentController: WKUserContentController,
                               didReceive message: WKScriptMessage,
                               replyHandler: @escaping (Any?, String?) -> Void) {
        guard message.frameInfo.isMainFrame, message.frameInfo.request.url == entry,
              message.webView?.url == entry, let json = message.body as? String else {
            replyHandler(nil, "Invalid TermFerry request")
            return
        }
        picker.web = message.webView
        let current = page
        Self.queue.async { [weak self, files, ports] in
            let (result, action) = NativeRequests.handle(json, files: files, ports: ports)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.page == current else {
                    replyHandler(nil, "TermFerry page closed")
                    return
                }
                if let action, !self.apply(action, web: self.picker.web) {
                    replyHandler(SyncVault.browserError, nil)
                    return
                }
                if result.busy == false { self.endLogin() }
                if let url = result.openURL {
                    self.openLogin(url) { opened in
                        replyHandler(opened ? result.text : SyncVault.browserError, nil)
                    }
                    return
                }
                if let code = result.recoveryCode { self.confirmRecovery(code, chinese: result.chinese) }
                replyHandler(result.text, nil)
            }
        }
    }
}
