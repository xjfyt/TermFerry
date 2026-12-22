//! Protocol shared by the API process and a separate SSH gateway. Only the
//! former needs PostgreSQL. Managed leases carry sealed per-route credentials, never a records key.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[cfg(feature = "api")]
mod api;
#[cfg(feature = "api")]
pub use api::{Principal, internal_router, invalidate, migrate, router};

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "api", derive(sqlx::FromRow))]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub label: String,
    #[serde(rename = "group", default)]
    pub group_name: String,
    pub host: String,
    // PostgreSQL doesn't expose a u16 column. Validate before persist and
    // compare with an independently configured u16 before opening any socket.
    pub port: i32,
    pub username: String,
    pub fingerprint: String,
    pub identity: String,
}

fn identifier(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

impl Target {
    pub fn valid(&self) -> bool {
        identifier(&self.id)
            && identifier(&self.identity)
            && !self.label.trim().is_empty()
            && self.label.len() <= 256
            && self.group_name.len() <= 256
            && !self.username.trim().is_empty()
            && self.username.len() <= 128
            && ![&self.label, &self.group_name, &self.username]
                .iter()
                .any(|s| s.chars().any(char::is_control))
            && (1..=65535).contains(&self.port)
            && (1..=253).contains(&self.host.len())
            && self
                .host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
            && self
                .fingerprint
                .strip_prefix("SHA256:")
                .is_some_and(|hash| {
                    hash.len() == 43
                        && hash
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
                })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Redeem {
    pub ticket: String,
    pub cookie_hash: String,
}

#[derive(Serialize, Deserialize)]
pub struct Lease {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<String>,
    pub trace: Uuid,
    pub target: Target,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub trace: Uuid,
    pub event: Event,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Opened,
    Closed,
    Expired,
    Denied,
    SshFailed,
    Idle,
    Timeout,
    TransportError,
}

impl Event {
    pub fn code(self) -> &'static str {
        match self {
            Self::Opened => "opened",
            Self::Closed => "closed",
            Self::Expired => "expired",
            Self::Denied => "denied",
            Self::SshFailed => "ssh_failed",
            Self::Idle => "idle",
            Self::Timeout => "timeout",
            Self::TransportError => "transport_error",
        }
    }
}

pub fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub fn gateway_secret() -> Option<String> {
    std::env::var("TF_GATEWAY_SECRET")
        .ok()
        .filter(|v| v.len() >= 32 && v.bytes().all(|c| c.is_ascii_graphic()))
}

#[cfg(feature = "api")]
mod managed;
#[cfg(feature = "api")]
pub use managed::{device_envelope, managed_enabled, managed_public, managed_ready, provision};

#[derive(Serialize, Deserialize)]
pub struct ManagedRoute {
    pub target: Target,
    pub password: String,
    pub private_key: String,
    pub passphrase: String,
    pub jump: Option<Box<Self>>,
}
impl Drop for ManagedRoute {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
        self.private_key.zeroize();
        self.passphrase.zeroize();
    }
}
fn gateway_key(secret: &str) -> zeroize::Zeroizing<[u8; 32]> {
    zeroize::Zeroizing::new(termferry_record_crypto::derive(
        &Sha256::digest(secret.as_bytes()).into(),
        b"managed SSH route v1",
    ))
}
#[cfg(feature = "api")]
fn seal_route(secret: &str, trace: &Uuid, route: &ManagedRoute) -> anyhow::Result<String> {
    use termferry_record_crypto as crypto;
    let clear = zeroize::Zeroizing::new(serde_json::to_vec(route)?);
    Ok(crypto::encoded(crypto::encrypt(
        &gateway_key(secret),
        trace.as_bytes(),
        &clear,
    )?))
}
pub fn open_route(secret: &str, trace: &Uuid, encrypted: &str) -> anyhow::Result<ManagedRoute> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let clear = termferry_record_crypto::decrypt(
        &gateway_key(secret),
        trace.as_bytes(),
        &URL_SAFE_NO_PAD.decode(encrypted)?,
    )?;
    Ok(serde_json::from_slice(&clear)?)
}
