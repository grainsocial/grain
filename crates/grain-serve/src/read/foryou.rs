//! For You: galleries favorited by those who favorited what the viewer
//! did, ranked with spacecowboy17's weights; and where the viewer has favorited nothing
//! anyone else has, or those who did favorited nothing more, the month's
//! galleries by their favorites and how new they are ([`cold_score`]).
//!
//! The viewer's own galleries are in neither, but the first page opens
//! with the newest for an hour after they post it ([`own`]), so that they
//! see it go up.
//!
//! The galleries in the spaces of the private accounts the viewer sees
//! are ranked with the public ones by the same weights, from their
//! favorites there ([`super::private`]): the viewer's own there are seeds
//! beside their public ones, who else favorited those there are
//! co-favoriters, their favorites there are paths, and a gallery's
//! favorites there its popularity. Only those the account approved can
//! favorite it, so its favorites are its followers' alone.
//!
//! A ranking reads every favorite of up to a thousand co-favoriters, so it
//! is kept a minute ([`Rankings`]): the pages after the first, and a page
//! asked for again, read it rather than rank anew. Each page is held to
//! what the viewer may see as it is read, so a block, a mute, a label, or
//! a private account's follower removed stands at once.

use super::feed::seen;
use super::private;
use super::views::{ago, put};
use super::{Params, Reader, list};
use crate::xrpc::Failure;
use rusqlite::params;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many hours a gallery's score takes to halve.
const HALF_LIFE_HOURS: f64 = 6.0;
/// How much a gallery reached by more paths gains: its paths to this.
const SMOOTHING: f64 = 0.5;
/// How much a gallery favorited by many loses: its favorites to this.
const POPULARITY_PENALTY: f64 = 0.3;
/// A co-favoriter's favorite counts for one over their favorites to this.
const DIVISOR_POWER: f64 = 1.0;
/// How long, in days, after the viewer a co-favoriter may have favorited
/// a gallery and still count as having got there first.
const TIME_SHIFT_DAYS: f64 = 1.0;
/// How many of the viewer's latest favorites the feed starts from.
const SEEDS: i64 = 500;
/// How many co-favoriters it reads, those sharing most first.
const COLIKERS: usize = 1000;
/// The most a page holds.
const PAGE: usize = 50;
/// How long the cold start looks back.
const MONTH_MICROS: u64 = 30 * 24 * 60 * 60 * 1_000_000;
/// How long the viewer's newest gallery opens the first page.
const OWN_MICROS: u64 = 60 * 60 * 1_000_000;
/// How long a viewer's ranking is kept.
const KEPT: Duration = Duration::from_secs(60);
/// The most viewers' rankings kept at once, each a few thousand URIs.
const KEEP: usize = 64;

/// The viewer's latest favorites, and when, as a Julian day.
pub const SEEDS_SQL: &str = "SELECT subject, julianday(created_at) FROM favorite
     WHERE did = ?1 ORDER BY created_at DESC LIMIT ?2";

/// Who else favorited `?2`'s subjects, and when, the latest first.
pub const COLIKERS_SQL: &str = "SELECT did, subject, julianday(created_at) FROM favorite
     WHERE subject IN (SELECT value FROM json_each(?2)) AND did != ?1 ORDER BY created_at DESC";

/// How many favorites each of `?1` holds.
pub const LIKES_SQL: &str = "SELECT did, count(*) FROM favorite
     WHERE did IN (SELECT value FROM json_each(?1)) GROUP BY did";

/// Each favorite of the co-favoriters `?1` other than of the seeds `?2`,
/// who made it, of what, when, and its URI, the latest first: a path to
/// a gallery.
pub const PATHS_SQL: &str = "SELECT did, subject, created_at, uri FROM favorite
     WHERE did IN (SELECT value FROM json_each(?1))
       AND subject NOT IN (SELECT value FROM json_each(?2))
     ORDER BY created_at DESC, uri";

/// Which of the galleries `?2` the viewer `?1` may see and did not post,
/// each with how many hours old it is and how many favorited it: once a
/// gallery, however many paths reach it.
pub fn shown_sql() -> String {
    format!(
        "SELECT g.uri, (julianday('now') - julianday(g.sort_at)) * 24,
           (SELECT count(*) FROM favorite f WHERE f.subject = g.uri)
         FROM gallery g
         WHERE g.uri IN (SELECT value FROM json_each(?2)) AND g.did != ?1 AND {}",
        seen("g")
    )
}

/// SQL of a gallery's score in the cold start: its favorites (`favorited`,
/// how many) and one, over its age in days (since `at`) and one. So one
/// posted today that no one favorited yet stands with one of nine days ago
/// that nine did, and what is new shows without a favorite to its name.
pub(super) fn cold_score(favorited: &str, at: &str) -> String {
    let days = format!("julianday('now') - julianday({at})");
    format!("(({favorited}) + 1.0) / (1.0 + max(coalesce({days}, 0), 0))")
}

/// The galleries since `?2` that the viewer `?1` did not post, the best
/// [`cold_score`] first, the latest first among those that score the same:
/// each with its score and when it was posted.
pub fn cold_sql() -> String {
    format!(
        "SELECT g.uri, {} AS cold_score, g.sort_at
         FROM gallery g
         WHERE g.did != ?1 AND g.sort_at > ?2 AND {}
         ORDER BY cold_score DESC, g.sort_at DESC, g.uri LIMIT ?3 OFFSET ?4
         -- sorts: gallery, those since ?2, a window of days, by how many favorited each and its age",
        cold_score(
            "SELECT count(*) FROM favorite f WHERE f.subject = g.uri",
            "g.sort_at"
        ),
        seen("g")
    )
}

/// When the viewer `?1` posted their newest gallery since `?2`, and which.
pub fn own_sql() -> String {
    format!(
        "SELECT g.sort_at, g.uri FROM gallery g WHERE g.did = ?1 AND g.sort_at > ?2 AND {}
         ORDER BY g.sort_at DESC LIMIT 1",
        seen("g")
    )
}

/// A ranking, best first, and when it was made.
type Made = (Instant, Arc<[String]>);

/// Each viewer's ranking made lately, kept [`KEPT`]; past [`KEEP`] the
/// oldest is dropped.
#[derive(Default)]
pub struct Rankings {
    kept: Mutex<HashMap<String, Made>>,
}

impl Rankings {
    /// `viewer`'s ranking, if one was made less than [`KEPT`] before `now`.
    fn get(&self, viewer: &str, now: Instant) -> Option<Arc<[String]>> {
        let kept = self.kept.lock().unwrap();
        let (at, ranked) = kept.get(viewer)?;
        (now.duration_since(*at) < KEPT).then(|| ranked.clone())
    }

    /// Keeps `ranked` as `viewer`'s, made at `now`.
    fn put(&self, viewer: &str, ranked: Arc<[String]>, now: Instant) {
        let mut kept = self.kept.lock().unwrap();
        kept.retain(|_, (at, _)| now.duration_since(*at) < KEPT);
        if kept.len() >= KEEP && !kept.contains_key(viewer) {
            let oldest = kept.iter().min_by_key(|(_, (at, _))| *at);
            if let Some(oldest) = oldest.map(|(v, _)| v.clone()) {
                kept.remove(&oldest);
            }
        }
        kept.insert(viewer.to_string(), (now, ranked));
    }
}

/// For You, for the viewer, from the offset `cursor` names.
pub fn feed(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    // What they just posted takes a place on the first page, and the
    // cursor counts the rest alone.
    let mine = match p.get("cursor") {
        None => own(r, p, viewer)?,
        Some(_) => None,
    };
    let limit = p.limit().min(PAGE).saturating_sub(mine.iter().len());
    let offset: usize = match p.get("cursor") {
        None => 0,
        Some(c) => c
            .parse()
            .map_err(|_| Failure::invalid("malformed cursor"))?,
    };
    let now = Instant::now();
    let ranked = match r.rankings.get(viewer, now) {
        Some(ranked) => Some(ranked),
        None => {
            let ranked = ranked(r, viewer)?.map(Arc::<[String]>::from);
            if let Some(ranked) = &ranked {
                r.rankings.put(viewer, ranked.clone(), now);
            }
            ranked
        }
    };
    let (uris, more): (Vec<String>, bool) = match ranked {
        Some(ranked) => {
            let more = offset + limit < ranked.len();
            let page: Vec<&str> = ranked
                .iter()
                .skip(offset)
                .take(limit)
                .map(String::as_str)
                .collect();
            // The page as the viewer may see it now, in its order.
            let shown = visible(r, viewer, &page)?;
            let page = page.into_iter().filter(|u| shown.contains_key(*u));
            (page.map(str::to_string).collect(), more)
        }
        None => cold(r, viewer, limit, offset)?,
    };
    let uris: Vec<&str> = mine.iter().chain(&uris).map(String::as_str).collect();
    let mut answer = json!({"items": r.galleries_anywhere_at(&uris)?});
    put(
        &mut answer,
        "cursor",
        more.then(|| (offset + limit).to_string()),
    );
    Ok(answer)
}

/// The viewer's newest gallery, public or in their own space, if they
/// posted it in the last [`OWN_MICROS`].
fn own(r: &Reader, p: &Params, viewer: &str) -> Result<Option<String>, Failure> {
    let since = ago(OWN_MICROS);
    let public: Vec<(String, String)> = r.all(&own_sql(), params![viewer, since])?;
    let spaced = private::page(r, p, viewer, &private::Selection::all())?;
    let spaced = spaced.into_iter().map(|(at, uri, _)| (at, uri));
    let newest = public.into_iter().chain(spaced).max();
    Ok(newest.filter(|(at, _)| *at > since).map(|(_, uri)| uri))
}

/// Which of `uris`, public galleries or in private accounts' spaces, the
/// viewer may see and did not post, each with how many hours old it is
/// and how many favorited it.
fn visible(
    r: &Reader,
    viewer: &str,
    uris: &[&str],
) -> rusqlite::Result<HashMap<String, (Option<f64>, i64)>> {
    let mut rows: Vec<(String, Option<f64>, i64)> =
        r.all(&shown_sql(), params![viewer, list(uris)])?;
    rows.extend(private::reached(r, viewer, uris)?);
    Ok(rows
        .into_iter()
        .map(|(uri, age, popularity)| (uri, (age, popularity)))
        .collect())
}

/// The cold start's page from `offset`, and whether there is more: the
/// month's galleries by their [`cold_score`], those in the spaces of the
/// private accounts the viewer sees among them.
fn cold(
    r: &Reader,
    viewer: &str,
    limit: usize,
    offset: usize,
) -> rusqlite::Result<(Vec<String>, bool)> {
    let since = ago(MONTH_MICROS);
    let theirs = private::cold(r, viewer, &since)?;
    let rows: Vec<(String, f64, String)> = if theirs.is_empty() {
        let bound = params![viewer, since, (limit + 1) as i64, offset as i64];
        r.all(&cold_sql(), bound)?
    } else {
        // Ranked with the public ones up to the page's end, as the SQL
        // ranks those.
        let bound = params![viewer, since, (offset + limit + 1) as i64, 0];
        let mut rows: Vec<(String, f64, String)> = r.all(&cold_sql(), bound)?;
        rows.extend(theirs);
        rows.sort_by(|a, b| {
            (b.1.total_cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        rows.into_iter().skip(offset).take(limit + 1).collect()
    };
    let more = rows.len() > limit;
    Ok((
        rows.into_iter().take(limit).map(|(u, _, _)| u).collect(),
        more,
    ))
}

/// Of two times as Julian days, the later first, one unknown last.
fn latest_first(a: Option<f64>, b: Option<f64>) -> Ordering {
    let at = |t: Option<f64>| t.unwrap_or(f64::NEG_INFINITY);
    at(b).total_cmp(&at(a))
}

/// What there is to show the viewer, best first; none where no one else
/// favorited what they did before them, or those who did lead to nothing
/// the viewer may see.
fn ranked(r: &Reader, viewer: &str) -> rusqlite::Result<Option<Vec<String>>> {
    let mut seeds: Vec<(String, Option<f64>)> = r.all(SEEDS_SQL, params![viewer, SEEDS])?;
    // And theirs in the spaces they see, the latest of both.
    let theirs = private::seeds(r, viewer, SEEDS)?;
    if !theirs.is_empty() {
        seeds.extend(theirs);
        seeds.sort_by(|a, b| latest_first(a.1, b.1));
        seeds.truncate(SEEDS as usize);
    }
    // When the viewer favorited each, the first time where they did twice.
    let mut liked: HashMap<&str, Option<f64>> = HashMap::new();
    for (subject, at) in &seeds {
        liked.insert(subject.as_str(), *at);
    }
    let subjects: Vec<&str> = seeds.iter().map(|(s, _)| s.as_str()).collect();
    let mut rows: Vec<(String, String, Option<f64>)> =
        r.all(COLIKERS_SQL, params![viewer, list(&subjects)])?;
    let theirs = private::colikers(r, viewer, &subjects)?;
    if !theirs.is_empty() {
        rows.extend(theirs);
        rows.sort_by(|a, b| latest_first(a.2, b.2));
    }
    // Who got to a seed first, or within a day after, and to which.
    let mut colikers: Vec<&str> = Vec::new();
    let mut shared: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (did, subject, at) in &rows {
        let Some(Some(mine)) = liked.get(subject.as_str()) else {
            continue;
        };
        if at.is_some_and(|at| at <= mine + TIME_SHIFT_DAYS) {
            let to = shared.entry(did.as_str()).or_default();
            if to.is_empty() {
                colikers.push(did.as_str());
            }
            to.insert(subject.as_str());
        }
    }
    if colikers.is_empty() {
        return Ok(None);
    }
    colikers.sort_by_key(|did| std::cmp::Reverse(shared[did].len()));
    colikers.truncate(COLIKERS);

    // The paths, then each gallery they reach held to what the viewer
    // may see once, not once a path: most of the network's favorites
    // may be paths, to a few thousand galleries.
    let mut paths: Vec<(String, String, String, String)> =
        r.all(PATHS_SQL, params![list(&colikers), list(&subjects)])?;
    let theirs = private::paths(r, viewer, &colikers, &subjects)?;
    if !theirs.is_empty() {
        paths.extend(theirs);
        paths.sort_by(|a, b| (&b.2, &a.3).cmp(&(&a.2, &b.3)));
    }
    let mut reached: Vec<&str> = paths.iter().map(|(_, g, _, _)| g.as_str()).collect();
    reached.sort_unstable();
    reached.dedup();
    let shown = visible(r, viewer, &reached)?;
    let mut likes: HashMap<String, i64> = HashMap::new();
    let counted: Vec<(String, i64)> = r.all(LIKES_SQL, [list(&colikers)])?;
    for (did, n) in counted
        .into_iter()
        .chain(private::likes(r, viewer, &colikers)?)
    {
        *likes.entry(did).or_default() += n;
    }

    // Each gallery's score and paths, in the order first reached.
    let mut order: Vec<&str> = Vec::new();
    let mut scores: HashMap<&str, (f64, f64)> = HashMap::new();
    for (did, gallery, _, _) in &paths {
        if !shown.contains_key(gallery) {
            continue;
        }
        let total = likes.get(did).copied().filter(|n| *n > 0).unwrap_or(1) as f64;
        let entry = scores.entry(gallery.as_str()).or_insert_with(|| {
            order.push(gallery.as_str());
            (0.0, 0.0)
        });
        entry.0 += 1.0 / total.powf(DIVISOR_POWER);
        entry.1 += 1.0;
    }
    let mut scored: Vec<(&str, f64)> = order
        .into_iter()
        .map(|uri| {
            let (score, paths) = scores[uri];
            let (age, popularity) = shown[uri];
            let decay = 0.5f64.powf(age.unwrap_or(f64::INFINITY) / HALF_LIFE_HOURS);
            let score = score * paths.powf(SMOOTHING) * decay
                / (popularity.max(1) as f64).powf(POPULARITY_PENALTY);
            (uri, score)
        })
        .collect();
    if scored.is_empty() {
        return Ok(None);
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(Some(
        scored.into_iter().map(|(u, _)| u.to_string()).collect(),
    ))
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        SEEDS_SQL.into(),
        COLIKERS_SQL.into(),
        LIKES_SQL.into(),
        PATHS_SQL.into(),
        shown_sql(),
        cold_sql(),
        own_sql(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranking(uri: &str) -> Arc<[String]> {
        Arc::from(vec![uri.to_string()])
    }

    #[test]
    fn a_ranking_is_kept_a_minute() {
        let rankings = Rankings::default();
        let at = Instant::now();
        assert!(rankings.get("did:plc:a", at).is_none());
        rankings.put("did:plc:a", ranking("at://g/1"), at);
        let kept = rankings.get("did:plc:a", at + KEPT - Duration::from_secs(1));
        assert_eq!(kept.as_deref(), Some(&["at://g/1".to_string()][..]));
        assert!(rankings.get("did:plc:b", at).is_none());
        assert!(rankings.get("did:plc:a", at + KEPT).is_none());
    }

    #[test]
    fn past_the_most_kept_the_oldest_goes() {
        let rankings = Rankings::default();
        let at = Instant::now();
        for i in 0..KEEP {
            let viewer = format!("did:plc:{i}");
            rankings.put(
                &viewer,
                ranking("at://g/1"),
                at + Duration::from_millis(i as u64),
            );
        }
        let later = at + Duration::from_secs(1);
        // Made again, one already kept takes its own place.
        rankings.put("did:plc:1", ranking("at://g/2"), later);
        assert!(rankings.get("did:plc:0", later).is_some());
        rankings.put("did:plc:new", ranking("at://g/3"), later);
        assert!(rankings.get("did:plc:0", later).is_none());
        assert!(rankings.get("did:plc:new", later).is_some());
        assert_eq!(rankings.get("did:plc:1", later).unwrap()[0], "at://g/2");
        // Those past their minute go before any is dropped for room: all
        // but the two made a second later.
        let gone = at + KEPT + Duration::from_millis(500);
        rankings.put("did:plc:last", ranking("at://g/4"), gone);
        assert_eq!(rankings.kept.lock().unwrap().len(), 3);
    }
}
