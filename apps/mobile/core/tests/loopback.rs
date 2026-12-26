//! Exercise the mobile ABI with an in-memory SSH echo service and virtual SFTP files.
use std::{
    collections::{HashMap, VecDeque},
    ffi::{CStr, CString},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use russh::{
    Channel, ChannelId,
    keys::{
        HashAlg, PrivateKey,
        ssh_key::{LineEnding, private::Ed25519Keypair},
    },
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode,
};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_request};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

const HOME: &str = "/home/demo";
const PATH: &str = "/home/demo/说明.txt";
const CONTENTS: &str = "会话仍在运行。\n";

fn file_attrs() -> FileAttributes {
    let mut attrs = FileAttributes::empty();
    attrs.set_regular(true);
    attrs.size = Some(CONTENTS.len() as u64);
    attrs
}

#[derive(Default)]
struct Files {
    listed: bool,
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let canonical = match path.to_str().ok() {
            Some("." | HOME) => HOME,
            Some(PATH) => PATH,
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
            Some(PATH) => file_attrs(),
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
            files: vec![File::new("说明.txt", file_attrs())],
        })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        if path != PATH || flags.bits() != OpenFlags::READ.bits() {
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
        if handle.as_bytes() != PATH.as_bytes() || offset >= CONTENTS.len() as u64 {
            return Err(StatusCode::Eof);
        }
        let remaining = &CONTENTS.as_bytes()[offset as usize..];
        Ok(Data {
            id,
            data: remaining[..remaining.len().min(len as usize)].to_vec(),
        })
    }

    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }
}

struct Echo {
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
        _: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(if user == "fixture" {
            Auth::Accept
        } else {
            Auth::reject()
        })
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
        tokio::spawn(russh_sftp::server::run(stream, Files::default()));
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
    let request = CString::new(command.to_string()).unwrap();
    // SAFETY: request lives through the call. Copy the response before freeing it once.
    let response = unsafe {
        let raw = tf_request(request.as_ptr());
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
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = Echo {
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
            "username":"fixture","fingerprint":pin,"password":"","privateKey":key,"passphrase":"",
            "cols":40,"rows":12
        }));
    };
    key_login("invalid", "malformed key");
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"invalid","type":"closed","reason":"key"})
    );
    getrandom::fill(&mut seed).unwrap();
    let identity: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    key_login("second", &identity.to_openssh(LineEnding::LF).unwrap());
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"ready"})
    );
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"output","data":STANDARD.encode("40x12")})
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    submit(json!({"op":"close","id":"shell"}));
    assert_eq!(
        next(&mut pending).await,
        json!({"type":"closed","id":"shell","reason":"closed"})
    );
    submit(json!({"op":"input","id":"second","data":STANDARD.encode("exit")}));
    assert_eq!(
        next(&mut pending).await,
        json!({"id":"second","type":"closed","reason":"closed"})
    );
    assert!(pending.is_empty());
    assert_eq!(submit(json!({"op":"poll"}))["events"], json!([]));
    server.abort();
}
