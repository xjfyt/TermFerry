package io.termferry.mobile;

import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.IOException;
import java.util.Base64;

import static org.junit.Assert.*;

/** No Android key store, browser, network, or user profile is involved. */
public class SyncVaultTest {
    @Rule public final TemporaryFolder directory = new TemporaryFolder();

    private static class Memory implements CredentialVault.Records {
        JSONObject record;
        boolean writable = true;

        @Override public String[] identities() { throw new AssertionError(); }
        @Override public boolean exists(String slot) { return record != null; }
        @Override public boolean delete(String slot) { throw new AssertionError(); }
        @Override public JSONObject read(String slot) {
            assertEquals("local", slot);
            return record;
        }
        @Override public boolean write(String slot, JSONObject value) {
            assertEquals("local", slot);
            assertNull(record);
            if (writable) record = value;
            return writable;
        }
    }

    private final Memory files = new Memory();
    private JSONObject envelope;
    private String opened;
    private String shown;
    private boolean chinese;
    private String reply = "{\"ok\":true}";

    private JSONObject request(JSONObject message) throws JSONException {
        SyncVault vault = new SyncVault(directory.getRoot(), files, input -> {
            try { envelope = new JSONObject(input); }
            catch (JSONException e) { throw new AssertionError(e); }
            return reply;
        }, url -> opened = url, (code, zh) -> { shown = code; chinese = zh; });
        return new JSONObject(vault.request(message));
    }

    private static JSONObject command(String action) throws JSONException {
        return new JSONObject().put("op", "sync").put("action", action);
    }

    @Test public void hostCreatesEnvelopeAndReusesKeyAcrossReopens() throws Exception {
        JSONObject status = command("status");
        assertEquals(1, request(status).length());
        String key = envelope.getString("key");
        assertEquals(32, Base64.getDecoder().decode(key).length);
        assertEquals(status.toString(), envelope.getJSONObject("request").toString());
        assertEquals(directory.newFile("sync.sqlite3").getAbsolutePath(), envelope.getString("path"));
        assertTrue(request(status).getBoolean("ok"));
        assertEquals(key, envelope.getString("key"));
        envelope = null;
        for (String field : new String[]{"path", "key", "request"})
            assertEquals("invalid", request(command("status").put(field, "untrusted")).getString("error"));
        JSONObject large = new JSONObject().put("name", "文".repeat(350000));
        assertEquals("storage", request(command("save").put("data", large)).getString("error"));
        assertNull(envelope);
    }

    @Test public void keyLossOrWriteFailureCannotOverwriteAnExistingVault() throws IOException, JSONException {
        files.writable = false;
        assertEquals("storage", request(command("status")).getString("error"));
        files.writable = true;
        directory.newFile("sync.sqlite3-journal");
        assertEquals("storage", request(command("status")).getString("error"));
        directory.newFile("sync.sqlite3");
        assertEquals("storage", request(command("status")).getString("error"));
        assertNull(files.record);
        files.record = new JSONObject().put("key", "corrupt");
        assertEquals("storage", request(command("status")).getString("error"));
        assertNull(envelope);
    }

    @Test public void browserReceivesOnlyValidatedNativeUrls() throws JSONException {
        for (String url : new String[]{"https://login.example/signin?state=example", "http://127.0.0.1:8080/",
                "http://localhost/", "http://[::1]/"}) {
            reply = new JSONObject().put("ok", true).put("openUrl", url).put("busy", true).toString();
            JSONObject result = request(command("status"));
            assertTrue(result.getBoolean("busy"));
            assertFalse(result.has("openUrl"));
            assertEquals(url, opened);
        }
        opened = null;
        for (String url : new String[]{"http://login.example/", "http://localhost.example/",
                "https://user@login.example/", "file:///demo", "intent://login.example",
                "https://login.example:65536/", "https://login.example/\n", "http://127.0.0.1\\@demo.example/"}) {
            reply = new JSONObject().put("ok", true).put("openUrl", url).toString();
            assertEquals("browser", request(command("status")).getString("error"));
        }
        assertNull(opened);
    }

    @Test public void recoveryMaterialIsNativeOnly() throws JSONException {
        String code = "TF1-" + "a".repeat(43);
        reply = new JSONObject().put("ok", true).put("recoveryCode", code).put("busy", false).toString();
        assertFalse(request(command("status")).has("recoveryCode"));
        assertNull(shown);
        JSONObject result = request(command("recovery").put("language", "zh"));
        assertTrue(result.getBoolean("ok"));
        assertEquals(1, result.length());
        assertEquals(code, shown);
        assertTrue(chinese);
        shown = null;
        reply = new JSONObject().put("ok", false).put("error", "vault").put("recoveryCode", code).toString();
        assertFalse(request(command("recovery")).has("recoveryCode"));
        assertNull(shown);
    }

    @Test public void identitySelectionAndTrustChangesReachTheAccountVault() throws JSONException {
        String host = "a".repeat(32), identity = "b".repeat(32);
        String fingerprint = "SHA256:" + "a".repeat(43);
        for (String action : new String[]{"trust", "forgetPin", "connect"}) {
            JSONObject message = command(action).put("generation", 17).put("host", "demo.example")
                .put("port", 2222).put("fingerprint", fingerprint);
            if (action.equals("connect"))
                message.put("identityId", identity).put("hostId", host).put("username", "demo")
                    .put("id", "session").put("rows", 24).put("cols", 80);
            assertTrue(request(message).getBoolean("ok"));
            assertEquals(message.toString(), envelope.getJSONObject("request").toString());
        }
        for (Object choice : new Object[]{identity, JSONObject.NULL}) {
            JSONObject binding = new JSONObject().put("hostId", host).put("identityId", choice);
            assertTrue(request(command("save").put("generation", 18).put("data", new JSONObject())
                .put("binding", binding)).getBoolean("ok"));
            JSONObject sent = envelope.getJSONObject("request").getJSONObject("binding");
            assertEquals(host, sent.getString("hostId"));
            assertEquals(choice, sent.get("identityId"));
        }
        reply = new JSONObject().put("ok", true).put("openUrl", "https://auth.example/").toString();
        assertEquals("browser", request(command("trust")).getString("error"));
        assertNull(opened);
    }

    @Test public void onlyPublicAccountIdentityAndTrustMetadataCanLeaveNativeCode() throws JSONException {
        JSONObject status = command("status");
        reply = """
            {"ok":true,"identityList":[{"id":"demo","label":"Test","username":"demo","kind":"key",
             "hostIds":["node"],"available":true,"publicKey":"ssh-ed25519 demo","fingerprint":"example"}],
             "knownHosts":[{"host":"demo.example","port":22,"conflict":false,"fingerprint":"example"}],
             "accountPins":{"demo.example:22":"example"},"pinConflicts":[]}
            """;
        JSONObject view = request(status);
        assertEquals("ssh-ed25519 demo", view.getJSONArray("identityList").getJSONObject(0).getString("publicKey"));
        assertFalse(view.getJSONArray("knownHosts").getJSONObject(0).getBoolean("conflict"));
        assertEquals("example", view.getJSONObject("accountPins").getString("demo.example:22"));
        assertEquals(0, view.getJSONArray("pinConflicts").length());
        for (String unsafe : new String[]{"\"identityList\":[{\"privateKey\":\"hidden\"}]",
                "\"identityList\":[{\"hostIds\":[{\"password\":\"hidden\"}]}]",
                "\"identityList\":[{\"label\":{\"key\":\"hidden\"}}]",
                "\"knownHosts\":[{\"passphrase\":\"hidden\"}]"}) {
            reply = "{\"ok\":true," + unsafe + "}";
            assertEquals("invalid", request(status).getString("error"));
        }
    }
}
