//! The sole TCP listener is the local jump host. Only an authenticated
//! direct-tcpip channel can reach the in-memory destination SSH server.
use std::{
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
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use serde_json::{Value, json};
use termferry_mobile::{tf_free, tf_request};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

const DEST: &str = "destination.invalid";

fn identity() -> (Arc<server::Config>, String) {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let config = server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    };
    (Arc::new(config), pin)
}

#[derive(Default)]
struct Echo {
    destination: Option<Arc<server::Config>>,
    attempts: Arc<AtomicUsize>,
    shell: Option<ChannelId>,
    second_factor: bool,
}

fn serve_destination(
    config: Arc<server::Config>,
    channel: Channel<Msg>,
    attempts: Arc<AtomicUsize>,
) {
    tokio::spawn(async move {
        let handler = Echo {
            attempts,
            ..Default::default()
        };
        if let Ok(task) = server::run_stream(config, channel.into_stream(), handler).await {
            let _ = task.await;
        }
    });
}

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(
            if self.destination.is_some() && user == "jump" && password == "fixture" {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if self.destination.is_some() || user != "destination" {
            return Ok(Auth::reject());
        }
        let Some(mut answers) = response else {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            return Ok(Auth::Partial {
                name: "Sign in".into(),
                instructions: "本机回环验证".into(),
                prompts: vec![("Account".into(), true), ("Password".into(), false)].into(),
            });
        };
        if self.second_factor {
            return Ok(
                if answers.next().as_deref() == Some(b"sample-otp") && answers.next().is_none() {
                    Auth::Accept
                } else {
                    Auth::reject()
                },
            );
        }
        if answers.next().as_deref() != Some(b"demo")
            || answers.next().as_deref() != Some(b"temporary")
            || answers.next().is_some()
        {
            return Ok(Auth::reject());
        }
        self.second_factor = true;
        Ok(Auth::Partial {
            name: "Verification".into(),
            instructions: "".into(),
            prompts: vec![("验证码".into(), false)].into(),
        })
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
        if let Some(config) = &self.destination
            && (host, port) == (DEST, 2200)
        {
            reply.accept().await;
            serve_destination(config.clone(), channel, self.attempts.clone());
        }
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell = Some(channel.id());
        reply.accept().await;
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

    async fn data(
        &mut self,
        id: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shell == Some(id) {
            session.data(id, data.to_vec())?;
        }
        Ok(())
    }
}

fn request(command: Value) -> Value {
    let command = CString::new(command.to_string()).unwrap();
    // SAFETY: keep the request alive and copy the response before freeing it once.
    let bytes = unsafe {
        let raw = tf_request(command.as_ptr());
        assert!(!raw.is_null());
        let bytes = CStr::from_ptr(raw).to_bytes().to_vec();
        tf_free(raw);
        bytes
    };
    serde_json::from_slice(&bytes).unwrap()
}

fn send(command: Value) {
    assert_eq!(request(command), json!({"ok":true}));
}

fn rejected(command: Value, category: &str) {
    assert_eq!(request(command), json!({"ok":false,"error":category}));
}

async fn event(id: &str, kind: &str) -> Value {
    timeout(Duration::from_secs(10), async {
        loop {
            let reply = request(json!({"op":"poll"}));
            let batch = reply["events"].as_array().unwrap();
            if let Some(frame) = batch.first() {
                assert_eq!(batch.len(), 1, "{batch:?}");
                assert_eq!(frame["id"], id, "{frame}");
                assert_eq!(frame["type"], kind, "{frame}");
                return frame.clone();
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("waiting for mobile SSH event")
}

#[tokio::test]
async fn one_hop_and_interactive_login_keep_pins_rounds_and_sessions_separate() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (jump, jump_pin) = identity();
    let (target, target_pin) = identity();
    let attempts = Arc::new(AtomicUsize::new(0));
    let gateway = Echo {
        destination: Some(target),
        attempts: attempts.clone(),
        ..Default::default()
    };
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let _ = server::run_stream(jump, socket, gateway)
            .await
            .unwrap()
            .await;
    });
    let probe = |via: &str| json!({"op":"probe","id":"pin","host":DEST,"port":2200,"via":via});
    let login = |via: &str, pin: &str| {
        json!({
            "op":"connect","id":"client","host":DEST,"port":2200,"via":via,"username":"destination",
            "fingerprint":pin,"interactive":true,"cols":80,"rows":24
        })
    };
    let answer = |challenge: &Value, answers: &[&str]| {
        json!({
            "op":"answer","id":"client","challenge":challenge,"answers":answers
        })
    };

    rejected(probe("jump"), "route");
    rejected(login("jump", &target_pin), "route");
    send(
        json!({"op":"connect","id":"jump","host":"127.0.0.1","port":port,
        "username":"jump","password":"fixture","fingerprint":jump_pin,"cols":80,"rows":24}),
    );
    event("jump", "ready").await;
    send(probe("jump"));
    assert_eq!(event("pin", "fingerprint").await["fingerprint"], target_pin);
    send(login("jump", &jump_pin));
    assert_eq!(event("client", "closed").await["reason"], "changed");
    assert_eq!(attempts.load(Ordering::SeqCst), 0);

    for field in ["password", "privateKey", "passphrase"] {
        let mut mixed = login("jump", &target_pin);
        mixed[field] = json!("fixture");
        rejected(mixed, "invalid");
    }
    send(login("jump", &target_pin));
    let cancelled = event("client", "challenge").await;
    send(json!({"op":"close","id":"client"}));
    event("client", "closed").await;
    let login_answers = ["demo", "temporary"];
    rejected(answer(&cancelled["challenge"], &login_answers), "closed");

    send(login("jump", &target_pin));
    let first = event("client", "challenge").await;
    assert_eq!(first["name"], "Sign in");
    assert_eq!(first["instructions"], "本机回环验证");
    assert_eq!(
        first["prompts"],
        json!([
            {"text":"Account","echo":true},{"text":"Password","echo":false}
        ])
    );
    let first_id = &first["challenge"];
    assert!(!first_id.as_str().unwrap().is_empty());
    rejected(answer(&cancelled["challenge"], &login_answers), "invalid");
    rejected(answer(first_id, &["short"]), "invalid");
    send(answer(first_id, &login_answers));
    let second = event("client", "challenge").await;
    assert_eq!(second["prompts"], json!([{"text":"验证码","echo":false}]));
    let second_id = &second["challenge"];
    assert_ne!(first_id, second_id);
    rejected(answer(first_id, &["sample-otp"]), "invalid");
    send(answer(second_id, &["sample-otp"]));
    event("client", "ready").await;

    rejected(probe("client"), "route");
    let mut nested = login("client", &target_pin);
    nested["id"] = json!("nested");
    rejected(nested, "route");
    send(json!({"op":"close","id":"jump"}));
    event("jump", "closed").await;
    rejected(probe("jump"), "route");
    let data = STANDARD.encode("仍在线");
    send(json!({"op":"input","id":"client","data":data}));
    assert_eq!(event("client", "output").await["data"], data);
    send(json!({"op":"reset"}));
    server.abort();
}
