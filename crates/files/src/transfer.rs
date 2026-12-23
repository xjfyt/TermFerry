//! Transfers never stream directly to the destination. Cancellation is
//! cooperative: keep the worker alive until its private staging file is gone.
use anyhow::{Context, Result, bail, ensure};
use russh_sftp::{
    client::SftpSession,
    protocol::{FileAttributes, OpenFlags},
};
use std::{path::Path, time::Instant};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, oneshot},
};
use tokio_util::sync::CancellationToken;

use crate::fs::{Kind, Side, Stamp, list, local_stat, remote_stat};

#[derive(Clone, Debug)]
pub struct Job {
    pub side: Side,
    pub from: String,
    pub to: String,
    pub name: String,
}

pub enum Decision {
    Replace,
    Both,
    Skip,
}

pub enum Notice {
    Progress {
        name: String,
        done: u64,
        total: u64,
    },
    Exists {
        name: String,
        replace: bool,
        reply: oneshot::Sender<Decision>,
    },
}

#[derive(Default)]
pub struct Summary {
    pub files: usize,
    pub skipped: usize,
    pub bytes: u64,
}

pub struct Run {
    pub cancel: CancellationToken,
    pub notify: mpsc::Sender<Notice>,
}

impl Run {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.is_cancelled(), "Cancelled");
        Ok(())
    }

    async fn stream(
        &self,
        mut source: impl AsyncRead + Unpin,
        mut target: impl AsyncWrite + Unpin,
        name: &str,
        size: u64,
    ) -> Result<()> {
        let mut copied = 0;
        let mut last = Instant::now();
        let mut buf = vec![0; 64 * 1024];
        let report = |done| {
            let _ = self.notify.try_send(Notice::Progress {
                name: name.into(),
                done,
                total: size,
            });
        };
        report(0);
        loop {
            self.check()?;
            let n = source.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            self.check()?;
            copied += n as u64;
            ensure!(copied <= size, "Source grew during transfer");
            target.write_all(&buf[..n]).await?;
            if last.elapsed().as_millis() >= 85 || copied == size {
                report(copied);
                last = Instant::now();
            }
        }
        ensure!(copied == size, "Source length changed during transfer");
        target.flush().await?;
        self.check()
    }

    // Source and destination are independent. In particular, relaying between
    // two SFTP channels uses the same bounded buffer as an upload or download.
    async fn copy_source(
        &self,
        source: Option<&SftpSession>,
        job: &Job,
        src: Stamp,
        output: &mut (impl AsyncWrite + Unpin),
    ) -> Result<()> {
        let path = job.side.join(&job.from, &job.name)?;
        if let Some(s) = source {
            let mut input = s.open(&path).await?;
            ensure!(
                Stamp::from(input.metadata().await?) == src,
                "Source changed"
            );
            self.stream(&mut input, output, &job.name, src.size).await?;
            input.close().await?;
        } else {
            let input = fs::File::open(&path).await?;
            ensure!(
                Stamp::from(input.metadata().await?) == src,
                "Source changed"
            );
            self.stream(input, output, &job.name, src.size).await?;
        }
        Ok(())
    }

    async fn write_remote(
        &self,
        source: Option<&SftpSession>,
        s: &SftpSession,
        job: &Job,
        src: Stamp,
        dest: &str,
        expected: Option<Stamp>,
    ) -> Result<()> {
        let tmp = Side::Remote.join(
            &job.to,
            &format!(".termferry-{}.part", uuid::Uuid::new_v4()),
        )?;
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(0o600);
        let mut output = s
            .open_with_flags_and_attributes(
                &tmp,
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
                attrs,
            )
            .await?;
        let result = async {
            let written = async {
                self.copy_source(source, job, src, &mut output).await?;
                output.sync_all().await?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            // Drain queued writes before unlinking even on cancellation.
            let closed = output.close().await;
            written?;
            closed?;
            let path = job.side.join(&job.from, &job.name)?;
            ensure!(stat(source, &path).await? == Some(src), "Source changed");
            let uploaded = remote_stat(s, &tmp)
                .await?
                .context("Staging file missing")?;
            ensure!(
                uploaded.kind == Kind::File && uploaded.size == src.size,
                "Unexpected upload size"
            );
            // Only preserve regular permission bits, never set-id bits.
            if let Some(mode) = expected.and_then(|m| m.mode) {
                let mut perms = FileAttributes::empty();
                perms.permissions = Some(mode & 0o777);
                s.set_metadata(&tmp, perms).await?;
            }
            ensure!(
                remote_stat(s, dest).await? == expected,
                "Destination changed"
            );
            self.check()?;
            if expected.is_some() {
                ensure!(
                    s.posix_rename(&tmp, dest).await?,
                    "Atomic replace is not supported. Retry and choose Keep both."
                );
            } else {
                // SFTP v3 RENAME must fail if the new path already exists.
                s.rename(&tmp, dest).await?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if let Err(err) = result {
            if s.remove_file(&tmp).await.is_err() {
                return Err(err).context(format!("Verify remote staging file {tmp}"));
            }
            return Err(err);
        }
        Ok(())
    }

    async fn write_local(
        &self,
        source: Option<&SftpSession>,
        job: &Job,
        src: Stamp,
        dest: &str,
        expected: Option<Stamp>,
    ) -> Result<()> {
        let mut tmp = tempfile::Builder::new()
            .prefix(".termferry-")
            .suffix(".part")
            .tempfile_in(&job.to)?;
        let mut output = fs::File::from_std(tmp.as_file_mut().try_clone()?);
        self.copy_source(source, job, src, &mut output).await?;
        if expected.is_some() {
            let perms = fs::symlink_metadata(dest).await?.permissions();
            #[cfg(unix)]
            let perms = {
                use std::os::unix::fs::PermissionsExt;
                std::fs::Permissions::from_mode(perms.mode() & 0o777)
            };
            output.set_permissions(perms).await?;
        }
        output.sync_all().await?;
        drop(output);
        let path = job.side.join(&job.from, &job.name)?;
        ensure!(stat(source, &path).await? == Some(src), "Source changed");
        ensure!(local_stat(dest).await? == expected, "Destination changed");
        self.check()?;
        if expected.is_some() {
            tmp.persist(dest)?;
        } else {
            tmp.persist_noclobber(dest)?;
        }
        Ok(())
    }

    pub async fn transfer(&self, s: &SftpSession, job: Job) -> Result<Summary> {
        match job.side {
            Side::Remote => self.copy_between(Some(s), None, job).await,
            Side::Local => self.copy_between(None, Some(s), job).await,
        }
    }

    pub async fn copy_between(
        &self,
        source: Option<&SftpSession>,
        target: Option<&SftpSession>,
        job: Job,
    ) -> Result<Summary> {
        ensure!(
            (job.side == Side::Remote) == source.is_some(),
            "Missing or unexpected source session"
        );
        let destination = if target.is_some() {
            Side::Remote
        } else {
            Side::Local
        };
        let mut pending = vec![(job, 0usize)];
        let mut summary = Summary::default();
        while let Some((job, depth)) = pending.pop() {
            self.check()?;
            ensure!(depth <= 96, "Directory tree too deep");
            let src_path = job.side.join(&job.from, &job.name)?;
            let src = stat(source, &src_path)
                .await?
                .context("Source no longer exists")?;
            if !matches!(src.kind, Kind::Dir | Kind::File) {
                summary.skipped += 1;
                continue;
            }
            if depth == 0 {
                match (source, target) {
                    (None, None) => {
                        // Resolve aliases, including a destination reached via a
                        // symlink to a subdirectory of the source.
                        let folder = fs::canonicalize(&job.to).await?;
                        ensure!(folder != fs::canonicalize(&job.from).await?, "Same folder");
                        if src.kind == Kind::Dir {
                            ensure!(
                                !folder.starts_with(fs::canonicalize(&src_path).await?),
                                "Cannot copy a folder into itself"
                            );
                        }
                    }
                    (Some(a), Some(b)) if std::ptr::eq(a, b) => {
                        ensure!(job.from != job.to, "Same folder");
                        ensure!(
                            job.to != src_path && !job.to.starts_with(&format!("{src_path}/")),
                            "Cannot copy a folder into itself"
                        );
                    }
                    _ => {}
                }
            }
            let mut dest = destination.join(&job.to, &job.name)?;
            let mut expected = stat(target, &dest).await?;
            if let Some(current) = expected {
                let (reply, answer) = oneshot::channel();
                let replace = src.kind == Kind::File && current.kind == Kind::File;
                self.notify
                    .send(Notice::Exists {
                        name: dest.clone(),
                        replace,
                        reply,
                    })
                    .await
                    .map_err(|_| anyhow::anyhow!("Window closed"))?;
                let decision = tokio::select! {
                    _=self.cancel.cancelled() => bail!("Cancelled"),
                    decision=answer => decision?
                };
                match decision {
                    Decision::Skip => {
                        summary.skipped += 1;
                        continue;
                    }
                    Decision::Replace => ensure!(replace, "Destination type mismatch"),
                    Decision::Both => {
                        let mut index = 1;
                        while expected.is_some() {
                            self.check()?;
                            ensure!(index <= 1000, "Too many copies");
                            dest = destination.join(&job.to, &copy_name(&job.name, index))?;
                            expected = stat(target, &dest).await?;
                            index += 1;
                        }
                    }
                }
            }
            self.check()?;
            if src.kind == Kind::Dir {
                // Never merge into an existing directory or traverse links.
                let entries = list(source, src_path.clone()).await?;
                ensure!(
                    stat(source, &src_path).await? == Some(src),
                    "Directory changed"
                );
                match target {
                    None => fs::create_dir(&dest).await?,
                    Some(s) => s.create_dir(&dest).await?,
                };
                summary.skipped += entries.skipped;
                for e in entries.entries.into_iter().rev() {
                    if matches!(e.meta.kind, Kind::Link | Kind::Other) {
                        summary.skipped += 1;
                        continue;
                    }
                    pending.push((
                        Job {
                            side: job.side,
                            from: src_path.clone(),
                            to: dest.clone(),
                            name: e.name,
                        },
                        depth + 1,
                    ));
                }
                continue;
            }
            match target {
                Some(s) => {
                    self.write_remote(source, s, &job, src, &dest, expected)
                        .await?
                }
                None => self.write_local(source, &job, src, &dest, expected).await?,
            }
            summary.files += 1;
            summary.bytes += src.size;
        }
        Ok(summary)
    }
}

async fn stat(session: Option<&SftpSession>, path: &str) -> Result<Option<Stamp>> {
    match session {
        None => local_stat(path).await,
        Some(s) => remote_stat(s, path).await,
    }
}

fn copy_name(name: &str, n: u32) -> String {
    match Path::new(name).extension().and_then(|x| x.to_str()) {
        Some(ext) => format!("{} ({n}).{ext}", &name[..name.len() - ext.len() - 1]),
        None => format!("{name} ({n})"),
    }
}
