//! A private account's galleries in every feed, docs/private.md's "What
//! Grain shows of it": Recent, For You, the genre feeds, Hashtag, Camera
//! and Location show them to the account and the followers it approved,
//! as Following and its profile do, merged and paged with the public
//! galleries by one cursor; to no one else, signed out or with the flag
//! off for it.

use super::super::chat::{Person, World, q, world};
use super::reads::{feed, png, wrote};
use super::{approve, favorite, follow, profile, refresh, start};
use grain_serve::flags::{GATED, PRIVATE_ACCOUNTS, State};
use serde_json::{Value, json};

/// The H3 cell the galleries here were made at.
const CELL: &str = "8a28a98a4c67fff";

/// Each feed a gallery here is in, by its name and query: its genre by
/// `#film`, its `#rides`, its camera, its cell and its address's label.
fn feeds() -> Vec<(&'static str, String)> {
    vec![
        ("recent", String::new()),
        ("film", String::new()),
        ("hashtag", "&tag=rides".into()),
        ("camera", format!("&camera={}", q("Fujifilm X100V"))),
        ("location", format!("&location={CELL}")),
        ("location", format!("&name={}", q("Paris, FR"))),
    ]
}

/// A gallery's record, placed and tagged so that each of [`feeds`] holds
/// it.
fn placed(title: &str) -> Value {
    json!({
        "$type": "social.grain.gallery",
        "title": title,
        "description": "Out on the #rides, on #film",
        "location": {"value": CELL, "name": "Le Marais"},
        "address": {"country": "FR", "locality": "Paris"},
        "createdAt": grain::keys::now_iso(),
    })
}

/// The EXIF of `photo`, naming the camera [`feeds`] asks for as its
/// maker writes it.
fn exif(photo: &str) -> Value {
    json!({
        "$type": "social.grain.photo.exif",
        "photo": photo,
        "make": "FUJIFILM",
        "model": "X100V",
        "createdAt": grain::keys::now_iso(),
    })
}

/// `who`, private, posts into `space` a gallery of one photo, [`placed`]
/// and its photo's [`exif`] there: its URI.
async fn post(w: &World, who: &Person, space: &str, title: &str) -> String {
    let made = wrote(w, who, space, "social.grain.gallery", placed(title)).await;
    let blob = w.upload(who, png(), "image/png").await;
    let now = grain::keys::now_iso();
    let photo = json!({"$type": "social.grain.photo", "photo": blob, "alt": "", "aspectRatio": {"width": 2, "height": 2}, "createdAt": now});
    let photo = wrote(w, who, space, "social.grain.photo", photo).await;
    wrote(w, who, space, "social.grain.photo.exif", exif(&photo)).await;
    let item = json!({"$type": "social.grain.gallery.item", "gallery": made, "item": photo, "position": 0, "createdAt": now});
    wrote(w, who, space, "social.grain.gallery.item", item).await;
    made
}

/// Whether each of [`feeds`] holds `uri`, as `who` or signed out sees it.
async fn listed(w: &World, who: Option<&Person>, uri: &str) -> Vec<bool> {
    let mut found = Vec::new();
    for (name, query) in feeds() {
        found.push(feed(w, who, name, &query).await.iter().any(|u| u == uri));
    }
    found
}

/// For You, as `who` sees it.
async fn for_you(w: &World, who: &Person) -> Vec<String> {
    feed(w, Some(who), "foryou", "").await
}

#[tokio::test]
async fn every_feed_shows_a_private_gallery_to_its_account_and_approved_followers_alone() {
    let w = world().await;
    let (alice, bob, carol, dave, erin) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    // bob approved; carol asked and was not; erin approved, then removed;
    // dave an outsider.
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    follow(&w, &erin, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    approve(&w, &alice, &space, &erin).await;
    let rides = post(&w, &alice, &space, "Rides").await;
    assert!(
        listed(&w, Some(&erin), &rides)
            .await
            .iter()
            .all(|in_it| *in_it)
    );
    let off = json!({"space": space, "dids": [erin.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;

    let every = vec![true; feeds().len()];
    let none = vec![false; feeds().len()];
    assert_eq!(listed(&w, Some(&alice), &rides).await, every);
    assert_eq!(listed(&w, Some(&bob), &rides).await, every);
    for who in [&carol, &dave, &erin] {
        assert_eq!(listed(&w, Some(who), &rides).await, none, "{}", who.did);
    }
    assert_eq!(listed(&w, None, &rides).await, none);
    // Another camera's feed holds none of hers.
    let leica = format!("&camera={}", q("Leica Q"));
    assert!(feed(&w, Some(&bob), "camera", &leica).await.is_empty());
    // For You: bob's cold start, and hers, as she just posted it; not
    // anyone else's. Her Following holds it too.
    for who in [&alice, &bob] {
        assert_eq!(for_you(&w, who).await, [rides.as_str()], "{}", who.did);
    }
    assert_eq!(
        feed(&w, Some(&alice), "following", "").await,
        [rides.as_str()]
    );
    for who in [&carol, &dave, &erin] {
        assert!(for_you(&w, who).await.is_empty(), "{}", who.did);
    }

    // A block either way hides it from bob in every feed at once, and
    // shows it again once gone.
    for (by, of) in [(&bob, &alice), (&alice, &bob)] {
        let block = w.graph(by, "social.grain.graph.block", &of.did);
        assert_eq!(listed(&w, Some(&bob), &rides).await, none);
        assert!(for_you(&w, &bob).await.is_empty());
        w.index.delete(&block).unwrap();
        assert_eq!(listed(&w, Some(&bob), &rides).await, every);
    }
    // So does a denial since his follow.
    w.index.writing(|db| {
        let sql = "INSERT INTO follow_denied (did, follower, created_at) VALUES (?1, ?2, ?3)";
        db.execute(sql, [&alice.did, &bob.did, &grain::keys::now_iso()])
            .unwrap()
    });
    assert_eq!(listed(&w, Some(&bob), &rides).await, none);
    assert!(for_you(&w, &bob).await.is_empty());
    w.index.writing(|db| {
        let sql = "DELETE FROM follow_denied WHERE did = ?1";
        db.execute(sql, [&alice.did]).unwrap()
    });
    assert_eq!(listed(&w, Some(&bob), &rides).await, every);

    // The flag off for her, it shows in no feed, not even hers; on for
    // her alone, as before.
    w.index.gate(&GATED).unwrap();
    assert_eq!(listed(&w, Some(&alice), &rides).await, none);
    assert_eq!(listed(&w, Some(&bob), &rides).await, none);
    assert!(for_you(&w, &bob).await.is_empty());
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
    assert_eq!(listed(&w, Some(&bob), &rides).await, every);
    assert_eq!(for_you(&w, &bob).await, [rides.as_str()]);
}

#[tokio::test]
async fn private_galleries_are_paged_with_public_ones_in_every_feed() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    // A public gallery of hers, posted before she went private, between
    // two private ones, in each feed as they are.
    let first = post(&w, &alice, &space, "First").await;
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    let at = |collection: &str| format!("at://{}/{collection}/{}", alice.did, grain::keys::tid());
    let public = at("social.grain.gallery");
    w.index.put(&public, cid, &placed("Public")).unwrap();
    let photo = at("social.grain.photo");
    let item = json!({"$type": "social.grain.gallery.item", "gallery": public, "item": photo, "position": 0, "createdAt": grain::keys::now_iso()});
    w.index
        .put(&at("social.grain.gallery.item"), cid, &item)
        .unwrap();
    w.index
        .put(&at("social.grain.photo.exif"), cid, &exif(&photo))
        .unwrap();
    let last = post(&w, &alice, &space, "Last").await;
    let want = [last.as_str(), public.as_str(), first.as_str()];
    // For You too, as bob favorited nothing: the month's galleries, all
    // unfavorited, the latest first, a page at a time by its offset.
    let every = feeds().into_iter().chain([("foryou", String::new())]);
    for (name, query) in every.clone() {
        assert_eq!(
            feed(&w, Some(&bob), name, &query).await,
            want,
            "{name}{query}"
        );
        // A page at a time, by one cursor across both.
        let mut got = Vec::new();
        let mut cursor = String::new();
        loop {
            let paged = format!("{query}&limit=1{cursor}");
            let uri = format!("at://{}/social.grain.feed.generator/{name}", w.did);
            let path = format!("/xrpc/social.grain.feed.getFeed?feed={}{paged}", q(&uri));
            let out = w.ok(&bob, &path).await;
            let items = out["items"].as_array().unwrap();
            got.extend(items.iter().map(|g| g["uri"].clone()));
            match out["cursor"].as_str() {
                Some(c) => cursor = format!("&cursor={}", q(c)),
                None => break,
            }
        }
        assert_eq!(got, want.map(Value::from), "{name}{query}");
        // Signed out, her public one alone; For You asks a sign-in.
        if name != "foryou" {
            assert_eq!(feed(&w, None, name, &query).await, [public.as_str()]);
        }
    }
    // Once bob has seen the last, For You has it below the rest.
    let foryou = format!("at://{}/social.grain.feed.generator/foryou", w.did);
    let saw = json!({"item": last, "event": "app.bsky.feed.defs#interactionSeen"});
    let saw = json!({"feed": foryou, "interactions": [saw]});
    let (status, out) = w
        .post(&bob, "/xrpc/social.grain.feed.sendInteractions", saw)
        .await;
    assert_eq!((status, out), (200, json!({})));
    let seen = [public.as_str(), first.as_str(), last.as_str()];
    assert_eq!(for_you(&w, &bob).await, seen);

    // bob muting her leaves her out of every feed of his.
    w.index
        .mute(&bob.did, &alice.did, &grain::keys::now_iso())
        .unwrap();
    for (name, query) in every {
        assert!(
            feed(&w, Some(&bob), name, &query).await.is_empty(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn for_you_ranks_private_galleries_by_their_favorites_in_the_space() {
    let w = world().await;
    let (alice, bob, gus) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    for who in [&bob, &gus] {
        follow(&w, who, &alice).await;
        approve(&w, &alice, &space, who).await;
    }
    let one = post(&w, &alice, &space, "One").await;
    let two = post(&w, &alice, &space, "Two").await;
    let three = post(&w, &alice, &space, "Three").await;
    let four = post(&w, &alice, &space, "Four").await;
    // gus favorites each, then bob the first and third: gus got there
    // first, and leads bob to the second and fourth, the newer first.
    for of in [&one, &two, &three, &four] {
        wrote(&w, &gus, &space, "social.grain.favorite", favorite(of)).await;
    }
    for of in [&one, &three] {
        wrote(&w, &bob, &space, "social.grain.favorite", favorite(of)).await;
    }
    assert_eq!(for_you(&w, &bob).await, [four.as_str(), two.as_str()]);
    // Taken off her member list, bob sees none of it at once, his ranking
    // kept or not.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert!(for_you(&w, &bob).await.is_empty());
}
