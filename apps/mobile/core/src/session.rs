use crate::{files, transfer};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use termferry_ssh::{Config, ConnectFailure, connect_with_keepalive, probe};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
    task::{JoinHandle, JoinSet},
};
use zeroize::Zeroizing;

pub(crate) enum Start {
    Probe { host: String, port: u16 },
    Shell { config: Config, size: (u16, u16) },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Event {
    Fingerprint {
        fingerprint: String,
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

pub(crate) enum FileCommand {
    Browse(files::Request),
    Upload(transfer::Request),
    Download(transfer::Request),
    Cancel(String),
}

type Input = Zeroizing<Vec<u8>>;
type Size = (u16, u16);

pub(crate) struct Job {
    task: JoinHandle<()>,
    input: mpsc::Sender<Input>,
    size: watch::Sender<Size>,
    files: mpsc::Sender<FileCommand>,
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
    pub(crate) fn start(runtime: &Runtime, request: Start) -> Self {
        let (input, commands) = mpsc::channel(64);
        let (size, changes) = watch::channel((0, 0));
        let (files, requests) = mpsc::channel(4);
        let (tx, events) = mpsc::channel(32);
        let task = runtime.spawn(async move {
            let result = match request {
                Start::Probe { host, port } => probe(&host, port)
                    .await
                    .map(|fingerprint| Event::Fingerprint { fingerprint }),
                Start::Shell { config, size } => {
                    run(config, size, commands, changes, requests, &tx).await
                }
            };
            let event = result.unwrap_or_else(|error| Event::Closed {
                reason: classify(&error),
            });
            let _ = tx.send(event).await;
        });
        Self {
            task,
            input,
            size,
            files,
            events,
        }
    }

    pub(crate) fn input(&self, bytes: Input) -> Result<(), &'static str> {
        self.input.try_send(bytes).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => "busy",
            mpsc::error::TrySendError::Closed(_) => "closed",
        })
    }

    pub(crate) fn file(&self, request: FileCommand) -> Result<(), &'static str> {
        let (token, path) = match &request {
            FileCommand::Browse(r) => (&r.token, r.path.as_str()),
            FileCommand::Upload(r) | FileCommand::Download(r) => {
                if !r.local.is_absolute() || r.local.as_os_str().len() > 4096 {
                    return Err("invalid");
                }
                (&r.token, r.path.as_str())
            }
            FileCommand::Cancel(token) => (token, ""),
        };
        if token.is_empty() || token.len() > 128 || path.len() > 4096 {
            return Err("invalid");
        }
        self.files.try_send(request).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => "busy",
            mpsc::error::TrySendError::Closed(_) => "closed",
        })
    }

    pub(crate) fn resize(&self, size: Size) -> Result<(), &'static str> {
        // A drag can generate many window changes before one network write.
        self.size.send(size).map_err(|_| "closed")
    }

    pub(crate) fn next(&mut self) -> Option<Event> {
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
    config: Config,
    (cols, rows): Size,
    mut input: mpsc::Receiver<Input>,
    mut size: watch::Receiver<Size>,
    mut requests: mpsc::Receiver<FileCommand>,
    events: &mpsc::Sender<Event>,
) -> anyhow::Result<Event> {
    let session = connect_with_keepalive(&config, 30).await?;
    drop(config); // Release Auth as soon as sign-in finishes.
    let mut pty = session.pty(cols.into(), rows.into()).await?;
    // Browsing can be aborted immediately. Transfers keep their own channel
    // until cooperative cancellation has removed the staging file.
    let mut browsing = JoinSet::new();
    let mut transfer = transfer::Active::default();
    events.send(Event::Ready).await?;
    loop {
        tokio::select! {
            Some(request) = requests.recv() => match request {
                FileCommand::Browse(request) if browsing.is_empty() => {
                    browsing.spawn(request.execute(session.clone()));
                }
                FileCommand::Browse(request) => {
                    events.send(Event::FileError { token: request.token, reason: "busy" }).await?;
                }
                FileCommand::Upload(request) => transfer.start(request, true, &session, events).await?,
                FileCommand::Download(request) => transfer.start(request, false, &session, events).await?,
                FileCommand::Cancel(token) => transfer.cancel(&token),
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
