//! What grain's moderators decide, as the index keeps it: the reports
//! sent in (`report`), the labels grain's labeler gives out (`label`) and
//! the accounts taken down (`takedown`). None of it is rebuilt from the
//! network. [`crate::moderation`] answers the XRPC methods that read and
//! write it.
//!
//! A decision is told to those it concerns, as a notification to each
//! (`moderation_notice`, [`notice`]), in the step that keeps it:
//!
//! - who made a report, once it is resolved or dismissed: a report is
//!   resolved by its own resolution, and by the takedown or label its
//!   subject gets otherwise, as are the others open on it asking the same;
//!   never grain itself, which files its classifiers' reports;
//! - the account whose own it is (it, or its record), as a takedown or a
//!   label is given or taken back, naming the label (a takedown, the
//!   label its first report asked for): not one with anything about the
//!   safety of children ([`Index::child_safety`]), which a person handles,
//!   and grain tells no one of; nor of a message, a conversation's own.

use super::{Index, Label, records};
use grain::labels;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::Value;

/// The label that takes what carries it out of view.
pub const TAKEDOWN: &str = "!takedown";

/// A report, as `report` keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub id: i64,
    /// An account's bare DID, or a record's AT-URI.
    pub subject: String,
    /// The account the subject is, or whose record it is.
    pub subject_did: String,
    /// The label it asks for.
    pub label: String,
    /// `com.atproto.moderation.defs#reasonType`, for one sent by it.
    pub reason_type: Option<String>,
    pub reason: Option<String>,
    pub reported_by: String,
    /// Its reporter's handle, if the index holds a valid one.
    pub reported_by_handle: Option<String>,
    /// `open`, `resolved` or `dismissed`.
    pub status: String,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<String>,
    pub created_at: String,
    /// For a report of a message: it and those around it, as Grain held
    /// them when it was reported, as a JSON array.
    pub messages: Option<String>,
    /// For a report of a record in a private account's space: it, and for
    /// a gallery the photos it places, as Grain held them when it was
    /// reported, as a JSON array.
    pub records: Option<String>,
    /// Whether it holds its subject out of view while it is open, as a
    /// known-CSAM match files one ([`Index::hold`]).
    pub hold: bool,
}

impl Report {
    /// Whether it is about the safety of children ([`labels::child_safety`]).
    pub fn child_safety(&self) -> bool {
        labels::child_safety(&self.label, self.reason_type.as_deref())
    }
}

/// A report to keep: what [`Index::file_report`] is given.
#[derive(Debug, Clone, PartialEq)]
pub struct NewReport<'a> {
    pub subject: &'a str,
    pub subject_did: &'a str,
    pub label: &'a str,
    pub reason_type: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub reported_by: &'a str,
    pub created_at: &'a str,
}

/// Which reports a list holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Filter<'a> {
    /// Of this status, or any.
    pub status: Option<&'a str>,
    /// Asking for this label, or any.
    pub label: Option<&'a str>,
    /// Of this kind ([`KINDS`]), or any.
    pub kind: Option<&'a str>,
    /// Made at or after this time, if given.
    pub since: Option<&'a str>,
    /// Made at or before this time, if given.
    pub until: Option<&'a str>,
}

/// The kinds of report a list may be of: a person's report (`report`),
/// an appeal ([`APPEALS`]), or a hold ([`Report::hold`]).
pub const KINDS: [&str; 3] = ["report", "appeal", "hold"];

/// SQL that holds where the report `r` is of `kind`, one of [`KINDS`], or
/// of any kind for none; none for a kind that is not one.
pub fn of_kind(r: &str, kind: Option<&str>) -> Option<String> {
    Some(match kind {
        None => "1".into(),
        Some("report") => format!("{r}.hold = 0 AND NOT {}", appeal(r)),
        Some("appeal") => appeal(r),
        Some("hold") => format!("{r}.hold = 1"),
        Some(_) => return None,
    })
}

/// The reports `filter` names with the rest of a query, `rest`, each with
/// its reporter's handle.
pub(super) fn reports_where(rest: &str) -> String {
    format!(
        "SELECT r.id, r.subject_uri, r.subject_did, r.label, r.reason_type, r.reason,
           r.reported_by, h.handle, r.status, r.resolved_by, r.resolved_at, r.created_at,
           r.messages, r.records, r.hold
         FROM report r LEFT JOIN repo h ON h.did = r.reported_by {rest}"
    )
}

/// SQL that holds where the label `l` stands: no later word on its subject
/// and value, given or negated, and not expired at `now`.
pub(super) fn standing(l: &str, now: &str) -> String {
    format!(
        "{l}.neg = 0 AND ({l}.exp IS NULL OR {l}.exp > {now})
         AND NOT EXISTS (SELECT 1 FROM label n WHERE n.uri = {l}.uri AND n.val = {l}.val
           AND (n.cts > {l}.cts OR (n.cts = {l}.cts AND n.id > {l}.id)))"
    )
}

/// SQL that holds where `l`, a row of `private_content_label`, stands: no
/// later word on its story and value, given or negated.
pub fn private_standing(l: &str) -> String {
    format!(
        "{l}.neg = 0 AND NOT EXISTS (SELECT 1 FROM private_content_label n
           WHERE n.uri = {l}.uri AND n.val = {l}.val
           AND (n.cts > {l}.cts OR (n.cts = {l}.cts AND n.id > {l}.id)))"
    )
}

/// SQL that holds where the subject `uri` is the account `did` (bound as
/// `{did}`) or one of its records: the records' AT-URIs sort after
/// `at://<did>/` and before `at://<did>0`.
pub(super) fn of_account(uri: &str, did: &str) -> String {
    format!(
        "({uri} = {did} OR ({uri} > 'at://' || {did} || '/' AND {uri} < 'at://' || {did} || '0'))"
    )
}

pub(super) fn report(r: &rusqlite::Row) -> rusqlite::Result<Report> {
    let handle: Option<String> = r.get(7)?;
    Ok(Report {
        id: r.get(0)?,
        subject: r.get(1)?,
        subject_did: r.get(2)?,
        label: r.get(3)?,
        reason_type: r.get(4)?,
        reason: r.get(5)?,
        reported_by: r.get(6)?,
        reported_by_handle: handle.filter(|h| grain::lexicon::valid_handle(h)),
        status: r.get(8)?,
        resolved_by: r.get(9)?,
        resolved_at: r.get(10)?,
        created_at: r.get(11)?,
        messages: r.get(12)?,
        records: r.get(13)?,
        hold: r.get(14)?,
    })
}

fn label(r: &rusqlite::Row) -> rusqlite::Result<Label> {
    Ok(Label {
        src: r.get(0)?,
        uri: r.get(1)?,
        val: r.get(2)?,
        neg: r.get(3)?,
        cts: r.get(4)?,
        exp: r.get(5)?,
    })
}

pub(super) fn give(db: &Connection, label: &Label) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO label (src, uri, val, neg, cts, exp) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            label.src, label.uri, label.val, label.neg, label.cts, label.exp
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// Gives out `label`, or its negation, on a story in `account`'s space,
/// as Grain's own ([`super::classify`]).
fn give_private(db: &Connection, account: &str, label: &Label) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO private_content_label (account, uri, val, neg, cts) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![account, label.uri, label.val, label.neg, label.cts],
    )?;
    Ok(())
}

/// Whether Grain's `val` stands on the story `uri` in a private account's
/// space.
fn stands_private(db: &Connection, uri: &str, val: &str) -> rusqlite::Result<bool> {
    let sql = format!(
        "SELECT 1 FROM private_content_label l WHERE l.uri = ?1 AND l.val = ?2 AND {}",
        private_standing("l")
    );
    db.prepare_cached(&sql)?.exists(params![uri, val])
}

/// Why an account is told of a moderator's decision: its notification's
/// `reason`.
pub mod notice {
    /// A report it made was resolved: its subject acted on.
    pub const REPORT_ACTIONED: &str = "report-actioned";
    /// A report it made was dismissed: nothing done.
    pub const REPORT_DISMISSED: &str = "report-dismissed";
    /// It, or its record, was taken down.
    pub const TAKEDOWN: &str = "moderation-takedown";
    /// It, or its record, was put back.
    pub const RESTORED: &str = "moderation-restored";
    /// A label was put on it, or on its record.
    pub const LABELED: &str = "moderation-labeled";
    /// A label on it, or on its record, was taken back.
    pub const UNLABELED: &str = "moderation-unlabeled";
    /// An appeal it made of what was done to its own was granted, and that
    /// undone.
    pub const APPEAL_GRANTED: &str = "appeal-granted";
    /// An appeal it made was denied: what was done stands.
    pub const APPEAL_DENIED: &str = "appeal-denied";
    /// What was done to an account's own, as `listActions` lists it.
    pub const ACTIONS: [&str; 4] = [TAKEDOWN, RESTORED, LABELED, UNLABELED];
    /// Every reason.
    pub const ALL: [&str; 8] = [
        REPORT_ACTIONED,
        REPORT_DISMISSED,
        TAKEDOWN,
        RESTORED,
        LABELED,
        UNLABELED,
        APPEAL_GRANTED,
        APPEAL_DENIED,
    ];
}

/// The `reasonType`s an appeal is made with: a report of its own account or
/// record by its owner, asking that what grain's moderators did to it be
/// undone ([`Index::appealable`]).
pub const APPEALS: [&str; 2] = [
    "com.atproto.moderation.defs#reasonAppeal",
    "tools.ozone.report.defs#reasonAppeal",
];

/// How long after an action its owner may appeal it, as a modifier of now.
pub const APPEAL_WINDOW: &str = "-30 days";

/// How long a post taken down counts against its account, a strike, as
/// modifiers of now and of when it was taken down.
pub const STRIKE_WINDOW: (&str, &str) = ("-90 days", "+90 days");

/// SQL that holds where the report `r` is an appeal ([`APPEALS`]).
pub fn appeal(r: &str) -> String {
    let types = APPEALS.map(|t| format!("'{t}'")).join(",");
    format!("coalesce({r}.reason_type, '') IN ({types})")
}

const NOTICE_SQL: &str = "INSERT INTO moderation_notice
  (recipient, uri, did, reason, on_uri, label, created_at, indexed_at)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)";

/// Tells `recipient` of a decision, `reason`, as grain (`src`, its DID):
/// about the record `on`, if any, naming `label`, if any. Its log says so
/// ([`super::log::notified`]). Its URI, to push once the decision is
/// kept; none where grain has no DID to name it by.
fn notify(
    db: &Connection,
    src: &str,
    recipient: &str,
    reason: &str,
    on: Option<&str>,
    label: Option<&str>,
    at: &str,
) -> rusqlite::Result<Option<String>> {
    if src.is_empty() {
        return Ok(None);
    }
    let uri = format!("at://{src}/com.atproto.label.record/{}", grain::keys::tid());
    let row = params![recipient, uri, src, reason, on, label, at];
    db.prepare_cached(NOTICE_SQL)?.execute(row)?;
    super::log::notified(db, &uri)?;
    Ok(Some(uri))
}

/// Tells each who made one of `closed` that it was `reason`
/// ([`notice::REPORT_ACTIONED`] or [`notice::REPORT_DISMISSED`]), naming
/// the label it asked for: not grain itself (`src`), which files its
/// classifiers' reports.
fn tell_reporters(
    db: &Connection,
    src: &str,
    closed: &[Report],
    reason: &str,
    at: &str,
    told: &mut Vec<String>,
) -> rusqlite::Result<()> {
    for r in closed.iter().filter(|r| r.reported_by != src) {
        told.extend(notify(
            db,
            src,
            &r.reported_by,
            reason,
            None,
            Some(&r.label),
            at,
        )?);
    }
    Ok(())
}

/// Tells the account `subject` is, or is the record of, of a decision on
/// it, `reason`, naming `label`: of a story in a private account's space,
/// its account; not one with anything about the safety of children
/// ([`child_safety_on`]), nor of a message.
pub(super) fn tell_owner(
    db: &Connection,
    src: &str,
    subject: &str,
    reason: &str,
    label: Option<&str>,
    at: &str,
    told: &mut Vec<String>,
) -> rusqlite::Result<()> {
    let owned = match atproto::syntax::is_did(subject) {
        true => Some((subject.to_string(), None)),
        false => super::record_uri(subject)
            .map(|(did, _, _)| did.to_string())
            .or_else(|| super::stories::space_story(subject).map(|(_, account, _)| account))
            .map(|did| (did, Some(subject))),
    };
    let Some((did, on)) = owned else {
        return Ok(());
    };
    if child_safety_on(db, &did)? {
        return Ok(());
    }
    told.extend(notify(db, src, &did, reason, on, label, at)?);
    Ok(())
}

/// Resolves the open reports `filter` (SQL of `r`, on `values`) names, the
/// oldest first, by `by` at `at`: those it resolved. Not appeals, which
/// a moderator decides of their own ([`Index::decide_appeal`]).
fn resolve_open(
    db: &Connection,
    filter: &str,
    values: &[&str],
    by: &str,
    at: &str,
) -> rusqlite::Result<Vec<Report>> {
    let sql = reports_where(&format!(
        "WHERE {filter} AND r.status = 'open' AND NOT {} ORDER BY r.id",
        appeal("r")
    ));
    let mut stmt = db.prepare_cached(&sql)?;
    let open = stmt.query_map(params_from_iter(values), report)?;
    let open = open.collect::<rusqlite::Result<Vec<_>>>()?;
    let close = "UPDATE report SET status = 'resolved', resolved_by = ?2, resolved_at = ?3
      WHERE id = ?1";
    for r in &open {
        db.prepare_cached(close)?.execute(params![r.id, by, at])?;
    }
    Ok(open)
}

/// Grants the appeals open of `subject`'s `val` (`!takedown`, or a label),
/// by `by` at `at`, as a moderator undid it otherwise: what they asked is
/// done, and its owner told so as it is undone.
fn settle_appeals(
    db: &Connection,
    subject: &str,
    val: &str,
    by: &str,
    at: &str,
) -> rusqlite::Result<()> {
    let sql = format!(
        "UPDATE report SET status = 'resolved', resolved_by = ?3, resolved_at = ?4
         WHERE subject_uri = ?1 AND label = ?2 AND status = 'open' AND {}",
        appeal("report")
    );
    db.prepare_cached(&sql)?
        .execute(params![subject, val, by, at])?;
    Ok(())
}

/// Takes the account `did` down, or puts it back, in `db`, its
/// conversations' logs, and those of the private spaces it changes
/// ([`super::log::Spaces::of_account`]), told where that changed it:
/// whether it did.
fn account_down(db: &Connection, did: &str, applied: bool, cts: &str) -> rusqlite::Result<bool> {
    let before = super::chat::before_account(db, did)?;
    let spaces = super::log::Spaces::of_account(db, did)?;
    let changed = match applied {
        true => db.execute("INSERT OR IGNORE INTO takedown VALUES (?1, ?2)", [did, cts])?,
        false => db.execute("DELETE FROM takedown WHERE did = ?1", [did])?,
    } == 1;
    if changed {
        before.log(db, super::log::Kind::Hidden, true)?;
        spaces.log(db)?;
    }
    Ok(changed)
}

/// What its owner (`owner`) may appeal of `subject`, as the label it
/// stands as, `src`'s, and when that was given: its takedown, else the
/// newest label on it; or why it may not be: it is not theirs, nothing
/// stands on it, it was done more than [`APPEAL_WINDOW`] ago, or it was
/// appealed already.
pub fn appeal_of(
    db: &Connection,
    src: &str,
    owner: &str,
    subject: &str,
) -> rusqlite::Result<Result<(String, String), &'static str>> {
    let theirs = match atproto::syntax::is_did(subject) {
        true => subject == owner,
        false => super::record_uri(subject).is_some_and(|(did, _, _)| did == owner),
    };
    if !theirs {
        return Ok(Err("only its owner may appeal what was done to it"));
    }
    let sql = format!(
        "SELECT l.val, l.cts FROM label l WHERE l.src = ?1 AND l.uri = ?2 AND {}
         ORDER BY l.val = '{TAKEDOWN}' DESC, l.cts DESC LIMIT 1
         -- sorts: label, the few standing on one subject",
        standing("l", "?3")
    );
    let now = grain::keys::now_iso();
    let found: Option<(String, String)> = db
        .prepare_cached(&sql)?
        .query_row(params![src, subject, now], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((val, cts)) = found else {
        return Ok(Err("grain's moderators did nothing to it that stands"));
    };
    let recent: bool = db.query_row(
        "SELECT ?1 >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?2)",
        params![cts, APPEAL_WINDOW],
        |r| r.get(0),
    )?;
    if !recent {
        return Ok(Err("what was done may be appealed for 30 days after"));
    }
    let sql = format!(
        "SELECT 1 FROM report r WHERE r.subject_uri = ?1 AND r.label = ?2 AND r.reported_by = ?3
           AND r.created_at >= ?4 AND {}",
        appeal("r")
    );
    if db
        .prepare_cached(&sql)?
        .exists(params![subject, val, owner, cts])?
    {
        return Ok(Err("it was appealed already"));
    }
    Ok(Ok((val, cts)))
}

/// Whether `src`'s label `val` stands on `uri` now.
fn stands(db: &Connection, src: &str, uri: &str, val: &str) -> rusqlite::Result<bool> {
    let sql = format!(
        "SELECT 1 FROM label l WHERE l.src = ?1 AND l.uri = ?2 AND l.val = ?3 AND {}",
        standing("l", "?4")
    );
    db.prepare_cached(&sql)?
        .exists(params![src, uri, val, grain::keys::now_iso()])
}

/// [`Index::child_safety`], on `db`.
pub(super) fn child_safety_on(db: &Connection, did: &str) -> rusqlite::Result<bool> {
    let sql = reports_where("WHERE r.subject_did = ?1");
    let mut stmt = db.prepare_cached(&sql)?;
    let reports = stmt.query_map([did], report)?;
    for r in reports {
        if r?.child_safety() {
            return Ok(true);
        }
    }
    let ours = of_account("uri", "?1");
    let sql = format!(
        "SELECT 1 FROM label WHERE val = ?2 AND {ours}
         UNION ALL SELECT 1 FROM self_label WHERE val = ?2 AND {ours}"
    );
    db.prepare_cached(&sql)?.exists([did, labels::CSAE])
}

impl Index {
    /// Keeps `new`, open; the report as kept.
    pub fn file_report(&self, new: &NewReport) -> rusqlite::Result<Report> {
        let filed = self.file(new, false, None, None)?;
        Ok(filed.expect("a report is filed when none is asked to be open"))
    }

    /// Keeps `new`, open, unless a report on its subject asking for its
    /// label is open: a second would only split the review. The report
    /// kept, if one was.
    pub fn file_report_once(&self, new: &NewReport) -> rusqlite::Result<Option<Report>> {
        self.file(new, true, None, None)
    }

    /// Keeps `new`, a report of a message, open, with `messages`, it and
    /// those around it as Grain holds them now, as a JSON array; the report
    /// as kept.
    pub fn file_message_report(&self, new: &NewReport, messages: &str) -> rusqlite::Result<Report> {
        let filed = self.file(new, false, Some(messages), None)?;
        Ok(filed.expect("a report is filed when none is asked to be open"))
    }

    /// Keeps `new`, a report of a record in a private account's space,
    /// open, with `records`, it and what hangs off it as Grain holds them
    /// now, as a JSON array; the report as kept.
    pub fn file_private_report(&self, new: &NewReport, records: &str) -> rusqlite::Result<Report> {
        let filed = self.file(new, false, None, Some(records))?;
        Ok(filed.expect("a report is filed when none is asked to be open"))
    }

    fn file(
        &self,
        new: &NewReport,
        once: bool,
        messages: Option<&str>,
        records: Option<&str>,
    ) -> rusqlite::Result<Option<Report>> {
        let db = self.db.lock().unwrap();
        let id: Option<i64> = db
            .query_row(
                "INSERT INTO report (subject_uri, subject_did, label, reason_type, reason,
                   reported_by, created_at, messages, records)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?9, ?10 WHERE NOT ?8 OR NOT EXISTS (
                   SELECT 1 FROM report WHERE subject_uri = ?1 AND label = ?3
                     AND status = 'open')
                 RETURNING id",
                params![
                    new.subject,
                    new.subject_did,
                    new.label,
                    new.reason_type,
                    new.reason,
                    new.reported_by,
                    new.created_at,
                    once,
                    messages,
                    records
                ],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else { return Ok(None) };
        db.query_row(&reports_where("WHERE r.id = ?1"), [id], report)
            .map(Some)
    }

    /// The reports `filter` holds, newest first, from before the id
    /// `before` if given, `limit` at most; and how many it holds in all. A
    /// kind not of [`KINDS`] holds none.
    pub fn reports(
        &self,
        filter: Filter,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<(Vec<Report>, i64)> {
        let db = self.db.lock().unwrap();
        let before = before.unwrap_or(i64::MAX);
        let kind = of_kind("r", filter.kind).unwrap_or_else(|| "0".into());
        let held = "(?1 IS NULL OR r.status = ?1) AND (?2 IS NULL OR r.label = ?2)
          AND (?3 IS NULL OR r.created_at >= strftime('%Y-%m-%dT%H:%M:%fZ', ?3))
          AND (?4 IS NULL OR r.created_at <= strftime('%Y-%m-%dT%H:%M:%fZ', ?4))";
        let sql = reports_where(&format!(
            "WHERE {held} AND {kind} AND r.id < ?5 ORDER BY r.id DESC LIMIT ?6"
        ));
        let mut stmt = db.prepare_cached(&sql)?;
        let (since, until) = (filter.since, filter.until);
        let at = params![
            filter.status,
            filter.label,
            since,
            until,
            before,
            limit as i64
        ];
        let reports = stmt
            .query_map(at, report)?
            .collect::<rusqlite::Result<_>>()?;
        let total = db.query_row(
            &format!(
                "SELECT count(*) FROM report r WHERE {held} AND {kind}
                 -- scans: report, as only moderators ask, and reports are few beside records"
            ),
            params![filter.status, filter.label, since, until],
            |r| r.get(0),
        )?;
        Ok((reports, total))
    }

    /// Every report against the account `did` or one of its records,
    /// newest first.
    pub fn reports_on(&self, did: &str) -> rusqlite::Result<Vec<Report>> {
        let db = self.db.lock().unwrap();
        let sql = reports_where("WHERE r.subject_did = ?1 ORDER BY r.id DESC");
        let mut stmt = db.prepare_cached(&sql)?;
        let reports = stmt.query_map([did], report)?;
        reports.collect()
    }

    /// The report `id`, if there is one.
    pub fn report(&self, id: i64) -> rusqlite::Result<Option<Report>> {
        let db = self.db.lock().unwrap();
        db.query_row(&reports_where("WHERE r.id = ?1"), [id], report)
            .optional()
    }

    /// Closes the open report `id` as `status` (`resolved` or
    /// `dismissed`), by `by` at `at`, giving out `label` with it, which
    /// resolves the others open on its subject asking for it too, as one
    /// step, telling each reporter, and the subject's owner of a label new
    /// to it, as grain (`src`); the report as it was, or none for one not
    /// open.
    pub fn close_report(
        &self,
        id: i64,
        status: &str,
        by: &str,
        at: &str,
        label: Option<&Label>,
        src: &str,
    ) -> rusqlite::Result<Option<Report>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = reports_where("WHERE r.id = ?1 AND r.status = 'open'");
        let Some(open) = tx.query_row(&sql, [id], report).optional()? else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE report SET status = ?2, resolved_by = ?3, resolved_at = ?4 WHERE id = ?1",
            params![id, status, by, at],
        )?;
        let mut closed = vec![open.clone()];
        let mut told = Vec::new();
        if let Some(label) = label {
            let same = "r.subject_uri = ?1 AND r.label = ?2";
            let values = [open.subject.as_str(), open.label.as_str()];
            closed.extend(resolve_open(&tx, same, &values, by, at)?);
            let new = !stands(&tx, &label.src, &label.uri, &label.val)?;
            give(&tx, label)?;
            if new {
                let val = Some(label.val.as_str());
                tell_owner(&tx, src, &label.uri, notice::LABELED, val, at, &mut told)?;
            }
        }
        let reason = match status {
            "resolved" => notice::REPORT_ACTIONED,
            _ => notice::REPORT_DISMISSED,
        };
        tell_reporters(&tx, src, &closed, reason, at, &mut told)?;
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(Some(open))
    }

    /// Gives out `label`, an admin's (`by`), or its negation, as one step:
    /// given, it resolves the reports open on its subject asking for it;
    /// and the reporters, and the subject's owner where that changed
    /// whether it stands, are told, as its source. One on a story in a
    /// private account's space is Grain's own, in `private_content_label`
    /// ([`super::classify`]).
    pub fn apply_label(&self, label: &Label, by: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let (src, uri, val, at) = (&label.src, &label.uri, &label.val, &label.cts);
        let stood = match super::stories::space_story(uri) {
            Some((_, account, _)) => {
                let stood = stands_private(&tx, uri, val)?;
                give_private(&tx, &account, label)?;
                stood
            }
            None => {
                let stood = stands(&tx, src, uri, val)?;
                give(&tx, label)?;
                stood
            }
        };
        let mut told = Vec::new();
        let named = Some(val.as_str());
        if !label.neg {
            let same = "r.subject_uri = ?1 AND r.label = ?2";
            let closed = resolve_open(&tx, same, &[uri.as_str(), val.as_str()], by, at)?;
            tell_reporters(&tx, src, &closed, notice::REPORT_ACTIONED, at, &mut told)?;
            if !stood {
                tell_owner(&tx, src, uri, notice::LABELED, named, at, &mut told)?;
            }
        } else if stood {
            settle_appeals(&tx, uri, val, by, at)?;
            tell_owner(&tx, src, uri, notice::UNLABELED, named, at, &mut told)?;
        }
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(())
    }

    /// Takes the record `uri` down, or puts it back (`applied` false), by
    /// an admin's (`by`) word, as `src`'s `!takedown` label on it, or that
    /// label's negation, at `cts`, as one step: taken down, it resolves
    /// the reports open on it, and the reporters are told; its author is,
    /// where that changed whether it is down, naming the label its first
    /// report asked for.
    pub fn take_down_record(
        &self,
        src: &str,
        uri: &str,
        applied: bool,
        cts: &str,
        by: &str,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let stood = stands(&tx, src, uri, TAKEDOWN)?;
        let label = Label {
            src: src.into(),
            uri: uri.into(),
            val: TAKEDOWN.into(),
            neg: !applied,
            cts: cts.into(),
            exp: None,
        };
        give(&tx, &label)?;
        let mut told = Vec::new();
        if applied {
            let closed = resolve_open(&tx, "r.subject_uri = ?1", &[uri], by, cts)?;
            tell_reporters(&tx, src, &closed, notice::REPORT_ACTIONED, cts, &mut told)?;
            if !stood {
                let named = closed.first().map(|r| r.label.as_str());
                tell_owner(&tx, src, uri, notice::TAKEDOWN, named, cts, &mut told)?;
            }
        } else if stood {
            settle_appeals(&tx, uri, TAKEDOWN, by, cts)?;
            tell_owner(&tx, src, uri, notice::RESTORED, None, cts, &mut told)?;
        }
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(())
    }

    /// What `owner` may appeal of `subject` ([`APPEALS`]): the label it
    /// stands as, `src`'s, or why they may not.
    pub fn appealable(
        &self,
        src: &str,
        owner: &str,
        subject: &str,
    ) -> rusqlite::Result<Result<String, &'static str>> {
        let found = appeal_of(&self.db.lock().unwrap(), src, owner, subject)?;
        Ok(found.map(|(val, _)| val))
    }

    /// Decides the open appeal `id`, by `by` at `at`, as one step: granted
    /// (`resolved`), what it appealed is undone, its takedown or label
    /// negated as `src`'s, and an account put back; denied (`dismissed`),
    /// it stands. Its owner is told which, naming the label, none for a
    /// takedown. The appeal as it was, or none for none open.
    pub fn decide_appeal(
        &self,
        id: i64,
        granted: bool,
        by: &str,
        at: &str,
        src: &str,
    ) -> rusqlite::Result<Option<Report>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = reports_where(&format!(
            "WHERE r.id = ?1 AND r.status = 'open' AND {}",
            appeal("r")
        ));
        let Some(open) = tx.query_row(&sql, [id], report).optional()? else {
            return Ok(None);
        };
        let status = if granted { "resolved" } else { "dismissed" };
        tx.execute(
            "UPDATE report SET status = ?2, resolved_by = ?3, resolved_at = ?4 WHERE id = ?1",
            params![id, status, by, at],
        )?;
        let (subject, val) = (open.subject.as_str(), open.label.as_str());
        if granted {
            if val == TAKEDOWN && atproto::syntax::is_did(subject) {
                account_down(&tx, subject, false, at)?;
            }
            let undone = Label {
                src: src.into(),
                uri: subject.into(),
                val: val.into(),
                neg: true,
                cts: at.into(),
                exp: None,
            };
            give(&tx, &undone)?;
        }
        let reason = match granted {
            true => notice::APPEAL_GRANTED,
            false => notice::APPEAL_DENIED,
        };
        let named = (val != TAKEDOWN).then_some(val);
        let mut told = Vec::new();
        tell_owner(&tx, src, subject, reason, named, at, &mut told)?;
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(Some(open))
    }

    /// The labels standing on the account `did` and on each of its
    /// records, in the order they were given.
    pub fn labels_on(&self, did: &str) -> rusqlite::Result<Vec<Label>> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT l.src, l.uri, l.val, l.neg, l.cts, l.exp FROM label l
             WHERE {} AND {} ORDER BY l.id
             -- sorts: label, an account's own, by the range of its URIs",
            of_account("l.uri", "?1"),
            standing("l", "?2")
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let labels = stmt.query_map(params![did, grain::keys::now_iso()], label)?;
        labels.collect()
    }

    /// The labels standing on a subject `patterns` names, each a subject
    /// or a prefix ending in `*`, from any of `sources` if any are named,
    /// past the label `after`, `limit` at most; each with its id.
    pub fn query_labels(
        &self,
        patterns: &[&str],
        sources: &[&str],
        after: i64,
        limit: usize,
    ) -> rusqlite::Result<Vec<(i64, Label)>> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT l.src, l.uri, l.val, l.neg, l.cts, l.exp, l.id FROM label l
             WHERE l.id > ?3 AND EXISTS (SELECT 1 FROM json_each(?1) p WHERE l.uri = p.value
               OR (substr(p.value, -1) = '*'
                 AND substr(l.uri, 1, length(p.value) - 1) = substr(p.value, 1, length(p.value) - 1)))
               AND (json_array_length(?2) = 0 OR l.src IN (SELECT value FROM json_each(?2)))
               AND {}
             ORDER BY l.id LIMIT ?4",
            standing("l", "?5")
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let at = params![
            crate::read::list(patterns),
            crate::read::list(sources),
            after,
            limit as i64,
            grain::keys::now_iso()
        ];
        let labels = stmt.query_map(at, |r| Ok((r.get(6)?, label(r)?)))?;
        labels.collect()
    }

    /// Whether the label `val` stands on `uri`, as `src` gave it.
    pub fn labeled(&self, src: &str, uri: &str, val: &str) -> rusqlite::Result<bool> {
        stands(&self.db.lock().unwrap(), src, uri, val)
    }

    /// Whether a child-safety report was ever made against the account
    /// `did` or one of its records, in any state, by its label or its
    /// reason type ([`Report::child_safety`]), or a child-safety label ever
    /// given one of them, negated since or not, or put on one by its
    /// author.
    pub fn child_safety(&self, did: &str) -> rusqlite::Result<bool> {
        child_safety_on(&self.db.lock().unwrap(), did)
    }

    /// Takes the account `did` down, or puts it back (`applied` false), by
    /// an admin's (`by`) word, and says so as `src`'s `!takedown` label on
    /// it, or that label's negation, at `cts`: as one step. Taken down, it
    /// resolves the reports open on it and its records, and the reporters
    /// are told. Where that changed whether it is taken down, its
    /// conversations' logs say so, and it is told, naming the label its
    /// first report asked for.
    pub fn set_takedown(
        &self,
        src: &str,
        did: &str,
        applied: bool,
        cts: &str,
        by: &str,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let changed = account_down(&tx, did, applied, cts)?;
        let label = Label {
            src: src.into(),
            uri: did.into(),
            val: TAKEDOWN.into(),
            neg: !applied,
            cts: cts.into(),
            exp: None,
        };
        give(&tx, &label)?;
        let mut told = Vec::new();
        if applied {
            let closed = resolve_open(&tx, "r.subject_did = ?1", &[did], by, cts)?;
            tell_reporters(&tx, src, &closed, notice::REPORT_ACTIONED, cts, &mut told)?;
            if changed {
                let named = closed.first().map(|r| r.label.as_str());
                tell_owner(&tx, src, did, notice::TAKEDOWN, named, cts, &mut told)?;
            }
        } else if changed {
            settle_appeals(&tx, did, TAKEDOWN, by, cts)?;
            tell_owner(&tx, src, did, notice::RESTORED, None, cts, &mut told)?;
        }
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(())
    }

    /// The CID the index holds `uri`'s record at, if it holds the record.
    pub fn record_cid(&self, uri: &str) -> rusqlite::Result<Option<String>> {
        let table =
            super::record_uri(uri).and_then(|(_, collection, _)| records::table_of(collection));
        let Some(table) = table else {
            return Ok(None);
        };
        let db = self.db.lock().unwrap();
        let sql = format!("SELECT cid FROM {table} WHERE uri = ?1");
        db.query_row(&sql, [uri], |r| r.get(0)).optional()
    }

    /// The pictures of `subject`, an account's bare DID or a record's
    /// AT-URI, as the index holds them, `at_most` of them: an account's
    /// avatar (its profile's, for the profile too), a photo, a story's
    /// picture (not a video, which older writers put there), or a
    /// gallery's first photos. None for anything else.
    pub fn pictures_of(&self, subject: &str, at_most: usize) -> rusqlite::Result<Vec<Picture>> {
        const PROFILE: &str = "social.grain.actor.profile";
        let (sql, key, avatar) = match super::record_uri(subject) {
            None if atproto::syntax::is_did(subject) => (AVATAR_SQL, subject, true),
            Some((did, PROFILE, _)) => (AVATAR_SQL, did, true),
            Some((_, "social.grain.photo", _)) => (PHOTO_SQL, subject, false),
            Some((_, "social.grain.story", _)) => (STORY_SQL, subject, false),
            Some((_, "social.grain.gallery", _)) => (GALLERY_SQL, subject, false),
            _ => return Ok(Vec::new()),
        };
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(sql)?;
        let rows = stmt.query_map(params![key, at_most as i64], |r| {
            Ok(Picture {
                uri: r.get(0)?,
                did: r.get(1)?,
                blob: r.get::<_, records::Json>(2)?.0,
                alt: r.get(3)?,
                avatar,
            })
        })?;
        rows.collect()
    }

    /// The newest `each` records of each collection `did` wrote, as the
    /// index keeps them, and how many it holds of each collection it holds
    /// any of.
    pub fn records_of(
        &self,
        did: &str,
        each: usize,
    ) -> rusqlite::Result<(Vec<Sampled>, Vec<Count>)> {
        let db = self.db.lock().unwrap();
        let (mut sampled, mut counts) = (Vec::new(), Vec::new());
        for &(collection, table) in records::COLLECTIONS {
            let sql = format!("SELECT count(*) FROM {table} WHERE did = ?1");
            let count: i64 = db.query_row(&sql, [did], |r| r.get(0))?;
            if count == 0 {
                continue;
            }
            counts.push((collection, count));
            let sql = format!(
                "SELECT * FROM {table} WHERE did = ?1 ORDER BY indexed_at DESC, uri DESC LIMIT ?2"
            );
            let mut stmt = db.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![did, each as i64], |r| sampled_row(collection, r))?;
            sampled.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok((sampled, counts))
    }

    /// The newest `each` records of each collection `did` wrote in private
    /// accounts' spaces, any account's, by their `at:space/` URIs, each with
    /// the labels of Grain's standing on it ([`private_standing`]), and how
    /// many it holds of each collection it holds any of.
    pub fn private_records_of(
        &self,
        did: &str,
        each: usize,
    ) -> rusqlite::Result<(Vec<PrivateSampled>, Vec<PrivateCount>)> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(
            "SELECT collection, count(*) FROM private_record WHERE did = ?1
             GROUP BY collection ORDER BY collection",
        )?;
        let counts = stmt
            .query_map([did], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let sql = format!(
            "SELECT uri, collection, cid, value, created_at FROM (
               SELECT {uri} AS uri, r.collection, r.cid, r.value, r.created_at,
                 row_number() OVER (PARTITION BY r.collection
                   ORDER BY r.created_at DESC, r.rkey DESC) AS n
               FROM private_record r WHERE r.did = ?1)
             WHERE n <= ?2 ORDER BY collection, created_at DESC, uri DESC",
            uri = super::private::record_uri("r"),
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![did, each as i64], private_sampled)?;
        let mut sampled = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let sql = format!(
            "SELECT l.val, l.cts FROM private_content_label l WHERE l.uri = ?1 AND {}
             ORDER BY l.cts, l.val",
            private_standing("l")
        );
        let mut stmt = db.prepare_cached(&sql)?;
        for record in &mut sampled {
            let labels = stmt.query_map([&record.uri], |r| Ok((r.get(0)?, r.get(1)?)))?;
            record.labels = labels.collect::<rusqlite::Result<_>>()?;
        }
        Ok((sampled, counts))
    }
}

/// How many records of a collection an account has.
pub type Count = (&'static str, i64);

/// A picture of what a report is about, as [`Index::pictures_of`] finds
/// it: the record it is of, its author, its blob ref and alt text, and
/// whether it is an account's avatar.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub uri: String,
    pub did: String,
    pub blob: Value,
    pub alt: Option<String>,
    pub avatar: bool,
}

/// The avatar of the account `?1`, by its profile, at most `?2`.
const AVATAR_SQL: &str = "SELECT uri, did, avatar, NULL FROM profile
  WHERE uri = 'at://' || ?1 || '/social.grain.actor.profile/self' AND avatar IS NOT NULL
  LIMIT ?2";
/// The photo `?1`, at most `?2`.
const PHOTO_SQL: &str = "SELECT uri, did, photo, alt FROM photo WHERE uri = ?1 LIMIT ?2";
/// The story `?1`'s picture, at most `?2`: not a video.
const STORY_SQL: &str = "SELECT uri, did, media, NULL FROM story
  WHERE uri = ?1 AND coalesce(json_extract(media, '$.mimeType'), '') NOT LIKE 'video/%'
  LIMIT ?2";
/// The first `?2` photos of the gallery `?1`.
const GALLERY_SQL: &str = "SELECT p.uri, p.did, p.photo, p.alt FROM gallery_item i
  JOIN photo p ON p.uri = i.item WHERE i.gallery = ?1 ORDER BY i.position LIMIT ?2";

/// How many records of a collection an account has in private accounts'
/// spaces.
pub type PrivateCount = (String, i64);

/// A record of an account's, as [`Index::records_of`] samples them.
#[derive(Debug, Clone, PartialEq)]
pub struct Sampled {
    pub collection: &'static str,
    pub uri: String,
    pub cid: String,
    pub indexed_at: String,
    pub value: Value,
}

/// A record of an account's in a private account's space, as
/// [`Index::private_records_of`] samples them.
#[derive(Debug, Clone, PartialEq)]
pub struct PrivateSampled {
    /// Its `at:space/` URI.
    pub uri: String,
    pub collection: String,
    pub cid: String,
    pub value: Value,
    pub created_at: String,
    /// Grain's labels standing on it: each its value and when given.
    pub labels: Vec<(String, String)>,
}

/// A row of [`Index::private_records_of`]'s sample, its labels yet to read.
fn private_sampled(r: &rusqlite::Row) -> rusqlite::Result<PrivateSampled> {
    let value: String = r.get(3)?;
    Ok(PrivateSampled {
        uri: r.get(0)?,
        collection: r.get(1)?,
        cid: r.get(2)?,
        value: serde_json::from_str(&value).unwrap_or(Value::Null),
        created_at: r.get(4)?,
        labels: Vec::new(),
    })
}

/// A row of [`Index::records_of`]'s sample of `collection`.
fn sampled_row(collection: &'static str, r: &rusqlite::Row) -> rusqlite::Result<Sampled> {
    Ok(Sampled {
        collection,
        uri: r.get("uri")?,
        cid: r.get("cid")?,
        indexed_at: r.get("indexed_at")?,
        value: records::value(collection, r)?,
    })
}
