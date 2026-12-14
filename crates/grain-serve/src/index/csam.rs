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
//! it was after a restart.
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
use super::records::Json;
use atproto::blob::BlobRef;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use tokio::sync::mpsc::{Sender, error::TrySendError};

/// When a hash new to the index is due: before any due to be sent again,
/// so that what was just posted goes first.
pub const FIRST: &str = "1970-01-01T00:00:00.000Z";

/// When a hash the sweep made is due: after new ones ([`FIRST`]), before
/// any due to be sent again.
pub const SWEPT: &str = "1970-01-02T00:00:00.000Z";

/// The records of private accounts' spaces, which the sweep reads after
/// the tables of [`IMAGES`].
const PRIVATE: &str = "private_record";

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

/// An image to hash: the account whose repo holds the blob, its CID, and
/// its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub did: String,
    pub cid: String,
    pub mime: String,
}

/// A hash due to be sent: its blob's CID, its part, and the hash as the
/// services take it, in base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub cid: String,
    pub part: i64,
    pub pdq: String,
}

/// The value of `did`'s record `collection` `rkey` in `account`'s space,
/// and its CID.
const PRIVATE_SQL: &str = "SELECT cid, value FROM private_record
  WHERE account = ?1 AND did = ?2 AND collection = ?3 AND rkey = ?4";

/// A record in a private account's space that `uri` names: its CID and
/// value as the index holds it, and its author.
fn private_record(db: &Connection, uri: &str) -> rusqlite::Result<Option<(String, Value, String)>> {
    let Some(at) = crate::private::moderation::named(uri) else {
        return Ok(None);
    };
    let at_ = params![at.space.authority, at.author, at.collection, at.rkey];
    let found: Option<(String, String)> = db
        .prepare_cached(PRIVATE_SQL)?
        .query_row(at_, |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(found.map(|(cid, value)| {
        let value = serde_json::from_str(&value).unwrap_or_default();
        (cid, value, at.author.clone())
    }))
}

/// The blob the record at `uri` carries, as the index holds it: a photo's,
/// a story's or a profile's avatar, in public or in a private account's
/// space. None for a record it does not hold, or of another collection.
fn blob_of(db: &Connection, uri: &str) -> rusqlite::Result<Option<Blob>> {
    let found = match crate::private::moderation::named(uri) {
        Some(at) => {
            let field = image_column(&at.collection).map(|(_, column)| column);
            let record = field
                .map(|_| private_record(db, uri))
                .transpose()?
                .flatten();
            record.and_then(|(_, value, did)| {
                let blob = BlobRef::from_json(&value[field?])?;
                Some((did, blob))
            })
        }
        None => {
            let imaged = super::record_uri(uri).and_then(|(_, c, _)| image_column(c));
            let Some((table, column)) = imaged else {
                return Ok(None);
            };
            let sql = format!("SELECT did, {column} FROM {table} WHERE uri = ?1");
            let row: Option<(String, Option<Json>)> = db
                .prepare_cached(&sql)?
                .query_row([uri], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            row.and_then(|(did, blob)| Some((did, BlobRef::from_json(&blob?.0)?)))
        }
    };
    Ok(found.map(|(did, blob)| Blob {
        did,
        cid: blob.cid.to_string(),
        mime: blob.mime_type,
    }))
}

/// What the sweep reads, in order, each by its name: each table of
/// [`IMAGES`], with the column of its blob, then the records of private
/// accounts' spaces ([`PRIVATE`]).
fn sweep_sources() -> impl Iterator<Item = (&'static str, Option<(&'static str, &'static str)>)> {
    let public = IMAGES
        .iter()
        .map(|(_, table, column)| (*table, Some((*table, *column))));
    public.chain([(PRIVATE, None)])
}

/// The records of private accounts' spaces after the key `?1` to `?4`, in
/// the order of their keys, `?5` at most: each its key.
const PRIVATE_SWEEP_SQL: &str = "SELECT account, did, collection, rkey FROM private_record
  WHERE (account, did, collection, rkey) > (?1, ?2, ?3, ?4)
  ORDER BY account, did, collection, rkey LIMIT ?5";

/// Up to `n` records of a source of the sweep, after the one the URI
/// `after` names (from the first, for an empty one), in the order of their
/// keys: a table's, with the column of its blob, or for none, the records
/// of private accounts' spaces. The URIs of those that may carry an image,
/// how many it read, and the URI of the last.
fn sweep_source(
    db: &Connection,
    column: Option<(&str, &str)>,
    after: &str,
    n: usize,
) -> rusqlite::Result<(Vec<String>, usize, Option<String>)> {
    let Some((table, column)) = column else {
        let at = crate::private::moderation::named(after);
        let key = match &at {
            Some(a) => [
                a.space.authority.as_str(),
                &a.author,
                &a.collection,
                &a.rkey,
            ],
            None => [""; 4],
        };
        let mut stmt = db.prepare_cached(PRIVATE_SWEEP_SQL)?;
        let at_ = params![key[0], key[1], key[2], key[3], n as i64];
        let rows = stmt.query_map(at_, |r| {
            let (account, did): (String, String) = (r.get(0)?, r.get(1)?);
            let (collection, rkey): (String, String) = (r.get(2)?, r.get(3)?);
            let uri = super::private::uri_of(&account, &did, &collection, &rkey);
            Ok((uri, image_column(&collection).is_some()))
        })?;
        let read: Vec<(String, bool)> = rows.collect::<rusqlite::Result<_>>()?;
        let (count, last) = (read.len(), read.last().map(|(uri, _)| uri.clone()));
        let uris = read
            .into_iter()
            .filter_map(|(uri, image)| image.then_some(uri));
        return Ok((uris.collect(), count, last));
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

    /// The image blob the record at `uri` carries, as the index holds it
    /// now ([`blob_of`]): none for a blob that is not an image, as a
    /// story's video, which only its keyframes' hashes stand for
    /// ([`crate::csam::Scanner::scan_hashes`]).
    pub fn scan_blob(&self, uri: &str) -> rusqlite::Result<Option<Blob>> {
        let blob = blob_of(&self.db.lock().unwrap(), uri)?;
        Ok(blob.filter(|b| b.mime.starts_with("image/")))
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
    /// private accounts' spaces), then the next while there is room. Once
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
            tx.execute("DELETE FROM csam_sweep", [])?;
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

    /// The records that carry the blob `cid` now, each its URI and author.
    /// Of those noted ([`Index::link_scan`]), one the index no longer
    /// holds, or that carries another blob now, is forgotten; and with the
    /// last of them, the blob's hashes, which no one needs checked again.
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
            match blob_of(&tx, &uri)?.is_some_and(|b| b.cid == cid) {
                true => carry.push((uri, did)),
                false => {
                    let sql = "DELETE FROM csam_subject WHERE cid = ?1 AND uri = ?2";
                    tx.execute(sql, [cid, &uri])?;
                }
            }
        }
        if carry.is_empty() {
            tx.execute("DELETE FROM csam_scan WHERE cid = ?1", [cid])?;
        }
        tx.commit()?;
        Ok(carry)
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

    #[test]
    fn a_records_image_is_found_in_public_and_in_a_space() {
        let index = Index::memory().unwrap();
        let uri = photo(&index, "p", PHOTO);
        let found = index.scan_blob(&uri).unwrap().unwrap();
        assert_eq!(
            found,
            Blob {
                did: ALICE.into(),
                cid: PHOTO.into(),
                mime: "image/png".into()
            }
        );
        // A story's video, a record not held and a collection with no
        // image are not.
        let story = format!("at://{ALICE}/social.grain.story/s");
        let record = json!({"$type": "social.grain.story", "media": blob(OTHER, "video/mp4"),
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": NOW});
        index.put(&story, "bafystory", &record).unwrap();
        assert_eq!(index.scan_blob(&story).unwrap(), None);
        assert_eq!(index.scan_blob(&format!("{uri}x")).unwrap(), None);
        let gallery = format!("at://{ALICE}/social.grain.gallery/g");
        assert_eq!(index.scan_blob(&gallery).unwrap(), None);
        assert_eq!(index.scan_blob("nonsense").unwrap(), None);

        // In a private account's space: its photo, by its at:space/ URI;
        // not a gallery there, nor one it does not hold.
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
            .keep_private_repo(ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let at = crate::index::private::uri_of(ALICE, ALICE, "social.grain.photo", "p");
        let found = index.scan_blob(&at).unwrap().unwrap();
        assert_eq!((found.did.as_str(), found.cid.as_str()), (ALICE, OTHER));
        let gallery = crate::index::private::uri_of(ALICE, ALICE, "social.grain.gallery", "g");
        assert_eq!(index.scan_blob(&gallery).unwrap(), None);
        let gone = crate::index::private::uri_of(ALICE, ALICE, "social.grain.photo", "q");
        assert_eq!(index.scan_blob(&gone).unwrap(), None);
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
            .keep_private_repo(ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let private = crate::index::private::uri_of(ALICE, ALICE, "social.grain.photo", "p");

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
            .keep_private_repo(ALICE, ALICE, None, Records::Whole(kept))
            .unwrap();
        let at = crate::index::private::uri_of(ALICE, ALICE, "social.grain.photo", "p");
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
}
