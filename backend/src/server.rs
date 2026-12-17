use crate::{access::Trust, engine::Engine, settings};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Route, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode as Code, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use fs2::FileExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use subtle::ConstantTimeEq;
use tower_http::services::{ServeDir, ServeFile};

pub struct Site {
    host: String,
    origin: String,
    card: String,
    trust: Mutex<Trust>,
    engine: Arc<Mutex<Engine>>,
    confirm: fn(&str) -> bool,
    _lock: fs::File,
}
type App = Arc<Site>;
type Reply = Result<Json<Value>, Code>;
const INTERNAL: Code = Code::SERVICE_UNAVAILABLE;
const DENY: Code = Code::UNAUTHORIZED;
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
impl Site {
    pub fn open(
        dir: PathBuf,
        roots: Vec<PathBuf>,
        host: &str,
        routes: &Path,
        confirm: fn(&str) -> bool,
    ) -> Result<App> {
        let lock = Self::lock_state(&dir)?;
        let origin = format!("http://{host}");
        let card = settings::card(&dir)?;
        let trust = Mutex::new(Trust::open(&dir, &origin)?);
        Ok(Arc::new(Self {
            host: host.to_string(),
            origin,
            card,
            trust,
            engine: Arc::new(Mutex::new(Engine::open(dir, roots, routes.to_owned())?)),
            confirm,
            _lock: lock,
        }))
    }
    /// Общая проверка каталога и единственная блокировка для сервера и консольного импорта.
    pub(crate) fn lock_state(dir: &Path) -> Result<fs::File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        settings::check(dir, true)?;
        anyhow::ensure!(
            !dir.join(".importing").try_exists()?,
            "incomplete migration"
        );
        // Проверка до любых служебных записей: общая схема SQLite сама по себе не доказывает v2.
        for name in ["installation.json", "admin", "pair", "state.db"] {
            anyhow::ensure!(!dir.join(name).try_exists()?, "wrong state directory");
        }
        let marker = dir.join(".analytics-v2");
        if marker.try_exists()? {
            settings::check(&marker, false)?;
            anyhow::ensure!(fs::read(&marker)? == b"2", "bad state marker");
        } else {
            anyhow::ensure!(
                !dir.join("history.sqlite").try_exists()?,
                "v1 import required"
            );
        }
        let path = dir.join("v2.lock");
        if path.try_exists()? {
            settings::check(&path, false)?;
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(path)?;
        lock.try_lock_exclusive()?;
        if !marker.try_exists()? {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(marker)?;
            f.write_all(b"2")?;
            f.sync_all()?;
        }
        Ok(lock)
    }
    pub fn background(&self) {
        Engine::run(Arc::downgrade(&self.engine));
    }
    fn authorize(&self, h: &HeaderMap, card_ok: bool) -> Result<(), Code> {
        let t = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .ok_or(DENY)?;
        if card_ok && bool::from(t.as_bytes().ct_eq(self.card.as_bytes())) {
            return Ok(());
        }
        self.trust
            .lock()
            .map_err(|_| INTERNAL)?
            .authorize(t, now())
            .ok_or(DENY)
            .map(|_| ())
    }
}
async fn boundary(State(app): State<App>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok());
    let valid_origin = match h.get(header::ORIGIN) {
        Some(v) => v.as_bytes() == app.origin.as_bytes(),
        None => req.method() == Method::GET || req.method() == Method::HEAD,
    };
    let mut response = if host != Some(&app.host)
        || !valid_origin
        || h.get_all(header::ORIGIN).iter().count() > 1
        || h.get_all(header::HOST).iter().count() != 1
        || h.get_all(header::AUTHORIZATION).iter().count() > 1
        || req.uri().authority().is_some()
        || h.get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
    {
        Code::FORBIDDEN.into_response()
    } else if req.uri().query().is_some_and(|v| v.len() > 4096) {
        Code::URI_TOO_LONG.into_response()
    } else {
        next.run(req).await
    };
    let h = response.headers_mut();
    for (k, v) in [
        ("cache-control", "no-store"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'",
        ),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
    response
}
async fn run(f: impl FnOnce() -> Reply + Send + 'static) -> Reply {
    tokio::task::spawn_blocking(f).await.map_err(|_| INTERNAL)?
}
async fn health(State(app): State<App>) -> Reply {
    run(move || Ok(Json(app.engine.lock().map_err(|_| INTERNAL)?.health()))).await
}
async fn report(
    State(app): State<App>,
    Route(route): Route<String>,
    h: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Reply {
    app.authorize(&h, route == "codexbar")?;
    run(move || {
        let mut engine = app.engine.lock().map_err(|_| INTERNAL)?;
        app.authorize(&h, route == "codexbar")?;
        let mut response = engine.response(&route, raw.as_deref().unwrap_or(""))?;
        if matches!(route.as_str(), "diagnostics" | "audit") {
            response["access_audit"] = Value::Array(
                app.trust
                    .lock()
                    .map_err(|_| INTERNAL)?
                    .audit()
                    .map_err(|_| INTERNAL)?,
            );
        }
        Ok(Json(response))
    })
    .await
}
async fn save(State(app): State<App>, h: HeaderMap, Json(v): Json<Value>) -> Reply {
    app.authorize(&h, false)?;
    settings::validate(&v).map_err(|_| Code::BAD_REQUEST)?;
    run(move || {
        let mut e = app.engine.lock().map_err(|_| INTERNAL)?;
        app.authorize(&h, false)?;
        e.save(v).map_err(|_| INTERNAL)?;
        Ok(Json(json!({"saved":true})))
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Challenge {
    public_key: String,
    purpose: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finish {
    id: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revoke {
    id: String,
}
async fn challenge(State(a): State<App>, Json(p): Json<Challenge>) -> Reply {
    a.trust
        .lock()
        .map_err(|_| INTERNAL)?
        .start(&p.public_key, &p.purpose, now())
        .map(Json)
        .map_err(|_| DENY)
}
async fn finish(State(a): State<App>, Json(p): Json<Finish>) -> Reply {
    let proof = a
        .trust
        .lock()
        .map_err(|_| INTERNAL)?
        .verify(&p.id, &p.signature, now())
        .map_err(|_| DENY)?;
    run(move || {
        let enroll = proof.phrase().is_some();
        let approved = proof.phrase().is_some_and(a.confirm);
        let result = a
            .trust
            .lock()
            .map_err(|_| INTERNAL)?
            .accept(proof, approved, now());
        if enroll && result.is_err() {
            a.engine
                .lock()
                .map_err(|_| INTERNAL)?
                .record("enroll", "denied")
                .map_err(|_| INTERNAL)?;
        }
        result.map(Json).map_err(|_| Code::FORBIDDEN)
    })
    .await
}
async fn devices(State(a): State<App>, h: HeaderMap) -> Reply {
    a.authorize(&h, false)?;
    let items = a
        .trust
        .lock()
        .map_err(|_| INTERNAL)?
        .devices()
        .map_err(|_| INTERNAL)?;
    Ok(Json(json!({"items":items})))
}
async fn revoke(State(a): State<App>, h: HeaderMap, Json(p): Json<Revoke>) -> Reply {
    a.authorize(&h, false)?;
    a.trust
        .lock()
        .map_err(|_| INTERNAL)?
        .revoke(&p.id)
        .map_err(|_| INTERNAL)?;
    Ok(Json(json!({"revoked":true})))
}
async fn settings_read(State(a): State<App>, h: HeaderMap, query: RawQuery) -> Reply {
    report(State(a), Route("settings".into()), h, query).await
}
pub fn router(app: App, assets: PathBuf) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/v1/{route}", get(report))
        .route("/api/v1/settings", get(settings_read).post(save))
        .route("/api/v2/access/challenge", post(challenge))
        .route("/api/v2/access/finish", post(finish))
        .route("/api/v2/access/devices", get(devices))
        .route("/api/v2/access/revoke", post(revoke))
        .route_service("/", ServeFile::new(assets.join("index.html")))
        .nest_service("/assets", ServeDir::new(assets.join("assets")))
        .fallback(|| async { Code::NOT_FOUND })
        .layer(DefaultBodyLimit::max(524288))
        .layer(middleware::from_fn_with_state(app.clone(), boundary))
        .with_state(app)
}
