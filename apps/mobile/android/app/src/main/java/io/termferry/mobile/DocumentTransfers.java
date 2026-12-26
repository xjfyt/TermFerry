package io.termferry.mobile;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.StandardOpenOption;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;

/** The native picker owns all document URIs. Neither JavaScript nor an SSH peer
 * can choose a local path. One active transfer has a unique private directory. */
final class DocumentTransfers {
    private static final String OK = "{\"ok\":true}";
    private static final String INVALID = "{\"ok\":false,\"error\":\"invalid\"}";
    private static final String BUSY = "{\"ok\":false,\"error\":\"busy\"}";
    private static final AtomicInteger codes = new AtomicInteger(1024);

    private enum State { PICKING, COPYING, READY, UPLOADING, DOWNLOADING, DOWNLOADED, EXPORTING }

    private static final class Slot {
        final String token;
        final File file;
        final int code = codes.getAndUpdate(n -> n == 65534 ? 1024 : n + 1);
        State state;
        String session;

        Slot(File root, String token, State state) throws IOException {
            this.token = token;
            this.state = state;
            File dir = Files.createTempDirectory(root.toPath(), "slot-").toFile();
            file = new File(dir, "payload");
        }
    }

    private final MainActivity activity;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final File root;
    private volatile Slot current;

    DocumentTransfers(MainActivity activity) {
        this.activity = activity;
        root = new File(activity.getCacheDir(), "ssh-transfer");
        // Recover after process eviction without a lifecycle callback.
        File[] stale = root.listFiles();
        if (stale != null) {
            io.execute(() -> {
                for (File dir : stale) {
                    if (dir.getName().startsWith("slot-")) remove(dir);
                }
            });
        }
    }

    private static void remove(File dir) {
        // A killed Rust worker may leave a NamedTempFile next to the payload.
        // Only unlink direct files in the private slot. Never follow a symlink.
        if (Files.isSymbolicLink(dir.toPath())) return;
        File[] files = dir.listFiles();
        if (files != null) {
            for (File file : files) file.delete();
        }
        dir.delete();
    }

    synchronized String request(String op, JSONObject message) throws JSONException, IOException {
        if (!(message.opt("token") instanceof String token) || !token.matches("[0-9a-f]{32}"))
            return INVALID;
        Slot slot = current;
        switch (op) {
            case "discardFile" -> {
                if (slot != null && token.equals(slot.token)) reset();
                return OK;
            }
            case "pickUpload", "download" -> {
                if (slot != null) return BUSY;
                Files.createDirectories(root.toPath());
                boolean picking = op.equals("pickUpload");
                current = slot = new Slot(root, token, picking ? State.PICKING : State.DOWNLOADING);
                if (picking) {
                    pick(slot, null);
                    return OK;
                }
            }
            case "upload" -> {
                if (slot == null || !token.equals(slot.token) || slot.state != State.READY)
                    return INVALID;
                slot.state = State.UPLOADING;
            }
            case "exportDownload" -> {
                if (slot == null || !token.equals(slot.token) || slot.state != State.DOWNLOADED
                        || !(message.opt("name") instanceof String name) || !TransferData.validName(name))
                    return INVALID;
                slot.state = State.EXPORTING;
                pick(slot, name);
                return OK;
            }
            default -> { return INVALID; }
        }

        try {
            if (!(message.opt("id") instanceof String id)
                    || !(message.opt("path") instanceof String path) || !path.startsWith("/")) {
                reset();
                return INVALID;
            }
            slot.session = id;
            JSONObject command = new JSONObject().put("op", op).put("id", id)
                .put("token", token).put("path", path).put("local", slot.file.getAbsolutePath());
            String result = MainActivity.request(command.toString());
            if (!new JSONObject(result).optBoolean("ok")) reset();
            return result;
        } catch (JSONException | RuntimeException e) {
            reset();
            throw e;
        }
    }

    /** A completed download may be exported only after the Rust worker has
     * acknowledged its exact session and token, never while the file is partial. */
    synchronized String observe(String reply) throws JSONException {
        Slot slot = current;
        if (slot == null || slot.state != State.DOWNLOADING || !reply.contains("\"transferred\""))
            return reply;
        JSONArray frames = new JSONObject(reply).optJSONArray("events");
        if (frames == null) return reply;
        for (int i = 0; i < frames.length(); i++) {
            JSONObject event = frames.getJSONObject(i);
            if ("transferred".equals(event.optString("type"))
                    && slot.token.equals(event.optString("token"))
                    && slot.session.equals(event.optString("id"))) {
                slot.state = State.DOWNLOADED;
                break;
            }
        }
        return reply;
    }

    @SuppressWarnings("deprecation")
    private void pick(Slot slot, String name) {
        main.post(() -> {
            if (slot != current) return;
            Intent intent = new Intent(name == null ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.setType(name == null ? "*/*" : "application/octet-stream");
            if (name != null) intent.putExtra(Intent.EXTRA_TITLE, name);
            try {
                activity.startActivityForResult(intent, slot.code);
            } catch (RuntimeException e) {
                finish(slot, null, 0, "storage");
            }
        });
    }

    synchronized void onResult(int code, int status, Intent intent) {
        Slot slot = current;
        if (slot == null || slot.code != code
                || (slot.state != State.PICKING && slot.state != State.EXPORTING)) return;
        Uri uri = intent == null ? null : intent.getData();
        if (status != Activity.RESULT_OK) {
            finish(slot, null, 0, "cancelled");
        } else if (uri == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            finish(slot, null, 0, "storage");
        } else {
            boolean upload = slot.state == State.PICKING;
            slot.state = State.COPYING;
            io.execute(() -> copy(slot, uri, upload));
        }
    }

    private void copy(Slot slot, Uri uri, boolean upload) {
        ContentResolver resolver = activity.getContentResolver();
        try {
            if (slot != current) return;
            if (upload) {
                String name = displayName(resolver, uri);
                long size;
                try (InputStream in = resolver.openInputStream(uri);
                     OutputStream out = Files.newOutputStream(slot.file.toPath(), StandardOpenOption.CREATE_NEW)) {
                    if (in == null) throw new IOException();
                    size = TransferData.copy(in, out, () -> slot != current);
                }
                main.post(() -> finish(slot, name, size, null));
            } else {
                try (InputStream in = Files.newInputStream(slot.file.toPath());
                     OutputStream out = resolver.openOutputStream(uri, "w")) {
                    if (out == null) throw new IOException();
                    TransferData.copy(in, out, () -> slot != current);
                }
                main.post(() -> finish(slot, null, 0, null));
            }
        } catch (IOException | RuntimeException e) {
            // ACTION_CREATE_DOCUMENT creates a new document. Try to remove a
            // partial write if its provider permits deletion.
            if (!upload) {
                try { DocumentsContract.deleteDocument(resolver, uri); }
                catch (IOException | RuntimeException ignored) { }
            }
            String error = e instanceof TransferData.LimitExceeded ? "limit" : "storage";
            main.post(() -> finish(slot, null, 0, error));
        } finally {
            if (slot != current) remove(slot.file.getParentFile());
        }
    }

    private static String displayName(ContentResolver resolver, Uri uri) throws IOException {
        String[] columns = {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        try (Cursor cursor = resolver.query(uri, columns, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                int size = cursor.getColumnIndex(OpenableColumns.SIZE);
                if (size >= 0 && !cursor.isNull(size) && cursor.getLong(size) > TransferData.MAX_BYTES)
                    throw new TransferData.LimitExceeded();
                int display = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (display >= 0 && TransferData.validName(cursor.getString(display)))
                    return cursor.getString(display);
            }
        }
        return "upload.bin";
    }

    private synchronized void finish(Slot slot, String name, long size, String error) {
        if (slot != current) return;
        try {
            JSONObject result = new JSONObject().put("token", slot.token).put("ok", error == null);
            if (error != null) result.put("error", error);
            if (name != null) {
                result.put("name", name).put("size", size);
                slot.state = State.READY;
            } else {
                reset();
            }
            activity.reportFileResult(result);
        } catch (JSONException impossible) {
            reset();
        }
    }

    synchronized void closeSession(String id) {
        if (current != null && id.equals(current.session)) reset();
    }

    synchronized void reset() {
        Slot slot = current;
        current = null;
        if (slot != null) remove(slot.file.getParentFile());
    }

    void shutdown() { io.shutdownNow(); }
}
