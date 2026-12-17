use crate::{
    catalog::{self, Catalog},
    history::Store,
    report::{self, Snapshot},
    settings,
};
use anyhow::{Context, Result};
use axum::http::StatusCode;
use chrono::Utc;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, Weak},
    time::Duration,
};

pub struct Engine {
    store: Store,
    state: PathBuf,
    roots: Vec<PathBuf>,
    routes: PathBuf,
    cfg: Value,
    snapshot: Snapshot,
    prices: Value,
    cache: HashMap<(String, String), Value>,
    epoch: i64,
}
impl Engine {
    pub fn open(state: PathBuf, roots: Vec<PathBuf>, routes: PathBuf) -> Result<Self> {
        let cfg = settings::load(&state)?;
        let store = Store::open(&state)?;
        let mut engine = Self {
            state,
            store,
            roots,
            routes,
            cfg,
            snapshot: Snapshot::default(),
            prices: json!([]),
            cache: HashMap::new(),
            epoch: -1,
        };
        match Catalog::open(&engine.state, &engine.routes) {
            Ok(catalog) => engine.install(&catalog),
            Err(_) => {
                engine.prices = json!([{"state":"config-error"}]);
                engine.store.record("catalog", "error")?;
            }
        }
        engine.refresh()?;
        Ok(engine)
    }
    fn install(&mut self, catalog: &Catalog) {
        self.prices = catalog.diagnostics();
        self.cache.clear();
        self.snapshot.config = self.cfg.clone();
        self.snapshot.config["catalog"] = json!(catalog.rates());
    }
    fn refresh(&mut self) -> Result<()> {
        self.cache.clear();
        self.snapshot.failed = true;
        let mut roots = self.roots.clone();
        if roots.is_empty() {
            if let Some(root) = std::env::var_os("HERMES_HOME").filter(|s| !s.is_empty()) {
                roots.push(root.into());
            } else if let Some(home) = std::env::var_os("HOME") {
                roots.push(PathBuf::from(home).join(".hermes"));
            }
            roots.extend(
                self.cfg["roots"]
                    .as_array()
                    .context("roots")?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from),
            );
        }
        self.store.sync(
            &roots,
            self.cfg["projects"].as_array().context("projects")?,
            false,
        )?;
        let mut cfg = self.cfg.clone();
        cfg["catalog"] = self.snapshot.config["catalog"].take();
        self.snapshot.config = cfg;
        let rows = self.store.rows()?;
        let sources = self.store.sources()?;
        let events = self.store.events()?;
        let audit = self.store.audit()?;
        self.snapshot.rows = rows;
        self.snapshot.sources = sources;
        self.snapshot.events = events;
        self.snapshot.audit = audit;
        self.snapshot.failed = false;
        Ok(())
    }
    pub fn record(&mut self, action: &str, status: &str) -> Result<()> {
        self.store.record(action, status)?;
        self.snapshot.audit = self.store.audit()?;
        self.cache.clear();
        Ok(())
    }
    pub fn health(&self) -> Value {
        let now = Utc::now().timestamp() as f64;
        let ready = self
            .snapshot
            .sources
            .iter()
            .any(|s| s["synced"].is_number());
        let stale = !ready
            || self.snapshot.failed
            || self.snapshot.sources.iter().any(|s| {
                !s["error"].is_null()
                    || now - s["synced"].as_f64().unwrap_or_default()
                        > self.cfg["interval"].as_f64().unwrap_or(45.) * 3.
            });
        json!({"service":"hermes-analytics","schema":1,"ready":ready,"stale":stale})
    }
    pub fn save(&mut self, v: Value) -> Result<()> {
        settings::save(&self.state, &v)?;
        self.cfg = v;
        self.store.record("settings", "applied")?;
        self.refresh()
    }
    pub fn response(&mut self, route: &str, query: &str) -> Result<Value, StatusCode> {
        let mut params = HashMap::new();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if params.insert(k.into_owned(), v.into_owned()).is_some() {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        let now = Utc::now();
        let epoch = now.timestamp() / 30;
        if epoch != self.epoch {
            self.cache.clear();
            self.epoch = epoch;
        }
        let key = (route.to_owned(), query.to_owned());
        if let Some(row) = self.cache.get(&key) {
            return Ok(row.clone());
        }
        let mut v = report::build(
            &self.snapshot,
            route,
            &params,
            now.timestamp_micros() as f64 / 1e6,
        )
        .map_err(|e| {
            if e.to_string() == "route" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            }
        })?;
        if route == "diagnostics" {
            v["price_sources"] = self.prices.clone();
        }
        if self.cache.len() < 24 && matches!(route, "summary" | "codexbar" | "overview" | "usage") {
            self.cache.insert(key, v.clone());
        }
        Ok(v)
    }
    pub fn run(worker: Weak<Mutex<Self>>) {
        let Some(handle) = worker.upgrade() else {
            return;
        };
        let (dir, config) = match handle.lock() {
            Ok(e) => (e.state.clone(), e.routes.clone()),
            Err(_) => return,
        };
        drop(handle);
        // Сеть не удерживает блокировку аналитики и не останавливает импорт.
        let pricing = worker.clone();
        std::thread::spawn(move || {
            let Ok(mut catalog) = Catalog::open(&dir, &config) else {
                return;
            };
            loop {
                let Some(handle) = pricing.upgrade() else {
                    return;
                };
                let (days, tz) = match handle.lock() {
                    Ok(e) => (
                        e.cfg["catalog_days"].as_u64().unwrap_or_default() as u16,
                        e.cfg["timezone"]
                            .as_str()
                            .and_then(|s| s.parse::<chrono_tz::Tz>().ok())
                            .unwrap_or(chrono_tz::UTC),
                    ),
                    Err(_) => return,
                };
                let now = Utc::now();
                let result = catalog.update(
                    days,
                    now.with_timezone(&tz).date_naive(),
                    now.timestamp(),
                    |feed, day, routes| {
                        anyhow::ensure!(
                            handle.lock().is_ok_and(|e| e.cfg["catalog_days"] == days),
                            "disabled"
                        );
                        catalog::fetch(feed, day, routes)
                    },
                );
                if !matches!(result, Ok(false))
                    && let Ok(mut e) = handle.lock()
                    && e.cfg["catalog_days"] == days
                {
                    e.install(&catalog);
                    let ok = result.is_ok()
                        && e.prices
                            .as_array()
                            .is_some_and(|p| p.iter().all(|v| v["state"] == "ok"));
                    let _ = e.record("catalog", if ok { "ok" } else { "error" });
                }
                drop(handle);
                std::thread::sleep(Duration::from_secs(60));
            }
        });
        std::thread::spawn(move || {
            loop {
                let seconds = match worker.upgrade() {
                    Some(h) => match h.lock() {
                        Ok(e) => e.cfg["interval"].as_u64().unwrap_or(45),
                        Err(_) => return,
                    },
                    None => return,
                };
                std::thread::sleep(Duration::from_secs(seconds));
                let Some(handle) = worker.upgrade() else {
                    return;
                };
                let Ok(mut e) = handle.lock() else { return };
                if e.refresh().is_err() {
                    let _ = e.record("sync", "error");
                }
            }
        });
    }
}
