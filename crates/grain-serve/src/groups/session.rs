//! The session as a group that its admin gave Grain at the group's host
//! ([`super::connect`]), as the index keeps it (`group_session`): its
//! tokens and the DPoP key they are bound to, what the host granted, and
//! who approved it. Refreshed as the web's sessions are
//! ([`crate::login::session`]), by atproto-client's client, one refresh a
//! group at a time: when about to lapse, or when the host refused its
//! access token, as a refresh token is spent once and a second refresh
//! with it ends the grant. A refresh the host refuses, as it refuses one
//! revoked, ends it ([`oauth::Error::ends_session`]): the group is not
//! connected, and is read again as such ([`end`]).

use super::Groups;
use crate::App;
use crate::index::Index;
use crate::login::store_error;
use anyhow::{Result, bail};
use atproto_client::oauth::{self, SessionStore, StoreError};
use atproto_client::space;
use grain::session::Session;
use std::sync::Arc;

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
    /// Whether `e` is, or was caused by, a session ending: on its own, or
    /// as a space read's failure to get a delegation token
    /// (`space::Error::Delegation`).
    pub fn of(e: &anyhow::Error) -> bool {
        let delegation = e
            .downcast_ref::<space::Error>()
            .and_then(space::Error::delegation);
        e.is::<Ended>() || delegation.is_some_and(|d| d.is::<Ended>())
    }
}

/// The sessions as groups Grain keeps (`group_session`), as the client
/// refreshes and revokes them: a session refreshed once its group is no
/// longer connected is not kept again, but refused [`StoreError::Ended`].
pub(crate) struct Connected(pub(crate) Arc<Index>);

impl SessionStore for Connected {
    fn get(&self, group: &str) -> Result<Option<oauth::Session>, StoreError> {
        let kept = self.0.group_session(group).map_err(store_error)?;
        Ok(kept.and_then(|k| k.session.oauth().cloned()))
    }

    fn put(&self, group: &str, session: &oauth::Session) -> Result<(), StoreError> {
        let kept = self.0.group_session(group).map_err(store_error)?;
        let Some(mut kept) = kept.map(|k| k.session) else {
            return Err(StoreError::Ended);
        };
        let Some(granted) = kept.oauth_mut() else {
            return Err(StoreError::Ended);
        };
        *granted = session.clone();
        match self.0.refresh_group_session(&kept).map_err(store_error)? {
            true => Ok(()),
            false => Err(StoreError::Ended),
        }
    }

    fn forget(&self, group: &str) -> Result<(), StoreError> {
        self.0
            .disconnect_group(group)
            .map(drop)
            .map_err(store_error)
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
    fresh_in(index, groups, group, refused).await
}

/// [`fresh`], of the groups `groups` reads into `index`.
pub async fn fresh_in(
    index: &Arc<Index>,
    groups: &Groups,
    group: &str,
    refused: Option<&str>,
) -> Result<Option<Session>> {
    let Some(stored) = index.group_session(group)?.map(|k| k.session) else {
        return Ok(None);
    };
    if !stored.expiring() && refused != Some(stored.access_jwt()) {
        return Ok(Some(stored));
    }
    if stored.oauth().is_none() {
        bail!("a group session not by OAuth");
    }
    let client = groups.client.clone();
    let client = client.sessions(Arc::new(Connected(index.clone())));
    // Whoever refreshed while this waited left a session that lasts.
    let refreshed = match refused {
        Some(token) => client.refused(group, token).await,
        None => client.session(group).await,
    };
    match refreshed {
        Ok(_) => Ok(index.group_session(group)?.map(|k| k.session)),
        // Disconnected while it was refreshed, it stays so.
        Err(oauth::Error::Ended(_) | oauth::Error::NoSession(_)) => Ok(None),
        Err(e) if e.ends_session() => {
            tracing::info!(%group, error = %e, "a group's session refused");
            end_in(Some(index), Some(groups), group)?;
            Err(Ended.into())
        }
        Err(e) => Err(anyhow::Error::from(e).context("refreshing a group's session")),
    }
}

/// Ends Grain's session as `group`: forgets it, and the credentials it
/// bought. The group is not connected until an admin connects it again;
/// the caller reads it again as such.
pub fn end(app: &App, group: &str) -> Result<()> {
    end_in(app.index.as_deref(), app.groups.as_deref(), group)
}

fn end_in(index: Option<&Index>, groups: Option<&Groups>, group: &str) -> Result<()> {
    if let Some(index) = index
        && index.disconnect_group(group)?
    {
        tracing::info!(%group, "a group is no longer connected");
    }
    groups.iter().for_each(|g| g.forget_credentials(group));
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::groups::Groups;
    use base64::Engine;
    use grain::env::Ctx;
    use grain::session::Grant;

    /// A server reading groups, with an index, or without either.
    pub(crate) fn app(groups: bool, index: bool) -> App {
        // Nothing here is to be asked of the network.
        let env = grain::env::Env::from_vars(|k| match k {
            "GRAIN_ALLOW_PRIVATE" => Some("1".into()),
            "GRAIN_PLC_URL" => Some("http://127.0.0.1:1".into()),
            "GRAIN_CACHE_DIR" => Some(
                std::env::temp_dir()
                    .join("grain-serve-tests")
                    .display()
                    .to_string(),
            ),
            _ => None,
        });
        let key = grain::crypto::P256Key::generate();
        let ctx = Ctx::new(env);
        let made = Groups::new(&ctx, "http://127.0.0.1:1", key, b"s");
        App {
            index: index.then(|| Arc::new(Index::memory().unwrap())),
            groups: groups.then_some(Arc::new(made)),
            ..App::bare(ctx)
        }
    }

    /// A session as `did`, not by OAuth, its access token lapsing at `exp`.
    pub(crate) fn session(did: &str, exp: u64) -> Session {
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::json!({ "exp": exp }).to_string());
        Session {
            did: did.into(),
            handle: "g.test".into(),
            grant: Grant::Password {
                service: String::new(),
                access_jwt: format!("e30.{claims}.sig"),
                refresh_jwt: "refresh".into(),
            },
        }
    }

    /// A session as `did` by OAuth, its access token `access`.
    fn by_oauth(did: &str, access: &str) -> Session {
        let session = oauth::Session {
            did: did.into(),
            pds: "http://127.0.0.1:1".into(),
            issuer: "http://127.0.0.1:1".into(),
            client_id: "https://grain.test/client.json".into(),
            key: atproto::jose::b64(grain::crypto::P256Key::generate().to_bytes()),
            access_token: access.into(),
            refresh_token: Some("refresh".into()),
            scope: "atproto".into(),
            expires_at: Some(0),
            endpoints: None,
        };
        let grant = Grant::OAuth {
            session,
            asked: None,
        };
        Session {
            did: did.into(),
            handle: "g.test".into(),
            grant,
        }
    }

    #[test]
    fn sessions_are_refreshed_only_while_connected() {
        let index = Arc::new(Index::memory().unwrap());
        let kept = Connected(index.clone());
        let first = by_oauth("did:plc:g", "1");
        let refreshed = by_oauth("did:plc:g", "2").oauth().unwrap().clone();
        assert_eq!(kept.get("did:plc:g").unwrap(), None);
        let ended = kept.put("did:plc:g", &refreshed).unwrap_err();
        assert!(matches!(ended, StoreError::Ended), "not connected");
        index.connect_group(&first, "atproto", None).unwrap();
        assert_eq!(kept.get("did:plc:g").unwrap().as_ref(), first.oauth());
        kept.put("did:plc:g", &refreshed).unwrap();
        let now = index.group_session("did:plc:g").unwrap().unwrap();
        assert_eq!(
            (now.session.access_jwt(), now.scope.as_str()),
            ("2", "atproto")
        );
        kept.forget("did:plc:g").unwrap();
        assert!(index.group_session("did:plc:g").unwrap().is_none());
        // One not by OAuth is no session of the client's to keep over.
        index
            .connect_group(&session("did:plc:g", 0), "atproto", None)
            .unwrap();
        assert_eq!(kept.get("did:plc:g").unwrap(), None);
        let ended = kept.put("did:plc:g", &refreshed).unwrap_err();
        assert!(matches!(ended, StoreError::Ended));
    }

    #[test]
    fn an_ended_session_says_so() {
        let e = anyhow::Error::from(Ended);
        assert!(Ended::of(&e));
        assert_eq!(e.to_string(), "the group's session with Grain has ended");
        // Still known inside a space read that could get no token for it.
        let read = space::Error::Delegation(Box::new(Ended));
        assert!(Ended::of(&anyhow::Error::from(read).context("reading")));
        let other = space::Error::Delegation("no route".into());
        assert!(!Ended::of(&anyhow::Error::from(other)));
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
        let refused = fresh(&app, "did:plc:g", Some(lasting.access_jwt())).await;
        assert!(refused.unwrap_err().to_string().contains("not by OAuth"));
        // One its host cannot be found for is kept, to try again.
        index
            .connect_group(&by_oauth("did:plc:g", "x"), "atproto", None)
            .unwrap();
        let failed = fresh(&app, "did:plc:g", None).await.unwrap_err();
        assert!(!Ended::of(&failed), "{failed:#}");
        assert!(index.group_session("did:plc:g").unwrap().is_some());
        // Ending a group not connected ends nothing.
        end(&app, "did:plc:other").unwrap();
        end(&app, "did:plc:g").unwrap();
        assert!(index.group_session("did:plc:g").unwrap().is_none());
    }
}
