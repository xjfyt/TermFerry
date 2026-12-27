import Foundation
import Security

@main
enum SyncVaultTests {
    typealias Query = VaultStorage.Query
    static func main() throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let db = root.appendingPathComponent("account.sqlite3")
        var key: Data?
        var adds = 0
        var locked = false
        func check(_ query: Query) {
            precondition(query[kSecClass as String] as? String == kSecClassGenericPassword as String)
            precondition(query[kSecAttrService as String] as? String == "io.termferry.mobile.sync")
            precondition(query[kSecAttrAccount as String] as? String == "local-v1")
            precondition(query[kSecAttrSynchronizable as String] as? Bool == false)
        }
        let memory = VaultStorage(add: { query in
            check(query)
            precondition(query[kSecAttrAccessible as String] as? String == kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)
            adds += 1
            key = query[kSecValueData as String] as? Data
            return errSecSuccess
        }, update: { _, _ in fatalError("key replaced") }, remove: { _ in fatalError("key deleted") }, read: { query in
            check(query)
            precondition(query[kSecReturnData as String] as? Bool == true)
            if locked { return (errSecInteractionNotAllowed, nil) }
            if let key { return (errSecSuccess, key) }
            return (errSecItemNotFound, nil)
        })

        func object(_ text: String) -> Query {
            try! JSONSerialization.jsonObject(with: Data(text.utf8)) as! Query
        }
        var calls = 0
        func send(_ reply: Query, _ args: Query = [:]) -> SyncVault.Reply {
            var request: Query = ["op": "sync", "action": "status"]
            request.merge(args) { _, new in new }
            let result = SyncVault.handle(request, database: db, rust: { payload in
                calls += 1
                let envelope = object(payload)
                precondition(envelope.count == 3 && envelope["path"] as? String == db.path)
                precondition(envelope["key"] as? String == key?.base64EncodedString() && key?.count == 32)
                let command = envelope["request"] as! Query
                precondition(NSDictionary(dictionary: command).isEqual(to: request))
                return String(decoding: try! JSONSerialization.data(withJSONObject: reply), as: UTF8.self)
            }, store: memory)
            let body = object(result.text)
            precondition(body["openUrl"] == nil && body["recoveryCode"] == nil)
            precondition(body["key"] == nil && body["path"] == nil && body["request"] == nil)
            return result
        }

        let idle: Query = ["ok": true, "busy": false, "data": ["hosts": []]]
        precondition(send(idle, ["path": "other"]).text.contains("invalid"))
        precondition(send(idle, ["key": "overridden"]).text.contains("invalid"))
        precondition(adds == 0 && calls == 0)
        locked = true
        precondition(send(idle).text.contains("storage") && adds == 0)
        locked = false
        precondition(send(idle).busy == false && adds == 1 && calls == 1)
        let original = key
        try Data("opaque".utf8).write(to: db)
        let link = "https://auth.example/login?state=opaque"
        for url in [link, "http://127.0.0.1:8080/login", "http://localhost/login", "http://[::1]:8080/"] {
            let reply = send(["ok": true, "busy": true, "openUrl": url])
            precondition(reply.openURL?.absoluteString == url && reply.busy == true && !reply.text.contains("opaque"))
        }
        for url in ["file://host.example/document", "custom://callback", "https://", "http://auth.example",
                    "http://localhost.example/", "https://user@auth.example", "https://user:pass@auth.example",
                    "https://auth.example\n", "https://auth.example:65536", "https://auth.example\\@other.example"] {
            let reply = send(["ok": true, "busy": true, "openUrl": url])
            precondition(reply.openURL == nil && reply.text == SyncVault.browserError)
        }

        let code = "TF1-" + String(repeating: "a", count: 43)
        let recovery: Query = ["ok": true, "recoveryCode": code, "extra": "ignored"]
        let show: Query = ["action": "recovery", "language": "zh"]
        let native = send(recovery, show)
        precondition(native.recoveryCode == code && native.chinese && native.text == #"{"ok":true}"#)
        precondition(send(recovery).recoveryCode == nil)
        let failure = send(["ok": false, "error": "vault", "recoveryCode": code, "openUrl": link], show)
        precondition(failure.openURL == nil && failure.recoveryCode == nil && failure.text.contains("vault"))
        precondition(send(["ok": true], ["action": "connect"]).busy == nil)
        precondition(send(["ok": true, "key": "fixture"]).text.contains("invalid"))

        let host = String(repeating: "a", count: 32)
        let identity = String(repeating: "b", count: 32)
        let fingerprint = "SHA256:" + String(repeating: "a", count: 43)
        for action in ["trust", "forgetPin", "connect"] {
            var fields: Query = ["action": action, "generation": 17, "host": "demo.example",
                                 "port": 2222, "fingerprint": fingerprint]
            if action == "connect" {
                fields.merge(["hostId": host, "identityId": identity, "id": "session",
                              "username": "demo", "cols": 80, "rows": 24]) { _, v in v }
            }
            precondition(send(idle, fields).busy == false)
        }
        for choice in [identity, NSNull()] as [Any] {
            let fields: Query = ["action": "save", "generation": 18, "data": ["hosts": []],
                                 "binding": ["hostId": host, "identityId": choice]]
            precondition(send(idle, fields).busy == false)
        }
        let unexpected = send(["ok": true, "openUrl": link], ["action": "trust"])
        precondition(unexpected.openURL == nil && unexpected.text == SyncVault.browserError)
        let account: Query = [
            "ok": true,
            "identityList": [["id": identity, "label": "Test", "username": "demo", "kind": "key",
                              "hostIds": [host], "available": true, "publicKey": "ssh-ed25519 demo",
                              "fingerprint": fingerprint]],
            "knownHosts": [["host": "demo.example", "port": 22, "conflict": false, "fingerprint": fingerprint]],
            "accountPins": ["demo.example:22": fingerprint], "pinConflicts": []
        ]
        precondition(NSDictionary(dictionary: object(send(account).text)).isEqual(to: account))
        for row: Query in [["privateKey": "hidden"], ["hostIds": [["password": "hidden"]]],
                           ["label": ["key": "hidden"]]] {
            precondition(send(["ok": true, "identityList": [row]]).text.contains("invalid"))
        }
        precondition(send(["ok": true, "knownHosts": [["passphrase": "hidden"]]]).text.contains("invalid"))
        precondition(key == original && adds == 1)
        let before = calls
        key = Data(count: 31)
        precondition(send(idle).text.contains("storage"))
        key = nil
        precondition(send(idle).text.contains("storage"))
        try FileManager.default.moveItem(at: db, to: root.appendingPathComponent("account.sqlite3-wal"))
        precondition(send(idle).text.contains("storage"))
        precondition(adds == 1 && calls == before)
        print("iOS sync vault routing tests passed")
    }
}
