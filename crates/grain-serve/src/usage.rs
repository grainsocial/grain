//! How Grain is used, for its admins: `social.grain.admin.getUsage`,
//! asked with a service token for it from an admin's PDS, as the other
//! admin methods are ([`crate::moderation`]).
//!
//! What grain-serve counts as it answers, in memory, written to the index
//! every [`EVERY`], as it stops, and as the report is asked for
//! ([`crate::index::usage`]):
//!
//! - each request by the route it matched ([`counted`]), a pattern and
//!   never a path with what it asked of, and whether it failed (5xx),
//!   kept by UTC day for good; the health checks are not counted, nor is
//!   a method this server does not serve or a path no route matches;
//! - each account that called a method signed in, by the method and the
//!   UTC day ([`crate::viewer::viewer`]), kept [`KEPT`] days, and gone
//!   with the account.
//!
//! The rest of the report is read from what the index holds: the records
//! people made each day, who wrote and who called, which methods, each
//! feature flag's history and who used what it gates, and how many new
//! accounts went on to post. The admins, and the accounts any flag names,
//! are left out of each count of accounts, never of records or requests.
//!
//! [`KEPT`]: crate::index::usage::KEPT

use crate::App;
use crate::index::Index;
use crate::moderation::{admin, index};
use crate::xrpc::Failure;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, Uri};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub use grain::moderation::GET_USAGE;

/// How often what was counted is written to the index.
pub const EVERY: Duration = Duration::from_secs(15);
/// How many days back a report reaches unless asked otherwise, as its
/// lexicon says; it bounds them to 1 to 90 ([`crate::read::checked`]).
const DAYS: i64 = 14;

/// The routes not counted: the health checks, and the methods this
/// server does not serve, which no route of its own matches.
const UNCOUNTED: [&str; 3] = ["/healthz", "/xrpc/_health", "/xrpc/{*method}"];

/// `router` with `getUsage`.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router.route(&format!("/xrpc/{GET_USAGE}"), get(get_usage))
}

/// `routes`, each request through them counted in `index` by the route
/// it matched, failed or not.
pub fn counted(routes: Router, index: Arc<Index>) -> Router {
    routes.route_layer(axum::middleware::from_fn_with_state(index, count))
}

async fn count(State(index): State<Arc<Index>>, req: Request, next: Next) -> Response {
    let route = req.extensions().get::<MatchedPath>().cloned();
    let res = next.run(req).await;
    if let Some(route) = route.filter(|r| !UNCOUNTED.contains(&r.as_str())) {
        index.count_call(route.as_str(), res.status().is_server_error());
    }
    res
}

/// Writes what was counted to `index` every `every` ([`EVERY`] as
/// grain-serve runs), on the runtime this is called on.
pub fn start(index: Arc<Index>, every: Duration) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        // The first tick is at once, with nothing counted yet.
        tick.tick().await;
        loop {
            tick.tick().await;
            let why = "what was counted of Grain's use failed to be written";
            let _ = index
                .flush_usage()
                .inspect_err(|e| tracing::warn!(error = %e, "{why}"));
        }
    });
}

/// `social.grain.admin.getUsage`: how Grain was used over the last `days`
/// days, today (UTC) the last, with what was counted up to now
/// ([`Index::usage`]).
pub async fn get_usage(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    admin(&app, &headers, GET_USAGE).await?;
    let params = crate::read::checked(GET_USAGE, &uri)?;
    let days = params.integer("days").unwrap_or(DAYS).unsigned_abs();
    index.flush_usage()?;
    let usage = index.usage(days, &app.admins)?;
    Ok(Json(serde_json::to_value(usage).expect("a report is JSON")))
}
