mod interactive;
pub(crate) use interactive::Interactive;

use crate::{files, transfer, tunnels};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use termferry_ssh::{Config, ConnectFailure, Pty, Session, connect_with_keepalive, probe};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
    task::{JoinHandle, JoinSet},
};
use zeroize::Zeroizing;

pub(crate) enum Start {
    Probe {
        host: String,
        port: u16,
    },
    Shell {
        config: Config,
        size: (u16, u16),
        interactive: Option<Interactive>,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Event {
    Fingerprint {
        fingerprint: String,
    },
    Challenge {
        challenge: String,
        name: String,
        instructions: String,
        prompts: Vec<interactive::Prompt>,
    },
    Ready,
    Output {
        data: String,
    },
    Directory {
        token: String,
        path: String,
        entries: Vec<files::Entry>,
        truncated: bool,
    },
    Preview {
        token: String,
        path: String,
        text: String,
        truncated: bool,
    },
    Managed {
        token: String,
    },
    Forwarded {
        rule: String,
        port: u16,
    },
    Unforwarded {
        rule: String,
    },
    #[serde(rename = "forwardError")]
    ForwardError {
        rule: String,
        reason: &'static str,
    },
    Progress {
        token: String,
        bytes: u64,
        total: u64,
    },
    Transferred {
        token: String,
        bytes: u64,
        total: u64,
    },
    #[serde(rename = "fileError")]
    FileError {
        token: String,
        reason: &'static str,
    },
    Closed {
        reason: &'static str,
    },
}

pub(crate) enum Command {
    Browse(files::Request),
    Upload(transfer::Request),
    Download(transfer::Request),
    Cancel(String),
    Tunnel(tunnels::Command),
}

type Input = Zeroizing<Vec<u8>>;
type Size = (u16, u16);

pub(crate) struct Job {
    task: JoinHandle<()>,
    direct: Arc<OnceLock<Session>>,
    interactive: Option<Interactive>,
    input: mpsc::Sender<Input>,
    size: watch::Sender<Size>,
    commands: mpsc::Sender<Command>,
    events: mpsc::Receiver<Event>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // Also cancel a pending handshake or a producer blocked on a full queue.
        // Pty's Drop closes its SSH channel on the same long-lived runtime.
        self.task.abort();
    }
}

impl Job {
    pub(crate) fn start(runtime: &Runtime, request: Start, via: Option<Session>) -> Self {
        let direct = Arc::new(OnceLock::new());
        let publish = Arc::clone(&direct);
        let interactive = match &request {
            Start::Shell { interactive, .. } => interactive.clone(),
            Start::Probe { .. } => None,
        };
        let (input, keys) = mpsc::channel(64);
        let (size, changes) = watch::channel((0, 0));
        let (commands, requests) = mpsc::channel(4);
        let (tx, events) = mpsc::channel(32);
        let task = runtime.spawn(async move {
            let result: anyhow::Result<Event> = async {
                match request {
                    Start::Probe { host, port } => {
                        let fingerprint = match via {
                            Some(jump) => jump.probe_via(&host, port).await?,
                            None => probe(&host, port).await?,
                        };
                        Ok(Event::Fingerprint { fingerprint })
                    }
                    Start::Shell {
                        config,
                        size: (cols, rows),
                        ..
                    } => {
                        let session = match &via {
                            Some(jump) => jump.connect_via(&config, 30).await?,
                            None => connect_with_keepalive(&config, 30).await?,
                        };
                        drop(config);
                        let pty = session.pty(cols.into(), rows.into()).await?;
                        // Only an authenticated, direct shell may act as a jump host.
                        if via.is_none() {
                            let _ = publish.set(session.clone());
                        }
                        run(session, pty, keys, changes, requests, &tx).await
                    }
                }
            }
            .await;
            let event = result.unwrap_or_else(|error| Event::Closed {
                reason: classify(&error),
            });
            let _ = tx.send(event).await;
        });
        Self {
            task,
            direct,
            interactive,
            input,
            size,
            commands,
            events,
        }
    }

    pub(crate) fn jump(&self) -> Option<Session> {
        let session = self.direct.get()?;
        (!self.task.is_finished() && !session.is_closed()).then(|| session.clone())
    }

    pub(crate) fn answer(
        &self,
        token: &str,
        answers: Zeroizing<Vec<String>>,
    ) -> Result<(), &'static str> {
        self.interactive
            .as_ref()
            .ok_or("invalid")?
            .answer(token, answers)
    }

    pub(crate) fn input(&self, bytes: Input) -> Result<(), &'static str> {
        self.input.try_send(bytes).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => "busy",
            mpsc::error::TrySendError::Closed(_) => "closed",
        })
    }

    pub(crate) fn send(&self, request: Command) -> Result<(), &'static str> {
        let (token, path) = match &request {
            Command::Browse(r) => (&r.token, r.path.as_str()),
            Command::Upload(r) | Command::Download(r) => {
                if !r.local.is_absolute() || r.local.as_os_str().len() > 4096 {
                    return Err("invalid");
                }
                (&r.token, r.path.as_str())
            }
            Command::Cancel(token) => (token, ""),
            Command::Tunnel(
                tunnels::Command::Open { rule, .. } | tunnels::Command::Close { rule },
            ) => {
                if rule.len() != 32
                    || !rule
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                {
                    return Err("invalid");
                }
                (rule, "")
            }
        };
        if token.is_empty() || token.len() > 128 || path.len() > 4096 {
            return Err("invalid");
        }
        self.commands.try_send(request).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => "busy",
            mpsc::error::TrySendError::Closed(_) => "closed",
        })
    }

    pub(crate) fn resize(&self, size: Size) -> Result<(), &'static str> {
        // A drag can generate many window changes before one network write.
        self.size.send(size).map_err(|_| "closed")
    }

    pub(crate) fn next(&mut self) -> Option<Event> {
        if let Some(challenge) = self.interactive.as_ref().and_then(Interactive::next) {
            return Some(challenge);
        }
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                Some(Event::Closed { reason: "network" })
            }
        }
    }
}

fn classify(error: &anyhow::Error) -> &'static str {
    match error.downcast_ref::<ConnectFailure>() {
        Some(ConnectFailure::HostKeyChanged) => "changed",
        Some(ConnectFailure::InvalidKey) => "key",
        Some(ConnectFailure::AuthRejected) => "auth",
        None if error.is::<tokio::time::error::Elapsed>()
            || error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) =>
        {
            "timeout"
        }
        None => "network",
    }
}

async fn run(
    session: Session,
    mut pty: Pty,
    mut input: mpsc::Receiver<Input>,
    mut size: watch::Receiver<Size>,
    mut requests: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> anyhow::Result<Event> {
    // Browsing can be aborted immediately. Transfers keep their own channel
    // until cooperative cancellation has removed the staging file.
    let mut browsing = JoinSet::new();
    let mut transfer = transfer::Active::default();
    let mut tunnels = tunnels::Tunnels::default();
    events.send(Event::Ready).await?;
    loop {
        tokio::select! {
            Some(request) = requests.recv() => match request {
                Command::Browse(request) if browsing.is_empty() => {
                    browsing.spawn(request.execute(session.clone()));
                }
                Command::Browse(request) => {
                    events.send(Event::FileError { token: request.token, reason: "busy" }).await?;
                }
                Command::Upload(request) => transfer.start(request, true, &session, events).await?,
                Command::Download(request) => transfer.start(request, false, &session, events).await?,
                Command::Cancel(token) => transfer.cancel(&token),
                Command::Tunnel(command) => {
                    if let Some(event) = tunnels.apply(command, &session, events) {
                        events.send(event).await?;
                    }
                }
            },
            event = tunnels.next(), if !tunnels.is_empty() => {
                events.send(event?).await?;
            },
            Some(Ok(event)) = browsing.join_next(), if !browsing.is_empty() => {
                events.send(event).await?;
            }
            data = pty.recv() => {
                let Some(bytes) = data? else { break };
                // Preserve incomplete UTF-8 and control sequences across packets.
                for chunk in bytes.chunks(16 * 1024) {
                    events.send(Event::Output { data: STANDARD.encode(chunk) }).await?;
                }
            }
            data = input.recv() => {
                let Some(bytes) = data else { break };
                pty.write(&bytes).await?;
            }
            changed = size.changed() => {
                if changed.is_err() { break }
                let (cols, rows) = *size.borrow_and_update();
                pty.resize(cols.into(), rows.into()).await?;
            }
        }
    }
    Ok(Event::Closed { reason: "closed" })
}
