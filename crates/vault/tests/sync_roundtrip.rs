//! Run via scripts/check-stack.mjs. No keychain, user profile or public IdP involved.
use anyhow::{Result, ensure};
use termferry_model::{Host, Identity, Record, RecordData};
use termferry_vault::Store;

async fn login(store: &Store, origin: &str, device: &str) -> Result<()> {
    store
        .login_with_opener(origin, device, |url| {
            let url = url.to_owned();
            ensure!(
                url.starts_with("http://127.0.0.1:"),
                "This fixture only accepts local authorization URLs"
            );
            tokio::spawn(async move {
                let response = reqwest::get(url).await.unwrap();
                assert!(response.status().is_success());
            });
            Ok(())
        })
        .await
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL and OIDC fixture via scripts/check-stack.mjs"]
async fn sync_roundtrip() -> Result<()> {
    let origin = std::env::var("TF_E2E_URL")?;
    ensure!(origin.starts_with("http://127.0.0.1:"));
    let a = Store::ephemeral()?;
    let b = Store::ephemeral()?;
    login(&a, &origin, "Mac").await?;
    ensure!(a.status().approved);
    let mut office = Record::new(RecordData::Host(Host {
        label: "开发端".into(),
        host: "dev.example.org".into(),
        ..Default::default()
    }));
    let identity = Record::new(RecordData::Identity(Identity {
        label: "private".into(),
        password: "test-only-marker".into(),
        ..Default::default()
    }));
    a.put_many(&[office.clone(), identity.clone()])?;
    a.sync().await?;
    login(&b, &origin, "Arm").await?;
    ensure!(!b.status().approved);
    let peer = a
        .devices()
        .await?
        .into_iter()
        .find(|d| d.id == b.status().device_id)
        .unwrap();
    ensure!(!peer.approved && peer.pairing_code == b.status().pairing_code);
    a.approve(&peer).await?;
    b.sync().await?;
    ensure!(b.status().approved);
    ensure!(b.list()?.contains(&office));
    ensure!(!b.list()?.contains(&identity));
    a.set_sync_secrets(true)?;
    b.set_sync_secrets(true)?;
    a.sync().await?;
    b.sync().await?;
    ensure!(b.list()?.contains(&identity));

    let mut other = office.clone();
    if let RecordData::Host(h) = &mut office.data {
        h.label = "工作机".into()
    }
    if let RecordData::Host(h) = &mut other.data {
        h.label = "other".into()
    }
    a.put(&office)?;
    b.put(&other)?;
    a.sync().await?;
    let _ = b.sync().await;
    b.sync().await?;
    ensure!(b.conflicts()?.iter().any(|c| c.id == office.id));
    b.resolve(&office.id, false)?;
    b.sync().await?;
    ensure!(b.list()?.contains(&office));
    a.delete(&office.id)?;
    a.sync().await?;
    b.sync().await?;
    ensure!(!b.list()?.iter().any(|r| r.id == office.id));
    let replacement = Store::ephemeral()?;
    login(&replacement, &origin, "Restore").await?;
    replacement.recover(&a.recovery_code()?).await?;
    replacement.set_sync_secrets(true)?;
    replacement.sync().await?;
    ensure!(replacement.list()?.contains(&identity));
    ensure!(!replacement.list()?.iter().any(|r| r.id == office.id));
    let target = serde_json::json!({"id":"demo","label":"Fixture","group":"Lab","host":"demo.example.org",
        "port":22,"username":"dev","fingerprint":std::env::var("TERMFERRY_TEST_SSH_PIN").unwrap_or_else(|_| format!("SHA256:{}","A".repeat(43))),"identity":"default"});
    reqwest::Client::new()
        .post(format!("{origin}/v1/web-targets"))
        .bearer_auth(a.bearer()?)
        .json(&target)
        .send()
        .await?
        .error_for_status()?;
    a.revoke(&peer.id).await?;
    ensure!(b.sync().await.is_err());
    Ok(())
}
