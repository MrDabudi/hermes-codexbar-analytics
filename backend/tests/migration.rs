use hermes_analytics::history::Store;
use hermes_analytics::migration;
use hermes_analytics::report::{Snapshot, build};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

// Две части одной серии по разные стороны полуночи, полученные штатным импортом.
fn two_days(dir: &Path) -> anyhow::Result<Connection> {
    let db = Connection::open(dir.join("state.db"))?;
    db.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens,api_call_count);
         INSERT INTO sessions VALUES('test',100.25,7,0,1);
         CREATE TABLE session_model_usage(session_id,model,input_tokens,output_tokens,
             first_seen,last_seen,api_call_count,cost_status,actual_cost_usd);
         INSERT INTO session_model_usage VALUES('test','demo',7,0,100.25,100.25,1,'actual','0.10');",
    )?;
    let roots = [dir.to_owned()];
    let mut store = Store::open(&dir.join("v1"))?;
    store.sync(&roots, &[], true)?;
    db.execute_batch(
        "UPDATE sessions SET input_tokens=12,api_call_count=2;
         UPDATE session_model_usage SET input_tokens=12,last_seen=86500.5,
             api_call_count=2,actual_cost_usd='0.18';",
    )?;
    store.sync(&roots, &[], true)?;
    assert_eq!(store.rows()?.len(), 2);
    Ok(db)
}

fn reject_history(sql: &str, reason: &str) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    drop(two_days(dir.path())?);
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    let file = src.join("history.sqlite");
    let db = Connection::open(&file)?;
    db.execute_batch("PRAGMA foreign_keys=OFF")?;
    assert!(db.execute(sql, [])? > 0);
    drop(db);
    let before = fs::read(&file)?;
    let result = migration::copy(&src, &dest);
    assert_eq!(fs::read(file)?, before);
    let error = result.expect_err(sql).to_string();
    // serde_json дописывает координаты ошибки в массиве.
    assert_eq!(error.split(" at line ").next(), Some(reason), "{sql}");
    assert!(dest.join(".importing").is_file());
    assert!(!dest.join(".analytics-v2").exists());
    Ok(())
}

#[test]
fn migration_checks_startup_rows_and_links() -> anyhow::Result<()> {
    for sql in [
        "UPDATE sources SET profile=NULL",
        "UPDATE sources SET revision='invalid'",
        "UPDATE sources SET error=x'ff'",
        "UPDATE sources SET synced=1e999",
        "UPDATE sources SET reconciled=-1",
    ] {
        reject_history(sql, "invalid history source")?;
    }
    for sql in [
        "UPDATE audit SET changes=NULL",
        "UPDATE audit SET status=NULL",
        "UPDATE audit SET at=1e999",
    ] {
        reject_history(sql, "invalid history audit")?;
    }
    for sql in [
        "DELETE FROM sources",
        "UPDATE sources SET synced=NULL",
        "DELETE FROM sessions",
        "DELETE FROM series",
    ] {
        reject_history(sql, "incomplete history links")?;
    }
    Ok(())
}

#[test]
fn migration_requires_a_complete_snapshot() -> anyhow::Result<()> {
    let keys = "total first route model mode provider task origin time timing \
                uncached output read write reasoning calls actual estimate";
    for key in keys.split_whitespace() {
        reject_history(
            &format!("UPDATE series SET snapshot=json_remove(snapshot,'$.{key}')"),
            "incomplete history snapshot",
        )?;
    }
    reject_history(
        "UPDATE series SET snapshot=json_set(snapshot,'$.first',-1)",
        "invalid history field",
    )
}

#[test]
fn migration_checks_identity_before_rekeying() -> anyhow::Result<()> {
    for key in ["route", "model", "mode", "task", "provider", "origin"] {
        reject_history(
            &format!("UPDATE series SET snapshot=json_set(snapshot,'$.{key}','')"),
            "invalid history field",
        )?;
    }
    for sql in [
        "UPDATE series SET snapshot=json_set(snapshot,'$.provider','other')",
        "UPDATE series SET snapshot=json_set(snapshot,'$.route','?:broken')",
    ] {
        reject_history(sql, "invalid history route")?;
    }
    for sql in [
        "UPDATE series SET snapshot=json_set(snapshot,'$.route','?:e3b0c44299')",
        "UPDATE series SET snapshot=json_set(snapshot,'$.task','other')",
        "UPDATE series SET series='000000000000000000000000'",
    ] {
        reject_history(sql, "inconsistent history key")?;
    }
    Ok(())
}

#[test]
fn mismatched_series_is_not_replaced_during_sync() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    drop(two_days(dir.path())?);
    let state = dir.path().join("v1");
    let db = Connection::open(state.join("history.sqlite"))?;
    db.execute("UPDATE series SET series='wrong'", [])?;
    let mut store = Store::open(&state)?;
    assert!(store.rows().is_err());
    store.sync(&[dir.path().to_owned()], &[], true)?;
    assert_eq!(store.sources()?[0]["error"], "ValueError");
    let count: i64 = db.query_row(
        "SELECT json_array_length(pieces) FROM series WHERE series='wrong'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 2);
    Ok(())
}

#[test]
fn missing_coverage_markers_do_not_imply_exact_data() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = two_days(dir.path())?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    Connection::open(src.join("history.sqlite"))?.execute(
        "UPDATE sessions SET meta=json_remove(meta,'$.legacy','$.via')",
        [],
    )?;
    migration::copy(&src, &dest)?;
    let mut store = Store::open(&dest)?;
    for quality in ["partial", "exact"] {
        if quality == "exact" {
            db.execute_batch(
                "ALTER TABLE sessions ADD COLUMN cache_read_tokens DEFAULT 0;
                 ALTER TABLE sessions ADD COLUMN cache_write_tokens DEFAULT 0;
                 ALTER TABLE sessions ADD COLUMN reasoning_tokens DEFAULT 0;
                 ALTER TABLE sessions ADD COLUMN project_id DEFAULT 'demo';",
            )?;
            store.sync(&[dir.path().to_owned()], &[], true)?;
        }
        let data = Snapshot {
            config: json!({"timezone":"UTC","period":"all"}),
            rows: store.rows()?,
            sources: store.sources()?,
            ..Default::default()
        };
        let report = build(&data, "overview", &Default::default(), 90000.)?;
        assert_eq!(report["quality"]["tokens"], quality);
        assert_eq!(report["quality"]["project"], quality);
        assert_eq!(report["daily"][0]["total"], 7);
        assert_eq!(report["summary"]["total"], 12);
    }
    Ok(())
}

#[test]
fn incomplete_session_labels_do_not_invent_activity() -> anyhow::Result<()> {
    for (edit, offline) in [
        ("json_remove(meta,'$.project')", (0, 1, "partial")),
        ("json_remove(meta,'$.source')", (1, 0, "exact")),
        ("json_set(meta,'$.project','')", (0, 1, "partial")),
        ("json_set(meta,'$.source','')", (1, 0, "exact")),
        ("json_set(meta,'$.project','?')", (0, 1, "partial")),
        ("json_set(meta,'$.via','  ')", (1, 1, "partial")),
        (
            "json_set(meta,'$.project','  ','$.source','  ')",
            (0, 0, "partial"),
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let db = two_days(dir.path())?;
        db.execute_batch(
            "ALTER TABLE sessions ADD COLUMN project_id DEFAULT 'demo';
             ALTER TABLE sessions ADD COLUMN source DEFAULT 'desktop';",
        )?;
        let src = dir.path().join("v1");
        let dest = dir.path().join("v2");
        let root = dir.path().to_owned();
        Store::open(&src)?.sync(std::slice::from_ref(&root), &[], true)?;
        let file = src.join("history.sqlite");
        Connection::open(&file)?.execute(&format!("UPDATE sessions SET meta={edit}"), [])?;
        let before = fs::read(&file)?;
        migration::copy(&src, &dest)?;
        for (path, (projects, sessions, quality)) in [
            (root.join("absent"), offline),
            (root.clone(), (1, 1, "exact")),
            (root, (1, 1, "exact")),
        ] {
            let mut store = Store::open(&dest)?;
            store.sync(&[path], &[], true)?;
            let data = Snapshot {
                config: json!({"timezone":"UTC","period":"all"}),
                rows: store.rows()?,
                sources: store.sources()?,
                ..Default::default()
            };
            let report = build(&data, "overview", &Default::default(), 90000.)?;
            let s = &report["summary"];
            assert_eq!(s["projects"], projects, "{edit}");
            assert_eq!(s["projects_daily"], f64::from(projects));
            assert_eq!(s["projects_active"], json!((projects > 0).then_some(1.0)));
            assert_eq!(report["quality"]["project"], quality);
            assert_eq!(s["sessions"], sessions, "{edit}");
            assert_eq!(s["created"], sessions);
            assert_eq!(s["total"], 12);
            assert_eq!(s["actual"], "0.18");
            assert_eq!(report["daily"][0]["total"], 7);
            assert_eq!(report["daily"][1]["total"], 5);
        }
        assert_eq!(fs::read(file)?, before);
    }
    Ok(())
}

#[test]
fn migration_reconciles_each_series_before_activation() -> anyhow::Result<()> {
    for sql in [
        "UPDATE series SET pieces='[]'",
        "UPDATE series SET pieces=json_remove(pieces,'$[1]')",
        "UPDATE series SET pieces=json_insert(pieces,'$[#]',json_extract(pieces,'$[0]'))",
        "UPDATE series SET pieces=json_set(pieces,'$[0].uncached',6,'$[0].output',1)",
        "UPDATE series SET pieces=json_set(pieces,'$[0].calls',0)",
        "UPDATE series SET pieces=json_set(pieces,'$[1].reasoning',1)",
        "UPDATE series SET pieces=json_set(pieces,'$[0].actual','0.11')",
        "UPDATE series SET pieces=json_set(pieces,'$[1].estimate',0)",
        "UPDATE series SET snapshot=json_set(snapshot,'$.actual',NULL)",
    ] {
        reject_history(sql, "history measurements disagree")?;
    }
    // Общая сумма совпадает, но разбивка по дням не соответствует компонентам расхода.
    reject_history(
        "UPDATE series SET pieces=json_set(pieces,'$[0].total',6,'$[1].total',6)",
        "invalid history total",
    )
}

#[test]
fn migrated_days_survive_offline_reports_replays_and_growth() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = two_days(dir.path())?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    let original = Store::open(&src)?.rows()?;
    assert_eq!(original[0]["time"], 100.25);
    assert_eq!(original[1]["time"], 86500.5);
    migration::copy(&src, &dest)?;
    for step in 0..5 {
        if step == 3 {
            db.execute_batch(
                "UPDATE sessions SET input_tokens=15,api_call_count=3;
                 UPDATE session_model_usage SET input_tokens=15,last_seen=86501,
                     api_call_count=3,actual_cost_usd='0.20';",
            )?;
        }
        let offline = step == 0;
        let root = if offline {
            dir.path().join("absent")
        } else {
            dir.path().to_owned()
        };
        let mut store = Store::open(&dest)?;
        store.sync(&[root], &[], true)?;
        let rows = store.rows()?;
        assert_eq!(rows[..2], original);
        assert_eq!(rows.len(), if step < 3 { 2 } else { 3 });
        let data = Snapshot {
            config: json!({"timezone":"UTC","period":"all"}),
            rows,
            sources: store.sources()?,
            ..Default::default()
        };
        let report = build(&data, "overview", &Default::default(), 90000.)?;
        let (total, cost) = if step < 3 { (12, "0.18") } else { (15, "0.2") };
        assert_eq!(report["summary"]["total"], total);
        assert_eq!(report["summary"]["actual"], cost);
        assert_eq!(report["summary"].get("estimate"), Some(&json!(null)));
        assert_eq!(report["summary"].get("api"), Some(&json!(null)));
        assert_eq!(report["summary"]["priced"], 0);
        assert_eq!(report["quality"]["api"], "unknown");
        assert_eq!(
            report["quality"]["sources"],
            if offline { "stale" } else { "exact" }
        );
        assert_eq!(report["daily"][0]["total"], 7);
        assert_eq!(report["daily"][1]["total"], total - 7);
    }
    Ok(())
}

#[test]
fn migration_keeps_routes_and_remainder_separate() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = two_days(dir.path())?;
    db.execute_batch(
        "ALTER TABLE session_model_usage ADD COLUMN billing_base_url;
         INSERT INTO session_model_usage VALUES('test','demo',4,0,100.25,100.25,1,NULL,NULL,'other');
         UPDATE sessions SET input_tokens=18,api_call_count=3;",
    )?;
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    let root = dir.path().to_owned();
    let mut old = Store::open(&src)?;
    old.sync(std::slice::from_ref(&root), &[], true)?;
    let ordered = |store: &Store| -> anyhow::Result<_> {
        let mut rows = store.rows()?;
        rows.sort_by_key(|row| row["total"].as_i64());
        Ok(rows)
    };
    let expected = ordered(&old)?;
    assert_eq!(expected.len(), 4);
    assert_eq!(expected[0]["origin"], "remainder");
    assert_eq!(expected[0]["total"], 2);
    assert_eq!(expected[1]["model"], expected[3]["model"]);
    assert_ne!(expected[1]["route"], expected[3]["route"]);
    assert_eq!(expected[1]["time"], expected[3]["time"]);
    drop(old);
    migration::copy(&src, &dest)?;
    let mut new = Store::open(&dest)?;
    for path in [root.join("absent"), root.clone(), root] {
        new.sync(&[path], &[], true)?;
        assert_eq!(ordered(&new)?, expected);
    }
    Ok(())
}

#[test]
fn empty_history_and_a_failed_first_sync_are_valid() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    let mut store = Store::open(&src)?;
    migration::copy(&src, &dir.path().join("empty"))?;
    fs::write(dir.path().join("state.db"), "not a database")?;
    store.sync(&[dir.path().to_owned()], &[], true)?;
    let sources = store.sources()?;
    assert!(sources[0]["synced"].is_null());
    assert!(sources[0]["error"].is_string());
    let dest = dir.path().join("failed");
    migration::copy(&src, &dest)?;
    let copy = Store::open(&dest)?;
    assert_eq!(copy.sources()?, sources);
    assert_eq!(copy.audit()?, store.audit()?);
    assert!(copy.rows()?.is_empty());
    Ok(())
}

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
    for invalid in [
        "UPDATE sessions SET meta='{\"start\":100,\"model\":\"not metadata\"}'",
        "UPDATE sessions SET meta='{\"source\":\"cli\"}'",
        "UPDATE sessions SET meta='{\"start\":-1}'",
        "UPDATE series SET snapshot='{\"route\":42}'",
        "UPDATE series SET pieces='[{\"sid\":\"not a measurement\"}]'",
        "UPDATE series SET pieces='[] null'",
    ] {
        let dir = tempfile::tempdir()?;
        drop(two_days(dir.path())?);
        let src = dir.path().join("v1");
        let dest = dir.path().join("v2");
        let store = Store::open(&src)?;
        let file = src.join("history.sqlite");
        let db = Connection::open(&file)?;
        assert_eq!(db.execute(invalid, [])?, 1);
        assert!(store.rows().is_err());
        drop((db, store));
        let before = fs::read(&file)?;
        assert!(migration::copy(&src, &dest).is_err(), "{invalid}");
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

// В обеих фикстурах ключ v1 состоит из ASCII. Разделитель Python json.dumps — запятая и пробел.
fn set_v1_snapshot(db: &Connection, snapshot: &Value) -> anyhow::Result<()> {
    let fields = format!(
        "[{}, {}, {}, {}]",
        snapshot["model"], snapshot["route"], snapshot["mode"], snapshot["task"]
    );
    assert!(fields.is_ascii());
    let key = hex::encode(Sha256::digest(fields.as_bytes()));
    let changed = db.execute(
        "UPDATE series SET snapshot=?,series=?",
        (snapshot.to_string(), &key[..24]),
    )?;
    assert_eq!(changed, 1);
    Ok(())
}

fn check_normalized_size(label: &str, filler: &str) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("v1");
    Connection::open(dir.path().join("state.db"))?.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
         INSERT INTO sessions VALUES('test',100,7,0);",
    )?;
    Store::open(&src)?.sync(&[dir.path().to_owned()], &[], true)?;
    let file = src.join("history.sqlite");
    // После замены короткого пути на метку итоговый JSON занимает 64 КиБ или на байт больше.
    let select = if label == "source" {
        "SELECT meta FROM sessions"
    } else {
        "SELECT snapshot FROM series"
    };
    let raw: String = Connection::open(&file)?.query_row(select, [], |r| r.get(0))?;
    let mut record: Value = serde_json::from_str(&raw)?;
    record[label] = json!("? · 0123456789");
    record[filler] = json!("");
    let padding = 64 * 1024 - record.to_string().len();
    record[label] = json!("/a");
    for extra in [0, 1] {
        let dest = dir.path().join(format!("v2-{extra}"));
        record[filler] = json!("x".repeat(padding + extra));
        let db = Connection::open(&file)?;
        if label == "source" {
            let changed = db.execute("UPDATE sessions SET meta=?", [record.to_string()])?;
            assert_eq!(changed, 1);
        } else {
            set_v1_snapshot(&db, &record)?;
        }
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
    check_normalized_size("source", "project")
}

#[test]
fn normalized_snapshot_must_fit_before_activation() -> anyhow::Result<()> {
    check_normalized_size("model", "task")
}

#[test]
fn wal_backup_is_private_idempotent_and_does_not_transfer_trust() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    drop(Store::open(&src).unwrap());
    let db = Connection::open(src.join("history.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    Connection::open(dir.path().join("state.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
             INSERT INTO sessions VALUES('test',100,7,0);",
        )
        .unwrap();
    let mut writer = Store::open(&src).unwrap();
    writer.sync(&[dir.path().to_owned()], &[], true).unwrap();
    let wal = fs::read(src.join("history.sqlite-wal")).unwrap();
    assert!(!wal.is_empty());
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
    assert_eq!(fs::read(src.join("history.sqlite-wal")).unwrap(), wal);
    drop(writer);
    assert_eq!(Store::open(&dest).unwrap().rows().unwrap()[0]["total"], 7);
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
    let mut snapshot: Value = serde_json::from_str(
        &db.query_row("SELECT snapshot FROM series", [], |r| r.get::<_, String>(0))
            .unwrap(),
    )
    .unwrap();
    for key in ["provider", "model"] {
        snapshot[key] = json!("/private/DO-NOT-MIGRATE");
    }
    snapshot["route"] = json!("/private/DO-NOT-MIGRATE:e3b0c44298");
    set_v1_snapshot(&db, &snapshot).unwrap();
    let legacy_key: String = db
        .query_row("SELECT series FROM series", [], |r| r.get(0))
        .unwrap();
    assert_ne!(old_rows[0]["series"], legacy_key);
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
    assert_eq!(new.rows().unwrap(), old_rows);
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
