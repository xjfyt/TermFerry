use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel, Disconnect,
    client::{self, KeyboardInteractiveAuthResponse as Reply, Msg},
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::{OnceCell, oneshot},
    time::timeout,
};
use zeroize::Zeroize;

use crate::forward::Routes;

pub(crate) const OPEN_TIMEOUT: Duration = Duration::from_secs(20);

/// Deliberately not Debug or Serialize. A host pin is the complete OpenSSH
/// SHA256 fingerprint, obtained separately and confirmed before authentication.
#[derive(Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub fingerprint: String,
    pub auth: Auth,
}

pub struct Challenge {
    pub name: String,
    pub instructions: String,
    /// The boolean indicates whether the server requests visible input.
    pub prompts: Vec<(String, bool)>,
}

/// Dropping the sender cancels the login.
pub type PromptHandler = Arc<dyn Fn(Challenge) -> oneshot::Receiver<Vec<String>> + Send + Sync>;

#[derive(Clone)]
pub enum Auth {
    Password(String),
    Key {
        private_key: String,
        passphrase: Option<String>,
    },
    KeyFile {
        path: PathBuf,
        passphrase: Option<String>,
    },
    KeyboardInteractive(PromptHandler),
}

impl Drop for Auth {
    fn drop(&mut self) {
        match self {
            Self::Password(password) => password.zeroize(),
            Self::Key {
                private_key,
                passphrase,
            } => {
                private_key.zeroize();
                passphrase.zeroize();
            }
            Self::KeyFile { passphrase, .. } => passphrase.zeroize(),
            Self::KeyboardInteractive(_) => {}
        }
    }
}

/// Safe categories for callers that need to localize sign-in errors without
/// disclosing any details of the key, credential, or transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectFailure {
    HostKeyChanged,
    AuthRejected,
    InvalidKey,
}

impl std::fmt::Display for ConnectFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::HostKeyChanged => {
                "SSH host key mismatch. Verify the key independently before reconnecting."
            }
            Self::AuthRejected => "SSH authentication rejected",
            Self::InvalidKey => "Cannot unlock SSH identity. Check key format and passphrase.",
        })
    }
}

impl std::error::Error for ConnectFailure {}

enum Trust {
    Probe(oneshot::Sender<String>),
    Pinned(String),
    Deny,
}

pub(crate) struct Handler {
    trust: Trust,
    incoming: Routes,
    hint: Arc<OnceLock<&'static str>>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        if let Trust::Pinned(expected) = &self.trust {
            return Ok(*expected == fingerprint);
        }
        if let Trust::Probe(tx) = std::mem::replace(&mut self.trust, Trust::Deny) {
            let _ = tx.send(fingerprint);
        }
        // Probing never leads to a trusted session, even for a known fingerprint.
        Ok(false)
    }

    // Only retain an allowlisted OS family from the accepted server identity.
    // It is a display hint, never a trust or authorization decision.
    async fn kex_done(
        &mut self,
        _: Option<&[u8]>,
        _: &russh::Names,
        session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if let Some(hint) = crate::os::banner(session.remote_sshid()) {
            let _ = self.hint.set(hint);
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        // Never block the transport event loop on DNS, connect or a full queue.
        self.incoming
            .dispatch(connected_address, connected_port, channel, reply);
        Ok(())
    }

    // russh accepts several unsolicited channel types by default. Dropping
    // the reply handle explicitly declines these features.
    async fn server_channel_open_session(
        &mut self,
        _: Channel<Msg>,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn server_channel_open_agent_forward(
        &mut self,
        _: Channel<Msg>,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn server_channel_open_x11(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn server_channel_open_direct_tcpip(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _: Channel<Msg>,
        _: &str,
        _: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn options(seconds: u64) -> Arc<client::Config> {
    Arc::new(client::Config {
        keepalive_interval: (seconds != 0).then(|| Duration::from_secs(seconds.min(86_400))),
        keepalive_max: 3,
        channel_buffer_size: 64,
        ..Default::default()
    })
}

fn endpoint(host: &str, port: u16) -> Result<(&str, u16)> {
    ensure!(port != 0, "SSH port must be non-zero");
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    ensure!(
        !host.is_empty() && !host.contains(char::is_whitespace) && !host.contains(char::is_control),
        "Invalid SSH hostname"
    );
    Ok((host, port))
}

async fn socket(host: &str, port: u16) -> Result<TcpStream> {
    timeout(OPEN_TIMEOUT, TcpStream::connect(endpoint(host, port)?))
        .await
        .context("SSH TCP connection timed out")?
        .context("Cannot connect to SSH host")
}

/// Extract the host public key from a verified key exchange. This function
/// sends no password, private key, user name or authentication request.
pub async fn probe(host: &str, port: u16) -> Result<String> {
    probe_stream(socket(host, port).await?).await
}

async fn probe_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
) -> Result<String> {
    let (tx, mut rx) = oneshot::channel();
    let handler = Handler {
        trust: Trust::Probe(tx),
        incoming: Routes::default(),
        hint: Arc::default(),
    };
    let result = timeout(
        OPEN_TIMEOUT,
        client::connect_stream(options(0), stream, handler),
    )
    .await
    .context("SSH host key negotiation timed out")?;
    if let Ok(fp) = rx.try_recv() {
        return Ok(fp);
    }
    result.context("SSH host key negotiation failed")?;
    bail!("SSH host did not present a host key")
}

pub async fn connect(config: &Config) -> Result<Session> {
    connect_with_keepalive(config, 0).await
}

/// A zero interval disables keepalives. Intervals above a day are capped.
pub async fn connect_with_keepalive(config: &Config, seconds: u64) -> Result<Session> {
    validate(config)?;
    let socket = socket(&config.host, config.port).await?;
    socket.set_nodelay(true)?;
    establish(config, socket, seconds, None).await
}

fn validate(config: &Config) -> Result<()> {
    endpoint(&config.host, config.port)?;
    ensure!(!config.username.trim().is_empty(), "SSH username required");
    ensure!(
        config.fingerprint.starts_with("SHA256:") && config.fingerprint.len() == 50,
        "Confirm the SSH host key before connecting"
    );
    Ok(())
}

/// Uses the supplied TCP connection without re-resolving the configured host.
pub async fn connect_stream(config: &Config, socket: TcpStream) -> Result<Session> {
    validate(config)?;
    socket.set_nodelay(true)?;
    establish(config, socket, 0, None).await
}

async fn establish<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    config: &Config,
    socket: S,
    seconds: u64,
    jump: Option<Session>,
) -> Result<Session> {
    let incoming = Routes::default();
    let hint = Arc::default();
    let handler = Handler {
        trust: Trust::Pinned(config.fingerprint.clone()),
        incoming: incoming.clone(),
        hint: Arc::clone(&hint),
    };
    let mut transport = timeout(
        OPEN_TIMEOUT,
        client::connect_stream(options(seconds), socket, handler),
    )
    .await
    .context("SSH negotiation timed out")?
    .map_err(|err| match err {
        russh::Error::UnknownKey => ConnectFailure::HostKeyChanged.into(),
        other => anyhow::Error::new(other).context("SSH negotiation failed"),
    })?;
    let ok = timeout(
        Duration::from_secs(120),
        authenticate(&mut transport, config),
    )
    .await
    .context("SSH authentication timed out")??;
    ensure!(ok, ConnectFailure::AuthRejected);
    Ok(Session(Arc::new(Connection {
        host_key: config.fingerprint.clone(),
        transport,
        incoming,
        os_hint: hint.get().copied(),
        os: OnceCell::new(),
        _jump: jump,
    })))
}

async fn authenticate(transport: &mut client::Handle<Handler>, config: &Config) -> Result<bool> {
    let username = config.username.as_str();
    match &config.auth {
        Auth::Password(password) => Ok(transport
            .authenticate_password(username, password.as_str())
            .await?
            .success()),
        Auth::Key { .. } | Auth::KeyFile { .. } => {
            let auth = config.auth.clone();
            // Reading and decrypting an encrypted private key can take long
            // enough to stall unrelated network sessions if run on the UI task.
            let private = tokio::task::spawn_blocking(move || -> Result<_> {
                let mut file;
                let (secret, passphrase) = match &auth {
                    Auth::Key {
                        private_key,
                        passphrase,
                    } => (private_key, passphrase),
                    Auth::KeyFile { path, passphrase } => {
                        use std::io::Read;
                        let key_file =
                            std::fs::File::open(path).context("Cannot open identity file")?;
                        ensure!(
                            key_file.metadata()?.is_file(),
                            "Expected a regular identity file"
                        );
                        file = zeroize::Zeroizing::new(String::new());
                        key_file.take(1024 * 1024 + 1).read_to_string(&mut file)?;
                        ensure!(file.len() <= 1024 * 1024, "Identity file too large");
                        (&*file, passphrase)
                    }
                    _ => unreachable!(),
                };
                decode_secret_key(secret, passphrase.as_deref().filter(|p| !p.is_empty()))
                    .map_err(|_| ConnectFailure::InvalidKey.into())
            })
            .await??;
            let hash = transport.best_supported_rsa_hash().await?.flatten();
            Ok(transport
                .authenticate_publickey(
                    username,
                    PrivateKeyWithHashAlg::new(Arc::new(private), hash),
                )
                .await?
                .success())
        }
        Auth::KeyboardInteractive(prompt) => {
            let mut reply = transport
                .authenticate_keyboard_interactive_start(username, None::<String>)
                .await?;
            for _ in 0..16 {
                match reply {
                    Reply::Success => return Ok(true),
                    Reply::Failure { .. } => return Ok(false),
                    Reply::InfoRequest {
                        name,
                        instructions,
                        prompts,
                    } => {
                        let count = prompts.len();
                        ensure!(count <= 32, "Too many SSH prompts");
                        let answers = if count == 0 {
                            Vec::new()
                        } else {
                            prompt(Challenge {
                                name,
                                instructions,
                                prompts: prompts.into_iter().map(|p| (p.prompt, p.echo)).collect(),
                            })
                            .await
                            .context("SSH login canceled")?
                        };
                        ensure!(answers.len() == count, "Incomplete SSH challenge");
                        reply = transport
                            .authenticate_keyboard_interactive_respond(answers)
                            .await?;
                    }
                }
            }
            bail!("Too many SSH challenge rounds")
        }
    }
}

pub(crate) struct Connection {
    host_key: String,
    pub(crate) transport: client::Handle<Handler>,
    pub(crate) incoming: Routes,
    pub(crate) os_hint: Option<&'static str>,
    pub(crate) os: OnceCell<Option<&'static str>>,
    _jump: Option<Session>,
}

#[derive(Clone)]
pub struct Session(pub(crate) Arc<Connection>);

impl Session {
    async fn jump_stream(&self, host: &str, port: u16) -> Result<russh::ChannelStream<Msg>> {
        let (host, port) = endpoint(host, port)?;
        let channel = timeout(
            OPEN_TIMEOUT,
            self.0
                .transport
                .channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0),
        )
        .await
        .context("SSH jump channel timed out")?
        .context("Cannot open jump channel to target")?;
        Ok(channel.into_stream())
    }

    /// Resolve and connect from the authenticated jump host. A separate SSH
    /// key exchange probes the final destination, without sending credentials.
    pub async fn probe_via(&self, host: &str, port: u16) -> Result<String> {
        probe_stream(self.jump_stream(host, port).await?).await
    }

    /// Pinned nested SSH over direct-tcpip. No local port or agent forwarding.
    pub async fn connect_via(&self, config: &Config, keepalive: u64) -> Result<Session> {
        validate(config)?;
        let stream = self.jump_stream(&config.host, config.port).await?;
        establish(config, stream, keepalive, Some(self.clone())).await
    }

    /// Compare the live transport, not the host name or authentication scope.
    pub fn same_transport(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Two sessions may reach the same server through different saved aliases.
    /// This is a conservative check for recursive copies, never an authorization.
    pub fn same_host_key(&self, other: &Self) -> bool {
        self.0.host_key == other.0.host_key
    }

    pub fn is_closed(&self) -> bool {
        self.0.transport.is_closed()
    }

    /// Disconnect the whole transport. Closing only one view must close its channel instead.
    pub async fn disconnect(&self) -> Result<()> {
        if !self.is_closed() {
            timeout(
                OPEN_TIMEOUT,
                self.0
                    .transport
                    .disconnect(Disconnect::ByApplication, "", ""),
            )
            .await??;
        }
        Ok(())
    }
}

#[derive(Hash, Eq, PartialEq)]
struct PoolKey {
    scope: String,
    host: String,
    port: u16,
    username: String,
    pin: String,
    method: std::mem::Discriminant<Auth>,
    keepalive: u64,
}

type Lease = tokio::sync::Mutex<Weak<Connection>>;

/// No secrets are cached. The caller must include account, route and identity
/// revision in the scope. A new login can proceed concurrently for a different host.
#[derive(Clone, Default)]
pub struct SessionPool(Arc<Mutex<HashMap<PoolKey, Arc<Lease>>>>);

impl SessionPool {
    pub async fn acquire(&self, scope: &str, config: &Config) -> Result<Session> {
        self.acquire_with_keepalive(scope, config, 0).await
    }
    pub async fn acquire_with_keepalive(
        &self,
        scope: &str,
        config: &Config,
        seconds: u64,
    ) -> Result<Session> {
        ensure!(!scope.is_empty(), "Connection scope required");
        let key = PoolKey {
            scope: scope.to_owned(),
            keepalive: seconds,
            host: config.host.clone(),
            port: config.port,
            username: config.username.clone(),
            pin: config.fingerprint.clone(),
            method: std::mem::discriminant(&config.auth),
        };
        let slot = {
            let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
            entries.retain(|_, entry| {
                Arc::strong_count(entry) > 1
                    || entry
                        .try_lock()
                        .map_or(true, |lease| lease.strong_count() != 0)
            });
            entries.entry(key).or_default().clone()
        };
        // Briefly coalesce simultaneous logins to one saved endpoint. A slow
        // handshake must not serialize multiple tabs behind its full timeout.
        let Ok(mut lease) = timeout(Duration::from_millis(750), slot.lock()).await else {
            return connect_with_keepalive(config, seconds).await;
        };
        if let Some(connection) = lease.upgrade().filter(|c| !c.transport.is_closed()) {
            return Ok(Session(connection));
        }
        let session = connect_with_keepalive(config, seconds).await?;
        *lease = Arc::downgrade(&session.0);
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn stalled_login_does_not_block_other_tabs() -> Result<()> {
        // No SSH banner is returned. Every tab must reach TCP before any
        // login completes, even when using exactly the same saved endpoint.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let config = Config {
            host: "127.0.0.1".into(),
            port: listener.local_addr()?.port(),
            username: "demo".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
            auth: Auth::Password(String::new()),
        };
        let pool = SessionPool::default();
        let mut attempts = tokio::task::JoinSet::new();
        for _ in 0..12 {
            let (pool, config) = (pool.clone(), config.clone());
            attempts.spawn(async move { pool.acquire("same", &config).await });
        }
        let mut clients = Vec::new();
        timeout(Duration::from_secs(5), async {
            for _ in 0..12 {
                clients.push(listener.accept().await?.0);
            }
            Ok::<_, std::io::Error>(())
        })
        .await??;
        assert_eq!(attempts.len(), 12);
        attempts.shutdown().await;
        Ok(())
    }

    #[test]
    fn keepalives_are_opt_in_and_bounded() {
        assert_eq!(options(0).keepalive_interval, None);
        assert_eq!(options(8).keepalive_interval, Some(Duration::from_secs(8)));
        assert_eq!(
            options(u64::MAX).keepalive_interval,
            Some(Duration::from_secs(86_400))
        );
    }
}
