//! `social.grain.zine.*`: the zines an account made, and one by its URI.
//!
//! A zine's record keeps each sheet as it was laid out and names the photos
//! on it, which are its author's own and already posted. Its view gives the
//! sheets back as they are, and beside them the photos a reader may draw
//! ([`photos_sql`]): one left out leaves its place on the paper bare.
//!
//! Behind HUD's `zines` flag ([`crate::flags::ZINES`]): an account's zines
//! show only where it is on for that account.

use super::moderation::{
    not_taken_down, shown, unblocked, unfiltered, unhidden, unhidden_by_author, unlabeled,
};
use super::views::put;
use super::{PAST_THE_END, Params, Reader, list, page};
use crate::flags::{ZINES, gate};
use crate::index::Row;
use crate::index::records::{Json, Photo, Zine};
use crate::xrpc::Failure;
use axum::http::StatusCode;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The zine `?1`, of an account shown that the flag is on for, that no
/// admin took down.
pub fn zine_sql() -> String {
    format!(
        "SELECT * FROM zine z WHERE z.uri = ?1 AND {} AND {} AND {}",
        shown("z.did"),
        not_taken_down("z.uri"),
        gate(ZINES, "z.did")
    )
}

/// The zines `?1` made that a list shows the viewer `?2`, the latest
/// first, after the cursor's `?3` and `?4`.
pub fn zines_sql() -> String {
    format!(
        "SELECT * FROM zine z WHERE z.did = ?1 AND {} AND {} AND {} AND {} AND {} AND {}
           AND (z.created_at, z.uri) < (?3, ?4)
         ORDER BY z.created_at DESC, z.uri DESC LIMIT ?5",
        shown("z.did"),
        unhidden("z.uri"),
        unhidden_by_author("z.uri"),
        unblocked("z.did", "?2"),
        unfiltered("z.uri", "z.did", "?2"),
        gate(ZINES, "z.did")
    )
}

/// SQL that holds where the record `uri` of `author` may be drawn with no
/// cover over it: no label of grain's stands on it, nor one that hides, or
/// marks adult content, from a labeler grain follows. Never NULL, which the
/// viewer bound as no one would make of [`unfiltered`], so that its
/// negation holds where this does not.
fn bare(uri: &str, author: &str) -> String {
    format!(
        "{} AND {} AND coalesce({}, 0)",
        unlabeled(uri),
        unhidden(uri),
        unfiltered(uri, author, "NULL")
    )
}

/// The photos of `?1`, a JSON list of URIs, that a zine of the account `?2`
/// may draw: its own, of an account shown, with nothing to warn of on the
/// photo or on any gallery of the account's it is in. A sheet can cover no
/// one photo, so what a gallery covers is left out of it.
pub fn photos_sql() -> String {
    format!(
        "SELECT * FROM photo p WHERE p.uri IN (SELECT value FROM json_each(?1)) AND p.did = ?2
           AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM gallery_item i JOIN gallery g ON g.uri = i.gallery
             WHERE i.item = p.uri AND i.did = p.did AND g.did = p.did
               AND (EXISTS (SELECT 1 FROM self_label own WHERE own.uri = g.uri)
                 OR NOT ({})))",
        shown("p.did"),
        bare("p.uri", "p.did"),
        bare("g.uri", "g.did")
    )
}

/// How many of an account's zines its profile shows.
const COVERS: i64 = 20;

/// The photos the sheets of `zine` place, each once, in reading order.
fn placed(zine: &Zine) -> Vec<&str> {
    let spreads = zine.spreads.0.as_array().into_iter().flatten();
    let sheets = std::iter::once(&zine.cover.0).chain(spreads);
    let items = sheets.flat_map(|s| s["items"].as_array().into_iter().flatten());
    let mut uris = Vec::new();
    for uri in items.filter_map(|item| item["photo"]["uri"].as_str()) {
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    uris
}

impl Reader<'_> {
    /// Each of `rows`, zines of one account, as a `zineView`.
    fn zines(&self, rows: Vec<Row<Zine>>) -> rusqlite::Result<Vec<Value>> {
        let Some(did) = rows.first().map(|z| z.did.clone()) else {
            return Ok(Vec::new());
        };
        let creator = self
            .profiles(&[did.as_str()])?
            .remove(&did)
            .unwrap_or_default();
        let records: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|z| (z.uri.as_str(), z.did.as_str(), z.indexed_at.as_str()))
            .collect();
        let labels = self.record_labels(&records)?;
        let wanted: Vec<&str> = rows.iter().flat_map(|z| placed(&z.record)).collect();
        let photos = self.rows::<Photo>(&photos_sql(), params![list(&wanted), did])?;
        let photos: HashMap<&str, &Row<Photo>> =
            photos.iter().map(|p| (p.uri.as_str(), p)).collect();
        let view = |z: &Row<Zine>| {
            let drawn = placed(&z.record).into_iter();
            let drawn = drawn.filter_map(|uri| photos.get(uri));
            let drawn: Vec<Value> = drawn.map(|p| self.photo_view(p)).collect();
            let mut view = json!({
                "uri": z.uri,
                "cid": z.cid,
                "creator": creator,
                "title": z.record.title,
                "cover": z.record.cover.0,
                "spreads": z.record.spreads.0,
                "photos": drawn,
                "createdAt": z.record.created_at,
                "indexedAt": z.indexed_at,
            });
            put(&mut view, "font", z.record.font.clone());
            put(&mut view, "labels", labels.get(&z.uri).cloned());
            view
        };
        Ok(rows.iter().map(view).collect())
    }

    /// The covers of `did`'s latest zines, as `zineViewBasic`s, for its
    /// profile: those a list shows the viewer, but none with a label, which
    /// a cover in a row has no room to warn of. None where there are none.
    pub(super) fn zine_covers(&self, did: &str) -> rusqlite::Result<Option<Vec<Value>>> {
        // From the latest on, as a page with no cursor starts.
        let bound = params![did, self.viewer, PAST_THE_END, PAST_THE_END, COVERS];
        let mut rows = self.rows::<Zine>(&zines_sql(), bound)?;
        for row in &mut rows {
            // A cover draws its own photos alone, so only those are read.
            row.record.spreads = Json(Value::Null);
        }
        let mut covers = self.zines(rows)?;
        covers.retain(|z| z.get("labels").is_none());
        for cover in covers.iter_mut().filter_map(Value::as_object_mut) {
            for key in ["creator", "spreads", "indexedAt"] {
                cover.remove(key);
            }
        }
        Ok((!covers.is_empty()).then_some(covers))
    }
}

/// `social.grain.zine.getZine`: the zine, as its URI names it by DID or
/// handle, labels and all.
pub fn get_zine(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = r.record_uri(p, "zine")?;
    let rows = r.rows::<Zine>(&zine_sql(), [&uri])?;
    match r.zines(rows)?.pop() {
        Some(zine) => Ok(json!({ "zine": zine })),
        None => Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "NotFound",
            "Zine not found",
        )),
    }
}

/// `social.grain.zine.getZines`: an account's zines, the latest first.
pub fn get_zines(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let bound = params![did, r.viewer, at, after, (limit + 1) as i64];
    let rows = r.rows::<Zine>(&zines_sql(), bound)?;
    let (rows, cursor) = page(rows, limit, |z| {
        (z.record.created_at.as_str(), z.uri.as_str())
    });
    let mut answer = json!({ "zines": r.zines(rows)? });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![zine_sql(), zines_sql(), photos_sql()]
}
