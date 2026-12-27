use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use termferry_ssh::{Auth, Config};
use tokio::runtime::{Builder, Runtime};
use zeroize::Zeroizing;

use crate::session::{Command, Event, Interactive, Job, Start};
use crate::{files, transfer, tunnels};

const LIMIT: usize = 8;
const INVALID: &str = "invalid";
const BUSY: &str = "busy";

// Null must never silently downgrade a routed connection or a browser request.
fn supplied<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Probe {
        id: String,
        #[serde(default, deserialize_with = "supplied")]
        via: Option<String>,
        host: String,
        port: u16,
    },
    Connect {
        id: String,
        #[serde(default, deserialize_with = "supplied")]
        via: Option<String>,
        #[serde(default)]
        interactive: bool,
        host: String,
        port: u16,
        username: String,
        fingerprint: String,
        password: Option<String>,
        #[serde(rename = "privateKey")]
        private_key: Option<String>,
        passphrase: Option<String>,
        cols: u16,
        rows: u16,
    },
    Answer {
        id: String,
        challenge: String,
        answers: Vec<String>,
    },
    Input {
        id: String,
        data: String,
    },
    Resize {
        id: String,
        cols: u16,
        rows: u16,
    },
    List {
        id: String,
        token: String,
        path: String,
    },
    Preview {
        id: String,
        token: String,
        path: String,
    },
    Manage {
        id: String,
        token: String,
        path: String,
        action: String,
        kind: String,
        name: Option<String>,
    },
    Forward {
        id: String,
        rule: String,
        #[serde(default, deserialize_with = "supplied")]
        kind: Option<tunnels::Kind>,
        #[serde(default, rename = "browserHttps", deserialize_with = "supplied")]
        browser_https: Option<bool>,
        #[serde(rename = "localPort")]
        local_port: u16,
        host: Option<String>,
        port: Option<u16>,
    },
    Unforward {
        id: String,
        rule: String,
    },
    Upload {
        id: String,
        token: String,
        path: String,
        local: std::path::PathBuf,
    },
    Download {
        id: String,
        token: String,
        path: String,
        local: std::path::PathBuf,
    },
    Cancel {
        id: String,
        token: String,
    },
    Close {
        id: String,
    },
    Reset,
    Poll,
}

#[derive(Serialize)]
struct Frame {
    id: String,
    #[serde(flatten)]
    event: Event,
}

#[derive(Default)]
struct Registry {
    jobs: HashMap<String, Job>,
    closed: Vec<Frame>,
}

pub(super) fn runtime() -> Result<&'static Runtime, &'static str> {
    static RUNTIME: OnceLock<std::io::Result<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(2)
                .max_blocking_threads(8)
                .enable_all()
                .build()
        })
        .as_ref()
        .map_err(|_| BUSY)
}

impl Registry {
    fn start(
        &mut self,
        id: String,
        request: Start,
        via: Option<String>,
    ) -> Result<(), &'static str> {
        let jump = via
            .map(|key| self.jobs.get(&key).and_then(Job::jump).ok_or("route"))
            .transpose()?;
        if id.is_empty()
            || id.len() > 128
            || self.jobs.contains_key(&id)
            || self.closed.iter().any(|frame| frame.id == id)
        {
            return Err(INVALID);
        }
        if self.jobs.len() >= LIMIT {
            return Err(BUSY);
        }
        let runtime = runtime()?;
        self.jobs.insert(id, Job::start(runtime, request, jump));
        Ok(())
    }

    fn close(&mut self, id: String) {
        if self.jobs.remove(&id).is_some() {
            // The UI may stop polling after closing the last tab. Keep only
            // recent acknowledgements, independently from live session slots.
            if self.closed.len() == LIMIT {
                self.closed.remove(0);
            }
            self.closed.push(Frame {
                id,
                event: Event::Closed { reason: "closed" },
            });
        }
    }

    fn poll(&mut self) -> Vec<Frame> {
        let mut frames = std::mem::take(&mut self.closed);
        // Bound each poll and give every terminal a turn even under a flood.
        let budget = LIMIT / self.jobs.len().max(1);
        self.jobs.retain(|id, job| {
            for _ in 0..budget {
                let Some(event) = job.next() else { break };
                let done = matches!(event, Event::Fingerprint { .. } | Event::Closed { .. });
                frames.push(Frame {
                    id: id.clone(),
                    event,
                });
                if done {
                    return false;
                }
            }
            true
        });
        frames
    }
}

fn handle(request: Request) -> Result<Option<Vec<Frame>>, &'static str> {
    static JOBS: OnceLock<Mutex<Registry>> = OnceLock::new();
    // Only synchronous dispatch touches the registry. No SSH task or network
    // operation ever holds this lock. Serialization happens after releasing it.
    let mut registry = JOBS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| BUSY)?;
    match request {
        Request::Probe {
            id,
            host,
            port,
            via,
        } => {
            check_host(&host, port)?;
            registry.start(id, Start::Probe { host, port }, via)?;
        }
        Request::Connect {
            id,
            via,
            interactive,
            host,
            port,
            username,
            fingerprint,
            password,
            private_key,
            passphrase,
            cols,
            rows,
        } => {
            let interactive = interactive.then(Interactive::default);
            let auth = match (&interactive, private_key) {
                (Some(state), None) if password.is_none() && passphrase.is_none() => state.auth(),
                (Some(_), _) => return Err(INVALID),
                (None, Some(private_key)) => Auth::Key {
                    private_key,
                    passphrase,
                },
                (None, None) => Auth::Password(password.ok_or(INVALID)?),
            };
            check_host(&host, port)?;
            if username.trim().is_empty()
                || username.len() > 512
                || username.contains(char::is_control)
                || !fingerprint.starts_with("SHA256:")
                || fingerprint.len() != 50
            {
                return Err(INVALID);
            }
            let config = Config {
                host,
                port,
                username,
                fingerprint,
                auth,
            };
            registry.start(
                id,
                Start::Shell {
                    config,
                    size: dimensions(cols, rows)?,
                    interactive,
                },
                via,
            )?;
        }
        Request::Answer {
            id,
            challenge,
            answers,
        } => {
            let answers = Zeroizing::new(answers);
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .answer(&challenge, answers)?;
        }
        Request::Input { id, data } => {
            let data = Zeroizing::new(data);
            if data.len() > 8192_usize.div_ceil(3) * 4 {
                return Err(INVALID);
            }
            let bytes = Zeroizing::new(STANDARD.decode(data.as_bytes()).map_err(|_| INVALID)?);
            if bytes.len() > 8192 {
                return Err(INVALID);
            }
            registry.jobs.get(&id).ok_or("closed")?.input(bytes)?;
        }
        Request::Resize { id, cols, rows } => {
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .resize(dimensions(cols, rows)?)?;
        }
        Request::List { id, token, path } => {
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .send(Command::Browse(files::Request {
                    token,
                    path,
                    preview: false,
                    manage: None,
                }))?;
        }
        Request::Preview { id, token, path } => {
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .send(Command::Browse(files::Request {
                    token,
                    path,
                    preview: true,
                    manage: None,
                }))?;
        }
        Request::Manage {
            id,
            token,
            path,
            action,
            kind,
            name,
        } => {
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .send(Command::Browse(files::Request {
                    token,
                    path,
                    preview: false,
                    manage: Some(files::Manage { action, kind, name }),
                }))?;
        }
        Request::Forward {
            id,
            rule,
            kind,
            browser_https,
            local_port,
            host,
            port,
        } => {
            let command =
                tunnels::Command::open(rule, kind, browser_https, local_port, host, port)?;
            registry
                .jobs
                .get(&id)
                .ok_or("closed")?
                .send(Command::Tunnel(command))?;
        }
        Request::Unforward { id, rule } => registry
            .jobs
            .get(&id)
            .ok_or("closed")?
            .send(Command::Tunnel(tunnels::Command::Close { rule }))?,
        Request::Upload {
            id,
            token,
            path,
            local,
        } => registry
            .jobs
            .get(&id)
            .ok_or("closed")?
            .send(Command::Upload(transfer::Request { token, path, local }))?,
        Request::Download {
            id,
            token,
            path,
            local,
        } => registry
            .jobs
            .get(&id)
            .ok_or("closed")?
            .send(Command::Download(transfer::Request { token, path, local }))?,
        Request::Cancel { id, token } => registry
            .jobs
            .get(&id)
            .ok_or("closed")?
            .send(Command::Cancel(token))?,
        Request::Close { id } => registry.close(id),
        Request::Reset => *registry = Registry::default(),
        Request::Poll => return Ok(Some(registry.poll())),
    }
    Ok(None)
}

pub(super) fn connect_account(
    request: crate::sync::Connection,
    identity: termferry_model::Identity,
) -> Result<(), &'static str> {
    let key = matches!(identity.kind, termferry_model::AuthKind::Key);
    handle(Request::Connect {
        id: request.id,
        via: None,
        interactive: false,
        host: request.host,
        port: request.port,
        username: request.username,
        fingerprint: request.fingerprint,
        password: (!key).then_some(identity.password),
        private_key: key.then_some(identity.private_key),
        passphrase: (key && !identity.passphrase.is_empty()).then_some(identity.passphrase),
        cols: request.cols,
        rows: request.rows,
    })?;
    Ok(())
}

fn check_host(host: &str, port: u16) -> Result<(), &'static str> {
    if port == 0
        || host.is_empty()
        || host.len() > 1024
        || host.contains(char::is_control)
        || host.contains(char::is_whitespace)
    {
        return Err(INVALID);
    }
    Ok(())
}

fn dimensions(cols: u16, rows: u16) -> Result<(u16, u16), &'static str> {
    if cols == 0 || rows == 0 {
        return Err(INVALID);
    }
    Ok((cols, rows))
}

pub(crate) fn submit(json: &[u8]) -> Result<String, &'static str> {
    if json.len() > 1024 * 1024 {
        return Err(INVALID);
    }
    let request = serde_json::from_slice(json).map_err(|_| INVALID)?;
    match handle(request)? {
        Some(events) => {
            #[derive(Serialize)]
            struct Batch {
                ok: bool,
                events: Vec<Frame>,
            }
            serde_json::to_string(&Batch { ok: true, events }).map_err(|_| INVALID)
        }
        None => Ok(r#"{"ok":true}"#.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_requests_do_not_expose_credentials_or_start_network_work() {
        let invalid = [
            json!({"op":"probe","id":"bad","host":"host name","port":22}),
            json!({"op":"probe","id":"bad","host":"host.invalid","port":65536}),
            json!({"op":"probe","id":"bad","host":"host.invalid","port":22,"via":null}),
            json!({"op":"connect","id":"bad","host":"host.invalid","port":22,"via":null,
                "username":"fixture","fingerprint":format!("SHA256:{}", "a".repeat(43)),
                "interactive":true,"cols":80,"rows":24}),
            json!({"op":"connect","id":"bad","host":"host.invalid","port":22,
                   "username":"fixture","fingerprint":"","password":"never echo this","cols":80,"rows":24}),
            json!({"op":"input","id":"bad","data":"%%%"}),
            json!({"op":"input","id":"bad","data":STANDARD.encode(vec![0;8193])}),
            json!({"op":"upload","id":"bad","path":"/demo.txt","token":"missing-local"}),
            json!({"op":"download","id":"bad","path":"/demo.txt","local":null,"token":"null-local"}),
            json!({"op":"cancel","id":"bad","token":"job","local":"unexpected"}),
            json!({"op":"unknown","password":"never echo this"}),
        ];
        for value in invalid {
            let response = crate::dispatch(value.to_string().as_bytes());
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&response).unwrap(),
                json!({"ok":false,"error":"invalid"})
            );
        }
        assert_eq!(submit(&[0xff, 0xff]), Err(INVALID));
        assert_eq!(submit(&vec![0; 1024 * 1024 + 1]), Err(INVALID));
        assert!(dimensions(0, 24).is_err());
        assert!(dimensions(80, 0).is_err());
    }

    #[test]
    fn stalled_requests_are_bounded_cancellable_and_isolated_by_id() {
        // No SSH banner is ever sent by this listener.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let probe = |id: usize| {
            submit(
                json!({
                    "op":"probe", "id":id.to_string(), "host":"127.0.0.1","port":port
                })
                .to_string()
                .as_bytes(),
            )
        };
        for id in 0..LIMIT {
            probe(id).unwrap();
        }
        assert_eq!(probe(0), Err(INVALID));
        assert_eq!(probe(LIMIT), Err(BUSY));
        submit(br#"{"op":"close","id":"0"}"#).unwrap();
        probe(LIMIT).unwrap();
        let batch = submit(br#"{"op":"poll"}"#).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&batch).unwrap(),
            json!({"ok":true,"events":[{"id":"0","type":"closed","reason":"closed"}]})
        );
        submit(br#"{"op":"reset"}"#).unwrap();
        assert_eq!(
            submit(br#"{"op":"poll"}"#).unwrap(),
            r#"{"ok":true,"events":[]}"#
        );
        assert_eq!(
            submit(br#"{"op":"resize","id":"1","cols":42,"rows":22}"#),
            Err("closed")
        );
    }
}
