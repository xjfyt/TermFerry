package io.termferry.mobile;

import android.util.AtomicFile;
import android.webkit.JavascriptInterface;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;

/** The WebView invokes @JavascriptInterface methods on its own background thread. */
public final class Bridge {
    private static final int MAX_BYTES = 1024 * 1024;
    private static final String STORAGE_ERROR = "{\"ok\":false,\"error\":\"storage\"}";
    private static final String INVALID = "{\"ok\":false,\"error\":\"invalid\"}";
    private final AtomicFile preferences;
    private boolean closed;

    Bridge(File noBackupDir) {
        preferences = new AtomicFile(new File(noBackupDir, "preferences.json"));
    }

    @JavascriptInterface
    public synchronized String request(String json) {
        // Each byte in a save request may be encoded as a six-character JSON escape.
        if (closed || json == null || json.length() > 6 * MAX_BYTES + 512) return INVALID;
        try {
            JSONObject message = new JSONObject(json);
            return switch (message.getString("op")) {
                case "load" -> load();
                case "save" -> save(message.opt("value"));
                default -> MainActivity.request(json);
            };
        } catch (JSONException e) {
            return INVALID;
        } catch (IOException e) {
            return STORAGE_ERROR;
        }
    }

    private String load() throws IOException, JSONException {
        if (!preferences.getBaseFile().exists()) return "{\"ok\":true,\"value\":null}";
        if (preferences.getBaseFile().length() > MAX_BYTES) return STORAGE_ERROR;
        byte[] bytes = preferences.readFully();
        String value = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString();
        return new JSONObject().put("ok", true).put("value", value).toString();
    }

    private String save(Object value) throws IOException {
        if (!(value instanceof String text)) return STORAGE_ERROR;
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        if (bytes.length > MAX_BYTES) return STORAGE_ERROR;
        FileOutputStream output = preferences.startWrite();
        try {
            output.write(bytes);
            preferences.finishWrite(output);
            return "{\"ok\":true}";
        } catch (IOException e) {
            preferences.failWrite(output);
            return STORAGE_ERROR;
        }
    }

    synchronized void reset() {
        MainActivity.request("{\"op\":\"reset\"}");
    }

    synchronized void close() {
        closed = true;
        reset();
    }
}
