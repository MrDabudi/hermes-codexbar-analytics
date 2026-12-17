//! Доверие привязано к профилю браузера. macOS подтверждает только новый ключ.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::Path};

const TTL: i64 = 60;
const SESSION: i64 = 900;
fn random() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    B64.encode(bytes)
}
fn identifier(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}
struct Pending {
    pk: String,
    message: Vec<u8>,
    phrase: Option<String>,
    device: Option<String>,
    until: i64,
}
pub struct Proof {
    request: String,
    inner: Pending,
    instance: String,
}
impl Proof {
    pub fn phrase(&self) -> Option<&str> {
        self.inner.phrase.as_deref()
    }
}
struct Grant {
    device: String,
    expires: i64,
}
pub struct Trust {
    db: Connection,
    origin: String,
    instance: String,
    pending: HashMap<String, Pending>,
    confirming: Option<(String, i64)>,
    grants: HashMap<[u8; 32], Grant>,
}
impl Trust {
    pub fn open(state: &Path, origin: &str) -> Result<Self> {
        let path = state.join("browser-trust.sqlite");
        if !path.try_exists()? {
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
        }
        let meta = path.symlink_metadata()?;
        use std::os::unix::fs::MetadataExt;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && meta.mode() & 0o077 == 0
                && meta.uid() == state.metadata()?.uid(),
            "insecure trust storage"
        );
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS trusted(id TEXT PRIMARY KEY,origin TEXT NOT NULL,public TEXT NOT NULL,created INTEGER NOT NULL,last INTEGER NOT NULL,UNIQUE(origin,public)); CREATE TABLE IF NOT EXISTS access_audit(at INTEGER NOT NULL,action TEXT NOT NULL);")?;
        Ok(Self {
            db,
            origin: origin.into(),
            instance: random(),
            pending: HashMap::new(),
            confirming: None,
            grants: HashMap::new(),
        })
    }
    fn existing(&self, pk: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT id FROM trusted WHERE public=? AND origin=?",
                params![pk, self.origin],
                |r| r.get(0),
            )
            .optional()?)
    }
    fn prune(&mut self, now: i64) {
        self.pending.retain(|_, p| p.until > now);
        self.grants.retain(|_, g| g.expires > now);
        if self
            .confirming
            .as_ref()
            .is_some_and(|(_, until)| *until <= now)
        {
            self.confirming = None;
        }
    }
    pub fn start(&mut self, pk: &str, purpose: &str, now: i64) -> Result<Value> {
        self.prune(now);
        ensure!(
            self.pending.len() < 128 && pk.len() == 87,
            "invalid request"
        );
        let key = B64.decode(pk)?;
        ensure!(
            key.len() == 65 && key[0] == 4 && B64.encode(&key) == pk,
            "invalid key"
        );
        VerifyingKey::from_sec1_bytes(&key)?;
        let device = self.existing(pk)?;
        let phrase = match purpose {
            "login" => {
                ensure!(device.is_some(), "untrusted");
                None
            }
            "enroll" => {
                ensure!(
                    device.is_none()
                        && self.confirming.is_none()
                        && !self.pending.values().any(|v| v.phrase.is_some()),
                    "cannot enroll"
                );
                let mut b = [0u8; 6];
                OsRng.fill_bytes(&mut b);
                let h = hex::encode_upper(b);
                Some(format!("{}-{}-{}", &h[..4], &h[4..8], &h[8..]))
            }
            _ => anyhow::bail!("purpose"),
        };
        let id = random();
        let until = now + TTL;
        let message = serde_json::to_vec(&json!([
            "HA2",
            self.instance,
            self.origin,
            purpose,
            id,
            pk,
            until,
            phrase
        ]))?;
        let out = json!({"id":id,"challenge":B64.encode(&message),"phrase":phrase.as_deref().unwrap_or("")});
        self.pending.insert(
            id,
            Pending {
                pk: pk.into(),
                message,
                phrase,
                device,
                until,
            },
        );
        Ok(out)
    }
    pub fn verify(&mut self, id: &str, signature: &str, now: i64) -> Result<Proof> {
        self.prune(now);
        let inner = self
            .pending
            .remove(id)
            .context("unknown or expired challenge")?;
        ensure!(signature.len() == 86, "signature length");
        let key = VerifyingKey::from_sec1_bytes(&B64.decode(&inner.pk)?)?;
        key.verify(
            &inner.message,
            &Signature::from_slice(&B64.decode(signature)?)?,
        )?;
        if inner.phrase.is_some() {
            ensure!(self.confirming.is_none(), "busy");
            self.confirming = Some((id.into(), inner.until));
        }
        Ok(Proof {
            request: id.into(),
            inner,
            instance: self.instance.clone(),
        })
    }
    /// `approved` поступает только от нативной проверки, никогда из HTTP-запроса.
    pub fn accept(&mut self, p: Proof, approved: bool, now: i64) -> Result<Value> {
        self.prune(now);
        ensure!(
            p.instance == self.instance && p.inner.until > now && self.grants.len() < 512,
            "expired"
        );
        let device = if p.inner.phrase.is_some() {
            ensure!(
                self.confirming
                    .as_ref()
                    .is_some_and(|(id, _)| id == &p.request),
                "cancelled"
            );
            self.confirming = None;
            ensure!(approved, "denied");
            let id = random();
            let tx = self.db.transaction()?;
            tx.execute(
                "INSERT INTO trusted(id,origin,public,created,last) VALUES(?,?,?,?,?)",
                params![id, self.origin, p.inner.pk, now, now],
            )?;
            tx.execute("INSERT INTO access_audit VALUES(?,'enroll')", [now])?;
            tx.commit()?;
            id
        } else {
            let id = p.inner.device.context("missing device")?;
            ensure!(
                self.db.execute(
                    "UPDATE trusted SET last=? WHERE id=? AND origin=? AND public=?",
                    params![now, id, self.origin, p.inner.pk]
                )? == 1,
                "revoked"
            );
            id
        };
        let token = random();
        self.grants.insert(
            identifier(&token),
            Grant {
                device: device.clone(),
                expires: now + SESSION,
            },
        );
        Ok(json!({"token":token,"expiresIn":SESSION,"deviceId":device}))
    }
    pub fn authorize(&mut self, token: &str, now: i64) -> Option<String> {
        self.prune(now);
        let grant = self.grants.get(&identifier(token))?;
        self.db
            .query_row(
                "SELECT id FROM trusted WHERE id=? AND origin=?",
                params![grant.device, self.origin],
                |r| r.get(0),
            )
            .ok()
    }
    pub fn devices(&self) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,created,last FROM trusted WHERE origin=? ORDER BY created,id")?;
        Ok(stmt.query_map([&self.origin],|r|Ok(json!({"id":r.get::<_,String>(0)?,"created":r.get::<_,i64>(1)?,"last":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn audit(&self) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare("SELECT at,action FROM access_audit ORDER BY rowid DESC LIMIT 80")?;
        Ok(stmt
            .query_map([], |r| {
                Ok(json!({"at":r.get::<_,i64>(0)?,"action":r.get::<_,String>(1)?,"status":"ok"}))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn revoke(&mut self, id: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        ensure!(
            tx.execute(
                "DELETE FROM trusted WHERE id=? AND origin=?",
                params![id, self.origin]
            )? == 1,
            "not found"
        );
        tx.execute("INSERT INTO access_audit VALUES(unixepoch(),'revoke')", [])?;
        tx.commit()?;
        self.grants.retain(|_, v| v.device != id);
        self.pending.retain(|_, v| v.device.as_deref() != Some(id));
        Ok(())
    }
}
