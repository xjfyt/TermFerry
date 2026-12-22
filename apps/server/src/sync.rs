//! Per-vault serialization keeps cursors aligned with commit order. Receipts
//! and tombstones are append-only, so a replay never resurrects a deletion.
use crate::{
    App, CONFLICT, EXPIRED, FORBIDDEN, INVALID, Result,
    auth::{Session, digest},
    devices::locked,
};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
pub struct Operation {
    operation_id: Uuid,
    record_id: String,
    base_revision: i64,
    schema_version: i32,
    key_version: i32,
    ciphertext: String,
    deleted: bool,
    epoch: Uuid,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Record {
    operation_id: Uuid,
    record_id: String,
    base_revision: i64,
    schema_version: i32,
    key_version: i32,
    ciphertext: String,
    deleted: bool,
    revision: i64,
    epoch: Uuid,
}

#[derive(Deserialize)]
pub struct Paging {
    #[serde(default)]
    after: i64,
    until: Option<i64>,
    epoch: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Page {
    epoch: Uuid,
    changes: Vec<Record>,
    next: i64,
    high_water: i64,
    has_more: bool,
}

async fn begin(
    app: &App,
    s: &Session,
    id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Uuid, i64)> {
    s.desktop()?;
    s.management()?;
    let (mut tx, owner) = locked(app, s).await?;
    if id != owner {
        return Err(FORBIDDEN);
    }
    let (epoch, revision): (Uuid, i64) =
        sqlx::query_as("SELECT epoch,revision FROM tf_vaults WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query(
        "UPDATE tf_devices SET last_active=now(),last_sync=now()
        WHERE id=$1 AND status='trusted' RETURNING id",
    )
    .bind(s.device()?)
    .fetch_one(&mut *tx)
    .await?;
    Ok((tx, epoch, revision))
}

pub async fn write(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Json(q): Json<Operation>,
) -> Result<Json<Value>> {
    if q.operation_id.is_nil()
        || q.record_id.is_empty()
        || q.record_id.len() > 128
        || !q
            .record_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || q.ciphertext.len() > 786_432
        || (!q.deleted && q.ciphertext.is_empty())
        || q.schema_version < 1
        || q.key_version < 1
        || q.base_revision < 0
    {
        return Err(INVALID);
    }
    let device = s.device()?;
    let (mut tx, epoch, _) = begin(&app, &s, id).await?;
    if q.epoch != epoch {
        return Err(EXPIRED);
    }
    let request = digest(&serde_json::to_string(&q).map_err(|_| INVALID)?);
    let old: Option<(String, i64)> = sqlx::query_as(
        "SELECT request_digest,revision FROM tf_changes
        WHERE vault_id=$1 AND device_id=$2 AND operation_id=$3",
    )
    .bind(id)
    .bind(device)
    .bind(q.operation_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((original, revision)) = old {
        if original != request {
            return Err(CONFLICT);
        }
        tx.commit().await?;
        return Ok(Json(json!({"revision":revision})));
    }
    let prior: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM tf_changes
        WHERE vault_id=$1 AND record_id=$2 ORDER BY revision DESC LIMIT 1",
    )
    .bind(id)
    .bind(&q.record_id)
    .fetch_optional(&mut *tx)
    .await?;
    if q.base_revision != prior.unwrap_or(0) {
        return Err(CONFLICT);
    }
    let revision: i64 = sqlx::query_scalar(
        "UPDATE tf_vaults SET revision=revision+1 WHERE id=$1 RETURNING revision",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO tf_changes (vault_id,subject,revision,device_id,operation_id,record_id,base_revision,
        schema_version,key_version,ciphertext,deleted,request_digest) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
        .bind(id).bind(&s.subject).bind(revision).bind(device).bind(q.operation_id).bind(&q.record_id)
        .bind(q.base_revision).bind(q.schema_version).bind(q.key_version).bind(q.ciphertext).bind(q.deleted).bind(request)
        .execute(&mut *tx).await?;
    if q.deleted {
        termferry_web::invalidate(&mut tx, &s.subject, &q.record_id).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"revision":revision})))
}

pub async fn changes(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Query(q): Query<Paging>,
) -> Result<Json<Page>> {
    read(&app, &s, id, q, false).await
}
pub async fn snapshot(
    State(app): State<App>,
    Extension(s): Extension<Session>,
    Path(id): Path<Uuid>,
    Query(q): Query<Paging>,
) -> Result<Json<Page>> {
    read(&app, &s, id, q, true).await
}

async fn read(app: &App, s: &Session, id: Uuid, q: Paging, snapshot: bool) -> Result<Json<Page>> {
    let (mut tx, epoch, latest) = begin(app, s, id).await?;
    if q.epoch.is_some_and(|v| v != epoch) || (q.epoch.is_none() && !snapshot) || q.after > latest {
        return Err(EXPIRED);
    }
    let high = q.until.unwrap_or(latest);
    if q.after < 0 || high < q.after {
        return Err(INVALID);
    }
    if high > latest {
        return Err(EXPIRED);
    }
    // DISTINCT ON runs before keyset pagination so the snapshot reflects a
    // single high-water mark even if a concurrent update replaces a record.
    let source = if snapshot {
        "SELECT DISTINCT ON(record_id) * FROM tf_changes WHERE vault_id=$1 AND revision<=$2
            ORDER BY record_id,revision DESC"
    } else {
        "SELECT * FROM tf_changes WHERE vault_id=$1 AND revision<=$2"
    };
    const LIMIT: i64 = 32;
    let sql = format!(
        "SELECT operation_id,record_id,base_revision,schema_version,key_version,
        ciphertext,deleted,revision,$4::uuid AS epoch FROM ({source}) AS snapshot_data
        WHERE revision>$3 ORDER BY revision LIMIT $5"
    );
    let mut rows: Vec<Record> = sqlx::query_as(&sql)
        .bind(id)
        .bind(high)
        .bind(q.after)
        .bind(epoch)
        .bind(LIMIT + 1)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    let has_more = rows.len() > LIMIT as usize;
    rows.truncate(LIMIT as usize);
    let next = rows.last().map_or(high, |r| r.revision);
    Ok(Json(Page {
        epoch,
        changes: rows,
        next,
        high_water: high,
        has_more,
    }))
}
