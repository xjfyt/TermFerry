package io.termferry.mobile;

import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.URI;
import java.net.URL;
import java.util.UUID;

/** Every browser has a fresh renderer origin. Cookies, service workers and
 * storage for another server (even on a recycled local port) cannot attach.
 * Only the paths of same-origin requests are copied onto the actual tunnel. */
final class BrowserRoute {
    final String id, rule, entry;
    final boolean zh;
    private final String site = "https://" + UUID.randomUUID() + ".invalid";
    private final String tunnel;

    BrowserRoute(String id, String rule, int port, String path, boolean zh) {
        this.id = id;
        this.rule = rule;
        this.zh = zh;
        // Rust owns the remote hostname, TLS negotiation and certificate validation.
        this.tunnel = "http://127.0.0.1:" + port;
        this.entry = site + path;
    }

    static boolean validPath(String path) {
        if (path.length() > 8192 || !path.startsWith("/") || path.startsWith("//")
                || path.contains("\\") || path.codePoints().anyMatch(Character::isISOControl)) return false;
        try {
            URI uri = URI.create(path);
            return uri.getRawAuthority() == null && !uri.isAbsolute();
        } catch (IllegalArgumentException e) {
            return false;
        }
    }

    boolean allows(String url) {
        return url != null && url.startsWith(site + "/") && validPath(url.substring(site.length()));
    }

    private boolean local(URI uri) {
        return uri.toString().startsWith(tunnel + "/") && validPath(uri.toString().substring(tunnel.length()));
    }

    /** Chromium's interception callback sees only the initial URL of a
     * redirect chain. Validate every hop ourselves and use no system proxy.
     * WebResourceRequest does not supply a POST body. */
    HttpURLConnection fetch(String url, String method) throws IOException {
        if (!allows(url) || !("GET".equals(method) || "HEAD".equals(method)))
            throw new IOException("Unsupported request");
        URI target = URI.create(tunnel + url.substring(site.length()));
        for (int i = 0; i < 6 && local(target); i++) {
            URL endpoint = target.toURL();
            HttpURLConnection conn = (HttpURLConnection) endpoint.openConnection(Proxy.NO_PROXY);
            try {
                conn.setInstanceFollowRedirects(false);
                conn.setUseCaches(false);
                conn.setConnectTimeout(10000);
                conn.setReadTimeout(15000);
                conn.setRequestMethod(method);
                conn.setRequestProperty("Connection", "close");
                int status = conn.getResponseCode();
                if (status >= 200 && (status < 300 || (status >= 400 && status < 600))) return conn;
                String location = conn.getHeaderField("Location");
                if (status < 300 || status >= 400 || location == null || location.contains("\\"))
                    throw new IOException("Invalid response");
                target = target.resolve(location);
            } catch (RuntimeException | IOException e) {
                conn.disconnect();
                throw e;
            }
            conn.disconnect();
        }
        throw new IOException("Redirect blocked");
    }
}
