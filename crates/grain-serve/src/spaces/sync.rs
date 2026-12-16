//! grain-serve as a syncer of permissioned spaces, the part groups'
//! spaces ([`crate::groups::space`]), conversations ([`crate::chat`]) and
//! private accounts ([`crate::private`]) share: the credentials it holds,
//! one a space ([`Credentials`]), each bought registering its notify
//! endpoint with a token it signs for that space ([`Syncer::notify`]);
//! where it is in each space it has heard of ([`Syncer::missed`]);
//! listings read to their end ([`all`]); and the endpoint hosts tell it of
//! each change at ([`notifications`]), `--groups-url`, each notice handed
//! to the reader of its space's type.
//!
//! A host tells it of a change (`com.atproto.space.notifySpaceUpdate`)
//! unsigned, the token its only proof. Before registering, the host asks
//! it to confirm it asked (`com.atproto.space.confirmRegistration`), which
//! it does for a token it signed. atproto-server's [`Notifications`]
//! answers both.
//!
//! The spaces it reads as a member ([`crate::spaces::member`]),
//! conversations and private accounts, are kept as docs/chat.md's
//! "Keeping a copy" has it: each read whole every [`BACKSTOP`], and every
//! [`EVERY`] those whose authority's identity changed ([`keep_reading`]);
//! a read failing judged alike ([`judged`]): forgotten only on
//! `SpaceDeleted`, hidden on any other refusal and forgotten once the
//! refusals have lasted [`REFUSED_FOR`] ([`lasted`]), and left as it is on
//! anything else, `UpstreamFailure` among them.

use crate::App;
use anyhow::{Context, Result, bail};
use atproto::space::{NotifySpaceUpdate, SpaceCheckpoint, SpaceRef, SpaceUpdate, notify_token};
use atproto_client::sender::BoxFuture;
use atproto_client::space::{self, Credential, CredentialStore, Notify};
use atproto_client::xrpc::Xrpc;
use atproto_server::space::Notifications;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often every space read as a member is read whole, for what its
/// notices missed.
pub const BACKSTOP: Duration = Duration::from_secs(60 * 60);

/// How often the spaces read as a member whose authority's identity
/// changed are read anew.
pub const EVERY: Duration = Duration::from_secs(60);

/// How long refusals of a space read as a member last before it is
/// forgotten, in seconds: 72 hours, as long as a host keeps a writer taken
/// out listed.
pub const REFUSED_FOR: u64 = 72 * 60 * 60;

/// Reads of some spaces, by `app`.
pub type Reads = for<'a> fn(&'a App) -> BoxFuture<'a, ()>;

/// Runs `all` now and every [`BACKSTOP`], and `anew` every [`EVERY`], on
/// the runtime this is called on, for a server that reads spaces as a
/// member.
pub fn keep_reading(app: Arc<App>, all: Reads, anew: Reads) {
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

/// The syncer `app` reads spaces as, if it reads them.
pub fn syncer(app: &App) -> Result<&Syncer> {
    let groups = app.groups.as_deref();
    Ok(&groups.context("this server reads no spaces")?.spaces)
}

/// What a read of a space as a member came to.
pub enum Judged {
    /// It was read, or failed in a way that says nothing of the space.
    Read,
    /// Its host answered that it was deleted: forget it.
    Deleted,
    /// Its host refused grain-serve otherwise, or its authority is gone:
    /// hide it, as `e` says.
    Refused(anyhow::Error),
}

/// What `read`, a read of a space as a member, says of it: a failure that
/// is neither a deletion nor a refusal is the caller's, the copy left as
/// it is.
pub fn judged(read: Result<()>) -> Result<Judged> {
    match read {
        Ok(()) => Ok(Judged::Read),
        Err(e) if refusal(&e) == Some("SpaceDeleted") => Ok(Judged::Deleted),
        Err(e) if no_such_space(&e) || gone(&e) => Ok(Judged::Refused(e)),
        Err(e) => Err(e),
    }
}

/// Whether refusals since `since`, a time as [`grain::keys::iso`] writes
/// it, have lasted [`REFUSED_FOR`].
pub fn lasted(since: &str) -> bool {
    let long_ago = grain::keys::now_micros().saturating_sub(REFUSED_FOR * 1_000_000);
    since < grain::keys::iso(long_ago).as_str()
}

/// The refusal `e` names, if a host gave one.
pub fn refusal(e: &anyhow::Error) -> Option<&str> {
    grain::telemetry::refusal(e).map(|x| x.error.as_str())
}

/// Whether `e` says a space's authority is gone, or switched off at its
/// PDS, or its DID is no one's: nobody may read the space for now.
pub fn gone(e: &anyhow::Error) -> bool {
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

/// The most pages of a listing read: one longer is refused whole
/// ([`whole`]), as a part of it read as all of it would drop the rest.
const MOST_PAGES: usize = 1000;

/// The items of `listing`, a listing of `what`, read to its end, if it
/// ends within [`MOST_PAGES`] pages; each entry it passed over, as it
/// could not be read, logged.
pub async fn all<T>(mut listing: space::Listing<T>, what: &str) -> Result<Vec<T>> {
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
/// a group, grain-serve itself, or anyone, for a group not connected.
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

    /// Forgets the credentials held for the spaces whose authority is
    /// `authority`.
    pub fn forget_authority(&self, authority: &str) {
        let mut held = self.0.lock().unwrap();
        held.retain(|_, (_, c)| c.space().authority != authority);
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

/// An XRPC client of the host at `at`, as `app` asks hosts.
pub fn xrpc_at(app: &App, at: &str) -> Xrpc {
    grain::telemetry::xrpc(app.ctx.guarded.clone(), at)
}

/// A lock of each key, kept while a task holds it: one thing at a time
/// done of each group, or each conversation.
pub struct Locks<T>(Mutex<HashMap<String, Arc<T>>>);

impl<T> Default for Locks<T> {
    fn default() -> Locks<T> {
        Locks(Mutex::default())
    }
}

impl<T: Default> Locks<T> {
    /// The lock of `key`.
    pub fn of(&self, key: &str) -> Arc<T> {
        let mut held = self.0.lock().unwrap();
        held.retain(|_, lock| Arc::strong_count(lock) > 1);
        held.entry(key.to_string()).or_default().clone()
    }
}

/// grain-serve as a syncer of the spaces it reads: where hosts reach it
/// to tell it of changes, what signs the token it registers each space
/// with, the credentials it holds, and where it is in each space.
pub struct Syncer {
    /// Where hosts tell it of changes, with no trailing slash: its
    /// `--groups-url`.
    pub url: String,
    /// What signs each notify registration's token ([`Syncer::token`]).
    secret: Vec<u8>,
    /// The credentials held, by space.
    pub credentials: Arc<Credentials>,
    /// Where grain-serve is in each space it has heard of: the last
    /// revision it saw, so that a notice after one it missed is told.
    checkpoints: Mutex<HashMap<String, SpaceCheckpoint>>,
    /// Each space's reads, one at a time, by its URI ([`Syncer::turn`]).
    reading: Locks<tokio::sync::Mutex<()>>,
}

impl Syncer {
    /// A syncer told of changes at `url`, its notify tokens signed under a
    /// key made from `secret`, as they were when only groups had them, so
    /// that what hosts were registered with still holds.
    pub fn new(url: &str, secret: &[u8]) -> Syncer {
        Syncer {
            url: url.trim_end_matches('/').to_string(),
            secret: crate::cdn::hmac_sha256(secret, &[b"grain-serve group notices"]).to_vec(),
            credentials: Arc::default(),
            checkpoints: Mutex::default(),
            reading: Locks::default(),
        }
    }

    /// The token grain-serve registers `space` with.
    pub fn token(&self, space: &str) -> String {
        notify_token(&self.secret, space)
    }

    /// Where, and with what token, a credential for `space` registers
    /// grain-serve to be told of its changes.
    pub fn notify(&self, space: &str) -> Notify {
        Notify {
            endpoint: self.url.clone(),
            token: self.token(space),
        }
    }

    /// The lock of `space`'s reads: held through each, so that two never
    /// read it at once and keep where each came to out of turn.
    pub fn turn(&self, space: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.reading.of(space)
    }

    /// When the credential held for `space` lapses, in seconds since the
    /// epoch, if one is held.
    pub fn credential_expires(&self, space: &str) -> Option<u64> {
        self.credentials.expires(space)
    }

    /// Forgets all held of `space`: its credential, and where grain-serve
    /// was in it.
    pub fn forget(&self, space: &str) {
        self.credentials.forget_space(space);
        self.checkpoints.lock().unwrap().remove(space);
    }

    /// Whether `update`, a notice of `space`'s, is one to read the space
    /// whole for: it came after an update grain-serve missed (its
    /// `prevSpaceRev` is not the revision last seen), or grain-serve's
    /// registration lapsed. One in step moves the checkpoint on.
    pub fn missed(&self, space: &str, update: &SpaceUpdate) -> bool {
        let now = grain::keys::now_secs();
        let mut held = self.checkpoints.lock().unwrap();
        let checkpoint = held
            .entry(space.to_string())
            .or_insert_with(|| SpaceCheckpoint::new(None, now));
        checkpoint.observe(update, now).is_some()
    }

    /// Notes that grain-serve read `space` as it stood at `space_rev`.
    pub fn seen(&self, space: &str, space_rev: &str) {
        let now = grain::keys::now_secs();
        let mut held = self.checkpoints.lock().unwrap();
        let checkpoint = held
            .entry(space.to_string())
            .or_insert_with(|| SpaceCheckpoint::new(None, now));
        checkpoint.advance(space_rev, now);
    }
}

/// The space's revision `update` says it is at, if it says.
pub fn revision(update: &SpaceUpdate) -> Option<&str> {
    match update {
        SpaceUpdate::Writer(w) => Some(w.space_rev()),
        SpaceUpdate::RegistrationExpired { space_rev } => Some(space_rev),
        SpaceUpdate::SpaceDeleted | SpaceUpdate::Other(_) => None,
    }
}

/// The notify endpoint of `app`, if it reads spaces (it reads groups):
/// notices taken for spaces whose token is [`Syncer::token`], each read
/// apart, a private account's or a close friends' by
/// [`crate::private::sync::apply`], a conversation's by
/// [`crate::chat::sync::apply`], any other's by
/// [`crate::groups::notify::apply`].
pub fn notifications(app: &Arc<App>) -> Option<Notifications> {
    let syncer = app.groups.as_ref()?.spaces.clone();
    let tokens = move |space: &SpaceRef| Some(syncer.token(&space.to_string()));
    let app = app.clone();
    let updated = move |told: NotifySpaceUpdate| {
        let app = app.clone();
        async move {
            tokio::spawn(async move {
                let space = told.space.to_string();
                let applied = match crate::private::Kind::of(&told.space) {
                    Some(kind) => {
                        crate::private::sync::apply(&app, kind, &told.space, &told.update).await
                    }
                    None if told.space.kind == crate::chat::KIND => {
                        crate::chat::sync::apply(&app, &told.space, &told.update).await
                    }
                    None => crate::groups::notify::apply(&app, &told.space, &told.update).await,
                };
                if let Err(e) = applied {
                    tracing::info!(%space, error = %format!("{e:#}"), "a space's notice failed to apply");
                }
            });
            Ok(())
        }
    };
    Some(Notifications::new(tokens, updated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_listing_is_taken_only_whole() {
        assert_eq!(whole(vec![1, 2], None, "these").unwrap(), [1, 2]);
        let refused = whole(vec![1], Some("2"), "these").unwrap_err();
        assert_eq!(refused.to_string(), "these: over 1000 pages");
    }

    #[test]
    fn tokens_are_of_one_space() {
        let syncer = Syncer::new("https://grain.test/", b"s");
        assert_eq!(syncer.url, "https://grain.test");
        let (a, b) = (
            "at:space/did:plc:g/x.y.z/self",
            "at:space/did:plc:h/x.y.z/self",
        );
        assert_ne!(syncer.token(a), syncer.token(b));
        assert_eq!(syncer.notify(a).token, syncer.token(a));
        assert_eq!(syncer.notify(a).endpoint, "https://grain.test");
        // As grain-serve made them before atproto did: what hosts were
        // registered with still holds.
        let mac = crate::cdn::hmac_sha256(&syncer.secret, &[a.as_bytes()]);
        use base64::Engine;
        let before = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac);
        assert_eq!(syncer.token(a), before);
    }

    #[test]
    fn a_notice_after_one_missed_is_told() {
        let syncer = Syncer::new("https://grain.test", b"s");
        let space = "at:space/did:plc:g/x.y.z/self";
        let wrote = |rev: &str, prev: Option<&str>| {
            let mut w = json!({"$type": "com.atproto.space.defs#repoWrite", "repo": "did:plc:a",
                "repoRev": rev, "data": {"$bytes": "LQ8ty3iUor9cbpB7YIHwOzjr7V9P+yOiOatCVXE2rdY"},
                "spaceRev": rev});
            if let Some(prev) = prev {
                w["prevSpaceRev"] = prev.into();
            }
            SpaceUpdate::from_json(&w).unwrap()
        };
        let (a, b, c) = ("3l2fhtq5xwk2a", "3l2fhtq5xwk2b", "3l2fhtq5xwk2c");
        // Read as at `a`: the next notice in step, the one after it not.
        syncer.seen(space, a);
        assert!(!syncer.missed(space, &wrote(b, Some(a))));
        assert!(syncer.missed(space, &wrote(c, Some(a))));
        assert_eq!(revision(&wrote(c, Some(a))), Some(c));
        // A space heard of first after another's: whatever came before
        // it was missed.
        assert!(syncer.missed("at:space/did:plc:h/x.y.z/self", &wrote(b, Some(a))));
        let lapsed = json!({"$type": "com.atproto.space.notifySpaceUpdate#registrationExpired", "spaceRev": c});
        let lapsed = SpaceUpdate::from_json(&lapsed).unwrap();
        assert!(syncer.missed(space, &lapsed));
        assert_eq!(revision(&lapsed), Some(c));
        assert_eq!(revision(&SpaceUpdate::SpaceDeleted), None);
        assert!(!syncer.missed(space, &SpaceUpdate::SpaceDeleted));
        // Forgotten, a space is heard of anew: what came before was
        // missed.
        syncer.seen(space, c);
        syncer.forget(space);
        let d = "3l2fhtq5xwk2d";
        assert!(syncer.missed(space, &wrote(d, Some(c))));
    }

    #[test]
    fn credentials_are_forgotten_by_space_or_authority() {
        let held = Credentials::default();
        assert_eq!(held.expires("at:space/did:plc:g/x.y.z/self"), None);
        held.forget_space("at:space/did:plc:g/x.y.z/self");
        held.forget_authority("did:plc:g");
    }

    #[test]
    fn a_lock_is_kept_while_held() {
        let locks: Locks<tokio::sync::Mutex<()>> = Locks::default();
        let a = locks.of("a");
        assert!(Arc::ptr_eq(&a, &locks.of("a")));
        assert!(!Arc::ptr_eq(&a, &locks.of("b")));
        drop(a);
        assert_eq!(locks.0.lock().unwrap().len(), 2);
        locks.of("c");
        assert_eq!(
            locks.0.lock().unwrap().len(),
            1,
            "let go once none holds it"
        );
    }
}
