use super::*;

#[test]
fn origin_has_no_device_port_and_keeps_ipv6_authority() {
    let local: SocketAddr = (Ipv4Addr::LOCALHOST, 12345).into();
    for (host, port, secure, expected, origin) in [
        (
            "server.example",
            443,
            true,
            "server.example",
            "https://server.example",
        ),
        ("127.0.0.1", 80, false, "127.0.0.1", "http://127.0.0.1"),
        ("::1", 9443, true, "[::1]:9443", "https://[::1]:9443"),
    ] {
        let target = Target::new(host, port, secure).unwrap();
        assert_eq!(target.host, host);
        assert_eq!(target.server_name.is_some(), secure);
        let mut req = Request::builder()
            .method(Method::POST)
            .uri("/form?item=1")
            .header(header::HOST, local.to_string())
            .header(header::ORIGIN, format!("http://{local}"))
            .header(header::REFERER, format!("http://{local}/start"))
            .header(header::CONNECTION, "close, X-Hop")
            .header("x-hop", "untrusted")
            .header("x-forwarded-host", "outside.invalid")
            .body(())
            .unwrap();
        let url = target.prepare(&mut req, local).unwrap();
        assert_eq!(url.as_str(), format!("{origin}/form?item=1"));
        assert_eq!(req.headers()[header::HOST], expected);
        assert_eq!(req.headers()[header::ORIGIN], origin);
        assert_eq!(req.headers()[header::REFERER], format!("{origin}/start"));
        for key in ["connection", "x-hop", "x-forwarded-host"] {
            assert!(!req.headers().contains_key(key));
        }
    }
}

#[test]
fn rejects_ambiguous_requests() {
    let target = Target::new("server.example", 443, true).unwrap();
    let local: SocketAddr = (Ipv4Addr::LOCALHOST, 12345).into();
    for (uri, header, value) in [
        ("https://server.example/", "accept", "*/*"),
        ("//server.example/path", "accept", "*/*"),
        ("/", "host", "127.0.0.1:12345"),
        ("/", "connection", "keep-alive, Upgrade"),
        ("/", "referer", "http://127.0.0.1:123456/"),
        ("/", "origin", "null"),
    ] {
        let mut req = Request::builder()
            .uri(uri)
            .header(header::HOST, local.to_string())
            .header(header, value)
            .body(())
            .unwrap();
        assert!(target.prepare(&mut req, local).is_err(), "{uri} {header}");
    }
}

#[test]
fn redirects_must_stay_on_the_same_scheme_host_and_port() {
    let base = Url::parse("https://server.example/sub/view").unwrap();
    for (value, expected) in [
        (
            "https://SERVER.example:443/a?q=a%2Fb#part",
            "/a?q=a%2Fb#part",
        ),
        ("../next", "/next"),
        ("?page=2", "/sub/view?page=2"),
    ] {
        assert_eq!(local_redirect(&base, value).unwrap(), expected);
    }
    for value in [
        "http://server.example/",
        "https://server.example:4443/",
        "//outside.invalid/",
        "https://server.example//outside.invalid/",
        "https://user@server.example/",
        "/..//outside.invalid",
        "/\\outside.invalid/",
        "javascript:alert(1)",
    ] {
        assert!(local_redirect(&base, value).is_err(), "{value}");
    }
}

// Generate a short-lived isolated test certificate. No static key or public
// endpoint is needed, and the application trust store is never modified.
#[cfg(unix)]
#[tokio::test]
async fn tls_authenticates_the_selected_host_not_the_gateway() {
    use std::{fs, process::Command};
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            ServerConfig,
            pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        },
    };

    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("cert.cnf"),
        r#"
[req]
distinguished_name = dn
prompt = no
x509_extensions = extensions
[dn]
CN = server.example
[extensions]
basicConstraints = critical,CA:FALSE
subjectAltName = DNS:server.example
extendedKeyUsage = serverAuth
"#,
    )
    .unwrap();
    let result = Command::new("openssl")
        .args([
            "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-config",
            "cert.cnf", "-keyout", "key.pem", "-out", "cert.pem",
        ])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(result.status.success(), "could not create TLS test fixture");
    let cert = CertificateDer::from_pem_file(temp.path().join("cert.pem")).unwrap();
    let key = PrivateKeyDer::from_pem_file(temp.path().join("key.pem")).unwrap();
    let config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    let server = TlsAcceptor::from(Arc::new(config));
    let mut roots = RootCertStore::empty();
    roots.add(cert).unwrap();
    let trusted = tls_connector(roots);

    for (host, connector, accepted) in [
        ("server.example", &trusted, true),
        ("127.0.0.1", &trusted, false),
        ("server.example", &*TLS, false),
    ] {
        let target = Target::new(host, 443, true).unwrap();
        let (client_io, server_io) = tokio::io::duplex(65536);
        let (client, peer) = tokio::join!(
            connector.connect(target.server_name.unwrap(), client_io),
            server.accept(server_io)
        );
        assert_eq!(client.is_ok(), accepted, "{host}");
        if accepted {
            assert_eq!(peer.unwrap().get_ref().1.server_name(), Some(host));
        }
    }
}
