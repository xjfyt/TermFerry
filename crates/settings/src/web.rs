//! Manual grants send a redacted target. Managed access changes send only the host ID.
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::{Result, ensure};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use termferry_model::{Record, RecordData};
use termferry_vault::Store;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Target {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub group: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub identity: String,
    // These are server observations, never part of the manual publication body.
    #[serde(default, skip_serializing)]
    pub managed: Option<bool>,
    #[serde(default, skip_serializing)]
    pub available: Option<bool>,
}

impl Target {
    pub fn address(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.username.is_empty() {
            format!("{}:{}", host, self.port)
        } else {
            format!("{}@{}:{}", self.username, host, self.port)
        }
    }

    pub fn includes(&self, query: &str) -> bool {
        if query.trim().is_empty() {
            return true;
        }
        let fields = format!("{} {} {}", self.label, self.group, self.address()).to_lowercase();
        query
            .split_whitespace()
            .all(|token| fields.contains(&token.to_lowercase()))
    }

    pub fn eligible(&self) -> bool {
        self.fingerprint.starts_with("SHA256:")
            && !self.username.is_empty()
            && !self.host.is_empty()
            && self.port != 0
            && valid_alias(&self.id)
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.id == other.id
            && self.username == other.username
            && self.port == other.port
            && self.fingerprint == other.fingerprint
            && self.host == other.host
    }
}

pub(super) fn valid_alias(value: &str) -> bool {
    (1..=80).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub(super) fn candidates(records: &[Record]) -> Vec<Target> {
    local_hosts(records, false)
}

fn local_hosts(records: &[Record], include_jump: bool) -> Vec<Target> {
    let mut pins = HashMap::new();
    let mut groups = HashMap::new();
    let mut usernames = HashMap::new();
    for r in records {
        match &r.data {
            RecordData::KnownHost(k) => {
                // Ambiguous keys must be resolved by the user before publication.
                let key = (k.host.to_ascii_lowercase(), k.port);
                pins.entry(key)
                    .and_modify(|p| {
                        if *p != Some(k.fingerprint.as_str()) {
                            *p = None;
                        }
                    })
                    .or_insert(Some(k.fingerprint.as_str()));
            }
            RecordData::Group(g) => {
                groups.insert(r.id.as_str(), g.label.as_str());
            }
            RecordData::Identity(i) => {
                usernames.insert(r.id.as_str(), i.username.trim());
            }
            _ => {}
        }
    }
    let mut targets = Vec::new();
    for r in records {
        let RecordData::Host(h) = &r.data else {
            continue;
        };
        // A direct gateway must never silently bypass a desktop jump route.
        if !include_jump && h.jump_id.is_some() {
            continue;
        }
        let fingerprint = pins
            .get(&(h.host.to_ascii_lowercase(), h.port))
            .copied()
            .flatten()
            .unwrap_or_default()
            .to_owned();
        let group = h
            .group_id
            .as_deref()
            .and_then(|id| groups.get(id))
            .copied()
            .unwrap_or_default()
            .to_owned();
        let username = if h.username.trim().is_empty() {
            h.identity_id
                .as_deref()
                .and_then(|id| usernames.get(id))
                .copied()
                .unwrap_or_default()
                .to_owned()
        } else {
            h.username.trim().to_owned()
        };
        targets.push(Target {
            id: r.id.clone(),
            label: h.display_name().to_owned(),
            group,
            host: h.host.clone(),
            port: h.port,
            username,
            fingerprint,
            identity: String::new(),
            managed: None,
            available: None,
        });
    }
    targets.sort_by(|a, b| a.label.cmp(&b.label));
    targets
}

pub(super) enum Listing {
    Manual(Vec<Target>),
    Managed(Vec<ManagedHost>),
}

pub(super) struct ManagedHost {
    pub target: Target,
    pub enabled: bool,
    pub via_jump: bool,
}

// The two server lists determine membership. A local edit or a brand-new host
// is not evidence that the server can already connect to it.
fn managed_hosts(
    records: &[Record],
    enabled: Vec<Target>,
    disabled: Vec<String>,
) -> Vec<ManagedHost> {
    let disabled: HashSet<_> = disabled.into_iter().collect();
    let jumps: HashSet<_> = records
        .iter()
        .filter_map(|r| match &r.data {
            RecordData::Host(h) if h.jump_id.is_some() => Some(r.id.as_str()),
            _ => None,
        })
        .collect();
    let mut hosts: HashMap<_, _> = enabled.into_iter().map(|t| (t.id.clone(), t)).collect();
    if !disabled.is_empty() {
        for t in local_hosts(records, true) {
            if disabled.contains(&t.id) {
                hosts.entry(t.id.clone()).or_insert(t);
            }
        }
    }
    let mut rows: Vec<_> = hosts
        .into_values()
        .map(|target| ManagedHost {
            enabled: !disabled.contains(&target.id),
            via_jump: jumps.contains(target.id.as_str()),
            target,
        })
        .collect();
    rows.sort_by(|a, b| {
        a.target
            .label
            .cmp(&b.target.label)
            .then(a.target.id.cmp(&b.target.id))
    });
    rows
}

pub(super) enum Request {
    List,
    Publish(Target),
    Withdraw(String),
    Managed { id: String, enable: bool },
}

fn target_url(mut endpoint: Url, id: &str, enable: bool) -> Result<Url> {
    ensure!(valid_alias(id), "Invalid ID");
    {
        let mut path = endpoint
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid URL"))?;
        path.push(id);
        if enable {
            path.push("enable");
        }
    }
    Ok(endpoint)
}

pub(super) async fn call(store: &Store, request: Request) -> Result<Listing> {
    let session = store.status();
    ensure!(session.logged_in && session.approved, "Not trusted");
    let mut endpoint = Url::parse(&session.server)?;
    ensure!(
        endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.fragment().is_none()
            && endpoint.query().is_none()
            && (endpoint.scheme() == "https"
                || (endpoint.scheme() == "http"
                    && matches!(
                        endpoint.host_str(),
                        Some("127.0.0.1" | "[::1]" | "localhost")
                    ))),
        "Invalid Web SSH URL"
    );
    let token = zeroize::Zeroizing::new(store.bearer()?);
    ensure!(store.status().server == session.server, "Session changed");
    endpoint
        .path_segments_mut()
        .map_err(|_| anyhow::anyhow!("Invalid server"))?
        .pop_if_empty()
        .extend(["v1", "web-targets"]);
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?;
    let send = |req: reqwest::RequestBuilder| {
        let req = req.bearer_auth(token.as_str());
        async move {
            let res = req.send().await?;
            ensure!(res.status().is_success(), "Web SSH request rejected");
            Ok::<_, anyhow::Error>(res)
        }
    };
    match request {
        Request::Publish(target) => {
            ensure!(!session.managed, "Manual grants disabled");
            ensure!(
                target.eligible() && valid_alias(&target.identity),
                "Invalid target"
            );
            ensure!(
                candidates(&store.list()?)
                    .iter()
                    .any(|h| h.matches(&target)),
                "Target changed"
            );
            send(client.post(endpoint.clone()).json(&target)).await?;
        }
        Request::Withdraw(id) => {
            ensure!(!session.managed, "Access mode changed");
            send(client.delete(target_url(endpoint.clone(), &id, false)?)).await?;
        }
        Request::Managed { id, enable } => {
            ensure!(session.managed, "Access mode changed");
            let url = target_url(endpoint.clone(), &id, enable)?;
            send(if enable {
                client.post(url)
            } else {
                client.delete(url)
            })
            .await?;
        }
        Request::List => {}
    }
    let targets = send(client.get(endpoint.clone()))
        .await?
        .json::<Vec<Target>>()
        .await?;
    let listing = if session.managed {
        endpoint
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid URL"))?
            .pop()
            .push("web-disabled");
        let disabled = send(client.get(endpoint))
            .await?
            .json::<Vec<String>>()
            .await?;
        Listing::Managed(managed_hosts(&store.list()?, targets, disabled))
    } else {
        Listing::Manual(targets)
    };
    let current = store.status();
    ensure!(
        current.logged_in
            && current.approved
            && current.managed == session.managed
            && current.server == session.server
            && current.device_id == session.device_id,
        "Session changed"
    );
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::{Host, KnownHost};

    #[::core::prelude::v1::test]
    fn aliases_are_single_path_segments() {
        for alias in [
            "",
            ".",
            "../session",
            "id?grant",
            "#token",
            "a:b",
            "user key",
        ] {
            assert!(!valid_alias(alias));
        }
        assert!(valid_alias("web-id_001"));
    }

    #[test]
    fn search_covers_only_displayed_host_fields() {
        let host = Host {
            label: "Alpha".into(),
            host: "db.example.org".into(),
            port: 2200,
            username: "operator".into(),
            ..Default::default()
        };
        let mut t = candidates(&[Record::new(RecordData::Host(host))]).remove(0);
        t.group = "开发".into();
        t.identity = "hidden-alias".into();
        assert!(t.includes("开发 ALpHa  DB.EXAMPLE operator@ 2200"));
        assert!(t.includes("  "));
        assert!(!t.includes("hidden-alias"));
        assert!(!t.includes("db.example.org 2222"));
    }

    #[::core::prelude::v1::test]
    fn web_gateway_never_bypasses_a_jump_host() {
        let host = Host {
            host: "db.example.org".into(),
            jump_id: Some("via".into()),
            ..Host::default()
        };
        assert!(candidates(&[Record::new(RecordData::Host(host))]).is_empty());
    }
    #[test]
    fn managed_access_urls_preserve_the_server_prefix() {
        let base = Url::parse("https://sync.example.org/team/v1/web-targets").unwrap();
        assert_eq!(
            target_url(base.clone(), "db-1", true).unwrap().path(),
            "/team/v1/web-targets/db-1/enable"
        );
        assert_eq!(
            target_url(base.clone(), "db-1", false).unwrap().path(),
            "/team/v1/web-targets/db-1"
        );
        for bad in ["", "..", "db/enable", "db?next=1", "%2f"] {
            assert!(target_url(base.clone(), bad, true).is_err());
        }
    }

    #[test]
    fn managed_listing_combines_synced_hosts_and_disabled_jump_routes() {
        use termferry_model::{Group, Identity};
        let group = Record::new(RecordData::Group(Group {
            label: "开发".into(),
        }));
        let identity = Record::new(RecordData::Identity(Identity {
            username: "operator".into(),
            ..Default::default()
        }));
        let jump = Record::new(RecordData::Host(Host {
            label: "Bastion".into(),
            host: "ssh.example.org".into(),
            ..Default::default()
        }));
        let target = Record::new(RecordData::Host(Host {
            label: "Database".into(),
            host: "2001:db8::1".into(),
            jump_id: Some(jump.id.clone()),
            identity_id: Some(identity.id.clone()),
            group_id: Some(group.id.clone()),
            ..Default::default()
        }));
        let pending = Record::new(RecordData::Host(Host {
            label: "Local only".into(),
            host: "pending.example.org".into(),
            ..Default::default()
        }));
        let disabled_id = target.id.clone();
        let enabled = candidates(std::slice::from_ref(&jump));
        let records = [group, identity, jump, target, pending];
        let rows = managed_hosts(
            &records,
            enabled,
            vec![disabled_id.clone(), disabled_id, "deleted".into()],
        );
        assert_eq!(rows.len(), 2);
        assert!(rows[0].enabled && !rows[0].via_jump);
        assert_eq!(rows[0].target.address(), "ssh.example.org:22");
        assert!(rows[1].via_jump && !rows[1].enabled);
        assert!(
            rows[1]
                .target
                .includes("开发 dataBASE operator@[2001:db8::1]")
        );
        let enabled = rows.into_iter().map(|row| row.target).collect();
        let rows = managed_hosts(&records, enabled, vec![]);
        assert!(rows[1].enabled && rows[1].via_jump);
        assert!(
            candidates(&records)
                .iter()
                .all(|h| h.id != rows[1].target.id)
        );
    }

    #[test]
    fn managed_listing_prefers_server_metadata_over_pending_local_edits() {
        let host = Record::new(RecordData::Host(Host {
            label: "New label".into(),
            host: "db.example.org".into(),
            ..Default::default()
        }));
        let mut enabled = candidates(std::slice::from_ref(&host));
        enabled[0].label = "Last synced label".to_owned();
        enabled[0].available = Some(false);
        let rows = managed_hosts(&[host], enabled, vec![]);
        assert_eq!(rows[0].target.label, "Last synced label");
        assert!(rows[0].enabled && rows[0].target.available == Some(false));
    }

    #[test]
    fn matching_pin_must_be_unambiguous() {
        let mut data = vec![Record::new(RecordData::Host(Host {
            host: "dev.example".into(),
            username: "dev".into(),
            port: 22,
            ..Host::default()
        }))];
        let pin = |port, key: &str| {
            Record::new(RecordData::KnownHost(KnownHost {
                host: "dev.example".into(),
                port,
                fingerprint: key.into(),
            }))
        };
        data.push(pin(2200, "SHA256:other-port"));
        assert!(!candidates(&data)[0].eligible());
        data.push(pin(22, "SHA256:expected"));
        assert!(candidates(&data)[0].eligible());
        data.push(pin(22, "SHA256:conflict"));
        assert!(!candidates(&data)[0].eligible());
    }
}
