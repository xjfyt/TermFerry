use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request as HttpRequest,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use tower::ServiceExt;

#[test]
fn auth_redirects_are_exact_loopback_urls() {
    assert!(auth::desktop_redirect("http://127.0.0.1:40120/callback"));
    for uri in [
        "http://127.0.0.1:40120/callback?uri=evil",
        "http://127.0.0.1.evil:40120/callback",
        "http://user@127.0.0.1:40120/callback",
        "http://127.0.0.1:40120/callback#token",
        "http://example.org:40120/callback",
        "http://localhost:40120/callback",
    ] {
        assert!(!auth::desktop_redirect(uri));
    }
    assert!(config::trusted_url("https://identity.example.org"));
    assert!(!config::trusted_url("http://identity.example.org"));
    assert!(!config::trusted_url("https://user:pw@identity.example.org"));
}

fn config() -> config::Config {
    config::Config {
        bootstrap: true,
        issuer: "https://sso.example.org".into(),
        discovery: String::new(),
        subject: "test".into(),
        desktop_subject: "test".into(),
        public_url: "https://console.example.org".into(),
        web_id: "web".into(),
        web_secret: String::new(),
        desktop_id: "desktop".into(),
    }
}
async fn session(app: &App, kind: &str) -> String {
    let token = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO tf_sessions(id,token_hash,subject,kind,csrf,expires_at)
        VALUES($1,$2,$3,$4,'csrf-fixture',now()+interval '5 minutes')",
    )
    .bind(Uuid::new_v4())
    .bind(auth::digest(&token))
    .bind(app.config.owner())
    .bind(kind)
    .execute(&app.db)
    .await
    .unwrap();
    token
}
async fn request(
    router: &Router,
    token: &str,
    url: &str,
    body: Option<Value>,
    expected: u16,
) -> Value {
    let req = HttpRequest::builder()
        .uri(url)
        .method(if body.is_some() { "POST" } else { "GET" })
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(
        status.as_u16(),
        expected,
        "{url} response: {}",
        String::from_utf8_lossy(&body)
    );
    if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    }
}
fn registration(index: u8) -> Value {
    json!({
        "id":Uuid::new_v4(),"name":"test","platform":"test","arch":"arm64","version":"0",
        "public_key":URL_SAFE_NO_PAD.encode([index;32]),"device_secret":URL_SAFE_NO_PAD.encode([index+5;32]),
        "recovery_hash":auth::digest("recovery-fixture"),"envelope":URL_SAFE_NO_PAD.encode([index;80])
    })
}

async fn web_post(router: &Router, token: &str, url: &str, body: Value, expected: u16) {
    let req = HttpRequest::post(url)
        .header(header::COOKIE, format!("tf_session={token}"))
        .header(header::ORIGIN, "https://console.example.org")
        .header("x-csrf-token", "csrf-fixture")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status().as_u16(), expected, "{url}");
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn paired_devices_share_an_ordered_log_and_revoke_immediately(pool: PgPool) {
    termferry_web::migrate(&pool).await.unwrap();
    let app = App::new(pool, config()).unwrap();
    let one = session(&app, "desktop").await;
    let two = session(&app, "desktop").await;
    let r = router(app.clone(), "unused");
    let a = request(&r, &one, "/v1/devices", Some(registration(1)), 200).await;
    let b = request(&r, &two, "/v1/devices", Some(registration(2)), 200).await;
    assert_eq!(a["status"], "trusted");
    assert_eq!(b["status"], "pending");
    assert!(b["envelope"].is_null());
    let b_id = b["id"].as_str().unwrap();
    let changes = format!("/v1/vaults/{}/changes", a["vault_id"].as_str().unwrap());
    let epoch = a["epoch"].as_str().unwrap();
    let pull = format!("{changes}?epoch={epoch}");
    request(&r, &two, &pull, None, 403).await;
    request(&r, &two, "/v1/sync-summary", None, 403).await;
    let approve = format!("/v1/devices/{b_id}/approve");
    let proof = json!({"public_key":b["public_key"],"envelope":URL_SAFE_NO_PAD.encode([2;80])});
    request(&r, &one, &approve, Some(proof.clone()), 204).await;
    request(&r, &one, &approve, Some(proof), 403).await;
    let rec = Uuid::new_v4();
    let mut op = json!({"record_id":rec,"operation_id":Uuid::new_v4(),"base_revision":0,
        "schema_version":1,"key_version":1,"ciphertext":"wrapped","deleted":false,"epoch":epoch});
    let (initial, replay) = tokio::join!(
        request(&r, &one, &changes, Some(op.clone()), 200),
        request(&r, &one, &changes, Some(op.clone()), 200)
    );
    assert_eq!(initial, replay);
    assert_eq!(initial["revision"], 1);
    assert_eq!(
        request(&r, &one, "/v1/sync-summary", None, 200).await["records"],
        1
    );
    op["ciphertext"] = json!("mismatch");
    request(&r, &one, &changes, Some(op.clone()), 409).await;
    op["operation_id"] = json!(Uuid::new_v4());
    request(&r, &two, &changes, Some(op.clone()), 409).await;
    op["base_revision"] = json!(1);
    op["deleted"] = json!(true);
    request(&r, &two, &changes, Some(op.clone()), 200).await;
    let earlier = request(&r, &two, &format!("{pull}&until=1"), None, 200).await;
    assert_eq!(earlier["high_water"], 1);
    assert_eq!(earlier["changes"][0]["deleted"], false);
    let snap = request(&r, &one, &changes.replace("changes", "snapshot"), None, 200).await;
    assert_eq!(snap["changes"].as_array().unwrap().len(), 1);
    assert_eq!(snap["changes"][0]["deleted"], true);
    assert_eq!(
        request(&r, &one, "/v1/sync-summary", None, 200).await["records"],
        0
    );
    request(
        &r,
        &two,
        &format!("{changes}?epoch={}", Uuid::new_v4()),
        None,
        410,
    )
    .await;
    request(
        &r,
        &one,
        &format!("/v1/devices/{b_id}/revoke"),
        Some(json!({})),
        204,
    )
    .await;
    request(&r, &two, &pull, None, 401).await;
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn web_cookies_need_csrf_and_correct_origin(pool: PgPool) {
    let app = App::new(pool, config()).unwrap();
    let token = session(&app, "web").await;
    let r = router(app, "unused");
    let summary = HttpRequest::get("/v1/sync-summary")
        .header(header::COOKIE, format!("tf_session={token}"))
        .body(Body::empty())
        .unwrap();
    let response = r.clone().oneshot(summary).await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"records":0,"last_sync":null})
    );
    for (origin, csrf, status) in [
        ("https://wrong.example.org", "csrf-fixture", 403),
        ("https://console.example.org", "wrong", 403),
        ("https://console.example.org", "csrf-fixture", 204),
        ("https://console.example.org", "csrf-fixture", 401),
    ] {
        let req = HttpRequest::post("/v1/logout")
            .header(header::COOKIE, format!("tf_session={token}"))
            .header(header::ORIGIN, origin)
            .header("x-csrf-token", csrf)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            r.clone().oneshot(req).await.unwrap().status().as_u16(),
            status
        );
    }
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn bootstrap_is_explicit_and_recovery_does_not_accept_invalid_proofs(pool: PgPool) {
    let mut cfg = config();
    cfg.bootstrap = false;
    termferry_web::migrate(&pool).await.unwrap();
    let server = App::new(pool.clone(), cfg).unwrap();
    let one = session(&server, "desktop").await;
    let two = session(&server, "desktop").await;
    let disabled = router(server, "unused");
    request(&disabled, &one, "/v1/devices", Some(registration(1)), 403).await;
    let enabled = router(App::new(pool, config()).unwrap(), "unused");
    request(&enabled, &one, "/v1/devices", Some(registration(1)), 200).await;
    let second = registration(2);
    let rec = format!("/v1/devices/{}/recover", second["id"].as_str().unwrap());
    request(&disabled, &two, "/v1/devices", Some(second.clone()), 200).await;
    let mut body = json!({"proof":"fake","envelope":second["envelope"]});
    request(&disabled, &two, &rec, Some(body.clone()), 403).await;
    body["proof"] = json!("recovery-fixture");
    request(&disabled, &two, &rec, Some(body), 204).await;
    assert_eq!(
        request(&disabled, &two, "/v1/devices/me", None, 200).await["status"],
        "trusted"
    );
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn snapshot_uses_a_stable_watermark_across_concurrent_writes(pool: PgPool) {
    termferry_web::migrate(&pool).await.unwrap();
    let server = App::new(pool.clone(), config()).unwrap();
    let one = session(&server, "desktop").await;
    let r = router(server, "unused");
    let a = request(&r, &one, "/v1/devices", Some(registration(1)), 200).await;
    let id = a["vault_id"].as_str().unwrap();
    let epoch = a["epoch"].as_str().unwrap();
    let changes = format!("/v1/vaults/{id}/changes");
    let snapshot = format!("/v1/vaults/{id}/snapshot");
    for i in 1..=33 {
        let m = json!({"record_id":i.to_string(),"operation_id":Uuid::new_v4(),"base_revision":0,
            "schema_version":1,"key_version":1,"ciphertext":"initial","deleted":false,"epoch":epoch});
        request(&r, &one, &changes, Some(m), 200).await;
    }
    let page = request(&r, &one, &snapshot, None, 200).await;
    assert_eq!(page["next"], 32);
    assert_eq!(page["has_more"], true);
    assert_eq!(page["high_water"], 33);
    let m = json!({"record_id":"33","operation_id":Uuid::new_v4(),"base_revision":33,
        "schema_version":1,"key_version":1,"ciphertext":"updated","deleted":false,"epoch":epoch});
    request(&r, &one, &changes, Some(m), 200).await;
    let page = request(
        &r,
        &one,
        &format!("{snapshot}?after=32&until=33"),
        None,
        200,
    )
    .await;
    assert_eq!(page["changes"][0]["ciphertext"], "initial");
    assert_eq!(page["has_more"], false);
    assert_eq!(page["next"], 33);
    let delta = request(
        &r,
        &one,
        &format!("{changes}?after=33&epoch={epoch}"),
        None,
        200,
    )
    .await;
    assert_eq!(delta["changes"][0]["ciphertext"], "updated");
    let new_epoch = Uuid::new_v4();
    sqlx::query("UPDATE tf_vaults SET epoch=$1")
        .bind(new_epoch)
        .execute(&pool)
        .await
        .unwrap();
    request(
        &r,
        &one,
        &format!("{changes}?after=34&epoch={epoch}"),
        None,
        410,
    )
    .await;
    let restored = request(&r, &one, &snapshot, None, 200).await;
    assert_eq!(restored["epoch"], new_epoch.to_string());
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn managed_enrollment_is_opt_in_and_never_reuses_a_pending_session(pool: PgPool) {
    use termferry_record_crypto::{public, random, seal, unseal};
    termferry_web::migrate(&pool).await.unwrap();
    let app = App::new(pool.clone(), config()).unwrap();
    let owner = session(&app, "desktop").await;
    let old = session(&app, "desktop").await;
    let r = router(app.clone(), "unused");
    let a = request(&r, &owner, "/v1/devices", Some(registration(1)), 200).await;
    assert_eq!(a["delegated"], false);
    assert!(a["delegated_envelope"].is_null());
    let secret = random();
    let mut b = registration(2);
    b["public_key"] = json!(public(&secret));
    b["managed_v1"] = json!(true);
    let pending = request(&r, &old, "/v1/devices", Some(b.clone()), 200).await;
    assert_eq!(pending["status"], "pending");
    let managed = "/v1/devices/managed";
    request(
        &r,
        &old,
        managed,
        Some(json!({"envelope":b["envelope"]})),
        403,
    )
    .await;
    if !termferry_web::managed_enabled() {
        // No ambient key, no automatic escalation even with the capability.
        request(
            &r,
            &owner,
            managed,
            Some(json!({"envelope":b["envelope"]})),
            403,
        )
        .await;
        assert!(a["managed_public"].is_null());
        return;
    }

    let records = random();
    let envelope = seal(a["managed_public"].as_str().unwrap(), &records).unwrap();
    let provision = json!({"envelope":envelope});
    request(&r, &owner, managed, Some(provision.clone()), 204).await;
    request(&r, &owner, managed, Some(provision.clone()), 409).await;
    assert_eq!(
        request(&r, &old, "/v1/devices", Some(b.clone()), 200).await["status"],
        "pending"
    );
    let mut stale = b.clone();
    stale["device_secret"] = json!(URL_SAFE_NO_PAD.encode([8; 32]));
    let new = session(&app, "desktop").await;
    request(&r, &new, "/v1/devices", Some(stale), 403).await;
    let accepted = request(&r, &new, "/v1/devices", Some(b.clone()), 200).await;
    assert_eq!(accepted["status"], "trusted");
    assert_eq!(accepted["managed_ready"], true);
    assert_eq!(accepted["delegated"], true);
    assert!(accepted["envelope"].is_null());
    assert_eq!(
        unseal(&secret, accepted["delegated_envelope"].as_str().unwrap()).unwrap(),
        records
    );
    request(&r, &old, "/v1/devices/me", None, 401).await;
    request(&r, &new, managed, Some(provision), 403).await;
    let relogin = session(&app, "desktop").await;
    let mut legacy = b.clone();
    legacy.as_object_mut().unwrap().remove("managed_v1");
    request(&r, &relogin, "/v1/devices", Some(legacy), 403).await;
    request(&r, &relogin, "/v1/devices", Some(b.clone()), 200).await;
    let current = request(&r, &relogin, "/v1/devices/me", None, 200).await;
    assert_eq!(
        current["delegated_envelope"],
        accepted["delegated_envelope"]
    );
    assert!(current["envelope"].is_null());

    let third = session(&app, "desktop").await;
    let c = request(&r, &third, "/v1/devices", Some(registration(3)), 200).await;
    assert_eq!(c["status"], "pending");
    let path = format!("/v1/devices/{}/approve", c["id"].as_str().unwrap());
    let approval = json!({"public_key":c["public_key"],"envelope":b["envelope"]});
    request(&r, &new, &path, Some(approval.clone()), 403).await;
    request(&r, &owner, &path, Some(approval), 204).await;

    let id = b["id"].as_str().unwrap();
    let recovery = json!({"proof":"recovery-fixture","envelope":b["envelope"]});
    request(
        &r,
        &new,
        &format!("/v1/devices/{id}/recover"),
        Some(recovery),
        204,
    )
    .await;
    request(&r, &relogin, "/v1/devices/me", None, 401).await;
    let recovered = request(&r, &new, "/v1/devices/me", None, 200).await;
    assert_eq!(recovered["delegated"], false);
    assert_eq!(recovered["envelope"], b["envelope"]);
    assert!(recovered["delegated_envelope"].is_null());
    request(
        &r,
        &owner,
        &format!("/v1/devices/{id}/revoke"),
        Some(json!({})),
        204,
    )
    .await;
    let rejected = session(&app, "desktop").await;
    request(&r, &rejected, "/v1/devices", Some(b), 403).await;

    let fresh = session(&app, "desktop").await;
    let mut d = registration(4);
    d["public_key"] = json!(public(&random()));
    d["managed_v1"] = json!(true);
    let enrolled = request(&r, &fresh, "/v1/devices", Some(d), 200).await;
    assert_eq!(enrolled["delegated"], true);
    assert_eq!(enrolled["status"], "trusted");
}

#[sqlx::test]
#[ignore = "requires isolated PostgreSQL with CREATEDB"]
async fn web_enrollment_grants_require_pairing_and_fresh_desktop_sign_in(pool: PgPool) {
    use termferry_record_crypto::{pairing, public, random, seal, unseal};
    termferry_web::migrate(&pool).await.unwrap();
    let app = App::new(pool.clone(), config()).unwrap();
    let r = router(app.clone(), "unused");
    let owner = session(&app, "desktop").await;
    let web = session(&app, "web").await;
    let a = request(&r, &owner, "/v1/devices", Some(registration(1)), 200).await;
    let policy = "/v1/devices/enrollment";
    let manual = json!({"auto_enroll":false});
    web_post(&r, &web, policy, manual.clone(), 403).await;
    if !termferry_web::managed_enabled() {
        return;
    }
    let key = random();
    let envelope = seal(a["managed_public"].as_str().unwrap(), &key).unwrap();
    request(
        &r,
        &owner,
        "/v1/devices/managed",
        Some(json!({"envelope":envelope})),
        204,
    )
    .await;
    request(&r, &owner, policy, Some(manual.clone()), 403).await;
    web_post(&r, &web, policy, manual, 204).await;
    let old = session(&app, "desktop").await;
    let secret = random();
    let mut b = registration(2);
    b["public_key"] = json!(public(&secret));
    b["managed_v1"] = json!(true);
    let pending = request(&r, &old, "/v1/devices", Some(b.clone()), 200).await;
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["auto_enroll"], false);
    assert_eq!(pending["request_active"], true);
    let id = b["id"].as_str().unwrap();
    let grant = format!("/v1/devices/{id}/authorize");
    let proof = json!({"pairing_code": pairing(&public(&secret))});
    web_post(&r, &web, &grant, json!({"pairing_code":"wrong"}), 400).await;
    web_post(&r, &web, &grant, proof.clone(), 204).await;
    web_post(&r, &web, &grant, proof.clone(), 409).await;
    let current = request(&r, &old, "/v1/devices", Some(b.clone()), 200).await;
    assert_eq!(current["status"], "pending");
    assert_eq!(current["authorized"], true);
    assert!(current["delegated_envelope"].is_null());
    let new = session(&app, "desktop").await;
    let d = request(&r, &new, "/v1/devices", Some(b.clone()), 200).await;
    assert_eq!(d["authorized"], false);
    assert_eq!(d["delegated"], true);
    assert_eq!(
        unseal(&secret, d["delegated_envelope"].as_str().unwrap()).unwrap(),
        key
    );
    request(&r, &old, "/v1/devices/me", None, 401).await;
    web_post(
        &r,
        &web,
        &format!("/v1/devices/{id}/revoke"),
        json!({}),
        204,
    )
    .await;
    web_post(&r, &web, &grant, proof, 409).await;
    request(&r, &new, "/v1/devices/me", None, 401).await;
    web_post(&r, &web, policy, json!({"auto_enroll":true}), 204).await;
    let fresh = session(&app, "desktop").await;
    request(&r, &fresh, "/v1/devices", Some(b), 403).await;
    let mut c = registration(3);
    c["managed_v1"] = json!(true);
    c["public_key"] = json!(public(&random()));
    assert_eq!(
        request(&r, &fresh, "/v1/devices", Some(c), 200).await["delegated"],
        true
    );
}
