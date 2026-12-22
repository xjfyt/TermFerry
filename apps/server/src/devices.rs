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
    vault_id: Uuid,
    epoch: Uuid,
}

// The web console can inspect the roster, not read device envelopes.
const SELECT: &str = "SELECT d.id,d.name,d.platform,d.arch,d.version,d.public_key,d.status,
    floor(extract(epoch FROM d.last_active))::bigint AS last_active,
    floor(extract(epoch FROM d.last_sync))::bigint AS last_sync,
    CASE WHEN d.id=$2 THEN d.envelope ELSE NULL END AS envelope,
    v.id AS vault_id,v.epoch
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
    Ok(Json(
        sqlx::query_as(&q)
            .bind(subject)
            .bind(id)
            .fetch_one(conn)
            .await?,
    ))
}

pub async fn own(State(app): State<App>, Extension(s): Extension<Session>) -> Result<Json<Device>> {
    let mut conn = app.db.acquire().await?;
    device(&mut conn, &s.subject, s.device()?).await
}
pub async fn list(
    State(app): State<App>,
    Extension(s): Extension<Session>,
) -> Result<Json<Vec<Device>>> {
    s.management()?;
    let q = format!("{SELECT} ORDER BY d.last_active DESC,d.id");
    Ok(Json(
        sqlx::query_as(&q)
            .bind(&s.subject)
            .bind(s.device_id)
            .fetch_all(&app.db)
            .await?,
    ))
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
    sqlx::query("SELECT id FROM tf_vaults WHERE subject=$1 FOR UPDATE")
        .bind(&s.subject)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => Error(StatusCode::FORBIDDEN, "bootstrap_disabled"),
            e => e.into(),
        })?;
    let hash = digest(&q.device_secret);
    let envelope = if created {
        let data = q.envelope.as_deref().ok_or(INVALID)?;
        check_envelope(data)?;
        Some(data)
    } else {
        None
    };
    let result=sqlx::query(
        "INSERT INTO tf_devices(id,subject,name,platform,arch,version,public_key,secret_hash,status,envelope)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
        ON CONFLICT(id) DO UPDATE SET last_active=now(),platform=EXCLUDED.platform,
        arch=EXCLUDED.arch,version=EXCLUDED.version,requested_at=now()
        WHERE tf_devices.subject=EXCLUDED.subject AND tf_devices.secret_hash=EXCLUDED.secret_hash
        AND tf_devices.public_key=EXCLUDED.public_key AND tf_devices.status<>'revoked'")
        .bind(q.id).bind(&s.subject).bind(&q.name).bind(&q.platform).bind(&q.arch).bind(&q.version)
        .bind(&q.public_key).bind(hash).bind(if created {"trusted"}else{"pending"}).bind(envelope)
        .execute(&mut *tx).await?;
    if result.rows_affected() != 1 {
        return Err(FORBIDDEN);
    }
    let affected = sqlx::query(
        "UPDATE tf_sessions SET device_id=$1 WHERE id=$2 AND subject=$3
        AND (device_id IS NULL OR device_id=$1) AND expires_at>now()",
    )
    .bind(q.id)
    .bind(s.id)
    .bind(&s.subject)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if affected != 1 {
        return Err(FORBIDDEN);
    }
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
    sqlx::query(
        "UPDATE tf_devices SET status='trusted',envelope=$4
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
    sqlx::query("UPDATE tf_devices SET status='trusted',envelope=$3
        WHERE id=$1 AND subject=$2 AND status='pending' AND requested_at>now()-interval '15 minutes' RETURNING id")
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
    sqlx::query("UPDATE tf_devices SET status='revoked',envelope=NULL WHERE id=$1 AND subject=$2 RETURNING id")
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
