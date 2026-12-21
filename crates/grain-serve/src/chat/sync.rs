//! Keeping a copy of each conversation, as its space says it is
//! ([`crate::spaces::member`]) and docs/chat.md's "Keeping a copy" has it.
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
//! the refusals have lasted [`REFUSED_FOR`] ([`judged`]). Any other
//! failure, a host failing on the way (`UpstreamFailure`) among them,
//! leaves the copy as it is, to be read again with the next notice,
//! refresh or hourly read.
//!
//! A registration lapses with its credential, ten minutes on, and is not
//! renewed while nothing changes: the authority's PDS says it lapsed
//! (`#registrationExpired`) with the next write, which reads the
//! conversation whole and so registers again, the whole writer set listed.

use crate::App;
use crate::index::chat::{MESSAGE, Messages, REACTION, Reactions};
use crate::spaces::member::{Read, Reading, accounts, cid_of, unchanged};
#[cfg(doc)]
use crate::spaces::sync::{BACKSTOP, EVERY, REFUSED_FOR};
use crate::spaces::sync::{Judged, judged, keep_reading, lasted, no_such_space, revision, syncer};
use anyhow::{Context, Result};
use atproto::space::{SpaceRef, SpaceUpdate, WriterUpdate};
use atproto_client::sender::BoxFuture;
use std::sync::Arc;

/// The collections a conversation's writers' repos are read for.
const READ: &[&str] = &[MESSAGE, REACTION];

/// Reads every conversation the index holds now and every [`BACKSTOP`],
/// and every [`EVERY`] those to read anew, on the runtime this is called
/// on, for a server that reads them.
pub fn start(app: Arc<App>) {
    keep_reading(app, all_of, anew_of);
}

fn all_of(app: &App) -> BoxFuture<'_, ()> {
    Box::pin(all(app))
}

fn anew_of(app: &App) -> BoxFuture<'_, ()> {
    Box::pin(anew(app))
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

/// Reads the conversation `space` whole, and keeps what it says, hides
/// it or forgets it.
pub async fn convo(app: &App, space: &SpaceRef) -> Result<()> {
    let named = space.to_string();
    let turn = syncer(app)?.turn(&named);
    let _turn = turn.lock().await;
    match judged(read(app, space).await)? {
        Judged::Read => Ok(()),
        Judged::Deleted => forget(app, &named, "its space was deleted"),
        Judged::Refused(e) => refused(app, &named, &e),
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
    let r = Reading::new(app, space, READ).await?;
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
    if lasted(&since) {
        return forget(app, space, "refused for 72 hours");
    }
    tracing::info!(%space, %since, error = %format!("{e:#}"), "a conversation refused, and hidden");
    Ok(())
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
    let r = Reading::new(app, space, READ).await?;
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
        if !unchanged(listed, kept.as_ref())
            && let Err(e) = read_repo(app, &r, repo, listed).await
        {
            tracing::info!(space = %named, %repo, error = %format!("{e:#}"), "a member's messages failed to be read");
        }
    }
    Ok(())
}

/// `repo`'s messages in the conversation `r` reads, and its reactions to
/// messages there, read again ([`Reading::repo`]) and kept.
async fn read_repo(
    app: &App,
    r: &Reading<'_>,
    repo: &str,
    listed: Option<&Option<String>>,
) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let named = r.space.to_string();
    let kept = index.chat_repo(&named, repo)?;
    let read = r.repo(repo, kept.as_ref(), listed).await?;
    let message = |rkey: &str, cid: &str, value: &serde_json::Value| {
        let message = index.chat_message(rkey, cid, value);
        message.inspect_err(|e| tracing::info!(space = %named, %repo, %rkey, error = %e, "a message passed over")).ok()
    };
    let reaction = |rkey: &str, cid: &str, value: &serde_json::Value| {
        let reaction = index.chat_reaction(&named, rkey, cid, value);
        reaction.inspect_err(|e| tracing::info!(space = %named, %repo, %rkey, error = %e, "a reaction passed over")).ok()
    };
    match read {
        Read::Whole { records, at } => {
            let reactions = records.iter().filter(|r| r.collection == REACTION);
            let reactions =
                reactions.filter_map(|r| reaction(&r.rkey, &r.cid.to_string(), &r.value));
            let reactions = Reactions::Whole(reactions.collect());
            index.keep_chat_reactions(&named, repo, reactions)?;
            let messages = records.iter().filter(|r| r.collection == MESSAGE);
            let messages = messages.filter_map(|m| message(&m.rkey, &m.cid.to_string(), &m.value));
            let messages = Messages::Whole(messages.collect());
            index.keep_chat_repo(&named, repo, at.as_ref(), messages)?;
        }
        Read::Changes { changes, at } => {
            let (reacted, sent): (Vec<_>, Vec<_>) =
                changes.into_iter().partition(|c| c.collection == REACTION);
            let reacted = reacted.into_iter().map(|c| {
                let cid = c.value.as_ref().map(cid_of).unwrap_or_default();
                let now = c.value.as_ref().and_then(|v| reaction(&c.rkey, &cid, v));
                (c.rkey, now)
            });
            let reactions = Reactions::Changed(reacted.collect());
            index.keep_chat_reactions(&named, repo, reactions)?;
            let changed = sent.into_iter().map(|c| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::chat::Member;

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
        index.writing(|db| {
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
        all_of(&app).await;
        anew_of(&app).await;
        let space = SpaceRef::parse("at:space/did:plc:a/social.grain.chat.convo/1").unwrap();
        assert!(convo(&app, &space).await.is_err());
        assert!(convo_repo(&app, &space, "did:plc:a").await.is_err());
        let uri = format!("{space}/did:plc:a/{MESSAGE}/1");
        refreshed(&app, "did:plc:a", &[uri]).await;
        let lapsed = serde_json::json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": "3l2fhtq5xwk2a"});
        let lapsed = SpaceUpdate::from_json(&lapsed).unwrap();
        assert!(apply(&app, &space, &lapsed).await.is_err());
        start(Arc::new(app));
    }
}
