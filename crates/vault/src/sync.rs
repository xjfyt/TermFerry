use super::*;
use crate::cloud::Auth;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use std::{
    collections::BTreeSet,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Mutation {
    operation_id: String,
    record_id: String,
    base_revision: i64,
    schema_version: i32,
    key_version: i32,
    ciphertext: String,
    deleted: bool,
    epoch: String,
}

#[derive(Deserialize)]
struct Change {
    #[serde(flatten)]
    mutation: Mutation,
    revision: i64,
}

#[derive(Deserialize)]
struct Page {
    epoch: String,
    changes: Vec<Change>,
    next: i64,
    high_water: i64,
    has_more: bool,
}
#[derive(Deserialize)]
struct Receipt {
    revision: i64,
}

impl Mutation {
    fn aad(&self, vault: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "TermFerry record",
            vault,
            &self.record_id,
            &self.operation_id,
            self.base_revision,
            self.schema_version,
            self.key_version,
            self.deleted,
        ))?)
    }

    fn prepare(id: &str, item: &Item, vault: &str, epoch: &str, key: &Key) -> Result<Self> {
        let mut m = Mutation {
            record_id: id.to_owned(),
            operation_id: Uuid::new_v4().to_string(),
            base_revision: item.revision,
            schema_version: 1,
            key_version: 1,
            deleted: item.current.is_none(),
            ciphertext: String::new(),
            epoch: epoch.to_owned(),
        };
        let clear = Zeroizing::new(serde_json::to_vec(&item.current)?);
        m.ciphertext = encoded(crypto::encrypt(key, &m.aad(vault)?, &clear)?);
        Ok(m)
    }

    fn read(&self, vault: &str, key: &Key) -> Result<Option<Record>> {
        ensure!(
            self.schema_version == 1 && self.key_version == 1,
            "Unsupported record or key version"
        );
        let bytes = B64.decode(&self.ciphertext)?;
        let clear = crypto::decrypt(key, &self.aad(vault)?, &bytes)?;
        let record: Option<Record> = serde_json::from_slice(&clear)
            .map_err(|_| anyhow::anyhow!("Unsupported record data"))?;
        ensure!(
            record.is_none() == self.deleted,
            "Deletion metadata mismatch"
        );
        if let Some(r) = &record {
            ensure!(
                r.id == self.record_id && !r.local_only(),
                "Invalid remote record"
            );
            ensure!(
                !matches!(&r.data,RecordData::Identity(i) if !i.key_path.is_empty()),
                "Local key path cannot be merged from another computer"
            );
        }
        Ok(record)
    }
}

// Resolve own lost receipts first. Local edits made while a request was in
// flight must remain pending even after acknowledging that older request.
fn acknowledge(item: &mut Item, revision: i64, remote: &Option<Record>) {
    item.revision = revision;
    item.flight = None;
    item.dirty = !item.local && item.current != *remote;
}

fn eligible(item: &Item, secrets: bool) -> bool {
    item.dirty && !item.local && item.conflict.is_none() && (!item.sensitive || secrets)
}

fn is_pin(record: &Option<Record>) -> bool {
    matches!(
        record.as_ref().map(|r| &r.data),
        Some(RecordData::KnownHost(_))
    )
}

fn can_fork(item: &Item) -> bool {
    // A clean conflict is a deliberate snapshot-restore decision. Neither
    // trust decisions nor per-machine credentials can be turned into copies.
    item.dirty
        && !item.local
        && item.revision > 0
        && !is_pin(&item.current)
        && item.conflict.as_ref().is_some_and(|c| !is_pin(&c.remote))
}

// Keep the committed ID authoritative. When two versions diverged, preserve
// the edit not represented by that ID as a *new* record. Only the new copy
// enters the outbox, so peers never recursively overwrite each other's edits.
fn fork_conflict(p: &mut Profile, id: &str) -> Result<()> {
    let item = p.items.get_mut(id).context("Missing conflict")?;
    if !can_fork(item) {
        return Ok(());
    }
    let conflict = item.conflict.take().context("Missing conflict")?;
    let local = item.current.take();
    item.current = conflict.remote;
    item.sensitive = item.current.as_ref().is_some_and(Record::sensitive);
    item.flight = None;
    item.dirty = false;
    if local == item.current {
        return Ok(());
    }
    if let Some(mut copy) = local {
        copy.id = Uuid::new_v4().to_string();
        let label = format!("{} · ⧉ {}", copy.label(), &copy.id[..8]);
        match &mut copy.data {
            RecordData::Host(h) => h.label = label,
            RecordData::Identity(i) => i.label = label,
            RecordData::Group(g) => g.label = label,
            RecordData::Forward(f) => f.label = label,
            RecordData::Snippet(s) => s.label = label,
            _ => anyhow::bail!("Cannot automatically copy a local-only record"),
        }
        ensure!(!p.items.contains_key(&copy.id), "Duplicate conflict ID");
        put_record(p, &copy)?;
    }
    Ok(())
}

fn migrate_conflicts(p: &mut Profile) -> Result<()> {
    let ids: Vec<_> = p
        .items
        .iter()
        .filter(|(_, item)| can_fork(item))
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        fork_conflict(p, &id)?;
    }
    Ok(())
}

fn merge(p: &mut Profile, change: &Change, key: &Key, rebuild: bool) -> Result<()> {
    let m = &change.mutation;
    let id = &m.record_id;
    let remote = m.read(&p.vault, key)?;
    let item = p.items.entry(id.clone()).or_default();
    if !rebuild && change.revision <= item.revision {
        return Ok(());
    }
    if item
        .flight
        .as_ref()
        .is_some_and(|f| f.operation_id == m.operation_id)
    {
        acknowledge(item, change.revision, &remote);
        return Ok(());
    }
    let fingerprint = is_pin(&remote) || is_pin(&item.current);
    let collision = remote != item.current
        && (item.dirty
            || item.local
            || item.conflict.is_some()
            || fingerprint
            || (rebuild && item.revision > 0));
    item.revision = change.revision;
    item.flight = None;
    if collision {
        item.conflict = Some(Conflict {
            id: id.clone(),
            local: item.current.clone(),
            remote,
        });
        if rebuild {
            // Preserve the manual decision across restarts. Choosing local
            // explicitly in Store::resolve places it back into the outbox.
            item.dirty = false;
        } else {
            fork_conflict(p, id)?;
        }
    } else {
        item.conflict = None;
        item.sensitive = remote.as_ref().is_some_and(Record::sensitive);
        item.current = remote;
        item.dirty = false;
    }
    Ok(())
}

fn rebuild_profile(
    p: &mut Profile,
    changes: &[Change],
    key: &Key,
    epoch: &str,
    cursor: i64,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for ch in changes {
        ensure!(
            seen.insert(ch.mutation.record_id.as_str()),
            "Duplicate record in snapshot"
        );
        merge(p, ch, key, true)?;
    }
    for (id, item) in &mut p.items {
        if seen.contains(id.as_str()) {
            continue;
        }
        item.flight = None;
        if item.revision != 0 && item.current.is_some() {
            item.dirty = false;
            item.conflict = Some(Conflict {
                id: id.clone(),
                local: item.current.clone(),
                remote: None,
            });
        }
        item.revision = 0;
    }
    p.epoch = epoch.into();
    p.cursor = cursor;
    Ok(())
}

impl Store {
    // Only forward the visual subset, never shell commands, local paths or
    // other device preferences. A fresh default device must not reset the web.
    async fn publish_appearance(&self, auth: &Auth) -> Result<()> {
        use termferry_model::{TerminalAppearance, WebAppearance, os_cache_key};
        let (patch, style, icons) = {
            let db = self.db();
            let p = &db.profile;
            auth.check(p)?;
            let mut patch = WebAppearance::default();
            let mut terminal = TerminalAppearance::default();
            for (id, item) in &p.items {
                match item.current.as_ref().map(|r| &r.data) {
                    Some(RecordData::Preferences(pref)) => terminal = pref.into(),
                    Some(RecordData::Host(h)) if h.os_icon.is_empty() && item.revision > 0 => {
                        if let Some(slug) = p.prefs.get(&os_cache_key(h)).filter(|v| !v.is_empty())
                        {
                            patch.icons.insert(id.clone(), slug.clone());
                        }
                    }
                    _ => {}
                }
            }
            let style = serde_json::to_string(&terminal)?;
            if p.prefs
                .get("web.style")
                .map_or(terminal != TerminalAppearance::default(), |s| s != &style)
            {
                patch.terminal = Some(terminal);
            }
            use sha2::Digest;
            let icons = hex::encode(sha2::Sha256::digest(serde_json::to_vec(&patch.icons)?));
            if p.prefs.get("web.icons") == Some(&icons) {
                patch.icons.clear();
            }
            if patch.terminal.is_none() && patch.icons.is_empty() {
                return Ok(());
            }
            (patch, style, icons)
        };
        self.0
            .http
            .post(format!("{}/v1/web-appearance", auth.server))
            .bearer_auth(&auth.token)
            .json(&patch)
            .send()
            .await?
            .error_for_status()?;
        self.update(|p| {
            auth.check(p)?;
            p.prefs.insert("web.style".into(), style);
            p.prefs.insert("web.icons".into(), icons);
            Ok(())
        })
    }

    pub fn start_background(&self) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            use tokio::time::{Instant, sleep, sleep_until};
            let mut delay = 1;
            let mut deadline = Instant::now() + Duration::from_secs(delay);
            while let Some(inner) = weak.upgrade() {
                // A fixed deadline prevents repeated local-only edits from
                // starving the periodic pull. Respect backoff during outages.
                tokio::select! {
                    _=sleep_until(deadline)=>{},
                    _=inner.wake.notified(), if delay<=2=>{
                        sleep(Duration::from_millis(150)).await;
                        let db=inner.database.lock().unwrap_or_else(|e|e.into_inner());
                        if Instant::now()<deadline && db.last_sync!=0 && db.profile.unlocked()
                            && !db.profile.items.values().any(|i|eligible(i,db.profile.sync_secrets)) {
                            continue;
                        }
                    },
                }
                if Arc::strong_count(&inner) == 1 {
                    break;
                }
                let store = Store(inner);
                delay = delay.max(2);
                deadline = Instant::now() + Duration::from_secs(2);
                if store.db().profile.token.is_empty() {
                    delay = 2;
                    continue;
                }
                // Do not queue another sync behind a manual sync or login.
                let Ok(_guard) = store.0.sync_gate.try_lock() else {
                    continue;
                };
                delay = if store.sync_locked().await.is_ok() {
                    2
                } else {
                    (delay * 2).min(60)
                };
                deadline = Instant::now() + Duration::from_secs(delay);
            }
        })
    }

    pub async fn sync(&self) -> Result<()> {
        let _guard = self.0.sync_gate.lock().await;
        self.sync_locked().await
    }

    pub(crate) async fn sync_locked(&self) -> Result<()> {
        let result = self.sync_inner().await;
        let mut db = self.db();
        let error = result.as_ref().err().map(|e| e.to_string());
        if error != db.error {
            self.0.changes.fetch_add(1, Ordering::Release);
        }
        db.error = error;
        if result.is_ok() && db.profile.unlocked() {
            db.last_sync = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
        }
        result
    }

    async fn sync_inner(&self) -> Result<()> {
        let auth = self.session()?;
        let device = self.refresh(&auth).await?;
        let key = {
            let db = self.db();
            auth.check(&db.profile)?;
            let Some(records_key) = db.profile.records_key() else {
                return Ok(());
            };
            Zeroizing::new(records_key)
        };
        let base = format!("{}/v1/vaults/{}", auth.server, device.vault_id);
        // A peer can commit between our pull and push. Reconcile and retry
        // once in this cycle, then let bounded backoff handle sustained races.
        for _ in 0..2 {
            let (cursor, epoch) = {
                let db = self.db();
                auth.check(&db.profile)?;
                (db.profile.cursor, db.profile.epoch.clone())
            };
            self.pull(
                &auth,
                &base,
                &key,
                &device.epoch,
                cursor,
                epoch != device.epoch,
            )
            .await?;
            let legacy = self.db().profile.items.values().any(can_fork);
            if legacy {
                self.update(|p| {
                    auth.check(p)?;
                    migrate_conflicts(p)
                })?;
            }
            if self.push(&auth, &base, &key).await? {
                if device.web_appearance && self.status().managed {
                    // A cosmetic update must not hold up the record outbox.
                    let _ = self.publish_appearance(&auth).await;
                }
                return Ok(());
            }
        }
        anyhow::bail!("Concurrent changes. Sync will retry.")
    }

    async fn pull(
        &self,
        auth: &Auth,
        base: &str,
        key: &Key,
        epoch: &str,
        mut after: i64,
        mut rebuild: bool,
    ) -> Result<()> {
        if rebuild {
            after = 0;
        }
        let mut all = Vec::new();
        let mut bound = None;
        let mut snapshot_epoch = epoch.to_owned();
        loop {
            let endpoint = if rebuild { "snapshot" } else { "changes" };
            let mut req = self
                .0
                .http
                .get(format!("{base}/{endpoint}"))
                .bearer_auth(&auth.token)
                .query(&[("after", after)]);
            if !rebuild {
                req = req.query(&[("epoch", epoch)]);
            }
            if let Some(high) = bound {
                req = req.query(&[("until", high)]);
            }
            let response = req.send().await.context("Sync pull failed")?;
            if response.status() == reqwest::StatusCode::GONE && !rebuild {
                rebuild = true;
                bound = None;
                after = 0;
                continue;
            }
            let page: Page = response.error_for_status()?.json().await?;
            if rebuild && bound.is_none() {
                snapshot_epoch = page.epoch.clone();
            }
            ensure!(
                page.epoch == snapshot_epoch
                    && page.next >= after
                    && page.next <= page.high_water
                    && (!page.has_more || page.next > after),
                "Invalid sync cursor"
            );
            ensure!(
                bound.is_none_or(|high| high == page.high_water),
                "Sync window changed"
            );
            ensure!(
                page.has_more || page.next == page.high_water,
                "Incomplete sync window"
            );
            let mut previous = after;
            for ch in &page.changes {
                ensure!(
                    ch.revision > previous && ch.revision <= page.next,
                    "Invalid revision order"
                );
                previous = ch.revision;
            }
            bound = Some(page.high_water);
            if rebuild {
                all.extend(page.changes);
                if !page.has_more {
                    self.update(|p| {
                        auth.check(p)?;
                        rebuild_profile(p, &all, key, &snapshot_epoch, page.next)
                    })?;
                }
            } else if !page.changes.is_empty() || page.next != after {
                self.update(|p| {
                    auth.check(p)?;
                    for ch in &page.changes {
                        merge(p, ch, key, false)?;
                    }
                    p.cursor = page.next;
                    Ok(())
                })?;
            }
            if !page.has_more {
                break;
            }
            after = page.next;
        }
        Ok(())
    }

    async fn push(&self, auth: &Auth, base: &str, key: &Key) -> Result<bool> {
        let ids: Vec<_> = {
            let db = self.db();
            db.profile
                .items
                .iter()
                .filter(|(_, i)| eligible(i, db.profile.sync_secrets))
                .map(|(id, _)| id.clone())
                .take(64)
                .collect()
        };
        for id in ids {
            let pending = self.update(|p| {
                auth.check(p)?;
                let Some(item) = p.items.get_mut(&id) else {
                    return Ok(None);
                };
                if !eligible(item, p.sync_secrets) {
                    return Ok(None);
                }
                if item.flight.is_none() {
                    item.flight = Some(Mutation::prepare(&id, item, &p.vault, &p.epoch, key)?);
                }
                Ok(item.flight.clone())
            })?;
            let Some(m) = pending else { continue };
            let response = self
                .0
                .http
                .post(format!("{base}/changes"))
                .bearer_auth(&auth.token)
                .json(&m)
                .send()
                .await?;
            if matches!(
                response.status(),
                reqwest::StatusCode::CONFLICT | reqwest::StatusCode::GONE
            ) {
                return Ok(false);
            }
            let rev = response
                .error_for_status()?
                .json::<Receipt>()
                .await?
                .revision;
            ensure!(rev > m.base_revision, "Invalid write receipt");
            self.update(|p| {
                auth.check(p)?;
                if let Some(item) = p.items.get_mut(&id)
                    && item
                        .flight
                        .as_ref()
                        .is_some_and(|f| f.operation_id == m.operation_id)
                {
                    acknowledge(item, rev, &m.read(&p.vault, key)?);
                    // Only skip our echo if there is no gap for another
                    // computer's intervening revision.
                    if p.cursor.checked_add(1) == Some(rev) {
                        p.cursor = rev;
                    }
                }
                Ok(())
            })?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Group;
    fn group(id: &str, label: &str) -> Record {
        Record {
            id: id.into(),
            data: RecordData::Group(Group {
                label: label.into(),
            }),
        }
    }
    #[test]
    fn lost_ack_preserves_later_edit_and_conflict() -> Result<()> {
        let store = Store::ephemeral()?;
        let key = random();
        store.put(&group("x", "first"))?;
        let req = store.update(|p| {
            let item = p.items.get_mut("x").unwrap();
            let m = Mutation::prepare("x", item, &p.vault, &p.epoch, &key)?;
            item.flight = Some(m.clone());
            Ok(m)
        })?;
        store.put(&group("x", "later"))?;
        store.update(|p| {
            merge(
                p,
                &Change {
                    mutation: req,
                    revision: 1,
                },
                &key,
                false,
            )
        })?;
        assert_eq!(store.status().pending, 1);
        assert_eq!(store.list()?[0].label(), "later");
        let remote = Item {
            current: Some(group("x", "other")),
            revision: 1,
            ..Default::default()
        };
        let other = Mutation::prepare("x", &remote, "", "", &key)?;
        store.update(|p| {
            merge(
                p,
                &Change {
                    mutation: other,
                    revision: 2,
                },
                &key,
                false,
            )
        })?;
        assert!(store.conflicts()?.is_empty());
        let records = store.list()?;
        assert_eq!(records.len(), 2);
        assert!(records.contains(&group("x", "other")));
        assert!(
            records
                .iter()
                .any(|r| r.id != "x" && r.label().starts_with("later · ⧉ "))
        );
        assert_eq!(store.status().pending, 1);
        Ok(())
    }
    #[test]
    fn existing_conflicts_are_migrated_only_once() -> Result<()> {
        let mut p = Profile::fresh();
        let local = group("id", "unsent");
        let remote = group("id", "committed");
        p.items.insert(
            "id".into(),
            Item {
                revision: 2,
                dirty: true,
                current: Some(local.clone()),
                conflict: Some(Conflict {
                    id: "id".into(),
                    local: Some(local),
                    remote: Some(remote.clone()),
                }),
                ..Default::default()
            },
        );
        migrate_conflicts(&mut p)?;
        migrate_conflicts(&mut p)?;
        assert_eq!(p.items.len(), 2);
        assert!(p.items["id"].current.as_ref() == Some(&remote));
        assert!(p.items["id"].conflict.is_none());
        assert_eq!(p.items.values().filter(|i| i.dirty).count(), 1);
        Ok(())
    }

    #[test]
    fn remote_delete_preserves_dirty_edit_without_reviving_the_id() -> Result<()> {
        let mut p = Profile::fresh();
        let key = random();
        put_record(&mut p, &group("id", "edited"))?;
        let m = Mutation::prepare("id", &Item::default(), "", "", &key)?;
        let change = Change {
            mutation: m,
            revision: 19,
        };
        merge(&mut p, &change, &key, false)?;
        merge(&mut p, &change, &key, false)?;
        assert!(p.items["id"].current.is_none());
        assert!(!p.items["id"].dirty);
        assert_eq!(p.items.len(), 2);
        assert!(p.items.values().any(|i| {
            i.dirty
                && i.current
                    .as_ref()
                    .is_some_and(|r| r.label().starts_with("edited · ⧉ "))
        }));
        Ok(())
    }

    #[test]
    fn simultaneous_pin_change_remains_manual() -> Result<()> {
        let mut p = Profile::fresh();
        let key = random();
        let pin = |fingerprint: &str| Record {
            id: "pin".into(),
            data: RecordData::KnownHost(termferry_model::KnownHost {
                host: "test.invalid".into(),
                port: 22,
                fingerprint: fingerprint.into(),
            }),
        };
        let local = pin("local");
        put_record(&mut p, &local)?;
        let other = Item {
            current: Some(pin("remote")),
            ..Default::default()
        };
        let m = Mutation::prepare("pin", &other, "", "", &key)?;
        merge(
            &mut p,
            &Change {
                mutation: m,
                revision: 2,
            },
            &key,
            false,
        )?;
        migrate_conflicts(&mut p)?;
        assert_eq!(p.items.len(), 1);
        assert!(p.items["pin"].current.as_ref() == Some(&local));
        assert!(p.items["pin"].conflict.is_some());
        Ok(())
    }

    #[test]
    fn rollback_requires_a_choice_and_preserves_pending_edits() -> Result<()> {
        let mut profile = Profile::fresh();
        let key = random();
        profile.items.insert(
            "missing".into(),
            Item {
                current: Some(group("missing", "keep")),
                revision: 20,
                ..Default::default()
            },
        );
        profile.items.insert(
            "edited".into(),
            Item {
                current: Some(group("edited", "pending")),
                revision: 19,
                dirty: true,
                ..Default::default()
            },
        );
        profile.items.insert(
            "new".into(),
            Item {
                current: Some(group("new", "unsent")),
                dirty: true,
                ..Default::default()
            },
        );
        let old = Item {
            current: Some(group("edited", "old")),
            ..Default::default()
        };
        let m = Mutation::prepare("edited", &old, "", "before", &key)?;
        rebuild_profile(
            &mut profile,
            &[Change {
                mutation: m,
                revision: 1,
            }],
            &key,
            "restored",
            1,
        )?;
        assert_eq!(profile.epoch, "restored");
        assert_eq!(profile.cursor, 1);
        assert!(
            profile.items["missing"]
                .conflict
                .as_ref()
                .unwrap()
                .remote
                .is_none()
        );
        let c = profile.items["edited"].conflict.as_ref().unwrap();
        assert_eq!(c.local.as_ref().unwrap().label(), "pending");
        assert_eq!(c.remote.as_ref().unwrap().label(), "old");
        assert!(profile.items["new"].dirty);
        assert!(profile.items["new"].conflict.is_none());
        Ok(())
    }

    #[test]
    fn fingerprints_require_confirmation() -> Result<()> {
        let store = Store::ephemeral()?;
        let key = random();
        let host = Record::new(RecordData::KnownHost(Default::default()));
        let remote = Item {
            current: Some(host.clone()),
            ..Default::default()
        };
        let m = Mutation::prepare(&host.id, &remote, "", "", &key)?;
        store.update(|p| {
            merge(
                p,
                &Change {
                    mutation: m,
                    revision: 1,
                },
                &key,
                false,
            )
        })?;
        assert!(store.list()?.is_empty());
        assert_eq!(store.conflicts()?.len(), 1);
        store.resolve(&host.id, false)?;
        assert!(store.list()? == vec![host]);
        Ok(())
    }

    #[test]
    fn failed_decryption_keeps_cursor() -> Result<()> {
        let store = Store::ephemeral()?;
        let key = random();
        let mut req = Mutation::prepare("x", &Item::default(), "", "", &key)?;
        req.deleted = false;
        assert!(
            store
                .update(|p| {
                    p.cursor = 9;
                    merge(
                        p,
                        &Change {
                            mutation: req,
                            revision: 9,
                        },
                        &key,
                        false,
                    )
                })
                .is_err()
        );
        assert_eq!(store.db().profile.cursor, 0);
        Ok(())
    }
}
