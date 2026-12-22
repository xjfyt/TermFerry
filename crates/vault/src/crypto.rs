//! Standard authenticated encryption for snapshots and wire records.
//! Sealed boxes are recipient-only, not a substitute for verifying device identity.
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use crypto_box::{PublicKey, SecretKey};
use hkdf::Hkdf;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub(crate) type Key = [u8; 32];
pub(crate) fn random() -> Key {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub(crate) fn encoded(bytes: impl AsRef<[u8]>) -> String {
    B64.encode(bytes)
}

pub(crate) fn parse(s: &str) -> Result<Key> {
    let raw = Zeroizing::new(B64.decode(s).context("Invalid encoded key")?);
    raw.as_slice().try_into().context("Invalid key length")
}

pub(crate) fn encrypt(key: &Key, aad: &[u8], clear: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let mut output = nonce.to_vec();
    let body = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: clear, aad })
        .map_err(|_| anyhow!("Encryption failed"))?;
    output.extend_from_slice(&body);
    Ok(output)
}

pub(crate) fn decrypt(key: &Key, aad: &[u8], data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(data.len() >= 40, "Truncated encrypted data");
    let (nonce, body) = data.split_at(24);
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: body, aad })
        .map(Zeroizing::new)
        .map_err(|_| anyhow!("Cannot authenticate encrypted data"))
}

pub(crate) fn public(device_key: &Key) -> String {
    encoded(SecretKey::from(*device_key).public_key().as_bytes())
}

pub(crate) fn pairing(public: &str) -> String {
    // 64 bits displayed on both devices; compare out of band before approval.
    hex::encode_upper(&Sha256::digest(public.as_bytes())[..8])
}

pub(crate) fn seal(public: &str, master: &Key) -> Result<String> {
    let recipient = PublicKey::from(parse(public)?);
    recipient
        .seal(&mut OsRng, master)
        .map(encoded)
        .map_err(|_| anyhow!("Unable to wrap vault key"))
}

pub(crate) fn unseal(private: &Key, envelope: &str) -> Result<Key> {
    let data = B64.decode(envelope)?;
    let bytes = Zeroizing::new(
        SecretKey::from(*private)
            .unseal(&data)
            .map_err(|_| anyhow!("Invalid device envelope"))?,
    );
    bytes
        .as_slice()
        .try_into()
        .context("Invalid vault key size")
}

pub(crate) fn derive(master: &Key, purpose: &[u8]) -> Key {
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(b"TermFerry vault v1"), master)
        .expand(purpose, &mut key)
        .expect("32-byte HKDF output");
    key
}

pub(crate) fn proof(master: &Key) -> String {
    let mut key = derive(master, b"recovery");
    let proof = encoded(key);
    key.zeroize();
    proof
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipient_and_record_binding() -> Result<()> {
        let (a, b, m) = (random(), random(), random());
        let env = seal(&public(&a), &m)?;
        assert_eq!(unseal(&a, &env)?, m);
        assert!(unseal(&b, &env).is_err());
        let ct = encrypt(&m, b"a", b"data")?;
        assert!(decrypt(&m, b"b", &ct).is_err());
        Ok(())
    }
}
