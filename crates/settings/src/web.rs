//! Publication is an explicit, independent grant. Never serialize a vault record.
use std::{collections::HashMap, time::Duration};

use anyhow::{Result, ensure};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use termferry_model::{Record, RecordData};
use termferry_vault::Store;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Target {
    pub id: String,
    pub label: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub fingerprint: String,
    pub identity: String,
}

impl Target {
    pub fn address(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{}@{}:{}", self.username, host, self.port)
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
        if h.jump_id.is_some() {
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
        });
    }
    targets.sort_by(|a, b| a.label.cmp(&b.label));
    targets
}

pub(super) enum Request {
    List,
    Publish(Target),
    Withdraw(String),
}

pub(super) async fn call(store: &Store, request: Request) -> Result<Vec<Target>> {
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
            ensure!(valid_alias(&id), "Invalid ID");
            let mut url = endpoint.clone();
            url.path_segments_mut()
                .map_err(|_| anyhow::anyhow!("Invalid URL"))?
                .push(&id);
            send(client.delete(url)).await?;
        }
        Request::List => {}
    }
    Ok(send(client.get(endpoint))
        .await?
        .json::<Vec<Target>>()
        .await?)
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
