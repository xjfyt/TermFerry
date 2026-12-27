package io.termferry.mobile;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Base64;
import java.util.Set;
import java.util.function.BiConsumer;
import java.util.function.Consumer;
import java.util.function.UnaryOperator;

/** Only native code constructs the envelope and consumes sign-in and recovery material. */
final class SyncVault {
    static final String BROWSER = "{\"ok\":false,\"error\":\"browser\"}";
    private static final String INVALID = "{\"ok\":false,\"error\":\"invalid\"}";
    private static final String STORAGE = "{\"ok\":false,\"error\":\"storage\"}";
    private static final String SLOT = "local";
    private static final String DATABASE = "sync.sqlite3";
    private static final int MAX_BYTES = 1024 * 1024;
    private static final Set<String> IDENTITY_FIELDS = Set.of("id", "label", "username", "kind",
        "available", "reason", "hostIds", "fingerprint", "publicKey");
    private static final Set<String> HOST_FIELDS = Set.of("host", "port", "fingerprint", "conflict");

    private final File directory;
    private final CredentialVault.Records files;
    private final UnaryOperator<String> rust;
    private final Consumer<String> open;
    private final BiConsumer<String, Boolean> recovery;

    SyncVault(File directory, CredentialVault.Records files, UnaryOperator<String> rust,
              Consumer<String> open, BiConsumer<String, Boolean> recovery) {
        this.directory = directory;
        this.files = files;
        this.rust = rust;
        this.open = open;
        this.recovery = recovery;
    }

    private String deviceKey() throws IOException, GeneralSecurityException, JSONException {
        // Serialize first use across Activity recreation. Losing key access must
        // never cause us to recreate the key under an existing database or journal.
        synchronized (SyncVault.class) {
            JSONObject saved = files.read(SLOT);
            if (saved == null) {
                String[] matches = directory.list((dir, name) -> name.startsWith(DATABASE));
                if (matches == null || matches.length != 0 || files.exists(SLOT)) throw new IOException();
                byte[] bytes = new byte[32];
                try {
                    new SecureRandom().nextBytes(bytes);
                    saved = new JSONObject().put("key", Base64.getEncoder().encodeToString(bytes));
                    if (!files.write(SLOT, saved)) throw new IOException();
                } finally {
                    Arrays.fill(bytes, (byte) 0);
                }
            }
            if (!(saved.opt("key") instanceof String key) || !key.matches("[A-Za-z0-9+/]{43}="))
                throw new IOException();
            return key;
        }
    }

    private static boolean loginUrl(String url) {
        if (url.length() > 16384 || url.getBytes(StandardCharsets.UTF_8).length > 16384) return false;
        try {
            URI uri = URI.create(url);
            String host = uri.getHost();
            if (host == null || uri.getRawUserInfo() != null || uri.getRawAuthority().contains("%")
                    || uri.getPort() == 0 || uri.getPort() > 65535) return false;
            return "https".equals(uri.getScheme()) || ("http".equals(uri.getScheme())
                && ("localhost".equalsIgnoreCase(host) || "127.0.0.1".equals(host) || "[::1]".equals(host)));
        } catch (IllegalArgumentException e) {
            return false;
        }
    }

    private static boolean reserved(JSONObject message) {
        return message.has("key") || message.has("path") || message.has("request");
    }

    private static boolean strings(Object list) {
        if (!(list instanceof JSONArray items)) return false;
        for (int i = 0; i < items.length(); i++) if (!(items.opt(i) instanceof String)) return false;
        return true;
    }

    // Do not pass raw vault records to the page, even on a schema mismatch.
    private static boolean publicRows(Object value, Set<String> fields) {
        if (value == null) return true;
        if (!(value instanceof JSONArray rows)) return false;
        for (int i = 0; i < rows.length(); i++) {
            if (!(rows.opt(i) instanceof JSONObject row)) return false;
            for (var keys = row.keys(); keys.hasNext();) {
                String key = keys.next();
                if (!fields.contains(key)) return false;
                Object field = row.opt(key);
                if (key.equals("hostIds") ? !strings(field)
                        : field instanceof JSONObject || field instanceof JSONArray) return false;
            }
        }
        return true;
    }

    // Rust owns the action schema, including explicit identity selection,
    // trust edits and the nullable identity binding on save.
    String request(JSONObject message) {
        if (!"sync".equals(message.opt("op")) || reserved(message)
                || !(message.opt("action") instanceof String action) || action.isEmpty()) return INVALID;
        try {
            if (action.equals("save") && (!(message.opt("data") instanceof JSONObject data)
                    || data.toString().getBytes(StandardCharsets.UTF_8).length > MAX_BYTES)) return STORAGE;
            JSONObject envelope = new JSONObject().put("path", new File(directory, DATABASE).getAbsolutePath())
                .put("key", deviceKey()).put("request", message);
            JSONObject response = new JSONObject(rust.apply(envelope.toString()));
            Object url = response.remove("openUrl");
            Object code = response.remove("recoveryCode");
            if (reserved(response) || !(response.opt("ok") instanceof Boolean ok)
                    || !publicRows(response.opt("identityList"), IDENTITY_FIELDS)
                    || !publicRows(response.opt("knownHosts"), HOST_FIELDS)) return INVALID;
            if (ok && action.equals("recovery")) {
                if (!(code instanceof String text) || !text.matches("TF1-[A-Za-z0-9_-]{43}")) return INVALID;
                recovery.accept(text, "zh".equals(message.opt("language")));
                return "{\"ok\":true}";
            }
            if (ok && url != null && url != JSONObject.NULL) {
                if (!action.equals("status") || !(url instanceof String text) || !loginUrl(text)) return BROWSER;
                open.accept(text);
            }
            return response.toString();
        } catch (GeneralSecurityException | IOException | JSONException | RuntimeException e) {
            return STORAGE;
        }
    }
}
