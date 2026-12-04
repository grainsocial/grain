//! Vouching for people to start groups ([`grain_serve::admission`]), called
//! as the web calls it through HUD: with a service token from the caller,
//! here accounts whose documents the test serves on loopback, so no PDS is
//! needed: three `did:plc`s at a PLC directory faking each one's history
//! (a month old, two days old, and one whose history it fails to give),
//! and a `did:web`, which has none. Cloudflare Turnstile's Siteverify is
//! on loopback too, answering as each token asks. Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

mod common;

use atproto::keys::PublicKey;
use atproto::service_auth::{self, Claims};
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use grain::crypto::P256Key;
use grain_serve::App;
use grain_serve::admission::{self, Admission, Host, Turnstile};
use grain_serve::index::{Index, Label};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const AUD: &str = "did:web:grain.test";
const HOST: &str = "https://groups.test";
const SECRET: &str = "turnstile-secret";
/// The page's hostname, which a token verified must be from.
const PAGE: &str = "grain.test";
const ELIGIBILITY: &str = "/xrpc/social.grain.group.getFounderEligibility";
const ADMISSION: &str = "/xrpc/social.grain.group.getFounderAdmission";
/// Made a month ago.
const OLD: &str = "did:plc:olderolderolderolderolde";
/// Made two days ago.
const NEW: &str = "did:plc:newernewernewernewernewe";
/// Its history the directory fails to give.
const FAILING: &str = "did:plc:failsfailsfailsfailsfail";
/// Its history's first operation says when in a time zone, not UTC.
const ZONED: &str = "did:plc:zonedzonedzonedzonedzone";
const DAY: u64 = 86_400;

/// Each DID whose history the PLC directory was asked for.
type Asked = Arc<Mutex<Vec<String>>>;

struct World {
    served: common::Served,
    index: Arc<Index>,
    /// The key each caller's document names.
    key: P256Key,
    /// A caller at a `did:web`.
    web: String,
    asked: Asked,
    _dir: tempfile::TempDir,
}

/// Serves `router` on loopback: its address.
async fn serve(router: axum::Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    at
}

/// When `secs` ago was, as atproto writes a time.
fn ago(secs: u64) -> String {
    grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
}

/// Siteverify, as Cloudflare answers it: a token `human` verified for the
/// page's action at its hostname, `elsewhere` at another site's, `login`
/// for another action, any other not verified; and none with a secret not
/// the widget's. A token `broken` it fails on. Where it is.
async fn siteverify() -> String {
    let verify = |body: String| async move {
        let form: Vec<(String, String)> = form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        let given = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        if given("secret") != Some(SECRET) {
            let refused = json!({"success": false, "error-codes": ["invalid-input-secret"]});
            return (StatusCode::OK, Json(refused));
        }
        let verified = |action: &str, hostname: &str| json!({"success": true, "action": action, "hostname": hostname, "error-codes": []});
        let said = match given("response") {
            Some("human") => verified(admission::ACTION, PAGE),
            Some("elsewhere") => verified(admission::ACTION, "evil.test"),
            Some("login") => verified("login", PAGE),
            Some("broken") => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({}))),
            _ => json!({"success": false, "error-codes": ["invalid-input-response"]}),
        };
        (StatusCode::OK, Json(said))
    };
    let at = serve(axum::Router::new().route("/siteverify", post(verify))).await;
    format!("http://{at}/siteverify")
}

/// A PLC directory: each DID's document naming `key`, and the audit logs
/// of [`OLD`] and [`NEW`], made a month and two days ago, each with a
/// later operation, and of [`ZONED`], made in a time zone; [`FAILING`]'s
/// log it fails to give. Where it is.
async fn plc(key: &P256Key, asked: Asked) -> String {
    let public = key.public();
    let doc = move |Path(did): Path<String>| {
        let doc = atproto::did::service_document(&did, &public, &[]);
        async move { Json(doc) }
    };
    let log = move |Path(did): Path<String>| {
        asked.lock().unwrap().push(did.clone());
        let op = |secs: u64| json!({"did": did, "nullified": false, "createdAt": ago(secs)});
        let answer = match did.as_str() {
            OLD => Ok(Json(json!([op(30 * DAY), op(DAY)]))),
            NEW => Ok(Json(json!([op(2 * DAY), op(DAY)]))),
            ZONED => Ok(Json(
                json!([{"did": did, "createdAt": "2020-01-01T00:00:00+01:00"}]),
            )),
            _ => Err(StatusCode::INTERNAL_SERVER_ERROR),
        };
        async move { answer }
    };
    let router = axum::Router::new()
        .route("/{did}", get(doc))
        .route("/{did}/log/audit", get(log));
    format!("http://{}", serve(router).await)
}

/// grain-serve as `did:web:grain.test`, vouching to [`HOST`] where
/// `vouching`, and its callers.
async fn world(vouching: bool) -> World {
    world_aged(vouching, admission::OLD_DAYS).await
}

/// [`world`], vouching for accounts `old_days` old.
async fn world_aged(vouching: bool, old_days: u64) -> World {
    let dir = tempfile::tempdir().unwrap();
    let key = P256Key::generate();
    let asked = Asked::default();
    let plc_url = plc(&key, asked.clone()).await;
    // The did:web names where its document is served: at localhost, the
    // one host a did:web with a port is atproto's at.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let web = format!("did:web:localhost%3A{port}");
    let doc = atproto::did::service_document(&web, &key.public(), &[]);
    let serve_doc = move || {
        let doc = doc.clone();
        async move { Json(doc) }
    };
    let router = axum::Router::new().route("/.well-known/did.json", get(serve_doc));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let path = dir.path().to_str().unwrap().to_string();
    let env = grain::env::Env::from_vars(|k| match k {
        "GRAIN_CONFIG_DIR" => Some(format!("{path}/config")),
        "GRAIN_CACHE_DIR" => Some(format!("{path}/cache")),
        "GRAIN_PLC_URL" => Some(plc_url.clone()),
        "GRAIN_DID_WEB_SCHEME" => Some("http".into()),
        "GRAIN_HANDLE_RESOLVER" => Some("http://127.0.0.1:1".into()),
        "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
        _ => None,
    });
    let index = Arc::new(Index::memory().unwrap());
    let admission = match vouching {
        true => Admission {
            key: Some(P256Key::generate()),
            host: Some(Host::at(HOST, None).unwrap()),
            turnstile: Some(Turnstile {
                secret: SECRET.into(),
                hostnames: vec![PAGE.into()],
                api: siteverify().await,
            }),
            old_days,
            ..Admission::default()
        },
        false => Admission {
            old_days,
            ..Admission::default()
        },
    };
    let served = common::served_app(App {
        index: Some(index.clone()),
        did: Some(AUD.into()),
        admission,
        ..App::bare(grain::env::Ctx::new(env))
    })
    .await;
    World {
        served,
        index,
        key,
        web,
        asked,
        _dir: dir,
    }
}

impl World {
    /// A service token from `caller` for `path`'s method, for grain's
    /// appview, as the caller's PDS gives HUD one.
    fn bearer(&self, caller: &str, path: &str) -> String {
        let lxm = path.trim_start_matches("/xrpc/").split('?').next().unwrap();
        let aud = format!("{AUD}#grain_appview");
        let now = grain::keys::now_secs();
        let claims = Claims::new(caller, &aud, Some(lxm), now, 60);
        format!("Bearer {}", service_auth::sign(self.key.keypair(), &claims))
    }

    async fn ask(&self, caller: &str, path: &str) -> (u16, Value) {
        let bearer = self.bearer(caller, path);
        self.served.get_with(path, &bearer).await
    }

    async fn standing(&self, caller: &str) -> Value {
        let (status, answer) = self.ask(caller, ELIGIBILITY).await;
        assert_eq!(status, 200, "{answer}");
        answer
    }

    async fn admit(&self, caller: &str, turnstile: &str) -> (u16, Value) {
        let path = format!("{ADMISSION}?turnstile={turnstile}");
        self.ask(caller, &path).await
    }

    /// `src` labels `caller` `val`.
    fn label(&self, caller: &str, src: &str, val: &str) {
        let label = Label {
            src: src.into(),
            uri: caller.into(),
            val: val.into(),
            neg: false,
            cts: grain::keys::now_iso(),
            exp: None,
        };
        self.index.label(&label).unwrap();
    }

    /// How many times the directory was asked for `did`'s history.
    fn asked(&self, did: &str) -> usize {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|d| *d == did)
            .count()
    }
}

fn error(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["error"].as_str().unwrap_or_default())
}

#[tokio::test]
async fn grain_vouches_for_an_account_a_week_old_on_the_network() {
    let w = world(true).await;
    let old = w.standing(OLD).await;
    let made = old["accountCreatedAt"].as_str().unwrap().to_string();
    assert_eq!(made[..10], ago(30 * DAY)[..10], "the first operation's");
    let known = |eligible: bool, old: bool| {
        json!({
            "eligible": eligible,
            "oldEnough": old,
            "accountAge": "known",
            "accountCreatedAt": made,
            "labeledSpam": false,
            "minimumAgeDays": 7,
            "host": HOST,
        })
    };
    assert_eq!(old, known(true, true));
    assert_eq!(w.admit(OLD, "human").await.0, 200);
    // Asked once: when an account was made never changes.
    w.standing(OLD).await;
    assert_eq!(w.asked(OLD), 1);
    let new = w.standing(NEW).await;
    assert_eq!(
        (new["oldEnough"].clone(), new["eligible"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(
        new["accountCreatedAt"].as_str().unwrap()[..10],
        ago(2 * DAY)[..10]
    );
    assert_eq!(error(&w.admit(NEW, "human").await), (403, "NotEligible"));
}

#[tokio::test]
async fn the_age_grain_asks_for_is_its_settings() {
    let w = world_aged(true, 1).await;
    let new = w.standing(NEW).await;
    let said = (&new["oldEnough"], &new["eligible"], &new["minimumAgeDays"]);
    assert_eq!(said, (&json!(true), &json!(true), &json!(1)));
    assert_eq!(w.admit(NEW, "human").await.0, 200);
}

#[tokio::test]
async fn an_account_with_no_plc_history_or_none_read_is_not_vouched_for() {
    let w = world(true).await;
    let web = w.standing(&w.web).await;
    let unvouched = |age: &str| {
        json!({
            "eligible": false,
            "oldEnough": false,
            "accountAge": age,
            "labeledSpam": false,
            "minimumAgeDays": 7,
            "host": HOST,
        })
    };
    assert_eq!(web, unvouched("noHistory"));
    assert_eq!(error(&w.admit(&w.web, "human").await), (403, "NotEligible"));
    // A directory failing is asked again each time, and nothing is signed.
    assert_eq!(w.standing(FAILING).await, unvouched("unknown"));
    let refused = w.admit(FAILING, "human").await;
    assert_eq!(error(&refused), (503, "AccountAgeUnknown"));
    assert_eq!(w.asked(FAILING), 2);
    // So is one whose history says when in other than UTC.
    assert_eq!(w.standing(ZONED).await, unvouched("unknown"));
}

#[tokio::test]
async fn grains_spam_label_keeps_it_from_vouching() {
    let w = world(true).await;
    // Another labeler's spam is its own.
    w.label(OLD, "did:web:elsewhere.test", "spam");
    assert_eq!(w.standing(OLD).await["eligible"], true);
    w.label(OLD, AUD, "spam");
    let spam = w.standing(OLD).await;
    assert_eq!(
        (spam["labeledSpam"].clone(), spam["eligible"].clone()),
        (json!(true), json!(false))
    );
    assert_eq!(error(&w.admit(OLD, "human").await), (403, "NotEligible"));
}

#[tokio::test]
async fn nothing_is_signed_without_turnstile_verifying_the_pages_token() {
    let w = world(true).await;
    for token in ["robot", "elsewhere", "login", "broken"] {
        let refused = w.admit(OLD, token).await;
        assert_eq!(error(&refused), (403, "TurnstileRefused"), "{token}");
        assert!(refused.1.get("url").is_none());
    }
    // No token at all is the call's mistake.
    assert_eq!(error(&w.ask(OLD, ADMISSION).await), (400, "InvalidRequest"));
}

#[tokio::test]
async fn the_admission_verifies_against_the_did_documents_key() {
    let w = world(true).await;
    let (status, answer) = w.admit(OLD, "human").await;
    assert_eq!(status, 200, "{answer}");
    let url = answer["url"].as_str().unwrap();
    let jwt = url.strip_prefix("https://groups.test/new?admit=").unwrap();
    let (status, doc) = w.served.get("/.well-known/did.json").await;
    assert_eq!(status, 200);
    let method = &doc["verificationMethod"][0];
    assert_eq!(method["id"], format!("{AUD}#atproto"));
    assert_eq!(method["type"], "Multikey");
    let multibase = method["publicKeyMultibase"].as_str().unwrap();
    let key = PublicKey::from_multibase(multibase).unwrap();
    let now = grain::keys::now_secs();
    let claims = service_auth::verify(jwt, &key, now).unwrap();
    let issuer = service_auth::check(&claims, "did:web:groups.test", admission::REDEEM);
    assert_eq!(issuer.unwrap(), AUD);
    let iat = claims.iat.unwrap();
    assert!(iat <= now && now - iat < 60, "made now");
    assert_eq!(claims.exp, iat + 600);
    let jti = claims.jti.unwrap();
    assert!(jti.len() == 32 && jti.bytes().all(|b| b.is_ascii_hexdigit()));
    let part = |n: usize| -> Value {
        let part = jwt.split('.').nth(n).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    };
    assert_eq!(part(0), json!({"typ": "JWT", "alg": "ES256"}));
    assert_eq!(part(1)["sub"], OLD);
    // Each admission is its own.
    let (_, again) = w.admit(OLD, "human").await;
    assert_ne!(again["url"], answer["url"]);
}

#[tokio::test]
async fn only_an_account_asks_and_only_a_server_set_up_vouches() {
    let w = world(true).await;
    let admit = format!("{ADMISSION}?turnstile=human");
    for path in [ELIGIBILITY, admit.as_str()] {
        let refused = w.served.get(path).await;
        assert_eq!(error(&refused), (401, "AuthenticationRequired"), "{path}");
    }
    let bare = world(false).await;
    let answer = bare.standing(OLD).await;
    assert_eq!(answer["eligible"], true);
    assert!(answer.get("host").is_none(), "it vouches to no host");
    let refused = bare.admit(OLD, "human").await;
    assert_eq!(error(&refused), (501, "MethodNotImplemented"));
    let (_, doc) = bare.served.get("/.well-known/did.json").await;
    assert!(doc.get("verificationMethod").is_none(), "it keeps no key");
    // A server with no index answers neither.
    let unindexed = common::served_app(App {
        did: Some(AUD.into()),
        ..App::bare(grain::env::Ctx::new(grain::env::Env::from_vars(|_| None)))
    })
    .await;
    for path in [ELIGIBILITY, admit.as_str()] {
        let refused = unindexed.get(path).await;
        assert_eq!(error(&refused), (501, "MethodNotImplemented"), "{path}");
    }
}
