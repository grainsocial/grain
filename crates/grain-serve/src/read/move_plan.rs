//! `social.grain.gallery.getMovePlan`: a public gallery's records as they
//! are, for its author to write into the members-only pool of a group it
//! was submitted to, now that the group keeps its galleries so, then to
//! delete the public ones as `social.grain.gallery.getDeletionPlan` plans
//! (`crate::gallery`). An app writes the copy first: on the reference PDS a
//! space record holds a photo's blob only once it is written, and the
//! public records' delete frees a blob no record holds. Its photos' blobs
//! are those their records hold, already in the author's repository, so
//! nothing is uploaded again.
//!
//! It names the group to move it into only where the move can be made:
//! the first group the author submitted it to whose galleries are
//! members-only and which has a pool, the author a member of it whose PDS
//! serves spaces, and no more photos than one send writes.

use super::{Params, Reader};
use crate::index::records;
use crate::xrpc::Failure;
use axum::http::StatusCode;
use serde_json::{Value, json};

/// The most photos a move writes: each its photo, EXIF and item, and the
/// gallery, within the 64 records one send of HUD's writes.
pub const MOST_PHOTOS: usize = 21;

/// `?1`, the gallery, if it is `?2`'s.
const GALLERY_SQL: &str = "SELECT * FROM gallery WHERE uri = ?1 AND did = ?2";

/// The groups `?2` submitted its gallery `?1` to, with when.
const SUBMITTED_SQL: &str =
    "SELECT group_did, created_at FROM group_submission WHERE did = ?2 AND gallery = ?1";

/// `?2`'s photos its gallery `?1` places, in order.
const PHOTOS_SQL: &str = "SELECT p.* FROM gallery_item i JOIN photo p ON p.uri = i.item
    WHERE i.gallery = ?1 AND i.did = ?2 AND p.did = ?2 ORDER BY i.position, i.uri";

/// `?2`'s EXIF of its photo `?1`, if any.
const EXIF_SQL: &str = "SELECT * FROM photo_exif WHERE photo = ?1 AND did = ?2 LIMIT 1";

/// The records of `collection` that `sql` finds, each its URI and the
/// record as the index keeps it (`records::value`).
fn values(
    r: &Reader,
    collection: &str,
    sql: &str,
    p: impl rusqlite::Params,
) -> rusqlite::Result<Vec<(String, Value)>> {
    let mut stmt = r.db.prepare_cached(sql)?;
    let rows = stmt.query_map(p, |row| {
        Ok((row.get("uri")?, records::value(collection, row)?))
    })?;
    rows.collect()
}

/// `social.grain.gallery.getMovePlan`: the viewer's gallery `gallery`, its
/// photos in order each with its EXIF, and the group to move it into;
/// none of the three where it cannot be moved.
pub fn get_move_plan(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(did) = r.viewer else {
        return Err(Failure::authentication_required());
    };
    crate::viewer::unshared();
    let asked = r.record_uri(p, "gallery")?;
    let uri = asked.as_str();
    let Some((_, gallery)) = values(r, "social.grain.gallery", GALLERY_SQL, [uri, did])?.pop()
    else {
        let why = "Gallery not found";
        return Err(Failure::new(StatusCode::BAD_REQUEST, "NotFound", why));
    };
    let mut submitted: Vec<(String, String)> = r.all(SUBMITTED_SQL, [uri, did])?;
    submitted.sort_by(|a, b| a.1.cmp(&b.1));
    let named: Vec<&str> = submitted.iter().map(|(g, _)| g.as_str()).collect();
    let kept = r.groups_kept(&named)?;
    let mut group = None;
    for g in named.iter().filter_map(|d| kept.get(*d)) {
        let s = r.standing(&g.did, did)?;
        if g.galleries == "members" && g.pool && s.member && s.spaces {
            group = Some(r.group_ref(g)?);
            break;
        }
    }
    let Some(group) = group else {
        return Ok(json!({}));
    };
    let photos = values(r, "social.grain.photo", PHOTOS_SQL, [uri, did])?;
    if photos.len() > MOST_PHOTOS {
        return Ok(json!({}));
    }
    let mut moved = Vec::new();
    for (at, photo) in photos {
        let exif = values(r, "social.grain.photo.exif", EXIF_SQL, [at.as_str(), did])?.pop();
        let mut one = json!({ "record": photo });
        super::views::put(&mut one, "exif", exif.map(|(_, e)| e));
        moved.push(one);
    }
    Ok(json!({ "group": group, "gallery": gallery, "photos": moved }))
}

/// The queries a move plan runs, for their plans to be checked.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    [GALLERY_SQL, SUBMITTED_SQL, PHOTOS_SQL, EXIF_SQL]
        .map(String::from)
        .to_vec()
}
