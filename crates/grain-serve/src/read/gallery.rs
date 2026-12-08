//! `social.grain.gallery.*`: one gallery, a batch of them, and who
//! favorited one.

use super::feed::seen;
use super::moderation::{not_taken_down, shown, unblocked};
use super::views::put;
use super::{Params, Reader, graph, list, page};
use crate::index::Row;
use crate::index::records::Gallery;
use crate::xrpc::Failure;
use axum::http::StatusCode;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The gallery `?1`, of an account shown, that no admin took down.
pub fn gallery_sql() -> String {
    format!(
        "SELECT * FROM gallery g WHERE g.uri = ?1 AND {} AND {}",
        shown("g.did"),
        not_taken_down("g.uri")
    )
}

/// `social.grain.gallery.getGallery`: the gallery, as its URI names it by
/// DID or handle, labels and all; none where its author is not shown or
/// an admin took it down, as a link to it must not show what no feed
/// does. One in a members-only pool, which no index of public records
/// holds, to a member of its group ([`Reader::pool_gallery`]); one in a
/// private account's space, by its `at:space/` URI, to those who see it
/// ([`Reader::private_galleries_at`]).
pub fn get_gallery(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = r.record_uri(p, "gallery")?;
    let rows = r.rows::<Gallery>(&gallery_sql(), [&uri])?;
    if let Some(row) = rows.into_iter().next() {
        let gallery = r.galleries(vec![row])?.remove(0);
        return Ok(json!({ "gallery": gallery }));
    }
    let kept = match crate::index::record_uri(&uri) {
        Some((did, "social.grain.gallery", rkey)) => r.pool_gallery(did, rkey)?,
        _ => r.private_galleries_at(&[&uri])?.pop(),
    };
    match kept {
        Some(gallery) => Ok(json!({ "gallery": gallery })),
        None => Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "NotFound",
            "Gallery not found",
        )),
    }
}

/// The galleries of `?2`, a JSON list of URIs, that a feed would show the
/// viewer `?1` ([`seen`]).
pub fn galleries_sql() -> String {
    format!(
        "SELECT * FROM gallery g WHERE g.uri IN (SELECT value FROM json_each(?2)) AND {}",
        seen("g")
    )
}

/// `social.grain.gallery.getGalleries`: the galleries `uris` names, as a
/// feed's items carry them, in the order asked, as Bluesky's
/// `app.bsky.feed.getPosts` answers posts. One a feed would not show the
/// viewer is left out, as is one found nowhere, and one in a members-only
/// pool, which no index of public records holds.
pub fn get_galleries(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uris = p
        .all("uris")
        .into_iter()
        .map(|uri| r.did_uri(uri))
        .collect::<rusqlite::Result<Vec<String>>>()?;
    let found = r.rows::<Gallery>(&galleries_sql(), params![r.viewer, list(&uris)])?;
    let mut found: HashMap<String, Row<Gallery>> =
        found.into_iter().map(|g| (g.uri.clone(), g)).collect();
    let ordered = uris.iter().filter_map(|u| found.remove(u)).collect();
    Ok(json!({ "galleries": r.galleries(ordered)? }))
}

/// A page of who favorited `?1`, the latest first, and how many they are:
/// of accounts shown, neither blocking nor blocked by the viewer `?2`.
pub fn favorites_sql() -> (String, String) {
    let filter = format!(
        "f.subject = ?1 AND {} AND {}",
        shown("f.did"),
        unblocked("f.did", "?2")
    );
    let rows = format!(
        "SELECT f.did, f.created_at, f.uri FROM favorite f WHERE {filter}
           AND (f.created_at, f.uri) < (?3, ?4) ORDER BY f.created_at DESC, f.uri DESC LIMIT ?5"
    );
    (
        rows,
        format!("SELECT count(DISTINCT f.did) FROM favorite f WHERE {filter}"),
    )
}

/// `social.grain.gallery.getFavorites`: who favorited the gallery; of one
/// in a private account's space, those there ([`super::private::favorites`]).
pub fn get_favorites(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = r.record_uri(p, "gallery")?;
    if let Some((account, _)) = super::private::gallery_of(&uri) {
        return super::private::favorites(r, p, &account, &uri);
    }
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let (rows_sql, count_sql) = favorites_sql();
    let rows: Vec<(String, String, String)> = r.all(
        &rows_sql,
        params![uri, r.viewer, at, after, (limit + 1) as i64],
    )?;
    let total: i64 =
        r.db.query_row(&count_sql, params![uri, r.viewer], |row| row.get(0))?;
    let (rows, cursor) = page(rows, limit, |(_, at, uri)| (at.as_str(), uri.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _, _)| did.as_str()).collect();
    let mut answer = json!({"totalCount": total, "items": graph::accounts(r, &dids)?});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let (rows, count) = favorites_sql();
    vec![gallery_sql(), galleries_sql(), rows, count]
}
