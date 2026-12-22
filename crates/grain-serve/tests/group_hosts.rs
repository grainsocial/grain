//! Groups at a host that answers as the test says, where group-host
//! (`spaces`) answers only as it does: one that names no member who
//! approved, refuses a read, a refresh or a revoke, asks again for what
//! was refused, or pages what it lists. The host is a `did:web` on
//! loopback, at each port it listens on a group or a member of one, each
//! its own PDS; one asking grain-serve is a `did:web` of its own
//! ([`viewer`]).

use crate::common;

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use grain_serve::App;
use grain_serve::groups::{Groups, session, standing, sync};
use grain_serve::index::Index;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

/// What the host answers each call with, by what it is (see
/// [`Host::answer`]): each in turn, the last again and again.
type Script = Arc<Mutex<HashMap<String, VecDeque<(u16, Value)>>>>;

struct Host {
    script: Script,
    /// The DID at each port it listens on.
    dids: Vec<String>,
}

impl Host {
    /// Sets what the host answers `call` with, in turn.
    fn answer(&self, call: &str, answers: &[(u16, Value)]) {
        let mut script = self.script.lock().unwrap();
        script.insert(call.to_string(), answers.iter().cloned().collect());
    }
}

/// The host's answer to `call`, else `default`.
fn scripted(script: &Script, call: &str, default: Value) -> Response {
    let (status, body) = next(script, call, default);
    (StatusCode::from_u16(status).unwrap(), Json(body)).into_response()
}

/// The status and body the script says to answer `call` with, else
/// `default`.
fn next(script: &Script, call: &str, default: Value) -> (u16, Value) {
    let mut script = script.lock().unwrap();
    match script.get_mut(call) {
        Some(queue) if queue.len() > 1 => queue.pop_front().unwrap(),
        Some(queue) => queue.front().cloned().unwrap(),
        None => (200, default),
    }
}

/// The origin a request was made to.
fn origin(headers: &HeaderMap) -> String {
    format!("http://{}", headers["host"].to_str().unwrap())
}

fn did_of(origin: &str) -> String {
    let host = origin.trim_start_matches("http://");
    format!("did:web:{}", host.replace(':', "%3A"))
}

/// A credential in a script: the host signs one for the space and key
/// asked with ([`signed`]).
fn credential() -> String {
    "signed".into()
}

/// A credential for `space`, bound to `key`, as the host signs one, two
/// minutes on, so that a read of a group buys its pool's again.
fn signed(space: &str, key: &str) -> String {
    use atproto::space_auth::{Kind, Make, create};
    let make = Make {
        iss: space.split('/').nth(1).unwrap_or_default(),
        sub: space,
        key_id: Some(key),
        lifetime: Some(120),
        ..Make::default()
    };
    let signer = grain::crypto::P256Key::generate();
    create(
        Kind::Credential,
        &make,
        signer.keypair(),
        grain::keys::now_secs(),
    )
    .unwrap()
}

/// A record's CID, as a listing gives one.
fn cid() -> String {
    atproto::Cid::of_cbor(b"a record").to_string()
}

/// A host listening on `ports` many ports.
async fn host(ports: usize) -> Host {
    let script: Script = Arc::default();
    // Each DID's document, unless the script says otherwise (`did.json`):
    // its own PDS and group host, as group-host's DID names its address
    // for both.
    let did_doc = |State(script): State<Script>, headers: HeaderMap| async move {
        let at = origin(&headers);
        let doc = json!({
            "id": did_of(&at),
            "service": [
                {"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": at},
                {"id": "#atgrp", "type": "AtgrpGroupHost", "serviceEndpoint": at},
            ],
        });
        scripted(&script, "did.json", doc)
    };
    let resource = |headers: HeaderMap| async move {
        let at = origin(&headers);
        Json(json!({"resource": at, "authorization_servers": [at]}))
    };
    // As atproto's profile has an authorization server's.
    let metadata = |headers: HeaderMap| async move {
        let at = origin(&headers);
        Json(json!({
            "issuer": at,
            "authorization_endpoint": format!("{at}/oauth/authorize"),
            "token_endpoint": format!("{at}/oauth/token"),
            "pushed_authorization_request_endpoint": format!("{at}/oauth/par"),
            "revocation_endpoint": format!("{at}/oauth/revoke"),
            "require_pushed_authorization_requests": true,
            "authorization_response_iss_parameter_supported": true,
            "client_id_metadata_document_supported": true,
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none", "private_key_jwt"],
            "token_endpoint_auth_signing_alg_values_supported": ["ES256"],
            "dpop_signing_alg_values_supported": ["ES256"],
            "scopes_supported": ["atproto"],
        }))
    };
    let token = |State(script): State<Script>,
                 headers: HeaderMap,
                 Form(form): Form<HashMap<String, String>>| async move {
        let tokens = json!({
            "access_token": format!("access-{}", grain::keys::tid()),
            "refresh_token": format!("refresh-{}", grain::keys::tid()),
            "expires_in": 3600,
            "sub": did_of(&origin(&headers)),
            "scope": "atproto",
            "token_type": "DPoP",
        });
        let res = scripted(
            &script,
            &format!("token {}", form["grant_type"]),
            tokens.clone(),
        );
        // What the script says, over the tokens.
        let (parts, body) = res.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let mut said: Value = serde_json::from_slice(&bytes).unwrap();
        if parts.status.is_success() {
            let mut whole = tokens;
            whole
                .as_object_mut()
                .unwrap()
                .extend(said.as_object().unwrap().clone());
            said = whole;
        }
        (parts.status, Json(said)).into_response()
    };
    let xrpc = |State(script): State<Script>,
                headers: HeaderMap,
                axum::extract::Path(nsid): axum::extract::Path<String>,
                Query(q): Query<HashMap<String, String>>| async move {
        let kind = |space: &str| space.split('/').nth(2).unwrap_or_default().to_string();
        let call = match nsid.as_str() {
            "com.atproto.space.listRecords" => {
                let repo = q.get("repo").map_or("", String::as_str);
                format!("listRecords {} {repo}", kind(&q["space"]))
            }
            "com.atproto.space.listWriters" => format!("listWriters {}", kind(&q["space"])),
            "org.atgrp.listJoinRequests" => {
                format!(
                    "listJoinRequests {}",
                    q.get("cursor").map_or("", String::as_str)
                )
            }
            other => other.to_string(),
        };
        // A space's blob: a picture, the one each test's records name.
        if nsid == "com.atproto.space.getBlob" {
            let png = [(axum::http::header::CONTENT_TYPE, "image/png")];
            return (png, PNG.to_vec()).into_response();
        }
        let default = match nsid.as_str() {
            "com.atproto.server.getSession" => json!({"did": did_of(&origin(&headers))}),
            "com.atproto.server.describeServer" => json!({"did": did_of(&origin(&headers))}),
            "com.atproto.space.getDelegationToken" => json!({"token": "delegated"}),
            "com.atproto.space.listWriters" => json!({"repos": []}),
            "org.atgrp.listJoinRequests" => json!({"requests": []}),
            _ => json!({"records": []}),
        };
        scripted(&script, &call, default)
    };
    let authorize = |State(script): State<Script>, Json(input): Json<Value>| async move {
        let space = input["space"].as_str().unwrap_or_default();
        let kind = space.split('/').nth(2).unwrap_or_default();
        // One asked as anyone, with no delegation token, answers as the
        // script says of such asks (`… anyone`) where it says, else as
        // every ask for the space.
        let mut call = format!("authorizeSpaceSync {kind}");
        let anyone = format!("{call} anyone");
        if input.get("delegationToken").is_none() && script.lock().unwrap().contains_key(&anyone) {
            call = anyone;
        }
        let (status, mut body) = next(&script, &call, json!({"credential": credential()}));
        if body["credential"] == credential() {
            let key = input["credentialKey"].as_str().unwrap_or_default();
            body["credential"] = signed(space, key).into();
        }
        (StatusCode::from_u16(status).unwrap(), Json(body)).into_response()
    };
    let app =
        Router::new()
            .route("/.well-known/did.json", get(did_doc))
            .route("/.well-known/oauth-protected-resource", get(resource))
            .route("/.well-known/oauth-authorization-server", get(metadata))
            .route(
                "/oauth/par",
                post(|| async { Json(json!({"request_uri": "urn:request:1", "expires_in": 60})) }),
            )
            .route("/oauth/token", post(token))
            .route(
                "/oauth/revoke",
                post(|State(script): State<Script>| async move {
                    scripted(&script, "revoke", json!({}))
                }),
            )
            .route(
                "/xrpc/com.atproto.space.authorizeSpaceSync",
                post(authorize),
            )
            .route("/xrpc/{nsid}", get(xrpc))
            .with_state(script.clone());
    let mut dids = Vec::new();
    for _ in 0..ports {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // At localhost, the one host a did:web with a port is atproto's at.
        let port = listener.local_addr().unwrap().port();
        dids.push(did_of(&format!("http://localhost:{port}")));
        let app = app.clone();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    }
    Host { script, dids }
}

/// grain-serve's DID, which service tokens for it name.
const SERVE: &str = "did:web:grain.social";

/// One asking grain-serve, who signs their own service tokens.
struct Viewer {
    did: String,
    key: grain::crypto::P256Key,
}

/// A `did:web` on loopback whose document names its signing key.
async fn viewer() -> Viewer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let did = did_of(&format!("http://localhost:{port}"));
    let key = grain::crypto::P256Key::generate();
    let doc = atproto::did::service_document(&did, &key.public(), &[]);
    let app = Router::new().route(
        "/.well-known/did.json",
        get(move || async move { Json(doc) }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Viewer { did, key }
}

impl Viewer {
    /// A service token as them, for `lxm` at grain-serve.
    fn token(&self, lxm: &str) -> String {
        use atproto::service_auth::{Claims, sign};
        let now = grain::keys::now_secs();
        sign(
            self.key.keypair(),
            &Claims::new(&self.did, SERVE, Some(lxm), now, 60),
        )
    }
}

/// What a group's meta space lists: its profile, named `name`.
fn about(name: &str) -> (u16, Value) {
    let about = json!({"collection": "org.atgrp.about", "rkey": "self", "cid": cid(), "value": {"displayName": name}});
    (200, json!({ "records": [about] }))
}

/// grain-serve reading groups, at the URL it serves on.
struct Serve {
    app: Arc<App>,
    index: Arc<Index>,
    served: common::Served,
    http: reqwest::Client,
    _dir: tempfile::TempDir,
}

async fn serve() -> Serve {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let path = dir.path().to_str().unwrap().to_string();
    let env = grain::env::Env::from_vars(|k| match k {
        "GRAIN_CONFIG_DIR" => Some(format!("{path}/config")),
        "GRAIN_CACHE_DIR" => Some(format!("{path}/cache")),
        "GRAIN_DID_WEB_SCHEME" => Some("http".into()),
        "GRAIN_HANDLE_RESOLVER" => Some("http://127.0.0.1:1".into()),
        "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
        _ => None,
    });
    let index = Arc::new(Index::memory().unwrap());
    let ctx = grain::env::Ctx::new(env);
    let groups = Groups::new(&ctx, &base, grain::crypto::P256Key::generate(), b"k");
    let groups = Arc::new(groups);
    let app = || App {
        index: Some(index.clone()),
        did: Some(SERVE.into()),
        groups: Some(groups.clone()),
        cdn: grain_serve::cdn::Cdn::default().with_spaces(&base, b"k"),
        ..App::bare(ctx.clone())
    };
    let served = common::served_on(listener, app());
    Serve {
        app: Arc::new(app()),
        index,
        served,
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        _dir: dir,
    }
}

impl Serve {
    /// `group`, declared, as Jetstream would bring it.
    fn declare(&self, group: &str) {
        let uri = format!("at://{group}/org.atgrp.declaration/self");
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        let record = json!({"$type": "org.atgrp.declaration"});
        self.index.put(&uri, &cid, &record).unwrap();
    }

    /// Connecting Grain to `group`, approved at its host: where the
    /// browser is sent after.
    async fn connect(&self, group: &str) -> String {
        let base = &self.served.base;
        let res = self
            .http
            .get(format!(
                "{base}/groups/connect?group={}",
                group.replace('%', "%25")
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 303, "{}", res.text().await.unwrap());
        let cookie = res.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_string();
        let state = cookie.split_once('=').unwrap().1;
        let host = grain::identity::resolve_pds(&self.app.ctx, group)
            .await
            .unwrap();
        let back = format!("{base}/groups/connect/callback?state={state}&code=c&iss={host}");
        let res = self
            .http
            .get(back)
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 303, "{}", res.text().await.unwrap());
        let to = res.headers()["location"].to_str().unwrap();
        to.trim_start_matches(&format!("{base}/profile/{group}?connect="))
            .to_string()
    }

    fn connected(&self, group: &str) -> bool {
        self.index.group_session(group).unwrap().is_some()
    }

    /// `group`'s name, as the index keeps it.
    fn named(&self, group: &str) -> Option<String> {
        let sql = "SELECT display_name FROM group_view WHERE did = ?1";
        self.index
            .read(|db| db.query_row(sql, [group], |r| r.get(0)))
            .unwrap()
    }

    /// `social.grain.group.refreshStanding` with `input`, as `who`.
    async fn refresh(&self, who: &Viewer, input: Value) -> (u16, Value) {
        let path = format!("/xrpc/{}", standing::LXM);
        let token = who.token(standing::LXM);
        self.served.post_as(&path, &token, &input).await
    }
}

const ADMIN: &str = "include:org.atgrp.authManageAdmin";
const ASKS: &str = "rpc:org.atgrp.listJoinRequests?aud=*";

fn error(status: u16, error: &str) -> (u16, Value) {
    (status, json!({"error": error, "message": error}))
}

#[tokio::test]
async fn only_an_admin_connects_a_group_at_a_host_that_may_name_none() {
    let host = host(1).await;
    let group = host.dids[0].clone();
    let w = serve().await;
    w.declare(&group);

    // A host that names no member who approved: only a grant of the
    // admin's set connects it. One that isn't is revoked, though the host
    // refuses that.
    let scope = json!({"scope": "atproto space:org.atgrp.meta?action=read"});
    host.answer("token authorization_code", &[(200, scope)]);
    host.answer("revoke", &[error(500, "InternalServerError")]);
    assert_eq!(w.connect(&group).await, "refused");
    assert!(!w.connected(&group));
    // One approved so is kept, though the read after fails.
    let admin = json!({"scope": format!("atproto {ADMIN}?aud=*")});
    host.answer("token authorization_code", &[(200, admin)]);
    let meta = format!("listRecords org.atgrp.meta {group}");
    host.answer(&meta, &[error(500, "Unavailable")]);
    assert_eq!(w.connect(&group).await, "connected");
    assert!(w.connected(&group));
    // Its session lists no requests to join: none are asked for.
    host.answer(&meta, &[(200, json!({"records": []}))]);
    host.answer("listJoinRequests ", &[error(500, "NotAsked")]);
    sync::group(&w.app, &group).await.unwrap();

    // A host naming the member: one whose roles the members space can't
    // be read for failed, and one it doesn't show was refused.
    w.index.disconnect_group(&group).unwrap();
    let named = json!({"scope": "atproto", "member": "did:plc:alice"});
    host.answer("token authorization_code", &[(200, named)]);
    host.answer("revoke", &[(200, json!({}))]);
    let members = format!("listRecords org.atgrp.members {group}");
    host.answer(&members, &[error(500, "Unavailable")]);
    assert_eq!(w.connect(&group).await, "failed");
    let gone = error(400, "SpaceNotFound");
    host.answer(&members, &[gone]);
    assert_eq!(w.connect(&group).await, "refused");
    assert!(!w.connected(&group));
}

#[tokio::test]
async fn a_group_is_read_whatever_its_host_and_members_answer() {
    // The group, a member at a PDS of their own, and one who writes in
    // its members space but is none.
    let host = host(3).await;
    let (group, member, stranger) = (&host.dids[0], &host.dids[1], &host.dids[2]);
    // A member whose identity can't be found.
    let lost = "did:web:127.0.0.1%3A1";
    let w = serve().await;
    w.declare(group);
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    let record = |collection: &str, rkey: &str, value: Value| json!({"collection": collection, "rkey": rkey, "cid": cid(), "value": value});
    let members = json!({"records": [
        record("org.atgrp.rule", "a", json!({"title": "Ride ready", "order": 1})),
        record("org.atgrp.rule", "b", json!({"text": "A rule with no title"})),
        record("org.atgrp.role", "admin", json!({"displayName": "Admin", "permissions": [ADMIN]})),
        record("org.atgrp.membership", member, json!({"roles": ["admin"]})),
        record("org.atgrp.membership", lost, json!({"roles": []})),
        record("com.atproto.label.record", "l1", json!({"val": "!takedown"})),
        record("com.atproto.label.record", "l2", json!({"uri": member, "val": "!hide", "neg": true})),
        // One that cannot be read, passed over: the rest are read all the same.
        json!({"collection": "org.atgrp.rule", "rkey": "c", "cid": "not a CID", "value": {"title": "Unread"}}),
    ]});
    let call = format!("listRecords org.atgrp.members {group}");
    host.answer(&call, &[(200, members)]);
    let writers = |dids: &[&str]| {
        let repos: Vec<Value> = dids
            .iter()
            .map(|d| json!({"$type": "com.atproto.space.defs#repoWrite", "repo": d, "repoRev": grain::keys::tid(), "data": {"$bytes": "AAAA"}, "spaceRev": grain::keys::tid()}))
            .collect();
        json!({ "repos": repos })
    };
    let members_writers = writers(&[member, stranger, lost]);
    host.answer("listWriters org.atgrp.members", &[(200, members_writers)]);
    host.answer(
        "listWriters social.grain.group.pool",
        &[(200, writers(&[member, lost]))],
    );
    // Who asked to join, two pages of them, one the host says too little of.
    let asked = |member: Option<&str>| {
        let mut q = json!({"createdAt": "2026-11-25T12:00:00.000Z", "message": "Hi."});
        if let Some(m) = member {
            q["member"] = m.into();
        }
        q
    };
    let first = json!({"requests": [asked(Some("did:plc:dave")), asked(None)], "cursor": "2"});
    host.answer("listJoinRequests ", &[(200, first)]);
    let second = json!({"requests": [asked(Some("did:plc:erin"))], "cursor": "3"});
    host.answer("listJoinRequests 2", &[(200, second)]);
    host.answer("listJoinRequests 3", &[(200, json!({"requests": []}))]);
    let gallery = json!({"title": "Coast", "createdAt": "2026-11-25T12:00:00.000Z"});
    let pool = json!({"records": [record("social.grain.gallery", "g1", gallery)]});
    let call = format!("listRecords social.grain.group.pool {member}");
    host.answer(&call, &[(200, pool)]);
    assert_eq!(w.connect(group).await, "connected");

    let kept = |sql: &str| -> i64 {
        w.index
            .read(|db| db.query_row(sql, [group], |r| r.get(0)))
            .unwrap()
    };
    assert_eq!(
        kept("SELECT count(*) FROM group_rule WHERE group_did = ?1"),
        1
    );
    assert_eq!(
        kept("SELECT count(*) FROM group_member WHERE group_did = ?1"),
        2
    );
    assert_eq!(
        kept("SELECT count(*) FROM group_request WHERE group_did = ?1"),
        2
    );
    assert_eq!(
        kept("SELECT count(*) FROM pool_record WHERE group_did = ?1"),
        1
    );
    assert_eq!(
        kept("SELECT count(*) FROM group_label WHERE group_did = ?1"),
        0
    );

    // Its requests unread, it is read without them.
    host.answer("listJoinRequests ", &[error(500, "Unavailable")]);
    sync::group(&w.app, group).await.unwrap();
    assert_eq!(
        kept("SELECT count(*) FROM group_request WHERE group_did = ?1"),
        0
    );
    // A credential the host refuses once is bought again, and the read
    // asked again.
    let meta =
        json!({"records": [record("org.atgrp.about", "self", json!({"displayName": "Coast"}))]});
    let refused = error(401, "InvalidCredential");
    let call = format!("listRecords org.atgrp.meta {group}");
    // Refused, and then failing: the read fails.
    host.answer(&call, &[refused.clone(), error(500, "Unavailable")]);
    assert!(sync::group(&w.app, group).await.is_err());
    host.answer(&call, &[refused, (200, meta)]);
    sync::group(&w.app, group).await.unwrap();
    assert_eq!(
        kept("SELECT count(*) FROM group_view WHERE did = ?1 AND display_name = 'Coast'"),
        1
    );
    // Its pool's credential refused, the read fails, and what was kept
    // stays.
    let pool = "authorizeSpaceSync social.grain.group.pool";
    host.answer(pool, &[error(500, "Unavailable")]);
    assert!(sync::group(&w.app, group).await.is_err());
    assert_eq!(
        kept("SELECT count(*) FROM pool_record WHERE group_did = ?1"),
        1
    );
    // A member who writes in its pool no more: what was kept of theirs
    // stays, for them alone to see, through the next whole read.
    host.answer(pool, &[(200, json!({"credential": credential()}))]);
    let writer = "listWriters social.grain.group.pool";
    host.answer(writer, &[(200, writers(&[lost]))]);
    sync::group(&w.app, group).await.unwrap();
    assert_eq!(
        kept("SELECT count(*) FROM pool_record WHERE group_did = ?1"),
        1
    );
}

#[tokio::test]
async fn a_group_that_cannot_be_read_is_passed_over() {
    let w = serve().await;
    // A server with no index reads no groups.
    sync::start(Arc::new(App::bare(w.app.ctx.clone())));
    // One declared whose identity can't be found: not read, as new or
    // with every group.
    let lost = "did:web:127.0.0.1%3A1";
    w.declare(lost);
    sync::minute(&w.app).await;
    sync::all(&w.app).await;
    assert!(!w.index.keeps_group(lost).unwrap());
    // A notice of what is no space is refused; one of a group not
    // connected reads nothing.
    let groups = w.app.groups.as_deref().unwrap();
    let meta = grain::space::meta(lost);
    for (space, status) in [("nonsense", 400), (meta.as_str(), 200)] {
        let token = groups.spaces.token(space);
        let update = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": grain::keys::tid()});
        let body = json!({"space": space, "token": token, "update": update});
        let path = "/xrpc/com.atproto.space.notifySpaceUpdate";
        assert_eq!(w.served.post(path, &body).await.0, status, "{space}");
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!w.index.keeps_group(lost).unwrap());
}

#[tokio::test]
async fn a_credential_the_session_cannot_be_refreshed_for_fails_and_keeps_it() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    w.declare(group);
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    assert_eq!(w.connect(group).await, "connected");
    let r = grain_serve::groups::space::Reading::new(&w.app, group)
        .await
        .unwrap();

    // The session lapses while it is read, and its host fails the
    // refresh: no delegation token, so no new credential, and the group
    // stays connected.
    let kept = w.index.group_session(group).unwrap().unwrap();
    let mut lapsed = kept.session.clone();
    lapsed.oauth_mut().unwrap().expires_at = Some(0);
    let member = kept.member.as_deref();
    w.index.connect_group(&lapsed, &kept.scope, member).unwrap();
    host.answer("token refresh_token", &[error(500, "Unavailable")]);
    let meta = grain::space::meta(group);
    let failed = r.credential(&meta, 3600).await.unwrap_err();
    assert!(
        failed.to_string().contains("no delegation token"),
        "{failed:#}"
    );
    assert!(!session::Ended::of(&failed), "{failed:#}");
    let asked = r.as_group::<Value>("com.atproto.server.getSession", &[]);
    assert!(!session::Ended::of(&asked.await.unwrap_err()));
    assert!(w.connected(group));
}

#[tokio::test]
async fn a_group_is_kept_through_refusals_that_say_nothing_of_it() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    w.declare(group);
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    assert_eq!(w.connect(group).await, "connected");
    let meta = format!("listRecords org.atgrp.meta {group}");

    // Refused as the app asking: the read fails, and the group stays
    // connected and kept as it was.
    host.answer(&meta, &[error(400, "AppNotAuthorized")]);
    assert!(sync::group(&w.app, group).await.is_err());
    assert!(w.connected(group));
    assert!(w.index.keeps_group(group).unwrap());

    // Its meta space deleted: what was kept of it goes, and its session
    // stays for the space made again.
    host.answer(&meta, &[error(400, "SpaceDeleted")]);
    sync::group(&w.app, group).await.unwrap();
    assert!(w.connected(group));
    assert!(!w.index.keeps_group(group).unwrap());

    // Its DID no one's: it is no group, and its session goes too.
    host.answer(&meta, &[(200, json!({"records": []}))]);
    sync::group(&w.app, group).await.unwrap();
    assert!(w.index.keeps_group(group).unwrap());
    host.answer("did.json", &[error(404, "NotFound")]);
    sync::group(&w.app, group).await.unwrap();
    assert!(!w.connected(group));
    assert!(!w.index.keeps_group(group).unwrap());
}

#[tokio::test]
async fn a_session_the_host_keeps_refusing_ends() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    w.declare(group);
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    assert_eq!(w.connect(group).await, "connected");

    // An access token refused even once refreshed: the session is
    // taken as ended for that look, and the group read again, which
    // fails while its host fails it.
    let refused = error(401, "InvalidToken");
    host.answer(
        "com.atproto.server.getSession",
        std::slice::from_ref(&refused),
    );
    let meta = format!("listRecords org.atgrp.meta {group}");
    host.answer(&meta, &[error(500, "Unavailable")]);
    sync::renew(&w.app, 0).await;
    assert!(w.connected(group));
    host.answer(&meta, &[(200, json!({"records": []}))]);

    // A session kept not by OAuth is never refreshed.
    let kept = w.index.group_session(group).unwrap().unwrap();
    let mut plain = kept.session.clone();
    plain.grant = grain::session::Grant::Password {
        service: plain.service().into(),
        access_jwt: plain.access_jwt().into(),
        refresh_jwt: "refresh".into(),
    };
    let member = kept.member.as_deref();
    w.index.connect_group(&plain, &kept.scope, member).unwrap();
    let refreshed = session::fresh(&w.app, group, Some(plain.access_jwt())).await;
    assert!(refreshed.unwrap_err().to_string().contains("not by OAuth"));
    w.index
        .connect_group(&kept.session, &kept.scope, member)
        .unwrap();

    // Refused, and its refresh refused too: it ends, and the group is
    // read again, not connected.
    host.answer("listJoinRequests ", &[refused]);
    let ended = (
        400,
        json!({"error": "invalid_grant", "error_description": "revoked"}),
    );
    host.answer("token refresh_token", &[ended]);
    sync::group(&w.app, group).await.unwrap();
    assert!(!w.connected(group));
}

#[tokio::test]
async fn a_group_whose_face_turns_members_only_is_kept_so_and_read_still() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    w.declare(group);
    let meta = format!("listRecords org.atgrp.meta {group}");
    host.answer(&meta, &[about("Coast")]);
    sync::minute(&w.app).await;
    let kept = |sql: &str| -> i64 {
        w.index
            .read(|db| db.query_row(sql, [group], |r| r.get(0)))
            .unwrap()
    };
    let faced = "SELECT count(*) FROM group_view WHERE did = ?1 AND display_name IS NOT NULL
                   AND meta_refused = 0";
    let refused = "SELECT count(*) FROM group_view WHERE did = ?1 AND display_name IS NULL
                     AND meta_refused = 1";
    assert_eq!(kept(faced), 1);

    // Its host lets only its members read its meta space now: the read,
    // not connected, keeps it so, its face gone.
    let authorize = "authorizeSpaceSync org.atgrp.meta";
    host.answer(&meta, &[error(401, "InvalidCredential"), about("Coast")]);
    host.answer(authorize, &[error(400, "SpaceNotFound")]);
    sync::group(&w.app, group).await.unwrap();
    assert_eq!(kept(refused), 1);

    // Its declaration gone, it is read with every group still, as the
    // one the index keeps.
    let uri = format!("at://{group}/org.atgrp.declaration/self");
    w.index.delete(&uri).unwrap();
    host.answer(authorize, &[(200, json!({"credential": credential()}))]);
    host.answer(&meta, &[about("Tide")]);
    sync::all(&w.app).await;
    assert_eq!(
        kept("SELECT count(*) FROM group_view WHERE did = ?1 AND display_name = 'Tide'"),
        1
    );
    // Refused again, then declared again as it turns public: read within
    // the minute, as one declared since it was read.
    host.answer(&meta, &[error(401, "InvalidCredential")]);
    host.answer(authorize, &[error(400, "SpaceNotFound")]);
    sync::all(&w.app).await;
    assert_eq!(kept(refused), 1);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.declare(group);
    host.answer(authorize, &[(200, json!({"credential": credential()}))]);
    host.answer(&meta, &[about("Coast")]);
    sync::minute(&w.app).await;
    assert_eq!(kept(faced), 1);
}

#[tokio::test]
async fn a_groups_views_name_its_own_host_for_its_members_to_call() {
    let host = host(2).await;
    let (ours, theirs) = (&host.dids[0], &host.dids[1]);
    let w = serve().await;
    for group in [ours, theirs] {
        w.declare(group);
        let meta = format!("listRecords org.atgrp.meta {group}");
        host.answer(&meta, &[about("Coast")]);
    }
    let group = |did: &str| {
        let path = format!(
            "/xrpc/social.grain.group.getRules?group={}",
            did.replace('%', "%25")
        );
        let served = &w.served;
        async move {
            let (status, answer) = served.get(&path).await;
            assert_eq!(status, 200, "{answer}");
            answer["group"].clone()
        }
    };
    // Its host names itself, and its DID names the host's address as its
    // #atgrp: members' calls go there, the service its views name.
    sync::group(&w.app, ours).await.unwrap();
    assert_eq!(group(ours).await["host"], format!("{ours}#atgrp"));

    // A host that says it is another's DID, whose document names another
    // address, is not taken at its word: the group names no host to call.
    let other = (200, json!({"did": ours}));
    host.answer("com.atproto.server.describeServer", &[other]);
    sync::group(&w.app, theirs).await.unwrap();
    let named = group(theirs).await;
    assert_eq!(named["did"], theirs.as_str());
    assert!(named.get("host").is_none(), "{named}");
}

#[tokio::test]
async fn a_standing_is_read_again_from_a_connected_groups_host_alone() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    let me = viewer().await;
    w.declare(group);
    let meta = format!("listRecords org.atgrp.meta {group}");
    host.answer(&meta, &[about("Coast")]);
    sync::minute(&w.app).await;
    let asked = json!({"group": group});
    let nowhere = json!({"member": false, "pending": false});

    // Not connected: answered from the index as it is, the group not read,
    // as Grain reads nothing of its roster.
    host.answer(&meta, &[about("Tide")]);
    assert_eq!(w.refresh(&me, asked.clone()).await, (200, nowhere.clone()));
    assert_eq!(w.named(group).as_deref(), Some("Coast"));

    // Connected: read again before the answer.
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    assert_eq!(w.connect(group).await, "connected");
    host.answer(&meta, &[about("Dune")]);
    assert_eq!(w.refresh(&me, asked.clone()).await, (200, nowhere));
    assert_eq!(w.named(group).as_deref(), Some("Dune"));

    // The host failing the read: it fails, and the group is kept as it
    // was, connected still.
    host.answer(&meta, &[error(500, "Unavailable")]);
    let (status, failed) = w.refresh(&me, asked.clone()).await;
    assert_eq!((status, &failed["error"]), (502, &json!("UpstreamFailure")));
    assert_eq!(w.named(group).as_deref(), Some("Dune"));
    assert!(w.connected(group));

    // No group, or no one asking: refused, nothing read.
    for wrong in [json!({"group": "coast"}), json!({})] {
        let (status, refused) = w.refresh(&me, wrong).await;
        assert_eq!((status, &refused["error"]), (400, &json!("InvalidRequest")));
    }
    let path = format!("/xrpc/{}", standing::LXM);
    let (status, _) = w.served.post(&path, &asked).await;
    assert_eq!(status, 401);
    // A server with no index keeps no standing to answer.
    let bare = common::served().await;
    let (status, refused) = bare.post(&path, &asked).await;
    assert_eq!(
        (status, &refused["error"]),
        (501, &json!("MethodNotImplemented"))
    );
}

#[tokio::test]
async fn a_read_called_while_one_is_under_way_waits_for_the_next() {
    let host = host(1).await;
    let group = &host.dids[0];
    let w = serve().await;
    w.declare(group);
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    assert_eq!(w.connect(group).await, "connected");
    let meta = format!("listRecords org.atgrp.meta {group}");
    // Each read of the group lists its meta space once: the name kept
    // says how many read it.
    let names =
        |n: usize| -> Vec<(u16, Value)> { (1..=n).map(|i| about(&i.to_string())).collect() };
    let part = || sync::group_part(&w.app, group);

    // Three at once: the first reads; the other two, called while it
    // did, wait for one read begun after them, not two.
    host.answer(&meta, &names(4));
    let (a, b, c) = tokio::join!(part(), part(), part());
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(w.named(group).as_deref(), Some("2"));

    // A read of the group whole covers a read of its part; not the other
    // way round.
    host.answer(&meta, &names(4));
    let whole = || sync::group(&w.app, group);
    let (a, b, c) = tokio::join!(part(), whole(), part());
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(w.named(group).as_deref(), Some("2"));
    host.answer(&meta, &names(4));
    let (a, b, c) = tokio::join!(part(), part(), whole());
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(w.named(group).as_deref(), Some("3"));

    // A read that failed counts for nothing: the next one called reads.
    let failing = [vec![error(500, "Unavailable")], names(3)].concat();
    host.answer(&meta, &failing);
    let (a, b, c) = tokio::join!(part(), part(), part());
    assert!(a.is_err() && b.is_ok() && c.is_ok());
    assert_eq!(w.named(group).as_deref(), Some("1"));
}

#[tokio::test]
async fn a_forum_is_read_as_its_policy_lets_grain_and_offered_to_connect_where_it_does_not() {
    let host = host(2).await;
    let (group, writer) = (&host.dids[0], &host.dids[1]);
    let w = serve().await;
    let (admin, member) = (viewer().await, viewer().await);
    w.declare(group);
    host.answer(
        &format!("listRecords org.atgrp.meta {group}"),
        &[about("Coast")],
    );
    let scope = json!({"scope": format!("atproto {ADMIN} {ASKS}")});
    host.answer("token authorization_code", &[(200, scope)]);
    let record = |collection: &str, rkey: &str, value: Value| json!({"collection": collection, "rkey": rkey, "cid": cid(), "value": value});
    let forum = grain::space::forum(group);
    let members = json!({"records": [
        record("org.atgrp.role", "admin", json!({"displayName": "Admin", "permissions": [ADMIN]})),
        record("org.atgrp.membership", &admin.did, json!({"roles": ["admin"]})),
        record("org.atgrp.membership", &member.did, json!({"roles": []})),
        record("org.atgrp.membership", writer, json!({"roles": []})),
        // Its forum on redth.at, in the index of its spaces.
        record("org.atgrp.space", "f", json!({"space": forum, "createdAt": "2026-11-25T12:00:00.000Z"})),
    ]});
    host.answer(
        &format!("listRecords org.atgrp.members {group}"),
        &[(200, members)],
    );
    let profile = async |who: &Viewer| {
        let lxm = "social.grain.actor.getProfile";
        let path = format!("/xrpc/{lxm}?actor={}", group.replace('%', "%25"));
        let bearer = format!("Bearer {}", who.token(lxm));
        let (status, out) = w.served.get_with(&path, &bearer).await;
        assert_eq!(status, 200, "{out}");
        out["group"]["viewer"].clone()
    };
    let kept = |column: &str| -> bool {
        let sql = format!("SELECT {column} FROM group_view WHERE did = ?1");
        w.index
            .read(|db| db.query_row(&sql, [group], |r| r.get(0)))
            .unwrap()
    };

    // Members-only, and the session not granted it, as one given before
    // Grain asked: its admin is offered to connect Grain again, its
    // members nothing.
    host.answer(
        "authorizeSpaceSync at.redth.forum",
        &[error(400, "ScopeMissing")],
    );
    assert_eq!(w.connect(group).await, "connected");
    assert!(kept("forum_unread"));
    let connect = format!("{}/groups/connect?group={group}", w.served.base);
    assert_eq!(profile(&admin).await["forumConnectUrl"], connect.as_str());
    assert!(profile(&member).await.get("forumConnectUrl").is_none());

    // Public, as a public circle's: read as anyone though the session was
    // not granted it, its pictures too, a writer whose PDS can't be found
    // passed over, and nothing offered.
    let anyone = (200, json!({"credential": credential()}));
    host.answer("authorizeSpaceSync at.redth.forum anyone", &[anyone]);
    let policy =
        json!({"publicRead": true, "grants": [{"role": "member", "read": true, "write": true}]});
    let published =
        json!({"records": [record("com.atproto.space.policy", "self", json!({"policy": policy}))]});
    host.answer(
        &format!("listRecords at.redth.forum {group}"),
        &[(200, published)],
    );
    let blob = json!({"$type": "blob", "ref": {"$link": atproto::Cid::of_raw(PNG).to_string()}, "mimeType": "image/png", "size": PNG.len()});
    let images =
        json!({"$type": "at.redth.forum.post#images", "images": [{"image": blob, "alt": ""}]});
    let post = json!({"title": "Nova", "createdAt": "2026-11-25T12:00:00.000Z", "embed": images});
    let posts = json!({"records": [record("at.redth.forum.post", "3n56prj3txs2o", post)]});
    host.answer(
        &format!("listRecords at.redth.forum {writer}"),
        &[(200, posts)],
    );
    let wrote = |repo: &str| json!({"$type": "com.atproto.space.defs#repoWrite", "repo": repo, "repoRev": grain::keys::tid(), "data": {"$bytes": "AAAA"}, "spaceRev": grain::keys::tid()});
    let writers = json!({"repos": [wrote("did:web:127.0.0.1%3A1"), wrote(writer)]});
    host.answer("listWriters at.redth.forum", &[(200, writers)]);
    sync::group(&w.app, group).await.unwrap();
    assert!(kept("forum_public") && !kept("forum_as_group") && !kept("forum_unread"));
    assert!(profile(&admin).await.get("forumConnectUrl").is_none());
    let path = format!(
        "/xrpc/social.grain.group.getForumPosts?group={}",
        group.replace('%', "%25")
    );
    let (status, out) = w.served.get(&path).await;
    assert_eq!(status, 200, "{out}");
    let thumb = out["posts"][0]["images"][0]["thumb"].as_str().unwrap();
    // As its host refuses the session the forum, as production's did.
    let ungranted = error(403, "ScopeMissing");
    host.answer("com.atproto.space.getDelegationToken", &[ungranted]);
    // The URL names the loopback group by its DID, escaped as signed: the
    // route reads its path decoded, so the escape is asked escaped again.
    let res = w
        .http
        .get(thumb.replace("%3A", "%253A"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "{thumb}");
    assert_eq!(res.bytes().await.unwrap().to_vec(), PNG);
}

/// A picture: one red pixel, as a PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];
