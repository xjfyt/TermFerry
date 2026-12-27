use super::*;
use crate::cloud::Auth;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD as B64},
};
use std::{
    collections::BTreeSet,
    time::{SystemTime, UNIX_EPOCH},
};
use termferry_model::KnownHost;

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
    item.host_base = icons::base_if_dirty(item, remote);
}

fn eligible(item: &Item, secrets: bool) -> bool {
    item.dirty && !item.local && item.conflict.is_none() && (!item.sensitive || secrets)
}

fn is_pin(record: &Option<Record>) -> bool {
    pin(record).is_some()
}

fn pin(record: &Option<Record>) -> Option<&KnownHost> {
    match &record.as_ref()?.data {
        RecordData::KnownHost(k) => Some(k),
        _ => None,
    }
}

// A first assertion is staged until the entire pull window has arrived. A
// later page may revoke it or supply a competing key under a different ID.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum PinReview {
    Pending,
    Manual,
}

fn pending_pin(item: &Item) -> Option<&KnownHost> {
    let conflict = item.conflict.as_ref()?;
    if item.revision <= 0
        || item.current.is_some()
        || conflict.local.is_some()
        || item.dirty
        || item.local
        || item.flight.is_some()
    {
        return None;
    }
    pin(&conflict.remote)
}

fn legacy_pin(item: &Item) -> bool {
    item.pin_review.is_none() && pending_pin(item).is_some()
}

// Old versions stored a conflict even for first assertions. The conflict has
// no base revision, so replay its authenticated mutation before accepting it.
fn replay_from(p: &Profile) -> i64 {
    p.items
        .values()
        .filter(|i| legacy_pin(i))
        .map(|i| i.revision - 1)
        .min()
        .unwrap_or(p.cursor)
        .min(p.cursor)
}

#[derive(Default)]
struct PinGroup {
    fingerprints: BTreeSet<String>,
    candidates: Vec<String>,
    trusted: Vec<String>,
    blocked: bool,
}

fn import_pins(p: &mut Profile) {
    let mut groups = BTreeMap::<(String, u16), PinGroup>::new();
    let endpoint = |k: &KnownHost| (k.host.to_ascii_lowercase(), k.port);
    for (id, item) in &p.items {
        if let Some(k) = pin(&item.current) {
            let group = groups.entry(endpoint(k)).or_default();
            group.fingerprints.insert(k.fingerprint.clone());
            group.trusted.push(id.clone());
            group.blocked |= item.conflict.is_some()
                || item.flight.is_some()
                || item.local
                || (item.dirty && item.revision > 0);
        }
        if let Some(k) = item.conflict.as_ref().and_then(|c| pin(&c.remote)) {
            let group = groups.entry(endpoint(k)).or_default();
            group.fingerprints.insert(k.fingerprint.clone());
            if item.pin_review == Some(PinReview::Pending) && pending_pin(item).is_some() {
                group.candidates.push(id.clone());
                group.blocked |= k.host.trim().is_empty()
                    || k.port == 0
                    || k.fingerprint.len() != 50
                    || !k
                        .fingerprint
                        .strip_prefix("SHA256:")
                        .is_some_and(|encoded| {
                            STANDARD_NO_PAD
                                .decode(encoded)
                                .is_ok_and(|digest| digest.len() == 32)
                        });
            } else {
                group.blocked = true;
            }
        }
    }
    for group in groups.into_values().filter(|g| !g.candidates.is_empty()) {
        if group.blocked || group.fingerprints.len() != 1 {
            for id in group.candidates {
                p.items.get_mut(&id).unwrap().pin_review = Some(PinReview::Manual);
            }
            continue;
        }
        // Peers may independently have confirmed the same key using random
        // IDs. Keep the first committed ID everywhere, retain only a revision
        // for later echoes, and never send a duplicate or a synthetic delete.
        let ids = group.candidates.into_iter().chain(group.trusted);
        let first = ids
            .clone()
            .min_by_key(|id| {
                let revision = p.items[id].revision;
                (revision == 0, revision)
            })
            .unwrap();
        for id in ids {
            let item = p.items.get_mut(&id).unwrap();
            if id == first {
                if let Some(conflict) = item.conflict.take() {
                    item.current = conflict.remote;
                    item.pin_review = None;
                }
            } else if item.revision == 0 {
                p.items.remove(&id);
            } else {
                *item = Item {
                    revision: item.revision,
                    ..Default::default()
                };
            }
        }
    }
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
    icons::cache_hint(&mut p.prefs, &item.current);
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
    import_pins(p);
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
    let remote = m.read(&p.vault, key).context(SyncFailure::Records)?;
    let item = p.items.entry(id.clone()).or_default();
    if !rebuild && change.revision <= item.revision {
        if change.revision == item.revision && legacy_pin(item) {
            item.pin_review = Some(
                if m.base_revision == 0
                    && item.conflict.as_ref().is_some_and(|c| c.remote == remote)
                {
                    PinReview::Pending
                } else {
                    PinReview::Manual
                },
            );
        }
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
    if item.rebase_icon(&remote, rebuild) {
        acknowledge(item, change.revision, &remote);
        icons::cache_hint(&mut p.prefs, &item.current);
        return Ok(());
    }
    item.host_base = None;
    let fingerprint = is_pin(&remote) || is_pin(&item.current);
    let collision = remote != item.current
        && (item.dirty
            || item.local
            || item.conflict.is_some()
            || fingerprint
            || (rebuild && item.revision > 0));
    item.pin_review = if collision && is_pin(&remote) {
        Some(
            if m.base_revision == 0
                && item.revision == 0
                && item.current.is_none()
                && item.conflict.is_none()
                && !item.local
                && !item.dirty
                && item.flight.is_none()
            {
                PinReview::Pending
            } else {
                PinReview::Manual
            },
        )
    } else {
        None
    };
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
        icons::cache_hint(&mut p.prefs, &item.current);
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
                (replay_from(&db.profile), db.profile.epoch.clone())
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
            let needs_merge = self.db().profile.items.values().any(|i| {
                can_fork(i)
                    || (i.pin_review == Some(PinReview::Pending) && pending_pin(i).is_some())
            });
            if needs_merge {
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
        anyhow::bail!(SyncFailure::Concurrent)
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
            // A legacy replay starts before the durable cursor and could
            // otherwise mask a server rollback that normally returns GONE.
            if !rebuild && bound.is_none() && page.high_water < self.db().profile.cursor {
                rebuild = true;
                after = 0;
                continue;
            }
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
                        if ch.revision <= p.cursor
                            && !p
                                .items
                                .get(&ch.mutation.record_id)
                                .is_some_and(|i| i.revision == ch.revision && legacy_pin(i))
                        {
                            continue;
                        }
                        merge(p, ch, key, false)?;
                    }
                    p.cursor = p.cursor.max(page.next);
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
                    acknowledge(
                        item,
                        rev,
                        &m.read(&p.vault, key).context(SyncFailure::Records)?,
                    );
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
    fn encrypted_host_hints_follow_the_endpoint_without_forking_edits() -> Result<()> {
        use termferry_model::{Host, os_cache_key};
        let a = Store::ephemeral()?;
        let b = Store::ephemeral()?;
        let key = random();
        let mut h = Host {
            host: "node.example.org".into(),
            ..Default::default()
        };
        let record = |h: &Host| Record {
            id: "node".into(),
            data: RecordData::Host(h.clone()),
        };
        let send = |from: &Store, to: &Store, revision| -> Result<()> {
            let mutation = from.update(|p| {
                let item = p.items.get_mut("node").unwrap();
                assert!(item.dirty);
                let m = Mutation::prepare("node", item, &p.vault, &p.epoch, &key)?;
                item.flight = Some(m.clone());
                Ok(m)
            })?;
            let change = Change { mutation, revision };
            for store in [from, to] {
                store.update(|p| merge(p, &change, &key, false))?;
            }
            Ok(())
        };
        a.put(&record(&h))?;
        send(&a, &b, 1)?;
        // Detection and editing in parallel must not invalidate a draft.
        a.remember_os(&h, "debian")?;
        assert!(a.list()? == [record(&h)]);
        h.label = "renamed".into();
        b.put(&record(&h))?;
        send(&a, &b, 2)?;
        assert_eq!(b.os_icon(&h), "debian");
        assert_eq!(b.status().pending, 1);
        send(&b, &a, 3)?;
        assert!(a.list()? == [record(&h)]);
        assert!(b.list()? == [record(&h)]);
        b.reset_os(&os_cache_key(&h))?;
        send(&b, &a, 4)?;
        assert_eq!(a.os_icon(&h), "");
        // Reverse the order, and check manual overrides.
        a.remember_os(&h, "ubuntu")?;
        h.os_icon = "fedora".into();
        b.put(&record(&h))?;
        send(&b, &a, 5)?;
        assert_eq!(a.os_icon(&h), "fedora");
        send(&a, &b, 6)?;
        h.os_icon.clear();
        assert_eq!(b.os_icon(&h), "ubuntu");
        h.port = 2222;
        a.put(&record(&h))?;
        send(&a, &b, 7)?;
        assert_eq!(b.os_icon(&h), "");
        assert!(b.list()? == [record(&h)]);
        assert!(a.conflicts()?.is_empty() && b.conflicts()?.is_empty());
        Ok(())
    }

    #[test]
    fn old_cache_is_published_once_and_never_resurrects_a_deleted_host() -> Result<()> {
        use termferry_model::{Host, os_cache_key};
        let store = Store::ephemeral()?;
        let h = Host {
            host: "legacy.example.org".into(),
            ..Default::default()
        };
        let record = Record::new(RecordData::Host(h.clone()));
        store.put(&record)?;
        store.set_preference(&os_cache_key(&h), "alinux")?;
        store.update(|p| {
            let item = p.items.get_mut(&record.id).unwrap();
            item.revision = 1;
            item.dirty = false;
            icons::backfill(p);
            assert!(p.items[&record.id].dirty);
            let remote = p.items[&record.id].current.clone();
            acknowledge(p.items.get_mut(&record.id).unwrap(), 2, &remote);
            icons::backfill(p);
            assert!(!p.items[&record.id].dirty);
            Ok(())
        })?;
        store.reset_os(&os_cache_key(&h))?;
        store.update(|p| {
            let key = random();
            let deleted = Item {
                revision: 2,
                ..Default::default()
            };
            let mutation = Mutation::prepare(&record.id, &deleted, &p.vault, &p.epoch, &key)?;
            merge(
                p,
                &Change {
                    mutation,
                    revision: 3,
                },
                &key,
                false,
            )
        })?;
        assert!(store.list()?.is_empty());
        assert_eq!(store.status().pending, 0);
        Ok(())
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

    fn key_record(id: &str, host: &str, port: u16, marker: &str) -> Record {
        Record {
            id: id.into(),
            data: RecordData::KnownHost(KnownHost {
                host: host.into(),
                port,
                fingerprint: format!("SHA256:{}A", marker.repeat(42)),
            }),
        }
    }

    fn pin_change(record: &Record, base: i64, revision: i64, key: &Key) -> Result<Change> {
        let remote = Item {
            current: Some(record.clone()),
            revision: base,
            ..Default::default()
        };
        Ok(Change {
            mutation: Mutation::prepare(&record.id, &remote, "vault", "epoch", key)?,
            revision,
        })
    }

    #[test]
    fn imported_key_is_unique_and_cannot_be_replaced_or_deleted_silently() -> Result<()> {
        let key = random();
        let mut p = Profile::fresh();
        let first = key_record("pin", "test.invalid", 22, "A");
        let add = pin_change(&first, 0, 1, &key)?;
        assert!(merge(&mut p, &add, &key, false).is_err());
        p.vault = "vault".into();
        let same = key_record("copy", "TEST.invalid", 22, "A");
        put_record(&mut p, &same)?;
        merge(&mut p, &add, &key, false)?;
        assert!(p.items["pin"].current.is_none());
        migrate_conflicts(&mut p)?;
        assert_eq!(p.items.len(), 1);
        assert!(p.items["pin"].current.as_ref() == Some(&first));
        assert!(!p.items["pin"].dirty && p.items["pin"].conflict.is_none());
        merge(&mut p, &pin_change(&same, 0, 2, &key)?, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert_eq!(p.items.values().filter(|i| i.current.is_some()).count(), 1);
        assert!(p.items.values().all(|i| i.conflict.is_none() && !i.dirty));
        let other = key_record("pin", "test.invalid", 22, "B");
        merge(&mut p, &pin_change(&other, 1, 3, &key)?, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert!(p.items["pin"].current.as_ref() == Some(&first));
        assert!(p.items["pin"].conflict.as_ref().unwrap().remote.as_ref() == Some(&other));
        let delete = Change {
            mutation: Mutation::prepare(
                "pin",
                &Item {
                    revision: 3,
                    ..Default::default()
                },
                "vault",
                "epoch",
                &key,
            )?,
            revision: 4,
        };
        merge(&mut p, &delete, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert!(p.items["pin"].current.as_ref() == Some(&first));
        assert!(p.items["pin"].conflict.as_ref().unwrap().remote.is_none());
        Ok(())
    }

    #[test]
    fn competing_pins_block_the_endpoint_across_pages_and_restarts() -> Result<()> {
        let key = random();
        let mut p = Profile::fresh();
        p.vault = "vault".into();
        let first = key_record("a", "test.invalid", 22, "A");
        let other = key_record("b", "TEST.invalid", 22, "B");
        let separate = key_record("c", "test.invalid", 2222, "A");
        merge(&mut p, &pin_change(&first, 0, 1, &key)?, &key, false)?;
        let mut p: Profile = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        merge(&mut p, &pin_change(&other, 0, 2, &key)?, &key, false)?;
        merge(&mut p, &pin_change(&separate, 0, 3, &key)?, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert!(p.items["a"].current.is_none() && p.items["b"].current.is_none());
        assert!(p.items["a"].conflict.is_some() && p.items["b"].conflict.is_some());
        assert!(p.items["c"].current.as_ref() == Some(&separate));
        let replacement = key_record("d", "test.invalid", 2222, "B");
        merge(&mut p, &pin_change(&replacement, 0, 4, &key)?, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert!(p.items["c"].current.as_ref() == Some(&separate));
        assert!(p.items["d"].current.is_none() && p.items["d"].conflict.is_some());
        Ok(())
    }

    #[test]
    fn legacy_pin_review_requires_verified_creation_and_respects_rebuilds() -> Result<()> {
        let key = random();
        let mut p = Profile::fresh();
        p.vault = "vault".into();
        p.cursor = 10;
        let first = key_record("a", "test.invalid", 22, "A");
        let other = key_record("b", "other.invalid", 22, "B");
        let add = pin_change(&first, 0, 5, &key)?;
        let update = pin_change(&other, 2, 6, &key)?;
        for ch in [&add, &update] {
            merge(&mut p, ch, &key, false)?;
            p.items.get_mut(&ch.mutation.record_id).unwrap().pin_review = None;
        }
        let mut p: Profile = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert_eq!(replay_from(&p), 4);
        merge(&mut p, &add, &key, false)?;
        merge(&mut p, &update, &key, false)?;
        migrate_conflicts(&mut p)?;
        assert_eq!(replay_from(&p), 10);
        assert!(p.items["a"].current.as_ref() == Some(&first));
        assert!(p.items["b"].current.is_none() && p.items["b"].conflict.is_some());
        let changed = key_record("a", "test.invalid", 22, "B");
        rebuild_profile(
            &mut p,
            &[pin_change(&changed, 0, 1, &key)?],
            &key,
            "rollback",
            1,
        )?;
        migrate_conflicts(&mut p)?;
        assert!(p.items["a"].current.as_ref() == Some(&first));
        assert!(p.items["a"].conflict.is_some());
        Ok(())
    }

    #[test]
    fn invalid_fingerprints_require_confirmation() -> Result<()> {
        let store = Store::ephemeral()?;
        let key = random();
        let host = key_record("malformed", "node.example.org", 22, "!");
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
            )?;
            migrate_conflicts(p)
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
