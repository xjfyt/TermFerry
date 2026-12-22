//! Runs the SFTP v3 codec over a duplex stream. The fixture never binds a
//! network port or interprets a path as a real server path.
use super::{
    fs::{self, Side},
    transfer::{Decision, Job, Notice, Run},
};
use russh_sftp::{client::SftpSession, protocol::*, server};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[::core::prelude::v1::test]
fn accepts_only_single_path_components() {
    for invalid in [
        "",
        "..",
        ".",
        "../test",
        "/etc",
        r"..\file",
        "file\0.txt",
        "a\nb",
    ] {
        assert!(!fs::safe_name(invalid));
        assert!(Side::Local.join(".", invalid).is_err());
    }
    assert_eq!(
        Side::Remote.join("/", "我的 测试.txt").unwrap(),
        "/我的 测试.txt"
    );
    assert_eq!(Side::Remote.parent("/one"), "/");
    assert_eq!(Side::Remote.parent("/one/two"), "/one");
}

#[cfg(unix)]
#[tokio::test]
async fn local_listing_rejects_lossy_names_and_distinguishes_symlinks() {
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let root = tempfile::tempdir().unwrap();
    let invalid = std::ffi::OsStr::from_bytes(b"a\xff");
    assert!(invalid.to_str().is_none());
    let skipped = match std::fs::write(root.path().join(invalid), b"") {
        Ok(()) => 1,
        // APFS rejects the name at creation time (EILSEQ).
        #[cfg(target_os = "macos")]
        Err(e) if e.raw_os_error() == Some(92) => 0,
        Err(e) => panic!("cannot prepare file listing: {e}"),
    };
    std::fs::write(root.path().join("a�"), b"").unwrap();
    symlink(root.path(), root.path().join("cycle")).unwrap();
    let listing = fs::list(None, root.path().to_str().unwrap().into())
        .await
        .unwrap();
    assert_eq!(listing.skipped, skipped);
    assert_eq!(listing.entries.len(), 2);
    assert!(
        listing
            .entries
            .iter()
            .any(|e| e.meta.kind == fs::Kind::Link)
    );
}

type Storage = Arc<Mutex<BTreeMap<Vec<u8>, Vec<u8>>>>;
struct Memory {
    storage: Storage,
    cancel_on_write: Option<CancellationToken>,
}
fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}
impl server::Handler for Memory {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let mut files = self.storage.lock().unwrap();
        if flags.contains(OpenFlags::CREATE) {
            assert!(flags.contains(OpenFlags::EXCLUDE));
            if files.contains_key(path.as_bytes()) {
                return Err(StatusCode::Failure);
            }
            files.insert(path.as_bytes().to_vec(), Vec::new());
        } else if !files.contains_key(path.as_bytes()) {
            return Err(StatusCode::NoSuchFile);
        }
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }
    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let mut files = self.storage.lock().unwrap();
        let dest = files
            .get_mut(handle.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        if offset != dest.len() as u64 {
            return Err(StatusCode::Failure);
        }
        dest.extend_from_slice(&data);
        if let Some(c) = self.cancel_on_write.take() {
            c.cancel()
        }
        Ok(ok(id))
    }
    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let files = self.storage.lock().unwrap();
        let src = files.get(handle.as_bytes()).ok_or(StatusCode::NoSuchFile)?;
        let start = offset as usize;
        if start >= src.len() {
            return Err(StatusCode::Eof);
        }
        Ok(Data {
            id,
            data: src[start..src.len().min(start + len as usize)].to_vec(),
        })
    }
    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let files = self.storage.lock().unwrap();
        let src = files.get(path.as_bytes()).ok_or(StatusCode::NoSuchFile)?;
        let mut attrs = FileAttributes::empty();
        attrs.size = Some(src.len() as u64);
        attrs.set_regular(true);
        Ok(Attrs { id, attrs })
    }
    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, StatusCode> {
        self.lstat(id, handle.into_bytes().into()).await
    }
    async fn setstat(
        &mut self,
        id: u32,
        _: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        self.storage
            .lock()
            .unwrap()
            .remove(path.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        Ok(ok(id))
    }
    async fn rename(
        &mut self,
        id: u32,
        old: SftpString,
        new: SftpString,
    ) -> Result<Status, StatusCode> {
        let mut files = self.storage.lock().unwrap();
        if files.contains_key(new.as_bytes()) {
            return Err(StatusCode::Failure);
        }
        let data = files.remove(old.as_bytes()).ok_or(StatusCode::NoSuchFile)?;
        files.insert(new.into_bytes(), data);
        Ok(ok(id))
    }
}

async fn fixture(cancel_on_write: Option<CancellationToken>) -> (SftpSession, Storage) {
    let storage = Storage::default();
    let (c, s) = tokio::io::duplex(256 * 1024);
    server::run(
        s,
        Memory {
            storage: storage.clone(),
            cancel_on_write,
        },
    )
    .await;
    (SftpSession::new(c).await.unwrap(), storage)
}

#[tokio::test]
async fn sftp_binary_roundtrip_conflicts_and_non_atomic_server() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().to_str().unwrap();
    let (s, files) = fixture(None).await;
    let (notify, mut messages) = mpsc::channel(8);
    let worker = Run {
        notify,
        cancel: CancellationToken::new(),
    };
    let payload = (0..700_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    let name = "中文 示例.dat";
    let upload = Job {
        side: Side::Local,
        from: dir.into(),
        name: name.into(),
        to: "/".into(),
    };
    let download = Job {
        side: Side::Remote,
        from: "/".into(),
        name: name.into(),
        to: dir.into(),
    };
    std::fs::write(temp.path().join(name), &payload).unwrap();
    let stats = worker.transfer(&s, upload.clone()).await.unwrap();
    assert_eq!(stats.bytes, payload.len() as u64);
    std::fs::write(temp.path().join(name), b"preserve").unwrap();
    let decisions = tokio::spawn(async move {
        let mut choices = vec![Decision::Replace, Decision::Both];
        while let Some(event) = messages.recv().await {
            if let Notice::Exists { replace, reply, .. } = event {
                assert!(replace);
                assert!(reply.send(choices.pop().unwrap()).is_ok());
            }
        }
        assert!(choices.is_empty());
    });
    worker.transfer(&s, download).await.unwrap();
    assert_eq!(std::fs::read(temp.path().join(name)).unwrap(), b"preserve");
    assert_eq!(
        std::fs::read(temp.path().join("中文 示例 (1).dat")).unwrap(),
        payload
    );
    // No POSIX rename extension. A requested replacement cannot destroy the old file.
    assert!(worker.transfer(&s, upload).await.is_err());
    drop(worker);
    decisions.await.unwrap();
    let files = files.lock().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files.get(format!("/{name}").as_bytes()), Some(&payload));
}

#[tokio::test]
async fn remote_partial_is_removed_on_cancel() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("payload"), vec![9; 1_048_576]).unwrap();
    let cancel = CancellationToken::new();
    let (s, storage) = fixture(Some(cancel.clone())).await;
    let (notify, _messages) = mpsc::channel(8);
    let run = Run { notify, cancel };
    let job = Job {
        side: Side::Local,
        from: temp.path().to_str().unwrap().into(),
        to: "/".into(),
        name: "payload".into(),
    };
    assert!(run.transfer(&s, job).await.is_err());
    assert!(run.cancel.is_cancelled());
    assert!(storage.lock().unwrap().is_empty());
}

#[tokio::test]
async fn drag_export_checks_stamp_cancellation_and_never_overwrites() {
    use super::{drag::materialize, view::DragFile};
    let (s, storage) = fixture(None).await;
    let name = "目录 示例.txt";
    let path = format!("/{name}");
    let src = DragFile {
        side: Side::Remote,
        folder: "/".into(),
        name: name.into(),
        serial: 4,
    };
    let key = path.as_bytes().to_vec();
    storage
        .lock()
        .unwrap()
        .insert(key.clone(), b"data".to_vec());
    let stamp = fs::remote_stat(&s, &path).await.unwrap().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (notify, _rx) = mpsc::channel(1);
    let run = Run {
        notify,
        cancel: CancellationToken::new(),
    };
    let dest = materialize(&run, &s, &src, stamp, folder.path())
        .await
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"data");
    std::fs::write(&dest, b"original").unwrap();
    assert!(
        materialize(&run, &s, &src, stamp, folder.path())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"original");
    std::fs::remove_file(&dest).unwrap();
    storage.lock().unwrap().insert(key, b"changed".to_vec());
    assert!(
        materialize(&run, &s, &src, stamp, folder.path())
            .await
            .is_err()
    );
    let current = fs::remote_stat(&s, &path).await.unwrap().unwrap();
    run.cancel.cancel();
    assert!(
        materialize(&run, &s, &src, current, folder.path())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}
