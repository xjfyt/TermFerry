use std::{
    collections::VecDeque,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context as TaskContext, Poll},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelStream, ChannelWriteHalf, client::Msg};
use russh_sftp::client::SftpSession;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    runtime::Handle,
    time::timeout,
};

use crate::{Session, transport::OPEN_TIMEOUT};

/// A fresh, bounded SSH channel per terminal, with a lease on its transport.
/// Calling recv does not decode, coalesce or truncate UTF-8 sequences.
pub struct Pty {
    read: ChannelReadHalf,
    write: Arc<ChannelWriteHalf<Msg>>,
    startup: VecDeque<Vec<u8>>,
    status: Option<u32>,
    closed: AtomicBool,
    ended: bool,
    runtime: Handle,
    _lease: Session,
}

fn dimensions(cols: u32, rows: u32) -> Result<()> {
    ensure!(
        (1..=65535).contains(&cols) && (1..=65535).contains(&rows),
        "Invalid terminal dimensions"
    );
    Ok(())
}

impl Session {
    /// Bounded, one-shot probes only. Never build a command from user input.
    pub(crate) async fn probe_output(
        &self,
        command: &'static str,
        limit: usize,
        deadline: Duration,
    ) -> Result<Vec<u8>> {
        timeout(deadline, async {
            let mut pending = PendingChannel(Some(self.0.transport.channel_open_session().await?));
            let ch = pending.0.as_mut().expect("pending channel");
            ch.exec(true, command.as_bytes()).await?;
            let mut output = Vec::new();
            let mut seen = 0;
            let mut accepted = false;
            // Also bound empty packets and discarded stderr.
            for _ in 0..64 {
                match ch.wait().await.context("SSH probe disconnected")? {
                    ChannelMsg::Success => accepted = true,
                    ChannelMsg::Data { data } => {
                        seen += data.len();
                        ensure!(seen <= limit, "SSH probe output too large");
                        output.extend_from_slice(&data);
                    }
                    ChannelMsg::ExtendedData { data, .. } => {
                        seen += data.len();
                        ensure!(seen <= limit, "SSH probe output too large");
                    }
                    ChannelMsg::Failure | ChannelMsg::ExitSignal { .. } => {
                        bail!("SSH probe failed")
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => {
                        ensure!(accepted, "SSH probe rejected");
                        return Ok(output);
                    }
                    _ => {}
                }
            }
            bail!("Too many SSH probe packets")
        })
        .await
        .context("SSH probe timed out")?
    }

    pub async fn pty(&self, cols: u32, rows: u32) -> Result<Pty> {
        self.pty_with_term(cols, rows, "xterm-256color").await
    }

    pub async fn pty_with_term(&self, cols: u32, rows: u32, term: &str) -> Result<Pty> {
        dimensions(cols, rows)?;
        ensure!(
            (1..=64).contains(&term.len())
                && term
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)),
            "Invalid terminal type"
        );
        timeout(OPEN_TIMEOUT, async {
            let channel = self.0.transport.channel_open_session().await?;
            let (read, write) = channel.split();
            let mut pty = Pty {
                read,
                write: Arc::new(write),
                startup: VecDeque::new(),
                status: None,
                closed: AtomicBool::new(false),
                ended: false,
                runtime: Handle::current(),
                _lease: self.clone(),
            };
            pty.write
                .request_pty(true, term, cols, rows, 0, 0, &[])
                .await?;
            pty.expect_success().await.context("PTY request rejected")?;
            pty.write.request_shell(true).await?;
            pty.expect_success()
                .await
                .context("SSH shell request rejected")?;
            Ok(pty)
        })
        .await
        .context("Opening SSH shell timed out")?
    }

    /// Each transfer owns a channel, so cancellation cannot close another tab.
    pub async fn sftp(&self) -> Result<SftpSession> {
        timeout(OPEN_TIMEOUT, async {
            SftpSession::new(self.sftp_stream().await?)
                .await
                .context("Cannot initialize SFTP")
        })
        .await
        .context("Opening SFTP channel timed out")?
    }

    /// Open the authenticated subsystem without buffering directory contents.
    /// Callers supply their own SFTP client and bound its initialization.
    pub async fn sftp_stream(
        &self,
    ) -> Result<impl AsyncRead + AsyncWrite + Unpin + Send + 'static + use<>> {
        timeout(OPEN_TIMEOUT, async {
            let mut channel = PendingChannel(Some(self.0.transport.channel_open_session().await?));
            let ch = channel.0.as_mut().expect("pending channel");
            ch.request_subsystem(true, "sftp").await?;
            loop {
                match ch.wait().await {
                    Some(ChannelMsg::Success) => break,
                    Some(ChannelMsg::WindowAdjusted { .. }) => continue,
                    _ => bail!("SSH server refused the SFTP subsystem"),
                }
            }
            Ok(LeasedStream {
                inner: channel.0.take().expect("pending channel").into_stream(),
                _lease: self.clone(),
            })
        })
        .await
        .context("Opening SFTP channel timed out")?
    }
}

impl Pty {
    async fn expect_success(&mut self) -> Result<()> {
        loop {
            match self.read.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    ensure!(
                        self.startup.len() < 64,
                        "Too many packets before opening PTY"
                    );
                    self.startup.push_back(data.to_vec());
                }
                Some(ChannelMsg::WindowAdjusted { .. }) => continue,
                _ => bail!("SSH channel request failed"),
            }
        }
    }

    /// Cancel safe for use with select!. Drain until channel CLOSE, not EOF:
    /// many servers send exit-status after EOF.
    pub async fn recv(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(bytes) = self.startup.pop_front() {
            return Ok(Some(bytes));
        }
        if self.ended {
            return Ok(None);
        }
        while let Some(message) = self.read.wait().await {
            match message {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    return Ok(Some(data.to_vec()));
                }
                ChannelMsg::ExitStatus { exit_status } => self.status = Some(exit_status),
                ChannelMsg::ExitSignal { .. } => self.status = Some(255),
                ChannelMsg::Close => {
                    self.closed.store(true, Ordering::Release);
                    self.ended = true;
                    return Ok(None);
                }
                ChannelMsg::Failure => bail!("SSH terminal channel request failed"),
                _ => {}
            }
        }
        self.ended = true;
        if !self.closed.load(Ordering::Acquire) && self.status.is_none() && self._lease.is_closed()
        {
            bail!("SSH transport disconnected");
        }
        Ok(None)
    }

    pub fn exit_status(&self) -> Option<u32> {
        self.status
    }

    pub async fn write(&self, bytes: &[u8]) -> Result<()> {
        ensure!(!self.closed.load(Ordering::Acquire), "SSH channel closed");
        for chunk in bytes.chunks(32768) {
            timeout(OPEN_TIMEOUT, self.write.data_bytes(chunk.to_vec()))
                .await
                .context("SSH input timed out")??;
        }
        Ok(())
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        dimensions(cols, rows)?;
        timeout(OPEN_TIMEOUT, self.write.window_change(cols, rows, 0, 0)).await??;
        Ok(())
    }

    pub async fn close(&self) -> Result<()> {
        if !self.closed.load(Ordering::Acquire) {
            timeout(OPEN_TIMEOUT, self.write.close()).await??;
            self.closed.store(true, Ordering::Release);
        }
        Ok(())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if !self.closed.load(Ordering::Acquire) {
            let write = self.write.clone();
            self.runtime.spawn(async move {
                let _ = timeout(OPEN_TIMEOUT, write.close()).await;
            });
        }
    }
}

// Raw russh channels do not send close on Drop. Guard probes and canceled
// subsystem negotiations until a close-on-drop stream takes ownership.
struct PendingChannel(Option<Channel<Msg>>);
impl Drop for PendingChannel {
    fn drop(&mut self) {
        if let (Some(ch), Ok(runtime)) = (self.0.take(), Handle::try_current()) {
            runtime.spawn(async move {
                let _ = timeout(OPEN_TIMEOUT, ch.close()).await;
            });
        }
    }
}

struct LeasedStream {
    inner: ChannelStream<Msg>,
    _lease: Session,
}
impl AsyncRead for LeasedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}
impl AsyncWrite for LeasedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
