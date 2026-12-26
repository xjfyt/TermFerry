//! Real SSH transport, with an in-memory direct-tcpip destination and no external sockets.
use std::{
    ffi::{CStr, CString},
    net::Ipv4Addr,
    sync::Arc,
    time::Duration,
};

use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_request};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

struct Echo;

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
        session.channel_success(channel)
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        _: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if (host, port) == ("echo.invalid", 9900) {
            reply.accept().await;
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, data.to_vec())
    }
}

fn submit(command: Value) -> Value {
    let json = CString::new(command.to_string()).unwrap();
    // SAFETY: the input is live during dispatch and the returned JSON is copied before release.
    let response = unsafe {
        let raw = tf_request(json.as_ptr());
        assert!(!raw.is_null());
        let bytes = CStr::from_ptr(raw).to_bytes().to_vec();
        tf_free(raw);
        bytes
    };
    let reply: Value = serde_json::from_slice(&response).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    reply
}

// Each command in this scenario generates exactly one event.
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
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let bytes = [0, 1, 128, 255];
    socket.write_all(&bytes).await.unwrap();
    let mut output = [0; 4];
    socket.read_exact(&mut output).await.unwrap();
    assert_eq!(output, bytes);
    socket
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
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let connection = server::run_stream(config, stream, Echo).await.unwrap();
            let _ = connection.await;
        });
        expect(
            json!({"op":"connect","id":"terminal","host":"127.0.0.1","port":addr.port(),
            "username":"fixture","password":"loopback-only","fingerprint":pin,"cols":80,"rows":24}),
            "ready",
        )
        .await;

        let first = expect(forward(1, 0), "forwarded").await;
        let port: u16 = serde_json::from_value(first["port"].clone()).unwrap();
        assert_ne!(port, 0);
        // Neither a duplicate rule ID nor a collision on the assigned port
        // may replace the listener or consume another slot.
        expect(forward(1, 0), "forwardError").await;
        expect(forward(2, port), "forwardError").await;
        let active = round_trip(port).await;
        for n in 2..=8 {
            expect(forward(n, 0), "forwarded").await;
        }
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
        server.abort();
    })
    .await
    .expect("timed out waiting for the tunnel lifecycle");
}
