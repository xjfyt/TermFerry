//! Optional, operator-managed SSH. Only the delegated records key is wrapped
//! for this service. Local device keys and recovery proofs never enter it.
use crate::{ManagedRoute, Target};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use termferry_model::{AuthKind, Record, RecordData as Data};
use termferry_record_crypto::{self as crypto, Key};
use uuid::Uuid;
use zeroize::Zeroizing;

fn private() -> Option<Zeroizing<Key>> {
    let value = Zeroizing::new(std::env::var("TF_MANAGED_KEY").ok()?);
    crypto::parse(&value)
        .ok()
        .filter(|k| *k != [0; 32])
        .map(Zeroizing::new)
}
pub fn managed_enabled() -> bool {
    private().is_some()
}
pub fn managed_public() -> Option<String> {
    Some(crypto::public(&*private()?))
}
pub async fn managed_ready(conn: &mut PgConnection, subject: &str) -> Result<bool, sqlx::Error> {
    if !managed_enabled() {
        return Ok(false);
    }
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tf_managed_accounts WHERE subject=$1)")
        .bind(subject)
        .fetch_one(conn)
        .await
}

#[derive(sqlx::FromRow)]
struct Row {
    vault_id: Uuid,
    operation_id: Uuid,
    record_id: String,
    revision: i64,
    base_revision: i64,
    schema_version: i32,
    key_version: i32,
    ciphertext: String,
}
impl Row {
    fn read(self, key: &Key) -> Result<(i64, Record)> {
        ensure!(
            self.schema_version == 1 && self.key_version == 1,
            "Unsupported record"
        );
        let aad = serde_json::to_vec(&(
            "TermFerry record",
            self.vault_id.to_string(),
            &self.record_id,
            self.operation_id.to_string(),
            self.base_revision,
            self.schema_version,
            self.key_version,
            false,
        ))?;
        let clear = crypto::decrypt(key, &aad, &URL_SAFE_NO_PAD.decode(self.ciphertext)?)?;
        let record: Record =
            serde_json::from_slice(&clear).map_err(|_| anyhow::anyhow!("Unsupported record"))?;
        ensure!(
            record.id == self.record_id && !record.local_only(),
            "Invalid record binding"
        );
        Ok((self.revision, record))
    }
}
async fn rows(conn: &mut PgConnection, subject: &str) -> Result<Vec<Row>> {
    Ok(sqlx::query_as(
        "SELECT * FROM (
        SELECT DISTINCT ON(record_id) vault_id,operation_id,record_id,revision,base_revision,
        schema_version,key_version,ciphertext,deleted FROM tf_changes
        WHERE subject=$1 ORDER BY record_id, revision DESC) latest WHERE NOT deleted",
    )
    .bind(subject)
    .fetch_all(conn)
    .await?)
}
pub async fn provision(conn: &mut PgConnection, subject: &str, envelope: &str) -> Result<()> {
    let private = private().context("Managed mode disabled")?;
    let key = Zeroizing::new(crypto::unseal(&private, envelope)?);
    for row in rows(conn, subject).await? {
        row.read(&key)?;
    }
    sqlx::query("INSERT INTO tf_managed_accounts(subject,envelope) VALUES($1,$2)")
        .bind(subject)
        .bind(envelope)
        .execute(conn)
        .await?;
    Ok(())
}
async fn delegated(conn: &mut PgConnection, subject: &str) -> Result<Option<Zeroizing<Key>>> {
    let Some(private) = private() else {
        return Ok(None);
    };
    let blob: Option<String> =
        sqlx::query_scalar("SELECT envelope FROM tf_managed_accounts WHERE subject=$1")
            .bind(subject)
            .fetch_optional(conn)
            .await?;
    blob.map(|value| crypto::unseal(&private, &value).map(Zeroizing::new))
        .transpose()
}
pub async fn device_envelope(
    conn: &mut PgConnection,
    subject: &str,
    public_key: &str,
) -> Result<Option<String>> {
    delegated(conn, subject)
        .await?
        .map(|key| crypto::seal(public_key, &key))
        .transpose()
}

#[derive(Default)]
pub(crate) struct Catalog {
    items: HashMap<String, (i64, Data)>,
    pins: HashMap<(String, u16), String>,
    disabled: HashSet<String>,
}
pub(crate) struct Entry {
    pub version: Uuid,
    pub route: ManagedRoute,
    pub available: bool,
    pub can_prompt: bool,
}
impl Catalog {
    pub async fn load(conn: &mut PgConnection, subject: &str) -> Result<Self> {
        let mut catalog = Self::default();
        let Some(key) = delegated(conn, subject).await? else {
            return Ok(catalog);
        };
        for row in rows(conn, subject).await? {
            let (rev, record) = row.read(&key)?;
            if let Data::KnownHost(pin) = &record.data {
                catalog.merge_pin(&pin.host, pin.port, &pin.fingerprint);
            }
            catalog.items.insert(record.id, (rev, record.data));
        }
        let pins: Vec<(String, i32, String)> =
            sqlx::query_as("SELECT host,port,fingerprint FROM tf_web_pins WHERE subject=$1")
                .bind(subject)
                .fetch_all(&mut *conn)
                .await?;
        for (host, port, fp) in pins {
            catalog.merge_pin(&host, port.try_into()?, &fp);
        }
        catalog.disabled = sqlx::query_scalar::<_, String>(
            "SELECT target_id FROM tf_web_disabled WHERE subject=$1",
        )
        .bind(subject)
        .fetch_all(conn)
        .await?
        .into_iter()
        .collect();
        Ok(catalog)
    }
    fn merge_pin(&mut self, host: &str, port: u16, fp: &str) {
        self.pins
            .entry((host.trim().to_ascii_lowercase(), port))
            .and_modify(|s| {
                if s != fp {
                    *s = "conflict".into()
                }
            })
            .or_insert_with(|| fp.into());
    }
    pub fn host(&self, id: &str) -> Option<&termferry_model::Host> {
        match self.items.get(id) {
            Some((_, Data::Host(h))) => Some(h),
            _ => None,
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        matches!(self.items.get(id), Some((_, Data::Host(_))))
    }
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        self.items.keys().filter_map(|id| self.get(id))
    }
    pub fn get(&self, id: &str) -> Option<Entry> {
        self.build(id, &mut HashSet::new())
    }
    fn build(&self, id: &str, seen: &mut HashSet<String>) -> Option<Entry> {
        if self.disabled.contains(id) || seen.len() >= 8 || !seen.insert(id.to_owned()) {
            return None;
        }
        let (rev, Data::Host(h)) = self.items.get(id)? else {
            return None;
        };
        let mut hash = Sha256::new();
        hash.update(id.as_bytes());
        hash.update(rev.to_be_bytes());
        let group_name = h
            .group_id
            .as_ref()
            .and_then(|id| self.items.get(id))
            .and_then(|(rev, v)| {
                if let Data::Group(g) = v {
                    hash.update(rev.to_be_bytes());
                    Some(g.label.clone())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let mut username = h.username.trim().to_owned();
        let mut password = String::new();
        let mut private_key = String::new();
        let mut passphrase = String::new();
        if let Some((revision, Data::Identity(i))) =
            h.identity_id.as_ref().and_then(|id| self.items.get(id))
        {
            hash.update(revision.to_be_bytes());
            if username.is_empty() {
                username = i.username.trim().to_owned();
            }
            match i.kind {
                AuthKind::Password | AuthKind::Interactive => password = i.password.clone(),
                AuthKind::Key if i.key_path.is_empty() => {
                    private_key = i.private_key.clone();
                    passphrase = i.passphrase.clone();
                }
                _ => {}
            }
        }
        let fingerprint = self
            .pins
            .get(&(h.host.trim().to_ascii_lowercase(), h.port))
            .cloned()
            .unwrap_or_default();
        hash.update(fingerprint.as_bytes());
        let target = Target {
            id: id.into(),
            label: h.display_name().to_owned(),
            group_name,
            host: h.host.trim().to_owned(),
            port: i32::from(h.port),
            username,
            fingerprint,
            identity: "managed".into(),
        };
        let mut usable = target.fingerprint != "conflict";
        let mut needs_input =
            target.username.is_empty() || (password.is_empty() && private_key.is_empty());
        let mut route = ManagedRoute {
            target,
            password,
            private_key,
            passphrase,
            jump: None,
        };
        if let Some(jump_id) = &h.jump_id {
            if let Some(entry) = self.build(jump_id, seen) {
                hash.update(entry.version.as_bytes());
                usable &= entry.available || entry.can_prompt;
                needs_input |= entry.can_prompt;
                route.jump = Some(Box::new(entry.route));
            } else {
                // Never accidentally turn an unresolved jump chain into a direct connection.
                usable = false;
                route.password.clear();
                route.private_key.clear();
            }
        }
        let mut version = [0; 16];
        version.copy_from_slice(&hash.finalize()[..16]);
        Some(Entry {
            route,
            version: Uuid::from_bytes(version),
            available: usable && !needs_input,
            can_prompt: usable && needs_input,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::{Group, Host, Identity};

    #[test]
    fn managed_jump_route_binds_its_trace_and_never_falls_back_to_direct() {
        let mut catalog = Catalog::default();
        let host = Host {
            host: "dev.example.org".into(),
            identity_id: Some("account".into()),
            group_id: Some("lab".into()),
            jump_id: Some("jump".into()),
            ..Default::default()
        };
        let jump = Host {
            host: "jump.example.org".into(),
            jump_id: None,
            ..host.clone()
        };
        catalog.items.extend([
            (
                "lab".into(),
                (
                    1,
                    Data::Group(Group {
                        label: "Lab".into(),
                    }),
                ),
            ),
            (
                "account".into(),
                (
                    2,
                    Data::Identity(Identity {
                        kind: AuthKind::Key,
                        username: "test".into(),
                        private_key: "fixture-key-material".into(),
                        ..Default::default()
                    }),
                ),
            ),
            ("host".into(), (3, Data::Host(host))),
            ("jump".into(), (4, Data::Host(jump))),
        ]);
        let entry = catalog.get("host").unwrap();
        assert!(entry.available);
        assert_eq!(entry.route.target.group_name, "Lab");
        assert_eq!(entry.route.target.username, "test");
        let trace = Uuid::new_v4();
        let blob = crate::seal_route("fixture", &trace, &entry.route).unwrap();
        assert!(!blob.contains("fixture-key-material"));
        assert!(crate::open_route("fixture", &Uuid::new_v4(), &blob).is_err());
        let restored = crate::open_route("fixture", &trace, &blob).unwrap();
        assert_eq!(
            restored.jump.as_ref().unwrap().private_key,
            "fixture-key-material"
        );
        catalog.disabled.insert("jump".into());
        assert!(!catalog.get("host").unwrap().available);
        assert!(!catalog.get("host").unwrap().can_prompt);
        catalog.disabled.clear();
        catalog.merge_pin("JUMP.example.org", 22, "first");
        catalog.merge_pin("jump.example.org", 22, "second");
        assert!(!catalog.get("host").unwrap().available);
        assert!(!catalog.get("host").unwrap().can_prompt);
    }
}
