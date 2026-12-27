package io.termferry.mobile;

import android.content.Intent;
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
    private final DocumentTransfers transfers;
    private final CredentialVault vault;
    private final SyncVault sync;
    private final Runnable selectionHaptic;
    final BrowserBridge browser;
    private volatile int browserTicket;
    private volatile int failedTicket = -1;
    private boolean closed;

    Bridge(MainActivity activity) {
        File noBackupDir = activity.getNoBackupFilesDir();
        selectionHaptic = () -> activity.runOnUiThread(activity::selectionHaptic);
        browser = new BrowserBridge(
            route -> activity.runOnUiThread(() -> activity.openBrowser(route)),
            route -> activity.runOnUiThread(() -> activity.closeBrowser(route)));
        preferences = new AtomicFile(new File(noBackupDir, "preferences.json"));
        transfers = new DocumentTransfers(activity);
        vault = new CredentialVault(new VaultFiles(noBackupDir), MainActivity::identity, MainActivity::request);
        sync = new SyncVault(noBackupDir, VaultFiles.sync(noBackupDir), MainActivity::sync,
            url -> {
                int ticket = ++browserTicket;
                // Never block the WebView bridge waiting on the UI thread. Surface
                // a failed launch on the next status poll of this login attempt.
                activity.runOnUiThread(() -> {
                    if (ticket == browserTicket && !activity.openLogin(url)) failedTicket = ticket;
                });
            },
            (code, zh) -> activity.runOnUiThread(() -> activity.confirmRecovery(code, zh)));
    }

    @JavascriptInterface
    public synchronized String request(String json) {
        // Each byte in a save request may be encoded as a six-character JSON escape.
        if (closed || json == null || json.length() > 6 * MAX_BYTES + 512) return INVALID;
        try {
            JSONObject message = new JSONObject(json);
            // Only native code supplies the path to a private staging file.
            if (message.has("local") || !(message.opt("op") instanceof String op)) return INVALID;
            return switch (op) {
                case "selectionHaptic" -> {
                    if (message.length() != 1) yield INVALID;
                    selectionHaptic.run();
                    yield "{\"ok\":true}";
                }
                case "load" -> load();
                case "save" -> save(message.opt("value"));
                case "sync" -> {
                    String action = message.optString("action");
                    if ("cancel".equals(action) || "login".equals(action)) ++browserTicket;
                    if ("status".equals(action) && failedTicket == browserTicket) {
                        ++browserTicket;
                        yield SyncVault.BROWSER;
                    }
                    yield sync.request(message);
                }
                case "vaultInfo", "vaultSave", "vaultDelete", "connectSaved",
                     "identityList", "identityCreate", "identityDelete", "connectIdentity" ->
                    vault.request(message);
                case "pickUpload", "upload", "download", "exportDownload", "discardFile" ->
                    transfers.request(op, message);
                case "probe", "connect", "input", "resize", "list", "preview", "cancel",
                     "answer", "manage" ->
                    MainActivity.request(message.toString());
                case "browse", "closeBrowser" -> browser.request(message);
                case "forward", "unforward" -> browser.forwarded(message, MainActivity.request(message.toString()));
                case "poll" -> browser.observe(transfers.observe(MainActivity.request("{\"op\":\"poll\"}")));
                case "close" -> {
                    String result = MainActivity.request(message.toString());
                    transfers.closeSession(message.optString("id"));
                    browser.closeSession(message.optString("id"));
                    yield result;
                }
                case "reset" -> reset();
                default -> INVALID;
            };
        } catch (JSONException e) {
            return INVALID;
        } catch (IOException | RuntimeException e) {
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

    void documentResult(int code, int status, Intent data) {
        transfers.onResult(code, status, data);
    }

    synchronized String reset() {
        ++browserTicket;
        String result = MainActivity.request("{\"op\":\"reset\"}");
        browser.reset();
        transfers.reset();
        return result;
    }

    synchronized void close() {
        closed = true;
        reset();
        transfers.shutdown();
    }
}
