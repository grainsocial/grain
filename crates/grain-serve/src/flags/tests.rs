use super::*;
use axum::Router;
use axum::extract::State as Given;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::get;
use serde_json::json;
use std::sync::Mutex;

const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";

/// HUD's answer, of each `(app, flag, all, dids)`.
fn answer(flags: &[(&str, &str, bool, &[&str])]) -> serde_json::Value {
    let flags: Vec<_> = flags
        .iter()
        .map(|(app, flag, all, dids)| {
            let dids: Vec<_> = dids.iter().map(|did| json!({ "did": did })).collect();
            json!({"app": app, "flag": flag, "description": "x", "state": {"all": all, "dids": dids}})
        })
        .collect();
    json!({ "flags": flags })
}

#[test]
fn hud_says_each_gated_flags_state() {
    let said = answer(&[
        ("grain.social", MODERATION_INBOX, false, &[ALICE, BOB]),
        ("other.app", MODERATION_INBOX, true, &[]),
        ("grain.social", PRIVATE_ACCOUNTS, false, &[BOB]),
    ]);
    let states = read(&said).unwrap();
    assert_eq!(
        states,
        [
            (
                MODERATION_INBOX,
                State {
                    all: false,
                    dids: vec![ALICE.into(), BOB.into()]
                }
            ),
            (
                PRIVATE_ACCOUNTS,
                State {
                    all: false,
                    dids: vec![BOB.into()]
                }
            ),
            (CLOSE_FRIENDS, State::default())
        ]
    );
    // One HUD does not declare is off: another app's is not Grain's.
    let undeclared = read(&answer(&[("other.app", MODERATION_INBOX, true, &[])])).unwrap();
    let off = [
        (MODERATION_INBOX, State::default()),
        (PRIVATE_ACCOUNTS, State::default()),
        (CLOSE_FRIENDS, State::default()),
    ];
    assert_eq!(undeclared, off);
    let all = read(&answer(&[("grain.social", MODERATION_INBOX, true, &[])])).unwrap();
    assert!(all[0].1.all);
    assert!(read(&json!({"flag": []})).is_err());
}

#[test]
fn the_index_keeps_each_gate_as_hud_said() {
    let index = Index::memory().unwrap();
    let on = |did| index.flag_on(MODERATION_INBOX, did).unwrap();
    assert!(on(ALICE), "no gate kept, gating nothing");
    index.gate(&GATED).unwrap();
    assert!(!on(ALICE), "gated, until HUD answers");
    let alice = State {
        all: false,
        dids: vec![ALICE.into()],
    };
    index.set_flags(&[(MODERATION_INBOX, alice)]).unwrap();
    assert!((on(ALICE), on(BOB)) == (true, false));
    // Gated again, as on starting, it stays as HUD last said.
    index.gate(&GATED).unwrap();
    assert!(on(ALICE));
    let everyone = State {
        all: true,
        dids: vec![],
    };
    index.set_flags(&[(MODERATION_INBOX, everyone)]).unwrap();
    assert!(on(BOB));
    index
        .set_flags(&[(MODERATION_INBOX, State::default())])
        .unwrap();
    assert!(!on(ALICE), "off for all, members gone");
    index.ungate(&GATED).unwrap();
    assert!(on(BOB));
}

/// A stand-in HUD: the requests it was sent, answering each with `body`.
#[derive(Default)]
struct StandIn {
    seen: Mutex<Vec<(Uri, HeaderMap)>>,
    body: Mutex<(u16, String)>,
}

async fn heard(
    Given(hud): Given<Arc<StandIn>>,
    uri: Uri,
    headers: HeaderMap,
) -> (StatusCode, String) {
    hud.seen.lock().unwrap().push((uri, headers));
    let (status, body) = hud.body.lock().unwrap().clone();
    (StatusCode::from_u16(status).unwrap(), body)
}

async fn stand_in(status: u16, body: &serde_json::Value) -> (Arc<StandIn>, String) {
    let hud = Arc::new(StandIn::default());
    *hud.body.lock().unwrap() = (status, body.to_string());
    let app = Router::new()
        .route("/xrpc/{nsid}", get(heard))
        .with_state(hud.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (hud, url)
}

#[tokio::test]
async fn hud_is_asked_as_grain_serve() {
    let said = answer(&[("grain.social", MODERATION_INBOX, false, &[ALICE])]);
    let (stand, url) = stand_in(200, &said).await;
    let key = P256Key::generate();
    let hud = Hud {
        url: format!("{url}/"),
        did: "did:web:hud.test".into(),
    };
    let http = reqwest::Client::new();
    let states = ask(&http, &hud, "did:web:grain.test", &key).await.unwrap();
    assert_eq!(states[0].1.dids, [ALICE]);
    let (uri, headers) = stand.seen.lock().unwrap()[0].clone();
    assert_eq!(uri.path(), "/xrpc/place.hud.getFlags");
    assert_eq!(uri.query(), Some("app=grain.social"));
    let bearer = headers["authorization"].to_str().unwrap();
    let token = bearer.strip_prefix("Bearer ").unwrap();
    let now = grain::keys::now_secs();
    let claims = atproto::service_auth::verify(token, &key.public(), now).unwrap();
    assert_eq!(
        (
            claims.iss.as_str(),
            claims.aud.as_str(),
            claims.lxm.as_deref()
        ),
        ("did:web:grain.test", "did:web:hud.test", Some(GET_FLAGS))
    );
    // A refusal is no answer.
    *stand.body.lock().unwrap() = (403, "{}".into());
    assert!(ask(&http, &hud, "did:web:grain.test", &key).await.is_err());
}

#[tokio::test]
async fn flags_are_kept_as_hud_answers() {
    let said = answer(&[("grain.social", MODERATION_INBOX, false, &[ALICE])]);
    let (_, url) = stand_in(200, &said).await;
    let index = Arc::new(Index::memory().unwrap());
    let hud = Hud {
        url,
        did: "did:web:hud.test".into(),
    };
    let http = reqwest::Client::new();
    let key = Some(P256Key::generate());
    let started = start(
        index.clone(),
        http.clone(),
        Some(hud),
        "did:web:grain.test".into(),
        key,
    );
    assert!(started.unwrap());
    for _ in 0..500 {
        if index.flag_on(MODERATION_INBOX, ALICE).unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(index.flag_on(MODERATION_INBOX, ALICE).unwrap());
    assert!(!index.flag_on(MODERATION_INBOX, BOB).unwrap());
    // With no HUD, nothing is gated.
    assert!(!start(index.clone(), http, None, String::new(), None).unwrap());
    assert!(index.flag_on(MODERATION_INBOX, BOB).unwrap());
}

#[tokio::test]
async fn a_hud_not_answering_leaves_the_gate_shut() {
    let (_, url) = stand_in(500, &json!({})).await;
    let index = Arc::new(Index::memory().unwrap());
    let hud = Hud {
        url,
        did: "did:web:hud.test".into(),
    };
    let key = Some(P256Key::generate());
    let http = reqwest::Client::new();
    assert!(
        start(
            index.clone(),
            http,
            Some(hud),
            "did:web:grain.test".into(),
            key
        )
        .unwrap()
    );
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!index.flag_on(MODERATION_INBOX, ALICE).unwrap());
}
