use crate::{Event, Lease, Redeem, Report, Target, digest, gateway_secret};
use axum::{
    Router,
    extract::{Extension, Json, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Injected only by the server after session, CSRF and trusted-device checks.
#[derive(Clone)]
pub struct Principal {
    pub subject: String,
    pub session_id: String,
    pub device_id: Option<String>,
}

#[derive(Clone)]
struct App {
    db: PgPool,
    secret: Option<String>,
}

fn state(db: PgPool) -> App {
    App {
        db,
        secret: gateway_secret(),
    }
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/v1/web-targets", get(targets).post(publish))
        .route("/v1/web-targets/{id}", delete(revoke))
        .route("/v1/web-targets/{id}/tickets", post(issue))
        .route("/v1/web-events", get(events))
        .with_state(state(pool))
}

pub fn internal_router(pool: PgPool) -> Router {
    Router::new()
        .route("/internal/web/redeem", post(redeem))
        .route("/internal/web/heartbeat", post(heartbeat))
        .route("/internal/web/report", post(report))
        .with_state(state(pool))
}

#[derive(Debug)]
struct Failure(StatusCode, &'static str);
type ResultWeb<T> = Result<T, Failure>;

impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, "storage_failure")
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        #[derive(Serialize)]
        struct ErrorBody {
            error: &'static str,
        }
        (self.0, Json(ErrorBody { error: self.1 })).into_response()
    }
}

const DENIED: Failure = Failure(StatusCode::FORBIDDEN, "denied");
const EXPIRED: Failure = Failure(StatusCode::GONE, "expired");

fn internal(app: &App, headers: &HeaderMap) -> ResultWeb<()> {
    let expected = app.secret.as_deref().ok_or(DENIED)?;
    let actual = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(DENIED)?;
    if !bool::from(digest(expected).as_bytes().ct_eq(digest(actual).as_bytes())) {
        return Err(DENIED);
    }
    Ok(())
}

async fn record(
    conn: &mut PgConnection,
    user: &str,
    id: &str,
    trace: Uuid,
    kind: &str,
) -> ResultWeb<()> {
    sqlx::query(
        "INSERT INTO tf_web_events (subject,target_id,session_id,event) VALUES ($1,$2,$3,$4)",
    )
    .bind(user)
    .bind(id)
    .bind(trace)
    .bind(kind)
    .execute(conn)
    .await?;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct Audit {
    target_id: String,
    session_id: Uuid,
    event: String,
    at: i64,
}

async fn events(
    State(s): State<App>,
    Extension(p): Extension<Principal>,
) -> ResultWeb<Json<Vec<Audit>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT target_id, session_id, event, floor(extract(epoch from at))::bigint AS at
        FROM tf_web_events WHERE subject = $1 ORDER BY id DESC LIMIT 200",
        )
        .bind(p.subject)
        .fetch_all(&s.db)
        .await?,
    ))
}

#[derive(Serialize, sqlx::FromRow)]
struct ListedTarget {
    version: Uuid,
    #[sqlx(flatten)]
    #[serde(flatten)]
    target: Target,
}

async fn targets(
    State(s): State<App>,
    Extension(p): Extension<Principal>,
) -> ResultWeb<Json<Vec<ListedTarget>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id,version,label,group_name,host,port,username,fingerprint,identity
        FROM tf_web_targets WHERE subject=$1 ORDER BY group_name,label,id",
        )
        .bind(p.subject)
        .fetch_all(&s.db)
        .await?,
    ))
}

async fn publish(
    State(s): State<App>,
    Extension(p): Extension<Principal>,
    Json(t): Json<Target>,
) -> ResultWeb<Json<Target>> {
    let device = p
        .device_id
        .as_deref()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or(DENIED)?;
    if !t.valid() {
        return Err(Failure(StatusCode::BAD_REQUEST, "invalid_target"));
    }
    let mut tx = s.db.begin().await?;
    sqlx::query("SELECT 1 FROM tf_vaults WHERE subject=$1 FOR SHARE")
        .bind(&p.subject)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DENIED)?;
    // A device may have been revoked while middleware passed this request.
    sqlx::query(
        "SELECT 1 FROM tf_devices d JOIN tf_sessions s ON s.device_id=d.id
          WHERE d.id=$1 AND d.subject=$2 AND d.status='trusted' AND s.kind='desktop'
          AND s.subject=d.subject AND s.id=$3::text::uuid AND s.expires_at>now() FOR SHARE",
    )
    .bind(device)
    .bind(&p.subject)
    .bind(&p.session_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DENIED)?;
    let deleted:Option<bool> = sqlx::query_scalar(
        "SELECT deleted FROM tf_changes WHERE subject=$1 AND record_id=$2 ORDER BY revision DESC LIMIT 1")
        .bind(&p.subject).bind(&t.id).fetch_optional(&mut *tx).await?;
    if deleted == Some(true) {
        return Err(DENIED);
    }
    sqlx::query("INSERT INTO tf_web_targets (subject,id,version,label,group_name,host,port,username,fingerprint,identity)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
        ON CONFLICT(subject,id) DO UPDATE SET
        version=EXCLUDED.version,label=EXCLUDED.label,group_name=EXCLUDED.group_name,
        host=EXCLUDED.host,port=EXCLUDED.port,username=EXCLUDED.username,
        fingerprint=EXCLUDED.fingerprint,identity=EXCLUDED.identity")
        .bind(&p.subject).bind(&t.id).bind(Uuid::new_v4()).bind(&t.label).bind(&t.group_name)
        .bind(&t.host).bind(t.port).bind(&t.username).bind(&t.fingerprint).bind(&t.identity)
        .execute(&mut *tx).await?;
    record(&mut tx, &p.subject, &t.id, Uuid::new_v4(), "published").await?;
    tx.commit().await?;
    Ok(Json(t))
}

async fn revoke(
    State(s): State<App>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ResultWeb<StatusCode> {
    let mut tx = s.db.begin().await?;
    invalidate(&mut tx, &p.subject, &id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct Ticket {
    ticket: String,
    expires_in: u32,
}

impl IntoResponse for Ticket {
    fn into_response(self) -> Response {
        ([("cache-control", "no-store")], Json(self)).into_response()
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Selected {
    version: Uuid,
}

async fn issue(
    State(s): State<App>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
    seen: Option<Json<Selected>>,
) -> ResultWeb<Ticket> {
    if p.device_id.is_some() {
        return Err(DENIED);
    }
    if s.secret.is_none() {
        return Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "gateway_disabled"));
    }
    let session = Uuid::parse_str(&p.session_id).map_err(|_| DENIED)?;
    let mut tx = s.db.begin().await?;
    // Serialize per principal so a burst cannot outrun the ticket cap.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(&p.subject)
        .execute(&mut *tx)
        .await?;
    // Expire stale sessions following a gateway exit, without logging payloads.
    sqlx::query("WITH stale AS (DELETE FROM tf_web_tickets WHERE subject=$1
          AND ((redeemed_at IS NULL AND expires_at<=now()) OR last_seen < now()-interval '20 seconds')
          RETURNING subject,target_id,trace)
        INSERT INTO tf_web_events(subject,target_id,session_id,event)
        SELECT subject,target_id,trace,'expired' FROM stale")
        .bind(&p.subject).execute(&mut *tx).await?;
    let version: Uuid = sqlx::query_scalar(
        "SELECT version FROM tf_web_targets
        WHERE subject=$1 AND id=$2 FOR SHARE",
    )
    .bind(&p.subject)
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DENIED)?;
    if seen.is_some_and(|Json(selected)| selected.version != version) {
        return Err(Failure(StatusCode::CONFLICT, "target_changed"));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tf_web_tickets WHERE subject=$1")
        .bind(&p.subject)
        .fetch_one(&mut *tx)
        .await?;
    if count >= 64 {
        return Err(Failure(StatusCode::TOO_MANY_REQUESTS, "busy"));
    }
    let ticket = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let trace = Uuid::new_v4();
    sqlx::query("INSERT INTO tf_web_tickets(trace,ticket_hash,subject,target_id,target_version,auth_session)
         VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(trace).bind(digest(&ticket)).bind(&p.subject).bind(&id).bind(version).bind(session)
        .execute(&mut *tx).await?;
    record(&mut tx, &p.subject, &id, trace, "issued").await?;
    tx.commit().await?;
    Ok(Ticket {
        ticket,
        expires_in: 30,
    })
}

pub async fn invalidate(
    conn: &mut PgConnection,
    subject: &str,
    target_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH removed AS (
        DELETE FROM tf_web_targets WHERE subject=$1 AND id=$2 RETURNING id,subject)
        INSERT INTO tf_web_events(subject,target_id,session_id,event)
        SELECT subject,id,$3,'revoked' FROM removed",
    )
    .bind(subject)
    .bind(target_id)
    .bind(Uuid::new_v4())
    .execute(conn)
    .await?;
    Ok(())
}

async fn redeem(
    State(s): State<App>,
    headers: HeaderMap,
    Json(req): Json<Redeem>,
) -> ResultWeb<Json<Lease>> {
    internal(&s, &headers)?;
    let mut tx = s.db.begin().await?;
    // One conditional mutation binds the opaque ticket to both the cookie and
    // the precise publication. Competing redemptions cannot both succeed.
    let (trace, subject, id, version): (Uuid, String, String, Uuid) = sqlx::query_as(
        "UPDATE tf_web_tickets t SET redeemed_at=now(),last_seen=now()
        FROM tf_sessions u WHERE t.ticket_hash=$1 AND t.redeemed_at IS NULL
        AND t.expires_at>now() AND u.id=t.auth_session AND u.subject=t.subject
        AND u.kind='web' AND u.expires_at>now() AND u.token_hash=$2
        RETURNING t.trace,t.subject,t.target_id,t.target_version",
    )
    .bind(digest(&req.ticket))
    .bind(req.cookie_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(EXPIRED)?;
    let target = sqlx::query_as(
        "SELECT id,label,group_name,host,port,username,fingerprint,identity
        FROM tf_web_targets WHERE subject=$1 AND id=$2 AND version=$3 FOR SHARE",
    )
    .bind(&subject)
    .bind(&id)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(EXPIRED)?;
    record(&mut tx, &subject, &id, trace, "connecting").await?;
    tx.commit().await?;
    Ok(Json(Lease { trace, target }))
}

async fn renew(db: &mut PgConnection, trace: Uuid) -> ResultWeb<()> {
    let n = sqlx::query(
        "UPDATE tf_web_tickets t SET last_seen=now()
       FROM tf_sessions u, tf_web_targets h
       WHERE t.trace=$1 AND t.redeemed_at IS NOT NULL AND t.last_seen>now()-interval '20 seconds'
       AND u.id=t.auth_session AND u.subject=t.subject AND u.kind='web' AND u.expires_at>now()
       AND h.subject=t.subject AND h.id=t.target_id AND h.version=t.target_version",
    )
    .bind(trace)
    .execute(db)
    .await?
    .rows_affected();
    if n == 1 { Ok(()) } else { Err(EXPIRED) }
}

async fn heartbeat(
    State(s): State<App>,
    headers: HeaderMap,
    Json(trace): Json<Uuid>,
) -> ResultWeb<StatusCode> {
    internal(&s, &headers)?;
    renew(&mut *s.db.acquire().await?, trace).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn report(
    State(s): State<App>,
    headers: HeaderMap,
    Json(r): Json<Report>,
) -> ResultWeb<StatusCode> {
    internal(&s, &headers)?;
    let mut tx = s.db.begin().await?;
    let (subject, id): (String, String) = match r.event {
        Event::Opened => {
            // Re-check revocation after the SSH handshake and before
            // announcing ready to the terminal.
            renew(&mut tx, r.trace).await?;
            sqlx::query_as(
                "UPDATE tf_web_tickets SET opened_at=now() WHERE trace=$1
                AND opened_at IS NULL RETURNING subject,target_id",
            )
            .bind(r.trace)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(EXPIRED)?
        }
        _ => sqlx::query_as(
            "DELETE FROM tf_web_tickets WHERE trace=$1 AND redeemed_at IS NOT NULL
                RETURNING subject,target_id",
        )
        .bind(r.trace)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(EXPIRED)?,
    };
    record(&mut tx, &subject, &id, r.trace, r.event.code()).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> Target {
        Target {
            id: "demo".into(),
            label: "本地".into(),
            group_name: "".into(),
            host: "ssh.example.org".into(),
            port: 22,
            username: "dev".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
            identity: "default".into(),
        }
    }

    #[test]
    fn strict_target_boundary() {
        let mut t = target();
        assert!(t.valid());
        t.port = 65536;
        assert!(!t.valid());
        t.port = 22;
        t.identity = "../vault".into();
        assert!(!t.valid());
        t.identity = "default".into();
        t.fingerprint.clear();
        assert!(!t.valid());
    }

    #[tokio::test]
    async fn fails_closed_without_gateway_auth() {
        let s = App {
            db: PgPool::connect_lazy("postgres://localhost/test").unwrap(),
            secret: None,
        };
        assert!(internal(&s, &HeaderMap::new()).is_err());
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer wrong".parse().unwrap());
        let s = App {
            db: s.db,
            secret: Some("display-only".into()),
        };
        assert!(internal(&s, &headers).is_err());
    }
    #[sqlx::test(migrations = "../../apps/server/migrations")]
    #[ignore = "requires disposable PostgreSQL with CREATEDB"]
    async fn ticket_is_single_use_bound_to_the_browser_and_revocable(pool: PgPool) {
        migrate(&pool).await.unwrap();
        let desktop = Principal {
            subject: "demo".into(),
            session_id: Uuid::new_v4().to_string(),
            device_id: Some(Uuid::new_v4().to_string()),
        };
        let web = Principal {
            subject: "demo".into(),
            session_id: Uuid::new_v4().to_string(),
            device_id: None,
        };
        sqlx::query(
            "INSERT INTO tf_vaults(id,subject,epoch,recovery_hash)
            VALUES($1,'demo',$2,'sample')",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO tf_devices(id,subject,name,platform,arch,version,public_key,secret_hash,status,envelope)
            VALUES($1::text::uuid,'demo','test','test','test','test','test','test','trusted','test')")
            .bind(&desktop.device_id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO tf_sessions(id,token_hash,subject,kind,device_id,csrf,expires_at) VALUES
            ($1::text::uuid,'test','demo','desktop',$2::text::uuid,'test',now()+interval '1 minute'),
            ($3::text::uuid,$4,'demo','web',NULL,'test',now()+interval '1 minute')")
            .bind(&desktop.session_id).bind(&desktop.device_id).bind(&web.session_id).bind(digest("cookie"))
            .execute(&pool).await.unwrap();
        let s = State(App {
            db: pool,
            secret: Some("test".into()),
        });
        let mut h = HeaderMap::new();
        h.insert("authorization", "Bearer test".parse().unwrap());
        let path = || Path("demo".to_owned());
        let posted = publish(s.clone(), Extension(web.clone()), Json(target())).await;
        assert!(posted.is_err());
        let _ = publish(s.clone(), Extension(desktop.clone()), Json(target()))
            .await
            .unwrap();
        assert!(
            issue(s.clone(), Extension(desktop), path(), None)
                .await
                .is_err()
        );
        let Json(list) = targets(s.clone(), Extension(web.clone())).await.unwrap();
        let selected = Some(Json(Selected {
            version: list[0].version,
        }));
        let stale = Some(Json(Selected {
            version: Uuid::new_v4(),
        }));
        assert!(
            issue(s.clone(), Extension(web.clone()), path(), stale)
                .await
                .is_err()
        );
        let t = issue(s.clone(), Extension(web.clone()), path(), selected)
            .await
            .unwrap();
        let request = |cookie: &str| {
            Json(Redeem {
                ticket: t.ticket.clone(),
                cookie_hash: digest(cookie),
            })
        };
        assert!(
            redeem(s.clone(), h.clone(), request("other"))
                .await
                .is_err()
        );
        let Json(grant) = redeem(s.clone(), h.clone(), request("cookie"))
            .await
            .unwrap();
        assert!(
            redeem(s.clone(), h.clone(), request("cookie"))
                .await
                .is_err()
        );
        let opened = Json(Report {
            trace: grant.trace,
            event: Event::Opened,
        });
        report(s.clone(), h.clone(), opened).await.unwrap();
        heartbeat(s.clone(), h.clone(), Json(grant.trace))
            .await
            .unwrap();
        revoke(s.clone(), Extension(web), path()).await.unwrap();
        assert!(heartbeat(s, h, Json(grant.trace)).await.is_err());
    }
}
