//! Native-only key creation and import. This response includes a private key.
//! Only platform vaults can invoke this entry point, never the page dispatcher.
use russh::keys::{
    HashAlg, PrivateKey, PublicKey,
    ssh_key::{LineEnding, private::Ed25519Keypair},
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    private_key: Option<String>,
    passphrase: Option<String>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.private_key.zeroize();
        self.passphrase.zeroize();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response<'a> {
    ok: bool,
    private_key: &'a str,
    public_key: String,
    fingerprint: String,
}

fn generate(passphrase: Option<&str>) -> Result<Zeroizing<String>, &'static str> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(seed.as_mut()).map_err(|_| "key")?;
    let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    let key = match passphrase {
        Some(password) => key
            .encrypt(&mut getrandom::SysRng, password)
            .map_err(|_| "key")?,
        None => key,
    };
    key.to_openssh(LineEnding::LF).map_err(|_| "key")
}

pub(crate) fn prepare(json: &[u8]) -> Result<String, &'static str> {
    if json.len() > 1024 * 1024 {
        return Err("invalid");
    }
    let request: Request = serde_json::from_slice(json).map_err(|_| "invalid")?;
    let password = request.passphrase.as_deref().filter(|s| !s.is_empty());
    if password.is_some_and(|s| s.encode_utf16().count() > 8192) {
        return Err("invalid");
    }
    let generated;
    let text = match request.private_key.as_deref() {
        Some(key) if key.len() > 128 * 1024 => return Err("invalid"),
        Some(key) => key.trim(),
        None => {
            generated = generate(password)?;
            &generated
        }
    };
    let key = PrivateKey::from_openssh(text).map_err(|_| "key")?;
    let key = if key.is_encrypted() {
        key.decrypt(password.ok_or("key")?).map_err(|_| "key")?
    } else {
        key
    };
    // Comments in imported key files may include private information.
    let public = PublicKey::new(key.public_key().key_data().clone(), "");
    serde_json::to_string(&Response {
        ok: true,
        private_key: text,
        public_key: public.to_openssh().map_err(|_| "key")?,
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
    })
    .map_err(|_| "invalid")
}

#[cfg(test)]
mod tests {
    use crate::{tf_free, tf_identity, tf_request};
    use serde_json::{Value, json};
    use std::ffi::{CStr, CString, c_char};
    use termferry_ssh::PublicIdentity;

    fn call(api: unsafe extern "C" fn(*const c_char) -> *mut c_char, body: Value) -> Value {
        let request = CString::new(body.to_string()).unwrap();
        // SAFETY: request stays alive for the call. Read and free the returned string once.
        unsafe {
            let ptr = api(request.as_ptr());
            let response = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes());
            tf_free(ptr);
            response.unwrap()
        }
    }

    #[test]
    fn native_only_key_generation_round_trips_through_the_transport_decoder() {
        let first = call(tf_identity, json!({}));
        assert_eq!(first["ok"], true);
        assert_ne!(
            first["fingerprint"],
            call(tf_identity, json!({}))["fingerprint"]
        );
        let secret = first["privateKey"].as_str().unwrap();
        let transport = PublicIdentity::from_private(secret, "").unwrap();
        assert_eq!(first["fingerprint"], transport.fingerprint);
        assert_eq!(first["publicKey"], transport.openssh);
        assert!(transport.openssh.starts_with("ssh-ed25519 "));
        let imported = call(tf_identity, json!({"privateKey": secret.trim()}));
        assert_eq!(imported["publicKey"], first["publicKey"]);
        assert_eq!(imported["fingerprint"], first["fingerprint"]);
        for request in [
            json!({}),
            json!({"op":"identityCreate"}),
            json!({"privateKey":secret}),
        ] {
            assert_eq!(
                call(tf_request, request),
                json!({"ok":false,"error":"invalid"})
            );
        }
    }

    #[test]
    fn encrypted_import_verifies_the_passphrase_and_rejects_malformed_data() {
        let password = "临时测试";
        let key = call(tf_identity, json!({"passphrase": password}));
        assert_eq!(key["ok"], true);
        assert!(key.get("passphrase").is_none());
        let secret = key["privateKey"].as_str().unwrap();
        assert!(PublicIdentity::from_private(secret, "").is_none());
        let imported = call(
            tf_identity,
            json!({"privateKey":secret,"passphrase":password}),
        );
        assert_eq!(imported["fingerprint"], key["fingerprint"]);
        assert_eq!(imported["publicKey"], key["publicKey"]);
        assert_eq!(
            call(
                tf_identity,
                json!({"privateKey":secret,"passphrase":"wrong"})
            ),
            json!({"ok":false,"error":"key"})
        );
        for request in [
            json!({"privateKey":""}),
            json!({"privateKey":key["publicKey"]}),
            json!({"privateKey":"test","passphrase":password}),
            json!({"privateKey":secret}),
        ] {
            assert_eq!(
                call(tf_identity, request),
                json!({"ok":false,"error":"key"})
            );
        }
        for request in [
            json!({"op":"identityCreate"}),
            json!({"privateKey":"x".repeat(128*1024 + 1)}),
            json!({"passphrase":"x".repeat(8193)}),
        ] {
            assert_eq!(
                call(tf_identity, request),
                json!({"ok":false,"error":"invalid"})
            );
        }
    }
}
