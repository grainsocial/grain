//! A private account's pictures, checked against known CSAM as public
//! ones are (`tests/csam/mod.rs`): read from its space as Grain, a member,
//! hashed here, and only the hash sent; a match held in the space and
//! reported with the record as Grain holds it, as a person's report of one
//! is. Its stories' clips likewise: checked as they arrive, as a read
//! asks for one posted before clips were checked, and by the sweep's
//! clips' pass before any photo.

use super::super::chat::{Person, World, eventually, q, with_videos, world};
use super::super::csam::{frame_hashes, gradient, h264, hash_of, quick, scanning, stand};
use super::{profile, refresh, start, write};
use grain_serve::csam::{Scanner, Timing};
use serde_json::{Value, json};
use std::time::Duration;

/// The keys of `account`'s records in its space that show.
fn shown(w: &World, account: &str) -> Vec<String> {
    w.index.read(|db| {
        let sql = format!(
            "SELECT r.rkey FROM private_record r WHERE r.account = ?1 AND {} ORDER BY r.rkey",
            grain_serve::index::private::shown("r")
        );
        let mut stmt = db.prepare(&sql).unwrap();
        let keys = stmt.query_map([account], |r| r.get(0)).unwrap();
        keys.map(Result::unwrap).collect()
    })
}

/// The reports filed, each its subject, label and the records kept with
/// it.
fn reports(w: &World) -> Vec<(String, String, Option<String>)> {
    w.index.read(|db| {
        let sql = "SELECT subject_uri, label, records FROM report WHERE hold = 1 ORDER BY id -- scans: report, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    })
}

#[tokio::test]
async fn a_private_accounts_picture_is_read_from_its_space_and_held_there() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let png = gradient(64, 48, 20);
    stand.list(&hash_of(&png), "csam", "exact");
    let media = w.upload(&alice, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": media, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": grain::keys::now_iso()});
    let made = write(&w, &alice, &space, "social.grain.photo", record.clone()).await;
    refresh(&w, &alice, &made).await;
    eventually("held", async || !reports(&w).is_empty()).await;
    assert_eq!(stand.hashes(), [hash_of(&png)]);
    let (subject, label, records) = reports(&w).remove(0);
    assert_eq!((subject.as_str(), label.as_str()), (made.as_str(), "csae"));
    let records: Value = serde_json::from_str(&records.unwrap()).unwrap();
    assert_eq!(records[0]["uri"], made);
    assert_eq!(records[0]["value"]["photo"], record["photo"]);
    // Out of view in the space, to its account too.
    assert!(shown(&w, &alice.did).is_empty());
}

#[tokio::test]
async fn a_private_accounts_picture_indexed_before_the_checks_is_swept() {
    let w = world().await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let png = gradient(64, 48, 21);
    let media = w.upload(&alice, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": media, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": grain::keys::now_iso()});
    let made = write(&w, &alice, &space, "social.grain.photo", record).await;
    refresh(&w, &alice, &made).await;
    eventually("indexed", async || shown(&w, &alice.did).len() == 1).await;

    // Checked now: read from its space as a new one is, and held there.
    let (stand, _) = scanning(&w, quick()).await;
    stand.list(&hash_of(&png), "csam", "exact");
    eventually("held", async || !reports(&w).is_empty()).await;
    assert_eq!(stand.hashes(), [hash_of(&png)]);
    assert_eq!(reports(&w)[0].0, made);
    assert!(shown(&w, &alice.did).is_empty());
}

const STORY: &str = "/xrpc/social.grain.story.getStory";

/// `who`, private, posts a story of a cover by `shift` and the clip
/// [`h264`] in `space`, grain-serve told of it as the clients tell it: its
/// URI and the clip's CID.
async fn clip_story(w: &World, who: &Person, space: &str, shift: u32) -> (String, String) {
    let cover = w.upload(who, gradient(64, 48, shift), "image/png").await;
    let file = w.upload(who, h264(), "video/mp4").await;
    let record = json!({"$type": "social.grain.story", "media": cover,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": grain::keys::now_iso(),
        "video": {"file": file, "duration": 4000}});
    let made = write(w, who, space, "social.grain.story", record).await;
    refresh(w, who, &made).await;
    let cid = file["ref"]["$link"].as_str().unwrap().to_string();
    (made, cid)
}

/// The URL of the story `uri`'s clip as `who` is given it, if they are.
async fn named(w: &World, who: &Person, uri: &str) -> Option<String> {
    let out = w.ok(who, &format!("{STORY}?story={}", q(uri))).await;
    out["story"]["video"]["file"].as_str().map(String::from)
}

/// Checking, but sweeping nothing: a tick an hour long.
fn no_sweep() -> Timing {
    Timing {
        tick: Duration::from_secs(3600),
        ..quick()
    }
}

#[tokio::test]
async fn a_private_clip_posted_before_the_checks_is_checked_once_read_and_named_by_the_next_read() {
    let bunny = crate::bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    // Posted, and read into the index, before clips were checked.
    let (uri, clip) = clip_story(&w, &alice, &space, 30).await;
    let (stand, _) = scanning(&w, no_sweep()).await;
    // A read: its cover, and its clip asked to be checked, at once.
    assert_eq!(named(&w, &alice, &uri).await, None);
    eventually("checked", async || w.index.clip_cleared(&clip).unwrap()).await;
    let frames = frame_hashes().await;
    assert!(
        stand
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|(_, h)| *h == frames)
    );
    // The next read names it, streamed from her space.
    let file = named(&w, &alice, &uri).await.expect("named");
    assert!(file.contains("/story-clip/private/"), "{file}");
    let path = &file[file.find("/story-clip/").unwrap()..];
    let (status, _, body) = w.served.fetch(path, &[]).await;
    assert_eq!((status, body), (200, Some(h264())));
}

#[tokio::test]
async fn a_private_clip_is_indexed_and_checked_before_refresh_records_answers() {
    let bunny = crate::bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let (stand, _) = scanning(&w, no_sweep()).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    // Told of by its `at:space/` URI, as HUD tells of it: read from her
    // space, kept, and checked, no read asking, before it answers.
    let started = std::time::Instant::now();
    let (uri, clip) = clip_story(&w, &alice, &space, 32).await;
    eprintln!(
        "a private story's clip posted and checked in {:?}",
        started.elapsed()
    );
    let rkey = uri.rsplit('/').next().unwrap().to_string();
    assert!(shown(&w, &alice.did).contains(&rkey));
    assert!(w.index.clip_cleared(&clip).unwrap());
    let frames = frame_hashes().await;
    assert!(
        stand
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|(_, h)| *h == frames)
    );
    assert!(named(&w, &alice, &uri).await.is_some());
}

#[tokio::test]
async fn a_private_clip_posted_before_the_checks_is_swept_before_photos() {
    let bunny = crate::bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let png = gradient(64, 48, 34);
    let media = w.upload(&alice, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": media, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": grain::keys::now_iso()});
    let photo = write(&w, &alice, &space, "social.grain.photo", record).await;
    refresh(&w, &alice, &photo).await;
    let (uri, clip) = clip_story(&w, &alice, &space, 35).await;

    // The sweep's first page is the clips', public and private: hers is
    // checked and named, the photo not yet read.
    let (stand, config) = stand().await;
    let scanner = Scanner::new(w.app.clone(), config, quick()).unwrap();
    assert!(scanner.sweep().await.unwrap());
    assert!(w.index.clip_cleared(&clip).unwrap());
    assert!(!stand.hashes().contains(&hash_of(&png)));
    assert!(named(&w, &alice, &uri).await.is_some());
    // Then the images'.
    scanner.send_due().await.unwrap();
    scanner.sweep().await.unwrap();
    scanner.send_due().await.unwrap();
    assert!(stand.hashes().contains(&hash_of(&png)));
}
