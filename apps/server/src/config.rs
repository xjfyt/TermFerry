use anyhow::{Context, Result, ensure};
use std::env;
use url::Url;

pub struct Config {
    pub public_url: String,
    pub issuer: String,
    pub discovery: String,
    pub web_id: String,
    pub web_secret: String,
    pub desktop_id: String,
    pub subject: String,
    pub desktop_subject: String,
    pub bootstrap: bool,
}

pub fn required(name: &str) -> Result<String> {
    env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("missing {name}"))
}

// Plain HTTP is only allowed for loopback development, never for LAN addresses.
pub fn trusted_url(s: &str) -> bool {
    let Ok(url) = Url::parse(s) else { return false };
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    (url.scheme() == "https" || (local && url.scheme() == "http"))
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

impl Config {
    pub fn load() -> Result<Self> {
        if env::var("TF_MANAGED_KEY").is_ok_and(|value| !value.is_empty()) {
            ensure!(termferry_web::managed_enabled(), "Invalid TF_MANAGED_KEY");
        }
        let public_url = required("TF_PUBLIC_URL")?.trim_end_matches('/').to_owned();
        let issuer = required("TF_OIDC_ISSUER")?;
        let discovery = env::var("TF_OIDC_DISCOVERY_URL").unwrap_or_else(|_| {
            format!(
                "{}/.well-known/openid-configuration",
                issuer.trim_end_matches('/')
            )
        });
        ensure!(
            trusted_url(&public_url)
                && Url::parse(&public_url)?.origin().ascii_serialization() == public_url,
            "TF_PUBLIC_URL must be an HTTPS origin (HTTP only on loopback)"
        );
        ensure!(
            trusted_url(&issuer) && !issuer.contains('?') && trusted_url(&discovery),
            "invalid OIDC issuer or discovery URL"
        );
        let subject = required("TF_OIDC_SUBJECT")?;
        let desktop_subject =
            env::var("TF_OIDC_DESKTOP_SUBJECT").unwrap_or_else(|_| subject.clone());
        ensure!(!desktop_subject.trim().is_empty(), "empty desktop subject");
        Ok(Self {
            public_url,
            issuer,
            discovery,
            subject,
            desktop_subject,
            web_id: required("TF_WEB_CLIENT_ID")?,
            web_secret: required("TF_WEB_CLIENT_SECRET")?,
            desktop_id: required("TF_DESKTOP_CLIENT_ID")?,
            bootstrap: env::var("TF_ALLOW_BOOTSTRAP").as_deref() == Ok("true"),
        })
    }

    // Pin the account namespace to the issuer too, including when configuration changes.
    pub fn owner(&self) -> String {
        crate::auth::digest(&format!("{}\0{}", self.issuer, self.subject))
    }
}
