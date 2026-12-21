//! A private account's stories, as docs/private.md's "What Grain shows of
//! it" has them: written in its space, shown beside its public ones, merged
//! in order and paged by one cursor, to the account and the followers it
//! approved alone, and hidden at once from one who unfollows, blocks or is
//! blocked, is denied or taken out; and a story's clip, read from the space
//! and streamed by grain-serve to those it shows to until a stand-in Bunny
//! Stream, given it, says it plays, then played from Bunny, and one past
//! what the keeper reads not read whole nor given. Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

use super::super::chat::{Person, World, q, with_videos, with_videos_reading, world};
use super::{approve, comment, favorite, follow, profile, refresh, start, write};
use grain_serve::flags::{GATED, PRIVATE_ACCOUNTS, State};
use grain_serve::private::Kind;
use serde_json::{Value, json};

const STORIES: &str = "/xrpc/social.grain.story.getStories";
const STORY: &str = "/xrpc/social.grain.story.getStory";
const ARCHIVE: &str = "/xrpc/social.grain.story.getArchive";
const AUTHORS: &str = "/xrpc/social.grain.story.getAuthors";
const MARK: &str = "/xrpc/social.grain.story.markViewed";

/// A tiny PNG: one red pixel.
pub(super) fn png() -> Vec<u8> {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

/// `secs` ago.
fn ago(secs: u64) -> String {
    grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
}

pub(super) fn record(media: &Value, secs: u64) -> Value {
    json!({
        "$type": "social.grain.story",
        "media": media,
        "aspectRatio": {"width": 9, "height": 16},
        "createdAt": ago(secs),
    })
}

/// A story `who` made `secs` ago in their space, of `media`: its URI,
/// grain-serve told of it.
pub(super) async fn private_story(
    w: &World,
    who: &Person,
    space: &str,
    media: &Value,
    secs: u64,
) -> String {
    let made = write(w, who, space, "social.grain.story", record(media, secs)).await;
    refresh(w, who, &made).await;
    made
}

/// A public story `who` made `secs` ago, put in the index as the stream
/// would: its URI.
pub(super) fn public_story(w: &World, who: &Person, secs: u64) -> String {
    let uri = format!("at://{}/social.grain.story/{}", who.did, grain::keys::tid());
    let media = json!({"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}, "mimeType": "image/jpeg", "size": 1000});
    let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
    w.index.put(&uri, &cid, &record(&media, secs)).unwrap();
    uri
}

/// Each story's URI in `out`.
fn uris(out: &Value) -> Vec<String> {
    let stories = out["stories"].as_array().unwrap().iter();
    stories
        .map(|s| s["uri"].as_str().unwrap().to_string())
        .collect()
}

/// `account`'s stories as `who` reads them, or signed out.
pub(super) async fn stories(w: &World, who: Option<&Person>, account: &Person) -> Vec<String> {
    let path = format!("{STORIES}?actor={}", account.did);
    uris(&answer(w, who, &path).await)
}

/// The story `uri` as `who` reads it, or signed out: none where none.
pub(super) async fn story(w: &World, who: Option<&Person>, uri: &str) -> Option<String> {
    let out = answer(w, who, &format!("{STORY}?story={}", q(uri))).await;
    out["story"]["uri"].as_str().map(String::from)
}

/// `account`'s archive as `who` reads it, a page of `limit` at a time.
pub(super) async fn archive(
    w: &World,
    who: &Person,
    account: &Person,
    limit: usize,
) -> Vec<String> {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut path = format!("{ARCHIVE}?actor={}&limit={limit}", account.did);
        if let Some(c) = &cursor {
            path.push_str(&format!("&cursor={}", q(c)));
        }
        let out = w.ok(who, &path).await;
        let page = uris(&out);
        assert!(page.len() <= limit);
        all.extend(page);
        match out["cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => return all,
        }
    }
}

/// `account` among the authors `who` reads, or signed out.
pub(super) async fn author(w: &World, who: Option<&Person>, account: &Person) -> Option<Value> {
    let out = answer(w, who, AUTHORS).await;
    let mut authors = out["authors"].as_array().unwrap().iter();
    authors
        .find(|a| a["profile"]["did"] == account.did)
        .cloned()
}

/// The query `path` as `who`, or signed out, which must succeed.
async fn answer(w: &World, who: Option<&Person>, path: &str) -> Value {
    let (status, out) = match who {
        Some(who) => w.get(who, path).await,
        None => w.anyone(path).await,
    };
    assert_eq!(status, 200, "{path}: {out}");
    out
}

/// Whether `who` sees `uri` among `account`'s stories, and by itself.
async fn sees(w: &World, who: &Person, account: &Person, uri: &str) -> bool {
    let listed = stories(w, Some(who), account)
        .await
        .iter()
        .any(|s| s == uri);
    let alone = story(w, Some(who), uri).await.is_some();
    assert_eq!(listed, alone, "{uri}");
    listed
}

#[tokio::test]
async fn a_private_accounts_stories_show_beside_its_public_ones_to_its_followers() {
    let w = world().await;
    let (alice, bob, carol, dave) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let expired = private_story(&w, &alice, &space, &media, 2 * 24 * 60 * 60).await;
    let old = public_story(&w, &alice, 3 * 60 * 60);
    let mid = private_story(&w, &alice, &space, &media, 2 * 60 * 60).await;
    let new = public_story(&w, &alice, 60 * 60);
    // dave's public story, so that the authors are more than one.
    public_story(&w, &dave, 30 * 60);
    assert!(mid.starts_with(&format!(
        "at:space/{}/social.grain.actor.private/self/",
        alice.did
    )));

    // alice and bob see both, merged, the oldest first; carol, not
    // approved, dave, a stranger, and anyone signed out, the public ones.
    let both = [old.clone(), mid.clone(), new.clone()];
    let public = [old.clone(), new.clone()];
    for who in [&alice, &bob] {
        assert_eq!(stories(&w, Some(who), &alice).await, both);
        assert_eq!(
            story(&w, Some(who), &mid).await.as_deref(),
            Some(mid.as_str())
        );
        assert_eq!(
            story(&w, Some(who), &expired).await.as_deref(),
            Some(expired.as_str())
        );
    }
    for who in [Some(&carol), Some(&dave), None] {
        assert_eq!(stories(&w, who, &alice).await, public);
        assert_eq!(story(&w, who, &mid).await, None);
    }
    // Drawn from a URL signed for a while, as a pool's pictures are.
    let out = w.ok(&bob, &format!("{STORY}?story={}", q(&mid))).await;
    let view = &out["story"];
    assert_eq!(view["creator"]["did"], alice.did);
    assert!(
        view["thumb"].as_str().unwrap().contains("/private/"),
        "{view}"
    );
    assert_eq!(view["expired"], false);
    // A story of another collection's URI, or not of the space's
    // authority, is none.
    let elsewhere = mid.replace("social.grain.story", "social.grain.gallery");
    assert_eq!(story(&w, Some(&bob), &elsewhere).await, None);

    // The archive, the latest first, paged by one cursor across both.
    let every = [new.clone(), mid.clone(), old.clone(), expired.clone()];
    for limit in [1, 2, 3, 10] {
        assert_eq!(archive(&w, &bob, &alice, limit).await, every, "{limit}");
    }
    assert_eq!(
        archive(&w, &carol, &alice, 1).await,
        [new.clone(), old.clone()]
    );

    // The authors: alice's private stories counted for bob alone.
    let theirs = author(&w, Some(&bob), &alice).await.expect("alice");
    assert_eq!(
        (
            theirs["storyCount"].as_i64(),
            theirs["unviewedCount"].as_i64()
        ),
        (Some(3), Some(3))
    );
    let hers = author(&w, Some(&carol), &alice).await.expect("alice");
    assert_eq!(hers["storyCount"], 2);
    assert_eq!(author(&w, None, &alice).await.unwrap()["storyCount"], 2);

    // bob watches the private one: kept, and counted; carol's marking it,
    // who does not see it, keeps nothing.
    let (status, out) = w.post(&bob, MARK, json!({"stories": [mid]})).await;
    assert_eq!(status, 200, "{out}");
    let theirs = author(&w, Some(&bob), &alice).await.unwrap();
    assert_eq!(theirs["unviewedCount"], 2);
    let watched = w.ok(&bob, &format!("{STORY}?story={}", q(&mid))).await;
    assert_eq!(theirs["lastViewedAt"], watched["story"]["createdAt"]);
    assert_eq!(watched["story"]["viewer"]["viewed"], true);
    let (status, _) = w.post(&carol, MARK, json!({"stories": [mid]})).await;
    assert_eq!(status, 200);
    let kept = w.index.read(|db| {
        let sql = "SELECT count(*) FROM story_view WHERE did = ?1 AND subject = ?2";
        db.query_row(sql, [&carol.did, &mid], |r| r.get::<_, i64>(0))
    });
    assert_eq!(kept.unwrap(), 0);

    // Behind the flag, off for alice: her private stories show to no one;
    // on for her, as before.
    w.index.gate(&GATED).unwrap();
    assert_eq!(stories(&w, Some(&bob), &alice).await, public);
    assert_eq!(story(&w, Some(&alice), &mid).await, None);
    assert_eq!(
        archive(&w, &bob, &alice, 2).await,
        [new.clone(), old.clone()]
    );
    assert_eq!(
        author(&w, Some(&bob), &alice).await.unwrap()["storyCount"],
        2
    );
    let on = State {
        all: false,
        dids: vec![alice.did.clone()],
    };
    w.index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
    assert_eq!(stories(&w, Some(&bob), &alice).await, both);
}

#[tokio::test]
async fn a_private_story_hides_at_once_from_whom_it_no_longer_shows() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let followed = follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    approve(&w, &alice, &space, &carol).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let mine = private_story(&w, &alice, &space, &media, 60).await;
    assert!(sees(&w, &bob, &alice, &mine).await);

    // carol favorites and comments: alice sees them on her story, until
    // carol deactivates.
    let faved = write(&w, &carol, &space, "social.grain.favorite", favorite(&mine)).await;
    let said = write(
        &w,
        &carol,
        &space,
        "social.grain.comment",
        comment(&mine, "lovely"),
    )
    .await;
    let (status, out) = w
        .post(
            &carol,
            "/xrpc/social.grain.sync.refreshRecords",
            json!({"uris": [faved, said]}),
        )
        .await;
    assert_eq!(status, 200, "{out}");
    let read = w.ok(&alice, &format!("{STORY}?story={}", q(&mine))).await;
    assert_eq!(read["story"]["commentCount"], 1);
    assert_eq!(read["story"]["latestComment"]["uri"], said);
    assert_eq!(read["story"]["space"], space.as_str());
    assert_eq!(read["story"]["latestComment"]["space"], space.as_str());
    let hers = w.ok(&carol, &format!("{STORY}?story={}", q(&mine))).await;
    assert_eq!(hers["story"]["viewer"]["fav"], faved);
    w.at_pds(&carol, "com.atproto.server.deactivateAccount", json!({}))
        .await;
    w.index
        .set_host_status(&carol.did, Some("deactivated"))
        .unwrap();
    let read = w.ok(&alice, &format!("{STORY}?story={}", q(&mine))).await;
    assert_eq!(read["story"]["commentCount"], 0);
    assert!(read["story"].get("latestComment").is_none(), "{read}");

    // bob unfollows: hidden at once, and again once he follows anew.
    w.index.delete(&followed).unwrap();
    assert!(!sees(&w, &bob, &alice, &mine).await);
    assert!(author(&w, Some(&bob), &alice).await.is_none());
    follow(&w, &bob, &alice).await;
    assert!(sees(&w, &bob, &alice, &mine).await);
    assert!(author(&w, Some(&bob), &alice).await.is_some());

    // A block either way hides it.
    for (by, of) in [(&alice, &bob), (&bob, &alice)] {
        let block = w.graph(by, "social.grain.graph.block", &of.did);
        assert!(!sees(&w, &bob, &alice, &mine).await);
        assert!(author(&w, Some(&bob), &alice).await.is_none());
        w.index.delete(&block).unwrap();
        assert!(sees(&w, &bob, &alice, &mine).await);
    }

    // Denied since he followed, as Remove follower denies him: hidden.
    w.index
        .writing(|db| {
            let sql = "INSERT INTO follow_denied (did, follower, created_at) VALUES (?1, ?2, ?3)";
            db.execute(sql, [&alice.did, &bob.did, &grain::keys::now_iso()])
        })
        .unwrap();
    assert!(!sees(&w, &bob, &alice, &mine).await);
    w.index
        .writing(|db| {
            let sql = "DELETE FROM follow_denied WHERE did = ?1 AND follower = ?2";
            db.execute(sql, [&alice.did, &bob.did])
        })
        .unwrap();
    assert!(sees(&w, &bob, &alice, &mine).await);

    // Taken out of her member list: hidden at once.
    let off = json!({"space": space, "dids": [bob.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    refresh(&w, &alice, &space).await;
    assert!(!sees(&w, &bob, &alice, &mine).await);
    assert!(author(&w, Some(&bob), &alice).await.is_none());
    assert!(sees(&w, &alice, &alice, &mine).await);
}

/// A clip: an MP4's first box, and then some.
fn mp4() -> Vec<u8> {
    let mut bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    bytes.extend((0..2048u32).map(|n| (n * 7) as u8));
    bytes
}

#[tokio::test]
async fn a_private_story_s_clip_is_given_to_bunny_from_its_space() {
    let bunny = crate::bunny::stand().await;
    let w = with_videos(bunny.library()).await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let cover = w.upload(&alice, png(), "image/png").await;
    let file = w.upload(&alice, mp4(), "video/mp4").await;
    let mut made = record(&cover, 60);
    made["video"] = json!({"file": file, "duration": 8000});
    crate::bunny::checked(&w.index, &made);
    let mine = write(&w, &alice, &space, "social.grain.story", made).await;
    refresh(&w, &alice, &mine).await;

    // Read from the space, as grain-serve, a member, reads it, and given
    // to Bunny byte for byte.
    bunny.until("made", |b| b.made().len() == 1).await;
    let (guid, title) = bunny.made()[0].clone();
    assert_eq!(title, mine);
    bunny
        .until("uploaded", |b| b.uploaded(&guid).is_some())
        .await;
    assert_eq!(bunny.uploaded(&guid).unwrap(), mp4());
    // Until Bunny says it plays: bob, approved, is given the clip as
    // grain-serve streams it from the space, at a URL signed for a while.
    let path = format!("{STORY}?story={}", q(&mine));
    let out = w.ok(&bob, &path).await;
    let video = &out["story"]["video"];
    assert!(video.get("playlist").is_none(), "{out}");
    assert_eq!(video["duration"], 8000);
    let file = video["file"].as_str().unwrap();
    let cid = atproto::Cid::of_raw(&mp4()).to_string();
    let rkey = mine.rsplit('/').next().unwrap();
    let signed = format!("/story-clip/private/{}/{rkey}/{cid}/", alice.did);
    assert!(file.contains(&signed), "{file}");
    let clip = &file[file.find("/story-clip/").unwrap()..];
    let (status, headers, body) = w.served.fetch(clip, &[]).await;
    assert_eq!((status, body), (200, Some(mp4())));
    let cache = headers["cache-control"].to_str().unwrap();
    assert!(cache.starts_with("private, max-age="), "{cache}");
    let (status, headers, body) = w.served.fetch(clip, &[("range", "bytes=-16")]).await;
    let tail = mp4()[mp4().len() - 16..].to_vec();
    assert_eq!((status, body), (206, Some(tail)));
    let total = mp4().len();
    let said = format!("bytes {}-{}/{total}", total - 16, total - 1);
    assert_eq!(headers["content-range"].to_str().unwrap(), said);
    // The signature binds it to her space: as a public story's, refused.
    let public = clip.replace("/story-clip/private/", "/story-clip/public/");
    assert_eq!(w.served.fetch(&public, &[]).await.0, 404);

    // Bunny says it plays: bob, approved, is given its signed playlist;
    // carol, not approved, not the story at all.
    let body = crate::bunny::said(&guid, 4, "2026-12-12T10:00:00.0000000Z");
    let answered = crate::bunny::call(&w.served, &body, crate::bunny::SECRET).await;
    assert_eq!(answered, 200);
    let out = w.ok(&bob, &path).await;
    let video = &out["story"]["video"];
    let playlist = video["playlist"].as_str().unwrap();
    assert!(
        playlist.starts_with(&format!("{}/bcdn_token=HS256-", crate::bunny::CDN)),
        "{out}"
    );
    assert!(
        playlist.ends_with(&format!("/{guid}/playlist.m3u8")),
        "{out}"
    );
    assert_eq!(video["duration"], 8000);
    assert_eq!(out["story"]["space"], space.as_str());
    assert_eq!(story(&w, Some(&carol), &mine).await, None);

    // A story whose media is itself a video: pictured by Grain's still, as
    // the space's pictures route draws no video.
    let media = w.upload(&alice, mp4(), "video/mp4").await;
    let moving = private_story(&w, &alice, &space, &media, 30).await;
    let out = w.ok(&bob, &format!("{STORY}?story={}", q(&moving))).await;
    let still = grain_serve::read::views::VIDEO_STILL;
    assert_eq!(out["story"]["thumb"], still, "{out}");
    assert_eq!(out["story"]["fullsize"], still, "{out}");

    // Its clip still streams at the URL signed before, until an admin
    // takes the story down in her space: then none, and its video is
    // deleted at Bunny.
    assert_eq!(w.served.fetch(clip, &[]).await.0, 200);
    let admin = "did:plc:admin";
    w.index
        .take_down_private(Kind::Private, &alice.did, &mine, admin, true)
        .unwrap();
    assert_eq!(w.served.fetch(clip, &[]).await.0, 404);
    bunny
        .until("deleted", |b| b.deleted() == [guid.clone()])
        .await;
}

#[tokio::test]
async fn a_private_clip_past_what_the_keeper_reads_is_not_given() {
    let bunny = crate::bunny::stand().await;
    // A keeper reading no more of a clip than mp4() holds.
    let w = with_videos_reading(bunny.library(), mp4().len() as u64).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let cover = w.upload(&alice, png(), "image/png").await;
    // Past it: its reading stops there, and Bunny is asked nothing.
    let mut longer = mp4();
    longer.extend(std::iter::repeat_n(7u8, 4096));
    let file = w.upload(&alice, longer, "video/mp4").await;
    let mut made = record(&cover, 60);
    made["video"] = json!({"file": file, "duration": 8000});
    crate::bunny::checked(&w.index, &made);
    let past = write(&w, &alice, &space, "social.grain.story", made).await;
    refresh(&w, &alice, &past).await;
    // Within it: given, after.
    let file = w.upload(&alice, mp4(), "video/mp4").await;
    let mut made = record(&cover, 30);
    made["video"] = json!({"file": file, "duration": 8000});
    crate::bunny::checked(&w.index, &made);
    let within = write(&w, &alice, &space, "social.grain.story", made).await;
    refresh(&w, &alice, &within).await;

    bunny.until("made", |b| b.made().len() == 1).await;
    assert_eq!(bunny.made()[0].1, within);
    // Busy once, then made: the clip past it never asked for.
    assert_eq!(bunny.asked(), 2);
    assert_eq!(w.index.held_video(&past).unwrap(), None);
}
