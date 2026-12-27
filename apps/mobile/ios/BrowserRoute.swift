import Foundation

/// A temporary listener belongs to one session and one forwarding rule.
struct BrowserOwner: Hashable {
    let id: String
    let rule: String

    init?(_ request: [String: Any]) {
        guard let id = request["id"] as? String, let rule = request["rule"] as? String else { return nil }
        for value in [id, rule] {
            guard value.utf8.count == 32,
                  value.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { return nil }
        }
        self.id = id
        self.rule = rule
    }
}

struct BrowserRoute {
    let owner: BrowserOwner
    let url: URL
    let chinese: Bool
    let port: Int

    static func flag(_ value: Any?) -> Bool? {
        guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
        return number.boolValue
    }

    // NSNumber normally lets booleans bridge to 0 and 1.
    static func number(_ value: Any?) -> Int? {
        guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
        return Int(number.stringValue)
    }

    init?(_ request: [String: Any]) {
        guard let key = BrowserOwner(request),
              request["https"] == nil, let zh = Self.flag(request["zh"]),
              let port = Self.number(request["port"]), (1...65535).contains(port),
              let path = request["path"] as? String, path.utf8.count <= 8192,
              path.hasPrefix("/"), !path.hasPrefix("//"), !path.contains("\\"),
              path.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        // Rust negotiates and verifies upstream TLS. WebKit always addresses
        // the HTTP gateway bound to this single device-local forwarding port.
        guard let url = URL(string: "http://127.0.0.1:\(port)\(path)") else { return nil }
        self.owner = key
        self.url = url
        self.chinese = zh
        self.port = port
        guard permits(url) else { return nil }
    }

    func permits(_ url: URL?) -> Bool {
        guard let url, url.scheme == "http", url.host == "127.0.0.1",
              url.user == nil, url.password == nil else { return false }
        return (url.port ?? 80) == port
    }

    // The navigation delegate alone does not see images, scripts or fetches.
    // The filter contains only the fixed origin, never a path or query.
    var contentRules: String {
        let suffix = port == 80 ? "" : ":\(port)"
        return """
        [{"trigger":{"url-filter":".*"},"action":{"type":"block"}},
         {"trigger":{"url-filter":"^http://127[.]0[.]0[.]1\(suffix)/"},"action":{"type":"ignore-previous-rules"}}]
        """
    }
}

enum PageAction {
    case selectionHaptic
    case open(BrowserRoute)
    case close(BrowserOwner)
    case invalidate(Set<BrowserOwner>)
}

/// Confined to Bridge.queue. Only a successful Rust event can grant a
/// browser access to a port, even if a message supplies a valid local URL.
final class BrowserPorts: @unchecked Sendable {
    private let queue: DispatchQueue

    init(queue: DispatchQueue) { self.queue = queue }

    private var ports: [BrowserOwner: Int] = [:]

    func open(_ request: [String: Any]) -> BrowserRoute? {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let route = BrowserRoute(request), ports[route.owner] == route.port else { return nil }
        return route
    }

    func reset() {
        dispatchPrecondition(condition: .onQueue(queue))
        ports.removeAll()
    }

    func observe(_ op: String, _ request: [String: Any], _ response: String) -> PageAction? {
        dispatchPrecondition(condition: .onQueue(queue))
        var expired = Set<BrowserOwner>()
        func remove(_ key: BrowserOwner) {
            if ports.removeValue(forKey: key) != nil { expired.insert(key) }
        }
        func close(_ id: String) {
            for key in ports.keys where key.id == id { remove(key) }
        }
        switch op {
        case "forward":
            if let key = BrowserOwner(request), ports[key] == nil,
               request["kind"] == nil, BrowserRoute.number(request["localPort"]) == 0,
               BrowserRoute.flag(request["browserHttps"]) != nil,
               let result = try? JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any],
               BrowserRoute.flag(result["ok"]) == true {
                ports[key] = 0
            }
        case "poll":
            guard !ports.isEmpty,
                  response.contains("\"forwarded\"") || response.contains("\"unforwarded\"")
                    || response.contains("\"closed\"") || response.contains("\"forwardError\""),
                  let batch = try? JSONSerialization.jsonObject(with: Data(response.utf8)) as? [String: Any],
                  let events = batch["events"] as? [[String: Any]] else { return nil }
            for event in events {
                let type = event["type"] as? String
                if type == "closed", let id = event["id"] as? String { close(id); continue }
                guard let key = BrowserOwner(event) else { continue }
                if type == "forwarded", ports[key] == 0, let port = BrowserRoute.number(event["port"]) {
                    ports[key] = port
                } else if type == "unforwarded" || type == "forwardError" {
                    remove(key)
                }
            }
        case "unforward":
            if let key = BrowserOwner(request) { remove(key) }
        case "close":
            if let id = request["id"] as? String { close(id) }
        case "reset":
            expired = Set(ports.keys)
            reset()
        default: break
        }
        return expired.isEmpty ? nil : .invalidate(expired)
    }
}
