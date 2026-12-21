//! Each account's log (`account_log`, V27), as `social.grain.getLog`
//! answers it: what is addressed to the account, a row each, written as
//! the index learns of it, for its clients to know what to read again.
//! An entry is a hint, never content: the client reads what it names
//! through the methods it already calls, which keep their own rules.
//!
//! - Its conversations ([`super::chat`]): a message sent or unsent, a
//!   reaction made or taken back, the conversation marked read, who is in it, what hides it or shows it
//!   again, to each account it showed to before or shows to after.
//! - Its notifications ([`notified`]): a record that notifies it, as
//!   `listNotifications` counts one, as the record is held, or a group's
//!   notice, or a favorite or comment kept new in a private account's
//!   space or a close friends' ([`private_notified`]); and its
//!   notifications marked seen ([`Index::set_seen`]).
//! - The private accounts' spaces, and the close friends' spaces, it sees
//!   ([`space_changed`]): what one holds, or whom it shows to, changed,
//!   inside the space or outside it ([`Spaces`]): a follow, a block, a
//!   denial, an account taken down or gone from its host.
//!
//! What goes to everyone (a gallery in a feed) is never in it.
//!
//! [`Index::set_seen`]: super::Index::set_seen

use super::Index;
use super::private::Sql;
use crate::private::Kind as Own;
use crate::read::notification::{Of, Way, private_union, union};
use rusqlite::types::Type;
use rusqlite::{Connection, params};
use std::sync::{Arc, LazyLock};

/// How long the log keeps an entry, as a modifier of now: a client whose
/// cursor is older is told of a gap, and reads everything again.
pub const KEPT: &str = "-7 days";

/// What an entry says changed: its `$type` in `social.grain.getLog`'s
/// union ([`Kind::def`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A message sent, or unsent, in a conversation.
    Message,
    /// A reaction to a message made, or taken back, in a conversation.
    Reaction,
    /// The account marked a conversation read.
    Read,
    /// Who is in a conversation changed, or it began.
    Members,
    /// A conversation, or something in it, was hidden or shown again.
    Hidden,
    /// The account left a conversation.
    LeftConvo,
    /// The account muted a conversation.
    MutedConvo,
    /// The account unmuted a conversation.
    UnmutedConvo,
    /// A record, or a group's notice, notified the account.
    Notification,
    /// The account marked its notifications seen.
    NotificationsSeen,
    /// What a private account's space, or an account's close friends',
    /// holds, or whom it shows to, changed.
    Space,
}

impl Kind {
    const ALL: [Kind; 11] = [
        Kind::Message,
        Kind::Reaction,
        Kind::Read,
        Kind::Members,
        Kind::Hidden,
        Kind::LeftConvo,
        Kind::MutedConvo,
        Kind::UnmutedConvo,
        Kind::Notification,
        Kind::NotificationsSeen,
        Kind::Space,
    ];

    /// Its `$type`, which the log keeps it by.
    pub fn def(self) -> &'static str {
        match self {
            Kind::Message => "social.grain.chat.defs#logMessage",
            Kind::Reaction => "social.grain.chat.defs#logReaction",
            Kind::Read => "social.grain.chat.defs#logRead",
            Kind::Members => "social.grain.chat.defs#logMembers",
            Kind::Hidden => "social.grain.chat.defs#logHidden",
            Kind::LeftConvo => "social.grain.chat.defs#logLeaveConvo",
            Kind::MutedConvo => "social.grain.chat.defs#logMuteConvo",
            Kind::UnmutedConvo => "social.grain.chat.defs#logUnmuteConvo",
            Kind::Notification => "social.grain.notification.defs#logNotification",
            Kind::NotificationsSeen => "social.grain.notification.defs#logNotificationsSeen",
            Kind::Space => "social.grain.getLog#logSpace",
        }
    }

    fn named(def: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.def() == def)
    }
}

/// An entry of an account's log.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Its place in the log.
    pub rev: i64,
    pub kind: Kind,
    /// What it is about: a conversation's space, the record (or notice)
    /// that notified, or the account whose space changed, by DID; none
    /// for notifications seen.
    pub subject: Option<String>,
    /// A message's author.
    pub author: Option<String>,
    /// A notification's reason.
    pub reason: Option<String>,
    /// Whether a message was unsent.
    pub deleted: bool,
}

/// What an account's log holds past a cursor ([`log`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Log {
    pub entries: Vec<Entry>,
    /// Where the next read starts.
    pub cursor: i64,
    /// Whether entries past the cursor given are no longer kept.
    pub gap: bool,
}

const PUT_SQL: &str = "INSERT INTO account_log (did, kind, subject, author, reason, deleted, at)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
/// `?1`'s entries past `?2` up to `?3`, the oldest first.
const ENTRIES_SQL: &str = "SELECT rev, kind, subject, author, reason, deleted FROM account_log
  WHERE did = ?1 AND rev > ?2 AND rev <= ?3 ORDER BY rev LIMIT ?4";
/// The newest place in the log, past which no entry was ever written:
/// pruning keeps the newest entry, so that no place is used twice.
const NEWEST_SQL: &str = "SELECT coalesce(max(rev), 0) FROM account_log";
const OLDEST_SQL: &str = "SELECT min(rev) FROM account_log";
const PRUNE_SQL: &str = "DELETE FROM account_log
  WHERE at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?1) AND rev < (SELECT max(rev) FROM account_log)";
/// Whom the record (or notice) `?1` notifies, in the app, and why.
static NOTIFIED_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT recipient, reason FROM ({}) ORDER BY recipient, reason",
        union(Of::Record, Way::InApp)
    )
});
/// Whom the favorite or comment `?4` of `?2`'s `?3` in `?1`'s space of
/// each kind notifies, in the app, and why.
static PRIVATE_NOTIFIED_SQL: [LazyLock<String>; 2] = [
    LazyLock::new(|| private_notified_sql(Own::Private)),
    LazyLock::new(|| private_notified_sql(Own::CloseFriends)),
];
/// The accounts `?1`'s space of each kind shows to, its own among them.
static SPACE_SHOWN_SQL: [LazyLock<String>; 2] = [
    LazyLock::new(|| space_shown_sql(Own::Private)),
    LazyLock::new(|| space_shown_sql(Own::CloseFriends)),
];

fn private_notified_sql(kind: Own) -> String {
    format!(
        "SELECT recipient, reason FROM ({}) ORDER BY recipient, reason",
        private_union(kind, Of::Record, Way::InApp)
    )
}

fn space_shown_sql(kind: Own) -> String {
    format!(
        "SELECT m.did FROM {}_member m WHERE m.account = ?1 AND {} ORDER BY m.did",
        kind.name(),
        kind.sees("?1", "m.did")
    )
}

/// `did`'s log past `after`, the oldest first, at most `limit` entries:
/// where the next read starts, past the last of them, or the newest place
/// in the log where they are all; a gap where entries past `after` are no
/// longer kept, or the log never reached it, as an index restored from a
/// backup. With no `after`, none, and where the log is now.
pub fn log(db: &Connection, did: &str, after: Option<i64>, limit: usize) -> rusqlite::Result<Log> {
    let newest: i64 = db.query_row(NEWEST_SQL, [], |r| r.get(0))?;
    let oldest: Option<i64> = db.query_row(OLDEST_SQL, [], |r| r.get(0))?;
    let now = |gap| Log {
        entries: Vec::new(),
        cursor: newest,
        gap,
    };
    let Some(after) = after else {
        return Ok(now(false));
    };
    if after < oldest.map_or(newest, |o| o - 1) || after > newest {
        return Ok(now(true));
    }
    let mut stmt = db.prepare_cached(ENTRIES_SQL)?;
    let rows = stmt.query_map(params![did, after, newest, limit as i64], |r| {
        let unknown = rusqlite::Error::InvalidColumnType(1, "kind".into(), Type::Text);
        Ok(Entry {
            rev: r.get(0)?,
            kind: Kind::named(&r.get::<_, String>(1)?).ok_or(unknown)?,
            subject: r.get(2)?,
            author: r.get(3)?,
            reason: r.get(4)?,
            deleted: r.get(5)?,
        })
    })?;
    let entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let cursor = match entries.last() {
        Some(last) if entries.len() == limit => last.rev,
        _ => newest,
    };
    Ok(Log {
        entries,
        cursor,
        gap: false,
    })
}

/// Logs `kind` to `did`, about `subject`.
pub(super) fn put(
    db: &Connection,
    did: &str,
    kind: Kind,
    subject: Option<&str>,
    author: Option<&str>,
    reason: Option<&str>,
    deleted: bool,
) -> rusqlite::Result<()> {
    let at = grain::keys::now_iso();
    let row = params![did, kind.def(), subject, author, reason, deleted, at];
    db.prepare_cached(PUT_SQL)?.execute(row)?;
    Ok(())
}

/// Logs a notification to each account the record (or group's notice)
/// at `uri` notifies, as `listNotifications` would list it to them now:
/// their mutes, blocks and preferences kept, so that no one learns of
/// what they would not be shown.
pub(super) fn notified(db: &Connection, uri: &str) -> rusqlite::Result<()> {
    let mut stmt = db.prepare_cached(&NOTIFIED_SQL)?;
    let found = stmt.query_map([uri], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let found = found.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    told(db, uri, found)
}

/// Logs a notification to each account `did`'s favorite or comment
/// `collection` `rkey` in `account`'s space of `kind`, at `uri`,
/// notifies, as `listNotifications` would list it to them now
/// ([`notified`]).
pub(super) fn private_notified(
    db: &Connection,
    kind: Own,
    uri: &str,
    account: &str,
    did: &str,
    collection: &str,
    rkey: &str,
) -> rusqlite::Result<()> {
    let mut stmt = db.prepare_cached(&PRIVATE_NOTIFIED_SQL[kind as usize])?;
    let parts = [account, did, collection, rkey];
    let found = stmt.query_map(parts, |r| Ok((r.get(0)?, r.get(1)?)))?;
    let found = found.collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    told(db, uri, found)
}

/// Logs the notification `uri` to each of `found`, a `(recipient,
/// reason)` each.
fn told(db: &Connection, uri: &str, found: Vec<(String, String)>) -> rusqlite::Result<()> {
    for (recipient, reason) in found {
        let reason = Some(reason.as_str());
        put(
            db,
            &recipient,
            Kind::Notification,
            Some(uri),
            None,
            reason,
            false,
        )?;
    }
    Ok(())
}

/// The accounts `account`'s space of `kind` shows to now, by DID
/// ([`Own::sees`]).
pub(super) fn space_shown(
    db: &Connection,
    kind: Own,
    account: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached(&SPACE_SHOWN_SQL[kind as usize])?;
    let dids = stmt.query_map([account], |r| r.get(0))?;
    dids.collect()
}

/// Logs that `account`'s space of `kind` changed to each account it
/// showed to `before` the change ([`space_shown`]) or shows to after it:
/// where `always`, whatever changed, else only where whom it shows to
/// did.
pub(super) fn space_changed(
    db: &Connection,
    kind: Own,
    account: &str,
    before: Vec<String>,
    always: bool,
) -> rusqlite::Result<()> {
    let now = space_shown(db, kind, account)?;
    if !always && now == before {
        return Ok(());
    }
    let mut to = before;
    for did in now {
        if !to.contains(&did) {
            to.push(did);
        }
    }
    for did in &to {
        put(db, did, Kind::Space, Some(account), None, None, false)?;
    }
    Ok(())
}

/// The accounts whose space of the kind is held among `?1`, a JSON array
/// of DIDs.
static HELD_SQL: Sql = Sql::new(
    "SELECT did FROM {t}_space WHERE did IN (SELECT value FROM json_each(?1))
  ORDER BY did",
);
/// The spaces of the kind whose member list names `?1`, but its own.
static IN_SQL: Sql = Sql::new(
    "SELECT account FROM {t}_member INDEXED BY {t}_member_did
  WHERE did = ?1 AND account <> ?1 ORDER BY account",
);

/// Whom the spaces of either kind that a change outside them may alter
/// showed to before it ([`space_shown`]): each space, whom it showed to,
/// and whether it is logged whatever changed ([`space_changed`]). Nothing,
/// and nothing more asked, where no space is held.
pub(super) struct Spaces(Vec<(Own, String, Vec<String>, bool)>);

impl Spaces {
    /// The spaces of `dids` the index holds: those a follow, a block, or a
    /// denial between them may change whom they show to, a close friends'
    /// as a private account's, which shows to its friends by its
    /// followers where its account is private.
    pub(super) fn of(db: &Connection, dids: &[&str]) -> rusqlite::Result<Spaces> {
        let dids = serde_json::to_string(dids).expect("strings serialize");
        let mut spaces = Vec::new();
        for kind in Own::ALL {
            let mut stmt = db.prepare_cached(HELD_SQL.of(kind))?;
            let held = stmt.query_map([&dids], |r| r.get::<_, String>(0))?;
            for account in held {
                let account = account?;
                let shown = space_shown(db, kind, &account)?;
                spaces.push((kind, account, shown, false));
            }
        }
        Ok(Spaces(spaces))
    }

    /// The spaces an account status change of `did` may alter: its own,
    /// whom they show to, and each it is a member of, where its favorites
    /// and comments hide or show, logged whatever changed.
    pub(super) fn of_account(db: &Connection, did: &str) -> rusqlite::Result<Spaces> {
        let mut spaces = Spaces::of(db, &[did])?;
        for kind in Own::ALL {
            let mut stmt = db.prepare_cached(IN_SQL.of(kind))?;
            let accounts = stmt.query_map([did], |r| r.get::<_, String>(0))?;
            for account in accounts {
                let account = account?;
                let shown = space_shown(db, kind, &account)?;
                spaces.0.push((kind, account, shown, true));
            }
        }
        Ok(spaces)
    }

    /// Logs each space changed, now the change is made.
    pub(super) fn log(self, db: &Connection) -> rusqlite::Result<()> {
        for (kind, account, before, always) in self.0 {
            space_changed(db, kind, &account, before, always)?;
        }
        Ok(())
    }
}

impl Index {
    /// Drops the log's entries older than [`KEPT`], but its newest: how
    /// many.
    pub fn prune_log(&self) -> rusqlite::Result<usize> {
        self.db.lock().unwrap().execute(PRUNE_SQL, [KEPT])
    }

    /// `did`'s log past `after` ([`log`]).
    pub fn log(&self, did: &str, after: Option<i64>, limit: usize) -> rusqlite::Result<Log> {
        self.read(|db| log(db, did, after, limit))
    }
}

/// How often the log drops what it no longer keeps.
const PRUNED_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Drops what the log no longer keeps ([`Index::prune_log`]) now and
/// every hour.
pub fn start(index: Arc<Index>) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = index.prune_log() {
                tracing::warn!(error = %e, "the account log failed to be pruned");
            }
            tokio::time::sleep(PRUNED_EVERY).await;
        }
    });
}

/// The statements the log runs, for the plans' test.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries: Vec<String> = [
        PUT_SQL,
        ENTRIES_SQL,
        NEWEST_SQL,
        OLDEST_SQL,
        PRUNE_SQL,
        NOTIFIED_SQL.as_str(),
    ]
    .map(str::to_string)
    .to_vec();
    for kind in Own::ALL {
        queries.push(PRIVATE_NOTIFIED_SQL[kind as usize].to_string());
        queries.push(SPACE_SHOWN_SQL[kind as usize].to_string());
        queries.push(HELD_SQL.of(kind).to_string());
        queries.push(IN_SQL.of(kind).to_string());
    }
    queries
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CID: &str = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";

    /// Puts `record` of `collection` as `did`'s `rkey`: its URI.
    fn put_record(
        index: &Index,
        did: &str,
        collection: &str,
        rkey: &str,
        mut record: Value,
    ) -> String {
        let uri = format!("at://{did}/{collection}/{rkey}");
        record["$type"] = collection.into();
        record["createdAt"] = "2026-06-01T00:00:00.000Z".into();
        index.put(&uri, CID, &record).unwrap();
        uri
    }

    /// What `did`'s log holds past `cursor`, each entry's kind, subject
    /// and reason, `cursor` moved past them.
    fn told(
        index: &Index,
        did: &str,
        cursor: &mut i64,
    ) -> Vec<(Kind, Option<String>, Option<String>)> {
        let log = index.log(did, Some(*cursor), 100).unwrap();
        assert!(!log.gap);
        *cursor = log.cursor;
        let entries = log.entries.into_iter();
        entries.map(|e| (e.kind, e.subject, e.reason)).collect()
    }

    #[test]
    fn a_notification_is_logged_once_to_its_recipient_alone() {
        let index = Index::memory().unwrap();
        let (me, bob, carol) = ("did:plc:me", "did:plc:bob", "did:plc:carol");
        for did in [me, bob, carol] {
            index.track(did).unwrap();
        }
        let (mut at_me, mut at_bob, mut at_carol) = (0, 0, 0);
        let mention = |did: &str| {
            json!([{"index": {"byteStart": 0, "byteEnd": 3},
                "features": [{"$type": "app.bsky.richtext.facet#mention", "did": did}]}])
        };
        let gallery = put_record(
            &index,
            me,
            "social.grain.gallery",
            "g",
            json!({"title": "Mine"}),
        );
        let comment =
            |did, rkey, record| put_record(&index, did, "social.grain.comment", rkey, record);
        let mine = comment(me, "m", json!({"subject": gallery, "text": "mine"}));
        // The viewer's own doing notifies no one, nor does it Bob.
        assert!(told(&index, me, &mut at_me).is_empty());
        let notified = |uri: &str, reason: &str| {
            (
                Kind::Notification,
                Some(uri.to_string()),
                Some(reason.to_string()),
            )
        };
        let favorite = |did, rkey, subject: &str| {
            put_record(
                &index,
                did,
                "social.grain.favorite",
                rkey,
                json!({"subject": subject}),
            )
        };
        let expected = [
            (favorite(bob, "f1", &gallery), "gallery-favorite"),
            (favorite(bob, "f2", &mine), "comment-favorite"),
            (
                put_record(
                    &index,
                    bob,
                    "social.grain.graph.follow",
                    "fo",
                    json!({"subject": me}),
                ),
                "follow",
            ),
            (
                comment(bob, "c1", json!({"subject": gallery, "text": "hi"})),
                "gallery-comment",
            ),
            (
                comment(
                    bob,
                    "c2",
                    json!({"subject": gallery, "replyTo": mine, "text": "re"}),
                ),
                "reply",
            ),
            (
                put_record(
                    &index,
                    bob,
                    "social.grain.gallery",
                    "gm",
                    json!({"title": "@me", "description": "@me", "facets": mention(me)}),
                ),
                "gallery-mention",
            ),
        ];
        let expected: Vec<_> = expected.iter().map(|(u, r)| notified(u, r)).collect();
        assert_eq!(told(&index, me, &mut at_me), expected);
        // The same record held again is no news.
        let again = json!({"$type": "social.grain.favorite", "subject": gallery, "createdAt": "2026-06-01T00:00:00.000Z"});
        index
            .put(&format!("at://{bob}/social.grain.favorite/f1"), CID, &again)
            .unwrap();
        assert!(told(&index, me, &mut at_me).is_empty());
        assert!(told(&index, bob, &mut at_bob).is_empty());
        assert!(told(&index, carol, &mut at_carol).is_empty());
        // A muted account's doing is not logged, as it is not listed.
        index.writing(|db| {
            let sql = "INSERT INTO mute (did, subject, created_at) VALUES (?1, ?2, '')";
            db.execute(sql, [me, carol]).unwrap()
        });
        favorite(carol, "f3", &gallery);
        assert!(told(&index, me, &mut at_me).is_empty());
        // Seen, to the account alone.
        index.set_seen(me, "2026-06-02T00:00:00Z").unwrap();
        let seen = (Kind::NotificationsSeen, None, None);
        assert_eq!(told(&index, me, &mut at_me), [seen]);
        assert!(told(&index, bob, &mut at_bob).is_empty());
    }

    #[test]
    fn the_log_pages_and_says_where_it_lost_entries() {
        let index = Index::memory().unwrap();
        let a = "did:plc:a";
        for _ in 0..4 {
            index.set_seen(a, "2026-06-02T00:00:00Z").unwrap();
        }
        let revs = |log: &Log| log.entries.iter().map(|e| e.rev).collect::<Vec<_>>();
        assert_eq!(index.log(a, None, 100).unwrap().cursor, 4);
        let first = index.log(a, Some(0), 2).unwrap();
        assert_eq!((revs(&first), first.cursor), (vec![1, 2], 2));
        let rest = index.log(a, Some(2), 2).unwrap();
        assert_eq!((revs(&rest), rest.cursor), (vec![3, 4], 4));
        let none = index.log(a, Some(4), 2).unwrap();
        assert_eq!((revs(&none), none.cursor, none.gap), (vec![], 4, false));
        // Another's entries move one's cursor on, and are not one's own.
        let other = index.log("did:plc:b", Some(0), 100).unwrap();
        assert_eq!((revs(&other), other.cursor), (vec![], 4));

        // Entries older than it keeps go: a cursor before them, or past
        // the log, is told of a gap.
        let old = |upto: i64| {
            let sql = "UPDATE account_log SET at = '2000-01-01T00:00:00.000Z' WHERE rev <= ?1";
            index.writing(|db| db.execute(sql, [upto]).unwrap())
        };
        old(2);
        assert_eq!(index.prune_log().unwrap(), 2);
        assert!(index.log(a, Some(1), 100).unwrap().gap);
        assert!(!index.log(a, Some(2), 100).unwrap().gap);
        let past = index.log(a, Some(5), 100).unwrap();
        assert_eq!((past.gap, past.cursor), (true, 4));
        // All old, the newest is kept, so that its place is never used
        // again.
        old(4);
        assert_eq!(index.prune_log().unwrap(), 1);
        assert!(!index.log(a, Some(3), 100).unwrap().gap);
        assert!(index.log(a, Some(2), 100).unwrap().gap);
        index.set_seen(a, "2026-06-02T00:00:00Z").unwrap();
        assert_eq!(revs(&index.log(a, Some(4), 100).unwrap()), [5]);
    }

    #[tokio::test]
    async fn what_it_no_longer_keeps_goes_as_it_starts() {
        let index = Arc::new(Index::memory().unwrap());
        for _ in 0..2 {
            index.set_seen("did:plc:a", "2026-06-02T00:00:00Z").unwrap();
        }
        let sql = "UPDATE account_log SET at = '2000-01-01T00:00:00.000Z' WHERE rev <= 2";
        index.writing(|db| db.execute(sql, []).unwrap());
        start(index.clone());
        for _ in 0..100 {
            if index.log("did:plc:a", Some(0), 100).unwrap().gap {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("not pruned");
    }
}
