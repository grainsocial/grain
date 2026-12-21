//! For You: galleries favorited by those who favorited what the viewer
//! did, ranked with spacecowboy17's weights, at half its speed of decay
//! ([`HALF_LIFE_HOURS`]) and with no one's galleries more than twice in a
//! round ([`spread`]); and where the viewer has favorited nothing
//! anyone else has, or those who did favorited nothing more, the month's
//! galleries by their favorites and how new they are ([`cold_score`]).
//!
//! A gallery reaches the ranking only once someone favorited it, so every
//! [`FRESH_EVERY`]th place of it is the cold start's next gallery instead,
//! one not ranked already nor favorited by the viewer ([`mixed`]): what
//! was just posted shows to those who favorite too, and gets the
//! favorites that rank it. Where either runs out, the other goes on.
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
//! A gallery the viewer saw before goes below every one they did not, in
//! both and in their mix, those seen fewest times first, and never out
//! ([`sighted`], [`crate::index::seen`]): a score halved for each time
//! seen left a well ranked one they saw above the rest. What counts is
//! what they saw before this visit began, at its first page, which the
//! cursor names: so the pages after it stand in one order while what they
//! see on the way is told, and the next visit has it below.
//!
//! A ranking reads every favorite of up to a thousand co-favoriters, so it
//! is kept a minute for its visit ([`Rankings`]): the pages after the
//! first, and a page asked for again, read it rather than rank anew. A
//! page with no cursor begins a visit and ranks anew, so what was just
//! seen goes down at once. Each page is held to what the viewer may see
//! as it is read, so a block, a mute, a label, or a private account's
//! follower removed stands at once.

use super::feed::seen;
use super::private;
use super::views::{ago, put};
use super::{Params, Reader, list};
use crate::xrpc::Failure;
use grain::keys::{iso, now_micros};
use rusqlite::params;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::iter::Peekable;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::vec::IntoIter;

/// How many hours a gallery's score takes to halve: twice spacecowboy17's,
/// as galleries come slower than posts. Replayed over Grain's favorites,
/// twelve found more of what the viewer went on to favorite that the
/// newest galleries did not hold than six did.
const HALF_LIFE_HOURS: f64 = 12.0;
/// The most of one account's galleries in a round of the ranking
/// ([`spread`]).
const PER_AUTHOR: usize = 2;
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
/// Every how many places of the ranking is the cold start's next.
const FRESH_EVERY: usize = 5;
/// The most of the cold start a ranking reads to mix in.
const FRESH_MOST: usize = 5000;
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
/// who made it, of what, when, and its URI: a path to a gallery. Read
/// from `favorite_did_subject` alone and in no order: [`ranked`] puts them
/// the latest first, rather than SQLite sorting tens of thousands of rows.
pub const PATHS_SQL: &str = "SELECT did, subject, created_at, uri FROM favorite
     WHERE did IN (SELECT value FROM json_each(?1))
       AND subject NOT IN (SELECT value FROM json_each(?2))";

/// How many times the viewer `?1` saw each gallery they saw before `?2`.
pub const SIGHTINGS_SQL: &str = "SELECT subject, count(*) FROM gallery_seen
     WHERE did = ?1 AND created_at < ?2 GROUP BY subject";

/// A gallery For You may show, as [`shown_sql`] answers it: its URI, how
/// many hours old it is, how many favorited it, and who posted it.
pub(super) type Shown = (String, Option<f64>, i64, String);
/// A [`Shown`] gallery but its URI, by which [`visible`] keys it.
type Held = (Option<f64>, i64, String);

/// Which of the galleries `?2` the viewer `?1` may see and did not post,
/// each with how many hours old it is, how many favorited it and who
/// posted it: once a gallery, however many paths reach it.
pub fn shown_sql() -> String {
    format!(
        "SELECT g.uri, (julianday('now') - julianday(g.sort_at)) * 24,
           (SELECT count(*) FROM favorite f WHERE f.subject = g.uri), g.did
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

/// SQL of how many times `viewer` saw the gallery `uri` before `before`.
pub(super) fn sighted(uri: &str, viewer: &str, before: &str) -> String {
    format!(
        "SELECT count(*) FROM gallery_seen gs
         WHERE gs.did = {viewer} AND gs.subject = {uri} AND gs.created_at < {before}"
    )
}

/// The galleries since `?2` that the viewer `?1` did not post, those they
/// saw fewest times before `?3` first, then the best [`cold_score`], then
/// the latest: each with how many times they saw it, its score, and when
/// it was posted ([`Cold`]).
pub fn cold_sql() -> String {
    format!(
        "SELECT g.uri, ({}) AS sighted, {} AS cold_score, g.sort_at
         FROM gallery g
         WHERE g.did != ?1 AND g.sort_at > ?2 AND {}
         ORDER BY sighted, cold_score DESC, g.sort_at DESC, g.uri LIMIT ?4 OFFSET ?5
         -- sorts: gallery, those since ?2, a window of days, by how often the viewer saw each, how many favorited it and its age",
        sighted("g.uri", "?1", "?3"),
        cold_score(
            "SELECT count(*) FROM favorite f WHERE f.subject = g.uri",
            "g.sort_at",
        ),
        seen("g")
    )
}

/// A gallery of the cold start: its URI, how many times the viewer saw it,
/// its [`cold_score`], and when it was posted.
pub(super) type Cold = (String, i64, f64, String);

/// When the viewer `?1` posted their newest gallery since `?2`, and which.
pub fn own_sql() -> String {
    format!(
        "SELECT g.sort_at, g.uri FROM gallery g WHERE g.did = ?1 AND g.sort_at > ?2 AND {}
         ORDER BY g.sort_at DESC LIMIT 1",
        seen("g")
    )
}

/// A ranking, best first, when it was made, and when the visit it was made
/// for began, in microseconds.
type Made = (Instant, u64, Arc<[String]>);

/// Each viewer's ranking made lately for a visit, kept [`KEPT`] for the
/// visit's later pages; past [`KEEP`] the oldest is dropped.
#[derive(Default)]
pub struct Rankings {
    kept: Mutex<HashMap<String, Made>>,
}

impl Rankings {
    /// `viewer`'s ranking for the visit that began at `visit`, if one was
    /// made less than [`KEPT`] before `now`.
    fn get(&self, viewer: &str, visit: u64, now: Instant) -> Option<Arc<[String]>> {
        let kept = self.kept.lock().unwrap();
        let (at, began, ranked) = kept.get(viewer)?;
        (*began == visit && now.duration_since(*at) < KEPT).then(|| ranked.clone())
    }

    /// Keeps `ranked` as `viewer`'s, made at `now` for the visit that began
    /// at `visit`.
    fn put(&self, viewer: &str, visit: u64, ranked: Arc<[String]>, now: Instant) {
        let mut kept = self.kept.lock().unwrap();
        kept.retain(|_, (at, _, _)| now.duration_since(*at) < KEPT);
        if kept.len() >= KEEP && !kept.contains_key(viewer) {
            let oldest = kept.iter().min_by_key(|(_, (at, _, _))| *at);
            if let Some(oldest) = oldest.map(|(v, _)| v.clone()) {
                kept.remove(&oldest);
            }
        }
        kept.insert(viewer.to_string(), (now, visit, ranked));
    }
}

/// What `cursor` names, `<offset>.<visit>`: the offset a page starts at,
/// and when the visit it is a page of began, in microseconds, none later
/// than now. One with an offset alone, as they were once written, names no
/// visit. None for one malformed.
fn placed(cursor: Option<&str>) -> Option<(usize, Option<u64>)> {
    let Some(cursor) = cursor else {
        return Some((0, None));
    };
    let (offset, visit) = match cursor.split_once('.') {
        Some((offset, visit)) => (offset, Some(visit.parse::<u64>().ok()?.min(now_micros()))),
        None => (cursor, None),
    };
    Some((offset.parse().ok()?, visit))
}

/// For You, for the viewer, from where `cursor` names.
pub fn feed(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    // What they just posted takes a place on the first page, and the
    // cursor counts the rest alone.
    let mine = match p.get("cursor") {
        None => own(r, p, viewer)?,
        Some(_) => None,
    };
    let limit = p.limit().min(PAGE).saturating_sub(mine.iter().len());
    let malformed = || Failure::invalid("malformed cursor");
    let (offset, visit) = placed(p.get("cursor")).ok_or_else(malformed)?;
    let now = Instant::now();
    // A visit named is kept; none named begins one, ranked anew.
    let (visit, kept) = match visit {
        Some(visit) => (visit, r.rankings.get(viewer, visit, now)),
        None => (now_micros(), None),
    };
    let ranked = match kept {
        Some(ranked) => Some(ranked),
        None => {
            let ranked = ranked(r, viewer, &iso(visit))?.map(Arc::<[String]>::from);
            if let Some(ranked) = &ranked {
                r.rankings.put(viewer, visit, ranked.clone(), now);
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
        None => {
            let (rows, more) = cold(r, viewer, &iso(visit), limit, offset)?;
            (rows.into_iter().map(|(uri, _, _, _)| uri).collect(), more)
        }
    };
    let uris: Vec<&str> = mine.iter().chain(&uris).map(String::as_str).collect();
    let mut answer = json!({"items": r.galleries_anywhere_at(&uris)?});
    put(
        &mut answer,
        "cursor",
        more.then(|| format!("{}.{visit}", offset + limit)),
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
/// viewer may see and did not post, each with how many hours old it is,
/// how many favorited it and who posted it.
fn visible(r: &Reader, viewer: &str, uris: &[&str]) -> rusqlite::Result<HashMap<String, Held>> {
    let mut rows: Vec<Shown> = r.all(&shown_sql(), params![viewer, list(uris)])?;
    rows.extend(private::reached(r, viewer, uris)?);
    Ok(rows
        .into_iter()
        .map(|(uri, age, popularity, author)| (uri, (age, popularity, author)))
        .collect())
}

/// The cold start's page from `offset`, and whether there is more: the
/// month's galleries, those the viewer saw fewest times before `before`
/// first, then by their [`cold_score`], those in the spaces of the private
/// accounts they see among them. A ranking mixes in its first ([`mixed`]).
fn cold(
    r: &Reader,
    viewer: &str,
    before: &str,
    limit: usize,
    offset: usize,
) -> rusqlite::Result<(Vec<Cold>, bool)> {
    let since = ago(MONTH_MICROS);
    let theirs = private::cold(r, viewer, &since, before)?;
    let mut rows: Vec<Cold> = if theirs.is_empty() {
        let bound = params![viewer, since, before, (limit + 1) as i64, offset as i64];
        r.all(&cold_sql(), bound)?
    } else {
        // Ordered with the public ones up to the page's end, as the SQL
        // orders those.
        let bound = params![viewer, since, before, (offset + limit + 1) as i64, 0];
        let mut rows: Vec<Cold> = r.all(&cold_sql(), bound)?;
        rows.extend(theirs);
        rows.sort_by(|a, b| {
            (a.1.cmp(&b.1))
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| a.0.cmp(&b.0))
        });
        rows.into_iter().skip(offset).take(limit + 1).collect()
    };
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok((rows, more))
}

/// Of two times as Julian days, the later first, one unknown last.
fn latest_first(a: Option<f64>, b: Option<f64>) -> Ordering {
    let at = |t: Option<f64>| t.unwrap_or(f64::NEG_INFINITY);
    at(b).total_cmp(&at(a))
}

/// What there is to show the viewer, best first, the cold start mixed in
/// ([`mixed`]); none where no one else favorited what they did before
/// them, or those who did lead to nothing the viewer may see. What they
/// saw before `before` goes down it.
fn ranked(r: &Reader, viewer: &str, before: &str) -> rusqlite::Result<Option<Vec<String>>> {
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
    paths.extend(private::paths(r, viewer, &colikers, &subjects)?);
    // The latest first, then by URI.
    paths.sort_by(|a, b| (&b.2, &a.3).cmp(&(&a.2, &b.3)));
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

    let sighted: Vec<(String, i64)> = r.all(SIGHTINGS_SQL, params![viewer, before])?;
    let sighted: HashMap<String, i64> = sighted.into_iter().collect();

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
    let mut scored: Vec<(&str, i64, f64)> = order
        .into_iter()
        .map(|uri| {
            let (score, paths) = scores[uri];
            let (age, popularity) = (shown[uri].0, shown[uri].1);
            let decay = 0.5f64.powf(age.unwrap_or(f64::INFINITY) / HALF_LIFE_HOURS);
            let score = score * paths.powf(SMOOTHING) * decay
                / (popularity.max(1) as f64).powf(POPULARITY_PENALTY);
            (uri, sighted.get(uri).copied().unwrap_or_default(), score)
        })
        .collect();
    if scored.is_empty() {
        return Ok(None);
    }
    // Those seen fewest times first, then the best, each count of
    // sightings spread by who posted it.
    scored.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.total_cmp(&a.2)));
    let mut ranked: Vec<Sighted> = Vec::with_capacity(scored.len());
    for seen in scored.chunk_by(|a, b| a.1 == b.1) {
        let by = seen
            .iter()
            .map(|(uri, _, _)| (*uri, shown[*uri].2.as_str()));
        let times = seen[0].1;
        ranked.extend(spread(by.collect()).into_iter().map(|uri| (uri, times)));
    }
    // Enough of the cold start for its places in the whole ranking and a
    // page after it, past those it skips: the ranked and the seeds, which
    // as favorited and recent may fill its top.
    let fresh = ranked.len() / (FRESH_EVERY - 1) + PAGE;
    let read = (ranked.len() + subjects.len() + fresh).min(FRESH_MOST);
    let (fresh, _) = cold(r, viewer, before, read, 0)?;
    let fresh = fresh.into_iter().map(|(uri, seen, _, _)| (uri, seen));
    Ok(Some(mixed(ranked, fresh.collect(), &subjects)))
}

/// `ranked`, each gallery beside who posted it, best first, in rounds:
/// each round takes, in order, those of an account it holds fewer than
/// [`PER_AUTHOR`] of, and leaves the rest to the next. So one who posts
/// much that the same people favorite does not fill a page.
fn spread(mut ranked: Vec<(&str, &str)>) -> Vec<String> {
    let mut out = Vec::with_capacity(ranked.len());
    while !ranked.is_empty() {
        let mut round: HashMap<&str, usize> = HashMap::new();
        ranked.retain(|&(uri, author)| {
            let taken = round.entry(author).or_default();
            *taken += 1;
            let now = *taken <= PER_AUTHOR;
            if now {
                out.push(uri.to_string());
            }
            !now
        });
    }
    out
}

/// A gallery and how many times the viewer saw it.
type Sighted = (String, i64);

/// `ranked` with the next of `fresh` at every [`FRESH_EVERY`]th place,
/// counted from one, those of `fresh` in `ranked` or `skipped` left out,
/// so none is there twice; where either runs out, the other goes on. Each
/// is ordered by how many times the viewer saw its galleries, fewest
/// first, and so is the mix: those seen as many times are mixed so, then
/// those seen once more, never one before another seen fewer times.
fn mixed(ranked: Vec<Sighted>, fresh: Vec<Sighted>, skipped: &[&str]) -> Vec<String> {
    let taken: HashSet<&str> = ranked
        .iter()
        .map(|(uri, _)| uri.as_str())
        .chain(skipped.iter().copied())
        .collect();
    let fresh: Vec<Sighted> = fresh
        .into_iter()
        .filter(|(uri, _)| !taken.contains(uri.as_str()))
        .collect();
    let mut out = Vec::with_capacity(ranked.len() + fresh.len());
    let mut ranked = ranked.into_iter().peekable();
    let mut fresh = fresh.into_iter().peekable();
    loop {
        // The fewest times either next was seen: those seen so, mixed.
        let fewest = [ranked.peek(), fresh.peek()]
            .into_iter()
            .flatten()
            .map(|(_, times)| *times)
            .min();
        let Some(times) = fewest else {
            return out;
        };
        let take = |list: &mut Peekable<IntoIter<Sighted>>| {
            list.next_if(|(_, seen)| *seen == times).map(|(uri, _)| uri)
        };
        for place in 1.. {
            let next = if place % FRESH_EVERY == 0 {
                take(&mut fresh).or_else(|| take(&mut ranked))
            } else {
                take(&mut ranked).or_else(|| take(&mut fresh))
            };
            let Some(next) = next else {
                break;
            };
            out.push(next);
        }
    }
}

#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        SEEDS_SQL.into(),
        COLIKERS_SQL.into(),
        LIKES_SQL.into(),
        PATHS_SQL.into(),
        SIGHTINGS_SQL.into(),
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

    /// `viewer`'s ranking kept at `now` for the visit that began at 0.
    fn kept(rankings: &Rankings, viewer: &str, now: Instant) -> Option<Arc<[String]>> {
        rankings.get(viewer, 0, now)
    }

    #[test]
    fn a_cursor_names_an_offset_and_a_visit() {
        assert_eq!(placed(None), Some((0, None)));
        assert_eq!(placed(Some("30")), Some((30, None)));
        assert_eq!(placed(Some("30.1700")), Some((30, Some(1700))));
        let (_, later) = placed(Some(&format!("30.{}", u64::MAX))).unwrap();
        assert!(later.unwrap() <= now_micros());
        for wrong in ["", "x", "30.", "30.x", ".1700", "-1.1700"] {
            assert_eq!(placed(Some(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn a_ranking_is_kept_for_its_visit() {
        let rankings = Rankings::default();
        let at = Instant::now();
        rankings.put("did:plc:a", 7, ranking("at://g/1"), at);
        assert!(rankings.get("did:plc:a", 7, at).is_some());
        assert!(rankings.get("did:plc:a", 8, at).is_none());
    }

    #[test]
    fn a_ranking_is_kept_a_minute() {
        let rankings = Rankings::default();
        let at = Instant::now();
        assert!(kept(&rankings, "did:plc:a", at).is_none());
        rankings.put("did:plc:a", 0, ranking("at://g/1"), at);
        let found = kept(&rankings, "did:plc:a", at + KEPT - Duration::from_secs(1));
        assert_eq!(found.as_deref(), Some(&["at://g/1".to_string()][..]));
        assert!(kept(&rankings, "did:plc:b", at).is_none());
        assert!(kept(&rankings, "did:plc:a", at + KEPT).is_none());
    }

    #[test]
    fn past_the_most_kept_the_oldest_goes() {
        let rankings = Rankings::default();
        let at = Instant::now();
        for i in 0..KEEP {
            let viewer = format!("did:plc:{i}");
            rankings.put(
                &viewer,
                0,
                ranking("at://g/1"),
                at + Duration::from_millis(i as u64),
            );
        }
        let later = at + Duration::from_secs(1);
        // Made again, one already kept takes its own place.
        rankings.put("did:plc:1", 0, ranking("at://g/2"), later);
        assert!(kept(&rankings, "did:plc:0", later).is_some());
        rankings.put("did:plc:new", 0, ranking("at://g/3"), later);
        assert!(kept(&rankings, "did:plc:0", later).is_none());
        assert!(kept(&rankings, "did:plc:new", later).is_some());
        assert_eq!(kept(&rankings, "did:plc:1", later).unwrap()[0], "at://g/2");
        // Those past their minute go before any is dropped for room: all
        // but the two made a second later.
        let gone = at + KEPT + Duration::from_millis(500);
        rankings.put("did:plc:last", 0, ranking("at://g/4"), gone);
        assert_eq!(rankings.kept.lock().unwrap().len(), 3);
    }

    /// `n` galleries named `prefix` and a number from one, none seen.
    fn named(prefix: &str, n: usize) -> Vec<Sighted> {
        (1..=n).map(|i| (format!("{prefix}{i}"), 0)).collect()
    }

    #[test]
    fn the_cold_start_takes_every_fifth_place_once() {
        assert_eq!(FRESH_EVERY, 5);
        // r2 is in both, s a seed: neither is mixed in.
        let fresh = ["r2", "s", "c1", "c2", "c3"].map(|u| (u.to_string(), 0));
        let got = mixed(named("r", 9), fresh.to_vec(), &["s"]);
        let want = [
            "r1", "r2", "r3", "r4", "c1", "r5", "r6", "r7", "r8", "c2", "r9", "c3",
        ];
        assert_eq!(got, want);
        // The cold start run out, the ranking goes on alone, and the other
        // way round.
        assert_eq!(
            mixed(named("r", 6), named("c", 1), &[]),
            ["r1", "r2", "r3", "r4", "c1", "r5", "r6"]
        );
        assert_eq!(
            mixed(named("r", 2), named("c", 2), &[]),
            ["r1", "r2", "c1", "c2"]
        );
        assert!(mixed(Vec::new(), Vec::new(), &[]).is_empty());
    }

    #[test]
    fn what_was_seen_is_mixed_below_all_that_was_not() {
        let seen = |u: &str, n: i64| (u.to_string(), n);
        let mut ranked = named("r", 5);
        ranked.extend([seen("r6", 1), seen("r7", 1), seen("r8", 2)]);
        let mut fresh = named("c", 1);
        fresh.extend([seen("c2", 1), seen("c3", 3)]);
        // Each count of sightings its own mix, the places counted anew.
        let want = [
            "r1", "r2", "r3", "r4", "c1", "r5", "r6", "r7", "c2", "r8", "c3",
        ];
        assert_eq!(mixed(ranked, fresh, &[]), want);
    }
}
