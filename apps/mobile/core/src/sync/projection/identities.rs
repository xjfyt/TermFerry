//! Display metadata and one-shot use of credentials from the encrypted account.
//! Only an SSH session receives the secret. The page never receives it.
use super::{Data, Host, HostMeta, Identity, Library, MobileHost, desktop_id, input, mobile_id};
use crate::sync::Connection;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::collections::BTreeMap;
use termferry_model::AuthKind;
use termferry_ssh::PublicIdentity;
use termferry_vault::Store;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::sync) struct IdentityRow {
    id: String,
    label: String,
    username: String,
    kind: &'static str,
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    host_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    public_key: Option<String>,
}

fn kind(i: &Identity) -> &'static str {
    match i.kind {
        AuthKind::Password => "password",
        AuthKind::Key => "key",
        AuthKind::KeyFile => "keyFile",
        AuthKind::Interactive => "interactive",
    }
}

fn unavailable(i: &Identity) -> Option<&'static str> {
    if !i.key_path.is_empty() {
        return Some("keyFile");
    }
    if !i.username.is_empty() && !input::display_label(&i.username, 128) {
        return Some("invalid");
    }
    match i.kind {
        AuthKind::Password if i.password.is_empty() => Some("missing"),
        AuthKind::Key if i.private_key.trim().is_empty() => Some("missing"),
        AuthKind::KeyFile => Some("keyFile"),
        AuthKind::Interactive => Some("interactive"),
        _ => None,
    }
}

impl Library {
    pub(super) fn usable(&self, id: &str) -> Option<&Identity> {
        // Never silently use a record the mobile identity picker cannot show.
        mobile_id(id)?;
        match self.records.get(id)? {
            Data::Identity(i) if !self.conflicts.contains(id) && unavailable(i).is_none() => {
                Some(i)
            }
            _ => None,
        }
    }

    // Honor desktop's effective login: an explicit host username overrides
    // the identity default. Both may be absent on a reusable key.
    pub(super) fn linked(
        &self,
        id: &str,
        h: &Host,
        entry: &MobileHost,
    ) -> Option<(&'static str, &Identity)> {
        if h.jump_id.is_some() || self.conflicts.contains(id) || entry.username.is_empty() {
            return None;
        }
        let i = self.usable(h.identity_id.as_deref()?)?;
        Some((kind(i), i))
    }

    pub(super) fn identity_list(&self, hosts: &BTreeMap<String, HostMeta>) -> Vec<IdentityRow> {
        let mut links = BTreeMap::<&str, Vec<String>>::new();
        for (id, h) in hosts {
            if let Some(link) = h.identity_id.as_deref() {
                links.entry(link).or_default().push(id.clone());
            }
        }
        let mut rows = Vec::new();
        for (id, data) in &self.records {
            let Data::Identity(i) = data else { continue };
            let Some(compact) = mobile_id(id) else {
                continue;
            };
            let reason = if self.conflicts.contains(id) {
                Some("conflict")
            } else {
                unavailable(i)
            };
            // Parsing a previously stored public key is cheap. Never derive
            // it by decrypting a private key on every sync status update.
            let public = if matches!(i.kind, AuthKind::Key) && i.public_key.len() <= 16 * 1024 {
                PublicIdentity::parse(&i.public_key)
            } else {
                None
            };
            rows.push(IdentityRow {
                host_ids: links.remove(compact.as_str()).unwrap_or_default(),
                id: compact,
                label: if input::clean(&i.label, 128) {
                    i.label.clone()
                } else {
                    String::new()
                },
                username: if input::clean(&i.username, 128) {
                    i.username.clone()
                } else {
                    String::new()
                },
                kind: kind(i),
                available: reason.is_none(),
                reason,
                fingerprint: public.as_ref().map(|key| key.fingerprint.clone()),
                public_key: public.map(|key| {
                    key.openssh
                        .split_whitespace()
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" ")
                }),
            });
        }
        rows.sort_by_cached_key(|row| row.label.to_lowercase());
        rows
    }
}

// The caller checks device approval and the generation for explicit choices.
// Never use a cloud credential on an ad hoc destination or an indirect route.
pub(in crate::sync) fn credential(store: &Store, c: &Connection) -> Result<Identity> {
    let library = Library::load(store)?;
    let id = desktop_id(&c.host_id)?;
    let Some(Data::Host(h)) = library.records.get(&id) else {
        anyhow::bail!("Missing host");
    };
    let entry = library
        .host(&id, h)
        .map_err(|_| anyhow::anyhow!("Unsupported host"))?;
    ensure!(
        !library.conflicts.contains(&id)
            && entry.jump_id.is_none()
            && entry.host == c.host
            && entry.port == c.port
            && input::display_label(&c.username, 128)
            && library.trusted(&entry.endpoint(), &c.fingerprint),
        "Host binding changed"
    );
    let identity = match &c.identity_id {
        // A user may explicitly select a reusable identity and enter a
        // username for this attempt. Neither change edits the saved host.
        Some(selected) => library.usable(&desktop_id(selected)?),
        None => {
            ensure!(entry.username == c.username, "Login changed");
            library.linked(&id, h, &entry).map(|(_, i)| i)
        }
    };
    let identity = identity.context("Unavailable identity")?;
    // Old desktop records may carry unused fields from a different login
    // method. Only copy the material needed for this exact SSH attempt.
    Ok(match identity.kind {
        AuthKind::Password => Identity {
            password: identity.password.clone(),
            ..Default::default()
        },
        AuthKind::Key => Identity {
            kind: AuthKind::Key,
            private_key: identity.private_key.clone(),
            passphrase: identity.passphrase.clone(),
            ..Default::default()
        },
        _ => anyhow::bail!("Unavailable identity"),
    })
}
