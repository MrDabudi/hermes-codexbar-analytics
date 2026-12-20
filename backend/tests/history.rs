use anyhow::Result;
use hermes_analytics::history::Store;
use rusqlite::Connection;
use tempfile::tempdir;

#[test]
fn history_is_versioned_and_never_resets_existing_data() -> Result<()> {
    let tmp = tempdir()?;
    let state = tmp.path().join("private");
    let db = state.join("history.sqlite");
    drop(Store::open(&state)?);
    assert!(db.is_file());
    let conn = Connection::open(db)?;
    assert_eq!(
        conn.query_row("pragma user_version", [], |r| r.get::<_, i64>(0))?,
        1
    );
    conn.execute_batch(
        "INSERT INTO audit VALUES(12.5,'settings','applied',0); PRAGMA user_version=9;",
    )?;
    assert!(Store::open(&state).is_err());
    conn.execute_batch("PRAGMA user_version=1;")?;
    assert_eq!(Store::open(&state)?.audit()?[0]["action"], "settings");
    Ok(())
}

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s))[..24].to_owned()
}
fn source(root: &Path) -> Result<Connection> {
    let db = Connection::open(root.join("state.db"))?;
    db.execute_batch(r#"
    PRAGMA journal_mode=wal;
    CREATE TABLE sessions(id TEXT PRIMARY KEY, source TEXT, started_at REAL, parent_session_id TEXT,
        model_config TEXT, cwd TEXT, input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER,
        cache_write_tokens INTEGER, reasoning_tokens INTEGER, api_call_count INTEGER, title TEXT);
    INSERT INTO sessions VALUES('abc','desktop',100.25,'parent','{"_delegate_from":"parent","secret":"NEVER-COPY"}',
       '/private/NEVER-COPY/demo',1000000,400000,3000000,0,50000,20,'NEVER-COPY');
    CREATE TABLE messages(content TEXT); INSERT INTO messages VALUES('NEVER-COPY');
    CREATE TABLE session_model_usage(session_id TEXT,model TEXT,billing_provider TEXT,task TEXT,
      input_tokens INTEGER,output_tokens INTEGER,cache_read_tokens INTEGER,cache_write_tokens INTEGER,
      reasoning_tokens INTEGER,api_call_count INTEGER,first_seen REAL,last_seen REAL,billing_mode TEXT,
      billing_base_url TEXT,cost_status TEXT,actual_cost_usd REAL,estimated_cost_usd REAL);
    INSERT INTO session_model_usage VALUES
    ('abc','gen-one','subscription-a','',900000,400000,3000000,0,50000,19,100,110,'subscription_included','NEVER-COPY','estimated',null,1.3),
    ('abc','Я"🌟','other','voice_chat',100000,0,0,0,0,1,100,100,'api',null,'actual',0.1,null),
    ('abc','small','other','compression',20,8,2,0,0,1,105,105,'api',null,'estimated',null,0);
    CREATE TABLE schema_version(version INTEGER); INSERT INTO schema_version VALUES(35);
    "#)?;
    Ok(db)
}
fn total(st: &Store) -> Result<i64> {
    Ok(st
        .rows()?
        .iter()
        .map(|r| r["total"].as_i64().unwrap())
        .sum())
}

#[test]
fn invalid_history_cannot_override_report_fields_or_return_a_prefix() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path().to_owned();
    let _writer = source(&root)?;
    for (index, sql) in [
        "UPDATE sessions SET meta=json_remove(meta,'$.start')",
        "UPDATE sessions SET meta=json_set(meta,'$.start',-1)",
        "UPDATE sessions SET meta=json_set(meta,'$.start',4102444800)",
        "UPDATE sessions SET meta=json_set(meta,'$.model','other')",
        "UPDATE series SET snapshot=json_set(snapshot,'$.route',42)",
        "UPDATE series SET snapshot=json_remove(snapshot,'$.total')",
        "UPDATE series SET snapshot=json_remove(snapshot,'$.first')",
        "UPDATE series SET snapshot=json_remove(snapshot,'$.estimate')",
        "UPDATE series SET pieces=json_set(pieces,'$[0].sid','other')",
        "UPDATE series SET pieces=json_set(pieces,'$[0].time',1e100)",
        "UPDATE series SET pieces=json_set(pieces,'$[0].total',json('false'))",
        "UPDATE series SET pieces='[]'",
        "UPDATE series SET pieces=json_set(pieces,'$[0].calls',99)",
        "UPDATE series SET pieces=json_set(pieces,'$[0].total',0)",
        "UPDATE series SET pieces=pieces || ' true'",
        "UPDATE sessions SET meta=meta || printf('%65536s','')",
        "UPDATE series SET snapshot=snapshot || printf('%65536s','')",
    ]
    .into_iter()
    .enumerate()
    {
        let state = root.join(index.to_string());
        let mut store = Store::open(&state)?;
        store.sync(std::slice::from_ref(&root), &[], true)?;
        assert_eq!(store.rows()?.len(), 3);
        let path = state.join("history.sqlite");
        let db = Connection::open(&path)?;
        assert!(db.execute(sql, [])? > 0);
        let before = fs::read(&path)?;
        assert!(store.rows().is_err(), "accepted: {sql}");
        assert_eq!(fs::read(path)?, before);
    }
    Ok(())
}

#[test]
fn wal_projection_matches_v1_without_private_data() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path().join("source ?#%");
    fs::create_dir(&root)?;
    let _writer = source(&root)?;
    let state = tmp.path().join("private");
    let raw = root.join("state.db");
    let original = fs::read(&raw)?;
    let mut st = Store::open(&state)?;
    st.sync(std::slice::from_ref(&root), &[], true)?;
    assert_eq!(total(&st)?, 4400030);
    let src = hash(raw.canonicalize()?.to_str().unwrap());
    let rows = st.rows()?;
    assert_eq!(rows.len(), 3);
    let voice = rows.iter().find(|r| r["task"] == "voice_chat").unwrap();
    let series = hash(r#"["\u042f\"\ud83c\udf1f", "other:e3b0c44298", "api", "voice_chat"]"#);
    assert_eq!(
        *voice,
        json!({
            "sid":format!("{src}:{}",hash("abc")),"series":series,"profile":format!("default · {}",&src[..6]),
            "source":"desktop","start":100.25,"end":null,"reason":null,"parent":format!("{src}:{}",hash("parent")),
            "kind":1,"tools":null,"project":format!("demo · {}",&hash("/private/NEVER-COPY/demo")[..6]),"via":"cwd","legacy":false,
            "model":"Я\"🌟","provider":"other","route":"other:e3b0c44298","mode":"api","task":"voice_chat","origin":"detail",
            "first":100.0,"time":100.0,"timing":"exact","actual":0.1,"estimate":null,"uncached":100000,"output":0,
            "read":0,"write":0,"reasoning":0,"calls":1,"total":100000
        })
    );
    let main = rows.iter().find(|r| r["task"] == "main").unwrap();
    assert_eq!(
        main["route"],
        format!("subscription-a:{}", &hash("NEVER-COPY")[..10])
    );
    assert_eq!(main["timing"], "estimated");
    assert_eq!(main["estimate"], 1.3);
    assert!(rows.iter().find(|r| r["task"] == "compression").unwrap()["estimate"].is_null());
    assert_eq!(st.sources()?[0]["version"], 35);
    assert_eq!(st.audit()?[0]["changes"], 4);
    assert_eq!(fs::read(raw)?, original);
    assert!(
        !String::from_utf8_lossy(&fs::read(state.join("history.sqlite"))?).contains("NEVER-COPY")
    );
    assert_eq!(Store::open(&state)?.rows()?, rows);
    Ok(())
}

#[test]
fn full_sync_reconciles_costs_conflicts_remainders_and_deletions() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = source(tmp.path())?;
    let state = tmp.path().join("private");
    let mut st = Store::open(&state)?;
    st.sync(&roots, &[], true)?;
    st.sync(&roots, &[], true)?;
    assert_eq!(st.audit()?.len(), 1);
    db.execute_batch("UPDATE session_model_usage SET input_tokens=input_tokens+10,last_seen=205.25,actual_cost_usd=0.3 WHERE task='voice_chat';
    UPDATE sessions SET input_tokens=input_tokens+100,output_tokens=399999;")?;
    st.sync(&roots, &[], true)?;
    assert_eq!(total(&st)?, 4400130);
    let rows = st.rows()?;
    assert_eq!(rows.iter().filter(|r| r["origin"] == "conflict").count(), 3);
    let delta = rows.iter().find(|r| r["timing"] == "observed").unwrap();
    assert_eq!(delta["time"], 205.25);
    assert_eq!(delta["actual"], "0.2");
    assert_eq!(delta["total"], 10);
    assert_eq!(
        rows.iter().find(|r| r["origin"] == "remainder").unwrap()["total"],
        90
    );
    let mut st = Store::open(&state)?;
    st.sync(&roots, &[], false)?;
    assert_eq!(st.rows()?, rows);
    db.execute_batch(
        "DELETE FROM session_model_usage WHERE task='compression';
    UPDATE session_model_usage SET input_tokens=100 WHERE task='voice_chat';
    UPDATE sessions SET input_tokens=900100,output_tokens=400000;",
    )?;
    st.sync(&roots, &[], true)?;
    assert_eq!(total(&st)?, 4300100);
    let rows = st.rows()?;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter().find(|r| r["task"] == "voice_chat").unwrap()["timing"],
        "corrected"
    );
    db.execute_batch("DELETE FROM sessions;")?;
    st.sync(&roots, &[], true)?;
    assert!(st.rows()?.is_empty());
    Ok(())
}

#[test]
fn legacy_aggregate_grows_at_observation_time() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = Connection::open(tmp.path().join("state.db"))?;
    db.execute_batch("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens); INSERT INTO sessions VALUES('abc',100,6,9);")?;
    let mut st = Store::open(&tmp.path().join("private"))?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 15);
    db.execute_batch("UPDATE sessions SET input_tokens=input_tokens+97;")?;
    st.sync(&roots, &[], true)?;
    let rows = st.rows()?;
    assert_eq!(rows[0]["legacy"], true);
    assert_eq!(rows[0]["origin"], "aggregate");
    assert_eq!(rows[1]["total"], 97);
    assert!(rows[1]["time"].as_f64().unwrap() >= st.sources()?[0]["synced"].as_f64().unwrap());
    Ok(())
}

#[test]
fn automatic_profiles_stay_under_the_selected_root() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempdir()?;
    let root = tmp.path().join("root ?#%");
    let outside = tmp.path().join("other");
    let real = root.join("local");
    fs::create_dir_all(&real)?;
    fs::create_dir(&outside)?;
    drop(source(&real)?);
    drop(source(&outside)?);
    let alias = tmp.path().join("selected");
    symlink(&root, &alias)?;
    let profiles = root.join("profiles");
    fs::create_dir_all(profiles.join("linked-db"))?;
    symlink(&real, profiles.join("inside"))?;
    symlink(&outside, profiles.join("outside"))?;
    symlink(
        outside.join("state.db"),
        profiles.join("linked-db/state.db"),
    )?;
    let mut st = Store::open(&tmp.path().join("store"))?;
    st.sync(std::slice::from_ref(&alias), &[], true)?;
    assert_eq!(st.sources()?.len(), 1);
    let first = st.sources()?;
    assert!(
        first[0]["profile"]
            .as_str()
            .unwrap()
            .starts_with("inside · ")
    );
    fs::rename(&profiles, root.join("old"))?;
    let external = tmp.path().join("external");
    fs::create_dir(&external)?;
    symlink(&outside, external.join("profile"))?;
    symlink(&real, external.join("back-inside"))?;
    symlink(&external, profiles)?;
    st.sync(std::slice::from_ref(&alias), &[], true)?;
    assert_eq!(st.sources()?.len(), 1);
    assert_eq!(st.sources()?[0]["error"], "FileNotFoundError");
    assert_eq!(total(&st)?, 4400030);
    st.sync(&[alias, outside], &[], true)?;
    assert_eq!(st.sources()?.len(), 2);
    Ok(())
}

#[test]
fn missing_and_invalid_profiles_keep_their_own_last_good_snapshot() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned(), tmp.path().to_owned()];
    let db = source(tmp.path())?;
    let alt = tmp.path().join("profiles/second");
    fs::create_dir_all(&alt)?;
    fs::create_dir(tmp.path().join("profiles/alias"))?;
    fs::hard_link(
        tmp.path().join("state.db"),
        tmp.path().join("profiles/alias/state.db"),
    )?;
    let secondary = Connection::open(alt.join("state.db"))?;
    secondary.execute_batch("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens); INSERT INTO sessions VALUES('abc',100,6,9);")?;
    drop(secondary);
    let mut st = Store::open(&tmp.path().join("private"))?;
    st.sync(&roots, &[], false)?;
    assert_eq!(st.sources()?.len(), 2);
    assert_eq!(total(&st)?, 4400045);
    let old = st.rows()?;
    let main = old.iter().find(|r| r["legacy"] == false).unwrap();
    let other = old.iter().find(|r| r["legacy"] == true).unwrap();
    assert_ne!(other["sid"], main["sid"]);
    assert!(other["profile"].as_str().unwrap().starts_with("second · "));
    fs::rename(alt.join("state.db"), alt.join("hidden"))?;
    db.execute_batch("UPDATE schema_version SET version=99; DELETE FROM sessions;")?;
    st.sync(&roots, &[], true)?;
    assert_eq!(st.rows()?, old);
    let errors = st
        .sources()?
        .into_iter()
        .map(|s| s["error"].clone())
        .collect::<Vec<Value>>();
    assert!(errors.contains(&json!("FileNotFoundError")) && errors.contains(&json!("ValueError")));
    let audit = st.audit()?;
    st.sync(&roots, &[], false)?;
    assert_eq!(st.audit()?, audit);
    db.execute_batch("UPDATE schema_version SET version=35; INSERT INTO sessions(id,started_at) VALUES('abc',NULL);")?;
    st.sync(&roots, &[], true)?;
    assert_eq!(st.rows()?, old);
    fs::rename(alt.join("hidden"), alt.join("state.db"))?;
    db.execute_batch("DELETE FROM sessions;")?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 15);
    assert!(st.sources()?.iter().all(|s| s["error"].is_null()));
    Ok(())
}

#[test]
fn journal_overlap_revision_gap_and_new_rules() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = source(tmp.path())?;
    db.execute_batch(
        "CREATE TABLE sessions_change_journal(revision INTEGER PRIMARY KEY,session_id TEXT);
    INSERT INTO sessions_change_journal VALUES(1,'abc');
    INSERT INTO sessions(id,started_at,input_tokens,output_tokens) VALUES('keep',120,5,0);",
    )?;
    let mut st = Store::open(&tmp.path().join("private"))?;
    st.sync(&roots, &[], false)?;
    let previous = st.sources()?[0].clone();
    assert_eq!(previous["revision"], 1);
    db.execute(
        "UPDATE session_model_usage SET input_tokens=27,last_seen=? WHERE task='compression'",
        [previous["synced"].as_f64().unwrap() - 30.0],
    )?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 4400042);
    assert_eq!(st.sources()?[0]["reconciled"], previous["reconciled"]);
    assert_eq!(st.audit()?[0]["action"], "sync");
    db.execute_batch("DELETE FROM sessions WHERE id='keep';INSERT INTO sessions_change_journal VALUES(2,'keep');")?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 4400037);
    let rules = [json!({"path":"/private/NEVER-COPY","name":"named"})];
    st.sync(&roots, &rules, false)?;
    assert!(
        st.rows()?
            .iter()
            .all(|r| r["project"] == "named" && r["via"] == "rule")
    );
    db.execute_batch("DELETE FROM sessions_change_journal; INSERT INTO sessions_change_journal VALUES(8,'gone'); DELETE FROM sessions;")?;
    st.sync(&roots, &rules, false)?;
    assert!(st.rows()?.is_empty());
    assert_eq!(st.sources()?[0]["revision"], 8);
    assert_eq!(st.audit()?[0]["action"], "reconcile");
    Ok(())
}

#[test]
fn event_reader_scopes_records_and_skips_malformed_or_linked_files() -> Result<()> {
    let tmp = tempdir()?;
    let _db = source(tmp.path())?;
    let mut st = Store::open(&tmp.path().join("private"))?;
    st.sync(&[tmp.path().to_owned()], &[], false)?;
    let src = st.sources()?[0]["src"].as_str().unwrap().to_owned();
    let name = "hermes-analytics-events";
    let dir = tmp
        .path()
        .join("plugin-data")
        .join(format!("agent-plugin-{name}-{}", &hash(name)[..8]));
    fs::create_dir_all(&dir)?;
    let path = dir.join("events.jsonl");
    let sid = hash("abc");
    let key = hash("turn");
    let start = json!([sid, key, "start", 100.125]);
    let stop = json!([sid, key, "stop", 101]);
    fs::write(
        &path,
        format!(
            "bad\n{start}\n{}{start}\n[\"/hidden/path\",\"k\",\"start\",1]\n[\"s\",\"k\",\"stop\",0]\n[\"s\",\"k\",\"other\",5]\n{stop}",
            " ".repeat(300)
        ),
    )?;
    let expected = |kind: &str, time: Value| json!({"sid":format!("{src}:{sid}"),"key":format!("{src}:{key}"),"kind":kind,"time":time});
    assert_eq!(
        st.events()?,
        vec![
            expected("start", json!(100.125)),
            expected("stop", json!(101))
        ]
    );
    fs::rename(&path, dir.join("other"))?;
    std::os::unix::fs::symlink("other", &path)?;
    assert!(st.events()?.is_empty());
    Ok(())
}

#[test]
fn legacy_numeric_identifiers_and_project_precedence() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = Connection::open(tmp.path().join("state.db"))?;
    db.execute_batch(r#"CREATE TABLE sessions(id INTEGER,started_at REAL,input_tokens INTEGER,output_tokens INTEGER,
        project_id INTEGER,cwd TEXT,git_repo_root TEXT,parent_session_id INTEGER,model_config TEXT);
        INSERT INTO sessions VALUES(17,100,6,9,42,'/synthetic/cwd','/synthetic/repo',15,'{"_reset_from":15}');"#)?;
    let mut st = Store::open(&tmp.path().join("state"))?;
    st.sync(&roots, &[json!({"path":"/synthetic","name":"rule"})], false)?;
    assert_eq!(total(&st)?, 15);
    let r = &st.rows()?[0];
    assert_eq!(r["project"], "42");
    assert_eq!(r["via"], "explicit");
    assert_eq!(r["kind"], 2);
    assert!(r["sid"].as_str().unwrap().ends_with(&hash("17")));
    assert!(r["parent"].as_str().unwrap().ends_with(&hash("15")));
    db.execute_batch("UPDATE sessions SET project_id=NULL;")?;
    st.sync(&roots, &[], true)?;
    assert_eq!(st.rows()?[0]["via"], "git_repo_root");
    Ok(())
}

#[test]
fn path_shaped_identifiers_are_not_exported() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = source(tmp.path())?;
    db.execute_batch(
        "ALTER TABLE sessions ADD COLUMN project_id TEXT;
        UPDATE sessions SET project_id='/private/NEVER-COPY/alpha',source='/private/NEVER-COPY';
        UPDATE session_model_usage SET model='/private/NEVER-COPY/model' WHERE task='compression';",
    )?;
    let state = tmp.path().join("state");
    let mut st = Store::open(&state)?;
    st.sync(&roots, &[], true)?;
    assert_eq!(total(&st)?, 4400030);
    assert!(!json!(st.rows()?).to_string().contains("NEVER-COPY"));
    assert!(
        !String::from_utf8_lossy(&fs::read(state.join("history.sqlite"))?).contains("NEVER-COPY")
    );
    Ok(())
}

#[test]
fn wal_stamp_follows_resolved_database_name() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = Connection::open(tmp.path().join("renamed.sqlite"))?;
    db.execute_batch("PRAGMA journal_mode=wal; CREATE TABLE sessions(id,started_at,input_tokens,output_tokens); INSERT INTO sessions VALUES('abc',100,6,9);")?;
    std::os::unix::fs::symlink("renamed.sqlite", tmp.path().join("state.db"))?;
    let mut st = Store::open(&tmp.path().join("state"))?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 15);
    db.execute_batch("UPDATE sessions SET input_tokens=7;")?;
    st.sync(&roots, &[], false)?;
    assert_eq!(total(&st)?, 16);
    Ok(())
}

#[test]
fn oversized_new_record_preserves_the_previous_snapshot() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = source(tmp.path())?;
    let mut store = Store::open(&tmp.path().join("store"))?;
    store.sync(&roots, &[], true)?;
    let original = store.rows()?;
    for sql in [
        "UPDATE sessions SET source=printf('%65536s','a')",
        "UPDATE session_model_usage SET model=printf('%65536s','b') WHERE task=''",
    ] {
        db.execute(sql, [])?;
        store.sync(&roots, &[], true)?;
        assert_eq!(store.sources()?[0]["error"], "ValueError");
        assert_eq!(store.rows()?, original);
        db.execute_batch("UPDATE sessions SET source='desktop'")?;
    }
    Ok(())
}

#[test]
fn invalid_measurements_do_not_replace_history_or_expose_raw_values() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let db = source(tmp.path())?;
    let mut st = Store::open(&tmp.path().join("state"))?;
    st.sync(&roots, &[], false)?;
    let old = st.rows()?;
    for assignment in [
        "estimated_cost_usd=1e-40",
        "first_seen='/NEVER-COPY'",
        "last_seen=4102444800",
        "reasoning_tokens=-3",
        "estimated_cost_usd='/NEVER-COPY'",
    ] {
        db.execute_batch(&format!(
            "UPDATE session_model_usage SET {assignment} WHERE task='';"
        ))?;
        st.sync(&roots, &[], true)?;
        assert_eq!(st.sources()?[0]["error"], "ValueError");
        assert_eq!(st.rows()?, old);
        db.execute_batch("UPDATE session_model_usage SET first_seen=100,last_seen=110,reasoning_tokens=50000,estimated_cost_usd=1.3 WHERE task='';")?;
        st.sync(&roots, &[], true)?;
        assert!(st.sources()?[0]["error"].is_null());
    }
    Ok(())
}

#[test]
fn observation_array_is_not_limited_like_a_fixed_record() -> Result<()> {
    let tmp = tempdir()?;
    let db = Connection::open(tmp.path().join("state.db"))?;
    db.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
        INSERT INTO sessions VALUES('abc',100,6,9);",
    )?;
    let state = tmp.path().join("store");
    let mut store = Store::open(&state)?;
    store.sync(&[tmp.path().to_owned()], &[], true)?;
    let cache = Connection::open(state.join("history.sqlite"))?;
    let first: String = cache.query_row("SELECT pieces FROM series", [], |r| r.get(0))?;
    let piece = &first[1..first.len() - 1];
    let many = format!("[{}]", vec![piece; 512].join(","));
    assert!(many.len() > 65536);
    cache.execute(
        "UPDATE series SET pieces=?,snapshot=json_set(snapshot,
         '$.uncached',6*512,'$.output',9*512,'$.total',15*512)",
        [many],
    )?;
    assert_eq!(store.rows()?.len(), 512);
    assert_eq!(total(&store)?, 15 * 512);
    let copy = tmp.path().join("copy");
    hermes_analytics::migration::copy(&state, &copy)?;
    assert_eq!(Store::open(&copy)?.rows()?, store.rows()?);
    Ok(())
}

#[test]
fn inconsistent_parts_cannot_be_reused_or_extended() -> Result<()> {
    let dir = tempdir()?;
    let roots = [dir.path().to_owned()];
    let db = Connection::open(dir.path().join("state.db"))?;
    db.execute_batch(
        "CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);
         INSERT INTO sessions VALUES('test',100,7,0);",
    )?;
    let state = dir.path().join("store");
    let mut store = Store::open(&state)?;
    store.sync(&roots, &[], true)?;
    let history = Connection::open(state.join("history.sqlite"))?;
    history.execute("UPDATE series SET pieces='[]'", [])?;
    for n in [7, 10, 5] {
        db.execute("UPDATE sessions SET input_tokens=?", [n])?;
        store.sync(&roots, &[], true)?;
        assert_eq!(store.sources()?[0]["error"], "ValueError");
        assert!(store.rows().is_err());
        let stored: (i64, String) = history.query_row(
            "SELECT json_extract(snapshot,'$.total'),pieces FROM series",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(stored, (7, "[]".to_owned()));
    }
    Ok(())
}

#[test]
fn existing_v1_pieces_survive_refresh_and_receive_decimal_deltas() -> Result<()> {
    let tmp = tempdir()?;
    let roots = [tmp.path().to_owned()];
    let raw = tmp.path().join("state.db");
    let db = Connection::open(&raw)?;
    db.execute_batch("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens,cost_status,actual_cost_usd);
        INSERT INTO sessions VALUES('abc',100,6,9,'actual',0.0000001);")?;
    let src = hash(raw.canonicalize()?.to_str().unwrap());
    let sid = hash("abc");
    let series = hash(r#"["?", "?:e3b0c44298", "?", "main"]"#);
    let state = tmp.path().join("state");
    fs::create_dir(&state)?;
    let old = Connection::open(state.join("history.sqlite"))?;
    old.execute_batch("
BEGIN;
CREATE TABLE sources(src TEXT PRIMARY KEY,profile TEXT,version INT,synced REAL,reconciled REAL,revision INT,error TEXT);
CREATE TABLE sessions(src TEXT,sid TEXT,meta TEXT,PRIMARY KEY(src,sid));
CREATE TABLE series(src TEXT,sid TEXT,series TEXT,snapshot TEXT,pieces TEXT,PRIMARY KEY(src,sid,series),
 FOREIGN KEY(src,sid) REFERENCES sessions ON DELETE CASCADE);
CREATE TABLE audit(at REAL,action TEXT,status TEXT,changes INTEGER);
PRAGMA user_version=1;
COMMIT;
")?;
    old.execute(
        "INSERT INTO sources VALUES(?,?,0,110,110,NULL,NULL)",
        rusqlite::params![src, format!("default · {}", &src[..6])],
    )?;
    let meta = r#"{"source": "?", "start": 100, "end": null, "reason": null, "parent": "", "kind": 0, "tools": null, "project": "?", "via": "unknown", "legacy": true}"#;
    old.execute(
        "INSERT INTO sessions VALUES(?,?,?)",
        rusqlite::params![src, sid, meta],
    )?;
    let snapshot = r#"{"provider": "?", "route": "?:e3b0c44298", "mode": "?", "model": "?", "task": "main", "origin": "aggregate", "time": 100, "first": null, "timing": "estimated", "actual": 1e-07, "estimate": null, "uncached": 6, "output": 9, "read": 0, "write": 0, "reasoning": 0, "calls": 0, "total": 15}"#;
    let pieces = r#"[{"uncached": 5, "output": 9, "read": 0, "write": 0, "reasoning": 0, "calls": 0, "total": 14, "actual": 0.0, "estimate": null, "time": 100, "timing": "estimated"}, {"time": 110, "timing": "observed", "uncached": 1, "output": 0, "read": 0, "write": 0, "reasoning": 0, "calls": 0, "total": 1, "actual": "1E-7", "estimate": null}]"#;
    old.execute(
        "INSERT INTO series VALUES(?,?,?,?,?)",
        rusqlite::params![src, sid, series, snapshot, pieces],
    )?;
    let mut st = Store::open(&state)?;
    let before = st.rows()?;
    assert_eq!(before.len(), 2);
    st.sync(&roots, &[], true)?;
    assert_eq!(st.rows()?, before);
    assert!(st.audit()?.is_empty());
    db.execute_batch("UPDATE sessions SET input_tokens=7,actual_cost_usd=0.0000002;")?;
    st.sync(&roots, &[], true)?;
    let rows = st.rows()?;
    assert_eq!(rows[..2], before);
    assert_eq!(rows[2]["actual"], "1E-7");
    assert_eq!(rows[2]["series"], series);
    assert_eq!(total(&st)?, 16);
    Ok(())
}
#[test]
fn tasks_colliding_after_normalization_are_counted_once_regardless_of_order() -> Result<()> {
    for reverse in [false, true] {
        let tmp = tempdir()?;
        let db = Connection::open(tmp.path().join("state.db"))?;
        db.execute_batch("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens); INSERT INTO sessions VALUES('a',100,140,0);
 CREATE TABLE session_model_usage(session_id,model,billing_provider,task,input_tokens,output_tokens,api_call_count,first_seen,last_seen);")?;
        let mut rows = [("", 100), ("main", 40)];
        if reverse {
            rows.reverse();
        }
        for (task, n) in rows {
            db.execute(
                "INSERT INTO session_model_usage VALUES('a','m','v',?,?,0,1,100,100)",
                (task, n),
            )?;
        }
        let roots = [tmp.path().to_owned()];
        let mut st = Store::open(&tmp.path().join("state"))?;
        for _ in 0..2 {
            st.sync(&roots, &[], true)?;
            assert_eq!(total(&st)?, 140);
        }
        db.execute_batch("UPDATE session_model_usage SET input_tokens=50,last_seen=110 WHERE task='main';UPDATE sessions SET input_tokens=150;")?;
        for _ in 0..2 {
            st.sync(&roots, &[], true)?;
            assert_eq!(total(&st)?, 150);
            assert!(
                st.rows()?
                    .iter()
                    .any(|v| v["total"] == 10 && v["timing"] == "observed")
            );
        }
    }
    Ok(())
}

#[test]
fn reject_unrepresentable_amount_on_first_observation() -> Result<()> {
    let tmp = tempdir()?;
    let db = source(tmp.path())?;
    let mut st = Store::open(&tmp.path().join("state"))?;
    db.execute_batch(
        "UPDATE session_model_usage SET actual_cost_usd=1e-40,cost_status='actual' WHERE task='';",
    )?;
    st.sync(&[tmp.path().to_owned()], &[], true)?;
    assert_eq!(st.sources()?[0]["error"], "ValueError");
    assert!(st.rows()?.is_empty());
    Ok(())
}
#[test]
fn merged_series_preserves_independent_partial_amounts_in_both_orders() -> Result<()> {
    use hermes_analytics::report::{Snapshot, build};
    for reverse in [false, true] {
        let tmp = tempdir()?;
        let db = Connection::open(tmp.path().join("state.db"))?;
        db.execute_batch("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens); INSERT INTO sessions VALUES('a',100,140,0);
 CREATE TABLE session_model_usage(session_id,model,billing_provider,task,input_tokens,output_tokens,api_call_count,first_seen,last_seen,cost_status,actual_cost_usd,estimated_cost_usd);")?;
        let mut rows = [
            ("", 100, "actual", Some("0.15"), None),
            ("main", 40, "estimated", None, Some("0.031")),
        ];
        if reverse {
            rows.reverse();
        }
        for row in rows {
            db.execute(
                "INSERT INTO session_model_usage VALUES('a','m','v',?,?,0,1,100,100,?,?,?)",
                row,
            )?;
        }
        let roots = [tmp.path().to_owned()];
        let mut st = Store::open(&tmp.path().join("state"))?;
        for (i, cost) in ["0.15", "0.15", "0.2", "0.2"].iter().enumerate() {
            if i == 2 {
                db.execute_batch("UPDATE session_model_usage SET actual_cost_usd='0.2',input_tokens=105,last_seen=110 WHERE task='';UPDATE sessions SET input_tokens=145;")?;
            }
            st.sync(&roots, &[], true)?;
            let snapshot = Snapshot {
                config: json!({"timezone":"UTC","period":"all"}),
                rows: st.rows()?,
                sources: st.sources()?,
                ..Default::default()
            };
            let v = build(&snapshot, "summary", &Default::default(), 1780090000.)?;
            assert_eq!(v["summary"]["actual"], *cost);
            assert_eq!(v["summary"]["estimate"], "0.031");
            assert_eq!(v["quality"]["actual"], "partial");
        }
    }
    Ok(())
}
