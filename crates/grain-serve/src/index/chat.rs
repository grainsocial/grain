//! Conversations as grain-serve last read them ([`crate::chat::sync`]),
//! the tables of V23 ([`super::schema`]): each conversation, the accounts
//! in it a row each, as its published member list names them, each
//! account's messages and its reactions to them (`chat_reaction`, V50), the
//! `!takedown` labels standing in it, and where
//! each repo in it was last read. A conversation is kept repo by repo as
//! each is read, hidden while its authority's PDS refuses Grain, and
//! forgotten whole. What an account read of one (`updateRead`) is kept
//! beside its row, what it left or muted (`chat_left`, `chat_muted`, V26)
//! and what an admin took down in one (`chat_takedown`, V24) apart from
//! them: nothing on the network says any of it again.
//!
//! Each change to what an account sees of a conversation is logged for it
//! too, as it is kept, in its account's log ([`super::log`],
//! `social.grain.getLog`): a message sent or unsent, the conversation
//! marked read, left or muted, who is in it, and what hides it or what is
//! in it (its labels, an admin's takedown, a block, an account taken down
//! or gone from its host, its authority's PDS refusing Grain, its
//! forgetting). An entry goes to each account the conversation showed to
//! before the change or shows to after it, by the rules its reads keep
//! ([`crate::chat::read::showing_sql`]), so that no one learns of one
//! that never showed to them; one read, left or muted to the account
//! alone.

use super::log::{Kind, put};
use super::{Index, PutError, refused};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::sync::LazyLock;

/// The collection of a message in a conversation.
pub const MESSAGE: &str = "social.grain.chat.message";

/// The collection of a reaction to a message in a conversation.
pub const REACTION: &str = "social.grain.chat.reaction";

/// An account in a conversation, and what it may there.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub did: String,
    pub read: bool,
    pub write: bool,
}

/// A conversation, as the index keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Convo {
    pub space: String,
    /// Who started it, the space's authority.
    pub authority: String,
    /// When Grain first held it.
    pub held_at: String,
    /// The authority's PDS it was last read at.
    pub host: Option<String>,
    /// Whether its member list was published when last read.
    pub published: bool,
    /// Since when its authority's PDS has refused Grain, if it does.
    pub refused_at: Option<String>,
    /// The accounts in it, its authority among them, by DID.
    pub members: Vec<Member>,
}

/// A message, as its author's repo in a conversation holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub rkey: String,
    pub cid: String,
    pub text: String,
    /// Its `facets`, as JSON.
    pub facets: Option<String>,
    /// Its `embed`, as JSON.
    pub embed: Option<String>,
    pub created_at: String,
}

/// What a read of a repo found of its messages.
#[derive(Debug, Clone, PartialEq)]
pub enum Messages {
    /// All of them, in place of all kept.
    Whole(Vec<Message>),
    /// Those changed since the read before, by key: each as it is now, or
    /// none for one deleted.
    Changed(Vec<(String, Option<Message>)>),
}

/// A reaction to a message, as its author's repo in a conversation holds
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaction {
    pub rkey: String,
    pub cid: String,
    /// The message it is to, by its URI.
    pub message: String,
    /// Its emoji.
    pub value: String,
}

/// What a read of a repo found of its reactions, as [`Messages`] of its
/// messages.
#[derive(Debug, Clone, PartialEq)]
pub enum Reactions {
    Whole(Vec<Reaction>),
    Changed(Vec<(String, Option<Reaction>)>),
}

/// Where a repo in a conversation was read to: its revision, and its set
/// hash there, where the read vouched for one.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoAt {
    pub rev: String,
    pub hash: Option<Vec<u8>>,
}

const SPACES_OF_SQL: &str = "SELECT space FROM chat_member WHERE did = ?1";
const SHARED_SQL: &str = "SELECT a.space FROM chat_member a
  JOIN chat_member b ON b.did = ?2 AND b.space = a.space WHERE a.did = ?1";
const BLOCK_SQL: &str = "SELECT did, subject FROM block WHERE uri = ?1";
const LABELS_SQL: &str = "SELECT subject FROM chat_label WHERE space = ?1 ORDER BY subject";
static SHOWING_SQL: LazyLock<String> = LazyLock::new(crate::chat::read::showing_sql);
static COUNTS_SQL: LazyLock<String> = LazyLock::new(crate::chat::read::counts_sql);

/// Logs `kind` in `space` to `did`.
fn tell(db: &Connection, did: &str, space: &str, kind: Kind) -> rusqlite::Result<()> {
    put(db, did, kind, Some(space), None, None, false)
}

/// The accounts `space` shows to, by DID.
fn showing(db: &Connection, space: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached(&SHOWING_SQL)?;
    let dids = stmt.query_map([space], |r| r.get(0))?;
    let mut dids = dids.collect::<rusqlite::Result<Vec<String>>>()?;
    dids.sort();
    Ok(dids)
}

/// Whether `author`'s message `rkey` in `space` is held and counts.
fn counts(db: &Connection, space: &str, author: &str, rkey: &str) -> rusqlite::Result<bool> {
    let found = db.query_row(&COUNTS_SQL, [space, author, rkey], |r| r.get(0));
    Ok(found.optional()?.unwrap_or(false))
}

/// Who each conversation `did` is in shows to, before a change to the
/// account (its takedown, its host's word on it), which hides or shows
/// it or its messages there.
pub(super) fn before_account(db: &Connection, did: &str) -> rusqlite::Result<Before> {
    let mut stmt = db.prepare_cached(SPACES_OF_SQL)?;
    let spaces = stmt.query_map([did], |r| r.get(0))?;
    Before::of(db, spaces.collect::<rusqlite::Result<_>>()?)
}

/// Who each conversation both `did` and `subject` are in shows to, before
/// `did` blocks `subject` or undoes it, which hides or shows it.
pub(super) fn before_block(db: &Connection, did: &str, subject: &str) -> rusqlite::Result<Before> {
    let mut stmt = db.prepare_cached(SHARED_SQL)?;
    let spaces = stmt.query_map([did, subject], |r| r.get(0))?;
    Before::of(db, spaces.collect::<rusqlite::Result<_>>()?)
}

/// [`before_block`] of the block at `uri`, as it is deleted, if the index
/// holds it.
pub(super) fn before_unblock(db: &Connection, uri: &str) -> rusqlite::Result<Option<Before>> {
    let found = db.query_row(BLOCK_SQL, [uri], |r| Ok((r.get(0)?, r.get(1)?)));
    let found: Option<(String, String)> = found.optional()?;
    found
        .map(|(did, subject)| before_block(db, &did, &subject))
        .transpose()
}

/// The accounts each of some conversations showed to before a change,
/// for the log to tell them of it, and those it shows to after.
pub(super) struct Before(Vec<(String, Vec<String>)>);

impl Before {
    /// Who each of `spaces` shows to now, before a change.
    pub(super) fn of(db: &Connection, spaces: Vec<String>) -> rusqlite::Result<Before> {
        let mut shown = Vec::with_capacity(spaces.len());
        for space in spaces {
            let to = showing(db, &space)?;
            shown.push((space, to));
        }
        Ok(Before(shown))
    }

    /// Each conversation, and the accounts it showed to before the change
    /// or shows to after it; only those whose accounts changed where
    /// `changed`.
    fn after(self, db: &Connection, changed: bool) -> rusqlite::Result<Vec<(String, Vec<String>)>> {
        let mut told = Vec::with_capacity(self.0.len());
        for (space, mut to) in self.0 {
            let now = showing(db, &space)?;
            if changed && now == to {
                continue;
            }
            for did in now {
                if !to.contains(&did) {
                    to.push(did);
                }
            }
            told.push((space, to));
        }
        Ok(told)
    }

    /// Logs `kind` in each conversation to the accounts it showed to before
    /// the change or shows to after it: in each where `always`, else only
    /// in those whose accounts changed.
    pub(super) fn log(self, db: &Connection, kind: Kind, always: bool) -> rusqlite::Result<()> {
        for (space, to) in self.after(db, !always)? {
            for did in &to {
                tell(db, did, &space, kind)?;
            }
        }
        Ok(())
    }
}

/// The URI of `author`'s message `rkey` in `space`.
pub fn message_uri(space: &str, author: &str, rkey: &str) -> String {
    format!("{space}/{author}/{MESSAGE}/{rkey}")
}

/// The URI of `author`'s reaction `rkey` in `space`.
pub fn reaction_uri(space: &str, author: &str, rkey: &str) -> String {
    format!("{space}/{author}/{REACTION}/{rkey}")
}

/// A reaction kept: one held already, unchanged, is left as it is, and one
/// changed keeps when it was first held.
const REACT_SQL: &str = "INSERT INTO chat_reaction
    (space, author, rkey, cid, message, value, held_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
  ON CONFLICT (space, author, rkey) DO UPDATE SET cid = excluded.cid,
    message = excluded.message, value = excluded.value WHERE cid <> excluded.cid";
const UNREACT_SQL: &str =
    "DELETE FROM chat_reaction WHERE space = ?1 AND author = ?2 AND rkey = ?3";
const REACTED_SQL: &str = "SELECT rkey FROM chat_reaction WHERE space = ?1 AND author = ?2";

/// When a conversation was last active: its newest message's sending,
/// else when it was first held.
const LAST_SQL: &str = "UPDATE chat_member SET last_at = coalesce(
    (SELECT sent_at FROM chat_message WHERE space = ?1 ORDER BY sent_at DESC LIMIT 1),
    (SELECT held_at FROM chat_convo WHERE space = ?1))
  WHERE space = ?1";

/// A message kept: one held already keeps when it was first held, and is
/// sent at the earlier of that and when it says it was made.
const PUT_SQL: &str = "INSERT INTO chat_message
    (space, author, rkey, cid, text, facets, embed, created_at, held_at, sent_at)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
    min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', ?8), ?9), ?9))
  ON CONFLICT (space, author, rkey) DO UPDATE SET cid = excluded.cid, text = excluded.text,
    facets = excluded.facets, embed = excluded.embed, created_at = excluded.created_at,
    sent_at = min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', excluded.created_at),
      chat_message.held_at), chat_message.held_at)";

const CONVO_SQL: &str =
    "SELECT authority, held_at, host, published, refused_at FROM chat_convo WHERE space = ?1";
const HELD_SQL: &str =
    "SELECT cid FROM chat_message WHERE space = ?1 AND author = ?2 AND rkey = ?3";
const KEYS_SQL: &str = "SELECT rkey FROM chat_message WHERE space = ?1 AND author = ?2";
const DROP_SQL: &str = "DELETE FROM chat_message WHERE space = ?1 AND author = ?2 AND rkey = ?3";
const MEMBERS_SQL: &str = "SELECT did, read, write FROM chat_member WHERE space = ?1 ORDER BY did";
const MEMBER_SQL: &str = "INSERT INTO chat_member (did, space, read, write, last_at)
  VALUES (?1, ?2, ?3, ?4, '')
  ON CONFLICT (did, space) DO UPDATE SET read = excluded.read, write = excluded.write";
const LEAVE_SQL: &str = "DELETE FROM chat_member WHERE did = ?1 AND space = ?2";
const REPO_SQL: &str = "SELECT rev, hash FROM chat_repo WHERE space = ?1 AND repo = ?2";
const READ_SQL: &str = "UPDATE chat_member SET read_at = ?3 WHERE did = ?1 AND space = ?2";
/// `?1`'s read of `?2` advanced to at least `?3`, as writing there does.
const WROTE_SQL: &str =
    "UPDATE chat_member SET read_at = max(read_at, ?3) WHERE did = ?1 AND space = ?2";
const ANEW_SQL: &str = "SELECT space FROM chat_convo INDEXED BY chat_convo_anew WHERE anew = 1";
const MOVED_SQL: &str = "UPDATE chat_convo SET anew = 1 WHERE authority = ?1";
/// What an admin took down in a conversation, or put back.
const TAKE_DOWN_SQL: &str =
    "INSERT OR IGNORE INTO chat_takedown (space, subject, taken_by, taken_at)
  VALUES (?1, ?2, ?3, ?4)";
const PUT_BACK_SQL: &str = "DELETE FROM chat_takedown WHERE space = ?1 AND subject = ?2";
/// `?1` left `?2` at `?3`, whenever it left it before.
const LEFT_SQL: &str = "INSERT INTO chat_left (did, space, left_at) VALUES (?1, ?2, ?3)
  ON CONFLICT (did, space) DO UPDATE SET left_at = excluded.left_at";
const MUTE_SQL: &str =
    "INSERT OR IGNORE INTO chat_muted (did, space, muted_at) VALUES (?1, ?2, ?3)";
const UNMUTE_SQL: &str = "DELETE FROM chat_muted WHERE did = ?1 AND space = ?2";
const FORGET_LEFT_SQL: &str = "DELETE FROM chat_left WHERE did = ?1 AND space = ?2";
/// A message held, and those sent just before and after it, as a report
/// keeps them.
const AT_SQL: &str = "SELECT author, rkey, cid, text, facets, embed, sent_at FROM chat_message
  WHERE space = ?1 AND author = ?2 AND rkey = ?3";
const BEFORE_SQL: &str = "SELECT author, rkey, cid, text, facets, embed, sent_at FROM chat_message
  WHERE space = ?1 AND (sent_at, author, rkey) < (?2, ?3, ?4)
  ORDER BY sent_at DESC, author DESC, rkey DESC LIMIT ?5";
const AFTER_SQL: &str = "SELECT author, rkey, cid, text, facets, embed, sent_at FROM chat_message
  WHERE space = ?1 AND (sent_at, author, rkey) > (?2, ?3, ?4)
  ORDER BY sent_at, author, rkey LIMIT ?5";

/// A message as the index holds it, its author's and when it was sent
/// among them.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub author: String,
    pub rkey: String,
    pub cid: String,
    pub text: String,
    /// Its `facets`, as JSON.
    pub facets: Option<String>,
    /// Its `embed`, as JSON.
    pub embed: Option<String>,
    pub sent_at: String,
}

fn held(r: &rusqlite::Row) -> rusqlite::Result<Held> {
    Ok(Held {
        author: r.get(0)?,
        rkey: r.get(1)?,
        cid: r.get(2)?,
        text: r.get(3)?,
        facets: r.get(4)?,
        embed: r.get(5)?,
        sent_at: r.get(6)?,
    })
}

impl Index {
    /// The message `value` says, `rkey` of `cid`: refused unless it is a
    /// `social.grain.chat.message` that fits its lexicon.
    pub fn chat_message(&self, rkey: &str, cid: &str, value: &Value) -> Result<Message, PutError> {
        if value.get("$type").is_some_and(|t| t != MESSAGE) {
            return Err(refused("$type", format!("must be {MESSAGE}")));
        }
        let checked = self.lexicons.validate_record(MESSAGE, value);
        checked.map_err(PutError::Refused)?;
        Ok(Message {
            rkey: rkey.to_string(),
            cid: cid.to_string(),
            text: value["text"].as_str().unwrap_or_default().to_string(),
            facets: value.get("facets").map(Value::to_string),
            embed: value.get("embed").map(Value::to_string),
            created_at: value["createdAt"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// The reaction `value` says, `rkey` of `cid` in `space`: refused unless
    /// it is a `social.grain.chat.reaction` that fits its lexicon, to a
    /// message in `space`.
    pub fn chat_reaction(
        &self,
        space: &str,
        rkey: &str,
        cid: &str,
        value: &Value,
    ) -> Result<Reaction, PutError> {
        if value.get("$type").is_some_and(|t| t != REACTION) {
            return Err(refused("$type", format!("must be {REACTION}")));
        }
        let checked = self.lexicons.validate_record(REACTION, value);
        checked.map_err(PutError::Refused)?;
        let to = value["message"].as_str().unwrap_or_default();
        let to = atproto::space::SpaceRecordUri::parse(to).ok();
        let to = to.filter(|m| m.space.to_string() == space && m.collection == MESSAGE);
        let to = to.ok_or_else(|| refused("message", "must be a message in its conversation"))?;
        Ok(Reaction {
            rkey: rkey.to_string(),
            cid: cid.to_string(),
            message: message_uri(space, &to.author, &to.rkey),
            value: value["value"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Keeps the conversation `space`, started by `authority`, as read now
    /// at `host`, its authority's PDS: no longer refused; one new to the
    /// index held from now; read anew, every repo from its start, where
    /// its host moved. Where its member list is `published`, its accounts
    /// are `members` (its authority among them), one no longer named taken
    /// out; where not, those last read stay, and it shows to no one. Each
    /// account is tracked, for its host's word on it ([`Index::track`]).
    /// Whether the index did not hold it. Logged, to those it shows to,
    /// as its members where it is new or they changed, else as hidden or
    /// shown where who it shows to changed.
    pub fn keep_convo(
        &self,
        space: &str,
        authority: &str,
        host: &str,
        published: bool,
        members: &[Member],
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        let before = Before::of(&tx, vec![space.to_string()])?;
        let had = members_of(&tx, space)?;
        let new = tx.execute(
            "INSERT OR IGNORE INTO chat_convo (space, authority, held_at) VALUES (?1, ?2, ?3)",
            params![space, authority, now],
        )? == 1;
        let moved = "SELECT host IS NOT NULL AND host <> ?2 FROM chat_convo WHERE space = ?1";
        if tx.query_row(moved, [space, host], |r| r.get::<_, bool>(0))? {
            tx.execute("DELETE FROM chat_repo WHERE space = ?1", [space])?;
        }
        tx.execute(
            "UPDATE chat_convo SET host = ?2, anew = 0, published = ?3, refused_at = NULL WHERE space = ?1",
            params![space, host, published],
        )?;
        if published {
            for gone in dids(&tx, space)?
                .iter()
                .filter(|d| !members.iter().any(|m| m.did == **d))
            {
                tx.execute(LEAVE_SQL, [gone, space])?;
            }
            for m in members {
                tx.execute(MEMBER_SQL, params![m.did, space, m.read, m.write])?;
            }
        }
        tx.execute(LAST_SQL, [space])?;
        match new || members_of(&tx, space)? != had {
            true => before.log(&tx, Kind::Members, true)?,
            false => before.log(&tx, Kind::Hidden, false)?,
        }
        tx.commit()?;
        drop(db);
        for m in members {
            self.track(&m.did)?;
        }
        Ok(new)
    }

    /// The conversation `space`, if the index holds it.
    pub fn chat_convo(&self, space: &str) -> rusqlite::Result<Option<Convo>> {
        let db = self.db.lock().unwrap();
        let found = db.query_row(CONVO_SQL, [space], |r| {
            Ok(Convo {
                space: space.to_string(),
                authority: r.get(0)?,
                held_at: r.get(1)?,
                host: r.get(2)?,
                published: r.get(3)?,
                refused_at: r.get(4)?,
                members: Vec::new(),
            })
        });
        let Some(mut convo) = found.optional()? else {
            return Ok(None);
        };
        convo.members = members_of(&db, space)?;
        Ok(Some(convo))
    }

    /// Every conversation the index holds, by its space.
    pub fn chat_spaces(&self) -> rusqlite::Result<Vec<String>> {
        let sql = "SELECT space FROM chat_convo -- scans: chat_convo, as the hourly read of every conversation lists them";
        self.spaces(sql, [])
    }

    /// The conversations to read anew, their authority having moved since
    /// they were read ([`Index::chat_authority_moved`]).
    pub fn chat_spaces_anew(&self) -> rusqlite::Result<Vec<String>> {
        self.spaces(ANEW_SQL, [])
    }

    fn spaces(&self, sql: &str, p: impl rusqlite::Params) -> rusqlite::Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(sql)?;
        let spaces = stmt.query_map(p, |r| r.get(0))?;
        spaces.collect()
    }

    /// Says that `did`'s identity changed, as a Jetstream `#identity` event
    /// does: each conversation it started is read anew, as its PDS may be
    /// another ([`crate::chat::sync`]). How many.
    pub fn chat_authority_moved(&self, did: &str) -> rusqlite::Result<usize> {
        self.db.lock().unwrap().execute(MOVED_SQL, [did])
    }

    /// Says that the authority's PDS refused Grain the conversation
    /// `space`: it shows and pushes no more, from the first refusal on.
    /// Since when it has been refused; none if the index does not hold it.
    pub fn refuse_convo(&self, space: &str) -> rusqlite::Result<Option<String>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = Before::of(&tx, vec![space.to_string()])?;
        tx.execute(
            "UPDATE chat_convo SET refused_at = coalesce(refused_at, ?2) WHERE space = ?1",
            [space, &grain::keys::now_iso()],
        )?;
        before.log(&tx, Kind::Hidden, false)?;
        let sql = "SELECT refused_at FROM chat_convo WHERE space = ?1";
        let since = tx.query_row(sql, [space], |r| r.get(0)).optional()?;
        tx.commit()?;
        Ok(since)
    }

    /// Forgets the conversation `space` and everything kept of it.
    pub fn forget_convo(&self, space: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = Before::of(&tx, vec![space.to_string()])?;
        for gone in dids(&tx, space)? {
            tx.execute(LEAVE_SQL, [&gone, space])?;
            tx.execute(FORGET_LEFT_SQL, [&gone, space])?;
            tx.execute(UNMUTE_SQL, [&gone, space])?;
        }
        tx.execute("DELETE FROM chat_message WHERE space = ?1", [space])?;
        tx.execute("DELETE FROM chat_reaction WHERE space = ?1", [space])?;
        tx.execute("DELETE FROM chat_repo WHERE space = ?1", [space])?;
        tx.execute("DELETE FROM chat_label WHERE space = ?1", [space])?;
        let held = tx.execute("DELETE FROM chat_convo WHERE space = ?1", [space])? == 1;
        before.log(&tx, Kind::Hidden, false)?;
        tx.commit()?;
        Ok(held)
    }

    /// Keeps `subjects` as what the `!takedown` labels of `space`'s
    /// authority there hide, in place of those kept: logged as hidden or
    /// shown where they changed.
    pub fn keep_chat_labels(&self, space: &str, subjects: &[String]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = Before::of(&tx, vec![space.to_string()])?;
        let had = labels_of(&tx, space)?;
        tx.execute("DELETE FROM chat_label WHERE space = ?1", [space])?;
        for subject in subjects {
            tx.execute(
                "INSERT OR IGNORE INTO chat_label (space, subject) VALUES (?1, ?2)",
                [space, subject],
            )?;
        }
        if labels_of(&tx, space)? != had {
            before.log(&tx, Kind::Hidden, true)?;
        }
        tx.commit()
    }

    /// Takes `subject` in the conversation `space` down, by the admin
    /// `by`'s word, or puts it back (`applied` false): a message by its
    /// URI, an account's messages there by its DID, or the conversation
    /// by its space. Whether that changed what was kept: logged as hidden
    /// or shown where it did.
    pub fn take_down_in_convo(
        &self,
        space: &str,
        subject: &str,
        by: &str,
        applied: bool,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let before = Before::of(&tx, vec![space.to_string()])?;
        let changed = match applied {
            true => tx.execute(
                TAKE_DOWN_SQL,
                params![space, subject, by, grain::keys::now_iso()],
            )?,
            false => tx.execute(PUT_BACK_SQL, [space, subject])?,
        } == 1;
        if changed {
            before.log(&tx, Kind::Hidden, true)?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// `author`'s message `rkey` in `space`, if the index holds it, with
    /// as many as `around` of the messages sent before it and after it
    /// there, shown or not: the oldest first.
    pub fn chat_around(
        &self,
        space: &str,
        author: &str,
        rkey: &str,
        around: usize,
    ) -> rusqlite::Result<Option<Vec<Held>>> {
        let db = self.db.lock().unwrap();
        let found = db
            .query_row(AT_SQL, [space, author, rkey], held)
            .optional()?;
        let Some(at) = found else {
            return Ok(None);
        };
        let near = |sql: &str| -> rusqlite::Result<Vec<Held>> {
            let mut stmt = db.prepare_cached(sql)?;
            let at = params![space, at.sent_at, author, rkey, around as i64];
            let rows = stmt.query_map(at, held)?;
            rows.collect()
        };
        let mut all = near(BEFORE_SQL)?;
        all.reverse();
        all.push(at.clone());
        all.extend(near(AFTER_SQL)?);
        Ok(Some(all))
    }

    /// Where `repo`'s repo in `space` was last read to, if it was.
    pub fn chat_repo(&self, space: &str, repo: &str) -> rusqlite::Result<Option<RepoAt>> {
        let db = self.db.lock().unwrap();
        let found = db.query_row(REPO_SQL, [space, repo], |r| {
            Ok(RepoAt {
                rev: r.get(0)?,
                hash: r.get(1)?,
            })
        });
        found.optional()
    }

    /// Keeps what a read of `author`'s repo in `space` found of their
    /// `messages`, read to `at` (none to read it whole next time), at
    /// once: a message new to the index marks the conversation read by
    /// its author up to it, as writing in it answers what came before. The
    /// URIs of the messages new to the index, each told to push
    /// ([`Index::to_push`]). A message that counts, sent, changed or
    /// unsent, is logged to those the conversation shows to.
    pub fn keep_chat_repo(
        &self,
        space: &str,
        author: &str,
        at: Option<&RepoAt>,
        messages: Messages,
    ) -> rusqlite::Result<Vec<String>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        let before = Before::of(&tx, vec![space.to_string()])?;
        let (mut sent, mut unsent) = (false, false);
        let changed = match messages {
            Messages::Changed(changed) => changed,
            Messages::Whole(all) => {
                let keys: Vec<String> = {
                    let mut stmt = tx.prepare_cached(KEYS_SQL)?;
                    let keys = stmt.query_map([space, author], |r| r.get(0))?;
                    keys.collect::<rusqlite::Result<_>>()?
                };
                let gone = keys
                    .into_iter()
                    .filter(|k| !all.iter().any(|m| m.rkey == *k));
                let gone: Vec<(String, Option<Message>)> = gone.map(|k| (k, None)).collect();
                let kept = all.into_iter().map(|m| (m.rkey.clone(), Some(m)));
                gone.into_iter().chain(kept).collect()
            }
        };
        let mut created = Vec::new();
        for (rkey, message) in changed {
            let held: Option<String> = tx
                .query_row(HELD_SQL, [space, author, &rkey], |r| r.get(0))
                .optional()?;
            match message {
                None => {
                    unsent |= held.is_some() && counts(&tx, space, author, &rkey)?;
                    tx.execute(DROP_SQL, [space, author, &rkey])?;
                }
                Some(m) if held.as_deref() == Some(m.cid.as_str()) => {}
                Some(m) => {
                    tx.execute(
                        PUT_SQL,
                        params![
                            space,
                            author,
                            m.rkey,
                            m.cid,
                            m.text,
                            m.facets,
                            m.embed,
                            m.created_at,
                            now
                        ],
                    )?;
                    sent |= counts(&tx, space, author, &rkey)?;
                    if held.is_none() {
                        created.push(message_uri(space, author, &rkey));
                    }
                }
            }
        }
        match at {
            Some(at) => tx.execute(
                "INSERT INTO chat_repo (space, repo, rev, hash) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (space, repo) DO UPDATE SET rev = excluded.rev, hash = excluded.hash",
                params![space, author, at.rev, at.hash],
            )?,
            None => tx.execute(
                "DELETE FROM chat_repo WHERE space = ?1 AND repo = ?2",
                [space, author],
            )?,
        };
        if !created.is_empty() {
            tx.execute(WROTE_SQL, params![author, space, now])?;
        }
        tx.execute(LAST_SQL, [space])?;
        if sent || unsent {
            for (space, to) in before.after(&tx, false)? {
                for did in &to {
                    for (was, deleted) in [(sent, false), (unsent, true)] {
                        if was {
                            let by = Some(author);
                            put(&tx, did, Kind::Message, Some(&space), by, None, deleted)?;
                        }
                    }
                }
            }
        }
        tx.commit()?;
        drop(db);
        created.iter().for_each(|uri| self.to_push(uri));
        Ok(created)
    }

    /// Keeps what a read of `author`'s repo in `space` found of their
    /// `reactions`, before [`Index::keep_chat_repo`] keeps where it read to,
    /// so that a read cut short between them is made again. Whether any
    /// changed, which is logged to those the conversation shows to. One
    /// marks nothing read, counts as nothing unread and pushes nothing.
    pub fn keep_chat_reactions(
        &self,
        space: &str,
        author: &str,
        reactions: Reactions,
    ) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        let changed = match reactions {
            Reactions::Changed(changed) => changed,
            Reactions::Whole(all) => {
                let keys: Vec<String> = {
                    let mut stmt = tx.prepare_cached(REACTED_SQL)?;
                    let keys = stmt.query_map([space, author], |r| r.get(0))?;
                    keys.collect::<rusqlite::Result<_>>()?
                };
                let gone = keys
                    .into_iter()
                    .filter(|k| !all.iter().any(|r| r.rkey == *k));
                let gone: Vec<(String, Option<Reaction>)> = gone.map(|k| (k, None)).collect();
                let kept = all.into_iter().map(|r| (r.rkey.clone(), Some(r)));
                gone.into_iter().chain(kept).collect()
            }
        };
        let mut rows = 0;
        for (rkey, reaction) in changed {
            rows += match reaction {
                None => tx.execute(UNREACT_SQL, [space, author, &rkey])?,
                Some(r) => tx.execute(
                    REACT_SQL,
                    params![space, author, rkey, r.cid, r.message, r.value, now],
                )?,
            };
        }
        if rows > 0 {
            Before::of(&tx, vec![space.to_string()])?.log(&tx, Kind::Reaction, true)?;
        }
        tx.commit()?;
        Ok(rows > 0)
    }

    /// Marks `space` read by `did`, one of its accounts, up to now, and
    /// logs it to them: whether it is one of them.
    pub fn mark_read(&self, did: &str, space: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let marked = tx.execute(READ_SQL, params![did, space, grain::keys::now_iso()])? == 1;
        if marked {
            tell(&tx, did, space, Kind::Read)?;
        }
        tx.commit()?;
        Ok(marked)
    }

    /// `did`, one of `space`'s accounts, leaves it now (`leaveConvo`), for
    /// itself alone: marked read up to now, and left out of what it lists,
    /// counts and reads there until a message the index holds after
    /// ([`crate::chat::read`]). Whether it is one of them. Logged to it
    /// alone, for its other clients.
    pub fn leave_convo(&self, did: &str, space: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        if tx.execute(READ_SQL, params![did, space, now])? == 0 {
            return Ok(false);
        }
        tx.execute(LEFT_SQL, params![did, space, now])?;
        tell(&tx, did, space, Kind::LeftConvo)?;
        tx.commit()?;
        Ok(true)
    }

    /// `did` mutes `space` (`muteConvo`), or unmutes it (`muted` false),
    /// for itself alone: whether that changed what was kept, which is
    /// logged to it alone, for its other clients.
    pub fn mute_convo(&self, did: &str, space: &str, muted: bool) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let (changed, kind) = match muted {
            true => {
                let at = grain::keys::now_iso();
                (
                    tx.execute(MUTE_SQL, params![did, space, at])?,
                    Kind::MutedConvo,
                )
            }
            false => (tx.execute(UNMUTE_SQL, [did, space])?, Kind::UnmutedConvo),
        };
        let changed = changed == 1;
        if changed {
            tell(&tx, did, space, kind)?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

/// The accounts in `space`, by DID.
fn dids(db: &Connection, space: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached("SELECT did FROM chat_member WHERE space = ?1")?;
    let dids = stmt.query_map([space], |r| r.get(0))?;
    dids.collect()
}

/// The accounts in `space`, and what each may there, by DID.
fn members_of(db: &Connection, space: &str) -> rusqlite::Result<Vec<Member>> {
    let mut stmt = db.prepare_cached(MEMBERS_SQL)?;
    let members = stmt.query_map([space], |r| {
        Ok(Member {
            did: r.get(0)?,
            read: r.get(1)?,
            write: r.get(2)?,
        })
    })?;
    members.collect()
}

/// What the `!takedown` labels standing in `space` hide.
fn labels_of(db: &Connection, space: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.prepare_cached(LABELS_SQL)?;
    let subjects = stmt.query_map([space], |r| r.get(0))?;
    subjects.collect()
}

/// The statements the index runs of conversations, for the plans' test.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    [
        LAST_SQL,
        PUT_SQL,
        REACT_SQL,
        UNREACT_SQL,
        REACTED_SQL,
        CONVO_SQL,
        HELD_SQL,
        KEYS_SQL,
        DROP_SQL,
        MEMBERS_SQL,
        MEMBER_SQL,
        LEAVE_SQL,
        REPO_SQL,
        READ_SQL,
        WROTE_SQL,
        LEFT_SQL,
        MUTE_SQL,
        UNMUTE_SQL,
        FORGET_LEFT_SQL,
        ANEW_SQL,
        MOVED_SQL,
        TAKE_DOWN_SQL,
        PUT_BACK_SQL,
        AT_SQL,
        BEFORE_SQL,
        AFTER_SQL,
        "SELECT did FROM chat_member WHERE space = ?1",
        "SELECT host IS NOT NULL AND host <> ?2 FROM chat_convo WHERE space = ?1",
        "UPDATE chat_convo SET refused_at = coalesce(refused_at, ?2) WHERE space = ?1",
        "DELETE FROM chat_message WHERE space = ?1",
        "DELETE FROM chat_reaction WHERE space = ?1",
        "DELETE FROM chat_repo WHERE space = ?1",
        "DELETE FROM chat_label WHERE space = ?1",
        SPACES_OF_SQL,
        SHARED_SQL,
        BLOCK_SQL,
        LABELS_SQL,
        SHOWING_SQL.as_str(),
        COUNTS_SQL.as_str(),
    ]
    .map(str::to_string)
    .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SPACE: &str = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a";

    fn message(index: &Index, rkey: &str, text: &str, at: &str) -> Message {
        let value = json!({"$type": MESSAGE, "text": text, "createdAt": at});
        index
            .chat_message(rkey, &format!("cid-{text}"), &value)
            .unwrap()
    }

    fn member(did: &str) -> Member {
        Member {
            did: did.into(),
            read: true,
            write: true,
        }
    }

    fn sent(index: &Index) -> Vec<(String, String)> {
        index.read(|db| {
            let sql =
                "SELECT rkey, sent_at FROM chat_message WHERE space = ?1 ORDER BY sent_at, rkey";
            let mut stmt = db.prepare(sql).unwrap();
            let rows = stmt
                .query_map([SPACE], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            rows.map(Result::unwrap).collect()
        })
    }

    #[test]
    fn a_conversation_is_kept_member_by_member_and_forgotten_whole() {
        let index = Index::memory().unwrap();
        let (a, b, c) = ("did:plc:a", "did:plc:b", "did:plc:c");
        let host = "https://pds.test";
        assert!(
            index
                .keep_convo(SPACE, a, host, true, &[member(a), member(b)])
                .unwrap()
        );
        assert!(
            !index
                .keep_convo(SPACE, a, host, true, &[member(a), member(b)])
                .unwrap()
        );
        assert!(index.tracks(b), "its accounts are tracked");
        let convo = index.chat_convo(SPACE).unwrap().unwrap();
        assert_eq!(convo.members, [member(a), member(b)]);
        assert!(convo.published && convo.refused_at.is_none());
        assert_eq!(convo.host.as_deref(), Some(host));
        assert_eq!(index.chat_spaces().unwrap(), [SPACE]);
        // A third account is a row more; one gone, a row less; a list not
        // published leaves those last read.
        index
            .keep_convo(SPACE, a, host, true, &[member(a), member(c)])
            .unwrap();
        let members = index.chat_convo(SPACE).unwrap().unwrap().members;
        assert_eq!(members, [member(a), member(c)]);
        index.keep_convo(SPACE, a, host, false, &[]).unwrap();
        let convo = index.chat_convo(SPACE).unwrap().unwrap();
        assert!(!convo.published);
        assert_eq!(convo.members, [member(a), member(c)]);
        // A message is sent no later than it was first held; one that
        // says no time it reads as is sent when held.
        let early = message(&index, "1", "hi", "2026-01-01T00:00:00Z");
        let ahead = message(&index, "2", "later", "2999-01-01T00:00:00Z");
        let odd = message(&index, "3", "odd", "2026-01-01T00:00:00+01:00");
        let at = RepoAt {
            rev: "3l2fhtq5xwk2b".into(),
            hash: Some(vec![1, 2]),
        };
        let whole = Messages::Whole(vec![early, ahead.clone(), odd]);
        let made = index.keep_chat_repo(SPACE, a, Some(&at), whole).unwrap();
        assert_eq!(made.len(), 3);
        assert_eq!(made[0], format!("{SPACE}/{a}/{MESSAGE}/1"));
        let order = sent(&index);
        assert_eq!(order[0], ("3".into(), "2025-12-31T23:00:00.000Z".into()));
        assert_eq!(order[1].0, "1");
        assert!(order[2].1.as_str() < "2999", "{order:?}");
        assert_eq!(index.chat_repo(SPACE, a).unwrap(), Some(at.clone()));
        // Read again: the same are new to no one, a change is kept, and
        // one gone from a whole read goes.
        let edited = message(&index, "2", "edited", "2999-01-01T00:00:00Z");
        let changed = Messages::Changed(vec![("2".into(), Some(edited)), ("1".into(), None)]);
        assert!(
            index
                .keep_chat_repo(SPACE, a, Some(&at), changed)
                .unwrap()
                .is_empty()
        );
        let rows: Vec<String> = sent(&index).into_iter().map(|(k, _)| k).collect();
        assert_eq!(rows, ["3", "2"]);
        let whole = Messages::Whole(vec![ahead]);
        assert!(
            index
                .keep_chat_repo(SPACE, a, None, whole)
                .unwrap()
                .is_empty()
        );
        assert_eq!(sent(&index).len(), 1);
        assert_eq!(index.chat_repo(SPACE, a).unwrap(), None);
        // Its authority moved: read anew, every repo from its start.
        index
            .keep_chat_repo(SPACE, a, Some(&at), Messages::Changed(vec![]))
            .unwrap();
        assert_eq!(index.chat_authority_moved(a).unwrap(), 1);
        assert_eq!(index.chat_spaces_anew().unwrap(), [SPACE]);
        index
            .keep_convo(SPACE, a, "https://elsewhere.test", true, &[member(a)])
            .unwrap();
        assert_eq!(index.chat_repo(SPACE, a).unwrap(), None);
        assert!(index.chat_spaces_anew().unwrap().is_empty());
        // Refused, since the first refusal.
        let since = index.refuse_convo(SPACE).unwrap().unwrap();
        assert_eq!(index.refuse_convo(SPACE).unwrap(), Some(since));
        assert_eq!(
            index.refuse_convo("at:space/did:plc:z/x.y.z/1").unwrap(),
            None
        );
        index
            .keep_chat_labels(SPACE, &[b.to_string(), b.to_string()])
            .unwrap();
        assert!(index.mark_read(a, SPACE).unwrap());
        assert!(!index.mark_read(b, SPACE).unwrap(), "no longer in it");
        assert!(index.forget_convo(SPACE).unwrap());
        assert!(!index.forget_convo(SPACE).unwrap());
        assert_eq!(index.chat_convo(SPACE).unwrap(), None);
        assert!(sent(&index).is_empty());
    }

    #[test]
    fn a_message_that_does_not_fit_is_refused() {
        let index = Index::memory().unwrap();
        let other = json!({"$type": "social.grain.comment", "text": "x", "createdAt": "2026-01-01T00:00:00Z"});
        assert!(index.chat_message("1", "c", &other).is_err());
        let long = json!({"text": "x".repeat(10_001), "createdAt": "2026-01-01T00:00:00Z"});
        assert!(index.chat_message("1", "c", &long).is_err());
        let embed = json!({"$type": "social.grain.chat.message#gallery", "gallery": {"uri": "at://did:plc:a/social.grain.gallery/1", "cid": "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"}});
        let shared = json!({"text": "", "embed": embed, "createdAt": "2026-01-01T00:00:00Z"});
        let kept = index.chat_message("1", "c", &shared).unwrap();
        assert_eq!(kept.embed.as_deref(), Some(embed.to_string().as_str()));
        assert_eq!(kept.facets, None);
        let link = json!([{"index": {"byteStart": 0, "byteEnd": 20}, "features": [{"$type": "app.bsky.richtext.facet#link", "uri": "https://grain.social"}]}]);
        let linked = json!({"text": "https://grain.social", "facets": link, "createdAt": "2026-01-01T00:00:00Z"});
        let kept = index.chat_message("1", "c", &linked).unwrap();
        assert_eq!(kept.facets.as_deref(), Some(link.to_string().as_str()));
        let broken =
            json!({"text": "x", "facets": [{"features": []}], "createdAt": "2026-01-01T00:00:00Z"});
        assert!(index.chat_message("1", "c", &broken).is_err());
    }

    #[test]
    fn reactions_are_kept_as_each_read_finds_them() {
        let index = Index::memory().unwrap();
        let (a, b) = ("did:plc:a", "did:plc:b");
        let both = [member(a), member(b)];
        index
            .keep_convo(SPACE, a, "https://pds.test", true, &both)
            .unwrap();
        let hi = message_uri(SPACE, a, "1");
        let to = |message: &str, value: &str| json!({"$type": REACTION, "message": message, "value": value, "createdAt": "2026-01-01T00:00:00Z"});
        let read = |record: &Value| index.chat_reaction(SPACE, "r", "c", record);
        // One emoji, to a message in this conversation.
        let heart = read(&to(&hi, "❤️")).unwrap();
        assert_eq!(
            (heart.message.as_str(), heart.value.as_str()),
            (hi.as_str(), "❤️")
        );
        let elsewhere = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2z";
        let mut other = to(&hi, "❤️");
        other["$type"] = MESSAGE.into();
        for wrong in [
            to(&hi, "❤️❤️"),
            to(&hi, ""),
            to(&message_uri(elsewhere, a, "1"), "❤️"),
            to(&reaction_uri(SPACE, a, "1"), "❤️"),
            to("hi", "❤️"),
            other,
        ] {
            assert!(read(&wrong).is_err(), "{wrong}");
        }
        let held = || -> Vec<String> {
            index.read(|db| {
                let mut stmt = db.prepare(REACTED_SQL).unwrap();
                let rows = stmt.query_map([SPACE, b], |r| r.get(0)).unwrap();
                rows.map(Result::unwrap).collect()
            })
        };
        let mut at_a = index.log(a, None, 100).unwrap().cursor;
        let keep = |reactions| index.keep_chat_reactions(SPACE, b, reactions).unwrap();
        // Read whole twice, it changes once, and is logged once.
        assert!(keep(Reactions::Whole(vec![heart.clone()])));
        assert!(!keep(Reactions::Whole(vec![heart.clone()])));
        assert_eq!(held(), ["r"]);
        assert_eq!(told(&index, a, &mut at_a), [(Kind::Reaction, None, false)]);
        // One gone from a whole read goes, as does one deleted since.
        assert!(keep(Reactions::Whole(vec![])));
        assert!(held().is_empty());
        assert!(keep(Reactions::Changed(vec![(
            "r".into(),
            Some(heart.clone())
        )])));
        assert!(keep(Reactions::Changed(vec![("r".into(), None)])));
        assert!(!keep(Reactions::Changed(vec![("r".into(), None)])));
        assert!(held().is_empty());
        // Forgotten with its conversation.
        assert!(keep(Reactions::Whole(vec![heart])));
        assert!(index.forget_convo(SPACE).unwrap());
        assert!(held().is_empty());
    }

    /// What `did`'s log holds past `cursor`, each entry's kind, author and
    /// whether it unsent, `cursor` moved past them.
    fn told(index: &Index, did: &str, cursor: &mut i64) -> Vec<(Kind, Option<String>, bool)> {
        let log = index.log(did, Some(*cursor), 100).unwrap();
        assert!(!log.gap);
        *cursor = log.cursor;
        let entries = log.entries.into_iter();
        entries.map(|e| (e.kind, e.author, e.deleted)).collect()
    }

    #[test]
    fn each_change_is_logged_to_those_it_shows_to() {
        let index = Index::memory().unwrap();
        let (a, b, c) = ("did:plc:a", "did:plc:b", "did:plc:c");
        let host = "https://pds.test";
        let now = index.log(a, None, 100).unwrap();
        assert_eq!((now.entries, now.cursor, now.gap), (vec![], 0, false));
        let (mut at_a, mut at_b, mut at_c) = (0, 0, 0);
        let sent = |deleted| (Kind::Message, Some(a.to_string()), deleted);
        let hidden = (Kind::Hidden, None, false);
        let members = (Kind::Members, None, false);

        // Begun, it shows to its authority alone: b takes nothing from a.
        let both = [member(a), member(b)];
        index.keep_convo(SPACE, a, host, true, &both).unwrap();
        assert_eq!(told(&index, a, &mut at_a), std::slice::from_ref(&members));
        let hi = message(&index, "1", "hi", "2026-01-01T00:00:00Z");
        let changed = Messages::Changed(vec![("1".into(), Some(hi.clone()))]);
        index.keep_chat_repo(SPACE, a, None, changed).unwrap();
        assert_eq!(told(&index, a, &mut at_a), [sent(false)]);
        assert!(told(&index, b, &mut at_b).is_empty());
        // Once b takes from anyone, both are told of the next; of the same
        // read again, no one.
        index.read(|db| {
            let sql = "INSERT INTO preference VALUES (?1, ?2, '\"all\"', '')";
            let key = crate::index::preferences::ALLOW_INCOMING;
            db.execute(sql, [b, key]).unwrap()
        });
        let again = message(&index, "2", "again", "2026-01-01T00:00:01Z");
        let whole = || Messages::Whole(vec![hi.clone(), again.clone()]);
        index.keep_chat_repo(SPACE, a, None, whole()).unwrap();
        index.keep_chat_repo(SPACE, a, None, whole()).unwrap();
        assert_eq!(told(&index, a, &mut at_a), [sent(false)]);
        assert_eq!(told(&index, b, &mut at_b), [sent(false)]);
        // b reads it, which only b is told; a unsends, which both are.
        assert!(index.mark_read(b, SPACE).unwrap());
        assert_eq!(told(&index, b, &mut at_b), [(Kind::Read, None, false)]);
        let unsent = Messages::Changed(vec![("2".into(), None)]);
        index.keep_chat_repo(SPACE, a, None, unsent).unwrap();
        assert_eq!(told(&index, a, &mut at_a), [sent(true)]);
        assert_eq!(told(&index, b, &mut at_b), [sent(true)]);

        // Read again as it was, nothing; c joining, those it shows to.
        index.keep_convo(SPACE, a, host, true, &both).unwrap();
        assert!(told(&index, a, &mut at_a).is_empty());
        let three = [member(a), member(b), member(c)];
        index.keep_convo(SPACE, a, host, true, &three).unwrap();
        assert_eq!(told(&index, b, &mut at_b), std::slice::from_ref(&members));

        // Its labels changing, and an admin's takedown and putting back,
        // each once.
        let labelled = [message_uri(SPACE, a, "1")];
        index.keep_chat_labels(SPACE, &labelled).unwrap();
        index.keep_chat_labels(SPACE, &labelled).unwrap();
        let admin = "did:plc:admin";
        assert!(index.take_down_in_convo(SPACE, SPACE, admin, true).unwrap());
        assert!(!index.take_down_in_convo(SPACE, SPACE, admin, true).unwrap());
        assert!(
            index
                .take_down_in_convo(SPACE, SPACE, admin, false)
                .unwrap()
        );
        assert_eq!(told(&index, b, &mut at_b), vec![hidden.clone(); 3]);
        // b blocking a hides it from both, and undoing it shows it.
        let block = "at://did:plc:b/social.grain.graph.block/3l2fhtq5xwk2c";
        let record = json!({"$type": "social.grain.graph.block", "subject": a, "createdAt": "2026-01-01T00:00:00Z"});
        let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
        index.put(block, cid, &record).unwrap();
        assert!(index.delete(block).unwrap());
        assert_eq!(told(&index, b, &mut at_b), vec![hidden.clone(); 2]);
        // An account's host's word, and an admin's takedown, each once.
        index.set_host_status(b, Some("deactivated")).unwrap();
        index.set_host_status(b, Some("deactivated")).unwrap();
        index.set_host_status(b, None).unwrap();
        let cts = "2026-01-01T00:00:00.000Z";
        index.set_takedown(admin, a, true, cts, admin).unwrap();
        index.set_takedown(admin, a, true, cts, admin).unwrap();
        index.set_takedown(admin, a, false, cts, admin).unwrap();
        assert_eq!(told(&index, b, &mut at_b), vec![hidden.clone(); 4]);
        // Refused, read again, and forgotten.
        index.refuse_convo(SPACE).unwrap();
        index.refuse_convo(SPACE).unwrap();
        index.keep_convo(SPACE, a, host, true, &three).unwrap();
        index.forget_convo(SPACE).unwrap();
        assert_eq!(told(&index, b, &mut at_b), vec![hidden.clone(); 3]);
        // With the two notifications telling a it was taken down and put back.
        assert_eq!(told(&index, a, &mut at_a).len(), 1 + 3 + 2 + 4 + 3 + 2);
        assert!(
            told(&index, c, &mut at_c).is_empty(),
            "it never showed to c"
        );
    }

    #[test]
    fn leaving_and_muting_are_logged_to_the_account_alone() {
        let index = Index::memory().unwrap();
        let (a, b, c) = ("did:plc:a", "did:plc:b", "did:plc:c");
        let both = [member(a), member(b)];
        index
            .keep_convo(SPACE, a, "https://pds.test", true, &both)
            .unwrap();
        let (mut at_a, mut at_b, mut at_c) = (0, 0, 0);
        told(&index, a, &mut at_a);
        told(&index, b, &mut at_b);
        let chose = |kind| (kind, None, false);
        assert!(index.mute_convo(a, SPACE, true).unwrap());
        assert!(!index.mute_convo(a, SPACE, true).unwrap());
        assert!(index.mute_convo(a, SPACE, false).unwrap());
        assert!(!index.mute_convo(a, SPACE, false).unwrap());
        assert!(index.leave_convo(a, SPACE).unwrap());
        assert!(!index.leave_convo(c, SPACE).unwrap());
        let chosen = [
            chose(Kind::MutedConvo),
            chose(Kind::UnmutedConvo),
            chose(Kind::LeftConvo),
        ];
        assert_eq!(told(&index, a, &mut at_a), chosen);
        assert!(told(&index, b, &mut at_b).is_empty());
        assert!(told(&index, c, &mut at_c).is_empty());
    }
}
