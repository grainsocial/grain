//! What waits and what failed, as `/metrics` tells an operator of it
//! ([`crate::telemetry`]): stories' clips the checks have yet to clear,
//! clips Bunny Stream has yet to make playable, the moderation inbox as
//! `listReports` counts it, and what a threshold of reports hid pending a
//! person, each read from the index as it is scraped ([`Index::queues`]);
//! and the failures of the clips' checks and of Bunny Stream, and the
//! clips a check held, counted as they happen ([`Counts`]).
//!
//! Counts and ages alone: nothing names an account, a record, a blob or
//! what it says, child safety above all, whose items are a number and no
//! more.

use super::Index;
use super::automatic::{HIDE, THRESHOLD_REASON};
use super::moderation::{KINDS, appeal, standing};
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// A queue: how many wait in it, and how long the oldest of them has, in
/// seconds; 0 for none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Waiting {
    pub count: u64,
    pub oldest: f64,
}

impl Waiting {
    /// One more waiting, for `age` seconds.
    fn add(&mut self, age: f64) {
        self.count += 1;
        self.oldest = self.oldest.max(age);
    }
}

/// What waits, as the index has it now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Queues {
    /// Stories' clips a check of [`crate::clip::CHECKS`] waits on, neither
    /// passed, refused nor held, that a story the index holds still
    /// carries, from when the first check took each up.
    pub clips: Waiting,
    /// Clips given to Bunny Stream that it has yet to say play, less those
    /// it said failed, from when each was given.
    pub videos: Waiting,
    /// The reports open of each of [`KINDS`], in its order, from when each
    /// was made.
    pub reports: [Waiting; 3],
    /// The reports open about the safety of a child, a known-CSAM match's
    /// holds among them ([`grain::labels::child_safety`]).
    pub child_safety: u64,
    /// The records a threshold of reports hid (`!hide`,
    /// [`super::automatic`]) whose label stands and a report of which is
    /// open: a person is yet to decide them. From when each was hidden.
    pub hidden: Waiting,
}

/// SQL for the seconds since the time `at`, as the index writes times.
fn age(at: &str) -> String {
    format!("(julianday('now') - julianday({at})) * 86400.0")
}

impl Index {
    /// What waits, as `/metrics` gauges it: each an indexed read of the
    /// few rows waiting, so that a scrape stays well within its time.
    pub fn queues(&self) -> rusqlite::Result<Queues> {
        let db = self.db.lock().unwrap();
        let (reports, child_safety) = reports(&db)?;
        Ok(Queues {
            clips: clips(&db)?,
            videos: videos(&db)?,
            reports,
            child_safety,
            hidden: hidden(&db)?,
        })
    }
}

/// The clips waiting on a check, by `clip_check_waiting`, each counted
/// once whatever checks wait on it, and only while a story the index
/// holds carries it (`csam_subject`): one whose story went while it
/// waited is not waited on.
fn clips(db: &Connection) -> rusqlite::Result<Waiting> {
    let sql = format!(
        "SELECT cid, coalesce({}, 0) FROM clip_check INDEXED BY clip_check_waiting
         WHERE passed_at IS NULL AND refused_at IS NULL AND held_at IS NULL",
        age("waited_at")
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))?;
    let mut ages: HashMap<String, f64> = HashMap::new();
    for row in rows {
        let (cid, age) = row?;
        let oldest = ages.entry(cid).or_insert(age);
        *oldest = oldest.max(age);
    }
    let mut waiting = Waiting::default();
    let sql = "SELECT uri FROM csam_subject WHERE cid = ?1";
    let mut subjects = db.prepare_cached(sql)?;
    for (cid, age) in ages {
        let uris = subjects.query_map([&cid], |r| r.get::<_, String>(0))?;
        let uris: Vec<String> = uris.collect::<rusqlite::Result<_>>()?;
        for uri in uris {
            let blobs = super::csam::blobs_of(db, &uri)?;
            if blobs.iter().any(|b| b.clip && b.cid == cid) {
                waiting.add(age.max(0.0));
                break;
            }
        }
    }
    Ok(waiting)
}

/// The videos at Bunny Stream not yet playable, by `story_video_waiting`.
fn videos(db: &Connection) -> rusqlite::Result<Waiting> {
    let sql = format!(
        "SELECT count(*), coalesce({}, 0) FROM story_video INDEXED BY story_video_waiting
         WHERE playable = 0 AND status IS NOT 5
         -- scans: story_video, only those not yet playable, by story_video_waiting",
        age("min(created_at)")
    );
    db.prepare_cached(&sql)?.query_row([], |r| {
        Ok(Waiting {
            count: r.get::<_, i64>(0)? as u64,
            oldest: r.get::<_, f64>(1)?.max(0.0),
        })
    })
}

/// The reports open, of each kind ([`KINDS`]: a person's, an appeal, a
/// hold), as `listReports` tells them apart, and how many of them are
/// about the safety of a child.
fn reports(db: &Connection) -> rusqlite::Result<([Waiting; 3], u64)> {
    let sql = format!(
        "SELECT r.hold, {}, r.label, r.reason_type, {} FROM report r WHERE r.status = 'open'",
        appeal("r"),
        age("r.created_at")
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, bool>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
        ))
    })?;
    let (mut kinds, mut child_safety) = ([Waiting::default(); 3], 0);
    for row in rows {
        let (hold, appealed, label, reason_type, age) = row?;
        let kind = match (hold, appealed) {
            (true, _) => "hold",
            (false, true) => "appeal",
            (false, false) => "report",
        };
        let at = KINDS.iter().position(|k| *k == kind).expect("a kind");
        kinds[at].add(age.max(0.0));
        if grain::labels::child_safety(&label, reason_type.as_deref()) {
            child_safety += 1;
        }
    }
    Ok((kinds, child_safety))
}

/// The records a threshold of reports hid whose `!hide` stands, of those
/// an open report is of: read through the open reports, by `report_status`,
/// then each one's labels, by `label_uri`.
fn hidden(db: &Connection) -> rusqlite::Result<Waiting> {
    let sql = format!(
        "SELECT count(*), coalesce({}, 0) FROM label l
         WHERE l.uri IN (SELECT subject_uri FROM report WHERE status = 'open')
           AND l.val = ?1 AND l.reason LIKE ?2 AND {}",
        age("min(l.cts)"),
        standing("l", "?3")
    );
    let threshold = format!("{THRESHOLD_REASON}:%");
    let now = grain::keys::now_iso();
    db.prepare_cached(&sql)?
        .query_row(params![HIDE, threshold, now], |r| {
            Ok(Waiting {
                count: r.get::<_, i64>(0)? as u64,
                oldest: r.get::<_, f64>(1)?.max(0.0),
            })
        })
}

/// Why a check of a story's clip failed, rather than said anything of it,
/// as `grain_clip_checks_failures_total` counts it by [`ClipFailure::name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipFailure {
    /// Its frames could not be read: its copy not made, as its PDS or
    /// space did not give it, or ffmpeg not run. Read again later.
    Frames,
    /// ffmpeg could not read it within its limits, or found no frame to
    /// hash: refused, never served.
    Unreadable,
    /// The service of known CSAM did not answer for its hashes, which are
    /// sent again.
    Service,
}

impl ClipFailure {
    /// Each, in order.
    pub const ALL: [ClipFailure; 3] = [
        ClipFailure::Frames,
        ClipFailure::Unreadable,
        ClipFailure::Service,
    ];

    /// Its `reason`.
    pub fn name(self) -> &'static str {
        match self {
            ClipFailure::Frames => "frames",
            ClipFailure::Unreadable => "unreadable",
            ClipFailure::Service => "service",
        }
    }
}

/// What failed at Bunny Stream, as `grain_stream_failures_total` counts it
/// by [`StreamFailure::name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFailure {
    /// Giving it a clip: making the video or uploading it.
    Upload,
    /// Bunny said it failed to make a clip's video (status 5).
    Encode,
    /// Reading what it made of a finished video.
    Read,
    /// Deleting a video there, tried again later.
    Delete,
}

impl StreamFailure {
    /// Each, in order.
    pub const ALL: [StreamFailure; 4] = [
        StreamFailure::Upload,
        StreamFailure::Encode,
        StreamFailure::Read,
        StreamFailure::Delete,
    ];

    /// Its `reason`.
    pub fn name(self) -> &'static str {
        match self {
            StreamFailure::Upload => "upload",
            StreamFailure::Encode => "encode",
            StreamFailure::Read => "read",
            StreamFailure::Delete => "delete",
        }
    }
}

/// What failed, and the clips held, since the server started, counted as
/// each happens, for `/metrics`.
#[derive(Debug, Default)]
pub struct Counts {
    clip_failures: [AtomicU64; 3],
    clips_held: AtomicU64,
    stream_failures: [AtomicU64; 4],
}

impl Counts {
    /// That a check of a story's clip failed, as `why` says.
    pub fn clip_check_failed(&self, why: ClipFailure) {
        self.clip_failures[why as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// That a check held a story's clip anew, as a frame of it matched.
    pub fn clip_held(&self) {
        self.clips_held.fetch_add(1, Ordering::Relaxed);
    }

    /// That something at Bunny Stream failed, as `why` says.
    pub fn stream_failed(&self, why: StreamFailure) {
        self.stream_failures[why as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// How often a check of a clip failed for `why`.
    pub fn clip_check_failures(&self, why: ClipFailure) -> u64 {
        self.clip_failures[why as usize].load(Ordering::Relaxed)
    }

    /// How many clips a check held.
    pub fn clips_held(&self) -> u64 {
        self.clips_held.load(Ordering::Relaxed)
    }

    /// How often something at Bunny Stream failed for `why`.
    pub fn stream_failures(&self, why: StreamFailure) -> u64 {
        self.stream_failures[why as usize].load(Ordering::Relaxed)
    }
}
