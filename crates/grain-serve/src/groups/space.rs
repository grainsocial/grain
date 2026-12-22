//! A group's spaces, read as the permissioned spaces protocol has it
//! (`com.atproto.space.*`), through atproto-client's [`Reader`]. The
//! session as the group ([`super::session`]) asks its host, the spaces'
//! authority, for a delegation token for a space ([`AsGroup`], the
//! readers' [`Delegate`]), which buys a credential for it, bound to a key
//! made for it, registering grain-serve's notify endpoint
//! ([`crate::spaces::sync`]) for as long as it lasts. A group not
//! connected has a credential for a space anyone may read, with no token
//! and no registration. Credentials are kept by space
//! ([`crate::spaces::sync::Credentials`]), so that a group's can be
//! forgotten together.
//!
//! Each read with a credential names the repo it is of, signed by the
//! credential's key: the group's own repo is read at its host, a
//! member's at their own PDS.

use super::{Groups, session};
use crate::App;
use crate::index::Index;
use crate::spaces::sync::{all, xrpc_at};
use anyhow::{Context, Result, anyhow};
use atproto::cid::Cid;
use atproto::space::{SpaceRef, WriterUpdate};
use atproto_client::sender::BoxFuture;
use atproto_client::space::{self, Account, Credential, Delegate, Reader};
use atproto_client::xrpc::{self, Xrpc};
use axum::body::Bytes;
use grain::session::Session;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;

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

    /// The group read as anyone, its session left aside: a space whose
    /// policy lets anyone read it, as a public forum on redth.at, read
    /// whatever the session was granted.
    pub fn anyone(&self) -> Reading<'a> {
        Reading {
            app: self.app,
            groups: self.groups,
            group: self.group.clone(),
            host: self.host.clone(),
            as_group: None,
        }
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
        let spaces = &self.groups.spaces;
        let reader = Reader::new(named, host).credentials(spaces.credentials.clone());
        Ok(match &self.as_group {
            Some(as_group) => reader
                .delegated(&self.group, as_group.clone())
                .notifying(spaces.notify(space)),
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
    /// it: a pool the host already has is the one wanted. Whether it was
    /// made now.
    pub async fn make_pool(&self) -> Result<bool> {
        let as_group = self
            .as_group
            .as_ref()
            .context("the group is not connected")?;
        let auth = as_group.session.lock().await.auth();
        let account = Account::new(xrpc_at(self.app, &self.host), auth, &self.group);
        let policy = pool_policy();
        let made = account.ensure_space(grain::space::POOL, "self", &policy);
        made.await
            .map(|(_, made)| made)
            .with_context(|| format!("com.atproto.space.createSpace at {}", self.host))
    }

    /// Sets whether anyone may read the group's pool, its policy's
    /// `publicRead`, at its host with the session as the group
    /// (`com.atproto.space.updateSpace`): the policy its host publishes in
    /// the pool (`com.atproto.space.policy`), that alone changed, or the
    /// one Grain makes a pool with where it publishes none.
    pub async fn set_pool_public(&self, public: bool) -> Result<()> {
        let as_group = self
            .as_group
            .as_ref()
            .context("the group is not connected")?;
        let pool = grain::space::pool(&self.group);
        let published = "com.atproto.space.policy";
        let records = self.records(&pool, &self.group, Some(published)).await?;
        let policy = records.first().map(|r| r["value"]["policy"].clone());
        let mut policy = policy.filter(Value::is_object).unwrap_or_else(pool_policy);
        policy["publicRead"] = public.into();
        let auth = as_group.session.lock().await.auth();
        let input = json!({"space": pool, "policy": policy});
        let host = xrpc_at(self.app, &self.host);
        let set =
            host.procedure::<Value>("com.atproto.space.updateSpace", Some(&input), Some(&auth));
        set.await
            .map(drop)
            .with_context(|| format!("com.atproto.space.updateSpace at {}", self.host))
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
            self.groups.spaces.seen(space, newest);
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

/// The policy Grain makes a group's pool with: its members reading and
/// writing it, and no one else reading it.
fn pool_policy() -> Value {
    json!({
        "$type": "org.atgrp.policy",
        "grants": [{"role": "member", "read": true, "write": true}],
    })
}
