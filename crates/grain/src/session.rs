//! Sessions, from an OAuth login or an app password: what lets calls to an
//! account's PDS in, and, for the command line, kept per DID under the
//! config directory and refreshed in place.
//!
//! An OAuth session is atproto-client's ([`login::Session`]), held here
//! beside its account's handle, as an app password's is
//! ([`password::Session`]); the command line's files are its clients'
//! store of both ([`Files`]), each kept under its account's DID. A
//! session grain kept before it moved onto atproto-client still reads as
//! one ([`Before`]).

use crate::env::Ctx;
use crate::identity;
use crate::oauth;
use crate::store::{self, Lock};
use crate::telemetry::xrpc;
use anyhow::{Context, Result, bail};
use atproto::jose;
use atproto_client::identity::Identity;
use atproto_client::oauth::{self as login, SessionStore, StoreError};
use atproto_client::password;
use atproto_client::service_auth;
use atproto_client::xrpc::Auth;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A session, and the account it is of.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(from = "Stored")]
pub struct Session {
    pub did: String,
    pub handle: String,
    pub grant: Grant,
}

/// What a session calls its account's PDS with. An OAuth session is far
/// the larger, and the common one: boxing it would change every match
/// on it for no gain.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Grant {
    /// An app password's tokens, from the PDS `service`.
    Password {
        service: String,
        access_jwt: String,
        refresh_jwt: String,
    },
    /// An OAuth login's, and the scope grain asked for, where the client
    /// ID it was granted to does not name it ([`oauth::behind`]).
    #[serde(rename = "oauth")]
    OAuth {
        session: login::Session,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asked: Option<String>,
    },
}

impl Session {
    /// The OAuth session it is, if it is one.
    pub fn oauth(&self) -> Option<&login::Session> {
        match &self.grant {
            Grant::OAuth { session, .. } => Some(session),
            Grant::Password { .. } => None,
        }
    }

    /// The OAuth session it is, to change, if it is one.
    pub fn oauth_mut(&mut self) -> Option<&mut login::Session> {
        match &mut self.grant {
            Grant::OAuth { session, .. } => Some(session),
            Grant::Password { .. } => None,
        }
    }

    /// The app-password session it is, if it is one.
    pub fn password(&self) -> Option<password::Session> {
        match &self.grant {
            Grant::Password {
                service,
                access_jwt,
                refresh_jwt,
            } => Some(password::Session {
                did: self.did.clone(),
                handle: self.handle.clone(),
                pds: service.clone(),
                access_jwt: access_jwt.clone(),
                refresh_jwt: refresh_jwt.clone(),
            }),
            Grant::OAuth { .. } => None,
        }
    }

    /// The account's PDS, which its tokens are for.
    pub fn service(&self) -> &str {
        match &self.grant {
            Grant::Password { service, .. } => service,
            Grant::OAuth { session, .. } => &session.pds,
        }
    }

    /// Its access token.
    pub fn access_jwt(&self) -> &str {
        match &self.grant {
            Grant::Password { access_jwt, .. } => access_jwt,
            Grant::OAuth { session, .. } => &session.access_token,
        }
    }

    /// What lets this session's requests in: an OAuth session's access
    /// token proved with its DPoP key, with the nonces PDSes last sent
    /// ([`oauth::NONCES`]); else the bare token, as an app password's, or
    /// an OAuth one's whose key does not read.
    pub fn auth(&self) -> Auth {
        match self.oauth().map(|s| s.auth(&oauth::NONCES)) {
            Some(Ok(auth)) => auth,
            _ => Auth::bearer(self.access_jwt()),
        }
    }

    /// A service token from this session's PDS for calling `lxm` on the
    /// service `aud`, good until `exp` (seconds since the epoch, an hour
    /// from now at most) if given, else for the PDS's minute.
    pub async fn service_token(
        &self,
        ctx: &Ctx,
        aud: &str,
        lxm: &str,
        exp: Option<u64>,
    ) -> Result<String> {
        let pds = xrpc(ctx.http.clone(), self.service());
        Ok(service_auth::token(&pds, &self.auth(), aud, Some(lxm), exp).await?)
    }

    /// Whether the access token is to be refreshed before a call, as
    /// atproto-client's clients judge it ([`login::stale`],
    /// [`password::stale`]).
    pub fn expiring(&self) -> bool {
        let now = crate::keys::now_secs();
        match &self.grant {
            Grant::OAuth { session, .. } => login::stale(session, now),
            Grant::Password { .. } => self.password().is_some_and(|s| password::stale(&s, now)),
        }
    }
}

impl From<password::Session> for Session {
    fn from(session: password::Session) -> Session {
        let password::Session {
            did,
            handle,
            pds,
            access_jwt,
            refresh_jwt,
        } = session;
        let grant = Grant::Password {
            service: pds,
            access_jwt,
            refresh_jwt,
        };
        Session { did, handle, grant }
    }
}

/// A session as it is read: as kept now, or as kept before.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Now {
        did: String,
        handle: String,
        grant: Grant,
    },
    Before(Before),
}

impl From<Stored> for Session {
    fn from(stored: Stored) -> Session {
        match stored {
            Stored::Now { did, handle, grant } => Session { did, handle, grant },
            Stored::Before(before) => before.into(),
        }
    }
}

/// A session as grain kept one before it moved onto atproto-client, in
/// the command line's files and grain-serve's index: its tokens beside its
/// PDS, and an OAuth one's key and server under `oauth`. The endpoints it
/// kept are left, as the client finds them again from the account.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Before {
    did: String,
    handle: String,
    #[serde(default)]
    service: String,
    access_jwt: String,
    refresh_jwt: String,
    oauth: Option<BeforeOAuth>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BeforeOAuth {
    /// The DPoP key's secret, in standard base64.
    key: String,
    issuer: String,
    /// The confidential client it was granted to, grain-serve's.
    client_id: Option<String>,
    /// The loopback client ID it was granted to.
    #[serde(default)]
    loopback_id: Option<String>,
    /// The scope it was asked for.
    #[serde(default)]
    scope: Option<String>,
    expires_at: u64,
}

impl From<Before> for Session {
    fn from(before: Before) -> Session {
        let Before {
            did,
            handle,
            service,
            access_jwt,
            refresh_jwt,
            oauth: kept,
        } = before;
        let grant = match kept {
            None => Grant::Password {
                service,
                access_jwt,
                refresh_jwt,
            },
            Some(o) => {
                // A key that does not read is kept as it was, to fail as
                // it would have.
                let key = STANDARD.decode(&o.key).map_or(o.key, jose::b64);
                let named = o.loopback_id.as_deref().and_then(oauth::scope_named);
                let scope = o.scope.clone().or(named);
                let client_id = o.client_id.or(o.loopback_id);
                let session = login::Session {
                    did: did.clone(),
                    pds: service,
                    issuer: o.issuer,
                    client_id: client_id.unwrap_or_else(oauth::client_id),
                    key,
                    access_token: access_jwt,
                    refresh_token: Some(refresh_jwt),
                    scope: scope.unwrap_or_else(|| atproto::oauth::ATPROTO.into()),
                    expires_at: Some(o.expires_at),
                    endpoints: None,
                };
                Grant::OAuth {
                    session,
                    asked: o.scope,
                }
            }
        };
        Session { did, handle, grant }
    }
}

/// The file `did`'s session is kept in under the config directory `dir`.
fn file(dir: &Path, did: &str) -> PathBuf {
    dir.join("sessions")
        .join(format!("{}.json", did.replace(':', "_")))
}

fn path(ctx: &Ctx, did: &str) -> PathBuf {
    file(&ctx.env.config_dir, did)
}

/// The command line's sessions, a file each under the config directory,
/// each kept under its account's DID: as its clients' store, its OAuth
/// ones ([`oauth::loopback`]) and its app passwords' ([`passwords`]). An
/// OAuth one kept in place of another keeps its handle and the scope it
/// was asked for.
pub struct Files(PathBuf);

impl Files {
    pub fn new(ctx: &Ctx) -> Files {
        Files(ctx.env.config_dir.clone())
    }
}

fn store_error(e: impl std::fmt::Display) -> StoreError {
    StoreError::Failed(format!("{e:#}").into())
}

impl SessionStore for Files {
    fn get(&self, did: &str) -> Result<Option<login::Session>, StoreError> {
        let kept: Option<Session> = store::read(&file(&self.0, did));
        Ok(kept.and_then(|s| s.oauth().cloned()))
    }

    fn put(&self, did: &str, session: &login::Session) -> Result<(), StoreError> {
        let path = file(&self.0, did);
        let kept: Option<Session> = store::read(&path);
        let (handle, asked) = match kept {
            Some(Session {
                handle,
                grant: Grant::OAuth { asked, .. },
                ..
            }) => (handle, asked),
            Some(kept) => (kept.handle, None),
            None => (String::new(), None),
        };
        let grant = Grant::OAuth {
            session: session.clone(),
            asked,
        };
        let did = session.did.clone();
        let session = Session { did, handle, grant };
        store::write(&path, &session, true).map_err(store_error)
    }

    fn forget(&self, did: &str) -> Result<(), StoreError> {
        match std::fs::remove_file(file(&self.0, did)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(store_error(e)),
            _ => Ok(()),
        }
    }
}

impl password::SessionStore for Files {
    fn get(&self, did: &str) -> Result<Option<password::Session>, StoreError> {
        let kept: Option<Session> = store::read(&file(&self.0, did));
        Ok(kept.and_then(|s| s.password()))
    }

    fn put(&self, did: &str, session: &password::Session) -> Result<(), StoreError> {
        let session = Session::from(session.clone());
        store::write(&file(&self.0, did), &session, true).map_err(store_error)
    }

    fn forget(&self, did: &str) -> Result<(), StoreError> {
        SessionStore::forget(self, did)
    }
}

/// The command line's app-password client, keeping its sessions in its
/// files.
pub fn passwords(ctx: &Ctx) -> password::Client {
    let files = Arc::new(Files::new(ctx));
    password::Client::new(ctx.guarded.clone(), ctx.resolver.clone()).sessions(files)
}

pub fn load(ctx: &Ctx, did: &str) -> Option<Session> {
    store::read(&path(ctx, did))
}

/// Forgets `did`'s session without a word to its PDS: for an account gone
/// from it.
pub fn remove(ctx: &Ctx, did: &str) {
    let _ = std::fs::remove_file(path(ctx, did));
}

pub fn save(ctx: &Ctx, session: &Session) -> Result<()> {
    store::write(&path(ctx, &session.did), session, true)
}

/// Logs in as `identifier` with `password`, keeping the session in place
/// of the one kept for the account, which, an app password's, is deleted
/// at its PDS.
pub async fn login(ctx: &Ctx, identifier: &str, password: &str) -> Result<Session> {
    let client = passwords(ctx);
    let session = client.create(identifier, password).await?;
    client.replace(&session.did, &session).await?;
    Ok(session.into())
}

/// A session for `identifier` from its password, kept nowhere.
pub async fn create(ctx: &Ctx, identifier: &str, password: &str) -> Result<Session> {
    Ok(passwords(ctx).create(identifier, password).await?.into())
}

/// Removes the stored session, revoking an OAuth one's tokens and
/// deleting an app password's at its PDS. Returns whether there was one.
pub async fn logout(ctx: &Ctx, identifier: &str) -> Result<bool> {
    let id = identity::resolve(ctx, identifier).await?;
    let had = path(ctx, &id.did).exists();
    // Revoked as far as its server lets: a token it cannot revoke now
    // expires on its own, and the session is forgotten here whatever came
    // of it.
    match load(ctx, &id.did).map(|s| s.grant) {
        Some(Grant::OAuth { .. }) => drop(oauth::loopback(ctx).revoke(&id.did).await),
        Some(Grant::Password { .. }) => drop(passwords(ctx).revoke(&id.did).await),
        None => {}
    }
    remove(ctx, &id.did);
    Ok(had)
}

/// A session for `id` with an access token that will last the call: the
/// stored one, refreshed if it is about to expire, or a fresh login from
/// `GRAIN_PASSWORD`.
pub async fn ensure(ctx: &Ctx, id: &Identity) -> Result<Session> {
    if let Some(stored) = load(ctx, &id.did) {
        if !stored.expiring() {
            return Ok(stored);
        }
        if let Ok(fresh) = refreshed(ctx, &id.did).await {
            return Ok(fresh);
        }
    }
    // The password is the identifier's: for another account it would log
    // in as the identifier, and save that over the identifier's session,
    // an OAuth one among them.
    if let Some(password) = &ctx.env.password {
        let identifier = ctx.env.identifier.clone().unwrap_or_else(|| id.did.clone());
        let whose = identity::resolve(ctx, &identifier).await?;
        if whose.did == id.did {
            return login(ctx, &identifier, password).await;
        }
    }
    bail!("not logged in as {}: log in, or set GRAIN_PASSWORD", id.did)
}

/// Marks `session` as the account this machine last logged in as.
pub fn remember(ctx: &Ctx, session: &Session) -> Result<()> {
    store::write_bytes(
        &ctx.env.config_dir.join("me"),
        session.did.as_bytes(),
        false,
    )
}

/// The account this machine acts as: `GRAIN_IDENTIFIER`, else the one it
/// last logged in as.
pub async fn me(ctx: &Ctx) -> Result<Session> {
    let identifier = match &ctx.env.identifier {
        Some(identifier) => identifier.clone(),
        None => std::fs::read_to_string(ctx.env.config_dir.join("me"))
            .map_err(|_| anyhow::anyhow!("not logged in"))?,
    };
    let id = identity::resolve(ctx, identifier.trim()).await?;
    ensure(ctx, &id).await
}

/// `did`'s session as kept, refreshed first if it is to be, by its
/// client. Refresh tokens are spent once, so processes refresh one at a
/// time, and one that finds the session refreshed meanwhile takes that.
async fn refreshed(ctx: &Ctx, did: &str) -> Result<Session> {
    let _lock = Lock::acquire(path(ctx, did).with_extension("lock")).await?;
    let kept = load(ctx, did).context("no session is kept")?;
    match kept.grant {
        Grant::OAuth { .. } => drop(oauth::loopback(ctx).session(did).await?),
        Grant::Password { .. } => drop(passwords(ctx).session(did).await?),
    }
    load(ctx, did).context("the session refreshed was not kept")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::P256Key;
    use crate::env::Env;
    use serde_json::{Value, json};

    fn jwt(exp: u64) -> String {
        let claims = jose::b64(format!("{{\"exp\":{exp}}}"));
        format!("{}.{claims}.s", jose::b64("{}"))
    }

    #[test]
    fn expiry() {
        let now = crate::keys::now_secs();
        let expiring = |jwt: &str| password_session("", jwt).expiring();
        assert!(!expiring(&jwt(now + 3600)));
        assert!(expiring(&jwt(now + 10)));
        assert!(expiring("garbage"));
        assert!(expiring("a.!!.b"));
    }

    /// An OAuth session for `did:plc:alice` on `pds`, granted to the
    /// loopback client, whose access token expires at `expires_at`.
    fn oauth_session(pds: &str, expires_at: u64) -> Session {
        let session = login::Session {
            did: "did:plc:alice".into(),
            pds: pds.into(),
            issuer: pds.into(),
            client_id: oauth::client_id(),
            key: jose::b64(P256Key::generate().to_bytes()),
            access_token: "old".into(),
            refresh_token: Some("refresh-old".into()),
            scope: oauth::loopback_scope(),
            expires_at: Some(expires_at),
            endpoints: None,
        };
        Session {
            did: "did:plc:alice".into(),
            handle: "alice.test".into(),
            grant: Grant::OAuth {
                session,
                asked: None,
            },
        }
    }

    fn password_session(pds: &str, access: &str) -> Session {
        Session {
            did: "did:plc:alice".into(),
            handle: "alice.test".into(),
            grant: Grant::Password {
                service: pds.into(),
                access_jwt: access.into(),
                refresh_jwt: "refresh".into(),
            },
        }
    }

    fn ctx_in(dir: &Path) -> Ctx {
        let dir = dir.to_str().unwrap().to_string();
        Ctx::new(Env::from_vars(|k| match k {
            "GRAIN_CONFIG_DIR" => Some(format!("{dir}/config")),
            "GRAIN_CACHE_DIR" => Some(format!("{dir}/cache")),
            // Nothing here is to be asked of the network.
            "GRAIN_PLC_URL" => Some("http://127.0.0.1:1".into()),
            _ => None,
        }))
    }

    #[test]
    fn auth_and_expiry_of_sessions() {
        let now = crate::keys::now_secs();
        let session = oauth_session("http://pds.test", now + 3600);
        assert!(matches!(session.auth(), Auth::Dpop { .. }));
        assert!(!session.expiring());
        assert_eq!(
            (session.service(), session.access_jwt()),
            ("http://pds.test", "old")
        );
        assert!(oauth_session("http://pds.test", now).expiring());
        let mut lasting = session.clone();
        lasting.oauth_mut().unwrap().expires_at = None;
        assert!(!lasting.expiring(), "a server that says no expiry");
        let password = password_session("http://pds.test", &jwt(now + 3600));
        assert!(matches!(password.auth(), Auth::Bearer(_)));
        assert!(!password.expiring());
        assert_eq!(password.service(), "http://pds.test");
        assert!(password.oauth().is_none());
        assert!(password.clone().oauth_mut().is_none());
        // A key that cannot be read leaves only the bare token.
        let mut broken = session.clone();
        broken.oauth_mut().unwrap().key = "!!".into();
        assert!(matches!(broken.auth(), Auth::Bearer(_)));

        // Kept as atproto-client keeps it, beside the handle.
        let kept = serde_json::to_value(&session).unwrap();
        assert_eq!(kept["grant"]["oauth"]["session"]["access_token"], "old");
        assert!(kept["grant"]["oauth"].get("asked").is_none());
        let kept = serde_json::to_value(&password).unwrap();
        assert_eq!(kept["grant"]["password"]["refreshJwt"], "refresh");
        for session in [session, password] {
            let json = serde_json::to_string(&session).unwrap();
            assert_eq!(serde_json::from_str::<Session>(&json).unwrap(), session);
        }
    }

    /// A session as grain kept them before atproto-client, with an OAuth
    /// part as `oauth` says.
    fn before(oauth: Value) -> Value {
        let mut kept = json!({
            "did": "did:plc:alice",
            "handle": "alice.test",
            "service": "https://pds.test",
            "accessJwt": "access",
            "refreshJwt": "refresh",
        });
        if !oauth.is_null() {
            kept["oauth"] = oauth;
        }
        kept
    }

    #[test]
    fn sessions_kept_before_still_read() {
        let read = |v: Value| serde_json::from_value::<Session>(v).unwrap();
        // An app password's.
        assert_eq!(
            read(before(Value::Null)),
            Session {
                grant: Grant::Password {
                    service: "https://pds.test".into(),
                    access_jwt: "access".into(),
                    refresh_jwt: "refresh".into(),
                },
                ..password_session("", "")
            }
        );

        // The command line's, granted to a loopback client ID as it was
        // written then, scope after redirect.
        let key = P256Key::generate();
        let old_id = "http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%2Fcallback&scope=atproto+blob%3Aimage%2F*";
        let loopback = read(before(json!({
            "key": STANDARD.encode(key.to_bytes()),
            "issuer": "https://auth.test",
            "tokenEndpoint": "https://auth.test/oauth/token",
            "revocationEndpoint": "https://auth.test/oauth/revoke",
            "clientId": null,
            "loopbackId": old_id,
            "expiresAt": 1234,
        })));
        let o = loopback.oauth().unwrap();
        assert_eq!(
            o.client_id, old_id,
            "refreshed under the ID it was granted to"
        );
        assert_eq!(o.key().unwrap().to_bytes().to_vec(), key.to_bytes());
        assert_eq!(
            (o.pds.as_str(), o.issuer.as_str()),
            ("https://pds.test", "https://auth.test")
        );
        assert_eq!(
            (o.access_token.as_str(), o.refresh_token.as_deref()),
            ("access", Some("refresh"))
        );
        assert_eq!(o.expires_at, Some(1234));
        assert_eq!(o.scope, "atproto blob:image/*");
        assert!(matches!(loopback.grant, Grant::OAuth { asked: None, .. }));
        assert!(!oauth::behind(&loopback, "atproto blob:image/*"));
        assert!(oauth::behind(&loopback, oauth::SCOPE));
        assert!(matches!(loopback.auth(), Auth::Dpop { .. }));

        // grain-serve's, granted to its confidential client, with the
        // scope it asked for.
        let web = read(before(json!({
            "key": STANDARD.encode(key.to_bytes()),
            "issuer": "https://auth.test",
            "tokenEndpoint": "https://auth.test/oauth/token",
            "revocationEndpoint": null,
            "clientId": "https://grain.social/oauth-client-metadata.json",
            "scope": oauth::SCOPE,
            "expiresAt": 1234,
        })));
        let o = web.oauth().unwrap();
        assert_eq!(
            o.client_id,
            "https://grain.social/oauth-client-metadata.json"
        );
        assert_eq!(o.scope, oauth::SCOPE);
        assert!(!oauth::behind(&web, oauth::SCOPE));
        // Kept before its scope was, it is behind; and with a key that
        // does not read, it keeps it as it was.
        let older = read(before(json!({
            "key": "!!",
            "issuer": "https://auth.test",
            "tokenEndpoint": "https://auth.test/oauth/token",
            "clientId": "https://grain.social/oauth-client-metadata.json",
            "expiresAt": 1,
        })));
        assert!(oauth::behind(&older, oauth::SCOPE));
        let o = older.oauth().unwrap();
        assert_eq!((o.key.as_str(), o.scope.as_str()), ("!!", "atproto"));
        // The oldest, granted to the loopback client before its ID was
        // kept: refreshed under the one it is now.
        let oldest = read(before(json!({
            "key": STANDARD.encode(key.to_bytes()),
            "issuer": "https://auth.test",
            "tokenEndpoint": "https://auth.test/oauth/token",
            "clientId": null,
            "expiresAt": 1,
        })));
        assert_eq!(oldest.oauth().unwrap().client_id, oauth::client_id());

        // Kept again, it is kept as now.
        let again = serde_json::to_value(&web).unwrap();
        assert!(again.get("accessJwt").is_none());
        assert_eq!(read(again), web);
        assert!(serde_json::from_value::<Session>(json!({"did": "x"})).is_err());
    }

    #[tokio::test]
    async fn files_keep_the_loopback_clients_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx_in(dir.path());
        let files = Files::new(&ctx);
        let did = "did:plc:alice";
        assert_eq!(files.get(did).unwrap(), None);
        files.forget(did).unwrap();

        // A login's, kept with no handle until it is named.
        let session = oauth_session("http://pds.test", 1);
        let granted = session.oauth().unwrap().clone();
        files.put(did, &granted).unwrap();
        assert_eq!(files.get(did).unwrap(), Some(granted.clone()));
        assert_eq!(load(&ctx, did).unwrap().handle, "");
        // Refreshed in place, it keeps its handle and what was asked.
        let named = Session {
            grant: Grant::OAuth {
                session: granted.clone(),
                asked: Some("atproto".into()),
            },
            ..session.clone()
        };
        save(&ctx, &named).unwrap();
        let fresh = login::Session {
            access_token: "new".into(),
            ..granted.clone()
        };
        files.put(did, &fresh).unwrap();
        let kept = load(&ctx, did).unwrap();
        assert_eq!(kept.handle, "alice.test");
        assert!(matches!(&kept.grant, Grant::OAuth { asked: Some(a), .. } if a == "atproto"));
        assert_eq!(kept.access_jwt(), "new");
        // Over an app password's, it keeps the handle; an app password's
        // is no OAuth session.
        save(&ctx, &password_session("http://pds.test", "x")).unwrap();
        assert_eq!(files.get(did).unwrap(), None);
        files.put(did, &granted).unwrap();
        assert_eq!(load(&ctx, did).unwrap().handle, "alice.test");
        files.forget(did).unwrap();
        assert!(load(&ctx, did).is_none());

        // An app password's is kept as one, and no OAuth one is.
        let passwords: &dyn password::SessionStore = &files;
        let kept = password_session("http://pds.test", "x");
        let session = kept.password().unwrap();
        assert_eq!(oauth_session("", 0).password(), None);
        passwords.put(did, &session).unwrap();
        assert_eq!(load(&ctx, did), Some(kept));
        assert_eq!(passwords.get(did).unwrap(), Some(session));
        files.put(did, &granted).unwrap();
        assert_eq!(passwords.get(did).unwrap(), None);
        passwords.forget(did).unwrap();
        assert!(load(&ctx, did).is_none());

        // Not deleted for want of a directory it can be written in.
        std::fs::create_dir_all(path(&ctx, did)).unwrap();
        std::fs::write(path(&ctx, did).join("x"), "").unwrap();
        assert!(files.forget(did).is_err());
        assert!(files.put(did, &granted).is_err());
    }

    #[tokio::test]
    async fn a_session_another_process_refreshed_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx_in(dir.path());
        let alice = Identity {
            did: "did:plc:alice".into(),
            pds: "http://127.0.0.1:1".into(),
        };
        assert!(load(&ctx, &alice.did).is_none());
        assert!(me(&ctx).await.is_err(), "no one logged in yet");
        let why = ensure(&ctx, &alice).await.unwrap_err();
        assert!(why.to_string().contains("set GRAIN_PASSWORD"), "{why}");

        // Lasting, it is the session kept.
        let now = crate::keys::now_secs();
        let lasting = oauth_session("http://127.0.0.1:1", now + 3600);
        save(&ctx, &lasting).unwrap();
        assert_eq!(ensure(&ctx, &alice).await.unwrap(), lasting);

        // Refreshed by another process while this one waited, it is
        // taken, with no word to any server.
        assert_eq!(refreshed(&ctx, &alice.did).await.unwrap(), lasting);
        let expiring = oauth_session("http://127.0.0.1:1", 0);
        // One that does not refresh leaves a login to do.
        save(&ctx, &expiring).unwrap();
        assert!(ensure(&ctx, &alice).await.is_err());
        let ended = password_session("http://127.0.0.1:1", "x");
        save(&ctx, &ended).unwrap();
        assert!(ensure(&ctx, &alice).await.is_err());

        save(&ctx, &lasting).unwrap();
        remove(&ctx, &alice.did);
        assert!(load(&ctx, &alice.did).is_none());
    }
}
