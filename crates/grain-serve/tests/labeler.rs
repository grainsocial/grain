//! The labeler grain honours: a stand-in on loopback, a `did:web` whose
//! document names its `#atproto_label` key and its stream, sends the
//! labels each test scripts, signed; the index hides and shows what they
//! say, and the CDN of the test's own ([`cdn`]) forgets what they hide.

use crate::cdn;
use crate::common;

use atproto::label::Label;
use atproto::stream::{Frame, Info, LabelEvent, Labels};
use atproto_client::stream::Timing;
use axum::http::StatusCode;
use axum::{Json, Router, routing::get};
use futures::SinkExt;
use grain::crypto::P256Key;
use grain_serve::App;
use grain_serve::index::Index;
use grain_serve::index::labeler::{DEFAULT_VALUES, Heard};
use grain_serve::labeler::{self, Labeler, source};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

const ALICE: &str = "did:plc:alice";
/// Not tracked.
const BOB: &str = "did:plc:bob";
const NOW: &str = "2026-10-31T12:00:00.000Z";
const AVATAR: &str = "bafkreidwslb22nkaxoadyaqlhlxgntmiq4jdenhkbrxhcq6avxlt75br5u";
const PICTURE: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
const PROFILE: &str = "at://did:plc:alice/social.grain.actor.profile/self";
const PHOTO: &str = "at://did:plc:alice/social.grain.photo/3l3qo2vuowo2a";

/// What a connection does next.
enum Step {
    Send(Message),
    Close,
}

/// The stand-in labeler.
struct Stand {
    did: String,
    key: Mutex<P256Key>,
    /// Its document as it answers it now.
    doc: Arc<Mutex<Value>>,
    /// Where its stream is, as its document names it.
    endpoint: String,
    steps: Arc<Mutex<VecDeque<Step>>>,
    /// The URI each connection asked, in turn.
    asks: tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>,
}

/// A document naming `key` as `did`'s labeling key and, if any, `endpoint`
/// as its stream's.
fn document(did: &str, key: &P256Key, endpoint: Option<&str>) -> Value {
    let services: Vec<Value> = endpoint
        .into_iter()
        .map(
            |at| json!({"id": "#atproto_labeler", "type": "AtprotoLabeler", "serviceEndpoint": at}),
        )
        .collect();
    json!({
        "id": did,
        "verificationMethod": [{
            "id": format!("{did}#atproto_label"),
            "type": "Multikey",
            "controller": did,
            "publicKeyMultibase": key.public().to_multibase(),
        }],
        "service": services,
    })
}

/// A labeler serving its document and its stream, the document naming
/// the stream unless `named` is false.
// The handshake callback's error type is tungstenite's, not ours.
#[allow(clippy::result_large_err)]
async fn stand(named: bool) -> Stand {
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let did = format!("did:web:localhost%3A{}", web.local_addr().unwrap().port());
    let stream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", stream.local_addr().unwrap());
    let key = P256Key::generate();
    let doc = document(&did, &key, named.then_some(endpoint.as_str()));
    let doc = Arc::new(Mutex::new(doc));
    let served = doc.clone();
    let app = Router::new().route(
        "/.well-known/did.json",
        get(move || async move {
            let doc = served.lock().unwrap().clone();
            match doc.is_null() {
                true => Err(StatusCode::NOT_FOUND),
                false => Ok(Json(doc)),
            }
        }),
    );
    tokio::spawn(async move { axum::serve(web, app).await.unwrap() });
    let steps: Arc<Mutex<VecDeque<Step>>> = Arc::default();
    let (asked, asks) = mpsc::unbounded_channel();
    let taken = steps.clone();
    tokio::spawn(async move {
        loop {
            let (tcp, _) = stream.accept().await.unwrap();
            let (steps, asked) = (taken.clone(), asked.clone());
            tokio::spawn(async move {
                let callback = |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
                    let _ = asked.send(req.uri().to_string());
                    Ok(res)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, callback).await else {
                    return;
                };
                loop {
                    let step = steps.lock().unwrap().pop_front();
                    match step {
                        Some(Step::Send(frame)) => {
                            if ws.send(frame).await.is_err() {
                                return;
                            }
                        }
                        Some(Step::Close) => {
                            let _ = ws.close(None).await;
                            return;
                        }
                        None => tokio::time::sleep(Duration::from_millis(10)).await,
                    }
                }
            });
        }
    });
    Stand {
        did,
        key: Mutex::new(key),
        doc,
        endpoint,
        steps,
        asks: tokio::sync::Mutex::new(asks),
    }
}

impl Stand {
    /// `val` on `uri`, by this labeler at `cts`, negated if `neg`, signed
    /// with its key.
    fn label(&self, uri: &str, val: &str, neg: bool, cts: &str) -> Label {
        let label = Label {
            neg: neg.then_some(true),
            ..Label::new(&self.did, uri, val, cts)
        };
        label.sign(self.key.lock().unwrap().keypair()).unwrap()
    }

    /// Sends `labels` as the event `seq`.
    fn send(&self, seq: i64, labels: Vec<Label>) {
        let event = LabelEvent::Labels(Labels { seq, labels });
        let frame = Message::Binary(event.to_frame().encode().into());
        self.steps.lock().unwrap().push_back(Step::Send(frame));
    }

    /// Sends word from the labeler, as `OutdatedCursor`.
    fn info(&self, name: &str) {
        let event = LabelEvent::Info(Info {
            name: name.into(),
            message: Some("said".into()),
        });
        let frame = Message::Binary(event.to_frame().encode().into());
        self.steps.lock().unwrap().push_back(Step::Send(frame));
    }

    /// Closes the connection once what is sent before is.
    fn close(&self) {
        self.steps.lock().unwrap().push_back(Step::Close);
    }

    /// Signs with a new key, its document naming it.
    fn rotate(&self) {
        let key = P256Key::generate();
        let doc = document(&self.did, &key, Some(&self.endpoint));
        *self.doc.lock().unwrap() = doc;
        *self.key.lock().unwrap() = key;
    }

    /// Answers its document's address with not found.
    fn unread(&self) {
        *self.doc.lock().unwrap() = Value::Null;
    }

    /// Sends an event of a kind not known here.
    fn later(&self) {
        let info = Info {
            name: "Later".into(),
            message: None,
        };
        let Frame::Message { body, .. } = LabelEvent::Info(info).to_frame() else {
            unreachable!("an event is a message")
        };
        let frame = Frame::Message {
            t: "#later".into(),
            body,
        };
        let frame = Message::Binary(frame.encode().into());
        self.steps.lock().unwrap().push_back(Step::Send(frame));
    }

    /// The URI the next connection asks.
    async fn asked(&self) -> String {
        let mut asks = self.asks.lock().await;
        tokio::time::timeout(Duration::from_secs(10), asks.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

/// The context grain-serve reads the stand-in's document with: a `did:web`
/// over http, at a private address.
fn ctx(dir: &std::path::Path) -> grain::env::Ctx {
    let path = dir.to_str().unwrap().to_string();
    let env = grain::env::Env::from_vars(|k| match k {
        "GRAIN_CONFIG_DIR" => Some(format!("{path}/config")),
        "GRAIN_CACHE_DIR" => Some(format!("{path}/cache")),
        "GRAIN_DID_WEB_SCHEME" => Some("http".into()),
        "GRAIN_HANDLE_RESOLVER" => Some("http://127.0.0.1:1".into()),
        "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
        _ => None,
    });
    grain::env::Ctx::new(env)
}

fn fast() -> Timing {
    Timing {
        retry: Duration::from_millis(10),
        retry_max: Duration::from_millis(80),
        // The stand-in answers no ping: never silent that long in a test.
        idle: Duration::from_secs(60),
    }
}

async fn wait_until(mut f: impl FnMut() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("condition never held");
}

fn blob(cid: &str) -> Value {
    json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1})
}

/// grain-serve following the stand-in into an index holding Alice's
/// profile and a photo, serving reads of it, its CDN the test's own.
struct World {
    labeler: Stand,
    index: Arc<Index>,
    cdn: cdn::Stand,
    served: common::Served,
    ctx: grain::env::Ctx,
    _dir: tempfile::TempDir,
    /// What follows the labeler.
    following: tokio::task::JoinHandle<()>,
}

/// The values grain takes of a labeler that names none.
fn defaults() -> Vec<String> {
    DEFAULT_VALUES.map(String::from).to_vec()
}

async fn world(named: bool) -> World {
    let dir = tempfile::tempdir().unwrap();
    let labeler = stand(named).await;
    let index = Arc::new(Index::memory().unwrap());
    index.track(ALICE).unwrap();
    let records = [
        (
            PROFILE,
            json!({"displayName": "Alice", "avatar": blob(AVATAR)}),
        ),
        (
            PHOTO,
            json!({"photo": blob(PICTURE), "alt": "", "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW}),
        ),
    ];
    for (uri, mut record) in records {
        let collection = uri.split('/').nth(3).unwrap();
        record["$type"] = collection.into();
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        index.put(uri, &cid, &record).unwrap();
    }
    let cdn = cdn::stand().await;
    cdn.keep(&index, 0);
    let ctx = ctx(dir.path());
    let app = App {
        index: Some(index.clone()),
        ..App::bare(ctx.clone())
    };
    let served = common::served_app(app).await;
    let labeled = Labeler {
        did: labeler.did.clone(),
        values: defaults(),
    };
    let follow = labeler::follow(index.clone(), ctx.clone(), labeled, fast(), Duration::ZERO);
    let following = tokio::spawn(follow);
    World {
        labeler,
        index,
        cdn,
        served,
        ctx,
        _dir: dir,
        following,
    }
}

impl World {
    fn shown(&self, uri: &str) -> bool {
        !self.index.shown_images(uri).unwrap().is_empty()
    }

    /// Follows `stand` too, for `values`.
    fn follow(&self, stand: &Stand, values: &[&str]) {
        let labeled = Labeler {
            did: stand.did.clone(),
            values: values.iter().map(|v| v.to_string()).collect(),
        };
        let (index, ctx) = (self.index.clone(), self.ctx.clone());
        tokio::spawn(labeler::follow(index, ctx, labeled, fast(), Duration::ZERO));
    }

    async fn profile(&self) -> (u16, Value) {
        let path = format!("/xrpc/social.grain.actor.getProfile?actor={ALICE}");
        self.served.get(&path).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_taken_down_is_hidden_and_purged_until_the_label_is_negated() {
    let w = world(true).await;
    // Followed for the first time: from its live tip.
    assert!(w.labeler.asked().await.ends_with("subscribeLabels"));
    assert!(w.shown(PHOTO));
    let down = w
        .labeler
        .label(PHOTO, "!takedown", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(1, vec![down]);
    wait_until(|| !w.shown(PHOTO)).await;
    w.cdn.until(|s| s.purged() == s.urls(ALICE, PICTURE)).await;
    // Its account, and the rest of what it has, stay.
    assert!(w.shown(PROFILE));
    assert_eq!(w.profile().await.0, 200);
    let labels = w.index.network_labels_on(ALICE).unwrap();
    let said: Vec<_> = labels
        .iter()
        .map(|l| (l.src.as_str(), l.uri.as_str(), l.val.as_str()))
        .collect();
    assert_eq!(said, [(w.labeler.did.as_str(), PHOTO, "!takedown")]);

    let up = w
        .labeler
        .label(PHOTO, "!takedown", true, "2026-11-02T00:00:00.000Z");
    w.labeler.send(2, vec![up]);
    wait_until(|| w.shown(PHOTO)).await;
    assert!(w.index.network_labels_on(ALICE).unwrap().is_empty());
    // Where it was read to is kept.
    let source = source(&w.labeler.did);
    wait_until(|| w.index.cursor(&source).unwrap() == Some(2)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_taken_down_or_suspended_is_hidden_until_it_is_back() {
    let w = world(true).await;
    w.labeler.asked().await;
    assert_eq!(w.profile().await.0, 200);
    let down = w
        .labeler
        .label(ALICE, "!takedown", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(1, vec![down]);
    wait_until(|| !w.shown(PROFILE)).await;
    let (code, body) = w.profile().await;
    assert_eq!(
        (code, body["error"].as_str()),
        (400, Some("AccountTakedown"))
    );
    assert!(!w.shown(PHOTO));
    let mut purged = w.cdn.urls(ALICE, AVATAR);
    purged.extend(w.cdn.urls(ALICE, PICTURE));
    purged.sort();
    w.cdn.until(|s| s.purged() == purged).await;

    let up = w
        .labeler
        .label(ALICE, "!takedown", true, "2026-11-02T00:00:00.000Z");
    w.labeler.send(2, vec![up]);
    wait_until(|| w.shown(PROFILE)).await;
    assert_eq!(w.profile().await.0, 200);

    // Suspended a while: hidden until it lapses; one lapsed hides nothing.
    let later = "2999-01-01T00:00:00.000Z";
    let suspended = Label {
        exp: Some(later.into()),
        ..Label::new(
            &w.labeler.did,
            ALICE,
            "!suspend",
            "2026-11-03T00:00:00.000Z",
        )
    };
    let suspended = suspended
        .sign(w.labeler.key.lock().unwrap().keypair())
        .unwrap();
    w.labeler.send(3, vec![suspended]);
    wait_until(|| !w.shown(PROFILE)).await;
    let lapsed = Label {
        exp: Some("2026-11-05T00:00:00.000Z".into()),
        ..Label::new(
            &w.labeler.did,
            ALICE,
            "!suspend",
            "2026-11-04T00:00:00.000Z",
        )
    };
    let lapsed = lapsed
        .sign(w.labeler.key.lock().unwrap().keypair())
        .unwrap();
    w.labeler.send(4, vec![lapsed]);
    wait_until(|| w.shown(PROFILE)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_hidden_is_left_out_until_the_label_is_negated() {
    let w = world(true).await;
    w.labeler.asked().await;
    let hide = w
        .labeler
        .label(ALICE, "!hide", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(1, vec![hide]);
    wait_until(|| !w.shown(PROFILE)).await;
    assert!(!w.shown(PHOTO));
    let (code, body) = w.profile().await;
    assert_eq!(
        (code, body["error"].as_str()),
        (400, Some("AccountTakedown"))
    );

    let shown = w
        .labeler
        .label(ALICE, "!hide", true, "2026-11-02T00:00:00.000Z");
    w.labeler.send(2, vec![shown]);
    wait_until(|| w.shown(PROFILE)).await;
    assert!(w.shown(PHOTO));
    assert_eq!(w.profile().await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_grain_does_not_take_is_left() {
    let w = world(true).await;
    w.labeler.asked().await;
    let post = "at://did:plc:alice/app.bsky.feed.post/3l3qo2vuowo2a";
    let forged = Label::new(&w.labeler.did, PROFILE, "!hide", "2026-11-01T00:00:00.000Z");
    let forged = forged.sign(P256Key::generate().keypair()).unwrap();
    let another = Label::new(
        "did:plc:another",
        PROFILE,
        "!hide",
        "2026-11-01T00:00:00.000Z",
    );
    let another = another
        .sign(w.labeler.key.lock().unwrap().keypair())
        .unwrap();
    w.labeler.send(
        1,
        vec![
            // A value grain takes of no labeler that names none.
            w.labeler
                .label(PHOTO, "spam", false, "2026-11-01T00:00:00.000Z"),
            // Another app's record, and an account grain does not track.
            w.labeler
                .label(post, "!takedown", false, "2026-11-01T00:00:00.000Z"),
            w.labeler
                .label(BOB, "!takedown", false, "2026-11-01T00:00:00.000Z"),
            // Not signed by the labeler's key, nor its own.
            forged,
            another,
        ],
    );
    // What follows is taken: what came before it was left.
    let hide = w
        .labeler
        .label(PHOTO, "!hide", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(2, vec![hide.clone()]);
    wait_until(|| !w.shown(PHOTO)).await;
    assert!(w.shown(PROFILE));
    let labels = w.index.network_labels_on(ALICE).unwrap();
    let said: Vec<_> = labels
        .iter()
        .map(|l| (l.uri.as_str(), l.val.as_str()))
        .collect();
    assert_eq!(said, [(PHOTO, "!hide")]);
    w.cdn.until(|s| s.purged() == s.urls(ALICE, PICTURE)).await;
    // Heard again, or older than what was heard, it changes nothing.
    assert_eq!(
        w.index.hear_label(&hide, &defaults()).unwrap(),
        Heard::Kept { hidden: true }
    );
    let older = w
        .labeler
        .label(PHOTO, "!hide", true, "2026-10-01T00:00:00.000Z");
    assert_eq!(
        w.index.hear_label(&older, &defaults()).unwrap(),
        Heard::Stale
    );
    let spam = w
        .labeler
        .label(PHOTO, "spam", false, "2026-11-01T00:00:00.000Z");
    assert_eq!(w.index.hear_label(&spam, &defaults()).unwrap(), Heard::Left);
    assert!(!w.shown(PHOTO));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_rotated_is_read_again() {
    let w = world(true).await;
    w.labeler.asked().await;
    w.labeler.rotate();
    let down = w
        .labeler
        .label(PHOTO, "!takedown", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(1, vec![down]);
    wait_until(|| !w.shown(PHOTO)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn where_it_was_read_to_is_resumed_and_a_cursor_lost_given_up() {
    let w = world(true).await;
    w.labeler.asked().await;
    w.labeler.send(7, vec![]);
    w.labeler.close();
    assert!(
        w.labeler
            .asked()
            .await
            .ends_with("subscribeLabels?cursor=7")
    );
    // A cursor it no longer keeps: followed from the live tip.
    w.labeler.info("OutdatedCursor");
    w.labeler.close();
    let source = source(&w.labeler.did);
    assert!(w.labeler.asked().await.ends_with("subscribeLabels"));
    wait_until(|| w.index.cursor(&source).unwrap().is_none()).await;
    // Dropped, it is done.
    w.following.abort();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_label_its_labeler_cannot_vouch_for_is_left() {
    let w = world(true).await;
    w.labeler.asked().await;
    // Its document gone, a label its key held does not check is left.
    w.labeler.unread();
    let forged = Label::new(&w.labeler.did, PHOTO, "!takedown", NOW);
    let forged = forged.sign(P256Key::generate().keypair()).unwrap();
    w.labeler.send(1, vec![forged]);
    // A kind of event not known here is passed by.
    w.labeler.later();
    w.labeler.send(2, vec![]);
    let source = source(&w.labeler.did);
    wait_until(|| w.index.cursor(&source).unwrap() == Some(2)).await;
    assert!(w.shown(PHOTO));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_labeler_naming_no_stream_is_asked_again() {
    let w = world(false).await;
    // Its document names its stream later.
    tokio::time::sleep(Duration::from_millis(100)).await;
    w.labeler.rotate();
    assert!(w.labeler.asked().await.ends_with("subscribeLabels"));
    let down = w
        .labeler
        .label(PHOTO, "!takedown", false, "2026-11-01T00:00:00.000Z");
    w.labeler.send(1, vec![down]);
    wait_until(|| !w.shown(PHOTO)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_labeler_undoes_only_its_own_and_is_taken_for_its_values_alone() {
    let w = world(true).await;
    w.labeler.asked().await;
    // Another, followed for `!takedown` alone, from its own live tip.
    let other = stand(true).await;
    w.follow(&other, &["!takedown"]);
    assert!(other.asked().await.ends_with("subscribeLabels"));
    let (one, two, three) = (
        "2026-11-01T00:00:00.000Z",
        "2026-11-02T00:00:00.000Z",
        "2026-11-03T00:00:00.000Z",
    );
    // Both take the photo down; the first lifts its own: still down.
    w.labeler
        .send(1, vec![w.labeler.label(PHOTO, "!takedown", false, one)]);
    other.send(1, vec![other.label(PHOTO, "!takedown", false, one)]);
    let said = || w.index.network_labels_on(ALICE).unwrap().len();
    wait_until(|| said() == 2).await;
    w.labeler
        .send(2, vec![w.labeler.label(PHOTO, "!takedown", true, two)]);
    wait_until(|| said() == 1).await;
    assert!(!w.shown(PHOTO));
    let left = w.index.network_labels_on(ALICE).unwrap();
    assert_eq!(left[0].src, other.did);
    // Its `!hide` is not a value it is followed for: left.
    other.send(
        2,
        vec![
            other.label(PROFILE, "!hide", false, two),
            other.label(PHOTO, "!takedown", true, three),
        ],
    );
    wait_until(|| w.shown(PHOTO)).await;
    assert!(w.shown(PROFILE));
    assert_eq!(said(), 0);
    // Each read to where it was, apart.
    let (mine, theirs) = (source(&w.labeler.did), source(&other.did));
    wait_until(|| w.index.cursor(&theirs).unwrap() == Some(2)).await;
    assert_eq!(w.index.cursor(&mine).unwrap(), Some(2));
}
