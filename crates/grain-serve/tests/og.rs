//! The OpenGraph cards, asked for as a link unfurler asks: drawn from the
//! index, with their images from a CDN of the test's own, which draws
//! every photo red, every avatar blue and every group's picture green, and
//! has no image for a blob [`MISSING`]. A card is a JPEG: its colors are
//! read back as near as JPEG keeps them ([`snap`]).

use axum::extract::Path;
use axum::http::header;
use grain::env::{Ctx, Env};
use grain_serve::App;
use grain_serve::cdn::Cdn;
use grain_serve::index::{Index, Label};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const NOW: &str = "2026-10-31T12:00:00.000Z";
const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const GREEN: [u8; 3] = [0, 255, 0];

// Blobs' CIDs, each the raw CID of its name: real ones, as the index
// takes a blob only with a CID in its $link.
const ONE: &str = "bafkreidwslb22nkaxoadyaqlhlxgntmiq4jdenhkbrxhcq6avxlt75br5u";
const TWO: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
const MISSING: &str = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";
const AVATAR: &str = "bafkreiehxpuhtr5f6v4eu4byjo2j7kkrhjvd7psmfu4imnpdzb3bdqb7vy";
const STORY: &str = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";
const BLACK: [u8; 3] = [0, 0, 0];

/// A PNG `w` by `h` of one color.
fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let data: Vec<u8> = (0..w * h).flat_map(|_| rgb).collect();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    out
}

/// The presets the CDN was asked for, in turn.
type Asked = Arc<Mutex<Vec<String>>>;

/// A CDN serving each image as imgproxy's presets name them, saying on
/// `asked` which, and groups' pictures as grain-serve draws them.
async fn cdn(asked: Asked) -> String {
    let app = axum::Router::new()
        .route(
            "/{sig}/{preset}/plain/{did}/{cid}",
            axum::routing::get(
                move |Path((_, preset, _, cid)): Path<(String, String, String, String)>| async move {
                    let rgb = if preset == "avatar_og" { BLUE } else { RED };
                    asked.lock().unwrap().push(preset);
                    match cid.as_str() {
                        MISSING => Err(axum::http::StatusCode::NOT_FOUND),
                        _ => Ok(([(header::CONTENT_TYPE, "image/png")], png(40, 30, rgb))),
                    }
                },
            ),
        )
        .route(
            "/group-picture/{*path}",
            axum::routing::get(|| async { ([(header::CONTENT_TYPE, "image/png")], png(40, 40, GREEN)) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

struct World {
    index: Arc<Index>,
    base: String,
    http: reqwest::Client,
    asked: Asked,
}

async fn world() -> World {
    let index = Arc::new(Index::memory().unwrap());
    let asked = Asked::default();
    let url = cdn(asked.clone()).await;
    let app = App {
        cdn: Cdn::new(Some(&url), Some("00"), Some("00"))
            .unwrap()
            .with_spaces(&url, b"k"),
        index: Some(index.clone()),
        ..App::bare(Ctx::new(Env::from_vars(|_| None)))
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(grain_serve::serve(listener, Arc::new(app)));
    for (did, handle) in [(ALICE, "alice.test"), (BOB, "bob.test")] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
    }
    World {
        index,
        base,
        http: reqwest::Client::new(),
        asked,
    }
}

fn blob(cid: &str) -> Value {
    json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/png", "size": 1000})
}

/// The colors of a card's pixels, each channel within [`NEAR`] of none or
/// full read as that, in rows `width` wide.
struct Drawn {
    rgb: Vec<u8>,
    width: usize,
}

/// How far JPEG may move a channel of a flat color.
const NEAR: u8 = 24;

fn snap(c: u8) -> u8 {
    match c {
        c if c < NEAR => 0,
        c if c > u8::MAX - NEAR => u8::MAX,
        c => c,
    }
}

impl Drawn {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    /// How many pixels are `rgb`.
    fn count(&self, rgb: [u8; 3]) -> usize {
        self.rgb
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| **p == rgb)
            .count()
    }
}

impl World {
    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        self.index.put_at(&uri, &cid, &record, NOW).unwrap();
        uri
    }

    fn profile(&self, did: &str, name: &str) {
        let record = json!({"displayName": name, "avatar": blob(AVATAR), "createdAt": NOW});
        self.put(did, "social.grain.actor.profile", "self", record);
    }

    /// A gallery of `did`'s with a photo for each of `cids`, made at
    /// `created`.
    fn gallery(&self, did: &str, rkey: &str, cids: &[&str], extra: Value) -> String {
        let mut record = json!({"title": "Fog", "createdAt": NOW});
        for (k, v) in extra.as_object().unwrap() {
            record[k] = v.clone();
        }
        let gallery = self.put(did, "social.grain.gallery", rkey, record);
        for (i, cid) in cids.iter().enumerate() {
            let rkey = format!("{rkey}p{i}");
            let photo = json!({"photo": blob(cid), "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW});
            let photo = self.put(did, "social.grain.photo", &rkey, photo);
            let item = json!({"gallery": gallery, "item": photo, "position": i, "createdAt": NOW});
            self.put(did, "social.grain.gallery.item", &rkey, item);
        }
        gallery
    }

    fn story(&self, did: &str, rkey: &str, extra: Value) -> String {
        let mut record = json!({"media": blob(STORY), "aspectRatio": {"width": 4, "height": 3}, "createdAt": NOW});
        for (k, v) in extra.as_object().unwrap() {
            record[k] = v.clone();
        }
        self.put(did, "social.grain.story", rkey, record)
    }

    fn label(&self, uri: &str, val: &str) {
        let label = Label {
            src: "did:plc:labeler".into(),
            uri: uri.into(),
            val: val.into(),
            neg: false,
            cts: NOW.into(),
            exp: None,
        };
        self.index.label(&label).unwrap();
    }

    /// The card at `path`, which is a JPEG, cacheable for five minutes.
    async fn card(&self, path: &str) -> Drawn {
        self.drawn(path, (1200, 630)).await
    }

    /// The slide at `path`, as tall as a phone's screen.
    async fn slide(&self, path: &str) -> Drawn {
        self.drawn(path, (1080, 1920)).await
    }

    /// The picture at `path`, which is a JPEG `size`, cacheable for five
    /// minutes.
    async fn drawn(&self, path: &str, size: (u32, u32)) -> Drawn {
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "{path}");
        let headers = res.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=300");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let bytes = res.bytes().await.unwrap();
        let jpeg = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg);
        let jpeg = jpeg.unwrap().to_rgb8();
        assert_eq!(jpeg.dimensions(), size);
        let rgb = jpeg.into_raw().into_iter().map(snap).collect();
        Drawn {
            rgb,
            width: size.0 as usize,
        }
    }

    async fn status(&self, path: &str) -> u16 {
        let res = self.http.get(format!("{}{path}", self.base)).send().await;
        res.unwrap().status().as_u16()
    }
}

/// Whether `card` says only what is missing: dark, but for a line of
/// light text in the middle.
fn missing(card: &Drawn) -> bool {
    let light = card
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| p[0] >= 128);
    let rows: Vec<usize> = light.map(|(i, _)| i / 1200).collect();
    !rows.is_empty() && rows.iter().all(|y| (300..330).contains(y)) && card.count(RED) == 0
}

#[tokio::test]
async fn a_gallery_shows_its_photos_and_its_author() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    w.gallery(ALICE, "g1", &[ONE], json!({}));
    // A photo on its own is as tall as the card, whole, the bar over it.
    let card = w.card("/og/profile/alice.test/gallery/g1").await;
    assert_eq!(card.at(600, 5), RED);
    assert_eq!(card.at(600, 265), RED);
    assert_eq!(card.at(10, 265), BLACK, "contained, not cut");
    assert_eq!(card.at(52, 574), BLUE, "the avatar");
    // Drawn from the presets kept JPEG for grain-serve, fetched at once.
    let mut asked = w.asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(asked, ["avatar_og", "feed_fullsize_og"]);
    // By DID too, and with some photos the CDN has no image for.
    w.gallery(ALICE, "g2", &[ONE, MISSING, TWO], json!({}));
    let card = w.card(&format!("/og/profile/{ALICE}/gallery/g2")).await;
    assert!(card.count(RED) > 10_000);
    assert_eq!(card.at(600, 5), BLACK, "scattered on a dark ground");
    // Asked again, the card is the one drawn, though the gallery changed.
    w.label(&format!("at://{ALICE}/social.grain.gallery/g2"), "nudity");
    let again = w.card(&format!("/og/profile/{ALICE}/gallery/g2")).await;
    assert_eq!(again.rgb, card.rgb);
    // One whose only photo the CDN has no image for is its face.
    w.gallery(ALICE, "g3", &[MISSING], json!({}));
    let card = w.card("/og/profile/alice.test/gallery/g3").await;
    assert_eq!(card.count(RED), 0);
    assert_eq!(card.at(600, 220), BLUE, "the avatar, drawn large");
}

#[tokio::test]
async fn a_label_leaves_the_photos_out() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let labeled = w.gallery(ALICE, "g1", &[ONE], json!({}));
    w.label(&labeled, "nudity");
    let card = w.card("/og/profile/alice.test/gallery/g1").await;
    assert_eq!(card.count(RED), 0);
    assert_eq!(card.at(600, 220), BLUE, "the author is not labeled");
    assert!(card.count(BLUE) > 20_000, "drawn large");
    // Its author's label, as a self-label.
    let self_labels = json!({"labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "nudity"}]}});
    w.gallery(ALICE, "g2", &[ONE], self_labels);
    let card = w.card("/og/profile/alice.test/gallery/g2").await;
    assert_eq!(card.count(RED), 0);
    // A photo with a label of its own is left out of the rest.
    let photo = format!("at://{ALICE}/social.grain.photo/g3p0");
    w.gallery(ALICE, "g3", &[ONE], json!({}));
    w.label(&photo, "porn");
    let card = w.card("/og/profile/alice.test/gallery/g3").await;
    assert_eq!(card.count(RED), 0);
    // A label on the account leaves out its photos and its avatar.
    w.profile(BOB, "Bob");
    w.gallery(BOB, "g1", &[ONE], json!({}));
    w.label(BOB, "spam");
    let card = w.card("/og/profile/bob.test/gallery/g1").await;
    assert_eq!(card.count(RED) + card.count(BLUE), 0);
}

#[tokio::test]
async fn what_is_not_shown_is_not_found() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let hidden = w.gallery(ALICE, "g1", &[ONE], json!({}));
    w.label(&hidden, "!hide");
    w.gallery(BOB, "g1", &[ONE], json!({}));
    w.story(BOB, "s1", json!({}));
    w.index.take_down(BOB).unwrap();
    for path in [
        "/og/profile/alice.test/gallery/g1",
        "/og/profile/alice.test/gallery/nope",
        "/og/profile/nobody.test/gallery/g1",
        "/og/profile/bob.test/gallery/g1",
        "/og/profile/bob.test",
        "/og/profile/nobody.test",
        "/og/profile/bob.test/story/s1",
        "/og/profile/alice.test/story/nope",
        "/og/profile/nobody.test/story/s1",
    ] {
        assert!(missing(&w.card(path).await), "{path}");
    }
}

#[tokio::test]
async fn a_profile_shows_a_photo_of_each_of_its_latest_galleries() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    w.gallery(ALICE, "g1", &[ONE, TWO], json!({}));
    let labeled = w.gallery(ALICE, "g2", &[ONE], json!({}));
    w.label(&labeled, "nudity");
    let self_labels = json!({"labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "nudity"}]}});
    w.gallery(ALICE, "g3", &[ONE], self_labels);
    // The one gallery left fills the frame with its first photo.
    let card = w.card("/og/profile/alice.test").await;
    assert_eq!(card.at(600, 265), RED);
    assert_eq!(card.at(52, 574), BLUE);
    // An account labeled shows neither.
    w.label(
        &format!("at://{ALICE}/social.grain.actor.profile/self"),
        "spam",
    );
    let card = w.card(&format!("/og/profile/{ALICE}")).await;
    assert_eq!(card.count(RED) + card.count(BLUE), 0);
    // An account with no profile, and no handle that is one, is named by
    // its DID.
    w.index.track("did:plc:carol").unwrap();
    let card = w.card("/og/profile/did:plc:carol").await;
    assert!(!missing(&card));
    assert_eq!(card.count(BLUE), 0);
}

#[tokio::test]
async fn a_groups_card_draws_no_grain_profile_of_it() {
    let w = world().await;
    // Bob is a group, signed in to Grain once, which made him a profile.
    w.profile(BOB, "Made by Grain");
    let group = grain_serve::index::groups::Group {
        did: BOB.into(),
        display_name: Some("Riders".into()),
        galleries: "none".into(),
        roles: json!({}),
        ..Default::default()
    };
    w.index.keep_group(&group).unwrap();
    let card = w.card("/og/profile/bob.test").await;
    assert!(!missing(&card));
    assert_eq!(card.count(BLUE), 0, "its Grain profile's avatar");
}

#[tokio::test]
async fn a_group_shows_its_public_pool_and_its_own_picture() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    // Bob is a group anyone sees the face of, Alice a member of it.
    let group = grain_serve::index::groups::Group {
        did: BOB.into(),
        display_name: Some("Fujifilm".into()),
        avatar: Some(AVATAR.into()),
        galleries: "public".into(),
        roles: json!({}),
        members: vec![grain_serve::index::groups::Member {
            did: ALICE.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    w.index.keep_group(&group).unwrap();
    w.put(
        BOB,
        "org.atgrp.declaration",
        "self",
        json!({"createdAt": NOW}),
    );
    // With nothing in its pool yet, its face: its picture, drawn large.
    let card = w.card("/og/profile/bob.test").await;
    assert!(!missing(&card));
    assert_eq!(card.at(600, 220), GREEN);
    assert_eq!(card.count(RED) + card.count(BLUE), 0);
    // A gallery Alice put in its pool, twice, and one Carol, not a
    // member, did.
    let fog = w.gallery(ALICE, "g1", &[ONE], json!({}));
    let submit = |did: &str, rkey: &str, gallery: &str| {
        let record = json!({"group": BOB, "gallery": gallery, "createdAt": NOW});
        w.put(did, "social.grain.group.submission", rkey, record);
    };
    submit(ALICE, "s1", &fog);
    submit(ALICE, "s2", &fog);
    w.index.track("did:plc:carol").unwrap();
    let carols = w.gallery("did:plc:carol", "g1", &[TWO], json!({}));
    submit("did:plc:carol", "s1", &carols);
    let card = w.card(&format!("/og/profile/{BOB}")).await;
    assert_eq!(card.at(600, 265), RED, "the one photo fills the frame");
    assert_eq!(card.at(52, 574), GREEN, "its picture in the bar");
    // A group whose face is its members' alone shows anyone neither.
    let dana = "did:plc:dana";
    w.index.track(dana).unwrap();
    w.index
        .keep_group(&grain_serve::index::groups::Group {
            did: dana.into(),
            meta_refused: true,
            ..group
        })
        .unwrap();
    let record = json!({"group": dana, "gallery": fog, "createdAt": NOW});
    w.put(ALICE, "social.grain.group.submission", "s4", record);
    let card = w.card(&format!("/og/profile/{dana}")).await;
    assert!(!missing(&card));
    assert_eq!(card.count(RED) + card.count(GREEN), 0);
}

#[tokio::test]
async fn a_groups_card_shows_the_galleries_it_posted_itself() {
    let w = world().await;
    // Bob is a group whose galleries are its members' alone, signed in to
    // Grain as itself to post one in its own repo.
    let group = grain_serve::index::groups::Group {
        did: BOB.into(),
        display_name: Some("Riders".into()),
        avatar: Some(AVATAR.into()),
        galleries: "members".into(),
        roles: json!({}),
        ..Default::default()
    };
    w.index.keep_group(&group).unwrap();
    let card = w.card("/og/profile/bob.test").await;
    assert_eq!(card.count(RED), 0, "nothing posted yet");
    w.gallery(BOB, "g1", &[ONE], json!({}));
    // By its DID, a URL no card was kept for yet.
    let card = w.card(&format!("/og/profile/{BOB}")).await;
    assert_eq!(card.at(600, 265), RED, "its own photo fills the frame");
}

#[tokio::test]
async fn a_story_shows_its_photo_on_black() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    w.story(ALICE, "s1", json!({}));
    let card = w.card("/og/profile/alice.test/story/s1").await;
    assert_eq!(card.at(600, 300), RED);
    assert_eq!(card.at(10, 300), BLACK, "contained, not cut");
    assert_eq!(card.at(46, 592), BLUE, "the avatar");
    // With a label, the story's author along the foot is all it shows.
    let self_labels = json!({"labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "nudity"}]}});
    w.story(ALICE, "s2", self_labels);
    let card = w.card("/og/profile/alice.test/story/s2").await;
    assert_eq!(card.count(RED), 0);
    assert_eq!(card.at(600, 300), BLACK);
    // An author with no profile is named by their handle.
    w.story(BOB, "s1", json!({}));
    let card = w.card("/og/profile/bob.test/story/s1").await;
    assert_eq!(card.count(BLUE), 0);
    assert_eq!(card.at(600, 300), RED);
}

#[tokio::test]
async fn a_years_top_nine_shows_each_gallerys_first_photo() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let loved = w.gallery(
        ALICE,
        "g1",
        &[ONE, TWO],
        json!({"createdAt": "2025-03-01T12:00:00.000Z"}),
    );
    let favorite = json!({"subject": loved, "createdAt": NOW});
    w.put(BOB, "social.grain.favorite", "f1", favorite);
    let labeled = w.gallery(
        ALICE,
        "g2",
        &[ONE],
        json!({"createdAt": "2025-04-01T12:00:00.000Z"}),
    );
    w.label(&labeled, "nudity");
    w.gallery(
        ALICE,
        "g3",
        &[ONE],
        json!({"createdAt": "2024-04-01T12:00:00.000Z"}),
    );
    let slide = w
        .slide("/og/profile/alice.test/wrapped/2025/top-nine")
        .await;
    // The most favorited first, its first photo filling its tile; the
    // labeled one's tile shows none; a gallery of 2024, no tile at all.
    let tile = |n: usize| (72 + n * 316 + 152, 540 + 152);
    let (x, y) = tile(0);
    assert_eq!(slide.at(x, y), RED);
    let (x, y) = tile(1);
    assert_ne!(slide.at(x, y), RED);
    // Its tile's foot is shaded under how many favorited it.
    let side = 304 * 304;
    assert!(
        (side / 2..side).contains(&slide.count(RED)),
        "{}",
        slide.count(RED)
    );
    assert_eq!(slide.at(120, 1740), BLUE, "the avatar");
    let mut asked = w.asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(asked, ["avatar_og", "feed_thumbnail_og"]);
    // How many photos it still needs shows none.
    let path = format!("/og/profile/{ALICE}/wrapped/2025/soon");
    let slide = w.slide(&path).await;
    assert_eq!(slide.count(RED), 0, "{path}");
    assert_eq!(slide.at(120, 1740), BLUE, "{path}");
    // A year with its photos needs none more; 2024 has five.
    let photos = [ONE, ONE, TWO, TWO];
    w.gallery(
        ALICE,
        "g4",
        &photos,
        json!({"createdAt": "2024-05-01T12:00:00.000Z"}),
    );
    let next: i64 = grain::keys::now_iso()[..4].parse::<i64>().unwrap() + 1;
    for path in [
        "/og/profile/alice.test/wrapped/2024/soon".to_string(),
        "/og/profile/alice.test/wrapped/2025/nope".into(),
        "/og/profile/alice.test/wrapped/2025/unshared".into(),
        format!("/og/profile/alice.test/wrapped/{next}/top-nine"),
        "/og/profile/alice.test/wrapped/2023/top-nine".into(),
        "/og/profile/alice.test/wrapped/soon/top-nine".into(),
        "/og/profile/nobody.test/wrapped/2025/top-nine".into(),
    ] {
        assert!(missing(&w.card(&path).await), "{path}");
    }
}

#[tokio::test]
async fn a_slide_of_the_year_running_names_its_author_as_a_card_does() {
    let w = world().await;
    // Bob has no profile, and posted this year.
    let now = grain::keys::now_iso();
    w.gallery(BOB, "g1", &[ONE], json!({"createdAt": now}));
    let this = &now[..4];
    let slide = w
        .slide(&format!("/og/profile/bob.test/wrapped/{this}/top-nine"))
        .await;
    assert_eq!(slide.at(72 + 152, 540 + 152), RED);
    assert_eq!(slide.count(BLUE), 0, "no avatar");
    // Taken down, none of his slides is there (numbers, as top-nine's
    // card is kept from before).
    w.index.take_down(BOB).unwrap();
    let path = format!("/og/profile/bob.test/wrapped/{this}/numbers");
    assert!(missing(&w.card(&path).await), "{path}");
}

#[tokio::test]
async fn a_years_numbers_gear_months_and_places_are_drawn() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let at = json!({
        "createdAt": "2025-03-01T12:00:00.000Z",
        "location": {"value": "8a2830959c2ffff", "name": "Alfama"},
        "address": {"locality": "Lisbon", "country": "PT"},
    });
    w.gallery(ALICE, "g1", &[ONE, TWO], at);
    let photo = format!("at://{ALICE}/social.grain.photo/g1p0");
    let exif = json!({
        "photo": photo, "make": "SONY", "model": "ILCE-7M3", "lensModel": "FE 24-105mm F4 G OSS",
        "focalLengthIn35mmFormat": 35_000_000, "fNumber": 4_000_000, "iSO": 400_000_000, "createdAt": NOW,
    });
    w.put(ALICE, "social.grain.photo.exif", "e1", exif);
    // A second camera, and a favorite from Bob: a row of numbers, and a
    // chip under the card, the Sony first with two photos.
    let canon = json!({"photo": format!("at://{ALICE}/social.grain.photo/g1p1"), "make": "Canon", "model": "Canon EOS R5", "createdAt": NOW});
    w.put(ALICE, "social.grain.photo.exif", "e2", canon);
    w.gallery(
        ALICE,
        "g3",
        &[TWO],
        json!({"createdAt": "2025-03-02T12:00:00.000Z"}),
    );
    let sony = json!({"photo": format!("at://{ALICE}/social.grain.photo/g3p0"), "make": "SONY", "model": "ILCE-7M3", "createdAt": NOW});
    w.put(ALICE, "social.grain.photo.exif", "e3", sony);
    let gallery = format!("at://{ALICE}/social.grain.gallery/g1");
    let favorite = json!({"subject": gallery, "createdAt": NOW});
    w.put(BOB, "social.grain.favorite", "f1", favorite);
    // Numbers are drawn over their busiest month's gallery, blurred and
    // darkened: red, faintly, and nowhere the photo itself.
    let slide = w.slide("/og/profile/alice.test/wrapped/2025/numbers").await;
    assert_eq!(slide.count(RED), 0, "no photo as it is");
    let [r, g, b] = slide.at(900, 120);
    assert!(r > g + 30 && r > b + 30, "its photo, blurred: {r} {g} {b}");
    assert_eq!(slide.at(120, 1740), BLUE, "the avatar");
    // Its months are on it, and no slide of their own.
    let path = "/og/profile/alice.test/wrapped/2025/months";
    assert!(missing(&w.card(path).await), "{path}");
    // Gear shows its camera on a card, under the photo it took.
    let slide = w.slide("/og/profile/alice.test/wrapped/2025/gear").await;
    assert_eq!(slide.at(540, 600), RED, "the camera's photo");
    assert_eq!(slide.at(120, 1740), BLUE, "the avatar");
    // Bob's camera took no gallery's first photo: its card has none.
    let at = json!({"createdAt": "2025-03-01T12:00:00.000Z"});
    w.gallery(BOB, "g1", &[ONE, TWO], at);
    let exif = json!({"photo": format!("at://{BOB}/social.grain.photo/g1p1"), "make": "SONY", "model": "ILCE-7M3", "createdAt": NOW});
    w.put(BOB, "social.grain.photo.exif", "e1", exif);
    let slide = w.slide("/og/profile/bob.test/wrapped/2025/gear").await;
    assert_eq!(slide.count(RED), 0, "no photo");
    // Places show each one's cover.
    let slide = w.slide("/og/profile/alice.test/wrapped/2025/places").await;
    assert_eq!(slide.at(306, 840), RED, "its stamp's photo");
    // A year whose photos name no camera has no gear, nor a type before it
    // is ranked; one whose galleries name no place, no places.
    let at = json!({"createdAt": "2024-03-01T12:00:00.000Z"});
    w.gallery(ALICE, "g2", &[ONE], at);
    for slide in ["gear", "type", "places"] {
        let path = format!("/og/profile/alice.test/wrapped/2024/{slide}");
        assert!(missing(&w.card(&path).await), "{path}");
    }
    // Bob's places: two in Portugal, one in its north, whose photos are
    // labeled, drawn with no cover, and one whose address names no region
    // or country, left out.
    let place = |rkey: &str, address: Value| {
        let mut at = json!({"createdAt": "2025-03-01T12:00:00.000Z", "location": {"value": "8a2830959c2ffff", "name": "Alfama"}});
        if !address.is_null() {
            at["address"] = address;
        }
        w.gallery(BOB, rkey, &[ONE], at);
        w.label(&format!("at://{BOB}/social.grain.photo/{rkey}p0"), "nudity");
    };
    place("p1", json!({"locality": "Lisbon", "country": "PT"}));
    place(
        "p2",
        json!({"locality": "Porto", "region": "Norte", "country": "PT"}),
    );
    place("p3", Value::Null);
    let slide = w.slide("/og/profile/bob.test/wrapped/2025/places").await;
    assert_eq!(slide.count(RED), 0, "no labeled photo");
    // His year on one card, in two regions of one country.
    w.slide("/og/profile/bob.test/wrapped/2025/summary").await;
}

#[tokio::test]
async fn a_years_type_is_drawn_under_a_photo_of_it() {
    use grain_serve::read::photographer::rank_year;
    use grain_serve::read::wrapped::Year;
    let w = world().await;
    w.profile(ALICE, "Alice");
    // Alice's five photos, each at 35mm, from three countries, and a
    // story, against Bob's naming nothing, and Carol's one photo, too few
    // to be ranked.
    let at = |country: &str| json!({"createdAt": "2025-03-01T12:00:00.000Z", "location": {"value": "8a2830959c2ffff", "name": "Here"}, "address": {"country": country}});
    w.gallery(ALICE, "g1", &[ONE, TWO], at("PT"));
    w.gallery(ALICE, "g2", &[TWO, TWO], at("US"));
    w.gallery(ALICE, "g3", &[TWO], at("US"));
    let photos = ["g1p0", "g1p1", "g2p0", "g2p1", "g3p0"];
    for (n, photo) in photos.iter().enumerate() {
        let exif = json!({
            "photo": format!("at://{ALICE}/social.grain.photo/{photo}"),
            "focalLengthIn35mmFormat": 35_000_000, "createdAt": NOW,
        });
        w.put(ALICE, "social.grain.photo.exif", &format!("e{n}"), exif);
    }
    w.story(
        ALICE,
        "s1",
        json!({"createdAt": "2025-04-01T12:00:00.000Z"}),
    );
    let plain = json!({"createdAt": "2025-03-01T12:00:00.000Z"});
    w.gallery(BOB, "g1", &[TWO, TWO, TWO, TWO, TWO], plain.clone());
    w.gallery("did:plc:carol", "g1", &[TWO], plain);
    let year = Year {
        year: 2025,
        over: true,
    };
    assert_eq!(rank_year(&w.index, year, NOW).unwrap(), 2);
    // A Globetrotter, shown by the gallery away from the country most were.
    let slide = w.slide("/og/profile/alice.test/wrapped/2025/type").await;
    assert_eq!(
        slide.at(540, 200),
        RED,
        "its gallery's first photo, across the top"
    );
    assert_eq!(slide.at(120, 1740), BLUE, "the avatar");
    // Bob's year stands out on nothing.
    let path = "/og/profile/bob.test/wrapped/2025/type";
    assert!(missing(&w.card(path).await), "{path}");
    // A link to his year, though he has no name, has his handle.
    assert!(!missing(&w.card("/og/profile/bob.test/wrapped/2025").await));
    // Her year on one card: her Top Nine, Lisbon's red among them; his,
    // with no type, camera or regions; and none of a year he posted none in.
    let card = w.slide("/og/profile/alice.test/wrapped/2025/summary").await;
    assert!(card.count(RED) > 0, "her Top Nine");
    assert_eq!(card.at(120, 1740), BLUE, "the avatar");
    let card = w.slide("/og/profile/bob.test/wrapped/2025/summary").await;
    assert_ne!(card.at(120, 1740), BLUE, "no avatar");
    // Her cover: a photo of hers across it, a little darkened.
    let slide = w.slide("/og/profile/alice.test/wrapped/2025/cover").await;
    let [r, g, b] = slide.at(540, 200);
    assert!(
        r > 200 && g < 30 && b < 30,
        "a photo across it: {r} {g} {b}"
    );
    assert_eq!(slide.at(120, 1740), BLUE, "the avatar");
    let path = "/og/profile/bob.test/wrapped/2024/summary";
    assert!(missing(&w.card(path).await), "{path}");
}

#[tokio::test]
async fn a_years_link_shows_its_top_nine() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let photos = [ONE, ONE, TWO, TWO, ONE];
    let at = json!({"createdAt": "2025-03-01T12:00:00.000Z"});
    w.gallery(ALICE, "g1", &photos, at);
    // Its Top Nine at the left, its author beside it, by handle or DID.
    for actor in ["alice.test", ALICE] {
        let card = w.card(&format!("/og/profile/{actor}/wrapped/2025")).await;
        assert_eq!(card.at(126, 126), RED, "the first tile");
        assert_eq!(card.at(659, 560), BLUE, "the avatar");
    }
    // A year short of its photos, as one not there, is not found.
    let at = json!({"createdAt": "2024-03-01T12:00:00.000Z"});
    w.gallery(ALICE, "g2", &[ONE, TWO], at);
    for year in [2024, 2023] {
        let path = format!("/og/profile/alice.test/wrapped/{year}");
        assert!(missing(&w.card(&path).await), "{path}");
    }
}

#[tokio::test]
async fn a_card_needs_an_index_that_reads() {
    let ctx = Ctx::new(Env::from_vars(|_| None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(grain_serve::serve(listener, Arc::new(App::bare(ctx))));
    let res = reqwest::get(format!("{base}/og/profile/alice.test"))
        .await
        .unwrap();
    assert_eq!(res.status(), 404);

    let w = world().await;
    w.index
        .writing(|db| db.execute_batch("DROP TABLE label"))
        .unwrap();
    assert_eq!(w.status("/og/profile/alice.test/gallery/g1").await, 500);
}

/// What a zine's cover is drawn at on its card: its middle, a point just
/// inside its left edge, and one on the ground beside it.
const COVER_MIDDLE: (usize, usize) = (600, 315);
const COVER_EDGE: (usize, usize) = (412, 315);
const GROUND: (usize, usize) = (100, 315);

impl World {
    /// A photo of `did`'s, in no gallery.
    fn photo(&self, did: &str, rkey: &str) -> String {
        let record =
            json!({"photo": blob(ONE), "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW});
        self.put(did, "social.grain.photo", rkey, record)
    }

    /// A zine of `did`'s whose cover is `cover`, its words set in `font`.
    fn zine(&self, did: &str, rkey: &str, cover: Value, font: Option<&str>) -> String {
        let mut record = json!({"title": "Lisbon", "cover": cover, "spreads": [{"items": []}], "createdAt": NOW});
        if let Some(font) = font {
            record["font"] = font.into();
        }
        self.put(did, "social.grain.zine", rkey, record)
    }
}

/// `photo` filling its sheet, with `more` beside it.
fn filling(photo: &str, more: Value) -> Value {
    let mut item = json!({
        "$type": "social.grain.zine#photo",
        "photo": {"uri": photo, "cid": atproto::Cid::of_cbor(photo.as_bytes()).to_string()},
        "box": {"x": 0, "y": 0, "width": 10000, "height": 10000},
    });
    for (k, v) in more.as_object().unwrap() {
        item[k] = v.clone();
    }
    item
}

#[tokio::test]
async fn a_zine_shows_its_cover_on_a_ground() {
    let w = world().await;
    let photo = w.photo(ALICE, "p1");
    w.zine(
        ALICE,
        "z1",
        json!({"paper": "#ffffff", "items": [filling(&photo, json!({}))]}),
        None,
    );
    let card = w.card("/og/profile/alice.test/zine/z1").await;
    assert_eq!(card.at(COVER_MIDDLE.0, COVER_MIDDLE.1), RED);
    assert_ne!(card.at(GROUND.0, GROUND.1), RED);
    assert_ne!(
        card.at(GROUND.0, GROUND.1),
        WHITE,
        "light paper on a dark ground"
    );
    let cover = card.count(RED);
    assert!(
        (200_000..230_000).contains(&cover),
        "three wide to four tall: {cover}"
    );
    // Fetched at the preset kept JPEG, by DID too.
    assert_eq!(*w.asked.lock().unwrap(), ["feed_thumbnail_og"]);
    let card = w.card(&format!("/og/profile/{ALICE}/zine/z1")).await;
    assert_eq!(card.at(COVER_MIDDLE.0, COVER_MIDDLE.1), RED);
}

#[tokio::test]
async fn a_zines_cover_is_printed_as_the_record_says() {
    let w = world().await;
    let photo = w.photo(ALICE, "p1");
    let cover =
        |paper: &str, more: Value| json!({"paper": paper, "items": [filling(&photo, more)]});
    // A photocopy is grey and hard: red goes black.
    w.zine(
        ALICE,
        "z1",
        cover("#ffffff", json!({"effect": "photocopy"})),
        None,
    );
    let card = w.card("/og/profile/alice.test/zine/z1").await;
    assert_eq!(card.at(COVER_MIDDLE.0, COVER_MIDDLE.1), BLACK);
    assert_eq!(card.count(RED), 0);
    // Multiplied with green paper, red is black too.
    w.zine(
        ALICE,
        "z2",
        cover("#00ff00", json!({"blend": "multiply"})),
        None,
    );
    let card = w.card("/og/profile/alice.test/zine/z2").await;
    assert_eq!(card.at(COVER_MIDDLE.0, COVER_MIDDLE.1), BLACK);
    // A border inside its box, and words over it.
    let words = json!({"$type": "social.grain.zine#words", "text": "LISBON",
        "at": {"x": 1500, "y": 4000}, "size": 2000, "color": "#00ff00"});
    let border = json!({"border": {"width": 1000, "color": "#0000ff"}});
    let bordered = json!({"items": [filling(&photo, border), words]});
    w.zine(ALICE, "z3", bordered, Some("poster"));
    let card = w.card("/og/profile/alice.test/zine/z3").await;
    assert_eq!(card.at(COVER_EDGE.0, COVER_EDGE.1), BLUE);
    assert!(card.count(GREEN) > 2_000, "the words");
    assert!(card.count(RED) > 50_000);
}

#[tokio::test]
async fn a_zines_card_leaves_out_what_its_page_does() {
    let w = world().await;
    w.profile(ALICE, "Alice");
    let photo = w.photo(ALICE, "p1");
    let cover = json!({"paper": "#ffffff", "items": [filling(&photo, json!({}))]});
    // A label on the zine leaves its photos out: its paper shows.
    let labeled = w.zine(ALICE, "z1", cover.clone(), None);
    w.label(&labeled, "nudity");
    let card = w.card("/og/profile/alice.test/zine/z1").await;
    assert_eq!(card.count(RED), 0);
    assert_eq!(card.at(COVER_MIDDLE.0, COVER_MIDDLE.1), WHITE);
    // As does one on the photo, or a photo another account posted.
    w.zine(ALICE, "z2", cover.clone(), None);
    w.label(&photo, "porn");
    let card = w.card("/og/profile/alice.test/zine/z2").await;
    assert_eq!(card.count(RED), 0);
    let bobs = w.photo(BOB, "p1");
    w.zine(
        ALICE,
        "z3",
        json!({"items": [filling(&bobs, json!({}))]}),
        None,
    );
    let card = w.card("/og/profile/alice.test/zine/z3").await;
    assert_eq!(card.count(RED), 0);
    // One hidden, or not there, is not found; so is any where the zines
    // flag is off for its author.
    let hidden = w.zine(ALICE, "z4", cover.clone(), None);
    w.label(&hidden, "!hide");
    w.zine(BOB, "z1", cover, None);
    for path in [
        "/og/profile/alice.test/zine/z4",
        "/og/profile/alice.test/zine/nope",
    ] {
        assert!(missing(&w.card(path).await), "{path}");
    }
    w.index.gate(&grain_serve::flags::GATED).unwrap();
    assert!(missing(&w.card("/og/profile/bob.test/zine/z1").await));
}
