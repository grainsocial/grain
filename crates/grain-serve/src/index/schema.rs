//! The index's tables, made by [`MIGRATIONS`] in order.
//!
//! # Records
//!
//! One table a collection, named for it ([`super::records::COLLECTIONS`]),
//! rebuildable from the network by backfill. Each row is its record's
//! envelope, then the record's fields as columns ([`super::records`]):
//!
//! - `uri` (key), `cid`, `did`, the record's author;
//! - `indexed_at`, when the index first held the record: kept as the
//!   record changes, since feeds order by it. A gallery's `sort_at` is the earlier of it
//!   and `created_at`, so a clock set ahead cannot pin one to the top;
//! - the fields, under their names in snake case.
//!
//! `self_label` holds the self-labels a gallery, story or zine carries in
//! `labels`, a row each, for feeds to leave out the ones that hide.
//!
//! # Accounts
//!
//! `repo` is every account the index tracks, written by backfill and the
//! stream: its handle, how far backfill has it (`state`: `pending`,
//! `active`, `failed`, `skipped` where its host is one backfill leaves
//! alone), and `host_status`, null while its host says it is active, and
//! otherwise what the host said: `deactivated`, `suspended`, `takendown`,
//! `deleted`. Backfill keeps its queue there too: `rev`, the revision it
//! last read the repo at, `retry_count` and `retry_after` (seconds since
//! the epoch) for one that failed, and `last_error`, why. `stream_cursor`
//! is where each stream was read to, by source (`jetstream:<url>`).
//!
//! # Search
//!
//! `profile_search` and `gallery_search` are SQLite FTS5 tables of the
//! words a profile or gallery is found by: its author's handle, a
//! profile's name and description, a gallery's title, description and
//! place, Porter-stemmed and without diacritics, so that a word is found
//! by its other forms and by its letters unaccented. Triggers on `profile`, `gallery` and `repo` keep them as
//! those tables are; `search_doc` gives each record the rowid it has in
//! them, since a record's own rowid may change on a `VACUUM`. They are
//! made from the records, so rebuilding these rebuilds them. A group is
//! found as its host shows it: triggers on `group_view` keep a document
//! of its handle, name and description in `profile_search`, keyed in
//! `search_doc` by its DID, which no record's AT-URI is.
//!
//! # Mentions
//!
//! `mention` is each account a comment, a gallery or a story mentions, a
//! row each: a facet feature of `app.bsky.richtext.facet#mention`, by its
//! `did`, or a story's link to an account. Triggers on `comment`,
//! `gallery` and `story` keep it, and it is made from the records, so
//! notifications find a mention by its account's DID rather than by
//! reading every record's facets and links.
//!
//! `record_rev` is the revision each record was last written or deleted
//! at (`gone`), for backfill to leave alone what is newer than the repo it
//! read: a write the stream applied after the repo was exported, or a
//! deletion. A write that names no revision is stamped with the time it
//! was applied, as a TID. A deletion's row is dropped once a repo read
//! at or past it no longer needs it.
//!
//! # Genres
//!
//! `gallery_genre` is each gallery in a photography feed (street, bw,
//! film, landscape, wildlife, architecture): `tagged`, by the hashtags of
//! its description that `genre_tag` names for the genre, which triggers on
//! `gallery` keep and the records make, as `mention`; or `scored`, by the
//! `genre` classifier's score of its photos ([`crate::classify`]), which,
//! as `classification`, asking Clef again makes.
//!
//! # What the network cannot rebuild
//!
//! These hold what was decided or said here, and nothing refills them:
//!
//! - `takedown`: accounts an admin took down, apart from `repo` so that
//!   rebuilding the records never reinstates one;
//! - `label`: the labels grain gives out, as `com.atproto.label.defs#label`
//!   has them; one on an account names it by its bare DID, not
//!   `at://<did>`, as Bluesky's do; one grain gave of its own, why
//!   (`reason`, [`super::classify`]);
//! - `private_content_label`: the labels grain gives a story in a private
//!   account's space, or in a close friends', by its `at:space/` URI, as
//!   `label` keeps them but its own and never served, gone with the story
//!   ([`super::classify`]);
//! - `report`, what someone reported: its subject (an account's bare DID,
//!   a record's AT-URI, or a message's `at:space/` URI) and that subject's
//!   account (`subject_did`), the label it asks for, the `reason_type` it
//!   was made with (`com.atproto.moderation.defs#reasonType`, none for one
//!   made before grain took them by it) and its `reason`, who made it, and
//!   whether it is `open`, `resolved` or `dismissed`, by whom and when;
//!   for a message, the `messages` around it as Grain held them then, and
//!   for a record in a private account's space, the `records` reported;
//!   and whether it holds its subject out of view while open (`hold`), as
//!   one a known-CSAM match files does ([`crate::csam`]);
//! - `moderation_notice`, what grain's moderators decided that concerns
//!   an account, as a notification to it ([`super::moderation`]);
//! - `chat_takedown`, what an admin took down in a conversation: a
//!   message, an account's messages there, or the conversation;
//! - `chat_left` and `chat_muted`, the conversations each account left
//!   (since when) or muted, for it alone;
//! - `follow_denied`, the follow requests each private account denied, by
//!   follower, and when, and `private_takedown` and `friends_takedown`,
//!   what an admin took down in a private account's space and in a close
//!   friends' ([`super::private`]);
//! - `mute`, `preference`, `push_token`, `story_view`, `space_support`;
//! - `gallery_seen`, the galleries each account saw in its feeds and when,
//!   for thirty days ([`super::seen`]): lose it and For You shows again
//!   what was seen;
//! - `story_video`, the clips grain-serve gave Bunny Stream to play
//!   ([`crate::video`]), by the video Bunny keeps each as: lose it and
//!   those stories are their covers, their videos at Bunny kept and paid
//!   for until deleted there by hand, as nothing uploads them again; and
//!   `video_delete`, the videos there still to delete: lose it and those
//!   are kept and paid for until deleted there by hand;
//! - `notification_seen`, when each account last saw its notifications
//!   (`updateSeen`'s `seenAt`, in UTC as [`grain::keys::iso`] writes it),
//!   and `notification_pref`, how each kind of notification reaches it
//!   (`favorites`, `follows`, `comments`, `mentions`, `moderation`): pushed or not,
//!   shown in the app or not, and from anyone or only from accounts it
//!   follows. A kind with no row reaches it every way, from anyone.
//!
//! - `oauth_key`, the keys grain-serve holds, by key ID, as private JWKs:
//!   `pds-client-auth-key` signs what proves its client to each group
//!   host, which binds every group's session to it, so a new one ends
//!   every group's session; `groups` is the secret that signs its URLs of
//!   groups' pictures and the tokens group hosts notify it with
//!   ([`crate::groups::KID`]).
//!
//! `year_rank` is neither: where everyone on Grain stood on each signal of
//! a year ([`crate::read::photographer`]), which ranking it again makes.
//!
//! `classification` is neither: the classifiers' last scores of each
//! subject ([`crate::index::classify`]), which scoring again would make,
//! at the cost of asking Clef again. Nor is `story_hold`, the stories new
//! to the index held from all but their authors while they are scored:
//! lose it and they show unscored.
//!
//! `csam_scan`, `csam_subject` and `csam_sweep` are neither: each image's
//! PDQ hash, as grain-serve computed it, when a list of known CSAM was last
//! checked for it and which service it matched, if one did, the records
//! that carry it, and how far the sweep of the index's images has come
//! ([`crate::index::csam`]), which hashing every image again would
//! make. Nor is `clip_check`, whether each check of a story's clip passed
//! it, refused it, held it or waits, and since when
//! ([`crate::clip::CHECKS`]), which checking each clip again would make:
//! lose it and clips are their stories' covers until the sweep has checked
//! them again.
//!
//! A migration may drop and remake a record table, which backfill refills;
//! these it only alters in place.
//!
//! # Push
//!
//! `push_record` is each record whose notifications were pushed, and when,
//! so that one the stream delivers again, or deletes and makes again, is
//! not pushed twice ([`crate::push::send`]). A row is kept for a day,
//! past which a record is too old to push anyway.
//!
//! `account_log` is what is addressed to each account that changed, its
//! conversations and its notifications, kept a week for its clients to
//! know what to read again ([`super::log`]): a client older than that
//! reads everything.
//!
//! # How Grain is used
//!
//! `usage_call` counts the requests grain-serve answered, and those it
//! failed, by UTC day and the route each matched, for good;
//! `usage_account`, which accounts called which method signed in each
//! day, kept 30 days; `flag_change`, each change to who a feature flag is
//! on for, for good ([`super::usage`]).
//!
//! # What the labelers grain follows say
//!
//! `network_label` is the latest word of each labeler grain follows
//! (`--labelers`, none unless named) on each subject and value it takes
//! ([`super::labeler`]): a label or its negation, keyed by its source
//! (`src`), so that one labeler's negation undoes only its own label,
//! with the version it names (`cid`), when it was made (`cts`) and lapses
//! (`exp`), each time as [`grain::keys::iso`] writes one. Its subjects
//! are grain's records and the accounts the index tracks. What one hides,
//! an admin's putting it back, a `!takedown` negated in `label` after it
//! was made, shows again ([`honoured`]).
//!
//! # Indexes
//!
//! Each serves a query grain runs: the feeds (recent, following, actor,
//! camera, hashtag, location, group, groups, for you), the views that
//! hydrate them, and the moderation filters every feed applies
//! ([`shown`], [`HIDDEN_LABELS`]).

/// Each step of the schema, run once, in order, by `PRAGMA user_version`.
/// A step is only ever appended: one that has run is never changed.
pub const MIGRATIONS: &[&str] = &[
    V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, V13, V14, V15, V16, V17, V18, V19, V20, V21,
    V22, V23, V24, V25, V26, V27, V28, V29, V30, V31, V32, V33, V34, V35, V36, V37, V38, V39, V40,
    V41, V42, V43, V44, V45, V46, V47, V48, V49, V50, V51, V52, V53, V54, V55, V56, V57, V58, V59,
];

const V1: &str = "
CREATE TABLE gallery (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  title TEXT NOT NULL, description TEXT, facets TEXT, labels TEXT, location TEXT,
  address TEXT, updated_at TEXT, created_at TEXT NOT NULL,
  sort_at TEXT GENERATED ALWAYS AS (min(created_at, indexed_at)) VIRTUAL,
  h3 TEXT GENERATED ALWAYS AS (json_extract(location, '$.value')) VIRTUAL);
CREATE INDEX gallery_sort ON gallery (sort_at);
CREATE INDEX gallery_did ON gallery (did, created_at);
CREATE INDEX gallery_did_sort ON gallery (did, sort_at);
CREATE INDEX gallery_h3 ON gallery (h3, sort_at);

CREATE TABLE gallery_item (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  gallery TEXT NOT NULL, item TEXT NOT NULL, position INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL);
CREATE INDEX gallery_item_gallery ON gallery_item (gallery, position);
CREATE INDEX gallery_item_item ON gallery_item (item);
CREATE INDEX gallery_item_did ON gallery_item (did);

CREATE TABLE photo (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  photo TEXT NOT NULL, alt TEXT, aspect_ratio TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX photo_did ON photo (did, created_at);

CREATE TABLE photo_exif (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  photo TEXT NOT NULL, created_at TEXT NOT NULL, date_time_original TEXT,
  exposure_time INTEGER, f_number INTEGER, flash TEXT, focal_length_in35mm_format INTEGER,
  iso INTEGER, lens_make TEXT, lens_model TEXT, make TEXT, model TEXT);
CREATE INDEX photo_exif_photo ON photo_exif (photo);
CREATE INDEX photo_exif_camera ON photo_exif (make, model);
CREATE INDEX photo_exif_did ON photo_exif (did);

CREATE TABLE profile (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  display_name TEXT, description TEXT, avatar TEXT, created_at TEXT);
CREATE INDEX profile_did ON profile (did);

CREATE TABLE follow (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  subject TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX follow_did ON follow (did, subject);
CREATE INDEX follow_subject ON follow (subject, did);

CREATE TABLE block (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  subject TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX block_did ON block (did, subject);
CREATE INDEX block_subject ON block (subject, did);

CREATE TABLE favorite (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  subject TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX favorite_subject ON favorite (subject, did);
CREATE INDEX favorite_did ON favorite (did, created_at);
CREATE INDEX favorite_did_subject ON favorite (did, subject);

CREATE TABLE comment (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  text TEXT NOT NULL, facets TEXT, subject TEXT NOT NULL, focus TEXT, reply_to TEXT,
  created_at TEXT NOT NULL);
CREATE INDEX comment_subject ON comment (subject, created_at);
CREATE INDEX comment_reply_to ON comment (reply_to);
CREATE INDEX comment_did ON comment (did, created_at);

CREATE TABLE story (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  media TEXT NOT NULL, aspect_ratio TEXT NOT NULL, location TEXT, address TEXT,
  labels TEXT, created_at TEXT NOT NULL);
CREATE INDEX story_did ON story (did, created_at);
CREATE INDEX story_created ON story (created_at);

CREATE TABLE group_item (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  gallery TEXT NOT NULL, submission TEXT, created_at TEXT NOT NULL);
CREATE INDEX group_item_did ON group_item (did, created_at);
CREATE INDEX group_item_gallery ON group_item (gallery, did);
CREATE INDEX group_item_created ON group_item (created_at);

CREATE TABLE group_submission (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  group_did TEXT NOT NULL, gallery TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX group_submission_group ON group_submission (group_did, created_at);
CREATE INDEX group_submission_did ON group_submission (did, gallery);

CREATE TABLE group_decline (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  submission TEXT NOT NULL, gallery TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX group_decline_did ON group_decline (did, submission);
CREATE INDEX group_decline_gallery ON group_decline (gallery, did);

CREATE TABLE group_declaration (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  meta TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX group_declaration_did ON group_declaration (did);

CREATE TABLE bsky_post (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  text TEXT NOT NULL, embed TEXT, created_at TEXT NOT NULL);
CREATE INDEX bsky_post_did ON bsky_post (did, created_at);

CREATE TABLE bsky_follow (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  subject TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX bsky_follow_did ON bsky_follow (did, subject);
CREATE INDEX bsky_follow_subject ON bsky_follow (subject);

CREATE TABLE germ_declaration (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  version TEXT NOT NULL, current_key TEXT NOT NULL, message_me TEXT, key_package TEXT,
  continuity_proofs TEXT);
CREATE INDEX germ_declaration_did ON germ_declaration (did);

CREATE TABLE self_label (
  uri TEXT NOT NULL, val TEXT NOT NULL, PRIMARY KEY (uri, val)) WITHOUT ROWID;

CREATE TABLE repo (
  did TEXT PRIMARY KEY, handle TEXT, state TEXT NOT NULL DEFAULT 'pending',
  host_status TEXT, rev TEXT, backfilled_at TEXT,
  retry_count INTEGER NOT NULL DEFAULT 0, retry_after INTEGER NOT NULL DEFAULT 0);
CREATE INDEX repo_handle ON repo (handle);
CREATE INDEX repo_state ON repo (state);

CREATE TABLE stream_cursor (source TEXT PRIMARY KEY, seq INTEGER NOT NULL);

CREATE TABLE takedown (did TEXT PRIMARY KEY, at TEXT NOT NULL);

CREATE TABLE label (
  id INTEGER PRIMARY KEY AUTOINCREMENT, src TEXT NOT NULL, uri TEXT NOT NULL,
  val TEXT NOT NULL, neg INTEGER NOT NULL DEFAULT 0, cts TEXT NOT NULL, exp TEXT);
CREATE INDEX label_uri ON label (uri, val, cts);
CREATE INDEX label_src ON label (src, id);

CREATE TABLE report (
  id INTEGER PRIMARY KEY AUTOINCREMENT, subject_uri TEXT NOT NULL,
  subject_did TEXT NOT NULL, label TEXT NOT NULL, reason TEXT,
  reported_by TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'open', resolved_by TEXT,
  resolved_at TEXT, created_at TEXT NOT NULL);
CREATE INDEX report_status ON report (status, created_at);
CREATE INDEX report_subject ON report (subject_uri);

CREATE TABLE mute (
  did TEXT NOT NULL, subject TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (did, subject)) WITHOUT ROWID;
CREATE INDEX mute_subject ON mute (subject);

CREATE TABLE preference (
  did TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, updated_at TEXT NOT NULL,
  PRIMARY KEY (did, key)) WITHOUT ROWID;

CREATE TABLE push_token (
  did TEXT NOT NULL, token TEXT NOT NULL, platform TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY (did, token)) WITHOUT ROWID;
CREATE INDEX push_token_token ON push_token (token);

CREATE TABLE story_view (
  did TEXT NOT NULL, subject TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (did, subject)) WITHOUT ROWID;
CREATE INDEX story_view_created ON story_view (created_at);

CREATE TABLE space_invite (
  space TEXT NOT NULL, member_did TEXT NOT NULL, author_did TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY (space, member_did)) WITHOUT ROWID;
CREATE INDEX space_invite_member ON space_invite (member_did, created_at);

CREATE TABLE space_support (
  pds_endpoint TEXT PRIMARY KEY, supported INTEGER NOT NULL, missing TEXT NOT NULL,
  checked_at TEXT NOT NULL);
";

const V2: &str = "
ALTER TABLE repo ADD COLUMN last_error TEXT;
CREATE INDEX repo_queue ON repo (state, retry_after);
CREATE TABLE record_rev (
  uri TEXT PRIMARY KEY, rev TEXT NOT NULL, gone INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE INDEX record_rev_gone ON record_rev (rev) WHERE gone = 1;
";

/// For the lists of accounts and favorites, paged by when each was made.
const V3: &str = "
CREATE INDEX follow_subject_created ON follow (subject, created_at);
CREATE INDEX follow_did_created ON follow (did, created_at);
CREATE INDEX favorite_subject_created ON favorite (subject, created_at);
";

/// Full-text search of profiles and galleries, kept by triggers, and
/// filled from what the index holds.
const V4: &str = "
CREATE TABLE search_doc (id INTEGER PRIMARY KEY, uri TEXT NOT NULL UNIQUE);
CREATE VIRTUAL TABLE profile_search USING fts5(
  handle, display_name, description, tokenize = 'porter unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE gallery_search USING fts5(
  handle, title, description, place, tokenize = 'porter unicode61 remove_diacritics 2');

CREATE TRIGGER profile_search_insert AFTER INSERT ON profile BEGIN
  INSERT OR IGNORE INTO search_doc (uri) VALUES (NEW.uri);
  INSERT INTO profile_search (rowid, handle, display_name, description)
    SELECT d.id, (SELECT handle FROM repo WHERE did = NEW.did), NEW.display_name, NEW.description
    FROM search_doc d WHERE d.uri = NEW.uri;
END;
CREATE TRIGGER profile_search_update AFTER UPDATE ON profile BEGIN
  DELETE FROM profile_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.uri);
  INSERT INTO profile_search (rowid, handle, display_name, description)
    SELECT d.id, (SELECT handle FROM repo WHERE did = NEW.did), NEW.display_name, NEW.description
    FROM search_doc d WHERE d.uri = NEW.uri;
END;
CREATE TRIGGER profile_search_delete AFTER DELETE ON profile BEGIN
  DELETE FROM profile_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.uri);
  DELETE FROM search_doc WHERE uri = OLD.uri;
END;

CREATE TRIGGER gallery_search_insert AFTER INSERT ON gallery BEGIN
  INSERT OR IGNORE INTO search_doc (uri) VALUES (NEW.uri);
  INSERT INTO gallery_search (rowid, handle, title, description, place)
    SELECT d.id, (SELECT handle FROM repo WHERE did = NEW.did), NEW.title, NEW.description,
      concat_ws(' ', json_extract(NEW.location, '$.name'), json_extract(NEW.address, '$.locality'),
        json_extract(NEW.address, '$.region'), json_extract(NEW.address, '$.country'))
    FROM search_doc d WHERE d.uri = NEW.uri;
END;
CREATE TRIGGER gallery_search_update AFTER UPDATE ON gallery BEGIN
  DELETE FROM gallery_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.uri);
  INSERT INTO gallery_search (rowid, handle, title, description, place)
    SELECT d.id, (SELECT handle FROM repo WHERE did = NEW.did), NEW.title, NEW.description,
      concat_ws(' ', json_extract(NEW.location, '$.name'), json_extract(NEW.address, '$.locality'),
        json_extract(NEW.address, '$.region'), json_extract(NEW.address, '$.country'))
    FROM search_doc d WHERE d.uri = NEW.uri;
END;
CREATE TRIGGER gallery_search_delete AFTER DELETE ON gallery BEGIN
  DELETE FROM gallery_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.uri);
  DELETE FROM search_doc WHERE uri = OLD.uri;
END;

CREATE TRIGGER repo_search_insert AFTER INSERT ON repo BEGIN
  UPDATE profile_search SET handle = NEW.handle WHERE rowid IN
    (SELECT d.id FROM profile p JOIN search_doc d ON d.uri = p.uri WHERE p.did = NEW.did);
  UPDATE gallery_search SET handle = NEW.handle WHERE rowid IN
    (SELECT d.id FROM gallery g JOIN search_doc d ON d.uri = g.uri WHERE g.did = NEW.did);
END;
CREATE TRIGGER repo_search_handle AFTER UPDATE OF handle ON repo BEGIN
  UPDATE profile_search SET handle = NEW.handle WHERE rowid IN
    (SELECT d.id FROM profile p JOIN search_doc d ON d.uri = p.uri WHERE p.did = NEW.did);
  UPDATE gallery_search SET handle = NEW.handle WHERE rowid IN
    (SELECT d.id FROM gallery g JOIN search_doc d ON d.uri = g.uri WHERE g.did = NEW.did);
END;

INSERT INTO search_doc (uri)
  -- scans: profile, as this version fills it once from what the index holds
  SELECT uri FROM profile;
INSERT INTO search_doc (uri)
  -- scans: gallery, as this version fills it once from what the index holds
  SELECT uri FROM gallery;
INSERT INTO profile_search (rowid, handle, display_name, description)
  -- scans: profile, as this version fills it once from what the index holds
  SELECT d.id, r.handle, p.display_name, p.description
  FROM profile p JOIN search_doc d ON d.uri = p.uri LEFT JOIN repo r ON r.did = p.did;
INSERT INTO gallery_search (rowid, handle, title, description, place)
  -- scans: gallery, as this version fills it once from what the index holds
  SELECT d.id, r.handle, g.title, g.description,
    concat_ws(' ', json_extract(g.location, '$.name'), json_extract(g.address, '$.locality'),
      json_extract(g.address, '$.region'), json_extract(g.address, '$.country'))
  FROM gallery g JOIN search_doc d ON d.uri = g.uri LEFT JOIN repo r ON r.did = g.did;
";

/// Notifications' own state: when each account last saw its
/// notifications, and how each kind reaches it.
const V5: &str = "
CREATE TABLE notification_seen (did TEXT PRIMARY KEY, seen_at TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE notification_pref (
  did TEXT NOT NULL, kind TEXT NOT NULL, push INTEGER NOT NULL, in_app INTEGER NOT NULL,
  from_follows INTEGER NOT NULL, PRIMARY KEY (did, kind)) WITHOUT ROWID;
";

/// The accounts comments and galleries mention, kept by triggers, and
/// filled from what the index holds.
const V6: &str = "
CREATE TABLE mention (did TEXT NOT NULL, uri TEXT NOT NULL, PRIMARY KEY (did, uri)) WITHOUT ROWID;
CREATE INDEX mention_uri ON mention (uri);

CREATE TRIGGER comment_mention_insert AFTER INSERT ON comment BEGIN
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(NEW.facets, t.path || '.did'), NEW.uri
    FROM json_tree(CASE WHEN json_valid(NEW.facets) THEN NEW.facets END) t
    WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
      AND json_type(NEW.facets, t.path || '.did') = 'text';
END;
CREATE TRIGGER comment_mention_update AFTER UPDATE ON comment BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(NEW.facets, t.path || '.did'), NEW.uri
    FROM json_tree(CASE WHEN json_valid(NEW.facets) THEN NEW.facets END) t
    WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
      AND json_type(NEW.facets, t.path || '.did') = 'text';
END;
CREATE TRIGGER comment_mention_delete AFTER DELETE ON comment BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
END;

CREATE TRIGGER gallery_mention_insert AFTER INSERT ON gallery BEGIN
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(NEW.facets, t.path || '.did'), NEW.uri
    FROM json_tree(CASE WHEN json_valid(NEW.facets) THEN NEW.facets END) t
    WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
      AND json_type(NEW.facets, t.path || '.did') = 'text';
END;
CREATE TRIGGER gallery_mention_update AFTER UPDATE ON gallery BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(NEW.facets, t.path || '.did'), NEW.uri
    FROM json_tree(CASE WHEN json_valid(NEW.facets) THEN NEW.facets END) t
    WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
      AND json_type(NEW.facets, t.path || '.did') = 'text';
END;
CREATE TRIGGER gallery_mention_delete AFTER DELETE ON gallery BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
END;

INSERT OR IGNORE INTO mention (did, uri)
  -- scans: comment, as this version fills it once from what the index holds
  SELECT json_extract(c.facets, t.path || '.did'), c.uri
  FROM comment c, json_tree(CASE WHEN json_valid(c.facets) THEN c.facets END) t
  WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
    AND json_type(c.facets, t.path || '.did') = 'text';
INSERT OR IGNORE INTO mention (did, uri)
  -- scans: gallery, as this version fills it once from what the index holds
  SELECT json_extract(g.facets, t.path || '.did'), g.uri
  FROM gallery g, json_tree(CASE WHEN json_valid(g.facets) THEN g.facets END) t
  WHERE t.key = '$type' AND t.atom = 'app.bsky.richtext.facet#mention'
    AND json_type(g.facets, t.path || '.did') = 'text';
";

/// The web's logins: the OAuth client's keys and the sessions it held
/// (`web_session`, dropped by [`V17`]).
const V7: &str = "
CREATE TABLE oauth_key (kid TEXT PRIMARY KEY, jwk TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE web_session (
  did TEXT PRIMARY KEY, session TEXT NOT NULL, since INTEGER NOT NULL,
  updated_at INTEGER NOT NULL) WITHOUT ROWID;
";

/// The label values that leave what carries them out of feeds, whoever
/// looks: the imperative ones, and those whose default is to hide, less
/// `porn`, which each viewer's content filters decide
/// ([`crate::read::moderation::unfiltered`]). `gore` given by grain's
/// moderators hides; given by its author, the filters decide it.
pub const HIDDEN_LABELS: [&str; 9] = [
    "!hide",
    "!takedown",
    "csae",
    "spam",
    "copyright",
    "gore",
    "nsfl",
    "dmca-violation",
    "doxxing",
];

/// SQL that holds where the account `did` (a column or parameter) is
/// shown: no admin took it down, its host does not say it is gone, and
/// no labeler grain follows has taken it down, suspended or hidden it
/// ([`honoured`]).
pub fn shown(did: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM takedown WHERE did = {did})
         AND NOT EXISTS (SELECT 1 FROM repo WHERE did = {did} AND host_status IS NOT NULL)
         AND NOT {}",
        honoured(did, &super::labeler::ACCOUNT_DOWN)
    )
}

/// SQL that holds where the subject `uri` carries no label of
/// [`HIDDEN_LABELS`] that stands, one whose latest word is not a negation,
/// and is held by no report ([`unheld`]).
pub fn unhidden(uri: &str) -> String {
    none_standing(uri, &HIDDEN_LABELS)
}

/// SQL that holds where no admin took the record `uri` down, no
/// `!takedown` on it standing, and no report holds it ([`unheld`]). What
/// one took down answers no one, even asked for by its URI.
pub fn not_taken_down(uri: &str) -> String {
    none_standing(uri, &[super::moderation::TAKEDOWN])
}

/// SQL that holds where no label of `vals` stands on the subject `uri`,
/// grain's own or a labeler's it follows ([`honoured`]), and no report
/// holds it ([`unheld`]).
fn none_standing(uri: &str, vals: &[&str]) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM label l WHERE l.uri = {uri} AND l.val IN ({})
           AND l.neg = 0 AND NOT EXISTS (SELECT 1 FROM label n WHERE n.uri = l.uri
             AND n.val = l.val AND n.neg = 1 AND n.cts > l.cts))
         AND NOT {}
         AND {}",
        quoted(vals),
        honoured(uri, vals),
        unheld(uri)
    )
}

/// `vals`, each quoted, as SQL's `IN` lists them.
fn quoted(vals: &[&str]) -> String {
    let vals: Vec<String> = vals.iter().map(|v| format!("'{v}'")).collect();
    vals.join(",")
}

/// SQL that holds where a label of `vals` from any labeler grain follows
/// stands on `subject` (`network_label`, [`super::labeler`],
/// [`honoured_stands`]).
pub fn honoured(subject: &str, vals: &[&str]) -> String {
    format!(
        "EXISTS (SELECT 1 FROM network_label honoured WHERE honoured.uri = {subject}
           AND honoured.val IN ({}) AND {})",
        quoted(vals),
        honoured_stands("honoured")
    )
}

/// SQL that holds where the row `h` of `network_label` stands: the
/// labeler's latest word is not a negation, it has not lapsed, and no
/// admin of grain's put its subject back since, by negating `!takedown`
/// or that label in `label`. What a labeler says never undoes what
/// grain's admins decided.
pub fn honoured_stands(h: &str) -> String {
    format!(
        "{h}.neg = 0 AND ({h}.exp IS NULL OR {h}.exp > strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         AND NOT EXISTS (SELECT 1 FROM label put_back WHERE put_back.uri = {h}.uri
           AND put_back.val IN ('{}', {h}.val) AND put_back.neg = 1 AND put_back.cts > {h}.cts)",
        super::moderation::TAKEDOWN
    )
}

/// SQL that holds where no open report holds the subject `uri` out of
/// view (`report.hold`): as one a known-CSAM match files does
/// ([`crate::csam`]), until a person closes it. It hides as a takedown
/// does, from lists and from one asking for it by its URI, but is no
/// admin's takedown: dismissing the report shows it again.
pub fn unheld(uri: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM report held WHERE held.subject_uri = {uri}
           AND held.hold = 1 AND held.status = 'open')"
    )
}

/// The key that opened the session cookies browsers held before
/// grain-serve set its own, while the web carried them: one row, if any,
/// of 32 bytes. Dropped by [`V17`].
const V8: &str = "
CREATE TABLE carried_cookie_key (key BLOB NOT NULL CHECK (length(key) = 32));
";

/// The records that have been pushed, so that none is pushed twice.
const V9: &str = "
CREATE TABLE push_record (uri TEXT PRIMARY KEY, at TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX push_record_at ON push_record (at);
";

/// What the classifiers scored ([`crate::index::classify`]).
const V10: &str = "
CREATE TABLE classification (
  subject TEXT NOT NULL,
  classifier TEXT NOT NULL,
  subject_did TEXT NOT NULL,
  signals TEXT NOT NULL,
  state TEXT,
  top_signal TEXT,
  top_score REAL NOT NULL DEFAULT 0,
  fingerprint TEXT NOT NULL,
  model TEXT,
  scanned_at TEXT NOT NULL,
  PRIMARY KEY (subject, classifier)
) WITHOUT ROWID;
CREATE INDEX classification_did ON classification (subject_did);
";

/// Reports by the reason atproto names them with, and found by the account
/// they are about.
const V11: &str = "
ALTER TABLE report ADD COLUMN reason_type TEXT;
CREATE INDEX report_subject_did ON report (subject_did, id);
";

/// No private galleries, so no record of whom one was shared with.
const V12: &str = "
DROP TABLE space_invite;
";

/// Groups on group hosts (`org.atgrp`), in place of opensocial's
/// prototype: its pooling by the group (`group_item`, `group_decline`) is
/// gone, its declarations go with it, and what grain-serve reads of each
/// group's spaces is kept as it last read it ([`crate::groups`]):
///
/// - `group_session`: the session as the group an admin of it gave Grain
///   at its host (`session`, JSON: its tokens and the DPoP key they are
///   bound to), what it was granted (`scope`), the member who approved it
///   (`member`, where the host says), when (`connected_at`), and when it
///   was last refreshed (`refreshed_at`). A group without one is not
///   connected;
/// - `group_view`: its profile, how it connected Grain (`galleries`:
///   `public`, `members` where it has a pool, its space in `pool`, and an
///   admin did not make it public since (`group_galleries`, V16), or
///   `none`), how many are in it, its roles (JSON: each role's key to its
///   name, whether joining gives it, and the actions it grants), when its
///   pool last moved (`active_at`) and when it was read (`synced_at`);
/// - `group_rule`, its rules in order; `group_member`, who is in it with
///   their roles' keys (JSON), whether they wrote their confirmation, and
///   whether their PDS serves spaces; `group_request`, who asked to join;
///   `group_label`, what it labelled, by subject;
/// - `pool_record`, its members-only pool: each member's records there,
///   by collection, as their PDSes hold them;
/// - `group_notice`, what a read found a group did to an account since
///   the read before, as a notification to it: the group (`did`) let it
///   in (`group-admitted`), or took its gallery (`on_uri`) out of its
///   pool (`group-removed`). It answers to the spaces' records as they
///   change, so it is kept where the rest is replaced.
///
/// All of it but `group_session` and `group_notice` is read again from the
/// spaces; a session lost is a group to connect again, and a notice lost
/// is not found again.
const V13: &str = "
DROP TABLE group_item;
DROP TABLE group_decline;
DROP TABLE group_declaration;
CREATE TABLE group_declaration (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  created_at TEXT);
CREATE INDEX group_declaration_did ON group_declaration (did);
CREATE INDEX group_submission_gallery ON group_submission (gallery);
CREATE TABLE group_view (
  did TEXT PRIMARY KEY, handle TEXT, display_name TEXT, description TEXT, avatar TEXT,
  url TEXT, join_policy TEXT, galleries TEXT NOT NULL, pool TEXT, member_count INTEGER,
  roles TEXT NOT NULL, active_at TEXT NOT NULL, synced_at TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX group_view_active ON group_view (active_at);
CREATE TABLE group_rule (
  group_did TEXT NOT NULL, position INTEGER NOT NULL, uri TEXT NOT NULL, title TEXT NOT NULL,
  text TEXT, PRIMARY KEY (group_did, position)) WITHOUT ROWID;
CREATE TABLE group_session (
  did TEXT PRIMARY KEY, session TEXT NOT NULL, scope TEXT NOT NULL, member TEXT,
  connected_at TEXT NOT NULL, refreshed_at TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE group_member (
  group_did TEXT NOT NULL, did TEXT NOT NULL, handle TEXT, roles TEXT NOT NULL,
  confirmed INTEGER NOT NULL, spaces INTEGER NOT NULL,
  PRIMARY KEY (group_did, did)) WITHOUT ROWID;
CREATE INDEX group_member_did ON group_member (did, group_did);
CREATE TABLE group_request (
  group_did TEXT NOT NULL, did TEXT NOT NULL, handle TEXT, message TEXT,
  created_at TEXT NOT NULL, PRIMARY KEY (group_did, did)) WITHOUT ROWID;
CREATE INDEX group_request_did ON group_request (did, group_did);
CREATE TABLE group_label (
  group_did TEXT NOT NULL, uri TEXT NOT NULL, val TEXT NOT NULL,
  PRIMARY KEY (group_did, uri, val)) WITHOUT ROWID;
CREATE TABLE pool_record (
  group_did TEXT NOT NULL, collection TEXT NOT NULL, did TEXT NOT NULL, rkey TEXT NOT NULL,
  cid TEXT NOT NULL, value TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (group_did, collection, did, rkey)) WITHOUT ROWID;
CREATE INDEX pool_record_created ON pool_record (group_did, collection, created_at);
CREATE INDEX pool_record_did ON pool_record (did, collection, rkey);
CREATE TABLE group_notice (
  recipient TEXT NOT NULL, uri TEXT NOT NULL, did TEXT NOT NULL, reason TEXT NOT NULL,
  on_uri TEXT, created_at TEXT NOT NULL, indexed_at TEXT NOT NULL,
  PRIMARY KEY (recipient, uri)) WITHOUT ROWID;
CREATE INDEX group_notice_uri ON group_notice (uri);
";

/// Whether a read of a group's meta space as anyone was refused
/// (`group_view.meta_refused`): its face is its members' alone, whatever
/// the index holds of its declaration, and was not read. Who may see a
/// group's face is otherwise its declaration's word: its host keeps one
/// exactly while anyone may read its meta space
/// ([`crate::read::group::face_public`]).
const V14: &str = "
ALTER TABLE group_view ADD COLUMN meta_refused INTEGER NOT NULL DEFAULT 0;
";

/// The Bluesky posts that link to a profile, by author: the few a
/// gallery's or story's cross-post is found among
/// ([`crate::read::views`]), where reading every post of its author for
/// each gallery a feed shows took seconds for an account that posts a
/// lot. Made once by reading every post's text (of 6.8M on prod, 38k
/// link to a profile).
const V15: &str = "
CREATE INDEX bsky_post_link ON bsky_post (did) WHERE text LIKE '%/profile/%';
";

/// A group's gallery mode, members-only or public, as an admin of it last
/// set it (`group_galleries`): `galleries`, `members` or `public`, who set
/// it (`did`) and when (`set_at`). It counts only while the group has a
/// pool (`group_view.pool`), which Grain never deletes, so a group can go
/// back and forth; one with a pool and no row is members-only. Nothing on
/// the network says it again: a row lost is a group back to members-only,
/// the side that shows less.
const V16: &str = "
CREATE TABLE group_galleries (
  group_did TEXT PRIMARY KEY, galleries TEXT NOT NULL, did TEXT NOT NULL,
  set_at TEXT NOT NULL) WITHOUT ROWID;
";

/// No web login: since 2026-12-01 grain.social's web signs people in
/// itself and calls grain-serve with service tokens, so the sessions
/// grain-serve held at PDSes for it, the key of the cookies it carried
/// from before, and the key its own cookies were signed with (`web-cookie`
/// in `oauth_key`) go. Every other key in `oauth_key` stays as it is.
const V17: &str = "
DROP TABLE web_session;
DROP TABLE carried_cookie_key;
DELETE FROM oauth_key WHERE kid = 'web-cookie';
";

/// Groups found by search as their hosts show them: each `group_view`
/// row a document of `profile_search`, keyed in `search_doc` by its DID,
/// its handle the host's else the index's.
const V18: &str = "
CREATE TRIGGER group_search_insert AFTER INSERT ON group_view BEGIN
  INSERT OR IGNORE INTO search_doc (uri) VALUES (NEW.did);
  INSERT INTO profile_search (rowid, handle, display_name, description)
    SELECT d.id, coalesce(NEW.handle, (SELECT handle FROM repo WHERE did = NEW.did)),
      NEW.display_name, NEW.description
    FROM search_doc d WHERE d.uri = NEW.did;
END;
CREATE TRIGGER group_search_update AFTER UPDATE OF handle, display_name, description
  ON group_view BEGIN
  DELETE FROM profile_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.did);
  INSERT INTO profile_search (rowid, handle, display_name, description)
    SELECT d.id, coalesce(NEW.handle, (SELECT handle FROM repo WHERE did = NEW.did)),
      NEW.display_name, NEW.description
    FROM search_doc d WHERE d.uri = NEW.did;
END;
CREATE TRIGGER group_search_delete AFTER DELETE ON group_view BEGIN
  DELETE FROM profile_search WHERE rowid = (SELECT id FROM search_doc WHERE uri = OLD.did);
  DELETE FROM search_doc WHERE uri = OLD.did;
END;

INSERT INTO search_doc (uri)
  -- scans: group_view, as this version fills it once from what the index holds
  SELECT did FROM group_view;
INSERT INTO profile_search (rowid, handle, display_name, description)
  -- scans: group_view, as this version fills it once from what the index holds
  SELECT d.id, coalesce(v.handle, r.handle), v.display_name, v.description
  FROM group_view v JOIN search_doc d ON d.uri = v.did LEFT JOIN repo r ON r.did = v.did;
";

/// An author's records in every group's pool, the latest first: what
/// their own profile shows them of theirs in groups, those they left too.
const V19: &str = "
CREATE INDEX pool_record_author ON pool_record (did, collection, created_at, rkey);
";

/// Where everyone on Grain stood on each signal of a year, as ranked last
/// ([`crate::read::photographer::rank_year`]): its value at every
/// hundredth of the accounts ranked, as a JSON array, the least first.
const V20: &str = "
CREATE TABLE year_rank (
  year INTEGER NOT NULL, signal TEXT NOT NULL, cutoffs TEXT NOT NULL, made_at TEXT NOT NULL,
  PRIMARY KEY (year, signal));
";

/// Where each group ranks when groups are browsed (`group_view.rank_at`,
/// [`super::groups`]): when a member last shared a gallery in it, later
/// for more members sharing lately, in place of when its pool last moved
/// (`active_at`), which it starts from until the group is read again.
const V21: &str = "
ALTER TABLE group_view ADD COLUMN rank_at TEXT NOT NULL DEFAULT '';
UPDATE group_view SET rank_at = active_at
  -- scans: group_view, as this version fills it once from what the index holds
  ;
DROP INDEX group_view_active;
ALTER TABLE group_view DROP COLUMN active_at;
CREATE INDEX group_view_rank ON group_view (rank_at);
";

/// The service a group's members reach its host at (`group_view.host`,
/// [`crate::groups::host`]): the host's DID and `#atgrp`, which their own
/// PDSes proxy their calls to as they ask to join, leave or report. Null
/// until the group is read again, or where its host names no such service.
const V22: &str = "
ALTER TABLE group_view ADD COLUMN host TEXT;
";

/// Conversations, each a space ([`crate::chat`]), as grain-serve last read
/// them ([`super::chat`]), all re-derivable from the spaces but
/// `chat_member.read_at`:
///
/// - `chat_convo`, a conversation: its space, its authority (who started
///   it), when Grain first held it (`held_at`), which says which of two
///   between the same accounts is the older; the authority's PDS it was
///   last read at (`host`), and whether its authority's identity changed
///   since (`anew`), to read it again; whether its member list was
///   published when last read (`published`); and since when its
///   authority's PDS has refused Grain (`refused_at`, none while it reads);
/// - `chat_member`, each account in it, its authority among them, a row
///   each: whether it may `read` and `write` there; when its newest
///   message was sent, or it was first held while it has none
///   (`last_at`), which lists them; and when the account last marked it
///   read (`read_at`, `updateRead`), which nothing on the network says
///   again. A conversation of more accounts is more rows;
/// - `chat_message`, each message: its author and key, its text and embed
///   as JSON, when it says it was made, when Grain first held it, and when
///   it was sent (`sent_at`), the earlier of the two;
/// - `chat_label`, what a `!takedown` label of its authority's in it hides:
///   a message, an account, or the conversation itself;
/// - `chat_repo`, the revision each member's repo in it was last read at,
///   and its set hash there, to read its writes since from.
const V23: &str = "
CREATE TABLE chat_convo (
  space TEXT PRIMARY KEY, authority TEXT NOT NULL, held_at TEXT NOT NULL, host TEXT,
  anew INTEGER NOT NULL DEFAULT 0, published INTEGER NOT NULL DEFAULT 0, refused_at TEXT)
  WITHOUT ROWID;
CREATE INDEX chat_convo_authority ON chat_convo (authority);
CREATE INDEX chat_convo_anew ON chat_convo (anew) WHERE anew = 1;
CREATE TABLE chat_member (
  did TEXT NOT NULL, space TEXT NOT NULL, read INTEGER NOT NULL, write INTEGER NOT NULL,
  last_at TEXT NOT NULL, read_at TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (did, space)) WITHOUT ROWID;
CREATE INDEX chat_member_last ON chat_member (did, last_at, space);
CREATE INDEX chat_member_space ON chat_member (space, did);
CREATE TABLE chat_message (
  space TEXT NOT NULL, author TEXT NOT NULL, rkey TEXT NOT NULL, cid TEXT NOT NULL,
  text TEXT NOT NULL, embed TEXT, created_at TEXT NOT NULL, held_at TEXT NOT NULL,
  sent_at TEXT NOT NULL,
  PRIMARY KEY (space, author, rkey)) WITHOUT ROWID;
CREATE INDEX chat_message_sent ON chat_message (space, sent_at, author, rkey);
CREATE INDEX chat_message_held ON chat_message (space, author, held_at);
CREATE TABLE chat_label (
  space TEXT NOT NULL, subject TEXT NOT NULL, PRIMARY KEY (space, subject)) WITHOUT ROWID;
CREATE TABLE chat_repo (
  space TEXT NOT NULL, repo TEXT NOT NULL, rev TEXT NOT NULL, hash BLOB,
  PRIMARY KEY (space, repo)) WITHOUT ROWID;
";

/// Moderating conversations ([`crate::moderation`]), neither re-derivable:
///
/// - `chat_takedown`, what an admin took down in a conversation, apart
///   from `chat_label`, which its space's own labels fill anew each read:
///   a message by its `at:space/` URI, an account's messages there by its
///   DID, or the conversation by its space; by whom and when;
/// - `report.messages`, for a report of a message, it and those around it
///   as Grain held them when it was reported, as JSON
///   (`social.grain.admin.defs#reportedMessage`s), kept though they go.
const V24: &str = "
CREATE TABLE chat_takedown (
  space TEXT NOT NULL, subject TEXT NOT NULL, taken_by TEXT NOT NULL, taken_at TEXT NOT NULL,
  PRIMARY KEY (space, subject)) WITHOUT ROWID;
ALTER TABLE report ADD COLUMN messages TEXT;
";

/// A message's facets (`chat_message.facets`): its text's links, mentions
/// and tags as its record has them, as JSON; null for one with none.
const V25: &str = "
ALTER TABLE chat_message ADD COLUMN facets TEXT;
";

/// What an account chose of a conversation, for it alone, neither
/// re-derivable ([`super::chat`]):
///
/// - `chat_left`, when it left one (`leaveConvo`): out of its list and
///   count, and of what it reads there, until a message Grain holds after;
/// - `chat_muted`, those it muted (`muteConvo`), and when: no push, and out
///   of its count.
const V26: &str = "
CREATE TABLE chat_left (
  did TEXT NOT NULL, space TEXT NOT NULL, left_at TEXT NOT NULL,
  PRIMARY KEY (did, space)) WITHOUT ROWID;
CREATE TABLE chat_muted (
  did TEXT NOT NULL, space TEXT NOT NULL, muted_at TEXT NOT NULL,
  PRIMARY KEY (did, space)) WITHOUT ROWID;
";

/// Each account's log ([`super::log`], `social.grain.getLog`): what is
/// addressed to it that changed, its conversations and its notifications,
/// a row each, for its clients to know what to read again. `rev` is its
/// place in the log, never used twice, as pruning keeps the newest row;
/// `kind` its `$type` ([`super::log::Kind`]); `subject` a conversation's
/// space or the record that notified; `author` and `deleted` a message's;
/// `reason` a notification's; `at` when it was written, a row kept
/// [`super::log::KEPT`]. Nothing needs it longer: a client told of a gap
/// reads everything again.
const V27: &str = "
CREATE TABLE account_log (
  rev INTEGER PRIMARY KEY, did TEXT NOT NULL, kind TEXT NOT NULL, subject TEXT,
  author TEXT, reason TEXT, deleted INTEGER NOT NULL DEFAULT 0, at TEXT NOT NULL);
CREATE INDEX account_log_did ON account_log (did, rev);
CREATE INDEX account_log_at ON account_log (at);
";

/// What grain tells an account of moderation ([`super::moderation`]):
///
/// - `report_reporter`, each account's own reports, the newest first
///   (`social.grain.moderation.listReports`);
/// - `moderation_notice`, a moderator's decision that concerns an
///   account, as a notification to it: a report it made resolved
///   (`report-actioned`) or dismissed (`report-dismissed`), or a takedown
///   or label on it or its record given (`moderation-takedown`,
///   `moderation-labeled`) or taken back (`moderation-restored`,
///   `moderation-unlabeled`); by grain (`did`, its own DID), about the
///   record `on_uri` (none for the account itself, or for a report),
///   naming the label it was for (`label`). Its `uri` is a name no record
///   holds, `at://<grain>/com.atproto.label.record/<tid>`, as a group's
///   notice's is, and sorts by when it was written;
/// - `flag` and `flag_member`, the feature flags grain-serve gates on as
///   HUD last said them ([`super::flags`], [`crate::flags`]): a gate
///   kept for each, on for all or not, and the accounts it is on for.
///   HUD's to say again.
const V28: &str = "
CREATE INDEX report_reporter ON report (reported_by, id);
CREATE TABLE moderation_notice (
  recipient TEXT NOT NULL, uri TEXT NOT NULL, did TEXT NOT NULL, reason TEXT NOT NULL,
  on_uri TEXT, label TEXT, created_at TEXT NOT NULL, indexed_at TEXT NOT NULL,
  PRIMARY KEY (recipient, uri)) WITHOUT ROWID;
CREATE INDEX moderation_notice_uri ON moderation_notice (uri);
CREATE TABLE flag (name TEXT PRIMARY KEY, all_on INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE flag_member (
  name TEXT NOT NULL, did TEXT NOT NULL, PRIMARY KEY (name, did)) WITHOUT ROWID;
";

/// The genre feeds' galleries ([`crate::read::feed`]'s `genre`):
///
/// - `genre_tag`, the hashtags that put a gallery in each genre, written
///   here alone: a set changed is a new version, which fills
///   `gallery_genre` again;
/// - `gallery_genre`, each gallery whose description holds one of a
///   genre's tags, a row a genre, with the gallery's `sort_at` for the feed
///   to page by. Triggers on `gallery` keep it, and this version fills it
///   from what the index holds, so rebuilding the records rebuilds it.
///
/// A tag is matched as a word: `#film` and not `#filmmaker`, by its
/// letters in ASCII lower case, as the tags are written. The triggers
/// insert each genre once (`DISTINCT`) rather than leave a second to `OR
/// IGNORE`: the index writes a record with an upsert, whose conflict
/// handling takes the place of the trigger's.
const V29: &str = "
CREATE TABLE genre_tag (tag TEXT PRIMARY KEY, genre TEXT NOT NULL) WITHOUT ROWID;
INSERT INTO genre_tag (tag, genre) VALUES
  ('streetphotography', 'street'), ('streetphoto', 'street'),
  ('streetphotographer', 'street'), ('street', 'street'), ('streetlife', 'street'),
  ('streetportrait', 'street'), ('urbanphotography', 'street'), ('urban', 'street'),
  ('candid', 'street'),
  ('blackandwhite', 'bw'), ('blackandwhitephotography', 'bw'), ('blackwhite', 'bw'),
  ('bw', 'bw'), ('bnw', 'bw'), ('bwphotography', 'bw'), ('monochrome', 'bw'),
  ('monochromephotography', 'bw'),
  ('film', 'film'), ('filmphotography', 'film'), ('analog', 'film'), ('analogue', 'film'),
  ('analogphotography', 'film'), ('believeinfilm', 'film'), ('filmisnotdead', 'film'),
  ('filmfeed', 'film'), ('istillshootfilm', 'film'), ('35mm', 'film'), ('35mmfilm', 'film'),
  ('120film', 'film'), ('mediumformat', 'film'), ('ilford', 'film'), ('kodak', 'film'),
  ('portra', 'film'), ('cinestill', 'film'),
  ('landscape', 'landscape'), ('landscapephotography', 'landscape'),
  ('landscapes', 'landscape'), ('seascape', 'landscape'), ('mountains', 'landscape'),
  ('mountain', 'landscape'), ('scenery', 'landscape'), ('hiking', 'landscape'),
  ('wildlife', 'wildlife'), ('wildlifephotography', 'wildlife'), ('birds', 'wildlife'),
  ('bird', 'wildlife'), ('birding', 'wildlife'), ('birdphotography', 'wildlife'),
  ('birdwatching', 'wildlife'), ('insects', 'wildlife'),
  ('architecture', 'architecture'), ('architecturephotography', 'architecture'),
  ('building', 'architecture'), ('buildings', 'architecture'), ('brutalism', 'architecture'),
  ('brutalist', 'architecture'), ('modernism', 'architecture');

CREATE TABLE gallery_genre (
  gallery TEXT NOT NULL, genre TEXT NOT NULL, sort_at TEXT NOT NULL,
  PRIMARY KEY (gallery, genre)) WITHOUT ROWID;
CREATE INDEX gallery_genre_sort ON gallery_genre (genre, sort_at, gallery);

CREATE TRIGGER gallery_genre_insert AFTER INSERT ON gallery BEGIN
  INSERT INTO gallery_genre (gallery, genre, sort_at)
    SELECT DISTINCT NEW.uri, t.genre, min(NEW.created_at, NEW.indexed_at) FROM genre_tag t
    WHERE lower(NEW.description) || ' ' GLOB '*#' || t.tag || '[^a-z0-9_]*';
END;
CREATE TRIGGER gallery_genre_update AFTER UPDATE ON gallery BEGIN
  DELETE FROM gallery_genre WHERE gallery = OLD.uri;
  INSERT INTO gallery_genre (gallery, genre, sort_at)
    SELECT DISTINCT NEW.uri, t.genre, min(NEW.created_at, NEW.indexed_at) FROM genre_tag t
    WHERE lower(NEW.description) || ' ' GLOB '*#' || t.tag || '[^a-z0-9_]*';
END;
CREATE TRIGGER gallery_genre_delete AFTER DELETE ON gallery BEGIN
  DELETE FROM gallery_genre WHERE gallery = OLD.uri;
END;

INSERT OR IGNORE INTO gallery_genre (gallery, genre, sort_at)
  -- scans: gallery, as this version fills it once from what the index holds
  SELECT g.uri, t.genre, g.sort_at FROM gallery g, genre_tag t
  WHERE g.description LIKE '%#%'
    AND lower(g.description) || ' ' GLOB '*#' || t.tag || '[^a-z0-9_]*';
";

/// The galleries Clef-flash puts in a genre beside those their hashtags
/// do ([`crate::classify`]'s `genre`): `gallery_genre`'s `tagged`, by a
/// hashtag (each row V29 made), and `scored`, by the classifier's score
/// at or past its cutoff (`Index::scored_genres`). A row stands while
/// either holds. An edit of the gallery sets `tagged` from its hashtags
/// anew, keeping what was scored until the classifier scores it again.
const V30: &str = "
ALTER TABLE gallery_genre ADD COLUMN tagged INTEGER NOT NULL DEFAULT 1;
ALTER TABLE gallery_genre ADD COLUMN scored INTEGER NOT NULL DEFAULT 0;

DROP TRIGGER gallery_genre_update;
CREATE TRIGGER gallery_genre_update AFTER UPDATE ON gallery BEGIN
  UPDATE gallery_genre SET tagged = 0, sort_at = min(NEW.created_at, NEW.indexed_at)
    WHERE gallery = OLD.uri;
  INSERT INTO gallery_genre (gallery, genre, sort_at, tagged, scored)
    SELECT DISTINCT NEW.uri, t.genre, min(NEW.created_at, NEW.indexed_at), 1, 0
    FROM genre_tag t
    WHERE lower(NEW.description) || ' ' GLOB '*#' || t.tag || '[^a-z0-9_]*'
      AND NOT EXISTS (
        SELECT 1 FROM gallery_genre x WHERE x.gallery = NEW.uri AND x.genre = t.genre);
  UPDATE gallery_genre SET tagged = 1
    WHERE gallery = NEW.uri AND genre IN (
      SELECT t.genre FROM genre_tag t
      WHERE lower(NEW.description) || ' ' GLOB '*#' || t.tag || '[^a-z0-9_]*');
  DELETE FROM gallery_genre WHERE gallery = OLD.uri AND tagged = 0 AND scored = 0;
END;
";

/// Private accounts ([`crate::private`]), each a space of type
/// `social.grain.actor.private` keyed `self`, its authority the account
/// ([`super::private`]):
///
/// - `profile.visibility`, what an account's profile says of who sees what
///   it posts while private: `followers`, or none for `public`;
/// - `private_space`, an account's space as grain-serve last read it: when
///   Grain first held it, its authority's PDS it was last read at
///   (`host`), whether its identity changed since (`anew`), whether its
///   member list was published (`published`), and since when its PDS has
///   refused Grain (`refused_at`);
/// - `private_member`, each account its member list names, the account
///   itself among them, and whether it may `read` and `write` there;
/// - `private_record`, the records that count there, apart from the public
///   tables, as `pool_record` is: the account's galleries, items, photos,
///   their EXIF and its stories, and the favorites and comments of members
///   who may write of its records there (`subject`), each as JSON;
/// - `private_label`, what a `!takedown` label standing there hides;
/// - `private_repo`, where each writer's repo there was last read to;
/// - `follow_denied`, the follow requests each private account denied, by
///   follower, and when: a follow made after stands again
///   (`getFollowRequests`). Nothing on the network says it again.
///
/// All but `follow_denied` is read again from the spaces and profiles.
const V31: &str = "
ALTER TABLE profile ADD COLUMN visibility TEXT;
CREATE TABLE private_space (
  did TEXT PRIMARY KEY, held_at TEXT NOT NULL, host TEXT, anew INTEGER NOT NULL DEFAULT 0,
  published INTEGER NOT NULL DEFAULT 0, refused_at TEXT) WITHOUT ROWID;
CREATE INDEX private_space_anew ON private_space (anew) WHERE anew = 1;
CREATE TABLE private_member (
  account TEXT NOT NULL, did TEXT NOT NULL, read INTEGER NOT NULL, write INTEGER NOT NULL,
  PRIMARY KEY (account, did)) WITHOUT ROWID;
CREATE TABLE private_record (
  account TEXT NOT NULL, did TEXT NOT NULL, collection TEXT NOT NULL, rkey TEXT NOT NULL,
  cid TEXT NOT NULL, value TEXT NOT NULL, subject TEXT, created_at TEXT NOT NULL,
  PRIMARY KEY (account, did, collection, rkey)) WITHOUT ROWID;
CREATE TABLE private_label (
  account TEXT NOT NULL, subject TEXT NOT NULL, PRIMARY KEY (account, subject)) WITHOUT ROWID;
CREATE TABLE private_repo (
  account TEXT NOT NULL, repo TEXT NOT NULL, rev TEXT NOT NULL, hash BLOB,
  PRIMARY KEY (account, repo)) WITHOUT ROWID;
CREATE TABLE follow_denied (
  did TEXT NOT NULL, follower TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (did, follower)) WITHOUT ROWID;
";

/// What private accounts' spaces are read by ([`super::private`]): the
/// spaces each account is in (`private_member_did`), a space's records of
/// a collection by when they were made, its galleries and stories paged
/// (`private_record_created`), and the favorites and comments of each of
/// its records (`private_record_subject`).
const V32: &str = "
CREATE INDEX private_member_did ON private_member (did, account);
CREATE INDEX private_record_created ON private_record (account, collection, created_at);
CREATE INDEX private_record_subject ON private_record (account, subject, collection);
";

/// Deleting and moderating private accounts ([`super::private`]):
///
/// - `private_takedown`, what an admin took down in a private account's
///   space (`account`), apart from `private_label`, which the space's own
///   labels fill anew each read: a record by its `at:space/` URI, an
///   account's records there by its DID, or the space by its URI; by whom
///   and when. Not re-derivable;
/// - `report.records`, for a report of a record in a space, it, and for a
///   gallery the photos it places, as Grain held them when it was
///   reported, as JSON (`social.grain.admin.defs#reportedRecord`s), kept
///   though they go;
/// - `private_record_did`, an account's records in every space, which its
///   deletion plans and forgetting it read.
const V33: &str = "
CREATE TABLE private_takedown (
  account TEXT NOT NULL, subject TEXT NOT NULL, taken_by TEXT NOT NULL, taken_at TEXT NOT NULL,
  PRIMARY KEY (account, subject)) WITHOUT ROWID;
ALTER TABLE report ADD COLUMN records TEXT;
CREATE INDEX private_record_did ON private_record (did, account);
";

/// The feeds' private galleries ([`crate::read::private`]): each
/// account's favorites in every space by when made (`private_record_by`),
/// which For You starts from and follows to what else they favorited.
const V34: &str = "
CREATE INDEX private_record_by ON private_record (did, collection, created_at);
";

/// A story's alt text (`story.alt`), as its record has it; null for one
/// with none, as every story before December 2026 is.
const V35: &str = "
ALTER TABLE story ADD COLUMN alt TEXT;
";

/// A story's links (`story.links`), as its record has them: the accounts,
/// galleries and places its stickers open; null for one with none, as
/// every story before December 2026 is. The accounts it mentions are in
/// `mention`, as a comment's and a gallery's are, kept by triggers on
/// `story`: a link's `did`, once a story, however many stickers name it.
const V36: &str = "
ALTER TABLE story ADD COLUMN links TEXT;

CREATE TRIGGER story_mention_insert AFTER INSERT ON story BEGIN
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(l.value, '$.did'), NEW.uri
    FROM json_each(CASE WHEN json_valid(NEW.links) AND json_type(NEW.links) = 'array'
      THEN NEW.links END) l
    WHERE l.type = 'object' AND json_type(l.value, '$.did') = 'text';
END;
CREATE TRIGGER story_mention_update AFTER UPDATE ON story BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
  INSERT OR IGNORE INTO mention (did, uri)
    SELECT json_extract(l.value, '$.did'), NEW.uri
    FROM json_each(CASE WHEN json_valid(NEW.links) AND json_type(NEW.links) = 'array'
      THEN NEW.links END) l
    WHERE l.type = 'object' AND json_type(l.value, '$.did') = 'text';
END;
CREATE TRIGGER story_mention_delete AFTER DELETE ON story BEGIN
  DELETE FROM mention WHERE uri = OLD.uri;
END;
";

/// Reading a private account's space by what changed ([`crate::private::sync`]):
/// of each `private_space`, where its member list was read to in the
/// account's own repo there (`members_rev`, and `members_hash`, the repo's
/// set hash there, to read its writes since from), whether that list names
/// Grain's moderation account writing (`moderated`), the space's revision
/// its writers were read to (`space_rev`), and whether a `!takedown` label
/// read there lapses (`lapsing`), to read its labels again each time. All
/// read again: a space with none is read whole.
const V37: &str = "
ALTER TABLE private_space ADD COLUMN members_rev TEXT;
ALTER TABLE private_space ADD COLUMN members_hash BLOB;
ALTER TABLE private_space ADD COLUMN moderated INTEGER NOT NULL DEFAULT 0;
ALTER TABLE private_space ADD COLUMN space_rev TEXT;
ALTER TABLE private_space ADD COLUMN lapsing INTEGER NOT NULL DEFAULT 0;
";

/// A gallery's languages (`gallery.langs`), as its record has them; null
/// for one with none, as every gallery before December 2026 is.
const V38: &str = "
ALTER TABLE gallery ADD COLUMN langs TEXT;
";

/// A story's clip (`story.video`), as its record has it; null for a
/// photo's, as every story before December 2026 is. And the clips
/// grain-serve gave Bunny Stream to play ([`crate::video`]): each by its
/// story's URI (`at://`, or `at:space/` for a private account's) and
/// author, the clip's CID (`file`), the video Bunny keeps it as (`guid`,
/// what its webhook names), what Bunny last said of it (`status`, as of
/// `status_at`, its webhook's `Timestamp`), whether it plays (`playable`:
/// from the first status 3 or 4 on), the MP4 it has for a player with no
/// HLS (`mp4`, as `play_720p.mp4`) and its length in milliseconds as Bunny
/// measured it (`length`). And the videos at Bunny to delete there
/// (`video_delete`): each by its GUID, kept until Bunny says it is gone,
/// with how many times deleting it failed (`tries`) and when it is tried
/// again (`due`, in microseconds since the epoch), so no video a story
/// left is kept and paid for when a call fails or grain-serve stops.
const V39: &str = "
ALTER TABLE story ADD COLUMN video TEXT;

CREATE TABLE story_video (
  uri TEXT PRIMARY KEY,
  did TEXT NOT NULL,
  file TEXT NOT NULL,
  guid TEXT NOT NULL,
  status INTEGER,
  status_at TEXT,
  playable INTEGER NOT NULL DEFAULT 0,
  mp4 TEXT,
  length INTEGER,
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX story_video_guid ON story_video (guid);
CREATE INDEX story_video_did ON story_video (did);

CREATE TABLE video_delete (
  guid TEXT PRIMARY KEY,
  tries INTEGER NOT NULL DEFAULT 0,
  due INTEGER NOT NULL
);
CREATE INDEX video_delete_due ON video_delete (due);
";

/// Checks against lists of known CSAM ([`crate::csam`],
/// [`super::csam`]): each image blob's PDQ hash, by its CID and its part
/// (0 for a picture; a video's keyframes by their order), with when it was
/// hashed, when the service last answered for it (`scanned_at`), the
/// service it matched then, if it did (`matched_by`, by its name; null for
/// no match, or before it is first answered), and when
/// it is next sent (`due_at`); the records that carry each blob
/// (`csam_subject`); how far the sweep of the index's images has come
/// (`csam_sweep`), each source it reads by the key it read last and when
/// it was done, null while it is read; and `report.hold`, a report that
/// holds its subject out of view while it is open, which a match files,
/// with the partial index every read's check of it asks.
const V40: &str = "
CREATE TABLE csam_scan (
  cid TEXT NOT NULL, part INTEGER NOT NULL, pdq TEXT NOT NULL, hashed_at TEXT NOT NULL,
  scanned_at TEXT, matched_by TEXT, due_at TEXT NOT NULL,
  PRIMARY KEY (cid, part)) WITHOUT ROWID;
CREATE INDEX csam_scan_due ON csam_scan (due_at);
CREATE TABLE csam_subject (
  cid TEXT NOT NULL, uri TEXT NOT NULL, did TEXT NOT NULL,
  PRIMARY KEY (cid, uri)) WITHOUT ROWID;
CREATE TABLE csam_sweep (
  source TEXT PRIMARY KEY, after TEXT NOT NULL, done_at TEXT) WITHOUT ROWID;
ALTER TABLE report ADD COLUMN hold INTEGER NOT NULL DEFAULT 0;
CREATE INDEX report_held ON report (subject_uri) WHERE hold = 1 AND status = 'open';
";

/// The latest word of each labeler grain follows on each subject and
/// value it takes ([`super::labeler`]).
const V41: &str = "
CREATE TABLE network_label (
  uri TEXT NOT NULL, val TEXT NOT NULL, src TEXT NOT NULL, cid TEXT,
  neg INTEGER NOT NULL DEFAULT 0, cts TEXT NOT NULL, exp TEXT,
  PRIMARY KEY (uri, val, src)) WITHOUT ROWID;
";

/// The checks of stories' clips ([`crate::clip::CHECKS`]): by the clip's
/// CID and the check's name, when it passed the clip (`passed_at`; null
/// while it waits, or once it held it), or refused it, as one ffmpeg could
/// not read (`refused_at`). A clip is served once every check passed it.
const V42: &str = "
CREATE TABLE clip_check (
  cid TEXT NOT NULL, name TEXT NOT NULL, passed_at TEXT, refused_at TEXT,
  PRIMARY KEY (cid, name)) WITHOUT ROWID;
";

/// The clips' pass of the sweep ([`super::csam::CLIPS`]), apart from the
/// images' and the newest first: public stories with a clip by when they
/// were made (`story_clip`), and the stories in private accounts' spaces
/// (`private_record_story`). The images' pass no longer reads clips, so
/// where its source of them (`clip`, by URI) stood is dropped.
const V43: &str = "
CREATE INDEX story_clip ON story (created_at) WHERE video IS NOT NULL;
CREATE INDEX private_record_story ON private_record (created_at)
  WHERE collection = 'social.grain.story';
DELETE FROM csam_sweep WHERE source = 'clip';
";

/// What the classifiers decide of their own ([`super::classify`]): why
/// grain gave a label automatically (`label.reason`: `<classifier>:
/// <signal> <score>`, or `bridged`; null for a person's), and the labels
/// grain gives a story in a private account's space
/// (`private_content_label`, by its `at:space/` URI, in `account`'s
/// space), kept as `label` keeps grain's own, a negation a later row, but
/// never served to anyone: a label anyone may query would say the record
/// exists. They go with the story, or the space.
const V44: &str = "
ALTER TABLE label ADD COLUMN reason TEXT;
CREATE TABLE private_content_label (
  id INTEGER PRIMARY KEY AUTOINCREMENT, account TEXT NOT NULL, uri TEXT NOT NULL,
  val TEXT NOT NULL, neg INTEGER NOT NULL DEFAULT 0, cts TEXT NOT NULL, reason TEXT);
CREATE INDEX private_content_label_uri ON private_content_label (uri, val, cts);
CREATE INDEX private_content_label_account ON private_content_label (account);
";

/// The stories new to the index held from all but their authors while
/// the classifiers score them ([`super::classify`]): each by its URI,
/// public or `at:space/`, with its author and until when, the stories
/// still held after that by when, to be scored again.
const V45: &str = "
CREATE TABLE story_hold (
  uri TEXT PRIMARY KEY, did TEXT NOT NULL, until TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX story_hold_until ON story_hold (until);
";

/// What grain did of its own, newest first, for its operator to read and
/// undo ([`super::automatic`]): the labels it gave automatically
/// (`label_automatic`, those with a reason) and in private accounts'
/// spaces (`private_content_label_cts`), and the holds known-CSAM matches
/// filed (`report_hold`).
const V46: &str = "
CREATE INDEX label_automatic ON label (cts) WHERE reason IS NOT NULL;
CREATE INDEX private_content_label_cts ON private_content_label (cts);
CREATE INDEX report_hold ON report (created_at) WHERE hold = 1;
";

/// Close friends ([`crate::private::Kind::CloseFriends`]), each account's a
/// space of type `social.grain.closeFriends` keyed `self`, kept as a
/// private account's is, by the same code ([`super::private`]), in tables
/// of its own, each as its `private_` namesake is after V31 to V43:
///
/// - `friends_space`, an account's close friends' space as grain-serve
///   last read it, and where that read came to;
/// - `friends_member`, the account and each friend its member list names,
///   writing and not reading: the list itself, read again from the space;
/// - `friends_record`, the records that count there: the account's
///   stories, and its and its friends' favorites and comments of them;
/// - `friends_label`, what a `!takedown` label standing there hides;
/// - `friends_repo`, where each writer's repo there was last read to;
/// - `friends_takedown`, what an admin took down there, which nothing
///   reads again.
///
/// A second set of tables rather than a column on the first naming the
/// kind of space, for what each costs. The `private_` tables are `WITHOUT
/// ROWID`, keyed by their account, so a kind in their keys means making
/// each again and copying prod's rows across (a migration may not drop
/// them: only the index lists the spaces Grain holds, and
/// `private_takedown` is read from nowhere), and every index and every
/// statement over them, feeds among them, would begin with a kind, each
/// plan to be checked anew. And a statement that left the kind out would
/// show a close friends story to every follower a private account
/// approved: apart, one that names the wrong table shows nothing. These
/// cost nothing of what is kept already: no row moves, no plan of a
/// private account's reads changes, and close friends' reads are planned
/// as theirs are, over the same indexes under these names (less
/// `private_record_by`, which only galleries' For You reads).
///
/// The labels grain gives a story there are in `private_content_label`
/// with a private account's: each is named by its story's `at:space/`
/// URI, which says the kind.
///
/// All but `friends_takedown` is read again from the spaces.
const V47: &str = "
CREATE TABLE friends_space (
  did TEXT PRIMARY KEY, held_at TEXT NOT NULL, host TEXT, anew INTEGER NOT NULL DEFAULT 0,
  published INTEGER NOT NULL DEFAULT 0, refused_at TEXT, members_rev TEXT, members_hash BLOB,
  moderated INTEGER NOT NULL DEFAULT 0, space_rev TEXT, lapsing INTEGER NOT NULL DEFAULT 0)
  WITHOUT ROWID;
CREATE INDEX friends_space_anew ON friends_space (anew) WHERE anew = 1;
CREATE TABLE friends_member (
  account TEXT NOT NULL, did TEXT NOT NULL, read INTEGER NOT NULL, write INTEGER NOT NULL,
  PRIMARY KEY (account, did)) WITHOUT ROWID;
CREATE INDEX friends_member_did ON friends_member (did, account);
CREATE TABLE friends_record (
  account TEXT NOT NULL, did TEXT NOT NULL, collection TEXT NOT NULL, rkey TEXT NOT NULL,
  cid TEXT NOT NULL, value TEXT NOT NULL, subject TEXT, created_at TEXT NOT NULL,
  PRIMARY KEY (account, did, collection, rkey)) WITHOUT ROWID;
CREATE INDEX friends_record_created ON friends_record (account, collection, created_at);
CREATE INDEX friends_record_subject ON friends_record (account, subject, collection);
CREATE INDEX friends_record_did ON friends_record (did, account);
CREATE INDEX friends_record_story ON friends_record (created_at)
  WHERE collection = 'social.grain.story';
CREATE TABLE friends_label (
  account TEXT NOT NULL, subject TEXT NOT NULL, PRIMARY KEY (account, subject)) WITHOUT ROWID;
CREATE TABLE friends_repo (
  account TEXT NOT NULL, repo TEXT NOT NULL, rev TEXT NOT NULL, hash BLOB,
  PRIMARY KEY (account, repo)) WITHOUT ROWID;
CREATE TABLE friends_takedown (
  account TEXT NOT NULL, subject TEXT NOT NULL, taken_by TEXT NOT NULL, taken_at TEXT NOT NULL,
  PRIMARY KEY (account, subject)) WITHOUT ROWID;
";

/// How Grain is used ([`super::usage`], `social.grain.admin.getUsage`):
///
/// - `usage_call`, the requests grain-serve answered each UTC day
///   (`YYYY-MM-DD`) by the route each matched, and those it failed (5xx),
///   kept for good: a row a route a day;
/// - `usage_account`, each account that called a method signed in each
///   day, kept 30 days, and gone with the account ([`super::KEPT_FOR`]);
/// - `flag_change`, who each feature flag was on for from when
///   grain-serve saw it change (`at`): on for all, and the number of
///   accounts it named, kept for good, the only record of when a flag
///   went on;
/// - the indexes the report counts records by the day they were made with.
const V48: &str = "
CREATE TABLE usage_call (
  day TEXT NOT NULL, route TEXT NOT NULL, calls INTEGER NOT NULL, failed INTEGER NOT NULL,
  PRIMARY KEY (day, route)) WITHOUT ROWID;
CREATE TABLE usage_account (
  day TEXT NOT NULL, method TEXT NOT NULL, did TEXT NOT NULL,
  PRIMARY KEY (day, method, did)) WITHOUT ROWID;
CREATE INDEX usage_account_did ON usage_account (did);
CREATE TABLE flag_change (
  name TEXT NOT NULL, at TEXT NOT NULL, all_on INTEGER NOT NULL, accounts INTEGER NOT NULL,
  PRIMARY KEY (name, at)) WITHOUT ROWID;
CREATE INDEX profile_created ON profile (created_at);
CREATE INDEX favorite_created ON favorite (created_at);
CREATE INDEX comment_created ON comment (created_at);
CREATE INDEX follow_created ON follow (created_at);
";

/// What waits, for `/metrics` to gauge ([`super::queues`]): when each check
/// of a story's clip began to wait on it (`clip_check.waited_at`) and when
/// one held it, as a frame matched (`held_at`), so that a clip waiting is
/// told from one held; and the partial indexes that pick out those waiting
/// (`clip_check_waiting`) and the videos Bunny Stream has yet to make
/// playable, less those it failed (`story_video_waiting`). A clip waiting
/// as this version runs is said to wait from then; one a check held, by a
/// match kept in `csam_scan`, is held from then.
const V49: &str = "
ALTER TABLE clip_check ADD COLUMN waited_at TEXT;
ALTER TABLE clip_check ADD COLUMN held_at TEXT;
UPDATE clip_check SET held_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  WHERE passed_at IS NULL AND refused_at IS NULL
    AND EXISTS (SELECT 1 FROM csam_scan s WHERE s.cid = clip_check.cid AND s.matched_by IS NOT NULL);
UPDATE clip_check SET waited_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  WHERE passed_at IS NULL AND refused_at IS NULL AND held_at IS NULL;
CREATE INDEX clip_check_waiting ON clip_check (waited_at)
  WHERE passed_at IS NULL AND refused_at IS NULL AND held_at IS NULL;
CREATE INDEX story_video_waiting ON story_video (created_at)
  WHERE playable = 0 AND status IS NOT 5;
";

/// Reactions to conversations' messages ([`super::chat`]), re-derivable
/// from their spaces as `chat_message` is: each one's author and key, the
/// message it is to by its `at:space/` URI (`message`), its emoji
/// (`value`), and when Grain first held it.
const V50: &str = "
CREATE TABLE chat_reaction (
  space TEXT NOT NULL, author TEXT NOT NULL, rkey TEXT NOT NULL, cid TEXT NOT NULL,
  message TEXT NOT NULL, value TEXT NOT NULL, held_at TEXT NOT NULL,
  PRIMARY KEY (space, author, rkey)) WITHOUT ROWID;
CREATE INDEX chat_reaction_message ON chat_reaction (space, message);
";

/// Zines ([`super::records::Zine`]), re-derivable as every record is: the
/// cover and spreads as their record has them, read by their author, the
/// latest first.
const V51: &str = "
CREATE TABLE zine (
  uri TEXT PRIMARY KEY, cid TEXT NOT NULL, did TEXT NOT NULL, indexed_at TEXT NOT NULL,
  title TEXT NOT NULL, cover TEXT NOT NULL, spreads TEXT NOT NULL, labels TEXT,
  created_at TEXT NOT NULL);
CREATE INDEX zine_did ON zine (did, created_at);
";

/// Home opens on For You: the pins saved before it with the defaults of
/// then first, Recent, Following and For You in either order as pinning a
/// first feed saved them, start For You, Following, Recent, what was
/// pinned after them as it was. Pins put in another order stay as chosen.
const V52: &str = "
UPDATE preference
SET value = (
    SELECT json_group_array(json(j.value) ORDER BY
      CASE WHEN j.key >= 3 THEN j.key
        ELSE CASE json_extract(j.value, '$.id') WHEN 'foryou' THEN 0 WHEN 'following' THEN 1
          ELSE 2 END END)
    FROM json_each(preference.value) j),
  updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE key = 'pinnedFeeds'
  AND json_extract(value, '$[0].id') = 'recent'
  AND ((json_extract(value, '$[1].id') = 'following' AND json_extract(value, '$[2].id') = 'foryou')
    OR (json_extract(value, '$[1].id') = 'foryou' AND json_extract(value, '$[2].id') = 'following'))
  -- scans: preference, as this version reorders it once
  ;
";

/// The galleries each account saw in its feeds ([`super::seen`]): who
/// (`did`), which, a public one or by its `at:space/` URI (`subject`), and
/// when, a row a visit. Found by account and gallery, and by age, to let
/// go of the old.
const V53: &str = "
CREATE TABLE gallery_seen (
  did TEXT NOT NULL, subject TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (did, subject, created_at)) WITHOUT ROWID;
CREATE INDEX gallery_seen_created ON gallery_seen (created_at);
";

/// Recent unpinned where V52 put it third: Home's tabs for those accounts
/// are For You and Following, as a new account's are, and what they pinned
/// after, and Recent is pinned again from My feeds. The rows are those V52
/// moved on grain.social, by the time it wrote, as no row since says it was
/// changed; pins any of them changed since, and For You, Following, Recent
/// as others chose it, stay.
const V54: &str = "
UPDATE preference
SET value = json_remove(value, '$[2]'), updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE key = 'pinnedFeeds' AND updated_at = '2026-12-19T21:51:30.679Z'
  AND json_extract(value, '$[0].id') = 'foryou'
  AND json_extract(value, '$[1].id') = 'following'
  AND json_extract(value, '$[2].id') = 'recent'
  -- scans: preference, as this version unpins it once
  ;
";

/// The face a zine's words are set in ([`super::records::Zine`]'s `font`),
/// none for those kept before: no zine named one then.
const V55: &str = "
ALTER TABLE zine ADD COLUMN font TEXT;
";

/// For You and the unread count read favorites from their indexes, not
/// the table, where nearly every row read is one more page to read: who
/// else favorited the viewer's favorites, and when (`favorite_subject`,
/// read in the order it was), and each favorite of those, of what, when
/// and its URI (`favorite_did_subject`); and of an account's galleries,
/// stories and comments and of it, only the favorites and follows the
/// index held since it last looked at its notifications
/// (`favorite_subject_indexed`, `follow_subject_indexed`).
const V56: &str = "
DROP INDEX favorite_subject;
CREATE INDEX favorite_subject ON favorite (subject, did, created_at);
DROP INDEX favorite_did_subject;
CREATE INDEX favorite_did_subject ON favorite (did, subject, created_at, uri);
CREATE INDEX favorite_subject_indexed ON favorite (subject, indexed_at);
CREATE INDEX follow_subject_indexed ON follow (subject, indexed_at);
";

/// A group's posts on redth.at ([`crate::groups::sync`]), from its forum
/// space (`at.redth.forum`), re-derivable from it: on `group_view`, the
/// space, where Grain reads one (`forum`), whether its policy lets anyone
/// read it (`forum_public`), whether Grain reads it as the group, and so
/// hears of its changes (`forum_as_group`), and whether the group lists a
/// forum Grain may not read, members-only and its session not granted it
/// (`forum_unread`); and `forum_post`, each writer's posts there that hold
/// pictures, by author and key, the record as JSON, the latest first by
/// when it says it was made.
const V57: &str = "
ALTER TABLE group_view ADD COLUMN forum TEXT;
ALTER TABLE group_view ADD COLUMN forum_public INTEGER NOT NULL DEFAULT 0;
ALTER TABLE group_view ADD COLUMN forum_as_group INTEGER NOT NULL DEFAULT 0;
ALTER TABLE group_view ADD COLUMN forum_unread INTEGER NOT NULL DEFAULT 0;
CREATE TABLE forum_post (
  group_did TEXT NOT NULL, did TEXT NOT NULL, rkey TEXT NOT NULL, cid TEXT NOT NULL,
  value TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (group_did, did, rkey)) WITHOUT ROWID;
CREATE INDEX forum_post_created ON forum_post (group_did, created_at, did, rkey);
";

/// A group's pool is public or members-only as its policy says, the
/// Atmosphere Groups way, not as Grain kept it: `group_view.pool_public`,
/// whether its policy lets anyone read it (`publicRead`), and
/// `pool_as_group`, whether Grain reads it as the group, and so hears of
/// its changes, else as anyone, both read again from its host. The pools
/// Grain reads now it reads as the group. `group_galleries`, the gallery
/// mode Grain kept itself, goes: an admin now sets the pool's policy at
/// its host (`social.grain.group.setGalleryMode`).
const V58: &str = "
ALTER TABLE group_view ADD COLUMN pool_public INTEGER NOT NULL DEFAULT 0;
ALTER TABLE group_view ADD COLUMN pool_as_group INTEGER NOT NULL DEFAULT 0;
UPDATE group_view SET pool_as_group = 1 WHERE pool IS NOT NULL
  -- scans: group_view, as this version fills it once from what the index holds
  ;
DROP TABLE group_galleries;
";

/// A profile's links ([`super::records::Profile`]'s `links`), as JSON, none
/// for those kept before: no profile had any then.
const V59: &str = "
ALTER TABLE profile ADD COLUMN links TEXT;
";
