//! grain-mcp driven by an MCP client, as an admin of grain-serve on a port
//! of its own, with service tokens from the reference PDS: everything it
//! does, and that nothing a child-safety report or label is about reaches
//! the client.

#[path = "../../grain/tests/common/mod.rs"]
mod net;

use grain::env::Ctx;
use grain_serve::App;
use grain_serve::index::moderation::NewReport;
use grain_serve::index::{Index, Label};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ReadResourceRequestParams};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const NOW: &str = "2026-10-31T12:00:00.000Z";
/// The appview's DID: one of where it serves would name its port, which
/// no atproto DID does.
const AUD: &str = "did:web:grain.test";
/// An account a child-safety report is about, and one with a `csae` label.
const BOB: &str = "did:plc:bob";
const DAVE: &str = "did:plc:dave";
/// An account with nothing about the safety of a child.
const CAROL: &str = "did:plc:carol";
/// What must never reach the client.
const SECRETS: &[&str] = &[
    "the words of the child-safety report",
    "a gallery a child-safety report is about",
    "a gallery of an account labeled csae",
    "a spam report on an account with a child-safety report",
];

struct World {
    base: String,
    index: Arc<Index>,
    dir: tempfile::TempDir,
}

async fn world(admin: &str) -> World {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    // A file, as the index is read by SQL on a connection of its own.
    let index = Arc::new(Index::open(&dir.path().join("index.db")).unwrap());
    let mut app = App::bare(net::ctx(&dir.path().join("serve"), &[]));
    app.index = Some(index.clone());
    app.did = Some(AUD.into());
    app.admins = vec![admin.to_string()];
    tokio::spawn(grain_serve::serve(listener, Arc::new(app)));
    for (did, handle, title) in [
        (BOB, "bob.test", SECRETS[1]),
        (DAVE, "dave.test", SECRETS[2]),
        (CAROL, "carol.test", "Carol's rocks"),
    ] {
        index.track(did).unwrap();
        index.set_handle(did, handle).unwrap();
        let uri = format!("at://{did}/social.grain.gallery/3l3qo2vuowo2a");
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        let record = json!({"$type": "social.grain.gallery", "title": title, "createdAt": NOW});
        index.put_at(&uri, &cid, &record, NOW).unwrap();
    }
    World { base, index, dir }
}

impl World {
    /// `account` on this machine, at this appview, logging in by password.
    fn ctx(&self, account: &net::Account) -> Ctx {
        net::ctx(
            &self.dir.path().join(&account.handle),
            &[
                ("GRAIN_APPVIEW", &self.base),
                ("GRAIN_APPVIEW_DID", AUD),
                ("GRAIN_IDENTIFIER", &account.did),
                ("GRAIN_PASSWORD", &account.password),
            ],
        )
    }
}

/// An MCP client of grain-mcp, keeping every text it is given.
struct Client {
    peer: rmcp::service::RunningService<rmcp::RoleClient, ()>,
    seen: Mutex<Vec<String>>,
}

impl Client {
    async fn of(ctx: Ctx) -> Client {
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            let running = grain_mcp::Server::new(ctx).serve(server_io).await.unwrap();
            let _ = running.waiting().await;
        });
        let peer = ().serve(client_io).await.unwrap();
        Client {
            peer,
            seen: Mutex::default(),
        }
    }

    /// The tool's text, and whether it was an error.
    async fn call(&self, tool: &str, args: Value) -> (String, bool) {
        let params = CallToolRequestParams::new(tool.to_string())
            .with_arguments(args.as_object().unwrap().clone());
        let res = self.peer.call_tool(params).await.unwrap();
        let text = res.content[0].as_text().unwrap().text.clone();
        self.seen.lock().unwrap().push(text.clone());
        (text, res.is_error == Some(true))
    }

    async fn json(&self, tool: &str, args: Value) -> Value {
        let (text, err) = self.call(tool, args).await;
        assert!(!err, "{tool}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// The tool's error.
    async fn refused(&self, tool: &str, args: Value) -> String {
        let (text, err) = self.call(tool, args).await;
        assert!(err, "{tool} was not refused: {text}");
        text
    }
}

#[tokio::test]
async fn an_admin_moderates_and_never_sees_what_child_safety_is_about() {
    let (admin, someone) = (net::account().await, net::account().await);
    let w = world(&admin.did).await;
    w.index
        .label(&Label {
            src: AUD.into(),
            uri: DAVE.into(),
            val: "csae".into(),
            neg: false,
            cts: NOW.into(),
            exp: None,
        })
        .unwrap();

    // Someone reports, by MCP too.
    let theirs = Client::of(w.ctx(&someone)).await;
    let args = json!({"subject": BOB, "reason": "child-safety", "text": SECRETS[0]});
    let csae = theirs.json("report", args).await["id"].as_i64().unwrap();
    let args = json!({"subject": CAROL, "reason": "spam", "text": "ads"});
    let spam = theirs.json("report", args).await["id"].as_i64().unwrap();
    let args = json!({"subject": BOB, "reason": "spam", "text": SECRETS[3]});
    let on_bob = theirs.json("report", args).await["id"].as_i64().unwrap();
    let why = theirs.refused("list_reports", json!({})).await;
    assert!(why.contains("is not an admin of this server"), "{why}");
    let why = theirs.refused("stats", json!({})).await;
    assert!(why.contains("is not an admin of this server"), "{why}");

    let c = Client::of(w.ctx(&admin)).await;

    // The tools say what they withhold.
    let tools = c.peer.list_all_tools().await.unwrap();
    for name in [
        "list_reports",
        "resolve_report",
        "takedown",
        "label",
        "account",
    ] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let about = tool.description.as_deref().unwrap_or_default();
        assert!(about.contains("child-safety"), "{name}: {about}");
        assert!(about.contains("grain command line"), "{name}: {about}");
    }
    let info = c.peer.peer_info().unwrap();
    let said = info.instructions.as_deref().unwrap();
    assert!(said.contains("never shown here"), "{said}");

    // A child-safety report is listed by its ids alone, and so is any
    // other report on its account.
    let listed = c.json("list_reports", json!({})).await;
    assert_eq!(listed["total"], 3);
    let reports = listed["reports"].as_array().unwrap();
    let of = |id: i64| reports.iter().find(|r| r["id"] == id).unwrap().clone();
    let (shown, plain) = (of(csae), of(spam));
    assert_eq!(shown["subject"], BOB);
    assert_eq!(shown["label"], "csae");
    assert_eq!(shown["status"], "open");
    assert_eq!(shown["withheld"], grain_mcp::HUMAN);
    assert!(shown.get("reason").is_none(), "{shown}");
    let beside = of(on_bob);
    assert_eq!(
        (&beside["label"], &beside["subjectDid"]),
        (&json!("spam"), &json!(BOB))
    );
    assert_eq!(beside["withheld"], grain_mcp::HUMAN);
    assert!(beside.get("reason").is_none(), "{beside}");
    assert_eq!(plain["reason"], "ads");
    let only = c
        .json("list_reports", json!({"label": "spam", "limit": 1}))
        .await;
    assert_eq!(only["reports"].as_array().unwrap().len(), 1);

    // An account with a child-safety report, or a csae label, is shown
    // without its records; one with neither, whole.
    for actor in [BOB, DAVE] {
        let account = c.json("account", json!({"actor": actor})).await;
        assert_eq!(account["childSafety"], true, "{account}");
        assert_eq!(account["withheld"], grain_mcp::HUMAN);
        assert!(account.get("records").is_none(), "{account}");
        assert_eq!(account["counts"][0]["count"], 1, "{account}");
    }
    let bob = c.json("account", json!({"actor": BOB})).await;
    let ids: Vec<&Value> = bob["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["id"])
        .collect();
    assert_eq!(ids.len(), 2, "{bob}");
    assert!(
        ids.contains(&&json!(csae)) && ids.contains(&&json!(on_bob)),
        "{bob}"
    );
    let carol = c.json("account", json!({"actor": CAROL})).await;
    assert_eq!(carol["childSafety"], false);
    assert_eq!(carol["records"][0]["value"]["title"], "Carol's rocks");
    assert_eq!(carol["reports"][0]["reason"], "ads");

    // A report child safety by its reason type alone, whatever label it
    // was filed under, is as much a person's.
    let by_reason = w
        .index
        .file_report(&NewReport {
            subject: DAVE,
            subject_did: DAVE,
            label: "other",
            reason_type: Some("tools.ozone.report.defs#reasonChildSafetyGroom"),
            reason: Some(SECRETS[0]),
            reported_by: &someone.did,
            created_at: NOW,
        })
        .unwrap()
        .id;
    let others = c.json("list_reports", json!({"label": "other"})).await;
    assert_eq!(others["reports"][0]["id"], by_reason);
    assert_eq!(others["reports"][0]["withheld"], grain_mcp::HUMAN);
    let args = json!({"id": by_reason, "action": "dismiss"});
    assert_eq!(c.refused("resolve_report", args).await, grain_mcp::HUMAN);
    assert_eq!(w.index.report(by_reason).unwrap().unwrap().status, "open");

    // Acting on child safety is for a person.
    for (tool, args) in [
        ("resolve_report", json!({"id": csae, "action": "resolve"})),
        ("resolve_report", json!({"id": csae, "action": "dismiss"})),
        ("resolve_report", json!({"id": on_bob, "action": "resolve"})),
        ("takedown", json!({"subject": BOB})),
        ("takedown", json!({"subject": DAVE, "applied": false})),
        (
            "takedown",
            json!({"subject": format!("at://{BOB}/social.grain.gallery/3l3qo2vuowo2a")}),
        ),
        ("label", json!({"subject": BOB, "val": "spam"})),
        ("label", json!({"subject": CAROL, "val": "csae"})),
        (
            "label",
            json!({"subject": DAVE, "val": "csae", "negate": true}),
        ),
    ] {
        assert_eq!(
            c.refused(tool, args.clone()).await,
            grain_mcp::HUMAN,
            "{tool} {args}"
        );
    }
    assert_eq!(w.index.report(csae).unwrap().unwrap().status, "open");

    // Everything else is the model's to do.
    let closed = c
        .json("resolve_report", json!({"id": spam, "action": "resolve"}))
        .await;
    assert_eq!(closed, json!({"id": spam, "status": "resolved"}));
    let why = c
        .refused("resolve_report", json!({"id": spam, "action": "maybe"}))
        .await;
    assert_eq!(why, "action is resolve or dismiss");
    let why = c
        .refused("resolve_report", json!({"id": spam, "action": "dismiss"}))
        .await;
    assert!(why.contains("ReportNotFound"), "{why}");
    // One it cannot read by its id is not closed: it fails closed.
    let why = c
        .refused("resolve_report", json!({"id": 999, "action": "dismiss"}))
        .await;
    assert!(why.starts_with("report 999 could not be read"), "{why}");
    assert!(why.contains("ReportNotFound"), "{why}");
    c.json("takedown", json!({"subject": CAROL})).await;
    let status = c.json("moderation_status", json!({"subject": CAROL})).await;
    assert_eq!(status["takedown"]["applied"], true);
    c.json("takedown", json!({"subject": CAROL, "applied": false}))
        .await;
    let labeled = c
        .json("label", json!({"subject": CAROL, "val": "nudity"}))
        .await;
    assert_eq!(
        labeled,
        json!({"subject": CAROL, "val": "nudity", "neg": false})
    );
    let labels = c.json("query_labels", json!({"patterns": [CAROL]})).await;
    let vals: Vec<&str> = labels["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["val"].as_str().unwrap())
        .collect();
    assert_eq!(vals, ["spam", "nudity"]);
    let defs = c.json("list_label_definitions", json!({})).await;
    assert_eq!(
        defs["definitions"].as_array().unwrap().len(),
        grain::labels::DEFINITIONS.len()
    );
    let stats = c.json("stats", json!({"days": 3})).await;
    assert_eq!(stats["days"].as_array().unwrap().len(), 3);
    assert!(stats["network"]["accounts"].is_i64(), "{stats}");
    // Every gallery, but those of the accounts a child-safety report or
    // label is about, which SECRETS holds: they never reach the client.
    let sql = "SELECT title FROM gallery ORDER BY title";
    let found = c.json("query", json!({"sql": sql})).await;
    assert_eq!(found["rows"], json!([{"title": "Carol's rocks"}]));
    for table in ["report", "label", "oauth_key"] {
        let args = json!({"sql": format!("SELECT * FROM {table}")});
        let why = c.refused("query", args).await;
        assert!(
            why.contains("is not a table a query may read"),
            "{table}: {why}"
        );
    }

    // Nothing a child-safety report or label is about was ever said.
    let seen = c.seen.lock().unwrap().join("\n") + &theirs.seen.lock().unwrap().join("\n");
    for secret in SECRETS {
        assert!(!seen.contains(secret), "{secret} reached the client");
    }
}

#[tokio::test]
async fn reports_are_drawn_as_a_contact_sheet_with_no_picture_of_child_safety() {
    let admin = net::account().await;
    let w = world(&admin.did).await;
    let blob = |of: &str| atproto::Cid::of_raw(of.as_bytes()).to_string();
    let (carols, bobs) = (blob("carol's picture"), blob("bob's picture"));
    let photo = |did: &str, cid: &str| {
        let uri = format!("at://{did}/social.grain.photo/3l3qo2vuowo2b");
        let record = json!({"$type": "social.grain.photo", "alt": "",
            "photo": {"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1},
            "aspectRatio": {"width": 3, "height": 2}, "createdAt": NOW});
        let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
        w.index.put_at(&uri, &cid, &record, NOW).unwrap();
        uri
    };
    let file = |subject: &str, did: &str, label: &str, reason_type: &str| {
        let new = NewReport {
            subject,
            subject_did: did,
            label,
            reason_type: Some(reason_type),
            reason: Some("look"),
            reported_by: &admin.did,
            created_at: NOW,
        };
        w.index.file_report(&new).unwrap().id
    };
    const SEXUAL: &str = "com.atproto.moderation.defs#reasonSexual";
    let on_carol = file(&photo(CAROL, &carols), CAROL, "sexual", SEXUAL);
    let bobs_photo = photo(BOB, &bobs);
    let csae = file(
        &bobs_photo,
        BOB,
        "csae",
        "tools.ozone.report.defs#reasonChildSafetyCSAM",
    );
    let on_bob = file(&bobs_photo, BOB, "sexual", SEXUAL);
    // Photos no longer on grain: Carol's, and one of Bob's reported for the
    // safety of a child.
    let gone = |did: &str| format!("at://{did}/social.grain.photo/3l3qo2vuowo2z");
    let on_gone = file(&gone(CAROL), CAROL, "sexual", SEXUAL);
    let csae_gone = file(
        &gone(BOB),
        BOB,
        "csae",
        "tools.ozone.report.defs#reasonChildSafetyCSAM",
    );

    let c = Client::of(w.ctx(&admin)).await;

    // list_reports names the page it is drawn with, and answers its JSON
    // as structuredContent too.
    let tools = c.peer.list_all_tools().await.unwrap();
    let list = tools.iter().find(|t| t.name == "list_reports").unwrap();
    let meta = list.meta.as_ref().map(|m| Value::Object(m.0.clone()));
    assert_eq!(
        meta,
        Some(json!({"ui": {"resourceUri": grain_mcp::SHEET_URI}}))
    );
    let params = CallToolRequestParams::new("list_reports").with_arguments(Default::default());
    let res = c.peer.call_tool(params).await.unwrap();
    let text = res.content[0].as_text().unwrap().text.clone();
    let listed = res.structured_content.unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), listed);
    let reports = listed["reports"].as_array().unwrap();
    let of = |id: i64| reports.iter().find(|r| r["id"] == id).unwrap();
    let thumb = format!("https://cdn.bsky.app/img/feed_thumbnail/plain/{CAROL}/{carols}@jpeg");
    assert_eq!(of(on_carol)["pictures"][0]["thumb"], thumb);
    // No picture of child safety: not the report, nor another on its account.
    for id in [csae, on_bob] {
        assert!(of(id).get("pictures").is_none(), "{}", of(id));
        assert_eq!(of(id)["withheld"], grain_mcp::HUMAN);
    }
    // Whether what a report is about is gone passes through, but never
    // for one withheld.
    assert_eq!(of(on_gone)["subjectGone"], "notHeld", "{}", of(on_gone));
    assert_eq!(of(csae_gone)["withheld"], grain_mcp::HUMAN);
    for id in [csae, on_bob, csae_gone, on_carol] {
        assert!(of(id).get("subjectGone").is_none(), "{}", of(id));
    }
    assert!(!text.contains(&bobs), "{text}");

    // The page, listed and served as an MCP App's, loading pictures from
    // the appview and the CDN it draws them at, Bluesky's here.
    let resources = c.peer.list_all_resources().await.unwrap();
    let sheet = resources
        .iter()
        .find(|r| r.uri == grain_mcp::SHEET_URI)
        .unwrap();
    assert_eq!(sheet.mime_type.as_deref(), Some(grain_mcp::APP_MIME));
    let read = ReadResourceRequestParams::new(grain_mcp::SHEET_URI);
    let read = c.peer.read_resource(read).await.unwrap();
    let page = serde_json::to_value(&read.contents[0]).unwrap();
    assert_eq!(page["uri"], grain_mcp::SHEET_URI);
    assert_eq!(page["mimeType"], grain_mcp::APP_MIME);
    assert!(!page["text"].as_str().unwrap().is_empty());
    assert_eq!(
        page["_meta"]["ui"]["csp"],
        json!({"resourceDomains": [w.base, "https://cdn.bsky.app"]})
    );
    let nothing = ReadResourceRequestParams::new("ui://grain-mcp/nothing.html");
    assert!(c.peer.read_resource(nothing).await.is_err());
}

#[tokio::test]
async fn automatic_actions_are_listed_undone_and_confirmed_but_child_safety_is_withheld() {
    /// What a known-CSAM hold, and a label on an account with a csae
    /// label, said: never to reach the client.
    const WITHHELD: [&str; 2] = [
        "Arachnid Shield: known CSAM, exact match",
        "nsfw: porn on an account labeled csae",
    ];
    let admin = net::account().await;
    let w = world(&admin.did).await;
    let now = grain::keys::now_iso();
    let gallery = |did: &str| format!("at://{did}/social.grain.gallery/3l3qo2vuowo2a");
    let threshold = "report-threshold: reported by 3 established accounts within 24 hours";
    let repeat = "repeat-offender: 3 of its records posted within 7 days labelled porn or sexual";
    let given = [
        (gallery(CAROL), "porn", "nsfw: porn 0.97"),
        (gallery(CAROL), "!hide", threshold),
        (CAROL.to_string(), "sexual", repeat),
        (gallery(DAVE), "porn", WITHHELD[1]),
    ];
    for (uri, val, reason) in &given {
        assert!(w.index.auto_label(AUD, uri, val, reason, &now).unwrap());
    }
    w.index
        .label(&Label {
            src: AUD.into(),
            uri: DAVE.into(),
            val: "csae".into(),
            neg: false,
            cts: now.clone(),
            exp: None,
        })
        .unwrap();
    let report = |subject: &str, label: &str| {
        let new = NewReport {
            subject,
            subject_did: CAROL,
            label,
            reason_type: None,
            reason: Some(repeat),
            reported_by: AUD,
            created_at: &now,
        };
        w.index.file_report(&new).unwrap().id
    };
    let on_gallery = report(&gallery(CAROL), "spam");
    let on_carol = report(CAROL, "sexual");
    assert!(
        w.index
            .hold(&gallery(BOB), BOB, WITHHELD[0], AUD, &now)
            .unwrap()
    );

    let c = Client::of(w.ctx(&admin)).await;
    let tools = c.peer.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "list_automatic_actions");
    let about = tool.unwrap().description.as_deref().unwrap_or_default();
    assert!(about.contains("grain command line"), "{about}");
    let info = c.peer.peer_info().unwrap();
    let said = info.instructions.as_deref().unwrap();
    assert!(said.contains("list_automatic_actions"), "{said}");

    // Everything grain did, newest first, a known-CSAM hold and what
    // stands on an account that is child safety by ids and dates alone.
    let listed = c.json("list_automatic_actions", json!({})).await;
    let actions = listed["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 5, "{listed}");
    let of = |subject: &str, val: &str| {
        let found = actions
            .iter()
            .find(|a| a["subject"] == subject && (a["val"] == val || a.get("val").is_none()));
        found
            .unwrap_or_else(|| panic!("{subject} {val}: {listed}"))
            .clone()
    };
    let hold = of(&gallery(BOB), "csae");
    assert_eq!(hold["kind"], "csamHold");
    assert_eq!(hold["withheld"], grain_mcp::HUMAN);
    assert!(hold["id"].as_str().unwrap().starts_with("hold:"), "{hold}");
    assert!(
        hold["createdAt"].is_string() && hold.get("reason").is_none(),
        "{hold}"
    );
    let dave = of(&gallery(DAVE), "porn");
    assert_eq!(dave["withheld"], grain_mcp::HUMAN);
    assert_eq!(dave["childSafety"], true);
    let classified = of(&gallery(CAROL), "porn");
    assert_eq!(
        (
            &classified["kind"],
            &classified["reason"],
            &classified["state"]
        ),
        (
            &json!("classifier"),
            &json!("nsfw: porn 0.97"),
            &json!("standing")
        )
    );
    assert_eq!(of(&gallery(CAROL), "!hide")["report"], on_gallery);
    assert_eq!(of(CAROL, "sexual")["kind"], "repeatOffender");

    // By kind and by time.
    let held = c
        .json("list_automatic_actions", json!({"kind": "csamHold"}))
        .await;
    assert_eq!(held["actions"].as_array().unwrap().len(), 1);
    let later = json!({"since": "2999-01-01T00:00:00Z"});
    let none = c.json("list_automatic_actions", later).await;
    assert!(none["actions"].as_array().unwrap().is_empty());
    let page = c.json("list_automatic_actions", json!({"limit": 2})).await;
    let cursor = page["cursor"].as_str().unwrap();
    let next = c
        .json(
            "list_automatic_actions",
            json!({"limit": 3, "cursor": cursor}),
        )
        .await;
    assert_eq!(next["actions"].as_array().unwrap().len(), 3);
    let holds = c.json("list_reports", json!({"kind": "hold"})).await;
    assert_eq!(holds["reports"][0]["hold"], true);
    assert_eq!(holds["reports"][0]["withheld"], grain_mcp::HUMAN);
    let appeals = c.json("list_reports", json!({"kind": "appeal"})).await;
    assert_eq!(appeals["total"], 0);
    let recent = json!({"since": "2000-01-01T00:00:00Z", "until": "2999-01-01T00:00:00Z"});
    assert_eq!(c.json("list_reports", recent).await["total"], 3);

    // Undone for good, and confirmed by resolving its report.
    let undo = json!({"subject": CAROL, "val": "sexual", "negate": true});
    c.json("label", undo).await;
    let args = json!({"id": on_gallery, "action": "resolve"});
    c.json("resolve_report", args).await;
    let listed = c.json("list_automatic_actions", json!({})).await;
    let state = |subject: &str, val: &str| {
        let actions = listed["actions"].as_array().unwrap();
        let found = actions
            .iter()
            .find(|a| a["subject"] == subject && a["val"] == val);
        found.unwrap()["state"].clone()
    };
    assert_eq!(state(CAROL, "sexual"), "negated");
    assert_eq!(state(&gallery(CAROL), "!hide"), "confirmed");
    assert!(!w.index.labeled(AUD, CAROL, "sexual").unwrap());
    let rules = grain_serve::automatic::Rules::default();
    assert!(!w.index.repeat_offender(AUD, CAROL, &rules, &now).unwrap());
    // grain's own report of it waits on no one any more.
    assert_eq!(
        w.index.report(on_carol).unwrap().unwrap().status,
        "dismissed"
    );

    // What concerns the safety of a child is not undone here.
    let args = json!({"subject": DAVE, "val": "porn", "negate": true});
    assert_eq!(c.refused("label", args).await, grain_mcp::HUMAN);
    let private =
        format!("at:space/{DAVE}/social.grain.actor.private/self/{DAVE}/social.grain.story/s1");
    let args = json!({"subject": private, "val": "nudity", "negate": true});
    assert_eq!(c.refused("label", args).await, grain_mcp::HUMAN);
    // A whole space is its owner's, and so refused for the same reason.
    let space = format!("at:space/{DAVE}/social.grain.actor.private/self");
    let args = json!({"subject": space, "val": "nudity", "negate": true});
    assert_eq!(c.refused("label", args).await, grain_mcp::HUMAN);
    let args = json!({"subject": "at:space/nope", "val": "nudity", "negate": true});
    let why = c.refused("label", args).await;
    assert!(why.starts_with("at:space/nope"), "{why}");

    let seen = c.seen.lock().unwrap().join("\n");
    for secret in WITHHELD {
        assert!(!seen.contains(secret), "{secret} reached the client");
    }
}

#[tokio::test]
async fn with_no_login_a_tool_says_so() {
    let w = world("did:plc:nobody").await;
    let dir = w.dir.path().join("nobody");
    let c = Client::of(net::ctx(&dir, &[("GRAIN_APPVIEW", &w.base)])).await;
    assert_eq!(
        c.refused("list_label_definitions", json!({})).await,
        "not logged in"
    );
}

#[test]
fn the_binary_takes_no_arguments() {
    let bin = env!("CARGO_BIN_EXE_grain-mcp");
    let out = std::process::Command::new(bin)
        .arg("--nope")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        "usage: grain-mcp"
    );
    // With no client on stdin, it ends.
    let out = std::process::Command::new(bin)
        .stdin(std::process::Stdio::null())
        .env("GRAIN_CONFIG_DIR", tempfile::tempdir().unwrap().path())
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(2), "{out:?}");
}
