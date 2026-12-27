//! One HTTP loopback origin per browser. Only the selected SSH destination
//! receives requests. No resolver, proxy settings or automatic redirects.
use std::{
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode, Version,
    body::{Bytes, Incoming},
    header::{self, HeaderName, HeaderValue},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use termferry_ssh::Session;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        ClientConfig, RootCertStore,
        crypto::{CryptoProvider, ring},
        pki_types::ServerName,
    },
};
use url::{Position, Url};

use crate::session::Event;

#[cfg(test)]
mod tests;

type Body = UnsyncBoxBody<Bytes, hyper::Error>;
const MAX_CONNECTIONS: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

fn provider() -> Arc<CryptoProvider> {
    // Use the same provider as the mobile sync client. ring is deprecated
    // for its lack of post-quantum support in rustls 0.23.48+.
    #[allow(deprecated)]
    Arc::new(ring::default_provider())
}

fn tls_connector(roots: RootCertStore) -> TlsConnector {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring supports default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

static TLS: LazyLock<TlsConnector> = LazyLock::new(|| {
    tls_connector(RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    ))
});

pub(crate) struct Target {
    origin: Url,
    host: String,
    port: u16,
    server_name: Option<ServerName<'static>>,
}

impl Target {
    pub(crate) fn new(host: &str, port: u16, https: bool) -> Result<Self> {
        let scheme = if https { "https" } else { "http" };
        let authority = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let origin = Url::parse(&format!("{scheme}://{authority}:{port}/"))?;
        let host = origin
            .host_str()
            .context("missing host")?
            .trim_matches(['[', ']'])
            .to_owned();
        let server_name = https
            .then(|| ServerName::try_from(host.clone()))
            .transpose()?;
        Ok(Self {
            origin,
            host,
            port,
            server_name,
        })
    }

    pub(crate) async fn serve(
        self,
        session: Session,
        rule: &str,
        events: mpsc::Sender<Event>,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        if *stop.borrow() {
            return Ok(());
        }
        tokio::select! {
            _ = stop.changed() => return Ok(()),
            ready = events.send(Event::Forwarded { rule: rule.to_owned(), port: addr.port() }) => ready?,
        }
        let target = Arc::new(self);
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => break,
                Some(_) = connections.join_next() => {},
                next = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let (socket, peer) = next?;
                    let target = Arc::clone(&target);
                    let session = session.clone();
                    connections.spawn(async move {
                        let request = target.serve_one(&session, socket, addr, peer);
                        let _ = timeout(REQUEST_TIMEOUT, request).await;
                    });
                }
            }
        }
        drop(listener);
        connections.shutdown().await;
        Ok(())
    }

    async fn serve_one(
        &self,
        session: &Session,
        socket: TcpStream,
        addr: SocketAddr,
        peer: SocketAddr,
    ) {
        // Hyper drives the upstream connection separately while the body
        // streams. Dropping this request also aborts that driver, even when
        // the client leaves mid-response or the whole SSH job is cancelled.
        let drivers = Mutex::new(JoinSet::new());
        let service = service_fn(|mut request| {
            let drivers = &drivers;
            async move {
                let reply = match self.prepare(&mut request, addr) {
                    Err(_) => error(StatusCode::BAD_REQUEST),
                    Ok(url) => self
                        .send(session, peer, request, &url, drivers)
                        .await
                        .unwrap_or_else(|_| error(StatusCode::BAD_GATEWAY)),
                };
                Ok::<_, Infallible>(reply)
            }
        });
        let _ = hyper::server::conn::http1::Builder::new()
            .keep_alive(false)
            .serve_connection(TokioIo::new(socket), service)
            .await;
    }

    fn prepare<B>(&self, request: &mut Request<B>, addr: SocketAddr) -> Result<Url> {
        let uri = request.uri();
        ensure!(uri.scheme().is_none() && uri.authority().is_none());
        let path = uri.path_and_query().context("missing path")?.as_str();
        ensure!(path.starts_with('/') && !path.starts_with("//") && !path.contains('\\'));
        ensure!(matches!(
            *request.method(),
            Method::GET
                | Method::HEAD
                | Method::POST
                | Method::PUT
                | Method::DELETE
                | Method::PATCH
                | Method::OPTIONS
        ));
        let url = self.origin.join(path)?;
        ensure!(url.origin() == self.origin.origin());
        *request.version_mut() = Version::HTTP_11;
        let headers = request.headers_mut();
        ensure!(
            headers.get_all(header::HOST).iter().count() == 1
                && headers[header::HOST] == addr.to_string()
        );
        let local = format!("http://{addr}");
        let remote = &self.origin[..Position::BeforePath];
        if let Some(origin) = headers.get(header::ORIGIN) {
            ensure!(
                headers.get_all(header::ORIGIN).iter().count() == 1 && origin == local.as_str()
            );
            headers.insert(header::ORIGIN, remote.parse()?);
        }
        if let Some(referer) = headers.get(header::REFERER) {
            let path = referer
                .to_str()?
                .strip_prefix(&local)
                .context("bad referer")?;
            ensure!(path.starts_with('/'));
            headers.insert(header::REFERER, format!("{remote}{path}").parse()?);
        }
        strip_hop_headers(headers)?;
        for key in [
            "forwarded",
            "x-forwarded-for",
            "x-forwarded-host",
            "x-forwarded-port",
            "x-forwarded-proto",
            "x-real-ip",
            "x-original-url",
            "x-rewrite-url",
        ] {
            headers.remove(key);
        }
        headers.insert(
            header::HOST,
            self.origin[Position::BeforeHost..Position::AfterPort].parse()?,
        );
        Ok(url)
    }

    async fn send(
        &self,
        session: &Session,
        peer: SocketAddr,
        request: Request<Incoming>,
        url: &Url,
        drivers: &Mutex<JoinSet<()>>,
    ) -> Result<Response<Body>> {
        let stream = session.direct_stream(&self.host, self.port, peer).await?;
        let mut response = if let Some(name) = &self.server_name {
            let stream = TLS.connect(name.clone(), stream).await?;
            exchange(stream, request, drivers).await?
        } else {
            exchange(stream, request, drivers).await?
        };
        ensure!(!response.status().is_informational());
        let headers = response.headers_mut();
        strip_hop_headers(headers)?;
        for key in [
            "refresh",
            "alt-svc",
            "link",
            "report-to",
            "reporting-endpoints",
            "nel",
            "access-control-allow-origin",
            "access-control-allow-credentials",
        ] {
            headers.remove(key);
        }
        if let Some(location) = headers.get(header::LOCATION) {
            ensure!(headers.get_all(header::LOCATION).iter().count() == 1);
            headers.insert(header::LOCATION, local_redirect(url, location.to_str()?)?);
        }
        Ok(response.map(|body| body.boxed_unsync()))
    }
}

async fn exchange(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    request: Request<Incoming>,
    drivers: &Mutex<JoinSet<()>>,
) -> Result<Response<Incoming>> {
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    drivers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .spawn(async move {
            let _ = connection.await;
        });
    Ok(sender.send_request(request).await?)
}

fn local_redirect(base: &Url, location: &str) -> Result<HeaderValue> {
    ensure!(!location.contains('\\'));
    let url = base.join(location)?;
    ensure!(url.origin() == base.origin() && url.username().is_empty() && url.password().is_none());
    let path = &url[Position::BeforePath..];
    ensure!(!path.starts_with("//"));
    Ok(path.parse()?)
}

fn strip_hop_headers(headers: &mut HeaderMap) -> Result<()> {
    ensure!(!headers.contains_key(header::UPGRADE));
    let mut nominated = Vec::new();
    for value in headers.get_all(header::CONNECTION) {
        for name in value.to_str()?.split(',') {
            let name = HeaderName::from_bytes(name.trim().as_bytes())?;
            ensure!(name != header::UPGRADE);
            nominated.push(name);
        }
    }
    for name in nominated {
        headers.remove(name);
    }
    for key in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "proxy-authorization",
        "proxy-authenticate",
        "te",
        "trailer",
        "transfer-encoding",
    ] {
        headers.remove(key);
    }
    Ok(())
}

fn error(status: StatusCode) -> Response<Body> {
    let message = status.canonical_reason().unwrap_or("Error");
    let body = Full::new(Bytes::from_static(message.as_bytes())).map_err(|never| match never {});
    let mut response = Response::new(body.boxed_unsync());
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
