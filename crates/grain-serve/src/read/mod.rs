//! grain's queries: the XRPC methods that answer from the index alone,
//! each one a function of a [`Reader`] and the call's [`Params`].
//!
//! A call is answered as Bluesky's appview answers one: its parameters
//! held to its lexicon (a `limit` out of bounds is refused, not clamped),
//! pages turned by a cursor naming the last row's sort key and URI rather
//! than an offset, and a caller named by a service token ([`viewer`])
//! whose follows, mutes, blocks and favorites fill each view's `viewer`.
//! What a read leaves out is written once, in [`moderation`]; how a
//! record reads as a view, once, in [`views`].
//!
//! [`viewer`]: crate::viewer

pub mod actor;
pub mod camera;
pub mod comment;
pub mod cross_post;
pub mod feed;
pub mod foryou;
pub mod gallery;
pub mod graph;
pub mod group;
pub mod inbox;
pub mod links;
pub mod location;
pub mod log;
pub mod moderation;
pub mod move_plan;
pub mod notification;
pub mod photographer;
pub mod place;
pub mod private;
pub mod search;
pub mod sitemap;
pub mod story;
pub mod views;
pub mod wrapped;
pub mod zine;

use crate::App;
use crate::cdn::Cdn;
use crate::index::records::Record;
use crate::index::{Row, row};
use crate::xrpc::Failure;
use atproto::AtUri;
use atproto_server::lexicon::Checker;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::{Json, Router, routing::get};
use grain::lexicon;
use rusqlite::Connection;
use rusqlite::types::FromSql;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

/// What a query reads with: the index, where blobs are drawn, and who is
/// asking.
pub struct Reader<'a> {
    pub db: &'a Connection,
    pub cdn: &'a Cdn,
    /// The For You rankings made lately ([`foryou::Rankings`]).
    pub rankings: &'a foryou::Rankings,
    /// The caller, if they said who they are.
    pub viewer: Option<&'a str>,
    /// The server's own DID, if it has one.
    pub service: Option<&'a str>,
    /// Grain's moderation account (`GRAIN_MODERATION_DID`), if the server
    /// names one: whom a moderator's decision is credited to.
    pub moderation: Option<&'a str>,
    /// Where browsers reach grain-serve to connect a group
    /// ([`crate::groups::Groups::browser`]), if it reads groups.
    pub groups: Option<&'a str>,
    /// Where the server is reached (`--public-url`), with no trailing
    /// slash, for what links back to it, if it says.
    pub public: Option<&'a str>,
    /// Where a story's clip not yet cleared is asked to be checked at
    /// once ([`crate::index::csam::Asks`]): an XRPC query's reader alone,
    /// so that a read of it names the clip soon after.
    pub asks: Option<&'a crate::index::csam::Asks>,
}

/// A query: its answer, from the index, for its parameters.
pub type Method = fn(&Reader, &Params) -> Result<Value, Failure>;

/// Each query served, by its NSID.
pub const METHODS: &[(&str, Method)] = &[
    (
        "social.grain.chat.listConvos",
        crate::chat::read::list_convos,
    ),
    (
        "social.grain.chat.getMessages",
        crate::chat::read::get_messages,
    ),
    (
        "social.grain.chat.getUnreadCount",
        crate::chat::read::get_unread_count,
    ),
    ("social.grain.getLog", log::get_log),
    ("social.grain.group.getRules", group::get_rules),
    ("social.grain.group.getForumPosts", group::get_forum_posts),
    ("social.grain.group.getMembers", group::get_members),
    ("social.grain.group.listGroups", group::list_groups),
    (
        "social.grain.group.getPoolDeletionPlan",
        crate::gallery::get_pool_deletion_plan,
    ),
    ("social.grain.actor.getProfile", actor::get_profile),
    ("social.grain.actor.getFavorites", actor::get_favorites),
    ("social.grain.gallery.getGallery", gallery::get_gallery),
    ("social.grain.gallery.getGalleries", gallery::get_galleries),
    ("social.grain.gallery.getFavorites", gallery::get_favorites),
    (
        "social.grain.gallery.getDeletionPlan",
        crate::gallery::get_deletion_plan,
    ),
    ("social.grain.gallery.getMovePlan", move_plan::get_move_plan),
    ("social.grain.comment.getThread", comment::get_thread),
    ("social.grain.graph.getFollowers", graph::get_followers),
    ("social.grain.graph.getFollowing", graph::get_following),
    (
        "social.grain.graph.getKnownFollowers",
        graph::get_known_followers,
    ),
    ("social.grain.graph.getBlocks", graph::get_blocks),
    (
        "social.grain.graph.getCloseFriends",
        graph::get_close_friends,
    ),
    (
        "social.grain.graph.getFollowRequests",
        graph::get_follow_requests,
    ),
    (
        "social.grain.graph.getFollowersToKeep",
        graph::get_followers_to_keep,
    ),
    ("social.grain.graph.getMutes", graph::get_mutes),
    ("social.grain.story.getStories", story::get_stories),
    ("social.grain.story.getStory", story::get_story),
    ("social.grain.story.getAuthors", story::get_authors),
    ("social.grain.story.getArchive", story::get_archive),
    ("social.grain.feed.describeFeeds", feed::describe_feeds),
    ("social.grain.feed.getFeed", feed::get_feed),
    ("social.grain.actor.searchActors", search::search_actors),
    (
        "social.grain.actor.getSuggestedFollows",
        actor::get_suggested_follows,
    ),
    (
        "social.grain.gallery.searchGalleries",
        search::search_galleries,
    ),
    ("social.grain.gallery.getCameras", camera::get_cameras),
    ("social.grain.gallery.getLocations", location::get_locations),
    ("social.grain.moderation.listReports", inbox::list_reports),
    ("social.grain.moderation.listActions", inbox::list_actions),
    ("social.grain.moderation.getStanding", inbox::get_standing),
    (
        "social.grain.notification.listNotifications",
        notification::list_notifications,
    ),
    (
        "social.grain.notification.getUnreadCount",
        notification::get_unread_count,
    ),
    ("social.grain.server.getSitemap", sitemap::get_sitemap),
    (
        "social.grain.unspecced.getYearInReview",
        wrapped::get_year_in_review,
    ),
    ("social.grain.zine.getZine", zine::get_zine),
    ("social.grain.zine.getZines", zine::get_zines),
];

/// `router` with each of [`METHODS`] at `/xrpc/<nsid>`, typeahead, which
/// asks Bluesky's too ([`search::typeahead`]), and the cross-post, which
/// links to the server's public URL ([`cross_post`]).
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    let router = router
        .route(
            "/xrpc/social.grain.actor.searchActorsTypeahead",
            get(search::typeahead),
        )
        .route(
            &format!("/xrpc/{}", cross_post::NSID),
            get(cross_post::get_cross_post),
        );
    METHODS.iter().fold(router, |router, &(nsid, method)| {
        let path = format!("/xrpc/{nsid}");
        router.route(
            &path,
            get(
                move |State(app): State<Arc<App>>, headers: HeaderMap, uri: Uri| {
                    answer(app, headers, uri, nsid, method)
                },
            ),
        )
    })
}

/// `method`'s answer to a call of `nsid`: who is asking found first, then
/// the index read as no write runs.
async fn answer(
    app: Arc<App>,
    headers: HeaderMap,
    uri: Uri,
    nsid: &'static str,
    method: Method,
) -> Result<Json<Value>, Failure> {
    let Some(index) = &app.index else {
        let why = "this server keeps no index";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let viewer = crate::viewer::viewer(&app, &headers, nsid).await?;
    index.read(|db| {
        let reader = Reader {
            db,
            cdn: &app.cdn,
            rankings: &app.rankings,
            viewer: viewer.as_deref(),
            service: app.did.as_deref(),
            moderation: app.moderation.as_deref(),
            groups: app.groups.as_ref().map(|g| g.browser.as_str()),
            public: app.public_url.as_deref(),
            asks: Some(index.asks()),
        };
        let params = reader.checked(nsid, &uri)?;
        method(&reader, &params).map(Json)
    })
}

/// The lexicons of the queries whose parameters are held to them here
/// ([`checked`]): grain's, and those of atproto's it answers.
const QUERIES: &[&str] = &[
    include_str!("../../../../lexicons/com/atproto/admin/getSubjectStatus.json"),
    include_str!("../../../../lexicons/com/atproto/label/queryLabels.json"),
    include_str!("../../../../lexicons/social/grain/actor/getFavorites.json"),
    include_str!("../../../../lexicons/social/grain/actor/getProfile.json"),
    include_str!("../../../../lexicons/social/grain/actor/getSuggestedFollows.json"),
    include_str!("../../../../lexicons/social/grain/actor/searchActors.json"),
    include_str!("../../../../lexicons/social/grain/actor/searchActorsTypeahead.json"),
    include_str!("../../../../lexicons/social/grain/admin/getReport.json"),
    include_str!("../../../../lexicons/social/grain/admin/getReviewSubject.json"),
    include_str!("../../../../lexicons/social/grain/admin/getUsage.json"),
    include_str!("../../../../lexicons/social/grain/admin/listAutomaticActions.json"),
    include_str!("../../../../lexicons/social/grain/admin/listReports.json"),
    include_str!("../../../../lexicons/social/grain/admin/queryIndex.json"),
    include_str!("../../../../lexicons/social/grain/getLog.json"),
    include_str!("../../../../lexicons/social/grain/chat/getConvoAvailability.json"),
    include_str!("../../../../lexicons/social/grain/chat/getMessages.json"),
    include_str!("../../../../lexicons/social/grain/chat/getShareTargets.json"),
    include_str!("../../../../lexicons/social/grain/chat/getStoryReply.json"),
    include_str!("../../../../lexicons/social/grain/chat/getUnreadCount.json"),
    include_str!("../../../../lexicons/social/grain/chat/listConvos.json"),
    include_str!("../../../../lexicons/social/grain/comment/getThread.json"),
    include_str!("../../../../lexicons/social/grain/feed/describeFeeds.json"),
    include_str!("../../../../lexicons/social/grain/feed/getFeed.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getCameras.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getCrossPost.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getDeletionPlan.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getFavorites.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getGalleries.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getGallery.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getLocations.json"),
    include_str!("../../../../lexicons/social/grain/gallery/getMovePlan.json"),
    include_str!("../../../../lexicons/social/grain/gallery/searchGalleries.json"),
    include_str!("../../../../lexicons/social/grain/graph/getBlocks.json"),
    include_str!("../../../../lexicons/social/grain/graph/getCloseFriends.json"),
    include_str!("../../../../lexicons/social/grain/graph/getFollowers.json"),
    include_str!("../../../../lexicons/social/grain/graph/getFollowRequests.json"),
    include_str!("../../../../lexicons/social/grain/graph/getFollowersToKeep.json"),
    include_str!("../../../../lexicons/social/grain/graph/getFollowing.json"),
    include_str!("../../../../lexicons/social/grain/graph/getKnownFollowers.json"),
    include_str!("../../../../lexicons/social/grain/graph/getMutes.json"),
    include_str!("../../../../lexicons/social/grain/group/getForumPosts.json"),
    include_str!("../../../../lexicons/social/grain/group/getFounderAdmission.json"),
    include_str!("../../../../lexicons/social/grain/group/getFounderEligibility.json"),
    include_str!("../../../../lexicons/social/grain/group/getMembers.json"),
    include_str!("../../../../lexicons/social/grain/group/getPoolDeletionPlan.json"),
    include_str!("../../../../lexicons/social/grain/group/getRules.json"),
    include_str!("../../../../lexicons/social/grain/group/listGroups.json"),
    include_str!("../../../../lexicons/social/grain/moderation/getStanding.json"),
    include_str!("../../../../lexicons/social/grain/moderation/listActions.json"),
    include_str!("../../../../lexicons/social/grain/moderation/listReports.json"),
    include_str!("../../../../lexicons/social/grain/notification/getUnreadCount.json"),
    include_str!("../../../../lexicons/social/grain/notification/listNotifications.json"),
    include_str!("../../../../lexicons/social/grain/server/getSitemap.json"),
    include_str!("../../../../lexicons/social/grain/story/getArchive.json"),
    include_str!("../../../../lexicons/social/grain/story/getAuthors.json"),
    include_str!("../../../../lexicons/social/grain/story/getStories.json"),
    include_str!("../../../../lexicons/social/grain/story/getStory.json"),
    include_str!("../../../../lexicons/social/grain/unspecced/getYearInReview.json"),
    include_str!("../../../../lexicons/social/grain/zine/getZine.json"),
    include_str!("../../../../lexicons/social/grain/zine/getZines.json"),
];

/// What holds each of [`QUERIES`]' parameters to its lexicon.
static CHECKER: LazyLock<Checker> = LazyLock::new(|| {
    let docs = QUERIES.iter().map(|doc| serde_json::from_str(doc));
    let docs = docs.map(|doc| doc.expect("a query's lexicon is JSON"));
    Checker::new(atproto::lexicon::Lexicons::new(docs))
});

/// The parameters `uri` gives the query `nsid`, held to its lexicon as
/// the reference server holds them ([`Checker::params`]): each as its
/// lexicon types it, its default where it is left out, and one the
/// lexicon refuses (a `limit` out of bounds, a required one missing, a
/// malformed `at-uri`) refused in the reference's words. An
/// `at-identifier` written with an `@` before its handle is taken
/// without it first ([`taken`]).
pub fn checked(nsid: &str, uri: &Uri) -> Result<Params, Failure> {
    held(nsid, uri, None)
}

/// The parameters the lexicons type as a `did` that grain took as a handle
/// too before they were held to them, by method: the web passes the
/// actor feed a `/profile/{handle}/gallery/…` page's handle as it is
/// written. Each is made the DID the index finds the handle has before the
/// check ([`Reader::checked`]). One naming no account the index knows is
/// left out where the third is true, as the actor feed answered such an
/// `actor` with no galleries, and otherwise left for the check to refuse.
const RESOLVED: &[(&str, &str, bool)] = &[
    ("social.grain.feed.getFeed", "actor", true),
    ("social.grain.actor.getSuggestedFollows", "actor", false),
];

/// [`checked`], each of [`RESOLVED`] made a DID by `reader` where it can.
fn held(nsid: &str, uri: &Uri, reader: Option<&Reader>) -> Result<Params, Failure> {
    let taken = rewritten(nsid, uri, reader)?;
    Ok(Params(CHECKER.params(nsid, taken.as_ref().unwrap_or(uri))?))
}

/// `uri` with each of its parameters as the check is to see it
/// ([`taken`]), if any differs from what it says.
fn rewritten(nsid: &str, uri: &Uri, reader: Option<&Reader>) -> Result<Option<Uri>, Failure> {
    let Some(query) = uri.query() else {
        return Ok(None);
    };
    let declared = CHECKER.lexicons().def(nsid);
    let declared = declared.map_or(&Value::Null, |d| &d["parameters"]["properties"]);
    let mut changed = false;
    let mut pairs = Vec::new();
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        let def = &declared[&*name];
        let kept = taken(nsid, &name, def, value.clone(), reader)?;
        changed |= kept.as_ref() != Some(&value);
        pairs.extend(kept.map(|kept| (name, kept)));
    }
    if !changed {
        return Ok(None);
    }
    let mut query = form_urlencoded::Serializer::new(String::new());
    let query = query.extend_pairs(&pairs).finish();
    Ok(format!("{}?{query}", uri.path()).parse().ok())
}

/// The parameter `name` of `nsid`, declared as `def` and given as `value`,
/// as the check is to see it, or none to leave it out: one of [`RESOLVED`]
/// that is not a DID made the one its handle has, which `reader` finds; an
/// `at-identifier` without the `@`s before it, as `/profile/@handle` links
/// pass it on and the reads took it before; anything else as given.
fn taken<'a>(
    nsid: &str,
    name: &str,
    def: &Value,
    value: Cow<'a, str>,
    reader: Option<&Reader>,
) -> Result<Option<Cow<'a, str>>, Failure> {
    let resolved = RESOLVED.iter().find(|(m, p, _)| *m == nsid && *p == name);
    if let (Some(&(_, _, left_out)), Some(reader)) = (resolved, reader) {
        if value.starts_with("did:") {
            return Ok(Some(value));
        }
        return Ok(match reader.resolve(&value)? {
            Some(did) => Some(Cow::Owned(did)),
            None if left_out => None,
            None => Some(value),
        });
    }
    if def["format"] == "at-identifier" && value.starts_with('@') {
        return Ok(Some(Cow::Owned(value.trim_start_matches('@').to_string())));
    }
    Ok(Some(value))
}

/// A query's parameters, once held to its lexicon ([`checked`]).
#[derive(Debug, Default, Clone)]
pub struct Params(pub Map<String, Value>);

/// The cursor a page starts from when it is the first: past every key a
/// row has, whichever way the rows run.
pub(crate) const PAST_THE_END: &str = "\u{10FFFF}";

impl Params {
    /// The string parameter `name`, if given.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(Value::as_str)
    }

    /// The string parameter `name`, which the method's lexicon requires.
    pub fn required(&self, name: &str) -> Result<&str, Failure> {
        let why = || Failure::invalid(format!("Error: Params must have the property \"{name}\""));
        self.get(name).ok_or_else(why)
    }

    /// The boolean parameter `name`, or its default, if given either.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.0.get(name).and_then(Value::as_bool)
    }

    /// The integer parameter `name`, or its default, if given either.
    pub fn integer(&self, name: &str) -> Option<i64> {
        self.0.get(name).and_then(Value::as_i64)
    }

    /// Each string the array parameter `name` gives.
    pub fn all(&self, name: &str) -> Vec<&str> {
        let each = self.0.get(name).and_then(Value::as_array).into_iter();
        each.flatten().filter_map(Value::as_str).collect()
    }

    /// `limit`: from 1 to the most the method's lexicon bounds it to, and
    /// its default where the call gives none.
    pub fn limit(&self) -> usize {
        self.integer("limit").unwrap_or_default() as usize
    }

    /// Where a page of rows ordered by a sort key and then their URI picks
    /// up: the key and URI of the last row the cursor names, or, with no
    /// cursor, a key past every row's, from whichever end `ascending`
    /// starts.
    pub fn after(&self, ascending: bool) -> Result<(String, String), Failure> {
        let Some(cursor) = self.get("cursor") else {
            let end = if ascending { "" } else { PAST_THE_END };
            return Ok((end.to_string(), end.to_string()));
        };
        let (sort, uri) = cursor
            .split_once("::")
            .ok_or_else(|| Failure::invalid("malformed cursor"))?;
        Ok((sort.to_string(), uri.to_string()))
    }
}

/// The page of `rows`, fetched one past `limit`, and the cursor to the
/// next if there is one: the last row's sort key and URI, as `key` has
/// them.
pub fn page<T>(
    mut rows: Vec<T>,
    limit: usize,
    key: impl Fn(&T) -> (&str, &str),
) -> (Vec<T>, Option<String>) {
    if rows.len() <= limit {
        return (rows, None);
    }
    rows.truncate(limit);
    let cursor = rows.last().map(|last| {
        let (sort, uri) = key(last);
        format!("{sort}::{uri}")
    });
    (rows, cursor)
}

/// `items` as the JSON array a `json_each` parameter reads.
pub fn list<S: AsRef<str>>(items: &[S]) -> String {
    Value::from(items.iter().map(|s| s.as_ref()).collect::<Vec<_>>()).to_string()
}

impl Reader<'_> {
    /// [`checked`], each of [`RESOLVED`] that names a handle the index
    /// knows made the handle's DID first.
    pub fn checked(&self, nsid: &str, uri: &Uri) -> Result<Params, Failure> {
        held(nsid, uri, Some(self))
    }

    /// The caller, for a method only an account may call.
    pub fn signed_in(&self) -> Result<&str, Failure> {
        self.viewer.ok_or_else(Failure::authentication_required)
    }

    /// The DID `actor`, a DID or a handle, names, if the index knows the
    /// handle: handles are kept in lower case, and one may be written with
    /// an `@` before it.
    pub fn resolve(&self, actor: &str) -> rusqlite::Result<Option<String>> {
        if actor.starts_with("did:") {
            return Ok(Some(actor.to_string()));
        }
        let handle = actor.trim_start_matches('@').to_lowercase();
        let sql = "SELECT did FROM repo WHERE handle = ?1";
        let dids: Vec<(String,)> = self.all(sql, [handle])?;
        Ok(dids.into_iter().next().map(|(did,)| did))
    }

    /// The `actor` parameter, as the DID it names; refused where it is a
    /// handle in a TLD atproto refuses, or names no account the index
    /// knows, as Bluesky refuses one.
    pub fn actor(&self, params: &Params) -> Result<String, Failure> {
        let actor = params.required("actor")?;
        if !(atproto::syntax::is_did(actor) || lexicon::valid_handle(actor)) {
            return Err(Failure::invalid("actor must be a valid did or a handle"));
        }
        self.resolve(actor)?
            .ok_or_else(|| Failure::invalid("Profile not found"))
    }

    /// The `at-uri` parameter `name`, as [`Reader::did_uri`] has it.
    pub fn record_uri(&self, params: &Params, name: &str) -> Result<String, Failure> {
        Ok(self.did_uri(params.required(name)?)?)
    }

    /// The record `uri`, its authority made a DID where it is a handle the
    /// index knows, as records are kept by their DID's URI.
    pub fn did_uri(&self, uri: &str) -> rusqlite::Result<String> {
        let at = AtUri::parse(uri)
            .ok()
            .filter(|at| at.collection().is_some());
        let did = at
            .as_ref()
            .map(|at| self.resolve(at.authority()))
            .transpose()?;
        Ok(match (at, did.flatten()) {
            (Some(at), Some(did)) => uri.replacen(at.authority(), &did, 1),
            _ => uri.to_string(),
        })
    }

    /// The records of `T` `sql` selects, whole.
    pub fn rows<T: Record>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> rusqlite::Result<Vec<Row<T>>> {
        let mut stmt = self.db.prepare_cached(sql)?;
        let rows = stmt.query_map(params, row::<T>)?;
        rows.collect()
    }

    /// The rows `sql` selects, each as a tuple of its columns.
    pub fn all<T: Columns>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> rusqlite::Result<Vec<T>> {
        let mut stmt = self.db.prepare_cached(sql)?;
        let rows = stmt.query_map(params, T::from_row)?;
        rows.collect()
    }
}

/// A result row as a tuple of its columns, in order.
pub trait Columns: Sized {
    fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Self>;
}

macro_rules! columns {
    ($($t:ident $i:tt),*) => {
        impl<$($t: FromSql),*> Columns for ($($t,)*) {
            fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Self> {
                Ok(($(row.get($i)?,)*))
            }
        }
    };
}

columns!(A 0);
columns!(A 0, B 1);
columns!(A 0, B 1, C 2);
columns!(A 0, B 1, C 2, D 3);
columns!(A 0, B 1, C 2, D 3, E 4);
columns!(A 0, B 1, C 2, D 3, E 4, F 5);
columns!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
columns!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
columns!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
columns!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12);
columns!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13, O 14);

#[cfg(test)]
mod tests;
