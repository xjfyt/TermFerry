import Foundation
import Security

/// Called on the bridge's serial queue. Stored secrets are only ever sent to
/// the native Rust entry point, never returned in a WebKit reply.
enum CredentialVault {
    private static let ok = #"{"ok":true}"#
    private static let storage = #"{"ok":false,"error":"storage"}"#
    private static let mismatch = #"{"ok":false,"error":"mismatch"}"#
    private static let missing = #"{"ok":false,"error":"missing"}"#

    private struct Login: Codable {
        let host: String
        let port: UInt16
        let username: String
        let fingerprint: String
        let password: String?
        let privateKey: String?
        let passphrase: String?

        var valid: Bool {
            !host.isEmpty && host.utf8.count <= 1024 && port != 0 &&
            !username.isEmpty && username.utf8.count <= 512 &&
            fingerprint.hasPrefix("SHA256:") && fingerprint.utf8.count == 50 &&
            ((password?.isEmpty == false && privateKey == nil && passphrase == nil) ||
             (privateKey?.isEmpty == false && password == nil))
        }

        func matches(_ other: Login) -> Bool {
            // Swift's == accepts canonically equivalent Unicode spellings.
            // SSH identities must match the exact bytes used at sign-in.
            port == other.port && host.utf8.elementsEqual(other.host.utf8) &&
            username.utf8.elementsEqual(other.username.utf8) &&
            fingerprint.utf8.elementsEqual(other.fingerprint.utf8)
        }
    }

    static func handle(_ request: [String: Any], rust: (String) -> String) -> String {
        guard let op = request["op"] as? String,
              let slot = request["slot"] as? String, slot.utf8.count == 32,
              slot.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
        else { return mismatch }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "io.termferry.mobile.ssh",
            kSecAttrAccount as String: slot,
            kSecAttrSynchronizable as String: false
        ]
        switch op {
        case "vaultDelete":
            let status = SecItemDelete(query as CFDictionary)
            return status == errSecSuccess || status == errSecItemNotFound ? ok : storage
        case "vaultSave":
            guard let login = decode(request), login.valid,
                  let data = try? JSONEncoder().encode(login), data.count <= 1024 * 1024
            else { return mismatch }
            let values: [String: Any] = [
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                kSecValueData as String: data
            ]
            let item = query.merging(values) { _, new in new }
            let status = SecItemAdd(item as CFDictionary, nil)
            if status == errSecDuplicateItem {
                return SecItemUpdate(query as CFDictionary, values as CFDictionary) == errSecSuccess ? ok : storage
            }
            return status == errSecSuccess ? ok : storage
        case "vaultInfo", "connectSaved":
            var lookup = query
            lookup[kSecReturnData as String] = true
            lookup[kSecMatchLimit as String] = kSecMatchLimitOne
            var result: CFTypeRef?
            let status = SecItemCopyMatching(lookup as CFDictionary, &result)
            if status == errSecItemNotFound {
                return op == "vaultInfo" ? #"{"ok":true,"kind":null}"# : missing
            }
            guard status == errSecSuccess, let data = result as? Data,
                  let login = try? JSONDecoder().decode(Login.self, from: data), login.valid
            else { return storage }
            if op == "vaultInfo" {
                return login.password == nil ? #"{"ok":true,"kind":"key"}"# : #"{"ok":true,"kind":"password"}"#
            }
            guard request["password"] == nil, request["privateKey"] == nil, request["passphrase"] == nil,
                  let target = decode(request), login.matches(target),
                  let id = request["id"] as? String, let cols = request["cols"], let rows = request["rows"]
            else { return mismatch }
            var connect: [String: Any] = [
                "op": "connect", "id": id, "cols": cols, "rows": rows,
                "host": login.host, "port": login.port, "username": login.username, "fingerprint": login.fingerprint
            ]
            connect["password"] = login.password
            connect["privateKey"] = login.privateKey
            connect["passphrase"] = login.passphrase
            guard let payload = try? JSONSerialization.data(withJSONObject: connect) else { return storage }
            return rust(String(decoding: payload, as: UTF8.self))
        default:
            return mismatch
        }
    }

    private static func decode(_ request: [String: Any]) -> Login? {
        guard let data = try? JSONSerialization.data(withJSONObject: request) else { return nil }
        return try? JSONDecoder().decode(Login.self, from: data)
    }
}
