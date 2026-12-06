//! `social.grain.moderation.listReports`, `listActions` and
//! `getStanding`: the viewer's own moderation, as Bluesky's moderation
//! inbox has it: the reports they made and what came of each, what
//! grain's moderators did to their account and records
//! ([`crate::index::moderation`]), whether each may be appealed and what
//! came of its appeal, and where the account stands. Theirs alone, for no
//! cache to keep.
//!
//! A reporter learns whether something was done of what they reported,
//! never what, nor who else reported it; the account it was about shows
//! only while it is shown to anyone.
//!
//! Each post taken down in the last 90 days, and down still, is a strike
//! ([`STRIKE_WINDOW`]): one leaves the account at `warning`, two or more
//! `atRisk`; a takedown undone, as an appeal granted undoes it, is none.
//! An account taken down is `suspended`.

use super::moderation::{not_taken_down, shown};
use super::views::put;
use super::{Params, Reader, list};
use crate::index::moderation::{STRIKE_WINDOW, TAKEDOWN, appeal, appeal_of, notice};
use crate::xrpc::Failure;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

/// A page of `?1`'s reports, appeals left out, the newest first, before
/// the id `?2`, `?3` of them.
pub fn reports_sql() -> String {
    format!(
        "SELECT id, subject_uri, subject_did, label, reason_type, reason, status, resolved_at,
           created_at
         FROM report WHERE reported_by = ?1 AND id < ?2 AND NOT {}
         ORDER BY id DESC LIMIT ?3",
        appeal("report")
    )
}

/// `?1`'s appeal of `?2`'s `?3` (`!takedown`, or a label) made since `?4`,
/// when it was done: one at most.
fn appeal_sql() -> String {
    format!(
        "SELECT r.status, r.created_at, r.resolved_at FROM report r
         WHERE r.reported_by = ?1 AND r.subject_uri = ?2 AND r.label = ?3 AND r.created_at >= ?4
           AND {} LIMIT 1",
        appeal("r")
    )
}

/// How many of `?1`'s posts were taken down since `?2` and are down still,
/// and when the oldest strike lapses: its post's latest takedown, plus
/// [`STRIKE_WINDOW`]'s span (`?3`), as one taken down, put back and taken
/// down again is struck from the last.
fn strikes_sql() -> String {
    format!(
        "SELECT count(*), strftime('%Y-%m-%dT%H:%M:%fZ', min(struck), ?3) FROM (
           SELECT max(a.created_at) AS struck FROM moderation_notice a
           WHERE a.recipient = ?1 AND a.reason = '{}' AND a.on_uri IS NOT NULL
             AND a.created_at >= ?2 AND NOT {}
           GROUP BY a.on_uri
           -- sorts: moderation_notice, one account's few takedowns
         )",
        notice::TAKEDOWN,
        not_taken_down("a.on_uri")
    )
}

const SUSPENDED_SQL: &str = "SELECT 1 FROM takedown WHERE did = ?1";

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
    let mut stmt = r.db.prepare_cached(&reports_sql())?;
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
    let src = r.service.unwrap_or_default();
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
    let mut actions = Vec::with_capacity(rows.len());
    for (uri, reason, on, label, created_at) in rows {
        let action = reason.strip_prefix("moderation-").unwrap_or(reason);
        let subject = on.as_deref().unwrap_or(viewer);
        let mut view = json!({
            "uri": uri,
            "action": action,
            "subject": subject,
            "subjectKind": subject_kind(on.as_deref()),
            "createdAt": created_at,
            "appealable": false,
        });
        put(&mut view, "label", label.clone());
        let title = titles.iter().find(|(g, _)| Some(g) == on.as_ref());
        put(&mut view, "galleryTitle", title.map(|(_, t)| t.clone()));
        put(&mut view, "cid", record_cid(r, on.as_deref())?);
        // What a takedown or a label given stands as, which its appeal names.
        let val = match reason.as_str() {
            notice::TAKEDOWN => Some(TAKEDOWN),
            notice::LABELED => label.as_deref(),
            _ => None,
        };
        if let Some(val) = val {
            let made: Option<(String, String, Option<String>)> =
                r.db.prepare_cached(&appeal_sql())?
                    .query_row(params![viewer, subject, val, created_at], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .optional()?;
            match made {
                Some((status, at, decided)) => {
                    let state = match status.as_str() {
                        "resolved" => "granted",
                        "dismissed" => "denied",
                        _ => "pending",
                    };
                    let mut appealed = json!({"state": state, "createdAt": at});
                    put(&mut appealed, "decidedAt", decided);
                    view["appeal"] = appealed;
                }
                // This action, as it stands now, may be appealed.
                None => {
                    let open = appeal_of(r.db, src, viewer, subject)?;
                    view["appealable"] = open
                        .is_ok_and(|(v, at)| v == val && at.as_str() <= created_at.as_str())
                        .into();
                }
            }
        }
        actions.push(view);
    }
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

/// `social.grain.moderation.getStanding`: where the viewer's account
/// stands with grain's moderators ([the module](self)).
pub fn get_standing(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    crate::viewer::unshared();
    let suspended = r.db.prepare_cached(SUSPENDED_SQL)?.exists([viewer])?;
    let since: String = r.db.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?1)",
        [STRIKE_WINDOW.0],
        |row| row.get(0),
    )?;
    let (strikes, lapses): (i64, Option<String>) =
        r.db.prepare_cached(&strikes_sql())?
            .query_row(params![viewer, since, STRIKE_WINDOW.1], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
    let standing = match (suspended, strikes) {
        (true, _) => "suspended",
        (false, 0) => "good",
        (false, 1) => "warning",
        (false, _) => "atRisk",
    };
    let mut answer = json!({"standing": standing, "strikes": strikes});
    put(&mut answer, "strikesLapseAt", lapses);
    Ok(answer)
}

/// The CID the index holds the record `uri` at, taken down or not, for an
/// appeal's `strongRef` to name: none for an account, or a record the
/// index no longer holds.
fn record_cid(r: &Reader, uri: Option<&str>) -> rusqlite::Result<Option<String>> {
    let found = uri.and_then(|uri| {
        let (_, collection, _) = crate::index::record_uri(uri)?;
        Some((uri, crate::index::records::table_of(collection)?))
    });
    let Some((uri, table)) = found else {
        return Ok(None);
    };
    let sql = format!("SELECT cid FROM {table} WHERE uri = ?1");
    r.db.prepare_cached(&sql)?
        .query_row([uri], |row| row.get(0))
        .optional()
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        reports_sql(),
        shown_sql(),
        actions_sql(),
        TITLES_SQL.to_string(),
        appeal_sql(),
        strikes_sql(),
        SUSPENDED_SQL.to_string(),
    ]
}
