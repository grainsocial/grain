//! An account's year on Grain (`social.grain.unspecced.getYearInReview`):
//! anyone's to see, its Top Nine once it has photos enough, and to its
//! own account the Bluesky post and the stories that share it.

use super::*;
use grain_serve::read::photographer::rank_year;
use grain_serve::read::wrapped::Year;

const YEAR: &str = "/xrpc/social.grain.unspecced.getYearInReview";
const SHARE: &str = "social.grain.unspecced.shareYearInReview";

impl World {
    /// A gallery of `did`'s made at `created`, holding `photos` photos;
    /// its URI.
    fn holding(&self, did: &str, rkey: &str, created: &str, photos: usize) -> String {
        self.holding_at(did, rkey, json!({"createdAt": created}), photos)
    }

    /// [`World::holding`], its record holding `record`'s fields too, as a
    /// place.
    fn holding_at(&self, did: &str, rkey: &str, mut record: Value, photos: usize) -> String {
        record["title"] = rkey.into();
        let gallery = self.put(did, "social.grain.gallery", rkey, record);
        for n in 0..photos {
            self.item(did, &gallery, &format!("{rkey}p{n}"));
        }
        gallery
    }

    /// `subject` favorited by `n` accounts of their own.
    fn favorited(&self, subject: &str, n: usize) {
        let rkey = subject.rsplit('/').next().unwrap();
        for i in 0..n {
            let did = format!("did:plc:fan{i}");
            self.favorite(&did, &format!("{rkey}f{i}"), subject, NOW);
        }
    }

    /// The viewer's `year` shared, or not, as `shared` says.
    async fn share(&self, year: i64, shared: bool) -> (u16, Value) {
        let token = self
            .me
            .service_token(&self.ctx, AUD, SHARE, None)
            .await
            .unwrap();
        let input = json!({"year": year, "shared": shared});
        let path = format!("/xrpc/{SHARE}");
        self.served.post_as(&path, &token, &input).await
    }

    /// `body` sent as the viewer to share a year, as it is.
    async fn post_raw(&self, body: &[u8]) -> (u16, Value) {
        let token = self
            .me
            .service_token(&self.ctx, AUD, SHARE, None)
            .await
            .unwrap();
        let auth = format!("Bearer {token}");
        let headers = [
            ("authorization", auth.as_str()),
            ("content-type", "application/json"),
        ];
        let path = format!("/xrpc/{SHARE}");
        self.served.post_bytes(&path, &headers, body.to_vec()).await
    }
}

fn top_nine(views: &Value) -> Vec<&str> {
    let views = views.as_array().unwrap();
    views.iter().map(|v| v["uri"].as_str().unwrap()).collect()
}

/// The ids of the slides of `body`, in order.
fn ids(body: &Value) -> Vec<&str> {
    let slides = body["slides"].as_array().unwrap();
    slides.iter().map(|s| s["id"].as_str().unwrap()).collect()
}

/// The slide `id` of `body`.
fn slide<'a>(body: &'a Value, id: &str) -> &'a Value {
    let slides = body["slides"].as_array().unwrap();
    slides
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no {id}: {body}"))
}

#[tokio::test]
async fn ones_own_year_shows_the_galleries_loved_most() {
    let w = world().await;
    let me = w.did.clone();
    // Ten galleries of 2025, the latest the most favorited, and one
    // favorited as often as the ninth, posted after it, which goes first.
    // One account favoriting twice counts once.
    let mut galleries = Vec::new();
    for month in 1..=10 {
        let created = format!("2025-{month:02}-15T12:00:00.000Z");
        let gallery = w.holding(&me, &format!("g{month}"), &created, 1);
        w.favorited(&gallery, month);
        galleries.push(gallery);
    }
    w.favorite("did:plc:fan9", "again", &galleries[9], NOW);
    let tied = w.holding(&me, "tied", "2025-02-20T12:00:00.000Z", 1);
    w.favorited(&tied, 2);
    // Not of 2025, by a moment either way; with no photos; and hidden.
    let before = w.holding(&me, "before", "2024-12-31T23:59:59.999Z", 1);
    let after = w.holding(&me, "after", "2026-01-01T00:00:00.000Z", 1);
    let empty = w.holding(&me, "empty", "2025-06-01T12:00:00.000Z", 0);
    let hidden = w.holding(&me, "hidden", "2025-06-01T12:00:00.000Z", 3);
    w.label(&hidden, "!hide", false, NOW);
    for gallery in [&before, &after, &empty, &hidden] {
        w.favorited(gallery, 20);
    }

    let (status, body) = w.get_as(&format!("{YEAR}?actor={me}&year=2025")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["year"], 2025);
    assert_eq!(body["final"], true);
    assert_eq!(
        (body["galleryCount"].as_i64(), body["photoCount"].as_i64()),
        (Some(11), Some(11))
    );
    let mut top: Vec<&str> = galleries.iter().rev().take(8).map(String::as_str).collect();
    top.push(tied.as_str());
    assert_eq!(top_nine(&body["topNine"]), top);
    assert_eq!(body["topNine"][0]["favCount"], 10);
    // What it counts, with its months, its Top Nine, and on one card; no
    // gear, as no photo names a camera, nor places.
    assert_eq!(ids(&body), ["cover", "numbers", "top-nine", "summary"]);
    assert_eq!(
        slide(&body, "cover")["alt"],
        "Your year on Grain, 2025: 11 photos in 11 galleries."
    );
    assert_eq!(
        slide(&body, "summary")["alt"],
        "Your 2025 on Grain on one card, under its Top Nine: 11 photos in 11 galleries, the most in February."
    );
    let top = slide(&body, "top-nine");
    assert_eq!(
        top["image"],
        format!("https://grain.test/og/profile/{me}/wrapped/2025/top-nine")
    );
    assert_eq!(top["aspectRatio"], json!({"width": 1080, "height": 1920}));
    let alt = top["alt"].as_str().unwrap();
    assert!(alt.starts_with("Your Top Nine of 2025, the galleries people loved most: g10, 10 favorites; g9, 9 favorites;"), "{alt}");
    // Each slide its page, and to its account the story adding it.
    let link = format!("https://grain.test/profile/{me}/wrapped/2025");
    for slide in body["slides"].as_array().unwrap() {
        assert_eq!(slide["link"], link);
        assert_eq!(
            slide["story"],
            json!({
                "$type": "social.grain.story",
                "media": {"$upload": slide["image"]},
                "aspectRatio": {"width": 1080, "height": 1920},
            })
        );
    }
    // The post sharing it: its slides but the summary, in order, each
    // uploaded from its picture.
    let post = &body["post"];
    let text = format!("My 2025 on Grain\n\n#GrainSocial {link}");
    assert_eq!(post["$type"], "app.bsky.feed.post");
    assert_eq!(post["text"], text);
    assert!(post.get("createdAt").is_none(), "{post}");
    assert_eq!(post["tags"], json!(["grainsocial"]));
    assert_eq!(
        post["facets"],
        json!([
            {"index": {"byteStart": 18, "byteEnd": 30}, "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "GrainSocial"}]},
            {"index": {"byteStart": 31, "byteEnd": text.len()}, "features": [{"$type": "app.bsky.richtext.facet#link", "uri": link}]},
        ])
    );
    assert_eq!(post["embed"]["$type"], "app.bsky.embed.gallery");
    let items = post["embed"]["items"].as_array().unwrap();
    let shown: Vec<&Value> = body["slides"].as_array().unwrap()[..3].iter().collect();
    assert_eq!(items.len(), shown.len());
    for (item, slide) in items.iter().zip(shown) {
        assert_eq!(
            *item,
            json!({
                "$type": "app.bsky.embed.gallery#image",
                "image": {"$upload": slide["image"]},
                "alt": slide["alt"],
                "aspectRatio": {"width": 1080, "height": 1920},
            })
        );
    }
}

#[tokio::test]
async fn a_year_counts_what_it_was_and_what_it_was_shot_with() {
    let w = world().await;
    let me = w.did.clone();
    let at = |date: &str| format!("2025-{date}T12:00:00.000Z");
    // In Lisbon, which names no region, in March; on Mount Hood, in
    // Oregon, in July. Neither the town nor the place is named.
    let lisbon = json!({
        "createdAt": at("03-01"),
        "location": {"value": "8a2830959c2ffff", "name": "Alfama"},
        "address": {"locality": "Lisbon", "country": "PT"},
    });
    let march = w.holding_at(&me, "g1", lisbon, 3);
    let hood = json!({
        "createdAt": at("07-01"),
        "location": {"value": "8a28f62318a7fff", "name": "Mount Hood"},
        "address": {"region": "Oregon", "country": "US"},
    });
    let july = w.holding_at(&me, "g2", hood, 4);
    w.holding(&me, "old", "2024-07-01T12:00:00.000Z", 3);
    // Four photos by a GR, two by an X100V, one naming no camera.
    let exif = |n: &str, photo: &str, make: &str, model: &str, focal: i64, f: i64, iso: i64| {
        let photo = format!("at://{me}/social.grain.photo/{photo}");
        let record = json!({
            "photo": photo, "make": make, "model": model, "lensModel": if model == "GR II" { "GR LENS" } else { "" },
            "focalLengthIn35mmFormat": focal, "fNumber": f, "iSO": iso, "dateTimeOriginal": "2025-02-01T10:00:00.000Z", "createdAt": NOW,
        });
        w.put(&me, "social.grain.photo.exif", n, record);
    };
    let ricoh = "RICOH IMAGING COMPANY, LTD.";
    for (n, photo) in ["g1p0", "g1p1", "g1p2", "g2p0"].iter().enumerate() {
        exif(
            &format!("e{n}"),
            photo,
            ricoh,
            "GR II",
            28_000_000,
            2_800_000,
            200_000_000,
        );
    }
    exif(
        "e4",
        "g2p1",
        "FUJIFILM",
        "X100V",
        35_000_000,
        2_000_000,
        400_000_000,
    );
    exif("e5", "g2p2", "FUJIFILM", "X100V", 35, 2_000_000, 400);
    // One naming no camera, on a lens with no chip; and a scan of one,
    // naming its scanner.
    let unnamed = json!({"photo": format!("at://{me}/social.grain.photo/g2p3"), "make": "LEICA", "lensModel": "50 mm f/--", "createdAt": NOW});
    w.put(&me, "social.grain.photo.exif", "e6", unnamed);
    let scanned = json!({"photo": format!("at://{me}/social.grain.photo/g1p0"), "make": "PLUSTEK", "model": "OpticFilm 8300i", "createdAt": NOW});
    w.put(&me, "social.grain.photo.exif", "e7", scanned);
    // Two stories of the year; two favorites and a comment by others, and
    // one of each its own; two followers of the year, and one before it.
    for (rkey, date) in [("s1", "04-01"), ("s2", "08-01")] {
        let story = json!({"media": blob(), "aspectRatio": {"width": 9, "height": 16}, "createdAt": at(date)});
        w.put(&me, "social.grain.story", rkey, story);
    }
    w.favorite("did:plc:fan0", "f0", &march, NOW);
    w.favorite("did:plc:fan1", "f1", &march, NOW);
    w.favorite(&me, "f2", &march, NOW);
    for (did, rkey) in [(BOB, "c1"), (me.as_str(), "c2")] {
        let comment = json!({"subject": july, "text": "light", "createdAt": NOW});
        w.put(did, "social.grain.comment", rkey, comment);
    }
    for (did, rkey, when) in [
        (ALICE, "fo1", at("05-01")),
        (BOB, "fo2", at("06-01")),
        (CAROL, "fo3", "2024-06-01T12:00:00.000Z".into()),
    ] {
        let follow = json!({"subject": me, "createdAt": when});
        w.put(did, "social.grain.graph.follow", rkey, follow);
    }
    // Three others' years, of five photos each, with no stories, favorites
    // or comments, the first's on a phone: everyone else on Grain, ranked;
    // and one of two photos, too few to be.
    for n in 0..3 {
        let did = format!("did:plc:other{n}");
        w.holding(&did, "o", &at("05-01"), 5);
        for p in (0..5).filter(|_| n == 0) {
            let photo = format!("at://{did}/social.grain.photo/op{p}");
            let exif = json!({"photo": photo, "make": "Apple", "model": "iPhone 15", "fNumber": 1_780_000, "createdAt": NOW});
            w.put(&did, "social.grain.photo.exif", &format!("e{p}"), exif);
        }
    }
    w.holding("did:plc:few", "o", &at("05-01"), 2);
    let year = Year {
        year: 2025,
        over: true,
    };
    assert_eq!(rank_year(&w.index, year, NOW).unwrap(), 4);

    let (status, body) = w.get_as(&format!("{YEAR}?actor={me}&year=2025")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        ids(&body),
        [
            "cover", "numbers", "top-nine", "gear", "places", "type", "summary"
        ]
    );
    assert_eq!(
        slide(&body, "numbers")["alt"],
        "Your 2025 on Grain in numbers: 7 photos in 2 galleries, 2 stories, 2 favorites and 1 comment on them, and 2 new followers. Most photos in July: 4."
    );
    assert_eq!(
        slide(&body, "gear")["alt"],
        "Your camera of 2025: Ricoh GR II, 66% of photos, then Fujifilm X100V. Most often at 28mm, on GR LENS."
    );
    assert_eq!(
        slide(&body, "places")["alt"],
        "Your 2025 around the world: 2 regions in 2 countries, the most in Oregon (1 gallery, 4 photos), then Portugal."
    );
    // Every photo naming its focal length was shot at 28 or 35mm, and no
    // one else posted a story: a Street Shooter, the most stories told.
    assert_eq!(
        slide(&body, "type")["alt"],
        "Your photographer type of 2025: Street Shooter. 100% of photos at 28 to 40mm. 2 stories, more than almost anyone on Grain."
    );
    assert_eq!(
        slide(&body, "summary")["alt"],
        "Your 2025 on Grain on one card, under its Top Nine: Street Shooter, 7 photos in 2 galleries, shot on the Ricoh GR II, in 2 regions of 2 countries."
    );
}

#[tokio::test]
async fn a_year_short_of_its_photos_says_how_many_more() {
    let w = world().await;
    let me = w.did.clone();
    w.holding(&me, "g1", "2025-03-01T12:00:00.000Z", 3);
    w.holding(&me, "g2", "2025-04-01T12:00:00.000Z", 1);
    let (status, body) = w.get_as(&format!("{YEAR}?actor={me}&year=2025")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["photoCount"], 4);
    assert_eq!(body["minimum"], 5);
    assert!(body.get("topNine").is_none(), "{body}");
    assert_eq!(body["slides"][0]["id"], "soon");
    assert_eq!(
        body["slides"][0]["alt"],
        "4 of 5 photos in your 2025: post 1 more to unwrap it."
    );
    // Its story is there to add, but no post: nothing unwrapped to show.
    let soon = &body["slides"][0];
    assert_eq!(soon["story"]["media"]["$upload"], soon["image"]);
    assert!(body.get("post").is_none(), "{body}");
}

#[tokio::test]
async fn a_year_is_anyones_to_see() {
    let w = world().await;
    let me = w.did.clone();
    w.profile(&me, "Me");
    let path = format!("{YEAR}?actor={me}&year=2025");
    w.holding(&me, "g1", "2025-03-01T12:00:00.000Z", 4);
    w.holding(&me, "g2", "2025-04-01T12:00:00.000Z", 2);

    // Anyone sees it whole, in its account's name, with nothing to write.
    let (status, body) = w.get(&path).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["shared"].as_bool(), body["viewer"]["own"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(body["photoCount"], 6);
    assert_eq!(body["topNine"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        body["card"],
        format!("https://grain.test/og/profile/{me}/wrapped/2025")
    );
    assert!(body.get("post").is_none(), "{body}");
    for slide in body["slides"].as_array().unwrap() {
        assert!(slide.get("story").is_none(), "{slide}");
    }
    // Its page, to share: by its DID, as its handle is not verified here.
    assert_eq!(body["actor"]["handle"], "handle.invalid");
    assert_eq!(
        slide(&body, "top-nine")["link"],
        format!("https://grain.test/profile/{me}/wrapped/2025")
    );
    let alt = slide(&body, "top-nine")["alt"].as_str().unwrap();
    assert!(
        alt.starts_with("Me's Top Nine of 2025, the galleries people loved most: g2, 0 favorites;"),
        "{alt}"
    );
    // Its account sees it whole, its own, with the post sharing it.
    let (_, mine) = w.get_as(&path).await;
    assert_eq!(
        (mine["shared"].as_bool(), mine["viewer"]["own"].as_bool()),
        (Some(true), Some(true))
    );
    assert!(mine["post"].is_object(), "{mine}");

    // Sharing it, as old builds still ask, changes nothing: short of its
    // photos refused, shared twice or no longer, all the same.
    w.holding(&me, "g0", "2024-03-01T12:00:00.000Z", 4);
    let (status, refused) = w.share(2024, true).await;
    assert_eq!(
        (status, refused["message"].as_str()),
        (
            400,
            Some("2024 has 4 of the 5 photos it needs to be shared")
        )
    );
    let (status, shared) = w.share(2025, true).await;
    assert_eq!(
        (status, shared),
        (200, json!({"year": 2025, "shared": true}))
    );
    w.share(2025, true).await;
    let (status, _) = w.share(2025, false).await;
    assert_eq!(status, 200);
    let (_, again) = w.get(&path).await;
    assert_eq!(again, body);
}

#[tokio::test]
async fn a_year_short_of_its_photos_shows_others_nothing() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    w.holding(ALICE, "g1", "2025-03-01T12:00:00.000Z", 2);
    let (status, body) = w.get(&format!("{YEAR}?actor=alice.test&year=2025")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["shared"], true);
    assert_eq!(body["photoCount"], 2);
    assert_eq!(body["slides"], json!([]));
    assert!(body.get("topNine").is_none(), "{body}");
}

#[tokio::test]
async fn a_year_not_begun_or_of_an_account_not_shown_is_refused() {
    let w = world().await;
    let this: i64 = grain::keys::now_iso()[..4].parse().unwrap();
    let (status, body) = w
        .get(&format!("{YEAR}?actor=alice.test&year={}", this + 1))
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("InvalidRequest")),
        "{body}"
    );
    let (status, _) = w.get(&format!("{YEAR}?actor=alice.test&year=2023")).await;
    assert_eq!(status, 400);
    w.sql("INSERT INTO takedown VALUES (?1, ?2)", &[ALICE, NOW]);
    let (status, body) = w.get(&format!("{YEAR}?actor=alice.test&year=2025")).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("AccountTakedown")),
        "{body}"
    );
    // Only an account shares a year: its own, one begun, and not before
    // Grain was; with what to share.
    let input = json!({"year": 2025, "shared": true});
    let (status, _) = w.served.post(&format!("/xrpc/{SHARE}"), &input).await;
    assert_eq!(status, 401);
    for (year, why) in [
        (this + 1, format!("{} has not begun", this + 1)),
        (2023, "year must be at least 2024".into()),
    ] {
        let (status, body) = w.share(year, true).await;
        assert_eq!(
            (status, body["message"].as_str()),
            (400, Some(why.as_str()))
        );
    }
    let (status, body) = w.post_raw(b"{}").await;
    assert_eq!(status, 400, "{body}");
}

#[tokio::test]
async fn a_server_with_no_public_url_or_index_has_no_years() {
    let dir = tempfile::tempdir().unwrap();
    let served = common::served_app(App {
        ctx: net::ctx(dir.path(), &[]),
        index: Some(Arc::new(Index::memory().unwrap())),
        did: Some(AUD.into()),
        cdn: Cdn::default(),
        bsky_appview: None,
        public_url: None,
        admins: Vec::new(),
        moderation: None,
        cards: Default::default(),
        rankings: Default::default(),
        groups: None,
        admission: Default::default(),
        videos: None,
        clips: Default::default(),
        automatic: Default::default(),
        clip_wait: grain_serve::clip::WAIT,
        describe: None,
    })
    .await;
    let (status, body) = served.get(&format!("{YEAR}?actor={ALICE}")).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (501, Some("MethodNotImplemented"))
    );
    let input = json!({"year": 2025, "shared": true});
    let (status, body) = common::served()
        .await
        .post(&format!("/xrpc/{SHARE}"), &input)
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (501, Some("MethodNotImplemented"))
    );
}
