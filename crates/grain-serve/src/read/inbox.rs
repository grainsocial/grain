//! `social.grain.moderation.listReports` and `listActions`: the viewer's
//! own moderation, as Bluesky's moderation inbox has it: the reports they
//! made and what came of each, and what grain's moderators did to their
//! account and records ([`crate::index::moderation`]). Theirs alone, for
//! no cache to keep.
//!
//! A reporter learns whether something was done of what they reported,
//! never what, nor who else reported it; the account it was about shows
//! only while it is shown to anyone.

use super::moderation::shown;
use super::views::put;
use super::{Params, Reader, list};
use crate::index::moderation::notice;
use crate::xrpc::Failure;
use rusqlite::params;
use serde_json::{Value, json};

/// A page of `?1`'s reports, the newest first, before the id `?2`, `?3`
/// of them.
pub const REPORTS_SQL: &str = "SELECT id, subject_uri, subject_did, label, reason_type, reason,
    status, resolved_at, created_at
  FROM report WHERE reported_by = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3";

/// Which of the accounts `?1` are shown.
fn shown_sql() -> String {
    format!("SELECT value FROM json_each(?1) WHERE {}", shown("value"))
}

/// A page of what grain's moderators did to `?1`'s own, the latest first,
/// before the notice `?2`, `?3` of them.
pub fn actions_sql() -> String {
    let reasons = notice::ACTIONS.map(|r| format!("'{r}'")).join(",");
    format!(
        "SELECT uri, reason, on_uri, label, created_at FROM moderation_notice
         WHERE recipient = ?1 AND uri < ?2 AND reason IN ({reasons})
         ORDER BY uri DESC LIMIT ?3"
    )
}

/// The titles of the galleries of `?1` the index holds, taken down or not.
const TITLES_SQL: &str =
    "SELECT uri, title FROM gallery WHERE uri IN (SELECT value FROM json_each(?1))";

/// A report as its reporter reads it.
struct Made {
    id: i64,
    subject: String,
    subject_did: String,
    label: String,
    reason_type: Option<String>,
    reason: Option<String>,
    status: String,
    resolved_at: Option<String>,
    created_at: String,
}

/// `social.grain.moderation.listReports`: the reports the viewer made,
/// the newest first, each pending, or resolved with whether anything was
/// done.
pub fn list_reports(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    crate::viewer::unshared();
    let limit = p.limit();
    let before = match p.get("cursor") {
        Some(c) => c
            .parse::<i64>()
            .map_err(|_| Failure::invalid("malformed cursor"))?,
        None => i64::MAX,
    };
    let mut stmt = r.db.prepare_cached(REPORTS_SQL)?;
    let rows = stmt.query_map(params![viewer, before, (limit + 1) as i64], |row| {
        Ok(Made {
            id: row.get(0)?,
            subject: row.get(1)?,
            subject_did: row.get(2)?,
            label: row.get(3)?,
            reason_type: row.get(4)?,
            reason: row.get(5)?,
            status: row.get(6)?,
            resolved_at: row.get(7)?,
            created_at: row.get(8)?,
        })
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let dids: Vec<&str> = rows.iter().map(|m| m.subject_did.as_str()).collect();
    let shown: Vec<String> = r
        .all::<(String,)>(&shown_sql(), [list(&dids)])?
        .into_iter()
        .map(|(did,)| did)
        .collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    let accounts = r.profiles(&shown)?;
    let reports: Vec<Value> = rows
        .iter()
        .map(|m| {
            let (status, outcome) = match m.status.as_str() {
                "resolved" => ("resolved", Some("actionTaken")),
                "dismissed" => ("resolved", Some("noAction")),
                _ => ("pending", None),
            };
            let mut view = json!({
                "id": m.id,
                "subject": m.subject,
                "label": m.label,
                "status": status,
                "createdAt": m.created_at,
            });
            put(&mut view, "outcome", outcome);
            put(&mut view, "reasonType", m.reason_type.clone());
            put(&mut view, "reason", m.reason.clone());
            put(&mut view, "resolvedAt", m.resolved_at.clone());
            put(&mut view, "account", accounts.get(&m.subject_did).cloned());
            view
        })
        .collect();
    let mut answer = json!({ "reports": reports });
    if more {
        put(&mut answer, "cursor", rows.last().map(|m| m.id.to_string()));
    }
    Ok(answer)
}

/// What a moderator's decision was about, as a word a client can say:
/// the account itself (`on` none), or the kind of its record.
pub fn subject_kind(on: Option<&str>) -> &'static str {
    let Some(on) = on else {
        return "account";
    };
    match crate::index::record_uri(on).map(|(_, collection, _)| collection) {
        Some("social.grain.gallery") => "gallery",
        Some("social.grain.photo") => "photo",
        Some("social.grain.comment") => "comment",
        Some("social.grain.story") => "story",
        _ => "record",
    }
}

/// `social.grain.moderation.listActions`: what grain's moderators did to
/// the viewer's account and records, the latest first: each takedown and
/// label given or taken back, naming the label it was for, and a gallery's
/// title, though it is taken down, as it is theirs.
pub fn list_actions(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    crate::viewer::unshared();
    let limit = p.limit();
    // A notice's URI sorts after every other: `~` is past any TID's.
    let before = p.get("cursor").unwrap_or("~");
    type Row = (String, String, Option<String>, Option<String>, String);
    let rows: Vec<Row> = r.all(&actions_sql(), params![viewer, before, (limit + 1) as i64])?;
    let more = rows.len() > limit;
    let rows = &rows[..rows.len().min(limit)];
    let on: Vec<&str> = rows
        .iter()
        .filter_map(|(_, _, on, _, _)| on.as_deref())
        .collect();
    let titles: Vec<(String, String)> = r.all(TITLES_SQL, [list(&on)])?;
    let actions: Vec<Value> = rows
        .iter()
        .map(|(uri, reason, on, label, created_at)| {
            let action = reason.strip_prefix("moderation-").unwrap_or(reason);
            let mut view = json!({
                "uri": uri,
                "action": action,
                "subject": on.as_deref().unwrap_or(viewer),
                "subjectKind": subject_kind(on.as_deref()),
                "createdAt": created_at,
            });
            put(&mut view, "label", label.clone());
            let title = titles.iter().find(|(g, _)| Some(g) == on.as_ref());
            put(&mut view, "galleryTitle", title.map(|(_, t)| t.clone()));
            view
        })
        .collect();
    let mut answer = json!({ "actions": actions });
    if more {
        put(
            &mut answer,
            "cursor",
            rows.last().map(|(uri, ..)| uri.clone()),
        );
    }
    Ok(answer)
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        REPORTS_SQL.to_string(),
        shown_sql(),
        actions_sql(),
        TITLES_SQL.to_string(),
    ]
}
