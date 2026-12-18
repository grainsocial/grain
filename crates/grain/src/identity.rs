//! Handle → DID → PDS, by atproto-client's resolver ([`Ctx::resolver`]),
//! what it finds kept on disk ([`Disk`]) so a warm lookup spends no round
//! trip on it, across processes as the command line runs.
//!
//! What grain adds to it: one PDS for everyone when [`Env::service`] names
//! one, an account its PDS said is gone looked up again ([`gone`]), and
//! the handles shown beside DIDs, kept only once verified ([`handle`]).
//!
//! [`Env::service`]: crate::env::Env::service

use crate::env::Ctx;
use crate::keys::now_secs;
use crate::store;
use anyhow::{Result, anyhow};
use atproto::did;
use atproto_client::identity::{Cache, Gone, Identity, fresh};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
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

/// The PDS `did`'s document names, as the resolver keeps it where it holds
/// one (read now where it does not), if it may be asked: for a read of
/// many accounts at once, where a move since is found by what is sent.
pub async fn kept_pds(ctx: &Ctx, did: &str) -> Result<String> {
    let doc = ctx.resolver.document(did).await?;
    Ok(atproto_client::identity::pds(did, &doc, ctx.env.guard())?)
}

/// What PDSes said of accounts they no longer have, heard by
/// [`crate::telemetry::Telemetry`] of every refusal this process is
/// answered: [`Ctx::resolver`] reads a document naming one of them again.
pub fn gone() -> &'static Gone {
    static GONE: LazyLock<Gone> = LazyLock::new(Gone::default);
    &GONE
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
/// `handle-dids.json`, each taken as standing `kept_for`, a handle found
/// to be no one's kept as that. A DID found to have no document is not
/// kept, and is asked again: one may be made a moment later, as an
/// account's first records arrive before its document is read.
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

/// Each cache file this process reads, by path: read from disk once, then
/// looked up here and written back whole as it changes. Read anew from disk
/// for every lookup, grain-serve's `documents.json` (4.6 MB) was parsed
/// whole for each account a read named. Another process's writes since are
/// not seen, and the next write here drops them: a lookup they would have
/// spared is asked again.
static FILES: LazyLock<std::sync::Mutex<BTreeMap<PathBuf, Kepts<Value>>>> =
    LazyLock::new(Default::default);

/// `f` of the map at `path`, read from disk the first time.
fn with_file<R>(path: &Path, f: impl FnOnce(&mut Kepts<Value>) -> R) -> R {
    let mut files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let map = files
        .entry(path.to_path_buf())
        .or_insert_with(|| store::read(path).unwrap_or_default());
    f(map)
}

/// `key`'s entry of the map at `path`, if fresh at `now`.
fn kept<T: serde::de::DeserializeOwned>(
    path: &Path,
    key: &str,
    now: u64,
    for_: Duration,
) -> Option<Kept<T>> {
    let (at, value) = with_file(path, |map| map.get(key).map(|k| (k.at, k.value.clone())))?;
    let value = serde_json::from_value(value).ok()?;
    fresh(at, now, for_).then_some(Kept { at, value })
}

/// Keeps `value` as `key`'s at `now` in the map at `path`. A cache that
/// cannot be written only costs the next lookup.
fn keep<T: Serialize>(path: &Path, key: &str, value: T, now: u64) {
    let Ok(value) = serde_json::to_value(value) else {
        return;
    };
    with_file(path, |map| {
        map.insert(key.to_string(), Kept { at: now, value });
        let _ = store::write(path, map, false);
    });
}

/// Drops `key` from the map at `path`.
fn drop_from(path: &Path, key: &str) {
    with_file(path, |map| {
        if map.remove(key).is_some() {
            let _ = store::write(path, map, false);
        }
    });
}

impl Cache for Disk {
    fn document(&self, did: &str, now: u64) -> Option<Option<Arc<Value>>> {
        let kept = kept::<Value>(&self.documents(), did, now, self.kept_for)?;
        Some(Some(Arc::new(kept.value)))
    }

    fn keep_document(&self, did: &str, doc: Option<&Arc<Value>>, now: u64) {
        if let Some(doc) = doc {
            keep(&self.documents(), did, Value::clone(doc), now);
        }
    }

    fn handle(&self, handle: &str, now: u64) -> Option<Option<String>> {
        let kept = kept::<Option<String>>(&self.handles(), handle, now, self.kept_for)?;
        Some(kept.value)
    }

    fn keep_handle(&self, handle: &str, did: Option<&str>, now: u64) {
        keep(&self.handles(), handle, did.map(str::to_string), now);
    }

    fn forget(&self, key: &str) {
        drop_from(&self.documents(), key);
        drop_from(&self.handles(), key);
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
    use atproto_client::xrpc::XrpcError;
    use serde_json::json;

    fn doc(did: &str, pds: &str) -> Value {
        json!({"id": did, "service": [{"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": pds}]})
    }

    #[test]
    fn the_disk_keeps_documents_and_absences() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::new(dir.path().into(), Duration::from_secs(60));
        let now = now_secs();
        let moved = Arc::new(doc("did:plc:moved", "https://old.test/"));
        disk.keep_document("did:plc:moved", Some(&moved), now);
        disk.keep_document("did:plc:nobody", None, now);
        assert_eq!(disk.document("did:plc:moved", now), Some(Some(moved)));
        assert_eq!(disk.document("did:plc:nobody", now), None, "not kept");
        assert_eq!(disk.document("did:plc:unasked", now), None);
        // Past its time, it is not.
        assert!(disk.document("did:plc:moved", now + 60).is_none());

        disk.keep_handle("alice.test", Some("did:plc:moved"), now);
        disk.keep_handle("nobody.test", None, now);
        assert_eq!(
            disk.handle("alice.test", now),
            Some(Some("did:plc:moved".into()))
        );
        assert_eq!(disk.handle("nobody.test", now), Some(None));
        assert_eq!(disk.handle("unasked.test", now), None);
        disk.forget("alice.test");
        disk.forget("did:plc:moved");
        disk.forget("never.kept");
        assert_eq!(disk.handle("alice.test", now), None);
        assert_eq!(disk.document("did:plc:moved", now), None);
    }

    /// A PDS saying an account is not there, to any call this process
    /// makes, is heard by [`gone`].
    #[test]
    fn a_pds_saying_an_account_is_gone_is_heard() {
        use atproto_client::sender::Sender;
        let doc = doc("did:plc:gone", "https://gone.test");
        let kept_at = now_secs();
        assert!(!gone().stale("did:plc:gone", &doc, kept_at));
        let body = br#"{"error":"InvalidRequest","message":"Could not find repo: did:plc:gone"}"#;
        let refused = XrpcError::from_answer(400, &Default::default(), body, kept_at);
        let url = "https://gone.test/xrpc/com.atproto.repo.listRecords"
            .parse()
            .unwrap();
        crate::telemetry::Telemetry.refused(&url, &refused);
        assert!(gone().stale("did:plc:gone", &doc, kept_at));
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

    /// A `did:web` of a name that is no address here, as a test network
    /// keeps production's, is read at the origin `GRAIN_DID_WEB_HOSTS`
    /// gives its host.
    #[tokio::test]
    async fn a_did_web_read_where_its_host_is_said_to_be() {
        let docs = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", docs.local_addr().unwrap());
        let did = "did:web:groups.test";
        let doc = json!({
            "id": did,
            "service": [{"id": "#atgrp", "type": "AtgrpGroupHost", "serviceEndpoint": origin}],
        });
        answer(docs, doc.to_string());
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().to_str().unwrap().to_string();
        let hosts = format!("elsewhere.test=http://127.0.0.1:1, groups.test={origin}");
        let ctx = Ctx::new(Env::from_vars(|k| match k {
            "GRAIN_CACHE_DIR" => Some(cache_dir.clone()),
            "GRAIN_DID_WEB_HOSTS" => Some(hosts.clone()),
            _ => None,
        }));
        assert_eq!(*ctx.resolver.document(did).await.unwrap(), doc);
    }
}
