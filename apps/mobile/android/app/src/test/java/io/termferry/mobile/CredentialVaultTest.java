package io.termferry.mobile;

import org.json.JSONObject;
import org.json.JSONException;
import org.junit.Test;

import java.util.HashMap;
import java.util.Map;

import static org.junit.Assert.*;

/** In-memory records and JNI fakes only. No platform keychain or real SSH key is used. */
public class CredentialVaultTest {
    private static final String ID = "a".repeat(32);
    private static final String HOST_PIN = "SHA256:" + "H".repeat(43);
    private static final String CLIENT_PIN = "SHA256:" + "C".repeat(43);

    private static class Memory implements CredentialVault.Records {
        final Map<String, JSONObject> items = new HashMap<>();
        @Override public String[] identities() {
            return items.keySet().stream().filter(s -> s.startsWith(CredentialVault.IDENTITY))
                .map(s -> s.substring(CredentialVault.IDENTITY.length())).toArray(String[]::new);
        }
        @Override public boolean exists(String slot) { return items.containsKey(slot); }
        @Override public JSONObject read(String slot) { return items.get(slot); }
        @Override public boolean write(String slot, JSONObject item) {
            items.put(slot, item);
            return true;
        }
        @Override public boolean delete(String slot) { items.remove(slot); return true; }
    }

    private final Memory store = new Memory();
    private JSONObject prepared;
    private JSONObject connection;
    private final CredentialVault vault = new CredentialVault(store, input -> {
        try {
            prepared = new JSONObject(input);
            return new JSONObject().put("ok", !prepared.optString("passphrase").equals("wrong"))
                .put("privateKey", prepared.optString("privateKey", "fixture-generated"))
                .put("publicKey", "fixture-public").put("fingerprint", CLIENT_PIN).toString();
        } catch (JSONException e) { throw new AssertionError(e); }
    }, input -> {
        try {
            connection = new JSONObject(input);
            return new JSONObject().put("ok", true).toString();
        } catch (JSONException e) { throw new AssertionError(e); }
    });

    private static JSONObject request(String op) throws JSONException {
        return new JSONObject().put("op", op).put("keyId", ID);
    }

    private static JSONObject connect(String op) throws JSONException {
        return request(op).put("id", "session").put("host", "demo.example").put("port", 22)
            .put("username", "demo").put("fingerprint", HOST_PIN)
            .put("cols", 80).put("rows", 24).put("via", "jump");
    }

    private JSONObject response(JSONObject request) throws JSONException {
        return new JSONObject(vault.request(request));
    }

    private static void assertFields(JSONObject result, String... names) {
        assertEquals(names.length, result.length());
        for (String name : names) assertTrue(result.has(name));
    }

    @Test public void generatedIdentityListsOnlyPublicFieldsAndRejectsDuplicateIds() throws JSONException {
        JSONObject create = request("identityCreate").put("name", "测试设备");
        assertFields(response(create), "ok");
        assertEquals(0, prepared.length());
        assertEquals("exists", response(create.put("privateKey", "other")).getString("error"));
        JSONObject item = response(request("identityList")).getJSONArray("identities").getJSONObject(0);
        assertFields(item, "keyId", "name", "fingerprint", "publicKey");
        assertEquals(CLIENT_PIN, item.getString("fingerprint"));
        assertTrue(response(connect("connectIdentity")).getBoolean("ok"));
        assertEquals("fixture-generated", connection.getString("privateKey"));
        assertEquals(HOST_PIN, connection.getString("fingerprint"));
        assertEquals("jump", connection.getString("via"));
        assertFalse(connection.has("keyId"));
        assertFalse(connection.has("name"));
        assertFalse(connection.has("publicKey"));
    }

    @Test public void importedIdentityStaysSeparateFromHostWithSameId() throws JSONException {
        assertTrue(response(request("identityCreate").put("name", "Laptop")
            .put("privateKey", "fixture-import").put("passphrase", "phrase")).getBoolean("ok"));
        assertFields(prepared, "privateKey", "passphrase");
        assertTrue(response(connect("vaultSave").put("slot", ID).put("password", "fixture")).getBoolean("ok"));
        assertEquals(2, store.items.size());
        assertTrue(response(connect("connectIdentity")).getBoolean("ok"));
        assertEquals("phrase", connection.getString("passphrase"));
        assertEquals("fixture-import", connection.getString("privateKey"));
        assertTrue(response(request("identityDelete")).getBoolean("ok"));
        assertTrue(response(request("identityDelete")).getBoolean("ok"));
        assertEquals("missing", response(connect("connectIdentity")).getString("error"));
        assertTrue(response(connect("connectSaved").put("slot", ID)).getBoolean("ok"));
        assertEquals("jump", connection.getString("via"));
        assertEquals("fixture", connection.getString("password"));
        assertEquals("mismatch", response(connect("connectSaved").put("slot", ID)
            .put("port", 2222)).getString("error"));
    }

    @Test public void rejectsInvalidInputBeforeCallingPrivateJni() throws JSONException {
        JSONObject create = request("identityCreate").put("name", "demo");
        assertFalse(response(create.put("keyId", "../demo")).getBoolean("ok"));
        assertFalse(response(create.put("keyId", ID).put("name", "b\u202ea")).getBoolean("ok"));
        assertFalse(response(create.put("name", "demo").put("privateKey", "文".repeat(45000))).getBoolean("ok"));
        assertFalse(response(create.put("privateKey", "fixture").put("passphrase", "a".repeat(8193))).getBoolean("ok"));
        assertNull(prepared);
        JSONObject failure = response(create.put("passphrase", "wrong"));
        assertEquals("key", failure.getString("error"));
        assertFields(failure, "ok", "error");
        assertTrue(store.items.isEmpty());
    }

    @Test public void identityDoesNotMixCallerCredentialsOrFallBackToDirect() throws JSONException {
        assertTrue(response(request("identityCreate").put("name", "demo")).getBoolean("ok"));
        for (String field : new String[]{"privateKey", "passphrase", "password", "interactive"}) {
            assertFalse(response(connect("connectIdentity").put(field, "untrusted")).getBoolean("ok"));
        }
        assertFalse(response(connect("connectIdentity").put("via", 123)).getBoolean("ok"));
        assertFalse(response(connect("connectIdentity").put("fingerprint", "")).getBoolean("ok"));
        assertNull(connection);
    }
}
