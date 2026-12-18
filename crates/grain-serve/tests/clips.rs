//! The copies of stories' clips grain-serve serves them from
//! ([`grain_serve::clip::copies`]), against a stand-in PDS of one account
//! that serves its blobs at a pace, as slowly as a space was seen to, and
//! counts what it is asked: a clip asked a range at a time, as iOS's
//! player asks it, or many ranges at once, is fetched once; one the keeper
//! gave Bunny is not fetched again, and its copy stays once Bunny plays
//! it; one its PDS redirects to its storage is fetched there; a story
//! taken down or deleted has its copy gone with it, and 404s; the copies
//! keep to their cap, the least lately asked for dropped, and to how long
//! they are kept; and a clip whose bytes are not its CID is refused, kept
//! nowhere. Every answer goes through `common`.

use crate::bunny::{self, CDN, FAST, SECRET, TOKEN_KEY};
use crate::common::{self, Served};
use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures::StreamExt;
use grain_serve::App;
use grain_serve::cdn::Cdn;
use grain_serve::clip::{Copies, copies};
use grain_serve::index::{Applied, Index};
use grain_serve::video::{Keeper, Library, MOST_BYTES};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The DID grain-serve's takedowns are by.
const SERVICE: &str = "did:web:grain.test";
const COVER: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";

/// How a stand-in PDS serves a blob: its first bytes after `wait`, then
/// `chunk` bytes each `every`.
#[derive(Clone, Copy)]
struct Pace {
    wait: Duration,
    chunk: usize,
    every: Duration,
}

/// At once.
const QUICK: Pace = Pace {
    wait: Duration::ZERO,
    chunk: 1 << 20,
    every: Duration::ZERO,
};

/// As a space was seen serving a clip: a third of a second before it
/// starts, then 6.4 MB a second.
const SLOW: Pace = Pace {
    wait: Duration::from_millis(300),
    chunk: 64 * 1024,
    every: Duration::from_millis(10),
};

/// The stand-in PDS's blobs, by CID, and how many times each was asked.
#[derive(Default)]
struct Blobs {
    held: Mutex<HashMap<String, Vec<u8>>>,
    asked: Mutex<HashMap<String, usize>>,
    all: AtomicUsize,
    /// Whether `getBlob` answers with a redirect to where it stores them,
    /// as Bluesky's PDSes answer some, to a presigned R2 URL.
    redirects: AtomicBool,
}

/// A PDS of one account, [`ALICE`], that is its PLC directory too.
struct Pds {
    did: String,
    url: String,
    blobs: Arc<Blobs>,
}

impl Pds {
    /// Holds `bytes` as the blob `cid`.
    fn hold(&self, cid: &str, bytes: Vec<u8>) {
        self.blobs.held.lock().unwrap().insert(cid.into(), bytes);
    }

    /// How many times it was asked for the blob `cid`.
    fn asked(&self, cid: &str) -> usize {
        let asked = self.blobs.asked.lock().unwrap();
        asked.get(cid).copied().unwrap_or(0)
    }

    /// How many times it was asked for any blob.
    fn asked_all(&self) -> usize {
        self.blobs.all.load(Ordering::SeqCst)
    }

    /// Answers `getBlob` from now on with a redirect to where it stores
    /// its blobs.
    fn redirecting(&self) {
        self.blobs.redirects.store(true, Ordering::SeqCst);
    }
}

/// The account the stand-in PDS holds.
const ALICE: &str = "did:plc:clipsclipsclipsclipsclip";

async fn pds(pace: Pace) -> Pds {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let doc = json!({
        "id": ALICE,
        "service": [{
            "id": "#atproto_pds",
            "type": "AtprotoPersonalDataServer",
            "serviceEndpoint": url,
        }],
    });
    let blobs = Arc::new(Blobs::default());
    let served = (blobs.clone(), pace);
    let router = axum::Router::new()
        .route(
            &format!("/{ALICE}"),
            get(move || {
                let doc = doc.clone();
                async move { Json(doc) }
            }),
        )
        .route("/xrpc/com.atproto.sync.getBlob", get(get_blob))
        .route("/blocks", get(stored))
        .with_state(served);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Pds {
        did: ALICE.into(),
        url,
        blobs,
    }
}

/// `com.atproto.sync.getBlob`, at its pace, or a redirect to [`stored`].
async fn get_blob(
    State(served): State<(Arc<Blobs>, Pace)>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if served.0.redirects.load(Ordering::SeqCst) {
        let cid = q.get("cid").cloned().unwrap_or_default();
        let to = [(header::LOCATION, format!("/blocks?cid={cid}"))];
        return (StatusCode::TEMPORARY_REDIRECT, to).into_response();
    }
    stored(State(served), Query(q)).await
}

/// The blob a query names, at its pace.
async fn stored(
    State((blobs, pace)): State<(Arc<Blobs>, Pace)>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let cid = q.get("cid").cloned().unwrap_or_default();
    let held = blobs.held.lock().unwrap().get(&cid).cloned();
    let Some(bytes) = held else {
        return (StatusCode::BAD_REQUEST, "BlobNotFound").into_response();
    };
    *blobs.asked.lock().unwrap().entry(cid).or_default() += 1;
    blobs.all.fetch_add(1, Ordering::SeqCst);
    tokio::time::sleep(pace.wait).await;
    let len = bytes.len();
    let chunks: Vec<Vec<u8>> = bytes.chunks(pace.chunk).map(<[u8]>::to_vec).collect();
    let body = futures::stream::iter(chunks).then(move |chunk| async move {
        tokio::time::sleep(pace.every).await;
        Ok::<_, std::io::Error>(chunk)
    });
    let headers = [
        (header::CONTENT_TYPE, "video/mp4".to_string()),
        (header::CONTENT_LENGTH, len.to_string()),
    ];
    (headers, Body::from_stream(body)).into_response()
}

/// A clip of `len` bytes, of its own by `seed`: an MP4's first box, and
/// then some.
fn mp4(len: usize, seed: u8) -> Vec<u8> {
    let mut bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    let more = (0..len - bytes.len()).map(|n| (n as u8).wrapping_mul(31).wrapping_add(seed));
    bytes.extend(more.collect::<Vec<u8>>());
    bytes
}

fn cid_of(bytes: &[u8]) -> String {
    atproto::Cid::of_raw(bytes).to_string()
}

/// grain-serve on an index of its own, serving its copies of clips from
/// `clips`, and a stand-in PDS of one account.
struct World {
    pds: Pds,
    index: Arc<Index>,
    app: Arc<App>,
    served: Served,
    _dir: tempfile::TempDir,
}

/// A world whose copies keep to `cap` bytes, each for `keep`, giving clips
/// to `library` if one is named.
async fn world(pace: Pace, cap: u64, keep: Duration, library: Option<Library>) -> World {
    let pds = pds(pace).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_string();
    let env = grain::env::Env::from_vars(|k| match k {
        "GRAIN_CONFIG_DIR" => Some(format!("{path}/config")),
        "GRAIN_CACHE_DIR" => Some(format!("{path}/cache")),
        "GRAIN_PLC_URL" => Some(pds.url.clone()),
        "GRAIN_HANDLE_RESOLVER" => Some("http://127.0.0.1:1".into()),
        "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
        _ => None,
    });
    let ctx = grain::env::Ctx::new(env);
    let index = Arc::new(Index::memory().unwrap());
    index.track(&pds.did).unwrap();
    index.set_handle(&pds.did, "alice.test").unwrap();
    let clips = dir.path().join("clips");
    let clips = Arc::new(Copies::new(clips, cap, MOST_BYTES, keep));
    let mut cdn = Cdn::default().with_spaces("https://grain.test", b"secret");
    if library.is_some() {
        cdn = cdn.with_videos(CDN, TOKEN_KEY);
    }
    let videos = library.map(Arc::new);
    let app = || App {
        index: Some(index.clone()),
        did: Some(SERVICE.into()),
        cdn: cdn.clone(),
        videos: videos.clone(),
        clips: clips.clone(),
        ..App::bare(ctx.clone())
    };
    let served = common::served_app(app()).await;
    let app = Arc::new(app());
    copies::start(app.clone());
    World {
        pds,
        index,
        app,
        served,
        _dir: dir,
    }
}

impl World {
    /// Puts the story `rkey`, with the clip `bytes`, held by the PDS, in
    /// the index: its URI and the clip's CID.
    fn post(&self, rkey: &str, bytes: Vec<u8>) -> (String, String) {
        let cid = cid_of(&bytes);
        let size = bytes.len();
        self.pds.hold(&cid, bytes);
        let uri = self.story(rkey, &cid, size);
        (uri, cid)
    }

    /// Puts the story `rkey`, its record naming the clip `cid` of `size`
    /// bytes, in the index, as backfill would, the clip's checks passed:
    /// its URI.
    fn story(&self, rkey: &str, cid: &str, size: usize) -> String {
        let blob = |cid: &str, mime: &str, size: usize| json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": size});
        let record = json!({
            "$type": "social.grain.story",
            "media": blob(COVER, "image/jpeg", 1000),
            "aspectRatio": {"width": 9, "height": 16},
            "createdAt": grain::keys::now_iso(),
            "video": {"file": blob(cid, "video/mp4", size), "duration": 9000},
        });
        let uri = format!("at://{}/social.grain.story/{rkey}", self.pds.did);
        let at = atproto::Cid::of_cbor(record.to_string().as_bytes()).to_string();
        bunny::checked(&self.index, &record);
        self.index.put(&uri, &at, &record).unwrap();
        uri
    }

    /// The path of the clip `cid` of the story `rkey`, signed.
    fn url(&self, rkey: &str, cid: &str) -> String {
        let url = self.app.cdn.clip_url("public", &self.pds.did, rkey, cid);
        let url = url.unwrap();
        url[url.find(grain_serve::clip::PREFIX).unwrap()..].to_string()
    }

    /// The clip at `path`, with `range` if any: its status and bytes.
    async fn ask(&self, path: &str, range: Option<&str>) -> (u16, Option<Vec<u8>>) {
        let headers: Vec<(&str, &str)> = range.map(|r| ("range", r)).into_iter().collect();
        let (status, _, body) = self.served.fetch(path, &headers).await;
        (status, body)
    }

    /// The files of the copies on disk.
    fn files(&self) -> usize {
        let dir = self.app.clips.dir();
        std::fs::read_dir(dir).map_or(0, |files| files.count())
    }

    /// Until the copies are `n`, on disk and kept, for at most fifteen
    /// seconds.
    async fn until_copies(&self, what: &str, n: usize) {
        for _ in 0..600 {
            if self.files() == n && self.app.clips.clips().len() == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!(
            "{what}: {} copies, {} files",
            self.app.clips.clips().len(),
            self.files()
        );
    }
}

/// The ranges iOS's player asks of a clip `total` bytes long, one after
/// another: its first two bytes, all of it from the start, and then in
/// turn 33 parts of it.
fn as_ios_asks(total: usize) -> Vec<(String, usize, usize)> {
    let mut ranges = vec![
        ("bytes=0-1".to_string(), 0, 1),
        ("bytes=0-".to_string(), 0, total - 1),
    ];
    let part = total.div_ceil(33);
    for from in (0..total).step_by(part) {
        let to = (from + part).min(total) - 1;
        ranges.push((format!("bytes={from}-{to}"), from, to));
    }
    ranges
}

#[tokio::test]
async fn a_clip_asked_a_range_at_a_time_is_fetched_once() {
    let w = world(SLOW, copies::CAP, copies::KEEP, None).await;
    let bytes = mp4(4_000_000, 1);
    let (_, cid) = w.post("s1", bytes.clone());
    let path = w.url("s1", &cid);
    let ranges = as_ios_asks(bytes.len());
    assert_eq!(ranges.len(), 35);
    let started = Instant::now();
    let mut first = Duration::ZERO;
    for (range, from, to) in &ranges {
        let (status, body) = w.ask(&path, Some(range)).await;
        assert_eq!(status, 206, "{range}");
        assert_eq!(body.unwrap(), &bytes[*from..=*to], "{range}");
        if first.is_zero() {
            first = started.elapsed();
        }
    }
    let all = started.elapsed();
    eprintln!(
        "35 ranges of a 4 MB clip from a slow PDS: {all:?} in all, the first {first:?}, the other 34 {:?}",
        all - first
    );
    // One fetch, its copy on disk.
    assert_eq!(w.pds.asked(&cid), 1);
    assert_eq!(w.files(), 1);
    assert_eq!(w.app.clips.used(), bytes.len() as u64);

    // Many at once, of a clip not yet copied: one fetch for all of them.
    let other = mp4(1_000_000, 2);
    let (_, cid) = w.post("s2", other.clone());
    let path = w.url("s2", &cid);
    let asked = (0..8).map(|n| {
        let range = format!("bytes={}-{}", n * 1000, n * 1000 + 999);
        let path = path.clone();
        let w = &w;
        async move { w.ask(&path, Some(&range)).await }
    });
    let answers = futures::future::join_all(asked).await;
    for (n, (status, body)) in answers.into_iter().enumerate() {
        assert_eq!(status, 206);
        assert_eq!(body.unwrap(), &other[n * 1000..n * 1000 + 1000]);
    }
    assert_eq!(w.pds.asked(&cid), 1);
}

#[tokio::test]
async fn a_clip_no_check_passed_is_not_served() {
    let w = world(QUICK, copies::CAP, copies::KEEP, None).await;
    let (_, cid) = w.post("s1", mp4(10_000, 3));
    let path = w.url("s1", &cid);
    // Held by a check: 404, and not fetched.
    let check = grain_serve::csam::CHECK;
    let now = grain::keys::now_iso();
    assert!(w.index.clip_held(&cid, check, &now).unwrap());
    assert_eq!(w.ask(&path, None).await.0, 404);
    assert_eq!(w.pds.asked(&cid), 0);
    // Passed again: served.
    w.index.clip_passed(&cid, check, &now).unwrap();
    assert_eq!(w.ask(&path, None).await.0, 200);
}

#[tokio::test]
async fn the_keeper_s_fetch_is_the_copy_once_bunny_plays_it_too() {
    let stand = bunny::stand().await;
    let w = world(QUICK, copies::CAP, copies::KEEP, Some(stand.library())).await;
    let keeper = Keeper {
        app: w.app.clone(),
        timing: FAST,
    };
    assert!(keeper.start());
    let bytes = mp4(200_000, 3);
    let (uri, cid) = w.post("s1", bytes.clone());
    w.index.kept(&uri, Applied::Created);
    stand.until("made", |b| b.made().len() == 1).await;
    let (guid, _) = stand.made()[0].clone();
    stand
        .until("uploaded", |b| b.uploaded(&guid).is_some())
        .await;
    assert_eq!(stand.uploaded(&guid).unwrap(), bytes);
    // Served from the copy the keeper made: nothing more is fetched.
    let path = w.url("s1", &cid);
    for range in ["bytes=0-1", "bytes=0-", "bytes=-100"] {
        assert_eq!(w.ask(&path, Some(range)).await.0, 206, "{range}");
    }
    assert_eq!(w.ask(&path, None).await, (200, Some(bytes)));
    assert_eq!(w.pds.asked(&cid), 1);
    assert_eq!(w.files(), 1);

    // Bunny says it plays: the story names Bunny's, but a player given the
    // clip's URL before goes on asking it, so the copy stays. Another
    // story deleted, the sweep that drops its copy keeps this one.
    let (other, other_cid) = w.post("s2", mp4(100_000, 6));
    let other_path = w.url("s2", &other_cid);
    assert_eq!(w.ask(&other_path, Some("bytes=0-1")).await.0, 206);
    w.until_copies("both copied", 2).await;
    let body = bunny::said(&guid, 4, "2026-12-12T10:00:00.0000000Z");
    assert_eq!(bunny::call(&w.served, &body, SECRET).await, 200);
    w.index.delete(&other).unwrap();
    w.until_copies("the deleted one's dropped", 1).await;
    assert_eq!(w.app.clips.clips()[0].rkey, "s1");
    assert_eq!(w.ask(&path, Some("bytes=0-1")).await.0, 206);
    assert_eq!(w.pds.asked(&cid), 1);
}

#[tokio::test]
async fn a_clip_its_pds_redirects_to_its_storage_is_fetched_there() {
    let w = world(QUICK, copies::CAP, copies::KEEP, None).await;
    w.pds.redirecting();
    let bytes = mp4(100_000, 7);
    let (_, cid) = w.post("s1", bytes.clone());
    let path = w.url("s1", &cid);
    assert_eq!(w.ask(&path, None).await, (200, Some(bytes)));
    assert_eq!(w.pds.asked(&cid), 1);
}

#[tokio::test]
async fn a_story_taken_down_or_deleted_has_its_copy_gone() {
    let w = world(QUICK, copies::CAP, copies::KEEP, None).await;
    let (taken, cid) = w.post("s1", mp4(100_000, 4));
    let path = w.url("s1", &cid);
    assert_eq!(w.ask(&path, Some("bytes=0-1")).await.0, 206);
    let (deleted, other) = w.post("s2", mp4(100_000, 5));
    let other_path = w.url("s2", &other);
    assert_eq!(w.ask(&other_path, Some("bytes=0-1")).await.0, 206);
    w.until_copies("both copied", 2).await;

    // Taken down by an admin, as moderation does it: its copy goes with
    // it, and it is not served.
    let now = grain::keys::now_iso();
    w.index
        .take_down_record(SERVICE, &taken, true, &now, "did:plc:admin")
        .unwrap();
    w.index.uncache(&taken).unwrap();
    w.until_copies("taken down", 1).await;
    assert_eq!(w.app.clips.clips()[0].rkey, "s2");
    assert_eq!(w.ask(&path, Some("bytes=0-1")).await.0, 404);
    assert_eq!(w.files(), 1);

    // Deleted: its copy goes too.
    w.index.delete(&deleted).unwrap();
    w.until_copies("deleted", 0).await;
    assert_eq!(w.ask(&other_path, None).await.0, 404);
    assert_eq!(w.files(), 0);
    // Neither was fetched again.
    assert_eq!(w.pds.asked_all(), 2);
}

#[tokio::test]
async fn the_copies_keep_to_their_cap_and_their_time() {
    // Room for two of three clips.
    let size = 100_000;
    let w = world(QUICK, 5 * size as u64 / 2, copies::KEEP, None).await;
    let clips: Vec<(String, String)> = (1..=3u8)
        .map(|n| {
            let rkey = format!("s{n}");
            let (_, cid) = w.post(&rkey, mp4(size, n));
            (w.url(&rkey, &cid), cid)
        })
        .collect();
    let ask = async |n: usize| {
        let (status, _) = w.ask(&clips[n].0, Some("bytes=0-1")).await;
        assert_eq!(status, 206, "s{}", n + 1);
    };
    // The first, the second, the first again: then the third drops the
    // second, the least lately asked for.
    ask(0).await;
    ask(1).await;
    ask(0).await;
    ask(2).await;
    assert_eq!(w.files(), 2);
    assert_eq!(w.app.clips.used(), 2 * size as u64);
    let asked = |n: usize| w.pds.asked(&clips[n].1);
    assert_eq!((asked(0), asked(1), asked(2)), (1, 1, 1));
    ask(0).await;
    ask(2).await;
    assert_eq!((asked(0), asked(1), asked(2)), (1, 1, 1));
    // The second, dropped, is fetched again, dropping the first.
    ask(1).await;
    assert_eq!((asked(0), asked(1), asked(2)), (1, 2, 1));
    ask(2).await;
    ask(0).await;
    assert_eq!((asked(0), asked(1), asked(2)), (2, 2, 1));
    assert_eq!(w.files(), 2);
    // A copy whose file went from under it is made again.
    for file in std::fs::read_dir(w.app.clips.dir()).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    ask(2).await;
    assert_eq!((asked(0), asked(1), asked(2)), (2, 2, 2));
    assert_eq!(w.files(), 1);

    // Kept for no time at all: each ask fetches it again.
    let w = world(QUICK, copies::CAP, Duration::ZERO, None).await;
    let (_, cid) = w.post("s1", mp4(size, 9));
    let path = w.url("s1", &cid);
    for _ in 0..3 {
        assert_eq!(w.ask(&path, Some("bytes=0-1")).await.0, 206);
    }
    assert_eq!(w.pds.asked(&cid), 3);
}

#[tokio::test]
async fn a_clip_whose_bytes_are_not_its_cid_is_refused() {
    let w = world(QUICK, copies::CAP, copies::KEEP, None).await;
    // The PDS answers other bytes, as long, for the clip's CID.
    let bytes = mp4(100_000, 6);
    let cid = cid_of(&bytes);
    w.pds.hold(&cid, mp4(100_000, 7));
    w.story("s1", &cid, bytes.len());
    let path = w.url("s1", &cid);
    for range in [None, Some("bytes=0-1")] {
        assert_eq!(w.ask(&path, range).await.0, 404, "{range:?}");
    }
    assert_eq!(w.pds.asked(&cid), 2);
    assert_eq!(w.files(), 0);
    assert!(w.app.clips.clips().is_empty());
}
