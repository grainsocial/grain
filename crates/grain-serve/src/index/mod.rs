//! The index: grain's records as the network has them, the accounts it
//! tracks, and what grain itself keeps (takedowns, labels, reports, mutes,
//! preferences and the rest). One SQLite file in WAL mode, written through
//! one connection, so writes take turns, and read through a few others
//! ([`Readers`]), so reads wait neither for writes nor for each other.
//! [`schema`] says what is in it.
//!
//! A record is put by its URI and CID, at the revision of the repo it was
//! read from ([`schema`]'s `record_rev`): the same record delivered twice,
//! by `social.grain.sync.refreshRecords` reading it back proved and then
//! by Jetstream, is applied once, and a write or a deletion from an older
//! revision than the index has changes nothing ([`Applied::Stale`]), so a
//! deletion read back stands against an older write the stream brings
//! late. Backfill writes at the revision of the repo it read. A write that
//! names no revision is stamped with now. Each record is checked against
//! its lexicon first ([`grain::lexicon`]), and refused if it does not fit.

pub mod automatic;
pub mod backfill;
pub mod chat;
pub mod classify;
pub mod csam;
pub mod edge;
pub mod flags;
pub mod graph;
pub mod groups;
pub mod keys;
pub mod labeler;
pub mod log;
pub mod moderation;
#[cfg(test)]
pub mod plan;
pub mod plans;
pub mod preferences;
pub mod private;
pub mod push;
pub mod query;
pub mod queues;
pub mod records;
pub mod schema;
pub mod seen;
pub mod spaces;
pub mod stories;
pub mod usage;
pub mod video;

use anyhow::{Context, bail};
use atproto::lexicon::LexiconError;
use grain::lexicon::Lexicons;
use records::{Any, Record};
use rusqlite::{Connection, OptionalExtension, ToSql, params};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How long a statement waits on a lock the index's file is held by.
const BUSY: Duration = Duration::from_secs(5);

/// The fewest and the most connections reads take turns on: as many as
/// the machine runs threads, between the two.
const READERS: (usize, usize) = (4, 8);

pub struct Index {
    /// The one connection that writes.
    db: Mutex<Connection>,
    /// The connections that read, beside it; none for an index held in
    /// memory, whose reads run on the writer's ([`Index::read`]).
    readers: Option<Readers>,
    lexicons: Lexicons,
    /// The accounts in `repo`, kept here too: the stream asks of every
    /// Bluesky post on the network whether its author is one.
    tracked: Mutex<HashSet<String>>,
    /// Where the records live paths newly put are told, for push
    /// ([`Index::arrived`]).
    arrivals: std::sync::OnceLock<tokio::sync::mpsc::Sender<String>>,
    /// Where the same records are told for the classifiers
    /// ([`Index::classify_to`]).
    classifying: std::sync::OnceLock<tokio::sync::mpsc::Sender<String>>,
    /// How long a story new to the index is held from all but its author
    /// while it is scored, once the classifiers hold them
    /// ([`Index::hold_stories`]).
    holding: std::sync::OnceLock<std::time::Duration>,
    /// Where the CDN's keeper is told what to warm and forget
    /// ([`Index::edge_to`]).
    edge: std::sync::OnceLock<tokio::sync::mpsc::Sender<edge::Change>>,
    /// Where the records live paths put new or changed with an image are
    /// told, for the scans against known CSAM ([`Index::scan_to`]).
    scanning: std::sync::OnceLock<tokio::sync::mpsc::Sender<String>>,
    /// Where the reads of stories ask for clips not yet cleared to be
    /// checked at once ([`Index::ask_to`]).
    asks: csam::Asks,
    /// Where the keeper of stories' clips at Bunny Stream is told what to
    /// give it ([`Index::video_to`]).
    video: std::sync::OnceLock<tokio::sync::mpsc::Sender<video::Change>>,
    /// Woken as a video is kept to delete at Bunny Stream
    /// ([`Index::video_deletes_told`]).
    video_deleting: tokio::sync::Notify,
    /// Woken as a story leaves the index or is taken down, or Bunny Stream
    /// plays a clip, for the copies of clips to be looked over
    /// ([`Index::clips_told`]).
    clips: tokio::sync::Notify,
    /// Counted up as a check of a story's clip passes, refuses or holds
    /// it, for `refreshRecords` to wait on a clip just posted without
    /// holding the index ([`Index::clip_checks_told`]).
    clip_checks: tokio::sync::watch::Sender<u64>,
    /// Woken as a live path keeps a group's declaration, new or changed,
    /// for the group to be read at once ([`Index::declared`]).
    declared: tokio::sync::Notify,
    /// Its file, unless it is held in memory.
    path: Option<std::path::PathBuf>,
    /// The feeds that keep it current, as `/_status` tells of them.
    pub feeds: crate::status::Feeds,
    /// What failed, and the clips held, as `/metrics` counts them
    /// ([`queues::Counts`]).
    pub counts: queues::Counts,
    /// How Grain was used since it was last written ([`Index::flush_usage`]).
    usage: Mutex<usage::Pending>,
}

/// What putting a record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The index had no record at its URI.
    Created,
    /// It had another version of it, which this replaced.
    Updated,
    /// It had this version already, by its CID.
    Unchanged,
    /// It had a version, or the record's deletion, from the same revision
    /// or a later one, which stands.
    Stale,
}

/// Why a record was not put.
#[derive(Debug)]
pub enum PutError {
    /// It is not one the index keeps, or does not fit its lexicon.
    Refused(LexiconError),
    Db(rusqlite::Error),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PutError::Refused(why) => write!(f, "refused: {why}"),
            PutError::Db(e) => write!(f, "index: {e}"),
        }
    }
}

impl std::error::Error for PutError {}

impl From<rusqlite::Error> for PutError {
    fn from(e: rusqlite::Error) -> PutError {
        PutError::Db(e)
    }
}

fn refused(path: &str, message: impl Into<String>) -> PutError {
    PutError::Refused(LexiconError {
        path: path.into(),
        message: message.into(),
    })
}

/// A record as the index holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row<T> {
    pub uri: String,
    pub cid: String,
    pub did: String,
    pub indexed_at: String,
    pub record: T,
}

/// A label, as `com.atproto.label.defs#label` has one, less its version
/// and signature.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub src: String,
    /// The subject: a record's AT-URI, or an account's bare DID.
    pub uri: String,
    pub val: String,
    pub neg: bool,
    pub cts: String,
    pub exp: Option<String>,
}

/// The record a result row holds, one that names the columns of `T`'s
/// table, envelope and all.
pub fn row<T: Record>(r: &rusqlite::Row) -> rusqlite::Result<Row<T>> {
    Ok(Row {
        uri: r.get("uri")?,
        cid: r.get("cid")?,
        did: r.get("did")?,
        indexed_at: r.get("indexed_at")?,
        record: T::from_row(r)?,
    })
}

/// What grain keeps for an account, which goes with its records
/// ([`Index::purge`]): its preferences, how and when it reads its
/// notifications, the devices they are pushed to, whom it muted, what its
/// groups and grain's moderators did to it, the stories it watched, the
/// galleries it saw, and the methods it called ([`usage`]). The reports it made stay: they are
/// the moderators', with what they decided.
pub const KEPT_FOR: &[&str] = &[
    "DELETE FROM preference WHERE did = ?1",
    "DELETE FROM notification_seen WHERE did = ?1",
    "DELETE FROM notification_pref WHERE did = ?1",
    "DELETE FROM push_token WHERE did = ?1",
    "DELETE FROM mute WHERE did = ?1",
    "DELETE FROM group_notice WHERE recipient = ?1",
    "DELETE FROM moderation_notice WHERE recipient = ?1",
    "DELETE FROM story_view WHERE did = ?1",
    "DELETE FROM gallery_seen WHERE did = ?1",
    "DELETE FROM usage_account WHERE did = ?1",
];

/// The author, collection and key of a record's AT-URI.
pub fn record_uri(uri: &str) -> Option<(&str, &str, &str)> {
    let mut parts = uri.strip_prefix("at://")?.split('/');
    let (did, collection, rkey) = (parts.next()?, parts.next()?, parts.next()?);
    let valid = atproto::syntax::is_did(did)
        && atproto::syntax::is_nsid(collection)
        && atproto::syntax::is_record_key(rkey);
    (valid && parts.next().is_none()).then_some((did, collection, rkey))
}

/// Brings `db`'s tables to the last of `steps`, running each it has not
/// run, each in a transaction of its own. A database further on than
/// `steps` is from a newer grain, and is refused rather than read.
pub fn migrate(db: &mut Connection, steps: &[&str]) -> anyhow::Result<()> {
    let at: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let at = at as usize;
    if at > steps.len() {
        bail!(
            "the index is at version {at}, past this grain's {}",
            steps.len()
        );
    }
    for (done, step) in steps.iter().enumerate().skip(at) {
        let tx = db.transaction()?;
        tx.execute_batch(step)
            .with_context(|| format!("migrating the index to version {}", done + 1))?;
        tx.pragma_update(None, "user_version", done as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// For a follow or a block (`table`) at `uri`, the private spaces its
/// change may alter whom they show to ([`log::Spaces::of`]): those of
/// `dids`, and of the accounts it is between as held now. None for
/// another record.
fn between(
    tx: &Connection,
    table: &str,
    uri: &str,
    dids: &[&str],
) -> rusqlite::Result<Option<log::Spaces>> {
    if !matches!(table, "follow" | "block") {
        return Ok(None);
    }
    let sql = format!("SELECT did, subject FROM {table} WHERE uri = ?1");
    let held: Option<(String, String)> = tx
        .prepare_cached(&sql)?
        .query_row([uri], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let mut all = dids.to_vec();
    if let Some((did, subject)) = &held {
        all.extend([did.as_str(), subject.as_str()]);
    }
    log::Spaces::of(tx, &all).map(Some)
}

/// Whether a write at `rev` is past what the index has for `uri`. One
/// that names no revision always is: it is the stream's, as it happens.
fn newer(tx: &Connection, uri: &str, rev: Option<&str>) -> rusqlite::Result<bool> {
    let Some(rev) = rev else {
        return Ok(true);
    };
    let sql = "SELECT rev FROM record_rev WHERE uri = ?1";
    let held: Option<String> = tx.query_row(sql, [uri], |r| r.get(0)).optional()?;
    Ok(held.is_none_or(|held| held.as_str() < rev))
}

/// Keeps that `uri` was written, or deleted (`gone`), at `rev`, or now if
/// it names none: never back from a later revision than it has.
fn stamp(tx: &Connection, uri: &str, rev: Option<&str>, gone: bool) -> rusqlite::Result<()> {
    let rev = rev.map_or_else(grain::keys::tid, str::to_string);
    tx.execute(
        "INSERT INTO record_rev VALUES (?1, ?2, ?3)
         ON CONFLICT (uri) DO UPDATE SET rev = max(rev, excluded.rev), gone = excluded.gone",
        params![uri, rev, gone],
    )?;
    Ok(())
}

impl Index {
    /// The index at `path`, made or migrated to this version's tables.
    pub fn open(path: &Path) -> anyhow::Result<Index> {
        let db = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut index = Index::with(db, schema::MIGRATIONS)?;
        index.readers = Some(Readers::open(path)?);
        index.path = Some(path.to_path_buf());
        Ok(index)
    }

    /// The version of the tables in the index at `path`, read without
    /// changing it; none where there is no file yet.
    pub fn version_at(path: &Path) -> anyhow::Result<Option<usize>> {
        if !path.exists() {
            return Ok(None);
        }
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let db = Connection::open_with_flags(path, flags)
            .with_context(|| format!("opening {}", path.display()))?;
        let at: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(Some(at as usize))
    }

    /// The index's file, unless it is held in memory.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// That the index answers a read.
    pub fn answers(&self) -> rusqlite::Result<()> {
        let sql = "SELECT EXISTS (SELECT 1 FROM repo -- scans: repo, to its first row alone\n)";
        self.read(|db| db.query_row(sql, [], |r| r.get::<_, bool>(0)).map(drop))
    }

    /// An index held in memory, for tests.
    pub fn memory() -> anyhow::Result<Index> {
        Index::with(Connection::open_in_memory()?, schema::MIGRATIONS)
    }

    fn with(mut db: Connection, steps: &[&str]) -> anyhow::Result<Index> {
        db.busy_timeout(BUSY)?;
        crate::telemetry::watch(&db);
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        migrate(&mut db, steps)?;
        let tracked = {
            let sql = "SELECT did FROM repo -- scans: repo, as the index opens, for whom it tracks";
            let mut stmt = db.prepare(sql)?;
            let dids = stmt.query_map([], |r| r.get(0))?;
            dids.collect::<rusqlite::Result<HashSet<String>>>()?
        };
        Ok(Index {
            db: Mutex::new(db),
            readers: None,
            lexicons: Lexicons::grain(),
            tracked: Mutex::new(tracked),
            arrivals: std::sync::OnceLock::new(),
            classifying: std::sync::OnceLock::new(),
            holding: std::sync::OnceLock::new(),
            edge: std::sync::OnceLock::new(),
            scanning: std::sync::OnceLock::new(),
            asks: csam::Asks::default(),
            video: std::sync::OnceLock::new(),
            video_deleting: tokio::sync::Notify::new(),
            clips: tokio::sync::Notify::new(),
            clip_checks: tokio::sync::watch::Sender::new(0),
            declared: tokio::sync::Notify::new(),
            path: None,
            feeds: crate::status::Feeds::default(),
            counts: queues::Counts::default(),
            usage: Mutex::default(),
        })
    }

    /// Runs `f`, which reads, on a connection of its own that writes
    /// nothing, as the index was when it began: it sees every write
    /// committed by then and none after, and neither waits for a write
    /// nor holds one up. A write in `f` fails. One that must see the
    /// index as the writer does, or changes it, takes [`Index::writing`].
    /// Nor does `f` call the index again: a read that waits for a
    /// connection its callers hold, as each of a few at once may, waits
    /// for good.
    ///
    /// An index held in memory reads on its writer's connection, which
    /// refuses writes while `f` runs, so a test sees a write in a read
    /// fail as prod would.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        f(&self.reading())
    }

    /// A connection to read on, as [`Index::read`] runs its reads, held
    /// until it is dropped: one snapshot for every statement run on it,
    /// as when reads took turns with writes.
    fn reading(&self) -> Reading<'_> {
        let Some(readers) = &self.readers else {
            let db = self.db.lock().unwrap();
            db.execute_batch("PRAGMA query_only = ON")
                .expect("a connection is made to read only");
            return Reading::Writer(QueryOnly(db));
        };
        let db = readers.lend();
        db.execute_batch("BEGIN").expect("a read begins");
        Reading::Lent(db)
    }

    /// Runs `f` on the one connection that writes, as no other write
    /// runs: for a change the index's own methods do not make, as a
    /// test's, or a read that must not be told apart from the write
    /// after it.
    pub fn writing<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        f(&self.db.lock().unwrap())
    }

    /// Puts the record at `uri`, of `cid`, as it is now.
    pub fn put(&self, uri: &str, cid: &str, record: &Value) -> Result<Applied, PutError> {
        self.put_at(uri, cid, record, &grain::keys::now_iso())
    }

    /// [`Index::put`], as though it were first indexed at `indexed_at`.
    /// A record already held keeps when it was.
    pub fn put_at(
        &self,
        uri: &str,
        cid: &str,
        record: &Value,
        indexed_at: &str,
    ) -> Result<Applied, PutError> {
        self.write(uri, cid, record, indexed_at, None)
    }

    /// [`Index::put`] of the version the repo had at revision `rev`.
    pub fn put_rev(
        &self,
        uri: &str,
        cid: &str,
        record: &Value,
        rev: &str,
    ) -> Result<Applied, PutError> {
        self.write(uri, cid, record, &grain::keys::now_iso(), Some(rev))
    }

    /// Whether the index would put `record` as one of `collection`: one
    /// it keeps, of that `$type`, that fits its lexicon. For a write to
    /// refuse what the index would before it is made.
    pub fn check(&self, collection: &str, record: &Value) -> Result<(), PutError> {
        self.parsed(collection, record, true).map(drop)
    }

    /// Whether the index takes `record` as one of `collection` from the
    /// network, as it would put it: one it keeps, of that `$type`, that
    /// fits its lexicon as one read from a repo must
    /// ([`Lexicons::validate_indexed`]). For a record kept apart from
    /// its table, as a private account's are.
    pub fn fits(&self, collection: &str, record: &Value) -> Result<(), PutError> {
        self.parsed(collection, record, false).map(drop)
    }

    /// `record`, of `collection`, as a row of its table, and the table:
    /// checked as a write must be if `strict`, or else as one from the
    /// network is taken ([`Lexicons::validate_indexed`]).
    fn parsed(
        &self,
        collection: &str,
        record: &Value,
        strict: bool,
    ) -> Result<(&'static str, Any), PutError> {
        let Some(table) = records::table_of(collection) else {
            return Err(refused("", format!("the index keeps no {collection}")));
        };
        if record["$type"] != collection {
            return Err(refused("$type", format!("must be {collection}")));
        }
        let lexicons = &self.lexicons;
        let checked = match strict {
            true => lexicons.validate_record(collection, record),
            false => lexicons.validate_indexed(collection, record),
        };
        checked.map_err(PutError::Refused)?;
        let row = Any::parse(collection, record).expect("a collection with a table parses");
        let row = row.map_err(|e| refused("", e.to_string()))?;
        Ok((table, row))
    }

    fn write(
        &self,
        uri: &str,
        cid: &str,
        record: &Value,
        indexed_at: &str,
        rev: Option<&str>,
    ) -> Result<Applied, PutError> {
        let (did, collection, _) =
            record_uri(uri).ok_or_else(|| refused("", "not a record URI"))?;
        if !atproto::lexicon::is_cid_string(cid) {
            return Err(refused("", format!("not a CID: {cid}")));
        }
        let (table, row) = self.parsed(collection, record, false)?;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if !newer(&tx, uri, rev)? {
            return Ok(Applied::Stale);
        }
        stamp(&tx, uri, rev, false)?;
        let held = format!("SELECT cid FROM {table} WHERE uri = ?1");
        let was: Option<String> = tx.query_row(&held, [uri], |r| r.get(0)).optional()?;
        if was.as_deref() == Some(cid) {
            tx.commit()?;
            return Ok(Applied::Unchanged);
        }
        // A block hides the conversations its accounts share, and its
        // undoing shows them: their logs say so.
        let blocking = match table {
            "block" => {
                let subject = record["subject"].as_str().unwrap_or_default();
                Some(chat::before_block(&tx, did, subject)?)
            }
            _ => None,
        };
        let subject = record["subject"].as_str().unwrap_or_default();
        let spaces = between(&tx, table, uri, &[did, subject])?;
        // An image the record no longer has, as an avatar replaced, the
        // CDN forgets.
        let had = match was {
            Some(_) => edge::record_images(&tx, uri)?,
            None => Vec::new(),
        };
        // A submission ranks the group it names, and the one it named.
        let submitted = table == "group_submission";
        let named = match submitted {
            true => groups::submission_group(&tx, uri)?,
            false => None,
        };
        let columns = row.columns();
        let sql = format!(
            "INSERT INTO {table} (uri, cid, did, indexed_at, {names}) VALUES (?1, ?2, ?3, ?4, {slots})
             ON CONFLICT (uri) DO UPDATE SET cid = excluded.cid, {sets}",
            names = columns.join(", "),
            slots = (5..5 + columns.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", "),
            sets = columns.iter().map(|c| format!("{c} = excluded.{c}")).collect::<Vec<_>>().join(", "),
        );
        let mut values: Vec<&dyn ToSql> = vec![&uri, &cid, &did, &indexed_at];
        values.extend(row.params());
        tx.prepare_cached(&sql)?.execute(&*values)?;
        if submitted {
            let names = record["group"].as_str();
            let was = named.as_deref().filter(|g| Some(*g) != names);
            for group in was.into_iter().chain(names) {
                groups::rerank(&tx, group)?;
            }
        }
        tx.execute("DELETE FROM self_label WHERE uri = ?1", [uri])?;
        for val in records::self_labels(record) {
            tx.execute(
                "INSERT OR IGNORE INTO self_label VALUES (?1, ?2)",
                [uri, val],
            )?;
        }
        let has = match had.is_empty() {
            true => Vec::new(),
            false => edge::record_images(&tx, uri)?,
        };
        if let Some(blocking) = blocking {
            blocking.log(&tx, log::Kind::Hidden, false)?;
        }
        if let Some(spaces) = spaces {
            spaces.log(&tx)?;
        }
        // A record new to the index that notifies someone is in their log.
        if was.is_none() && crate::push::send::NOTIFYING.contains(&table) {
            log::notified(&tx, uri)?;
        }
        if was.is_none() && table == "story" {
            classify::hold(&tx, self.holding.get(), uri, did)?;
        }
        tx.commit()?;
        self.to_purge(had.into_iter().filter(|i| !has.contains(i)).collect());
        Ok(match was {
            Some(_) => Applied::Updated,
            None => Applied::Created,
        })
    }

    /// Deletes the record at `uri`; whether the index had it. The CDN
    /// forgets its image, if it has one ([`edge`]).
    pub fn delete(&self, uri: &str) -> rusqlite::Result<bool> {
        self.remove(uri, None)
    }

    /// [`Index::delete`], as of the repo's revision `rev`: not where the
    /// index has the record from that revision or a later one.
    pub fn delete_rev(&self, uri: &str, rev: &str) -> rusqlite::Result<bool> {
        self.remove(uri, Some(rev))
    }

    fn remove(&self, uri: &str, rev: Option<&str>) -> rusqlite::Result<bool> {
        let table = record_uri(uri).and_then(|(_, c, _)| records::table_of(c));
        let Some(table) = table else {
            return Ok(false);
        };
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if !newer(&tx, uri, rev)? {
            return Ok(false);
        }
        stamp(&tx, uri, rev, true)?;
        tx.execute("DELETE FROM self_label WHERE uri = ?1", [uri])?;
        let images = edge::record_images(&tx, uri)?;
        let videos = match table {
            "story" => video::forget_story(&tx, uri)?,
            _ => 0,
        };
        let named = match table {
            "group_submission" => groups::submission_group(&tx, uri)?,
            _ => None,
        };
        let unblocking = match table {
            "block" => chat::before_unblock(&tx, uri)?,
            _ => None,
        };
        let spaces = between(&tx, table, uri, &[])?;
        if table == "story" {
            classify::unhold(&tx, uri)?;
        }
        let deleted = tx.execute(&format!("DELETE FROM {table} WHERE uri = ?1"), [uri])?;
        if let Some(group) = named {
            groups::rerank(&tx, &group)?;
        }
        if let Some(unblocking) = unblocking {
            unblocking.log(&tx, log::Kind::Hidden, false)?;
        }
        if let Some(spaces) = spaces {
            spaces.log(&tx)?;
        }
        tx.commit()?;
        self.to_purge(images);
        self.to_delete(videos);
        Ok(deleted > 0)
    }

    /// The record at `uri`, of `T`'s collection.
    pub fn get<T: Record>(&self, uri: &str) -> rusqlite::Result<Option<Row<T>>> {
        let db = self.reading();
        let sql = format!("SELECT * FROM {} WHERE uri = ?1", T::TABLE);
        db.query_row(&sql, [uri], row).optional()
    }

    /// The self-labels the record at `uri` carries.
    pub fn self_labels(&self, uri: &str) -> rusqlite::Result<Vec<String>> {
        let db = self.reading();
        let mut stmt = db.prepare("SELECT val FROM self_label WHERE uri = ?1 ORDER BY val")?;
        let vals = stmt.query_map([uri], |r| r.get(0))?;
        vals.collect()
    }

    /// Tracks the account `did`; whether it was not tracked before.
    pub fn track(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let added = db.execute("INSERT OR IGNORE INTO repo (did) VALUES (?1)", [did])?;
        self.tracked.lock().unwrap().insert(did.to_string());
        Ok(added > 0)
    }

    /// Stops tracking the account `did`, which deleted what it had here:
    /// its row in `repo` goes, handle and all, until it writes again.
    pub fn untrack(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let gone = db.execute("DELETE FROM repo WHERE did = ?1", [did])?;
        self.tracked.lock().unwrap().remove(did);
        Ok(gone > 0)
    }

    /// Whether the account `did` is tracked.
    pub fn tracks(&self, did: &str) -> bool {
        self.tracked.lock().unwrap().contains(did)
    }

    /// Keeps `handle` as the tracked account `did`'s. A handle names one
    /// account, so another that had it has none until it is told its own.
    pub fn set_handle(&self, did: &str, handle: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = "UPDATE repo SET handle = NULL WHERE handle = ?2 AND did <> ?1";
        tx.execute(sql, [did, handle])?;
        tx.execute("UPDATE repo SET handle = ?2 WHERE did = ?1", [did, handle])?;
        tx.commit()
    }

    /// The tracked account `did`'s handle, and how far backfill has it.
    pub fn repo(&self, did: &str) -> rusqlite::Result<Option<(Option<String>, String)>> {
        let db = self.reading();
        let sql = "SELECT handle, state FROM repo WHERE did = ?1";
        db.query_row(sql, [did], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
    }

    /// What `did`'s host last said of it, if not that it is active.
    pub fn host_status(&self, did: &str) -> rusqlite::Result<Option<String>> {
        let db = self.reading();
        let sql = "SELECT host_status FROM repo WHERE did = ?1";
        let status = db.query_row(sql, [did], |r| r.get(0)).optional()?;
        Ok(status.flatten())
    }

    /// Keeps what `did`'s host says of it, none when it is active. One
    /// that comes back is backfilled again, as it may have changed while
    /// it was gone. A change hides or shows its conversations, or its
    /// messages there, which their logs say.
    pub fn set_host_status(&self, did: &str, status: Option<&str>) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = "SELECT host_status FROM repo WHERE did = ?1";
        let was: Option<String> = tx.query_row(sql, [did], |r| r.get(0)).optional()?.flatten();
        let before = match was.as_deref() != status {
            true => Some((
                chat::before_account(&tx, did)?,
                log::Spaces::of_account(&tx, did)?,
            )),
            false => None,
        };
        tx.execute(
            "UPDATE repo SET host_status = ?2,
               state = CASE WHEN ?2 IS NULL AND host_status IS NOT NULL THEN 'pending' ELSE state END
             WHERE did = ?1",
            params![did, status],
        )?;
        if let Some((before, spaces)) = before {
            before.log(&tx, log::Kind::Hidden, true)?;
            spaces.log(&tx)?;
        }
        tx.commit()
    }

    /// Deletes every record `did` wrote, and what grain keeps for it
    /// ([`KEPT_FOR`]); how many records. The CDN forgets their images
    /// ([`edge`]). Its records in private accounts' spaces go too, and its
    /// own space as kept ([`private::PURGED`]). What an admin holds of it
    /// stays: its takedown, the labels given out and the reports made of
    /// it, what was taken down in a space, as do the mutes others made of
    /// it, which are theirs.
    pub fn purge(&self, did: &str) -> rusqlite::Result<usize> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        // URIs from `at://<did>/` up to, not including, `at://<did>0`.
        let (from, to) = (format!("at://{did}/"), format!("at://{did}0"));
        tx.execute(
            "DELETE FROM self_label WHERE uri >= ?1 AND uri < ?2",
            [&from, &to],
        )?;
        tx.execute(
            "DELETE FROM record_rev WHERE uri >= ?1 AND uri < ?2",
            [&from, &to],
        )?;
        let images = edge::account_images(&tx, did)?;
        let videos = video::forget_account(&tx, did)?;
        let mut purged = 0;
        for (_, table) in records::COLLECTIONS {
            purged += tx.execute(&format!("DELETE FROM {table} WHERE did = ?1"), [did])?;
        }
        for sql in KEPT_FOR.iter().chain(private::PURGED) {
            tx.execute(sql, [did])?;
        }
        // Held still, so no flush has taken them to write.
        self.forget_usage(did);
        tx.commit()?;
        self.to_purge(images);
        self.to_delete(videos);
        Ok(purged)
    }

    /// Takes the account `did` down, by an admin's word: logged to those
    /// the private spaces it changes showed to or show to
    /// ([`log::Spaces::of_account`]).
    pub fn take_down(&self, did: &str) -> rusqlite::Result<()> {
        let sql = "INSERT OR IGNORE INTO takedown VALUES (?1, ?2)";
        self.account_changed(did, sql, &[did, &grain::keys::now_iso()])
    }

    /// Lifts an admin's takedown of `did`, logged as [`Index::take_down`].
    pub fn reverse_takedown(&self, did: &str) -> rusqlite::Result<()> {
        self.account_changed(did, "DELETE FROM takedown WHERE did = ?1", &[did])
    }

    /// Runs `sql`, a change of whether `did` shows, logged to the private
    /// spaces it changes.
    fn account_changed(&self, did: &str, sql: &str, params: &[&str]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let spaces = log::Spaces::of_account(&tx, did)?;
        tx.execute(sql, rusqlite::params_from_iter(params))?;
        spaces.log(&tx)?;
        tx.commit()
    }

    pub fn taken_down(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.reading();
        db.prepare("SELECT 1 FROM takedown WHERE did = ?1")?
            .exists([did])
    }

    /// Marks `did`'s notifications seen as of `seen_at`, an RFC 3339
    /// time, kept in UTC to the millisecond as SQLite's `strftime` writes
    /// it, so that it compares as text with the times records are kept
    /// at. A later call replaces it, earlier or not, as Bluesky's
    /// `updateSeen` does. `seen_at` is a datetime as atproto has one, which
    /// holds a year UTC writes in four digits. Logged to `did`, for its
    /// other clients to clear their badges.
    pub fn set_seen(&self, did: &str, seen_at: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let sql = "SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1)";
        let utc: String = tx.query_row(sql, [seen_at], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO notification_seen VALUES (?1, ?2)
             ON CONFLICT (did) DO UPDATE SET seen_at = excluded.seen_at",
            [did, &utc],
        )?;
        let seen = log::Kind::NotificationsSeen;
        log::put(&tx, did, seen, None, None, None, false)?;
        tx.commit()
    }

    /// The last sequence number read from the stream `source`.
    pub fn cursor(&self, source: &str) -> rusqlite::Result<Option<i64>> {
        let db = self.reading();
        let sql = "SELECT seq FROM stream_cursor WHERE source = ?1";
        db.query_row(sql, [source], |r| r.get(0)).optional()
    }

    pub fn set_cursor(&self, source: &str, seq: i64) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        let sql = "INSERT OR REPLACE INTO stream_cursor VALUES (?1, ?2)";
        db.execute(sql, params![source, seq])?;
        Ok(())
    }

    /// Drops where the stream `source` was read to, so that it is next
    /// read from its live tip.
    pub fn forget_cursor(&self, source: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute("DELETE FROM stream_cursor WHERE source = ?1", [source])?;
        Ok(())
    }

    /// Gives out `label`; its sequence number.
    pub fn label(&self, label: &Label) -> rusqlite::Result<i64> {
        moderation::give(&self.db.lock().unwrap(), label)
    }

    /// The labels given out on `uri`, in the order they were.
    pub fn labels(&self, uri: &str) -> rusqlite::Result<Vec<Label>> {
        let db = self.reading();
        let sql = "SELECT src, uri, val, neg, cts, exp FROM label WHERE uri = ?1 ORDER BY id";
        let mut stmt = db.prepare(sql)?;
        let labels = stmt.query_map([uri], |r| {
            Ok(Label {
                src: r.get(0)?,
                uri: r.get(1)?,
                val: r.get(2)?,
                neg: r.get(3)?,
                cts: r.get(4)?,
                exp: r.get(5)?,
            })
        })?;
        labels.collect()
    }
}

/// The connections reads take turns on beside the writer's, each as it
/// is set up but read only ([`READERS`] of them). In WAL mode a read waits
/// for no write, so one waits only for a connection to come free.
struct Readers {
    idle: Mutex<Vec<Connection>>,
    freed: Condvar,
}

impl Readers {
    /// Readers of the index at `path`, which its writer has made and
    /// migrated already.
    fn open(path: &Path) -> anyhow::Result<Readers> {
        let threads = std::thread::available_parallelism().map_or(READERS.0, |n| n.get());
        let n = threads.clamp(READERS.0, READERS.1);
        let idle = (0..n)
            .map(|_| reader(path))
            .collect::<anyhow::Result<_>>()?;
        Ok(Readers {
            idle: Mutex::new(idle),
            freed: Condvar::new(),
        })
    }

    /// A reader, once one is free.
    fn lend(&self) -> Lent<'_> {
        let mut idle = self.idle.lock().unwrap();
        loop {
            if let Some(db) = idle.pop() {
                return Lent {
                    from: self,
                    db: Some(db),
                };
            }
            idle = self.freed.wait(idle).unwrap();
        }
    }
}

/// A connection to the index at `path` that reads it and writes nothing,
/// its statements logged and planned as the writer's are
/// ([`crate::telemetry::watch`]).
fn reader(path: &Path) -> anyhow::Result<Connection> {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)
        .with_context(|| format!("opening {} to read", path.display()))?;
    db.busy_timeout(BUSY)?;
    crate::telemetry::watch(&db);
    Ok(db)
}

/// A reader lent to a read, given back as it ends, its snapshot let go
/// of, though the read failed or panicked.
struct Lent<'a> {
    from: &'a Readers,
    db: Option<Connection>,
}

impl std::ops::Deref for Lent<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.db.as_ref().expect("lent until dropped")
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        let db = self.db.take().expect("given back once");
        if !db.is_autocommit() {
            let _ = db.execute_batch("ROLLBACK");
        }
        self.from.idle.lock().unwrap().push(db);
        self.from.freed.notify_one();
    }
}

/// The writer's connection, refusing writes while it is held, for a read
/// of an index held in memory.
struct QueryOnly<'a>(std::sync::MutexGuard<'a, Connection>);

impl Drop for QueryOnly<'_> {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("PRAGMA query_only = OFF");
    }
}

/// What a read runs on ([`Index::reading`]).
enum Reading<'a> {
    Lent(Lent<'a>),
    Writer(QueryOnly<'a>),
}

impl std::ops::Deref for Reading<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Reading::Lent(db) => db,
            Reading::Writer(db) => &db.0,
        }
    }
}

#[cfg(test)]
mod tests;
