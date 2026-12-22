use crate::{App, Error, FORBIDDEN, INVALID, Result, UNAUTHORIZED, config::trusted_url};
use axum::{
    Extension, Json,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header, get_current_timestamp, jwk::JwkSet,
};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use uuid::Uuid;

const IDP: Error = Error(StatusCode::BAD_GATEWAY, "identity_provider_error");
pub fn digest(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}
fn random() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}
fn pkce(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}
pub fn equal(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

#[derive(Clone, sqlx::FromRow)]
pub struct Session {
    pub id: Uuid,
    pub subject: String,
    pub kind: String,
    pub device_id: Option<Uuid>,
    pub csrf: String,
    pub trusted: bool,
}
impl Session {
    pub fn desktop(&self) -> Result<()> {
        if self.kind == "desktop" {
            Ok(())
        } else {
            Err(FORBIDDEN)
        }
    }
    pub fn management(&self) -> Result<()> {
        if self.kind == "web" || self.trusted {
            Ok(())
        } else {
            Err(FORBIDDEN)
        }
    }
    pub fn device(&self) -> Result<Uuid> {
        self.desktop()?;
        self.device_id.ok_or(FORBIDDEN)
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|v| v.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}
fn make_cookie(app: &App, k: &str, v: &str, age: u32) -> String {
    let secure = if app.config.public_url.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!("{k}={v}; HttpOnly; SameSite=Lax; Path=/; Max-Age={age}{secure}")
}

async fn authenticate(app: &App, req: &mut Request) -> Result<Session> {
    let h = req.headers();
    let (kind, token) = if let Some(auth) = h.get(header::AUTHORIZATION) {
        (
            "desktop",
            auth.to_str()
                .ok()
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or(UNAUTHORIZED)?,
        )
    } else {
        ("web", cookie(h, "tf_session").ok_or(UNAUTHORIZED)?)
    };
    let session: Session = sqlx::query_as(
        "SELECT s.id,s.subject,s.kind,s.device_id,s.csrf,
        COALESCE(d.status='trusted',false) AS trusted
        FROM tf_sessions s LEFT JOIN tf_devices d ON d.id=s.device_id
        WHERE s.token_hash=$1 AND s.kind=$2 AND s.subject=$3 AND s.expires_at>now()
        AND (s.device_id IS NULL OR (d.status IN ('trusted','pending') AND (NOT d.delegated OR s.managed_v1)))",
    )
    .bind(digest(token))
    .bind(kind)
    .bind(app.config.owner())
    .fetch_optional(&app.db)
    .await?
    .ok_or(UNAUTHORIZED)?;
    if kind == "web" && !matches!(req.method().as_str(), "GET" | "HEAD") {
        let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        let csrf = h
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if origin != Some(app.config.public_url.as_str()) || !equal(csrf, &session.csrf) {
            return Err(FORBIDDEN);
        }
    }
    req.extensions_mut().insert(session.clone());
    Ok(session)
}

pub async fn authorized(State(app): State<App>, mut req: Request, next: Next) -> Result<Response> {
    authenticate(&app, &mut req).await?;
    Ok(next.run(req).await)
}
pub async fn web_authorized(
    State(app): State<App>,
    mut req: Request,
    next: Next,
) -> Result<Response> {
    let s = authenticate(&app, &mut req).await?;
    s.management()?;
    req.extensions_mut().insert(termferry_web::Principal {
        subject: s.subject,
        session_id: s.id.to_string(),
        device_id: s.device_id.map(|v| v.to_string()),
    });
    Ok(next.run(req).await)
}

pub async fn me(State(app): State<App>, Extension(s): Extension<Session>) -> Json<Value> {
    Json(json!({"subject":app.config.subject,"csrf":s.csrf,"kind":s.kind,"device_id":s.device_id}))
}
pub async fn logout(State(app): State<App>, Extension(s): Extension<Session>) -> Result<Response> {
    sqlx::query("DELETE FROM tf_sessions WHERE id=$1")
        .bind(s.id)
        .execute(&app.db)
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, make_cookie(&app, "tf_session", "", 0))],
    )
        .into_response())
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}
async fn json_response<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T> {
    let res = request.send().await.map_err(|_| IDP)?;
    if !res.status().is_success() {
        return Err(IDP);
    }
    res.json().await.map_err(|_| IDP)
}
async fn discover(app: &App) -> Result<Discovery> {
    let d: Discovery = json_response(app.http.get(&app.config.discovery)).await?;
    let secure = app.config.issuer.starts_with("https://");
    if d.issuer != app.config.issuer
        || [&d.authorization_endpoint, &d.token_endpoint, &d.jwks_uri]
            .iter()
            .any(|u| !trusted_url(u) || (secure && !u.starts_with("https://")))
    {
        return Err(IDP);
    }
    Ok(d)
}

#[derive(sqlx::FromRow)]
struct Pending {
    nonce: String,
    redirect_uri: String,
    challenge: String,
    verifier: Option<String>,
    browser_hash: Option<String>,
}

async fn begin(
    app: &App,
    redirect: &str,
    challenge: &str,
    web: Option<(&str, &str)>,
) -> Result<(String, String)> {
    let d = discover(app).await?;
    let state = random();
    let nonce = random();
    let client = if web.is_some() {
        &app.config.web_id
    } else {
        &app.config.desktop_id
    };
    let mut url = Url::parse(&d.authorization_endpoint).map_err(|_| IDP)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client.as_str()),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", "openid profile"),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ]);
    sqlx::query("INSERT INTO tf_oidc (state_hash,nonce,redirect_uri,challenge,verifier,browser_hash,expires_at)
        VALUES ($1,$2,$3,$4,$5,$6,now()+interval '5 minutes')")
        .bind(digest(&state)).bind(nonce).bind(redirect).bind(challenge)
        .bind(web.map(|w|w.0)).bind(web.map(|w|digest(w.1))).execute(&app.db).await?;
    Ok((url.to_string(), state))
}

#[derive(Deserialize)]
struct Tokens {
    id_token: String,
}
#[derive(Deserialize)]
struct Claims {
    nonce: String,
    sub: String,
    aud: Value,
    azp: Option<String>,
    iat: u64,
}

fn verify_token(
    token: &str,
    keys: &JwkSet,
    issuer: &str,
    client: &str,
    subject: &str,
    nonce: &str,
) -> Result<()> {
    let h = decode_header(token).map_err(|_| UNAUTHORIZED)?;
    if !matches!(
        h.alg,
        Algorithm::RS256 | Algorithm::ES256 | Algorithm::RS384 | Algorithm::RS512
    ) {
        return Err(UNAUTHORIZED);
    }
    let key = match h.kid {
        Some(kid) => keys.find(&kid),
        None if keys.keys.len() == 1 => keys.keys.first(),
        None => None,
    }
    .ok_or(UNAUTHORIZED)?;
    if key
        .common
        .key_algorithm
        .as_ref()
        .is_some_and(|a| a.to_string() != format!("{:?}", h.alg))
        || key
            .common
            .public_key_use
            .as_ref()
            .is_some_and(|u| !matches!(u, jsonwebtoken::jwk::PublicKeyUse::Signature))
    {
        return Err(UNAUTHORIZED);
    }
    let key = DecodingKey::from_jwk(key).map_err(|_| IDP)?;
    let mut validation = Validation::new(h.alg);
    validation.set_required_spec_claims(&["iss", "sub", "aud", "exp"]);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[client]);
    validation.validate_nbf = true;
    validation.leeway = 30;
    let c = decode::<Claims>(token, &key, &validation)
        .map_err(|_| UNAUTHORIZED)?
        .claims;
    if !equal(&c.nonce, nonce)
        || c.sub != subject
        || c.iat > get_current_timestamp() + 30
        || c.azp.as_deref().is_some_and(|azp| azp != client)
        || (c.aud.as_array().is_some_and(|a| a.len() > 1) && c.azp.is_none())
    {
        return Err(FORBIDDEN);
    }
    Ok(())
}

// DELETE RETURNING claims each OAuth attempt exactly once before exchanging the code.
async fn complete(
    app: &App,
    state: &str,
    code: &str,
    browser: Option<&str>,
    proof: Option<&str>,
) -> Result<String> {
    let attempt: Pending = sqlx::query_as(
        "DELETE FROM tf_oidc WHERE state_hash=$1 AND expires_at>now()
        RETURNING nonce,redirect_uri,challenge,verifier,browser_hash",
    )
    .bind(digest(state))
    .fetch_optional(&app.db)
    .await?
    .ok_or(UNAUTHORIZED)?;
    let cfg = &app.config;
    let (kind, client, verifier, subject, ttl) =
        match (&attempt.verifier, &attempt.browser_hash, browser, proof) {
            (Some(v), Some(h), Some(b), None) if equal(h, &digest(b)) => {
                ("web", &cfg.web_id, v.as_str(), &cfg.subject, 28800_i32)
            }
            (None, None, None, Some(v)) if (43..=128).contains(&v.len()) => (
                "desktop",
                &cfg.desktop_id,
                v,
                &cfg.desktop_subject,
                2592000_i32,
            ),
            _ => return Err(UNAUTHORIZED),
        };
    if !equal(&attempt.challenge, &pkce(verifier)) {
        return Err(UNAUTHORIZED);
    }
    let d = discover(app).await?;
    let mut params = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", attempt.redirect_uri.as_str()),
        ("client_id", client.as_str()),
        ("code_verifier", verifier),
    ];
    if kind == "web" {
        params.push(("client_secret", cfg.web_secret.as_str()))
    }
    let tokens: Tokens = json_response(app.http.post(d.token_endpoint).form(&params)).await?;
    let keys: JwkSet = json_response(app.http.get(d.jwks_uri)).await?;
    verify_token(
        &tokens.id_token,
        &keys,
        &cfg.issuer,
        client,
        subject,
        &attempt.nonce,
    )?;
    let token = random();
    sqlx::query(
        "INSERT INTO tf_sessions(id,token_hash,subject,kind,csrf,expires_at)
        VALUES ($1,$2,$3,$4,$5,now()+make_interval(secs => $6::int))",
    )
    .bind(Uuid::new_v4())
    .bind(digest(&token))
    .bind(cfg.owner())
    .bind(kind)
    .bind(random())
    .bind(ttl)
    .execute(&app.db)
    .await?;
    Ok(token)
}

pub async fn login(State(app): State<App>) -> Result<Response> {
    let browser = random();
    let verifier = random();
    let url = format!("{}/v1/auth/callback", app.config.public_url);
    let (dest, _) = begin(&app, &url, &pkce(&verifier), Some((&verifier, &browser))).await?;
    Ok((
        [(
            header::SET_COOKIE,
            make_cookie(&app, "tf_login", &browser, 300),
        )],
        Redirect::to(&dest),
    )
        .into_response())
}
#[derive(Deserialize)]
pub struct Callback {
    state: String,
    code: String,
    iss: Option<String>,
}
pub async fn callback(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response> {
    if q.iss.as_ref().is_some_and(|v| v != &app.config.issuer) {
        return Err(UNAUTHORIZED);
    }
    let browser = cookie(&h, "tf_login").ok_or(UNAUTHORIZED)?;
    let token = complete(&app, &q.state, &q.code, Some(browser), None).await?;
    let mut res = Redirect::to("/").into_response();
    for c in [
        make_cookie(&app, "tf_session", &token, 28800),
        make_cookie(&app, "tf_login", "", 0),
    ] {
        res.headers_mut()
            .append(header::SET_COOKIE, c.parse().map_err(|_| INVALID)?);
    }
    Ok(res)
}

#[derive(Deserialize)]
pub struct Start {
    redirect_uri: String,
    challenge: String,
}
pub(crate) fn desktop_redirect(s: &str) -> bool {
    let Ok(url) = Url::parse(s) else { return false };
    let Some(port) = url.port() else { return false };
    port > 0 && s == format!("http://127.0.0.1:{port}/callback")
}
pub async fn start(State(app): State<App>, Json(q): Json<Start>) -> Result<Json<Value>> {
    if !desktop_redirect(&q.redirect_uri)
        || !matches!(URL_SAFE_NO_PAD.decode(&q.challenge),Ok(bytes) if bytes.len()==32)
    {
        return Err(INVALID);
    }
    let (url, state) = begin(&app, &q.redirect_uri, &q.challenge, None).await?;
    Ok(Json(json!({"url":url,"state":state})))
}
#[derive(Deserialize)]
pub struct Finish {
    state: String,
    code: String,
    verifier: String,
}
pub async fn finish(State(app): State<App>, Json(q): Json<Finish>) -> Result<Json<Value>> {
    let token = complete(&app, &q.state, &q.code, None, Some(&q.verifier)).await?;
    Ok(Json(json!({"token":token,"subject":app.config.subject})))
}
