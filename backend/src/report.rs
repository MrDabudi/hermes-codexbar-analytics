//! Формирование аналитических ответов v1 по одному неизменяемому снимку.
#[path = "pricing.rs"]
mod pricing;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Default)]
pub struct Snapshot {
    pub rows: Vec<Value>,
    pub sources: Vec<Value>,
    pub events: Vec<Value>,
    pub audit: Vec<Value>,
    pub config: Value,
    pub failed: bool,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn amount(v: &Value) -> Result<Option<Decimal>> {
    if v.is_null() {
        return Ok(None);
    }
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => anyhow::bail!("amount"),
    };
    Ok(Some(
        Decimal::from_str_exact(&s).or_else(|_| Decimal::from_scientific(&s))?,
    ))
}

fn money(n: Option<Decimal>) -> Value {
    json!(n.map(|x| x.normalize().to_string()))
}

fn ratio(n: i64, d: i64) -> Option<f64> {
    (d != 0).then(|| n as f64 / d as f64)
}

fn per(n: Option<Decimal>, d: i64) -> Value {
    money(n.and_then(|x| x.checked_div(d.into())))
}

struct Row<'a> {
    raw: &'a Value,
    time: f64,
    day: NaiveDate,
    created: f64,
    logical: &'a str,
    role: &'static str,
    subscription: &'a str,
    account: &'a str,
    quote: Option<pricing::Quote>,
    actual: Option<Decimal>,
    estimate: Option<Decimal>,
}

impl Row<'_> {
    fn field(&self, k: &str) -> &str {
        match k {
            "logical" | "agent" => self.logical,
            "vendor" => self.raw["vendor"]
                .as_str()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| {
                    text(self.raw, "model")
                        .split_once('/')
                        .map(|(v, _)| v)
                        .unwrap_or_else(|| text(self.raw, "provider"))
                }),
            "family" => text(self.raw, "model")
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .split('-')
                .next()
                .unwrap_or_default(),
            "subscription" => self.subscription,
            "account" => self.account,
            _ => text(self.raw, k),
        }
    }
    fn n(&self, k: &str) -> i64 {
        self.raw[k].as_i64().unwrap_or_default()
    }
    fn flag(&self, k: &str) -> bool {
        self.raw[k].as_bool().unwrap_or_else(|| self.n(k) != 0)
    }
}

fn sum_known(mut it: impl Iterator<Item = Decimal>) -> Result<Option<Decimal>> {
    let Some(first) = it.next() else {
        return Ok(None);
    };
    Ok(Some(
        it.try_fold(first, Decimal::checked_add).context("sum")?,
    ))
}

fn aggregate(rows: &[&Row<'_>]) -> Result<Value> {
    let counted = rows.iter().copied().filter(|r| !r.flag("included"));
    let sum = |k: &str| counted.clone().map(|r| r.n(k)).sum::<i64>();
    let quotes = counted
        .clone()
        .filter(|r| r.n("total") > 0)
        .filter_map(|r| r.quote.as_ref());
    let api = sum_known(quotes.clone().map(|q| q.api))?;
    let priced = counted
        .clone()
        .filter(|r| r.quote.is_some())
        .map(|r| r.n("total"))
        .sum::<i64>();
    let total = sum("total");
    let calls = sum("calls");
    let input = sum("uncached") + sum("read") + sum("write");
    let mut x = json!({
        "total": total,
        "input": input,
        "uncached": sum("uncached"),
        "output": sum("output"),
        "read": sum("read"),
        "write": sum("write"),
        "reasoning": sum("reasoning"),
        "calls": calls,
        "api": money(api),
        "actual": money(sum_known(counted.clone().filter_map(|r|r.actual))?),
        "estimate": money(sum_known(counted.clone().filter_map(|r|r.estimate))?),
        "tariffs": quotes.clone().map(|q|&q.tariff).collect::<BTreeSet<_>>(),
        "assumed_tier": quotes.clone().any(|q|q.assumed),
        "priced": priced,
        "coverage": ratio(priced,total),
        "cache_hit": ratio(sum("read"),input),
        "reasoning_share": ratio(sum("reasoning"),sum("output")),
        "average_tokens": ratio(total,calls),
        "average_cost": per(api.filter(|_|priced==total),calls),
        "per_million": per(api.and_then(|v|v.checked_mul(Decimal::from(1_000_000))),priced)
    });
    for (i, key) in pricing::PARTS.iter().enumerate() {
        let known = counted
            .clone()
            .filter(|r| r.n(key) > 0 && r.quote.is_some());
        x[format!("priced_{key}")] = json!(known.clone().map(|r| r.n(key)).sum::<i64>());
        x[format!("api_{key}")] = money(sum_known(
            known.filter_map(|r| r.quote.as_ref().map(|q| q.parts[i])),
        )?);
    }
    if calls == 0 && counted.clone().next().is_some() && counted.clone().all(|r| r.flag("legacy")) {
        x["calls"] = Value::Null;
    }
    let active = rows
        .iter()
        .copied()
        .filter(|r| r.n("total") != 0 || r.n("calls") != 0);
    x["sessions"] = json!(
        active
            .clone()
            .filter(|r| r.role == "main")
            .map(|r| r.logical)
            .collect::<HashSet<_>>()
            .len()
    );
    x["technical"] = json!(
        rows.iter()
            .map(|r| r.field("sid"))
            .collect::<HashSet<_>>()
            .len()
    );
    for (name, k) in [
        ("projects", "project"),
        ("profiles", "profile"),
        ("agents", "agent"),
    ] {
        x[name] = json!(
            active
                .clone()
                .map(|r| r.field(k))
                .filter(|s| k != "project" || *s != "?")
                .collect::<HashSet<_>>()
                .len()
        );
    }
    x["last"] = json!(rows.iter().map(|r| r.time).reduce(f64::max));
    Ok(x)
}

type Params = HashMap<String, String>;

fn param<'a>(p: &'a Params, k: &str, default: &'a str) -> &'a str {
    p.get(k).map(String::as_str).unwrap_or(default)
}

fn date(s: &str) -> Result<NaiveDate> {
    ensure!(
        s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-',
        "date"
    );
    let day = s.parse::<NaiveDate>()?;
    ensure!(day.year() > 0, "year");
    Ok(day)
}

fn stamp(t: f64) -> Result<DateTime<Utc>> {
    ensure!(t.is_finite(), "time");
    DateTime::from_timestamp_micros((t * 1e6).round_ties_even() as i64).context("time")
}

fn iso(t: f64) -> Result<String> {
    let t = stamp(t)?;
    let precision = if t.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    Ok(t.to_rfc3339_opts(precision, false))
}

fn day(t: f64, tz: Tz) -> Result<NaiveDate> {
    Ok(stamp(t)?.with_timezone(&tz).date_naive())
}

fn local(dt: NaiveDateTime, tz: Tz) -> Result<f64> {
    // Как fold=0: при пропуске местного времени действует прежнее смещение.
    let local = tz
        .from_local_datetime(&dt)
        .earliest()
        .or_else(|| {
            let before = dt.checked_sub_signed(chrono::Duration::days(1))?;
            tz.from_local_datetime(&before)
                .earliest()?
                .checked_add_signed(chrono::Duration::days(1))
        })
        .context("local time")?;
    Ok(local.timestamp_micros() as f64 / 1e6)
}

fn midnight(day: NaiveDate, tz: Tz) -> Result<f64> {
    local(day.and_hms_opt(0, 0, 0).context("midnight")?, tz)
}

struct Window {
    start: f64,
    end: f64,
    days: i64,
}

impl Window {
    fn contains(&self, t: f64) -> bool {
        (self.start..self.end).contains(&t)
    }
    fn new(period: &str, now: f64, tz: Tz, first: f64, p: &Params, cfg: &Value) -> Result<Self> {
        let today = day(now, tz)?;
        let mut end = today.succ_opt().context("end")?;
        let start = match period {
            "24h" => {
                return Ok(Self {
                    start: now - 86400.0,
                    end: now,
                    days: 1,
                });
            }
            "today" => today,
            "yesterday" => {
                end = today;
                today.pred_opt().context("yesterday")?
            }
            "7d" | "30d" | "90d" => end
                .checked_sub_days(Days::new(period.trim_end_matches('d').parse()?))
                .context("range")?,
            "month" => today.with_day(1).context("month")?,
            "previous" => {
                end = today.with_day(1).context("month")?;
                end.pred_opt()
                    .and_then(|v| v.with_day(1))
                    .context("previous")?
            }
            "all" => day(first.min(now), tz)?,
            "custom" => {
                end = date(param(p, "to", ""))?.succ_opt().context("to")?;
                date(param(p, "from", ""))?
            }
            "cycle" => {
                let sub = list(cfg, "subscriptions")
                    .iter()
                    .find(|s| text(s, "name") == param(p, "subscription", ""))
                    .context("subscription")?;
                end = date(text(sub, "next"))?;
                date(text(sub, "start"))?
            }
            _ => bail!("period"),
        };
        let days = (end - start).num_days();
        ensure!((1..=36600).contains(&days) && end.year() <= 9999, "range");
        Ok(Self {
            start: midnight(start, tz)?,
            end: midnight(end, tz)?,
            days,
        })
    }
}

const FILTERS: [&str; 15] = [
    "provider",
    "model",
    "project",
    "profile",
    "agent",
    "logical",
    "task",
    "route",
    "source",
    "mode",
    "sid",
    "family",
    "vendor",
    "account",
    "subscription",
];

fn prepare<'a>(
    data: &'a Snapshot,
    tz: Tz,
    current: Option<NaiveDate>,
    idx: &pricing::Index<'_>,
    cycles: &[pricing::Cycle<'a>],
) -> Result<Vec<Row<'a>>> {
    let ids: HashMap<_, _> = data.rows.iter().map(|r| (text(r, "sid"), r)).collect();
    let mut rows = Vec::with_capacity(data.rows.len());
    for raw in &data.rows {
        let time = raw["time"].as_f64().context("time")?;
        let mut root = ids[text(raw, "sid")];
        let mut seen = HashSet::new();
        while root["kind"].as_i64().unwrap_or_default() == 0
            && !matches!(text(root, "source"), "tool" | "subagent")
        {
            seen.insert(text(root, "sid"));
            let Some(parent) = ids.get(text(root, "parent")) else {
                break;
            };
            if seen.contains(text(parent, "sid")) || text(parent, "reason") != "compression" {
                break;
            }
            root = parent;
        }
        let role = match text(root, "source") {
            _ if root["kind"] == 1 => "subagent",
            "subagent" => "subagent",
            "cron" | "curator" | "tool" | "oneshot" | "unknown" | "?" | "worker" => "service",
            _ => "main",
        };
        let mut r = Row {
            raw,
            time,
            created: root["start"].as_f64().context("start")?,
            logical: text(root, "sid"),
            role,
            day: day(time, tz)?,
            subscription: "?",
            account: "?",
            quote: None,
            actual: amount(&raw["actual"])?,
            estimate: amount(&raw["estimate"])?,
        };
        r.quote = idx.quote(&r, &current.unwrap_or(r.day).to_string())?;
        let mut matches = cycles.iter().filter(|c| c.matches(&r));
        if let (Some(c), None) = (matches.next(), matches.next()) {
            r.subscription = text(c.sub, "name");
            r.account = c.sub["account"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("?");
        }
        rows.push(r);
    }
    Ok(rows)
}

fn tools(rows: &[&Row<'_>]) -> Option<i64> {
    let seen: HashMap<_, _> = rows
        .iter()
        .map(|r| (r.field("sid"), r.raw["tools"].as_i64()))
        .collect();
    seen.into_values().flatten().reduce(|a, b| a + b)
}

fn quality(
    data: &Snapshot,
    rows: &[&Row<'_>],
    summary: &Value,
    updated: Option<f64>,
    now: f64,
) -> Value {
    let interval = data.config["interval"].as_f64().unwrap_or(45.0);
    let stale = data.failed
        || data.sources.iter().any(|s| {
            !text(s, "error").is_empty()
                || s["error"] == true
                || now - s["synced"].as_f64().unwrap_or_default() > interval * 3.0
        });
    let unknown = rows
        .iter()
        .filter(|r| r.quote.is_none() && r.n("total") != 0)
        .map(|r| r.field("model"))
        .collect::<BTreeSet<_>>();
    let default = if rows.is_empty() { "unknown" } else { "exact" };
    let priced = summary["priced"].as_i64().unwrap_or_default();
    json!({
        "sources": if stale{"stale"}else if updated.is_some(){"exact"}else{"unknown"},
        "tokens": if rows.iter().any(|r|r.flag("legacy")||matches!(r.field("origin"),"conflict"|"remainder")){"partial"}else{default},
        "time": if rows.iter().any(|r|r.field("timing")!="exact"){"estimated"}else{default},
        "project": if rows.iter().any(|r|matches!(r.field("via"),"unknown"|"cwd")){"partial"}else{default},
        "api": if priced==0{"unknown"}else if priced<summary["total"].as_i64().unwrap_or_default(){"partial"}else{"estimated"},
        "actual": if summary["actual"].is_null(){"unknown"}else{"partial"},
        "estimated_tokens": rows.iter().filter(|r|!r.flag("included")&&r.field("timing")!="exact").map(|r|r.n("total")).sum::<i64>(),
        "unknown_prices": unknown
    })
}

fn calendar(
    s: &mut Value,
    selected: &[&Row<'_>],
    inside: &[&Row<'_>],
    window: &Window,
    tz: Tz,
    series: bool,
    card_only: bool,
) -> Result<Vec<Value>> {
    let mut new: HashMap<NaiveDate, HashSet<&str>> = HashMap::new();
    let mut children = HashSet::new();
    let mut ended = HashSet::new();
    for r in selected {
        if window.contains(r.created) {
            match r.role {
                "main" => {
                    new.entry(day(r.created, tz)?)
                        .or_default()
                        .insert(r.logical);
                }
                "subagent" => {
                    children.insert(r.logical);
                }
                _ => {}
            }
        }
        if r.role == "main"
            && r.field("reason") != "compression"
            && r.raw["end"]
                .as_f64()
                .is_some_and(|t| t != 0.0 && window.contains(t))
        {
            ended.insert(r.logical);
        }
    }
    let mut buckets: HashMap<_, Vec<_>> = HashMap::new();
    let mut sessions = HashMap::new();
    let mut projects = HashSet::new();
    let mut profiles = HashSet::new();
    let mut active_days = HashSet::new();
    for &r in inside {
        if series {
            buckets.entry(r.day).or_default().push(r);
        }
        if r.role == "main" {
            *sessions.entry(r.logical).or_insert(0i64) += r.n("total");
        }
        if r.n("total") != 0 || r.n("calls") != 0 {
            profiles.insert((r.day, r.field("profile")));
            if r.field("project") != "?" {
                projects.insert((r.day, r.field("project")));
                active_days.insert(r.day);
            }
        }
    }
    let created = new.values().map(HashSet::len).sum::<usize>() as i64;
    s["created"] = json!(created);
    s["ended"] = json!(ended.len());
    s["subagents"] = json!(children.len());
    s["sessions_daily"] = json!(ratio(created, window.days));
    s["sessions_active"] = json!(ratio(created, new.len() as i64));
    s["projects_daily"] = json!(ratio(projects.len() as i64, window.days));
    s["projects_active"] = json!(ratio(projects.len() as i64, active_days.len() as i64));
    s["profiles_daily"] = json!(ratio(profiles.len() as i64, window.days));
    s["subagents_daily"] = json!(ratio(children.len() as i64, window.days));
    let mut totals: Vec<_> = sessions.into_values().collect();
    totals.sort_unstable();
    let mid = totals.len() / 2;
    s["median_session"] = if totals.is_empty() {
        Value::Null
    } else if totals.len().is_multiple_of(2) {
        json!((totals[mid - 1] as f64 + totals[mid] as f64) / 2.0)
    } else {
        json!(totals[mid])
    };
    s["average_session"] = json!(ratio(totals.iter().sum(), totals.len() as i64));
    s["tools"] = json!(tools(inside));
    s["auxiliary"] = json!(
        inside
            .iter()
            .filter(|r| !r.flag("included") && !matches!(r.field("task"), "main" | "voice_chat"))
            .map(|r| r.n("total"))
            .sum::<i64>()
    );
    let mut days = Vec::new();
    if series {
        let mut d = day(window.start, tz)?;
        let last = day(window.end - 0.000001, tz)?;
        if card_only {
            d = d.max(last.checked_sub_days(Days::new(119)).context("range")?);
        }
        let empty = aggregate(&[])?;
        while d <= last {
            let mut v = match buckets.get(&d) {
                Some(b) => aggregate(b)?,
                None => empty.clone(),
            };
            v["date"] = json!(d);
            v["created"] = json!(new.get(&d).map_or(0, HashSet::len));
            days.push(v);
            d = d.succ_opt().context("day")?;
        }
    }
    Ok(days)
}

fn dimension(route: &str) -> Option<&'static str> {
    Some(match route {
        "providers" => "provider",
        "models" => "model",
        "projects" => "project",
        "profiles" => "profile",
        "agents" => "agent",
        "sessions" => "logical",
        "tasks" => "task",
        "routes" => "route",
        _ => return None,
    })
}

fn groups(rows: &[&Row<'_>], key: &str, total: i64) -> Result<Vec<Value>> {
    // Индекс сохраняет порядок первого появления при одинаковом объёме.
    let mut index = HashMap::new();
    let mut buckets: Vec<Vec<_>> = Vec::new();
    for &r in rows {
        let id = if key == "model" {
            (r.field(key), r.field("route"), r.field("mode"))
        } else {
            (r.field(key), "", "")
        };
        let i = *index.entry(id).or_insert_with(|| {
            buckets.push(Vec::new());
            buckets.len() - 1
        });
        buckets[i].push(r);
    }
    let mut entries = Vec::with_capacity(buckets.len());
    for b in buckets {
        let first = b[0];
        let mut x = aggregate(&b)?;
        if key == "model" {
            for k in ["route", "mode", "provider"] {
                x[k] = json!(first.field(k));
            }
        }
        x["name"] = json!(first.field(key));
        x["share"] = json!(ratio(x["total"].as_i64().context("total")?, total));
        x["days"] = json!(b.iter().map(|r| r.day).collect::<HashSet<_>>().len());
        for (dst, k) in [("models", "model"), ("providers", "provider")] {
            x[dst] = json!(b.iter().map(|r| r.field(k)).collect::<BTreeSet<_>>());
        }
        x["average_session_cost"] = per(
            amount(&x["api"])?.filter(|_| x["total"] == x["priced"]),
            x["agents"].as_i64().context("agents")?,
        );
        if matches!(key, "logical" | "agent") {
            let start = b.iter().map(|r| r.created).fold(first.created, f64::min);
            let latest = b
                .iter()
                .copied()
                .reduce(|a, b| {
                    if a.raw["start"].as_f64() < b.raw["start"].as_f64() {
                        b
                    } else {
                        a
                    }
                })
                .context("session")?;
            let end = latest.raw["end"].as_f64();
            x["start"] = json!(start);
            x["end"] = json!(end);
            x["span"] = json!(end.filter(|t| *t != 0.0 && *t >= start).map(|t| t - start));
            x["role"] = json!(first.role);
            x["tools"] = json!(tools(&b));
            for k in ["source", "profile", "project"] {
                x[k] = json!(first.field(k));
            }
        }
        entries.push(x);
    }
    entries.sort_by_key(|x| std::cmp::Reverse(x["total"].as_i64()));
    Ok(entries)
}

fn page(result: &mut Value, mut entries: Vec<Value>, p: &Params) -> Result<()> {
    let limit = param(p, "limit", "100").parse::<usize>()?;
    let offset = param(p, "offset", "0").parse::<usize>()?;
    ensure!((1..=500).contains(&limit), "limit");
    let field = param(p, "sort", "");
    if !field.is_empty() {
        ensure!(
            matches!(
                field,
                "total"
                    | "calls"
                    | "api"
                    | "span"
                    | "start"
                    | "last"
                    | "name"
                    | "date"
                    | "sessions"
                    | "read"
                    | "output"
                    | "input"
                    | "fee"
                    | "saving"
                    | "days"
            ),
            "sort"
        );
        let asc = param(p, "order", "desc") == "asc";
        entries.sort_by(|a, b| {
            let a = &a[field];
            let b = &b[field];
            let order = match field {
                "api" | "fee" | "saving" => amount(a).ok().flatten().cmp(&amount(b).ok().flatten()),
                "date" | "name" => a.as_str().cmp(&b.as_str()),
                "start" if a.is_string() || b.is_string() => a.as_str().cmp(&b.as_str()),
                "start" | "last" | "span" => a
                    .as_f64()
                    .partial_cmp(&b.as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal),
                _ => a.as_i64().cmp(&b.as_i64()),
            };
            if asc { order } else { order.reverse() }
        });
    }
    // Хеш полного отсортированного среза, а не только текущей страницы.
    use sha2::{Digest, Sha256};
    let mut revision = Sha256::new();
    serde_json::to_writer(&mut revision, &entries)?;
    result["snapshot"] = json!(hex::encode(revision.finalize()));
    result["count"] = json!(entries.len());
    result["offset"] = json!(offset);
    result["items"] = Value::Array(entries.into_iter().skip(offset).take(limit).collect());
    Ok(())
}

fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::Object(keys.iter().map(|&k| (k.to_owned(), v[k].clone())).collect())
}

fn card(result: &mut Value, daily: &[Value], models: Vec<Value>, providers: Vec<Value>) {
    // Для ключа карточки передаём только разрешённые агрегаты, без строк сессий и маршрутов.
    result["subscriptions"] = Value::Array(
        list(result, "subscriptions")
            .iter()
            .take(3)
            .map(|b| {
                pick(
                    b,
                    &[
                        "fee", "saving", "factor", "currency", "start", "next", "api",
                    ],
                )
            })
            .collect(),
    );
    result["daily"] = Value::Array(
        daily
            .iter()
            .map(|d| pick(d, &["date", "total", "api", "priced"]))
            .collect(),
    );
    for (key, entries) in [("models", models), ("providers", providers)] {
        result[key] = Value::Array(
            entries
                .iter()
                .take(4)
                .filter(|x| x["total"] != 0)
                .map(|x| {
                    let mut item = pick(x, &["name", "total", "api", "priced"]);
                    if key == "models" {
                        let duplicate = entries.iter().any(|other| {
                            other["name"] == x["name"]
                                && other["provider"] == x["provider"]
                                && other["mode"] == x["mode"]
                                && other["route"] != x["route"]
                        });
                        let tag = if duplicate {
                            use sha2::{Digest, Sha256};
                            format!(
                                "[{}] ",
                                hex::encode(&Sha256::digest(text(x, "route").as_bytes())[..4])
                            )
                        } else {
                            String::new()
                        };
                        item["name"] = json!(format!(
                            "{tag}{} · {} / {}",
                            text(x, "name"),
                            text(x, "provider"),
                            text(x, "mode")
                        ));
                    }
                    item
                })
                .collect(),
        );
    }
}

fn overview(
    result: &mut Value,
    rows: &[Row<'_>],
    selected: &[&Row<'_>],
    window: &Window,
    tz: Tz,
    now: f64,
) -> Result<()> {
    let start = stamp(window.start)?.with_timezone(&tz).naive_local();
    let end = stamp(window.end)?.with_timezone(&tz).naive_local();
    let prev = local(
        start.checked_sub_signed(end - start).context("previous")?,
        tz,
    )?;
    let prior: Vec<_> = selected
        .iter()
        .copied()
        .filter(|r| (prev..window.start).contains(&r.time))
        .collect();
    result["previous"] = if !prior.is_empty()
        && rows
            .iter()
            .any(|r| r.raw["start"].as_f64().is_some_and(|t| t <= window.start))
    {
        let mut x = aggregate(&prior)?;
        x["start"] = json!(iso(prev)?);
        x["end"] = result["start"].clone();
        x
    } else {
        Value::Null
    };
    let today = day(now, tz)?;
    for (key, day) in [
        ("today", today),
        ("month", today.with_day(1).context("month")?),
    ] {
        let cutoff = midnight(day, tz)?;
        let subset = selected
            .iter()
            .filter(|r| !r.flag("included") && (cutoff..=now).contains(&r.time));
        result[key] = if result["updated"].is_null() {
            Value::Null
        } else {
            json!(subset.clone().map(|r| r.n("total")).sum::<i64>())
        };
        let priced = subset
            .clone()
            .filter(|r| r.quote.is_some())
            .map(|r| r.n("total"))
            .sum::<i64>();
        let api = sum_known(subset.filter_map(|r| r.quote.as_ref().map(|q| q.api)))?;
        result[format!("{key}_cost")] = json!({"api":money(api),"priced":priced});
    }
    for k in FILTERS {
        if !matches!(k, "logical" | "sid" | "agent") {
            result["choices"][k] = json!(rows.iter().map(|r| r.field(k)).collect::<BTreeSet<_>>());
        }
    }
    Ok(())
}

fn parallelism(
    events: &[Value],
    allowed: Option<HashSet<&str>>,
    start: f64,
    end: f64,
) -> Result<Value> {
    let mut pairs = HashMap::new();
    for e in events {
        if allowed
            .as_ref()
            .is_some_and(|ids| !ids.contains(text(e, "sid")))
        {
            continue;
        }
        let i = match text(e, "kind") {
            "start" => 0,
            "stop" => 1,
            _ => continue,
        };
        pairs.entry(text(e, "key")).or_insert([None, None])[i]
            .get_or_insert(e["time"].as_f64().context("event time")?);
    }
    let mut changes = Vec::new();
    let mut unpaired = 0;
    for limits in pairs.into_values() {
        match limits {
            [Some(a), Some(b)] if a <= b => {
                let a = a.max(start);
                let b = b.min(end);
                if a < b {
                    changes.extend([(a, 1), (b, -1)]);
                }
            }
            _ => {
                unpaired += usize::from(
                    limits
                        .into_iter()
                        .flatten()
                        .any(|t| (start..end).contains(&t)),
                )
            }
        }
    }
    let paired = changes.len() / 2;
    if paired == 0 {
        return Ok(
            json!({"peak":null,"average":null,"active_average":null,"mean_seconds":null,"unpaired":unpaired,"paired":0}),
        );
    }
    // Окончание в той же точке предшествует началу следующего интервала.
    changes.sort_unstable_by(|(t, a), (u, b)| t.total_cmp(u).then(a.cmp(b)));
    let (mut level, mut peak, mut active, mut area, mut last) = (0, 0, 0.0, 0.0, start);
    for (t, delta) in changes {
        if level > 0 {
            active += t - last;
        }
        area += f64::from(level) * (t - last);
        level += delta;
        peak = peak.max(level);
        last = t;
    }
    Ok(json!({
        "peak": peak,
        "average": area/(end-start),
        "active_average": area/active,
        "mean_seconds": area/paired as f64,
        "unpaired": unpaired,
        "paired": paired
    }))
}

pub fn build(
    data: &Snapshot,
    route: &str,
    params: &HashMap<String, String>,
    now: f64,
) -> Result<Value> {
    ensure!(
        params.keys().all(|k| FILTERS.contains(&k.as_str())
            || matches!(
                k.as_str(),
                "period" | "from" | "to" | "limit" | "offset" | "prices" | "sort" | "order"
            )),
        "query"
    );
    let cfg = &data.config;
    let tz = cfg["timezone"].as_str().unwrap_or("UTC").parse::<Tz>()?;
    let period = param(params, "period", cfg["period"].as_str().unwrap_or("7d"));
    let prices = param(params, "prices", "reference");
    ensure!(matches!(prices, "current" | "reference"), "prices");
    if route == "codexbar" {
        ensure!(
            params
                .keys()
                .all(|k| matches!(k.as_str(), "period" | "prices"))
                && !matches!(period, "custom" | "cycle"),
            "card"
        );
    }
    let filters: HashMap<_, _> = params
        .iter()
        .filter(|(k, v)| FILTERS.contains(&k.as_str()) && !v.is_empty())
        .collect();
    let cat = pricing::catalog(cfg);
    let idx = pricing::Index::new(&cat);
    let cycles = list(cfg, "subscriptions")
        .iter()
        .filter(|s| s["active"] != false)
        .map(|s| pricing::Cycle::new(s, tz))
        .collect::<Result<Vec<_>>>()?;
    let rows = prepare(
        data,
        tz,
        (prices == "current").then_some(day(now, tz)?),
        &idx,
        &cycles,
    )?;
    let first = rows
        .iter()
        .map(|r| r.time.min(r.raw["start"].as_f64().unwrap_or(r.time)))
        .fold(now, f64::min);
    let window = Window::new(period, now, tz, first, params, cfg)?;
    let selected: Vec<_> = rows
        .iter()
        .filter(|r| filters.iter().all(|(k, v)| r.field(k) == v.as_str()))
        .collect();
    let inside: Vec<_> = selected
        .iter()
        .copied()
        .filter(|r| window.contains(r.time))
        .collect();
    let updated = data
        .sources
        .iter()
        .filter_map(|s| s["synced"].as_f64())
        .filter(|t| *t != 0.0)
        .reduce(f64::max);
    let mut summary = aggregate(&inside)?;
    let daily = calendar(
        &mut summary,
        &selected,
        &inside,
        &window,
        tz,
        updated.is_some() && matches!(route, "usage" | "overview" | "daily" | "codexbar"),
        route == "codexbar",
    )?;
    let quality = quality(data, &inside, &summary, updated, now);
    let mut result = json!({
        "schema": 1,
        "generated": iso(now)?,
        "updated": updated.map(iso).transpose()?,
        "profiles_found": data.sources.len(),
        "period": period,
        "prices": prices,
        "filters": filters,
        "timezone": cfg["timezone"].as_str().unwrap_or("UTC"),
        "days": window.days,
        "start": iso(window.start)?,
        "end": iso(window.end)?,
        "quality": quality
    });
    let total = summary["total"].as_i64().context("total")?;
    if updated.is_none() {
        for v in summary.as_object_mut().context("summary")?.values_mut() {
            *v = Value::Null;
        }
    }
    result["summary"] = summary;

    if matches!(
        route,
        "overview" | "codexbar" | "economics" | "subscriptions"
    ) {
        let bills = cycles
            .iter()
            .filter(|_| updated.is_some())
            .map(|c| c.bill(&rows, now))
            .collect::<Result<Vec<_>>>()?;
        if route == "subscriptions" {
            page(&mut result, bills, params)?;
            return Ok(result);
        }
        result["subscriptions"] = Value::Array(bills);
    }
    if route == "agents" {
        let allowed =
            (!filters.is_empty()).then(|| selected.iter().map(|r| r.field("sid")).collect());
        result["parallelism"] =
            parallelism(&data.events, allowed, window.start, now.min(window.end))?;
    }
    if let Some(key) = dimension(route) {
        page(&mut result, groups(&inside, key, total)?, params)?;
    } else {
        match route {
            "daily" => page(&mut result, daily, params)?,
            "pricing" => page(&mut result, cat, params)?,
            "overview" | "codexbar" => {
                if route == "codexbar" && updated.is_none() {
                    let mut v = pick(
                        &result,
                        &[
                            "schema",
                            "quality",
                            "updated",
                            "generated",
                            "period",
                            "timezone",
                        ],
                    );
                    v["unavailable"] = json!(true);
                    return Ok(v);
                }
                let models = groups(&inside, "model", total)?;
                let providers = groups(&inside, "provider", total)?;
                if route == "codexbar" {
                    card(&mut result, &daily, models, providers);
                } else {
                    result["models"] = Value::Array(models);
                    result["providers"] = Value::Array(providers);
                    result["daily"] = Value::Array(daily);
                    overview(&mut result, &rows, &selected, &window, tz, now)?;
                }
            }
            "usage" => result["daily"] = Value::Array(daily),
            "diagnostics" | "audit" => {
                result["sources"] = json!(data.sources);
                result["audit"] = json!(&data.audit[..data.audit.len().min(80)]);
            }
            "settings" => {
                let mut settings = cfg.clone();
                settings
                    .as_object_mut()
                    .context("settings")?
                    .remove("catalog");
                result["settings"] = settings;
            }
            "summary" | "economics" => {}
            _ => bail!("route"),
        }
    }
    Ok(result)
}
