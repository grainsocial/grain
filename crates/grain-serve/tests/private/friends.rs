//! Close friends through grain-serve, against the reference PDS, as
//! docs/close-friends.md has them: an account's `social.grain.closeFriends`
//! space keyed `self` at its own PDS, grain-serve its one reader and each
//! friend a member writing and not reading, as HUD's `members` makes it,
//! then told with `refreshRecords` naming the space. Its list answered to
//! it alone; the stories it shares there shown beside its public ones to
//! it and to those on the list, and to no one else; their favorites and
//! comments there counted, notified and pushed; and the space read, kept,
//! moderated and deleted as a private account's is, by the same code, in
//! tables of its own. Every answer goes through `common`, so
//! `harness/answers.mjs` holds it to its lexicon.

use super::super::chat::with_videos;
use super::super::csam::{gradient, hash_of, quick, scanning};
use super::notices::{changed, notice, now, pushed, reasons, told};
use super::stories::{archive, author, png, private_story, public_story, record, stories, story};
use super::{
    ACCOUNT_PLAN, DELETE_ACCOUNT, GATED, GET_REPORT, GET_STATUS, Kind, Person, RECORD_REF, REFRESH,
    RESOLVE_REPORT, SPACE_REF, STORY, State, World, approve, comment, commit, eventually, favorite,
    follow, keyed, moderated, profile, q, refresh, start, world, write,
};
use grain_serve::classify::Classify;
use grain_serve::flags::CLOSE_FRIENDS;
use grain_serve::index::moderation::NewReport;
use serde_json::{Value, json};
use std::time::Duration;

const KIND: &str = "social.grain.closeFriends";
const FRIENDS: &str = "/xrpc/social.grain.graph.getCloseFriends";
const SUPPORT: &str = "/xrpc/social.grain.server.getSpaceSupport";
const FOLLOWERS: &str = "/xrpc/social.grain.graph.getFollowers";
const FOLLOWING: &str = "/xrpc/social.grain.graph.getFollowing";
const GET_STORY: &str = "/xrpc/social.grain.story.getStory";
const MARK: &str = "/xrpc/social.grain.story.markViewed";
const THREAD: &str = "/xrpc/social.grain.comment.getThread";
const BLOCK: &str = "social.grain.graph.block";
const FAVORITE: &str = "social.grain.favorite";
const COMMENT: &str = "social.grain.comment";

/// `who` puts `friends` on their close friends list, as HUD's `members`
/// does with `start`: their space keyed `self` at their PDS, made if
/// grain-serve holds none, grain-serve a member reading, each friend
/// writing and not reading, and grain-serve told. Its URI.
async fn befriend(w: &World, who: &Person, friends: &[&Person]) -> String {
    let space = format!("at:space/{}/{KIND}/self", who.did);
    let held = w.index.private_space(Kind::CloseFriends, &who.did).unwrap();
    if held.is_none() {
        let policy = json!({"$type": "com.atproto.memberspace.policy", "publishPolicy": true, "publishMembers": true});
        let made = json!({"spaceType": KIND, "skey": "self", "policy": policy});
        let made = w.at_pds(who, "com.atproto.space.createSpace", made).await;
        assert_eq!(made["space"], space);
    }
    let mut members = vec![json!({"did": w.did, "read": true, "write": false})];
    let writing = |did: &str| json!({"did": did, "read": false, "write": true});
    members.extend(friends.iter().map(|f| writing(&f.did)));
    members.extend(w.moderation.iter().map(|m| writing(&m.did)));
    let put = json!({"space": space, "members": members});
    w.at_pds(who, "com.atproto.memberspace.putMembers", put)
        .await;
    refresh(w, who, &space).await;
    space
}

/// `who` takes `friend` off their list, as HUD's `members` does, and
/// grain-serve is told.
async fn unfriend(w: &World, who: &Person, space: &str, friend: &Person) {
    let off = json!({"space": space, "dids": [friend.did]});
    w.at_pds(who, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(w, who, space).await;
}

/// `who`'s close friends as `getCloseFriends` pages them, `limit` at a
/// time: each one's DID.
async fn friends(w: &World, who: &Person, limit: usize) -> Vec<String> {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut path = format!("{FRIENDS}?limit={limit}");
        if let Some(c) = &cursor {
            path.push_str(&format!("&cursor={}", q(c)));
        }
        let out = w.ok(who, &path).await;
        let page = out["friends"].as_array().unwrap();
        assert!(page.len() <= limit, "{out}");
        all.extend(page.iter().map(|f| f["did"].as_str().unwrap().to_string()));
        match out["cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => return all,
        }
    }
}

/// What counts in `who`'s close friends' space as grain-serve keeps it:
/// each record's author and collection, by author, collection and key.
fn counted(w: &World, who: &Person) -> Vec<(String, String)> {
    let held = w.index.private_records(Kind::CloseFriends, &who.did);
    let held = held.unwrap().into_iter();
    held.map(|(did, r)| (did, r.collection)).collect()
}

/// `of`'s followers as `who` lists them: each one's DID, and what its
/// item says of it being on `who`'s close friends list, none where it
/// says nothing.
async fn followers(w: &World, who: &Person, of: &Person) -> Vec<(String, Option<bool>)> {
    let out = w.ok(who, &format!("{FOLLOWERS}?actor={}", of.did)).await;
    let items = out["items"].as_array().unwrap().iter();
    let said = |i: &Value| {
        let did = i["did"].as_str().unwrap().to_string();
        (did, i["viewer"]["closeFriend"].as_bool())
    };
    items.map(said).collect()
}

/// `who` as [`followers`] lists it, saying `friend` of it.
fn on_list(who: &Person, friend: Option<bool>) -> (String, Option<bool>) {
    (who.did.clone(), friend)
}

/// The story `uri` as `who` reads it.
async fn view(w: &World, who: &Person, uri: &str) -> Value {
    let out = w.ok(who, &format!("{GET_STORY}?story={}", q(uri))).await;
    out["story"].clone()
}

/// The comments on `subject` as `who` reads them.
async fn thread(w: &World, who: &Person, subject: &str) -> Value {
    w.ok(who, &format!("{THREAD}?subject={}", q(subject))).await
}

/// The close friends' space `getSpaceSupport` names `who`'s, if it names
/// one.
async fn supported(w: &World, who: &Person) -> Option<String> {
    let out = w.ok(who, SUPPORT).await;
    out["closeFriends"].as_str().map(String::from)
}

#[tokio::test]
async fn a_list_is_its_accounts_alone_and_its_stories_show_to_those_on_it() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    // No space yet: no list, and nothing for the composer to post to.
    assert!(friends(&w, &alice, 50).await.is_empty());
    assert_eq!(supported(&w, &alice).await, None);
    let space = befriend(&w, &alice, &[&bob, &dave]).await;

    // The list is hers alone, by DID, paged; Grain no person on it.
    let mut both = vec![bob.did.clone(), dave.did.clone()];
    both.sort();
    assert_eq!(friends(&w, &alice, 50).await, both);
    assert_eq!(friends(&w, &alice, 1).await, both);
    assert!(friends(&w, &bob, 50).await.is_empty());
    assert_eq!(w.anyone(FRIENDS).await.0, 401);
    let held = w.index.private_space(Kind::CloseFriends, &alice.did);
    let held = held.unwrap().expect("learnt of");
    assert!(held.published && held.refused_at.is_none(), "{held:?}");
    assert_eq!(held.members.len(), 3, "{held:?}");
    assert_eq!(supported(&w, &alice).await.as_deref(), Some(space.as_str()));
    assert_eq!(supported(&w, &bob).await, None);
    // No private account for it: neither needs the other.
    assert!(!w.index.is_private(&alice.did).unwrap());
    let private = w.index.private_space(Kind::Private, &alice.did).unwrap();
    assert_eq!(private, None);

    // Who is on her list is told to her alone, among her followers: bob
    // and dave, and of carol, on no list, nothing. dave, reading the same
    // followers, is told nothing, nor is bob of her, whom he follows.
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    let daves = follow(&w, &dave, &alice).await;
    let listed = followers(&w, &alice, &alice).await;
    assert!(listed.contains(&on_list(&bob, Some(true))), "{listed:?}");
    assert!(listed.contains(&on_list(&dave, Some(true))), "{listed:?}");
    assert!(listed.contains(&on_list(&carol, None)), "{listed:?}");
    let listed = followers(&w, &dave, &alice).await;
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert!(
        listed.iter().all(|(_, friend)| friend.is_none()),
        "{listed:?}"
    );
    let following = format!("{FOLLOWING}?actor={}", bob.did);
    let his = w.ok(&bob, &following).await;
    assert_eq!(his["items"][0]["did"], alice.did, "{his}");
    assert!(his["items"][0]["viewer"]["closeFriend"].is_null(), "{his}");

    // A story she shares with them, between a public one and one expired.
    let media = w.upload(&alice, png(), "image/png").await;
    let expired = private_story(&w, &alice, &space, &media, 2 * 24 * 60 * 60).await;
    let old = public_story(&w, &alice, 3 * 60 * 60);
    let mid = private_story(&w, &alice, &space, &media, 2 * 60 * 60).await;
    assert!(mid.starts_with(&format!("{space}/{}/{STORY}/", alice.did)));
    let both = [old.clone(), mid.clone()];
    for who in [&alice, &bob, &dave] {
        assert_eq!(stories(&w, Some(who), &alice).await, both);
        let alone = story(&w, Some(who), &mid).await;
        assert_eq!(alone.as_deref(), Some(mid.as_str()));
    }
    for who in [Some(&carol), None] {
        assert_eq!(stories(&w, who, &alice).await, [old.as_str()]);
        assert_eq!(story(&w, who, &mid).await, None);
    }
    // Named by its close friends' space, never as a private account's,
    // its picture at a URL signed for it, which draws it.
    let seen = view(&w, &bob, &mid).await;
    assert_eq!(seen["closeFriendsSpace"], space.as_str());
    assert!(seen.get("space").is_none(), "{seen}");
    assert_eq!(seen["creator"]["did"], alice.did);
    let thumb = seen["thumb"].as_str().unwrap();
    assert!(thumb.contains("/friends/"), "{thumb}");
    let picture = &thumb[thumb.find("/group-picture/").unwrap()..];
    let (status, _, body) = w.served.fetch(picture, &[]).await;
    assert_eq!((status, body), (200, Some(png())));

    // The archive, the latest first, by one cursor across both.
    let every = [mid.clone(), old.clone(), expired.clone()];
    for limit in [1, 2, 10] {
        assert_eq!(archive(&w, &bob, &alice, limit).await, every, "{limit}");
    }
    assert_eq!(archive(&w, &carol, &alice, 1).await, [old.as_str()]);

    // The tray: her ring is close friends' to those on her list, while
    // the story they have not watched is one, or they have watched all.
    let theirs = author(&w, Some(&bob), &alice).await.expect("alice");
    let counts = |a: &Value| (a["storyCount"].as_i64(), a["unviewedCount"].as_i64());
    assert_eq!(counts(&theirs), (Some(2), Some(2)));
    assert_eq!(theirs["closeFriends"], true, "{theirs}");
    // Her face says the same, wherever it is drawn.
    let face = json!({ "count": 2, "unviewedCount": 2, "closeFriends": true });
    assert_eq!(theirs["profile"]["stories"], face);
    let hers = author(&w, Some(&carol), &alice).await.expect("alice");
    assert_eq!(hers["storyCount"], 1);
    assert!(hers.get("closeFriends").is_none(), "{hers}");
    let face = json!({ "count": 1, "unviewedCount": 1 });
    assert_eq!(hers["profile"]["stories"], face);
    let anyone = author(&w, None, &alice).await.expect("alice");
    assert!(anyone.get("closeFriends").is_none(), "{anyone}");
    // On her list but not following her, dave has her in no tray, though
    // her stories still open to him.
    w.index.delete(&daves).unwrap();
    assert!(author(&w, Some(&dave), &alice).await.is_none());
    assert_eq!(stories(&w, Some(&dave), &alice).await, both);
    // And her face rings to him all the same, out of his tray.
    let face = view(&w, &dave, &mid).await["creator"]["stories"].clone();
    assert_eq!(face["count"], 2, "{face}");
    assert_eq!(face["closeFriends"], true, "{face}");
    follow(&w, &dave, &alice).await;
    assert!(author(&w, Some(&dave), &alice).await.is_some());
    let (status, out) = w.post(&bob, MARK, json!({"stories": [mid]})).await;
    assert_eq!(status, 200, "{out}");
    let theirs = author(&w, Some(&bob), &alice).await.unwrap();
    assert_eq!(theirs["unviewedCount"], 1);
    assert!(theirs.get("closeFriends").is_none(), "the public one left");
    assert_eq!(view(&w, &bob, &mid).await["viewer"]["viewed"], true);
    let (status, _) = w.post(&bob, MARK, json!({"stories": [old]})).await;
    assert_eq!(status, 200);
    let theirs = author(&w, Some(&bob), &alice).await.unwrap();
    assert_eq!(theirs["unviewedCount"], 0);
    assert_eq!(theirs["closeFriends"], true, "{theirs}");
    // carol's marking it, who does not see it, keeps nothing.
    let (status, _) = w.post(&carol, MARK, json!({"stories": [mid]})).await;
    assert_eq!(status, 200);
    let kept = w.index.read(|db| {
        let sql = "SELECT count(*) FROM story_view WHERE did = ?1 AND subject = ?2";
        db.query_row(sql, [&carol.did, &mid], |r| r.get::<_, i64>(0))
    });
    assert_eq!(kept.unwrap(), 0);

    // bob favorites it and comments on it, in her space, from his repo
    // there; carol, on no list, writes there too, and counts for nothing.
    let mut at_bob = now(&w, &bob).await;
    let mut at_carol = now(&w, &carol).await;
    let faved = write(&w, &bob, &space, FAVORITE, favorite(&mid)).await;
    let said = write(&w, &bob, &space, COMMENT, comment(&mid, "lovely")).await;
    let (status, out) = w.post(&bob, REFRESH, json!({"uris": [faved, said]})).await;
    assert_eq!(status, 200, "{out}");
    let carols = write(&w, &carol, &space, FAVORITE, favorite(&mid)).await;
    refresh(&w, &carol, &carols).await;
    let mut found = counted(&w, &alice);
    found.sort();
    let mut want = vec![
        (alice.did.clone(), STORY.to_string()),
        (alice.did.clone(), STORY.to_string()),
        (bob.did.clone(), COMMENT.to_string()),
        (bob.did.clone(), FAVORITE.to_string()),
    ];
    want.sort();
    assert_eq!(found, want);
    let seen = view(&w, &bob, &mid).await;
    assert_eq!(seen["viewer"]["fav"], faved);
    assert_eq!(seen["commentCount"], 1);
    assert_eq!(seen["latestComment"]["uri"], said);
    assert_eq!(seen["latestComment"]["closeFriendsSpace"], space.as_str());
    assert!(seen["latestComment"].get("space").is_none(), "{seen}");
    let hers = view(&w, &alice, &mid).await;
    assert!(hers["viewer"]["fav"].is_null(), "{hers}");
    // Its thread, to those who see it, saying where a new comment goes.
    let read = thread(&w, &dave, &mid).await;
    assert_eq!(read["totalCount"], 1, "{read}");
    assert_eq!(read["closeFriendsSpace"], space.as_str());
    assert!(read.get("space").is_none(), "{read}");
    assert_eq!(read["comments"][0]["uri"], said);
    assert_eq!(read["comments"][0]["text"], "lovely");
    assert_eq!(read["comments"][0]["closeFriendsSpace"], space.as_str());
    let read = thread(&w, &carol, &mid).await;
    assert_eq!(read["comments"], json!([]), "{read}");

    // They notify her as a public story's would, by their `at:space/`
    // URIs, and are pushed, once; her reply notifies bob. The log tells
    // those the space shows to that it changed, and carol nothing.
    let listed = reasons(&w, &alice).await;
    for told in [("story-favorite", &faved), ("story-comment", &said)] {
        let told = (told.0.to_string(), told.1.clone());
        assert!(listed.contains(&told), "{listed:?}");
    }
    let item = notice(&w, &alice, &said).await.unwrap();
    assert_eq!(item["storyUri"], mid);
    assert_eq!(item["commentText"], "lovely");
    assert_eq!(item["closeFriendsSpace"], space.as_str());
    assert!(item.get("space").is_none(), "{item}");
    let thumb = item["storyThumb"].as_str().unwrap();
    assert!(thumb.contains("/friends/"), "{thumb}");
    let pushes = pushed(&w, &faved);
    assert_eq!(pushes.len(), 1, "{pushes:?}");
    assert_eq!((&pushes[0].0, &pushes[0].2), (&alice.did, &mid));
    assert!(pushed(&w, &faved).is_empty(), "once");
    let mut reply = comment(&mid, "thank you");
    reply["replyTo"] = said.as_str().into();
    let replied = write(&w, &alice, &space, COMMENT, reply).await;
    refresh(&w, &alice, &replied).await;
    let listed = reasons(&w, &bob).await;
    assert!(
        listed.contains(&("reply".into(), replied.clone())),
        "{listed:?}"
    );
    assert!(told(&w, &bob, &mut at_bob).await.contains(&changed(&alice)));
    assert!(told(&w, &carol, &mut at_carol).await.is_empty());

    // dave's favorite, which grain-serve hears of from her PDS, with no
    // refreshRecords.
    write(&w, &dave, &space, FAVORITE, favorite(&mid)).await;
    eventually("dave's favorite, as notified", async || {
        counted(&w, &alice).iter().any(|(did, _)| *did == dave.did)
    })
    .await;

    // A block either way hides it at once: of her stories, the public
    // one alone is left him, as a block leaves it.
    for (by, of) in [(&alice, &bob), (&bob, &alice)] {
        let block = w.graph(by, BLOCK, &of.did);
        assert_eq!(story(&w, Some(&bob), &mid).await, None);
        assert_eq!(stories(&w, Some(&bob), &alice).await, [old.as_str()]);
        let listed = followers(&w, &alice, &alice).await;
        assert!(listed.iter().all(|(did, _)| *did != bob.did), "{listed:?}");
        w.index.delete(&block).unwrap();
        assert!(story(&w, Some(&bob), &mid).await.is_some());
    }

    // Taken off her list, bob sees it no more, what he wrote there counts
    // no more, and nothing is kept of it as a follower's removal is.
    unfriend(&w, &alice, &space, &bob).await;
    assert_eq!(friends(&w, &alice, 50).await, [dave.did.as_str()]);
    assert_eq!(stories(&w, Some(&bob), &alice).await, [old.as_str()]);
    assert_eq!(story(&w, Some(&bob), &mid).await, None);
    assert!(counted(&w, &alice).iter().all(|(did, _)| *did != bob.did));
    assert_eq!(thread(&w, &dave, &mid).await["totalCount"], 0);
    let listed = followers(&w, &alice, &alice).await;
    assert!(listed.contains(&on_list(&bob, None)), "{listed:?}");
    assert!(listed.contains(&on_list(&dave, Some(true))), "{listed:?}");
    let denied: i64 = w.index.read(|db| {
        let sql = "SELECT count(*) FROM follow_denied WHERE did = ?1";
        db.query_row(sql, [&alice.did], |r| r.get(0)).unwrap()
    });
    assert_eq!(denied, 0);

    // Read again whole, as every hour, and anew, as after she moved: the
    // same.
    let before = counted(&w, &alice);
    grain_serve::private::sync::all(&w.app).await;
    assert_eq!(w.index.private_authority_moved(&alice.did).unwrap(), 1);
    grain_serve::private::sync::anew(&w.app).await;
    let anew = w.index.private_spaces_anew(Kind::CloseFriends).unwrap();
    assert!(anew.is_empty());
    assert_eq!(counted(&w, &alice), before);
    assert_eq!(stories(&w, Some(&dave), &alice).await, both);

    // Behind the flag, off for her: her list and its stories show to no
    // one, herself among them, and the composer is offered no space; on
    // for her, as before.
    w.index.gate(&GATED).unwrap();
    assert_eq!(stories(&w, Some(&dave), &alice).await, [old.as_str()]);
    assert_eq!(story(&w, Some(&alice), &mid).await, None);
    assert!(friends(&w, &alice, 50).await.is_empty());
    assert_eq!(supported(&w, &alice).await, None);
    let tray = author(&w, Some(&dave), &alice).await.unwrap();
    assert!(tray.get("closeFriends").is_none(), "{tray}");
    let listed = followers(&w, &alice, &alice).await;
    assert!(listed.contains(&on_list(&dave, None)), "{listed:?}");
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(CLOSE_FRIENDS, on)]).unwrap();
    assert_eq!(stories(&w, Some(&dave), &alice).await, both);
    assert_eq!(supported(&w, &alice).await.as_deref(), Some(space.as_str()));
    assert_eq!(friends(&w, &alice, 50).await, [dave.did.as_str()]);

    // Her list emptied, the composer is offered no space, as before her
    // first friend; what she shared there is still hers to see.
    unfriend(&w, &alice, &space, &dave).await;
    assert!(friends(&w, &alice, 50).await.is_empty());
    assert_eq!(supported(&w, &alice).await, None);
    assert!(story(&w, Some(&alice), &mid).await.is_some());
}

#[tokio::test]
async fn a_private_accounts_close_friends_are_among_the_followers_it_approved() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let private = start(&w, &alice).await;
    let space = befriend(&w, &alice, &[&bob, &carol]).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let hers = private_story(&w, &alice, &private, &media, 60 * 60).await;
    let theirs = private_story(&w, &alice, &space, &media, 30 * 60).await;
    let both = [hers.clone(), theirs.clone()];
    assert_eq!(stories(&w, Some(&alice), &alice).await, both);

    // On her list, but no follower she approved: neither shows.
    assert!(stories(&w, Some(&bob), &alice).await.is_empty());
    assert_eq!(story(&w, Some(&bob), &theirs).await, None);
    // Approved, he sees both, each named by its own space; dave, approved
    // and on no list, what her followers see; carol, on the list and only
    // asking to follow, nothing.
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &private, &bob).await;
    follow(&w, &dave, &alice).await;
    approve(&w, &alice, &private, &dave).await;
    follow(&w, &carol, &alice).await;
    assert_eq!(stories(&w, Some(&bob), &alice).await, both);
    assert_eq!(stories(&w, Some(&dave), &alice).await, [hers.as_str()]);
    assert!(stories(&w, Some(&carol), &alice).await.is_empty());
    let seen = view(&w, &bob, &hers).await;
    assert_eq!(seen["space"], private.as_str());
    assert!(seen.get("closeFriendsSpace").is_none(), "{seen}");
    let seen = view(&w, &bob, &theirs).await;
    assert_eq!(seen["closeFriendsSpace"], space.as_str());
    assert!(seen.get("space").is_none(), "{seen}");
    let tray = author(&w, Some(&bob), &alice).await.expect("alice");
    assert_eq!(tray["storyCount"], 2);
    assert_eq!(tray["closeFriends"], true);
    let tray = author(&w, Some(&dave), &alice).await.expect("alice");
    assert_eq!(tray["storyCount"], 1);
    assert!(tray.get("closeFriends").is_none(), "{tray}");

    // A comment in each space stays in it: her followers' story's thread
    // names her private account's space, her close friends' theirs.
    let said = write(&w, &bob, &private, COMMENT, comment(&hers, "to all")).await;
    let among = write(&w, &bob, &space, COMMENT, comment(&theirs, "to us")).await;
    let (status, out) = w.post(&bob, REFRESH, json!({"uris": [said, among]})).await;
    assert_eq!(status, 200, "{out}");
    let read = thread(&w, &dave, &hers).await;
    assert_eq!(read["space"], private.as_str(), "{read}");
    assert_eq!(read["comments"][0]["uri"], said);
    assert_eq!(read["comments"][0]["space"], private.as_str());
    let read = thread(&w, &dave, &theirs).await;
    assert_eq!(read["comments"], json!([]), "{read}");
    let read = thread(&w, &bob, &theirs).await;
    assert_eq!(read["comments"][0]["uri"], among);
    // One naming a story of the other space counts in neither.
    let crossed = write(&w, &bob, &space, FAVORITE, favorite(&hers)).await;
    refresh(&w, &bob, &crossed).await;
    assert!(view(&w, &bob, &hers).await["viewer"]["fav"].is_null());

    // Each space is read and forgotten apart: her account public again,
    // her list alone decides, and her private account's stories show to
    // no one.
    profile(&w, &alice, "public").await;
    assert_eq!(stories(&w, Some(&carol), &alice).await, [theirs.as_str()]);
    assert_eq!(stories(&w, Some(&dave), &alice).await.len(), 0);
    assert!(w.index.forget_private(Kind::Private, &alice.did).unwrap());
    assert_eq!(stories(&w, Some(&bob), &alice).await, [theirs.as_str()]);
    let held = w.index.private_space(Kind::CloseFriends, &alice.did);
    assert!(held.unwrap().is_some());
}

/// `who`'s Grain profile named `name`, at their PDS, grain-serve told of
/// it as the clients tell it.
async fn named(w: &World, who: &Person, name: &str) {
    let record = json!({"$type": "social.grain.actor.profile", "displayName": name});
    let put = json!({"repo": who.did, "collection": "social.grain.actor.profile", "rkey": "self", "record": record});
    let made = w.at_pds(who, "com.atproto.repo.putRecord", put).await;
    refresh(w, who, made["uri"].as_str().unwrap()).await;
}

/// `getCloseFriends` searched by `who` for `words`: the friends it lists,
/// and each account it finds with whether it is on the list, sorted.
async fn search(w: &World, who: &Person, words: &str) -> (Vec<String>, Vec<(String, bool)>) {
    let out = w.ok(who, &format!("{FRIENDS}?q={}", q(words))).await;
    let did = |v: &Value| v["did"].as_str().unwrap().to_string();
    let friends = out["friends"].as_array().unwrap().iter().map(did).collect();
    let matches = out["matches"].as_array().unwrap().iter();
    let mut found: Vec<(String, bool)> = matches
        .map(|m| (did(m), m["viewer"]["closeFriend"] == true))
        .collect();
    found.sort();
    (friends, found)
}

#[tokio::test]
async fn a_search_finds_whom_to_add_and_whom_the_list_holds() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    for (who, name) in [
        (&alice, "Alice Avery"),
        (&bob, "Wren Bishop"),
        (&carol, "Wren Cole"),
        (&dave, "Wren Drake"),
    ] {
        named(&w, who, name).await;
    }
    befriend(&w, &alice, &[&bob]).await;
    w.graph(&dave, BLOCK, &alice.did);

    // Unsearched, the list alone, as before.
    let out = w.ok(&alice, FRIENDS).await;
    assert!(out.get("matches").is_none(), "{out}");

    // "wren" finds bob, on her list, and carol, to add; dave, who blocks
    // her, is not found; her list is as it was.
    let mut expected = vec![(bob.did.clone(), true), (carol.did.clone(), false)];
    expected.sort();
    assert_eq!(
        search(&w, &alice, "wren").await,
        (vec![bob.did.clone()], expected)
    );
    // Her own name finds no one to add.
    assert_eq!(
        search(&w, &alice, "avery").await,
        (vec![bob.did.clone()], vec![])
    );
    // Words of nothing to match find no one.
    assert_eq!(
        search(&w, &alice, "...").await,
        (vec![bob.did.clone()], vec![])
    );
    // Carol, who keeps no list, may search whom to add before her first.
    let found = search(&w, &carol, "bishop").await;
    assert_eq!(found, (vec![], vec![(bob.did.clone(), false)]));

    // Behind the flag, off for her: nothing found, nothing listed.
    w.index.gate(&GATED).unwrap();
    assert_eq!(search(&w, &alice, "wren").await, (vec![], vec![]));
}

#[tokio::test]
async fn close_friends_records_are_reported_taken_down_and_planned_for_deletion() {
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let (moderation, admin) = (w.moderation.as_ref().unwrap(), w.admin.as_ref().unwrap());
    // Grain's moderation account writes its labels there, a member as a
    // friend is, and no friend.
    let space = befriend(&w, &alice, &[&bob]).await;
    assert_eq!(friends(&w, &alice, 50).await, [bob.did.as_str()]);
    let media = w.upload(&alice, png(), "image/png").await;
    let mine = private_story(&w, &alice, &space, &media, 60).await;
    let rkey = mine.rsplit('/').next().unwrap();
    let said = write(&w, &bob, &space, COMMENT, comment(&mine, "rude")).await;
    let faved = write(&w, &bob, &space, FAVORITE, favorite(&mine)).await;
    let (status, out) = w.post(&bob, REFRESH, json!({"uris": [said, faved]})).await;
    assert_eq!(status, 200, "{out}");
    let sees = async |who: &Person| story(&w, Some(who), &mine).await.is_some();
    assert!(sees(&bob).await);

    // bob reports her story, by its `at:space/` URI: kept with the record
    // as Grain holds it. carol, whom it does not show to, reports nothing.
    let held = w
        .index
        .private_held(Kind::CloseFriends, &alice.did, &alice.did, STORY, rkey);
    let reported = json!({"$type": RECORD_REF, "uri": mine, "cid": held.unwrap().unwrap().cid});
    let (status, filed) = w.report(&bob, &reported).await;
    assert_eq!(status, 200, "{filed}");
    assert_eq!(filed["subject"], reported);
    let path = format!("{GET_REPORT}?id={}", filed["id"]);
    let report = w.ok(admin, &path).await["report"].clone();
    assert_eq!(report["subject"], mine);
    assert_eq!(report["subjectDid"], alice.did);
    assert_eq!(report["records"][0]["uri"], mine);
    assert_eq!(report["records"][0]["reported"], true);
    let (status, refused) = w.report(&carol, &reported).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordNotFound"))
    );

    // An admin takes the story down, then bob's records there, then the
    // space whole: each hidden at once, said so, and put back.
    let status_of = |uri: &str| format!("{GET_STATUS}?uri={}", q(uri));
    let story_ref = json!({"$type": RECORD_REF, "uri": mine});
    let (status, out) = w.take_down(story_ref.clone(), true).await;
    assert_eq!((status, &out["takedown"]["applied"]), (200, &json!(true)));
    assert!(!sees(&bob).await && !sees(&alice).await);
    let found = w.ok(admin, &status_of(&mine)).await;
    assert_eq!(found["subject"]["$type"], RECORD_REF);
    assert_eq!(found["takedown"]["applied"], true);
    w.take_down(story_ref, false).await;
    assert!(sees(&bob).await);
    let bobs = json!({"$type": SPACE_REF, "space": space, "author": bob.did});
    w.take_down(bobs.clone(), true).await;
    assert_eq!(view(&w, &alice, &mine).await["commentCount"], 0);
    w.take_down(bobs, false).await;
    assert_eq!(view(&w, &alice, &mine).await["commentCount"], 1);
    let whole = json!({"$type": SPACE_REF, "space": space});
    w.take_down(whole.clone(), true).await;
    assert!(!sees(&bob).await);
    let found = w.ok(admin, &status_of(&space)).await;
    assert_eq!(found["subject"], whole);
    assert_eq!(found["takedown"]["applied"], true);
    // A takedown there says nothing of a private account's space of hers.
    let private = space.replace(KIND, "social.grain.actor.private");
    let found = w.ok(admin, &status_of(&private)).await;
    assert_eq!(found["takedown"]["applied"], false);
    w.take_down(whole, false).await;
    assert!(sees(&bob).await);

    // A `!takedown` label of Grain's moderation account in its repo there
    // hides what it names, read with the space; deleted, it stands no more.
    let label = json!({"$type": "com.atproto.label.record", "uri": mine, "val": "!takedown", "cts": grain::keys::now_iso()});
    let put = json!({"space": space, "repo": moderation.did, "collection": "com.atproto.label.record", "record": label, "validate": false});
    let labeled = w
        .at_pds(moderation, "com.atproto.space.createRecord", put)
        .await;
    grain_serve::private::sync::all(&w.app).await;
    assert!(!sees(&bob).await);
    let key = labeled["uri"].as_str().unwrap().rsplit('/').next().unwrap();
    let gone = json!({"space": space, "repo": moderation.did, "collection": "com.atproto.label.record", "rkey": key});
    w.at_pds(moderation, "com.atproto.space.deleteRecord", gone)
        .await;
    grain_serve::private::sync::all(&w.app).await;
    assert!(sees(&bob).await);

    // What each holds there is planned for deletion: bob's favorite and
    // comment in her space, by its name, and her story in her own.
    let (status, refused) = w.post(&bob, DELETE_ACCOUNT, json!({"did": bob.did})).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordsRemain"))
    );
    let plan = w.ok(&bob, ACCOUNT_PLAN).await;
    assert_eq!(plan["space"], space.as_str(), "{plan}");
    let key = |uri: &str| uri.rsplit('/').next().unwrap().to_string();
    let want = [
        (FAVORITE.to_string(), key(&faved)),
        (COMMENT.to_string(), key(&said)),
    ];
    assert_eq!(keyed(&plan), want);
    commit(&w, &bob, &plan).await;
    assert!(!w.index.holds_private_of(&bob.did).unwrap());
    assert!(w.ok(&bob, ACCOUNT_PLAN).await.get("space").is_none());
    let plan = w.ok(&alice, ACCOUNT_PLAN).await;
    assert_eq!(plan["space"], space.as_str(), "{plan}");
    assert_eq!(keyed(&plan), [(STORY.to_string(), rkey.to_string())]);

    // Resolving bob's report takes her story down, in her space alone,
    // by no label anyone may query.
    let resolve = json!({"id": filed["id"], "action": "resolve"});
    let (status, out) = w.post(admin, RESOLVE_REPORT, resolve).await;
    assert_eq!(status, 200, "{out}");
    let taken = w
        .index
        .private_taken_down(Kind::CloseFriends, &alice.did, &mine);
    assert!(taken.unwrap());
    assert!(!sees(&alice).await);
    let labels = w
        .served
        .get("/xrpc/com.atproto.label.queryLabels?uriPatterns=*")
        .await
        .1;
    assert_eq!(labels["labels"], json!([]), "{labels}");
}

#[tokio::test]
async fn a_close_friends_story_matching_known_csam_is_held_in_its_space() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let (alice, bob) = (w.person().await, w.person().await);
    let space = befriend(&w, &alice, &[&bob]).await;
    let picture = gradient(64, 48, 20);
    stand.list(&hash_of(&picture), "csam", "exact");
    let media = w.upload(&alice, picture.clone(), "image/png").await;
    let made = private_story(&w, &alice, &space, &media, 60).await;
    let held = async || {
        w.index.read(|db| {
            let sql = "SELECT count(*) FROM report WHERE subject_uri = ?1 AND hold = 1";
            db.query_row(sql, [&made], |r| r.get::<_, i64>(0)).unwrap() == 1
        })
    };
    eventually("held", held).await;
    // Read from her space as Grain, and only its hash sent; out of view
    // there, to her too.
    assert_eq!(stand.hashes(), [hash_of(&picture)]);
    assert_eq!(story(&w, Some(&alice), &made).await, None);
    assert_eq!(story(&w, Some(&bob), &made).await, None);
}

#[tokio::test]
async fn a_classifiers_report_of_a_close_friends_story_shows_its_picture_to_admins() {
    let w = moderated().await;
    let (alice, bob) = (w.person().await, w.person().await);
    let admin = w.admin.as_ref().unwrap();
    let space = befriend(&w, &alice, &[&bob]).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let made = private_story(&w, &alice, &space, &media, 60).await;
    // Filed as story-nsfw files one, keeping no record of it: its picture
    // is the story's as the index holds it, at a URL signed for a while.
    let now = grain::keys::now_iso();
    let new = NewReport {
        subject: &made,
        subject_did: &alice.did,
        label: "nudity",
        reason_type: None,
        reason: Some("story-nsfw: nudity 0.70"),
        reported_by: &w.did,
        created_at: &now,
    };
    let filed = w.index.file_report(&new).unwrap().id;
    let listed = w
        .ok(admin, "/xrpc/social.grain.admin.listReports?limit=100")
        .await;
    let reports = listed["reports"].as_array().unwrap();
    let report = reports.iter().find(|r| r["id"] == filed).unwrap();
    assert_eq!(report["pictures"][0]["uri"], made.as_str(), "{report}");
    assert!(report.get("subjectGone").is_none(), "{report}");
    let thumb = report["pictures"][0]["thumb"].as_str().unwrap();
    assert!(thumb.contains("/friends/"), "{thumb}");
    let picture = &thumb[thumb.find("/group-picture/").unwrap()..];
    let (status, _, body) = w.served.fetch(picture, &[]).await;
    assert_eq!((status, body), (200, Some(png())));
}

#[tokio::test]
async fn a_close_friends_story_is_held_while_scored_and_labeled_by_grain_alone() {
    let w = world().await;
    let (fake, clef) = crate::common::clef::clef().await;
    fake.scores(0.1);
    fake.score("sexual", 0.9);
    fake.slow(Duration::from_millis(300));
    let classify = Classify {
        app: w.app.clone(),
        clef: Some(clef),
        timing: grain_serve::classify::Timing {
            hold: Duration::from_secs(10),
            ..crate::classify::quick()
        },
        sweep: 0,
    };
    assert!(classify.start());
    let (alice, bob) = (w.person().await, w.person().await);
    let space = befriend(&w, &alice, &[&bob]).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let made = private_story(&w, &alice, &space, &media, 0).await;
    // While Clef answers, she sees it, her friend does not.
    assert!(story(&w, Some(&alice), &made).await.is_some());
    assert!(stories(&w, Some(&bob), &alice).await.is_empty());
    let scored = async || {
        w.index
            .classification("story-nsfw", &made)
            .unwrap()
            .is_some()
    };
    eventually("scored", scored).await;
    // Labeled by Grain, in no label anyone may query: hidden from bob,
    // adult content off, and carried on it to her.
    assert!(w.index.labels(&made).unwrap().is_empty());
    assert!(stories(&w, Some(&bob), &alice).await.is_empty());
    let seen = view(&w, &alice, &made).await;
    assert_eq!(seen["labels"][0]["val"], "sexual", "{seen}");
    assert_eq!(seen["labels"][0]["src"], w.did);
}

#[tokio::test]
async fn a_close_friends_story_s_clip_plays_from_its_space_to_those_on_the_list() {
    let bunny = crate::bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let space = befriend(&w, &alice, &[&bob]).await;
    let mut mp4 = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    mp4.extend((0..2048u32).map(|n| (n * 7) as u8));
    let cover = w.upload(&alice, png(), "image/png").await;
    let file = w.upload(&alice, mp4.clone(), "video/mp4").await;
    let mut made = record(&cover, 60);
    made["video"] = json!({"file": file, "duration": 8000});
    crate::bunny::checked(&w.index, &made);
    let mine = write(&w, &alice, &space, STORY, made).await;
    refresh(&w, &alice, &mine).await;
    // Read from her space, as grain-serve, its reader, and given to Bunny.
    bunny.until("made", |b| b.made().len() == 1).await;
    let (guid, title) = bunny.made()[0].clone();
    assert_eq!(title, mine);
    bunny
        .until("uploaded", |b| b.uploaded(&guid).is_some())
        .await;
    assert_eq!(bunny.uploaded(&guid).unwrap(), mp4);
    // Until Bunny plays it, bob is given the clip as grain-serve streams
    // it from the space, at a URL signed for her close friends' story.
    let seen = view(&w, &bob, &mine).await;
    let file = seen["video"]["file"].as_str().unwrap();
    let rkey = mine.rsplit('/').next().unwrap();
    let signed = format!("/story-clip/friends/{}/{rkey}/", alice.did);
    assert!(file.contains(&signed), "{file}");
    let clip = &file[file.find("/story-clip/").unwrap()..];
    let (status, headers, body) = w.served.fetch(clip, &[]).await;
    assert_eq!((status, body), (200, Some(mp4)));
    let cache = headers["cache-control"].to_str().unwrap();
    assert!(cache.starts_with("private, max-age="), "{cache}");
    let private = clip.replace("/story-clip/friends/", "/story-clip/private/");
    assert_eq!(w.served.fetch(&private, &[]).await.0, 404);
    assert_eq!(story(&w, Some(&carol), &mine).await, None);
    // Her list forgotten, its clip plays no more, and Bunny's is deleted.
    assert!(
        w.index
            .forget_private(Kind::CloseFriends, &alice.did)
            .unwrap()
    );
    assert_eq!(w.served.fetch(clip, &[]).await.0, 404);
    bunny
        .until("deleted", |b| b.deleted() == [guid.clone()])
        .await;
}

const STORY_REPLY: &str = "/xrpc/social.grain.chat.getStoryReply";
const MESSAGES: &str = "/xrpc/social.grain.chat.getMessages";
const MESSAGE: &str = "social.grain.chat.message";

/// What `getStoryReply` answers `who` replying to the story `uri`.
async fn reply_to(w: &World, who: &Person, uri: &str) -> Value {
    w.ok(who, &format!("{STORY_REPLY}?story={}", q(uri))).await
}

/// The story `getStoryReply` answers `who` replying to `uri`, if it
/// answers one: its URI.
async fn replying(w: &World, who: &Person, uri: &str) -> Option<String> {
    let out = reply_to(w, who, uri).await;
    out["story"]["uri"].as_str().map(String::from)
}

/// A message replying to the story `uri`, saying `text`.
fn reply(uri: &str, text: &str) -> Value {
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    let embed = json!({"$type": "social.grain.chat.message#story", "uri": uri, "cid": cid});
    json!({"$type": MESSAGE, "text": text, "embed": embed, "createdAt": grain::keys::now_iso()})
}

/// The stories the messages of `convo` reply to as `who` reads them, the
/// newest first: each the story's URI, and whether it shows to them.
async fn replied(w: &World, who: &Person, convo: &str) -> Vec<(String, bool)> {
    let out = w.ok(who, &format!("{MESSAGES}?convo={}", q(convo))).await;
    let messages = out["messages"].as_array().unwrap().iter();
    let stories =
        messages.filter(|m| m["embed"]["$type"] == "social.grain.chat.defs#storyEmbedView");
    stories
        .map(|m| {
            let embed = &m["embed"];
            let shown = embed.get("story").is_some();
            if shown {
                assert_eq!(embed["story"]["uri"], embed["uri"], "{embed}");
            }
            (embed["uri"].as_str().unwrap().to_string(), shown)
        })
        .collect()
}

#[tokio::test]
async fn a_reply_to_a_story_shows_it_to_whom_it_still_shows() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    w.takes(&alice, "all").await;
    let space = befriend(&w, &alice, &[&bob]).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let friends_only = private_story(&w, &alice, &space, &media, 60 * 60).await;
    let public = public_story(&w, &alice, 60 * 60);
    let expired = public_story(&w, &alice, 2 * 24 * 60 * 60);

    // What bob may reply to, as Reply opens it: alice's stories that stand
    // and show to him; never one expired, nor to carol, on no list, alice's
    // close friends' one, nor alice her own. Each says whether they may
    // message alice, as availability does; what names no story is refused.
    let replies = |uri: &str| Some(uri.to_string());
    assert_eq!(
        replying(&w, &bob, &friends_only).await,
        replies(&friends_only)
    );
    assert_eq!(replying(&w, &bob, &public).await, replies(&public));
    assert_eq!(replying(&w, &carol, &public).await, replies(&public));
    assert_eq!(replying(&w, &carol, &friends_only).await, None);
    assert_eq!(replying(&w, &bob, &expired).await, None);
    let own = reply_to(&w, &alice, &public).await;
    assert!(own.get("story").is_none(), "{own}");
    assert_eq!(
        (&own["canChat"], &own["reason"]),
        (&json!(false), &json!("self"))
    );
    let to_alice = reply_to(&w, &bob, &public).await;
    assert_eq!(to_alice["canChat"], true, "{to_alice}");
    assert_eq!(to_alice["author"], alice.did.as_str());
    assert!(to_alice.get("convo").is_none(), "{to_alice}");
    let gallery = format!(
        "at://{}/social.grain.gallery/{}",
        alice.did,
        grain::keys::tid()
    );
    let unknown = "at://nobody.test/social.grain.story/3l2fhtq5xwk2a".to_string();
    for wrong in [gallery, unknown] {
        let path = format!("{STORY_REPLY}?story={}", q(&wrong));
        assert_eq!(w.get(&bob, &path).await.0, 400, "{wrong}");
    }

    // bob replies to each, in his conversation with alice: both see each
    // story that shows to them, the one expired too, as its archive shows it.
    let theirs = w.start(&bob, &alice).await;
    w.say(&bob, &theirs, "hi").await;
    assert_eq!(reply_to(&w, &bob, &public).await["convo"]["convo"], theirs);
    let to_friends = w.put(&bob, &theirs, reply(&friends_only, "so good")).await;
    w.put(&bob, &theirs, reply(&public, "")).await;
    w.put(&bob, &theirs, reply(&expired, "late")).await;
    let all = |shown: [bool; 3]| {
        let uris = [&expired, &public, &friends_only].map(|u| u.to_string());
        uris.into_iter().zip(shown).collect::<Vec<_>>()
    };
    assert_eq!(replied(&w, &bob, &theirs).await, all([true, true, true]));
    assert_eq!(replied(&w, &alice, &theirs).await, all([true, true, true]));
    let pushes = w.pushed(&to_friends);
    let to: Vec<&str> = pushes.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(to, [alice.did.as_str()]);
    assert_eq!(pushes[0].1.body, "Replied to your story: so good");

    // carol names alice's close friends' story in hers with alice: it never
    // shows to her, though it does to alice, its author. A reply to
    // another's story says so.
    let hers = w.start(&carol, &alice).await;
    w.say(&carol, &hers, "hey").await;
    let named = w.put(&carol, &hers, reply(&friends_only, "")).await;
    assert_eq!(
        replied(&w, &carol, &hers).await,
        [(friends_only.clone(), false)]
    );
    assert_eq!(
        replied(&w, &alice, &hers).await,
        [(friends_only.clone(), true)]
    );
    assert_eq!(w.pushed(&named)[0].1.body, "Replied to your story");
    let bobs = format!("at://{}/social.grain.story/{}", bob.did, grain::keys::tid());
    let elsewhere = w.put(&carol, &hers, reply(&bobs, "")).await;
    assert_eq!(w.pushed(&elsewhere)[0].1.body, "Replied to a story");

    // Off her list, bob no longer sees it in what he said of it.
    unfriend(&w, &alice, &space, &bob).await;
    assert_eq!(replied(&w, &bob, &theirs).await, all([true, true, false]));
    assert_eq!(replying(&w, &bob, &friends_only).await, None);
}

const SHARE: &str = "/xrpc/social.grain.chat.getShareTargets";

/// A message sharing the story `uri`, as Share sends it.
fn share(uri: &str) -> Value {
    let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
    let embed =
        json!({"$type": "social.grain.chat.message#story", "uri": uri, "cid": cid, "shared": true});
    json!({"$type": MESSAGE, "text": "", "embed": embed, "createdAt": grain::keys::now_iso()})
}

#[tokio::test]
async fn a_shared_story_reads_as_shared() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    w.takes(&carol, "all").await;
    let space = befriend(&w, &alice, &[&bob]).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let friends_only = private_story(&w, &alice, &space, &media, 60 * 60).await;
    let public = public_story(&w, &alice, 60 * 60);
    let expired = public_story(&w, &alice, 2 * 24 * 60 * 60);

    // What bob may share: alice's public story that stands, as a message
    // carries it, and its page; never one expired, nor her close friends'.
    let out = w.ok(&bob, &format!("{SHARE}?subject={}", q(&public))).await;
    let cid = atproto::Cid::of_cbor(public.as_bytes()).to_string();
    let embed = json!({"$type": "social.grain.chat.message#story", "uri": public, "cid": cid, "shared": true});
    assert_eq!(out["embed"], embed);
    let rkey = public.rsplit('/').next().unwrap();
    let path = out["path"].as_str().unwrap();
    assert!(
        path.starts_with("profile/") && path.ends_with(&format!("/story/{rkey}")),
        "{path}"
    );
    assert!(!path.contains("did:"), "{path}");
    let (status, out) = w
        .get(&bob, &format!("{SHARE}?subject={}", q(&expired)))
        .await;
    assert_eq!((status, &out["error"]), (400, &json!("SubjectNotFound")));
    let (status, _) = w
        .get(&bob, &format!("{SHARE}?subject={}", q(&friends_only)))
        .await;
    assert_eq!(status, 400);

    // bob shares both with carol: both read each as shared, the one expired
    // too, as its archive shows it; it pushes as shared, not as a reply.
    let theirs = w.start(&bob, &carol).await;
    w.say(&bob, &theirs, "look").await;
    let sent = w.put(&bob, &theirs, share(&public)).await;
    w.put(&bob, &theirs, share(&expired)).await;
    for who in [&bob, &carol] {
        assert_eq!(
            replied(&w, who, &theirs).await,
            [(expired.clone(), true), (public.clone(), true)]
        );
        let out = w.ok(who, &format!("{MESSAGES}?convo={}", q(&theirs))).await;
        assert_eq!(out["messages"][1]["embed"]["shared"], true, "{out}");
    }
    let pushes = w.pushed(&sent);
    let to: Vec<&str> = pushes.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(to, [carol.did.as_str()]);
    assert_eq!(pushes[0].1.body, "Shared a story");
}
