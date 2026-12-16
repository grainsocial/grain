//! The spaces of an account's own that grain-serve reads as a member, as
//! it last read them ([`crate::private::sync`]): a private account's, and
//! an account's close friends' ([`Kind`]). Each kind is kept in tables of
//! its own, `private_*` (V31, [`super::schema`]) and `friends_*` (V47),
//! by the same statements, their tables named for the kind ([`Sql`]): each
//! account's space, the accounts its member list names, the records that
//! count there, apart from the public tables as a group's pool is, the
//! `!takedown` labels standing in it, and where each writer's repo there
//! was last read. A space is kept repo by repo as each is read, hidden
//! while its authority's PDS refuses Grain, and forgotten whole. Each
//! change is logged, in the same transaction, to those the space showed
//! to or shows to ([`super::log`]); each favorite or comment new to the
//! index to whom it notifies, and pushed ([`crate::push::send`]).
//!
//! Beside them, `follow_denied`: the follow requests each private account
//! denied (`social.grain.graph.denyFollowRequest`), and `private_takedown`
//! and `friends_takedown`: what Grain's admins took down in a space, a
//! record, an account's records there or the space whole
//! (`com.atproto.admin.updateSubjectStatus`). Nothing on the network says
//! either again.
//!
//! What shows of a space is [`Kind::sees`]'s, for an account, and
//! [`Kind::shown`]'s, for each record, which every read of its records
//! holds to: a `!takedown` label standing there, or an admin's takedown,
//! hides it at once. The gallery reads, a private account's alone, hold
//! to them as [`sees`] and [`shown`].
//!
//! An account is private ([`private`]) only where all three hold: HUD's
//! `privateAccounts` flag is on for it ([`crate::flags::PRIVATE_ACCOUNTS`]),
//! its profile says `visibility: followers`, and grain-serve reads its
//! space, its member list published. With the flag off for it, its space
//! is kept and read as before, and shows to no one.
//!
//! An account's close friends stand ([`close_friends`]) where HUD's
//! `closeFriends` flag is on for it ([`crate::flags::CLOSE_FRIENDS`]) and
//! grain-serve reads its space, its member list published; its friends
//! ([`friend`]) are the members that list names writing and not reading,
//! and its space shows to it and to each of them neither blocking the
//! other, whom its private account's space, where it is private, shows to
//! as well ([`Kind::sees`]).

use super::Index;
use super::chat::{Member, RepoAt};
use super::log::{private_notified, put as put_log, space_changed, space_shown};
use crate::private::{KEY, Kind, REACTIONS};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

/// A statement over the tables of a kind of space, `{t}` where their
/// names' start goes ([`Kind::name`]): made once for each kind.
pub struct Sql {
    template: &'static str,
    made: [OnceLock<String>; 2],
}

impl Sql {
    pub const fn new(template: &'static str) -> Sql {
        Sql {
            template,
            made: [OnceLock::new(), OnceLock::new()],
        }
    }

    /// It, over the tables of `kind`.
    pub fn of(&self, kind: Kind) -> &str {
        self.made[kind as usize].get_or_init(|| self.template.replace("{t}", kind.name()))
    }
}

/// A private account's space, or an account's close friends', as the
/// index keeps it.
#[derive(Debug, PartialEq)]
pub struct Space {
    /// The account, its authority.
    pub account: String,
    /// When Grain first held it.
    pub held_at: String,
    /// The account's PDS it was last read at.
    pub host: Option<String>,
    /// Whether its member list was published when last read.
    pub published: bool,
    /// Since when the account's PDS has refused Grain, if it does.
    pub refused_at: Option<String>,
    /// The accounts its member list names, the account among them, by DID.
    pub members: Vec<Member>,
}

/// Where grain-serve's read of an account's space came to, to read only
/// what changed since ([`crate::private::sync`]).
#[derive(Debug, PartialEq)]
pub struct Synced {
    /// The account's PDS it was last read at.
    pub host: Option<String>,
    /// Whether its account's identity changed since, for it to be read anew.
    pub anew: bool,
    /// Whether its member list was published when last read.
    pub published: bool,
    /// Whether its PDS refuses Grain.
    pub refused: bool,
    /// The space's revision its writers were read to, each read whole.
    pub space_rev: Option<String>,
    /// Where its member list was read to, in the account's repo there.
    pub members: Option<RepoAt>,
    /// Whether its member list names Grain's moderation account writing.
    pub moderated: bool,
    /// Whether a `!takedown` label read there lapses.
    pub lapsing: bool,
}

impl Synced {
    /// The space's revision to read on from, where the read before came to
    /// one at `host`, its member list published and read to a revision,
    /// not refused and not to be read anew; else none, to read it whole.
    pub fn since(&self, host: &str) -> Option<&str> {
        let in_step = self.host.as_deref() == Some(host)
            && !self.anew
            && self.published
            && !self.refused
            && self.members.is_some();
        self.space_rev.as_deref().filter(|_| in_step)
    }
}

/// A record that counts in an account's space.
pub struct Record {
    pub collection: String,
    pub rkey: String,
    pub cid: String,
    /// Its value, as JSON.
    pub value: String,
    /// The record in the same space a favorite or comment is of.
    pub subject: Option<String>,
    pub created_at: String,
}

/// What a read of a writer's repo found of its records that count.
pub enum Records {
    /// All of them, in place of all kept.
    Whole(Vec<Record>),
    /// Those changed since the read before, by collection and key: each as
    /// it is now, or none for one deleted, or that no longer counts.
    Changed(Vec<(String, String, Option<Record>)>),
}

/// SQL that holds where the account `did` (a column or parameter) is
/// private: the flag on for it, its profile saying `followers`, and its
/// space read, its member list published, its PDS not refusing Grain.
pub fn private(did: &str) -> String {
    format!(
        "({} AND EXISTS (SELECT 1 FROM profile pv WHERE pv.did = {did} AND pv.visibility = 'followers')
          AND EXISTS (SELECT 1 FROM private_space ps
            WHERE ps.did = {did} AND ps.published = 1 AND ps.refused_at IS NULL))",
        crate::flags::gate(crate::flags::PRIVATE_ACCOUNTS, did)
    )
}

/// SQL that holds where the account `did` (a column or parameter) keeps
/// close friends that Grain shows its space to: the flag on for it, and
/// its space read, its member list published, its PDS not refusing Grain.
pub fn close_friends(did: &str) -> String {
    format!(
        "({} AND EXISTS (SELECT 1 FROM friends_space cs
            WHERE cs.did = {did} AND cs.published = 1 AND cs.refused_at IS NULL))",
        crate::flags::gate(crate::flags::CLOSE_FRIENDS, did)
    )
}

/// SQL that holds where `did` (a column or parameter) is on the account
/// `account`'s close friends list, as docs/close-friends.md has it: a
/// member of its space writing and not reading, and not the account.
/// Grain's appview and its moderation account are never kept among its
/// members ([`crate::private::sync`]).
pub fn friend(account: &str, did: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM friends_member cm WHERE cm.account = {account} AND cm.did = {did}
           AND cm.did <> cm.account AND cm.write = 1 AND cm.read = 0)"
    )
}

/// SQL that holds where `viewer` (a column or parameter, NULL for no one)
/// sees the account `account`'s space, as docs/private.md's "What Grain
/// shows of it" has it: the account private ([`private`]) and shown, not
/// taken down nor gone or deactivated at its host; and the viewer the
/// account itself, or a member its member list names reading whose follow
/// of it stands, neither blocking the other, that the account did not deny
/// since that follow was made (by the earlier of when its record says and
/// when the index first held it, as `getFollowRequests` judges it).
pub fn sees(account: &str, viewer: &str) -> String {
    format!(
        "({private} AND {shown} AND ({viewer} IS {account} OR (
           EXISTS (SELECT 1 FROM private_member sm
             WHERE sm.account = {account} AND sm.did = {viewer} AND sm.read = 1)
           AND {unblocked}
           AND EXISTS (SELECT 1 FROM follow sf WHERE sf.did = {viewer} AND sf.subject = {account}
             AND NOT EXISTS (SELECT 1 FROM follow_denied sd
               WHERE sd.did = {account} AND sd.follower = {viewer}
               AND sd.created_at >= min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', sf.created_at),
                 sf.indexed_at), sf.indexed_at))))))",
        private = private(account),
        shown = super::schema::shown(account),
        unblocked = crate::read::moderation::unblocked(account, viewer),
    )
}

/// SQL that holds where `viewer` (a column or parameter, NULL for no one)
/// sees the account `account`'s close friends' space, as
/// docs/close-friends.md's "Who sees what" has it: its close friends
/// standing ([`close_friends`]) and the account shown; and the viewer the
/// account itself, or a friend on its list ([`friend`]), neither blocking
/// the other, whom its private account's space shows to as well where the
/// account is private ([`sees`]).
fn friends_see(account: &str, viewer: &str) -> String {
    format!(
        "({held} AND {shown} AND ({viewer} IS {account} OR ({friend} AND {unblocked}
           AND (NOT {private} OR {follower}))))",
        held = close_friends(account),
        shown = super::schema::shown(account),
        friend = friend(account, viewer),
        unblocked = crate::read::moderation::unblocked(account, viewer),
        private = private(account),
        follower = sees(account, viewer),
    )
}

/// SQL that holds where the follow `f` (a row of `follow`) counts, as
/// docs/private.md's "Following" has it: a follow of an account not
/// private ([`private`]), or by an account its space's member list names
/// reading. A follow of a private account by no member is a request, or
/// one denied or removed, and counts nowhere: not among the account's
/// followers, nor among whom its author follows.
pub fn counts(f: &str) -> String {
    format!(
        "(NOT {private} OR EXISTS (SELECT 1 FROM private_member cm
           WHERE cm.account = {f}.subject AND cm.did = {f}.did AND cm.read = 1))",
        private = private(&format!("{f}.subject")),
    )
}

impl Kind {
    /// SQL of the `at:space/` URI of `r`, a row of this kind's records.
    pub fn record_uri(self, r: &str) -> String {
        format!(
            "('at:space/' || {r}.account || '/{nsid}/{KEY}/' || {r}.did || '/' || {r}.collection || '/' || {r}.rkey)",
            nsid = self.nsid()
        )
    }

    /// SQL that holds where `r`, a row of this kind's records, shows: no
    /// `!takedown` label standing in its space, nor an admin's takedown,
    /// hides it, the space, or its author, no open report holds it
    /// ([`super::schema::unheld`]), and its author is an account Grain
    /// shows, neither taken down here nor gone or deactivated at its
    /// host.
    pub fn shown(self, r: &str) -> String {
        format!(
            "NOT EXISTS (SELECT 1 FROM {t}_label spl WHERE spl.account = {r}.account
               AND spl.subject IN ({uri}, {r}.did, 'at:space/' || {r}.account || '/{nsid}/{KEY}'))
             AND NOT EXISTS (SELECT 1 FROM {t}_takedown spt WHERE spt.account = {r}.account
               AND spt.subject IN ({uri}, {r}.did, 'at:space/' || {r}.account || '/{nsid}/{KEY}'))
             AND {held} AND {author}",
            t = self.name(),
            nsid = self.nsid(),
            uri = self.record_uri(r),
            held = super::schema::unheld(&self.record_uri(r)),
            author = super::schema::shown(&format!("{r}.did")),
        )
    }

    /// SQL that holds where the account `did`'s space of this kind is one
    /// Grain shows to those it shows to: the account private
    /// ([`private`]), or its close friends standing ([`close_friends`]).
    pub fn stands(self, did: &str) -> String {
        match self {
            Kind::Private => private(did),
            Kind::CloseFriends => close_friends(did),
        }
    }

    /// SQL that holds where `viewer` (a column or parameter, NULL for no
    /// one) sees the account `account`'s space of this kind: a private
    /// account's as [`sees`] has it, its close friends' as
    /// docs/close-friends.md's "Who sees what" does.
    pub fn sees(self, account: &str, viewer: &str) -> String {
        match self {
            Kind::Private => sees(account, viewer),
            Kind::CloseFriends => friends_see(account, viewer),
        }
    }
}

/// SQL of the `at:space/` URI of `r`, a row of `private_record`.
pub fn record_uri(r: &str) -> String {
    Kind::Private.record_uri(r)
}

/// SQL that holds where `r`, a row of `private_record`, shows
/// ([`Kind::shown`]).
pub fn shown(r: &str) -> String {
    Kind::Private.shown(r)
}

/// What goes of an account when the index forgets it ([`Index::purge`]):
/// its records in every space of either kind, and its own spaces with all
/// kept of them, Grain's labels of its stories there among it, and the
/// follow requests it denied. What an admin took down there stays.
pub const PURGED: &[&str] = &[
    "DELETE FROM private_record WHERE did = ?1",
    "DELETE FROM private_member WHERE account = ?1",
    "DELETE FROM private_record WHERE account = ?1",
    "DELETE FROM private_label WHERE account = ?1",
    "DELETE FROM private_content_label WHERE account = ?1",
    "DELETE FROM private_repo WHERE account = ?1",
    "DELETE FROM private_space WHERE did = ?1",
    "DELETE FROM follow_denied WHERE did = ?1",
    "DELETE FROM friends_record WHERE did = ?1",
    "DELETE FROM friends_member WHERE account = ?1",
    "DELETE FROM friends_record WHERE account = ?1",
    "DELETE FROM friends_label WHERE account = ?1",
    "DELETE FROM friends_repo WHERE account = ?1",
    "DELETE FROM friends_space WHERE did = ?1",
];

/// The collection of stories, whose clips go to Bunny Stream
/// ([`super::video`]).
const STORY: &str = "social.grain.story";

/// The records of `?2`'s in the space of `?1`, each its collection, key
/// and value.
static MINE_SQL: Sql =
    Sql::new("SELECT collection, rkey, value FROM {t}_record WHERE account = ?1 AND did = ?2");
/// Whether `?1`'s own space holds a record of its own.
static OWN_SQL: Sql = Sql::new("SELECT 1 FROM {t}_record WHERE account = ?1 AND did = ?1 LIMIT 1");
/// The first space after the account's own that holds a record of `?1`'s.
static ELSEWHERE_SQL: Sql = Sql::new(
    "SELECT account FROM {t}_record INDEXED BY {t}_record_did
  WHERE did = ?1 AND account <> ?1 ORDER BY account LIMIT 1",
);
/// `?2`'s record `?3` `?4` in `?1`'s space, as kept.
static RECORD_SQL: Sql = Sql::new(
    "SELECT cid, value, subject, created_at FROM {t}_record
  WHERE account = ?1 AND did = ?2 AND collection = ?3 AND rkey = ?4",
);
static TAKE_DOWN_SQL: Sql = Sql::new(
    "INSERT OR IGNORE INTO {t}_takedown
  (account, subject, taken_by, taken_at) VALUES (?1, ?2, ?3, ?4)",
);
static PUT_BACK_SQL: Sql = Sql::new("DELETE FROM {t}_takedown WHERE account = ?1 AND subject = ?2");
static TAKEN_DOWN_SQL: Sql =
    Sql::new("SELECT 1 FROM {t}_takedown WHERE account = ?1 AND subject = ?2");

/// Whether `?2` follows `?1` and is no member of its space: a request,
/// where `?1` is private.
fn requested_sql() -> String {
    format!(
        "SELECT {} AND EXISTS (SELECT 1 FROM follow f WHERE f.did = ?2 AND f.subject = ?1)
           AND NOT EXISTS (SELECT 1 FROM private_member m WHERE m.account = ?1 AND m.did = ?2)",
        private("?1")
    )
}

/// `did`'s records in `account`'s space of `kind`, shown or not: each its
/// collection, key and value as JSON, for a deletion plan.
pub fn mine(
    db: &rusqlite::Connection,
    kind: Kind,
    account: &str,
    did: &str,
) -> rusqlite::Result<Vec<(String, String, serde_json::Value)>> {
    let mut stmt = db.prepare_cached(MINE_SQL.of(kind))?;
    let rows = stmt.query_map([account, did], |r| {
        let value: String = r.get(2)?;
        let value = serde_json::from_str(&value).unwrap_or_default();
        Ok((r.get(0)?, r.get(1)?, value))
    })?;
    rows.collect()
}

/// The space that holds the records of `did`'s to delete next, by its
/// kind and its account: a private account's before a close friends', and
/// of each kind its own, while it holds any, then each other by its DID;
/// none once no space holds any.
pub fn holding(db: &rusqlite::Connection, did: &str) -> rusqlite::Result<Option<(Kind, String)>> {
    for kind in Kind::ALL {
        if db.prepare_cached(OWN_SQL.of(kind))?.exists([did])? {
            return Ok(Some((kind, did.to_string())));
        }
        let found = db.query_row(ELSEWHERE_SQL.of(kind), [did], |r| r.get(0));
        if let Some(account) = found.optional()? {
            return Ok(Some((kind, account)));
        }
    }
    Ok(None)
}

static SPACE_SQL: Sql =
    Sql::new("SELECT held_at, host, published, refused_at FROM {t}_space WHERE did = ?1");
static HOLD_SQL: Sql = Sql::new("INSERT OR IGNORE INTO {t}_space (did, held_at) VALUES (?1, ?2)");
/// Whether `?1`'s space was last read at a host other than `?2`.
static MOVED_SQL: Sql =
    Sql::new("SELECT host IS NOT NULL AND host <> ?2 FROM {t}_space WHERE did = ?1");
static READ_AT_SQL: Sql = Sql::new(
    "UPDATE {t}_space SET host = ?2, anew = 0, published = ?3, refused_at = NULL
  WHERE did = ?1",
);
static REFUSE_SQL: Sql =
    Sql::new("UPDATE {t}_space SET refused_at = coalesce(refused_at, ?2) WHERE did = ?1");
static REFUSED_SQL: Sql = Sql::new("SELECT refused_at FROM {t}_space WHERE did = ?1");
static FORGET_SQL: Sql = Sql::new("DELETE FROM {t}_space WHERE did = ?1");
static READ_TO_SQL: Sql = Sql::new("UPDATE {t}_space SET space_rev = ?2 WHERE did = ?1");
static LAPSING_SQL: Sql = Sql::new("UPDATE {t}_space SET lapsing = ?2 WHERE did = ?1");
static MOVE_SQL: Sql = Sql::new("UPDATE {t}_space SET anew = 1 WHERE did = ?1");
static SPACES_SQL: Sql = Sql::new(
    "SELECT did FROM {t}_space -- scans: {t}_space, as the hourly read of every space of the kind lists them",
);
static MEMBERS_SQL: Sql =
    Sql::new("SELECT did, read, write FROM {t}_member WHERE account = ?1 ORDER BY did");
static MEMBER_SQL: Sql =
    Sql::new("INSERT INTO {t}_member (account, did, read, write) VALUES (?1, ?2, ?3, ?4)");
static DROP_MEMBERS_SQL: Sql = Sql::new("DELETE FROM {t}_member WHERE account = ?1");
static DROP_MEMBER_SQL: Sql = Sql::new("DELETE FROM {t}_member WHERE account = ?1 AND did = ?2");
static REPO_SQL: Sql = Sql::new("SELECT rev, hash FROM {t}_repo WHERE account = ?1 AND repo = ?2");
static REPO_AT_SQL: Sql = Sql::new(
    "INSERT INTO {t}_repo (account, repo, rev, hash) VALUES (?1, ?2, ?3, ?4)
  ON CONFLICT (account, repo) DO UPDATE SET rev = excluded.rev, hash = excluded.hash",
);
static UNREAD_REPO_SQL: Sql = Sql::new("DELETE FROM {t}_repo WHERE account = ?1 AND repo = ?2");
static UNREAD_ALL_SQL: Sql = Sql::new("DELETE FROM {t}_repo WHERE account = ?1");
static RECORDS_SQL: Sql = Sql::new(
    "SELECT did, collection, rkey, cid, value, subject, created_at
  FROM {t}_record WHERE account = ?1 ORDER BY did, collection, rkey",
);
static PUT_SQL: Sql = Sql::new(
    "INSERT OR REPLACE INTO {t}_record
  (account, did, collection, rkey, cid, value, subject, created_at)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
);
static DROP_SQL: Sql = Sql::new(
    "DELETE FROM {t}_record WHERE account = ?1 AND did = ?2 AND collection = ?3 AND rkey = ?4",
);
/// Every record of `?2`'s in `?1`'s space, and every record there.
static DROP_OF_SQL: Sql = Sql::new("DELETE FROM {t}_record WHERE account = ?1 AND did = ?2");
static DROP_RECORDS_SQL: Sql = Sql::new("DELETE FROM {t}_record WHERE account = ?1");
/// The records and read revisions of those no longer writing there.
static UNWRITTEN_SQL: Sql = Sql::new(
    "DELETE FROM {t}_record WHERE account = ?1
  AND did NOT IN (SELECT did FROM {t}_member WHERE account = ?1 AND write = 1)",
);
static UNREAD_SQL: Sql = Sql::new(
    "DELETE FROM {t}_repo WHERE account = ?1
  AND repo NOT IN (SELECT did FROM {t}_member WHERE account = ?1 AND write = 1)",
);
static ANEW_SQL: Sql =
    Sql::new("SELECT did FROM {t}_space INDEXED BY {t}_space_anew WHERE anew = 1");
const DENY_SQL: &str = "INSERT INTO follow_denied (did, follower, created_at) VALUES (?1, ?2, ?3)
  ON CONFLICT (did, follower) DO UPDATE SET created_at = excluded.created_at";
/// What of `?2`'s records in `?1`'s space is kept, by collection and key.
static HELD_SQL: Sql = Sql::new(
    "SELECT collection, rkey, cid FROM {t}_record
  WHERE account = ?1 AND did = ?2",
);
/// Of `?2`'s record `?3` `?4` in `?1`'s space, what is kept.
static CID_SQL: Sql = Sql::new(
    "SELECT cid FROM {t}_record
  WHERE account = ?1 AND did = ?2 AND collection = ?3 AND rkey = ?4",
);
static LABELS_SQL: Sql =
    Sql::new("SELECT subject FROM {t}_label WHERE account = ?1 ORDER BY subject");
static DROP_LABELS_SQL: Sql = Sql::new("DELETE FROM {t}_label WHERE account = ?1");
static LABEL_SQL: Sql = Sql::new("INSERT INTO {t}_label (account, subject) VALUES (?1, ?2)");
/// Whether `?1`'s private account's space is held read, its member list
/// published, its PDS not refusing Grain.
const READ_SQL: &str =
    "SELECT 1 FROM private_space WHERE did = ?1 AND published = 1 AND refused_at IS NULL";
/// Where `?1`'s space was read to ([`Synced`]).
static SYNCED_SQL: Sql = Sql::new(
    "SELECT host, anew, published, refused_at IS NOT NULL, space_rev,
  members_rev, members_hash, moderated, lapsing FROM {t}_space WHERE did = ?1",
);
/// The member `?2` of `?1`'s space, as kept.
static MEMBER_OF_SQL: Sql =
    Sql::new("SELECT read, write FROM {t}_member WHERE account = ?1 AND did = ?2");
static PUT_MEMBER_SQL: Sql = Sql::new(
    "INSERT INTO {t}_member (account, did, read, write)
  VALUES (?1, ?2, ?3, ?4)
  ON CONFLICT (account, did) DO UPDATE SET read = excluded.read, write = excluded.write",
);
/// Where `?1`'s member list was read to: `?2` and `?3`, and whether it names
/// Grain's moderation account writing, `?4`.
static MEMBERS_AT_SQL: Sql = Sql::new(
    "UPDATE {t}_space SET members_rev = ?2, members_hash = ?3, moderated = ?4 WHERE did = ?1",
);
/// Whether any space of the kind holds a record of `?1`'s.
static HOLDS_SQL: Sql =
    Sql::new("SELECT 1 FROM {t}_record INDEXED BY {t}_record_did WHERE did = ?1 LIMIT 1");
/// Grain's labels of the stories of `?1`'s space, whose URIs are from `?2`
/// up to, not including, `?3`.
const DROP_CONTENT_LABELS_SQL: &str =
    "DELETE FROM private_content_label WHERE account = ?1 AND uri >= ?2 AND uri < ?3";
/// Whether `?1`'s space of each kind shows to `?2` now ([`Kind::sees`]).
static SEES_SQL: [LazyLock<String>; 2] = [
    LazyLock::new(|| format!("SELECT {}", Kind::Private.sees("?1", "?2"))),
    LazyLock::new(|| format!("SELECT {}", Kind::CloseFriends.sees("?1", "?2"))),
];

/// The `at:space/` URI of `did`'s record `collection` `rkey` in
/// `account`'s space of `kind`.
pub fn uri_of(kind: Kind, account: &str, did: &str, collection: &str, rkey: &str) -> String {
    let nsid = kind.nsid();
    format!("at:space/{account}/{nsid}/{KEY}/{did}/{collection}/{rkey}")
}

/// The accounts `account`'s member list names, as kept.
fn members_of(
    tx: &rusqlite::Connection,
    kind: Kind,
    account: &str,
) -> rusqlite::Result<Vec<Member>> {
    let mut stmt = tx.prepare_cached(MEMBERS_SQL.of(kind))?;
    let members = stmt.query_map([account], |r| {
        Ok(Member {
            did: r.get(0)?,
            read: r.get(1)?,
            write: r.get(2)?,
        })
    })?;
    members.collect()
}

/// The member `did` of `account`'s space, as kept.
fn member_of(
    tx: &rusqlite::Connection,
    kind: Kind,
    account: &str,
    did: &str,
) -> rusqlite::Result<Option<Member>> {
    let mut stmt = tx.prepare_cached(MEMBER_OF_SQL.of(kind))?;
    let found = stmt.query_row([account, did], |r| {
        Ok(Member {
            did: did.to_string(),
            read: r.get(0)?,
            write: r.get(1)?,
        })
    });
    found.optional()
}

/// Whether `account`'s space shows to `viewer` now ([`Kind::sees`]).
fn sees_now(
    tx: &rusqlite::Connection,
    kind: Kind,
    account: &str,
    viewer: Option<&str>,
) -> rusqlite::Result<bool> {
    let mut stmt = tx.prepare_cached(&SEES_SQL[kind as usize])?;
    stmt.query_row(params![account, viewer], |r| r.get(0))
}

/// What the `!takedown` labels standing in `account`'s space hide.
fn labels_of(
    db: &rusqlite::Connection,
    kind: Kind,
    account: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached(LABELS_SQL.of(kind))?;
    let subjects = stmt.query_map([account], |r| r.get(0))?;
    subjects.collect()
}

/// Puts `record` of `did`'s in `account`'s space.
fn put(
    tx: &Transaction,
    kind: Kind,
    account: &str,
    did: &str,
    r: &Record,
) -> rusqlite::Result<usize> {
    tx.execute(
        PUT_SQL.of(kind),
        params![
            account,
            did,
            r.collection,
            r.rkey,
            r.cid,
            r.value,
            r.subject,
            r.created_at
        ],
    )
}

impl Index {
    /// Keeps `account`'s space of `kind` as read now at `host`, its PDS:
    /// no longer refused; one new to the index held from now; read anew,
    /// every repo from its start, where its host moved. Where its member
    /// list is `published`, its accounts are `members` (the account among
    /// them), the records of any account no longer writing there no
    /// longer count, and any a private account's named reading before and
    /// names reading no longer is denied (`follow_denied`), as Remove
    /// follower is, so that its follow does not come back as a request;
    /// where not, those last read stay, and it shows to no one.
    /// Its member list was read to `at`, in the account's repo there (none
    /// to read it whole next time), and names Grain's moderation account
    /// writing where `moderated`.
    /// Whether the index did not hold it. Logged to those it showed to or
    /// shows to now ([`space_changed`]), where it is new or its members
    /// changed, else where whom it shows to did. Each account is tracked,
    /// for its host's word on it ([`Index::track`]), as a follower gone
    /// from their host has their favorites and comments hidden.
    #[allow(clippy::too_many_arguments)]
    pub fn keep_private(
        &self,
        kind: Kind,
        account: &str,
        host: &str,
        published: bool,
        members: &[Member],
        at: Option<&RepoAt>,
        moderated: bool,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = space_shown(&tx, kind, account)?;
        let had = members_of(&tx, kind, account)?;
        let new = tx.execute(HOLD_SQL.of(kind), [account, &grain::keys::now_iso()])? == 1;
        if tx.query_row(MOVED_SQL.of(kind), [account, host], |r| r.get::<_, bool>(0))? {
            tx.execute(UNREAD_ALL_SQL.of(kind), [account])?;
        }
        tx.execute(READ_AT_SQL.of(kind), params![account, host, published])?;
        if published {
            tx.execute(DROP_MEMBERS_SQL.of(kind), [account])?;
            for m in members {
                tx.execute(
                    MEMBER_SQL.of(kind),
                    params![account, m.did, m.read, m.write],
                )?;
            }
            tx.execute(UNWRITTEN_SQL.of(kind), [account])?;
            tx.execute(UNREAD_SQL.of(kind), [account])?;
            // A follower the list no longer names reading was removed, its
            // follow denied, so that it does not come back as a request.
            let now = grain::keys::now_iso();
            let reading = |did: &str| members.iter().any(|m| m.did == did && m.read);
            let followers = had.iter().filter(|_| kind == Kind::Private);
            for m in followers.filter(|m| m.read && m.did != account) {
                if !reading(&m.did) {
                    tx.execute(DENY_SQL, [account, &m.did, &now])?;
                }
            }
        }
        let (rev, hash) = (at.map(|a| &a.rev), at.and_then(|a| a.hash.as_ref()));
        tx.execute(
            MEMBERS_AT_SQL.of(kind),
            params![account, rev, hash, moderated],
        )?;
        let changed = new || members_of(&tx, kind, account)? != had;
        space_changed(&tx, kind, account, before, changed)?;
        tx.commit()?;
        drop(db);
        for m in members {
            self.track(&m.did)?;
        }
        Ok(new)
    }

    /// Keeps what changed of `account`'s member list since it was read,
    /// read to `at`: each of `changes` by DID, as it is now, or none for
    /// one taken off it; and whether it names Grain's moderation account
    /// writing (`moderated`). As [`Index::keep_private`] keeps the list
    /// whole, but for those changed alone: the records of one no longer
    /// writing there no longer count, one no longer reading a private
    /// account's is denied, and the change is logged to each of them the
    /// space showed to or shows to now, and to the account; to every
    /// account it shows to where records stopped counting. Each one named
    /// now is tracked.
    pub fn change_private(
        &self,
        kind: Kind,
        account: &str,
        changes: &[(String, Option<Member>)],
        at: &RepoAt,
        moderated: bool,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        // Each changed that it showed to before, or shows to after.
        let mut to: Vec<String> = Vec::new();
        let (mut any, mut dropped) = (false, false);
        for (did, member) in changes.iter().filter(|(did, _)| did != account) {
            let had = member_of(&tx, kind, account, did)?;
            if had.as_ref() == member.as_ref() {
                continue;
            }
            any = true;
            let shown = sees_now(&tx, kind, account, Some(did.as_str()))?;
            match member {
                Some(m) => tx.execute(
                    PUT_MEMBER_SQL.of(kind),
                    params![account, did, m.read, m.write],
                )?,
                None => tx.execute(DROP_MEMBER_SQL.of(kind), [account, did])?,
            };
            let (read, write) = member
                .as_ref()
                .map_or((false, false), |m| (m.read, m.write));
            if had.as_ref().is_some_and(|h| h.write) && !write {
                dropped |= tx.execute(DROP_OF_SQL.of(kind), [account, did])? > 0;
                tx.execute(UNREAD_REPO_SQL.of(kind), [account, did])?;
            }
            // Taken off reading: removed, as by Remove follower, so that
            // its follow does not come back as a request.
            if kind == Kind::Private && had.as_ref().is_some_and(|h| h.read) && !read {
                tx.execute(DENY_SQL, [account, did, &now])?;
            }
            if shown || sees_now(&tx, kind, account, Some(did.as_str()))? {
                to.push(did.clone());
            }
        }
        let (rev, hash) = (&at.rev, at.hash.as_ref());
        tx.execute(
            MEMBERS_AT_SQL.of(kind),
            params![account, rev, hash, moderated],
        )?;
        if dropped {
            // What counts there changed: told to every account it shows to.
            space_changed(&tx, kind, account, to, true)?;
        } else if any {
            if sees_now(&tx, kind, account, Some(account))? {
                to.push(account.to_string());
            }
            let space = super::log::Kind::Space;
            for did in &to {
                put_log(&tx, did, space, Some(account), None, None, false)?;
            }
        }
        tx.commit()?;
        drop(db);
        for (did, _) in changes.iter().filter(|(_, m)| m.is_some()) {
            self.track(did)?;
        }
        Ok(())
    }

    /// `account`'s space of `kind`, if the index holds it.
    pub fn private_space(&self, kind: Kind, account: &str) -> rusqlite::Result<Option<Space>> {
        let db = self.db.lock().unwrap();
        let found = db.query_row(SPACE_SQL.of(kind), [account], |r| {
            Ok(Space {
                account: account.to_string(),
                held_at: r.get(0)?,
                host: r.get(1)?,
                published: r.get(2)?,
                refused_at: r.get(3)?,
                members: Vec::new(),
            })
        });
        let Some(mut space) = found.optional()? else {
            return Ok(None);
        };
        space.members = members_of(&db, kind, account)?;
        Ok(Some(space))
    }

    /// Whether the index holds `account`'s private account's space read,
    /// its member list published and its PDS not refusing Grain, whatever
    /// its profile and the flag say ([`READ_SQL`]).
    pub fn private_read(&self, account: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        db.prepare_cached(READ_SQL)?.exists([account])
    }

    /// Whether `did`'s close friends stand ([`close_friends`]) with a
    /// friend on the list: the flag on for it, its space held read, its
    /// member list published, its PDS not refusing Grain, and a member
    /// writing and not reading. A list emptied offers the composer no
    /// Close friends, as before its first friend: a story shared there
    /// would show to the account alone.
    pub fn keeps_close_friends(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT {} AND EXISTS (SELECT 1 FROM friends_member cm WHERE cm.account = ?1
               AND cm.did <> cm.account AND cm.write = 1 AND cm.read = 0)",
            close_friends("?1")
        );
        db.query_row(&sql, [did], |r| r.get(0))
    }

    /// Where grain-serve's read of `account`'s space of `kind` came to, if
    /// the index holds it ([`Synced`]).
    pub fn private_synced(&self, kind: Kind, account: &str) -> rusqlite::Result<Option<Synced>> {
        let db = self.db.lock().unwrap();
        let found = db.query_row(SYNCED_SQL.of(kind), [account], |r| {
            let rev: Option<String> = r.get(5)?;
            Ok(Synced {
                host: r.get(0)?,
                anew: r.get(1)?,
                published: r.get(2)?,
                refused: r.get(3)?,
                space_rev: r.get(4)?,
                members: match rev {
                    Some(rev) => Some(RepoAt {
                        rev,
                        hash: r.get(6)?,
                    }),
                    None => None,
                },
                moderated: r.get(7)?,
                lapsing: r.get(8)?,
            })
        });
        found.optional()
    }

    /// The member `did` of `account`'s space of `kind`, as kept.
    pub fn private_member(
        &self,
        kind: Kind,
        account: &str,
        did: &str,
    ) -> rusqlite::Result<Option<Member>> {
        member_of(&self.db.lock().unwrap(), kind, account, did)
    }

    /// Says that `account`'s space of `kind` was read whole to
    /// `space_rev`, every writer's repo it listed then read: a read after
    /// reads only what changed since ([`Synced::since`]).
    pub fn private_read_to(
        &self,
        kind: Kind,
        account: &str,
        space_rev: &str,
    ) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(READ_TO_SQL.of(kind), [account, space_rev])?;
        Ok(())
    }

    /// Every space of `kind` the index holds, by its account.
    pub fn private_spaces(&self, kind: Kind) -> rusqlite::Result<Vec<String>> {
        self.private_dids(SPACES_SQL.of(kind))
    }

    /// The spaces of `kind` to read anew, their account having moved
    /// since they were read ([`Index::private_authority_moved`]).
    pub fn private_spaces_anew(&self, kind: Kind) -> rusqlite::Result<Vec<String>> {
        self.private_dids(ANEW_SQL.of(kind))
    }

    fn private_dids(&self, sql: &str) -> rusqlite::Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([], |r| r.get(0))?;
        dids.collect()
    }

    /// Says that `did`'s identity changed, as a Jetstream `#identity` event
    /// does: its spaces of either kind, if the index holds any, are read
    /// anew, as its PDS may be another ([`crate::private::sync`]). How
    /// many.
    pub fn private_authority_moved(&self, did: &str) -> rusqlite::Result<usize> {
        let db = self.db.lock().unwrap();
        let mut moved = 0;
        for kind in Kind::ALL {
            moved += db.execute(MOVE_SQL.of(kind), [did])?;
        }
        Ok(moved)
    }

    /// Says that `account`'s PDS refused Grain its space of `kind`: it
    /// shows no more, from the first refusal on, logged so to those it
    /// showed to. Since when it has been refused; none if the index does
    /// not hold it.
    pub fn refuse_private(&self, kind: Kind, account: &str) -> rusqlite::Result<Option<String>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = space_shown(&tx, kind, account)?;
        tx.execute(REFUSE_SQL.of(kind), [account, &grain::keys::now_iso()])?;
        space_changed(&tx, kind, account, before, false)?;
        let since = tx.query_row(REFUSED_SQL.of(kind), [account], |r| r.get(0));
        let since = since.optional()?;
        tx.commit()?;
        Ok(since.flatten())
    }

    /// Forgets `account`'s space of `kind` and everything kept of it,
    /// Grain's labels of its stories among it, logged to those it showed
    /// to, the clips of its stories deleted at Bunny Stream
    /// ([`super::video`]): whether the index held it.
    pub fn forget_private(&self, kind: Kind, account: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = space_shown(&tx, kind, account)?;
        tx.execute(DROP_MEMBERS_SQL.of(kind), [account])?;
        tx.execute(DROP_RECORDS_SQL.of(kind), [account])?;
        tx.execute(DROP_LABELS_SQL.of(kind), [account])?;
        tx.execute(UNREAD_ALL_SQL.of(kind), [account])?;
        // Its stories' URIs: from its prefix up to, not including, the
        // prefix with `0` for its last `/`.
        let prefix = super::video::space_prefix(kind, account, None);
        let end = format!("{}0", &prefix[..prefix.len() - 1]);
        tx.execute(DROP_CONTENT_LABELS_SQL, [account, &prefix, &end])?;
        let videos = super::video::forget_under(&tx, &prefix)?;
        let held = tx.execute(FORGET_SQL.of(kind), [account])? == 1;
        space_changed(&tx, kind, account, before, false)?;
        tx.commit()?;
        drop(db);
        self.to_delete(videos);
        Ok(held)
    }

    /// Keeps `subjects` as what the `!takedown` labels standing in
    /// `account`'s space of `kind` hide, in place of those kept, and
    /// whether one of those read there lapses (`lapsing`): logged to those
    /// it shows to where they changed. A label hides what it names from
    /// everyone, changing what the space shows, never to whom.
    pub fn keep_private_labels(
        &self,
        kind: Kind,
        account: &str,
        subjects: &[String],
        lapsing: bool,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(LAPSING_SQL.of(kind), params![account, lapsing])?;
        let had = labels_of(&tx, kind, account)?;
        let mut now = subjects.to_vec();
        now.sort();
        now.dedup();
        if now != had {
            tx.execute(DROP_LABELS_SQL.of(kind), [account])?;
            for subject in &now {
                tx.execute(LABEL_SQL.of(kind), [account, subject])?;
            }
            space_changed(&tx, kind, account, Vec::new(), true)?;
        }
        tx.commit()
    }

    /// What the `!takedown` labels standing in `account`'s space of
    /// `kind` hide.
    pub fn private_labels(&self, kind: Kind, account: &str) -> rusqlite::Result<Vec<String>> {
        labels_of(&self.db.lock().unwrap(), kind, account)
    }

    /// Where `repo`'s repo in `account`'s space of `kind` was last read
    /// to, if it was.
    pub fn private_repo(
        &self,
        kind: Kind,
        account: &str,
        repo: &str,
    ) -> rusqlite::Result<Option<RepoAt>> {
        let db = self.db.lock().unwrap();
        let found = db.query_row(REPO_SQL.of(kind), [account, repo], |r| {
            Ok(RepoAt {
                rev: r.get(0)?,
                hash: r.get(1)?,
            })
        });
        found.optional()
    }

    /// Keeps what a read of `repo`'s repo in `account`'s space of `kind`
    /// found of its `records` that count, read to `at` (none to read it
    /// whole next time). Where that changed what is kept, it is logged to
    /// those the space shows to ([`space_changed`]); each favorite or
    /// comment new to the index, to whom it notifies
    /// ([`private_notified`]), and pushed ([`Index::to_push`]), so that
    /// one read again is neither; and each photo or story new or changed,
    /// scanned ([`Index::to_scan`]).
    pub fn keep_private_repo(
        &self,
        kind: Kind,
        account: &str,
        repo: &str,
        at: Option<&RepoAt>,
        records: Records,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let mut changed = false;
        // The stories put new or changed, for their clips to go to Bunny
        // Stream, and the videos there of those that went.
        let (mut stories, mut videos): (Vec<String>, usize) = (Vec::new(), 0);
        let story = |collection: &str, rkey: &str| {
            (collection == STORY).then(|| uri_of(kind, account, repo, collection, rkey))
        };
        // Of a record put, whether it changed what is kept; one new to the
        // index noted in `new`, one with an image new or changed, in
        // `scan`, and a story of the account's own new and of the last
        // day, in `fresh`, to be held while it is scored.
        let mut new: Vec<(String, String)> = Vec::new();
        let mut scan: Vec<String> = Vec::new();
        let mut fresh: Vec<String> = Vec::new();
        let since = grain::keys::iso(
            grain::keys::now_micros().saturating_sub(crate::read::views::STORY_MICROS),
        );
        let mut kept = |r: &Record, held: Option<&str>| {
            if held.is_none() {
                new.push((r.collection.clone(), r.rkey.clone()));
                if r.collection == STORY && repo == account && r.created_at > since {
                    fresh.push(uri_of(kind, account, repo, &r.collection, &r.rkey));
                }
            }
            let changed = held != Some(r.cid.as_str());
            if changed && super::edge::image_column(&r.collection).is_some() {
                scan.push(uri_of(kind, account, repo, &r.collection, &r.rkey));
            }
            changed
        };
        match records {
            Records::Whole(all) => {
                let held: HashMap<(String, String), String> = {
                    let mut stmt = tx.prepare_cached(HELD_SQL.of(kind))?;
                    let rows = stmt
                        .query_map([account, repo], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                tx.execute(DROP_OF_SQL.of(kind), [account, repo])?;
                for r in &all {
                    put(&tx, kind, account, repo, r)?;
                    let key = (r.collection.clone(), r.rkey.clone());
                    let was = held.get(&key).map(String::as_str);
                    if was != Some(r.cid.as_str()) {
                        stories.extend(story(&r.collection, &r.rkey));
                    }
                    changed |= kept(r, was);
                }
                let mut gone = false;
                for (collection, rkey) in held.keys() {
                    if all
                        .iter()
                        .any(|r| r.collection == *collection && r.rkey == *rkey)
                    {
                        continue;
                    }
                    gone = true;
                    if let Some(uri) = story(collection, rkey) {
                        videos += super::video::forget_story(&tx, &uri)?;
                        super::classify::forget_private_story(&tx, &uri)?;
                    }
                }
                changed |= gone;
            }
            Records::Changed(changes) => {
                for (collection, rkey, now) in &changes {
                    let held: Option<String> = tx
                        .query_row(CID_SQL.of(kind), [account, repo, collection, rkey], |r| {
                            r.get(0)
                        })
                        .optional()?;
                    match now {
                        Some(r) => {
                            put(&tx, kind, account, repo, r)?;
                            if held.as_deref() != Some(r.cid.as_str()) {
                                stories.extend(story(collection, rkey));
                            }
                            changed |= kept(r, held.as_deref());
                        }
                        None => {
                            tx.execute(DROP_SQL.of(kind), [account, repo, collection, rkey])?;
                            if let Some(uri) = story(collection, rkey) {
                                videos += super::video::forget_story(&tx, &uri)?;
                                super::classify::forget_private_story(&tx, &uri)?;
                            }
                            changed |= held.is_some();
                        }
                    }
                }
            }
        }
        match at {
            Some(at) => tx.execute(
                REPO_AT_SQL.of(kind),
                params![account, repo, at.rev, at.hash],
            )?,
            None => tx.execute(UNREAD_REPO_SQL.of(kind), [account, repo])?,
        };
        for uri in &fresh {
            super::classify::hold(&tx, self.holding.get(), uri, account)?;
        }
        let mut arrived = Vec::new();
        for (collection, rkey) in new.iter().filter(|(c, _)| REACTIONS.contains(&c.as_str())) {
            let uri = uri_of(kind, account, repo, collection, rkey);
            private_notified(&tx, kind, &uri, account, repo, collection, rkey)?;
            arrived.push(uri);
        }
        if changed {
            space_changed(&tx, kind, account, Vec::new(), true)?;
        }
        tx.commit()?;
        drop(db);
        arrived.iter().for_each(|uri| self.to_push(uri));
        scan.iter().for_each(|uri| self.to_scan(uri));
        fresh.iter().for_each(|uri| self.to_classify(uri));
        for uri in stories {
            self.to_video(super::video::Change::Upload(uri));
        }
        self.to_delete(videos);
        Ok(())
    }

    /// The records that count in `account`'s space of `kind`, each with
    /// its author's DID, by author, collection and key.
    pub fn private_records(
        &self,
        kind: Kind,
        account: &str,
    ) -> rusqlite::Result<Vec<(String, Record)>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(RECORDS_SQL.of(kind))?;
        let records = stmt.query_map([account], |r| {
            Ok((
                r.get(0)?,
                Record {
                    collection: r.get(1)?,
                    rkey: r.get(2)?,
                    cid: r.get(3)?,
                    value: r.get(4)?,
                    subject: r.get(5)?,
                    created_at: r.get(6)?,
                },
            ))
        })?;
        records.collect()
    }

    /// Whether `did` is private ([`private`]).
    pub fn is_private(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = format!("SELECT {}", private("?1"));
        db.query_row(&sql, [did], |r| r.get(0))
    }

    /// `did`, a private account, denies `follower`'s request to follow
    /// it, from now until `follower` follows anew: whether it was one,
    /// `follower` following it and no member of its space.
    pub fn deny_follow(&self, did: &str, follower: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let requested: bool = tx.query_row(&requested_sql(), [did, follower], |r| r.get(0))?;
        if requested {
            let spaces = super::log::Spaces::of(&tx, &[did])?;
            tx.execute(DENY_SQL, [did, follower, &grain::keys::now_iso()])?;
            spaces.log(&tx)?;
        }
        tx.commit()?;
        Ok(requested)
    }

    /// Whether `viewer` sees `account`'s space of `kind` ([`Kind::sees`]).
    pub fn sees_private(
        &self,
        kind: Kind,
        account: &str,
        viewer: Option<&str>,
    ) -> rusqlite::Result<bool> {
        sees_now(&self.db.lock().unwrap(), kind, account, viewer)
    }

    /// `did`'s record `rkey` of `collection` in `account`'s space of
    /// `kind`, as the index holds it, shown or not.
    pub fn private_held(
        &self,
        kind: Kind,
        account: &str,
        did: &str,
        collection: &str,
        rkey: &str,
    ) -> rusqlite::Result<Option<Record>> {
        let db = self.db.lock().unwrap();
        let at = [account, did, collection, rkey];
        let found = db.query_row(RECORD_SQL.of(kind), at, |r| {
            Ok(Record {
                collection: collection.to_string(),
                rkey: rkey.to_string(),
                cid: r.get(0)?,
                value: r.get(1)?,
                subject: r.get(2)?,
                created_at: r.get(3)?,
            })
        });
        found.optional()
    }

    /// Takes `subject` in `account`'s space of `kind` down, by the admin
    /// `by`'s word, or puts it back (`applied` false): a record by its
    /// `at:space/` URI, an account's records there by its DID, or the
    /// space by its URI ([`Kind::shown`]). Whether that changed what was
    /// kept: logged to those the space shows to where it did, as a label
    /// is. What it takes down has the clips of its stories deleted at
    /// Bunny Stream ([`super::video`]), which putting it back does not
    /// undo.
    pub fn take_down_private(
        &self,
        kind: Kind,
        account: &str,
        subject: &str,
        by: &str,
        applied: bool,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = space_shown(&tx, kind, account)?;
        let changed = match applied {
            true => tx.execute(
                TAKE_DOWN_SQL.of(kind),
                params![account, subject, by, grain::keys::now_iso()],
            )?,
            false => tx.execute(PUT_BACK_SQL.of(kind), [account, subject])?,
        } == 1;
        if changed {
            space_changed(&tx, kind, account, before, true)?;
        }
        let videos = match applied {
            true => super::video::forget_private(&tx, kind, account, subject)?,
            false => 0,
        };
        tx.commit()?;
        drop(db);
        self.to_delete(videos);
        Ok(changed)
    }

    /// Whether an admin took `subject` in `account`'s space of `kind`
    /// down ([`Index::take_down_private`]).
    pub fn private_taken_down(
        &self,
        kind: Kind,
        account: &str,
        subject: &str,
    ) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        db.prepare_cached(TAKEN_DOWN_SQL.of(kind))?
            .exists([account, subject])
    }

    /// Whether any space, of either kind, holds a record of `did`'s.
    pub fn holds_private_of(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        for kind in Kind::ALL {
            if db.prepare_cached(HOLDS_SQL.of(kind))?.exists([did])? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The statements keeping, deleting and moderating a space run, of each
/// kind, for the plans' test.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    let each = [
        &MINE_SQL,
        &OWN_SQL,
        &ELSEWHERE_SQL,
        &RECORD_SQL,
        &HELD_SQL,
        &CID_SQL,
        &LABELS_SQL,
        &HOLDS_SQL,
    ];
    let mut queries: Vec<String> = Kind::ALL
        .into_iter()
        .flat_map(|kind| each.iter().map(move |sql| sql.of(kind).to_string()))
        .collect();
    queries.extend(SEES_SQL.iter().map(|sql| sql.to_string()));
    queries.push(READ_SQL.to_string());
    queries.push(DROP_CONTENT_LABELS_SQL.to_string());
    queries.push(format!("SELECT {}", close_friends("?1")));
    queries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::{CLOSE_FRIENDS, GATED, PRIVATE_ACCOUNTS, State};
    use crate::private::KIND;
    use serde_json::json;

    const A: &str = "did:plc:a";
    const B: &str = "did:plc:b";

    fn member(did: &str, write: bool) -> Member {
        Member {
            did: did.into(),
            read: true,
            write,
        }
    }

    fn record(rkey: &str) -> Record {
        Record {
            collection: "social.grain.story".into(),
            rkey: rkey.into(),
            cid: "bafy".into(),
            value: "{}".into(),
            subject: None,
            created_at: "2026-12-07T00:00:00.000Z".into(),
        }
    }

    fn profile(index: &Index, did: &str, visibility: &str) {
        let uri = format!("at://{did}/social.grain.actor.profile/self");
        let made = json!({"$type": "social.grain.actor.profile", "visibility": visibility});
        index
            .put(&uri, &format!("bafy{visibility}"), &made)
            .unwrap();
    }

    #[test]
    fn a_space_is_kept_repo_by_repo_and_forgotten_whole() {
        let index = Index::memory().unwrap();
        let members = [member(A, true), member(B, true)];
        assert!(
            index
                .keep_private(
                    Kind::Private,
                    A,
                    "https://pds.a",
                    true,
                    &members,
                    None,
                    false
                )
                .unwrap()
        );
        let at = RepoAt {
            rev: "1".into(),
            hash: Some(vec![1]),
        };
        let whole = Records::Whole(vec![record("1"), record("2")]);
        index
            .keep_private_repo(Kind::Private, A, B, Some(&at), whole)
            .unwrap();
        let read_to = |repo: &str| index.private_repo(Kind::Private, A, repo).unwrap();
        assert_eq!(read_to(B), Some(at.clone()));
        let changed = vec![
            ("social.grain.story".into(), "1".into(), None),
            ("social.grain.story".into(), "3".into(), Some(record("3"))),
        ];
        index
            .keep_private_repo(Kind::Private, A, B, None, Records::Changed(changed))
            .unwrap();
        assert_eq!(read_to(B), None);
        let keys = |index: &Index| -> Vec<String> {
            let held = index.private_records(Kind::Private, A).unwrap().into_iter();
            held.map(|(_, r)| r.rkey).collect()
        };
        assert_eq!(keys(&index), ["2", "3"]);
        // B no longer writing there, its records no longer count; a member
        // list unpublished leaves those kept.
        index
            .keep_private_repo(
                Kind::Private,
                A,
                B,
                Some(&at),
                Records::Whole(vec![record("4")]),
            )
            .unwrap();
        let unpublished =
            index.keep_private(Kind::Private, A, "https://pds.a", false, &[], None, false);
        assert!(!unpublished.unwrap());
        let held = index.private_space(Kind::Private, A).unwrap().unwrap();
        assert_eq!(held.members.len(), 2);
        index
            .keep_private(
                Kind::Private,
                A,
                "https://pds.a",
                true,
                &[member(A, true), member(B, false)],
                None,
                false,
            )
            .unwrap();
        assert!(keys(&index).is_empty());
        assert_eq!(read_to(B), None);
        // Moved, every repo read anew.
        index
            .keep_private_repo(Kind::Private, A, A, Some(&at), Records::Whole(vec![]))
            .unwrap();
        assert_eq!(index.private_authority_moved(A).unwrap(), 1);
        assert_eq!(index.private_spaces_anew(Kind::Private).unwrap(), [A]);
        let elsewhere = "https://pds.elsewhere";
        let read = index.keep_private(
            Kind::Private,
            A,
            elsewhere,
            true,
            &[member(A, true)],
            Some(&at),
            true,
        );
        read.unwrap();
        assert_eq!(read_to(A), None);
        assert!(index.private_spaces_anew(Kind::Private).unwrap().is_empty());
        // Its member list read to `at`; read on from where its writers were
        // read to, at the host it was read at, and not once moved again.
        let synced = index.private_synced(Kind::Private, A).unwrap().unwrap();
        assert_eq!(
            (synced.members.as_ref(), synced.moderated),
            (Some(&at), true)
        );
        assert_eq!(synced.since(elsewhere), None, "its writers not read yet");
        index.private_read_to(Kind::Private, A, "2").unwrap();
        let synced = index.private_synced(Kind::Private, A).unwrap().unwrap();
        assert_eq!(synced.since(elsewhere), Some("2"));
        assert_eq!(synced.since("https://pds.a"), None);
        index.private_authority_moved(A).unwrap();
        let synced = index.private_synced(Kind::Private, A).unwrap().unwrap();
        assert_eq!(synced.since(elsewhere), None);
        // Labels kept in place of those before.
        index
            .keep_private_labels(Kind::Private, A, &["y".into(), "x".into()], true)
            .unwrap();
        index
            .keep_private_labels(Kind::Private, A, &["y".into()], false)
            .unwrap();
        assert_eq!(index.private_labels(Kind::Private, A).unwrap(), ["y"]);
        // Refused from the first refusal on, then forgotten.
        let refused = |did: &str| index.refuse_private(Kind::Private, did).unwrap();
        assert_eq!(refused(B), None, "not held");
        let since = index.refuse_private(Kind::Private, A).unwrap().unwrap();
        assert_eq!(refused(A), Some(since));
        assert_eq!(index.private_spaces(Kind::Private).unwrap(), [A]);
        assert!(index.private_spaces(Kind::CloseFriends).unwrap().is_empty());
        assert!(index.forget_private(Kind::Private, A).unwrap());
        assert!(!index.forget_private(Kind::Private, A).unwrap());
        assert_eq!(index.private_space(Kind::Private, A).unwrap(), None);
        assert!(index.private_labels(Kind::Private, A).unwrap().is_empty());
    }

    #[test]
    fn an_account_is_private_where_all_three_say_so() {
        let index = Index::memory().unwrap();
        index
            .keep_private(
                Kind::Private,
                A,
                "https://pds.a",
                true,
                &[member(A, true)],
                None,
                false,
            )
            .unwrap();
        assert!(!index.is_private(A).unwrap(), "its profile says nothing");
        profile(&index, A, "followers");
        assert!(index.is_private(A).unwrap(), "no gate, as with no HUD");
        index.gate(&GATED).unwrap();
        assert!(!index.is_private(A).unwrap(), "gated, failing closed");
        let on = State {
            all: false,
            dids: vec![A.into()],
        };
        index.set_flags(&[(PRIVATE_ACCOUNTS, on)]).unwrap();
        assert!(index.is_private(A).unwrap());
        index.refuse_private(Kind::Private, A).unwrap();
        assert!(!index.is_private(A).unwrap(), "refused");
        index
            .keep_private(
                Kind::Private,
                A,
                "https://pds.a",
                true,
                &[member(A, true)],
                None,
                false,
            )
            .unwrap();
        profile(&index, A, "public");
        assert!(!index.is_private(A).unwrap());
        assert!(!index.is_private(B).unwrap());
    }

    /// The keys of `A`'s space's records that show through [`shown`].
    fn shown_keys(index: &Index) -> Vec<String> {
        index.read(|db| {
            let sql = format!(
                "SELECT r.rkey FROM private_record r WHERE r.account = ?1 AND {} ORDER BY r.rkey",
                shown("r")
            );
            let mut stmt = db.prepare(&sql).unwrap();
            let keys = stmt.query_map([A], |r| r.get(0)).unwrap();
            keys.map(Result::unwrap).collect()
        })
    }

    #[test]
    fn takedowns_and_labels_hide_through_the_gate_and_a_purge_forgets() {
        let index = Index::memory().unwrap();
        let members = [member(A, true), member(B, true)];
        index
            .keep_private(
                Kind::Private,
                A,
                "https://pds.a",
                true,
                &members,
                None,
                false,
            )
            .unwrap();
        let own = Records::Whole(vec![record("1"), record("2")]);
        index
            .keep_private_repo(Kind::Private, A, A, None, own)
            .unwrap();
        let theirs = Records::Whole(vec![record("3")]);
        index
            .keep_private_repo(Kind::Private, A, B, None, theirs)
            .unwrap();
        assert_eq!(shown_keys(&index), ["1", "2", "3"]);

        // An admin's takedown of a record, an account's records there, or
        // the space, each hiding at once, and put back.
        let admin = "did:plc:admin";
        let uri = |did: &str, rkey: &str| {
            format!("at:space/{A}/{KIND}/{KEY}/{did}/social.grain.story/{rkey}")
        };
        let space = format!("at:space/{A}/{KIND}/{KEY}");
        let take_down = |subject: &str, applied: bool| {
            let taken = index.take_down_private(Kind::Private, A, subject, admin, applied);
            taken.unwrap()
        };
        let taken_down = |subject: &str| {
            let taken = index.private_taken_down(Kind::Private, A, subject);
            taken.unwrap()
        };
        assert!(take_down(&uri(A, "1"), true));
        assert!(!take_down(&uri(A, "1"), true));
        assert!(taken_down(&uri(A, "1")));
        assert_eq!(shown_keys(&index), ["2", "3"]);
        index
            .take_down_private(Kind::Private, A, B, admin, true)
            .unwrap();
        assert_eq!(shown_keys(&index), ["2"]);
        index
            .take_down_private(Kind::Private, A, &space, admin, true)
            .unwrap();
        assert!(shown_keys(&index).is_empty());
        for subject in [uri(A, "1"), B.to_string(), space.clone()] {
            assert!(take_down(&subject, false));
        }
        assert_eq!(shown_keys(&index), ["1", "2", "3"]);

        // `!takedown` labels standing there, on a record or an author.
        index
            .keep_private_labels(Kind::Private, A, &[uri(B, "3"), A.to_string()], false)
            .unwrap();
        assert!(shown_keys(&index).is_empty());
        let whole = std::slice::from_ref(&space);
        index
            .keep_private_labels(Kind::Private, A, whole, false)
            .unwrap();
        assert!(shown_keys(&index).is_empty(), "the space");
        index
            .keep_private_labels(Kind::Private, A, &[], false)
            .unwrap();
        // An account taken down here, its records there.
        index.take_down(B).unwrap();
        assert_eq!(shown_keys(&index), ["1", "2"]);
        index.reverse_takedown(B).unwrap();

        // What deletes them finds: the account's own space first.
        index.read(|db| {
            let private = |account: &str| Some((Kind::Private, account.to_string()));
            assert_eq!(holding(db, A).unwrap(), private(A));
            assert_eq!(holding(db, B).unwrap(), private(A));
            assert_eq!(holding(db, "did:plc:c").unwrap(), None);
            assert_eq!(mine(db, Kind::Private, A, B).unwrap().len(), 1);
        });
        assert!(index.holds_private_of(B).unwrap());
        // Purged, B's records go; A purged, its space, but not what an
        // admin took down there.
        index
            .take_down_private(Kind::Private, A, &space, admin, true)
            .unwrap();
        index.purge(B).unwrap();
        assert!(!index.holds_private_of(B).unwrap());
        assert!(index.private_space(Kind::Private, A).unwrap().is_some());
        index.purge(A).unwrap();
        assert_eq!(index.private_space(Kind::Private, A).unwrap(), None);
        assert!(index.private_records(Kind::Private, A).unwrap().is_empty());
        assert!(taken_down(&space));
    }

    #[test]
    fn a_member_list_is_kept_by_what_changed() {
        let index = Index::memory().unwrap();
        const C: &str = "did:plc:c";
        let members = [member(A, true), member(B, true)];
        let kept = index.keep_private(
            Kind::Private,
            A,
            "https://pds.a",
            true,
            &members,
            None,
            false,
        );
        kept.unwrap();
        index
            .keep_private_repo(Kind::Private, A, B, None, Records::Whole(vec![record("1")]))
            .unwrap();
        let at = RepoAt {
            rev: "2".into(),
            hash: Some(vec![2]),
        };
        // C put, B taken off, A (the account) and an unchanged put left be.
        let changes = [
            (C.to_string(), Some(member(C, true))),
            (B.to_string(), None),
            (A.to_string(), None),
            (C.to_string(), Some(member(C, true))),
        ];
        index
            .change_private(Kind::Private, A, &changes, &at, true)
            .unwrap();
        let held = index.private_space(Kind::Private, A).unwrap().unwrap();
        assert_eq!(held.members, [member(A, true), member(C, true)]);
        let records = index.private_records(Kind::Private, A).unwrap();
        assert!(records.is_empty(), "B's dropped");
        let named = |did: &str| index.private_member(Kind::Private, A, did).unwrap();
        assert_eq!(named(B), None);
        assert_eq!(named(C), Some(member(C, true)));
        let denied = "SELECT count(*) FROM follow_denied WHERE did = ?1 AND follower = ?2";
        let denied = |did: &str| index.read(|db| db.query_row(denied, [A, did], |r| r.get(0)));
        assert_eq!((denied(B).unwrap(), denied(C).unwrap()), (1, 0));
        let synced = index.private_synced(Kind::Private, A).unwrap().unwrap();
        assert_eq!((synced.members, synced.moderated), (Some(at), true));
        assert!(index.tracks(C));
    }

    #[test]
    fn close_friends_show_to_the_list_alone_behind_their_flag() {
        let index = Index::memory().unwrap();
        const C: &str = "did:plc:c";
        let friends = Kind::CloseFriends;
        let friend = |did: &str| Member {
            did: did.into(),
            read: false,
            write: true,
        };
        let sees = |viewer: &str| index.sees_private(friends, A, Some(viewer)).unwrap();
        let host = "https://pds.a";
        assert!(!sees(A), "no space held");
        assert!(!index.keeps_close_friends(A).unwrap());
        let listed = [member(A, true), friend(B)];
        let kept = index.keep_private(friends, A, host, true, &listed, None, false);
        assert!(kept.unwrap());
        assert!(index.keeps_close_friends(A).unwrap());
        assert_eq!((sees(A), sees(B), sees(C)), (true, true, false));
        assert!(!index.sees_private(friends, A, None).unwrap());

        // B taken off the list and C put on it: B's records count no
        // more, and no denial is kept, as of a private account's follower.
        let own = Records::Whole(vec![record("1")]);
        index.keep_private_repo(friends, A, A, None, own).unwrap();
        let theirs = Records::Whole(vec![record("2")]);
        index
            .keep_private_repo(friends, A, B, None, theirs)
            .unwrap();
        let at = RepoAt {
            rev: "2".into(),
            hash: None,
        };
        let changes = [(B.to_string(), None), (C.to_string(), Some(friend(C)))];
        index
            .change_private(friends, A, &changes, &at, false)
            .unwrap();
        assert_eq!((sees(B), sees(C)), (false, true));
        let keys = |kind: Kind| -> Vec<String> {
            let held = index.private_records(kind, A).unwrap().into_iter();
            held.map(|(_, r)| r.rkey).collect()
        };
        assert_eq!(keys(friends), ["1"]);
        let only = [member(A, true)];
        let kept = index.keep_private(friends, A, host, true, &only, None, false);
        assert!(!kept.unwrap());
        assert!(!index.keeps_close_friends(A).unwrap(), "no friend on it");
        assert!(!sees(C), "off the list read whole");
        let denied = "SELECT count(*) FROM follow_denied WHERE did = ?1";
        let denied: i64 = index.read(|db| db.query_row(denied, [A], |r| r.get(0)).unwrap());
        assert_eq!(denied, 0);
        let listed = [member(A, true), friend(C)];
        let kept = index.keep_private(friends, A, host, true, &listed, None, false);
        kept.unwrap();

        // Where the account is private, a friend is also one its private
        // account's space shows to.
        let kept = index.keep_private(Kind::Private, A, host, true, &only, None, false);
        kept.unwrap();
        profile(&index, A, "followers");
        assert_eq!((sees(A), sees(C)), (true, false));
        profile(&index, A, "public");
        assert!(sees(C));

        // Behind its flag, failing closed.
        index.gate(&GATED).unwrap();
        assert_eq!((sees(A), sees(C)), (false, false));
        assert!(!index.keeps_close_friends(A).unwrap());
        let on = State {
            all: false,
            dids: vec![A.into()],
        };
        index.set_flags(&[(CLOSE_FRIENDS, on)]).unwrap();
        assert!(sees(C));

        // Each kind is kept apart: what deletes finds the one holding
        // records, and a takedown in one says nothing of the other.
        index.read(|db| {
            assert_eq!(holding(db, A).unwrap(), Some((friends, A.to_string())));
        });
        assert!(index.holds_private_of(A).unwrap());
        assert!(keys(Kind::Private).is_empty());
        let space = friends.space(A).to_string();
        let admin = "did:plc:admin";
        let taken = index.take_down_private(friends, A, &space, admin, true);
        assert!(taken.unwrap());
        assert!(index.private_taken_down(friends, A, &space).unwrap());
        assert!(!index.private_taken_down(Kind::Private, A, &space).unwrap());
        // Moved, both are read anew; forgotten, a private account's stays,
        // and what an admin took down there.
        assert_eq!(index.private_authority_moved(A).unwrap(), 2);
        assert_eq!(index.private_spaces_anew(friends).unwrap(), [A]);
        assert!(index.forget_private(friends, A).unwrap());
        assert!(index.private_space(Kind::Private, A).unwrap().is_some());
        assert!(!index.holds_private_of(A).unwrap());
        assert!(index.private_taken_down(friends, A, &space).unwrap());
    }
}
