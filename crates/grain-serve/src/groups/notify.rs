//! Hearing of a group's spaces as they change: each credential grain-serve
//! buys for a connected group's space registers its endpoint,
//! [`super::Groups::url`], with a token it signs for that space
//! ([`token`]), and the host tells it there of each change
//! (`com.atproto.space.notifySpaceUpdate`), unsigned, the token its only
//! proof. Before registering, the host asks it to confirm it asked
//! (`com.atproto.space.confirmRegistration`), which it does for a token it
//! signed. atproto-server's [`Notifications`] answers both.
//!
//! What a notice says is read apart from the request ([`apply`]): a
//! member's repo in the pool, again, or gone; anything else of the group,
//! its meta and members spaces and its own labels in the pool. A
//! registration that lapsed is renewed, and the group read whole, as is
//! one whose space was deleted.

use super::Groups;
use crate::App;
use atproto::space::{NotifySpaceUpdate, SpaceRef, SpaceUpdate, WriterUpdate, notify_token};
use atproto_server::space::Notifications;
use std::sync::Arc;

/// The token grain-serve registers for `space` with.
pub fn token(groups: &Groups, space: &str) -> String {
    notify_token(&groups.secret, space)
}

/// The notify endpoint of `app`'s groups, if it reads any: notices taken
/// for spaces whose token is [`token`], each read apart ([`apply`]).
pub fn notifications(app: &Arc<App>) -> Option<Notifications> {
    let groups = app.groups.clone()?;
    let tokens = move |space: &SpaceRef| Some(token(&groups, &space.to_string()));
    let app = app.clone();
    let updated = move |told: NotifySpaceUpdate| {
        let app = app.clone();
        async move {
            tokio::spawn(async move {
                let space = told.space.to_string();
                if let Err(e) = apply(&app, &told.space, &told.update).await {
                    tracing::info!(%space, error = %format!("{e:#}"), "a space's notice failed to apply");
                }
            });
            Ok(())
        }
    };
    Some(Notifications::new(tokens, updated))
}

/// Reads what `update`, a notice of a change to `space`, says changed. A
/// notice of a kind not known says nothing.
pub async fn apply(app: &App, space: &SpaceRef, update: &SpaceUpdate) -> anyhow::Result<()> {
    let group = space.authority.as_str();
    let connected = app.index.as_ref().map(|i| i.group_session(group));
    if !matches!(connected, Some(Ok(Some(_)))) {
        return Ok(());
    }
    match update {
        SpaceUpdate::Writer(w) if space.kind == super::POOL && w.repo() != group => {
            let gone = matches!(w, WriterUpdate::Removed(_));
            super::sync::pool_repo(app, group, w.repo(), gone).await
        }
        SpaceUpdate::Writer(_) => super::sync::group_part(app, group).await,
        // A registration lapsed or a space gone: what was missed is read
        // whole, the space's registration made again as it goes.
        SpaceUpdate::RegistrationExpired { .. } | SpaceUpdate::SpaceDeleted => {
            let held = |g: &Arc<Groups>| g.credentials.forget_space(&space.to_string());
            app.groups.iter().for_each(held);
            super::sync::group(app, group).await
        }
        SpaceUpdate::Other(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert_ne!(token(&groups, a), token(&groups, b));
        // As grain-serve made them before atproto did: what hosts were
        // registered with still holds.
        let mac = crate::cdn::hmac_sha256(&groups.secret, &[a.as_bytes()]);
        use base64::Engine;
        let before = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac);
        assert_eq!(token(&groups, a), before);
    }

    #[tokio::test]
    async fn notices_are_taken_only_for_registrations_of_ours() {
        use crate::groups::session::tests::{app, session};
        assert!(notifications(&Arc::new(app(false, true))).is_none());
        let app = Arc::new(app(true, true));
        let notifications = notifications(&app).unwrap();
        let space = "at:space/did:plc:g/x.y.z/self";
        let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": "3l2fhtq5xwk2a"});
        let body = json!({"space": space, "token": "t", "update": lapsed});
        let refused = notifications.notify(&body).await.unwrap_err();
        assert_eq!(refused.status, axum::http::StatusCode::BAD_REQUEST);
        // A group not connected: nothing to read.
        let named = SpaceRef::parse(space).unwrap();
        let update = SpaceUpdate::from_json(&lapsed).unwrap();
        apply(&app, &named, &update).await.unwrap();
        // A connected group whose host is gone: a lapsed registration
        // reads it whole, which fails, after the notice is taken.
        let group = "did:web:127.0.0.1%3A1";
        let lasting = session(group, grain::keys::now_secs() + 3600);
        let index = app.index.as_ref().unwrap();
        index.connect_group(&lasting, "atproto", None).unwrap();
        let space = format!("at:space/{group}/org.atgrp.meta/self");
        let named = SpaceRef::parse(&space).unwrap();
        assert!(apply(&app, &named, &update).await.is_err());
        // A kind it does not know, though it ends as one it does, reads
        // nothing: no read of the group, which would fail.
        let unknown = json!({"$type": "com.example.space#registrationExpired"});
        let unknown = SpaceUpdate::from_json(&unknown).unwrap();
        apply(&app, &named, &unknown).await.unwrap();
        let groups = app.groups.as_ref().unwrap();
        let body = json!({"space": space, "token": token(groups, &space), "update": lapsed});
        notifications.notify(&body).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
