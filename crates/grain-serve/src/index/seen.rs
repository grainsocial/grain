//! Which galleries each account saw in its feeds, and when
//! (`gallery_seen`), for For You to put what it saw before below what it
//! has not ([`crate::read::foryou`]): private to it, kept here and nowhere
//! else, so nothing on the network rebuilds them, and shown to no one, the
//! gallery's photographer included. One seen again within an hour is the
//! same visit's, and counts once. A sighting is kept thirty days, as long
//! as For You looks back where it starts cold.

use super::Index;
use super::private::{record_uri, sees, shown};
use crate::read::private::gallery_of;
use grain::keys::iso;
use rusqlite::params;
use std::sync::LazyLock;

/// How long a sighting is kept, in microseconds: thirty days.
pub const SEEN_KEPT_MICROS: u64 = 30 * 24 * 60 * 60 * 1_000_000;

/// How long after a sighting another of the same gallery counts for
/// nothing, in microseconds: an hour.
pub const VISIT_MICROS: u64 = 60 * 60 * 1_000_000;

/// Keeps that `?1` saw each of the public galleries `?2` at `?3`, not
/// their own, nor one they saw since `?4`.
pub const SEEN_SQL: &str = "INSERT OR IGNORE INTO gallery_seen (did, subject, created_at)
     SELECT ?1, g.uri, ?3 FROM gallery g
     WHERE g.uri IN (SELECT value FROM json_each(?2)) AND g.did <> ?1
       AND NOT EXISTS (SELECT 1 FROM gallery_seen s
         WHERE s.did = ?1 AND s.subject = g.uri AND s.created_at > ?4)";

/// Keeps that `?1` saw the gallery `?4` in `?2`'s space at `?3`, where they
/// see it and it shows, and did not see it since `?5`.
pub fn private_seen_sql() -> String {
    let uri = record_uri("r");
    format!(
        "INSERT OR IGNORE INTO gallery_seen (did, subject, created_at)
         SELECT ?1, {uri}, ?3 FROM private_record r
         WHERE r.account = ?2 AND r.did = ?2 AND r.collection = 'social.grain.gallery'
           AND r.rkey = ?4 AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM gallery_seen s
             WHERE s.did = ?1 AND s.subject = {uri} AND s.created_at > ?5)",
        sees("?2", "?1"),
        shown("r"),
    )
}

/// [`private_seen_sql`], made once.
static PRIVATE_SEEN_SQL: LazyLock<String> = LazyLock::new(private_seen_sql);

impl Index {
    /// Keeps that `did` saw each of `uris` the index holds as a gallery of
    /// another's, a public one or one in a space `did` sees, at `at`, in
    /// microseconds, and lets go of sightings older than
    /// [`SEEN_KEPT_MICROS`] before it; how many sightings are new.
    pub fn mark_seen(&self, did: &str, uris: &[&str], at: u64) -> rusqlite::Result<usize> {
        let (now, visit) = (iso(at), iso(at.saturating_sub(VISIT_MICROS)));
        let public = serde_json::to_string(uris).expect("strings are JSON");
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let mut marked = tx.execute(SEEN_SQL, params![did, public, now, visit])?;
        let spaced = uris.iter().filter_map(|u| gallery_of(u));
        for (account, rkey) in spaced.filter(|(account, _)| account != did) {
            marked += tx.execute(&PRIVATE_SEEN_SQL, params![did, account, now, rkey, visit])?;
        }
        let before = iso(at.saturating_sub(SEEN_KEPT_MICROS));
        tx.execute("DELETE FROM gallery_seen WHERE created_at < ?1", [before])?;
        tx.commit()?;
        Ok(marked)
    }
}

#[cfg(test)]
mod tests {
    use super::{SEEN_KEPT_MICROS, VISIT_MICROS};
    use crate::index::Index;
    use serde_json::json;

    #[test]
    fn a_sighting_is_kept_once_a_visit_of_anothers_gallery_for_thirty_days() {
        let index = Index::memory().unwrap();
        let (viewer, author) = ("did:plc:b", "did:plc:a");
        let gallery = "at://did:plc:a/social.grain.gallery/3l3";
        let gone = "at://did:plc:a/social.grain.gallery/3l4";
        let record = json!({"$type": "social.grain.gallery", "title": "Fog",
            "createdAt": "2026-10-31T12:00:00.000Z"});
        let cid = atproto::Cid::of_cbor(b"gallery").to_string();
        index.put(gallery, &cid, &record).unwrap();

        let at = grain::keys::now_micros();
        let saw = |did: &str, at: u64| index.mark_seen(did, &[gallery, gone], at).unwrap();
        assert_eq!(saw(author, at), 0, "their own");
        assert_eq!(saw(viewer, at), 1);
        assert_eq!(saw(viewer, at + VISIT_MICROS / 2), 0, "the same visit");
        assert_eq!(saw(viewer, at + 2 * VISIT_MICROS), 1);
        let kept = |did: &str| -> i64 {
            let sql = "SELECT count(*) FROM gallery_seen WHERE did = ?1";
            index.read(|db| db.query_row(sql, [did], |r| r.get(0)).unwrap())
        };
        assert_eq!(kept(viewer), 2);
        // Each is let go of, whoever's it is, once thirty days old.
        let later = at + SEEN_KEPT_MICROS + VISIT_MICROS;
        assert_eq!(saw("did:plc:c", later), 1);
        assert_eq!((kept(viewer), kept("did:plc:c")), (1, 1));
    }
}
