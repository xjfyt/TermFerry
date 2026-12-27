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
use termferry_model::{AuthKind, Host, Identity, OS_ICONS, RecordData as Data};
use termferry_vault::Store;
use uuid::Uuid;
use zeroize::Zeroize;

const PREF: &str = "mobile.profile.v1";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub data: Profile,
    pub skipped: usize,
    pub skipped_hosts: usize,
    pub skipped_snippets: usize,
    pub read_only_hosts: Vec<ReadOnlyHost>,
    pub identities: BTreeMap<String, String>,
    pub groups: Vec<GroupRow>,
    pub host_meta: BTreeMap<String, HostMeta>,
}

// These fields live outside Profile. They cannot be supplied by the page on
// save, and group IDs distinguish desktop folders with the same display name.
#[derive(Serialize)]
pub(super) struct GroupRow {
    id: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Unsupported {
    Address,
    Port,
    Username,
    Label,
    Id,
    Jump,
    MultiHop,
    MissingJump,
}

// Never include a record ID, route, identity or username. A desktop-only
// entry is a diagnostic row, not a target for editing or connecting.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReadOnlyHost {
    reason: Unsupported,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct HostMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    group_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    os_icon: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

impl HostMeta {
    fn new(store: &Store, host: &Host, entry: &MobileHost) -> Self {
        // Store::list deliberately strips detected_os from editable records.
        // Read the endpoint cache with the same manual override as desktop.
        let icon = store.os_icon(host);
        Self {
            group_id: host
                .group_id
                .as_deref()
                .filter(|_| !entry.group.is_empty())
                .and_then(mobile_id),
            os_icon: OS_ICONS
                .iter()
                .find_map(|&(slug, _)| slug.eq_ignore_ascii_case(icon.trim()).then_some(slug)),
            tags: host
                .tags
                .iter()
                .filter(|s| input::display_label(s, 96))
                .take(64)
                .cloned()
                .collect(),
        }
    }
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

    fn group(&self, h: &Host) -> Option<&str> {
        match self.records.get(h.group_id.as_ref()?)? {
            Data::Group(g) if input::display_label(&g.label, 64) => Some(&g.label),
            _ => None,
        }
    }

    fn summary(&self, h: &Host, reason: Unsupported) -> ReadOnlyHost {
        let host = input::normalized(&h.host);
        // Desktop aliases can themselves contain pasted connection strings.
        let label = if input::safe_alias(&h.label) {
            h.label.clone()
        } else {
            host.clone().unwrap_or_default()
        };
        ReadOnlyHost {
            reason,
            label,
            group_id: self
                .group(h)
                .and_then(|_| mobile_id(h.group_id.as_deref()?)),
            port: (host.is_some() && h.port > 0).then_some(h.port),
            host,
        }
    }

    fn entry(&self, id: &str, h: &Host) -> Result<MobileHost, Unsupported> {
        let id = mobile_id(id).ok_or(Unsupported::Id)?;
        let entry = MobileHost {
            favorite: self.device.favorites.contains(&id),
            id,
            host: input::normalized(&h.host).ok_or(Unsupported::Address)?,
            port: h.port,
            label: h.label.clone(),
            username: if h.username.is_empty() {
                // An unbound account is a prompt at connection time.
                self.identity(h)
                    .map(|i| i.username.clone())
                    .unwrap_or_default()
            } else {
                h.username.clone()
            },
            group: self.group(h).unwrap_or_default().to_owned(),
            jump_id: match &h.jump_id {
                Some(id) => Some(mobile_id(id).ok_or(Unsupported::Jump)?),
                None => None,
            },
        };
        entry.check()?;
        Ok(entry)
    }

    fn host(&self, id: &str, h: &Host) -> Result<MobileHost, Unsupported> {
        let entry = self.entry(id, h)?;
        if let Some(gateway) = &h.jump_id {
            let Some(Data::Host(peer)) = self.records.get(gateway) else {
                return Err(Unsupported::MissingJump);
            };
            if peer.jump_id.is_some() {
                return Err(Unsupported::MultiHop);
            }
            self.entry(gateway, peer).map_err(|_| Unsupported::Jump)?;
        }
        Ok(entry)
    }

    fn linked(&self, id: &str, h: &Host, entry: &MobileHost) -> Option<(&'static str, &Identity)> {
        if h.jump_id.is_some() || self.conflicts.contains(id) {
            return None;
        }
        let i = self.identity(h)?;
        if entry.username.is_empty() || !i.key_path.is_empty() || entry.username != i.username {
            return None;
        }
        let kind = match i.kind {
            AuthKind::Password if !i.password.is_empty() => "password",
            AuthKind::Key if !i.private_key.trim().is_empty() => "key",
            _ => return None,
        };
        Some((kind, i))
    }

    fn project(&self, store: &Store) -> Snapshot {
        let mut hosts = Vec::new();
        let mut snippets = Vec::new();
        let mut identities = BTreeMap::new();
        let mut groups = Vec::new();
        let mut host_meta = BTreeMap::new();
        let mut read_only_hosts = Vec::new();
        let mut total_snippets = 0;
        for (id, data) in &self.records {
            match data {
                Data::Host(h) => match self.host(id, h) {
                    Ok(entry) => {
                        if let Some((kind, _)) = self.linked(id, h, &entry) {
                            identities.insert(entry.id.clone(), kind.into());
                        }
                        host_meta.insert(entry.id.clone(), HostMeta::new(store, h, &entry));
                        hosts.push(entry);
                    }
                    Err(reason) => read_only_hosts.push(self.summary(h, reason)),
                },
                Data::Snippet(s) => {
                    total_snippets += 1;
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
                Data::Group(g) if input::display_label(&g.label, 64) => {
                    if let Some(id) = mobile_id(id) {
                        groups.push(GroupRow {
                            id,
                            label: g.label.clone(),
                        });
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
        let skipped_hosts = read_only_hosts.len();
        let skipped_snippets = total_snippets - snippets.len();
        Snapshot {
            skipped: skipped_hosts + skipped_snippets,
            skipped_hosts,
            skipped_snippets,
            read_only_hosts,
            groups,
            host_meta,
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
    Ok(Library::load(store)?.project(store))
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
    let entry = library
        .host(&id, h)
        .map_err(|_| anyhow::anyhow!("Unsupported host"))?;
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
