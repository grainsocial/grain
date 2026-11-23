//! grain's CDN kept in step with the index ([`grain_serve::edge`]): a
//! stand-in CDN warmed with what a live path puts, and a stand-in Bunny
//! purging what leaves the index or is taken down ([`cdn`]). The paths
//! themselves tell it as their own tests show: the stream's in
//! `jetstream.rs`, the web's writes here, `refreshRecords`' in
//! `refresh_records.rs`, a takedown in `moderation.rs`, and an account
//! deleting its data in `deletes.rs`.

#[path = "../../grain/tests/common/mod.rs"]
mod net;

mod cdn;
mod common;
mod web;

use base64::Engine;
use cdn::{AVATARS, BROKEN, FAILING, HANGING, KEY, PHOTO, STORY, Stand, stand};
use grain::env::{Ctx, Env};
use grain_serve::cdn::Cdn;
use grain_serve::edge::{Edge, Purge};
use grain_serve::index::edge::{Change, Image};
use grain_serve::index::{Applied, Index, Label};
use grain_serve::{App, Settings};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOW: &str = "2026-10-31T12:00:00.000Z";
const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";
const ONE: &str = "bafkreidwslb22nkaxoadyaqlhlxgntmiq4jdenhkbrxhcq6avxlt75br5u";
const TWO: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
/// One pixel, as a PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn blob(cid: &str) -> Value {
    json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1000})
}

fn photo(cid: &str) -> Value {
    json!({"photo": blob(cid), "alt": "", "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW})
}

fn story(cid: &str) -> Value {
    json!({"media": blob(cid), "aspectRatio": {"width": 3, "height": 4}, "createdAt": NOW})
}

fn profile(cid: &str) -> Value {
    json!({"displayName": "Alice", "avatar": blob(cid), "createdAt": NOW})
}

/// Puts `record` at `did`'s `collection`/`rkey` as a live path does,
/// telling the keeper: its URI, and what the put did.
fn put(
    index: &Index,
    did: &str,
    collection: &str,
    rkey: &str,
    mut record: Value,
) -> (String, Applied) {
    let uri = format!("at://{did}/{collection}/{rkey}");
    record["$type"] = collection.into();
    let cid = atproto::Cid::of_cbor(record.to_string().as_bytes()).to_string();
    let applied = index.put(&uri, &cid, &record).unwrap();
    index.kept(&uri, applied);
    (uri, applied)
}

fn memory() -> Arc<Index> {
    let index = Arc::new(Index::memory().unwrap());
    index.track(ALICE).unwrap();
    index.track(BOB).unwrap();
    index
}

#[tokio::test]
async fn what_arrives_is_warmed_at_the_presets_it_is_shown_at() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 4);
    put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    put(&index, ALICE, "social.grain.story", "s1", story(TWO));
    put(
        &index,
        ALICE,
        "social.grain.actor.profile",
        "self",
        profile(ONE),
    );
    let mut want = Stand::warmed(ALICE, ONE, PHOTO);
    want.extend(Stand::warmed(ALICE, ONE, AVATARS));
    want.extend(Stand::warmed(ALICE, TWO, STORY));
    want.sort();
    s.until(|s| s.asked().len() == want.len()).await;
    assert_eq!(s.asked(), want);
    // Each URL as AVIF, and only then as JPEG: never both at once.
    let turns = s.asked_in_turn();
    for (n, asked) in turns.iter().enumerate() {
        if asked.accept == "image/avif" {
            let jpeg = turns.iter().position(|a| {
                (&a.preset, &a.cid, a.accept.as_str()) == (&asked.preset, &asked.cid, "image/jpeg")
            });
            assert!(jpeg.is_some_and(|j| j > n), "{turns:?}");
        }
    }

    // Changed, it is warmed again; the same again, or what has no image,
    // is not.
    let (_, applied) = put(
        &index,
        ALICE,
        "social.grain.actor.profile",
        "self",
        profile(TWO),
    );
    assert_eq!(applied, Applied::Updated);
    want.extend(Stand::warmed(ALICE, TWO, AVATARS));
    want.sort();
    s.until(|s| s.asked().len() == want.len()).await;
    let (_, applied) = put(
        &index,
        ALICE,
        "social.grain.actor.profile",
        "self",
        profile(TWO),
    );
    assert_eq!(applied, Applied::Unchanged);
    let gallery = json!({"title": "Fog", "createdAt": NOW});
    put(&index, ALICE, "social.grain.gallery", "g1", gallery);
    let fav = json!({"subject": format!("at://{BOB}/social.grain.gallery/g1"), "createdAt": NOW});
    put(&index, ALICE, "social.grain.favorite", "f1", fav);
    // A profile with no avatar has nothing to warm.
    let bare = json!({"displayName": "Bob", "createdAt": NOW});
    put(&index, BOB, "social.grain.actor.profile", "self", bare);
    // Told of a record the index does not hold, or one not a record's
    // URI, it warms nothing.
    index.kept(
        &format!("at://{BOB}/social.grain.photo/gone"),
        Applied::Created,
    );
    index.kept("not a uri", Applied::Created);
    // Nor where the index cannot be read.
    index
        .read(|db| db.execute_batch("DROP TABLE story"))
        .unwrap();
    index.kept(
        &format!("at://{BOB}/social.grain.story/s1"),
        Applied::Created,
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.asked(), want);
}

#[tokio::test]
async fn what_is_taken_down_is_not_warmed_again() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 4);
    let take_down = |uri: &str| {
        let label = Label {
            src: "did:plc:labeler".into(),
            uri: uri.into(),
            val: "!takedown".into(),
            neg: false,
            cts: NOW.into(),
            exp: None,
        };
        index.label(&label).unwrap();
    };
    // An account taken down.
    index.take_down(BOB).unwrap();
    put(&index, BOB, "social.grain.photo", "p1", photo(ONE));
    // A photo taken down, and one in a gallery taken down.
    take_down(&format!("at://{ALICE}/social.grain.photo/p2"));
    put(&index, ALICE, "social.grain.photo", "p2", photo(TWO));
    let g1 = format!("at://{ALICE}/social.grain.gallery/g1");
    take_down(&g1);
    let p3 = format!("at://{ALICE}/social.grain.photo/p3");
    let item = json!({"gallery": g1, "item": p3, "position": 0, "createdAt": NOW});
    put(&index, ALICE, "social.grain.gallery.item", "i1", item);
    put(&index, ALICE, "social.grain.photo", "p3", photo(TWO));
    // What is shown is warmed, and nothing else.
    put(&index, ALICE, "social.grain.photo", "p4", photo(ONE));
    let want = Stand::warmed(ALICE, ONE, PHOTO);
    s.until(|s| s.asked() == want).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.asked(), want);
}

#[tokio::test]
async fn a_cdn_that_fails_or_hangs_holds_up_nothing() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 2);
    // Every warming of these fails or never ends: the puts go on as fast
    // as they would with no CDN at all.
    let started = Instant::now();
    put(&index, ALICE, "social.grain.photo", "hangs", photo(HANGING));
    put(&index, ALICE, "social.grain.photo", "fails", photo(FAILING));
    for n in 0..50 {
        put(
            &index,
            ALICE,
            "social.grain.story",
            &format!("s{n}"),
            story(HANGING),
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        index
            .read(|db| {
                let sql = "SELECT COUNT(*) FROM story WHERE did = ?1";
                db.query_row(sql, [ALICE], |r| r.get::<_, i64>(0))
            })
            .unwrap(),
        50
    );
    // Two at once, both held by the hanging photo: what failed is asked
    // only once they are free, which they never are.
    s.until(|s| s.asked().len() == 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        s.asked().iter().all(|a| a.cid == HANGING),
        "{:?}",
        s.asked()
    );

    // One that fails is logged and dropped, and the rest go on.
    let s = stand().await;
    let index = memory();
    s.keep(&index, 1);
    put(&index, ALICE, "social.grain.photo", "fails", photo(FAILING));
    put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    let mut want = Stand::warmed(ALICE, FAILING, PHOTO);
    want.extend(Stand::warmed(ALICE, ONE, PHOTO));
    want.sort();
    s.until(|s| s.asked() == want).await;
}

#[tokio::test]
async fn a_keeper_behind_or_gone_is_told_nothing_more() {
    let index = memory();
    let (to, mut from) = tokio::sync::mpsc::channel(1);
    assert!(index.edge_to(to.clone()));
    assert!(!index.edge_to(to), "one keeper");
    let photo_uri = |rkey: &str| format!("at://{ALICE}/social.grain.photo/{rkey}");
    put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    // Full: dropped.
    put(&index, ALICE, "social.grain.photo", "p2", photo(TWO));
    assert_eq!(from.try_recv().ok(), Some(Change::Warm(photo_uri("p1"))));
    assert!(from.try_recv().is_err());
    // Gone: dropped.
    drop(from);
    put(&index, ALICE, "social.grain.photo", "p3", photo(TWO));
}

#[tokio::test]
async fn what_goes_or_is_taken_down_is_purged_at_every_preset() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 0);
    let (p1, _) = put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    let (s1, _) = put(&index, ALICE, "social.grain.story", "s1", story(TWO));
    put(
        &index,
        ALICE,
        "social.grain.actor.profile",
        "self",
        profile(ONE),
    );
    let (bob_photo, _) = put(&index, BOB, "social.grain.photo", "p1", photo(TWO));
    let gallery = json!({"title": "Fog", "createdAt": NOW});
    let (g1, _) = put(&index, BOB, "social.grain.gallery", "g1", gallery);
    let item = json!({"gallery": g1, "item": bob_photo, "position": 0, "createdAt": NOW});
    put(&index, BOB, "social.grain.gallery.item", "i1", item);
    // Warming none: at_once is 0.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.asked(), []);

    // A photo or a story deleted: its image, at every preset grain signs.
    assert_eq!(
        index.shown_images(&p1).unwrap(),
        [Image {
            did: ALICE.into(),
            cid: ONE.into()
        }]
    );
    index.delete(&p1).unwrap();
    assert_eq!(index.shown_images(&p1).unwrap(), []);
    let mut want = s.urls(ALICE, ONE);
    s.until(|s| s.purged() == want).await;
    // A gallery taken down: its photos'.
    index.uncache(&g1).unwrap();
    want.extend(s.urls(BOB, TWO));
    want.sort();
    s.until(|s| s.purged() == want).await;
    // A record with no image, or one the index does not hold: nothing.
    let fav = format!("at://{BOB}/social.grain.favorite/f1");
    index.uncache(&fav).unwrap();
    index.delete(&fav).unwrap();
    index.uncache(&p1).unwrap();
    // An account deleted: what is left of it, its story and avatar.
    index.purge(ALICE).unwrap();
    want.extend(s.urls(ALICE, TWO));
    want.extend(s.urls(ALICE, ONE));
    want.sort();
    s.until(|s| s.purged() == want).await;
    assert_eq!(index.shown_images(&s1).unwrap(), []);
    assert_eq!(index.shown_images("not a uri").unwrap(), []);
    // An account taken down: all of it, the story and the avatar.
    put(&index, BOB, "social.grain.story", "s1", story(ONE));
    index.uncache(BOB).unwrap();
    want.extend(s.urls(BOB, ONE));
    want.extend(s.urls(BOB, TWO));
    want.sort();
    s.until(|s| s.purged() == want).await;
}

#[tokio::test]
async fn an_image_replaced_or_found_gone_by_backfill_is_purged() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 0);
    let put_profile =
        |record: Value| put(&index, ALICE, "social.grain.actor.profile", "self", record);
    put_profile(profile(ONE));
    // A new avatar: the old one's URLs are purged, and not the new one's.
    let (_, applied) = put_profile(profile(TWO));
    assert_eq!(applied, Applied::Updated);
    let mut want = s.urls(ALICE, ONE);
    s.until(|s| s.purged() == want).await;
    // A profile changed but for its avatar: nothing.
    put_profile(json!({"displayName": "Al", "avatar": blob(TWO), "createdAt": NOW}));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.purged(), want);
    // Its avatar taken out: that one.
    put_profile(json!({"displayName": "Al", "createdAt": NOW}));
    want.extend(s.urls(ALICE, TWO));
    want.sort();
    s.until(|s| s.purged() == want).await;

    // What backfill finds its repo no longer holds: the image of each it
    // deletes, and nothing for one with no image, or one still there.
    put(&index, BOB, "social.grain.photo", "gone", photo(ONE));
    let (kept, _) = put(&index, BOB, "social.grain.photo", "kept", photo(TWO));
    let gallery = json!({"title": "Fog", "createdAt": NOW});
    put(&index, BOB, "social.grain.gallery", "g1", gallery);
    let present = HashSet::from([kept]);
    assert_eq!(index.backfilled(BOB, "3zzzzzzzzzzzz", &present).unwrap(), 2);
    want.extend(s.urls(BOB, ONE));
    want.sort();
    s.until(|s| s.purged() == want).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.purged(), want);
}

#[tokio::test]
async fn a_purge_bunny_keeps_failing_is_dropped() {
    let s = stand().await;
    let index = memory();
    s.keep(&index, 0);
    put(&index, ALICE, "social.grain.photo", "broken", photo(BROKEN));
    put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    index.purge(ALICE).unwrap();
    // BROKEN's fail three times each, and are dropped; ONE's go after.
    let want = s.urls(ALICE, ONE);
    s.until(|s| s.purged() == want).await;

    // A key Bunny refuses is not tried again; a Bunny not there is, and
    // then dropped. Neither stops what comes after.
    let gone = Purge {
        api: "http://127.0.0.1:1".into(),
        key: KEY.into(),
    };
    for purge in [s.purging("wrong"), gone] {
        let index = memory();
        let edge = Edge {
            index: index.clone(),
            http: reqwest::Client::new(),
            cdn: s.cdn.clone(),
            at_once: 0,
            purge: Some(purge),
            timing: cdn::FAST,
        };
        assert!(edge.start());
        put(&index, ALICE, "social.grain.photo", "p2", photo(TWO));
        index.purge(ALICE).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.purged(), want);
}

#[tokio::test]
async fn only_grain_s_own_cdn_is_kept_and_only_if_asked() {
    let s = stand().await;
    let ctx = || Ctx::new(Env::from_vars(|_| None));
    let app = |cdn: Cdn, index: Option<Arc<Index>>| App {
        cdn,
        index,
        ..App::bare(ctx())
    };
    let with_key = Settings {
        purge: Some(s.purging(KEY)),
        ..Settings::default()
    };
    let no_warming = Settings {
        cdn_warm: Some(0),
        ..Settings::default()
    };
    // No index, or Bluesky's CDN: nothing to keep.
    assert!(!with_key.edge(&app(s.cdn.clone(), None)));
    assert!(!with_key.edge(&app(Cdn::default(), Some(memory()))));
    // Neither warming nor purging: nothing to do.
    assert!(!no_warming.edge(&app(s.cdn.clone(), Some(memory()))));
    // Warming only, by default; and once to an index.
    let index = memory();
    assert!(Settings::default().edge(&app(s.cdn.clone(), Some(index.clone()))));
    assert!(!with_key.edge(&app(s.cdn.clone(), Some(index.clone()))));
    put(&index, ALICE, "social.grain.photo", "p1", photo(ONE));
    let warmed = Stand::warmed(ALICE, ONE, PHOTO);
    s.until(|s| s.asked() == warmed).await;
    // With no key, what goes is purged nowhere.
    index.purge(ALICE).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.purged(), Vec::<String>::new());
    // Purging only.
    let index = memory();
    let purging_only = Settings {
        cdn_warm: Some(0),
        ..with_key
    };
    assert!(purging_only.edge(&app(s.cdn.clone(), Some(index.clone()))));
    put(&index, ALICE, "social.grain.photo", "p1", photo(TWO));
    index.purge(ALICE).unwrap();
    let want = s.urls(ALICE, TWO);
    s.until(|s| s.purged() == want).await;
    assert_eq!(s.asked().len(), warmed.len(), "not warmed");
}

#[tokio::test]
async fn the_webs_writes_warm_what_they_make() {
    let s = stand().await;
    let site = web::site().await;
    s.keep(&site.index, 4);
    let account = net::account().await;
    let mut jar = web::Jar::default();
    site.log_in(&mut jar, &account).await;
    let headers = [("cookie", jar.header()), ("origin", site.url.clone())];
    let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    let mut typed = headers.clone();
    typed.push(("content-type", "image/png"));
    let path = "/xrpc/social.grain.repo.uploadBlob";
    let (status, up) = site.served.post_bytes(path, &typed, png).await;
    assert_eq!(status, 200, "{up}");
    let cid = up["blob"]["ref"]["$link"].as_str().unwrap().to_string();
    let made =
        |collection: &str, record: Value| json!({ "collection": collection, "record": record });
    let photo = json!({"photo": up["blob"], "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW});
    let story =
        json!({"media": up["blob"], "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW});
    let path = "/xrpc/social.grain.repo.createRecord";
    for body in [
        made("social.grain.photo", photo),
        made("social.grain.story", story),
    ] {
        let (status, out) = site.served.post_headed(path, &headers, &body).await;
        assert_eq!(status, 200, "{out}");
    }
    let mut want = Stand::warmed(&account.did, &cid, PHOTO);
    want.extend(Stand::warmed(&account.did, &cid, STORY));
    want.sort();
    s.until(|s| s.asked() == want).await;
}
