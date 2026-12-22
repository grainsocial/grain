//! `social.grain.group.setGalleryMode`: an admin of a group sets whether
//! anyone may read its pool, members-only or public, back and forth, once
//! it has one, while its face is anyone's: a secret group, whose face is
//! its members' alone, keeps its galleries members-only.
//!
//! As the Atmosphere Groups spec has it, a space's policy says who reads
//! it: so the mode is the pool's policy's `publicRead`, which Grain sets at
//! the group's host with the session an admin gave it
//! (`com.atproto.space.updateSpace`, [`super::space::Reading::set_pool_public`]),
//! and reads again with the group ([`super::sync`]). Public, every gallery
//! in the pool is anyone's who sees the group, those posted while it was
//! members-only too; members-only again, they are its members' alone. The
//! pool, made once at the group's host ([`super::connect`]), is never
//! deleted: a space deleted is deleted for good. A session given before
//! Grain asked to set the pool's policy ([`super::connect::SET_POOL`]) may
//! not: its admins connect Grain again first.

use crate::App;
use crate::read::Reader;
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// The method, as a service token for it names it in `lxm`.
pub const LXM: &str = "social.grain.group.setGalleryMode";

#[derive(Deserialize)]
struct Setting {
    group: String,
    mode: String,
}

/// What the index says of the group asked of, as the caller stands with it.
struct Standing {
    configures: bool,
    pool: bool,
    public: bool,
    /// Whether the session Grain holds as the group may set its pool's
    /// policy.
    settable: bool,
}

/// Sets whether anyone may read `group`'s pool, for a caller whose roles
/// in it configure it, as the index last read them, where it has a pool;
/// never public for a secret group.
pub async fn set_gallery_mode(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let Some(index) = &app.index else {
        let why = "this server keeps no index";
        let refused = Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
        return Err(refused);
    };
    let did = crate::viewer::writer(&app, &headers, LXM).await?;
    let input: Setting = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{group, mode}}: {e}")))?;
    if !atproto::syntax::is_did(&input.group) {
        return Err(Failure::invalid("group must be a valid did"));
    }
    if !["members", "public"].contains(&input.mode.as_str()) {
        return Err(Failure::invalid("mode must be members or public"));
    }
    let may = index.read(|db| -> rusqlite::Result<Option<Standing>> {
        let reader = Reader {
            db,
            cdn: &app.cdn,
            rankings: &app.rankings,
            viewer: Some(&did),
            service: app.did.as_deref(),
            moderation: app.moderation.as_deref(),
            groups: None,
            public: app.public_url.as_deref(),
            asks: None,
        };
        let Some(g) = reader.group_kept(&input.group)? else {
            return Ok(None);
        };
        Ok(Some(Standing {
            configures: reader.configures(&g, &did)?,
            pool: g.pool,
            public: g.public,
            settable: reader.sets_pool(&g)?,
        }))
    })?;
    let refused = |status, error, why: &str| Err(Failure::new(status, error, why));
    let Some(s) = may else {
        return refused(StatusCode::BAD_REQUEST, "NotFound", "Group not found");
    };
    if !s.configures {
        let why = "only an admin of the group sets its gallery mode";
        return refused(StatusCode::FORBIDDEN, "Forbidden", why);
    }
    if !s.public && input.mode == "public" {
        let why = "the group shows itself to its members alone: its galleries stay members-only";
        return refused(StatusCode::BAD_REQUEST, "SecretGroup", why);
    }
    if !s.pool {
        let why = "the group has no pool: make its galleries members-only at its host first";
        return refused(StatusCode::BAD_REQUEST, "NoPool", why);
    }
    if !s.settable {
        let why = "connect Grain to the group again, at its host, to let Grain change who sees its galleries";
        return refused(StatusCode::BAD_REQUEST, "ConnectAgain", why);
    }
    let public = input.mode == "public";
    let set = async {
        let reading = super::space::Reading::new(&app, &input.group).await?;
        reading.set_pool_public(public).await?;
        super::sync::group_part(&app, &input.group).await
    };
    if let Err(e) = set.await {
        tracing::warn!(group = %input.group, mode = %input.mode, %did, error = %format!("{e:#}"), "a group's gallery mode not set");
        let why = "the group's host did not take the change: try again";
        return refused(StatusCode::BAD_GATEWAY, "UpstreamFailure", why);
    }
    tracing::info!(group = %input.group, mode = %input.mode, %did, "a group's gallery mode set");
    Ok(Json(json!({"mode": input.mode})))
}
