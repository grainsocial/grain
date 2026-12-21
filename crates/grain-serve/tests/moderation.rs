//! Moderation, called as the apps and the command line call it: reports
//! with a service token from the reporter's PDS, the reference PDS, and
//! the admin methods with one from an admin's, whom `GRAIN_ADMIN_DIDS` names.
//! Every answer goes through `common`, so `harness/answers.mjs` holds it
//! to its lexicon. What is taken down is purged from a CDN of the test's
//! own ([`cdn`]).

use crate::{cdn, common, net};

use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::cdn::{AVATAR, Cdn, THUMBNAIL};
use grain_serve::index::Index;
use grain_serve::index::moderation::NewReport;
use serde_json::{Value, json};
use std::sync::Arc;

const AUD: &str = "did:web:grain.test";
const NOW: &str = "2026-10-31T12:00:00.000Z";
const BLOB: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
const BOB: &str = "did:plc:bob";
const CAROL: &str = "did:plc:carol";
/// Grain's moderation account (`GRAIN_MODERATION_DID`).
const MODERATION: &str = "did:plc:moderation";

const REPORT: &str = "/xrpc/com.atproto.moderation.createReport";
const LIST: &str = "/xrpc/social.grain.admin.listReports";
const RESOLVE: &str = "/xrpc/social.grain.admin.resolveReport";
const GET: &str = "/xrpc/social.grain.admin.getReport";
const UPDATE: &str = "/xrpc/com.atproto.admin.updateSubjectStatus";
const STATUS: &str = "/xrpc/com.atproto.admin.getSubjectStatus";
const APPLY: &str = "/xrpc/social.grain.admin.applyLabel";
const NEGATE: &str = "/xrpc/social.grain.admin.negateLabel";
const QUERY: &str = "/xrpc/com.atproto.label.queryLabels";
const DEFINITIONS: &str = "/xrpc/social.grain.admin.listLabelDefinitions";
const DESCRIBE: &str = "/xrpc/social.grain.moderation.describeLabels";
const SUBJECT: &str = "/xrpc/social.grain.admin.getReviewSubject";
const ADD_REPOS: &str = "/xrpc/social.grain.admin.addRepos";
const RESYNC_REPOS: &str = "/xrpc/social.grain.admin.resyncRepos";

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
    world_with(Cdn::default()).await
}

/// A world whose server draws pictures at `cdn`.
async fn world_with(cdn: Cdn) -> World {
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
    app.cdn = cdn;
    app.moderation = Some(MODERATION.into());
    let served = common::served_app(app).await;
    for (did, handle) in [
        (BOB, "bob.test"),
        (CAROL, "carol.test"),
        (MODERATION, "moderation.grain.test"),
    ] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
    }
    let profile = format!("at://{MODERATION}/social.grain.actor.profile/self");
    let record = json!({
        "$type": "social.grain.actor.profile",
        "displayName": "Grain Moderation",
        "createdAt": NOW,
    });
    index
        .put_at(&profile, &cid(&profile), &record, NOW)
        .unwrap();
    index.track(&someone.did).unwrap();
    index.set_handle(&someone.did, &someone.handle).unwrap();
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

fn strong_ref(uri: &str) -> Value {
    json!({"$type": "com.atproto.repo.strongRef", "uri": uri, "cid": cid(uri)})
}

fn repo_ref(did: &str) -> Value {
    json!({"$type": "com.atproto.admin.defs#repoRef", "did": did})
}

impl World {
    /// Puts `record` of `collection` at `did`'s `rkey`; its URI.
    fn put(&self, did: &str, collection: &str, rkey: &str, mut record: Value) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        self.index.put_at(&uri, &cid(&uri), &record, NOW).unwrap();
        uri
    }

    fn gallery(&self, did: &str, rkey: &str, title: &str) -> String {
        let record = json!({"title": title, "createdAt": NOW});
        self.put(did, "social.grain.gallery", rkey, record)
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

    /// The procedure `path`, as `who`.
    async fn post(&self, who: &Session, path: &str, body: Value) -> (u16, Value) {
        let token = self.token(who, path).await;
        self.served.post_as(path, &token, &body).await
    }

    async fn report(&self, subject: Value, reason_type: &str, reason: Option<&str>) -> Value {
        let mut body = json!({"subject": subject, "reasonType": reason_type});
        if let Some(reason) = reason {
            body["reason"] = reason.into();
        }
        let (status, out) = self.post(&self.someone, REPORT, body).await;
        assert_eq!(status, 200, "{out}");
        out
    }
}

fn ids(out: &Value) -> Vec<i64> {
    let reports = out["reports"].as_array().unwrap();
    reports.iter().map(|r| r["id"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn reports_are_filed_under_the_label_their_reason_asks_for() {
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    let spam = w
        .report(
            strong_ref(&gallery),
            "com.atproto.moderation.defs#reasonSpam",
            Some("ads"),
        )
        .await;
    assert_eq!(spam["reasonType"], "com.atproto.moderation.defs#reasonSpam");
    assert_eq!(spam["subject"], strong_ref(&gallery));
    assert_eq!(spam["reportedBy"], w.someone.did);
    assert_eq!(spam["reason"], "ads");
    let groom = "tools.ozone.report.defs#reasonChildSafetyGroom";
    let csae = w.report(repo_ref(CAROL), groom, Some("")).await;
    assert!(csae.get("reason").is_none(), "an empty reason is none");

    let (status, out) = w.get(&w.admin, LIST).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["total"], 2);
    assert_eq!(
        ids(&out),
        [csae["id"].as_i64().unwrap(), spam["id"].as_i64().unwrap()]
    );
    let [newest, oldest] = [&out["reports"][0], &out["reports"][1]];
    assert_eq!(newest["label"], "csae");
    assert_eq!(
        newest["subject"], CAROL,
        "an account's subject is its bare DID"
    );
    assert_eq!(newest["subjectDid"], CAROL);
    assert_eq!(newest["reasonType"], groom);
    assert_eq!(oldest["label"], "spam");
    assert_eq!(oldest["subject"], gallery);
    assert_eq!(oldest["subjectDid"], BOB);
    assert_eq!(oldest["reason"], "ads");
    assert_eq!(oldest["status"], "open");
    assert_eq!(oldest["reportedByHandle"], w.someone.handle);

    // A page at a time, by label, by status.
    let (_, first) = w.get(&w.admin, &format!("{LIST}?limit=1")).await;
    assert_eq!(ids(&first), [csae["id"].as_i64().unwrap()]);
    let cursor = first["cursor"].as_str().unwrap();
    let (_, next) = w
        .get(&w.admin, &format!("{LIST}?limit=1&cursor={cursor}"))
        .await;
    assert_eq!(ids(&next), [spam["id"].as_i64().unwrap()]);
    assert!(next.get("cursor").is_none());
    let (_, spam_only) = w.get(&w.admin, &format!("{LIST}?label=spam")).await;
    assert_eq!((ids(&spam_only).len(), &spam_only["total"]), (1, &json!(1)));
    let (_, resolved) = w.get(&w.admin, &format!("{LIST}?status=resolved")).await;
    assert_eq!(resolved["total"], 0);
    for wrong in ["?cursor=nope", "?limit=0", "?limit=101"] {
        let (status, out) = w.get(&w.admin, &format!("{LIST}{wrong}")).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
}

#[tokio::test]
async fn a_report_says_what_it_is_about_and_why() {
    let w = world().await;
    let gallery = format!("at://{BOB}/social.grain.gallery/g1");
    let spam = "com.atproto.moderation.defs#reasonSpam";
    let refused = [
        json!({"subject": repo_ref(BOB), "reasonType": "boring"}),
        json!({"subject": {"did": BOB}, "reasonType": spam}),
        json!({"subject": {"$type": "com.atproto.admin.defs#repoRef", "did": "bob"}, "reasonType": spam}),
        json!({"subject": {"$type": "com.atproto.repo.strongRef", "uri": gallery, "cid": "x"}, "reasonType": spam}),
        json!({"subject": {"$type": "com.atproto.repo.strongRef", "uri": "at://bob", "cid": cid(&gallery)}, "reasonType": spam}),
        json!({"subject": repo_ref(BOB), "reasonType": spam, "reason": "é".repeat(2001)}),
        json!({"subject": repo_ref(BOB)}),
    ];
    for body in refused {
        let (status, out) = w.post(&w.someone, REPORT, body.clone()).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{body}"
        );
    }
    // Two thousand graphemes are not too many, though they are more bytes.
    let long = json!({"subject": repo_ref(BOB), "reasonType": spam, "reason": "é".repeat(2000)});
    assert_eq!(w.post(&w.someone, REPORT, long).await.0, 200);
    // Only someone signed in reports.
    let (status, out) = w.served.post(REPORT, &json!({})).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (401, Some("AuthenticationRequired"))
    );

    // A classifier's report is the server's, by its DID, the classifier
    // named in its reason, and lists as any other.
    let filed = w.index.file_report_once(&NewReport {
        subject: &gallery,
        subject_did: BOB,
        label: "nudity",
        reason_type: None,
        reason: Some("nsfw: nudity 0.91"),
        reported_by: AUD,
        created_at: NOW,
    });
    let filed = filed.unwrap().unwrap();
    let (_, listed) = w.get(&w.admin, &format!("{LIST}?label=nudity")).await;
    assert_eq!(listed["reports"][0]["id"], filed.id);
    assert_eq!(listed["reports"][0]["reportedBy"], AUD);
    assert_eq!(listed["reports"][0]["reason"], "nsfw: nudity 0.91");
}

#[tokio::test]
async fn only_an_admin_with_a_token_for_the_method_moderates() {
    let w = world().await;
    let calls = [
        (LIST, None),
        (GET, None),
        (STATUS, None),
        (DEFINITIONS, None),
        (SUBJECT, None),
        (RESOLVE, Some(json!({"id": 1, "action": "dismiss"}))),
        (UPDATE, Some(json!({"subject": repo_ref(BOB)}))),
        (ADD_REPOS, Some(json!({"dids": [BOB]}))),
        (RESYNC_REPOS, Some(json!({"dids": [BOB]}))),
        (APPLY, Some(json!({"uri": BOB, "val": "spam"}))),
        (NEGATE, Some(json!({"uri": BOB, "val": "spam"}))),
    ];
    for (path, body) in calls {
        let (status, out) = match &body {
            None => w.get(&w.someone, path).await,
            Some(body) => w.post(&w.someone, path, body.clone()).await,
        };
        assert_eq!(
            (status, out["error"].as_str()),
            (403, Some("Forbidden")),
            "{path}"
        );
        let said = format!("{} is not an admin of this server", w.someone.did);
        assert_eq!(out["message"], said);
        // No token is no one.
        let (status, out) = match &body {
            None => w.served.get(path).await,
            Some(body) => w.served.post(path, body).await,
        };
        assert_eq!(
            (status, out["error"].as_str()),
            (401, Some("AuthenticationRequired")),
            "{path}"
        );
    }
    // A token for another method lets no one in.
    let token = w.token(&w.admin, LIST).await;
    let (status, out) = w
        .served
        .get_with(DEFINITIONS, &format!("Bearer {token}"))
        .await;
    assert_eq!((status, out["error"].as_str()), (401, Some("InvalidToken")));
    // What an admin reads is for no cache to keep.
    let bearer = format!("Bearer {}", w.token(&w.admin, DEFINITIONS).await);
    let headers = [("authorization", bearer.as_str())];
    let (status, answered, _) = w.served.get_answered(DEFINITIONS, &headers).await;
    assert_eq!(status, 200);
    let unshared = (vec!["authorization"], Some("private, no-store"));
    assert_eq!(common::caching(&answered), unshared);
}

#[tokio::test]
async fn resolving_a_report_gives_out_its_label_and_dismissing_it_does_not() {
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    let spam = w
        .report(
            strong_ref(&gallery),
            "com.atproto.moderation.defs#reasonSpam",
            None,
        )
        .await;
    let nudity = w
        .report(
            repo_ref(CAROL),
            "social.grain.moderation.defs#reasonNudity",
            None,
        )
        .await;
    let resolve = json!({"id": spam["id"], "action": "resolve"});
    let (status, out) = w.post(&w.admin, RESOLVE, resolve.clone()).await;
    assert_eq!((status, &out), (200, &json!({})));
    let given = w.index.labels(&gallery).unwrap();
    assert_eq!(given.len(), 1);
    assert_eq!(
        (given[0].src.as_str(), given[0].val.as_str(), given[0].neg),
        (AUD, "spam", false)
    );
    // Closed, it is not closed again.
    let (status, out) = w.post(&w.admin, RESOLVE, resolve).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (400, Some("ReportNotFound"))
    );
    let dismiss = json!({"id": nudity["id"], "action": "dismiss"});
    assert_eq!(w.post(&w.admin, RESOLVE, dismiss).await.0, 200);
    // A report is read by its id, in any state.
    let (status, got) = w.get(&w.admin, &format!("{GET}?id={}", spam["id"])).await;
    assert_eq!(status, 200);
    assert_eq!(
        (&got["report"]["id"], &got["report"]["status"]),
        (&spam["id"], &json!("resolved"))
    );
    let (status, out) = w.get(&w.admin, &format!("{GET}?id=999")).await;
    assert_eq!(
        (status, out["error"].as_str()),
        (400, Some("ReportNotFound"))
    );
    for wrong in ["", "?id=one"] {
        let (status, out) = w.get(&w.admin, &format!("{GET}{wrong}")).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
    assert!(w.index.labels(CAROL).unwrap().is_empty());
    let none = json!({"id": 999, "action": "dismiss"});
    assert_eq!(
        w.post(&w.admin, RESOLVE, none).await.1["error"],
        "ReportNotFound"
    );
    for wrong in [json!({"id": 1, "action": "ignore"}), json!({"id": "one"})] {
        let (status, out) = w.post(&w.admin, RESOLVE, wrong.clone()).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
    let (_, resolved) = w.get(&w.admin, &format!("{LIST}?status=resolved")).await;
    assert_eq!(resolved["reports"][0]["resolvedBy"], w.admin.did);
    assert!(resolved["reports"][0]["resolvedAt"].is_string());
    let (_, dismissed) = w.get(&w.admin, &format!("{LIST}?status=dismissed")).await;
    assert_eq!(ids(&dismissed), [nudity["id"].as_i64().unwrap()]);
}

#[tokio::test]
async fn accounts_and_records_are_taken_down_and_put_back() {
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    let status = |q: String| {
        let w = &w;
        async move { w.get(&w.admin, &format!("{STATUS}?{q}")).await }
    };
    let (code, out) = status(format!("did={BOB}")).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(
        out,
        json!({"subject": repo_ref(BOB), "takedown": {"applied": false}})
    );

    let down = json!({"subject": repo_ref(BOB), "takedown": {"applied": true}});
    let (code, out) = w.post(&w.admin, UPDATE, down.clone()).await;
    assert_eq!((code, &out), (200, &down));
    assert!(w.index.taken_down(BOB).unwrap());
    let said = w.index.labels(BOB).unwrap();
    assert_eq!((said[0].val.as_str(), said[0].neg), ("!takedown", false));
    assert_eq!(
        status(format!("did={BOB}")).await.1["takedown"]["applied"],
        true
    );
    let up = json!({"subject": repo_ref(BOB), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, up).await.0, 200);
    assert!(!w.index.taken_down(BOB).unwrap());
    assert!(
        w.index.labels(BOB).unwrap()[1].neg,
        "the takedown's label is negated"
    );

    // A record is taken down by its label.
    let down = json!({"subject": strong_ref(&gallery), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    let (code, out) = status(format!("uri={gallery}")).await;
    assert_eq!(code, 200);
    assert_eq!(
        out,
        json!({"subject": strong_ref(&gallery), "takedown": {"applied": true}})
    );
    assert!(!w.index.taken_down(BOB).unwrap(), "its account is not");
    let up = json!({"subject": strong_ref(&gallery), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, up).await.0, 200);
    assert_eq!(
        status(format!("uri={gallery}")).await.1["takedown"]["applied"],
        false
    );

    // Saying nothing of a takedown changes nothing.
    let nothing = json!({"subject": repo_ref(CAROL)});
    assert_eq!(w.post(&w.admin, UPDATE, nothing.clone()).await.1, nothing);
    let blob = json!({"subject": {"$type": "com.atproto.admin.defs#repoBlobRef", "did": BOB, "cid": BLOB}});
    assert_eq!(w.post(&w.admin, UPDATE, blob).await.0, 400);
    assert_eq!(w.post(&w.admin, UPDATE, json!({})).await.0, 400);
    let gone = format!("at://{BOB}/social.grain.gallery/gone");
    let (code, out) = status(format!("uri={gone}")).await;
    assert_eq!((code, out["error"].as_str()), (400, Some("RecordNotFound")));
    let elsewhere = format!("at://{BOB}/app.bsky.feed.like/3l");
    assert_eq!(
        status(format!("uri={elsewhere}")).await.1["error"],
        "RecordNotFound"
    );
    for wrong in ["did=bob", "uri=bob", "blob=x"] {
        let (code, out) = status(wrong.into()).await;
        assert_eq!(
            (code, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
}

#[tokio::test]
async fn a_record_taken_down_answers_no_one_asking_for_it() {
    const GALLERY: &str = "/xrpc/social.grain.gallery.getGallery?gallery=";
    const THREAD: &str = "/xrpc/social.grain.comment.getThread?subject=";
    const STORY: &str = "/xrpc/social.grain.story.getStory?story=";
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    let blob =
        json!({"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1});
    let ratio = json!({"width": 3, "height": 2});
    let photo = json!({"photo": blob, "alt": "", "aspectRatio": ratio, "createdAt": NOW});
    let photo = w.put(BOB, "social.grain.photo", "p1", photo);
    let item = json!({"gallery": gallery, "item": photo, "position": 0, "createdAt": NOW});
    w.put(BOB, "social.grain.gallery.item", "i1", item);
    let comment = json!({"subject": gallery, "text": "boo", "createdAt": NOW});
    let comment = w.put(CAROL, "social.grain.comment", "c1", comment);
    let story = json!({"media": blob, "aspectRatio": ratio, "createdAt": NOW});
    let story = w.put(BOB, "social.grain.story", "s1", story);
    let take = |uri: &str, applied: bool| {
        let body = json!({"subject": strong_ref(uri), "takedown": {"applied": applied}});
        let w = &w;
        async move { assert_eq!(w.post(&w.admin, UPDATE, body).await.0, 200) }
    };

    // A gallery taken down is not found by its URI, and is again put back.
    take(&gallery, true).await;
    let (code, out) = w.served.get(&format!("{GALLERY}{gallery}")).await;
    assert_eq!(
        (code, out["error"].as_str()),
        (400, Some("NotFound")),
        "{out}"
    );
    take(&gallery, false).await;
    let (code, out) = w.served.get(&format!("{GALLERY}{gallery}")).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(out["gallery"]["items"][0]["uri"], photo);
    assert_eq!(out["gallery"]["commentCount"], 1);

    // A photo or a comment taken down leaves the gallery it is in, which stands.
    take(&photo, true).await;
    take(&comment, true).await;
    let (_, out) = w.served.get(&format!("{GALLERY}{gallery}")).await;
    assert_eq!(out["gallery"]["items"], json!([]));
    assert_eq!(out["gallery"]["commentCount"], 0);
    let (_, out) = w.served.get(&format!("{THREAD}{gallery}")).await;
    assert_eq!(
        (&out["comments"], &out["totalCount"]),
        (&json!([]), &json!(0))
    );

    // A story taken down is no story.
    assert_eq!(
        w.served.get(&format!("{STORY}{story}")).await.1["story"]["uri"],
        story
    );
    take(&story, true).await;
    assert_eq!(w.served.get(&format!("{STORY}{story}")).await.1, json!({}));
}

#[tokio::test]
async fn reporters_and_owners_are_told_what_moderators_decided() {
    const NOTIFICATIONS: &str = "/xrpc/social.grain.notification.listNotifications";
    const MINE: &str = "/xrpc/social.grain.moderation.listReports";
    const ACTIONS: &str = "/xrpc/social.grain.moderation.listActions";
    let w = world().await;
    let owner = w.someone.did.clone();
    let plates = w.gallery(&owner, "g1", "Plates");
    let fog = w.gallery(&owner, "g2", "Fog");
    let report = |subject: &str, reason: &str| {
        let body = json!({"subject": strong_ref(subject), "reasonType": reason});
        let w = &w;
        async move {
            let (code, out) = w.post(&w.admin, REPORT, body).await;
            assert_eq!(code, 200, "{out}");
            out["id"].as_i64().unwrap()
        }
    };
    let rude = report(&plates, "com.atproto.moderation.defs#reasonRude").await;
    let spam = report(&fog, "com.atproto.moderation.defs#reasonSpam").await;
    // A classifier's, which grain files as itself.
    let filed = NewReport {
        subject: &plates,
        subject_did: &owner,
        label: "spam",
        reason_type: None,
        reason: Some("gallery-spam 0.9"),
        reported_by: AUD,
        created_at: NOW,
    };
    w.index.file_report(&filed).unwrap();
    let told = |out: &Value| -> Vec<(String, Option<String>)> {
        let all = out["notifications"].as_array().unwrap().iter();
        all.map(|n| {
            let label = n["label"].as_str().map(str::to_string);
            (n["reason"].as_str().unwrap().to_string(), label)
        })
        .collect()
    };
    let some = |s: &str| Some(s.to_string());

    // What the reporter made, pending, with the account it is about.
    let (code, mine) = w.get(&w.admin, MINE).await;
    assert_eq!(code, 200, "{mine}");
    let reports = mine["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 2, "theirs alone: {mine}");
    assert_eq!(
        (reports[0]["id"].as_i64(), &reports[0]["status"]),
        (Some(spam), &json!("pending"))
    );
    assert_eq!(reports[0]["account"]["did"], owner);
    assert!(reports[0].get("outcome").is_none());
    let (_, first) = w.get(&w.admin, &format!("{MINE}?limit=1")).await;
    let cursor = first["cursor"].as_str().unwrap().to_string();
    let (_, rest) = w.get(&w.admin, &format!("{MINE}?cursor={cursor}")).await;
    assert_eq!(rest["reports"][0]["id"].as_i64(), Some(rude));
    assert!(rest.get("cursor").is_none());
    let (code, out) = w.get(&w.admin, &format!("{MINE}?cursor=x")).await;
    assert_eq!((code, out["error"].as_str()), (400, Some("InvalidRequest")));

    // Taking a gallery down resolves every report open on it; dismissing
    // one resolves it with nothing done.
    let down = json!({"subject": strong_ref(&plates), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, down.clone()).await.0, 200);
    assert_eq!(
        w.post(&w.admin, RESOLVE, json!({"id": spam, "action": "dismiss"}))
            .await
            .0,
        200
    );
    let (_, open) = w.get(&w.admin, LIST).await;
    assert_eq!(ids(&open), Vec::<i64>::new(), "the classifier's too");
    let (_, mine) = w.get(&w.admin, MINE).await;
    let outcomes: Vec<(i64, &str, &str)> = mine["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_i64().unwrap(),
                r["status"].as_str().unwrap(),
                r["outcome"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            (spam, "resolved", "noAction"),
            (rude, "resolved", "actionTaken")
        ]
    );
    let (code, out) = w.get(&w.admin, NOTIFICATIONS).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(
        told(&out),
        [
            ("report-dismissed".into(), some("spam")),
            ("report-actioned".into(), some("harassment"))
        ]
    );
    let credited = &out["notifications"][0]["author"];
    assert_eq!(
        (credited["did"].as_str(), credited["displayName"].as_str()),
        (Some(MODERATION), Some("Grain Moderation")),
        "credited to Grain's moderation account, not the labeler: {credited}"
    );
    assert!(
        out["notifications"][0].get("galleryUri").is_none(),
        "nor what it was about"
    );

    // Whose it is is told, naming the gallery, though it is down; once,
    // however often it is taken down.
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    let (_, out) = w.get(&w.someone, NOTIFICATIONS).await;
    assert_eq!(
        told(&out),
        [("moderation-takedown".into(), some("harassment"))]
    );
    assert_eq!(out["notifications"][0]["galleryUri"], plates);
    assert_eq!(out["notifications"][0]["galleryTitle"], "Plates");
    assert_eq!(out["notifications"][0]["subjectKind"], "gallery");

    // Put back, and a label given and taken back, each told.
    let up = json!({"subject": strong_ref(&plates), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, up).await.0, 200);
    let label = json!({"uri": fog, "val": "nudity"});
    assert_eq!(w.post(&w.admin, APPLY, label.clone()).await.0, 200);
    assert_eq!(w.post(&w.admin, APPLY, label.clone()).await.0, 200);
    assert_eq!(w.post(&w.admin, NEGATE, label).await.0, 200);
    let (code, out) = w.get(&w.someone, ACTIONS).await;
    assert_eq!(code, 200, "{out}");
    let actions: Vec<(&str, &str, Option<&str>)> = out["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["action"].as_str().unwrap(),
                a["subject"].as_str().unwrap(),
                a["label"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        actions,
        [
            ("unlabeled", fog.as_str(), Some("nudity")),
            ("labeled", fog.as_str(), Some("nudity")),
            ("restored", plates.as_str(), None),
            ("takedown", plates.as_str(), Some("harassment")),
        ]
    );
    assert_eq!(out["actions"][3]["galleryTitle"], "Plates");
    assert_eq!(out["actions"][3]["subjectKind"], "gallery");
    let (_, page) = w.get(&w.someone, &format!("{ACTIONS}?limit=3")).await;
    let cursor = page["cursor"].as_str().unwrap().to_string();
    let (_, rest) = w
        .get(&w.someone, &format!("{ACTIONS}?cursor={cursor}"))
        .await;
    assert_eq!(rest["actions"][0]["action"], "takedown");
    assert!(rest.get("cursor").is_none());
    // The reporter is told of nothing done to someone else's.
    let (_, actions) = w.get(&w.admin, ACTIONS).await;
    assert_eq!(actions["actions"], json!([]));

    // An account taken down is told so; none with a report of the
    // safety of children against it, which a person handles.
    let account = json!({"subject": repo_ref(&owner), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, account.clone()).await.0, 200);
    let (_, out) = w.get(&w.someone, ACTIONS).await;
    assert_eq!(
        (&out["actions"][0]["action"], &out["actions"][0]["subject"]),
        (&json!("takedown"), &json!(owner))
    );
    assert_eq!(out["actions"][0]["subjectKind"], "account");
    let up = json!({"subject": repo_ref(&owner), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, up).await.0, 200);
    report(&fog, "tools.ozone.report.defs#reasonChildSafetyCSAM").await;
    let (_, before) = w.get(&w.someone, ACTIONS).await;
    assert_eq!(w.post(&w.admin, UPDATE, account).await.0, 200);
    let (_, after) = w.get(&w.someone, ACTIONS).await;
    assert_eq!(after["actions"], before["actions"]);
}

#[tokio::test]
async fn owners_appeal_what_was_done_and_moderators_decide() {
    const NOTIFICATIONS: &str = "/xrpc/social.grain.notification.listNotifications";
    const MINE: &str = "/xrpc/social.grain.moderation.listReports";
    const ACTIONS: &str = "/xrpc/social.grain.moderation.listActions";
    const STANDING: &str = "/xrpc/social.grain.moderation.getStanding";
    const GALLERY: &str = "/xrpc/social.grain.gallery.getGallery?gallery=";
    const APPEAL: &str = "com.atproto.moderation.defs#reasonAppeal";
    let w = world().await;
    let owner = w.someone.did.clone();
    let plates = w.gallery(&owner, "g1", "Plates");
    let fog = w.gallery(&owner, "g2", "Fog");
    let old = w.gallery(&owner, "g3", "Old");
    let appeal = |who: &Session, subject: Value| {
        let body = json!({"subject": subject, "reasonType": APPEAL, "reason": "my own truck"});
        let (w, who) = (&w, who.clone());
        async move { w.post(&who, REPORT, body).await }
    };
    let refused = |out: (u16, Value)| {
        assert_eq!(
            (out.0, out.1["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{}",
            out.1
        )
    };
    let standing = || {
        let w = &w;
        async move { w.get(&w.someone, STANDING).await.1 }
    };
    let actions = || {
        let w = &w;
        async move { w.get(&w.someone, ACTIONS).await.1["actions"].clone() }
    };

    // Nothing done, nothing to appeal; a takedown is a strike, a label none.
    refused(appeal(&w.someone, strong_ref(&plates)).await);
    assert_eq!(standing().await, json!({"standing": "good", "strikes": 0}));
    let down = |uri: &str, applied: bool| {
        let body = json!({"subject": strong_ref(uri), "takedown": {"applied": applied}});
        let w = &w;
        async move { assert_eq!(w.post(&w.admin, UPDATE, body).await.0, 200) }
    };
    down(&plates, true).await;
    let nudity = json!({"uri": fog, "val": "nudity"});
    assert_eq!(w.post(&w.admin, APPLY, nudity).await.0, 200);
    let (code, stands) = w.get(&w.someone, STANDING).await;
    assert_eq!(code, 200, "{stands}");
    assert_eq!(
        (&stands["standing"], &stands["strikes"]),
        (&json!("warning"), &json!(1))
    );
    assert!(stands["strikesLapseAt"].is_string());
    let now = actions().await;
    assert_eq!(
        (&now[0]["action"], &now[0]["appealable"]),
        (&json!("labeled"), &json!(true))
    );
    assert_eq!(
        (&now[1]["action"], &now[1]["appealable"]),
        (&json!("takedown"), &json!(true))
    );
    assert_eq!(
        now[1]["cid"],
        cid(&plates),
        "its appeal's strongRef names it"
    );

    // Only its owner appeals it, once.
    refused(appeal(&w.admin, strong_ref(&plates)).await);
    let (code, made) = appeal(&w.someone, strong_ref(&plates)).await;
    assert_eq!(code, 200, "{made}");
    refused(appeal(&w.someone, strong_ref(&plates)).await);
    let now = actions().await;
    assert_eq!(now[1]["appeal"]["state"], "pending");
    assert_eq!(now[1]["appealable"], false);
    let (_, mine) = w.get(&w.someone, MINE).await;
    assert_eq!(
        mine["reports"],
        json!([]),
        "an appeal is no report of the owner's"
    );

    // Granted: put back, no strike, and its owner told.
    let id = made["id"].as_i64().unwrap();
    assert_eq!(
        w.post(&w.admin, RESOLVE, json!({"id": id, "action": "resolve"}))
            .await
            .0,
        200
    );
    assert_eq!(w.served.get(&format!("{GALLERY}{plates}")).await.0, 200);
    assert_eq!(standing().await, json!({"standing": "good", "strikes": 0}));
    assert_eq!(actions().await[1]["appeal"]["state"], "granted");
    let (_, told) = w.get(&w.someone, NOTIFICATIONS).await;
    let latest = &told["notifications"][0];
    assert_eq!(
        (&latest["reason"], &latest["subjectKind"]),
        (&json!("appeal-granted"), &json!("gallery"))
    );
    assert!(latest.get("label").is_none(), "a takedown is no label");

    // Denied: the label stands, and its owner is told, naming it.
    let (_, made) = appeal(&w.someone, strong_ref(&fog)).await;
    let id = made["id"].as_i64().unwrap();
    assert_eq!(
        w.post(&w.admin, RESOLVE, json!({"id": id, "action": "dismiss"}))
            .await
            .0,
        200
    );
    assert!(w.index.labeled(AUD, &fog, "nudity").unwrap());
    let (_, told) = w.get(&w.someone, NOTIFICATIONS).await;
    let latest = &told["notifications"][0];
    assert_eq!(
        (&latest["reason"], &latest["label"]),
        (&json!("appeal-denied"), &json!("nudity"))
    );
    assert_eq!(actions().await[0]["appeal"]["state"], "denied");

    // What was done more than 30 days ago stands without appeal.
    let long_ago = grain_serve::index::Label {
        src: AUD.into(),
        uri: old.clone(),
        val: "spam".into(),
        neg: false,
        cts: "2026-01-01T00:00:00.000Z".into(),
        exp: None,
    };
    w.index.label(&long_ago).unwrap();
    refused(appeal(&w.someone, strong_ref(&old)).await);

    // An appeal open as a moderator puts it back is granted by that.
    down(&plates, true).await;
    assert_eq!(appeal(&w.someone, strong_ref(&plates)).await.0, 200);
    down(&plates, false).await;
    let now = actions().await;
    assert_eq!(
        (&now[1]["action"], &now[1]["appeal"]["state"]),
        (&json!("takedown"), &json!("granted"))
    );

    // Down again, a post's strike lapses from its latest takedown.
    down(&plates, true).await;
    let again = standing().await;
    assert_eq!(again["strikes"], 1);
    assert!(again["strikesLapseAt"].as_str() > stands["strikesLapseAt"].as_str());

    // A suspended account stands so, and appeals it.
    let account = json!({"subject": repo_ref(&owner), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, account).await.0, 200);
    assert_eq!(standing().await["standing"], "suspended");
    let (code, made) = appeal(&w.someone, repo_ref(&owner)).await;
    assert_eq!(code, 200, "{made}");
    let id = made["id"].as_i64().unwrap();
    assert_eq!(
        w.post(&w.admin, RESOLVE, json!({"id": id, "action": "resolve"}))
            .await
            .0,
        200
    );
    assert!(!w.index.taken_down(&owner).unwrap());
    assert_eq!(
        standing().await["standing"],
        "warning",
        "its post's strike stands"
    );
}

#[tokio::test]
async fn moderators_notices_reach_only_those_the_flag_is_on_for() {
    use grain_serve::flags::{GATED, MODERATION_INBOX, State};
    const NOTIFICATIONS: &str = "/xrpc/social.grain.notification.listNotifications";
    const UNREAD: &str = "/xrpc/social.grain.notification.getUnreadCount";
    let w = world().await;
    let owner = w.someone.did.clone();
    let plates = w.gallery(&owner, "g1", "Plates");
    let down = json!({"subject": strong_ref(&plates), "takedown": {"applied": true}});
    // Gated, as grain-serve starts with a HUD named, until HUD answers.
    w.index.gate(&GATED).unwrap();
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    let told = || {
        let w = &w;
        async move {
            let (_, out) = w.get(&w.someone, NOTIFICATIONS).await;
            let (_, count) = w.get(&w.someone, UNREAD).await;
            (
                out["notifications"].as_array().unwrap().len(),
                count["count"].clone(),
            )
        }
    };
    assert_eq!(told().await, (0, json!(0)), "kept, but not shown");
    // On for others alone: still not shown.
    let others = State {
        all: false,
        dids: vec!["did:plc:other".into()],
    };
    w.index.set_flags(&[(MODERATION_INBOX, others)]).unwrap();
    assert_eq!(told().await, (0, json!(0)));
    // On for it: shown, the decision kept from before.
    let it = State {
        all: false,
        dids: vec![owner.clone()],
    };
    w.index.set_flags(&[(MODERATION_INBOX, it)]).unwrap();
    assert_eq!(told().await, (1, json!(1)));
    let all = State {
        all: true,
        dids: vec![],
    };
    w.index.set_flags(&[(MODERATION_INBOX, all)]).unwrap();
    assert_eq!(told().await, (1, json!(1)));
}

#[tokio::test]
async fn what_is_taken_down_is_purged_from_the_cdn() {
    const ONE: &str = "bafkreidwslb22nkaxoadyaqlhlxgntmiq4jdenhkbrxhcq6avxlt75br5u";
    const TWO: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
    let w = world().await;
    let s = cdn::stand().await;
    s.keep(&w.index, 0);
    let blob = |cid: &str| json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1});
    let ratio = json!({"width": 3, "height": 2});
    let photo = json!({"photo": blob(ONE), "alt": "", "aspectRatio": ratio, "createdAt": NOW});
    let photo = w.put(BOB, "social.grain.photo", "p1", photo);
    let story = json!({"media": blob(TWO), "aspectRatio": ratio, "createdAt": NOW});
    w.put(CAROL, "social.grain.story", "s1", story);

    // A record taken down: its image, at every preset. Put back, nothing.
    let down = json!({"subject": strong_ref(&photo), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    let mut purged = s.urls(BOB, ONE);
    s.until(|s| s.purged() == purged).await;
    let up = json!({"subject": strong_ref(&photo), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, up).await.0, 200);
    // An account taken down: every image of it.
    let down = json!({"subject": repo_ref(CAROL), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    purged.extend(s.urls(CAROL, TWO));
    purged.sort();
    s.until(|s| s.purged() == purged).await;
}

#[tokio::test]
async fn labels_are_given_out_negated_and_queried() {
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    for (path, uri, val) in [
        (APPLY, BOB, "spam"),
        (APPLY, gallery.as_str(), "nudity"),
        (APPLY, gallery.as_str(), "gore"),
        (NEGATE, gallery.as_str(), "gore"),
        (APPLY, CAROL, "!hide"),
    ] {
        let (code, out) = w
            .post(&w.admin, path, json!({"uri": uri, "val": val}))
            .await;
        assert_eq!((code, &out), (200, &json!({})), "{path} {uri} {val}");
    }
    let long = "x".repeat(129);
    for wrong in [
        json!({"uri": format!("at://{BOB}"), "val": "spam"}),
        json!({"uri": "bob.test", "val": "spam"}),
        json!({"uri": BOB, "val": ""}),
        json!({"uri": BOB, "val": long}),
        json!({"uri": BOB}),
        // A takedown is updateSubjectStatus's, which keeps it whole.
        json!({"uri": BOB, "val": "!takedown"}),
    ] {
        let (code, out) = w.post(&w.admin, APPLY, wrong.clone()).await;
        assert_eq!(
            (code, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }

    // Anyone reads what stands, by subject or by prefix.
    let vals = |out: &Value| -> Vec<String> {
        let labels = out["labels"].as_array().unwrap();
        labels
            .iter()
            .map(|l| {
                format!(
                    "{} {}",
                    l["uri"].as_str().unwrap(),
                    l["val"].as_str().unwrap()
                )
            })
            .collect()
    };
    let (code, out) = w.served.get(&format!("{QUERY}?uriPatterns={BOB}")).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(vals(&out), [format!("{BOB} spam")]);
    assert_eq!(out["labels"][0]["src"], AUD);
    assert_eq!(out["labels"][0]["ver"], 1);
    let records = format!("{QUERY}?uriPatterns=at://{BOB}/*");
    assert_eq!(
        vals(&w.served.get(&records).await.1),
        [format!("{gallery} nudity")]
    );
    let both = format!("{QUERY}?uriPatterns={BOB}&uriPatterns={CAROL}");
    let (_, out) = w.served.get(&both).await;
    assert_eq!(
        vals(&out),
        [format!("{BOB} spam"), format!("{CAROL} !hide")]
    );
    let (_, first) = w.served.get(&format!("{both}&limit=1")).await;
    assert_eq!(vals(&first), [format!("{BOB} spam")]);
    let cursor = first["cursor"].as_str().unwrap();
    let (_, next) = w
        .served
        .get(&format!("{both}&limit=1&cursor={cursor}"))
        .await;
    assert_eq!(vals(&next), [format!("{CAROL} !hide")]);
    assert!(next.get("cursor").is_none());
    let theirs = format!("{both}&sources=did:web:other.test");
    assert!(vals(&w.served.get(&theirs).await.1).is_empty());
    let ours = format!("{both}&sources={AUD}");
    assert_eq!(vals(&w.served.get(&ours).await.1).len(), 2);
    for wrong in [
        "",
        "?uriPatterns=x&sources=nobody",
        "?uriPatterns=x&cursor=y",
        "?uriPatterns=x&limit=251",
    ] {
        let (code, out) = w.served.get(&format!("{QUERY}{wrong}")).await;
        assert_eq!(
            (code, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }

    let (code, out) = w.get(&w.admin, DEFINITIONS).await;
    assert_eq!(code, 200, "{out}");
    let names: Vec<&str> = out["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["identifier"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"csae") && names.contains(&"spam"),
        "{names:?}"
    );
}

#[tokio::test]
async fn an_accounts_moderation_is_seen_whole() {
    let w = world().await;
    let gallery = w.gallery(BOB, "g1", "Fog");
    w.gallery(BOB, "g2", "Rain");
    let photo = json!({"photo": {"$type": "blob", "ref": {"$link": BLOB}, "mimeType": "image/jpeg", "size": 1000},
        "alt": "fog", "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW});
    let p1 = w.put(BOB, "social.grain.photo", "p1", photo);
    let item = json!({"gallery": gallery, "item": p1, "position": 2, "createdAt": NOW});
    w.put(BOB, "social.grain.gallery.item", "i1", item);
    w.post(&w.admin, APPLY, json!({"uri": gallery, "val": "nudity"}))
        .await;
    w.post(&w.admin, APPLY, json!({"uri": BOB, "val": "spam"}))
        .await;
    w.report(
        strong_ref(&gallery),
        "com.atproto.moderation.defs#reasonRude",
        Some("mean"),
    )
    .await;

    let (code, out) = w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(out["did"], BOB);
    assert_eq!(out["handle"], "bob.test");
    assert_eq!(out["status"], "pending");
    assert_eq!(out["childSafety"], false);
    assert_eq!(
        out["counts"],
        json!([
            {"collection": "social.grain.gallery", "count": 2},
            {"collection": "social.grain.gallery.item", "count": 1},
            {"collection": "social.grain.photo", "count": 1},
        ])
    );
    let records = out["records"].as_array().unwrap();
    assert_eq!(records.len(), 4);
    let i1 = records
        .iter()
        .find(|r| r["collection"] == "social.grain.gallery.item")
        .unwrap();
    assert_eq!(i1["value"]["position"], 2, "an integer is a number");
    let fog = records.iter().find(|r| r["uri"] == gallery).unwrap();
    assert_eq!(
        fog["value"],
        json!({"$type": "social.grain.gallery", "title": "Fog", "createdAt": NOW})
    );
    assert_eq!(fog["labels"][0]["val"], "nudity");
    assert_eq!(fog["cid"], cid(&gallery));
    let p1 = records
        .iter()
        .find(|r| r["collection"] == "social.grain.photo")
        .unwrap();
    assert_eq!(
        p1["value"]["aspectRatio"],
        json!({"width": 3, "height": 2}),
        "JSON is JSON"
    );
    assert!(p1.get("labels").is_none());
    let labels: Vec<&str> = out["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["val"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["nudity", "spam"]);
    assert_eq!(out["reports"][0]["label"], "harassment");
    assert_eq!(out["reports"][0]["reason"], "mean");

    // A child-safety report against it, or a label of it, in any state,
    // says so.
    let csae = "tools.ozone.report.defs#reasonChildSafetyCSAM";
    let made = w.report(strong_ref(&gallery), csae, None).await;
    w.post(
        &w.admin,
        RESOLVE,
        json!({"id": made["id"], "action": "dismiss"}),
    )
    .await;
    assert_eq!(
        w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await.1["childSafety"],
        true
    );
    w.post(&w.admin, APPLY, json!({"uri": CAROL, "val": "csae"}))
        .await;
    w.post(&w.admin, NEGATE, json!({"uri": CAROL, "val": "csae"}))
        .await;
    let (_, carol) = w.get(&w.admin, &format!("{SUBJECT}?did={CAROL}")).await;
    assert_eq!(carol["childSafety"], true);
    assert_eq!(carol["labels"], json!([]), "a negated label does not stand");
    assert_eq!(carol["records"], json!([]));
    // Or its author's own label of it.
    let (_, before) = w
        .get(&w.admin, &format!("{SUBJECT}?did={}", w.someone.did))
        .await;
    assert_eq!(before["childSafety"], false);
    let labeled = json!({"title": "Mine", "createdAt": NOW, "labels": {
        "$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "csae"}]}});
    w.put(
        &w.someone.did,
        "social.grain.gallery",
        "3l3qo2vuowo2c",
        labeled,
    );
    let (_, after) = w
        .get(&w.admin, &format!("{SUBJECT}?did={}", w.someone.did))
        .await;
    assert_eq!(after["childSafety"], true);

    // Taken down, it says so over what backfill says; an account the
    // index does not track says nothing of it.
    let down = json!({"subject": repo_ref(BOB), "takedown": {"applied": true}});
    w.post(&w.admin, UPDATE, down).await;
    assert_eq!(
        w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await.1["status"],
        "takendown"
    );
    w.index.set_host_status(CAROL, Some("deactivated")).unwrap();
    assert_eq!(
        w.get(&w.admin, &format!("{SUBJECT}?did={CAROL}")).await.1["status"],
        "deactivated"
    );
    let (_, stranger) = w
        .get(&w.admin, &format!("{SUBJECT}?did=did:plc:stranger"))
        .await;
    assert!(stranger.get("status").is_none() && stranger.get("handle").is_none());
    for wrong in ["", "?did=bob"] {
        let (code, out) = w.get(&w.admin, &format!("{SUBJECT}{wrong}")).await;
        assert_eq!(
            (code, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{wrong}"
        );
    }
}

#[tokio::test]
async fn a_server_with_no_index_moderates_nothing() {
    let served = common::served().await;
    for path in [LIST, STATUS, DEFINITIONS, SUBJECT, QUERY] {
        let (code, out) = served.get(path).await;
        if path == DEFINITIONS {
            assert_eq!(
                code, 401,
                "{path}: it keeps nothing to read, but asks who is asking"
            );
            continue;
        }
        assert_eq!(
            (code, out["error"].as_str()),
            (501, Some("MethodNotImplemented")),
            "{path}"
        );
    }
    for path in [
        REPORT,
        RESOLVE,
        UPDATE,
        APPLY,
        NEGATE,
        ADD_REPOS,
        RESYNC_REPOS,
    ] {
        let (code, out) = served.post(path, &json!({})).await;
        assert_eq!(
            (code, out["error"].as_str()),
            (501, Some("MethodNotImplemented")),
            "{path}"
        );
    }
}

#[tokio::test]
async fn an_admin_has_repos_tracked_and_read_again() {
    let w = world().await;
    let dave = "did:plc:dave";
    assert!(!w.index.tracks(dave));
    let (status, out) = w
        .post(&w.admin, ADD_REPOS, json!({"dids": [dave, BOB]}))
        .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out, json!({"added": 1}), "bob was tracked already");
    assert!(w.index.tracks(dave));
    assert_eq!(w.index.queued(dave).unwrap().unwrap().state, "pending");

    // Read again: queued now, whatever came of it before.
    w.index.backfill_failed(dave, "unreachable", None).unwrap();
    assert_eq!(w.index.queued(dave).unwrap().unwrap().state, "failed");
    let (status, out) = w
        .post(&w.admin, RESYNC_REPOS, json!({"dids": [dave]}))
        .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out, json!({"resyncing": 1}));
    let queued = w.index.queued(dave).unwrap().unwrap();
    assert_eq!((queued.state.as_str(), queued.retry_count), ("pending", 0));

    // Repos are named, valid DIDs, a hundred at most.
    let many: Vec<String> = (0..101).map(|i| format!("did:plc:a{i}")).collect();
    for (path, body) in [
        (ADD_REPOS, json!({"dids": []})),
        (ADD_REPOS, json!({"dids": many})),
        (ADD_REPOS, json!({"dids": ["bob.test"]})),
        (RESYNC_REPOS, json!({})),
        (RESYNC_REPOS, json!({"dids": "did:plc:dave"})),
    ] {
        let (status, out) = w.post(&w.admin, path, body.clone()).await;
        assert_eq!(
            (status, out["error"].as_str()),
            (400, Some("InvalidRequest")),
            "{path} {body}"
        );
    }
}

#[tokio::test]
async fn anyone_reads_what_each_label_means() {
    let w = world().await;
    let (status, answered, out) = w.served.get_answered(DESCRIBE, &[]).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["did"], AUD);
    // Shared alike by every asker.
    assert_eq!(common::caching(&answered).1, None);
    let values: Vec<&str> = out["policies"]["labelValues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let defined = out["policies"]["labelValueDefinitions"].as_array().unwrap();
    assert_eq!(values.len(), defined.len() + 1, "{values:?}");
    assert_eq!(values[0], "!takedown");
    for (value, definition) in values[1..].iter().zip(defined) {
        assert_eq!(definition["identifier"], *value);
    }
    // Every label an admin may give out of grain's own.
    let (_, listed) = w.get(&w.admin, DEFINITIONS).await;
    assert_eq!(listed["definitions"].as_array().unwrap(), defined);
    assert!(values.contains(&"csae") && values.contains(&"nudity"));

    // A server with no DID says what its labels mean, under no name.
    let (status, out) = common::served().await.get(DESCRIBE).await;
    assert_eq!(status, 200, "{out}");
    assert!(out.get("did").is_none(), "{out}");
    let described = out["policies"]["labelValueDefinitions"].as_array();
    assert_eq!(described.unwrap(), defined);
}

/// What the labeler grain honours takes down shows to an admin by its
/// source, and never undoes what an admin decided.
#[tokio::test(flavor = "multi_thread")]
async fn a_labeler_followed_shows_to_an_admin_and_never_overrules_one() {
    let w = world().await;
    let src = "did:plc:labeler";
    let values = grain_serve::index::labeler::DEFAULT_VALUES.map(String::from);
    let said = |uri: &str, val: &str, neg: bool, cts: &str| atproto::label::Label {
        neg: neg.then_some(true),
        ..atproto::label::Label::new(src, uri, val, cts)
    };
    let gallery = w.gallery(BOB, "3l3qo2vuowo2a", "Fog");
    let then = "2026-11-01T00:00:00.000Z";
    let down = said(&gallery, "!takedown", false, then);
    w.index.hear_label(&down, &values).unwrap();
    let suspended = said(CAROL, "!suspend", false, then);
    w.index.hear_label(&suspended, &values).unwrap();
    let (code, out) = w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await;
    assert_eq!(code, 200, "{out}");
    let fog = out["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["uri"] == gallery);
    let label = &fog.unwrap()["labels"][0];
    assert_eq!(
        (&label["src"], &label["val"]),
        (&json!(src), &json!("!takedown"))
    );
    assert_eq!(out["labels"], json!([label]));
    let (_, carol) = w.get(&w.admin, &format!("{SUBJECT}?did={CAROL}")).await;
    assert_eq!(carol["labels"][0]["val"], "!suspend");

    // An admin puts the gallery back: shown, the labeler's word stands
    // no more.
    let back = json!({"subject": strong_ref(&gallery), "takedown": {"applied": false}});
    assert_eq!(w.post(&w.admin, UPDATE, back).await.0, 200);
    let (_, out) = w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await;
    assert_eq!(out["labels"], json!([]));

    // An admin takes Carol down: the labeler lifting its suspension leaves
    // her down.
    let down = json!({"subject": repo_ref(CAROL), "takedown": {"applied": true}});
    assert_eq!(w.post(&w.admin, UPDATE, down).await.0, 200);
    let lifted = said(CAROL, "!suspend", true, "2026-11-02T00:00:00.000Z");
    w.index.hear_label(&lifted, &values).unwrap();
    assert!(w.index.taken_down(CAROL).unwrap());
    let (_, carol) = w.get(&w.admin, &format!("{SUBJECT}?did={CAROL}")).await;
    assert_eq!(carol["status"], "takendown");
    let vals: Vec<_> = carol["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["src"].clone(), l["val"].clone()))
        .collect();
    assert_eq!(vals, [(json!(AUD), json!("!takedown"))]);
}

#[tokio::test]
async fn an_accounts_records_in_private_spaces_are_seen_with_their_labels() {
    let w = world().await;
    let (_, none) = w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await;
    assert_eq!(
        (&none["privateRecords"], &none["privateCounts"]),
        (&json!([]), &json!([]))
    );
    // Bob's story in Carol's private account's space, self-labelled, which
    // Grain's classifier labelled nudity and porn, then took porn back.
    let story = json!({"$type": "social.grain.story", "createdAt": NOW,
        "labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "sexual"}]}});
    let uri =
        format!("at:space/{CAROL}/social.grain.actor.private/self/{BOB}/social.grain.story/s1");
    w.index
        .writing(|db| {
            db.execute(
                "INSERT INTO private_record (account, did, collection, rkey, cid, value, created_at)
                 VALUES (?1, ?2, 'social.grain.story', 's1', ?3, ?4, ?5)",
                rusqlite::params![CAROL, BOB, cid(&uri), story.to_string(), NOW],
            )?;
            // An older one, unlabelled.
            db.execute(
                "INSERT INTO private_record (account, did, collection, rkey, cid, value, created_at)
                 VALUES (?1, ?2, 'social.grain.story', 's0', ?3, '{}', '2026-10-30T12:00:00.000Z')",
                rusqlite::params![CAROL, BOB, cid("s0")],
            )?;
            for (val, neg, cts) in [
                ("nudity", 0, NOW),
                ("porn", 0, NOW),
                ("porn", 1, "2026-10-31T12:01:00.000Z"),
            ] {
                db.execute(
                    "INSERT INTO private_content_label (account, uri, val, neg, cts, reason)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'story-nsfw')",
                    rusqlite::params![CAROL, uri, val, neg, cts],
                )?;
            }
            Ok::<_, rusqlite::Error>(())
        })
        .unwrap();

    let (code, out) = w.get(&w.admin, &format!("{SUBJECT}?did={BOB}")).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(out["records"], json!([]), "a private record is not public");
    assert_eq!(
        out["privateCounts"],
        json!([{"collection": "social.grain.story", "count": 2}])
    );
    let records = out["privateRecords"].as_array().unwrap();
    assert_eq!(records.len(), 2, "{out}");
    assert_eq!(records[1]["value"], json!({}));
    assert!(records[1].get("labels").is_none(), "{out}");
    let record = &records[0];
    assert_eq!(record["uri"], uri);
    assert_eq!(record["did"], BOB);
    assert_eq!(record["collection"], "social.grain.story");
    assert_eq!(record["cid"], cid(&uri));
    assert_eq!(record["value"], story);
    assert_eq!(record["indexedAt"], NOW);
    let labels = record["labels"].as_array().unwrap();
    let vals: Vec<(&str, &str)> = labels
        .iter()
        .map(|l| (l["val"].as_str().unwrap(), l["src"].as_str().unwrap()))
        .collect();
    assert_eq!(vals, [("nudity", AUD)], "a negated label does not stand");
    assert_eq!(labels[0]["uri"], uri);
    // Carol, whose space it is, wrote none of it.
    let (_, carol) = w.get(&w.admin, &format!("{SUBJECT}?did={CAROL}")).await;
    assert_eq!(carol["privateRecords"], json!([]));
}

#[tokio::test]
async fn a_reports_pictures_load_but_never_child_safetys() {
    const DAVE: &str = "did:plc:dave";
    let cdn = Cdn::new(Some("https://cdn.grain.test"), Some("00"), Some("00"))
        .unwrap()
        .with_spaces("https://grain.test", b"spaces");
    let w = world_with(cdn.clone()).await;
    w.index.track(DAVE).unwrap();
    w.index.set_handle(DAVE, "dave.test").unwrap();
    // A blob's CID is raw, as a blob ref holds it.
    let blob_cid =
        |n: &str| atproto::Cid::of_raw(format!("the picture {n}").as_bytes()).to_string();
    let blob = |n: &str| json!({"$type": "blob", "ref": {"$link": blob_cid(n)}, "mimeType": "image/jpeg", "size": 1});
    let ratio = json!({"width": 3, "height": 2});
    let photo = |n: &str, alt: &str| json!({"photo": blob(n), "alt": alt, "aspectRatio": ratio, "createdAt": NOW});
    let file = |subject: &str, did: &str, reason: &str| {
        let new = NewReport {
            subject,
            subject_did: did,
            label: "sexual",
            reason_type: Some(reason),
            reason: Some("look"),
            reported_by: &w.someone.did,
            created_at: NOW,
        };
        w.index.file_report(&new).unwrap().id
    };
    const SEXUAL: &str = "com.atproto.moderation.defs#reasonSexual";

    // Carol's photo, story, gallery and avatar, each reported.
    let fog = w.put(
        CAROL,
        "social.grain.photo",
        "p1",
        photo("fog", "Fog over the bay"),
    );
    let on_fog = file(&fog, CAROL, SEXUAL);
    let story = json!({"media": blob("story"), "aspectRatio": ratio, "createdAt": NOW});
    let story = w.put(CAROL, "social.grain.story", "s1", story);
    let on_story = file(&story, CAROL, SEXUAL);
    let video = json!({"media": {"$type": "blob", "ref": {"$link": blob_cid("clip")}, "mimeType": "video/mp4", "size": 1}, "aspectRatio": ratio, "createdAt": NOW});
    let video = w.put(CAROL, "social.grain.story", "s2", video);
    let on_video = file(&video, CAROL, SEXUAL);
    let gallery = w.gallery(CAROL, "g1", "Rocks");
    // Its second item is a photo of Dave's, whom a hold is about: left out.
    let daves = w.put(DAVE, "social.grain.photo", "d1", photo("dave", ""));
    let mut items = Vec::new();
    for (position, rkey) in ["r1", "d1", "r2", "r3", "r4"].into_iter().enumerate() {
        let item = match rkey {
            "d1" => daves.clone(),
            rkey => w.put(CAROL, "social.grain.photo", rkey, photo(rkey, "")),
        };
        let record =
            json!({"gallery": gallery, "item": item, "position": position, "createdAt": NOW});
        w.put(
            CAROL,
            "social.grain.gallery.item",
            &format!("i{position}"),
            record,
        );
        items.push(item);
    }
    let on_gallery = file(&gallery, CAROL, SEXUAL);
    let profile = json!({"displayName": "Carol", "avatar": blob("avatar"), "createdAt": NOW});
    let profile = w.put(CAROL, "social.grain.actor.profile", "self", profile);
    let on_carol = file(CAROL, CAROL, SEXUAL);
    let comment = json!({"text": "hi", "subject": gallery, "createdAt": NOW});
    let comment = w.put(CAROL, "social.grain.comment", "c1", comment);
    let on_comment = file(&comment, CAROL, SEXUAL);

    // A photo of Carol's in her private account's space, kept with its report.
    let space = format!("at:space/{CAROL}/social.grain.actor.private/self");
    let private = format!("{space}/{CAROL}/social.grain.photo/p9");
    let kept = json!([
        {"uri": private, "cid": cid(&private), "author": CAROL, "value": photo("private", "Tide"), "reported": true},
    ]);
    let new = NewReport {
        subject: &private,
        subject_did: CAROL,
        label: "sexual",
        reason_type: Some(SEXUAL),
        reason: None,
        reported_by: &w.someone.did,
        created_at: NOW,
    };
    let on_private = w
        .index
        .file_private_report(&new, &kept.to_string())
        .unwrap()
        .id;

    // Bob's photo, reported for the safety of a child, and for spam; and
    // Dave's, held as a known-CSAM match.
    let bobs = w.put(BOB, "social.grain.photo", "b1", photo("bob", ""));
    let csae = file(&bobs, BOB, "tools.ozone.report.defs#reasonChildSafetyCSAM");
    let on_bob = file(&bobs, BOB, SEXUAL);
    assert!(
        w.index
            .hold(&daves, DAVE, "a match", MODERATION, NOW)
            .unwrap()
    );

    let (status, out) = w.get(&w.admin, LIST).await;
    assert_eq!(status, 200, "{out}");
    let of = |id: i64| {
        let reports = out["reports"].as_array().unwrap();
        reports.iter().find(|r| r["id"] == id).unwrap().clone()
    };
    let thumb = |did: &str, n: &str| cdn.at(did, &blob_cid(n), THUMBNAIL);
    assert_eq!(
        of(on_fog)["pictures"],
        json!([{"uri": fog, "thumb": thumb(CAROL, "fog"), "alt": "Fog over the bay"}])
    );
    assert!(thumb(CAROL, "fog").starts_with("https://cdn.grain.test/"));
    assert_eq!(
        of(on_story)["pictures"],
        json!([{"uri": story, "thumb": thumb(CAROL, "story")}])
    );
    let first: Vec<Value> = [(0, "r1"), (2, "r2"), (3, "r3")]
        .into_iter()
        .map(|(i, n)| json!({"uri": items[i], "thumb": thumb(CAROL, n)}))
        .collect();
    assert_eq!(of(on_gallery)["pictures"], json!(first));
    assert_eq!(
        of(on_carol)["pictures"],
        json!([{"uri": profile, "thumb": cdn.at(CAROL, &blob_cid("avatar"), AVATAR)}])
    );
    let shown = of(on_private)["pictures"].clone();
    assert_eq!(shown[0]["uri"], private, "{shown}");
    assert_eq!(shown[0]["alt"], "Tide");
    let url = shown[0]["thumb"].as_str().unwrap();
    let signed = url
        .strip_prefix("https://grain.test/group-picture/")
        .unwrap();
    let (path, mac) = signed.rsplit_once('/').unwrap();
    let cid = blob_cid("private");
    assert!(
        path.starts_with(&format!("{CAROL}/private/{CAROL}/{cid}/")),
        "{url}"
    );
    assert!(cdn.space_signed(path, mac), "{url}");
    // Nothing to draw: a story's clip, a comment.
    for id in [on_video, on_comment] {
        assert!(of(id).get("pictures").is_none(), "{}", of(id));
    }
    // Nothing of child safety: not the report, nor any other on its
    // account, nor a hold.
    let held = out["reports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["hold"] == true)
        .unwrap()
        .clone();
    for report in [of(csae), of(on_bob), held] {
        assert!(report.get("pictures").is_none(), "{report}");
    }
}

#[tokio::test]
async fn a_report_says_when_what_it_is_about_is_no_longer_on_grain() {
    const ERIN: &str = "did:plc:erin";
    const FRANK: &str = "did:plc:frank";
    let w = world().await;
    for (did, handle) in [(ERIN, "erin.test"), (FRANK, "frank.test")] {
        w.index.track(did).unwrap();
        w.index.set_handle(did, handle).unwrap();
    }
    let blob = |n: &str| {
        let cid = atproto::Cid::of_raw(n.as_bytes()).to_string();
        json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1})
    };
    let ratio = json!({"width": 3, "height": 2});
    let photo =
        |n: &str| json!({"photo": blob(n), "alt": "", "aspectRatio": ratio, "createdAt": NOW});
    let file = |subject: &str, did: &str, reason: &str| {
        let new = NewReport {
            subject,
            subject_did: did,
            label: "sexual",
            reason_type: Some(reason),
            reason: None,
            reported_by: &w.someone.did,
            created_at: NOW,
        };
        w.index.file_report(&new).unwrap().id
    };
    const SEXUAL: &str = "com.atproto.moderation.defs#reasonSexual";

    // Carol's photo, gallery, story and comment, each reported, then
    // deleted; and a photo of hers she keeps.
    let gallery = w.gallery(CAROL, "g1", "Rocks");
    let made = [
        w.put(CAROL, "social.grain.photo", "p1", photo("fog")),
        gallery.clone(),
        w.put(
            CAROL,
            "social.grain.story",
            "s1",
            json!({"media": blob("story"), "aspectRatio": ratio, "createdAt": NOW}),
        ),
        w.put(
            CAROL,
            "social.grain.comment",
            "c1",
            json!({"text": "hi", "subject": gallery, "createdAt": NOW}),
        ),
    ];
    let deleted: Vec<i64> = made.iter().map(|uri| file(uri, CAROL, SEXUAL)).collect();
    for uri in &made {
        assert!(w.index.delete(uri).unwrap(), "{uri}");
    }
    let kept = w.put(CAROL, "social.grain.photo", "p2", photo("kept"));
    let on_kept = file(&kept, CAROL, SEXUAL);
    let on_carol = file(CAROL, CAROL, SEXUAL);

    // A photo in Carol's private account's space, kept with its report,
    // which the index no longer holds.
    let space = format!("at:space/{CAROL}/social.grain.actor.private/self");
    let private = format!("{space}/{CAROL}/social.grain.photo/p9");
    let records = json!([
        {"uri": private, "cid": cid(&private), "author": CAROL, "value": photo("private"), "reported": true},
    ]);
    let new = NewReport {
        subject: &private,
        subject_did: CAROL,
        label: "sexual",
        reason_type: Some(SEXUAL),
        reason: None,
        reported_by: &w.someone.did,
        created_at: NOW,
    };
    let on_private = w
        .index
        .file_private_report(&new, &records.to_string())
        .unwrap()
        .id;

    // Erin deleted her account, a photo of hers reported; Frank
    // deactivated his.
    let erins = w.put(ERIN, "social.grain.photo", "e1", photo("erin"));
    let on_erins = file(&erins, ERIN, SEXUAL);
    let on_erin = file(ERIN, ERIN, SEXUAL);
    w.index.purge(ERIN).unwrap();
    w.index.set_host_status(ERIN, Some("deleted")).unwrap();
    let on_frank = file(FRANK, FRANK, SEXUAL);
    w.index.set_host_status(FRANK, Some("deactivated")).unwrap();

    // Bob's photo, reported for the safety of a child and for spam, then
    // deleted: nothing said of either.
    let bobs = w.put(BOB, "social.grain.photo", "b1", photo("bob"));
    let csae = file(&bobs, BOB, "tools.ozone.report.defs#reasonChildSafetyCSAM");
    let on_bob = file(&bobs, BOB, SEXUAL);
    w.index.delete(&bobs).unwrap();

    let (status, out) = w.get(&w.admin, LIST).await;
    assert_eq!(status, 200, "{out}");
    let of = |id: i64| {
        let reports = out["reports"].as_array().unwrap();
        reports.iter().find(|r| r["id"] == id).unwrap().clone()
    };
    for id in deleted.into_iter().chain([on_private]) {
        assert_eq!(of(id)["subjectGone"], "notHeld", "{}", of(id));
    }
    for id in [on_erins, on_erin] {
        assert_eq!(of(id)["subjectGone"], "accountDeleted", "{}", of(id));
    }
    assert_eq!(of(on_frank)["subjectGone"], "accountDeactivated");
    for id in [on_kept, on_carol, csae, on_bob] {
        assert!(of(id).get("subjectGone").is_none(), "{}", of(id));
    }
    for id in [csae, on_bob] {
        assert!(of(id).get("pictures").is_none(), "{}", of(id));
    }
}
