//! A new story held from everyone but its author while the classifiers
//! score it, against a Clef of the test's own ([`crate::common::clef`]),
//! then labeled by grain's labeler where it scored past `story-nsfw`'s
//! threshold, and filtered by each viewer's content filters as any label
//! is: called as the apps call them, with no token, and with a service
//! token from the viewer's own PDS, the reference PDS. Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::common::clef::{Drawn, Fake};
use crate::{common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::classify::Classify;
use grain_serve::classify::classifiers::ALL;
use grain_serve::index::Index;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const AUD: &str = "did:web:grain.test";
const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
const ALICE: &str = "did:plc:alice";
const STORIES: &str = "/xrpc/social.grain.story.getStories";
const AUTHORS: &str = "/xrpc/social.grain.story.getAuthors";
const ARCHIVE: &str = "/xrpc/social.grain.story.getArchive";

struct World {
    ctx: Ctx,
    me: Session,
    index: Arc<Index>,
    served: common::Served,
    fake: Arc<Fake>,
    drawn: Drawn,
    /// How long a new story is held at most.
    hold: Duration,
    _dir: tempfile::TempDir,
}

/// grain-serve with its classifiers scoring against the fake Clef, and
/// its labeler grain's DID.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let ctx = net::ctx(dir.path(), &[]);
    let index = Arc::new(Index::memory().unwrap());
    let (fake, clef) = common::clef::clef().await;
    let (cdn, drawn) = common::clef::cdn().await;
    let serving = net::ctx(&dir.path().join("serve"), &[]);
    let app = || App {
        index: Some(index.clone()),
        did: Some(AUD.into()),
        cdn: cdn.clone(),
        ..App::bare(serving.clone())
    };
    let served = common::served_app(app()).await;
    // A hold long enough that a story scored at once shows before it ends,
    // however busy the runner.
    let timing = grain_serve::classify::Timing {
        hold: Duration::from_secs(2),
        ..crate::classify::quick()
    };
    let classify = Classify {
        app: Arc::new(app()),
        clef: Some(clef),
        timing,
        sweep: 0,
    };
    assert!(classify.start());
    let account = net::account().await;
    let me = session::create(&ctx, &account.did, &account.password)
        .await
        .unwrap();
    for (did, handle) in [(ALICE, "alice.test"), (&account.did, &account.handle)] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
    }
    World {
        ctx,
        me,
        index,
        served,
        fake,
        drawn,
        hold: timing.hold,
        _dir: dir,
    }
}

impl World {
    /// A story by `did`, made now, put in the index as the stream puts
    /// one: its URI.
    fn story(&self, did: &str, rkey: &str) -> String {
        let uri = format!("at://{did}/social.grain.story/{rkey}");
        let record = json!({
            "$type": "social.grain.story",
            "media": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
            "aspectRatio": {"width": 9, "height": 16},
            "createdAt": grain::keys::now_iso(),
        });
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        let applied = self.index.put(&uri, &cid, &record).unwrap();
        self.index.kept(&uri, applied);
        uri
    }

    async fn get_as(&self, path: &str) -> Value {
        let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
        let token = self.me.service_token(&self.ctx, AUD, nsid, None);
        let token = token.await.unwrap();
        let (status, body) = self.served.get_with(path, &format!("Bearer {token}")).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// `did`'s stories as the viewer sees them, or anyone signed out.
    async fn stories(&self, signed_in: bool, did: &str) -> Vec<String> {
        let path = format!("{STORIES}?actor={did}");
        let body = match signed_in {
            true => self.get_as(&path).await,
            false => self.served.get(&path).await.1,
        };
        uris(&body)
    }

    /// The accounts in the viewer's tray, or anyone's signed out.
    async fn tray(&self, signed_in: bool) -> Vec<String> {
        let body = match signed_in {
            true => self.get_as(AUTHORS).await,
            false => self.served.get(AUTHORS).await.1,
        };
        let authors = body["authors"].as_array().unwrap().iter();
        authors
            .map(|a| a["profile"]["did"].as_str().unwrap().to_string())
            .collect()
    }

    /// `did`'s archive, signed out.
    async fn archive(&self, did: &str) -> Vec<String> {
        uris(&self.served.get(&format!("{ARCHIVE}?actor={did}")).await.1)
    }

    /// The viewer follows `did`, so that their tray may hold it.
    fn follow(&self, did: &str) {
        let uri = format!("at://{}/social.grain.graph.follow/w1", self.me.did);
        let record = json!({
            "$type": "social.grain.graph.follow",
            "subject": did,
            "createdAt": grain::keys::now_iso(),
        });
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        self.index.put(&uri, &cid, &record).unwrap();
    }

    /// The viewer turns adult content on.
    fn adult_content(&self) {
        let me = self.me.did.clone();
        self.index.writing(|db| {
            let sql = "INSERT INTO preference VALUES (?1, 'contentFilters', '{\"adultContent\":true}', ?2)";
            db.execute(sql, [me.as_str(), &grain::keys::now_iso()])
                .unwrap()
        });
    }

    fn scored(&self, uri: &str) -> bool {
        let found = self.index.classification("story-nsfw", uri).unwrap();
        found.is_some()
    }

    /// The values of the labels standing on `uri`, from grain's labeler.
    fn labels(&self, uri: &str) -> Vec<String> {
        let labels = self.index.labels(uri).unwrap().into_iter();
        labels
            .filter(|l| l.src == AUD && !l.neg)
            .map(|l| l.val)
            .collect()
    }

    /// The reports grain filed, each its subject, label and reason.
    fn reports(&self) -> Vec<(String, String, String)> {
        self.index.read(|db| {
            let sql = "SELECT subject_uri, label, reason FROM report WHERE reported_by = ?1
                       ORDER BY id -- scans: report, a test's own";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([AUD], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
            rows.unwrap().map(Result::unwrap).collect()
        })
    }

    /// Waits, a few seconds at most, for `done` to hold.
    async fn until(&self, what: &str, done: impl Fn(&World) -> bool) {
        for _ in 0..500 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never {what}");
    }
}

fn uris(body: &Value) -> Vec<String> {
    let stories = body["stories"].as_array().unwrap().iter();
    stories
        .map(|s| s["uri"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_story_past_the_threshold_is_labeled_hidden_and_reported() {
    let w = world().await;
    w.fake.scores(0.1);
    // Under `sexual`'s sure score: reported for a person too.
    w.fake.score("sexual", 0.79);
    w.follow(ALICE);
    let story = w.story(ALICE, "s1");
    w.until("scored", |w| w.scored(&story)).await;

    assert_eq!(w.labels(&story), ["sexual"]);
    let reason = "story-nsfw: sexual 0.79".to_string();
    assert_eq!(w.reports(), [(story.clone(), "sexual".to_string(), reason)]);
    // Hidden from a viewer with adult content off, and from anyone signed
    // out: from their stories, their tray and the archive.
    assert!(w.stories(true, ALICE).await.is_empty());
    assert!(w.stories(false, ALICE).await.is_empty());
    assert!(!w.tray(true).await.contains(&ALICE.to_string()));
    assert!(w.archive(ALICE).await.is_empty());
    // Shown, labeled, to one who turned it on, for their client to cover.
    w.adult_content();
    assert_eq!(w.stories(true, ALICE).await, std::slice::from_ref(&story));
    assert!(w.tray(true).await.contains(&ALICE.to_string()));
    let body = w.get_as(&format!("{STORIES}?actor={ALICE}")).await;
    let labels = body["stories"][0]["labels"].as_array().unwrap();
    assert!(
        labels
            .iter()
            .any(|l| l["val"] == "sexual" && l["src"] == AUD)
    );
}

#[tokio::test]
async fn a_story_under_it_shows_unlabeled_once_scored() {
    let w = world().await;
    w.fake.scores(0.2);
    let posted = Instant::now();
    let story = w.story(ALICE, "s1");
    w.until("shown", |w| w.scored(&story)).await;
    assert!(
        posted.elapsed() < w.hold,
        "shown once scored, not held its while"
    );
    assert_eq!(w.stories(false, ALICE).await, std::slice::from_ref(&story));
    assert_eq!(w.archive(ALICE).await, std::slice::from_ref(&story));
    assert!(w.labels(&story).is_empty() && w.reports().is_empty());
    let body = w.served.get(&format!("{STORIES}?actor={ALICE}")).await.1;
    assert!(body["stories"][0].get("labels").is_none(), "{body}");
    // The model saw its picture, drawn by the CDN.
    let drawn = w.drawn.lock().unwrap().clone();
    assert_eq!(drawn, [("feed_thumbnail_og".to_string(), BLOB.to_string())]);
}

#[tokio::test]
async fn a_clips_frames_spread_across_it_reach_clef_beside_its_cover() {
    let w = world().await;
    w.fake.scores(0.2);
    // A story of a cover and a clip of ffmpeg's test pattern, four frames a
    // second apart, posted at the viewer's PDS, which serves a blob only
    // once a record holds it, and grain-serve copies the clip from.
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/clip-h264.mp4");
    let pds = &net::net().pds;
    let http = reqwest::Client::new();
    let upload = async |bytes: Vec<u8>, mime: &str| -> Value {
        let res = http
            .post(format!("{pds}/xrpc/com.atproto.repo.uploadBlob"))
            .bearer_auth(w.me.access_jwt())
            .header("content-type", mime)
            .body(bytes)
            .send()
            .await
            .unwrap();
        res.json::<Value>().await.unwrap()["blob"].clone()
    };
    let cover = upload(common::clef::png(9, 16), "image/png").await;
    let file = upload(std::fs::read(&fixture).unwrap(), "video/mp4").await;
    let record = json!({
        "$type": "social.grain.story",
        "media": cover,
        "aspectRatio": {"width": 9, "height": 16},
        "video": {"file": file, "duration": 4000},
        "createdAt": grain::keys::now_iso(),
    });
    let input = json!({"repo": w.me.did, "collection": "social.grain.story", "record": record});
    let made: Value = http
        .post(format!("{pds}/xrpc/com.atproto.repo.createRecord"))
        .bearer_auth(w.me.access_jwt())
        .json(&input)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let uri = made["uri"].as_str().unwrap().to_string();
    let cid = made["cid"].as_str().unwrap();
    let applied = w.index.put(&uri, cid, &record).unwrap();
    w.index.kept(&uri, applied);
    let started = Instant::now();
    while !w.scored(&uri) {
        assert!(started.elapsed() < Duration::from_secs(30), "never scored");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Its cover first, drawn by the CDN, then the clip's frames, as many as
    // `CLIP_FRAMES`, spread across it: the first, the third and the fourth
    // of four. The questions of the story alone: the account classifiers
    // ask of its author too, with no images.
    let frames = grain_serve::clip::frames::frames(&fixture).await.unwrap();
    assert_eq!(frames.len(), 4);
    let clip = &record["video"]["file"]["ref"]["$link"];
    let asked = w.fake.asked();
    let of_story: Vec<&Value> = asked
        .iter()
        .map(|(_, question)| question)
        .filter(|question| question["state"]["video"] == *clip)
        .collect();
    assert!(!of_story.is_empty(), "{asked:?}");
    for question in of_story {
        let images: Vec<image::RgbImage> = question["images"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                let url = i.as_str().unwrap();
                let jpeg = url.strip_prefix("data:image/jpeg;base64,").unwrap();
                let jpeg = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, jpeg);
                image::load_from_memory(&jpeg.unwrap()).unwrap().to_rgb8()
            })
            .collect();
        assert_eq!(images.len(), 1 + grain_serve::classify::CLIP_FRAMES);
        assert!(images[0].get_pixel(0, 0).0[0] > 200, "the red cover first");
        // Each sent frame is nearest the one it was read from, JPEG as it is.
        let nearest: Vec<usize> = images[1..]
            .iter()
            .map(|sent| {
                assert_eq!(sent.dimensions(), frames[0].image.dimensions());
                let off = |f: &grain_serve::clip::frames::Frame| -> u64 {
                    let pairs = sent.as_raw().iter().zip(f.image.as_raw());
                    pairs.map(|(a, b)| u64::from(a.abs_diff(*b))).sum()
                };
                (0..frames.len()).min_by_key(|&i| off(&frames[i])).unwrap()
            })
            .collect();
        assert_eq!(nearest, grain_serve::classify::spread(4, 3));
        assert_eq!(nearest, [0, 2, 3]);
    }
}

#[tokio::test]
async fn ones_own_story_shows_to_oneself_at_once_and_to_others_once_scored() {
    let w = world().await;
    w.fake.scores(0.2);
    w.fake.slow(Duration::from_millis(300));
    let me = w.me.did.clone();
    let story = w.story(&me, "s1");
    // Before Clef has answered, no one but its author sees it...
    assert!(w.stories(false, &me).await.is_empty());
    assert!(!w.tray(false).await.contains(&me));
    assert!(!w.scored(&story));
    // ...who does, whatever Clef says.
    assert_eq!(w.stories(true, &me).await, std::slice::from_ref(&story));
    assert!(w.tray(true).await.contains(&me));
    w.until("scored", |w| w.scored(&story)).await;
    assert_eq!(w.stories(false, &me).await, [story]);
    assert!(w.tray(false).await.contains(&me));
}

#[tokio::test]
async fn with_clef_down_a_story_shows_after_its_hold_and_is_scored_later() {
    let w = world().await;
    w.fake.scores(0.1);
    w.fake.score("explicit", 0.8);
    w.fake.down(true);
    let posted = Instant::now();
    let story = w.story(ALICE, "s1");
    assert!(w.stories(false, ALICE).await.is_empty());
    // Held no longer than its hold, it shows unscored: availability over
    // blocking.
    loop {
        if !w.stories(false, ALICE).await.is_empty() {
            break;
        }
        assert!(posted.elapsed() < w.hold * 4, "never shown");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(posted.elapsed() >= w.hold);
    assert!(!w.scored(&story) && w.labels(&story).is_empty());
    // The pending pass asks of it again, and fails again, while Clef is
    // down: waited for until a pass has asked past all a pass asks, so the
    // one under way when counting began has failed whole, its failure
    // told, before Clef is back.
    let of_story = |w: &World| {
        let asked = w.fake.asked().into_iter();
        asked.filter(|(_, q)| q["state"]["media"] == BLOB).count()
    };
    let classifiers = ALL.iter().filter(|c| c.covers("social.grain.story"));
    let requests: usize = classifiers.map(|c| c.questions.len()).sum();
    let a_pass = requests * crate::classify::quick().clef.attempts as usize;
    let tried = of_story(&w);
    w.until("asked again", |w| of_story(w) > tried + a_pass)
        .await;
    assert!(!w.scored(&story));
    // Clef back, it is scored and labeled, and hidden from then on.
    w.fake.down(false);
    w.until("scored", |w| w.scored(&story)).await;
    assert_eq!(w.labels(&story), ["porn"]);
    assert!(w.stories(false, ALICE).await.is_empty());
    // Adult content on, porn still hides at its own setting's default.
    w.adult_content();
    assert!(w.stories(true, ALICE).await.is_empty());
}

#[tokio::test]
async fn a_story_with_no_picture_to_show_is_passed_over_and_one_with_a_clip_too_long_shown_its_cover()
 {
    let w = world().await;
    w.fake.scores(0.1);
    let posted = Instant::now();
    // A picture that is a video, as writers before clips wrote one, and no
    // clip: nothing to show Clef, so not held for it.
    let uri = format!("at://{ALICE}/social.grain.story/v1");
    let record = json!({
        "$type": "social.grain.story",
        "media": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "video/mp4", "size": 1000},
        "aspectRatio": {"width": 9, "height": 16},
        "createdAt": grain::keys::now_iso(),
    });
    let applied = w
        .index
        .put(&uri, &atproto::Cid::of_cbor(b"v1").to_string(), &record);
    w.index.kept(&uri, applied.unwrap());
    let held = |w: &World| {
        w.index.read(|db| {
            let sql = "SELECT 1 FROM story_hold WHERE uri = ?1";
            db.prepare(sql).unwrap().exists([&uri]).unwrap()
        })
    };
    w.until("let go", |w| !held(w)).await;
    assert!(posted.elapsed() < w.hold, "let go before its hold lapsed");
    assert!(!w.scored(&uri));

    // A clip past `video::MOST_MILLIS`, which grain-serve never copies:
    // Clef is shown its cover alone.
    let clip = crate::common::clef::MISSING;
    let long = format!("at://{ALICE}/social.grain.story/long");
    let record = json!({
        "$type": "social.grain.story",
        "media": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
        "video": {
            "file": {"$type": "blob", "ref": {"$link": clip}, "mimeType": "video/mp4", "size": 1000},
            "duration": grain_serve::video::MOST_MILLIS + 1,
        },
        "aspectRatio": {"width": 9, "height": 16},
        "createdAt": grain::keys::now_iso(),
    });
    let applied = w
        .index
        .put(&long, &atproto::Cid::of_cbor(b"long").to_string(), &record);
    w.index.kept(&long, applied.unwrap());
    w.until("scored", |w| w.scored(&long)).await;
    let asked = w.fake.asked();
    let question = asked.iter().find(|(_, q)| q["state"]["video"] == clip);
    let images = question.unwrap().1["images"].as_array().unwrap();
    assert_eq!(images.len(), 1);
}
