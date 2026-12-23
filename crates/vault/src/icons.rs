//! Automatic OS recognition is display metadata on an encrypted host record.
//! Keep the endpoint cache for quick connections and pre-sync profiles.
use super::*;
use termferry_model::{Host, OS_ICONS, os_cache_key};

type Cache = BTreeMap<String, String>;

fn valid(icon: &str) -> bool {
    icon.is_empty() || OS_ICONS.iter().any(|(slug, _)| *slug == icon)
}

fn host(record: &Option<Record>) -> Option<&Host> {
    match &record.as_ref()?.data {
        RecordData::Host(h) => Some(h),
        _ => None,
    }
}

pub(super) fn without_hint(mut record: Record) -> Record {
    if let RecordData::Host(h) = &mut record.data {
        h.detected_os = None;
    }
    record
}

pub(super) fn attach_cached(cache: &Cache, record: &mut Record) {
    if let RecordData::Host(h) = &mut record.data {
        h.detected_os = cache.get(&os_cache_key(h)).filter(|s| valid(s)).cloned();
    }
}

pub(super) fn cache_hint(cache: &mut Cache, record: &Option<Record>) {
    if let Some(h) = host(record)
        && let Some(icon) = h.detected_os.as_ref().filter(|s| valid(s))
    {
        cache.insert(os_cache_key(h), icon.clone());
    }
}

pub(super) fn base_if_dirty(item: &Item, remote: &Option<Record>) -> Option<Box<Host>> {
    if item.dirty {
        host(remote).cloned().map(Box::new)
    } else {
        None
    }
}

fn same_settings(a: &Host, b: &Host) -> bool {
    let mut normalized = a.clone();
    normalized.detected_os.clone_from(&b.detected_os);
    normalized == *b
}

impl Item {
    pub(super) fn remember_base(&mut self) {
        if !self.dirty && self.revision != 0 {
            self.host_base = host(&self.current).cloned().map(Box::new);
        }
    }

    // A detection racing with a rename must not create a second server.
    // A deletion wins over a cosmetic change. Two real edits still fork.
    pub(super) fn rebase_icon(&mut self, remote: &Option<Record>, rebuild: bool) -> bool {
        if self.local || self.conflict.is_some() || !self.dirty || rebuild {
            return false;
        }
        let Some(base) = self.host_base.as_deref() else {
            return false;
        };
        let local = host(&self.current);
        let peer = host(remote);
        if (remote.is_some() && peer.is_none()) || (self.current.is_some() && local.is_none()) {
            return false;
        }
        let local_hint_only = local.is_some_and(|h| same_settings(h, base));
        let peer_hint_only = peer.is_some_and(|h| same_settings(h, base));
        if !local_hint_only && !peer_hint_only {
            return false;
        }
        if local_hint_only {
            let hint = local.and_then(|h| h.detected_os.clone());
            self.current.clone_from(remote);
            if let Some(Record {
                data: RecordData::Host(h),
                ..
            }) = &mut self.current
                && os_cache_key(h) == os_cache_key(base)
                && h.detected_os == base.detected_os
            {
                h.detected_os = hint;
            }
        } else if let Some(Record {
            data: RecordData::Host(h),
            ..
        }) = &mut self.current
            && os_cache_key(h) == os_cache_key(base)
        {
            h.detected_os = peer.and_then(|p| p.detected_os.clone());
        }
        true
    }

    fn set_icon(&mut self, slug: &str) {
        self.remember_base();
        if let Some(Record {
            data: RecordData::Host(h),
            ..
        }) = &mut self.current
        {
            h.detected_os = Some(slug.to_owned());
            self.dirty = true;
        }
    }
}

pub(super) fn backfill(p: &mut Profile) {
    for item in p.items.values_mut() {
        if item.conflict.is_none()
            && let Some(h) = host(&item.current)
            && h.detected_os.is_none()
            && let Some(icon) = p.prefs.get(&os_cache_key(h))
            && !icon.is_empty()
            && valid(icon)
        {
            item.set_icon(icon);
        }
    }
}

impl Store {
    pub fn os_icon(&self, h: &Host) -> String {
        if !h.os_icon.is_empty() {
            return h.os_icon.clone();
        }
        self.db()
            .profile
            .prefs
            .get(&os_cache_key(h))
            .filter(|s| valid(s))
            .cloned()
            .unwrap_or_default()
    }

    pub fn remember_os(&self, h: &Host, slug: &str) -> Result<()> {
        ensure!(valid(slug) && !slug.is_empty(), "Invalid OS icon");
        self.update_os(&os_cache_key(h), slug)
    }

    pub fn reset_os(&self, key: &str) -> Result<()> {
        ensure!(key.starts_with("os:"), "Invalid OS cache key");
        self.update_os(key, "")
    }

    fn update_os(&self, key: &str, slug: &str) -> Result<()> {
        self.update(|p| {
            // A late detection must not overwrite a result already synced.
            if !slug.is_empty() && p.prefs.get(key).is_some_and(|s| !s.is_empty()) {
                return Ok(());
            }
            p.prefs.insert(key.into(), slug.into());
            for item in p.items.values_mut() {
                if item.conflict.is_none()
                    && let Some(h) = host(&item.current)
                    && os_cache_key(h) == key
                    && h.detected_os.as_deref() != Some(slug)
                {
                    item.set_icon(slug);
                }
            }
            Ok(())
        })?;
        self.0.wake.notify_one();
        Ok(())
    }
}
