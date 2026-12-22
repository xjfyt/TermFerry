//! Use the same SSH decoder as the transport, without making a connection.
use russh::keys::{HashAlg, PublicKey, decode_secret_key};

/// The OpenSSH line includes the optional comment, which is not key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicIdentity {
    pub openssh: String,
    pub fingerprint: String,
}

impl PublicIdentity {
    fn new(key: &PublicKey) -> Option<Self> {
        Some(Self {
            openssh: key.to_openssh().ok()?,
            fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty()
            || text.chars().any(char::is_control)
            || text.contains("PRIVATE KEY-----")
        {
            return None;
        }
        Self::new(&PublicKey::from_openssh(text).ok()?)
    }

    /// May run a password KDF. Invoke on a background executor.
    pub fn from_private(text: &str, passphrase: &str) -> Option<Self> {
        let password = (!passphrase.is_empty()).then_some(passphrase);
        let private = decode_secret_key(text, password).ok()?;
        let public = private.public_key();
        // Private key comments may contain arbitrary text. Only retain a comment
        // if it was supplied on a separate, valid OpenSSH public key line.
        Self::new(&PublicKey::new(public.key_data().clone(), ""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{
        PrivateKey,
        ssh_key::{LineEnding, private::Ed25519Keypair},
    };

    #[test]
    fn public_identity_is_stable_across_comments() {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
        let secret = key.to_openssh(LineEnding::LF).unwrap();
        let info = PublicIdentity::from_private(&secret, "").unwrap();
        let supplied = PublicIdentity::parse(&format!("{} demo", info.openssh)).unwrap();
        assert_eq!(info.fingerprint, supplied.fingerprint);
        assert!(supplied.openssh.ends_with(" demo"));
        assert!(PublicIdentity::parse(&secret).is_none());
        assert!(PublicIdentity::parse(&format!("{}\n{}", info.openssh, info.openssh)).is_none());
        assert!(PublicIdentity::from_private(&info.openssh, "").is_none());
    }
}
