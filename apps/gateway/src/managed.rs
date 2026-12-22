//! A managed lease contains a trace-bound, encrypted SSH route. Neither the
//! browser nor a credential can override the socket, jump path or host pin.
use std::{
    net::{IpAddr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use axum::extract::ws::{Message, WebSocket};
use serde::Deserialize;
use serde_json::json;
use termferry_ssh::{Auth, Config, ConnectFailure, Session};
use termferry_web::{Event, Lease, ManagedRoute, Target, open_route};
use tokio::{
    net::{TcpStream, lookup_host},
    time::timeout,
};

use crate::{Gateway, policy::permitted, send};

/// Audit codes are deliberately coarser than the localized user-facing errors.
/// Raw SSH, DNS and credential errors never cross the WebSocket.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Failure {
    pub(crate) event: Event,
    pub(crate) code: &'static str,
}

impl From<Event> for Failure {
    fn from(event: Event) -> Self {
        Self {
            event,
            code: event.code(),
        }
    }
}

impl Failure {
    const ADDRESS: Self = Self::denied("address_denied");
    const REJECTED: Self = Self::denied("host_key_rejected");
    const UNREACHABLE: Self = Self::ssh("unreachable");

    const fn denied(code: &'static str) -> Self {
        Self {
            event: Event::Denied,
            code,
        }
    }

    const fn ssh(code: &'static str) -> Self {
        Self {
            event: Event::SshFailed,
            code,
        }
    }

    fn connection(error: anyhow::Error) -> Self {
        match error.downcast_ref::<ConnectFailure>() {
            Some(ConnectFailure::HostKeyChanged) => Self::denied("host_key_changed"),
            Some(ConnectFailure::AuthRejected) => Self::ssh("auth_failed"),
            Some(ConnectFailure::InvalidKey) => Self::ssh("invalid_key"),
            None => Self::UNREACHABLE,
        }
    }
}

fn pin_address(addresses: impl IntoIterator<Item = SocketAddr>) -> Result<SocketAddr, Failure> {
    let mut first = None;
    for address in addresses {
        if !permitted(address.ip()) || address.port() == 0 {
            return Err(Failure::ADDRESS);
        }
        first.get_or_insert(address);
    }
    first.ok_or(Failure::UNREACHABLE)
}

async fn resolve(host: &str, port: u16) -> Result<SocketAddr, Failure> {
    if port == 0 || host.is_empty() || host.len() > 253 {
        return Err(Failure::ADDRESS);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return pin_address([SocketAddr::new(ip, port)]);
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        let ip = inner.parse::<Ipv6Addr>().map_err(|_| Failure::ADDRESS)?;
        return pin_address([SocketAddr::new(ip.into(), port)]);
    }
    let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if name.split('.').any(|part| {
        part.is_empty()
            || part.len() > 63
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    }) || matches!(
        name.as_str(),
        "localhost" | "metadata" | "metadata.google.internal" | "metadata.goog"
    ) || name.ends_with(".localhost")
    {
        return Err(Failure::ADDRESS);
    }
    let addresses = timeout(Duration::from_secs(5), lookup_host((host, port)))
        .await
        .map_err(|_| Event::Timeout)?
        .map_err(|_| Failure::UNREACHABLE)?;
    pin_address(addresses)
}

fn authorization_matches(target: &Target, lease: &Target) -> bool {
    target.id == lease.id
        && target.host == lease.host
        && target.port == lease.port
        && target.username == lease.username
        && target.fingerprint == lease.fingerprint
        && target.identity == lease.identity
}

fn validate(hop: &ManagedRoute) -> Result<(), Failure> {
    let target = &hop.target;
    if target.username.len() > 128
        || target.username.chars().any(char::is_control)
        || !(1..=65535).contains(&target.port)
        || !(target.fingerprint.is_empty()
            || target
                .fingerprint
                .strip_prefix("SHA256:")
                .is_some_and(|hash| {
                    hash.len() == 43
                        && hash
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
                }))
    {
        return Err(Event::Denied.into());
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Reply {
    Login { username: String, password: String },
}

fn login_reply(
    text: &str,
    hop: &ManagedRoute,
    password_needed: bool,
) -> Result<(String, Auth), Failure> {
    let missing = Failure::denied("missing_identity");
    if text.len() > 16384 {
        return Err(missing);
    }
    let Ok(Reply::Login { username, password }) = serde_json::from_str(text) else {
        return Err(missing);
    };
    if username.trim().is_empty()
        || username.len() > 128
        || username.chars().any(char::is_control)
        || (!hop.target.username.is_empty() && username != hop.target.username)
        || password_needed == password.is_empty()
    {
        return Err(missing);
    }
    Ok((
        username,
        if password_needed {
            Auth::Password(password)
        } else {
            credentials(hop)
        },
    ))
}

// Session-only input goes only to this gateway over the existing authenticated
// WebSocket. Neither the ticket nor the synchronized profile is modified.
async fn login(ws: &mut WebSocket, hop: &ManagedRoute) -> Result<(String, Auth), Failure> {
    let target = &hop.target;
    let password_needed = hop.private_key.trim().is_empty() && hop.password.is_empty();
    if !password_needed && !target.username.is_empty() {
        return Ok((target.username.clone(), credentials(hop)));
    }
    let prompt = json!({"type":"login","host":target.host.trim_matches(['[',']']),"port":target.port,
        "username":target.username,"passwordNeeded":password_needed});
    send(ws, Message::Text(prompt.to_string().into())).await?;
    timeout(Duration::from_secs(90), async {
        loop {
            match ws.recv().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Text(text))) => return login_reply(&text, hop, password_needed),
                _ => return Err(Failure::denied("missing_identity")),
            }
        }
    })
    .await
    .map_err(|_| Event::Timeout)?
}

fn credentials(hop: &ManagedRoute) -> Auth {
    if hop.private_key.trim().is_empty() {
        Auth::Password(hop.password.clone())
    } else {
        Auth::Key {
            private_key: hop.private_key.clone(),
            passphrase: (!hop.passphrase.is_empty()).then(|| hop.passphrase.clone()),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Confirmation {
    Trust { fingerprint: String },
}

fn accepts(frame: &str, expected: &str) -> bool {
    frame.len() <= 512
        && matches!(
            serde_json::from_str::<Confirmation>(frame),
            Ok(Confirmation::Trust { fingerprint }) if fingerprint == expected
        )
}

async fn confirm(ws: &mut WebSocket, target: &Target, fingerprint: &str) -> Result<(), Failure> {
    // The console formats IPv6 with brackets. Keep the original catalog
    // spelling for persistence so pin lookup and trace validation agree.
    let host = target.host.trim_matches(['[', ']']);
    let prompt = json!({
        "type":"hostKey", "host":host, "port":target.port, "fingerprint":fingerprint
    });
    send(ws, Message::Text(prompt.to_string().into())).await?;
    timeout(Duration::from_secs(60), async {
        loop {
            match ws.recv().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Text(text))) if accepts(&text, fingerprint) => return Ok(()),
                _ => return Err(Failure::REJECTED),
            }
        }
    })
    .await
    .map_err(|_| Event::Timeout)?
}

impl Gateway {
    async fn confirm_pin(
        &self,
        ws: &mut WebSocket,
        trace: uuid::Uuid,
        target: &Target,
        fingerprint: &str,
    ) -> Result<(), Failure> {
        confirm(ws, target, fingerprint).await?;
        self.post(
            "pin",
            &json!({
                "trace":trace, "host":target.host, "port":target.port, "fingerprint":fingerprint
            }),
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn managed_session(
        &self,
        ws: &mut WebSocket,
        lease: &Lease,
        blob: &str,
    ) -> Result<Session, Failure> {
        let route: ManagedRoute =
            open_route(&self.secret, &lease.trace, blob).map_err(|_| Event::Denied)?;
        if !authorization_matches(&route.target, &lease.target) {
            return Err(Event::Denied.into());
        }
        let mut hops: Vec<&ManagedRoute> = Vec::new();
        let mut cursor = Some(&route);
        while let Some(hop) = cursor {
            if hops.len() >= 8 || hops.iter().any(|h| h.target.id == hop.target.id) {
                return Err(Event::Denied.into());
            }
            validate(hop)?;
            hops.push(hop);
            cursor = hop.jump.as_deref();
        }

        let mut jump: Option<Session> = None;
        for hop in hops.into_iter().rev() {
            let target = &hop.target;
            // Even for direct-tcpip, pass the literal address only. An
            // untrusted DNS answer cannot change between probe and login.
            let addr = resolve(&target.host, target.port as u16).await?;
            let host = addr.ip().to_string();
            let port = addr.port();
            let fingerprint = if target.fingerprint.is_empty() {
                let pin = timeout(Duration::from_secs(10), async {
                    match &jump {
                        Some(session) => session.probe_via(&host, port).await,
                        None => termferry_ssh::probe(&host, port).await,
                    }
                })
                .await
                .map_err(|_| Event::Timeout)?
                .map_err(|_| Failure::UNREACHABLE)?;
                self.confirm_pin(ws, lease.trace, target, &pin).await?;
                pin
            } else {
                target.fingerprint.clone()
            };
            // Both transports enforce the exact key during key exchange
            // before attempting any user authentication, including after TOFU.
            let (username, auth) = login(ws, hop).await?;
            let config = Config {
                host,
                port,
                username,
                fingerprint,
                auth,
            };
            let session = timeout(Duration::from_secs(15), async {
                match &jump {
                    Some(session) => session.connect_via(&config, 0).await,
                    None => {
                        let socket = TcpStream::connect(addr).await?;
                        termferry_ssh::connect_stream(&config, socket).await
                    }
                }
            })
            .await
            .map_err(|_| Event::Timeout)?
            .map_err(Failure::connection)?;
            jump = Some(session);
        }
        jump.ok_or_else(|| Event::Denied.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::ws::WebSocketUpgrade,
        routing::{get, post},
    };
    use futures_util::{SinkExt, StreamExt};
    use serde_json::Value;
    use std::sync::Arc;
    use tokio::{
        net::TcpListener,
        sync::{Semaphore, mpsc},
    };
    use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};
    use uuid::Uuid;

    fn fixture() -> ManagedRoute {
        ManagedRoute {
            target: Target {
                id: "demo".into(),
                label: "demo".into(),
                group_name: String::new(),
                host: "10.10.0.4".into(),
                port: 22,
                username: "dev".into(),
                fingerprint: String::new(),
                identity: "user-key".into(),
            },
            private_key: String::new(),
            password: String::new(),
            passphrase: String::new(),
            jump: None,
        }
    }

    #[tokio::test]
    async fn loopback_and_mixed_dns_answers_cannot_be_used() {
        for host in [
            "localhost",
            "LOCALHOST.",
            "127.0.0.1",
            "[::1]",
            "::ffff:127.0.0.1",
            "metadata.google.internal.",
            "169.254.169.254",
            "fd00:ec2::254",
            "fe80::1%eth0",
        ] {
            assert_eq!(
                resolve(host, 22).await.unwrap_err().code,
                "address_denied",
                "{host}"
            );
        }
        let private = "10.10.0.4:22".parse().unwrap();
        let local = "127.0.0.1:22".parse().unwrap();
        assert_eq!(resolve("10.10.0.4", 22).await.unwrap(), private);
        assert_eq!(
            resolve("[fd12::1]", 22).await.unwrap().to_string(),
            "[fd12::1]:22"
        );
        for answers in [[private, local], [local, private]] {
            assert_eq!(pin_address(answers).unwrap_err().code, "address_denied");
        }
        assert_eq!(pin_address([]).unwrap_err().code, "unreachable");
    }

    #[test]
    fn managed_credentials_never_become_paths() {
        let mut route = fixture();
        validate(&route).unwrap();
        let answer =
            |name: &str| json!({"type":"login","username":name,"password":"fixture"}).to_string();
        assert!(login_reply(&answer("different"), &route, true).is_err());
        assert!(login_reply(&answer("dev"), &route, true).is_ok());
        assert!(login_reply(&answer("dev"), &route, false).is_err());
        assert!(login_reply(r#"{"type":"trust"}"#, &route, true).is_err());
        route.password = "fixture".into();
        assert!(validate(&route).is_ok());
        assert!(matches!(credentials(&route), Auth::Password(_)));
        route.private_key = "/tmp/not-a-key".into();
        assert!(matches!(credentials(&route), Auth::Key { .. }));
        let mut other = route.target.clone();
        assert!(authorization_matches(&route.target, &other));
        other.port += 1;
        assert!(!authorization_matches(&route.target, &other));
        route.target.fingerprint = "malformed".into();
        assert!(validate(&route).is_err());
    }

    #[test]
    fn confirmation_accepts_only_the_requested_pin() {
        for message in [
            r#"{"type":"trust","fingerprint":"other"}"#,
            r#"{"type":"trust","fingerprint":"expected","host":"another"}"#,
            r#"{"type":"trust","fingerprint":"other","fingerprint":"expected"}"#,
            r#"{"type":"connect","fingerprint":"expected"}"#,
        ] {
            assert!(!accepts(message, "expected"));
        }
        assert!(accepts(
            r#"{"type":"trust","fingerprint":"expected"}"#,
            "expected"
        ));
    }

    #[tokio::test]
    async fn websocket_pin_requires_confirmation_and_api_success() {
        timeout(Duration::from_secs(5), async {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let addr = listener.local_addr().unwrap();
            let gateway = Arc::new(Gateway {
                http: reqwest::Client::builder().no_proxy().build().unwrap(),
                api: format!("http://{addr}"),
                origin: String::new(),
                secret: "local-fixture".into(),
                routes: Vec::new(),
                slots: Arc::new(Semaphore::new(1)),
                idle: Duration::from_secs(1),
            });
            let (report, mut pins) = mpsc::channel::<Value>(2);
            let (outcome, mut results) = mpsc::channel(2);
            let reject = Arc::new(std::sync::atomic::AtomicBool::new(true));
            let pin = format!("SHA256:{}", "A".repeat(43));
            let expected = pin.clone();
            let service = Router::new()
                .route(
                    "/internal/web/pin",
                    post(move |Json(payload): Json<Value>| {
                        let report = report.clone();
                        let reject = reject.clone();
                        async move {
                            report.send(payload).await.unwrap();
                            if reject.swap(false, std::sync::atomic::Ordering::SeqCst) {
                                axum::http::StatusCode::FORBIDDEN
                            } else {
                                axum::http::StatusCode::NO_CONTENT
                            }
                        }
                    }),
                )
                .route(
                    "/confirm",
                    get(move |ws: WebSocketUpgrade| {
                        let gateway = gateway.clone();
                        let outcome = outcome.clone();
                        let expected = expected.clone();
                        async move {
                            ws.on_upgrade(move |mut ws| async move {
                                let route = fixture();
                                let result = gateway
                                    .confirm_pin(&mut ws, Uuid::nil(), &route.target, &expected)
                                    .await;
                                outcome.send(result).await.unwrap();
                            })
                        }
                    }),
                );
            let task = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
            for (approved, expected_error) in [
                (false, Some("host_key_rejected")),
                (true, Some("denied")),
                (true, None),
            ] {
                let (mut ws, _) = connect_async(format!("ws://{addr}/confirm")).await.unwrap();
                let prompt = ws.next().await.unwrap().unwrap().into_text().unwrap();
                let decoded: Value = serde_json::from_str(&prompt).unwrap();
                assert_eq!(
                    decoded,
                    json!({
                        "type":"hostKey", "host":"10.10.0.4", "port":22, "fingerprint":pin
                    })
                );
                assert!(pins.try_recv().is_err());
                let response = json!({
                    "type":"trust", "fingerprint":if approved { pin.as_str() } else { "other" }
                });
                ws.send(Frame::Text(response.to_string().into()))
                    .await
                    .unwrap();
                let result = results.recv().await.unwrap();
                assert_eq!(result.err().map(|failure| failure.code), expected_error);
                if approved {
                    assert_eq!(
                        pins.recv().await.unwrap(),
                        json!({
                            "trace":Uuid::nil(), "host":"10.10.0.4", "port":22, "fingerprint":pin
                        })
                    );
                } else {
                    assert!(pins.try_recv().is_err());
                }
            }
            task.abort();
        })
        .await
        .unwrap();
    }
}
