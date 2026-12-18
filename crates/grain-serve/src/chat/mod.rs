//! One-to-one conversations on Grain, each a permissioned space of type
//! `social.grain.chat.convo` ([`KIND`]), as docs/chat.md has them: a
//! memberspace on the PDS of the account that started it, its authority,
//! publishing its member list, whose members are the other account,
//! Grain's appview, reading, and Grain's moderation account
//! (`GRAIN_MODERATION_DID`), writing its labels. Each account's messages
//! stay in its own repo in the space.
//!
//! grain-serve is a member, and reads each conversation under its own DID
//! ([`crate::spaces::member`]), keeps a copy of it in the index ([`sync`]), answers what it
//! shows of it to whom ([`read`]), and pushes each new message to the
//! accounts it shows to ([`read::pushes`]). Here:
//!
//! - [`AVAILABILITY`], `social.grain.chat.getConvoAvailability`: whether
//!   the viewer can message an account (not themselves, neither blocking
//!   the other, the account taking messages from them, and both their PDSes
//!   serving spaces, [`crate::spaces::support`]), their conversation, the
//!   oldest should each have started one, and Grain's moderation account,
//!   for the client to name a writer in one it starts;
//! - [`STORY_REPLY`], `social.grain.chat.getStoryReply`: the same for a
//!   story's author, with the story where the viewer may reply to it
//!   ([`read::reply_story`]), for the client to attach to what it sends
//!   there (`social.grain.chat.message#story`);
//! - [`SHARE_TARGETS`], `social.grain.chat.getShareTargets`: whom the
//!   viewer may send a public gallery or story to, each one availability
//!   says they can message, with the subject as a message's embed
//!   ([`read::share_subject`], [`read::share_candidates`]);
//! - [`UPDATE_READ`], `social.grain.chat.updateRead`: a conversation marked
//!   read by the viewer, up to now, kept for them alone;
//! - [`LEAVE`], `social.grain.chat.leaveConvo`: a conversation left by the
//!   viewer, for them alone, until a message comes after ([`read`]);
//! - [`MUTE`] and [`UNMUTE`], `social.grain.chat.muteConvo` and
//!   `unmuteConvo`: a conversation that pushes the viewer nothing and is
//!   out of their count, or no longer.
//!
//! `listConvos`, `getMessages` and `getUnreadCount` read the index alone,
//! among [`crate::read::METHODS`]; what changed in each, the account's
//! log ([`crate::read::log`]).

pub mod read;
pub mod sync;

use crate::App;
use crate::xrpc::Failure;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// A conversation's space type.
pub const KIND: &str = "social.grain.chat.convo";

pub const AVAILABILITY: &str = "social.grain.chat.getConvoAvailability";
pub const STORY_REPLY: &str = "social.grain.chat.getStoryReply";
pub const SHARE_TARGETS: &str = "social.grain.chat.getShareTargets";
pub const UPDATE_READ: &str = "social.grain.chat.updateRead";
pub const LEAVE: &str = "social.grain.chat.leaveConvo";
pub const MUTE: &str = "social.grain.chat.muteConvo";
pub const UNMUTE: &str = "social.grain.chat.unmuteConvo";

/// The longest `convo` the procedures take, as their lexicons bound it.
const MOST_CONVO_BYTES: usize = 2048;

/// How many of Share's accounts' documents are read at once.
const SHARE_AT_ONCE: usize = 16;

/// How long Share waits on a PDS it never asked whether it serves spaces.
const SHARE_ASK_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// `router` with `getConvoAvailability`, `getStoryReply`,
/// `getShareTargets` and the procedures.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router
        .route(
            &format!("/xrpc/{AVAILABILITY}"),
            get(get_convo_availability),
        )
        .route(&format!("/xrpc/{STORY_REPLY}"), get(get_story_reply))
        .route(&format!("/xrpc/{SHARE_TARGETS}"), get(get_share_targets))
        .route(&format!("/xrpc/{UPDATE_READ}"), post(update_read))
        .route(&format!("/xrpc/{LEAVE}"), post(leave_convo))
        .route(&format!("/xrpc/{MUTE}"), post(mute_convo))
        .route(&format!("/xrpc/{UNMUTE}"), post(unmute_convo))
}

fn index(app: &App) -> Result<&crate::index::Index, Failure> {
    crate::spaces::support::index(app)
}

/// What reads the index as `viewer`, for `app`.
pub(crate) fn reader<'a>(
    app: &'a App,
    db: &'a rusqlite::Connection,
    viewer: &'a str,
) -> crate::read::Reader<'a> {
    crate::read::Reader {
        db,
        cdn: &app.cdn,
        rankings: &app.rankings,
        viewer: Some(viewer),
        service: app.did.as_deref(),
        moderation: app.moderation.as_deref(),
        groups: app.groups.as_ref().map(|g| g.browser.as_str()),
        public: app.public_url.as_deref(),
        asks: None,
    }
}

/// Whether `did`'s PDS serves spaces, as last found.
async fn serves_spaces(app: &App, did: &str) -> Result<bool, Failure> {
    let pds = grain::identity::resolve_pds(&app.ctx, did).await;
    let pds = pds.map_err(|e| crate::spaces::upstream(format!("finding {did}'s PDS: {e:#}")))?;
    Ok(crate::spaces::support(app, &pds, false).await?.supported)
}

/// The PDS `did`'s document names, as the resolver keeps it: Share reads
/// every account it offers at once, where a fresh read of each document
/// took seconds. None where it is not found.
async fn kept_pds(app: &App, did: &str) -> Option<String> {
    grain::identity::kept_pds(&app.ctx, did).await.ok()
}

/// Whether `viewer` can message `member`, as
/// `social.grain.chat.getConvoAvailability` answers it.
async fn availability(app: &App, viewer: &str, member: &str) -> Result<Value, Failure> {
    let standing = index(app)?
        .read(|db| read::availability::standing(&reader(app, db, viewer), viewer, member));
    let (mut reason, convo) = standing?;
    if reason.is_none()
        && !(serves_spaces(app, viewer).await? && serves_spaces(app, member).await?)
    {
        reason = Some("noSpaces");
    }
    let mut out = json!({ "canChat": reason.is_none() });
    if let Some(reason) = reason {
        out["reason"] = reason.into();
    }
    if let Some(convo) = convo {
        out["convo"] = convo;
    }
    if let Some(moderation) = &app.moderation {
        out["moderation"] = moderation.as_str().into();
    }
    Ok(out)
}

/// The signed-in viewer of `lxm`, a query of conversations.
async fn signed_in(app: &App, headers: &HeaderMap, lxm: &str) -> Result<String, Failure> {
    index(app)?;
    let viewer = crate::viewer::viewer(app, headers, lxm).await?;
    let viewer = viewer.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    Ok(viewer)
}

/// `social.grain.chat.getConvoAvailability`.
pub async fn get_convo_availability(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let viewer = signed_in(&app, &headers, AVAILABILITY).await?;
    let params = crate::read::checked(AVAILABILITY, &uri)?;
    let member = params.required("member")?;
    Ok(Json(availability(&app, &viewer, member).await?))
}

/// `social.grain.chat.getStoryReply`: availability for the story's author,
/// and the story where the viewer may reply to it
/// ([`read::reply_story`]).
pub async fn get_story_reply(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let viewer = signed_in(&app, &headers, STORY_REPLY).await?;
    let params = crate::read::checked(STORY_REPLY, &uri)?;
    let story = params.required("story")?;
    let found =
        index(&app)?.read(|db| read::reply_story(&reader(&app, db, &viewer), &viewer, story));
    let (author, story) = found?;
    let author = author.filter(|a| a.starts_with("did:"));
    let author = author.ok_or_else(|| Failure::invalid("story is no story's URI"))?;
    let mut out = availability(&app, &viewer, &author).await?;
    out["author"] = author.into();
    if let Some(story) = story {
        out["story"] = story;
    }
    Ok(Json(out))
}

/// `social.grain.chat.getShareTargets`: the subject as a message shares
/// it ([`read::share_subject`]), refused where it is none the viewer may
/// share; and, where the viewer's PDS serves spaces, the accounts Share
/// offers ([`read::share_candidates`]), each whose PDS serves spaces too,
/// up to `limit`, as last found ([`crate::spaces::support::kept_support`]),
/// each PDS asked once. One whose PDS is not found, or was never asked and
/// does not answer in [`SHARE_ASK_WAIT`], is left out.
pub async fn get_share_targets(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    use futures::StreamExt;
    let viewer = signed_in(&app, &headers, SHARE_TARGETS).await?;
    let params = crate::read::checked(SHARE_TARGETS, &uri)?;
    let subject = params.required("subject")?;
    let limit = params.limit();
    let found =
        index(&app)?.read(|db| read::share_subject(&reader(&app, db, &viewer), &viewer, subject));
    let Some((embed, path)) = found? else {
        let why = "subject is no public gallery or story to share";
        return Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "SubjectNotFound",
            why,
        ));
    };
    let mut out = json!({"embed": embed, "path": path, "canChat": true, "targets": []});
    if let Some(moderation) = &app.moderation {
        out["moderation"] = moderation.as_str().into();
    }
    let support = |pds: String| {
        let app = app.clone();
        async move {
            let found = crate::spaces::support::kept_support(&app, &pds, SHARE_ASK_WAIT).await;
            (pds, found.ok().flatten().unwrap_or(false))
        }
    };
    let mine = match kept_pds(&app, &viewer).await {
        Some(pds) => support(pds).await.1,
        None => false,
    };
    if !mine {
        out["canChat"] = false.into();
        out["reason"] = "noSpaces".into();
        return Ok(Json(out));
    }
    // Of each source, as many again as asked, for those left out after.
    let q = params.get("q");
    let candidates = index(&app)?
        .read(|db| read::share_candidates(&reader(&app, db, &viewer), &viewer, q, 2 * limit))?;
    let app = &app;
    let located: Vec<(String, Option<String>, Option<String>)> = futures::stream::iter(candidates)
        .map(|(did, convo)| async move {
            let pds = kept_pds(app, &did).await;
            (did, convo, pds)
        })
        .buffered(SHARE_AT_ONCE)
        .collect()
        .await;
    let mut hosts: Vec<String> = located.iter().filter_map(|(_, _, p)| p.clone()).collect();
    hosts.sort();
    hosts.dedup();
    let serving: std::collections::HashMap<String, bool> = futures::stream::iter(hosts)
        .map(support)
        .buffer_unordered(SHARE_AT_ONCE)
        .collect()
        .await;
    let targets: Vec<(String, Option<String>)> = located
        .into_iter()
        .filter(|(_, _, pds)| pds.as_ref().is_some_and(|p| serving.get(p) == Some(&true)))
        .map(|(did, convo, _)| (did, convo))
        .take(limit)
        .collect();
    let dids: Vec<&str> = targets.iter().map(|(did, _)| did.as_str()).collect();
    let mut profiles = index(app)?.read(|db| reader(app, db, &viewer).profiles(&dids))?;
    let targets: Vec<Value> = targets
        .iter()
        .filter_map(|(did, convo)| {
            let mut target = json!({"actor": profiles.remove(did)?});
            if let Some(convo) = convo {
                target["convo"] = convo.as_str().into();
            }
            Some(target)
        })
        .collect();
    out["targets"] = targets.into();
    Ok(Json(out))
}

/// The input of the procedures on one of the caller's conversations.
#[derive(Deserialize)]
struct Named {
    convo: String,
}

/// The caller of `lxm`, a procedure on one of its conversations, and the
/// conversation `body` names: refused for one it may not read, or that
/// does not show, as one Grain does not know.
async fn caller(
    app: &App,
    headers: &HeaderMap,
    body: &[u8],
    lxm: &str,
) -> Result<(String, String), Failure> {
    let index = index(app)?;
    let did = crate::viewer::writer(app, headers, lxm).await?;
    let input: Named = serde_json::from_slice(body)
        .map_err(|e| Failure::invalid(format!("the input is not {{convo}}: {e}")))?;
    if input.convo.len() > MOST_CONVO_BYTES {
        let why = format!("convo is at most {MOST_CONVO_BYTES} bytes");
        return Err(Failure::invalid(why));
    }
    let view = index.read(|db| read::convo_view(&reader(app, db, &did), &did, &input.convo))?;
    if view.is_none() {
        return Err(read::convo_not_found());
    }
    Ok((did, input.convo))
}

/// `{convo}`, the conversation `space` as `did` sees it now.
fn answer(app: &App, did: &str, space: &str) -> Result<Json<Value>, Failure> {
    let view = index(app)?.read(|db| read::convo_view(&reader(app, db, did), did, space))?;
    let view = view.ok_or_else(read::convo_not_found)?;
    Ok(Json(json!({ "convo": view })))
}

/// `social.grain.chat.updateRead`: the conversation marked read by the
/// caller up to now.
pub async fn update_read(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, convo) = caller(&app, &headers, &body, UPDATE_READ).await?;
    index(&app)?.mark_read(&did, &convo)?;
    answer(&app, &did, &convo)
}

/// `social.grain.chat.leaveConvo`: the conversation left by the caller,
/// for them alone, until a message comes after; answered by its space, as
/// Bluesky's answers by its id.
pub async fn leave_convo(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, convo) = caller(&app, &headers, &body, LEAVE).await?;
    index(&app)?.leave_convo(&did, &convo)?;
    Ok(Json(json!({ "convo": convo })))
}

/// `social.grain.chat.muteConvo`: the conversation muted by the caller.
pub async fn mute_convo(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, convo) = caller(&app, &headers, &body, MUTE).await?;
    index(&app)?.mute_convo(&did, &convo, true)?;
    answer(&app, &did, &convo)
}

/// `social.grain.chat.unmuteConvo`: the conversation unmuted by the
/// caller.
pub async fn unmute_convo(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let (did, convo) = caller(&app, &headers, &body, UNMUTE).await?;
    index(&app)?.mute_convo(&did, &convo, false)?;
    answer(&app, &did, &convo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_with_no_index_serves_no_conversations() {
        let app = App::bare(grain::env::Ctx::new(grain::env::Env::from_vars(|_| None)));
        let refused = index(&app).err().unwrap();
        assert_eq!(refused.status, axum::http::StatusCode::NOT_IMPLEMENTED);
    }
}
