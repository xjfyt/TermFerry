//! Local-first encrypted storage for a personal TermFerry profile.
mod cloud;
mod crypto;
mod device_key;
mod icons;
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

/// Counts for current, non-deleted local versions. A previous remote
/// revision is not evidence that the latest local edit reached the server.
#[derive(Default, Debug, PartialEq)]
pub struct SyncCounts {
    pub hosts: (usize, usize),
    pub groups: (usize, usize),
    pub identities: (usize, usize),
    pub excluded: usize,
    pub paused: usize,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Item {
    current: Option<Record>,
    revision: i64,
    dirty: bool,
    // Durable exact request for lost replies; edits continue in 'current'.
    flight: Option<sync::Mutation>,
    conflict: Option<Conflict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pin_review: Option<sync::PinReview>,
    // Only kept during a pending edit, to distinguish metadata-only changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_base: Option<Box<termferry_model::Host>>,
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
    #[serde(default)]
    delegated_key: Option<Key>,
    #[serde(default)]
    managed: bool,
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
        self.delegated_key.zeroize();
        self.token.zeroize();
    }
}

impl Profile {
    fn unlocked(&self) -> bool {
        self.master.is_some() || self.delegated_key.is_some()
    }
    fn records_key(&self) -> Option<Key> {
        self.master
            .as_ref()
            .map(|m| crypto::derive(m, b"records"))
            .or(self.delegated_key)
    }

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
            delegated_key: None,
            managed: false,
            vault: String::new(),
            epoch: String::new(),
            cursor: 0,
            sync_secrets: true,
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
    pub platform: String,
    pub arch: String,
    pub version: String,
    /// Server-reported activity, in Unix seconds. Older servers may omit it.
    pub last_active: Option<i64>,
    pub id: String,
    pub name: String,
    pub approved: bool,
    pub revoked: bool,
    pub pairing_code: String,
    public_key: String,
}

#[derive(Clone, Default)]
pub struct Status {
    pub managed: bool,
    pub delegated: bool,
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
        let keys = dirs::data_local_dir()
            .context("No local app data directory")?
            .join("TermFerry Device Keys");
        Self::init(conn, Some(&keys), device_key::legacy)
    }

    pub fn ephemeral() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None, device_key::legacy)
    }

    fn init(
        mut sqlite: Connection,
        keys: Option<&std::path::Path>,
        legacy: impl FnOnce(&str) -> Result<Zeroizing<Key>>,
    ) -> Result<Self> {
        let ephemeral = keys.is_none();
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
            let file = device_key::DeviceKey::open(
                keys.context("Missing device key directory")?,
                &handle,
            )?;
            let (key, migrate) = file.load(&handle, legacy)?;
            let clear = crypto::decrypt(&key, b"TermFerry profile v1", &bytes)?;
            let profile: Profile =
                serde_json::from_slice(&clear).context("Unsupported local vault format")?;
            // Never persist a legacy secret until a real snapshot authenticates
            // and parses. Leave the old entry and database untouched for rollback.
            if migrate {
                file.install(&key)?;
            }
            (key, version, profile)
        } else {
            let handle = format!("local-v1:{}", Uuid::new_v4());
            let key = Zeroizing::new(random());
            let profile = Profile::fresh();
            if let Some(keys) = keys {
                device_key::DeviceKey::open(keys, &handle)?.install(&key)?;
            }
            tx.execute(
                "INSERT INTO profile VALUES (1,?1,1,?2)",
                params![handle, snapshot(&key, &profile)?],
            )?;
            (key, 1, profile)
        };
        tx.commit()?;
        let mut profile = profile;
        icons::backfill(&mut profile);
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
            // A display hint must not invalidate a live SSH route or editor.
            .map(icons::without_hint)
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

    /// Compare and insert inside a single snapshot update. Concurrent first
    /// connections may approve the same key, never two different keys.
    pub fn trust_host(&self, key: termferry_model::KnownHost) -> Result<bool> {
        let trusted = self.update(|profile| {
            let mut known = false;
            for item in profile.items.values() {
                if let Some(Record {
                    data: RecordData::KnownHost(k),
                    ..
                }) = &item.current
                    && k.host.eq_ignore_ascii_case(&key.host)
                    && k.port == key.port
                {
                    if k.fingerprint != key.fingerprint {
                        return Ok(false);
                    }
                    known = true;
                }
            }
            if !known {
                put_record(profile, &Record::new(RecordData::KnownHost(key)))?;
            }
            Ok(true)
        })?;
        if trusted {
            self.0.wake.notify_one();
        }
        Ok(trusted)
    }

    pub fn put(&self, record: &Record) -> Result<()> {
        self.put_many(std::slice::from_ref(record))
    }
    pub fn put_many(&self, records: &[Record]) -> Result<()> {
        self.update(|profile| {
            for record in records {
                put_record(profile, record)?;
            }
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn delete(&self, id: &str) -> Result<()> {
        self.update(|p| {
            if let Some(item) = p.items.get_mut(id) {
                if item.current.is_none() {
                    return Ok(());
                }
                if item.local && item.revision == 0 && item.flight.is_none() {
                    p.items.remove(id);
                } else {
                    item.remember_base();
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
            item.pin_review = None;
            if !keep_local {
                item.current = conflict.remote;
                item.local = false;
                item.sensitive = item.current.as_ref().is_some_and(Record::sensitive);
            }
            item.host_base = None;
            icons::cache_hint(&mut p.prefs, &item.current);
            item.dirty = keep_local;
            item.flight = None;
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn sync_counts(&self) -> SyncCounts {
        let db = self.db();
        let mut counts = SyncCounts::default();
        for item in db.profile.items.values() {
            let Some(record) = &item.current else {
                continue;
            };
            let counter = match &record.data {
                RecordData::Host(_) => &mut counts.hosts,
                RecordData::Group(_) => &mut counts.groups,
                RecordData::Identity(_) => &mut counts.identities,
                _ => continue,
            };
            counter.1 += 1;
            if item.local {
                counts.excluded += 1;
            } else if item.revision > 0
                && !item.dirty
                && item.flight.is_none()
                && item.conflict.is_none()
            {
                counter.0 += 1;
            } else if item.sensitive && !db.profile.sync_secrets {
                counts.paused += 1;
            }
        }
        counts
    }

    pub fn status(&self) -> Status {
        let db = self.db();
        let p = &db.profile;
        Status {
            server: p.server.clone(),
            device_id: p.id.clone(),
            name: p.name.clone(),
            logged_in: !p.token.is_empty(),
            approved: p.unlocked() && !p.token.is_empty(),
            managed: p.managed,
            delegated: p.delegated_key.is_some(),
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

fn put_record(profile: &mut Profile, record: &Record) -> Result<()> {
    ensure!(
        !record.id.is_empty() && record.id.len() <= 128,
        "Invalid record ID"
    );
    let mut next = record.clone();
    icons::attach_cached(&profile.prefs, &mut next);
    let item = profile.items.entry(record.id.clone()).or_default();
    if let Some(current) = &item.current {
        if current == &next {
            return Ok(());
        }
        ensure!(
            std::mem::discriminant(&current.data) == std::mem::discriminant(&record.data),
            "Record type changed"
        );
    }
    item.remember_base();
    item.current = Some(next);
    item.sensitive = record.sensitive();
    item.local = record.local_only()
        || matches!(&record.data,RecordData::Identity(i) if !i.key_path.is_empty());
    item.dirty = !item.local;
    if let Some(c) = &mut item.conflict {
        c.local = item.current.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Group;
    #[test]
    fn simultaneous_trust_checks_only_pin_one_key() -> Result<()> {
        let vault = Store::ephemeral()?;
        let pin = |fp: &str| termferry_model::KnownHost {
            host: "demo.invalid".into(),
            port: 22,
            fingerprint: fp.into(),
        };
        let (first, second) = std::thread::scope(|s| {
            let first = s.spawn(|| vault.trust_host(pin("first")));
            let second = s.spawn(|| vault.trust_host(pin("second")));
            (first.join().unwrap(), second.join().unwrap())
        });
        let first = first?;
        assert_ne!(first, second?);
        assert!(vault.trust_host(pin(if first { "first" } else { "second" }))?);
        assert_eq!(vault.list()?.len(), 1);
        Ok(())
    }
    fn never_prompt(_: &str) -> Result<Zeroizing<Key>> {
        panic!("Unexpected access to system credential storage")
    }

    #[test]
    fn new_profile_reopens_without_credentials_and_never_resets_on_key_loss() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("vault.sqlite3");
        let keys = temp.path().join("keys");
        let open = || Store::init(Connection::open(&path)?, Some(&keys), never_prompt);
        let record = Record::new(RecordData::Identity(Default::default()));
        open()?.put(&record)?;
        for _ in 0..3 {
            assert!(open()?.list()?.contains(&record));
        }
        let key = std::fs::read_dir(&keys)?.next().unwrap()?.path();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(key.metadata()?.permissions().mode() & 0o777, 0o600);
            assert_eq!(keys.metadata()?.permissions().mode() & 0o777, 0o700);
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644))?;
            assert!(open().is_err());
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
        }
        let saved = std::fs::read(&key)?;
        std::fs::write(&key, [0; 32])?;
        assert!(open().is_err());
        std::fs::remove_file(&key)?;
        assert!(open().is_err());
        assert!(!key.exists());
        let backup = tempfile::NamedTempFile::new_in(&keys)?;
        std::fs::write(backup.path(), saved)?;
        backup.persist(&key)?;
        assert!(open()?.list()?.contains(&record));
        Ok(())
    }

    #[test]
    fn legacy_migration_authenticates_before_install_and_preserves_rollback() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("old.sqlite3");
        let keys = temp.path().join("keys");
        let handle = Uuid::new_v4().to_string();
        let original = random();
        let mut profile = Profile::fresh();
        let record = Record::new(RecordData::Identity(Default::default()));
        put_record(&mut profile, &record)?;
        let encrypted = snapshot(&original, &profile)?;
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch("CREATE TABLE profile(singleton INTEGER PRIMARY KEY,handle TEXT,version INTEGER,data BLOB);")?;
            conn.execute(
                "INSERT INTO profile VALUES(1,?1,42,?2)",
                params![handle, encrypted],
            )?;
        }
        assert!(
            Store::init(Connection::open(&path)?, Some(&keys), |_| anyhow::bail!(
                "denied"
            ))
            .is_err()
        );
        assert!(
            Store::init(Connection::open(&path)?, Some(&keys), |_| Ok(
                Zeroizing::new(random())
            ))
            .is_err()
        );
        assert_eq!(std::fs::read_dir(&keys)?.count(), 0);
        let migrated = Store::init(Connection::open(&path)?, Some(&keys), |h| {
            assert_eq!(h, handle);
            Ok(Zeroizing::new(original))
        })?;
        assert!(migrated.list()?.contains(&record));
        drop(migrated);
        let reopened = Store::init(Connection::open(&path)?, Some(&keys), never_prompt)?;
        assert!(reopened.list()?.contains(&record));
        let db = reopened.db();
        assert_eq!(db.version, 42);
        assert_eq!(
            db.sqlite
                .query_row("SELECT data FROM profile", [], |r| r.get::<_, Vec<u8>>(0))?,
            encrypted
        );
        let file = device_key::DeviceKey::open(&keys, &handle)?;
        assert!(file.install(&random()).is_err());
        assert!(file.load(&handle, never_prompt)?.0.as_ref() == original);
        assert!(device_key::DeviceKey::open(&keys, "../other").is_err());
        Ok(())
    }

    #[test]
    fn upload_credentials_can_be_paused_and_paths_stay_local() -> Result<()> {
        let store = Store::ephemeral()?;
        assert!(store.status().sync_secrets);
        store.set_sync_secrets(false)?;
        let secret = Record::new(RecordData::Identity(Default::default()));
        let local = Record::new(RecordData::Identity(termferry_model::Identity {
            key_path: "local/key".into(),
            ..Default::default()
        }));
        let id = secret.id.clone();
        store.put_many(&[secret, local])?;
        assert_eq!(
            store.sync_counts(),
            SyncCounts {
                identities: (0, 2),
                paused: 1,
                excluded: 1,
                ..Default::default()
            }
        );
        assert_eq!(store.status().pending, 0);
        store.set_sync_secrets(true)?;
        assert_eq!(store.status().pending, 1);
        assert_eq!(store.sync_counts().paused, 0);
        {
            let mut db = store.db();
            let item = db.profile.items.get_mut(&id).unwrap();
            item.revision = 4;
            assert!(item.dirty);
        }
        assert_eq!(store.sync_counts().identities, (0, 2));
        store.db().profile.items.get_mut(&id).unwrap().dirty = false;
        assert_eq!(store.sync_counts().identities, (1, 2));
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
