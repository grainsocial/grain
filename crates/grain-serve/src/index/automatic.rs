//! What grain does of its own, as the index keeps it, for its operator to
//! read and undo ([`crate::automatic`]): every action a label of grain's
//! labeler, given with a reason saying why (`label.reason`, null for a
//! person's), which negating takes back for good.
//!
//! - **A threshold of reports** ([`Index::hide_reported`]): a gallery,
//!   story, photo or comment that [`Rules::reports`] established accounts
//!   ([`established`]) reported within [`Rules::report_hours`], in reports
//!   still open, is hidden pending review, a `!hide` label (`report-threshold:
//!   …`). Reports about the safety of a child never count, and nothing of an
//!   account with any is acted on: a person handles those.
//! - **Repeat offenders** ([`Index::repeat_offenders`]): an account whose
//!   records grain's labeler labelled `porn` or `sexual` automatically
//!   (as the classifiers label galleries, photos and stories,
//!   [`super::classify`]) [`Rules::repeats`] times within
//!   [`Rules::repeat_days`], labels standing, of records it posted within
//!   them too ([`POSTED`]: by their own `createdAt`, so a back catalogue
//!   imported at once counts not),
//!   is labelled `sexual` itself (`repeat-offender: …`), which hides what it
//!   posts from anyone with adult content off
//!   ([`crate::read::moderation::unfiltered`]), and a report of it by grain
//!   waits on a person. The labels of private accounts' spaces count not:
//!   a label on an account anyone may query would say what its space holds.
//!
//! Neither gives a label grain ever gave or negated on its subject before
//! ([`ever`]): a person's negation stands, and one action is not taken twice.
//! Each label is given as the classifiers give theirs, by the one writer
//! of what grain labels of its own ([`give_automatically`]).
//! A person closing a report on what either labelled settles it
//! ([`Index::decided`]): resolved, the label is confirmed as theirs;
//! dismissed, with no other report waiting, it is negated. So too a
//! classifier's label and the report grain filed of its own asking for
//! it: dismissed, with no other report asking for it, it is negated.
//!
//! A classifier's label scored past [`Rules::sure`] (`explicit` 0.9,
//! `sexual` 0.8) is given with no report: nothing of it waits on a person.
//! It stands, listed as any other, until a person negates it or its owner
//! appeals it and a person grants that.
//!
//! [`Index::automatic_actions`] lists them, with the classifiers' labels
//! (`<classifier>: <signal> <score>`, `bridged`), those of private
//! accounts' spaces (`private_content_label`) and the holds known-CSAM
//! matches filed ([`Index::hold`]), newest first, each with whether it
//! stands, a person negated it, or a person confirmed it, and the report
//! open on its subject, if any: a label with none waits on no one.

use super::classify::give_automatically;
use super::moderation::{NewReport, Report, appeal, child_safety_on, of_account, standing};
use super::{Index, record_uri, schema};
use grain::labels;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

/// The label a threshold of reports hides a record with.
pub const HIDE: &str = "!hide";
/// The label a repeat offender's account gets.
pub const ACCOUNT_LABEL: &str = "sexual";
/// The labels of a record that count towards its account's.
pub const ADULT: [&str; 2] = ["porn", "sexual"];
/// The collections whose records a threshold of reports hides.
pub const REPORTED: [&str; 4] = [
    "social.grain.gallery",
    "social.grain.story",
    "social.grain.photo",
    "social.grain.comment",
];
/// Where [`Index::repeat_offenders`] read grain's labels to, in
/// `stream_cursor`.
pub const CURSOR: &str = "automatic:labels";
/// How many labels [`Index::repeat_offenders`] reads a pass.
const PASS: i64 = 1000;

/// The kinds of action, as `listAutomaticActions` names them.
pub mod kind {
    /// A classifier's label.
    pub const CLASSIFIER: &str = "classifier";
    /// A record hidden by a threshold of reports.
    pub const REPORT_THRESHOLD: &str = "reportThreshold";
    /// An account labelled for its records' labels.
    pub const REPEAT_OFFENDER: &str = "repeatOffender";
    /// A bridged account's post labelled `spam`.
    pub const BRIDGED: &str = "bridged";
    /// A record held for matching known CSAM.
    pub const CSAM_HOLD: &str = "csamHold";
    /// Every kind.
    pub const ALL: [&str; 5] = [
        CLASSIFIER,
        REPORT_THRESHOLD,
        REPEAT_OFFENDER,
        BRIDGED,
        CSAM_HOLD,
    ];
}

/// How each rule's reason starts.
pub(super) const THRESHOLD_REASON: &str = "report-threshold";
const REPEAT_REASON: &str = "repeat-offender";
const BRIDGED_REASON: &str = "bridged";

/// When the rules act.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    /// How many established accounts' reports hide a record; 0 hides none.
    pub reports: usize,
    /// The hours those reports are made within.
    pub report_hours: u32,
    /// How many days the index must have held an account's Grain profile
    /// for its reports to count.
    pub established_days: u32,
    /// How many of an account's records labelled `porn` or `sexual`
    /// automatically label it; 0 labels none.
    pub repeats: usize,
    /// The days those labels are given within.
    pub repeat_days: u32,
    /// The score of `explicit` at or past which a classifier's `porn`
    /// label is given with no report waiting on a person
    /// ([`Rules::sure`]); none sends every one to the queue.
    pub sure_explicit: Option<f64>,
    /// The same for `sexual`, its label `sexual`.
    pub sure_sexual: Option<f64>,
}

impl Default for Rules {
    /// The scores past which moderators confirmed the classifiers' labels
    /// (42 of their reports, closed by 2026-12-20): `sexual` from 0.6 to
    /// 0.9 resolved 6 of 6, so 0.8; `explicit`, decided once, at a margin
    /// over its own threshold (0.75), 0.9. `nudity` stays with a person,
    /// resolved 3 of 27 even at 0.90 to 0.95.
    fn default() -> Rules {
        Rules {
            reports: 3,
            report_hours: 24,
            established_days: 30,
            repeats: 3,
            repeat_days: 7,
            sure_explicit: Some(0.9),
            sure_sexual: Some(0.8),
        }
    }
}

impl Rules {
    /// Whether a classifier's label by `signal`, scored `score`, is sure
    /// enough to stand with no report waiting on a person: `explicit` at
    /// or past [`Rules::sure_explicit`], `sexual` at or past
    /// [`Rules::sure_sexual`]; no other signal ever is.
    pub fn sure(&self, signal: &str, score: f64) -> bool {
        let at = match signal {
            "explicit" => self.sure_explicit,
            "sexual" => self.sure_sexual,
            _ => None,
        };
        at.is_some_and(|at| score >= at)
    }
}

/// `now` moved by the SQLite modifier `by`, as the index writes times.
const SHIFTED: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', ?3, ?4)";

/// When the record a label `l` is on was posted, as the repeat-offender
/// rule counts it, `?3` being now: its own `createdAt` (its gallery's,
/// photo's or story's, `g`, `p` or `s`), as the record says it was
/// written, not when grain indexed or labelled it. Where that is in the
/// future or no datetime, the record has no date to trust, and it is when
/// the index first held it (`indexed_at`); where the index holds no
/// record, deleted since or never read, when it was labelled (`l.cts`).
const POSTED: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', CASE
    WHEN strftime('%Y-%m-%dT%H:%M:%fZ', coalesce(g.created_at, p.created_at, s.created_at))
      <= strftime('%Y-%m-%dT%H:%M:%fZ', ?3)
    THEN coalesce(g.created_at, p.created_at, s.created_at)
    ELSE coalesce(g.indexed_at, p.indexed_at, s.indexed_at, l.cts) END)";

/// Whether any label of `val` was ever given on `uri`, or negated: as
/// [`give_automatically`] asks before it gives one.
fn ever(db: &Connection, uri: &str, val: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT 1 FROM label WHERE uri = ?1 AND val = ?2";
    db.prepare_cached(sql)?.exists([uri, val])
}

/// Whether `did`'s reports of what `author` wrote count towards hiding
/// it: the index has held its Grain profile for `days` days at `now`, it
/// wrote a gallery, story or comment, favorited or followed; it is shown
/// ([`schema::shown`]), carries no label of `src`'s, and neither it nor
/// `author` blocks the other.
pub fn established(
    db: &Connection,
    did: &str,
    author: &str,
    src: &str,
    now: &str,
    days: u32,
) -> rusqlite::Result<bool> {
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM profile p
             WHERE p.uri = 'at://' || ?1 || '/social.grain.actor.profile/self'
               AND p.indexed_at <= {SHIFTED})
           AND (EXISTS (SELECT 1 FROM gallery WHERE did = ?1)
             OR EXISTS (SELECT 1 FROM story WHERE did = ?1)
             OR EXISTS (SELECT 1 FROM comment WHERE did = ?1)
             OR EXISTS (SELECT 1 FROM favorite WHERE did = ?1)
             OR EXISTS (SELECT 1 FROM follow WHERE did = ?1))
           AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM label l WHERE l.uri = ?1 AND l.src = ?5 AND {})",
        schema::shown("?1"),
        crate::read::moderation::unblocked("?1", "?2"),
        standing("l", "?3"),
    );
    let ago = format!("-{days} days");
    db.prepare_cached(&sql)?
        .query_row(params![did, author, now, ago, src], |r| r.get(0))
}

/// The kind of a label grain gave automatically for `reason`.
pub fn kind_of(reason: &str) -> &'static str {
    match reason {
        r if r.starts_with(&format!("{THRESHOLD_REASON}:")) => kind::REPORT_THRESHOLD,
        r if r.starts_with(&format!("{REPEAT_REASON}:")) => kind::REPEAT_OFFENDER,
        BRIDGED_REASON => kind::BRIDGED,
        _ => kind::CLASSIFIER,
    }
}

/// SQL that holds where the label `l`, given automatically, is of `kind`
/// ([`kind_of`]), or of any for none; none where no label is.
fn label_of_kind(l: &str, kind: Option<&str>) -> Option<String> {
    let threshold = format!("{l}.reason LIKE '{THRESHOLD_REASON}:%'");
    let repeat = format!("{l}.reason LIKE '{REPEAT_REASON}:%'");
    let bridged = format!("{l}.reason = '{BRIDGED_REASON}'");
    Some(match kind {
        None => "1".into(),
        Some(kind::REPORT_THRESHOLD) => threshold,
        Some(kind::REPEAT_OFFENDER) => repeat,
        Some(kind::BRIDGED) => bridged,
        Some(kind::CLASSIFIER) => format!("NOT ({threshold} OR {repeat} OR {bridged})"),
        Some(_) => return None,
    })
}

/// Which actions a list holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ActionFilter<'a> {
    /// Of this kind ([`kind::ALL`]), or any.
    pub kind: Option<&'a str>,
    /// Taken at or after this time, if given.
    pub since: Option<&'a str>,
    /// Taken at or before this time, if given.
    pub until: Option<&'a str>,
}

/// Where a list of actions picks up: past the action taken at `at`, from
/// the source ranked `rank`, with the id `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct After {
    pub at: String,
    pub rank: u8,
    pub id: i64,
}

impl After {
    /// The cursor a page's last action gives.
    pub fn of(action: &Action) -> After {
        After {
            at: action.created_at.clone(),
            rank: action.source.rank(),
            id: action.row,
        }
    }

    /// As a cursor says it.
    pub fn cursor(&self) -> String {
        format!("{}::{}:{}", self.at, self.rank, self.id)
    }

    /// What `cursor` says; none for one that is not a cursor.
    pub fn parse(cursor: &str) -> Option<After> {
        let (at, rest) = cursor.split_once("::")?;
        let (rank, id) = rest.split_once(':')?;
        Some(After {
            at: at.into(),
            rank: rank.parse().ok().filter(|r| *r < 3)?,
            id: id.parse().ok()?,
        })
    }
}

/// Where an action is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `label`: grain's labeler's, given with a reason.
    Label,
    /// `private_content_label`: in a private account's space.
    Private,
    /// `report`, with `hold` set: a known-CSAM match's hold.
    Hold,
}

impl Source {
    /// Its place among actions taken at once.
    pub fn rank(self) -> u8 {
        self as u8
    }

    /// What its actions' ids start with.
    pub fn prefix(self) -> &'static str {
        match self {
            Source::Label => "label",
            Source::Private => "private",
            Source::Hold => "hold",
        }
    }
}

/// Something grain did of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub source: Source,
    /// Its row's id in its source.
    pub row: i64,
    pub kind: &'static str,
    /// An account's bare DID, a record's AT-URI, or a record's `at:space/`
    /// URI in a private account's space.
    pub subject: String,
    /// The account the subject is, or whose record or space it is.
    pub subject_did: String,
    /// The label given; `csae` for a hold.
    pub val: String,
    pub reason: Option<String>,
    /// `standing`, `negated` or `confirmed`.
    pub state: &'static str,
    /// When a person negated or confirmed it.
    pub decided_at: Option<String>,
    /// The open report on its subject that confirms it, if any; a hold's
    /// own.
    pub report: Option<i64>,
    /// Whether its account has anything about the safety of a child
    /// ([`super::Index::child_safety`]).
    pub child_safety: bool,
    pub created_at: String,
}

impl Action {
    /// Its id, unique among actions.
    pub fn id(&self) -> String {
        format!("{}:{}", self.source.prefix(), self.row)
    }
}

/// The time past every one the index writes.
const PAST: &str = "\u{10FFFF}";

/// SQL that holds where the time `at` is at or after `?3` and at or before
/// `?4`, each a datetime if bound, made as the index writes times.
fn within(at: &str) -> String {
    format!(
        "(?3 IS NULL OR {at} >= strftime('%Y-%m-%dT%H:%M:%fZ', ?3))
         AND (?4 IS NULL OR {at} <= strftime('%Y-%m-%dT%H:%M:%fZ', ?4))"
    )
}

/// The state of the label `id` on `uri` (`val`), given at `cts`, as the
/// latest word on them in `table` since says (of `src`'s, in `label`):
/// none, or a later automatic one, stands; a negation negated it; a
/// person's confirmed it; and when.
fn label_state(
    db: &Connection,
    table: &str,
    src: Option<&str>,
    (uri, val, cts, id): (&str, &str, &str, i64),
) -> rusqlite::Result<(&'static str, Option<String>)> {
    let of_src = match src {
        Some(_) => "AND n.src = ?5",
        None => "AND ?5 IS NULL",
    };
    let sql = format!(
        "SELECT n.neg, n.reason, n.cts FROM {table} n WHERE n.uri = ?1 AND n.val = ?2 {of_src}
           AND n.cts >= ?3 AND (n.cts > ?3 OR n.id > ?4)
         ORDER BY n.cts DESC, n.id DESC LIMIT 1
         -- sorts: {table}, the few given one subject"
    );
    let latest: Option<(bool, Option<String>, String)> = db
        .prepare_cached(&sql)?
        .query_row(params![uri, val, cts, id, src], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    Ok(match latest {
        Some((true, _, at)) => ("negated", Some(at)),
        Some((false, None, at)) => ("confirmed", Some(at)),
        _ => ("standing", None),
    })
}

/// The oldest report open on `subject` that a person made, neither an
/// appeal nor a hold.
fn open_report(db: &Connection, subject: &str) -> rusqlite::Result<Option<i64>> {
    let sql = format!(
        "SELECT r.id FROM report r WHERE r.subject_uri = ?1 AND r.status = 'open' AND r.hold = 0
           AND NOT {} ORDER BY r.id LIMIT 1",
        appeal("r")
    );
    db.prepare_cached(&sql)?
        .query_row([subject], |r| r.get(0))
        .optional()
}

/// The bounds of a page of `source`, past `after`: the time and id its
/// rows are at or before.
fn bounds(source: Source, after: &Option<After>) -> (String, i64) {
    let Some(after) = after else {
        return (PAST.into(), i64::MAX);
    };
    let id = match source.rank().cmp(&after.rank) {
        std::cmp::Ordering::Less => i64::MIN,
        std::cmp::Ordering::Equal => after.id,
        std::cmp::Ordering::Greater => i64::MAX,
    };
    (after.at.clone(), id)
}

/// A label row a page holds: its id, subject, value, reason, time and
/// account.
type Row = (i64, String, String, Option<String>, String, String);

impl Index {
    /// Hides the record `uri` pending review, as `src`, at `now`, where
    /// `rules` say its reports are enough ([`Rules::reports`]): a `!hide`
    /// label saying so. Not a record of [`REPORTED`], one of an account
    /// with anything about the safety of a child, nor one ever hidden
    /// before or a person showed again ([`ever`]). Whether it hid it.
    pub fn hide_reported(
        &self,
        src: &str,
        uri: &str,
        rules: &Rules,
        now: &str,
    ) -> rusqlite::Result<bool> {
        let Some((did, collection, _)) = record_uri(uri) else {
            return Ok(false);
        };
        if rules.reports == 0 || !REPORTED.contains(&collection) {
            return Ok(false);
        }
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if child_safety_on(&tx, did)? || ever(&tx, uri, HIDE)? {
            return Ok(false);
        }
        let sql = format!(
            "SELECT r.reported_by, r.label, r.reason_type FROM report r
             WHERE r.subject_uri = ?1 AND r.status = 'open' AND r.hold = 0
               AND r.created_at >= {SHIFTED} AND r.reported_by NOT IN (?2, ?5) AND NOT {}
             ORDER BY r.id",
            appeal("r")
        );
        let hours = format!("-{} hours", rules.report_hours);
        let mut stmt = tx.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![uri, src, now, hours, did], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        let rows: Vec<(String, String, Option<String>)> = rows.collect::<Result<_, _>>()?;
        drop(stmt);
        let mut counted: Vec<String> = Vec::new();
        for (by, label, reason_type) in rows {
            if counted.len() >= rules.reports
                || counted.contains(&by)
                || labels::child_safety(&label, reason_type.as_deref())
            {
                continue;
            }
            if established(&tx, &by, did, src, now, rules.established_days)? {
                counted.push(by);
            }
        }
        if counted.len() < rules.reports {
            return Ok(false);
        }
        let reason = format!(
            "{THRESHOLD_REASON}: reported by {} established accounts within {} hours",
            counted.len(),
            rules.report_hours
        );
        let mut told = Vec::new();
        give_automatically(&tx, src, uri, HIDE, &reason, now, &mut told)?;
        tx.commit()?;
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(true)
    }

    /// Labels the accounts whose records `src` labelled `porn` or `sexual`
    /// automatically, since it last looked ([`CURSOR`]), where `rules`
    /// say they have been labelled so often ([`Rules::repeats`]), as
    /// [`Index::repeat_offender`] does, at `now`; those it labelled.
    pub fn repeat_offenders(
        &self,
        src: &str,
        rules: &Rules,
        now: &str,
    ) -> rusqlite::Result<Vec<String>> {
        if rules.repeats == 0 {
            return Ok(Vec::new());
        }
        let after = self.cursor(CURSOR)?.unwrap_or(0);
        let rows: Vec<(i64, String, Option<String>)> = {
            let db = self.db.lock().unwrap();
            let adult = ADULT.map(|v| format!("'{v}'")).join(",");
            let sql = format!(
                "SELECT id, uri, reason FROM label WHERE src = ?1 AND id > ?2 AND neg = 0
                   AND val IN ({adult}) ORDER BY id LIMIT ?3"
            );
            let mut stmt = db.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![src, after, PASS], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let mut labelled = Vec::new();
        let mut seen = Vec::new();
        for (_, uri, reason) in &rows {
            let did = record_uri(uri).map(|(did, _, _)| did);
            let Some(did) = did.filter(|_| reason.is_some()) else {
                continue;
            };
            if seen.contains(&did) {
                continue;
            }
            seen.push(did);
            if self.repeat_offender(src, did, rules, now)? {
                labelled.push(did.to_string());
            }
        }
        if let Some((last, _, _)) = rows.last() {
            self.set_cursor(CURSOR, *last)?;
        }
        Ok(labelled)
    }

    /// Labels the account `did` `sexual` as `src`, at `now`, where `src`
    /// labelled [`Rules::repeats`] of its records `porn` or `sexual`
    /// automatically, records posted within [`Rules::repeat_days`]
    /// ([`POSTED`]) and labelled within them, labels that stand, and files
    /// a report of it, by `src`, for a person to confirm. A back catalogue
    /// imported now counts not: what was posted months ago is no spree.
    /// Not an account with anything about the safety of a child, nor one
    /// ever labelled `sexual` before or a person cleared of it ([`ever`]).
    /// Whether it labelled it.
    pub fn repeat_offender(
        &self,
        src: &str,
        did: &str,
        rules: &Rules,
        now: &str,
    ) -> rusqlite::Result<bool> {
        if rules.repeats == 0 {
            return Ok(false);
        }
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if child_safety_on(&tx, did)? || ever(&tx, did, ACCOUNT_LABEL)? {
            return Ok(false);
        }
        let adult = ADULT.map(|v| format!("'{v}'")).join(",");
        let sql = format!(
            "SELECT count(DISTINCT l.uri) FROM label l
               LEFT JOIN gallery g ON g.uri = l.uri
               LEFT JOIN photo p ON p.uri = l.uri
               LEFT JOIN story s ON s.uri = l.uri
             WHERE {} AND l.uri != ?1 AND l.src = ?2
               AND l.val IN ({adult}) AND l.reason IS NOT NULL AND l.cts >= {SHIFTED}
               AND {POSTED} >= {SHIFTED} AND {}",
            of_account("l.uri", "?1"),
            standing("l", "?3"),
        );
        let days = format!("-{} days", rules.repeat_days);
        let count: i64 = tx
            .prepare_cached(&sql)?
            .query_row(params![did, src, now, days], |r| r.get(0))?;
        if (count as usize) < rules.repeats {
            return Ok(false);
        }
        let reason = format!(
            "{REPEAT_REASON}: {count} of its records posted within {} days labelled porn or sexual",
            rules.repeat_days
        );
        let mut told = Vec::new();
        give_automatically(&tx, src, did, ACCOUNT_LABEL, &reason, now, &mut told)?;
        tx.commit()?;
        drop(db);
        told.iter().for_each(|uri| self.to_push(uri));
        self.file_report_once(&NewReport {
            subject: did,
            subject_did: did,
            label: ACCOUNT_LABEL,
            reason_type: None,
            reason: Some(&reason),
            reported_by: src,
            created_at: now,
        })?;
        Ok(true)
    }

    /// Dismisses the reports `src` filed of its own on `subject` asking
    /// for `val`, open still, as `by` at `now`, once a person negated
    /// `val` there: nothing of it waits on a person any more. How many.
    pub fn withdraw(
        &self,
        src: &str,
        subject: &str,
        val: &str,
        by: &str,
        now: &str,
    ) -> rusqlite::Result<usize> {
        let db = self.db.lock().unwrap();
        db.prepare_cached(
            "UPDATE report SET status = 'dismissed', resolved_by = ?4, resolved_at = ?5
             WHERE subject_uri = ?1 AND label = ?2 AND reported_by = ?3 AND status = 'open'
               AND hold = 0",
        )?
        .execute(params![subject, val, src, by, now])
    }

    /// Settles what `src` did of its own to the subject of `closed`, one
    /// of the reports on it, once a person (`by`) closed it at `now`: a
    /// record a threshold of reports hid, or an account labelled for its
    /// records' labels, is confirmed where the report was resolved, as
    /// that person's label too, and shown again where it was dismissed and
    /// no report waits on it any more, its label negated. The label a
    /// classifier gave with a report of `src`'s own, asking for it, is
    /// negated where that report was dismissed and no other asks for it
    /// (resolved, closing it gave the label as the person's). Whether it
    /// settled any.
    pub fn decided(
        &self,
        src: &str,
        closed: &Report,
        resolved: bool,
        by: &str,
        now: &str,
    ) -> rusqlite::Result<bool> {
        let (subject, asked) = (closed.subject.as_str(), closed.label.as_str());
        let own = closed.reported_by == src;
        let (vals, waiting, asking) = {
            let db = self.db.lock().unwrap();
            let sql = format!(
                "SELECT l.val, l.reason FROM label l WHERE l.uri = ?1 AND l.src = ?2
                   AND (l.reason LIKE '{THRESHOLD_REASON}:%' OR l.reason LIKE '{REPEAT_REASON}:%'
                     OR (?4 AND l.val = ?5 AND l.reason IS NOT NULL))
                   AND {}",
                standing("l", "?3")
            );
            let mut stmt = db.prepare_cached(&sql)?;
            let at = params![subject, src, now, own, asked];
            let vals = stmt.query_map(at, |r| Ok((r.get(0)?, r.get(1)?)))?;
            let vals: Vec<(String, String)> = vals.collect::<Result<_, _>>()?;
            let sql = format!(
                "SELECT 1 FROM report r WHERE r.subject_uri = ?1 AND r.label = ?2
                   AND r.status = 'open' AND r.hold = 0 AND NOT {}",
                appeal("r")
            );
            let asking = db.prepare_cached(&sql)?.exists([subject, asked])?;
            (vals, open_report(&db, subject)?.is_some(), asking)
        };
        let mut settled = false;
        for (val, reason) in vals {
            let classified = kind_of(&reason) == kind::CLASSIFIER;
            let neg = match resolved {
                true if val == asked => continue,
                true => false,
                false if classified && asking => continue,
                false if !classified && waiting => continue,
                false => true,
            };
            let label = super::Label {
                src: src.into(),
                uri: subject.into(),
                val,
                neg,
                cts: now.into(),
                exp: None,
            };
            self.apply_label(&label, by)?;
            settled = true;
        }
        Ok(settled)
    }

    /// What `src` did of its own that `filter` names, newest first, past
    /// `after` if given, `limit` at most and one more where there are
    /// more: the labels it gave automatically, in public and in private
    /// accounts' spaces, and the holds of known-CSAM matches.
    pub fn automatic_actions(
        &self,
        src: &str,
        filter: ActionFilter,
        after: Option<After>,
        limit: usize,
    ) -> rusqlite::Result<Vec<Action>> {
        let db = self.db.lock().unwrap();
        let (since, until) = (filter.since, filter.until);
        let more = limit as i64 + 1;
        let mut found = Vec::new();
        if let Some(kind) = label_of_kind("l", filter.kind) {
            for (source, table) in [
                (Source::Label, "label"),
                (Source::Private, "private_content_label"),
            ] {
                let (at, id) = bounds(source, &after);
                // `+l.src`: grain gave nearly every label, so its index of
                // sources would pick out them all; the automatic ones by
                // time are few.
                let (of_src, account) = match source {
                    Source::Label => ("+l.src = ?6", "''"),
                    _ => ("?6 IS NOT NULL", "l.account"),
                };
                let sql = format!(
                    "SELECT l.id, l.uri, l.val, l.reason, l.cts, {account} FROM {table} l
                     WHERE l.reason IS NOT NULL AND l.cts <= ?1 AND (l.cts < ?1 OR l.id < ?2)
                       AND {} AND l.neg = 0 AND {of_src} AND {kind}
                     ORDER BY l.cts DESC, l.id DESC LIMIT ?5",
                    within("l.cts")
                );
                let mut stmt = db.prepare_cached(&sql)?;
                let rows = stmt.query_map(params![at, id, since, until, more, src], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?;
                let rows: Vec<Row> = rows.collect::<Result<_, _>>()?;
                for (row, uri, val, reason, cts, account) in rows {
                    let state_src = (source == Source::Label).then_some(src);
                    let (state, decided_at) =
                        label_state(&db, table, state_src, (&uri, &val, &cts, row))?;
                    let subject_did = match source {
                        Source::Label => record_uri(&uri).map_or(uri.as_str(), |(d, _, _)| d),
                        _ => account.as_str(),
                    };
                    found.push(Action {
                        source,
                        row,
                        kind: kind_of(reason.as_deref().unwrap_or_default()),
                        subject_did: subject_did.to_string(),
                        report: open_report(&db, &uri)?,
                        subject: uri,
                        val,
                        reason,
                        state,
                        decided_at,
                        child_safety: false,
                        created_at: cts,
                    });
                }
            }
        }
        if matches!(filter.kind, None | Some(kind::CSAM_HOLD)) {
            let (at, id) = bounds(Source::Hold, &after);
            let sql = format!(
                "SELECT r.id, r.subject_uri, r.subject_did, r.label, r.reason, r.created_at,
                   r.status, r.resolved_at FROM report r
                 WHERE r.hold = 1 AND r.created_at <= ?1 AND (r.created_at < ?1 OR r.id < ?2)
                   AND {}
                 ORDER BY r.created_at DESC, r.id DESC LIMIT ?5",
                within("r.created_at")
            );
            let mut stmt = db.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![at, id, since, until, more], |r| {
                let status: String = r.get(6)?;
                let state = match status.as_str() {
                    "open" => "standing",
                    "resolved" => "confirmed",
                    _ => "negated",
                };
                Ok(Action {
                    source: Source::Hold,
                    row: r.get(0)?,
                    kind: kind::CSAM_HOLD,
                    subject: r.get(1)?,
                    subject_did: r.get(2)?,
                    val: r.get(3)?,
                    reason: r.get(4)?,
                    state,
                    decided_at: r.get(7)?,
                    report: Some(r.get(0)?),
                    child_safety: true,
                    created_at: r.get(5)?,
                })
            })?;
            found.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        found.sort_by(|a, b| {
            let key = |x: &Action| (x.source.rank(), std::cmp::Reverse(x.row));
            b.created_at.cmp(&a.created_at).then(key(a).cmp(&key(b)))
        });
        found.truncate(limit + 1);
        let mut cleared: HashMap<String, bool> = HashMap::new();
        for action in &mut found {
            if let Some(&known) = cleared.get(&action.subject_did) {
                action.child_safety |= known;
                continue;
            }
            let child_safety = child_safety_on(&db, &action.subject_did)?;
            cleared.insert(action.subject_did.clone(), child_safety);
            action.child_safety |= child_safety;
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_says_where_a_page_ended() {
        let after = After {
            at: "2026-12-14T12:00:00.000Z".into(),
            rank: 1,
            id: 42,
        };
        assert_eq!(After::parse(&after.cursor()), Some(after));
        for wrong in ["", "x", "t::9:1", "t::0:x", "t::0"] {
            assert_eq!(After::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_reason_says_its_kind() {
        assert_eq!(kind_of("report-threshold: 3"), kind::REPORT_THRESHOLD);
        assert_eq!(kind_of("repeat-offender: 3"), kind::REPEAT_OFFENDER);
        assert_eq!(kind_of("bridged"), kind::BRIDGED);
        assert_eq!(kind_of("story-nsfw: explicit 0.93"), kind::CLASSIFIER);
        assert_eq!(label_of_kind("l", Some(kind::CSAM_HOLD)), None);
        assert_eq!(label_of_kind("l", Some("nope")), None);
    }
}
