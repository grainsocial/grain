//! What grain does of its own ([`grain_serve::automatic`]): a record
//! reported by enough established accounts hidden pending review, an
//! account whose records grain labelled often labelled itself, each
//! undone for good by negating it, and every such action, with the holds
//! of known-CSAM matches, listed for an admin
//! (`social.grain.admin.listAutomaticActions`). Reports are made with
//! service tokens from the reference PDS, and every answer goes through
//! `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::automatic::{self, Rules};
use grain_serve::classify::{Classify, Scored};
use grain_serve::index::Index;
use grain_serve::index::moderation::NewReport;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const AUD: &str = "did:web:grain.test";
const BOB: &str = "did:plc:bob";
const CAROL: &str = "did:plc:carol";
const DAVE: &str = "did:plc:dave";
const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";

const REPORT: &str = "/xrpc/com.atproto.moderation.createReport";
const ACTIONS: &str = "/xrpc/social.grain.admin.listAutomaticActions";
const LIST: &str = "/xrpc/social.grain.admin.listReports";
const NEGATE: &str = "/xrpc/social.grain.admin.negateLabel";
const RESOLVE: &str = "/xrpc/social.grain.admin.resolveReport";
const STORIES: &str = "/xrpc/social.grain.story.getStories";
const SPAM: &str = "com.atproto.moderation.defs#reasonSpam";

struct World {
    ctx: Ctx,
    admin: Session,
    /// Accounts the index has held for long, which wrote on Grain.
    established: Vec<Session>,
    /// An account new to Grain.
    new: Session,
    index: Arc<Index>,
    served: common::Served,
    /// What the server is made with.
    serve_ctx: Ctx,
    _dir: tempfile::TempDir,
}

fn cid(of: &str) -> String {
    atproto::Cid::of_cbor(of.as_bytes()).to_string()
}

fn ago(secs: u64) -> String {
    grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
}

const DAY: u64 = 24 * 60 * 60;

fn strong_ref(uri: &str) -> Value {
    json!({"$type": "com.atproto.repo.strongRef", "uri": uri, "cid": cid(uri)})
}

async fn world(established: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    let ctx = net::ctx(dir.path(), &[]);
    let index = Arc::new(Index::memory().unwrap());
    let mut sessions = Vec::new();
    for _ in 0..established + 2 {
        let account = net::account().await;
        let me = session::create(&ctx, &account.did, &account.password);
        sessions.push(me.await.unwrap());
    }
    let admin = sessions.remove(0);
    let new = sessions.remove(0);
    let serve_ctx = net::ctx(&dir.path().join("serve"), &[]);
    let mut app = App::bare(serve_ctx.clone());
    app.index = Some(index.clone());
    app.did = Some(AUD.into());
    app.admins = vec![admin.did.clone()];
    let served = common::served_app(app).await;
    let w = World {
        ctx,
        admin,
        established: sessions,
        new,
        index,
        served,
        serve_ctx,
        _dir: dir,
    };
    for (did, handle) in [
        (BOB, "bob.test"),
        (CAROL, "carol.test"),
        (DAVE, "dave.test"),
    ] {
        w.index.track(did).unwrap();
        w.index.set_handle(did, handle).unwrap();
    }
    for who in &w.established {
        w.settle(&who.did, &ago(40 * DAY));
    }
    w.settle(&w.new.did, &ago(60));
    w
}

impl World {
    /// A server on this index, as grain's labeler, with the rules
    /// grain-serve starts with.
    fn app(&self) -> App {
        let mut app = App::bare(self.serve_ctx.clone());
        app.index = Some(self.index.clone());
        app.did = Some(AUD.into());
        app
    }

    /// Puts `record` of `collection` at `did`'s `rkey`, as the index first
    /// held it at `at`; its URI.
    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value, at: &str) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        self.index.put_at(&uri, &cid(&uri), &record, at).unwrap();
        uri
    }

    /// `did` on Grain since `at`: its profile, and a gallery of its own.
    fn settle(&self, did: &str, at: &str) {
        let profile = json!({"displayName": "Someone", "createdAt": at});
        self.put(did, "social.grain.actor.profile", "self", profile, at);
        let gallery = json!({"title": "Mine", "createdAt": at});
        self.put(did, "social.grain.gallery", "mine", gallery, at);
        self.index.track(did).unwrap();
    }

    fn gallery(&self, did: &str, rkey: &str) -> String {
        let record = json!({"title": "Fog", "createdAt": ago(60)});
        self.put(did, "social.grain.gallery", rkey, record, &ago(60))
    }

    fn story(&self, did: &str, rkey: &str) -> String {
        let record = json!({
            "media": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
            "aspectRatio": {"width": 9, "height": 16},
            "createdAt": ago(60),
        });
        let uri = format!("at://{did}/social.grain.story/{rkey}");
        let mut record = record;
        record["$type"] = "social.grain.story".into();
        self.index.put(&uri, &cid(&uri), &record).unwrap();
        uri
    }

    async fn token(&self, who: &Session, path: &str) -> String {
        let nsid = path["/xrpc/".len()..].split('?').next().unwrap();
        who.service_token(&self.ctx, AUD, nsid, None).await.unwrap()
    }

    async fn get(&self, who: &Session, path: &str) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.get_with(path, &format!("Bearer {token}")).await
    }

    async fn post(&self, who: &Session, path: &str, body: Value) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.post_as(path, &token, &body).await
    }

    /// `who` reports `uri` for `reason_type`; the report's id.
    async fn report(&self, who: &Session, uri: &str, reason_type: &str) -> i64 {
        let body = json!({"subject": strong_ref(uri), "reasonType": reason_type});
        let (status, out) = self.post(who, REPORT, body).await;
        assert_eq!(status, 200, "{out}");
        out["id"].as_i64().unwrap()
    }

    fn hidden(&self, uri: &str) -> bool {
        self.index.labeled(AUD, uri, "!hide").unwrap()
    }

    /// The admin's list of actions, as `query` asks.
    async fn actions(&self, query: &str) -> Value {
        let (status, out) = self.get(&self.admin, &format!("{ACTIONS}{query}")).await;
        assert_eq!(status, 200, "{out}");
        out
    }

    async fn negate(&self, uri: &str, val: &str) {
        let body = json!({"uri": uri, "val": val});
        let (status, out) = self.post(&self.admin, NEGATE, body).await;
        assert_eq!(status, 200, "{out}");
    }
}

/// The action on `subject` in `listed`.
fn action<'a>(listed: &'a Value, subject: &str) -> &'a Value {
    let actions = listed["actions"].as_array().unwrap();
    let found = actions.iter().find(|a| a["subject"] == subject);
    found.unwrap_or_else(|| panic!("no action on {subject}: {listed}"))
}

#[tokio::test]
async fn reports_from_enough_established_accounts_hide_a_record_until_a_person_shows_it() {
    let w = world(4).await;
    assert_eq!(w.app().automatic, Rules::default());
    let gallery = w.gallery(BOB, "g1");
    let [a, b, c, d] = [0, 1, 2, 3].map(|i| &w.established[i]);

    // An account new to Grain counts not, nor one Bob blocks, nor the
    // same account twice, nor a report on an account.
    let block = json!({"subject": c.did, "createdAt": ago(60)});
    w.put(BOB, "social.grain.graph.block", "b1", block, &ago(60));
    let first = w.report(&w.new, &gallery, SPAM).await;
    w.report(a, &gallery, SPAM).await;
    w.report(a, &gallery, "com.atproto.moderation.defs#reasonRude")
        .await;
    w.report(c, &gallery, SPAM).await;
    w.report(b, &gallery, SPAM).await;
    let body = json!({"subject": {"$type": "com.atproto.admin.defs#repoRef", "did": BOB}, "reasonType": SPAM});
    assert_eq!(w.post(d, REPORT, body).await.0, 200);
    assert!(!w.hidden(&gallery));

    // The third established account's report hides it.
    w.report(d, &gallery, SPAM).await;
    assert!(w.hidden(&gallery));
    let listed = w.actions("").await;
    let hidden = action(&listed, &gallery);
    assert_eq!(hidden["kind"], "reportThreshold");
    assert_eq!(hidden["val"], "!hide");
    assert_eq!(hidden["state"], "standing");
    assert_eq!(hidden["subjectDid"], BOB);
    assert_eq!(hidden["childSafety"], false);
    assert_eq!(
        hidden["report"], first,
        "its oldest open report confirms it"
    );
    let reason = hidden["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("report-threshold: reported by 3 established accounts within 24 hours"),
        "{reason}"
    );
    // Its reports wait on a person still.
    let (_, open) = w.get(&w.admin, &format!("{LIST}?kind=report")).await;
    assert_eq!(open["total"], 7);

    // Negated, it stands no more, and more reports hide it not again.
    w.negate(&gallery, "!hide").await;
    assert!(!w.hidden(&gallery));
    let listed = w.actions("?kind=reportThreshold").await;
    let undone = action(&listed, &gallery);
    assert_eq!(undone["state"], "negated");
    assert!(undone["decidedAt"].is_string(), "{undone}");
    w.report(c, &gallery, SPAM).await;
    let story = w.story(BOB, "s1");
    let mut on_story = Vec::new();
    for who in [a, b] {
        w.report(who, &gallery, SPAM).await;
        on_story.push(w.report(who, &story, SPAM).await);
    }
    assert!(!w.hidden(&gallery));
    assert!(!w.hidden(&story), "two established reporters are too few");
    w.report(d, &story, SPAM).await;
    assert!(w.hidden(&story));
    assert_eq!(
        w.actions("?kind=reportThreshold").await["actions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // A person resolving its report confirms it.
    let body = json!({"id": on_story[0], "action": "resolve"});
    assert_eq!(w.post(&w.admin, RESOLVE, body).await.0, 200);
    assert!(w.hidden(&story));
    let listed = w.actions("?kind=reportThreshold").await;
    assert_eq!(action(&listed, &story)["state"], "confirmed");

    // Dismissing every report on one shows it again, once none waits.
    let other = w.gallery(BOB, "g2");
    let mut on_other = Vec::new();
    for who in [a, b, d] {
        on_other.push(w.report(who, &other, SPAM).await);
    }
    assert!(w.hidden(&other));
    for (i, id) in on_other.iter().enumerate() {
        let body = json!({"id": id, "action": "dismiss"});
        assert_eq!(w.post(&w.admin, RESOLVE, body).await.0, 200);
        assert_eq!(w.hidden(&other), i < 2, "dismissed {}", i + 1);
    }
    let listed = w.actions("?kind=reportThreshold").await;
    assert_eq!(action(&listed, &other)["state"], "negated");
}

#[tokio::test]
async fn reports_about_the_safety_of_a_child_are_for_a_person() {
    let w = world(3).await;
    let gallery = w.gallery(CAROL, "g1");
    let [a, b, c] = [0, 1, 2].map(|i| &w.established[i]);
    w.report(a, &gallery, SPAM).await;
    w.report(
        b,
        &gallery,
        "tools.ozone.report.defs#reasonChildSafetyGroom",
    )
    .await;
    w.report(c, &gallery, SPAM).await;
    assert!(!w.hidden(&gallery));
    // Nothing of an account with a child-safety report is acted on.
    w.report(b, &gallery, SPAM).await;
    assert!(!w.hidden(&gallery));

    // With the rule off, nothing is hidden.
    let off = Rules {
        reports: 0,
        ..Rules::default()
    };
    let other = w.gallery(BOB, "g2");
    for who in [a, b, c] {
        w.report(who, &other, SPAM).await;
    }
    assert!(w.hidden(&other), "the default hides");
    let third = w.gallery(BOB, "g3");
    assert!(!w.index.hide_reported(AUD, &third, &off, &ago(0)).unwrap());
    let account = format!("at://{BOB}/social.grain.actor.profile/self");
    assert!(
        !w.index
            .hide_reported(AUD, &account, &Rules::default(), &ago(0))
            .unwrap()
    );
    assert!(
        !w.index
            .hide_reported(AUD, BOB, &Rules::default(), &ago(0))
            .unwrap()
    );
}

#[tokio::test]
async fn an_account_labelled_often_is_labelled_until_a_person_clears_it() {
    let w = world(0).await;
    let now = ago(0);
    // As the classifiers label them, by the one writer: `nsfw` a photo,
    // `story-nsfw` a story.
    let classify = |did: &str, record: &str, val: &str| {
        let uri = format!("at://{did}/{record}");
        let by = match record.starts_with("social.grain.story/") {
            true => "story-nsfw",
            false => "nsfw",
        };
        let reason = format!("{by}: {val} 0.97");
        assert!(w.index.auto_label(AUD, &uri, val, &reason, &now).unwrap());
        // Given once, never twice.
        assert!(!w.index.auto_label(AUD, &uri, val, &reason, &now).unwrap());
        uri
    };
    let story = w.story(BOB, "s1");
    let (_, shown) = w.served.get(&format!("{STORIES}?actor={BOB}")).await;
    assert_eq!(shown["stories"].as_array().unwrap().len(), 1, "{shown}");

    // The labels are read as they are given, a pass at a time.
    assert!(automatic::start(
        Arc::new(w.app()),
        Duration::from_millis(20)
    ));
    classify(BOB, "social.grain.photo/p1", "porn");
    classify(BOB, "social.grain.photo/p2", "nudity");
    let p3 = classify(BOB, "social.grain.photo/p3", "sexual");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !w.index.labeled(AUD, BOB, "sexual").unwrap(),
        "two are too few"
    );
    w.negate(&p3, "sexual").await;
    classify(BOB, "social.grain.photo/p4", "porn");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !w.index.labeled(AUD, BOB, "sexual").unwrap(),
        "a negated one counts not"
    );
    // The third, story-nsfw's label of a story, labels the account.
    classify(BOB, "social.grain.story/s2", "porn");
    let mut waited = 0;
    while !w.index.labeled(AUD, BOB, "sexual").unwrap() {
        assert!(waited < 100, "never labelled");
        tokio::time::sleep(Duration::from_millis(50)).await;
        waited += 1;
    }

    // Its stories are hidden from anyone with adult content off.
    let (_, hidden) = w.served.get(&format!("{STORIES}?actor={BOB}")).await;
    assert!(
        hidden["stories"].as_array().unwrap().is_empty(),
        "{hidden}: {story}"
    );

    // It waits on a person, as an action and as grain's report.
    let listed = w.actions("?kind=repeatOffender").await;
    let labelled = action(&listed, BOB);
    assert_eq!(labelled["val"], "sexual");
    assert_eq!(labelled["state"], "standing");
    let reason = labelled["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("repeat-offender: 3 of its records"),
        "{reason}"
    );
    let report = labelled["report"].as_i64().unwrap();
    let (_, filed) = w.get(&w.admin, &format!("{LIST}?label=sexual")).await;
    assert_eq!(filed["reports"][0]["id"], report);
    assert_eq!(filed["reports"][0]["reportedBy"], AUD);

    // Negated, it is labelled no more, however often its records are.
    w.negate(BOB, "sexual").await;
    let (_, withdrawn) = w.get(&w.admin, &format!("{LIST}?status=dismissed")).await;
    assert_eq!(
        withdrawn["reports"][0]["id"], report,
        "grain's report waits no more"
    );
    classify(BOB, "social.grain.photo/p6", "porn");
    assert!(
        !w.index
            .repeat_offender(AUD, BOB, &Rules::default(), &ago(0))
            .unwrap()
    );
    let listed = w.actions("?kind=repeatOffender").await;
    assert_eq!(action(&listed, BOB)["state"], "negated");
    let (_, shown) = w.served.get(&format!("{STORIES}?actor={BOB}")).await;
    assert_eq!(shown["stories"].as_array().unwrap().len(), 1, "{shown}");

    // Confirmed by resolving its report.
    for rkey in ["p1", "p2", "p3"] {
        classify(CAROL, &format!("social.grain.photo/{rkey}"), "porn");
    }
    // Whichever pass reads them first, this or the loop's, labels it.
    let rules = Rules::default();
    w.index.repeat_offenders(AUD, &rules, &ago(0)).unwrap();
    assert!(w.index.labeled(AUD, CAROL, "sexual").unwrap());
    let listed = w.actions("?kind=repeatOffender").await;
    let id = action(&listed, CAROL)["report"].as_i64().unwrap();
    let body = json!({"id": id, "action": "resolve"});
    assert_eq!(w.post(&w.admin, RESOLVE, body).await.0, 200);
    let listed = w.actions("?kind=repeatOffender").await;
    assert_eq!(action(&listed, CAROL)["state"], "confirmed");

    // Nothing of an account with anything about the safety of a child,
    // nor with the rule off.
    w.index
        .file_report(&NewReport {
            subject: DAVE,
            subject_did: DAVE,
            label: "csae",
            reason_type: None,
            reason: None,
            reported_by: AUD,
            created_at: &ago(0),
        })
        .unwrap();
    for rkey in ["p1", "p2", "p3"] {
        classify(DAVE, &format!("social.grain.photo/{rkey}"), "porn");
    }
    assert!(!w.index.repeat_offender(AUD, DAVE, &rules, &ago(0)).unwrap());
    let off = Rules {
        repeats: 0,
        ..rules
    };
    assert!(!w.index.repeat_offender(AUD, CAROL, &off, &ago(0)).unwrap());
    assert!(
        w.index
            .repeat_offenders(AUD, &off, &ago(0))
            .unwrap()
            .is_empty()
    );
    let bare = App::bare(w.serve_ctx.clone());
    assert!(!automatic::start(Arc::new(bare), Duration::from_secs(1)));
    let mut none = w.app();
    none.automatic = off;
    assert!(!automatic::start(Arc::new(none), Duration::from_secs(1)));
}

#[tokio::test]
async fn a_back_catalogue_imported_at_once_is_no_spree() {
    let w = world(0).await;
    let now = ago(0);
    let blob =
        json!({"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000});
    // A photo or story of `did`'s that says it was posted at `created`,
    // which the index first held a minute ago, labelled `porn` now as the
    // classifiers label it.
    let post = |did: &str, collection: &str, rkey: &str, created: &str| {
        let record = match collection {
            "social.grain.story" => json!({
                "media": blob, "aspectRatio": {"width": 9, "height": 16}, "createdAt": created,
            }),
            _ => json!({
                "photo": blob, "aspectRatio": {"width": 4, "height": 5}, "alt": "",
                "createdAt": created,
            }),
        };
        let uri = w.put(did, collection, rkey, record, &ago(60));
        let labelled = w
            .index
            .auto_label(AUD, &uri, "porn", "nsfw: porn 0.97", &now);
        assert!(labelled.unwrap());
    };

    // Portraits posted in July, imported on joining and labelled within
    // minutes: nothing was posted lately.
    for n in 0..19 {
        let created = ago(160 * DAY + n);
        post(CAROL, "social.grain.photo", &format!("old{n}"), &created);
    }
    post(CAROL, "social.grain.story", "old", &ago(150 * DAY));
    let rules = Rules::default();
    assert!(
        w.index
            .repeat_offenders(AUD, &rules, &now)
            .unwrap()
            .is_empty()
    );
    assert!(!w.index.repeat_offender(AUD, CAROL, &rules, &now).unwrap());
    assert!(!w.index.labeled(AUD, CAROL, "sexual").unwrap());

    // Posted lately, they count, and one dated in the future counts from
    // when the index first held it.
    post(CAROL, "social.grain.photo", "new1", &ago(DAY));
    post(CAROL, "social.grain.story", "new2", &ago(2 * DAY));
    assert!(
        !w.index.repeat_offender(AUD, CAROL, &rules, &now).unwrap(),
        "two are too few"
    );
    post(
        CAROL,
        "social.grain.photo",
        "ahead",
        "2999-01-01T00:00:00.000Z",
    );
    assert_eq!(
        w.index.repeat_offenders(AUD, &rules, &now).unwrap(),
        [CAROL]
    );
    let listed = w.actions("?kind=repeatOffender").await;
    assert_eq!(
        action(&listed, CAROL)["reason"],
        "repeat-offender: 3 of its records posted within 7 days labelled porn or sexual"
    );
}

#[tokio::test]
async fn every_automatic_action_is_listed_newest_first() {
    let w = world(0).await;
    let gallery = w.gallery(BOB, "g1");
    let at = |secs: u64| ago(secs);
    w.index
        .auto_label(AUD, &gallery, "porn", "nsfw: porn 0.97", &at(300))
        .unwrap();
    w.index
        .auto_label(AUD, &gallery, "spam", "bridged", &at(200))
        .unwrap();
    let private =
        format!("at:space/{CAROL}/social.grain.actor.private/self/{CAROL}/social.grain.story/s1");
    w.index
        .writing(|db| {
            db.execute(
                "INSERT INTO private_content_label (account, uri, val, cts, reason)
                 VALUES (?1, ?2, 'nudity', ?3, 'story-nsfw: nudity 0.88')",
                [CAROL, private.as_str(), at(100).as_str()],
            )
        })
        .unwrap();
    let photo = format!("at://{DAVE}/social.grain.photo/p1");
    assert!(
        w.index
            .hold(&photo, DAVE, "Arachnid Shield: known CSAM", AUD, &at(50))
            .unwrap()
    );

    let all = w.actions("").await;
    let kinds: Vec<&str> = all["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["csamHold", "classifier", "bridged", "classifier"]);
    let hold = action(&all, &photo);
    assert_eq!(hold["val"], "csae");
    assert_eq!(hold["childSafety"], true);
    assert_eq!(hold["state"], "standing");
    assert!(hold["id"].as_str().unwrap().starts_with("hold:"));
    let theirs = action(&all, &private);
    assert_eq!(theirs["private"], true);
    assert_eq!(theirs["subjectDid"], CAROL);
    assert_eq!(theirs["reason"], "story-nsfw: nudity 0.88");

    // A page at a time, the same whichever source each is from.
    let mut seen = Vec::new();
    let mut cursor = String::new();
    loop {
        let page = w.actions(&format!("?limit=1{cursor}")).await;
        seen.extend(
            page["actions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["id"].clone()),
        );
        match page["cursor"].as_str() {
            Some(next) => cursor = format!("&cursor={}", urlencoding(next)),
            None => break,
        }
    }
    let ids: Vec<Value> = all["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].clone())
        .collect();
    assert_eq!(seen, ids);

    // By kind and by time.
    let held = w.actions("?kind=csamHold").await;
    assert_eq!(held["actions"].as_array().unwrap().len(), 1);
    let classified = w.actions("?kind=classifier").await;
    assert_eq!(classified["actions"].as_array().unwrap().len(), 2);
    let bridged = w.actions("?kind=bridged").await;
    assert_eq!(bridged["actions"][0]["val"], "spam");
    let since = urlencoding(&at(150));
    let until = urlencoding(&at(75));
    let recent = w.actions(&format!("?since={since}&until={until}")).await;
    assert_eq!(recent["actions"].as_array().unwrap().len(), 1);
    assert_eq!(recent["actions"][0]["subject"], private.as_str());
    let (_, holds) = w
        .get(&w.admin, &format!("{LIST}?kind=hold&since={since}"))
        .await;
    assert_eq!(holds["reports"][0]["hold"], true);
    assert_eq!(holds["total"], 1);
    let (_, none) = w.get(&w.admin, &format!("{LIST}?kind=appeal")).await;
    assert_eq!(none["total"], 0);
    // A person's reports alone: none here, the hold being grain's.
    let (_, reports) = w.get(&w.admin, &format!("{LIST}?kind=report")).await;
    assert_eq!(reports["total"], 0);
    // A kind not of `KINDS` holds none, asked of the index itself.
    let filter = grain_serve::index::moderation::Filter {
        kind: Some("nope"),
        ..Default::default()
    };
    let (listed, total) = w.index.reports(filter, None, 10).unwrap();
    assert!(listed.is_empty() && total == 0);

    // A person's later word says its state.
    w.negate(&gallery, "porn").await;
    let listed = w.actions("?kind=classifier").await;
    assert_eq!(action(&listed, &gallery)["state"], "negated");
    // A hold's, as its report is closed: resolved confirms it, dismissed
    // negates it.
    let report = hold["report"].as_i64().unwrap();
    for (status, state) in [("resolved", "confirmed"), ("dismissed", "negated")] {
        w.index
            .writing(|db| {
                db.execute(
                    "UPDATE report SET status = ?1, resolved_at = ?2 WHERE id = ?3",
                    rusqlite::params![status, at(5), report],
                )
            })
            .unwrap();
        let listed = w.actions("?kind=csamHold").await;
        let held = action(&listed, &photo);
        assert_eq!(
            (held["state"].as_str(), held["decidedAt"].is_string()),
            (Some(state), true)
        );
    }

    for wrong in ["?kind=nope", "?cursor=nope", "?limit=0"] {
        let (status, out) = w.get(&w.admin, &format!("{ACTIONS}{wrong}")).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
    let (status, out) = w.get(&w.admin, &format!("{LIST}?kind=nope")).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
    let new = &w.new;
    let (status, out) = w.get(new, ACTIONS).await;
    assert_eq!((status, out["error"].as_str()), (403, Some("Forbidden")));
}

#[tokio::test]
async fn a_sure_label_waits_on_no_one_and_its_owner_may_appeal_it() {
    const APPEAL: &str = "com.atproto.moderation.defs#reasonAppeal";
    let w = world(1).await;
    let owner = &w.established[0];
    let (fake, clef) = common::clef::clef().await;
    let (cdn, _) = common::clef::cdn().await;
    let classify = Classify {
        app: Arc::new(App { cdn, ..w.app() }),
        clef: Some(clef),
        timing: crate::classify::quick(),
        sweep: 0,
    };
    let nsfw = crate::classify::classifier("nsfw");
    let blob =
        json!({"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000});
    // The owner's photo `rkey`, scored `signal` `score` as it arrives;
    // its URI and what scoring it did.
    let scored = |rkey: &str, signal: &str, score: f64| {
        let record = json!({
            "photo": blob, "aspectRatio": {"width": 4, "height": 3}, "alt": "",
            "createdAt": ago(60),
        });
        let uri = w.put(&owner.did, "social.grain.photo", rkey, record, &ago(60));
        fake.scores(0.1);
        fake.score(signal, score);
        let (classify, did) = (&classify, owner.did.clone());
        async move {
            let scored = classify.score(nsfw, &uri, &did).await.unwrap();
            (uri, scored)
        }
    };
    let sure = Scored::Asked {
        filed: false,
        labeled: true,
    };
    let reported = Scored::Asked {
        filed: true,
        labeled: true,
    };
    let open = async || {
        let (_, open) = w.get(&w.admin, &format!("{LIST}?kind=report")).await;
        open["total"].as_i64().unwrap()
    };
    let resolve = async |id: i64, action: &str| {
        let body = json!({"id": id, "action": action});
        let (status, out) = w.post(&w.admin, RESOLVE, body).await;
        assert_eq!(status, 200, "{out}");
    };

    // Sure: labelled, and nothing waits on a person.
    let (p1, done) = scored("p1", "explicit", 0.95).await;
    assert_eq!(done, sure);
    assert!(w.index.labeled(AUD, &p1, "porn").unwrap());
    assert_eq!(open().await, 0);
    let listed = w.actions("?kind=classifier").await;
    let given = action(&listed, &p1);
    assert_eq!(
        (&given["val"], &given["state"], &given["reason"]),
        (
            &json!("porn"),
            &json!("standing"),
            &json!("nsfw: explicit 0.95")
        )
    );
    assert!(given.get("report").is_none(), "{given}");
    // Its owner is told, as of any label.
    let told = |uri: &str| -> Vec<String> {
        w.index.read(|db| {
            let sql = "SELECT reason FROM moderation_notice WHERE recipient = ?1 AND on_uri = ?2
                       ORDER BY created_at, uri -- sorts: moderation_notice, a test's own";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt.query_map([owner.did.as_str(), uri], |r| r.get(0));
            rows.unwrap().map(Result::unwrap).collect()
        })
    };
    assert_eq!(told(&p1), ["moderation-labeled"]);

    // Its owner appeals it, and a person denies that: it stands.
    let appeal = async |uri: &str| {
        let body =
            json!({"subject": strong_ref(uri), "reasonType": APPEAL, "reason": "a still life"});
        let (status, out) = w.post(owner, REPORT, body).await;
        assert_eq!(status, 200, "{out}");
        out["id"].as_i64().unwrap()
    };
    let id = appeal(&p1).await;
    let (_, appeals) = w.get(&w.admin, &format!("{LIST}?kind=appeal")).await;
    assert_eq!(appeals["reports"][0]["label"], "porn");
    resolve(id, "dismiss").await;
    assert!(w.index.labeled(AUD, &p1, "porn").unwrap());
    let listed = w.actions("?kind=classifier").await;
    assert_eq!(action(&listed, &p1)["state"], "standing");
    assert_eq!(told(&p1), ["moderation-labeled", "appeal-denied"]);

    // Another, sure on `sexual`, appealed and granted: taken back.
    let (p2, done) = scored("p2", "sexual", 0.85).await;
    assert_eq!(done, sure);
    resolve(appeal(&p2).await, "resolve").await;
    assert!(!w.index.labeled(AUD, &p2, "sexual").unwrap());
    let listed = w.actions("?kind=classifier").await;
    let undone = action(&listed, &p2);
    assert_eq!(undone["state"], "negated");
    assert!(undone["decidedAt"].is_string(), "{undone}");
    assert_eq!(told(&p2), ["moderation-labeled", "appeal-granted"]);

    // Sure labels count towards a repeat offender as any: the third
    // standing, each at its sure score, labels the account.
    let rules = Rules::default();
    let (_, done) = scored("p3", "explicit", 0.9).await;
    assert_eq!(done, sure);
    assert!(
        !w.index
            .repeat_offender(AUD, &owner.did, &rules, &ago(0))
            .unwrap(),
        "two standing are too few, the one granted counting not"
    );
    let (_, done) = scored("p4", "sexual", 0.8).await;
    assert_eq!(done, sure);
    assert!(
        w.index
            .repeat_offender(AUD, &owner.did, &rules, &ago(0))
            .unwrap()
    );
    let listed = w.actions("?kind=repeatOffender").await;
    assert_eq!(
        action(&listed, &owner.did)["reason"],
        "repeat-offender: 3 of its records posted within 7 days labelled porn or sexual"
    );

    // Under it, a person decides, Keep label resolving grain's report and
    // Remove label dismissing it, which takes the label back.
    let (p5, done) = scored("p5", "nudity", 0.99).await;
    assert_eq!(done, reported);
    let (p6, done) = scored("p6", "explicit", 0.89).await;
    assert_eq!(done, reported);
    let listed = w.actions("?kind=classifier").await;
    let report_of = |uri: &str| action(&listed, uri)["report"].as_i64().unwrap();
    let (r5, r6) = (report_of(&p5), report_of(&p6));
    resolve(r5, "dismiss").await;
    resolve(r6, "resolve").await;
    assert!(!w.index.labeled(AUD, &p5, "nudity").unwrap());
    assert!(w.index.labeled(AUD, &p6, "porn").unwrap());
    let listed = w.actions("?kind=classifier").await;
    assert_eq!(action(&listed, &p5)["state"], "negated");
    assert_eq!(action(&listed, &p6)["state"], "confirmed");
    assert_eq!(told(&p5), ["moderation-labeled", "moderation-unlabeled"]);

    // One a person reported too, asking for the same label: dismissing
    // grain's report leaves it for that one.
    let (p7, done) = scored("p7", "nudity", 0.95).await;
    assert_eq!(done, reported);
    w.index
        .file_report(&NewReport {
            subject: &p7,
            subject_did: &owner.did,
            label: "nudity",
            reason_type: Some("com.atproto.moderation.defs#reasonSexual"),
            reason: None,
            reported_by: DAVE,
            created_at: &ago(0),
        })
        .unwrap();
    let listed = w.actions("?kind=classifier").await;
    resolve(action(&listed, &p7)["report"].as_i64().unwrap(), "dismiss").await;
    assert!(w.index.labeled(AUD, &p7, "nudity").unwrap());
}

/// `s` as a query's value.
fn urlencoding(s: &str) -> String {
    form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
