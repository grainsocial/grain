//! Handle → DID → PDS, by atproto-client's resolver ([`Ctx::resolver`]),
//! what it finds kept on disk ([`Disk`]) so a warm lookup spends no round
//! trip on it, across processes as the command line runs.
//!
//! What grain adds to it: one PDS for everyone when [`Env::service`] names
//! one, an account its PDS said is gone looked up again ([`heard`]), and
//! the handles shown beside DIDs, kept only once verified ([`handle`]).
//!
//! [`Env::service`]: crate::env::Env::service

use crate::env::Ctx;
use crate::keys::now_secs;
use crate::store;
use anyhow::{Result, anyhow};
use atproto::did;
use atproto_client::identity::{Cache, Identity, fresh};
use atproto_client::xrpc::XrpcError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The DID of the server reached at `public_url`, an `https://` or
/// `http://` URL: the `did:web` of its host, as knotless-serve's and
/// grain-serve's are of their `--public-url`.
/// `https://grain.social` is `did:web:grain.social`.
pub fn service_did(public_url: &str) -> Result<String> {
    let url = public_url.trim_end_matches('/');
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| anyhow!("{public_url}: a public URL is http(s)://host[:port]"))?;
    did::web(host).map_err(|e| anyhow!("{public_url}: {e}"))
}

/// The account `authority`, a DID or a handle, names: on the PDS
/// [`crate::env::Env::service`] names, when it names one, else on the
/// one its document names.
pub async fn resolve(ctx: &Ctx, authority: &str) -> Result<Identity> {
    let Some(service) = &ctx.env.service else {
        return Ok(ctx.resolver.resolve(authority).await?);
    };
    let did = match authority.starts_with("did:") {
        true => authority.to_string(),
        false => ctx.resolver.resolve_handle(authority).await?,
    };
    let pds = service.clone();
    Ok(Identity { did, pds })
}

/// The PDS `did`'s document names as it reads now, if it may be asked.
pub async fn resolve_pds(ctx: &Ctx, did: &str) -> Result<String> {
    let doc = ctx.resolver.document_now(did).await?;
    Ok(atproto_client::identity::pds(did, &doc, ctx.env.guard())?)
}

/// A PDS that said an account is not there, as the one it left says once
/// it moves: the DID it named, if it named one, and when.
struct Gone {
    server: String,
    did: Option<String>,
    at: u64,
}

/// What PDSes said is not there, newest last, a few hundred at most.
static GONE: Mutex<Vec<Gone>> = Mutex::new(Vec::new());

/// Notes `refused`, from `server`, if it says an account is not there:
/// a document kept before then as naming that PDS is read again.
pub fn heard(server: &str, refused: &XrpcError) {
    let missing = matches!(
        refused.error.as_str(),
        "RepoNotFound" | "RepoDeactivated" | "AccountDeactivated"
    ) || refused.message.starts_with("Could not find repo");
    if !missing {
        return;
    }
    let did = refused
        .message
        .split_whitespace()
        .find(|w| w.starts_with("did:"));
    let mut gone = GONE.lock().unwrap();
    if gone.len() >= 256 {
        gone.remove(0);
    }
    gone.push(Gone {
        server: origin(server),
        did: did.map(str::to_string),
        at: now_secs(),
    });
}

/// Whether `doc`, `did`'s document kept `at`, names a PDS that has said
/// since that its account is not there.
fn gone(did: &str, doc: &Value, at: u64) -> bool {
    let Some(pds) = did::pds(doc) else {
        return false;
    };
    let server = origin(&pds);
    GONE.lock()
        .unwrap()
        .iter()
        .any(|g| g.server == server && g.at >= at && g.did.as_deref().is_none_or(|d| d == did))
}

/// `url`'s scheme, host and port, as a server is told apart.
fn origin(url: &str) -> String {
    reqwest::Url::parse(url).map_or_else(|_| url.to_string(), |u| u.origin().ascii_serialization())
}

/// Something kept, and when, in seconds since the epoch.
#[derive(Serialize, Deserialize)]
struct Kept<T> {
    at: u64,
    value: T,
}

type Kepts<T> = BTreeMap<String, Kept<T>>;

/// The resolver's [`Cache`] on disk, under the cache directory: DID
/// documents in `documents.json`, whose each handle is in
/// `handle-dids.json`, each taken as standing `kept_for`. A document
/// naming a PDS that has since said its account is not there ([`heard`])
/// is not.
pub struct Disk {
    dir: PathBuf,
    kept_for: Duration,
}

impl Disk {
    pub fn new(dir: PathBuf, kept_for: Duration) -> Disk {
        Disk { dir, kept_for }
    }

    fn documents(&self) -> PathBuf {
        self.dir.join("documents.json")
    }

    fn handles(&self) -> PathBuf {
        self.dir.join("handle-dids.json")
    }
}

/// `key`'s entry of the map at `path`, if fresh at `now`.
fn kept<T: serde::de::DeserializeOwned>(
    path: &Path,
    key: &str,
    now: u64,
    for_: Duration,
) -> Option<Kept<T>> {
    let mut map: Kepts<T> = store::read(path)?;
    let kept = map.remove(key)?;
    fresh(kept.at, now, for_).then_some(kept)
}

/// Keeps `value` as `key`'s at `now` in the map at `path`. A cache that
/// cannot be written only costs the next lookup.
fn keep<T: Serialize + serde::de::DeserializeOwned>(path: &Path, key: &str, value: T, now: u64) {
    let mut map: Kepts<T> = store::read(path).unwrap_or_default();
    map.insert(key.to_string(), Kept { at: now, value });
    let _ = store::write(path, &map, false);
}

/// Drops `key` from the map at `path`.
fn drop_from<T: Serialize + serde::de::DeserializeOwned>(path: &Path, key: &str) {
    if let Some(mut map) = store::read::<Kepts<T>>(path)
        && map.remove(key).is_some()
    {
        let _ = store::write(path, &map, false);
    }
}

impl Cache for Disk {
    fn document(&self, did: &str, now: u64) -> Option<Value> {
        let kept = kept::<Value>(&self.documents(), did, now, self.kept_for)?;
        (!gone(did, &kept.value, kept.at)).then_some(kept.value)
    }

    fn keep_document(&self, did: &str, doc: &Value, now: u64) {
        keep(&self.documents(), did, doc.clone(), now);
    }

    fn handle(&self, handle: &str, now: u64) -> Option<Option<String>> {
        let kept = kept::<Option<String>>(&self.handles(), handle, now, self.kept_for)?;
        Some(kept.value)
    }

    fn keep_handle(&self, handle: &str, did: Option<&str>, now: u64) {
        keep(&self.handles(), handle, did.map(str::to_string), now);
    }

    fn forget(&self, key: &str) {
        drop_from::<Value>(&self.documents(), key);
        drop_from::<Option<String>>(&self.handles(), key);
    }
}

/// Drops from the cache under `cache_dir` each document naming a PDS that
/// has said its account is not there, for a process ending on that error:
/// the next reads it again rather than wait out the cache.
pub fn forget_gone(cache_dir: &Path) {
    let path = cache_dir.join("documents.json");
    if let Some(mut cache) = store::read::<Kepts<Value>>(&path) {
        let before = cache.len();
        cache.retain(|did, kept| !gone(did, &kept.value, kept.at));
        if cache.len() < before {
            let _ = store::write(&path, &cache, false);
        }
    }
}

/// The handle `did` claims, if it resolves back to `did`; `None` when it
/// claims none, or one that does not, or it cannot be told now. Kept on
/// disk only once told, so a failure to look it up is asked again.
pub async fn handle(ctx: &Ctx, did: &str) -> Option<String> {
    let path = ctx.env.cache_dir.join("handles.json");
    let ttl = ctx.env.identity_ttl;
    if let Some(hit) = kept::<Option<String>>(&path, did, now_secs(), ttl) {
        return hit.value;
    }
    let handle = ctx.resolver.verified_handle(did).await.ok()?;
    keep(&path, did, handle.clone(), now_secs());
    handle
}

/// The handles of `dids` that have one, by DID.
pub async fn handles<'a>(
    ctx: &Ctx,
    dids: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, String> {
    let mut dids: Vec<&str> = dids.into_iter().collect();
    dids.sort();
    dids.dedup();
    let found = futures::future::join_all(dids.iter().map(|d| handle(ctx, d))).await;
    dids.into_iter()
        .zip(found)
        .filter_map(|(did, h)| Some((did.to_string(), h?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use serde_json::json;

    fn doc(did: &str, pds: &str) -> Value {
        json!({"id": did, "service": [{"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": pds}]})
    }

    #[test]
    fn an_account_gone_from_its_pds_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::new(dir.path().into(), Duration::from_secs(60));
        let now = now_secs();
        for (did, pds) in [
            ("did:plc:moved", "https://old.test/"),
            ("did:plc:stays", "https://old.test"),
            ("did:plc:other", "https://other.test"),
        ] {
            disk.keep_document(did, &doc(did, pds), now);
        }
        let kept = |did: &str| disk.document(did, now).is_some();
        assert!(kept("did:plc:moved"));
        // Past its time, it is not.
        assert!(disk.document("did:plc:moved", now + 60).is_none());

        let refused = |error: &str, message: &str| XrpcError {
            status: 400,
            error: error.into(),
            message: message.into(),
            reset: None,
            nsid: None,
        };
        // Neither another error nor another server's says anything of it.
        heard("https://old.test", &refused("InvalidRequest", "bad cursor"));
        heard("https://elsewhere.test", &refused("RepoNotFound", ""));
        assert!(kept("did:plc:moved"));
        heard(
            "https://old.test/xrpc/com.atproto.repo.listRecords",
            &refused("InvalidRequest", "Could not find repo: did:plc:moved"),
        );
        assert!(!kept("did:plc:moved"));
        assert!(kept("did:plc:stays"));
        forget_gone(dir.path());
        let left: Kepts<Value> = store::read(&dir.path().join("documents.json")).unwrap();
        assert_eq!(
            left.keys().collect::<Vec<_>>(),
            ["did:plc:other", "did:plc:stays"]
        );
        forget_gone(dir.path());
        // With no cache at all, there is nothing to drop.
        forget_gone(&dir.path().join("none"));

        // Naming no DID, it is every account kept as there.
        heard(
            "https://old.test",
            &refused("AccountDeactivated", "Account is deactivated"),
        );
        assert!(!kept("did:plc:stays"));
        assert!(kept("did:plc:other"));
        // A document naming no PDS is gone from none.
        disk.keep_document("did:plc:none", &json!({"id": "did:plc:none"}), now);
        assert!(kept("did:plc:none"));
        assert_eq!(origin("not a url"), "not a url");
        for _ in 0..300 {
            heard("https://many.test", &refused("RepoNotFound", ""));
        }
        assert_eq!(GONE.lock().unwrap().len(), 256);

        disk.keep_handle("alice.test", Some("did:plc:other"), now);
        disk.keep_handle("nobody.test", None, now);
        assert_eq!(
            disk.handle("alice.test", now),
            Some(Some("did:plc:other".into()))
        );
        assert_eq!(disk.handle("nobody.test", now), Some(None));
        assert_eq!(disk.handle("unasked.test", now), None);
        disk.forget("alice.test");
        disk.forget("did:plc:other");
        disk.forget("never.kept");
        assert_eq!(disk.handle("alice.test", now), None);
        assert!(!kept("did:plc:other"));
    }

    #[tokio::test]
    async fn one_pds_serves_everyone_when_named() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().to_str().unwrap().to_string();
        let ctx = Ctx::new(Env::from_vars(|k| match k {
            "GRAIN_CACHE_DIR" => Some(cache_dir.clone()),
            "GRAIN_SERVICE" => Some("http://pds.test".into()),
            "GRAIN_HANDLE_RESOLVER" => Some("http://127.0.0.1:1".into()),
            _ => None,
        }));
        let id = resolve(&ctx, "did:plc:anyone").await.unwrap();
        assert_eq!(id.pds, "http://pds.test");
        assert!(resolve(&ctx, "alice.example.com").await.is_err());
    }

    /// Answers every request to `listener` with 200 and `body`.
    fn answer(listener: std::net::TcpListener, body: String) {
        use std::io::{Read, Write};
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 16 * 1024]);
                let answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        });
    }

    #[tokio::test]
    async fn a_did_web_account_and_its_handle() {
        let docs = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let names = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = docs.local_addr().unwrap().port();
        let did = format!("did:web:127.0.0.1%3A{port}");
        let name = names.local_addr().unwrap().to_string();
        let doc = json!({
            "id": did,
            "alsoKnownAs": [format!("at://{name}")],
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": "http://pds.test/",
            }],
        });
        answer(docs, doc.to_string());
        answer(names, format!("{did}\n"));
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().to_str().unwrap().to_string();
        let ctx = Ctx::new(Env::from_vars(|k| match k {
            "GRAIN_CACHE_DIR" => Some(cache_dir.clone()),
            "GRAIN_DID_WEB_SCHEME" => Some("http".into()),
            "GRAIN_HANDLE_RESOLVER" => Some("well-known:http".into()),
            "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
            _ => None,
        }));
        let id = resolve(&ctx, &name).await.unwrap();
        let pds = "http://pds.test".to_string();
        assert_eq!(
            id,
            Identity {
                did: did.clone(),
                pds: pds.clone()
            }
        );
        assert_eq!(handle(&ctx, &did).await, Some(name.clone()));
        // Warm, it is the cache's answer.
        assert_eq!(handle(&ctx, &did).await, Some(name.clone()));
        let both = super::handles(&ctx, [did.as_str(), did.as_str()]).await;
        assert_eq!(both, BTreeMap::from([(did.clone(), name.clone())]));
        // A DID no document is served for has no handle to show, and that
        // is not kept.
        let nowhere = "did:web:127.0.0.1%3A1";
        assert_eq!(handle(&ctx, nowhere).await, None);
        let kept: Kepts<Option<String>> = store::read(&dir.path().join("handles.json")).unwrap();
        assert!(!kept.contains_key(nowhere));
    }
}
