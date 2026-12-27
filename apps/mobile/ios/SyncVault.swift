import Foundation
import Security

/// The top-level transport envelope never comes from WebKit. Rust sees the
/// original request in a nested object and a separate device-only storage key.
enum SyncVault {
    struct Reply {
        var text: String
        var busy: Bool?
        var openURL: URL?
        var recoveryCode: String?
        var chinese = false
    }

    static let browserError = #"{"ok":false,"error":"browser"}"#
    private static let invalid = Reply(text: #"{"ok":false,"error":"invalid"}"#)
    private static let storage = Reply(text: #"{"ok":false,"error":"storage"}"#)
    private static let identityFields: Set<String> = ["id", "label", "username", "kind", "available",
                                                       "reason", "hostIds", "fingerprint", "publicKey"]
    private static let hostFields: Set<String> = ["host", "port", "fingerprint", "conflict"]

    private static func deviceKey(database: URL, store: VaultStorage) -> Data? {
        var query: VaultStorage.Query = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "io.termferry.mobile.sync",
            kSecAttrAccount as String: "local-v1",
            kSecAttrSynchronizable as String: false
        ]
        var read = query
        read[kSecReturnData as String] = true
        read[kSecMatchLimit as String] = kSecMatchLimitOne
        let (status, result) = store.read(read)
        if status == errSecSuccess {
            guard let key = result as? Data, key.count == 32 else { return nil }
            return key
        }
        // Never replace a lost key, even if SQLite left only a journal behind.
        guard status == errSecItemNotFound,
              let files = try? FileManager.default.contentsOfDirectory(atPath: database.deletingLastPathComponent().path),
              !files.contains(where: { $0.hasPrefix(database.lastPathComponent) }) else { return nil }
        var key = Data(count: 32)
        let randomStatus = key.withUnsafeMutableBytes { bytes in
            SecRandomCopyBytes(kSecRandomDefault, bytes.count, bytes.baseAddress!)
        }
        guard randomStatus == errSecSuccess else { return nil }
        query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        query[kSecValueData as String] = key
        guard store.add(query) == errSecSuccess else { return nil }
        return key
    }

    private static func loginURL(_ text: String) -> URL? {
        guard text.utf8.count <= 16 * 1024,
              !text.contains("\\"), text.rangeOfCharacter(from: .whitespacesAndNewlines) == nil,
              text.rangeOfCharacter(from: .controlCharacters) == nil,
              let parts = URLComponents(string: text),
              let scheme = parts.scheme?.lowercased(), let host = parts.host?.lowercased(), !host.isEmpty,
              parts.user == nil, parts.password == nil,
              let separator = text.range(of: "://"),
              !text[separator.upperBound...].prefix(while: { !"/?#".contains($0) }).contains("%"),
              (1...65535).contains(parts.port ?? 443),
              scheme == "https" || (scheme == "http" && ["localhost", "127.0.0.1", "[::1]", "::1"].contains(host))
        else { return nil }
        return parts.url
    }

    // Never pass raw vault records to WebKit, including on a schema mismatch.
    private static func publicRows(_ value: Any?, fields: Set<String>) -> Bool {
        guard let value else { return true }
        guard let rows = value as? [VaultStorage.Query] else { return false }
        return rows.allSatisfy { row in
            row.allSatisfy { key, field in
                guard fields.contains(key) else { return false }
                if key == "hostIds" { return field is [String] }
                return field is String || field is NSNumber || field is NSNull
            }
        }
    }

    // Rust owns the action schema, including trust edits and identity bindings.
    static func handle(_ request: VaultStorage.Query, database: URL, rust: (String) -> String,
                       store: VaultStorage = .device) -> Reply {
        guard request["op"] as? String == "sync", let action = request["action"] as? String,
              !action.isEmpty, request["key"] == nil, request["path"] == nil, request["request"] == nil
        else { return invalid }
        guard var key = deviceKey(database: database, store: store) else { return storage }
        defer { key.resetBytes(in: 0..<key.count) }
        let envelope: VaultStorage.Query = ["path": database.path, "key": key.base64EncodedString(), "request": request]
        guard let input = try? JSONSerialization.data(withJSONObject: envelope),
              var reply = try? JSONSerialization.jsonObject(with: Data(rust(String(decoding: input, as: UTF8.self)).utf8))
                as? VaultStorage.Query, let ok = reply["ok"] as? Bool else { return invalid }
        let open = reply.removeValue(forKey: "openUrl")
        let code = reply.removeValue(forKey: "recoveryCode")
        let busy = reply["busy"] as? Bool
        guard reply["key"] == nil, reply["path"] == nil, reply["request"] == nil,
              publicRows(reply["identityList"], fields: identityFields),
              publicRows(reply["knownHosts"], fields: hostFields) else { return invalid }
        if action == "recovery" && ok {
            guard let code = code as? String, code.hasPrefix("TF1-"), code.utf8.count == 47 else { return invalid }
            return Reply(text: #"{"ok":true}"#, busy: busy, recoveryCode: code,
                         chinese: request["language"] as? String == "zh")
        }
        guard let data = try? JSONSerialization.data(withJSONObject: reply) else { return invalid }
        var result = Reply(text: String(decoding: data, as: UTF8.self), busy: busy)
        if ok, let open, !(open is NSNull) {
            guard action == "status", let text = open as? String, let url = loginURL(text)
            else { return Reply(text: browserError) }
            result.openURL = url
        }
        return result
    }
}
