import Foundation
import Security

@main
enum CredentialVaultTests {
    typealias Query = VaultStorage.Query

    static func main() {
        let slot = String(repeating: "a", count: 32)
        let pin = "SHA256:" + String(repeating: "b", count: 43)
        var items = [String: Query]()
        func service(_ query: Query) -> String {
            precondition(query[kSecAttrSynchronizable as String] as? Bool == false)
            return query[kSecAttrService as String] as! String
        }
        func index(_ query: Query) -> String {
            service(query) + "/" + (query[kSecAttrAccount as String] as! String)
        }
        let memory = VaultStorage(add: { row in
            let key = index(row)
            precondition((row[kSecAttrAccessible as String] as? String)
                         == kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)
            if items[key] != nil { return errSecDuplicateItem }
            items[key] = row
            return errSecSuccess
        }, update: { query, changes in
            let key = index(query)
            guard let row = items[key] else { return errSecItemNotFound }
            items[key] = row.merging(changes) { _, new in new }
            return errSecSuccess
        }, remove: { query in
            items.removeValue(forKey: index(query)) == nil ? errSecItemNotFound : errSecSuccess
        }, read: { query in
            if query[kSecReturnAttributes as String] as? Bool == true {
                precondition(query[kSecReturnData as String] == nil)
                precondition(query[kSecMatchLimit as String] as? String == kSecMatchLimitAll as String)
                let rows = items.values.filter { service($0) == service(query) }.map { item in
                    item.filter { $0.key != kSecValueData as String }
                }
                return rows.isEmpty ? (errSecItemNotFound, nil) : (errSecSuccess, rows)
            }
            guard let row = items[index(query)] else { return (errSecItemNotFound, nil) }
            return (errSecSuccess, row[kSecValueData as String])
        })
        func object(_ text: String) -> Query {
            try! JSONSerialization.jsonObject(with: Data(text.utf8)) as! Query
        }
        var lastConnect: Query = [:]
        func send(_ op: String, _ arguments: Query = [:]) -> Query {
            var request = arguments
            request["op"] = op
            let result = CredentialVault.handle(request, rust: { command in
                lastConnect = object(command)
                return #"{"ok":true}"#
            }, prepareKey: { json in
                let input = object(json)
                if input["privateKey"] as? String == "bad" { return #"{"ok":false,"error":"key"}"# }
                precondition(input.keys.allSatisfy { ["privateKey", "passphrase"].contains($0) })
                return #"{"ok":true,"privateKey":"fixture-secret","publicKey":"sample-line","fingerprint":"client"}"#
            }, store: memory)
            precondition(!result.contains("fixture-secret") && !result.contains("passphrase"))
            return object(result)
        }
        let key = ["keyId": slot]
        let identity: Query = ["keyId": slot, "name": " 测试 ", "privateKey": "sample", "passphrase": "临时测试"]
        var login: Query = ["host": "demo.example", "port": 22, "username": "demo", "fingerprint": pin,
                            "id": "test", "cols": 72, "rows": 30, "via": "session", "slot": slot]
        login["password"] = "host-only"
        precondition(send("vaultSave", login)["ok"] as? Bool == true)
        precondition((send("identityList")["identities"] as? [Query])?.isEmpty == true)
        precondition(send("identityCreate", ["keyId": slot, "name": "Name", "privateKey": "bad"])["error"] as? String == "key")
        precondition(send("identityCreate", identity)["ok"] as? Bool == true)
        precondition(send("identityCreate", identity)["error"] as? String == "exists")
        let info = send("identityList")["identities"] as! [[String: String]]
        precondition(info == [["name": "测试", "keyId": slot, "publicKey": "sample-line", "fingerprint": "client"]])
        login["password"] = nil
        precondition(send("connectSaved", login)["ok"] as? Bool == true)
        precondition(lastConnect["via"] as? String == "session" && lastConnect["password"] as? String == "host-only")
        login["host"] = "second.example"
        precondition(send("connectSaved", login)["error"] as? String == "mismatch")
        login["keyId"] = slot
        precondition(send("connectIdentity", login)["ok"] as? Bool == true)
        precondition(lastConnect["privateKey"] as? String == "fixture-secret")
        precondition(lastConnect["passphrase"] as? String == "临时测试")
        precondition(lastConnect["fingerprint"] as? String == pin && lastConnect["via"] as? String == "session")
        precondition(lastConnect["password"] == nil && lastConnect["slot"] == nil && lastConnect["keyId"] == nil)
        precondition(send("identityDelete", key)["ok"] as? Bool == true)
        precondition(send("connectIdentity", login)["error"] as? String == "missing")
        precondition(send("vaultInfo", ["slot": slot])["kind"] as? String == "password")
        precondition(send("identityCreate", ["keyId": slot, "name": "Generated"])["ok"] as? Bool == true)
        login["interactive"] = true
        precondition(send("connectIdentity", login)["error"] as? String == "mismatch")
        print("iOS vault routing tests passed")
    }
}
