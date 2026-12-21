//! Private accounts through grain-serve, against the reference PDS, as
//! docs/private.md has them: an account's `social.grain.actor.private`
//! space keyed `self` at its own PDS, grain-serve named in it reading, as
//! HUD's `members` makes it, then told with `refreshRecords` naming the
//! space; its followers approved into its member list, writing their
//! favorites and comments there; and grain-serve reading it as a member
//! under its own DID, as it reads a conversation, in the world
//! [`super::chat`] makes; and an account's close friends, a second space
//! of its own read by the same code ([`friends`]). Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

mod classified;
mod csam;
mod feeds;
mod followers;
mod friends;
mod notices;
mod reads;
mod stories;

use super::chat::{Person, World, eventually, moderated, q, world};
use grain_serve::flags::{GATED, PRIVATE_ACCOUNTS, State};
use grain_serve::private::Kind;
use serde_json::{Value, json};

const KIND: &str = "social.grain.actor.private";
const REFRESH: &str = "/xrpc/social.grain.sync.refreshRecords";
const REQUESTS: &str = "/xrpc/social.grain.graph.getFollowRequests";
const DENY: &str = "/xrpc/social.grain.graph.denyFollowRequest";
const FOLLOW: &str = "social.grain.graph.follow";

/// `who` says what they post while private shows to `visibility`, on
/// their profile at their PDS, and grain-serve is told of it as the
/// clients tell it.
async fn profile(w: &World, who: &Person, visibility: &str) {
    let record = json!({"$type": "social.grain.actor.profile", "displayName": "Me", "visibility": visibility});
    let put = json!({"repo": who.did, "collection": "social.grain.actor.profile", "rkey": "self", "record": record});
    let made = w.at_pds(who, "com.atproto.repo.putRecord", put).await;
    refresh(w, who, made["uri"].as_str().unwrap()).await;
}

/// grain-serve told of `uri` by `who`, as the clients tell it.
async fn refresh(w: &World, who: &Person, uri: &str) {
    let (status, out) = w.post(who, REFRESH, json!({"uris": [uri]})).await;
    assert_eq!(status, 200, "{out}");
}

/// `who` makes their private account's space, as HUD's `members` does:
/// the space keyed `self` at their PDS, grain-serve a member reading, and
/// grain-serve told of it. Its URI.
async fn start(w: &World, who: &Person) -> String {
    let policy = json!({"$type": "com.atproto.memberspace.policy", "publishPolicy": true, "publishMembers": true});
    let made = json!({"spaceType": KIND, "skey": "self", "policy": policy});
    let made = w.at_pds(who, "com.atproto.space.createSpace", made).await;
    let space = made["space"].as_str().unwrap().to_string();
    assert_eq!(space, format!("at:space/{}/{KIND}/self", who.did));
    let members = json!([{"did": w.did, "read": true, "write": false}]);
    let put = json!({"space": space, "members": members});
    w.at_pds(who, "com.atproto.memberspace.putMembers", put)
        .await;
    refresh(w, who, &space).await;
    space
}

/// `who`, a private account, approves `follower`, as HUD's `members` does:
/// reading and writing in its space, and grain-serve told.
async fn approve(w: &World, who: &Person, space: &str, follower: &Person) {
    let members = json!([{"did": follower.did, "read": true, "write": true}]);
    let put = json!({"space": space, "members": members});
    w.at_pds(who, "com.atproto.memberspace.putMembers", put)
        .await;
    refresh(w, who, space).await;
}

/// `who` writes `record` of `collection` into `space` at their PDS: its
/// URI.
async fn write(w: &World, who: &Person, space: &str, collection: &str, record: Value) -> String {
    let input =
        json!({"space": space, "repo": who.did, "collection": collection, "record": record});
    let made = w.at_pds(who, "com.atproto.space.createRecord", input).await;
    made["uri"].as_str().unwrap().to_string()
}

fn gallery(title: &str) -> Value {
    json!({"$type": "social.grain.gallery", "title": title, "createdAt": grain::keys::now_iso()})
}

fn favorite(subject: &str) -> Value {
    json!({"$type": "social.grain.favorite", "subject": subject, "createdAt": grain::keys::now_iso()})
}

fn comment(subject: &str, text: &str) -> Value {
    json!({"$type": "social.grain.comment", "text": text, "subject": subject, "createdAt": grain::keys::now_iso()})
}

/// What counts in `who`'s space as grain-serve keeps it: each record's
/// author and collection, by author, collection and key.
fn counted(w: &World, who: &Person) -> Vec<(String, String)> {
    let held = w
        .index
        .private_records(Kind::Private, &who.did)
        .unwrap()
        .into_iter();
    held.map(|(did, r)| (did, r.collection)).collect()
}

/// `who` follows `subject`, put in the index as the stream would, a
/// moment after any follow before it, so that the newest is one: its URI.
async fn follow(w: &World, who: &Person, subject: &Person) -> String {
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.graph(who, FOLLOW, &subject.did)
}

/// The accounts `who`'s follow requests name, the newest first.
async fn requests(w: &World, who: &Person) -> Vec<String> {
    let out = w.ok(who, REQUESTS).await;
    let items = out["items"].as_array().unwrap().iter();
    items
        .map(|i| i["did"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_private_account_is_read_as_grain_and_counts_what_its_followers_may_write() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let visibility = w.index.read(|db| {
        let sql = "SELECT visibility FROM profile WHERE did = ?1";
        db.query_row(sql, [&alice.did], |r| r.get::<_, Option<String>>(0))
    });
    assert_eq!(visibility.unwrap().as_deref(), Some("followers"));
    assert!(!w.index.is_private(&alice.did).unwrap(), "no space yet");
    let space = start(&w, &alice).await;
    // Learnt of from refreshRecords naming the space, read with
    // grain-serve's own token: alice its one account, Grain no person in
    // it.
    let held = w
        .index
        .private_space(Kind::Private, &alice.did)
        .unwrap()
        .expect("learnt of");
    assert!(held.published && held.refused_at.is_none(), "{held:?}");
    assert_eq!(held.members.len(), 1);
    assert!(w.index.is_private(&alice.did).unwrap());

    // bob follows, and is approved; carol follows, and is not.
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    assert_eq!(
        requests(&w, &alice).await,
        [carol.did.as_str(), bob.did.as_str()]
    );
    approve(&w, &alice, &space, &bob).await;
    assert_eq!(requests(&w, &alice).await, [carol.did.as_str()]);
    let held = w
        .index
        .private_space(Kind::Private, &alice.did)
        .unwrap()
        .unwrap();
    assert!(held.members.iter().any(|m| m.did == bob.did && m.write));

    // alice's gallery, and bob's favorite and comment of it, count; bob's
    // favorite of a gallery in no space, and carol's in it, do not.
    let rides = write(&w, &alice, &space, "social.grain.gallery", gallery("Rides")).await;
    refresh(&w, &alice, &rides).await;
    let faved = write(&w, &bob, &space, "social.grain.favorite", favorite(&rides)).await;
    let said = write(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&rides, "lovely"),
    )
    .await;
    let public = format!(
        "at://{}/social.grain.gallery/{}",
        alice.did,
        grain::keys::tid()
    );
    let elsewhere = write(&w, &bob, &space, "social.grain.favorite", favorite(&public)).await;
    let posted = write(&w, &bob, &space, "social.grain.gallery", gallery("Not his")).await;
    let uris = json!({"uris": [faved, said, elsewhere, posted]});
    let (status, out) = w.post(&bob, REFRESH, uris).await;
    assert_eq!(status, 200, "{out}");
    let carols = write(
        &w,
        &carol,
        &space,
        "social.grain.favorite",
        favorite(&rides),
    )
    .await;
    refresh(&w, &carol, &carols).await;
    let alices = (alice.did.clone(), "social.grain.gallery".to_string());
    let bobs = |c: &str| (bob.did.clone(), c.to_string());
    let counts = [
        alices.clone(),
        bobs("social.grain.comment"),
        bobs("social.grain.favorite"),
    ];
    let mut found = counted(&w, &alice);
    found.sort();
    let mut want = counts.to_vec();
    want.sort();
    assert_eq!(found, want);
    let subjects = w.index.private_records(Kind::Private, &alice.did).unwrap();
    let subjects = subjects.iter().filter_map(|(_, r)| r.subject.clone());
    assert!(subjects.into_iter().all(|s| s == rides));

    // bob comments again, and grain-serve hears of it at its notify
    // endpoint, with no refreshRecords.
    write(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&rides, "again"),
    )
    .await;
    eventually("bob's comment, as notified", async || {
        counted(&w, &alice).len() == 4
    })
    .await;

    // Read again whole, as every hour, and anew, as after alice moved:
    // the same.
    grain_serve::private::sync::all(&w.app).await;
    w.index.private_authority_moved(&alice.did).unwrap();
    grain_serve::private::sync::anew(&w.app).await;
    let anew = w.index.private_spaces_anew(Kind::Private).unwrap();
    assert!(anew.is_empty());
    assert_eq!(counted(&w, &alice).len(), 4);

    // alice takes bob out (Remove follower): his records no longer count,
    // and though his follow stands he does not come back as a request,
    // Grain keeping his removal as a denial.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert_eq!(counted(&w, &alice), [alices]);
    assert_eq!(requests(&w, &alice).await, [carol.did.as_str()]);
    // Someone else naming her space, or bob's record there, reads nothing
    // of it.
    let (status, out) = w
        .post(&carol, REFRESH, json!({"uris": [space, faved]}))
        .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(counted(&w, &alice).len(), 1);
}

/// The accounts `who`'s member list names, as the index keeps it.
fn named(w: &World, who: &Person) -> Vec<String> {
    let held = w
        .index
        .private_space(Kind::Private, &who.did)
        .unwrap()
        .unwrap();
    held.members.into_iter().map(|m| m.did).collect()
}

/// Where grain-serve's read of `who`'s space came to.
fn synced(w: &World, who: &Person) -> grain_serve::index::private::Synced {
    w.index
        .private_synced(Kind::Private, &who.did)
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_member_list_is_read_by_what_changed_and_whole_when_it_must_be() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    // Read whole at first: to a revision of alice's repo there, with its
    // set hash, and to the space's revision.
    let first = synced(&w, &alice);
    let at = first.members.clone().expect("read to a revision");
    assert!(at.hash.is_some() && first.space_rev.is_some(), "{first:?}");
    // A member only a read of the whole list would drop: kept by every
    // read of what changed, which never reads the list again.
    let stray = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let put_stray = || {
        let sql = "INSERT OR IGNORE INTO private_member (account, did, read, write) VALUES (?1, ?2, 0, 0)";
        w.index
            .writing(|db| db.execute(sql, [alice.did.as_str(), stray]).unwrap());
    };
    put_stray();

    // Approved, bob alone is put; the list read on to a newer revision.
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let names = named(&w, &alice);
    assert!(names.contains(&bob.did), "{names:?}");
    assert!(
        names.iter().any(|d| d == stray),
        "not read whole: {names:?}"
    );
    let approved = synced(&w, &alice).members.unwrap();
    assert_ne!(approved.rev, at.rev);
    let sees = w
        .index
        .sees_private(Kind::Private, &alice.did, Some(&bob.did));
    assert!(sees.unwrap());

    // Removed, bob alone is taken off, and denied: no request again.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    let names = named(&w, &alice);
    assert!(!names.contains(&bob.did), "{names:?}");
    assert!(
        names.iter().any(|d| d == stray),
        "not read whole: {names:?}"
    );
    assert_eq!(requests(&w, &alice).await, [carol.did.as_str()]);

    // Nothing changed, the hourly read leaves it as it is.
    let before = synced(&w, &alice);
    grain_serve::private::sync::all(&w.app).await;
    assert_eq!(synced(&w, &alice), before);
    assert!(named(&w, &alice).iter().any(|d| d == stray));

    // Edited at alice's PDS with no one telling Grain: the next read
    // finds it, by what changed.
    let members = json!([{"did": carol.did, "read": true, "write": true}]);
    let put = json!({"space": space, "members": members});
    w.at_pds(&alice, "com.atproto.memberspace.putMembers", put)
        .await;
    grain_serve::private::sync::all(&w.app).await;
    let names = named(&w, &alice);
    assert!(names.contains(&carol.did), "{names:?}");
    assert!(
        names.iter().any(|d| d == stray),
        "not read whole: {names:?}"
    );
    assert!(requests(&w, &alice).await.is_empty());

    // Its writes since not coming to the commit alice's PDS vouches for
    // (here, a set hash not the repo's): read whole. Her PDS tells
    // grain-serve of carol's put above too, and a read that notice
    // started before the hash is spoiled may end after, keeping the true
    // one; so it is spoiled again, with another member put, until a read
    // starts from it. Read on from a true hash, the stray stays.
    let wrong = atproto::space::LtHash::default().state();
    let mut others: Vec<Person> = Vec::new();
    let mut names = Vec::new();
    for _ in 0..5 {
        w.index.writing(|db| {
            let sql = "UPDATE private_space SET members_hash = ?2 WHERE did = ?1";
            db.execute(sql, rusqlite::params![alice.did, wrong])
                .unwrap()
        });
        approve(&w, &alice, &space, others.last().unwrap_or(&bob)).await;
        names = named(&w, &alice);
        if !names.iter().any(|d| d == stray) {
            break;
        }
        others.push(w.person().await);
    }
    let put = std::iter::once(&bob).chain(&others);
    assert!(put.into_iter().all(|p| names.contains(&p.did)), "{names:?}");
    assert!(!names.iter().any(|d| d == stray), "read whole: {names:?}");
    let hash = synced(&w, &alice).members.unwrap().hash;
    assert!(hash.is_some_and(|h| h != wrong));

    // Read anew, as once alice's identity changed: whole.
    put_stray();
    w.index.private_authority_moved(&alice.did).unwrap();
    grain_serve::private::sync::anew(&w.app).await;
    assert!(!named(&w, &alice).iter().any(|d| d == stray), "read whole");
    let sees = w
        .index
        .sees_private(Kind::Private, &alice.did, Some(&carol.did));
    assert!(sees.unwrap());
}

#[tokio::test]
async fn follow_requests_are_denied_until_followed_anew_and_gated_by_the_flag() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let first = follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    follow(&w, &dave, &alice).await;
    approve(&w, &alice, &space, &dave).await;
    let out = w.ok(&alice, REQUESTS).await;
    let item = &out["items"][1];
    assert_eq!(item["did"], bob.did);
    assert_eq!(item["follow"], first);
    assert!(item["createdAt"].is_string());
    assert!(out.get("cursor").is_none());

    // A page at a time.
    let page = w.ok(&alice, &format!("{REQUESTS}?limit=1")).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let cursor = page["cursor"].as_str().unwrap();
    let next = w
        .ok(&alice, &format!("{REQUESTS}?limit=1&cursor={}", q(cursor)))
        .await;
    assert_eq!(next["items"][0]["did"], bob.did);
    let (status, _) = w.get(&alice, &format!("{REQUESTS}?cursor=nonsense")).await;
    assert_eq!(status, 400);

    // Denied, bob leaves them; asking again changes nothing.
    let (status, out) = w.post(&alice, DENY, json!({"subject": bob.did})).await;
    assert_eq!((status, out), (200, json!({"subject": bob.did})));
    assert_eq!(requests(&w, &alice).await, [carol.did.as_str()]);
    let (status, _) = w.post(&alice, DENY, json!({"subject": bob.did})).await;
    assert_eq!(status, 200);
    // Not following, or a member already: nothing to deny.
    for who in [&alice.did, &dave.did] {
        let (status, refused) = w.post(&alice, DENY, json!({"subject": who})).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("NotRequested")),
            "{who}"
        );
    }
    let (status, refused) = w.post(&alice, DENY, json!({"subject": "bob"})).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
    // bob follows anew: he asks again.
    w.index.delete(&first).unwrap();
    follow(&w, &bob, &alice).await;
    assert_eq!(
        requests(&w, &alice).await,
        [bob.did.as_str(), carol.did.as_str()]
    );
    // carol following twice is asked for once, by her latest follow, on
    // any page.
    let again = follow(&w, &carol, &alice).await;
    assert_eq!(
        requests(&w, &alice).await,
        [carol.did.as_str(), bob.did.as_str()]
    );
    let page = w.ok(&alice, &format!("{REQUESTS}?limit=1")).await;
    assert_eq!(page["items"][0]["follow"], again);
    let cursor = page["cursor"].as_str().unwrap();
    let next = format!("{REQUESTS}?limit=1&cursor={}", q(cursor));
    let next = w.ok(&alice, &next).await;
    assert_eq!(next["items"][0]["did"], bob.did);

    // A block either way leaves carol out.
    let block = w.graph(&alice, "social.grain.graph.block", &carol.did);
    assert_eq!(requests(&w, &alice).await, [bob.did.as_str()]);
    w.index.delete(&block).unwrap();

    // An account that is not private has none, and denies none.
    follow(&w, &alice, &bob).await;
    assert!(requests(&w, &bob).await.is_empty());
    let (status, refused) = w.post(&bob, DENY, json!({"subject": alice.did})).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("NotRequested"))
    );
    // Its profile public again, alice is not private, her space kept.
    profile(&w, &alice, "public").await;
    assert!(requests(&w, &alice).await.is_empty());
    profile(&w, &alice, "followers").await;
    assert_eq!(requests(&w, &alice).await.len(), 2);

    // Behind the flag, off for her: none, failing closed, her space kept;
    // on for her, as before.
    w.index.gate(&GATED).unwrap();
    assert!(!w.index.is_private(&alice.did).unwrap());
    assert!(requests(&w, &alice).await.is_empty());
    let (status, _) = w.post(&alice, DENY, json!({"subject": carol.did})).await;
    assert_eq!(status, 400);
    let held = w.index.private_space(Kind::Private, &alice.did).unwrap();
    assert!(held.is_some());
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
    assert!(w.index.is_private(&alice.did).unwrap());
    assert_eq!(requests(&w, &alice).await.len(), 2);
}

#[tokio::test]
async fn a_space_deleted_is_forgotten_and_one_refused_hidden() {
    // With Grain's moderation account, whose labels count only where the
    // member list names it writing.
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    profile(&w, &bob, "followers").await;
    let theirs = start(&w, &alice).await;
    let his = start(&w, &bob).await;
    assert!(w.index.is_private(&bob.did).unwrap());

    // carol, approved, writes, and deactivates before grain-serve reads
    // it: her repo fails to be read, which says nothing of bob's space.
    approve(&w, &bob, &his, &alice).await;
    approve(&w, &bob, &his, &carol).await;
    let rides = write(&w, &bob, &his, "social.grain.gallery", gallery("Rides")).await;
    refresh(&w, &bob, &rides).await;
    write(&w, &carol, &his, "social.grain.favorite", favorite(&rides)).await;
    w.at_pds(&carol, "com.atproto.server.deactivateAccount", json!({}))
        .await;
    grain_serve::private::sync::all(&w.app).await;
    let kept = w
        .index
        .private_space(Kind::Private, &bob.did)
        .unwrap()
        .unwrap();
    assert!(kept.refused_at.is_none(), "{kept:?}");
    let liked = write(&w, &alice, &his, "social.grain.favorite", favorite(&rides)).await;
    refresh(&w, &alice, &liked).await;

    // Told #spaceDeleted, grain-serve asks again, and is answered
    // SpaceDeleted.
    w.at_pds(
        &alice,
        "com.atproto.space.deleteSpace",
        json!({"space": theirs}),
    )
    .await;
    eventually("alice's space forgotten", async || {
        w.index
            .private_space(Kind::Private, &alice.did)
            .unwrap()
            .is_none()
    })
    .await;
    assert!(!w.index.is_private(&alice.did).unwrap());

    // bob takes grain-serve off his member list: refused, as alice's
    // record there read again finds, his space shows no more, and is kept,
    // until refused 72 hours.
    let off = json!({"space": his, "dids": [w.did]});
    w.at_pds(&bob, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &liked).await;
    grain_serve::private::sync::all(&w.app).await;
    let kept = w
        .index
        .private_space(Kind::Private, &bob.did)
        .unwrap()
        .expect("kept");
    assert!(kept.refused_at.is_some());
    assert!(!w.index.is_private(&bob.did).unwrap());
    w.index.writing(|db| {
        let sql = "UPDATE private_space SET refused_at = '2020-01-01T00:00:00.000Z' WHERE did = ?1";
        db.execute(sql, [&bob.did]).unwrap()
    });
    grain_serve::private::sync::all(&w.app).await;
    let held = w.index.private_space(Kind::Private, &bob.did).unwrap();
    assert_eq!(held, None, "forgotten");

    // A notice of a space grain-serve holds not reads nothing.
    let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": grain::keys::tid()});
    assert_eq!(w.notice(&his, lapsed).await, 200);
    let held = w.index.private_space(Kind::Private, &bob.did).unwrap();
    assert_eq!(held, None);
}

#[tokio::test]
async fn spaces_out_of_reach_are_left_or_hidden() {
    let w = world().await;
    let member = |did: &str| grain_serve::index::chat::Member {
        did: did.into(),
        read: true,
        write: true,
    };
    // An account whose DID is no one's: hidden, as refused. One whose
    // document cannot be read now: left as it is.
    let nobody = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let unreachable = "did:web:localhost%3A1";
    for did in [nobody, unreachable] {
        let kept = w.index.keep_private(
            Kind::Private,
            did,
            "https://pds.test",
            true,
            &[member(did)],
            None,
            false,
        );
        kept.unwrap();
    }
    grain_serve::private::sync::all(&w.app).await;
    let lost = w
        .index
        .private_space(Kind::Private, nobody)
        .unwrap()
        .unwrap();
    assert!(lost.refused_at.is_some(), "{lost:?}");
    let away = w
        .index
        .private_space(Kind::Private, unreachable)
        .unwrap()
        .unwrap();
    assert!(away.refused_at.is_none(), "{away:?}");
}

const PLAN: &str = "/xrpc/social.grain.gallery.getDeletionPlan";
const ACCOUNT_PLAN: &str = "/xrpc/social.grain.server.getAccountDeletionPlan";
const DELETE_ACCOUNT: &str = "/xrpc/social.grain.server.deleteAccount";
const GET_REPORT: &str = "/xrpc/social.grain.admin.getReport";
const RESOLVE_REPORT: &str = "/xrpc/social.grain.admin.resolveReport";
const GET_STATUS: &str = "/xrpc/com.atproto.admin.getSubjectStatus";
const RECORD_REF: &str = "social.grain.actor.defs#privateRecordRef";
const SPACE_REF: &str = "social.grain.actor.defs#privateSpaceRef";
const GALLERY: &str = "social.grain.gallery";
const ITEM: &str = "social.grain.gallery.item";
const PHOTO: &str = "social.grain.photo";
const EXIF: &str = "social.grain.photo.exif";
const FAVORITE: &str = "social.grain.favorite";
const STORY: &str = "social.grain.story";

/// A PNG of one pixel, uploaded by `who`: its blob.
async fn pixel(who: &Person) -> Value {
    use base64::Engine;
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png)
        .unwrap();
    let res = reqwest::Client::new()
        .post(format!(
            "{}/xrpc/com.atproto.repo.uploadBlob",
            crate::net::net().pds
        ))
        .bearer_auth(who.me.access_jwt())
        .header("content-type", "image/png")
        .body(bytes)
        .send()
        .await
        .unwrap();
    res.json::<Value>().await.unwrap()["blob"].clone()
}

fn photo(blob: &Value) -> Value {
    json!({"$type": PHOTO, "photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": grain::keys::now_iso()})
}

/// `records` of `who`'s, each its collection, key and value, written into
/// `space` at once, as HUD writes a gallery there, and grain-serve told.
async fn write_all(w: &World, who: &Person, space: &str, records: &[(&str, &str, Value)]) {
    let writes: Vec<Value> = records
        .iter()
        .map(|(c, k, v)| json!({"$type": "com.atproto.space.applyWrites#create", "collection": c, "rkey": k, "value": v}))
        .collect();
    let input = json!({"repo": who.did, "space": space, "writes": writes});
    w.at_pds(who, "com.atproto.space.applyWrites", input).await;
    let (c, k, _) = &records[0];
    refresh(w, who, &format!("{space}/{}/{c}/{k}", who.did)).await;
}

/// `plan`, a deletion plan naming a space, committed as HUD's `deletes`
/// commits one: its deletes in `who`'s repo there at once, and grain-serve
/// told.
async fn commit(w: &World, who: &Person, plan: &Value) {
    let space = plan["space"].as_str().expect("a space");
    let planned = plan["writes"].as_array().unwrap();
    let writes: Vec<Value> = planned
        .iter()
        .map(|d| json!({"$type": "com.atproto.space.applyWrites#delete", "collection": d["collection"], "rkey": d["rkey"]}))
        .collect();
    let input = json!({"repo": who.did, "space": space, "writes": writes});
    w.at_pds(who, "com.atproto.space.applyWrites", input).await;
    let (c, k) = (&planned[0]["collection"], &planned[0]["rkey"]);
    let uri = format!(
        "{space}/{}/{}/{}",
        who.did,
        c.as_str().unwrap(),
        k.as_str().unwrap()
    );
    refresh(w, who, &uri).await;
}

/// The deletes of `plan`, each its collection and key.
fn keyed(plan: &Value) -> Vec<(String, String)> {
    let writes = plan["writes"].as_array().unwrap().iter();
    let key = |d: &Value| {
        (
            d["collection"].as_str().unwrap().to_string(),
            d["rkey"].as_str().unwrap().to_string(),
        )
    };
    writes.map(key).collect()
}

fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
    want.iter()
        .map(|(c, k)| (c.to_string(), k.to_string()))
        .collect()
}

#[tokio::test]
async fn a_private_gallery_and_an_accounts_records_in_spaces_are_planned_for_deletion() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    profile(&w, &carol, "followers").await;
    let space = start(&w, &alice).await;
    let carols = start(&w, &carol).await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    follow(&w, &alice, &carol).await;
    approve(&w, &carol, &carols, &alice).await;

    // alice's two galleries, the first placing a photo of its own and one
    // the second places too, with EXIF, her favorite of it and a story.
    let blob = pixel(&alice).await;
    let keys: Vec<String> = (0..10).map(|_| grain::keys::tid()).collect();
    let [p1, p2, g1, g2, i1, i2, i3, e1, f1, s1] = std::array::from_fn(|n| keys[n].as_str());
    let at = |c: &str, k: &str| format!("{space}/{}/{c}/{k}", alice.did);
    let now = grain::keys::now_iso();
    let item = |g: &str, p: &str| json!({"$type": ITEM, "gallery": at(GALLERY, g), "item": at(PHOTO, p), "position": 0, "createdAt": now});
    let exif = json!({"$type": EXIF, "photo": at(PHOTO, p1), "make": "Leica", "createdAt": now});
    let story = json!({"$type": STORY, "media": blob, "aspectRatio": {"width": 1, "height": 1}, "createdAt": now});
    let records = [
        (PHOTO, p1, photo(&blob)),
        (PHOTO, p2, photo(&blob)),
        (GALLERY, g1, gallery("Rides")),
        (GALLERY, g2, gallery("Walks")),
        (ITEM, i1, item(g1, p1)),
        (ITEM, i2, item(g1, p2)),
        (ITEM, i3, item(g2, p2)),
        (EXIF, e1, exif),
        (FAVORITE, f1, favorite(&at(GALLERY, g1))),
        (STORY, s1, story),
    ];
    write_all(&w, &alice, &space, &records).await;
    // bob comments on it, and alice favorites carol's gallery.
    let said = comment(&at(GALLERY, g1), "lovely");
    let said = write(&w, &bob, &space, "social.grain.comment", said).await;
    refresh(&w, &bob, &said).await;
    let hers = write(&w, &carol, &carols, GALLERY, gallery("Hers")).await;
    refresh(&w, &carol, &hers).await;
    let faved = write(&w, &alice, &carols, FAVORITE, favorite(&hers)).await;
    refresh(&w, &alice, &faved).await;
    assert_eq!(counted(&w, &alice).len(), 11);
    assert_eq!(counted(&w, &carol).len(), 2);

    // The first gallery's plan, in her space: its EXIF, items, the photo
    // no other gallery places, her favorite, then it.
    let path = |uri: &str| format!("{PLAN}?gallery={}", q(uri));
    let plan = w.ok(&alice, &path(&at(GALLERY, g1))).await;
    assert_eq!(plan["space"], space);
    let want = [
        (EXIF, e1),
        (ITEM, i1),
        (ITEM, i2),
        (PHOTO, p1),
        (FAVORITE, f1),
        (GALLERY, g1),
    ];
    assert_eq!(keyed(&plan), pairs(&want));
    // Not bob's to delete, nor one Grain holds no such gallery of hers.
    let elsewhere = format!("{carols}/{}/{GALLERY}/{g1}", alice.did);
    let unheld = at(GALLERY, &grain::keys::tid());
    for (who, uri) in [
        (&bob, at(GALLERY, g1)),
        (&alice, unheld),
        (&alice, elsewhere),
    ] {
        let (status, refused) = w.get(who, &path(&uri)).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("NotFound")),
            "{uri}"
        );
    }
    commit(&w, &alice, &plan).await;
    let mut left = counted(&w, &alice);
    left.sort();
    let mine = |c: &str| (alice.did.clone(), c.to_string());
    let mut want = vec![
        mine(GALLERY),
        mine(ITEM),
        mine(PHOTO),
        mine(STORY),
        (bob.did.clone(), "social.grain.comment".to_string()),
    ];
    want.sort();
    assert_eq!(left, want, "bob's comment is his");

    // Deleting her account: what is left of hers in her space, then her
    // favorite in carol's, each its own plan naming its space; then her
    // repository, as for any account. Until then, not forgotten.
    let (status, refused) = w
        .post(&alice, DELETE_ACCOUNT, json!({"did": alice.did}))
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordsRemain"))
    );
    let plan = w.ok(&alice, ACCOUNT_PLAN).await;
    assert_eq!(plan["space"], space);
    let want = [(ITEM, i3), (PHOTO, p2), (GALLERY, g2), (STORY, s1)];
    assert_eq!(keyed(&plan), pairs(&want));
    commit(&w, &alice, &plan).await;
    let plan = w.ok(&alice, ACCOUNT_PLAN).await;
    assert_eq!(plan["space"], carols);
    let rkey = faved.rsplit('/').next().unwrap();
    assert_eq!(keyed(&plan), pairs(&[(FAVORITE, rkey)]));
    commit(&w, &alice, &plan).await;
    assert!(!w.index.holds_private_of(&alice.did).unwrap());
    let plan = w.ok(&alice, ACCOUNT_PLAN).await;
    assert!(plan.get("space").is_none(), "{plan}");
    let profile = ("social.grain.actor.profile".to_string(), "self".to_string());
    assert_eq!(keyed(&plan), [profile]);
    // Her space and its members stay, with bob's comment, his own.
    assert_eq!(
        counted(&w, &alice),
        [(bob.did.clone(), "social.grain.comment".to_string())]
    );
    let held = w.index.private_space(Kind::Private, &alice.did).unwrap();
    assert!(held.is_some());
    assert_eq!(
        counted(&w, &carol),
        [(carol.did.clone(), GALLERY.to_string())]
    );
}

/// What of `who`'s space shows through the gate every read of it holds to
/// ([`grain_serve::index::private::shown`]): each record's author and
/// collection, by author, collection and key.
fn shown(w: &World, who: &Person) -> Vec<(String, String)> {
    let sql = format!(
        "SELECT r.did, r.collection FROM private_record r WHERE r.account = ?1 AND {}
         ORDER BY r.did, r.collection, r.rkey",
        grain_serve::index::private::shown("r")
    );
    w.index.read(|db| {
        let mut stmt = db.prepare(&sql).unwrap();
        let rows = stmt.query_map([&who.did], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    })
}

#[tokio::test]
async fn takedowns_and_labels_hide_private_records_and_reports_keep_them() {
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let (moderation, admin) = (w.moderation.as_ref().unwrap(), w.admin.as_ref().unwrap());
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    // Grain's moderation account writes its labels there, as HUD's
    // `members` names it.
    let members = json!([{"did": moderation.did, "read": false, "write": true}]);
    let put = json!({"space": space, "members": members});
    w.at_pds(&alice, "com.atproto.memberspace.putMembers", put)
        .await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    follow(&w, &carol, &alice).await;

    let blob = pixel(&alice).await;
    let (p, g, i) = (grain::keys::tid(), grain::keys::tid(), grain::keys::tid());
    let at = |c: &str, k: &str| format!("{space}/{}/{c}/{k}", alice.did);
    let rides = at(GALLERY, &g);
    let item = json!({"$type": ITEM, "gallery": rides, "item": at(PHOTO, &p), "position": 0, "createdAt": grain::keys::now_iso()});
    let records = [
        (PHOTO, p.as_str(), photo(&blob)),
        (GALLERY, g.as_str(), gallery("Rides")),
        (ITEM, i.as_str(), item),
    ];
    write_all(&w, &alice, &space, &records).await;
    let said = write(
        &w,
        &bob,
        &space,
        "social.grain.comment",
        comment(&rides, "rude"),
    )
    .await;
    refresh(&w, &bob, &said).await;
    assert_eq!(shown(&w, &alice).len(), 4);

    // An admin takes bob's comment down, then all of bob's records there,
    // then the space whole: each hidden at once, and put back.
    let comment_ref = json!({"$type": RECORD_REF, "uri": said});
    let (status, out) = w.take_down(comment_ref.clone(), true).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["takedown"]["applied"], true);
    assert_eq!(shown(&w, &alice).len(), 3);
    let status_of = |uri: &str| format!("{GET_STATUS}?uri={}", q(uri));
    let found = w.ok(admin, &status_of(&said)).await;
    assert_eq!(found["subject"]["$type"], RECORD_REF);
    assert!(found["subject"]["cid"].is_string());
    assert_eq!(found["takedown"]["applied"], true);
    w.take_down(comment_ref, false).await;
    assert_eq!(shown(&w, &alice).len(), 4);
    let bobs = json!({"$type": SPACE_REF, "space": space, "author": bob.did});
    w.take_down(bobs.clone(), true).await;
    assert!(shown(&w, &alice).iter().all(|(did, _)| *did == alice.did));
    w.take_down(bobs, false).await;
    let whole = json!({"$type": SPACE_REF, "space": space});
    w.take_down(whole.clone(), true).await;
    assert!(shown(&w, &alice).is_empty());
    let found = w.ok(admin, &status_of(&space)).await;
    assert_eq!(found["subject"], whole);
    assert_eq!(found["takedown"]["applied"], true);
    w.take_down(whole, false).await;
    assert_eq!(shown(&w, &alice).len(), 4);
    let (status, refused) = w
        .get(admin, &status_of(&at(GALLERY, "3l2fhtq5xwk2a")))
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordNotFound"))
    );
    // Wrongly named, refused.
    let convo = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a";
    for wrong in [
        json!({"$type": RECORD_REF, "uri": space}),
        json!({"$type": RECORD_REF, "uri": format!("{convo}/did:plc:a/social.grain.chat.message/3l2fhtq5xwk2b")}),
        json!({"$type": SPACE_REF, "space": space, "author": "bob"}),
        json!({"$type": SPACE_REF, "space": convo}),
    ] {
        let (status, refused) = w.take_down(wrong.clone(), true).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }

    // `!takedown` labels, Grain's moderation account's in its repo there
    // and alice's own, hide what they name, read with the space; deleted,
    // they stand no more.
    let label = |uri: &str| json!({"$type": "com.atproto.label.record", "uri": uri, "val": "!takedown", "cts": grain::keys::now_iso()});
    let put = |who: &Person, uri: &str| json!({"space": space, "repo": who.did, "collection": "com.atproto.label.record", "record": label(uri), "validate": false});
    let labeled = w
        .at_pds(
            moderation,
            "com.atproto.space.createRecord",
            put(moderation, &rides),
        )
        .await;
    w.at_pds(&alice, "com.atproto.space.createRecord", put(&alice, &said))
        .await;
    grain_serve::private::sync::all(&w.app).await;
    let mine = |c: &str| (alice.did.clone(), c.to_string());
    assert_eq!(shown(&w, &alice), [mine(ITEM), mine(PHOTO)]);
    let rkey = labeled["uri"].as_str().unwrap().rsplit('/').next().unwrap();
    let gone = json!({"space": space, "repo": moderation.did, "collection": "com.atproto.label.record", "rkey": rkey});
    w.at_pds(moderation, "com.atproto.space.deleteRecord", gone)
        .await;
    grain_serve::private::sync::all(&w.app).await;
    assert_eq!(shown(&w, &alice), [mine(GALLERY), mine(ITEM), mine(PHOTO)]);

    // bob reports her gallery: kept with its photo, which her deleting it
    // erases nothing of.
    let held = w
        .index
        .private_held(Kind::Private, &alice.did, &alice.did, GALLERY, &g);
    let reported = json!({"$type": RECORD_REF, "uri": rides, "cid": held.unwrap().unwrap().cid});
    let (status, filed) = w.report(&bob, &reported).await;
    assert_eq!(status, 200, "{filed}");
    assert_eq!(filed["subject"], reported);
    let gone = json!({"space": space, "repo": alice.did, "collection": GALLERY, "rkey": g});
    w.at_pds(&alice, "com.atproto.space.deleteRecord", gone)
        .await;
    refresh(&w, &alice, &rides).await;
    let held = w
        .index
        .private_held(Kind::Private, &alice.did, &alice.did, GALLERY, &g);
    assert!(held.unwrap().is_none(), "deleted");
    let path = format!("{GET_REPORT}?id={}", filed["id"]);
    let report = w.ok(admin, &path).await["report"].clone();
    assert_eq!(report["subject"], rides);
    assert_eq!(report["subjectDid"], alice.did);
    let kept = report["records"].as_array().unwrap();
    assert_eq!(kept.len(), 2, "{report}");
    assert_eq!(kept[0]["uri"], rides);
    assert_eq!(kept[0]["reported"], true);
    assert_eq!(kept[0]["value"]["title"], "Rides");
    assert_eq!(kept[1]["uri"], at(PHOTO, &p));
    assert_eq!(kept[1]["reported"], false);

    // Only one the space shows to reports in it, and only a record Grain
    // holds, named as one there.
    let (status, refused) = w
        .report(&carol, &json!({"$type": RECORD_REF, "uri": said}))
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordNotFound"))
    );
    let (status, refused) = w.report(&bob, &reported).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("RecordNotFound"))
    );
    let (status, refused) = w
        .report(&bob, &json!({"$type": RECORD_REF, "uri": space}))
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("InvalidRequest"))
    );

    // Resolved, a report of a record there takes it down by Grain's word
    // alone: its labeler labels nothing in a space.
    let (status, filed) = w
        .report(&alice, &json!({"$type": RECORD_REF, "uri": said}))
        .await;
    assert_eq!(status, 200, "{filed}");
    let resolve = json!({"id": filed["id"], "action": "resolve"});
    let (status, out) = w.post(admin, RESOLVE_REPORT, resolve).await;
    assert_eq!(status, 200, "{out}");
    let taken = w.index.private_taken_down(Kind::Private, &alice.did, &said);
    assert!(taken.unwrap());
    let labels = w
        .served
        .get("/xrpc/com.atproto.label.queryLabels?uriPatterns=*")
        .await
        .1;
    assert_eq!(labels["labels"], json!([]), "{labels}");
}
