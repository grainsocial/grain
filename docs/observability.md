# Observability

What grain-serve records of what it does, how, and why that, for one
host running a few containers with one operator. It is knotless's
([docs/observability.md](https://knotless.dev/chadtmiller.com/knotless/blob/main/docs/observability.md)
there), the same lines and numbers under grain's names, and the reasons
given there hold here.

## What there is

- **Logs**: JSON lines on stderr, through `tracing` and
  `tracing-subscriber`, one an event, at the level `RUST_LOG` sets
  (`info` unset). `grain::telemetry::init` sets it up, and logs
  `grain-serve starting` with its `version` and `commit` (`GRAIN_COMMIT`,
  stamped into the build), and a panic as `panicked`, with where.
- **One wide line a request**: a `request` line when each request ends,
  as Stripe's canonical log lines are: `http.route` (its template, as
  `/xrpc/social.grain.unspecced.getTimeline`), `url.path` (no query),
  `http.request.method`, `user_agent.original`,
  `http.response.status_code`, `http.response.body.size` when known,
  `duration_ms` and `trace_id`. At info; at warn when over
  `GRAIN_SLOW_MS` (1000); at error for a 5xx, with the failure's
  `error` and message as `error`; and the health checks (`/xrpc/_health`,
  `/healthz`) at debug. `grain_serve::telemetry::observed` wraps the
  router for it, in `grain_serve::serve`.
- **A line for each call made**, to a PDS, the PLC directory, Bluesky or
  a handle's host, from the one place every call goes through
  (`grain::telemetry::send`): `outgoing`, with `server.address`,
  `url.path`, `rpc.method` for XRPC, `http.response.status_code`,
  `error.type`, `http.request.resend_count`, `duration_ms` and
  `trace_id`. At debug, so a busy minute does not drown the log; failed,
  5xx and slow ones at warn.
- **A line for each slow SQL statement**: `sql`, one of the index's that
  took a tenth of `GRAIN_SLOW_MS` (100 ms) or more, at warn, with its SQL
  as written (`db.query.text`, its parameters unbound, its whitespace
  closed up, cut at 500 characters) and `duration_ms`, in the trace of
  the request it ran in (`grain_serve::telemetry::watch`, on the index's
  connection).
- **Traces in every line**: each request is in a trace, the one its W3C
  `traceparent` names or a new one; every line logged while it is served
  carries its `trace_id`, every call it makes sends `traceparent`, and
  the answer gives it back as `x-trace-id`.
- **Field names from OpenTelemetry's semantic conventions**, so a
  collector can take the lines as they are.
- **RED metrics** at `/metrics`, in Prometheus's text format:
  `http_server_request_duration_seconds` by route, method and status,
  and `http_client_request_duration_seconds` by host called and outcome,
  OpenTelemetry's metric names; `grain_build_info` and
  `process_start_time_seconds`. Counted in two maps under a mutex.
- **What waits, and what failed**, at `/metrics` too, for ops-probe to
  scrape and alert on (`crates/grain-serve/src/index/queues.rs`). Queues
  are gauges read from the index as it is scraped, each an indexed read
  of the few rows waiting: `<x>_waiting` and `<x>_oldest_seconds`, the
  age of the oldest, 0 for none. Failures are counters since the start,
  kept in memory, by a `reason` of a fixed few. Counts and ages alone: no
  label names an account, a record, a blob or what it says, and child
  safety is a number and no more.
  - `grain_clips_waiting`, `grain_clips_oldest_seconds`: stories' clips a
    check of `clip::CHECKS` has taken up and not yet passed, refused or
    held, that a story the index holds still carries, from when the
    first check took each up (`clip_check.waited_at`).
  - `grain_clip_checks_failures_total{reason}`: a check of a clip that
    failed rather than said anything: `frames` (its copy not made, or
    ffmpeg not run; read again later), `unreadable` (ffmpeg could not
    read it within its limits, or found no frame: refused for good),
    `service` (the service of known CSAM did not answer as the clip was
    checked; its hashes are sent again). A match is not a failure.
  - `grain_clips_held_total`: clips a check held anew, as a frame matched.
  - `grain_stream_videos_waiting`, `grain_stream_videos_oldest_seconds`:
    clips given to Bunny Stream that it has not yet said play, less those
    it said failed, from when each was given.
  - `grain_stream_failures_total{reason}`: `upload` (making or uploading
    a video), `encode` (Bunny said it failed, status 5), `read` (reading
    what it made of a finished video), `delete` (deleting a video there,
    tried again later).
  - `grain_reports_open{kind}`, `grain_reports_oldest_seconds{kind}`: the
    reports open, as `listReports` tells their kinds apart: `report` (a
    person's), `appeal`, `hold` (a known-CSAM match's).
  - `grain_child_safety_open`: the reports open about the safety of a
    child, holds among them: the count only.
  - `grain_hidden_pending_review`, `grain_hidden_oldest_seconds`: records
    a threshold of reports hid (`!hide`) whose label stands, with a report
    of them open: a person is yet to decide them. From when each was hid.
  - `grain_feed_connected{feed}`, `grain_feed_events_total{feed}`,
    `grain_feed_lag_seconds{feed}`: Jetstream (`feed="jetstream"`), as
    knotless names its feeds': connected or not, the events it brought,
    and how far behind now its last event was, by when Jetstream saw it,
    to the second. The labelers' feeds are not among them, as each is
    named by its labeler's DID.
- **A summary each minute**: `summary: requests` and `summary: outgoing`
  (by host), with `count`, `failed`, `slow`, `mean_ms` and `max_ms`, for
  what saw any.
- **The level changed at run time**: `PUT /log` with a `RUST_LOG`
  directive (`info,grain::outgoing=debug`), to see every call during an
  incident without the restart that would end it.
- **What it says of itself**: `listening` (`source`, its address, and
  `did`), `metrics listening`, `stopping: finishing the requests it has`,
  `stopped`, and `grain-serve failed` with `error` when it cannot start.

`/metrics` and `/log` are answered only on `--metrics <addr>`, a port of
their own, which the compose file binds on every address of the container
(`0.0.0.0:9464`) and never publishes: ops-probe on the host scrapes
`/metrics` at the container's address on its docker network each minute,
and nothing beyond the host and the container networks reaches it; the
proxy forwards only the port `--listen` names. Without `--metrics`,
nowhere.

None of it logs a query string, a header, a cookie, a token or a body.
DIDs are logged; handles only as a path names them; client IPs never.

## Usage

`grain admin stats` (`--days <n>`, 14 by default; `--json`), or the MCP
tool `stats` in `grain-mcp`, shows the admins (`GRAIN_ADMIN_DIDS`) how
Grain is used, from `social.grain.admin.getUsage`:

- **The network**: accounts with a Grain profile, those that posted a
  gallery or a story, favorited, commented or followed in the last 7 and
  30 days (writers), and those that called grain-serve signed in
  (active).
- **Each day**: profiles made, galleries, stories, favorites,
  comments and follows, writers, active accounts, and the requests
  grain-serve answered and failed; and, of those galleries and stories,
  the ones private accounts posted for their followers and the stories
  posted to close friends.
- **Routes**: each route's calls and failures in the days asked, by its
  pattern, never its path, and how many accounts called it.
- **Flags**: each feature flag HUD declares for Grain, who it is on for,
  each change to that grain-serve saw (`flag_change`, from the first
  build that keeps it), and, for a flag whose use grain-serve can see,
  how many accounts used what it gates (`signal`, in
  `crates/grain-serve/src/index/usage.rs`).
- **Funnels**: of the accounts that made a Grain profile in the days
  asked, how many have since posted a gallery, posted a story or
  followed someone.

Posts are counted to every audience: public, a private account's in its
space for its followers, and the stories an account shares with its
close friends in theirs, with the favorites and comments of what each
space holds, as the index keeps its copy of them. A space's post is
counted by the `createdAt` its record says, all the index has of it.
Follows are public alone. Counts, never what a post holds, leave the
index.

Every count of accounts leaves out the internal ones, the admins and
those any flag names, so testers do not count as adoption; counts of
records and requests keep them.

What it keeps, in the index: what was posted is the records themselves,
so the days before this build count too. Each request is counted in
memory by its route and day, and each signed-in caller by the method it
called and the day (`viewer::viewer`), written every 15 seconds, as
serve stops, and before each `getUsage` answers: `usage_call`, counts
kept; `usage_account`, `(day, method, did)`, deleted after 30 days and
with the account. No address, header or query is kept. So a week's or a
month's active accounts reach back 30 days at most, and a funnel counts
an account by when it made its profile.

## The index, by SQL

`grain admin query <sql>` (`--json`), or the MCP tool `query` in
`grain-mcp`, reads the index for the admins, from
`social.grain.admin.queryIndex`: one statement that reads, on a read-only
connection of its own, so a slow one holds up no request; stopped after 5
seconds, and answered with at most 1000 rows and half a megabyte.

It reads the tables `READABLE` names in
`crates/grain-serve/src/index/query.rs`, and refuses any other, a new one
among them until it is named there: keys, tokens and sessions, messages,
what private accounts, close friends and members-only pools share, who
asked to join a group or follow a private account, and reports, labels,
takedowns and the classifiers' scores, as what is about the safety of a
child is shown to no model.

Some tables are read only through views of the same name, which `filters`
there makes on the connection, leaving rows out: what the accounts a
child-safety report or label is about wrote (galleries, photos, profiles,
stories, comments, and comments on theirs), secret groups' faces, rules,
members and galleries, and who watched a story in a space. A statement
cannot reach those tables but through the views, under any name: SQLite's
authorizer lets them be read only by a view named with a secret the
connection makes. For any of this, query the file on the host (AGENTS.md,
"Querying the index"). Each statement is logged as `index queried`, with
the admin's `did`, its SQL (`db.query.text`), its `rows` and `duration_ms`.

`social.grain.authFull` grants both admin reads to every account, so that
an admin's MCP client on HUD may ask them; grain-serve answers the admins
alone.

## What was left out, and why

As knotless leaves them out: the OpenTelemetry SDK and OTLP export (no
backend to send to; the ids and names are already W3C's and
OpenTelemetry's, so adding the layer later changes no line's meaning),
spans for each call inside a request, sampling, and a log store. jq over
the host's journal answers what one operator asks of one host.

knotless's lines that grain-serve has no part for are not here: git
commands, and caches' hits and misses.
