//! A private account's galleries as grain-serve shows them, docs/private.md's
//! "What Grain shows of it": to the account and the followers it approved
//! whose follow stands, neither blocking the other, not denied; to no one
//! else, signed out or with the flag off for it; a follower deactivated
//! their favorites and comments hidden, the account so its whole space.

use super::super::chat::{Person, World, q, world};
use super::{FOLLOW, KIND, approve, comment, favorite, follow, gallery, profile, refresh, start};
use grain_serve::flags::{GATED, PRIVATE_ACCOUNTS, State};
use serde_json::{Value, json};

const PROFILE: &str = "/xrpc/social.grain.actor.getProfile";
const GALLERY: &str = "/xrpc/social.grain.gallery.getGallery";
const FAVORITES: &str = "/xrpc/social.grain.gallery.getFavorites";
const THREAD: &str = "/xrpc/social.grain.comment.getThread";

/// A picture, as a PNG.
pub(super) fn png() -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(2, 2, image::Rgb([10, 120, 200]));
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// `who` writes `record` of `collection` into `space`: its URI, grain-serve
/// told of it.
pub(super) async fn wrote(
    w: &World,
    who: &Person,
    space: &str,
    collection: &str,
    record: Value,
) -> String {
    let uri = super::write(w, who, space, collection, record).await;
    refresh(w, who, &uri).await;
    uri
}

/// `who`, private, posts a gallery of one photo into `space`: its URI.
async fn post(w: &World, who: &Person, space: &str, title: &str) -> String {
    let made = wrote(w, who, space, "social.grain.gallery", gallery(title)).await;
    let blob = w.upload(who, png(), "image/png").await;
    let now = grain::keys::now_iso();
    let photo = json!({"$type": "social.grain.photo", "photo": blob, "alt": "", "aspectRatio": {"width": 2, "height": 2}, "createdAt": now});
    let photo = wrote(w, who, space, "social.grain.photo", photo).await;
    let item = json!({"$type": "social.grain.gallery.item", "gallery": made, "item": photo, "position": 0, "createdAt": now});
    wrote(w, who, space, "social.grain.gallery.item", item).await;
    made
}

/// The feed `name` as `who`, or signed out: its galleries' URIs.
pub(super) async fn feed(w: &World, who: Option<&Person>, name: &str, query: &str) -> Vec<String> {
    let uri = format!("at://{}/social.grain.feed.generator/{name}", w.did);
    let path = format!("/xrpc/social.grain.feed.getFeed?feed={}{query}", q(&uri));
    let out = match who {
        Some(who) => w.ok(who, &path).await,
        None => w.anyone(&path).await.1,
    };
    let items = out["items"].as_array().unwrap().iter();
    items
        .map(|g| g["uri"].as_str().unwrap().to_string())
        .collect()
}

/// `alice`'s galleries on her profile, as `who` sees them.
async fn on_profile(w: &World, who: Option<&Person>, alice: &Person) -> Vec<String> {
    feed(w, who, "actor", &format!("&actor={}", alice.did)).await
}

/// The gallery `uri` as `who`: its view, or none where not found.
async fn seen(w: &World, who: &Person, uri: &str) -> Option<Value> {
    let (status, out) = w.get(who, &format!("{GALLERY}?gallery={}", q(uri))).await;
    match status {
        200 => Some(out["gallery"].clone()),
        _ => {
            assert_eq!((status, out["error"].as_str()), (400, Some("NotFound")));
            None
        }
    }
}

/// How many favorites and comments `who` sees of `uri`.
async fn said(w: &World, who: &Person, uri: &str) -> (usize, usize) {
    let favs = w.ok(who, &format!("{FAVORITES}?gallery={}", q(uri))).await;
    let thread = w.ok(who, &format!("{THREAD}?subject={}", q(uri))).await;
    let n = |v: &Value| v.as_array().unwrap().len();
    (n(&favs["items"]), n(&thread["comments"]))
}

#[tokio::test]
async fn a_private_accounts_galleries_show_to_it_and_the_followers_it_approved_alone() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let bobs = follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let rides = post(&w, &alice, &space, "Rides").await;
    assert!(rides.starts_with(&format!("at:space/{}/{KIND}/self/", alice.did)));
    wrote(&w, &bob, &space, "social.grain.favorite", favorite(&rides)).await;
    let said_it = wrote(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&rides, "lovely"),
    )
    .await;

    // Her profile says she is private, to anyone, and counts her private
    // gallery to anyone, as Instagram counts posts; the follow button reads
    // Following, Requested, or Request.
    let path = format!("{PROFILE}?actor={}", alice.did);
    let to_bob = w.ok(&bob, &path).await;
    assert_eq!(to_bob["visibility"], "followers");
    assert_eq!(to_bob["galleryCount"], 1);
    assert_eq!(to_bob["viewer"]["following"], bobs);
    assert!(to_bob["viewer"].get("followRequested").is_none());
    let to_carol = w.ok(&carol, &path).await;
    assert_eq!(to_carol["viewer"]["followRequested"], true);
    assert_eq!(to_carol["galleryCount"], 1);
    let to_dave = w.ok(&dave, &path).await;
    assert!(to_dave.get("viewer").is_none());
    let (status, out) = w.anyone(&path).await;
    assert_eq!((status, &out["visibility"]), (200, &json!("followers")));
    assert_eq!(out["galleryCount"], 1);
    assert_eq!(w.ok(&alice, &path).await["galleryCount"], 1);
    // A public account's says nothing of it.
    let public = w.ok(&alice, &format!("{PROFILE}?actor={}", dave.did)).await;
    assert!(public.get("visibility").is_none());

    // Her gallery, with its space and its picture signed by grain-serve,
    // to her and bob alone, on her profile, its page, and bob's Following.
    let view = seen(&w, &bob, &rides).await.expect("bob sees it");
    assert_eq!(view["space"], format!("at:space/{}/{KIND}/self", alice.did));
    assert_eq!(view["privateSpace"], view["space"]);
    assert_eq!(
        (&view["favCount"], &view["commentCount"]),
        (&json!(1), &json!(1))
    );
    assert!(
        view["viewer"]["fav"]
            .as_str()
            .unwrap()
            .starts_with("at:space/")
    );
    let thumb = view["items"][0]["thumb"].as_str().unwrap();
    assert!(
        thumb.contains("/group-picture/") && thumb.contains("/private/"),
        "{thumb}"
    );
    let drawn = reqwest::get(thumb).await.unwrap();
    assert_eq!(drawn.status(), 200);
    assert_eq!(drawn.bytes().await.unwrap().to_vec(), png());
    assert!(seen(&w, &alice, &rides).await.is_some());
    for who in [&carol, &dave] {
        assert!(seen(&w, who, &rides).await.is_none(), "{}", who.did);
        assert_eq!(said(&w, who, &rides).await, (0, 0));
        assert!(on_profile(&w, Some(who), &alice).await.is_empty());
        assert!(feed(&w, Some(who), "following", "").await.is_empty());
    }
    let (status, _) = w.anyone(&format!("{GALLERY}?gallery={}", q(&rides))).await;
    assert_eq!(status, 400);
    assert!(on_profile(&w, None, &alice).await.is_empty());
    assert_eq!(on_profile(&w, Some(&bob), &alice).await, [rides.as_str()]);
    assert_eq!(on_profile(&w, Some(&alice), &alice).await, [rides.as_str()]);
    assert_eq!(
        feed(&w, Some(&bob), "following", "").await,
        [rides.as_str()]
    );
    assert_eq!(said(&w, &bob, &rides).await, (1, 1));
    let thread = w.ok(&bob, &format!("{THREAD}?subject={}", q(&rides))).await;
    assert_eq!(thread["comments"][0]["uri"], said_it);
    assert_eq!(thread["comments"][0]["text"], "lovely");
    assert_eq!(thread["comments"][0]["space"], space.as_str());
    assert_eq!(thread["space"], space.as_str());
    // And in Recent Galleries, as in every feed (`feeds.rs`).
    assert_eq!(feed(&w, Some(&bob), "recent", "").await, [rides.as_str()]);

    // A block either way hides it from bob at once, and shows it again
    // once gone.
    for (by, of) in [(&bob, &alice), (&alice, &bob)] {
        let block = w.graph(by, "social.grain.graph.block", &of.did);
        assert!(seen(&w, &bob, &rides).await.is_none());
        w.index.delete(&block).unwrap();
        assert!(seen(&w, &bob, &rides).await.is_some());
    }
    // So does his unfollow, until he follows anew.
    w.index.delete(&bobs).unwrap();
    assert!(seen(&w, &bob, &rides).await.is_none());
    assert!(feed(&w, Some(&bob), "following", "").await.is_empty());
    let again = w.graph(&bob, FOLLOW, &alice.did);
    assert!(seen(&w, &bob, &rides).await.is_some());
    // And a denial since his follow, until he follows anew after it.
    w.index.writing(|db| {
        let sql = "INSERT INTO follow_denied (did, follower, created_at) VALUES (?1, ?2, ?3)";
        db.execute(sql, [&alice.did, &bob.did, &grain::keys::now_iso()])
            .unwrap()
    });
    assert!(seen(&w, &bob, &rides).await.is_none());
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.index.delete(&again).unwrap();
    w.graph(&bob, FOLLOW, &alice.did);
    assert!(seen(&w, &bob, &rides).await.is_some());

    // bob deactivated: his favorite and comment are hidden from alice; she
    // so, her whole space from bob.
    w.index
        .set_host_status(&bob.did, Some("deactivated"))
        .unwrap();
    let mine = seen(&w, &alice, &rides).await.unwrap();
    assert_eq!(
        (&mine["favCount"], &mine["commentCount"]),
        (&json!(0), &json!(0))
    );
    assert_eq!(said(&w, &alice, &rides).await, (0, 0));
    w.index.set_host_status(&bob.did, None).unwrap();
    assert_eq!(said(&w, &alice, &rides).await, (1, 1));
    w.index
        .set_host_status(&alice.did, Some("suspended"))
        .unwrap();
    assert!(seen(&w, &bob, &rides).await.is_none());
    w.index.set_host_status(&alice.did, None).unwrap();
    assert!(seen(&w, &bob, &rides).await.is_some());

    // The flag off for her, her space shows to no one, not even her; on
    // for her alone, as before.
    w.index.gate(&GATED).unwrap();
    assert!(seen(&w, &alice, &rides).await.is_none());
    assert!(seen(&w, &bob, &rides).await.is_none());
    let out = w.ok(&bob, &path).await;
    assert!(out.get("visibility").is_none());
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
    assert!(seen(&w, &bob, &rides).await.is_some());

    // Taken off her member list, bob sees nothing at once.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert!(seen(&w, &bob, &rides).await.is_none());
    assert!(on_profile(&w, Some(&bob), &alice).await.is_empty());
    assert!(seen(&w, &alice, &rides).await.is_some());
}

#[tokio::test]
async fn private_galleries_are_paged_with_public_ones() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    // A public gallery of hers, posted before she went private, between
    // two private ones.
    let first = post(&w, &alice, &space, "First").await;
    let public = format!(
        "at://{}/social.grain.gallery/{}",
        alice.did,
        grain::keys::tid()
    );
    let record = json!({"$type": "social.grain.gallery", "title": "Public", "createdAt": grain::keys::now_iso()});
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    w.index.put(&public, cid, &record).unwrap();
    let photo = format!(
        "at://{}/social.grain.photo/{}",
        alice.did,
        grain::keys::tid()
    );
    let item = json!({"$type": "social.grain.gallery.item", "gallery": public, "item": photo, "position": 0, "createdAt": grain::keys::now_iso()});
    let item_uri = format!(
        "at://{}/social.grain.gallery.item/{}",
        alice.did,
        grain::keys::tid()
    );
    w.index.put(&item_uri, cid, &item).unwrap();
    let last = post(&w, &alice, &space, "Last").await;
    let want = [last.as_str(), public.as_str(), first.as_str()];
    for name in ["actor", "following"] {
        let actor = format!("&actor={}", alice.did);
        let query = if name == "actor" { actor.as_str() } else { "" };
        assert_eq!(feed(&w, Some(&bob), name, query).await, want, "{name}");
        // A page at a time, by one cursor across both.
        let mut got = Vec::new();
        let mut cursor = String::new();
        loop {
            let uri = format!("at://{}/social.grain.feed.generator/{name}", w.did);
            let path = format!(
                "/xrpc/social.grain.feed.getFeed?feed={}{query}&limit=1{cursor}",
                q(&uri)
            );
            let out = w.ok(&bob, &path).await;
            got.extend(
                out["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|g| g["uri"].clone()),
            );
            match out["cursor"].as_str() {
                Some(c) => cursor = format!("&cursor={}", q(c)),
                None => break,
            }
        }
        assert_eq!(got, want.map(Value::from), "{name}");
    }
    // Signed out, her public one alone.
    assert_eq!(on_profile(&w, None, &alice).await, [public.as_str()]);
    // bob muting her leaves her out of his Following.
    w.index
        .mute(&bob.did, &alice.did, &grain::keys::now_iso())
        .unwrap();
    assert!(feed(&w, Some(&bob), "following", "").await.is_empty());
}

#[tokio::test]
async fn a_private_gallerys_favorites_and_comments_are_paged() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    for who in [&bob, &carol] {
        follow(&w, who, &alice).await;
        approve(&w, &alice, &space, who).await;
    }
    let rides = post(&w, &alice, &space, "Rides").await;
    let view = seen(&w, &alice, &rides).await.unwrap();
    let photo = view["items"][0]["uri"].as_str().unwrap().to_string();
    for who in [&bob, &carol] {
        wrote(&w, who, &space, "social.grain.favorite", favorite(&rides)).await;
    }
    // bob's comment points at her photo; carol answers it.
    let mut first = comment(&rides, "that light");
    first["focus"] = photo.clone().into();
    let first = wrote(&w, &bob, &space, "social.grain.comment", first).await;
    let mut answer = comment(&rides, "agreed");
    answer["replyTo"] = first.clone().into();
    wrote(&w, &carol, &space, "social.grain.comment", answer).await;
    // alice favorites bob's comment.
    let faved = wrote(
        &w,
        &alice,
        &space,
        "social.grain.favorite",
        favorite(&first),
    )
    .await;

    // Who favorited it, a page at a time.
    let page = format!("{FAVORITES}?gallery={}&limit=1", q(&rides));
    let one = w.ok(&alice, &page).await;
    assert_eq!(one["totalCount"], 2);
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    let cursor = one["cursor"].as_str().unwrap();
    let two = w.ok(&alice, &format!("{page}&cursor={}", q(cursor))).await;
    assert_eq!(two["items"].as_array().unwrap().len(), 1);
    assert_ne!(one["items"][0]["did"], two["items"][0]["did"]);
    assert!(two.get("cursor").is_none());

    // Its comments, the oldest first, a page at a time: bob's with her
    // photo in focus, favorited by her.
    let page = format!("{THREAD}?subject={}&limit=1", q(&rides));
    let one = w.ok(&alice, &page).await;
    assert_eq!(one["totalCount"], 2);
    let said = &one["comments"][0];
    assert_eq!(said["uri"], first);
    assert_eq!(said["focus"]["uri"], photo);
    assert!(said["focus"].get("gallery").is_none());
    assert_eq!(said["favCount"], 1);
    assert_eq!(said["viewer"]["fav"], faved);
    let cursor = one["cursor"].as_str().unwrap();
    let two = w.ok(&alice, &format!("{page}&cursor={}", q(cursor))).await;
    assert_eq!(two["comments"][0]["replyTo"], first);
    assert!(two.get("cursor").is_none());
    // To bob, her favorite of his comment counts, and is not his.
    let to_bob = w.ok(&bob, &page).await;
    assert_eq!(to_bob["comments"][0]["favCount"], 1);
    assert!(to_bob["comments"][0].get("viewer").is_none());
}
