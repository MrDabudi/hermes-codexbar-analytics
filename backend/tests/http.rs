use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
#[test]
fn loopback_health_and_no_anonymous_data() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("source");
    std::fs::create_dir(&src).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hermes-analytics"))
        .args(["--port", "0", "--state"])
        .arg(tmp.path().join("private"))
        .arg("--root")
        .arg(src)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let host = line
            .trim()
            .strip_prefix("http://127.0.0.1:")
            .expect("explicit loopback URL");
        let port = host.parse::<u16>().unwrap();
        let get = |path: &str| {
            let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            write!(
                socket,
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut body = String::new();
            socket.read_to_string(&mut body).unwrap();
            body
        };
        let resp = get("/health");
        assert!(resp.starts_with("HTTP/1.1 200"));
        let val: serde_json::Value =
            serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(val["service"], "hermes-analytics");
        assert_eq!(val["schema"], 1);
        assert!(get("/api/v1/overview").starts_with("HTTP/1.1 401"));
        port
    }));
    let _ = child.kill();
    let _ = child.wait();
    let port = result.unwrap();
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}
#[test]
fn fixture_roots_do_not_expand_implicitly() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let normal = home.join(".hermes");
    let custom = home.join("custom");
    let extra = home.join("extra");
    for (root, n) in [(&normal, 10), (&custom, 20), (&extra, 40)] {
        fs::create_dir(root).unwrap();
        let db = rusqlite::Connection::open(root.join("state.db")).unwrap();
        db.execute_batch(&format!("CREATE TABLE sessions(id,started_at,input_tokens,output_tokens);INSERT INTO sessions VALUES('a',100,{n},0)")).unwrap();
    }
    for (index, envroot, explicit, expected) in [
        (0, false, false, 50),
        (1, true, false, 60),
        (2, true, true, 10),
    ] {
        let state = home.join(format!("test{index}"));
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let cfg = serde_json::json!({"language":"ru","timezone":"UTC","period":"all","interval":45,"catalog_days":0,"prices":[],"subscriptions":[],"projects":[],"roots":[extra]});
        let file = state.join("settings.json");
        fs::write(&file, cfg.to_string()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermes-analytics"));
        c.env_remove("HERMES_HOME")
            .env("HOME", home)
            .arg("--state")
            .arg(&state);
        if envroot {
            c.env("HERMES_HOME", &custom);
        }
        if explicit {
            c.arg("--root").arg(&normal);
        }
        let mut proc = c.stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(proc.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let _ = proc.kill();
        proc.wait().unwrap();
        assert!(!line.is_empty());
        let db = rusqlite::Connection::open(state.join("history.sqlite")).unwrap();
        let total = db
            .query_row(
                "SELECT SUM(json_extract(snapshot,'$.total')) FROM series",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(total, expected, "scope {index}");
    }
}
