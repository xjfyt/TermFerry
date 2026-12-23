mod auth;
mod config;
mod devices;
mod sync;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
};
use serde_json::json;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{env, sync::Arc, time::Duration};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

#[derive(Clone)]
struct App {
    db: PgPool,
    config: Arc<config::Config>,
    http: reqwest::Client,
}
impl App {
    fn new(db: PgPool, config: config::Config) -> anyhow::Result<Self> {
        Ok(Self {
            db,
            config: Arc::new(config),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }
}
#[derive(Debug)]
struct Error(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Error>;
const INVALID: Error = Error(StatusCode::BAD_REQUEST, "invalid_request");
const UNAUTHORIZED: Error = Error(StatusCode::UNAUTHORIZED, "login_required");
const FORBIDDEN: Error = Error(StatusCode::FORBIDDEN, "forbidden");
const CONFLICT: Error = Error(StatusCode::CONFLICT, "conflict");
const EXPIRED: Error = Error(StatusCode::GONE, "snapshot_required");

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        if let sqlx::Error::Database(ref db) = err
            && db.is_unique_violation()
        {
            return CONFLICT;
        }
        if matches!(err, sqlx::Error::RowNotFound) {
            return FORBIDDEN;
        }
        Self(StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable")
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let id = Uuid::new_v4();
        if self.0.is_server_error() {
            eprintln!("request={id} error={}", self.1);
        }
        (self.0, Json(json!({"error":self.1,"id":id}))).into_response()
    }
}

async fn health(State(app): State<App>) -> Result<&'static str> {
    sqlx::query("SELECT 1").execute(&app.db).await?;
    Ok("ok")
}

async fn headers(State(app): State<App>, req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    let socket = app.config.public_url.replacen("http", "ws", 1);
    let policy = format!(
        "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' {socket}"
    );
    if let Ok(value) = HeaderValue::from_str(&policy) {
        h.insert("content-security-policy", value);
    }
    response
}

fn router(app: App, dir: &str) -> Router {
    let web = termferry_web::router(app.db.clone()).layer(middleware::from_fn_with_state(
        app.clone(),
        auth::web_authorized,
    ));
    let private = Router::new()
        .route("/v1/me", get(auth::me))
        .route("/v1/sync-summary", get(devices::sync_summary))
        .route("/v1/logout", post(auth::logout))
        .route("/v1/devices", get(devices::list).post(devices::register))
        .route("/v1/devices/me", get(devices::own))
        .route("/v1/devices/managed", post(devices::provision))
        .route("/v1/devices/enrollment", post(devices::enrollment))
        .route("/v1/devices/{id}", patch(devices::rename))
        .route("/v1/devices/{id}/authorize", post(devices::authorize))
        .route("/v1/devices/{id}/approve", post(devices::approve))
        .route("/v1/devices/{id}/recover", post(devices::recover))
        .route("/v1/devices/{id}/revoke", post(devices::revoke))
        .route(
            "/v1/vaults/{id}/changes",
            get(sync::changes).post(sync::write),
        )
        .route("/v1/vaults/{id}/snapshot", get(sync::snapshot))
        .with_state(app.clone())
        .layer(middleware::from_fn_with_state(
            app.clone(),
            auth::authorized,
        ));

    Router::new()
        .route("/healthz", get(health))
        .route("/v1/auth/login", get(auth::login))
        .route("/v1/auth/callback", get(auth::callback))
        .route("/v1/auth/desktop/start", post(auth::start))
        .route("/v1/auth/desktop/finish", post(auth::finish))
        .with_state(app.clone())
        .merge(private)
        .merge(web)
        .merge(termferry_web::internal_router(app.db.clone()))
        .route(
            "/v1/{*other}",
            axum::routing::any(|| async { StatusCode::NOT_FOUND }),
        )
        .fallback_service(ServeDir::new(dir).fallback(ServeFile::new(format!("{dir}/index.html"))))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn_with_state(app, headers))
}

async fn cleanup(pool: PgPool) {
    let mut interval = tokio::time::interval(Duration::from_secs(300));
    loop {
        interval.tick().await;
        let _ = sqlx::query("DELETE FROM tf_sessions WHERE expires_at <= now()")
            .execute(&pool)
            .await;
        let _ = sqlx::query("DELETE FROM tf_oidc WHERE expires_at <= now()")
            .execute(&pool)
            .await;
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = config::Config::load()?;
    let url = config::required("DATABASE_URL")?;
    let migration_url = env::var("TF_MIGRATION_DATABASE_URL").unwrap_or_else(|_| url.clone());
    let migration = PgPoolOptions::new()
        .max_connections(1)
        .connect(&migration_url)
        .await?;
    sqlx::migrate!().run(&migration).await?;
    termferry_web::migrate(&migration).await?;
    migration.close().await;
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await?;
    tokio::spawn(cleanup(pool.clone()));
    let dir = env::var("TF_CONSOLE_DIR").unwrap_or_else(|_| "apps/console/dist".into());
    let app = router(App::new(pool, config)?, &dir);
    let bind = env::var("TF_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    println!("TermFerry Server listening on {}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
