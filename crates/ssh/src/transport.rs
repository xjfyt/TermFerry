use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel, Disconnect,
    client::{self, KeyboardInteractiveAuthResponse as Reply, Msg},
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key},
};
use tokio::{net::TcpStream, sync::oneshot, time::timeout};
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

enum Trust {
    Probe(oneshot::Sender<String>),
    Pinned(String),
    Deny,
}

pub(crate) struct Handler {
    trust: Trust,
    incoming: Routes,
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

fn options() -> Arc<client::Config> {
    Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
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
    let stream = socket(host, port).await?;
    let (tx, mut rx) = oneshot::channel();
    let handler = Handler {
        trust: Trust::Probe(tx),
        incoming: Routes::default(),
    };
    let result = timeout(
        OPEN_TIMEOUT,
        client::connect_stream(options(), stream, handler),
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
    validate(config)?;
    connect_stream(config, socket(&config.host, config.port).await?).await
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
    let incoming = Routes::default();
    let handler = Handler {
        trust: Trust::Pinned(config.fingerprint.clone()),
        incoming: incoming.clone(),
    };
    let mut transport = timeout(
        OPEN_TIMEOUT,
        client::connect_stream(options(), socket, handler),
    )
    .await
    .context("SSH negotiation timed out")?
    .map_err(|err| match err {
        russh::Error::UnknownKey => anyhow::anyhow!(
            "SSH host key mismatch. Verify the key independently before reconnecting."
        ),
        other => anyhow::Error::new(other).context("SSH negotiation failed"),
    })?;
    let ok = timeout(
        Duration::from_secs(120),
        authenticate(&mut transport, config),
    )
    .await
    .context("SSH authentication timed out")??;
    ensure!(ok, "SSH authentication rejected");
    Ok(Session(Arc::new(Connection {
        transport,
        incoming,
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
                decode_secret_key(secret, passphrase.as_deref().filter(|p| !p.is_empty())).map_err(
                    |_| {
                        anyhow::anyhow!(
                            "Cannot unlock SSH identity. Check key format and passphrase."
                        )
                    },
                )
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
    pub(crate) transport: client::Handle<Handler>,
    pub(crate) incoming: Routes,
}

#[derive(Clone)]
pub struct Session(pub(crate) Arc<Connection>);

impl Session {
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
}

type Lease = tokio::sync::Mutex<Weak<Connection>>;

/// No secrets are cached. The caller must include account, route and identity
/// revision in the scope. A new login can proceed concurrently for a different host.
#[derive(Clone, Default)]
pub struct SessionPool(Arc<Mutex<HashMap<PoolKey, Arc<Lease>>>>);

impl SessionPool {
    pub async fn acquire(&self, scope: &str, config: &Config) -> Result<Session> {
        ensure!(!scope.is_empty(), "Connection scope required");
        let key = PoolKey {
            scope: scope.to_owned(),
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
        let mut lease = slot.lock().await;
        if let Some(connection) = lease.upgrade().filter(|c| !c.transport.is_closed()) {
            return Ok(Session(connection));
        }
        let session = connect(config).await?;
        *lease = Arc::downgrade(&session.0);
        Ok(session)
    }
}
