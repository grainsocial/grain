//! How Grain is used, as its admins read it (`social.grain.admin.getUsage`),
//! with a service token from an admin's PDS, the reference PDS, as the
//! command line asks: the records the index holds counted on the days
//! they were made, the calls made of the server counted by route and
//! account, each feature flag's history and who used what it gates, and
//! how many new accounts went on to post. Every answer goes through
//! `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::flags::{CLOSE_FRIENDS, MODERATION_INBOX, PRIVATE_ACCOUNTS, State};
use grain_serve::index::Index;
use grain_serve::index::usage::{date, today};
use serde_json::{Value, json};
use std::sync::Arc;

const AUD: &str = "did:web:grain.test";
const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
const BOB: &str = "did:plc:bob";
const CAROL: &str = "did:plc:carol";
const DAVE: &str = "did:plc:dave";
const ERIN: &str = "did:plc:erin";

const USAGE: &str = "/xrpc/social.grain.admin.getUsage";
const PROFILE: &str = "/xrpc/social.grain.actor.getProfile";
const STANDING: &str = "/xrpc/social.grain.moderation.getStanding";

struct World {
    ctx: Ctx,
    /// An admin, on the reference PDS.
    admin: Session,
    /// Anyone else.
    someone: Session,
    index: Arc<Index>,
    served: common::Served,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let ctx = net::ctx(dir.path(), &[]);
    let index = Arc::new(Index::memory().unwrap());
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let account = net::account().await;
        let me = session::create(&ctx, &account.did, &account.password);
        sessions.push(me.await.unwrap());
    }
    let (admin, someone) = (sessions.remove(0), sessions.remove(0));
    let mut app = App::bare(net::ctx(&dir.path().join("serve"), &[]));
    app.index = Some(index.clone());
    app.did = Some(AUD.into());
    app.admins = vec![admin.did.clone()];
    let served = common::served_app(app).await;
    for (did, handle) in [
        (BOB, "bob.test"),
        (CAROL, "carol.test"),
        (DAVE, "dave.test"),
        (someone.did.as_str(), someone.handle.as_str()),
    ] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
    }
    World {
        ctx,
        admin,
        someone,
        index,
        served,
        _dir: dir,
    }
}

fn cid(of: &str) -> String {
    atproto::Cid::of_cbor(of.as_bytes()).to_string()
}

/// Noon, UTC, `ago` days before today.
fn at(ago: u64) -> String {
    format!("{}T12:00:00.000Z", date(today() - ago))
}

fn blob(mime: &str) -> Value {
    json!({"$type": "blob", "ref": {"$link": BLOB}, "mimeType": mime, "size": 1000})
}

impl World {
    /// Puts `record` of `collection` at `did`'s `rkey`, made and first
    /// held `ago` days before today; its URI.
    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value, ago: u64) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        record["createdAt"] = at(ago).into();
        self.index
            .put_at(&uri, &cid(&uri), &record, &at(ago))
            .unwrap();
        uri
    }

    fn profile(&self, did: &str, ago: u64) {
        let record = json!({"displayName": did});
        self.put(did, "social.grain.actor.profile", "self", record, ago);
    }

    fn gallery(&self, did: &str, rkey: &str, ago: u64) -> String {
        self.put(
            did,
            "social.grain.gallery",
            rkey,
            json!({"title": "Fog"}),
            ago,
        )
    }

    fn story(&self, did: &str, rkey: &str, ago: u64, video: bool) -> String {
        let mut record =
            json!({"media": blob("image/jpeg"), "aspectRatio": {"width": 9, "height": 16}});
        if video {
            record["video"] = json!({ "file": blob("video/mp4") });
        }
        self.put(did, "social.grain.story", rkey, record, ago)
    }

    /// Keeps a record of `collection` that `did` wrote in `account`'s
    /// space of a kind (`private` or `friends`, its tables' names), made
    /// `ago` days before today, as the index keeps a space's copy.
    fn kept(&self, kind: &str, account: &str, did: &str, collection: &str, rkey: &str, ago: u64) {
        let sql = format!(
            "INSERT INTO {kind}_record (account, did, collection, rkey, cid, value, created_at)
              VALUES (?1, ?2, ?3, ?4, ?5, '{{}}', ?6)"
        );
        let (cid, made) = (cid(rkey), at(ago));
        self.sql(&sql, &[account, did, collection, rkey, &cid, &made]);
    }

    fn sql(&self, sql: &str, params: &[&str]) {
        self.index
            .writing(|db| db.execute(sql, rusqlite::params_from_iter(params)))
            .unwrap();
    }

    async fn token(&self, who: &Session, path: &str) -> String {
        let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
        who.service_token(&self.ctx, AUD, nsid, None).await.unwrap()
    }

    /// The query `path`, as `who`.
    async fn get(&self, who: &Session, path: &str) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.get_with(path, &format!("Bearer {token}")).await
    }

    /// The report of the last `days` days, as the admin reads it.
    async fn usage(&self, days: u64) -> Value {
        let (status, usage) = self.get(&self.admin, &format!("{USAGE}?days={days}")).await;
        assert_eq!(status, 200, "{usage}");
        usage
    }
}

/// `names`' counts in `of`, in turn.
fn counts<const N: usize>(of: &Value, names: [&str; N]) -> [i64; N] {
    names.map(|name| {
        of[name]
            .as_i64()
            .unwrap_or_else(|| panic!("{name} in {of}"))
    })
}

/// The one of `list` whose `key` is `value`.
fn named<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    let list = list.as_array().unwrap();
    let found = list.iter().find(|item| item[key] == value);
    found.unwrap_or_else(|| panic!("no {value} in {list:?}"))
}

#[tokio::test]
async fn only_an_admin_reads_how_grain_is_used() {
    let w = world().await;
    let (status, out) = w.served.get(USAGE).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (401, Some("AuthenticationRequired"))
    );
    let (status, out) = w.get(&w.someone, USAGE).await;
    assert_eq!((status, out["error"].as_str()), (403, Some("Forbidden")));
    let said = format!("{} is not an admin of this server", w.someone.did);
    assert_eq!(out["message"], said);
    // Fourteen days unless asked otherwise, today the last; one to ninety.
    let (status, usage) = w.get(&w.admin, USAGE).await;
    assert_eq!(status, 200, "{usage}");
    let days = usage["days"].as_array().unwrap();
    assert_eq!(days.len(), 14);
    assert_eq!(days[0]["date"], date(today() - 13));
    assert_eq!(days[13]["date"], date(today()));
    let one = w.usage(1).await;
    assert_eq!(one["days"].as_array().unwrap().len(), 1);
    assert_eq!(w.usage(90).await["days"].as_array().unwrap().len(), 90);
    for days in [0, 91] {
        let (status, out) = w.get(&w.admin, &format!("{USAGE}?days={days}")).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest"))
        );
    }
    // The admin is internal: no count of accounts counts them. Someone,
    // refused, still called Grain signed in, and is counted active.
    assert_eq!(one["internal"], 1);
    assert_eq!(one["network"]["active7"], 1);
}

#[tokio::test]
async fn records_are_counted_on_the_days_they_were_made() {
    let w = world().await;
    w.profile(BOB, 2);
    w.profile(DAVE, 1);
    w.profile(CAROL, 0);
    let fog = w.gallery(BOB, "g1", 2);
    w.gallery(BOB, "g2", 0);
    // Before Dave's profile, and before the days asked.
    w.gallery(DAVE, "g3", 5);
    w.story(CAROL, "s1", 0, false);
    w.put(
        BOB,
        "social.grain.favorite",
        "f1",
        json!({"subject": fog}),
        1,
    );
    let comment = json!({"subject": fog, "text": "hi"});
    w.put(CAROL, "social.grain.comment", "c1", comment, 1);
    w.put(
        BOB,
        "social.grain.graph.follow",
        "w1",
        json!({"subject": CAROL}),
        0,
    );
    // Long ago.
    w.put(
        BOB,
        "social.grain.favorite",
        "f0",
        json!({"subject": fog}),
        40,
    );
    let usage = w.usage(3).await;
    let days = &usage["days"];
    let names = [
        "signups",
        "galleries",
        "stories",
        "favorites",
        "comments",
        "follows",
        "writers",
    ];
    assert_eq!(days[0]["date"], date(today() - 2));
    assert_eq!(counts(&days[0], names), [1, 1, 0, 0, 0, 0, 1], "Bob");
    assert_eq!(
        counts(&days[1], names),
        [1, 0, 0, 1, 1, 0, 2],
        "Dave, Bob, Carol"
    );
    assert_eq!(counts(&days[2], names), [1, 1, 1, 0, 0, 1, 2], "Carol, Bob");
    let network = ["accounts", "writers7", "writers30", "active7", "active30"];
    assert_eq!(counts(&usage["network"], network), [3, 3, 3, 0, 0]);
    // Of Bob, Dave and Carol, who signed up in the days asked: Bob posted
    // a gallery after, Dave only before; Carol a story; Bob followed.
    let funnels = &usage["funnels"];
    for (name, reached) in [
        ("signup-gallery", 1),
        ("signup-story", 1),
        ("signup-follow", 1),
    ] {
        let funnel = named(funnels, "name", name);
        assert_eq!(
            counts(funnel, ["started", "reached"]),
            [3, reached],
            "{name}"
        );
    }
    // One day asked: Carol alone signed up, and only posted a story.
    let one_day = w.usage(1).await;
    let funnel = |name| {
        counts(
            named(&one_day["funnels"], "name", name),
            ["started", "reached"],
        )
    };
    assert_eq!(funnel("signup-gallery"), [1, 0]);
    assert_eq!(funnel("signup-story"), [1, 1]);
}

#[tokio::test]
async fn posts_are_counted_to_every_audience() {
    let w = world().await;
    w.profile(BOB, 2);
    w.profile(DAVE, 1);
    // Bob posts a story in public and one to close friends, which Erin,
    // who posts nothing else, comments on; Dave, private, posts a gallery
    // and a story for his followers, and Carol favorites the gallery.
    let (gallery, story) = ("social.grain.gallery", "social.grain.story");
    w.story(BOB, "s1", 2, false);
    w.kept("friends", BOB, BOB, story, "s2", 2);
    w.kept("friends", BOB, ERIN, "social.grain.comment", "c1", 1);
    w.kept("private", DAVE, DAVE, gallery, "g1", 1);
    w.kept("private", DAVE, DAVE, story, "s3", 0);
    w.kept("private", DAVE, CAROL, "social.grain.favorite", "f1", 0);
    // Long ago.
    w.kept("private", DAVE, DAVE, story, "s0", 40);
    let usage = w.usage(3).await;
    let days = &usage["days"];
    let names = [
        "galleries",
        "privateGalleries",
        "stories",
        "privateStories",
        "friendsStories",
        "favorites",
        "comments",
        "writers",
    ];
    assert_eq!(counts(&days[0], names), [0, 0, 2, 0, 1, 0, 0, 1], "Bob");
    assert_eq!(
        counts(&days[1], names),
        [1, 1, 0, 0, 0, 0, 1, 2],
        "Dave, Erin"
    );
    assert_eq!(
        counts(&days[2], names),
        [0, 0, 1, 1, 0, 1, 0, 2],
        "Dave, Carol"
    );
    let network = ["accounts", "writers7", "writers30"];
    assert_eq!(counts(&usage["network"], network), [2, 4, 4]);
    // Of Bob and Dave, who signed up in the days asked: Dave posted a
    // gallery, privately, and both a story.
    for (name, reached) in [("signup-gallery", 1), ("signup-story", 2)] {
        let funnel = named(&usage["funnels"], "name", name);
        let found = counts(funnel, ["started", "reached"]);
        assert_eq!(found, [2, reached], "{name}");
    }
}

#[tokio::test]
async fn calls_are_counted_by_route_and_account() {
    let w = world().await;
    w.profile(&w.someone.did, 3);
    let path = format!("{PROFILE}?actor={}", w.someone.did);
    assert_eq!(w.get(&w.someone, &path).await.0, 200);
    assert_eq!(w.get(&w.someone, &path).await.0, 200);
    // No one, and the admin, internal.
    assert_eq!(w.served.get(&path).await.0, 200);
    assert_eq!(w.get(&w.admin, &path).await.0, 200);
    // A health check is not counted.
    assert_eq!(w.served.get("/xrpc/_health").await.0, 200);
    let usage = w.usage(1).await;
    let method = named(&usage["methods"], "route", PROFILE);
    assert_eq!(counts(method, ["calls", "failed", "accounts"]), [4, 0, 1]);
    let methods = usage["methods"].as_array().unwrap();
    assert_eq!(methods.len(), 1, "{methods:?}");
    let day = &usage["days"][0];
    assert_eq!(counts(day, ["requests", "failed", "active"]), [4, 0, 1]);
    let network = ["active7", "active30"];
    assert_eq!(counts(&usage["network"], network), [1, 1]);
    // The report counted too, once answered: by the admin alone.
    let usage = w.usage(1).await;
    let asked = named(&usage["methods"], "route", USAGE);
    assert_eq!(counts(asked, ["calls", "failed", "accounts"]), [1, 0, 0]);
    // The most called first.
    assert_eq!(usage["methods"][0]["route"], PROFILE);
    assert_eq!(usage["days"][0]["requests"], 5);
}

#[tokio::test]
async fn an_index_held_in_memory_is_not_read_by_sql() {
    let w = world().await;
    let path = "/xrpc/social.grain.admin.queryIndex";
    let (status, out) = w.get(&w.admin, &format!("{path}?sql=SELECT%201")).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (501, Some("MethodNotImplemented"))
    );
    let (status, out) = w.get(&w.admin, path).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
}

/// Each flag Grain declares, as HUD might say them: moderationInbox on
/// for Carol, or for all.
fn declared(all: bool) -> Vec<(&'static str, State)> {
    let carol = State {
        all,
        dids: vec![CAROL.into()],
    };
    vec![
        (CLOSE_FRIENDS, State::default()),
        ("gridOpensFeed", State::default()),
        (MODERATION_INBOX, carol),
        (PRIVATE_ACCOUNTS, State::default()),
        ("storyComposer", State::default()),
        ("videoStories", State::default()),
    ]
}

#[tokio::test]
async fn each_flag_has_its_history_and_who_used_what_it_gates() {
    let w = world().await;
    w.index.set_flags(declared(false).as_slice()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    w.index.set_flags(declared(true).as_slice()).unwrap();
    // Bob posts a story with a clip, one to close friends, and goes
    // private; Carol, whom a flag names, posts a story; the one asking
    // opens the Moderation inbox.
    w.story(BOB, "s1", 0, true);
    w.story(CAROL, "s2", 0, false);
    w.kept("friends", BOB, BOB, "social.grain.story", "f1", 0);
    w.sql(
        "INSERT INTO private_space (did, held_at) VALUES (?1, ?2)",
        &[BOB, at(0).as_str()],
    );
    assert_eq!(w.get(&w.someone, STANDING).await.0, 200);
    let usage = w.usage(7).await;
    assert_eq!(usage["internal"], 2, "the admin and Carol");
    let flags = usage["flags"].as_array().unwrap();
    let names: Vec<_> = flags.iter().map(|f| f["name"].as_str().unwrap()).collect();
    let mut expected: Vec<_> = declared(true).into_iter().map(|(name, _)| name).collect();
    expected.sort();
    assert_eq!(names, expected);
    let inbox = named(&usage["flags"], "name", MODERATION_INBOX);
    assert_eq!(
        (&inbox["all"], &inbox["accounts"]),
        (&json!(true), &json!(1))
    );
    let changes: Vec<_> = inbox["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["all"].as_bool().unwrap(), c["accounts"].as_i64().unwrap()))
        .collect();
    assert_eq!(changes, [(false, 1), (true, 1)]);
    // Said once and not changed since: one change.
    let grid = named(&usage["flags"], "name", "gridOpensFeed");
    assert_eq!(grid["changes"].as_array().unwrap().len(), 1);
    assert!(grid.get("signal").is_none() && grid.get("used").is_none());
    for (name, signal) in [
        (MODERATION_INBOX, "opened the Moderation inbox"),
        (PRIVATE_ACCOUNTS, "made their account private"),
        (CLOSE_FRIENDS, "posted a story to close friends"),
        ("videoStories", "posted a video story"),
        // Bob, twice, but not Carol.
        ("storyComposer", "posted a story"),
    ] {
        let flag = named(&usage["flags"], "name", name);
        assert_eq!(flag["signal"], signal, "{name}");
        assert_eq!(flag["used"], 1, "{name}");
    }
    // Carol is left out of who wrote, not of what was written: three
    // stories, Bob's two and hers.
    let day = &usage["days"][6];
    assert_eq!(counts(day, ["stories", "writers"]), [3, 1]);
}
