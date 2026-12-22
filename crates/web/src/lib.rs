//! Protocol shared by the API process and a separate SSH gateway. Only the
//! former needs PostgreSQL. No desktop vault material crosses this boundary.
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
