//! Reading the index by SQL, for its admins (`social.grain.admin.queryIndex`,
//! [`crate::query`]): one statement that reads, on a connection of its
//! own, which can write nothing, so that a slow one holds up no one; with
//! the time, the rows and the size of its answer bounded.
//!
//! The index holds what no admin should be handed by a query tool, whose
//! answer may go to a model: keys and tokens, what people wrote in
//! messages, members-only pools, private accounts' and close friends'
//! spaces, secret groups, and what is about the safety of a child, its
//! reports and labels among them. So it reads the tables of [`READABLE`]
//! as they are and those of [`filters`] through views that leave rows out,
//! and refuses any other, one added since among them, until it is named
//! there.

use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a statement may run.
pub const LONGEST: Duration = Duration::from_secs(5);
/// The most rows an answer holds.
pub const MOST_ROWS: usize = 1000;
/// The most bytes of names and values an answer holds, and the most one
/// value does.
const MOST_BYTES: usize = 512 * 1024;

/// The tables read as they are. Left out on purpose:
///
/// - `oauth_key`, `push_token`, `group_session`: keys, tokens and sessions;
/// - `chat_*`, `account_log`: who messages whom, and what they say;
/// - `pool_record`, `private_record`, `friends_record` and their spaces'
///   members, labels and takedowns, `group_request`, `group_notice` and
///   `follow_denied`: what was shown to a few, and to whom;
/// - `report`, `moderation_notice`, `classification`, `csam_*`,
///   `clip_check`, `story_hold`, `takedown` and every table of labels: the
///   safety of a child may be what one is about, which no model is shown
///   (`grain-mcp`);
/// - the search indexes, which hold again what the rest does.
///
/// Those [`filters`] names are read through its views alone.
pub const READABLE: &[&str] = &[
    "block",
    "bsky_follow",
    "favorite",
    "flag",
    "flag_change",
    "flag_member",
    "follow",
    "friends_space",
    "gallery_genre",
    "gallery_item",
    "genre_tag",
    "germ_declaration",
    "group_declaration",
    "group_submission",
    "mention",
    "mute",
    "notification_pref",
    "notification_seen",
    "preference",
    "private_space",
    "push_record",
    "record_rev",
    "repo",
    "space_support",
    "stream_cursor",
    "usage_account",
    "usage_call",
    "video_delete",
    "year_rank",
];

/// The tables read through a view of the same name, each with what it
/// keeps of its rows `t`, as SQL:
///
/// - what people wrote, but an account's whom a child-safety report or
///   label is about (`withheld`, as [`super::Index::child_safety`] has
///   them), and a comment on one of its records: of those `grain-mcp`
///   shows a model ids and dates alone;
/// - a group's face, rules, members and galleries, where its face is
///   anyone's ([`crate::read::group::face_public`]): a secret group's are
///   its members' alone;
/// - who watched a public story, not one in a space.
pub fn filters() -> [(&'static str, String); 13] {
    let unheld = |did: &str| format!("{did} NOT IN (SELECT did FROM temp.withheld)");
    let public = crate::read::group::face_public("v");
    let in_public = format!("t.group_did IN (SELECT v.did FROM main.group_view v WHERE {public})");
    let comment = format!("{} AND {}", unheld("t.did"), unheld(&author("t.subject")));
    [
        ("bsky_post", unheld("t.did")),
        ("comment", comment),
        ("gallery", unheld("t.did")),
        ("photo", unheld("t.did")),
        ("photo_exif", unheld("t.did")),
        ("profile", unheld("t.did")),
        ("story", unheld("t.did")),
        ("story_video", unheld("t.did")),
        ("story_view", "substr(t.subject, 1, 5) = 'at://'".into()),
        ("group_view", crate::read::group::face_public("t")),
        ("group_rule", in_public.clone()),
        ("group_member", in_public.clone()),
        ("group_galleries", in_public),
    ]
}

/// SQL for the account `uri`, a DID or an `at://` URI, is of.
fn author(uri: &str) -> String {
    format!(
        "(CASE WHEN {uri} LIKE 'did:%' THEN {uri}
          ELSE substr({uri}, 6, instr(substr({uri}, 6), '/') - 1) END)"
    )
}

/// What else may be read: the schema, and the functions that give rows.
const ALSO: [&str; 4] = ["sqlite_master", "sqlite_schema", "json_each", "json_tree"];

/// A statement's answer.
#[derive(Debug)]
pub struct Answer {
    /// Its columns' names, in order, each its own: one said twice has a
    /// number after it.
    pub columns: Vec<String>,
    /// Its rows, each a value by its column's name.
    pub rows: Vec<Map<String, Value>>,
    /// Whether there were more rows than were answered.
    pub truncated: bool,
}

/// `sql`, one statement that reads, answered by the index at `path`; or
/// why it is not, in words for who wrote it.
pub fn run(path: &Path, sql: &str, longest: Duration) -> Result<Answer, String> {
    let refused = Arc::new(Mutex::new(None));
    run_on(path, sql, longest, &refused).map_err(|e| {
        let refused = refused.lock().unwrap().take();
        refused.unwrap_or_else(|| match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::OperationInterrupted) => {
                format!("it ran past {} seconds, and was stopped", longest.as_secs())
            }
            _ => e.to_string(),
        })
    })
}

/// [`run`], the first thing it was refused said in `refused`.
fn run_on(
    path: &Path,
    sql: &str,
    longest: Duration,
    refused: &Arc<Mutex<Option<String>>>,
) -> rusqlite::Result<Answer> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)?;
    db.busy_timeout(longest)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, MOST_BYTES as i32)?;
    let mut nonce = [0u8; 16];
    SystemRandom::new()
        .fill(&mut nonce)
        .expect("the system gives random bytes");
    let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let nonce = format!("filter_{nonce}");
    filter(&db, &nonce)?;
    let held: HashSet<String> = {
        let names = "SELECT name FROM sqlite_master UNION SELECT name FROM sqlite_temp_master";
        let mut stmt = db.prepare(names)?;
        let names = stmt.query_map([], |r| r.get(0))?;
        names.collect::<rusqlite::Result<_>>()?
    };
    let views: HashSet<&str> = filters().iter().map(|(table, _)| *table).collect();
    let said = refused.clone();
    db.authorizer(Some(move |asked: AuthContext<'_>| {
        let Some(why) = refusal(&asked, &held, &views, &nonce) else {
            return Authorization::Allow;
        };
        said.lock().unwrap().get_or_insert(why);
        Authorization::Deny
    }))?;
    let until = Instant::now() + longest;
    db.progress_handler(1000, Some(move || Instant::now() > until))?;

    let mut stmt = db.prepare(sql)?;
    let columns = named(&stmt.column_names());
    let mut size: usize = columns.iter().map(String::len).sum();
    let mut answer = Answer {
        columns,
        rows: Vec::new(),
        truncated: false,
    };
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let mut values = Map::new();
        for (i, name) in answer.columns.iter().enumerate() {
            let value = value(row.get_ref(i)?);
            size += name.len() + value.as_str().map_or(8, str::len);
            values.insert(name.clone(), value);
        }
        if answer.rows.len() == MOST_ROWS || size > MOST_BYTES {
            answer.truncated = true;
            break;
        }
        answer.rows.push(values);
    }
    Ok(answer)
}

/// Makes on `db`, before it is asked anything, a view of each of
/// [`filters`] in `temp`, named for its table, so that it is what the
/// statement reads by that name. It reads a view named `{nonce}_{table}`,
/// which reads the table and keeps what the filter keeps: only there is
/// the table read, as the authorizer knows by the view that reads it
/// ([`refusal`]). The statement cannot name it, as it knows not `nonce`,
/// so no `WITH` of its own takes its place.
fn filter(db: &Connection, nonce: &str) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TEMP TABLE withheld (did TEXT PRIMARY KEY) WITHOUT ROWID")?;
    {
        let mut add = db.prepare("INSERT OR IGNORE INTO temp.withheld (did) VALUES (?1)")?;
        let reports = "SELECT DISTINCT subject_did, label, reason_type FROM main.report";
        let mut reports = db.prepare(reports)?;
        let mut reports = reports.query([])?;
        while let Some(r) = reports.next()? {
            let (label, reason): (String, Option<String>) = (r.get(1)?, r.get(2)?);
            if grain::labels::child_safety(&label, reason.as_deref()) {
                add.execute([r.get::<_, String>(0)?])?;
            }
        }
    }
    let of = author("uri");
    db.execute(
        &format!(
            "INSERT OR IGNORE INTO temp.withheld (did)
             SELECT {of} FROM main.label WHERE val = ?1
             UNION SELECT {of} FROM main.self_label WHERE val = ?1"
        ),
        [grain::labels::CSAE],
    )?;
    for (table, keeps) in filters() {
        db.execute_batch(&format!(
            "CREATE TEMP VIEW \"{nonce}_{table}\" AS SELECT * FROM main.{table} t WHERE {keeps};
             CREATE TEMP VIEW {table} AS SELECT * FROM temp.\"{nonce}_{table}\";"
        ))?;
    }
    Ok(())
}

/// Why a statement may not do what it `asked`, of an index that holds the
/// tables and views `held`, with [`filter`]'s `views` made with `nonce`;
/// none where it may.
fn refusal(
    asked: &AuthContext<'_>,
    held: &HashSet<String>,
    views: &HashSet<&str>,
    nonce: &str,
) -> Option<String> {
    match asked.action {
        AuthAction::Select | AuthAction::Recursive => None,
        AuthAction::Function { function_name } if function_name != "load_extension" => None,
        AuthAction::Read {
            table_name,
            column_name,
        } => {
            // One read for its rows alone, no column of it: named as the
            // statement names it, which may be its own `WITH`.
            let own = column_name.is_empty()
                && !held.contains(table_name)
                && !table_name.contains("sqlite_")
                && !table_name.starts_with("pragma_");
            // A table read by its filter, a filter by its view, a view by
            // the statement.
            let filtered = asked.accessor.is_some_and(|a| a.starts_with(nonce))
                || table_name.starts_with(nonce)
                || (asked.database_name == Some("temp") && views.contains(table_name));
            let may =
                own || filtered || READABLE.contains(&table_name) || ALSO.contains(&table_name);
            (!may).then(|| format!("{table_name} is not a table a query may read"))
        }
        _ => Some("a query is one statement that reads, as SELECT or WITH".into()),
    }
}

/// `names`, each made its own.
fn named(names: &[&str]) -> Vec<String> {
    let mut own: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let numbered = (2..).map(|n| format!("{name}_{n}"));
        let mut each = std::iter::once(name.to_string()).chain(numbered);
        own.extend(each.find(|n| !own.contains(n)));
    }
    own
}

/// A value as JSON: a real as text, as atproto's data holds no float, and a
/// blob by its size.
fn value(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => n.into(),
        ValueRef::Real(n) => n.to_string().into(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
        ValueRef::Blob(b) => json!(format!("a blob of {} bytes", b.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;

    fn file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let index = Index::open(&path).unwrap();
        index.writing(|db| {
            db.execute_batch(
                "INSERT INTO mute VALUES ('did:plc:a', 'did:plc:b', '1'), ('did:plc:a', 'did:plc:c', '2');
                 INSERT INTO push_token VALUES ('did:plc:a', 'the token', 'ios', '');
                 INSERT INTO oauth_key VALUES ('groups', 'the key');",
            )
            .unwrap();
        });
        (dir, path)
    }

    #[test]
    fn a_statement_is_answered_by_its_columns() {
        let (_dir, path) = file();
        let ask = |sql: &str| run(&path, sql, LONGEST).unwrap();
        let found = ask("SELECT subject, 1.5 AS half, NULL AS none, x'00ff' AS raw,
               count(*) OVER () AS n, count(*) OVER () AS n
             FROM mute ORDER BY subject DESC LIMIT 1;");
        assert_eq!(
            found.columns,
            ["subject", "half", "none", "raw", "n", "n_2"]
        );
        let want = json!({"subject": "did:plc:c", "half": "1.5", "none": null,
            "raw": "a blob of 2 bytes", "n": 2, "n_2": 2});
        assert_eq!(Value::Object(found.rows[0].clone()), want);
        assert!(!found.truncated);
        // Its own tables, counted by no column, the schema, and JSON's.
        for (sql, n) in [
            (
                "WITH mine AS (SELECT did FROM mute) SELECT count(*) AS n FROM mine",
                2,
            ),
            ("SELECT count(*) AS n FROM (SELECT 1 FROM mute) m", 2),
            ("SELECT count(*) AS n FROM mute", 2),
            ("SELECT count(*) AS n FROM json_each('[1,2,3]')", 3),
            (
                "SELECT count(*) AS n FROM sqlite_master WHERE name = 'mute'",
                1,
            ),
        ] {
            assert_eq!(ask(sql).rows[0]["n"], n, "{sql}");
        }
        let series =
            "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 2000)";
        let many = ask(&format!("{series} SELECT i FROM s"));
        assert_eq!((many.rows.len(), many.truncated), (MOST_ROWS, true));
        let large = ask(&format!(
            "{series} SELECT printf('%.*c', 100000, 'x') AS x FROM s"
        ));
        assert_eq!((large.rows.len(), large.truncated), (5, true));
    }

    #[test]
    fn what_is_withheld_is_not_read_and_nothing_is_written() {
        let (_dir, path) = file();
        let refused = |sql: &str| run(&path, sql, Duration::from_secs(1)).unwrap_err();
        for (sql, table) in [
            ("SELECT token FROM push_token", "push_token"),
            ("SELECT count(*) FROM oauth_key", "oauth_key"),
            ("SELECT count(*) FROM oauth_key AS mute", "oauth_key"),
            ("SELECT (SELECT jwk FROM oauth_key) FROM mute", "oauth_key"),
            (
                "WITH mute AS (SELECT * FROM push_token) SELECT * FROM mute",
                "push_token",
            ),
            (
                "SELECT 1 FROM mute WHERE EXISTS (SELECT 1 FROM report)",
                "report",
            ),
            (
                "SELECT * FROM gallery_search_content",
                "gallery_search_content",
            ),
            ("SELECT * FROM chat_message", "chat_message"),
        ] {
            let why = format!("{table} is not a table a query may read");
            assert_eq!(refused(sql), why, "{sql}");
        }
        for sql in [
            "DELETE FROM mute",
            "CREATE TEMP TABLE t (a)",
            "PRAGMA user_version",
            "ATTACH 'other.db' AS other",
        ] {
            let why = refused(sql);
            assert!(why.starts_with("a query is one statement"), "{sql}: {why}");
        }
        assert!(refused("SELECT load_extension('x')").starts_with("a query is one"));
        assert!(refused("SELECT * FROM pragma_table_info('mute')").contains("quer"));
        assert_eq!(
            refused("SELECT 1; SELECT 2"),
            "Multiple statements provided"
        );
        assert!(refused("SELEC 1").contains("syntax error"));
        let endless = "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s)
            SELECT count(*) FROM s";
        assert_eq!(refused(endless), "it ran past 1 seconds, and was stopped");
    }

    #[test]
    fn every_table_read_is_one_of_the_index() {
        let (_dir, path) = file();
        let views = filters().map(|(table, _)| table);
        for table in READABLE.iter().chain(&views) {
            let sql = format!("SELECT * FROM {table} LIMIT 1");
            assert!(run(&path, &sql, LONGEST).is_ok(), "{table}");
        }
    }

    #[test]
    fn what_a_few_may_see_is_left_out_of_what_is_read() {
        let (_dir, path) = file();
        Index::open(&path).unwrap().writing(|db| {
            db.execute_batch(
                "INSERT INTO gallery (uri, cid, did, indexed_at, title, created_at) VALUES
                   ('at://did:plc:a/social.grain.gallery/1', 'c', 'did:plc:a', '', 'kept', ''),
                   ('at://did:plc:x/social.grain.gallery/1', 'c', 'did:plc:x', '', 'reported', ''),
                   ('at://did:plc:y/social.grain.gallery/1', 'c', 'did:plc:y', '', 'labelled', '');
                 INSERT INTO comment (uri, cid, did, indexed_at, text, subject, created_at) VALUES
                   ('at://did:plc:a/social.grain.comment/1', 'c', 'did:plc:a', '', 'on mine',
                    'at://did:plc:a/social.grain.gallery/1', ''),
                   ('at://did:plc:a/social.grain.comment/2', 'c', 'did:plc:a', '', 'on theirs',
                    'at://did:plc:x/social.grain.gallery/1', '');
                 INSERT INTO report (subject_uri, subject_did, label, reason_type, reported_by,
                   created_at) VALUES
                   ('did:plc:a', 'did:plc:a', 'spam', NULL, 'did:plc:b', ''),
                   ('at://did:plc:x/social.grain.gallery/1', 'did:plc:x', 'other',
                    'tools.ozone.report.defs#reasonChildSafetyCSAM', 'did:plc:b', '');
                 INSERT INTO label (src, uri, val, cts) VALUES
                   ('did:plc:grain', 'at://did:plc:y/social.grain.gallery/1', 'csae', '');
                 INSERT INTO group_view (did, galleries, roles, synced_at, meta_refused) VALUES
                   ('did:plc:open', 'public', '{}', '', 0), ('did:plc:secret', 'none', '{}', '', 0),
                   ('did:plc:refused', 'none', '{}', '', 1);
                 INSERT INTO group_declaration (uri, cid, did, indexed_at) VALUES
                   ('at://did:plc:open/org.atgrp.declaration/self', 'c', 'did:plc:open', ''),
                   ('at://did:plc:refused/org.atgrp.declaration/self', 'c', 'did:plc:refused', '');
                 INSERT INTO group_member (group_did, did, roles, confirmed, spaces) VALUES
                   ('did:plc:open', 'did:plc:a', '[]', 1, 1),
                   ('did:plc:secret', 'did:plc:a', '[]', 1, 1),
                   ('did:plc:refused', 'did:plc:a', '[]', 1, 1);
                 INSERT INTO story_view (did, subject, created_at) VALUES
                   ('did:plc:a', 'at://did:plc:b/social.grain.story/1', ''),
                   ('did:plc:a', 'at:space/did:plc:b/social.grain.space.friends/self/did:plc:b/social.grain.story/2', '');",
            )
            .unwrap();
        });
        let ask = |sql: &str| run(&path, sql, LONGEST);
        let column = |sql: &str| -> Vec<Value> {
            let found = ask(sql).unwrap();
            found
                .rows
                .iter()
                .map(|r| r.values().next().unwrap().clone())
                .collect()
        };
        assert_eq!(column("SELECT title FROM gallery ORDER BY title"), ["kept"]);
        assert_eq!(column("SELECT count(*) FROM temp.gallery"), [1]);
        assert_eq!(column("SELECT text FROM comment"), ["on mine"]);
        assert_eq!(
            column("SELECT DISTINCT group_did FROM group_member"),
            ["did:plc:open"]
        );
        assert_eq!(column("SELECT did FROM group_view"), ["did:plc:open"]);
        let joined = "SELECT g.title FROM gallery g JOIN comment c ON c.subject = g.uri";
        assert_eq!(column(joined), ["kept"]);
        assert_eq!(
            column("SELECT subject FROM story_view"),
            ["at://did:plc:b/social.grain.story/1"]
        );
        // Nothing reads the tables but their views, under any name.
        for (sql, table) in [
            ("SELECT title FROM main.gallery", "gallery"),
            ("SELECT count(*) FROM main.gallery", "gallery"),
            (
                "WITH gallery AS (SELECT * FROM main.gallery) SELECT title FROM gallery",
                "gallery",
            ),
            (
                "SELECT title FROM gallery WHERE uri IN (SELECT uri FROM main.gallery)",
                "gallery",
            ),
            ("SELECT * FROM temp.withheld", "withheld"),
            ("SELECT count(*) FROM withheld", "withheld"),
            (
                "SELECT name, sql FROM sqlite_temp_master",
                "sqlite_temp_master",
            ),
            ("SELECT * FROM follow_denied", "follow_denied"),
            ("SELECT * FROM group_notice", "group_notice"),
        ] {
            let why = format!("{table} is not a table a query may read");
            assert_eq!(ask(sql).unwrap_err(), why, "{sql}");
        }
    }
}
