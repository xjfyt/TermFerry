//! Exercise the mobile ABI with an in-memory SSH echo service and virtual SFTP files.
use std::{
    collections::{HashMap, VecDeque},
    ffi::{CStr, CString, c_char},
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode,
};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_identity, tf_request};
use tokio::{
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};

const HOME: &str = "/home/demo";
const PATH: &str = "/home/demo/说明.txt";
const CONTENTS: &str = "会话仍在运行。\n";
const BINARY: &str = "/home/demo/上传.bin";
const PAUSED: &str = "/home/demo/中途.bin";
const RACE: &str = "/home/demo/竞争.bin";
const EMPTY: &str = "/home/demo/空.bin";

fn file_attrs(len: usize) -> FileAttributes {
    let mut attrs = FileAttributes::empty();
    attrs.set_regular(true);
    attrs.size = Some(len as u64);
    attrs
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}

// Channels share one virtual directory. Stall one request at a deterministic
// point so cancellation does not depend on network timing or sleeps.
#[derive(Default)]
struct Remote {
    files: HashMap<String, Vec<u8>>,
    writes: usize,
    pause: Option<oneshot::Sender<oneshot::Sender<()>>>,
}

struct Files {
    remote: Arc<Mutex<Remote>>,
    listed: bool,
}

impl Files {
    async fn pause_if_requested(&self) {
        let pause = self.remote.lock().unwrap().pause.take();
        if let Some(started) = pause {
            let (resume, wait) = oneshot::channel();
            let _ = started.send(resume);
            let _ = wait.await;
        }
    }
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let canonical = match path.to_str().ok() {
            Some("." | HOME) => HOME,
            Some(p) if self.remote.lock().unwrap().files.contains_key(p) => p,
            Some("/stall") => return std::future::pending().await,
            _ => return Err(StatusCode::PermissionDenied),
        };
        Ok(Name {
            id,
            files: vec![File::dummy(canonical)],
        })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let attrs = match path.to_str().ok() {
            Some("." | HOME) => FileAttributes::dummy(),
            Some(p) if p.starts_with("/home/demo/") => {
                let remote = self.remote.lock().unwrap();
                file_attrs(remote.files.get(p).ok_or(StatusCode::NoSuchFile)?.len())
            }
            _ => return Err(StatusCode::PermissionDenied),
        };
        Ok(Attrs { id, attrs })
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        if path != HOME {
            return Err(StatusCode::PermissionDenied);
        }
        self.listed = false;
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        if handle.as_bytes() != HOME.as_bytes() || self.listed {
            return Err(StatusCode::Eof);
        }
        self.listed = true;
        Ok(Name {
            id,
            files: vec![File::new("说明.txt", file_attrs(CONTENTS.len()))],
        })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let name = path.to_str().map_err(|_| StatusCode::BadMessage)?;
        let mut remote = self.remote.lock().unwrap();
        if flags.contains(OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE) {
            // Only an exclusive sibling temp file may be opened for writing.
            if name.rsplit_once('/').map(|(p, _)| p) != Some(HOME)
                || matches!(name, PATH | BINARY | PAUSED | RACE | EMPTY)
                || remote.files.contains_key(name)
            {
                return Err(StatusCode::Failure);
            }
            remote.files.insert(name.into(), Vec::new());
        } else if flags.bits() != OpenFlags::READ.bits() || !remote.files.contains_key(name) {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, StatusCode> {
        self.lstat(id, handle.into_bytes().into()).await
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        if offset > 0 {
            self.pause_if_requested().await;
        }
        let remote = self.remote.lock().unwrap();
        let name = std::str::from_utf8(handle.as_bytes()).unwrap();
        let data = remote.files.get(name).ok_or(StatusCode::NoSuchFile)?;
        if offset >= data.len() as u64 {
            return Err(StatusCode::Eof);
        }
        let remaining = &data[offset as usize..];
        Ok(Data {
            id,
            data: remaining[..remaining.len().min(len as usize).min(8191)].to_vec(),
        })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let name = std::str::from_utf8(handle.as_bytes()).unwrap();
        {
            let mut remote = self.remote.lock().unwrap();
            let file = remote.files.get_mut(name).ok_or(StatusCode::NoSuchFile)?;
            if offset != file.len() as u64 {
                return Err(StatusCode::Failure);
            }
            file.extend_from_slice(&data);
            remote.writes += 1;
        }
        self.pause_if_requested().await;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        from: SftpString,
        to: SftpString,
    ) -> Result<Status, StatusCode> {
        let mut remote = self.remote.lock().unwrap();
        let name = to.into_string().unwrap();
        if remote.files.contains_key(&name) {
            return Err(StatusCode::Failure);
        }
        let file = remote
            .files
            .remove(from.to_str().unwrap())
            .ok_or(StatusCode::NoSuchFile)?;
        remote.files.insert(name, file);
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        self.remote
            .lock()
            .unwrap()
            .files
            .remove(path.to_str().unwrap())
            .ok_or(StatusCode::NoSuchFile)?;
        Ok(ok(id))
    }

    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
}

struct Echo {
    authorized_key: String,
    remote: Arc<Mutex<Remote>>,
    attempts: Arc<AtomicUsize>,
    pending: HashMap<ChannelId, Channel<Msg>>,
    shell: Option<ChannelId>,
}

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        Ok(if user == "fixture" && password == "local-only" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(
            if user == "fixture" && key.public_key.to_openssh().unwrap() == self.authorized_key {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.pending.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(name, "sftp");
        let stream = self.pending.remove(&channel).unwrap().into_stream();
        session.channel_success(channel)?;
        let files = Files {
            remote: self.remote.clone(),
            listed: false,
        };
        tokio::spawn(russh_sftp::server::run(stream, files));
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // Early output must reach the bridge after the ready event.
        session.data(channel, format!("{cols}x{rows}").into_bytes())?;
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.pending.remove(&channel);
        self.shell = Some(channel);
        session.channel_success(channel)
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, format!("{cols}x{rows}").into_bytes())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        bytes: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if Some(channel) != self.shell {
            return Ok(());
        }
        if bytes == b"exit" {
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)
        } else {
            session.data(channel, bytes.to_vec())
        }
    }
}

fn submit(command: Value) -> Value {
    invoke(tf_request, command)
}

fn invoke(entry: unsafe extern "C" fn(*const c_char) -> *mut c_char, command: Value) -> Value {
    let request = CString::new(command.to_string()).unwrap();
    // SAFETY: request lives through the call. Copy the response before freeing it once.
    let response = unsafe {
        let raw = entry(request.as_ptr());
        assert!(!raw.is_null());
        let bytes = CStr::from_ptr(raw).to_bytes().to_vec();
        tf_free(raw);
        bytes
    };
    let value: Value = serde_json::from_slice(&response).unwrap();
    assert_eq!(value["ok"], true, "{value}");
    value
}

async fn next(pending: &mut VecDeque<Value>) -> Value {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(event) = pending.pop_front() {
                return event;
            }
            let batch = submit(json!({"op":"poll"}));
            pending.extend(batch["events"].as_array().unwrap().iter().cloned());
            if pending.is_empty() {
                sleep(Duration::from_millis(5)).await;
            }
        }
    })
    .await
    .expect("waiting for mobile SSH event")
}

async fn transfer_result(pending: &mut VecDeque<Value>, token: &str) -> Value {
    let mut last = 0;
    loop {
        let event = next(pending).await;
        assert_eq!(event["id"], "shell", "{event}");
        assert_eq!(event["token"], token, "{event}");
        if event["type"] != "progress" {
            return event;
        }
        let bytes = event["bytes"].as_u64().unwrap();
        assert!(last <= bytes && bytes <= event["total"].as_u64().unwrap());
        last = bytes;
    }
}

async fn pause_upload(
    pending: &mut VecDeque<Value>,
    remote: &Mutex<Remote>,
    token: &str,
    path: &str,
    input: &Path,
) -> oneshot::Sender<()> {
    let (started, blocked) = oneshot::channel();
    let before = {
        let mut state = remote.lock().unwrap();
        state.pause = Some(started);
        state.files.len()
    };
    submit(json!({"op":"upload","id":"shell","token":token,"path":path,"local":input}));
    let resume = timeout(Duration::from_secs(5), blocked)
        .await
        .expect("waiting for a staged write")
        .unwrap();
    {
        let state = remote.lock().unwrap();
        assert_eq!(state.files.len(), before + 1);
        assert!(!state.files.contains_key(path));
    }
    let total = fs::metadata(input).unwrap().len();
    assert_eq!(
        next(pending).await,
        json!({"type":"progress","id":"shell","token":token,"bytes":0,"total":total})
    );
    resume
}

async fn expect_files(remote: &Mutex<Remote>, names: &[&str]) {
    timeout(Duration::from_secs(5), async {
        while remote.lock().unwrap().files.len() != names.len() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("removing staged upload");
    let state = remote.lock().unwrap();
    for name in names {
        assert!(state.files.contains_key(*name), "missing {name}");
    }
}

async fn check_transfers(pending: &mut VecDeque<Value>, remote: &Mutex<Remote>) {
    let staging = tempfile::tempdir().unwrap();
    let input = staging.path().join("源.bin");
    let output = staging.path().join("目标.bin");
    let data: Vec<u8> = (0..=255).cycle().take(270_001).collect();
    fs::write(&input, &data).unwrap();
    let upload = |token: &str, path: &str| {
        submit(json!({"op":"upload","id":"shell","token":token,"path":path,"local":input}));
    };
    let completed = |token: &str| json!({"type":"transferred","id":"shell","token":token,"bytes":data.len(),"total":data.len()});
    upload("put", BINARY);
    assert_eq!(transfer_result(pending, "put").await, completed("put"));
    {
        let state = remote.lock().unwrap();
        assert!(state.writes > 1);
        assert_eq!(state.files[BINARY], data);
    }
    submit(json!({"op":"download","id":"shell","token":"get","path":BINARY,"local":output}));
    assert_eq!(transfer_result(pending, "get").await, completed("get"));
    assert_eq!(fs::read(&output).unwrap(), data);

    // Cancellation during a short read removes even a partially filled
    // cache file. The server need not reply for the cancellation to finish.
    let scratch = tempfile::tempdir().unwrap();
    let partial = scratch.path().join("payload");
    let (started, blocked) = oneshot::channel();
    remote.lock().unwrap().pause = Some(started);
    submit(json!({"op":"download","id":"shell","token":"partial","path":BINARY,"local":partial}));
    let resume = timeout(Duration::from_secs(5), blocked)
        .await
        .unwrap()
        .unwrap();
    assert!(!partial.exists());
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
    submit(json!({"op":"cancel","id":"shell","token":"partial"}));
    assert_eq!(
        transfer_result(pending, "partial").await,
        json!({"type":"fileError","id":"shell","token":"partial","reason":"cancelled"})
    );
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    let _ = resume.send(());

    // Both endpoints must preserve conflicting files with different contents.
    upload("remote-exists", PATH);
    assert_eq!(
        transfer_result(pending, "remote-exists").await["reason"],
        "exists"
    );
    assert_eq!(remote.lock().unwrap().files[PATH], CONTENTS.as_bytes());
    submit(json!({"op":"download","id":"shell","token":"local-exists","path":PATH,"local":output}));
    assert_eq!(
        transfer_result(pending, "local-exists").await,
        json!({"type":"fileError","id":"shell","token":"local-exists","reason":"exists"})
    );
    assert_eq!(fs::read(output).unwrap(), data);

    let resume = pause_upload(pending, remote, "stop", PAUSED, &input).await;
    // The stalled write occupies the transfer slot but leaves the PTY live.
    upload("second", BINARY);
    assert_eq!(
        next(pending).await,
        json!({"type":"fileError","id":"shell","token":"second","reason":"busy"})
    );
    submit(json!({"op":"resize","id":"shell","cols":52,"rows":19}));
    assert_eq!(
        next(pending).await,
        json!({"type":"output","id":"shell","data":STANDARD.encode("52x19")})
    );
    submit(json!({"op":"cancel","id":"shell","token":"stop"}));
    let _ = resume.send(());
    assert_eq!(
        transfer_result(pending, "stop").await,
        json!({"type":"fileError","id":"shell","token":"stop","reason":"cancelled"})
    );
    // A cancelled request publishes neither a target nor a lingering temp file.
    expect_files(remote, &[PATH, BINARY]).await;
    assert_eq!(fs::read(&input).unwrap(), data);

    // A competing client publishes the destination after the first existence check.
    let resume = pause_upload(pending, remote, "race", RACE, &input).await;
    let other = b"another writer";
    remote
        .lock()
        .unwrap()
        .files
        .insert(RACE.into(), other.to_vec());
    resume.send(()).unwrap();
    assert_eq!(
        transfer_result(pending, "race").await,
        json!({"type":"fileError","id":"shell","token":"race","reason":"exists"})
    );
    expect_files(remote, &[PATH, BINARY, RACE]).await;
    assert_eq!(remote.lock().unwrap().files[RACE], other.as_slice());

    fs::File::create(&input)
        .unwrap()
        .set_len(128 * 1024 * 1024 + 1)
        .unwrap();
    upload("large", PAUSED);
    assert_eq!(transfer_result(pending, "large").await["reason"], "limit");
    expect_files(remote, &[PATH, BINARY, RACE]).await;

    fs::write(&input, []).unwrap();
    upload("empty-put", EMPTY);
    assert_eq!(
        transfer_result(pending, "empty-put").await,
        json!({"type":"transferred","id":"shell","token":"empty-put","bytes":0,"total":0})
    );
    assert!(remote.lock().unwrap().files[EMPTY].is_empty());
    let empty = staging.path().join("空.bin");
    submit(json!({"op":"download","id":"shell","token":"empty-get","path":EMPTY,"local":empty}));
    assert_eq!(
        transfer_result(pending, "empty-get").await,
        json!({"type":"transferred","id":"shell","token":"empty-get","bytes":0,"total":0})
    );
    assert!(fs::read(empty).unwrap().is_empty());
}

#[tokio::test]
async fn mobile_abi_checks_trust_before_login_and_resizes_the_same_shell() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).unwrap();
    let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let remote = Arc::new(Mutex::new(Remote {
        files: HashMap::from([(PATH.to_owned(), CONTENTS.as_bytes().to_vec())]),
        ..Remote::default()
    }));
    let directory = remote.clone();
    let identity = invoke(tf_identity, json!({}));
    let authorized_key = identity["publicKey"].as_str().unwrap().to_owned();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = Echo {
                authorized_key: authorized_key.clone(),
                remote: directory.clone(),
                attempts: count.clone(),
                pending: HashMap::new(),
                shell: None,
            };
            let cfg = config.clone();
            tokio::spawn(async move {
                if let Ok(connection) = server::run_stream(cfg, stream, handler).await {
                    let _ = connection.await;
                }
            });
        }
    });

    let mut pending = VecDeque::new();
    submit(json!({"op":"probe","id":"probe","host":"127.0.0.1","port":port}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"fingerprint","id":"probe","fingerprint":pin})
    );
    let connect = |id: &str, fingerprint: &str, password: &str| {
        submit(json!({
            "op":"connect","id":id,"host":"127.0.0.1","port":port,
            "username":"fixture","fingerprint":fingerprint,"password":password,
            "cols":80,"rows":24
        }));
    };
    connect(
        "changed",
        &format!("SHA256:{}", "A".repeat(43)),
        "local-only",
    );
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"closed","id":"changed","reason":"changed"})
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    connect("denied", &pin, "incorrect");
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"closed","id":"denied","reason":"auth"})
    );
    connect("shell", &pin, "local-only");
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"ready","id":"shell"})
    );
    let output = |bytes: &[u8]| json!({"type":"output","id":"shell","data":STANDARD.encode(bytes)});
    assert_eq!(next(&mut pending).await, output(b"80x24"));
    submit(json!({"op":"list","id":"shell","token":"dir-1","path":"."}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"directory","id":"shell","token":"dir-1","path":HOME,"truncated":false,
            "entries":[{"name":"说明.txt","kind":"file","size":CONTENTS.len()}]})
    );
    submit(json!({"op":"preview","id":"shell","token":"file-1","path":PATH}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"preview","id":"shell","token":"file-1","path":PATH,"text":CONTENTS,"truncated":false})
    );
    submit(json!({"op":"preview","id":"shell","token":"denied","path":"/hidden"}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"fileError","id":"shell","token":"denied","reason":"denied"})
    );
    check_transfers(&mut pending, &remote).await;
    // A stalled SFTP channel stays isolated from PTY input and window changes.
    submit(json!({"op":"list","id":"shell","token":"stalled","path":"/stall"}));
    submit(json!({"op":"list","id":"shell","token":"repeat","path":"."}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"fileError","id":"shell","token":"repeat","reason":"busy"})
    );
    let bytes = [0, 255, 0xe4, 0xb8, 0xad, 0xe5, 0x1b];
    submit(json!({"op":"input","id":"shell","data":STANDARD.encode(bytes)}));
    assert_eq!(next(&mut pending).await, output(&bytes));
    submit(json!({"op":"resize","id":"shell","cols":43,"rows":13}));
    assert_eq!(next(&mut pending).await, output(b"43x13"));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    // A failed key should neither fall back to a password nor close the first tab.
    let key_login = |id: &str, key: &str| {
        submit(json!({
            "op":"connect","id":id,"host":"127.0.0.1","port":port,
            "username":"fixture","fingerprint":pin,"privateKey":key,
            "cols":40,"rows":12
        }));
    };
    key_login("invalid", "malformed key");
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"invalid","type":"closed","reason":"key"})
    );
    key_login("second", identity["privateKey"].as_str().unwrap());
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"ready"})
    );
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"output","data":STANDARD.encode("40x12")})
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    // Tab closure acknowledges immediately, while the outstanding write still
    // needs its channel to finish cleanup in the background.
    let staging = tempfile::tempdir().unwrap();
    let input = staging.path().join("关闭.bin");
    fs::write(&input, b"interrupted").unwrap();
    let resume = pause_upload(&mut pending, &remote, "closing", PAUSED, &input).await;
    submit(json!({"op":"close","id":"shell"}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"closed","id":"shell","reason":"closed"})
    );
    let _ = resume.send(());
    expect_files(&remote, &[PATH, BINARY, RACE, EMPTY]).await;
    submit(json!({"op":"input","id":"second","data":STANDARD.encode("exit")}));
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"closed","reason":"closed"})
    );
    assert!(pending.is_empty());
    assert_eq!(submit(json!({"op":"poll"}))["events"], json!([]));
    server.abort();
}
