//! What the scans against lists of known child sexual abuse material
//! ([`crate::csam`]) read and keep in the index.
//!
//! The paths that put what accounts write as they write it (the stream,
//! `refreshRecords`, and the reads of private accounts' spaces) say which
//! records carry an image new or changed ([`Index::to_scan`]), as they
//! tell the CDN's keeper what to warm. Backfill does not: what it puts is
//! not new. What the index holds, in public and in private accounts'
//! spaces, is read by the sweep ([`Index::sweep_page`]), a page at a
//! time, and read again from the start a while after each pass ends, so
//! that what backfill puts is checked too; how far it has come, and when
//! its last pass ended, are kept in `csam_sweep`, so that it goes on where
//! it was after a restart. Stories' clips are swept in a pass of their own
//! ([`Index::clip_sweep_page`]), the newest first, public and private
//! together, read before any page of images until it is through, whatever
//! the images' pass is at; and a read of a story whose clip is not cleared
//! asks for it to be checked at once ([`Asks`]).
//!
//! `csam_scan` keeps each image blob's PDQ hash, by its CID and part,
//! when the service last answered for it and which service it matched,
//! if one did (`matched_by`), and when it is next sent; `csam_subject`,
//! the records that carry each blob. A match is kept here as the
//! service's name alone: what it said of the image, how it matched and
//! what it is, is kept only in the child-safety report it files
//! ([`Index::hold`]), which holds the record out of view while it is open
//! ([`super::schema::unheld`]).

use super::Index;
use super::edge::{IMAGES, image_column, record_images};
use super::private::Sql;
use super::records::Json;
use crate::private::Kind;
use atproto::blob::BlobRef;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{Sender, error::TrySendError};

/// When a hash new to the index is due: before any due to be sent again,
/// so that what was just posted goes first.
pub const FIRST: &str = "1970-01-01T00:00:00.000Z";

/// When a hash the sweep made is due: after new ones ([`FIRST`]), before
/// any due to be sent again.
pub const SWEPT: &str = "1970-01-02T00:00:00.000Z";

/// The records of private accounts' spaces, and of close friends', which
/// the sweep reads after the tables of [`IMAGES`]: each kind by the name
/// its pass is kept under.
const SPACES: [(&str, Kind); 2] = [
    ("private_record", Kind::Private),
    ("friends_record", Kind::CloseFriends),
];

/// A page of the sweep: the records it read that may carry an image, by
/// their URIs, how many it read, and where each source it read stands
/// after them, kept by [`Index::swept`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    pub uris: Vec<String>,
    pub read: usize,
    /// Each source read: its name, the key of the last record read, and
    /// whether it has no more.
    pub sources: Vec<(&'static str, String, bool)>,
    /// Whether a source is left to read after this page.
    pub more: bool,
    /// Whether it starts a pass anew, every source read from its first
    /// record again.
    pub anew: bool,
}

/// A blob to hash: the account whose repo holds it, its CID, its type,
/// and whether it is a story's clip, which its frames' hashes stand for,
/// rather than an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub did: String,
    pub cid: String,
    pub mime: String,
    pub clip: bool,
}

/// The blobs each collection's records carry that are checked, each by
/// its path in the record, the first named as its column: the image
/// [`IMAGES`] names, and a story's overlay and clip besides.
const CHECKED: &[(&str, &[&str])] = &[
    ("social.grain.photo", &["photo"]),
    ("social.grain.story", &["media", "video.overlay", CLIP_PATH]),
    ("social.grain.actor.profile", &["avatar"]),
];

/// Where a story's clip is in its record.
const CLIP_PATH: &str = "video.file";

/// The pass of the sweep over stories' clips, by its name in
/// `csam_sweep`: apart from the images' pass ([`sweep_sources`]), with a
/// key of its own, so that it reads clips first however far that pass is
/// ([`Index::clip_sweep_page`]).
pub const CLIPS: &str = "clips";

/// A key above any a story's `created_at` is: where the clips' pass starts.
const TOP: &str = "\u{10FFFF}";

/// The public stories with a clip made before `?1`, or at `?1` with a URI
/// before `?2`, the newest first, `?3` at most: each its URI and when it
/// was made.
const CLIPS_SQL: &str = "SELECT uri, created_at FROM story
  WHERE video IS NOT NULL AND created_at <= ?1 AND (created_at < ?1 OR uri < ?2)
  ORDER BY created_at DESC, uri DESC LIMIT ?3";

/// [`CLIPS_SQL`] of the stories accounts posted in their spaces of `kind`,
/// private accounts' or close friends', by their `at:space/` URIs.
fn private_clips_sql(kind: Kind) -> String {
    let uri = kind.record_uri("r");
    let story = super::stories::STORY;
    format!(
        "SELECT {uri}, r.created_at FROM {}_record r
         WHERE r.collection = '{story}' AND r.did = r.account
           AND json_extract(r.value, '$.video.file') IS NOT NULL
           AND r.created_at <= ?1 AND (r.created_at < ?1 OR {uri} < ?2)
         ORDER BY r.created_at DESC, {uri} DESC LIMIT ?3",
        kind.name()
    )
}

/// A page of the clips' pass of the sweep: the stories it read, public and
/// private, the newest first; the key of the last, when it was made and
/// its URI, a space between, to go on after; and whether the pass is
/// through.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ClipSweep {
    pub uris: Vec<String>,
    pub after: String,
    pub done: bool,
}

/// How long after a read asked for a clip to be checked it is not asked
/// for again: a check takes seconds.
const ASK_AGAIN: Duration = Duration::from_secs(5 * 60);

/// How many clips are remembered as asked for, at most: past it, no more
/// is asked for until some are forgotten.
const ASKED_MOST: usize = 4096;

/// The clips the reads of stories ask to be checked at once, ahead of
/// what arrives and the sweep ([`crate::csam::Scanner`]): where they are
/// sent, and when each was last asked for, by its CID, so that each is
/// asked for once in [`ASK_AGAIN`] however often its story is read.
#[derive(Default)]
pub struct Asks {
    to: OnceLock<Sender<String>>,
    asked: Mutex<HashMap<String, Instant>>,
}

impl Asks {
    /// Whether clips are checked here, the scans started
    /// ([`Index::ask_to`]): where none are, none ever clears.
    pub fn checking(&self) -> bool {
        self.to.get().is_some()
    }

    /// Asks for the clip `cid` of the story at `uri`, public or by its
    /// `at:space/` URI, to be checked at once, unless it was asked for
    /// lately; never waiting. Where the checks are behind by
    /// [`crate::csam::ASKED`], or none run, it is not, and a later read
    /// asks again.
    pub fn ask(&self, cid: &str, uri: &str) {
        let Some(to) = self.to.get() else {
            return;
        };
        let now = Instant::now();
        let mut asked = self.asked.lock().unwrap();
        let lately = |at: &Instant| now.duration_since(*at) < ASK_AGAIN;
        if asked.get(cid).is_some_and(lately) {
            return;
        }
        if asked.len() >= ASKED_MOST {
            asked.retain(|_, at| lately(at));
            if asked.len() >= ASKED_MOST {
                return;
            }
        }
        match to.try_send(uri.to_string()) {
            Ok(()) => {
                asked.insert(cid.to_string(), now);
            }
            Err(TrySendError::Full(_)) => {
                tracing::debug!(%uri, "csam: behind, a clip not asked for")
            }
            Err(TrySendError::Closed(_)) => {}
        }
    }
}

/// A hash due to be sent: its blob's CID, its part, and the hash as the
/// services take it, in base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub cid: String,
    pub part: i64,
    pub pdq: String,
}

/// The value of `did`'s record `collection` `rkey` in `account`'s space of
/// the kind, and its CID.
static PRIVATE_SQL: Sql = Sql::new(
    "SELECT cid, value FROM {t}_record
  WHERE account = ?1 AND did = ?2 AND collection = ?3 AND rkey = ?4",
);

/// A record in a private account's space, or a close friends', that `uri`
/// names: its CID and value as the index holds it, and its author.
fn private_record(db: &Connection, uri: &str) -> rusqlite::Result<Option<(String, Value, String)>> {
    let Some((kind, at)) = crate::private::moderation::named(uri) else {
        return Ok(None);
    };
    let at_ = params![at.space.authority, at.author, at.collection, at.rkey];
    let found: Option<(String, String)> = db
        .prepare_cached(PRIVATE_SQL.of(kind))?
        .query_row(at_, |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(found.map(|(cid, value)| {
        let value = serde_json::from_str(&value).unwrap_or_default();
        (cid, value, at.author.clone())
    }))
}

/// The blobs the record at `uri` carries that are checked ([`CHECKED`]),
/// as the index holds it: a photo's, a story's picture, overlay and clip,
/// or a profile's avatar, in public or in a private account's space or a
/// close friends'. An image where an image is, a video where its clip is;
/// none for a record
/// it does not hold, or of another collection.
pub(super) fn blobs_of(db: &Connection, uri: &str) -> rusqlite::Result<Vec<Blob>> {
    let (collection, did, value) = match crate::private::moderation::named(uri) {
        Some((_, at)) => {
            let collection = at.collection.clone();
            let Some((_, value, did)) = private_record(db, uri)? else {
                return Ok(Vec::new());
            };
            (collection, did, value)
        }
        None => {
            let Some((_, collection, _)) = super::record_uri(uri) else {
                return Ok(Vec::new());
            };
            let (Some((table, _)), Some(paths)) = (image_column(collection), checked(collection))
            else {
                return Ok(Vec::new());
            };
            let mut columns: Vec<&str> = paths.iter().map(|p| column_of(p)).collect();
            columns.dedup();
            let sql = format!(
                "SELECT did, {} FROM {table} WHERE uri = ?1",
                columns.join(", ")
            );
            let row = db.prepare_cached(&sql)?.query_row([uri], |r| {
                let mut value = serde_json::Map::new();
                for (i, column) in columns.iter().enumerate() {
                    if let Some(Json(v)) = r.get::<_, Option<Json>>(i + 1)? {
                        value.insert(column.to_string(), v);
                    }
                }
                Ok((r.get::<_, String>(0)?, Value::Object(value)))
            });
            let Some((did, value)) = row.optional()? else {
                return Ok(Vec::new());
            };
            (collection.to_string(), did, value)
        }
    };
    let mut blobs: Vec<Blob> = Vec::new();
    for path in checked(&collection).unwrap_or_default() {
        let at = path.split('.').try_fold(&value, |v, key| v.get(key));
        let Some(blob) = at.and_then(BlobRef::from_json) else {
            continue;
        };
        let clip = *path == CLIP_PATH;
        let kind = if clip { "video/" } else { "image/" };
        let cid = blob.cid.to_string();
        if blob.mime_type.starts_with(kind) && !blobs.iter().any(|b| b.cid == cid) {
            blobs.push(Blob {
                did: did.clone(),
                cid,
                mime: blob.mime_type,
                clip,
            });
        }
    }
    Ok(blobs)
}

/// The paths of the blobs checked of `collection`'s records ([`CHECKED`]).
fn checked(collection: &str) -> Option<&'static [&'static str]> {
    let found = CHECKED.iter().find(|(c, _)| *c == collection);
    found.map(|(_, paths)| *paths)
}

/// The column of a record's table that holds the field at `path`: its
/// first key.
fn column_of(path: &str) -> &str {
    path.split('.').next().unwrap_or(path)
}

/// What a source of the images' pass of the sweep reads: a table, by the
/// column of its blob, or the records of the spaces of a kind.
#[derive(Clone, Copy)]
enum Source {
    Table(&'static str, &'static str),
    Space(Kind),
}

/// What the images' pass of the sweep reads, in order, each by its name:
/// each table of [`IMAGES`], with the column of its blob, then the
/// records of private accounts' spaces and of close friends'
/// ([`SPACES`]). Stories' clips are a pass of their own ([`CLIPS`]).
fn sweep_sources() -> impl Iterator<Item = (&'static str, Source)> {
    let public = IMAGES
        .iter()
        .map(|(_, table, column)| (*table, Source::Table(table, column)));
    public.chain(SPACES.map(|(name, kind)| (name, Source::Space(kind))))
}

/// The records of the spaces of the kind after the key `?1` to `?4`, in
/// the order of their keys, `?5` at most: each its key.
static PRIVATE_SWEEP_SQL: Sql = Sql::new(
    "SELECT account, did, collection, rkey FROM {t}_record
  WHERE (account, did, collection, rkey) > (?1, ?2, ?3, ?4)
  ORDER BY account, did, collection, rkey LIMIT ?5",
);

/// Up to `n` records of a source of the sweep, after the one the URI
/// `after` names (from the first, for an empty one), in the order of their
/// keys: a table's, with the column of its blob, or the records of the
/// spaces of a kind. The URIs of those that may carry an image, how many
/// it read, and the URI of the last.
fn sweep_source(
    db: &Connection,
    source: Source,
    after: &str,
    n: usize,
) -> rusqlite::Result<(Vec<String>, usize, Option<String>)> {
    let (table, column) = match source {
        Source::Table(table, column) => (table, column),
        Source::Space(kind) => {
            let at = crate::private::moderation::named(after);
            let key = match &at {
                Some((_, a)) => [
                    a.space.authority.as_str(),
                    &a.author,
                    &a.collection,
                    &a.rkey,
                ],
                None => [""; 4],
            };
            let mut stmt = db.prepare_cached(PRIVATE_SWEEP_SQL.of(kind))?;
            let at_ = params![key[0], key[1], key[2], key[3], n as i64];
            let rows = stmt.query_map(at_, |r| {
                let (account, did): (String, String) = (r.get(0)?, r.get(1)?);
                let (collection, rkey): (String, String) = (r.get(2)?, r.get(3)?);
                let uri = super::private::uri_of(kind, &account, &did, &collection, &rkey);
                Ok((uri, image_column(&collection).is_some()))
            })?;
            let read: Vec<(String, bool)> = rows.collect::<rusqlite::Result<_>>()?;
            let (count, last) = (read.len(), read.last().map(|(uri, _)| uri.clone()));
            let uris = read
                .into_iter()
                .filter_map(|(uri, image)| image.then_some(uri));
            return Ok((uris.collect(), count, last));
        }
    };
    let sql = format!(
        "SELECT uri FROM {table} WHERE uri > ?1 AND {column} IS NOT NULL ORDER BY uri LIMIT ?2"
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map(params![after, n as i64], |r| r.get(0))?;
    let uris: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
    let (count, last) = (uris.len(), uris.last().cloned());
    Ok((uris, count, last))
}

impl Index {
    /// Has the records [`Index::to_scan`] names sent to `to`, from then
    /// on; whether none was named before.
    pub fn scan_to(&self, to: Sender<String>) -> bool {
        self.scanning.set(to).is_ok()
    }

    /// Has the stories whose clips the reads ask to be checked ([`Asks`])
    /// sent to `to`, from then on; whether none was named before.
    pub fn ask_to(&self, to: Sender<String>) -> bool {
        self.asks.to.set(to).is_ok()
    }

    /// What the reads of stories ask the checks of clips through.
    pub fn asks(&self) -> &Asks {
        &self.asks
    }

    /// Tells the scans of the record at `uri`, which a live path put new
    /// or changed, carrying an image. Where they are behind by
    /// [`crate::csam::QUEUED`] records, it is not scanned.
    pub(super) fn to_scan(&self, uri: &str) {
        let Some(to) = self.scanning.get() else {
            return;
        };
        match to.try_send(uri.to_string()) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => tracing::warn!(%uri, "csam: behind, not scanned"),
            Err(TrySendError::Closed(_)) => tracing::warn!(%uri, "csam: stopped, not scanned"),
        }
    }

    /// The blobs the record at `uri` carries that are checked, as the
    /// index holds it now ([`blobs_of`]): its images, and a story's clip,
    /// which its frames' hashes stand for ([`crate::clip::frames`]).
    pub fn scan_blobs(&self, uri: &str) -> rusqlite::Result<Vec<Blob>> {
        blobs_of(&self.db.lock().unwrap(), uri)
    }

    /// Notes that the record at `uri`, of `did`, carries the blob `cid`.
    /// Whether the blob's hashes are kept, none where they are not, and if
    /// they are, the service one of them matched, if one did.
    pub fn link_scan(
        &self,
        cid: &str,
        uri: &str,
        did: &str,
    ) -> rusqlite::Result<Option<Option<String>>> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR IGNORE INTO csam_subject (cid, uri, did) VALUES (?1, ?2, ?3)",
            [cid, uri, did],
        )?;
        let sql = "SELECT count(*), max(matched_by) FROM csam_scan WHERE cid = ?1";
        let (kept, by): (i64, Option<String>) =
            db.query_row(sql, [cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((kept > 0).then_some(by))
    }

    /// Keeps `hashes`, the PDQ hashes of the blob `cid` in base64, in
    /// order of its parts, made at `now`: each `due` then, [`FIRST`] for a
    /// new image and [`SWEPT`] for one the sweep found. A part kept already
    /// is left as it is.
    pub fn hashed(
        &self,
        cid: &str,
        hashes: &[String],
        now: &str,
        due: &str,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for (part, pdq) in hashes.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO csam_scan (cid, part, pdq, hashed_at, due_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![cid, part as i64, pdq, now, due],
            )?;
        }
        tx.commit()
    }

    /// The hashes due at `now`, `n` at most, the longest due first: those
    /// new to the index ([`FIRST`]), then the sweep's ([`SWEPT`]), before
    /// those sent again.
    pub fn due_scans(&self, now: &str, n: usize) -> rusqlite::Result<Vec<Due>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT cid, part, pdq FROM csam_scan WHERE due_at <= ?1
                   ORDER BY due_at LIMIT ?2";
        let mut stmt = db.prepare_cached(sql)?;
        let rows = stmt.query_map(params![now, n as i64], |r| {
            Ok(Due {
                cid: r.get(0)?,
                part: r.get(1)?,
                pdq: r.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// The hashes of the blob `cid` the service has not answered for yet,
    /// in order of their parts: a clip's, sent at once.
    pub fn unanswered(&self, cid: &str) -> rusqlite::Result<Vec<Due>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT cid, part, pdq FROM csam_scan WHERE cid = ?1 AND scanned_at IS NULL
                   ORDER BY part";
        let mut stmt = db.prepare_cached(sql)?;
        let rows = stmt.query_map([cid], |r| {
            Ok(Due {
                cid: r.get(0)?,
                part: r.get(1)?,
                pdq: r.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// Keeps what the service answered for `due` at `now`: the service's
    /// name where it matched (`matched_by`), none where not; to be sent
    /// again at `next`. Whether that made the first match of its blob: none
    /// of its parts had matched before.
    pub fn scanned(
        &self,
        due: &Due,
        matched_by: Option<&str>,
        now: &str,
        next: &str,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = "SELECT max(matched_by) IS NOT NULL FROM csam_scan WHERE cid = ?1";
        let before: bool = tx.query_row(sql, [&due.cid], |r| r.get(0))?;
        tx.execute(
            "UPDATE csam_scan SET scanned_at = ?3, matched_by = ?4, due_at = ?5
             WHERE cid = ?1 AND part = ?2",
            params![due.cid, due.part, now, matched_by, next],
        )?;
        tx.commit()?;
        Ok(matched_by.is_some() && !before)
    }

    /// Puts off sending `due` until `at`, keeping nothing else of it: for a
    /// hash the service left out of its answer, which would otherwise head
    /// every request after.
    pub fn postpone(&self, due: &Due, at: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE csam_scan SET due_at = ?3 WHERE cid = ?1 AND part = ?2",
            params![due.cid, due.part, at],
        )?;
        Ok(())
    }

    /// Whether a hash new to the index ([`FIRST`]) or the sweep's
    /// ([`SWEPT`]) waits to be sent: the sweep reads no more until none
    /// does, so that it never runs ahead of what is sent, nor of what
    /// arrives.
    pub fn sweep_waits(&self) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT EXISTS (SELECT 1 FROM csam_scan WHERE due_at <= ?1)";
        db.query_row(sql, [SWEPT], |r| r.get(0))
    }

    /// The sweep's next page, `n` records at most, from where it stood:
    /// the first of its sources not done (photos, stories, profiles, then
    /// private accounts' spaces and close friends'), then the next while
    /// there is room. Once
    /// every source is done, none until `since` is past the end of that
    /// pass; then the first page of a pass anew, from the first record of
    /// each source.
    pub fn sweep_page(&self, n: usize, since: &str) -> rusqlite::Result<Option<Sweep>> {
        let db = self.db.lock().unwrap();
        let mut stood = Vec::new();
        for (source, column) in sweep_sources() {
            let sql = "SELECT after, done_at FROM csam_sweep WHERE source = ?1";
            let row: Option<(String, Option<String>)> = db
                .query_row(sql, [source], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            stood.push((source, column, row.unwrap_or_default()));
        }
        let ended = stood.iter().map(|(_, _, (_, done_at))| done_at.as_deref());
        let ended: Option<Vec<&str>> = ended.collect();
        let anew = match ended.and_then(|at| at.into_iter().max()) {
            Some(ended) if ended > since => return Ok(None),
            Some(_) => true,
            None => false,
        };
        let mut page = Sweep {
            anew,
            ..Sweep::default()
        };
        for (source, column, (after, done_at)) in stood {
            let after = if anew { String::new() } else { after };
            if !anew && done_at.is_some() {
                continue;
            }
            let room = n - page.read;
            let (uris, read, last) = sweep_source(&db, column, &after, room)?;
            page.uris.extend(uris);
            page.read += read;
            let done = read < room;
            page.sources.push((source, last.unwrap_or(after), done));
            if !done {
                page.more = true;
                break;
            }
        }
        Ok(Some(page))
    }

    /// Keeps where the sweep stands after `page`, read at `now`, to go on
    /// from there, after a restart too: a source done, as done at `now`.
    pub fn swept(&self, page: &Sweep, now: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if page.anew {
            let sql = "DELETE FROM csam_sweep WHERE source <> ?1";
            tx.execute(sql, [CLIPS])?;
        }
        for (source, after, done) in &page.sources {
            tx.execute(
                "INSERT INTO csam_sweep (source, after, done_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (source) DO UPDATE SET after = excluded.after, done_at = excluded.done_at",
                params![source, after, done.then_some(now)],
            )?;
        }
        tx.commit()
    }

    /// The next page of the clips' pass of the sweep, `n` stories at most:
    /// those with a clip, public and in private accounts' spaces and close
    /// friends' (their
    /// own), the newest first, after where it stood, so that the stories
    /// of the day, which play, go first and those archived after. Once it
    /// is through, none until `since` is past when it was; then the first
    /// page of a pass anew. Apart from the images' pass ([`Index::sweep_page`]),
    /// so that a pass of it begun before clips were checked reads them too.
    pub fn clip_sweep_page(&self, n: usize, since: &str) -> rusqlite::Result<Option<ClipSweep>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT after, done_at FROM csam_sweep WHERE source = ?1";
        let row: Option<(String, Option<String>)> = db
            .query_row(sql, [CLIPS], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let after = match row {
            Some((_, Some(done))) if done.as_str() > since => return Ok(None),
            Some((after, None)) => after,
            _ => String::new(),
        };
        let (at, uri) = after.rsplit_once(' ').unwrap_or((TOP, ""));
        let mut read: Vec<(String, String)> = Vec::new();
        let spaced = Kind::ALL.map(private_clips_sql);
        for sql in std::iter::once(CLIPS_SQL).chain(spaced.iter().map(String::as_str)) {
            let mut stmt = db.prepare_cached(sql)?;
            let rows =
                stmt.query_map(params![at, uri, n as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
            read.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        read.sort_by(|(a, a_at), (b, b_at)| (b_at, b).cmp(&(a_at, a)));
        let done = read.len() < n;
        read.truncate(n);
        let after = match read.last() {
            Some((uri, at)) => format!("{at} {uri}"),
            None => after,
        };
        let uris = read.into_iter().map(|(uri, _)| uri).collect();
        Ok(Some(ClipSweep { uris, after, done }))
    }

    /// Keeps where the clips' pass of the sweep stands after `page`, read
    /// at `now`: through, as at `now`.
    pub fn clip_swept(&self, page: &ClipSweep, now: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO csam_sweep (source, after, done_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (source) DO UPDATE SET after = excluded.after, done_at = excluded.done_at",
            params![CLIPS, page.after, page.done.then_some(now)],
        )?;
        Ok(())
    }

    /// The records that carry the blob `cid` now, each its URI and author.
    /// Of those noted ([`Index::link_scan`]), one the index no longer
    /// holds, or that carries another blob now, is forgotten; and with the
    /// last of them, the blob's hashes, which no one needs checked again,
    /// and what the checks of a clip said of it.
    pub fn scan_subjects(&self, cid: &str) -> rusqlite::Result<Vec<(String, String)>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let noted: Vec<(String, String)> = {
            let sql = "SELECT uri, did FROM csam_subject WHERE cid = ?1 ORDER BY uri";
            let mut stmt = tx.prepare_cached(sql)?;
            let rows = stmt.query_map([cid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut carry = Vec::new();
        for (uri, did) in noted {
            match blobs_of(&tx, &uri)?.iter().any(|b| b.cid == cid) {
                true => carry.push((uri, did)),
                false => {
                    let sql = "DELETE FROM csam_subject WHERE cid = ?1 AND uri = ?2";
                    tx.execute(sql, [cid, &uri])?;
                }
            }
        }
        if carry.is_empty() {
            tx.execute("DELETE FROM csam_scan WHERE cid = ?1", [cid])?;
            tx.execute("DELETE FROM clip_check WHERE cid = ?1", [cid])?;
        }
        tx.commit()?;
        Ok(carry)
    }

    /// Notes that the check `name` is to pass the clip `cid` before it is
    /// served, waiting from now, unless it said something of it already.
    pub fn clip_waits(&self, cid: &str, name: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        let sql = "INSERT OR IGNORE INTO clip_check (cid, name, waited_at) VALUES (?1, ?2, ?3)";
        db.execute(sql, [cid, name, &grain::keys::now_iso()])?;
        Ok(())
    }

    /// Whether the check `name` refused the clip `cid`.
    pub fn clip_refusal(&self, cid: &str, name: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT EXISTS (SELECT 1 FROM clip_check
                     WHERE cid = ?1 AND name = ?2 AND refused_at IS NOT NULL)";
        db.query_row(sql, [cid, name], |r| r.get(0))
    }

    /// Keeps that the check `name` refused the clip `cid` at `now`: it is
    /// never served, nor checked again.
    pub fn clip_refused(&self, cid: &str, name: &str, now: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO clip_check (cid, name, refused_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (cid, name) DO UPDATE SET passed_at = NULL, refused_at = excluded.refused_at",
            [cid, name, now],
        )?;
        drop(db);
        self.clip_checked();
        Ok(())
    }

    /// Keeps that the check `name` passed the clip `cid` at `now`, unless
    /// it refused it. Once every check of [`crate::clip::CHECKS`] has, the
    /// clips' keeper is told of each story carrying it
    /// ([`crate::video`]). Whether this cleared it.
    pub fn clip_passed(&self, cid: &str, name: &str, now: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let passed = db.execute(
            "INSERT INTO clip_check (cid, name, passed_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (cid, name) DO UPDATE SET passed_at = excluded.passed_at
               WHERE passed_at IS NULL AND refused_at IS NULL",
            [cid, name, now],
        )? > 0;
        if passed {
            self.clip_checked();
        }
        if !passed || !cleared(&db, cid)? {
            return Ok(false);
        }
        let stories: Vec<String> = {
            let sql = "SELECT uri FROM csam_subject WHERE cid = ?1 ORDER BY uri";
            let mut stmt = db.prepare_cached(sql)?;
            let rows = stmt.query_map([cid], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        drop(db);
        for uri in stories {
            self.to_video(super::video::Change::Upload(uri));
        }
        Ok(true)
    }

    /// Keeps that the check `name` holds the clip `cid`, from `now`: it is
    /// not served, whatever it said before. Whether it held it anew, as
    /// `/metrics` counts holds ([`super::queues::Counts::clip_held`]).
    pub fn clip_held(&self, cid: &str, name: &str, now: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let held = db.execute(
            "INSERT INTO clip_check (cid, name, held_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (cid, name) DO UPDATE SET passed_at = NULL, held_at = excluded.held_at
               WHERE held_at IS NULL OR passed_at IS NOT NULL",
            [cid, name, now],
        )? > 0;
        drop(db);
        self.clip_checked();
        Ok(held)
    }

    /// Whether every check of [`crate::clip::CHECKS`] passed the clip
    /// `cid`, for it to be served.
    pub fn clip_cleared(&self, cid: &str) -> rusqlite::Result<bool> {
        cleared(&self.db.lock().unwrap(), cid)
    }

    /// Which of the clips `cids` wait on no check any longer
    /// ([`settled_clips`]).
    pub fn clips_settled(&self, cids: &[&str]) -> rusqlite::Result<HashSet<String>> {
        settled_clips(&self.db.lock().unwrap(), cids)
    }

    /// Whether the clips of stories are checked here: only once the scans
    /// are started ([`Index::scan_to`]), else none ever clears.
    pub fn checks_clips(&self) -> bool {
        self.scanning.get().is_some()
    }

    /// What tells of each check of a clip that passed, refused or held it
    /// from now on: wait on its `changed`, then ask [`Index::clips_settled`]
    /// again. Subscribed before asking, none is missed in between.
    pub fn clip_checks_told(&self) -> tokio::sync::watch::Receiver<u64> {
        self.clip_checks.subscribe()
    }

    /// Tells those waiting on [`Index::clip_checks_told`].
    fn clip_checked(&self) {
        self.clip_checks.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Passes or holds the clip `cid` as the service's answers for its
    /// frames' hashes say, once it has answered for each, at `now`: held
    /// where one matched. Only for a clip that waits on this check
    /// ([`Index::clip_waits`]). Whether that cleared it.
    pub fn clip_answered(&self, cid: &str, now: &str) -> rusqlite::Result<bool> {
        let check = crate::csam::CHECK;
        let settled = {
            let db = self.db.lock().unwrap();
            let sql = "SELECT EXISTS (SELECT 1 FROM clip_check WHERE cid = ?1 AND name = ?2)";
            if !db.query_row(sql, [cid, check], |r| r.get::<_, bool>(0))? {
                return Ok(false);
            }
            let sql = "SELECT count(*), count(scanned_at), max(matched_by) IS NOT NULL
                       FROM csam_scan WHERE cid = ?1";
            let (parts, answered, matched): (i64, i64, bool) =
                db.query_row(sql, [cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            (parts > 0 && parts == answered).then_some(matched)
        };
        match settled {
            Some(false) => self.clip_passed(cid, check, now),
            Some(true) => {
                if self.clip_held(cid, check, now)? {
                    self.counts.clip_held();
                }
                Ok(false)
            }
            None => Ok(false),
        }
    }

    /// Holds the record at `uri`, of `did`, out of view: files a
    /// child-safety report of it (`csae`) by `by` at `now`, giving
    /// `reason`, that holds it while it is open
    /// ([`super::schema::unheld`]), unless an open one holds it already.
    /// One of a private account's space is kept with the record as Grain
    /// holds it now, as a person's report of one is; one in public has its
    /// image purged from the CDN. Whether it filed one.
    pub fn hold(
        &self,
        uri: &str,
        did: &str,
        reason: &str,
        by: &str,
        now: &str,
    ) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let records = private_record(&db, uri)?.map(|(cid, value, author)| {
            let kept =
                json!({"uri": uri, "cid": cid, "author": author, "value": value, "reported": true});
            json!([kept]).to_string()
        });
        let filed = db.execute(
            "INSERT INTO report (subject_uri, subject_did, label, reason, reported_by, created_at,
               records, hold)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, 1 WHERE NOT EXISTS (SELECT 1 FROM report
               WHERE subject_uri = ?1 AND hold = 1 AND status = 'open')",
            params![uri, did, grain::labels::CSAE, reason, by, now, records],
        )? > 0;
        let images = record_images(&db, uri)?;
        drop(db);
        if filed {
            self.to_purge(images);
        }
        Ok(filed)
    }
}

/// Whether every check of [`crate::clip::CHECKS`] passed the clip `cid`.
fn cleared(db: &Connection, cid: &str) -> rusqlite::Result<bool> {
    let checks = crate::clip::CHECKS;
    let sql = "SELECT count(*) FROM clip_check WHERE cid = ?1 AND passed_at IS NOT NULL
                 AND name IN (SELECT value FROM json_each(?2))";
    let names = serde_json::to_string(checks).expect("names");
    let passed: i64 = db.query_row(sql, params![cid, names], |r| r.get(0))?;
    Ok(passed as usize == checks.len())
}

/// Which clips of `?1` wait on no check of `?2` (`?3` of them,
/// [`crate::clip::CHECKS`]) any longer: those every check passed, one
/// refused, or one of whose frames matched, held.
const SETTLED_SQL: &str = "SELECT cid FROM clip_check
  WHERE cid IN (SELECT value FROM json_each(?1)) AND passed_at IS NOT NULL
    AND name IN (SELECT value FROM json_each(?2))
  GROUP BY cid HAVING count(*) = ?3
  UNION SELECT cid FROM clip_check
  WHERE cid IN (SELECT value FROM json_each(?1)) AND refused_at IS NOT NULL
  UNION SELECT cid FROM csam_scan
  WHERE cid IN (SELECT value FROM json_each(?1)) AND matched_by IS NOT NULL";

/// Which of the clips `cids` wait on no check any longer: every check of
/// [`crate::clip::CHECKS`] passed it, or one refused or held it, so that
/// it plays now or never will. The rest are still being checked, or are
/// to be.
pub fn settled_clips(db: &Connection, cids: &[&str]) -> rusqlite::Result<HashSet<String>> {
    if cids.is_empty() {
        return Ok(HashSet::new());
    }
    let checks = crate::clip::CHECKS;
    let list = |v: &[&str]| serde_json::to_string(v).expect("names");
    let at = params![list(cids), list(checks), checks.len() as i64];
    let mut stmt = db.prepare_cached(SETTLED_SQL)?;
    let rows = stmt.query_map(at, |r| r.get(0))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Applied;
    use crate::index::edge::{Change, Image};
    use crate::index::private::{Record, Records};

    const ALICE: &str = "did:plc:alice";
    const PHOTO: &str = "bafkreicvyzgq7tlptvpxzauasocx4p673juepc5u5g6sjveb544ry6ae5a";
    const OTHER: &str = "bafkreigzfgfbbunqonmdpxcl3bo2yza3b46o6j5epzovhjkpf47vwl6p7i";
    const NOW: &str = "2026-12-12T12:00:00.000Z";
    const LATER: &str = "2026-12-18T12:00:00.000Z";

    fn blob(cid: &str, mime: &str) -> Value {
        json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": 1000})
    }

    fn photo(index: &Index, rkey: &str, cid: &str) -> String {
        let uri = format!("at://{ALICE}/social.grain.photo/{rkey}");
        let record = json!({"$type": "social.grain.photo", "photo": blob(cid, "image/png"),
            "aspectRatio": {"width": 1, "height": 1}, "createdAt": NOW});
        index
            .put(&uri, &format!("bafy{rkey}{cid}"), &record)
            .unwrap();
        uri
    }

    const CLIP: &str = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";
    const OVERLAY: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";

    fn image(cid: &str, mime: &str) -> Blob {
        let clip = mime.starts_with("video/");
        Blob {
            did: ALICE.into(),
            cid: cid.into(),
            mime: mime.into(),
            clip,
        }
    }

    /// A story of a picture, its clip and the clip's overlay.
    fn story_value() -> Value {
        json!({"$type": "social.grain.story", "media": blob(OTHER, "image/jpeg"),
            "video": {"file": blob(CLIP, "video/mp4"), "overlay": blob(OVERLAY, "image/png"),
              "duration": 5000},
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": NOW})
    }

    #[test]
    fn a_records_blobs_are_found_in_public_and_in_a_space() {
        let index = Index::memory().unwrap();
        let uri = photo(&index, "p", PHOTO);
        let found = index.scan_blobs(&uri).unwrap();
        assert_eq!(found, [image(PHOTO, "image/png")]);
        // A story's picture, its overlay and its clip.
        let story = format!("at://{ALICE}/social.grain.story/s");
        index.put(&story, "bafystory", &story_value()).unwrap();
        assert_eq!(
            index.scan_blobs(&story).unwrap(),
            [
                image(OTHER, "image/jpeg"),
                image(OVERLAY, "image/png"),
                image(CLIP, "video/mp4")
            ]
        );
        // A video where a picture is, a record not held and a collection
        // with no image are not.
        let odd = format!("at://{ALICE}/social.grain.story/odd");
        let record = json!({"$type": "social.grain.story", "media": blob(OTHER, "video/mp4"),
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": NOW});
        index.put(&odd, "bafystoryodd", &record).unwrap();
        assert_eq!(index.scan_blobs(&odd).unwrap(), []);
        assert_eq!(index.scan_blobs(&format!("{uri}x")).unwrap(), []);
        let gallery = format!("at://{ALICE}/social.grain.gallery/g");
        assert_eq!(index.scan_blobs(&gallery).unwrap(), []);
        assert_eq!(index.scan_blobs("nonsense").unwrap(), []);

        // In a private account's space: its photo and story, by their
        // at:space/ URIs; not a gallery there, nor one it does not hold.
        let value = json!({"$type": "social.grain.photo", "photo": blob(OTHER, "image/jpeg")});
        let record = |collection: &str, rkey: &str, value: &Value| Record {
            collection: collection.into(),
            rkey: rkey.into(),
            cid: format!("bafy{rkey}"),
            value: value.to_string(),
            subject: None,
            created_at: NOW.into(),
        };
        let kept = vec![
            record("social.grain.photo", "p", &value),
            record("social.grain.gallery", "g", &value),
            record("social.grain.story", "s", &story_value()),
        ];
        index
            .keep_private_repo(Kind::Private, ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let at =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.photo", "p");
        assert_eq!(index.scan_blobs(&at).unwrap(), [image(OTHER, "image/jpeg")]);
        let at =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.story", "s");
        let cids: Vec<String> = index
            .scan_blobs(&at)
            .unwrap()
            .into_iter()
            .map(|b| b.cid)
            .collect();
        assert_eq!(cids, [OTHER, OVERLAY, CLIP]);
        let gallery =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.gallery", "g");
        assert_eq!(index.scan_blobs(&gallery).unwrap(), []);
        let gone =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.photo", "q");
        assert_eq!(index.scan_blobs(&gone).unwrap(), []);
    }

    #[test]
    fn a_clip_is_cleared_once_every_part_is_answered_with_no_match() {
        let index = Index::memory().unwrap();
        let (to, mut told) = tokio::sync::mpsc::channel(10);
        assert!(index.video_to(to));
        let story = format!("at://{ALICE}/social.grain.story/s");
        index.put(&story, "bafystory", &story_value()).unwrap();
        while told.try_recv().is_ok() {}
        let check = crate::csam::CHECK;
        index.link_scan(CLIP, &story, ALICE).unwrap();
        // Not waited on: nothing to pass.
        assert!(!index.clip_answered(CLIP, NOW).unwrap());
        index.clip_waits(CLIP, check).unwrap();
        index
            .hashed(CLIP, &["a".into(), "b".into()], NOW, FIRST)
            .unwrap();
        assert_eq!(index.unanswered(CLIP).unwrap().len(), 2);
        let due = index.due_scans(NOW, 10).unwrap();
        // One part answered: it waits.
        index.scanned(&due[0], None, NOW, LATER).unwrap();
        assert!(!index.clip_answered(CLIP, NOW).unwrap());
        assert!(!index.clip_cleared(CLIP).unwrap());
        assert_eq!(index.unanswered(CLIP).unwrap(), [due[1].clone()]);
        // Both: cleared, and the keeper told of its story, once.
        index.scanned(&due[1], None, NOW, LATER).unwrap();
        assert!(index.clip_answered(CLIP, NOW).unwrap());
        assert!(index.clip_cleared(CLIP).unwrap());
        let upload = told.try_recv().unwrap();
        assert_eq!(format!("{upload:?}"), format!("Upload({story:?})"));
        assert!(!index.clip_answered(CLIP, NOW).unwrap());
        assert!(told.try_recv().is_err());
        // Checked again, a part now matching: held, whatever it said, and
        // counted once however often it is answered so.
        assert_eq!(index.counts.clips_held(), 0);
        index.scanned(&due[1], Some("S"), LATER, LATER).unwrap();
        assert!(!index.clip_answered(CLIP, LATER).unwrap());
        assert!(!index.clip_cleared(CLIP).unwrap());
        assert!(!index.clip_answered(CLIP, LATER).unwrap());
        assert_eq!(index.counts.clips_held(), 1);
        // Refused: never passed, nor waiting again.
        index.clip_refused(OVERLAY, check, NOW).unwrap();
        index.clip_waits(OVERLAY, check).unwrap();
        assert!(index.clip_refusal(OVERLAY, check).unwrap());
        assert!(!index.clip_passed(OVERLAY, check, NOW).unwrap());
        assert!(!index.clip_cleared(OVERLAY).unwrap());
        assert!(!index.clip_refusal(CLIP, check).unwrap());
        // No record carrying it: what the checks said is forgotten.
        index.delete(&story).unwrap();
        assert!(index.scan_subjects(CLIP).unwrap().is_empty());
        let left: i64 = index.read(|db| {
            let sql = "SELECT count(*) FROM clip_check WHERE cid = ?1";
            db.query_row(sql, [CLIP], |r| r.get(0)).unwrap()
        });
        assert_eq!(left, 0);
    }

    #[test]
    fn hashes_are_due_new_first_and_a_blob_matches_once() {
        let index = Index::memory().unwrap();
        let uri = photo(&index, "p", PHOTO);
        assert_eq!(index.link_scan(PHOTO, &uri, ALICE).unwrap(), None);
        index
            .hashed(PHOTO, &["a".into(), "b".into()], NOW, FIRST)
            .unwrap();
        // Kept already, a part is left as it is.
        index.hashed(PHOTO, &["c".into()], NOW, SWEPT).unwrap();
        assert_eq!(index.link_scan(PHOTO, &uri, ALICE).unwrap(), Some(None));
        let due = index.due_scans(NOW, 10).unwrap();
        assert_eq!(
            due.iter()
                .map(|d| (d.part, d.pdq.as_str()))
                .collect::<Vec<_>>(),
            [(0, "a"), (1, "b")]
        );
        assert_eq!(index.due_scans(NOW, 1).unwrap().len(), 1);
        // Answered, each is due again later; the first match of the blob
        // says so, and a second part matching, or matching again, not.
        const BY: Option<&str> = Some("Arachnid Shield");
        assert!(!index.scanned(&due[0], None, NOW, LATER).unwrap());
        assert!(index.scanned(&due[1], BY, NOW, LATER).unwrap());
        assert!(!index.scanned(&due[0], BY, NOW, LATER).unwrap());
        assert!(!index.scanned(&due[1], BY, NOW, LATER).unwrap());
        assert!(index.due_scans(NOW, 10).unwrap().is_empty());
        assert_eq!(index.due_scans(LATER, 10).unwrap().len(), 2);
        let by = index.link_scan(PHOTO, &uri, ALICE).unwrap();
        assert_eq!(by, Some(Some("Arachnid Shield".into())));
        // Cleared, then listed again: a first match again.
        assert!(!index.scanned(&due[0], None, NOW, LATER).unwrap());
        assert!(!index.scanned(&due[1], None, NOW, LATER).unwrap());
        assert_eq!(index.link_scan(PHOTO, &uri, ALICE).unwrap(), Some(None));
        assert!(index.scanned(&due[1], BY, NOW, LATER).unwrap());
    }

    #[test]
    fn the_sweeps_hashes_go_after_new_ones_and_one_left_out_waits() {
        let index = Index::memory().unwrap();
        assert!(!index.sweep_waits().unwrap());
        index.hashed(OTHER, &["s".into()], NOW, SWEPT).unwrap();
        assert!(index.sweep_waits().unwrap());
        index.hashed(PHOTO, &["a".into()], NOW, FIRST).unwrap();
        let due = index.due_scans(NOW, 10).unwrap();
        let pdqs = |due: &[Due]| due.iter().map(|d| d.pdq.clone()).collect::<Vec<_>>();
        assert_eq!(pdqs(&due), ["a", "s"]);
        // Left out of an answer: put off, nothing else kept of it.
        index.postpone(&due[0], LATER).unwrap();
        assert_eq!(pdqs(&index.due_scans(NOW, 10).unwrap()), ["s"]);
        assert!(!index.scanned(&due[1], None, NOW, LATER).unwrap());
        assert!(!index.sweep_waits().unwrap());
        assert_eq!(pdqs(&index.due_scans(LATER, 10).unwrap()), ["a", "s"]);
        let never: Option<String> = index.read(|db| {
            let sql = "SELECT scanned_at FROM csam_scan WHERE cid = ?1";
            db.query_row(sql, [PHOTO], |r| r.get(0)).unwrap()
        });
        assert_eq!(never, None);
    }

    #[test]
    fn the_sweep_reads_each_source_from_where_it_stood_and_again_later() {
        let index = Index::memory().unwrap();
        let photos: Vec<String> = ["1", "2", "3"]
            .iter()
            .map(|rkey| photo(&index, rkey, PHOTO))
            .collect();
        let story = format!("at://{ALICE}/social.grain.story/s");
        let record = json!({"$type": "social.grain.story", "media": blob(OTHER, "image/jpeg"),
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": NOW});
        index.put(&story, "bafystory", &record).unwrap();
        let profile = |did: &str, cid: &str, avatar: Option<Value>| {
            let uri = format!("at://{did}/social.grain.actor.profile/self");
            let mut record = json!({"$type": "social.grain.actor.profile", "displayName": "A"});
            if let Some(avatar) = avatar {
                record["avatar"] = avatar;
            }
            index.put(&uri, cid, &record).unwrap();
            uri
        };
        let avatar = profile(ALICE, "bafyalice", Some(blob(OTHER, "image/png")));
        profile("did:plc:bob", &format!("bafyp{PHOTO}"), None);
        let value = json!({"$type": "social.grain.photo", "photo": blob(OTHER, "image/jpeg")});
        let record = |collection: &str, rkey: &str| Record {
            collection: collection.into(),
            rkey: rkey.into(),
            cid: format!("bafy{rkey}"),
            value: value.to_string(),
            subject: None,
            created_at: NOW.into(),
        };
        let kept = vec![
            record("social.grain.photo", "p"),
            record("social.grain.gallery", "g"),
        ];
        index
            .keep_private_repo(Kind::Private, ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let private =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.photo", "p");

        // Until it is kept, a page is read again from where it stood.
        const BEFORE: &str = "2026-12-11T12:00:00.000Z";
        let first = index.sweep_page(2, BEFORE).unwrap().unwrap();
        assert_eq!(index.sweep_page(2, BEFORE).unwrap().unwrap(), first);
        let mut pages = Vec::new();
        while let Some(page) = index.sweep_page(2, BEFORE).unwrap() {
            index.swept(&page, NOW).unwrap();
            pages.push((page.uris, page.read, page.more));
        }
        assert_eq!(
            pages,
            [
                (photos[..2].to_vec(), 2, true),
                (vec![photos[2].clone(), story], 2, true),
                // The profile with no avatar is not read; the gallery in
                // the space is, though it carries no image.
                (vec![avatar], 2, true),
                (vec![private], 1, false),
            ]
        );
        // Done at NOW: nothing while `since` is before that, then from the
        // start again, each source as at first.
        assert_eq!(index.sweep_page(2, BEFORE).unwrap(), None);
        let again = index.sweep_page(2, NOW).unwrap().unwrap();
        assert_eq!((&again.uris[..], again.anew), (&photos[..2], true));
        index.swept(&again, LATER).unwrap();
        let next = index.sweep_page(2, LATER).unwrap().unwrap();
        assert!(!next.anew);
        assert_eq!((next.uris[0].as_str(), next.read), (photos[2].as_str(), 2));
    }

    #[test]
    fn the_clips_pass_reads_every_clip_newest_first_whatever_the_images_pass_is_at() {
        let index = Index::memory().unwrap();
        let at = |hour: u32| format!("2026-12-12T{hour:02}:00:00.000Z");
        let story = |hour: u32, clip: bool| {
            let mut value = story_value();
            value["createdAt"] = at(hour).into();
            if !clip {
                value.as_object_mut().unwrap().remove("video");
            }
            value
        };
        // Public: with a clip at 1 and 3, without one at 5.
        let public = |rkey: &str, hour: u32, clip: bool| {
            let uri = format!("at://{ALICE}/social.grain.story/{rkey}");
            let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
            index.put(&uri, &cid, &story(hour, clip)).unwrap();
            uri
        };
        let (one, three) = (public("a", 1, true), public("c", 3, true));
        public("e", 5, false);
        // In alice's space: hers with a clip at 2 and 4, one without at 6,
        // and bob's with a clip, which no URL names.
        let record = |rkey: &str, hour: u32, clip: bool| Record {
            collection: "social.grain.story".into(),
            rkey: rkey.into(),
            cid: format!("bafy{rkey}"),
            value: story(hour, clip).to_string(),
            subject: None,
            created_at: at(hour),
        };
        let hers = vec![
            record("b", 2, true),
            record("d", 4, true),
            record("f", 6, false),
        ];
        index
            .keep_private_repo(Kind::Private, ALICE, ALICE, None, Records::Whole(hers))
            .unwrap();
        let theirs = vec![record("g", 7, true)];
        index
            .keep_private_repo(
                Kind::Private,
                ALICE,
                "did:plc:bob",
                None,
                Records::Whole(theirs),
            )
            .unwrap();
        let private = |rkey: &str| {
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.story", rkey)
        };
        // The images' pass begun before clips were checked, as one was:
        // its photos done, its stories halfway.
        index.read(|db| {
            db.execute_batch(
                "INSERT INTO csam_sweep (source, after, done_at) VALUES
                   ('photo', 'at://x', '2026-12-11T03:00:05.000Z'), ('story', 'at://y', NULL)",
            )
            .unwrap()
        });

        // Every clip, public and private, the newest first, two a page.
        const BEFORE: &str = "2026-12-11T12:00:00.000Z";
        let mut pages = Vec::new();
        while let Some(page) = index.clip_sweep_page(2, BEFORE).unwrap() {
            index.clip_swept(&page, NOW).unwrap();
            pages.push((page.uris, page.done));
        }
        assert_eq!(
            pages,
            [
                (vec![private("d"), three.clone()], false),
                (vec![private("b"), one], false),
                (vec![], true),
            ]
        );
        // Through at NOW: none until `since` is past it, then anew.
        assert_eq!(index.clip_sweep_page(2, BEFORE).unwrap(), None);
        let again = index.clip_sweep_page(2, NOW).unwrap().unwrap();
        assert_eq!(again.uris, [private("d"), three]);

        // The images' pass went on where it stood, and a pass of it anew
        // leaves the clips' where it is.
        let page = index.sweep_page(10, BEFORE).unwrap().unwrap();
        assert!(!page.anew);
        assert_eq!(page.sources[0].0, "story");
        while let Some(page) = index.sweep_page(10, BEFORE).unwrap() {
            index.swept(&page, NOW).unwrap();
        }
        let anew = index.sweep_page(10, LATER).unwrap().unwrap();
        assert!(anew.anew);
        index.swept(&anew, LATER).unwrap();
        assert_eq!(index.clip_sweep_page(2, BEFORE).unwrap(), None);
    }

    #[test]
    fn a_blob_no_record_carries_is_forgotten() {
        let index = Index::memory().unwrap();
        let (one, two) = (photo(&index, "1", PHOTO), photo(&index, "2", PHOTO));
        index.link_scan(PHOTO, &one, ALICE).unwrap();
        index.link_scan(PHOTO, &two, ALICE).unwrap();
        index.hashed(PHOTO, &["a".into()], NOW, FIRST).unwrap();
        let both = vec![(one.clone(), ALICE.into()), (two.clone(), ALICE.into())];
        assert_eq!(index.scan_subjects(PHOTO).unwrap(), both);
        // One deleted, and one now carrying another blob.
        index.delete(&one).unwrap();
        assert_eq!(
            index.scan_subjects(PHOTO).unwrap(),
            [(two.clone(), ALICE.into())]
        );
        photo(&index, "2", OTHER);
        assert!(index.scan_subjects(PHOTO).unwrap().is_empty());
        assert!(index.due_scans(NOW, 10).unwrap().is_empty());
    }

    #[test]
    fn a_hold_hides_until_its_report_is_closed_and_purges_once() {
        let index = Index::memory().unwrap();
        let (to, mut from) = tokio::sync::mpsc::channel(10);
        index.edge_to(to);
        let uri = photo(&index, "p", PHOTO);
        while from.try_recv().is_ok() {}
        let shown = |index: &Index| {
            let sql = format!(
                "SELECT count(*) FROM photo p -- scans: photo, a test's own
                 WHERE {} AND {}",
                crate::index::schema::not_taken_down("p.uri"),
                crate::index::schema::unhidden("p.uri")
            );
            index.read(|db| db.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap())
        };
        assert_eq!(shown(&index), 1);
        assert!(
            index
                .hold(&uri, ALICE, "matched", "did:web:grain.test", NOW)
                .unwrap()
        );
        assert!(
            !index
                .hold(&uri, ALICE, "matched", "did:web:grain.test", NOW)
                .unwrap()
        );
        assert_eq!(shown(&index), 0);
        let purged = Change::Purge(vec![Image {
            did: ALICE.into(),
            cid: PHOTO.into(),
        }]);
        assert_eq!(from.try_recv().unwrap(), purged);
        assert!(from.try_recv().is_err(), "purged once");
        let (reports, _) = index.reports(Default::default(), None, 10).unwrap();
        let report = &reports[0];
        assert_eq!(
            (report.label.as_str(), report.records.as_deref()),
            ("csae", None)
        );
        assert!(report.child_safety());
        // Dismissed, it shows again.
        index
            .close_report(
                report.id,
                "dismissed",
                "did:plc:admin",
                NOW,
                None,
                "did:web:grain.test",
            )
            .unwrap();
        assert_eq!(shown(&index), 1);
        assert!(
            index
                .hold(&uri, ALICE, "matched", "did:web:grain.test", LATER)
                .unwrap()
        );
        assert_eq!(shown(&index), 0);
    }

    #[test]
    fn a_hold_in_a_private_space_keeps_the_record() {
        let index = Index::memory().unwrap();
        let value = json!({"$type": "social.grain.photo", "photo": blob(OTHER, "image/jpeg")});
        let kept = vec![Record {
            collection: "social.grain.photo".into(),
            rkey: "p".into(),
            cid: "bafyp".into(),
            value: value.to_string(),
            subject: None,
            created_at: NOW.into(),
        }];
        index
            .keep_private_repo(Kind::Private, ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let at =
            crate::index::private::uri_of(Kind::Private, ALICE, ALICE, "social.grain.photo", "p");
        let shown = |index: &Index| {
            let sql = format!(
                "SELECT count(*) FROM private_record r -- scans: private_record, a test's own
                 WHERE {}",
                crate::index::private::shown("r")
            );
            index.read(|db| db.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap())
        };
        assert_eq!(shown(&index), 1);
        assert!(
            index
                .hold(&at, ALICE, "matched", "did:web:grain.test", NOW)
                .unwrap()
        );
        assert_eq!(shown(&index), 0);
        let (reports, _) = index.reports(Default::default(), None, 10).unwrap();
        let records: Value = serde_json::from_str(reports[0].records.as_deref().unwrap()).unwrap();
        assert_eq!(
            records,
            json!([{"uri": at, "cid": "bafyp", "author": ALICE, "value": value, "reported": true}])
        );
    }

    #[test]
    fn what_a_live_path_puts_with_an_image_is_scanned() {
        let index = Index::memory().unwrap();
        let (to, mut from) = tokio::sync::mpsc::channel(1);
        assert!(index.scan_to(to));
        let (again, _) = tokio::sync::mpsc::channel(1);
        assert!(!index.scan_to(again), "once");
        let uri = format!("at://{ALICE}/social.grain.photo/p");
        index.kept(&uri, Applied::Created);
        index.kept(
            &format!("at://{ALICE}/social.grain.gallery/g"),
            Applied::Created,
        );
        index.kept(&uri, Applied::Unchanged);
        assert_eq!(from.try_recv().unwrap(), uri);
        assert!(from.try_recv().is_err());
        // Behind, or stopped: dropped.
        index.to_scan(&uri);
        index.to_scan(&uri);
        drop(from);
        index.to_scan(&uri);
    }

    #[test]
    fn a_read_asks_for_a_clip_once_lately_and_never_past_its_limits() {
        let asks = Asks::default();
        // No checks run: nothing to ask.
        asks.ask("c0", "u0");
        let (to, mut from) = tokio::sync::mpsc::channel(2);
        assert!(asks.to.set(to).is_ok());
        let sent = |from: &mut tokio::sync::mpsc::Receiver<String>| {
            std::iter::from_fn(|| from.try_recv().ok()).collect::<Vec<_>>()
        };
        // Asked once however often it is read lately.
        asks.ask("c1", "u1");
        asks.ask("c1", "u1");
        assert_eq!(sent(&mut from), ["u1"]);
        // The checks behind: not asked, nor kept as asked, so a later
        // read asks again.
        for i in 2..5 {
            asks.ask(&format!("c{i}"), &format!("u{i}"));
        }
        assert!(!asks.asked.lock().unwrap().contains_key("c4"));
        assert_eq!(sent(&mut from), ["u2", "u3"]);
        // As many asked for lately as it keeps: no more is asked for.
        let now = Instant::now();
        let fill = |at: Instant| {
            let mut asked = asks.asked.lock().unwrap();
            (0..ASKED_MOST).for_each(|i| _ = asked.insert(format!("m{i}"), at));
        };
        fill(now);
        asks.ask("c5", "u5");
        assert!(sent(&mut from).is_empty());
        // Those asked for long ago are forgotten, and it asks again.
        fill(now.checked_sub(ASK_AGAIN * 2).unwrap());
        asks.ask("c5", "u5");
        assert_eq!(sent(&mut from), ["u5"]);
    }
}
