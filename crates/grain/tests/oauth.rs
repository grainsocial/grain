//! Logging in with OAuth against the reference PDS's authorization server,
//! with `harness/authorize.mjs` as the user's browser: the command line's
//! loopback client, and a confidential client, as grain-serve is, behind
//! `harness/tls-proxy.mjs`. Each pushes its request (PAR), redeems the code,
//! calls the PDS with DPoP proofs under the nonces it hands out, refreshes
//! and revokes.

mod common;
use common::*;

use atproto::oauth::{ClientKeys, WebClient, client_jwk};
use atproto_client::oauth::{Authorize, Client, Credentials, MemorySessions, SessionStore};
use atproto_client::xrpc::Auth;
use axum::Router;
use axum::extract::RawQuery;
use axum::routing::get;
use grain::crypto::P256Key;
use grain::env::Ctx;
use grain::oauth;
use grain::session::{self, Grant, Session};
use grain::{identity, keys};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Creates a record of `collection` in `me`'s repo.
async fn create(ctx: &Ctx, me: &Session, collection: &str, record: Value) -> anyhow::Result<Value> {
    let pds = grain::telemetry::xrpc(ctx.http.clone(), me.service());
    let body = json!({ "repo": me.did, "collection": collection, "record": record });
    let auth = me.auth();
    Ok(pds
        .procedure("com.atproto.repo.createRecord", Some(&body), Some(&auth))
        .await?)
}

fn post() -> Value {
    json!({ "$type": "app.bsky.feed.post", "text": "from grain", "createdAt": "2026-10-31T00:00:00.000Z" })
}

/// What an OAuth session may do, and what its scope keeps it from: the
/// post grain cross-posts goes through, a like does not; a picture goes up,
/// a text file does not. Each call carries a DPoP proof, sent again with
/// the nonce the PDS asks for.
async fn scoped(ctx: &Ctx, me: &Session) {
    assert!(matches!(me.auth(), Auth::Dpop { .. }));
    create(ctx, me, "app.bsky.feed.post", post()).await.unwrap();
    let like = json!({
        "$type": "app.bsky.feed.like",
        "subject": { "uri": format!("at://{}/app.bsky.feed.post/3aaaaaaaaaaaa", me.did), "cid": "bafyreiaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
        "createdAt": "2026-10-31T00:00:00.000Z",
    });
    let why = create(ctx, me, "app.bsky.feed.like", like)
        .await
        .unwrap_err();
    assert!(oauth::out_of_scope(&why), "{why:#}");

    let pds = grain::telemetry::xrpc(ctx.http.clone(), me.service());
    let blob = pds
        .upload_blob(PNG.to_vec(), "image/png", &me.auth())
        .await
        .unwrap();
    assert_eq!(blob.mime_type, "image/png");
    let why = pds
        .upload_blob(b"words".to_vec(), "text/plain", &me.auth())
        .await
        .unwrap_err();
    assert!(oauth::out_of_scope(&why.into()));
}

#[tokio::test]
async fn a_command_line_login_refreshes_and_logs_out() {
    let a = account().await;
    let dir = tempfile::tempdir().unwrap();
    let browser = browser(&a, "");
    let ctx = ctx(dir.path(), &[("GRAIN_BROWSER", browser.as_str())]);

    let pending = oauth::start(&ctx, &format!("@{}", a.handle)).await.unwrap();
    assert!(pending.redirect_uri().starts_with("http://127.0.0.1:"));
    oauth::open(&ctx, &pending.url);
    let first = pending.finish(&ctx).await.unwrap();
    assert_eq!(
        (first.did.as_str(), first.handle.as_str()),
        (a.did.as_str(), a.handle.as_str())
    );
    let o = first.oauth().unwrap().clone();
    assert_eq!(o.client_id, oauth::client_id());
    assert!(o.expires_at.unwrap() > keys::now_secs());
    assert!(!oauth::behind(&first, &oauth::loopback_scope()));
    assert_eq!(session::load(&ctx, &a.did), Some(first.clone()));
    scoped(&ctx, &first).await;

    // About to expire, it is refreshed in place, under the client it was
    // granted to.
    let mut expiring = first.clone();
    expiring.oauth_mut().unwrap().expires_at = Some(0);
    session::save(&ctx, &expiring).unwrap();
    let id = identity::resolve(&ctx, &a.handle).await.unwrap();
    let fresh = session::ensure(&ctx, &id).await.unwrap();
    let f = fresh.oauth().unwrap();
    assert_ne!(f.refresh_token, o.refresh_token);
    assert_ne!(f.access_token, o.access_token);
    assert_eq!(fresh.handle, a.handle, "kept in place, named");
    create(&ctx, &fresh, "app.bsky.feed.post", post())
        .await
        .unwrap();
    // The refresh token it held is spent: put back, it is refused, and
    // the session forgotten.
    session::save(&ctx, &first).unwrap();
    let why = oauth::loopback(&ctx).refresh(&a.did).await.unwrap_err();
    assert_eq!(
        why.refusal().map(|r| r.error.as_str()),
        Some("invalid_grant")
    );
    assert!(session::load(&ctx, &a.did).is_none());

    // Logging out revokes the tokens: put back, they no longer refresh.
    session::save(&ctx, &fresh).unwrap();
    assert!(session::logout(&ctx, &a.handle).await.unwrap());
    assert!(session::load(&ctx, &a.did).is_none());
    assert!(!session::logout(&ctx, &a.handle).await.unwrap());
    let mut revoked = fresh;
    revoked.oauth_mut().unwrap().expires_at = Some(0);
    session::save(&ctx, &revoked).unwrap();
    let why = session::ensure(&ctx, &id).await.unwrap_err();
    assert!(why.to_string().contains("set GRAIN_PASSWORD"), "{why:#}");
}

#[tokio::test]
async fn a_refused_login_says_so() {
    let a = account().await;
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path(), &[]);
    let pending = oauth::start(&ctx, &a.handle).await.unwrap();
    let url = pending.url.clone();
    let (finished, ()) = tokio::join!(pending.finish(&ctx), approve(&a, "--reject", &url));
    let why = finished.unwrap_err();
    assert!(why.to_string().contains("refused"), "{why:#}");
    assert!(session::load(&ctx, &a.did).is_none());
}

#[tokio::test]
async fn a_login_that_cannot_be_named_is_revoked_and_forgotten() {
    let a = account().await;
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path(), &[]);
    let pending = oauth::start(&ctx, &a.handle).await.unwrap();
    let url = pending.url.clone();
    // Finished where the PDS, on loopback over http, may not be asked
    // who it is.
    let strict = common::ctx(dir.path(), &[("GRAIN_ALLOW_PRIVATE", "0")]);
    let (finished, ()) = tokio::join!(pending.finish(&strict), approve(&a, "", &url));
    let why = finished.unwrap_err();
    assert!(why.to_string().contains("is not on https"), "{why:#}");
    assert!(session::load(&ctx, &a.did).is_none());
}

/// A confidential client at the harness's client hostname, which serves
/// its metadata document and keeps the query the browser comes back with.
struct Confidential {
    client: Client,
    sessions: Arc<MemorySessions>,
    redirect_uri: String,
    back: Arc<Mutex<Option<String>>>,
    _proxy: TlsProxy,
}

async fn confidential(ctx: &Ctx) -> Confidential {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = tls_proxy(listener.local_addr().unwrap().port());
    let id = format!("{}/oauth-client-metadata.json", proxy.url);
    let redirect_uri = format!("{}/callback", proxy.url);
    let key = P256Key::generate();
    let jwks = [client_jwk(&key.public(), oauth::KID)];
    let metadata = WebClient {
        client_id: &id,
        client_name: Some("grain tests"),
        client_uri: None,
        redirect_uris: &[&redirect_uri],
        scope: oauth::SCOPE,
        keys: ClientKeys::Jwks(&jwks),
        logo_uri: None,
    }
    .metadata()
    .unwrap();
    let credentials = Credentials::private_key_jwt(key.keypair().clone(), oauth::KID).unwrap();
    let sessions = Arc::new(MemorySessions::default());
    let client = oauth::client(ctx, &id, credentials).sessions(sessions.clone());
    let back = Arc::new(Mutex::new(None));
    let kept = back.clone();
    let app = Router::new()
        .route(
            "/oauth-client-metadata.json",
            get(move || async move { axum::Json(metadata) }),
        )
        .route(
            "/callback",
            get(move |RawQuery(q): RawQuery| async move {
                *kept.lock().unwrap() = q;
                "back"
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Confidential {
        client,
        sessions,
        redirect_uri,
        back,
        _proxy: proxy,
    }
}

impl Confidential {
    fn came_back(&self) -> String {
        self.back
            .lock()
            .unwrap()
            .take()
            .expect("the browser came back")
    }

    /// The session the browser's return grants, kept under its account's
    /// DID, named.
    async fn redeemed(&self, ctx: &Ctx) -> Session {
        let unkept = self.client.callback_unkept(&self.came_back()).await;
        let granted = unkept.unwrap().session;
        let did = granted.did.clone();
        self.client.replace(&did, &granted).await.unwrap();
        let grant = Grant::OAuth {
            session: granted,
            asked: Some(oauth::SCOPE.into()),
        };
        let handle = String::new();
        oauth::named(ctx, Session { did, handle, grant })
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_confidential_client_logs_in_refreshes_and_revokes() {
    let a = account().await;
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path(), &[]);
    let c = confidential(&ctx).await;

    let ask = Authorize {
        redirect_uri: &c.redirect_uri,
        scope: oauth::SCOPE,
        ..Authorize::default()
    };
    let url = c.client.authorize(&a.handle, &ask).await.unwrap().url;
    approve(&a, "", &url).await;
    let session = c.redeemed(&ctx).await;
    assert_eq!(
        (session.did.as_str(), session.handle.as_str()),
        (a.did.as_str(), a.handle.as_str())
    );
    let o = session.oauth().unwrap().clone();
    assert_eq!(o.client_id, c.client.id());
    assert!(!oauth::behind(&session, oauth::SCOPE));
    scoped(&ctx, &session).await;

    let fresh = c.client.refresh(&a.did).await.unwrap().session;
    assert_ne!(fresh.refresh_token, o.refresh_token);
    let mut session = session;
    *session.oauth_mut().unwrap() = fresh.clone();
    create(&ctx, &session, "app.bsky.feed.post", post())
        .await
        .unwrap();

    // Revoked, it is forgotten; put back, it no longer refreshes.
    c.client.revoke(&a.did).await.unwrap();
    assert_eq!(c.sessions.get(&a.did).unwrap(), None);
    c.sessions.put(&a.did, &fresh).unwrap();
    let why = c.client.refresh(&a.did).await.unwrap_err();
    assert!(why.refusal().is_some(), "{why}");
}

#[tokio::test]
async fn an_account_made_at_sign_up_logs_in() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path(), &[]);
    let c = confidential(&ctx).await;
    let handle = fresh_handle();
    let newcomer = Account {
        password: format!("{handle}-password"),
        handle,
        did: String::new(),
    };

    let ask = Authorize {
        redirect_uri: &c.redirect_uri,
        scope: oauth::SCOPE,
        prompt: Some("create"),
        ..Authorize::default()
    };
    let url = c.client.authorize(&net().pds, &ask).await.unwrap().url;
    approve(&newcomer, "--create", &url).await;
    let session = c.redeemed(&ctx).await;
    assert_eq!(session.handle, newcomer.handle);
    assert_eq!(
        identity::resolve(&ctx, &newcomer.handle).await.unwrap().did,
        session.did
    );
}
