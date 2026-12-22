//! What grain keeps of groups beside their declarations: the session as
//! each group an admin of it gave Grain (`group_session`), each group as
//! grain-serve last read its spaces ([`crate::groups::sync`]), replaced
//! whole on each read or, for its members-only pool, a member's records at
//! a time (the tables of V13, [`super::schema`]), and what each read finds
//! it did to an account since the read before, kept as a notice to it
//! (`group_notice`).

use super::Index;
use grain::session::Session;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::Value;
use std::collections::HashSet;

/// A group, as its spaces say it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub did: String,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// Its avatar's CID, in its meta space.
    pub avatar: Option<String>,
    pub url: Option<String>,
    pub join_policy: Option<String>,
    /// `public`, `members` or `none`, for a group not connected: `members`
    /// where Grain reads its pool, which [`Index::keep_group`] keeps as the
    /// gallery mode an admin of it set ([`Index::set_gallery_mode`]).
    pub galleries: String,
    /// Its members-only pool's space, where it has one.
    pub pool: Option<String>,
    /// Its forum's space on redth.at, where Grain reads one.
    pub forum: Option<String>,
    /// Whether its forum's policy lets anyone read it, as redth.at's public
    /// circles do: its posts are then anyone's who sees the group, else
    /// its members' alone.
    pub forum_public: bool,
    /// Whether Grain reads its forum as the group, with the session an
    /// admin gave it, and so hears of its changes; else as anyone.
    pub forum_as_group: bool,
    /// Whether the group lists a forum (an `org.atgrp.space` in its members
    /// space) that Grain may not read: members-only, and its session not
    /// granted it, as one given before Grain asked.
    pub forum_unread: bool,
    pub member_count: Option<i64>,
    /// Each role's key to `{name, default, actions}`.
    pub roles: Value,
    pub rules: Vec<Rule>,
    pub members: Vec<Member>,
    pub requests: Vec<Request>,
    /// What it labelled: `(subject, value)`.
    pub labels: Vec<(String, String)>,
    /// Whether a read of its meta space as anyone was refused: its face
    /// is its members' alone, and Grain, not connected, read none of it.
    pub meta_refused: bool,
    /// The service its members reach its host at, `<host DID>#atgrp`,
    /// where its host names one ([`crate::groups::host`]).
    pub host: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rule {
    pub uri: String,
    pub title: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Member {
    pub did: String,
    pub handle: Option<String>,
    /// Its roles' keys.
    pub roles: Vec<String>,
    /// Whether it wrote its confirmation in the members space.
    pub confirmed: bool,
    /// Whether its PDS serves spaces.
    pub spaces: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub did: String,
    pub handle: Option<String>,
    pub message: Option<String>,
    pub created_at: String,
}

/// A member's record in a group's members-only pool.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoolRecord {
    pub collection: String,
    pub did: String,
    pub rkey: String,
    pub cid: String,
    pub value: Value,
    pub created_at: String,
}

/// A member's post with pictures in a group's forum on redth.at
/// (`at.redth.forum.post`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForumPost {
    pub did: String,
    pub rkey: String,
    pub cid: String,
    pub value: Value,
    pub created_at: String,
}

/// The session as a group Grain keeps, as its admin approved it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSession {
    pub session: Session,
    /// What its host granted.
    pub scope: String,
    /// The member who approved it, where the host says.
    pub member: Option<String>,
    pub connected_at: String,
}

const DROPS: [&str; 5] = [
    "DELETE FROM group_view WHERE did = ?1",
    "DELETE FROM group_rule WHERE group_did = ?1",
    "DELETE FROM group_member WHERE group_did = ?1",
    "DELETE FROM group_request WHERE group_did = ?1",
    "DELETE FROM group_label WHERE group_did = ?1",
];

const DROP_POOL: &str = "DELETE FROM pool_record WHERE group_did = ?1";

const DROP_FORUM: &str = "DELETE FROM forum_post WHERE group_did = ?1";

const KEEP_POOL_RECORD: &str = "INSERT OR REPLACE INTO pool_record
      (group_did, collection, did, rkey, cid, value, created_at)
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";

/// Ranks `?1` for browsing (`group_view.rank_at`), `?2` being now: when a
/// member last shared a gallery in it, moved later by a few days for each
/// doubling of the members who shared one in the fortnight up to then,
/// so a group many share in stays ahead of one where a single gallery was
/// posted a little later, and either falls behind as it goes quiet.
/// A gallery counts as the group's feed and page show it, from the earlier
/// of its `createdAt` and when the index held it (a pool's, of now), so a
/// clock set ahead cannot pin a group to the top. A group no member shared
/// in ranks `''`, last.
const RANK: &str = "UPDATE group_view SET rank_at = coalesce((
      SELECT strftime('%Y-%m-%dT%H:%M:%fZ', latest, '+' || CASE
          WHEN n >= 16 THEN 8 WHEN n >= 8 THEN 6 WHEN n >= 4 THEN 4 WHEN n >= 2 THEN 2 ELSE 0
        END || ' days')
      FROM (SELECT latest, (SELECT count(DISTINCT did) FROM (SHARED)
          WHERE at >= strftime('%Y-%m-%dT%H:%M:%fZ', latest, '-14 days')) AS n
        FROM (SELECT max(at) AS latest FROM (SHARED)))
    ), '') WHERE did = ?1";

/// [`RANK`], the galleries shared in `?1` in its place, each its author
/// (`did`) and when (`at`): its pool's and its public ones.
fn rank_sql() -> String {
    use crate::read::{feed::listed, group};
    let shared = format!(
        "SELECT p.did, min(p.created_at, ?2) AS at FROM pool_record p
           WHERE p.group_did = ?1 AND p.collection = 'social.grain.gallery' AND {}
         UNION ALL
         SELECT s.did, min(s.created_at, s.indexed_at) AS at
           FROM group_submission s JOIN gallery g ON g.uri = s.gallery
           WHERE s.group_did = ?1 AND g.did = s.did AND {} AND {}",
        group::pooled_by("p"),
        group::pooled("s"),
        listed("g"),
    );
    RANK.replace("SHARED", &shared)
}

/// Ranks `group` again ([`RANK`]), as what was shared in it changed.
pub(super) fn rerank(db: &rusqlite::Connection, group: &str) -> rusqlite::Result<()> {
    static SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(rank_sql);
    db.prepare_cached(&SQL)?
        .execute([group, &grain::keys::now_iso()])?;
    Ok(())
}

/// The group the submission at `uri` names, as the index holds it.
pub(super) fn submission_group(
    db: &rusqlite::Connection,
    uri: &str,
) -> rusqlite::Result<Option<String>> {
    let sql = "SELECT group_did FROM group_submission WHERE uri = ?1";
    db.prepare_cached(sql)?
        .query_row([uri], |r| r.get(0))
        .optional()
}

fn keep_pool_record(tx: &Transaction, group: &str, r: &PoolRecord) -> rusqlite::Result<usize> {
    let value = r.value.to_string();
    let row = params![
        group,
        r.collection,
        r.did,
        r.rkey,
        r.cid,
        value,
        r.created_at
    ];
    tx.prepare_cached(KEEP_POOL_RECORD)?.execute(row)
}

impl Index {
    /// Every group the backstop reads: each that declared itself one, each
    /// the index keeps, declared or not, as a group whose face is its
    /// members' alone declares nothing, and each Grain is connected to,
    /// as one forgotten while its host had it switched off is.
    pub fn group_dids(&self) -> rusqlite::Result<Vec<String>> {
        let db = self.reading();
        let sql = "SELECT did FROM group_declaration UNION SELECT did FROM group_view
                   UNION SELECT did FROM group_session
                   -- scans: group_declaration, group_view, group_session, as the groups' backstop reads every group, a row each";
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([], |r| r.get(0))?;
        dids.collect()
    }

    /// The DIDs that declared themselves groups which grain-serve has not
    /// read since: new, or declared again, as a group whose face is
    /// anyone's again is.
    pub fn unread_group_dids(&self) -> rusqlite::Result<Vec<String>> {
        let db = self.reading();
        let sql = "SELECT DISTINCT d.did FROM group_declaration d
                   WHERE NOT EXISTS (SELECT 1 FROM group_view v
                     WHERE v.did = d.did AND v.synced_at >= d.indexed_at)
                   -- scans: group_declaration, as new groups are looked for every minute and as a declaration arrives, a row each";
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([], |r| r.get(0))?;
        dids.collect()
    }

    /// Until a live path keeps a group's declaration, new or changed
    /// ([`Index::kept`]): at once where one did since the last wait.
    pub async fn declared(&self) {
        self.declared.notified().await
    }

    /// The members-only pool of `did`, as last read.
    pub fn group_pool(&self, did: &str) -> rusqlite::Result<Option<String>> {
        let db = self.reading();
        let sql = "SELECT pool FROM group_view WHERE did = ?1";
        let pool = db.prepare_cached(sql)?.query_row([did], |r| r.get(0));
        Ok(pool.optional()?.flatten())
    }

    /// The forum on redth.at of `did` that Grain reads as the group, and
    /// is told of the changes of, as last read.
    pub fn heard_forum(&self, did: &str) -> rusqlite::Result<Option<String>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT forum FROM group_view WHERE did = ?1 AND forum_as_group = 1";
        let forum = db.prepare_cached(sql)?.query_row([did], |r| r.get(0));
        Ok(forum.optional()?.flatten())
    }

    /// Keeps `group` as its spaces now say it is, in place of what was,
    /// with a notice of what it did since ([`notices`]).
    pub fn keep_group(&self, group: &Group) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let g = group.did.as_str();
        let now = grain::keys::now_iso();
        notices(&tx, group, &now)?;
        for drop in DROPS {
            tx.execute(drop, [g])?;
        }
        // Its members' records are kept apart ([`Index::keep_pool_repo`]),
        // while it has a pool Grain reads.
        if group.pool.is_none() {
            tx.execute(DROP_POOL, [g])?;
            // A pool its host no longer has takes the group's gallery mode
            // with it: one made again starts members-only. A group not
            // connected says nothing of its pool, and keeps its mode.
            if group.galleries != "none" {
                let dropped = "DELETE FROM group_galleries WHERE group_did = ?1";
                tx.execute(dropped, [g])?;
            }
        }
        // Its members' posts on redth.at, the same, while Grain reads its
        // forum.
        if group.forum.is_none() {
            tx.execute(DROP_FORUM, [g])?;
        }
        // A group with a pool is members-only unless an admin made it
        // public since: the pool stays, whichever they chose.
        let chosen = "SELECT galleries FROM group_galleries WHERE group_did = ?1";
        let chosen: Option<String> = match group.pool {
            Some(_) => tx
                .prepare_cached(chosen)?
                .query_row([g], |r| r.get(0))
                .optional()?,
            None => None,
        };
        let galleries = chosen.as_deref().unwrap_or(&group.galleries);
        tx.execute(
            "INSERT INTO group_view (did, handle, display_name, description, avatar, url,
               join_policy, galleries, pool, member_count, roles, synced_at, meta_refused,
               host, forum, forum_public, forum_as_group, forum_unread)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
               ?17, ?18)",
            params![
                g,
                group.handle,
                group.display_name,
                group.description,
                group.avatar,
                group.url,
                group.join_policy,
                galleries,
                group.pool,
                group.member_count,
                group.roles.to_string(),
                now,
                group.meta_refused,
                group.host,
                group.forum,
                group.forum_public,
                group.forum_as_group,
                group.forum_unread,
            ],
        )?;
        for (i, r) in group.rules.iter().enumerate() {
            tx.execute(
                "INSERT OR REPLACE INTO group_rule (group_did, position, uri, title, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![g, i as i64 + 1, r.uri, r.title, r.text],
            )?;
        }
        for m in &group.members {
            let roles = Value::from(m.roles.clone()).to_string();
            tx.execute(
                "INSERT OR REPLACE INTO group_member
                   (group_did, did, handle, roles, confirmed, spaces)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![g, m.did, m.handle, roles, m.confirmed, m.spaces],
            )?;
        }
        for r in &group.requests {
            tx.execute(
                "INSERT OR REPLACE INTO group_request (group_did, did, handle, message, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![g, r.did, r.handle, r.message, r.created_at],
            )?;
        }
        for (uri, val) in &group.labels {
            tx.execute(
                "INSERT OR IGNORE INTO group_label (group_did, uri, val) VALUES (?1, ?2, ?3)",
                params![g, uri, val],
            )?;
        }
        rerank(&tx, g)?;
        tx.commit()
    }

    /// Keeps `mode`, `members` or `public`, as the gallery mode `did`, an
    /// admin of `group`, set for it, which counts while it has a pool: at
    /// once, if it has one now. Whether it has one.
    pub fn set_gallery_mode(&self, group: &str, mode: &str, did: &str) -> rusqlite::Result<bool> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO group_galleries (group_did, galleries, did, set_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![group, mode, did, grain::keys::now_iso()],
        )?;
        let pooled = "UPDATE group_view SET galleries = ?2 WHERE did = ?1 AND pool IS NOT NULL";
        let changed = tx.execute(pooled, [group, mode])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Keeps `records` as `did`'s in `group`'s pool, in place of what was
    /// kept of theirs there: none for a member gone from it.
    pub fn keep_pool_repo(
        &self,
        group: &str,
        did: &str,
        records: &[PoolRecord],
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM pool_record WHERE did = ?2 AND group_did = ?1",
            [group, did],
        )?;
        for r in records {
            keep_pool_record(&tx, group, r)?;
        }
        rerank(&tx, group)?;
        tx.commit()
    }

    /// The members whose records in `group`'s pool are kept, writers now
    /// or not.
    pub fn pool_repos(&self, group: &str) -> rusqlite::Result<Vec<String>> {
        let db = self.reading();
        let sql = "SELECT DISTINCT did FROM pool_record WHERE group_did = ?1";
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([group], |r| r.get(0))?;
        dids.collect()
    }

    /// Keeps `posts` as `did`'s with pictures in `group`'s forum on
    /// redth.at, in place of what was kept of theirs there.
    pub fn keep_forum_repo(
        &self,
        group: &str,
        did: &str,
        posts: &[ForumPost],
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM forum_post WHERE group_did = ?1 AND did = ?2",
            [group, did],
        )?;
        let keep = "INSERT INTO forum_post (group_did, did, rkey, cid, value, created_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
        for p in posts {
            let value = p.value.to_string();
            let row = params![group, p.did, p.rkey, p.cid, value, p.created_at];
            tx.prepare_cached(keep)?.execute(row)?;
        }
        tx.commit()
    }

    /// The writers whose posts in `group`'s forum are kept, writers now or
    /// not.
    pub fn forum_repos(&self, group: &str) -> rusqlite::Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT DISTINCT did FROM forum_post WHERE group_did = ?1";
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([group], |r| r.get(0))?;
        dids.collect()
    }

    /// Forgets what was kept of `group`, whose host says it is no group,
    /// or switched off: all but its session.
    pub fn forget_group(&self, group: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for drop in DROPS.iter().chain([&DROP_POOL, &DROP_FORUM]) {
            tx.execute(drop, [group])?;
        }
        tx.commit()
    }

    /// Whether the index keeps a group `did`, as its spaces last said.
    pub fn keeps_group(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.reading();
        let mut stmt = db.prepare_cached("SELECT 1 FROM group_view WHERE did = ?1")?;
        stmt.exists([did])
    }

    /// The session as `did`, a group, that Grain keeps; none for a group
    /// not connected, or a row that does not read as a session.
    pub fn group_session(&self, did: &str) -> rusqlite::Result<Option<GroupSession>> {
        let db = self.reading();
        let sql = "SELECT session, scope, member, connected_at FROM group_session WHERE did = ?1";
        let mut stmt = db.prepare_cached(sql)?;
        let found = stmt.query_row([did], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
        let row: Option<(String, String, Option<String>, String)> = found.optional()?;
        Ok(row.and_then(|(session, scope, member, connected_at)| {
            Some(GroupSession {
                session: serde_json::from_str(&session).ok()?,
                scope,
                member,
                connected_at,
            })
        }))
    }

    /// Every group Grain keeps a session as.
    pub fn connected_groups(&self) -> rusqlite::Result<Vec<String>> {
        let db = self.reading();
        let sql = "SELECT did FROM group_session
                   -- scans: group_session, as its sessions are renewed every minute, a row each";
        let mut stmt = db.prepare_cached(sql)?;
        let dids = stmt.query_map([], |r| r.get(0))?;
        dids.collect()
    }

    /// Keeps `session`, newly approved as its group with `scope` by
    /// `member`, over any kept before.
    pub fn connect_group(
        &self,
        session: &Session,
        scope: &str,
        member: Option<&str>,
    ) -> rusqlite::Result<()> {
        let json = serde_json::to_string(session).expect("a session serializes");
        let now = grain::keys::now_iso();
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO group_session
               (did, session, scope, member, connected_at, refreshed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![session.did, json, scope, member, now],
        )?;
        Ok(())
    }

    /// Keeps `session`, refreshed, over the one kept as its group;
    /// whether there was one to keep it over. One ended while it was
    /// refreshed stays ended.
    pub fn refresh_group_session(&self, session: &Session) -> rusqlite::Result<bool> {
        let json = serde_json::to_string(session).expect("a session serializes");
        let now = grain::keys::now_iso();
        let db = self.db.lock().unwrap();
        let sql = "UPDATE group_session SET session = ?2, refreshed_at = ?3 WHERE did = ?1";
        Ok(db.execute(sql, params![session.did, json, now])? > 0)
    }

    /// Forgets the session as `did`: the group is not connected.
    pub fn disconnect_group(&self, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        Ok(db.execute("DELETE FROM group_session WHERE did = ?1", [did])? > 0)
    }
}

/// What `group`, as its spaces now say it is, did to accounts since it was
/// last kept, each as a notice to the account: it let in one who had asked
/// to join, or anyone into a group not open to all (by its invite, or its
/// admin's word) (`group-admitted`), or put a `!takedown` on a gallery in
/// its pool, or on the submission that put it there (`group-removed`, to
/// the gallery's author). A group kept for the first time, or connected
/// now or before no longer, did nothing new: what Grain could not read
/// before is no news.
fn notices(tx: &Transaction, group: &Group, now: &str) -> rusqlite::Result<()> {
    let g = group.did.as_str();
    let connected = tx
        .prepare_cached("SELECT 1 FROM group_view WHERE did = ?1 AND galleries != 'none'")?
        .exists([g])?;
    if !connected || group.galleries == "none" {
        return Ok(());
    }
    let column = |sql: &str| -> rusqlite::Result<HashSet<String>> {
        let mut stmt = tx.prepare_cached(sql)?;
        let rows = stmt.query_map([g], |r| r.get(0))?;
        rows.collect()
    };
    let members = column("SELECT did FROM group_member WHERE group_did = ?1")?;
    let waiting = column("SELECT did FROM group_request WHERE group_did = ?1")?;
    let removed = column("SELECT uri FROM group_label WHERE group_did = ?1 AND val = '!takedown'")?;
    let open = group.join_policy.as_deref() == Some("open");
    let notice = "INSERT OR REPLACE INTO group_notice
          (recipient, uri, did, reason, on_uri, created_at, indexed_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)";
    for m in &group.members {
        if !members.contains(&m.did) && (waiting.contains(&m.did) || !open) {
            let space = grain::space::space(g, grain::space::MEMBERS);
            let uri = grain::space::record(&space, g, "org.atgrp.membership", &m.did);
            let on: Option<&str> = None;
            tx.execute(notice, params![m.did, uri, g, "group-admitted", on, now])?;
            super::log::notified(tx, &uri)?;
        }
    }
    for (uri, val) in &group.labels {
        if val != "!takedown" || removed.contains(uri) {
            continue;
        }
        let submitted = "SELECT gallery FROM group_submission WHERE uri = ?1";
        let gallery: Option<String> = match super::record_uri(uri) {
            Some((_, "social.grain.gallery", _)) => Some(uri.clone()),
            Some((_, "social.grain.group.submission", _)) => {
                let found = tx.prepare_cached(submitted)?.query_row([uri], |r| r.get(0));
                found.optional()?
            }
            _ => None,
        };
        let author = |g: String| Some((super::record_uri(&g)?.0.to_string(), g));
        let Some((author, gallery)) = gallery.and_then(author) else {
            continue;
        };
        // Named as the label the group wrote, which lives in one of its
        // spaces under a name no AT URI holds.
        let uri = format!("at://{g}/com.atproto.label.record/{}", grain::keys::tid());
        let params = params![author, uri, g, "group-removed", gallery, now];
        tx.execute(notice, params)?;
        super::log::notified(tx, &uri)?;
    }
    Ok(())
}
