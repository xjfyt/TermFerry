//! In-process SSH fixture. It never spawns a shell or opens a file on the
//! server. Forward requests are echoed in memory, not connected to any host.
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use russh::{
    Channel, ChannelId,
    keys::{
        PrivateKey,
        ssh_key::{LineEnding, private::Ed25519Keypair},
    },
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use termferry_ssh::{
    Auth as Credential, Config, ConnectFailure, Forward, SessionPool, connect, connect_stream,
    probe,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

fn ephemeral_key() -> PrivateKey {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).unwrap();
    Ed25519Keypair::from_seed(&seed).into()
}

struct Sftp;
impl russh_sftp::server::Handler for Sftp {
    type Error = russh_sftp::protocol::StatusCode;
    fn unimplemented(&self) -> Self::Error {
        Self::Error::OpUnsupported
    }
}

struct JumpTarget;
impl server::Handler for JumpTarget {
    type Error = russh::Error;
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "dest" && password == "test" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
}

struct Echo {
    target: Arc<server::Config>,
    detection_count: Arc<AtomicUsize>,
    attempts: Arc<AtomicUsize>,
    streamed: std::collections::HashSet<ChannelId>,
    channels: HashMap<ChannelId, Channel<Msg>>,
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

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        Ok(match response {
            None => Auth::Partial {
                name: "check".into(),
                instructions: "".into(),
                prompts: vec![("sample".into(), false)].into(),
            },
            Some(mut answer) => {
                if answer.next().as_deref() == Some(&b"ok"[..]) {
                    Auth::Accept
                } else {
                    Auth::reject()
                }
            }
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

    async fn pty_request(
        &mut self,
        ch: ChannelId,
        term: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut Session,
    ) -> Result<(), Self::Error> {
        if term == "vt100" {
            s.data(ch, b"vt100".to_vec())?;
        }
        s.channel_success(ch)
    }

    async fn exec_request(
        &mut self,
        ch: ChannelId,
        command: &[u8],
        s: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.remove(&ch);
        s.channel_success(ch)?;
        if command.starts_with(b"uname -s;") {
            self.detection_count.fetch_add(1, Ordering::SeqCst);
            s.data(ch, b"Linux\nID=al".to_vec())?;
            s.data(ch, b"pine\n".to_vec())?;
        } else if command.starts_with(b"sh -c 'export LC_ALL=C\nfor card") {
            // An oversized response must discard only the optional GPU readings.
            s.data(ch, b"75\n".repeat(350))?;
        } else {
            assert!(command.starts_with(b"sh -c 'export LC_ALL=C"));
            s.data(ch, b"tf-linux\nup 1".to_vec())?;
            s.data(ch, b"2.25\nload 1 2 3\ngpu-ready\ntf-end\n".to_vec())?;
        }
        s.exit_status_request(ch, 0)?;
        s.eof(ch)?;
        s.close(ch)
    }

    async fn shell_request(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), Self::Error> {
        self.channels.remove(&ch);
        s.data(ch, b"ready".to_vec())?;
        s.channel_success(ch)
    }

    async fn data(
        &mut self,
        ch: ChannelId,
        data: &[u8],
        s: &mut Session,
    ) -> Result<(), Self::Error> {
        // Subsystem and direct channels have a stream consumer instead.
        if self.streamed.contains(&ch) || self.channels.contains_key(&ch) {
            return Ok(());
        }
        if data == b"done" {
            s.exit_status_request(ch, 42)?;
            s.eof(ch)?;
            s.close(ch)
        } else {
            s.data(ch, data.to_vec())
        }
    }

    async fn subsystem_request(
        &mut self,
        ch: ChannelId,
        name: &str,
        s: &mut Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(name, "sftp");
        s.channel_success(ch)?;
        let channel = self.channels.remove(&ch).unwrap();
        self.streamed.insert(ch);
        tokio::spawn(russh_sftp::server::run(channel.into_stream(), Sftp));
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        ch: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if host == "destination.invalid" && port == 22 {
            self.streamed.insert(ch.id());
            reply.accept().await;
            let target = self.target.clone();
            tokio::spawn(async move {
                if let Ok(task) = server::run_stream(target, ch.into_stream(), JumpTarget).await {
                    let _ = task.await;
                }
            });
            return Ok(());
        }
        if host == "echo.invalid" && port == 99 {
            self.streamed.insert(ch.id());
            reply.accept().await;
            tokio::spawn(async move {
                let (mut rx, mut tx) = tokio::io::split(ch.into_stream());
                let _ = tokio::io::copy(&mut rx, &mut tx).await;
            });
        }
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        assert_eq!(address, "127.0.0.1");
        *port = 12345;
        Ok(true)
    }
    async fn cancel_tcpip_forward(
        &mut self,
        _: &str,
        port: u32,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        Ok(port == 12345)
    }
}

struct Fixture {
    detection_count: Arc<AtomicUsize>,
    server: tokio::task::JoinHandle<()>,
    addr: SocketAddr,
    attempts: Arc<AtomicUsize>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn fixture() -> (Fixture, Config) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let config = Arc::new(server::Config {
        keys: vec![ephemeral_key()],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    });
    let target = Arc::new(server::Config {
        keys: vec![ephemeral_key()],
        ..Default::default()
    });
    let detection_count = Arc::new(AtomicUsize::new(0));
    let detections = detection_count.clone();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = Echo {
                target: target.clone(),
                detection_count: detections.clone(),
                attempts: count.clone(),
                channels: HashMap::new(),
                streamed: Default::default(),
            };
            let config = config.clone();
            tokio::spawn(async move {
                if let Ok(task) = server::run_stream(config, stream, handler).await {
                    let _ = task.await;
                }
            });
        }
    });
    let fixture = Fixture {
        detection_count,
        addr,
        server,
        attempts,
    };
    let host = addr.ip().to_string();
    let fingerprint = probe(&host, addr.port()).await.unwrap();
    let config = Config {
        host,
        port: addr.port(),
        username: "fixture".to_owned(),
        fingerprint,
        auth: Credential::Password("local-only".into()),
    };
    (fixture, config)
}

#[tokio::test]
async fn untrusted_key_blocks_login_before_authentication() {
    let (fixture, mut config) = fixture().await;
    assert_eq!(fixture.attempts.load(Ordering::SeqCst), 0);
    config.fingerprint = format!("SHA256:{}", "A".repeat(43));
    let error = connect(&config).await.err().unwrap();
    assert_eq!(
        error.downcast_ref::<ConnectFailure>(),
        Some(&ConnectFailure::HostKeyChanged)
    );
    config.fingerprint.clear();
    assert!(connect(&config).await.is_err());
    assert_eq!(fixture.attempts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn pinned_socket_rejection_and_malformed_identity_are_distinct() {
    let (fixture, mut config) = fixture().await;
    config.auth = Credential::Password("rejected".into());
    let socket = TcpStream::connect(fixture.addr).await.unwrap();
    let error = connect_stream(&config, socket).await.err().unwrap();
    assert_eq!(
        error.downcast_ref::<ConnectFailure>(),
        Some(&ConnectFailure::AuthRejected)
    );
    config.auth = Credential::Key {
        private_key: "invalid".into(),
        passphrase: None,
    };
    let socket = TcpStream::connect(fixture.addr).await.unwrap();
    let error = connect_stream(&config, socket).await.err().unwrap();
    assert_eq!(
        error.downcast_ref::<ConnectFailure>(),
        Some(&ConnectFailure::InvalidKey)
    );
    assert_eq!(fixture.attempts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_silent_server_does_not_delay_sixteen_other_terminals() {
    timeout(Duration::from_secs(15), async {
        let pool = SessionPool::default();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mut hosts = Vec::new();
        for _ in 0..16 {
            hosts.push(fixture().await);
        }
        let mut silent = hosts[0].1.clone();
        silent.port = listener.local_addr().unwrap().port();
        let stalled_pool = pool.clone();
        let stalled = tokio::spawn(async move { stalled_pool.acquire("demo", &silent).await });
        let (_socket, _) = listener.accept().await.unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        for (_, config) in &hosts {
            let (pool, config) = (pool.clone(), config.clone());
            tasks.spawn(async move {
                let session = pool.acquire("demo", &config).await.unwrap();
                let mut pty = session.pty(80, 24).await.unwrap();
                assert_eq!(pty.recv().await.unwrap().unwrap(), b"ready");
                (session, pty)
            });
        }
        let mut terminals = Vec::new();
        while let Some(result) = tasks.join_next().await {
            terminals.push(result.unwrap());
        }
        assert_eq!(terminals.len(), 16);
        assert!(!stalled.is_finished());
        stalled.abort();
        for (i, (_, pty)) in terminals.iter_mut().enumerate() {
            let marker = format!("tab-{i}");
            pty.write(marker.as_bytes()).await.unwrap();
            assert_eq!(pty.recv().await.unwrap().unwrap(), marker.as_bytes());
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn matching_host_keys_do_not_require_a_shared_transport() {
    let (_server_a, a) = fixture().await;
    let (_server_b, b) = fixture().await;
    let first = connect(&a).await.unwrap();
    let alias = connect(&a).await.unwrap();
    let other = connect(&b).await.unwrap();
    assert!(!first.same_transport(&alias));
    assert!(first.same_host_key(&alias));
    assert!(!first.same_host_key(&other));
}

#[tokio::test]
async fn shared_channels_keep_the_first_frame_and_do_not_close_each_other() {
    timeout(Duration::from_secs(15), async {
        let (fixture, config) = fixture().await;
        let pool = SessionPool::default();
        let (left, right) =
            tokio::join!(pool.acquire("a:1", &config), pool.acquire("a:1", &config));
        let left = left.unwrap();
        let right = right.unwrap();
        assert!(left.same_transport(&right));
        let mut a = left.pty(80, 24).await.unwrap();
        let mut b = right.pty(80, 24).await.unwrap();
        assert_eq!(a.recv().await.unwrap().unwrap(), b"ready");
        assert_eq!(b.recv().await.unwrap().unwrap(), b"ready");
        a.close().await.unwrap();
        let files = pool
            .acquire("a:1", &config)
            .await
            .unwrap()
            .sftp()
            .await
            .unwrap();
        files.close().await.unwrap();
        assert_eq!(fixture.attempts.load(Ordering::SeqCst), 1);
        b.resize(120, 40).await.unwrap();
        assert!(b.resize(0, 10).await.is_err());
        b.write("测试".as_bytes()).await.unwrap();
        assert_eq!(b.recv().await.unwrap().unwrap(), "测试".as_bytes());
        b.write(b"done").await.unwrap();
        assert_eq!(b.recv().await.unwrap(), None);
        assert_eq!(b.exit_status(), Some(42));
        let _different = pool.acquire("a:2", &config).await.unwrap();
        assert_eq!(fixture.attempts.load(Ordering::SeqCst), 2);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn interactive_and_key_auth_use_the_pinned_endpoint() {
    let (fixture, mut config) = fixture().await;
    config.auth = Credential::KeyboardInteractive(Arc::new(|challenge| {
        assert_eq!(challenge.prompts, vec![("sample".to_string(), false)]);
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(vec!["ok".to_owned()]).unwrap();
        rx
    }));
    let session = connect(&config).await.unwrap();
    session.disconnect().await.unwrap();
    config.host = "must-not-be-resolved.invalid".into();
    config.auth = Credential::Key {
        private_key: ephemeral_key()
            .to_openssh(LineEnding::LF)
            .unwrap()
            .to_string(),
        passphrase: None,
    };
    let socket = TcpStream::connect(fixture.addr).await.unwrap();
    let session = connect_stream(&config, socket).await.unwrap();
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn tunnel_lifecycle_and_local_stream() {
    timeout(Duration::from_secs(15), async {
        let (_fixture, config) = fixture().await;
        let session = connect(&config).await.unwrap();
        let bind = "127.0.0.1:0".parse().unwrap();
        let local = session
            .forward(Forward::Local {
                bind,
                host: "echo.invalid".into(),
                port: 99,
            })
            .await
            .unwrap();
        let addr = local.addr();
        let mut socket = TcpStream::connect(addr).await.unwrap();
        socket.write_all(b"hello").await.unwrap();
        let mut echo = [0; 5];
        socket.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"hello");
        local.close().await.unwrap();
        assert!(TcpStream::connect(addr).await.is_err());
        let dynamic = session.forward(Forward::Dynamic { bind }).await.unwrap();
        dynamic.close().await.unwrap();
        let remote = session
            .forward(Forward::Remote {
                bind,
                host: "echo.invalid".into(),
                port: 99,
            })
            .await
            .unwrap();
        assert_eq!(remote.addr().port(), 12345);
        remote.close().await.unwrap();
        assert!(
            session
                .forward(Forward::Dynamic {
                    bind: "0.0.0.0:0".parse().unwrap()
                })
                .await
                .is_err()
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn os_detection_is_cached_and_uses_a_separate_non_pty_channel() {
    let (fixture, config) = fixture().await;
    let session = termferry_ssh::connect_with_keepalive(&config, 10)
        .await
        .unwrap();
    assert!(session.pty_with_term(80, 24, "vt100\r").await.is_err());
    let mut pty = session.pty_with_term(80, 24, "vt100").await.unwrap();
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"vt100");
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"ready");
    let (a, b) = tokio::join!(session.detect_os(), session.detect_os());
    assert_eq!(a.as_deref(), Some("alpine"));
    assert_eq!(a, b);
    assert_eq!(fixture.detection_count.load(Ordering::SeqCst), 1);
    pty.write(b"ok").await.unwrap();
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"ok");
}

#[tokio::test]
async fn resource_sampling_keeps_pty_output_separate() {
    let (_fixture, config) = fixture().await;
    let session = connect(&config).await.unwrap();
    let mut pty = session.pty(80, 24).await.unwrap();
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"ready");
    let (sample, echoed) = tokio::join!(session.resource_sample(), pty.write(b"ok"));
    echoed.unwrap();
    let metrics = sample.unwrap().metrics(None);
    assert_eq!(metrics.uptime_secs, Some(12));
    assert_eq!(metrics.gpu_percent, None);
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"ok");
    pty.write(b"still live").await.unwrap();
    assert_eq!(pty.recv().await.unwrap().unwrap(), b"still live");
}

#[tokio::test]
async fn target_key_and_credentials_are_distinct_from_jump() {
    timeout(Duration::from_secs(15), async {
        let (_fixture, config) = fixture().await;
        let jump = connect(&config).await.unwrap();
        let mut dest = Config {
            host: "destination.invalid".into(),
            port: 22,
            username: "dest".into(),
            auth: Credential::Password("test".into()),
            fingerprint: config.fingerprint.clone(),
        };
        let pin = jump.probe_via(&dest.host, dest.port).await.unwrap();
        assert_ne!(pin, config.fingerprint);
        let error = jump.connect_via(&dest, 0).await.err().unwrap();
        assert_eq!(
            error.downcast_ref::<ConnectFailure>(),
            Some(&ConnectFailure::HostKeyChanged)
        );
        dest.fingerprint = pin;
        let connected = jump.connect_via(&dest, 5).await.unwrap();
        drop(jump);
        assert!(!connected.is_closed());
        connected.disconnect().await.unwrap();
    })
    .await
    .unwrap();
}
