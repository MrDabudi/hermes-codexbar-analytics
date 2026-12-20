//! Локальная история версии 1: каждый источник обновляется одной транзакцией.
#[path = "collector.rs"]
mod collector;

use anyhow::Context;
use anyhow::{Result, ensure};
use collector::{Batch, digest};
use rusqlite::{Connection, OpenFlags, Row, types::ValueRef};
use rusqlite::{OptionalExtension, params};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::{collections::BTreeMap, os::unix::fs::MetadataExt};
use std::{
    fmt::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

const SCHEMA: &str = "
BEGIN;
CREATE TABLE sources(src TEXT PRIMARY KEY,profile TEXT,version INT,synced REAL,reconciled REAL,revision INT,error TEXT);
CREATE TABLE sessions(src TEXT,sid TEXT,meta TEXT,PRIMARY KEY(src,sid));
CREATE TABLE series(src TEXT,sid TEXT,series TEXT,snapshot TEXT,pieces TEXT,PRIMARY KEY(src,sid,series),
 FOREIGN KEY(src,sid) REFERENCES sessions ON DELETE CASCADE);
CREATE TABLE audit(at REAL,action TEXT,status TEXT,changes INTEGER);
PRAGMA user_version=1;
COMMIT;
";

#[derive(PartialEq)]
struct Stamp {
    dev: u64,
    inode: u64,
    modified: SystemTime,
    wal: Option<(SystemTime, u64)>,
}
impl Stamp {
    fn read(path: &Path) -> std::io::Result<Self> {
        let db = path.metadata()?;
        let mut wal_path = path.as_os_str().to_os_string();
        wal_path.push("-wal");
        let wal = match fs::metadata(wal_path) {
            Ok(m) => Some((m.modified()?, m.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            dev: db.dev(),
            inode: db.ino(),
            modified: db.modified()?,
            wal,
        })
    }
}
fn discover(roots: &[PathBuf]) -> BTreeMap<String, (String, PathBuf)> {
    let mut seen = HashSet::new();
    let mut found = BTreeMap::new();
    for root in roots {
        let root = if let Ok(relative) = root.strip_prefix("~") {
            let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
                continue;
            };
            if !home.is_absolute() {
                continue;
            }
            home.join(relative)
        } else {
            root.clone()
        };
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        // Explicit roots may be aliases. Automatic discovery must stay inside each root.
        let within = |path: PathBuf| path.canonicalize().ok().filter(|p| p.starts_with(&root));
        let mut profiles: Vec<_> = within(root.join("profiles"))
            .and_then(|path| fs::read_dir(path).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        profiles.sort();
        for dir in std::iter::once(&root).chain(&profiles) {
            let Some(profile_dir) = within(dir.clone()) else {
                continue;
            };
            let Some(path) = within(profile_dir.join("state.db")) else {
                continue;
            };
            let Ok(stat) = path.metadata() else { continue };
            if !stat.is_file() || !seen.insert((stat.dev(), stat.ino())) {
                continue;
            }
            let src = digest(&path.to_string_lossy());
            let name = if dir == &root {
                "default"
            } else {
                dir.file_name().and_then(|n| n.to_str()).unwrap_or("?")
            };
            let profile = format!("{name} · {}", &src[..6]);
            found.insert(src, (profile, path));
        }
    }
    found
}
fn error_code(e: &anyhow::Error) -> &'static str {
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
        return match io.kind() {
            std::io::ErrorKind::NotFound => "FileNotFoundError",
            std::io::ErrorKind::PermissionDenied => "PermissionError",
            _ => "OSError",
        };
    }
    match e
        .downcast_ref::<rusqlite::Error>()
        .and_then(|e| e.sqlite_error_code())
    {
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt) => {
            "DatabaseError"
        }
        Some(_) => "OperationalError",
        None => "ValueError",
    }
}

pub struct Store {
    db: Connection,
    stamps: HashMap<String, Stamp>,
    roots: Vec<PathBuf>,
    rules: Vec<Value>,
}

// v1 хеширует json.dumps(..., ensure_ascii=True) с пробелами и UTF-16 surrogate pairs.
fn series_id(snapshot: &Value) -> Result<String> {
    let mut encoded = String::from("[");
    for key in ["model", "route", "mode", "task"] {
        if encoded.len() > 1 {
            encoded.push_str(", ");
        }
        for unit in serde_json::to_string(&snapshot[key])?.encode_utf16() {
            if unit >= 127 {
                write!(encoded, "\\u{unit:04x}")?;
            } else {
                encoded.push(unit as u8 as char);
            }
        }
    }
    encoded.push(']');
    Ok(digest(&encoded))
}
const VECTOR: [&str; 9] = [
    "uncached",
    "output",
    "read",
    "write",
    "reasoning",
    "calls",
    "total",
    "actual",
    "estimate",
];
// Нормализованные имена из разных строк могут совпадать. Складываем снимок до вычисления дельты.
fn folded(rows: Vec<Value>) -> Result<BTreeMap<String, Value>> {
    let mut by_key = BTreeMap::new();
    for row in rows {
        let series = series_id(&row)?;
        let std::collections::btree_map::Entry::Occupied(mut entry) = by_key.entry(series.clone())
        else {
            by_key.insert(series, row);
            continue;
        };
        let acc: &mut Value = entry.get_mut();
        for key in VECTOR {
            if matches!(key, "actual" | "estimate") {
                // Известные части разных видов стоимости сохраняются независимо. Ноль не подставляем.
                acc[key] = if acc[key].is_null() {
                    row[key].clone()
                } else if row[key].is_null() {
                    acc[key].clone()
                } else {
                    cost_string(
                        decimal(&acc[key])?
                            .checked_add(decimal(&row[key])?)
                            .context("cost sum")?,
                    )
                    .into()
                };
            } else {
                acc[key] = acc[key]
                    .as_i64()
                    .context("counter")?
                    .checked_add(row[key].as_i64().context("counter")?)
                    .context("counter sum")?
                    .into();
            }
        }
        if row["first"].as_f64() < acc["first"].as_f64() {
            acc["first"] = row["first"].clone();
        }
        if row["time"].as_f64() > acc["time"].as_f64() {
            acc["time"] = row["time"].clone();
        }
        acc["timing"] = json!("estimated");
        if row["origin"] == "conflict" {
            acc["origin"] = json!("conflict");
        }
    }
    Ok(by_key)
}
fn initial(snapshot: &Value) -> Value {
    let mut piece = json!({"time":snapshot["time"],"timing":snapshot["timing"]});
    for key in VECTOR {
        piece[key] = snapshot[key].clone();
    }
    json!([piece])
}
fn decimal(v: &Value) -> Result<Decimal> {
    let raw = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    Ok(Decimal::from_str_exact(&raw).or_else(|_| Decimal::from_scientific(&raw))?)
}

// serde_json с arbitrary_precision сравнивает запись числа, а v1 — его значение (1e-07 == 1e-7).
fn equivalent(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Value::Number(_), Value::Number(_)) => {
            matches!((decimal(a),decimal(b)),(Ok(x),Ok(y)) if x==y)
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| equivalent(v, w)))
        }
        _ => false,
    }
}

// Для малых дельт Python Decimal сохраняет масштаб в экспоненциальной записи.
fn cost_string(d: Decimal) -> String {
    let mut digits = d.mantissa().to_string();
    let exponent = digits.len() as i32 - 1 - d.scale() as i32;
    if exponent >= -6 {
        return d.to_string();
    }
    if digits.len() > 1 {
        digits.insert(1, '.');
    }
    format!("{digits}E{exponent}")
}

// Смена доступности цены, сброс или перенос начала серии требуют замены, не отрицательной дельты.
fn delta(old: &Value, new: &Value) -> Result<Option<Value>> {
    if !equivalent(&old["first"], &new["first"]) || new["time"].as_f64() < old["time"].as_f64() {
        return Ok(None);
    }
    let mut part = json!({});
    let mut changed = false;
    for k in VECTOR {
        let (a, b) = (&old[k], &new[k]);
        if a.is_null() != b.is_null() {
            return Ok(None);
        }
        if a.is_null() {
            part[k] = Value::Null;
            continue;
        }
        if matches!(k, "actual" | "estimate") {
            let d = decimal(b)?
                .checked_sub(decimal(a)?)
                .context("cost overflow")?;
            if d < Decimal::ZERO {
                return Ok(None);
            }
            changed |= !d.is_zero();
            part[k] = cost_string(d).into();
        } else {
            let d = b
                .as_i64()
                .context("counter")?
                .checked_sub(a.as_i64().context("counter")?)
                .context("counter overflow")?;
            if d < 0 {
                return Ok(None);
            }
            changed |= d != 0;
            part[k] = d.into();
        }
    }
    if !changed {
        return Ok(Some(Value::Null));
    }
    part["timing"] = "observed".into();
    part["time"] = if matches!(new["origin"].as_str(), Some("aggregate" | "remainder"))
        || new["first"].as_f64().unwrap_or_default() == 0.0
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_secs_f64()
            .into()
    } else {
        new["time"].clone()
    };
    Ok(Some(part))
}
fn update(before: Option<(Value, String)>, snapshot: &Value) -> Result<Option<Value>> {
    let Some((old, pieces)) = before else {
        return Ok(Some(initial(snapshot)));
    };
    let unchanged = equivalent(&old, snapshot);
    let change = if unchanged {
        None
    } else {
        delta(&old, snapshot)?
    };
    // Проверяем и неизменённый снимок, но собираем массив только для дополнения.
    let mut checked = Vec::new();
    observations(&pieces, old.as_object().context("snapshot")?, |entry| {
        if change.is_some() {
            checked.push(Value::Object(entry));
        }
    })?;
    if unchanged {
        return Ok(None);
    }
    if let Some(part) = change {
        if !part.is_null() {
            checked.push(part);
        }
        Ok(Some(Value::Array(checked)))
    } else {
        let mut pieces = initial(snapshot);
        pieces[0]["timing"] = "corrected".into();
        Ok(Some(pieces))
    }
}
// Metadata and snapshots have fixed fields. Only the array of observations grows over time.
const RECORD_LIMIT: usize = 64 * 1024;
const LABELS: [&str; 6] = ["provider", "route", "mode", "model", "task", "origin"];
type Object = serde_json::Map<String, Value>;

fn encode_record(record: &Value) -> Result<String> {
    let raw = record.to_string();
    ensure!(raw.len() <= RECORD_LIMIT, "history record size");
    Ok(raw)
}

fn history_record(raw: &str, metadata: bool) -> Result<Object> {
    ensure!(raw.len() <= RECORD_LIMIT, "history record size");
    let fields: Object = serde_json::from_str(raw)?;
    for (key, value) in &fields {
        let valid = if metadata {
            match key.as_str() {
                "source" | "project" | "via" => value.is_string(),
                "parent" | "reason" => value.is_null() || value.is_string(),
                "start" | "kind" => value.is_number(),
                "end" | "tools" => value.is_null() || value.is_number(),
                "legacy" => value.is_boolean(),
                _ => false,
            }
        } else {
            match key.as_str() {
                label if LABELS.contains(&label) => value.as_str().is_some_and(|s| !s.is_empty()),
                "first" => value.is_null() || collector::timestamp(value).is_ok(),
                _ => measurement(key, value),
            }
        };
        ensure!(valid, "invalid history field");
    }
    if !metadata {
        // Отсутствующее поле не равно явному null: иначе delta сочтёт повторный импорт сбросом.
        ensure!(
            LABELS
                .into_iter()
                .chain(["first", "time", "timing"])
                .chain(VECTOR)
                .all(|key| fields.contains_key(key)),
            "incomplete history snapshot"
        );
    }
    Ok(fields)
}

fn route_suffix(snapshot: &Value) -> Result<&str> {
    let (provider, suffix) = snapshot["route"]
        .as_str()
        .and_then(|route| route.rsplit_once(':'))
        .context("invalid history route")?;
    ensure!(
        snapshot["provider"] == provider
            && suffix.len() == 10
            && suffix
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "invalid history route"
    );
    Ok(suffix)
}

fn saved_snapshot(raw: &str, key: &str) -> Result<Value> {
    let snapshot = Value::Object(history_record(raw, false)?);
    route_suffix(&snapshot)?;
    // Сверяем старый ключ до обезличивания: пересчёт не должен скрыть подмену маршрута.
    ensure!(series_id(&snapshot)? == key, "inconsistent history key");
    Ok(snapshot)
}

// Для отчёта и переноса время обязательно. При синхронизации старые метаданные
// только сравниваются: доступный источник может восстановить пропущенный start.
fn session_meta(raw: &str) -> Result<Object> {
    let fields = history_record(raw, true)?;
    collector::timestamp(fields.get("start").context("missing session start")?)?;
    Ok(fields)
}

fn measurement(key: &str, value: &Value) -> bool {
    match key {
        "time" => collector::timestamp(value).is_ok(),
        "timing" => value.is_string(),
        "actual" | "estimate" => {
            value.is_null()
                || ((value.is_number() || value.is_string())
                    && decimal(value).is_ok_and(|n| n >= Decimal::ZERO))
        }
        _ => VECTOR.contains(&key) && value.as_i64().is_some_and(|n| n >= 0),
    }
}

// Сумма известных значений: ни одной цены — None, известная нулевая цена — Some(0).
type Totals = [Option<Decimal>; VECTOR.len()];

fn accumulate(sums: &mut Totals, fields: &Object) -> Result<()> {
    let mut tokens = 0i64;
    for (sum, key) in sums.iter_mut().zip(VECTOR) {
        let value = &fields[key];
        if value.is_null() {
            continue;
        }
        let n = if matches!(key, "actual" | "estimate") {
            decimal(value)?
        } else {
            let count = value.as_i64().context("counter")?;
            if matches!(key, "uncached" | "output" | "read" | "write") {
                tokens = tokens.checked_add(count).context("counter overflow")?;
            }
            Decimal::from(count)
        };
        *sum = Some(
            sum.unwrap_or_default()
                .checked_add(n)
                .context("history sum")?,
        );
    }
    ensure!(fields["total"] == tokens, "invalid history total");
    Ok(())
}

// Decode one observation at a time, retaining the original JSON numbers and decimal strings.
struct Observations<F>(F);
impl<'de, F: FnMut(Object)> serde::de::Visitor<'de> for Observations<F> {
    type Value = Totals;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("history observations")
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(mut self, mut seq: A) -> Result<Totals, A::Error> {
        let mut sums = Totals::default();
        while let Some(part) = seq.next_element::<Object>()? {
            if part.len() != VECTOR.len() + 2 || !part.iter().all(|(k, v)| measurement(k, v)) {
                return Err(serde::de::Error::custom("invalid history observation"));
            }
            accumulate(&mut sums, &part).map_err(serde::de::Error::custom)?;
            (self.0)(part);
        }
        Ok(sums)
    }
}

fn observations(raw: &str, snapshot: &Object, visit: impl FnMut(Object)) -> Result<()> {
    let mut expected = Totals::default();
    accumulate(&mut expected, snapshot)?;
    let mut input = serde_json::Deserializer::from_str(raw);
    let sums = serde::Deserializer::deserialize_seq(&mut input, Observations(visit))?;
    input.end()?;
    ensure!(sums == expected, "history measurements disagree");
    Ok(())
}

pub(crate) const SOURCES: &str =
    "SELECT src,profile,version,synced,reconciled,revision,error FROM sources";
pub(crate) const AUDIT: &str = "SELECT at,action,status,changes FROM audit";

fn source_row(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "src":r.get::<_,String>(0)?,"profile":r.get::<_,String>(1)?,"version":r.get::<_,Option<i64>>(2)?,
        "synced":r.get::<_,Option<f64>>(3)?,"reconciled":r.get::<_,Option<f64>>(4)?,
        "revision":r.get::<_,Option<i64>>(5)?,"error":r.get::<_,Option<String>>(6)?
    }))
}

fn audit_row(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "at": r.get::<_,f64>(0)?, "action": r.get::<_,String>(1)?,
        "status": r.get::<_,String>(2)?, "changes": r.get::<_,i64>(3)?
    }))
}

impl Store {
    pub fn open(state: &Path) -> Result<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state)?;
        let path = state.join("history.sqlite");
        let new = match fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e.into()),
        };
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
        if new {
            db.execute_batch(SCHEMA)?;
        }
        ensure!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1,
            "history version"
        );
        Ok(Self {
            db,
            stamps: HashMap::new(),
            roots: Vec::new(),
            rules: Vec::new(),
        })
    }

    pub fn record(&self, action: &str, status: &str) -> Result<()> {
        let at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
        self.db.execute(
            "INSERT INTO audit VALUES(?,?,?,0)",
            params![at, action, status],
        )?;
        Ok(())
    }
    pub fn audit(&self) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare(&format!("{AUDIT} ORDER BY at DESC LIMIT 80"))?;
        let rows = stmt.query_map([], audit_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn sources(&self) -> Result<Vec<Value>> {
        let mut stmt = self.db.prepare(SOURCES)?;
        let rows = stmt.query_map([], source_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn events(&self) -> Result<Vec<Value>> {
        use std::io::{BufRead, BufReader, Read};
        let name = "hermes-analytics-events";
        let folder = format!("agent-plugin-{name}-{}", &digest(name)[..8]);
        let mut events = Vec::new();
        for (src, (_, db)) in discover(&self.roots) {
            let data = db.with_file_name("plugin-data");
            let dir = data.join(&folder);
            let path = dir.join("events.jsonl");
            if data.is_symlink() || dir.is_symlink() || path.is_symlink() || !path.is_file() {
                continue;
            }
            let Ok(file) = fs::File::open(path) else {
                continue;
            };
            let mut reader = BufReader::new(file);
            let mut line = Vec::with_capacity(257);
            loop {
                line.clear();
                // Длинная строка не должна поглотить память или создать событие из хвоста.
                match reader.by_ref().take(257).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(257) => {
                        if !line.ends_with(b"\n") && reader.skip_until(b'\n').is_err() {
                            break;
                        }
                        continue;
                    }
                    _ => {}
                }
                let Ok((sid, key, kind, time)) =
                    serde_json::from_slice::<(String, String, String, Value)>(&line)
                else {
                    continue;
                };
                let valid = |id: &str| {
                    !id.is_empty()
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                };
                if valid(&sid)
                    && valid(&key)
                    && matches!(kind.as_str(), "start" | "stop")
                    && time.as_f64().is_some_and(|t| t > 0.0 && t < 1e11)
                {
                    events.push(json!({"sid":format!("{src}:{sid}"),"key":format!("{src}:{key}"),"kind":kind,"time":time}));
                }
            }
        }
        Ok(events)
    }
    pub fn rows(&self) -> Result<Vec<Value>> {
        let mut result = Vec::new();
        Self::visit_rows(&self.db, |base, part| {
            let mut out = base.clone();
            out.extend(part);
            result.push(Value::Object(out));
        })?;
        Ok(result)
    }
    fn visit_rows(db: &Connection, mut visit: impl FnMut(&Object, Object)) -> Result<()> {
        let mut stmt = db.prepare(
            "SELECT src,sid,profile,meta,series,snapshot,pieces FROM series
             JOIN sessions USING(src,sid) JOIN sources USING(src)",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let src: String = row.get(0)?;
            let sid: String = row.get(1)?;
            let meta = session_meta(row.get_ref(3)?.as_str()?)?;
            let key: String = row.get(4)?;
            let mut snapshot = saved_snapshot(row.get_ref(5)?.as_str()?, &key)?;
            let base = snapshot.as_object_mut().context("snapshot")?;
            base.extend(meta);
            // Отсутствие признака полноты в прежней версии не подтверждает точность.
            // Эти значения действуют только в отчёте, пока доступный профиль не обновит meta.
            base.entry("legacy").or_insert(Value::Bool(true));
            let blank = |s: &str| s.trim().is_empty();
            for key in ["source", "project"] {
                if base.get(key).and_then(Value::as_str).is_none_or(blank) {
                    base.insert(key.into(), "?".into());
                }
            }
            if base["project"] == "?" || base.get("via").and_then(Value::as_str).is_none_or(blank) {
                base.insert("via".into(), "unknown".into());
            }
            base.insert("profile".into(), row.get::<_, String>(2)?.into());
            base.insert("sid".into(), format!("{src}:{sid}").into());
            base.insert("series".into(), key.into());
            if let Some(parent) = base
                .get("parent")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                base.insert("parent".into(), format!("{src}:{parent}").into());
            }
            observations(row.get_ref(6)?.as_str()?, base, |part| visit(base, part))?;
        }
        Ok(())
    }
    pub fn sync(&mut self, roots: &[PathBuf], projects: &[Value], full: bool) -> Result<()> {
        self.roots = roots.to_vec();
        if projects != self.rules {
            self.stamps.clear();
            self.rules = projects.to_vec();
        }
        let mut previous = BTreeMap::new();
        for item in self.sources()? {
            previous.insert(item["src"].as_str().context("source")?.to_owned(), item);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
        for (src, (profile, path)) in discover(roots) {
            let prev = previous.remove(&src).unwrap_or_default();
            match self.sync_source(&src, &profile, &path, &prev, now, full) {
                Ok(stamp) => {
                    self.stamps.insert(src, stamp);
                }
                Err(e) => self.mark_error(&src, &profile, &prev, now, error_code(&e))?,
            }
        }
        for (src, prev) in previous {
            self.mark_error(
                &src,
                prev["profile"].as_str().context("profile")?,
                &prev,
                now,
                "FileNotFoundError",
            )?;
        }
        Ok(())
    }
    fn mark_error(
        &mut self,
        src: &str,
        profile: &str,
        prev: &Value,
        now: f64,
        code: &str,
    ) -> Result<()> {
        self.stamps.remove(src);
        if prev["error"] == code {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO sources(src,profile,error) VALUES(?,?,?) ON CONFLICT(src) DO UPDATE SET error=excluded.error",params![src,profile,code])?;
        tx.execute("INSERT INTO audit VALUES(?,'sync',?,0)", params![now, code])?;
        tx.commit()?;
        Ok(())
    }
    fn sync_source(
        &mut self,
        src: &str,
        profile: &str,
        path: &Path,
        prev: &Value,
        now: f64,
        full: bool,
    ) -> Result<Stamp> {
        let stamp = Stamp::read(path)?;
        let cached = self.stamps.get(src);
        let deep = full
            || !prev["error"].is_null()
            || prev["reconciled"]
                .as_f64()
                .is_none_or(|t| t <= 0.0 || now - t >= 1800.0)
            || cached.is_none_or(|c| c.dev != stamp.dev || c.inode != stamp.inode);
        if !deep && cached == Some(&stamp) {
            self.db
                .execute("UPDATE sources SET synced=? WHERE src=?", params![now, src])?;
            return Ok(stamp);
        }
        let since = prev["synced"]
            .as_f64()
            .zip(prev["revision"].as_i64())
            .filter(|_| !deep);
        let batch = collector::collect(path, &self.rules, since)?;
        self.apply(src, profile, batch, now, prev)?;
        Ok(stamp)
    }
    fn apply(
        &mut self,
        src: &str,
        profile: &str,
        batch: Batch,
        now: f64,
        prev: &Value,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let start = tx.total_changes();
        let partial = batch.touched.is_some();
        let known = match batch.touched {
            Some(keys) => keys,
            None => tx
                .prepare("SELECT sid FROM sessions WHERE src=?")?
                .query_map([src], |r| r.get(0))?
                .collect::<rusqlite::Result<HashSet<String>>>()?,
        };
        for sid in known {
            if !batch.sessions.contains_key(&sid) {
                tx.execute(
                    "DELETE FROM sessions WHERE src=? AND sid=?",
                    params![src, sid],
                )?;
            }
        }
        for (sid, (meta, rows)) in batch.sessions {
            let current: Option<String> = tx
                .prepare_cached("SELECT meta FROM sessions WHERE src=? AND sid=?")?
                .query_row(params![src, sid], |r| r.get(0))
                .optional()?;
            if current
                .as_deref()
                .map(|raw| history_record(raw, true).map(Value::Object))
                .transpose()?
                .is_none_or(|v| !equivalent(&v, &meta))
            {
                let raw = encode_record(&meta)?;
                tx.prepare_cached("INSERT INTO sessions VALUES(?,?,?) ON CONFLICT(src,sid) DO UPDATE SET meta=excluded.meta")?.execute(params![src,sid,raw])?;
            }
            let mut stmt = tx.prepare_cached(
                "SELECT series,snapshot,pieces FROM series WHERE src=? AND sid=?",
            )?;
            let mut saved = stmt.query(params![src, sid])?;
            let mut existing = HashMap::new();
            while let Some(row) = saved.next()? {
                let key: String = row.get(0)?;
                let old = saved_snapshot(row.get_ref(1)?.as_str()?, &key)?;
                existing.insert(key, (old, row.get(2)?));
            }
            for (series, snapshot) in folded(rows)? {
                if let Some(pieces) = update(existing.remove(&series), &snapshot)? {
                    let raw = encode_record(&snapshot)?;
                    tx.prepare_cached("INSERT OR REPLACE INTO series VALUES(?,?,?,?,?)")?
                        .execute(params![src, sid, series, raw, pieces.to_string()])?;
                }
            }
            for series in existing.keys() {
                tx.prepare_cached("DELETE FROM series WHERE src=? AND sid=? AND series=?")?
                    .execute(params![src, sid, series])?;
            }
        }
        let changes = tx.total_changes() - start;
        let reconciled = if partial {
            prev["reconciled"].as_f64().context("reconciled")?
        } else {
            now
        };
        tx.execute(
            "INSERT OR REPLACE INTO sources VALUES(?,?,?,?,?,?,NULL)",
            params![src, profile, batch.version, now, reconciled, batch.revision],
        )?;
        if changes > 0 || !prev["error"].is_null() {
            let action = if partial { "sync" } else { "reconcile" };
            tx.execute(
                "INSERT INTO audit VALUES(?,?,'ok',?)",
                params![now, action, changes],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

// При запуске читаются все источники и последние 80 событий. При переносе проверяем весь журнал.
fn check_startup(db: &Connection) -> Result<()> {
    let mut stmt = db.prepare(SOURCES)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let source = source_row(row).context("invalid history source")?;
        for key in ["synced", "reconciled"] {
            // В JSON бесконечность тоже становится null. Отсутствие проверяем у SQLite.
            if !matches!(row.get_ref(key)?, ValueRef::Null) {
                collector::timestamp(&source[key]).context("invalid history source")?;
            }
        }
    }
    for entry in db.prepare(AUDIT)?.query_map([], audit_row)? {
        let entry = entry.context("invalid history audit")?;
        collector::timestamp(&entry["at"]).context("invalid history audit")?;
    }
    // INNER JOIN в отчёте скрывает потерянные связи. Источник без сессий допустим.
    let incomplete = db
        .prepare(
            "SELECT 1 FROM sessions s LEFT JOIN sources p USING(src)
             WHERE p.synced IS NULL OR p.synced <= 0
                OR NOT EXISTS (SELECT 1 FROM series r WHERE r.src=s.src AND r.sid=s.sid)
             UNION ALL
             SELECT 1 FROM series LEFT JOIN sessions s USING(src,sid) WHERE s.sid IS NULL",
        )?
        .exists([])?;
    ensure!(!incomplete, "incomplete history links");
    Ok(())
}

/// Нормализация применяется к копии, до открытия её сервером. Временные куски не пересчитываются.
pub(crate) fn normalize_copy(db: &mut Connection) -> Result<()> {
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;")?;
    let tx = db.transaction()?;
    let rows = tx
        .prepare("SELECT rowid,series,snapshot FROM series")?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (rowid, old, raw) in rows {
        let mut s = saved_snapshot(&raw, &old)?;
        let provider = collector::label(s["provider"].as_str().context("provider")?);
        s["route"] = format!("{provider}:{}", route_suffix(&s)?).into();
        s["provider"] = provider.into();
        for key in ["model", "mode", "task"] {
            s[key] = collector::label(s[key].as_str().context("history label")?).into();
        }
        tx.execute(
            "UPDATE series SET snapshot=?,series=? WHERE rowid=?",
            params![encode_record(&s)?, series_id(&s)?, rowid],
        )?;
    }
    let sessions = tx
        .prepare("SELECT rowid,meta FROM sessions")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, raw) in sessions {
        let mut meta = Value::Object(session_meta(&raw)?);
        for key in ["source", "project", "reason"] {
            if let Some(value) = meta[key].as_str() {
                meta[key] = json!(collector::label(value));
            }
        }
        tx.execute(
            "UPDATE sessions SET meta=? WHERE rowid=?",
            params![encode_record(&meta)?, id],
        )?;
    }
    // Проверяем конечную копию теми же читателями, не собирая весь отчёт в памяти.
    check_startup(&tx)?;
    Store::visit_rows(&tx, |_, _| {})?;
    tx.commit()?;
    db.execute_batch("VACUUM;")?;
    Ok(())
}
