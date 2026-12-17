//! Реальный процесс с новой приватной папкой, без дисплея и настроенных браузеров.
use rusqlite::Connection;
use std::{fs, path::Path, process::Command};

fn sample(root: &Path) {
    fs::create_dir(root).unwrap();
    let db = Connection::open(root.join("state.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT, billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER);
         INSERT INTO sessions VALUES('one', 'cli', unixepoch()-2, 'new-model', 'unknown-provider', 120, 5);
         CREATE TABLE messages(content TEXT); INSERT INTO messages VALUES('NEVER-LOG-THIS');",
    ).unwrap();
}
fn report(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hermes-analytics"));
    cmd.env_clear()
        .env("HOME", home)
        .current_dir(home)
        .args(["--report", "--state", "analytics", "--root"])
        .arg(home.join("input"));
    cmd
}

#[test]
fn first_report_without_http_web_or_credentials() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    sample(&dir.join("input"));
    let db = dir.join("input/state.db");
    let before = fs::read(&db).unwrap();
    let out = report(dir)
        .args(["--period", "all", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["summary"]["total"], 125);
    assert_eq!(v["period"], "all");
    assert_eq!(v["summary"]["priced"], 0);
    assert!(v["summary"]["api"].is_null());
    assert_eq!(v["quality"]["api"], "unknown");
    assert!(v["updated"].is_string());
    assert!(!v.to_string().contains("NEVER-LOG-THIS"));
    assert!(!dir.join("analytics/card").exists());
    let out = report(dir).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("125") && text.contains("API") && text.contains("нет оценки"));
    assert!(!text.contains("http://") && !text.contains("NEVER-LOG-THIS"));
    assert_eq!(before, fs::read(db).unwrap());
}

#[test]
fn no_data_and_invalid_option_are_not_reports() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    for args in [
        ["--period", "forever"],
        ["--port", "23456"],
        ["--import-v1", "old"],
    ] {
        let output = report(dir).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!dir.join("analytics").exists());
    }
    let output = report(dir).arg("--json").output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--root"));
}

#[test]
fn refuse_an_unsafe_or_live_state() {
    use fs2::FileExt;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    sample(&dir.join("input"));
    let state = dir.join("analytics");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!report(dir).output().unwrap().status.success());
    assert!(!state.join("history.sqlite").exists());
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let path = state.join("v2.lock");
    let lock = fs::File::create(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    lock.try_lock_exclusive().unwrap();
    let out = report(dir).output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!state.join("history.sqlite").exists());
    drop(lock);
    assert!(report(dir).output().unwrap().status.success());
}

#[test]
fn stale_coverage_and_costs_are_preserved() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    sample(&dir.join("input"));
    let state = dir.join("analytics");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let settings = state.join("settings.json");
    let cfg = serde_json::json!({"language":"ru","timezone":"UTC","period":"30d","interval":45,"catalog_days":0,"roots":[],"projects":[],"subscriptions":[],"prices":[{"model":"new-model","provider":"unknown-provider","rates":["1","4",null,null],"start":"2020-01-01"}]});
    fs::write(&settings, cfg.to_string()).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
    for expected in ["exact", "stale"] {
        let out = report(dir)
            .args(["--json", "--prices", "current"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["summary"]["total"], 125);
        assert_eq!(v["summary"]["priced"], 125);
        assert_eq!(v["summary"]["api"], "0.00014");
        assert_eq!(v["period"], "30d");
        assert_eq!(v["quality"]["sources"], expected);
        if expected == "exact" {
            fs::rename(dir.join("input"), dir.join("offline")).unwrap();
        }
    }
}
