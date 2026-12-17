use hermes_analytics::history::Store;
use hermes_analytics::migration;
use rusqlite::Connection;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};
#[test]
fn wal_backup_is_private_idempotent_and_does_not_transfer_trust() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("v1");
    let dest = dir.path().join("v2");
    drop(Store::open(&src).unwrap());
    let db = Connection::open(src.join("history.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;INSERT INTO audit VALUES(1,'sync','ok',0);INSERT INTO sources(src,profile) VALUES('hash','a');INSERT INTO sessions VALUES('hash','test','{}');INSERT INTO series VALUES('hash','test','key','{}','[]');").unwrap();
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
        serde_json::from_slice::<serde_json::Value>(&fs::read(dest.join("settings.json")).unwrap())
            .unwrap(),
        cfg
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(dest.join("catalog-v2.json")).unwrap()
        )
        .unwrap()["rates"],
        rates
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
