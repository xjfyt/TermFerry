mod managed;
mod policy;

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
};
use managed::Failure;
use policy::Route;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{env, sync::Arc, time::Duration};
use termferry_ssh::Pty;
use termferry_web::{Event, Lease, Redeem, Report, digest, gateway_secret};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{self, timeout},
};
use uuid::Uuid;

struct Gateway {
    http: Client,
    api: String,
    origin: String,
    secret: String,
    routes: Vec<Route>,
    slots: Arc<Semaphore>,
    idle: Duration,
}

type WsResult<T> = Result<T, Event>;
const MAX_MSG: usize = 64 * 1024;
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

fn number(name: &str, default: usize, max: usize) -> Result<usize> {
    match env::var(name) {
        Ok(value) => {
            let n = value.parse::<usize>()?;
            ensure!(n > 0 && n <= max, "invalid {name}");
            Ok(n)
        }
        Err(_) => Ok(default),
    }
}

fn exact_origin(s: &str) -> Result<String> {
    let url = Url::parse(s)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || local && url.scheme() == "http",
        "public origin requires HTTPS"
    );
    let origin = url.origin().ascii_serialization();
    ensure!(
        s.trim_end_matches('/') == origin,
        "use exact browser origin without a path"
    );
    Ok(origin)
}

impl Gateway {
    async fn load() -> Result<Self> {
        let secret = gateway_secret()
            .context("TF_GATEWAY_SECRET must contain at least 32 printable characters")?;
        let api = env::var("TF_GATEWAY_API")?;
        let endpoint = Url::parse(&api)?;
        ensure!(
            matches!(endpoint.scheme(), "https" | "http")
                && endpoint.host().is_some()
                && endpoint.username().is_empty()
                && endpoint.password().is_none()
                && endpoint.query().is_none()
                && endpoint.fragment().is_none()
                && endpoint.path() == "/",
            "invalid TF_GATEWAY_API"
        );
        let routes: Vec<Route> = match env::var_os("TF_GATEWAY_ROUTES") {
            Some(path) => serde_json::from_slice(&tokio::fs::read(path).await?)
                .context("invalid gateway routes file")?,
            None => Vec::new(),
        };
        for r in &routes {
            r.validate()?;
        }
        Ok(Self {
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()?,
            api: api.trim_end_matches('/').to_owned(),
            origin: exact_origin(&env::var("TF_GATEWAY_ORIGIN")?)?,
            secret,
            routes,
            slots: Arc::new(Semaphore::new(number("TF_GATEWAY_MAX_SESSIONS", 16, 1024)?)),
            idle: Duration::from_secs(number("TF_GATEWAY_IDLE_SECS", 900, 86400)? as u64),
        })
    }

    async fn post(&self, action: &str, body: &impl Serialize) -> WsResult<reqwest::Response> {
        let res = self
            .http
            .post(format!("{}/internal/web/{}", self.api, action))
            .bearer_auth(&self.secret)
            .json(body)
            .send()
            .await
            .map_err(|_| Event::TransportError)?;
        match res.status() {
            StatusCode::GONE => Err(Event::Expired),
            code if code.is_success() => Ok(res),
            _ => Err(Event::Denied),
        }
    }

    async fn watch(&self, trace: Uuid) -> Event {
        loop {
            time::sleep(Duration::from_secs(2)).await;
            if let Err(reason) = self.post("heartbeat", &trace).await {
                return reason;
            }
        }
    }

    async fn static_session(
        &self,
        lease: &Lease,
        hello: &Hello,
    ) -> WsResult<(termferry_ssh::Session, Pty)> {
        let mut allowed = self.routes.iter().filter(|r| r.matches(&lease.target));
        let route = allowed.next().ok_or(Event::Denied)?;
        if allowed.next().is_some() {
            return Err(Event::Denied);
        }
        timeout(Duration::from_secs(15), async {
            let config = route.config().await?;
            let socket = TcpStream::connect(route.addr()).await?;
            let session = termferry_ssh::connect_stream(&config, socket).await?;
            let pty = session.pty(hello.cols, hello.rows).await?;
            anyhow::Ok((session, pty))
        })
        .await
        .map_err(|_| Event::Timeout)?
        .map_err(|_| Event::SshFailed)
    }

    async fn session(
        &self,
        ws: &mut WebSocket,
        lease: &Lease,
        hello: &Hello,
    ) -> Result<(), Failure> {
        let (session, mut pty) = if let Some(blob) = &lease.managed {
            let session = self.managed_session(ws, lease, blob).await?;
            let pty = timeout(Duration::from_secs(10), session.pty(hello.cols, hello.rows))
                .await
                .map_err(|_| Event::Timeout)?
                .map_err(|_| Event::SshFailed)?;
            (session, pty)
        } else {
            self.static_session(lease, hello).await?
        };
        let outcome = async {
            self.post(
                "report",
                &Report {
                    trace: lease.trace,
                    event: Event::Opened,
                },
            )
            .await?;
            send(
                ws,
                Message::Text(json!({"type":"ready"}).to_string().into()),
            )
            .await?;
            bridge(ws, &mut pty, self.idle).await
        }
        .await;
        let _ = timeout(Duration::from_secs(2), async {
            let _ = pty.close().await;
            let _ = session.disconnect().await;
        })
        .await;
        outcome.map_err(Into::into)
    }

    async fn open(&self, ws: &mut WebSocket, cookie_hash: String) -> Result<(), Failure> {
        let hello = match timeout(Duration::from_secs(5), ws.recv()).await {
            Ok(Some(Ok(Message::Text(text)))) if text.len() <= 512 => {
                serde_json::from_str::<Hello>(&text).map_err(|_| Event::Denied)?
            }
            _ => return Err(Event::Denied.into()),
        };
        dimensions(hello.cols, hello.rows)?;
        if hello.ticket.len() != 64 || !hello.ticket.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(Event::Denied.into());
        }
        let lease: Lease = self
            .post(
                "redeem",
                &Redeem {
                    ticket: hello.ticket.clone(),
                    cookie_hash,
                },
            )
            .await?
            .json()
            .await
            .map_err(|_| Event::Denied)?;
        // Keep revocation checks independent from a blocked WS or SSH write.
        let outcome = tokio::select! {
            reason=self.watch(lease.trace)=>Err(reason.into()),
            result=self.session(ws,&lease,&hello)=>result,
        };
        let event = outcome
            .err()
            .map(|failure| failure.event)
            .unwrap_or(Event::Closed);
        let _ = self
            .post(
                "report",
                &Report {
                    trace: lease.trace,
                    event,
                },
            )
            .await;
        outcome
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    ticket: String,
    cols: u32,
    rows: u32,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Control {
    Resize { cols: u32, rows: u32 },
}

fn dimensions(cols: u32, rows: u32) -> WsResult<()> {
    if (2..=500).contains(&cols) && (1..=300).contains(&rows) {
        Ok(())
    } else {
        Err(Event::Denied)
    }
}

async fn send(ws: &mut WebSocket, frame: Message) -> WsResult<()> {
    timeout(SEND_TIMEOUT, ws.send(frame))
        .await
        .map_err(|_| Event::Timeout)?
        .map_err(|_| Event::TransportError)
}

async fn bridge(ws: &mut WebSocket, pty: &mut Pty, idle: Duration) -> WsResult<()> {
    let deadline = time::sleep(idle);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _=&mut deadline=>return Err(Event::Idle),
            packet=pty.recv()=>match packet.map_err(|_| Event::SshFailed)?{
                Some(bytes)=>for part in bytes.chunks(MAX_MSG){
                    send(ws, Message::Binary(part.to_vec().into())).await?;
                },
                None=>return Ok(()),
            },
            frame=ws.recv()=>match frame.transpose().map_err(|_|Event::TransportError)?{
                None|Some(Message::Close(_))=>return Ok(()),
                Some(Message::Binary(data)) if !data.is_empty()=>{
                    timeout(SEND_TIMEOUT,pty.write(&data)).await.map_err(|_|Event::Timeout)?
                        .map_err(|_|Event::SshFailed)?;
                    deadline.as_mut().reset(time::Instant::now()+idle);
                }
                Some(Message::Text(text))=>{
                    let Control::Resize{cols,rows}=serde_json::from_str(&text).map_err(|_|Event::Denied)?;
                    dimensions(cols,rows)?;
                    timeout(SEND_TIMEOUT,pty.resize(cols,rows)).await.map_err(|_|Event::Timeout)?
                        .map_err(|_|Event::SshFailed)?;
                }
                _=>{}
            }
        }
    }
}

fn cookie_digest(headers: &HeaderMap) -> Option<String> {
    let mut values = headers
        .get_all("cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(';'))
        .filter_map(|v| v.trim().strip_prefix("tf_session="));
    let token = values.next()?;
    if values.next().is_some()
        || token.len() != 43
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return None;
    }
    Some(digest(token))
}

async fn upgrade(
    State(app): State<Arc<Gateway>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let mut origins = headers.get_all("origin").iter();
    if origins.next().and_then(|v| v.to_str().ok()) != Some(app.origin.as_str())
        || origins.next().is_some()
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let cookie = cookie_digest(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let slot = app
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    Ok(ws
        .max_message_size(MAX_MSG)
        .max_frame_size(MAX_MSG)
        .on_upgrade(move |mut ws| async move {
            let _slot = slot;
            let result = match app.open(&mut ws, cookie).await {
                Ok(()) => json!({"type":"exit","reason":"closed"}),
                Err(e) => json!({"type":"error","reason":e.code}),
            };
            let _ = send(&mut ws, Message::Text(result.to_string().into())).await;
            let _ = send(&mut ws, Message::Close(None)).await;
        }))
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = Arc::new(Gateway::load().await?);
    let bind = env::var("TF_GATEWAY_BIND").unwrap_or_else(|_| "127.0.0.1:8081".into());
    let listener = TcpListener::bind(&bind).await?;
    let service = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/terminal", get(upgrade))
        .with_state(config);
    axum::serve(listener, service).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cookie_must_be_unambiguous() {
        let mut headers = HeaderMap::new();
        let v = format!("other=a; tf_session={}", "x".repeat(43));
        headers.insert("cookie", v.parse().unwrap());
        assert_eq!(cookie_digest(&headers), Some(digest(&"x".repeat(43))));
        headers.append("cookie", v.parse().unwrap());
        assert_eq!(cookie_digest(&headers), None);
    }
    #[test]
    fn origin_restrictions() {
        assert!(exact_origin("https://console.example.org").is_ok());
        assert!(exact_origin("http://console.example.org").is_err());
        assert!(exact_origin("https://console.example.org/login").is_err());
        assert!(exact_origin("http://127.0.0.1:8090").is_ok());
    }
    #[test]
    fn protocol_limits() {
        assert!(dimensions(1, 24).is_err());
        assert!(dimensions(80, 24).is_ok());
        assert!(dimensions(500, 301).is_err());
        assert!(
            serde_json::from_str::<Control>(
                r#"{"type":"resize","rows":25,"cols":80,"host":"attacker"}"#
            )
            .is_err()
        );
    }
}
