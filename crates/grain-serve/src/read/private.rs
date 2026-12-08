//! Private accounts' spaces as Grain shows them, docs/private.md's "What
//! Grain shows of it": each read of `private_record` holds where the
//! viewer sees the account's space ([`sees`]) and the record shows
//! ([`shown`]), so the account and the followers it approved see it, and
//! no one else.
//!
//! - its galleries, by their `at:space/` URIs, each with its space, their
//!   pictures at URLs signed for a while, as a members-only pool's are
//!   ([`Reader::private_galleries`]), on its profile and, merged and paged
//!   with the public ones, in the Following timeline ([`page`]);
//! - a gallery page, who favorited it ([`favorites`]) and its comments
//!   ([`thread`]);
//! - on its profile, that it is private, and to a viewer following it but
//!   not approved, that their follow is a request ([`Reader::put_private`]).

use super::group::{Found, Pooled, Spaced, drawn, found_public, pooled_rows};
use super::moderation::{unblocked, unmuted};
use super::views::put;
use super::{Params, Reader, graph, list, page as paged};
use crate::index::private::{record_uri, sees, shown};
use crate::private::sync::space_of;
use crate::private::{KEY, KIND};
use crate::xrpc::Failure;
use atproto::space::SpaceRecordUri;
use rusqlite::params;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

const GALLERY: &str = "social.grain.gallery";
const ITEM: &str = "social.grain.gallery.item";
const PHOTO: &str = "social.grain.photo";
const EXIF: &str = "social.grain.photo.exif";
const FAVORITE: &str = "social.grain.favorite";
const COMMENT: &str = "social.grain.comment";

/// A page of `?1`'s galleries in its space, if the viewer `?5` sees it,
/// the latest first, past `(?2, ?3)` by when made and URI, `?4` of them.
pub fn galleries_sql() -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.collection = '{GALLERY}' AND r.did = ?1
           AND (r.created_at, {uri}) < (?2, ?3) AND {shown} AND {sees}
         ORDER BY r.created_at DESC, r.rkey DESC LIMIT ?4",
        uri = record_uri("r"),
        shown = shown("r"),
        sees = sees("?1", "?5"),
    )
}

/// Each of `?1`'s galleries keyed by one of `?2` in its space, if the
/// viewer `?3` sees it.
pub fn keyed_sql() -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.did = ?1 AND r.collection = '{GALLERY}'
           AND r.rkey IN (SELECT value FROM json_each(?2)) AND {} AND {}",
        shown("r"),
        sees("?1", "?3"),
    )
}

/// How many galleries `?1` has in its space, if the viewer `?2` sees it.
pub fn count_sql() -> String {
    format!(
        "SELECT count(*) FROM private_record r
         WHERE r.account = ?1 AND r.did = ?1 AND r.collection = '{GALLERY}' AND {} AND {}",
        shown("r"),
        sees("?1", "?2"),
    )
}

/// `?1`'s own records of `?2` in its space: its galleries' items, photos
/// and EXIF.
pub fn own_sql() -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.did = ?1 AND r.collection = ?2 AND {}",
        shown("r")
    )
}

/// The records of `?3` in `?1`'s space of any of `?2`: favorites or
/// comments of its records.
pub fn reactions_sql() -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.subject IN (SELECT value FROM json_each(?2))
           AND r.collection = ?3 AND {}",
        shown("r")
    )
}

/// The accounts but `?1` whose spaces `?1` sees, that it did not mute.
pub fn seen_sql() -> String {
    format!(
        "SELECT m.account FROM private_member m
         WHERE m.did = ?1 AND m.account <> ?1 AND {} AND {}",
        sees("m.account", "?1"),
        unmuted("m.account", "?1"),
    )
}

/// The favorites in `?1`'s space of `?2`, if the viewer `?3` sees it, by
/// accounts neither blocking nor blocked by them: a page, the latest
/// first, past `(?4, ?5)`, `?6` of them; and how many accounts.
pub fn favorites_sql() -> (String, String) {
    let filter = format!(
        "r.account = ?1 AND r.subject = ?2 AND r.collection = '{FAVORITE}' AND {} AND {} AND {}",
        shown("r"),
        sees("?1", "?3"),
        unblocked("r.did", "?3"),
    );
    let uri = record_uri("r");
    let rows = format!(
        "SELECT r.did, r.created_at, {uri} FROM private_record r WHERE {filter}
           AND (r.created_at, {uri}) < (?4, ?5) ORDER BY r.created_at DESC, {uri} DESC LIMIT ?6"
    );
    let count = format!("SELECT count(DISTINCT r.did) FROM private_record r WHERE {filter}");
    (rows, count)
}

/// The comments in `?1`'s space on `?2`, if the viewer `?3` sees it, by
/// accounts neither blocking nor blocked by them, not answering one since
/// deleted: a page, the oldest first, past `(?4, ?5)`, `?6` of them; and
/// how many.
pub fn thread_sql() -> (String, String) {
    let filter = format!(
        "r.account = ?1 AND r.subject = ?2 AND r.collection = '{COMMENT}' AND {} AND {} AND {}
         AND (json_extract(r.value, '$.replyTo') IS NULL OR EXISTS (SELECT 1 FROM private_record p
           WHERE p.account = ?1 AND p.subject = ?2 AND p.collection = '{COMMENT}'
             AND {} = json_extract(r.value, '$.replyTo')))",
        shown("r"),
        sees("?1", "?3"),
        unblocked("r.did", "?3"),
        record_uri("p"),
    );
    let uri = record_uri("r");
    let rows = format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r WHERE {filter}
           AND (r.created_at, {uri}) > (?4, ?5) ORDER BY r.created_at, {uri} LIMIT ?6"
    );
    let count = format!("SELECT count(*) FROM private_record r WHERE {filter}");
    (rows, count)
}

/// The account whose private gallery `uri` names, and its key: an
/// `at:space/` URI of a gallery of the account's own in its space.
pub fn gallery_of(uri: &str) -> Option<(String, String)> {
    let at = SpaceRecordUri::parse(uri).ok()?;
    let ours = at.space.kind == KIND && at.space.skey == KEY;
    let own = at.author == at.space.authority && at.collection == GALLERY;
    (ours && own).then_some((at.author, at.rkey))
}

/// A page of `account`'s galleries in its space for the viewer, past the
/// cursor of `p`, as found for a page ([`drawn`]): none where they do not
/// see it.
pub(super) fn page(
    r: &Reader,
    p: &Params,
    account: &str,
) -> Result<Vec<(String, String, Found)>, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let bound = params![account, at, after, over, r.viewer];
    let rows = pooled_rows(r, &galleries_sql(), bound)?;
    let space = space_of(account);
    Ok(rows
        .into_iter()
        .map(|row| {
            let uri = grain::space::record(&space, &row.did, GALLERY, &row.rkey);
            (row.created_at.clone(), uri, Found::Private(row))
        })
        .collect())
}

/// Actor Galleries of `did`, a person, to a viewer other than themselves:
/// its public galleries ([`super::feed::actor_sql`]) and, where they see
/// its space, those in it, the latest first.
pub fn actor(r: &Reader, p: &Params, did: &str) -> Result<Value, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let bound = params![r.viewer, at, after, over, did];
    let public: Vec<(String, String, String)> = r.all(&super::feed::actor_sql(), bound)?;
    let mut found = found_public(public);
    found.extend(page(r, p, did)?);
    drawn(r, p, found, None)
}

/// Following: the galleries of the accounts the viewer follows
/// ([`super::feed::following_sql`]) and those in the spaces of the private
/// accounts they see, that they did not mute, the latest first.
pub fn following(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let bound = params![viewer, at, after, over];
    let public: Vec<(String, String, String)> = r.all(&super::feed::following_sql(), bound)?;
    let mut found = found_public(public);
    let seen: Vec<(String,)> = r.all(&seen_sql(), [viewer])?;
    for (account,) in seen {
        found.extend(page(r, p, &account)?);
    }
    drawn(r, p, found, None)
}

/// `social.grain.gallery.getFavorites` of a gallery in a private account's
/// space, `account`'s: who favorited it, to those who see the space; none
/// to anyone else.
pub fn favorites(r: &Reader, p: &Params, account: &str, uri: &str) -> Result<Value, Failure> {
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let (rows_sql, count_sql) = favorites_sql();
    let over = (limit + 1) as i64;
    let bound = params![account, uri, r.viewer, at, after, over];
    let rows: Vec<(String, String, String)> = r.all(&rows_sql, bound)?;
    let total: i64 =
        r.db.query_row(&count_sql, params![account, uri, r.viewer], |row| {
            row.get(0)
        })?;
    let (rows, cursor) = paged(rows, limit, |(_, at, uri)| (at.as_str(), uri.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _, _)| did.as_str()).collect();
    let mut answer = json!({"totalCount": total, "items": graph::accounts(r, &dids)?});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// `social.grain.comment.getThread` of a gallery in a private account's
/// space, `account`'s: its comments, the oldest first, to those who see
/// the space; none to anyone else.
pub fn thread(r: &Reader, p: &Params, account: &str, subject: &str) -> Result<Value, Failure> {
    let limit = p.limit();
    let (at, after) = p.after(true)?;
    let (rows_sql, count_sql) = thread_sql();
    let over = (limit + 1) as i64;
    let bound = params![account, subject, r.viewer, at, after, over];
    let rows = pooled_rows(r, &rows_sql, bound)?;
    let total: i64 =
        r.db.query_row(&count_sql, params![account, subject, r.viewer], |row| {
            row.get(0)
        })?;
    let mut s = private_space(account);
    let rows: Vec<(Pooled, String)> = rows
        .into_iter()
        .map(|c| {
            let uri = s.uri(&c.did, COMMENT, &c.rkey);
            (c, uri)
        })
        .collect();
    let (rows, cursor) = paged(rows, limit, |(c, uri)| {
        (c.created_at.as_str(), uri.as_str())
    });
    let uris: Vec<&str> = rows.iter().map(|(_, uri)| uri.as_str()).collect();
    if rows.iter().any(|(c, _)| c.value["focus"].is_string()) {
        s.photos = pooled_rows(r, &own_sql(), params![account, PHOTO])?;
    }
    let mut dids: Vec<&str> = rows.iter().map(|(c, _)| c.did.as_str()).collect();
    dids.sort_unstable();
    dids.dedup();
    let authors = r.profiles(&dids)?;
    let muted =
        "SELECT subject FROM mute WHERE did = ?1 AND subject IN (SELECT value FROM json_each(?2))";
    let muted: Vec<(String,)> = r.all(muted, params![r.viewer, list(&dids)])?;
    let muted: HashSet<String> = muted.into_iter().map(|(m,)| m).collect();
    let favorites = pooled_rows(r, &reactions_sql(), params![account, list(&uris), FAVORITE])?;
    let comments: Vec<Value> = rows
        .iter()
        .map(|(c, uri)| {
            let v = &c.value;
            let mut view = json!({
                "uri": uri,
                "cid": c.cid,
                "author": authors[&c.did],
                "text": v["text"],
                "createdAt": v["createdAt"].as_str().unwrap_or(&c.created_at),
                "space": s.space,
            });
            let favs = favorites
                .iter()
                .filter(|f| f.value["subject"] == uri.as_str());
            let mut faved: Vec<&str> = favs.clone().map(|f| f.did.as_str()).collect();
            faved.sort_unstable();
            faved.dedup();
            view["favCount"] = faved.len().into();
            put(&mut view, "facets", v.get("facets").cloned());
            put(&mut view, "replyTo", v["replyTo"].as_str());
            let focus = v["focus"].as_str().and_then(|f| r.private_photo(&s, f));
            put(&mut view, "focus", focus);
            let mine = r.viewer.and_then(|me| favs.clone().find(|f| f.did == me));
            let fav = mine.map(|f| json!({"fav": s.uri(&f.did, FAVORITE, &f.rkey)}));
            put(&mut view, "viewer", fav);
            put(&mut view, "muted", muted.contains(&c.did).then_some(true));
            view
        })
        .collect();
    let mut answer = json!({"comments": comments, "totalCount": total, "space": s.space});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The space of `account`, a private account, as galleries in it are
/// drawn ([`Reader::spaced_galleries`]), with none of its records yet.
fn private_space(account: &str) -> Spaced {
    let space = space_of(account);
    Spaced {
        items: Vec::new(),
        photos: Vec::new(),
        exifs: Vec::new(),
        favorites: Vec::new(),
        comments: Vec::new(),
        authority: account.to_string(),
        kind: "private",
        space: space.to_string(),
        named: Some(space),
    }
}

impl Reader<'_> {
    /// What `account`'s galleries in its space keyed by `rkeys` are drawn
    /// from ([`Reader::spaced_galleries`]): its items, photos and EXIF
    /// there, and the favorites and comments of those galleries.
    fn private_spaced(&self, account: &str, rkeys: &[&str]) -> rusqlite::Result<Spaced> {
        let mut s = private_space(account);
        let uris: Vec<String> = rkeys.iter().map(|k| s.uri(account, GALLERY, k)).collect();
        let own = |collection: &str| pooled_rows(self, &own_sql(), params![account, collection]);
        let of = |collection: &str| {
            let bound = params![account, list(&uris), collection];
            pooled_rows(self, &reactions_sql(), bound)
        };
        s.items = own(ITEM)?;
        s.photos = own(PHOTO)?;
        s.exifs = own(EXIF)?;
        s.favorites = of(FAVORITE)?;
        s.comments = of(COMMENT)?;
        Ok(s)
    }

    /// `rows`, galleries in `account`'s space, as `galleryView`s, each
    /// with its space: the caller has found the viewer sees it.
    pub(super) fn private_galleries(
        &self,
        account: &str,
        rows: Vec<Pooled>,
    ) -> rusqlite::Result<Vec<Value>> {
        let rkeys: Vec<&str> = rows.iter().map(|g| g.rkey.as_str()).collect();
        let s = self.private_spaced(account, &rkeys)?;
        self.spaced_galleries(&rows, &s)
    }

    /// The galleries in private accounts' spaces `uris` name, by their
    /// `at:space/` URIs, as `galleryView`s in that order: those the viewer
    /// sees, the rest left out.
    pub fn private_galleries_at(&self, uris: &[&str]) -> rusqlite::Result<Vec<Value>> {
        let mut by: HashMap<String, Vec<String>> = HashMap::new();
        for (account, rkey) in uris.iter().filter_map(|u| gallery_of(u)) {
            by.entry(account).or_default().push(rkey);
        }
        let mut views: HashMap<String, Value> = HashMap::new();
        for (account, rkeys) in by {
            let bound = params![account, list(&rkeys), self.viewer];
            let rows = pooled_rows(self, &keyed_sql(), bound)?;
            for view in self.private_galleries(&account, rows)? {
                let uri = view["uri"].as_str().unwrap_or_default().to_string();
                views.insert(uri, view);
            }
        }
        Ok(uris.iter().filter_map(|u| views.remove(*u)).collect())
    }

    /// The photo `uri` names in the space `s` says, as a `photoView`, if
    /// it is one of the account's there.
    fn private_photo(&self, s: &Spaced, uri: &str) -> Option<Value> {
        let at = SpaceRecordUri::parse(uri).ok()?;
        let photo = s
            .photos
            .iter()
            .find(|p| at.collection == PHOTO && p.did == at.author && p.rkey == at.rkey)?;
        self.spaced_photo(s, photo, None, None)
    }

    /// On `view`, the `profileViewDetailed` of `did`: that it is private,
    /// where it is ([`crate::index::private::private`]); its galleries in
    /// its space counted in its `galleryCount`, where the viewer sees it;
    /// and, in `stand`, the viewer's state, that their follow of it is a
    /// request, where it is not approved.
    pub fn put_private(
        &self,
        view: &mut Value,
        stand: &mut Map<String, Value>,
        did: &str,
    ) -> rusqlite::Result<()> {
        let sql = format!("SELECT {}", crate::index::private::private("?1"));
        let private: bool = self.db.query_row(&sql, [did], |row| row.get(0))?;
        if !private {
            return Ok(());
        }
        view["visibility"] = "followers".into();
        let counted = |row: &rusqlite::Row| row.get::<_, i64>(0);
        let hidden: i64 = self
            .db
            .query_row(&count_sql(), params![did, self.viewer], counted)?;
        let shown = view["galleryCount"].as_i64().unwrap_or_default();
        view["galleryCount"] = (shown + hidden).into();
        let sees = format!("SELECT {}", sees("?1", "?2"));
        let approved: bool = self
            .db
            .query_row(&sees, params![did, self.viewer], |row| row.get(0))?;
        if stand.contains_key("following") && !approved {
            stand.insert("followRequested".into(), true.into());
        }
        Ok(())
    }
}

/// The queries private accounts' reads run, for their plans to be checked.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    let (favorites, favorites_count) = favorites_sql();
    let (thread, thread_count) = thread_sql();
    vec![
        galleries_sql(),
        keyed_sql(),
        count_sql(),
        own_sql(),
        reactions_sql(),
        seen_sql(),
        favorites,
        favorites_count,
        thread,
        thread_count,
        format!("SELECT {}", sees("?1", "?2")),
        format!("SELECT {}", crate::index::private::private("?1")),
    ]
}
