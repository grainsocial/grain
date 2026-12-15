//! What the labelers grain follows say, as the index keeps it
//! (`network_label`): each labeler's latest word on each subject and
//! value it takes, and what that hides ([`super::schema::honoured`]).
//! [`crate::labeler`] follows each labeler; this keeps what it hears.
//!
//! Of each labeler, only the values it is followed for are taken
//! ([`DEFAULT_VALUES`] unless its operator names others), on grain's own
//! records (`social.grain.*`) and on the accounts the index tracks: what
//! it says of anything else is left. A value hides what it is on as
//! grain's own label of it does ([`HIDING`]), so one that hides nothing
//! there is kept and changes nothing. A label that comes to hide its
//! subject has the CDN forget its images ([`Index::uncache`]); one negated
//! shows it again, its images drawn afresh as they are next asked for. A
//! labeler's negation undoes only its own label: the word is kept by
//! source.

use super::moderation::of_account;
use super::{Index, Label, chat, log, record_uri, schema};
use crate::accounts::PREFIX;
use rusqlite::{Connection, params};

/// The values taken of a labeler that names none: a moderator's
/// takedown, an account's suspension, and hiding from everyone, which no
/// reader's choice undoes; and adult content and nudity, which each
/// reader's content filters decide as they do grain's own labels of them
/// ([`crate::read::moderation::unfiltered`]).
pub const DEFAULT_VALUES: [&str; 6] =
    ["!takedown", "!suspend", "!hide", "porn", "sexual", "nudity"];

/// The values that leave an account out wherever it would be shown, as an
/// admin's takedown does ([`schema::shown`]): `!hide` hides an account as
/// it hides a record, for it means hide, not warn.
pub const ACCOUNT_DOWN: [&str; 3] = ["!takedown", "!suspend", "!hide"];

/// The values that hide what they are on: grain's own hiding labels
/// ([`schema::HIDDEN_LABELS`]), and an account's suspension.
pub const HIDING: [&str; 10] = [
    "!hide",
    "!takedown",
    "csae",
    "spam",
    "copyright",
    "gore",
    "nsfl",
    "dmca-violation",
    "doxxing",
    "!suspend",
];

/// What became of a label heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// Not one grain takes: a value its labeler is not followed for, or
    /// a subject that is not a grain record or a tracked account.
    Left,
    /// Older than the word kept on its subject and value: it changes
    /// nothing.
    Stale,
    /// Kept, its subject now hidden by the labeler or not.
    Kept { hidden: bool },
}

const KEEP_SQL: &str = "INSERT INTO network_label (uri, val, src, cid, neg, cts, exp)
  VALUES (?1, ?2, ?3, ?4, ?5, coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', ?6), ?6),
    coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', ?7), ?7))
  ON CONFLICT (uri, val, src) DO UPDATE SET
    cid = excluded.cid, neg = excluded.neg, cts = excluded.cts, exp = excluded.exp
  WHERE excluded.cts >= network_label.cts";

/// Whether a labeler hides `subject` now, by any value that hides.
fn hidden(db: &Connection, subject: &str) -> rusqlite::Result<bool> {
    let sql = format!("SELECT {}", schema::honoured("?1", &HIDING));
    db.prepare_cached(&sql)?.query_row([subject], |r| r.get(0))
}

impl Index {
    /// Whether `label` is one grain takes of a labeler followed for
    /// `values`: one of them, on a grain record or an account the index
    /// tracks.
    pub fn takes(&self, label: &atproto::label::Label, values: &[String]) -> bool {
        let subject = label.uri.as_str();
        values.contains(&label.val)
            && match atproto::syntax::is_did(subject) {
                true => self.tracks(subject),
                false => record_uri(subject).is_some_and(|(_, c, _)| c.starts_with(PREFIX)),
            }
    }

    /// Keeps `label`, of a labeler followed for `values`, where grain
    /// takes it ([`Index::takes`]) and it is newer than its labeler's word
    /// kept on its subject and value. An account it hides or shows again
    /// has its conversations' logs, and those of the private spaces it
    /// changes, told, as an admin's takedown does; a subject it comes to
    /// hide has its images forgotten by the CDN.
    pub fn hear_label(
        &self,
        label: &atproto::label::Label,
        values: &[String],
    ) -> rusqlite::Result<Heard> {
        if !self.takes(label, values) {
            return Ok(Heard::Left);
        }
        let subject = label.uri.as_str();
        let account = atproto::syntax::is_did(subject);
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let was = hidden(&tx, subject)?;
        let before = match account {
            true => Some((
                chat::before_account(&tx, subject)?,
                log::Spaces::of_account(&tx, subject)?,
            )),
            false => None,
        };
        let neg = label.neg.unwrap_or(false);
        let l = label;
        let values = params![subject, l.val, l.src, l.cid, neg, l.cts, l.exp];
        let kept = tx.prepare_cached(KEEP_SQL)?.execute(values)?;
        if kept == 0 {
            return Ok(Heard::Stale);
        }
        let now = hidden(&tx, subject)?;
        if let Some((before, spaces)) = before.filter(|_| now != was) {
            before.log(&tx, log::Kind::Hidden, true)?;
            spaces.log(&tx)?;
        }
        tx.commit()?;
        drop(db);
        if now && !was {
            self.uncache(subject)?;
        }
        Ok(Heard::Kept { hidden: now })
    }

    /// What the honoured labeler says that stands on the account `did` and
    /// on each of its records, for an admin to see beside grain's own
    /// labels, each with its source.
    pub fn network_labels_on(&self, did: &str) -> rusqlite::Result<Vec<Label>> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT h.src, h.uri, h.val, h.cts, h.exp FROM network_label h
             WHERE {} AND {} ORDER BY h.cts
             -- sorts: network_label, an account's own few, by the range of its URIs",
            of_account("h.uri", "?1"),
            schema::honoured_stands("h")
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let labels = stmt.query_map([did], network_label)?;
        labels.collect()
    }
}

/// A standing row of `network_label`, as `network_labels_on` selects it.
fn network_label(r: &rusqlite::Row) -> rusqlite::Result<Label> {
    Ok(Label {
        src: r.get(0)?,
        uri: r.get(1)?,
        val: r.get(2)?,
        neg: false,
        cts: r.get(3)?,
        exp: r.get(4)?,
    })
}
