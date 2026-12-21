//! Records read back from their PDS into the index as soon as they are
//! written: `social.grain.sync.refreshRecords`, which the apps call after
//! writing to their own PDS, and `social.grain.sync.indexRecords`, which
//! it replaces and which answers older apps from the same [`read_back`],
//! in its own shape, until they are past `/app-version.json`'s minimum.
//!
//! What the index takes is only ever what the PDS proves. The caller
//! names URIs, never content: each is read with its proof
//! (`com.atproto.sync.getRecord`) from the PDS the repo's DID document
//! names, the commit held to the key that document names and the record
//! to the tree the commit signed ([`sync::get_record`]). The record, or
//! its absence, is kept at the commit's revision, as Jetstream's commits
//! are ([`Index::put_rev`], [`Index::delete_rev`]): Jetstream's copy of the
//! same revision or an older one then changes nothing, and a deletion read
//! back stands against an older write the stream brings late, for as long
//! as backfill keeps deletions. One new to the index is pushed, and one
//! new or changed with an image has it warmed on the CDN ([`Index::kept`]).
//!
//! A PDS that proves only what it has (pds.js answers `RecordNotFound`)
//! is taken as saying a record is gone as of its latest revision, asked
//! for between two answers that it is gone, so that a record made since,
//! at a later revision, is not taken as gone.
//!
//! Whoever holds a service token names the PDS asked, by their DID
//! document, so it is asked only as [`atproto_client::guard`] allows: on https, at
//! a public address, following no redirect.
//!
//! A URI of the caller's record in a group's members-only pool
//! (`at:space/<group>/social.grain.group.pool/self/<caller>/…`, as HUD
//! names one after writing into a space) has the caller's records there
//! read again through the group's session ([`crate::groups::sync::pool_repo`]),
//! whether or not they still write there: so a gallery a member who left
//! deleted is gone from their profile at once, its host telling Grain of
//! writers' changes alone. One of the caller's message in a conversation
//! (`at:space/<authority>/social.grain.chat.convo/<key>/<caller>/…`) has
//! the conversation read, learnt of if new, as grain-serve reads it
//! ([`crate::chat::sync::refreshed`]). A private account's space, or an
//! account's close friends'
//! (`at:space/<caller>/social.grain.actor.private/self`, as HUD's
//! `members` names it after changing its members) is read whole, and one
//! of the caller's records in another's has the caller's records there
//! read ([`crate::private::sync::refreshed`]).
//!
//! A story with a clip the caller names, public or by its `at:space/` URI
//! in their own private account's space, is answered for only once the
//! clip's checks have passed or refused it, or [`App::clip_wait`] after
//! the call, whichever is first ([`refresh_records`]): HUD says a story is
//! posted once this answers, so then it plays.

use crate::App;
use crate::index::{Index, PutError, record_uri, records};
use crate::xrpc::Failure;
use atproto_client::sync::{self, Proof};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use grain::crypto::PublicKey;
use grain::env::Ctx;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The method, as a service token for it names it in `lxm`.
pub const LXM: &str = "social.grain.sync.refreshRecords";

/// The method it replaces, served for apps built before it.
pub const INDEX_LXM: &str = "social.grain.sync.indexRecords";

/// The most URIs one call names, as the lexicons allow.
pub const MAX_URIS: usize = 25;

/// Which method reads records back, for what each takes and answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `refreshRecords`: a record of a collection the index does not
    /// keep, or that does not fit its lexicon, is left alone.
    Refresh,
    /// `indexRecords`: either refuses the call.
    Index,
}

/// A record as its PDS proved it: its CID, none once it is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refreshed {
    pub uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
}

/// What `indexRecords` answers.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadBack {
    /// Read back from the PDS and put in the index.
    pub indexed: Vec<String>,
    /// Not on the PDS: deleted from the index, if it held them.
    pub not_found: Vec<String>,
}

impl From<Vec<Refreshed>> for ReadBack {
    fn from(read: Vec<Refreshed>) -> ReadBack {
        let mut done = ReadBack::default();
        for Refreshed { uri, cid } in read {
            match cid {
                Some(_) => done.indexed.push(uri),
                None => done.not_found.push(uri),
            }
        }
        done
    }
}

/// Why records were not read back.
#[derive(Debug)]
pub enum ReadBackError {
    /// Not a record's AT-URI.
    NotARecord(String),
    /// A record in another repo than the caller's.
    NotYours(String),
    /// A record of a collection the index does not keep, to `indexRecords`.
    UnknownCollection(String),
    /// The repo's PDS is not one grain asks ([`atproto_client::guard`]).
    Unaskable(atproto_client::guard::Refused),
    /// The PDS failed to answer for the record, or to prove what it
    /// answered.
    Unreachable {
        uri: String,
        error: anyhow::Error,
    },
    /// The PDS proved the record, and it does not fit its lexicon, to
    /// `indexRecords`.
    Refused {
        uri: String,
        why: String,
    },
    Index(rusqlite::Error),
}

impl std::fmt::Display for ReadBackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadBackError::NotARecord(uri) => write!(f, "{uri} is not a record's AT-URI"),
            ReadBackError::NotYours(uri) => write!(f, "{uri} is not in the caller's repo"),
            ReadBackError::UnknownCollection(uri) => {
                write!(f, "{uri} is of a collection grain does not index")
            }
            ReadBackError::Unaskable(why) => write!(f, "the repo's PDS is not asked: {why}"),
            ReadBackError::Unreachable { uri, error } => write!(f, "reading {uri}: {error:#}"),
            ReadBackError::Refused { uri, why } => {
                write!(f, "{uri} does not fit its lexicon: {why}")
            }
            ReadBackError::Index(e) => write!(f, "index: {e}"),
        }
    }
}

impl std::error::Error for ReadBackError {}

impl From<rusqlite::Error> for ReadBackError {
    fn from(e: rusqlite::Error) -> ReadBackError {
        ReadBackError::Index(e)
    }
}

impl ReadBackError {
    /// The failure `method` answers with: `refreshRecords` by its
    /// lexicon's names, `indexRecords` by those it always had.
    pub fn answer(self, method: Method) -> Failure {
        let message = self.to_string();
        let refresh = method == Method::Refresh;
        let (status, error) = match self {
            ReadBackError::NotARecord(_) => (StatusCode::BAD_REQUEST, "InvalidRequest"),
            ReadBackError::NotYours(_) if refresh => (StatusCode::BAD_REQUEST, "NotYours"),
            ReadBackError::NotYours(_) => (StatusCode::BAD_REQUEST, "RepoMismatch"),
            ReadBackError::UnknownCollection(_) => (StatusCode::BAD_REQUEST, "UnknownCollection"),
            ReadBackError::Unaskable(_) if refresh => (StatusCode::BAD_REQUEST, "Unreachable"),
            ReadBackError::Unaskable(_) => (StatusCode::BAD_REQUEST, "InvalidRequest"),
            ReadBackError::Unreachable { .. } if refresh => {
                (StatusCode::BAD_GATEWAY, "Unreachable")
            }
            ReadBackError::Unreachable { .. } => (StatusCode::BAD_GATEWAY, "UpstreamFailure"),
            ReadBackError::Refused { .. } => (StatusCode::BAD_REQUEST, "InvalidRequest"),
            ReadBackError::Index(_) => (StatusCode::INTERNAL_SERVER_ERROR, "InternalServerError"),
        };
        Failure::new(status, error, message)
    }
}

/// The repo records are read back from: whose, the PDS its DID document
/// names, and the key that document says it signs with.
pub struct Repo {
    pub did: String,
    pub pds: String,
    pub key: PublicKey,
}

impl Repo {
    /// `did`'s repo, as its DID document names it now. A PDS grain does
    /// not ask is a [`atproto_client::guard::Refused`].
    pub async fn of(ctx: &Ctx, did: &str) -> anyhow::Result<Repo> {
        let doc = ctx.resolver.document_now(did).await?;
        Ok(Repo {
            did: did.to_string(),
            pds: atproto_client::identity::pds(did, &doc, ctx.env.guard())?,
            key: atproto::did::signing_key(&doc)?,
        })
    }
}

/// A record named: its URI, collection and key.
pub type Named<'a> = (&'a str, &'a str, &'a str);

/// `uris`, records in `did`'s repo, each once, as `method` takes them: a
/// URI outside `did`'s repo refuses them all, as does, to `indexRecords`,
/// one of a collection the index does not keep.
pub fn named<'a>(
    did: &str,
    uris: &'a [String],
    method: Method,
) -> Result<Vec<Named<'a>>, ReadBackError> {
    let mut named: Vec<Named> = Vec::new();
    for uri in uris {
        let Some((repo, collection, rkey)) = record_uri(uri) else {
            return Err(ReadBackError::NotARecord(uri.clone()));
        };
        if repo != did {
            return Err(ReadBackError::NotYours(uri.clone()));
        }
        if method == Method::Index && records::table_of(collection).is_none() {
            return Err(ReadBackError::UnknownCollection(uri.clone()));
        }
        if !named.iter().any(|(u, _, _)| u == uri) {
            named.push((uri, collection, rkey));
        }
    }
    Ok(named)
}

/// Reads each of `named` ([`named`]) back from `repo` with its proof, and
/// keeps it in `index` as `method` does, at its commit's revision: the
/// record, or that the repo has none there. `repo`'s account is tracked
/// from then on, and read whole if it was not, so that Jetstream keeps
/// what it writes next.
///
/// A `repo` whose PDS [`Ctx::may_ask`] does not let be asked refuses the
/// call before anything is read. The records are read at once, and each
/// one read is applied whatever became of the others, so a call that
/// fails part way can be made again as it was.
pub async fn read_back(
    ctx: &Ctx,
    index: &Index,
    repo: &Repo,
    named: &[Named<'_>],
    method: Method,
) -> Result<Vec<Refreshed>, ReadBackError> {
    ctx.may_ask(&repo.pds).map_err(ReadBackError::Unaskable)?;
    let read = named
        .iter()
        .map(|&(_, collection, rkey)| proved(ctx, repo, collection, rkey));
    let read = futures::future::join_all(read).await;
    let kept = |collection: &str| records::table_of(collection).is_some();
    if named.iter().any(|&(_, collection, _)| kept(collection)) && index.track(&repo.did)? {
        index.resync(&repo.did)?;
    }
    let mut done = Vec::with_capacity(named.len());
    let mut failed = None;
    for (&(uri, collection, _), read) in named.iter().zip(read) {
        let applied = match read {
            Ok(proof) if kept(collection) => keep(index, uri, &proof, method).map(|()| proof),
            Ok(proof) => Ok(proof),
            Err(error) => Err(ReadBackError::Unreachable {
                uri: uri.to_string(),
                error,
            }),
        };
        match applied {
            Ok(proof) => done.push(Refreshed {
                uri: uri.to_string(),
                cid: proof.record.map(|(cid, _)| cid.to_string()),
            }),
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(done),
    }
}

/// `proof` kept in `index` at its revision: the record at `uri`, or its
/// absence. One that does not fit its lexicon refuses `indexRecords`, and
/// is left alone for `refreshRecords`, as Jetstream leaves it.
fn keep(index: &Index, uri: &str, proof: &Proof, method: Method) -> Result<(), ReadBackError> {
    let Some((cid, block)) = &proof.record else {
        index.delete_rev(uri, &proof.rev)?;
        return Ok(());
    };
    let refused = |why: String| match method {
        Method::Index => Err(ReadBackError::Refused {
            uri: uri.to_string(),
            why,
        }),
        Method::Refresh => {
            tracing::info!(%uri, %why, "refreshRecords: left a record alone");
            Ok(())
        }
    };
    let Ok(record) = atproto::drisl::decode(block) else {
        return refused("a record that is not DRISL".into());
    };
    match index.put_rev(uri, &cid.to_string(), &record.to_json(), &proof.rev) {
        Ok(applied) => index.kept(uri, applied),
        Err(PutError::Refused(why)) => return refused(why.to_string()),
        Err(PutError::Db(e)) => return Err(e.into()),
    }
    Ok(())
}

/// The record at `collection`/`rkey` in `repo`, read from its PDS with its
/// proof and proved ([`sync::get_record`]): a PDS that answers
/// `RecordNotFound` rather than proving there is none says it is gone as
/// of its latest revision.
pub async fn proved(ctx: &Ctx, repo: &Repo, collection: &str, rkey: &str) -> anyhow::Result<Proof> {
    let pds = grain::telemetry::xrpc(ctx.guarded.clone(), &repo.pds);
    Ok(sync::get_record(&pds, &repo.did, &repo.key, collection, rkey).await?)
}

#[derive(Deserialize)]
struct Input {
    uris: Vec<String>,
}

/// What `refreshRecords` answers.
#[derive(Serialize)]
pub struct Output {
    pub records: Vec<Refreshed>,
}

/// `social.grain.sync.refreshRecords`: the caller, by service token,
/// then [`read_back`] from the repo their DID document
/// names. It answers once every record is kept, so a read after it sees
/// the write; and, for a story with a clip it was told of, public or in
/// the caller's private account's space, once the clip's checks have
/// passed or refused it ([`crate::clip::settled`]), so a read after it
/// plays the clip, or [`App::clip_wait`] after it was called, whichever
/// is first: a slow check never fails the call, its story drawn as its
/// cover, processing, to its author until it clears.
pub async fn refresh_records(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Output>, Failure> {
    let called = tokio::time::Instant::now();
    let Some(index) = &app.index else {
        let why = "this server keeps no index";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let did = crate::viewer::writer(&app, &headers, LXM).await?;
    let input = input(&body)?;
    let (pooled, uris): (Vec<String>, Vec<String>) = input
        .uris
        .into_iter()
        .partition(|u| u.starts_with("at:space/"));
    for group in pools_of(&did, &pooled) {
        let read = crate::groups::sync::pool_repo(&app, &group, &did).await;
        let _ = read.inspect_err(|e| tracing::warn!(%did, %group, error = %format!("{e:#}"), "refreshRecords: a pool failed to be read"));
    }
    crate::chat::sync::refreshed(&app, &did, &pooled).await;
    crate::private::sync::refreshed(&app, &did, &pooled).await;
    let records = match uris.is_empty() {
        true => Vec::new(),
        false => refresh(&app, index, &did, &uris, Method::Refresh).await?,
    };
    let gone = records.iter().filter(|r| r.cid.is_none()).count();
    let stories = stories_written(&did, &records, &pooled);
    let clips: Vec<String> = match index.checks_clips() {
        true => stories
            .iter()
            .filter_map(|uri| crate::clip::story_clip(&app, uri))
            .map(|clip| clip.cid.to_string())
            .collect(),
        false => Vec::new(),
    };
    let waiting = tokio::time::Instant::now();
    let cids: Vec<&str> = clips.iter().map(String::as_str).collect();
    let cleared = crate::clip::settled(index, &cids, called + app.clip_wait).await;
    let waited_ms = waiting.elapsed().as_millis() as u64;
    tracing::info!(%did, records = records.len(), pools = pooled.len(), gone, stories = stories.len(), clips = clips.len(), cleared, waited_ms, "refreshRecords");
    Ok(Json(Output { records }))
}

/// The stories `did` wrote that `refreshRecords` was told of: those
/// `read` back, not gone, and those `pooled` names in `did`'s own private
/// account's space, or its close friends'.
fn stories_written<'a>(did: &str, read: &'a [Refreshed], pooled: &'a [String]) -> Vec<&'a str> {
    use records::{Record, Story};
    let story = Story::NSID;
    let public = read.iter().filter(|r| {
        let collection = record_uri(&r.uri).map(|(_, c, _)| c);
        r.cid.is_some() && collection == Some(story)
    });
    let private = pooled.iter().filter(|uri| {
        atproto::space::SpaceRecordUri::parse(uri).is_ok_and(|at| {
            let own = at.author == did && at.space.authority == did;
            let space = crate::private::Kind::of(&at.space).is_some();
            own && space && at.collection == story
        })
    });
    let public = public.map(|r| r.uri.as_str());
    public.chain(private.map(String::as_str)).collect()
}

/// The groups whose members-only pools `uris`, space record URIs, name
/// `did`'s records in, each once; any other left out.
fn pools_of(did: &str, uris: &[String]) -> Vec<String> {
    let ours = uris
        .iter()
        .filter_map(|u| atproto::space::SpaceRecordUri::parse(u).ok())
        .filter(|at| {
            at.author == did && at.space.kind == grain::space::POOL && at.space.skey == "self"
        });
    let mut groups: Vec<String> = ours.map(|at| at.space.authority).collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// `social.grain.sync.indexRecords`, deprecated: [`refresh_records`] in
/// its own shape, for apps built before it. Only a service token for it
/// lets a call in.
pub async fn index_records(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ReadBack>, Failure> {
    let (Some(index), Some(auth)) = (&app.index, crate::did::auth(&app)) else {
        let why = "this server keeps no index, or has no DID to take service tokens for";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let token = atproto_server::auth::bearer(&headers).map_err(crate::viewer::invalid_token)?;
    let token = token.ok_or_else(Failure::authentication_required)?;
    let now = grain::keys::now_secs();
    let caller = auth.verify(token, INDEX_LXM, now).await;
    let did = caller.map_err(crate::viewer::invalid_token)?.did;
    let input = input(&body)?;
    if input.uris.is_empty() {
        return Err(Failure::invalid(format!(
            "uris names 1 to {MAX_URIS} records, not 0"
        )));
    }
    let read = refresh(&app, index, &did, &input.uris, Method::Index).await?;
    let done = ReadBack::from(read);
    tracing::info!(%did, indexed = done.indexed.len(), not_found = done.not_found.len(),
        "indexRecords");
    Ok(Json(done))
}

/// [`read_back`] of `uris` from `did`'s repo, as its DID document names
/// it, as `method` takes them and answers.
async fn refresh(
    app: &App,
    index: &Index,
    did: &str,
    uris: &[String],
    method: Method,
) -> Result<Vec<Refreshed>, Failure> {
    let answer = |e: ReadBackError| e.answer(method);
    let named = named(did, uris, method).map_err(answer)?;
    let repo = Repo::of(&app.ctx, did)
        .await
        .map_err(|e| unresolved(e, method))?;
    read_back(&app.ctx, index, &repo, &named, method)
        .await
        .map_err(answer)
}

/// The input, `{uris}`, naming at most [`MAX_URIS`].
fn input(body: &[u8]) -> Result<Input, Failure> {
    let input: Input = serde_json::from_slice(body)
        .map_err(|e| Failure::invalid(format!("the input is not {{uris}}: {e}")))?;
    if input.uris.len() > MAX_URIS {
        let why = format!(
            "uris names at most {MAX_URIS} records, not {}",
            input.uris.len()
        );
        return Err(Failure::invalid(why));
    }
    Ok(input)
}

/// The caller's repo not found, as `method` answers it: the caller's to
/// fix if their DID document names a PDS grain does not ask, else the
/// network's.
fn unresolved(e: anyhow::Error, method: Method) -> Failure {
    let looked_up = e.downcast_ref::<atproto_client::identity::Error>();
    let refused = looked_up.and_then(atproto_client::identity::Error::refused);
    let refused = refused.or_else(|| e.downcast_ref::<atproto_client::guard::Refused>());
    match refused {
        Some(refused) => ReadBackError::Unaskable(refused.clone()).answer(method),
        None if method == Method::Refresh => {
            Failure::new(StatusCode::BAD_GATEWAY, "Unreachable", format!("{e:#}"))
        }
        None => Failure::new(StatusCode::BAD_GATEWAY, "UpstreamFailure", format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> String {
        "at://did:plc:a/social.grain.gallery/3l3qo2vuowo2a".into()
    }

    fn refused() -> atproto_client::guard::Refused {
        atproto_client::guard::Refused("http://pds is not on https".into())
    }

    #[test]
    fn each_failure_answers_as_its_method_does() {
        // Each failure, and what indexRecords and refreshRecords answer.
        let cases: [(fn() -> ReadBackError, _, _); 7] = [
            (
                || ReadBackError::NotARecord(uri()),
                (400, "InvalidRequest"),
                (400, "InvalidRequest"),
            ),
            (
                || ReadBackError::NotYours(uri()),
                (400, "RepoMismatch"),
                (400, "NotYours"),
            ),
            (
                || ReadBackError::UnknownCollection(uri()),
                (400, "UnknownCollection"),
                (400, "UnknownCollection"),
            ),
            (
                || ReadBackError::Unaskable(refused()),
                (400, "InvalidRequest"),
                (400, "Unreachable"),
            ),
            (
                || ReadBackError::Unreachable {
                    uri: uri(),
                    error: anyhow::anyhow!("down"),
                },
                (502, "UpstreamFailure"),
                (502, "Unreachable"),
            ),
            (
                || ReadBackError::Refused {
                    uri: uri(),
                    why: "title: required".into(),
                },
                (400, "InvalidRequest"),
                (400, "InvalidRequest"),
            ),
            (
                || ReadBackError::Index(rusqlite::Error::InvalidQuery),
                (500, "InternalServerError"),
                (500, "InternalServerError"),
            ),
        ];
        for (made, index, refresh) in cases {
            for (method, answer) in [(Method::Index, index), (Method::Refresh, refresh)] {
                let said = made().to_string();
                let failure = made().answer(method);
                assert_eq!((failure.status.as_u16(), &*failure.error), answer, "{said}");
                assert_eq!(failure.message, said);
            }
        }
        for (method, unaskable, gone) in [
            (Method::Index, "InvalidRequest", "UpstreamFailure"),
            (Method::Refresh, "Unreachable", "Unreachable"),
        ] {
            let failure = unresolved(refused().into(), method);
            assert_eq!((failure.status.as_u16(), &*failure.error), (400, unaskable));
            let no_pds = anyhow::anyhow!("did:plc:a names no #atproto_pds service");
            let failure = unresolved(no_pds, method);
            assert_eq!((failure.status.as_u16(), &*failure.error), (502, gone));
        }
    }

    #[test]
    fn what_the_index_cannot_keep_refuses_index_records_alone() {
        let index = Index::memory().unwrap();
        let uri = uri();
        let block = b"\xff".to_vec();
        let unread = Proof {
            rev: "3l3qo2vuowo2a".into(),
            record: Some((atproto::Cid::of_cbor(&block), block)),
            commit: None,
        };
        // A record that is not DRISL: refused, or left alone.
        let refused = keep(&index, &uri, &unread, Method::Index);
        let why = "a record that is not DRISL";
        assert!(
            matches!(&refused, Err(ReadBackError::Refused { why: w, .. }) if w == why),
            "{refused:?}"
        );
        keep(&index, &uri, &unread, Method::Refresh).unwrap();
        // An index that fails fails either.
        index
            .writing(|db| db.execute_batch("DROP TABLE record_rev"))
            .unwrap();
        let gallery = atproto::Value::Map(std::collections::BTreeMap::from([
            (
                "$type".into(),
                atproto::Value::String("social.grain.gallery".into()),
            ),
            ("title".into(), atproto::Value::String("Fog".into())),
            (
                "createdAt".into(),
                atproto::Value::String("2026-10-31T12:00:00.000Z".into()),
            ),
        ]));
        let block = atproto::drisl::encode(&gallery);
        let held = Proof {
            rev: "3l3qo2vuowo2a".into(),
            record: Some((atproto::Cid::of_cbor(&block), block)),
            commit: None,
        };
        let gone = Proof {
            rev: "3l3qo2vuowo2a".into(),
            record: None,
            commit: None,
        };
        for (proof, method) in [(&held, Method::Refresh), (&gone, Method::Index)] {
            let failed = keep(&index, &uri, proof, method);
            assert!(matches!(failed, Err(ReadBackError::Index(_))), "{failed:?}");
        }
    }

    #[test]
    fn index_records_answers_what_was_found_and_what_was_not() {
        let read = vec![
            Refreshed {
                uri: "at://a/b/c".into(),
                cid: Some("bafy".into()),
            },
            Refreshed {
                uri: "at://a/b/d".into(),
                cid: None,
            },
        ];
        assert_eq!(
            ReadBack::from(read),
            ReadBack {
                indexed: vec!["at://a/b/c".into()],
                not_found: vec!["at://a/b/d".into()],
            }
        );
    }
}
