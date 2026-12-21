//! What the index tells the keeper of grain's CDN ([`crate::edge`]): the
//! records with an image that a live path (the stream and
//! `refreshRecords`) put new or changed, for their images to be
//! warmed, and the images of what leaves the index or is taken down, or
//! that a record changed no longer has, as an avatar replaced, for the CDN
//! to forget. Backfill warms nothing, as what it puts is not new, but what
//! it finds deleted is forgotten as any deletion is.
//!
//! Neither waits on the keeper: it is told on a channel, and what it is
//! behind by [`crate::edge::QUEUED`] changes is dropped, and logged.

use super::records::{GroupDeclaration, Json, Record};
use super::schema::{shown, unhidden};
use super::{Applied, Index, record_uri};
use atproto::blob::BlobRef;
use rusqlite::Connection;
use tokio::sync::mpsc::{Sender, error::TrySendError};

/// An image, as the CDN names it: the account whose repo holds the blob,
/// and the blob's CID.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Image {
    pub did: String,
    pub cid: String,
}

/// What the CDN's keeper is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The record at this URI, of a collection with an image
    /// ([`IMAGES`]), is new or changed: its image is warmed.
    Warm(String),
    /// These images are gone from the index, or taken down: the CDN
    /// forgets them.
    Purge(Vec<Image>),
}

/// The collections whose records carry an image: each one's table, and
/// the column of its blob.
pub const IMAGES: &[(&str, &str, &str)] = &[
    ("social.grain.photo", "photo", "photo"),
    ("social.grain.story", "story", "media"),
    ("social.grain.actor.profile", "profile", "avatar"),
];

/// The images a record carries besides its own ([`IMAGES`]), which the CDN
/// forgets with it but is not warmed with: a story's clip's overlay, drawn
/// over the clip as it plays ([`crate::cdn::STORY_OVERLAY`]).
const ALSO: &[(&str, &str, &str)] = &[(
    "social.grain.story",
    "story",
    "json_extract(video, '$.overlay')",
)];

/// The table and blob column of `collection`'s image, if it has one: the
/// column named as the record's field.
pub(super) fn image_column(collection: &str) -> Option<(&'static str, &'static str)> {
    let found = IMAGES.iter().find(|(c, _, _)| *c == collection);
    found.map(|(_, table, column)| (*table, *column))
}

/// The images that `sql`, of one parameter, reads: each row an account's
/// DID and a blob, or none ([`image`]).
fn read(db: &Connection, sql: &str, param: &str) -> rusqlite::Result<Vec<Image>> {
    let mut stmt = db.prepare_cached(sql)?;
    let rows = stmt.query_map([param], image)?;
    rows.filter_map(Result::transpose).collect()
}

/// The image a row names, of the account its first column names, by the
/// blob in its second; none where it has no blob.
fn image(r: &rusqlite::Row) -> rusqlite::Result<Option<Image>> {
    let (did, blob): (String, Option<Json>) = (r.get(0)?, r.get(1)?);
    let blob = blob.and_then(|b| BlobRef::from_json(&b.0));
    Ok(blob.map(|blob| Image {
        did,
        cid: blob.cid.to_string(),
    }))
}

/// The images of the record at `uri`, if it is of a collection with any
/// ([`IMAGES`], [`ALSO`]) and the index holds it.
pub(super) fn record_images(db: &Connection, uri: &str) -> rusqlite::Result<Vec<Image>> {
    // A URI that names no record names no collection with an image.
    let collection = record_uri(uri).map_or("", |(_, collection, _)| collection);
    let mut images = Vec::new();
    for (_, table, column) in IMAGES
        .iter()
        .chain(ALSO)
        .filter(|(c, _, _)| *c == collection)
    {
        let sql = format!("SELECT did, {column} FROM {table} WHERE uri = ?1");
        images.extend(read(db, &sql, uri)?);
    }
    Ok(images)
}

/// Every image of the account `did`: its photos', its stories' and their
/// overlays, and its avatar.
pub(super) fn account_images(db: &Connection, did: &str) -> rusqlite::Result<Vec<Image>> {
    let mut images = Vec::new();
    for (_, table, column) in IMAGES.iter().chain(ALSO) {
        let sql = format!("SELECT did, {column} FROM {table} WHERE did = ?1");
        images.extend(read(db, &sql, did)?);
    }
    Ok(images)
}

/// The images of `subject`, an account's DID or a record's URI: an
/// account's every one ([`account_images`]), a gallery's photos', or a
/// photo's, story's or profile's own.
fn subject_images(db: &Connection, subject: &str) -> rusqlite::Result<Vec<Image>> {
    match record_uri(subject) {
        None => account_images(db, subject),
        Some((_, "social.grain.gallery", _)) => read(
            db,
            "SELECT p.did, p.photo FROM gallery_item i JOIN photo p ON p.uri = i.item
             WHERE i.gallery = ?1",
            subject,
        ),
        Some(_) => record_images(db, subject),
    }
}

impl Index {
    /// Has what the CDN's keeper is told ([`Change`]) sent to `to`, from
    /// then on; whether none was named before.
    pub fn edge_to(&self, to: Sender<Change>) -> bool {
        self.edge.set(to).is_ok()
    }

    /// Says what a live path's put of the record at `uri` did: one new to
    /// the index arrived ([`Index::arrived`]), one new or changed with an
    /// image has it warmed and scanned ([`Index::to_scan`]), a story new or
    /// changed has its clip given to Bunny Stream ([`crate::video`]), and a
    /// group's declaration new or changed wakes what reads new groups
    /// ([`Index::declared`]).
    pub fn kept(&self, uri: &str, applied: Applied) {
        if applied == Applied::Created {
            self.arrived(uri);
        }
        let changed = matches!(applied, Applied::Created | Applied::Updated);
        let collection = record_uri(uri).map(|(_, c, _)| c);
        if changed && collection.is_some_and(|c| image_column(c).is_some()) {
            self.to_edge(Change::Warm(uri.to_string()));
            self.to_scan(uri);
        }
        if changed && collection == Some(super::records::Story::NSID) {
            self.to_video(super::video::Change::Upload(uri.to_string()));
        }
        if changed && collection == Some(GroupDeclaration::NSID) {
            self.declared.notify_one();
        }
    }

    /// The image of the record at `uri` as the index holds it, to warm:
    /// none where it holds no such record, its collection has no image, or
    /// it is not shown: its account taken down or gone, or a label that
    /// hides standing on it, its account or a gallery it is in. What a
    /// takedown purged, a later write of it does not bring back. A story
    /// whose media is a video has none, as imgproxy draws no video.
    pub fn shown_images(&self, uri: &str) -> rusqlite::Result<Vec<Image>> {
        let imaged = record_uri(uri).and_then(|(_, collection, _)| image_column(collection));
        let Some((table, column)) = imaged else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "SELECT t.did, t.{column} FROM {table} t WHERE t.uri = ?1 AND {} AND {} AND {}
               AND coalesce(json_extract(t.{column}, '$.mimeType'), '') NOT LIKE 'video/%'
               AND NOT EXISTS (SELECT 1 FROM gallery_item i WHERE i.item = t.uri AND NOT ({}))",
            shown("t.did"),
            unhidden("t.uri"),
            unhidden("t.did"),
            unhidden("i.gallery"),
        );
        self.read(|db| read(db, &sql, uri))
    }

    /// Has the CDN forget the images of `subject`, an account's DID or a
    /// record's URI, which an admin, its host or a labeler grain honours
    /// took down: all of an account's, and a gallery's photos'; and Bunny
    /// Stream delete the clips of an account's stories, or of a story
    /// ([`crate::video`]).
    pub fn uncache(&self, subject: &str) -> rusqlite::Result<()> {
        let images = self.read(|db| subject_images(db, subject))?;
        self.to_purge(images);
        let videos = self.writing(|db| super::video::forget_subject(db, subject))?;
        self.to_delete(videos);
        Ok(())
    }

    /// Has the CDN forget `images`, if there are any.
    pub(super) fn to_purge(&self, images: Vec<Image>) {
        if !images.is_empty() {
            self.to_edge(Change::Purge(images));
        }
    }

    fn to_edge(&self, change: Change) {
        let Some(to) = self.edge.get() else {
            return;
        };
        match to.try_send(change) {
            Ok(()) => {}
            Err(TrySendError::Full(change)) => tracing::warn!(?change, "cdn: behind, dropped"),
            Err(TrySendError::Closed(change)) => tracing::warn!(?change, "cdn: stopped, dropped"),
        }
    }
}
