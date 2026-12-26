package io.termferry.mobile;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Serialized by Bridge. Decrypted auth is only forwarded to the native SSH client. */
final class CredentialVault {
    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String ALIAS = "io.termferry.mobile.ssh.v1";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";
    private static final int IV_BYTES = 12;
    private static final int MAX_BYTES = 1024 * 1024;
    private static final String OK = "{\"ok\":true}";
    private static final String STORAGE = "{\"ok\":false,\"error\":\"storage\"}";
    private static final String MISMATCH = "{\"ok\":false,\"error\":\"mismatch\"}";
    private final File directory;

    CredentialVault(File noBackupDir) {
        directory = noBackupDir;
    }

    String request(JSONObject message) {
        try {
            if (!(message.opt("slot") instanceof String slot) || !slot.matches("[0-9a-f]{32}")) {
                return MISMATCH;
            }
            AtomicFile file = new AtomicFile(new File(directory, "ssh-v1-" + slot));
            return switch (message.getString("op")) {
                case "vaultDelete" -> {
                    file.delete();
                    yield file.getBaseFile().exists() ? STORAGE : OK;
                }
                case "vaultSave" -> save(file, slot, message);
                case "vaultInfo" -> {
                    JSONObject record = load(file, slot);
                    Object kind = record == null ? JSONObject.NULL :
                        (record.has("privateKey") ? "key" : "password");
                    yield new JSONObject().put("ok", true).put("kind", kind).toString();
                }
                case "connectSaved" -> connect(load(file, slot), message);
                default -> MISMATCH;
            };
        } catch (GeneralSecurityException | IOException | JSONException | RuntimeException e) {
            return STORAGE;
        }
    }

    private static String connect(JSONObject record, JSONObject message) throws JSONException {
        if (record == null) return "{\"ok\":false,\"error\":\"missing\"}";
        for (String field : new String[]{"host", "port", "username", "fingerprint"}) {
            if (!record.get(field).equals(message.opt(field))) return MISMATCH;
        }
        // Never merge caller-provided fields into a command carrying saved secrets.
        if (!(message.opt("id") instanceof String id) || !(message.opt("cols") instanceof Integer cols)
                || !(message.opt("rows") instanceof Integer rows)) return MISMATCH;
        record.put("op", "connect").put("id", id).put("cols", cols).put("rows", rows);
        return MainActivity.request(record.toString());
    }

    private static String save(AtomicFile file, String slot, JSONObject message)
            throws JSONException, GeneralSecurityException, IOException {
        if (!(message.opt("host") instanceof String host) || host.isEmpty()
                || !(message.opt("port") instanceof Integer port) || port < 1 || port > 65535
                || !(message.opt("username") instanceof String user) || user.isEmpty()
                || !(message.opt("fingerprint") instanceof String pin)
                || !pin.matches("SHA256:[A-Za-z0-9+/]{43}")) return MISMATCH;
        JSONObject record = new JSONObject().put("host", host).put("port", port)
            .put("username", user).put("fingerprint", pin);
        if (message.has("privateKey")) {
            if (!(message.opt("privateKey") instanceof String key) || key.isEmpty()) return MISMATCH;
            record.put("privateKey", key);
            if (!message.isNull("passphrase")) {
                if (!(message.opt("passphrase") instanceof String pass)) return MISMATCH;
                record.put("passphrase", pass);
            }
        } else {
            if (!(message.opt("password") instanceof String password) || password.isEmpty()) return MISMATCH;
            record.put("password", password);
        }
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.ENCRYPT_MODE, key(true)); // Keystore generates a fresh IV.
        byte[] iv = cipher.getIV();
        if (iv.length != IV_BYTES) return STORAGE;
        cipher.updateAAD(slot.getBytes(StandardCharsets.US_ASCII));
        byte[] clear = record.toString().getBytes(StandardCharsets.UTF_8);
        byte[] sealed;
        try {
            if (clear.length > MAX_BYTES) return STORAGE;
            sealed = cipher.doFinal(clear);
        } finally {
            Arrays.fill(clear, (byte) 0);
        }
        FileOutputStream output = file.startWrite();
        try {
            output.write(iv);
            output.write(sealed);
            file.finishWrite(output);
        } catch (IOException | RuntimeException e) {
            file.failWrite(output);
            throw e;
        }
        // AtomicFile.finishWrite can log a failed rename without throwing.
        byte[] stored = file.readFully();
        return stored.length == IV_BYTES + sealed.length
            && Arrays.equals(iv, Arrays.copyOf(stored, IV_BYTES))
            && Arrays.equals(sealed, Arrays.copyOfRange(stored, IV_BYTES, stored.length)) ? OK : STORAGE;
    }

    private static JSONObject load(AtomicFile file, String slot)
            throws GeneralSecurityException, IOException, JSONException {
        File base = file.getBaseFile();
        if (!base.exists()) return null;
        if (base.length() > MAX_BYTES + IV_BYTES + 16) throw new IOException();
        byte[] stored = file.readFully();
        if (stored.length < IV_BYTES + 16) throw new IOException();
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.DECRYPT_MODE, key(false), new GCMParameterSpec(128, stored, 0, IV_BYTES));
        cipher.updateAAD(slot.getBytes(StandardCharsets.US_ASCII));
        byte[] clear = cipher.doFinal(stored, IV_BYTES, stored.length - IV_BYTES);
        try {
            return new JSONObject(new String(clear, StandardCharsets.UTF_8));
        } finally {
            Arrays.fill(clear, (byte) 0);
        }
    }

    private static SecretKey key(boolean create) throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (store.getKey(ALIAS, null) instanceof SecretKey existing) return existing;
        if (!create || store.containsAlias(ALIAS)) throw new GeneralSecurityException();
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setRandomizedEncryptionRequired(true)
            .build());
        return generator.generateKey();
    }
}
