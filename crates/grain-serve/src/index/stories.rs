//! Which stories each account watched (`story_view`): private to it, kept
//! here and nowhere else, so nothing on the network rebuilds them. A view
//! matters only while its story stands, a day, so one is kept a week. A
//! story in a private account's space, or in an account's close friends',
//! is kept watched by its `at:space/` URI, by those who see it.

use super::Index;
use crate::private::Kind;
use atproto::space::SpaceRecordUri;
use rusqlite::params;
use std::sync::LazyLock;

/// How long a view is kept, in microseconds: a week.
pub const VIEW_KEPT_MICROS: u64 = 7 * 24 * 60 * 60 * 1_000_000;

/// A story's collection.
pub const STORY: &str = "social.grain.story";

/// The kind, account and record key of the story `uri` names in a
/// private account's space or a close friends', by the account: none
/// where it names none.
pub fn space_story(uri: &str) -> Option<(Kind, String, String)> {
    let at = SpaceRecordUri::parse(uri).ok()?;
    let kind = Kind::of(&at.space)?;
    let own = at.author == at.space.authority && at.collection == STORY;
    own.then_some((kind, at.space.authority, at.rkey))
}

/// Keeps that `?1` watched the story `?4` in `?2`'s space of `kind` at
/// `?3`, where they see it and it shows.
pub fn private_viewed_sql(kind: Kind) -> String {
    format!(
        "INSERT OR IGNORE INTO story_view (did, subject, created_at)
         SELECT ?1, {}, ?3 FROM {}_record r
         WHERE r.account = ?2 AND r.did = ?2 AND r.collection = '{STORY}' AND r.rkey = ?4
           AND {} AND {}",
        kind.record_uri("r"),
        kind.name(),
        kind.sees("?2", "?1"),
        kind.shown("r")
    )
}

/// [`private_viewed_sql`] of each kind.
static VIEWED_SQL: [LazyLock<String>; 2] = [
    LazyLock::new(|| private_viewed_sql(Kind::Private)),
    LazyLock::new(|| private_viewed_sql(Kind::CloseFriends)),
];

impl Index {
    /// Keeps that `did` watched each of `uris` the index holds as a story,
    /// a public one or one in a space `did` sees, at `at`, and lets go of
    /// views older than a week before it; how many views are new.
    pub fn mark_viewed(&self, did: &str, uris: &[&str], at: &str) -> rusqlite::Result<usize> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let spaced: Vec<(Kind, String, String)> =
            uris.iter().filter_map(|u| space_story(u)).collect();
        let uris = serde_json::to_string(uris).expect("strings are JSON");
        let mut marked = tx.execute(
            "INSERT OR IGNORE INTO story_view (did, subject, created_at)
             SELECT ?1, s.uri, ?3 FROM story s WHERE s.uri IN (SELECT value FROM json_each(?2))",
            params![did, uris, at],
        )?;
        for (kind, account, rkey) in &spaced {
            let sql = &VIEWED_SQL[*kind as usize];
            marked += tx.execute(sql, params![did, account, at, rkey])?;
        }
        let before = grain::keys::iso(grain::keys::now_micros().saturating_sub(VIEW_KEPT_MICROS));
        tx.execute("DELETE FROM story_view WHERE created_at < ?1", [before])?;
        tx.commit()?;
        Ok(marked)
    }
}

#[cfg(test)]
mod tests {
    use crate::index::Index;
    use serde_json::json;

    #[test]
    fn a_view_is_kept_of_a_story_held_and_for_a_week() {
        let index = Index::memory().unwrap();
        let story = "at://did:plc:a/social.grain.story/3l3";
        let record = json!({"$type": "social.grain.story", "aspectRatio": {"width": 9, "height": 16},
            "media": {"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}, "mimeType": "image/jpeg", "size": 1},
            "createdAt": "2026-10-31T12:00:00.000Z"});
        let cid = atproto::Cid::of_cbor(b"story").to_string();
        index.put(story, &cid, &record).unwrap();
        let gone = "at://did:plc:a/social.grain.story/3l4";
        let now = grain::keys::now_iso();
        assert_eq!(
            index
                .mark_viewed("did:plc:b", &[story, gone], &now)
                .unwrap(),
            1
        );
        assert_eq!(index.mark_viewed("did:plc:b", &[story], &now).unwrap(), 0);
        // One a month old is let go of when the next is kept.
        index
            .writing(|db| {
                db.execute(
                    "UPDATE story_view SET created_at = '2026-01-01T00:00:00.000Z' -- scans: story_view, a test's own",
                    [],
                )
            })
            .unwrap();
        index.mark_viewed("did:plc:c", &[gone], &now).unwrap();
        let left: i64 = index
            .read(|db| {
                db.query_row(
                    "SELECT count(*) FROM story_view -- scans: story_view, a test's own",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(left, 0);
    }
}
