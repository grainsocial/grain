//! How Grain is used (V48), as `social.grain.admin.getUsage` reports it
//! ([`crate::usage`]): the requests grain-serve answered by the route each
//! matched (`usage_call`), and which accounts called which method signed
//! in (`usage_account`), each by UTC day. Both are counted in memory as
//! they come ([`Pending`]) and written in one transaction now and then
//! ([`Index::flush_usage`]), as the index has one connection, for no
//! request to wait on a write; which accounts called what is kept
//! [`KEPT`] days. The rest of the report is read from what the index
//! holds: the records people made, public and in the private accounts'
//! and close friends' spaces ([`Where`]), and each feature flag's history
//! (`flag_change`, [`super::flags`]).
//!
//! Every statement here is an admin's alone, a few times a day: a
//! statement that sorts or scans what grows with the network says so.

use super::Index;
use super::stories::STORY;
use crate::flags::{CLOSE_FRIENDS, MODERATION_INBOX, PRIVATE_ACCOUNTS};
use crate::private::Kind;
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// How many days, today the last, which accounts called what is kept.
pub const KEPT: u64 = 30;

/// A UTC day, counted in days since 1970 began, of `secs` since then.
pub fn day_of(secs: u64) -> u64 {
    secs / 86_400
}

/// Today, UTC ([`day_of`]).
pub fn today() -> u64 {
    day_of(grain::keys::now_secs())
}

/// `day` ([`day_of`]) as `YYYY-MM-DD`, as the tables keep it.
pub fn date(day: u64) -> String {
    let mut iso = grain::keys::iso(day * 86_400 * 1_000_000);
    iso.truncate("YYYY-MM-DD".len());
    iso
}

/// Calls of a route, and those failed (5xx).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Calls {
    pub calls: i64,
    pub failed: i64,
}

/// What was counted and not yet written ([`Index::flush_usage`]): the
/// calls of each route, and the accounts that called each method, by day.
#[derive(Debug, Default)]
pub struct Pending {
    calls: HashMap<u64, HashMap<String, Calls>>,
    accounts: HashMap<u64, HashMap<String, HashSet<String>>>,
}

impl Pending {
    /// Counts a call of `route` on `day`, failed or not.
    pub fn call(&mut self, day: u64, route: &str, failed: bool) {
        let one = Calls {
            calls: 1,
            failed: i64::from(failed),
        };
        self.add(day, route, one);
    }

    fn add(&mut self, day: u64, route: &str, n: Calls) {
        let routes = self.calls.entry(day).or_default();
        if let Some(counted) = routes.get_mut(route) {
            counted.calls += n.calls;
            counted.failed += n.failed;
            return;
        }
        routes.insert(route.to_string(), n);
    }

    /// Notes that `did` called `method` signed in on `day`.
    pub fn account(&mut self, day: u64, method: &str, did: &str) {
        let methods = self.accounts.entry(day).or_default();
        if let Some(dids) = methods.get_mut(method) {
            if !dids.contains(did) {
                dids.insert(did.to_string());
            }
            return;
        }
        methods.insert(method.to_string(), HashSet::from([did.to_string()]));
    }

    /// The calls counted, as `(day, route, calls)`.
    pub fn calls(&self) -> impl Iterator<Item = (u64, &str, Calls)> + '_ {
        self.calls.iter().flat_map(|(&day, routes)| {
            routes
                .iter()
                .map(move |(route, &n)| (day, route.as_str(), n))
        })
    }

    /// The accounts noted, as `(day, method, did)`.
    pub fn accounts(&self) -> impl Iterator<Item = (u64, &str, &str)> + '_ {
        self.accounts.iter().flat_map(|(&day, methods)| {
            methods.iter().flat_map(move |(method, dids)| {
                dids.iter()
                    .map(move |did| (day, method.as_str(), did.as_str()))
            })
        })
    }

    /// `other` counted too, as when writing it failed.
    fn absorb(&mut self, other: Pending) {
        for (day, routes) in other.calls {
            for (route, n) in routes {
                self.add(day, &route, n);
            }
        }
        for (day, methods) in other.accounts {
            for (method, dids) in methods {
                for did in dids {
                    self.account(day, &method, &did);
                }
            }
        }
    }

    /// Forgets that `did` called anything, as its account is purged.
    pub fn forget(&mut self, did: &str) {
        let each = self.accounts.values_mut().flat_map(HashMap::values_mut);
        each.for_each(|dids| _ = dids.remove(did));
    }
}

const CALL_SQL: &str = "INSERT INTO usage_call (day, route, calls, failed) VALUES (?1, ?2, ?3, ?4)
  ON CONFLICT (day, route) DO UPDATE SET
    calls = calls + excluded.calls, failed = failed + excluded.failed";
const ACCOUNT_SQL: &str =
    "INSERT OR IGNORE INTO usage_account (day, method, did) VALUES (?1, ?2, ?3)";
const PRUNE_SQL: &str = "DELETE FROM usage_account WHERE day < ?1";

/// What the report holds, as `social.grain.admin.getUsage` answers it.
#[derive(Debug, Serialize)]
pub struct Usage {
    pub internal: i64,
    pub network: Network,
    pub days: Vec<Day>,
    pub methods: Vec<Method>,
    pub flags: Vec<Flag>,
    pub funnels: Vec<Funnel>,
}

/// `social.grain.admin.getUsage#network`.
#[derive(Debug, Serialize)]
pub struct Network {
    pub accounts: i64,
    pub writers7: i64,
    pub writers30: i64,
    pub active7: i64,
    pub active30: i64,
}

/// `social.grain.admin.getUsage#day`: each post counted where it was
/// made, of every audience, and those of a space apart as well.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    pub signups: i64,
    pub galleries: i64,
    pub private_galleries: i64,
    pub stories: i64,
    pub private_stories: i64,
    pub friends_stories: i64,
    pub favorites: i64,
    pub comments: i64,
    pub follows: i64,
    pub writers: i64,
    pub active: i64,
    pub requests: i64,
    pub failed: i64,
}

/// `social.grain.admin.getUsage#method`.
#[derive(Debug, Serialize)]
pub struct Method {
    pub route: String,
    pub calls: i64,
    pub failed: i64,
    pub accounts: i64,
}

/// `social.grain.admin.getUsage#flag`.
#[derive(Debug, Serialize)]
pub struct Flag {
    pub name: String,
    pub all: bool,
    pub accounts: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<i64>,
    pub changes: Vec<FlagChange>,
}

/// `social.grain.admin.getUsage#flagChange`.
#[derive(Debug, Serialize)]
pub struct FlagChange {
    pub at: String,
    pub all: bool,
    pub accounts: i64,
}

/// `social.grain.admin.getUsage#funnel`.
#[derive(Debug, Serialize)]
pub struct Funnel {
    pub name: &'static str,
    pub started: i64,
    pub reached: i64,
}

/// What counts as using what each flag gates, where grain-serve sees it:
/// its name, what it says, and SQL counting the accounts that did it from
/// `?1` up to `?2`, leaving out those of the JSON array `?3`. A flag with
/// none has no signal.
const SIGNALS: [(&str, &str, &str); 5] = [
    (
        MODERATION_INBOX,
        "opened the Moderation inbox",
        "SELECT count(DISTINCT did) FROM usage_account
          WHERE day >= ?1 AND day < ?2
            AND method IN ('social.grain.moderation.listActions',
              'social.grain.moderation.listReports', 'social.grain.moderation.getStanding')
            AND did NOT IN (SELECT value FROM json_each(?3))
          -- sorts: usage_account, as only an admin asks",
    ),
    (
        PRIVATE_ACCOUNTS,
        "made their account private",
        "SELECT count(*) FROM private_space
          WHERE held_at >= ?1 AND held_at < ?2 AND did NOT IN (SELECT value FROM json_each(?3))
          -- scans: private_space, as only an admin asks",
    ),
    (
        CLOSE_FRIENDS,
        "posted a story to close friends",
        "SELECT count(DISTINCT did) FROM friends_record
          WHERE collection = 'social.grain.story' AND created_at >= ?1 AND created_at < ?2
            AND did NOT IN (SELECT value FROM json_each(?3))
          -- sorts: friends_record, as only an admin asks",
    ),
    (
        "videoStories",
        "posted a video story",
        "SELECT count(DISTINCT did) FROM (
            SELECT did FROM story
              WHERE video IS NOT NULL AND created_at >= ?1 AND created_at < ?2
            UNION ALL
            SELECT did FROM story_video WHERE created_at >= ?1 AND created_at < ?2)
          WHERE did NOT IN (SELECT value FROM json_each(?3))
          -- scans: story_video, as only an admin asks
          -- sorts: story, story_video, as only an admin asks",
    ),
    (
        "storyComposer",
        "posted a story",
        "SELECT count(DISTINCT did) FROM (
            SELECT did FROM story WHERE created_at >= ?1 AND created_at < ?2
            UNION ALL
            SELECT did FROM friends_record
              WHERE collection = 'social.grain.story' AND created_at >= ?1 AND created_at < ?2
            UNION ALL
            SELECT did FROM private_record
              WHERE collection = 'social.grain.story' AND created_at >= ?1 AND created_at < ?2)
          WHERE did NOT IN (SELECT value FROM json_each(?3))
          -- sorts: story, friends_record, private_record, as only an admin asks",
    ),
];

/// Where posts of one kind are kept: a public table, with the column a
/// post's day is read from, or the records of a collection in the spaces
/// of a [`Kind`], a private account's or an account's close friends'.
#[derive(Debug, Clone, Copy)]
enum Where {
    Public(&'static str, &'static str),
    Space(Kind, &'static str),
}

impl Where {
    /// Who made each of its posts (`did`) and when (`at`), from `?1` up to
    /// `?2`, saying what it sorts and scans: a space's records of most
    /// collections have no index by when they were made, which is all a
    /// space's record says of it.
    fn made(self) -> String {
        match self {
            Where::Public(table, at) => format!(
                "SELECT did, {at} AS at FROM {table} WHERE {at} >= ?1 AND {at} < ?2
                  -- sorts: {table}, as only an admin asks\n"
            ),
            Where::Space(kind, collection) => {
                let table = format!("{}_record", kind.name());
                format!(
                    "SELECT did, created_at AS at FROM {table}
                      WHERE collection = '{collection}' AND created_at >= ?1 AND created_at < ?2
                      -- scans: {table}, as only an admin asks
                      -- sorts: {table}, as only an admin asks\n"
                )
            }
        }
    }

    /// Whether the account of `p`, a profile, made one of its posts when
    /// the profile was made or since.
    fn since_profile(self) -> String {
        match self {
            Where::Public(table, _) => format!(
                "EXISTS (SELECT 1 FROM {table} t
                  WHERE t.did = p.did AND t.created_at >= p.created_at)"
            ),
            Where::Space(kind, collection) => format!(
                "EXISTS (SELECT 1 FROM {}_record t
                  WHERE t.did = p.did AND t.collection = '{collection}'
                    AND t.created_at >= p.created_at)",
                kind.name()
            ),
        }
    }
}

/// Who made each of `posts` and when ([`Where::made`]), as one.
fn made(posts: &[Where]) -> String {
    let each: Vec<String> = posts.iter().map(|w| w.made()).collect();
    each.join("UNION ALL ")
}

const PRIVATE_GALLERIES: Where = Where::Space(Kind::Private, "social.grain.gallery");
const PRIVATE_STORIES: Where = Where::Space(Kind::Private, STORY);
const FRIENDS_STORIES: Where = Where::Space(Kind::CloseFriends, STORY);

/// The posts of each kind, of every audience: public, a private
/// account's in its space, and its close friends' stories in theirs, with
/// the favorites and comments of what each space holds. Follows are
/// public alone.
const GALLERIES: &[Where] = &[Where::Public("gallery", "sort_at"), PRIVATE_GALLERIES];
const STORIES: &[Where] = &[
    Where::Public("story", "created_at"),
    PRIVATE_STORIES,
    FRIENDS_STORIES,
];
const FAVORITES: &[Where] = &[
    Where::Public("favorite", "created_at"),
    Where::Space(Kind::Private, "social.grain.favorite"),
    Where::Space(Kind::CloseFriends, "social.grain.favorite"),
];
const COMMENTS: &[Where] = &[
    Where::Public("comment", "created_at"),
    Where::Space(Kind::Private, "social.grain.comment"),
    Where::Space(Kind::CloseFriends, "social.grain.comment"),
];
const FOLLOWS: &[Where] = &[Where::Public("follow", "created_at")];

/// Who wrote what and when, from `?1` up to `?2`: every post of every
/// kind ([`made`]).
fn written() -> String {
    made(&[GALLERIES, STORIES, FAVORITES, COMMENTS, FOLLOWS].concat())
}

/// What `?3`, a JSON array of DIDs, leaves out.
const NOT_INTERNAL: &str = "did NOT IN (SELECT value FROM json_each(?3))";

/// The records counted each day: the posts, and the field of [`Day`]
/// they count.
type Counted = (&'static [Where], fn(&mut Day) -> &mut i64);
const COUNTED: [Counted; 9] = [
    (&[Where::Public("profile", "created_at")], |d| {
        &mut d.signups
    }),
    (GALLERIES, |d| &mut d.galleries),
    (&[PRIVATE_GALLERIES], |d| &mut d.private_galleries),
    (STORIES, |d| &mut d.stories),
    (&[PRIVATE_STORIES], |d| &mut d.private_stories),
    (&[FRIENDS_STORIES], |d| &mut d.friends_stories),
    (FAVORITES, |d| &mut d.favorites),
    (COMMENTS, |d| &mut d.comments),
    (FOLLOWS, |d| &mut d.follows),
];

/// The funnels: each name, and the posts that reached it.
const FUNNELS: [(&str, &[Where]); 3] = [
    ("signup-gallery", GALLERIES),
    ("signup-story", STORIES),
    ("signup-follow", FOLLOWS),
];

impl Index {
    /// Counts a call of `route` today, failed or not, for the next
    /// [`Index::flush_usage`].
    pub fn count_call(&self, route: &str, failed: bool) {
        self.usage.lock().unwrap().call(today(), route, failed);
    }

    /// Notes that `did` called `method` signed in today, for the next
    /// [`Index::flush_usage`].
    pub fn count_account(&self, method: &str, did: &str) {
        self.usage.lock().unwrap().account(today(), method, did);
    }

    /// Writes what was counted since it was last written, as one step,
    /// and forgets which accounts called what before the last [`KEPT`]
    /// days. What failed to be written is kept to write again. What it
    /// writes is taken with the index held, as [`Index::purge`] holds it
    /// to forget an account's calls: a purge comes before the take, and
    /// none of them is written, or after the write, and deletes them.
    pub fn flush_usage(&self) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let pending = std::mem::take(&mut *self.usage.lock().unwrap());
        let written = write_usage(&mut db, &pending);
        if written.is_err() {
            self.usage.lock().unwrap().absorb(pending);
        }
        written
    }

    /// Forgets, with the index held ([`Index::flush_usage`]), that `did`
    /// called anything not yet written.
    pub(super) fn forget_usage(&self, did: &str) {
        self.usage.lock().unwrap().forget(did);
    }

    /// How Grain was used over the last `days` days, today the last, as
    /// `social.grain.admin.getUsage` reports it, `admins` among the
    /// internal accounts no count of accounts counts. What was counted and
    /// not yet written is not in it ([`Index::flush_usage`]).
    pub fn usage(&self, days: u64, admins: &[String]) -> rusqlite::Result<Usage> {
        let today = today();
        let first = (today + 1).saturating_sub(days.max(1));
        let (from, end) = (date(first), date(today + 1));
        let db = self.db.lock().unwrap();
        let internal = internal(&db, admins)?;
        let leaving = serde_json::to_string(&internal).expect("DIDs are JSON");
        let since = |n: u64| date((today + 1).saturating_sub(n));
        let profiles = "SELECT count(*) FROM profile -- scans: profile, as only an admin asks";
        let network = Network {
            accounts: db.query_row(profiles, [], |r| r.get(0))?,
            writers7: writers(&db, &since(7), &end, &leaving)?,
            writers30: writers(&db, &since(30), &end, &leaving)?,
            active7: active(&db, &since(7), &end, &leaving)?,
            active30: active(&db, &since(30), &end, &leaving)?,
        };
        Ok(Usage {
            internal: internal.len() as i64,
            network,
            days: each_day(&db, first, today, &leaving)?,
            methods: methods(&db, &from, &end, &leaving)?,
            flags: flags(&db, &from, &end, &leaving)?,
            funnels: funnels(&db, &from, &end, &leaving)?,
        })
    }
}

/// Writes `pending` to `db` as one step, and forgets which accounts
/// called what before the last [`KEPT`] days.
fn write_usage(db: &mut Connection, pending: &Pending) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    {
        let mut call = tx.prepare_cached(CALL_SQL)?;
        for (day, route, n) in pending.calls() {
            call.execute(params![date(day), route, n.calls, n.failed])?;
        }
        let mut account = tx.prepare_cached(ACCOUNT_SQL)?;
        for (day, method, did) in pending.accounts() {
            account.execute(params![date(day), method, did])?;
        }
    }
    let kept_from = date((today() + 1).saturating_sub(KEPT));
    tx.execute(PRUNE_SQL, [kept_from])?;
    tx.commit()
}

/// The internal accounts: `admins`, and every account a flag names.
fn internal(db: &Connection, admins: &[String]) -> rusqlite::Result<BTreeSet<String>> {
    let mut internal: BTreeSet<String> = admins.iter().cloned().collect();
    let mut stmt = db.prepare("SELECT DISTINCT did FROM flag_member")?;
    for did in stmt.query_map([], |r| r.get(0))? {
        internal.insert(did?);
    }
    Ok(internal)
}

/// The accounts but those of `leaving` that wrote ([`written`]) from
/// `from` up to `end`.
fn writers(db: &Connection, from: &str, end: &str, leaving: &str) -> rusqlite::Result<i64> {
    let sql = format!(
        "SELECT count(DISTINCT did) FROM ({}) WHERE {NOT_INTERNAL}",
        written()
    );
    db.query_row(&sql, [from, end, leaving], |r| r.get(0))
}

/// The accounts but those of `leaving` that called Grain signed in from
/// `from` up to `end`.
fn active(db: &Connection, from: &str, end: &str, leaving: &str) -> rusqlite::Result<i64> {
    let sql = format!(
        "SELECT count(DISTINCT did) FROM usage_account
          WHERE day >= ?1 AND day < ?2 AND {NOT_INTERNAL}
          -- sorts: usage_account, as only an admin asks"
    );
    db.query_row(&sql, [from, end, leaving], |r| r.get(0))
}

/// Each day from `first` to `last`, oldest first, zeros where nothing.
fn each_day(db: &Connection, first: u64, last: u64, leaving: &str) -> rusqlite::Result<Vec<Day>> {
    let (from, end) = (date(first), date(last + 1));
    let ranged = [from.as_str(), end.as_str()];
    let left = [from.as_str(), end.as_str(), leaving];
    let mut days: BTreeMap<String, Day> = (first..=last)
        .map(|d| {
            let date = date(d);
            (
                date.clone(),
                Day {
                    date,
                    ..Day::default()
                },
            )
        })
        .collect();
    for (posts, field) in COUNTED {
        let sql = format!(
            "SELECT substr(at, 1, 10), count(*) FROM ({}) GROUP BY 1",
            made(posts)
        );
        per_day(db, &sql, &ranged, &mut days, |day, n, _| *field(day) = n)?;
    }
    let sql = format!(
        "SELECT substr(at, 1, 10), count(DISTINCT did) FROM ({})
          WHERE {NOT_INTERNAL} GROUP BY 1",
        written()
    );
    per_day(db, &sql, &left, &mut days, |day, n, _| day.writers = n)?;
    let sql = format!(
        "SELECT day, count(DISTINCT did) FROM usage_account
          WHERE day >= ?1 AND day < ?2 AND {NOT_INTERNAL} GROUP BY day
          -- sorts: usage_account, as only an admin asks"
    );
    per_day(db, &sql, &left, &mut days, |day, n, _| day.active = n)?;
    let sql = "SELECT day, sum(calls), sum(failed) FROM usage_call
      WHERE day >= ?1 AND day < ?2 GROUP BY day";
    let requests = |day: &mut Day, n, m| (day.requests, day.failed) = (n, m);
    per_day(db, sql, &ranged, &mut days, requests)?;
    Ok(days.into_values().collect())
}

/// Runs `sql`, rows of a day (`YYYY-MM-DD`), a count and, if it has a
/// third column, another, and has `set` put the counts in each of `days`
/// it names.
fn per_day(
    db: &Connection,
    sql: &str,
    params: &[&str],
    days: &mut BTreeMap<String, Day>,
    set: impl Fn(&mut Day, i64, i64),
) -> rusqlite::Result<()> {
    let mut stmt = db.prepare(sql)?;
    let more = stmt.column_count() > 2;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    while let Some(r) = rows.next()? {
        let date: String = r.get(0)?;
        let m = if more { r.get(2)? } else { 0 };
        let Some(day) = days.get_mut(&date) else {
            continue;
        };
        set(day, r.get(1)?, m);
    }
    Ok(())
}

/// Each route called from `from` up to `end`, the most called first, with
/// the accounts but those of `leaving` that called its method signed in.
fn methods(db: &Connection, from: &str, end: &str, leaving: &str) -> rusqlite::Result<Vec<Method>> {
    let sql = format!(
        "SELECT method, count(DISTINCT did) FROM usage_account
          WHERE day >= ?1 AND day < ?2 AND {NOT_INTERNAL} GROUP BY method
          -- sorts: usage_account, as only an admin asks"
    );
    let mut stmt = db.prepare(&sql)?;
    let accounts: HashMap<String, i64> = stmt
        .query_map([from, end, leaving], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let sql = "SELECT route, sum(calls), sum(failed) FROM usage_call
      WHERE day >= ?1 AND day < ?2 GROUP BY route ORDER BY sum(calls) DESC, route";
    let mut stmt = db.prepare(sql)?;
    let method = |r: &rusqlite::Row| -> rusqlite::Result<Method> {
        let route: String = r.get(0)?;
        let method = route.strip_prefix("/xrpc/");
        let accounts = method.and_then(|m| accounts.get(m)).copied();
        let (calls, failed) = (r.get(1)?, r.get(2)?);
        let accounts = accounts.unwrap_or_default();
        Ok(Method {
            route,
            calls,
            failed,
            accounts,
        })
    };
    stmt.query_map([from, end], method)?.collect()
}

/// Each flag kept, by name, with its history and, where it has a signal
/// ([`SIGNALS`]), the accounts but those of `leaving` that used what it
/// gates from `from` up to `end`.
fn flags(db: &Connection, from: &str, end: &str, leaving: &str) -> rusqlite::Result<Vec<Flag>> {
    let sql = "SELECT f.name, f.all_on, (SELECT count(*) FROM flag_member m WHERE m.name = f.name)
      FROM flag f ORDER BY f.name";
    let mut stmt = db.prepare(sql)?;
    let kept: Vec<(String, bool, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut history =
        db.prepare("SELECT at, all_on, accounts FROM flag_change WHERE name = ?1 ORDER BY at")?;
    let change = |r: &rusqlite::Row| -> rusqlite::Result<FlagChange> {
        let (at, all, accounts) = (r.get(0)?, r.get(1)?, r.get(2)?);
        Ok(FlagChange { at, all, accounts })
    };
    let mut flags = Vec::with_capacity(kept.len());
    for (name, all, accounts) in kept {
        let changes = history
            .query_map([&name], change)?
            .collect::<rusqlite::Result<_>>()?;
        let signal = SIGNALS.iter().find(|(flag, _, _)| *flag == name);
        let (signal, used) = match signal {
            Some((_, signal, sql)) => {
                let used = db.query_row(sql, [from, end, leaving], |r| r.get(0))?;
                (Some(*signal), Some(used))
            }
            None => (None, None),
        };
        flags.push(Flag {
            name,
            all,
            accounts,
            signal,
            used,
            changes,
        });
    }
    Ok(flags)
}

/// Of the accounts but those of `leaving` whose profile was made from
/// `from` up to `end`, how many went on to post ([`FUNNELS`]).
fn funnels(db: &Connection, from: &str, end: &str, leaving: &str) -> rusqlite::Result<Vec<Funnel>> {
    FUNNELS
        .iter()
        .map(|&(name, posts)| -> rusqlite::Result<Funnel> {
            let posted: Vec<String> = posts.iter().map(|w| w.since_profile()).collect();
            let sql = format!(
                "SELECT count(*), coalesce(sum({}), 0)
                  FROM profile p
                  WHERE p.created_at >= ?1 AND p.created_at < ?2
                    AND p.did NOT IN (SELECT value FROM json_each(?3))",
                posted.join(" OR ")
            );
            let (started, reached) =
                db.query_row(&sql, [from, end, leaving], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(Funnel {
                name,
                started,
                reached,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
