//! What a private account's space notifies, pushes and logs, as
//! docs/private.md's "Notifications" and docs/log.md have it: an approved
//! follower's favorites and comments there notifying the account, by
//! their `at:space/` URIs, while the space shows to both; a follow of it
//! notifying as a request until approved; pushes of each once; and the
//! log telling the account and those it shows to that the space changed,
//! no one else.

use super::{
    GATED, Kind, PRIVATE_ACCOUNTS, Person, REFRESH, State, World, approve, comment, favorite,
    follow, gallery, profile, q, refresh, start, world, write,
};
use grain_serve::index::private::Records;
use serde_json::{Value, json};

const LIST: &str = "/xrpc/social.grain.notification.listNotifications";
const UNREAD: &str = "/xrpc/social.grain.notification.getUnreadCount";
const LOG: &str = "/xrpc/social.grain.getLog";
const BLOCK: &str = "social.grain.graph.block";

/// A tiny PNG: one red pixel.
fn png() -> Vec<u8> {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

/// `who`'s notifications, the latest first.
async fn notices(w: &World, who: &Person) -> Vec<Value> {
    let out = w.ok(who, LIST).await;
    out["notifications"].as_array().unwrap().clone()
}

/// Of `who`'s notifications, each one's reason and URI, the latest first.
pub(super) async fn reasons(w: &World, who: &Person) -> Vec<(String, String)> {
    let found = notices(w, who).await.into_iter();
    found
        .map(|n| {
            let reason = n["reason"].as_str().unwrap().to_string();
            (reason, n["uri"].as_str().unwrap().to_string())
        })
        .collect()
}

/// `who`'s notification of `uri`, if it has one.
pub(super) async fn notice(w: &World, who: &Person, uri: &str) -> Option<Value> {
    notices(w, who).await.into_iter().find(|n| n["uri"] == uri)
}

/// How many of `who`'s notifications are unread.
async fn unread(w: &World, who: &Person) -> i64 {
    w.ok(who, UNREAD).await["count"].as_i64().unwrap()
}

/// Where `who`'s log is now.
pub(super) async fn now(w: &World, who: &Person) -> String {
    let out = w.ok(who, LOG).await;
    assert_eq!(out["logs"], json!([]), "{out}");
    out["cursor"].as_str().unwrap().to_string()
}

/// `who`'s log past `cursor`, each entry without its place, moving
/// `cursor` past it.
pub(super) async fn told(w: &World, who: &Person, cursor: &mut String) -> Vec<Value> {
    let out = w.ok(who, &format!("{LOG}?cursor={}", q(cursor))).await;
    assert!(out.get("gap").is_none(), "{out}");
    *cursor = out["cursor"].as_str().unwrap().to_string();
    let logs = out["logs"].as_array().unwrap().iter().cloned();
    logs.map(|mut e| {
        assert!(e["rev"].as_str().unwrap().parse::<i64>().is_ok(), "{e}");
        e.as_object_mut().unwrap().remove("rev");
        e
    })
    .collect()
}

/// That `account`'s space changed, as the log says it.
pub(super) fn changed(account: &Person) -> Value {
    json!({"$type": "social.grain.getLog#logSpace", "did": account.did})
}

/// What the record `uri` pushes, to whom: each recipient, the push's
/// title and where its tap goes.
pub(super) fn pushed(w: &World, uri: &str) -> Vec<(String, String, String)> {
    let found = w
        .index
        .writing(|db| grain_serve::push::send::pushes(db, uri));
    let found = found.unwrap().into_iter();
    found
        .map(|(did, m)| {
            let to = m.data.get("uri").or(m.data.get("did")).cloned();
            (did, m.title, to.unwrap_or_default())
        })
        .collect()
}

#[tokio::test]
async fn a_followers_favorites_and_comments_notify_the_private_account_while_it_sees_them() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let bobs_follow = follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    // Her gallery, its photo, and her story, each of a picture.
    let rides = write(&w, &alice, &space, "social.grain.gallery", gallery("Rides")).await;
    let blob = w.upload(&alice, png(), "image/png").await;
    let made = grain::keys::now_iso();
    let photo = json!({"$type": "social.grain.photo", "photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": made});
    let photo = write(&w, &alice, &space, "social.grain.photo", photo).await;
    let item = json!({"$type": "social.grain.gallery.item", "gallery": rides, "item": photo, "position": 0, "createdAt": made});
    write(&w, &alice, &space, "social.grain.gallery.item", item).await;
    let story = json!({"$type": "social.grain.story", "media": blob, "aspectRatio": {"width": 1, "height": 1}, "createdAt": made});
    let story = write(&w, &alice, &space, "social.grain.story", story).await;
    refresh(&w, &alice, &rides).await;
    let mut at_alice = now(&w, &alice).await;
    let mut at_bob = now(&w, &bob).await;
    let mut at_carol = now(&w, &carol).await;
    let mut at_dave = now(&w, &dave).await;

    // bob, approved, favorites and comments on her gallery.
    let faved = write(&w, &bob, &space, "social.grain.favorite", favorite(&rides)).await;
    let said = write(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&rides, "lovely"),
    )
    .await;
    let starred = write(&w, &bob, &space, "social.grain.favorite", favorite(&story)).await;
    let replied = write(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&story, "nice"),
    )
    .await;
    let uris = json!({"uris": [faved, said, starred, replied]});
    let (status, out) = w.post(&bob, REFRESH, uris).await;
    assert_eq!(status, 200, "{out}");
    let listed = reasons(&w, &alice).await;
    assert!(
        listed.contains(&("gallery-favorite".into(), faved.clone())),
        "{listed:?}"
    );
    assert!(
        listed.contains(&("gallery-comment".into(), said.clone())),
        "{listed:?}"
    );
    let item = notice(&w, &alice, &said).await.unwrap();
    assert_eq!(item["author"]["did"], bob.did);
    assert_eq!(item["commentText"], "lovely");
    assert_eq!(item["galleryUri"], rides);
    assert_eq!(item["galleryTitle"], "Rides");
    assert_eq!(item["isRead"], false);
    assert!(item["galleryThumb"].is_string(), "{item}");
    // Kept in her space, which it names, to answer and favorite it there;
    // she has not favorited it, nor follows bob.
    assert_eq!(item["space"], space);
    assert!(item.get("viewer").is_none(), "{item}");
    assert_eq!(item["author"]["viewer"], json!({}));
    // Of her story, its picture signed, as the space's are.
    for (uri, reason) in [(&starred, "story-favorite"), (&replied, "story-comment")] {
        let item = notice(&w, &alice, uri).await.expect(reason);
        assert_eq!(item["reason"], reason);
        assert_eq!(item["storyUri"], story);
        assert!(item["storyThumb"].is_string(), "{item}");
        assert!(item.get("galleryUri").is_none(), "{item}");
    }
    // bob's follow, carol's request, and his four.
    assert_eq!(unread(&w, &alice).await, 6);
    // None to bob of his own doing.
    assert!(reasons(&w, &bob).await.is_empty());

    // Logged to alice, and her space's change to her and bob, whom it
    // shows to; to carol, who only asks, and dave, nothing.
    let to_alice = told(&w, &alice, &mut at_alice).await;
    for (reason, uri) in [("gallery-favorite", &faved), ("gallery-comment", &said)] {
        let logged = json!({"$type": "social.grain.notification.defs#logNotification", "uri": uri, "reason": reason});
        assert!(to_alice.contains(&logged), "{to_alice:?}");
    }
    assert!(to_alice.contains(&changed(&alice)), "{to_alice:?}");
    let to_bob = told(&w, &bob, &mut at_bob).await;
    assert!(!to_bob.is_empty());
    assert!(to_bob.iter().all(|e| *e == changed(&alice)), "{to_bob:?}");
    assert!(told(&w, &carol, &mut at_carol).await.is_empty());
    assert!(told(&w, &dave, &mut at_dave).await.is_empty());

    // Pushed to alice, once, its tap going to her gallery.
    assert_eq!(
        pushed(&w, &faved),
        [(alice.did.clone(), "New favorite".into(), rides.clone())]
    );
    assert!(pushed(&w, &faved).is_empty(), "pushed once");
    assert_eq!(
        pushed(&w, &said),
        [(alice.did.clone(), "New comment".into(), rides.clone())]
    );

    // Read again whole, as once her identity changed, bob's repo from its
    // start: nothing new logged. Nor by the hourly read, which finds
    // nothing changed.
    let held = w.index.private_records(Kind::Private, &alice.did).unwrap();
    let his = held.into_iter().filter(|(did, _)| *did == bob.did);
    let his = Records::Whole(his.map(|(_, r)| r).collect());
    w.index
        .keep_private_repo(Kind::Private, &alice.did, &bob.did, None, his)
        .unwrap();
    w.index.private_authority_moved(&alice.did).unwrap();
    grain_serve::private::sync::anew(&w.app).await;
    assert!(
        w.index
            .private_repo(Kind::Private, &alice.did, &bob.did)
            .unwrap()
            .is_some()
    );
    grain_serve::private::sync::all(&w.app).await;
    assert!(told(&w, &alice, &mut at_alice).await.is_empty());

    // alice favorites bob's comment there: bob hears of it, and she does
    // not.
    let liked = write(&w, &alice, &space, "social.grain.favorite", favorite(&said)).await;
    refresh(&w, &alice, &liked).await;
    let item = notice(&w, &bob, &liked).await.expect("bob told");
    assert_eq!(item["reason"], "comment-favorite");
    assert_eq!(item["commentText"], "lovely");
    assert_eq!(item["galleryUri"], rides);
    assert!(notice(&w, &alice, &liked).await.is_none());
    assert_eq!(
        item["author"]["viewer"],
        json!({"following": bobs_follow.as_str()})
    );
    // Her notice of it says she favorited it, in her space.
    let item = notice(&w, &alice, &said).await.unwrap();
    assert_eq!(item["viewer"], json!({"fav": liked.as_str()}));
    assert_eq!(
        pushed(&w, &liked),
        [(bob.did.clone(), "New favorite".into(), said.clone())]
    );

    // carol, not approved, writes there too: it counts for nothing.
    let hers = write(
        &w,
        &carol,
        &space,
        "social.grain.favorite",
        favorite(&rides),
    )
    .await;
    refresh(&w, &carol, &hers).await;
    assert!(notice(&w, &alice, &hers).await.is_none());
    assert!(pushed(&w, &hers).is_empty());

    // Behind the flag, off for alice: none, and on again, as before.
    w.index.gate(&GATED).unwrap();
    assert!(notice(&w, &alice, &faved).await.is_none());
    assert!(notice(&w, &bob, &liked).await.is_none());
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
    assert!(notice(&w, &alice, &faved).await.is_some());

    // A block either way hides bob's at once, and unblocked, shows them.
    let block = w.graph(&alice, BLOCK, &bob.did);
    assert!(notice(&w, &alice, &faved).await.is_none());
    assert!(notice(&w, &bob, &liked).await.is_none());
    w.index.delete(&block).unwrap();
    let block = w.graph(&bob, BLOCK, &alice.did);
    assert!(notice(&w, &alice, &said).await.is_none());
    w.index.delete(&block).unwrap();
    assert!(notice(&w, &alice, &said).await.is_some());

    // bob unfollows: his no longer show; following again, they do.
    w.index.delete(&bobs_follow).unwrap();
    assert!(notice(&w, &alice, &faved).await.is_none());
    follow(&w, &bob, &alice).await;
    assert!(notice(&w, &alice, &faved).await.is_some());

    // bob deactivated at his PDS, as Jetstream tells it: his favorites
    // and comments hidden; back, shown.
    w.at_pds(&bob, "com.atproto.server.deactivateAccount", json!({}))
        .await;
    w.index
        .set_host_status(&bob.did, Some("deactivated"))
        .unwrap();
    assert!(notice(&w, &alice, &faved).await.is_none());
    assert!(notice(&w, &alice, &said).await.is_none());
    w.index.set_host_status(&bob.did, None).unwrap();
    assert!(notice(&w, &alice, &faved).await.is_some());

    // alice removes bob: his notify no more, and both are told her space
    // changed.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert!(notice(&w, &alice, &faved).await.is_none());
    assert!(notice(&w, &alice, &said).await.is_none());
    assert!(
        told(&w, &alice, &mut at_alice)
            .await
            .contains(&changed(&alice))
    );
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));
    assert!(told(&w, &dave, &mut at_dave).await.is_empty());
}

#[tokio::test]
async fn a_follow_of_a_private_account_notifies_as_a_request_until_approved() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let mut at_alice = now(&w, &alice).await;
    let asked = follow(&w, &bob, &alice).await;
    assert_eq!(
        reasons(&w, &alice).await,
        [("follow-request".to_string(), asked.clone())]
    );
    assert_eq!(unread(&w, &alice).await, 1);
    let logged = json!({"$type": "social.grain.notification.defs#logNotification", "uri": asked, "reason": "follow-request"});
    assert_eq!(told(&w, &alice, &mut at_alice).await, [logged]);
    assert_eq!(
        pushed(&w, &asked),
        [(alice.did.clone(), "Follow request".into(), bob.did.clone())]
    );

    // Approved, it is a follow, and approving notifies no one.
    approve(&w, &alice, &space, &bob).await;
    assert_eq!(
        reasons(&w, &alice).await,
        [("follow".to_string(), asked.clone())]
    );
    assert!(reasons(&w, &bob).await.is_empty());

    // carol's request, denied, is left out.
    follow(&w, &carol, &alice).await;
    let deny = "/xrpc/social.grain.graph.denyFollowRequest";
    let (status, out) = w.post(&alice, deny, json!({"subject": carol.did})).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(
        reasons(&w, &alice).await,
        [("follow".to_string(), asked.clone())]
    );

    // dave's, with the flag off for alice, is a follow, as she is not
    // private.
    let dave_follow = follow(&w, &dave, &alice).await;
    w.index.gate(&GATED).unwrap();
    let item = notice(&w, &alice, &dave_follow).await.unwrap();
    assert_eq!(item["reason"], "follow");

    // A public account's follows are follows, as ever.
    let public = follow(&w, &alice, &carol).await;
    assert_eq!(
        reasons(&w, &carol).await,
        [("follow".to_string(), public.clone())]
    );
    assert_eq!(
        pushed(&w, &public),
        [(carol.did.clone(), "New follower".into(), alice.did.clone())]
    );
}
