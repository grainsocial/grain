//! The classifiers, scoring against a Clef of the test's own, which keeps
//! every request it is sent and answers each with the next reply it was
//! given, or else with the scores it was set to give, and a CDN that
//! serves every image as a large red PNG ([`crate::common::clef`]).

use crate::common::clef::{Drawn, Fake, MISSING, TOKEN, serve};
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use grain::env::{Ctx, Env};
use grain_serve::App;
use grain_serve::cdn::Cdn;
use grain_serve::classify::classifiers::{ALL, Classifier, Subject};
use grain_serve::classify::clef::{self, Config, Tries};
use grain_serve::classify::{Classify, Scored, Timing};
use grain_serve::index::moderation::NewReport;
use grain_serve::index::{Index, Label};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NOW: &str = "2026-10-31T12:00:00.000Z";
const ALICE: &str = "did:plc:alice";
const LABELER: &str = "did:web:grain.test";

// Blobs' CIDs, each the raw CID of its name: real ones, as the index
// takes a blob only with a CID in its $link.
const PHOTO: &str = "bafkreicvyzgq7tlptvpxzauasocx4p673juepc5u5g6sjveb544ry6ae5a";
const OTHER: &str = "bafkreigzfgfbbunqonmdpxcl3bo2yza3b46o6j5epzovhjkpf47vwl6p7i";
const TWO: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
const THREE: &str = "bafkreielloo3bqj5wjbfnsbjvi3evkimnuxlummlsizkjk4tco4vju2vl4";
const STORY: &str = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";

struct World {
    index: Arc<Index>,
    fake: Arc<Fake>,
    /// The images the CDN was asked for, by preset and CID.
    drawn: Drawn,
    clef: Config,
    cdn: Cdn,
    /// Resolves DIDs at a PLC directory of the test's own, caching what it
    /// resolves in a directory of its own: one shared across the tests,
    /// or kept from a run before, would answer DIDs it never asks for.
    ctx: Ctx,
    /// The DIDs it was asked for.
    resolved: Asked,
    /// The DIDs their host was asked the status of.
    statuses: Asked,
    _cache: tempfile::TempDir,
}

/// A DID hosted by Bridgy Fed, by its DID document alone.
const HOSTED: &str = "did:plc:hosted";
/// A DID the PLC directory has never heard of.
const UNKNOWN: &str = "did:plc:unknown";
/// A DID hosted by Bridgy Fed whose document fails to be read once.
const FLAKY: &str = "did:plc:flaky";
/// A DID whose document is never answered.
const HANGING: &str = "did:plc:hanging";
/// Accounts their host has no more of, holds deactivated, and took down;
/// holds as it names that says nothing of it; and cannot answer for.
const GONE: &str = "did:plc:gone";
const PAUSED: &str = "did:plc:paused";
const TAKEN: &str = "did:plc:taken";
const THROTTLED: &str = "did:plc:throttled";
const DOWN: &str = "did:plc:down";

/// The DIDs a PLC directory was asked for.
type Asked = Arc<Mutex<Vec<String>>>;

/// A PLC directory: every DID is on [`host`], but for [`HOSTED`] and
/// [`FLAKY`], on Bridgy Fed's PDS, [`UNKNOWN`], which it has no document
/// for, and [`HANGING`], which it never answers for.
async fn plc(asked: Asked, host: String) -> String {
    let app = axum::Router::new().route(
        "/{did}",
        axum::routing::get(move |Path(did): Path<String>| async move {
            let times = {
                let mut asked = asked.lock().unwrap();
                asked.push(did.clone());
                asked.iter().filter(|d| **d == did).count()
            };
            let pds = match did.as_str() {
                UNKNOWN => return Err(StatusCode::NOT_FOUND),
                FLAKY if times == 1 => return Err(StatusCode::BAD_GATEWAY),
                HANGING => std::future::pending().await,
                HOSTED | FLAKY => "https://atproto.brid.gy".to_string(),
                _ => host,
            };
            let service = json!({"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": pds});
            Ok(axum::Json(json!({"id": did, "service": [service]})))
        }),
    );
    serve(app).await
}

/// The host of every account not on Bridgy Fed, answering only what it
/// holds each at, as `getRepoStatus` says: [`GONE`] it has no repo for,
/// [`PAUSED`] is deactivated, [`TAKEN`] taken down and [`THROTTLED`]
/// throttled, it fails for [`DOWN`], and the rest are active. Each DID
/// asked after is kept in `asked`.
async fn host(asked: Asked) -> String {
    let app = axum::Router::new().route(
        "/xrpc/com.atproto.sync.getRepoStatus",
        axum::routing::get(
            move |Query(q): Query<std::collections::HashMap<String, String>>| async move {
                let did = q["did"].clone();
                asked.lock().unwrap().push(did.clone());
                let inactive =
                    |status: &str| json!({"did": did, "active": false, "status": status});
                match did.as_str() {
                    GONE => {
                        let body = json!({"error": "RepoNotFound", "message": "no repo"});
                        (StatusCode::BAD_REQUEST, axum::Json(body))
                    }
                    PAUSED => (StatusCode::OK, axum::Json(inactive("deactivated"))),
                    TAKEN => (StatusCode::OK, axum::Json(inactive("takendown"))),
                    THROTTLED => (StatusCode::OK, axum::Json(inactive("throttled"))),
                    DOWN => {
                        let body = json!({"error": "InternalServerError", "message": "down"});
                        (StatusCode::BAD_GATEWAY, axum::Json(body))
                    }
                    _ => (
                        StatusCode::OK,
                        axum::Json(json!({"did": did, "active": true})),
                    ),
                }
            },
        ),
    );
    serve(app).await
}

async fn world() -> World {
    let (fake, clef) = crate::common::clef::clef().await;
    let (cdn, drawn) = crate::common::clef::cdn().await;
    let resolved: Asked = Arc::default();
    let statuses: Asked = Arc::default();
    let plc_url = plc(resolved.clone(), host(statuses.clone()).await).await;
    let cache = tempfile::tempdir().unwrap();
    let cache_dir = cache.path().to_str().unwrap().to_string();
    let ctx = Ctx::new(Env::from_vars(|name| match name {
        "GRAIN_PLC_URL" => Some(plc_url.clone()),
        "GRAIN_CACHE_DIR" => Some(cache_dir.clone()),
        // The host is on loopback.
        "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
        _ => None,
    }));
    let index = Arc::new(Index::memory().unwrap());
    index.track(ALICE).unwrap();
    index.set_handle(ALICE, "alice.test").unwrap();
    World {
        index,
        fake,
        drawn,
        clef,
        cdn,
        ctx,
        resolved,
        statuses,
        _cache: cache,
    }
}

/// Timing for tests: an account settles at once, a story is held a
/// moment, and nothing waits long.
pub fn quick() -> Timing {
    Timing {
        settle: Duration::from_millis(20),
        retry: Duration::from_millis(1),
        attempts: 2,
        clef: Tries {
            attempts: 2,
            backoff: Duration::from_millis(1),
        },
        hold: Duration::from_millis(500),
        pending: Duration::from_millis(50),
    }
}

pub fn classifier(name: &str) -> &'static Classifier {
    ALL.iter().find(|c| c.name == name).unwrap()
}

/// Whether `body`, a request to Clef, is one of `c`'s.
pub fn asks(c: &Classifier, body: &Value) -> bool {
    c.questions.iter().any(|q| body["questions"] == q())
}

fn blob(cid: &str) -> Value {
    json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/png", "size": 1000})
}

impl World {
    fn classify(&self, clef: Option<Config>, labeler: Option<&str>) -> Classify {
        let app = App {
            index: Some(self.index.clone()),
            did: labeler.map(Into::into),
            cdn: self.cdn.clone(),
            ..App::bare(self.ctx.clone())
        };
        Classify {
            app: Arc::new(app),
            clef,
            timing: quick(),
            sweep: 0,
        }
    }

    /// Puts `photo` in `gallery` at `position`.
    fn item(&self, rkey: &str, gallery: &str, photo: &str, position: usize) -> String {
        let record = json!({"gallery": gallery, "item": photo, "position": position});
        self.put(ALICE, "social.grain.gallery.item", rkey, record)
    }

    /// The genres `gallery` is in, each with whether its hashtags and
    /// whether its scores put it there.
    fn genres(&self, gallery: &str) -> Vec<(String, bool, bool)> {
        self.index.read(|db| {
            let sql =
                "SELECT genre, tagged, scored FROM gallery_genre WHERE gallery = ?1 ORDER BY genre";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([gallery], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
            rows.unwrap().map(Result::unwrap).collect()
        })
    }

    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        record["createdAt"] = NOW.into();
        let cid = atproto::Cid::of_cbor(record.to_string().as_bytes()).to_string();
        self.index.put_at(&uri, &cid, &record, NOW).unwrap();
        uri
    }

    fn photo(&self, rkey: &str, cid: &str) -> String {
        let record = json!({"photo": blob(cid), "aspectRatio": {"width": 4, "height": 3}});
        self.put(ALICE, "social.grain.photo", rkey, record)
    }

    fn gallery(&self, rkey: &str, title: &str) -> String {
        let record = json!({"title": title, "description": "Fog over the bay at dawn"});
        self.put(ALICE, "social.grain.gallery", rkey, record)
    }

    /// Alice's story `rkey`, its picture the blob `media`, and its clip
    /// `video`'s if it has one.
    fn story(&self, rkey: &str, media: &str, video: Option<&str>) -> String {
        let mut record = json!({"media": blob(media), "aspectRatio": {"width": 9, "height": 16}});
        if let Some(video) = video {
            let file = json!({"$type": "blob", "ref": {"$link": video}, "mimeType": "video/mp4", "size": 9000});
            record["video"] = json!({ "file": file });
        }
        self.put(ALICE, "social.grain.story", rkey, record)
    }

    fn profile(&self, did: &str, bio: &str) {
        let record = json!({"displayName": "Alice", "description": bio});
        self.put(did, "social.grain.actor.profile", "self", record);
    }

    fn label(&self, uri: &str, val: &str, neg: bool) {
        let label = Label {
            src: LABELER.into(),
            uri: uri.into(),
            val: val.into(),
            neg,
            cts: NOW.into(),
            exp: None,
        };
        self.index.label(&label).unwrap();
    }

    /// The reports filed, each as its subject, label, reason and reporter.
    fn reports(&self) -> Vec<(String, String, String, String)> {
        self.index.read(|db| {
            let sql = "SELECT subject_uri, label, reason, reported_by FROM report ORDER BY id -- scans: report, a test's own";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
            rows.unwrap().map(Result::unwrap).collect()
        })
    }

    fn report(&self, subject: &str, label: &str) {
        self.index.writing(|db| {
            let sql =
                "INSERT INTO report (subject_uri, subject_did, label, reported_by, created_at)
                       VALUES (?1, ?2, ?3, 'did:plc:someone', ?4)";
            db.execute(sql, [subject, ALICE, label, NOW]).unwrap();
        });
    }

    /// The values of the labels on `uri`, and who gave each.
    fn labels(&self, uri: &str) -> Vec<(String, String)> {
        let labels = self.index.labels(uri).unwrap();
        labels.into_iter().map(|l| (l.src, l.val)).collect()
    }

    /// The labels given or negated on `uri`, in order, each its value,
    /// whether it is a negation, and why it was given, if grain gave it of
    /// its own.
    fn given(&self, uri: &str) -> Vec<(String, bool, Option<String>)> {
        self.index.read(|db| {
            let sql = "SELECT val, neg, reason FROM label WHERE uri = ?1 ORDER BY id";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([uri], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
            rows.unwrap().map(Result::unwrap).collect()
        })
    }

    /// The labels `did` was told were put on what is theirs, in order.
    fn notices(&self, did: &str) -> Vec<String> {
        self.index.read(|db| {
            let sql = "SELECT label FROM moderation_notice WHERE recipient = ?1
                         AND reason = 'moderation-labeled' ORDER BY created_at, uri
                         -- sorts: moderation_notice, a test's own";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([did], |r| r.get(0));
            rows.unwrap().map(Result::unwrap).collect()
        })
    }

    /// Waits, a while at most, for `done` to hold.
    async fn until(&self, done: impl Fn(&World) -> bool) {
        for _ in 0..500 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never happened");
    }
}

/// Asked, and whether a report was filed and a label given.
fn asked(filed: bool, labeled: bool) -> Scored {
    Scored::Asked { filed, labeled }
}

#[tokio::test]
async fn with_no_labeler_to_report_as_nothing_is_reported() {
    let w = world().await;
    let photo = w.photo("p1", PHOTO);
    w.fake.scores(0.9);
    let classify = w.classify(Some(w.clef.clone()), None);
    let scored = classify.score(classifier("nsfw"), &photo, ALICE).await;
    assert_eq!(scored.unwrap(), asked(false, false));
    assert!(w.reports().is_empty());
    assert!(w.labels(&photo).is_empty());
    assert!(w.index.classification("nsfw", &photo).unwrap().is_some());
}

#[tokio::test]
async fn a_photo_past_its_threshold_is_labeled_and_reported_once() {
    let w = world().await;
    let photo = w.photo("p1", PHOTO);
    // Under `explicit`'s sure score: reported for a person.
    w.fake.scores(0.89);
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let nsfw = classifier("nsfw");
    let scored = classify.score(nsfw, &photo, ALICE).await.unwrap();
    assert_eq!(scored, asked(true, true));

    // Two requests, at once, of the same state and the one image drawn:
    // the tuned questions alone, and `explicit` apart.
    let asked_of = w.fake.asked();
    assert_eq!(asked_of.len(), 2);
    for q in nsfw.questions {
        assert!(asked_of.iter().any(|(_, b)| b["questions"] == q()));
    }
    for (auth, body) in &asked_of {
        assert_eq!(auth, &format!("Bearer {TOKEN}"));
        assert_eq!(body["model"], "clef");
        assert_eq!(body["state"], json!({"did": ALICE, "cid": PHOTO}));
        let image = body["images"][0].as_str().unwrap();
        let jpeg = image.strip_prefix("data:image/jpeg;base64,").unwrap();
        let jpeg = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, jpeg);
        let jpeg = image::load_from_memory(&jpeg.unwrap()).unwrap();
        assert_eq!((jpeg.width(), jpeg.height()), (512, 384));
    }
    assert_eq!(
        *w.drawn.lock().unwrap(),
        [("feed_thumbnail_og".to_string(), PHOTO.to_string())]
    );

    // Every signal crossed: explicit content wins, and is `porn`.
    let reports = w.reports();
    assert_eq!(reports.len(), 1);
    let (subject, label, reason, by) = &reports[0];
    assert_eq!((subject.as_str(), by.as_str()), (photo.as_str(), LABELER));
    assert_eq!(label, "porn");
    assert_eq!(reason, "nsfw: explicit 0.89");
    assert_eq!(
        w.given(&photo),
        [given("porn", false, Some(reason.as_str()))]
    );
    let (signals, top, score) = w.index.classification("nsfw", &photo).unwrap().unwrap();
    assert_eq!(signals["nudity"], json!({"score": 0.89, "type": "noul"}));
    assert_eq!(signals["explicit"], json!({"score": 0.89, "type": "noul"}));
    assert!(top.is_some());
    assert_eq!(score, 0.89);

    // The same photo is not asked about again; a changed one is, and
    // neither the report already open nor the label is given twice.
    assert_eq!(
        classify.score(nsfw, &photo, ALICE).await.unwrap(),
        Scored::Skipped
    );
    assert_eq!(w.fake.asked().len(), 2);
    w.photo("p1", OTHER);
    let scored = classify.score(nsfw, &photo, ALICE).await.unwrap();
    assert_eq!(scored, asked(false, false));
    assert_eq!(w.fake.asked().len(), 4);
    assert_eq!(w.reports().len(), 1);
    assert_eq!(w.given(&photo).len(), 1);
}

#[tokio::test]
async fn a_photo_is_judged_on_every_request_or_not_at_all() {
    let w = world().await;
    let photo = w.photo("p1", PHOTO);
    w.fake.scores(0.89);
    w.fake.refuse(Some("explicit"));
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let nsfw = classifier("nsfw");
    // The tuned questions answered and `explicit` refused: nothing is
    // kept, labeled or filed, as though `explicit` had said no.
    let refused = classify.score(nsfw, &photo, ALICE).await.unwrap_err();
    assert!(format!("{refused:#}").contains("Clef 400"), "{refused:#}");
    let explicit = |(_, b): &(String, Value)| b["questions"].get("explicit").is_some();
    assert!(w.fake.asked().iter().any(explicit));
    assert!(w.index.classification("nsfw", &photo).unwrap().is_none());
    assert!(w.reports().is_empty());
    assert!(w.given(&photo).is_empty());
    // Tried again with both answered, it is judged on both: `porn`.
    w.fake.refuse(None);
    let scored = classify.score(nsfw, &photo, ALICE).await.unwrap();
    assert_eq!(scored, asked(true, true));
    let reason = "nsfw: explicit 0.89";
    assert_eq!(w.given(&photo), [given("porn", false, Some(reason))]);
}

/// A label as [`World::given`] has it.
fn given(val: &str, neg: bool, reason: Option<&str>) -> (String, bool, Option<String>) {
    (val.into(), neg, reason.map(Into::into))
}

#[tokio::test]
async fn a_story_is_labeled_by_the_signal_that_wins_and_its_author_told() {
    let w = world().await;
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let c = classifier("story-nsfw");
    // Each signal past its threshold, the next below it: explicit content
    // wins over nudity scored higher, sexual over nudity, then nudity.
    let cases = [
        (
            &[("explicit", 0.75), ("nudity", 0.95)][..],
            "porn",
            "story-nsfw: explicit 0.75",
        ),
        (
            &[("sexual", 0.7), ("nudity", 0.9)],
            "sexual",
            "story-nsfw: sexual 0.70",
        ),
        (&[("nudity", 0.5)], "nudity", "story-nsfw: nudity 0.50"),
    ];
    for (i, (scores, label, reason)) in cases.into_iter().enumerate() {
        w.fake.scores(0.49);
        for (question, score) in scores {
            w.fake.score(question, *score);
        }
        let story = w.story(&format!("s{i}"), [PHOTO, OTHER, TWO][i], None);
        assert_eq!(
            classify.score(c, &story, ALICE).await.unwrap(),
            asked(true, true)
        );
        assert_eq!(w.given(&story), [given(label, false, Some(reason))]);
        let filed = w.reports().into_iter().find(|r| r.0 == story).unwrap();
        assert_eq!((filed.1.as_str(), filed.2.as_str()), (label, reason));
        assert_eq!(w.labels(&story), [(LABELER.to_string(), label.to_string())]);
    }
    // Under every threshold, `explicit` just under its own, nothing.
    w.fake.scores(0.49);
    w.fake.score("explicit", 0.74);
    let under = w.story("s9", THREE, None);
    assert_eq!(
        classify.score(c, &under, ALICE).await.unwrap(),
        asked(false, false)
    );
    assert!(w.given(&under).is_empty());

    // A photo story is shown to the model as its photo alone, which the
    // state names, and no clip, in each of its requests.
    let asked_of = w.fake.asked();
    let of_under: Vec<&Value> = asked_of
        .iter()
        .map(|(_, b)| b)
        .filter(|b| b["state"]["media"] == THREE)
        .collect();
    assert_eq!(of_under.len(), c.questions.len());
    for body in of_under {
        assert_eq!(
            body["state"],
            json!({"did": ALICE, "media": THREE, "video": null})
        );
        assert_eq!(body["images"].as_array().unwrap().len(), 1);
        assert!(asks(c, body));
    }
    // Its author is told of each label, as of a moderator's.
    assert_eq!(w.notices(ALICE), ["porn", "sexual", "nudity"]);
}

#[tokio::test]
async fn a_label_a_moderator_negated_is_not_given_again() {
    let w = world().await;
    w.fake.scores(0.89);
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let c = classifier("story-nsfw");
    let story = w.story("s1", PHOTO, None);
    assert_eq!(
        classify.score(c, &story, ALICE).await.unwrap(),
        asked(true, true)
    );
    let negated = Label {
        src: LABELER.into(),
        uri: story.clone(),
        val: "porn".into(),
        neg: true,
        cts: grain::keys::now_iso(),
        exp: None,
    };
    w.index.apply_label(&negated, "did:plc:moderator").unwrap();
    // Its picture changed, it is scored again, past the threshold as
    // before, and labeled no more.
    w.story("s1", OTHER, None);
    assert_eq!(
        classify.score(c, &story, ALICE).await.unwrap(),
        asked(false, false)
    );
    assert_eq!(w.fake.asked().len(), 4);
    let reason = "story-nsfw: explicit 0.89";
    assert_eq!(
        w.given(&story),
        [
            given("porn", false, Some(reason)),
            given("porn", true, None)
        ]
    );
}

#[tokio::test]
async fn a_label_scored_sure_enough_is_given_with_no_report_for_a_person() {
    let w = world().await;
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    // Each signal at its sure score and just under it, of a photo and a
    // story, and `nudity`, sure at no score.
    let cases = [
        ("nsfw", "explicit", 0.9, "porn", false),
        ("nsfw", "explicit", 0.89, "porn", true),
        ("story-nsfw", "sexual", 0.8, "sexual", false),
        ("story-nsfw", "sexual", 0.79, "sexual", true),
        ("nsfw", "nudity", 0.99, "nudity", true),
    ];
    let mut subjects = Vec::new();
    for (i, (name, signal, score, label, reported)) in cases.into_iter().enumerate() {
        w.fake.scores(0.1);
        w.fake.score(signal, score);
        let cid = [PHOTO, OTHER, TWO, THREE, STORY][i];
        let subject = match name {
            "nsfw" => w.photo(&format!("p{i}"), cid),
            _ => w.story(&format!("s{i}"), cid, None),
        };
        let scored = classify.score(classifier(name), &subject, ALICE);
        assert_eq!(
            scored.await.unwrap(),
            asked(reported, true),
            "{signal} {score}"
        );
        // Labelled as ever, whether reported or not.
        let reason = format!("{name}: {signal} {score:.2}");
        let given_now = [given(label, false, Some(reason.as_str()))];
        assert_eq!(w.given(&subject), given_now);
        let filed = w.reports().into_iter().filter(|r| r.0 == subject).count();
        assert_eq!(filed, usize::from(reported), "{signal} {score}");
        subjects.push(subject);
    }
    // Its owner is told of each label, sure or not.
    assert_eq!(
        w.notices(ALICE),
        ["porn", "porn", "sexual", "sexual", "nudity"]
    );

    // A sure label a moderator negated is not given again: its photo
    // changed and scored sure again, a person is asked.
    let negated = Label {
        src: LABELER.into(),
        uri: subjects[0].clone(),
        val: "porn".into(),
        neg: true,
        cts: grain::keys::now_iso(),
        exp: None,
    };
    w.index.apply_label(&negated, "did:plc:moderator").unwrap();
    w.fake.scores(0.1);
    w.fake.score("explicit", 0.95);
    w.photo("p0", THREE);
    let scored = classify.score(classifier("nsfw"), &subjects[0], ALICE);
    assert_eq!(scored.await.unwrap(), asked(true, false));
    let filed = w.reports().into_iter().find(|r| r.0 == subjects[0]);
    assert_eq!(filed.unwrap().2, "nsfw: explicit 0.95");

    // With the sure scores off, every label is reported.
    let mut app = App {
        index: Some(w.index.clone()),
        did: Some(LABELER.into()),
        cdn: w.cdn.clone(),
        ..App::bare(w.ctx.clone())
    };
    app.automatic.sure_explicit = None;
    let off = Classify {
        app: Arc::new(app),
        clef: Some(w.clef.clone()),
        timing: quick(),
        sweep: 0,
    };
    let photo = w.photo("p9", PHOTO);
    let scored = off.score(classifier("nsfw"), &photo, ALICE);
    assert_eq!(scored.await.unwrap(), asked(true, true));
}

#[tokio::test]
async fn scores_under_their_threshold_file_nothing() {
    let w = world().await;
    let gallery = w.gallery("g1", "Morning walk");
    w.fake.scores(0.59);
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let scored = classify
        .score(classifier("gallery-spam"), &gallery, ALICE)
        .await;
    assert_eq!(scored.unwrap(), asked(false, false));
    assert!(w.reports().is_empty());
    let kept = w.index.classification("gallery-spam", &gallery).unwrap();
    assert_eq!(kept.unwrap().2, 0.59);
    let body = &w.fake.asked()[0].1;
    assert_eq!(body["state"]["title"], "Morning walk");
    assert!(body.get("images").is_none());
}

#[tokio::test]
async fn nothing_with_nothing_to_judge_is_asked() {
    let w = world().await;
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    // Too little text, a record gone, an account with too few galleries,
    // and no Clef at all.
    let short = w.gallery("g1", "x");
    w.index
        .writing(|db| {
            db.execute(
                "UPDATE gallery SET description = NULL -- scans: gallery, a test's own",
                [],
            )
        })
        .unwrap();
    let gone = format!("at://{ALICE}/social.grain.gallery/gone");
    let gallery_spam = classifier("gallery-spam");
    for subject in [&short, &gone] {
        let scored = classify.score(gallery_spam, subject, ALICE).await.unwrap();
        assert_eq!(scored, Scored::Skipped);
    }
    assert_eq!(
        classify
            .score(classifier("spam"), ALICE, ALICE)
            .await
            .unwrap(),
        Scored::Skipped
    );
    let off = w.classify(None, None);
    assert_eq!(
        off.score(classifier("impersonation"), ALICE, ALICE)
            .await
            .unwrap(),
        Scored::Skipped
    );
    assert!(w.fake.asked().is_empty());
}

#[tokio::test]
async fn nothing_about_the_safety_of_children_reaches_a_model() {
    let classify_all = |w: &World| {
        let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
        let photo = format!("at://{ALICE}/social.grain.photo/p1");
        let story = format!("at://{ALICE}/social.grain.story/s1");
        async move {
            let photo = classify
                .score(classifier("nsfw"), &photo, ALICE)
                .await
                .unwrap();
            let story = classify
                .score(classifier("story-nsfw"), &story, ALICE)
                .await
                .unwrap();
            let account = classify
                .score(classifier("impersonation"), ALICE, ALICE)
                .await
                .unwrap();
            (photo, story, account)
        }
    };
    let skipped = (Scored::Skipped, Scored::Skipped, Scored::Skipped);
    // Each would be labeled and reported, were it scored.
    let made = |w: &World| {
        w.fake.scores(0.89);
        w.photo("p1", PHOTO);
        w.story("s1", STORY, None);
    };
    // A label on the account, a label on another of its records, negated
    // since, a report on the account, a report on a record, a report
    // filed under another label for a child-safety reason, and a label its
    // author gave a record of its own.
    let cases: [&dyn Fn(&World); 6] = [
        &|w| w.label(ALICE, "csae", false),
        &|w| {
            let other = w.photo("p2", TWO);
            w.label(&other, "csae", false);
            w.label(&other, "csae", true);
        },
        &|w| w.report(ALICE, "csae"),
        &|w| w.report(&format!("at://{ALICE}/social.grain.gallery/g9"), "csae"),
        &|w| {
            let report = NewReport {
                subject: ALICE,
                subject_did: ALICE,
                label: "other",
                reason_type: Some("tools.ozone.report.defs#reasonChildSafetyGroom"),
                reason: None,
                reported_by: "did:plc:someone",
                created_at: NOW,
            };
            w.index.file_report(&report).unwrap();
        },
        &|w| {
            let record = json!({
                "photo": blob(THREE), "aspectRatio": {"width": 1, "height": 1},
                "labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "csae"}]},
            });
            w.put(ALICE, "social.grain.photo", "p3", record);
        },
    ];
    for case in cases {
        let w = world().await;
        made(&w);
        w.profile(ALICE, "Photos of the coast");
        case(&w);
        assert_eq!(classify_all(&w).await, skipped);
        assert!(w.fake.asked().is_empty());
        assert!(w.drawn.lock().unwrap().is_empty());
        let story = format!("at://{ALICE}/social.grain.story/s1");
        assert!(w.given(&story).is_empty());
        let filed: i64 = w.index.read(|db| {
            let sql =
                "SELECT count(*) FROM report WHERE reported_by = ?1 -- scans: report, a test's own";
            db.query_row(sql, [LABELER], |r| r.get(0)).unwrap()
        });
        assert_eq!(filed, 0);
    }

    // Another account's, or another label's, stops nothing.
    let w = world().await;
    made(&w);
    w.label("did:plc:bob", "csae", false);
    w.label(ALICE, "spam", false);
    w.report(ALICE, "spam");
    let (photo, story, account) = classify_all(&w).await;
    assert_eq!((photo, story), (asked(true, true), asked(true, true)));
    assert!(matches!(account, Scored::Asked { .. }));

    // Nor is an account taken down, or one gone from its host.
    for gone in [0, 1] {
        let w = world().await;
        made(&w);
        match gone {
            0 => w.index.take_down(ALICE).unwrap(),
            _ => w.index.set_host_status(ALICE, Some("deleted")).unwrap(),
        }
        assert_eq!(classify_all(&w).await, skipped);
        assert!(w.fake.asked().is_empty());
    }
}

#[tokio::test]
async fn clef_is_asked_again_when_it_is_busy() {
    let w = world().await;
    let http = reqwest::Client::new();
    let tries = Tries {
        attempts: 3,
        backoff: Duration::from_millis(1),
    };
    let ask = |images: &'static [String]| {
        let (http, clef) = (http.clone(), w.clef.clone());
        async move {
            clef::ask(
                &http,
                &clef,
                &json!({"a": 1}),
                &json!({"q": {"type": "noul"}}),
                images,
                tries,
            )
            .await
        }
    };
    w.fake.reply(503, Some("0"), json!({}));
    w.fake.reply(429, None, json!({}));
    let answers = ask(&[]).await.unwrap();
    assert_eq!(answers.model, "clef-test");
    assert_eq!(answers.input_tokens, 12);
    assert_eq!(answers.signals[0].0, "q");
    assert_eq!(w.fake.asked().len(), 3);

    // Refused outright, it is not.
    w.fake
        .reply(400, None, json!({"errors": [{"message": "bad questions"}]}));
    let refused = ask(&[]).await.unwrap_err().to_string();
    assert!(
        refused.starts_with("Clef 400: ") && refused.contains("bad questions"),
        "{refused}"
    );
    assert_eq!(w.fake.asked().len(), 4);

    // Nor when Workers AI says it failed.
    w.fake.reply(
        200,
        None,
        json!({"success": false, "errors": [{"message": "no"}]}),
    );
    assert!(ask(&[]).await.unwrap_err().to_string().contains("no"));

    // Busy every time, it gives up, and says what it last heard; the
    // token is never in it.
    for _ in 0..3 {
        w.fake.reply(502, Some("soon"), json!({"why": "busy"}));
    }
    let busy = ask(&[]).await.unwrap_err().to_string();
    assert!(busy.contains("502") && !busy.contains(TOKEN), "{busy}");

    // A result Workers AI does not wrap is read as it is.
    w.fake.reply(
        200,
        None,
        json!({"answers": {"q": {"type": "noul", "noul": 0.3}}}),
    );
    let bare = ask(&[]).await.unwrap();
    assert_eq!(
        (bare.model.as_str(), bare.signals[0].1.score),
        ("clef", 0.3)
    );

    // A Clef that is not there is tried each time, then given up on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let nowhere = Config {
        url: format!("http://{}/clef", listener.local_addr().unwrap()),
        ..w.clef.clone()
    };
    drop(listener);
    let state = json!({});
    let err = clef::ask(&http, &nowhere, &state, &state, &[], tries)
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("Clef: "), "{err}");
}

#[tokio::test]
async fn an_image_the_cdn_cannot_draw_fails_the_score() {
    let w = world().await;
    let photo = w.photo("p1", MISSING);
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    assert!(
        classify
            .score(classifier("nsfw"), &photo, ALICE)
            .await
            .is_err()
    );
    assert!(w.fake.asked().is_empty());
    assert!(w.index.classification("nsfw", &photo).unwrap().is_none());
}

#[tokio::test]
async fn what_arrives_is_scored_and_its_author_once_they_settle() {
    let w = world().await;
    w.fake.scores(0.8);
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    assert!(classify.start());
    assert!(!w.classify(None, None).start());

    w.profile(ALICE, "Photos of the coast");
    let mut galleries = vec![];
    for i in 0..5 {
        let gallery = w.gallery(&format!("g{i}"), &format!("Coast walk number {i}"));
        w.index.arrived(&gallery);
        galleries.push(gallery);
    }
    let photo = w.photo("p1", PHOTO);
    w.index.arrived(&photo);
    // Records of no classifier's, and what is not a record, ask nothing.
    w.index
        .arrived(&format!("at://{ALICE}/social.grain.favorite/f1"));
    w.index.arrived("not a uri");

    let scored = |w: &World, name: &str, subject: &str| {
        w.index.classification(name, subject).unwrap().is_some()
    };
    w.until(|w| {
        galleries.iter().all(|g| scored(w, "gallery-spam", g))
            && scored(w, "nsfw", &photo)
            && ["impersonation", "scam", "spam"]
                .iter()
                .all(|c| scored(w, c, ALICE))
    })
    .await;
    // The account was asked about once, not once a record.
    let asked = w.fake.asked();
    let about_alice = asked.iter().filter(|(_, b)| asks(classifier("spam"), b));
    assert_eq!(about_alice.count(), 1);
    // Five galleries, a photo in its two requests, and three accounts.
    assert_eq!(asked.len(), 5 + 2 + 3);
    let filed = w.reports();
    assert!(filed.iter().all(|(_, _, _, by)| by == LABELER), "{filed:?}");
    for name in ["gallery-spam", "nsfw", "impersonation", "scam"] {
        let said = format!("{name}: ");
        assert!(
            filed
                .iter()
                .any(|(_, _, reason, _)| reason.starts_with(&said)),
            "{name} filed nothing: {filed:?}"
        );
    }
    // `scam` asked for `spam` on the account, crossing on financial_scam,
    // so `spam`'s report on it, open beside that one, was not filed.
    let on_alice: Vec<_> = w
        .reports()
        .into_iter()
        .filter(|(s, _, _, _)| s == ALICE)
        .collect();
    let spam: Vec<_> = on_alice.iter().filter(|(_, l, _, _)| l == "spam").collect();
    assert_eq!(spam.len(), 1);
    assert_eq!(spam[0].3, LABELER);
    assert!(
        spam[0].2.starts_with("scam: financial_scam 0.80"),
        "{}",
        spam[0].2
    );
}

#[tokio::test]
async fn a_score_that_fails_is_tried_again() {
    let w = world().await;
    w.fake.scores(0.1);
    // Busy twice, which the request's own tries do not get past, then
    // answered when the subject is tried again.
    w.fake.reply(503, None, json!({}));
    w.fake.reply(503, None, json!({}));
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    assert!(classify.start());
    let photo = w.photo("p1", PHOTO);
    w.index.arrived(&photo);
    w.until(|w| w.index.classification("nsfw", &photo).unwrap().is_some())
        .await;

    // One that fails every time is dropped after its attempts.
    let missing = w.photo("p2", MISSING);
    w.index.arrived(&missing);
    w.until(|w| {
        w.drawn
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, c)| c == MISSING)
            .count()
            == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        w.drawn
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, c)| c == MISSING)
            .count(),
        2
    );
    assert!(w.index.classification("nsfw", &missing).unwrap().is_none());
}

/// The host status the index keeps for `did`, and where it stands in
/// backfill's queue.
fn standing(w: &World, did: &str) -> (Option<String>, String) {
    let queued = w.index.queued(did).unwrap().unwrap();
    (w.index.host_status(did).unwrap(), queued.state)
}

/// Tracks `did`, as read whole once, and so not waiting to be.
fn read_whole(w: &World, did: &str) {
    w.index.track(did).unwrap();
    let present = Default::default();
    w.index.backfilled(did, "3aaaaaaaaaaaa", &present).unwrap();
}

#[tokio::test]
async fn a_picture_that_cannot_be_drawn_asks_after_its_account() {
    let w = world().await;
    let accounts = [ALICE, GONE, PAUSED, TAKEN, THROTTLED, DOWN];
    let photos: Vec<_> = accounts
        .iter()
        .map(|did| {
            read_whole(&w, did);
            let record = json!({"photo": blob(MISSING), "aspectRatio": {"width": 4, "height": 3}});
            w.put(did, "social.grain.photo", "p1", record)
        })
        .collect();
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    assert!(classify.start());
    for photo in &photos {
        w.index.arrived(photo);
    }
    // Gone, it is forgotten, its photo with it.
    w.until(|w| standing(w, GONE).0.is_some()).await;
    assert_eq!(standing(&w, GONE).0.as_deref(), Some("deleted"));
    assert!(!w.index.holds("photo", &photos[1]).unwrap());
    // Deactivated or taken down, it is hidden, its photo kept for when it
    // is back.
    w.until(|w| standing(w, PAUSED).0.is_some() && standing(w, TAKEN).0.is_some())
        .await;
    assert_eq!(standing(&w, PAUSED).0.as_deref(), Some("deactivated"));
    assert_eq!(standing(&w, TAKEN).0.as_deref(), Some("takendown"));
    assert!(w.index.holds("photo", &photos[2]).unwrap());
    assert!(!w.index.may_classify(TAKEN).unwrap());
    // Active, it is read whole again, as the photo may have gone since.
    w.until(|w| standing(w, ALICE) == (None, "pending".into()))
        .await;
    assert!(w.index.holds("photo", &photos[0]).unwrap());
    // Where its host says nothing of it, or cannot be asked, it stands.
    w.until(|w| w.statuses.lock().unwrap().len() == accounts.len())
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    for did in [THROTTLED, DOWN] {
        assert_eq!(standing(&w, did), (None, "active".into()), "{did}");
    }
    // Each was asked after once, as its photo was dropped, after every
    // attempt to draw it.
    let mut statuses = w.statuses.lock().unwrap().clone();
    statuses.sort();
    let mut expected = accounts.map(String::from);
    expected.sort();
    assert_eq!(statuses, expected);
    let drawn = w.drawn.lock().unwrap().len();
    assert_eq!(drawn, accounts.len() * quick().attempts as usize);
}

#[tokio::test]
async fn a_score_dropped_as_clef_fails_asks_after_no_one() {
    let w = world().await;
    read_whole(&w, ALICE);
    // Busy past every attempt.
    for _ in 0..100 {
        w.fake.reply(503, None, json!({}));
    }
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    assert!(classify.start());
    let photo = w.photo("p1", PHOTO);
    w.index.arrived(&photo);
    w.until(|w| !w.fake.asked().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(w.index.classification("nsfw", &photo).unwrap().is_none());
    assert!(w.statuses.lock().unwrap().is_empty());
    assert_eq!(standing(&w, ALICE), (None, "active".into()));
}

/// The genres a gallery scored `score` on every question is in by its
/// scores, as the `genre` classifier's cutoffs say.
fn past(score: f64) -> Vec<(String, bool, bool)> {
    let mut genres: Vec<_> = classifier("genre")
        .genres
        .iter()
        .filter(|(_, cutoff)| score >= *cutoff)
        .map(|(genre, _)| (genre.to_string(), false, true))
        .collect();
    genres.sort();
    genres
}

#[tokio::test]
async fn a_gallery_is_in_the_genres_its_photos_score_past_and_files_nothing() {
    let w = world().await;
    let gallery = w.gallery("g1", "Herons");
    let classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    let genre = classifier("genre");
    // With no photos yet, there is nothing to judge.
    let scored = classify.score(genre, &gallery, ALICE).await.unwrap();
    assert_eq!(scored, Scored::Skipped);
    assert!(w.fake.asked().is_empty());
    // Nor with no gallery at all, gone before its turn came.
    let gone = Subject {
        uri: format!("at://{ALICE}/social.grain.gallery/gone"),
        did: ALICE.into(),
        handle: None,
    };
    assert_eq!(w.index.read(|db| (genre.state)(db, &gone)).unwrap(), None);

    for (i, cid) in [PHOTO, OTHER, TWO, THREE, STORY].into_iter().enumerate() {
        let photo = w.photo(&format!("p{i}"), cid);
        w.item(&format!("i{i}"), &gallery, &photo, i);
    }
    w.fake.scores(0.85);
    let scored = classify.score(genre, &gallery, ALICE).await.unwrap();
    assert_eq!(scored, asked(false, false));
    let asked_of = w.fake.asked();
    let (_, body) = &asked_of[0];
    // Asked of clef-flash, at the one URL the test's Clef has, with the
    // gallery's first four photos.
    assert_eq!(body["model"], "clef-flash");
    assert_eq!(body["state"]["photos"], json!([PHOTO, OTHER, TWO, THREE]));
    assert_eq!(body["images"].as_array().unwrap().len(), 4);
    assert_eq!(body["questions"], genre.questions[0]());
    assert!(!past(0.85).is_empty());
    assert_eq!(w.genres(&gallery), past(0.85));
    assert!(w.reports().is_empty());
    // Scored as it is, it is not asked again.
    let again = classify.score(genre, &gallery, ALICE).await.unwrap();
    assert_eq!(again, Scored::Skipped);

    // Described anew with a hashtag, and scored under every cutoff: out
    // of the genres its scores put it in, but for the one its hashtag
    // keeps it in.
    let record = json!({"title": "Herons", "description": "At dawn #wildlife"});
    w.put(ALICE, "social.grain.gallery", "g1", record);
    w.fake.scores(0.1);
    let scored = classify.score(genre, &gallery, ALICE).await.unwrap();
    assert_eq!(scored, asked(false, false));
    assert_eq!(w.genres(&gallery), [("wildlife".to_string(), true, false)]);
    // The hashtag gone, so is the genre.
    w.put(
        ALICE,
        "social.grain.gallery",
        "g1",
        json!({"title": "Herons"}),
    );
    assert!(w.genres(&gallery).is_empty());
}

#[tokio::test]
async fn a_gallery_is_scored_once_its_author_settles_and_those_from_before_by_the_sweep() {
    let w = world().await;
    w.fake.scores(0.95);
    let before = w.gallery("old", "From before");
    let photo = w.photo("p0", PHOTO);
    w.item("i0", &before, &photo, 0);
    // One whose photo the CDN cannot draw is tried, then left for the
    // next start.
    let broken = w.gallery("broken", "Cannot be drawn");
    let missing = w.photo("pm", MISSING);
    w.item("im", &broken, &missing, 0);
    let mut classify = w.classify(Some(w.clef.clone()), Some(LABELER));
    classify.sweep = 10;
    assert!(classify.start());
    let scored =
        |w: &World, gallery: &str| w.index.classification("genre", gallery).unwrap().is_some();
    w.until(|w| scored(w, &before)).await;
    assert_eq!(w.genres(&before), past(0.95));
    let drawn = |w: &World| {
        let drawn = w.drawn.lock().unwrap();
        drawn.iter().filter(|(_, c)| c == MISSING).count()
    };
    w.until(|w| drawn(w) == 2).await;
    assert!(!scored(&w, &broken));

    // The gallery, then its photo, then the item putting it there.
    let gallery = w.gallery("new", "Just posted");
    w.index.arrived(&gallery);
    let photo = w.photo("p1", OTHER);
    w.index.arrived(&photo);
    let item = w.item("i1", &gallery, &photo, 0);
    w.index.arrived(&item);
    w.until(|w| scored(w, &gallery)).await;
    assert_eq!(w.genres(&gallery), past(0.95));
    // Each was asked once: the new one as its author settled, not as each
    // of its records arrived.
    let flash = w.fake.asked();
    let flash = flash.iter().filter(|(_, b)| b["model"] == "clef-flash");
    assert_eq!(flash.count(), 2);
}

#[tokio::test]
async fn bridged_posts_are_labeled_spam_as_they_arrive() {
    let w = world().await;
    let classify = w.classify(None, Some(LABELER));
    assert!(classify.start());
    let bridged = "did:plc:bridged";
    w.index.track(bridged).unwrap();
    w.index
        .set_handle(bridged, "someone.mastodon.social.ap.brid.gy")
        .unwrap();
    let footer = "did:plc:footer";
    w.index.track(footer).unwrap();
    w.index.set_handle(footer, "someone.example").unwrap();
    w.profile(
        footer,
        "Painter.\n\n🌉 bridged from someone@example.social by https://fed.brid.gy/",
    );

    let post = |did: &str, collection: &str, rkey: &str| {
        let record = match collection {
            "social.grain.gallery" => json!({"title": "Bridged"}),
            "social.grain.story" => {
                json!({"media": blob(STORY), "aspectRatio": {"width": 1, "height": 1}})
            }
            "social.grain.photo" => {
                json!({"photo": blob(PHOTO), "aspectRatio": {"width": 1, "height": 1}})
            }
            _ => json!({"subject": format!("at://{ALICE}/social.grain.gallery/g1"), "text": "hi"}),
        };
        let uri = w.put(did, collection, rkey, record);
        w.index.arrived(&uri);
        uri
    };
    let gallery = post(bridged, "social.grain.gallery", "g1");
    let story = post(bridged, "social.grain.story", "s1");
    let comment = post(footer, "social.grain.comment", "c1");
    // Someone of their own, and a bridged account's photo, are not.
    let own = post(ALICE, "social.grain.gallery", "g1");
    let photo = post(bridged, "social.grain.photo", "p1");
    // A label of `spam` a moderator took off stays off.
    let cleared = format!("at://{bridged}/social.grain.gallery/g2");
    w.label(&cleared, "spam", false);
    w.label(&cleared, "spam", true);
    post(bridged, "social.grain.gallery", "g2");
    // One new to the index, with no handle or profile here yet, is known
    // by the PDS its DID document names; one whose document cannot be
    // read is tried again, then left alone. One whose document never
    // comes holds up nothing after it.
    for did in [HOSTED, UNKNOWN, FLAKY, HANGING] {
        w.index.track(did).unwrap();
    }
    post(HANGING, "social.grain.gallery", "g1");
    let hosted = post(HOSTED, "social.grain.gallery", "g1");
    let unknown = post(UNKNOWN, "social.grain.gallery", "g1");
    let flaky = post(FLAKY, "social.grain.gallery", "g1");

    let all = [&gallery, &story, &comment, &hosted, &flaky];
    w.until(|w| all.iter().all(|uri| !w.labels(uri).is_empty()))
        .await;
    let tries = |w: &World, did: &str| {
        w.resolved
            .lock()
            .unwrap()
            .iter()
            .filter(|d| *d == did)
            .count()
    };
    // Alice's own was looked up, found on bsky.social, and left alone.
    w.until(|w| tries(w, UNKNOWN) == 2 && tries(w, ALICE) == 1)
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(tries(&w, UNKNOWN), 2);
    assert_eq!(tries(&w, FLAKY), 2);
    assert!(w.labels(&unknown).is_empty());
    for uri in all {
        assert_eq!(
            w.labels(uri),
            [(LABELER.to_string(), "spam".to_string())],
            "{uri}"
        );
    }
    for uri in [&own, &photo] {
        assert!(w.labels(uri).is_empty(), "{uri}");
    }
    assert_eq!(w.labels(&cleared).len(), 2);
    assert!(w.fake.asked().is_empty());
}

#[tokio::test]
async fn without_a_labeler_bridged_posts_are_not_labeled() {
    let w = world().await;
    let classify = w.classify(Some(w.clef.clone()), None);
    assert!(classify.start());
    w.index.set_handle(ALICE, "alice.ap.brid.gy").unwrap();
    let gallery = w.gallery("g1", "A long enough title");
    w.index.arrived(&gallery);
    w.until(|w| {
        w.index
            .classification("gallery-spam", &gallery)
            .unwrap()
            .is_some()
    })
    .await;
    assert!(w.labels(&gallery).is_empty());
}
