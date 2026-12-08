//! A private account's followers as Settings and its followers' list
//! draw them, as docs/private.md's "Turning it on" and "Following" have
//! them: `getSpaceSupport` naming its space once Grain reads it, and
//! Grain's moderation account; `getFollowers` of its own marking those
//! approved; a follower removed kept out of its requests; and the log
//! telling whom its space shows to when a block, a takedown or a host
//! changes that from outside it.

use super::{
    Person, World, approve, follow, moderated, profile, q, refresh, requests, start, world,
};
use serde_json::{Value, json};

const SUPPORT: &str = "/xrpc/social.grain.server.getSpaceSupport";
const FOLLOWERS: &str = "/xrpc/social.grain.graph.getFollowers";
const LOG: &str = "/xrpc/social.grain.getLog";
const BLOCK: &str = "social.grain.graph.block";

/// `of`'s followers as `who` sees them: each one's DID and `approved`.
async fn followers(w: &World, who: &Person, of: &Person) -> Vec<(String, Option<bool>)> {
    let out = w
        .ok(who, &format!("{FOLLOWERS}?actor={}", q(&of.did)))
        .await;
    let items = out["items"].as_array().unwrap().iter();
    items
        .map(|i| (i["did"].as_str().unwrap().into(), i["approved"].as_bool()))
        .collect()
}

/// Where `who`'s log is now.
async fn now(w: &World, who: &Person) -> String {
    let out = w.ok(who, LOG).await;
    out["cursor"].as_str().unwrap().to_string()
}

/// `who`'s log past `cursor`, moving `cursor` past it.
async fn told(w: &World, who: &Person, cursor: &mut String) -> Vec<Value> {
    let out = w.ok(who, &format!("{LOG}?cursor={}", q(cursor))).await;
    *cursor = out["cursor"].as_str().unwrap().to_string();
    let logs = out["logs"].as_array().unwrap().iter().cloned();
    logs.map(|mut e| {
        e.as_object_mut().unwrap().remove("rev");
        e
    })
    .collect()
}

/// That `account`'s space changed, as the log says it.
fn changed(account: &Person) -> Value {
    json!({"$type": "social.grain.getLog#logSpace", "did": account.did})
}

#[tokio::test]
async fn space_support_names_the_space_once_read_and_followers_say_who_is_approved() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    // No space yet: none named; and no moderation account in this world.
    let out = w.ok(&alice, SUPPORT).await;
    assert!(out.get("private").is_none(), "{out}");
    assert!(out.get("moderation").is_none(), "{out}");
    // Made before the profile says followers: named all the same, as
    // Settings writes the profile only once it is.
    let space = start(&w, &alice).await;
    let out = w.ok(&alice, SUPPORT).await;
    assert_eq!(out["private"], space.as_str(), "{out}");
    assert!(w.ok(&bob, SUPPORT).await.get("private").is_none());
    profile(&w, &alice, "followers").await;

    // bob approved, carol asking.
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let mut mine = followers(&w, &alice, &alice).await;
    mine.sort();
    let mut want = vec![
        (bob.did.clone(), Some(true)),
        (carol.did.clone(), Some(false)),
    ];
    want.sort();
    assert_eq!(mine, want);
    // Someone else's list of her followers says nothing of it, nor does a
    // public account's of its own.
    let theirs = followers(&w, &bob, &alice).await;
    assert!(theirs.iter().all(|(_, a)| a.is_none()), "{theirs:?}");
    follow(&w, &alice, &bob).await;
    let public = followers(&w, &bob, &bob).await;
    assert_eq!(public, [(alice.did.clone(), None)]);

    // Remove follower: bob out of her member list, and Grain told. His
    // follow stands, but he is no request, and no longer approved.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert_eq!(requests(&w, &alice).await, [carol.did.as_str()]);
    let mine = followers(&w, &alice, &alice).await;
    assert!(mine.contains(&(bob.did.clone(), Some(false))), "{mine:?}");
}

#[tokio::test]
async fn a_block_a_takedown_and_a_host_tell_whom_a_space_showed_to() {
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let out = w.ok(&alice, SUPPORT).await;
    let moderation = w.moderation.as_ref().unwrap();
    assert_eq!(out["moderation"], moderation.did.as_str(), "{out}");
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    assert!(w.index.sees_private(&alice.did, Some(&bob.did)).unwrap());
    let (mut at_alice, mut at_bob) = (now(&w, &alice).await, now(&w, &bob).await);
    let mut at_carol = now(&w, &carol).await;

    // A follow between two accounts with no space logs nothing.
    follow(&w, &carol, &bob).await;
    assert!(told(&w, &carol, &mut at_carol).await.is_empty());

    // alice blocks bob: her space no longer shows to him, and both are
    // told; unblocked, it shows again.
    let block = w.graph(&alice, BLOCK, &bob.did);
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));
    assert!(
        told(&w, &alice, &mut at_alice)
            .await
            .contains(&changed(&alice))
    );
    w.index.delete(&block).unwrap();
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));

    // An admin takes alice down, and puts her back.
    let repo = json!({"$type": "com.atproto.admin.defs#repoRef", "did": alice.did});
    let (status, out) = w.take_down(repo.clone(), true).await;
    assert_eq!(status, 200, "{out}");
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));
    w.take_down(repo, false).await;
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));

    // bob deactivated at his host: his favorites and comments in her
    // space hide, which she is told of.
    w.index
        .set_host_status(&bob.did, Some("deactivated"))
        .unwrap();
    assert!(
        told(&w, &alice, &mut at_alice)
            .await
            .contains(&changed(&alice))
    );
    assert!(told(&w, &carol, &mut at_carol).await.is_empty());
}
