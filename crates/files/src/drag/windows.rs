use super::*;
use std::ffi::{CString, c_char, c_int, c_void};
use std::time::Duration;

unsafe extern "C" {
    fn tf_drag_windows(
        paths: *const *const c_char,
        count: usize,
        ctx: *mut c_void,
        prepare: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    ) -> c_int;
}

struct Request<'a> {
    export: &'a Export,
    folder: &'a Path,
    result: Option<Result<PathBuf>>,
}

unsafe extern "C" fn prepare(context: *mut c_void) -> c_int {
    // The synchronous COM data object calls this once before copying CF_HDROP.
    std::panic::catch_unwind(|| {
        let request = unsafe { &mut *context.cast::<Request<'_>>() };
        let result = request
            .export
            .runtime
            .block_on(request.export.download(request.folder));
        let ok = result.is_ok();
        request.result = Some(result);
        ok as c_int
    })
    .unwrap_or(0)
}

pub(super) fn begin(drag: &DragFile, export: Option<Export>) {
    let Some(export) = export else {
        if let Ok(path) = Side::Local.join(&drag.folder, &drag.name)
            && let Ok(path) = CString::new(path)
        {
            unsafe {
                tf_drag_windows(&path.as_ptr(), 1, std::ptr::null_mut(), None);
            }
        }
        return;
    };
    let outcome = (|| -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix("termferry-drag-")
            .tempdir()?;
        let path = dir.path().join(&drag.name);
        let name = CString::new(path.to_str().context("Invalid destination")?)?;
        let mut request = Request {
            export: &export,
            folder: dir.path(),
            result: None,
        };
        // DoDragDrop owns the modal loop on the STA. The data object detaches
        // the borrowed callback and context before returning, even on failure.
        let code = unsafe {
            tf_drag_windows(
                &name.as_ptr(),
                1,
                (&mut request as *mut Request<'_>).cast(),
                Some(prepare),
            )
        };
        if let Some(result) = request.result {
            result?;
            if code == 1 {
                // Explorer can continue reading a dropped file after DoDragDrop.
                export.runtime.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(600)).await;
                    let _ = tokio::task::spawn_blocking(move || drop(dir)).await;
                });
            }
        }
        if code == 0 {
            export.run.cancel.cancel();
            anyhow::bail!("Cancelled");
        }
        ensure!(code == 1, "Windows drag did not complete");
        Ok(())
    })();
    let _ = export.finished.send(outcome);
}
