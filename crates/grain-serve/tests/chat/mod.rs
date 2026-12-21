//! One-to-one conversations through grain-serve, against the reference
//! PDS, as docs/chat.md has them: grain-serve as `did:web:localhost:<port>`,
//! its DID document naming its `#atproto` key, which the PDS resolves over
//! http; two accounts on the PDS, one starting a conversation at its own
//! PDS as the clients do (`createSpace`, `putMembers` naming the other and
//! grain-serve, `createRecord` of a message, `refreshRecords`), and
//! grain-serve reading it with delegation tokens it signs itself, told of
//! each write at its notify endpoint. Every answer goes through `common`,
//! so `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::clip::{Copies, copies};
use grain_serve::groups::Groups;
use grain_serve::index::Index;
use grain_serve::video::MOST_BYTES;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const LIST: &str = "/xrpc/social.grain.chat.listConvos";
const MESSAGES: &str = "/xrpc/social.grain.chat.getMessages";
const AVAILABILITY: &str = "/xrpc/social.grain.chat.getConvoAvailability";
const UNREAD: &str = "/xrpc/social.grain.chat.getUnreadCount";
const UPDATE_READ: &str = "/xrpc/social.grain.chat.updateRead";
const LOG: &str = "/xrpc/social.grain.getLog";
const SET_PREFERENCE: &str = "/xrpc/social.grain.actor.setPreference";
const GET_PREFERENCES: &str = "/xrpc/social.grain.actor.getPreferences";
const REFRESH: &str = "/xrpc/social.grain.sync.refreshRecords";
const MESSAGE: &str = "social.grain.chat.message";

/// Until `holds` does, asking every quarter second, for at most fifteen.
pub(crate) async fn eventually(what: &str, holds: impl AsyncFn() -> bool) {
    for _ in 0..60 {
        if holds().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{what}: not within 15 s");
}

/// grain-serve as a `did:web` the PDS resolves, with its `#atproto` key,
/// told of changes at the address it serves on.
pub(crate) struct World {
    pub(crate) app: Arc<App>,
    pub(crate) index: Arc<Index>,
    pub(crate) served: common::Served,
    ctx: Ctx,
    pub(crate) did: String,
    http: reqwest::Client,
    /// Grain's moderation account, which [`World::start`] names a writer
    /// in each conversation, and an admin, in a [`moderated`] world.
    pub(crate) moderation: Option<Person>,
    pub(crate) admin: Option<Person>,
    _dir: tempfile::TempDir,
}

pub(crate) struct Person {
    pub(crate) did: String,
    pub(crate) me: Session,
}

/// An account on the PDS, signed in.
async fn signed_in(ctx: &Ctx) -> Person {
    let account = net::account().await;
    let me = session::create(ctx, &account.did, &account.password)
        .await
        .unwrap();
    Person {
        did: account.did,
        me,
    }
}

pub(crate) async fn world() -> World {
    made(false, None, MOST_BYTES).await
}

/// [`world`], with Grain's moderation account and an admin.
pub(crate) async fn moderated() -> World {
    made(true, None, MOST_BYTES).await
}

/// [`world`], stories' clips given to `library`, a stand-in Bunny
/// Stream's, by a keeper started on it, and played from its CDN.
pub(crate) async fn with_videos(library: grain_serve::video::Library) -> World {
    with_videos_reading(library, grain_serve::video::MOST_BYTES).await
}

/// [`with_videos`], copying no more than `most_bytes` of a clip, for its
/// keeper or anyone.
pub(crate) async fn with_videos_reading(
    library: grain_serve::video::Library,
    most_bytes: u64,
) -> World {
    let w = made(false, Some(library), most_bytes).await;
    let keeper = grain_serve::video::Keeper {
        app: w.app.clone(),
        timing: crate::bunny::FAST,
    };
    assert!(keeper.start());
    w
}

async fn made(moderated: bool, videos: Option<grain_serve::video::Library>, most: u64) -> World {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    // By name: the PDS asks no IP host to confirm a registration.
    let base = format!("http://localhost:{port}");
    let did = format!("did:web:localhost%3A{port}");
    let ctx = net::ctx(dir.path(), &[("GRAIN_DID_WEB_SCHEME", "http")]);
    let index = Arc::new(Index::memory().unwrap());
    let secret = grain::crypto::P256Key::generate().to_bytes();
    let client = grain::crypto::P256Key::generate();
    let groups = Arc::new(Groups::new(&ctx, &base, client, &secret));
    let key = grain::crypto::P256Key::generate().to_bytes();
    let (moderation, admin) = match moderated {
        true => (Some(signed_in(&ctx).await), Some(signed_in(&ctx).await)),
        false => (None, None),
    };
    // Private accounts' pictures, drawn by this server itself.
    let mut cdn = grain_serve::cdn::Cdn::default().with_spaces(&base, &secret);
    if let Some(library) = &videos {
        cdn = cdn.with_videos(&library.cdn, &library.token_key);
    }
    let videos = videos.map(Arc::new);
    // The copies of stories' clips, one for the server and its keeper.
    let clips = dir.path().join("clips");
    let clips = Arc::new(Copies::new(clips, copies::CAP, most, copies::KEEP));
    let app = || App {
        index: Some(index.clone()),
        did: Some(did.clone()),
        groups: Some(groups.clone()),
        admission: grain_serve::admission::Admission {
            key: Some(grain::crypto::P256Key::from_bytes(&key).unwrap()),
            ..Default::default()
        },
        moderation: moderation.as_ref().map(|m| m.did.clone()),
        cdn: cdn.clone(),
        admins: admin.iter().map(|a| a.did.clone()).collect(),
        videos: videos.clone(),
        clips: clips.clone(),
        ..App::bare(ctx.clone())
    };
    let served = common::served_on(listener, app());
    let app = Arc::new(app());
    copies::start(app.clone());
    World {
        app,
        index,
        served,
        ctx,
        did,
        http: reqwest::Client::new(),
        moderation,
        admin,
        _dir: dir,
    }
}

impl World {
    pub(crate) async fn person(&self) -> Person {
        let account = net::account().await;
        let me = session::create(&self.ctx, &account.did, &account.password)
            .await
            .unwrap();
        self.index.track(&account.did).unwrap();
        self.index
            .set_handle(&account.did, &account.handle)
            .unwrap();
        Person {
            did: account.did,
            me,
        }
    }

    /// The procedure `nsid` with `input` at `who`'s PDS, as them: its
    /// status and answer.
    pub(crate) async fn pds(&self, who: &Person, nsid: &str, input: &Value) -> (u16, Value) {
        let res = self
            .http
            .post(format!("{}/xrpc/{nsid}", net::net().pds))
            .bearer_auth(who.me.access_jwt())
            .json(input)
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        (status, res.json().await.unwrap_or(Value::Null))
    }

    /// [`World::pds`], which must succeed.
    pub(crate) async fn at_pds(&self, who: &Person, nsid: &str, input: Value) -> Value {
        let (status, out) = self.pds(who, nsid, &input).await;
        assert_eq!(status, 200, "{nsid}: {out}");
        out
    }

    /// `bytes`, of type `mime`, uploaded as `who` at their PDS: its blob
    /// ref.
    pub(crate) async fn upload(&self, who: &Person, bytes: Vec<u8>, mime: &str) -> Value {
        let res = self
            .http
            .post(format!(
                "{}/xrpc/com.atproto.repo.uploadBlob",
                net::net().pds
            ))
            .bearer_auth(who.me.access_jwt())
            .header("content-type", mime)
            .body(bytes)
            .send()
            .await
            .unwrap();
        let body: Value = res.json().await.unwrap();
        body["blob"].clone()
    }

    async fn token(&self, who: &Person, path: &str) -> String {
        let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
        let made = who.me.service_token(&self.ctx, &self.did, nsid, None);
        made.await.unwrap()
    }

    /// The query `path` as `who`.
    pub(crate) async fn get(&self, who: &Person, path: &str) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.get_with(path, &format!("Bearer {token}")).await
    }

    /// [`World::get`], which must succeed.
    pub(crate) async fn ok(&self, who: &Person, path: &str) -> Value {
        let (status, out) = self.get(who, path).await;
        assert_eq!(status, 200, "{path}: {out}");
        out
    }

    /// The query `path` signed out.
    pub(crate) async fn anyone(&self, path: &str) -> (u16, Value) {
        self.served.get(path).await
    }

    /// The procedure `path` with `body` as `who`.
    pub(crate) async fn post(&self, who: &Person, path: &str, body: Value) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.post_as(path, &token, &body).await
    }

    /// `who` starts a conversation with `with`, as the clients do: the
    /// space at their PDS, naming `with` and grain-serve its members. Its
    /// space.
    pub(crate) async fn start(&self, who: &Person, with: &Person) -> String {
        let policy = json!({"$type": "com.atproto.memberspace.policy", "publishPolicy": true, "publishMembers": true});
        let made = json!({"spaceType": "social.grain.chat.convo", "policy": policy});
        let made = self
            .at_pds(who, "com.atproto.space.createSpace", made)
            .await;
        let space = made["space"].as_str().unwrap().to_string();
        let mut members = vec![
            json!({"did": with.did, "read": true, "write": true}),
            json!({"did": self.did, "read": true, "write": false}),
        ];
        // Grain's moderation account, writing its labels, reading nothing.
        if let Some(moderation) = &self.moderation {
            members.push(json!({"did": moderation.did, "read": false, "write": true}));
        }
        let put = json!({"space": space, "members": members});
        self.at_pds(who, "com.atproto.memberspace.putMembers", put)
            .await;
        space
    }

    /// `who` writes `text` into `space` at their PDS: the message's URI.
    async fn write(&self, who: &Person, space: &str, text: &str) -> String {
        let record = json!({"$type": MESSAGE, "text": text, "createdAt": grain::keys::now_iso()});
        let input =
            json!({"space": space, "repo": who.did, "collection": MESSAGE, "record": record});
        let made = self
            .at_pds(who, "com.atproto.space.createRecord", input)
            .await;
        made["uri"].as_str().unwrap().to_string()
    }

    /// [`World::write`], and grain-serve told of it as the clients tell it,
    /// until it holds it. refreshRecords answers alike whatever its read
    /// did, and a read failing on the way keeps nothing: a conversation's
    /// first has its authority's PDS resolve grain-serve's DID, in the
    /// three seconds the reference PDS allows, and the PDS every test
    /// running shares is now and then slower. So it is told again, as the
    /// writer's next refresh would tell it, at most five times.
    pub(crate) async fn say(&self, who: &Person, space: &str, text: &str) -> String {
        const TELLS: u64 = 5;
        let uri = self.write(who, space, text).await;
        for tried in 1..=TELLS {
            let (status, out) = self.post(who, REFRESH, json!({"uris": [uri]})).await;
            assert_eq!(status, 200, "{out}");
            if self.held(&uri) {
                return uri;
            }
            tokio::time::sleep(Duration::from_millis(500 * tried)).await;
        }
        panic!("{uri}: not held, told {TELLS} times");
    }

    /// Whether the index holds `uri`, a message, shown or not.
    fn held(&self, uri: &str) -> bool {
        let at = atproto::space::SpaceRecordUri::parse(uri).unwrap();
        let sql =
            "SELECT count(*) FROM chat_message WHERE space = ?1 AND author = ?2 AND rkey = ?3";
        let key = [at.space.to_string(), at.author, at.rkey];
        let found = self
            .index
            .read(|db| db.query_row(sql, key, |r| r.get::<_, i64>(0)));
        found.unwrap() > 0
    }

    /// The texts of `space`'s messages as `who` reads them, the newest
    /// first.
    async fn texts(&self, who: &Person, space: &str) -> Vec<String> {
        let (status, out) = self
            .get(who, &format!("{MESSAGES}?convo={}", q(space)))
            .await;
        if status != 200 {
            return Vec::new();
        }
        let messages = out["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|m| m["text"].as_str().unwrap().to_string())
            .collect()
    }

    /// The spaces of `who`'s conversations as listConvos lists them.
    async fn listed(&self, who: &Person) -> Vec<String> {
        let out = self.ok(who, LIST).await;
        let convos = out["convos"].as_array().unwrap();
        convos
            .iter()
            .map(|c| c["convo"].as_str().unwrap().to_string())
            .collect()
    }

    /// `who`'s `chatPref` set to take messages from `from`.
    pub(crate) async fn takes(&self, who: &Person, from: &str) {
        let pref = json!({"$type": "social.grain.actor.defs#chatPref", "allowIncoming": from});
        let (status, out) = self
            .post(who, SET_PREFERENCE, json!({"preference": pref}))
            .await;
        assert_eq!(status, 200, "{out}");
    }

    /// Whether `who` can message `member`, and why not.
    async fn available(&self, who: &Person, member: &Person) -> Value {
        self.ok(who, &format!("{AVAILABILITY}?member={}", q(&member.did)))
            .await
    }

    /// What `who`'s chat log holds past `cursor`, `cursor` moved on: each
    /// entry, its place in the log left out.
    async fn told(&self, who: &Person, cursor: &mut String) -> Vec<Value> {
        let out = self.ok(who, &format!("{LOG}?cursor={}", q(cursor))).await;
        assert!(out.get("gap").is_none(), "{out}");
        *cursor = out["cursor"].as_str().unwrap().to_string();
        let logs = out["logs"].as_array().unwrap().iter().cloned();
        logs.map(|mut e| {
            assert!(e["rev"].as_str().unwrap().parse::<i64>().is_ok(), "{e}");
            e.as_object_mut().unwrap().remove("rev");
            e
        })
        .collect()
    }

    /// A record of `collection` by `who` about `subject`, put in the index
    /// as the stream would.
    pub(crate) fn graph(&self, who: &Person, collection: &str, subject: &str) -> String {
        let uri = format!("at://{}/{collection}/{}", who.did, grain::keys::tid());
        let record =
            json!({"$type": collection, "subject": subject, "createdAt": grain::keys::now_iso()});
        let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
        self.index.put(&uri, cid, &record).unwrap();
        uri
    }

    /// `who` writes `record` into `space` at their PDS, unchecked, as
    /// another app could: its URI, grain-serve told of it.
    pub(crate) async fn put(&self, who: &Person, space: &str, record: Value) -> String {
        let input = json!({"space": space, "repo": who.did, "collection": MESSAGE, "record": record, "validate": false});
        let made = self
            .at_pds(who, "com.atproto.space.createRecord", input)
            .await;
        let uri = made["uri"].as_str().unwrap().to_string();
        let (status, out) = self.post(who, REFRESH, json!({"uris": [uri]})).await;
        assert_eq!(status, 200, "{out}");
        uri
    }

    /// The space's host tells grain-serve of `update` to `space`, as it
    /// would one it registered for: its answer's status.
    pub(crate) async fn notice(&self, space: &str, update: Value) -> u16 {
        let token = self.app.groups.as_ref().unwrap().spaces.token(space);
        let body = json!({"space": space, "token": token, "update": update});
        let path = "/xrpc/com.atproto.space.notifySpaceUpdate";
        self.served.post(path, &body).await.0
    }

    /// What `uri`, a message, pushes, to whom.
    pub(crate) fn pushed(&self, uri: &str) -> Vec<(String, grain_serve::push::Message)> {
        let found = self
            .index
            .writing(|db| grain_serve::push::send::pushes(db, uri));
        found.unwrap()
    }
}

pub(crate) fn q(v: &str) -> String {
    form_urlencoded::byte_serialize(v.as_bytes()).collect()
}

#[tokio::test]
async fn a_conversation_is_read_as_grain_and_answered_as_its_lexicons_say() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    // bob takes messages only from those he follows, as none set is.
    let said = w.available(&alice, &bob).await;
    assert_eq!(said, json!({"canChat": false, "reason": "notAccepted"}));
    w.takes(&bob, "all").await;
    let prefs = w.ok(&bob, GET_PREFERENCES).await;
    assert!(
        prefs["preferences"]
            .to_string()
            .contains("\"allowIncoming\":\"all\""),
        "{prefs}"
    );
    assert_eq!(w.available(&alice, &bob).await, json!({"canChat": true}));
    assert_eq!(
        w.available(&alice, &alice).await,
        json!({"canChat": false, "reason": "self"})
    );

    let space = w.start(&alice, &bob).await;
    let hi = w.say(&alice, &space, "hi bob").await;
    // Learnt of from refreshRecords, read with grain-serve's own token.
    let convo = w.index.chat_convo(&space).unwrap().expect("learnt of");
    assert_eq!(convo.members.len(), 2);
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    assert_eq!(w.listed(&bob).await, [space.as_str()]);
    let listed = w.ok(&bob, LIST).await;
    let view = &listed["convos"][0];
    assert_eq!(view["unreadCount"], 1);
    assert_eq!(view["lastMessage"]["uri"], hi);
    assert_eq!(view["lastMessage"]["author"], alice.did);
    assert_eq!(view["members"][0]["did"], alice.did, "its authority first");
    assert_eq!(view["members"][1]["did"], bob.did);
    assert_eq!(w.ok(&bob, UNREAD).await, json!({"count": 1}));
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 0}));
    // Pushed to bob, who takes messages from alice.
    let pushes = w
        .index
        .writing(|db| grain_serve::push::send::pushes(db, &hi))
        .unwrap();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].0, bob.did);
    assert_eq!(pushes[0].1.body, "hi bob");
    assert_eq!(pushes[0].1.data["uri"], space);
    let again = w
        .index
        .writing(|db| grain_serve::push::send::pushes(db, &hi))
        .unwrap();
    assert!(again.is_empty(), "pushed once");

    // bob answers, and grain-serve hears of each write at its notify
    // endpoint, the authority's own among them, with no refreshRecords.
    w.write(&bob, &space, "hello alice").await;
    eventually("bob's reply, as notified", async || {
        w.texts(&alice, &space).await.first().map(String::as_str) == Some("hello alice")
    })
    .await;
    w.write(&alice, &space, "as notified").await;
    eventually("alice's own write, as notified", async || {
        w.texts(&bob, &space).await.first().map(String::as_str) == Some("as notified")
    })
    .await;
    assert_eq!(
        w.texts(&bob, &space).await,
        ["as notified", "hello alice", "hi bob"]
    );

    // A page at a time, the newest first.
    let path = format!("{MESSAGES}?convo={}&limit=2", q(&space));
    let first = w.ok(&bob, &path).await;
    assert_eq!(first["messages"].as_array().unwrap().len(), 2);
    assert_eq!(first["convo"]["convo"], space);
    let cursor = first["cursor"].as_str().unwrap();
    let next = w.ok(&bob, &format!("{path}&cursor={}", q(cursor))).await;
    assert_eq!(next["messages"][0]["text"], "hi bob");
    assert!(next.get("cursor").is_none());

    // bob reads it: nothing unread, until alice writes again.
    let (status, read) = w.post(&bob, UPDATE_READ, json!({"convo": space})).await;
    assert_eq!(status, 200, "{read}");
    assert_eq!(read["convo"]["unreadCount"], 0);
    assert_eq!(w.ok(&bob, UNREAD).await, json!({"count": 0}));
    w.say(&alice, &space, "one more").await;
    assert_eq!(w.ok(&bob, UNREAD).await, json!({"count": 1}));
    // bob answering has read what came before: nothing unread for him.
    w.say(&bob, &space, "got it").await;
    assert_eq!(w.ok(&bob, UNREAD).await, json!({"count": 0}));
    let listed = w.ok(&bob, LIST).await;
    assert_eq!(listed["convos"][0]["unreadCount"], 0);
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 1}));

    // Their conversation, as availability finds it.
    let found = w.available(&bob, &alice).await;
    assert_eq!(found["canChat"], true);
    assert_eq!(found["convo"]["convo"], space);

    // carol is in none of it.
    let path = format!("{MESSAGES}?convo={}", q(&space));
    let (status, refused) = w.get(&carol, &path).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("ConvoNotFound"))
    );
    let (status, refused) = w.post(&carol, UPDATE_READ, json!({"convo": space})).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("ConvoNotFound"))
    );
    assert!(w.listed(&carol).await.is_empty());

    // bob's message deleted at his PDS goes as grain-serve hears.
    let rkey = |uri: &str| uri.rsplit('/').next().unwrap().to_string();
    let doomed = w.write(&bob, &space, "regretted").await;
    eventually("bob's regret", async || {
        w.texts(&alice, &space).await.first().map(String::as_str) == Some("regretted")
    })
    .await;
    let gone =
        json!({"space": space, "repo": bob.did, "collection": MESSAGE, "rkey": rkey(&doomed)});
    w.at_pds(&bob, "com.atproto.space.deleteRecord", gone).await;
    eventually("bob's regret gone", async || {
        !w.texts(&alice, &space)
            .await
            .contains(&"regretted".to_string())
    })
    .await;

    // Read again whole, as every hour, and anew, as after its authority
    // moved: the same.
    grain_serve::chat::sync::all(&w.app).await;
    w.index.chat_authority_moved(&alice.did).unwrap();
    grain_serve::chat::sync::anew(&w.app).await;
    assert!(w.index.chat_spaces_anew().unwrap().is_empty());
    assert_eq!(w.texts(&bob, &space).await.len(), 5);
}

#[tokio::test]
async fn who_may_message_whom_is_grains_to_keep() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    // bob takes from no one; then from those he follows, and he follows
    // alice.
    w.takes(&bob, "none").await;
    assert_eq!(w.available(&alice, &bob).await["reason"], "notAccepted");
    w.takes(&bob, "follows").await;
    let follow = w.graph(&bob, "social.grain.graph.follow", &alice.did);
    assert_eq!(w.available(&alice, &bob).await, json!({"canChat": true}));
    w.index.delete(&follow).unwrap();

    // A conversation bob takes nothing from shows him nothing, pushes
    // nothing; once he writes in it, it is his.
    let space = w.start(&alice, &bob).await;
    let hi = w.say(&alice, &space, "hi").await;
    // Once grain holds it: before, every check below holds of nothing.
    eventually("alice's hi", async || {
        w.texts(&alice, &space).await.first().map(String::as_str) == Some("hi")
    })
    .await;
    assert!(w.listed(&bob).await.is_empty());
    let pushes = w
        .index
        .writing(|db| grain_serve::push::send::pushes(db, &hi))
        .unwrap();
    assert!(pushes.is_empty());
    // Its messages still read through availability's conversation.
    let found = w.available(&alice, &bob).await;
    assert_eq!(found["reason"], "notAccepted");
    assert_eq!(found["convo"]["convo"], space);
    w.say(&bob, &space, "who is this").await;
    assert_eq!(w.listed(&bob).await, [space.as_str()]);
    // Once a member has written, the other may answer whatever bob takes.
    assert_eq!(w.available(&alice, &bob).await["canChat"], true);

    // Either blocking: unavailable, and left out of both lists.
    let block = w.graph(&bob, "social.grain.graph.block", &alice.did);
    assert_eq!(w.available(&alice, &bob).await["reason"], "blocked");
    assert_eq!(w.available(&bob, &alice).await["reason"], "blocked");
    assert!(w.listed(&alice).await.is_empty());
    assert!(w.listed(&bob).await.is_empty());
    w.index.delete(&block).unwrap();
    assert_eq!(w.listed(&alice).await, [space.as_str()]);

    // A PDS found to serve no spaces.
    let pds = net::net().pds.trim_end_matches('/').to_string();
    let none = grain_serve::spaces::Support {
        supported: false,
        pds,
        checked_at: grain::keys::now_iso(),
        missing: vec!["com.atproto.space.createRecord".into()],
    };
    w.index.keep_space_support(&none).unwrap();
    assert_eq!(w.available(&alice, &bob).await["reason"], "noSpaces");
}

#[tokio::test]
async fn what_its_authority_labels_and_taking_grain_off_hide() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&bob, "all").await;
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi").await;
    let rude = w.say(&bob, &space, "rude").await;
    assert_eq!(w.texts(&alice, &space).await, ["rude", "hi"]);

    // A takedown in the authority's repo there hides what it names; one in
    // bob's own is not alice's word.
    let label = |uri: &str| json!({"$type": "com.atproto.label.record", "uri": uri, "val": "!takedown", "cts": grain::keys::now_iso()});
    let put = |who: &Person, uri: &str| json!({"space": space, "repo": who.did, "collection": "com.atproto.label.record", "record": label(uri), "validate": false});
    w.at_pds(&bob, "com.atproto.space.createRecord", put(&bob, &space))
        .await;
    w.at_pds(&alice, "com.atproto.space.createRecord", put(&alice, &rude))
        .await;
    w.say(&alice, &space, "read me").await;
    assert_eq!(w.texts(&alice, &space).await, ["read me", "hi"]);
    assert_eq!(w.listed(&bob).await, [space.as_str()]);

    // Taken off the member list, grain-serve is refused: the conversation
    // shows no more, and is kept, until refused 72 hours.
    let off = json!({"space": space, "dids": [w.did]});
    w.at_pds(&alice, "com.atproto.memberspace.removeMembers", off)
        .await;
    grain_serve::chat::sync::all(&w.app).await;
    let kept = w.index.chat_convo(&space).unwrap().expect("kept");
    assert!(kept.refused_at.is_some());
    assert!(w.listed(&alice).await.is_empty() && w.listed(&bob).await.is_empty());
    let path = format!("{MESSAGES}?convo={}", q(&space));
    assert_eq!(w.get(&bob, &path).await.0, 400);
    w.index.writing(|db| {
        let sql = "UPDATE chat_convo SET refused_at = '2020-01-01T00:00:00.000Z' WHERE space = ?1";
        db.execute(sql, [&space]).unwrap()
    });
    grain_serve::chat::sync::all(&w.app).await;
    assert_eq!(w.index.chat_convo(&space).unwrap(), None, "forgotten");
}

#[tokio::test]
async fn a_conversation_deleted_is_forgotten() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&alice, "all").await;
    let space = w.start(&bob, &alice).await;
    w.say(&bob, &space, "short lived").await;
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    // Told #spaceDeleted, grain-serve asks again, and is answered
    // SpaceDeleted.
    w.at_pds(
        &bob,
        "com.atproto.space.deleteSpace",
        json!({"space": space}),
    )
    .await;
    eventually("the conversation forgotten", async || {
        w.index.chat_convo(&space).unwrap().is_none()
    })
    .await;
    assert!(w.listed(&alice).await.is_empty());
}

#[tokio::test]
async fn a_member_taken_off_is_confirmed_by_the_writer_set() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&alice, "all").await;
    grain_serve::chat::sync::start(w.app.clone());
    let space = w.start(&bob, &alice).await;
    w.say(&bob, &space, "hi").await;
    w.say(&alice, &space, "hello").await;
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    // bob takes alice off: his write tells grain-serve, which reads the
    // conversation whole, its writer set listing alice taken out.
    let off = json!({"space": space, "dids": [alice.did]});
    w.at_pds(&bob, "com.atproto.memberspace.removeMembers", off)
        .await;
    w.say(&bob, &space, "bye").await;
    eventually("alice taken off", async || {
        w.listed(&alice).await.is_empty()
    })
    .await;
    let kept = w.index.chat_convo(&space).unwrap().unwrap();
    assert_eq!(kept.members.len(), 1, "{kept:?}");
    // Her messages no longer count.
    assert_eq!(w.texts(&bob, &space).await, ["bye", "hi"]);
}

#[tokio::test]
async fn a_member_deactivated_leaves_the_conversation_to_the_other() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&bob, "all").await;
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi").await;
    w.say(&bob, &space, "hello").await;
    // bob writes, and deactivates before grain-serve reads it: his repo
    // fails to be read, which says nothing of the conversation.
    w.write(&bob, &space, "going away").await;
    w.at_pds(&bob, "com.atproto.server.deactivateAccount", json!({}))
        .await;
    grain_serve::chat::sync::all(&w.app).await;
    let kept = w.index.chat_convo(&space).unwrap().unwrap();
    assert!(kept.refused_at.is_none(), "{kept:?}");
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    assert!(w.texts(&alice, &space).await.contains(&"hello".to_string()));
}

#[tokio::test]
async fn messages_share_galleries_page_and_push_as_their_lexicons_say() {
    let w = world().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    w.takes(&bob, "all").await;
    w.takes(&alice, "all").await;
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi").await;

    // A message sharing a gallery bob may see, and one sharing a gallery
    // gone: the first shows it, the second names it alone.
    let gallery = format!(
        "at://{}/social.grain.gallery/{}",
        alice.did,
        grain::keys::tid()
    );
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    let made = json!({"$type": "social.grain.gallery", "title": "Rides", "createdAt": grain::keys::now_iso()});
    w.index.put(&gallery, cid, &made).unwrap();
    let share = |uri: &str| {
        let embed = json!({"$type": "social.grain.chat.message#gallery", "gallery": {"uri": uri, "cid": cid}});
        json!({"$type": MESSAGE, "text": "", "embed": embed, "createdAt": grain::keys::now_iso()})
    };
    let gone = format!("at://{}/social.grain.gallery/gone", alice.did);
    let shared = w.put(&alice, &space, share(&gallery)).await;
    w.put(&alice, &space, share(&gone)).await;
    let path = format!("{MESSAGES}?convo={}", q(&space));
    let read = w.ok(&bob, &path).await;
    assert_eq!(read["messages"][0]["embed"]["uri"], gone);
    assert!(read["messages"][0]["embed"].get("gallery").is_none());
    assert_eq!(read["messages"][1]["embed"]["gallery"]["uri"], gallery);
    let pushes = w.pushed(&shared);
    assert_eq!(pushes[0].1.body, "Shared a gallery");

    // A message with a link and a mention, as its sender's client found
    // them: its facets read back as they were written, here and as the
    // conversation's last.
    let text = "see https://grain.social @bob.test";
    let facets = json!([
        {"index": {"byteStart": 4, "byteEnd": 23}, "features": [{"$type": "app.bsky.richtext.facet#link", "uri": "https://grain.social"}]},
        {"index": {"byteStart": 24, "byteEnd": 33}, "features": [{"$type": "app.bsky.richtext.facet#mention", "did": bob.did}]}
    ]);
    let faceted = json!({"$type": MESSAGE, "text": text, "facets": facets, "createdAt": grain::keys::now_iso()});
    w.put(&alice, &space, faceted).await;
    let read = w.ok(&bob, &path).await;
    assert_eq!(read["messages"][0]["text"], text);
    assert_eq!(read["messages"][0]["facets"], facets);
    assert!(read["messages"][1].get("facets").is_none());
    let listed = w.ok(&bob, LIST).await;
    assert_eq!(listed["convos"][0]["lastMessage"]["facets"], facets);

    // What is no message, or one said to be sent long ago, pushes nothing;
    // one that does not fit its lexicon is passed over.
    let old = json!({"$type": MESSAGE, "text": "from 2020", "createdAt": "2020-01-01T00:00:00Z"});
    let old = w.put(&alice, &space, old).await;
    assert!(w.pushed(&old).is_empty());
    assert!(w.pushed("not a uri").is_empty());
    let pooled = format!(
        "at:space/{0}/social.grain.group.pool/self/{0}/{MESSAGE}/1",
        alice.did
    );
    assert!(w.pushed(&pooled).is_empty());
    w.put(&alice, &space, json!({"$type": MESSAGE, "text": "no time"}))
        .await;
    assert!(!w.texts(&bob, &space).await.contains(&"no time".to_string()));

    // Refused as malformed: a cursor, and a convo too long.
    let (status, _) = w.get(&bob, &format!("{path}&cursor=nonsense")).await;
    assert_eq!(status, 400);
    let long = "x".repeat(2049);
    let (status, _) = w.post(&bob, UPDATE_READ, json!({"convo": long})).await;
    assert_eq!(status, 400);

    // alice's two conversations, a page at a time.
    let other = w.start(&alice, &carol).await;
    w.say(&alice, &other, "hi carol").await;
    let first = w.ok(&alice, &format!("{LIST}?limit=1")).await;
    assert_eq!(first["convos"][0]["convo"], other);
    let cursor = first["cursor"].as_str().unwrap();
    let next = w
        .ok(&alice, &format!("{LIST}?limit=1&cursor={}", q(cursor)))
        .await;
    assert_eq!(next["convos"][0]["convo"], space);
    assert!(next.get("cursor").is_none());
    // carol refreshes a message of hers she never wrote there, one of a
    // conversation she is not in, and one out of reach: nothing comes of
    // any.
    let unwritten = format!("{other}/{}/{MESSAGE}/{}", carol.did, grain::keys::tid());
    let theirs = format!("{space}/{}/{MESSAGE}/{}", carol.did, grain::keys::tid());
    let away = format!(
        "at:space/did:web:localhost%3A1/social.grain.chat.convo/{}/{}/{MESSAGE}/1",
        grain::keys::tid(),
        carol.did
    );
    let (status, out) = w
        .post(&carol, REFRESH, json!({"uris": [unwritten, theirs, away]}))
        .await;
    assert_eq!(status, 200, "{out}");

    // bob starts one with alice too: availability answers the older.
    let newer = w.start(&bob, &alice).await;
    w.say(&bob, &newer, "me too").await;
    assert_eq!(w.available(&alice, &bob).await["convo"]["convo"], space);

    // Notices: a lapsed registration read whole again, one of a
    // conversation grain-serve holds not read at all.
    let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": grain::keys::tid()});
    assert_eq!(w.notice(&space, lapsed.clone()).await, 200);
    let unknown = format!(
        "at:space/{}/social.grain.chat.convo/{}",
        alice.did,
        grain::keys::tid()
    );
    assert_eq!(w.notice(&unknown, lapsed).await, 200);

    // A repo listed comes to the messages its vouched read gives.
    let named = atproto::space::SpaceRef::parse(&space).unwrap();
    let r = grain_serve::spaces::member::Reading::new(&w.app, &named, &[MESSAGE])
        .await
        .unwrap();
    let (at, kem) = r.server_of(&alice.did).await.unwrap();
    let count = |read| match read {
        grain_serve::spaces::member::Read::Whole { records, .. } => records.len(),
        grain_serve::spaces::member::Read::Changes { changes, .. } => changes.len(),
    };
    let listed = r
        .listed(&at, &alice.did, Some("3l2fhtq5xwk2a"))
        .await
        .unwrap();
    let vouched = r.vouched(&at, &alice.did, &kem.unwrap()).await.unwrap();
    assert_eq!(count(listed), count(vouched));
}

#[tokio::test]
async fn conversations_out_of_reach_are_left_or_hidden() {
    let w = world().await;
    let member = |did: &str| grain_serve::index::chat::Member {
        did: did.into(),
        read: true,
        write: true,
    };
    // An authority whose DID is no one's: hidden, as refused. One whose
    // document cannot be read now: left as it is.
    let nobody = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let unreachable = "did:web:localhost%3A1";
    let lost = format!(
        "at:space/{nobody}/social.grain.chat.convo/{}",
        grain::keys::tid()
    );
    let away = format!(
        "at:space/{unreachable}/social.grain.chat.convo/{}",
        grain::keys::tid()
    );
    for (space, authority) in [(&lost, nobody), (&away, unreachable)] {
        let kept = w.index.keep_convo(
            space,
            authority,
            "https://pds.test",
            true,
            &[member(authority)],
        );
        kept.unwrap();
    }
    grain_serve::chat::sync::all(&w.app).await;
    let lost = w.index.chat_convo(&lost).unwrap().unwrap();
    assert!(lost.refused_at.is_some(), "{lost:?}");
    let away = w.index.chat_convo(&away).unwrap().unwrap();
    assert!(away.refused_at.is_none(), "{away:?}");
}

const CREATE_REPORT: &str = "/xrpc/com.atproto.moderation.createReport";
const GET_REPORT: &str = "/xrpc/social.grain.admin.getReport";
const RESOLVE_REPORT: &str = "/xrpc/social.grain.admin.resolveReport";
const UPDATE_STATUS: &str = "/xrpc/com.atproto.admin.updateSubjectStatus";

impl World {
    /// The message of `space` saying `text`, as `who` reads it: a
    /// `#messageRef` of it.
    async fn message_ref(&self, who: &Person, space: &str, text: &str) -> Value {
        let out = self
            .ok(who, &format!("{MESSAGES}?convo={}", q(space)))
            .await;
        let messages = out["messages"].as_array().unwrap();
        let m = messages.iter().find(|m| m["text"] == text).unwrap();
        json!({"$type": "social.grain.chat.defs#messageRef", "uri": m["uri"], "cid": m["cid"]})
    }

    /// `who`'s report of `subject` as rude: its status and answer.
    pub(crate) async fn report(&self, who: &Person, subject: &Value) -> (u16, Value) {
        let reason = "com.atproto.moderation.defs#reasonRude";
        let input = json!({"reasonType": reason, "reason": "not ok", "subject": subject});
        self.post(who, CREATE_REPORT, input).await
    }

    /// The admin's takedown of `subject`, or putting it back.
    pub(crate) async fn take_down(&self, subject: Value, applied: bool) -> (u16, Value) {
        let admin = self.admin.as_ref().unwrap();
        let input = json!({"subject": subject, "takedown": {"applied": applied}});
        self.post(admin, UPDATE_STATUS, input).await
    }
}

#[tokio::test]
async fn grains_moderation_writes_in_each_conversation_and_reports_keep_what_was_said() {
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let (moderation, admin) = (w.moderation.as_ref().unwrap(), w.admin.as_ref().unwrap());
    w.takes(&bob, "all").await;
    // Availability names Grain's moderation account, for the first send
    // to name it a member, writing; the reference PDS takes it so.
    assert_eq!(
        w.available(&alice, &bob).await,
        json!({"canChat": true, "moderation": moderation.did})
    );
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi bob").await;
    // bob's shares a gallery, which a report keeps as the record had it.
    let shared = "at://did:plc:somebody/social.grain.gallery/3l2fhtq5xwk2a";
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    let embed = json!({"$type": "social.grain.chat.message#gallery", "gallery": {"uri": shared, "cid": cid}});
    let facets = json!([{"index": {"byteStart": 0, "byteEnd": 3}, "features": [{"$type": "app.bsky.richtext.facet#link", "uri": "https://grain.social"}]}]);
    let one = json!({"$type": MESSAGE, "text": "one", "facets": facets, "embed": embed, "createdAt": grain::keys::now_iso()});
    w.put(&bob, &space, one).await;
    for (who, text) in [(&alice, "rude thing"), (&bob, "two"), (&alice, "three")] {
        w.say(who, &space, text).await;
    }
    // It is no one in the conversation.
    let convo = w.index.chat_convo(&space).unwrap().unwrap();
    assert_eq!(convo.members.len(), 2);
    let listed = w.ok(&bob, LIST).await;
    assert_eq!(listed["convos"][0]["members"].as_array().unwrap().len(), 2);

    // Its `!takedown` label, in its own repo there as the PDS takes a
    // writer's, hides what it names, as the authority's does; deleted, it
    // stands no more.
    let two = w.message_ref(&bob, &space, "two").await;
    let label = json!({"$type": "com.atproto.label.record", "uri": two["uri"], "val": "!takedown", "cts": grain::keys::now_iso()});
    let put = json!({"space": space, "repo": moderation.did, "collection": "com.atproto.label.record", "record": label, "validate": false});
    let labeled = w
        .at_pds(moderation, "com.atproto.space.createRecord", put)
        .await;
    eventually("Grain's moderation label, as notified", async || {
        !w.texts(&alice, &space).await.contains(&"two".to_string())
    })
    .await;
    let rkey = labeled["uri"].as_str().unwrap().rsplit('/').next().unwrap();
    let gone = json!({"space": space, "repo": moderation.did, "collection": "com.atproto.label.record", "rkey": rkey});
    w.at_pds(moderation, "com.atproto.space.deleteRecord", gone)
        .await;
    eventually("its label deleted", async || {
        w.texts(&alice, &space).await.contains(&"two".to_string())
    })
    .await;

    // bob reports alice's message: kept with those around it, which its
    // unsending erases nothing of.
    let rude = w.message_ref(&bob, &space, "rude thing").await;
    let (status, filed) = w.report(&bob, &rude).await;
    assert_eq!(status, 200, "{filed}");
    assert_eq!(filed["subject"], rude);
    let rkey = rude["uri"].as_str().unwrap().rsplit('/').next().unwrap();
    let unsent = json!({"space": space, "repo": alice.did, "collection": MESSAGE, "rkey": rkey});
    w.at_pds(&alice, "com.atproto.space.deleteRecord", unsent)
        .await;
    eventually("alice's message unsent, for bob too", async || {
        !w.texts(&bob, &space)
            .await
            .contains(&"rude thing".to_string())
    })
    .await;
    let path = format!("{GET_REPORT}?id={}", filed["id"]);
    let report = w.ok(admin, &path).await["report"].clone();
    assert_eq!(report["subject"], rude["uri"]);
    assert_eq!(report["subjectDid"], alice.did);
    assert_eq!(report["label"], "harassment");
    let kept = report["messages"].as_array().unwrap();
    let said: Vec<&str> = kept.iter().map(|m| m["text"].as_str().unwrap()).collect();
    assert_eq!(said, ["hi bob", "one", "rude thing", "two", "three"]);
    let reported: Vec<bool> = kept.iter().map(|m| m["reported"] == true).collect();
    assert_eq!(reported, [false, false, true, false, false]);
    assert_eq!(kept[2]["cid"], rude["cid"]);
    assert_eq!(kept[1]["embed"], embed);
    assert_eq!(kept[1]["facets"], facets);
    assert!(kept[0].get("facets").is_none());

    // Only one who may read the conversation reports in it, and only a
    // message Grain holds, named whole.
    let (status, refused) = w.report(&carol, &two).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("ConvoNotFound"))
    );
    let (status, refused) = w.report(&bob, &rude).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("MessageNotFound"))
    );
    let uncid = json!({"$type": "social.grain.chat.defs#messageRef", "uri": two["uri"]});
    let (status, refused) = w.report(&bob, &uncid).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("InvalidRequest"))
    );

    // Resolved, a report of a message takes it down by Grain's word alone:
    // its labeler labels nothing in a space.
    let three = w.message_ref(&alice, &space, "three").await;
    let (status, filed) = w.report(&bob, &three).await;
    assert_eq!(status, 200, "{filed}");
    let resolve = json!({"id": filed["id"], "action": "resolve"});
    let (status, out) = w.post(admin, RESOLVE_REPORT, resolve).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(w.texts(&bob, &space).await, ["two", "one", "hi bob"]);
    let labels = w
        .served
        .get("/xrpc/com.atproto.label.queryLabels?uriPatterns=*")
        .await
        .1;
    assert_eq!(labels["labels"], json!([]), "{labels}");

    // An admin takes down an account's messages there, then the whole
    // conversation, and puts each back.
    let bobs =
        json!({"$type": "social.grain.chat.defs#convoRef", "convo": space, "author": bob.did});
    let (status, out) = w.take_down(bobs.clone(), true).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["takedown"]["applied"], true);
    assert_eq!(w.texts(&alice, &space).await, ["hi bob"]);
    w.take_down(bobs, false).await;
    assert_eq!(w.texts(&alice, &space).await.len(), 3);
    let whole = json!({"$type": "social.grain.chat.defs#convoRef", "convo": space});
    w.take_down(whole.clone(), true).await;
    assert!(w.listed(&alice).await.is_empty() && w.listed(&bob).await.is_empty());
    w.take_down(whole.clone(), false).await;
    assert_eq!(w.listed(&bob).await, [space.as_str()]);
    // A message by its address, and back; a subject asking nothing is
    // answered as it is.
    let (status, _) = w.take_down(two.clone(), true).await;
    assert_eq!(status, 200);
    assert!(!w.texts(&alice, &space).await.contains(&"two".to_string()));
    w.take_down(two, false).await;
    let (status, out) = w
        .post(admin, UPDATE_STATUS, json!({"subject": whole}))
        .await;
    assert_eq!((status, out.get("takedown")), (200, None));
    // Wrongly named, refused.
    for wrong in [
        json!({"$type": "social.grain.chat.defs#convoRef", "convo": space, "author": "bob"}),
        json!({"$type": "social.grain.chat.defs#convoRef", "convo": "at:space/nope"}),
        json!({"$type": "social.grain.chat.defs#messageRef", "uri": space}),
    ] {
        let (status, refused) = w.take_down(wrong.clone(), true).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
}

#[tokio::test]
async fn the_log_tells_each_account_what_to_read_again() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&bob, "all").await;
    // With no cursor, no entries, and where the log is now.
    let now = w.ok(&bob, LOG).await;
    assert_eq!(now["logs"], json!([]));
    assert!(now.get("gap").is_none());
    let start = now["cursor"].as_str().unwrap().to_string();
    let (mut at_alice, mut at_bob) = (start.clone(), start.clone());

    // The conversation begun and its first message: both are told.
    let space = w.start(&alice, &bob).await;
    let hi = w.say(&alice, &space, "hi").await;
    let entry =
        |kind: &str| json!({"$type": format!("social.grain.chat.defs#{kind}"), "convo": space});
    let mut message = entry("logMessage");
    message["author"] = alice.did.clone().into();
    let begun = [entry("logMembers"), message.clone()];
    assert_eq!(w.told(&bob, &mut at_bob).await, begun);
    assert_eq!(w.told(&alice, &mut at_alice).await, begun);
    // Nothing more, the cursor where it was.
    let still = at_bob.clone();
    assert!(w.told(&bob, &mut at_bob).await.is_empty());
    assert_eq!(at_bob, still);

    // bob reads it, which he alone is told.
    let (status, out) = w.post(&bob, UPDATE_READ, json!({"convo": space})).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(w.told(&bob, &mut at_bob).await, [entry("logRead")]);
    assert!(w.told(&alice, &mut at_alice).await.is_empty());
    // alice unsends hers, which both are told.
    let rkey = hi.rsplit('/').next().unwrap();
    let gone = json!({"space": space, "repo": alice.did, "collection": MESSAGE, "rkey": rkey});
    w.at_pds(&alice, "com.atproto.space.deleteRecord", gone)
        .await;
    w.post(&alice, REFRESH, json!({"uris": [hi]})).await;
    eventually("hers unsent", async || {
        w.texts(&bob, &space).await.is_empty()
    })
    .await;
    let mut unsent = message.clone();
    unsent["deleted"] = true.into();
    assert_eq!(w.told(&bob, &mut at_bob).await, [unsent.clone()]);
    assert_eq!(w.told(&alice, &mut at_alice).await, [unsent]);

    // A page at a time.
    let path = format!("{LOG}?cursor={}&limit=1", q(&start));
    let page = w.ok(&bob, &path).await;
    assert_eq!(page["logs"].as_array().unwrap().len(), 1);
    assert_eq!(page["cursor"], page["logs"][0]["rev"]);
    // A cursor past the log is told of a gap, and where the log is.
    let past = w.ok(&bob, &format!("{LOG}?cursor=999999999")).await;
    assert_eq!(past["gap"], true);
    assert_eq!(past["cursor"].as_str(), Some(at_bob.as_str()));
    let (status, wrong) = w.get(&bob, &format!("{LOG}?cursor=yesterday")).await;
    assert_eq!(
        (status, wrong["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
    let (status, _) = w.served.get(LOG).await;
    assert_eq!(status, 401);
}

const LEAVE: &str = "/xrpc/social.grain.chat.leaveConvo";
const MUTE: &str = "/xrpc/social.grain.chat.muteConvo";
const UNMUTE: &str = "/xrpc/social.grain.chat.unmuteConvo";

#[tokio::test]
async fn muting_and_leaving_are_each_accounts_own() {
    let w = moderated().await;
    let (alice, bob, carol) = (w.person().await, w.person().await, w.person().await);
    let admin = w.admin.as_ref().unwrap();
    w.takes(&bob, "all").await;
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi bob").await;
    w.say(&bob, &space, "hello alice").await;
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 1}));
    let start = w.ok(&alice, LOG).await["cursor"]
        .as_str()
        .unwrap()
        .to_string();
    let (mut at_alice, mut at_bob) = (start.clone(), start);

    // Muted, it stays in alice's list, drawn so, with what she has not
    // read, but is out of her count, and bob's messages push her nothing.
    let (status, out) = w.post(&alice, MUTE, json!({"convo": space})).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["convo"]["muted"], true);
    let listed = w.ok(&alice, LIST).await;
    assert_eq!(listed["convos"].as_array().unwrap().len(), 1);
    assert_eq!(listed["convos"][0]["muted"], true);
    assert_eq!(listed["convos"][0]["unreadCount"], 1);
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 0}));
    let quiet = w.say(&bob, &space, "still there?").await;
    assert!(
        w.pushed(&quiet).is_empty(),
        "nothing pushed to alice, muted"
    );
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 0}));
    // Muting again changes nothing; bob's own view is untouched.
    let (status, again) = w.post(&alice, MUTE, json!({"convo": space})).await;
    assert_eq!((status, &again["convo"]["muted"]), (200, &json!(true)));
    assert!(w.ok(&bob, LIST).await["convos"][0].get("muted").is_none());
    // Unmuted, it counts and pushes again.
    let (status, out) = w.post(&alice, UNMUTE, json!({"convo": space})).await;
    assert_eq!(status, 200, "{out}");
    assert!(out["convo"].get("muted").is_none(), "{out}");
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 1}));
    let ping = w.say(&bob, &space, "ping").await;
    let pushes = w.pushed(&ping);
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].0, alice.did);

    // A message Grain held before she left pushes her nothing after.
    let before = w.say(&bob, &space, "before you go").await;
    let hello = w.message_ref(&alice, &space, "hello alice").await;
    // alice leaves: gone from her list and count, and what she reads there
    // starts after; bob's copy is untouched.
    let (status, out) = w.post(&alice, LEAVE, json!({"convo": space})).await;
    assert_eq!((status, &out), (200, &json!({"convo": space})));
    assert!(
        w.pushed(&before).is_empty(),
        "nothing pushed to alice, left"
    );
    assert!(w.listed(&alice).await.is_empty());
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 0}));
    assert!(w.texts(&alice, &space).await.is_empty());
    assert_eq!(w.listed(&bob).await, [space.as_str()]);
    let all = [
        "before you go",
        "ping",
        "still there?",
        "hello alice",
        "hi bob",
    ];
    assert_eq!(w.texts(&bob, &space).await, all);
    // Hers to find still, as availability finds it, with nothing in it.
    let found = w.available(&alice, &bob).await;
    assert_eq!(found["convo"]["convo"], space);
    assert!(found["convo"].get("lastMessage").is_none(), "{found}");
    assert_eq!(found["convo"]["unreadCount"], 0);

    // Moderation still reads it: alice's report of bob's message, from
    // before she left, keeps what was said around it, and an admin's
    // takedown still hides it.
    let (status, filed) = w.report(&alice, &hello).await;
    assert_eq!(status, 200, "{filed}");
    let path = format!("{GET_REPORT}?id={}", filed["id"]);
    let report = w.ok(admin, &path).await["report"].clone();
    let kept = report["messages"].as_array().unwrap();
    let said: Vec<&str> = kept.iter().map(|m| m["text"].as_str().unwrap()).collect();
    let around = [
        "hi bob",
        "hello alice",
        "still there?",
        "ping",
        "before you go",
    ];
    assert_eq!(said, around, "{report}");
    let whole = json!({"$type": "social.grain.chat.defs#convoRef", "convo": space});
    w.take_down(whole.clone(), true).await;
    assert!(w.listed(&bob).await.is_empty());
    w.take_down(whole, false).await;

    // bob writes again: it is back for alice, with only what came after.
    let back = w.say(&bob, &space, "you there?").await;
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    assert_eq!(w.texts(&alice, &space).await, ["you there?"]);
    let listed = w.ok(&alice, LIST).await;
    assert_eq!(listed["convos"][0]["unreadCount"], 1);
    assert_eq!(listed["convos"][0]["lastMessage"]["text"], "you there?");
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 1}));
    let pushes = w.pushed(&back);
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].0, alice.did);
    assert_eq!(w.texts(&bob, &space).await.len(), 6);

    // Left again, her own message brings it back as well.
    w.post(&alice, LEAVE, json!({"convo": space})).await;
    assert!(w.listed(&alice).await.is_empty());
    w.say(&alice, &space, "sorry, here").await;
    assert_eq!(w.listed(&alice).await, [space.as_str()]);
    assert_eq!(w.texts(&alice, &space).await, ["sorry, here"]);

    // Only an account in it leaves or mutes it.
    for path in [LEAVE, MUTE, UNMUTE] {
        let (status, refused) = w.post(&carol, path, json!({"convo": space})).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("ConvoNotFound")),
            "{path}"
        );
        let (status, refused) = w.post(&alice, path, json!({"space": space})).await;
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{path}"
        );
    }
    assert!(w.listed(&carol).await.is_empty());
    assert!(!w.index.leave_convo(&carol.did, &space).unwrap());
    assert!(!w.index.mute_convo(&alice.did, &space, false).unwrap());
    // Each of alice's choices that changed anything is in her log, for her
    // other clients, and in no one else's.
    let chosen = async |who: &Person, at: &mut String| -> Vec<String> {
        let entries = w.told(who, at).await.into_iter();
        let types = entries.map(|e| e["$type"].as_str().unwrap().to_string());
        types.filter(|t| t.ends_with("Convo")).collect()
    };
    let kind = |name: &str| format!("social.grain.chat.defs#{name}");
    let alices = [
        "logMuteConvo",
        "logUnmuteConvo",
        "logLeaveConvo",
        "logLeaveConvo",
    ];
    let alices: Vec<String> = alices.into_iter().map(kind).collect();
    assert_eq!(chosen(&alice, &mut at_alice).await, alices);
    assert!(chosen(&bob, &mut at_bob).await.is_empty());

    // Forgotten, the conversation takes what each chose with it.
    w.post(&alice, MUTE, json!({"convo": space})).await;
    w.post(&bob, LEAVE, json!({"convo": space})).await;
    let chose = |table: &str, did: &str| -> i64 {
        let sql = format!("SELECT count(*) FROM {table} WHERE did = ?1 AND space = ?2");
        let found = w
            .index
            .read(|db| db.query_row(&sql, [did, &space], |r| r.get(0)));
        found.unwrap()
    };
    assert_eq!(
        (
            chose("chat_muted", &alice.did),
            chose("chat_left", &bob.did)
        ),
        (1, 1)
    );
    assert!(w.index.forget_convo(&space).unwrap());
    assert_eq!(
        (
            chose("chat_muted", &alice.did),
            chose("chat_left", &bob.did)
        ),
        (0, 0)
    );
}

const REACTION: &str = "social.grain.chat.reaction";

#[tokio::test]
async fn a_message_shows_each_accounts_latest_reaction() {
    let w = world().await;
    let (alice, bob) = (w.person().await, w.person().await);
    w.takes(&bob, "all").await;
    let space = w.start(&alice, &bob).await;
    let hi = w.say(&alice, &space, "hi").await;
    let path = format!("{MESSAGES}?convo={}", q(&space));
    let message = async |who: &Person| w.ok(who, &path).await["messages"][0].clone();
    let plain = message(&alice).await;
    assert!(plain.get("reactions").is_none() && plain.get("viewer").is_none());
    assert_eq!(plain["convo"], space, "where a reaction to it is written");
    let mut at_alice = w.ok(&alice, LOG).await["cursor"]
        .as_str()
        .unwrap()
        .to_string();

    // bob reacts in his own repo in the space, as the clients write it.
    let react = async |value: &str| -> String {
        let record = json!({"$type": REACTION, "message": hi, "value": value, "createdAt": grain::keys::now_iso()});
        let input =
            json!({"space": space, "repo": bob.did, "collection": REACTION, "record": record});
        let made = w
            .at_pds(&bob, "com.atproto.space.createRecord", input)
            .await;
        let uri = made["uri"].as_str().unwrap().to_string();
        let (status, out) = w.post(&bob, REFRESH, json!({"uris": [uri]})).await;
        assert_eq!(status, 200, "{out}");
        eventually("bob's reaction", async || {
            message(&bob).await["viewer"]["reaction"] == uri.as_str()
        })
        .await;
        uri
    };
    let loved = react("❤️").await;
    let theirs = |uri: &str, value: &str| json!([{"uri": uri, "value": value, "author": bob.did}]);
    let seen = message(&alice).await;
    assert_eq!(seen["reactions"], theirs(&loved, "❤️"));
    assert!(seen.get("viewer").is_none(), "not hers: {seen}");
    // It is no message: nothing unread, nothing more in the conversation.
    assert_eq!(w.ok(&alice, UNREAD).await, json!({"count": 0}));
    assert_eq!(w.texts(&alice, &space).await, ["hi"]);
    let logged = json!({"$type": "social.grain.chat.defs#logReaction", "convo": space});
    assert!(w.told(&alice, &mut at_alice).await.contains(&logged));

    // Another of his to the same message takes its place.
    let laughed = react("😂").await;
    assert_eq!(message(&alice).await["reactions"], theirs(&laughed, "😂"));

    // Both taken back, it has none.
    for uri in [&loved, &laughed] {
        let rkey = uri.rsplit('/').next().unwrap();
        let gone = json!({"space": space, "repo": bob.did, "collection": REACTION, "rkey": rkey});
        w.at_pds(&bob, "com.atproto.space.deleteRecord", gone).await;
        w.post(&bob, REFRESH, json!({"uris": [uri]})).await;
    }
    eventually("bob's reactions taken back", async || {
        message(&alice).await.get("reactions").is_none()
    })
    .await;
}

const SHARE: &str = "/xrpc/social.grain.chat.getShareTargets";

/// Whom Share offers `who` to send `subject` to, `more` its other
/// parameters: each one's DID and their conversation.
async fn targets(
    w: &World,
    who: &Person,
    subject: &str,
    more: &str,
) -> Vec<(String, Option<String>)> {
    let out = w
        .ok(who, &format!("{SHARE}?subject={}{more}", q(subject)))
        .await;
    assert_eq!(out["canChat"], true, "{out}");
    let targets = out["targets"].as_array().unwrap().iter();
    targets
        .map(|t| {
            let did = t["actor"]["did"].as_str().unwrap().to_string();
            (did, t["convo"].as_str().map(String::from))
        })
        .collect()
}

#[tokio::test]
async fn share_offers_whom_the_viewer_may_message() {
    let w = world().await;
    let alice = w.person().await;
    let (bob, carol, dave, erin, frank) = (
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
        w.person().await,
    );
    for taking in [&bob, &carol, &erin, &frank] {
        w.takes(taking, "all").await;
    }
    w.takes(&dave, "none").await;
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";

    // alice's gallery of one photo, as the stream would put it.
    let rkey = grain::keys::tid();
    let gallery = format!("at://{}/social.grain.gallery/{rkey}", alice.did);
    let photo = format!("at://{}/social.grain.photo/{rkey}", alice.did);
    let blob = json!({"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}, "mimeType": "image/jpeg", "size": 1000});
    let now = grain::keys::now_iso();
    for (uri, record) in [
        (
            &gallery,
            json!({"$type": "social.grain.gallery", "title": "Rides", "createdAt": now}),
        ),
        (
            &photo,
            json!({"$type": "social.grain.photo", "photo": blob, "alt": "", "aspectRatio": {"width": 3, "height": 2}, "createdAt": now}),
        ),
        (
            &format!("at://{}/social.grain.gallery.item/{rkey}", alice.did),
            json!({"$type": "social.grain.gallery.item", "gallery": gallery, "item": photo, "position": 0, "createdAt": now}),
        ),
    ] {
        w.index.put(uri, cid, &record).unwrap();
    }

    // Her conversation with bob, the latest she has; then whom she
    // follows, the latest first: frank, erin, dave, carol, bob again, and
    // an account no PDS serves.
    let space = w.start(&alice, &bob).await;
    w.say(&alice, &space, "hi").await;
    for followed in [&bob.did, &carol.did, &dave.did, &erin.did, &frank.did] {
        w.graph(&alice, "social.grain.graph.follow", followed);
    }
    // One no PDS serves follows her, so would take her messages.
    let nowhere = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    w.graph(&alice, "social.grain.graph.follow", nowhere);
    let back = format!(
        "at://{nowhere}/social.grain.graph.follow/{}",
        grain::keys::tid()
    );
    let follow =
        json!({"$type": "social.grain.graph.follow", "subject": alice.did, "createdAt": now});
    w.index.put(&back, cid, &follow).unwrap();
    w.graph(&erin, "social.grain.graph.block", &alice.did);

    // Share answers the gallery as a message carries it, and its page; bob
    // first, with their conversation, then frank and carol: never dave,
    // who takes nothing from her, erin, who blocks her, nor one whose PDS
    // is not found.
    let out = w
        .ok(&alice, &format!("{SHARE}?subject={}", q(&gallery)))
        .await;
    let embed = json!({"$type": "social.grain.chat.message#gallery", "gallery": {"uri": gallery, "cid": cid}});
    assert_eq!(out["embed"], embed);
    let handle: String = w
        .index
        .read(|db| {
            db.query_row(
                "SELECT handle FROM repo WHERE did = ?1",
                [&alice.did],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(out["path"], format!("profile/{handle}/gallery/{rkey}"));
    assert!(out["targets"][0]["actor"]["handle"].is_string(), "{out}");
    let at = |did: &str, convo: Option<&str>| (did.to_string(), convo.map(String::from));
    assert_eq!(
        targets(&w, &alice, &gallery, "").await,
        [
            at(&bob.did, Some(&space)),
            at(&frank.did, None),
            at(&carol.did, None)
        ]
    );
    assert_eq!(
        targets(&w, &alice, &gallery, "&limit=2").await,
        [at(&bob.did, Some(&space)), at(&frank.did, None)]
    );

    // With words, those whose names they match, of those she may message.
    for (who, name) in [(&frank, "Frank Zappa"), (&dave, "Dave Zappa")] {
        let uri = format!("at://{}/social.grain.actor.profile/self", who.did);
        let profile =
            json!({"$type": "social.grain.actor.profile", "displayName": name, "createdAt": now});
        w.index.put(&uri, cid, &profile).unwrap();
    }
    assert_eq!(
        targets(&w, &alice, &gallery, "&q=zappa").await,
        [at(&frank.did, None)]
    );
    assert!(targets(&w, &alice, &gallery, "&q=%21%21").await.is_empty());
    // An empty search asks for none: her conversations and follows.
    assert_eq!(
        targets(&w, &alice, &gallery, "&q=&limit=1").await,
        [at(&bob.did, Some(&space))]
    );

    // bob sends it to frank, as Share does: frank reads it with its photos.
    let theirs = w.start(&bob, &frank).await;
    let message =
        json!({"$type": MESSAGE, "text": "", "embed": embed, "createdAt": grain::keys::now_iso()});
    let sent = w.put(&bob, &theirs, message).await;
    let read = w
        .ok(&frank, &format!("{MESSAGES}?convo={}", q(&theirs)))
        .await;
    let shared = &read["messages"][0]["embed"]["gallery"];
    assert_eq!(shared["uri"], gallery.as_str());
    assert!(shared["items"][0]["thumb"].as_str().is_some(), "{shared}");
    assert_eq!(w.pushed(&sent)[0].1.body, "Shared a gallery");

    // What is no public gallery or story she may share is refused, and
    // asking signed out.
    for wrong in [
        format!("at://{}/social.grain.gallery/gone", alice.did),
        photo.clone(),
    ] {
        let (status, out) = w
            .get(&alice, &format!("{SHARE}?subject={}", q(&wrong)))
            .await;
        assert_eq!(
            (status, &out["error"]),
            (400, &json!("SubjectNotFound")),
            "{wrong}"
        );
    }
    let (status, _) = w.anyone(&format!("{SHARE}?subject={}", q(&gallery))).await;
    assert_eq!(status, 401);

    // A PDS found to serve no spaces: she can message no one.
    let pds = net::net().pds.trim_end_matches('/').to_string();
    let none = grain_serve::spaces::Support {
        supported: false,
        pds,
        checked_at: grain::keys::now_iso(),
        missing: vec!["com.atproto.space.createRecord".into()],
    };
    w.index.keep_space_support(&none).unwrap();
    let out = w
        .ok(&alice, &format!("{SHARE}?subject={}", q(&gallery)))
        .await;
    assert_eq!(
        (&out["canChat"], &out["reason"], &out["targets"]),
        (&json!(false), &json!("noSpaces"), &json!([]))
    );
}
