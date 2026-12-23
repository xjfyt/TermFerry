use crate::{
    App, Error, FORBIDDEN, INVALID, Result,
    auth::{Session, digest, equal},
};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

#[derive(Serialize, sqlx::FromRow)]
pub struct Device {
    id: Uuid,
    name: String,
    platform: String,
    arch: String,
    version: String,
    public_key: String,
    status: String,
    last_active: i64,
    last_sync: Option<i64>,
    envelope: Option<String>,
    delegated_envelope: Option<String>,
    vault_id: Uuid,
    epoch: Uuid,
    delegated: bool,
    auto_enroll: bool,
    request_active: bool,
    authorized: bool,
    #[sqlx(skip)]
    managed_public: Option<String>,
    #[sqlx(skip)]
    managed_ready: bool,
    #[sqlx(skip)]
    web_appearance: bool,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct SyncSummary {
    records: i64,
    last_sync: Option<i64>,
}

/// Only aggregate metadata is visible to management sessions. Count the
/// latest live revision of each record, never log entries or SSH grants.
pub async fn sync_summary(
    State(app): State<App>,
    Extension(s): Extension<Session>,
) -> Result<Json<SyncSummary>> {
    s.management()?;
    let summary = sqlx::query_as(
        "SELECT (SELECT count(*) FROM (
            SELECT DISTINCT ON (vault_id,record_id) deleted FROM tf_changes
            WHERE subject=$1 ORDER BY vault_id,record_id,revision DESC
        ) AS latest WHERE NOT deleted) AS records,
        (SELECT floor(extract(epoch FROM max(last_sync)))::bigint FROM tf_devices
            WHERE subject=$1 AND status='trusted') AS last_sync",
    )
    .bind(&s.subject)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(summary))
}

// The web console can inspect the roster, not read device envelopes.
const SELECT: &str = "SELECT d.id,d.name,d.platform,d.arch,d.version,d.public_key,d.status,
    floor(extract(epoch FROM d.last_active))::bigint AS last_active,
    floor(extract(epoch FROM d.last_sync))::bigint AS last_sync,
    CASE WHEN d.id=$2 AND NOT d.delegated THEN d.envelope ELSE NULL END AS envelope,
    CASE WHEN d.id=$2 AND d.delegated THEN d.envelope ELSE NULL END AS delegated_envelope,
    d.delegated,v.id AS vault_id,v.epoch,v.auto_enroll,
    d.status='pending' AND d.requested_at>now()-interval '15 minutes' AS request_active,
    d.status='pending' AND COALESCE(d.authorized_until>now(),false) AS authorized
    FROM tf_devices d JOIN tf_vaults v ON d.subject=v.subject WHERE d.subject=$1";

#[derive(Deserialize)]
pub struct Register {
    id: Uuid,
    name: String,
    platform: String,
    arch: String,
    version: String,
    public_key: String,
    device_secret: String,
    #[serde(default)]
    managed_v1: bool,
    recovery_hash: Option<String>,
    envelope: Option<String>,
}

fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 192 && !s.chars().any(char::is_control)
}
fn key(s: &str) -> bool {
    s.len() == 43
        && matches!(URL_SAFE_NO_PAD.decode(s),Ok(bytes) if bytes.len()==32 && bytes.iter().any(|x| *x!=0))
}
fn check_envelope(s: &str) -> Result<()> {
    if s.len() <= 4096 && matches!(URL_SAFE_NO_PAD.decode(s),Ok(bytes) if bytes.len()>=48) {
        Ok(())
    } else {
        Err(INVALID)
    }
}

async fn device(conn: &mut PgConnection, subject: &str, id: Uuid) -> Result<Json<Device>> {
    let q = format!("{SELECT} AND d.id=$2");
    let mut device: Device = sqlx::query_as(&q)
        .bind(subject)
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    if termferry_web::managed_enabled() {
        device.web_appearance = true;
        device.managed_public = termferry_web::managed_public();
        device.managed_ready = termferry_web::managed_ready(conn, subject).await?;
    }
    Ok(Json(device))
}

pub async fn own(State(app): State<App>, Extension(s): Extension<Session>) -> Result<Json<Device>> {
    let id = s.device()?;
    // Promotion invalidates old pending sessions. Serialize with promotion,
    // then revalidate the binding before exposing any key material.
    let (mut tx, _) = locked(&app, &s).await?;
    let result = device(&mut tx, &s.subject, id).await?;
    tx.commit().await?;
    Ok(result)
}

pub async fn list(
    State(app): State<App>,
    Extension(s): Extension<Session>,
) -> Result<Json<Vec<Device>>> {
    s.management()?;
    // Listing is metadata-only. Envelopes are read from /devices/me.
    let q = format!("{SELECT} ORDER BY d.last_active DESC,d.id");
    let mut devices: Vec<Device> = sqlx::query_as(&q)
        .bind(&s.subject)
        .bind(Option::<Uuid>::None)
        .fetch_all(&app.db)
        .await?;
    if termferry_web::managed_enabled() {
        let ready = termferry_web::managed_ready(&mut *app.db.acquire().await?, &s.subject).await?;
        for d in &mut devices {
            d.managed_ready = ready;
        }
    }
    Ok(Json(devices))
}

// One lock order across initial registration, approval, sync, and revocation.
// Revalidate the session after acquiring the vault row to close revocation races.
pub async fn locked(app: &App, s: &Session) -> Result<(Transaction<'static, Postgres>, Uuid)> {
    let mut tx = app.db.begin().await?;
    let id = sqlx::query_scalar("SELECT id FROM tf_vaults WHERE subject=$1 FOR UPDATE")
        .bind(&s.subject)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT id FROM tf_sessions WHERE id=$1 AND subject=$2
        AND device_id IS NOT DISTINCT FROM $3 AND expires_at>now() FOR UPDATE",
    )
    .bind(s.id)
    .bind(&s.subject)
    .bind(s.device_id)
    .fetch_one(&mut *tx)
    .await?;
    Ok((tx, id))
}

pub async fn register(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Json(q): Json<Register>,
) -> Result<Json<Device>> {
    s.desktop()?;
    if s.device_id.is_some_and(|id| id != q.id)
        || q.id.is_nil()
        || !key(&q.public_key)
        || !key(&q.device_secret)
        || ![&q.name, &q.platform, &q.arch, &q.version]
            .iter()
            .all(|v| label(v))
    {
        return Err(INVALID);
    }
    let mut tx = app.db.begin().await?;
    let created = if app.config.bootstrap
        && q.recovery_hash
            .as_ref()
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|x| x.is_ascii_hexdigit()))
    {
        sqlx::query(
            "INSERT INTO tf_vaults(id,subject,epoch,recovery_hash)
            VALUES($1,$2,$3,$4) ON CONFLICT(subject) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&s.subject)
        .bind(Uuid::new_v4())
        .bind(&q.recovery_hash)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1
    } else {
        false
    };
    let automatic: bool =
        sqlx::query_scalar("SELECT auto_enroll FROM tf_vaults WHERE subject=$1 FOR UPDATE")
            .bind(&s.subject)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| match e {
                sqlx::Error::RowNotFound => Error(StatusCode::FORBIDDEN, "bootstrap_disabled"),
                e => e.into(),
            })?;
    // Only a new login can turn a pending registration into a trusted one.
    // Never assume freshness from a request flag or the client clock.
    let fresh: bool = sqlx::query_scalar(
        "SELECT device_id IS NULL AND COALESCE(authenticated_at>now()-interval '5 minutes',false)
         FROM tf_sessions WHERE id=$1 AND kind='desktop' AND subject=$2
         AND device_id IS NOT DISTINCT FROM $3 AND expires_at>now() FOR UPDATE",
    )
    .bind(s.id)
    .bind(&s.subject)
    .bind(s.device_id)
    .fetch_one(&mut *tx)
    .await?;
    let hash = digest(&q.device_secret);
    let existing: Option<(String, String, String, bool, bool)> = sqlx::query_as(
        "SELECT status,public_key,secret_hash,delegated,COALESCE(authorized_until>now(),false) FROM tf_devices
         WHERE id=$1 AND subject=$2 FOR UPDATE",
    )
    .bind(q.id)
    .bind(&s.subject)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((status, public, secret, delegated, _)) = &existing
        && (status == "revoked"
            || public != &q.public_key
            || !equal(secret, &hash)
            || (*delegated && !q.managed_v1))
    {
        return Err(FORBIDDEN);
    }
    let eligible = fresh
        && q.managed_v1
        && !created
        && (automatic || matches!(&existing, Some((_, _, _, _, true))))
        && existing
            .as_ref()
            .is_none_or(|(status, ..)| status == "pending");
    let delegated = if eligible && termferry_web::managed_enabled() {
        termferry_web::device_envelope(&mut tx, &s.subject, &q.public_key)
            .await
            .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "delegation_unavailable"))?
    } else {
        None
    };
    let envelope = if created {
        Some(q.envelope.as_deref().ok_or(INVALID)?)
    } else {
        delegated.as_deref()
    };
    if let Some(data) = envelope {
        check_envelope(data)?;
    }
    if existing.is_some() && delegated.is_some() {
        // This transaction owns the account lock and the fresh login is still
        // unbound. A pending token must not inherit the upgraded device's trust.
        sqlx::query("DELETE FROM tf_sessions WHERE subject=$1 AND device_id=$2")
            .bind(&s.subject)
            .bind(q.id)
            .execute(&mut *tx)
            .await?;
    }
    let result = sqlx::query(
        "INSERT INTO tf_devices(id,subject,name,platform,arch,version,public_key,secret_hash,status,envelope,delegated)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
        ON CONFLICT(id) DO UPDATE SET last_active=now(),platform=EXCLUDED.platform,
        arch=EXCLUDED.arch,version=EXCLUDED.version,requested_at=now(),
        status=CASE WHEN EXCLUDED.delegated THEN 'trusted' ELSE tf_devices.status END,
        authorized_until=CASE WHEN EXCLUDED.delegated THEN NULL ELSE tf_devices.authorized_until END,
        envelope=COALESCE(EXCLUDED.envelope, tf_devices.envelope),
        delegated=(tf_devices.delegated OR EXCLUDED.delegated)
        WHERE tf_devices.subject=EXCLUDED.subject AND tf_devices.secret_hash=EXCLUDED.secret_hash
        AND tf_devices.public_key=EXCLUDED.public_key AND tf_devices.status<>'revoked'")
        .bind(q.id).bind(&s.subject).bind(&q.name).bind(&q.platform).bind(&q.arch).bind(&q.version)
        .bind(&q.public_key).bind(hash).bind(if envelope.is_some() {"trusted"}else{"pending"}).bind(envelope)
        .bind(delegated.is_some()).execute(&mut *tx).await?;
    if result.rows_affected() != 1 {
        return Err(FORBIDDEN);
    }
    sqlx::query("UPDATE tf_sessions SET device_id=$1,managed_v1=$2 WHERE id=$3")
        .bind(q.id)
        .bind(q.managed_v1)
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
    let output = device(&mut tx, &s.subject, q.id).await?;
    tx.commit().await?;
    Ok(output)
}

#[derive(Deserialize)]
pub struct Approval {
    public_key: String,
    envelope: String,
}
#[derive(Deserialize)]
pub struct Recovery {
    proof: String,
    envelope: String,
}
#[derive(Deserialize)]
pub struct Rename {
    name: String,
}

#[derive(Deserialize)]
pub struct Provision {
    envelope: String,
}

#[derive(Deserialize)]
pub struct Enrollment {
    auto_enroll: bool,
}

#[derive(Deserialize)]
pub struct Authorization {
    pairing_code: String,
}

async fn managed_web(app: &App, s: &Session) -> Result<Transaction<'static, Postgres>> {
    if s.kind != "web" {
        return Err(FORBIDDEN);
    }
    let (mut tx, _) = locked(app, s).await?;
    if !termferry_web::managed_ready(&mut tx, &s.subject).await? {
        return Err(FORBIDDEN);
    }
    Ok(tx)
}

pub async fn enrollment(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Json(q): Json<Enrollment>,
) -> Result<StatusCode> {
    let mut tx = managed_web(&app, &s).await?;
    sqlx::query("UPDATE tf_vaults SET auto_enroll=$2 WHERE subject=$1")
        .bind(&s.subject)
        .bind(q.auto_enroll)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// A web grant only permits the next fresh, capable sign-in. Never promote a
// pending session or send an envelope to the browser.
pub async fn authorize(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Json(q): Json<Authorization>,
) -> Result<StatusCode> {
    let mut tx = managed_web(&app, &s).await?;
    let public: String = sqlx::query_scalar(
        "UPDATE tf_devices SET authorized_until=now()+interval '15 minutes'
         WHERE subject=$1 AND id=$2 AND status='pending'
         AND requested_at>now()-interval '15 minutes'
         AND (authorized_until IS NULL OR authorized_until<=now())
         AND EXISTS(SELECT FROM tf_vaults WHERE subject=$1 AND NOT auto_enroll)
         RETURNING public_key",
    )
    .bind(&s.subject)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(crate::CONFLICT)?;
    if !termferry_record_crypto::pairing(&public).eq_ignore_ascii_case(q.pairing_code.trim()) {
        return Err(INVALID);
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// Delegated desktops may read/write records but never distribute their records
// key as a vault master. Only an existing master holder can bootstrap delegation.
async fn require_master(conn: &mut PgConnection, s: &Session) -> Result<()> {
    sqlx::query(
        "SELECT id FROM tf_devices WHERE id=$1 AND subject=$2
        AND status='trusted' AND NOT delegated FOR UPDATE",
    )
    .bind(s.device()?)
    .bind(&s.subject)
    .fetch_one(conn)
    .await?;
    Ok(())
}

pub async fn provision(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Json(q): Json<Provision>,
) -> Result<StatusCode> {
    s.desktop()?;
    s.management()?;
    if !termferry_web::managed_enabled() {
        return Err(FORBIDDEN);
    }
    check_envelope(&q.envelope)?;
    let (mut tx, _) = locked(&app, &s).await?;
    require_master(&mut tx, &s).await?;
    if termferry_web::managed_ready(&mut tx, &s.subject).await? {
        return Err(crate::CONFLICT);
    }
    termferry_web::provision(&mut tx, &s.subject, &q.envelope)
        .await
        .map_err(|_| INVALID)?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn approve(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Json(q): Json<Approval>,
) -> Result<StatusCode> {
    s.desktop()?;
    s.management()?;
    check_envelope(&q.envelope)?;
    let (mut tx, _) = locked(&app, &s).await?;
    require_master(&mut tx, &s).await?;
    sqlx::query(
        "UPDATE tf_devices SET status='trusted',delegated=false,envelope=$4
        WHERE id=$1 AND subject=$2 AND public_key=$3 AND status='pending'
        AND requested_at > now()-interval '15 minutes' RETURNING id",
    )
    .bind(id)
    .bind(&s.subject)
    .bind(q.public_key)
    .bind(q.envelope)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn recover(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Json(q): Json<Recovery>,
) -> Result<StatusCode> {
    if s.device()? != id || q.proof.len() > 256 {
        return Err(FORBIDDEN);
    }
    check_envelope(&q.envelope)?;
    let (mut tx, vault) = locked(&app, &s).await?;
    let known: String = sqlx::query_scalar("SELECT recovery_hash FROM tf_vaults WHERE id=$1")
        .bind(vault)
        .fetch_one(&mut *tx)
        .await?;
    if !equal(&known, &digest(&q.proof)) {
        return Err(FORBIDDEN);
    }
    // An older pending or delegated session must not inherit access to a
    // freshly recovered master envelope.
    sqlx::query("DELETE FROM tf_sessions WHERE subject=$1 AND device_id=$2 AND id<>$3")
        .bind(&s.subject)
        .bind(id)
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE tf_devices SET status='trusted',envelope=$3,delegated=false
        WHERE id=$1 AND subject=$2 AND ((status='pending' AND requested_at>now()-interval '15 minutes')
        OR (status='trusted' AND delegated)) RETURNING id")
        .bind(id).bind(&s.subject).bind(q.envelope).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    s.management()?;
    let (mut tx, _) = locked(&app, &s).await?;
    sqlx::query("UPDATE tf_devices SET status='revoked',envelope=NULL,delegated=false WHERE id=$1 AND subject=$2 RETURNING id")
        .bind(id).bind(&s.subject).fetch_one(&mut *tx).await?;
    sqlx::query("DELETE FROM tf_sessions WHERE device_id=$1 AND subject=$2")
        .bind(id)
        .bind(&s.subject)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn rename(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Json(q): Json<Rename>,
) -> Result<StatusCode> {
    s.management()?;
    if !label(&q.name) {
        return Err(INVALID);
    }
    let (mut tx, _) = locked(&app, &s).await?;
    sqlx::query("UPDATE tf_devices SET name=$3 WHERE id=$1 AND subject=$2 AND status<>'revoked' RETURNING id")
        .bind(id).bind(&s.subject).bind(q.name).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
