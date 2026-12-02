//! A gallery deleted with what hangs off it: what goes, in [`going`].
//!
//! What goes is the account's own: the gallery, its items, the photos
//! they place that no other of its galleries does, those photos' EXIF, its
//! submissions of it to groups, and its own favorite of the gallery and
//! comments on it. What others wrote
//! about it is theirs, and stays. Children go before the gallery, so a
//! failure part way leaves a gallery with fewer photos, never photos with
//! no gallery.
//!
//! `social.grain.gallery.getDeletionPlan` answers a client, by its service
//! token, those records as the deletes of one
//! `com.atproto.repo.applyWrites`: the client commits them at its own PDS,
//! all or none, then calls `social.grain.sync.refreshRecords`. A plan one
//! commit cannot hold is refused rather than split.

use crate::read::{Params, Reader};
use crate::xrpc::Failure;
use axum::http::StatusCode;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

/// The most writes one `com.atproto.repo.applyWrites` makes, as a PDS
/// allows: the most a deletion plan holds.
pub const MOST_WRITES: usize = 200;

/// The records of `did`'s that go with its gallery `gallery`, children
/// first, the gallery last.
pub const GOING_SQL: &str = "
  SELECT 0, e.uri FROM photo_exif e WHERE e.did = ?2 AND e.photo IN (SELECT p FROM photos)
  UNION ALL SELECT 1, i.uri FROM gallery_item i WHERE i.gallery = ?1 AND i.did = ?2
  UNION ALL SELECT 2, p FROM photos
  UNION ALL SELECT 3, f.uri FROM favorite f WHERE f.subject = ?1 AND f.did = ?2
  UNION ALL SELECT 4, s.uri FROM group_submission s WHERE s.did = ?2 AND s.gallery = ?1
  UNION ALL SELECT 5, c.uri FROM comment c WHERE c.subject = ?1 AND c.did = ?2
  UNION ALL SELECT 6, g.uri FROM gallery g WHERE g.uri = ?1 AND g.did = ?2
  ORDER BY 1, 2";

/// The photos of `did`'s that its gallery `?1` places and no other of its
/// galleries does, for [`GOING_SQL`] to read.
const PHOTOS_SQL: &str = "WITH photos (p) AS (
  SELECT DISTINCT i.item FROM gallery_item i JOIN photo ph ON ph.uri = i.item AND ph.did = ?2
  WHERE i.gallery = ?1 AND i.did = ?2
    AND NOT EXISTS (SELECT 1 FROM gallery_item o
      WHERE o.item = i.item AND o.did = ?2 AND o.gallery != ?1))";

/// The whole query: the photos, then what goes.
pub fn going_sql() -> String {
    format!("{PHOTOS_SQL} {GOING_SQL}")
}

/// The records of `did`'s that go with its gallery `gallery`, children
/// first, the gallery last; none of the gallery's where it is not `did`'s.
fn going(db: &Connection, gallery: &str, did: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached(&going_sql())?;
    let rows = stmt.query_map(params![gallery, did], |r| r.get(1))?;
    rows.collect()
}

/// `social.grain.gallery.getDeletionPlan`: the deletes of one
/// `applyWrites` that take the viewer's gallery `gallery` and what goes
/// with it, children first; at most [`MOST_WRITES`], as a
/// PDS takes in one commit.
pub fn get_deletion_plan(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(did) = r.viewer else {
        return Err(Failure::authentication_required());
    };
    crate::viewer::unshared();
    let gallery = r.record_uri(p, "gallery")?;
    let going = going(r.db, &gallery, did)?;
    if going.last() != Some(&gallery) {
        let why = "Gallery not found";
        return Err(Failure::new(StatusCode::BAD_REQUEST, "NotFound", why));
    }
    let most = MOST_WRITES;
    if going.len() > most {
        let why = format!(
            "deleting this gallery takes {} writes, more than the {most} one commit takes",
            going.len()
        );
        return Err(Failure::new(StatusCode::BAD_REQUEST, "TooManyWrites", why));
    }
    let writes: Vec<Value> = going
        .iter()
        .filter_map(|uri| crate::index::record_uri(uri))
        .map(|(_, collection, rkey)| json!({ "collection": collection, "rkey": rkey }))
        .collect();
    Ok(json!({ "writes": writes }))
}
