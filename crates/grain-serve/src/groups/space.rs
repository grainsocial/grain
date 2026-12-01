//! A group's spaces, read as the permissioned spaces protocol has it
//! (`com.atproto.space.*`), through atproto-client's [`Reader`]. The
//! session as the group ([`super::session`]) asks its host, the spaces'
//! authority, for a delegation token for a space ([`AsGroup`], the
//! readers' [`Delegate`]), which buys a credential for it, bound to a key
//! made for it, registering grain-serve's notify endpoint
//! ([`super::notify`]) for as long as it lasts. A group not connected has
//! a credential for a space anyone may read, with no token and no
//! registration. Credentials are kept by space ([`Credentials`]), so
//! that a group's can be forgotten together.
//!
//! Each read with a credential names the repo it is of, signed by the
//! credential's key: the group's own repo is read at its host, a
//! member's at their own PDS.

use super::{Groups, session};
use crate::App;
use crate::index::Index;
use anyhow::{Context, Result, anyhow, bail};
use atproto::cid::Cid;
use atproto::space::{SpaceRef, WriterUpdate};
use atproto_client::sender::BoxFuture;
use atproto_client::space::{self, Account, Credential, CredentialStore, Delegate, Notify, Reader};
use atproto_client::xrpc::{self, Xrpc};
use axum::body::Bytes;
use grain::session::Session;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The most pages of a listing read: one longer is refused whole
/// ([`whole`]), as a part of it read as all of it would drop the rest.
const MOST_PAGES: usize = 1000;

/// The items of `listing`, a listing of `what`, read to its end, if it
/// ends within [`MOST_PAGES`] pages; each entry it passed over, as it
/// could not be read, logged.
async fn all<T>(mut listing: space::Listing<T>, what: &str) -> Result<Vec<T>> {
    let mut all = Vec::new();
    for _ in 0..MOST_PAGES {
        let Some((items, malformed)) = listing.next().await? else {
            break;
        };
        all.extend(items);
        for m in malformed {
            let key = m.key.as_deref().unwrap_or("-");
            tracing::warn!(index = m.index, key, why = %m.why, "{what}: an entry passed over");
        }
    }
    whole(all, listing.cursor(), what)
}

/// `all`, the items of a listing of `what`, if they are all of it: if
/// it has no page `more` left.
fn whole<T>(all: Vec<T>, more: Option<&str>, what: &str) -> Result<Vec<T>> {
    match more {
        Some(_) => bail!("{what}: over {MOST_PAGES} pages"),
        None => Ok(all),
    }
}

/// The credentials grain-serve holds, one a space, and who reads with it:
/// the group, or anyone, for a group not connected.
#[derive(Default)]
pub struct Credentials(Mutex<HashMap<String, (String, Credential)>>);

impl Credentials {
    /// When the credential held for `space` lapses, in seconds since the
    /// epoch, if one is held.
    pub fn expires(&self, space: &str) -> Option<u64> {
        let held = self.0.lock().unwrap();
        held.get(space).map(|(_, c)| c.expires())
    }

    /// Forgets the credential held for `space`.
    pub fn forget_space(&self, space: &str) {
        self.0.lock().unwrap().remove(space);
    }

    /// Forgets the credentials held for `group`'s spaces.
    pub fn forget_group(&self, group: &str) {
        let mut held = self.0.lock().unwrap();
        held.retain(|_, (_, c)| c.space().authority != group);
    }
}

impl CredentialStore for Credentials {
    fn get(&self, space: &SpaceRef, reader: &str) -> Option<Credential> {
        let held = self.0.lock().unwrap();
        let theirs = held.get(&space.to_string()).filter(|(r, _)| r == reader);
        theirs.map(|(_, c)| c.clone())
    }

    fn put(&self, space: &SpaceRef, reader: &str, credential: &Credential) {
        let held = (reader.to_string(), credential.clone());
        self.0.lock().unwrap().insert(space.to_string(), held);
    }

    fn forget(&self, space: &SpaceRef, _: &str) {
        self.forget_space(&space.to_string());
    }
}

/// Whether `e` is a host saying there is no such space for the caller, or
/// that the session may not read it.
pub fn no_such_space(e: &anyhow::Error) -> bool {
    grain::telemetry::refusal(e).is_some_and(|x| space::denied(x) || x.error == "ScopeMissing")
}

/// The session as a group, as its spaces' readers ask for delegation
/// tokens with it: the one Grain keeps, refreshed as it lapses or is
/// refused, or one given, not kept, which is not refreshed.
pub struct AsGroup {
    index: Arc<Index>,
    groups: Arc<Groups>,
    group: String,
    host: Xrpc,
    session: tokio::sync::Mutex<Session>,
    kept: bool,
}

impl AsGroup {
    /// The host's query `nsid` with the session: refreshed and asked again
    /// once if the host refused its access token, and [`session::Ended`]
    /// if it refuses the refresh, or the refreshed one.
    pub async fn query<T: DeserializeOwned>(
        &self,
        nsid: &str,
        params: &[(&str, &str)],
    ) -> Result<T> {
        let mut session = self.session.lock().await;
        if self.kept {
            let lasting = session::fresh_in(&self.index, &self.groups, &self.group, None);
            *session = lasting.await?.ok_or(session::Ended)?;
        }
        let asked = self.host.query(nsid, params, Some(&session.auth())).await;
        match asked {
            Err(e) if self.kept && e.xrpc().is_some_and(|x| x.status == 401) => {
                let refused = Some(session.access_jwt());
                let fresh = session::fresh_in(&self.index, &self.groups, &self.group, refused);
                *session = fresh.await?.ok_or(session::Ended)?;
                match self.host.query(nsid, params, Some(&session.auth())).await {
                    Err(e) if e.xrpc().is_some_and(|x| x.status == 401) => {
                        Err(anyhow::Error::from(e).context(session::Ended))
                    }
                    other => Ok(other?),
                }
            }
            other => other.with_context(|| format!("{nsid} as {}", self.group)),
        }
    }

    /// A delegation token for `space`, as [`AsGroup::query`] asks for one.
    async fn token(&self, space: &SpaceRef) -> Result<String> {
        #[derive(Deserialize)]
        struct Token {
            token: String,
        }
        let space = space.to_string();
        let asked = [("space", space.as_str())];
        let lxm = "com.atproto.space.getDelegationToken";
        Ok(self.query::<Token>(lxm, &asked).await?.token)
    }
}

impl Delegate for AsGroup {
    fn delegation_token<'a>(
        &'a self,
        space: &'a SpaceRef,
    ) -> BoxFuture<'a, Result<String, space::Error>> {
        Box::pin(async move { self.token(space).await.map_err(delegation) })
    }
}

/// `e`, why no delegation token came, as a reader's failure: the session
/// ended, or the host's refusal, each found again along its chain.
fn delegation(e: anyhow::Error) -> space::Error {
    if session::Ended::of(&e) {
        return space::Error::Delegation(Box::new(session::Ended));
    }
    match e.downcast::<xrpc::Error>() {
        Ok(refused) => space::Error::Xrpc(refused),
        Err(e) => space::Error::Delegation(e.into()),
    }
}

/// A group as grain-serve reads its spaces: its host, and the session as
/// it Grain holds, if it is connected.
pub struct Reading<'a> {
    app: &'a App,
    groups: &'a Arc<Groups>,
    pub group: String,
    /// The group's host: its PDS, as its DID document names it.
    pub host: String,
    as_group: Option<Arc<AsGroup>>,
}

impl<'a> Reading<'a> {
    /// `group`, as `app` reads it now: its session refreshed if it is
    /// about to lapse, and [`session::Ended`] if its host refused that.
    pub async fn new(app: &'a App, group: &str) -> Result<Reading<'a>> {
        let session = session::fresh(app, group, None).await?;
        Reading::of(app, group, session, true).await
    }

    /// `group`, read with `session`, one Grain has not kept: to see what
    /// a session just granted reads before keeping it.
    pub async fn with(app: &'a App, group: &str, session: Session) -> Result<Reading<'a>> {
        Reading::of(app, group, Some(session), false).await
    }

    async fn of(
        app: &'a App,
        group: &str,
        session: Option<Session>,
        kept: bool,
    ) -> Result<Reading<'a>> {
        let groups = app.groups.as_ref();
        let groups = groups.ok_or_else(|| anyhow!("this server reads no groups"))?;
        let index = app.index.as_ref().ok_or_else(|| anyhow!("no index"))?;
        let host = grain::identity::resolve_pds(&app.ctx, group).await?;
        let as_group = session.map(|session| {
            Arc::new(AsGroup {
                index: index.clone(),
                groups: groups.clone(),
                group: group.to_string(),
                host: xrpc_at(app, &host),
                session: tokio::sync::Mutex::new(session),
                kept,
            })
        });
        Ok(Reading {
            app,
            groups,
            group: group.to_string(),
            host,
            as_group,
        })
    }

    pub fn connected(&self) -> bool {
        self.as_group.is_some()
    }

    /// The host's query `nsid` with the session as the group
    /// ([`AsGroup::query`]).
    pub async fn as_group<T: DeserializeOwned>(
        &self,
        nsid: &str,
        params: &[(&str, &str)],
    ) -> Result<T> {
        let as_group = self
            .as_group
            .as_ref()
            .context("the group is not connected")?;
        as_group.query(nsid, params).await
    }

    /// The reader of `space`: as the group, registering grain-serve to be
    /// told of the space's changes, or, for a group not connected, as
    /// anyone.
    fn reader(&self, space: &str) -> Result<Reader> {
        let named = SpaceRef::parse(space).map_err(|e| anyhow!("{space}: {}", e.message()))?;
        let host = xrpc_at(self.app, &self.host);
        let reader = Reader::new(named, host).credentials(self.groups.credentials.clone());
        Ok(match &self.as_group {
            Some(as_group) => reader
                .delegated(&self.group, as_group.clone())
                .notifying(Notify {
                    endpoint: self.groups.url.clone(),
                    token: super::notify::token(self.groups, space),
                }),
            None => reader,
        })
    }

    /// A credential for `space`, one held while it lasts `within` seconds
    /// more, else a new one.
    pub async fn credential(&self, space: &str, within: u64) -> Result<Credential> {
        let reader = self.reader(space)?;
        let held = reader.credential().await?;
        if held.lasts(grain::keys::now_secs(), within) {
            return Ok(held);
        }
        reader.forget().await;
        Ok(reader.credential().await?)
    }

    /// Makes the group's members-only pool with the session as the group
    /// (`com.atproto.space.createSpace`), its members reading and writing
    /// it: a pool the host already has is the one wanted.
    pub async fn make_pool(&self) -> Result<()> {
        let as_group = self
            .as_group
            .as_ref()
            .context("the group is not connected")?;
        let auth = as_group.session.lock().await.auth();
        let account = Account::new(xrpc_at(self.app, &self.host), auth, &self.group);
        let policy = json!({
            "$type": "org.atgrp.policy",
            "grants": [{"role": "member", "read": true, "write": true}],
        });
        let made = account.ensure_space(grain::space::POOL, "self", &policy);
        made.await
            .map(drop)
            .with_context(|| format!("com.atproto.space.createSpace at {}", self.host))
    }

    /// Where `repo`'s records in the group's spaces are: the group's own
    /// at its host, a member's at their PDS.
    async fn server_of(&self, repo: &str) -> Result<Xrpc> {
        if repo == self.group {
            return Ok(xrpc_at(self.app, &self.host));
        }
        let pds = grain::identity::resolve_pds(&self.app.ctx, repo).await?;
        Ok(xrpc_at(self.app, &pds))
    }

    /// Every record of `repo` in `space`, of `collection` or of every
    /// one: `{collection, rkey, cid, value}` each.
    pub async fn records(
        &self,
        space: &str,
        repo: &str,
        collection: Option<&str>,
    ) -> Result<Vec<Value>> {
        let at = self.server_of(repo).await?;
        let reader = self.reader(space)?;
        let listing = reader.records(&at, repo, collection);
        let listed = all(listing, "the records").await;
        let listed = listed.with_context(|| format!("{space} of {repo}"))?;
        let record = |r: space::Record| json!({"collection": r.collection, "rkey": r.rkey, "cid": r.cid.to_string(), "value": r.value});
        Ok(listed.into_iter().map(record).collect())
    }

    /// The repos that write in `space` now, but the group's own, as its
    /// host lists them; the space read as at the newest revision listed.
    pub async fn writers(&self, space: &str) -> Result<Vec<String>> {
        let reader = self.reader(space)?;
        let listed = all(reader.writers(None), "the writers").await;
        let listed = listed.with_context(|| format!("the writers of {space}"))?;
        if let Some(newest) = listed.iter().map(WriterUpdate::space_rev).max() {
            self.groups.seen(space, newest);
        }
        let mut out: Vec<String> = Vec::new();
        for update in listed {
            match update {
                WriterUpdate::Write(w) if w.repo != self.group && !out.contains(&w.repo) => {
                    out.push(w.repo)
                }
                _ => {}
            }
        }
        Ok(out)
    }

    /// The file `cid` that `repo` holds in `space`: its type and bytes,
    /// which are what the CID says.
    pub async fn blob(&self, space: &str, repo: &str, cid: &str) -> Result<(String, Bytes)> {
        let cid = Cid::parse(cid).map_err(|e| anyhow!("{cid}: {e}"))?;
        let at = self.server_of(repo).await?;
        let blob = self.reader(space)?.blob(&at, repo, &cid).await?;
        let mime = blob.mime_type.unwrap_or("application/octet-stream".into());
        Ok((mime, blob.bytes))
    }
}

/// An XRPC client of the host at `at`, as `app` asks hosts.
fn xrpc_at(app: &App, at: &str) -> Xrpc {
    grain::telemetry::xrpc(app.ctx.guarded.clone(), at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_is_taken_only_whole() {
        assert_eq!(whole(vec![1, 2], None, "these").unwrap(), [1, 2]);
        let refused = whole(vec![1], Some("2"), "these").unwrap_err();
        assert_eq!(refused.to_string(), "these: over 1000 pages");
    }
}
