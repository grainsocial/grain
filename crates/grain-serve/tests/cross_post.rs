//! The Bluesky cross-post, against the reference PDS: an account writing
//! as the apps and the web do ([`site::Writer`]) asks
//! `social.grain.gallery.getCrossPost` for the post sharing a gallery or a
//! story, writes it as an `app.bsky.feed.post` at its PDS and tells the
//! server, and the gallery it links to says so straight after.

use crate::{common, net, site};

use base64::Engine;
use serde_json::{Value, json};
use site::{Site, Writer, local_site};

/// One pixel, as a PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

const POST: &str = "app.bsky.feed.post";
const NOW: &str = "2026-10-31T12:00:00.000Z";

/// A gallery of `b`'s titled `title` of `photos` photos of `blob`, with
/// `extra`, written at once.
async fn gallery(b: &Writer<'_>, title: &str, photos: usize, blob: &Value, extra: Value) -> String {
    let mut record = json!({ "title": title, "createdAt": NOW });
    record
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let rkey = grain::keys::tid();
    let gallery = b.uri("social.grain.gallery", &rkey);
    let mut writes = vec![("social.grain.gallery", rkey, record)];
    for position in 0..photos {
        let photo = json!({
            "photo": blob, "alt": format!("hill {position}"),
            "aspectRatio": { "width": 4, "height": 3 }, "createdAt": NOW,
        });
        let rkey = grain::keys::tid();
        let uri = b.uri("social.grain.photo", &rkey);
        writes.push(("social.grain.photo", rkey, photo));
        let item =
            json!({ "gallery": gallery, "item": uri, "position": position, "createdAt": NOW });
        writes.push(("social.grain.gallery.item", grain::keys::tid(), item));
    }
    b.make_all(&writes).await;
    gallery
}

/// `getCrossPost`'s answer for `subject`.
async fn cross_post(site: &Site, subject: &str) -> (u16, Value) {
    let path = format!("/xrpc/social.grain.gallery.getCrossPost?subject={subject}");
    site.served.get(&path).await
}

/// The blob of one pixel, uploaded by `b`.
async fn pixel(b: &Writer<'_>) -> Value {
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    b.upload(png, "image/png").await
}

fn rkey(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap()
}

/// The text of `post` each of its facets spans, and what it says.
fn faceted(post: &Value) -> Vec<(String, Value)> {
    let text = post["text"].as_str().unwrap().as_bytes();
    let facets = post["facets"].as_array().unwrap();
    facets
        .iter()
        .map(|f| {
            let start = f["index"]["byteStart"].as_u64().unwrap() as usize;
            let end = f["index"]["byteEnd"].as_u64().unwrap() as usize;
            let span = String::from_utf8(text[start..end].to_vec()).unwrap();
            (span, f["features"][0].clone())
        })
        .collect()
}

#[tokio::test]
async fn a_gallery_is_shared_with_its_photos_and_linked_from_it() {
    let site = local_site().await;
    let account = net::account().await;
    let b = Writer::new(&site, &account).await;
    // Its handle, as backfill or the stream keeps it.
    site.index.track(&account.did).unwrap();
    site.index
        .set_handle(&account.did, &account.handle)
        .unwrap();
    let blob = pixel(&b).await;
    let labels = json!({
        "$type": "com.atproto.label.defs#selfLabels",
        "values": [{ "val": "nudity" }],
    });
    let description = json!({
        "description": "left out",
        "labels": labels,
        "location": { "value": "8a2a1072b59ffff", "name": "Fushimi Inari Taisha" },
        "address": { "locality": "Kyoto", "country": "JP" },
        "langs": ["ja", "en"],
    });
    // A mention of an account the index knows is linked; one it does not, not.
    let title = format!("fog #mist @{} @nobody.invalid", account.handle);
    let gallery = gallery(&b, &title, 2, &blob, description).await;

    let (status, said) = cross_post(&site, &gallery).await;
    assert_eq!(status, 200, "{said}");
    let post = &said["post"];
    // The title, the place, then the tag and the link; the description left out.
    let text = post["text"].as_str().unwrap();
    let (head, link) = text.split_once("\n\n#GrainSocial ").unwrap();
    let place = "📍 Fushimi Inari Taisha, Kyoto, JP";
    assert_eq!(head, format!("{title}\n\n{place}"));
    assert!(
        link.starts_with(&format!("{}/profile/", site.url)),
        "{link}"
    );
    assert!(
        link.ends_with(&format!("/gallery/{}", rkey(&gallery))),
        "{link}"
    );
    assert_eq!(
        faceted(post),
        [
            (
                "#mist".to_string(),
                json!({ "$type": "app.bsky.richtext.facet#tag", "tag": "mist" })
            ),
            (
                format!("@{}", account.handle),
                json!({ "$type": "app.bsky.richtext.facet#mention", "did": account.did })
            ),
            (
                "#GrainSocial".to_string(),
                json!({ "$type": "app.bsky.richtext.facet#tag", "tag": "GrainSocial" })
            ),
            (
                link.to_string(),
                json!({ "$type": "app.bsky.richtext.facet#link", "uri": link })
            ),
        ]
    );
    // Its photos, in order, by the blobs they hold; its labels its own.
    assert_eq!(post["embed"]["$type"], "app.bsky.embed.images");
    let images = post["embed"]["images"].as_array().unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0]["image"], blob);
    assert_eq!(images[0]["alt"], "hill 0");
    assert_eq!(images[1]["alt"], "hill 1");
    assert_eq!(images[0]["aspectRatio"], json!({ "width": 4, "height": 3 }));
    assert_eq!(post["labels"], labels);
    assert_eq!(post["tags"], json!(["grainsocial"]));
    // In the gallery's languages, as it names them.
    assert_eq!(post["langs"], json!(["ja", "en"]));

    // Written as it is, it fits Bluesky's lexicon, and the PDS takes it.
    let uri = b.make(POST, post.clone()).await;
    assert!(uri.starts_with(&format!("at://{}/{POST}/", account.did)));
    let at_pds = reqwest::Client::new()
        .get(format!(
            "{}/xrpc/com.atproto.repo.getRecord",
            net::net().pds
        ))
        .query(&[
            ("repo", account.did.as_str()),
            ("collection", POST),
            ("rkey", rkey(&uri)),
        ])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(at_pds["value"]["text"], text);
    assert_eq!(at_pds["value"]["embed"]["images"][0]["image"], blob);

    // The gallery links to it straight after, as the index holds it.
    let read = format!("/xrpc/social.grain.gallery.getGallery?gallery={gallery}");
    let (status, view) = site.served.get(&read).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["gallery"]["record"]["langs"], json!(["ja", "en"]));
    assert_eq!(
        view["gallery"]["crossPost"]["url"],
        format!(
            "https://bsky.app/profile/{}/post/{}",
            account.did,
            rkey(&uri)
        )
    );

    // Put again at its key, as a publish resumed puts it, it is replaced.
    let mut again = at_pds["value"].clone();
    again["createdAt"] = "2026-10-31T12:00:02.000Z".into();
    assert_eq!(b.put(POST, rkey(&uri), again).await, uri);
}

#[tokio::test]
async fn more_than_four_photos_are_a_bluesky_gallery_and_a_story_is_its_photo() {
    let site = local_site().await;
    let account = net::account().await;
    let b = Writer::new(&site, &account).await;
    let blob = pixel(&b).await;
    let gallery = gallery(&b, "hills", 11, &blob, json!({})).await;

    // The first ten of its eleven, as many as Bluesky has clients post.
    let (status, said) = cross_post(&site, &gallery).await;
    assert_eq!(status, 200, "{said}");
    let post = &said["post"];
    // A gallery naming no language says none for its post.
    assert!(post.get("langs").is_none(), "{post}");
    assert_eq!(post["embed"]["$type"], "app.bsky.embed.gallery");
    let items = post["embed"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 10);
    assert_eq!(
        items[9],
        json!({
            "$type": "app.bsky.embed.gallery#image",
            "image": blob,
            "alt": "hill 9",
            "aspectRatio": { "width": 4, "height": 3 },
        })
    );
    // Written as it is, Bluesky's lexicon and the PDS take it.
    b.make(POST, post.clone()).await;

    // A story is the tag, the link and its photo.
    let story =
        json!({ "media": blob, "aspectRatio": { "width": 1, "height": 1 }, "createdAt": NOW });
    let story = b.make("social.grain.story", story).await;
    let (status, said) = cross_post(&site, &story).await;
    assert_eq!(status, 200, "{said}");
    let text = said["post"]["text"].as_str().unwrap();
    let link = text.strip_prefix("#GrainSocial ").unwrap();
    assert!(
        link.ends_with(&format!("/story/{}", rkey(&story))),
        "{link}"
    );
    assert_eq!(said["post"]["embed"]["images"][0]["image"], blob);
    b.make(POST, said["post"].clone()).await;

    // Nothing to share where there is no gallery or story, or no record
    // at all, or no account the index knows.
    let did = &account.did;
    for subject in [
        format!("at://{did}/social.grain.gallery/3zzzzzzzzzzzz"),
        format!("at://{did}/social.grain.photo/3zzzzzzzzzzzz"),
        format!("at://{did}"),
        format!("at://{did}/social.grain.gallery"),
        "at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/social.grain.gallery/3zzzzzzzzzzzz".to_string(),
    ] {
        let (status, said) = cross_post(&site, &subject).await;
        assert_eq!((status, said["error"].as_str()), (400, Some("NotFound")));
    }
    // A server with no public URL to link to does not serve it.
    let path = format!("/xrpc/social.grain.gallery.getCrossPost?subject={gallery}");
    let (status, said) = common::served().await.get(&path).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (501, Some("MethodNotImplemented"))
    );
}
