//! `social.grain.group.refreshStanding`: a group read again from its host
//! before the caller is told where they stand in it.
//!
//! Joining, leaving, asking to join and cancelling a request happen at the
//! group's host (`org.atgrp.*`), and the index learns of them only as the
//! host tells grain-serve ([`super::notify`]), which may come after the
//! client reads the group's profile again. A client calls this after the
//! host's method, as grain.social's views do through HUD's `call.then`,
//! so the read that follows sees what it did. A group not connected is
//! not read, as Grain reads nothing of its roster: the answer is the
//! index's as it is. Anyone signed in may call it on any group, so a call
//! made while the group is read waits for a read begun after it rather
//! than starting another ([`super::sync::Reads`]).

use super::sync;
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
pub const LXM: &str = "social.grain.group.refreshStanding";

#[derive(Deserialize)]
struct Asked {
    group: String,
}

/// Reads `group` again from its host where Grain is connected to it, then
/// answers where the caller stands in it, as the index then has it.
pub async fn refresh_standing(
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
    let input: Asked = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{group}}: {e}")))?;
    let group = input.group.as_str();
    if !atproto::syntax::is_did(group) {
        return Err(Failure::invalid("group must be a valid did"));
    }
    let connected = app.groups.is_some() && index.group_session(group)?.is_some();
    let read = match connected {
        true => sync::group_part(&app, group).await,
        false => Ok(()),
    };
    if let Err(e) = read {
        let why = format!("{e:#}");
        tracing::info!(%group, %did, error = %why, "a group failed to be read for a standing");
        return Err(crate::spaces::upstream(why));
    }
    let standing = index.read(|db| {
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
        reader.standing(group, &did)
    })?;
    Ok(Json(
        json!({"member": standing.member, "pending": standing.pending}),
    ))
}
