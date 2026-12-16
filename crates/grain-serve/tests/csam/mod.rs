//! The scans against known CSAM, against a stand-in Arachnid Shield on loopback that
//! keeps every request it is sent and answers each with the next reply it
//! was given, or else for each hash as the test listed it: what grain-serve
//! puts new in its index from the reference PDS (`refreshRecords`) is
//! fetched there, hashed here, and only the hash sent. Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

use super::chat::{Person, World, eventually, moderated, world};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use grain_serve::csam::arachnid::{Config, PASSWORD, USERNAME};
use grain_serve::csam::{Scanner, Timing, pdq};
use grain_serve::index::Applied;
use grain_serve::{App, Settings};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const REFRESH: &str = "/xrpc/social.grain.sync.refreshRecords";
const STORY: &str = "/xrpc/social.grain.story.getStory?story=";
const PROFILE: &str = "/xrpc/social.grain.actor.getProfile?actor=";
const RESOLVE: &str = "/xrpc/social.grain.admin.resolveReport";
const USER: &str = "grain-test";
const SECRET: &str = "shield-sekrit";

/// Headers a reply carries, by name and value.
type Headers = Vec<(&'static str, &'static str)>;

/// What the stand-in Shield was sent, and what it answers.
#[derive(Default)]
pub(crate) struct Stand {
    /// Each request: its `authorization` header and the hashes it sent.
    pub(crate) asked: Mutex<Vec<(String, Vec<String>)>>,
    /// When each request came.
    at: Mutex<Vec<std::time::Instant>>,
    /// Replies to give first, in order: a status, headers and a body.
    replies: Mutex<VecDeque<(u16, Headers, Value)>>,
    /// What it says of a hash, by the hash: its classification and how it
    /// matched. Any other is no known match.
    listed: Mutex<HashMap<String, (String, String)>>,
    /// The hashes it leaves out of its answers.
    omitted: Mutex<HashSet<String>>,
    /// Whether it answers every request 503, as when it is down.
    down: Mutex<bool>,
}

impl Stand {
    /// Every hash it was sent, in order.
    pub(crate) fn hashes(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        asked.iter().flat_map(|(_, h)| h.clone()).collect()
    }

    fn reply(&self, status: u16, body: Value) {
        self.reply_with(status, vec![], body);
    }

    fn reply_with(&self, status: u16, headers: Vec<(&'static str, &'static str)>, body: Value) {
        let mut replies = self.replies.lock().unwrap();
        replies.push_back((status, headers, body));
    }

    /// Lists `hash` as `classification`, matched as `how`.
    pub(crate) fn list(&self, hash: &str, classification: &str, how: &str) {
        let said = (classification.to_string(), how.to_string());
        self.listed.lock().unwrap().insert(hash.to_string(), said);
    }

    /// Takes it down, or brings it up again: how many requests it was sent
    /// before.
    fn down(&self, down: bool) -> usize {
        let asked = self.asked.lock().unwrap();
        *self.down.lock().unwrap() = down;
        asked.len()
    }
}

async fn answer(
    State(stand): State<Arc<Stand>>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    let body: Value = serde_json::from_str(&body).unwrap();
    let auth = headers[header::AUTHORIZATION].to_str().unwrap().to_string();
    let hashes: Vec<String> = serde_json::from_value(body["hashes"].clone()).unwrap();
    let mut asked = stand.asked.lock().unwrap();
    asked.push((auth, hashes.clone()));
    stand.at.lock().unwrap().push(std::time::Instant::now());
    let down = *stand.down.lock().unwrap();
    drop(asked);
    if down {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({}))).into_response();
    }
    if let Some((status, headers, reply)) = stand.replies.lock().unwrap().pop_front() {
        let status = StatusCode::from_u16(status).unwrap();
        let mut res = (status, axum::Json(reply)).into_response();
        for (name, value) in headers {
            res.headers_mut().insert(name, value.parse().unwrap());
        }
        return res;
    }
    let listed = stand.listed.lock().unwrap();
    let omitted = stand.omitted.lock().unwrap();
    let scanned: serde_json::Map<String, Value> = hashes
        .into_iter()
        .filter(|h| !omitted.contains(h))
        .map(|h| {
            let said = match listed.get(&h) {
                Some((c, how)) => {
                    json!({"classification": c, "match_type": how, "near_match_details": []})
                }
                // As Shield answers one it knows nothing of.
                None => json!({"classification": "no-known-match"}),
            };
            (h, said)
        })
        .collect();
    axum::Json(json!({ "scanned_hashes": scanned })).into_response()
}

/// A stand-in Shield on loopback, and the settings that name it.
pub(crate) async fn stand() -> (Arc<Stand>, Config) {
    let stand = Arc::new(Stand::default());
    let app = axum::Router::new()
        .route("/v1/pdq", axum::routing::post(answer))
        .with_state(stand.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let config = Config {
        url,
        username: USER.into(),
        password: SECRET.into(),
    };
    (stand, config)
}

/// Timing for tests: nothing waits long, two hashes to a request, and a
/// hash is checked again only after an hour.
pub(crate) fn quick() -> Timing {
    Timing {
        gather: Duration::from_millis(20),
        tick: Duration::from_millis(50),
        rescan: Duration::from_secs(3600),
        retry: Duration::from_millis(10),
        most: Duration::from_millis(40),
        batch: 2,
        turns: 5,
        at_once: 2,
        attempts: 2,
        fetch: Duration::from_millis(1),
        sweep: 10,
        again: Duration::from_secs(3600),
    }
}

/// The scans of `w`'s index, sent to the stand-in, started.
pub(crate) async fn scanning(w: &World, timing: Timing) -> (Arc<Stand>, Arc<Scanner>) {
    let (stand, config) = stand().await;
    let scanner = Scanner::new(w.app.clone(), config, timing).unwrap();
    assert!(scanner.start());
    assert!(!scanner.start(), "once");
    (stand, scanner)
}

/// A PNG `w` by `h` of a gradient, nothing anyone would post, its colours
/// shifted by `shift` to make another picture of it.
pub(crate) fn gradient(w: u32, h: u32, shift: u32) -> Vec<u8> {
    let image = image::RgbImage::from_fn(w, h, |x, y| {
        let (x, y) = ((x + shift) % w, (y + shift) % h);
        image::Rgb([
            (x * 255 / w) as u8,
            (y * 255 / h) as u8,
            ((x * y) % 256) as u8,
        ])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The hash of `bytes`, as Shield is sent it.
pub(crate) fn hash_of(bytes: &[u8]) -> String {
    pdq::encode(&pdq::hash(bytes).unwrap().unwrap())
}

fn now() -> String {
    grain::keys::now_iso()
}

/// `who` writes `record` of `collection` at their PDS, as `rkey` if given,
/// and grain-serve is told of it as the clients tell it: its URI.
async fn post(
    w: &World,
    who: &Person,
    collection: &str,
    rkey: Option<&str>,
    record: Value,
) -> String {
    let mut input = json!({"repo": who.did, "collection": collection, "record": record});
    let nsid = match rkey {
        Some(rkey) => {
            input["rkey"] = rkey.into();
            "com.atproto.repo.putRecord"
        }
        None => "com.atproto.repo.createRecord",
    };
    let made = w.at_pds(who, nsid, input).await;
    let uri = made["uri"].as_str().unwrap().to_string();
    let (status, out) = w.post(who, REFRESH, json!({"uris": [uri]})).await;
    assert_eq!(status, 200, "{out}");
    uri
}

async fn photo(w: &World, who: &Person, blob: &Value) -> String {
    let record = json!({"$type": "social.grain.photo", "photo": blob, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": now()});
    post(w, who, "social.grain.photo", None, record).await
}

async fn story(w: &World, who: &Person, blob: &Value) -> String {
    let record = json!({"$type": "social.grain.story", "media": blob,
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": now()});
    post(w, who, "social.grain.story", None, record).await
}

/// Whether Shield last answered for each part of the blob `cid`, and
/// whether it matched then (none before it answered).
fn scanned(w: &World, cid: &str) -> Vec<(bool, Option<bool>)> {
    w.index.read(|db| {
        let sql = "SELECT scanned_at IS NOT NULL,
                     CASE WHEN scanned_at IS NOT NULL THEN matched_by IS NOT NULL END
                   FROM csam_scan WHERE cid = ?1 ORDER BY part";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt
            .query_map([cid], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    })
}

/// The services each part of the blob `cid` matched, as the index keeps
/// them: by name alone.
fn matched_by(w: &World, cid: &str) -> Vec<Option<String>> {
    w.index.read(|db| {
        let sql = "SELECT matched_by FROM csam_scan WHERE cid = ?1 ORDER BY part";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([cid], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    })
}

/// The reports filed, each its id, subject, label, reason and whether it
/// holds its subject.
fn reports(w: &World) -> Vec<(i64, String, String, String, bool)> {
    w.index.read(|db| {
        let sql = "SELECT id, subject_uri, label, reason, hold FROM report ORDER BY id -- scans: report, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)));
        rows.unwrap().map(Result::unwrap).collect()
    })
}

fn cid(blob: &Value) -> String {
    blob["ref"]["$link"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn an_image_with_no_match_sends_its_hash_alone_and_holds_nothing() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let png = gradient(64, 48, 0);
    let blob = w.upload(&alice, png.clone(), "image/png").await;
    let uri = photo(&w, &alice, &blob).await;
    eventually("scanned", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    // Only the hash went, as Grain's API user.
    let asked = stand.asked.lock().unwrap().clone();
    use base64::Engine;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{SECRET}"));
    assert_eq!(asked, [(format!("Basic {basic}"), vec![hash_of(&png)])]);
    assert!(reports(&w).is_empty());
    assert!(w.index.holds("photo", &uri).unwrap());
    // Changed, with the same picture: not fetched nor sent again.
    let record = json!({"$type": "social.grain.photo", "photo": blob, "alt": "fog",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": now()});
    let rkey = uri.rsplit('/').next().unwrap();
    post(&w, &alice, "social.grain.photo", Some(rkey), record).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(stand.hashes().len(), 1);
}

#[tokio::test]
async fn an_exact_match_is_held_and_reported_until_a_person_decides() {
    let w = moderated().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let png = gradient(64, 48, 1);
    stand.list(&hash_of(&png), "csam", "exact");
    let blob = w.upload(&alice, png, "image/png").await;
    let uri = story(&w, &alice, &blob).await;
    eventually("held", async || !reports(&w).is_empty()).await;
    let (id, subject, label, reason, hold) = reports(&w).remove(0);
    assert_eq!(
        (subject.as_str(), label.as_str(), hold),
        (uri.as_str(), "csae", true)
    );
    assert!(
        reason.starts_with("Arachnid Shield: known CSAM, exact match. Held"),
        "{reason}"
    );
    assert_eq!(scanned(&w, &cid(&blob)), [(true, Some(true))]);
    // Which service matched is kept; what it said, only in the report.
    assert_eq!(
        matched_by(&w, &cid(&blob)),
        [Some("Arachnid Shield".into())]
    );
    // Out of view, though no admin took it down.
    assert_eq!(w.served.get(&format!("{STORY}{uri}")).await.1, json!({}));

    // Another record carrying it is held as it arrives, not sent again.
    let again = photo(&w, &alice, &blob).await;
    eventually("held again", async || reports(&w).len() == 2).await;
    let held = reports(&w).remove(1);
    assert_eq!(held.1, again);
    assert!(
        held.3
            .starts_with("Arachnid Shield: an image that matched before. Held"),
        "{}",
        held.3
    );
    assert_eq!(stand.hashes().len(), 1);

    // Dismissed, it shows again.
    let admin = w.admin.as_ref().unwrap();
    let (status, out) = w
        .post(admin, RESOLVE, json!({"id": id, "action": "dismiss"}))
        .await;
    assert_eq!(status, 200, "{out}");
    let (_, out) = w.served.get(&format!("{STORY}{uri}")).await;
    assert_eq!(out["story"]["uri"], uri);
    assert_eq!(reports(&w).len(), 2);
}

#[tokio::test]
async fn a_near_match_of_an_avatar_holds_the_profile() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let png = gradient(64, 48, 2);
    stand.list(&hash_of(&png), "harmful-abusive-material", "near");
    let plain = w.upload(&alice, gradient(64, 48, 3), "image/png").await;
    let record =
        json!({"$type": "social.grain.actor.profile", "displayName": "Me", "avatar": plain});
    post(
        &w,
        &alice,
        "social.grain.actor.profile",
        Some("self"),
        record,
    )
    .await;
    eventually("scanned", async || {
        scanned(&w, &cid(&plain)) == [(true, Some(false))]
    })
    .await;
    let (_, out) = w.served.get(&format!("{PROFILE}{}", alice.did)).await;
    assert!(out["avatar"].is_string(), "{out}");

    // A new avatar, changed in place, is scanned as it changes.
    let avatar = w.upload(&alice, png, "image/png").await;
    let record =
        json!({"$type": "social.grain.actor.profile", "displayName": "Me", "avatar": avatar});
    post(
        &w,
        &alice,
        "social.grain.actor.profile",
        Some("self"),
        record,
    )
    .await;
    eventually("held", async || !reports(&w).is_empty()).await;
    let reason = &reports(&w)[0].3;
    assert!(
        reason.starts_with("Arachnid Shield: known harmful-abusive material, near match. Held"),
        "{reason}"
    );
    let (status, out) = w.served.get(&format!("{PROFILE}{}", alice.did)).await;
    assert_eq!(status, 200, "{out}");
    assert!(
        out.get("avatar").is_none() && out.get("displayName").is_none(),
        "{out}"
    );
}

#[tokio::test]
async fn the_service_failing_blocks_nothing_and_its_hashes_are_sent_again() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    // A 401, as when C3P suspends Grain's access, a 500, and an answer
    // that leaves the hash out: then it answers.
    stand.reply(401, json!({"detail": "Invalid credentials"}));
    stand.reply(500, json!({}));
    stand.reply(200, json!({"scanned_hashes": {}}));
    let alice = w.person().await;
    let png = gradient(64, 48, 4);
    let blob = w.upload(&alice, png.clone(), "image/png").await;
    let uri = photo(&w, &alice, &blob).await;
    // Indexed at once, whatever Shield does.
    assert!(w.index.holds("photo", &uri).unwrap());
    eventually("answered at last", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    let hashes = stand.hashes();
    assert!(
        hashes.len() >= 4 && hashes.iter().all(|h| *h == hash_of(&png)),
        "{hashes:?}"
    );
}

#[tokio::test]
async fn a_429_waits_as_long_as_shields_ratelimit_header_says() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    // Out of its 10,000 hashes a minute: wait a second, it says, by the
    // IETF RateLimit header Shield sends; far past the 10 ms a failure
    // would wait.
    let limited = vec![
        ("ratelimit-policy", "\"burst\";q=10000;w=60;qu=\"x-frames\""),
        ("ratelimit", "\"burst\";r=0;t=1"),
    ];
    stand.reply_with(429, limited, json!({"detail": "Too many requests"}));
    let alice = w.person().await;
    let blob = w.upload(&alice, gradient(64, 48, 11), "image/png").await;
    photo(&w, &alice, &blob).await;
    eventually("answered after the wait", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    let at = stand.at.lock().unwrap().clone();
    assert_eq!(at.len(), 2, "asked again once, after the wait");
    let waited = at[1] - at[0];
    assert!(waited >= Duration::from_millis(950), "{waited:?}");
}

#[tokio::test]
async fn a_hash_listed_later_is_caught_when_checked_again() {
    let w = world().await;
    let timing = Timing {
        rescan: Duration::ZERO,
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    let alice = w.person().await;
    let png = gradient(64, 48, 5);
    let blob = w.upload(&alice, png.clone(), "image/png").await;
    let uri = photo(&w, &alice, &blob).await;
    eventually("scanned", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    assert!(reports(&w).is_empty());
    // Added to the list after: the next check finds it.
    stand.list(&hash_of(&png), "csam", "exact");
    eventually("held", async || !reports(&w).is_empty()).await;
    assert_eq!(reports(&w)[0].1, uri);
    // Checked again and again, still matching, it is held once.
    let sent = stand.hashes().len();
    eventually("checked again", async || stand.hashes().len() > sent + 2).await;
    assert_eq!(reports(&w).len(), 1);
}

/// Puts `record` of `collection` in the index as backfill would, which
/// scans nothing: its URI.
fn backfilled(w: &World, who: &Person, collection: &str, mut record: Value) -> String {
    let uri = format!("at://{}/{collection}/{}", who.did, grain::keys::tid());
    record["$type"] = collection.into();
    record["createdAt"] = now().into();
    let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
    w.index.put(&uri, &cid, &record).unwrap();
    uri
}

#[tokio::test]
async fn hashes_and_bytes_from_elsewhere_are_checked_and_what_is_gone_is_not() {
    let w = world().await;
    let (stand, scanner) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let ratio = json!({"width": 64, "height": 48});
    // A blob its PDS does not have: tried, dropped, nothing kept.
    let lost = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";
    let missing =
        json!({"$type": "blob", "ref": {"$link": lost}, "mimeType": "image/png", "size": 10});
    let record = json!({"photo": missing, "alt": "", "aspectRatio": ratio});
    let photo = backfilled(&w, &alice, "social.grain.photo", record);
    w.index.kept(&photo, Applied::Created);
    assert!(scanner.arrived(&photo).await.is_err());

    // A story whose picture is a video: no image to hash, nor a clip,
    // which only `video.file` is (`clip_frames_*` below).
    let video = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";
    let media =
        json!({"$type": "blob", "ref": {"$link": video}, "mimeType": "video/mp4", "size": 10});
    let clip = backfilled(
        &w,
        &alice,
        "social.grain.story",
        json!({"media": media, "aspectRatio": ratio}),
    );
    assert!(scanner.arrived(&clip).await.is_ok(), "no image to hash");
    assert!(scanned(&w, video).is_empty());
    // Bytes from elsewhere kept already: not hashed again.
    for _ in 0..2 {
        let again = gradient(64, 48, 6).into();
        scanner
            .scan_bytes(&clip, &alice.did, video, again)
            .await
            .unwrap();
    }
    // A clip its PDS does not have: no copy, so no frames, tried again
    // later rather than refused.
    let lost_clip = "bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku";
    let file =
        json!({"$type": "blob", "ref": {"$link": lost_clip}, "mimeType": "video/mp4", "size": 10});
    let cover =
        json!({"$type": "blob", "ref": {"$link": lost}, "mimeType": "image/png", "size": 10});
    let record = json!({"media": cover, "aspectRatio": ratio,
        "video": {"file": file, "duration": 4000}});
    let story = backfilled(&w, &alice, "social.grain.story", record);
    assert!(scanner.arrived(&story).await.is_err());
    let check = grain_serve::csam::CHECK;
    assert!(!w.index.clip_refusal(lost_clip, check).unwrap());

    // Bytes fetched elsewhere, too small to hash: nothing kept.
    let tiny = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
    let bytes = gradient(4, 4, 0).into();
    scanner
        .scan_bytes(&clip, &alice.did, tiny, bytes)
        .await
        .unwrap();
    assert!(scanned(&w, tiny).is_empty());
    // Of a record the index does not hold: forgotten, not sent.
    let gone = format!("at://{}/social.grain.photo/gone", alice.did);
    let png = gradient(64, 48, 9);
    let orphan = "bafkreielloo3bqj5wjbfnsbjvi3evkimnuxlummlsizkjk4tco4vju2vl4";
    scanner
        .scan_bytes(&gone, &alice.did, orphan, png.clone().into())
        .await
        .unwrap();
    eventually("forgotten", async || scanned(&w, orphan).is_empty()).await;
    assert!(!stand.hashes().contains(&hash_of(&png)));
    assert!(scanned(&w, lost).is_empty());
    assert!(w.index.holds("photo", &photo).unwrap());
}

#[tokio::test]
async fn unset_it_asks_nothing_and_half_set_it_refuses_to_start() {
    let w = world().await;
    let (stand, config) = stand().await;
    let alice = w.person().await;
    let blob = w.upload(&alice, gradient(64, 48, 10), "image/png").await;
    // No settings: nothing hashed, nothing asked.
    let none = Settings::default();
    assert!(!none.csam(&w.app).unwrap());
    photo(&w, &alice, &blob).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(stand.hashes().is_empty());
    assert!(scanned(&w, &cid(&blob)).is_empty());

    // One of the two: refused.
    for half in [USERNAME, PASSWORD] {
        let refused = Settings::parse(&["grain-serve".into()], |n| (n == half).then(|| "x".into()));
        assert!(refused.unwrap_err().contains("go together"));
    }
    // Both, with no index or no DID to file reports: refused.
    let set = Settings {
        arachnid: Some(config.clone()),
        ..Settings::default()
    };
    let bare = Arc::new(App::bare(w.app.ctx.clone()));
    assert!(set.csam(&bare).is_err());
    assert!(Scanner::new(bare, config, quick()).is_none());
    // Both, on a server that has them: started.
    assert!(set.csam(&w.app).unwrap());
}

/// When the hash of the blob `cid` is next sent.
fn due_at(w: &World, cid: &str) -> String {
    w.index.read(|db| {
        let sql = "SELECT due_at FROM csam_scan WHERE cid = ?1";
        db.query_row(sql, [cid], |r| r.get(0)).unwrap()
    })
}

#[tokio::test]
async fn a_hash_left_out_of_an_answer_heads_no_request_after() {
    let w = world().await;
    // Sent again only after an hour, well past the test.
    let timing = Timing {
        retry: Duration::from_secs(3600),
        most: Duration::from_secs(3600),
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    let alice = w.person().await;
    let (left, kept) = (gradient(64, 48, 40), gradient(64, 48, 41));
    stand.omitted.lock().unwrap().insert(hash_of(&left));
    let left = w.upload(&alice, left.clone(), "image/png").await;
    let kept = w.upload(&alice, kept, "image/png").await;
    photo(&w, &alice, &left).await;
    photo(&w, &alice, &kept).await;
    eventually("the other answered", async || {
        scanned(&w, &cid(&kept)) == [(true, Some(false))]
    })
    .await;
    // One posted after is answered too: the hash left out does not head
    // its request, nor fail it.
    let after = w.upload(&alice, gradient(64, 48, 42), "image/png").await;
    photo(&w, &alice, &after).await;
    eventually("one after answered", async || {
        scanned(&w, &cid(&after)) == [(true, Some(false))]
    })
    .await;
    // Nothing kept of it but when it is sent again, after the retry.
    assert_eq!(scanned(&w, &cid(&left)), [(false, None)]);
    let left_hash = hash_of(&gradient(64, 48, 40));
    let sent = stand.hashes().iter().filter(|h| **h == left_hash).count();
    assert_eq!(sent, 1);
    let in_half_an_hour = grain::keys::iso(grain::keys::now_micros() + 1_800_000_000);
    assert!(due_at(&w, &cid(&left)) > in_half_an_hour);
}

#[tokio::test]
async fn a_failure_is_sent_again_after_its_wait_not_the_next_tick() {
    let w = world().await;
    // Due hashes are looked for only every hour: a failure is retried
    // after its 10 ms all the same.
    let timing = Timing {
        tick: Duration::from_secs(3600),
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    stand.reply(500, json!({}));
    let alice = w.person().await;
    let blob = w.upload(&alice, gradient(64, 48, 43), "image/png").await;
    photo(&w, &alice, &blob).await;
    eventually("answered after the retry", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    let at = stand.at.lock().unwrap().clone();
    assert_eq!(at.len(), 2);
    assert!(
        at[1] - at[0] < Duration::from_secs(1),
        "{:?}",
        at[1] - at[0]
    );
}

/// A profile of `who`'s with `avatar`, posted.
async fn avatar(w: &World, who: &Person, avatar: &Value) -> String {
    let record =
        json!({"$type": "social.grain.actor.profile", "displayName": "Me", "avatar": avatar});
    let collection = "social.grain.actor.profile";
    post(w, who, collection, Some("self"), record).await
}

#[tokio::test]
async fn images_indexed_before_the_checks_began_are_swept() {
    let w = world().await;
    let alice = w.person().await;
    // A photo, a story's picture and an avatar, indexed while grain-serve
    // checked nothing.
    let pngs: Vec<Vec<u8>> = (50..53).map(|shift| gradient(64, 48, shift)).collect();
    let mut blobs = Vec::new();
    for png in &pngs {
        blobs.push(w.upload(&alice, png.clone(), "image/png").await);
    }
    let held = photo(&w, &alice, &blobs[0]).await;
    story(&w, &alice, &blobs[1]).await;
    avatar(&w, &alice, &blobs[2]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(blobs.iter().all(|b| scanned(&w, &cid(b)).is_empty()));

    // Checked now: each is fetched from its PDS, hashed and sent.
    let (stand, _) = scanning(&w, quick()).await;
    stand.list(&hash_of(&pngs[0]), "csam", "exact");
    eventually("swept", async || {
        scanned(&w, &cid(&blobs[0])) == [(true, Some(true))]
            && scanned(&w, &cid(&blobs[1])) == [(true, Some(false))]
            && scanned(&w, &cid(&blobs[2])) == [(true, Some(false))]
    })
    .await;
    let mut sent = stand.hashes();
    sent.sort();
    let mut hashes: Vec<String> = pngs.iter().map(|p| hash_of(p)).collect();
    hashes.sort();
    assert_eq!(sent, hashes);
    eventually("held", async || reports(&w).iter().any(|r| r.1 == held)).await;
}

#[tokio::test]
async fn the_sweep_yields_to_new_arrivals() {
    let w = world().await;
    let alice = w.person().await;
    let mut old = Vec::new();
    for shift in [60, 61] {
        let blob = w.upload(&alice, gradient(64, 48, shift), "image/png").await;
        photo(&w, &alice, &blob).await;
        old.push(blob);
    }
    // A fetch that fails waits 2 s before it is tried again.
    let timing = Timing {
        tick: Duration::from_millis(200),
        fetch: Duration::from_secs(2),
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    stand.down(true);
    // A new photo whose blob its PDS lacks: hashing it takes 2 s, failing,
    // and the sweep hashes nothing meanwhile.
    let lost = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";
    let missing =
        json!({"$type": "blob", "ref": {"$link": lost}, "mimeType": "image/png", "size": 10});
    let ratio = json!({"width": 64, "height": 48});
    let record = json!({"photo": missing, "alt": "", "aspectRatio": ratio});
    let slow = backfilled(&w, &alice, "social.grain.photo", record);
    w.index.kept(&slow, Applied::Created);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(old.iter().all(|b| scanned(&w, &cid(b)).is_empty()));

    // A new photo while Shield is down: the sweep's hashes wait behind
    // it.
    let new = w.upload(&alice, gradient(64, 48, 62), "image/png").await;
    photo(&w, &alice, &new).await;
    let all = [&new, &old[0], &old[1]];
    eventually("all hashed", async || {
        all.iter().all(|b| !scanned(&w, &cid(b)).is_empty())
    })
    .await;
    let before = stand.down(false);
    eventually("all answered", async || {
        all.iter()
            .all(|b| scanned(&w, &cid(b)) == [(true, Some(false))])
    })
    .await;
    // The first request once it is up leads with the new photo's hash.
    let asked = stand.asked.lock().unwrap().clone();
    assert_eq!(asked[before].1[0], hash_of(&gradient(64, 48, 62)));
}

#[tokio::test]
async fn the_sweep_goes_on_after_a_restart_from_where_it_stood() {
    let w = world().await;
    let alice = w.person().await;
    let mut blobs = Vec::new();
    for shift in [70, 71, 72] {
        let blob = w.upload(&alice, gradient(64, 48, shift), "image/png").await;
        photo(&w, &alice, &blob).await;
        blobs.push(blob);
    }
    let hashed = || {
        let kept = blobs.iter().filter(|b| !scanned(&w, &cid(b)).is_empty());
        kept.count()
    };
    let (stand, config) = stand().await;
    let timing = Timing {
        sweep: 2,
        ..quick()
    };
    let first = Scanner::new(w.app.clone(), config.clone(), timing).unwrap();
    assert!(first.sweep().await.unwrap(), "more to read");
    assert_eq!(hashed(), 2);
    // Its hashes not yet sent, it reads no more.
    assert!(first.sweep().await.unwrap());
    assert_eq!(hashed(), 2);
    first.send_due().await.unwrap();
    drop(first);

    // Restarted, with nothing but what the index keeps: it goes on from
    // the third, and that is the last.
    let then = Scanner::new(w.app.clone(), config, timing).unwrap();
    assert!(!then.sweep().await.unwrap(), "done");
    assert_eq!(hashed(), 3);
    then.send_due().await.unwrap();
    assert_eq!(stand.hashes().len(), 3);
    assert!(!then.sweep().await.unwrap());
}

/// When the sweep's last passes ended, once every source is done: the
/// clips' pass, and the images' photos, stories, profiles, private
/// accounts' spaces and close friends'.
fn pass_ended(w: &World) -> Option<String> {
    w.index.read(|db| {
        let sql = "SELECT CASE WHEN count(done_at) = 6 THEN max(done_at) END FROM csam_sweep";
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    })
}

#[tokio::test]
async fn what_backfill_puts_after_a_pass_is_swept_on_the_next() {
    let w = world().await;
    // The next pass 3 s after one ends, in place of a day.
    let timing = Timing {
        again: Duration::from_secs(3),
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    eventually("through the index", async || pass_ended(&w).is_some()).await;
    let ended = pass_ended(&w).unwrap();

    // An account backfill finds after: its photo, put in the index as
    // backfill puts it, telling the scans nothing.
    let bob = w.person().await;
    let png = gradient(64, 48, 80);
    let blob = w.upload(&bob, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": blob, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": now()});
    let input = json!({"repo": bob.did, "collection": "social.grain.photo", "record": record});
    let made = w.at_pds(&bob, "com.atproto.repo.createRecord", input).await;
    let uri = made["uri"].as_str().unwrap();
    w.index
        .put(uri, made["cid"].as_str().unwrap(), &record)
        .unwrap();

    eventually("swept on the next pass", async || {
        scanned(&w, &cid(&blob)) == [(true, Some(false))]
    })
    .await;
    assert_eq!(stand.hashes(), [hash_of(&png)]);
    // Not before that pass was due.
    let after: f64 = w.index.read(|db| {
        let sql = "SELECT (julianday(hashed_at) - julianday(?2)) * 86400 FROM csam_scan
                   WHERE cid = ?1";
        db.query_row(sql, [cid(&blob), ended], |r| r.get(0))
            .unwrap()
    });
    assert!(after >= 2.99, "hashed {after} s after the pass ended");
}

/// A clip of ffmpeg's test pattern, 144 by 256: H.264 in MP4, four
/// seconds long, so four frames, a second apart.
pub(crate) fn h264() -> Vec<u8> {
    std::fs::read(fixture()).unwrap()
}

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/clip-h264.mp4")
}

/// The hashes of the frames of [`h264`], in order, as Shield is sent them.
pub(crate) async fn frame_hashes() -> Vec<String> {
    let frames = grain_serve::clip::frames::frames(&fixture()).await.unwrap();
    let hashes = frames.into_iter().filter_map(|f| pdq::hash_frame(f.image));
    hashes.map(|h| pdq::encode(&h)).collect()
}

/// `who` posts a story of a cover, the clip `bytes` and an overlay of its
/// own by `shift`, told to grain-serve as the clients tell it: its URI,
/// the clip's CID, and the overlay's PNG.
async fn clip_story(
    w: &World,
    who: &Person,
    bytes: Vec<u8>,
    shift: u32,
) -> (String, String, Vec<u8>) {
    let cover = w.upload(who, gradient(64, 48, shift), "image/png").await;
    let file = w.upload(who, bytes, "video/mp4").await;
    let overlay_png = gradient(48, 64, shift + 1);
    let overlay = w.upload(who, overlay_png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.story", "media": cover,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": now(),
        "video": {"file": file, "overlay": overlay, "duration": 4000}});
    let uri = post(w, who, "social.grain.story", None, record).await;
    (uri, cid(&file), overlay_png)
}

/// The story at `uri`'s clip as anyone is given it, if they are: its
/// path at grain-serve.
async fn clip_path(w: &World, uri: &str) -> Option<String> {
    let (_, out) = w.served.get(&format!("{STORY}{uri}")).await;
    let file = out["story"]["video"]["file"].as_str()?;
    Some(file[file.find(grain_serve::clip::PREFIX)?..].to_string())
}

/// The path the story `uri`'s clip `cid` would be at, signed.
fn signed(w: &World, uri: &str, cid: &str) -> String {
    let (did, rkey) = (
        uri.split('/').nth(2).unwrap(),
        uri.rsplit('/').next().unwrap(),
    );
    let url = w.app.cdn.clip_url("public", did, rkey, cid).unwrap();
    url[url.find(grain_serve::clip::PREFIX).unwrap()..].to_string()
}

#[tokio::test]
async fn a_clip_with_no_match_is_served_and_given_to_bunny_once_checked() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let started = std::time::Instant::now();
    let (uri, clip, overlay) = clip_story(&w, &alice, h264(), 90).await;
    eventually("served", async || clip_path(&w, &uri).await.is_some()).await;
    eprintln!(
        "a 4 s clip, posted, checked and served in {:?}",
        started.elapsed()
    );
    let path = clip_path(&w, &uri).await.unwrap();
    let (status, _, body) = w.served.fetch(&path, &[]).await;
    assert_eq!((status, body), (200, Some(h264())));
    // Its frames' hashes went, in order, in one request of their own; the
    // overlay's after, as the clip is checked first.
    let frames = frame_hashes().await;
    assert_eq!(frames.len(), 4);
    let asked = stand.asked.lock().unwrap().clone();
    assert!(asked.iter().any(|(_, h)| *h == frames), "{asked:?}");
    eventually("overlay", async || {
        stand.hashes().contains(&hash_of(&overlay))
    })
    .await;
    assert_eq!(scanned(&w, &clip).len(), 4);
    // Given to Bunny, byte for byte.
    bunny.until("made", |b| b.made().len() == 1).await;
    let (guid, title) = bunny.made()[0].clone();
    assert_eq!(title, uri);
    bunny
        .until("uploaded", |b| b.uploaded(&guid).is_some())
        .await;
    assert_eq!(bunny.uploaded(&guid).unwrap(), h264());
    assert!(reports(&w).is_empty());
}

#[tokio::test]
async fn a_frame_in_the_middle_that_matches_holds_the_story_and_its_clip_is_never_served() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let (stand, _) = scanning(&w, quick()).await;
    let frames = frame_hashes().await;
    stand.list(&frames[2], "csam", "near");
    let alice = w.person().await;
    let (uri, clip, _) = clip_story(&w, &alice, h264(), 92).await;
    eventually("held", async || reports(&w).iter().any(|r| r.1 == uri)).await;
    let (_, subject, label, reason, hold) = reports(&w).remove(0);
    assert_eq!(
        (subject.as_str(), label.as_str(), hold),
        (uri.as_str(), "csae", true)
    );
    assert!(
        reason.starts_with("Arachnid Shield: known CSAM, near match. Held"),
        "{reason}"
    );
    assert_eq!(
        matched_by(&w, &clip),
        [None, None, Some("Arachnid Shield".into()), None]
    );
    // Out of view; its clip at no URL, though one were signed; and never
    // given to Bunny.
    assert_eq!(w.served.get(&format!("{STORY}{uri}")).await.1, json!({}));
    assert_eq!(w.served.fetch(&signed(&w, &uri, &clip), &[]).await.0, 404);
    assert!(!w.index.clip_cleared(&clip).unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bunny.made(), []);
}

#[tokio::test]
async fn a_clip_waits_while_the_service_is_down_and_is_served_once_it_answers() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let (stand, _) = scanning(&w, quick()).await;
    stand.down(true);
    let alice = w.person().await;
    let (uri, clip, _) = clip_story(&w, &alice, h264(), 94).await;
    // Its frames read, hashed and sent at once, and refused.
    let frames = frame_hashes().await;
    eventually("its frames sent", async || {
        let asked = stand.asked.lock().unwrap();
        asked.iter().any(|(_, h)| *h == frames)
    })
    .await;
    assert_eq!(scanned(&w, &clip), [(false, None); 4]);
    // The story shows, as its cover; its clip nowhere.
    let (status, out) = w.served.get(&format!("{STORY}{uri}")).await;
    assert_eq!(status, 200, "{out}");
    assert!(out["story"].get("video").is_none(), "{out}");
    assert_eq!(w.served.fetch(&signed(&w, &uri, &clip), &[]).await.0, 404);
    assert_eq!(bunny.made(), []);
    // Up again: checked as it is sent again, then served and given.
    stand.down(false);
    eventually("served", async || clip_path(&w, &uri).await.is_some()).await;
    bunny.until("made", |b| b.made().len() == 1).await;
}

#[tokio::test]
async fn a_clip_ffmpeg_cannot_read_is_refused_at_once_and_never_served() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let mut broken = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    broken.extend((0..4096u32).map(|n| (n * 13) as u8));
    let started = std::time::Instant::now();
    let (uri, clip, overlay) = clip_story(&w, &alice, broken, 96).await;
    let check = grain_serve::csam::CHECK;
    eventually("refused", async || {
        w.index.clip_refusal(&clip, check).unwrap()
    })
    .await;
    assert!(started.elapsed() < grain_serve::clip::frames::TAKES);
    // Nothing of it sent, its overlay checked all the same; the story its
    // cover, its clip nowhere, nor at Bunny.
    eventually("overlay", async || {
        stand.hashes().contains(&hash_of(&overlay))
    })
    .await;
    assert!(scanned(&w, &clip).is_empty());
    let (_, out) = w.served.get(&format!("{STORY}{uri}")).await;
    assert!(out["story"].get("video").is_none(), "{out}");
    // To its author too: refused, it is never processing.
    let own = w.ok(&alice, &format!("{STORY}{uri}")).await;
    assert!(own["story"].get("video").is_none(), "{own}");
    assert_eq!(w.served.fetch(&signed(&w, &uri, &clip), &[]).await.0, 404);
    // Told again, as the stream delivers it again: not read again.
    w.index.kept(&uri, Applied::Updated);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.index.clip_refusal(&clip, check).unwrap());
    assert_eq!(bunny.made(), []);

    // A clip whose frames are too small to hash, 4 by 4: refused too.
    let tiny = std::fs::read(fixture().with_file_name("clip-tiny.mp4")).unwrap();
    let (uri, clip, _) = clip_story(&w, &alice, tiny, 97).await;
    eventually("refused", async || {
        w.index.clip_refusal(&clip, check).unwrap()
    })
    .await;
    assert!(scanned(&w, &clip).is_empty());
    assert!(clip_path(&w, &uri).await.is_none());
}

/// `who` posts a story of a cover by `shift` and the clip [`h264`], and
/// it is put in the index as it was before clips were checked, telling
/// the scans nothing: its URI and the clip's CID.
async fn old_clip_story(w: &World, who: &Person, shift: u32) -> (String, String) {
    let file = w.upload(who, h264(), "video/mp4").await;
    let cover = w.upload(who, gradient(64, 48, shift), "image/png").await;
    let record = json!({"$type": "social.grain.story", "media": cover,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": now(),
        "video": {"file": file, "duration": 4000}});
    let input = json!({"repo": who.did, "collection": "social.grain.story", "record": record});
    let made = w.at_pds(who, "com.atproto.repo.createRecord", input).await;
    let uri = made["uri"].as_str().unwrap().to_string();
    w.index
        .put(&uri, made["cid"].as_str().unwrap(), &record)
        .unwrap();
    (uri, cid(&file))
}

#[tokio::test]
async fn clips_posted_before_the_checks_are_swept_before_photos() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let alice = w.person().await;
    // A photo and a story's clip, indexed while nothing checked clips:
    // the clip served by nothing until checked.
    let png = gradient(64, 48, 99);
    let blob = w.upload(&alice, png.clone(), "image/png").await;
    photo(&w, &alice, &blob).await;
    let (uri, clip) = old_clip_story(&w, &alice, 98).await;
    assert!(clip_path(&w, &uri).await.is_none());

    // The sweep's first page is the clips': checked, its frames sent at
    // once in a request of their own, and served; the photo not yet read.
    let (stand, config) = stand().await;
    let scanner = Scanner::new(w.app.clone(), config, quick()).unwrap();
    assert!(scanner.sweep().await.unwrap());
    assert!(w.index.clip_cleared(&clip).unwrap());
    let frames = frame_hashes().await;
    let asked = stand.asked.lock().unwrap().clone();
    assert!(asked.iter().any(|(_, h)| *h == frames), "{asked:?}");
    assert!(scanned(&w, &cid(&blob)).is_empty(), "photos after");
    assert!(clip_path(&w, &uri).await.is_some());
    let through: Option<String> = w.index.read(|db| {
        let sql = "SELECT done_at FROM csam_sweep WHERE source = 'clips'";
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    });
    assert!(through.is_some(), "the clips' pass is through");

    // Then the images'.
    scanner.send_due().await.unwrap();
    scanner.sweep().await.unwrap();
    assert!(!scanned(&w, &cid(&blob)).is_empty());
}

#[tokio::test]
async fn a_clip_posted_before_the_checks_is_checked_once_read_and_named_by_the_next_read() {
    let bunny = crate::bunny::stand().await;
    let w = super::chat::with_videos(bunny.library()).await;
    let alice = w.person().await;
    let (uri, clip) = old_clip_story(&w, &alice, 100).await;
    // Checking, but sweeping nothing: a tick an hour long.
    let timing = Timing {
        tick: Duration::from_secs(3600),
        ..quick()
    };
    let (stand, _) = scanning(&w, timing).await;
    // A read: its cover, and its clip asked to be checked, at once.
    assert!(clip_path(&w, &uri).await.is_none());
    eventually("checked", async || w.index.clip_cleared(&clip).unwrap()).await;
    // The next read names it, and it is served.
    let path = clip_path(&w, &uri).await.unwrap();
    let (status, _, body) = w.served.fetch(&path, &[]).await;
    assert_eq!((status, body), (200, Some(h264())));
    // Checked once, its frames sent in a request of their own.
    let frames = frame_hashes().await;
    let asked = stand.asked.lock().unwrap().clone();
    let sent = asked.iter().filter(|(_, h)| *h == frames).count();
    assert_eq!(sent, 1, "{asked:?}");
}

/// A clip of ffmpeg's test pattern at 1080 by 1920, as a phone records a
/// story, fifteen seconds long, the longest the composer records.
fn fifteen_seconds() -> std::path::PathBuf {
    fixture().with_file_name("clip-15s.mp4")
}

/// `who` writes a story of a cover by `shift` and the clip `bytes`,
/// `duration` milliseconds long, at their PDS, grain-serve told nothing
/// yet: its URI and the clip's CID.
async fn write_clip_story(
    w: &World,
    who: &Person,
    bytes: Vec<u8>,
    duration: u32,
    shift: u32,
) -> (String, String) {
    let cover = w.upload(who, gradient(64, 48, shift), "image/png").await;
    let file = w.upload(who, bytes, "video/mp4").await;
    let record = json!({"$type": "social.grain.story", "media": cover,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": now(),
        "video": {"file": file, "duration": duration}});
    let input = json!({"repo": who.did, "collection": "social.grain.story", "record": record});
    let made = w.at_pds(who, "com.atproto.repo.createRecord", input).await;
    (made["uri"].as_str().unwrap().to_string(), cid(&file))
}

/// grain-serve told of `uri` by `who`, as HUD tells it after a write: how
/// long it took to answer.
async fn told(w: &World, who: &Person, uri: &str) -> Duration {
    let started = std::time::Instant::now();
    let (status, out) = w.post(who, REFRESH, json!({"uris": [uri]})).await;
    assert_eq!(status, 200, "{out}");
    started.elapsed()
}

#[tokio::test]
async fn a_story_is_answered_for_once_its_clip_is_checked_so_the_next_read_plays_it() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    let clip = std::fs::read(fifteen_seconds()).unwrap();
    let (uri, cid) = write_clip_story(&w, &alice, clip.clone(), 15_000, 110).await;
    let took = told(&w, &alice, &uri).await;
    eprintln!("a 15 s 1080x1920 clip: refreshRecords answered, checked, in {took:?}");
    assert!(took < grain_serve::clip::WAIT, "{took:?}");
    // Checked before it answered: the very next read plays it.
    assert!(w.index.clip_cleared(&cid).unwrap());
    let path = clip_path(&w, &uri).await.expect("named at once");
    let (status, _, body) = w.served.fetch(&path, &[]).await;
    assert_eq!((status, body), (200, Some(clip)));
    let own = w.ok(&alice, &format!("{STORY}{uri}")).await;
    let video = &own["story"]["video"];
    assert!(
        video["file"].is_string() && video.get("processing").is_none(),
        "{own}"
    );
    // Each of its frames sent, in one request.
    let frames = grain_serve::clip::frames::frames(&fifteen_seconds())
        .await
        .unwrap();
    assert_eq!(scanned(&w, &cid).len(), frames.len());
    let asked = stand.asked.lock().unwrap().clone();
    assert!(
        asked.iter().any(|(_, h)| h.len() == frames.len()),
        "{asked:?}"
    );
    // Told of again, its clip checked already: answered without waiting
    // on a check. What matters is that it does not wait out the server's
    // own bound for one (`--clip-wait-ms`, `clip::WAIT`, 8 s): a busy
    // runner takes over 2 s for the PDS round trips alone, so a tighter
    // number only measures the runner. And the next read still names it.
    let again = told(&w, &alice, &uri).await;
    assert!(again < grain_serve::clip::WAIT, "{again:?}");
    assert!(clip_path(&w, &uri).await.is_some(), "named after again");
}

#[tokio::test]
async fn a_story_whose_check_is_slow_is_answered_for_at_the_bound_and_processing_to_its_author() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    stand.down(true);
    let alice = w.person().await;
    let bob = w.person().await;
    let (uri, cid) = write_clip_story(&w, &alice, h264(), 4000, 112).await;
    let took = told(&w, &alice, &uri).await;
    eprintln!("with Shield down, refreshRecords answered in {took:?}");
    let wait = grain_serve::clip::WAIT;
    assert!(
        took >= wait && took < wait + Duration::from_secs(3),
        "{took:?}"
    );
    assert!(!w.index.clip_cleared(&cid).unwrap());
    // To its author, processing: nothing to play yet.
    let path = format!("{STORY}{uri}");
    let own = w.ok(&alice, &path).await;
    let video = &own["story"]["video"];
    assert_eq!(video["processing"], true, "{own}");
    assert_eq!(video["duration"], 4000, "{own}");
    assert!(
        video.get("file").is_none() && video.get("playlist").is_none(),
        "{own}"
    );
    // To anyone else, no clip.
    let theirs = w.ok(&bob, &path).await;
    assert!(theirs["story"].get("video").is_none(), "{theirs}");
    let (_, anyone) = w.served.get(&path).await;
    assert!(anyone["story"].get("video").is_none(), "{anyone}");
    // Shield answering again: the next read plays it, to its author too.
    stand.down(false);
    eventually("served", async || clip_path(&w, &uri).await.is_some()).await;
    let own = w.ok(&alice, &path).await;
    let video = &own["story"]["video"];
    assert!(
        video["file"].is_string() && video.get("processing").is_none(),
        "{own}"
    );
}
