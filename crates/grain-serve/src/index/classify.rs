//! What the classifiers ([`crate::classify`]) read and keep in the index.
//!
//! The paths that put what accounts write as they write it (the stream
//! and `refreshRecords`, and private accounts' spaces' reads for their
//! stories) say which records were new to the index ([`Index::arrived`]),
//! for the classifiers to score. Backfill does not: what it puts is not
//! new.
//!
//! `classification` keeps each subject's last scores, by classifier, and
//! the fingerprint of what was asked, so that what has not changed is not
//! asked again. It is made from the records, by asking again.
//!
//! `story_hold` is each story new to the index, public or in a private
//! account's space, held from everyone but its author until it is
//! scored, and no longer than `until` ([`Index::hold_stories`]); one
//! still there once that lapsed is scored again later, for as long as
//! it stands ([`Index::unscored_stories`]).
//!
//! What the classifiers label is labeled by grain's labeler, as a
//! moderator's labels are, `label.reason` saying why
//! ([`Index::auto_label`]); a story in a private account's space, which
//! grain's labeler never labels, as a label anyone may query would say it
//! exists, in `private_content_label`, Grain's own, which only those who
//! see the story are shown and its content filters read.

use super::Index;
use super::moderation::notice;
use super::stories::{STORY, space_story};
use crate::classify::clef::Signal;
use crate::index::schema::shown;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc::{Sender, error::TrySendError};

/// A subject's scores, as `classification` keeps them.
#[derive(Debug, Clone, PartialEq)]
pub struct Classification {
    /// An account's bare DID, or a record's AT-URI.
    pub subject: String,
    pub subject_did: String,
    pub classifier: String,
    pub signals: Vec<(String, Signal)>,
    pub state: Value,
    pub fingerprint: String,
    pub model: String,
    pub scanned_at: String,
}

/// Holds the story `uri`, of `did`, new to the index, for `holding` from
/// now, where the classifiers hold stories.
pub(super) fn hold(
    db: &Connection,
    holding: Option<&Duration>,
    uri: &str,
    did: &str,
) -> rusqlite::Result<()> {
    let Some(holding) = holding else {
        return Ok(());
    };
    let until = grain::keys::now_micros() + holding.as_micros() as u64;
    let sql = "INSERT OR REPLACE INTO story_hold (uri, did, until) VALUES (?1, ?2, ?3)";
    db.prepare_cached(sql)?
        .execute(params![uri, did, grain::keys::iso(until)])?;
    Ok(())
}

/// Lets go of the hold on the story `uri`, if it has one.
pub(super) fn unhold(db: &Connection, uri: &str) -> rusqlite::Result<()> {
    db.prepare_cached("DELETE FROM story_hold WHERE uri = ?1")?
        .execute([uri])?;
    Ok(())
}

/// Lets go of what the classifiers kept of the story `uri` in a private
/// account's space, gone from it: its hold and its labels, which say
/// nothing once it is gone.
pub(super) fn forget_private_story(db: &Connection, uri: &str) -> rusqlite::Result<()> {
    unhold(db, uri)?;
    db.prepare_cached("DELETE FROM private_content_label WHERE uri = ?1")?
        .execute([uri])?;
    Ok(())
}

/// Gives `?1`'s `?3` on `?2` at `?4`, for the reason `?5`, unless any
/// label of `?3` was ever given it, or negated.
const AUTO_LABEL_SQL: &str = "INSERT INTO label (src, uri, val, neg, cts, reason)
     SELECT ?1, ?2, ?3, 0, ?4, ?5 WHERE NOT EXISTS (SELECT 1 FROM label
       WHERE uri = ?2 AND val = ?3)";

/// [`AUTO_LABEL_SQL`], of a story in the private account `?1`'s space.
const PRIVATE_LABEL_SQL: &str =
    "INSERT INTO private_content_label (account, uri, val, neg, cts, reason)
     SELECT ?1, ?2, ?3, 0, ?4, ?5 WHERE NOT EXISTS (SELECT 1 FROM private_content_label
       WHERE uri = ?2 AND val = ?3)";

/// The one writer of what grain labels of its own, the classifiers and
/// [`super::automatic`]'s rules alike: gives out `src`'s `val` on `uri`
/// (an account's bare DID or a record's AT-URI) at `now`, `reason` saying
/// why, unless any label of `val` was ever given it, or negated, so a
/// moderator who took one off is not overruled and nothing is given
/// twice. A story in a private account's space is labeled in
/// `private_content_label`, Grain's own. Its owner is told, as of a
/// moderator's label, the notifications to push put in `told`. Whether
/// it gave one.
pub(super) fn give_automatically(
    db: &Connection,
    src: &str,
    uri: &str,
    val: &str,
    reason: &str,
    now: &str,
    told: &mut Vec<String>,
) -> rusqlite::Result<bool> {
    let given = match space_story(uri) {
        Some((_, account, _)) => db
            .prepare_cached(PRIVATE_LABEL_SQL)?
            .execute(params![account, uri, val, now, reason])?,
        None => db
            .prepare_cached(AUTO_LABEL_SQL)?
            .execute(params![src, uri, val, now, reason])?,
    } > 0;
    if given {
        super::moderation::tell_owner(db, src, uri, notice::LABELED, Some(val), now, told)?;
    }
    Ok(given)
}

impl Index {
    /// Has the records [`Index::arrived`] names sent to `to` as well, from
    /// then on; whether none was named before.
    pub fn classify_to(&self, to: Sender<String>) -> bool {
        self.classifying.set(to).is_ok()
    }

    /// Tells the classifiers of the record at `uri`, which a live path put
    /// new in the index ([`Index::arrived`]). Where they are behind by
    /// [`crate::classify::QUEUED`] records, it is not scored.
    pub(super) fn to_classify(&self, uri: &str) {
        let Some(to) = self.classifying.get() else {
            return;
        };
        match to.try_send(uri.to_string()) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => tracing::warn!(%uri, "classify: behind, not scored"),
            Err(TrySendError::Closed(_)) => tracing::warn!(%uri, "classify: stopped, not scored"),
        }
    }

    /// Holds each story new to the index from everyone but its author for
    /// `holding` at most, from now on, while the classifiers score it
    /// ([`hold`]).
    pub fn hold_stories(&self, holding: Duration) {
        let _ = self.holding.set(holding);
    }

    /// Lets go of the hold on the story `uri`, scored or passed over.
    pub fn unhold(&self, uri: &str) -> rusqlite::Result<()> {
        unhold(&self.db.lock().unwrap(), uri)
    }

    /// Up to `limit` stories, each with its author, whose hold lapsed
    /// before they were scored, the longest lapsed first; and those held
    /// a day, past standing, let go of unscored.
    pub fn unscored_stories(&self, limit: usize) -> rusqlite::Result<Vec<(String, String)>> {
        let now = grain::keys::now_micros();
        let day = crate::read::views::STORY_MICROS;
        let db = self.db.lock().unwrap();
        db.prepare_cached("DELETE FROM story_hold WHERE until < ?1")?
            .execute([grain::keys::iso(now.saturating_sub(day))])?;
        let sql = "SELECT uri, did FROM story_hold WHERE until <= ?1 ORDER BY until LIMIT ?2";
        let mut stmt = db.prepare_cached(sql)?;
        let rows = stmt.query_map(params![grain::keys::iso(now), limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        rows.collect()
    }

    /// Gives out `src`'s `val` on `uri` at `now`, for `reason`, as grain
    /// gives what it decides of its own ([`give_automatically`]). Whether
    /// it gave one.
    pub fn auto_label(
        &self,
        src: &str,
        uri: &str,
        val: &str,
        reason: &str,
        now: &str,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let mut told = Vec::new();
        let given = give_automatically(&tx, src, uri, val, reason, now, &mut told)?;
        tx.commit()?;
        drop(db);
        told.iter().for_each(|uri| self.to_push(uri));
        Ok(given)
    }

    /// The fingerprint `classifier` last scored `subject` at, if it did.
    pub fn fingerprint(&self, classifier: &str, subject: &str) -> rusqlite::Result<Option<String>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT fingerprint FROM classification WHERE classifier = ?1 AND subject = ?2";
        db.query_row(sql, [classifier, subject], |r| r.get(0))
            .optional()
    }

    /// Keeps `c`, in place of what its classifier scored its subject
    /// before.
    pub fn classified(&self, c: &Classification) -> rusqlite::Result<()> {
        let signals: serde_json::Map<String, Value> = c
            .signals
            .iter()
            .map(|(k, s)| (k.clone(), s.json()))
            .collect();
        let (top, score) = crate::classify::classifiers::top(&c.signals);
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO classification (subject, classifier, subject_did, signals, state,
               top_signal, top_score, fingerprint, model, scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (subject, classifier) DO UPDATE SET subject_did = excluded.subject_did,
               signals = excluded.signals, state = excluded.state,
               top_signal = excluded.top_signal, top_score = excluded.top_score,
               fingerprint = excluded.fingerprint, model = excluded.model,
               scanned_at = excluded.scanned_at",
            params![
                c.subject,
                c.classifier,
                c.subject_did,
                Value::Object(signals).to_string(),
                c.state.to_string(),
                top,
                score,
                c.fingerprint,
                c.model,
                c.scanned_at
            ],
        )?;
        Ok(())
    }

    /// Puts the gallery at `gallery` in the feeds of `genres` by its
    /// scores, and out of those it was in by its scores before
    /// (`gallery_genre`'s `scored`), unless its hashtags keep it there
    /// (`tagged`). A gallery the index no longer holds is in none.
    pub fn scored_genres(&self, gallery: &str, genres: &[&str]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE gallery_genre SET scored = 0 WHERE gallery = ?1",
            [gallery],
        )?;
        for genre in genres {
            tx.execute(
                "INSERT INTO gallery_genre (gallery, genre, sort_at, tagged, scored)
                   SELECT uri, ?2, sort_at, 0, 1 FROM gallery WHERE uri = ?1
                 ON CONFLICT (gallery, genre) DO UPDATE SET scored = 1",
                params![gallery, genre],
            )?;
        }
        tx.execute(
            "DELETE FROM gallery_genre WHERE gallery = ?1 AND tagged = 0 AND scored = 0",
            [gallery],
        )?;
        tx.commit()
    }

    /// The newest `n` galleries `classifier` has not scored, each by its
    /// URI and its author's DID.
    pub fn unscored_galleries(
        &self,
        classifier: &str,
        n: usize,
    ) -> rusqlite::Result<Vec<(String, String)>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT g.uri, g.did FROM gallery g
             -- scans: gallery, newest first, once as grain-serve starts, as far as --classify-galleries says
             WHERE NOT EXISTS (
               SELECT 1 FROM classification c WHERE c.subject = g.uri AND c.classifier = ?1)
             ORDER BY g.sort_at DESC LIMIT ?2";
        let mut stmt = db.prepare(sql)?;
        let rows = stmt.query_map(params![classifier, n as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        rows.collect()
    }

    /// The scores `classifier` gave `subject`, if it scored it.
    pub fn classification(
        &self,
        classifier: &str,
        subject: &str,
    ) -> rusqlite::Result<Option<(Value, Option<String>, f64)>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT signals, top_signal, top_score FROM classification
                   WHERE classifier = ?1 AND subject = ?2";
        db.query_row(sql, [classifier, subject], |r| {
            let signals: String = r.get(0)?;
            let signals = serde_json::from_str(&signals).unwrap_or_default();
            Ok((signals, r.get(1)?, r.get(2)?))
        })
        .optional()
    }

    /// Gives out `src`'s `val` on `uri` at `now`, for `reason`, unless any
    /// label of `val` was ever given it, or negated: a moderator who took
    /// one off is not overruled. Its owner is not told. Whether it gave
    /// one.
    pub fn label_once(
        &self,
        src: &str,
        uri: &str,
        val: &str,
        reason: &str,
        now: &str,
    ) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let given = db.execute(AUTO_LABEL_SQL, params![src, uri, val, now, reason])?;
        Ok(given > 0)
    }

    /// Whether what the account `did` writes may be shown to a model: it
    /// is shown here, and nothing of it is about the safety of children
    /// ([`Index::child_safety`]: a report by its label or its reason type,
    /// in any state, or a `csae` label, negated since or not, or its
    /// author's own). What a report or label of that is about is for a
    /// person to judge, and is never handed to a model. The scans against
    /// known CSAM ([`crate::csam`]) still hash its images: a hash checked
    /// against a list of known images is no model's judgment, and an
    /// account already reported is where finding more matters most.
    pub fn may_classify(&self, did: &str) -> rusqlite::Result<bool> {
        let shown: bool = {
            let db = self.db.lock().unwrap();
            let sql = format!("SELECT {}", shown("?1"));
            db.query_row(&sql, [did], |r| r.get(0))?
        };
        Ok(shown && !self.child_safety(did)?)
    }

    /// The handle of `did`, if the index tracks it, as it keeps it.
    pub fn handle(&self, did: &str) -> rusqlite::Result<Option<Option<String>>> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT handle FROM repo WHERE did = ?1", [did], |r| {
            r.get(0)
        })
        .optional()
    }

    /// Whether the index holds the record at `uri`, of `table`.
    pub fn holds(&self, table: &str, uri: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = format!("SELECT 1 FROM {table} WHERE uri = ?1");
        db.prepare(&sql)?.exists([uri])
    }

    /// Whether the index holds the story `uri` names in a private
    /// account's space or a close friends'.
    pub fn holds_private_story(&self, uri: &str) -> rusqlite::Result<bool> {
        let Some((kind, account, rkey)) = space_story(uri) else {
            return Ok(false);
        };
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT 1 FROM {}_record WHERE account = ?1 AND did = ?1
               AND collection = '{STORY}' AND rkey = ?2",
            kind.name()
        );
        db.prepare_cached(&sql)?.exists([account, rkey])
    }
}
