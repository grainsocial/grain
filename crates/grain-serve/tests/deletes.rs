//! A gallery's deletion planned, and an account deleting its grain data,
//! against the reference PDS: an app with a service token, and the stream
//! saying an account was deleted. What an account deletes is purged from
//! a CDN of the test's own ([`cdn`]).

use crate::{cdn, common, net, site};

use base64::Engine;
use grain::session;
use grain_serve::App;
use grain_serve::accounts::DELETE_ACCOUNT as DELETE_ACCOUNT_LXM;
use grain_serve::index::Index;
use serde_json::{Value, json};
use site::{Site, Writer, local_site, site};
use std::sync::Arc;

/// One pixel, as a PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const NOW: &str = "2026-10-31T12:00:00.000Z";
const DELETE_ACCOUNT: &str = "/xrpc/social.grain.server.deleteAccount";
const PLAN: &str = "/xrpc/social.grain.gallery.getDeletionPlan";

/// A photo of `me`'s, its blob at its PDS; its URI.
async fn photo(me: &Writer<'_>) -> String {
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    let blob = me.upload(png, "image/png").await;
    let photo = json!({ "photo": blob, "alt": "", "aspectRatio": { "width": 1, "height": 1 }, "createdAt": NOW });
    me.make("social.grain.photo", photo).await
}

/// `me`'s item placing `photo` in `gallery`; its URI.
async fn item(me: &Writer<'_>, gallery: &str, photo: &str) -> String {
    let item = json!({ "gallery": gallery, "item": photo, "position": 0, "createdAt": NOW });
    me.make("social.grain.gallery.item", item).await
}

fn rkey(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap()
}

/// Whether the reference PDS holds the record at `uri`.
async fn at_pds(uri: &str) -> bool {
    let mut parts = uri.trim_start_matches("at://").split('/');
    let (repo, collection, rkey) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    let res = reqwest::Client::new()
        .get(format!(
            "{}/xrpc/com.atproto.repo.getRecord",
            net::net().pds
        ))
        .query(&[("repo", repo), ("collection", collection), ("rkey", rkey)])
        .send()
        .await
        .unwrap();
    res.status().is_success()
}

/// The grain collections the reference PDS lists for `did`.
async fn grain_collections(did: &str) -> Vec<String> {
    let described: Value = reqwest::Client::new()
        .get(format!(
            "{}/xrpc/com.atproto.repo.describeRepo",
            net::net().pds
        ))
        .query(&[("repo", did)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let all = described["collections"].as_array().unwrap();
    all.iter()
        .filter_map(Value::as_str)
        .filter(|c| c.starts_with("social.grain."))
        .map(str::to_string)
        .collect()
}

fn indexed(site: &Site, uri: &str) -> bool {
    let (_, collection, _) = grain_serve::index::record_uri(uri).unwrap();
    let table = grain_serve::index::records::table_of(collection).unwrap();
    let sql = format!("SELECT count(*) FROM {table} WHERE uri = ?1");
    site.index
        .read(|db| db.query_row(&sql, [uri], |r| r.get::<_, i64>(0)).unwrap())
        > 0
}

/// A gallery of `me`'s with what hangs off it, and what stays.
struct Hung {
    gallery: String,
    kept_gallery: String,
    only_here: String,
    shared: String,
    items: [String; 2],
    kept_item: String,
    exif: String,
    fav: String,
    submission: String,
    comment: String,
    theirs: String,
}

impl Hung {
    /// A gallery placing two photos, one of them in another gallery too,
    /// the other's EXIF, `me`'s favorite of it, submission of it to a
    /// group and comment on it, all written at once, and `them`'s
    /// comment.
    async fn new(me: &Writer<'_>, them: &Writer<'_>) -> Hung {
        let png = base64::engine::general_purpose::STANDARD
            .decode(PNG)
            .unwrap();
        let blob = me.upload(png, "image/png").await;
        let made = |collection: &str| me.uri(collection, &grain::keys::tid());
        let placing = "social.grain.gallery.item";
        let hung = Hung {
            gallery: made("social.grain.gallery"),
            kept_gallery: made("social.grain.gallery"),
            only_here: made("social.grain.photo"),
            shared: made("social.grain.photo"),
            items: [made(placing), made(placing)],
            kept_item: made(placing),
            exif: made("social.grain.photo.exif"),
            fav: made("social.grain.favorite"),
            submission: made("social.grain.group.submission"),
            comment: made("social.grain.comment"),
            theirs: String::new(),
        };
        let photo = json!({ "photo": blob, "alt": "", "aspectRatio": { "width": 1, "height": 1 }, "createdAt": NOW });
        let item = |gallery: &str, photo: &str| json!({ "gallery": gallery, "item": photo, "position": 0, "createdAt": NOW });
        let (gallery, only_here) = (&hung.gallery, &hung.only_here);
        let writes = [
            (gallery, json!({ "title": "fog", "createdAt": NOW })),
            (
                &hung.kept_gallery,
                json!({ "title": "kept", "createdAt": NOW }),
            ),
            (only_here, photo.clone()),
            (&hung.shared, photo),
            (&hung.items[0], item(gallery, only_here)),
            (&hung.items[1], item(gallery, &hung.shared)),
            (&hung.kept_item, item(&hung.kept_gallery, &hung.shared)),
            (
                &hung.exif,
                json!({ "photo": only_here, "createdAt": NOW, "iSO": 100000000 }),
            ),
            (&hung.fav, json!({ "subject": gallery, "createdAt": NOW })),
            (
                &hung.submission,
                json!({ "group": "did:plc:agroup", "gallery": gallery, "createdAt": NOW }),
            ),
            (
                &hung.comment,
                json!({ "text": "mine", "subject": gallery, "createdAt": NOW }),
            ),
        ];
        let writes: Vec<(&str, String, Value)> = writes
            .into_iter()
            .map(|(uri, record)| {
                let (_, collection, rkey) = grain_serve::index::record_uri(uri).unwrap();
                (collection, rkey.to_string(), record)
            })
            .collect();
        let theirs = json!({ "text": "theirs", "subject": gallery, "createdAt": NOW });
        let (_, theirs) = tokio::join!(
            me.make_all(&writes),
            them.make("social.grain.comment", theirs)
        );
        Hung { theirs, ..hung }
    }

    /// What goes, children first: the EXIF, the items, the photo, the
    /// favorite, the submission, the comment, the gallery.
    fn going(&self) -> Vec<&String> {
        let mut items: Vec<&String> = self.items.iter().collect();
        items.sort();
        let mut out = vec![&self.exif];
        out.extend(items);
        out.extend([
            &self.only_here,
            &self.fav,
            &self.submission,
            &self.comment,
            &self.gallery,
        ]);
        out
    }

    /// Whether what goes is gone and what stays is kept, at the PDS and in
    /// `site`'s index, the PDS asked of each at once.
    async fn check_gone(&self, site: &Site) {
        let going = self.going();
        let kept = [
            &self.kept_gallery,
            &self.shared,
            &self.kept_item,
            &self.theirs,
        ];
        let read = going.iter().chain(&kept).map(|uri| at_pds(uri));
        let held = futures::future::join_all(read).await;
        let (gone, stays) = held.split_at(going.len());
        for (uri, &held) in going.iter().zip(gone) {
            assert!(!held, "{uri} at the PDS");
            assert!(!indexed(site, uri), "{uri} in the index");
        }
        for (uri, &held) in kept.iter().zip(stays) {
            assert!(held, "{uri} kept");
            assert!(indexed(site, uri), "{uri} kept in the index");
        }
    }
}

#[tokio::test]
async fn an_app_commits_a_galleries_deletion_plan_at_its_pds() {
    // Its DID one a PDS signs service tokens for.
    let site = local_site().await;
    let (account, other) = tokio::join!(net::account(), net::account());
    let (me, them) = tokio::join!(Writer::new(&site, &account), Writer::new(&site, &other));
    let hung = Hung::new(&me, &them).await;
    let ctx = &site.app.ctx;
    let aud = site.app.did.as_deref().unwrap();
    let (mine, theirs) = (me.me.clone(), them.me.clone());
    let token = |who: &session::Session, lxm: &'static str| {
        let who = who.clone();
        async move {
            let token = who.service_token(ctx, aud, lxm, None).await;
            format!("Bearer {}", token.unwrap())
        }
    };
    let plan_of = |gallery: &str| format!("{PLAN}?gallery={gallery}");

    // Its own gallery's, children first, as one applyWrites takes them.
    let bearer = token(&mine, "social.grain.gallery.getDeletionPlan").await;
    let (status, plan) = site.served.get_with(&plan_of(&hung.gallery), &bearer).await;
    assert_eq!(status, 200, "{plan}");
    let planned: Vec<String> = plan["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            let (c, k) = (w["collection"].as_str(), w["rkey"].as_str());
            format!("at://{}/{}/{}", account.did, c.unwrap(), k.unwrap())
        })
        .collect();
    let going: Vec<String> = hung.going().into_iter().cloned().collect();
    assert_eq!(planned, going);

    // Another's gallery, or none, is not found; no one is asked to sign in.
    let others = token(&theirs, "social.grain.gallery.getDeletionPlan").await;
    let (status, said) = site.served.get_with(&plan_of(&hung.gallery), &others).await;
    assert_eq!((status, said["error"].as_str()), (400, Some("NotFound")));
    let (status, said) = site.served.get(&plan_of(&hung.gallery)).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (401, Some("AuthenticationRequired"))
    );

    // Committed at its PDS, all at once, then read back: gone from the index too.
    let writes: Vec<Value> = plan["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            json!({ "$type": "com.atproto.repo.applyWrites#delete",
                    "collection": w["collection"], "rkey": w["rkey"] })
        })
        .collect();
    let pds = grain::telemetry::xrpc(ctx.http.clone(), mine.service());
    let input = json!({ "repo": account.did, "writes": writes });
    let _: Value = pds
        .procedure(
            "com.atproto.repo.applyWrites",
            Some(&input),
            Some(&mine.auth()),
        )
        .await
        .unwrap();
    let refresh = token(&mine, grain_serve::sync::LXM).await;
    let token = refresh.strip_prefix("Bearer ").unwrap();
    let path = format!("/xrpc/{}", grain_serve::sync::LXM);
    let (status, said) = site
        .served
        .post_as(&path, token, &json!({ "uris": going }))
        .await;
    assert_eq!(status, 200, "{said}");
    hung.check_gone(&site).await;
    let (status, said) = site.served.get_with(&plan_of(&hung.gallery), &bearer).await;
    assert_eq!((status, said["error"].as_str()), (400, Some("NotFound")));

    // A plan as many writes as one commit takes, and no more.
    let kept = &hung.kept_gallery;
    let place = |n: usize| {
        let uri = format!("at://{}/social.grain.gallery.item/f{n}", account.did);
        site.index.writing(|db| {
            db.execute(
                "INSERT INTO gallery_item VALUES (?1, 'c', ?2, ?3, ?4, 'at://did:plc:x/p/1', 0, ?3)",
                rusqlite::params![uri, account.did, NOW, kept],
            )
            .unwrap()
        });
    };
    // The gallery, its one item and the photo it alone places now, and 197 more.
    (0..197).for_each(place);
    let (status, plan) = site.served.get_with(&plan_of(kept), &bearer).await;
    assert_eq!(
        (status, plan["writes"].as_array().map(Vec::len)),
        (200, Some(200))
    );
    place(197);
    let (status, said) = site.served.get_with(&plan_of(kept), &bearer).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("TooManyWrites"))
    );
}

#[tokio::test]
async fn an_account_forgotten_is_purged_from_the_cdn() {
    let site = local_site().await;
    let stand = cdn::stand().await;
    stand.keep(&site.index, 0);
    let account = net::account().await;
    let me = Writer::new(&site, &account).await;
    let did = account.did.clone();
    let profile = json!({ "displayName": "me", "createdAt": NOW });
    let profile = me.put("social.grain.actor.profile", "self", profile).await;
    let gallery = json!({ "title": "fog", "createdAt": NOW });
    let gallery = me.make("social.grain.gallery", gallery).await;
    let photo = photo(&me).await;
    let image = site.index.shown_images(&photo).unwrap().pop().unwrap();
    let items = [
        item(&me, &gallery, &photo).await,
        item(&me, &gallery, &photo).await,
    ];
    let follow = json!({ "subject": "did:plc:someone", "createdAt": NOW });
    let follow = me.make("social.grain.graph.follow", follow).await;
    // What grain keeps for it.
    let mute = json!({ "actor": "did:plc:someone" });
    let (status, _) = me.post("social.grain.graph.muteActor", mute).await;
    assert_eq!(status, 200);
    // Not another account's.
    let (status, said) = me
        .post(DELETE_ACCOUNT_LXM, json!({ "did": "did:plc:someone" }))
        .await;
    assert_eq!((status, said["error"].as_str()), (403, Some("Forbidden")));

    // Deleted at its PDS, as an app deletes them, then forgotten.
    let mut going = vec![profile, gallery.clone(), photo, follow];
    going.extend(items);
    let deletes: Vec<Value> = going
        .iter()
        .map(|uri| {
            let (_, collection, rkey) = grain_serve::index::record_uri(uri).unwrap();
            json!({ "$type": "com.atproto.repo.applyWrites#delete",
                    "collection": collection, "rkey": rkey })
        })
        .collect();
    let input = json!({ "repo": did, "writes": deletes });
    me.at_pds("com.atproto.repo.applyWrites", input).await;
    assert_eq!(grain_collections(&did).await, Vec::<String>::new());
    let (status, step) = me.post(DELETE_ACCOUNT_LXM, json!({ "did": did })).await;
    assert_eq!((status, step), (200, json!({ "deleted": 0, "done": true })));
    assert!(!site.index.tracks(&did));
    let mutes: i64 = site.index.read(|db| {
        db.query_row("SELECT count(*) FROM mute WHERE did = ?1", [&did], |r| {
            r.get(0)
        })
        .unwrap()
    });
    assert_eq!(mutes, 0);
    assert!(!indexed(&site, &gallery));
    // Its photo is purged from the CDN, at every preset.
    let purged = stand.urls(&did, &image.cid);
    stand.until(|s| s.purged() == purged).await;
}

#[tokio::test]
async fn an_app_asks_to_be_forgotten_once_its_records_are_gone() {
    // The apps' grain-serve, named by a DID a PDS signs a token for.
    let aud = "did:web:grain.test";
    let index = Arc::new(Index::memory().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let served = common::served_app(App {
        index: Some(index.clone()),
        did: Some(aud.into()),
        ..App::bare(net::ctx(dir.path(), &[]))
    })
    .await;
    let account = net::account().await;
    let ctx = net::ctx(dir.path(), &[]);
    let me = session::create(&ctx, &account.did, &account.password)
        .await
        .unwrap();
    let pds = grain::telemetry::xrpc(ctx.http.clone(), &net::net().pds);
    let made: Value = pds
        .procedure(
            "com.atproto.repo.createRecord",
            Some(&json!({
                "repo": me.did,
                "collection": "social.grain.graph.follow",
                "record": { "subject": "did:plc:someone", "createdAt": NOW },
            })),
            Some(&me.auth()),
        )
        .await
        .unwrap();
    index.track(&me.did).unwrap();
    index
        .writing(|db| {
            db.execute(
                "INSERT INTO preference VALUES (?1, 'theme', '\"dark\"', '')",
                [&me.did],
            )
        })
        .unwrap();
    let token = me
        .service_token(&ctx, aud, "social.grain.server.deleteAccount", None)
        .await
        .unwrap();
    let body = json!({ "did": me.did });
    let (status, said) = served.post_as(DELETE_ACCOUNT, &token, &body).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("RecordsRemain"))
    );
    assert!(index.tracks(&me.did));

    let _: Value = pds
        .procedure(
            "com.atproto.repo.deleteRecord",
            Some(&json!({
                "repo": me.did,
                "collection": "social.grain.graph.follow",
                "rkey": rkey(made["uri"].as_str().unwrap()),
            })),
            Some(&me.auth()),
        )
        .await
        .unwrap();
    let (status, said) = served.post_as(DELETE_ACCOUNT, &token, &body).await;
    assert_eq!((status, said), (200, json!({ "deleted": 0, "done": true })));
    assert!(!index.tracks(&me.did));
    let prefs: i64 = index.read(|db| {
        db.query_row(
            "SELECT count(*) FROM preference WHERE did = ?1",
            [&me.did],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(prefs, 0);
}

#[tokio::test]
async fn an_account_deleted_where_it_was_stays_if_its_host_has_it() {
    let site = site().await;
    let account = net::account().await;
    let ctx = &site.app.ctx;
    let nowhere = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    use grain_serve::accounts::Asked;
    assert_eq!(
        grain_serve::accounts::gone(ctx, &account.did).await,
        Asked::Active
    );
    assert_eq!(grain_serve::accounts::gone(ctx, nowhere).await, Asked::Gone);

    // As the stream tells them: the one its host still has stays.
    let gallery = json!({ "$type": "social.grain.gallery", "title": "fog", "createdAt": NOW });
    for did in [account.did.as_str(), nowhere] {
        site.index.track(did).unwrap();
        let uri = format!("at://{did}/social.grain.gallery/3l3qo2vuowo2a");
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        site.index.put(&uri, &cid, &gallery).unwrap();
    }
    let (to, told) = tokio::sync::mpsc::unbounded_channel();
    let watching = tokio::spawn(grain_serve::accounts::deletions(
        site.index.clone(),
        ctx.clone(),
        told,
        Default::default(),
    ));
    to.send(account.did.clone()).unwrap();
    to.send(nowhere.to_string()).unwrap();
    drop(to);
    watching.await.unwrap();
    let held = |did: &str| {
        indexed(
            &site,
            &format!("at://{did}/social.grain.gallery/3l3qo2vuowo2a"),
        )
    };
    assert!(held(&account.did));
    assert_eq!(site.index.host_status(&account.did).unwrap(), None);
    assert!(!held(nowhere));
    assert_eq!(
        site.index.host_status(nowhere).unwrap().as_deref(),
        Some("deleted")
    );
}

#[tokio::test]
async fn a_server_with_no_index_writes_nothing() {
    let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
    let served = common::served_app(App::bare(ctx)).await;
    for (method, body) in [
        (DELETE_ACCOUNT, json!({ "did": "did:plc:someone" })),
        (
            "/xrpc/social.grain.graph.muteActor",
            json!({ "actor": "did:plc:someone" }),
        ),
        (
            "/xrpc/social.grain.story.markViewed",
            json!({ "stories": ["at://did:plc:someone/social.grain.story/3l3qo2vuowo2a"] }),
        ),
        (
            "/xrpc/social.grain.feed.sendInteractions",
            json!({ "feed": "at://did:web:grain.test/social.grain.feed.generator/foryou", "interactions": [] }),
        ),
    ] {
        let (status, said) = served.post(method, &body).await;
        assert_eq!(
            (status, said["error"].as_str()),
            (501, Some("MethodNotImplemented")),
            "{method}"
        );
    }
}

#[tokio::test]
async fn an_app_deletes_its_grain_data_as_planned_then_is_forgotten() {
    const PLAN: &str = "/xrpc/social.grain.server.getAccountDeletionPlan";
    let aud = "did:web:grain.test";
    let index = Arc::new(Index::memory().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let served = common::served_app(App {
        index: Some(index.clone()),
        did: Some(aud.into()),
        ..App::bare(net::ctx(dir.path(), &[]))
    })
    .await;
    let account = net::account().await;
    let ctx = net::ctx(dir.path(), &[]);
    let me = session::create(&ctx, &account.did, &account.password)
        .await
        .unwrap();
    let pds = grain::telemetry::xrpc(ctx.http.clone(), &net::net().pds);
    // Written straight to the PDS, none of it ever indexed; the URIs made.
    let apply = async |writes: Vec<Value>| -> Vec<String> {
        let body = json!({ "repo": me.did, "writes": writes });
        let applied: Value = pds
            .procedure(
                "com.atproto.repo.applyWrites",
                Some(&body),
                Some(&me.auth()),
            )
            .await
            .unwrap();
        let results = applied["results"].as_array().cloned().unwrap_or_default();
        results
            .iter()
            .filter_map(|r| r["uri"].as_str().map(str::to_string))
            .collect()
    };
    let create = |collection: &str, record: Value| {
        json!({
            "$type": "com.atproto.repo.applyWrites#create",
            "collection": collection,
            "value": record,
        })
    };
    let gallery = json!({ "title": "Going", "createdAt": NOW });
    let galleries = apply(vec![
        create("social.grain.gallery", gallery.clone()),
        create("social.grain.gallery", gallery),
    ])
    .await;
    let photo = format!("at://{}/social.grain.photo/3l3qo2vuowo2a", me.did);
    let mut made = galleries.clone();
    let items = (0..3)
        .map(|i| {
            let item =
                json!({ "gallery": galleries[0], "item": photo, "position": i, "createdAt": NOW });
            create("social.grain.gallery.item", item)
        })
        .collect();
    made.extend(apply(items).await);
    for batch in [100, 100, 1] {
        let favorite = json!({ "subject": galleries[1], "createdAt": NOW });
        let favorites = vec![create("social.grain.favorite", favorite); batch];
        made.extend(apply(favorites).await);
    }
    let follow = |who: &str| {
        create(
            "social.grain.graph.follow",
            json!({ "subject": who, "createdAt": NOW }),
        )
    };
    let submission =
        json!({ "group": "did:plc:agroup", "gallery": galleries[0], "createdAt": NOW });
    let mut profile = create(
        "social.grain.actor.profile",
        json!({ "displayName": "Going" }),
    );
    profile["rkey"] = json!("self");
    made.extend(
        apply(vec![
            follow("did:plc:someone"),
            follow("did:plc:someoneelse"),
            create("social.grain.group.submission", submission),
            profile,
        ])
        .await,
    );
    assert_eq!(made.len(), 2 + 3 + 201 + 4);
    index.track(&me.did).unwrap();

    let (status, said) = served.get(PLAN).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (401, Some("AuthenticationRequired"))
    );
    let wrong = me
        .service_token(&ctx, aud, "social.grain.server.deleteAccount", None)
        .await
        .unwrap();
    let (status, said) = served.get_with(PLAN, &format!("Bearer {wrong}")).await;
    assert_eq!(
        (status, said["error"].as_str()),
        (401, Some("InvalidToken"))
    );

    let token = me
        .service_token(
            &ctx,
            aud,
            "social.grain.server.getAccountDeletionPlan",
            None,
        )
        .await
        .unwrap();
    let bearer = format!("Bearer {token}");
    // Each plan's collections, run by run, as (collection, how many).
    let mut runs: Vec<Vec<(String, usize)>> = Vec::new();
    let mut planned: Vec<String> = Vec::new();
    loop {
        let (status, plan) = served.get_with(PLAN, &bearer).await;
        assert_eq!(status, 200, "{plan}");
        let writes = plan["writes"].as_array().unwrap().clone();
        assert!(writes.len() <= 200);
        if writes.is_empty() {
            break;
        }
        let mut run: Vec<(String, usize)> = Vec::new();
        for w in &writes {
            let collection = w["collection"].as_str().unwrap();
            planned.push(format!(
                "at://{}/{collection}/{}",
                me.did,
                w["rkey"].as_str().unwrap()
            ));
            match run.last_mut() {
                Some((c, n)) if c == collection => *n += 1,
                _ => run.push((collection.to_string(), 1)),
            }
        }
        runs.push(run);
        let deletes = writes
            .iter()
            .map(|w| {
                json!({
                    "$type": "com.atproto.repo.applyWrites#delete",
                    "collection": w["collection"],
                    "rkey": w["rkey"],
                })
            })
            .collect();
        apply(deletes).await;
        assert!(runs.len() <= 2, "{runs:?}");
    }
    let run = |pairs: &[(&str, usize)]| -> Vec<(String, usize)> {
        pairs.iter().map(|(c, n)| (c.to_string(), *n)).collect()
    };
    assert_eq!(
        runs,
        [
            run(&[
                ("social.grain.gallery.item", 3),
                ("social.grain.gallery", 2),
                ("social.grain.favorite", 195),
            ]),
            run(&[
                ("social.grain.favorite", 6),
                ("social.grain.graph.follow", 2),
                ("social.grain.group.submission", 1),
                ("social.grain.actor.profile", 1),
            ]),
        ]
    );
    planned.sort();
    made.sort();
    assert_eq!(planned, made);
    assert!(grain_collections(&me.did).await.is_empty());

    let forget = me
        .service_token(&ctx, aud, "social.grain.server.deleteAccount", None)
        .await
        .unwrap();
    let body = json!({ "did": me.did });
    let (status, said) = served.post_as(DELETE_ACCOUNT, &forget, &body).await;
    assert_eq!((status, said), (200, json!({ "deleted": 0, "done": true })));
    assert!(!index.tracks(&me.did));
}
