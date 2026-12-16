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
//! commit cannot hold is refused rather than split. A gallery of the
//! account's in a group's members-only pool, not in its repo, is planned
//! there ([`space_going`]): the same records of the account's in the pool,
//! as the deletes of one `com.atproto.space.applyWrites` in that space,
//! which the answer names. So is one in its private account's space,
//! named by its `at:space/` URI ([`crate::private`]).

use crate::read::{Params, Reader};
use crate::xrpc::Failure;
use atproto::space::SpaceRecordUri;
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

/// The collections of an account's records in a pool that may go with a
/// gallery there, as [`GOING_SQL`] takes them in its repo.
pub(crate) const POOL_MINE_SQL: &str = "SELECT collection, rkey, value FROM pool_record
  WHERE group_did = ?1 AND did = ?2 AND collection IN ('social.grain.photo.exif',
    'social.grain.gallery.item', 'social.grain.photo', 'social.grain.favorite',
    'social.grain.comment', 'social.grain.gallery')";

/// `did`'s records in `group`'s members-only pool of the collections
/// [`POOL_MINE_SQL`] names: each its collection, key and value.
fn pool_mine(
    db: &Connection,
    group: &str,
    did: &str,
) -> rusqlite::Result<Vec<(String, String, Value)>> {
    let mut stmt = db.prepare_cached(POOL_MINE_SQL)?;
    let rows = stmt.query_map(params![group, did], |r| {
        let value: String = r.get(2)?;
        let value: Value = serde_json::from_str(&value).unwrap_or_default();
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, value))
    })?;
    rows.collect()
}

/// Of `mine`, `did`'s records in a space, those that go with its gallery
/// `rkey` there, as [`going`] finds them in its repo, each by its
/// collection and key, children first, the gallery last; none of the
/// gallery's where the space holds no such gallery of `did`'s.
pub fn space_going(
    mine: &[(String, String, Value)],
    did: &str,
    rkey: &str,
) -> Vec<(String, String)> {
    const GALLERY: &str = "social.grain.gallery";
    let of = |c: &'static str| {
        mine.iter()
            .filter(move |(collection, _, _)| collection == c)
    };
    let names = |v: &Value, field: &str, collection: &str, key: &str| {
        let uri = v[field].as_str().unwrap_or_default();
        crate::read::group::names(uri, did, collection, key)
    };
    let items: Vec<&(String, String, Value)> = of("social.grain.gallery.item")
        .filter(|(_, _, v)| names(v, "gallery", GALLERY, rkey))
        .collect();
    // The photos it places that no other of its galleries does.
    let placed = |photo: &str| {
        let elsewhere = of("social.grain.gallery.item").any(|(_, _, v)| {
            names(v, "item", "social.grain.photo", photo) && !names(v, "gallery", GALLERY, rkey)
        });
        items
            .iter()
            .any(|(_, _, v)| names(v, "item", "social.grain.photo", photo))
            && !elsewhere
    };
    let photos: Vec<&str> = of("social.grain.photo")
        .filter(|(_, k, _)| placed(k))
        .map(|(_, k, _)| k.as_str())
        .collect();
    let exif = of("social.grain.photo.exif").filter(|(_, _, v)| {
        photos
            .iter()
            .any(|p| names(v, "photo", "social.grain.photo", p))
    });
    let on = move |(_, _, v): &&(String, String, Value)| names(v, "subject", GALLERY, rkey);
    let said = of("social.grain.favorite")
        .filter(on)
        .chain(of("social.grain.comment").filter(on));
    let gallery = of(GALLERY).filter(|(_, k, _)| k == rkey);
    let mut going: Vec<(String, String)> = exif
        .chain(items.iter().copied())
        .map(|(c, k, _)| (c.clone(), k.clone()))
        .collect();
    going.extend(
        photos
            .iter()
            .map(|k| ("social.grain.photo".to_string(), k.to_string())),
    );
    going.extend(said.chain(gallery).map(|(c, k, _)| (c.clone(), k.clone())));
    going
}

/// The group whose members-only pool holds `?1`'s gallery `?2`.
pub(crate) const POOLED_IN_SQL: &str = "SELECT group_did FROM pool_record
  WHERE did = ?1 AND collection = 'social.grain.gallery' AND rkey = ?2 LIMIT 1";

/// `social.grain.gallery.getDeletionPlan`: the deletes of one
/// `applyWrites` that take the viewer's gallery `gallery` and what goes
/// with it, children first; at most [`MOST_WRITES`], as a
/// PDS takes in one commit. A gallery of theirs in a group's members-only
/// pool, not in their repo, or in their private account's space, named by
/// its `at:space/` URI, in that space, which the answer names
/// ([`space_going`]).
pub fn get_deletion_plan(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(did) = r.viewer else {
        return Err(Failure::authentication_required());
    };
    crate::viewer::unshared();
    let gallery = r.record_uri(p, "gallery")?;
    let not_found = || Failure::new(StatusCode::BAD_REQUEST, "NotFound", "Gallery not found");
    let (going, space) = match SpaceRecordUri::parse(&gallery) {
        Ok(at) => {
            let ours = crate::private::Kind::of(&at.space) == Some(crate::private::Kind::Private)
                && at.space.authority == did
                && at.author == did
                && at.collection == "social.grain.gallery";
            let mine = match ours {
                true => crate::index::private::mine(r.db, crate::private::Kind::Private, did, did)?,
                false => Vec::new(),
            };
            let held = mine
                .iter()
                .any(|(c, k, _)| *c == at.collection && *k == at.rkey);
            if !held {
                return Err(not_found());
            }
            (
                space_going(&mine, did, &at.rkey),
                Some(at.space.to_string()),
            )
        }
        Err(_) => {
            let in_repo = going(r.db, &gallery, did)?;
            match in_repo.last() == Some(&gallery) {
                true => {
                    let keyed = in_repo
                        .iter()
                        .filter_map(|uri| crate::index::record_uri(uri));
                    let keyed = keyed.map(|(_, c, k)| (c.to_string(), k.to_string()));
                    (keyed.collect(), None)
                }
                false => {
                    let mine = format!("at://{did}/social.grain.gallery/");
                    let rkey = gallery.strip_prefix(&mine).ok_or_else(not_found)?;
                    let pooled: Vec<(String,)> = r.all(POOLED_IN_SQL, [did, rkey])?;
                    let (group,) = pooled.into_iter().next().ok_or_else(not_found)?;
                    let going = space_going(&pool_mine(r.db, &group, did)?, did, rkey);
                    (going, Some(grain::space::pool(&group)))
                }
            }
        }
    };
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
        .map(|(collection, rkey)| json!({ "collection": collection, "rkey": rkey }))
        .collect();
    let mut plan = json!({ "writes": writes });
    if let Some(space) = space {
        plan["space"] = space.into();
    }
    Ok(plan)
}

/// The order an account's records in a pool go in when all its galleries
/// there do: what is said of a gallery, then what hangs off it, the
/// galleries last, so a run cut short leaves galleries with fewer photos,
/// never photos with no gallery.
const POOL_ORDER: [&str; 6] = [
    "social.grain.favorite",
    "social.grain.comment",
    "social.grain.photo.exif",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.gallery",
];

/// `social.grain.group.getPoolDeletionPlan`: the next deletes, at most
/// [`MOST_WRITES`] as one commit takes, of the viewer's galleries in the
/// members-only pool of `group`, with what hangs off them and what they
/// said of their own galleries there, in [`POOL_ORDER`], as the deletes
/// of one `com.atproto.space.applyWrites` in that pool, which it names;
/// none once nothing is left. What they said of others' galleries stays.
pub fn get_pool_deletion_plan(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(did) = r.viewer else {
        return Err(Failure::authentication_required());
    };
    crate::viewer::unshared();
    let group = p.required("group")?;
    let mine = pool_mine(r.db, group, did)?;
    let galleries: Vec<&str> = mine
        .iter()
        .filter(|(c, _, _)| c == "social.grain.gallery")
        .map(|(_, k, _)| k.as_str())
        .collect();
    // A favorite or comment goes where it is of one of their galleries.
    let of_mine = |v: &Value| {
        let subject = v["subject"].as_str().unwrap_or_default();
        let named = |k: &&str| crate::read::group::names(subject, did, "social.grain.gallery", k);
        galleries.iter().any(named)
    };
    let mut writes: Vec<Value> = Vec::new();
    for collection in POOL_ORDER {
        let said = ["social.grain.favorite", "social.grain.comment"].contains(&collection);
        let going = mine
            .iter()
            .filter(|(c, _, v)| c == collection && (!said || of_mine(v)))
            .map(|(c, k, _)| json!({ "collection": c, "rkey": k }));
        writes.extend(going.take(MOST_WRITES - writes.len()));
    }
    let mut plan = json!({ "writes": writes });
    if !writes.is_empty() {
        plan["space"] = grain::space::pool(group).into();
    }
    Ok(plan)
}

/// The order an account's records in private accounts' spaces, and in
/// close friends', go in when it deletes its data: [`POOL_ORDER`], then
/// its stories.
const PRIVATE_ORDER: [&str; 7] = [
    "social.grain.favorite",
    "social.grain.comment",
    "social.grain.photo.exif",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.gallery",
    "social.grain.story",
];

/// The next deletes of `did`'s data in private accounts' spaces and close
/// friends', as `social.grain.server.getAccountDeletionPlan` answers them
/// before those of its repository: at most [`MOST_WRITES`] as one commit
/// takes, in one space, which it names, as the deletes of one
/// `com.atproto.space.applyWrites` there. Its own private account's space
/// first, every record of its there in [`PRIVATE_ORDER`], then its
/// favorites and comments in each other's, then its own close friends'
/// space and its favorites and comments in each other's
/// ([`crate::index::private::holding`]), as Grain holds them, shown or
/// not; none once no space holds any.
pub fn private_deletion_plan(db: &Connection, did: &str) -> rusqlite::Result<Option<Value>> {
    let Some((kind, account)) = crate::index::private::holding(db, did)? else {
        return Ok(None);
    };
    let mine = crate::index::private::mine(db, kind, &account, did)?;
    let ordered = PRIVATE_ORDER
        .iter()
        .flat_map(|collection| mine.iter().filter(move |(c, _, _)| c == collection));
    let writes: Vec<Value> = ordered
        .take(MOST_WRITES)
        .map(|(c, k, _)| json!({ "collection": c, "rkey": k }))
        .collect();
    let space = kind.space(&account).to_string();
    Ok(Some(json!({ "writes": writes, "space": space })))
}
