//! `social.grain.graph.*`: who follows an account, whom it follows, and
//! which of its followers the viewer follows too; and whom the viewer
//! blocked and muted.
//!
//! Lists of accounts leave out those not shown and those that block, or
//! are blocked by, the viewer; not those the viewer muted. Each page holds
//! an account once, however many records it holds for the one follow.
//!
//! The viewer's own blocks and mutes list every one, shown or not, so
//! that each can be taken back: a block by its record, the latest first,
//! a mute as the index keeps it ([`crate::graph`]).
//!
//! A private account's follow requests ([`get_follow_requests`]) are the
//! follows of it by accounts its space's member list does not name, that
//! it has not denied since they followed, of those shown and unblocked.
//! A follow counts in its followers, and in whom its author follows, once
//! approved ([`crate::index::private::counts`]): neither lists a request.
//!
//! An account's close friends ([`get_close_friends`]) are the members its
//! close friends' space names writing and not reading
//! ([`crate::index::private::friend`]), told to it alone; each account a
//! list names says, to the viewer, whether it is one of theirs.

use super::moderation::{shown, unblocked};
use super::search::Prefix;
use super::views::{put, put_avatar};
use super::{Params, Reader, list, page};
use crate::index::private::close_friends;
use crate::xrpc::Failure;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Of `?2`, a JSON array of DIDs, those on `?1`'s close friends list,
/// where its close friends stand.
fn friends_among_sql() -> String {
    format!(
        "SELECT m.did FROM friends_member m
         WHERE m.account = ?1 AND m.did IN (SELECT value FROM json_each(?2))
           AND m.did <> m.account AND m.write = 1 AND m.read = 0 AND {}",
        close_friends("?1")
    )
}

/// Each of `dids`, in order and once, as a list's item: who it is, and,
/// where there is a viewer, whether they follow it, and whether it is on
/// their close friends list.
pub fn accounts(r: &Reader, dids: &[&str]) -> rusqlite::Result<Vec<Value>> {
    let mut once: Vec<&str> = Vec::new();
    for did in dids {
        if !once.contains(did) {
            once.push(did);
        }
    }
    let actors = r.actors(&once)?;
    let follows: HashMap<String, String> = r
        .all::<(String, String)>(
            "SELECT subject, uri FROM follow WHERE did = ?1 AND subject IN (SELECT value FROM json_each(?2))
             ORDER BY uri DESC",
            params![r.viewer, list(&once)],
        )?
        .into_iter()
        .collect();
    let friends: Vec<(String,)> = r.all(&friends_among_sql(), params![r.viewer, list(&once)])?;
    Ok(once
        .iter()
        .map(|did| {
            let actor = &actors[*did];
            let mut item = json!({"did": did, "handle": actor.handle});
            if let Some(p) = &actor.profile {
                put(&mut item, "displayName", p.record.display_name.clone());
                put(&mut item, "description", p.record.description.clone());
                put_avatar(&mut item, r.cdn, did, p.record.avatar.as_ref());
            }
            if r.viewer.is_some() {
                let mut viewer = json!({});
                put(&mut viewer, "following", follows.get(*did).cloned());
                let friend = friends.iter().any(|(f,)| f == *did);
                put(&mut viewer, "closeFriend", friend.then_some(true));
                item["viewer"] = viewer;
            }
            item
        })
        .collect())
}

/// Which way a list of follows runs: to an account, or from it.
#[derive(Clone, Copy)]
pub enum Way {
    Followers,
    Following,
}

impl Way {
    /// The column naming the account listed, and the one naming the
    /// account the list is of.
    fn columns(self) -> (&'static str, &'static str) {
        match self {
            Way::Followers => ("did", "subject"),
            Way::Following => ("subject", "did"),
        }
    }

    /// A page of the accounts listed, the latest follow first, and how
    /// many they are in all, of follows that count.
    pub fn sql(self) -> (String, String) {
        let (listed, of) = self.columns();
        let filter = format!(
            "f.{of} = ?1 AND {} AND {} AND {}",
            shown(&format!("f.{listed}")),
            unblocked(&format!("f.{listed}"), "?2"),
            crate::index::private::counts("f"),
        );
        let rows = format!(
            "SELECT f.{listed}, f.created_at, f.uri FROM follow f WHERE {filter}
               AND (f.created_at, f.uri) < (?3, ?4) ORDER BY f.created_at DESC, f.uri DESC LIMIT ?5"
        );
        let count = format!("SELECT count(DISTINCT f.{listed}) FROM follow f WHERE {filter}");
        (rows, count)
    }
}

fn listing(r: &Reader, p: &Params, way: Way) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let (rows_sql, count_sql) = way.sql();
    let rows: Vec<(String, String, String)> = r.all(
        &rows_sql,
        params![did, r.viewer, at, after, (limit + 1) as i64],
    )?;
    let total: i64 =
        r.db.query_row(&count_sql, params![did, r.viewer], |row| row.get(0))?;
    let (rows, cursor) = page(rows, limit, |(_, at, uri)| (at.as_str(), uri.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _, _)| did.as_str()).collect();
    let mut items = accounts(r, &dids)?;
    if matches!(way, Way::Followers) && r.viewer == Some(did.as_str()) {
        approve(r, &did, &mut items)?;
    }
    let mut answer = json!({"totalCount": total, "items": items});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// Whether `?1` is private ([`crate::index::private::private`]).
fn private_sql() -> String {
    format!("SELECT {}", crate::index::private::private("?1"))
}

/// Of `?2`, a JSON array of DIDs, those `?1`'s space's member list names
/// reading.
const APPROVED_SQL: &str = "SELECT did FROM private_member
  WHERE account = ?1 AND read = 1 AND did IN (SELECT value FROM json_each(?2))";

/// Marks each of `items`, followers of `did`, the viewer, `approved`
/// where its space's member list names it reading, as Remove follower
/// is offered on. Nothing where `did` is not private.
fn approve(r: &Reader, did: &str, items: &mut [Value]) -> rusqlite::Result<()> {
    if !r
        .db
        .query_row(&private_sql(), [did], |row| row.get::<_, bool>(0))?
    {
        return Ok(());
    }
    let dids: Vec<&str> = items.iter().filter_map(|i| i["did"].as_str()).collect();
    let approved: Vec<(String,)> = r.all(APPROVED_SQL, params![did, list(&dids)])?;
    for item in items.iter_mut() {
        let reading = approved.iter().any(|(a,)| item["did"] == a.as_str());
        item["approved"] = reading.into();
    }
    Ok(())
}

/// `social.grain.graph.getFollowers`: of the viewer's own, where it is
/// private, whether each is approved.
pub fn get_followers(r: &Reader, p: &Params) -> Result<Value, Failure> {
    listing(r, p, Way::Followers)
}

/// `social.grain.graph.getFollowing`.
pub fn get_following(r: &Reader, p: &Params) -> Result<Value, Failure> {
    listing(r, p, Way::Following)
}

/// The followers of `?1` the viewer `?2` follows, the latest follow
/// first, one row an account, of follows that count both ways.
pub fn known_sql() -> String {
    format!(
        "SELECT f.did FROM follow f JOIN follow v ON v.did = ?2 AND v.subject = f.did
         WHERE f.subject = ?1 AND {} AND {} AND {} AND {}
         GROUP BY f.did ORDER BY max(f.created_at) DESC, f.did LIMIT ?3",
        shown("f.did"),
        unblocked("f.did", "?2"),
        crate::index::private::counts("f"),
        crate::index::private::counts("v"),
    )
}

/// `social.grain.graph.getKnownFollowers`: of an account's followers,
/// those the viewer follows, which only an account may ask.
pub fn get_known_followers(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let viewer = r.signed_in()?;
    let limit = p.limit();
    if did == viewer {
        return Ok(json!({ "items": [] }));
    }
    let known: Vec<(String,)> = r.all(&known_sql(), params![did, viewer, limit as i64])?;
    let dids: Vec<&str> = known.iter().map(|(d,)| d.as_str()).collect();
    let mut items = accounts(r, &dids)?;
    for item in items.iter_mut().filter_map(Value::as_object_mut) {
        item.remove("viewer");
    }
    Ok(json!({ "items": items }))
}

/// The follow requests of `?1`, a private account
/// ([`crate::index::private::private`]): the latest follow of it by each
/// account shown, neither blocking the other, that its space's member list
/// does not name, and that it did not deny
/// ([`crate::graph::deny_follow_request`]) since that follow was made, by
/// the earlier of when its record says and when the index first held it,
/// so that no clock set back or ahead outlasts a denial. The latest first,
/// after the cursor's `?2` and `?3`.
pub fn requests_sql() -> String {
    format!(
        "SELECT f.did, f.created_at, f.uri FROM follow f
         WHERE f.subject = ?1 AND {} AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM follow g WHERE g.did = f.did AND g.subject = ?1
             AND (g.created_at, g.uri) > (f.created_at, f.uri))
           AND NOT EXISTS (SELECT 1 FROM private_member m WHERE m.account = ?1 AND m.did = f.did)
           AND NOT EXISTS (SELECT 1 FROM follow_denied d WHERE d.did = ?1 AND d.follower = f.did
             AND d.created_at >= min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', f.created_at),
               f.indexed_at), f.indexed_at))
           AND (f.created_at, f.uri) < (?2, ?3)
         ORDER BY f.created_at DESC, f.uri DESC LIMIT ?4",
        crate::index::private::private("?1"),
        shown("f.did"),
        unblocked("f.did", "?1"),
    )
}

/// `social.grain.graph.getFollowRequests`: the viewer's follow requests,
/// none where it is not private, which only an account may ask: an
/// account following it twice once, by its latest follow.
pub fn get_follow_requests(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let (sql, more) = (requests_sql(), (limit + 1) as i64);
    let rows: Vec<(String, String, String)> = r.all(&sql, params![viewer, at, after, more])?;
    let (rows, cursor) = page(rows, limit, |(_, at, uri)| (at.as_str(), uri.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _, _)| did.as_str()).collect();
    let mut items = named(r, &dids)?;
    for (item, (_, created_at, uri)) in items.iter_mut().zip(&rows) {
        item["follow"] = uri.as_str().into();
        item["createdAt"] = created_at.as_str().into();
    }
    let mut answer = json!({ "items": items });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The followers of `?1` its space's member list does not name, each
/// once, by DID after the cursor's `?2`, `?3` of them: those going private
/// puts in its space, reading and writing, so that it keeps them, as on
/// Instagram. Of those shown and neither blocking it, and none it denied
/// or removed since they followed, as [`requests_sql`] judges a denial.
/// Ordered by DID, so that a page put in its member list while the next
/// is read moves no one past the cursor.
pub fn keep_sql() -> String {
    format!(
        "SELECT DISTINCT f.did FROM follow f
         WHERE f.subject = ?1 AND f.did <> ?1 AND f.did > ?2 AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM private_member m WHERE m.account = ?1 AND m.did = f.did)
           AND NOT EXISTS (SELECT 1 FROM follow_denied d WHERE d.did = ?1 AND d.follower = f.did
             AND d.created_at >= min(coalesce(strftime('%Y-%m-%dT%H:%M:%fZ', f.created_at),
               f.indexed_at), f.indexed_at))
         ORDER BY f.did LIMIT ?3",
        shown("f.did"),
        unblocked("f.did", "?1"),
    )
}

/// `social.grain.graph.getFollowersToKeep`: the viewer's followers its
/// space's member list does not name ([`keep_sql`]), which only an account
/// may ask, public or private, a space or none yet: what HUD's goPrivate
/// job pages through to put them in it.
pub fn get_followers_to_keep(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (after, _) = p.after(true)?;
    let more = (limit + 1) as i64;
    let rows: Vec<(String,)> = r.all(&keep_sql(), params![viewer, after, more])?;
    let (rows, cursor) = page(rows, limit, |(did,)| (did.as_str(), did.as_str()));
    let items: Vec<Value> = rows.iter().map(|(did,)| json!({ "did": did })).collect();
    let mut answer = json!({ "items": items });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The blocks `?1` made, the latest first, after the cursor's `?2` and
/// `?3`.
pub const BLOCKS_SQL: &str = "SELECT subject, created_at, uri FROM block
     WHERE did = ?1 AND (created_at, uri) < (?2, ?3)
     ORDER BY created_at DESC, uri DESC LIMIT ?4";

/// The viewer `?1`'s close friends, where its close friends stand: the
/// members its space names writing and not reading, shown, by DID after
/// the cursor's `?2`, `?3` of them.
pub fn close_friends_sql() -> String {
    format!(
        "SELECT m.did FROM friends_member m
         WHERE m.account = ?1 AND m.did > ?2 AND m.did <> m.account
           AND m.write = 1 AND m.read = 0 AND {} AND {}
         ORDER BY m.did LIMIT ?3",
        close_friends("?1"),
        shown("m.did"),
    )
}

/// How many accounts a search of `getCloseFriends` finds to add.
const MATCHES: i64 = 25;

/// The accounts `?1` may find whose profile's words match `?2`, best
/// first, `?3` of them: shown, not `?1`, no group, neither blocking the
/// other, and where `gate` holds.
fn matching(gate: &str) -> String {
    format!(
        "SELECT p.did FROM profile_search JOIN search_doc d ON d.id = profile_search.rowid
         JOIN profile p ON p.uri = d.uri
         WHERE profile_search MATCH ?2 AND p.did <> ?1
           AND NOT EXISTS (SELECT 1 FROM group_view g WHERE g.did = p.did)
           AND {gate} AND {} AND {}
         ORDER BY profile_search.rank, p.did LIMIT ?3",
        shown("p.did"),
        unblocked("p.did", "?1"),
    )
}

/// The accounts the viewer `?1` may put on its close friends list whose
/// profile's words match `?2`, best first, `?3` of them ([`matching`]),
/// behind the `closeFriends` flag.
pub fn matches_sql() -> String {
    matching(&crate::flags::gate(crate::flags::CLOSE_FRIENDS, "?1"))
}

/// The accounts the viewer `?1` finds whose profile's words match `?2`,
/// best first, `?3` of them ([`matching`]), as Share finds whom to send
/// to (`social.grain.chat.getShareTargets`).
pub fn found_sql() -> String {
    matching("1")
}

/// `social.grain.graph.getCloseFriends`: the viewer's close friends, as
/// Grain last read its close friends' space's member list, which only an
/// account may ask, and of itself alone: none where it keeps none, or the
/// `closeFriends` flag is off for it. With `q`, beside them `matches`,
/// the accounts it finds to add, each saying whether it is on the list
/// already: none where `q` holds no word to match.
pub fn get_close_friends(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (after, _) = p.after(true)?;
    let more = (limit + 1) as i64;
    let rows: Vec<(String,)> = r.all(&close_friends_sql(), params![viewer, after, more])?;
    let (rows, cursor) = page(rows, limit, |(did,)| (did.as_str(), did.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did,)| did.as_str()).collect();
    let profiles = r.profiles(&dids)?;
    let friends: Vec<Value> = dids.iter().map(|did| profiles[*did].clone()).collect();
    let mut answer = json!({ "friends": friends });
    put(&mut answer, "cursor", cursor);
    if let Some(q) = p.get("q") {
        let found: Vec<(String,)> = match super::search::query(q, Prefix::Every) {
            Some(words) => r.all(&matches_sql(), params![viewer, words, MATCHES])?,
            None => vec![],
        };
        let dids: Vec<&str> = found.iter().map(|(did,)| did.as_str()).collect();
        answer["matches"] = accounts(r, &dids)?.into();
    }
    Ok(answer)
}

/// The accounts `?1` muted, the latest first, after the cursor's `?2` and
/// `?3`.
pub const MUTES_SQL: &str = "SELECT subject, created_at FROM mute
     WHERE did = ?1 AND (created_at, subject) < (?2, ?3)
     ORDER BY created_at DESC, subject DESC LIMIT ?4";

/// Each of `dids` as a `blockItem` or `muteItem` names it: who it is.
fn named(r: &Reader, dids: &[&str]) -> rusqlite::Result<Vec<Value>> {
    let actors = r.actors(dids)?;
    Ok(dids
        .iter()
        .map(|did| {
            let actor = &actors[*did];
            let mut item = json!({"did": did, "handle": actor.handle});
            if let Some(p) = &actor.profile {
                put(&mut item, "displayName", p.record.display_name.clone());
                put_avatar(&mut item, r.cdn, did, p.record.avatar.as_ref());
            }
            item
        })
        .collect())
}

/// `social.grain.graph.getBlocks`: the accounts the viewer blocked, each
/// with the block's record, which only an account may ask.
pub fn get_blocks(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let rows: Vec<(String, String, String)> =
        r.all(BLOCKS_SQL, params![viewer, at, after, (limit + 1) as i64])?;
    let (rows, cursor) = page(rows, limit, |(_, at, uri)| (at.as_str(), uri.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _, _)| did.as_str()).collect();
    let mut items = named(r, &dids)?;
    for (item, (_, _, uri)) in items.iter_mut().zip(&rows) {
        item["blockUri"] = uri.as_str().into();
    }
    let mut answer = json!({ "items": items });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// `social.grain.graph.getMutes`: the accounts the viewer muted, which
/// only an account may ask.
pub fn get_mutes(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let rows: Vec<(String, String)> =
        r.all(MUTES_SQL, params![viewer, at, after, (limit + 1) as i64])?;
    let (rows, cursor) = page(rows, limit, |(did, at)| (at.as_str(), did.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(did, _)| did.as_str()).collect();
    let mut answer = json!({ "items": named(r, &dids)? });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let (a, b) = Way::Followers.sql();
    let (c, d) = Way::Following.sql();
    vec![
        a,
        b,
        c,
        d,
        known_sql(),
        BLOCKS_SQL.into(),
        MUTES_SQL.into(),
        requests_sql(),
        keep_sql(),
        private_sql(),
        APPROVED_SQL.into(),
        friends_among_sql(),
        close_friends_sql(),
        matches_sql(),
        found_sql(),
    ]
}
