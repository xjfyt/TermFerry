use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::os::unix::fs::PermissionsExt;
use std::{
    ffi::{CString, c_char, c_int},
    sync::Arc,
    time::Duration,
};

unsafe extern "C" {
    fn tf_drag_x11(path: *const c_char) -> c_int;
}

pub(crate) struct Staged {
    source: DragFile,
    stamp: Stamp,
    folder: Arc<tempfile::TempDir>,
}

impl Staged {
    pub(super) fn path_for(&self, drag: &DragFile, stamp: Stamp) -> Option<PathBuf> {
        (drag.side == Side::Remote
            && self.source.panel == drag.panel
            && self.source.serial == drag.serial
            && self.source.folder == drag.folder
            && self.source.name == drag.name
            && stamp == self.stamp)
            .then(|| self.folder.path().join(&drag.name))
    }
}

fn x11(path: PathBuf) {
    if let Ok(name) = CString::new(path.as_os_str().as_encoded_bytes()) {
        tokio::task::spawn_blocking(move || unsafe { tf_drag_x11(name.as_ptr()) });
    }
}

impl Files {
    pub(super) fn drag_linux(
        &mut self,
        drag: &DragFile,
        stamp: Stamp,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wayland = HasWindowHandle::window_handle(&*w)
            .is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)));
        if drag.side == Side::Local {
            if !wayland && let Ok(path) = Side::Local.join(&drag.folder, &drag.name) {
                cx.stop_active_drag(w);
                x11(path.into());
            }
            return;
        }
        if let Some(path) = self.staged.as_ref().and_then(|s| s.path_for(drag, stamp)) {
            if !wayland {
                cx.stop_active_drag(w);
                x11(path);
            }
            return;
        }
        let Some(export) = self.start_export(drag.clone(), stamp, cx) else {
            return;
        };
        // A URI list must point to complete files. Linux compositors cannot
        // consume a Finder-style promise. Start preparing on first exit only.
        cx.stop_active_drag(w);
        let task = tokio::spawn(async move {
            let result = async {
                let folder = Arc::new(
                    tempfile::Builder::new()
                        .permissions(std::fs::Permissions::from_mode(0o700))
                        .prefix("termferry-drag-")
                        .tempdir()?,
                );
                let path = export.download(folder.path()).await?;
                if !wayland {
                    x11(path);
                }
                Ok::<_, anyhow::Error>(Staged {
                    folder,
                    source: export.source.clone(),
                    stamp,
                })
            }
            .await;
            match result {
                Err(e) => {
                    let _ = export.finished.send(Err(e));
                    None
                }
                Ok(s) => Some(s),
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(stage)) = task.await else { return };
            let folder = Arc::clone(&stage.folder);
            let _ = this.update(cx, |this, cx| {
                this.staged = Some(stage);
                this.status = this
                    .tr(
                        "文件已备好，可再次拖到文件管理器",
                        "File ready — drag to your file manager again",
                    )
                    .into();
                cx.notify();
            });
            cx.background_executor()
                .timer(Duration::from_secs(600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .staged
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.folder, &folder))
                {
                    this.staged = None;
                }
            });
            tokio::task::spawn_blocking(move || drop(folder));
        })
        .detach();
    }
}
