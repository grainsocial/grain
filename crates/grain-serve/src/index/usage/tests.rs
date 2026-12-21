use super::*;

const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";

#[test]
fn days_are_utc_dates() {
    assert_eq!(date(0), "1970-01-01");
    assert_eq!(date(20_803), "2026-12-16");
    assert_eq!(date(21_243), "2028-02-29");
    // The last second of a day is of it; the next, of the next.
    let midnight = 20_804 * 86_400;
    assert_eq!(day_of(midnight - 1), 20_803);
    assert_eq!(day_of(midnight), 20_804);
    assert_eq!(date(today()), grain::keys::now_iso()[..10]);
}

#[test]
fn calls_and_accounts_are_counted_once_each() {
    let mut pending = Pending::default();
    pending.call(1, "/xrpc/a.b.c", false);
    pending.call(1, "/xrpc/a.b.c", true);
    pending.call(2, "/xrpc/a.b.c", false);
    pending.call(1, "/x/{n}", false);
    pending.account(1, "a.b.c", ALICE);
    pending.account(1, "a.b.c", ALICE);
    pending.account(1, "a.b.c", BOB);
    pending.account(1, "a.b.d", ALICE);
    pending.account(2, "a.b.c", ALICE);
    let mut calls: Vec<_> = pending.calls().collect();
    calls.sort();
    let n = |calls, failed| Calls { calls, failed };
    assert_eq!(
        calls,
        [
            (1, "/x/{n}", n(1, 0)),
            (1, "/xrpc/a.b.c", n(2, 1)),
            (2, "/xrpc/a.b.c", n(1, 0))
        ]
    );
    let mut accounts: Vec<_> = pending.accounts().collect();
    accounts.sort();
    assert_eq!(
        accounts,
        [
            (1, "a.b.c", ALICE),
            (1, "a.b.c", BOB),
            (1, "a.b.d", ALICE),
            (2, "a.b.c", ALICE)
        ]
    );
    // Counted again into another, as when writing it failed.
    let mut again = Pending::default();
    again.call(1, "/xrpc/a.b.c", false);
    again.account(1, "a.b.c", ALICE);
    again.absorb(pending);
    let calls: Vec<_> = again.calls().filter(|c| c.1 == "/xrpc/a.b.c").collect();
    assert!(calls.contains(&(1, "/xrpc/a.b.c", n(3, 1))));
    assert_eq!(again.accounts().count(), 4);
}

#[test]
fn what_is_counted_is_written_and_old_accounts_forgotten() {
    let index = Index::memory().unwrap();
    let today = today();
    index.count_call("/xrpc/a.b.c", false);
    index.count_call("/xrpc/a.b.c", true);
    index.count_account("a.b.c", ALICE);
    index.count_account("a.b.c", BOB);
    {
        let mut pending = index.usage.lock().unwrap();
        pending.call(today - 40, "/xrpc/a.b.c", false);
        pending.account(today - 40, "a.b.c", ALICE);
        pending.account(today + 1 - KEPT, "a.b.c", ALICE);
    }
    index.flush_usage().unwrap();
    // Written once: a flush with nothing new adds nothing.
    index.flush_usage().unwrap();
    let calls: Vec<(String, i64, i64)> = index.read(|db| {
        let sql = "SELECT day, calls, failed FROM usage_call ORDER BY day";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    });
    assert_eq!(
        calls,
        [(date(today - 40), 1, 0), (date(today), 2, 1)],
        "calls are kept for good"
    );
    let days: Vec<String> = index.read(|db| {
        let sql = "SELECT DISTINCT day FROM usage_account ORDER BY day -- scans: usage_account, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get(0));
        rows.unwrap().map(Result::unwrap).collect()
    });
    assert_eq!(days, [date(today + 1 - KEPT), date(today)]);
    // Counted again, added to what was written.
    index.count_call("/xrpc/a.b.c", false);
    index.flush_usage().unwrap();
    let usage = index.usage(1, &[BOB.to_string()]).unwrap();
    assert_eq!(usage.internal, 1);
    assert_eq!(usage.days.len(), 1);
    let day = &usage.days[0];
    assert_eq!(
        (day.date.as_str(), day.requests, day.failed, day.active),
        (date(today).as_str(), 3, 1, 1)
    );
    assert_eq!(usage.methods.len(), 1);
    let method = &usage.methods[0];
    assert_eq!(
        (method.route.as_str(), method.calls, method.accounts),
        ("/xrpc/a.b.c", 3, 1)
    );
    assert_eq!((usage.network.active7, usage.network.active30), (1, 1));
    // An account gone takes what it called with it.
    index.purge(ALICE).unwrap();
    let usage = index.usage(1, &[]).unwrap();
    assert_eq!(usage.network.active30, 1, "BOB, no longer internal");
}

/// The calls `index` keeps, each `(day, calls)`.
fn written(index: &Index) -> Vec<(String, i64)> {
    index.read(|db| {
        let sql = "SELECT day, calls FROM usage_call ORDER BY day";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    })
}

#[test]
fn what_failed_to_be_written_is_written_next_time() {
    let index = Index::memory().unwrap();
    let table = "CREATE TABLE usage_call (
      day TEXT NOT NULL, route TEXT NOT NULL, calls INTEGER NOT NULL, failed INTEGER NOT NULL,
      PRIMARY KEY (day, route)) WITHOUT ROWID";
    index
        .writing(|db| db.execute_batch("DROP TABLE usage_call"))
        .unwrap();
    index.count_call("/xrpc/a.b.c", false);
    assert!(index.flush_usage().is_err());
    index.writing(|db| db.execute_batch(table)).unwrap();
    index.count_call("/xrpc/a.b.c", false);
    index.flush_usage().unwrap();
    assert_eq!(written(&index), [(date(today()), 2)]);
}

#[tokio::test]
async fn what_is_counted_is_written_as_time_passes() {
    let index = std::sync::Arc::new(Index::memory().unwrap());
    crate::usage::start(index.clone(), std::time::Duration::from_millis(10));
    index.count_call("/xrpc/a.b.c", false);
    for _ in 0..200 {
        if !written(&index).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(written(&index), [(date(today()), 1)]);
}

#[test]
fn an_account_purged_before_its_calls_are_written_leaves_none() {
    let index = Index::memory().unwrap();
    index.count_account("a.b.c", ALICE);
    index.count_account("a.b.c", BOB);
    index.purge(ALICE).unwrap();
    index.flush_usage().unwrap();
    let dids: Vec<String> = index.read(|db| {
        let sql = "SELECT did FROM usage_account -- scans: usage_account, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get(0));
        rows.unwrap().map(Result::unwrap).collect()
    });
    assert_eq!(dids, [BOB]);
}
