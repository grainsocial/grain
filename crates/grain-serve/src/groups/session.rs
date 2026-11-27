//! The session as a group that its admin gave Grain at the group's host
//! ([`super::connect`]), as the index keeps it (`group_session`): its
//! tokens and the DPoP key they are bound to, what the host granted, and
//! who approved it. Refreshed as the web's sessions are
//! ([`crate::login::session`]): when about to lapse, or when the host
//! refused its access token, one refresh a group at a time, as a refresh
//! token is spent once and a second refresh with it ends the grant. A
//! refresh the host refuses, as it refuses one revoked, ends it: the group
//! is not connected, and is read again as such ([`end`]).

use crate::App;
use anyhow::{Result, anyhow};
use grain::env::Ctx;
use grain::oauth;
use grain::session::Session;

/// A group's session ended: its host refused it, as one revoked or whose
/// approving member is gone. The group is no longer connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended;

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the group's session with Grain has ended")
    }
}

impl std::error::Error for Ended {}

impl Ended {
    /// Whether `e` is, or was caused by, a session ending.
    pub fn of(e: &anyhow::Error) -> bool {
        e.downcast_ref::<Ended>().is_some()
    }
}

/// `app`'s context, asking every host only as [`atproto_client::guard`] allows.
pub fn guarded(app: &App) -> Ctx {
    Ctx {
        http: app.ctx.guarded_http.clone(),
        ..app.ctx.clone()
    }
}

/// The session as `group` Grain keeps, with an access token that lasts
/// the call: refreshed if it is about to lapse, or if its access token is
/// still `refused`, one its host just refused. None for a group not
/// connected; [`Ended`] for one whose host refused the refresh, which
/// [`end`]s it.
pub async fn fresh(app: &App, group: &str, refused: Option<&str>) -> Result<Option<Session>> {
    let (Some(index), Some(groups)) = (&app.index, &app.groups) else {
        return Ok(None);
    };
    // One at a time: whoever refreshed while this waited left a session
    // that lasts.
    let lock = groups.refreshing.of(group);
    let _turn = lock.lock().await;
    let Some(stored) = index.group_session(group)?.map(|k| k.session) else {
        return Ok(None);
    };
    if !stored.expiring() && refused != Some(stored.access_jwt.as_str()) {
        return Ok(Some(stored));
    }
    let o = stored
        .oauth
        .as_ref()
        .ok_or_else(|| anyhow!("a group session not by OAuth"))?;
    match oauth::refresh(&guarded(app), &groups.client, &stored, o).await {
        // Disconnected while it was refreshed, it stays so.
        Ok(fresh) => Ok(index.refresh_group_session(&fresh)?.then_some(fresh)),
        Err(e) if oauth::Refused::of(&e).is_some() => {
            tracing::info!(%group, error = %format!("{e:#}"), "a group's session refused");
            end(app, group)?;
            Err(Ended.into())
        }
        Err(e) => Err(e.context("refreshing a group's session")),
    }
}

/// Ends Grain's session as `group`: forgets it, and the credentials it
/// bought. The group is not connected until an admin connects it again;
/// the caller reads it again as such.
pub fn end(app: &App, group: &str) -> Result<()> {
    if let Some(index) = &app.index
        && index.disconnect_group(group)?
    {
        tracing::info!(%group, "a group is no longer connected");
    }
    app.groups.iter().for_each(|g| g.forget_credentials(group));
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::groups::Groups;
    use crate::index::Index;
    use base64::Engine;
    use std::sync::Arc;

    /// A server reading groups, with an index, or without either.
    pub(crate) fn app(groups: bool, index: bool) -> App {
        let env = grain::env::Env::from_vars(|k| (k == "GRAIN_ALLOW_PRIVATE").then(|| "1".into()));
        let key = grain::crypto::P256Key::generate();
        App {
            index: index.then(|| Arc::new(Index::memory().unwrap())),
            groups: groups.then(|| Arc::new(Groups::new("http://127.0.0.1:1", key, b"s"))),
            ..App::bare(Ctx::new(env))
        }
    }

    /// A session as `did`, not by OAuth, its access token lapsing at `exp`.
    pub(crate) fn session(did: &str, exp: u64) -> Session {
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::json!({ "exp": exp }).to_string());
        Session {
            did: did.into(),
            handle: "g.test".into(),
            service: String::new(),
            access_jwt: format!("e30.{claims}.sig"),
            refresh_jwt: "refresh".into(),
            oauth: None,
        }
    }

    #[test]
    fn an_ended_session_says_so() {
        let e = anyhow::Error::from(Ended);
        assert!(Ended::of(&e));
        assert_eq!(e.to_string(), "the group's session with Grain has ended");
    }

    #[tokio::test]
    async fn a_session_is_kept_until_it_lapses_or_is_refused() {
        assert!(
            fresh(&app(false, true), "did:plc:g", None)
                .await
                .unwrap()
                .is_none()
        );
        let app = app(true, true);
        let index = app.index.as_ref().unwrap();
        assert!(
            fresh(&app, "did:plc:g", None).await.unwrap().is_none(),
            "not connected"
        );
        let lasting = session("did:plc:g", grain::keys::now_secs() + 3600);
        index.connect_group(&lasting, "atproto", None).unwrap();
        let got = fresh(&app, "did:plc:g", None).await.unwrap();
        assert_eq!(got, Some(lasting.clone()));
        // Refused by its host, it is refreshed, which only OAuth's may be.
        let refused = fresh(&app, "did:plc:g", Some(&lasting.access_jwt)).await;
        assert!(refused.unwrap_err().to_string().contains("not by OAuth"));
        // Ending a group not connected ends nothing.
        end(&app, "did:plc:other").unwrap();
        end(&app, "did:plc:g").unwrap();
        assert!(index.group_session("did:plc:g").unwrap().is_none());
    }
}
