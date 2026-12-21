//! Keeping a copy of each private account's space, and of each account's
//! close friends' ([`Kind`]), as conversations are kept
//! ([`crate::chat::sync`], docs/chat.md's "Keeping a copy"):
//! grain-serve learns of one from `social.grain.sync.refreshRecords`
//! naming the space, as HUD's `members` refreshes it after changing its
//! members, or a record in it ([`refreshed`]), and of its changes from the
//! account's PDS's notices ([`apply`]); it reads every space it holds
//! again every hour, and every minute those whose account's identity
//! changed ([`start`]).
//!
//! A read of a space ([`space`]) buys a credential anew, which says
//! whether grain-serve may still read it, then lists its writer set, and
//! reads what of it changed since the read before ([`read`]): its
//! published member list, from the writes to the account's repo there
//! since the revision it was read to; the `!takedown` labels of the
//! account and of Grain's moderation account, where either's repo moved;
//! and each writing member's records there whose writer set entry is at a
//! revision not yet read. Nothing changed, the listing is all it costs.
//! Of what it reads, only what counts is kept ([`counted`]): what the
//! account alone writes there ([`Kind::own`]: a private account's
//! galleries, items, photos, EXIF and stories; its close friends'
//! stories), and the favorites and comments of members who may write whose
//! subject is a record in the same space. A repo the writer set lists of
//! an account neither the authority nor a writing member is left out, and
//! of a close friends' member list, only its friends are kept, those
//! writing and not reading ([`Kind::counts`]).
//!
//! Nothing is dropped on a notice alone, and a failed read is judged as a
//! conversation's is ([`crate::spaces::sync::judged`]): forgotten on
//! `SpaceDeleted`, hidden on any other refusal and forgotten once the
//! refusals have lasted 72 hours, left as it is on anything else.

use super::{Kind, REACTIONS};
use crate::App;
use crate::index::Index;
use crate::index::chat::RepoAt;
use crate::index::private::{Record, Records};
use crate::spaces::member::{Members, Read, Reading, accounts, cid_of, unchanged};
use crate::spaces::sync::{Judged, judged, keep_reading, lasted, no_such_space, revision, syncer};
use anyhow::{Context, Result};
use atproto::space::{SpaceRecordUri, SpaceRef, SpaceUpdate, WriterUpdate};
use atproto_client::sender::BoxFuture;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// Reads every space of either kind the index holds now and every hour,
/// and every minute those to read anew, on the runtime this is called on,
/// for a server that reads them.
pub fn start(app: Arc<App>) {
    keep_reading(app, all_of, anew_of);
}

fn all_of(app: &App) -> BoxFuture<'_, ()> {
    Box::pin(all(app))
}

fn anew_of(app: &App) -> BoxFuture<'_, ()> {
    Box::pin(anew(app))
}

/// Reads every space of either kind the index holds again, each by what
/// changed since it was read ([`read`]).
pub async fn all(app: &App) {
    let Some(index) = &app.index else { return };
    for kind in Kind::ALL {
        let held = index.private_spaces(kind).unwrap_or_default();
        read_each(app, kind, held).await;
    }
}

/// Reads anew each space whose account's identity changed since it was
/// read ([`Index::private_authority_moved`]).
pub async fn anew(app: &App) {
    let Some(index) = &app.index else { return };
    for kind in Kind::ALL {
        let moved = index.private_spaces_anew(kind).unwrap_or_default();
        read_each(app, kind, moved).await;
    }
}

/// Reads the spaces of `kind` of each of `accounts` again, one at a time,
/// each failure logged.
async fn read_each(app: &App, kind: Kind, accounts: Vec<String>) {
    for did in accounts {
        let named = kind.space(&did);
        if let Err(e) = space(app, kind, &named).await {
            tracing::info!(space = %named, error = %format!("{e:#}"), "an account's space failed to be read");
        }
    }
}

/// Reads `space`, an account's of `kind`, again ([`read`]), and keeps what
/// it says, hides it or forgets it.
pub async fn space(app: &App, kind: Kind, space: &SpaceRef) -> Result<()> {
    let named = space.to_string();
    let turn = syncer(app)?.turn(&named);
    let _turn = turn.lock().await;
    match judged(read(app, kind, space).await)? {
        Judged::Read => Ok(()),
        Judged::Deleted => forget(app, kind, &space.authority, "its space was deleted"),
        Judged::Refused(e) => refused(app, kind, &space.authority, &e),
    }
}

/// Reads `repo`'s records in `space` again, whatever its writer set says:
/// the space ([`space`]) where the index does not hold it, or `repo` is
/// its account, whose repo there holds its member list and labels too, or
/// Grain's moderation account, whose repo there holds its labels; nothing
/// for a repo of no member who may write there.
pub async fn space_repo(app: &App, kind: Kind, space: &SpaceRef, repo: &str) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let held = index.private_synced(kind, &space.authority)?.is_some();
    let labels = repo == space.authority || app.moderation.as_deref() == Some(repo);
    if !held || labels {
        return self::space(app, kind, space).await;
    }
    let member = index.private_member(kind, &space.authority, repo)?;
    if !member.is_some_and(|m| m.write) {
        return Ok(());
    }
    let named = space.to_string();
    let turn = syncer(app)?.turn(&named);
    let _turn = turn.lock().await;
    let r = Reading::new(app, space, kind.read()).await?;
    match read_repo(index, kind, &r, repo, None).await {
        Err(e) if no_such_space(&e) => refused(app, kind, &space.authority, &e),
        other => other,
    }
}

/// The private accounts' spaces and close friends' spaces `uris` name,
/// each read again: the caller's own space, named by its `at:space/` URI,
/// as HUD's `members` refreshes it, read as [`space`] reads it; one the
/// caller wrote a record in, named by the record's URI, the caller's
/// records there read as [`space_repo`] reads them. Any other URI is left
/// out. As `refreshRecords` has them read once written.
pub async fn refreshed(app: &App, did: &str, uris: &[String]) {
    let mut named: Vec<(Kind, SpaceRef, Option<String>)> = Vec::new();
    for uri in uris {
        let found = match SpaceRecordUri::parse(uri) {
            Ok(at) if at.author == did => Some((at.space, Some(at.author))),
            Ok(_) => None,
            Err(_) => SpaceRef::parse(uri)
                .ok()
                .filter(|s| s.authority == did)
                .map(|s| (s, None)),
        };
        let ours = found.and_then(|(s, author)| Some((Kind::of(&s)?, s, author)));
        if let Some(found) = ours.filter(|f| !named.contains(f)) {
            named.push(found);
        }
    }
    for (kind, space, author) in named {
        let read = match &author {
            Some(author) => space_repo(app, kind, &space, author).await,
            None => self::space(app, kind, &space).await,
        };
        if let Err(e) = read {
            tracing::info!(%did, %space, error = %format!("{e:#}"), "refreshRecords: an account's space failed to be read");
        }
    }
}

/// Reads what `update`, a notice of a change to `space`, an account's of
/// `kind`, says changed: a member's records, where grain-serve was in
/// step; else, after a write of the account's (its member list, policy
/// and labels are there), a notice missed, a registration lapsed, a
/// writer taken out or the space deleted, the space ([`space`]), which
/// confirms each before anything is dropped. A notice of a space the
/// index does not hold, or of a kind not known, reads nothing.
pub async fn apply(app: &App, kind: Kind, space: &SpaceRef, update: &SpaceUpdate) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let spaces = syncer(app)?;
    let named = space.to_string();
    let known = index.private_synced(kind, &space.authority)?.is_some();
    if !known || matches!(update, SpaceUpdate::Other(_)) {
        return Ok(());
    }
    let missed = spaces.missed(&named, update);
    match update {
        SpaceUpdate::Writer(WriterUpdate::Write(w)) if !missed && w.repo != space.authority => {
            space_repo(app, kind, space, &w.repo).await
        }
        _ => {
            self::space(app, kind, space).await?;
            if let Some(rev) = revision(update) {
                spaces.seen(&named, rev);
            }
            Ok(())
        }
    }
}

/// Forgets `account`'s space of `kind`, as `why` says, and everything
/// kept of it.
fn forget(app: &App, kind: Kind, account: &str, why: &str) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let forgotten = index.forget_private(kind, account)?;
    tracing::info!(%account, kind = kind.name(), why, forgotten, "an account's space forgotten");
    syncer(app)?.forget(&kind.space(account).to_string());
    Ok(())
}

/// Hides `account`'s space of `kind`, refused as `e` says, from now on:
/// and forgets it where the refusals have lasted 72 hours.
fn refused(app: &App, kind: Kind, account: &str, e: &anyhow::Error) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let since = index.refuse_private(kind, account)?.unwrap_or_default();
    if lasted(&since) {
        return forget(app, kind, account, "refused for 72 hours");
    }
    tracing::info!(%account, kind = kind.name(), %since, error = %format!("{e:#}"), "an account's space refused, and hidden");
    Ok(())
}

/// Reads the space `space`, of `kind`, again: a refusal is the caller's
/// to read ([`space`]). Where the index holds it as read to a revision of
/// the space, at the account's PDS now ([`Synced::since`]), only what
/// changed since is read: the writer set's entries moved since, and
/// nothing more where none did (or a label lapsing, its labels); the
/// member list, where the account's repo there moved ([`members_moved`]);
/// the labels, where the account's or Grain's moderation account's repo
/// moved; and the repos listed of those who may write. Else, or where the
/// member list's changes cannot be read, the space is read whole: its
/// member list in place of the one kept, and every writing member's repo
/// listed at a revision not yet read. The space's revision is kept once
/// every repo listed was read, so that a repo failing to be read is read
/// again. Of the members the list names, those that are its people are
/// kept ([`Kind::counts`]): every one of a private account's; of a close
/// friends', the account and its friends.
///
/// [`Synced::since`]: crate::index::private::Synced::since
async fn read(app: &App, kind: Kind, space: &SpaceRef) -> Result<()> {
    let index = app.index.as_ref().context("no index")?;
    let grain = app.did.as_deref().context("this server has no DID")?;
    let account = space.authority.as_str();
    // A fresh credential, which says whether grain-serve may still read
    // it, and registers it again.
    syncer(app)?.credentials.forget_space(&space.to_string());
    let r = Reading::new(app, space, kind.read()).await?;
    let held = index.private_synced(kind, account)?;
    let since = held.as_ref().and_then(|h| h.since(r.host()));
    let (mut writers, mut newest) = r.writers_since(since).await?;
    let lapsing = held.as_ref().is_some_and(|h| h.lapsing);
    if since.is_some() && writers.is_empty() && !lapsing {
        return Ok(());
    }
    let listed = writers.get(account).cloned().flatten();
    let kept = held.as_ref().and_then(|h| h.members.as_ref());
    let read = match kept.filter(|_| since.is_some()) {
        Some(kept) => members_moved(&r, grain, kept, &writers).await?,
        None => Some(r.members_whole(listed.as_deref()).await?),
    };
    // Read whole, the member list says who may write: every repo the
    // writer set lists is read where it is at a revision not yet read.
    let whole = matches!(read, Some(Members::Whole { .. }));
    if whole && since.is_some() {
        (writers, newest) = r.writers_since(None).await?;
    }
    let moderation = app.moderation.as_deref();
    let ours: Vec<&str> = std::iter::once(grain).chain(moderation).collect();
    let was = held.as_ref().is_some_and(|h| h.moderated);
    let (moderated, writing) = match read {
        None => (was, None),
        Some(Members::Changes { changes, at }) => {
            // Grain's moderation account labels there only where named
            // writing; neither it nor Grain's appview is a person in it.
            let named = changes
                .iter()
                .find(|(did, _)| Some(did.as_str()) == moderation);
            let moderated = named.map_or(was, |(_, m)| m.as_ref().is_some_and(|m| m.write));
            let people = changes.into_iter();
            let people: Vec<_> = people
                .filter(|(did, _)| !ours.contains(&did.as_str()))
                .map(|(did, m)| (did, m.filter(|m| kind.counts(account, m))))
                .collect();
            index.change_private(kind, account, &people, &at, moderated)?;
            (moderated, None)
        }
        Some(Members::Whole { members, at }) => {
            let moderated =
                moderation.is_some_and(|m| members.iter().any(|x| x.did == m && x.write));
            let mut accounts = accounts(account, &ours, &members);
            accounts.retain(|m| kind.counts(account, m));
            let published = !members.is_empty();
            index.keep_private(
                kind,
                account,
                r.host(),
                published,
                &accounts,
                at.as_ref(),
                moderated,
            )?;
            (moderated, Some(accounts))
        }
    };
    let moved = |repo: Option<&str>| repo.is_some_and(|repo| writers.contains_key(repo));
    if whole || lapsing || moved(Some(account)) || moved(moderation) {
        let (hidden, lapsing) = r.labels(moderation.filter(|_| moderated)).await?;
        index.keep_private_labels(kind, account, &hidden, lapsing)?;
    }
    // The records of those who may write, though the writer set lists
    // others: it is the account's claim, needed but not enough.
    let repos: Vec<String> = match writing {
        Some(accounts) => accounts
            .into_iter()
            .filter(|a| a.write)
            .map(|a| a.did)
            .collect(),
        None => {
            let mut repos = Vec::new();
            for repo in writers.keys() {
                if index
                    .private_member(kind, account, repo)?
                    .is_some_and(|m| m.write)
                {
                    repos.push(repo.clone());
                }
            }
            repos
        }
    };
    // A repo failing to be read says nothing of the space: what is kept
    // of it stays, and the others are read.
    let mut read_all = true;
    for repo in &repos {
        let listed = writers.get(repo);
        let kept = index.private_repo(kind, account, repo)?;
        if !unchanged(listed, kept.as_ref())
            && let Err(e) = read_repo(index, kind, &r, repo, listed).await
        {
            tracing::info!(space = %r.space, %repo, error = %format!("{e:#}"), "a member's records failed to be read");
            read_all = false;
        }
    }
    if read_all && let Some(newest) = newest {
        index.private_read_to(kind, account, &newest)?;
    }
    Ok(())
}

/// The member list of the space `r` reads, read on from `kept`, where it
/// was read to: none where the account's repo there did not move since, as
/// `writers`, its writer set's entries moved since, say. Read whole where
/// its changes name Grain's appview, `grain`, as when the list is
/// published or withdrawn.
async fn members_moved(
    r: &Reading<'_>,
    grain: &str,
    kept: &RepoAt,
    writers: &HashMap<String, Option<String>>,
) -> Result<Option<Members>> {
    let listed = writers.get(r.space.authority.as_str());
    if listed.is_none() || unchanged(listed, Some(kept)) {
        return Ok(None);
    }
    let listed = listed.cloned().flatten();
    let read = r.members_since(kept, listed.as_deref()).await?;
    let ours = |changes: &[(String, Option<_>)]| changes.iter().any(|(did, _)| did == grain);
    match read {
        Members::Changes { ref changes, .. } if ours(changes) => {
            Ok(Some(r.members_whole(listed.as_deref()).await?))
        }
        read => Ok(Some(read)),
    }
}

/// `repo`'s records in the space `r` reads, of `kind`, read again
/// ([`Reading::repo`]), and those that count kept.
async fn read_repo(
    index: &Index,
    kind: Kind,
    r: &Reading<'_>,
    repo: &str,
    listed: Option<&Option<String>>,
) -> Result<()> {
    let account = r.space.authority.as_str();
    let named = r.space.to_string();
    let kept = index.private_repo(kind, account, repo)?;
    let read = r.repo(repo, kept.as_ref(), listed).await?;
    let counts = |collection: &str, rkey: &str, cid: &str, value: &Value| {
        let found = counted(index, kind, &named, account, repo, collection, value);
        let found = found.inspect_err(|why| tracing::info!(space = %named, %repo, %collection, %rkey, %why, "a record passed over"));
        found.ok().map(|subject| Record {
            collection: collection.to_string(),
            rkey: rkey.to_string(),
            cid: cid.to_string(),
            value: value.to_string(),
            subject,
            created_at: value["createdAt"].as_str().unwrap_or_default().to_string(),
        })
    };
    match read {
        Read::Whole { records, at } => {
            let records = records
                .iter()
                .filter_map(|x| counts(&x.collection, &x.rkey, &x.cid.to_string(), &x.value));
            let records = Records::Whole(records.collect());
            index.keep_private_repo(kind, account, repo, at.as_ref(), records)?;
        }
        Read::Changes { changes, at } => {
            let changed = changes.into_iter().map(|c| {
                let cid = c.value.as_ref().map(cid_of).unwrap_or_default();
                let now = c.value.as_ref();
                let now = now.and_then(|v| counts(&c.collection, &c.rkey, &cid, v));
                (c.collection, c.rkey, now)
            });
            let records = Records::Changed(changed.collect());
            index.keep_private_repo(kind, account, repo, Some(&at), records)?;
        }
    }
    Ok(())
}

/// Whether `author`'s record `value`, of `collection`, counts in `space`,
/// `account`'s of `kind`: one of the account's own there ([`Kind::own`]),
/// or one of [`REACTIONS`] whose subject is a record in the same space,
/// either fitting its lexicon. The subject of one that counts, if it has
/// one; or why not.
fn counted(
    index: &Index,
    kind: Kind,
    space: &str,
    account: &str,
    author: &str,
    collection: &str,
    value: &Value,
) -> Result<Option<String>, String> {
    let subject = value["subject"].as_str();
    let within = subject.filter(|s| s.strip_prefix(space).is_some_and(|r| r.starts_with('/')));
    let reaction = REACTIONS.contains(&collection);
    let own = author == account && kind.own().contains(&collection);
    if reaction && within.is_none() {
        return Err("of no record in this space".into());
    }
    if !reaction && !own {
        return Err("not the account's".into());
    }
    index.fits(collection, value).map_err(|e| e.to_string())?;
    Ok(within.filter(|_| reaction).map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::private::{KEY, KIND};
    use serde_json::json;

    const A: &str = "did:plc:a";
    const B: &str = "did:plc:b";

    #[test]
    fn only_the_accounts_own_and_reactions_within_count() {
        let index = Index::memory().unwrap();
        let space = Kind::Private.space(A).to_string();
        let gallery = format!("{space}/{A}/social.grain.gallery/1");
        let made = json!({"$type": "social.grain.gallery", "title": "Rides", "createdAt": "2026-12-07T00:00:00Z"});
        let fav = |subject: &str| json!({"$type": "social.grain.favorite", "subject": subject, "createdAt": "2026-12-07T00:00:00Z"});
        let count = |author, collection, value: &Value| {
            counted(&index, Kind::Private, &space, A, author, collection, value)
        };
        assert_eq!(count(A, "social.grain.gallery", &made), Ok(None));
        assert!(
            count(B, "social.grain.gallery", &made).is_err(),
            "not B's to post"
        );
        assert_eq!(
            count(B, "social.grain.favorite", &fav(&gallery)),
            Ok(Some(gallery.clone()))
        );
        assert_eq!(
            count(A, "social.grain.favorite", &fav(&gallery)),
            Ok(Some(gallery.clone()))
        );
        // Of a public record, or of another space's, or one that
        // only starts as this space's name does: none counts.
        let public = format!("at://{A}/social.grain.gallery/1");
        let other = format!("{}/{A}/social.grain.gallery/1", Kind::Private.space(B));
        let longer = format!("{space}x/{A}/social.grain.gallery/1");
        for subject in [public, other, longer] {
            assert!(count(B, "social.grain.favorite", &fav(&subject)).is_err());
        }
        // Not fitting its lexicon, or not of its collection.
        let untitled =
            json!({"$type": "social.grain.gallery", "createdAt": "2026-12-07T00:00:00Z"});
        assert!(count(A, "social.grain.gallery", &untitled).is_err());
        assert!(count(A, "social.grain.story", &made).is_err());
        // Among close friends, the account's stories alone, and what is
        // of a record there: not of one in its private account's space.
        let friends = Kind::CloseFriends.space(A).to_string();
        let among = |author, collection, value: &Value| {
            counted(
                &index,
                Kind::CloseFriends,
                &friends,
                A,
                author,
                collection,
                value,
            )
        };
        assert!(among(A, "social.grain.gallery", &made).is_err());
        let story = format!("{friends}/{A}/social.grain.story/1");
        assert_eq!(
            among(B, "social.grain.favorite", &fav(&story)),
            Ok(Some(story))
        );
        assert!(among(B, "social.grain.favorite", &fav(&gallery)).is_err());
    }

    #[test]
    fn a_private_accounts_space_is_keyed_self() {
        let space = Kind::Private.space(A);
        assert_eq!(space.to_string(), format!("at:space/{A}/{KIND}/{KEY}"));
    }

    #[tokio::test]
    async fn a_server_reading_no_spaces_reads_none() {
        let app = crate::groups::session::tests::app(false, true);
        all(&app).await;
        anew(&app).await;
        all_of(&app).await;
        anew_of(&app).await;
        let named = Kind::Private.space(A);
        assert!(space(&app, Kind::Private, &named).await.is_err());
        assert!(space_repo(&app, Kind::Private, &named, B).await.is_err());
        let uri = format!("{named}/{A}/social.grain.gallery/1");
        refreshed(&app, A, &[uri, named.to_string()]).await;
        let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": "3l2fhtq5xwk2a"});
        let lapsed = SpaceUpdate::from_json(&lapsed).unwrap();
        assert!(apply(&app, Kind::Private, &named, &lapsed).await.is_err());
        start(Arc::new(app));
    }

    #[tokio::test]
    async fn refusals_hide_a_space_until_they_last_72_hours() {
        let app = crate::groups::session::tests::app(true, true);
        let index = app.index.as_ref().unwrap();
        let refusal = anyhow::anyhow!("refused");
        refused(&app, Kind::Private, A, &refusal).unwrap();
        let a = crate::index::chat::Member {
            did: A.into(),
            read: true,
            write: true,
        };
        index
            .keep_private(
                Kind::Private,
                A,
                "https://pds.test",
                true,
                &[a],
                None,
                false,
            )
            .unwrap();
        refused(&app, Kind::Private, A, &refusal).unwrap();
        let held = index.private_space(Kind::Private, A).unwrap().unwrap();
        assert!(held.refused_at.is_some());
        index.writing(|db| {
            let sql =
                "UPDATE private_space SET refused_at = '2020-01-01T00:00:00.000Z' WHERE did = ?1";
            db.execute(sql, [A]).unwrap()
        });
        refused(&app, Kind::Private, A, &refusal).unwrap();
        let held = index.private_space(Kind::Private, A).unwrap();
        assert_eq!(held, None, "forgotten");
    }
}
