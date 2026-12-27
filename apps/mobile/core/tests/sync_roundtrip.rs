//! Two real vault clients, one temporary HTTP peer. Only the identity provider,
//! device roster and append-only ciphertext log are simulated.
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char},
    io::Write,
    net::{Ipv4Addr, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use termferry_mobile::{tf_free, tf_request, tf_sync};
use termferry_model::{Group, Host, Identity, KnownHost, Record, RecordData, Snippet};
use termferry_vault::Store;
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

const VAULT: &str = "cca8eddb-6831-47e6-a1e0-7b0b6daaa734";
const EPOCH: &str = "b35153f3-db1b-4d10-96ae-220849b51d0e";
const KEY: [u8; 32] = [7; 32];
const PASSWORD: &str = "test-only-password-marker";
const NOTE: &str = "desktop-only-note-marker";

#[derive(Default)]
struct Peer {
    challenges: HashMap<String, String>,
    devices: HashMap<String, Value>,
    log: Vec<Value>,
    fail_pull: Option<StatusCode>,
    fail_devices: bool,
}

async fn api(
    State(peer): State<Arc<Mutex<Peer>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let mut peer = peer.lock().unwrap();
    let mut q = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    let path = uri.path();
    match (method.as_str(), path) {
        ("POST", "/v1/auth/desktop/start") => {
            // Return the post-consent redirect directly as our fake browser URL.
            let state = format!("test-{}", peer.devices.len());
            peer.challenges
                .insert(state.clone(), q["challenge"].as_str().unwrap().into());
            let redirect = q["redirect_uri"].as_str().unwrap();
            return Ok(Json(
                json!({"url":format!("{redirect}?state={state}&code=accepted"), "state":state}),
            ));
        }
        ("POST", "/v1/auth/desktop/finish") => {
            let state = q["state"].as_str().unwrap();
            let challenge = peer.challenges.remove(state).unwrap();
            assert_eq!(q["code"], "accepted");
            assert_eq!(
                URL_SAFE_NO_PAD.encode(Sha256::digest(q["verifier"].as_str().unwrap())),
                challenge
            );
            return Ok(Json(
                json!({"token":format!("session-{state}"),"subject":"fixture"}),
            ));
        }
        _ => {}
    }
    let token = headers["authorization"].to_str().unwrap();
    if method == Method::POST && path == "/v1/devices" {
        let first = peer.devices.is_empty();
        assert_eq!(token, format!("Bearer session-test-{}", peer.devices.len()));
        let device = json!({
            "id":q["id"], "name":q["name"], "public_key":q["public_key"],
            "vault_id":VAULT,"epoch":EPOCH,
            "status":if first {"trusted"} else {"pending"},
            "envelope":if first {q["envelope"].clone()} else {Value::Null},
        });
        peer.devices.insert(token.into(), device.clone());
        return Ok(Json(device));
    }
    let own = peer.devices.get(token).ok_or(StatusCode::UNAUTHORIZED)?;
    if method == Method::GET && path == "/v1/devices/me" {
        return Ok(Json(own.clone()));
    }
    if own["status"] != "trusted" {
        return Err(StatusCode::FORBIDDEN);
    }
    if method == Method::GET && path == "/v1/devices" {
        if peer.fail_devices {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let roster = peer
            .devices
            .values()
            .cloned()
            .map(|mut d| {
                d["envelope"] = Value::Null;
                d
            })
            .collect();
        return Ok(Json(Value::Array(roster)));
    }
    if method == Method::POST
        && let Some(rest) = path.strip_prefix("/v1/devices/")
    {
        let (id, action) = rest.split_once('/').unwrap();
        if action == "revoke" {
            peer.devices.retain(|_, d| d["id"] != id);
        } else {
            assert_eq!(action, "approve");
            let d = peer.devices.values_mut().find(|d| d["id"] == id).unwrap();
            assert_eq!(d["public_key"], q["public_key"]);
            assert_eq!(d["status"], "pending");
            d["status"] = "trusted".into();
            d["envelope"] = q["envelope"].take();
        }
        return Ok(Json(Value::Null));
    }
    assert_eq!(path, format!("/v1/vaults/{VAULT}/changes"));
    if method == Method::GET {
        if let Some(error) = peer.fail_pull.take() {
            return Err(error);
        }
        let after: usize = uri
            .query()
            .unwrap()
            .strip_prefix("after=")
            .unwrap()
            .strip_suffix(&format!("&epoch={EPOCH}"))
            .unwrap()
            .parse()
            .unwrap();
        return Ok(Json(json!({
            "changes":peer.log[after..],"epoch":EPOCH,"has_more":false,
            "next":peer.log.len(),"high_water":peer.log.len(),
        })));
    }
    assert_eq!(method, Method::POST);
    assert_eq!(q["epoch"], EPOCH);
    assert!(!q["ciphertext"].as_str().unwrap().is_empty());
    for marker in [NOTE, PASSWORD, "127.0.0.1", "hostname -s"] {
        assert!(!q.to_string().contains(marker));
    }
    let previous = peer
        .log
        .iter()
        .rev()
        .find(|r| r["record_id"] == q["record_id"]);
    assert_eq!(
        q["base_revision"],
        previous.map_or(0, |r| r["revision"].as_u64().unwrap())
    );
    let revision = peer.log.len() + 1;
    q["revision"] = revision.into();
    peer.log.push(q);
    Ok(Json(json!({"revision":revision})))
}

// The opener must return before the OAuth listener can answer. Connect only
// to the ephemeral loopback port the client put in the redirect URI.
fn browser(url: &str) -> anyhow::Result<()> {
    let uri: Uri = url.parse()?;
    assert_eq!(uri.host(), Some("127.0.0.1"));
    assert_eq!(uri.path(), "/callback");
    let port = uri.port_u16().unwrap();
    let mut conn = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    write!(
        conn,
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n",
        uri.path_and_query().unwrap()
    )?;
    Ok(())
}

fn request(path: &Path, mut action: Value) -> Value {
    action["op"] = "sync".into();
    let message = json!({"path":path,"key":STANDARD.encode(KEY),"request":action});
    bridge(message, tf_sync)
}

fn bridge(message: Value, call: unsafe extern "C" fn(*const c_char) -> *mut c_char) -> Value {
    let input = CString::new(message.to_string()).unwrap();
    // SAFETY: input lives through the call. Copy the response before freeing it exactly once.
    let raw = unsafe {
        let result = call(input.as_ptr());
        assert!(!result.is_null());
        let bytes = CStr::from_ptr(result).to_bytes().to_vec();
        tf_free(result);
        bytes
    };
    for marker in [PASSWORD, NOTE, "session-test-", "TF1-"] {
        assert!(!String::from_utf8_lossy(&raw).contains(marker));
    }
    serde_json::from_slice(&raw).unwrap()
}

async fn mobile(path: &Path, action: Value) -> Value {
    timeout(Duration::from_secs(10), async {
        let mut result = request(path, action);
        loop {
            assert_eq!(result["ok"], true, "{result}");
            if let Some(url) = result["openUrl"].as_str() {
                browser(url).unwrap();
            }
            if result["busy"] != true {
                return result;
            }
            sleep(Duration::from_millis(10)).await;
            result = request(path, json!({"action":"status"}));
        }
    })
    .await
    .expect("mobile sync did not complete")
}

struct Shell;

impl server::Handler for Shell {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "demo" && password == PASSWORD {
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

async fn ssh_peer() -> anyhow::Result<(u16, String)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let key: PrivateKey = Ed25519Keypair::from_seed(&seed).into();
    let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let config = Arc::new(server::Config {
        keys: vec![key],
        ..Default::default()
    });
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let _ = server::run_stream(config, socket, Shell)
            .await
            .unwrap()
            .await;
    });
    Ok((port, fingerprint))
}

async fn login_with_identity(path: &Path, connect: &Value) {
    for (field, value) in [
        ("username", json!("other")),
        ("via", Value::Null),
        ("fingerprint", json!(format!("SHA256:{}", "A".repeat(43)))),
    ] {
        let mut wrong = connect.clone();
        wrong[field] = value;
        assert_eq!(request(path, wrong)["ok"], false, "unexpected {field}");
    }
    assert_eq!(request(path, connect.clone())["ok"], true);
    timeout(Duration::from_secs(10), async {
        loop {
            let events = bridge(json!({"op":"poll"}), tf_request);
            if let Some(frame) = events["events"].as_array().unwrap().first() {
                assert_eq!(frame["type"], "ready", "{frame}");
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("account SSH login did not finish");
    assert_eq!(bridge(json!({"op":"reset"}), tf_request)["ok"], true);
}

#[tokio::test]
async fn mobile_and_desktop_pair_sync_and_revoke() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = &dir.path().join("mobile.sqlite3");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let server = format!("http://{}", listener.local_addr()?);
    let peer = Arc::new(Mutex::new(Peer::default()));
    let app = Router::new().fallback(api).with_state(peer.clone());
    let http = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let desktop = Store::ephemeral()?;
    timeout(
        Duration::from_secs(10),
        desktop.login_with_callback_port(&server, "Desktop", 0, browser),
    )
    .await??;
    let group = Record::new(RecordData::Group(Group {
        label: "示例".into(),
    }));
    let identity = Record::new(RecordData::Identity(Identity {
        label: "Demo".into(),
        username: "demo".into(),
        password: PASSWORD.into(),
        ..Default::default()
    }));
    let snippet = Record::new(RecordData::Snippet(Snippet {
        label: "Name".into(),
        command: "hostname -s".into(),
    }));
    let (port, fingerprint) = ssh_peer().await?;
    let mut host = Record::new(RecordData::Host(Host {
        label: "Original".into(),
        host: "127.0.0.1".into(),
        port,
        username: "demo".into(),
        group_id: Some(group.id.clone()),
        identity_id: Some(identity.id.clone()),
        tags: vec!["tag".into()],
        os_icon: "debian".into(),
        note: NOTE.into(),
        ..Default::default()
    }));
    desktop.put_many(&[group, identity.clone(), snippet.clone(), host.clone()])?;
    assert!(desktop.trust_host(KnownHost {
        host: "127.0.0.1".into(),
        port,
        fingerprint: fingerprint.clone(),
    })?);
    desktop.sync().await?;

    let login = mobile(
        path,
        json!({"action":"login","server":server,"name":"Tablet"}),
    )
    .await;
    assert_eq!(login["loggedIn"], true);
    assert_eq!(login["approved"], false);
    assert!(login["data"].is_null());
    let pending = desktop
        .devices()
        .await?
        .into_iter()
        .find(|d| !d.approved && d.name == "Tablet")
        .unwrap();
    assert_eq!(login["pairing"], pending.pairing_code);
    assert_eq!(login["deviceId"], pending.id);
    desktop.approve(&pending).await?;
    let run = json!({"action":"run"});
    assert_eq!(mobile(path, run.clone()).await["approved"], true);
    let state = mobile(path, json!({"action":"devices"})).await;
    assert_eq!(state["devices"].as_array().unwrap().len(), 2);
    let mut data = state["data"].clone();
    let id = host.id.replace('-', "");
    assert_eq!(data["hosts"][0]["id"], id);
    assert_eq!(data["hosts"][0]["group"], "示例");
    assert_eq!(state["groups"][0]["label"], "示例");
    assert_eq!(state["hostMeta"][&id]["groupId"], state["groups"][0]["id"]);
    assert_eq!(state["hostMeta"][&id]["tags"], json!(["tag"]));
    assert_eq!(state["hostMeta"][&id]["osIcon"], "debian");
    assert!(data["hosts"][0].get("tags").is_none());
    assert_eq!(data["snippets"][0]["command"], "hostname -s");
    assert_eq!(state["identities"][&id], "password");
    assert_eq!(
        data["pins"],
        json!({}),
        "desktop trust does not approve this device"
    );
    let connect = json!({
        "action":"connect","id":"terminal","hostId":id,"username":"demo",
        "host":"127.0.0.1","port":port,"fingerprint":fingerprint,"cols":80,"rows":24,
    });
    assert_eq!(
        request(path, connect.clone())["ok"],
        false,
        "not yet pinned"
    );
    data["pins"][format!("127.0.0.1:{port}")] = fingerprint.into();
    data["hosts"][0]["label"] = "Tablet edit".into();
    let edit = json!({"action":"save","generation":state["generation"],"data":data});
    mobile(path, edit.clone()).await;
    assert_eq!(
        request(path, edit)["error"],
        "stale",
        "discard stale writes"
    );

    // A signed-in tablet can lose the network or reach an unavailable
    // gateway. Preserve the cached hosts, trusted session and durable edit.
    peer.lock().unwrap().fail_pull = Some(StatusCode::SERVICE_UNAVAILABLE);
    let failed = mobile(path, run.clone()).await;
    assert_eq!(failed["fault"], "serverError");
    assert_eq!(failed["lastSync"], state["lastSync"]);
    assert_eq!(failed["approved"], true);
    assert_eq!(failed["pending"], 1);
    assert_eq!(failed["data"]["hosts"][0]["label"], "Tablet edit");
    peer.lock().unwrap().fail_devices = true;
    let devices = mobile(path, json!({"action":"devices"})).await;
    assert_eq!(devices["deviceFault"], "serverBusy");
    assert_eq!(devices["fault"], "serverError");
    peer.lock().unwrap().fail_devices = false;
    let devices = mobile(path, json!({"action":"devices"})).await;
    assert!(devices["deviceFault"].is_null());
    assert_eq!(devices["fault"], "serverError");

    // Independently reopen the encrypted snapshot before uploading the outbox.
    if let RecordData::Host(h) = &mut host.data {
        h.label = "Tablet edit".into();
    }
    {
        let reopened = Store::open_mobile(path, Zeroizing::new(KEY))?;
        assert!(reopened.status().approved);
        assert_eq!(reopened.status().pending, 1);
        assert!(reopened.list()?.contains(&host));
    }
    login_with_identity(path, &connect).await;
    let recovered = mobile(path, run.clone()).await;
    assert!(recovered["fault"].is_null());
    assert_eq!(recovered["pending"], 0);
    desktop.sync().await?;
    let items = desktop.list()?;
    assert_eq!(items.len(), 5, "mobile trust pins stay local");
    assert!(items.contains(&host));
    assert!(items.contains(&identity));

    desktop.delete(&snippet.id)?;
    desktop.sync().await?;
    let updated = mobile(path, run.clone()).await;
    assert_eq!(updated["data"]["snippets"], json!([]));
    desktop.revoke(&pending.id).await?;
    let revoked = mobile(path, run).await;
    assert_eq!(revoked["loggedIn"], false);
    assert_eq!(revoked["fault"], "revoked");
    assert!(revoked["data"].is_null());
    assert_eq!(request(path, connect)["ok"], false, "revoked account");
    assert!(
        !Store::open_mobile(path, Zeroizing::new(KEY))?
            .status()
            .logged_in
    );
    http.abort();
    Ok(())
}
