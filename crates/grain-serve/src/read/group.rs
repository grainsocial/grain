//! Groups, as the index keeps them from their hosts ([`crate::groups`]):
//! `social.grain.group.getRules`, `getMembers`, `getForumPosts` and
//! `listGroups`; and the parts of other answers a group gives: the `group`
//! of a group's profile ([`Reader::group_view`]), the `groups` of a
//! person's, a gallery's `inGroup` ([`Reader::gallery_groups`]), and a
//! group's pool, the feed of a group as an actor ([`pool`]).
//!
//! Who sees what:
//!
//! - anyone, a group's handle; and, where its face is public
//!   ([`face_public`]), its profile, how it is joined and how its
//!   galleries are kept;
//! - its members, its face whatever who else sees it, its rules, how many
//!   they are and who, and its members-only pool, whose pictures they are
//!   sent at URLs signed for a while ([`crate::cdn::Cdn::space_url`]): its
//!   members space, where its rules are, is read by its members alone;
//! - its posts on redth.at with pictures, as its forum's policy has them
//!   read: whoever sees its face where it lets anyone read it, else its
//!   members; their pictures sent the same way;
//! - those holding `admit`, the requests to join;
//! - the viewer, where they stand: their role and what it lets them do,
//!   whether they asked to join, and, to an admin of a group with no
//!   picture, Home's card asking for one.

use super::feed::{chronological, listed, listed_to};
use super::moderation::shown;
use super::views::put;
use super::{Params, Reader, list, page};
use crate::cdn::AVATAR;
use crate::xrpc::Failure;
use atproto::AtUri;
use atproto::blob::BlobRef;
use axum::http::StatusCode;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The collections of a members-only pool's galleries.
const GALLERY: &str = "social.grain.gallery";
const ITEM: &str = "social.grain.gallery.item";
const PHOTO: &str = "social.grain.photo";
const FAVORITE: &str = "social.grain.favorite";
const COMMENT: &str = "social.grain.comment";
const EXIF: &str = "social.grain.photo.exif";

/// How many members a group's profile names.
pub const FIRST_MEMBERS: usize = 6;

/// How many members a listed group names, as faces on its card.
const LISTED_MEMBERS: usize = 3;

/// The announcement of Home's card asking an admin to give `group` a
/// picture, as they dismiss it.
fn avatar_notice(group: &str) -> String {
    format!("groupAvatar-{group}")
}

/// A group as its host last said it was (`group_view`).
#[derive(Debug, Clone)]
pub struct Kept {
    pub did: String,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub avatar: Option<String>,
    pub join_policy: Option<String>,
    /// Where its new galleries go: as kept, but members-only for a group
    /// whose face is its members' alone, whichever way it was set, as such
    /// a group is secret and never posts public galleries.
    pub galleries: String,
    pub member_count: Option<i64>,
    pub roles: Value,
    /// Its website, from its about record.
    pub website: Option<String>,
    /// Whether its face is anyone's ([`face_public`]); else its members'
    /// alone.
    pub public: bool,
    /// Whether it has a members-only pool Grain reads, whichever way its
    /// galleries are kept now.
    pub pool: bool,
    /// The service its members reach its host at, `<host DID>#atgrp`,
    /// where its host names one ([`crate::groups::host`]).
    pub host: Option<String>,
    /// Whether its forum on redth.at lets anyone read it, so Grain shows
    /// its posts to anyone who sees its face; else to its members alone.
    pub forum_public: bool,
    /// Whether it lists a forum Grain may not read until an admin connects
    /// Grain again.
    pub forum_unread: bool,
}

/// SQL that holds where the group `v`, a row of `group_view`, shows its
/// face to anyone: its host keeps its declaration exactly while anyone may
/// read its meta space, its profile and how it is joined (group-host's
/// "Who sees it"), and a read of that as anyone was not refused since.
pub fn face_public(v: &str) -> String {
    format!(
        "({v}.meta_refused = 0 AND EXISTS (SELECT 1 FROM group_declaration d WHERE d.did = {v}.did))"
    )
}

/// Each of `?1` the index keeps a group of.
fn groups_sql() -> String {
    format!(
        "SELECT v.did, v.handle, v.display_name, v.description, v.avatar, v.join_policy,
           v.galleries, v.member_count, v.roles, v.url, {}, v.pool IS NOT NULL, v.host,
           v.forum_public, v.forum_unread
         FROM group_view v
         WHERE v.did IN (SELECT value FROM json_each(?1))",
        face_public("v")
    )
}

/// A group's rules, in order.
const RULES_SQL: &str =
    "SELECT uri, position, title, text FROM group_rule WHERE group_did = ?1 ORDER BY position";

/// The viewer `?2`'s membership of `?1`: their roles' keys, and whether
/// their PDS serves spaces.
const MEMBER_SQL: &str = "SELECT roles, spaces FROM group_member WHERE group_did = ?1 AND did = ?2";

/// Whether `?2` asked to join `?1`.
const ASKED_SQL: &str = "SELECT 1 FROM group_request WHERE group_did = ?1 AND did = ?2";

/// Every member of `?1`, with their roles' keys and the handle its host
/// gave.
const MEMBERS_SQL: &str =
    "SELECT did, roles, handle FROM group_member WHERE group_did = ?1 ORDER BY did";

/// Who asked to join `?1`, the latest first.
const REQUESTS_SQL: &str = "SELECT did, handle, message, created_at FROM group_request
    WHERE group_did = ?1 ORDER BY created_at DESC, did";

/// The groups `?1` is in, that connected Grain.
const GROUPS_OF_SQL: &str = "SELECT m.group_did FROM group_member m
    JOIN group_view v ON v.did = m.group_did WHERE m.did = ?1 AND v.galleries != 'none'";

/// The groups `?1` is in that have a members-only pool, whichever way
/// their galleries are kept now, but those `?1` muted.
const POOLS_UNMUTED_SQL: &str = "SELECT m.group_did FROM group_member m
    JOIN group_view v ON v.did = m.group_did WHERE m.did = ?1 AND v.pool IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM mute WHERE did = ?1 AND subject = m.group_did)";

/// A page of the groups worth browsing to `?4`, past `(?1, ?2)` by rank
/// and DID, the best ranked first ([`crate::index::groups`]'s `RANK`):
/// each Grain is connected to, whose face they may see, and which they
/// could see into or ask to join, unless they are in it already. A group
/// not connected, or members-only and by invite alone, leads an outsider
/// nowhere.
fn list_sql() -> String {
    format!(
        "SELECT did, rank_at FROM group_view v
         WHERE (rank_at, did) < (?1, ?2) AND v.galleries != 'none'
           AND (({} AND NOT (v.galleries = 'members' AND v.join_policy IS 'invite'))
             OR EXISTS (SELECT 1 FROM group_member m WHERE m.group_did = v.did AND m.did = ?4))
         ORDER BY rank_at DESC, did DESC LIMIT ?3",
        face_public("v")
    )
}

/// The submissions of each of `?1`, into a group Grain reads, by a member
/// of it, of their own gallery, that it did not take down: a group keeps
/// its public galleries whichever way it keeps new ones. Anyone may write
/// a submission naming any gallery, so one naming another's says nothing.
fn submitted_sql() -> String {
    format!(
        "SELECT s.gallery, s.group_did, s.uri FROM group_submission s
         JOIN group_view v ON v.did = s.group_did
         JOIN gallery g ON g.uri = s.gallery AND g.did = s.did
         WHERE s.gallery IN (SELECT value FROM json_each(?1)) AND v.galleries != 'none'
           AND {} ORDER BY s.created_at, s.uri",
        pooled("s")
    )
}

/// SQL that holds where the submission `s`'s author is a member of its
/// group, and the group took neither it nor its gallery down.
pub fn pooled(s: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM group_member m WHERE m.group_did = {s}.group_did AND m.did = {s}.did)
         AND NOT EXISTS (SELECT 1 FROM group_label l WHERE l.group_did = {s}.group_did
           AND l.uri IN ({s}.uri, {s}.gallery) AND l.val = '!takedown')"
    )
}

/// A page of a public pool as the viewer `?1` sees it: its galleries, the
/// latest put in first.
pub fn public_pool_sql() -> String {
    let filter = format!(
        "s.group_did = ?5 AND g.did = s.did AND {} AND {}",
        pooled("s"),
        listed_to("g")
    );
    chronological(
        "group_submission s JOIN gallery g ON g.uri = s.gallery",
        "g.uri",
        "s.created_at",
        "s.uri",
        &filter,
    )
}

/// How many galleries are in the public pool of `?1`.
fn public_count_sql() -> String {
    format!(
        "SELECT count(DISTINCT g.uri) FROM group_submission s JOIN gallery g ON g.uri = s.gallery
         WHERE s.group_did = ?1 AND g.did = s.did AND {} AND {}",
        pooled("s"),
        listed("g")
    )
}

/// SQL that holds where `p`, a record of a members-only pool, is one the
/// group did not take down (`!takedown` on it), and its author a member
/// of the group and an account grain shows: neither taken down here nor
/// inactive at its host, as a public gallery's.
pub fn pooled_by(p: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM group_member m WHERE m.group_did = {p}.group_did AND m.did = {p}.did)
         AND NOT EXISTS (SELECT 1 FROM group_label l WHERE l.group_did = {p}.group_did
           AND l.uri = 'at://' || {p}.did || '/' || {p}.collection || '/' || {p}.rkey
           AND l.val = '!takedown')
         AND {}",
        shown(&format!("{p}.did"))
    )
}

/// A page of a members-only pool's galleries, the latest first.
fn members_pool_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at FROM pool_record p
         WHERE p.group_did = ?1 AND p.collection = 'social.grain.gallery'
           AND (p.created_at, p.did, p.rkey) < (?2, ?3, ?4) AND {}
         ORDER BY p.created_at DESC, p.did DESC, p.rkey DESC LIMIT ?5",
        pooled_by("p")
    )
}

/// How many galleries are in the members-only pool of `?1`.
fn members_count_sql() -> String {
    format!(
        "SELECT count(*) FROM pool_record p
         WHERE p.group_did = ?1 AND p.collection = 'social.grain.gallery' AND {}",
        pooled_by("p")
    )
}

/// The records of `?2` in `?1`'s pool by any of `?3`.
fn pool_of_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at FROM pool_record p
         WHERE p.group_did = ?1 AND p.collection = ?2
           AND p.did IN (SELECT value FROM json_each(?3)) AND {}",
        pooled_by("p")
    )
}

/// Every record of `?2` in `?1`'s pool: its favorites, or its comments.
fn pool_all_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at FROM pool_record p
         WHERE p.group_did = ?1 AND p.collection = ?2 AND {}",
        pooled_by("p")
    )
}

/// `?1`'s gallery `?2` in each members-only pool holding it, with the
/// pool's group.
fn pools_holding_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at, p.group_did FROM pool_record p
         WHERE p.did = ?1 AND p.collection = 'social.grain.gallery' AND p.rkey = ?2 AND {}",
        pooled_by("p")
    )
}

/// SQL that holds where the group of `p`, a gallery of a members-only
/// pool, took it down.
fn taken_down(p: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM group_label l WHERE l.group_did = {p}.group_did
           AND l.uri = 'at://' || {p}.did || '/social.grain.gallery/' || {p}.rkey AND l.val = '!takedown')"
    )
}

/// A page of `?1`'s galleries in every group's members-only pool, the
/// groups they left among them, the latest first, past `(?2, ?3)` by
/// when and key, those a group took down left out; each with its group.
fn own_pool_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at, p.group_did FROM pool_record p
         WHERE p.did = ?1 AND p.collection = 'social.grain.gallery'
           AND (p.created_at, p.rkey) < (?2, ?3) AND NOT {}
         ORDER BY p.created_at DESC, p.rkey DESC LIMIT ?4",
        taken_down("p")
    )
}

/// How many galleries `?1` has in every group's members-only pool, those
/// a group took down left out.
fn own_pool_count_sql() -> String {
    format!(
        "SELECT count(*) FROM pool_record p
         WHERE p.did = ?1 AND p.collection = 'social.grain.gallery' AND NOT {}",
        taken_down("p")
    )
}

/// `?1`'s gallery `?2` in each members-only pool holding it, with the
/// pool's group, whether or not they are a member of it now: as its
/// author reads it.
fn own_holding_sql() -> String {
    format!(
        "SELECT p.did, p.rkey, p.cid, p.value, p.created_at, p.group_did FROM pool_record p
         WHERE p.did = ?1 AND p.collection = 'social.grain.gallery' AND p.rkey = ?2 AND NOT {}",
        taken_down("p")
    )
}

/// The records of `?2` in `?1`'s pool by any of `?3`, members now or not:
/// an author's own, in a group they left.
const POOL_OF_ANY_SQL: &str =
    "SELECT p.did, p.rkey, p.cid, p.value, p.created_at FROM pool_record p
    WHERE p.group_did = ?1 AND p.collection = ?2 AND p.did IN (SELECT value FROM json_each(?3))";

/// How many galleries of `?2`'s `?1`'s members-only pool holds.
const OWN_IN_POOL_SQL: &str = "SELECT count(*) FROM pool_record
    WHERE group_did = ?1 AND collection = 'social.grain.gallery' AND did = ?2";

/// A page of `?1`'s posts on redth.at with pictures, the latest first,
/// past `(?2, ?3, ?4)` by when, author and key: those the group took down
/// or hid left out, and those of anyone not in it, where Grain knows its
/// roster (its host keeps its writers to its members either way), or not
/// shown, as a members-only pool's records are ([`pooled_by`]).
fn forum_sql() -> String {
    format!(
        "SELECT f.did, f.rkey, f.cid, f.value, f.created_at FROM forum_post f
         WHERE f.group_did = ?1 AND (f.created_at, f.did, f.rkey) < (?2, ?3, ?4)
           AND (EXISTS (SELECT 1 FROM group_member m WHERE m.group_did = f.group_did AND m.did = f.did)
             OR NOT EXISTS (SELECT 1 FROM group_member m WHERE m.group_did = f.group_did))
           AND NOT EXISTS (SELECT 1 FROM group_label l WHERE l.group_did = f.group_did
             AND l.uri = 'at://' || f.did || '/{}/' || f.rkey AND l.val IN ('!takedown', '!hide'))
           AND {}
         ORDER BY f.created_at DESC, f.did DESC, f.rkey DESC LIMIT ?5",
        grain::space::FORUM_POST,
        shown("f.did")
    )
}

/// Where a viewer stands with a group.
#[derive(Debug, Clone, Default)]
pub struct Standing {
    pub member: bool,
    pub roles: Vec<String>,
    pub spaces: bool,
    pub pending: bool,
}

/// A record kept in a space: a members-only pool's or a private
/// account's.
pub(super) struct Pooled {
    pub did: String,
    pub rkey: String,
    pub cid: String,
    pub value: Value,
    pub created_at: String,
}

pub(super) fn pooled_rows(
    r: &Reader,
    sql: &str,
    p: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Pooled>> {
    let rows: Vec<(String, String, String, String, String)> = r.all(sql, p)?;
    Ok(rows
        .into_iter()
        .map(|(did, rkey, cid, value, created_at)| Pooled {
            did,
            rkey,
            cid,
            value: serde_json::from_str(&value).unwrap_or(Value::Null),
            created_at,
        })
        .collect())
}

/// What galleries kept in a space are drawn from
/// ([`Reader::spaced_galleries`]): the records there of their items,
/// photos and EXIF, and the favorites and comments of them; and the
/// space, its pictures signed as `kind` of `authority`'s
/// ([`crate::cdn::Cdn::space_url`]).
pub(super) struct Spaced {
    pub items: Vec<Pooled>,
    pub photos: Vec<Pooled>,
    pub exifs: Vec<Pooled>,
    pub favorites: Vec<Pooled>,
    pub comments: Vec<Pooled>,
    pub authority: String,
    pub kind: &'static str,
    /// The space's `at:space/` URI, as a `galleryView`'s `space` says it.
    pub space: String,
    /// The space its records are named in, by their `at:space/` URIs, as a
    /// private account's are; none for their authors' `at://` URIs, as a
    /// pool's are.
    pub named: Option<atproto::space::SpaceRef>,
}

impl Spaced {
    /// The URI of `did`'s record `rkey` of `collection` there.
    pub fn uri(&self, did: &str, collection: &str, rkey: &str) -> String {
        match &self.named {
            Some(space) => grain::space::record(space, did, collection, rkey),
            None => format!("at://{did}/{collection}/{rkey}"),
        }
    }
}

/// The key a record's URI ends in, or that names it.
pub(super) fn rkey_of(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap_or_default()
}

/// Whether `uri`, as a record of the pool names another, names `did`'s
/// record `rkey` of `collection`: by its key and collection, the record
/// URI being its author's, or the space's.
pub(crate) fn names(uri: &str, did: &str, collection: &str, rkey: &str) -> bool {
    uri.contains(did) && uri.ends_with(&format!("/{collection}/{rkey}"))
}

/// The display form of a role's name: its first letter capital.
fn shown_role(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(chars).collect()
}

impl Kept {
    /// The actions `roles` grant, every one once, in the order granted.
    pub fn actions(&self, roles: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for role in roles {
            let granted = self.roles[role]["actions"].as_array().into_iter().flatten();
            for action in granted.filter_map(Value::as_str) {
                if !out.iter().any(|a| a == action) {
                    out.push(action.to_string());
                }
            }
        }
        out
    }

    /// Whether `roles` let their holder configure the group, as its
    /// admins do.
    fn configures(&self, roles: &[String]) -> bool {
        self.actions(roles).iter().any(|a| a == "group.configure")
    }

    /// The role to show beside a member holding `roles`: the one granting
    /// the most that joining does not give, by its name; none for a plain
    /// member.
    pub fn role(&self, roles: &[String]) -> Option<String> {
        roles
            .iter()
            .filter(|k| self.roles[k.as_str()]["default"] != true)
            .max_by_key(|k| {
                self.roles[k.as_str()]["actions"]
                    .as_array()
                    .map_or(0, Vec::len)
            })
            .map(|k| shown_role(self.roles[k.as_str()]["name"].as_str().unwrap_or(k)))
    }
}

impl Reader<'_> {
    /// The groups of `dids` the index keeps, by DID.
    pub fn groups_kept(&self, dids: &[&str]) -> rusqlite::Result<HashMap<String, Kept>> {
        type Row = (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
            Option<i64>,
            String,
            Option<String>,
            bool,
            bool,
            Option<String>,
            bool,
            bool,
        );
        let rows: Vec<Row> = self.all(&groups_sql(), [list(dids)])?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    did,
                    handle,
                    name,
                    about,
                    avatar,
                    joining,
                    galleries,
                    count,
                    roles,
                    website,
                    public,
                    pool,
                    host,
                    forum_public,
                    forum_unread,
                )| {
                    let kept = Kept {
                        did: did.clone(),
                        handle,
                        display_name: name,
                        description: about,
                        avatar,
                        join_policy: joining,
                        // A secret group's galleries are members-only: into
                        // its pool where it has one, nowhere until it has.
                        galleries: match (galleries.as_str(), public) {
                            ("public", false) => "members".into(),
                            _ => galleries,
                        },
                        member_count: count,
                        website,
                        public,
                        pool,
                        host,
                        forum_public,
                        forum_unread,
                        roles: serde_json::from_str(&roles).unwrap_or(Value::Null),
                    };
                    (did, kept)
                },
            )
            .collect())
    }

    /// The group `did`, if the index keeps one.
    pub fn group_kept(&self, did: &str) -> rusqlite::Result<Option<Kept>> {
        Ok(self.groups_kept(&[did])?.remove(did))
    }

    /// Where `viewer` stands with `group`.
    pub fn standing(&self, group: &str, viewer: &str) -> rusqlite::Result<Standing> {
        let member: Vec<(String, bool)> = self.all(MEMBER_SQL, [group, viewer])?;
        let asked: Vec<(i64,)> = self.all(ASKED_SQL, [group, viewer])?;
        let (roles, spaces) = member
            .into_iter()
            .next()
            .map_or((None, false), |(r, s)| (Some(r), s));
        Ok(Standing {
            member: roles.is_some(),
            roles: roles
                .and_then(|r| serde_json::from_str(&r).ok())
                .unwrap_or_default(),
            spaces,
            pending: !asked.is_empty(),
        })
    }

    /// Whether the viewer sees `g`'s face: anyone where it is public, its
    /// members and the group itself (an app signed in as it) where it is
    /// not.
    pub fn sees_face(&self, g: &Kept) -> rusqlite::Result<bool> {
        match self.viewer {
            _ if g.public => Ok(true),
            Some(viewer) if viewer == g.did => Ok(true),
            Some(viewer) => Ok(self.standing(&g.did, viewer)?.member),
            None => Ok(false),
        }
    }

    /// A group's handle, as its host gave it, else the index has it.
    fn group_handle(&self, g: &Kept) -> rusqlite::Result<String> {
        if let Some(h) = g
            .handle
            .as_ref()
            .filter(|h| grain::lexicon::valid_handle(h))
        {
            return Ok(h.clone());
        }
        Ok(self.actors(&[g.did.as_str()])?[&g.did].handle.clone())
    }

    /// `g` named in passing (`groupViewBasic`): its name and picture to
    /// those who see its face.
    pub fn group_ref(&self, g: &Kept) -> rusqlite::Result<Value> {
        let mut view = json!({"did": g.did, "handle": self.group_handle(g)?});
        put(&mut view, "host", g.host.clone());
        if self.sees_face(g)? {
            put(&mut view, "displayName", g.display_name.clone());
            put(&mut view, "avatar", self.group_avatar(g));
        }
        Ok(view)
    }

    /// Where `g`'s avatar is drawn.
    pub fn group_avatar(&self, g: &Kept) -> Option<String> {
        let cid = g.avatar.as_deref()?;
        self.cdn.space_url(&g.did, "meta", &g.did, cid)
    }

    /// `g`'s face over `view`, a `profileView` of it as an account, as it
    /// authors galleries signed in to Grain as itself: its handle, and its
    /// name and picture as its host gives them to those who see its face,
    /// none to anyone else. A Grain profile made by signing in as it says
    /// nothing over them.
    pub fn put_group_face(&self, g: &Kept, view: &mut Value) -> rusqlite::Result<()> {
        let face = self.sees_face(g)?;
        view["handle"] = self.group_handle(g)?.into();
        let v = view.as_object_mut().expect("a profileView is an object");
        v.remove("avatarThumb");
        let shown = [
            ("displayName", g.display_name.clone()),
            ("avatar", self.group_avatar(g)),
        ];
        for (key, set) in shown {
            match set.filter(|_| face) {
                Some(set) => v.insert(key.into(), set.into()),
                None => v.remove(key),
            };
        }
        Ok(())
    }

    /// `g`'s rules, in order, numbered from 1 with `numbered`: to its
    /// members alone, as its members space, where they are kept, is read by
    /// its members alone; none to anyone else.
    fn rules(&self, g: &str, numbered: bool) -> rusqlite::Result<Vec<Value>> {
        let member = match self.viewer {
            Some(viewer) => self.standing(g, viewer)?.member,
            None => false,
        };
        if !member {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, i64, String, Option<String>)> = self.all(RULES_SQL, [g])?;
        Ok(rows
            .into_iter()
            .map(|(uri, position, title, text)| {
                let mut rule = json!({"uri": uri, "title": title});
                put(&mut rule, "position", numbered.then_some(position));
                put(&mut rule, "text", text);
                rule
            })
            .collect())
    }

    /// Whether `viewer`, holding `roles`, is the only member of `g` whose
    /// roles configure it: its host refuses their stepping down or
    /// leaving.
    fn last_configurer(&self, g: &Kept, viewer: &str, roles: &[String]) -> rusqlite::Result<bool> {
        if !g.configures(roles) {
            return Ok(false);
        }
        let rows: Vec<(String, String, Option<String>)> = self.all(MEMBERS_SQL, [&g.did])?;
        Ok(!rows.iter().any(|(did, roles, _)| {
            did != viewer
                && g.configures(&serde_json::from_str::<Vec<String>>(roles).unwrap_or_default())
        }))
    }

    /// The viewer's standing in `g`, as a `viewerState`; none signed out.
    fn viewer_state(&self, g: &Kept) -> rusqlite::Result<Option<(Value, Standing)>> {
        let Some(viewer) = self.viewer else {
            return Ok(None);
        };
        let s = self.standing(&g.did, viewer)?;
        let mut state = json!({
            "member": s.member,
            "pending": s.pending,
            "canPost": s.member && (if g.pool { s.spaces } else { g.galleries == "public" }),
            "spacesUnsupported": s.member && g.pool && !s.spaces,
            "lastAdmin": self.last_configurer(g, viewer, &s.roles)?,
        });
        // Where the viewer's gallery posted here goes: into the group's
        // pool where it has one, public or members-only as its policy
        // says, else their own repo beside a submission; nowhere for a
        // secret group with no pool yet.
        let post = match (s.member, g.galleries.as_str(), g.pool) {
            (true, _, true) => Some(json!({"pool": g.did})),
            (true, "public", _) => Some(json!({"submission": g.did})),
            _ => None,
        };
        put(&mut state, "post", post);
        let role = g.role(&s.roles);
        // An admin's or a moderator's work is done at the group's host:
        // its page there, at the group's own address, opens its console.
        if role.is_some() {
            let manage = format!("https://{}", self.group_handle(g)?);
            put(&mut state, "manageUrl", Some(manage));
        }
        put(&mut state, "role", role);
        // Grain reads none of `g` yet: its admins may connect it. Before
        // Grain read its roster, it cannot tell them from anyone else.
        let admin = g.configures(&s.roles) || g.member_count.is_none();
        if let (Some(url), "none", true) = (self.groups, g.galleries.as_str(), admin) {
            let connect = format!("{url}{}?group={}", crate::groups::connect::PATH, g.did);
            put(&mut state, "connectUrl", Some(connect));
        }
        // Grain reads `g`'s galleries, and it has no pool: its admins may
        // make them members-only, connecting it again to make its pool, as
        // a secret group's must be before anyone posts to it. Once it has
        // one, they set whether anyone may read it while its face is
        // anyone's ([`set_gallery_mode`]), where Grain's session may set
        // its policy; else they connect Grain again first.
        //
        // [`set_gallery_mode`]: crate::groups::gallery_mode::set_gallery_mode
        let configures = g.configures(&s.roles);
        if let (Some(url), true) = (self.groups, configures && !g.pool && g.galleries != "none") {
            let path = crate::groups::connect::PATH;
            let members_only = format!("{url}{path}?group={}&galleries=members", g.did);
            put(&mut state, "membersOnlyUrl", Some(members_only));
        }
        // A forum on redth.at the group lists that Grain may not read, its
        // session given before Grain asked to: its admins may connect it
        // again, which asks to read it.
        if let (Some(url), true) = (self.groups, configures && g.forum_unread) {
            let connect = format!("{url}{}?group={}", crate::groups::connect::PATH, g.did);
            put(&mut state, "forumConnectUrl", Some(connect));
        }
        if configures && g.pool && g.public {
            match (self.sets_pool(g)?, self.groups) {
                (true, _) => state["canSetGalleryMode"] = true.into(),
                (false, Some(url)) => {
                    let connect = format!("{url}{}?group={}", crate::groups::connect::PATH, g.did);
                    put(&mut state, "galleryModeConnectUrl", Some(connect));
                }
                (false, None) => {}
            }
        }
        // A group with no picture yet: Home asks those who configure it to
        // give it one at its host, until they dismiss the card. A notice
        // longer than a dismissedNoticesPref holds could not be dismissed,
        // so its card is not offered.
        if configures && g.avatar.is_none() {
            let notice = avatar_notice(&g.did);
            if notice.len() <= crate::preferences::NOTICE_LEN {
                let db = self.db;
                let dismissed = crate::index::preferences::notice_dismissed(db, viewer, &notice)?;
                state["avatarNotice"] = json!({"notice": notice, "dismissed": dismissed});
            }
        }
        // Their own galleries in its pool, for them to delete there
        // (`getPoolDeletionPlan`), where it holds any.
        if g.pool {
            let n: i64 = self
                .db
                .query_row(OWN_IN_POOL_SQL, [&g.did, viewer], |r| r.get(0))?;
            put(&mut state, "galleryCount", (n > 0).then_some(n));
        }
        Ok(Some((state, s)))
    }

    /// Whether `viewer` may set how `g`'s galleries are kept: their roles
    /// in it, as the index last read them, configure it.
    pub fn configures(&self, g: &Kept, viewer: &str) -> rusqlite::Result<bool> {
        Ok(g.configures(&self.standing(&g.did, viewer)?.roles))
    }

    /// Whether Grain may set whether anyone reads `g`'s pool: it reads the
    /// pool as the group, with a session granted
    /// [`crate::groups::connect::SET_POOL`].
    pub fn sets_pool(&self, g: &Kept) -> rusqlite::Result<bool> {
        let sql = "SELECT s.scope FROM group_session s JOIN group_view v ON v.did = s.did
                   WHERE s.did = ?1 AND v.pool_as_group = 1";
        let scope: Vec<(String,)> = self.all(sql, [&g.did])?;
        let set = atproto::scope::Scope::parse(crate::groups::connect::SET_POOL);
        Ok(scope
            .iter()
            .any(|(s,)| atproto::scope::Scopes::parse(s).grants(&set)))
    }

    /// `g` as a `groupView`: with its `first` members, none where 0. One
    /// whose face is its members' alone shows anyone else what its host's
    /// "Who sees it" promises them, its handle, and where they stand.
    pub fn group_view(&self, g: &Kept, first: usize) -> rusqlite::Result<Value> {
        let handle = self.group_handle(g)?;
        let mut view = json!({
            "did": g.did,
            "handle": handle,
            "url": format!("https://{handle}"),
        });
        put(&mut view, "host", g.host.clone());
        let state = self.viewer_state(g)?;
        if self.sees_face(g)? {
            view["galleries"] = g.galleries.as_str().into();
            view["rules"] = self.rules(&g.did, false)?.into();
            // group-host's `approval` is what Grain's published groupView
            // calls `request`.
            let joining = g
                .join_policy
                .as_deref()
                .map(|j| if j == "approval" { "request" } else { j });
            put(&mut view, "joinPolicy", joining);
            put(&mut view, "displayName", g.display_name.clone());
            put(&mut view, "description", g.description.clone());
            put(&mut view, "website", g.website.clone());
            put(&mut view, "avatar", self.group_avatar(g));
        }
        let Some((mut state, s)) = state else {
            return Ok(view);
        };
        if s.member {
            put(&mut view, "memberCount", g.member_count);
            if first > 0 {
                let (admins, members, _) = self.roster(g, None)?;
                let named: Vec<Value> = admins.into_iter().chain(members).take(first).collect();
                view["members"] = named.into();
            }
            if g.actions(&s.roles).iter().any(|a| a == "admit") {
                let asked: Vec<(String, Option<String>, Option<String>, String)> =
                    self.all(REQUESTS_SQL, [&g.did])?;
                view["requestCount"] = asked.len().into();
            }
        }
        let viewer = self.viewer.unwrap_or_default();
        if crate::index::preferences::invite_dismissed(self.db, viewer, &g.did)? {
            state["inviteDismissed"] = true.into();
        }
        view["viewer"] = state;
        Ok(view)
    }

    /// `g`'s members as `memberView`s, those holding a role apart from
    /// the rest, by `q` where given; and every one's DID, in order.
    fn roster(
        &self,
        g: &Kept,
        q: Option<&str>,
    ) -> rusqlite::Result<(Vec<Value>, Vec<Value>, usize)> {
        let rows: Vec<(String, String, Option<String>)> = self.all(MEMBERS_SQL, [&g.did])?;
        let all = rows.len();
        let dids: Vec<&str> = rows.iter().map(|(d, _, _)| d.as_str()).collect();
        let actors = self.actors(&dids)?;
        let words = q.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
        let (mut admins, mut members) = (Vec::new(), Vec::new());
        // The viewer's own row first.
        let mut ordered: Vec<&(String, String, Option<String>)> = rows.iter().collect();
        ordered.sort_by_key(|(d, _, _)| Some(d.as_str()) != self.viewer);
        for (did, roles, handle) in ordered {
            let roles: Vec<String> = serde_json::from_str(roles).unwrap_or_default();
            let actor = &actors[did];
            let handle = match handle.as_ref().filter(|h| grain::lexicon::valid_handle(h)) {
                Some(h) if actor.handle == "handle.invalid" => h.clone(),
                _ => actor.handle.clone(),
            };
            let name = actor
                .profile
                .as_ref()
                .and_then(|p| p.record.display_name.clone());
            if let Some(words) = &words {
                let found = handle.to_lowercase().contains(words)
                    || name
                        .as_ref()
                        .is_some_and(|n| n.to_lowercase().contains(words));
                if !found {
                    continue;
                }
            }
            let mut view = json!({"did": did, "handle": handle});
            put(&mut view, "displayName", name);
            let avatar = actor.profile.as_ref().and_then(|p| {
                let a = p.record.avatar.as_ref()?;
                self.cdn.url(did, &a.0, AVATAR)
            });
            put(&mut view, "avatar", avatar);
            let role = g.role(&roles);
            put(&mut view, "role", role.clone());
            match role {
                Some(_) => admins.push(view),
                None => members.push(view),
            }
        }
        Ok((admins, members, all))
    }

    /// The groups a gallery of each of `galleries` is in, the first where
    /// several, as `galleryGroupView`s by gallery: a public pool its
    /// submission put it in, or a pool it is in (`pools`, by gallery),
    /// `poolPublic` where that pool's policy lets anyone read it. Of the
    /// groups whose face the viewer sees: a secret group is named to its
    /// members alone, as whether someone is in it is theirs to know.
    pub fn gallery_groups(
        &self,
        galleries: &[&str],
        pools: &HashMap<String, String>,
    ) -> rusqlite::Result<HashMap<String, Value>> {
        let submitted: Vec<(String, String, String)> =
            self.all(&submitted_sql(), [list(galleries)])?;
        let mut named: Vec<&str> = submitted.iter().map(|(_, g, _)| g.as_str()).collect();
        named.extend(pools.values().map(String::as_str));
        named.sort_unstable();
        named.dedup();
        let kept = self.groups_kept(&named)?;
        let mut seen: HashMap<&str, &Kept> = HashMap::new();
        for (did, g) in &kept {
            if self.sees_face(g)? {
                seen.insert(did.as_str(), g);
            }
        }
        let mut first: HashMap<&str, (&Kept, Option<&str>)> = HashMap::new();
        for (gallery, group, submission) in &submitted {
            if let Some(g) = seen.get(group.as_str()) {
                let named = (*g, Some(submission.as_str()));
                first.entry(gallery.as_str()).or_insert(named);
            }
        }
        for (gallery, group) in pools {
            if let Some(g) = seen.get(group.as_str()) {
                first.entry(gallery.as_str()).or_insert((*g, None));
            }
        }
        let mut out = HashMap::new();
        for (gallery, (g, submission)) in first {
            let mut view = self.group_ref(g)?;
            put(&mut view, "submission", submission.map(str::to_string));
            if submission.is_none() && self.pool_open(g) {
                view["poolPublic"] = true.into();
            }
            view["rules"] = self.rules(&g.did, false)?.into();
            if let Some((state, _)) = self.viewer_state(g)? {
                view["viewer"] = state;
            }
            out.insert(gallery.to_string(), view);
        }
        Ok(out)
    }

    /// The groups `did` is in, as a person's profile shows them: every one
    /// to themselves, only those the viewer is in too to anyone else.
    pub fn groups_of(&self, did: &str) -> rusqlite::Result<Vec<Value>> {
        let theirs: Vec<(String,)> = self.all(GROUPS_OF_SQL, [did])?;
        let mine: HashSet<String> = match self.viewer {
            Some(v) if v != did => {
                let mine: Vec<(String,)> = self.all(GROUPS_OF_SQL, [v])?;
                mine.into_iter().map(|(g,)| g).collect()
            }
            Some(_) => theirs.iter().map(|(g,)| g.clone()).collect(),
            None => HashSet::new(),
        };
        let shown: Vec<&str> = theirs
            .iter()
            .map(|(g,)| g.as_str())
            .filter(|g| mine.contains(*g))
            .collect();
        let kept = self.groups_kept(&shown)?;
        shown
            .iter()
            .filter_map(|g| kept.get(*g))
            .map(|g| self.group_ref(g))
            .collect()
    }

    /// How many galleries `g` holds that the viewer may know of: for a
    /// `member`, its public ones and its pool's; for anyone else, its
    /// public ones and, where its pool's policy lets anyone read it, its
    /// pool's, and none while it is members-only.
    pub fn pool_count(&self, g: &Kept, member: bool) -> rusqlite::Result<i64> {
        if g.galleries == "none" || (!member && g.galleries == "members") {
            return Ok(0);
        }
        let count = |sql: &str| self.db.query_row(sql, [&g.did], |r| r.get::<_, i64>(0));
        let pooled = match g.pool && (member || self.pool_open(g)) {
            true => count(&members_count_sql())?,
            false => 0,
        };
        Ok(count(&public_count_sql())? + pooled)
    }

    /// The galleries of `rows`, in `group`'s members-only pool, as
    /// `galleryView`s, their pictures at URLs signed for a while. With
    /// `left`, those of an author in a group they left, as they alone see
    /// them: their own pictures, and nothing of what its members said.
    fn pool_galleries(
        &self,
        group: &str,
        rows: &[Pooled],
        left: bool,
    ) -> rusqlite::Result<Vec<Value>> {
        let mut dids: Vec<&str> = rows.iter().map(|g| g.did.as_str()).collect();
        dids.sort_unstable();
        dids.dedup();
        let by = list(&dids);
        let of = match left {
            true => POOL_OF_ANY_SQL.to_string(),
            false => pool_of_sql(),
        };
        let (favorites, comments) = match left {
            true => (Vec::new(), Vec::new()),
            false => {
                let all = pool_all_sql();
                let favorites = pooled_rows(self, &all, params![group, FAVORITE])?;
                (favorites, pooled_rows(self, &all, params![group, COMMENT])?)
            }
        };
        let spaced = Spaced {
            items: pooled_rows(self, &of, params![group, ITEM, by])?,
            photos: pooled_rows(self, &of, params![group, PHOTO, by])?,
            exifs: pooled_rows(self, &of, params![group, EXIF, by])?,
            favorites,
            comments,
            authority: group.to_string(),
            kind: "pool",
            space: crate::groups::pool(group),
            named: None,
        };
        self.spaced_galleries(rows, &spaced)
    }

    /// The galleries of `rows`, kept in the space `s` says, as
    /// `galleryView`s, their pictures at URLs signed for a while
    /// ([`crate::cdn::Cdn::space_url`]), each with its space.
    pub(super) fn spaced_galleries(
        &self,
        rows: &[Pooled],
        s: &Spaced,
    ) -> rusqlite::Result<Vec<Value>> {
        let mut dids: Vec<&str> = rows.iter().map(|g| g.did.as_str()).collect();
        dids.sort_unstable();
        dids.dedup();
        // A photo's EXIF, as a public photo's view carries it.
        let exif_of = |did: &str, photo: &str| {
            let e = s.exifs.iter().filter(|e| e.did == did).find(|e| {
                names(
                    e.value["photo"].as_str().unwrap_or_default(),
                    did,
                    PHOTO,
                    photo,
                )
            })?;
            let record = serde_json::from_value(e.value.clone()).ok()?;
            Some(super::views::exif_view(&crate::index::Row {
                uri: s.uri(did, EXIF, &e.rkey),
                cid: e.cid.clone(),
                did: did.to_string(),
                indexed_at: e.created_at.clone(),
                record,
            }))
        };
        let creators = self.profiles(&dids)?;
        let subject = |r: &Pooled| r.value["subject"].as_str().unwrap_or_default().to_string();
        Ok(rows
            .iter()
            .map(|g| {
                let uri = s.uri(&g.did, GALLERY, &g.rkey);
                let mut held: Vec<&Pooled> = s
                    .items
                    .iter()
                    .filter(|i| i.did == g.did)
                    .filter(|i| {
                        names(
                            i.value["gallery"].as_str().unwrap_or_default(),
                            &g.did,
                            GALLERY,
                            &g.rkey,
                        )
                    })
                    .collect();
                held.sort_by_key(|i| i.value["position"].as_i64().unwrap_or(i64::MAX));
                let shown: Vec<Value> = held
                    .iter()
                    .filter_map(|i| {
                        let item = i.value["item"].as_str()?;
                        let photo = s
                            .photos
                            .iter()
                            .find(|p| p.did == g.did && p.rkey == rkey_of(item))?;
                        self.spaced_photo(s, photo, Some(i), exif_of(&g.did, &photo.rkey))
                    })
                    .collect();
                let on = |r: &&Pooled| names(&subject(r), &g.did, GALLERY, &g.rkey);
                let favs: Vec<&Pooled> = s.favorites.iter().filter(on).collect();
                let mut faved: Vec<&str> = favs.iter().map(|f| f.did.as_str()).collect();
                faved.sort_unstable();
                faved.dedup();
                let title = g.value["title"].as_str().unwrap_or_default();
                let mut view = json!({
                    "uri": uri,
                    "cid": g.cid,
                    "record": g.value,
                    "indexedAt": g.created_at,
                    "title": grain::lexicon::cut(title, super::views::TITLE),
                    "createdAt": g.value["createdAt"].as_str().unwrap_or(&g.created_at),
                    "favCount": faved.len(),
                    "commentCount": s.comments.iter().filter(on).count(),
                    "creator": creators[&g.did],
                    "items": shown,
                    "space": s.space,
                });
                // A private account's, said apart from a pool's, whose group
                // the viewer may not be told of (no `inGroup`).
                if s.kind == "private" {
                    view["privateSpace"] = s.space.clone().into();
                }
                let about = g.value["description"].as_str();
                put(
                    &mut view,
                    "description",
                    about.map(|d| grain::lexicon::cut(d, super::views::DESCRIPTION)),
                );
                // Where it was, as a public gallery's view says it.
                let at = |k: &str| {
                    g.value
                        .get(k)
                        .filter(|v| v.is_object())
                        .cloned()
                        .map(crate::index::records::Json)
                };
                super::views::locate(&mut view, at("location").as_ref(), at("address").as_ref());
                let mine = self.viewer.and_then(|v| favs.iter().find(|f| f.did == v));
                put(
                    &mut view,
                    "viewer",
                    mine.map(|f| json!({"fav": s.uri(&f.did, FAVORITE, &f.rkey)})),
                );
                view
            })
            .collect())
    }

    /// `photo`, kept in the space `s` says, as a `photoView`, its picture
    /// at a URL signed for a while, in the gallery `item` holds it in where
    /// given; none for one holding no picture.
    pub(super) fn spaced_photo(
        &self,
        s: &Spaced,
        photo: &Pooled,
        item: Option<&Pooled>,
        exif: Option<Value>,
    ) -> Option<Value> {
        let blob = BlobRef::from_json(&photo.value["photo"])?;
        let cid = blob.cid.to_string();
        let [thumb, full] = crate::spaces::picture::WIDTHS;
        let sized = |w| {
            let cdn = &self.cdn;
            cdn.space_url_sized(&s.authority, s.kind, &photo.did, &cid, Some(w))
        };
        let mut view = json!({
            "$type": "social.grain.photo.defs#photoView",
            "uri": s.uri(&photo.did, PHOTO, &photo.rkey),
            "cid": photo.cid,
            "thumb": sized(thumb),
            "fullsize": sized(full),
            "aspectRatio": photo.value["aspectRatio"],
        });
        let gallery = item.map(|item| {
            json!({
                "item": s.uri(&item.did, ITEM, &item.rkey),
                "itemCreatedAt": item.value["createdAt"].as_str().unwrap_or(&item.created_at),
                "itemPosition": item.value["position"].as_i64().unwrap_or(0),
            })
        });
        put(&mut view, "gallery", gallery);
        put(
            &mut view,
            "alt",
            photo.value["alt"].as_str().filter(|a| !a.is_empty()),
        );
        put(&mut view, "exif", exif);
        Some(view)
    }

    /// `did`'s gallery `rkey` in a pool the viewer is in, or one whose
    /// policy lets anyone read it, as a `galleryView` with its group; and
    /// to its author, in one they left too. None where there is none for
    /// them.
    pub fn pool_gallery(&self, did: &str, rkey: &str) -> rusqlite::Result<Option<Value>> {
        let own = self.viewer == Some(did);
        let sql = match own {
            true => own_holding_sql(),
            false => pools_holding_sql(),
        };
        let holding: Vec<(String, String, String, String, String, String)> =
            self.all(&sql, [did, rkey])?;
        for (did, rkey, cid, value, created_at, group) in holding {
            let member = match self.viewer {
                Some(viewer) => self.standing(&group, viewer)?.member,
                None => false,
            };
            let open = match self.group_kept(&group)? {
                Some(g) => self.pool_open(&g) && self.sees_face(&g)?,
                None => false,
            };
            if !member && !own && !open {
                continue;
            }
            let row = Pooled {
                did,
                rkey,
                cid,
                value: serde_json::from_str(&value).unwrap_or(Value::Null),
                created_at,
            };
            return Ok(self
                .pooled_views(&group, vec![row], own && !member && !open)?
                .pop());
        }
        Ok(None)
    }

    /// Whether `g`'s pool is shown to anyone who sees its face: its policy
    /// lets anyone read it, as its galleries' mode says.
    pub fn pool_open(&self, g: &Kept) -> bool {
        g.pool && g.galleries == "public"
    }

    /// `rows`, galleries in `group`'s members-only pool, as `galleryView`s
    /// with their group: as its members see them, or with `left`, as their
    /// author sees them in a group they left ([`Reader::pool_galleries`]),
    /// the group named in passing with where they stand with it now.
    fn pooled_views(
        &self,
        group: &str,
        rows: Vec<Pooled>,
        left: bool,
    ) -> rusqlite::Result<Vec<Value>> {
        let shown = self.pool_galleries(group, &rows, left)?;
        let uris: Vec<&str> = shown.iter().filter_map(|v| v["uri"].as_str()).collect();
        let mut groups: HashMap<String, Value> = match left {
            false => {
                let pools = uris.iter().map(|u| (u.to_string(), group.to_string()));
                self.gallery_groups(&uris, &pools.collect())?
            }
            true => {
                let named = self.left_group(group)?;
                let each = uris
                    .iter()
                    .filter_map(|u| Some((u.to_string(), named.clone()?)));
                each.collect()
            }
        };
        Ok(shown
            .into_iter()
            .map(|mut view| {
                let uri = view["uri"].as_str().unwrap_or_default().to_string();
                put(&mut view, "inGroup", groups.remove(&uri));
                view
            })
            .collect())
    }

    /// `group`, which the viewer left, named in passing (`group_ref`: its
    /// handle, and its face where they still see it) with where they
    /// stand with it now.
    fn left_group(&self, group: &str) -> rusqlite::Result<Option<Value>> {
        let named = |g: Kept| -> rusqlite::Result<Value> {
            let mut view = self.group_ref(&g)?;
            put(
                &mut view,
                "viewer",
                self.viewer_state(&g)?.map(|(state, _)| state),
            );
            Ok(view)
        };
        self.group_kept(group)?.map(named).transpose()
    }

    /// How many galleries `did` has in every group's members-only pool,
    /// the groups they left among them: theirs alone to know.
    pub fn own_pool_count(&self, did: &str) -> rusqlite::Result<i64> {
        let sql = own_pool_count_sql();
        self.db.query_row(&sql, [did], |r| r.get(0))
    }
}

/// A group's page, the feed of the group `g` as an actor: the galleries it
/// posted itself, signed in to Grain as itself, to anyone, as anyone's own
/// public galleries are on their page; and what is in the group: its
/// public galleries submitted to it and its pool's to anyone who sees its
/// face where its pool's policy lets anyone read it, and to its members
/// alone where it does not; the latest put in first, each without its
/// group, as in the group's own pages. A members-only group's public
/// galleries stay on their authors' own pages.
pub fn pool(r: &Reader, p: &Params, g: &Kept) -> Result<Value, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let bound = params![r.viewer, at, after, over, g.did];
    let mut public: Vec<(String, String, String)> = r.all(&super::feed::actor_sql(), bound)?;
    let member = match r.viewer {
        Some(v) => r.standing(&g.did, v)?.member,
        None => false,
    };
    let pooled = r.sees_face(g)? && g.galleries != "none";
    let pooled = pooled && (member || g.galleries != "members");
    if pooled {
        public.extend(r.all::<(String, String, String)>(&public_pool_sql(), bound)?);
    }
    let pools = match pooled && g.pool {
        true => vec![g.did.clone()],
        false => Vec::new(),
    };
    let mut answer = merged(r, p, public, &pools)?;
    let items = answer["items"].as_array_mut().into_iter().flatten();
    for view in items.filter_map(Value::as_object_mut) {
        view.remove("inGroup");
    }
    Ok(answer)
}

/// A pool's cursor, past the gallery whose URI it names: that gallery's
/// author and key, as [`members_pool_sql`] compares them; one naming no
/// gallery, itself for both.
fn pool_cursor(after: &str) -> (String, String) {
    match AtUri::parse(after) {
        Ok(at) => {
            let rkey = at.rkey().unwrap_or_default().to_string();
            (at.authority().to_string(), rkey)
        }
        Err(_) => (after.to_string(), after.to_string()),
    }
}

/// A gallery found for a page: in a public pool, by its URI, in the
/// members-only pool of a group, or in a private account's space
/// ([`super::private`]).
pub(super) enum Found {
    Public(String),
    Pooled(String, Pooled),
    Private(Pooled),
}

/// The Groups feed: the galleries in the pools of the groups the viewer
/// is in, public ([`super::feed::groups_sql`]) and members-only, the
/// latest put in first, each with its group; those in a group they muted
/// left out.
pub fn groups_feed(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let public: Vec<(String, String, String)> =
        r.all(&super::feed::groups_sql(), params![viewer, at, after, over])?;
    let pools: Vec<(String,)> = r.all(POOLS_UNMUTED_SQL, [viewer])?;
    let pools: Vec<String> = pools.into_iter().map(|(g,)| g).collect();
    merged(r, p, public, &pools)
}

/// A page of galleries, the latest put in first: those of `public`, a
/// [`super::feed::chronological`] page of submissions (`uri`, `key`,
/// `tie`), and those in the members-only pools of `pools` past the same
/// cursor, each of these with its group.
fn merged(
    r: &Reader,
    p: &Params,
    public: Vec<(String, String, String)>,
    pools: &[String],
) -> Result<Value, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let mut found = found_public(public);
    let (did, rkey) = pool_cursor(&after);
    for group in pools {
        let rows = pooled_rows(r, &members_pool_sql(), params![group, at, did, rkey, over])?;
        for row in rows {
            found.push(found_pooled(group.clone(), row));
        }
    }
    drawn(r, p, found, None)
}

/// The actor feed of the viewer `did`, as they alone see it: their public
/// galleries ([`super::feed::actor_sql`]), theirs in their private
/// account's space ([`super::private::page`]) and theirs in every group's
/// members-only pool, the groups they left among them, the latest first,
/// each in a pool with its group and where they stand with it. Of a group
/// they left, their own pictures alone: what its members said is theirs.
pub fn own(r: &Reader, p: &Params, did: &str) -> Result<Value, Failure> {
    let (at, after) = p.after(false)?;
    let over = (p.limit() + 1) as i64;
    let bound = params![r.viewer, at, after, over, did];
    let public: Vec<(String, String, String)> = r.all(&super::feed::actor_sql(), bound)?;
    let mut found = found_public(public);
    let all = super::private::Selection::all();
    found.extend(super::private::page(r, p, did, &all)?);
    let (_, rkey) = pool_cursor(&after);
    let rows: Vec<(String, String, String, String, String, String)> =
        r.all(&own_pool_sql(), params![did, at, rkey, over])?;
    for (did, rkey, cid, value, created_at, group) in rows {
        let value = serde_json::from_str(&value).unwrap_or(Value::Null);
        let row = Pooled {
            did,
            rkey,
            cid,
            value,
            created_at,
        };
        found.push(found_pooled(group, row));
    }
    drawn(r, p, found, Some(did))
}

/// `public`, a [`super::feed::chronological`] page (`uri`, `key`, `tie`),
/// as galleries found for a page.
pub(super) fn found_public(public: Vec<(String, String, String)>) -> Vec<(String, String, Found)> {
    public
        .into_iter()
        .map(|(uri, key, tie)| (key, tie, Found::Public(uri)))
        .collect()
}

/// `row`, a gallery in `group`'s members-only pool, as one found for a
/// page, by when it was put in and its URI.
fn found_pooled(group: String, row: Pooled) -> (String, String, Found) {
    let uri = format!("at://{}/{GALLERY}/{}", row.did, row.rkey);
    (row.created_at.clone(), uri, Found::Pooled(group, row))
}

/// A page of what was `found`, the latest first, as `galleryView`s, each
/// in a pool with its group: as its members see them, or, for `own`,
/// their author, in a group they left as they alone see it.
pub(super) fn drawn(
    r: &Reader,
    p: &Params,
    mut found: Vec<(String, String, Found)>,
    own: Option<&str>,
) -> Result<Value, Failure> {
    found.sort_by(|a, b| (&b.0, &b.1).cmp(&(&a.0, &a.1)));
    let (found, cursor) = page(found, p.limit(), |(key, tie, _)| {
        (key.as_str(), tie.as_str())
    });

    let mut order = Vec::new();
    let mut public = Vec::new();
    let mut pooled: HashMap<String, Vec<Pooled>> = HashMap::new();
    let mut private: HashMap<String, Vec<Pooled>> = HashMap::new();
    for (_, tie, f) in found {
        match f {
            Found::Public(uri) => {
                public.push(uri.clone());
                order.push(uri);
            }
            Found::Pooled(group, row) => {
                order.push(tie);
                pooled.entry(group).or_default().push(row);
            }
            Found::Private(row) => {
                order.push(tie);
                private.entry(row.did.clone()).or_default().push(row);
            }
        }
    }
    let public: Vec<&str> = public.iter().map(String::as_str).collect();
    let mut views: HashMap<String, Value> = HashMap::new();
    let mut keep = |view: Value| {
        let uri = view["uri"].as_str().unwrap_or_default().to_string();
        views.entry(uri).or_insert(view);
    };
    r.galleries_at(&public)?.into_iter().for_each(&mut keep);
    for (group, rows) in pooled {
        let left = match own {
            Some(did) => !r.standing(&group, did)?.member,
            None => false,
        };
        r.pooled_views(&group, rows, left)?
            .into_iter()
            .for_each(&mut keep);
    }
    for (account, rows) in private {
        r.private_galleries(&account, rows)?
            .into_iter()
            .for_each(&mut keep);
    }
    let items: Vec<Value> = order.iter().filter_map(|u| views.remove(u)).collect();
    let mut answer = json!({"items": items});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The group the `group` parameter names, which the index keeps.
fn group_param(r: &Reader, p: &Params) -> Result<Kept, Failure> {
    let actor = p.required("group")?;
    let not_found = || Failure::new(StatusCode::BAD_REQUEST, "NotFound", "Group not found");
    let did = r.resolve(actor)?.ok_or_else(not_found)?;
    r.group_kept(&did)?.ok_or_else(not_found)
}

/// `social.grain.group.getRules`: a group's rules, numbered, to its
/// members; none to anyone else.
pub fn get_rules(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let g = group_param(r, p)?;
    Ok(json!({"group": r.group_ref(&g)?, "rules": r.rules(&g.did, true)?}))
}

/// `social.grain.group.getForumPosts`: a group's posts on redth.at with
/// pictures, the latest first ([`forum_sql`]), as its forum's policy has
/// them read: to whoever sees its face where it lets anyone read it, else
/// to its members and the group itself; none to anyone else. Each links
/// to its page on redth.at, the group named there by its handle.
pub fn get_forum_posts(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let g = group_param(r, p)?;
    let mut answer = json!({"group": r.group_ref(&g)?, "posts": []});
    let sees = match r.viewer {
        _ if g.forum_public => r.sees_face(&g)?,
        Some(viewer) if viewer == g.did => true,
        Some(viewer) => r.standing(&g.did, viewer)?.member,
        None => false,
    };
    if !sees {
        return Ok(answer);
    }
    let (at, after) = p.after(false)?;
    let (did, rkey) = pool_cursor(&after);
    let limit = p.limit();
    let bound = params![g.did, at, did, rkey, (limit + 1) as i64];
    let mut rows = pooled_rows(r, &forum_sql(), bound)?;
    let post_uri =
        |row: &Pooled| format!("at://{}/{}/{}", row.did, grain::space::FORUM_POST, row.rkey);
    let cursor = (rows.len() > limit).then(|| {
        rows.truncate(limit);
        rows.last()
            .map(|last| format!("{}::{}", last.created_at, post_uri(last)))
    });
    let dids: Vec<&str> = rows.iter().map(|row| row.did.as_str()).collect();
    let authors = r.profiles(&dids)?;
    let handle = r.group_handle(&g)?;
    let posts: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            let images: Vec<Value> = row.value["embed"]["images"]
                .as_array()?
                .iter()
                .filter_map(|i| forum_image(r, &g.did, &row.did, i))
                .collect();
            let author = authors.get(&row.did)?;
            let title = row.value["title"].as_str()?;
            // None of its pictures drawn here: nothing to show of it.
            (!images.is_empty()).then(|| {
                json!({
                    "uri": post_uri(row),
                    "cid": row.cid,
                    "url": format!("https://redth.at/c/{handle}/{}/{}", row.did, row.rkey),
                    "author": author,
                    "title": title,
                    "images": images,
                    "createdAt": row.created_at,
                })
            })
        })
        .collect();
    answer["posts"] = posts.into();
    put(&mut answer, "cursor", cursor.flatten());
    Ok(answer)
}

/// `image`, one of the pictures `author` posted in `group`'s forum, as a
/// `forumImage`: none where this server draws none, or it names no blob.
fn forum_image(r: &Reader, group: &str, author: &str, image: &Value) -> Option<Value> {
    let blob = BlobRef::from_json(&image["image"])?;
    let [thumb, full] = crate::spaces::picture::WIDTHS;
    let cid = blob.cid.to_string();
    let sized = |w| r.cdn.space_url_sized(group, "forum", author, &cid, Some(w));
    let mut view = json!({"thumb": sized(thumb)?, "fullsize": sized(full)?});
    put(
        &mut view,
        "alt",
        image["alt"].as_str().filter(|a| !a.is_empty()),
    );
    let ratio = &image["aspectRatio"];
    let side = |k: &str| ratio[k].as_i64().filter(|n| *n >= 1);
    if let (Some(width), Some(height)) = (side("width"), side("height")) {
        view["aspectRatio"] = json!({"width": width, "height": height});
    }
    Some(view)
}

/// `social.grain.group.getMembers`: to a member, the group's members,
/// those holding a role apart from the rest; and, to one holding
/// `admit`, who asked to join. Anyone else gets the group and where they
/// stand alone. What anyone does about them is done at the group's host.
pub fn get_members(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let g = group_param(r, p)?;
    let limit = p.limit();
    let mut answer = json!({"group": r.group_ref(&g)?, "admins": [], "members": []});
    let Some((state, s)) = r.viewer_state(&g)? else {
        return Ok(answer);
    };
    answer["viewer"] = state;
    if !s.member {
        return Ok(answer);
    }
    let admit = g.actions(&s.roles).iter().any(|a| a == "admit");
    let q = p.get("q");
    let (admins, members, all) = r.roster(&g, q)?;
    // The members holding no role, a page of them, by the cursor's DID.
    let after = p.get("cursor").unwrap_or_default();
    let mut page_of: Vec<Value> = members
        .into_iter()
        .filter(|m| m["did"].as_str().unwrap_or_default() > after)
        .collect();
    let counted = page_of.len();
    let cursor = (page_of.len() > limit).then(|| {
        page_of.truncate(limit);
        page_of
            .last()
            .map(|m| m["did"].as_str().unwrap_or_default().to_string())
    });
    let mut counts = json!({"all": all, "admins": admins.len(), "members": counted});
    if admit {
        let words = q.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
        let asked: Vec<(String, Option<String>, Option<String>, String)> =
            r.all(REQUESTS_SQL, [&g.did])?;
        let dids: Vec<&str> = asked.iter().map(|(d, ..)| d.as_str()).collect();
        let actors = r.actors(&dids)?;
        let requests: Vec<Value> = asked
            .iter()
            .filter_map(|(did, handle, message, at)| {
                let actor = &actors[did];
                let handle = match handle.as_ref().filter(|h| grain::lexicon::valid_handle(h)) {
                    Some(h) if actor.handle == "handle.invalid" => h.clone(),
                    _ => actor.handle.clone(),
                };
                let name = actor
                    .profile
                    .as_ref()
                    .and_then(|p| p.record.display_name.clone());
                if let Some(words) = &words {
                    let found = handle.to_lowercase().contains(words)
                        || name
                            .as_ref()
                            .is_some_and(|n| n.to_lowercase().contains(words));
                    if !found {
                        return None;
                    }
                }
                let mut view = json!({"did": did, "handle": handle, "createdAt": at});
                put(&mut view, "displayName", name);
                let avatar = actor.profile.as_ref().and_then(|p| {
                    let a = p.record.avatar.as_ref()?;
                    r.cdn.url(did, &a.0, AVATAR)
                });
                put(&mut view, "avatar", avatar);
                put(&mut view, "message", message.clone());
                Some(view)
            })
            .collect();
        counts["requests"] = requests.len().into();
        if !requests.is_empty() {
            answer["requests"] = requests.into();
        }
    }
    answer["admins"] = admins.into();
    answer["members"] = page_of.into();
    answer["counts"] = counts;
    put(&mut answer, "cursor", cursor.flatten());
    Ok(answer)
}

/// `social.grain.group.listGroups`: the groups worth browsing, the best
/// ranked first ([`list_sql`]); with `member`, the groups
/// that account is in where a new gallery may be posted, public or into a
/// pool, of those whose face the viewer sees: not a secret group with no
/// pool yet.
pub fn list_groups(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let limit = p.limit();
    if let Some(member) = p.get("member") {
        let Some(did) = r.resolve(member)? else {
            return Ok(json!({"groups": []}));
        };
        let theirs: Vec<(String,)> = r.all(GROUPS_OF_SQL, [did])?;
        let dids: Vec<&str> = theirs.iter().map(|(g,)| g.as_str()).collect();
        let kept = r.groups_kept(&dids)?;
        let mut groups = Vec::new();
        for g in dids.iter().filter_map(|d| kept.get(*d)) {
            if (g.galleries == "public" || g.pool) && r.sees_face(g)? {
                groups.push(g);
            }
        }
        groups.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        let views: rusqlite::Result<Vec<Value>> =
            groups.into_iter().map(|g| r.group_view(g, 0)).collect();
        return Ok(json!({"groups": views?}));
    }
    let (rank, after) = p.after(false)?;
    let over = (limit + 1) as i64;
    let rows: Vec<(String, String)> = r.all(&list_sql(), params![rank, after, over, r.viewer])?;
    let (rows, cursor) = page(rows, limit, |(did, rank)| (rank.as_str(), did.as_str()));
    let dids: Vec<&str> = rows.iter().map(|(d, _)| d.as_str()).collect();
    let kept = r.groups_kept(&dids)?;
    let views: rusqlite::Result<Vec<Value>> = dids
        .iter()
        .filter_map(|d| kept.get(*d))
        .map(|g| r.group_view(g, LISTED_MEMBERS))
        .collect();
    let mut answer = json!({"groups": views?});
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// The queries groups run, for their plans to be checked.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries: Vec<String> = [
        RULES_SQL,
        MEMBER_SQL,
        ASKED_SQL,
        MEMBERS_SQL,
        REQUESTS_SQL,
        GROUPS_OF_SQL,
        POOLS_UNMUTED_SQL,
        POOL_OF_ANY_SQL,
        OWN_IN_POOL_SQL,
    ]
    .map(String::from)
    .to_vec();
    queries.extend([
        groups_sql(),
        list_sql(),
        submitted_sql(),
        public_pool_sql(),
        public_count_sql(),
        members_pool_sql(),
        members_count_sql(),
        pool_of_sql(),
        forum_sql(),
        pool_all_sql(),
        pools_holding_sql(),
        own_pool_sql(),
        own_pool_count_sql(),
        own_holding_sql(),
    ]);
    queries
}
