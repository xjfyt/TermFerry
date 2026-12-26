import Foundation
import Darwin

/// State changes run on the bridge's serial queue. File-provider coordination
/// and copying run separately so a slow iCloud document cannot stall SSH.
final class FileTransfers: @unchecked Sendable {
    private static let ok = #"{"ok":true}"#
    private static let invalid = #"{"ok":false,"error":"invalid"}"#
    private static let busy = #"{"ok":false,"error":"busy"}"#
    private static let storage = #"{"ok":false,"error":"storage"}"#
    private static let limit = 128 * 1024 * 1024

    private final class Slot {
        enum Phase { case picking, picked, uploading, downloading, downloaded, exporting }
        let ticket = UUID()
        let token: String
        let directory: URL
        let payload: URL
        let cancelled = Progress(totalUnitCount: 1)
        var phase: Phase
        var session: String?

        init(root: URL, token: String, phase: Phase) throws {
            self.token = token
            self.phase = phase
            var directory = root.appendingPathComponent(ticket.uuidString, isDirectory: true)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                attributes: [.protectionKey: FileProtectionType.complete])
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            do {
                try directory.setResourceValues(values)
            } catch {
                try? FileManager.default.removeItem(at: directory)
                throw error
            }
            self.directory = directory
            payload = directory.appendingPathComponent("payload", isDirectory: false)
        }
    }

    private let queue: DispatchQueue
    private let io = DispatchQueue(label: "io.termferry.mobile.documents", qos: .userInitiated)
    private let picker: DocumentPicker
    private let root: URL
    private var slot: Slot?

    init(queue: DispatchQueue, picker: DocumentPicker,
         temporaryDirectory: URL = FileManager.default.temporaryDirectory) {
        self.queue = queue
        self.picker = picker
        root = temporaryDirectory.appendingPathComponent("TermFerryTransfers", isDirectory: true)
        // The app supports a single scene. Remove leftovers of a terminated process.
        queue.async { [root] in try? FileManager.default.removeItem(at: root) }
    }

    func reset() {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let previous = slot else { return }
        slot = nil
        previous.cancelled.cancel()
        DispatchQueue.main.async { self.picker.dismiss(previous.ticket) }
        try? FileManager.default.removeItem(at: previous.directory)
    }

    func close(session: String) {
        dispatchPrecondition(condition: .onQueue(queue))
        if slot?.session == session { reset() }
    }

    // Gate the system export sheet on Rust's success event. A file existing
    // in the cache by itself does not prove that all of its bytes arrived.
    func observe(_ response: String) {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let current = slot, let session = current.session,
              response.contains(current.token) || response.contains("\"closed\""),
              let batch = try? JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any],
              let events = batch["events"] as? [[String: Any]] else { return }
        for event in events where event["id"] as? String == session {
            let kind = event["type"] as? String
            if kind == "closed" { reset(); return }
            guard event["token"] as? String == current.token else { continue }
            if kind == "fileError" { reset(); return }
            if kind == "transferred" {
                if current.phase == .downloading { current.phase = .downloaded }
                else if current.phase == .uploading { reset(); return }
            }
        }
    }

    func handle(_ op: String, _ request: [String: Any], rust: (String) -> String) -> String {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let token = request["token"] as? String, token.utf8.count == 32,
              token.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
              request["local"] == nil else { return Self.invalid }
        do {
            switch op {
            case "discardFile":
                if slot?.token == token { reset() }
                return Self.ok
            case "pickUpload":
                guard slot == nil else { return Self.busy }
                let current = try Slot(root: root, token: token, phase: .picking)
                slot = current
                present(current, export: nil)
                return Self.ok
            case "exportDownload":
                guard let current = slot, current.token == token, current.phase == .downloaded,
                      let name = request["name"] as? String, Self.validName(name) else { return Self.invalid }
                // A separate folder also permits names matching "payload" on APFS.
                let folder = current.directory.appendingPathComponent("export", isDirectory: true)
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
                let url = folder.appendingPathComponent(name, isDirectory: false)
                try FileManager.default.moveItem(at: current.payload, to: url)
                current.phase = .exporting
                present(current, export: url)
                return Self.ok
            case "upload", "download":
                guard let id = request["id"] as? String, !id.isEmpty,
                      let remote = request["path"] as? String, remote.hasPrefix("/") else { return Self.invalid }
                let current: Slot
                if op == "download" {
                    guard slot == nil else { return Self.busy }
                    current = try Slot(root: root, token: token, phase: .downloading)
                    slot = current
                } else {
                    guard let selected = slot, selected.token == token,
                          selected.phase == .picked else { return Self.invalid }
                    current = selected
                    current.phase = .uploading
                }
                current.session = id
                let message = ["op": op, "id": id, "token": token, "path": remote, "local": current.payload.path]
                let response = rust(String(decoding: try JSONSerialization.data(withJSONObject: message), as: UTF8.self))
                let reply = try? JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any]
                if reply?["ok"] as? Bool != true { reset() }
                return response
            default:
                return Self.invalid
            }
        } catch {
            if slot?.token == token { reset() }
            return Self.storage
        }
    }

    static func validName(_ name: String) -> Bool {
        name.utf8.count <= 255 && !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        name != "." && name != ".." && name.unicodeScalars.allSatisfy { scalar in
            scalar != "/" && scalar != "\\" && scalar.properties.generalCategory != .control &&
            !(0x202a...0x202e).contains(scalar.value) && !(0x2066...0x2069).contains(scalar.value)
        }
    }

    private func present(_ current: Slot, export: URL?) {
        DispatchQueue.main.async {
            self.picker.show(ticket: current.ticket, export: export) { url in
                self.queue.async {
                    guard self.slot === current else { return }
                    guard let url else { self.finish(current, error: "cancelled"); return }
                    if export != nil {
                        self.finish(current)
                    } else {
                        self.io.async {
                            do {
                                let size = try Self.copyDocument(url, to: current.payload, cancelled: current.cancelled)
                                self.queue.async { self.finish(current, name: url.lastPathComponent, size: size) }
                            } catch {
                                let reason = error is TooLarge ? "limit" : "storage"
                                self.queue.async { self.finish(current, error: reason) }
                            }
                        }
                    }
                }
            }
        }
    }

    private func finish(_ current: Slot, name: String? = nil, size: Int? = nil, error: String? = nil) {
        guard slot === current else { return }
        var result: [String: Any] = ["token": current.token, "ok": error == nil]
        if let name, let size {
            current.phase = .picked
            result["name"] = name
            result["size"] = size
        } else {
            if let error { result["error"] = error }
            reset()
        }
        DispatchQueue.main.async { [result] in self.picker.notify(result) }
    }

    private struct TooLarge: Error {}

    private static func copyDocument(_ url: URL, to target: URL, cancelled: Progress) throws -> Int {
        guard url.isFileURL, validName(url.lastPathComponent) else { throw CocoaError(.fileReadInvalidFileName) }
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        var issue: NSError?
        var result: Result<Int, Error> = .failure(CocoaError(.fileReadUnknown))
        let coordinator = NSFileCoordinator()
        cancelled.cancellationHandler = { coordinator.cancel() }
        defer { cancelled.cancellationHandler = nil }
        guard !cancelled.isCancelled else { throw CocoaError(.userCancelled) }
        coordinator.coordinate(readingItemAt: url, options: .withoutChanges, error: &issue) { source in
            result = Result { try copyRegularFile(source, to: target, cancelled: cancelled) }
        }
        if let issue { throw issue }
        return try result.get()
    }

    static func copyRegularFile(_ url: URL, to target: URL, cancelled: Progress) throws -> Int {
        let source = open(url.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard source >= 0 else { throw CocoaError(.fileReadUnknown) }
        let input = FileHandle(fileDescriptor: source, closeOnDealloc: true)
        defer { try? input.close() }
        var attrs = stat()
        guard fstat(source, &attrs) == 0, attrs.st_mode & S_IFMT == S_IFREG else {
            throw CocoaError(.fileReadUnsupportedScheme)
        }
        guard attrs.st_size <= limit else { throw TooLarge() }
        let fd = open(target.path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw CocoaError(.fileWriteUnknown) }
        let output = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? output.close() }
        var count = 0
        while !cancelled.isCancelled {
            guard let data = try input.read(upToCount: 64 * 1024), !data.isEmpty else {
                guard count == attrs.st_size else { throw CocoaError(.fileReadUnknown) }
                try output.close()
                return count
            }
            count += data.count
            guard count <= limit else { throw TooLarge() }
            try output.write(contentsOf: data)
        }
        throw CocoaError(.userCancelled)
    }
}
