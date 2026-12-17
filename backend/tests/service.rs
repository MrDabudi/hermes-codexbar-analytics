use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hermes_analytics::server::{Site, router};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use rand::rngs::OsRng;
use serde_json::{Value, json};
use std::path::Path;
use tower::ServiceExt;
const HOST: &str = "127.0.0.1:41219";
fn origin() -> String {
    format!("http://{HOST}")
}
async fn req(
    app: &Router,
    method: Method,
    path: &str,
    host: &str,
    origin: Option<&str>,
    token: &str,
    body: Value,
) -> (u16, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", host)
        .header("Content-Type", "application/json");
    if let Some(o) = origin {
        b = b.header("Origin", o)
    }
    if !token.is_empty() {
        b = b.header("Authorization", format!("Bearer {token}"))
    }
    let r = app
        .clone()
        .oneshot(
            b.body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(r.headers().get("access-control-allow-origin").is_none());
    assert_eq!(r.headers()["cache-control"], "no-store");
    let code = r.status().as_u16();
    (
        code,
        serde_json::from_slice(&to_bytes(r.into_body(), 1024 * 1024).await.unwrap())
            .unwrap_or_default(),
    )
}
async fn get(app: &Router, path: &str, t: &str) -> (u16, Value) {
    req(app, Method::GET, path, HOST, None, t, Value::Null).await
}
async fn post(app: &Router, path: &str, t: &str, v: Value) -> (u16, Value) {
    req(app, Method::POST, path, HOST, Some(&origin()), t, v).await
}
fn open(tmp: &Path, accept: fn(&str) -> bool) -> Router {
    let source = tmp.join("hermes");
    std::fs::create_dir_all(&source).unwrap();
    if !source.join("state.db").exists() {
        let db = rusqlite::Connection::open(source.join("state.db")).unwrap();
        db.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY,source TEXT,started_at REAL,model TEXT,billing_provider TEXT,input_tokens INTEGER,output_tokens INTEGER,cache_read_tokens INTEGER,cache_write_tokens INTEGER,api_call_count INTEGER); INSERT INTO sessions VALUES('private-id','cli',1780000000,'gen-one','vendor-a',1000000,400000,3000000,0,20);").unwrap();
    }
    let state = Site::open(
        tmp.join("local"),
        vec![source],
        HOST,
        Path::new("tests/fixtures/catalog.json"),
        accept,
    )
    .unwrap();
    router(state, tmp.join("ui"))
}
async fn login(app: &Router, key: &SigningKey, purpose: &str) -> (u16, Value) {
    let pk = B64.encode(key.verifying_key().to_encoded_point(false).as_bytes());
    let (code, q) = post(
        app,
        "/api/v2/access/challenge",
        "",
        json!({"purpose":purpose,"publicKey":pk}),
    )
    .await;
    if code != 200 {
        return (code, q);
    }
    let sig: Signature = key.sign(&B64.decode(q["challenge"].as_str().unwrap()).unwrap());
    let result = post(
        app,
        "/api/v2/access/finish",
        "",
        json!({"id":q["id"],"signature":B64.encode(sig.to_bytes())}),
    )
    .await;
    assert_ne!(
        post(
            app,
            "/api/v2/access/finish",
            "",
            json!({"id":q["id"],"signature":B64.encode(sig.to_bytes())})
        )
        .await
        .0,
        200
    );
    result
}
#[tokio::test]
async fn card_access_and_origin_are_scoped() {
    let root = tempfile::tempdir().unwrap();
    let app = open(root.path(), |_| false);
    let key = SigningKey::random(&mut OsRng);
    assert_eq!(get(&app, "/api/v1/summary", "").await.0, 401);
    assert_eq!(
        req(&app, Method::GET, "/health", "other", None, "", Value::Null)
            .await
            .0,
        403
    );
    assert_eq!(
        req(
            &app,
            Method::POST,
            "/api/v1/settings",
            HOST,
            None,
            "",
            json!({})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        req(
            &app,
            Method::POST,
            "/api/v2/access/challenge",
            HOST,
            Some("null"),
            "",
            json!({})
        )
        .await
        .0,
        403
    );
    assert_eq!(login(&app, &key, "enroll").await.0, 403);
    assert_eq!(login(&app, &key, "login").await.0, 401);
    let token = std::fs::read_to_string(root.path().join("local/card")).unwrap();
    let card = token.trim();
    for path in [
        "/api/v1/settings",
        "/api/v1/overview",
        "/api/v2/access/devices",
        "/api/v1/diagnostics",
    ] {
        assert_eq!(get(&app, path, card).await.0, 401);
    }
    let (status, res) = get(&app, "/api/v1/codexbar?period=all", card).await;
    assert_eq!(status, 200);
    assert_eq!(res["summary"]["total"], 4400000);
    assert!(!res.to_string().contains("private-id"));
    assert_eq!(
        get(&app, "/api/v1/codexbar?model=gen-one", card).await.0,
        400
    );
}
#[tokio::test]
async fn trusted_restart_and_settings() {
    let root = tempfile::tempdir().unwrap();
    let app = open(root.path(), |phrase| !phrase.is_empty());
    let key = SigningKey::random(&mut OsRng);
    let (code, session) = login(&app, &key, "enroll").await;
    assert_eq!(code, 200);
    let t = session["token"].as_str().unwrap();
    let mut settings = get(&app, "/api/v1/settings", t).await.1["settings"].clone();
    assert!(settings.is_object());
    let mut bad = settings.clone();
    bad["feeds"] = json!([]);
    assert_eq!(post(&app, "/api/v1/settings", t, bad).await.0, 400);
    settings["prices"] = json!([{"model":"gen-one","provider":"vendor-a","start":"2026-01-01","rates":["2","10","0.1",null]}]);
    assert_eq!(
        post(&app, "/api/v1/settings", t, settings.clone()).await.0,
        200
    );
    assert_eq!(
        get(&app, "/api/v1/settings", t).await.1["settings"],
        settings
    );
    let v = get(&app, "/api/v1/overview?period=all", t).await.1;
    assert_eq!(v["summary"]["api"], "6.3");
    drop(app);
    let app = open(root.path(), |_| false);
    assert_eq!(get(&app, "/api/v1/summary", t).await.0, 401);
    let (code, again) = login(&app, &key, "login").await;
    assert_eq!(code, 200);
    let t = again["token"].as_str().unwrap();
    assert_eq!(
        get(&app, "/api/v1/summary?period=all", t).await.1["summary"]["api"],
        "6.3"
    );
    assert_eq!(
        post(
            &app,
            "/api/v2/access/revoke",
            t,
            json!({"id":session["deviceId"]})
        )
        .await
        .0,
        200
    );
    assert_eq!(get(&app, "/api/v1/settings", t).await.0, 401);
    assert_eq!(login(&app, &key, "login").await.0, 401);
}
#[test]
fn direct_v1_state_is_rejected_before_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("old");
    drop(hermes_analytics::history::Store::open(&state).unwrap());
    let db = std::fs::read(state.join("history.sqlite")).unwrap();
    let files = std::fs::read_dir(&state).unwrap().count();
    assert!(
        Site::open(
            state.clone(),
            vec![tmp.path().to_owned()],
            HOST,
            Path::new("tests/fixtures/catalog.json"),
            |_| false
        )
        .is_err()
    );
    assert_eq!(std::fs::read_dir(&state).unwrap().count(), files);
    assert_eq!(db, std::fs::read(state.join("history.sqlite")).unwrap());
}
