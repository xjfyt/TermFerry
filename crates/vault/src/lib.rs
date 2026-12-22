//! Local-first encrypted storage for a personal TermFerry profile.
mod cloud;
mod crypto;
mod sync;

use anyhow::{Context, Result, ensure};
use crypto::{Key, encoded, pairing, public, random};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use termferry_model::{Record, RecordData};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone)]
pub struct Store(Arc<Inner>);

struct Inner {
    database: Mutex<Database>,
    sync_gate: tokio::sync::Mutex<()>,
    changes: AtomicU64,
    wake: tokio::sync::Notify,
    http: reqwest::Client,
    ephemeral: bool,
}

struct Database {
    sqlite: Connection,
    key: Zeroizing<Key>,
    version: i64,
    profile: Profile,
    error: Option<String>,
    last_sync: i64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Item {
    current: Option<Record>,
    revision: i64,
    dirty: bool,
    // Durable exact request for lost replies; edits continue in 'current'.
    flight: Option<sync::Mutation>,
    conflict: Option<Conflict>,
    sensitive: bool,
    local: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    id: String,
    name: String,
    private: Key,
    secret: Key,
    server: String,
    account: String,
    token: String,
    master: Option<Key>,
    vault: String,
    epoch: String,
    cursor: i64,
    sync_secrets: bool,
    items: BTreeMap<String, Item>,
    #[serde(default)]
    prefs: BTreeMap<String, String>,
}

impl Drop for Profile {
    fn drop(&mut self) {
        self.private.zeroize();
        self.secret.zeroize();
        self.master.zeroize();
        self.token.zeroize();
    }
}

impl Profile {
    fn fresh() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: std::env::consts::OS.into(),
            private: random(),
            secret: random(),
            server: String::new(),
            account: String::new(),
            token: String::new(),
            master: None,
            vault: String::new(),
            epoch: String::new(),
            cursor: 0,
            sync_secrets: false,
            items: BTreeMap::new(),
            prefs: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Conflict {
    pub id: String,
    pub local: Option<Record>,
    pub remote: Option<Record>,
}

#[derive(Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub approved: bool,
    pub revoked: bool,
    pub pairing_code: String,
    public_key: String,
}

#[derive(Clone, Default)]
pub struct Status {
    pub server: String,
    pub device_id: String,
    pub name: String,
    pub logged_in: bool,
    pub approved: bool,
    pub pairing_code: String,
    pub pending: usize,
    pub conflicts: usize,
    pub error: Option<String>,
    pub last_sync: i64,
    pub sync_secrets: bool,
}

fn snapshot(key: &Key, profile: &Profile) -> Result<Vec<u8>> {
    let bytes = Zeroizing::new(serde_json::to_vec(profile)?);
    crypto::encrypt(key, b"TermFerry profile v1", &bytes)
}

impl Store {
    pub fn open() -> Result<Self> {
        let root = std::env::var_os("TERMFERRY_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|p| p.join("TermFerry")))
            .context("No local data directory")?;
        std::fs::create_dir_all(&root)?;
        let conn = Connection::open(root.join("vault.sqlite3"))?;
        Self::init(conn, false)
    }

    pub fn ephemeral() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, true)
    }

    fn init(mut sqlite: Connection, ephemeral: bool) -> Result<Self> {
        sqlite.busy_timeout(Duration::from_secs(3))?;
        sqlite.execute_batch(
            "CREATE TABLE IF NOT EXISTS profile (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            handle TEXT NOT NULL, version INTEGER NOT NULL, data BLOB NOT NULL
        )",
        )?;
        let tx = sqlite.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row = tx
            .query_row(
                "SELECT handle,version,data FROM profile WHERE singleton=1",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .optional()?;
        let (key, version, profile) = if let Some((handle, version, bytes)) = row {
            let secret=Zeroizing::new(keyring::Entry::new("TermFerry",&handle)?.get_password()
                .context("Cannot access vault key. Restore the system keychain or use a new profile.")?);
            let key = Zeroizing::new(crypto::parse(&secret)?);
            let clear = crypto::decrypt(&key, b"TermFerry profile v1", &bytes)?;
            let profile: Profile =
                serde_json::from_slice(&clear).context("Unsupported local vault format")?;
            (key, version, profile)
        } else {
            let handle = Uuid::new_v4().to_string();
            let key = Zeroizing::new(random());
            let profile = Profile::fresh();
            if !ephemeral {
                let entry = keyring::Entry::new("TermFerry", &handle)?;
                let secret = Zeroizing::new(encoded(&*key));
                entry
                    .set_password(&secret)
                    .context("System credential storage is unavailable")?;
                ensure!(
                    Zeroizing::new(entry.get_password()?) == secret,
                    "Could not verify keychain storage"
                );
            }
            tx.execute(
                "INSERT INTO profile VALUES (1,?1,1,?2)",
                params![handle, snapshot(&key, &profile)?],
            )?;
            (key, 1, profile)
        };
        tx.commit()?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self(Arc::new(Inner {
            database: Mutex::new(Database {
                sqlite,
                key,
                version,
                profile,
                error: None,
                last_sync: 0,
            }),
            sync_gate: tokio::sync::Mutex::new(()),
            changes: AtomicU64::new(1),
            wake: tokio::sync::Notify::new(),
            http,
            ephemeral,
        })))
    }

    fn db(&self) -> MutexGuard<'_, Database> {
        self.0.database.lock().unwrap_or_else(|e| e.into_inner())
    }

    // A personal vault is small. Publish the new in-memory view only when the
    // single authenticated snapshot (including all pending requests) is durable.
    fn update<T>(&self, f: impl FnOnce(&mut Profile) -> Result<T>) -> Result<T> {
        let mut db = self.db();
        let mut next = db.profile.clone();
        let result = f(&mut next)?;
        let bytes = snapshot(&db.key, &next)?;
        ensure!(
            db.sqlite.execute(
                "UPDATE profile SET data=?1,version=version+1 WHERE singleton=1 AND version=?2",
                params![bytes, db.version]
            )? == 1,
            "Vault changed in another process. Reopen TermFerry."
        );
        db.version += 1;
        db.profile = next;
        self.0.changes.fetch_add(1, Ordering::Release);
        Ok(result)
    }

    pub fn generation(&self) -> u64 {
        self.0.changes.load(Ordering::Acquire)
    }
    pub fn is_ephemeral(&self) -> bool {
        self.0.ephemeral
    }
    pub fn list(&self) -> Result<Vec<Record>> {
        Ok(self
            .db()
            .profile
            .items
            .values()
            .filter_map(|item| item.current.clone())
            .collect())
    }
    pub fn preference(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().profile.prefs.get(key).cloned())
    }
    pub fn set_preference(&self, key: &str, value: &str) -> Result<()> {
        self.update(|p| {
            p.prefs.insert(key.into(), value.into());
            Ok(())
        })
    }

    pub fn put(&self, record: &Record) -> Result<()> {
        self.put_many(std::slice::from_ref(record))
    }
    pub fn put_many(&self, records: &[Record]) -> Result<()> {
        self.update(|profile| {
            for record in records {
                ensure!(
                    !record.id.is_empty() && record.id.len() <= 128,
                    "Invalid record ID"
                );
                let item = profile.items.entry(record.id.clone()).or_default();
                if let Some(current) = &item.current {
                    ensure!(
                        std::mem::discriminant(&current.data)
                            == std::mem::discriminant(&record.data),
                        "Record type changed"
                    );
                }
                item.current = Some(record.clone());
                item.sensitive = record.sensitive();
                item.local = record.local_only()
                    || matches!(&record.data,RecordData::Identity(i) if !i.key_path.is_empty());
                item.dirty = !item.local;
                if let Some(c) = &mut item.conflict {
                    c.local = item.current.clone();
                }
            }
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn delete(&self, id: &str) -> Result<()> {
        self.update(|p| {
            if let Some(item) = p.items.get_mut(id) {
                if item.local && item.revision == 0 && item.flight.is_none() {
                    p.items.remove(id);
                } else {
                    item.current = None;
                    item.dirty = true;
                    item.local = false;
                    if let Some(c) = &mut item.conflict {
                        c.local = None;
                    }
                }
            }
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn set_sync_secrets(&self, enabled: bool) -> Result<()> {
        let _guard = self
            .0
            .sync_gate
            .try_lock()
            .context("Sync in progress. Retry shortly.")?;
        self.update(|p| {
            p.sync_secrets = enabled;
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }

    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        Ok(self
            .db()
            .profile
            .items
            .values()
            .filter_map(|i| i.conflict.clone())
            .collect())
    }
    pub fn resolve(&self, id: &str, keep_local: bool) -> Result<()> {
        self.update(|p| {
            let item = p.items.get_mut(id).context("No such record")?;
            let conflict = item.conflict.take().context("No conflict")?;
            if !keep_local {
                item.current = conflict.remote;
                item.local = false;
                item.sensitive = item.current.as_ref().is_some_and(Record::sensitive);
            }
            item.dirty = keep_local;
            item.flight = None;
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn status(&self) -> Status {
        let db = self.db();
        let p = &db.profile;
        Status {
            server: p.server.clone(),
            device_id: p.id.clone(),
            name: p.name.clone(),
            logged_in: !p.token.is_empty(),
            approved: p.master.is_some() && !p.token.is_empty(),
            pairing_code: pairing(&public(&p.private)),
            pending: p
                .items
                .values()
                .filter(|i| i.dirty && i.conflict.is_none() && (!i.sensitive || p.sync_secrets))
                .count(),
            conflicts: p.items.values().filter(|i| i.conflict.is_some()).count(),
            error: db.error.clone(),
            last_sync: db.last_sync,
            sync_secrets: p.sync_secrets,
        }
    }
    pub fn recovery_code(&self) -> Result<String> {
        let db = self.db();
        ensure!(!db.profile.token.is_empty(), "Sign in first");
        Ok(format!(
            "TF1-{}",
            encoded(db.profile.master.context("Device approval required")?)
        ))
    }
    pub fn bearer(&self) -> Result<String> {
        let db = self.db();
        ensure!(!db.profile.token.is_empty(), "Sign in first");
        Ok(db.profile.token.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Group;
    #[test]
    fn upload_credentials_is_opt_in_and_paths_stay_local() -> Result<()> {
        let store = Store::ephemeral()?;
        let secret = Record::new(RecordData::Identity(Default::default()));
        let local = Record::new(RecordData::Identity(termferry_model::Identity {
            key_path: "local/key".into(),
            ..Default::default()
        }));
        store.put_many(&[secret, local])?;
        assert_eq!(store.status().pending, 0);
        store.set_sync_secrets(true)?;
        assert_eq!(store.status().pending, 1);
        store.set_sync_secrets(false)?;
        assert_eq!(store.status().pending, 0);
        Ok(())
    }
    #[test]
    fn local_commit_is_atomic_and_encrypted() -> Result<()> {
        let store = Store::ephemeral()?;
        let group = Record::new(RecordData::Group(Group {
            label: "marker_example".into(),
        }));
        let mut bad = group.clone();
        bad.id.clear();
        assert!(store.put_many(&[group.clone(), bad]).is_err());
        assert!(store.list()?.is_empty());
        store.put(&group)?;
        let bytes: Vec<u8> = store
            .db()
            .sqlite
            .query_row("SELECT data FROM profile", [], |r| r.get(0))?;
        assert!(!String::from_utf8_lossy(&bytes).contains("marker_example"));
        assert_eq!(store.status().pending, 1);
        store.delete(&group.id)?;
        assert!(store.list()?.is_empty());
        Ok(())
    }
}
