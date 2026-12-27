//! Loopback-only listeners. Each tunnel owns its accepted streams, so closing
//! one rule cancels those streams without dropping the shared SSH connection.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel,
    client::{ChannelOpenHandle, Msg},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{interval, timeout},
};

use crate::{Session, transport::OPEN_TIMEOUT};

const MAX_STREAMS: usize = 64;

#[derive(Clone, Debug)]
pub enum Forward {
    Local {
        bind: SocketAddr,
        host: String,
        port: u16,
    },
    Remote {
        bind: SocketAddr,
        host: String,
        port: u16,
    },
    Dynamic {
        bind: SocketAddr,
    },
}

type Inbound = (Channel<Msg>, ChannelOpenHandle);
type Registry = HashMap<SocketAddr, mpsc::Sender<Inbound>>;

#[derive(Clone, Default)]
pub(crate) struct Routes(Arc<Mutex<Registry>>);

impl Routes {
    pub(crate) fn dispatch(
        &self,
        address: &str,
        port: u32,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
    ) {
        let (Ok(ip), Ok(port)) = (address.parse::<IpAddr>(), u16::try_from(port)) else {
            return;
        };
        let registry = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(route) = registry.get(&SocketAddr::new(ip, port)) {
            // Dropping the message rejects unregistered or overloaded channels.
            let _ = route.try_send((channel, reply));
        }
    }
    fn register(&self, addr: SocketAddr) -> Result<mpsc::Receiver<Inbound>> {
        let mut registry = self.0.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !registry.contains_key(&addr),
            "Remote forward already active"
        );
        let (tx, rx) = mpsc::channel(16);
        registry.insert(addr, tx);
        Ok(rx)
    }
    fn remove(&self, addr: &SocketAddr) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(addr);
    }
}

#[must_use = "Dropping a tunnel stops forwarding"]
pub struct Tunnel {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    job: JoinHandle<Result<()>>,
}

impl Tunnel {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
    pub fn is_finished(&self) -> bool {
        self.job.is_finished()
    }
    pub async fn close(self) -> Result<()> {
        let _ = self.stop.send(());
        self.job.await?
    }
}

fn validate_target(host: &str, port: u16) -> Result<()> {
    ensure!(
        port > 0,
        "A non-zero forwarding destination port is required"
    );
    ensure!(
        !host.is_empty()
            && host.len() <= 255
            && !host.contains(char::is_control)
            && !host.contains(char::is_whitespace),
        "Invalid forwarding destination"
    );
    Ok(())
}

impl Session {
    /// Open one stream via the authenticated SSH transport. The SSH server
    /// resolves the destination, and the peer identifies the local caller.
    pub async fn direct_stream(
        &self,
        host: &str,
        port: u16,
        peer: SocketAddr,
    ) -> Result<russh::ChannelStream<Msg>> {
        validate_target(host, port)?;
        let channel = timeout(
            OPEN_TIMEOUT,
            self.0.transport.channel_open_direct_tcpip(
                host,
                port.into(),
                peer.ip().to_string(),
                peer.port().into(),
            ),
        )
        .await
        .context("SSH forward timed out")??;
        Ok(channel.into_stream())
    }

    pub async fn forward(&self, rule: Forward) -> Result<Tunnel> {
        ensure!(!self.is_closed(), "SSH connection is closed");
        let bind = match &rule {
            Forward::Local { bind, host, port } | Forward::Remote { bind, host, port } => {
                validate_target(host, *port)?;
                *bind
            }
            Forward::Dynamic { bind } => *bind,
        };
        ensure!(
            bind.ip().is_loopback(),
            "Only loopback listeners are supported"
        );
        let session = self.clone();
        let (stop, rx) = oneshot::channel();
        match rule {
            Forward::Remote { host, port, .. } => {
                // If the UI cancels while the server allocates a port, the job still
                // consumes the response and cancels the listener.
                let (notify, ready) = oneshot::channel();
                let job = tokio::spawn(remote(session, bind, (host, port), rx, notify));
                match ready.await {
                    Ok(addr) => Ok(Tunnel { addr, stop, job }),
                    Err(_) => {
                        job.await??;
                        bail!("Remote listener unavailable")
                    }
                }
            }
            _ => {
                let dest = match rule {
                    Forward::Local { host, port, .. } => Some((host, port)),
                    _ => None,
                };
                let listener = TcpListener::bind(bind)
                    .await
                    .context("Cannot bind forwarding port")?;
                let addr = listener.local_addr()?;
                let job = tokio::spawn(local(session, listener, dest, rx));
                Ok(Tunnel { addr, stop, job })
            }
        }
    }
}

async fn remote(
    session: Session,
    mut addr: SocketAddr,
    target: (String, u16),
    mut stop: oneshot::Receiver<()>,
    ready: oneshot::Sender<SocketAddr>,
) -> Result<()> {
    let transport = &session.0.transport;
    let routes = &session.0.incoming;
    let ip = addr.ip().to_string();
    let port = match timeout(
        OPEN_TIMEOUT,
        transport.tcpip_forward(ip.clone(), addr.port().into()),
    )
    .await
    {
        Ok(result) => result.context("Remote forwarding refused")?,
        Err(_) => {
            // The server may have allocated an unknown port without replying.
            let _ = session.disconnect().await;
            bail!("Remote forwarding timed out. Transport closed.")
        }
    };
    if addr.port() == 0 {
        addr.set_port(port.try_into().context("Invalid remote listener port")?);
        ensure!(addr.port() != 0, "Missing remote listener port");
    }
    let mut incoming = routes.register(addr)?;
    let mut jobs = JoinSet::new();
    let mut tick = interval(Duration::from_secs(1));
    if ready.send(addr).is_ok() {
        loop {
            tokio::select! {
                biased;
                _=&mut stop=>break,
                _=tick.tick()=>if session.is_closed(){break},
                Some(_)=jobs.join_next()=>{},
                item=incoming.recv()=>{
                    let Some((ch,reply))=item else {break};
                    if jobs.len()>=MAX_STREAMS {continue}
                    let (host,port)=target.clone();
                    jobs.spawn(async move{
                        let Ok(Ok(mut local))=timeout(OPEN_TIMEOUT,TcpStream::connect((host.as_str(),port))).await else{return};
                        reply.accept().await;
                        let _=copy_bidirectional(&mut local,&mut ch.into_stream()).await;
                    });
                }
            }
        }
    }
    routes.remove(&addr);
    drop(incoming);
    jobs.shutdown().await;
    if !session.is_closed() {
        timeout(
            OPEN_TIMEOUT,
            transport.cancel_tcpip_forward(ip, u32::from(addr.port())),
        )
        .await
        .context("Cancel remote forward timed out")??;
    }
    Ok(())
}

async fn local(
    session: Session,
    listener: TcpListener,
    target: Option<(String, u16)>,
    mut stop: oneshot::Receiver<()>,
) -> Result<()> {
    let mut jobs = JoinSet::new();
    let mut tick = interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            biased;
            _=&mut stop=>break,
            _=tick.tick()=>if session.is_closed(){break},
            Some(_)=jobs.join_next()=>{},
            incoming=listener.accept(),if jobs.len()<MAX_STREAMS=>{
                let (socket,peer)=incoming?;
                let dest=target.clone();
                let connection=session.clone();
                jobs.spawn(async move{
                    let _=route(connection,socket,peer,dest).await;
                });
            }
        }
    }
    drop(listener);
    jobs.shutdown().await;
    Ok(())
}

async fn route(
    session: Session,
    mut socket: TcpStream,
    peer: SocketAddr,
    target: Option<(String, u16)>,
) -> Result<()> {
    let socks = target.is_none();
    let (host, port) = match target {
        Some(dest) => dest,
        None => timeout(OPEN_TIMEOUT, socks_connect(&mut socket)).await??,
    };
    let mut stream = match session.direct_stream(&host, port, peer).await {
        Ok(stream) => stream,
        Err(_) => {
            if socks {
                socks_reply(&mut socket, 5).await?;
            }
            bail!("SSH forward rejected");
        }
    };
    if socks {
        socks_reply(&mut socket, 0).await?;
    }
    copy_bidirectional(&mut socket, &mut stream).await?;
    Ok(())
}

async fn socks_reply(socket: &mut TcpStream, code: u8) -> Result<()> {
    socket.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    Ok(())
}

/// RFC 1928 CONNECT, local loopback clients only. DNS names stay unresolved
/// until the SSH server connects to the destination. No UDP or BIND mode.
async fn socks_connect(socket: &mut TcpStream) -> Result<(String, u16)> {
    ensure!(socket.read_u8().await? == 5, "Expected SOCKS5");
    let mut methods = vec![0; usize::from(socket.read_u8().await?)];
    socket.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        socket.write_all(&[5, 255]).await?;
        bail!("Unsupported SOCKS5 methods")
    }
    socket.write_all(&[5, 0]).await?;
    let mut header = [0; 4];
    socket.read_exact(&mut header).await?;
    if header[..3] != [5, 1, 0] {
        socks_reply(socket, 7).await?;
        bail!("SOCKS5 CONNECT required");
    }
    let host = match header[3] {
        1 => Ipv4Addr::from(socket.read_u32().await?).to_string(),
        3 => {
            let mut name = vec![0; usize::from(socket.read_u8().await?)];
            socket.read_exact(&mut name).await?;
            String::from_utf8(name)?
        }
        4 => Ipv6Addr::from(socket.read_u128().await?).to_string(),
        _ => {
            socks_reply(socket, 8).await?;
            bail!("Invalid SOCKS5 address type");
        }
    };
    let port = socket.read_u16().await?;
    validate_target(&host, port)?;
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn exchange(packet: &[u8]) -> (Vec<u8>, Result<(String, u16)>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut server, _) = listener.accept().await.unwrap();
        client.write_all(packet).await.unwrap();
        client.shutdown().await.unwrap();
        let result = socks_connect(&mut server).await;
        server.shutdown().await.unwrap();
        let mut reply = vec![];
        client.read_to_end(&mut reply).await.unwrap();
        (reply, result)
    }

    #[tokio::test]
    async fn socks_domain_resolution_is_deferred() {
        let (reply, dest) = exchange(b"\x05\x01\x00\x05\x01\x00\x03\x07example\x01\xbb").await;
        assert_eq!(reply, [5, 0]);
        assert_eq!(dest.unwrap(), ("example".into(), 443));
    }
    #[tokio::test]
    async fn rejects_socks_bind_and_password_method() {
        let (reply, result) = exchange(&[5, 1, 2]).await;
        assert!(result.is_err());
        assert_eq!(reply, [5, 255]);
        let (reply, result) = exchange(&[5, 1, 0, 5, 2, 0, 1]).await;
        assert!(result.is_err());
        assert_eq!(reply[3], 7);
    }
}
