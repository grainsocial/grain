//! Stories' clips, given to Bunny Stream and played from it
//! ([`grain_serve::video`]): a stand-in Bunny ([`bunny`]) given a live
//! story's clip, byte for byte, as its author's PDS, the reference PDS,
//! serves it; its webhook, signed or not, said again or out of order, and
//! answered 503 when the keeper cannot be told; a story's view naming the
//! clip, signed, once Bunny says it plays, and grain-serve's own stream of
//! it before ([`grain_serve::clip`]), whole or a range, to whoever holds
//! its signed URL while the story shows; what goes or is taken down
//! deleted there, tried again until Bunny deletes it; and, with no
//! library set, nothing given. A private account's story's clip, read
//! from its space, is in `private/stories.rs`. Every answer goes through
//! `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::bunny::{self, CDN, FAST, SECRET, Stand, TOKEN_KEY};
use crate::common::{self, Served};
use crate::spaces::chat::{Person, World, q, with_videos, world};
use grain::env::{Ctx, Env};
use grain_serve::cdn::Cdn;
use grain_serve::index::Index;
use grain_serve::private::Kind;
use grain_serve::video::{Keeper, MOST_BYTES};
use grain_serve::{App, Settings};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const STORY: &str = "/xrpc/social.grain.story.getStory";
const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";
const COVER: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
const CLIP: &str = "bafkreidwslb22nkaxoadyaqlhlxgntmiq4jdenhkbrxhcq6avxlt75br5u";
const OTHER_CLIP: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
const OVERLAY: &str = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";
const GUID: &str = "7d1c3f2a-0000-4000-8000-00000000beef";

/// A clip: an MP4's first box, and then some.
fn mp4() -> Vec<u8> {
    let mut bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    bytes.extend((0..4096u32).map(|n| n as u8));
    bytes
}

/// A tiny PNG: one red pixel.
fn png() -> Vec<u8> {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

fn blob(cid: &str, mime: &str, size: u64) -> Value {
    json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": size})
}

/// `secs` ago.
fn ago(secs: u64) -> String {
    grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
}

/// A story of `cover`, made `secs` ago, with the clip `video`.
fn story(cover: Value, video: Option<Value>, secs: u64) -> Value {
    let mut record = json!({
        "$type": "social.grain.story",
        "media": cover,
        "aspectRatio": {"width": 9, "height": 16},
        "createdAt": ago(secs),
    });
    if let Some(video) = video {
        record["video"] = video;
    }
    record
}

/// A clip as its record has it: `file`, its overlay, `ms` long, silent.
fn clip(file: &str, size: u64, ms: i64) -> Value {
    json!({
        "file": blob(file, "video/mp4", size),
        "overlay": blob(OVERLAY, "image/png", 100),
        "duration": ms,
        "muted": true,
    })
}

/// An index of its own, served with the stand-in's library, its keeper
/// giving clips to the stand-in.
struct Memory {
    index: Arc<Index>,
    served: Served,
    bunny: Stand,
}

fn ctx() -> Ctx {
    Ctx::new(Env::from_vars(|_| None))
}

async fn memory() -> Memory {
    let bunny = bunny::stand().await;
    let index = Arc::new(Index::memory().unwrap());
    for did in [ALICE, BOB] {
        index.track(did).unwrap();
        index
            .set_handle(did, &format!("{}.test", &did[8..]))
            .unwrap();
    }
    let library = Arc::new(bunny.library());
    let app = || App {
        index: Some(index.clone()),
        cdn: Cdn::default().with_videos(CDN, TOKEN_KEY),
        videos: Some(library.clone()),
        ..App::bare(ctx())
    };
    let served = common::served_app(app()).await;
    let keeper = Keeper {
        app: Arc::new(app()),
        timing: FAST,
    };
    assert!(keeper.start());
    Memory {
        index,
        served,
        bunny,
    }
}

/// Puts `record` at `uri`, as a live path does when `live`: told to the
/// keeper. Its clip, if it has one, the checks passed.
fn put(index: &Index, uri: &str, record: &Value, live: bool) {
    crate::bunny::checked(index, record);
    let cid = atproto::Cid::of_cbor(record.to_string().as_bytes()).to_string();
    let applied = index.put(uri, &cid, record).unwrap();
    if live {
        index.kept(uri, applied);
    }
}

/// The story at `uri` as anyone reads it.
async fn read(served: &Served, uri: &str) -> Value {
    let (status, out) = served.get(&format!("{STORY}?story={}", q(uri))).await;
    assert_eq!(status, 200, "{out}");
    out["story"].clone()
}

/// The status the index keeps of `guid`, and whether it plays.
fn status(index: &Index, guid: &str) -> (Option<i64>, bool) {
    let sql = "SELECT status, playable FROM story_video WHERE guid = ?1";
    index
        .read(|db| db.query_row(sql, [guid], |r| Ok((r.get(0)?, r.get(1)?))))
        .unwrap()
}

/// The videos the index keeps to delete at Bunny, by GUID, each with how
/// many times deleting it failed.
fn pending(index: &Index) -> Vec<(String, u32)> {
    let sql = "SELECT guid, tries FROM video_delete ORDER BY guid";
    index
        .read(|db| {
            let mut stmt = db.prepare(sql)?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap()
}

/// Waits until `f` holds of what `index` keeps to delete at Bunny, for at
/// most fifteen seconds.
async fn until_pending(index: &Index, what: &str, f: impl Fn(&[(String, u32)]) -> bool) {
    for _ in 0..600 {
        if f(&pending(index)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{what}: never held: kept to delete {:?}", pending(index));
}

#[tokio::test]
async fn with_no_library_nothing_is_given_and_nothing_plays() {
    // Unset, as prod is before Bunny is provisioned: no library.
    let args = ["grain-serve".to_string()];
    let settings = Settings::parse(&args, |_| None).unwrap();
    assert_eq!(settings.videos, None);
    let app = settings.app(ctx()).unwrap();
    assert!(app.videos.is_none());
    assert_eq!(app.cdn.video_urls(GUID, None), None);
    // Half set, refused.
    let half = Settings::parse(&args, |name| {
        (name == "BUNNY_STREAM_KEY").then(|| "key".to_string())
    });
    assert!(half.unwrap_err().contains("BUNNY_STREAM_LIBRARY"));

    let bunny = bunny::stand().await;
    let index = Arc::new(Index::memory().unwrap());
    index.track(ALICE).unwrap();
    let app = || App {
        index: Some(index.clone()),
        ..App::bare(ctx())
    };
    let keeper = Keeper {
        app: Arc::new(app()),
        timing: FAST,
    };
    assert!(!keeper.start(), "no library, no keeper");
    let served = common::served_app(app()).await;
    let uri = format!("at://{ALICE}/social.grain.story/s1");
    let record = story(
        blob(COVER, "image/jpeg", 1000),
        Some(clip(CLIP, 5000, 12000)),
        60,
    );
    put(&index, &uri, &record, true);
    // Even held and said to play, it is not named: no CDN to play it from.
    index.hold_video(&uri, ALICE, CLIP, GUID).unwrap();
    let body = bunny::said(GUID, 4, "2026-12-12T10:00:00.0000000Z");
    assert_eq!(bunny::call(&served, &body, SECRET).await, 404);
    index.video_said(GUID, 4, "2026-12-12T10:00:00Z").unwrap();
    let view = read(&served, &uri).await;
    assert!(view.get("video").is_none(), "{view}");
    assert!(view["thumb"].as_str().unwrap().contains(COVER), "{view}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(bunny.made(), []);
    assert_eq!(bunny.deleted(), Vec::<String>::new());

    // All five set: the server's views sign clips on the library's CDN.
    let env = |name: &str| match name {
        "BUNNY_STREAM_CDN" => Some(CDN.to_string()),
        name if name.starts_with("BUNNY_STREAM_") => Some(format!("{name}-value")),
        _ => None,
    };
    let set = Settings::parse(&args, env).unwrap();
    let app = set.app(ctx()).unwrap();
    assert_eq!(app.videos.as_deref(), set.videos.as_ref());
    let (playlist, _) = app.cdn.video_urls(GUID, None).unwrap();
    assert!(
        playlist.starts_with(&format!("{CDN}/bcdn_token=HS256-")),
        "{playlist}"
    );
}

#[tokio::test]
async fn a_clip_plays_once_bunny_says_and_is_named_signed() {
    let m = memory().await;
    let uri = format!("at://{ALICE}/social.grain.story/s1");
    let record = story(
        blob(COVER, "image/jpeg", 1000),
        Some(clip(CLIP, 5000, 12000)),
        60,
    );
    put(&m.index, &uri, &record, false);
    m.index.hold_video(&uri, ALICE, CLIP, GUID).unwrap();
    // Not yet playing: its cover alone.
    let view = read(&m.served, &uri).await;
    assert!(view.get("video").is_none(), "{view}");

    // Signed otherwise, or not at all: refused, and nothing kept.
    let at = "2026-12-12T10:00:01.1234567Z";
    let body = bunny::said(GUID, 4, at);
    assert_eq!(bunny::call(&m.served, &body, "not-the-key").await, 401);
    let (answered, _) = m
        .served
        .post_bytes(grain_serve::video::WEBHOOK, &[], body.clone())
        .await;
    assert_eq!(answered, 401);
    assert_eq!(status(&m.index, GUID), (None, false));
    // Of another library, or a video it holds not: answered, nothing kept.
    let elsewhere = String::from_utf8(body.clone())
        .unwrap()
        .replace("4242", "999");
    let elsewhere = elsewhere.into_bytes();
    assert_eq!(bunny::call(&m.served, &elsewhere, SECRET).await, 200);
    let unknown = bunny::said("00000000-0000-4000-8000-0000000000ff", 4, at);
    assert_eq!(bunny::call(&m.served, &unknown, SECRET).await, 200);
    assert_eq!(status(&m.index, GUID), (None, false));
    assert_eq!(bunny::call(&m.served, b"not json", SECRET).await, 400);

    // A resolution finished, signed: it plays.
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 200);
    assert_eq!(status(&m.index, GUID), (Some(4), true));
    let view = read(&m.served, &uri).await;
    let video = &view["video"];
    let signer = Cdn::default().with_videos(CDN, TOKEN_KEY);
    let (playlist, _) = signer.video_urls(GUID, None).unwrap();
    assert_eq!(video["playlist"], playlist, "{view}");
    let playlist = video["playlist"].as_str().unwrap();
    assert!(
        playlist.starts_with(&format!("{CDN}/bcdn_token=HS256-")),
        "{playlist}"
    );
    assert!(
        playlist.contains(&format!("&token_path=%2F{GUID}%2F&expires=")),
        "{playlist}"
    );
    assert!(
        playlist.ends_with(&format!("/{GUID}/playlist.m3u8")),
        "{playlist}"
    );
    assert_eq!(
        (video["duration"].as_i64(), video["muted"].as_bool()),
        (Some(12000), Some(true))
    );
    let overlay = video["overlay"].as_str().unwrap();
    assert!(
        overlay.contains(OVERLAY) && overlay.ends_with("@png"),
        "{overlay}"
    );
    assert!(
        video.get("file").is_none(),
        "no MP4 until finished: {video}"
    );
    // Its cover is still its picture.
    assert!(view["thumb"].as_str().unwrap().contains(COVER), "{view}");

    // Said again, or something older after it: nothing changes.
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 200);
    let older = bunny::said(GUID, 2, "2026-12-12T10:00:00.0000000Z");
    assert_eq!(bunny::call(&m.served, &older, SECRET).await, 200);
    assert_eq!(status(&m.index, GUID), (Some(4), true));

    // Finished: what Bunny made is read, and its MP4 named.
    let finished = bunny::said(GUID, 3, "2026-12-12T10:00:09.0000000Z");
    assert_eq!(bunny::call(&m.served, &finished, SECRET).await, 200);
    assert_eq!(status(&m.index, GUID), (Some(3), true));
    let (_, mp4) = signer.video_urls(GUID, Some("play_720p.mp4")).unwrap();
    for _ in 0..200 {
        if read(&m.served, &uri).await["video"]["file"] == json!(mp4) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(read(&m.served, &uri).await["video"]["file"], json!(mp4));
    // Failed after: kept, and it plays as it did.
    let failed = bunny::said(GUID, 5, "2026-12-12T10:00:10.0000000Z");
    assert_eq!(bunny::call(&m.served, &failed, SECRET).await, 200);
    assert_eq!(status(&m.index, GUID), (Some(5), true));

    // A story whose clip is no longer the one Bunny plays names none, as
    // one with no duration said by it or by Bunny.
    let other = story(
        blob(COVER, "image/jpeg", 1000),
        Some(clip(OTHER_CLIP, 5000, 12000)),
        60,
    );
    put(&m.index, &uri, &other, false);
    assert!(read(&m.served, &uri).await.get("video").is_none());

    // Its library named as a string, as Bunny's older calls may: kept; as
    // nothing, it is no call of this library's.
    let said = |library: Value, status: i64, at: &str| {
        let mut body: Value = serde_json::from_slice(&bunny::said(GUID, status, at)).unwrap();
        body["VideoLibraryId"] = library;
        body.to_string().into_bytes()
    };
    let late = "2026-12-12T10:00:11.0000000Z";
    assert_eq!(
        bunny::call(&m.served, &said(json!("4242"), 4, late), SECRET).await,
        200
    );
    assert_eq!(status(&m.index, GUID), (Some(4), true));
    let later = "2026-12-12T10:00:12.0000000Z";
    assert_eq!(
        bunny::call(&m.served, &said(Value::Null, 5, later), SECRET).await,
        200
    );
    assert_eq!(status(&m.index, GUID), (Some(4), true));

    // An index that fails to keep what Bunny says answers 500, which
    // Bunny calls again.
    m.index
        .writing(|db| db.execute_batch("DROP TABLE story_video"))
        .unwrap();
    let body = bunny::said(GUID, 3, "2026-12-12T10:00:13.0000000Z");
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 500);
}

#[tokio::test]
async fn what_bunny_made_is_named_as_it_says() {
    let m = memory().await;
    let cover = || blob(COVER, "image/jpeg", 1000);
    // A clip whose record says not how long it is.
    let mut unmeasured = clip(CLIP, 5000, 1);
    unmeasured.as_object_mut().unwrap().remove("duration");
    let no_mp4 = "7d1c3f2a-0000-4000-8000-00000000beee";
    let first = format!("at://{ALICE}/social.grain.story/first");
    put(
        &m.index,
        &first,
        &story(cover(), Some(unmeasured), 60),
        false,
    );
    m.index.hold_video(&first, ALICE, CLIP, no_mp4).unwrap();
    // Playing, but with no length said by it or yet by Bunny: none named.
    let body = bunny::said(no_mp4, 4, "2026-12-12T10:00:00.0000000Z");
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 200);
    assert!(read(&m.served, &first).await.get("video").is_none());
    // Finished: Bunny's twelve seconds, and no MP4, as it made none.
    let body = bunny::said(no_mp4, 3, "2026-12-12T10:00:05.0000000Z");
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 200);
    for _ in 0..200 {
        if read(&m.served, &first).await["video"]["duration"] == 12000 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let video = read(&m.served, &first).await["video"].clone();
    assert_eq!(video["duration"], 12000, "{video}");
    assert!(video.get("file").is_none(), "{video}");
    assert!(
        video["playlist"]
            .as_str()
            .unwrap()
            .ends_with("beee/playlist.m3u8")
    );

    // Finished, of a video Bunny then knows nothing of: it plays from its
    // playlist, as its record says, with no MP4.
    let unknown = "7d1c3f2a-0000-4000-8000-000000000404";
    let second = format!("at://{ALICE}/social.grain.story/second");
    put(
        &m.index,
        &second,
        &story(cover(), Some(clip(CLIP, 5000, 7000)), 60),
        false,
    );
    m.index.hold_video(&second, ALICE, CLIP, unknown).unwrap();
    let body = bunny::said(unknown, 3, "2026-12-12T10:00:05.0000000Z");
    assert_eq!(bunny::call(&m.served, &body, SECRET).await, 200);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let video = read(&m.served, &second).await["video"].clone();
    assert_eq!(video["duration"], 7000, "{video}");
    assert!(video.get("file").is_none(), "{video}");
}

#[tokio::test]
async fn one_keeper_an_index_and_puts_never_wait_on_it() {
    let m = memory().await;
    // A second keeper of the same index is refused.
    let again = Keeper {
        app: Arc::new(App {
            index: Some(m.index.clone()),
            videos: Some(Arc::new(m.bunny.library())),
            ..App::bare(ctx())
        }),
        timing: FAST,
    };
    assert!(!again.start());
    // What the keeper is told of is only a story, public or in a private
    // account's own space.
    let space = |kind: &str| format!("at:space/{ALICE}/{kind}/self/{ALICE}/social.grain.story/s");
    for uri in [
        space("social.grain.chat.convo"),
        "at:space/nothing".to_string(),
        format!("at://{ALICE}/social.grain.gallery/g"),
        space("social.grain.actor.private"),
    ] {
        assert_eq!(m.index.found_story(&uri).unwrap(), None, "{uri}");
    }

    // A keeper behind drops what it is told; one gone, too; and the puts
    // go on as fast.
    let index = Index::memory().unwrap();
    let (to, mut from) = tokio::sync::mpsc::channel(1);
    assert!(index.video_to(to));
    let record = story(
        blob(COVER, "image/jpeg", 1000),
        Some(clip(CLIP, 5000, 9000)),
        60,
    );
    let uri = |rkey: &str| format!("at://{ALICE}/social.grain.story/{rkey}");
    put(&index, &uri("one"), &record, true);
    put(&index, &uri("two"), &record, true);
    use grain_serve::index::video::Change;
    assert_eq!(from.try_recv().ok(), Some(Change::Upload(uri("one"))));
    assert!(from.try_recv().is_err(), "dropped");
    drop(from);
    put(&index, &uri("three"), &record, true);
    assert!(
        index
            .get::<grain_serve::index::records::Story>(&uri("three"))
            .unwrap()
            .is_some()
    );

    // A Bunny out of reach holds up no deletion, and loses none: the story
    // is gone from the index at once, its video kept to delete, and tried
    // again, as long as Bunny cannot be reached.
    let index = Arc::new(Index::memory().unwrap());
    let library = grain_serve::video::Library {
        api: "http://127.0.0.1:1".into(),
        ..m.bunny.library()
    };
    let keeper = Keeper {
        app: Arc::new(App {
            index: Some(index.clone()),
            videos: Some(Arc::new(library)),
            ..App::bare(ctx())
        }),
        timing: FAST,
    };
    assert!(keeper.start());
    for rkey in ["a", "b"] {
        index
            .hold_video(&uri(rkey), ALICE, CLIP, &format!("{GUID}{rkey}"))
            .unwrap();
        let started = std::time::Instant::now();
        index.delete(&uri(rkey)).unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(index.held_video(&uri(rkey)).unwrap(), None);
    }
    let (a, b) = (format!("{GUID}a"), format!("{GUID}b"));
    until_pending(&index, "tried, kept", |kept| {
        kept.len() == 2 && kept[0].0 == a && kept[1].0 == b && kept.iter().all(|(_, t)| *t >= 1)
    })
    .await;
}

#[tokio::test]
async fn a_finish_the_keeper_cannot_be_told_of_is_answered_503() {
    // A keeper with room for one change, which it never takes.
    let index = Arc::new(Index::memory().unwrap());
    let (to, mut from) = tokio::sync::mpsc::channel(1);
    assert!(index.video_to(to));
    let uri = format!("at://{ALICE}/social.grain.story/s1");
    index.hold_video(&uri, ALICE, CLIP, GUID).unwrap();
    let library = bunny::stand().await.library();
    let served = common::served_app(App {
        index: Some(index.clone()),
        videos: Some(Arc::new(library)),
        ..App::bare(ctx())
    })
    .await;
    use grain_serve::index::video::Change;
    let finished = |at: &str| bunny::said(GUID, 3, at);
    // Told: 200.
    let first = finished("2026-12-12T10:00:01.0000000Z");
    assert_eq!(bunny::call(&served, &first, SECRET).await, 200);
    // Finished again while the keeper is behind: 503, for Bunny to call
    // again, what it said kept all the same.
    let again = finished("2026-12-12T10:00:02.0000000Z");
    assert_eq!(bunny::call(&served, &again, SECRET).await, 503);
    assert_eq!(status(&index, GUID), (Some(3), true));
    // The keeper takes the first; Bunny calls again: told, 200.
    assert_eq!(from.try_recv().ok(), Some(Change::Finished(GUID.into())));
    assert_eq!(bunny::call(&served, &again, SECRET).await, 200);
    assert_eq!(from.try_recv().ok(), Some(Change::Finished(GUID.into())));
    // A keeper stopped is told nothing: 503.
    drop(from);
    assert_eq!(bunny::call(&served, &again, SECRET).await, 503);
    // What needs no keeper is answered as ever.
    let playing = bunny::said(GUID, 4, "2026-12-12T10:00:03.0000000Z");
    assert_eq!(bunny::call(&served, &playing, SECRET).await, 200);
}

#[tokio::test]
async fn a_video_bunny_failed_to_delete_is_deleted_again() {
    let m = memory().await;
    let uri = |rkey: &str| format!("at://{ALICE}/social.grain.story/{rkey}");
    // Bunny failing: the story goes at once, its video kept to delete and
    // tried again, later each time.
    m.bunny.fail_deletes(usize::MAX);
    m.index.hold_video(&uri("a"), ALICE, CLIP, GUID).unwrap();
    m.index.delete(&uri("a")).unwrap();
    assert_eq!(m.index.held_video(&uri("a")).unwrap(), None);
    until_pending(&m.index, "failed twice", |kept| {
        kept.len() == 1 && kept[0].0 == GUID && kept[0].1 >= 2
    })
    .await;
    // Bunny well again: deleted, and no longer kept.
    m.bunny.fail_deletes(0);
    m.bunny
        .until("deleted", |b| b.deleted() == [GUID.to_string()])
        .await;
    until_pending(&m.index, "forgotten", <[_]>::is_empty).await;

    // One Bunny has none of: done.
    let unknown = format!("00000000-0000-4000-8000-00000000{}", bunny::UNKNOWN);
    m.index
        .hold_video(&uri("b"), ALICE, CLIP, &unknown)
        .unwrap();
    m.index.uncache(&uri("b")).unwrap();
    until_pending(&m.index, "none at Bunny", <[_]>::is_empty).await;
    assert_eq!(m.bunny.asked_to_delete(&unknown), 1);
    assert_eq!(m.bunny.deleted(), [GUID.to_string()]);

    // The index failing to say what to delete: the keeper goes on, told
    // of a story, and deletes once it can again.
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        m.index.writing(|db| db.execute_batch(&sql)).unwrap();
    };
    rename("video_delete", "video_delete_away");
    let cover = blob(COVER, "image/jpeg", 1000);
    put(&m.index, &uri("c"), &story(cover, None, 60), true);
    tokio::time::sleep(Duration::from_millis(100)).await;
    rename("video_delete_away", "video_delete");
    let after = format!("{GUID}d");
    m.index.hold_video(&uri("d"), ALICE, CLIP, &after).unwrap();
    m.index.delete(&uri("d")).unwrap();
    m.bunny
        .until("deleted after", |b| b.deleted().contains(&after))
        .await;
}

#[tokio::test]
async fn a_story_whose_media_is_a_video_shows_a_still() {
    let m = memory().await;
    let uri = format!("at://{ALICE}/social.grain.story/s1");
    let record = story(blob(CLIP, "video/mp4", 1000), None, 60);
    put(&m.index, &uri, &record, true);
    let view = read(&m.served, &uri).await;
    let still = grain_serve::read::views::VIDEO_STILL;
    assert_eq!(
        (view["thumb"].as_str(), view["fullsize"].as_str()),
        (Some(still), Some(still))
    );
    assert!(view.get("video").is_none(), "{view}");
    // Nothing for imgproxy to warm, and nothing for Bunny.
    assert_eq!(m.index.shown_images(&uri).unwrap(), []);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(m.bunny.made(), []);
}

#[tokio::test]
async fn a_clip_past_the_policy_or_its_day_is_not_given() {
    let m = memory().await;
    let cover = || blob(COVER, "image/jpeg", 1000);
    let long = story(cover(), Some(clip(CLIP, 5000, 25_000)), 60);
    let large = story(cover(), Some(clip(CLIP, 40_000_000, 12_000)), 60);
    let old = story(cover(), Some(clip(CLIP, 5000, 12_000)), 2 * 24 * 60 * 60);
    let photo = story(cover(), None, 60);
    for (rkey, record) in [
        ("long", long),
        ("large", large),
        ("old", old),
        ("photo", photo),
    ] {
        let uri = format!("at://{ALICE}/social.grain.story/{rkey}");
        put(&m.index, &uri, &record, true);
    }
    // One within it, of an account whose PDS is nowhere: fetched first,
    // and failing, nothing is made.
    let fine = story(cover(), Some(clip(CLIP, 5000, 12_000)), 60);
    put(
        &m.index,
        &format!("at://{BOB}/social.grain.story/fine"),
        &fine,
        true,
    );
    // Backfill's puts tell the keeper nothing.
    put(
        &m.index,
        &format!("at://{ALICE}/social.grain.story/backfilled"),
        &fine,
        false,
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(m.bunny.made(), []);
    let held = m.index.read(|db| {
        db.query_row(
            "SELECT count(*) FROM story_video -- scans: story_video, a test's own",
            [],
            |r| r.get::<_, i64>(0),
        )
    });
    assert_eq!(held.unwrap(), 0);
}

#[tokio::test]
async fn what_goes_or_is_taken_down_is_deleted_at_bunny() {
    let m = memory().await;
    let guid = |n: u32| format!("00000000-0000-4000-8000-{n:012x}");
    let public = |did: &str, rkey: &str| format!("at://{did}/social.grain.story/{rkey}");
    let space = |account: &str, did: &str, rkey: &str| {
        format!(
            "at:space/{account}/social.grain.actor.private/self/{did}/social.grain.story/{rkey}"
        )
    };
    let (carol, dave) = ("did:plc:carol", "did:plc:dave");
    let held = [
        (public(ALICE, "s1"), ALICE, 1),
        (public(ALICE, "s2"), ALICE, 2),
        (public(BOB, "s1"), BOB, 3),
        (space(carol, carol, "s1"), carol, 4),
        (space(dave, dave, "s1"), dave, 5),
        (space(dave, dave, "s2"), dave, 6),
        (public(ALICE, "s3"), ALICE, 7),
    ];
    for (uri, did, n) in &held {
        m.index.hold_video(uri, did, CLIP, &guid(*n)).unwrap();
    }
    let mut want: Vec<String> = Vec::new();
    let gone = |n: &[u32], want: &mut Vec<String>| {
        want.extend(n.iter().map(|n| guid(*n)));
        want.sort();
    };
    // A story deleted.
    m.index.delete(&public(ALICE, "s1")).unwrap();
    gone(&[1], &mut want);
    m.bunny.until("deleted", |b| b.deleted() == want).await;
    // A story taken down.
    m.index.uncache(&public(ALICE, "s2")).unwrap();
    gone(&[2], &mut want);
    m.bunny.until("taken down", |b| b.deleted() == want).await;
    // An account deleted: all of its.
    m.index.purge(BOB).unwrap();
    gone(&[3], &mut want);
    m.bunny.until("purged", |b| b.deleted() == want).await;
    // A private account's records taken down in its space, then one's
    // story there, and a space forgotten.
    m.index
        .take_down_private(Kind::Private, carol, carol, "did:plc:admin", true)
        .unwrap();
    gone(&[4], &mut want);
    m.bunny
        .until("taken down there", |b| b.deleted() == want)
        .await;
    m.index
        .take_down_private(
            Kind::Private,
            dave,
            &space(dave, dave, "s1"),
            "did:plc:admin",
            true,
        )
        .unwrap();
    gone(&[5], &mut want);
    m.bunny
        .until("its story taken down", |b| b.deleted() == want)
        .await;
    m.index.forget_private(Kind::Private, dave).unwrap();
    gone(&[6], &mut want);
    m.bunny.until("forgotten", |b| b.deleted() == want).await;
    // An account taken down: what is left of it.
    m.index.uncache(ALICE).unwrap();
    gone(&[7], &mut want);
    m.bunny
        .until("account taken down", |b| b.deleted() == want)
        .await;
    // A story backfill finds gone from its repo.
    let erin = "did:plc:erin";
    let backfilled = public(erin, "gone");
    put(
        &m.index,
        &backfilled,
        &story(blob(COVER, "image/jpeg", 1000), None, 60),
        false,
    );
    m.index
        .hold_video(&backfilled, erin, CLIP, &guid(8))
        .unwrap();
    let present = std::collections::HashSet::new();
    assert_eq!(
        m.index.backfilled(erin, "3zzzzzzzzzzzz", &present).unwrap(),
        1
    );
    gone(&[8], &mut want);
    m.bunny.until("backfilled", |b| b.deleted() == want).await;
    // A private account's story gone from its space, read whole.
    use grain_serve::index::private::{Record, Records};
    let frank = "did:plc:frank";
    let theirs = space(frank, frank, "s1");
    m.index.hold_video(&theirs, frank, CLIP, &guid(9)).unwrap();
    let value = story(
        blob(COVER, "image/jpeg", 1000),
        Some(clip(CLIP, 5000, 9000)),
        60,
    );
    let record = Record {
        collection: "social.grain.story".into(),
        rkey: "s1".into(),
        cid: atproto::Cid::of_cbor(value.to_string().as_bytes()).to_string(),
        value: value.to_string(),
        subject: None,
        created_at: value["createdAt"].as_str().unwrap().into(),
    };
    m.index
        .keep_private_repo(
            Kind::Private,
            frank,
            frank,
            None,
            Records::Whole(vec![record]),
        )
        .unwrap();
    // Told of it, the keeper finds Bunny holds its clip already.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(m.bunny.deleted(), want);
    m.index
        .keep_private_repo(
            Kind::Private,
            frank,
            frank,
            None,
            Records::Whole(Vec::new()),
        )
        .unwrap();
    gone(&[9], &mut want);
    m.bunny
        .until("gone from its space", |b| b.deleted() == want)
        .await;
    // Nothing is held now, and nothing more goes.
    m.index.uncache(ALICE).unwrap();
    m.index.delete(&public(ALICE, "s3")).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(m.bunny.deleted(), want);
    assert_eq!(m.bunny.made(), []);
}

/// `who` posts the story `rkey` at their PDS, or posts it anew, with the
/// clip `bytes`, put in the index as the stream would: its URI.
async fn post(w: &World, who: &Person, rkey: &str, bytes: Vec<u8>) -> String {
    let cover = w.upload(who, png(), "image/png").await;
    let file = w.upload(who, bytes, "video/mp4").await;
    let overlay = w.upload(who, png(), "image/png").await;
    let video = json!({"file": file, "overlay": overlay, "duration": 9000});
    put_at_pds(w, who, rkey, story(cover, Some(video), 5)).await
}

/// `who` puts `record` as their story `rkey` at their PDS, put in the index
/// as the stream would, its clip the checks passed: its URI.
async fn put_at_pds(w: &World, who: &Person, rkey: &str, record: Value) -> String {
    crate::bunny::checked(&w.index, &record);
    let input = json!({"repo": who.did, "collection": "social.grain.story", "rkey": rkey, "record": record});
    let made = w.at_pds(who, "com.atproto.repo.putRecord", input).await;
    let uri = made["uri"].as_str().unwrap();
    let applied = w
        .index
        .put(uri, made["cid"].as_str().unwrap(), &record)
        .unwrap();
    w.index.kept(uri, applied);
    uri.to_string()
}

#[tokio::test]
async fn a_story_s_clip_is_given_to_bunny_as_its_pds_serves_it() {
    let bunny = bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let alice = w.person().await;
    let uri = post(&w, &alice, "s1", mp4()).await;
    bunny.until("made", |b| b.made().len() == 1).await;
    // Bunny was busy at first: asked again, it made it.
    assert_eq!(bunny.asked(), 2);
    let (guid, title) = bunny.made()[0].clone();
    assert_eq!(title, uri);
    bunny
        .until("uploaded", |b| b.uploaded(&guid).is_some())
        .await;
    assert_eq!(bunny.uploaded(&guid).unwrap(), mp4());
    let held = w.index.held_video(&uri).unwrap().unwrap();
    assert_eq!(held.guid, guid);
    // Told again, as the stream delivers it again: nothing more.
    w.index.kept(&uri, grain_serve::index::Applied::Updated);
    // Before Bunny says it plays: the clip as grain-serve streams it.
    let path = format!("{STORY}?story={}", q(&uri));
    let (status, out) = w.anyone(&path).await;
    assert_eq!(status, 200, "{out}");
    let cid = atproto::Cid::of_raw(&mp4()).to_string();
    assert_eq!(own(&out["story"]["video"]), Some(cid), "{out}");
    // Bunny says it plays: alice's story names it.
    let body = bunny::said(&guid, 4, "2026-12-12T10:00:00.0000000Z");
    assert_eq!(bunny::call(&w.served, &body, SECRET).await, 200);
    let (status, out) = w.anyone(&path).await;
    assert_eq!(status, 200, "{out}");
    let playlist = out["story"]["video"]["playlist"].as_str().unwrap();
    assert!(
        playlist.ends_with(&format!("/{guid}/playlist.m3u8")),
        "{out}"
    );
    assert_eq!(out["story"]["video"]["duration"], 9000);
    assert!(out["story"]["video"].get("file").is_none(), "{out}");
    assert_eq!(bunny.made().len(), 1);

    // Its clip changed: the old video deleted, the new one given, and the
    // new clip named as grain-serve streams it until Bunny says it plays.
    let mut changed = mp4();
    changed.extend(b"a second take");
    post(&w, &alice, "s1", changed.clone()).await;
    bunny.until("made anew", |b| b.made().len() == 2).await;
    let (again, _) = bunny.made()[1].clone();
    bunny
        .until("uploaded anew", |b| b.uploaded(&again).is_some())
        .await;
    assert_eq!(bunny.uploaded(&again).unwrap(), changed);
    bunny
        .until("old deleted", |b| {
            b.deleted() == std::slice::from_ref(&guid)
        })
        .await;
    assert_eq!(w.index.held_video(&uri).unwrap().unwrap().guid, again);
    let (_, out) = w.anyone(&path).await;
    let cid = atproto::Cid::of_raw(&changed).to_string();
    assert_eq!(own(&out["story"]["video"]), Some(cid), "{out}");

    // An upload Bunny refuses: the video it made is deleted, nothing held;
    // Bunny failing that delete the first time (each of its tries), it is
    // kept and deleted when tried again.
    let mut refused = mp4();
    refused.extend(bunny::REFUSED_UPLOAD);
    bunny.fail_deletes(FAST.attempts as usize);
    let refused_uri = post(&w, &alice, "s2", refused).await;
    bunny.until("made to refuse", |b| b.made().len() == 3).await;
    let (third, _) = bunny.made()[2].clone();
    bunny
        .until("deleted, refused", |b| b.deleted().contains(&third))
        .await;
    assert_eq!(bunny.asked_to_delete(&third), FAST.attempts as usize + 1);
    assert_eq!(w.index.held_video(&refused_uri).unwrap(), None);
    until_pending(&w.index, "deleted, forgotten", <[_]>::is_empty).await;
    // A video Bunny refuses to make: nothing held, nothing uploaded.
    let unmade = post(&w, &alice, bunny::REFUSED_MAKE, mp4()).await;
    bunny.until("asked to make", |b| b.asked() == 5).await;
    // A clip its PDS does not hold: nothing asked of Bunny.
    let elsewhere = atproto::Cid::of_raw(b"never uploaded").to_string();
    let cover = w.upload(&alice, png(), "image/png").await;
    let video = json!({"file": blob(&elsewhere, "video/mp4", 100), "duration": 9000});
    let nowhere = format!("at://{}/social.grain.story/nowhere", alice.did);
    put(&w.index, &nowhere, &story(cover, Some(video), 5), true);
    // The keeper takes them in turn: one after these shows them done.
    let last = post(&w, &alice, "s3", mp4()).await;
    bunny.until("made last", |b| b.made().len() == 4).await;
    assert_eq!(bunny.made()[3].1, last);
    assert_eq!(bunny.asked(), 6);
    for uri in [&unmade, &nowhere] {
        assert_eq!(w.index.held_video(uri).unwrap(), None, "{uri}");
    }

    // Deleted: so is its video at Bunny.
    w.index.delete(&uri).unwrap();
    bunny
        .until("deleted", |b| b.deleted().contains(&again))
        .await;
    assert_eq!(w.index.held_video(&uri).unwrap(), None);
}

/// The clip `video` names as grain-serve streams it, by its CID, with no
/// playlist beside it: none where it names Bunny's, or none at all.
fn own(video: &Value) -> Option<String> {
    if video.get("playlist").is_some() {
        return None;
    }
    let file = video["file"].as_str()?;
    let at = file.find(grain_serve::clip::PREFIX)?;
    let path = &file[at + grain_serve::clip::PREFIX.len()..];
    path.split('/').nth(4).map(String::from)
}

/// The clip at `url`, a URL grain-serve signed, asked of it through
/// `common` with `range`, if any: its status, headers and bytes.
async fn streamed(
    w: &World,
    url: &str,
    range: Option<&str>,
) -> (u16, reqwest::header::HeaderMap, Option<Vec<u8>>) {
    let at = url.find(grain_serve::clip::PREFIX).unwrap();
    let headers: Vec<(&str, &str)> = range.map(|r| ("range", r)).into_iter().collect();
    w.served.fetch(&url[at..], &headers).await
}

/// The header `name` of `headers`, if they have it.
fn header(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    let value = headers.get(name)?;
    Some(value.to_str().unwrap().to_string())
}

#[tokio::test]
async fn a_story_s_clip_streams_from_grain_serve_the_moment_it_is_posted() {
    // No Bunny at all: the clip plays all the same.
    let w = world().await;
    let alice = w.person().await;
    let uri = post(&w, &alice, "s1", mp4()).await;
    let (status, out) = w.anyone(&format!("{STORY}?story={}", q(&uri))).await;
    assert_eq!(status, 200, "{out}");
    let video = &out["story"]["video"];
    let bytes = mp4();
    let cid = atproto::Cid::of_raw(&bytes).to_string();
    assert_eq!(own(video), Some(cid.clone()), "{out}");
    assert_eq!(video["duration"], 9000, "{out}");
    assert!(video["overlay"].is_string(), "{out}");
    let url = video["file"].as_str().unwrap();
    let signed = format!("/story-clip/public/{}/s1/{cid}/", alice.did);
    assert!(url.contains(&signed), "{url}");

    // Whole: the bytes its PDS holds, as a video, for a while.
    let total = bytes.len();
    let (status, headers, body) = streamed(&w, url, None).await;
    assert_eq!(status, 200);
    assert_eq!(body.unwrap(), bytes);
    assert_eq!(header(&headers, "content-type").unwrap(), "video/mp4");
    assert_eq!(header(&headers, "accept-ranges").unwrap(), "bytes");
    assert_eq!(header(&headers, "content-length"), Some(total.to_string()));
    assert_eq!(
        header(&headers, "x-content-type-options").unwrap(),
        "nosniff"
    );
    let cache = header(&headers, "cache-control").unwrap();
    assert!(cache.starts_with("public, max-age="), "{cache}");
    // A range of it: its first bytes, its middle, its last.
    for (range, from, to) in [
        ("bytes=0-1", 0, 1),
        ("bytes=100-1099", 100, 1099),
        ("bytes=-10", total - 10, total - 1),
        ("bytes=4000-", 4000, total - 1),
    ] {
        let (status, headers, body) = streamed(&w, url, Some(range)).await;
        assert_eq!(status, 206, "{range}");
        assert_eq!(body.unwrap(), &bytes[from..=to], "{range}");
        let said = format!("bytes {from}-{to}/{total}");
        assert_eq!(header(&headers, "content-range"), Some(said), "{range}");
        let len = (to - from + 1).to_string();
        assert_eq!(header(&headers, "content-length"), Some(len), "{range}");
    }
    // Past its end: none of it.
    let past = format!("bytes={total}-");
    let (status, headers, _) = streamed(&w, url, Some(&past)).await;
    assert_eq!(status, 416);
    let said = format!("bytes */{total}");
    assert_eq!(header(&headers, "content-range"), Some(said));

    // Signed otherwise, for another kind, or lapsed: refused.
    let (head, mac) = url.rsplit_once('/').unwrap();
    let forged = format!("{head}/AAAA{}", &mac[4..]);
    let private = url.replace("/story-clip/public/", "/story-clip/private/");
    let cdn = &w.app.cdn;
    let lapsed = grain::keys::now_secs() - 1;
    let lapsed = cdn.clip_url_until("public", &alice.did, "s1", &cid, lapsed);
    // Signed for a blob no story's clip is (its cover), a story that is
    // none, or a kind of none.
    let cover = atproto::Cid::of_raw(&png()).to_string();
    let refused = [
        forged,
        private,
        lapsed.unwrap(),
        cdn.clip_url("public", &alice.did, "s1", &cover).unwrap(),
        cdn.clip_url("public", &alice.did, "none", &cid).unwrap(),
        cdn.clip_url("group", &alice.did, "s1", &cid).unwrap(),
    ];
    for refused in &refused {
        assert_eq!(streamed(&w, refused, None).await.0, 404, "{refused}");
    }

    // A clip its PDS does not hold: none.
    let elsewhere = atproto::Cid::of_raw(b"never uploaded").to_string();
    let cover = blob(&cover, "image/png", 100);
    let video = json!({"file": blob(&elsewhere, "video/mp4", 100), "duration": 9000});
    let nowhere = format!("at://{}/social.grain.story/nowhere", alice.did);
    put(
        &w.index,
        &nowhere,
        &story(cover.clone(), Some(video), 5),
        false,
    );
    let at = cdn.clip_url("public", &alice.did, "nowhere", &elsewhere);
    assert_eq!(streamed(&w, &at.unwrap(), None).await.0, 404);
    // One past the policy: none, though its PDS holds it.
    let large = json!({"file": blob(&cid, "video/mp4", MOST_BYTES + 1), "duration": 9000});
    let large_uri = format!("at://{}/social.grain.story/large", alice.did);
    put(
        &w.index,
        &large_uri,
        &story(cover.clone(), Some(large), 5),
        false,
    );
    let (_, out) = w.anyone(&format!("{STORY}?story={}", q(&large_uri))).await;
    assert!(out["story"].get("video").is_none(), "{out}");
    let at = cdn.clip_url("public", &alice.did, "large", &cid);
    assert_eq!(streamed(&w, &at.unwrap(), None).await.0, 404);
    // One whose record says it is longer than its PDS holds: refused, as
    // its bytes are not what its record says, rather than played as
    // though whole.
    let longer = json!({"file": blob(&cid, "video/mp4", total as u64 + 100), "duration": 9000});
    let longer_uri = format!("at://{}/social.grain.story/longer", alice.did);
    put(&w.index, &longer_uri, &story(cover, Some(longer), 5), false);
    let at = cdn.clip_url("public", &alice.did, "longer", &cid).unwrap();
    assert_eq!(streamed(&w, &at, None).await.0, 404);
    // Deleted: none.
    w.index.delete(&longer_uri).unwrap();
    assert_eq!(streamed(&w, &at, None).await.0, 404);

    // Its account taken down, then put back; then the story taken down.
    w.index.take_down(&alice.did).unwrap();
    assert_eq!(streamed(&w, url, None).await.0, 404);
    w.index.reverse_takedown(&alice.did).unwrap();
    assert_eq!(streamed(&w, url, None).await.0, 200);
    let now = grain::keys::now_iso();
    let admin = "did:plc:admin";
    w.index
        .take_down_record(&w.did, &uri, true, &now, admin)
        .unwrap();
    assert_eq!(streamed(&w, url, None).await.0, 404);
}
