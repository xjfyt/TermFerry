package io.termferry.mobile;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.HashMap;
import java.util.Map;
import java.util.function.Consumer;

/** Only a live, automatically assigned SSH browser gateway may start a browser.
 * Bridge messages and terminal events are serialized by Bridge.request. The
 * UI can dismiss the browser concurrently, so each opening has a unique owner. */
final class BrowserBridge {
    private static final String INVALID = "{\"ok\":false,\"error\":\"invalid\"}";
    private static final String OK = "{\"ok\":true}";
    private final Map<String, Integer> ports = new HashMap<>();
    private final Consumer<BrowserRoute> open;
    private final Consumer<BrowserRoute> close;
    private BrowserRoute current;

    BrowserBridge(Consumer<BrowserRoute> open, Consumer<BrowserRoute> close) {
        this.open = open;
        this.close = close;
    }

    private static boolean identifier(Object value) {
        return value instanceof String text && text.matches("[a-f0-9]{32}");
    }

    synchronized String request(JSONObject message) {
        if (!identifier(message.opt("id")) || !identifier(message.opt("rule"))) return INVALID;
        String id = message.optString("id"), rule = message.optString("rule");
        if ("closeBrowser".equals(message.opt("op"))) {
            dismiss(id + rule);
            return OK;
        }
        if (!"browse".equals(message.opt("op")) || message.length() != 6
                || !(message.opt("zh") instanceof Boolean zh)
                || !(message.opt("path") instanceof String path)
                || !(message.opt("port") instanceof Integer port)
                || port < 1 || port > 65535 || !port.equals(ports.get(id + rule))
                || !BrowserRoute.validPath(path)) return INVALID;
        if (current != null) return "{\"ok\":false,\"error\":\"busy\"}";
        current = new BrowserRoute(id, rule, port, path, zh);
        open.accept(current);
        return OK;
    }

    /** Never grant a lease just because a client supplied a port number. */
    synchronized String forwarded(JSONObject message, String reply) throws JSONException {
        if (!new JSONObject(reply).optBoolean("ok")) return reply;
        String id = message.optString("id"), rule = message.optString("rule");
        if (!identifier(id) || !identifier(rule)) return reply;
        String key = id + rule;
        if ("forward".equals(message.opt("op"))) {
            if (!message.has("kind") && Integer.valueOf(0).equals(message.opt("localPort"))
                    && message.opt("browserHttps") instanceof Boolean)
                ports.putIfAbsent(key, 0);
        } else {
            ports.remove(key);
            dismiss(key);
        }
        return reply;
    }

    synchronized String observe(String reply) throws JSONException {
        if (ports.isEmpty() || !(reply.contains("\"forwarded\"") || reply.contains("\"unforwarded\"")
                || reply.contains("\"closed\"") || reply.contains("\"forwardError\""))) return reply;
        JSONArray events = new JSONObject(reply).optJSONArray("events");
        if (events == null) return reply;
        for (int i = 0; i < events.length(); i++) {
            JSONObject event = events.getJSONObject(i);
            String id = event.optString("id"), key = id + event.optString("rule");
            if ("closed".equals(event.opt("type"))) {
                closeSession(id);
            } else if (ports.containsKey(key)) {
                switch (event.optString("type")) {
                    case "forwarded" -> ports.replace(key, 0, event.optInt("port", 0));
                    case "unforwarded" -> { ports.remove(key); dismiss(key); }
                    case "forwardError" -> ports.remove(key, 0);
                }
            }
        }
        return reply;
    }

    private void dismiss(String key) {
        if (current != null && (current.id + current.rule).startsWith(key)) {
            BrowserRoute old = current;
            current = null;
            close.accept(old);
        }
    }

    synchronized void closeSession(String id) {
        if (!identifier(id)) return;
        ports.keySet().removeIf(key -> key.startsWith(id));
        dismiss(id);
    }

    synchronized void reset() {
        ports.clear();
        dismiss("");
    }

    synchronized boolean owns(BrowserRoute page) { return page == current; }

    synchronized boolean finished(BrowserRoute page) {
        if (!owns(page)) return false;
        current = null;
        ports.remove(page.id + page.rule);
        return true;
    }
}
