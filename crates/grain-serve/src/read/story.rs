//! `social.grain.story.*`: the stories posted in the last day, by author,
//! one story by its URI, and an account's every story, expired or not.
//!
//! A private account's stories are records in its space, and the stories
//! an account shares with its close friends, records in its close friends'
//! ([`crate::index::private`], [`Kind`]), each shown only to those who see
//! that space, beside its public ones: merged with them in order, and
//! paged by one cursor of their time and URI across them all.

use super::moderation::{
    not_taken_down, shown, unblocked, unfiltered, unfiltered_private, unhidden, unhidden_by_author,
    unmuted, unpending,
};
use super::views::{STORY_MICROS, ago, put};
use super::{Params, Reader, list, page};
use crate::index::Row;
use crate::index::records::Story;
use crate::index::stories::{STORY, space_story};
use crate::private::Kind;
use crate::xrpc::Failure;
use rusqlite::{ToSql, params};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// What leaves a story `s` out of a list: its author not shown, or a
/// label that hides, whether from grain's labeler or its author.
fn listed() -> String {
    format!(
        "{} AND {} AND {}",
        shown("s.did"),
        unhidden("s.uri"),
        unhidden_by_author("s.uri")
    )
}

/// The columns of a story `r` in a space of `kind` that [`private_rows`]
/// reads.
fn private_columns(kind: Kind) -> String {
    format!(
        "{} AS uri, r.cid, r.did, r.created_at, r.value",
        kind.record_uri("r")
    )
}

/// Where `r`, a row of the records of `kind`, is a story of the account
/// `?1` that `viewer` sees, and that shows.
fn private_story(kind: Kind, viewer: &str) -> String {
    format!(
        "r.account = ?1 AND r.did = ?1 AND r.collection = '{STORY}' AND {} AND {}",
        kind.sees("?1", viewer),
        kind.shown("r")
    )
}

/// The stories in spaces `sql` selects, as [`private_columns`] has them:
/// their URIs `at:space/`, their `did` the account.
fn private_rows(
    r: &Reader,
    sql: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Row<Story>>> {
    let rows: Vec<(String, String, String, String, String)> = r.all(sql, params)?;
    let stories = rows.into_iter().filter_map(|(uri, cid, did, at, value)| {
        let record = serde_json::from_str(&value).ok()?;
        Some(Row {
            uri,
            cid,
            did,
            indexed_at: at,
            record,
        })
    });
    Ok(stories.collect())
}

/// A story, and the kind of space it is in: none for a public one.
type Placed = (Option<Kind>, Row<Story>);

/// The stories `sql` selects of each kind of space, a private account's
/// and its close friends', with `bound`: each marked with its kind.
fn spaced(
    r: &Reader,
    sql: fn(Kind) -> String,
    bound: &[&dyn ToSql],
) -> rusqlite::Result<Vec<Placed>> {
    let mut rows = Vec::new();
    for kind in Kind::ALL {
        let found = private_rows(r, &sql(kind), bound)?;
        rows.extend(found.into_iter().map(|s| (Some(kind), s)));
    }
    Ok(rows)
}

/// `public` stories and those in spaces, `spaced`, as one list, by when
/// they were made and their URI: the oldest first, or with `latest`, the
/// latest first.
fn merged(public: Vec<Row<Story>>, spaced: Vec<Placed>, latest: bool) -> Vec<Placed> {
    let public = public.into_iter().map(|s| (None, s));
    let mut all: Vec<Placed> = public.chain(spaced).collect();
    all.sort_by(|(_, a), (_, b)| {
        let order = (&a.record.created_at, &a.uri).cmp(&(&b.record.created_at, &b.uri));
        if latest { order.reverse() } else { order }
    });
    all
}

/// Each of `rows` as a `storyView`, in their order: the public ones as
/// [`Reader::stories`] draws them, those in spaces as
/// [`Reader::private_stories`] draws each kind's.
fn views(r: &Reader, rows: Vec<Placed>) -> rusqlite::Result<Vec<Value>> {
    let order: Vec<Option<Kind>> = rows.iter().map(|(kind, _)| *kind).collect();
    let mut public = Vec::new();
    let mut spaced: [Vec<Row<Story>>; 2] = [Vec::new(), Vec::new()];
    for (kind, story) in rows {
        match kind {
            Some(kind) => spaced[kind as usize].push(story),
            None => public.push(story),
        }
    }
    let [private, friends] = spaced;
    let mut public = r.stories(public)?.into_iter();
    let mut private = r.private_stories(Kind::Private, private)?.into_iter();
    let mut friends = r.private_stories(Kind::CloseFriends, friends)?.into_iter();
    let each = order.into_iter().filter_map(|kind| match kind {
        None => public.next(),
        Some(Kind::Private) => private.next(),
        Some(Kind::CloseFriends) => friends.next(),
    });
    Ok(each.collect())
}

/// The stories `?1` posted since `?2` that the viewer `?3` sees, the
/// oldest first.
pub fn stories_sql() -> String {
    format!(
        "SELECT * FROM story s WHERE s.did = ?1 AND s.created_at > ?2 AND {} AND {} AND {}
         ORDER BY s.created_at, s.uri",
        listed(),
        unfiltered("s.uri", "s.did", "?3"),
        unpending("s.uri", "s.did", "?3")
    )
}

/// What leaves a story `r` in a space of `kind` out of a list the viewer
/// `viewer` sees: a label their content filters hide, or the hold it is in
/// while it is scored.
fn private_listed(kind: Kind, viewer: &str) -> String {
    format!(
        "{} AND {}",
        unfiltered_private(kind, "r", viewer),
        unpending(&kind.record_uri("r"), "r.did", viewer)
    )
}

/// The stories `?1` posted in its space of `kind` since `?3` that the
/// viewer `?2` sees, the oldest first.
pub fn private_stories_sql(kind: Kind) -> String {
    format!(
        "SELECT {} FROM {}_record r WHERE {} AND {} AND r.created_at > ?3
         ORDER BY r.created_at, r.did, r.rkey",
        private_columns(kind),
        kind.name(),
        private_story(kind, "?2"),
        private_listed(kind, "?2")
    )
}

/// `social.grain.story.getStories`: an account's stories that stand,
/// public and in the spaces the viewer sees, the oldest first.
pub fn get_stories(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let since = ago(STORY_MICROS);
    let public = r.rows::<Story>(&stories_sql(), params![did, since, r.viewer])?;
    let spaced = spaced(r, private_stories_sql, params![did, r.viewer, since])?;
    let rows = merged(public, spaced, false);
    Ok(json!({ "stories": views(r, rows)? }))
}

/// The story `?1`, of an account shown, that no admin took down.
pub fn story_sql() -> String {
    format!(
        "SELECT * FROM story s WHERE s.uri = ?1 AND {} AND {}",
        shown("s.did"),
        not_taken_down("s.uri")
    )
}

/// The story `?3` in `?1`'s space of `kind`, where the viewer `?2` sees
/// it.
pub fn private_story_sql(kind: Kind) -> String {
    format!(
        "SELECT {} FROM {}_record r WHERE {} AND r.rkey = ?3",
        private_columns(kind),
        kind.name(),
        private_story(kind, "?2")
    )
}

/// The story `?2` in `?1`'s space of `kind`, where it shows to those the
/// space shows to, whoever asks: the space still one Grain shows
/// ([`Kind::stands`]), and neither its account nor the story taken down.
pub fn private_clip_sql(kind: Kind) -> String {
    format!(
        "SELECT {} FROM {}_record r WHERE r.account = ?1 AND r.did = ?1
           AND r.collection = '{STORY}' AND r.rkey = ?2 AND {} AND {}",
        private_columns(kind),
        kind.name(),
        kind.stands("?1"),
        kind.shown("r")
    )
}

/// The story at `uri`, public or in a private account's space or a close
/// friends' (by its `at:space/` URI), whose clip grain-serve streams to
/// whoever holds a URL it signed for it ([`crate::clip`]): where it shows,
/// as [`get_story`] would answer it to one who sees it; none otherwise.
pub fn clip_story(r: &Reader, uri: &str) -> rusqlite::Result<Option<Row<Story>>> {
    let rows = match space_story(uri) {
        Some((kind, account, rkey)) => {
            private_rows(r, &private_clip_sql(kind), params![account, rkey])?
        }
        None => r.rows::<Story>(&story_sql(), [uri])?,
    };
    Ok(rows.into_iter().next())
}

/// The story at `uri` as the viewer sees it, as `getStory` answers it:
/// labels and all, expired or not; none where there is none to show or an
/// admin took it down. One in a private account's space or a close
/// friends', by its `at:space/` URI, only to those who see it.
pub fn story_view(r: &Reader, uri: &str) -> rusqlite::Result<Option<Value>> {
    Ok(match space_story(uri) {
        Some((kind, account, rkey)) => {
            let found = params![account, r.viewer, rkey];
            let rows = private_rows(r, &private_story_sql(kind), found)?;
            r.private_stories(kind, rows)?.pop()
        }
        None => {
            let rows = r.rows::<Story>(&story_sql(), [uri])?;
            r.stories(rows)?.pop()
        }
    })
}

/// `social.grain.story.getStory`: the story, as [`story_view`] has it.
pub fn get_story(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = r.record_uri(p, "story")?;
    let mut answer = json!({});
    put(&mut answer, "story", story_view(r, &uri)?);
    Ok(answer)
}

/// The stories `?1` posted, expired or not, that a list shows the viewer
/// `?2`, the latest first, after the cursor's `?3` and `?4`.
pub fn archive_sql() -> String {
    format!(
        "SELECT * FROM story s WHERE s.did = ?1 AND {} AND {} AND {} AND {}
           AND (s.created_at, s.uri) < (?3, ?4)
         ORDER BY s.created_at DESC, s.uri DESC LIMIT ?5",
        listed(),
        unblocked("s.did", "?2"),
        unfiltered("s.uri", "s.did", "?2"),
        unpending("s.uri", "s.did", "?2")
    )
}

/// The stories `?1` posted in its space of `kind`, expired or not, that
/// the viewer `?2` sees, the latest first, after the cursor's `?3` and
/// `?4`.
pub fn private_archive_sql(kind: Kind) -> String {
    format!(
        "SELECT {} FROM {}_record r WHERE {} AND {} AND r.created_at <= ?3
           AND (r.created_at, {}) < (?3, ?4)
         ORDER BY r.created_at DESC, r.did DESC, r.rkey DESC LIMIT ?5",
        private_columns(kind),
        kind.name(),
        private_story(kind, "?2"),
        private_listed(kind, "?2"),
        kind.record_uri("r")
    )
}

/// `social.grain.story.getArchive`: an account's stories, public and in
/// the spaces the viewer sees, the latest first, those that have expired
/// as well as those that stand.
pub fn get_archive(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let params = params![did, r.viewer, at, after, (limit + 1) as i64];
    let public = r.rows::<Story>(&archive_sql(), params)?;
    let spaced = spaced(r, private_archive_sql, params)?;
    let rows = merged(public, spaced, true);
    let (rows, cursor) = page(rows, limit, |(_, s)| {
        (s.record.created_at.as_str(), s.uri.as_str())
    });
    let mut answer = json!({ "stories": views(r, rows)? });
    put(&mut answer, "cursor", cursor);
    Ok(answer)
}

/// An author of stories: their DID, how many, the latest's time, and of
/// those the viewer watched, the latest's time, and how many they did not.
type Author = (String, i64, String, Option<String>, i64);

/// A story in a space the viewer sees: its account, when it was made, and
/// whether the viewer watched it.
type Spaced = (String, String, bool);

/// SQL that holds where the tray of `viewer` takes in `account`: one they
/// follow, or themselves; signed out, following no one, every account.
fn in_tray(account: &str, viewer: &str) -> String {
    format!(
        "({viewer} IS NULL OR {account} = {viewer} OR EXISTS
           (SELECT 1 FROM follow f WHERE f.did = {viewer} AND f.subject = {account}))"
    )
}

/// Of the accounts `among` holds, each with stories since `?1` that a
/// list shows the viewer `?2`: how many, the latest, and of those the
/// viewer watched, the latest, and how many they did not.
fn public_authors(among: &str) -> String {
    format!(
        "SELECT s.did, count(*), max(s.created_at) AS latest,
                max(CASE WHEN v.subject IS NOT NULL THEN s.created_at END),
                sum(CASE WHEN v.subject IS NULL THEN 1 ELSE 0 END)
         FROM story s LEFT JOIN story_view v ON v.did = ?2 AND v.subject = s.uri
         WHERE s.created_at > ?1 AND {among} AND {} AND {} AND {} AND {} AND {}
         GROUP BY s.did",
        listed(),
        unblocked("s.did", "?2"),
        unmuted("s.did", "?2"),
        unfiltered("s.uri", "s.did", "?2"),
        unpending("s.uri", "s.did", "?2")
    )
}

/// Each account in the tray of the viewer `?2` ([`in_tray`]) with stories
/// since `?1` that a list shows them, the latest first, as
/// [`public_authors`] counts them.
pub fn authors_sql() -> String {
    format!(
        "{} ORDER BY latest DESC, s.did",
        public_authors(&in_tray("s.did", "?2"))
    )
}

/// Each of the accounts `?3` with stories since `?1` that a list shows
/// the viewer `?2`, as [`public_authors`] counts them.
pub fn live_sql() -> String {
    public_authors("s.did IN (SELECT value FROM json_each(?3))")
}

/// The stories since `?1` in the spaces of `kind` the viewer `?2` sees,
/// of the accounts `among` holds that they did not mute: each one's
/// account, when it was made, and whether the viewer watched it.
fn spaced_authors(kind: Kind, among: &str) -> String {
    format!(
        "SELECT r.account, r.created_at, v.subject IS NOT NULL
         FROM {t}_member m
         JOIN {t}_record r ON r.account = m.account AND r.did = m.account
           AND r.collection = '{STORY}' AND r.created_at > ?1
         LEFT JOIN story_view v ON v.did = ?2 AND v.subject = {}
         WHERE m.did = ?2 AND {among} AND {} AND {} AND {} AND {}",
        kind.record_uri("r"),
        kind.sees("m.account", "?2"),
        kind.shown("r"),
        unmuted("m.account", "?2"),
        private_listed(kind, "?2"),
        t = kind.name(),
    )
}

/// [`spaced_authors`] of the accounts in the viewer's tray
/// ([`in_tray`]). So no one gets into a stranger's tray by naming them a
/// close friend.
pub fn private_authors_sql(kind: Kind) -> String {
    spaced_authors(kind, &in_tray("m.account", "?2"))
}

/// [`spaced_authors`] of the accounts `?3`.
pub fn private_live_sql(kind: Kind) -> String {
    spaced_authors(kind, "m.account IN (SELECT value FROM json_each(?3))")
}

/// `public`'s authors with the stories in spaces of `spaced` counted in:
/// the latest first.
fn with_spaced(mut authors: Vec<Author>, spaced: &[Spaced]) -> Vec<Author> {
    for (did, at, viewed) in spaced {
        let i = match authors.iter().position(|a| a.0 == *did) {
            Some(i) => i,
            None => {
                authors.push((did.clone(), 0, at.clone(), None, 0));
                authors.len() - 1
            }
        };
        let author = &mut authors[i];
        author.1 += 1;
        author.2 = author.2.clone().max(at.clone());
        match *viewed {
            true => author.3 = author.3.take().max(Some(at.clone())),
            false => author.4 += 1,
        }
    }
    authors.sort_by(|a, b| (&b.2, &a.0).cmp(&(&a.2, &b.0)));
    authors
}

/// Whether `author`'s ring is its close friends', `friends` the stories it
/// shared with them that the viewer sees: one of those the viewer has not
/// watched, or, the viewer having watched all of the author's, any of
/// them.
fn ringed(author: &Author, friends: &[Spaced]) -> bool {
    let caught_up = author.4 == 0;
    let mut theirs = friends.iter().filter(|(did, _, _)| *did == author.0);
    theirs.any(|(_, _, viewed)| caught_up || !*viewed)
}

/// `social.grain.story.getAuthors`: the story tray, those the viewer
/// follows and the viewer, or signed out, everyone.
pub fn get_authors(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let since = ago(STORY_MICROS);
    let public: Vec<Author> = r.all(&authors_sql(), params![since, r.viewer])?;
    let seen = |kind: Kind| r.all::<Spaced>(&private_authors_sql(kind), params![since, r.viewer]);
    let (private, friends) = (seen(Kind::Private)?, seen(Kind::CloseFriends)?);
    let rows = with_spaced(with_spaced(public, &private), &friends);
    let dids: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    let profiles = r.profiles(&dids)?;
    let authors: Vec<Value> = rows
        .iter()
        .map(|row| {
            let (did, count, latest, last_viewed, unviewed) = row;
            let mut author = Map::new();
            author.insert("profile".into(), profiles[did].clone());
            author.insert("storyCount".into(), (*count).into());
            author.insert("latestAt".into(), latest.as_str().into());
            if r.viewer.is_some() {
                author.insert("unviewedCount".into(), (*unviewed).into());
                if let Some(at) = last_viewed {
                    author.insert("lastViewedAt".into(), at.as_str().into());
                }
            }
            if ringed(row, &friends) {
                author.insert("closeFriends".into(), true.into());
            }
            Value::Object(author)
        })
        .collect();
    Ok(json!({ "authors": authors }))
}

impl Reader<'_> {
    /// The `stories` of each of `dids` with any up now that the viewer
    /// sees, as a `profileView` carries them: how many, and as
    /// [`get_authors`] counts them for the viewer, how many they have not
    /// watched and whether its ring is its close friends'.
    pub fn live_stories(&self, dids: &[&str]) -> rusqlite::Result<HashMap<String, Value>> {
        if dids.is_empty() {
            return Ok(HashMap::new());
        }
        let (since, among) = (ago(STORY_MICROS), list(dids));
        let bound = params![since, self.viewer, among];
        let public: Vec<Author> = self.all(&live_sql(), bound)?;
        let seen = |kind: Kind| self.all::<Spaced>(&private_live_sql(kind), bound);
        let (private, friends) = (seen(Kind::Private)?, seen(Kind::CloseFriends)?);
        let rows = with_spaced(with_spaced(public, &private), &friends);
        let each = rows.iter().map(|row| {
            let mut stories = json!({ "count": row.1 });
            if self.viewer.is_some() {
                stories["unviewedCount"] = row.4.into();
            }
            if ringed(row, &friends) {
                stories["closeFriends"] = true.into();
            }
            (row.0.clone(), stories)
        });
        Ok(each.collect())
    }
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries = vec![
        stories_sql(),
        story_sql(),
        authors_sql(),
        live_sql(),
        archive_sql(),
    ];
    for kind in Kind::ALL {
        queries.extend([
            private_stories_sql(kind),
            private_story_sql(kind),
            private_clip_sql(kind),
            private_archive_sql(kind),
            private_authors_sql(kind),
            private_live_sql(kind),
            crate::index::stories::private_viewed_sql(kind),
        ]);
    }
    queries
}
