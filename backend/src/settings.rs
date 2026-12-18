//! Только данные пользователя. Файл адресов источников не редактируется через HTTP.
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub fn defaults() -> Value {
    let tz = fs::canonicalize("/etc/localtime")
        .ok()
        .and_then(|p| {
            p.to_string_lossy()
                .split_once("zoneinfo/")
                .map(|(_, z)| z.to_string())
        })
        .filter(|z| z.parse::<chrono_tz::Tz>().is_ok())
        .unwrap_or_else(|| "UTC".into());
    json!({"timezone":tz,"interval":45,"catalog_days":0,"language":"ru","period":"7d","roots":[],"subscriptions":[],"projects":[],"prices":[]})
}
fn string(v: &Value) -> Result<&str> {
    let s = v.as_str().context("string")?;
    ensure!(
        s.len() <= 1024 && !s.chars().any(char::is_control),
        "string"
    );
    Ok(s)
}
fn date(v: &Value) -> Result<NaiveDate> {
    let s = string(v)?;
    let d = s.parse::<NaiveDate>()?;
    ensure!(s == d.to_string() && s.len() == 10, "day");
    Ok(d)
}
fn amount(v: &Value) -> Result<()> {
    let s = string(v)?;
    let (n, d) = s.split_once('.').unwrap_or((s, "0"));
    ensure!(
        (1..=10).contains(&n.len())
            && (1..=12).contains(&d.len())
            && n.bytes().chain(d.bytes()).all(|b| b.is_ascii_digit()),
        "amount"
    );
    Ok(())
}
fn fields(v: &Value, required: &str, optional: &str) -> Result<()> {
    for name in required.split_whitespace() {
        ensure!(!string(&v[name])?.trim().is_empty(), "required");
    }
    for (name, item) in v.as_object().context("object")? {
        ensure!(
            required
                .split_whitespace()
                .chain(optional.split_whitespace())
                .any(|x| x == name),
            "field"
        );
        match name.as_str() {
            "active" | "outside" => ensure!(item.is_boolean(), "boolean"),
            "rates" | "high" => {
                let rates = item.as_array().context("rates")?;
                ensure!(rates.len() == 4, "rates");
                for rate in rates.iter().filter(|r| !r.is_null()) {
                    amount(rate)?;
                }
            }
            "aliases" => {
                let aliases = item.as_array().context("aliases")?;
                ensure!(aliases.len() <= 64, "aliases");
                for a in aliases {
                    ensure!(!string(a)?.trim().is_empty(), "alias");
                }
            }
            "threshold" => ensure!(item.as_i64().is_some_and(|n| n > 0), "threshold"),
            _ => {
                string(item)?;
            }
        }
    }
    Ok(())
}
pub fn validate(v: &Value) -> Result<()> {
    ensure!(
        v.as_object()
            .context("settings")?
            .keys()
            .eq(defaults().as_object().unwrap().keys()),
        "settings keys"
    );
    string(&v["timezone"])?.parse::<chrono_tz::Tz>()?;
    ensure!(
        matches!(string(&v["language"])?, "ru" | "en")
            && matches!(
                string(&v["period"])?,
                "today" | "yesterday" | "24h" | "7d" | "30d" | "90d" | "month" | "previous" | "all"
            ),
        "period"
    );
    ensure!(
        v["catalog_days"].as_u64().is_some_and(|n| n <= 365)
            && v["interval"]
                .as_u64()
                .is_some_and(|n| (30..=3600).contains(&n)),
        "frequency"
    );
    let mut seen = HashSet::new();
    for key in ["roots", "projects", "subscriptions", "prices"] {
        let items = v[key].as_array().context("items")?;
        ensure!(items.len() <= 500, "limit");
        for r in items {
            match key {
                "roots" => {
                    let name = string(r)?;
                    ensure!(
                        Path::new(name).is_absolute() || name.starts_with("~/"),
                        "root"
                    );
                }
                "projects" => {
                    fields(r, "path name", "")?;
                    ensure!(Path::new(string(&r["path"])?).is_absolute(), "project");
                }
                "subscriptions" => {
                    fields(
                        r,
                        "name provider mode start next fee",
                        "extra currency account plan active outside profile model route period",
                    )?;
                    ensure!(
                        r["name"] != "?"
                            && seen.insert(string(&r["name"])?)
                            && date(&r["start"])? < date(&r["next"])?,
                        "cycle"
                    );
                    amount(&r["fee"])?;
                    if let Some(extra) = r.get("extra") {
                        amount(extra)?;
                    }
                    let c = r["currency"].as_str().unwrap_or("USD");
                    ensure!(
                        c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()),
                        "currency"
                    );
                }
                _ => {
                    fields(
                        r,
                        "model provider start",
                        "rates aliases currency source retrieved version route until high threshold",
                    )?;
                    let start = date(&r["start"])?;
                    if let Some(end) = r.get("until") {
                        ensure!(date(end)? > start, "until");
                    }
                    ensure!(
                        r["rates"].is_array()
                            && r["currency"].as_str().unwrap_or("USD") == "USD"
                            && r.get("high").is_some() == r.get("threshold").is_some(),
                        "price"
                    );
                }
            }
        }
    }
    Ok(())
}
pub fn check(path: &Path, dir: bool) -> Result<()> {
    check_private(&path.symlink_metadata()?, dir)
}
fn check_private(m: &fs::Metadata, dir: bool) -> Result<()> {
    ensure!(
        m.uid() == rustix::process::geteuid().as_raw()
            && m.mode() & 0o077 == 0
            && if dir {
                m.is_dir()
            } else {
                m.is_file() && m.nlink() == 1
            },
        "private file required"
    );
    Ok(())
}
// Check the opened file, not a previous lookup. A growing file must not yield a valid prefix.
pub(crate) fn read_input(path: &Path, max: u64, private: bool) -> Result<Option<Vec<u8>>> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = match open(path, flags, Mode::empty()) {
        Ok(fd) => fs::File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(std::io::Error::from(e).into()),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= max, "invalid input file");
    if private {
        check_private(&meta, false)?;
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == meta.len(), "input length changed");
    Ok(Some(bytes))
}

pub fn load(dir: &Path) -> Result<Value> {
    let Some(bytes) = read_input(&dir.join("settings.json"), 524288, true)? else {
        return Ok(defaults());
    };
    let v = serde_json::from_slice(&bytes)?;
    validate(&v)?;
    Ok(v)
}
pub fn save(dir: &Path, v: &Value) -> Result<()> {
    validate(v)?;
    let path = dir.join("settings.json");
    match path.symlink_metadata() {
        Ok(meta) => check_private(&meta, false)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let bytes = serde_json::to_vec(v)?;
    ensure!(bytes.len() <= 524288, "settings length");
    let tmp = dir.join(format!(".settings-{:016x}", rand::random::<u64>()));
    let mut file = fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn card(dir: &Path) -> Result<String> {
    let p = dir.join("card");
    if !p.try_exists()? {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&p)?;
        f.write_all(B64.encode(rand::random::<[u8; 32]>()).as_bytes())?;
        f.sync_all()?;
    }
    check(&p, false)?;
    ensure!(p.metadata()?.len() <= 45, "bad card");
    let key = fs::read_to_string(p)?.trim().to_owned();
    ensure!(
        key.len() == 43 && B64.decode(&key)?.len() == 32,
        "invalid key"
    );
    Ok(key)
}

#[test]
fn dangling_settings_are_not_missing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let config = dir.join("settings.json");
    let cfg = load(dir)?;
    std::os::unix::fs::symlink("missing", &config)?;
    assert!(load(dir).is_err());
    assert!(save(dir, &cfg).is_err());
    assert!(config.is_symlink());
    Ok(())
}
