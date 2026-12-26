//! In-memory local TCP forwards. Only the owning SSH session may stop a rule.
//! Dropping the session drops the tunnels and all their accepted streams.
use std::{collections::HashMap, net::Ipv4Addr};

use crate::session::Event;
use termferry_ssh::{Forward, Session, Tunnel};

const LIMIT: usize = 8;

pub(crate) enum Command {
    Open {
        rule: String,
        local_port: u16,
        host: String,
        port: u16,
    },
    Close {
        rule: String,
    },
}

#[derive(Default)]
pub(crate) struct Tunnels(HashMap<String, Tunnel>);

impl Tunnels {
    pub(crate) async fn apply(&mut self, command: Command, session: &Session) -> Event {
        match command {
            Command::Open {
                rule,
                local_port,
                host,
                port,
            } => {
                // The bridge already checked the port and the session validated the rule ID.
                if !valid_target(&host) {
                    return Event::ForwardError {
                        rule,
                        reason: "invalid",
                    };
                }
                if self.0.contains_key(&rule) {
                    return Event::ForwardError {
                        rule,
                        reason: "exists",
                    };
                }
                if self.0.len() >= LIMIT {
                    return Event::ForwardError {
                        rule,
                        reason: "limit",
                    };
                }
                let forward = Forward::Local {
                    bind: (Ipv4Addr::LOCALHOST, local_port).into(),
                    host,
                    port,
                };
                match session.forward(forward).await {
                    Ok(tunnel) => {
                        let port = tunnel.addr().port();
                        self.0.insert(rule.clone(), tunnel);
                        Event::Forwarded { rule, port }
                    }
                    Err(_) => Event::ForwardError {
                        rule,
                        reason: "bind",
                    },
                }
            }
            Command::Close { rule } => {
                if let Some(tunnel) = self.0.remove(&rule) {
                    // Even on an accept error the finished worker has released
                    // its listener. A retry should never reopen that port.
                    let _ = tunnel.close().await;
                }
                Event::Unforwarded { rule }
            }
        }
    }
}

fn valid_target(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
