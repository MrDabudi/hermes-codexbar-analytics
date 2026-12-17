use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hermes_analytics::access::Trust;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use rand::rngs::OsRng;
use serde_json::Value;
const ORIGIN: &str = "http://127.0.0.1:19579";
fn key() -> (SigningKey, String) {
    let secret = SigningKey::random(&mut OsRng);
    let public = B64.encode(secret.verifying_key().to_encoded_point(false).as_bytes());
    (secret, public)
}
fn sign(k: &SigningKey, c: &Value) -> String {
    let data = B64.decode(c["challenge"].as_str().unwrap()).unwrap();
    let sig: Signature = k.sign(&data);
    B64.encode(sig.to_bytes())
}
#[test]
fn confirm_once_reopen_and_revoke() {
    let tmp = tempfile::tempdir().unwrap();
    let (k, pk) = key();
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert!(t.start(&pk, "login", 1).is_err());
    let c = t.start(&pk, "enroll", 2).unwrap();
    let sig = sign(&k, &c);
    assert!(!c["phrase"].as_str().unwrap().is_empty());
    let proof = t.verify(c["id"].as_str().unwrap(), &sig, 3).unwrap();
    assert_eq!(proof.phrase(), Some(c["phrase"].as_str().unwrap()));
    assert!(t.verify(c["id"].as_str().unwrap(), &sig, 4).is_err());
    let session = t.accept(proof, true, 5).unwrap();
    let token = session["token"].as_str().unwrap();
    let id = session["deviceId"].as_str().unwrap();
    assert_eq!(t.authorize(token, 6).as_deref(), Some(id));
    assert!(t.authorize(token, 1000).is_none());
    drop(t);
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert!(t.authorize(token, 6).is_none());
    let c = t.start(&pk, "login", 10000000).unwrap();
    let proof = t
        .verify(c["id"].as_str().unwrap(), &sign(&k, &c), 10000001)
        .unwrap();
    assert!(proof.phrase().is_none());
    let s = t.accept(proof, false, 10000002).unwrap();
    let tok = s["token"].as_str().unwrap();
    assert_eq!(t.authorize(tok, 10000003).as_deref(), Some(id));
    assert_eq!(t.devices().unwrap().len(), 1);
    let pending = t.start(&pk, "login", 10000004).unwrap();
    let proof = t
        .verify(
            pending["id"].as_str().unwrap(),
            &sign(&k, &pending),
            10000005,
        )
        .unwrap();
    t.revoke(id).unwrap();
    assert!(t.accept(proof, false, 10000006).is_err());
    assert!(t.authorize(tok, 10000007).is_none());
    drop(t);
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert!(t.start(&pk, "login", 10000008).is_err());
    assert!(t.devices().unwrap().is_empty());
}
#[test]
fn unknown_key_cancel_expiry_and_concurrency_fail_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let (k, pk) = key();
    let (wrong, _) = key();
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert!(t.start("foo", "enroll", 1).is_err());
    assert!(t.start(&pk, "admin", 2).is_err());
    let c = t.start(&pk, "enroll", 10).unwrap();
    assert!(t.start(&pk, "enroll", 11).is_err());
    let id = c["id"].as_str().unwrap();
    assert!(t.verify(id, &sign(&wrong, &c), 12).is_err());
    assert!(t.verify(id, &sign(&k, &c), 13).is_err());
    let c = t.start(&pk, "enroll", 100).unwrap();
    assert!(
        t.verify(c["id"].as_str().unwrap(), &sign(&k, &c), 161)
            .is_err()
    );
    let c = t.start(&pk, "enroll", 200).unwrap();
    let proof = t
        .verify(c["id"].as_str().unwrap(), &sign(&k, &c), 201)
        .unwrap();
    assert!(t.start(&pk, "enroll", 202).is_err());
    assert!(t.accept(proof, false, 203).is_err());
    assert!(t.devices().unwrap().is_empty());
    let c = t.start(&pk, "enroll", 300).unwrap();
    let proof = t
        .verify(c["id"].as_str().unwrap(), &sign(&k, &c), 301)
        .unwrap();
    assert!(t.accept(proof, true, 361).is_err());
    assert!(t.devices().unwrap().is_empty());
}
#[test]
fn trust_and_its_audit_commit_together() {
    let tmp = tempfile::tempdir().unwrap();
    let (k, pk) = key();
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    let db = rusqlite::Connection::open(tmp.path().join("browser-trust.sqlite")).unwrap();
    let fault = "CREATE TRIGGER broken BEFORE INSERT ON access_audit BEGIN SELECT RAISE(ABORT,'test'); END;";
    let proof = |t: &mut Trust, n| {
        let c = t.start(&pk, "enroll", n).unwrap();
        t.verify(c["id"].as_str().unwrap(), &sign(&k, &c), n + 1)
            .unwrap()
    };
    db.execute_batch(fault).unwrap();
    let p = proof(&mut t, 100);
    assert!(t.accept(p, true, 102).is_err());
    drop(t);
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert!(t.devices().unwrap().is_empty());
    db.execute_batch("DROP TRIGGER broken").unwrap();
    let p = proof(&mut t, 200);
    let v = t.accept(p, true, 202).unwrap();
    let id = v["deviceId"].as_str().unwrap();
    db.execute_batch(fault).unwrap();
    assert!(t.revoke(id).is_err());
    drop(t);
    let mut t = Trust::open(tmp.path(), ORIGIN).unwrap();
    assert_eq!(t.devices().unwrap().len(), 1);
    db.execute_batch("DROP TRIGGER broken").unwrap();
    t.revoke(id).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM access_audit", [], |r| r
            .get::<_, usize>(0))
            .unwrap(),
        2
    );
}
