//! Groups through grain-serve, as a group-host (org.atgrp) runs them: the
//! host built from the checkout `GRAIN_GROUP_HOST` names
//! (`target/debug/group-host` and `atgrp`), started per test over the
//! reference PDS, as `harness/groups.mjs` runs it. The groups are made and
//! run with the host's command and methods, each called with service auth
//! from the caller's own PDS. An admin connects Grain to a group as the
//! Atmosphere Groups proposal has it: grain-serve pushes a request for a
//! session as the group to its host, the admin approves it there
//! (`org.atgrp.internal.approveAuthorization`, as the console's page does),
//! and the host sends the browser back to grain-serve with the code. With
//! that session grain-serve reads the group's spaces, its members' records
//! at their own PDS, and hears of each change from the host. Without a
//! checkout, these pass trivially. Every answer goes through `common`, so
//! `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::groups::Groups;
use grain_serve::groups::sync::{self, RENEW_WITHIN};
use grain_serve::index::{Applied, Index};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// grain-serve's DID, as its views name it.
const SERVE: &str = "did:web:grain.social";
/// The host's DID, which service auth for it names.
const HOST_DID: &str = "did:web:opensocial.fyi";
const PROFILE: &str = "/xrpc/social.grain.actor.getProfile";
const RULES: &str = "/xrpc/social.grain.group.getRules";
const MEMBERS: &str = "/xrpc/social.grain.group.getMembers";
const LIST: &str = "/xrpc/social.grain.group.listGroups";
const FEED: &str = "/xrpc/social.grain.feed.getFeed";
const GALLERY: &str = "/xrpc/social.grain.gallery.getGallery";
const ACTOR_FEED: &str = "at://did:web:grain.social/social.grain.feed.generator/actor";
const GROUPS_FEED: &str = "at://did:web:grain.social/social.grain.feed.generator/groups";
const RECENT_FEED: &str = "at://did:web:grain.social/social.grain.feed.generator/recent";
const MUTE_GROUP: &str = "/xrpc/social.grain.group.muteGroup";
const DISMISS_INVITE: &str = "/xrpc/social.grain.group.dismissInvite";
const PREFERENCES: &str = "/xrpc/social.grain.actor.getPreferences";
const NOTIFICATIONS: &str = "/xrpc/social.grain.notification.listNotifications";
const POOL_POLICY: &str = r#"{"grants":[{"role":"member","read":true,"write":true}]}"#;
const SET_GALLERY_MODE: &str = "/xrpc/social.grain.group.setGalleryMode";
const REFRESH: &str = "/xrpc/social.grain.group.refreshStanding";
const FORUM_POSTS: &str = "/xrpc/social.grain.group.getForumPosts";
const FORUM_POST: &str = "at.redth.forum.post";

/// The group-host checkout, where these run.
fn checkout() -> Option<PathBuf> {
    match std::env::var_os("GRAIN_GROUP_HOST") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => {
            eprintln!("skipped: GRAIN_GROUP_HOST names no group-host checkout");
            None
        }
    }
}

/// A port free a moment ago.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Until `holds` does, asking every quarter second, for at most fifteen.
async fn eventually(what: &str, holds: impl AsyncFn() -> bool) {
    for _ in 0..60 {
        if holds().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{what}: not within 15 s");
}

/// grain-serve as `did:web:grain.social`, reaching group hosts and reached
/// by them at the address it serves on, and a group host.
struct World {
    app: Arc<App>,
    index: Arc<Index>,
    served: common::Served,
    ctx: Ctx,
    /// The host's URL.
    host: String,
    /// The host's checkout.
    bin: PathBuf,
    http: reqwest::Client,
    /// Service tokens for grain-serve, by caller and method, and when
    /// each was minted ([`World::token`]).
    tokens: Mutex<HashMap<(String, String), (Instant, String)>>,
    child: Child,
    _dir: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        self.stop_host();
    }
}

impl World {
    /// The host, gone.
    fn stop_host(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// group-host from `checkout`, keeping its data under `data`, up on a
/// port free a moment ago: its URL, and the process. Another process can
/// take that port before the host binds it, as the tests and harnesses
/// running take theirs, and the host then exits before it listens: it is
/// started again on another, at most four times.
fn host_up(checkout: &Path, data: &Path) -> (String, Child) {
    const TRIES: usize = 4;
    let net = net::net();
    for _ in 0..TRIES {
        let gh = free_port();
        let host = format!("http://localhost:{gh}");
        let mut child = Command::new(checkout.join("target/debug/group-host"))
            .envs([
                ("PORT", gh.to_string()),
                ("PUBLIC_URL", host.clone()),
                ("SERVICE_DID", HOST_DID.into()),
                ("DATA_DIR", data.to_str().unwrap().into()),
                ("PLC_URL", net.plc.clone()),
                ("DID_WEB_SCHEME", "http".into()),
                ("HANDLE_DOMAIN", ".groups.test".into()),
                ("HANDLE_RESOLVERS", net.pds.clone()),
                ("RATE_LIMITS", "off".into()),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("GRAIN_GROUP_HOST has target/debug/group-host built");
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let up = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|l| l.contains("listening on"));
        if up {
            std::thread::spawn(move || for _ in lines {});
            return (host, child);
        }
        let _ = child.wait();
    }
    panic!("group-host exited before it was up, on {TRIES} ports");
}

async fn world(checkout: PathBuf) -> World {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let data = dir.path().join("host");
    std::fs::create_dir_all(&data).unwrap();
    let (host, child) = host_up(&checkout, &data);
    let index = Arc::new(Index::memory().unwrap());
    let secret = grain::crypto::P256Key::generate().to_bytes();
    let client = grain::crypto::P256Key::generate();
    // Its groups' handles resolve at their host, as their domains would
    // send a resolver there.
    let serve = dir.path().join("serve");
    let ctx = net::ctx(&serve, &[("GRAIN_HANDLE_RESOLVER", &host)]);
    let groups = Arc::new(Groups::new(&ctx, &base, client, &secret));
    let app = || App {
        index: Some(index.clone()),
        did: Some(SERVE.into()),
        groups: Some(groups.clone()),
        cdn: grain_serve::cdn::Cdn::default().with_spaces(&base, &secret),
        ..App::bare(ctx.clone())
    };
    let served = common::served_on(listener, app());
    World {
        app: Arc::new(app()),
        index,
        served,
        ctx: net::ctx(dir.path(), &[]),
        host,
        bin: checkout,
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        tokens: Mutex::default(),
        child,
        _dir: dir,
    }
}

/// An account on the PDS, signed in.
struct Person {
    account: net::Account,
    me: Session,
}

impl World {
    async fn person(&self) -> Person {
        let account = net::account().await;
        let me = session::create(&self.ctx, &account.did, &account.password)
            .await
            .unwrap();
        self.index.track(&account.did).unwrap();
        self.index
            .set_handle(&account.did, &account.handle)
            .unwrap();
        Person { account, me }
    }

    /// The host's command as `who`, its output. The host asks the PLC
    /// directory, which runs in the PDS every test running shares, of each
    /// group it makes and each account it checks, and gives up on it after
    /// ten seconds; loaded, it now and then takes longer or drops the
    /// connection. A command failing for a request that was never answered
    /// is run again, at most four times, as `net::account` asks again.
    fn atgrp(&self, who: &Person, args: &[&str]) -> String {
        const TRIES: u64 = 4;
        for tried in 1..=TRIES {
            let out = Command::new(self.bin.join("target/debug/atgrp"))
                .args(args)
                .envs([
                    ("ATGRP_HOST", self.host.as_str()),
                    ("ATGRP_HOST_DID", HOST_DID),
                    ("PDS_URL", net::net().pds.as_str()),
                    ("ATGRP_AS", who.account.handle.as_str()),
                    ("ATGRP_PASSWORD", who.account.password.as_str()),
                ])
                .output()
                .expect("GRAIN_GROUP_HOST has target/debug/atgrp built");
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            if out.status.success() {
                return text;
            }
            let said = format!("{text}{}", String::from_utf8_lossy(&out.stderr));
            let unanswered = said.contains("error sending request for url");
            assert!(unanswered && tried < TRIES, "atgrp {args:?}: {said}");
            std::thread::sleep(Duration::from_millis(500 * tried));
        }
        unreachable!("the last try answers or panics")
    }

    /// The host's method `nsid` as `who`, by service auth from their PDS:
    /// a procedure with `input`, or a query, its parameters after `?`.
    async fn host_call(&self, who: &Person, nsid: &str, input: Option<Value>) -> Value {
        let lxm = nsid.split('?').next().unwrap();
        let token = who
            .me
            .service_token(&self.ctx, HOST_DID, lxm, None)
            .await
            .unwrap();
        let url = format!("{}/xrpc/{nsid}", self.host);
        let req = match &input {
            Some(input) => self.http.post(url).json(input),
            None => self.http.get(url),
        };
        let res = req.bearer_auth(token).send().await.unwrap();
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{nsid}: {status} {body}");
        body
    }

    /// The procedure `nsid` with `input` at `who`'s PDS, as them.
    async fn pds_call(&self, who: &Person, nsid: &str, input: &Value) -> Value {
        let res = self
            .http
            .post(format!("{}/xrpc/{nsid}", net::net().pds))
            .bearer_auth(who.me.access_jwt())
            .json(input)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{nsid}: {status} {body}");
        body
    }

    /// `bytes`, a PNG, uploaded by `who`: the blob.
    async fn upload(&self, who: &Person, bytes: Vec<u8>) -> Value {
        self.upload_as(who, bytes, "image/png").await
    }

    /// `bytes` of type `mime`, uploaded by `who`: the blob.
    async fn upload_as(&self, who: &Person, bytes: Vec<u8>, mime: &str) -> Value {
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

    /// A group made by `admin`: its DID.
    fn group(&self, admin: &Person, name: &str, policy: &str) -> String {
        let handle = format!("{name}-{}.groups.test", &net::fresh_handle()[..6]);
        let made = self.atgrp(
            admin,
            &[
                "group",
                "create",
                &handle,
                "--display-name",
                name,
                "--description",
                "Rides out of town.",
                "--join-policy",
                policy,
            ],
        );
        let line = made.lines().find(|l| l.starts_with("group")).unwrap();
        line.split_whitespace().last().unwrap().to_string()
    }

    /// The group's members-only pool, made by its admin.
    fn pool(&self, admin: &Person, group: &str) -> String {
        self.atgrp(
            admin,
            &[
                "space",
                "create",
                group,
                "social.grain.group.pool",
                "--policy",
                POOL_POLICY,
                "--skey",
                "self",
            ],
        );
        grain::space::pool(group)
    }

    /// The group's forum, as redth.at makes it, made by its admin: its
    /// members reading and writing it, and anyone reading it where
    /// `public`, as a public circle's.
    fn forum(&self, admin: &Person, group: &str, public: bool) -> String {
        let policy = match public {
            true => r#"{"grants":[{"role":"member","read":true,"write":true}],"publicRead":true}"#,
            false => POOL_POLICY,
        };
        let kind = grain::space::FORUM;
        let made = [
            "space", "create", group, kind, "--policy", policy, "--skey", "self",
        ];
        self.atgrp(admin, &made);
        grain::space::forum(group)
    }

    /// The group's declaration, from its repo at the host, into the index,
    /// as backfill would bring it: what putting it did.
    async fn declare(&self, group: &str) -> (String, Applied) {
        let url = format!(
            "{}/xrpc/com.atproto.repo.listRecords?repo={group}&collection=org.atgrp.declaration",
            self.host
        );
        let listed: Value = self
            .http
            .get(url)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let record = &listed["records"][0];
        let (uri, cid) = (
            record["uri"].as_str().unwrap(),
            record["cid"].as_str().unwrap(),
        );
        let applied = self.index.put(uri, cid, &record["value"]).unwrap();
        (uri.to_string(), applied)
    }

    /// The group's declaration into the index as Jetstream brings it, a
    /// live path, which wakes what reads new groups.
    async fn arrive(&self, group: &str) {
        let (uri, applied) = self.declare(group).await;
        self.index.kept(&uri, applied);
    }

    /// `admin` connects Grain to `group`, as the browser does: grain-serve
    /// sends it to the host with its request, the admin approves it there,
    /// and the host sends it back to grain-serve, which sends it on to the
    /// group's page.
    async fn connect(&self, admin: &Person, group: &str) {
        let to = self.try_connect(admin, group, true).await;
        let page = format!("{}/profile/{group}?connect=connected", self.served.base);
        assert_eq!(to, page);
    }

    /// A browser starts connecting Grain to `group`: the cookie marking
    /// it, and where grain-serve sends it, at the host.
    async fn start(&self, group: &str) -> (String, reqwest::Url) {
        self.start_at(&format!("/groups/connect?group={group}"))
            .await
    }

    /// A browser follows `path` at grain-serve to its group's host: the
    /// cookie marking it, and where grain-serve sends it.
    async fn start_at(&self, path: &str) -> (String, reqwest::Url) {
        let base = &self.served.base;
        let res = self.http.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(res.status(), 303, "{}", res.text().await.unwrap());
        let cookie = res.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_string();
        let to = res.headers()["location"].to_str().unwrap().to_string();
        assert!(to.starts_with(&self.host), "{to}");
        (cookie, reqwest::Url::parse(&to).unwrap())
    }

    /// The browser holding `cookie` sent back to grain-serve at `url`:
    /// where grain-serve sends it on.
    async fn back(&self, url: &str, cookie: &str) -> String {
        let res = self
            .http
            .get(url)
            .header("cookie", cookie)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let location = res.headers().get("location").cloned();
        assert_eq!(status, 303, "{}", res.text().await.unwrap());
        location.unwrap().to_str().unwrap().to_string()
    }

    /// `who` starts connecting Grain to `group` and, at the host, approves
    /// (`approve`) or declines: where grain-serve sends the browser after.
    async fn try_connect(&self, who: &Person, group: &str, approve: bool) -> String {
        let path = format!("/groups/connect?group={group}");
        self.approve_at(who, &path, group, approve).await
    }

    /// `who` follows `path` at grain-serve, a start of an approval as
    /// `group`, and at the host approves (`approve`) or declines: where
    /// grain-serve sends the browser after.
    async fn approve_at(&self, who: &Person, path: &str, group: &str, approve: bool) -> String {
        let base = &self.served.base;
        let (cookie, to) = self.start_at(path).await;
        let request = to.query_pairs().find(|(k, _)| k == "request_uri");
        let request = request.unwrap().1.to_string();
        let res = self.http.get(to).send().await.unwrap();
        assert!(res.status().is_redirection(), "to the console");
        let input = json!({"requestUri": request, "group": group});
        let nsid = match approve {
            true => "org.atgrp.internal.approveAuthorization",
            false => "org.atgrp.internal.declineAuthorization",
        };
        let answered = self.host_call(who, nsid, Some(input)).await;
        let back = answered["redirectUrl"].as_str().unwrap();
        assert!(back.starts_with(&format!("{base}/groups/connect/callback")));
        self.back(back, &cookie).await
    }

    /// Reads `group` from its spaces whole now, as the backstop does.
    async fn sync(&self, group: &str) {
        sync::group(&self.app, group).await.unwrap();
    }

    /// The host tells grain-serve of `update` to `space`, as it would one
    /// it registered for: its answer's status.
    async fn notice(&self, space: &str, update: Value) -> u16 {
        let groups = self.app.groups.as_deref().unwrap();
        let token = groups.spaces.token(space);
        let body = json!({"space": space, "token": token, "update": update});
        let path = "/xrpc/com.atproto.space.notifySpaceUpdate";
        self.served.post(path, &body).await.0
    }

    /// A gallery titled `title` of `who`'s in `pool`, with one photo of
    /// `blob`, written at once: its URI.
    async fn pool_gallery(&self, who: &Person, pool: &str, title: &str, blob: Value) -> String {
        let (photo, item, gallery) = (grain::keys::tid(), grain::keys::tid(), grain::keys::tid());
        let did = who.account.did.as_str();
        let gallery_uri = format!("at://{did}/social.grain.gallery/{gallery}");
        let photo_uri = format!("at://{did}/social.grain.photo/{photo}");
        let writes = [
            (
                "social.grain.photo",
                photo,
                json!({"photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW}),
            ),
            (
                "social.grain.gallery",
                gallery,
                json!({"title": title, "createdAt": NOW}),
            ),
            (
                "social.grain.gallery.item",
                item,
                json!({"gallery": gallery_uri, "item": photo_uri, "position": 0, "createdAt": NOW}),
            ),
        ];
        self.write_pool_all(who, pool, writes).await;
        gallery_uri
    }

    /// Grain's session as `group`, as `change` leaves it, kept in place of
    /// the one it keeps.
    fn change_session(&self, group: &str, change: impl FnOnce(&mut Session)) {
        let mut kept = self.index.group_session(group).unwrap().unwrap();
        change(&mut kept.session);
        let member = kept.member.as_deref();
        self.index
            .connect_group(&kept.session, &kept.scope, member)
            .unwrap();
    }

    /// A record of `who`'s, written into the index as Jetstream would
    /// bring it.
    fn put(&self, who: &Person, collection: &str, rkey: &str, mut record: Value) -> String {
        let uri = format!("at://{}/{collection}/{rkey}", who.account.did);
        record["$type"] = collection.into();
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        self.index.put(&uri, &cid, &record).unwrap();
        uri
    }

    /// A service token for `path`'s method at grain-serve, as `who`:
    /// minted at their PDS, and used again for the same method while it
    /// has most of its minute left, as every PDS call waits on the PDS
    /// all the tests running share.
    async fn token(&self, who: &Person, path: &str) -> String {
        let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
        let key = (who.account.did.clone(), nsid.to_string());
        let kept = self.tokens.lock().unwrap().get(&key).cloned();
        if let Some((at, token)) = kept
            && at.elapsed() < Duration::from_secs(30)
        {
            return token;
        }
        let token = who
            .me
            .service_token(&self.ctx, SERVE, nsid, None)
            .await
            .unwrap();
        let minted = (Instant::now(), token.clone());
        self.tokens.lock().unwrap().insert(key, minted);
        token
    }

    /// The query `path` as `who`, or signed out.
    async fn get(&self, who: Option<&Person>, path: &str) -> (u16, Value) {
        match who {
            Some(who) => {
                let token = self.token(who, path).await;
                self.served.get_with(path, &format!("Bearer {token}")).await
            }
            None => self.served.get(path).await,
        }
    }

    /// The procedure `path` with `body` as `who`.
    async fn post(&self, who: &Person, path: &str, body: Value) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.post_as(path, &token, &body).await
    }

    /// `who`'s notifications, the latest first.
    async fn notified(&self, who: &Person) -> Value {
        let (status, out) = self.get(Some(who), NOTIFICATIONS).await;
        assert_eq!(status, 200, "{out}");
        out["notifications"].clone()
    }

    /// `who` writes `record` of `collection` into `pool` at their PDS.
    async fn write_pool(
        &self,
        who: &Person,
        pool: &str,
        collection: &str,
        rkey: &str,
        mut record: Value,
    ) {
        record["$type"] = collection.into();
        let did = who.account.did.as_str();
        let input = json!({"repo": did, "space": pool, "collection": collection, "rkey": rkey, "record": record});
        self.pds_call(who, "com.atproto.space.putRecord", &input)
            .await;
    }

    /// `who` writes each of `writes`, `(collection, rkey, record)`, into
    /// `pool` at their PDS in one `applyWrites`, as HUD writes a gallery
    /// with its photos there.
    async fn write_pool_all(
        &self,
        who: &Person,
        pool: &str,
        writes: impl IntoIterator<Item = (&str, String, Value)>,
    ) {
        let writes: Vec<Value> = writes
            .into_iter()
            .map(|(collection, rkey, mut record)| {
                record["$type"] = collection.into();
                json!({"$type": "com.atproto.space.applyWrites#create",
                    "collection": collection, "rkey": rkey, "value": record})
            })
            .collect();
        let did = who.account.did.as_str();
        let input = json!({"repo": did, "space": pool, "writes": writes});
        self.pds_call(who, "com.atproto.space.applyWrites", &input)
            .await;
    }

    /// The titles of the galleries in `group`'s pool, as `who` sees them.
    async fn pool_titles(&self, who: &Person, group: &str) -> Vec<String> {
        let path = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
        let (_, feed) = self.get(Some(who), &path).await;
        let items = feed["items"].as_array().cloned().unwrap_or_default();
        items
            .iter()
            .filter_map(|i| i["title"].as_str().map(str::to_string))
            .collect()
    }
}

/// `v`, an AT URI, as a query parameter.
fn q(v: &str) -> String {
    v.replace(':', "%3A").replace('/', "%2F")
}

/// A tiny PNG: one red pixel.
fn png() -> Vec<u8> {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

fn handles(list: &Value) -> Vec<&str> {
    let items = list.as_array().unwrap();
    items.iter().map(|m| m["did"].as_str().unwrap()).collect()
}

const NOW: &str = "2026-11-25T12:00:00.000Z";

#[tokio::test]
async fn a_members_only_group_is_read_through_the_session_its_admin_gave() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, bob, carol, dave) = tokio::join!(w.person(), w.person(), w.person(), w.person());
    let group = w.group(&alice, "rainshadow", "approval");
    for (n, (title, text)) in [
        ("Ride ready", "Lights after dusk."),
        ("Respect closures", "Turn around."),
    ]
    .iter()
    .enumerate()
    {
        let order = (n + 1).to_string();
        w.atgrp(
            &alice,
            &[
                "rule", "set", &group, "--title", title, "--text", text, "--order", &order,
            ],
        );
    }
    let pool = w.pool(&alice, &group);
    let join = json!({"group": group});
    w.host_call(&carol, "org.atgrp.requestJoin", Some(join.clone()))
        .await;
    w.atgrp(
        &alice,
        &["member", "assign", &group, &carol.account.did, "member"],
    );
    let asked = json!({"group": group, "message": "New in town."});
    w.host_call(&dave, "org.atgrp.requestJoin", Some(asked))
        .await;
    w.atgrp(
        &alice,
        &[
            "invite",
            "send",
            &group,
            &bob.account.handle,
            "--message",
            "Come ride.",
        ],
    );
    // A gallery of carol's in the pool before Grain is connected, its
    // photo's camera details with it, as New gallery's Post to writes
    // them, at her PDS.
    let blob = w.upload(&carol, png()).await;
    let (photo, item, gallery) = (grain::keys::tid(), grain::keys::tid(), grain::keys::tid());
    let exif = grain::keys::tid();
    let did = carol.account.did.as_str();
    let gallery_uri = format!("at://{did}/social.grain.gallery/{gallery}");
    let photo_uri = format!("at://{did}/social.grain.photo/{photo}");
    let writes = [
        (
            "social.grain.photo",
            photo,
            json!({"photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW}),
        ),
        (
            "social.grain.photo.exif",
            exif,
            json!({"photo": photo_uri, "make": "Fujifilm", "model": "X100V", "createdAt": NOW}),
        ),
        (
            "social.grain.gallery",
            gallery,
            json!({"title": "Ferry day", "createdAt": NOW}),
        ),
        (
            "social.grain.gallery.item",
            item,
            json!({"gallery": gallery_uri, "item": photo_uri, "position": 0, "createdAt": NOW}),
        ),
    ];
    w.write_pool_all(&carol, &pool, writes).await;
    w.declare(&group).await;

    // Not connected: its profile alone, as anyone may read it; its rules
    // are in its members space, which Grain reads only once connected.
    w.sync(&group).await;
    let path = format!("{PROFILE}?actor={group}");
    let (status, out) = w.get(Some(&alice), &path).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["group"]["galleries"], "none", "{out}");
    assert_eq!(out["group"]["rules"], json!([]), "{out}");
    // Grain knows no roster to tell its admins by: anyone signed in may
    // start connecting it, as only its admins finish it.
    let connect = format!("{}/groups/connect?group={group}", w.served.base);
    assert_eq!(out["group"]["viewer"]["connectUrl"], connect.as_str());
    // One who declines at the host is sent back to the group's page told
    // so, and Grain is no more connected than before.
    let refused = w.try_connect(&carol, &group, false).await;
    let told = format!("{}/profile/{group}?connect=refused", w.served.base);
    assert_eq!(refused, told);
    assert!(w.index.group_session(&group).unwrap().is_none());
    // A member the host lets approve, but whose roles don't configure the
    // group, is refused by Grain: it keeps nothing, and revokes the
    // session at the host.
    let refused = w.try_connect(&carol, &group, true).await;
    assert_eq!(refused, told);
    assert!(w.index.group_session(&group).unwrap().is_none());
    let tokens = format!("org.atgrp.internal.listGroupTokens?group={group}");
    let listed = w.host_call(&alice, &tokens, None).await;
    let ours = listed["sessions"].as_array().unwrap().iter();
    let ours = ours.filter(|s| {
        s["clientId"]
            .as_str()
            .is_some_and(|c| c.starts_with(&w.served.base))
    });
    assert_eq!(ours.count(), 0, "revoked at the host: {listed}");

    // Its admin connects Grain, which reads it at once.
    w.connect(&alice, &group).await;
    let kept = w.index.group_session(&group).unwrap().unwrap();
    assert_eq!(kept.session.did, group);
    assert_eq!(kept.member.as_deref(), Some(alice.account.did.as_str()));
    for scope in [
        "space:org.atgrp.meta?action=read",
        "space:org.atgrp.members?action=read",
        "space:social.grain.group.pool?action=read",
        "rpc:org.atgrp.listJoinRequests?aud=*",
    ] {
        assert!(kept.scope.split(' ').any(|s| s == scope), "{}", kept.scope);
    }

    // Signed out: its profile, how it is joined and kept, and none of its
    // rules, which are its members' to read.
    let (status, out) = w.get(None, &path).await;
    assert_eq!(status, 200, "{out}");
    let g = &out["group"];
    assert_eq!(g["did"], group.as_str());
    assert_eq!(g["displayName"], "rainshadow");
    assert_eq!(g["joinPolicy"], "request");
    assert_eq!(g["galleries"], "members");
    assert_eq!(g["rules"], json!([]), "{g}");
    assert!(
        g.get("memberCount").is_none() && g.get("viewer").is_none(),
        "{g}"
    );

    // Its admin: the roster, and how many asked, as the session's rpc:
    // scope lists them.
    let (_, out) = w.get(Some(&alice), &path).await;
    let g = &out["group"];
    assert_eq!(g["viewer"]["member"], true, "{g}");
    assert!(g["viewer"]["role"].is_string(), "{g}");
    assert_eq!(g["rules"][0]["title"], "Ride ready", "{g}");
    assert_eq!(g["rules"].as_array().unwrap().len(), 2, "{g}");
    assert_eq!(g["requestCount"], 1, "{g}");
    assert_eq!(g["memberCount"], 2, "{g}");
    let manage = format!("https://{}", g["handle"].as_str().unwrap());
    assert_eq!(g["viewer"]["manageUrl"], manage.as_str(), "{g}");
    assert!(g["viewer"].get("connectUrl").is_none(), "{g}");
    let members_path = format!("{MEMBERS}?group={group}");
    let (status, members) = w.get(Some(&alice), &members_path).await;
    assert_eq!(status, 200, "{members}");
    assert_eq!(handles(&members["admins"]), [alice.account.did.as_str()]);
    assert_eq!(handles(&members["members"]), [carol.account.did.as_str()]);
    assert_eq!(handles(&members["requests"]), [dave.account.did.as_str()]);
    assert_eq!(members["requests"][0]["message"], "New in town.");
    assert_eq!(members["counts"]["requests"], 1);
    assert_eq!(members["viewer"]["manageUrl"], manage.as_str());
    assert!(members["admins"][0].get("viewer").is_none(), "{members}");

    // A member: the roster, no requests.
    let (_, members) = w.get(Some(&carol), &members_path).await;
    assert_eq!(handles(&members["members"]), [carol.account.did.as_str()]);
    assert!(members.get("requests").is_none(), "{members}");
    let (_, out) = w.get(Some(&carol), &path).await;
    assert_eq!(out["group"]["viewer"]["canPost"], true, "{out}");
    assert!(out["group"].get("requestCount").is_none(), "{out}");
    assert!(out["group"]["viewer"].get("manageUrl").is_none(), "{out}");

    // One who asked: where they stand, and nothing of its roster.
    let (_, out) = w.get(Some(&dave), &path).await;
    assert_eq!(out["group"]["viewer"]["pending"], true, "{out}");
    assert!(out["group"].get("members").is_none(), "{out}");
    assert_eq!(out["group"]["rules"], json!([]), "{out}");

    // Its rules, numbered, to a member, each named in its members space;
    // none to anyone else.
    let (status, rules) = w.get(Some(&carol), &format!("{RULES}?group={group}")).await;
    assert_eq!(status, 200, "{rules}");
    assert_eq!(rules["rules"][1]["position"], 2);
    assert_eq!(rules["rules"][1]["title"], "Respect closures");
    let uri = rules["rules"][1]["uri"].as_str().unwrap();
    let named = atproto::space::SpaceRecordUri::parse(uri).unwrap();
    assert_eq!(named.space.to_string(), grain::space::members(&group));
    assert_eq!(named.collection, "org.atgrp.rule");
    for outsider in [None, Some(&dave)] {
        let (status, rules) = w.get(outsider, &format!("{RULES}?group={group}")).await;
        assert_eq!((status, &rules["rules"]), (200, &json!([])), "{rules}");
    }
    let (status, refused) = w.get(None, &format!("{RULES}?group=did:plc:nogroup")).await;
    assert_eq!((status, refused["error"].as_str()), (400, Some("NotFound")));

    // Browsing, and a new gallery's Post to.
    let (_, listed) = w.get(None, LIST).await;
    assert!(
        handles(&listed["groups"]).contains(&group.as_str()),
        "{listed}"
    );
    let theirs = format!("{LIST}?member={}", carol.account.did);
    let (_, theirs) = w.get(Some(&carol), &theirs).await;
    assert_eq!(handles(&theirs["groups"]), [group.as_str()]);

    // Carol's gallery, read at her PDS: to members, in the group's feed and
    // on its page, its picture at a URL signed for a while, drawn from her
    // PDS; to anyone else, nothing.
    let feed_path = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let (status, feed) = w.get(Some(&carol), &feed_path).await;
    assert_eq!(status, 200, "{feed}");
    let items = feed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{feed}");
    assert_eq!(items[0]["uri"], gallery_uri.as_str());
    assert_eq!(items[0]["title"], "Ferry day");
    let thumb = items[0]["items"][0]["thumb"].as_str().unwrap().to_string();
    let res = w.http.get(&thumb).send().await.unwrap();
    assert_eq!(res.status(), 200, "{thumb}");
    assert_eq!(res.headers()["content-type"], "image/png");
    assert_eq!(res.bytes().await.unwrap().to_vec(), png());
    let tampered = thumb.replacen('?', "x?", 1);
    let res = w.http.get(tampered).send().await.unwrap();
    assert_eq!(res.status(), 404, "a URL not signed so");
    let (_, out) = w.get(Some(&dave), &feed_path).await;
    assert_eq!(out["items"], json!([]), "{out}");
    let (_, out) = w.get(None, &feed_path).await;
    assert_eq!(out["items"], json!([]), "{out}");

    let gallery_path = format!("{GALLERY}?gallery={}", q(&gallery_uri));
    let (status, page) = w.get(Some(&alice), &gallery_path).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["gallery"]["inGroup"]["did"], group.as_str(), "{page}");
    let (status, _) = w.get(Some(&dave), &gallery_path).await;
    assert_ne!(status, 200, "not to one outside it");

    // A members-only pool's size is its members' to know: anyone else is
    // told of none, a members-only group's public galleries too.
    let (_, out) = w.get(None, &path).await;
    assert_eq!(out["galleryCount"], 0, "{out}");
    let (_, out) = w.get(Some(&carol), &path).await;
    assert_eq!(out["galleryCount"], 1, "{out}");

    // The Groups feed: carol's gallery, with its group, to its members.
    let groups = format!("{FEED}?feed={}", q(GROUPS_FEED));
    let (status, feed) = w.get(Some(&alice), &groups).await;
    assert_eq!(status, 200, "{feed}");
    assert_eq!(feed["items"][0]["uri"], gallery_uri.as_str(), "{feed}");
    assert_eq!(feed["items"][0]["inGroup"]["did"], group.as_str(), "{feed}");
    let (_, feed) = w.get(Some(&dave), &groups).await;
    assert_eq!(feed["items"], json!([]), "{feed}");
    // Muted by carol, the group leaves her Groups feed, not its page.
    let (status, _) = w.post(&carol, MUTE_GROUP, json!({"group": group})).await;
    assert_eq!(status, 200);
    let (_, feed) = w.get(Some(&carol), &groups).await;
    assert_eq!(feed["items"], json!([]), "{feed}");

    // Carol's next gallery is heard of from the host, with no read but
    // what its notice sets off.
    let next = grain::keys::tid();
    let record = json!({"title": "Night loop", "createdAt": "2026-11-25T13:00:00.000Z"});
    w.write_pool(&carol, &pool, "social.grain.gallery", &next, record)
        .await;
    eventually("carol's new gallery, by its notice", async || {
        w.pool_titles(&alice, &group)
            .await
            .contains(&"Night loop".to_string())
    })
    .await;

    // Bob dismisses his invite in Grain: kept among his preferences, and
    // told on the group's profile, the invite itself left with the group.
    let dismiss = json!({"group": group});
    for _ in 0..2 {
        let (status, out) = w.post(&bob, DISMISS_INVITE, dismiss.clone()).await;
        assert_eq!(status, 200, "{out}");
    }
    let (_, prefs) = w.get(Some(&bob), PREFERENCES).await;
    let dismissed = json!({
        "$type": "social.grain.actor.defs#dismissedInvitesPref",
        "items": [{"group": group}],
    });
    assert_eq!(prefs["preferences"], json!([dismissed]), "{prefs}");
    let (_, out) = w.get(Some(&bob), &path).await;
    assert_eq!(out["group"]["viewer"]["inviteDismissed"], true, "{out}");
    let (_, out) = w.get(Some(&dave), &path).await;
    assert!(out["group"]["viewer"].get("inviteDismissed").is_none());
    let (status, _) = w
        .post(&bob, DISMISS_INVITE, json!({"group": "rainshadow"}))
        .await;
    assert_eq!(status, 400);

    // Let in: dave, who asked, by its admin; bob, invited, by taking the
    // invite up. Each hears so once, from the group, as the members
    // space's notice brings it; carol, in before Grain first read it,
    // hears nothing.
    w.atgrp(
        &alice,
        &["member", "assign", &group, &dave.account.did, "member"],
    );
    w.host_call(&bob, "org.atgrp.requestJoin", Some(join)).await;
    for who in [&dave, &bob] {
        eventually("a group-admitted notice", async || {
            w.notified(who)
                .await
                .as_array()
                .is_some_and(|n| !n.is_empty())
        })
        .await;
    }
    w.sync(&group).await;
    for who in [&dave, &bob] {
        let notified = w.notified(who).await;
        assert_eq!(notified.as_array().unwrap().len(), 1, "{notified}");
        let n = &notified[0];
        assert_eq!(n["reason"], "group-admitted", "{n}");
        assert_eq!(n["author"]["did"], group.as_str(), "{n}");
        assert_eq!(n["author"]["displayName"], "rainshadow", "{n}");
        assert_eq!(n["group"]["did"], group.as_str(), "{n}");
    }
    assert_eq!(w.notified(&carol).await, json!([]));
    let (_, out) = w.get(Some(&alice), &path).await;
    assert_eq!(out["group"]["requestCount"], 0, "{out}");
}

#[tokio::test]
async fn credentials_are_renewed_before_they_lapse_and_a_revoke_disconnects() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol) = (w.person().await, w.person().await);
    let group = w.group(&alice, "gravel", "approval");
    let pool = w.pool(&alice, &group);
    w.host_call(
        &carol,
        "org.atgrp.requestJoin",
        Some(json!({"group": group})),
    )
    .await;
    w.atgrp(
        &alice,
        &["member", "assign", &group, &carol.account.did, "member"],
    );
    w.declare(&group).await;
    w.connect(&alice, &group).await;
    let groups = w.app.groups.clone().unwrap();

    // Renewed: a credential that would lapse within the hour is bought
    // again, its registration with it, and notices keep coming.
    let before = groups.credential_expires(&pool).unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    sync::renew(&w.app, 60 * 60).await;
    let after = groups.credential_expires(&pool).unwrap();
    assert!(after > before, "{before} then {after}");
    // One that lasts past the window is kept.
    sync::renew(&w.app, RENEW_WITHIN).await;
    assert_eq!(groups.credential_expires(&pool), Some(after));
    let rkey = grain::keys::tid();
    let record = json!({"title": "Washboard", "createdAt": NOW});
    w.write_pool(&carol, &pool, "social.grain.gallery", &rkey, record)
        .await;
    eventually("carol's gallery, after the renewal", async || {
        w.pool_titles(&carol, &group).await == ["Washboard"]
    })
    .await;
    let (_, feed) = w
        .get(
            Some(&carol),
            &format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED)),
        )
        .await;
    let thumbless = feed["items"][0]["uri"].as_str().unwrap().to_string();

    // Revoked at the host, as the console's Apps page does: the next read
    // of the group finds it ended, and reads it again, not connected.
    let tokens = format!("org.atgrp.internal.listGroupTokens?group={group}");
    let listed = w.host_call(&alice, &tokens, None).await;
    let ours = listed["sessions"].as_array().unwrap();
    let ours: Vec<&Value> = ours
        .iter()
        .filter(|s| {
            s["clientId"]
                .as_str()
                .is_some_and(|c| c.starts_with(&w.served.base))
        })
        .collect();
    assert_eq!(ours.len(), 1, "{listed}");
    let revoke = json!({"group": group, "tokenId": ours[0]["tokenId"]});
    w.host_call(&alice, "org.atgrp.internal.revokeGroupToken", Some(revoke))
        .await;
    w.sync(&group).await;
    assert!(w.index.group_session(&group).unwrap().is_none());
    assert_eq!(groups.credential_expires(&pool), None);
    let (_, out) = w
        .get(Some(&alice), &format!("{PROFILE}?actor={group}"))
        .await;
    assert_eq!(out["group"]["galleries"], "none", "{out}");
    assert_eq!(out["group"]["displayName"], "gravel", "its profile stays");
    let connect = format!("{}/groups/connect?group={group}", w.served.base);
    assert_eq!(
        out["group"]["viewer"]["connectUrl"],
        connect.as_str(),
        "{out}"
    );
    assert!(w.pool_titles(&carol, &group).await.is_empty());
    let (status, _) = w
        .get(
            Some(&carol),
            &format!("{GALLERY}?gallery={}", q(&thumbless)),
        )
        .await;
    assert_ne!(status, 200, "nothing of its pool is kept");
    // A write now is not heard of, nor read.
    let rkey = grain::keys::tid();
    let record = json!({"title": "Unheard", "createdAt": NOW});
    w.write_pool(&carol, &pool, "social.grain.gallery", &rkey, record)
        .await;
    w.sync(&group).await;
    assert!(w.pool_titles(&carol, &group).await.is_empty());
}

#[tokio::test]
async fn a_public_group_holds_its_members_submissions_until_it_takes_one_down() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (bob, alice, dave) = (w.person().await, w.person().await, w.person().await);
    let group = w.group(&bob, "desert", "open");
    w.host_call(
        &alice,
        "org.atgrp.requestJoin",
        Some(json!({"group": group})),
    )
    .await;
    w.declare(&group).await;
    w.connect(&bob, &group).await;
    // A notice of a members-only pool, or of a forum on redth.at, neither
    // of which it keeps, reads nothing.
    let pool = grain::space::pool(&group);
    let write = json!({"$type": "com.atproto.space.defs#repoWrite", "repo": alice.account.did,
        "repoRev": grain::keys::tid(), "data": {"$bytes": "AAAA"}, "spaceRev": grain::keys::tid()});
    assert_eq!(w.notice(&pool, write.clone()).await, 200);
    let forum = grain::space::forum(&group);
    assert_eq!(w.notice(&forum, write).await, 200);

    // A member's gallery and their submission of it; and one by somebody
    // outside the group, which it does not hold.
    let mut submissions = Vec::new();
    for who in [&alice, &dave] {
        let rkey = grain::keys::tid();
        let gallery = w.put(
            who,
            "social.grain.gallery",
            &rkey,
            json!({"title": "Washes", "createdAt": NOW}),
        );
        let blob = json!({"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}, "mimeType": "image/jpeg", "size": 1});
        let photo = json!({"photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW});
        let photo = w.put(who, "social.grain.photo", &rkey, photo);
        let item = json!({"gallery": gallery, "item": photo, "position": 0, "createdAt": NOW});
        w.put(who, "social.grain.gallery.item", &rkey, item);
        let record = json!({"group": group, "gallery": gallery, "createdAt": NOW});
        let submission = w.put(who, "social.grain.group.submission", &rkey, record);
        submissions.push((gallery, submission));
    }

    let (_, out) = w.get(None, &format!("{PROFILE}?actor={group}")).await;
    assert_eq!(out["group"]["galleries"], "public", "{out}");
    assert_eq!(out["group"]["joinPolicy"], "open", "{out}");
    let path = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let (status, feed) = w.get(None, &path).await;
    assert_eq!(status, 200, "{feed}");
    let uris: Vec<&str> = feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["uri"].as_str().unwrap())
        .collect();
    assert_eq!(uris, [submissions[0].0.as_str()], "{feed}");
    assert!(
        feed["items"][0].get("inGroup").is_none(),
        "not on the group's own page"
    );
    // The Groups feed: the galleries of the groups the viewer is in.
    let path = format!("{FEED}?feed={}", q(GROUPS_FEED));
    let (_, feed) = w.get(Some(&bob), &path).await;
    assert_eq!(feed["items"][0]["uri"], submissions[0].0.as_str(), "{feed}");
    assert_eq!(feed["items"][0]["inGroup"]["did"], group.as_str(), "{feed}");
    let (_, feed) = w.get(Some(&dave), &path).await;
    assert_eq!(feed["items"], json!([]), "{feed}");

    let path = format!("{GALLERY}?gallery={}", q(&submissions[0].0));
    let (status, page) = w.get(Some(&alice), &path).await;
    assert_eq!(status, 200, "{page}");
    let in_group = &page["gallery"]["inGroup"];
    assert_eq!(in_group["did"], group.as_str(), "{page}");
    assert_eq!(in_group["submission"], submissions[0].1.as_str());
    assert_eq!(in_group["viewer"]["member"], true);
    let (_, page) = w
        .get(None, &format!("{GALLERY}?gallery={}", q(&submissions[1].0)))
        .await;
    assert!(page["gallery"].get("inGroup").is_none(), "{page}");

    // Muted by bob, the group's galleries leave his feeds, not its page
    // nor anyone else's feeds; unmuted as any account is, they are back.
    let (status, out) = w.post(&bob, MUTE_GROUP, json!({"group": group})).await;
    assert_eq!((status, out), (200, json!({})));
    let recent = format!("{FEED}?feed={}", q(RECENT_FEED));
    let (_, feed) = w
        .get(Some(&bob), &format!("{FEED}?feed={}", q(GROUPS_FEED)))
        .await;
    assert_eq!(feed["items"], json!([]), "{feed}");
    let (_, feed) = w.get(Some(&bob), &recent).await;
    assert!(!feed.to_string().contains(&submissions[0].0), "{feed}");
    let (_, feed) = w.get(Some(&dave), &recent).await;
    assert!(feed.to_string().contains(&submissions[0].0), "{feed}");
    let own = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let (_, feed) = w.get(Some(&bob), &own).await;
    assert_eq!(feed["items"][0]["uri"], submissions[0].0.as_str(), "{feed}");
    let unmute = "/xrpc/social.grain.graph.unmuteActor";
    let (status, _) = w.post(&bob, unmute, json!({"actor": group})).await;
    assert_eq!(status, 200);
    let (_, feed) = w.get(Some(&bob), &recent).await;
    assert!(feed.to_string().contains(&submissions[0].0), "{feed}");
    // Only a group the index keeps is muted so.
    let (status, out) = w
        .post(&bob, MUTE_GROUP, json!({"group": dave.account.did}))
        .await;
    assert_eq!((status, out["error"].as_str()), (400, Some("NotFound")));

    // Its admin labels the gallery !takedown, as the console does: the
    // label's notice brings it, the group no longer holds it, and tells
    // its author so, once.
    w.atgrp(
        &bob,
        &["mod", "label", &group, &submissions[0].0, "!takedown"],
    );
    eventually("the takedown, by its notice", async || {
        let (_, feed) = w.get(None, &own).await;
        feed["items"] == json!([])
    })
    .await;
    w.sync(&group).await;
    let (_, page) = w.get(None, &path).await;
    assert!(page["gallery"].get("inGroup").is_none(), "{page}");
    let notified = w.notified(&alice).await;
    assert_eq!(notified.as_array().unwrap().len(), 1, "{notified}");
    let n = &notified[0];
    assert_eq!(n["reason"], "group-removed", "{n}");
    assert_eq!(n["author"]["did"], group.as_str(), "{n}");
    assert_eq!(n["author"]["displayName"], "desert", "{n}");
    assert_eq!(n["group"]["did"], group.as_str(), "{n}");
    assert_eq!(n["galleryUri"], submissions[0].0.as_str(), "{n}");
    assert_eq!(n["galleryTitle"], "Washes", "{n}");
    assert_eq!(
        w.notified(&dave).await,
        json!([]),
        "not of another's gallery"
    );
}

#[tokio::test]
async fn an_admin_makes_a_public_groups_galleries_members_only() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol, dave) = (w.person().await, w.person().await, w.person().await);
    let group = w.group(&alice, "dunes", "open");
    // A steward configures the group but may make no spaces.
    let admin_set = "include:org.atgrp.authManageAdmin";
    let steward = [
        "role",
        "set",
        &group,
        "steward",
        "--display-name",
        "Steward",
    ];
    w.atgrp(
        &alice,
        &[&steward[..], &["--permissions", admin_set]].concat(),
    );
    for who in [&carol, &dave] {
        let join = json!({"group": group});
        w.host_call(who, "org.atgrp.requestJoin", Some(join)).await;
    }
    let carols = carol.account.did.as_str();
    w.atgrp(
        &alice,
        &["member", "assign", &group, carols, "member,steward"],
    );
    w.declare(&group).await;
    w.connect(&alice, &group).await;

    // Its galleries are public: those who configure it may make them
    // members-only, nobody else.
    let profile = format!("{PROFILE}?actor={group}");
    let members_only = format!("/groups/connect?group={group}&galleries=members");
    for who in [&alice, &carol] {
        let (_, out) = w.get(Some(who), &profile).await;
        assert_eq!(out["group"]["galleries"], "public", "{out}");
        let url = format!("{}{members_only}", w.served.base);
        assert_eq!(out["group"]["viewer"]["membersOnlyUrl"], url.as_str());
    }
    let (_, out) = w.get(Some(&dave), &profile).await;
    assert!(
        out["group"]["viewer"].get("membersOnlyUrl").is_none(),
        "{out}"
    );

    // Carol approves, but the host makes no pool for her: the group is as
    // it was, still read through the session Alice gave.
    let kept = w.index.group_session(&group).unwrap().unwrap();
    let back = w.approve_at(&carol, &members_only, &group, true).await;
    let page = format!("{}/profile/{group}", w.served.base);
    assert_eq!(back, format!("{page}?connect=pool-refused"));
    let now = w.index.group_session(&group).unwrap().unwrap();
    assert_eq!(now.session.access_jwt(), kept.session.access_jwt());
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "public", "{out}");

    // Alice's approval makes the pool and reads it at once, through the
    // session she gave for it, which takes the place of the one before.
    let back = w.approve_at(&alice, &members_only, &group, true).await;
    assert_eq!(back, format!("{page}?connect=members-only"));
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "members", "{out}");
    assert!(
        out["group"]["viewer"].get("membersOnlyUrl").is_none(),
        "{out}"
    );
    let tokens = format!("org.atgrp.internal.listGroupTokens?group={group}");
    let listed = w.host_call(&alice, &tokens, None).await;
    let ours: Vec<&Value> = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| {
            s["clientId"]
                .as_str()
                .is_some_and(|c| c.starts_with(&w.served.base))
        })
        .collect();
    assert_eq!(ours.len(), 1, "the one before ended: {listed}");
    let scope = ours[0]["scope"].as_str().unwrap();
    assert!(
        scope.contains("social.grain.group.pool?manage=create"),
        "{scope}"
    );

    // Made again, the pool the host has is the one wanted.
    let back = w.approve_at(&alice, &members_only, &group, true).await;
    assert_eq!(back, format!("{page}?connect=members-only"));

    // A gallery of Carol's in it, which anyone else sees none of.
    let pool = grain::space::pool(&group);
    let blob = w.upload(&carol, png()).await;
    w.pool_gallery(&carol, &pool, "Ridgeline", blob).await;
    let feed = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let seen = async |who: Option<&Person>| {
        let (_, out) = w.get(who, &feed).await;
        let items = out["items"].as_array().cloned().unwrap_or_default();
        items
            .iter()
            .filter_map(|i| i["title"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    eventually("carol's gallery, by the pool's notice", async || {
        seen(Some(&carol)).await == ["Ridgeline"]
    })
    .await;
    assert_eq!(seen(None).await, Vec::<String>::new());

    // Once it has its pool, those who configure it set whether anyone
    // reads it, its policy's publicRead, at once, with no trip to its
    // host: public, the whole pool is anyone's, Carol's gallery with it.
    let (_, out) = w.get(Some(&carol), &profile).await;
    assert_eq!(out["group"]["viewer"]["canSetGalleryMode"], true, "{out}");
    let (_, out) = w.get(Some(&dave), &profile).await;
    assert!(out["group"]["viewer"].get("canSetGalleryMode").is_none());
    let set = |mode: &str| json!({"group": group, "mode": mode});
    let (status, out) = w.post(&dave, SET_GALLERY_MODE, set("public")).await;
    assert_eq!((status, &out["error"]), (403, &json!("Forbidden")), "{out}");
    let (status, out) = w.post(&carol, SET_GALLERY_MODE, set("public")).await;
    assert_eq!((status, out), (200, json!({"mode": "public"})));
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "public", "{out}");
    assert!(out["group"]["viewer"].get("membersOnlyUrl").is_none());
    assert_eq!(seen(None).await, ["Ridgeline"]);
    // Its host holds the policy, not Grain: read whole again, it is as
    // set, the pool read as the group all along.
    w.sync(&group).await;
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "public", "{out}");
    assert_eq!(w.index.heard_pool(&group).unwrap(), Some(pool));
    // Its galleries made members-only at its host again, they are its
    // members' alone again.
    let back = w.approve_at(&alice, &members_only, &group, true).await;
    assert_eq!(back, format!("{page}?connect=members-only"));
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "members", "{out}");
    assert_eq!(seen(None).await, Vec::<String>::new());
    let (status, _) = w.post(&alice, SET_GALLERY_MODE, set("public")).await;
    assert_eq!(status, 200);
    let (status, _) = w.post(&alice, SET_GALLERY_MODE, set("members")).await;
    assert_eq!(status, 200);
    let (_, out) = w.get(Some(&alice), &profile).await;
    assert_eq!(out["group"]["galleries"], "members", "{out}");
    assert_eq!(seen(None).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_group_not_connected_shows_its_profile_alone() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (carol, dave) = (w.person().await, w.person().await);
    let group = w.group(&carol, "nightriders", "invite");
    w.atgrp(
        &carol,
        &[
            "rule",
            "set",
            &group,
            "--title",
            "Lights on",
            "--text",
            "Front and back.",
            "--order",
            "1",
        ],
    );
    w.declare(&group).await;
    w.sync(&group).await;

    let (status, out) = w
        .get(Some(&dave), &format!("{PROFILE}?actor={group}"))
        .await;
    assert_eq!(status, 200, "{out}");
    let g = &out["group"];
    assert_eq!(g["galleries"], "none", "{g}");
    assert_eq!(g["displayName"], "nightriders", "{g}");
    assert_eq!(g["joinPolicy"], "invite");
    assert_eq!(
        g["rules"],
        json!([]),
        "its rules are in its members space, which Grain reads once connected"
    );
    assert_eq!(g["viewer"]["member"], false);
    let (_, members) = w
        .get(Some(&carol), &format!("{MEMBERS}?group={group}"))
        .await;
    assert_eq!(
        members["admins"],
        json!([]),
        "Grain reads no roster it was not given"
    );
    let path = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let (_, feed) = w.get(None, &path).await;
    assert_eq!(feed["items"], json!([]));
    // Connecting a person, no group: tried at the PDS their document
    // names, which refuses Grain's request for a group's spaces.
    let res = w
        .http
        .get(format!(
            "{}/groups/connect?group={}",
            w.served.base, dave.account.did
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 502);

    // Switched off at its host, it is forgotten.
    w.atgrp(&carol, &["group", "deactivate", &group]);
    w.sync(&group).await;
    let (_, out) = w.get(None, &format!("{PROFILE}?actor={group}")).await;
    assert!(out.get("group").is_none(), "{out}");
}

#[tokio::test]
async fn the_only_admin_is_told_so_until_there_is_another() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol) = (w.person().await, w.person().await);
    let group = w.group(&alice, "gravel", "approval");
    w.host_call(
        &carol,
        "org.atgrp.requestJoin",
        Some(json!({"group": group})),
    )
    .await;
    w.atgrp(
        &alice,
        &["member", "assign", &group, &carol.account.did, "member"],
    );
    w.declare(&group).await;
    w.connect(&alice, &group).await;

    // As the group's profile and its roster say it to `who`.
    let (profile, members) = (
        format!("{PROFILE}?actor={group}"),
        format!("{MEMBERS}?group={group}"),
    );
    let last_admin = async |who: &Person| {
        let (_, out) = w.get(Some(who), &profile).await;
        let (_, roster) = w.get(Some(who), &members).await;
        (
            out["group"]["viewer"]["lastAdmin"].clone(),
            roster["viewer"]["lastAdmin"].clone(),
        )
    };
    // Alice runs it alone: she may neither step down nor leave.
    assert_eq!(last_admin(&alice).await, (json!(true), json!(true)));
    assert_eq!(last_admin(&carol).await, (json!(false), json!(false)));
    // With carol an admin too, neither is the last, as the members space's
    // notice brings it.
    w.atgrp(
        &alice,
        &[
            "member",
            "assign",
            &group,
            &carol.account.did,
            "member,admin",
        ],
    );
    eventually("carol an admin", async || {
        last_admin(&alice).await == (json!(false), json!(false))
    })
    .await;
    assert_eq!(last_admin(&carol).await, (json!(false), json!(false)));
}

#[tokio::test]
async fn a_standing_changed_at_the_host_shows_at_once_when_refreshed() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol, dave) = (w.person().await, w.person().await, w.person().await);
    let open = w.group(&alice, "commuters", "open");
    let asking = w.group(&alice, "racers", "approval");
    for group in [&open, &asking] {
        w.declare(group).await;
        w.connect(&alice, group).await;
    }
    // As the views do it: the host's method, then refreshStanding as
    // HUD's `call.then` calls it, then the group's profile again, with no
    // wait between for the host's notice.
    let at_host = async |who: &Person, nsid: &str, group: &str| -> (Value, Value) {
        w.host_call(who, nsid, Some(json!({"group": group}))).await;
        let (status, said) = w.post(who, REFRESH, json!({"group": group})).await;
        assert_eq!(status, 200, "{nsid}: {said}");
        let (_, out) = w.get(Some(who), &format!("{PROFILE}?actor={group}")).await;
        let viewer = &out["group"]["viewer"];
        let shown = json!({"member": viewer["member"], "pending": viewer["pending"]});
        (said, shown)
    };
    let standing = |member: bool, pending: bool| json!({"member": member, "pending": pending});

    // Joining an open group: a member at once.
    let (said, shown) = at_host(&carol, "org.atgrp.requestJoin", &open).await;
    assert_eq!(said, standing(true, false));
    assert_eq!(shown, said);
    // Asking to join one that approves: pending at once, then not.
    let (said, shown) = at_host(&dave, "org.atgrp.requestJoin", &asking).await;
    assert_eq!(said, standing(false, true));
    assert_eq!(shown, said);
    let (said, shown) = at_host(&dave, "org.atgrp.cancelJoinRequest", &asking).await;
    assert_eq!(said, standing(false, false));
    assert_eq!(shown, said);
    // Leaving: no member at once.
    let (said, shown) = at_host(&carol, "org.atgrp.leaveGroup", &open).await;
    assert_eq!(said, standing(false, false));
    assert_eq!(shown, said);
}

#[tokio::test]
async fn a_pool_is_read_member_by_member_as_its_notices_say() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol, dave) = tokio::join!(w.person(), w.person(), w.person());
    let group = w.group(&alice, "coast", "approval");
    // A role for the group's stewards, who let people in, invite them and
    // moderate, but configure nothing: shown beside them by its name.
    let permissions = [
        "space:org.atgrp.members?collection=org.atgrp.membership&action=create",
        "space:org.atgrp.inbox?collection=org.atgrp.invite",
        "rpc:org.atgrp.mod.querySubjects?aud=*",
        "rpc:org.atgrp.mod.querySubjectHistory?aud=*",
        "rpc:org.atgrp.mod.updateSubject?aud=*",
        "rpc:org.atgrp.listJoinRequests?aud=*",
    ]
    .join(",");
    w.atgrp(
        &alice,
        &[
            "role",
            "set",
            &group,
            "steward",
            "--display-name",
            "Steward",
            "--permissions",
            &permissions,
        ],
    );
    let pool = w.pool(&alice, &group);
    for who in [&carol, &dave] {
        let join = json!({"group": group});
        w.host_call(who, "org.atgrp.requestJoin", Some(join)).await;
    }
    let roles = [(&carol, "member"), (&dave, "member,steward")];
    for (who, held) in roles {
        let did = who.account.did.as_str();
        w.atgrp(&alice, &["member", "assign", &group, did, held]);
    }
    // Carol confirms she is in, in the members space, as a member does.
    let members = grain::space::members(&group);
    let confirmation = json!({"createdAt": NOW});
    w.write_pool(
        &carol,
        &members,
        "org.atgrp.confirmation",
        "self",
        confirmation,
    )
    .await;
    // Carol's gallery, which she comments on more than a page of times;
    // and dave's.
    let carols = async {
        let blob = w.upload(&carol, png()).await;
        let carols = w.pool_gallery(&carol, &pool, "Tide pools", blob).await;
        let comment = json!({"subject": carols, "text": "Again.", "createdAt": NOW});
        let comments =
            (0..101).map(|_| ("social.grain.comment", grain::keys::tid(), comment.clone()));
        w.write_pool_all(&carol, &pool, comments).await;
        carols
    };
    let daves = async {
        let blob = w.upload(&dave, png()).await;
        w.pool_gallery(&dave, &pool, "Kelp", blob).await
    };
    let (carols, daves) = tokio::join!(carols, daves);
    w.declare(&group).await;
    w.connect(&alice, &group).await;

    // Every record of each member's is read, past the first page of them.
    let feed_path = format!("{FEED}?feed={}&actor={group}", q(ACTOR_FEED));
    let (_, feed) = w.get(Some(&alice), &feed_path).await;
    let item = |uri: &str| {
        let items = feed["items"].as_array().unwrap();
        let found = items.iter().find(|i| i["uri"] == uri);
        found.unwrap_or_else(|| panic!("{uri}: {feed}")).clone()
    };
    assert_eq!(item(&carols)["commentCount"], 101);
    assert_eq!(item(&daves)["commentCount"], 0);

    // Dave is shown by his role's name; the group by its handle, which
    // the index finds it by now.
    let (_, roster) = w
        .get(Some(&alice), &format!("{MEMBERS}?group={group}"))
        .await;
    let admins = roster["admins"].as_array().unwrap();
    let steward = admins
        .iter()
        .find(|m| m["did"] == dave.account.did.as_str());
    assert_eq!(steward.unwrap()["role"], "Steward", "{roster}");
    let handle = roster["group"]["handle"].as_str().unwrap();
    assert!(
        handle.starts_with("coast-") && handle.ends_with(".groups.test"),
        "{roster}"
    );
    let (status, out) = w.get(None, &format!("{PROFILE}?actor={handle}")).await;
    assert_eq!((status, out["did"].as_str()), (200, Some(group.as_str())));
    // Carol confirmed she is in; dave did not.
    let confirmed: Vec<(String, bool)> = w.index.read(|db| {
        let sql = "SELECT did, confirmed FROM group_member WHERE group_did = ?1";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([&group], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().collect::<rusqlite::Result<_>>().unwrap()
    });
    for (who, is) in [(&carol, true), (&dave, false)] {
        let did = who.account.did.as_str();
        assert!(confirmed.contains(&(did.to_string(), is)), "{confirmed:?}");
    }

    // A file in the pool that is no picture is not drawn.
    let text = w
        .upload_as(&carol, b"not a picture".to_vec(), "text/plain")
        .await;
    let note = json!({"file": text, "createdAt": NOW});
    let rkey = grain::keys::tid();
    w.write_pool(&carol, &pool, "app.example.note", &rkey, note)
        .await;
    let cid = atproto::blob::BlobRef::from_json(&text).unwrap().cid;
    let url = (w.app.cdn).space_url(&group, "pool", &carol.account.did, &cid.to_string());
    let res = w.http.get(url.unwrap()).send().await.unwrap();
    assert_eq!(res.status(), 404);

    // Carol put out: her records leave the pool for its members, as its
    // notice says, and stay hers to see on her own profile, with their
    // pictures, marked as of a group she is no member of.
    w.atgrp(&alice, &["member", "eject", &group, &carol.account.did]);
    eventually("carol's galleries gone, by the pool's notice", async || {
        w.pool_titles(&alice, &group).await == ["Kelp"]
    })
    .await;
    w.sync(&group).await;
    assert_eq!(w.pool_titles(&alice, &group).await, ["Kelp"]);
    let own = format!("{FEED}?feed={}&actor={}", q(ACTOR_FEED), carol.account.did);
    let (_, feed) = w.get(Some(&carol), &own).await;
    let items = feed["items"].as_array().unwrap();
    let mine = items.iter().find(|i| i["uri"] == carols);
    let mine = mine.unwrap_or_else(|| panic!("{feed}"));
    assert_eq!(mine["inGroup"]["viewer"]["member"], false, "{mine}");
    let thumb = mine["items"][0]["thumb"].as_str().unwrap();
    let res = w.http.get(thumb).send().await.unwrap();
    assert_eq!(res.status(), 200, "{thumb}");

    // She deletes it, in her repo in the pool, as its plan says: gone from
    // her profile once the pool is read again, though she writes there no
    // more.
    let rkey = carols.rsplit('/').next().unwrap();
    let path = format!(
        "/xrpc/social.grain.gallery.getDeletionPlan?gallery={}",
        q(&carols)
    );
    let (status, plan) = w.get(Some(&carol), &path).await;
    assert_eq!((status, &plan["space"]), (200, &json!(pool)), "{plan}");
    let writes: Vec<Value> = plan["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            json!({"$type": "com.atproto.space.applyWrites#delete",
            "collection": d["collection"], "rkey": d["rkey"]})
        })
        .collect();
    assert_eq!(writes.last().unwrap()["rkey"], rkey, "{plan}");
    let input = json!({"repo": carol.account.did, "space": pool, "writes": writes});
    w.pds_call(&carol, "com.atproto.space.applyWrites", &input)
        .await;
    // As HUD tells Grain after a write into a space: her records there are
    // read again at once, though she writes there no more.
    let named = format!("{pool}/{}/social.grain.gallery/{rkey}", carol.account.did);
    let refresh = "/xrpc/social.grain.sync.refreshRecords";
    let (status, out) = w.post(&carol, refresh, json!({"uris": [named]})).await;
    assert_eq!((status, &out), (200, &json!({"records": []})));
    let (_, feed) = w.get(Some(&carol), &own).await;
    let items = feed["items"].as_array().unwrap();
    assert!(items.iter().all(|i| i["uri"] != carols), "{feed}");
}

#[tokio::test]
async fn a_groups_posts_on_redthat_are_read_from_its_forum_as_its_policy_lets_grain() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let (alice, carol) = tokio::join!(w.person(), w.person());
    let blob = w.upload(&carol, png()).await;
    let images = json!({"$type": "at.redth.forum.post#images",
        "images": [{"image": blob, "alt": "", "aspectRatio": {"width": 3, "height": 2}}]});
    let pictured = json!({"title": "Nova", "createdAt": NOW, "embed": images});
    // A forum's posts, as Carol, a member, sees them, or one signed out.
    let posts = async |path: &str, member: bool| {
        let (status, out) = w.get(member.then_some(&carol), path).await;
        assert_eq!(status, 200, "{out}");
        out["posts"].as_array().unwrap().clone()
    };

    // A members-only forum, read with the session its admin gave Grain:
    // Carol's post with a picture, and one without, before Grain connects.
    let group = w.group(&alice, "dogs", "open");
    let forum = w.forum(&alice, &group, false);
    let join = json!({"group": group});
    w.host_call(&carol, "org.atgrp.requestJoin", Some(join))
        .await;
    let first = grain::keys::tid();
    w.write_pool(&carol, &forum, FORUM_POST, &first, pictured.clone())
        .await;
    let asked = json!({"title": "How are we funding this?", "createdAt": NOW});
    let rkey = grain::keys::tid();
    w.write_pool(&carol, &forum, FORUM_POST, &rkey, asked).await;
    w.declare(&group).await;
    w.connect(&alice, &group).await;
    // To its members alone: the post with a picture, which grain-serve
    // draws; nothing to anyone else, its group public all the same.
    let path = format!("{FORUM_POSTS}?group={group}");
    assert_eq!(posts(&path, false).await, Vec::<Value>::new());
    let shown = posts(&path, true).await;
    let carols = format!("at://{}/{FORUM_POST}/{first}", carol.account.did);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(
        (&shown[0]["uri"], &shown[0]["title"]),
        (&json!(carols), &json!("Nova"))
    );
    let image = &shown[0]["images"][0];
    assert_eq!(image["aspectRatio"], json!({"width": 3, "height": 2}));
    let thumb = image["thumb"].as_str().unwrap();
    let res = w.http.get(thumb).send().await.unwrap();
    assert_eq!(res.status(), 200, "{thumb}");
    assert_eq!(res.bytes().await.unwrap().to_vec(), png());
    // Another, read as the forum's notice says.
    let second = grain::keys::tid();
    w.write_pool(&carol, &forum, FORUM_POST, &second, pictured.clone())
        .await;
    eventually("carol's second post, by the forum's notice", async || {
        posts(&path, true).await.len() == 2
    })
    .await;
    // Posts kept of one who writes there no more go as the forum is read
    // whole: its host keeps its writers to its members.
    let gone = "did:web:127.0.0.1%3A1";
    let kept = grain_serve::index::groups::ForumPost {
        did: gone.into(),
        rkey: grain::keys::tid(),
        cid: atproto::Cid::of_cbor(gone.as_bytes()).to_string(),
        value: json!({"title": "Gone", "createdAt": NOW}),
        created_at: NOW.into(),
    };
    w.index.keep_forum_repo(&group, gone, &[kept]).unwrap();
    w.sync(&group).await;
    assert!(
        !w.index
            .forum_repos(&group)
            .unwrap()
            .iter()
            .any(|d| d == gone)
    );
    assert_eq!(posts(&path, true).await.len(), 2);

    // A public forum, of a group Grain is not connected to: read as
    // anyone, and shown to anyone, its picture too.
    let open = w.group(&alice, "parks", "open");
    let forum = w.forum(&alice, &open, true);
    let join = json!({"group": open});
    w.host_call(&carol, "org.atgrp.requestJoin", Some(join))
        .await;
    w.write_pool(&carol, &forum, FORUM_POST, &grain::keys::tid(), pictured)
        .await;
    w.declare(&open).await;
    w.sync(&open).await;
    let shown = posts(&format!("{FORUM_POSTS}?group={open}"), false).await;
    assert_eq!(shown.len(), 1, "{shown:?}");
    let thumb = shown[0]["images"][0]["thumb"].as_str().unwrap();
    let res = w.http.get(thumb).send().await.unwrap();
    assert_eq!(res.status(), 200, "{thumb}");
}

#[tokio::test]
async fn a_refused_token_is_refreshed_and_a_host_gone_leaves_what_was_read() {
    let Some(checkout) = checkout() else { return };
    let mut w = world(checkout).await;
    let (alice, carol) = (w.person().await, w.person().await);
    let group = w.group(&alice, "dunes", "approval");
    w.pool(&alice, &group);
    let join = json!({"group": group});
    w.host_call(&carol, "org.atgrp.requestJoin", Some(join))
        .await;
    w.atgrp(
        &alice,
        &["member", "assign", &group, &carol.account.did, "member"],
    );
    w.declare(&group).await;

    // A connection started and left at the host; then one finished.
    let (left, _) = w.start(&group).await;
    w.connect(&alice, &group).await;
    // The first browser back with a code the host never gave: it failed,
    // and Grain stays connected as it was.
    let state = left.split_once('=').unwrap().1;
    let back = format!(
        "{}/groups/connect/callback?state={state}&code=nonsense&iss={}",
        w.served.base, w.host
    );
    let failed = format!("{}/profile/{group}?connect=failed", w.served.base);
    assert_eq!(w.back(&back, &left).await, failed);
    assert!(w.index.group_session(&group).unwrap().is_some());

    // An access token its host refuses is refreshed, and asked again.
    let before = w.index.group_session(&group).unwrap().unwrap().session;
    w.change_session(&group, |s| {
        s.oauth_mut().unwrap().access_token = "refused".into()
    });
    sync::renew(&w.app, RENEW_WITHIN).await;
    let after = w.index.group_session(&group).unwrap().unwrap().session;
    assert_ne!(after.access_jwt(), "refused");
    let refresh = |s: &Session| s.oauth().unwrap().refresh_token.clone();
    assert_ne!(refresh(&after), refresh(&before));

    // A pool gone since it was read is passed over, the rest renewed.
    let gone = format!("at:space/{group}/social.grain.group.pool/gone");
    let sql = "UPDATE group_view SET pool = ?2 WHERE did = ?1";
    let set = w
        .index
        .writing(|db| db.execute(sql, [group.as_str(), &gone]));
    assert_eq!(set.unwrap(), 1);
    sync::renew(&w.app, 24 * 60 * 60).await;
    assert!(w.index.group_session(&group).unwrap().is_some());

    // A refresh its host refuses ends the session: the group is read
    // again, not connected.
    w.change_session(&group, |s| {
        let o = s.oauth_mut().unwrap();
        o.access_token = "refused".into();
        o.refresh_token = Some("refused".into());
    });
    sync::renew(&w.app, RENEW_WITHIN).await;
    assert!(w.index.group_session(&group).unwrap().is_none());
    let path = format!("{PROFILE}?actor={group}");
    let (_, out) = w.get(Some(&alice), &path).await;
    assert_eq!(out["group"]["galleries"], "none", "{out}");

    // Connected again, and then its host gone: what was read stays, and
    // the group stays connected, a notice and a read failing.
    w.connect(&alice, &group).await;
    w.stop_host();
    let meta = grain::space::meta(&group);
    let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired",
        "spaceRev": grain::keys::tid()});
    assert_eq!(w.notice(&meta, lapsed).await, 200);
    sync::renew(&w.app, RENEW_WITHIN).await;
    assert!(sync::group(&w.app, &group).await.is_err());
    // A session about to lapse is refreshed at its host, which fails.
    w.change_session(&group, |s| s.oauth_mut().unwrap().expires_at = Some(0));
    let fresh = grain_serve::groups::session::fresh(&w.app, &group, None).await;
    let failed = format!("{:#}", fresh.unwrap_err());
    assert!(failed.contains("refreshing a group's session"), "{failed}");
    assert!(w.index.group_session(&group).unwrap().is_some());
    let (_, out) = w.get(Some(&alice), &path).await;
    assert_eq!(out["group"]["galleries"], "members", "{out}");
}

#[tokio::test]
async fn groups_are_read_as_declared_and_all_again_every_hour() {
    let Some(checkout) = checkout() else { return };
    let w = world(checkout).await;
    let alice = w.person().await;
    let (east, west, north) = (
        w.group(&alice, "east", "open"),
        w.group(&alice, "west", "open"),
        w.group(&alice, "north", "open"),
    );
    let named = async |group: &str| {
        let (_, out) = w.get(None, &format!("{PROFILE}?actor={group}")).await;
        out["group"]["displayName"].as_str().map(str::to_string)
    };
    // Declared since the last minute: read for the first time.
    w.declare(&east).await;
    sync::minute(&w.app).await;
    assert_eq!(named(&east).await.as_deref(), Some("east"));
    // Every group read again: one switched off since is forgotten.
    w.atgrp(&alice, &["group", "deactivate", &east]);
    sync::all(&w.app).await;
    assert_eq!(named(&east).await, None);
    // As grain-serve starts, every one is read.
    w.declare(&west).await;
    sync::start(w.app.clone());
    eventually("west, read as grain-serve starts", async || {
        named(&west).await.as_deref() == Some("west")
    })
    .await;
    // Declared as the stream brings it: read then, not at the minute,
    // which `eventually` gives up long before.
    w.arrive(&north).await;
    eventually("north, read as its declaration arrives", async || {
        named(&north).await.as_deref() == Some("north")
    })
    .await;
}
