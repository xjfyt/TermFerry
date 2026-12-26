//! The account library is a view of the encrypted vault, not a second copy of
//! its records. Only representable hosts and single-line snippets are editable.
//! Private device preferences live in the same local transaction as edits.
mod input;
#[cfg(test)]
mod tests;
mod write;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use termferry_model::{AuthKind, Host, Identity, RecordData as Data};
use termferry_vault::Store;
use uuid::Uuid;
use zeroize::Zeroize;

const PREF: &str = "mobile.profile.v1";

#[derive(Serialize)]
pub(super) struct Snapshot {
    pub data: Profile,
    pub skipped: usize,
    pub identities: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    version: u8,
    hosts: Vec<MobileHost>,
    // Require a complete snapshot. A missing list must never mean "delete all".
    snippets: Vec<MobileSnippet>,
    resume: Vec<String>,
    pins: BTreeMap<String, String>,
    font: u8,
    language: String,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MobileHost {
    id: String,
    host: String,
    port: u16,
    username: String,
    label: String,
    group: String,
    favorite: bool,
    #[serde(
        default,
        deserialize_with = "route",
        skip_serializing_if = "Option::is_none"
    )]
    jump_id: Option<String>,
}

// An absent jump means direct. A malformed route must never mean direct.
fn route<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct MobileSnippet {
    id: String,
    name: String,
    command: String,
}

// A pin for a destination behind a jump is valid only while that exact
// gateway is still configured, even if a peer reused its record ID.
#[derive(Serialize, Deserialize, PartialEq)]
struct Binding {
    endpoint: String,
    username: String,
    jump: Option<String>,
}

impl MobileHost {
    fn binding(&self) -> Binding {
        Binding {
            endpoint: self.endpoint(),
            username: self.username.clone(),
            jump: self.jump_id.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Device {
    favorites: BTreeSet<String>,
    pins: BTreeMap<String, String>,
    resume: Vec<String>,
    bindings: BTreeMap<String, Binding>,
    font: u8,
    language: String,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            favorites: BTreeSet::new(),
            pins: BTreeMap::new(),
            resume: Vec::new(),
            bindings: BTreeMap::new(),
            font: 14,
            language: "system".into(),
        }
    }
}

// Only canonical desktop UUIDs have a lossless representation in the mobile
// 32-hex-character namespace. Do not merge different spellings of one UUID.
fn mobile_id(id: &str) -> Option<String> {
    let uuid = Uuid::parse_str(id).ok()?;
    (uuid.to_string() == id).then(|| uuid.simple().to_string())
}

fn desktop_id(id: &str) -> Result<String> {
    let uuid = Uuid::parse_str(id)?;
    ensure!(uuid.simple().to_string() == id, "Invalid mobile ID");
    Ok(uuid.to_string())
}

struct Library {
    records: BTreeMap<String, Data>,
    conflicts: BTreeSet<String>,
    device: Device,
}

impl Drop for Library {
    fn drop(&mut self) {
        for data in self.records.values_mut() {
            if let Data::Identity(i) = data {
                i.password.zeroize();
                i.private_key.zeroize();
                i.passphrase.zeroize();
            }
        }
    }
}

impl Library {
    fn load(store: &Store) -> Result<Self> {
        let device = store
            .preference(PREF)?
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            records: store.list()?.into_iter().map(|r| (r.id, r.data)).collect(),
            conflicts: store.conflicts()?.into_iter().map(|c| c.id).collect(),
            device,
        })
    }

    fn identity(&self, host: &Host) -> Option<&Identity> {
        let id = host.identity_id.as_ref()?;
        match self.records.get(id)? {
            Data::Identity(i) if !self.conflicts.contains(id) => Some(i),
            _ => None,
        }
    }

    fn host(&self, id: &str, h: &Host) -> Option<MobileHost> {
        let id = mobile_id(id)?;
        let group = h.group_id.as_ref().and_then(|id| self.records.get(id));
        let entry = MobileHost {
            favorite: self.device.favorites.contains(&id),
            id,
            host: input::normalized(&h.host)?,
            port: h.port,
            label: h.label.clone(),
            username: if h.username.is_empty() {
                self.identity(h)?.username.clone()
            } else {
                h.username.clone()
            },
            group: match group {
                Some(Data::Group(g)) if input::clean(&g.label, 64) => g.label.clone(),
                _ => String::new(),
            },
            jump_id: match &h.jump_id {
                Some(id) => Some(mobile_id(id)?),
                None => None,
            },
        };
        entry.valid().then_some(entry)
    }

    fn linked(&self, id: &str, h: &Host, entry: &MobileHost) -> Option<(&'static str, &Identity)> {
        if h.jump_id.is_some() || self.conflicts.contains(id) {
            return None;
        }
        let i = self.identity(h)?;
        if !i.key_path.is_empty() || entry.username != i.username {
            return None;
        }
        let kind = match i.kind {
            AuthKind::Password if !i.password.is_empty() => "password",
            AuthKind::Key if !i.private_key.trim().is_empty() => "key",
            _ => return None,
        };
        Some((kind, i))
    }

    fn project(&self) -> Snapshot {
        let mut hosts = Vec::new();
        let mut snippets = Vec::new();
        let mut identities = BTreeMap::new();
        let mut total = 0;
        for (id, data) in &self.records {
            match data {
                Data::Host(h) => {
                    total += 1;
                    if let Some(entry) = self.host(id, h) {
                        if let Some((kind, _)) = self.linked(id, h, &entry) {
                            identities.insert(entry.id.clone(), kind.into());
                        }
                        hosts.push(entry);
                    }
                }
                Data::Snippet(s) => {
                    total += 1;
                    if let Some(id) = mobile_id(id) {
                        let entry = MobileSnippet {
                            id,
                            name: s.label.clone(),
                            command: s.command.clone(),
                        };
                        if entry.valid() {
                            snippets.push(entry);
                        }
                    }
                }
                _ => {}
            }
        }
        let direct: BTreeSet<_> = hosts
            .iter()
            .filter(|h| h.jump_id.is_none())
            .map(|h| h.id.clone())
            .collect();
        hosts.retain(|h| h.jump_id.as_ref().is_none_or(|id| direct.contains(id)));
        let stable: BTreeSet<_> = hosts
            .iter()
            .filter(|h| self.device.bindings.get(&h.id) == Some(&h.binding()))
            .map(|h| h.id.as_str())
            .collect();
        let mut pins = self.device.pins.clone();
        pins.retain(|key, _| {
            input::jump(key).is_none_or(|id| direct.contains(id) && stable.contains(id))
        });
        let mut resume = self.device.resume.clone();
        resume.retain(|id| {
            stable.contains(id.as_str())
                && self.device.bindings[id]
                    .jump
                    .as_ref()
                    .is_none_or(|via| stable.contains(via.as_str()))
        });
        Snapshot {
            skipped: total - hosts.len() - snippets.len(),
            identities,
            data: Profile {
                version: 1,
                hosts,
                snippets,
                pins,
                resume,
                font: self.device.font,
                language: self.device.language.clone(),
            },
        }
    }
}

pub(super) fn snapshot(store: &Store) -> Result<Snapshot> {
    Ok(Library::load(store)?.project())
}

// Called only after the bridge checks the authenticated device and forbids
// a via session. Resolve the entire association again, never a JS-supplied
// identity ID. Synced KnownHost records do not authorize a mobile login.
pub(super) fn credential(
    store: &Store,
    host_id: &str,
    host: &str,
    port: u16,
    username: &str,
    fingerprint: &str,
) -> Result<Identity> {
    let library = Library::load(store)?;
    let id = desktop_id(host_id)?;
    let Some(Data::Host(h)) = library.records.get(&id) else {
        anyhow::bail!("Missing host");
    };
    let entry = library.host(&id, h).context("Unsupported host")?;
    ensure!(
        entry.host == host
            && entry.port == port
            && entry.username == username
            && library
                .device
                .pins
                .get(&entry.endpoint())
                .map(String::as_str)
                == Some(fingerprint),
        "Host binding changed"
    );
    let (_, identity) = library
        .linked(&id, h, &entry)
        .context("Unavailable identity")?;
    Ok(identity.clone())
}

pub(super) fn save(store: &Store, next: Profile) -> Result<()> {
    let library = Library::load(store)?;
    next.validate()?;
    library.write(store, next)
}
