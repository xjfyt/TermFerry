use super::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;

unsafe extern "C" {
    fn tf_drag_macos(
        name: *const c_char,
        directory: c_int,
        context: *mut c_void,
        writer: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
        release: unsafe extern "C" fn(*mut c_void),
    ) -> c_int;
    fn tf_publish_macos(from: *const c_char, to: *const c_char) -> c_int;
}

// AppKit takes one Box. takeContext in the provider serializes write vs.
// cancellation, so release always runs once and only after the writer returns.
pub(super) fn begin(export: Export) -> bool {
    let Ok(name) = CString::new(export.source.name.as_str()) else {
        return false;
    };
    let dir = export.stamp.kind == Kind::Dir;
    let context = Box::into_raw(Box::new(Some(export)));
    unsafe { tf_drag_macos(name.as_ptr(), dir as c_int, context.cast(), write, release) != 0 }
}
unsafe extern "C" fn release(context: *mut c_void) {
    let _ = std::panic::catch_unwind(|| {
        drop(unsafe { Box::from_raw(context.cast::<Option<Export>>()) })
    });
}
unsafe extern "C" fn write(context: *mut c_void, target: *const c_char) -> c_int {
    std::panic::catch_unwind(|| {
        let Some(export) = unsafe { &mut *context.cast::<Option<Export>>() }.take() else {
            return 0;
        };
        let bytes = unsafe { CStr::from_ptr(target) }.to_bytes();
        let destination = Path::new(std::ffi::OsStr::from_bytes(bytes));
        let outcome = (|| -> Result<()> {
            ensure!(destination.is_absolute(), "Invalid drop location");
            let parent = destination.parent().context("Missing destination folder")?;
            let stage = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .prefix(".termferry-")
                .tempdir_in(parent)?;
            // Called on the promise's private operation queue, never on AppKit's main thread.
            let path = export.runtime.block_on(export.download(stage.path()))?;
            ensure!(!export.run.cancel.is_cancelled(), "Cancelled");
            publish(&path, destination)
        })();
        let ok = outcome.is_ok();
        let _ = export.finished.send(outcome);
        ok as c_int
    })
    .unwrap_or(0)
}

fn publish(path: &Path, destination: &Path) -> Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let target = CString::new(destination.as_os_str().as_bytes())?;
    // Finder may supply a different final name. Both paths are on one volume.
    if unsafe { tf_publish_macos(path.as_ptr(), target.as_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn finder_rename_is_exclusive_for_files_and_folders() {
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path().join("stage");
        let final_name = temp.path().join("结果 2");
        std::fs::write(&stage, b"incoming").unwrap();
        std::fs::write(&final_name, b"original").unwrap();
        assert!(publish(&stage, &final_name).is_err());
        assert_eq!(std::fs::read(&final_name).unwrap(), b"original");
        let folder = temp.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        publish(&stage, &folder.join("item")).unwrap();
        let dest = temp.path().join("目录");
        publish(&folder, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("item")).unwrap(), b"incoming");
    }
}
