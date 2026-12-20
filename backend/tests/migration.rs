use hermes_analytics::history::Store;
use hermes_analytics::migration;
use hermes_analytics::report::{Snapshot, build};
use rusqlite::Connection;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn invalid_catalog_is_not_an_absent_catalog() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    drop(Store::open(&src)?);
    std::os::unix::fs::symlink("missing", src.join("catalog.json"))?;
    assert!(migration::copy(&src, &dest).is_err());
    assert!(!dest.exists());
    Ok(())
}
#[test]
fn migration_rejects_malformed_rate_before_creating_destination() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    drop(Store::open(&src)?);
    let path = src.join("catalog.json");
    let entries = json!([{"provider":"a","model":"b","rates":["1",false,null,null]}]);
    fs::write(&path, entries.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    assert!(migration::copy(&src, &dest).is_err());
    assert!(!dest.exists());
    Ok(())
}

#[test]
fn migration_never_activates_an_unreadable_history() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for (index, invalid) in [
        "UPDATE sessions SET meta='{\"start\":100,\"model\":\"not metadata\"}'",
        "UPDATE sessions SET meta='{\"source\":\"cli\"}'",
        "UPDATE sessions SET meta='{\"start\":-1}'",
        "UPDATE series SET snapshot='{\"route\":42}'",
        "UPDATE series SET pieces='[{\"sid\":\"not a measurement\"}]'",
        "UPDATE series SET pieces='[] null'",
    ]
    .into_iter()
    .enumerate()
    {
        let src = dir.path().join(format!("from-{index}"));
        let dest = dir.path().join(format!("to-{index}"));
        let store = Store::open(&src)?;
        let file = src.join("history.sqlite");
        let db = Connection::open(&file)?;
        db.execute_batch(
            "INSERT INTO sources(src,profile) VALUES('hash','a');
             INSERT INTO sessions VALUES('hash','test','{\"start\":100}');
             INSERT INTO series VALUES('hash','test','key','{}','[]');",
        )?;
        assert_eq!(db.execute(invalid, [])?, 1);
        assert!(store.rows().is_err());
        drop((db, store));
        let before = fs::read(&file)?;
        assert!(migration::copy(&src, &dest).is_err(), "case {index}");
        assert!(!dest.join(".analytics-v2").exists());
        assert!(!dest.exists() || dest.join(".importing").is_file());
        assert_eq!(fs::read(file)?, before);
    }
    Ok(())
}

#[test]
fn missing_start_requires_a_valid_source_before_copy() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    let roots = [dir.path().to_owned()];
    Connection::open(dir.path().join("state.db"))?.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
         INSERT INTO sessions VALUES('test',100.25,7,0);",
    )?;
    let mut store = Store::open(&src)?;
    store.sync(&roots, &[], true)?;
    let original = store.rows()?;
    assert_eq!(original[0]["start"], 100.25);
    let file = src.join("history.sqlite");
    Connection::open(&file)?.execute("UPDATE sessions SET meta=json_remove(meta,'$.start')", [])?;
    let before = fs::read(&file)?;
    let error = migration::copy(&src, &dest).unwrap_err();
    assert_eq!(error.to_string(), "missing session start");
    assert!(!dest.join(".analytics-v2").exists());
    assert!(dest.join(".importing").is_file());
    assert_eq!(fs::read(&file)?, before);

    // У наблюдения есть своё время, но подменять им начало сессии нельзя.
    store.sync(&[dir.path().join("absent")], &[], true)?;
    assert!(store.rows().is_err());
    for _ in 0..2 {
        store.sync(&roots, &[], true)?;
        assert_eq!(store.rows()?, original);
    }
    drop(store);
    let recovered = dir.path().join("recovered");
    migration::copy(&src, &recovered)?;
    assert_eq!(Store::open(&recovered)?.rows()?, original);
    Ok(())
}

fn check_normalized_size(sql: &str, label: &str, filler: &str) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    Connection::open(dir.path().join("state.db"))?.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
         INSERT INTO sessions VALUES('test',100,7,0);",
    )?;
    Store::open(&src)?.sync(&[dir.path().to_owned()], &[], true)?;
    let file = src.join("history.sqlite");
    // После замены короткого пути на метку итоговый JSON занимает 64 КиБ или на байт больше.
    let mut record = json!({(label): "? · 0123456789", (filler): ""});
    if label == "source" {
        record["start"] = json!(100);
    }
    let padding = 64 * 1024 - record.to_string().len();
    record[label] = json!("/a");
    for extra in [0, 1] {
        let dest = dir.path().join(format!("v2-{extra}"));
        record[filler] = json!("x".repeat(padding + extra));
        let db = Connection::open(&file)?;
        assert_eq!(db.execute(sql, [record.to_string()])?, 1);
        drop(db);
        assert_eq!(Store::open(&src)?.rows()?[0][label], "/a");
        let before = fs::read(&file)?;
        let result = migration::copy(&src, &dest);
        assert_eq!(fs::read(&file)?, before);
        if extra == 0 {
            result?;
            assert!(dest.join(".analytics-v2").is_file());
            let mut store = Store::open(&dest)?;
            store.sync(&[dir.path().join("absent")], &[], true)?;
            let rows = store.rows()?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["total"], 7);
            assert_eq!(rows[0][filler].as_str().unwrap().len(), padding);
            assert_ne!(rows[0][label], "/a");
            let snapshot = Snapshot {
                config: json!({"timezone":"UTC","period":"all"}),
                rows,
                sources: store.sources()?,
                ..Default::default()
            };
            let overview = build(&snapshot, "overview", &Default::default(), 200.)?;
            assert_eq!(overview["quality"]["sources"], "stale");
            assert_eq!(overview["summary"]["total"], 7);
        } else {
            assert_eq!(result.unwrap_err().to_string(), "history record size");
            assert!(!dest.join(".analytics-v2").exists());
            assert!(dest.join(".importing").is_file());
        }
    }
    Ok(())
}

#[test]
fn normalized_metadata_must_fit_before_activation() -> anyhow::Result<()> {
    check_normalized_size("UPDATE sessions SET meta=?", "source", "project")
}

#[test]
fn normalized_snapshot_must_fit_before_activation() -> anyhow::Result<()> {
    check_normalized_size("UPDATE series SET snapshot=?", "model", "task")
}

#[test]
fn wal_backup_is_private_idempotent_and_does_not_transfer_trust() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    drop(Store::open(&src).unwrap());
    let db = Connection::open(src.join("history.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;INSERT INTO audit VALUES(1,'sync','ok',0);INSERT INTO sources(src,profile) VALUES('hash','a');INSERT INTO sessions VALUES('hash','test','{\"start\":100}');INSERT INTO series VALUES('hash','test','key','{}','[]');").unwrap();
    let cfg = json!({"language":"ru","timezone":"UTC","period":"7d","interval":45,"catalog_days":0,"prices":[{"provider":"vendor","model":"next","start":"2024-01-01","rates":["1","2",null,null]}],"subscriptions":[{"name":"cycle","provider":"vendor","mode":"subscription","start":"2026-01-01","next":"2026-02-01","fee":"42"}],"projects":[],"roots":[]});
    let rates = json!([{"provider":"vendor","model":"new","rates":["2","3",null,null],"start":"2026-01-01","status":"catalog"}]);
    for (name, data) in [
        ("settings.json", cfg.clone()),
        ("catalog.json", rates.clone()),
    ] {
        let p = src.join(name);
        fs::write(&p, data.to_string()).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    }
    for key in ["card", "pair", "admin", "browser-trust.sqlite"] {
        fs::write(src.join(key), "NEVER-COPY").unwrap();
    }
    migration::copy(&src, &dest).unwrap();
    assert!(migration::copy(&src, &dest).is_err());
    let out = Connection::open(dest.join("history.sqlite")).unwrap();
    for table in ["sources", "audit", "sessions", "series"] {
        assert_eq!(
            out.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
    assert_eq!(
        fs::read(dest.join("settings.json")).unwrap(),
        serde_json::to_vec(&cfg).unwrap()
    );
    let catalog = hermes_analytics::catalog::Catalog::open(
        &dest,
        std::path::Path::new("tests/fixtures/catalog.json"),
    )
    .unwrap();
    assert_eq!(catalog.rates(), rates.as_array().unwrap());
    assert_eq!(
        fs::read(dest.join("catalog-v2.json")).unwrap(),
        serde_json::to_vec(&json!({"feeds":{},"rates":rates})).unwrap()
    );
    for key in ["card", "pair", "admin", "browser-trust.sqlite"] {
        assert!(!dest.join(key).exists());
    }
    assert_eq!(
        dest.join("history.sqlite")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o077,
        0
    );
}
#[test]
fn scrub_v1_labels_and_rekey_preserving_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    let hermes = dir.path().join("fixture");
    fs::create_dir(&hermes).unwrap();
    let raw = Connection::open(hermes.join("state.db")).unwrap();
    raw.execute_batch("CREATE TABLE sessions(id,source,started_at,model,billing_provider,input_tokens,output_tokens);INSERT INTO sessions VALUES('i','cli',100,'/private/DO-NOT-MIGRATE','/private/DO-NOT-MIGRATE',7,0);").unwrap();
    let roots = [hermes.clone()];
    let mut old = Store::open(&src).unwrap();
    old.sync(&roots, &[], true).unwrap();
    raw.execute_batch("UPDATE sessions SET input_tokens=12")
        .unwrap();
    old.sync(&roots, &[], true).unwrap();
    let old_rows = old.rows().unwrap();
    assert_eq!(old_rows.len(), 2);
    drop(old);
    let db = Connection::open(src.join("history.sqlite")).unwrap();
    let mut snapshot: serde_json::Value = serde_json::from_str(
        &db.query_row("SELECT snapshot FROM series", [], |r| r.get::<_, String>(0))
            .unwrap(),
    )
    .unwrap();
    for key in ["provider", "model"] {
        snapshot[key] = json!("/private/DO-NOT-MIGRATE");
    }
    snapshot["route"] = json!("/private/DO-NOT-MIGRATE:e3b0c44298");
    db.execute(
        "UPDATE series SET snapshot=?,series='legacy-hash'",
        [snapshot.to_string()],
    )
    .unwrap();
    let original: String = db
        .query_row("SELECT pieces FROM series", [], |r| r.get(0))
        .unwrap();
    let verify = || {
        let migrated = Connection::open_with_flags(
            dest.join("history.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let stored: String = migrated
            .query_row("SELECT pieces FROM series", [], |r| r.get(0))
            .unwrap();
        assert_eq!(original, stored);
    };
    drop(db);
    migration::copy(&src, &dest).unwrap();
    verify();
    let mut new = Store::open(&dest).unwrap();
    new.sync(&[dir.path().join("absent")], &[], true).unwrap();
    assert!(
        !json!(new.rows().unwrap())
            .to_string()
            .contains("DO-NOT-MIGRATE")
    );
    let measure = |s: &Store| {
        s.rows()
            .unwrap()
            .into_iter()
            .map(|x| json!([x["time"], x["timing"], x["total"]]))
            .collect::<Vec<_>>()
    };
    let wanted = measure(&new);
    assert_eq!(wanted.len(), 2);
    for _ in 0..2 {
        new.sync(&roots, &[], true).unwrap();
        assert_eq!(measure(&new), wanted);
        verify();
    }
    assert!(
        !fs::read(dest.join("history.sqlite"))
            .unwrap()
            .windows(b"DO-NOT-MIGRATE".len())
            .any(|x| x == b"DO-NOT-MIGRATE")
    );
}
