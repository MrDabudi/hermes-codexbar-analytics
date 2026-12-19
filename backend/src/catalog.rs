//! Датированные публичные тарифы на миллион текстовых токенов. Здесь нет перечня моделей.
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    time::Duration,
};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    ProviderMap,
    ModelList,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub format: Format,
    url: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    exclude: Vec<String>,
    #[serde(default)]
    priority: u16,
}
impl Feed {
    pub fn url(&self) -> &str {
        &self.url
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routing {
    pub feeds: Vec<Feed>,
    #[serde(default)]
    providers: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    prefixes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    suffixes: BTreeMap<String, Vec<String>>,
}
fn valid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s != "?" && s.trim() == s && !s.chars().any(char::is_control)
}
impl Routing {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = crate::settings::read_input(path, 65_535, false)?.context("missing routes")?;
        let cfg: Self = serde_json::from_slice(&bytes)?;
        let mut urls = std::collections::BTreeSet::new();
        ensure!(cfg.feeds.len() <= 16, "too many feeds");
        for feed in &cfg.feeds {
            let url = url::Url::parse(&feed.url)?;
            let host = url.domain().context("DNS required")?;
            ensure!(
                url.scheme() == "https"
                    && host.contains('.')
                    && !host.ends_with(".local")
                    && !host.ends_with(".localhost")
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && urls.insert(url),
                "invalid price source"
            );
            ensure!(
                feed.exclude.iter().all(|v| valid(v))
                    && match feed.format {
                        Format::ProviderMap => feed.provider.is_empty(),
                        Format::ModelList => valid(&feed.provider),
                    },
                "invalid source mapping"
            );
        }
        for mapping in [&cfg.providers, &cfg.prefixes, &cfg.suffixes] {
            ensure!(
                mapping
                    .iter()
                    .all(|(p, a)| valid(p) && a.len() <= 16 && a.iter().all(|v| valid(v))),
                "bad mapping"
            );
        }
        Ok(cfg)
    }
    fn aliases(&self, provider: &str, model: &str) -> Vec<String> {
        self.prefixes
            .get(provider)
            .into_iter()
            .flatten()
            .map(|p| format!("{p}{model}"))
            .chain(
                self.suffixes
                    .get(provider)
                    .into_iter()
                    .flatten()
                    .map(|s| format!("{model}{s}")),
            )
            .filter(|k| valid(k))
            .collect()
    }
}
fn unit(v: &Value, scale: u64) -> Option<String> {
    let raw = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    if raw.len() > 48 || raw.starts_with('-') {
        return None;
    }
    let d = Decimal::from_str_exact(&raw)
        .or_else(|_| Decimal::from_scientific(&raw))
        .ok()?
        .checked_mul(Decimal::from(scale))?;
    if d.is_sign_negative() || d > Decimal::from(10_000_000u64) {
        return None;
    }
    Some(d.normalize().to_string())
}
fn values(input: &Value, fields: [&str; 4], scale: u64) -> Value {
    json!(fields.map(|key| unit(&input[key], scale)))
}
const STANDARD: [&str; 4] = ["input", "output", "cache_read", "cache_write"];
fn entry(feed: &Feed, model: &str, cost: &Value, day: &str) -> Value {
    let rates = match feed.format {
        Format::ProviderMap => values(cost, STANDARD, 1),
        Format::ModelList => values(
            cost,
            [
                "prompt",
                "completion",
                "input_cache_read",
                "input_cache_write",
            ],
            1_000_000,
        ),
    };
    let mut item = json!({"model":model,"rates":rates,"status":"catalog","currency":"USD","source":feed.url(),"start":day,"retrieved":day});
    if !rates[0].is_string() || !rates[1].is_string() {
        item["unavailable"] = json!("incomplete");
    }
    match feed.format {
        Format::ProviderMap => {
            if let Some(tiers) = cost.get("tiers") {
                if let Some(first) = tiers
                    .as_array()
                    .filter(|v| v.len() == 1)
                    .map(|v| &v[0])
                    .filter(|t| {
                        t["tier"]["type"] == "context"
                            && t["tier"]["size"].as_i64().is_some_and(|n| n > 0)
                    })
                {
                    item["threshold"] = first["tier"]["size"].clone();
                    item["high"] = values(first, STANDARD, 1);
                    if first.get("reasoning").is_some()
                        && unit(&first["reasoning"], 1) != unit(&first["output"], 1)
                    {
                        item["high_reasoning"] = json!(true);
                    }
                } else if !tiers.as_array().is_some_and(Vec::is_empty) {
                    item["unavailable"] = json!("unsupported-tiers");
                }
            } else if cost.get("context_over_200k").is_some() {
                item["unavailable"] = json!("unverified-threshold");
            }
            if cost.get("reasoning").is_some()
                && unit(&cost["reasoning"], 1) != unit(&cost["output"], 1)
            {
                item["separate_reasoning"] = json!(true);
            }
        }
        Format::ModelList => {
            if cost
                .get("overrides")
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
                || cost
                    .get("request")
                    .is_some_and(|v| unit(v, 1).as_deref() != Some("0"))
            {
                item["unavailable"] = json!("variable");
            }
            if cost.get("internal_reasoning").is_some()
                && unit(&cost["internal_reasoning"], 1) != unit(&cost["completion"], 1)
            {
                item["separate_reasoning"] = json!(true);
            }
        }
    }
    item
}
/// Источник с единым прайсом обслуживает только свой маршрут. Не подменять его ценой разработчика модели.
pub fn parse(feed: &Feed, data: &Value, day: &str, routes: &Routing) -> Result<Vec<Value>> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")?;
    let mut out = Vec::new();
    let mut add = |provider: &str, model: &str, cost: &Value| -> Result<()> {
        if !valid(provider) || !valid(model) || !cost.is_object() {
            return Ok(());
        }
        let quote = entry(feed, model, cost, day);
        for p in std::iter::once(provider).chain(
            routes
                .providers
                .get(provider)
                .into_iter()
                .flatten()
                .map(String::as_str),
        ) {
            if feed
                .exclude
                .iter()
                .any(|name| name == p || name == provider)
            {
                continue;
            }
            let mut row = quote.clone();
            row["provider"] = json!(p);
            row["priority"] = json!(feed.priority);
            row["aliases"] = json!(routes.aliases(p, model));
            row["reference_provider"] = json!(provider);
            let digest = Sha256::digest(serde_json::to_vec(&row)?);
            row["version"] = json!(format!("{day}:{}", hex::encode(&digest[..12])));
            ensure!(out.len() < 60_000, "catalog too large");
            out.push(row);
        }
        Ok(())
    };
    match feed.format {
        Format::ProviderMap => {
            for (p, group) in data.as_object().context("provider map")? {
                let Some(models) = group["models"].as_object() else {
                    continue;
                };
                for (model, info) in models {
                    if info.get("id").is_some_and(|id| id != model) {
                        continue;
                    }
                    add(p, model, &info["cost"])?;
                }
            }
        }
        Format::ModelList => {
            for item in data["data"].as_array().context("router data")? {
                if let Some(model) = item["id"].as_str() {
                    add(&feed.provider, model, &item["pricing"])?;
                }
            }
        }
    }
    ensure!(
        out.iter().any(|r| r.get("unavailable").is_none()),
        "no usable rates"
    );
    Ok(out)
}
pub(crate) fn validate_rates(entries: &[Value]) -> Result<()> {
    for item in entries {
        id(item)?;
        let rates = |v: &Value| {
            v.as_array().is_some_and(|rates| {
                rates.len() == 4 && rates.iter().all(|r| r.is_null() || unit(r, 1).is_some())
            })
        };
        ensure!(rates(&item["rates"]), "bad price");
        if let Some(high) = item.get("high").filter(|v| !v.is_null()) {
            ensure!(
                rates(high) && item["threshold"].as_i64().is_some_and(|n| n > 0),
                "bad price tier"
            );
        }
    }
    Ok(())
}
fn id(v: &Value) -> Result<(&str, &str, &str, &str)> {
    Ok((
        v["provider"].as_str().context("provider")?,
        v["model"].as_str().context("model")?,
        v["route"].as_str().unwrap_or(""),
        v["source"].as_str().unwrap_or(""),
    ))
}
fn same(x: &Value, y: &Value) -> bool {
    [
        "rates",
        "threshold",
        "high",
        "currency",
        "aliases",
        "unavailable",
        "separate_reasoning",
        "high_reasoning",
        "reference_provider",
        "priority",
    ]
    .iter()
    .all(|k| x[*k] == y[*k])
}
/// Дата начала — первое наблюдение тарифа; историю до него не переоцениваем задним числом.
pub fn merge(old: &[Value], incoming: Vec<Value>) -> Result<Vec<Value>> {
    let mut fresh = HashMap::new();
    let mut dates = HashMap::new();
    for row in &incoming {
        let key = id(row)?;
        let day = row["start"].as_str().context("missing start")?;
        if let Some(other) = dates.insert(key.3, day) {
            ensure!(day == other, "inconsistent observation day");
        }
        if let Some(other) = fresh.insert(key, row) {
            ensure!(same(row, other), "ambiguous feed");
        }
    }
    let mut result = old.to_vec();
    let mut unchanged = std::collections::HashSet::new();
    // Только успешно полученные ПОЛНЫЕ источники закрывают исчезнувшие ставки и псевдонимы.
    let mut latest = HashMap::new();
    for (i, row) in old.iter().enumerate() {
        let key = id(row)?;
        if let Some(day) = dates.get(key.3) {
            if row["until"].as_str().is_some_and(|until| until <= *day) {
                continue;
            }
            let start = row["start"].as_str().unwrap_or_default();
            if latest.get(&key).is_none_or(|(last, _)| *last <= start) {
                latest.insert(key, (start, i));
            }
        }
    }
    for (i, row) in old.iter().enumerate() {
        let key = id(row)?;
        let Some(day) = dates.get(key.3) else {
            continue;
        };
        if row["until"].as_str().is_some_and(|end| end <= *day) {
            continue;
        }
        let (start, current) = latest[&key];
        if i != current {
            result[i]["until"] = json!(start);
            continue;
        }
        if fresh.get(&key).is_some_and(|v| same(row, v)) {
            unchanged.insert(key);
            continue;
        }
        ensure!(*day >= start, "catalog clock moved backwards");
        result[i]["until"] = json!(day);
    }
    for row in &incoming {
        let k = id(row)?;
        if !unchanged.contains(&k) && fresh.remove(&k).is_some() {
            result.push(row.clone());
        }
    }
    Ok(result)
}
/// Запрашивается весь публичный справочник, без пользовательских данных, редиректов и ключей API.
pub fn fetch(feed: &Feed, day: &str, routes: &Routing) -> Result<Vec<Value>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut res = agent
        .get(feed.url())
        .header("User-Agent", "LocalPriceCatalog/0.1")
        .header("Accept", "application/json")
        .call()?;
    ensure!(res.status() == 200, "unexpected response");
    let bytes = res
        .body_mut()
        .with_config()
        .limit(24_000_000)
        .read_to_vec()?;
    parse(feed, &serde_json::from_slice(&bytes)?, day, routes)
}

#[derive(Default, Clone, serde::Serialize, Deserialize)]
struct Refresh {
    tried: i64,
    success: Option<i64>,
    failed: bool,
    available: usize,
    // Старый кэш содержал число записей уже с локальными псевдонимами.
    #[serde(default)]
    source_rows: Option<usize>,
}
#[derive(Default, serde::Serialize, Deserialize)]
struct Journal {
    feeds: BTreeMap<String, Refresh>,
    rates: Vec<Value>,
}
/// Открывает только локальный кэш. Вызов update с нулевым интервалом никогда не запрашивает сеть.
pub struct Catalog {
    dir: std::path::PathBuf,
    rules: Routing,
    journal: Journal,
}
const STORE: &str = "catalog-v2.json";
impl Catalog {
    pub fn open(dir: &Path, config: &Path) -> Result<Self> {
        let path = dir.join(STORE);
        let journal = if let Some(bytes) = crate::settings::read_input(&path, 128_000_000, true)? {
            let journal: Journal = serde_json::from_slice(&bytes)?;
            validate_rates(&journal.rates)?;
            journal
        } else {
            Journal::default()
        };
        Ok(Self {
            dir: dir.to_owned(),
            rules: Routing::load(config)?,
            journal,
        })
    }
    pub fn rates(&self) -> &[Value] {
        &self.journal.rates
    }
    pub fn diagnostics(&self) -> Value {
        Value::Array(self.rules.feeds.iter().map(|feed|{
    let last=self.journal.feeds.get(feed.url());
    let state=match last{None=>"pending",Some(x) if x.failed&&x.success.is_some()=>"stale",Some(x) if x.failed=>"unavailable",_=>"ok"};
    json!({"source":feed.url(),"state":state,"tried":last.map(|x|x.tried),"updated":last.and_then(|x|x.success),"available":last.map(|x|x.available)})
  }).collect())
    }
    pub fn update(
        &mut self,
        days: u16,
        day: NaiveDate,
        now: i64,
        mut load: impl FnMut(&Feed, &str, &Routing) -> Result<Vec<Value>>,
    ) -> Result<bool> {
        if days == 0 {
            return Ok(false);
        }
        ensure!(days <= 365, "invalid price interval");
        let day = day.to_string();
        let mut touched = false;
        for feed in &self.rules.feeds {
            let url = feed.url();
            let prev = self.journal.feeds.get(url);
            if prev.is_some_and(|p| {
                now.saturating_sub(p.tried) < 3600
                    || p.success
                        .is_some_and(|t| now.saturating_sub(t) < i64::from(days) * 86400)
            }) {
                continue;
            }
            let mut next = prev.cloned().unwrap_or_default();
            next.tried = now;
            let fresh = load(feed, &day, &self.rules).and_then(|entries| {
                let available = entries
                    .iter()
                    .filter(|x| x.get("unavailable").is_none())
                    .count();
                let unique = entries
                    .iter()
                    .filter(|x| x.get("unavailable").is_none())
                    .map(|x| (&x["reference_provider"], &x["model"]))
                    .collect::<std::collections::HashSet<_>>()
                    .len();
                ensure!(
                    available > 0 && unique >= next.source_rows.unwrap_or_default().div_ceil(2),
                    "incomplete catalog"
                );
                let rates = merge(&self.journal.rates, entries)?;
                Ok((rates, available, unique))
            });
            let rates = match fresh {
                Ok((rates, count, unique)) => {
                    next.source_rows = Some(unique);
                    next.success = Some(now);
                    next.failed = false;
                    next.available = count;
                    rates
                }
                Err(_) => {
                    next.failed = true;
                    self.journal.rates.clone()
                }
            };
            let mut feeds = self.journal.feeds.clone();
            feeds.insert(url.to_string(), next);
            let journal = Journal { feeds, rates };
            self.persist(&journal)?;
            self.journal = journal;
            touched = true;
        }
        Ok(touched)
    }
    fn persist(&self, journal: &Journal) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let data = serde_json::to_vec(journal)?;
        ensure!(data.len() <= 128_000_000, "catalog full");
        let tmp = self
            .dir
            .join(format!(".{STORE}.{:016x}", rand::random::<u64>()));
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let res = (|| -> Result<()> {
            f.write_all(&data)?;
            f.sync_all()?;
            fs::rename(&tmp, self.dir.join(STORE))?;
            Ok(())
        })();
        if res.is_err() {
            let _ = fs::remove_file(tmp);
        }
        res
    }
}
