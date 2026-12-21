//! What this server logs of what it serves, and the numbers it keeps
//! (`grain::telemetry`): a line for each request, with the trace its
//! calls hand on, a line for each slow statement of the index's, and
//! `/metrics` and `/log` on a port of their own. `/metrics` adds what
//! waits and what failed, as the index says it ([`crate::index::queues`]),
//! and the feeds it follows.

use crate::App;
use crate::index::moderation::KINDS;
use crate::index::queues::{ClipFailure, Counts, Queues, StreamFailure, Waiting};
use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use grain::telemetry::{self, Fields, Level};
use rusqlite::Connection;
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use std::fmt::Write;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The route a request matched, as the routing finds it.
#[derive(Clone, Default)]
struct Route(Arc<OnceLock<String>>);

/// `routes`, each request through them logged and counted, in a trace
/// of its own or the one its `traceparent` names, which the answer gives
/// back as `x-trace-id`.
pub fn observed(routes: Router) -> Router {
    routes
        .route_layer(axum::middleware::from_fn(matched))
        .layer(axum::middleware::from_fn(observe))
}

async fn matched(req: Request, next: Next) -> Response {
    let path = req.extensions().get::<MatchedPath>();
    if let (Some(route), Some(path)) = (req.extensions().get::<Route>(), path) {
        let _ = route.0.set(path.as_str().to_string());
    }
    next.run(req).await
}

async fn observe(mut req: Request, next: Next) -> Response {
    let started = Instant::now();
    let route = Route::default();
    req.extensions_mut().insert(route.clone());
    let method = req.method().to_string();
    let path = telemetry::short(req.uri().path());
    let agent = req.headers().get(header::USER_AGENT);
    let agent = agent.map(HeaderValue::to_str).and_then(Result::ok);
    let agent = agent.map(str::to_string);
    let parent = req.headers().get("traceparent");
    let trace = telemetry::trace_from(parent.and_then(|v| v.to_str().ok()));
    let mut res = telemetry::traced(trace.clone(), next.run(req)).await;
    let id = HeaderValue::try_from(trace.as_str()).expect("hex is a header value");
    res.headers_mut().insert("x-trace-id", id);
    // Why a response of this server's own failure (5xx) failed: the
    // message its caller is not told ([`atproto_server::Error::internal`]).
    let failed = res.extensions().get::<atproto_server::Error>();
    let cause = failed.filter(|e| e.status.is_server_error());
    let cause = cause.map(|e| format!("{}: {}", e.error, e.message));
    let bytes = axum::body::HttpBody::size_hint(res.body()).exact();
    telemetry::served(&telemetry::Served {
        route: route.0.get().map(String::as_str),
        method: &method,
        path: &path,
        agent: agent.as_deref(),
        status: res.status().as_u16(),
        bytes,
        took: started.elapsed(),
        trace: &trace,
        cause: cause.as_deref(),
    });
    res
}

/// Has `db` log each statement it runs that is slow ([`profiled`]), and
/// hand each to the planner, when they are planned
/// ([`crate::index::plans`]).
pub fn watch(db: &Connection) {
    let mut codes = TraceEventCodes::SQLITE_TRACE_PROFILE;
    if crate::index::plans::planning() {
        codes |= TraceEventCodes::SQLITE_TRACE_STMT;
    }
    db.trace_v2(codes, Some(traced));
}

fn traced(event: TraceEvent<'_>) {
    if let TraceEvent::Stmt(stmt, _) = &event {
        crate::index::plans::check(&stmt.sql());
    }
    if let TraceEvent::Profile(stmt, took) = event {
        profiled(took, &stmt.sql());
    }
}

/// Logs the statement `sql`, which took `took`, if that is a tenth of a
/// slow request or more (`GRAIN_SLOW_MS`, a second unless set): a request
/// seldom runs one statement alone, so one that slow is what made it
/// slow, and the line, in its trace, says which.
fn profiled(took: Duration, sql: &str) {
    if telemetry::slow(took.saturating_mul(10)) {
        telemetry::sql(sql, took);
    }
}

/// What is answered on `--metrics`, a port kept off the proxy: the
/// numbers at `/metrics`, and `PUT /log` setting what is logged, as
/// `RUST_LOG` does.
pub fn admin(app: Arc<App>) -> Router {
    Router::new()
        .route("/metrics", get(metrics))
        .route("/log", put(level))
        .with_state(app)
}

/// Answers [`admin`] on `addr`, if given, and says where.
pub async fn serve_admin(addr: Option<&str>, app: Arc<App>) -> anyhow::Result<()> {
    let Some(addr) = addr else {
        return Ok(());
    };
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let at = format!("http://{}", listener.local_addr()?);
    said("metrics listening", Some(&at));
    tokio::spawn(axum::serve(listener, admin(app)).into_future());
    Ok(())
}

async fn metrics(State(app): State<Arc<App>>) -> Response {
    let mut text = telemetry::metrics();
    if let Some(index) = app.index.clone() {
        feeds(&mut text, &index.feeds.gauged());
        counted(&mut text, &index.counts);
        // Reading the index may wait a moment for a connection to read on.
        let read = tokio::task::spawn_blocking(move || index.queues()).await;
        match read.expect("reading the queues does not panic") {
            Ok(queues) => queued(&mut text, &queues),
            Err(e) => tracing::warn!(error = %e, "metrics: reading what waits"),
        }
    }
    let kind = "text/plain; version=0.0.4";
    ([(header::CONTENT_TYPE, kind)], text).into_response()
}

/// `name`, of `kind`, as Prometheus's text names one.
fn typed(out: &mut String, name: &str, kind: &str) {
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

/// A queue's two gauges, `<x>_waiting` (`waiting` named so) and
/// `<x>_oldest_seconds`, unlabelled.
fn queue(out: &mut String, waiting: &str, x: &str, q: Waiting) {
    typed(out, waiting, "gauge");
    let _ = writeln!(out, "{waiting} {}", q.count);
    typed(out, &format!("{x}_oldest_seconds"), "gauge");
    let _ = writeln!(out, "{x}_oldest_seconds {:.0}", q.oldest);
}

/// What waits ([`Queues`]): counts and ages, labelled by kind alone.
fn queued(out: &mut String, q: &Queues) {
    queue(out, "grain_clips_waiting", "grain_clips", q.clips);
    queue(
        out,
        "grain_stream_videos_waiting",
        "grain_stream_videos",
        q.videos,
    );
    typed(out, "grain_reports_open", "gauge");
    for (kind, r) in KINDS.iter().zip(q.reports) {
        let _ = writeln!(out, "grain_reports_open{{kind=\"{kind}\"}} {}", r.count);
    }
    typed(out, "grain_reports_oldest_seconds", "gauge");
    for (kind, r) in KINDS.iter().zip(q.reports) {
        let (name, age) = ("grain_reports_oldest_seconds", r.oldest);
        let _ = writeln!(out, "{name}{{kind=\"{kind}\"}} {age:.0}");
    }
    typed(out, "grain_child_safety_open", "gauge");
    let _ = writeln!(out, "grain_child_safety_open {}", q.child_safety);
    queue(out, "grain_hidden_pending_review", "grain_hidden", q.hidden);
}

/// What failed, and the clips held, since the start ([`Counts`]).
fn counted(out: &mut String, c: &Counts) {
    let name = "grain_clip_checks_failures_total";
    typed(out, name, "counter");
    for why in ClipFailure::ALL {
        let n = c.clip_check_failures(why);
        let _ = writeln!(out, "{name}{{reason=\"{}\"}} {n}", why.name());
    }
    typed(out, "grain_clips_held_total", "counter");
    let _ = writeln!(out, "grain_clips_held_total {}", c.clips_held());
    let name = "grain_stream_failures_total";
    typed(out, name, "counter");
    for why in StreamFailure::ALL {
        let n = c.stream_failures(why);
        let _ = writeln!(out, "{name}{{reason=\"{}\"}} {n}", why.name());
    }
}

/// Each feed the index follows, as knotless names its feeds' gauges:
/// whether it is connected, the events it brought, and how far behind
/// now its last was, where its events say. Only the feeds named by kind
/// (`jetstream`): a labeler's is named by its DID, which no label holds.
fn feeds(out: &mut String, fed: &[(String, bool, u64, Option<Duration>)]) {
    let fed: Vec<_> = fed
        .iter()
        .filter(|(name, ..)| !name.contains(':'))
        .collect();
    typed(out, "grain_feed_connected", "gauge");
    for (name, connected, _, _) in &fed {
        let up = u8::from(*connected);
        let _ = writeln!(out, "grain_feed_connected{{feed=\"{name}\"}} {up}");
    }
    typed(out, "grain_feed_events_total", "counter");
    for (name, _, events, _) in &fed {
        let _ = writeln!(out, "grain_feed_events_total{{feed=\"{name}\"}} {events}");
    }
    typed(out, "grain_feed_lag_seconds", "gauge");
    for (name, _, _, lag) in &fed {
        if let Some(lag) = lag {
            let s = lag.as_secs();
            let _ = writeln!(out, "grain_feed_lag_seconds{{feed=\"{name}\"}} {s}");
        }
    }
}

async fn level(body: String) -> Response {
    match telemetry::set_filter(body.trim()) {
        Ok(()) => format!("logging {}\n", body.trim()).into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, err).into_response(),
    }
}

/// Logs a summary of what was counted every `every`, the first at once.
pub async fn summaries(every: Duration) {
    let mut tick = tokio::time::interval(every);
    loop {
        tick.tick().await;
        telemetry::summarize();
    }
}

/// How often what was counted is summed up in the log.
pub const SUMMARY: Duration = Duration::from_secs(60);

/// Logs, at info, `message` about this server: its address, or that it
/// is stopping.
pub fn said(message: &str, source: Option<&str>) {
    let fields = Fields {
        source,
        ..Fields::default()
    };
    telemetry::note(Level::INFO, message, &fields);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_statements() {
        profiled(Duration::ZERO, "SELECT 1");
        profiled(Duration::from_secs(5), "SELECT 1");
        let db = Connection::open_in_memory().unwrap();
        watch(&db);
        db.execute_batch("SELECT 1").unwrap();
    }

    #[tokio::test]
    async fn admin_answers() {
        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        let app = Arc::new(App::bare(ctx));
        let shown = metrics(State(app.clone())).await;
        let body = axum::body::to_bytes(shown.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("process_start_time_seconds"));
        // With no index, nothing waits to be gauged.
        assert!(!body.contains("grain_clips_waiting"), "{body}");
        // Logging is not set up in tests, so a level is refused.
        let refused = level("debug".into()).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        serve_admin(None, app.clone()).await.unwrap();
        serve_admin(Some("127.0.0.1:0"), app).await.unwrap();
        let summarizing = tokio::spawn(summaries(SUMMARY));
        tokio::task::yield_now().await;
        summarizing.abort();
        said("stopping", None);
    }

    /// `secs` ago, as the index writes times.
    fn ago(secs: u64) -> String {
        grain::keys::iso(grain::keys::now_micros() - secs * 1_000_000)
    }

    /// The value of the series `series` (its name and labels as written)
    /// in `text`.
    fn value(text: &str, series: &str) -> f64 {
        let line = text.lines().find(|l| {
            l.strip_prefix(series)
                .is_some_and(|rest| rest.starts_with(' '))
        });
        let line = line.unwrap_or_else(|| panic!("no {series} in {text}"));
        line.rsplit(' ').next().unwrap().parse().unwrap()
    }

    #[tokio::test]
    async fn metrics_gauge_what_waits_by_kind_alone() {
        use crate::index::Index;
        use crate::index::moderation::NewReport;
        use serde_json::json;
        const ALICE: &str = "did:plc:alice";
        const BOB: &str = "did:plc:bob";
        const GRAIN: &str = "did:web:grain.test";
        const CLIP: &str = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";
        const GONE: &str = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
        let index = Arc::new(Index::memory().unwrap());
        let blob = |cid: &str, mime: &str| json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": 1000});
        let picture = "bafkreigzfgfbbunqonmdpxcl3bo2yza3b46o6j5epzovhjkpf47vwl6p7i";
        let story = format!("at://{ALICE}/social.grain.story/s");
        let record = json!({"$type": "social.grain.story", "media": blob(picture, "image/jpeg"),
            "video": {"file": blob(CLIP, "video/mp4"), "duration": 5000},
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": ago(0)});
        index.put(&story, "bafystory", &record).unwrap();
        // A clip a story carries, waiting on its check ten minutes; and one
        // whose story went as it waited, which waits on nothing.
        let check = crate::csam::CHECK;
        index.link_scan(CLIP, &story, ALICE).unwrap();
        index.clip_waits(CLIP, check).unwrap();
        let gone = format!("at://{ALICE}/social.grain.story/gone");
        index.link_scan(GONE, &gone, ALICE).unwrap();
        index.clip_waits(GONE, check).unwrap();
        let waited = "UPDATE clip_check SET waited_at = ?1";
        index.writing(|db| db.execute(waited, [ago(600)])).unwrap();
        // Given to Bunny five minutes ago, not yet playing; and one it
        // said failed, which waits no longer.
        index.hold_video(&story, ALICE, CLIP, "guid-waits").unwrap();
        let other = format!("at://{ALICE}/social.grain.story/other");
        index
            .hold_video(&other, ALICE, GONE, "guid-failed")
            .unwrap();
        let given = "UPDATE story_video SET created_at = ?1 -- scans: story_video, a test's own";
        index.writing(|db| db.execute(given, [ago(300)])).unwrap();
        // Said twice, as Bunny calls again with the same body: one failure.
        let failed_at = ago(1);
        index.video_said("guid-failed", 5, &failed_at).unwrap();
        index.video_said("guid-failed", 5, &failed_at).unwrap();
        // A report open an hour on a photo a threshold of reports hid half
        // an hour ago, pending a person; a hold of the story by a match
        // two hours ago, about the safety of a child.
        let photo = format!("at://{ALICE}/social.grain.photo/p");
        let report = NewReport {
            subject: &photo,
            subject_did: ALICE,
            label: "spam",
            reason_type: None,
            reason: Some("spam"),
            reported_by: BOB,
            created_at: &ago(3600),
        };
        index.file_report(&report).unwrap();
        let hid = "INSERT INTO label (src, uri, val, cts, reason)
                   VALUES (?1, ?2, '!hide', ?3, 'report-threshold: reported by 3')";
        let at = ago(1800);
        index
            .writing(|db| db.execute(hid, [GRAIN, &photo, &at]))
            .unwrap();
        assert!(
            index
                .hold(&story, ALICE, "matched", GRAIN, &ago(7200))
                .unwrap()
        );
        index.counts.clip_check_failed(ClipFailure::Service);
        index.feeds.follows("jetstream", "wss://jetstream.test");
        index.feeds.connected("jetstream", true);
        index.feeds.heard("jetstream", Some(1));
        index.feeds.lagged("jetstream", &ago(3));
        index
            .feeds
            .follows(&format!("labeler:{GRAIN}"), "https://labeler.test");

        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        let app = Arc::new(App {
            index: Some(index.clone()),
            ..App::bare(ctx)
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/metrics", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, admin(app)).into_future());
        let text = reqwest::get(&url).await.unwrap().text().await.unwrap();

        let near = |series: &str, want: f64| {
            let got = value(&text, series);
            assert!((got - want).abs() <= 2.0, "{series} {got}, not {want}");
        };
        assert_eq!(value(&text, "grain_clips_waiting"), 1.0);
        near("grain_clips_oldest_seconds", 600.0);
        assert_eq!(value(&text, "grain_stream_videos_waiting"), 1.0);
        near("grain_stream_videos_oldest_seconds", 300.0);
        assert_eq!(value(&text, "grain_reports_open{kind=\"report\"}"), 1.0);
        assert_eq!(value(&text, "grain_reports_open{kind=\"appeal\"}"), 0.0);
        assert_eq!(value(&text, "grain_reports_open{kind=\"hold\"}"), 1.0);
        near("grain_reports_oldest_seconds{kind=\"report\"}", 3600.0);
        near("grain_reports_oldest_seconds{kind=\"hold\"}", 7200.0);
        assert_eq!(
            value(&text, "grain_reports_oldest_seconds{kind=\"appeal\"}"),
            0.0
        );
        assert_eq!(value(&text, "grain_child_safety_open"), 1.0);
        assert_eq!(value(&text, "grain_hidden_pending_review"), 1.0);
        near("grain_hidden_oldest_seconds", 1800.0);
        let failed = "grain_clip_checks_failures_total";
        assert_eq!(
            value(&text, &format!("{failed}{{reason=\"service\"}}")),
            1.0
        );
        assert_eq!(value(&text, &format!("{failed}{{reason=\"frames\"}}")), 0.0);
        assert_eq!(value(&text, "grain_clips_held_total"), 0.0);
        let failed = "grain_stream_failures_total";
        assert_eq!(value(&text, &format!("{failed}{{reason=\"encode\"}}")), 1.0);
        assert_eq!(value(&text, &format!("{failed}{{reason=\"upload\"}}")), 0.0);
        assert_eq!(
            value(&text, "grain_feed_connected{feed=\"jetstream\"}"),
            1.0
        );
        assert_eq!(
            value(&text, "grain_feed_events_total{feed=\"jetstream\"}"),
            1.0
        );
        near("grain_feed_lag_seconds{feed=\"jetstream\"}", 3.0);
        // Each declared, and labelled from small fixed sets alone: no
        // account, record, blob or labeler is named.
        for name in [
            "grain_clips_waiting gauge",
            "grain_clip_checks_failures_total counter",
            "grain_clips_held_total counter",
            "grain_stream_failures_total counter",
            "grain_reports_open gauge",
            "grain_child_safety_open gauge",
            "grain_hidden_pending_review gauge",
            "grain_feed_lag_seconds gauge",
        ] {
            assert!(text.contains(&format!("# TYPE {name}\n")), "{name}");
        }
        let ours = text
            .lines()
            .filter(|l| l.starts_with("grain_") && !l.starts_with("grain_build_info"));
        let allowed = [
            "kind=\"report\"",
            "kind=\"appeal\"",
            "kind=\"hold\"",
            "reason=\"frames\"",
            "reason=\"unreadable\"",
            "reason=\"service\"",
            "reason=\"upload\"",
            "reason=\"encode\"",
            "reason=\"read\"",
            "reason=\"delete\"",
            "feed=\"jetstream\"",
        ];
        for line in ours {
            if let Some((_, labels)) = line.split_once('{') {
                let labels = labels.split('}').next().unwrap();
                assert!(allowed.contains(&labels), "{line}");
            }
            for named in ["did:", "at://", "bafk", "guid"] {
                assert!(!line.contains(named), "{line}");
            }
        }
        // An index that fails to say what waits: the rest is answered.
        let dropped = index.writing(|db| db.execute_batch("DROP TABLE clip_check"));
        dropped.unwrap();
        let text = reqwest::get(&url).await.unwrap().text().await.unwrap();
        assert!(!text.contains("grain_clips_waiting"), "{text}");
        assert!(text.contains("grain_feed_connected{feed=\"jetstream\"} 1"));
    }

    #[tokio::test]
    async fn each_request_is_in_a_trace_it_gives_back() {
        let failing = || async { crate::xrpc::Failure::from(rusqlite::Error::InvalidQuery) };
        let routes = Router::new()
            .route("/x/{n}", get(|| async { "ok" }))
            .route("/broken", get(failing));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, observed(routes)).into_future());
        let http = reqwest::Client::new();
        let id = "4bf92f3577b34da6a3ce929d0e0e4736";
        let res = http
            .get(format!("{url}/x/1"))
            .header("traceparent", format!("00-{id}-00f067aa0ba902b7-01"))
            .header(header::USER_AGENT, "grain-test")
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()["x-trace-id"], id);
        let res = http.get(format!("{url}/nowhere")).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_eq!(res.headers()["x-trace-id"].len(), 32);
        let res = http.get(format!("{url}/broken")).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
