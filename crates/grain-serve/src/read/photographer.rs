//! A year's photographer type, and the part its account plays on Grain,
//! as the `type` slide of its year ([`super::wrapped`]) shows them.
//!
//! Each is one of [`SIGNALS`]: what the year's photos were shot with or
//! how they look (a type), or how the account shared them (a role), each a
//! number of its year. A type names a year only where it holds of
//! [`Signal::least`] of its photos, so what the slide says is plain to
//! see; of those that do, and of the roles, the one the account stands
//! highest on among everyone on Grain is its own, where it stands above
//! [`ABOVE`] of them.
//!
//! Where everyone stands is ranked once in a while, not on each request
//! ([`rank_year`]): each signal's cutoffs at every hundredth of the
//! accounts whose year holds [`MINIMUM`] photos, kept in `year_rank`.
//! [`start`] ranks the running year every [`EVERY`], and a year before it
//! once more through January, as its last galleries arrive; any year not
//! yet ranked, once.

use super::Reader;
use super::feed::listed;
use super::wrapped::{FIRST, MINIMUM, Year, aperture_of, whole};
use crate::cdn::Cdn;
use crate::index::Index;
use crate::index::records::Json as Kept;
use rusqlite::{Connection, params};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// How often the running year is ranked again.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// The share of accounts on Grain an account must stand above on a
/// signal for it to be its type or its role.
pub const ABOVE: f64 = 0.75;

/// The fewest photos a share is taken of: of fewer, it says nothing.
const FEWEST: usize = 5;

/// What a signal says of an account's year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What the photos were shot with, or how they look.
    Type,
    /// How the account shared them.
    Role,
}

/// A signal: its key, as `year_rank` keeps it, the name it gives a year,
/// whether a type or a role, the least it must be of a type's year, and
/// what it says, of `my` photos (`my ` or nothing), with its value.
pub struct Signal {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub least: f64,
    pub says: fn(f64, &str) -> String,
}

/// A share as words write it: `56%`.
fn pct(v: f64) -> String {
    format!("{}%", (v * 100.0).round())
}

/// Each signal, in the order [`Signals::values`] holds them.
pub const SIGNALS: [Signal; 20] = [
    Signal {
        key: "wide",
        name: "Wide Wanderer",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at 24mm or wider", pct(v)),
    },
    Signal {
        key: "street",
        name: "Street Shooter",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at 28 to 40mm", pct(v)),
    },
    Signal {
        key: "natural",
        name: "Natural Eye",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at around 50mm", pct(v)),
    },
    Signal {
        key: "portrait",
        name: "Portrait Hunter",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at 85 to 135mm", pct(v)),
    },
    Signal {
        key: "long",
        name: "Long Lens",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos past 135mm", pct(v)),
    },
    Signal {
        key: "phone",
        name: "Phone First",
        kind: Kind::Type,
        least: 0.6,
        says: |v, my| format!("{} of {my}photos on a phone", pct(v)),
    },
    Signal {
        key: "bokeh",
        name: "Bokeh Lover",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at f/2 or wider", pct(v)),
    },
    Signal {
        key: "sharp",
        name: "Everything Sharp",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos at f/8 or narrower", pct(v)),
    },
    Signal {
        key: "night",
        name: "Night Owl",
        kind: Kind::Type,
        least: 0.3,
        says: |v, my| format!("{} of {my}photos at ISO 3200 or higher", pct(v)),
    },
    Signal {
        key: "pano",
        name: "Panorama Person",
        kind: Kind::Type,
        least: 0.25,
        says: |v, my| format!("{} of {my}photos at 2:1 or wider", pct(v)),
    },
    Signal {
        key: "vertical",
        name: "Vertical Viewer",
        kind: Kind::Type,
        least: 0.7,
        says: |v, my| format!("{} of {my}photos in portrait", pct(v)),
    },
    Signal {
        key: "archivist",
        name: "Archivist",
        kind: Kind::Type,
        least: 0.4,
        says: |v, my| format!("{} of {my}photos taken in an earlier year", pct(v)),
    },
    Signal {
        key: "globe",
        name: "Globetrotter",
        kind: Kind::Type,
        least: 3.0,
        says: |v, _| format!("Photos from {v} countries"),
    },
    Signal {
        key: "story",
        name: "Storyteller",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("{v:.1} photos per gallery"),
    },
    Signal {
        key: "single",
        name: "One-Frame",
        kind: Kind::Role,
        least: 0.0,
        says: |v, my| format!("{} of {my}galleries are one photo", pct(v)),
    },
    Signal {
        key: "crowd",
        name: "Crowd Favorite",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("{v:.1} favorites per gallery"),
    },
    Signal {
        key: "talk",
        name: "Conversation Starter",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("{v:.1} comments per gallery"),
    },
    Signal {
        key: "given",
        name: "Generous Eye",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("{} favorites given", super::wrapped::thousands(v as i64)),
    },
    Signal {
        key: "diary",
        name: "Daily Diarist",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("{v} stories"),
    },
    Signal {
        key: "rounder",
        name: "Year-Rounder",
        kind: Kind::Role,
        least: 0.0,
        says: |v, _| format!("Galleries in {v} months of the year"),
    },
];

/// The signals of an account's year, by [`SIGNALS`], and its photos.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Signals {
    pub photos: usize,
    pub values: [f64; 20],
}

/// Where everyone on Grain stands on each signal of a year: its value at
/// every hundredth of them, the least first, by its key.
pub type Cutoffs = HashMap<String, Vec<f64>>;

/// A signal an account's year stands out on: which, its value, and the
/// share of accounts on Grain it stands above.
#[derive(Debug, Clone, Copy)]
pub struct Pick {
    pub signal: &'static Signal,
    pub value: f64,
    pub rank: f64,
}

impl std::fmt::Debug for Signal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.key)
    }
}

impl Pick {
    /// What it says, of `my` photos, and, where the account stands above
    /// nearly everyone, that too: a share of photos needs no telling.
    pub fn line(&self, my: &str) -> String {
        let says = (self.signal.says)(self.value, my);
        let shares = self.signal.kind == Kind::Type && self.signal.least < 1.0;
        match self.rank {
            _ if shares => says,
            r if r >= 0.98 => format!("{says}, more than almost anyone on Grain"),
            r if r >= 0.9 => format!("{says}, more than 9 in 10 people on Grain"),
            _ => says,
        }
    }
}

/// The share of `cutoffs` under `v`: the share of accounts it stands
/// above.
pub fn rank(cutoffs: &[f64], v: f64) -> f64 {
    match cutoffs.len() {
        0 => 0.0,
        n => cutoffs.iter().filter(|c| **c < v).count() as f64 / n as f64,
    }
}

/// `values`' value at every hundredth of them, the least first.
pub fn cutoffs(mut values: Vec<f64>) -> Vec<f64> {
    if values.is_empty() {
        return vec![];
    }
    values.sort_by(f64::total_cmp);
    let last = (values.len() - 1) as f64;
    (0..=100)
        .map(|k| values[(k as f64 / 100.0 * last).floor() as usize])
        .collect()
}

/// The signal of `kind` `s` stands out on the most, among `cutoffs`: one
/// it holds [`Signal::least`] of, above [`ABOVE`] of Grain; the highest,
/// then the furthest past nearly everyone, then the first.
pub fn pick(s: &Signals, cutoffs: &Cutoffs, kind: Kind) -> Option<Pick> {
    let mut best: Option<(Pick, f64)> = None;
    for (signal, value) in SIGNALS.iter().zip(s.values) {
        let Some(cut) = cutoffs.get(signal.key).filter(|_| signal.kind == kind) else {
            continue;
        };
        if value <= 0.0 || value < signal.least {
            continue;
        }
        let rank = rank(cut, value);
        let past = value / cut.get(95).copied().filter(|c| *c > 0.0).unwrap_or(1.0);
        let better = match &best {
            Some((b, b_past)) => rank > b.rank || (rank == b.rank && past > *b_past),
            None => true,
        };
        if rank >= ABOVE && better {
            best = Some((
                Pick {
                    signal,
                    value,
                    rank,
                },
                past,
            ));
        }
    }
    best.map(|(p, _)| p)
}

/// The photos of the listed galleries `?1` posted from `?2` up to `?3`:
/// each one's aspect ratio, and its EXIF's make, focal length in 35mm,
/// f-number, ISO and when it was taken, as records keep them.
pub fn photos_sql() -> String {
    format!(
        "SELECT p.aspect_ratio, e.make, e.model, e.focal_length_in35mm_format, e.f_number,
           e.iso, e.date_time_original
         FROM gallery g JOIN gallery_item i ON i.gallery = g.uri
           JOIN photo p ON p.uri = i.item
           LEFT JOIN photo_exif e ON e.photo = p.uri
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}",
        listed("g")
    )
}

/// The listed galleries `?1` posted from `?2` up to `?3`: each one's
/// address and month, its photos, and the accounts besides its own that
/// favorited it, and the comments they left.
pub fn galleries_sql() -> String {
    format!(
        "SELECT g.address, substr(g.created_at, 6, 2),
           (SELECT count(*) FROM gallery_item i WHERE i.gallery = g.uri),
           (SELECT count(DISTINCT f.did) FROM favorite f
              WHERE f.subject = g.uri AND f.did <> g.did),
           (SELECT count(*) FROM comment c WHERE c.subject = g.uri AND c.did <> g.did)
         FROM gallery g
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}",
        listed("g")
    )
}

/// The favorites `?1` gave from `?2` up to `?3`.
const GIVEN_SQL: &str =
    "SELECT count(*) FROM favorite WHERE did = ?1 AND created_at >= ?2 AND created_at < ?3";

/// The stories `?1` posted from `?2` up to `?3`.
const STORIES_SQL: &str =
    "SELECT count(*) FROM story WHERE did = ?1 AND created_at >= ?2 AND created_at < ?3";

/// The listed galleries `?1` posted from `?2` up to `?3`, the most
/// favorited first, then the latest: each one's URI, country, and its
/// first photo's aspect ratio and EXIF, to find one that shows a type by,
/// and the month it was posted, `01` to `12`.
pub fn covers_sql() -> String {
    format!(
        "SELECT g.uri, json_extract(g.address, '$.country'), p.aspect_ratio,
           json_object('make', e.make, 'model', e.model, 'focal', e.focal_length_in35mm_format,
             'f', e.f_number, 'iso', e.iso, 'taken', e.date_time_original),
           substr(g.created_at, 6, 2)
         FROM gallery g
           JOIN gallery_item i ON i.uri = (SELECT gi.uri FROM gallery_item gi
             WHERE gi.gallery = g.uri ORDER BY gi.position, gi.uri LIMIT 1)
           JOIN photo p ON p.uri = i.item
           LEFT JOIN photo_exif e ON e.photo = p.uri
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
         ORDER BY (SELECT count(DISTINCT f.did) FROM favorite f WHERE f.subject = g.uri) DESC,
           g.created_at DESC",
        listed("g")
    )
}

/// The accounts that posted a gallery from `?1` up to `?2`, to rank.
const POSTED_SQL: &str = "SELECT DISTINCT did FROM gallery
     WHERE created_at >= ?1 AND created_at < ?2
     -- scans: gallery, as a year is ranked every six hours, for whom it holds
     -- sorts: gallery, as a year is ranked every six hours, its accounts once each";

/// The cutoffs of each signal kept for `?1`.
const CUTOFFS_SQL: &str = "SELECT signal, cutoffs FROM year_rank WHERE year = ?1";

/// A photo's EXIF as [`photos_sql`] reads it.
type Photo = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

/// A gallery as [`galleries_sql`] reads it.
type Gallery = (Option<Kept>, String, i64, i64, i64);

/// A cover as [`covers_sql`] reads it.
type Cover = (String, Option<String>, Option<String>, Kept, String);

/// Whether a camera's maker makes phones.
fn phone(make: &str) -> bool {
    let make = make.trim().to_lowercase();
    ["apple", "google", "samsung"]
        .iter()
        .any(|m| make.starts_with(m))
}

/// An aspect ratio as a record keeps it: width over height.
fn ratio(kept: Option<&str>) -> Option<f64> {
    let v: serde_json::Value = serde_json::from_str(kept?).ok()?;
    let (w, h) = (v["width"].as_f64()?, v["height"].as_f64()?);
    (w > 0.0 && h > 0.0).then_some(w / h)
}

/// The share of `values` `holds` holds of, of [`FEWEST`] or more.
fn share<T: Copy>(values: &[T], holds: impl Fn(T) -> bool) -> f64 {
    match values.len() {
        n if n < FEWEST => 0.0,
        n => values.iter().filter(|v| holds(**v)).count() as f64 / n as f64,
    }
}

/// The type's signal holds of a photo with this EXIF and aspect ratio, as
/// a slide shows one by: none for those that are not of one photo.
fn shows(key: &str, (make, focal, f, iso, taken): Exif, ratio: Option<f64>, year: i64) -> bool {
    let focal = focal.and_then(whole);
    let f = f.and_then(aperture_of);
    let iso = iso.and_then(whole);
    match key {
        "wide" => focal.is_some_and(|v| v <= 24),
        "street" => focal.is_some_and(|v| v > 24 && v <= 40),
        "natural" => focal.is_some_and(|v| v > 40 && v <= 70),
        "portrait" => focal.is_some_and(|v| v > 70 && v <= 135),
        "long" => focal.is_some_and(|v| v > 135),
        "phone" => make.is_some_and(phone),
        "bokeh" => f.is_some_and(|v| v <= 2.0),
        "sharp" => f.is_some_and(|v| v >= 8.0),
        "night" => iso.is_some_and(|v| v >= 3200),
        "pano" => ratio.is_some_and(|r| r >= 2.0),
        "vertical" => ratio.is_some_and(|r| r < 1.0),
        "archivist" => taken.is_some_and(|t| taken_before(t, year)),
        _ => false,
    }
}

/// A photo's EXIF as [`shows`] reads it.
type Exif<'a> = (
    Option<&'a str>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<&'a str>,
);

/// Whether a photo taken at `taken` was taken before `year`.
fn taken_before(taken: &str, year: i64) -> bool {
    taken
        .get(..4)
        .and_then(|y| y.parse::<i64>().ok())
        .is_some_and(|y| y < year)
}

impl Reader<'_> {
    /// The signals of `did`'s `year`.
    pub fn year_signals(&self, did: &str, year: Year) -> rusqlite::Result<Signals> {
        let (from, to) = year.bounds();
        let photos: Vec<Photo> = self.all(&photos_sql(), params![did, from, to])?;
        let galleries: Vec<Gallery> = self.all(&galleries_sql(), params![did, from, to])?;
        let one = |sql: &str| -> rusqlite::Result<f64> {
            let n: Vec<(i64,)> = self.all(sql, params![did, from, to])?;
            Ok(n.first().map_or(0, |(n,)| *n) as f64)
        };
        let focal: Vec<i64> = photos.iter().filter_map(|p| whole(p.3?)).collect();
        let f: Vec<f64> = photos.iter().filter_map(|p| aperture_of(p.4?)).collect();
        let iso: Vec<i64> = photos.iter().filter_map(|p| whole(p.5?)).collect();
        let ratios: Vec<f64> = photos
            .iter()
            .filter_map(|p| ratio(p.0.as_deref()))
            .collect();
        let made: Vec<bool> = photos
            .iter()
            .filter(|p| p.2.is_some())
            .map(|p| p.1.as_deref().is_some_and(phone))
            .collect();
        let taken: Vec<bool> = photos
            .iter()
            .filter_map(|p| p.6.as_deref())
            .map(|t| taken_before(t, year.year))
            .collect();
        let phones = share(&made, |p| p);
        let countries: BTreeSet<String> = galleries
            .iter()
            .filter_map(|g| g.0.as_ref()?.0["country"].as_str())
            .filter_map(super::place::country_code)
            .collect();
        let months: BTreeSet<&str> = galleries.iter().map(|g| g.1.as_str()).collect();
        let n = galleries.len().max(1) as f64;
        let per = |count: fn(&Gallery) -> i64| galleries.iter().map(count).sum::<i64>() as f64 / n;
        let pictured = galleries.iter().map(|g| g.2).sum::<i64>() as usize;
        Ok(Signals {
            photos: pictured,
            values: [
                share(&focal, |v| v <= 24),
                share(&focal, |v| v > 24 && v <= 40),
                share(&focal, |v| v > 40 && v <= 70),
                share(&focal, |v| v > 70 && v <= 135),
                share(&focal, |v| v > 135),
                phones,
                // A phone's lens is as wide as f/1.8 whatever its owner
                // chose.
                if phones >= 0.5 {
                    0.0
                } else {
                    share(&f, |v| v <= 2.0)
                },
                share(&f, |v| v >= 8.0),
                share(&iso, |v| v >= 3200),
                share(&ratios, |r| r >= 2.0),
                share(&ratios, |r| r < 1.0),
                share(&taken, |t| t),
                countries.len() as f64,
                per(|g| g.2),
                galleries.iter().filter(|g| g.2 == 1).count() as f64 / n,
                per(|g| g.3),
                per(|g| g.4),
                one(GIVEN_SQL)?,
                one(STORIES_SQL)?,
                months.len() as f64,
            ],
        })
    }

    /// Where everyone on Grain stood on each signal of `year`, as last
    /// ranked ([`rank_year`]); none before it is.
    pub fn year_cutoffs(&self, year: Year) -> rusqlite::Result<Cutoffs> {
        let rows: Vec<(String, String)> = self.all(CUTOFFS_SQL, [year.year])?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, cut)| Some((key, serde_json::from_str(&cut).ok()?)))
            .collect())
    }

    /// `did`'s photographer type of `year`, and its role, where its year
    /// stands out on any, as ranked so far.
    pub fn photographer(
        &self,
        did: &str,
        year: Year,
    ) -> rusqlite::Result<Option<(Pick, Option<Pick>)>> {
        let cutoffs = self.year_cutoffs(year)?;
        let signals = self.year_signals(did, year)?;
        Ok(pick(&signals, &cutoffs, Kind::Type)
            .map(|kind| (kind, pick(&signals, &cutoffs, Kind::Role))))
    }

    /// The gallery of `did`'s `year` that shows its type by `key`: its most
    /// favorited whose first photo was shot so, or, for a Globetrotter, was
    /// posted away from the country most were, else its most favorited.
    pub fn type_gallery(
        &self,
        did: &str,
        year: Year,
        key: &str,
    ) -> rusqlite::Result<Option<String>> {
        let (from, to) = year.bounds();
        let covers: Vec<Cover> = self.all(&covers_sql(), params![did, from, to])?;
        let mut tally: HashMap<&str, usize> = HashMap::new();
        for country in covers.iter().filter_map(|c| c.1.as_deref()) {
            *tally.entry(country).or_default() += 1;
        }
        let home = tally
            .into_iter()
            .max_by_key(|(c, n)| (*n, *c))
            .map(|(c, _)| c);
        let fits = |c: &&Cover| match key {
            "globe" => c.1.is_some() && c.1.as_deref() != home,
            _ => {
                let e = &c.3.0;
                let exif = (
                    e["make"].as_str(),
                    e["focal"].as_i64(),
                    e["f"].as_i64(),
                    e["iso"].as_i64(),
                    e["taken"].as_str(),
                );
                shows(key, exif, ratio(c.2.as_deref()), year.year)
            }
        };
        let found = covers.iter().find(fits).or(covers.first());
        Ok(found.map(|c| c.0.clone()))
    }

    /// The gallery of `did`'s `year` the most favorited whose first photo
    /// was shot on `camera`, as a card names it.
    pub fn camera_gallery(
        &self,
        did: &str,
        year: Year,
        camera: &str,
    ) -> rusqlite::Result<Option<String>> {
        let (from, to) = year.bounds();
        let covers: Vec<Cover> = self.all(&covers_sql(), params![did, from, to])?;
        let shot = covers.into_iter().find(|c| {
            let e = &c.3.0;
            let raw = [e["make"].as_str(), e["model"].as_str()];
            let raw: Vec<&str> = raw.into_iter().flatten().collect();
            super::camera::clean(&raw.join(" ")) == camera
        });
        Ok(shot.map(|c| c.0))
    }

    /// The gallery of `did`'s `year` the most favorited of those posted in
    /// its `month`, `01` to `12`.
    pub fn month_gallery(
        &self,
        did: &str,
        year: Year,
        month: &str,
    ) -> rusqlite::Result<Option<String>> {
        let (from, to) = year.bounds();
        let covers: Vec<Cover> = self.all(&covers_sql(), params![did, from, to])?;
        Ok(covers.into_iter().find(|c| c.4 == month).map(|c| c.0))
    }
}

/// Ranks everyone on Grain on each signal of `year` and keeps it, stamped
/// `now`: each account whose year holds [`MINIMUM`] photos, read one at a
/// time, so the index is held for no longer than one account takes.
/// Answers how many accounts it ranked.
pub fn rank_year(index: &Index, year: Year, now: &str) -> anyhow::Result<usize> {
    let (from, to) = year.bounds();
    let dids: Vec<String> = index.read(|db| -> rusqlite::Result<Vec<String>> {
        let mut stmt = db.prepare(POSTED_SQL)?;
        let dids = stmt.query_map([&from, &to], |r| r.get(0))?;
        dids.collect()
    })?;
    let (cdn, rankings) = (Cdn::default(), Default::default());
    let mut values: Vec<Vec<f64>> = vec![Vec::new(); SIGNALS.len()];
    let mut ranked = 0;
    for did in &dids {
        let signals = index.read(|db| {
            let reader = Reader {
                db,
                cdn: &cdn,
                rankings: &rankings,
                viewer: None,
                service: None,
                moderation: None,
                groups: None,
                public: None,
                asks: None,
            };
            reader.year_signals(did, year)
        })?;
        if signals.photos < MINIMUM as usize {
            continue;
        }
        ranked += 1;
        for (kept, v) in values.iter_mut().zip(signals.values) {
            kept.push(v);
        }
    }
    index.writing(|db| keep(db, year.year, &values, now))?;
    Ok(ranked)
}

/// Keeps each signal's cutoffs of `values` for `year`, in place of those
/// before.
fn keep(db: &Connection, year: i64, values: &[Vec<f64>], now: &str) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM year_rank WHERE year = ?1", [year])?;
    for (signal, values) in SIGNALS.iter().zip(values) {
        let cut = serde_json::to_string(&cutoffs(values.clone())).expect("numbers");
        tx.execute(
            "INSERT INTO year_rank (year, signal, cutoffs, made_at) VALUES (?1, ?2, ?3, ?4)",
            params![year, signal.key, cut, now],
        )?;
    }
    tx.commit()
}

/// The years to rank `today`, an ISO date, of those already ranked: the
/// running one; the one before it, through January; any not yet ranked.
pub fn due(today: &str, ranked: &[i64]) -> Vec<i64> {
    let year: i64 = today.get(..4).and_then(|y| y.parse().ok()).unwrap_or(FIRST);
    let january = today.get(5..7) == Some("01");
    (FIRST..=year)
        .filter(|y| *y == year || (*y == year - 1 && january) || !ranked.contains(y))
        .collect()
}

/// Ranks each year [`due`] now, every [`EVERY`], on the runtime this is
/// called on.
pub fn start(index: Arc<Index>) {
    tokio::spawn(async move {
        loop {
            let index = index.clone();
            let ranked = tokio::task::spawn_blocking(move || rank_due(&index)).await;
            if let Ok(Err(e)) | Err(e) = ranked.map_err(anyhow::Error::from) {
                tracing::warn!(error = %e, "ranking the years on Grain");
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Ranks each year [`due`] now.
pub fn rank_due(index: &Index) -> anyhow::Result<()> {
    let now = grain::keys::now_iso();
    let ranked: Vec<i64> = index.read(|db| -> rusqlite::Result<Vec<i64>> {
        let mut stmt = db.prepare("SELECT DISTINCT year FROM year_rank")?;
        let years = stmt.query_map([], |r| r.get(0))?;
        years.collect()
    })?;
    for year in due(&now, &ranked) {
        let at = Year::asked(Some(year)).expect("a year due has begun");
        tracing::info!(year, "ranking a year on Grain");
        rank_year(index, at, &now)?;
    }
    Ok(())
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        photos_sql(),
        galleries_sql(),
        GIVEN_SQL.into(),
        STORIES_SQL.into(),
        covers_sql(),
        CUTOFFS_SQL.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index of the signal `key` in [`SIGNALS`].
    fn at(key: &str) -> usize {
        SIGNALS.iter().position(|s| s.key == key).unwrap()
    }

    /// Cutoffs of ten accounts for each signal, valued 0 to 0.9, and for
    /// countries and counts, 0 to 9.
    fn network() -> Cutoffs {
        SIGNALS
            .iter()
            .map(|s| {
                let scale = if s.kind == Kind::Type && s.least < 1.0 {
                    0.1
                } else {
                    1.0
                };
                let values = (0..10).map(|n| n as f64 * scale).collect();
                (s.key.to_string(), cutoffs(values))
            })
            .collect()
    }

    #[test]
    fn where_one_stands_is_the_share_of_grain_below_it() {
        let cut = cutoffs((0..=100).map(f64::from).collect());
        assert_eq!(cut.len(), 101);
        assert_eq!(rank(&cut, 0.0), 0.0);
        assert_eq!(rank(&cut, 50.5), 51.0 / 101.0);
        assert_eq!(rank(&cut, 1000.0), 1.0);
        assert_eq!(rank(&[], 5.0), 0.0, "an unranked signal ranks no one");
        assert!(cutoffs(vec![]).is_empty());
    }

    #[test]
    fn a_type_must_hold_of_its_share_of_photos_and_stand_out() {
        let network = network();
        let mut s = Signals::default();
        // Above everyone on panoramas, but on a fifth of the photos: too
        // few to be its type. Most at around 50mm, above most of Grain.
        s.values[at("pano")] = 0.2;
        s.values[at("natural")] = 0.8;
        let picked = pick(&s, &network, Kind::Type).unwrap();
        assert_eq!(picked.signal.name, "Natural Eye");
        assert_eq!(picked.line("my "), "80% of my photos at around 50mm");
        // Higher still on portraits, its type is that.
        s.values[at("portrait")] = 0.95;
        assert_eq!(
            pick(&s, &network, Kind::Type).unwrap().signal.key,
            "portrait"
        );
        // Standing above too few, it has none.
        let low = Signals {
            values: [0.4; 20],
            ..Signals::default()
        };
        let lower: Cutoffs = network
            .keys()
            .map(|k| (k.clone(), vec![0.5; 101]))
            .collect();
        assert!(pick(&low, &lower, Kind::Type).is_none());
        assert!(
            pick(&s, &Cutoffs::new(), Kind::Type).is_none(),
            "nothing ranked"
        );
    }

    #[test]
    fn counts_say_how_far_above_grain_they_stand() {
        let network = network();
        let mut s = Signals::default();
        s.values[at("globe")] = 12.0;
        s.values[at("given")] = 1022.0;
        let globe = pick(&s, &network, Kind::Type).unwrap();
        assert_eq!(
            globe.line("my "),
            "Photos from 12 countries, more than almost anyone on Grain"
        );
        let given = pick(&s, &network, Kind::Role).unwrap();
        assert_eq!(
            given.line(""),
            "1,022 favorites given, more than almost anyone on Grain"
        );
        // Of ten, above nine in ten; above fewer, said plainly.
        let nine = Pick {
            rank: 0.92,
            ..given
        };
        assert_eq!(
            nine.line(""),
            "1,022 favorites given, more than 9 in 10 people on Grain"
        );
        let some = Pick { rank: 0.8, ..given };
        assert_eq!(some.line(""), "1,022 favorites given");
        // Equal ranks go to the one furthest past nearly everyone.
        s.values[at("diary")] = 2000.0;
        assert_eq!(pick(&s, &network, Kind::Role).unwrap().signal.key, "diary");
    }

    #[test]
    fn every_signal_says_what_it_counts() {
        let said: Vec<String> = SIGNALS.iter().map(|s| (s.says)(0.5, "my ")).collect();
        assert_eq!(
            said,
            [
                "50% of my photos at 24mm or wider",
                "50% of my photos at 28 to 40mm",
                "50% of my photos at around 50mm",
                "50% of my photos at 85 to 135mm",
                "50% of my photos past 135mm",
                "50% of my photos on a phone",
                "50% of my photos at f/2 or wider",
                "50% of my photos at f/8 or narrower",
                "50% of my photos at ISO 3200 or higher",
                "50% of my photos at 2:1 or wider",
                "50% of my photos in portrait",
                "50% of my photos taken in an earlier year",
                "Photos from 0.5 countries",
                "0.5 photos per gallery",
                "50% of my galleries are one photo",
                "0.5 favorites per gallery",
                "0.5 comments per gallery",
                "0 favorites given",
                "0.5 stories",
                "Galleries in 0.5 months of the year",
            ]
        );
        assert_eq!(format!("{:?}", SIGNALS[0]), "wide");
    }

    #[test]
    fn a_photo_shows_a_type_as_it_was_shot() {
        let exif = |focal, f, iso| {
            (
                Some("Apple"),
                Some(focal),
                Some(f),
                Some(iso),
                Some("2019-05-01T10:00:00"),
            )
        };
        let wide = exif(16_000_000, 8_000_000, 6_400_000_000);
        for key in ["wide", "phone", "sharp", "night", "archivist"] {
            assert!(shows(key, wide, Some(1.5), 2025), "{key}");
        }
        for key in [
            "street", "natural", "portrait", "long", "bokeh", "pano", "vertical", "globe",
        ] {
            assert!(!shows(key, wide, Some(1.5), 2025), "{key}");
        }
        let long = exif(400, 1_400_000, 100);
        for key in ["long", "bokeh"] {
            assert!(shows(key, long, None, 2025), "{key}");
        }
        assert!(shows("street", exif(35, 1, 1), None, 2025));
        assert!(shows("natural", exif(50, 1, 1), None, 2025));
        assert!(shows("portrait", exif(85, 1, 1), None, 2025));
        assert!(shows("pano", exif(1, 1, 1), Some(2.4), 2025));
        assert!(shows("vertical", exif(1, 1, 1), Some(0.75), 2025));
        assert!(!shows("archivist", exif(1, 1, 1), None, 2019));
    }

    #[test]
    fn a_share_of_too_few_says_nothing() {
        assert_eq!(share(&[1, 2, 3, 4], |v| v > 0), 0.0);
        assert_eq!(share(&[1, 2, 3, 4, 5], |v| v > 3), 0.4);
        assert_eq!(ratio(Some(r#"{"width": 3, "height": 2}"#)), Some(1.5));
        assert_eq!(ratio(Some(r#"{"width": 0, "height": 2}"#)), None);
        assert_eq!(ratio(Some("nope")), None);
        assert!(phone(" Google ") && !phone("FUJIFILM"));
    }

    #[test]
    fn the_running_year_is_ranked_again_and_the_last_through_january() {
        assert_eq!(due("2026-12-02T00:00:00Z", &[2024, 2025, 2026]), [2026]);
        assert_eq!(
            due("2027-01-10T00:00:00Z", &[2024, 2025, 2026]),
            [2026, 2027]
        );
        assert_eq!(due("2026-03-02T00:00:00Z", &[2025]), [2024, 2026]);
    }

    #[tokio::test]
    async fn ranking_starts_with_the_server() {
        let index = Arc::new(Index::memory().unwrap());
        // Grain's first year, ranked before the server starts, is not
        // ranked again.
        rank_year(&index, Year::asked(Some(FIRST)).unwrap(), "2024-12-31").unwrap();
        start(index.clone());
        let ranked = || {
            index.read(|db| {
                db.query_row("SELECT count(*) FROM year_rank", [], |r| r.get::<_, i64>(0))
                    .unwrap()
            })
        };
        // Each year since Grain began, each signal.
        let years = due(&grain::keys::now_iso(), &[]).len() as i64;
        let all = years * SIGNALS.len() as i64;
        for _ in 0..500 {
            if ranked() >= all {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(ranked(), all);
    }
}
