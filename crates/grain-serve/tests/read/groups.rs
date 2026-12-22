//! Groups as the index keeps them, read as the apps read them: the
//! groups are kept here as grain-serve's reads of their spaces keep them
//! ([`grain_serve::groups::sync`]), so these need no group host; the tests
//! of `spaces` read them from one.

use super::*;
use atproto_client::stream::jetstream::{Event, Op, What};
use grain_serve::index::groups::{ForumPost, Group, Member, PoolRecord, Request};

const MEMBERS: &str = "social.grain.group.getMembers";
const LIST: &str = "social.grain.group.listGroups";
const PROFILE: &str = "social.grain.actor.getProfile";
const SET: &str = "social.grain.group.setGalleryMode";
const FORUM: &str = "social.grain.group.getForumPosts";
const OTHER: &str = "did:plc:othergroup";
const FRANK: &str = "did:plc:frank";
const HILLS: &str = "did:plc:hills";

/// A member of a group holding `roles`, with the handle its host gave.
fn member(did: &str, roles: &[&str], handle: Option<&str>) -> Member {
    Member {
        did: did.into(),
        handle: handle.map(str::to_string),
        roles: roles.iter().map(|r| r.to_string()).collect(),
        confirmed: true,
        spaces: true,
    }
}

/// `rkey` of `collection` by `did` in a pool, posted `n` seconds in.
fn pooled(did: &str, collection: &str, rkey: &str, n: u32, mut value: Value) -> PoolRecord {
    value["$type"] = collection.into();
    value["createdAt"] = at(n).into();
    PoolRecord {
        collection: collection.into(),
        did: did.into(),
        rkey: rkey.into(),
        cid: cid(&format!("at://{did}/{collection}/{rkey}")),
        value,
        created_at: at(n),
    }
}

/// A gallery `rkey` by `did` in a pool, with one photo, posted `n`
/// seconds in.
fn pooled_gallery(did: &str, rkey: &str, n: u32, about: Option<&str>) -> Vec<PoolRecord> {
    let gallery = format!("at://{did}/social.grain.gallery/{rkey}");
    let photo = format!("at://{did}/social.grain.photo/{rkey}");
    let mut record = json!({"title": rkey});
    if let Some(about) = about {
        record["description"] = about.into();
    }
    vec![
        pooled(did, "social.grain.gallery", rkey, n, record),
        pooled(
            did,
            "social.grain.photo",
            rkey,
            n,
            json!({"photo": blob(), "alt": "fog", "aspectRatio": {"width": 3, "height": 2}}),
        ),
        pooled(
            did,
            "social.grain.gallery.item",
            rkey,
            n,
            json!({"gallery": gallery, "item": photo, "position": 0}),
        ),
    ]
}

/// The members-only group [`GROUP`], the viewer its admin, as its spaces
/// were read: Carol a moderator, Alice, Bob and Erin members, Dave and
/// Frank asking to join.
fn keep_group(w: &World, members: Vec<Member>, labels: Vec<(String, String)>) {
    keep(w, &riders(members, labels));
}

/// [`GROUP`] with its picture, `members` and `labels`.
fn riders(members: Vec<Member>, labels: Vec<(String, String)>) -> Group {
    let roles = json!({
        "member": {"name": "member", "default": true, "actions": []},
        "admin": {"name": "admin", "default": false, "actions": ["admit", "eject", "group.configure"]},
        "mod": {"name": "moderator", "default": false, "actions": ["eject"]},
    });
    Group {
        did: GROUP.into(),
        handle: Some("riders.groups.test".into()),
        display_name: Some("Riders".into()),
        description: Some("Rides out of town.".into()),
        avatar: Some(BLOB.into()),
        join_policy: Some("approval".into()),
        galleries: "members".into(),
        pool: Some(grain::space::pool(GROUP)),
        member_count: Some(members.len() as i64),
        roles,
        members,
        requests: vec![
            Request {
                did: DAVE.into(),
                handle: Some("dave.host.test".into()),
                message: Some("New in town.".into()),
                created_at: at(5),
            },
            Request {
                did: FRANK.into(),
                handle: None,
                message: None,
                created_at: at(4),
            },
        ],
        labels,
        ..Group::default()
    }
}

/// `group` as its spaces were read, declared.
fn keep(w: &World, group: &Group) {
    w.index.keep_group(group).unwrap();
    w.index.track(&group.did).unwrap();
    w.index
        .set_handle(&group.did, "riders.groups.test")
        .unwrap();
    w.declaration(&group.did, "create");
}

/// The URIs of `body`'s `key`, in order.
fn uris(body: &Value, key: &str) -> Vec<String> {
    let items = body[key].as_array().unwrap_or_else(|| panic!("{body}"));
    items
        .iter()
        .map(|i| i["uri"].as_str().unwrap().to_string())
        .collect()
}

fn roster(w: &World) -> Vec<Member> {
    vec![
        member(&w.did, &["member", "admin", "mod"], None),
        member(ALICE, &["member"], Some("alice.host.test")),
        member(BOB, &["member"], None),
        member(CAROL, &["member", "mod"], None),
        member(ERIN, &["member"], Some("erin.host.test")),
    ]
}

impl World {
    /// Jetstream bringing `did`'s group declaration: `create`d, or
    /// `delete`d, as its host does as its face turns public or members
    /// only.
    fn declaration(&self, did: &str, action: &str) {
        let uri = format!("at://{did}/org.atgrp.declaration/self");
        let record = json!({"$type": "org.atgrp.declaration", "createdAt": NOW});
        let created = action == "create";
        let op = Op {
            action: action.into(),
            collection: "org.atgrp.declaration".into(),
            rkey: "self".into(),
            cid: created.then(|| cid(&format!("{uri}#{}", grain::keys::tid()))),
            record: created.then_some(record),
            rev: Some(grain::keys::tid()),
        };
        let what = What::Commit {
            did: did.into(),
            op,
        };
        let event = Event {
            seq: None,
            time: None,
            what,
        };
        grain_serve::jetstream::apply(&self.index, event).unwrap();
    }

    async fn ok_as(&self, method: &str, query: &str) -> Value {
        let path = format!("/xrpc/{method}?{query}");
        let (status, body) = self.get_as(&path).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    /// The procedure `method` called with `input`, with a service token
    /// for it.
    async fn call_as(&self, method: &str, input: Value) -> (u16, Value) {
        let token = self.me.service_token(&self.ctx, AUD, method, None);
        let token = token.await.unwrap();
        let path = format!("/xrpc/{method}");
        self.served.post_as(&path, &token, &input).await
    }
}

#[tokio::test]
async fn a_groups_roster_is_searched_and_paged() {
    let w = world().await;
    w.index.track(&w.did).unwrap();
    w.index.set_handle(&w.did, "viewer.test").unwrap();
    w.described(ALICE, "Alice Ride", "Fog");
    w.described(DAVE, "Dave Rider", "Hills");
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.as_str();
    let q = |extra: &str| format!("group={GROUP}{extra}");

    // Signed out: the group alone.
    let body = w.ok(MEMBERS, &q("")).await;
    assert_eq!(
        (&body["admins"], &body["members"]),
        (&json!([]), &json!([]))
    );
    assert!(body.get("viewer").is_none(), "{body}");
    // Its admin first, then each holding a role; the rest by DID.
    let body = w.ok_as(MEMBERS, &q("")).await;
    assert_eq!(found(&body, "admins"), [me, CAROL]);
    assert_eq!(body["admins"][1]["role"], "Moderator");
    assert_eq!(found(&body, "members"), [ALICE, BOB, ERIN]);
    assert_eq!(body["members"][0]["displayName"], "Alice Ride");
    assert_eq!(body["members"][2]["handle"], "erin.host.test", "{body}");
    assert_eq!(found(&body, "requests"), [DAVE, FRANK]);
    assert_eq!(body["requests"][0]["handle"], "dave.host.test");
    assert_eq!(body["requests"][0]["message"], "New in town.");
    assert_eq!(
        body["counts"],
        json!({"all": 5, "admins": 2, "members": 3, "requests": 2})
    );
    assert!(body.get("cursor").is_none(), "{body}");

    // A page of members at a time, after the cursor's DID.
    let body = w.ok_as(MEMBERS, &q("&limit=2")).await;
    assert_eq!(found(&body, "members"), [ALICE, BOB]);
    assert_eq!(body["cursor"], BOB);
    let body = w
        .ok_as(MEMBERS, &q(&format!("&limit=2&cursor={BOB}")))
        .await;
    assert_eq!(found(&body, "members"), [ERIN]);
    assert!(body.get("cursor").is_none(), "{body}");

    // By what their handle or name holds, members and requests alike.
    let body = w.ok_as(MEMBERS, &q("&q=%20RIDE%20")).await;
    assert_eq!(found(&body, "members"), [ALICE]);
    assert_eq!(body["admins"], json!([]));
    assert_eq!(found(&body, "requests"), [DAVE]);
    assert_eq!(body["requests"][0]["displayName"], "Dave Rider");
    assert!(body["requests"][0]["avatar"].is_string(), "{body}");
    let body = w.ok_as(MEMBERS, &q("&q=dave.host")).await;
    assert_eq!(found(&body, "requests"), [DAVE]);
    assert_eq!(body["members"], json!([]));
    let body = w.ok_as(MEMBERS, &q("&q=nobody")).await;
    assert!(body.get("requests").is_none(), "{body}");
    assert_eq!(body["counts"]["requests"], 0);
    let body = w.ok_as(MEMBERS, &q("&q=%20")).await;
    assert_eq!(found(&body, "members"), [ALICE, BOB, ERIN]);

    // Its profile: its first members, and how many asked.
    let body = w.ok_as(PROFILE, &format!("actor={GROUP}")).await;
    let g = &body["group"];
    assert_eq!(g["handle"], "riders.groups.test", "{g}");
    assert_eq!(g["joinPolicy"], "request");
    assert_eq!(g["requestCount"], 2, "{g}");
    assert_eq!(found(g, "members"), [me, CAROL, ALICE, BOB, ERIN]);
    assert_eq!(g["viewer"]["role"], "Admin");
    assert_eq!(g["viewer"]["lastAdmin"], true);
    assert_eq!(g["viewer"]["manageUrl"], "https://riders.groups.test");
    assert_eq!(body["galleryCount"], 0);

    // The groups a person is in, as they show on their profile: to
    // another member, and to themselves; not to one signed out.
    let body = w.ok_as(PROFILE, &format!("actor={ALICE}")).await;
    assert_eq!(found(&body, "groups"), [GROUP]);
    assert_eq!(body["groups"][0]["displayName"], "Riders");
    let body = w.ok_as(PROFILE, &format!("actor={me}")).await;
    assert_eq!(found(&body, "groups"), [GROUP]);
    let body = w.ok(PROFILE, &format!("actor={ALICE}")).await;
    assert!(body.get("groups").is_none(), "{body}");
}

#[tokio::test]
async fn an_admin_is_asked_for_a_picture_their_group_lacks_until_they_dismiss_it() {
    let w = world().await;
    let mine = format!("member={}", w.did);
    let notice = |body: &Value| body["groups"][0]["viewer"].get("avatarNotice").cloned();

    // A moderator, who cannot give the group a picture, is not asked.
    let mut members = roster(&w);
    members[0] = member(&w.did, &["member", "mod"], None);
    keep(
        &w,
        &Group {
            avatar: None,
            ..riders(members, Vec::new())
        },
    );
    let body = w.ok_as(LIST, &mine).await;
    assert_eq!(notice(&body), None, "{body}");

    // Its admin is, by a notice they dismiss as Home's other cards.
    keep(
        &w,
        &Group {
            avatar: None,
            ..riders(roster(&w), Vec::new())
        },
    );
    let body = w.ok_as(LIST, &mine).await;
    let asked = format!("groupAvatar-{GROUP}");
    let want = json!({"notice": asked, "dismissed": false});
    assert_eq!(notice(&body), Some(want), "{body}");
    let dismissed = json!({"preference": {
        "$type": "social.grain.actor.defs#dismissedNoticesPref",
        "items": [{"notice": asked}],
    }});
    let (status, said) = w
        .call_as("social.grain.actor.setPreference", dismissed)
        .await;
    assert_eq!(status, 200, "{said}");
    let body = w.ok_as(LIST, &mine).await;
    assert_eq!(notice(&body).unwrap()["dismissed"], true, "{body}");

    // Once it has a picture, nobody is asked.
    keep_group(&w, roster(&w), Vec::new());
    let body = w.ok_as(LIST, &mine).await;
    assert_eq!(notice(&body), None, "{body}");
}

#[tokio::test]
async fn a_members_only_pool_is_paged_with_its_favorites_and_comments() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.clone();
    let alices = format!("at://{ALICE}/social.grain.gallery/g1");
    let bobs = format!("at://{BOB}/social.grain.gallery/g2");
    let mut records = pooled_gallery(ALICE, "g1", 1, Some("Fog over the bay"));
    // Where it was, as a gallery moved into the pool keeps it.
    records[0].value["location"] = json!({"value": VENUE, "name": "Ocean Beach"});
    records[0].value["address"] = json!({"country": "US", "locality": "San Francisco"});
    // A second photo, put before the first.
    records[2].value["position"] = 1.into();
    let photo = format!("at://{ALICE}/social.grain.photo/g1b");
    let first = json!({"photo": blob(), "aspectRatio": {"width": 1, "height": 1}});
    records.push(pooled(ALICE, "social.grain.photo", "g1b", 1, first));
    let item = json!({"gallery": alices, "item": photo, "position": 0});
    records.push(pooled(ALICE, "social.grain.gallery.item", "g1b", 1, item));
    // Its EXIF, named by its URI in the space, as a moved photo's is.
    let in_space = format!(
        "{}/{ALICE}/social.grain.photo/g1b",
        grain::space::pool(GROUP)
    );
    let exif =
        json!({"photo": in_space, "make": "Ricoh", "iSO": 400_000_000, "fNumber": 2_800_000});
    records.push(pooled(ALICE, "social.grain.photo.exif", "e1", 1, exif));
    // An item of a photo the pool holds none of, left out.
    let lost = format!("at://{ALICE}/social.grain.photo/gone");
    let item = json!({"gallery": alices, "item": lost, "position": 2});
    records.push(pooled(ALICE, "social.grain.gallery.item", "g1c", 1, item));
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let mut records = pooled_gallery(BOB, "g2", 2, None);
    let fav = json!({"subject": alices});
    records.push(pooled(BOB, "social.grain.favorite", "f1", 3, fav.clone()));
    w.index.keep_pool_repo(GROUP, BOB, &records).unwrap();
    let mine = [
        pooled(&me, "social.grain.favorite", "f2", 3, fav.clone()),
        pooled(&me, "social.grain.favorite", "f3", 3, fav),
        pooled(
            &me,
            "social.grain.comment",
            "c1",
            3,
            json!({"subject": alices, "text": "Lovely."}),
        ),
    ];
    w.index.keep_pool_repo(GROUP, &me, &mine).unwrap();

    // The group's own feed, a gallery a page, the latest first.
    let query = format!("actor={GROUP}&limit=1");
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [bobs.as_str()]);
    assert_eq!(body["items"][0]["favCount"], 0);
    assert!(body["items"][0].get("viewer").is_none(), "{body}");
    let cursor = body["cursor"].as_str().unwrap().replace(':', "%3A");
    let body = w
        .feed_as("actor", &format!("{query}&cursor={cursor}"))
        .await;
    assert_eq!(uris(&body, "items"), [alices.as_str()]);
    let g = &body["items"][0];
    assert_eq!(g["description"], "Fog over the bay", "{g}");
    assert_eq!(
        (&g["location"], &g["address"]["locality"]),
        (
            &json!({"value": VENUE, "name": "Ocean Beach"}),
            &json!("San Francisco")
        ),
        "{g}"
    );
    assert!(g["locationDisplay"].is_string(), "{g}");
    assert_eq!(g["favCount"], 2, "{g}");
    assert_eq!(g["commentCount"], 1, "{g}");
    let fav = format!("at://{me}/social.grain.favorite/f2");
    let fav3 = format!("at://{me}/social.grain.favorite/f3");
    assert!([fav, fav3].contains(&g["viewer"]["fav"].as_str().unwrap().to_string()));
    assert_eq!(g["items"][0]["uri"], photo, "{g}");
    let exif = &g["items"][0]["exif"];
    assert_eq!(
        (&exif["make"], &exif["iSO"], &exif["fNumber"]),
        (&json!("Ricoh"), &json!(400), &json!("f/2.8")),
        "{g}"
    );
    assert!(g["items"][1].get("exif").is_none(), "{g}");
    assert_eq!(g["items"][1]["alt"], "fog");
    assert_eq!(g["items"].as_array().unwrap().len(), 2, "{g}");
    assert!(
        g["items"][0]["thumb"]
            .as_str()
            .unwrap()
            .starts_with("https://grain.test/group-picture/"),
        "{g}"
    );
    assert!(body.get("cursor").is_none(), "{body}");
    // To one signed out, nothing.
    let body = w.feed("actor", &format!("actor={GROUP}")).await;
    assert_eq!(body["items"], json!([]));

    // The Groups feed pages through it too, each with its group.
    let body = w.feed_as("groups", "limit=1").await;
    assert_eq!(uris(&body, "items"), [bobs.as_str()]);
    assert_eq!(body["items"][0]["inGroup"]["did"], GROUP);
    let cursor = body["cursor"].as_str().unwrap().replace(':', "%3A");
    let body = w
        .feed_as("groups", &format!("limit=1&cursor={cursor}"))
        .await;
    assert_eq!(uris(&body, "items"), [alices.as_str()]);

    // A gallery's page, to a member, with its group; its size, to them.
    let encoded = alices.replace(':', "%3A").replace('/', "%2F");
    let path = format!("/xrpc/social.grain.gallery.getGallery?gallery={encoded}");
    let (status, page) = w.get_as(&path).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["gallery"]["inGroup"]["did"], GROUP, "{page}");
    assert_eq!(page["gallery"]["favCount"], 2, "{page}");
    let body = w.ok_as(PROFILE, &format!("actor={GROUP}")).await;
    assert_eq!(body["galleryCount"], 2);
}

#[tokio::test]
async fn a_members_only_pool_leaves_out_authors_grain_does_not_show() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    // Erin left the group, though her host may still name her a writer.
    let members = roster(&w).into_iter().filter(|m| m.did != ERIN).collect();
    keep_group(&w, members, Vec::new());
    let gallery = |did: &str, rkey: &str| format!("at://{did}/social.grain.gallery/{rkey}");
    let (alices, bobs, carols) = (
        gallery(ALICE, "g1"),
        gallery(BOB, "g2"),
        gallery(CAROL, "g3"),
    );
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let mut records = pooled_gallery(BOB, "g2", 2, None);
    let fav = json!({"subject": alices});
    records.push(pooled(BOB, "social.grain.favorite", "f1", 3, fav));
    w.index.keep_pool_repo(GROUP, BOB, &records).unwrap();
    let records = pooled_gallery(CAROL, "g3", 3, None);
    w.index.keep_pool_repo(GROUP, CAROL, &records).unwrap();
    let records = pooled_gallery(ERIN, "g4", 4, None);
    w.index.keep_pool_repo(GROUP, ERIN, &records).unwrap();

    let query = format!("actor={GROUP}");
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [&*carols, &*bobs, &*alices]);
    assert_eq!(body["items"][2]["favCount"], 1, "{body}");

    // Bob taken down here, Carol deactivated at her host: their galleries
    // and Bob's favorite leave with them.
    w.index.take_down(BOB).unwrap();
    w.index.track(CAROL).unwrap();
    w.index.set_host_status(CAROL, Some("deactivated")).unwrap();
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [&*alices]);
    assert_eq!(body["items"][0]["favCount"], 0, "{body}");
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["galleryCount"], 1, "{body}");
    let encoded = bobs.replace(':', "%3A").replace('/', "%2F");
    let path = format!("/xrpc/social.grain.gallery.getGallery?gallery={encoded}");
    let (_, page) = w.get_as(&path).await;
    assert!(page["gallery"].get("inGroup").is_none(), "{page}");
}

#[tokio::test]
async fn a_members_only_pool_leaves_out_what_its_group_took_down() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    let me = w.did.clone();
    let alices = format!("at://{ALICE}/social.grain.gallery/g1");
    let bobs = format!("at://{BOB}/social.grain.gallery/g2");
    let rude = format!("at://{me}/social.grain.comment/c2");
    let down = |uri: &str| (uri.to_string(), "!takedown".to_string());
    keep_group(&w, roster(&w), vec![down(&bobs), down(&rude)]);
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let records = pooled_gallery(BOB, "g2", 2, None);
    w.index.keep_pool_repo(GROUP, BOB, &records).unwrap();
    let said = |rkey: &str, text: &str| {
        let comment = json!({"subject": alices, "text": text});
        pooled(&me, "social.grain.comment", rkey, 3, comment)
    };
    let mine = [said("c1", "Lovely."), said("c2", "Not lovely.")];
    w.index.keep_pool_repo(GROUP, &me, &mine).unwrap();

    // Bob's gallery, and the comment the group took down, are left out of
    // the feed and the counts.
    let query = format!("actor={GROUP}");
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [alices.as_str()]);
    assert_eq!(body["items"][0]["commentCount"], 1, "{body}");
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["galleryCount"], 1, "{body}");
}

#[tokio::test]
async fn groups_are_listed_a_page_at_a_time() {
    let w = world().await;
    keep_group(&w, roster(&w), Vec::new());
    let public = Group {
        did: OTHER.into(),
        display_name: Some("Gravel".into()),
        galleries: "public".into(),
        roles: json!({}),
        members: vec![member(ALICE, &[], None), member(&w.did, &[], None)],
        ..Group::default()
    };
    w.index.keep_group(&public).unwrap();
    let hills = Group {
        did: HILLS.into(),
        display_name: Some("Hills".into()),
        galleries: "members".into(),
        pool: Some(grain::space::pool(HILLS)),
        roles: json!({}),
        members: vec![member(ALICE, &[], None)],
        ..Group::default()
    };
    w.index.keep_group(&hills).unwrap();
    w.declaration(OTHER, "create");
    w.declaration(HILLS, "create");
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();

    let body = w.ok(LIST, "limit=1").await;
    assert_eq!(found(&body, "groups"), [GROUP]);
    let cursor = body["cursor"].as_str().unwrap().replace(':', "%3A");
    let body = w.ok(LIST, &format!("limit=2&cursor={cursor}")).await;
    assert_eq!(found(&body, "groups"), [OTHER, HILLS]);
    assert!(body.get("cursor").is_none(), "{body}");
    // Its card's faces: the first members, the viewer first, and how many
    // there are, to a member alone.
    let body = w.ok_as(LIST, "limit=1").await;
    let g = &body["groups"][0];
    assert_eq!(found(g, "members"), [w.did.as_str(), CAROL, ALICE]);
    assert_eq!(g["memberCount"], 5, "{g}");
    let body = w.ok(LIST, "limit=1").await;
    assert!(body["groups"][0].get("members").is_none(), "{body}");
    // Of an account: the groups it is in whose galleries Grain reads,
    // public or members-only, by name; of one the index does not know,
    // none.
    let body = w.ok(LIST, &format!("member={ALICE}")).await;
    assert_eq!(found(&body, "groups"), [OTHER, HILLS, GROUP]);
    // An `@` before a handle, as `/profile/@handle/members` passes it on.
    let body = w.ok(LIST, "member=%40alice.test").await;
    assert_eq!(found(&body, "groups"), [OTHER, HILLS, GROUP]);
    // A new gallery's Post to: where each takes it, a public group's
    // beside a submission, a members-only one's into its pool.
    let body = w.ok_as(LIST, &format!("member={}", w.did)).await;
    let posts: Vec<&Value> = body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| &g["viewer"]["post"])
        .collect();
    assert_eq!(
        posts,
        [&json!({"submission": OTHER}), &json!({"pool": GROUP})],
        "{body}"
    );
    let body = w.ok_as(MEMBERS, "group=@riders.groups.test").await;
    assert_eq!(found(&body, "admins"), [w.did.as_str(), CAROL]);
    let body = w
        .ok("social.grain.group.getRules", "group=@riders.groups.test")
        .await;
    assert_eq!(body["group"]["did"], GROUP, "{body}");
    let body = w.ok(LIST, "member=nobody.test").await;
    assert_eq!(body["groups"], json!([]));
}

#[tokio::test]
async fn groups_many_share_in_lately_are_browsed_first() {
    let w = world().await;
    // Riders: Alice and Carol each shared a gallery in its pool, a day
    // before now.
    keep_group(&w, roster(&w), Vec::new());
    for (did, rkey) in [(ALICE, "g1"), (CAROL, "g2")] {
        let mut records = pooled_gallery(did, rkey, 0, None);
        for r in &mut records {
            r.created_at = "2026-10-30T12:00:00.000Z".into();
        }
        w.index.keep_pool_repo(GROUP, did, &records).unwrap();
    }
    let keep = |did: &str, join: &str, galleries: &str, members: Vec<Member>| {
        let group = Group {
            did: did.into(),
            join_policy: Some(join.into()),
            galleries: galleries.into(),
            roles: json!({}),
            members,
            ..Group::default()
        };
        w.index.keep_group(&group).unwrap();
        w.declaration(did, "create");
    };
    // Gravel, where Bob alone shares, now; Quiet, where nobody has yet;
    // one not connected and one members-only by invite alone, which lead
    // anyone outside them nowhere.
    const QUIET: &str = "did:plc:quiet";
    const UNCONNECTED: &str = "did:plc:unconnected";
    const INVITED: &str = "did:plc:invited";
    keep(OTHER, "open", "public", vec![member(BOB, &[], None)]);
    keep(QUIET, "open", "public", vec![member(BOB, &[], None)]);
    keep(UNCONNECTED, "open", "none", Vec::new());
    keep(
        INVITED,
        "invite",
        "members",
        vec![member(&w.did, &[], None)],
    );
    let gallery = w.gallery(BOB, "g3", "Gravel");
    let shared = json!({"group": OTHER, "gallery": gallery, "createdAt": NOW});
    let submission = w.put(BOB, "social.grain.group.submission", "s1", shared);

    // Two sharing a day ago lead one sharing now; one sharing at all leads
    // none.
    let body = w.ok(LIST, "").await;
    assert_eq!(found(&body, "groups"), [GROUP, OTHER, QUIET]);
    // The invite-only group to its member, ranked last as nobody shared
    // in it.
    let body = w.ok_as(LIST, "").await;
    assert_eq!(found(&body, "groups"), [GROUP, OTHER, QUIET, INVITED]);
    // Its one gallery taken back, Gravel is as quiet as Quiet.
    w.index.delete(&submission).unwrap();
    let body = w.ok(LIST, "").await;
    assert_eq!(found(&body, "groups"), [GROUP, QUIET, OTHER]);
}

#[tokio::test]
async fn a_takedown_and_a_new_member_are_told_as_notices() {
    let w = world().await;
    keep_group(&w, roster(&w), Vec::new());
    let gallery = w.gallery(ALICE, "g1", "Fog");
    let submission = w.put(
        ALICE,
        "social.grain.group.submission",
        "s1",
        json!({"group": GROUP, "gallery": gallery, "createdAt": NOW}),
    );
    // Read again: Dave let in, and a takedown of Alice's submission, of a
    // gallery by Bob, and of what is no gallery nor submission.
    let mut members = roster(&w);
    members.push(member(DAVE, &["member"], None));
    let labels = vec![
        (submission, "!takedown".to_string()),
        (
            format!("at://{BOB}/social.grain.gallery/g9"),
            "!takedown".to_string(),
        ),
        (
            format!("at://{BOB}/social.grain.photo/p1"),
            "!takedown".to_string(),
        ),
        (ALICE.to_string(), "spam".to_string()),
    ];
    keep_group(&w, members, labels);
    let mut notices: Vec<(String, String, Option<String>)> = w.index.read(|db| {
        let sql = "SELECT recipient, reason, on_uri FROM group_notice WHERE recipient = ?1";
        let mut stmt = db.prepare(sql).unwrap();
        let mut all = Vec::new();
        for did in [ALICE, BOB, CAROL, DAVE, ERIN] {
            let rows = stmt.query_map([did], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
            all.extend(rows.unwrap().map(Result::unwrap));
        }
        all
    });
    notices.sort();
    assert_eq!(
        notices,
        [
            (ALICE.into(), "group-removed".into(), Some(gallery)),
            (
                BOB.into(),
                "group-removed".into(),
                Some(format!("at://{BOB}/social.grain.gallery/g9"))
            ),
            (DAVE.into(), "group-admitted".into(), None),
        ]
    );
    // Each is in its recipient's log, and no one else's.
    let logged = |did: &str| -> Vec<String> {
        let log = w.index.log(did, Some(0), 100).unwrap();
        log.entries.into_iter().filter_map(|e| e.reason).collect()
    };
    assert_eq!(logged(ALICE), ["group-removed"]);
    assert_eq!(logged(BOB), ["group-removed"]);
    assert_eq!(logged(DAVE), ["group-admitted"]);
    assert!(logged(CAROL).is_empty() && logged(ERIN).is_empty());
}

#[tokio::test]
async fn connecting_and_pictures_refuse_what_this_server_cannot_do() {
    let w = world().await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let status = async |url: String| http.get(url).send().await.unwrap().status().as_u16();
    let ctx = || net::ctx(w._dir.path(), &[]);
    let index = || Some(Arc::new(Index::memory().unwrap()));
    let groups = |base: &str| {
        let key = grain::crypto::P256Key::generate();
        Some(Arc::new(grain_serve::groups::Groups::new(
            &ctx(),
            base,
            key,
            b"k",
        )))
    };

    // A server reading no groups: no connecting, and no pictures, though
    // signed by it.
    let cdn = Cdn::default().with_spaces("https://grain.test", b"k");
    let none = common::served_app(App {
        index: index(),
        cdn: cdn.clone(),
        ..App::bare(ctx())
    })
    .await;
    for path in [
        "/groups/connect?group=riders.test",
        "/groups/connect/callback?state=s",
    ] {
        assert_eq!(status(format!("{}{path}", none.base)).await, 501, "{path}");
    }
    let picture = |kind: &str| {
        let url = cdn.space_url(GROUP, kind, ALICE, BLOB).unwrap();
        url.replacen("https://grain.test", &none.base, 1)
    };
    for kind in ["meta", "avatar"] {
        assert_eq!(status(picture(kind)).await, 404, "{kind}");
    }
    // One reading groups with no index to keep them in: no connecting.
    let unindexed = common::served_app(App {
        groups: groups("https://grain.test"),
        ..App::bare(ctx())
    })
    .await;
    let path = format!("{}/groups/connect?group=riders.test", unindexed.base);
    assert_eq!(status(path).await, 501);

    // One that reads groups: none for a name no account answers to, nor
    // a browser that started nothing; and one whose host refuses Grain's
    // request says so, though the group declared nothing and Grain never
    // read it, as one whose face is its members' alone from the start.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let reads = common::served_on(
        listener,
        App {
            index: index(),
            groups: groups(&base),
            ..App::bare(ctx())
        },
    );
    let path = format!("{}/groups/connect?group=%40nobody.invalid", reads.base);
    assert_eq!(status(path).await, 400);
    let path = format!("{}/groups/connect/callback?state=s", reads.base);
    assert_eq!(status(path).await, 400);
    let path = format!("{}/groups/connect?group={}", reads.base, w.did);
    assert_eq!(status(path).await, 502);
}

/// What of `body` is not where the viewer stands.
fn face(body: &Value) -> Value {
    let mut face = body.clone();
    face.as_object_mut().unwrap().remove("viewer");
    face
}

#[tokio::test]
async fn a_groups_face_is_anyones_while_it_is_declared_and_its_members_alone_after() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    keep_group(&w, roster(&w), Vec::new());
    // A Grain profile, as signing in to Grain as the group makes one: the
    // face its host gives it shows over it.
    w.described(GROUP, "Grainy", "Made by Grain's setup.");
    let profile = format!("actor={GROUP}");
    // Found by its face as its host shows it, not by the Grain profile.
    let searched = "q=rides%20town";
    const SEARCH: &str = "social.grain.actor.searchActors";

    // Declared: its face to anyone, and it is found.
    let body = w.ok(PROFILE, &profile).await;
    assert_eq!(body["displayName"], "Riders", "{body}");
    assert_eq!(body["description"], "Rides out of town.");
    let avatar = body["avatar"].as_str().unwrap();
    assert!(
        avatar.starts_with("https://grain.test/group-picture/"),
        "{body}"
    );
    assert!(body.get("avatarThumb").is_none(), "{body}");
    let g = &body["group"];
    assert_eq!(
        (&g["displayName"], &g["joinPolicy"], &g["galleries"]),
        (&json!("Riders"), &json!("request"), &json!("members"))
    );
    assert_eq!(found(&w.ok(LIST, "").await, "groups"), [GROUP]);
    let body = w.ok(SEARCH, searched).await;
    assert_eq!(found(&body, "items"), [GROUP]);
    let item = &body["items"][0];
    assert_eq!(
        (&item["displayName"], &item["description"]),
        (&json!("Riders"), &json!("Rides out of town.")),
        "{body}"
    );
    assert_eq!(w.ok(SEARCH, "q=grainy").await["items"], json!([]));
    let body = w.ok(MEMBERS, &format!("group={GROUP}")).await;
    assert_eq!(body["group"]["displayName"], "Riders");

    // Its host deletes it as its face turns members-only: at once, anyone
    // but a member sees its handle alone, and nothing lists it.
    w.declaration(GROUP, "delete");
    let body = w.ok(PROFILE, &profile).await;
    let url = "https://riders.groups.test";
    let bare = json!({"did": GROUP, "handle": "riders.groups.test", "url": url});
    assert_eq!(body["group"], bare, "{body}");
    for key in [
        "displayName",
        "description",
        "avatar",
        "avatarThumb",
        "galleryCount",
        "followersCount",
        "followsCount",
    ] {
        assert!(body.get(key).is_none(), "{key}: {body}");
    }
    assert_eq!(body["handle"], "riders.groups.test");
    assert_eq!(w.ok(LIST, "").await["groups"], json!([]));
    let body = w.ok(LIST, &format!("member={ALICE}")).await;
    assert_eq!(body["groups"], json!([]));
    assert_eq!(w.ok(SEARCH, searched).await["items"], json!([]));
    let body = w.ok(MEMBERS, &format!("group={GROUP}")).await;
    assert_eq!(
        body["group"],
        json!({"did": GROUP, "handle": "riders.groups.test"})
    );
    // A member sees it whole, and has it listed.
    let body = w.ok_as(PROFILE, &profile).await;
    assert_eq!(body["displayName"], "Riders", "{body}");
    assert_eq!(body["group"]["description"], "Rides out of town.");
    assert_eq!(body["group"]["viewer"]["member"], true);
    assert_eq!(body["galleryCount"], 0);
    assert_eq!(found(&w.ok_as(LIST, "").await, "groups"), [GROUP]);
    let body = w.ok_as(LIST, &format!("member={ALICE}")).await;
    assert_eq!(found(&body, "groups"), [GROUP]);
    let body = w.ok_as(MEMBERS, &format!("group={GROUP}")).await;
    assert_eq!(body["group"]["displayName"], "Riders");

    // Declared again: its face is anyone's again.
    w.declaration(GROUP, "create");
    let body = w.ok(PROFILE, &profile).await;
    assert_eq!(body["group"]["displayName"], "Riders", "{body}");
    assert_eq!(found(&w.ok(LIST, "").await, "groups"), [GROUP]);
}

#[tokio::test]
async fn one_asking_to_join_a_members_only_group_sees_its_handle_and_where_they_stand() {
    let w = world().await;
    // Never declared: its host let only its members read its face. The
    // viewer asked to join it, and it pools its members' public galleries.
    let shade = Group {
        did: OTHER.into(),
        handle: Some("shade.groups.test".into()),
        display_name: Some("Shade".into()),
        description: Some("Quiet rides.".into()),
        join_policy: Some("approval".into()),
        galleries: "public".into(),
        member_count: Some(1),
        roles: json!({"member": {"name": "member", "default": true, "actions": []}}),
        members: vec![member(ALICE, &["member"], None)],
        requests: vec![Request {
            did: w.did.clone(),
            handle: None,
            message: None,
            created_at: at(1),
        }],
        ..Group::default()
    };
    w.index.keep_group(&shade).unwrap();
    let gallery = w.gallery(ALICE, "g1", "Fog");
    w.put(
        ALICE,
        "social.grain.group.submission",
        "s1",
        json!({"group": OTHER, "gallery": gallery, "createdAt": NOW}),
    );

    let body = w.ok_as(PROFILE, &format!("actor={OTHER}")).await;
    let g = &body["group"];
    assert_eq!(
        face(g),
        json!({"did": OTHER, "handle": "shade.groups.test", "url": "https://shade.groups.test"}),
        "{body}"
    );
    assert_eq!(g["viewer"]["pending"], true, "{g}");
    assert_eq!(g["viewer"]["member"], false, "{g}");
    assert!(body.get("galleryCount").is_none(), "{body}");
    // Its pool is no one's but its members' to browse.
    let body = w.feed_as("actor", &format!("actor={OTHER}")).await;
    assert_eq!(body["items"], json!([]));
    // Nor is it listed, to them or to anyone signed out.
    assert_eq!(w.ok_as(LIST, "").await["groups"], json!([]));
    assert_eq!(w.ok(LIST, "").await["groups"], json!([]));
}

#[tokio::test]
async fn a_members_only_group_signed_in_as_itself_sees_its_own_face() {
    let w = world().await;
    // The viewer is the group: an app signed in as it, as a member signs
    // one in. Never declared, so its face is its members' alone, and it is
    // no member of itself.
    let own = Group {
        did: w.did.clone(),
        handle: Some("night.groups.test".into()),
        display_name: Some("Night shift".into()),
        description: Some("After dark.".into()),
        join_policy: Some("invite".into()),
        galleries: "public".into(),
        member_count: Some(1),
        roles: json!({"member": {"name": "member", "default": true, "actions": []}}),
        members: vec![member(ALICE, &["member"], None)],
        ..Group::default()
    };
    w.index.keep_group(&own).unwrap();

    let mine = format!("actor={}", w.did);
    let body = w.ok_as(PROFILE, &mine).await;
    assert_eq!(body["displayName"], "Night shift", "{body}");
    assert_eq!(body["group"]["displayName"], "Night shift", "{body}");
    assert_eq!(body["group"]["description"], "After dark.", "{body}");
    assert_eq!(body["group"]["joinPolicy"], "invite", "{body}");
    // To anyone else, signed out, its handle alone.
    let body = w.ok(PROFILE, &mine).await;
    assert_eq!(
        face(&body["group"]),
        json!({"did": w.did, "handle": "night.groups.test", "url": "https://night.groups.test"}),
        "{body}"
    );
}

#[tokio::test]
async fn a_gallery_a_group_posts_as_itself_is_on_its_page_with_its_face() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    keep_group(&w, roster(&w), Vec::new());
    // Signed in to Grain as itself, the group made a Grain profile and
    // posted a gallery in its own repo; Alice put one in its pool after.
    w.described(GROUP, "Grainy", "Made by Grain's setup.");
    let own = w.gallery(GROUP, "own", "From the club");
    let alices = format!("at://{ALICE}/social.grain.gallery/g1");
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let page = format!("actor={GROUP}");
    let has_face = |creator: &Value| {
        assert_eq!(creator["displayName"], "Riders", "{creator}");
        assert_eq!(creator["handle"], "riders.groups.test", "{creator}");
        let avatar = creator["avatar"].as_str().unwrap_or_default();
        assert!(
            avatar.starts_with("https://grain.test/group-picture/"),
            "{creator}"
        );
        assert!(creator.get("avatarThumb").is_none(), "{creator}");
    };

    // To a member, its page holds its own gallery beside its pool's, the
    // latest first, a page at a time across both.
    let body = w.feed_as("actor", &format!("{page}&limit=1")).await;
    assert_eq!(uris(&body, "items"), [alices.as_str()]);
    let cursor = body["cursor"].as_str().unwrap();
    let query = format!("{page}&limit=1&cursor={cursor}");
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [own.as_str()]);
    has_face(&body["items"][0]["creator"]);
    assert!(body["items"][0].get("inGroup").is_none(), "{body}");
    assert_eq!(w.ok_as(PROFILE, &page).await["galleryCount"], 2);
    // Its gallery's page names it by its face, not the Grain profile.
    let query = format!("gallery={own}");
    let body = w.ok("social.grain.gallery.getGallery", &query).await;
    has_face(&body["gallery"]["creator"]);

    // Signed out, its members-only pool is hidden, its own gallery not.
    let body = w.feed("actor", &page).await;
    assert_eq!(uris(&body, "items"), [own.as_str()]);
    has_face(&body["items"][0]["creator"]);
    assert_eq!(w.ok(PROFILE, &page).await["galleryCount"], 1);

    // Its face its members' alone: its gallery still on its page, named by
    // its handle alone.
    w.declaration(GROUP, "delete");
    let body = w.feed("actor", &page).await;
    assert_eq!(uris(&body, "items"), [own.as_str()]);
    let creator = &body["items"][0]["creator"];
    assert_eq!(creator["handle"], "riders.groups.test", "{creator}");
    for key in ["displayName", "avatar", "avatarThumb"] {
        assert!(creator.get(key).is_none(), "{key}: {creator}");
    }
    assert_eq!(w.ok(PROFILE, &page).await["galleryCount"], 1);
}

#[tokio::test]
async fn a_pooled_groups_galleries_are_public_or_members_only_as_its_pools_policy_says() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    keep_group(&w, roster(&w), Vec::new());
    // Alice's gallery in its pool, put in first; Erin's public one after.
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let alices = format!("at://{ALICE}/social.grain.gallery/g1");
    let erins = w.gallery(ERIN, "g2", "Hills");
    let submission = json!({"group": GROUP, "gallery": erins, "createdAt": at(2)});
    w.put(ERIN, "social.grain.group.submission", "s2", submission);
    let query = format!("actor={GROUP}");

    // Members-only: a gallery posted to it goes into its pool. Grain's
    // session may not set the pool's policy, so its admin is offered no
    // switch, and setting it is refused until they connect Grain again.
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "members", "{body}");
    assert!(body["group"]["viewer"].get("canSetGalleryMode").is_none());
    assert!(body["group"]["viewer"].get("membersOnlyUrl").is_none());
    assert_eq!(body["galleryCount"], 2, "{body}");
    let pool = json!({"pool": GROUP});
    assert_eq!(body["group"]["viewer"]["post"], pool, "{body}");
    let set = |mode: &str| json!({"group": GROUP, "mode": mode});
    let (status, body) = w.call_as(SET, set("public")).await;
    assert_eq!((status, &body["error"]), (400, &json!("ConnectAgain")));
    // Its page keeps both kinds, the pool's marked by its space, to a
    // member; to anyone else, none, its public galleries staying on their
    // authors' pages, and no count.
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [erins.as_str(), alices.as_str()]);
    assert!(body["items"][0].get("space").is_none(), "{body}");
    assert_eq!(body["items"][1]["space"], grain::space::pool(GROUP));
    assert!(body["items"][1].get("privateSpace").is_none(), "{body}");
    let body = w.feed("actor", &query).await;
    assert_eq!(body["items"], json!([]), "{body}");
    assert_eq!(w.ok(PROFILE, &query).await["galleryCount"], 0);
    let erin = format!("actor={ERIN}");
    let body = w.feed("actor", &erin).await;
    assert_eq!(uris(&body, "items"), [erins.as_str()]);
    // The Groups feed holds both too.
    let body = w.feed_as("groups", "").await;
    assert_eq!(uris(&body, "items"), [erins.as_str(), alices.as_str()]);

    // Its pool's policy read public: the whole pool is anyone's who sees
    // the group, beside the public galleries submitted to it, and a
    // gallery posted to it still goes into its pool.
    let public = Group {
        galleries: "public".into(),
        pool_public: true,
        pool_as_group: true,
        ..riders(roster(&w), Vec::new())
    };
    keep(&w, &public);
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "public", "{body}");
    assert_eq!(body["group"]["viewer"]["canPost"], true, "{body}");
    assert_eq!(body["group"]["viewer"]["post"], pool, "{body}");
    assert_eq!(body["galleryCount"], 2, "{body}");
    let body = w.ok(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "public", "{body}");
    assert_eq!(body["galleryCount"], 2, "{body}");
    let body = w.feed("actor", &query).await;
    assert_eq!(uris(&body, "items"), [erins.as_str(), alices.as_str()]);
    assert_eq!(body["items"][1]["space"], grain::space::pool(GROUP));
    let thumb = body["items"][1]["items"][0]["thumb"]
        .as_str()
        .unwrap_or_default();
    assert!(
        thumb.starts_with("https://grain.test/group-picture/"),
        "{body}"
    );
    // Its gallery's page too, to anyone, said to be in a public pool.
    let gallery = format!("gallery={alices}");
    let body = w.ok("social.grain.gallery.getGallery", &gallery).await;
    assert_eq!(body["gallery"]["inGroup"]["poolPublic"], true, "{body}");

    // A session Grain holds as the group that may set the pool's policy:
    // its admin is offered the switch.
    let session = grain::session::Session {
        did: GROUP.into(),
        handle: "riders.groups.test".into(),
        grant: grain::session::Grant::Password {
            service: String::new(),
            access_jwt: "e30.e30.sig".into(),
            refresh_jwt: "refresh".into(),
        },
    };
    let scope = format!("atproto {}", grain_serve::groups::connect::SET_POOL);
    w.index
        .connect_group(&session, &scope, Some(&w.did))
        .unwrap();
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["viewer"]["canSetGalleryMode"], true, "{body}");

    // Its policy read members-only again: the pool is its members' again.
    keep_group(&w, roster(&w), Vec::new());
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "members", "{body}");
    let body = w.feed("actor", &query).await;
    assert_eq!(body["items"], json!([]), "{body}");
    let path = format!("/xrpc/social.grain.gallery.getGallery?{gallery}");
    let (status, body) = w.get(&path).await;
    assert_ne!(status, 200, "{body}");
}

#[tokio::test]
async fn only_an_admin_sets_a_groups_gallery_mode_once_it_has_a_pool() {
    let w = world().await;
    // The viewer a plain member; Alice its admin.
    let members = vec![
        member(&w.did, &["member"], None),
        member(ALICE, &["member", "admin"], None),
    ];
    keep_group(&w, members, Vec::new());
    let set = |group: &str, mode: &str| json!({"group": group, "mode": mode});
    let (status, body) = w.call_as(SET, set(GROUP, "public")).await;
    assert_eq!(
        (status, &body["error"]),
        (403, &json!("Forbidden")),
        "{body}"
    );
    let body = w.ok_as(PROFILE, &format!("actor={GROUP}")).await;
    assert!(
        body["group"]["viewer"].get("canSetGalleryMode").is_none(),
        "{body}"
    );
    assert_eq!(body["group"]["galleries"], "members", "{body}");

    // Its admin, of a public group with no pool: made members-only at its
    // host.
    let shade = Group {
        did: OTHER.into(),
        galleries: "public".into(),
        roles: json!({"admin": {"name": "admin", "default": false, "actions": ["group.configure"]}}),
        members: vec![member(&w.did, &["admin"], None)],
        ..Group::default()
    };
    w.index.keep_group(&shade).unwrap();
    w.declaration(OTHER, "create");
    let (status, body) = w.call_as(SET, set(OTHER, "members")).await;
    assert_eq!((status, &body["error"]), (400, &json!("NoPool")), "{body}");
    let body = w.ok_as(PROFILE, &format!("actor={OTHER}")).await;
    assert!(
        body["group"]["viewer"].get("canSetGalleryMode").is_none(),
        "{body}"
    );
    assert_eq!(body["group"]["galleries"], "public", "{body}");

    // A group the index keeps none of, a way it has none of, and no one.
    let (status, body) = w.call_as(SET, set("did:plc:nobody", "public")).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &json!("NotFound")),
        "{body}"
    );
    let (status, body) = w.call_as(SET, set(GROUP, "secret")).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &json!("InvalidRequest")),
        "{body}"
    );
    let (status, body) = w.call_as(SET, set("riders", "public")).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &json!("InvalidRequest")),
        "{body}"
    );
    let (status, _) = w
        .served
        .post(&format!("/xrpc/{SET}"), &set(GROUP, "public"))
        .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_secret_group_never_posts_public_galleries() {
    let w = world().await;
    // Never declared, so its face is its members' alone, its galleries
    // kept public and no pool: the viewer its admin, and Alice a member
    // who posted a public gallery to it before.
    let roles = json!({
        "member": {"name": "member", "default": true, "actions": []},
        "admin": {"name": "admin", "default": false, "actions": ["group.configure"]},
    });
    let shade = |galleries: &str, pool: Option<String>| Group {
        did: OTHER.into(),
        handle: Some("shade.groups.test".into()),
        display_name: Some("Shade".into()),
        galleries: galleries.into(),
        pool,
        member_count: Some(2),
        roles: roles.clone(),
        members: vec![
            member(&w.did, &["member", "admin"], None),
            member(ALICE, &["member"], None),
        ],
        ..Group::default()
    };
    w.index.keep_group(&shade("public", None)).unwrap();
    let gallery = w.gallery(ALICE, "g1", "Fog");
    let submission = json!({"group": OTHER, "gallery": gallery, "createdAt": NOW});
    w.put(ALICE, "social.grain.group.submission", "s1", submission);
    let query = format!("actor={OTHER}");
    let mine = format!("member={}", w.did);
    let set = |mode: &str| json!({"group": OTHER, "mode": mode});

    // Members-only to its members, and nothing is posted to it, nor is it
    // offered to post to, until it has a pool.
    let body = w.ok_as(PROFILE, &query).await;
    let g = &body["group"];
    assert_eq!(g["galleries"], "members", "{body}");
    assert_eq!(g["viewer"]["canPost"], false, "{body}");
    assert!(g["viewer"].get("post").is_none(), "{body}");
    assert!(g["viewer"].get("canSetGalleryMode").is_none(), "{body}");
    assert_eq!(w.ok_as(LIST, &mine).await["groups"], json!([]));
    // Alice's gallery stays a public record of hers, naming the group to
    // its members alone.
    let alices = format!("actor={ALICE}");
    let body = w.feed("actor", &alices).await;
    assert_eq!(uris(&body, "items"), [gallery.as_str()]);
    assert!(body["items"][0].get("inGroup").is_none(), "{body}");
    let body = w.feed_as("actor", &alices).await;
    assert_eq!(body["items"][0]["inGroup"]["did"], OTHER, "{body}");

    // Its pool made: a gallery posted to it goes there, and its admin
    // cannot make it public.
    w.index
        .keep_group(&shade("members", Some(grain::space::pool(OTHER))))
        .unwrap();
    let body = w.ok_as(PROFILE, &query).await;
    let g = &body["group"];
    assert_eq!(g["viewer"]["post"], json!({"pool": OTHER}), "{body}");
    assert!(g["viewer"].get("canSetGalleryMode").is_none(), "{body}");
    assert_eq!(found(&w.ok_as(LIST, &mine).await, "groups"), [OTHER]);
    let (status, body) = w.call_as(SET, set("public")).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &json!("SecretGroup")),
        "{body}"
    );

    // Declared, its face anyone's: its admin may make it public once
    // Grain's session may set its pool's policy, which this one may not.
    w.declaration(OTHER, "create");
    let body = w.ok_as(PROFILE, &query).await;
    assert!(body["group"]["viewer"].get("canSetGalleryMode").is_none());
    let (status, body) = w.call_as(SET, set("public")).await;
    assert_eq!((status, &body["error"]), (400, &json!("ConnectAgain")));
    // Its pool's policy read public: posted to, a gallery still goes into
    // its pool, which anyone who sees the group reads.
    let public = Group {
        pool_public: true,
        ..shade("public", Some(grain::space::pool(OTHER)))
    };
    w.index.keep_group(&public).unwrap();
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "public", "{body}");
    assert_eq!(body["group"]["viewer"]["post"], json!({"pool": OTHER}));

    // Secret again: members-only again, whatever its pool's policy says.
    w.declaration(OTHER, "delete");
    let body = w.ok_as(PROFILE, &query).await;
    assert_eq!(body["group"]["galleries"], "members", "{body}");
    assert_eq!(body["group"]["viewer"]["post"], json!({"pool": OTHER}));
}

#[tokio::test]
async fn a_submission_counts_only_from_a_member_of_their_own_gallery() {
    let w = world().await;
    // A public group: the viewer its admin, Alice a member; Erin and
    // Frank not.
    let roles = json!({
        "member": {"name": "member", "default": true, "actions": []},
        "admin": {"name": "admin", "default": false, "actions": ["group.configure"]},
    });
    let group = Group {
        did: OTHER.into(),
        handle: Some("shade.groups.test".into()),
        display_name: Some("Shade".into()),
        galleries: "public".into(),
        member_count: Some(2),
        roles,
        members: vec![
            member(&w.did, &["member", "admin"], None),
            member(ALICE, &["member"], None),
        ],
        ..Group::default()
    };
    keep(&w, &group);
    let submit = |did: &str, rkey: &str, gallery: &str| {
        let submission = json!({"group": OTHER, "gallery": gallery, "createdAt": NOW});
        w.put(did, "social.grain.group.submission", rkey, submission);
    };
    let alices = w.gallery(ALICE, "a1", "Mine");
    submit(ALICE, "s1", &alices);
    // Alice names Erin's gallery, and Frank, no member, his own.
    let erins = w.gallery(ERIN, "e1", "Hers");
    submit(ALICE, "s2", &erins);
    let franks = w.gallery(FRANK, "f1", "His");
    submit(FRANK, "s3", &franks);

    // Only Alice's own is in the group, on its page and its authors'.
    let in_group = async |actor: &str| {
        let body = w.feed("actor", &format!("actor={actor}")).await;
        body["items"][0].get("inGroup").map(|g| g["did"].clone())
    };
    assert_eq!(in_group(ALICE).await, Some(json!(OTHER)));
    assert_eq!(in_group(ERIN).await, None);
    assert_eq!(in_group(FRANK).await, None);
    let body = w.feed("actor", &format!("actor={OTHER}")).await;
    assert_eq!(uris(&body, "items"), [alices.as_str()]);

    // Muting the group leaves out of the viewer's feeds only what is in it.
    let mute = json!({"group": OTHER});
    let (status, body) = w.call_as("social.grain.group.muteGroup", mute).await;
    assert_eq!(status, 200, "{body}");
    let mut recent = uris(&w.feed_as("recent", "").await, "items");
    recent.sort();
    let mut shown = vec![erins, franks];
    shown.sort();
    assert_eq!(recent, shown);
}

#[tokio::test]
async fn a_galleries_author_is_planned_its_move_into_a_members_only_pool() {
    const MOVE: &str = "social.grain.gallery.getMovePlan";
    let w = world().await;
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.clone();
    let record = json!({"title": "Fog", "description": "Out of town", "createdAt": at(1)});
    let gallery = w.put(&me, "social.grain.gallery", "g1", record);
    // Two photos, the second placed first; the other with its EXIF.
    let photo = |rkey: &str, alt: &str| {
        let record = json!({"photo": blob(), "alt": alt,
            "aspectRatio": {"width": 3, "height": 2}, "createdAt": at(1)});
        w.put(&me, "social.grain.photo", rkey, record)
    };
    let (fog, hills) = (photo("p1", "fog"), photo("p2", "hills"));
    for (rkey, item, position) in [("i1", &fog, 1), ("i2", &hills, 0)] {
        let record =
            json!({"gallery": gallery, "item": item, "position": position, "createdAt": at(1)});
        w.put(&me, "social.grain.gallery.item", rkey, record);
    }
    let exif = json!({"photo": fog, "createdAt": at(1), "iSO": 400000000, "make": "Ricoh"});
    w.put(&me, "social.grain.photo.exif", "e1", exif);
    let encoded = |uri: &str| uri.replace(':', "%3A").replace('/', "%2F");
    let query = format!("gallery={}", encoded(&gallery));

    // Submitted to no group: nowhere to move it.
    assert_eq!(w.ok_as(MOVE, &query).await, json!({}));

    // Submitted to the members-only group, which has its pool: the
    // gallery and its photos as they are, in order, each with its EXIF.
    let submission = json!({"group": GROUP, "gallery": gallery, "createdAt": at(2)});
    w.put(&me, "social.grain.group.submission", "s1", submission);
    let body = w.ok_as(MOVE, &query).await;
    assert_eq!(
        (&body["group"]["did"], &body["group"]["displayName"]),
        (&json!(GROUP), &json!("Riders")),
        "{body}"
    );
    assert_eq!(
        body["gallery"],
        json!({"$type": "social.grain.gallery", "title": "Fog", "description": "Out of town",
            "createdAt": at(1)})
    );
    let photos = body["photos"].as_array().unwrap();
    assert_eq!(
        photos[0],
        json!({"record": {"$type": "social.grain.photo", "photo": blob(), "alt": "hills",
            "aspectRatio": {"width": 3, "height": 2}, "createdAt": at(1)}})
    );
    assert_eq!(photos[1]["record"]["alt"], "fog");
    assert_eq!(
        photos[1]["exif"],
        json!({"$type": "social.grain.photo.exif", "photo": fog, "createdAt": at(1),
            "iSO": 400000000, "make": "Ricoh"})
    );

    // Another's gallery is not found; signed out, sign in.
    let theirs = w.put(
        ALICE,
        "social.grain.gallery",
        "g2",
        json!({"title": "Hers", "createdAt": at(1)}),
    );
    let path = format!("/xrpc/{MOVE}?gallery={}", encoded(&theirs));
    let (status, said) = w.get_as(&path).await;
    assert_eq!(
        (status, &said["error"]),
        (400, &json!("NotFound")),
        "{said}"
    );
    let (status, _) = w.get(&format!("/xrpc/{MOVE}?{query}")).await;
    assert_eq!(status, 401);

    // The author's PDS serving no spaces: it cannot be moved.
    let mut members = roster(&w);
    members[0].spaces = false;
    keep_group(&w, members, Vec::new());
    assert_eq!(w.ok_as(MOVE, &query).await, json!({}));
}

#[tokio::test]
async fn an_author_sees_their_galleries_in_groups_on_their_own_profile_those_they_left_too() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.clone();
    // A public gallery, posted first; then one in the group's pool, which
    // Alice favorites.
    let record = json!({"title": "Out", "createdAt": at(1)});
    let public = w.put(&me, "social.grain.gallery", "g0", record);
    let photo =
        json!({"photo": blob(), "aspectRatio": {"width": 1, "height": 1}, "createdAt": at(1)});
    let photo = w.put(&me, "social.grain.photo", "p0", photo);
    let item = json!({"gallery": public, "item": photo, "position": 0, "createdAt": at(1)});
    w.put(&me, "social.grain.gallery.item", "i0", item);
    let pooled_uri = format!("at://{me}/social.grain.gallery/g5");
    w.index
        .keep_pool_repo(GROUP, &me, &pooled_gallery(&me, "g5", 5, None))
        .unwrap();
    let fav = pooled(
        ALICE,
        "social.grain.favorite",
        "f1",
        6,
        json!({"subject": pooled_uri}),
    );
    w.index.keep_pool_repo(GROUP, ALICE, &[fav]).unwrap();
    let query = format!("actor={me}");

    // To me, both, the latest first, a page at a time; the pool's with
    // its group, where I am a member, and Alice's favorite.
    let body = w.feed_as("actor", &format!("{query}&limit=1")).await;
    assert_eq!(uris(&body, "items"), [pooled_uri.as_str()]);
    let g = &body["items"][0];
    assert_eq!(
        (
            &g["inGroup"]["displayName"],
            &g["inGroup"]["viewer"]["member"],
            &g["favCount"]
        ),
        (&json!("Riders"), &json!(true), &json!(1)),
        "{g}"
    );
    assert!(g["space"].is_string(), "{g}");
    let cursor = body["cursor"].as_str().unwrap().replace(':', "%3A");
    let body = w
        .feed_as("actor", &format!("{query}&limit=1&cursor={cursor}"))
        .await;
    assert_eq!(uris(&body, "items"), [public.as_str()]);
    assert!(body.get("cursor").is_none(), "{body}");
    assert_eq!(w.ok_as(PROFILE, &query).await["galleryCount"], 2);
    // To anyone else, the public one alone.
    let body = w.feed("actor", &query).await;
    assert_eq!(uris(&body, "items"), [public.as_str()]);
    let (_, profile) = w.get(&format!("/xrpc/{PROFILE}?{query}")).await;
    assert_eq!(profile["galleryCount"], 1, "{profile}");

    // I leave: my gallery stays mine to see, marked as of a group I am no
    // member of, with my own pictures and nothing its members said.
    let members = roster(&w).into_iter().filter(|m| m.did != me).collect();
    keep_group(&w, members, Vec::new());
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [pooled_uri.as_str(), public.as_str()]);
    let g = &body["items"][0];
    assert_eq!(
        (
            &g["inGroup"]["handle"],
            &g["inGroup"]["viewer"]["member"],
            &g["favCount"]
        ),
        (&json!("riders.groups.test"), &json!(false), &json!(0)),
        "{g}"
    );
    assert_eq!(g["items"].as_array().unwrap().len(), 1, "{g}");
    assert_eq!(w.ok_as(PROFILE, &query).await["galleryCount"], 2);
    // Its page opens to me, as such.
    let encoded = pooled_uri.replace(':', "%3A").replace('/', "%2F");
    let path = format!("/xrpc/social.grain.gallery.getGallery?gallery={encoded}");
    let (status, page) = w.get_as(&path).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(
        page["gallery"]["inGroup"]["viewer"]["member"], false,
        "{page}"
    );

    // Taken down by the group, it is gone from my profile too.
    let down = (pooled_uri.clone(), "!takedown".to_string());
    let members = roster(&w).into_iter().filter(|m| m.did != me).collect();
    keep_group(&w, members, vec![down]);
    let body = w.feed_as("actor", &query).await;
    assert_eq!(uris(&body, "items"), [public.as_str()]);
    assert_eq!(w.ok_as(PROFILE, &query).await["galleryCount"], 1);
}

#[tokio::test]
async fn an_authors_gallery_in_a_pool_is_planned_its_deletion_there() {
    const PLAN: &str = "/xrpc/social.grain.gallery.getDeletionPlan";
    let w = world().await;
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.clone();
    let pool = grain::space::pool(GROUP);
    let gallery = format!("at://{me}/social.grain.gallery/g5");
    // g5, its photo's EXIF, my favorite of it and comment on it; and g6,
    // which places a photo g5 places too, so that photo stays.
    let mut records = pooled_gallery(&me, "g5", 5, None);
    let shared = format!("at://{me}/social.grain.photo/p2");
    let shared_item = json!({"gallery": gallery, "item": shared, "position": 1});
    records.push(pooled(
        &me,
        "social.grain.gallery.item",
        "i2",
        5,
        shared_item,
    ));
    records.push(pooled(
        &me,
        "social.grain.photo",
        "p2",
        5,
        json!({"photo": blob()}),
    ));
    records.extend(pooled_gallery(&me, "g6", 6, None));
    let other = json!({"gallery": format!("at://{me}/social.grain.gallery/g6"), "item": shared});
    records.push(pooled(&me, "social.grain.gallery.item", "i3", 6, other));
    let photo = format!("at://{me}/social.grain.photo/g5");
    records.push(pooled(
        &me,
        "social.grain.photo.exif",
        "e5",
        5,
        json!({"photo": photo}),
    ));
    let said = json!({"subject": gallery});
    records.push(pooled(&me, "social.grain.favorite", "f5", 7, said.clone()));
    records.push(pooled(&me, "social.grain.comment", "c5", 7, said));
    w.index.keep_pool_repo(GROUP, &me, &records).unwrap();
    let encoded = |s: &str| s.replace(':', "%3A").replace('/', "%2F");
    let path = |g: &str| format!("{PLAN}?gallery={}", encoded(g));

    // Not in my repo but in the group's pool: planned there.
    let (status, plan) = w.get_as(&path(&gallery)).await;
    assert_eq!(status, 200, "{plan}");
    assert_eq!(plan["space"], pool);
    let writes: Vec<(&str, &str)> = plan["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            (
                w["collection"].as_str().unwrap(),
                w["rkey"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            ("social.grain.photo.exif", "e5"),
            ("social.grain.gallery.item", "g5"),
            ("social.grain.gallery.item", "i2"),
            ("social.grain.photo", "g5"),
            ("social.grain.favorite", "f5"),
            ("social.grain.comment", "c5"),
            ("social.grain.gallery", "g5"),
        ]
    );

    // Another's gallery in the pool, and one of mine nowhere: nothing to
    // plan; signed out, sign in.
    let records = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &records).unwrap();
    let hers = format!("at://{ALICE}/social.grain.gallery/g1");
    let nowhere = format!("at://{me}/social.grain.gallery/g9");
    for g in [&hers, &nowhere] {
        let (status, said) = w.get_as(&path(g)).await;
        assert_eq!(
            (status, &said["error"]),
            (400, &json!("NotFound")),
            "{g}: {said}"
        );
    }
    let (status, _) = w.get(&path(&gallery)).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_member_is_planned_the_deletion_of_all_their_galleries_in_a_pool() {
    const PLAN: &str = "social.grain.group.getPoolDeletionPlan";
    let w = world().await;
    keep_group(&w, roster(&w), Vec::new());
    let me = w.did.clone();
    let query = format!("group={GROUP}");

    // None of mine there: no count, nothing to plan.
    let body = w.ok_as(PROFILE, &format!("actor={GROUP}")).await;
    assert!(
        body["group"]["viewer"].get("galleryCount").is_none(),
        "{body}"
    );
    assert_eq!(w.ok_as(PLAN, &query).await["writes"], json!([]));

    // Two galleries of mine, my favorite of one and my comment on Alice's,
    // which stays; Alice's gallery, which stays.
    let mut records = pooled_gallery(&me, "g5", 5, None);
    records.extend(pooled_gallery(&me, "g6", 6, None));
    let mine = format!("at://{me}/social.grain.gallery/g5");
    let hers = format!("at://{ALICE}/social.grain.gallery/g1");
    records.push(pooled(
        &me,
        "social.grain.favorite",
        "f5",
        7,
        json!({"subject": mine}),
    ));
    records.push(pooled(
        &me,
        "social.grain.comment",
        "c1",
        7,
        json!({"subject": hers}),
    ));
    w.index.keep_pool_repo(GROUP, &me, &records).unwrap();
    let theirs = pooled_gallery(ALICE, "g1", 1, None);
    w.index.keep_pool_repo(GROUP, ALICE, &theirs).unwrap();

    let body = w.ok_as(PROFILE, &format!("actor={GROUP}")).await;
    assert_eq!(body["group"]["viewer"]["galleryCount"], 2, "{body}");
    let plan = w.ok_as(PLAN, &query).await;
    assert_eq!(plan["space"], grain::space::pool(GROUP));
    let writes: Vec<(&str, &str)> = plan["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            (
                w["collection"].as_str().unwrap(),
                w["rkey"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            ("social.grain.favorite", "f5"),
            ("social.grain.gallery.item", "g5"),
            ("social.grain.gallery.item", "g6"),
            ("social.grain.photo", "g5"),
            ("social.grain.photo", "g6"),
            ("social.grain.gallery", "g5"),
            ("social.grain.gallery", "g6"),
        ]
    );

    // More than one commit takes: the first part, galleries last.
    let many: Vec<_> = (0..120)
        .flat_map(|n| pooled_gallery(&me, &format!("m{n:03}"), 8, None))
        .collect();
    w.index.keep_pool_repo(GROUP, &me, &many).unwrap();
    let plan = w.ok_as(PLAN, &query).await;
    let writes = plan["writes"].as_array().unwrap();
    assert_eq!(writes.len(), 200);
    assert!(
        writes
            .iter()
            .all(|w| w["collection"] != "social.grain.gallery"),
        "{plan}"
    );

    // A group holding none of mine: nothing, and no space named; signed
    // out, sign in.
    let plan = w.ok_as(PLAN, &format!("group={OTHER}")).await;
    assert_eq!(plan, json!({"writes": []}));
    let (status, _) = w.get(&format!("/xrpc/{PLAN}?{query}")).await;
    assert_eq!(status, 401);
}

/// A post `rkey` of `did`'s in [`GROUP`]'s forum on redth.at, posted `n`
/// seconds in, with two pictures: one with its shape, one with its alt.
fn forum_post(did: &str, rkey: &str, n: u32) -> ForumPost {
    let images = json!([
        {"image": blob(), "alt": "", "aspectRatio": {"width": 3, "height": 2}},
        {"image": blob(), "alt": "A frisbee", "aspectRatio": {"width": 0, "height": 2}},
    ]);
    ForumPost {
        did: did.into(),
        rkey: rkey.into(),
        cid: cid(&format!("at://{did}/at.redth.forum.post/{rkey}")),
        value: json!({"$type": "at.redth.forum.post", "title": format!("Dog {rkey}"),
            "createdAt": at(n), "embed": {"$type": "at.redth.forum.post#images", "images": images}}),
        created_at: at(n),
    }
}

#[tokio::test]
async fn a_groups_posts_on_redthat_are_shown_as_its_forums_policy_has_them_read() {
    let w = world_with(Cdn::default().with_spaces("https://grain.test", b"k")).await;
    // Erin left; Bob's post the group took down, Carol's it hid.
    let members: Vec<Member> = roster(&w).into_iter().filter(|m| m.did != ERIN).collect();
    let post = |did: &str, rkey: &str| format!("at://{did}/at.redth.forum.post/{rkey}");
    let labels = vec![
        (post(BOB, "p2"), "!takedown".to_string()),
        (post(CAROL, "p3"), "!hide".to_string()),
    ];
    // Its forum one anyone may read, as a public circle's.
    let forum = |members: Vec<Member>, public: bool| Group {
        forum: Some(grain::space::forum(GROUP)),
        forum_public: public,
        ..riders(members, labels.clone())
    };
    keep(&w, &forum(members.clone(), true));
    let me = w.did.clone();
    let posted = [
        (ALICE, "p1", 1),
        (BOB, "p2", 2),
        (CAROL, "p3", 3),
        (ERIN, "p4", 4),
        (&*me, "p5", 5),
    ];
    for (did, rkey, n) in posted {
        let posts = [forum_post(did, rkey, n)];
        w.index.keep_forum_repo(GROUP, did, &posts).unwrap();
    }

    // Anyone sees them while its face is public, a page at a time, the
    // latest first.
    let query = format!("group={GROUP}&limit=1");
    let body = w.ok(FORUM, &query).await;
    assert_eq!(body["group"]["did"], GROUP, "{body}");
    assert_eq!(uris(&body, "posts"), [post(&me, "p5")]);
    let p = &body["posts"][0];
    assert_eq!(
        p["url"],
        format!("https://redth.at/c/riders.groups.test/{me}/p5")
    );
    assert_eq!(
        (&p["title"], &p["author"]["did"]),
        (&json!("Dog p5"), &json!(me))
    );
    assert_eq!(p["createdAt"], at(5));
    let (shaped, said) = (&p["images"][0], &p["images"][1]);
    let prefix = format!("https://grain.test/group-picture/{GROUP}/forum/{me}/{BLOB}/");
    assert!(
        shaped["thumb"].as_str().unwrap().starts_with(&prefix),
        "{p}"
    );
    assert_eq!(shaped["aspectRatio"], json!({"width": 3, "height": 2}));
    assert!(shaped.get("alt").is_none(), "{p}");
    assert_eq!(said["alt"], "A frisbee");
    assert!(said.get("aspectRatio").is_none(), "{p}");
    let cursor = body["cursor"].as_str().unwrap().replace(':', "%3A");
    let body = w.ok(FORUM, &format!("{query}&cursor={cursor}")).await;
    assert_eq!(uris(&body, "posts"), [post(ALICE, "p1")]);
    assert!(body.get("cursor").is_none(), "{body}");

    // Its face its members' alone: to anyone else, none; to a member, all.
    w.declaration(GROUP, "delete");
    let all = format!("group={GROUP}");
    assert_eq!(w.ok(FORUM, &all).await["posts"], json!([]));
    let body = w.ok_as(FORUM, &all).await;
    assert_eq!(uris(&body, "posts"), [post(&me, "p5"), post(ALICE, "p1")]);

    // Its face anyone's again, its forum members-only: to its members
    // alone still.
    keep(&w, &forum(members, false));
    assert_eq!(w.ok(FORUM, &all).await["posts"], json!([]));
    let body = w.ok_as(FORUM, &all).await;
    assert_eq!(uris(&body, "posts"), [post(&me, "p5"), post(ALICE, "p1")]);

    // Read as anyone, Grain reading no roster of the group: its writers'
    // posts, as its host keeps its writers to its members, Erin's too.
    keep(&w, &forum(Vec::new(), true));
    let body = w.ok(FORUM, &all).await;
    assert_eq!(
        uris(&body, "posts"),
        [post(&me, "p5"), post(ERIN, "p4"), post(ALICE, "p1")]
    );

    // A read that finds no forum Grain may read: its posts go with it.
    keep(&w, &riders(roster(&w), Vec::new()));
    assert_eq!(w.ok_as(FORUM, &all).await["posts"], json!([]));
}
