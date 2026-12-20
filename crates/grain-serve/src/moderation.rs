//! Moderation, as atproto has it: reports in, labels and takedowns out.
//!
//! Anyone signed in reports an account or a record
//! (`com.atproto.moderation.createReport`), with a service token from
//! their PDS; the report is filed under the label its
//! reason asks for ([`grain::labels::label_for`]). Anyone reads the labels
//! grain gives out (`com.atproto.label.queryLabels`), and what each of them
//! means (`social.grain.moderation.describeLabels`), as a Bluesky labeler's
//! service record says. An account's labels name it by its bare DID, never
//! `at://<did>`, as Bluesky's do.
//!
//! A report may name a message in a conversation
//! (`social.grain.chat.defs#messageRef`, its `at:space/` URI and CID), as
//! Bluesky's DMs name one: taken only from an account that may read the
//! conversation as Grain shows it, and kept with the message and those
//! sent around it ([`AROUND`]) as Grain holds them then, so that its
//! author unsending it erases nothing a moderator needs, and they see it
//! in context. Grain's labeler never labels what a space holds, as a
//! label anyone may query would say it exists: what is done about one is
//! Grain's own (`chat_takedown`). So too for a record in a private
//! account's space (`social.grain.actor.defs#privateRecordRef`), kept with
//! what a moderator needs of it, and taken down by `private_takedown`
//! ([`private`]).
//!
//! The admins, the accounts `GRAIN_ADMIN_DIDS` names, each calling with a
//! service token for the method from their own PDS, and only so:
//!
//! - list reports and close them (`social.grain.admin.listReports`,
//!   `resolveReport`), resolving one giving out the label it asked for,
//!   or, for a message, taking it down;
//! - list what grain did of its own (`social.grain.admin.listAutomaticActions`,
//!   [`crate::automatic`]), each undone by negating its label and
//!   confirmed by resolving its report;
//! - take an account or a record down and put it back
//!   (`com.atproto.admin.updateSubjectStatus`, `getSubjectStatus`): an
//!   account by `takedown`, which every read leaves out, and a `!takedown`
//!   label on it; a record by the `!takedown` label alone, which every
//!   read leaves out, a list or one asked for by its URI; in a
//!   conversation, a message (`#messageRef`), an account's messages there
//!   or the conversation itself (`social.grain.chat.defs#convoRef`), by
//!   `chat_takedown` alone, which its reads leave out;
//! - give out labels and negate them (`social.grain.admin.applyLabel`,
//!   `negateLabel`), of the ones grain defines
//!   (`social.grain.admin.listLabelDefinitions`) or atproto's own;
//! - see what an account's moderation stands at
//!   (`social.grain.admin.getReviewSubject`): its labels and its records',
//!   the reports against them, a sample of its records, and whether any of
//!   it touches the safety of children;
//! - have accounts tracked and their repos read, as for one the relays
//!   never told us of (`social.grain.admin.addRepos`), or read again
//!   (`resyncRepos`): the backfill reads what the index queues;
//! - read how Grain is used (`social.grain.admin.getUsage`,
//!   [`crate::usage`]).

use crate::App;
use crate::cdn;
use crate::chat;
use crate::index::automatic::{ActionFilter, After, Source, kind};
use crate::index::chat::{Held, MESSAGE, message_uri};
use crate::index::moderation::{APPEALS, Filter, KINDS, NewReport, Report, TAKEDOWN};
use crate::index::{Index, Label, record_uri};
use crate::private::moderation as private;
use crate::read::Params;
use crate::xrpc::Failure;
use atproto::space::{SpaceRecordUri, SpaceRef};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use grain::{labels, lexicon};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

pub use grain::moderation::{
    ADD_REPOS, APPLY_LABEL, CREATE_REPORT, DESCRIBE_LABELS, GET_REPORT, GET_STATUS, GET_SUBJECT,
    LIST_ACTIONS, LIST_DEFINITIONS, LIST_REPORTS, NEGATE_LABEL, QUERY_LABELS, RESOLVE_REPORT,
    RESYNC_REPOS, UPDATE_STATUS,
};

/// The most repos `addRepos` and `resyncRepos` take at once.
const REPOS_AT_ONCE: usize = 100;

const REPO_REF: &str = "com.atproto.admin.defs#repoRef";
const STRONG_REF: &str = "com.atproto.repo.strongRef";
const MESSAGE_REF: &str = "social.grain.chat.defs#messageRef";
const CONVO_REF: &str = "social.grain.chat.defs#convoRef";

/// How many of the messages sent before a reported one, and after it, its
/// report keeps, as `chat.bsky.moderation.getMessageContext` shows them.
pub const AROUND: usize = 5;

/// How many of each collection's records `getReviewSubject` samples.
const SAMPLED: usize = 6;
/// The most graphemes a report's `reason` holds, as its lexicon bounds it.
const REASON_GRAPHEMES: usize = 2000;
/// The longest a label's value may be, as `applyLabel` bounds it.
const LABEL_LENGTH: usize = 128;

/// `router` with the moderation methods.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    let at = |nsid: &str| format!("/xrpc/{nsid}");
    router
        .route(&at(CREATE_REPORT), post(create_report))
        .route(&at(QUERY_LABELS), get(query_labels))
        .route(&at(DESCRIBE_LABELS), get(describe_labels))
        .route(&at(UPDATE_STATUS), post(update_subject_status))
        .route(&at(GET_STATUS), get(get_subject_status))
        .route(&at(LIST_REPORTS), get(list_reports))
        .route(&at(LIST_ACTIONS), get(list_automatic_actions))
        .route(&at(GET_REPORT), get(get_report))
        .route(&at(RESOLVE_REPORT), post(resolve_report))
        .route(&at(APPLY_LABEL), post(apply_label))
        .route(&at(NEGATE_LABEL), post(negate_label))
        .route(&at(LIST_DEFINITIONS), get(list_definitions))
        .route(&at(ADD_REPOS), post(add_repos))
        .route(&at(RESYNC_REPOS), post(resync_repos))
        .route(&at(GET_SUBJECT), get(get_review_subject))
}

/// `app`'s index, or the method refused where it keeps none.
pub(crate) fn index(app: &App) -> Result<&Index, Failure> {
    let why = "this server keeps no index";
    let none = || Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
    app.index.as_deref().ok_or_else(none)
}

fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(body).map_err(|e| Failure::invalid(format!("the input: {e}")))
}

/// The admin calling `lxm`, with a service token for it from their PDS,
/// and the DID this server gives out labels as: its own. A caller who is
/// not an admin is refused, as is one who sends no token.
pub(crate) async fn admin<'a>(
    app: &'a App,
    headers: &HeaderMap,
    lxm: &str,
) -> Result<(String, &'a str), Failure> {
    if !headers.contains_key(axum::http::header::AUTHORIZATION) {
        return Err(Failure::authentication_required());
    }
    let did = crate::viewer::viewer(app, headers, lxm).await?;
    let did = did.ok_or_else(Failure::authentication_required)?;
    if !app.admins.contains(&did) {
        let why = format!("{did} is not an admin of this server");
        return Err(Failure::new(StatusCode::FORBIDDEN, "Forbidden", why));
    }
    // What an admin reads (reports, who made them, a subject's status) is
    // for no cache to keep.
    crate::viewer::unshared();
    // A token for this server names its DID, so an admin's call has one.
    let src = app.did.as_deref().unwrap_or_default();
    Ok((did, src))
}

/// What a report or takedown is about, as its input names it: an account
/// (`repoRef`) or a record (`strongRef`); as `(subject, its account)`,
/// the subject an account's bare DID or a record's AT-URI.
fn subject(subject: &Value) -> Result<(String, String), Failure> {
    let wrong = || Failure::invalid(format!("a subject is a {REPO_REF} or a {STRONG_REF}"));
    match subject["$type"].as_str() {
        Some(REPO_REF) => {
            let did = subject["did"]
                .as_str()
                .filter(|d| atproto::syntax::is_did(d));
            let did = did.ok_or_else(|| Failure::invalid("a repoRef names a valid did"))?;
            Ok((did.to_string(), did.to_string()))
        }
        Some(STRONG_REF) => {
            let uri = subject["uri"].as_str().unwrap_or_default();
            let (did, _, _) = record_uri(uri)
                .ok_or_else(|| Failure::invalid("a strongRef names a record's at-uri"))?;
            let cid = subject["cid"]
                .as_str()
                .filter(|c| atproto::lexicon::is_cid_string(c));
            cid.ok_or_else(|| Failure::invalid("a strongRef names a valid cid"))?;
            Ok((uri.to_string(), did.to_string()))
        }
        _ => Err(wrong()),
    }
}

/// The message `uri` names, if it names one in a conversation.
fn named_message(uri: &str) -> Option<SpaceRecordUri> {
    let at = SpaceRecordUri::parse(uri).ok();
    at.filter(|a| a.space.kind == chat::KIND && a.collection == MESSAGE)
}

/// The message `uri` names, if it names one in a conversation: as
/// `(its conversation's space, its URI)`.
fn chat_message(uri: &str) -> Option<(String, String)> {
    let at = named_message(uri)?;
    let space = at.space.to_string();
    let uri = message_uri(&space, &at.author, &at.rkey);
    Some((space, uri))
}

/// What in a conversation an admin's `subject` names, as `chat_takedown`
/// keeps it: a message (`#messageRef`) by its URI, an account's messages
/// there (`#convoRef` naming an `author`) by its DID, or the conversation
/// (`#convoRef`) by its space; as `(its space, what)`. None for a subject
/// of another kind.
fn chat_subject(subject: &Value) -> Result<Option<(String, String)>, Failure> {
    match subject["$type"].as_str() {
        Some(MESSAGE_REF) => {
            let named = chat_message(subject["uri"].as_str().unwrap_or_default());
            let why = "a messageRef names a message's at:space/ URI";
            named.map(Some).ok_or_else(|| Failure::invalid(why))
        }
        Some(CONVO_REF) => {
            let convo = subject["convo"].as_str().unwrap_or_default();
            let space = SpaceRef::parse(convo).ok().filter(|s| s.kind == chat::KIND);
            let why = "a convoRef names a conversation's at:space/ URI";
            let space = space.ok_or_else(|| Failure::invalid(why))?.to_string();
            match subject.get("author") {
                None => Ok(Some((space.clone(), space))),
                Some(author) => match author.as_str().filter(|d| atproto::syntax::is_did(d)) {
                    Some(did) => Ok(Some((space, did.to_string()))),
                    None => Err(Failure::invalid("a convoRef's author is a did")),
                },
            }
        }
        _ => Ok(None),
    }
}

/// What `by`'s report of the message `subject` (`#messageRef`) is about:
/// `(its URI, its author, it and those around it as a JSON array)`.
/// Refused unless `by` may read its conversation as Grain shows it, and
/// Grain holds the message, shown or not.
fn reported_message(
    app: &App,
    index: &Index,
    by: &str,
    subject: &Value,
) -> Result<(String, String, String), Failure> {
    let cid = subject["cid"].as_str();
    let cid = cid.filter(|c| atproto::lexicon::is_cid_string(c));
    let at = named_message(subject["uri"].as_str().unwrap_or_default());
    let why = "a messageRef names a message's at:space/ URI and a valid cid";
    let at = at
        .filter(|_| cid.is_some())
        .ok_or_else(|| Failure::invalid(why))?;
    let space = at.space.to_string();
    let seen = index.read(|db| chat::read::convo_view(&chat::reader(app, db, by), by, &space));
    if seen?.is_none() {
        return Err(chat::read::convo_not_found());
    }
    let around = index.chat_around(&space, &at.author, &at.rkey, AROUND)?;
    let around = around.ok_or_else(|| {
        let why = "Grain holds no such message";
        Failure::new(StatusCode::BAD_REQUEST, "MessageNotFound", why)
    })?;
    let uri = message_uri(&space, &at.author, &at.rkey);
    let views: Vec<Value> = around
        .iter()
        .map(|m| reported_view(&space, m, &uri))
        .collect();
    Ok((uri, at.author, Value::from(views).to_string()))
}

/// `m`, a message of `space`'s, as `social.grain.admin.defs#reportedMessage`:
/// the one reported where its URI is `reported`.
fn reported_view(space: &str, m: &Held, reported: &str) -> Value {
    let uri = message_uri(space, &m.author, &m.rkey);
    let mut view = json!({
        "uri": uri,
        "cid": m.cid,
        "author": m.author,
        "text": m.text,
        "sentAt": m.sent_at,
        "reported": uri == reported,
    });
    let facets = m.facets.as_deref().map(serde_json::from_str::<Value>);
    if let Some(Ok(facets)) = facets {
        view["facets"] = facets;
    }
    let embed = m.embed.as_deref().map(serde_json::from_str::<Value>);
    if let Some(Ok(embed)) = embed {
        view["embed"] = embed;
    }
    view
}

/// `report` as `social.grain.admin.defs#reportView`.
pub fn report_view(report: &Report) -> Value {
    let mut view = json!({
        "id": report.id,
        "subject": report.subject,
        "subjectDid": report.subject_did,
        "label": report.label,
        "reportedBy": report.reported_by,
        "status": report.status,
        "createdAt": report.created_at,
    });
    let optional = [
        ("reasonType", &report.reason_type),
        ("reason", &report.reason),
        ("reportedByHandle", &report.reported_by_handle),
        ("resolvedBy", &report.resolved_by),
        ("resolvedAt", &report.resolved_at),
    ];
    for (name, value) in optional {
        if let Some(value) = value {
            view[name] = value.as_str().into();
        }
    }
    let messages = report
        .messages
        .as_deref()
        .map(serde_json::from_str::<Value>);
    if let Some(Ok(messages)) = messages {
        view["messages"] = messages;
    }
    let records = report.records.as_deref().map(serde_json::from_str::<Value>);
    if let Some(Ok(records)) = records {
        view["records"] = records;
    }
    if report.hold {
        view["hold"] = true.into();
    }
    view
}

/// Whether an admin's browser may be shown what `report` is about, its
/// pictures and whether it is gone: not for a report about the safety of
/// a child, a hold, or any report on an account that a child-safety
/// report or label is about ([`Index::child_safety`]), which only a
/// person sees, with the grain command line. `cleared` keeps what was
/// found of each account, for the next report.
fn shown(
    index: &Index,
    report: &Report,
    cleared: &mut HashMap<String, bool>,
) -> rusqlite::Result<bool> {
    Ok(!report.child_safety() && !report.hold && clear(index, cleared, &report.subject_did)?)
}

/// Whether no child-safety report or label is about the account `did`,
/// as `cleared` keeps it once found.
fn clear(index: &Index, cleared: &mut HashMap<String, bool>, did: &str) -> rusqlite::Result<bool> {
    if let Some(clear) = cleared.get(did) {
        return Ok(*clear);
    }
    let clear = !index.child_safety(did)?;
    cleared.insert(did.to_string(), clear);
    Ok(clear)
}

/// `social.grain.admin.defs#reportView.subjectGone`: an account, or the
/// author of a record, that its host was found to have deleted.
const ACCOUNT_DELETED: &str = "accountDeleted";
/// An account its host holds deactivated, which it may undo.
const ACCOUNT_DEACTIVATED: &str = "accountDeactivated";
/// A record the index does not hold now, not knowing why.
const NOT_HELD: &str = "notHeld";

/// Whether what `report` is about is gone from grain, and as what
/// (`social.grain.admin.defs#reportView.subjectGone`), as the index
/// knows it now: an account by what its host last said of it, and a
/// record, public or in a private account's or close friends' space, by
/// the index holding none at its URI, its author's account deleted or
/// not. The index keeps no lasting mark of a record's deletion
/// (`record_rev`'s goes once backfill passes it), so a record not held
/// is not said to be deleted unless its account is. None for one it
/// holds, and for what it cannot say of: a message, a space, a record of
/// a collection it keeps no table of.
fn subject_gone(index: &Index, report: &Report) -> rusqlite::Result<Option<&'static str>> {
    let subject = report.subject.as_str();
    if atproto::syntax::is_did(subject) {
        return Ok(match index.host_status(subject)?.as_deref() {
            Some("deleted") => Some(ACCOUNT_DELETED),
            Some("deactivated") => Some(ACCOUNT_DEACTIVATED),
            _ => None,
        });
    }
    let (held, author) = match private::named(subject) {
        Some((kind, at)) => {
            let (account, collection) = (&at.space.authority, &at.collection);
            let held = index.private_held(kind, account, &at.author, collection, &at.rkey)?;
            (Some(held.is_some()), at.author)
        }
        None => {
            let table = crate::index::record_uri(subject)
                .and_then(|(_, collection, _)| crate::index::records::table_of(collection));
            let held = table.map(|table| index.holds(table, subject)).transpose()?;
            (held, report.subject_did.clone())
        }
    };
    if held != Some(false) {
        return Ok(None);
    }
    Ok(match index.host_status(&author)?.as_deref() {
        Some("deleted") => Some(ACCOUNT_DELETED),
        _ => Some(NOT_HELD),
    })
}

/// The most pictures a report shows of what it is about: a gallery's
/// first photos, or those kept with a report of a record in a space.
const PICTURES: usize = 4;

/// The pictures of what `report` is about, one [`shown`], at URLs its
/// admin loads (`social.grain.admin.defs#reportedPicture`), each signed
/// as grain's clients are given it: at the CDN, or for a record in a
/// private account's or close friends' space, kept with its report or,
/// for a report that keeps none (a classifier's), as the index holds it
/// now, at grain-serve's own address for a while
/// ([`crate::cdn::Cdn::space_url`]). None by an account a child-safety
/// report or label is about ([`clear`]).
fn report_pictures(
    app: &App,
    index: &Index,
    report: &Report,
    cleared: &mut HashMap<String, bool>,
) -> Result<Vec<Value>, Failure> {
    let mut pictures = Vec::new();
    let kept: Option<Vec<Value>> = match (&report.records, private::named(&report.subject)) {
        (Some(kept), _) => Some(serde_json::from_str(kept).unwrap_or_default()),
        (None, Some((kind, at))) => {
            let (account, collection) = (&at.space.authority, &at.collection);
            let held = index.private_held(kind, account, &at.author, collection, &at.rkey)?;
            let value = held.and_then(|h| serde_json::from_str::<Value>(&h.value).ok());
            let held = value.map(|value| json!({"uri": report.subject, "value": value}));
            Some(held.into_iter().collect())
        }
        (None, None) => None,
    };
    if let Some(kept) = kept {
        for (author, picture) in kept.iter().filter_map(|r| space_picture(app, r)) {
            if clear(index, cleared, &author)? {
                pictures.push(picture);
            }
        }
        pictures.truncate(PICTURES);
        return Ok(pictures);
    }
    for found in index.pictures_of(&report.subject, PICTURES)? {
        let preset = if found.avatar {
            cdn::AVATAR
        } else {
            cdn::THUMBNAIL
        };
        let thumb = app.cdn.url(&found.did, &found.blob, preset);
        if let (Some(thumb), true) = (thumb, clear(index, cleared, &found.did)?) {
            pictures.push(picture_view(&found.uri, thumb, found.alt.as_deref()));
        }
    }
    Ok(pictures)
}

/// `record`, one kept with a report of a record in a private account's
/// space (`social.grain.admin.defs#reportedRecord`), as a picture of it at
/// grain-serve's own address, signed for a while, and its author: none
/// for one with no picture (a story's clip neither).
fn space_picture(app: &App, record: &Value) -> Option<(String, Value)> {
    let uri = record["uri"].as_str()?;
    let at = SpaceRecordUri::parse(uri).ok()?;
    let value = &record["value"];
    let mut blobs = [&value["photo"], &value["media"]].into_iter();
    let blob = blobs.find(|b| b.is_object() && !crate::read::views::is_video(b))?;
    let cid = atproto::blob::BlobRef::from_json(blob)?.cid.to_string();
    let kind = crate::private::Kind::of(&at.space)?.name();
    let thumb = app
        .cdn
        .space_url(&at.space.authority, kind, &at.author, &cid)?;
    let picture = picture_view(uri, thumb, value["alt"].as_str());
    Some((at.author, picture))
}

/// A `social.grain.admin.defs#reportedPicture`.
fn picture_view(uri: &str, thumb: String, alt: Option<&str>) -> Value {
    let mut picture = json!({"uri": uri, "thumb": thumb});
    if let Some(alt) = alt.filter(|a| !a.is_empty()) {
        picture["alt"] = alt.into();
    }
    picture
}

/// `action` as `social.grain.admin.defs#automaticAction`.
pub fn action_view(action: &crate::index::automatic::Action) -> Value {
    let mut view = json!({
        "id": action.id(),
        "kind": action.kind,
        "subject": action.subject,
        "subjectDid": action.subject_did,
        "val": action.val,
        "state": action.state,
        "childSafety": action.child_safety,
        "createdAt": action.created_at,
    });
    if action.source == Source::Private {
        view["private"] = true.into();
    }
    if let Some(reason) = &action.reason {
        view["reason"] = reason.as_str().into();
    }
    if let Some(at) = &action.decided_at {
        view["decidedAt"] = at.as_str().into();
    }
    if let Some(report) = action.report {
        view["report"] = report.into();
    }
    view
}

/// `label` as `com.atproto.label.defs#label`, unsigned.
pub fn label_view(label: &Label) -> Value {
    let view = atproto::label::Label {
        neg: Some(label.neg),
        exp: label.exp.clone(),
        ..atproto::label::Label::new(&label.src, &label.uri, &label.val, &label.cts)
    };
    view.to_value().to_json()
}

/// What a report keeps of what it is about, as Grain held it.
enum Kept {
    /// A message and those around it, as a JSON array.
    Messages(String),
    /// A record in a private account's space, and what of it a moderator
    /// needs, as a JSON array.
    Records(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportInput {
    reason_type: String,
    reason: Option<String>,
    subject: Value,
}

/// `com.atproto.moderation.createReport`: a report from the caller, open.
/// One made with an appeal's `reasonType` ([`APPEALS`]) is an appeal, by
/// its owner, of what grain's moderators did to the subject
/// ([`Index::appealable`]), filed under the label that stands on it. A
/// record whose reports reach the threshold is hidden pending review
/// ([`Index::hide_reported`]).
pub async fn create_report(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let by = crate::viewer::writer(&app, &headers, CREATE_REPORT).await?;
    let input: ReportInput = parse(&body)?;
    let (subject_key, subject_did, kept) = match input.subject["$type"].as_str() {
        Some(MESSAGE_REF) => {
            let (uri, author, messages) = reported_message(&app, index, &by, &input.subject)?;
            (uri, author, Some(Kept::Messages(messages)))
        }
        Some(private::RECORD_REF) => {
            let (uri, author, records) = private::reported(index, &by, &input.subject)?;
            (uri, author, Some(Kept::Records(records)))
        }
        _ => {
            let (key, did) = subject(&input.subject)?;
            (key, did, None)
        }
    };
    let label = match APPEALS.contains(&input.reason_type.as_str()) {
        true => {
            let src = app.did.as_deref().unwrap_or_default();
            index
                .appealable(src, &by, &subject_key)?
                .map_err(Failure::invalid)?
        }
        false => labels::label_for(&input.reason_type)
            .ok_or_else(|| {
                let why = format!("{} is not a reasonType grain takes", input.reason_type);
                Failure::invalid(why)
            })?
            .to_string(),
    };
    let reason = input.reason.as_deref().filter(|r| !r.is_empty());
    if reason.is_some_and(|r| r.graphemes(true).count() > REASON_GRAPHEMES) {
        let why = format!("a reason is {REASON_GRAPHEMES} graphemes at most");
        return Err(Failure::invalid(why));
    }
    let created_at = grain::keys::now_iso();
    let new = NewReport {
        subject: &subject_key,
        subject_did: &subject_did,
        label: &label,
        reason_type: Some(&input.reason_type),
        reason,
        reported_by: &by,
        created_at: &created_at,
    };
    let filed = match &kept {
        Some(Kept::Messages(messages)) => index.file_message_report(&new, messages)?,
        Some(Kept::Records(records)) => index.file_private_report(&new, records)?,
        None => {
            let filed = index.file_report(&new)?;
            if let Some(src) = &app.did {
                index.hide_reported(src, &subject_key, &app.automatic, &created_at)?;
            }
            filed
        }
    };
    let mut out = json!({
        "id": filed.id,
        "reasonType": input.reason_type,
        "subject": input.subject,
        "reportedBy": by,
        "createdAt": created_at,
    });
    if let Some(reason) = reason {
        out["reason"] = reason.into();
    }
    Ok(Json(out))
}

/// The parameters `uri` gives the query `nsid`, held to its lexicon
/// ([`crate::read::checked`]).
fn params(nsid: &str, uri: &Uri) -> Result<Params, Failure> {
    crate::read::checked(nsid, uri)
}

/// A cursor naming the id of the last row a page held.
fn cursor(params: &Params) -> Result<Option<i64>, Failure> {
    let parsed = params.get("cursor").map(str::parse::<i64>).transpose();
    parsed.map_err(|_| Failure::invalid("malformed cursor"))
}

/// `com.atproto.label.queryLabels`: the labels standing on the subjects
/// `uriPatterns` names, each a subject or a prefix ending in `*`, oldest
/// first. Anyone may ask.
pub async fn query_labels(State(app): State<Arc<App>>, uri: Uri) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let params = params("com.atproto.label.queryLabels", &uri)?;
    let (patterns, sources) = (params.all("uriPatterns"), params.all("sources"));
    if let Some(wrong) = sources.iter().find(|s| !atproto::syntax::is_did(s)) {
        return Err(Failure::invalid(format!("{wrong}: a source is a did")));
    }
    let limit = params.limit();
    let after = cursor(&params)?.unwrap_or(0);
    let mut found = index.query_labels(&patterns, &sources, after, limit + 1)?;
    let more = found.len() > limit;
    found.truncate(limit);
    let labels: Vec<Value> = found.iter().map(|(_, l)| label_view(l)).collect();
    let mut out = json!({ "labels": labels });
    if more {
        out["cursor"] = found.last().map(|(id, _)| id.to_string()).into();
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct StatusInput {
    subject: Value,
    takedown: Option<StatusAttr>,
}

#[derive(Deserialize)]
struct StatusAttr {
    applied: bool,
}

/// `com.atproto.admin.updateSubjectStatus`: an account or a record taken
/// down, its images purged from the CDN as well ([`Index::uncache`]), the
/// reports open on it resolved, and who made them and whose it is told
/// ([`crate::index::moderation`]); or put back; or in a conversation
/// ([`chat_subject`]) or a private account's space ([`private::subject`]),
/// what it names, by Grain's word alone. A blob, or an account's
/// deactivation, is not grain's to change.
pub async fn update_subject_status(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let (by, src) = admin(&app, &headers, UPDATE_STATUS).await?;
    let input: StatusInput = parse(&body)?;
    let mut out = json!({ "subject": input.subject });
    if let Some((space, named)) = chat_subject(&input.subject)? {
        if let Some(takedown) = input.takedown {
            index.take_down_in_convo(&space, &named, &by, takedown.applied)?;
            out["takedown"] = json!({ "applied": takedown.applied });
        }
        return Ok(Json(out));
    }
    if let Some((kind, account, named)) = private::subject(&input.subject)? {
        if let Some(takedown) = input.takedown {
            index.take_down_private(kind, &account, &named, &by, takedown.applied)?;
            out["takedown"] = json!({ "applied": takedown.applied });
        }
        return Ok(Json(out));
    }
    let (key, did) = subject(&input.subject)?;
    if let Some(takedown) = input.takedown {
        let now = grain::keys::now_iso();
        match key == did {
            true => index.set_takedown(src, &did, takedown.applied, &now, &by)?,
            false => index.take_down_record(src, &key, takedown.applied, &now, &by)?,
        }
        if takedown.applied {
            index.uncache(&key)?;
        }
        out["takedown"] = json!({ "applied": takedown.applied });
    }
    Ok(Json(out))
}

/// `com.atproto.admin.getSubjectStatus`: whether an account (`did`) or a
/// record (`uri`) is taken down; a record in a private account's space, or
/// the space, by its `at:space/` URI ([`private::status`]).
pub async fn get_subject_status(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let (_, src) = admin(&app, &headers, GET_STATUS).await?;
    let params = params(GET_STATUS, &uri)?;
    let (subject, applied) = match (params.get("did"), params.get("uri")) {
        (Some(did), _) => {
            if !atproto::syntax::is_did(did) {
                return Err(Failure::invalid("did must be a valid did"));
            }
            let subject = json!({"$type": REPO_REF, "did": did});
            (subject, index.taken_down(did)?)
        }
        (None, Some(uri))
            if private::named(uri).is_some() || private::space_named(uri).is_some() =>
        {
            private::status(index, uri)?
        }
        (None, Some(_)) => {
            let uri = params.required("uri")?;
            let cid = index.record_cid(uri)?.ok_or_else(|| {
                let why = format!("the index holds no record at {uri}");
                Failure::new(StatusCode::BAD_REQUEST, "RecordNotFound", why)
            })?;
            let subject = json!({"$type": STRONG_REF, "uri": uri, "cid": cid});
            (subject, index.labeled(src, uri, TAKEDOWN)?)
        }
        (None, None) => {
            return Err(Failure::invalid(format!(
                "{GET_STATUS} takes a did or a uri"
            )));
        }
    };
    Ok(Json(
        json!({ "subject": subject, "takedown": { "applied": applied } }),
    ))
}

/// `social.grain.admin.listReports`: reports, newest first, open ones
/// unless `status` names another, of the kind ([`KINDS`]) and made in the
/// time named, if any.
pub async fn list_reports(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, LIST_REPORTS).await?;
    let params = params(LIST_REPORTS, &uri)?;
    let kind = params.get("kind");
    if let Some(kind) = kind.filter(|k| !KINDS.contains(k)) {
        let why = format!("{kind}: a kind is {}", KINDS.join(", "));
        return Err(Failure::invalid(why));
    }
    let filter = Filter {
        status: Some(params.get("status").unwrap_or("open")),
        label: params.get("label"),
        kind,
        since: params.get("since"),
        until: params.get("until"),
    };
    let limit = params.limit();
    let (mut reports, total) = index.reports(filter, cursor(&params)?, limit + 1)?;
    let more = reports.len() > limit;
    reports.truncate(limit);
    let mut cleared = HashMap::new();
    let mut views = Vec::with_capacity(reports.len());
    for report in &reports {
        let mut view = report_view(report);
        if shown(index, report, &mut cleared)? {
            let pictures = report_pictures(&app, index, report, &mut cleared)?;
            if !pictures.is_empty() {
                view["pictures"] = pictures.into();
            }
            if let Some(gone) = subject_gone(index, report)? {
                view["subjectGone"] = gone.into();
            }
        }
        views.push(view);
    }
    let mut out = json!({ "reports": views, "total": total });
    if more {
        out["cursor"] = reports.last().map(|r| r.id.to_string()).into();
    }
    Ok(Json(out))
}

/// `social.grain.admin.listAutomaticActions`: what grain did of its own,
/// newest first ([`Index::automatic_actions`]), of the kind and taken in
/// the time named, if any.
pub async fn list_automatic_actions(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let (_, src) = admin(&app, &headers, LIST_ACTIONS).await?;
    let params = params(LIST_ACTIONS, &uri)?;
    let kind = params.get("kind");
    if let Some(kind) = kind.filter(|k| !kind::ALL.contains(k)) {
        let why = format!("{kind}: a kind is {}", kind::ALL.join(", "));
        return Err(Failure::invalid(why));
    }
    let after = params.get("cursor").map(After::parse);
    let after = after
        .map(|a| a.ok_or_else(|| Failure::invalid("malformed cursor")))
        .transpose()?;
    let filter = ActionFilter {
        kind,
        since: params.get("since"),
        until: params.get("until"),
    };
    let limit = params.limit();
    let mut found = index.automatic_actions(src, filter, after, limit)?;
    let more = found.len() > limit;
    found.truncate(limit);
    let mut out = json!({ "actions": found.iter().map(action_view).collect::<Vec<_>>() });
    if more {
        out["cursor"] = found.last().map(|a| After::of(a).cursor()).into();
    }
    Ok(Json(out))
}

/// `social.grain.admin.getReport`: a report by its id, in any state.
pub async fn get_report(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, GET_REPORT).await?;
    let params = params(GET_REPORT, &uri)?;
    let Some(id) = params.integer("id") else {
        return Err(Failure::invalid("id is a report's id"));
    };
    match index.report(id)? {
        Some(report) => Ok(Json(json!({ "report": report_view(&report) }))),
        None => Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "ReportNotFound",
            format!("no report {id}"),
        )),
    }
}

#[derive(Deserialize)]
struct Resolution {
    id: i64,
    action: String,
}

/// `social.grain.admin.resolveReport`: an open report closed, resolving it
/// giving out the label it asked for on its subject, or, for a message or
/// a record in a private account's space, taking it down by Grain's word
/// alone; dismissing it not. Its reporter is
/// told which ([`crate::index::moderation`]). An appeal resolved is
/// granted, what it appealed undone; dismissed, denied
/// ([`Index::decide_appeal`]). What grain hid or labelled of its own for
/// its reports is confirmed, or, the last report on it dismissed, undone;
/// a classifier's label, its report of its own dismissed, taken back
/// ([`Index::decided`]).
pub async fn resolve_report(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let (by, src) = admin(&app, &headers, RESOLVE_REPORT).await?;
    let input: Resolution = parse(&body)?;
    let status = match input.action.as_str() {
        "resolve" => "resolved",
        "dismiss" => "dismissed",
        _ => return Err(Failure::invalid("action is resolve or dismiss")),
    };
    let now = grain::keys::now_iso();
    let report = index.report(input.id)?;
    let appealed = report.as_ref().and_then(|r| r.reason_type.as_deref());
    if appealed.is_some_and(|t| APPEALS.contains(&t)) {
        let granted = status == "resolved";
        return match index.decide_appeal(input.id, granted, &by, &now, src)? {
            Some(_) => Ok(Json(json!({}))),
            None => Err(Failure::new(
                StatusCode::BAD_REQUEST,
                "ReportNotFound",
                format!("no open report {}", input.id),
            )),
        };
    }
    let message = report.as_ref().and_then(|r| chat_message(&r.subject));
    let private = report.as_ref().and_then(|r| private::named(&r.subject));
    let spaced = message.is_some() || private.is_some();
    let label = report.filter(|_| !spaced).map(|r| Label {
        src: src.into(),
        uri: r.subject,
        val: r.label,
        neg: false,
        cts: now.clone(),
        exp: None,
    });
    let label = label.filter(|_| status == "resolved");
    match index.close_report(input.id, status, &by, &now, label.as_ref(), src)? {
        Some(closed) => {
            if !spaced {
                let resolved = status == "resolved";
                index.decided(src, &closed, resolved, &by, &now)?;
            }
            if let Some((space, uri)) = message.filter(|_| status == "resolved") {
                index.take_down_in_convo(&space, &uri, &by, true)?;
            }
            if let Some((kind, at)) = private.filter(|_| status == "resolved") {
                let uri = private::uri_of(&at);
                index.take_down_private(kind, &at.space.authority, &uri, &by, true)?;
            }
            Ok(Json(json!({})))
        }
        None => Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "ReportNotFound",
            format!("no open report {}", input.id),
        )),
    }
}

#[derive(Deserialize)]
struct Labeling {
    uri: String,
    val: String,
}

/// `social.grain.admin.applyLabel`.
pub async fn apply_label(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    labeled(&app, &headers, &body, APPLY_LABEL, false).await
}

/// `social.grain.admin.negateLabel`.
pub async fn negate_label(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    labeled(&app, &headers, &body, NEGATE_LABEL, true).await
}

/// A label given out on an account (its bare DID) or a record (its
/// AT-URI) as this server, or negated, which withdraws the reports grain
/// filed of its own asking for it ([`Index::withdraw`]); or on a story in
/// a private account's space (its `at:space/` URI), Grain's own, of the
/// labels its content filters read alone, as what else is done about one
/// there is a takedown ([`private`]).
async fn labeled(
    app: &App,
    headers: &HeaderMap,
    body: &[u8],
    lxm: &str,
    neg: bool,
) -> Result<Json<Value>, Failure> {
    let index = index(app)?;
    let (by, src) = admin(app, headers, lxm).await?;
    let input: Labeling = parse(body)?;
    let private = crate::index::stories::space_story(&input.uri).is_some();
    if !(atproto::syntax::is_did(&input.uri) || record_uri(&input.uri).is_some() || private) {
        let why = "uri is an account's bare did, a record's at-uri, or a story's in a private account's space";
        return Err(Failure::invalid(why));
    }
    if input.val.is_empty() || input.val.len() > LABEL_LENGTH {
        let why = format!("val is from 1 to {LABEL_LENGTH} characters");
        return Err(Failure::invalid(why));
    }
    if input.val == TAKEDOWN {
        let why =
            format!("{TAKEDOWN} is given by {UPDATE_STATUS}, which takes an account down whole");
        return Err(Failure::invalid(why));
    }
    if private && !crate::read::moderation::filtered(&input.val) {
        let why = format!(
            "a story in a private account's space takes only the labels content filters read; {UPDATE_STATUS} takes it down"
        );
        return Err(Failure::invalid(why));
    }
    let label = Label {
        src: src.into(),
        uri: input.uri,
        val: input.val,
        neg,
        cts: grain::keys::now_iso(),
        exp: None,
    };
    index.apply_label(&label, &by)?;
    if neg {
        index.withdraw(src, &label.uri, &label.val, &by, &label.cts)?;
    }
    Ok(Json(json!({})))
}

/// `social.grain.moderation.describeLabels`: the labels this server gives
/// out and what each means, as `app.bsky.labeler.defs#labelerPolicies`
/// has them, under the DID they name it by in `src`. Anyone may ask: each
/// can stand on what anyone reads, with `queryLabels`, so a client needs
/// every one to show what it means. The values are its definitions' and
/// `!takedown`, which atproto defines.
pub async fn describe_labels(State(app): State<Arc<App>>) -> Json<Value> {
    let defined = labels::DEFINITIONS.iter();
    let values = std::iter::once(TAKEDOWN).chain(defined.clone().map(|d| d.identifier));
    let definitions: Vec<Value> = defined.map(|d| d.json()).collect();
    let mut out = json!({
        "policies": {
            "labelValues": values.collect::<Vec<_>>(),
            "labelValueDefinitions": definitions,
        },
    });
    if let Some(did) = &app.did {
        out["did"] = did.as_str().into();
    }
    Json(out)
}

/// `social.grain.admin.listLabelDefinitions`: the labels grain defines.
pub async fn list_definitions(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Failure> {
    admin(&app, &headers, LIST_DEFINITIONS).await?;
    let definitions: Vec<Value> = labels::DEFINITIONS.iter().map(|d| d.json()).collect();
    Ok(Json(json!({ "definitions": definitions })))
}

/// `social.grain.admin.getReviewSubject`: what an account's moderation
/// stands at. Its labels are grain's own and, after them, those of the
/// labelers grain follows ([`crate::labeler`]), each by its `src`.
pub async fn get_review_subject(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, GET_SUBJECT).await?;
    let params = params(GET_SUBJECT, &uri)?;
    // The lexicon's did format, which params checks, holds it a DID.
    let did = params.required("did")?;
    let mut labels = index.labels_on(did)?;
    labels.extend(index.network_labels_on(did)?);
    let (sampled, counts) = index.records_of(did, SAMPLED)?;
    let records: Vec<Value> = sampled
        .iter()
        .map(|r| {
            let on: Vec<Value> = labels
                .iter()
                .filter(|l| l.uri == r.uri)
                .map(label_view)
                .collect();
            let mut view = json!({
                "uri": r.uri,
                "cid": r.cid,
                "did": did,
                "collection": r.collection,
                "value": r.value,
                "indexedAt": r.indexed_at,
            });
            if !on.is_empty() {
                view["labels"] = on.into();
            }
            view
        })
        .collect();
    let counts: Vec<Value> = counts
        .iter()
        .map(|(collection, count)| json!({"collection": collection, "count": count}))
        .collect();
    let src = app.did.as_deref().unwrap_or_default();
    let (private, private_counts) = index.private_records_of(did, SAMPLED)?;
    let private: Vec<Value> = private
        .iter()
        .map(|r| {
            let mut view = json!({
                "uri": r.uri,
                "cid": r.cid,
                "did": did,
                "collection": r.collection,
                "value": r.value,
                "indexedAt": r.created_at,
            });
            if !r.labels.is_empty() {
                let on = r.labels.iter().map(|(val, cts)| {
                    label_view(&Label {
                        src: src.into(),
                        uri: r.uri.clone(),
                        val: val.clone(),
                        neg: false,
                        cts: cts.clone(),
                        exp: None,
                    })
                });
                view["labels"] = on.collect::<Vec<_>>().into();
            }
            view
        })
        .collect();
    let private_counts: Vec<Value> = private_counts
        .iter()
        .map(|(collection, count)| json!({"collection": collection, "count": count}))
        .collect();
    let mut out = json!({
        "did": did,
        "records": records,
        "counts": counts,
        "privateRecords": private,
        "privateCounts": private_counts,
        "labels": labels.iter().map(label_view).collect::<Vec<_>>(),
        "reports": index.reports_on(did)?.iter().map(report_view).collect::<Vec<_>>(),
        "childSafety": index.child_safety(did)?,
    });
    if let Some((handle, state)) = index.repo(did)? {
        if let Some(handle) = handle.filter(|h| lexicon::valid_handle(h)) {
            out["handle"] = handle.into();
        }
        out["status"] = state.into();
    }
    if let Some(host) = index.host_status(did)? {
        out["status"] = host.into();
    }
    if index.taken_down(did)? {
        out["status"] = "takendown".into();
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Repos {
    dids: Option<Vec<String>>,
}

/// The DIDs `body` names, one to [`REPOS_AT_ONCE`] of them, each valid.
fn repos(body: &[u8]) -> Result<Vec<String>, Failure> {
    let dids = parse::<Repos>(body)?.dids.unwrap_or_default();
    if dids.is_empty() || dids.len() > REPOS_AT_ONCE {
        let why = format!("dids names 1 to {REPOS_AT_ONCE} repos");
        return Err(Failure::invalid(why));
    }
    if let Some(bad) = dids.iter().find(|d| !atproto::syntax::is_did(d)) {
        return Err(Failure::invalid(format!("{bad} is not a did")));
    }
    Ok(dids)
}

/// `social.grain.admin.addRepos`: each of `dids` tracked, for the
/// backfill to read; how many were not tracked before.
pub async fn add_repos(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, ADD_REPOS).await?;
    let mut added = 0;
    for did in repos(&body)? {
        added += usize::from(index.track(&did)?);
    }
    Ok(Json(json!({ "added": added })))
}

/// `social.grain.admin.resyncRepos`: each of `dids` queued for the
/// backfill to read again now, tracked if it was not; how many. Every
/// active repo at once, as the lexicon lets a call leave `dids` out, is
/// refused: name them.
pub async fn resync_repos(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, RESYNC_REPOS).await?;
    let dids = repos(&body)?;
    for did in &dids {
        index.resync(did)?;
    }
    Ok(Json(json!({ "resyncing": dids.len() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_are_an_account_or_a_record() {
        let did = "did:plc:alice";
        let repo = json!({"$type": REPO_REF, "did": did});
        assert_eq!(subject(&repo).unwrap(), (did.into(), did.into()));
        let uri = format!("at://{did}/social.grain.gallery/3kabc");
        let cid = "bafyreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
        let record = json!({"$type": STRONG_REF, "uri": uri, "cid": cid});
        assert_eq!(subject(&record).unwrap(), (uri.clone(), did.into()));
        for wrong in [
            json!({"did": did}),
            json!({"$type": REPO_REF, "did": "alice"}),
            json!({"$type": STRONG_REF, "uri": "at://did:plc:alice", "cid": cid}),
            json!({"$type": STRONG_REF, "uri": uri, "cid": "nope"}),
        ] {
            assert_eq!(
                subject(&wrong).unwrap_err().error,
                "InvalidRequest",
                "{wrong}"
            );
        }
    }
}
