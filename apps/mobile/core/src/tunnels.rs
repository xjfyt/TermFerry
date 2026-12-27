//! Each SSH session owns its loopback listeners, including rules still waiting
//! for a remote allocation or cancellation. Dropping the set aborts the workers.
use std::{collections::HashMap, net::Ipv4Addr};

use anyhow::Context;
use serde::Deserialize;
use termferry_ssh::{Forward, Session};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};

use crate::{browser, session::Event};

const LIMIT: usize = 8;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Local,
    Remote,
    Dynamic,
}

pub(crate) enum Destination {
    Ssh(Forward),
    Browser(browser::Target),
}

pub(crate) enum Command {
    Open {
        rule: String,
        destination: Destination,
    },
    Close {
        rule: String,
    },
}

impl Command {
    pub(crate) fn open(
        rule: String,
        kind: Option<Kind>,
        browser_https: Option<bool>,
        listen_port: u16,
        host: Option<String>,
        port: Option<u16>,
    ) -> Result<Self, &'static str> {
        let bind = (Ipv4Addr::LOCALHOST, listen_port).into();
        let destination = match (kind, browser_https, host, port) {
            (None, Some(https), Some(host), Some(port))
                if listen_port == 0 && valid_target(&host, port) =>
            {
                Destination::Browser(
                    browser::Target::new(&host, port, https).map_err(|_| "invalid")?,
                )
            }
            (Some(Kind::Dynamic), None, None, None) => Destination::Ssh(Forward::Dynamic { bind }),
            (None | Some(Kind::Local), None, Some(host), Some(port))
                if valid_target(&host, port) =>
            {
                Destination::Ssh(Forward::Local { bind, host, port })
            }
            (Some(Kind::Remote), None, Some(host), Some(port)) if valid_target(&host, port) => {
                Destination::Ssh(Forward::Remote { bind, host, port })
            }
            _ => return Err("invalid"),
        };
        Ok(Self::Open { rule, destination })
    }
}

#[derive(Default)]
pub(crate) struct Tunnels {
    stop: HashMap<String, watch::Sender<bool>>,
    workers: JoinSet<(String, Option<&'static str>)>,
}

impl Tunnels {
    pub(crate) fn apply(
        &mut self,
        command: Command,
        session: &Session,
        events: &mpsc::Sender<Event>,
    ) -> Option<Event> {
        match command {
            Command::Open { rule, destination } => {
                if self.stop.contains_key(&rule) {
                    return Some(Event::ForwardError {
                        rule,
                        reason: "exists",
                    });
                }
                if self.stop.len() >= LIMIT {
                    return Some(Event::ForwardError {
                        rule,
                        reason: "limit",
                    });
                }
                let (stop, mut stopped) = watch::channel(false);
                self.stop.insert(rule.clone(), stop);
                let session = session.clone();
                let events = events.clone();
                self.workers.spawn(async move {
                    let forward = match destination {
                        Destination::Ssh(forward) => forward,
                        Destination::Browser(target) => {
                            let result = target.serve(session, &rule, events, stopped).await;
                            return (rule, result.err().map(|_| "bind"));
                        }
                    };
                    let remote = matches!(forward, Forward::Remote { .. });
                    let Ok(tunnel) = session.forward(forward).await else {
                        return (rule, Some(if remote { "remote" } else { "bind" }));
                    };
                    // If cancelled before the SSH server replied, release the
                    // allocated port before acknowledging the cancellation.
                    if !*stopped.borrow() {
                        let _ = events
                            .send(Event::Forwarded {
                                rule: rule.clone(),
                                port: tunnel.addr().port(),
                            })
                            .await;
                        let _ = stopped.changed().await;
                    }
                    let failed = tunnel.close().await.is_err();
                    (rule, (remote && failed).then_some("stop"))
                });
            }
            Command::Close { rule } => {
                let Some(stop) = self.stop.get(&rule) else {
                    return Some(Event::Unforwarded { rule });
                };
                stop.send_replace(true);
            }
        }
        None
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.workers.is_empty()
    }

    pub(crate) async fn next(&mut self) -> anyhow::Result<Event> {
        let (rule, reason) = self
            .workers
            .join_next()
            .await
            .context("missing tunnel worker")??;
        let cancelled = self.stop.remove(&rule).is_some_and(|tx| *tx.borrow());
        Ok(match reason {
            Some(reason) if !cancelled || reason == "stop" => Event::ForwardError { rule, reason },
            _ => Event::Unforwarded { rule },
        })
    }
}

fn valid_target(host: &str, port: u16) -> bool {
    if port == 0 || host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
