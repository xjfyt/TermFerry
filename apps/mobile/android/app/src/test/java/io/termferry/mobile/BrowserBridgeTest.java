package io.termferry.mobile;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Test;

import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.*;

public class BrowserBridgeTest {
    private static final String ID = "1".repeat(32), RULE = "a".repeat(32);
    private static final String OK = "{\"ok\":true}";
    private BrowserRoute opened, closed;
    private final BrowserBridge bridge = new BrowserBridge(page -> opened = page, page -> closed = page);

    private static JSONObject request(String op) throws JSONException {
        return new JSONObject().put("op", op).put("id", ID).put("rule", RULE);
    }

    private static JSONObject browse() throws JSONException {
        return request("browse").put("port", 43210)
            .put("path", "/dashboard?demo=1#graph").put("zh", true);
    }

    private void frame(String type) throws JSONException {
        frame(type, 43210);
    }

    private void frame(String type, int port) throws JSONException {
        JSONObject event = new JSONObject().put("type", type).put("id", ID)
            .put("rule", RULE).put("port", port);
        String reply = new JSONObject().put("events", new JSONArray().put(event)).toString();
        assertSame(reply, bridge.observe(reply));
    }

    private static JSONObject forward() throws JSONException {
        return request("forward").put("localPort", 0).put("browserHttps", false);
    }

    private void ready() throws JSONException {
        bridge.forwarded(forward(), OK);
        frame("forwarded");
    }

    @Test public void onlyConfirmedAutomaticLocalForwardMayOpen() throws Exception {
        frame("forwarded");
        assertNotEquals(OK, bridge.request(browse()));
        for (String kind : new String[]{"local", "dynamic", "remote"}) {
            bridge.forwarded(forward().put("kind", kind), OK);
            frame("forwarded");
            assertNotEquals(OK, bridge.request(browse()));
        }
        bridge.forwarded(forward().put("localPort", 1234), OK);
        frame("forwarded");
        assertNotEquals(OK, bridge.request(browse()));
        bridge.forwarded(forward(), OK);
        assertNotEquals(OK, bridge.request(browse()));
        frame("forwarded");
        assertNotEquals(OK, bridge.request(browse().put("id", RULE)));
        assertNotEquals(OK, bridge.request(browse().put("rule", ID)));
        assertNotEquals(OK, bridge.request(browse().put("port", 43211)));
        assertNull(opened);
        assertEquals(OK, bridge.request(browse()));
        assertTrue(opened.zh);
        assertTrue(opened.entry.endsWith("/dashboard?demo=1#graph"));
    }

    @Test public void gatewayRequiresAnExplicitProtocolOnTheForwardOnly() throws Exception {
        for (Object marker : new Object[]{null, JSONObject.NULL, 1, "true", "false"}) {
            bridge.forwarded(forward().put("browserHttps", marker), OK);
            frame("forwarded");
            assertNotEquals(OK, bridge.request(browse()));
        }
        for (boolean https : new boolean[]{true, false}) {
            bridge.forwarded(forward().put("browserHttps", https), OK);
            frame("forwarded");
            assertNotEquals(OK, bridge.request(browse().put("https", https)));
            assertNotEquals(OK, bridge.request(browse().put("browserHttps", https)));
            assertEquals(OK, bridge.request(browse()));
            assertTrue(bridge.finished(opened));
        }
    }

    @Test public void rejectsAmbiguousParameters() throws Exception {
        ready();
        for (String path : new String[]{"", "//other.example", "/\\example", "https://other.example",
                "javascript:1", "/#bad\n", "/abc\t", "/%xx", "/a\u0000b", "/" + "a".repeat(8192)})
            assertNotEquals(OK, bridge.request(browse().put("path", path)));
        for (String field : new String[]{"zh", "https", "port", "unknown"})
            assertNotEquals(OK, bridge.request(browse().put(field, "43210")));
        assertNotEquals(OK, bridge.request(browse().put("rule", RULE.toUpperCase(java.util.Locale.ROOT))));
        assertNull(opened);
    }

    @Test public void olderCallbacksCannotCloseReplacement() throws Exception {
        ready();
        assertEquals(OK, bridge.request(browse()));
        BrowserRoute first = opened;
        assertNotEquals(OK, bridge.request(browse()));
        assertEquals(OK, bridge.request(request("closeBrowser").put("rule", ID)));
        assertNull(closed);
        assertEquals(OK, bridge.request(request("closeBrowser")));
        assertSame(first, closed);
        assertEquals(OK, bridge.request(request("closeBrowser")));
        assertEquals(OK, bridge.request(browse()));
        assertNotSame(first, opened);
        assertFalse(opened.allows(first.entry));
        assertFalse(bridge.finished(first));
        assertTrue(bridge.owns(opened));
        assertTrue(bridge.finished(opened));
        assertFalse(bridge.finished(opened));
        assertNotEquals(OK, bridge.request(browse()));
    }

    @Test public void sessionEndAndUnforwardRetireTheLease() throws Exception {
        for (String action : new String[]{"closed", "unforwarded", "unforward", "reset"}) {
            ready();
            assertEquals(OK, bridge.request(browse()));
            bridge.closeSession(RULE);
            assertTrue(bridge.owns(opened));
            switch (action) {
                case "reset" -> bridge.reset();
                case "unforward" -> bridge.forwarded(request("unforward"), OK);
                default -> frame(action);
            }
            assertSame(opened, closed);
            assertFalse(bridge.owns(opened));
            assertNotEquals(OK, bridge.request(browse()));
        }
    }

    private static ServerSocket fixture() throws IOException {
        ServerSocket listener = new ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"));
        listener.setSoTimeout(4000);
        return listener;
    }

    private static CompletableFuture<String> serve(ServerSocket listener, String headers, String body) {
        return CompletableFuture.supplyAsync(() -> {
            try (Socket socket = listener.accept()) {
                socket.setSoTimeout(4000);
                var reader = new java.io.BufferedReader(new java.io.InputStreamReader(
                    socket.getInputStream(), StandardCharsets.US_ASCII));
                String first = reader.readLine();
                while (!reader.readLine().isEmpty()) { /* drain headers */ }
                socket.getOutputStream().write(("HTTP/1.1 " + headers + "\r\nContent-Length: "
                    + body.length() + "\r\nConnection: close\r\n\r\n" + body).getBytes(StandardCharsets.US_ASCII));
                return first;
            } catch (IOException e) {
                throw new AssertionError(e);
            }
        });
    }

    @Test public void onlySameOriginReadRequestsUseTheTunnel() throws Exception {
        try (ServerSocket fixture = fixture()) {
            // HTTPS is terminated by Rust. The Android hop still uses plain
            // HTTP on the exact loopback listener from the forwarded event.
            bridge.forwarded(forward().put("browserHttps", true), OK);
            frame("forwarded", fixture.getLocalPort());
            assertEquals(OK, bridge.request(browse().put("port", fixture.getLocalPort()).put("path", "/page")));
            BrowserRoute route = opened;
            String site = route.entry.substring(0, route.entry.length() - 5);
            for (String url : new String[]{"https://appassets.androidplatform.net/index.html",
                    "file:///android_asset/index.html", "javascript:1", "intent://app", site + ".example/",
                    site + "@other.example/", site + ":444/", site + "//other.example/"})
                assertFalse(route.allows(url));
            assertThrows(IOException.class, () -> route.fetch(route.entry, "POST"));
            for (String path : new String[]{"/page", "/script.js?v=2", "/index"}) {
                var response = serve(fixture, "200 OK\r\nContent-Type: text/plain", "body");
                HttpURLConnection conn = route.fetch(site + path + "#fragment", "GET");
                assertEquals("body", new String(conn.getInputStream().readAllBytes(), StandardCharsets.UTF_8));
                conn.disconnect();
                assertEquals("GET " + path + " HTTP/1.1", response.get(5, TimeUnit.SECONDS));
            }
        }
    }

    @Test public void redirectsCannotLeaveTheAssignedListener() throws Exception {
        try (ServerSocket fixture = fixture(); ServerSocket other = fixture()) {
            BrowserRoute route = new BrowserRoute(ID, RULE, fixture.getLocalPort(), "/", true);
            String target = "http://127.0.0.1:" + other.getLocalPort() + "/private";
            var response = serve(fixture, "302 Found\r\nLocation: " + target, "");
            assertThrows(IOException.class, () -> route.fetch(route.entry, "GET"));
            assertEquals("GET / HTTP/1.1", response.get(5, TimeUnit.SECONDS));
            other.setSoTimeout(100);
            assertThrows(java.net.SocketTimeoutException.class, other::accept);
        }
    }
}
