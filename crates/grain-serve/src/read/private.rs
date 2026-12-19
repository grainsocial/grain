//! Private accounts' spaces as Grain shows them, docs/private.md's "What
//! Grain shows of it": each read of `private_record` holds where the
//! viewer sees the account's space ([`sees`]) and the record shows
//! ([`shown`]), so the account and the followers it approved see it, and
//! no one else.
//!
//! - its galleries, by their `at:space/` URIs, each with its space, their
//!   pictures at URLs signed for a while, as a members-only pool's are
//!   ([`Reader::private_galleries`]), on its profile and, merged and paged
//!   with the public ones by one cursor, in every feed: each feed takes
//!   its own [`Selection`] of them, of each account whose space the viewer
//!   sees ([`merged`]), and For You ranks them by their favorites in the
//!   space as it ranks public ones by theirs ([`seeds`], [`colikers`],
//!   [`paths`], [`likes`], [`reached`], [`cold`]);
//! - a gallery page, who favorited it ([`favorites`]) and its comments
//!   ([`thread`]), which a story's are too, in its space or in a close
//!   friends' ([`threaded`]);
//! - on its profile, that it is private, and to a viewer following it but
//!   not approved, that their follow is a request ([`Reader::put_private`]).

use super::group::{Found, Pooled, Spaced, drawn, found_public, pooled_rows};
use super::moderation::{unblocked, unmuted};
use super::views::put;
use super::{Params, Reader, camera, graph, list, page as paged};
use crate::index::private::{record_uri, sees, shown};
use crate::private::{KEY, KIND, Kind};
use crate::xrpc::Failure;
use atproto::space::SpaceRecordUri;
use rusqlite::params;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

const GALLERY: &str = "social.grain.gallery";
const ITEM: &str = "social.grain.gallery.item";
const PHOTO: &str = "social.grain.photo";
const EXIF: &str = "social.grain.photo.exif";
const FAVORITE: &str = "social.grain.favorite";
const COMMENT: &str = "social.grain.comment";
const STORY: &str = "social.grain.story";

/// A page of `?1`'s galleries in its space where `filter` holds, if the
/// viewer `?5` sees it, the latest first, past `(?2, ?3)` by when made and
/// URI, `?4` of them; `filter`'s own parameters from `?6`.
pub fn selected_sql(filter: &str) -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.collection = '{GALLERY}' AND r.did = ?1
           AND (r.created_at, {uri}) < (?2, ?3) AND {filter} AND {shown} AND {sees}
         ORDER BY r.created_at DESC, r.rkey DESC LIMIT ?4",
        uri = record_uri("r"),
        shown = shown("r"),
        sees = sees("?1", "?5"),
    )
}

/// Which of a private account's galleries a feed takes beside its public
/// ones: SQL holding where `r`, a gallery of the account's in
/// `private_record`, is in the feed, with its parameters from `?6`
/// ([`selected_sql`]).
#[derive(Clone)]
pub struct Selection {
    pub filter: String,
    pub own: Vec<Sql>,
}

/// [`Selection::genre`]'s: one of the hashtags `?6` in the gallery's
/// description, matched as `gallery_genre`'s triggers match a public
/// gallery's (index/schema.rs, V29).
pub const GENRE_FILTER: &str = "EXISTS (SELECT 1 FROM json_each(?6) t
  WHERE lower(json_extract(r.value, '$.description')) || ' ' GLOB '*#' || t.value || '[^a-z0-9_]*')";

/// The hashtags `genre_tag` names for the genre `?1`: of the few dozen
/// the schema alone writes.
const GENRE_TAGS_SQL: &str = "SELECT tag FROM genre_tag WHERE genre = ?1";

/// [`Selection::tagged`]'s: `?6` in the gallery's description, or in a
/// comment on it in the space that shows, as Hashtag's public galleries.
pub fn tagged_filter() -> String {
    format!(
        "(json_extract(r.value, '$.description') LIKE ?6
          OR EXISTS (SELECT 1 FROM private_record c WHERE c.account = r.account
            AND c.subject = {uri} AND c.collection = '{COMMENT}'
            AND json_extract(c.value, '$.text') LIKE ?6 AND {shown}))",
        uri = record_uri("r"),
        shown = shown("c"),
    )
}

/// [`Selection::keyed`]'s: the gallery keyed by one of `?6`.
pub const KEYED_FILTER: &str = "r.rkey IN (SELECT value FROM json_each(?6))";

impl Selection {
    /// Every gallery: Following's, Recent's and the profile's.
    pub fn all() -> Selection {
        Selection {
            filter: "1".into(),
            own: Vec::new(),
        }
    }

    /// The galleries in the genre `genre` by their hashtags, those
    /// `genre_tag` names for it ([`GENRE_FILTER`]). The `genre` classifier
    /// never scores a private gallery's photos: Clef reads a photo at its
    /// public CDN URL, which a private one has none of.
    pub fn genre(r: &Reader, genre: &str) -> rusqlite::Result<Selection> {
        let tags: Vec<(String,)> = r.all(GENRE_TAGS_SQL, [genre])?;
        let tags: Vec<String> = tags.into_iter().map(|(t,)| t).collect();
        Ok(Selection {
            filter: GENRE_FILTER.into(),
            own: vec![Sql::Text(list(&tags))],
        })
    }

    /// The galleries holding `like`, a `LIKE` pattern ([`tagged_filter`]).
    pub fn tagged(like: String) -> Selection {
        Selection {
            filter: tagged_filter(),
            own: vec![Sql::Text(like)],
        }
    }

    /// The galleries keyed by one of `rkeys`.
    pub fn keyed<S: AsRef<str>>(rkeys: &[S]) -> Selection {
        Selection {
            filter: KEYED_FILTER.into(),
            own: vec![Sql::Text(list(rkeys))],
        }
    }

    /// This selection, of every account ([`merged`]).
    pub fn each(self) -> impl Fn(&str) -> rusqlite::Result<Option<Selection>> {
        move |_| Ok(Some(self.clone()))
    }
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

/// How many galleries `?1` has in its space that show, whoever asks: a
/// private account's count is said to anyone, as `getProfile` asks it of
/// an account it found private.
pub fn count_sql() -> String {
    format!(
        "SELECT count(*) FROM private_record r
         WHERE r.account = ?1 AND r.did = ?1 AND r.collection = '{GALLERY}' AND {}",
        shown("r"),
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

/// The records of `?3` in `?1`'s space of `kind` of any of `?2`:
/// favorites or comments of its records.
pub fn reactions_sql(kind: Kind) -> String {
    format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM {}_record r
         WHERE r.account = ?1 AND r.subject IN (SELECT value FROM json_each(?2))
           AND r.collection = ?3 AND {}",
        kind.name(),
        kind.shown("r")
    )
}

/// The accounts whose spaces `?1` sees, that it did not mute: those but
/// `?1`, and `?1`'s own too where `mine`.
pub fn seen_sql(mine: bool) -> String {
    let others = if mine { "" } else { "AND m.account <> ?1" };
    format!(
        "SELECT m.account FROM private_member m
         WHERE m.did = ?1 {others} AND {} AND {}",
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

/// The comments in `?1`'s space of `kind` on `?2`, if the viewer `?3` sees
/// it, by accounts neither blocking nor blocked by them, not answering one
/// since deleted: a page, the oldest first, past `(?4, ?5)`, `?6` of them;
/// and how many.
pub fn thread_sql(kind: Kind) -> (String, String) {
    let t = kind.name();
    let filter = format!(
        "r.account = ?1 AND r.subject = ?2 AND r.collection = '{COMMENT}' AND {} AND {} AND {}
         AND (json_extract(r.value, '$.replyTo') IS NULL OR EXISTS (SELECT 1 FROM {t}_record p
           WHERE p.account = ?1 AND p.subject = ?2 AND p.collection = '{COMMENT}'
             AND {} = json_extract(r.value, '$.replyTo')))",
        kind.shown("r"),
        kind.sees("?1", "?3"),
        unblocked("r.did", "?3"),
        kind.record_uri("p"),
    );
    let uri = kind.record_uri("r");
    let rows = format!(
        "SELECT r.did, r.rkey, r.cid, r.value, r.created_at FROM {t}_record r WHERE {filter}
           AND (r.created_at, {uri}) > (?4, ?5) ORDER BY r.created_at, {uri} LIMIT ?6"
    );
    let count = format!("SELECT count(*) FROM {t}_record r WHERE {filter}");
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

/// The kind and account of the space whose record `uri`, by its
/// `at:space/` URI, has its comments there: a gallery or a story of a
/// private account's own in its space, or a story of an account's own in
/// its close friends'. None for any other.
pub fn threaded(uri: &str) -> Option<(Kind, String)> {
    let at = SpaceRecordUri::parse(uri).ok()?;
    let kind = Kind::of(&at.space)?;
    let own = at.author == at.space.authority && kind.own().contains(&at.collection.as_str());
    let subject = [GALLERY, STORY].contains(&at.collection.as_str());
    (own && subject).then_some((kind, at.author))
}

/// A page of `account`'s galleries in its space that `select` takes, for
/// the viewer, past the cursor of `p`, as found for a page ([`drawn`]):
/// none where they do not see it.
pub(super) fn page(
    r: &Reader,
    p: &Params,
    account: &str,
    select: &Selection,
) -> Result<Vec<(String, String, Found)>, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let mut bound = vec![
        Sql::Text(account.into()),
        Sql::Text(at),
        Sql::Text(after),
        Sql::Integer(over),
        r.viewer.map_or(Sql::Null, |v| Sql::Text(v.into())),
    ];
    bound.extend(select.own.iter().cloned());
    let sql = selected_sql(&select.filter);
    let rows = pooled_rows(r, &sql, rusqlite::params_from_iter(bound))?;
    let space = Kind::Private.space(account);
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
    found.extend(page(r, p, did, &Selection::all())?);
    drawn(r, p, found, None)
}

/// A page of a feed, the latest first, by one cursor across both:
/// `public`, its public galleries (a [`super::feed::chronological`]
/// page), and of each private account whose space the viewer sees and
/// that they did not mute, their own among them, the galleries there
/// `select` takes of it, where it takes any; none signed out, so that a
/// page to no one is its public galleries alone.
pub(super) fn merged(
    r: &Reader,
    p: &Params,
    public: Vec<(String, String, String)>,
    select: impl Fn(&str) -> rusqlite::Result<Option<Selection>>,
) -> Result<Value, Failure> {
    let mut found = found_public(public);
    if let Some(viewer) = r.viewer {
        let seen: Vec<(String,)> = r.all(&seen_sql(true), [viewer])?;
        for (account,) in seen {
            if let Some(selection) = select(&account)? {
                found.extend(page(r, p, &account, &selection)?);
            }
        }
    }
    drawn(r, p, found, None)
}

/// The Camera feed's [`Selection`] of `account`'s galleries: those with a
/// photo whose EXIF there names the camera `camera`, by its cleaned name
/// ([`camera::clean`]), as a public gallery's names it; none where none
/// does. Read from the account's items and EXIF whole, as drawing its
/// galleries reads them ([`Reader::private_galleries`]).
pub(super) fn shot_with(
    r: &Reader,
    account: &str,
    camera: &str,
) -> rusqlite::Result<Option<Selection>> {
    let own = |collection: &str| pooled_rows(r, &own_sql(), params![account, collection]);
    let named = |v: &Value| {
        let (make, model) = (v["make"].as_str()?, v["model"].as_str()?);
        Some(camera::clean(&format!("{make} {model}")))
    };
    let photos: HashSet<String> = own(EXIF)?
        .into_iter()
        .filter(|e| named(&e.value).as_deref() == Some(camera))
        .filter_map(|e| e.value["photo"].as_str().map(str::to_string))
        .collect();
    if photos.is_empty() {
        return Ok(None);
    }
    let mut rkeys: Vec<String> = own(ITEM)?
        .into_iter()
        .filter(|i| i.value["item"].as_str().is_some_and(|p| photos.contains(p)))
        .filter_map(|i| i.value["gallery"].as_str().and_then(gallery_of))
        .filter(|(of, _)| of == account)
        .map(|(_, rkey)| rkey)
        .collect();
    rkeys.sort_unstable();
    rkeys.dedup();
    Ok((!rkeys.is_empty()).then(|| Selection::keyed(&rkeys)))
}

/// The viewer `?1`'s favorites in the spaces they see, the latest first,
/// `?2` of them: each its subject and when, as a Julian day.
pub fn seeds_sql() -> String {
    format!(
        "SELECT r.subject, julianday(r.created_at) FROM private_record r
         WHERE r.did = ?1 AND r.collection = '{FAVORITE}' AND {} AND {}
         ORDER BY r.created_at DESC LIMIT ?2",
        shown("r"),
        sees("r.account", "?1"),
    )
}

/// Who but `?3` favorited any of `?2` in `?1`'s space, and when, as a
/// Julian day, the latest first.
pub fn colikers_sql() -> String {
    format!(
        "SELECT r.did, r.subject, julianday(r.created_at) FROM private_record r
         WHERE r.account = ?1 AND r.subject IN (SELECT value FROM json_each(?2))
           AND r.collection = '{FAVORITE}' AND r.did <> ?3 AND {}
         ORDER BY r.created_at DESC",
        shown("r"),
    )
}

/// Each favorite of the co-favoriters `?1` in the spaces the viewer `?3`
/// sees, other than of the seeds `?2`: who made it, of what, when, and
/// its URI.
pub fn paths_sql() -> String {
    format!(
        "SELECT r.did, r.subject, r.created_at, {} FROM private_record r
         WHERE r.did IN (SELECT value FROM json_each(?1)) AND r.collection = '{FAVORITE}'
           AND r.subject NOT IN (SELECT value FROM json_each(?2)) AND {} AND {}",
        record_uri("r"),
        shown("r"),
        sees("r.account", "?3"),
    )
}

/// How many favorites each of `?1` holds in the spaces the viewer `?2`
/// sees.
pub fn likes_sql() -> String {
    format!(
        "SELECT r.did, count(*) FROM private_record r
         WHERE r.did IN (SELECT value FROM json_each(?1)) AND r.collection = '{FAVORITE}'
           AND {} AND {}
         GROUP BY r.did",
        shown("r"),
        sees("r.account", "?2"),
    )
}

/// SQL of how many favorited `r`, a gallery's row of `private_record`, in
/// its space.
fn favorited(r: &str) -> String {
    format!(
        "(SELECT count(*) FROM private_record f WHERE f.account = {r}.account
           AND f.subject = {} AND f.collection = '{FAVORITE}' AND {})",
        record_uri(r),
        shown("f"),
    )
}

/// Which of `?1`'s galleries keyed by one of `?2` in its space the viewer
/// `?3` sees, not muting it: each its URI, how many hours old it is, how
/// many favorited it and who posted it.
pub fn reached_sql() -> String {
    format!(
        "SELECT {}, (julianday('now') - julianday(r.created_at)) * 24, {}, r.did
         FROM private_record r
         WHERE r.account = ?1 AND r.did = ?1 AND r.collection = '{GALLERY}'
           AND r.rkey IN (SELECT value FROM json_each(?2)) AND {} AND {} AND {}",
        record_uri("r"),
        favorited("r"),
        shown("r"),
        sees("?1", "?3"),
        unmuted("?1", "?3"),
    )
}

/// `?1`'s galleries in its space made since `?2`, if the viewer `?3` sees
/// it: each its URI, how many times they saw it before `?4`, its score
/// ([`super::foryou::cold_score`]), and when it was made.
pub fn cold_sql() -> String {
    format!(
        "SELECT {}, ({}), {}, r.created_at FROM private_record r
         WHERE r.account = ?1 AND r.collection = '{GALLERY}' AND r.did = ?1
           AND r.created_at > ?2 AND {} AND {}",
        record_uri("r"),
        super::foryou::sighted(&record_uri("r"), "?3", "?4"),
        super::foryou::cold_score(&favorited("r"), "r.created_at"),
        shown("r"),
        sees("?1", "?3"),
    )
}

/// The private account whose space the record `uri` names is in.
fn account_of(uri: &str) -> Option<String> {
    let at = SpaceRecordUri::parse(uri).ok()?;
    (at.space.kind == KIND && at.space.skey == KEY).then_some(at.space.authority)
}

/// `uris`, records in private accounts' spaces, by account, in its order.
fn by_account<'a>(uris: &[&'a str]) -> BTreeMap<String, Vec<&'a str>> {
    let mut by: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for uri in uris {
        if let Some(account) = account_of(uri) {
            by.entry(account).or_default().push(uri);
        }
    }
    by
}

/// For You's seeds in spaces: the viewer's latest `n` favorites in the
/// spaces they see, each its subject and when, as a Julian day.
pub(super) fn seeds(
    r: &Reader,
    viewer: &str,
    n: i64,
) -> rusqlite::Result<Vec<(String, Option<f64>)>> {
    r.all(&seeds_sql(), params![viewer, n])
}

/// Who but the viewer favorited the subjects `subjects` in private
/// accounts' spaces: each who, of what, and when, as a Julian day, the
/// latest first in each space.
pub(super) fn colikers(
    r: &Reader,
    viewer: &str,
    subjects: &[&str],
) -> rusqlite::Result<Vec<(String, String, Option<f64>)>> {
    let mut rows = Vec::new();
    for (account, of) in by_account(subjects) {
        rows.extend(r.all(&colikers_sql(), params![account, list(&of), viewer])?);
    }
    Ok(rows)
}

/// Each favorite of `colikers` in the spaces the viewer sees, other than
/// of `seeds`: who made it, of what, when, and its URI.
pub(super) fn paths(
    r: &Reader,
    viewer: &str,
    colikers: &[&str],
    seeds: &[&str],
) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    r.all(&paths_sql(), params![list(colikers), list(seeds), viewer])
}

/// How many favorites each of `colikers` holds in the spaces the viewer
/// sees.
pub(super) fn likes(
    r: &Reader,
    viewer: &str,
    colikers: &[&str],
) -> rusqlite::Result<Vec<(String, i64)>> {
    r.all(&likes_sql(), params![list(colikers), viewer])
}

/// Which of `uris`, galleries in private accounts' spaces, the viewer may
/// see and did not post, as For You holds a public gallery to
/// ([`super::foryou::shown_sql`]): each with how many hours old it is, how
/// many favorited it in its space and who posted it.
pub(super) fn reached(
    r: &Reader,
    viewer: &str,
    uris: &[&str],
) -> rusqlite::Result<Vec<super::foryou::Shown>> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (account, rkey) in uris.iter().filter_map(|u| gallery_of(u)) {
        if account != viewer {
            by.entry(account).or_default().push(rkey);
        }
    }
    let mut rows = Vec::new();
    for (account, rkeys) in by {
        rows.extend(r.all(&reached_sql(), params![account, list(&rkeys), viewer])?);
    }
    Ok(rows)
}

/// For You's cold start in spaces: the galleries made since `since` in
/// the spaces of the accounts but the viewer's own that they see and did
/// not mute, each with how many times the viewer saw it before `before`,
/// its score by how many favorited it there, and when it was made.
pub(super) fn cold(
    r: &Reader,
    viewer: &str,
    since: &str,
    before: &str,
) -> rusqlite::Result<Vec<super::foryou::Cold>> {
    let seen: Vec<(String,)> = r.all(&seen_sql(false), [viewer])?;
    let mut rows = Vec::new();
    for (account,) in seen {
        rows.extend(r.all(&cold_sql(), params![account, since, viewer, before])?);
    }
    Ok(rows)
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

/// `social.grain.comment.getThread` of a gallery or story in a private
/// account's space, or of a story in a close friends' ([`threaded`]),
/// `account`'s of `kind`: its comments, the oldest first, to those who
/// see the space; none to anyone else. Each names its space as its kind
/// does ([`Kind::field`]), as the thread does, for a new one to be
/// written there.
pub fn thread(
    r: &Reader,
    p: &Params,
    kind: Kind,
    account: &str,
    subject: &str,
) -> Result<Value, Failure> {
    let limit = p.limit();
    let (at, after) = p.after(true)?;
    let (rows_sql, count_sql) = thread_sql(kind);
    let over = (limit + 1) as i64;
    let bound = params![account, subject, r.viewer, at, after, over];
    let rows = pooled_rows(r, &rows_sql, bound)?;
    let total: i64 =
        r.db.query_row(&count_sql, params![account, subject, r.viewer], |row| {
            row.get(0)
        })?;
    let mut s = spaced(kind, account);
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
    // A comment's photo is one of a private account's space: a close
    // friends' holds none.
    if kind == Kind::Private && rows.iter().any(|(c, _)| c.value["focus"].is_string()) {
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
    let reactions = reactions_sql(kind);
    let favorites = pooled_rows(r, &reactions, params![account, list(&uris), FAVORITE])?;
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
            });
            view[kind.field()] = s.space.as_str().into();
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
    let mut answer = json!({"comments": comments, "totalCount": total});
    answer[kind.field()] = s.space.as_str().into();
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The space of `account` of `kind`, as galleries in it are drawn
/// ([`Reader::spaced_galleries`]), with none of its records yet.
fn spaced(kind: Kind, account: &str) -> Spaced {
    let space = kind.space(account);
    Spaced {
        items: Vec::new(),
        photos: Vec::new(),
        exifs: Vec::new(),
        favorites: Vec::new(),
        comments: Vec::new(),
        authority: account.to_string(),
        kind: kind.name(),
        space: space.to_string(),
        named: Some(space),
    }
}

impl Reader<'_> {
    /// What `account`'s galleries in its space keyed by `rkeys` are drawn
    /// from ([`Reader::spaced_galleries`]): its items, photos and EXIF
    /// there, and the favorites and comments of those galleries.
    fn private_spaced(&self, account: &str, rkeys: &[&str]) -> rusqlite::Result<Spaced> {
        let mut s = spaced(Kind::Private, account);
        let uris: Vec<String> = rkeys.iter().map(|k| s.uri(account, GALLERY, k)).collect();
        let own = |collection: &str| pooled_rows(self, &own_sql(), params![account, collection]);
        let of = |collection: &str| {
            let bound = params![account, list(&uris), collection];
            pooled_rows(self, &reactions_sql(Kind::Private), bound)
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

    /// The galleries `uris` name, public ([`Reader::galleries_at`]) or in
    /// private accounts' spaces ([`Reader::private_galleries_at`]), as
    /// `galleryView`s in that order, those the viewer may not see left
    /// out.
    pub fn galleries_anywhere_at(&self, uris: &[&str]) -> rusqlite::Result<Vec<Value>> {
        let (private, public): (Vec<&str>, Vec<&str>) =
            uris.iter().partition(|u| gallery_of(u).is_some());
        let mut views: HashMap<String, Value> = HashMap::new();
        let drawn = self.galleries_at(&public)?.into_iter();
        for view in drawn.chain(self.private_galleries_at(&private)?) {
            let uri = view["uri"].as_str().unwrap_or_default().to_string();
            views.insert(uri, view);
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
    /// its space counted in its `galleryCount`, to anyone, as Instagram
    /// counts a private account's posts; and, in `stand`, the viewer's
    /// state, that their follow of it is a request, where it is not
    /// approved.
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
        let hidden: i64 = self.db.query_row(&count_sql(), [did], counted)?;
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
    let (thread, thread_count) = thread_sql(Kind::Private);
    let (friends_thread, friends_thread_count) = thread_sql(Kind::CloseFriends);
    vec![
        selected_sql("1"),
        selected_sql(GENRE_FILTER),
        selected_sql(&tagged_filter()),
        selected_sql(KEYED_FILTER),
        selected_sql(&super::location::by_name("Paris, FR", &super::location::PRIVATE).0),
        selected_sql(&super::location::cell_filter(&super::location::PRIVATE)),
        keyed_sql(),
        count_sql(),
        own_sql(),
        reactions_sql(Kind::Private),
        reactions_sql(Kind::CloseFriends),
        friends_thread,
        friends_thread_count,
        seen_sql(false),
        seen_sql(true),
        seeds_sql(),
        colikers_sql(),
        paths_sql(),
        likes_sql(),
        reached_sql(),
        cold_sql(),
        favorites,
        favorites_count,
        thread,
        thread_count,
        format!("SELECT {}", sees("?1", "?2")),
        format!("SELECT {}", crate::index::private::private("?1")),
    ]
}
