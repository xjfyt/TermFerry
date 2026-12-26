import Foundation
import WebKit
import UIKit

private enum NativeRequests {
    private static let maxBytes = 1024 * 1024
    private static let storageError = #"{"ok":false,"error":"storage"}"#
    private static let invalidRequest = #"{"ok":false,"error":"invalid"}"#

    /// Store only the host directory and preferences, never session state.
    private static func storageURL() throws -> URL {
        let files = FileManager.default
        let root = try files.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                 appropriateFor: nil, create: true)
        var directory = root.appendingPathComponent("TermFerry", isDirectory: true)
        try files.createDirectory(at: directory, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try directory.setResourceValues(values)
        return directory.appendingPathComponent("preferences.json")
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

    static func handle(_ json: String, files: FileTransfers) -> String {
        // Each byte in a saved string can expand to a six-byte JSON escape.
        guard json.utf8.count <= 6 * maxBytes + 512,
              let request = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
              let op = request["op"] as? String, request["local"] == nil else { return invalidRequest }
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

    init(entry: URL, host: UIViewController) {
        self.entry = entry
        picker = DocumentPicker(host: host, entry: entry)
        files = FileTransfers(queue: Self.queue, picker: picker)
    }

    func reset() {
        Self.queue.async { [files] in
            _ = NativeRequests.rust(#"{"op":"reset"}"#)
            files.reset()
        }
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
        Self.queue.async { [files] in
            let result = NativeRequests.handle(json, files: files)
            DispatchQueue.main.async { replyHandler(result, nil) }
        }
    }
}
