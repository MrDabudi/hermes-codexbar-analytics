//! Чтение согласованного снимка Hermes. Поля SELECT заданы только здесь.
use anyhow::{Result, anyhow, ensure};
use rusqlite::{Connection, OpenFlags, Row, types::ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};
use url::Url;

pub(super) fn digest(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))[..24].to_owned()
}

const COUNTS: [&str; 6] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "api_call_count",
];
const BILLING: [&str; 7] = [
    "model",
    "billing_provider",
    "billing_mode",
    "billing_base_url",
    "cost_status",
    "estimated_cost_usd",
    "actual_cost_usd",
];
const META: [&str; 10] = [
    "id",
    "source",
    "started_at",
    "ended_at",
    "parent_session_id",
    "end_reason",
    "tool_call_count",
    "project_id",
    "cwd",
    "git_repo_root",
];
const DETAIL: [&str; 4] = ["session_id", "task", "first_seen", "last_seen"];

pub(super) struct Batch {
    pub version: i64,
    pub revision: Option<i64>,
    pub touched: Option<HashSet<String>>,
    pub sessions: HashMap<String, (Value, Vec<Value>)>,
}

fn columns(db: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?)")?;
    Ok(stmt
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn fields(names: &[&str], cols: &HashSet<String>) -> String {
    names
        .iter()
        .chain(&BILLING)
        .chain(&COUNTS)
        .map(|name| {
            if cols.contains(*name) {
                name.to_string()
            } else {
                format!("NULL AS {name}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}
fn projection(row: &Row<'_>) -> Result<Value> {
    let mut record = json!({});
    for (i, key) in row.as_ref().column_names().iter().enumerate() {
        record[*key] = match row.get_ref(i)? {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(n) => n.into(),
            ValueRef::Real(n) if n.is_finite() => n.into(),
            ValueRef::Text(s) => std::str::from_utf8(s)?.into(),
            _ => anyhow::bail!("invalid field"),
        };
    }
    Ok(record)
}
fn identifier(v: &Value) -> Result<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        _ => anyhow::bail!("invalid identifier"),
    }
}
// Имена моделей могут содержать namespace/model. Абсолютные пути и URL не являются метками.
pub(super) fn label(s: &str) -> String {
    if s.starts_with(['/', '\\']) || s.starts_with("~/") || s.contains("://") || s.contains(":\\") {
        format!("? · {}", &digest(s)[..10])
    } else {
        s.to_owned()
    }
}
fn text(v: &Value, default: &str) -> String {
    label(v.as_str().filter(|s| !s.is_empty()).unwrap_or(default))
}
pub(super) fn timestamp(t: &Value) -> Result<f64> {
    t.as_f64()
        .filter(|v| (0.0..4102444800.0).contains(v))
        .ok_or_else(|| anyhow!("timestamp"))
}
fn counts(row: &Value) -> Result<[i64; 6]> {
    let mut result = [0; 6];
    for (index, k) in COUNTS.iter().enumerate() {
        let v = &row[*k];
        if !v.is_null() {
            result[index] = v
                .as_i64()
                .or_else(|| v.as_str()?.parse().ok())
                .ok_or_else(|| anyhow!("counter"))?;
            ensure!(result[index] >= 0, "negative counter");
        }
    }
    Ok(result)
}
fn sample(s: &Value, r: &Value) -> Result<Value> {
    let [uncached, output, read, write, reasoning, calls] = counts(r)?;
    let total = [uncached, output, read, write]
        .into_iter()
        .try_fold(0i64, i64::checked_add)
        .ok_or_else(|| anyhow!("counter overflow"))?;
    let provider = text(&r["billing_provider"], "?");
    let endpoint = digest(r["billing_base_url"].as_str().unwrap_or_default());
    let first = &r["first_seen"];
    let last = &r["last_seen"];
    if !first.is_null() {
        timestamp(first)?;
    }
    for key in ["actual_cost_usd", "estimated_cost_usd"] {
        let v = &r[key];
        if !v.is_null() {
            let value = super::decimal(v)?;
            ensure!(value >= rust_decimal::Decimal::ZERO, "cost");
        }
    }
    let seen = !last.is_null() && timestamp(last)? != 0.0;
    let exact = seen && first.as_f64() == last.as_f64() && calls == 1;
    let estimate = &r["estimated_cost_usd"];
    Ok(json!({
        "provider":provider,"route":format!("{provider}:{}",&endpoint[..10]),
        "mode":text(&r["billing_mode"],"?"),"model":text(&r["model"],"?"),"task":text(&r["task"],"main"),
        "origin":text(&r["origin"],"detail"),"time":if seen {last} else {&s["started_at"]},"first":first,
        "timing":if exact {"exact"}else{"estimated"},
        "actual":(r["cost_status"]=="actual").then_some(&r["actual_cost_usd"]),
        "estimate":(r["cost_status"]=="estimated" && estimate.as_f64()!=Some(0.0)).then_some(estimate),
        "uncached":uncached,"output":output,"read":read,"write":write,"reasoning":reasoning,"calls":calls,"total":total
    }))
}
fn samples(s: &Value, mut rows: Vec<Value>) -> Result<Vec<Value>> {
    let mut gap = counts(s)?;
    let mut main = Vec::new();
    for (index, r) in rows.iter().enumerate() {
        if matches!(r["task"].as_str(), None | Some("" | "main" | "voice_chat")) {
            main.push(index);
            for (remaining, n) in gap.iter_mut().zip(counts(r)?) {
                *remaining = remaining.saturating_sub(n);
            }
        }
    }
    if main.is_empty() {
        let mut aggregate = s.clone();
        aggregate["origin"] = "aggregate".into();
        rows.push(aggregate);
    } else {
        if gap.iter().any(|v| *v < 0) {
            for i in main {
                rows[i]["origin"] = "conflict".into();
            }
        }
        if gap.iter().any(|v| *v > 0) {
            let mut remainder = json!({"origin":"remainder"});
            for (field, v) in COUNTS.into_iter().zip(gap) {
                remainder[field] = v.max(0).into();
            }
            rows.push(remainder);
        }
    }
    rows.iter().map(|r| sample(s, r)).collect()
}
fn project(s: &Value, rules: &[Value]) -> (String, &'static str) {
    if let Ok(id) = identifier(&s["project_id"])
        && !id.is_empty()
        && s["project_id"] != 0
    {
        return (label(&id), "explicit");
    }
    for rule in rules {
        if let (Some(path), Some(name)) = (rule["path"].as_str(), rule["name"].as_str())
            && ["cwd", "git_repo_root"].iter().any(|k| {
                s[*k]
                    .as_str()
                    .is_some_and(|p| !p.is_empty() && Path::new(p).starts_with(path))
            })
        {
            return (label(name), "rule");
        }
    }
    for key in ["git_repo_root", "cwd"] {
        if let Some(path) = s[key].as_str().filter(|v| Path::new(v).is_absolute()) {
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("root");
            return (format!("{name} · {}", &digest(path)[..6]), key);
        }
    }
    ("?".into(), "unknown")
}

// При разрыве журнала или большой выборке нужны все ключи, в том числе для удаления.
fn journal(
    db: &Connection,
    since: Option<(f64, i64)>,
) -> Result<(Option<i64>, Option<Vec<String>>)> {
    let (lo, latest): (Option<i64>, Option<i64>) = db.query_row(
        "SELECT min(revision),max(revision) FROM sessions_change_journal",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if let (Some((time, rev)), Some(first), Some(last)) = (since, lo, latest)
        && first > 0
        && (first - 1..=last).contains(&rev)
    {
        let mut stmt=db.prepare("SELECT session_id FROM sessions_change_journal WHERE revision>? UNION SELECT session_id FROM session_model_usage WHERE last_seen>=? LIMIT 801")?;
        let mut rows = stmt.query(rusqlite::params![rev, time - 90.0])?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next()? {
            let ValueRef::Text(id) = row.get_ref(0)? else {
                return Ok((latest, None));
            };
            ids.push(std::str::from_utf8(id)?.to_owned());
        }
        if ids.len() <= 800 {
            return Ok((latest, Some(ids)));
        }
    }
    Ok((latest, None))
}

pub(super) fn collect(path: &Path, rules: &[Value], since: Option<(f64, i64)>) -> Result<Batch> {
    for delay in [0, 100, 300] {
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        let result = read(path, rules, since);
        let code = result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<rusqlite::Error>())
            .and_then(|e| e.sqlite_error_code());
        if delay == 300
            || !matches!(
                code,
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            )
        {
            return result;
        }
    }
    unreachable!()
}
fn read(path: &Path, rules: &[Value], since: Option<(f64, i64)>) -> Result<Batch> {
    let mut url = Url::from_file_path(path).map_err(|_| anyhow!("source"))?;
    url.set_query(Some("mode=ro"));
    let db = Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(350))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN;")?;
    let tables = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    let version = if tables.contains("schema_version") {
        db.query_row("SELECT version FROM schema_version", [], |r| {
            r.get::<_, i64>(0)
        })?
    } else {
        0
    };
    ensure!(version <= 35 && tables.contains("sessions"), "schema");
    let sc = columns(&db, "sessions")?;
    let dc = if tables.contains("session_model_usage") {
        columns(&db, "session_model_usage")?
    } else {
        HashSet::new()
    };
    ensure!(
        ["id", "started_at", "input_tokens", "output_tokens"]
            .iter()
            .all(|n| sc.contains(*n)),
        "schema"
    );
    ensure!(
        dc.is_empty()
            || ["session_id", "model", "input_tokens", "output_tokens"]
                .iter()
                .all(|n| dc.contains(*n)),
        "schema"
    );
    ensure!(
        version != 35 || COUNTS.iter().all(|n| dc.contains(*n)),
        "schema"
    );
    let (revision, keys) = if tables.contains("sessions_change_journal") {
        journal(&db, since.filter(|_| dc.contains("last_seen")))?
    } else {
        (None, None)
    };
    let args = keys.as_deref().unwrap_or_default();
    let filter = |field: &str| {
        if keys.is_some() {
            format!(" WHERE {field} IN ({})", vec!["?"; args.len()].join(","))
        } else {
            String::new()
        }
    };
    let mut details: HashMap<String, Vec<Value>> = HashMap::new();
    if !dc.is_empty() {
        let mut stmt = db.prepare(&format!(
            "SELECT {} FROM session_model_usage{}",
            fields(&DETAIL, &dc),
            filter("session_id")
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            let detail = projection(row)?;
            details
                .entry(identifier(&detail["session_id"])?)
                .or_default()
                .push(detail);
        }
    }
    // Не выносим model_config из SQLite, даже временно.
    let kind = if sc.contains("model_config") && sc.contains("parent_session_id") {
        "CASE WHEN json_valid(model_config) THEN CASE
         WHEN json_extract(model_config,'$._delegate_from')=parent_session_id THEN 1
         WHEN json_extract(model_config,'$._branched_from') IS NOT NULL OR json_extract(model_config,'$._reset_from') IS NOT NULL THEN 2
         ELSE 0 END ELSE 0 END"
    } else {
        "0"
    };
    let mut stmt = db.prepare(&format!(
        "SELECT {},{kind} AS kind FROM sessions{}",
        fields(&META, &sc),
        filter("id")
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    let mut sessions = HashMap::new();
    while let Some(row) = rows.next()? {
        let s = projection(row)?;
        timestamp(&s["started_at"])?;
        if !s["ended_at"].is_null() {
            timestamp(&s["ended_at"])?;
        }
        ensure!(
            s["tool_call_count"].is_null() || s["tool_call_count"].is_number(),
            "tools"
        );
        let id = identifier(&s["id"])?;
        let (project, via) = project(&s, rules);
        let parent = identifier(&s["parent_session_id"]).unwrap_or_default();
        let meta = json!({
            "source":text(&s["source"],"?"),"start":s["started_at"],"end":s["ended_at"],"reason":s["end_reason"].as_str().map(label),
            "parent":if parent.is_empty(){parent}else{digest(&parent)},"kind":s["kind"],"tools":s["tool_call_count"],
            "project":project,"via":via,"legacy":!COUNTS.iter().all(|n|sc.contains(*n))
        });
        let samples = samples(&s, details.remove(&id).unwrap_or_default())?;
        sessions.insert(digest(&id), (meta, samples));
    }
    let touched = keys.map(|ids| ids.into_iter().map(|id| digest(&id)).collect());
    Ok(Batch {
        version,
        revision,
        touched,
        sessions,
    })
}
