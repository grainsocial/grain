//! Accounts that go, as knotless-serve takes them: deleted at their host,
//! or asking to go themselves.
//!
//! **Deleted at its host.** Jetstream says an account was deleted; before
//! anything of it goes, the host its identity names now is asked whether
//! it still has it (`com.atproto.sync.getRepoStatus`): one that moved is
//! deleted from the host it left, and the host it moved to still answers
//! for it, so it stays ([`deletions`]). Only an answer that says so
//! counts as gone: the host has no such repo or says it was deleted, or the
//! identity is a tombstone or nothing at all ([`Asked::Gone`]). Where it
//! cannot be asked, PLC or the host down or answering oddly, it is asked
//! again later, and in the end kept ([`settle`]), since what grain keeps
//! for an account nothing would bring back. A deleted account loses what the
//! index holds from it, its records and what grain keeps for it
//! ([`Index::purge`]); what an admin holds of it stays, as do others'
//! records about it.
//!
//! **Gone without a word.** An account whose picture grain could not read
//! (`crate::classify`) is asked after the same way ([`recheck`]), as the
//! stream may never have said it went: the index keeps showing what its
//! host no longer serves. Gone, it is forgotten as above; deactivated,
//! suspended or taken down, it is hidden as the stream's word would hide
//! it ([`inactive`]), until its host says it is back.
//!
//! **Deleting its grain data.** `social.grain.server.deleteAccount`, as
//! knotless's `dev.knotless.deleteAccountData` does, asked with a service
//! token once the asker has deleted its records at its own PDS: it
//! deletes nothing, and forgets the account ([`Index::purge`], and the
//! account no longer tracked) only once its PDS lists no grain
//! collection and Grain holds none of its records in a private account's
//! space. The atproto account, and other apps' records in it, a Bluesky
//! cross-post among them, stay, as does its private account's space,
//! emptied of its records: deleting a space is never Grain's to ask.
//!
//! **Planning it for an app.** `social.grain.server.getAccountDeletionPlan`
//! answers the asking account the next deletes: first of its records in
//! private accounts' spaces, its own and others', as Grain holds them, one
//! space at a time, as the deletes of one `com.atproto.space.applyWrites`
//! there, which the plan names, since only a member's credential reads a
//! space; then of one `com.atproto.repo.applyWrites`, read from its PDS
//! as anyone reads it, not from the index, so that what grain never
//! indexed goes too: the same collections in the same order as above, one
//! exhausted before the next begins. The app commits them where each
//! names and asks again, until a plan comes back empty; then it calls
//! `deleteAccount` with a service token.

use crate::App;
use crate::index::Index;
use crate::xrpc::Failure;
use atproto::AtUri;
use atproto_client::identity;
use atproto_client::sync::{self, Status};
use atproto_client::xrpc::{self, Pages, Xrpc};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use grain::env::Ctx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// The method, as a service token for it names it in `lxm`.
pub const DELETE_ACCOUNT: &str = "social.grain.server.deleteAccount";

/// The method that plans the deletes for an app, as its token names it.
pub const GET_ACCOUNT_DELETION_PLAN: &str = "social.grain.server.getAccountDeletionPlan";

/// What every grain collection's name starts with.
pub const PREFIX: &str = "social.grain.";

/// The records one `listRecords` reads.
const PAGE: usize = 100;

/// A PDS failing to answer: 502, why told.
fn upstream(e: anyhow::Error) -> Failure {
    Failure::new(StatusCode::BAD_GATEWAY, "UpstreamFailure", format!("{e:#}"))
}

/// The order collections go in: what hangs off a gallery before the
/// gallery, and the profile last, so that what is left between calls
/// shows as little as it can. The rest go after, by name.
const ORDER: &[&str] = &[
    "social.grain.photo.exif",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.gallery",
    "social.grain.story",
    "social.grain.favorite",
    "social.grain.comment",
    "social.grain.graph.follow",
    "social.grain.graph.block",
];
const LAST: &str = "social.grain.actor.profile";

/// Takes in that `did` was deleted at its host: its records go, with
/// what grain keeps for it, and it is said to be deleted.
pub fn deleted(index: &Index, did: &str) -> rusqlite::Result<()> {
    let purged = index.purge(did)?;
    index.set_host_status(did, Some("deleted"))?;
    tracing::info!(%did, purged, "an account was deleted");
    Ok(())
}

/// What the host `did`'s identity names now says of it.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// Gone: the host has no such repo (`RepoNotFound`) or says it was
    /// deleted (`active: false`, `status: deleted`), or the identity itself
    /// is gone (a PLC tombstone, `410`, or nothing there, `404`).
    Gone,
    /// The host has it: active, as it is where it moved to, or inactive in
    /// a way that can be undone (deactivated, suspended, taken down).
    Active,
    /// Nothing that says either: the identity or the host could not be
    /// read, or answered with what says neither. Why, for the log.
    Unknown(String),
}

/// What the host `did`'s identity names now says of it, as
/// `getRepoStatus` has it, [`Status::Gone`] where the identity itself is
/// gone; why not, where it cannot be had.
async fn standing(ctx: &Ctx, did: &str) -> Result<Status, String> {
    let why = |e: anyhow::Error| format!("{e:#}");
    let doc = match ctx.resolver.document_now(did).await {
        Ok(doc) => doc,
        Err(identity::Error::NoSuchDid(_)) => return Ok(Status::Gone),
        Err(e) => return Err(why(e.into())),
    };
    let pds = identity::pds(did, &doc, ctx.env.guard()).map_err(|e| why(e.into()))?;
    let xrpc = grain::telemetry::xrpc(ctx.guarded.clone(), &pds);
    sync::repo_status(&xrpc, did)
        .await
        .map_err(|e| why(e.into()))
}

/// Asks after `did`, which Jetstream says was deleted, where its identity
/// says it lives now ([`Asked`]).
pub async fn gone(ctx: &Ctx, did: &str) -> Asked {
    match standing(ctx, did).await {
        Ok(Status::Gone) => Asked::Gone,
        Ok(Status::Active { .. }) => Asked::Active,
        // Deactivated, suspended or taken down, which can be undone: the
        // account is still there.
        Ok(Status::Inactive { status }) => {
            tracing::info!(%did, ?status, "inactive at its host, not deleted");
            Asked::Active
        }
        Err(why) => Asked::Unknown(why),
    }
}

/// Takes in that `did`'s host holds it `status`, deactivated, suspended
/// or taken down: it is hidden until its host says it is back, its
/// records kept, unread, for then. Taken down or suspended, the CDN
/// forgets its images, which its host no longer serves (`getBlob` refuses
/// them), so that its copies are not shown meanwhile; they are drawn
/// afresh once it is back.
pub fn inactive(index: &Index, did: &str, status: &str) -> rusqlite::Result<()> {
    let was = index.host_status(did)?;
    index.set_host_status(did, Some(status))?;
    if status != "deactivated" && was.as_deref() != Some(status) {
        index.uncache(did)?;
    }
    Ok(())
}

/// What came of asking after an account again ([`recheck`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Rechecked {
    /// Gone: it was forgotten ([`deleted`]).
    Purged,
    /// Deactivated, suspended or taken down, as named: it is hidden
    /// ([`inactive`]).
    Hidden(String),
    /// Its host has it, active.
    Active,
    /// Nothing that says: the identity or the host could not be read, or
    /// the host named a status that says nothing of the account itself.
    /// Why, for the log.
    Unknown(String),
}

/// Asks after `did` where its identity says it lives now, and takes in
/// what its host says as Jetstream's word would be: gone, it is forgotten;
/// deactivated, suspended or taken down, it is hidden. One Jetstream said
/// was deleted is [`settle`]d instead, asked again till an answer says.
pub async fn recheck(index: &Index, ctx: &Ctx, did: &str) -> rusqlite::Result<Rechecked> {
    Ok(match standing(ctx, did).await {
        Ok(Status::Gone) => {
            deleted(index, did)?;
            Rechecked::Purged
        }
        Ok(Status::Active { .. }) => Rechecked::Active,
        Ok(Status::Inactive {
            status: Some(status),
        }) if matches!(status.as_str(), "deactivated" | "suspended" | "takendown") => {
            inactive(index, did, &status)?;
            Rechecked::Hidden(status)
        }
        Ok(Status::Inactive { status }) => {
            Rechecked::Unknown(format!("inactive at its host as {status:?}"))
        }
        Err(why) => Rechecked::Unknown(why),
    })
}

/// How long to keep asking after an account no answer has settled.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// The wait before asking again, doubled each time.
    pub first: Duration,
    /// The longest wait.
    pub most: Duration,
    /// How many times to ask in all.
    pub tries: u32,
}

impl Default for Patience {
    /// Six asks over about half an hour, the last waits capped at ten
    /// minutes: long enough for PLC or a host to come back.
    fn default() -> Patience {
        Patience {
            first: Duration::from_secs(30),
            most: Duration::from_secs(600),
            tries: 6,
        }
    }
}

/// What came of an account Jetstream says was deleted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Settled {
    /// Its host has it: it stays.
    Kept,
    /// Gone: it was forgotten ([`deleted`]).
    Purged,
    /// No answer said, however often asked: it stays, as nothing it
    /// leaves would come back.
    GaveUp,
}

/// Asks after `did` until an answer says, waiting longer each time, and
/// forgets it only if it is [`Asked::Gone`].
pub async fn settle(index: &Index, ctx: &Ctx, did: &str, patience: Patience) -> Settled {
    let mut wait = patience.first;
    for tried in 1..=patience.tries {
        match gone(ctx, did).await {
            Asked::Active => {
                tracing::info!(%did, "an account deleted where it was is active where it is now");
                return Settled::Kept;
            }
            Asked::Gone => {
                let _ =
                    deleted(index, did).inspect_err(|e| tracing::error!(%did, %e, "forgetting it"));
                return Settled::Purged;
            }
            Asked::Unknown(why) if tried < patience.tries => {
                tracing::warn!(%did, tried, %why, "asking after an account deleted, again later");
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(patience.most);
            }
            Asked::Unknown(why) => {
                tracing::error!(%did, tried, %why, "an account deleted, never settled: kept");
            }
        }
    }
    Settled::GaveUp
}

/// Each account Jetstream says was deleted, from `told`, asked after on
/// its own ([`settle`]) so that one waiting holds up none of the rest;
/// done once `told` closes and every one has settled.
pub async fn deletions(
    index: Arc<Index>,
    ctx: Ctx,
    mut told: tokio::sync::mpsc::UnboundedReceiver<String>,
    patience: Patience,
) {
    let mut asking = tokio::task::JoinSet::new();
    while let Some(did) = told.recv().await {
        let (index, ctx) = (index.clone(), ctx.clone());
        asking.spawn(async move { settle(&index, &ctx, &did, patience).await });
    }
    asking.join_all().await;
}

#[derive(Deserialize)]
struct Input {
    did: String,
}

/// What `deleteAccount` did: as its lexicon has it, the records it
/// deleted, none since the asker deletes them, and that none is left.
#[derive(Serialize, Debug, Default, Clone, Copy, PartialEq)]
pub struct Step {
    /// The records it deleted.
    pub deleted: u64,
    /// Whether none is left: grain has then forgotten the account.
    pub done: bool,
}

/// The grain collections `did`'s repo at `pds` holds records in, in the
/// order they go.
async fn collections(pds: &Xrpc, did: &str) -> Result<Vec<String>, Failure> {
    #[derive(Deserialize)]
    struct Described {
        collections: Vec<String>,
    }
    let asked = [("repo", did)];
    let described: Described = pds
        .query("com.atproto.repo.describeRepo", &asked, None)
        .await
        .map_err(|e| upstream(anyhow::Error::from(e).context("com.atproto.repo.describeRepo")))?;
    let mut ours = described.collections;
    ours.retain(|c| c.starts_with(PREFIX));
    let at = |c: &str| ORDER.iter().position(|o| *o == c).unwrap_or(ORDER.len());
    let rank = |c: &str| (c == LAST, at(c));
    ours.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    Ok(ours)
}

/// `did`'s PDS, as its identity names it, to read as anyone reads it.
async fn pds_of(ctx: &Ctx, did: &str) -> Result<Xrpc, Failure> {
    let pds = grain::identity::resolve_pds(ctx, did)
        .await
        .map_err(|e| upstream(e.context("finding the account's PDS")))?;
    Ok(grain::telemetry::xrpc(ctx.guarded.clone(), &pds))
}

/// Whether `did`'s repo still holds a grain record, as its PDS says to
/// anyone.
async fn holds_any(ctx: &Ctx, did: &str) -> Result<bool, Failure> {
    let pds = pds_of(ctx, did).await?;
    Ok(!collections(&pds, did).await?.is_empty())
}

/// What lists an account's records in a collection.
const LIST_RECORDS: &str = "com.atproto.repo.listRecords";

/// A record as [`LIST_RECORDS`] lists it, by its URI.
#[derive(Deserialize)]
struct Listed {
    uri: String,
}

/// The record keys of the next page of `pages`, a listing of
/// [`LIST_RECORDS`]; none past the last.
async fn rkeys(pages: &mut Pages<Listed>) -> Result<Option<Vec<String>>, Failure> {
    let unlisted = |e: xrpc::Error| upstream(anyhow::Error::from(e).context(LIST_RECORDS));
    let page = pages.next().await.map_err(unlisted)?;
    let rkey = |r: Listed| AtUri::parse(&r.uri).ok()?.rkey().map(str::to_string);
    Ok(page.map(|page| page.into_iter().filter_map(rkey).collect()))
}

/// `social.grain.server.getAccountDeletionPlan`: the next deletes, at most
/// [`crate::gallery::MOST_WRITES`] as one commit takes, of the asker's
/// records in private accounts' spaces as Grain holds them, one space at a
/// time, which the plan names ([`crate::gallery::private_deletion_plan`]);
/// once none is left, of its records in every grain collection its PDS
/// lists, in the order they go, read from the PDS as anyone reads it; none
/// once nothing is left.
pub async fn get_account_deletion_plan(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Failure> {
    let did = crate::viewer::viewer(&app, &headers, GET_ACCOUNT_DELETION_PLAN).await?;
    let did = did.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    if let Some(index) = &app.index {
        let did = did.as_str();
        let plan = index.read(|db| crate::gallery::private_deletion_plan(db, did))?;
        if let Some(plan) = plan {
            return Ok(Json(plan));
        }
    }
    let pds = pds_of(&app.ctx, &did).await?;
    let most = crate::gallery::MOST_WRITES;
    let mut writes: Vec<Value> = Vec::new();
    'collections: for collection in collections(&pds, &did).await? {
        let limit = (most - writes.len()).min(PAGE) as u32;
        let params = [("repo", did.as_str()), ("collection", collection.as_str())];
        let pages = pds.pages(LIST_RECORDS, &params, "records", None);
        let mut pages = pages.limit(limit);
        while let Some(rkeys) = rkeys(&mut pages).await? {
            let room = most - writes.len();
            let rkeys = rkeys.into_iter().take(room);
            writes.extend(rkeys.map(|rkey| json!({ "collection": collection, "rkey": rkey })));
            if writes.len() >= most {
                break 'collections;
            }
        }
    }
    Ok(Json(json!({ "writes": writes })))
}

/// Forgets `did`, whose grain records are gone: what the index holds of
/// it.
fn forget(app: &App, did: &str) -> Result<(), Failure> {
    let index = app.index.as_deref().expect("deleteAccount holds an index");
    let purged = index.purge(did)?;
    index.untrack(did)?;
    tracing::info!(%did, purged, "an account deleted its grain data");
    Ok(())
}

/// `social.grain.server.deleteAccount`.
pub async fn delete_account(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Step>, Failure> {
    if app.index.is_none() {
        let why = "this server keeps no index";
        let refused = Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
        return Err(refused);
    }
    let did = crate::viewer::writer(&app, &headers, DELETE_ACCOUNT).await?;
    let input: Input = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{did}}: {e}")))?;
    if input.did != did {
        let why = format!("{did} asks, but names {}", input.did);
        return Err(Failure::new(StatusCode::FORBIDDEN, "Forbidden", why));
    }
    let index = app.index.as_deref().expect("deleteAccount holds an index");
    if index.holds_private_of(&did)? || holds_any(&app.ctx, &did).await? {
        let why = format!("{did} still holds grain records: delete them first");
        return Err(Failure::new(StatusCode::BAD_REQUEST, "RecordsRemain", why));
    }
    forget(&app, &did)?;
    Ok(Json(Step {
        deleted: 0,
        done: true,
    }))
}
