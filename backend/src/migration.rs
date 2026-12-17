//! Только явный импорт из базы аналитики 0.3.0 в новый, не занятый каталог.
use crate::settings;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

pub fn copy(from: &Path, to: &Path) -> Result<()> {
    settings::check(from, true)?;
    let input = from.join("history.sqlite");
    settings::check(&input, false)?;
    let source = Connection::open_with_flags(
        input,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    source.execute_batch("PRAGMA query_only=ON;PRAGMA trusted_schema=OFF;BEGIN;")?;
    ensure!(
        source.query_row("pragma user_version", [], |r| r.get::<_, u32>(0))? == 1,
        "schema"
    );
    for sql in [
        "SELECT src,profile,synced FROM sources",
        "SELECT src,sid,meta FROM sessions",
        "SELECT series,snapshot,pieces FROM series",
        "SELECT action,status FROM audit",
    ] {
        source.prepare(sql)?;
    }
    let settings = settings::load(from)?;
    let rates = from.join("catalog.json");
    let catalog = if rates.try_exists()? {
        settings::check(&rates, false)?;
        ensure!(rates.metadata()?.len() < 64_000_000, "catalog size");
        let entries: Vec<Value> = serde_json::from_slice(&fs::read(rates)?)?;
        for item in &entries {
            ensure!(
                item["provider"].is_string()
                    && item["model"].is_string()
                    && item["rates"].as_array().is_some_and(|v| v.len() == 4),
                "bad price"
            );
        }
        Some(serde_json::to_vec(&json!({"feeds":{},"rates":entries}))?)
    } else {
        None
    };
    // Не заменяем даже пустой каталог назначения. При сбое оставляем его для диагностики, не активируем.
    fs::DirBuilder::new().mode(0o700).create(to)?;
    let ready = to.join(".importing");
    let private = |name: &Path| {
        fs::OpenOptions::new()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(name)
    };
    private(&ready)?;
    let target = to.join("history.sqlite");
    private(&target)?;
    source.backup("main", &target, None)?;
    let mut backup = Connection::open_with_flags(
        target,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    crate::history::normalize_copy(&mut backup)?;
    ensure!(
        backup.query_row("pragma integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "integrity"
    );
    for table in ["sources", "sessions", "series", "audit"] {
        let sql = format!("SELECT count(*) FROM {table}");
        let count = |db: &Connection| db.query_row(&sql, [], |r| r.get::<_, i64>(0));
        ensure!(count(&source)? == count(&backup)?, "row count");
    }
    settings::save(to, &settings)?;
    if let Some(bytes) = catalog {
        let mut f = private(&to.join("catalog-v2.json"))?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    let mut marker = private(&to.join(".analytics-v2"))?;
    marker.write_all(b"2")?;
    marker.sync_all()?;
    fs::remove_file(ready)?;
    Ok(())
}
