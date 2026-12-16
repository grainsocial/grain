//! The clips of video stories as the index keeps them (`story_video`, V39
//! of [`super::schema`]): which story's clip Bunny Stream holds as which
//! video, and what Bunny last said of it; the videos there still to
//! delete (`video_delete`); and what the clips' keeper ([`crate::video`])
//! is told. A live path's put of a story, public or in a private
//! account's space or a close friends', tells it to give the story's clip
//! to Bunny; a story or
//! account that leaves the index, or that an admin takes down, has its
//! videos there deleted. Backfill gives Bunny nothing, as what it puts is
//! not new.
//!
//! Neither waits on the keeper. A clip to give, or a video Bunny finished,
//! is told on a channel: what it is behind by [`crate::video::QUEUED`]
//! changes is dropped, and logged, for a put, and refused for Bunny's
//! webhook, which Bunny calls again ([`Index::video_finished`]). A video
//! to delete is kept in `video_delete` in the transaction that forgets its
//! story, and the keeper woken ([`Index::video_deletes_told`]): it is
//! deleted there, and tried again later as long as that fails, until
//! Bunny says it is gone.

use super::records::Story;
use super::{Index, record_uri};
use crate::private::{KEY, Kind};
use atproto::space::SpaceRecordUri;
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::mpsc::{Sender, error::TrySendError};

/// Keeps the video `guid` to delete at Bunny, due at once.
const PEND_SQL: &str = "INSERT OR IGNORE INTO video_delete (guid, due) VALUES (?1, 0)";

/// What the clips' keeper is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The story at this URI is new or changed: its clip, if it has one
    /// Bunny should play, is given to Bunny, and one it no longer has is
    /// deleted there.
    Upload(String),
    /// Bunny said it finished the video `guid`: what it has of it is read.
    Finished(String),
}

/// A clip given to Bunny, as the index holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// The clip's CID.
    pub file: String,
    /// The video Bunny keeps it as.
    pub guid: String,
}

/// A story, wherever it is: its author, the kind and account of the space
/// that holds it, a private account's or a close friends' (none for a
/// public one), and its record.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub did: String,
    pub account: Option<(Kind, String)>,
    pub story: Story,
}

/// The story collection.
const STORY: &str = "social.grain.story";

/// The prefix of the `at:space/` URIs of what `did` writes in `account`'s
/// space of `kind`, or of all of it with none.
pub(super) fn space_prefix(kind: Kind, account: &str, did: Option<&str>) -> String {
    let nsid = kind.nsid();
    match did {
        Some(did) => format!("at:space/{account}/{nsid}/{KEY}/{did}/"),
        None => format!("at:space/{account}/{nsid}/{KEY}/"),
    }
}

/// Takes the clips of the stories `sql` deletes, which returns their
/// GUIDs, out of the index, keeping each to delete at Bunny: how many.
fn forget(db: &Connection, sql: &str, params: impl rusqlite::Params) -> rusqlite::Result<usize> {
    let mut stmt = db.prepare_cached(sql)?;
    let mut pend = db.prepare_cached(PEND_SQL)?;
    let mut rows = stmt.query(params)?;
    let mut forgotten = 0;
    while let Some(row) = rows.next()? {
        pend.execute([row.get::<_, String>(0)?])?;
        forgotten += 1;
    }
    Ok(forgotten)
}

/// Takes the clip of the story at `uri` out of the index, its video at
/// Bunny, if Bunny holds it, kept to delete there.
pub(super) fn forget_story(db: &Connection, uri: &str) -> rusqlite::Result<usize> {
    forget(
        db,
        "DELETE FROM story_video WHERE uri = ?1 RETURNING guid",
        [uri],
    )
}

/// Takes the clips of every story of `did`'s out of the index, public or
/// in its space, their videos at Bunny kept to delete there.
pub(super) fn forget_account(db: &Connection, did: &str) -> rusqlite::Result<usize> {
    forget(
        db,
        "DELETE FROM story_video WHERE did = ?1 RETURNING guid",
        [did],
    )
}

/// Takes the clips of the stories whose URIs start with `prefix`, which
/// ends in `/`, out of the index, their videos at Bunny kept to delete
/// there.
pub(super) fn forget_under(db: &Connection, prefix: &str) -> rusqlite::Result<usize> {
    let end = format!("{}0", &prefix[..prefix.len() - 1]);
    let sql = "DELETE FROM story_video WHERE uri >= ?1 AND uri < ?2 RETURNING guid";
    forget(db, sql, [prefix, &end])
}

/// Takes the clips of `subject`, an account's DID or a record's URI, that
/// an admin took down out of the index, in a transaction of its own: an
/// account's every one, or a story's own.
pub(super) fn forget_subject(db: &Connection, subject: &str) -> rusqlite::Result<usize> {
    let tx = db.unchecked_transaction()?;
    let forgotten = match record_uri(subject) {
        None => forget_account(&tx, subject)?,
        Some((_, STORY, _)) => forget_story(&tx, subject)?,
        Some(_) => 0,
    };
    tx.commit()?;
    Ok(forgotten)
}

/// Takes the clips of `subject` in `account`'s space of `kind` that an
/// admin took down out of the index: a story by its `at:space/` URI, an
/// account's there by its DID, or the space's every one by its URI.
pub(super) fn forget_private(
    db: &Connection,
    kind: Kind,
    account: &str,
    subject: &str,
) -> rusqlite::Result<usize> {
    if atproto::syntax::is_did(subject) {
        return forget_under(db, &space_prefix(kind, account, Some(subject)));
    }
    let mut forgotten = forget_story(db, subject)?;
    let whole = space_prefix(kind, account, None);
    if subject.trim_end_matches('/') == whole.trim_end_matches('/') {
        forgotten += forget_under(db, &whole)?;
    }
    Ok(forgotten)
}

impl Index {
    /// Has what the clips' keeper is told ([`Change`]) sent to `to`, from
    /// then on; whether none was named before.
    pub fn video_to(&self, to: Sender<Change>) -> bool {
        self.video.set(to).is_ok()
    }

    /// Tells the clips' keeper of `change`, if there is one: whether it
    /// was handed on, or there is none to hand it to.
    pub(super) fn to_video(&self, change: Change) -> bool {
        let Some(to) = self.video.get() else {
            return true;
        };
        match to.try_send(change) {
            Ok(()) => true,
            Err(TrySendError::Full(change)) => {
                tracing::warn!(?change, "video: behind, dropped");
                false
            }
            Err(TrySendError::Closed(change)) => {
                tracing::warn!(?change, "video: stopped, dropped");
                false
            }
        }
    }

    /// Tells the clips' keeper that Bunny finished the video `guid`:
    /// whether it was handed on, or there is no keeper to hand it to.
    pub fn video_finished(&self, guid: &str) -> bool {
        self.to_video(Change::Finished(guid.to_string()))
    }

    /// Wakes the clips' keeper for the videos `forgotten`, kept to delete
    /// at Bunny, if there are any; and the sweeper of the copies of clips,
    /// as what let them go may be a story.
    pub(super) fn to_delete(&self, forgotten: usize) {
        if forgotten > 0 {
            self.video_deleting.notify_one();
        }
        self.clips.notify_one();
    }

    /// Waits until a story may have left the index or been taken down, or
    /// Bunny Stream may play a clip, or did since this was last waited
    /// on: for the copies of clips to be looked over
    /// ([`crate::clip::copies`]).
    pub async fn clips_told(&self) {
        self.clips.notified().await;
    }

    /// Waits until a video is kept to delete at Bunny, or was since this
    /// was last waited on.
    pub async fn video_deletes_told(&self) {
        self.video_deleting.notified().await;
    }

    /// The videos kept to delete at Bunny that are due by `now`, in
    /// microseconds, the longest due first, at most `limit`: each GUID,
    /// and how many times deleting it failed.
    pub fn video_deletes_due(
        &self,
        now: u64,
        limit: usize,
    ) -> rusqlite::Result<Vec<(String, u32)>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT guid, tries FROM video_delete WHERE due <= ?1 ORDER BY due LIMIT ?2";
        let mut stmt = db.prepare_cached(sql)?;
        let (now, limit) = (now as i64, limit as i64);
        let due = stmt.query_map(params![now, limit], |r| Ok((r.get(0)?, r.get(1)?)))?;
        due.collect()
    }

    /// When the next video kept to delete at Bunny is due, in
    /// microseconds; none while none is kept.
    pub fn video_delete_next(&self) -> rusqlite::Result<Option<u64>> {
        let db = self.db.lock().unwrap();
        let next: Option<i64> =
            db.query_row("SELECT min(due) FROM video_delete", [], |r| r.get(0))?;
        Ok(next.map(|due| due.max(0) as u64))
    }

    /// Forgets the video `guid` kept to delete, which Bunny deleted.
    pub fn video_deleted(&self, guid: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute("DELETE FROM video_delete WHERE guid = ?1", [guid])?;
        Ok(())
    }

    /// Keeps that deleting the video `guid` failed once more, to be tried
    /// again at `due`, in microseconds.
    pub fn video_delete_failed(&self, guid: &str, due: u64) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE video_delete SET tries = tries + 1, due = ?2 WHERE guid = ?1",
            params![guid, due as i64],
        )?;
        Ok(())
    }

    /// The story at `uri`, public (`at://`) or in a private account's
    /// space or a close friends' (`at:space/`), as the index holds it,
    /// shown or not.
    pub fn found_story(&self, uri: &str) -> rusqlite::Result<Option<Found>> {
        if let Some((did, STORY, _)) = record_uri(uri) {
            let held = self.get::<Story>(uri)?;
            return Ok(held.map(|row| Found {
                did: did.to_string(),
                account: None,
                story: row.record,
            }));
        }
        let Ok(at) = SpaceRecordUri::parse(uri) else {
            return Ok(None);
        };
        let Some(kind) = Kind::of(&at.space).filter(|_| at.collection == STORY) else {
            return Ok(None);
        };
        let account = at.space.authority;
        let held = self.private_held(kind, &account, &at.author, STORY, &at.rkey)?;
        let story = held.and_then(|r| serde_json::from_str::<Story>(&r.value).ok());
        Ok(story.map(|story| Found {
            did: at.author,
            account: Some((kind, account)),
            story,
        }))
    }

    /// The clip of the story at `uri` Bunny holds, if it does.
    pub fn held_video(&self, uri: &str) -> rusqlite::Result<Option<Held>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT file, guid FROM story_video WHERE uri = ?1";
        db.query_row(sql, [uri], |r| {
            Ok(Held {
                file: r.get(0)?,
                guid: r.get(1)?,
            })
        })
        .optional()
    }

    /// The video Bunny plays the clip `file` of the story at `uri` as, by
    /// its GUID, if it does.
    pub fn playing_video(&self, uri: &str, file: &str) -> rusqlite::Result<Option<String>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT guid FROM story_video WHERE uri = ?1 AND file = ?2 AND playable = 1";
        db.query_row(sql, [uri, file], |r| r.get(0)).optional()
    }

    /// Keeps that Bunny holds the clip `file` of `did`'s story at `uri` as
    /// the video `guid`, in place of any it held of it, not yet playing.
    pub fn hold_video(&self, uri: &str, did: &str, file: &str, guid: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO story_video (uri, did, file, guid, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![uri, did, file, guid, grain::keys::now_iso()],
        )?;
        Ok(())
    }

    /// Takes the video `guid` out of the index, if it is still the story
    /// at `uri`'s, and keeps it to delete at Bunny, whichever story it was.
    pub fn drop_video(&self, uri: &str, guid: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = "DELETE FROM story_video WHERE uri = ?1 AND guid = ?2";
        tx.execute(sql, [uri, guid])?;
        tx.execute(PEND_SQL, [guid])?;
        tx.commit()?;
        drop(db);
        self.to_delete(1);
        Ok(())
    }

    /// Keeps what Bunny said of the video `guid`: its `status` as of `at`,
    /// unless it said something since; and that it plays, from the first
    /// status 3 (finished) or 4 (a resolution finished) on, in whatever
    /// order they came. Said again, nothing changes. Whether the index
    /// holds the video.
    pub fn video_said(&self, guid: &str, status: i64, at: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let held = tx
            .prepare_cached("SELECT 1 FROM story_video WHERE guid = ?1")?
            .exists([guid])?;
        tx.execute(
            "UPDATE story_video SET status = ?2, status_at = ?3
             WHERE guid = ?1 AND (status_at IS NULL OR status_at < ?3)",
            params![guid, status, at],
        )?;
        if matches!(status, 3 | 4) {
            let sql = "UPDATE story_video SET playable = 1 WHERE guid = ?1";
            tx.execute(sql, [guid])?;
        }
        tx.commit()?;
        if matches!(status, 3 | 4) {
            self.clips.notify_one();
        }
        Ok(held)
    }

    /// Keeps what Bunny has of the video `guid` once finished: the MP4 a
    /// player with no HLS plays (`play_720p.mp4`), and its length in
    /// milliseconds.
    pub fn video_rendered(
        &self,
        guid: &str,
        mp4: Option<&str>,
        length: Option<i64>,
    ) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE story_video SET mp4 = ?2, length = ?3 WHERE guid = ?1",
            params![guid, mp4, length],
        )?;
        Ok(())
    }
}
