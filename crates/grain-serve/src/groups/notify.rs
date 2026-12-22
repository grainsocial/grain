//! Hearing of a group's spaces as they change: each credential grain-serve
//! buys for a connected group's space registers its notify endpoint
//! ([`crate::spaces::sync`]), and the host tells it there of each change,
//! which is read here ([`apply`]): a member's repo in the pool or the
//! forum, again, or gone; anything else of the group, its meta and
//! members spaces and its own labels in the pool and the forum. A
//! registration that lapsed is renewed, and the group read whole, as is
//! one whose space was deleted.

use crate::App;
use crate::spaces::sync::revision;
use atproto::space::{SpaceRef, SpaceUpdate};

/// Reads what `update`, a notice of a change to `space`, a group's, says
/// changed. A notice of a kind not known says nothing; one that came
/// after a notice grain-serve missed ([`crate::spaces::sync::Syncer::missed`])
/// reads the group whole.
pub async fn apply(app: &App, space: &SpaceRef, update: &SpaceUpdate) -> anyhow::Result<()> {
    let group = space.authority.as_str();
    let connected = app.index.as_ref().map(|i| i.group_session(group));
    if !matches!(connected, Some(Ok(Some(_)))) {
        return Ok(());
    }
    let named = space.to_string();
    let missed = app
        .groups
        .as_ref()
        .is_some_and(|g| g.spaces.missed(&named, update));
    match update {
        SpaceUpdate::Other(_) => Ok(()),
        SpaceUpdate::Writer(w) if !missed && space.kind == super::POOL && w.repo() != group => {
            super::sync::pool_repo(app, group, w.repo()).await
        }
        SpaceUpdate::Writer(w)
            if !missed && space.kind == grain::space::FORUM && w.repo() != group =>
        {
            super::sync::forum_repo(app, group, w.repo()).await
        }
        SpaceUpdate::Writer(_) if !missed => super::sync::group_part(app, group).await,
        // A registration lapsed, a space gone, or a notice after one
        // missed: what was missed is read whole, the space's registration
        // made again as it goes, and the space then taken as at the
        // notice's revision.
        _ => {
            app.groups
                .iter()
                .for_each(|g| g.spaces.credentials.forget_space(&named));
            super::sync::group(app, group).await?;
            if let (Some(groups), Some(rev)) = (&app.groups, revision(update)) {
                groups.spaces.seen(&named, rev);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spaces::sync::notifications;
    use serde_json::json;
    use std::sync::Arc;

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
        let token = groups.spaces.token(&space);
        let body = json!({"space": space, "token": token, "update": lapsed});
        notifications.notify(&body).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
