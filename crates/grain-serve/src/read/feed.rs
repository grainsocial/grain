//! `social.grain.feed.*`: grain's gallery feeds, each named by a URI as a
//! feed generator is on Bluesky.
//!
//! A feed's URI is `at://<the server's DID>/social.grain.feed.generator/<name>`.
//! The chronological feeds page by a cursor naming the last gallery's sort
//! key and URI; For You, which ranks rather than sorts, by an offset. Each
//! holds, beside the public galleries, those in the spaces of the private
//! accounts the viewer sees that it takes ([`super::private`]).

use super::moderation::{
    shown, unblocked, unfiltered, unhidden, unhidden_by_author, unmuted, unmuted_groups,
};
use super::private::Selection;
use super::views::put;
use super::{Params, Reader, camera, foryou, list, location};
use crate::xrpc::Failure;
use axum::http::StatusCode;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

/// The collection a feed's URI names.
pub const COLLECTION: &str = "social.grain.feed.generator";

/// A feed: its page of galleries for the call.
pub type Feed = fn(&Reader, &Params) -> Result<Value, Failure>;

/// A feed served: its name, what a reader sees it called and what it
/// holds, and its generator.
pub struct Generator {
    pub name: &'static str,
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub feed: Feed,
}

/// Each feed served, in the order `describeFeeds` lists them.
pub const FEEDS: &[Generator] = &[
    Generator {
        name: "actor",
        label: "Actor Galleries",
        description: None,
        feed: actor,
    },
    Generator {
        name: "architecture",
        label: "Architecture",
        description: Some("Buildings, inside and out. Tag #architecture to add yours."),
        feed: |r, p| genre(r, p, "architecture"),
    },
    Generator {
        name: "bw",
        label: "Black & White",
        description: Some("Photos in black and white. Tag #bw or #blackandwhite to add yours."),
        feed: |r, p| genre(r, p, "bw"),
    },
    Generator {
        name: "camera",
        label: "Camera",
        description: None,
        feed: camera::feed,
    },
    Generator {
        name: "film",
        label: "Film",
        description: Some("Shot on film. Tag #film or #35mm to add yours."),
        feed: |r, p| genre(r, p, "film"),
    },
    Generator {
        name: "following",
        label: "Following",
        description: None,
        feed: following,
    },
    Generator {
        name: "foryou",
        label: "For You",
        description: None,
        feed: foryou::feed,
    },
    Generator {
        name: "groups",
        label: "Groups",
        description: None,
        feed: groups,
    },
    Generator {
        name: "hashtag",
        label: "Hashtag",
        description: None,
        feed: hashtag,
    },
    Generator {
        name: "landscape",
        label: "Landscape",
        description: Some(
            "Mountains, coastlines and wide open places. Tag #landscape to add yours.",
        ),
        feed: |r, p| genre(r, p, "landscape"),
    },
    Generator {
        name: "location",
        label: "Location",
        description: None,
        feed: location::feed,
    },
    Generator {
        name: "recent",
        label: "Recent Galleries",
        description: None,
        feed: recent,
    },
    Generator {
        name: "street",
        label: "Street",
        description: Some("Everyday life out in public. Tag #streetphotography to add yours."),
        feed: |r, p| genre(r, p, "street"),
    },
    Generator {
        name: "wildlife",
        label: "Wildlife",
        description: Some("Birds, animals and bugs in the wild. Tag #wildlife to add yours."),
        feed: |r, p| genre(r, p, "wildlife"),
    },
];

/// `social.grain.feed.describeFeeds`.
pub fn describe_feeds(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let did = service(r)?;
    let feeds: Vec<Value> = FEEDS.iter().map(|g| view(did, g)).collect();
    Ok(json!({"did": did, "feeds": feeds}))
}

/// The feed `g`, as `social.grain.feed.defs#feedView` has it.
fn view(did: &str, g: &Generator) -> Value {
    let mut view = json!({
        "uri": format!("at://{did}/{COLLECTION}/{}", g.name),
        "name": g.name,
        "label": g.label,
    });
    put(&mut view, "description", g.description);
    view
}

/// `social.grain.feed.getFeed`: a page of the feed `feed` names.
pub fn get_feed(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = p.required("feed")?;
    let did = service(r)?;
    let prefix = format!("at://{did}/{COLLECTION}/");
    let name = uri.strip_prefix(&prefix).unwrap_or_default();
    let Some(g) = FEEDS.iter().find(|g| g.name == name) else {
        let why = format!("no feed {uri}");
        return Err(Failure::new(StatusCode::BAD_REQUEST, "UnknownFeed", why));
    };
    (g.feed)(r, p)
}

/// The DID the server names its feeds by.
fn service<'a>(r: &Reader<'a>) -> Result<&'a str, Failure> {
    r.service.ok_or_else(|| {
        let why = "this server has no DID to name its feeds by";
        Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why)
    })
}

/// A feed with nothing in it, as one asked for without what it filters by
/// answers.
pub fn empty() -> Value {
    json!({"items": []})
}

/// SQL that holds where the gallery `g` has photos and is not hidden: of
/// an account shown, and carrying no label that hides, from grain's
/// labeler or its author.
pub fn listed(g: &str) -> String {
    format!(
        "{} AND {} AND {} AND EXISTS (SELECT 1 FROM gallery_item gi WHERE gi.gallery = {g}.uri)",
        shown(&format!("{g}.did")),
        unhidden(&format!("{g}.uri")),
        unhidden_by_author(&format!("{g}.uri")),
    )
}

/// [`listed`], where the content filters of the viewer `?1` hide it not
/// ([`unfiltered`]).
pub fn listed_to(g: &str) -> String {
    let (uri, did) = (format!("{g}.uri"), format!("{g}.did"));
    format!("{} AND {}", listed(g), unfiltered(&uri, &did, "?1"))
}

/// [`listed_to`], of an account neither blocking nor blocked by the
/// viewer `?1`, nor muted by them, nor in the pool of a group they muted.
pub fn seen(g: &str) -> String {
    let did = format!("{g}.did");
    format!(
        "{} AND {} AND {} AND {}",
        listed_to(g),
        unblocked(&did, "?1"),
        unmuted(&did, "?1"),
        unmuted_groups(g, "?1")
    )
}

/// A page of a chronological feed: the galleries `uri` names, from
/// `from` where `filter` holds, the latest by `key` first, ties broken by
/// `tie`. `?1` is the viewer, `?2` and `?3` the cursor's key and tie, `?4`
/// one past the limit; a feed's own parameters come after.
pub fn chronological(from: &str, uri: &str, key: &str, tie: &str, filter: &str) -> String {
    format!(
        "SELECT {uri}, {key}, {tie} FROM {from} WHERE {filter} AND ({key}, {tie}) < (?2, ?3)
         ORDER BY {key} DESC, {tie} DESC LIMIT ?4"
    )
}

/// The rows of `sql`, a [`chronological`] page, with `own` the feed's
/// parameters from `?5`: each gallery's URI, key and tie.
pub fn rows(
    r: &Reader,
    p: &Params,
    sql: &str,
    own: Vec<Sql>,
) -> Result<Vec<(String, String, String)>, Failure> {
    let (at, after) = p.after(false)?;
    let mut bound = vec![
        r.viewer.map_or(Sql::Null, |v| Sql::Text(v.into())),
        Sql::Text(at),
        Sql::Text(after),
        Sql::Integer((p.limit() + 1) as i64),
    ];
    bound.extend(own);
    Ok(r.all(sql, rusqlite::params_from_iter(bound))?)
}

/// A page of a feed: the galleries of `sql`, a [`chronological`] page
/// with `own` the feed's parameters from `?5`, and those of the private
/// accounts' spaces the viewer sees that `select` takes, their own among
/// them, merged by one cursor ([`super::private::merged`]).
pub fn run(
    r: &Reader,
    p: &Params,
    sql: &str,
    own: Vec<Sql>,
    select: impl Fn(&str) -> rusqlite::Result<Option<Selection>>,
) -> Result<Value, Failure> {
    let public = rows(r, p, sql, own)?;
    super::private::merged(r, p, public, select)
}

fn text(s: impl Into<String>) -> Sql {
    Sql::Text(s.into())
}

/// Recent Galleries: every gallery the viewer may see, those in private
/// accounts' spaces among them.
pub fn recent_sql() -> String {
    filtered_sql("1")
}

fn recent(r: &Reader, p: &Params) -> Result<Value, Failure> {
    run(r, p, &recent_sql(), vec![], Selection::all().each())
}

/// Following: the galleries of the accounts the viewer follows and their
/// own, and those in the spaces of the private accounts they see, theirs
/// among them.
pub fn following_sql() -> String {
    filtered_sql("g.did IN (SELECT subject FROM follow WHERE did = ?1 UNION ALL SELECT ?1)")
}

fn following(r: &Reader, p: &Params) -> Result<Value, Failure> {
    r.signed_in()?;
    run(r, p, &following_sql(), vec![], Selection::all().each())
}

/// Actor Galleries: the galleries of the account `?5`, by when it says
/// it posted them, whoever is looking, and those in its private account's
/// space to those who see it ([`super::private::actor`]); to the account
/// itself, its own in groups' members-only pools besides
/// ([`super::group::own`]); of a group, its pool ([`super::group::pool`]).
pub fn actor_sql() -> String {
    let filter = format!("g.did = ?5 AND {}", listed_to("g"));
    chronological("gallery g", "g.uri", "g.created_at", "g.uri", &filter)
}

fn actor(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(did) = p.get("actor").map(|a| r.resolve(a)).transpose()?.flatten() else {
        return Ok(empty());
    };
    if let Some(group) = r.group_kept(&did)? {
        return super::group::pool(r, p, &group);
    }
    if r.viewer == Some(did.as_str()) {
        return super::group::own(r, p, &did);
    }
    super::private::actor(r, p, &did)
}

/// Hashtag: the galleries whose description, or a comment on which,
/// holds `?5`'s `#tag`; in private accounts' spaces, so too
/// ([`Selection::tagged`]).
pub fn hashtag_sql() -> String {
    filtered_sql(
        "(g.description LIKE ?5
          OR EXISTS (SELECT 1 FROM comment c WHERE c.subject = g.uri AND c.text LIKE ?5))",
    )
}

fn hashtag(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(tag) = p.get("tag") else {
        return Ok(empty());
    };
    let like = format!("%#{tag}%");
    let select = Selection::tagged(like.clone()).each();
    run(r, p, &hashtag_sql(), vec![text(like)], select)
}

/// A genre (street, bw, film, landscape, wildlife, architecture), each a
/// feed of its own: the galleries whose description holds one of the
/// hashtags the index's `genre_tag` names for the genre `?5`, or whose
/// photos the `genre` classifier scored past its cutoff
/// ([`crate::classify`]), as `gallery_genre` keeps them; in private
/// accounts' spaces, by their hashtags alone ([`Selection::genre`]).
pub fn genre_sql() -> String {
    chronological(
        "gallery_genre gg JOIN gallery g ON g.uri = gg.gallery",
        "g.uri",
        "gg.sort_at",
        "gg.gallery",
        &format!("gg.genre = ?5 AND {}", seen("g")),
    )
}

/// A page of the genre `name`'s feed, naming the feed (`feed`), for its
/// page to be titled and described by.
fn genre(r: &Reader, p: &Params, name: &str) -> Result<Value, Failure> {
    let select = |_: &str| Selection::genre(r, name).map(Some);
    let mut answer = run(r, p, &genre_sql(), vec![text(name)], select)?;
    let g = FEEDS
        .iter()
        .find(|g| g.name == name)
        .expect("a feed of its own");
    answer["feed"] = view(service(r)?, g);
    Ok(answer)
}

/// Groups: the galleries in the public pools of the groups the viewer
/// `?1` is in, whichever way each keeps new ones, the part of the Groups
/// feed ([`super::group::groups_feed`]) the index holds as galleries.
pub fn groups_sql() -> String {
    let filter = format!(
        "s.group_did IN (SELECT m.group_did FROM group_member m WHERE m.did = ?1)
         AND EXISTS (SELECT 1 FROM group_view v WHERE v.did = s.group_did AND v.galleries != 'none')
         AND g.did = s.did AND {} AND {}",
        super::group::pooled("s"),
        seen("g")
    );
    chronological(
        "group_submission s JOIN gallery g ON g.uri = s.gallery",
        "g.uri",
        "s.created_at",
        "s.uri",
        &filter,
    )
}

fn groups(r: &Reader, p: &Params) -> Result<Value, Failure> {
    super::group::groups_feed(r, p)
}

/// A page of the galleries in `gallery g` where `filter` holds that the
/// viewer may see, by when they were posted, unless that is still to
/// come, and those in private accounts' spaces `select` takes ([`run`]).
pub fn filtered(
    r: &Reader,
    p: &Params,
    filter: &str,
    own: Vec<Sql>,
    select: impl Fn(&str) -> rusqlite::Result<Option<Selection>>,
) -> Result<Value, Failure> {
    run(r, p, &filtered_sql(filter), own, select)
}

/// The page [`filtered`] reads.
pub fn filtered_sql(filter: &str) -> String {
    let filter = format!("{filter} AND {}", seen("g"));
    chronological("gallery g", "g.uri", "g.sort_at", "g.uri", &filter)
}

/// `items` as a JSON list bound as one parameter.
pub fn listed_param<S: AsRef<str>>(items: &[S]) -> Sql {
    Sql::Text(list(items))
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries = vec![
        recent_sql(),
        following_sql(),
        actor_sql(),
        hashtag_sql(),
        genre_sql(),
        groups_sql(),
    ];
    queries.extend(camera::queries());
    queries.extend(location::queries());
    queries.extend(foryou::queries());
    queries.push(crate::index::seen::SEEN_SQL.into());
    queries.push(crate::index::seen::private_seen_sql());
    queries
}
