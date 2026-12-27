import Foundation
import WebKit

@main
enum BrowserRouteTests {
    typealias Message = [String: Any]

    @MainActor
    static func main() async throws {
        let id = String(repeating: "a", count: 32)
        let rule = String(repeating: "b", count: 32)
        let other = String(repeating: "c", count: 32)
        let open: Message = ["id": id, "rule": rule, "op": "browse", "zh": true,
                             "port": 18080, "path": "/admin?filter=A%20B#list"]
        func changed(_ key: String, _ value: Any) -> Message {
            var copy = open
            copy[key] = value
            return copy
        }
        let route = BrowserRoute(open)!
        precondition(route.chinese && route.url.absoluteString == "http://127.0.0.1:18080/admin?filter=A%20B#list")
        let invalid: [String: [Any]] = [
            "id": ["", rule.uppercased(), id + "x", 1], "rule": ["bad", id + "\n"],
            "port": ["18080", true, 0, -1, 3.5, 65536], "https": [true, false, NSNull(), 0, "https"], "zh": ["true", 1],
            "path": ["", "//other.example/", "external", "/x\r\n", "/\\x", "file:///tmp", "/" + String(repeating: "a", count: 8192)]
        ]
        for (key, cases) in invalid {
            for value in cases { precondition(BrowserRoute(changed(key, value)) == nil) }
        }
        let rules = try JSONSerialization.jsonObject(with: Data(route.contentRules.utf8)) as! [Message]
        precondition(rules.count == 2 && (rules[0]["action"] as? Message)?["type"] as? String == "block")
        let pattern = (rules[1]["trigger"] as! Message)["url-filter"] as! String
        precondition(route.url.absoluteString.range(of: pattern, options: .regularExpression) != nil)
        for bad in ["http://127.0.0.1:1808/", "http://127.0.0.1:180800/", "https://127.0.0.1:18080/",
                    "http://127.0.0.1:18080@other.example/", "http://guest@127.0.0.1:18080/",
                    "http://127.0.0.1.example:18080/", "http://localhost:18080/", "data:text/plain,test",
                    "http://127.0.0.1/", "javascript:void(0)", "file:///index.html", "intent://launch"] {
            precondition(!route.permits(URL(string: bad)))
            precondition(bad.range(of: pattern, options: .regularExpression) == nil)
        }
        precondition(BrowserRoute(changed("port", 80))!.permits(URL(string: "http://127.0.0.1/")))

        // No arbitrary local port or pending, revoked, manual or foreign listener may open.
        let registry = BrowserPorts(queue: .main)
        var forward: Message = ["id": id, "rule": rule, "localPort": 0, "browserHttps": false]
        func poll(_ type: String, _ session: String = id) -> BrowserAction? {
            let event: Message = ["id": session, "rule": rule, "type": type, "port": 18080]
            let json = try! JSONSerialization.data(withJSONObject: ["ok": true, "events": [event]])
            return registry.observe("poll", [:], String(decoding: json, as: UTF8.self))
        }
        let ok = #"{"ok":true}"#
        let invalidFields: [(String, Any?)] = [
            ("kind", "local"), ("kind", "remote"), ("kind", "dynamic"), ("localPort", 18080),
            ("browserHttps", nil), ("browserHttps", 0), ("browserHttps", 1),
            ("browserHttps", NSNull()), ("browserHttps", "true")
        ]
        for (key, value) in invalidFields {
            var invalid = forward
            invalid[key] = value
            _ = registry.observe("forward", invalid, ok)
            _ = poll("forwarded")
            precondition(registry.open(open) == nil)
        }
        for secure in [false, true] {
            forward["browserHttps"] = secure
            _ = registry.observe("forward", forward, #"{"ok":false}"#)
            _ = poll("forwarded")
            precondition(registry.open(open) == nil)
            _ = registry.observe("forward", forward, ok)
            _ = poll("forwarded")
            precondition(registry.open(open)?.url == route.url)
            precondition(registry.open(changed("https", secure)) == nil)
            registry.reset()
        }
        for op in ["closed", "close", "reset", "unforward", "unforwarded", "forwardError"] {
            _ = registry.observe("forward", forward, ok)
            _ = poll("forwarded", other)
            precondition(registry.open(open) == nil)
            _ = poll("forwarded")
            precondition(registry.open(changed("id", other)) == nil)
            precondition(registry.open(changed("rule", other)) == nil)
            precondition(registry.open(changed("port", 18081)) == nil)
            _ = poll("closed", other)
            precondition(registry.open(open)?.owner == route.owner)
            let effect = ["close", "reset", "unforward"].contains(op) ? registry.observe(op, forward, ok) : poll(op)
            guard case .invalidate(let owners) = effect, owners == [route.owner] else { fatalError() }
            _ = poll("forwarded")
            precondition(registry.open(open) == nil)
        }

        // Compile the exact production content blocker with WebKit without loading a page.
        let temp = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let store = WKContentRuleListStore(url: temp)!
        _ = try await store.compileContentRuleList(forIdentifier: "test", encodedContentRuleList: route.contentRules)
        print("SSH browser origin, content blocker and forwarding ownership checks passed")
    }
}
