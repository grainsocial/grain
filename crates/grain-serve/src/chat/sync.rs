//! Keeping a copy of each conversation, as its space says it is
//! ([`super::space`]) and docs/chat.md's "Keeping a copy" has it.
//! grain-serve learns of one from `social.grain.sync.refreshRecords`
//! naming a message in it ([`refreshed`]), which the clients call after
//! each write, and of its changes from its authority's notices
//! ([`apply`]), answered at once and read after; it reads every
//! conversation it holds again every [`BACKSTOP`] for anything missed, and
//! every [`EVERY`] those whose authority's identity changed ([`start`]).
//!
//! A read of a conversation whole ([`convo`]) buys a credential anew,
//! which says whether grain-serve may still read it (its authority's PDS
//! gives one only while the member list names it reading) and renews its
//! registration to be told of its changes, and reads its published member
//! list and its authority's `!takedown` labels from the authority's repo
//! there, and those of Grain's moderation account from its own where the
//! member list names it writing, then its writer set, and the messages of
//! the authority and of each member who may write whose writer set entry
//! is at a revision not yet read: from the revision read before, else
//! whole. An authority found at another PDS than it was read at has every
//! repo read anew.
//!
//! Nothing is dropped on a notice alone. A conversation whose space its
//! authority's PDS answers was deleted (`SpaceDeleted`, as authorizing
//! again after a `#spaceDeleted` notice finds) is forgotten with all kept
//! of it. Refused any other way (`SpaceNotFound`, `NotAuthorized`, as when
//! grain-serve is taken off its member list), or its authority gone, it
//! shows and pushes no more at once, is kept hidden, and is forgotten once
//! the refusals have lasted [`REFUSED_FOR`]. Any other failure, a host
//! failing on the way (`UpstreamFailure`) among them, leaves the copy as it
//! is, to be read again with the next notice, refresh or hourly read.
//!
//! A registration lapses with its credential, ten minutes on, and is not
//! renewed while nothing changes: the authority's PDS says it lapsed
//! (`#registrationExpired`) with the next write, which reads the
//! conversation whole and so registers again, the whole writer set listed.

use super::space::{Read, Reading};
use crate::App;
use crate::index::chat::{Member, Messages};
use crate::spaces::sync::{Syncer, no_such_space, revision};
use anyhow::{Context, Result};
use atproto::space::{SpaceRef, SpaceUpdate, WriterUpdate};
use std::sync::Arc;
use std::time::Duration;

/// How often every conversation is read whole, for what its notices
/// missed.
pub const BACKSTOP: Duration = Duration::from_secs(60 * 60);

/// How often the conversations whose authority's identity changed are
/// read anew.
pub const EVERY: Duration = Duration::from_secs(60);

/// How long refusals of a conversation last before it is forgotten, in
/// seconds: 72 hours, as long as a host keeps a writer taken out listed.
pub const REFUSED_FOR: u64 = 72 * 60 * 60;

/// Reads every conversation the index holds now and every [`BACKSTOP`],
/// and every [`EVERY`] those to read anew, on the runtime this is called
/// on, for a server that reads them.
pub fn start(app: Arc<App>) {
    if app.index.is_none() || app.groups.is_none() || app.admission.key.is_none() {
        return;
    }
    let backstop = app.clone();
    tokio::spawn(async move {
        loop {
            all(&backstop).await;
            tokio::time::sleep(BACKSTOP).await;
        }
    });
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            anew(&app).await;
        }
    });
}

/// Reads every conversation the index holds again, whole.
pub async fn all(app: &App) {
    let Some(index) = &app.index else { return };
    read_each(app, index.chat_spaces().unwrap_or_default()).await
}

/// Reads anew each conversation whose authority's identity changed
/// since it was read ([`crate::index::Index::chat_authority_moved`]).
pub async fn anew(app: &App) {
    let Some(index) = &app.index else { return };
    read_each(app, index.chat_spaces_anew().unwrap_or_default()).await
}

/// Reads each of `spaces` whole, one at a time, each failure logged.
async fn read_each(app: &App, spaces: Vec<String>) {
    for named in spaces.iter().filter_map(|s| SpaceRef::parse(s).ok()) {
        if let Err(e) = convo(app, &named).await {
            tracing::info!(space = %named, error = %format!("{e:#}"), "a conversation failed to be read");
        }
    }
}

/// The syncer `app` reads conversations as, if it reads them.
fn syncer(app: &App) -> Result<&Syncer> {
    let groups = app.groups.as_deref();
    Ok(&groups.context("this server reads no spaces")?.spaces)
}

/// Reads the conversation `space` whole, and keeps what it says, hides
/// it or forgets it.
pub async fn convo(app: &App, space: &SpaceRef) -> Result<()> {
    let named = space.to_string();
    let turn = syncer(app)?.turn(&named);
    let _turn = turn.lock().await;
    match read(app, space).await {
        Err(e) if refusal(&e) == Some("SpaceDeleted") => {
            forget(app, &named, "its space was deleted")
        }
        Err(e) if no_such_space(&e) || gone(&e) => refused(app, &named, &e),
        done => done,
    }
}

/// Reads `repo`'s messages in the conversation `space` again, whatever
/// its writer set says: the conversation whole where the index does not
/// hold it, or `repo` is its authority, whose repo there holds its member
/// list and labels too, or Grain's moderation account, whose repo there
/// holds its labels; nothing for a repo of no account that may write
/// there.
pub async fn convo_repo(app: &App, space: &SpaceRef, repo: &str) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let named = space.to_string();
    let held = index.chat_convo(&named)?;
    let labels = |c: &crate::index::chat::Convo| {
        c.authority == repo || app.moderation.as_deref() == Some(repo)
    };
    let Some(kept) = held.filter(|c| !labels(c)) else {
        return convo(app, space).await;
    };
    if !kept.members.iter().any(|m| m.did == repo && m.write) {
        return Ok(());
    }
    let turn = syncer(app)?.turn(&named);
    let _turn = turn.lock().await;
    let r = Reading::new(app, space).await?;
    match read_repo(app, &r, repo, None).await {
        Err(e) if no_such_space(&e) => refused(app, &named, &e),
        other => other,
    }
}

/// The conversations `uris`, URIs of records in spaces, name a message of
/// `did`'s in, each read again as [`convo_repo`] reads it; any other URI
/// is left out. As `refreshRecords` has them read once written.
pub async fn refreshed(app: &App, did: &str, uris: &[String]) {
    let mut named: Vec<SpaceRef> = Vec::new();
    for at in uris
        .iter()
        .filter_map(|u| atproto::space::SpaceRecordUri::parse(u).ok())
    {
        if at.author == did && at.space.kind == super::KIND && !named.contains(&at.space) {
            named.push(at.space);
        }
    }
    for space in named {
        if let Err(e) = convo_repo(app, &space, did).await {
            tracing::info!(%did, %space, error = %format!("{e:#}"), "refreshRecords: a conversation failed to be read");
        }
    }
}

/// Reads what `update`, a notice of a change to `space`, a
/// conversation's, says changed: a member's messages, where grain-serve
/// was in step; else, after a write of its authority's (its member list,
/// policy and labels are there), a notice missed, a registration lapsed,
/// a writer taken out or the space deleted, the conversation whole, which
/// confirms each before anything is dropped. A notice of a conversation
/// the index does not hold, or of a kind not known, reads nothing.
pub async fn apply(app: &App, space: &SpaceRef, update: &SpaceUpdate) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let spaces = syncer(app)?;
    let named = space.to_string();
    let known = index.chat_convo(&named)?.is_some();
    if !known || matches!(update, SpaceUpdate::Other(_)) {
        return Ok(());
    }
    let missed = spaces.missed(&named, update);
    match update {
        SpaceUpdate::Writer(WriterUpdate::Write(w)) if !missed && w.repo != space.authority => {
            convo_repo(app, space, &w.repo).await
        }
        _ => {
            convo(app, space).await?;
            if let Some(rev) = revision(update) {
                spaces.seen(&named, rev);
            }
            Ok(())
        }
    }
}

/// The refusal `e` names, if a host gave one.
fn refusal(e: &anyhow::Error) -> Option<&str> {
    grain::telemetry::refusal(e).map(|x| x.error.as_str())
}

/// Whether `e` says the space's authority is gone, or switched off at its
/// PDS, or its DID is no one's: nobody may read the conversation for now.
fn gone(e: &anyhow::Error) -> bool {
    use atproto_client::identity::Error;
    let no_ones = matches!(e.downcast_ref::<Error>(), Some(Error::NoSuchDid(_)));
    let off = [
        "RepoDeactivated",
        "RepoTakendown",
        "RepoSuspended",
        "RepoNotFound",
    ];
    no_ones || refusal(e).is_some_and(|x| off.contains(&x))
}

/// Forgets the conversation `space`, as `why` says, and everything kept
/// of it.
fn forget(app: &App, space: &str, why: &str) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let forgotten = index.forget_convo(space)?;
    tracing::info!(%space, why, forgotten, "a conversation forgotten");
    syncer(app)?.forget(space);
    Ok(())
}

/// Hides the conversation `space`, refused as `e` says, from now on: and
/// forgets it where the refusals have lasted [`REFUSED_FOR`].
fn refused(app: &App, space: &str, e: &anyhow::Error) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let since = index.refuse_convo(space)?.unwrap_or_default();
    let long_ago = grain::keys::now_micros().saturating_sub(REFUSED_FOR * 1_000_000);
    if since < grain::keys::iso(long_ago) {
        return forget(app, space, "refused for 72 hours");
    }
    tracing::info!(%space, %since, error = %format!("{e:#}"), "a conversation refused, and hidden");
    Ok(())
}

/// The accounts in a conversation started by `authority`, as its
/// `members` list says: its authority, reading and writing, and each
/// account it names but Grain's own (`grain`: its appview, and its
/// moderation account), which are no people in it.
pub fn accounts(authority: &str, grain: &[&str], members: &[Member]) -> Vec<Member> {
    let theirs = Member {
        did: authority.to_string(),
        read: true,
        write: true,
    };
    let others = members
        .iter()
        .filter(|m| !grain.contains(&m.did.as_str()) && m.did != authority);
    std::iter::once(theirs).chain(others.cloned()).collect()
}

/// Reads the conversation `space` whole: a refusal is the caller's to
/// read ([`convo`]).
async fn read(app: &App, space: &SpaceRef) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let grain = app.did.as_deref().context("this server has no DID")?;
    let named = space.to_string();
    // A fresh credential, which says whether grain-serve may still read
    // it, and registers it again.
    syncer(app)?.credentials.forget_space(&named);
    let r = Reading::new(app, space).await?;
    let members = r.members().await?;
    let ours: Vec<&str> = std::iter::once(grain)
        .chain(app.moderation.as_deref())
        .collect();
    let accounts = accounts(&space.authority, &ours, &members);
    let published = !members.is_empty();
    index.keep_convo(&named, &space.authority, r.host(), published, &accounts)?;
    // Grain's moderation account labels there only where named writing.
    let moderation = app.moderation.as_deref();
    let moderation = moderation.filter(|m| members.iter().any(|x| x.did == *m && x.write));
    index.keep_chat_labels(&named, &r.takedowns(moderation).await?)?;
    let writers = r.writers().await?;
    // The messages of those who may write, though the writer set lists
    // others: it is the authority's claim, needed but not enough. A
    // member's repo failing to be read (deactivated, gone, its PDS down)
    // says nothing of the conversation: its messages kept stay, and the
    // others are read.
    for account in accounts.iter().filter(|a| a.write) {
        let repo = account.did.as_str();
        let listed = writers.get(repo);
        let kept = index.chat_repo(&named, repo)?;
        let unchanged = match (listed, &kept) {
            (Some(Some(rev)), Some(kept)) => *rev == kept.rev,
            // Never wrote there, and nothing of it is kept.
            (None, None) => true,
            _ => false,
        };
        if !unchanged && let Err(e) = read_repo(app, &r, repo, listed).await {
            tracing::info!(space = %named, %repo, error = %format!("{e:#}"), "a member's messages failed to be read");
        }
    }
    Ok(())
}

/// `repo`'s messages in the conversation `r` reads, read again and kept:
/// from the revision read before where a read before vouched for one,
/// else whole, as is one whose writes since cannot be read; none for a
/// repo its writer set entry says was taken out (`listed`), as
/// `listWriters` confirms, or its PDS says has none there.
async fn read_repo(
    app: &App,
    r: &Reading<'_>,
    repo: &str,
    listed: Option<&Option<String>>,
) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let named = r.space.to_string();
    let kept = index.chat_repo(&named, repo)?;
    let since = match kept.as_ref().filter(|k| k.hash.is_some()) {
        Some(from) if listed != Some(&None) => r.since(repo, from).await.ok(),
        _ => None,
    };
    let read = match since {
        Some(read) => read,
        None if listed == Some(&None) => Read::none(),
        None => {
            let rev = listed.cloned().flatten();
            match r.whole(repo, rev.as_deref()).await {
                Err(e) if refusal(&e) == Some("RepoNotFound") => Read::none(),
                other => other?,
            }
        }
    };
    let message = |rkey: &str, cid: &str, value: &serde_json::Value| {
        let message = index.chat_message(rkey, cid, value);
        message.inspect_err(|e| tracing::info!(space = %named, %repo, %rkey, error = %e, "a message passed over")).ok()
    };
    match read {
        Read::Whole { records, at } => {
            let messages = records.iter();
            let messages = messages.filter_map(|m| message(&m.rkey, &m.cid.to_string(), &m.value));
            let messages = Messages::Whole(messages.collect());
            index.keep_chat_repo(&named, repo, at.as_ref(), messages)?;
        }
        Read::Changes { changes, at } => {
            let changed = changes.into_iter().map(|c| {
                let cid = c.value.as_ref().map(cid_of).unwrap_or_default();
                let now = c.value.as_ref().and_then(|v| message(&c.rkey, &cid, v));
                (c.rkey, now)
            });
            let messages = Messages::Changed(changed.collect());
            index.keep_chat_repo(&named, repo, Some(&at), messages)?;
        }
    }
    Ok(())
}

/// The CID `value`, a record's, comes to.
fn cid_of(value: &serde_json::Value) -> String {
    let record = atproto::drisl::Value::from_json(value);
    let bytes = record
        .map(|r| atproto::drisl::encode(&r))
        .unwrap_or_default();
    atproto::cid::Cid::of_cbor(&bytes).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(did: &str, read: bool, write: bool) -> Member {
        Member {
            did: did.into(),
            read,
            write,
        }
    }

    #[test]
    fn a_conversations_accounts_are_its_authority_and_those_it_names() {
        let (a, b, c, g, m) = (
            "did:plc:a",
            "did:plc:b",
            "did:plc:c",
            "did:web:grain.social",
            "did:plc:moderation",
        );
        let listed = [
            member(b, true, true),
            member(g, true, false),
            member(c, true, false),
            member(m, false, true),
        ];
        let found = accounts(a, &[g, m], &listed);
        assert_eq!(
            found,
            [
                member(a, true, true),
                member(b, true, true),
                member(c, true, false)
            ]
        );
        // The authority named too is the authority.
        let named = [member(a, false, false), member(b, true, true)];
        assert_eq!(
            accounts(a, &[g], &named),
            [member(a, true, true), member(b, true, true)]
        );
        assert_eq!(accounts(a, &[g], &[]), [member(a, true, true)]);
    }

    #[test]
    fn a_record_comes_to_its_cid() {
        let value = serde_json::json!({"text": "hi", "createdAt": "2026-01-01T00:00:00Z"});
        assert!(cid_of(&value).starts_with("bafyrei"));
        assert_ne!(cid_of(&value), cid_of(&serde_json::json!({"text": "ho"})));
    }

    #[tokio::test]
    async fn refusals_hide_a_conversation_until_they_last_72_hours() {
        let app = crate::groups::session::tests::app(true, true);
        let index = app.index.as_ref().unwrap();
        let space = "at:space/did:plc:a/social.grain.chat.convo/1";
        let refusal = anyhow::anyhow!("refused");
        refused(&app, space, &refusal).unwrap();
        let a = Member {
            did: "did:plc:a".into(),
            read: true,
            write: true,
        };
        index
            .keep_convo(space, "did:plc:a", "https://pds.test", true, &[a])
            .unwrap();
        refused(&app, space, &refusal).unwrap();
        assert!(
            index
                .chat_convo(space)
                .unwrap()
                .unwrap()
                .refused_at
                .is_some()
        );
        index.read(|db| {
            let sql =
                "UPDATE chat_convo SET refused_at = '2020-01-01T00:00:00.000Z' WHERE space = ?1";
            db.execute(sql, [space]).unwrap()
        });
        refused(&app, space, &refusal).unwrap();
        assert_eq!(index.chat_convo(space).unwrap(), None, "forgotten");
    }

    #[tokio::test]
    async fn a_server_reading_no_conversations_reads_none() {
        let app = crate::groups::session::tests::app(false, true);
        all(&app).await;
        anew(&app).await;
        let space = SpaceRef::parse("at:space/did:plc:a/social.grain.chat.convo/1").unwrap();
        assert!(convo(&app, &space).await.is_err());
        assert!(convo_repo(&app, &space, "did:plc:a").await.is_err());
        let uri = format!("{space}/did:plc:a/{}/1", crate::index::chat::MESSAGE);
        refreshed(&app, "did:plc:a", &[uri]).await;
        let lapsed = serde_json::json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": "3l2fhtq5xwk2a"});
        let lapsed = SpaceUpdate::from_json(&lapsed).unwrap();
        assert!(apply(&app, &space, &lapsed).await.is_err());
        start(Arc::new(app));
    }
}
