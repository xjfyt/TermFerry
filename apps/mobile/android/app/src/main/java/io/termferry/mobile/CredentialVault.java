package io.termferry.mobile;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.function.UnaryOperator;

/** Only public identity fields and the result of a connection reach the page. */
final class CredentialVault {
    static final String IDENTITY = "identity-";
    private static final String OK = "{\"ok\":true}";
    private static final String STORAGE = "{\"ok\":false,\"error\":\"storage\"}";
    private static final String MISMATCH = "{\"ok\":false,\"error\":\"mismatch\"}";
    private static final String INVALID = "{\"ok\":false,\"error\":\"invalid\"}";
    private static final String MISSING = "{\"ok\":false,\"error\":\"missing\"}";
    private static final String KEY_ERROR = "{\"ok\":false,\"error\":\"key\"}";

    interface Records {
        String[] identities() throws IOException;
        boolean exists(String slot);
        JSONObject read(String slot) throws GeneralSecurityException, IOException, JSONException;
        boolean write(String slot, JSONObject record) throws GeneralSecurityException, IOException;
        boolean delete(String slot);
    }

    private final Records records;
    private final UnaryOperator<String> identity;
    private final UnaryOperator<String> ssh;

    CredentialVault(Records records, UnaryOperator<String> identity, UnaryOperator<String> ssh) {
        this.records = records;
        this.identity = identity;
        this.ssh = ssh;
    }

    String request(JSONObject message) {
        try {
            String op = message.getString("op");
            if (op.equals("identityList")) return list();
            boolean reusable = op.equals("identityDelete") || op.equals("identityCreate")
                || op.equals("connectIdentity");
            if (!(message.opt(reusable ? "keyId" : "slot") instanceof String id)
                    || !id.matches("[0-9a-f]{32}")) return INVALID;
            String slot = reusable ? IDENTITY + id : id;
            return switch (op) {
                case "identityDelete", "vaultDelete" -> records.delete(slot) ? OK : STORAGE;
                case "identityCreate" -> create(slot, message);
                case "vaultSave" -> save(slot, message);
                case "vaultInfo" -> {
                    JSONObject record = records.read(slot);
                    Object kind = record == null ? JSONObject.NULL :
                        (record.has("privateKey") ? "key" : "password");
                    yield new JSONObject().put("ok", true).put("kind", kind).toString();
                }
                case "connectSaved", "connectIdentity" -> connect(records.read(slot), message, reusable);
                default -> INVALID;
            };
        } catch (GeneralSecurityException | IOException | JSONException | RuntimeException e) {
            return STORAGE;
        }
    }

    private String list() throws GeneralSecurityException, IOException, JSONException {
        JSONArray items = new JSONArray();
        for (String id : records.identities()) {
            JSONObject record = records.read(IDENTITY + id);
            if (record == null) continue;
            items.put(new JSONObject().put("keyId", id).put("name", record.getString("name"))
                .put("publicKey", record.getString("publicKey"))
                .put("fingerprint", record.getString("fingerprint")));
        }
        return new JSONObject().put("ok", true).put("identities", items).toString();
    }

    private String create(String slot, JSONObject message)
            throws GeneralSecurityException, IOException, JSONException {
        if (!(message.opt("name") instanceof String name) || name.trim().isEmpty() || name.length() > 96
                || name.codePoints().anyMatch(c -> Character.isISOControl(c)
                    || (c >= 0x202a && c <= 0x202e) || (c >= 0x2066 && c <= 0x2069))) return INVALID;
        JSONObject input = new JSONObject();
        if (message.has("privateKey")) {
            if (!(message.opt("privateKey") instanceof String key) || key.isEmpty()
                    || key.getBytes(StandardCharsets.UTF_8).length > 128 * 1024) return INVALID;
            input.put("privateKey", key);
        }
        if (message.has("passphrase")) {
            if (!(message.opt("passphrase") instanceof String pass) || pass.length() > 8192) return INVALID;
            if (!pass.isEmpty()) input.put("passphrase", pass);
        }
        // Only one process hosts the bridge. Serialize creates across Activity recreation.
        synchronized (CredentialVault.class) {
            if (records.exists(slot)) return "{\"ok\":false,\"error\":\"exists\"}";
            JSONObject result = new JSONObject(identity.apply(input.toString()));
            if (!result.optBoolean("ok")) return KEY_ERROR;
            JSONObject record = new JSONObject().put("name", name.trim())
                .put("privateKey", result.getString("privateKey"))
                .put("publicKey", result.getString("publicKey"))
                .put("fingerprint", result.getString("fingerprint"));
            if (input.has("passphrase")) record.put("passphrase", input.getString("passphrase"));
            return records.write(slot, record) ? OK : STORAGE;
        }
    }

    private static JSONObject target(JSONObject message) throws JSONException {
        if (!(message.opt("host") instanceof String host) || host.isEmpty()
                || !(message.opt("port") instanceof Integer port) || port < 1 || port > 65535
                || !(message.opt("username") instanceof String user) || user.isEmpty()
                || !(message.opt("fingerprint") instanceof String pin)
                || !pin.matches("SHA256:[A-Za-z0-9+/]{43}")) return null;
        return new JSONObject().put("host", host).put("port", port)
            .put("username", user).put("fingerprint", pin);
    }

    private String connect(JSONObject record, JSONObject message, boolean reusable) throws JSONException {
        if (record == null) return MISSING;
        JSONObject command = target(message);
        if (command == null || message.has("password") || message.has("privateKey")
                || message.has("passphrase") || message.has("interactive")) return MISMATCH;
        if (!reusable) {
            for (String field : new String[]{"host", "port", "username", "fingerprint"}) {
                if (!record.get(field).equals(command.get(field))) return MISMATCH;
            }
        }
        // A reusable key's fingerprint describes the client. Only the verified host
        // fingerprint in the connection request may be used for SSH host checking.
        if (reusable || record.has("privateKey")) {
            command.put("privateKey", record.getString("privateKey"));
            if (record.has("passphrase")) command.put("passphrase", record.getString("passphrase"));
        } else {
            command.put("password", record.getString("password"));
        }
        if (!(message.opt("id") instanceof String id) || !(message.opt("cols") instanceof Integer cols)
                || !(message.opt("rows") instanceof Integer rows)) return MISMATCH;
        if (message.has("via")) {
            if (!(message.opt("via") instanceof String via) || via.isEmpty()) return MISMATCH;
            command.put("via", via);
        }
        command.put("op", "connect").put("id", id).put("cols", cols).put("rows", rows);
        return ssh.apply(command.toString());
    }

    private String save(String slot, JSONObject message)
            throws JSONException, GeneralSecurityException, IOException {
        JSONObject record = target(message);
        if (record == null) return MISMATCH;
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
        return records.write(slot, record) ? OK : STORAGE;
    }
}
