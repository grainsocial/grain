//! The requests grain's clients send, replayed against grain-serve and held
//! to the answers it gave them when they were recorded: what grain.social's
//! old pages and its views and pages (`web/`) and the
//! iOS and Android apps send, each in the shapes they send it in, handles
//! where a lexicon says DID, `@`s, empty values and limits left out
//! included. A change that answers one of them otherwise, such as the
//! lexicon check that refused `getFeed?actor=<handle>`, fails here.
//!
//! The calls and their answers are `replay.json`, in order: `from` says
//! which client sends it and where, `as` who asks (`anyone`; `app`, a view
//! of grain.social or the apps, with a service token from the viewer's
//! PDS as HUD sends one through it), `call` the method and path, `input` a
//! procedure's JSON, and `status` and `answer` what grain-serve answered.
//! Each is sent to the world [`world`] makes, after those before it.
//! `harness/replay.mjs` fails a client calling a method this does not
//! replay.
//!
//! What differs from run to run is written as a name in braces: the
//! viewer's DID and handle (`{viewer}`, `{viewer.handle}`), the server's
//! DID (`{service}`), the PDS's address (`{pds}`) and the site's (`{site}`),
//! and the time and rkeys the viewer's writes are made with (`{now}`,
//! `{tid1}` on), in calls and answers; in answers, a time or TID of the
//! last forty days, which the world's records are, as `{recent}` and
//! `{tid}`, and the CID of a record of the viewer's as `{cid}`. A call
//! takes from the answer before it with `{last.<path>}`: the string there,
//! or the value itself where the whole string is the name, `.rkey` the
//! last segment of a URI.
//!
//! To record what grain-serve answers now, after a change meant to answer
//! otherwise or with a call added (`status` and `answer` left out):
//!
//! ```sh
//! GRAIN_REPLAY=record just t --test serve replay::
//! ```

use crate::{net, site};

use base64::Engine;
use grain::session;
use grain_serve::index::chat;
use grain_serve::index::groups::{Group, Member};
use serde_json::{Map, Value, json};
use site::{Site, Writer};

/// The calls and their answers, in the binary, so that a run kept for
/// this binary is one of these.
const CALLS: &str = include_str!("replay.json");

const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";
const CAROL: &str = "did:plc:carol";
const GROUP: &str = "did:plc:group";
const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
/// Ocean Beach, a resolution 10 cell.
const VENUE: &str = "8a2830959c2ffff";
/// The keys of the world's conversations' spaces: TIDs older than
/// `RECENT`, so that they are written as they are.
const ALICE_CONVO: &str = "3jzfcijpj2z2a";
const CAROL_CONVO: &str = "3jzfcijpj2z2b";

/// How far back a time or TID is the run's, `{recent}` or `{tid}`, in
/// seconds: past any the world makes.
const RECENT: u64 = 40 * 86_400;

/// Who asks, and how they say so.
struct Askers {
    site: Site,
    me: session::Session,
    ctx: grain::env::Ctx,
    viewer: net::Account,
    /// The time the viewer's writes say they were made, `{now}`.
    now: String,
    /// The rkeys the viewer's writes mint, `{tid1}` on.
    tids: Vec<String>,
    _dir: tempfile::TempDir,
}

#[tokio::test]
async fn the_clients_requests_are_answered_as_recorded() {
    let askers = world().await;
    let mut calls: Vec<Value> = serde_json::from_str(CALLS).unwrap();
    let recording = std::env::var("GRAIN_REPLAY").is_ok_and(|v| v == "record");
    let names = askers.names();
    let mut last = Value::Null;
    let mut wrong = Vec::new();
    for call in &mut calls {
        let (status, answer) = askers.send(call, &names, &last).await;
        let seen = masked(&named(&answer, &names));
        if recording {
            let entry = call.as_object_mut().unwrap();
            entry.insert("status".into(), status.into());
            entry.insert("answer".into(), seen);
        } else if call.get("status") != Some(&json!(status)) || call.get("answer") != Some(&seen) {
            wrong.push(format!(
                "{} {} ({}):\n  was {} {}\n  now {status} {seen}",
                call["as"].as_str().unwrap(),
                call["call"].as_str().unwrap(),
                call["from"].as_str().unwrap(),
                call.get("status").unwrap_or(&Value::Null),
                call.get("answer").unwrap_or(&Value::Null),
            ));
        }
        last = answer;
    }
    if recording {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/replay.json");
        let mut out = serde_json::to_string_pretty(&calls).unwrap();
        out.push('\n');
        std::fs::write(path, out).unwrap();
        return;
    }
    assert!(
        wrong.is_empty(),
        "{} of {} calls answered otherwise than recorded \
         (GRAIN_REPLAY=record records them anew):\n{}",
        wrong.len(),
        calls.len(),
        wrong.join("\n")
    );
}

/// The site, its index holding a few accounts' records, and its viewer: an
/// account on the reference PDS holding a session for service tokens,
/// which has written a few records of its own ([`Askers::wrote`]). The
/// site is `did:web:localhost` with its port ([`site::local_site`]), the
/// one `did:web` with a port the PDS takes as a service token's audience.
/// The PDS mints the viewer's DID at random, so one is made until it
/// sorts after the accounts the world seeds, where answers ordered by DID
/// (the sitemap's) were recorded with it.
async fn world() -> Askers {
    let site = site::local_site().await;
    let viewer = loop {
        let viewer = net::account().await;
        if [ALICE, BOB, CAROL, GROUP]
            .iter()
            .all(|seeded| viewer.did.as_str() > *seeded)
        {
            break viewer;
        }
    };
    let dir = tempfile::tempdir().unwrap();
    let ctx = net::ctx(dir.path(), &[]);
    let me = session::create(&ctx, &viewer.did, &viewer.password)
        .await
        .unwrap();
    let askers = Askers {
        site,
        me,
        ctx,
        viewer,
        now: grain::keys::now_iso(),
        tids: (0..4).map(|_| grain::keys::tid()).collect(),
        _dir: dir,
    };
    askers.seed();
    askers.wrote().await;
    askers
}

/// When `secs` ago was, as atproto writes a time.
fn ago(secs: u64) -> String {
    grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
}

fn blob() -> Value {
    json!({"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000})
}

impl Askers {
    /// Puts `record` of `collection` at `did`'s `rkey`, made and indexed
    /// `secs` ago; its URI.
    fn put(&self, did: &str, collection: &str, rkey: &str, secs: u64, mut record: Value) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        record["createdAt"] = ago(secs).into();
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        let index = &self.site.index;
        index.put_at(&uri, &cid, &record, &ago(secs)).unwrap();
        uri
    }

    /// A gallery of one photo by `did`, `secs` ago, with `extra` in its
    /// record and `exif` its photo's; its URI.
    fn gallery(
        &self,
        did: &str,
        rkey: &str,
        secs: u64,
        extra: Value,
        exif: Option<(&str, &str)>,
    ) -> String {
        let mut record = json!({"title": rkey});
        record
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let gallery = self.put(did, "social.grain.gallery", rkey, secs, record);
        let photo = json!({"photo": blob(), "alt": "", "aspectRatio": {"width": 3, "height": 2}});
        let photo = self.put(did, "social.grain.photo", rkey, secs, photo);
        let item = json!({"gallery": gallery, "item": photo, "position": 0});
        self.put(did, "social.grain.gallery.item", rkey, secs, item);
        if let Some((make, model)) = exif {
            let exif = json!({"photo": photo, "make": make, "model": model});
            self.put(did, "social.grain.photo.exif", rkey, secs, exif);
        }
        gallery
    }

    /// The world the calls are made to: three accounts the index knows by
    /// handle, with profiles, galleries, comments, favorites, follows and
    /// stories, the viewer following one and followed by two, and a group
    /// two of them are in.
    fn seed(&self) {
        let index = &self.site.index;
        let me = self.viewer.did.as_str();
        index.track(me).unwrap();
        index.set_handle(me, &self.viewer.handle).unwrap();
        for (did, handle, name) in [
            (ALICE, "alice.test", "Alice"),
            (BOB, "bob.test", "Bob"),
            (CAROL, "carol.test", "Carol"),
        ] {
            index.track(did).unwrap();
            index.set_handle(did, handle).unwrap();
            let profile = json!({"displayName": name, "description": "hi", "avatar": blob()});
            self.put(did, "social.grain.actor.profile", "self", 7200, profile);
        }
        let place = json!({
            "description": "a #Fog morning",
            "location": {"value": VENUE, "name": "Ocean Beach"},
            "address": {"locality": "San Francisco", "region": "California", "country": "US"},
        });
        let fog = self.gallery(
            ALICE,
            "fog",
            3600,
            place,
            Some(("RICOH IMAGING COMPANY, LTD.", "RICOH GR III")),
        );
        self.gallery(ALICE, "beach", 3000, json!({}), None);
        self.gallery(ALICE, "pier", 2900, json!({}), None);
        self.gallery(ALICE, "cliffs", 2800, json!({}), None);
        let sony = self.gallery(BOB, "dunes", 2400, json!({}), Some(("SONY", "ILCE-7M3")));
        self.gallery(CAROL, "garden", 1800, json!({}), None);
        let first = self.put(
            BOB,
            "social.grain.comment",
            "c1",
            1500,
            json!({"subject": fog, "text": "so much #fog"}),
        );
        self.put(
            CAROL,
            "social.grain.comment",
            "c2",
            1400,
            json!({"subject": fog, "text": "yes", "replyTo": first}),
        );
        self.put(
            CAROL,
            "social.grain.comment",
            "c3",
            1300,
            json!({"subject": fog, "text": "and more"}),
        );
        self.put(
            BOB,
            "social.grain.favorite",
            "f1",
            1200,
            json!({"subject": fog}),
        );
        self.put(
            me,
            "social.grain.favorite",
            "f2",
            1100,
            json!({"subject": sony}),
        );
        // Each ten seconds apart, so that no list orders two by the
        // viewer's DID, which each run makes anew.
        for (secs, did, subject, rkey) in [
            (1060, me, ALICE, "w1"),
            (1050, ALICE, me, "w2"),
            (1040, BOB, me, "w3"),
            (1030, ALICE, BOB, "w4"),
            (1020, BOB, ALICE, "w5"),
            (1010, CAROL, ALICE, "w6"),
        ] {
            let follow = json!({"subject": subject});
            self.put(did, "social.grain.graph.follow", rkey, secs, follow);
        }
        let story = |did: &str, rkey: &str, secs: u64, extra: Value| {
            let mut record = json!({"media": blob(), "aspectRatio": {"width": 9, "height": 16}});
            record
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            self.put(did, "social.grain.story", rkey, secs, record)
        };
        story(
            ALICE,
            "s1",
            900,
            json!({"location": {"value": VENUE, "name": "Ocean Beach"}}),
        );
        story(ALICE, "s2", 800, json!({}));
        story(BOB, "s3", 700, json!({}));
        // A group the index keeps as its host's spaces said, known by its
        // handle too, as a page naming it by either finds it: Alice its
        // admin, Bob a member.
        let member = |did: &str, role: &str| Member {
            did: did.into(),
            roles: vec![role.into()],
            confirmed: true,
            spaces: true,
            ..Member::default()
        };
        index
            .keep_group(&Group {
                did: GROUP.into(),
                handle: Some("riders.groups.test".into()),
                display_name: Some("Riders".into()),
                galleries: "public".into(),
                member_count: Some(2),
                roles: json!({
                    "member": {"name": "member", "default": true, "actions": []},
                    "admin": {"name": "admin", "default": false, "actions": ["admit", "eject"]},
                }),
                members: vec![member(ALICE, "admin"), member(BOB, "member")],
                ..Group::default()
            })
            .unwrap();
        index.track(GROUP).unwrap();
        index.set_handle(GROUP, "riders.groups.test").unwrap();
        self.chats();
    }

    /// Two conversations, as grain-serve keeps them once it has read their
    /// spaces: one Alice started with the viewer, the viewer having read
    /// neither of her messages (nor answered, which marks it read up to
    /// the answer), the first linking a page by its facets; and one the
    /// viewer started with Carol, who takes no messages from it (she does
    /// not follow it) and has not answered.
    fn chats(&self) {
        let index = &self.site.index;
        let me = self.viewer.did.as_str();
        let member = |did: &str| chat::Member {
            did: did.into(),
            read: true,
            write: true,
        };
        let message = |rkey: &str, secs: u64, text: &str| chat::Message {
            rkey: rkey.into(),
            cid: atproto::Cid::of_cbor(rkey.as_bytes()).to_string(),
            text: text.into(),
            facets: None,
            embed: None,
            created_at: ago(secs),
        };
        let link = json!([{
            "index": {"byteStart": 18, "byteEnd": 38},
            "features": [{"$type": "app.bsky.richtext.facet#link", "uri": "https://grain.social"}],
        }]);
        let linked = chat::Message {
            facets: Some(link.to_string()),
            ..message("m1", 600, "the fog lifted at https://grain.social")
        };
        for (key, authority, other, messages) in [
            (
                ALICE_CONVO,
                ALICE,
                me,
                vec![
                    (ALICE, linked),
                    (ALICE, message("m3", 400, "next week again?")),
                ],
            ),
            (
                CAROL_CONVO,
                me,
                CAROL,
                vec![(me, message("m4", 300, "love the garden"))],
            ),
        ] {
            let space = format!("at:space/{authority}/social.grain.chat.convo/{key}");
            let members = [member(authority), member(other)];
            let host = net::net().pds.clone();
            index
                .keep_convo(&space, authority, &host, true, &members)
                .unwrap();
            for author in [authority, other] {
                let theirs = messages.iter().filter(|(a, _)| *a == author);
                let theirs = theirs.map(|(_, m)| m.clone()).collect();
                index
                    .keep_chat_repo(&space, author, None, chat::Messages::Whole(theirs))
                    .unwrap();
            }
        }
    }

    /// What the viewer wrote before the calls, as a client writes: at its
    /// PDS, the server told of it (`refreshRecords`). A gallery of one
    /// photo with its EXIF in one commit, its rkeys `{tid1}` to `{tid4}`,
    /// minted by the client; its profile; a story; and a favorite of
    /// Alice's gallery.
    async fn wrote(&self) {
        let me = Writer::new(&self.site, &self.viewer).await;
        let jpeg = |b64: &str| {
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .unwrap()
        };
        let picture = jpeg("/9j/4AAQSkZJRgABAQAAAQABAAD/2Q==");
        let picture = me.upload(picture, "image/jpeg").await;
        let (did, now) = (&self.viewer.did, &self.now);
        let [photo, exif, gallery, item] = [0, 1, 2, 3].map(|n| self.tids[n].as_str());
        let photo_uri = format!("at://{did}/social.grain.photo/{photo}");
        let create = |collection: &str, rkey: &str, mut value: Value| {
            value["$type"] = collection.into();
            value["createdAt"] = now.as_str().into();
            json!({
                "$type": "com.atproto.repo.applyWrites#create",
                "collection": collection,
                "rkey": rkey,
                "value": value,
            })
        };
        let dawn = json!({
            "features": [{"$type": "app.bsky.richtext.facet#tag", "tag": "dawn"}],
            "index": {"byteStart": 9, "byteEnd": 14},
        });
        let writes = [
            create(
                "social.grain.photo",
                photo,
                json!({"alt": "", "aspectRatio": {"width": 3, "height": 2}, "photo": picture}),
            ),
            create(
                "social.grain.photo.exif",
                exif,
                json!({"make": "FUJIFILM", "model": "X100V", "photo": photo_uri}),
            ),
            create(
                "social.grain.gallery",
                gallery,
                json!({
                    "title": "Harbor",
                    "description": "boats at #dawn",
                    "facets": [dawn],
                    "location": {"value": VENUE, "name": "Ocean Beach"},
                }),
            ),
            create(
                "social.grain.gallery.item",
                item,
                json!({
                    "gallery": format!("at://{did}/social.grain.gallery/{gallery}"),
                    "item": photo_uri,
                    "position": 0,
                }),
            ),
        ];
        let input = json!({"repo": did, "writes": writes});
        let applied = me.at_pds("com.atproto.repo.applyWrites", input).await;
        let results = applied["results"].as_array().unwrap();
        let uris: Vec<&str> = results.iter().map(|r| r["uri"].as_str().unwrap()).collect();
        me.refresh(&uris).await;
        let profile = json!({"displayName": "Viewer", "description": "photos", "createdAt": now});
        me.put("social.grain.actor.profile", "self", profile).await;
        let media = jpeg("/9j/4AAQSkZJRgABAQEASABIAAD/2Q==");
        let media = me.upload(media, "image/jpeg").await;
        let story =
            json!({"media": media, "aspectRatio": {"width": 9, "height": 16}, "createdAt": now});
        me.make("social.grain.story", story).await;
        let fog = format!("at://{ALICE}/social.grain.gallery/fog");
        let favorite = json!({"subject": fog, "createdAt": now});
        me.make("social.grain.favorite", favorite).await;
    }

    /// What a run's own values are written as, longest first, so that one
    /// inside another is named as the longer.
    fn names(&self) -> Vec<(String, String)> {
        let mut names = vec![
            ("{viewer}".to_string(), self.viewer.did.clone()),
            ("{viewer.handle}".to_string(), self.viewer.handle.clone()),
            ("{service}".to_string(), self.site.app.did.clone().unwrap()),
            ("{pds}".to_string(), net::net().pds.clone()),
            ("{site}".to_string(), self.site.url.clone()),
            ("{now}".to_string(), self.now.clone()),
        ];
        for (n, tid) in self.tids.iter().enumerate() {
            names.push((format!("{{tid{}}}", n + 1), tid.clone()));
        }
        names.sort_by_key(|(_, value)| std::cmp::Reverse(value.len()));
        names
    }

    /// Sends `call` as its asker, its names filled in; its answer.
    async fn send(&self, call: &Value, names: &[(String, String)], last: &Value) -> (u16, Value) {
        let what = call["call"].as_str().unwrap();
        let (method, path) = what.split_once(' ').unwrap();
        // A query's values as `URLSearchParams` and HUD write them.
        let path = match path.split_once('?') {
            Some((path, query)) => format!(
                "{}?{}",
                fill(path, names, last, false),
                fill(query, names, last, true)
            ),
            None => fill(path, names, last, false),
        };
        let asker = call["as"].as_str().unwrap();
        let mut headers: Vec<(String, String)> = Vec::new();
        match asker {
            "anyone" => {}
            "app" => {
                let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
                let aud = format!("{}#grain_appview", self.site.app.did.as_deref().unwrap());
                let token = self
                    .me
                    .service_token(&self.ctx, &aud, nsid, None)
                    .await
                    .unwrap();
                headers.push(("authorization".into(), format!("Bearer {token}")));
            }
            other => panic!("no asker {other}"),
        }
        let headers: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let served = &self.site.served;
        match method {
            "GET" => served.get_headed(&path, &headers).await,
            "POST" => {
                let input = filled(call.get("input").unwrap_or(&json!({})), names, last);
                served.post_headed(&path, &headers, &input).await
            }
            other => panic!("no method {other}"),
        }
    }
}

/// `template` with the run's values for their names, and `{last.<path>}`
/// for what the answer before it holds there.
fn filled(template: &Value, names: &[(String, String)], last: &Value) -> Value {
    match template {
        Value::String(s) => {
            if let Some(path) = s.strip_prefix("{last.").and_then(|p| p.strip_suffix('}'))
                && !path.contains('{')
            {
                return at(last, path);
            }
            Value::String(fill(s, names, last, false))
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| filled(v, names, last)).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), filled(v, names, last)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// `s` with the run's values for their names and `{last.<path>}`s, each
/// written as a query's value where `query` says.
fn fill(s: &str, names: &[(String, String)], last: &Value, query: bool) -> String {
    let written = |value: &str| match query {
        true => form_urlencoded::byte_serialize(value.as_bytes()).collect(),
        false => value.to_string(),
    };
    let mut out = s.to_string();
    for (name, value) in names {
        out = out.replace(name, &written(value));
    }
    while let Some(start) = out.find("{last.") {
        let end = start + out[start..].find('}').expect("a closed name");
        let value = at(last, &out[start + "{last.".len()..end]);
        let value = value
            .as_str()
            .unwrap_or_else(|| panic!("{out}: not a string"));
        out.replace_range(start..=end, &written(value));
    }
    out
}

/// What `value` holds at the dotted `path`; `rkey` of a string is its last
/// segment.
fn at(value: &Value, path: &str) -> Value {
    path.split('.')
        .fold(value.clone(), |v, key| match (&v, key) {
            (Value::String(s), "rkey") => Value::String(s.rsplit('/').next().unwrap().to_string()),
            _ => v
                .get(key)
                .cloned()
                .unwrap_or_else(|| panic!("nothing at {path} in {value}")),
        })
}

/// `answer` with the run's values written as their names.
fn named(answer: &Value, names: &[(String, String)]) -> Value {
    match answer {
        Value::String(s) => {
            let mut out = s.clone();
            for (name, value) in names {
                out = out.replace(value.as_str(), name);
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| named(v, names)).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), named(v, names)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// `answer` with each time and TID of the last [`RECENT`] seconds written
/// `{recent}` and `{tid}`: in a string of its own, a URI's segment, or
/// either side of a cursor's `::`. The `cid` of a record of the viewer's,
/// beside its `uri` or `did`, is `{cid}`: the viewer's records hold their
/// DID and the run's times.
fn masked(answer: &Value) -> Value {
    match answer {
        Value::String(s) => Value::String(masked_str(s)),
        Value::Array(items) => Value::Array(items.iter().map(masked).collect()),
        Value::Object(fields) => {
            let viewers = ["uri", "did"].iter().any(|k| {
                let field = fields.get(*k).and_then(Value::as_str);
                field.is_some_and(|v| v.contains("{viewer}"))
            });
            let each = fields.iter().map(|(k, v)| match (k.as_str(), viewers) {
                ("cid", true) => (k.clone(), Value::String("{cid}".into())),
                _ => (k.clone(), masked(v)),
            });
            Value::Object(each.collect::<Map<_, _>>())
        }
        other => other.clone(),
    }
}

fn masked_str(s: &str) -> String {
    if let Some((sort, uri)) = s.split_once("::") {
        return format!("{}::{}", masked_str(sort), masked_str(uri));
    }
    if recent_time(s) {
        return "{recent}".into();
    }
    s.split('/')
        .map(|part| match recent_tid(part) {
            true => "{tid}",
            false => part,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `s` is an atproto datetime of the last [`RECENT`] seconds, or
/// a little ahead: up to eight days, as when an account made now is a
/// week old (`oldEnoughAt`).
fn recent_time(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return false;
    }
    let now = grain::keys::now_micros();
    let (from, to) = (now - RECENT * 1_000_000, now + 8 * 86_400_000_000);
    // ISO times of one form order as text.
    s[..19] >= grain::keys::iso(from)[..19] && s[..19] <= grain::keys::iso(to)[..19]
}

fn recent_tid(s: &str) -> bool {
    let now = grain::keys::now_micros();
    atproto::syntax::is_tid(s)
        && grain::keys::tid_micros(s).is_some_and(|t| t.abs_diff(now) < RECENT * 1_000_000)
}
