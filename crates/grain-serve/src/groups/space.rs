//! A group's spaces, read as the permissioned spaces protocol has it
//! (`com.atproto.space.*`). The session as the group ([`super::session`])
//! asks its host, the spaces' authority, for a delegation token for a
//! space (`getDelegationToken`), which buys a credential for it
//! (`authorizeSpaceSync`), bound to a P-256 key grain-serve makes for it,
//! and registering grain-serve's notify endpoint ([`super::notify`]) for
//! as long as it lasts. A group not connected has a credential for a space
//! anyone may read, with no token and no registration.
//!
//! Each read with a credential names the repo it is of
//! (`atproto-space-audience`), and is signed by the credential's key over
//! the two (an HTTP message signature, RFC 9421, as `@atproto/space`'s
//! `createSpaceSigHeaders` makes it): the group's own repo is read at its
//! host, a member's at their own PDS.

use super::{Groups, session};
use crate::App;
use anyhow::{Context, Result, anyhow};
use axum::body::Bytes;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use grain::crypto::P256Key;
use grain::session::Session;
use grain::xrpc::{Auth, Xrpc, XrpcError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;

/// The most pages of a list read.
const MOST_PAGES: usize = 50;

/// How long a credential held must still last to be used, in seconds.
const LASTS_AT_LEAST: u64 = 60;

/// What a credential's signature covers, and how it is known.
const SIGNATURE_INPUT: &str =
    r#"("authorization" "atproto-space-audience");tag="atproto-space-credential""#;

/// A credential for a space, the key it is bound to, when it lapses, and
/// whether it registered grain-serve to be told of the space's changes.
#[derive(Clone)]
pub struct Credential {
    jwt: String,
    key: Arc<P256Key>,
    pub expires: u64,
    notified: bool,
}

impl Credential {
    /// What lets a read of `audience`'s repo in.
    fn auth(&self, audience: &str) -> Auth {
        let authorization = format!("Atproto-Space-Credential {}", self.jwt);
        Auth::Headers(signed(&authorization, audience, &self.key))
    }
}

/// The headers of a request `authorization` lets in to `audience`'s repo,
/// signed by `key`: the signature base of RFC 9421 over the two, in that
/// order, under the parameters [`SIGNATURE_INPUT`] names.
pub fn signed(authorization: &str, audience: &str, key: &P256Key) -> Vec<(String, String)> {
    let base = format!(
        "\"authorization\": {}\n\"atproto-space-audience\": {}\n\"@signature-params\": {SIGNATURE_INPUT}",
        authorization.trim(),
        audience.trim()
    );
    let signature = STANDARD.encode(key.sign(base.as_bytes()));
    vec![
        ("authorization".into(), authorization.into()),
        ("atproto-space-audience".into(), audience.into()),
        ("signature-input".into(), format!("sig={SIGNATURE_INPUT}")),
        ("signature".into(), format!("sig=:{signature}:")),
    ]
}

/// Whether `e` is a host saying there is no such space for the caller, or
/// that the session may not read it.
pub fn no_such_space(e: &anyhow::Error) -> bool {
    XrpcError::of(e).is_some_and(|x| {
        [
            "SpaceNotFound",
            "ScopeMissing",
            "NotAuthorized",
            "SpaceDeleted",
        ]
        .contains(&x.error.as_str())
    })
}

/// A group as grain-serve reads its spaces: its host, and the session as
/// it Grain holds, if it is connected.
pub struct Reading<'a> {
    app: &'a App,
    groups: &'a Groups,
    pub group: String,
    /// The group's host: its PDS, as its DID document names it.
    pub host: String,
    pub session: Option<Session>,
}

impl<'a> Reading<'a> {
    /// `group`, as `app` reads it now: its session refreshed if it is
    /// about to lapse, and [`session::Ended`] if its host refused that.
    pub async fn new(app: &'a App, group: &str) -> Result<Reading<'a>> {
        let session = session::fresh(app, group, None).await?;
        Reading::of(app, group, session).await
    }

    /// `group`, read with `session`, one Grain has not kept: to see what
    /// a session just granted reads before keeping it.
    pub async fn with(app: &'a App, group: &str, session: Session) -> Result<Reading<'a>> {
        Reading::of(app, group, Some(session)).await
    }

    async fn of(app: &'a App, group: &str, session: Option<Session>) -> Result<Reading<'a>> {
        let groups = app.groups.as_deref();
        let groups = groups.ok_or_else(|| anyhow!("this server reads no groups"))?;
        let host = grain::identity::resolve_pds(&app.ctx, group).await?;
        Ok(Reading {
            app,
            groups,
            group: group.to_string(),
            host,
            session,
        })
    }

    pub fn connected(&self) -> bool {
        self.session.is_some()
    }

    fn xrpc(&self, at: &str) -> Xrpc {
        Xrpc::new(self.app.ctx.guarded.clone(), at)
    }

    /// The host's query `nsid` with the session as the group: refreshed
    /// and asked again once if the host refused its access token, and
    /// [`session::Ended`] if it refuses the refresh.
    pub async fn as_group<T: DeserializeOwned>(
        &mut self,
        nsid: &str,
        params: &[(&str, &str)],
    ) -> Result<T> {
        let session = self.session.clone().context("the group is not connected")?;
        let xrpc = self.xrpc(&self.host);
        match xrpc.query(nsid, params, Some(&session.auth())).await {
            Err(e) if XrpcError::of(&e).is_some_and(|x| x.status == 401) => {
                let fresh = session::fresh(self.app, &self.group, Some(&session.access_jwt));
                let fresh = fresh.await?.ok_or(session::Ended)?;
                let asked = xrpc.query(nsid, params, Some(&fresh.auth())).await;
                self.session = Some(fresh);
                match asked {
                    Err(e) if XrpcError::of(&e).is_some_and(|x| x.status == 401) => {
                        Err(e.context(session::Ended))
                    }
                    other => other,
                }
            }
            other => other.with_context(|| format!("{nsid} at {}", self.host)),
        }
    }

    /// A credential for `space`, one held while it lasts `within` seconds
    /// more, else a new one: through the session, registering grain-serve
    /// to be told of the space's changes, or, for a group not connected,
    /// as anyone may read it.
    pub async fn credential(&mut self, space: &str, within: u64) -> Result<Credential> {
        let now = grain::keys::now_secs();
        let held = self.groups.credentials.lock().unwrap().get(space).cloned();
        if let Some(held) = held
            && held.expires > now + within
            && held.notified == self.connected()
        {
            return Ok(held);
        }
        let key = P256Key::generate();
        let mut input = json!({"space": space, "credentialKey": key.public().did_key()});
        if self.connected() {
            let lxm = "com.atproto.space.getDelegationToken";
            let token: Value = self.as_group(lxm, &[("space", space)]).await?;
            let token = token["token"].as_str().context("no delegation token")?;
            input["delegationToken"] = token.into();
            input["notify"] = json!({
                "endpoint": self.groups.url,
                "token": super::notify::token(self.groups, space),
            });
        }
        let lxm = "com.atproto.space.authorizeSpaceSync";
        let got: Value = self
            .xrpc(&self.host)
            .procedure(lxm, Some(&input), None)
            .await?;
        let jwt = got["credential"].as_str().context("no credential")?;
        let (_, claims) = grain::crypto::jwt_parts(jwt)?;
        let credential = Credential {
            jwt: jwt.to_string(),
            key: Arc::new(key),
            expires: claims["exp"].as_u64().unwrap_or(now),
            notified: self.connected(),
        };
        let mut held = self.groups.credentials.lock().unwrap();
        held.insert(space.to_string(), credential.clone());
        Ok(credential)
    }

    /// Where `repo`'s records in the group's spaces are: the group's own
    /// at its host, a member's at their PDS.
    async fn server_of(&self, repo: &str) -> Result<String> {
        if repo == self.group {
            return Ok(self.host.clone());
        }
        grain::identity::resolve_pds(&self.app.ctx, repo).await
    }

    /// The query `nsid` in `space` of `audience`'s repo at `at`, with a
    /// credential: once more with a new one if the one held was refused,
    /// as one revoked or lapsed is.
    async fn read<T: DeserializeOwned>(
        &mut self,
        at: &str,
        nsid: &str,
        space: &str,
        audience: &str,
        params: &[(&str, &str)],
    ) -> Result<T> {
        let mut params = params.to_vec();
        params.push(("space", space));
        let xrpc = self.xrpc(at);
        let credential = self.credential(space, LASTS_AT_LEAST).await?;
        let asked = xrpc
            .query(nsid, &params, Some(&credential.auth(audience)))
            .await;
        match asked {
            Err(e) if XrpcError::of(&e).is_some_and(|x| x.status == 401) => {
                self.groups.credentials.lock().unwrap().remove(space);
                let credential = self.credential(space, LASTS_AT_LEAST).await?;
                let auth = credential.auth(audience);
                let asked = xrpc.query(nsid, &params, Some(&auth)).await;
                asked.with_context(|| format!("{nsid} at {at}"))
            }
            other => other.with_context(|| format!("{nsid} at {at}")),
        }
    }

    /// Every record of `repo` in `space`, of `collection` or of every
    /// one: `{collection, rkey, cid, value}` each.
    pub async fn records(
        &mut self,
        space: &str,
        repo: &str,
        collection: Option<&str>,
    ) -> Result<Vec<Value>> {
        let at = self.server_of(repo).await?;
        let mut cursor: Option<String> = None;
        let mut out = Vec::new();
        for _ in 0..MOST_PAGES {
            let mut params = vec![("repo", repo), ("limit", "100")];
            params.extend(collection.map(|c| ("collection", c)));
            if let Some(c) = &cursor {
                params.push(("cursor", c));
            }
            let lxm = "com.atproto.space.listRecords";
            let page: Value = self.read(&at, lxm, space, repo, &params).await?;
            let items = page["records"].as_array().cloned().unwrap_or_default();
            let empty = items.is_empty();
            out.extend(items);
            match page["cursor"].as_str() {
                Some(next) if !empty && cursor.as_deref() != Some(next) => {
                    cursor = Some(next.to_string())
                }
                _ => break,
            }
        }
        Ok(out)
    }

    /// The repos that write in `space` now, but the group's own, as its
    /// host lists them.
    pub async fn writers(&mut self, space: &str) -> Result<Vec<String>> {
        let host = self.host.clone();
        let group = self.group.clone();
        let mut cursor: Option<String> = None;
        let mut out = Vec::new();
        for _ in 0..MOST_PAGES {
            let mut params = vec![("limit", "100")];
            if let Some(c) = &cursor {
                params.push(("cursor", c));
            }
            let lxm = "com.atproto.space.listWriters";
            let page: Value = self.read(&host, lxm, space, &group, &params).await?;
            let repos = page["repos"].as_array().cloned().unwrap_or_default();
            for r in &repos {
                let writes = r["$type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("#repoWrite"));
                match r["repo"].as_str() {
                    Some(did) if writes && did != group && !out.iter().any(|d| d == did) => {
                        out.push(did.to_string())
                    }
                    _ => {}
                }
            }
            match page["cursor"].as_str() {
                Some(next) if !repos.is_empty() && cursor.as_deref() != Some(next) => {
                    cursor = Some(next.to_string())
                }
                _ => break,
            }
        }
        Ok(out)
    }

    /// The file `cid` that `repo` holds in `space`: its type and bytes.
    pub async fn blob(&mut self, space: &str, repo: &str, cid: &str) -> Result<(String, Bytes)> {
        let at = self.server_of(repo).await?;
        let credential = self.credential(space, LASTS_AT_LEAST).await?;
        let params = [("space", space), ("repo", repo), ("cid", cid)];
        let lxm = "com.atproto.space.getBlob";
        let xrpc = self.xrpc(&at);
        let (headers, bytes) = xrpc
            .query_raw(lxm, &params, Some(&credential.auth(repo)))
            .await?;
        let mime = headers.get("content-type").and_then(|v| v.to_str().ok());
        let mime = mime.unwrap_or("application/octet-stream").to_string();
        Ok((mime, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_signed_over_its_credential_and_audience() {
        let key = P256Key::generate();
        let headers = signed("Atproto-Space-Credential abc", "did:plc:m", &key);
        let get = |name: &str| {
            let found = headers.iter().find(|(k, _)| k == name);
            found.map(|(_, v)| v.as_str()).unwrap()
        };
        assert_eq!(get("authorization"), "Atproto-Space-Credential abc");
        assert_eq!(get("atproto-space-audience"), "did:plc:m");
        assert_eq!(
            get("signature-input"),
            r#"sig=("authorization" "atproto-space-audience");tag="atproto-space-credential""#
        );
        let signature = get("signature");
        let bytes = signature.strip_prefix("sig=:").unwrap().strip_suffix(':');
        let bytes = STANDARD.decode(bytes.unwrap()).unwrap();
        let base = "\"authorization\": Atproto-Space-Credential abc\n\
                    \"atproto-space-audience\": did:plc:m\n\
                    \"@signature-params\": (\"authorization\" \"atproto-space-audience\");tag=\"atproto-space-credential\"";
        assert!(key.public().verify(base.as_bytes(), &bytes));
    }
}
