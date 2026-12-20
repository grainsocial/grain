//! An account's zines, read as the apps read them: which photos a sheet may
//! draw, what is hidden, and the flag they are behind. Every answer goes
//! through `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use grain_serve::App;
use grain_serve::flags::{GATED, State, ZINES};
use grain_serve::index::{Index, Label};
use serde_json::{Value, json};
use std::sync::Arc;

const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";
const ZINE: &str = "/xrpc/social.grain.zine.getZine";
const ZINES_OF: &str = "/xrpc/social.grain.zine.getZines";
const PROFILE: &str = "/xrpc/social.grain.actor.getProfile";
const STORIES: &str = "/xrpc/social.grain.story.getStories";

struct World {
    index: Arc<Index>,
    served: common::Served,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::memory().unwrap());
    let served = common::served_app(App {
        index: Some(index.clone()),
        ..App::bare(net::ctx(dir.path(), &[]))
    })
    .await;
    for (did, handle) in [(ALICE, "alice.test"), (BOB, "bob.test")] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
    }
    World {
        index,
        served,
        _dir: dir,
    }
}

fn cid(uri: &str) -> String {
    atproto::Cid::of_cbor(uri.as_bytes()).to_string()
}

fn day(n: u32) -> String {
    format!("2026-12-{n:02}T12:00:00.000Z")
}

fn own_label(val: &str) -> Value {
    json!({"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": val}]})
}

/// `photo` filling its sheet.
fn filling(photo: &str) -> Value {
    json!({
        "$type": "social.grain.zine#photo",
        "photo": {"uri": photo, "cid": cid(photo)},
        "box": {"x": 0, "y": 0, "width": 10000, "height": 10000},
    })
}

impl World {
    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        self.index.put(&uri, &cid(&uri), &record).unwrap();
        uri
    }

    fn photo(&self, did: &str, rkey: &str) -> String {
        let record = json!({
            "photo": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
            "aspectRatio": {"width": 3, "height": 2}, "createdAt": day(1),
        });
        self.put(did, "social.grain.photo", rkey, record)
    }

    /// A gallery of Alice's with `photo` in it, carrying `label` if any.
    fn gallery(&self, rkey: &str, photo: &str, label: Option<&str>) -> String {
        let mut record = json!({"title": "Lisbon", "createdAt": day(1)});
        if let Some(val) = label {
            record["labels"] = own_label(val);
        }
        let gallery = self.put(ALICE, "social.grain.gallery", rkey, record);
        let item = json!({"gallery": gallery, "item": photo, "position": 0, "createdAt": day(1)});
        self.put(ALICE, "social.grain.gallery.item", rkey, item);
        gallery
    }

    /// A zine of `did`'s made on `on`, `photos` each a spread, the first its
    /// cover too.
    fn zine(&self, did: &str, rkey: &str, on: u32, photos: &[&str]) -> String {
        let spreads: Vec<Value> = photos
            .iter()
            .map(|p| json!({"paper": "#f5b301", "items": [filling(p)], "madeWith": "skate/copy"}))
            .collect();
        let words = json!({"$type": "social.grain.zine#words", "text": "Last day",
            "at": {"x": 670, "y": 6600}, "size": 1244, "color": "#ffffff"});
        let record = json!({
            "title": "Last day in Lisbon",
            "cover": {"paper": "#93352a", "items": [filling(photos[0]), words]},
            "spreads": spreads,
            "createdAt": day(on),
        });
        self.put(did, "social.grain.zine", rkey, record)
    }

    fn label(&self, uri: &str, val: &str) {
        let label = Label {
            src: "did:plc:labeler".into(),
            uri: uri.into(),
            val: val.into(),
            neg: false,
            cts: grain::keys::now_iso(),
            exp: None,
        };
        self.index.label(&label).unwrap();
    }

    async fn one(&self, uri: &str) -> (u16, Value) {
        self.served.get(&format!("{ZINE}?zine={uri}")).await
    }

    async fn of(&self, query: &str) -> Value {
        let (status, body) = self.served.get(&format!("{ZINES_OF}?{query}")).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// `actor`'s zines as its profile has them, null where it has none.
    async fn covers(&self, actor: &str) -> Value {
        let (status, body) = self.served.get(&format!("{PROFILE}?actor={actor}")).await;
        assert_eq!(status, 200, "{body}");
        body["zines"].clone()
    }

    /// The photos the zine `uri` draws.
    async fn drawn(&self, uri: &str) -> Vec<String> {
        let (status, body) = self.one(uri).await;
        assert_eq!(status, 200, "{body}");
        uris(&body["zine"]["photos"])
    }
}

fn uris(views: &Value) -> Vec<String> {
    let views = views.as_array().unwrap().iter();
    views.map(|v| v["uri"].as_str().unwrap().into()).collect()
}

fn encoded(s: &str) -> String {
    s.replace(':', "%3A").replace('/', "%2F")
}

#[tokio::test]
async fn a_zine_reads_as_it_was_laid_out() {
    let w = world().await;
    let (roofs, door) = (w.photo(ALICE, "p1"), w.photo(ALICE, "p2"));
    let made = w.zine(ALICE, "z1", 2, &[&roofs, &door, &roofs]);

    let (status, body) = w.one(&made.replace(ALICE, "alice.test")).await;
    assert_eq!(status, 200, "{body}");
    let zine = &body["zine"];
    assert_eq!(zine["uri"], made.as_str());
    assert_eq!(zine["creator"]["handle"], "alice.test");
    assert_eq!(zine["title"], "Last day in Lisbon");
    assert_eq!(zine["cover"]["items"][1]["text"], "Last day");
    assert_eq!(zine["spreads"].as_array().unwrap().len(), 3);
    assert_eq!(zine["spreads"][1]["items"][0], filling(&door));
    assert_eq!(zine["spreads"][1]["paper"], "#f5b301");
    // Each photo once, however many sheets it is on.
    assert_eq!(uris(&zine["photos"]), [roofs, door]);
    assert!(zine.get("labels").is_none());

    let (status, body) = w.one(&format!("at://{ALICE}/social.grain.zine/z9")).await;
    assert_eq!((status, body["error"].as_str()), (400, Some("NotFound")));

    // Its words' face, where its record names one.
    assert!(zine.get("font").is_none());
    let sheet = json!({"items": [filling(&w.photo(ALICE, "p3"))]});
    let record = json!({"title": "Fog", "font": "typewriter", "cover": sheet, "spreads": [sheet], "createdAt": day(3)});
    let typed = w.put(ALICE, "social.grain.zine", "z3", record);
    let (status, body) = w.one(&typed).await;
    assert_eq!((status, &body["zine"]["font"]), (200, &json!("typewriter")));
}

#[tokio::test]
async fn an_accounts_zines_page_the_latest_first() {
    let w = world().await;
    assert_eq!(w.of("actor=alice.test").await, json!({ "zines": [] }));
    let photo = w.photo(ALICE, "p1");
    let first = w.zine(ALICE, "z1", 2, &[&photo]);
    let second = w.zine(ALICE, "z2", 3, &[&photo]);
    let third = w.zine(ALICE, "z3", 4, &[&photo]);
    let theirs = w.photo(BOB, "p1");
    w.zine(BOB, "z1", 5, &[&theirs]);

    let page = w.of(&format!("actor={ALICE}&limit=2")).await;
    assert_eq!(uris(&page["zines"]), [third.clone(), second.clone()]);
    let cursor = encoded(page["cursor"].as_str().unwrap());
    let rest = w
        .of(&format!("actor={ALICE}&limit=2&cursor={cursor}"))
        .await;
    assert_eq!(uris(&rest["zines"]), [first.as_str()]);
    assert!(rest.get("cursor").is_none());

    // One hidden leaves the list; one its author warns of says so.
    w.label(&third, "!hide");
    let mut record = json!({"title": "Baths", "createdAt": day(6),
        "cover": {"items": [filling(&photo)]}, "spreads": [{"items": [filling(&photo)]}]});
    record["labels"] = own_label("nudity");
    let baths = w.put(ALICE, "social.grain.zine", "z4", record);
    let listed = w.of(&format!("actor={ALICE}")).await;
    assert_eq!(uris(&listed["zines"]), [baths, second.clone(), first]);
    assert_eq!(listed["zines"][0]["labels"][0]["val"], "nudity");

    // Deleted, it is gone; taken down, so is the account.
    w.index.delete(&second).unwrap();
    assert_eq!(w.one(&second).await.0, 400);
    w.index.take_down(ALICE).unwrap();
    assert_eq!(
        w.of(&format!("actor={ALICE}")).await,
        json!({ "zines": [] })
    );
}

#[tokio::test]
async fn a_zine_draws_its_authors_own_photos_with_nothing_to_warn_of() {
    let w = world().await;
    let plain = w.photo(ALICE, "p1");
    w.gallery("g1", &plain, None);
    let warned = w.photo(ALICE, "p2");
    w.gallery("g2", &warned, Some("nudity"));
    let labelled = w.photo(ALICE, "p3");
    w.label(&labelled, "sexual");
    let covered = w.photo(ALICE, "p4");
    let gallery = w.gallery("g4", &covered, None);
    let gone = w.photo(ALICE, "p5");
    let theirs = w.photo(BOB, "p1");
    let every = [&plain, &warned, &labelled, &covered, &gone, &theirs].map(String::as_str);
    let made = w.zine(ALICE, "z1", 2, &every);
    assert_eq!(
        w.drawn(&made).await,
        [plain.clone(), covered.clone(), gone.clone()]
    );

    // As a photo is deleted, or a gallery it is in labelled, it leaves the
    // zine, whose sheets stay as they were.
    w.index.delete(&gone).unwrap();
    w.label(&gallery, "nudity");
    assert_eq!(w.drawn(&made).await, [plain]);
    let (_, body) = w.one(&made).await;
    assert_eq!(body["zine"]["spreads"].as_array().unwrap().len(), 6);
}

#[tokio::test]
async fn zines_show_only_of_those_the_flag_is_on_for() {
    let w = world().await;
    let (hers, his) = (w.photo(ALICE, "p1"), w.photo(BOB, "p1"));
    let alices = w.zine(ALICE, "z1", 2, &[&hers]);
    let bobs = w.zine(BOB, "z1", 2, &[&his]);
    // Gated, as grain-serve starts with a HUD named, until HUD answers.
    w.index.gate(&GATED).unwrap();
    assert_eq!(w.one(&alices).await.0, 400);
    let on = State {
        all: false,
        dids: vec![ALICE.into()],
    };
    w.index.set_flags(&[(ZINES, on)]).unwrap();
    assert_eq!(w.one(&alices).await.0, 200);
    assert_eq!(w.one(&bobs).await.0, 400);
    assert_eq!(w.of(&format!("actor={BOB}")).await, json!({ "zines": [] }));
}

#[tokio::test]
async fn a_profile_has_its_zines_covers_the_latest_first() {
    let w = world().await;
    assert_eq!(w.covers(ALICE).await, Value::Null);
    let (roofs, door) = (w.photo(ALICE, "p1"), w.photo(ALICE, "p2"));
    let first = w.zine(ALICE, "z1", 2, &[&roofs, &door]);
    let second = w.zine(ALICE, "z2", 3, &[&door, &roofs]);

    let covers = w.covers("alice.test").await;
    assert_eq!(uris(&covers), [second.clone(), first.clone()]);
    assert_eq!(covers[0]["title"], "Last day in Lisbon");
    assert_eq!(covers[0]["cover"]["items"][1]["text"], "Last day");
    // Its cover's photo alone, and none of what only its own page needs.
    assert_eq!(uris(&covers[0]["photos"]), [door]);
    for key in ["spreads", "creator"] {
        assert!(covers[0].get(key).is_none(), "{key}");
    }

    // A cover in a row has no room to warn of one labelled, its own page has.
    w.label(&second, "nudity");
    assert_eq!(uris(&w.covers(ALICE).await), [first]);
    assert_eq!(w.one(&second).await.0, 200);

    // Nothing of them where the flag is off.
    w.index.gate(&GATED).unwrap();
    assert_eq!(w.covers(ALICE).await, Value::Null);
}

#[tokio::test]
async fn a_storys_link_opens_a_zine() {
    let w = world().await;
    let photo = w.photo(ALICE, "p1");
    let made = w.zine(ALICE, "z1", 2, &[&photo]);
    let at = json!({"x": 100, "y": 200, "width": 800, "height": 600});
    let gone = format!("at://{ALICE}/social.grain.zine/z9");
    let story = json!({
        "media": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
        "aspectRatio": {"width": 1080, "height": 1920}, "createdAt": grain::keys::now_iso(),
        "links": [{"box": at, "uri": made}, {"box": at, "uri": gone}],
    });
    w.put(ALICE, "social.grain.story", "s1", story);

    let links = async || {
        let (status, body) = w.served.get(&format!("{STORIES}?actor={ALICE}")).await;
        assert_eq!(status, 200, "{body}");
        body["stories"][0]["links"].clone()
    };
    let title = "Last day in Lisbon";
    let link = json!({"box": at, "href": made, "label": title, "uri": made});
    assert_eq!(links().await, json!([link]));

    // Where the flag is off it opens nothing, so the story has no link.
    w.index.gate(&GATED).unwrap();
    assert_eq!(links().await, Value::Null);
}
