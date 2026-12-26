//! Drive metadata changes through the mobile ABI, a real SSH channel and a virtual filesystem.
use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use russh_sftp::protocol::{Attrs, File, FileAttributes, Name, SftpString, Status, StatusCode};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_request};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

#[derive(Clone)]
struct Files(Arc<Mutex<HashMap<String, &'static str>>>);

fn success(id: u32) -> Result<Status, StatusCode> {
    Ok(Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    })
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let path = if path == "/alias" {
            SftpString::from("/demo")
        } else {
            path
        };
        Ok(Name {
            id,
            files: vec![File::dummy(path)],
        })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let mut attrs = FileAttributes::empty();
        match self.0.lock().unwrap().get(path.to_str().unwrap()).copied() {
            Some("dir") => attrs.set_dir(true),
            Some("link") => attrs.set_symlink(true),
            Some(_) => attrs.set_regular(true),
            None => return Err(StatusCode::NoSuchFile),
        }
        Ok(Attrs { id, attrs })
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if attrs.permissions != Some(0o700) {
            return Err(StatusCode::PermissionDenied);
        }
        let mut fs = self.0.lock().unwrap();
        let path = path.into_string().unwrap();
        if fs.contains_key(&path) {
            return Err(StatusCode::Failure);
        }
        fs.insert(path, "dir");
        success(id)
    }

    async fn rename(
        &mut self,
        id: u32,
        from: SftpString,
        to: SftpString,
    ) -> Result<Status, StatusCode> {
        let mut fs = self.0.lock().unwrap();
        let to = to.into_string().unwrap();
        // Publish after the client's LSTAT but before standard v3 RENAME.
        if to == "/demo/race" {
            fs.insert(to.clone(), "other writer");
        }
        if fs.contains_key(&to) {
            return Err(StatusCode::Failure);
        }
        let content = fs
            .remove(from.to_str().unwrap())
            .ok_or(StatusCode::NoSuchFile)?;
        fs.insert(to, content);
        success(id)
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        let mut fs = self.0.lock().unwrap();
        let path = path.to_str().unwrap();
        let prefix = format!("{path}/");
        if fs.get(path) != Some(&"dir") || fs.keys().any(|p| p.starts_with(&prefix)) {
            return Err(StatusCode::Failure);
        }
        fs.remove(path);
        success(id)
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        let mut fs = self.0.lock().unwrap();
        let path = path.to_str().unwrap();
        if fs.get(path) == Some(&"dir") {
            return Err(StatusCode::Failure);
        }
        fs.remove(path).ok_or(StatusCode::NoSuchFile)?;
        success(id)
    }
}

struct Host {
    files: Files,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl server::Handler for Host {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if (user, password) == ("demo", "fixture") {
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
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(name, "sftp");
        let stream = self.channels.remove(&id).unwrap().into_stream();
        session.channel_success(id)?;
        tokio::spawn(russh_sftp::server::run(stream, self.files.clone()));
        Ok(())
    }

    async fn pty_request(
        &mut self,
        id: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(id)
    }
    async fn shell_request(
        &mut self,
        id: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(id)
    }
}

fn submit(msg: &Value) -> Value {
    let request = CString::new(msg.to_string()).unwrap();
    // SAFETY: request is live during the call and the result is copied before freeing.
    let bytes = unsafe {
        let raw = tf_request(request.as_ptr());
        assert!(!raw.is_null());
        let bytes = CStr::from_ptr(raw).to_bytes().to_vec();
        tf_free(raw);
        bytes
    };
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["ok"], true, "{value}");
    value
}

async fn expect(msg: Value, kind: &str, reason: Option<&str>) {
    submit(&msg);
    loop {
        let batch = submit(&json!({"op":"poll"}));
        let events = batch["events"].as_array().unwrap();
        if let [event] = events.as_slice() {
            assert_eq!(event["id"], "shell");
            assert_eq!(event["token"], msg["token"]);
            assert_eq!(event["type"], kind, "{msg}: {event}");
            assert_eq!(event["reason"].as_str(), reason, "{msg}: {event}");
            return;
        }
        assert!(events.is_empty(), "{batch}");
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn metadata_changes_preserve_other_entries() {
    timeout(Duration::from_secs(15), scenario()).await.unwrap();
}

async fn scenario() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let fs = Arc::new(Mutex::new(HashMap::from([
        ("/demo".into(), "dir"),
        ("/demo/file".into(), "original"),
        ("/demo/link".into(), "link"),
        ("/demo/full".into(), "dir"),
        ("/demo/full/hidden".into(), "hidden"),
    ])));
    let host = Host {
        files: Files(fs.clone()),
        channels: HashMap::new(),
    };
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let cfg = server::Config {
            keys: vec![key],
            ..Default::default()
        };
        let _ = server::run_stream(Arc::new(cfg), stream, host)
            .await
            .unwrap()
            .await;
    });
    let connect = json!({
        "op":"connect", "id":"shell", "host":"127.0.0.1", "port":port,
        "username":"demo", "password":"fixture", "fingerprint":pin, "cols":80, "rows":24
    });
    expect(connect, "ready", None).await;
    let cases = [
        ("mkdir", "dir", "/demo/目录", None, None),
        ("mkdir", "dir", "/demo/目录", None, Some("exists")),
        ("mkdir", "dir", "/alias/child", None, Some("unsupported")),
        ("rename", "dir", "/demo/目录", Some("空目录"), None),
        (
            "rename",
            "file",
            "/demo/file",
            Some("空目录"),
            Some("exists"),
        ),
        ("rename", "file", "/demo/file", Some("race"), Some("exists")),
        (
            "rename",
            "file",
            "/demo/file",
            Some("../escape"),
            Some("unsupported"),
        ),
        ("remove", "file", "/demo/link", None, Some("unsupported")),
        (
            "rename",
            "file",
            "/demo/link",
            Some("moved"),
            Some("unsupported"),
        ),
        ("remove", "dir", "/demo/file", None, Some("unsupported")),
        ("remove", "file", "/demo/full", None, Some("unsupported")),
        ("remove", "dir", "/demo/full", None, Some("denied")),
        ("remove", "dir", "/", None, Some("unsupported")),
        ("remove", "dir", "/demo/..", None, Some("unsupported")),
        ("rename", "file", "/demo/file", Some("改名.txt"), None),
    ];
    for (i, (action, kind, path, name, error)) in cases.into_iter().enumerate() {
        let request = json!({
            "op":"manage", "id":"shell", "token":format!("case-{i}"),
            "action":action, "kind":kind, "path":path, "name":name
        });
        let event = if error.is_some() {
            "fileError"
        } else {
            "managed"
        };
        expect(request, event, error).await;
    }
    assert_eq!(fs.lock().unwrap()["/demo/改名.txt"], "original");
    for (kind, path) in [("file", "/demo/改名.txt"), ("dir", "/demo/空目录")] {
        let request = json!({
            "op":"manage", "id":"shell", "token":kind, "action":"remove", "kind":kind, "path":path
        });
        expect(request, "managed", None).await;
    }
    assert_eq!(
        *fs.lock().unwrap(),
        HashMap::from([
            ("/demo".into(), "dir"),
            ("/demo/link".into(), "link"),
            ("/demo/race".into(), "other writer"),
            ("/demo/full".into(), "dir"),
            ("/demo/full/hidden".into(), "hidden"),
        ])
    );
    expect(json!({"op":"close","id":"shell"}), "closed", Some("closed")).await;
    server.abort();
}
