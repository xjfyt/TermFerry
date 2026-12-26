//! One transfer per shell, over a separate channel on the pinned SSH connection.
//! The native picker supplies a private cache path. File contents never cross JSON.
use std::{
    collections::VecDeque,
    io::ErrorKind,
    path::PathBuf,
    time::{Duration, Instant},
};

use russh_sftp::{
    client::{RawSftpSession, error::Error},
    protocol::{FileAttributes, OpenFlags, SftpHandle, StatusCode},
};
use termferry_ssh::Session;
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, watch},
    time::timeout,
};

use crate::{
    files::{absolute, canonical, reason},
    session::Event,
};

const LIMIT: u64 = 128 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;
const RESPONSE: Duration = Duration::from_secs(15);
const MAX_TIME: Duration = Duration::from_secs(30 * 60);
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) struct Request {
    pub token: String,
    pub path: String,
    pub local: PathBuf,
}

#[derive(Default)]
pub(crate) struct Active(Option<(String, watch::Sender<()>)>);

impl Active {
    pub fn cancel(&self, token: &str) {
        if let Some((current, stop)) = &self.0
            && current == token
        {
            let _ = stop.send(());
        }
    }

    pub async fn start(
        &mut self,
        request: Request,
        upload: bool,
        session: &Session,
        events: &mpsc::Sender<Event>,
    ) -> anyhow::Result<()> {
        if self.0.as_ref().is_some_and(|(_, stop)| !stop.is_closed()) {
            events
                .send(Event::FileError {
                    token: request.token,
                    reason: "busy",
                })
                .await?;
            return Ok(());
        }
        let (stop, mut cancelled) = watch::channel(());
        self.0 = Some((request.token.clone(), stop));
        let events = events.clone();
        let session = session.clone();
        // Closing the shell drops the watch sender. Keep this task alive to
        // close the handle and clean up our own staging file before exiting.
        tokio::spawn(async move {
            let result = request
                .execute(upload, &session, &events, &mut cancelled)
                .await;
            drop(cancelled);
            let token = request.token;
            let event = match result {
                Ok(total) => Event::Transferred {
                    token,
                    bytes: total,
                    total,
                },
                Err(reason) => Event::FileError { token, reason },
            };
            let _ = events.send(event).await;
        });
        Ok(())
    }
}

async fn interruptible<T>(
    cancelled: &mut watch::Receiver<()>,
    time: Duration,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = cancelled.changed() => Err("cancelled"),
        result = timeout(time, work) => result.unwrap_or(Err("timeout")),
    }
}

struct Progress<'a> {
    events: &'a mpsc::Sender<Event>,
    token: &'a str,
    total: u64,
    last: Option<Instant>,
}

impl Progress<'_> {
    fn report(&mut self, bytes: u64) {
        if self
            .last
            .is_some_and(|last| last.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        self.last = Some(Instant::now());
        // Reserve space for PTY output and the reliable final event.
        if self.events.capacity() > self.events.max_capacity() / 2 {
            let _ = self.events.try_send(Event::Progress {
                token: self.token.to_owned(),
                bytes,
                total: self.total,
            });
        }
    }
}

fn size(attrs: &FileAttributes) -> Result<u64> {
    if !attrs.is_regular() {
        return Err("unsupported");
    }
    match attrs.size {
        Some(n) if n <= LIMIT => Ok(n),
        Some(_) => Err("limit"),
        None => Err("unsupported"),
    }
}

async fn absent(sftp: &RawSftpSession, path: &str) -> Result<()> {
    match sftp.lstat(path).await {
        Err(Error::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(()),
        Err(error) => Err(reason(error)),
        Ok(_) => Err("exists"),
    }
}

impl Request {
    async fn execute(
        &self,
        upload: bool,
        session: &Session,
        events: &mpsc::Sender<Event>,
        cancelled: &mut watch::Receiver<()>,
    ) -> Result<u64> {
        if !absolute(&self.path) || self.path == "/" {
            return Err("unsupported");
        }
        let sftp = interruptible(cancelled, RESPONSE, async {
            let stream = session.sftp_stream().await.map_err(|_| "unsupported")?;
            let sftp = RawSftpSession::new(stream);
            sftp.set_timeout(RESPONSE.as_secs());
            sftp.init().await.map_err(reason)?;
            Ok(sftp)
        })
        .await?;
        if upload {
            self.upload(&sftp, events, cancelled).await
        } else {
            interruptible(cancelled, MAX_TIME, self.download(&sftp, events)).await
        }
    }

    async fn download(&self, sftp: &RawSftpSession, events: &mpsc::Sender<Event>) -> Result<u64> {
        match fs::symlink_metadata(&self.local).await {
            Ok(_) => return Err("exists"),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(_) => return Err("denied"),
        }
        let (_, source) = canonical(sftp, &self.path).await?;
        let total = size(&source)?;
        let handle = sftp
            .open(&self.path, OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(reason)?
            .handle;
        let check = async || {
            let current = sftp.fstat(handle.clone()).await.map_err(reason)?.attrs;
            if size(&current)? != total || current.mtime != source.mtime {
                return Err("denied");
            }
            Ok(())
        };
        check().await?;
        let parent = self.local.parent().ok_or("denied")?;
        let (file, temp) = tempfile::NamedTempFile::new_in(parent)
            .map_err(|_| "denied")?
            .into_parts();
        let mut output = fs::File::from_std(file);
        let mut progress = Progress {
            events,
            token: &self.token,
            total,
            last: None,
        };
        progress.report(0);
        let mut offset = 0;
        while offset < total {
            let len = (total - offset).min(CHUNK as u64) as u32;
            let data = sftp
                .read(handle.clone(), offset, len)
                .await
                .map_err(reason)?
                .data;
            if data.is_empty() || data.len() > len as usize {
                return Err("unsupported");
            }
            output.write_all(&data).await.map_err(|_| "denied")?;
            offset += data.len() as u64;
            progress.report(offset);
        }
        check().await?;
        sftp.close(handle).await.map_err(reason)?;
        output.flush().await.map_err(|_| "denied")?;
        output.sync_all().await.map_err(|_| "denied")?;
        drop(output);
        temp.persist_noclobber(&self.local).map_err(|e| {
            if e.error.kind() == ErrorKind::AlreadyExists {
                "exists"
            } else {
                "denied"
            }
        })?;
        Ok(total)
    }

    async fn upload(
        &self,
        sftp: &RawSftpSession,
        events: &mpsc::Sender<Event>,
        cancelled: &mut watch::Receiver<()>,
    ) -> Result<u64> {
        let parent = self.path.rsplit_once('/').ok_or("unsupported")?.0;
        let (mut input, total) = interruptible(cancelled, RESPONSE, async {
            let info = fs::symlink_metadata(&self.local)
                .await
                .map_err(|_| "denied")?;
            if !info.is_file() {
                return Err("unsupported");
            }
            if info.len() > LIMIT {
                return Err("limit");
            }
            let input = fs::File::open(&self.local).await.map_err(|_| "denied")?;
            let dir = if parent.is_empty() { "/" } else { parent };
            if !canonical(sftp, dir).await?.1.is_dir() {
                return Err("unsupported");
            }
            absent(sftp, &self.path).await?;
            Ok((input, info.len()))
        })
        .await?;

        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| "denied")?;
        let tmp = format!(
            "{parent}/.termferry-{:032x}.part",
            u128::from_le_bytes(nonce)
        );
        if !absolute(&tmp) {
            return Err("unsupported");
        }
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(0o600);
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        // Wait for ownership to be confirmed even on cancellation. Never
        // remove a remote path if the exclusive open did not succeed.
        let handle = timeout(RESPONSE, sftp.open(&tmp, flags, attrs))
            .await
            .map_err(|_| "timeout")?
            .map_err(reason)?
            .handle;
        let result = async {
            let mut progress = Progress {
                events,
                token: &self.token,
                total,
                last: None,
            };
            let written = interruptible(cancelled, MAX_TIME, async {
                write(sftp, &handle, &mut input, &mut progress).await?;
                let staged = sftp.fstat(handle.clone()).await.map_err(reason)?.attrs;
                if size(&staged)? != total
                    || input.metadata().await.map_err(|_| "denied")?.len() != total
                {
                    return Err("denied");
                }
                Ok(())
            })
            .await;
            let closed = timeout(RESPONSE, sftp.close(handle)).await;
            written?;
            closed.map_err(|_| "timeout")?.map_err(reason)?;
            interruptible(cancelled, RESPONSE, async {
                if size(&sftp.lstat(&tmp).await.map_err(reason)?.attrs)? != total {
                    return Err("denied");
                }
                absent(sftp, &self.path).await
            })
            .await?;
            // Commit with standard SFTP v3 RENAME, which must fail if the
            // destination exists. Do not use the replacing POSIX extension.
            match timeout(RESPONSE, sftp.rename(&tmp, &self.path)).await {
                Ok(Ok(_)) => Ok(total),
                Ok(Err(error)) => {
                    // A competing writer can win even after our final lstat.
                    if sftp.lstat(&self.path).await.is_ok() {
                        return Err("exists");
                    }
                    Err(reason(error))
                }
                Err(_) => Err("timeout"),
            }
        }
        .await;
        if result.is_err() {
            let _ = timeout(Duration::from_secs(3), sftp.remove(&tmp)).await;
        }
        result
    }
}

async fn write(
    sftp: &RawSftpSession,
    handle: &SftpHandle,
    input: &mut fs::File,
    progress: &mut Progress<'_>,
) -> Result<()> {
    let mut buf = vec![0; CHUNK];
    let mut pending = VecDeque::new();
    let mut offset = 0;
    progress.report(0);
    while offset < progress.total || !pending.is_empty() {
        // Limit both queued writes and outstanding acknowledgements.
        while offset < progress.total && pending.len() < 4 {
            let n = (progress.total - offset).min(CHUNK as u64) as usize;
            input
                .read_exact(&mut buf[..n])
                .await
                .map_err(|_| "denied")?;
            let ack = sftp
                .write_nowait(handle.as_bytes(), offset, &buf[..n])
                .map_err(reason)?;
            offset += n as u64;
            pending.push_back((offset, ack));
        }
        if let Some((bytes, ack)) = pending.pop_front() {
            ack.await.map_err(reason)?;
            progress.report(bytes);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_bounded_regular_files_even_if_a_size_is_reported() {
        let mut attrs = FileAttributes::empty();
        attrs.set_regular(true);
        assert_eq!(size(&attrs), Err("unsupported"));
        for n in [0, LIMIT] {
            attrs.size = Some(n);
            assert_eq!(size(&attrs), Ok(n));
        }
        attrs.size = Some(LIMIT + 1);
        assert_eq!(size(&attrs), Err("limit"));
        attrs.size = Some(10);
        attrs.set_symlink(true);
        assert_eq!(size(&attrs), Err("unsupported"));
        attrs.set_fifo(true);
        assert_eq!(size(&attrs), Err("unsupported"));
        attrs.set_dir(true);
        assert_eq!(size(&attrs), Err("unsupported"));
    }

    #[test]
    fn progress_is_throttled_and_leaves_capacity_for_terminal_output() {
        let (events, mut rx) = mpsc::channel(4);
        let mut progress = Progress {
            events: &events,
            token: "fixture",
            total: 500,
            last: None,
        };
        progress.report(0);
        progress.report(1);
        assert_eq!(rx.len(), 1);
        progress.last = None;
        progress.report(2);
        progress.last = None;
        progress.report(3);
        assert!(matches!(
            rx.try_recv(),
            Ok(Event::Progress { bytes: 0, .. })
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(Event::Progress { bytes: 2, .. })
        ));
        assert!(rx.is_empty());
    }
}
