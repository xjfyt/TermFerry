import Foundation

@MainActor
final class DocumentPicker {
    var selected: ((URL?) -> Void)?
    var export: URL?
    var result: [String: Any]?
    private var ticket: UUID?

    func dismiss(_ id: UUID) {
        if id == ticket { selected = nil }
    }

    func show(ticket: UUID, export: URL?, selected: @escaping (URL?) -> Void) {
        self.ticket = ticket
        self.export = export
        self.selected = selected
    }

    func notify(_ result: [String: Any]) { self.result = result }

    func waitFor(_ ready: () -> Bool) async throws {
        for _ in 0..<500 {
            if ready() { return }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        fatalError("Missing picker event")
    }

    func choose(_ url: URL?) async throws -> [String: Any] {
        try await waitFor { selected != nil }
        result = nil
        selected?(url)
        selected = nil
        try await waitFor { result != nil }
        return result!
    }
}

@main
struct FileTransfersTests {
    @MainActor static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let picker = DocumentPicker()
        let queue = DispatchQueue(label: "test")
        let files = FileTransfers(queue: queue, picker: picker, temporaryDirectory: root)
        let token = "0123456789abcdef0123456789abcdef"
        let invalid = #"{"ok":false,"error":"invalid"}"#
        let ok = #"{"ok":true}"#
        var cache: URL?
        let manager = FileManager.default
        func send(_ op: String, _ fields: [String: String] = [:], reply: String = #"{"ok":true}"#) -> String {
            let request = ["token": token, "id": "shell", "path": "/example"].merging(fields) { _, new in new }
            return queue.sync {
                files.handle(op, request) { json in
                    let message = try! JSONSerialization.jsonObject(with: Data(json.utf8)) as! [String: String]
                    let local = URL(fileURLWithPath: message["local"]!)
                    precondition(local.path.hasPrefix(root.path + "/TermFerryTransfers/"))
                    precondition(manager.fileExists(atPath: local.path) == (op == "upload"))
                    cache = local
                    return reply
                }
            }
        }
        func event(_ kind: String, session: String = "shell") {
            queue.sync { files.observe(#"{"events":[{"id":"\#(session)","type":"\#(kind)","token":"\#(token)"}]}"#) }
        }
        for value in [token.uppercased(), token + "1", "../file", ""] {
            precondition(send("download", ["token": value]) == invalid)
        }
        precondition(send("download", ["local": "/path"]) == invalid)
        precondition(send("upload") == invalid)
        precondition(send("download") == ok)
        precondition(send("pickUpload").contains("busy"))
        precondition(send("discardFile", ["token": String(token.reversed())]) == ok)
        let data = Data(repeating: 17, count: 150_000)
        try data.write(to: cache!, options: .withoutOverwriting)
        event("transferred", session: "other")
        precondition(send("exportDownload", ["name": "file"]) == invalid)
        event("transferred")
        for value in ["", " ", ".", "..", "../file", "a/b", "a\\b", "a/\u{301}b", "\u{0}",
                      "\u{202e}name", String(repeating: "a", count: 256)] {
            precondition(send("exportDownload", ["name": value]) == invalid)
        }
        precondition(send("exportDownload", ["name": "Payload"]) == ok)
        try await picker.waitFor { picker.export != nil }
        let exported = try Data(contentsOf: picker.export!)
        precondition(exported == data && picker.export!.lastPathComponent == "Payload")
        let done = try await picker.choose(picker.export)
        precondition(done["ok"] as? Bool == true && !manager.fileExists(atPath: picker.export!.path))

        let source = root.appendingPathComponent("样本'\u{22}.bin")
        try data.write(to: source)
        let link = root.appendingPathComponent("symlink")
        try manager.createSymbolicLink(at: link, withDestinationURL: source)
        let target = root.appendingPathComponent("target")
        let progress = Progress(totalUnitCount: 1)
        precondition((try? FileTransfers.copyRegularFile(link, to: target, cancelled: progress)) == nil)
        precondition(!manager.fileExists(atPath: target.path))
        try Data([1]).write(to: target)
        precondition((try? FileTransfers.copyRegularFile(source, to: target, cancelled: progress)) == nil)
        precondition((try? Data(contentsOf: target)) == Data([1]))
        precondition(send("pickUpload") == ok)
        let imported = try await picker.choose(source)
        precondition(imported["name"] as? String == source.lastPathComponent && imported["size"] as? Int == data.count)
        precondition(send("upload") == ok)
        let staged = try Data(contentsOf: cache!)
        precondition(staged == data)
        event("transferred")
        precondition(!manager.fileExists(atPath: cache!.path))

        precondition(send("pickUpload") == ok)
        let cancelled = try await picker.choose(nil)
        precondition(cancelled["error"] as? String == "cancelled")
        precondition(send("pickUpload") == ok)
        try await picker.waitFor { picker.selected != nil }
        let stale = picker.selected!
        queue.sync { files.reset() }
        stale(source)
        try await picker.waitFor { picker.selected == nil }
        precondition(send("upload") == invalid)

        let large = try FileHandle(forWritingTo: source)
        try large.truncate(atOffset: 128 * 1024 * 1024 + 1)
        try large.close()
        precondition(send("pickUpload") == ok)
        let rejected = try await picker.choose(source)
        precondition(rejected["error"] as? String == "limit")
        let denied = #"{"ok": false, "error":"closed"}"#
        precondition(send("download", reply: denied) == denied)
        precondition(!manager.fileExists(atPath: cache!.deletingLastPathComponent().path))
        precondition(send("download") == ok)
        event("fileError")
        precondition(!manager.fileExists(atPath: cache!.deletingLastPathComponent().path))
        precondition(send("download") == ok)
        queue.sync { files.close(session: "shell") }
        let leftovers = try manager.contentsOfDirectory(atPath: root.appendingPathComponent("TermFerryTransfers").path)
        precondition(leftovers.isEmpty)
        print("iOS file transfer tests passed")
    }
}
