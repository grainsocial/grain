//! `social.grain.story.*`: the stories posted in the last day, by author,
//! one story by its URI, and an account's every story, expired or not.
//!
//! A private account's stories are records in its space
//! ([`crate::index::private`]), shown only to those who see it, beside its
//! public ones: merged with them in order, and paged by one cursor of
//! their time and URI across both.

use super::moderation::{
    not_taken_down, shown, unblocked, unfiltered, unfiltered_private, unhidden, unhidden_by_author,
    unmuted, unpending,
};
use super::views::{STORY_MICROS, ago, put};
use super::{Params, Reader, page};
use crate::index::Row;
use crate::index::private::{record_uri, sees};
use crate::index::records::Story;
use crate::index::stories::{STORY, space_story};
use crate::xrpc::Failure;
use rusqlite::params;
use serde_json::{Map, Value, json};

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

/// The columns of a private story `r` that [`private_rows`] reads.
fn private_columns() -> String {
    format!(
        "{} AS uri, r.cid, r.did, r.created_at, r.value",
        record_uri("r")
    )
}

/// Where `r`, a row of `private_record`, is a story of the account `?1`
/// that `viewer` sees, and that shows.
fn private_story(viewer: &str) -> String {
    format!(
        "r.account = ?1 AND r.did = ?1 AND r.collection = '{STORY}' AND {} AND {}",
        sees("?1", viewer),
        crate::index::private::shown("r")
    )
}

/// The private stories `sql` selects, as [`private_columns`] has them:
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

/// `public` and `private` stories as one list, each marked whether it is
/// private, by when they were made and their URI: the oldest first, or
/// with `latest`, the latest first.
fn merged(
    public: Vec<Row<Story>>,
    private: Vec<Row<Story>>,
    latest: bool,
) -> Vec<(bool, Row<Story>)> {
    let public = public.into_iter().map(|s| (false, s));
    let mut all: Vec<(bool, Row<Story>)> = public
        .chain(private.into_iter().map(|s| (true, s)))
        .collect();
    all.sort_by(|(_, a), (_, b)| {
        let order = (&a.record.created_at, &a.uri).cmp(&(&b.record.created_at, &b.uri));
        if latest { order.reverse() } else { order }
    });
    all
}

/// Each of `rows` as a `storyView`, in their order: the public ones as
/// [`Reader::stories`] draws them, the private as
/// [`Reader::private_stories`].
fn views(r: &Reader, rows: Vec<(bool, Row<Story>)>) -> rusqlite::Result<Vec<Value>> {
    let order: Vec<bool> = rows.iter().map(|(private, _)| *private).collect();
    let (private, public): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(private, _)| *private);
    let private = private.into_iter().map(|(_, s)| s).collect();
    let public = public.into_iter().map(|(_, s)| s).collect();
    let mut private = r.private_stories(private)?.into_iter();
    let mut public = r.stories(public)?.into_iter();
    let each = order.into_iter().filter_map(|is_private| match is_private {
        true => private.next(),
        false => public.next(),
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

/// What leaves a story `r` in a private account's space out of a list
/// the viewer `viewer` sees: a label their content filters hide, or the
/// hold it is in while it is scored.
fn private_listed(viewer: &str) -> String {
    format!(
        "{} AND {}",
        unfiltered_private("r", viewer),
        unpending(&record_uri("r"), "r.did", viewer)
    )
}

/// The stories `?1` posted in its space since `?3` that the viewer `?2`
/// sees, the oldest first.
pub fn private_stories_sql() -> String {
    format!(
        "SELECT {} FROM private_record r WHERE {} AND {} AND r.created_at > ?3
         ORDER BY r.created_at, r.did, r.rkey",
        private_columns(),
        private_story("?2"),
        private_listed("?2")
    )
}

/// `social.grain.story.getStories`: an account's stories that stand,
/// public and private, the oldest first.
pub fn get_stories(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let since = ago(STORY_MICROS);
    let public = r.rows::<Story>(&stories_sql(), params![did, since, r.viewer])?;
    let private = private_rows(r, &private_stories_sql(), params![did, r.viewer, since])?;
    let rows = merged(public, private, false);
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

/// The story `?3` in `?1`'s space, where the viewer `?2` sees it.
pub fn private_story_sql() -> String {
    format!(
        "SELECT {} FROM private_record r WHERE {} AND r.rkey = ?3",
        private_columns(),
        private_story("?2")
    )
}

/// The story `?2` in `?1`'s space, where it shows to those the space
/// shows to, whoever asks: the account still private, and neither it nor
/// the story taken down.
pub fn private_clip_sql() -> String {
    format!(
        "SELECT {} FROM private_record r WHERE r.account = ?1 AND r.did = ?1
           AND r.collection = '{STORY}' AND r.rkey = ?2 AND {} AND {}",
        private_columns(),
        crate::index::private::private("?1"),
        crate::index::private::shown("r")
    )
}

/// The story at `uri`, public or in a private account's space (by its
/// `at:space/` URI), whose clip grain-serve streams to whoever holds a
/// URL it signed for it ([`crate::clip`]): where it shows, as
/// [`get_story`] would answer it to one who sees it; none otherwise.
pub fn clip_story(r: &Reader, uri: &str) -> rusqlite::Result<Option<Row<Story>>> {
    let rows = match space_story(uri) {
        Some((account, rkey)) => private_rows(r, &private_clip_sql(), params![account, rkey])?,
        None => r.rows::<Story>(&story_sql(), [uri])?,
    };
    Ok(rows.into_iter().next())
}

/// `social.grain.story.getStory`: the story, labels and all, expired or
/// not; nothing where there is none to show or an admin took it down. A
/// private account's, by its `at:space/` URI, only to those who see it.
pub fn get_story(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let uri = r.record_uri(p, "story")?;
    let story = match space_story(&uri) {
        Some((account, rkey)) => {
            let found = params![account, r.viewer, rkey];
            let rows = private_rows(r, &private_story_sql(), found)?;
            r.private_stories(rows)?.pop()
        }
        None => {
            let rows = r.rows::<Story>(&story_sql(), [&uri])?;
            r.stories(rows)?.pop()
        }
    };
    let mut answer = json!({});
    put(&mut answer, "story", story);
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

/// The stories `?1` posted in its space, expired or not, that the viewer
/// `?2` sees, the latest first, after the cursor's `?3` and `?4`.
pub fn private_archive_sql() -> String {
    format!(
        "SELECT {} FROM private_record r WHERE {} AND {} AND r.created_at <= ?3
           AND (r.created_at, {}) < (?3, ?4)
         ORDER BY r.created_at DESC, r.did DESC, r.rkey DESC LIMIT ?5",
        private_columns(),
        private_story("?2"),
        private_listed("?2"),
        record_uri("r")
    )
}

/// `social.grain.story.getArchive`: an account's stories, public and
/// private, the latest first, those that have expired as well as those
/// that stand.
pub fn get_archive(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let did = r.actor(p)?;
    let limit = p.limit();
    let (at, after) = p.after(false)?;
    let params = params![did, r.viewer, at, after, (limit + 1) as i64];
    let public = r.rows::<Story>(&archive_sql(), params)?;
    let private = private_rows(r, &private_archive_sql(), params)?;
    let rows = merged(public, private, true);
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

/// Each account with stories since `?1` that a list shows the viewer
/// `?2`, the latest first: how many, the latest, and of those the viewer
/// watched, the latest, and how many they did not.
pub fn authors_sql() -> String {
    format!(
        "SELECT s.did, count(*), max(s.created_at) AS latest,
                max(CASE WHEN v.subject IS NOT NULL THEN s.created_at END),
                sum(CASE WHEN v.subject IS NULL THEN 1 ELSE 0 END)
         FROM story s LEFT JOIN story_view v ON v.did = ?2 AND v.subject = s.uri
         WHERE s.created_at > ?1 AND {} AND {} AND {} AND {} AND {}
         GROUP BY s.did ORDER BY latest DESC, s.did",
        listed(),
        unblocked("s.did", "?2"),
        unmuted("s.did", "?2"),
        unfiltered("s.uri", "s.did", "?2"),
        unpending("s.uri", "s.did", "?2")
    )
}

/// The stories since `?1` in the spaces the viewer `?2` sees, of accounts
/// they did not mute: each one's account, when it was made, and whether
/// the viewer watched it.
pub fn private_authors_sql() -> String {
    format!(
        "SELECT r.account, r.created_at, v.subject IS NOT NULL
         FROM private_member m
         JOIN private_record r ON r.account = m.account AND r.did = m.account
           AND r.collection = '{STORY}' AND r.created_at > ?1
         LEFT JOIN story_view v ON v.did = ?2 AND v.subject = {}
         WHERE m.did = ?2 AND {} AND {} AND {} AND {}",
        record_uri("r"),
        sees("m.account", "?2"),
        crate::index::private::shown("r"),
        unmuted("m.account", "?2"),
        private_listed("?2")
    )
}

/// `public`'s authors with the private stories of `private` counted in,
/// each its account, when it was made and whether the viewer watched it:
/// the latest first.
fn with_private(mut authors: Vec<Author>, private: Vec<(String, String, bool)>) -> Vec<Author> {
    for (did, at, viewed) in private {
        let i = match authors.iter().position(|a| a.0 == did) {
            Some(i) => i,
            None => {
                authors.push((did, 0, at.clone(), None, 0));
                authors.len() - 1
            }
        };
        let author = &mut authors[i];
        author.1 += 1;
        author.2 = author.2.clone().max(at.clone());
        match viewed {
            true => author.3 = author.3.take().max(Some(at)),
            false => author.4 += 1,
        }
    }
    authors.sort_by(|a, b| (&b.2, &a.0).cmp(&(&a.2, &b.0)));
    authors
}

/// `social.grain.story.getAuthors`.
pub fn get_authors(r: &Reader, _: &Params) -> Result<Value, Failure> {
    let since = ago(STORY_MICROS);
    let public: Vec<Author> = r.all(&authors_sql(), params![since, r.viewer])?;
    let private = r.all(&private_authors_sql(), params![since, r.viewer])?;
    let rows = with_private(public, private);
    let dids: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    let profiles = r.profiles(&dids)?;
    let authors: Vec<Value> = rows
        .iter()
        .map(|(did, count, latest, last_viewed, unviewed)| {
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
            Value::Object(author)
        })
        .collect();
    Ok(json!({ "authors": authors }))
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        stories_sql(),
        story_sql(),
        authors_sql(),
        archive_sql(),
        private_stories_sql(),
        private_story_sql(),
        private_clip_sql(),
        private_archive_sql(),
        private_authors_sql(),
        crate::index::stories::private_viewed_sql(),
    ]
}
