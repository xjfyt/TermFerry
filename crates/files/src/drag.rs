//! Promote a drag only after the pointer leaves the window. Ordinary drops
//! between panes keep using the existing queue and conflict resolution.
use super::*;
use crate::{fs::Stamp, view::DragFile};
use anyhow::{Context as _, Result, ensure};
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
pub(super) use linux::Staged;

pub(super) struct Activity {
    pub label: String,
    pub cancel: CancellationToken,
}
impl Drop for Activity {
    fn drop(&mut self) {
        self.cancel.cancel()
    }
}

struct Export {
    source: DragFile,
    stamp: Stamp,
    session: Session,
    run: Run,
    finished: oneshot::Sender<Result<()>>,
    #[cfg(not(target_os = "linux"))]
    runtime: tokio::runtime::Handle,
}

impl Export {
    async fn download(&self, folder: &Path) -> Result<PathBuf> {
        let sftp = self.session.sftp().await?;
        materialize(&self.run, &sftp, &self.source, self.stamp, folder).await
    }
}

// The staging folder must be new, private and empty. Do not publish partial
// trees, skipped links or destinations containing conflicting server names.
pub(super) async fn materialize(
    run: &Run,
    sftp: &russh_sftp::client::SftpSession,
    source: &DragFile,
    stamp: Stamp,
    folder: &Path,
) -> Result<PathBuf> {
    ensure!(
        source.side == Side::Remote && matches!(stamp.kind, Kind::File | Kind::Dir),
        "Invalid drag source"
    );
    let path = Side::Remote.join(&source.folder, &source.name)?;
    ensure!(
        fs::remote_stat(sftp, &path).await? == Some(stamp),
        "Source changed. Refresh and try again."
    );
    let job = Job {
        side: Side::Remote,
        from: source.folder.clone(),
        name: source.name.clone(),
        to: folder
            .to_str()
            .context("Unsupported destination")?
            .to_owned(),
    };
    // Native receivers may wait synchronously for data. Handle conflicts here
    // so materialization never needs to call back into a blocked UI thread.
    let (notify, mut events) = mpsc::channel(8);
    let worker = Run {
        notify,
        cancel: run.cancel.clone(),
    };
    let transfer = worker.transfer(sftp, job);
    tokio::pin!(transfer);
    let result = loop {
        tokio::select! {
            result=&mut transfer=>break result?,
            Some(n)=events.recv()=>match n{
                Notice::Exists{reply,..}=>{let _=reply.send(Decision::Skip);}
                msg=>{let _=run.notify.try_send(msg);}
            }
        }
    };
    ensure!(result.skipped == 0, "Unsupported entries in directory");
    ensure!(!run.cancel.is_cancelled(), "Cancelled");
    Ok(folder.join(&source.name))
}

impl Files {
    fn export_source(&self, drag: &DragFile) -> Option<Stamp> {
        let pane = self.pane(drag.panel);
        if pane.kind() != drag.side
            || pane.picker.stage != Stage::Files
            || pane.serial != drag.serial
            || pane.loading
            || pane.listing.path != drag.folder
            || !fs::safe_name(&drag.name)
        {
            return None;
        }
        pane.listing
            .entries
            .iter()
            .find(|e| e.name == drag.name && matches!(e.meta.kind, Kind::File | Kind::Dir))
            .map(|e| e.meta)
    }

    fn start_export(
        &mut self,
        source: DragFile,
        stamp: Stamp,
        cx: &mut Context<Self>,
    ) -> Option<Export> {
        if self.pane(source.panel).picker.stage != Stage::Files || !self.can_operate() {
            return None;
        }
        let session = self.pane(source.panel).session.clone()?;
        let (notify, mut messages) = mpsc::channel(8);
        let (finished, result) = oneshot::channel::<Result<()>>();
        let cancel = CancellationToken::new();
        self.export = Some(Activity {
            label: format!("{} · {}", self.tr("拖出下载", "Drag out"), source.name),
            cancel: cancel.clone(),
        });
        self.status.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Some(msg) = messages.recv().await {
                match msg {
                    Notice::Progress { name, done, total } => {
                        if this
                            .update(cx, |this, cx| {
                                if let Some(active) = &mut this.export {
                                    active.label = format!(
                                        "{}   {} / {}",
                                        name,
                                        view::size(done),
                                        view::size(total)
                                    );
                                    cx.notify()
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    // No collision is expected inside an empty staging directory.
                    Notice::Exists { reply, .. } => {
                        let _ = reply.send(Decision::Skip);
                    }
                }
            }
            let outcome = result.await;
            let _ = this.update(cx, |this, cx| {
                let cancelled = this.export.take().is_some_and(|e| e.cancel.is_cancelled());
                let complete = matches!(outcome, Ok(Ok(())));
                this.status = match outcome {
                    Err(_) => std::mem::take(&mut this.status),
                    Ok(Err(ref err)) if cancelled && err.to_string() == "Cancelled" => {
                        this.tr("已取消", "Cancelled").into()
                    }
                    Ok(Err(err)) => {
                        this.cleanup_failed = true;
                        format!("{} · {err:#}", this.tr("拖出失败", "Export failed"))
                    }
                    Ok(Ok(())) => this.tr("下载完成", "Download complete").into(),
                };
                if complete {
                    this.dismiss_success(cx);
                }
                cx.notify()
            });
        })
        .detach();
        Some(Export {
            session,
            source,
            stamp,
            run: Run { cancel, notify },
            finished,
            #[cfg(not(target_os = "linux"))]
            runtime: tokio::runtime::Handle::current(),
        })
    }

    pub(super) fn payload(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&DragFile, &mut Window, &mut App) -> Option<ExternalDragPayload> + use<> {
        let me = cx.weak_entity();
        move |drag, _, cx| {
            let view = me.upgrade()?;
            let files = view.read(cx);
            let stamp = files.export_source(drag)?;
            let path = match drag.side {
                Side::Local => PathBuf::from(Side::Local.join(&drag.folder, &drag.name).ok()?),
                #[cfg(target_os = "linux")]
                Side::Remote => files.staged.as_ref()?.path_for(drag, stamp)?,
                #[cfg(not(target_os = "linux"))]
                Side::Remote => return None,
            };
            Some(ExternalDragPayload::Files(FileDragPaths::new([(
                path,
                stamp.kind == Kind::Dir,
            )])))
        }
    }

    pub(super) fn drag_out(
        &mut self,
        event: &DragMoveEvent<DragFile>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.event.pressed_button != Some(MouseButton::Left)
            || Bounds::new(Point::default(), w.viewport_size()).contains(&event.event.position)
        {
            return;
        }
        let Some(drag) = event.dragged_item().downcast_ref::<DragFile>() else {
            return;
        };
        let Some(stamp) = self.export_source(drag) else {
            cx.stop_active_drag(w);
            return;
        };
        #[cfg(target_os = "macos")]
        {
            if drag.side == Side::Local {
                return;
            } // GPUI supplies a native file URL.
            cx.stop_active_drag(w);
            if let Some(export) = self.start_export(drag.clone(), stamp, cx)
                && !macos::begin(export)
            {
                self.status = self.tr("无法启动系统拖放", "Could not start drag").into();
                cx.notify();
            }
        }
        #[cfg(target_os = "windows")]
        {
            cx.stop_active_drag(w);
            let export = if drag.side == Side::Remote {
                let Some(x) = self.start_export(drag.clone(), stamp, cx) else {
                    return;
                };
                Some(x)
            } else {
                None
            };
            let drag = drag.clone();
            cx.foreground_executor()
                .spawn(async move {
                    windows::begin(&drag, export);
                })
                .detach();
        }
        #[cfg(target_os = "linux")]
        self.drag_linux(drag, stamp, w, cx);
    }
}
