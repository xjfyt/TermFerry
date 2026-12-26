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

/** Sealed records in the application's no-backup directory. Host slots retain
 * their previous filenames and AAD. Reusable identities have a disjoint prefix. */
final class VaultFiles implements CredentialVault.Records {
    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";
    private static final int IV_BYTES = 12;
    private static final int MAX_BYTES = 1024 * 1024;
    private final File directory;
    private final String prefix;
    private final String alias;

    VaultFiles(File directory) {
        this(directory, "ssh");
    }

    static VaultFiles sync(File directory) {
        return new VaultFiles(directory, "sync");
    }

    private VaultFiles(File directory, String scope) {
        this.directory = directory;
        prefix = scope + "-v1-";
        alias = "io.termferry.mobile." + scope + ".v1";
    }

    private AtomicFile file(String slot) {
        return new AtomicFile(new File(directory, prefix + slot));
    }

    @Override public boolean exists(String slot) {
        return file(slot).getBaseFile().exists();
    }

    @Override public boolean delete(String slot) {
        AtomicFile file = file(slot);
        file.delete();
        return !file.getBaseFile().exists();
    }

    @Override public String[] identities() throws IOException {
        String prefix = this.prefix + CredentialVault.IDENTITY;
        String[] names = directory.list((dir, name) -> name.startsWith(prefix)
            && name.substring(prefix.length()).matches("[0-9a-f]{32}"));
        if (names == null) throw new IOException();
        Arrays.sort(names);
        for (int i = 0; i < names.length; i++) names[i] = names[i].substring(prefix.length());
        return names;
    }

    @Override public boolean write(String slot, JSONObject record)
            throws GeneralSecurityException, IOException {
        AtomicFile file = file(slot);
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.ENCRYPT_MODE, key(true)); // Keystore generates a fresh IV.
        byte[] iv = cipher.getIV();
        if (iv.length != IV_BYTES) return false;
        cipher.updateAAD(slot.getBytes(StandardCharsets.US_ASCII));
        byte[] clear = record.toString().getBytes(StandardCharsets.UTF_8);
        byte[] sealed;
        try {
            if (clear.length > MAX_BYTES) return false;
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
            && Arrays.equals(sealed, Arrays.copyOfRange(stored, IV_BYTES, stored.length));
    }

    @Override public JSONObject read(String slot)
            throws GeneralSecurityException, IOException, JSONException {
        AtomicFile file = file(slot);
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

    private SecretKey key(boolean create) throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (store.getKey(alias, null) instanceof SecretKey existing) return existing;
        if (!create || store.containsAlias(alias)) throw new GeneralSecurityException();
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
        generator.init(new KeyGenParameterSpec.Builder(alias,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setRandomizedEncryptionRequired(true)
            .build());
        return generator.generateKey();
    }
}
