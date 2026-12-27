//! Desktop KnownHost records identify direct host:port pairs. A jump route
//! has its own device binding and must never inherit a direct host key.
use super::{Data, Device, Library, PREF, input};
use crate::sync::PinEdit;
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use termferry_model::KnownHost;
use termferry_vault::{Conflict, Store};

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(in crate::sync) struct Trust {
    pub account_pins: BTreeMap<String, String>,
    pub pin_conflicts: BTreeSet<String>,
    pub known_hosts: Vec<KnownRow>,
}

#[derive(Clone, Serialize)]
pub(in crate::sync) struct KnownRow {
    host: String,
    port: u16,
    fingerprint: String,
    conflict: bool,
}

fn valid_sha256(fp: &str) -> bool {
    fp.len() == 50
        && fp.strip_prefix("SHA256:").is_some_and(|s| {
            STANDARD_NO_PAD
                .decode(s)
                .is_ok_and(|digest| digest.len() == 32)
        })
}

pub(in crate::sync) fn pin_label(pin: &KnownHost) -> Option<String> {
    let host = input::normalized(&pin.host)?;
    (pin.port != 0 && valid_sha256(&pin.fingerprint))
        .then(|| format!("{} · {}", input::endpoint(&host, pin.port), pin.fingerprint))
}

impl Trust {
    pub(super) fn new(
        records: &BTreeMap<String, Data>,
        conflicts: &[Conflict],
        device: &Device,
    ) -> Self {
        let mut trust = Self::default();
        let mut rows = BTreeSet::new();
        let mut collect = |data: &Data, conflict: bool| {
            let Data::KnownHost(pin) = data else { return };
            let Some(host) = input::normalized(&pin.host) else {
                return;
            };
            if pin.port == 0 {
                return;
            }
            let endpoint = input::endpoint(&host, pin.port);
            if !valid_sha256(&pin.fingerprint) {
                trust.pin_conflicts.insert(endpoint);
                return;
            }
            rows.insert((host, pin.port, pin.fingerprint.clone()));
            let account = trust
                .account_pins
                .entry(endpoint.clone())
                .or_insert_with(|| pin.fingerprint.clone());
            if conflict
                || *account != pin.fingerprint
                || device
                    .pins
                    .get(&endpoint)
                    .is_some_and(|v| *v != pin.fingerprint)
            {
                trust.pin_conflicts.insert(endpoint);
            }
        };
        for data in records.values() {
            collect(data, false);
        }
        // A pending key may have no current record. A replacement can also
        // change its address, so block both endpoints until explicitly reviewed.
        for conflict in conflicts {
            for side in conflict.local.iter().chain(&conflict.remote) {
                collect(&side.data, true);
            }
        }
        trust
            .account_pins
            .retain(|endpoint, _| !trust.pin_conflicts.contains(endpoint));
        for (host, port, fingerprint) in rows {
            trust.known_hosts.push(KnownRow {
                conflict: trust.pin_conflicts.contains(&input::endpoint(&host, port)),
                host,
                port,
                fingerprint,
            });
        }
        trust
    }
}

impl Library {
    pub(super) fn trusted(&self, endpoint: &str, fingerprint: &str) -> bool {
        valid_sha256(fingerprint)
            && !self.trust.pin_conflicts.contains(endpoint)
            && self
                .trust
                .account_pins
                .get(endpoint)
                .or_else(|| self.device.pins.get(endpoint))
                .is_some_and(|saved| saved == fingerprint)
    }

    // Older mobile releases had independent direct pins. Retire only exact
    // duplicates, otherwise revoking the account key could reveal a stale
    // fallback. Never upload legacy pins or change a conflicting device pin.
    pub(super) fn retire_duplicate_pins(&mut self, store: &Store) -> Result<()> {
        let count = self.device.pins.len();
        self.device
            .pins
            .retain(|endpoint, fp| self.trust.account_pins.get(endpoint) != Some(fp));
        if count != self.device.pins.len() {
            store.set_preference(PREF, &serde_json::to_string(&self.device)?)?;
        }
        Ok(())
    }
}

pub(in crate::sync) fn edit_pin(store: &Store, pin: &PinEdit, forget: bool) -> Result<()> {
    ensure!(
        input::normalized(&pin.host).as_deref() == Some(pin.host.as_str())
            && pin.port > 0
            && valid_sha256(&pin.fingerprint),
        "Invalid host key"
    );
    let endpoint = input::endpoint(&pin.host, pin.port);
    let library = Library::load(store)?;
    ensure!(
        !library.trust.pin_conflicts.contains(&endpoint)
            && library
                .device
                .pins
                .get(&endpoint)
                .is_none_or(|fp| *fp == pin.fingerprint),
        "Resolve conflicting host keys first"
    );
    let current = library.trust.account_pins.get(&endpoint);
    if forget {
        ensure!(current == Some(&pin.fingerprint), "Host key changed");
        let mut ids = Vec::new();
        for (id, data) in &library.records {
            if let Data::KnownHost(k) = data
                && k.port == pin.port
                && k.fingerprint == pin.fingerprint
                && input::normalized(&k.host).as_ref() == Some(&pin.host)
            {
                ids.push(id.clone());
            }
        }
        ensure!(!ids.is_empty(), "Missing host key");
        store.apply_batch(&[], &ids, None)?;
    } else if let Some(current) = current {
        ensure!(*current == pin.fingerprint, "Host key changed");
    } else {
        ensure!(
            store.trust_host(KnownHost {
                host: pin.host.clone(),
                port: pin.port,
                fingerprint: pin.fingerprint.clone(),
            })?,
            "Host key changed"
        );
    }
    Ok(())
}
