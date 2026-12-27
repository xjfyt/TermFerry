//! Real SSH transport. All listeners are local and no hostname is resolved.
use std::{
    convert::Infallible,
    ffi::{CStr, CString},
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering},
    },
    time::Duration,
};

use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Bytes, header, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_request};
use tokio::{
    io::{self, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::JoinSet,
    time::{sleep, timeout},
};

#[derive(Default)]
struct Gate {
    delay: AtomicBool,
    deny_stop: AtomicBool,
    held: Notify,
    release: Notify,
    input: Notify,
    remote_port: AtomicU16,
    web_requests: AtomicUsize,
    tls_hello: AtomicBool,
    web_started: Notify,
    web_closed: Notify,
}

impl Gate {
    // Hold only the server-to-client direction. Blocking in the SSH server's
    // handler would also stop it receiving PTY input, defeating the test.
    async fn relay(&self, tcp: TcpStream, stream: io::DuplexStream) {
        let (mut rx, mut tx) = tcp.into_split();
        let (mut out, mut incoming) = io::split(stream);
        let downstream = async {
            let mut buf = [0; 8192];
            while let Ok(n @ 1..) = out.read(&mut buf).await {
                if self.remote_port.load(Ordering::SeqCst) != 0
                    && self.delay.swap(false, Ordering::SeqCst)
                {
                    self.held.notify_one();
                    self.release.notified().await;
                }
                if tx.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            _ = io::copy(&mut rx, &mut incoming) => {},
            _ = downstream => {},
        }
    }

    // The target lives entirely inside an SSH channel. Echo the headers and
    // request target as received, independent of any local URL rewriting.
    async fn serve_web(&self, channel: Channel<Msg>) -> io::Result<()> {
        let mut socket = io::BufReader::new(channel.into_stream());
        if socket.fill_buf().await?.first() == Some(&0x16) {
            self.tls_hello.store(true, Ordering::SeqCst);
            socket
                .write_all(b"HTTP/1.1 400 Bad Request\r\n\r\nprivate-error")
                .await?;
            return socket.shutdown().await;
        }
        let service = service_fn(|req: Request<hyper::body::Incoming>| async move {
            self.web_requests.fetch_add(1, Ordering::SeqCst);
            let (head, body) = req.into_parts();
            let host = head.headers[header::HOST].to_str().unwrap();
            let reply = if head.uri.path() == "/form" {
                let origin = head.headers[header::ORIGIN].to_str().unwrap();
                let content_type = head.headers[header::CONTENT_TYPE].to_str().unwrap();
                let bytes = body.collect().await.unwrap().to_bytes();
                format!(
                    "{} {origin} {content_type} {}",
                    head.method,
                    String::from_utf8_lossy(&bytes)
                )
            } else {
                format!("{host} {}", head.uri)
            };
            let response = match head.uri.path() {
                "/go" => Response::builder()
                    .status(302)
                    .header(header::LOCATION, "http://server.example:8675/path"),
                "/away" => Response::builder()
                    .status(302)
                    .header(header::LOCATION, "http://outside.invalid/private-error"),
                _ => Response::builder(),
            };
            Ok::<_, Infallible>(response.body(Full::new(Bytes::from(reply))).unwrap())
        });
        let _ = http1::Builder::new()
            .serve_connection(TokioIo::new(socket), service)
            .await;
        Ok(())
    }
}

struct Echo {
    gate: Arc<Gate>,
    listener: JoinSet<()>,
    shell: Option<ChannelId>,
}

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if (user, password) == ("fixture", "loopback-only") {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell = Some(channel);
        session.channel_success(channel)
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if (host, port) == ("echo.invalid", 9900) {
            reply.accept().await;
            tokio::spawn(async move {
                let (mut rx, mut tx) = io::split(channel.into_stream());
                let _ = io::copy(&mut rx, &mut tx).await;
            });
        } else if (host, port) == ("server.example", 8675) {
            reply.accept().await;
            let gate = self.gate.clone();
            tokio::spawn(async move {
                let _ = gate.serve_web(channel).await;
            });
        } else if (host, port) == ("server.example", 8676) {
            // Keep the response pending until the browser drops its SSH stream.
            reply.accept().await;
            let gate = self.gate.clone();
            tokio::spawn(async move {
                let mut stream = channel.into_stream();
                stream.read_u8().await.unwrap();
                gate.web_started.notify_one();
                let _ = io::copy(&mut stream, &mut io::sink()).await;
                gate.web_closed.notify_one();
            });
        }
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        assert_eq!(address, "127.0.0.1");
        if *port == 9001 {
            return Ok(false);
        }
        assert_eq!(*port, 0);
        assert!(self.listener.is_empty());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let assigned = listener.local_addr()?.port();
        self.gate.remote_port.store(assigned, Ordering::SeqCst);
        *port = assigned.into();
        let ssh = session.handle();
        self.listener.spawn(async move {
            let (mut socket, peer) = listener.accept().await.unwrap();
            let channel = ssh
                .channel_open_forwarded_tcpip(
                    "127.0.0.1",
                    assigned.into(),
                    peer.ip().to_string(),
                    peer.port().into(),
                )
                .await
                .unwrap();
            let _ = io::copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
        });
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        assert_eq!(address, "127.0.0.1");
        assert_eq!(
            port,
            u32::from(self.gate.remote_port.swap(0, Ordering::SeqCst))
        );
        self.listener.shutdown().await;
        Ok(!self.gate.deny_stop.swap(false, Ordering::SeqCst))
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shell == Some(channel) {
            self.gate.input.notify_one();
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }
}

fn request(command: Value) -> Value {
    let json = CString::new(command.to_string()).unwrap();
    // SAFETY: the input is live during dispatch and the returned JSON is copied before release.
    let response = unsafe {
        let raw = tf_request(json.as_ptr());
        assert!(!raw.is_null());
        let bytes = CStr::from_ptr(raw).to_bytes().to_vec();
        tf_free(raw);
        bytes
    };
    serde_json::from_slice(&response).unwrap()
}

fn submit(command: Value) -> Value {
    let reply = request(command);
    assert_eq!(reply["ok"], true, "{reply}");
    reply
}

// Used for the sequential operations only.
async fn expect(command: Value, kind: &str) -> Value {
    let rule = command["rule"].clone();
    submit(command);
    loop {
        let response = submit(json!({"op":"poll"}));
        let events = response["events"].as_array().unwrap();
        if let Some(frame) = events.first() {
            assert_eq!(events.len(), 1, "{events:?}");
            assert_eq!(frame["id"], "terminal");
            assert_eq!(frame["type"], kind, "{frame}");
            assert_eq!(frame["rule"], rule);
            return frame.clone();
        }
        sleep(Duration::from_millis(5)).await;
    }
}

fn forward(rule: u32, bind: u16) -> Value {
    json!({"op":"forward","id":"terminal","rule":format!("{rule:032x}"),
        "localPort":bind,"host":"echo.invalid","port":9900})
}

async fn check_closed(mut socket: TcpStream, port: u16) {
    match socket.read_u8().await.unwrap_err().kind() {
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => {}
        other => panic!("unexpected socket error {other:?}"),
    }
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    );
}

async fn round_trip(port: u16) -> TcpStream {
    let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    echo_bytes(socket).await
}

async fn echo_bytes(mut socket: TcpStream) -> TcpStream {
    let bytes = [0, 1, 128, 255];
    socket.write_all(&bytes).await.unwrap();
    let mut output = [0; 4];
    socket.read_exact(&mut output).await.unwrap();
    assert_eq!(output, bytes);
    socket
}

async fn extra_modes(gate: &Gate) {
    let rule = format!("{:032x}", 10);
    let stop = json!({"op":"unforward","id":"terminal","rule":rule});
    let dynamic =
        json!({"op":"forward","id":"terminal","rule":rule,"kind":"dynamic","localPort":0});
    for (field, value) in [
        ("host", json!("echo.invalid")),
        ("port", json!(9900)),
        ("kind", json!("other")),
        ("kind", json!(null)),
        ("kind", json!("remote")),
        ("kind", json!("local")),
    ] {
        let mut invalid = dynamic.clone();
        invalid[field] = value;
        assert_eq!(request(invalid), json!({"ok":false,"error":"invalid"}));
    }
    let mut invalid = forward(10, 0);
    invalid["kind"] = json!("dynamic");
    assert_eq!(request(invalid), json!({"ok":false,"error":"invalid"}));

    let target = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let remote = json!({"op":"forward","id":"terminal","rule":rule,"kind":"remote",
        "localPort":0,"host":"127.0.0.1","port":target.local_addr().unwrap().port()});
    // Delay the allocation reply until both PTY input and the next command
    // have been processed. A cancelled rule must never publish "forwarded".
    gate.delay.store(true, Ordering::SeqCst);
    submit(remote.clone());
    gate.held.notified().await;
    let pending = gate.remote_port.load(Ordering::SeqCst);
    assert_ne!(pending, 0);
    submit(json!({"op":"input","id":"terminal","data":"cHR5"}));
    gate.input.notified().await;
    submit(stop.clone());
    let barrier = expect(forward(11, 0), "forwarded").await;
    gate.release.notify_one();
    let mut received = Vec::new();
    while received.len() < 2 {
        let mut batch = submit(json!({"op":"poll"}));
        received.append(batch["events"].as_array_mut().unwrap());
        sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(received.len(), 2);
    assert!(received.contains(&json!({"id":"terminal","type":"output","data":"cHR5"})));
    assert!(received.contains(&json!({"id":"terminal","type":"unforwarded","rule":rule})));
    assert_eq!(gate.remote_port.load(Ordering::SeqCst), 0);
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, pending))
            .await
            .is_err()
    );
    expect(
        json!({"op":"unforward","id":"terminal","rule":barrier["rule"]}),
        "unforwarded",
    )
    .await;

    // A refused allocation or cancellation must not leak a slot, claim
    // success, or cause the server's reply to be consumed by another rule.
    let mut denied = remote.clone();
    denied["localPort"] = json!(9001);
    assert_eq!(expect(denied, "forwardError").await["reason"], "remote");
    expect(remote.clone(), "forwarded").await;
    gate.deny_stop.store(true, Ordering::SeqCst);
    assert_eq!(expect(stop.clone(), "forwardError").await["reason"], "stop");

    let opened = expect(remote, "forwarded").await;
    let port: u16 = serde_json::from_value(opened["port"].clone()).unwrap();
    assert_eq!(port, gate.remote_port.load(Ordering::SeqCst));
    let (socket, target) = tokio::join!(round_trip(port), async {
        let (mut peer, _) = target.accept().await.unwrap();
        let mut bytes = [0; 4];
        peer.read_exact(&mut bytes).await.unwrap();
        peer.write_all(&bytes).await.unwrap();
        peer
    });
    expect(stop.clone(), "unforwarded").await;
    check_closed(socket, port).await;
    check_closed(target, port).await;

    let opened = expect(dynamic, "forwarded").await;
    let port: u16 = serde_json::from_value(opened["port"].clone()).unwrap();
    let mut proxy = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    proxy.write_all(&[5, 1, 0]).await.unwrap();
    assert_eq!(proxy.read_u16().await.unwrap(), 0x0500);
    proxy
        .write_all(b"\x05\x01\x00\x03\x0cecho.invalid")
        .await
        .unwrap();
    proxy.write_u16(9900).await.unwrap();
    let mut reply = [0; 10];
    proxy.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[..4], [5, 0, 0, 1]);
    let socket = echo_bytes(proxy).await;
    expect(stop, "unforwarded").await;
    check_closed(socket, port).await;
}

async fn web_request(
    port: u16,
    line: &str,
    host: &str,
    headers: &str,
    body: &str,
    status: u16,
) -> String {
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let connection = if headers.contains("Upgrade:") {
        "close, Upgrade"
    } else {
        "close"
    };
    let request = format!(
        "{line} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: {connection}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).await.unwrap();
    assert!(
        response.starts_with(&format!("HTTP/1.1 {status} ")),
        "{request}\n{response}"
    );
    if status == 502 {
        for detail in [
            "private-error",
            "server.example",
            "outside.invalid",
            "rustls",
        ] {
            assert!(!response.contains(detail), "{response}");
        }
    }
    response
}

async fn stalled_browser(gate: &Gate, id: u32) -> (TcpStream, u16) {
    let open = json!({"op":"forward","id":"terminal","rule":format!("{id:032x}"),
        "localPort":0,"browserHttps":false,"host":"server.example","port":8676});
    let opened = expect(open, "forwarded").await;
    let port: u16 = serde_json::from_value(opened["port"].clone()).unwrap();
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let request = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    client.write_all(request.as_bytes()).await.unwrap();
    gate.web_started.notified().await;
    (client, port)
}

async fn browser_modes(gate: &Gate) {
    let rule = format!("{:032x}", 12);
    let mut open = json!({"op":"forward","id":"terminal","rule":rule,"browserHttps":false,
        "localPort":0,"host":"server.example","port":8675});
    let stop = json!({"op":"unforward","id":"terminal","rule":rule});
    for (field, value) in [
        ("kind", json!("local")),
        ("kind", json!("remote")),
        ("kind", json!("dynamic")),
        ("localPort", json!(8080)),
        ("browserHttps", json!(null)),
        ("browserHttps", json!("false")),
    ] {
        let mut invalid = open.clone();
        invalid[field] = value;
        assert_eq!(request(invalid), json!({"ok":false,"error":"invalid"}));
    }
    let opened = expect(open.clone(), "forwarded").await;
    let port: u16 = serde_json::from_value(opened["port"].clone()).unwrap();
    let host = format!("127.0.0.1:{port}");
    let origin = format!("Origin: http://{host}\r\n");
    let page = web_request(port, "GET /index?a=1%2F2&a=3", &host, "", "", 200).await;
    assert!(
        page.ends_with("server.example:8675 /index?a=1%2F2&a=3"),
        "{page}"
    );
    let form = "name=term+ferry&path=%2F";
    let mime = "application/x-www-form-urlencoded";
    let headers = format!("{origin}Content-Type: {mime}\r\n");
    let reply = web_request(port, "POST /form", &host, &headers, form, 200).await;
    assert!(
        reply.ends_with(&format!("POST http://server.example:8675 {mime} {form}")),
        "{reply}"
    );
    let redirect = web_request(port, "GET /go", &host, "", "", 302).await;
    assert!(
        redirect
            .lines()
            .any(|line| line.eq_ignore_ascii_case("location: /path")),
        "{redirect}"
    );
    web_request(port, "GET /away", &host, "", "", 502).await;
    let served = gate.web_requests.load(Ordering::SeqCst);
    assert_eq!(served, 4);

    // Rejected browser traffic must not reach the SSH destination.
    for (line, authority, headers) in [
        ("GET /", "localhost", ""),
        ("GET /", "127.0.0.1", ""),
        ("GET /", &host, "Origin: http://outside.invalid\r\n"),
        ("CONNECT server.example:8675", &host, ""),
        ("GET /", &host, "Upgrade: websocket\r\n"),
    ] {
        web_request(port, line, authority, headers, "", 400).await;
    }
    assert_eq!(gate.web_requests.load(Ordering::SeqCst), served);
    let idle = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    // Neither an idle socket nor a stalled SSH response may block the PTY.
    let (pending, other_port) = stalled_browser(gate, 13).await;
    let output = expect(
        json!({"op":"input","id":"terminal","data":"cHR5"}),
        "output",
    )
    .await;
    assert_eq!(output["data"], "cHR5");
    expect(
        json!({"op":"unforward","id":"terminal","rule":format!("{:032x}",13)}),
        "unforwarded",
    )
    .await;
    check_closed(pending, other_port).await;
    gate.web_closed.notified().await;
    expect(stop.clone(), "unforwarded").await;
    check_closed(idle, port).await;

    // The device still uses HTTP on loopback. A TLS protocol error on the
    // remote leg must fail closed, with no fallback to a plaintext request.
    open["browserHttps"] = json!(true);
    let opened = expect(open, "forwarded").await;
    let port: u16 = serde_json::from_value(opened["port"].clone()).unwrap();
    let host = format!("127.0.0.1:{port}");
    web_request(port, "GET /", &host, "", "", 502).await;
    assert!(gate.tls_hello.load(Ordering::SeqCst));
    assert_eq!(gate.web_requests.load(Ordering::SeqCst), served);
    expect(stop, "unforwarded").await;
}

#[tokio::test]
async fn session_owns_its_loopback_listeners_and_streams() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
        let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let config = Arc::new(server::Config {
            keys: vec![key],
            ..Default::default()
        });
        let gate = Arc::new(Gate::default());
        let echo = Echo {
            gate: gate.clone(),
            listener: JoinSet::new(),
            shell: None,
        };
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (relay, socket) = io::duplex(65536);
            let state = echo.gate.clone();
            tokio::select! {
                _ = state.relay(stream, relay) => {},
                _ = async {
                    let connection = server::run_stream(config, socket, echo).await.unwrap();
                    let _ = connection.await;
                } => {},
            }
        });
        expect(
            json!({"op":"connect","id":"terminal","host":"127.0.0.1","port":addr.port(),
            "username":"fixture","password":"loopback-only","fingerprint":pin,"cols":80,"rows":24}),
            "ready",
        )
        .await;

        extra_modes(&gate).await;
        browser_modes(&gate).await;
        let first = expect(forward(1, 0), "forwarded").await;
        let port: u16 = serde_json::from_value(first["port"].clone()).unwrap();
        assert_ne!(port, 0);
        // Neither a duplicate rule ID nor a collision on the assigned port
        // may replace the listener or consume another slot.
        expect(forward(1, 0), "forwardError").await;
        expect(forward(2, port), "forwardError").await;
        let active = round_trip(port).await;
        for n in 2..=7 {
            expect(forward(n, 0), "forwarded").await;
        }
        let (pending, browser_port) = stalled_browser(&gate, 8).await;
        expect(forward(9, 0), "forwardError").await;
        let stop = json!({"op":"unforward","id":"terminal","rule":first["rule"]});
        expect(stop.clone(), "unforwarded").await;
        check_closed(active, port).await;
        expect(stop, "unforwarded").await;

        let output = expect(
            json!({"op":"input","id":"terminal","data":"cHR5"}),
            "output",
        )
        .await;
        assert_eq!(output["data"], "cHR5");
        let last = expect(forward(9, 0), "forwarded").await;
        let port: u16 = serde_json::from_value(last["port"].clone()).unwrap();
        let active = round_trip(port).await;
        expect(json!({"op":"close","id":"terminal"}), "closed").await;
        check_closed(active, port).await;
        check_closed(pending, browser_port).await;
        gate.web_closed.notified().await;
        server.abort();
    })
    .await
    .expect("timed out waiting for the tunnel lifecycle");
}
