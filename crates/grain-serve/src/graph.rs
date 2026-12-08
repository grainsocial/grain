//! Muting: `social.grain.graph.muteActor` and `unmuteActor`, as Bluesky's
//! `app.bsky.graph.muteActor` and `unmuteActor` take them, and
//! `social.grain.group.muteGroup`. A mute is private to the account that
//! made it, so it is no record: the index keeps it
//! ([`crate::index::graph`]), and the reads leave out what the muted
//! account says ([`crate::read::moderation::unmuted`]). A group's mute is
//! a mute of the group's account, which leaves the galleries in its pool
//! out of the muter's feeds
//! ([`crate::read::moderation::unmuted_groups`]), whichever of the two
//! made it; `unmuteActor` takes either back. Whom an account muted, and
//! blocked, it lists with `getMutes` and `getBlocks`
//! ([`crate::read::graph`]).
//!
//! A private account denies a follow request with
//! `social.grain.graph.denyFollowRequest`, kept as a mute is
//! (`follow_denied`, [`crate::index::private`]): the follow is the other
//! account's, and nothing at either PDS changes.
//!
//! The apps and the web call them with a service token
//! ([`crate::viewer::writer`]).

use crate::App;
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};

use serde_json::{Value, json};
use std::sync::Arc;

/// The methods, as a service token for each names it in `lxm`.
pub const MUTE: &str = "social.grain.graph.muteActor";
pub const UNMUTE: &str = "social.grain.graph.unmuteActor";
pub const MUTE_GROUP: &str = "social.grain.group.muteGroup";
pub const DENY: &str = "social.grain.graph.denyFollowRequest";

/// The account calling `lxm` and the account its input names as `field`,
/// or why not.
async fn asked(
    app: &App,
    headers: &HeaderMap,
    body: &[u8],
    lxm: &str,
    field: &str,
) -> Result<(String, String), Failure> {
    if app.index.is_none() {
        let why = "this server keeps no index";
        let refused = Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
        return Err(refused);
    }
    let did = crate::viewer::writer(app, headers, lxm).await?;
    let input: Value = serde_json::from_slice(body)
        .map_err(|e| Failure::invalid(format!("the input is not {{{field}}}: {e}")))?;
    let Some(subject) = input[field].as_str() else {
        return Err(Failure::invalid(format!("the input is not {{{field}}}")));
    };
    if !atproto::syntax::is_did(subject) {
        return Err(Failure::invalid(format!("{field} must be a valid did")));
    }
    Ok((did, subject.to_string()))
}

/// `social.grain.graph.muteActor`: what `actor` says left out of the
/// caller's reads, from now on. Muting one already muted changes nothing;
/// an account cannot mute itself.
pub async fn mute_actor(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, actor) = asked(&app, &headers, &body, MUTE, "actor").await?;
    if actor == did {
        return Err(Failure::invalid("an account cannot mute itself"));
    }
    let index = app.index.as_ref().expect("asked holds an index");
    index.mute(&did, &actor, &grain::keys::now_iso())?;
    Ok(Json(json!({})))
}

/// `social.grain.graph.unmuteActor`: the mute taken back, if there was one.
pub async fn unmute_actor(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, actor) = asked(&app, &headers, &body, UNMUTE, "actor").await?;
    let index = app.index.as_ref().expect("asked holds an index");
    index.unmute(&did, &actor)?;
    Ok(Json(json!({})))
}

/// `social.grain.group.muteGroup`: the galleries in `group`'s pool left
/// out of the caller's feeds, from now on, as a mute of the group's
/// account. Muting one already muted changes nothing; a group the index
/// keeps none of is not found.
pub async fn mute_group(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, group) = asked(&app, &headers, &body, MUTE_GROUP, "group").await?;
    let index = app.index.as_ref().expect("asked holds an index");
    if !index.keeps_group(&group)? {
        let why = "Group not found";
        return Err(Failure::new(StatusCode::BAD_REQUEST, "NotFound", why));
    }
    index.mute(&did, &group, &grain::keys::now_iso())?;
    Ok(Json(json!({})))
}

/// `social.grain.graph.denyFollowRequest`: `subject`'s request to follow
/// the caller, a private account, denied until `subject` follows anew.
/// Refused `NotRequested` where `subject` does not follow it, is already
/// in its space's member list, or it is not private.
pub async fn deny_follow_request(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, subject) = asked(&app, &headers, &body, DENY, "subject").await?;
    let index = app.index.as_ref().expect("asked holds an index");
    if !index.deny_follow(&did, &subject)? {
        let why = "the account does not ask to follow the viewer";
        return Err(Failure::new(StatusCode::BAD_REQUEST, "NotRequested", why));
    }
    Ok(Json(json!({ "subject": subject })))
}
