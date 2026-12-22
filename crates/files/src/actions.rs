//! A pending action is bound to the exact selection and directory generation.
//! Never launch an app from transfer completion, drag events or double clicks.
use super::*;
use anyhow::{Result, ensure};

pub(super) struct Prompt {
    pub side: Side,
    pub name: String,
    pub delete: bool,
    serial: usize,
    expected: fs::Stamp,
    path: String,
}

impl Files {
    pub fn apply_preferences(&mut self, p: &termferry_model::Preferences, cx: &mut Context<Self>) {
        self.zh = p.zh;
        self.confirm_delete = p.confirm_delete;
        self.associations = p.associations.clone();
        self.prompt = None;
        if self.show_hidden != p.show_hidden {
            self.toggle_hidden(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.show_hidden = !self.show_hidden;
        self.local.selected = None;
        self.remote.selected = None;
        self.prompt = None;
        cx.notify();
    }

    pub(super) fn ask(
        &mut self,
        side: Side,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        if pane.loading || self.busy() || self.retry.is_some() {
            return;
        }
        let Some(e) = pane.selected.and_then(|idx| pane.listing.entries.get(idx)) else {
            return;
        };
        if !matches!(e.meta.kind, Kind::Dir | Kind::File)
            || (!delete && (side != Side::Local || e.meta.kind != Kind::File))
        {
            return;
        }
        let Ok(path) = side.join(&pane.listing.path, &e.name) else {
            return;
        };
        let app = if delete {
            String::new()
        } else {
            Path::new(&e.name)
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(|ext| {
                    let key = ext.to_lowercase();
                    self.associations
                        .get(&key)
                        .or_else(|| self.associations.get(&format!(".{key}")))
                })
                .cloned()
                .unwrap_or_default()
        };
        self.prompt = Some(Prompt {
            side,
            delete,
            name: e.name.clone(),
            serial: pane.serial,
            expected: e.meta,
            path,
        });
        self.mkdir = None;
        self.pane_mut(side).error = None;
        self.answer.update(cx, |field, cx| {
            field.set_value(app, window, cx);
            if !delete || self.confirm_delete {
                field.focus(window, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.retry.is_some() {
            return;
        }
        let Some(p) = self.prompt.as_ref() else {
            return;
        };
        let side = p.side;
        let pane = self.pane(side);
        if p.serial != pane.serial
            || pane.loading
            || pane
                .selected
                .and_then(|idx| pane.listing.entries.get(idx))
                .is_none_or(|e| e.name != p.name || e.meta != p.expected)
        {
            self.prompt = None;
            cx.notify();
            return;
        }
        let answer = self.answer.read(cx).value().to_string();
        if p.delete && self.confirm_delete && p.name != answer {
            self.pane_mut(side).error = Some(
                self.tr(
                    "文件名不匹配，未删除",
                    "Name does not match. Nothing deleted.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(p) = self.prompt.take() else { return };
        let serial = p.serial;
        let session = self.session.clone();
        let delete = p.delete;
        self.working = true;
        self.status = self.tr("正在处理…", "Working…").into();
        self.pane_mut(side).error = None;
        let task = tokio::spawn(p.perform(session, answer));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            _ = cx.update(|window, cx| {
                this.update(cx, |this, cx| {
                    this.working = false;
                    let success = result.is_ok();
                    this.cleanup_failed |= !success;
                    match result {
                        Ok(()) if delete => {
                            this.status = this.tr("已删除", "Deleted").into();
                            if serial == this.pane(side).serial {
                                this.reload(side, window, cx);
                            }
                        }
                        Ok(()) => {
                            this.status = this.tr("已请求打开文件", "Open request sent").into()
                        }
                        Err(e) => {
                            this.status =
                                format!("{} · {e:#}", this.tr("操作失败", "Action failed"));
                        }
                    }
                    if success {
                        this.dismiss_success(cx);
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
}

impl Prompt {
    async fn perform(self, session: Option<Session>, app: String) -> Result<()> {
        let path = self.path;
        let dir = self.expected.kind == Kind::Dir;
        ensure!(
            dir || self.expected.kind == Kind::File,
            "Unsupported file type"
        );
        if self.side == Side::Remote {
            ensure!(self.delete, "Download the file first");
            let session = session.ok_or_else(|| anyhow::anyhow!("Disconnected"))?;
            let sftp = session.sftp().await?;
            ensure!(
                fs::remote_stat(&sftp, &path).await? == Some(self.expected),
                "Remote item changed. Refresh first."
            );
            if dir {
                sftp.remove_dir(path.as_str()).await?;
            } else {
                sftp.remove_file(path.as_str()).await?;
            }
        } else {
            ensure!(
                fs::local_stat(&path).await? == Some(self.expected),
                "Local item changed. Refresh first."
            );
            if !self.delete {
                ensure!(!dir, "Only regular files can be opened");
                tokio::task::spawn_blocking(move || open_with(&app, &path)).await??;
            } else if dir {
                tokio::fs::remove_dir(path).await?;
            } else {
                tokio::fs::remove_file(path).await?;
            }
        }
        Ok(())
    }
}

fn open_with(app: &str, file: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let app = Path::new(app.trim());
    let file = Path::new(file);
    ensure!(
        app.is_absolute() && file.is_absolute(),
        "Enter the full application path"
    );
    let exe = app.canonicalize()?;
    ensure!(file.canonicalize()? != exe, "Choose a separate viewer");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata()?;
        let a = exe.metadata()?;
        ensure!(
            a.dev() != m.dev() || a.ino() != m.ino(),
            "Choose a separate viewer"
        );
        ensure!(m.mode() & 0o111 == 0, "Executable files cannot be opened");
    }
    #[cfg(windows)]
    ensure!(
        exe.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "Select an .exe application"
    );
    #[cfg(target_os = "macos")]
    let mut command = if exe
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    {
        let mut launcher = Command::new("/usr/bin/open");
        launcher.arg("-a").arg(exe);
        launcher
    } else {
        Command::new(exe)
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new(exe);
    // The file is one absolute argument. No shell, interpreter fallback or OS
    // default handler. The only executable is the explicitly confirmed app.
    let mut child = command
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod safety {
    use super::{Prompt, Side, fs, open_with};

    async fn request(path: &std::path::Path) -> Prompt {
        let path = path.to_str().unwrap().to_owned();
        Prompt {
            side: Side::Local,
            name: String::new(),
            delete: true,
            serial: 1,
            expected: fs::local_stat(&path).await.unwrap().unwrap(),
            path,
        }
    }

    #[tokio::test]
    async fn deletion_rejects_changed_items_and_never_recurses() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join(".hidden");
        std::fs::write(&file, b"first").unwrap();
        let stale = request(&file).await;
        std::fs::write(&file, b"replacement").unwrap();
        assert!(stale.perform(None, String::new()).await.is_err());
        assert!(
            request(&dir)
                .await
                .perform(None, String::new())
                .await
                .is_err()
        );
        let listing = fs::list(None, dir.to_str().unwrap().into()).await.unwrap();
        assert!(listing.entries[0].hidden);
        assert!(open_with(file.to_str().unwrap(), file.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"replacement");
        request(&file)
            .await
            .perform(None, String::new())
            .await
            .unwrap();
        request(&dir)
            .await
            .perform(None, String::new())
            .await
            .unwrap();
        assert!(!dir.exists());
    }
}
