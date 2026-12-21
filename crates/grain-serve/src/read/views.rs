//! Records as their views: accounts (`profileView`), galleries with their
//! photos, EXIF and counts (`galleryView`), photos (`photoView`) and
//! stories (`storyView`), each hydrated for many at once.
//!
//! An account the index has no valid handle for, such as one it holds as
//! its DID, is `handle.invalid` in a view, as Bluesky's are, since a DID
//! is no handle. An account's labels are those on its bare DID and on its
//! profile record together. A view that sits in a union carries its
//! `$type`, as the lexicon asks of a union's members.

use super::moderation::{not_orphaned, not_taken_down, shown, unblocked, unmuted};
use super::{Reader, list, place};
use crate::cdn::{
    AVATAR, AVATAR_THUMBNAIL, Cdn, FULLSIZE, LARGE, PANORAMA, SMALL, STORY_OVERLAY, THUMBNAIL,
    is_panorama,
};
use crate::flags::{ZINES, gate};
use crate::index::Row;
use crate::index::records::{
    Comment, Gallery, GalleryItem, Json, Photo, PhotoExif, Profile, Story,
};
use crate::private::Kind;
use atproto::blob::BlobRef;
use atproto::label::Label;
use grain::lexicon;
use rusqlite::params;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// How many of the viewer's follows a gallery's facepile shows.
const FACEPILE: i64 = 3;

/// The most graphemes of a gallery's title a view shows, and of its
/// description: their lexicon's bounds. A gallery's record keeps the whole
/// of a longer one, which the index takes from the network.
pub const TITLE: usize = 100;
pub const DESCRIPTION: usize = 1000;

/// A gallery's title, as a view shows it.
pub fn gallery_title(gallery: &Gallery) -> String {
    lexicon::cut(&gallery.title, TITLE).to_string()
}

/// How long a story stands.
pub const STORY_MICROS: u64 = 24 * 60 * 60 * 1_000_000;

/// Where Grain's pages are: a story's link to a place opens its page there.
const SITE: &str = "https://grain.social";

/// The most links a story's view carries, and the most graphemes of a
/// link's label.
const LINKS: usize = 20;
const LABEL: usize = 100;

/// What a story whose media is a video, not a picture, shows as its
/// picture: Grain's icon, as imgproxy draws no video. Its lexicon has let
/// `media` be one from the start; Grain's own stories are never one, a
/// clip being `video`'s, beside its cover.
pub const VIDEO_STILL: &str = "https://grain.social/icon-512.png";

/// Whether a story's `media` is a video rather than a picture.
pub fn is_video(media: &Value) -> bool {
    media["mimeType"]
        .as_str()
        .is_some_and(|m| m.starts_with("video/"))
}

/// The clip, by its story, that Bunny Stream plays ([`crate::video`]):
/// the clip's CID, its video there, its MP4 and its length in
/// milliseconds.
type Playing = (String, String, Option<String>, Option<i64>);

/// The clips of `?1` that play: each story's URI, then its [`Playing`].
const PLAYING_SQL: &str = "SELECT uri, file, guid, mp4, length FROM story_video
  WHERE uri IN (SELECT value FROM json_each(?1)) AND playable = 1";
type PlayingRow = (String, String, String, Option<String>, Option<i64>);

/// Which clips of `?1` every check of `?2`, `?3` of them, passed
/// ([`crate::clip::CHECKS`]).
const CLEARED_SQL: &str = "SELECT cid FROM clip_check
  WHERE cid IN (SELECT value FROM json_each(?1)) AND passed_at IS NOT NULL
    AND name IN (SELECT value FROM json_each(?2))
  GROUP BY cid HAVING count(*) = ?3";

/// An account, as views name it.
#[derive(Debug, Clone)]
pub struct Actor {
    pub did: String,
    /// Its handle, or `handle.invalid` where the index has none that is one.
    pub handle: String,
    pub profile: Option<Row<Profile>>,
}

/// `value` under `key` in `view`, where there is one.
pub fn put(view: &mut Value, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        view[key] = value.into();
    }
}

/// An account's avatar, the blob `avatar` in `did`'s repo, under `avatar`
/// in `view` and, drawn small for faces in lines and lists, under
/// `avatarThumb`.
pub fn put_avatar(view: &mut Value, cdn: &Cdn, did: &str, avatar: Option<&Json>) {
    let Some(Json(blob)) = avatar else {
        return;
    };
    put(view, "avatar", cdn.url(did, blob, AVATAR));
    put(view, "avatarThumb", cdn.url(did, blob, AVATAR_THUMBNAIL));
}

/// The `$type` a view of `def` carries in a union.
fn typed(def: &str, mut view: Value) -> Value {
    view["$type"] = def.into();
    view
}

/// The time `micros` before now, as records write times.
pub fn ago(micros: u64) -> String {
    grain::keys::iso(grain::keys::now_micros().saturating_sub(micros))
}

/// The handle of each of `?1`.
const HANDLES_SQL: &str =
    "SELECT did, handle FROM repo WHERE did IN (SELECT value FROM json_each(?1))";

/// The profile record of each of `?1` that no report holds
/// ([`super::moderation::unheld`]): one held is drawn as none, its avatar
/// with it, until a person decides.
fn profiles_sql() -> String {
    format!(
        "SELECT * FROM profile p WHERE p.did IN (SELECT value FROM json_each(?1)) AND {}
         ORDER BY p.uri",
        super::moderation::unheld("p.uri")
    )
}

/// The labels standing on each of `?1` at `?2`.
const LABELS_SQL: &str = "SELECT l.src, l.uri, l.val, l.cts, l.exp FROM label l
             WHERE l.uri IN (SELECT value FROM json_each(?1)) AND l.neg = 0
               AND (l.exp IS NULL OR l.exp > ?2)
               AND NOT EXISTS (SELECT 1 FROM label n WHERE n.uri = l.uri AND n.val = l.val
                 AND (n.cts > l.cts OR (n.cts = l.cts AND n.id > l.id)))
             ORDER BY l.id";

/// The self-labels on each of `?1`.
const SELF_LABELS_SQL: &str = "SELECT uri, val FROM self_label WHERE uri IN (SELECT value FROM json_each(?1)) ORDER BY uri, val";

/// Grain's labels standing on each of `?1`, stories in private accounts'
/// spaces ([`crate::index::classify`]): each its story, value and when it
/// was given.
fn private_labels_sql() -> String {
    format!(
        "SELECT l.uri, l.val, l.cts FROM private_content_label l
         WHERE l.uri IN (SELECT value FROM json_each(?1)) AND {}
         ORDER BY l.id",
        crate::index::moderation::private_standing("l")
    )
}

/// The viewer `?1`'s favorite of each of `?2`.
const VIEWER_FAVORITES_SQL: &str = "SELECT subject, uri FROM favorite
                   WHERE did = ?1 AND subject IN (SELECT value FROM json_each(?2)) ORDER BY uri";

/// A post of `?1`'s that links to its record `?2`, among those of its posts
/// that link to a profile at all (`bsky_post_link`): a few of the many
/// Bluesky posts an account writes.
const CROSS_POST_SQL: &str = "SELECT p.uri FROM bsky_post p INDEXED BY bsky_post_link
                    WHERE p.did = ?1 AND p.text LIKE '%/profile/%'
                      AND p.text LIKE '%/profile/%' || ?2 || '%' LIMIT 1";

/// How many favorited each of `?1`.
const FAV_COUNTS_SQL: &str = "SELECT subject, count(DISTINCT did) FROM favorite
                 WHERE subject IN (SELECT value FROM json_each(?1)) GROUP BY subject";

/// The items of each gallery of `?1`, in order.
const ITEMS_SQL: &str =
    "SELECT * FROM gallery_item i WHERE i.gallery IN (SELECT value FROM json_each(?1))
             ORDER BY i.position, i.uri";

/// The EXIF of each photo of `?1`.
const EXIFS_SQL: &str =
    "SELECT * FROM photo_exif e WHERE e.photo IN (SELECT value FROM json_each(?1)) ORDER BY e.uri";

/// Which of `?2` the viewer `?1` watched.
const VIEWED_SQL: &str = "SELECT subject FROM story_view WHERE did = ?1 AND subject IN (SELECT value FROM json_each(?2))";

/// A story's `videoView`: its record's clip `video`, as Bunny Stream plays
/// it (`playing`, none until it does), its overlay drawn at `overlay`.
/// Until Bunny plays it, where this server plays no clips from Bunny, or
/// where the record's clip is no longer the one Bunny plays: the clip
/// alone as `file`, at `own`, the URL grain-serve streams it at
/// ([`crate::clip`]), where grain-serve takes it ([`crate::video::takes`])
/// and its record says how long it is. None otherwise, where neither the
/// record nor Bunny says how long it is, or where the clip is not among
/// `cleared`, those every check passed ([`crate::clip::CHECKS`]); but a
/// clip still being checked, to its author (`processing`), is
/// `processing`, with neither `file` nor `playlist`.
fn video_view(
    cdn: &Cdn,
    video: Option<&Json>,
    playing: Option<&Playing>,
    cleared: &HashSet<String>,
    processing: bool,
    overlay: impl FnOnce(&Value) -> Option<String>,
    own: impl FnOnce(&BlobRef) -> Option<String>,
) -> Option<Value> {
    let Json(video) = video?;
    let clip = BlobRef::from_json(&video["file"])?;
    if !cleared.contains(&clip.cid.to_string()) {
        if !processing {
            return None;
        }
        crate::video::takes(video)?;
        let mut view = json!({"duration": video["duration"].as_i64()?, "processing": true});
        put(&mut view, "overlay", overlay(&video["overlay"]));
        put(&mut view, "muted", video["muted"].as_bool());
        return Some(view);
    }
    let bunny = playing
        .filter(|(file, ..)| clip.cid.to_string() == *file)
        .and_then(|(_, guid, mp4, length)| {
            let (playlist, mp4) = cdn.video_urls(guid, mp4.as_deref())?;
            let duration = video["duration"].as_i64().or(*length)?;
            Some((Some(playlist), mp4, duration))
        });
    let (playlist, file, duration) = match bunny {
        Some(bunny) => bunny,
        None => {
            let taken = crate::video::takes(video)?;
            (None, Some(own(&taken)?), video["duration"].as_i64()?)
        }
    };
    let mut view = json!({"duration": duration});
    put(&mut view, "playlist", playlist);
    put(&mut view, "file", file);
    put(&mut view, "overlay", overlay(&video["overlay"]));
    put(&mut view, "muted", video["muted"].as_bool());
    Some(view)
}

/// The record key of the record at `uri`: its last segment.
fn rkey(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap_or_default()
}

impl Reader<'_> {
    /// The accounts `dids` name, each one, known or not.
    pub fn actors(&self, wanted: &[&str]) -> rusqlite::Result<HashMap<String, Actor>> {
        let dids = list(wanted);
        let handles: Vec<(String, Option<String>)> = self.all(HANDLES_SQL, [&dids])?;
        let handles: HashMap<String, Option<String>> = handles.into_iter().collect();
        let profiles = self.rows::<Profile>(&profiles_sql(), [&dids])?;
        let mut profiles: HashMap<String, Row<Profile>> =
            profiles.into_iter().map(|p| (p.did.clone(), p)).collect();
        Ok(wanted
            .iter()
            .map(|did| {
                let did = did.to_string();
                let handle = handles.get(&did).cloned().flatten();
                let handle = handle.filter(|h| lexicon::valid_handle(h));
                let actor = Actor {
                    handle: handle.unwrap_or_else(|| "handle.invalid".into()),
                    profile: profiles.remove(&did),
                    did: did.clone(),
                };
                (did, actor)
            })
            .collect())
    }

    /// The labels standing on each of `uris`: grain's own, latest first
    /// where one was given again, less those negated since or expired.
    pub fn labels(&self, uris: &[&str]) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
        let rows: Vec<(String, String, String, String, Option<String>)> =
            self.all(LABELS_SQL, params![list(uris), grain::keys::now_iso()])?;
        let mut labels: HashMap<String, Vec<Value>> = HashMap::new();
        for (src, uri, val, cts, exp) in rows {
            let label = Label {
                neg: Some(false),
                exp,
                ..Label::new(&src, &uri, &val, &cts)
            };
            labels
                .entry(uri)
                .or_default()
                .push(label.to_value().to_json());
        }
        Ok(labels)
    }

    /// [`Reader::labels`] on records, with the self-labels their authors
    /// gave them after: of `(uri, did, indexed_at)`, each one's author
    /// its `src`, and when the index first held it its `cts`.
    pub(super) fn record_labels(
        &self,
        records: &[(&str, &str, &str)],
    ) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
        let uris: Vec<&str> = records.iter().map(|r| r.0).collect();
        let mut labels = self.labels(&uris)?;
        let own: Vec<(String, String)> = self.all(SELF_LABELS_SQL, [list(&uris)])?;
        for (uri, val) in own {
            let (_, did, at) = records
                .iter()
                .find(|r| r.0 == uri)
                .copied()
                .unwrap_or_default();
            let label = Label::new(did, &uri, &val, at).to_value().to_json();
            labels.entry(uri).or_default().push(label);
        }
        Ok(labels)
    }

    /// Each of `dids` as a `profileView`: a group's with its face
    /// ([`Reader::put_group_face`]), and one with stories up now with
    /// their `stories` ([`Reader::live_stories`]).
    pub fn profiles(&self, dids: &[&str]) -> rusqlite::Result<HashMap<String, Value>> {
        let actors = self.actors(dids)?;
        let profile_uris: Vec<&str> = actors
            .values()
            .filter_map(|a| a.profile.as_ref())
            .map(|p| p.uri.as_str())
            .collect();
        let mut subjects = dids.to_vec();
        subjects.extend(profile_uris);
        let labels = self.labels(&subjects)?;
        let groups = self.groups_kept(dids)?;
        let mut stories = self.live_stories(dids)?;
        let mut views = HashMap::with_capacity(actors.len());
        for (did, actor) in actors {
            let mut view = self.profile_view(&actor, &labels);
            put(&mut view, "stories", stories.remove(&did));
            if let Some(g) = groups.get(&did) {
                self.put_group_face(g, &mut view)?;
            }
            views.insert(did, view);
        }
        Ok(views)
    }

    /// `actor` as a `profileView`, with what of `labels` stands on it.
    pub fn profile_view(&self, actor: &Actor, labels: &HashMap<String, Vec<Value>>) -> Value {
        let mut view = json!({"did": actor.did, "handle": actor.handle});
        let mut on: Vec<Value> = labels.get(&actor.did).cloned().unwrap_or_default();
        if let Some(p) = &actor.profile {
            view["cid"] = p.cid.as_str().into();
            put(&mut view, "displayName", p.record.display_name.clone());
            put_avatar(&mut view, self.cdn, &p.did, p.record.avatar.as_ref());
            on.extend(labels.get(&p.uri).cloned().unwrap_or_default());
        }
        put(&mut view, "labels", (!on.is_empty()).then_some(on));
        view
    }

    /// `photo` as a `photoView`, in the union a gallery's items and a
    /// comment's focus are.
    pub fn photo_view(&self, photo: &Row<Photo>) -> Value {
        let blob = &photo.record.photo.0;
        let mut view = json!({
            "uri": photo.uri,
            "cid": photo.cid,
            "thumb": self.cdn.url(&photo.did, blob, THUMBNAIL),
            "fullsize": self.cdn.url(&photo.did, blob, FULLSIZE),
            "aspectRatio": photo.record.aspect_ratio.0,
        });
        put(&mut view, "small", self.cdn.url(&photo.did, blob, SMALL));
        put(&mut view, "large", self.cdn.url(&photo.did, blob, LARGE));
        let wide = is_panorama(&photo.record.aspect_ratio.0);
        let panorama = wide.then(|| self.cdn.url(&photo.did, blob, PANORAMA));
        put(&mut view, "panorama", panorama.flatten());
        put(&mut view, "alt", photo.record.alt.clone());
        typed("social.grain.photo.defs#photoView", view)
    }

    /// The photos `uris` name, of accounts shown, by URI.
    pub fn photos(&self, uris: &[&str]) -> rusqlite::Result<HashMap<String, Row<Photo>>> {
        let sql = photos_sql();
        let photos = self.rows::<Photo>(&sql, [list(uris)])?;
        Ok(photos.into_iter().map(|p| (p.uri.clone(), p)).collect())
    }

    /// How many comments each of `subjects` has: of accounts shown, and
    /// not answering one since deleted.
    pub fn comment_counts(&self, subjects: &[&str]) -> rusqlite::Result<HashMap<String, i64>> {
        let sql = comment_counts_sql();
        Ok(self
            .all::<(String, i64)>(&sql, [list(subjects)])?
            .into_iter()
            .collect())
    }

    /// The viewer's favorite of each of `subjects` they favorited.
    pub fn viewer_favorites(&self, subjects: &[&str]) -> rusqlite::Result<HashMap<String, String>> {
        let sql = VIEWER_FAVORITES_SQL;
        Ok(self
            .all::<(String, String)>(sql, params![self.viewer, list(subjects)])?
            .into_iter()
            .collect())
    }

    /// The Bluesky post each record of `records`, `(uri, did)`, was
    /// cross-posted in, as its URL: one of its author's posts that links
    /// to it, by its `/<kind>/<rkey>`, under the author's handle or DID.
    fn cross_posts(
        &self,
        records: &[(&str, &str)],
        kind: &str,
    ) -> rusqlite::Result<HashMap<String, String>> {
        let mut posts = HashMap::new();
        for &(uri, did) in records {
            let tail = format!("/{kind}/{}", uri.rsplit('/').next().unwrap_or_default());
            let found: Vec<(String,)> = self.all(CROSS_POST_SQL, [did, tail.as_str()])?;
            for (post,) in found {
                let rkey = post.rsplit('/').next().unwrap_or_default();
                posts.insert(
                    uri.to_string(),
                    format!("https://bsky.app/profile/{did}/post/{rkey}"),
                );
            }
        }
        Ok(posts)
    }

    /// The galleries `uris` name, of accounts shown, in that order.
    pub fn galleries_at(&self, uris: &[&str]) -> rusqlite::Result<Vec<Value>> {
        let sql = galleries_at_sql();
        let mut rows: HashMap<String, Row<Gallery>> = self
            .rows::<Gallery>(&sql, [list(uris)])?
            .into_iter()
            .map(|g| (g.uri.clone(), g))
            .collect();
        let ordered = uris.iter().filter_map(|u| rows.remove(*u)).collect();
        self.galleries(ordered)
    }

    /// Each of `rows` as a `galleryView`.
    pub fn galleries(&self, rows: Vec<Row<Gallery>>) -> rusqlite::Result<Vec<Value>> {
        let uris: Vec<&str> = rows.iter().map(|g| g.uri.as_str()).collect();
        let uri_list = list(&uris);
        let favorites = self.viewer_favorites(&uris)?;
        // The viewer's follows who favorited each, most recent first: one
        // row an account, however many favorites or follows it holds.
        let pile_sql = facepile_sql();
        let facepiles: Vec<(String, String)> =
            self.all(&pile_sql, params![self.viewer, uri_list, FACEPILE])?;
        // The group each is in: the first, where it is in more than one.
        let groups = self.gallery_groups(&uris, &HashMap::new())?;
        let mut dids: Vec<&str> = rows.iter().map(|g| g.did.as_str()).collect();
        dids.extend(facepiles.iter().map(|(_, did)| did.as_str()));
        dids.sort_unstable();
        dids.dedup();
        let creators = self.profiles(&dids)?;
        let fav_counts: HashMap<String, i64> = self
            .all::<(String, i64)>(FAV_COUNTS_SQL, [&uri_list])?
            .into_iter()
            .collect();
        let comment_counts = self.comment_counts(&uris)?;
        let records: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|g| (g.uri.as_str(), g.did.as_str(), g.indexed_at.as_str()))
            .collect();
        let labels = self.record_labels(&records)?;
        let items = self.rows::<GalleryItem>(ITEMS_SQL, [&uri_list])?;
        let photo_uris: Vec<&str> = items.iter().map(|i| i.record.item.as_str()).collect();
        let photos = self.photos(&photo_uris)?;
        let exifs = self.rows::<PhotoExif>(EXIFS_SQL, [list(&photo_uris)])?;
        let exifs: HashMap<&str, &Row<PhotoExif>> =
            exifs.iter().map(|e| (e.record.photo.as_str(), e)).collect();
        let authored: Vec<(&str, &str)> = rows
            .iter()
            .map(|g| (g.uri.as_str(), g.did.as_str()))
            .collect();
        let cross_posts = self.cross_posts(&authored, "gallery")?;

        Ok(rows
            .iter()
            .map(|g| {
                let r = &g.record;
                let photos: Vec<Value> = items
                    .iter()
                    .filter(|i| i.record.gallery == g.uri)
                    .filter_map(|i| {
                        let photo = photos.get(&i.record.item)?;
                        let mut view = self.photo_view(photo);
                        put(&mut view, "exif", exifs.get(photo.uri.as_str()).copied().map(exif_view));
                        view["gallery"] = json!({
                            "item": i.uri, "itemCreatedAt": i.record.created_at, "itemPosition": i.record.position,
                        });
                        Some(view)
                    })
                    .collect();
                let mut view = json!({
                    "uri": g.uri,
                    "cid": g.cid,
                    "record": gallery_record(r),
                    "indexedAt": g.indexed_at,
                    "title": gallery_title(r),
                    "createdAt": r.created_at,
                    "favCount": fav_counts.get(&g.uri).copied().unwrap_or(0),
                    "commentCount": comment_counts.get(&g.uri).copied().unwrap_or(0),
                    "creator": creators[&g.did],
                    "items": photos,
                });
                let description = r.description.as_deref();
                put(&mut view, "description", description.map(|d| lexicon::cut(d, DESCRIPTION)));
                locate(&mut view, r.location.as_ref(), r.address.as_ref());
                put(&mut view, "labels", labels.get(&g.uri).cloned());
                let pile: Vec<Value> = facepiles
                    .iter()
                    .filter(|(s, _)| *s == g.uri)
                    .map(|(_, did)| creators[did].clone())
                    .collect();
                put(&mut view, "favedByFollowing", (!pile.is_empty()).then_some(pile));
                put(&mut view, "viewer", favorites.get(&g.uri).map(|fav| json!({"fav": fav})));
                put(&mut view, "crossPost", cross_posts.get(&g.uri).map(|url| json!({"url": url})));
                put(&mut view, "inGroup", groups.get(&g.uri).cloned());
                view
            })
            .collect())
    }

    /// The links of each of `rows` the viewer may follow, as `linkView`s,
    /// by the story's URI ([`story_links`]): an account's by its DID and
    /// `@handle`, a gallery's or a zine's by its URI and title, a place's
    /// by its page on [`SITE`] and its name, a hashtag's by its page there
    /// and `#tag`. One the viewer may not follow is left out: to a gallery
    /// or a zine deleted or taken down, an account taken down, blocking or
    /// blocked by the viewer or muted by them, or one with no handle here.
    fn link_views(&self, rows: &[Row<Story>]) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
        let parsed: Vec<(&str, Vec<(Value, Linked)>)> = rows
            .iter()
            .map(|s| (s.uri.as_str(), story_links(s.record.links.as_ref())))
            .filter(|(_, links)| !links.is_empty())
            .collect();
        if parsed.is_empty() {
            return Ok(HashMap::new());
        }
        let (mut dids, mut uris) = (Vec::new(), Vec::new());
        for (_, link) in parsed.iter().flat_map(|(_, links)| links) {
            match link {
                Linked::Account(did) => dids.push(*did),
                Linked::Record(uri) => uris.push(*uri),
                Linked::Place(..) | Linked::Tag(_) => {}
            }
        }
        let accounts: HashMap<String, Option<String>> = self
            .all(&linked_accounts_sql(), params![list(&dids), self.viewer])?
            .into_iter()
            .collect();
        let mut titles: HashMap<String, String> = HashMap::new();
        for sql in [linked_galleries_sql(), linked_zines_sql()] {
            titles.extend(self.all::<(String, String)>(&sql, params![list(&uris), self.viewer])?);
        }
        Ok(parsed
            .into_iter()
            .map(|(uri, links)| {
                let views: Vec<Value> = links
                    .into_iter()
                    .filter_map(|(at, linked)| {
                        let (href, label, key, value) = match linked {
                            Linked::Account(did) => {
                                let handle = accounts.get(did)?.as_deref();
                                let handle = handle.filter(|h| lexicon::valid_handle(h))?;
                                (did.to_string(), format!("@{handle}"), "did", did.into())
                            }
                            Linked::Record(record) => {
                                let title = titles.get(record)?.clone();
                                (record.to_string(), title, "uri", record.into())
                            }
                            Linked::Place(cell, name) => {
                                let name = name.map(str::trim).filter(|n| !n.is_empty())?;
                                if cell.is_empty() || !cell.chars().all(|c| c.is_ascii_hexdigit()) {
                                    return None;
                                }
                                let query = form_urlencoded::Serializer::new(String::new())
                                    .append_pair("name", name)
                                    .finish();
                                let href = format!("{SITE}/location/{cell}?{query}");
                                let place = json!({"value": cell, "name": name});
                                (href, name.to_string(), "place", place)
                            }
                            Linked::Tag(tag) => {
                                let href = format!("{SITE}/hashtags/{}", segment(tag));
                                (href, format!("#{tag}"), "tag", tag.into())
                            }
                        };
                        let label = lexicon::cut(&label, LABEL);
                        let mut view = json!({"box": at, "href": href, "label": label});
                        view[key] = value;
                        Some(view)
                    })
                    .take(LINKS)
                    .collect();
                (uri.to_string(), views)
            })
            .filter(|(_, views)| !views.is_empty())
            .collect())
    }

    /// The clips of `uris`, stories, that Bunny Stream plays, by story.
    fn playing(&self, uris: &[&str]) -> rusqlite::Result<HashMap<String, Playing>> {
        let rows: Vec<PlayingRow> = self.all(PLAYING_SQL, [list(uris)])?;
        let rows = rows.into_iter();
        Ok(rows
            .map(|(uri, file, guid, mp4, length)| (uri, (file, guid, mp4, length)))
            .collect())
    }

    /// The clips of `rows`, stories, that every check passed, by CID; each
    /// of the rest asked to be checked at once, where the reader asks
    /// ([`Reader::asks`]), for a read after to name it. And the viewer's
    /// own stories among `rows` whose clips are still to be checked, by
    /// URI: none that a check refused or held, which never plays
    /// ([`crate::index::csam::settled_clips`]).
    fn clips(&self, rows: &[Row<Story>]) -> rusqlite::Result<(HashSet<String>, HashSet<String>)> {
        let clips = rows.iter().filter_map(|s| {
            let Json(video) = s.record.video.as_ref()?;
            let cid = BlobRef::from_json(&video["file"])?.cid.to_string();
            Some((cid, s))
        });
        let clips: Vec<(String, &Row<Story>)> = clips.collect();
        if clips.is_empty() {
            return Ok(Default::default());
        }
        let cids: Vec<&str> = clips.iter().map(|(cid, _)| cid.as_str()).collect();
        let checks = crate::clip::CHECKS;
        let at = params![list(&cids), list(checks), checks.len() as i64];
        let found: Vec<(String,)> = self.all(CLEARED_SQL, at)?;
        let cleared: HashSet<String> = found.into_iter().map(|(cid,)| cid).collect();
        let unchecked: Vec<&(String, &Row<Story>)> = clips
            .iter()
            .filter(|(cid, _)| !cleared.contains(cid))
            .collect();
        let ask = |asks: &&crate::index::csam::Asks| {
            unchecked.iter().for_each(|(cid, s)| asks.ask(cid, &s.uri));
        };
        // Processing only where clips are checked, to clear.
        let checking = self.asks.inspect(ask).is_some_and(|asks| asks.checking());
        let own: Vec<_> = unchecked
            .into_iter()
            .filter(|(_, s)| checking && self.viewer == Some(s.did.as_str()))
            .collect();
        let own_cids: Vec<&str> = own.iter().map(|(cid, _)| cid.as_str()).collect();
        let settled = crate::index::csam::settled_clips(self.db, &own_cids)?;
        let processing = own
            .into_iter()
            .filter(|(cid, _)| !settled.contains(cid))
            .map(|(_, s)| s.uri.clone())
            .collect();
        Ok((cleared, processing))
    }

    /// Each of `rows` as a `storyView`: its clip with it, from Bunny Stream
    /// once it plays it, else as grain-serve streams it ([`video_view`]),
    /// its overlay drawn by grain's CDN.
    pub fn stories(&self, rows: Vec<Row<Story>>) -> rusqlite::Result<Vec<Value>> {
        let uris: Vec<&str> = rows.iter().map(|s| s.uri.as_str()).collect();
        let favorites = self.viewer_favorites(&uris)?;
        let viewed: Vec<(String,)> = self.all(VIEWED_SQL, params![self.viewer, list(&uris)])?;
        let latest =
            self.rows::<Comment>(&latest_comments_sql(), params![list(&uris), self.viewer])?;
        let mut dids: Vec<&str> = rows
            .iter()
            .map(|s| s.did.as_str())
            .chain(latest.iter().map(|c| c.did.as_str()))
            .collect();
        dids.sort_unstable();
        dids.dedup();
        let creators = self.profiles(&dids)?;
        let records: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|s| (s.uri.as_str(), s.did.as_str(), s.indexed_at.as_str()))
            .collect();
        let labels = self.record_labels(&records)?;
        let comment_counts = self.comment_counts(&uris)?;
        let authored: Vec<(&str, &str)> = rows
            .iter()
            .map(|s| (s.uri.as_str(), s.did.as_str()))
            .collect();
        let cross_posts = self.cross_posts(&authored, "story")?;
        let expired_before = ago(STORY_MICROS);
        let links = self.link_views(&rows)?;
        let playing = self.playing(&uris)?;
        let (cleared, processing) = self.clips(&rows)?;
        Ok(rows
            .iter()
            .map(|s| {
                let r = &s.record;
                let picture = |preset| match is_video(&r.media.0) {
                    true => Some(VIDEO_STILL.to_string()),
                    false => self.cdn.url(&s.did, &r.media.0, preset),
                };
                let mut view = json!({
                    "uri": s.uri,
                    "cid": s.cid,
                    "creator": creators[&s.did],
                    "thumb": picture(THUMBNAIL),
                    "fullsize": picture(LARGE),
                    "aspectRatio": r.aspect_ratio.0,
                    "createdAt": r.created_at,
                    "expired": r.created_at < expired_before,
                    "commentCount": comment_counts.get(&s.uri).copied().unwrap_or(0),
                });
                locate(&mut view, r.location.as_ref(), r.address.as_ref());
                put(&mut view, "alt", alt(&r.alt));
                let overlay = |blob: &Value| self.cdn.url(&s.did, blob, STORY_OVERLAY);
                let own = |clip: &BlobRef| {
                    let cid = clip.cid.to_string();
                    self.cdn.clip_url("public", &s.did, rkey(&s.uri), &cid)
                };
                let playing = playing.get(&s.uri);
                let processed = processing.contains(&s.uri);
                let video = r.video.as_ref();
                let clip = video_view(self.cdn, video, playing, &cleared, processed, overlay, own);
                put(&mut view, "video", clip);
                put(&mut view, "links", links.get(&s.uri).cloned());
                put(&mut view, "labels", labels.get(&s.uri).cloned());
                put(
                    &mut view,
                    "crossPost",
                    cross_posts.get(&s.uri).map(|url| json!({"url": url})),
                );
                let comment = latest.iter().find(|c| c.record.subject == s.uri);
                put(
                    &mut view,
                    "latestComment",
                    comment.map(|c| comment_view(c, &creators[&c.did])),
                );
                let mut viewer = Map::new();
                if let Some(fav) = favorites.get(&s.uri) {
                    viewer.insert("fav".into(), fav.as_str().into());
                }
                if viewed.iter().any(|(v,)| *v == s.uri) {
                    viewer.insert("viewed".into(), true.into());
                }
                put(&mut view, "viewer", (!viewer.is_empty()).then_some(viewer));
                view
            })
            .collect())
    }

    /// Each of `rows`, stories in spaces of `kind`, private accounts' or
    /// close friends' (their URIs `at:space/`, their `did` the account),
    /// as a `storyView`: its picture at a URL signed for a while, its
    /// favorites and comments those written in the same space, and its
    /// space named as its kind's is ([`Kind::field`]).
    pub fn private_stories(
        &self,
        kind: Kind,
        rows: Vec<Row<Story>>,
    ) -> rusqlite::Result<Vec<Value>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let uris: Vec<&str> = rows.iter().map(|s| s.uri.as_str()).collect();
        let viewed: Vec<(String,)> = self.all(VIEWED_SQL, params![self.viewer, list(&uris)])?;
        let mut accounts: Vec<&str> = rows.iter().map(|s| s.did.as_str()).collect();
        accounts.sort_unstable();
        accounts.dedup();
        let mut favorites: HashMap<String, String> = HashMap::new();
        let mut comment_counts: HashMap<String, i64> = HashMap::new();
        let mut latest: HashMap<String, Row<Comment>> = HashMap::new();
        for account in accounts {
            let theirs: Vec<&str> = rows
                .iter()
                .filter(|s| s.did == account)
                .map(|s| s.uri.as_str())
                .collect();
            let of = list(&theirs);
            let faved = params![account, of, self.viewer];
            let sql = private_favorites_sql(kind);
            favorites.extend(self.all::<(String, String)>(&sql, faved)?);
            let sql = private_comment_counts_sql(kind);
            let counted = self.all::<(String, i64)>(&sql, params![account, of])?;
            comment_counts.extend(counted);
            let sql = private_latest_comments_sql(kind);
            let said: Vec<Said> = self.all(&sql, params![account, of, self.viewer])?;
            for (subject, at, uri, cid, did, value) in said {
                if let Ok(record) = serde_json::from_str(&value) {
                    let comment = Row {
                        uri,
                        cid,
                        did,
                        indexed_at: at,
                        record,
                    };
                    latest.insert(subject, comment);
                }
            }
        }
        let mut dids: Vec<&str> = rows
            .iter()
            .map(|s| s.did.as_str())
            .chain(latest.values().map(|c| c.did.as_str()))
            .collect();
        dids.sort_unstable();
        dids.dedup();
        let creators = self.profiles(&dids)?;
        let expired_before = ago(STORY_MICROS);
        let links = self.link_views(&rows)?;
        let playing = self.playing(&uris)?;
        let (cleared, processing) = self.clips(&rows)?;
        let labels = self.private_story_labels(&rows)?;
        Ok(rows
            .iter()
            .map(|s| {
                let r = &s.record;
                // A picture in the space, drawn at a URL signed for a while.
                let drawn = |blob: &Value| {
                    let cid = BlobRef::from_json(blob)?.cid.to_string();
                    self.cdn.space_url(&s.did, kind.name(), &s.did, &cid)
                };
                let url = match is_video(&r.media.0) {
                    true => Some(VIDEO_STILL.to_string()),
                    false => drawn(&r.media.0),
                };
                let space = kind.space(&s.did).to_string();
                let mut view = json!({
                    "uri": s.uri,
                    "cid": s.cid,
                    "creator": creators[&s.did],
                    "thumb": url,
                    "fullsize": url,
                    "aspectRatio": r.aspect_ratio.0,
                    "createdAt": r.created_at,
                    "expired": r.created_at < expired_before,
                    "commentCount": comment_counts.get(&s.uri).copied().unwrap_or(0),
                });
                view[kind.field()] = space.as_str().into();
                locate(&mut view, r.location.as_ref(), r.address.as_ref());
                put(&mut view, "alt", alt(&r.alt));
                let own = |clip: &BlobRef| {
                    let cid = clip.cid.to_string();
                    self.cdn.clip_url(kind.name(), &s.did, rkey(&s.uri), &cid)
                };
                let playing = playing.get(&s.uri);
                let processed = processing.contains(&s.uri);
                let video = r.video.as_ref();
                let clip = video_view(self.cdn, video, playing, &cleared, processed, drawn, own);
                put(&mut view, "video", clip);
                put(&mut view, "links", links.get(&s.uri).cloned());
                put(&mut view, "labels", labels.get(&s.uri).cloned());
                let comment = latest.get(&s.uri).map(|c| {
                    let mut said = comment_view(c, &creators[&c.did]);
                    said[kind.field()] = space.as_str().into();
                    said
                });
                put(&mut view, "latestComment", comment);
                let mut viewer = Map::new();
                if let Some(fav) = favorites.get(&s.uri) {
                    viewer.insert("fav".into(), fav.as_str().into());
                }
                if viewed.iter().any(|(v,)| *v == s.uri) {
                    viewer.insert("viewed".into(), true.into());
                }
                put(&mut view, "viewer", (!viewer.is_empty()).then_some(viewer));
                view
            })
            .collect())
    }

    /// The labels standing on each of `rows`, stories in private accounts'
    /// spaces: Grain's own (`private_content_label`), under the server's
    /// DID, then the self-labels their authors gave them, as
    /// [`Reader::record_labels`] has a public story's.
    fn private_story_labels(
        &self,
        rows: &[Row<Story>],
    ) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
        let uris: Vec<&str> = rows.iter().map(|s| s.uri.as_str()).collect();
        let mut labels: HashMap<String, Vec<Value>> = HashMap::new();
        if let Some(src) = self.service {
            let found: Vec<(String, String, String)> =
                self.all(&private_labels_sql(), [list(&uris)])?;
            for (uri, val, cts) in found {
                let label = Label {
                    neg: Some(false),
                    ..Label::new(src, &uri, &val, &cts)
                };
                labels
                    .entry(uri)
                    .or_default()
                    .push(label.to_value().to_json());
            }
        }
        for s in rows {
            let own = s.record.labels.as_ref().map(|l| &l.0["values"]);
            let own = own.and_then(Value::as_array).into_iter().flatten();
            for val in own.filter_map(|v| v["val"].as_str()) {
                let label = Label::new(&s.did, &s.uri, val, &s.indexed_at);
                labels
                    .entry(s.uri.clone())
                    .or_default()
                    .push(label.to_value().to_json());
            }
        }
        Ok(labels)
    }
}

/// A story's alt text, where it has any.
fn alt(alt: &Option<String>) -> Option<String> {
    alt.clone().filter(|a| !a.trim().is_empty())
}

/// A comment as the `commentView` a story's line draws: its author,
/// words, facets and time.
fn comment_view(c: &Row<Comment>, author: &Value) -> Value {
    let mut view = json!({
        "uri": c.uri,
        "cid": c.cid,
        "author": author,
        "text": c.record.text,
        "createdAt": c.record.created_at,
    });
    put(
        &mut view,
        "facets",
        c.record.facets.as_ref().map(|f| f.0.clone()),
    );
    view
}

/// Where a gallery or story was, on its view: the place, its address,
/// and the label shown for them.
pub(crate) fn locate(view: &mut Value, location: Option<&Json>, address: Option<&Json>) {
    let Some(Json(location)) = location else {
        return;
    };
    let mut at = json!({"value": location["value"]});
    put(&mut at, "name", location["name"].as_str());
    view["location"] = at;
    let address = address.map(|a| a.0.clone());
    view["locationDisplay"] =
        place::display(location, address.as_ref().unwrap_or(&Value::Null)).into();
    put(view, "address", address);
}

/// A gallery's record, as its author wrote it, from the row the index
/// keeps of it.
fn gallery_record(g: &Gallery) -> Value {
    let mut record =
        json!({"$type": "social.grain.gallery", "title": g.title, "createdAt": g.created_at});
    put(&mut record, "description", g.description.clone());
    for (key, value) in [
        ("facets", &g.facets),
        ("labels", &g.labels),
        ("location", &g.location),
        ("address", &g.address),
        ("langs", &g.langs),
    ] {
        put(&mut record, key, value.as_ref().map(|v| v.0.clone()));
    }
    put(&mut record, "updatedAt", g.updated_at.clone());
    record
}

/// The EXIF a photo carries, as an `exifView`: its decimals, scaled by a
/// million in the record, read as a photographer writes them, and what is
/// zero, negative or empty left out.
pub fn exif_view(e: &Row<PhotoExif>) -> Value {
    const SCALE: f64 = 1_000_000.0;
    let r = &e.record;
    let mut view = json!({"uri": e.uri, "cid": e.cid, "photo": r.photo, "createdAt": r.created_at});
    let given = |v: Option<i64>| v.filter(|v| *v > 0).map(|v| v as f64 / SCALE);
    // An ISO or a 35mm focal length is never under 1, so one stored under
    // a million was written unscaled, as HUD's composer wrote them until
    // December 2026 and another client did in April 2026: it is read as
    // it is.
    let whole = |v: Option<i64>| {
        v.filter(|v| *v > 0).map(|v| {
            if v < 1_000_000 {
                v
            } else {
                (v as f64 / SCALE).round() as i64
            }
        })
    };
    let text = |v: &Option<String>| v.clone().filter(|v| !v.is_empty());
    put(&mut view, "dateTimeOriginal", text(&r.date_time_original));
    let exposure = given(r.exposure_time).map(|s| match s >= 1.0 {
        true => format!("{s}s"),
        false => format!("1/{}s", (1.0 / s).round()),
    });
    put(&mut view, "exposureTime", exposure);
    put(
        &mut view,
        "fNumber",
        given(r.f_number).map(|f| format!("f/{f:.1}")),
    );
    put(&mut view, "flash", text(&r.flash));
    put(
        &mut view,
        "focalLengthIn35mmFormat",
        whole(r.focal_length_in35mm_format).map(|f| format!("{f}mm")),
    );
    put(&mut view, "iSO", whole(r.iso));
    put(&mut view, "lensMake", text(&r.lens_make));
    put(&mut view, "lensModel", text(&r.lens_model));
    put(&mut view, "make", text(&r.make));
    put(&mut view, "model", text(&r.model));
    view
}

/// The photos `?1` names, of accounts shown, that no admin took down.
pub fn photos_sql() -> String {
    format!(
        "SELECT * FROM photo p WHERE p.uri IN (SELECT value FROM json_each(?1)) AND {} AND {}",
        shown("p.did"),
        not_taken_down("p.uri")
    )
}

/// How many comments each of `?1` has that a thread shows.
pub fn comment_counts_sql() -> String {
    format!(
            "SELECT c.subject, count(*) FROM comment c WHERE c.subject IN (SELECT value FROM json_each(?1))
               AND {} AND {} AND {} GROUP BY c.subject",
            shown("c.did"),
            not_orphaned("c"),
            not_taken_down("c.uri")
        )
}

/// The newest comment on each of `?1` the viewer `?2` sees: of an account
/// shown, neither blocking nor blocked by the viewer nor muted by them, and
/// not answering a comment since deleted.
pub fn latest_comments_sql() -> String {
    format!(
        "SELECT c.* FROM json_each(?1) s JOIN comment c ON c.uri = (
           SELECT l.uri FROM comment l WHERE l.subject = s.value AND {} AND {} AND {} AND {}
           ORDER BY l.created_at DESC LIMIT 1)",
        shown("l.did"),
        not_orphaned("l"),
        unblocked("l.did", "?2"),
        unmuted("l.did", "?2")
    )
}

/// The galleries `?1` names, of accounts shown.
pub fn galleries_at_sql() -> String {
    format!(
        "SELECT * FROM gallery g WHERE g.uri IN (SELECT value FROM json_each(?1)) AND {}",
        shown("g.did")
    )
}

/// The accounts of `?1` a story's links may open for the viewer `?2`,
/// with their handles: shown, neither blocking nor blocked by the viewer
/// nor muted by them.
fn linked_accounts_sql() -> String {
    format!(
        "SELECT r.did, r.handle FROM repo r WHERE r.did IN (SELECT value FROM json_each(?1))
           AND {} AND {} AND {}",
        shown("r.did"),
        unblocked("r.did", "?2"),
        unmuted("r.did", "?2")
    )
}

/// The galleries of `?1` a story's links may open for the viewer `?2`,
/// with their titles: not taken down, of accounts shown, neither blocking
/// nor blocked by the viewer nor muted by them.
fn linked_galleries_sql() -> String {
    format!(
        "SELECT g.uri, g.title FROM gallery g WHERE g.uri IN (SELECT value FROM json_each(?1))
           AND {} AND {} AND {} AND {}",
        shown("g.did"),
        not_taken_down("g.uri"),
        unblocked("g.did", "?2"),
        unmuted("g.did", "?2")
    )
}

/// The zines of `?1` a story's links may open for the viewer `?2`, with
/// their titles: as [`linked_galleries_sql`]'s galleries are, of accounts
/// their flag is on for.
fn linked_zines_sql() -> String {
    format!(
        "SELECT z.uri, z.title FROM zine z WHERE z.uri IN (SELECT value FROM json_each(?1))
           AND {} AND {} AND {} AND {} AND {}",
        shown("z.did"),
        not_taken_down("z.uri"),
        unblocked("z.did", "?2"),
        unmuted("z.did", "?2"),
        gate(ZINES, "z.did")
    )
}

/// What a story's link opens, as its record says.
enum Linked<'a> {
    Account(&'a str),
    /// A gallery or a zine, by its URI.
    Record(&'a str),
    /// A place: its H3 cell and its name.
    Place(&'a str, Option<&'a str>),
    /// A hashtag, without its `#`.
    Tag(&'a str),
}

/// The links of a story's record that say where they are and what they
/// open, as its lexicon has them: a box in thousandths, as a view gives
/// it, and exactly one of `did`, `uri`, `place` and `tag`, a tag being one
/// word with no `#` before it.
fn story_links(links: Option<&Json>) -> Vec<(Value, Linked<'_>)> {
    let Some(Json(Value::Array(links))) = links else {
        return Vec::new();
    };
    links
        .iter()
        .filter_map(|link| {
            let edge = |key: &str| link["box"][key].as_u64().filter(|v| *v <= 1000);
            let at = json!({
                "x": edge("x")?,
                "y": edge("y")?,
                "width": edge("width")?,
                "height": edge("height")?,
            });
            let place = link.get("place");
            let tag = link["tag"].as_str();
            let linked = match (link["did"].as_str(), link["uri"].as_str(), place, tag) {
                (Some(did), None, None, None) => Linked::Account(did),
                (None, Some(uri), None, None) => Linked::Record(uri),
                (None, None, Some(place), None) => {
                    Linked::Place(place["value"].as_str()?, place["name"].as_str())
                }
                (None, None, None, Some(tag))
                    if !tag.is_empty()
                        && !tag.starts_with('#')
                        && !tag.chars().any(char::is_whitespace) =>
                {
                    Linked::Tag(tag)
                }
                _ => return None,
            };
            Some((at, linked))
        })
        .collect()
}

/// `text` as one segment of a URL's path: each byte but a letter, a digit
/// and `-._~` percent-encoded.
fn segment(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The viewer `?1`'s follows who favorited each of `?2`, the latest first, `?3` a gallery.
pub fn facepile_sql() -> String {
    format!(
            "SELECT subject, did FROM (
               SELECT subject, did, row_number() OVER (PARTITION BY subject ORDER BY latest DESC, did) AS n
               FROM (SELECT f.subject AS subject, f.did AS did, max(f.created_at) AS latest
                     FROM favorite f JOIN follow o ON o.did = ?1 AND o.subject = f.did
                     WHERE f.subject IN (SELECT value FROM json_each(?2)) AND f.did <> ?1
                       AND {} AND {}
                     GROUP BY f.subject, f.did))
             WHERE n <= ?3 ORDER BY subject, n",
            shown("f.did"),
            unblocked("f.did", "?1")
        )
}

/// The viewer `?3`'s favorite of each of `?2`, records in `?1`'s space of
/// `kind`.
pub fn private_favorites_sql(kind: Kind) -> String {
    format!(
        "SELECT f.subject, {} FROM {}_record f
         WHERE f.account = ?1 AND f.subject IN (SELECT value FROM json_each(?2))
           AND f.collection = 'social.grain.favorite' AND f.did = ?3 AND {}",
        kind.record_uri("f"),
        kind.name(),
        kind.shown("f")
    )
}

/// How many comments shown are of each of `?2`, records in `?1`'s space
/// of `kind`.
pub fn private_comment_counts_sql(kind: Kind) -> String {
    format!(
        "SELECT c.subject, count(*) FROM {}_record c
         WHERE c.account = ?1 AND c.subject IN (SELECT value FROM json_each(?2))
           AND c.collection = 'social.grain.comment' AND {}
         GROUP BY c.subject",
        kind.name(),
        kind.shown("c")
    )
}

/// A comment [`private_latest_comments_sql`] selects: its subject, time,
/// URI, CID, author and value.
type Said = (String, String, String, String, String, String);

/// The newest comment on each of `?2`, records in `?1`'s space of `kind`,
/// that the viewer `?3` sees: shown, of an account neither blocking nor
/// blocked by the viewer nor muted by them. Its subject and time, then
/// its URI, CID, author and value, of the row `max` picks.
pub fn private_latest_comments_sql(kind: Kind) -> String {
    format!(
        "SELECT c.subject, max(c.created_at), {}, c.cid, c.did, c.value FROM {}_record c
         WHERE c.account = ?1 AND c.subject IN (SELECT value FROM json_each(?2))
           AND c.collection = 'social.grain.comment' AND {} AND {} AND {}
         GROUP BY c.subject",
        kind.record_uri("c"),
        kind.name(),
        kind.shown("c"),
        unblocked("c.did", "?3"),
        unmuted("c.did", "?3")
    )
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    let mut queries: Vec<String> = [
        HANDLES_SQL,
        &profiles_sql(),
        LABELS_SQL,
        SELF_LABELS_SQL,
        VIEWER_FAVORITES_SQL,
        CROSS_POST_SQL,
        FAV_COUNTS_SQL,
        ITEMS_SQL,
        EXIFS_SQL,
        VIEWED_SQL,
    ]
    .into_iter()
    .map(String::from)
    .collect();
    queries.extend([
        photos_sql(),
        comment_counts_sql(),
        latest_comments_sql(),
        galleries_at_sql(),
        facepile_sql(),
        linked_accounts_sql(),
        linked_galleries_sql(),
        linked_zines_sql(),
        private_labels_sql(),
    ]);
    for kind in Kind::ALL {
        queries.extend([
            private_favorites_sql(kind),
            private_comment_counts_sql(kind),
            private_latest_comments_sql(kind),
        ]);
    }
    queries
}
