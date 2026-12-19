//! Conversations as the index keeps them, read as their accounts see them:
//! `social.grain.chat.listConvos`, `getMessages` and `getUnreadCount`, the
//! views `getConvoAvailability` and `updateRead` answer with
//! ([`convo_view`]), and the pushes a new message makes ([`pushes`]).
//!
//! What Grain shows of a conversation, as docs/chat.md has it (the member
//! list is the only gate the protocol keeps):
//!
//! - a conversation shows at all ([`open`]) while its member list was
//!   published when last read, its authority's PDS does not refuse Grain,
//!   its authority is active, no `!takedown` standing in it names it or
//!   its authority, and Grain's admins did not take it down
//!   (`chat_takedown`);
//! - to its authority, and to an account its member list lets read; and of
//!   those, by Grain's rules ([`visible`]), to one that started it, has
//!   written in it, or takes messages from the account that did (its
//!   `chatPref`, `follows` where none is set: from the accounts it follows
//!   on Grain); one with an account either blocks is left out
//!   ([`unblocked_all`]), and pushes nothing;
//! - a message counts ([`counted`]) where its author is the authority or
//!   an account its member list lets write, is active, and neither a
//!   `!takedown` standing in it nor Grain's admins name it or its author;
//!   a gallery a message shares shows where the viewer may see it, and a
//!   story it replies to or shares where the viewer may still see it
//!   ([`replied_view`]);
//! - a reaction shows on its message where it would count were it a
//!   message, the latest alone of each account's to one ([`reactions`]);
//! - what each account chose of it, for itself alone: one it left
//!   (`chat_left`, `leaveConvo`) is out of its list ([`present`]) and its
//!   count, and it reads only the messages Grain held after
//!   ([`messages_sql`]), until a message Grain holds after brings it back;
//!   one it muted (`chat_muted`) stays listed, drawn `muted`, but is out
//!   of its count, and pushes it nothing.
//!
//! What is hidden is kept, for when it shows again. Neither leaving nor
//! muting touches what moderation reads: a report is taken from one who
//! left ([`convo_view`] still answers it), and kept with what was said.

use crate::index::chat::{MESSAGE, REACTION, message_uri, reaction_uri};
use crate::index::preferences::ALLOW_INCOMING;
use crate::index::records::Gallery;
use crate::index::stories::STORY;
use crate::push::Message;
use crate::read::moderation::{shown, unblocked, unhidden};
use crate::read::{Params, Reader, list, page};
use crate::xrpc::Failure;
use atproto::AtUri;
use atproto::space::SpaceRecordUri;
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

pub const LIST_CONVOS: &str = "social.grain.chat.listConvos";
pub const GET_MESSAGES: &str = "social.grain.chat.getMessages";
pub const GET_UNREAD_COUNT: &str = "social.grain.chat.getUnreadCount";

/// How a push shows a message's text: at most so many graphemes of it.
const PUSHED_GRAPHEMES: usize = 100;

/// A message's `embed` replying to a story, or sharing one.
const STORY_EMBED: &str = "social.grain.chat.message#story";

/// A message's `embed` sharing a gallery.
const GALLERY_EMBED: &str = "social.grain.chat.message#gallery";

/// A conversation of the viewer's that Grain does not know.
pub fn convo_not_found() -> Failure {
    let why = "no conversation of yours is known by that space";
    Failure::new(StatusCode::BAD_REQUEST, "ConvoNotFound", why)
}

/// SQL that holds where `viewer` takes messages from `from`, as its
/// `chatPref` says: from anyone, from those it follows on Grain (where it
/// set none), or from no one.
pub fn takes(viewer: &str, from: &str) -> String {
    format!(
        "CASE coalesce((SELECT p.value FROM preference p WHERE p.did = {viewer} AND p.key = '{ALLOW_INCOMING}'), '\"follows\"')
           WHEN '\"all\"' THEN 1
           WHEN '\"follows\"' THEN EXISTS (SELECT 1 FROM follow f WHERE f.did = {viewer} AND f.subject = {from})
           ELSE 0 END"
    )
}

/// SQL that holds where the conversation `c` (an alias of `chat_convo`)
/// shows at all.
pub fn open(c: &str) -> String {
    format!(
        "({c}.published = 1 AND {c}.refused_at IS NULL AND {}
          AND NOT EXISTS (SELECT 1 FROM chat_label l WHERE l.space = {c}.space
            AND l.subject IN ({c}.space, {c}.authority))
          AND NOT EXISTS (SELECT 1 FROM chat_takedown t WHERE t.space = {c}.space
            AND t.subject = {c}.space))",
        shown(&format!("{c}.authority"))
    )
}

/// SQL that holds where the message `m` (an alias of `chat_message`)
/// counts.
pub fn counted(m: &str) -> String {
    stands(m, MESSAGE)
}

/// SQL that holds where `m`, an alias of a table of an account's records of
/// `collection` in conversations, counts: by [`counted`]'s rules.
fn stands(m: &str, collection: &str) -> String {
    let named =
        format!("({m}.author, {m}.space || '/' || {m}.author || '/{collection}/' || {m}.rkey)");
    format!(
        "(EXISTS (SELECT 1 FROM chat_member a WHERE a.did = {m}.author AND a.space = {m}.space AND a.write = 1)
          AND {}
          AND NOT EXISTS (SELECT 1 FROM chat_label l WHERE l.space = {m}.space AND l.subject IN {named})
          AND NOT EXISTS (SELECT 1 FROM chat_takedown t WHERE t.space = {m}.space AND t.subject IN {named}))",
        shown(&format!("{m}.author"))
    )
}

/// SQL that holds where the conversation `c` (an alias of `chat_convo`)
/// shows to `viewer`, an account in it, by Grain's rules: it started it,
/// wrote in it, or takes messages from the account that did.
pub fn visible(viewer: &str) -> String {
    format!(
        "(c.authority = {viewer}
          OR EXISTS (SELECT 1 FROM chat_message w WHERE w.space = c.space AND w.author = {viewer})
          OR {})",
        takes(viewer, "c.authority")
    )
}

/// SQL that holds where neither `viewer` nor any other account in the
/// conversation `space` blocks the other.
pub fn unblocked_all(viewer: &str, space: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM chat_member o WHERE o.space = {space} AND o.did <> {viewer}
           AND NOT ({}))",
        unblocked("o.did", viewer)
    )
}

/// The accounts in the conversation `?1` it shows to, by the rules every
/// read of it keeps: those the account log tells of a change in it
/// ([`crate::index::log`]).
pub fn showing_sql() -> String {
    format!(
        "SELECT m.did FROM chat_member m JOIN chat_convo c ON c.space = m.space
         WHERE m.space = ?1 AND m.read = 1 AND {} AND {} AND {}",
        open("c"),
        visible("m.did"),
        unblocked_all("m.did", "m.space")
    )
}

/// Whether the message `?1`/`?2`/`?3` counts: no row where the index does
/// not hold it.
pub fn counts_sql() -> String {
    format!(
        "SELECT {} FROM chat_message x WHERE x.space = ?1 AND x.author = ?2 AND x.rkey = ?3",
        counted("x")
    )
}

/// SQL that holds where `viewer` did not leave the conversation `space`,
/// or a message that counts came since, Grain holding it after.
pub fn present(viewer: &str, space: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM chat_left lf WHERE lf.did = {viewer} AND lf.space = {space}
           AND NOT EXISTS (SELECT 1 FROM chat_member lo JOIN chat_message lx
             ON lx.space = lo.space AND lx.author = lo.did
             WHERE lo.space = lf.space AND lx.held_at > lf.left_at AND {}))",
        counted("lx")
    )
}

/// SQL that holds where `viewer` muted the conversation `space`.
fn muted(viewer: &str, space: &str) -> String {
    format!("EXISTS (SELECT 1 FROM chat_muted u WHERE u.did = {viewer} AND u.space = {space})")
}

/// The viewer `?1`'s conversations that show to them, after the cursor
/// `(?2, ?3)`, the one with the newest message first: one they left only
/// once a message came since.
fn list_sql() -> String {
    format!(
        "SELECT m.space, m.last_at FROM chat_member m JOIN chat_convo c ON c.space = m.space
         WHERE m.did = ?1 AND m.read = 1 AND (m.last_at, m.space) < (?2, ?3)
           AND {} AND {} AND {} AND {}
         ORDER BY m.last_at DESC, m.space DESC LIMIT ?4",
        open("c"),
        visible("?1"),
        unblocked_all("?1", "m.space"),
        present("?1", "m.space")
    )
}

/// How many of the viewer `?1`'s conversations that show to them, and
/// that they did not mute, hold a message of another's newer than they
/// read. One they left counts only once a message came since, as leaving
/// marked it read: a message newer than that is one that brings it back.
fn unread_convos_sql() -> String {
    format!(
        "SELECT count(*) FROM chat_member m JOIN chat_convo c ON c.space = m.space
         WHERE m.did = ?1 AND m.read = 1 AND {} AND {} AND {} AND NOT {}
           AND EXISTS (SELECT 1 FROM chat_member o JOIN chat_message x
             ON x.space = o.space AND x.author = o.did
             WHERE o.space = m.space AND o.did <> ?1 AND x.held_at > m.read_at AND {})",
        open("c"),
        visible("?1"),
        unblocked_all("?1", "m.space"),
        muted("?1", "m.space"),
        counted("x")
    )
}

/// The conversation `?1`, where it shows to `?2`, an account in it that
/// may read it, what `?2` last read of it, and whether `?2` muted it.
fn convo_sql() -> String {
    format!(
        "SELECT c.authority, m.read_at, {} FROM chat_convo c JOIN chat_member m
           ON m.did = ?2 AND m.space = c.space AND m.read = 1
         WHERE c.space = ?1 AND {}",
        muted("?2", "c.space"),
        open("c")
    )
}

const MEMBERS_SQL: &str = "SELECT did FROM chat_member WHERE space = ?1 ORDER BY did";

/// How many of the others' messages in `?1` that count are newer than
/// `?3`, what `?2` last read.
fn unread_sql() -> String {
    format!(
        "SELECT count(*) FROM chat_member o JOIN chat_message x
           ON x.space = o.space AND x.author = o.did
         WHERE o.space = ?1 AND o.did <> ?2 AND x.held_at > ?3 AND {}",
        counted("x")
    )
}

/// The messages of `?1` that count, the newest first, after the cursor
/// `(?2, ?3, ?4)`, as `?6` reads them: where it left the conversation,
/// only those Grain held after.
fn messages_sql() -> String {
    format!(
        "SELECT m.author, m.rkey, m.text, m.facets, m.embed, m.sent_at, m.cid FROM chat_message m
         WHERE m.space = ?1 AND (m.sent_at, m.author, m.rkey) < (?2, ?3, ?4) AND {}
           AND m.held_at > coalesce(
             (SELECT lf.left_at FROM chat_left lf WHERE lf.did = ?6 AND lf.space = m.space), '')
         ORDER BY m.sent_at DESC, m.author DESC, m.rkey DESC LIMIT ?5",
        counted("m")
    )
}

/// The reactions that count to each of `?2`, messages of `?1`.
fn reactions_sql() -> String {
    format!(
        "SELECT x.message, x.author, x.rkey, x.value, x.held_at FROM chat_reaction x
         WHERE x.space = ?1 AND x.message IN (SELECT value FROM json_each(?2)) AND {}",
        stands("x", REACTION)
    )
}

/// The galleries of `?1` the viewer `?2` may see: of accounts shown,
/// carrying no label that hides, and of no account either blocks.
fn galleries_sql() -> String {
    format!(
        "SELECT * FROM gallery g WHERE g.uri IN (SELECT value FROM json_each(?1)) AND {} AND {} AND {}",
        shown("g.did"),
        unhidden("g.uri"),
        unblocked("g.did", "?2")
    )
}

/// The accounts in `?1` the message `?2`/`?3` is pushed to, where it
/// counts: each other one that may read it, that it shows to, that
/// neither blocks its author, that did not mute it, and that did not leave
/// it after Grain held the message.
fn recipients_sql() -> String {
    format!(
        "SELECT o.did FROM chat_member o JOIN chat_convo c ON c.space = o.space
           JOIN chat_message x ON x.space = o.space AND x.author = ?2 AND x.rkey = ?3
         WHERE o.space = ?1 AND o.did <> ?2 AND o.read = 1 AND {} AND {} AND {} AND {}
           AND NOT {}
           AND NOT EXISTS (SELECT 1 FROM chat_left lf WHERE lf.did = o.did AND lf.space = o.space
             AND lf.left_at >= x.held_at)",
        open("c"),
        counted("x"),
        unblocked("?2", "o.did"),
        visible("o.did"),
        muted("o.did", "o.space")
    )
}

/// The message `?1`/`?2`/`?3`, if it was sent within `?4` (a modifier of
/// now), as push takes one.
const RECENT_SQL: &str = "SELECT text, embed FROM chat_message
  WHERE space = ?1 AND author = ?2 AND rkey = ?3
    AND sent_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?4)";

/// What a push names its author by: their name, else their handle.
const NAME_SQL: &str = "SELECT coalesce(
    (SELECT display_name FROM profile WHERE did = ?1 AND display_name <> ''),
    (SELECT handle FROM repo WHERE did = ?1))";

/// A message as a row reads.
struct Row {
    author: String,
    rkey: String,
    text: String,
    facets: Option<String>,
    embed: Option<String>,
    sent_at: String,
    cid: String,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        author: r.get(0)?,
        rkey: r.get(1)?,
        text: r.get(2)?,
        facets: r.get(3)?,
        embed: r.get(4)?,
        sent_at: r.get(5)?,
        cid: r.get(6)?,
    })
}

/// The gallery a message's `embed` shares, if it shares one.
fn shared(embed: Option<&str>) -> Option<String> {
    let embed: Value = serde_json::from_str(embed?).ok()?;
    embed["gallery"]["uri"].as_str().map(str::to_string)
}

/// The story a message's `embed` replies to or shares, if it names one:
/// its URI, and whether it shares it (`shared`) rather than replying.
fn replied(embed: Option<&str>) -> Option<(String, bool)> {
    let embed: Value = serde_json::from_str(embed?).ok()?;
    if embed["$type"] != STORY_EMBED {
        return None;
    }
    let uri = embed["uri"].as_str()?.to_string();
    Some((uri, embed["shared"] == true))
}

/// The story at `uri` a message replies to or shares, as the reader may
/// still see it there: as `getStory` answers it to them, the same rules
/// deciding who sees a private account's or a close friends' story, its 24
/// hours past too, as `getArchive` shows an expired story to anyone it
/// shows the account's stories to.
fn replied_view(r: &Reader, uri: &str) -> rusqlite::Result<Option<Value>> {
    crate::read::story::story_view(r, &r.did_uri(uri)?)
}

/// The story at `uri` the viewer replies to, as
/// `social.grain.chat.getStoryReply` answers it: its author, by its URI,
/// none where it names no story; and the story where `viewer` may reply to
/// it, as `getStory` answers it to them, within its 24 hours, and not
/// theirs.
pub fn reply_story(
    r: &Reader,
    viewer: &str,
    uri: &str,
) -> rusqlite::Result<(Option<String>, Option<Value>)> {
    let uri = r.did_uri(uri)?;
    let Some(author) = story_author(&uri) else {
        return Ok((None, None));
    };
    let story = match author == viewer {
        true => None,
        false => crate::read::story::story_view(r, &uri)?.filter(|s| s["expired"] != true),
    };
    Ok((Some(author), story))
}

/// The subject at `uri` `viewer` shares, as
/// `social.grain.chat.getShareTargets` answers it: the `embed` a message
/// sharing it carries, and its page's path on grain.social; none where it
/// is no public gallery shown to `viewer` (as a message sharing it shows
/// it, [`galleries_sql`]), nor a public story shown to them within its 24
/// hours (as `getStory` answers it), of an account neither blocks.
pub fn share_subject(
    r: &Reader,
    viewer: &str,
    uri: &str,
) -> rusqlite::Result<Option<(Value, String)>> {
    let uri = r.did_uri(uri)?;
    let Ok(at) = AtUri::parse(&uri) else {
        return Ok(None);
    };
    let (Some(collection), Some(rkey)) = (at.collection(), at.rkey()) else {
        return Ok(None);
    };
    let (embed, view, kind) = match collection {
        "social.grain.gallery" => {
            let found = r.rows::<Gallery>(&galleries_sql(), params![list(&[&uri]), viewer])?;
            let Some(view) = r.galleries(found)?.pop() else {
                return Ok(None);
            };
            let gallery = json!({"uri": view["uri"], "cid": view["cid"]});
            let embed = json!({"$type": GALLERY_EMBED, "gallery": gallery});
            (embed, view, "gallery")
        }
        STORY => {
            let story = crate::read::story::story_view(r, &uri)?;
            let Some(view) = story.filter(|s| s["expired"] != true) else {
                return Ok(None);
            };
            let blocked = availability::blocked_sql();
            let blocked: bool =
                r.db.query_row(&blocked, [viewer, at.authority()], |x| x.get(0))?;
            if blocked {
                return Ok(None);
            }
            let embed = json!({"$type": STORY_EMBED, "uri": view["uri"], "cid": view["cid"], "shared": true});
            (embed, view, "story")
        }
        _ => return Ok(None),
    };
    // By handle, as grain.social's pages are named, or by DID where it
    // has none that holds.
    let creator = &view["creator"];
    let handle = creator["handle"]
        .as_str()
        .filter(|h| *h != "handle.invalid");
    let who = handle.or(creator["did"].as_str()).unwrap_or(at.authority());
    Ok(Some((embed, format!("profile/{who}/{kind}/{rkey}"))))
}

/// The accounts Share offers `viewer` to send to, best first, before
/// asking whether their PDSes serve spaces, as
/// `social.grain.chat.getShareTargets` lists them: without `q`, the other
/// accounts of their latest one-to-one conversations ([`list_sql`]), then
/// those they follow, the latest followed first; with `q`, those its words
/// match ([`crate::read::graph::found_sql`]). Each once, shown, not
/// `viewer`, and one availability gives no reason against
/// ([`availability::reason`]), with their conversation where they have one
/// that shows to `viewer`. At most `most` are read of each source.
pub fn share_candidates(
    r: &Reader,
    viewer: &str,
    q: Option<&str>,
    most: usize,
) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let most = most as i64;
    let mut dids: Vec<String> = Vec::new();
    // An empty search, as a sheet's box before anything is typed in it,
    // asks for no words.
    match q.filter(|q| !q.trim().is_empty()) {
        Some(q) => {
            let words = crate::read::search::query(q, crate::read::search::Prefix::Every);
            if let Some(words) = words {
                let sql = crate::read::graph::found_sql();
                let found: Vec<(String,)> = r.all(&sql, params![viewer, words, most])?;
                dids.extend(found.into_iter().map(|(did,)| did));
            }
        }
        None => {
            let end = crate::read::PAST_THE_END;
            let convos: Vec<(String, String)> =
                r.all(&list_sql(), params![viewer, end, end, most])?;
            for (space, _) in &convos {
                let members: Vec<(String,)> = r.all(MEMBERS_SQL, [space])?;
                if let [(a,), (b,)] = members.as_slice() {
                    dids.push(if a == viewer { b } else { a }.clone());
                }
            }
            let (follows, _) = crate::read::graph::Way::Following.sql();
            let found: Vec<(String, String, String)> =
                r.all(&follows, params![viewer, viewer, end, end, most])?;
            dids.extend(found.into_iter().map(|(did, _, _)| did));
        }
    }
    let mut once = std::collections::HashSet::new();
    let mut out = Vec::new();
    for did in dids {
        if did == viewer || !once.insert(did.clone()) {
            continue;
        }
        let shown: bool = r.db.query_row(&shown_sql(), [&did], |x| x.get(0))?;
        let (reason, oldest) = availability::reason(r, viewer, &did)?;
        if !shown || reason.is_some() {
            continue;
        }
        let convo = match oldest {
            Some(space) if shows(r, viewer, &space)? => Some(space),
            _ => None,
        };
        out.push((did, convo));
    }
    Ok(out)
}

/// Whether the account `?1` shows.
fn shown_sql() -> String {
    format!("SELECT {}", shown("?1"))
}

/// Whether the conversation `space` shows to `viewer`, as [`convo_view`]
/// answers it.
fn shows(r: &Reader, viewer: &str, space: &str) -> rusqlite::Result<bool> {
    let found: Vec<(String, String, bool)> = r.all(&convo_sql(), [space, viewer])?;
    Ok(!found.is_empty())
}

/// The account whose story `uri` is, by its URI: its space's authority,
/// or its repo's; none where it names no story.
fn story_author(uri: &str) -> Option<String> {
    match crate::index::stories::space_story(uri) {
        Some((_, account, _)) => Some(account),
        None => AtUri::parse(uri)
            .ok()
            .filter(|at| at.collection() == Some(STORY))
            .map(|at| at.authority().to_string()),
    }
}

/// The reactions to each of `messages`, URIs of messages of `space`, as
/// `reactionView`s, by message: the latest Grain held of each account's to
/// one, the oldest first.
fn reactions(
    r: &Reader,
    space: &str,
    messages: &[String],
) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
    let mut stmt = r.db.prepare_cached(&reactions_sql())?;
    let found = stmt.query_map(params![space, list(messages)], |x| {
        Ok([x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?])
    })?;
    let mut found = found.collect::<rusqlite::Result<Vec<[String; 5]>>>()?;
    found.sort_by(|a, b| (&a[4], &a[2]).cmp(&(&b[4], &b[2])));
    let mut by: HashMap<String, Vec<Value>> = HashMap::new();
    for [message, author, rkey, value, _] in found {
        let to = by.entry(message).or_default();
        to.retain(|x| x["author"] != author.as_str());
        let uri = reaction_uri(space, &author, &rkey);
        to.push(json!({"uri": uri, "value": value, "author": author}));
    }
    Ok(by)
}

/// Each of `rows`, messages of `space`, as a `messageView`, as `viewer`
/// sees the galleries they share and the stories they reply to, with the
/// reactions to it.
fn message_views(
    r: &Reader,
    viewer: &str,
    space: &str,
    rows: &[Row],
) -> rusqlite::Result<Vec<Value>> {
    let uris: Vec<String> = rows
        .iter()
        .filter_map(|m| shared(m.embed.as_deref()))
        .collect();
    let mut galleries: HashMap<String, Value> = HashMap::new();
    if !uris.is_empty() {
        let found = r.rows::<Gallery>(&galleries_sql(), params![list(&uris), viewer])?;
        for view in r.galleries(found)? {
            let uri = view["uri"].as_str().unwrap_or_default().to_string();
            galleries.insert(uri, view);
        }
    }
    let mut stories: HashMap<String, Option<Value>> = HashMap::new();
    for (uri, _) in rows.iter().filter_map(|m| replied(m.embed.as_deref())) {
        if let Entry::Vacant(slot) = stories.entry(uri) {
            let view = replied_view(r, slot.key())?;
            slot.insert(view);
        }
    }
    let named: Vec<String> = rows
        .iter()
        .map(|m| message_uri(space, &m.author, &m.rkey))
        .collect();
    let mut reacted = reactions(r, space, &named)?;
    Ok(rows
        .iter()
        .zip(named)
        .map(|(m, uri)| {
            let reactions = reacted.remove(&uri);
            let mut view = json!({
                "uri": uri,
                "cid": m.cid,
                "author": m.author,
                "text": m.text,
                "sentAt": m.sent_at,
            });
            let facets = m.facets.as_deref().map(serde_json::from_str::<Value>);
            if let Some(Ok(facets)) = facets {
                view["facets"] = facets;
            }
            if let Some(reactions) = reactions {
                if let Some(own) = reactions.iter().find(|x| x["author"] == viewer) {
                    view["viewer"] = json!({"reaction": own["uri"]});
                }
                view["reactions"] = reactions.into();
            }
            if let Some(uri) = shared(m.embed.as_deref()) {
                let mut embed =
                    json!({"$type": "social.grain.chat.defs#galleryEmbedView", "uri": uri});
                if let Some(gallery) = galleries.get(&uri) {
                    embed["gallery"] = gallery.clone();
                }
                view["embed"] = embed;
            } else if let Some((uri, shared)) = replied(m.embed.as_deref()) {
                let mut embed =
                    json!({"$type": "social.grain.chat.defs#storyEmbedView", "uri": uri});
                if let Some(Some(story)) = stories.get(&uri) {
                    embed["story"] = story.clone();
                }
                if shared {
                    embed["shared"] = true.into();
                }
                view["embed"] = embed;
            }
            view
        })
        .collect())
}

/// The conversation `space` as `viewer` sees it: a `convoView`, its last
/// message one `viewer` reads ([`messages_sql`]); none where the index
/// does not hold it, it does not show, or `viewer` is not an account in
/// it that may read it. One `viewer` left is answered still, as
/// availability finds it and a report names it.
pub fn convo_view(r: &Reader, viewer: &str, space: &str) -> rusqlite::Result<Option<Value>> {
    let found: Vec<(String, String, bool)> = r.all(&convo_sql(), [space, viewer])?;
    let Some((authority, read_at, muted)) = found.into_iter().next() else {
        return Ok(None);
    };
    let mut members: Vec<(String,)> = r.all(MEMBERS_SQL, [space])?;
    // Its authority first, the others as they sort.
    members.sort_by_key(|(did,)| *did != authority);
    let dids: Vec<&str> = members.iter().map(|(d,)| d.as_str()).collect();
    let mut profiles = r.profiles(&dids)?;
    let views: Vec<Value> = dids.iter().filter_map(|d| profiles.remove(*d)).collect();
    let unread: i64 =
        r.db.query_row(&unread_sql(), params![space, viewer, read_at], |x| x.get(0))?;
    let mut stmt = r.db.prepare_cached(&messages_sql())?;
    let end = crate::read::PAST_THE_END;
    let last = stmt.query_map(params![space, end, "", "", 1, viewer], row)?;
    let last = last.collect::<rusqlite::Result<Vec<Row>>>()?;
    let mut view = json!({"convo": space, "members": views, "unreadCount": unread});
    if muted {
        view["muted"] = true.into();
    }
    if let Some(last) = message_views(r, viewer, space, &last)?.pop() {
        view["lastMessage"] = last;
    }
    Ok(Some(view))
}

/// `social.grain.chat.listConvos`.
pub fn list_convos(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (last_at, space) = p.after(false)?;
    let found: Vec<(String, String)> = r.all(
        &list_sql(),
        params![viewer, last_at, space, limit as i64 + 1],
    )?;
    let (found, cursor) = page(found, limit, |(space, at)| (at.as_str(), space.as_str()));
    let mut convos = Vec::with_capacity(found.len());
    for (space, _) in &found {
        convos.extend(convo_view(r, viewer, space)?);
    }
    let mut out = json!({ "convos": convos });
    if let Some(cursor) = cursor {
        out["cursor"] = cursor.into();
    }
    Ok(out)
}

/// `social.grain.chat.getMessages`: refused for a conversation the viewer
/// may not read, or that does not show, as one Grain does not know.
pub fn get_messages(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let space = p.required("convo")?;
    let convo = convo_view(r, viewer, space)?.ok_or_else(convo_not_found)?;
    let limit = p.limit();
    let (sent_at, author, rkey) = match p.get("cursor") {
        None => (
            crate::read::PAST_THE_END.to_string(),
            String::new(),
            String::new(),
        ),
        Some(cursor) => {
            let malformed = || Failure::invalid("malformed cursor");
            let (sent_at, rest) = cursor.split_once("::").ok_or_else(malformed)?;
            let (author, rkey) = rest.split_once('/').ok_or_else(malformed)?;
            (sent_at.to_string(), author.to_string(), rkey.to_string())
        }
    };
    let mut stmt = r.db.prepare_cached(&messages_sql())?;
    let rows = stmt.query_map(
        params![space, sent_at, author, rkey, limit as i64 + 1, viewer],
        row,
    )?;
    let rows = rows.collect::<rusqlite::Result<Vec<Row>>>()?;
    let keys: Vec<(String, String)> = rows
        .iter()
        .map(|m| (m.sent_at.clone(), format!("{}/{}", m.author, m.rkey)))
        .collect();
    let (_, cursor) = page(keys, limit, |(at, key)| (at.as_str(), key.as_str()));
    let shown = &rows[..rows.len().min(limit)];
    let mut messages = message_views(r, viewer, space, shown)?;
    for message in &mut messages {
        message["convo"] = space.into();
    }
    let mut out = json!({ "convo": convo, "messages": messages });
    if let Some(cursor) = cursor {
        out["cursor"] = cursor.into();
    }
    Ok(out)
}

/// `social.grain.chat.getUnreadCount`.
pub fn get_unread_count(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let count: i64 =
        r.db.query_row(&unread_convos_sql(), [viewer], |x| x.get(0))?;
    Ok(json!({ "count": count }))
}

/// What the message at `uri`, in a conversation, pushes, to whom: none if
/// it is not one the index holds, was not sent within
/// [`crate::push::send::RECENT`], was pushed already, or shows to no one
/// but its author.
pub fn pushes(db: &Connection, uri: &str) -> rusqlite::Result<Vec<(String, Message)>> {
    let at = SpaceRecordUri::parse(uri).ok();
    let ours = |at: &SpaceRecordUri| at.space.kind == super::KIND && at.collection == MESSAGE;
    let Some(at) = at.filter(ours) else {
        return Ok(Vec::new());
    };
    let space = at.space.to_string();
    let found = db
        .query_row(
            RECENT_SQL,
            params![space, at.author, at.rkey, crate::push::send::RECENT],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    let Some((text, embed)) = found else {
        return Ok(Vec::new());
    };
    if !crate::push::send::first_push(db, uri)? {
        return Ok(Vec::new());
    }
    let mut stmt = db.prepare_cached(&recipients_sql())?;
    let recipients = stmt.query_map([&space, &at.author, &at.rkey], |r| r.get::<_, String>(0))?;
    let recipients = recipients.collect::<rusqlite::Result<Vec<String>>>()?;
    if recipients.is_empty() {
        return Ok(Vec::new());
    }
    let name: Option<String> = db.query_row(NAME_SQL, [&at.author], |r| r.get(0))?;
    let story = replied(embed.as_deref());
    let said = grain::lexicon::cut(&text, PUSHED_GRAPHEMES);
    // A reply to a story says so: to its author as theirs. A story or a
    // gallery shared with no word says it was shared.
    let body = |recipient: &str| match &story {
        Some((_, true)) => match text.is_empty() {
            true => "Shared a story".to_string(),
            false => said.to_string(),
        },
        Some((uri, false)) => {
            let whose = match story_author(uri).as_deref() == Some(recipient) {
                true => "your story",
                false => "a story",
            };
            match text.is_empty() {
                true => format!("Replied to {whose}"),
                false => format!("Replied to {whose}: {said}"),
            }
        }
        None => match (text.is_empty(), shared(embed.as_deref())) {
            (true, Some(_)) => "Shared a gallery".to_string(),
            _ => said.to_string(),
        },
    };
    let mut pushes = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let message = Message {
            title: name.as_deref().unwrap_or("Someone").to_string(),
            body: body(&recipient),
            data: [
                ("type".to_string(), "chat-message".to_string()),
                ("uri".to_string(), space.clone()),
            ]
            .into(),
            badge: Some(crate::read::notification::unread_count(db, &recipient)?),
        };
        pushes.push((recipient, message));
    }
    Ok(pushes)
}

/// The queries the reads of conversations run, for the plans' test.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        list_sql(),
        unread_convos_sql(),
        convo_sql(),
        unread_sql(),
        messages_sql(),
        reactions_sql(),
        galleries_sql(),
        recipients_sql(),
        availability::pair_sql(),
        availability::blocked_sql(),
        availability::accepted_sql(),
        MEMBERS_SQL.to_string(),
        RECENT_SQL.to_string(),
        NAME_SQL.to_string(),
        shown_sql(),
    ]
}

/// Whether the viewer can message an account, as
/// `social.grain.chat.getConvoAvailability` answers it, less whether both
/// their PDSes serve spaces, which asks the network.
pub mod availability {
    use super::*;

    /// The conversations that show which `?1` and `?2` are both in, when
    /// each was first held, and how many accounts are in each.
    pub fn pair_sql() -> String {
        format!(
            "SELECT m.space, c.held_at, (SELECT count(*) FROM chat_member n WHERE n.space = m.space)
             FROM chat_member m JOIN chat_convo c ON c.space = m.space
               JOIN chat_member o ON o.did = ?2 AND o.space = m.space
             WHERE m.did = ?1 AND {}",
            open("c")
        )
    }

    /// Whether either of `?1` and `?2` blocks the other.
    pub fn blocked_sql() -> String {
        format!("SELECT NOT ({})", unblocked("?1", "?2"))
    }

    /// Whether `?2` takes messages from `?1`, or, in the conversation
    /// `?3`, started it or wrote in it.
    pub fn accepted_sql() -> String {
        format!(
            "SELECT {} OR EXISTS (SELECT 1 FROM chat_convo WHERE space = ?3 AND authority = ?2)
               OR EXISTS (SELECT 1 FROM chat_message WHERE space = ?3 AND author = ?2)",
            takes("?2", "?1")
        )
    }

    /// What availability says before asking whether both PDSes serve
    /// spaces: why `viewer` cannot message `member`, if it cannot, and
    /// their conversation, the oldest of one to one, as `viewer` sees it.
    pub fn standing(
        r: &Reader,
        viewer: &str,
        member: &str,
    ) -> rusqlite::Result<(Option<&'static str>, Option<Value>)> {
        let (reason, oldest) = reason(r, viewer, member)?;
        let convo = match &oldest {
            Some(space) => convo_view(r, viewer, space)?,
            None => None,
        };
        Ok((reason, convo))
    }

    /// [`standing`], its conversation by its space alone, as it may not
    /// show to `viewer`.
    pub fn reason(
        r: &Reader,
        viewer: &str,
        member: &str,
    ) -> rusqlite::Result<(Option<&'static str>, Option<String>)> {
        if viewer == member {
            return Ok((Some("self"), None));
        }
        let pairs: Vec<(String, String, i64)> = r.all(&pair_sql(), [viewer, member])?;
        let oldest = pairs
            .into_iter()
            .filter(|(_, _, accounts)| *accounts == 2)
            .min_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)))
            .map(|(space, _, _)| space);
        let blocked: bool =
            r.db.query_row(&blocked_sql(), [viewer, member], |x| x.get(0))?;
        if blocked {
            return Ok((Some("blocked"), oldest));
        }
        let space = oldest.as_deref().unwrap_or_default();
        let accepted: bool =
            r.db.query_row(&accepted_sql(), [viewer, member, space], |x| x.get(0))?;
        if !accepted {
            return Ok((Some("notAccepted"), oldest));
        }
        Ok((None, oldest))
    }
}
