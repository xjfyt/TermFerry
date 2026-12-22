use super::*;
use crate::cloud::Auth;
use anyhow::bail;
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
    let fingerprint = matches!(
        remote.as_ref().map(|r| &r.data),
        Some(RecordData::KnownHost(_))
    ) || matches!(
        item.current.as_ref().map(|r| &r.data),
        Some(RecordData::KnownHost(_))
    );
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
    pub fn start_background(&self) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let mut delay = 1;
            while let Some(inner) = weak.upgrade() {
                tokio::select! {
                    _=tokio::time::sleep(Duration::from_secs(delay))=>{},
                    _=inner.wake.notified()=>{},
                }
                if Arc::strong_count(&inner) == 1 {
                    break;
                }
                let store = Store(inner);
                if store.db().profile.token.is_empty() {
                    continue;
                }
                delay = if store.sync().await.is_ok() {
                    2
                } else {
                    (delay * 2).min(60)
                };
            }
        })
    }

    pub async fn sync(&self) -> Result<()> {
        let _guard = self.0.sync_gate.lock().await;
        let result = self.sync_inner().await;
        let mut db = self.db();
        let error = result.as_ref().err().map(|e| e.to_string());
        if error != db.error {
            self.0.changes.fetch_add(1, Ordering::Release);
        }
        db.error = error;
        if result.is_ok() && db.profile.master.is_some() {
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
        let (key, cursor, epoch) = {
            let db = self.db();
            auth.check(&db.profile)?;
            let Some(ref master) = db.profile.master else {
                return Ok(());
            };
            (
                Zeroizing::new(crypto::derive(master, b"records")),
                db.profile.cursor,
                db.profile.epoch.clone(),
            )
        };
        let base = format!("{}/v1/vaults/{}", auth.server, device.vault_id);
        self.pull(
            &auth,
            &base,
            &key,
            &device.epoch,
            cursor,
            device.epoch != epoch,
        )
        .await?;
        self.push(&auth, &base, &key).await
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
        let mut all = Vec::new();
        let mut bound = None;
        let mut snapshot_epoch = epoch.to_owned();
        if rebuild {
            after = 0;
        }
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

    async fn push(&self, auth: &Auth, base: &str, key: &Key) -> Result<()> {
        let ids: Vec<_> = {
            let db = self.db();
            db.profile
                .items
                .iter()
                .filter(|(_, i)| {
                    i.dirty
                        && !i.local
                        && i.conflict.is_none()
                        && (!i.sensitive || db.profile.sync_secrets)
                })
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
                if item.local
                    || !item.dirty
                    || item.conflict.is_some()
                    || (item.sensitive && !p.sync_secrets)
                {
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
            if response.status() == reqwest::StatusCode::CONFLICT {
                self.0.wake.notify_one();
                bail!("Remote edit detected. Refreshing conflicts.")
            }
            let rev = response
                .error_for_status()?
                .json::<Receipt>()
                .await?
                .revision;
            ensure!(rev > m.base_revision, "Invalid write receipt");
            self.update(|p| {
                auth.check(p)?;
                if let Some(item) = p.items.get_mut(&id) {
                    if item
                        .flight
                        .as_ref()
                        .is_some_and(|f| f.operation_id == m.operation_id)
                    {
                        acknowledge(item, rev, &m.read(&p.vault, key)?);
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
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
        assert_eq!(store.conflicts()?.len(), 1);
        store.resolve("x", false)?;
        assert_eq!(store.list()?[0].label(), "other");
        assert_eq!(store.status().pending, 0);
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
