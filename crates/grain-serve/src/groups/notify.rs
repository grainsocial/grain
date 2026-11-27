//! Hearing of a group's spaces as they change: each credential grain-serve
//! buys for a connected group's space registers its endpoint,
//! [`super::Groups::url`], with a token it signs for that space
//! ([`token`]), and the host tells it there of each change
//! (`com.atproto.space.notifySpaceUpdate`), unsigned, the token its only
//! proof. Before registering, the host asks it to confirm it asked
//! (`com.atproto.space.confirmRegistration`), which it does for a token it
//! signed.
//!
//! What a notice says is read at once ([`apply`]): a member's repo in the
//! pool, again, or gone; anything else of the group, its meta and members
//! spaces and its own labels in the pool. A registration that lapsed is
//! renewed, and the group read whole, as is one whose space was deleted.

use super::Groups;
use crate::App;
use crate::xrpc::Failure;
use atproto::space::SpaceRef;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::sync::Arc;

/// The method a host asks to confirm a registration with.
pub const CONFIRM: &str = "com.atproto.space.confirmRegistration";
/// The method a host tells of a change with.
pub const UPDATE: &str = "com.atproto.space.notifySpaceUpdate";

/// The token grain-serve registers for `space` with.
pub fn token(groups: &Groups, space: &str) -> String {
    let mac = crate::cdn::hmac_sha256(&groups.secret, &[space.as_bytes()]);
    URL_SAFE_NO_PAD.encode(mac)
}

/// Whether `token` is the one grain-serve registers for `space` with.
fn ours(groups: &Groups, space: &str, token: &str) -> bool {
    let want = self::token(groups, space);
    // As long as each other: no early return on the first difference.
    want.len() == token.len()
        && want
            .bytes()
            .zip(token.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0
}

/// The body's `space` and `token`, if they are a registration of ours.
fn registered<'a>(app: &App, body: &'a Value) -> Result<&'a str, Failure> {
    let groups = app.groups.as_deref().ok_or_else(|| {
        let why = "this server reads no groups";
        Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why)
    })?;
    let space = body["space"].as_str().unwrap_or_default();
    let token = body["token"].as_str().unwrap_or_default();
    if space.is_empty() || !ours(groups, space, token) {
        return Err(Failure::invalid("not a registration of this server's"));
    }
    Ok(space)
}

/// `com.atproto.space.confirmRegistration`: echoes the challenge for a
/// registration grain-serve asked for.
pub async fn confirm_registration(
    State(app): State<Arc<App>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Failure> {
    registered(&app, &body)?;
    let challenge = body["challenge"].as_str().unwrap_or_default();
    Ok(Json(json!({ "challenge": challenge })))
}

/// `com.atproto.space.notifySpaceUpdate`: takes a notice of a change to a
/// space grain-serve registered for, and reads what it says apart from the
/// request ([`apply`]).
pub async fn notify_space_update(
    State(app): State<Arc<App>>,
    Json(body): Json<Value>,
) -> Result<StatusCode, Failure> {
    let space = registered(&app, &body)?.to_string();
    let update = body["update"].clone();
    tokio::spawn(async move {
        if let Err(e) = apply(&app, &space, &update).await {
            tracing::info!(%space, error = %format!("{e:#}"), "a space's notice failed to apply");
        }
    });
    Ok(StatusCode::OK)
}

/// Reads what `update`, a notice of a change to `space`, says changed.
pub async fn apply(app: &App, space: &str, update: &Value) -> anyhow::Result<()> {
    let Ok(named) = SpaceRef::parse(space) else {
        return Ok(());
    };
    let (group, kind) = (named.authority.as_str(), named.kind.as_str());
    let connected = app.index.as_ref().map(|i| i.group_session(group));
    if !matches!(connected, Some(Ok(Some(_)))) {
        return Ok(());
    }
    let kind_of = update["$type"].as_str().unwrap_or_default();
    let repo = update["repo"].as_str();
    match (kind_of.rsplit_once('#').map(|(_, k)| k), repo) {
        (Some("repoWrite" | "repoRemoved"), Some(repo)) if kind == super::POOL && repo != group => {
            let gone = kind_of.ends_with("#repoRemoved");
            super::sync::pool_repo(app, group, repo, gone).await
        }
        (Some("repoWrite" | "repoRemoved"), _) => super::sync::group_part(app, group).await,
        // A registration lapsed or a space gone: what was missed is read
        // whole, the space's registration made again as it goes.
        _ => {
            let held = |g: &Arc<Groups>| drop(g.credentials.lock().unwrap().remove(space));
            app.groups.iter().for_each(held);
            super::sync::group(app, group).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_of_one_space() {
        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        let groups = Groups::new(
            &ctx,
            "https://grain.test",
            grain::crypto::P256Key::generate(),
            b"s",
        );
        let (a, b) = (
            "at:space/did:plc:g/x.y.z/self",
            "at:space/did:plc:h/x.y.z/self",
        );
        assert!(ours(&groups, a, &token(&groups, a)));
        assert!(!ours(&groups, b, &token(&groups, a)));
        assert!(!ours(&groups, a, ""));
    }

    #[tokio::test]
    async fn notices_are_taken_only_for_registrations_of_ours() {
        use crate::groups::session::tests::{app, session};
        let body = json!({"space": "at:space/did:plc:g/x.y.z/self", "token": "t"});
        let none = Arc::new(app(false, true));
        let refused = confirm_registration(State(none), Json(body.clone())).await;
        assert_eq!(refused.unwrap_err().status, StatusCode::NOT_IMPLEMENTED);
        let app = Arc::new(app(true, true));
        let refused = notify_space_update(State(app.clone()), Json(body)).await;
        assert_eq!(refused.unwrap_err().status, StatusCode::BAD_REQUEST);
        // Not a space, or a group not connected: nothing to read.
        apply(&app, "nonsense", &json!({})).await.unwrap();
        apply(&app, "at:space/did:plc:g/x.y.z/self", &json!({}))
            .await
            .unwrap();
        // A connected group whose host is gone: a lapsed registration
        // reads it whole, which fails, after the notice is taken.
        let group = "did:web:127.0.0.1%3A1";
        let lasting = session(group, grain::keys::now_secs() + 3600);
        let index = app.index.as_ref().unwrap();
        index.connect_group(&lasting, "atproto", None).unwrap();
        let space = format!("at:space/{group}/org.atgrp.meta/self");
        let lapsed = json!({"$type": "com.atproto.space.defs#registrationExpired"});
        assert!(apply(&app, &space, &lapsed).await.is_err());
        let groups = app.groups.as_ref().unwrap();
        let body = json!({"space": space, "token": token(groups, &space), "update": lapsed});
        let taken = notify_space_update(State(app.clone()), Json(body)).await;
        assert_eq!(taken.unwrap(), StatusCode::OK);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
