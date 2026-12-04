//! grain-serve as its clients reach it: with an index, behind
//! `harness/tls-proxy.mjs` at an https public URL a PDS fetches the apps'
//! client metadata from, or with a DID a PDS proxies to; and an account
//! writing as the apps and the web do, at its own PDS, then telling the
//! server with a service token ([`Writer`]).
#![allow(dead_code)]

use crate::{common, net};
use grain::session::{self, Session};
use grain_serve::index::Index;
use grain_serve::{App, service_did};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Site {
    pub app: Arc<App>,
    pub index: Arc<Index>,
    pub served: common::Served,
    /// The public URL, the proxy's.
    pub url: String,
    _proxy: net::TlsProxy,
    _dir: tempfile::TempDir,
}

/// grain-serve with an index, at an https public URL.
pub async fn site() -> Site {
    site_of(false).await
}

/// [`site`], its DID `did:web:localhost%3A<port>` at the server itself,
/// over plain http, rather than the proxy's: a `did:web` with a port is
/// atproto's only for `localhost`, so a PDS takes an `rpc` scope naming
/// only that one, and resolves it over http.
pub async fn local_site() -> Site {
    site_of(true).await
}

async fn site_of(local: bool) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let proxy = net::tls_proxy(port);
    let index = Arc::new(Index::memory().unwrap());
    let (did, extra) = match local {
        true => (
            format!("did:web:localhost%3A{port}"),
            &[("GRAIN_DID_WEB_SCHEME", "http")][..],
        ),
        false => (service_did(&proxy.url).unwrap(), &[][..]),
    };
    let ctx = net::ctx(dir.path(), extra);
    let app = Arc::new(App {
        index: Some(index.clone()),
        did: Some(did),
        public_url: Some(proxy.url.clone()),
        ..App::bare(ctx)
    });
    let served = common::served_on(listener, shared(&app));
    Site {
        app,
        index,
        served,
        url: proxy.url.clone(),
        _proxy: proxy,
        _dir: dir,
    }
}

/// The same server again, sharing `app`'s index: what the test calls
/// directly and what it serves are one.
pub fn shared(app: &Arc<App>) -> App {
    App {
        index: app.index.clone(),
        did: app.did.clone(),
        groups: app.groups.clone(),
        public_url: app.public_url.clone(),
        ..App::bare(app.ctx.clone())
    }
}

/// Approves the login at `url` as `account`, with `extra`, and answers
/// where the PDS sends the browser back to.
pub async fn approve(account: &net::Account, extra: &str, url: &str) -> String {
    let command = net::browser(account, &format!("--stop {extra}"));
    let mut words = command.split_whitespace();
    let out = tokio::process::Command::new(words.next().unwrap())
        .args(words)
        .arg(url)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// An account writing as the apps and the web do: to its own PDS, by its
/// password, then telling `site` of what it wrote with a service token
/// (`social.grain.sync.refreshRecords`), so a read after it sees it.
pub struct Writer<'a> {
    pub site: &'a Site,
    pub me: Session,
}

impl Writer<'_> {
    pub async fn new<'a>(site: &'a Site, account: &net::Account) -> Writer<'a> {
        let ctx = &site.app.ctx;
        let me = session::create(ctx, &account.did, &account.password)
            .await
            .unwrap();
        Writer { site, me }
    }

    /// A service token for `lxm` at `site`, as an `authorization` header.
    pub async fn bearer(&self, lxm: &str) -> String {
        let aud = self.site.app.did.as_deref().unwrap();
        let token = self.me.service_token(&self.site.app.ctx, aud, lxm, None);
        format!("Bearer {}", token.await.unwrap())
    }

    /// Calls the procedure `nsid` at `site` with a service token for it.
    pub async fn post(&self, nsid: &str, body: Value) -> (u16, Value) {
        let bearer = self.bearer(nsid).await;
        let headers = [("authorization", bearer.as_str())];
        let path = format!("/xrpc/{nsid}");
        self.site.served.post_headed(&path, &headers, &body).await
    }

    /// Calls the procedure `nsid` at the account's PDS with `body`.
    pub async fn at_pds(&self, nsid: &str, body: Value) -> Value {
        let pds = grain::telemetry::xrpc(self.site.app.ctx.http.clone(), self.me.service());
        pds.procedure(nsid, Some(&body), Some(&self.me.auth()))
            .await
            .unwrap()
    }

    /// Tells `site` of `uris`, written at the PDS.
    pub async fn refresh(&self, uris: &[&str]) {
        let (status, said) = self
            .post(grain_serve::sync::LXM, json!({ "uris": uris }))
            .await;
        assert_eq!(status, 200, "{said}");
    }

    /// A record made at `collection`, and `site` told of it; its URI.
    pub async fn make(&self, collection: &str, record: Value) -> String {
        let input = json!({ "repo": self.me.did, "collection": collection, "record": record });
        let made = self.at_pds("com.atproto.repo.createRecord", input).await;
        let uri = made["uri"].as_str().unwrap().to_string();
        self.refresh(&[&uri]).await;
        uri
    }

    /// Records made at once, each `(collection, rkey, record)`, in one
    /// `applyWrites` as the apps write a gallery with its photos, and
    /// `site` told of them, as many at a time as it takes.
    pub async fn make_all(&self, writes: &[(&str, String, Value)]) {
        let writes: Vec<Value> = writes
            .iter()
            .map(|(collection, rkey, record)| {
                json!({ "$type": "com.atproto.repo.applyWrites#create",
                        "collection": collection, "rkey": rkey, "value": record })
            })
            .collect();
        let input = json!({ "repo": self.me.did, "writes": writes });
        let made = self.at_pds("com.atproto.repo.applyWrites", input).await;
        let results = made["results"].as_array().unwrap();
        let uris: Vec<&str> = results.iter().map(|r| r["uri"].as_str().unwrap()).collect();
        for told in uris.chunks(grain_serve::sync::MAX_URIS) {
            self.refresh(told).await;
        }
    }

    /// The URI of the record at `collection`'s `rkey` in the account's
    /// repo.
    pub fn uri(&self, collection: &str, rkey: &str) -> String {
        format!("at://{}/{collection}/{rkey}", self.me.did)
    }

    /// A record put at `collection`'s `rkey`, and `site` told of it; its
    /// URI.
    pub async fn put(&self, collection: &str, rkey: &str, record: Value) -> String {
        let input = json!({ "repo": self.me.did, "collection": collection, "rkey": rkey, "record": record });
        let put = self.at_pds("com.atproto.repo.putRecord", input).await;
        let uri = put["uri"].as_str().unwrap().to_string();
        self.refresh(&[&uri]).await;
        uri
    }

    /// `bytes` of type `mime`, uploaded to the PDS: the blob.
    pub async fn upload(&self, bytes: Vec<u8>, mime: &str) -> Value {
        let res = reqwest::Client::new()
            .post(format!(
                "{}/xrpc/com.atproto.repo.uploadBlob",
                self.me.service()
            ))
            .bearer_auth(self.me.access_jwt())
            .header("content-type", mime)
            .body(bytes)
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success(), "uploadBlob: {}", res.status());
        let body: Value = res.json().await.unwrap();
        body["blob"].clone()
    }
}
