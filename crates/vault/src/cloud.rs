use super::*;
use anyhow::bail;
use crypto::{proof, seal, unseal};
use reqwest::{RequestBuilder, Response, StatusCode};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::Url;

/// A URL-free classification for hosts that cannot display raw HTTP errors.
/// Only a transport interruption can warrant an immediate sync retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFailure {
    Transport,
    Timeout,
    Tls,
    Unauthorized,
    RateLimited,
    Server,
    Response,
    Storage,
    Records,
    Concurrent,
}

impl SyncFailure {
    fn from_status(status: StatusCode) -> Self {
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Self::Unauthorized,
            StatusCode::TOO_MANY_REQUESTS => Self::RateLimited,
            _ if status.is_server_error() => Self::Server,
            _ => Self::Response,
        }
    }

    pub fn classify(error: &anyhow::Error) -> Option<Self> {
        if let Some(explicit) = error.downcast_ref::<Self>() {
            return Some(*explicit);
        }
        if error.is::<rusqlite::Error>() {
            return Some(Self::Storage);
        }
        // Message strings can contain addresses or be replaced by anyhow
        // context. Use reqwest's typed causes even for nested failures.
        let http = error.downcast_ref::<reqwest::Error>()?;
        if let Some(status) = http.status() {
            return Some(Self::from_status(status));
        }
        if http.is_timeout() {
            return Some(Self::Timeout);
        }
        // tokio-rustls marks rejected handshakes as InvalidData. The HTTP
        // connector can nest that io::Error inside another one.
        if http.is_connect()
            && http.url().is_some_and(|url| url.scheme() == "https")
            && error.chain().any(|source| {
                let mut inner = source.downcast_ref::<std::io::Error>();
                while let Some(io) = inner {
                    if io.kind() == std::io::ErrorKind::InvalidData {
                        return true;
                    }
                    inner = io.get_ref().and_then(|e| e.downcast_ref());
                }
                false
            })
        {
            return Some(Self::Tls);
        }
        // reqwest also labels truncated response bodies as decode errors.
        // Our response decoders all read JSON. A complete but invalid JSON
        // document should surface as a bad response, never be retried here.
        let truncated = http.is_decode() && !error.chain().any(|e| e.is::<serde_json::Error>());
        if http.is_connect() || http.is_request() || http.is_body() || truncated {
            return Some(Self::Transport);
        }
        Some(Self::Response)
    }
}

impl std::fmt::Display for SyncFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Transport => "Sync connection interrupted",
            Self::Timeout => "Sync request timed out",
            Self::Tls => "Secure connection failed",
            Self::Unauthorized => "Session expired or revoked",
            Self::RateLimited => "Too many sync requests",
            Self::Server => "Sync server unavailable",
            Self::Response => "Invalid sync response",
            Self::Storage => "Cannot access local vault",
            Self::Records => "Cannot read encrypted sync record",
            Self::Concurrent => "Concurrent changes. Sync will retry.",
        })
    }
}

#[derive(Deserialize)]
struct Start {
    url: String,
    state: String,
}
#[derive(Deserialize)]
struct Session {
    token: String,
    subject: String,
}

#[derive(Deserialize)]
pub(crate) struct RemoteDevice {
    #[serde(default)]
    managed_ready: bool,
    #[serde(default)]
    pub(crate) web_appearance: bool,
    #[serde(default)]
    managed_public: Option<String>,
    #[serde(default)]
    delegated: bool,
    id: String,
    name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    arch: String,
    #[serde(default)]
    version: String,
    last_active: Option<i64>,
    public_key: String,
    status: String,
    envelope: Option<String>,
    #[serde(default)]
    delegated_envelope: Option<String>,
    pub(crate) vault_id: String,
    pub(crate) epoch: String,
}

#[derive(Clone)]
pub(crate) struct Auth {
    pub(crate) server: String,
    pub(crate) token: String,
    pub(crate) id: String,
}

impl Auth {
    pub(crate) fn check(&self, p: &Profile) -> Result<()> {
        ensure!(
            self.token == p.token && self.id == p.id && self.server == p.server,
            "Session changed"
        );
        Ok(())
    }
}

pub(crate) async fn send(request: RequestBuilder) -> Result<Response> {
    let response = request.send().await.context("Cannot reach sync server")?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = match status {
        StatusCode::UNAUTHORIZED => "Session expired. Sign in again.".to_owned(),
        StatusCode::FORBIDDEN => "Device or account is not authorized.".to_owned(),
        _ => format!("TermFerry API returned {status}"),
    };
    Err(anyhow::Error::msg(SyncFailure::from_status(status)).context(message))
}

fn trusted_url(url: &str) -> Result<Url> {
    let parsed = Url::parse(url)?;
    ensure!(
        parsed.host().is_some() && parsed.username().is_empty() && parsed.password().is_none(),
        "Invalid server"
    );
    ensure!(
        parsed.scheme() == "https"
            || (parsed.scheme() == "http"
                && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
        "Use HTTPS or a loopback address"
    );
    Ok(parsed)
}

/// Canonical account boundary for login and mobile server selection.
pub fn normalize_sync_server(server: &str) -> Result<String> {
    let value = server.trim();
    ensure!(
        !value.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\'),
        "Invalid server"
    );
    let parsed = trusted_url(value)?;
    ensure!(
        parsed.query().is_none() && parsed.fragment().is_none() && parsed.port() != Some(0),
        "Invalid server URL"
    );
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

async fn read_code(stream: &mut TcpStream, state: &str) -> Result<String> {
    let mut req = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let n = stream.read(&mut buffer).await?;
        ensure!(n > 0 && req.len() + n <= 16384, "Invalid callback");
        req.extend_from_slice(&buffer[..n]);
        if req.windows(4).any(|b| b == b"\r\n\r\n") {
            break;
        }
    }
    let text = std::str::from_utf8(&req)?;
    let mut parts = text
        .lines()
        .next()
        .context("Missing callback")?
        .split_whitespace();
    ensure!(parts.next() == Some("GET"), "Invalid method");
    let path = parts.next().context("Missing redirect URI")?;
    ensure!(path.starts_with("/callback?"), "Unexpected callback path");
    let url = Url::parse(&format!("http://127.0.0.1{path}"))?;
    let mut query = url.query_pairs();
    ensure!(
        query.clone().any(|(k, v)| k == "state" && v == state),
        "Invalid callback state"
    );
    let code = query
        .find(|(k, v)| k == "code" && !v.is_empty())
        .context("Missing authorization code")?
        .1
        .into_owned();
    // The code exchange has not happened yet. Serve a static page without
    // echoing any callback parameters or loading resources from the network.
    let page = concat!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nCache-Control: no-store\r\n",
        "Content-Type: text/html;charset=utf-8\r\nReferrer-Policy: no-referrer\r\n",
        "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; ",
        "base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n",
        include_str!("callback.html")
    );
    let _ = stream.write_all(page.as_bytes()).await;
    Ok(code)
}

async fn callback(listener: TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut socket, _) = listener.accept().await?;
        if let Ok(Ok(code)) = timeout(Duration::from_secs(3), read_code(&mut socket, state)).await {
            return Ok(code);
        }
        let _ = socket
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
    }
}

impl Store {
    pub(crate) fn session(&self) -> Result<Auth> {
        let db = self.db();
        let p = &db.profile;
        ensure!(!p.token.is_empty(), "Sign in first");
        Ok(Auth {
            server: p.server.clone(),
            token: p.token.clone(),
            id: p.id.clone(),
        })
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub async fn login(&self, server: &str, name: &str) -> Result<()> {
        ensure!(
            !self.is_ephemeral(),
            "Cloud login requires persistent system credential storage"
        );
        self.login_with_opener(server, name, |url| {
            open::that_detached(url)
                .map_err(|_| anyhow::anyhow!("Could not start the system browser"))
        })
        .await
    }

    /// The opener must return immediately. The callback listener is active on
    /// loopback and is released on completion, cancellation or timeout.
    pub async fn login_with_opener(
        &self,
        server: &str,
        name: &str,
        opener: impl FnOnce(&str) -> Result<()> + Send,
    ) -> Result<()> {
        let port = std::env::var("TERMFERRY_CALLBACK_PORT")
            .ok()
            .map(|s| s.parse::<u16>())
            .transpose()?
            .unwrap_or(0);
        self.login_with_callback_port(server, name, port, opener)
            .await
    }

    /// Native hosts can select a registered loopback port without modifying
    /// the process environment. Zero asks the OS to choose an available port.
    pub async fn login_with_callback_port(
        &self,
        server: &str,
        name: &str,
        port: u16,
        opener: impl FnOnce(&str) -> Result<()> + Send,
    ) -> Result<()> {
        let _lock = self.0.sync_gate.lock().await;
        let server = normalize_sync_server(server)?;
        let server = server.as_str();
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.len() <= 100,
            "Device name must be 1–100 bytes"
        );
        {
            let db = self.db();
            ensure!(
                db.profile.server.is_empty() || db.profile.server == server,
                "This profile belongs to another server. Create a separate TERMFERRY_HOME."
            );
        }
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .context("Cannot bind OAuth loopback listener")?;
        let redirect = format!("http://{}/callback", listener.local_addr()?);
        let verifier = Zeroizing::new(encoded(random()));
        let challenge = encoded(Sha256::digest(verifier.as_bytes()));
        let start: Start = send(
            self.0
                .http
                .post(format!("{server}/v1/auth/desktop/start"))
                .json(&json!({"redirect_uri":redirect,"challenge":challenge})),
        )
        .await?
        .json()
        .await?;
        ensure!(!start.state.is_empty(), "Missing OAuth state");
        trusted_url(&start.url)?;
        opener(&start.url)?;
        let code = timeout(Duration::from_secs(180), callback(listener, &start.state))
            .await
            .context("Sign-in timed out")??;
        let session: Session = send(
            self.0
                .http
                .post(format!("{server}/v1/auth/desktop/finish"))
                .json(&json!({"state":start.state,"verifier":verifier.as_str(),"code":code})),
        )
        .await?
        .json()
        .await?;
        ensure!(
            !session.token.is_empty() && !session.subject.is_empty(),
            "Invalid session"
        );
        let auth = self.register(server, name, session).await?;
        self.refresh(&auth).await?;
        // A successful managed sign-in includes the first pull, even when the
        // periodic worker is backing off after an expired session.
        if self.status().approved {
            self.sync_locked().await?;
        }
        self.0.wake.notify_one();
        Ok(())
    }

    async fn register(&self, server: &str, name: &str, session: Session) -> Result<Auth> {
        let (id, pk, secret, master) = {
            let db = self.db();
            let p = &db.profile;
            ensure!(
                p.account.is_empty() || p.account == session.subject,
                "Sign-in account differs from local vault"
            );
            (
                p.id.clone(),
                public(&p.private),
                encoded(p.secret),
                Zeroizing::new(p.master.unwrap_or_else(random)),
            )
        };
        let body = json!({"managed_v1":true,"id":id,"name":name,"platform":std::env::consts::OS,
            "arch":std::env::consts::ARCH,"version":env!("CARGO_PKG_VERSION"),"public_key":pk,
            "device_secret":secret, "recovery_hash":hex::encode(Sha256::digest(proof(&master).as_bytes())),
            "envelope":seal(&pk,&master)?});
        let d: RemoteDevice = send(
            self.0
                .http
                .post(format!("{server}/v1/devices"))
                .bearer_auth(&session.token)
                .json(&body),
        )
        .await?
        .json()
        .await?;
        ensure!(
            d.id == id && d.public_key == pk && d.status != "revoked",
            "Registration mismatch or revoked device"
        );
        Uuid::parse_str(&d.vault_id)?;
        Uuid::parse_str(&d.epoch)?;
        self.update(|p| {
            ensure!(
                p.vault.is_empty() || p.vault == d.vault_id,
                "Server returned a different vault"
            );
            p.name = d.name;
            p.server = server.to_owned();
            p.token = session.token.clone();
            p.account = session.subject;
            p.vault = d.vault_id;
            if p.epoch.is_empty() {
                p.epoch = d.epoch;
            }
            Ok(())
        })?;
        self.session()
    }

    pub(crate) async fn refresh(&self, auth: &Auth) -> Result<RemoteDevice> {
        let res = self
            .0
            .http
            .get(format!("{}/v1/devices/me", auth.server))
            .bearer_auth(&auth.token)
            .send()
            .await?;
        if matches!(
            res.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.update(|p| {
                auth.check(p)?;
                p.token.zeroize();
                Ok(())
            })?;
            bail!(SyncFailure::Unauthorized);
        }
        let d: RemoteDevice = res.error_for_status()?.json().await?;
        let needs_key = {
            let db = self.db();
            let p = &db.profile;
            auth.check(p)?;
            ensure!(
                d.id == p.id && d.vault_id == p.vault && d.public_key == public(&p.private),
                "Device or vault changed"
            );
            if d.status == "pending" {
                ensure!(!p.unlocked(), "Device is no longer trusted");
                let changed = p.managed != d.managed_ready;
                drop(db);
                if changed {
                    self.update(|p| {
                        auth.check(p)?;
                        p.managed = d.managed_ready;
                        Ok(())
                    })?;
                }
                return Ok(d);
            }
            ensure!(d.status == "trusted", "Device unavailable");
            !p.unlocked() || p.delegated_key.is_some() != d.delegated
        };
        if needs_key {
            self.update(|p| {
                auth.check(p)?;
                let envelope = if d.delegated {
                    &d.delegated_envelope
                } else {
                    &d.envelope
                }
                .as_deref()
                .context(SyncFailure::Records)?;
                let received =
                    Zeroizing::new(unseal(&p.private, envelope).context(SyncFailure::Records)?);
                ensure!(
                    p.master.is_none() || !d.delegated,
                    "Unexpected device downgrade"
                );
                if d.delegated {
                    p.delegated_key = Some(*received);
                } else {
                    if let Some(key) = p.delegated_key {
                        ensure!(
                            key == crypto::derive(&received, b"records"),
                            "Wrong recovery key"
                        );
                        p.delegated_key.zeroize();
                    }
                    p.master = Some(*received);
                }
                Ok(())
            })?;
        }
        let mut ready = d.managed_ready;
        if !ready
            && !d.delegated
            && let Some(public_key) = &d.managed_public
        {
            // A self-hosted managed account delegates only its records key.
            // The recovery secret, local unlock key and device private key never leave.
            let records = Zeroizing::new({
                let db = self.db();
                auth.check(&db.profile)?;
                db.profile.records_key().context("Device is locked")?
            });
            let envelope = seal(public_key, &records)?;
            send(
                self.0
                    .http
                    .post(format!("{}/v1/devices/managed", auth.server))
                    .bearer_auth(&auth.token)
                    .json(&json!({"envelope":envelope})),
            )
            .await?;
            ready = true;
        }
        if self.db().profile.managed != ready {
            self.update(|p| {
                auth.check(p)?;
                p.managed = ready;
                Ok(())
            })?;
        }
        Ok(d)
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        let auth = self.session()?;
        let list: Vec<RemoteDevice> = send(
            self.0
                .http
                .get(format!("{}/v1/devices", auth.server))
                .bearer_auth(&auth.token),
        )
        .await?
        .json()
        .await?;
        Ok(list
            .into_iter()
            .map(|d| Device {
                id: d.id,
                name: d.name,
                platform: d.platform,
                arch: d.arch,
                version: d.version,
                last_active: d.last_active,
                approved: d.status == "trusted",
                revoked: d.status == "revoked",
                pairing_code: pairing(&d.public_key),
                public_key: d.public_key,
            })
            .collect())
    }
    pub async fn approve(&self, d: &Device) -> Result<()> {
        let auth = self.session()?;
        let id = Uuid::parse_str(&d.id)?;
        ensure!(!d.approved && !d.revoked, "Not pending approval");
        let key = Zeroizing::new(self.db().profile.master.context("Approval required")?);
        let body = json!({"public_key":d.public_key,"envelope":seal(&d.public_key,&key)?});
        send(
            self.0
                .http
                .post(format!("{}/v1/devices/{id}/approve", auth.server))
                .bearer_auth(&auth.token)
                .json(&body),
        )
        .await?;
        Ok(())
    }
    pub async fn revoke(&self, id: &str) -> Result<()> {
        let auth = self.session()?;
        let id = Uuid::parse_str(id)?;
        send(
            self.0
                .http
                .post(format!("{}/v1/devices/{id}/revoke", auth.server))
                .bearer_auth(&auth.token)
                .json(&json!({})),
        )
        .await?;
        if id.to_string() == auth.id {
            self.logout()?;
        }
        Ok(())
    }
    pub async fn recover(&self, code: &str) -> Result<()> {
        let _guard = self.0.sync_gate.lock().await;
        let auth = self.session()?;
        let master = Zeroizing::new(crypto::parse(
            code.trim()
                .strip_prefix("TF1-")
                .context("Invalid recovery code")?,
        )?);
        let pk = public(&self.db().profile.private);
        let body = json!({"proof":proof(&master),"envelope":seal(&pk,&master)?});
        send(
            self.0
                .http
                .post(format!("{}/v1/devices/{}/recover", auth.server, auth.id))
                .bearer_auth(&auth.token)
                .json(&body),
        )
        .await?;
        self.refresh(&auth).await?;
        self.0.wake.notify_one();
        Ok(())
    }
    pub fn logout(&self) -> Result<()> {
        let session = self.session().ok();
        self.update(|p| {
            p.token.zeroize();
            Ok(())
        })?;
        self.db().error = None;
        if let (Some(auth), Ok(rt)) = (session, tokio::runtime::Handle::try_current()) {
            let req = self
                .0
                .http
                .post(format!("{}/v1/logout", auth.server))
                .bearer_auth(&auth.token);
            rt.spawn(async move {
                let _ = req.send().await;
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sync_diagnostics_distinguish_broken_connections_from_rejected_responses() -> Result<()>
    {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(4))
            .build()?;
        for (scheme, status, length, expected) in [
            ("http", 0, 0, SyncFailure::Transport),
            ("https", 200, 4, SyncFailure::Tls),
            ("http", 200, 4, SyncFailure::Response),
            ("http", 200, 16, SyncFailure::Transport),
            ("http", 401, 4, SyncFailure::Unauthorized),
            ("http", 403, 4, SyncFailure::Unauthorized),
            ("http", 429, 4, SyncFailure::RateLimited),
            ("http", 503, 4, SyncFailure::Server),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
            let address = listener.local_addr()?;
            let serve = async {
                let (mut connection, _) = listener.accept().await?;
                let mut input = [0; 4096];
                assert!(connection.read(&mut input).await? > 0);
                if status != 0 {
                    // Plain text in place of a TLS handshake or a JSON body.
                    let response = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Length: {length}\r\nConnection: close\r\n\r\nhtml"
                    );
                    connection.write_all(response.as_bytes()).await?;
                    connection.shutdown().await?;
                    let _ = connection.read_to_end(&mut Vec::new()).await;
                }
                Ok::<_, anyhow::Error>(())
            };
            let client = async {
                let response = send(http.get(format!("{scheme}://{address}/sample"))).await?;
                Ok::<_, anyhow::Error>(response.json::<serde_json::Value>().await?)
            };
            let (server, result) = timeout(Duration::from_secs(5), async {
                tokio::join!(serve, client)
            })
            .await?;
            server?;
            let error = result.unwrap_err().context("Sync pull failed");
            assert_eq!(
                SyncFailure::classify(&error),
                Some(expected),
                "{scheme} {status}"
            );
        }
        Ok(())
    }

    #[test]
    fn device_metadata_is_optional_for_older_servers() {
        let mut value = serde_json::json!({
            "id": "example", "name": "Laptop", "public_key": "",
            "status": "trusted", "vault_id": "sample", "epoch": "one"
        });
        let legacy: RemoteDevice = serde_json::from_value(value.clone()).unwrap();
        assert!(legacy.platform.is_empty() && legacy.arch.is_empty() && legacy.version.is_empty());
        assert_eq!(legacy.last_active, None);
        value["platform"] = "macos".into();
        value["arch"] = "aarch64".into();
        value["version"] = "1.0".into();
        value["last_active"] = 1_700_000_000.into();
        let current: RemoteDevice = serde_json::from_value(value).unwrap();
        assert_eq!(current.platform, "macos");
        assert_eq!(current.arch, "aarch64");
        assert_eq!(current.version, "1.0");
        assert_eq!(current.last_active, Some(1_700_000_000));
    }

    #[test]
    fn desktop_server_requires_confidential_transport() {
        for good in ["http://127.0.0.1:8080", "https://sync.example.org"] {
            assert!(trusted_url(good).is_ok());
        }
        for bad in [
            "http://example.org",
            "file:///tmp/x",
            "https://user@host",
            "http://localhost.example.org",
        ] {
            assert!(trusted_url(bad).is_err());
        }
    }

    #[tokio::test]
    async fn occupied_callback_port_fails_before_browser_or_server() -> Result<()> {
        let occupied = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = occupied.local_addr()?.port();
        let origin = format!("http://127.0.0.1:{port}");
        let store = Store::ephemeral()?;
        let err = store
            .login_with_callback_port(&origin, "Phone", port, |_| panic!("unexpected browser"))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "Cannot bind OAuth loopback listener");
        assert!(store.status().server.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn callback_rejects_wrong_state_and_accepts_the_following_redirect() -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let browser = async {
            let http = reqwest::Client::builder().no_proxy().build()?;
            for (state, expected) in [
                ("other", StatusCode::BAD_REQUEST),
                ("valid", StatusCode::OK),
            ] {
                let url = format!("http://{addr}/callback?state={state}&code=test-code");
                let reply = http.get(url).send().await?;
                assert_eq!(reply.status(), expected);
                if expected == StatusCode::OK {
                    assert_eq!(reply.headers()["cache-control"], "no-store");
                    assert_eq!(reply.headers()["referrer-policy"], "no-referrer");
                    assert!(reply.headers().contains_key("content-security-policy"));
                }
                let content = reply.text().await?;
                assert!(!content.contains("test-code"));
                assert_eq!(
                    content.contains("Return to TermFerry"),
                    expected == StatusCode::OK
                );
            }
            Ok::<_, anyhow::Error>(())
        };
        let (code, ()) = timeout(Duration::from_secs(5), async {
            tokio::try_join!(callback(listener, "valid"), browser)
        })
        .await??;
        assert_eq!(code, "test-code");
        Ok(())
    }
}
