//! Run via scripts/check-stack.mjs. No keychain, user profile or public IdP involved.
use anyhow::{Result, ensure};
use termferry_model::{Host, Identity, KnownHost, Record, RecordData};
use termferry_vault::Store;
use zeroize::Zeroizing;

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
    let managed = std::env::var("TF_EXPECT_MANAGED").as_deref() == Ok("1");
    let a = Store::ephemeral()?;
    let mobile_dir = tempfile::tempdir()?;
    let mobile_path = mobile_dir.path().join("vault.sqlite3");
    let device_key = Zeroizing::new(termferry_record_crypto::random());
    let b = Store::open_mobile(&mobile_path, device_key.clone())?;
    login(&a, &origin, "Mac").await?;
    ensure!(a.status().approved);
    ensure!(a.status().sync_secrets);
    ensure!(a.status().managed == managed);
    ensure!(!a.status().delegated);
    let mut office = Record::new(RecordData::Host(Host {
        label: "开发端".into(),
        host: "dev.example.org".into(),
        theme: "forest".into(),
        tags: vec!["lab".into()],
        ..Default::default()
    }));
    let identity = Record::new(RecordData::Identity(Identity {
        label: "private".into(),
        password: "test-only-marker".into(),
        ..Default::default()
    }));
    if let RecordData::Host(h) = &mut office.data {
        h.username = "dev".into();
        h.identity_id = Some(identity.id.clone());
    }
    a.put_many(&[office.clone(), identity.clone()])?;
    if let RecordData::Host(h) = &office.data {
        a.remember_os(h, "ubuntu")?;
    }
    a.sync().await?;
    ensure!(a.sync_counts().hosts == (1, 1));
    ensure!(a.sync_counts().paused == 0);
    ensure!(a.sync_counts().identities == (1, 1));
    let http = reqwest::Client::new();
    let targets = http
        .get(format!("{origin}/v1/web-targets"))
        .bearer_auth(a.bearer()?)
        .send()
        .await?
        .error_for_status()?
        .json::<Vec<serde_json::Value>>()
        .await?;
    if managed {
        let target = targets
            .iter()
            .find(|t| t["id"] == office.id.as_str())
            .expect("managed host is listed");
        ensure!(target["managed"] == true && target["host"] == "dev.example.org");
        ensure!(
            target["group"].is_string()
                && target["label"] == "开发端"
                && target["username"] == "dev"
        );
        ensure!(target["icon"] == "ubuntu" && target["tags"][0] == "lab");
        ensure!(target["terminal"]["theme"] == "forest" && target["terminal"]["font_size"] == 20);
        ensure!(target["colors"]["background"] == termferry_model::terminal_palette("forest").0);
        ensure!(target["available"] == true && target["can_prompt"] == false);
        let empty = Record::new(RecordData::Host(Host {
            host: "login.example.org".into(),
            ..Default::default()
        }));
        a.put(&empty)?;
        a.sync().await?;
        let listed = http
            .get(format!("{origin}/v1/web-targets"))
            .bearer_auth(a.bearer()?)
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<serde_json::Value>>()
            .await?;
        ensure!(
            listed
                .iter()
                .any(|t| t["id"] == empty.id && t["available"] == false && t["can_prompt"] == true)
        );
        a.delete(&empty.id)?;
        a.sync().await?;
        ensure!(target.get("password").is_none() && target.get("private_key").is_none());
        ensure!(!serde_json::to_string(&targets)?.contains("test-only-marker"));
    } else {
        ensure!(targets.is_empty());
    }
    let confirmed = KnownHost {
        host: "dev.example.org".into(),
        port: 22,
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
    };
    ensure!(a.trust_host(confirmed.clone())?);
    a.sync().await?;
    let pin = a
        .list()?
        .into_iter()
        .find(|r| matches!(&r.data, RecordData::KnownHost(k) if k == &confirmed))
        .expect("confirmed key is in the source vault");
    login(&b, &origin, "Arm").await?;
    ensure!(b.status().approved == managed);
    ensure!(b.status().delegated == managed);
    if managed {
        ensure!(b.list()?.contains(&identity) && b.list()?.contains(&office));
    }
    let peer = a
        .devices()
        .await?
        .into_iter()
        .find(|d| d.id == b.status().device_id)
        .unwrap();
    ensure!(peer.approved == managed && peer.pairing_code == b.status().pairing_code);
    if !managed {
        a.approve(&peer).await?;
    }
    b.sync().await?;
    ensure!(b.status().approved);
    ensure!(b.list()?.contains(&office));
    ensure!(b.status().sync_secrets);
    ensure!(b.list()?.contains(&identity));
    ensure!(a.sync_counts().identities == (1, 1));
    ensure!(b.sync_counts().identities == (1, 1));
    ensure!(b.list()?.contains(&pin) && b.conflicts()?.is_empty());
    if let RecordData::Host(h) = &office.data {
        ensure!(b.os_icon(h) == "ubuntu");
    }
    ensure!(!b.trust_host(KnownHost {
        fingerprint: format!("SHA256:{}", "B".repeat(43)),
        ..confirmed
    })?);
    a.delete(&pin.id)?;
    a.sync().await?;
    b.sync().await?;
    ensure!(b.list()?.contains(&pin) && b.conflicts()?.len() == 1);
    b.resolve(&pin.id, false)?;
    ensure!(!b.list()?.contains(&pin));

    let mut other = office.clone();
    if let RecordData::Host(h) = &mut office.data {
        h.label = "工作机".into()
    }
    if let RecordData::Host(h) = &mut other.data {
        h.label = "other".into()
    }
    a.put(&office)?;
    b.apply_batch(
        std::slice::from_ref(&other),
        &[],
        Some(("mobile.state", "offline edit")),
    )?;
    // Restart before the phone has had a chance to upload its change.
    drop(b);
    let b = Store::open_mobile(&mobile_path, device_key)?;
    ensure!(b.status().approved && b.status().device_id == peer.id);
    ensure!(b.status().pending == 1);
    ensure!(b.preference("mobile.state")?.as_deref() == Some("offline edit"));
    a.sync().await?;
    b.sync().await?;
    ensure!(b.conflicts()?.is_empty());
    ensure!(b.sync_counts().hosts == (2, 2));
    ensure!(b.list()?.contains(&office));
    a.sync().await?;
    let fork = a.list()?.into_iter().find(|r| r.id!=office.id &&
        matches!(&r.data,RecordData::Host(h) if h.label.starts_with("other · ⧉ ") && h.identity_id.as_ref()==Some(&identity.id)))
        .expect("concurrent host edit is recoverable");
    ensure!(b.list()?.contains(&fork));
    ensure!(a.preference("mobile.state")?.is_none());
    // Divergent passwords also converge without plaintext in web metadata.
    let mut left = identity.clone();
    let mut right = identity.clone();
    if let RecordData::Identity(i) = &mut left.data {
        i.password = "fixture-left".into();
    }
    if let RecordData::Identity(i) = &mut right.data {
        i.password = "fixture-right".into();
    }
    a.put(&left)?;
    b.put(&right)?;
    a.sync().await?;
    b.sync().await?;
    a.sync().await?;
    ensure!(a.sync_counts().identities == (2, 2));
    ensure!(b.sync_counts().identities == (2, 2));
    let other_identity = a
        .list()?
        .into_iter()
        .find(|r| {
            r.id != identity.id
                && matches!(&r.data,RecordData::Identity(i) if i.password=="fixture-right")
        })
        .expect("concurrent identity edit is recoverable");
    ensure!(b.list()?.contains(&other_identity));
    ensure!(a.list()?.contains(&left) && b.list()?.contains(&left));
    let generation = b.generation();
    b.sync().await?;
    ensure!(
        generation == b.generation(),
        "a clean pull must not rewrite the local store"
    );
    ensure!(a.list()? == b.list()?);
    // Restore exactly the one identity expected by the script's web checks.
    a.put(&identity)?;
    a.delete(&other_identity.id)?;
    a.delete(&office.id)?;
    a.delete(&fork.id)?;
    a.sync().await?;
    b.sync().await?;
    ensure!(b.list()? == vec![identity.clone()]);
    ensure!(b.sync_counts().hosts == (0, 0));
    ensure!(
        http.get(format!("{origin}/v1/web-targets"))
            .bearer_auth(a.bearer()?)
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<serde_json::Value>>()
            .await?
            .is_empty()
    );
    let replacement = Store::ephemeral()?;
    login(&replacement, &origin, "Restore").await?;
    if managed {
        ensure!(replacement.status().delegated && replacement.status().approved);
    } else {
        ensure!(!replacement.status().approved);
        replacement.recover(&a.recovery_code()?).await?;
    }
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
    if managed {
        a.put(&office)?;
        a.sync().await?;
    }
    a.revoke(&peer.id).await?;
    ensure!(b.sync().await.is_err());
    Ok(())
}
