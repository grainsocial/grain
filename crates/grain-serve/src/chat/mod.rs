//! One-to-one conversations on Grain, each a permissioned space of type
//! `social.grain.chat.convo` ([`KIND`]), as docs/chat.md has them: a
//! memberspace on the PDS of the account that started it, its authority,
//! publishing its member list, whose members are the other account,
//! Grain's appview, reading, and Grain's moderation account
//! (`GRAIN_MODERATION_DID`), writing its labels. Each account's messages
//! stay in its own repo in the space.
//!
//! grain-serve is a member, and reads each conversation under its own DID
//! ([`space`]), keeps a copy of it in the index ([`sync`]), answers what it
//! shows of it to whom ([`read`]), and pushes each new message to the
//! accounts it shows to ([`read::pushes`]). Here:
//!
//! - [`AVAILABILITY`], `social.grain.chat.getConvoAvailability`: whether
//!   the viewer can message an account (not themselves, neither blocking
//!   the other, the account taking messages from them, and both their PDSes
//!   serving spaces, [`crate::spaces::support`]), their conversation, the
//!   oldest should each have started one, and Grain's moderation account,
//!   for the client to name a writer in one it starts;
//! - [`UPDATE_READ`], `social.grain.chat.updateRead`: a conversation marked
//!   read by the viewer, up to now, kept for them alone.
//!
//! `listConvos`, `getMessages` and `getUnreadCount` read the index alone,
//! among [`crate::read::METHODS`].

pub mod read;
pub mod space;
pub mod sync;

use crate::App;
use crate::xrpc::Failure;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// A conversation's space type.
pub const KIND: &str = "social.grain.chat.convo";

pub const AVAILABILITY: &str = "social.grain.chat.getConvoAvailability";
pub const UPDATE_READ: &str = "social.grain.chat.updateRead";

/// The longest `convo` `updateRead` takes, as its lexicon bounds it.
const MOST_CONVO_BYTES: usize = 2048;

/// `router` with `getConvoAvailability` and `updateRead`.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router
        .route(
            &format!("/xrpc/{AVAILABILITY}"),
            get(get_convo_availability),
        )
        .route(&format!("/xrpc/{UPDATE_READ}"), post(update_read))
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
        groups: app.groups.as_ref().map(|g| g.browser.as_str()),
        public: app.public_url.as_deref(),
    }
}

/// Whether `did`'s PDS serves spaces, as last found.
async fn serves_spaces(app: &App, did: &str) -> Result<bool, Failure> {
    let pds = grain::identity::resolve_pds(&app.ctx, did).await;
    let pds = pds.map_err(|e| crate::spaces::upstream(format!("finding {did}'s PDS: {e:#}")))?;
    Ok(crate::spaces::support(app, &pds, false).await?.supported)
}

/// `social.grain.chat.getConvoAvailability`.
pub async fn get_convo_availability(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let viewer = crate::viewer::viewer(&app, &headers, AVAILABILITY).await?;
    let viewer = viewer.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    let params = crate::read::checked(AVAILABILITY, &uri)?;
    let member = params.required("member")?.to_string();
    let standing =
        index.read(|db| read::availability::standing(&reader(&app, db, &viewer), &viewer, &member));
    let (mut reason, convo) = standing?;
    if reason.is_none()
        && !(serves_spaces(&app, &viewer).await? && serves_spaces(&app, &member).await?)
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
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Read {
    convo: String,
}

/// `social.grain.chat.updateRead`: the conversation marked read by the
/// caller up to now; refused for one they may not read, or that does not
/// show, as one Grain does not know.
pub async fn update_read(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::writer(&app, &headers, UPDATE_READ).await?;
    let input: Read = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{convo}}: {e}")))?;
    if input.convo.len() > MOST_CONVO_BYTES {
        let why = format!("convo is at most {MOST_CONVO_BYTES} bytes");
        return Err(Failure::invalid(why));
    }
    let view = index.read(|db| read::convo_view(&reader(&app, db, &did), &did, &input.convo))?;
    if view.is_none() {
        return Err(read::convo_not_found());
    }
    index.mark_read(&did, &input.convo)?;
    let view = index.read(|db| read::convo_view(&reader(&app, db, &did), &did, &input.convo))?;
    let view = view.ok_or_else(read::convo_not_found)?;
    Ok(Json(json!({ "convo": view })))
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
