import Foundation
import Security

/// Injectable for testing with in-memory records and no access to the host keychain.
struct VaultStorage {
    typealias Query = [String: Any]
    var add: (Query) -> OSStatus
    var update: (Query, Query) -> OSStatus
    var remove: (Query) -> OSStatus
    var read: (Query) -> (OSStatus, Any?)

    static let device = VaultStorage(
        add: { SecItemAdd($0 as CFDictionary, nil) },
        update: { SecItemUpdate($0 as CFDictionary, $1 as CFDictionary) },
        remove: { SecItemDelete($0 as CFDictionary) },
        read: { query in
            var result: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &result)
            return (status, result)
        }
    )
}

/// Called on the bridge's serial queue. Stored secrets are only ever sent to
/// the native Rust entry point, never returned in a WebKit reply.
enum CredentialVault {
    private static let ok = #"{"ok":true}"#
    private static let storage = #"{"ok":false,"error":"storage"}"#
    private static let mismatch = #"{"ok":false,"error":"mismatch"}"#
    private static let missing = #"{"ok":false,"error":"missing"}"#
    private static let invalid = #"{"ok":false,"error":"invalid"}"#
    private static let keyError = #"{"ok":false,"error":"key"}"#

    private struct Login: Codable {
        let host: String
        let port: UInt16
        let username: String
        let fingerprint: String
        let password: String?
        let privateKey: String?
        let passphrase: String?

        var validTarget: Bool {
            !host.isEmpty && host.utf8.count <= 1024 && port != 0 &&
            !username.isEmpty && username.utf8.count <= 512 &&
            fingerprint.hasPrefix("SHA256:") && fingerprint.utf8.count == 50
        }

        var valid: Bool {
            validTarget &&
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

    private struct PublicInfo: Codable {
        let name: String
        let publicKey: String
        let fingerprint: String
    }

    private struct Identity: Codable {
        let privateKey: String
        let passphrase: String?
    }

    private static func validID(_ slot: String) -> Bool {
        slot.utf8.count == 32 && slot.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
    }

    static func handle(_ request: [String: Any], rust: (String) -> String,
                       prepareKey: (String) -> String, store: VaultStorage = .device) -> String {
        guard let op = request["op"] as? String else { return invalid }
        let reusable = ["identityList", "identityCreate", "identityDelete", "connectIdentity"].contains(op)
        var query: VaultStorage.Query = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: reusable ? "io.termferry.mobile.identity" : "io.termferry.mobile.ssh",
            kSecAttrSynchronizable as String: false
        ]
        if op == "identityList" { return list(query, store: store) }
        guard let slot = request[reusable ? "keyId" : "slot"] as? String, validID(slot) else { return invalid }
        query[kSecAttrAccount as String] = slot
        switch op {
        case "vaultDelete", "identityDelete":
            let status = store.remove(query)
            return status == errSecSuccess || status == errSecItemNotFound ? ok : storage
        case "vaultSave":
            guard let login = decode(request), login.valid else { return mismatch }
            return save(login, query: query, replace: true, store: store)
        case "identityCreate":
            return create(request, query: query, prepareKey: prepareKey, store: store)
        case "vaultInfo", "connectSaved", "connectIdentity":
            query[kSecReturnData as String] = true
            query[kSecMatchLimit as String] = kSecMatchLimitOne
            let (status, result) = store.read(query)
            if status == errSecItemNotFound {
                return op == "vaultInfo" ? #"{"ok":true,"kind":null}"# : missing
            }
            guard status == errSecSuccess, let data = result as? Data else { return storage }
            if reusable {
                guard let identity = try? JSONDecoder().decode(Identity.self, from: data) else { return storage }
                return connect(request, password: nil, key: identity.privateKey,
                               passphrase: identity.passphrase, rust: rust)
            }
            guard let login = try? JSONDecoder().decode(Login.self, from: data), login.valid else { return storage }
            if op == "vaultInfo" {
                return login.password == nil ? #"{"ok":true,"kind":"key"}"# : #"{"ok":true,"kind":"password"}"#
            }
            guard let target = decode(request), login.matches(target) else { return mismatch }
            return connect(request, password: login.password, key: login.privateKey,
                           passphrase: login.passphrase, rust: rust)
        default:
            return invalid
        }
    }

    private static func save(_ item: some Encodable, query: VaultStorage.Query,
                             replace: Bool, store: VaultStorage) -> String {
        guard let data = try? JSONEncoder().encode(item), data.count <= 1024 * 1024 else { return storage }
        let values: VaultStorage.Query = [
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecValueData as String: data
        ]
        let status = store.add(query.merging(values) { _, new in new })
        if status == errSecDuplicateItem {
            guard replace else { return #"{"ok":false,"error":"exists"}"# }
            return store.update(query, values) == errSecSuccess ? ok : storage
        }
        return status == errSecSuccess ? ok : storage
    }

    private static func list(_ service: VaultStorage.Query, store: VaultStorage) -> String {
        var query = service
        // Listing keys only reads public metadata, never the private key payloads.
        query[kSecReturnAttributes as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitAll
        let (status, result) = store.read(query)
        if status == errSecItemNotFound { return #"{"ok":true,"identities":[]}"# }
        guard status == errSecSuccess, let rows = result as? [VaultStorage.Query] else { return storage }
        var publicInfo = [[String: String]]()
        for row in rows {
            guard let slot = row[kSecAttrAccount as String] as? String, validID(slot),
                  let data = row[kSecAttrGeneric as String] as? Data,
                  let item = try? JSONDecoder().decode(PublicInfo.self, from: data) else { return storage }
            publicInfo.append(["keyId": slot, "name": item.name, "fingerprint": item.fingerprint,
                               "publicKey": item.publicKey])
        }
        let reply: [String: Any] = ["ok": true, "identities": publicInfo]
        return json(reply) ?? storage
    }

    private static func create(_ request: VaultStorage.Query, query: VaultStorage.Query,
                               prepareKey: (String) -> String, store: VaultStorage) -> String {
        guard let name = request["name"] as? String, name.utf16.count <= 96,
              !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !name.unicodeScalars.contains(where: {
                  CharacterSet.controlCharacters.contains($0) ||
                  (0x202a...0x202e).contains($0.value) || (0x2066...0x2069).contains($0.value)
              }) else { return invalid }
        var args = [String: String]()
        if let raw = request["privateKey"] {
            guard let key = raw as? String, !key.isEmpty, key.utf8.count <= 128 * 1024 else { return invalid }
            args["privateKey"] = key
        }
        if let raw = request["passphrase"] {
            guard let pass = raw as? String, pass.utf16.count <= 8192 else { return invalid }
            if !pass.isEmpty { args["passphrase"] = pass }
        }
        guard let payload = json(args),
              let result = try? JSONSerialization.jsonObject(with: Data(prepareKey(payload).utf8)) as? [String: Any],
              result["ok"] as? Bool == true, let key = result["privateKey"] as? String, !key.isEmpty,
              let line = result["publicKey"] as? String, let fingerprint = result["fingerprint"] as? String
        else { return keyError }
        let info = PublicInfo(name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                              publicKey: line, fingerprint: fingerprint)
        var item = query
        guard let metadata = try? JSONEncoder().encode(info) else { return storage }
        item[kSecAttrGeneric as String] = metadata
        let identity = Identity(privateKey: key, passphrase: args["passphrase"])
        return save(identity, query: item, replace: false, store: store)
    }

    private static func connect(_ request: VaultStorage.Query, password: String?, key: String?,
                                passphrase: String?, rust: (String) -> String) -> String {
        guard request["password"] == nil, request["privateKey"] == nil, request["passphrase"] == nil,
              request["interactive"] == nil, let target = decode(request), target.validTarget,
              let id = request["id"] as? String, let cols = request["cols"], let rows = request["rows"]
        else { return mismatch }
        var command: VaultStorage.Query = [
            "op": "connect", "id": id, "cols": cols, "rows": rows, "host": target.host,
            "port": target.port, "username": target.username, "fingerprint": target.fingerprint
        ]
        if let raw = request["via"] {
            guard let route = raw as? String, !route.isEmpty, route.utf8.count <= 128 else { return mismatch }
            command["via"] = route
        }
        command["password"] = password
        command["privateKey"] = key
        command["passphrase"] = passphrase
        guard let payload = json(command) else { return storage }
        return rust(payload)
    }

    private static func json(_ object: [String: Any]) -> String? {
        guard let data = try? JSONSerialization.data(withJSONObject: object) else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    private static func decode(_ request: [String: Any]) -> Login? {
        guard let data = try? JSONSerialization.data(withJSONObject: request) else { return nil }
        return try? JSONDecoder().decode(Login.self, from: data)
    }
}
