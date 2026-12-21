//! `social.grain.notification.*`: what others did that concerns the
//! viewer, as `app.bsky.notification.listNotifications` and
//! `getUnreadCount` answer it.
//!
//! A notification is not kept: it is a record that concerns an account,
//! found as it is asked for. Each [`ARMS`] is one way a record does:
//!
//! - a favorite of the account's gallery, story or comment;
//! - a follow of it: a `follow-request` while it asks to follow a private
//!   account, as `getFollowRequests` lists one, and left out once denied;
//!   approved, the plain `follow` it reads as from then on, approval
//!   itself notifying no one;
//! - a reply to its comment;
//! - a top-level comment on its gallery (a `gallery-comment-mention` if
//!   it mentions the account too) or its story;
//! - a comment or gallery mentioning it ([`schema`]'s `mention`), but not
//!   a comment already one of those above, so that each record is one
//!   notification at most;
//! - a story mentioning it, by a link to the account (a `story-mention`,
//!   one a story however many of its stickers name the account);
//! - a group letting it in, or taking its gallery out of the group's
//!   pool, which is no record but a notice the groups' sync keeps
//!   ([`schema`]'s `group_notice`), of the group as its author and with
//!   the group named (`group`). They are not pushed, coming from no
//!   record the stream brings;
//! - a moderator's decision that concerns it, kept as a notice
//!   ([`schema`]'s `moderation_notice`, [`crate::index::moderation`]): a
//!   report it made resolved or dismissed, or a takedown or label on it or
//!   its record given or taken back, of Grain's moderation account
//!   (`GRAIN_MODERATION_DID`) as the author, or grain's own DID where the
//!   server names none, with the label named (`label`). They are pushed
//!   as they are kept.
//!
//! Beside them, [`PRIVATE_ARMS`]: a favorite or comment kept in a private
//! account's space, or in an account's close friends'
//! ([`crate::index::private`]), of a gallery, story or comment there,
//! notifies the record's author as the public arms would, by the same
//! reasons, under its `at:space/` URI, its gallery or story (`on`) one
//! there too. Only while the space shows both to the recipient and to the
//! author ([`Kind::sees`]), and neither record is hidden there
//! ([`Kind::shown`]). Mentions in them are not read, nor a story's links
//! there.
//!
//! None is of the account's own doing, and each leaves out what reads
//! leave out ([`moderation`]): an author not shown, one blocking or
//! blocked by the account, one it muted, and a record carrying a label
//! that hides. Its preferences ([`schema`]'s `notification_pref`) leave
//! out a kind it turned off, or one it hears of only from accounts it
//! follows when the author is not one.
//!
//! They run the latest first by `indexedAt`: when the index first held
//! the record, or when the record says it was made if that is earlier,
//! as Bluesky sorts them; a private space's records, which the index
//! keeps no time of holding, by when they say they were made, as their
//! other reads page them. One is read where the viewer's `seenAt`
//! ([`crate::notification`]) is at or past it, and the unread count is
//! of those past it.
//!
//! The list keeps, as Bluesky's does, to the `reasons` asked for, and
//! with `priority` to those by accounts the viewer follows: the filters
//! the notifications screen's tabs ask for.
//!
//! # Push
//!
//! The same arms answer the other way round, for a record rather than an
//! account: [`arising`] is who the record notifies, with the push
//! preference in place of the in-app one. The step that sends pushes
//! calls it for each record the stream creates (not backfill's, which are
//! old news), and [`unread_count`] for the badge; [`private_arising`] for
//! each favorite or comment a read of such a space keeps new.
//!
//! [`schema`]: crate::index::schema
//! [`moderation`]: super::moderation

use super::group::pooled_rows;
use super::moderation::{shown, unblocked, unhidden, unhidden_by_author, unmuted};
use super::private::reactions_sql;
use super::views::{TITLE, VIDEO_STILL, galleries_at_sql, gallery_title, is_video, put};
use super::{Params, Reader, list, page};
use crate::cdn::AVATAR;
use crate::index::moderation::notice;
use crate::index::private::{private, sees};
use crate::index::records::{Gallery, GalleryItem, Story};
use crate::private::Kind;
use crate::xrpc::Failure;
use atproto::space::SpaceRecordUri;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::HashMap;

/// One way a record notifies an account.
struct Arm {
    /// The record, `a`, and what it joins to find whom it concerns.
    from: &'static str,
    /// Whom it notifies.
    recipient: &'static str,
    /// The notification's `reason`, as SQL.
    reason: &'static str,
    /// The kind of notification preferences name it by.
    kind: &'static str,
    /// The gallery or story it is about, if any.
    on: &'static str,
    /// The text it carries, if any.
    text: &'static str,
    /// The text of the comment it answers, if it is a reply.
    reply_text: &'static str,
    /// What else it must hold.
    only: &'static str,
}

/// Each way a record notifies an account ([the module](self)).
const ARMS: &[Arm] = &[
    Arm {
        from: "favorite a JOIN gallery s ON s.uri = a.subject",
        recipient: "s.did",
        reason: "'gallery-favorite'",
        kind: "favorites",
        on: "s.uri",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "favorite a JOIN story s ON s.uri = a.subject",
        recipient: "s.did",
        reason: "'story-favorite'",
        kind: "favorites",
        on: "s.uri",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "favorite a JOIN comment s ON s.uri = a.subject",
        recipient: "s.did",
        reason: "'comment-favorite'",
        kind: "favorites",
        on: "s.subject",
        text: "s.text",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "follow a",
        recipient: "a.subject",
        // `{asked}` and `{denied}` stand for [`asked`] and [`DENIED`].
        reason: "CASE WHEN {asked} THEN 'follow-request' ELSE 'follow' END",
        kind: "follows",
        on: "NULL",
        text: "NULL",
        reply_text: "NULL",
        only: "NOT ({asked} AND {denied})",
    },
    Arm {
        from: "comment a JOIN comment s ON s.uri = a.reply_to",
        recipient: "s.did",
        reason: "'reply'",
        kind: "comments",
        on: "a.subject",
        text: "a.text",
        reply_text: "s.text",
        only: "1",
    },
    Arm {
        from: "comment a JOIN gallery s ON s.uri = a.subject",
        recipient: "s.did",
        reason: "CASE WHEN EXISTS (SELECT 1 FROM mention m WHERE m.did = s.did AND m.uri = a.uri)
                 THEN 'gallery-comment-mention' ELSE 'gallery-comment' END",
        kind: "comments",
        on: "s.uri",
        text: "a.text",
        reply_text: "NULL",
        only: "a.reply_to IS NULL",
    },
    Arm {
        from: "comment a JOIN story s ON s.uri = a.subject",
        recipient: "s.did",
        reason: "'story-comment'",
        kind: "comments",
        on: "s.uri",
        text: "a.text",
        reply_text: "NULL",
        only: "a.reply_to IS NULL",
    },
    Arm {
        from: "mention m JOIN comment a ON a.uri = m.uri",
        recipient: "m.did",
        reason: "'gallery-comment-mention'",
        kind: "mentions",
        on: "a.subject",
        text: "a.text",
        reply_text: "NULL",
        // Not a reply to the account, nor a top-level comment on its
        // gallery or story: those notify it as such.
        only: "NOT EXISTS (SELECT 1 FROM comment p WHERE p.uri = a.reply_to AND p.did = m.did)
               AND NOT (a.reply_to IS NULL
                 AND (EXISTS (SELECT 1 FROM gallery g WHERE g.uri = a.subject AND g.did = m.did)
                   OR EXISTS (SELECT 1 FROM story t WHERE t.uri = a.subject AND t.did = m.did)))",
    },
    Arm {
        from: "mention m JOIN gallery a ON a.uri = m.uri",
        recipient: "m.did",
        reason: "'gallery-mention'",
        kind: "mentions",
        on: "a.uri",
        text: "a.description",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "mention m JOIN story a ON a.uri = m.uri",
        recipient: "m.did",
        reason: "'story-mention'",
        kind: "mentions",
        on: "a.uri",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "group_notice a",
        recipient: "a.recipient",
        reason: "a.reason",
        kind: "groups",
        on: "a.on_uri",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    Arm {
        from: "moderation_notice a",
        recipient: "a.recipient",
        reason: "a.reason",
        kind: "moderation",
        on: "a.on_uri",
        // The label it names, which the list gives as `label`.
        text: "a.label",
        reply_text: "NULL",
        only: "1",
    },
];

/// One way a favorite or comment kept in a private account's space
/// notifies an account: `a`, the record, of `s`, the record there it is
/// of, whose author it notifies.
struct PrivateArm {
    /// The collection of `a`.
    collection: &'static str,
    /// The collection of `s`.
    of: &'static str,
    /// Whether `a` answers `s` by its `replyTo`, as a reply does, rather
    /// than by its `subject`.
    reply: bool,
    reason: &'static str,
    kind: &'static str,
    on: &'static str,
    text: &'static str,
    reply_text: &'static str,
    only: &'static str,
}

/// Each way a favorite or comment in a private account's space notifies
/// an account ([the module](self)).
const PRIVATE_ARMS: &[PrivateArm] = &[
    PrivateArm {
        collection: "social.grain.favorite",
        of: "social.grain.gallery",
        reply: false,
        reason: "'gallery-favorite'",
        kind: "favorites",
        on: "a.subject",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    PrivateArm {
        collection: "social.grain.favorite",
        of: "social.grain.story",
        reply: false,
        reason: "'story-favorite'",
        kind: "favorites",
        on: "a.subject",
        text: "NULL",
        reply_text: "NULL",
        only: "1",
    },
    PrivateArm {
        collection: "social.grain.favorite",
        of: "social.grain.comment",
        reply: false,
        reason: "'comment-favorite'",
        kind: "favorites",
        on: "s.subject",
        text: "json_extract(s.value, '$.text')",
        reply_text: "NULL",
        only: "1",
    },
    PrivateArm {
        collection: "social.grain.comment",
        of: "social.grain.comment",
        reply: true,
        reason: "'reply'",
        kind: "comments",
        on: "a.subject",
        text: "json_extract(a.value, '$.text')",
        reply_text: "json_extract(s.value, '$.text')",
        only: "1",
    },
    PrivateArm {
        collection: "social.grain.comment",
        of: "social.grain.gallery",
        reply: false,
        reason: "'gallery-comment'",
        kind: "comments",
        on: "a.subject",
        text: "json_extract(a.value, '$.text')",
        reply_text: "NULL",
        only: "json_extract(a.value, '$.replyTo') IS NULL",
    },
    PrivateArm {
        collection: "social.grain.comment",
        of: "social.grain.story",
        reply: false,
        reason: "'story-comment'",
        kind: "comments",
        on: "a.subject",
        text: "json_extract(a.value, '$.text')",
        reply_text: "NULL",
        only: "json_extract(a.value, '$.replyTo') IS NULL",
    },
];

/// SQL that holds where the follow `a` asks to follow a private account,
/// as `getFollowRequests` lists one ([`super::graph::requests_sql`]): its
/// subject private, its member list not naming the follow's author.
fn asked() -> String {
    format!(
        "({} AND NOT EXISTS (SELECT 1 FROM private_member pm
           WHERE pm.account = a.subject AND pm.did = a.did))",
        private("a.subject")
    )
}

/// SQL that holds where the account the follow `a` is of denied its
/// author since it was made, by the earlier of when its record says and
/// when the index first held it, as `getFollowRequests` judges it.
const DENIED: &str = "EXISTS (SELECT 1 FROM follow_denied pd
  WHERE pd.did = a.subject AND pd.follower = a.did
  AND pd.created_at >= min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', a.created_at),
    a.indexed_at), a.indexed_at))";

/// Which notifications a query finds.
#[derive(Clone, Copy)]
pub enum Of {
    /// Those of the account `?1`.
    Recipient,
    /// Those of the account `?1` whose record the index held after `?2`:
    /// every one past `?2` among them, as a notification's [`SORT_AT`] is
    /// never after when its record was held. So the unread count reads
    /// only what came since `?2`, through indexes of when each was held
    /// (`favorite_subject_indexed`, `follow_subject_indexed`), and not every
    /// notification the account ever had. Of [`private_union`], as
    /// [`Of::Recipient`].
    Unread,
    /// Those the record `?1` gives rise to; of [`private_union`], the
    /// record `?4` of `?2`'s `?3` in `?1`'s private space.
    Record,
}

/// How a notification reaches its recipient, which their preferences
/// say for each kind.
#[derive(Clone, Copy)]
pub enum Way {
    InApp,
    Push,
}

/// A record's `indexedAt`, as notifications sort: when the index first
/// held it, or when it says it was made if that is earlier, in UTC.
const SORT_AT: &str =
    "min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', a.created_at), a.indexed_at), a.indexed_at)";

/// A private space's record's `indexedAt`: when it says it was made, in
/// UTC, as the index keeps no time it first held it.
const PRIVATE_SORT_AT: &str =
    "coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', a.created_at), a.created_at)";

/// SQL that holds where the recipient `r` wants a notification of `kind`
/// by the author `a.did` reaching it `way`, as its preferences say.
fn wanted(r: &str, kind: &str, way: Way) -> String {
    let wanted = match way {
        Way::InApp => "in_app",
        Way::Push => "push",
    };
    format!(
        "NOT EXISTS (SELECT 1 FROM notification_pref p
           WHERE p.did = {r} AND p.kind = '{kind}' AND (p.{wanted} = 0
             OR (p.from_follows = 1 AND NOT EXISTS
               (SELECT 1 FROM follow o WHERE o.did = {r} AND o.subject = a.did))))"
    )
}

/// The notifications `of` names, reaching their recipients `way`: a row
/// each, of `recipient, uri, did, created_at, sort_at, reason, on_uri,
/// text, reply_text`.
pub fn union(of: Of, way: Way) -> String {
    let (asked, denied) = (asked(), DENIED);
    let requests = |sql: &str| sql.replace("{asked}", &asked).replace("{denied}", denied);
    ARMS.iter()
        .map(|arm| {
            let r = arm.recipient;
            let pick = match of {
                Of::Recipient => format!("{r} = ?1"),
                Of::Unread => format!("{r} = ?1 AND a.indexed_at > ?2"),
                Of::Record => "a.uri = ?1".to_string(),
            };
            // Grain's moderators' notices reach only those the Moderation
            // inbox's flag is on for ([`crate::flags`]).
            let flagged = match arm.kind {
                "moderation" => crate::flags::gate(crate::flags::MODERATION_INBOX, r),
                _ => "1".to_string(),
            };
            format!(
                "SELECT {r} AS recipient, a.uri AS uri, a.did AS did, a.created_at AS created_at,
                   {SORT_AT} AS sort_at, {reason} AS reason, {on} AS on_uri, {text} AS text,
                   {reply_text} AS reply_text
                 FROM {from}
                 WHERE {pick} AND a.did <> {r} AND ({only}) AND {flagged} AND {shown} AND {unblocked}
                   AND {unmuted} AND {unhidden} AND {unhidden_by_author} AND {wanted}",
                reason = requests(arm.reason),
                on = arm.on,
                text = arm.text,
                reply_text = arm.reply_text,
                from = arm.from,
                only = requests(arm.only),
                shown = shown("a.did"),
                unblocked = unblocked("a.did", r),
                unmuted = unmuted("a.did", r),
                unhidden = unhidden("a.uri"),
                unhidden_by_author = unhidden_by_author("a.uri"),
                wanted = wanted(r, arm.kind, way),
            )
        })
        .collect::<Vec<_>>()
        .join("\nUNION ALL\n")
}

/// The notifications `of` names of favorites and comments in the spaces
/// of `kind`, private accounts' or close friends' ([`PRIVATE_ARMS`], those
/// of what is read there), reaching their recipients `way`, in the rows
/// [`union`] gives: each while its space shows to both its recipient and
/// its author, neither record hidden there.
pub fn private_union(kind: Kind, of: Of, way: Way) -> String {
    let of_s = kind.record_uri("s");
    PRIVATE_ARMS
        .iter()
        .filter(|arm| kind.read().contains(&arm.of))
        .map(|arm| {
            let pick = match of {
                Of::Recipient | Of::Unread => "m.did = ?1 AND s.did = ?1",
                Of::Record => "a.account = ?1 AND a.did = ?2 AND a.collection = ?3 AND a.rkey = ?4",
            };
            let answers = match arm.reply {
                false => format!("a.subject = {of_s}"),
                true => {
                    format!("s.subject = a.subject AND json_extract(a.value, '$.replyTo') = {of_s}")
                }
            };
            format!(
                "SELECT s.did AS recipient, {uri} AS uri, a.did AS did, a.created_at AS created_at,
                   {PRIVATE_SORT_AT} AS sort_at, {reason} AS reason, {on} AS on_uri, {text} AS text,
                   {reply_text} AS reply_text
                 FROM {t}_record a
                   JOIN {t}_record s ON s.account = a.account AND s.collection = '{of}'
                     AND {answers}
                   JOIN {t}_member m ON m.account = s.account AND m.did = s.did
                 WHERE {pick} AND a.collection = '{collection}' AND a.did <> s.did AND ({only})
                   AND {shown_a} AND {shown_s} AND {sees_recipient} AND {sees_author}
                   AND {unblocked} AND {unmuted} AND {wanted}",
                t = kind.name(),
                uri = kind.record_uri("a"),
                reason = arm.reason,
                on = arm.on,
                text = arm.text,
                reply_text = arm.reply_text,
                of = arm.of,
                collection = arm.collection,
                only = arm.only,
                shown_a = kind.shown("a"),
                shown_s = kind.shown("s"),
                sees_recipient = kind.sees("a.account", "s.did"),
                sees_author = kind.sees("a.account", "a.did"),
                unblocked = unblocked("a.did", "s.did"),
                unmuted = unmuted("a.did", "s.did"),
                wanted = wanted("s.did", arm.kind, way),
            )
        })
        .collect::<Vec<_>>()
        .join("\nUNION ALL\n")
}

/// The notifications `of` names, of the account `?1`, reaching it `way`:
/// [`union`]'s and [`private_union`]'s, of each kind of space.
fn of_recipient(of: Of, way: Way) -> String {
    format!(
        "{}\nUNION ALL\n{}\nUNION ALL\n{}",
        union(of, way),
        private_union(Kind::Private, of, way),
        private_union(Kind::CloseFriends, of, way)
    )
}

/// A page of `?1`'s notifications, the latest first, from past
/// `(?2, ?3)`, `?4` of them: of the reasons the JSON array `?5` names,
/// or all where it is null, and by accounts `?1` follows alone where
/// `?6` is 1.
pub fn list_sql() -> String {
    format!(
        "SELECT listed.uri, listed.did, listed.created_at, listed.sort_at, listed.reason,
           listed.on_uri, listed.text, listed.reply_text
         FROM ({}) listed WHERE (listed.sort_at, listed.uri) < (?2, ?3)
           AND (?5 IS NULL OR listed.reason IN (SELECT value FROM json_each(?5)))
           AND (?6 = 0 OR EXISTS
             (SELECT 1 FROM follow o WHERE o.did = ?1 AND o.subject = listed.did))
         ORDER BY listed.sort_at DESC, listed.uri DESC LIMIT ?4",
        of_recipient(Of::Recipient, Way::InApp)
    )
}

/// How many of `?1`'s notifications are past `?2`.
pub fn count_sql() -> String {
    format!(
        "SELECT count(*) FROM ({}) WHERE sort_at > ?2",
        of_recipient(Of::Unread, Way::InApp)
    )
}

/// Whom the record `?1` notifies, by push, and why.
pub fn arising_sql() -> String {
    format!(
        "SELECT recipient, reason FROM ({}) ORDER BY recipient, reason",
        union(Of::Record, Way::Push)
    )
}

/// Whom the favorite or comment `?4` of `?2`'s `?3` in `?1`'s space of
/// `kind` notifies, by push, and why.
pub fn private_arising_sql(kind: Kind) -> String {
    format!(
        "SELECT recipient, reason FROM ({}) ORDER BY recipient, reason",
        private_union(kind, Of::Record, Way::Push)
    )
}

const SEEN_SQL: &str = "SELECT seen_at FROM notification_seen WHERE did = ?1";

/// When `did` last marked its notifications seen, if it has.
pub fn seen(db: &Connection, did: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(SEEN_SQL, [did], |r| r.get(0)).optional()
}

/// How many of `did`'s notifications it has not seen.
pub fn unread_count(db: &Connection, did: &str) -> rusqlite::Result<i64> {
    let seen = seen(db, did)?.unwrap_or_default();
    db.prepare_cached(&count_sql())?
        .query_row(params![did, seen], |r| r.get(0))
}

/// Whom the record at `uri` notifies, and why, where they want it pushed:
/// a `(recipient, reason)` each.
pub fn arising(db: &Connection, uri: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = db.prepare_cached(&arising_sql())?;
    let rows = stmt.query_map([uri], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Whom `at`, a favorite or comment in a space of `kind`, notifies, and
/// why, where they want it pushed: a `(recipient, reason)` each.
pub fn private_arising(
    db: &Connection,
    kind: Kind,
    at: &SpaceRecordUri,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = db.prepare_cached(&private_arising_sql(kind))?;
    let parts = [&at.space.authority, &at.author, &at.collection, &at.rkey];
    let rows = stmt.query_map(parts, |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// `social.grain.notification.getUnreadCount`.
pub fn get_unread_count(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    Ok(json!({ "count": unread_count(r.db, viewer)? }))
}

/// A notification as the list reads it.
struct Found {
    uri: String,
    did: String,
    created_at: String,
    sort_at: String,
    reason: String,
    on: Option<String>,
    text: Option<String>,
    reply_text: Option<String>,
}

/// The stories of `?1`, of accounts shown.
fn stories_sql() -> String {
    format!(
        "SELECT * FROM story s WHERE s.uri IN (SELECT value FROM json_each(?1)) AND {}",
        shown("s.did")
    )
}

/// The reasons whose notification's `uri` is a comment, which the list
/// says the viewer's favorite of (`viewer.fav`) and, kept in a space, the
/// space of (`space` or `closeFriendsSpace`), for it to be answered and
/// favorited where it is.
const COMMENTED: &[&str] = &[
    "gallery-comment",
    "gallery-comment-mention",
    "story-comment",
    "reply",
];

/// The viewer `?1`'s follow of each of `?2`: the first by URI of each
/// last, as `getProfile` names one.
const FOLLOWING_SQL: &str = "SELECT subject, uri FROM follow
  WHERE did = ?1 AND subject IN (SELECT value FROM json_each(?2)) ORDER BY uri DESC";

/// Whether `?1` is private and does not show its space to `?2`, who
/// follows it: their follow a request, as `getProfile` says it
/// ([`Reader::put_private`]).
fn requested_sql() -> String {
    format!("SELECT {} AND NOT {}", private("?1"), sees("?1", "?2"))
}

/// On each of `authors`, the `viewerState` of `viewer` towards it: its
/// follow of it (`following`), and whether that is a request
/// (`followRequested`), for the list to offer to follow back.
fn put_viewer_states(
    r: &Reader,
    viewer: &str,
    authors: &mut HashMap<String, Value>,
) -> rusqlite::Result<()> {
    let dids: Vec<&str> = authors.keys().map(String::as_str).collect();
    let follows: HashMap<String, String> = r
        .all::<(String, String)>(FOLLOWING_SQL, params![viewer, list(&dids)])?
        .into_iter()
        .collect();
    let requested = requested_sql();
    for (did, author) in authors.iter_mut() {
        let mut stand = json!({});
        if let Some(follow) = follows.get(did) {
            stand["following"] = follow.as_str().into();
            let asked: bool =
                r.db.query_row(&requested, params![did, viewer], |row| row.get(0))?;
            put(&mut stand, "followRequested", asked.then_some(true));
        }
        author["viewer"] = stand;
    }
    Ok(())
}

/// The viewer's favorite of each of `comments`, by its URI: of a public
/// one, theirs in the index; of one in a space, theirs in that space.
fn comment_favorites(
    r: &Reader,
    viewer: &str,
    comments: &[&str],
) -> rusqlite::Result<HashMap<String, String>> {
    let (spaced, public): (Vec<&str>, Vec<&str>) =
        comments.iter().partition(|u| u.starts_with("at:space/"));
    let mut favorites = r.viewer_favorites(&public)?;
    // Those in each space, `(kind, space)`, read together.
    let mut spaces: Vec<(Kind, SpaceRecordUri, Vec<&str>)> = Vec::new();
    for uri in spaced {
        let Ok(at) = SpaceRecordUri::parse(uri) else {
            continue;
        };
        let Some(kind) = Kind::of(&at.space) else {
            continue;
        };
        match spaces.iter_mut().find(|(_, s, _)| s.space == at.space) {
            Some((_, _, uris)) => uris.push(uri),
            None => spaces.push((kind, at, vec![uri])),
        }
    }
    for (kind, at, uris) in spaces {
        let account = at.space.authority.as_str();
        let bound = params![account, list(&uris), "social.grain.favorite"];
        for f in pooled_rows(r, &reactions_sql(kind), bound)? {
            let subject = f.value["subject"].as_str().unwrap_or_default();
            if f.did == viewer && uris.contains(&subject) {
                let fav = grain::space::record(&at.space, &f.did, "social.grain.favorite", &f.rkey);
                favorites.insert(subject.to_string(), fav);
            }
        }
    }
    Ok(favorites)
}

/// The items of each gallery of `?1`, in order.
const ITEMS_SQL: &str = "SELECT * FROM gallery_item i
  WHERE i.gallery IN (SELECT value FROM json_each(?1)) ORDER BY i.position, i.uri";

/// The story `?3` of `?2`'s in `?1`'s space of `kind`, its value, where
/// it shows to `?4`.
fn private_story_sql(kind: Kind) -> String {
    format!(
        "SELECT s.value FROM {}_record s
         WHERE s.account = ?1 AND s.did = ?2 AND s.collection = 'social.grain.story'
           AND s.rkey = ?3 AND {} AND {}",
        kind.name(),
        kind.shown("s"),
        kind.sees("?1", "?4")
    )
}

/// Whether `uri` is a story in a private account's space, or a close
/// friends', that shows to `viewer`: if so, its picture's signed URL, if
/// this server draws one.
fn private_story(r: &Reader, viewer: &str, uri: &str) -> rusqlite::Result<Option<Option<String>>> {
    let at = SpaceRecordUri::parse(uri).ok();
    let at = at.filter(|at| at.collection == "social.grain.story");
    let Some((kind, at)) = at.and_then(|at| Some((Kind::of(&at.space)?, at))) else {
        return Ok(None);
    };
    let account = at.space.authority.as_str();
    let found: Option<String> =
        r.db.query_row(
            &private_story_sql(kind),
            params![account, at.author, at.rkey, viewer],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.map(|value| {
        let value: Value = serde_json::from_str(&value).unwrap_or_default();
        let cid = value["media"]["ref"]["$link"].as_str();
        cid.and_then(|cid| r.cdn.space_url(account, kind.name(), &at.author, cid))
    }))
}

/// `social.grain.notification.listNotifications`: a page of the viewer's
/// notifications, the latest first, each said read or not; of the
/// `reasons` given alone, and with `priority` of the accounts the viewer
/// follows alone, as Bluesky's filters them.
pub fn list_notifications(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let reasons = p.all("reasons");
    let reasons = (!reasons.is_empty()).then(|| list(&reasons));
    let priority = p.flag("priority").unwrap_or(false);
    let seen = seen(r.db, viewer)?;
    let mut stmt = r.db.prepare_cached(&list_sql())?;
    let args = params![viewer, at, after, (limit + 1) as i64, reasons, priority];
    let rows = stmt.query_map(args, |row| {
        Ok(Found {
            uri: row.get(0)?,
            did: row.get(1)?,
            created_at: row.get(2)?,
            sort_at: row.get(3)?,
            reason: row.get(4)?,
            on: row.get(5)?,
            text: row.get(6)?,
            reply_text: row.get(7)?,
        })
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let (rows, cursor) = page(rows, limit, |n| (n.sort_at.as_str(), n.uri.as_str()));

    // A moderator's decision is credited to Grain's moderation account,
    // where the server names one, rather than to the labeler's DID that
    // decided it.
    let moderation = r.moderation.filter(|_| {
        rows.iter()
            .any(|n| notice::ALL.contains(&n.reason.as_str()))
    });
    let mut dids: Vec<&str> = rows
        .iter()
        .map(|n| n.did.as_str())
        .chain(moderation)
        .collect();
    dids.sort_unstable();
    dids.dedup();
    let mut authors = r.profiles(&dids)?;
    put_viewer_states(r, viewer, &mut authors)?;
    let commented: Vec<&str> = rows
        .iter()
        .filter(|n| COMMENTED.contains(&n.reason.as_str()))
        .map(|n| n.uri.as_str())
        .collect();
    let favorites = comment_favorites(r, viewer, &commented)?;
    // Those of private accounts' spaces, drawn as the viewer sees them.
    let mut spaced: Vec<&str> = rows
        .iter()
        .filter_map(|n| n.on.as_deref())
        .filter(|on| on.starts_with("at:space/"))
        .collect();
    spaced.sort_unstable();
    spaced.dedup();
    let on: Vec<&str> = rows.iter().filter_map(|n| n.on.as_deref()).collect();
    let on = list(&on);
    let mut galleries: HashMap<String, String> = r
        .rows::<Gallery>(&galleries_at_sql(), [&on])?
        .into_iter()
        .map(|g| {
            let title = gallery_title(&g.record);
            (g.uri, title)
        })
        .collect();
    let items = r.rows::<GalleryItem>(ITEMS_SQL, [&on])?;
    let photo_uris: Vec<&str> = items.iter().map(|i| i.record.item.as_str()).collect();
    let photos = r.photos(&photo_uris)?;
    let mut covers: HashMap<String, String> = HashMap::new();
    for item in &items {
        let gallery = item.record.gallery.as_str();
        if covers.contains_key(gallery) {
            continue;
        }
        let photo = photos.get(&item.record.item);
        if let Some(thumb) = photo.and_then(|p| r.cdn.url(&p.did, &p.record.photo.0, AVATAR)) {
            covers.insert(gallery.to_string(), thumb);
        }
    }
    let mut stories: HashMap<String, Option<String>> = r
        .rows::<Story>(&stories_sql(), [&on])?
        .into_iter()
        .map(|s| {
            let thumb = match is_video(&s.record.media.0) {
                true => Some(VIDEO_STILL.to_string()),
                false => r.cdn.url(&s.did, &s.record.media.0, AVATAR),
            };
            (s.uri, thumb)
        })
        .collect();
    for view in r.private_galleries_at(&spaced)? {
        // Each view has its URI, as the lexicon requires.
        let uri = view["uri"].as_str().unwrap_or_default();
        let title = view["title"].as_str().unwrap_or_default();
        galleries.insert(
            uri.to_string(),
            grain::lexicon::cut(title, TITLE).to_string(),
        );
        if let Some(thumb) = view["items"][0]["thumb"].as_str() {
            covers.insert(uri.to_string(), thumb.to_string());
        }
    }
    for uri in spaced {
        if let Some(thumb) = private_story(r, viewer, uri)? {
            stories.insert(uri.to_string(), thumb);
        }
    }
    // A group's notices are of the group, named and pictured as its host
    // gives them.
    let mut grouped: Vec<&str> = rows
        .iter()
        .filter(|n| n.reason.starts_with("group-"))
        .map(|n| n.did.as_str())
        .collect();
    grouped.sort_unstable();
    grouped.dedup();
    let mut groups: HashMap<String, Value> = HashMap::new();
    if !grouped.is_empty() {
        for (did, g) in r.groups_kept(&grouped)? {
            groups.insert(did, r.group_ref(&g)?);
        }
    }

    let notifications: Vec<Value> = rows
        .iter()
        .map(|n| {
            let decided = notice::ALL.contains(&n.reason.as_str());
            let by = moderation.filter(|_| decided).unwrap_or(&n.did);
            let mut author = authors[by].clone();
            let group = groups
                .get(&n.did)
                .filter(|_| n.reason.starts_with("group-"));
            if let Some(g) = group {
                for key in ["displayName", "avatar"] {
                    if author.get(key).is_none() && g.get(key).is_some() {
                        author[key] = g[key].clone();
                    }
                }
                if author["handle"] == "handle.invalid" {
                    author["handle"] = g["handle"].clone();
                }
            }
            // Named so where the account deciding has no profile here.
            if decided && author.get("displayName").is_none() {
                author["displayName"] = "Grain".into();
            }
            let mut item = json!({
                "uri": n.uri,
                "reason": n.reason,
                "createdAt": n.created_at,
                "indexedAt": n.sort_at,
                "isRead": seen.as_ref().is_some_and(|seen| n.sort_at <= *seen),
                "author": author,
            });
            put(&mut item, "group", group.cloned());
            let owned = [notice::APPEAL_GRANTED, notice::APPEAL_DENIED];
            if notice::ACTIONS.contains(&n.reason.as_str()) || owned.contains(&n.reason.as_str()) {
                item["subjectKind"] = super::inbox::subject_kind(n.on.as_deref()).into();
            }
            if let Some(on) = n.on.as_deref() {
                if let Some(title) = galleries.get(on) {
                    item["galleryUri"] = on.into();
                    item["galleryTitle"] = title.as_str().into();
                    put(&mut item, "galleryThumb", covers.get(on).cloned());
                }
                if let Some(thumb) = stories.get(on) {
                    item["storyUri"] = on.into();
                    put(&mut item, "storyThumb", thumb.clone());
                }
            }
            let text = if decided { "label" } else { "commentText" };
            put(&mut item, text, n.text.clone());
            put(&mut item, "replyToText", n.reply_text.clone());
            if COMMENTED.contains(&n.reason.as_str()) {
                let fav = favorites.get(&n.uri).map(|fav| json!({ "fav": fav }));
                put(&mut item, "viewer", fav);
                let at = SpaceRecordUri::parse(&n.uri).ok();
                if let Some((kind, at)) = at.and_then(|at| Some((Kind::of(&at.space)?, at))) {
                    item[kind.field()] = at.space.to_string().into();
                }
            }
            item
        })
        .collect();
    let mut answer = json!({ "notifications": notifications });
    put(&mut answer, "cursor", cursor);
    put(&mut answer, "seenAt", seen);
    Ok(answer)
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries = vec![
        list_sql(),
        count_sql(),
        arising_sql(),
        SEEN_SQL.to_string(),
        stories_sql(),
        ITEMS_SQL.to_string(),
        FOLLOWING_SQL.to_string(),
        requested_sql(),
    ];
    for kind in Kind::ALL {
        queries.push(private_arising_sql(kind));
        queries.push(private_story_sql(kind));
    }
    queries
}
