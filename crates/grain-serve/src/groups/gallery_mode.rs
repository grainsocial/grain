//! `social.grain.group.setGalleryMode`: an admin of a group sets its
//! gallery mode, members-only or public, back and forth, once it has a
//! pool, while its face is anyone's: a secret group, whose face is its
//! members' alone, keeps its galleries members-only.
//!
//! The pool, the space a group's members-only galleries are in, is made
//! once, at the group's host ([`super::connect`]), and never deleted: a
//! space deleted is deleted for good, and closing it to writes would take
//! its writers out of it. Which way new galleries go is Grain's to say,
//! as an app chooses what of a space it shows, so it is kept in the index
//! (`group_galleries`, [`crate::index::Index::set_gallery_mode`]). The
//! galleries already in the group stay as they were either way: its
//! public ones to anyone who sees it, its pool's to its members.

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

/// Sets where `group`'s new galleries go, for a caller whose roles in it
/// configure it, as the index last read them, where it has a pool; never
/// public for a secret group.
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
    let may = index.read(|db| -> rusqlite::Result<Option<(bool, bool, bool)>> {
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
        Ok(Some((reader.configures(&g, &did)?, g.pool, g.public)))
    })?;
    match may {
        None => {
            let why = "Group not found";
            Err(Failure::new(StatusCode::BAD_REQUEST, "NotFound", why))
        }
        Some((false, _, _)) => {
            let why = "only an admin of the group sets its gallery mode";
            Err(Failure::new(StatusCode::FORBIDDEN, "Forbidden", why))
        }
        Some((true, _, false)) if input.mode == "public" => {
            let why =
                "the group shows itself to its members alone: its galleries stay members-only";
            Err(Failure::new(StatusCode::BAD_REQUEST, "SecretGroup", why))
        }
        Some((true, false, _)) => {
            let why = "the group has no members-only pool: make its galleries members-only at its host first";
            Err(Failure::new(StatusCode::BAD_REQUEST, "NoPool", why))
        }
        Some((true, true, _)) => {
            index.set_gallery_mode(&input.group, &input.mode, &did)?;
            tracing::info!(group = %input.group, mode = %input.mode, %did, "a group's gallery mode set");
            Ok(Json(json!({"mode": input.mode})))
        }
    }
}
