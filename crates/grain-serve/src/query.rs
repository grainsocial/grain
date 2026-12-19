//! `social.grain.admin.queryIndex`: the index read by SQL, for its admins,
//! asked with a service token for it from an admin's PDS, as the other
//! admin methods are ([`crate::moderation`]). What may be read, and how
//! much, is [`crate::index::query`]'s; each statement asked is logged,
//! `index queried`, with who asked it.

use crate::App;
use crate::index::query::{LONGEST, run};
use crate::moderation::{admin, index};
use crate::xrpc::Failure;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

pub use grain::moderation::QUERY_INDEX;

/// `router` with `queryIndex`.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router.route(&format!("/xrpc/{QUERY_INDEX}"), get(query_index))
}

/// `social.grain.admin.queryIndex`: the answer of `sql`, run off the
/// threads that serve, on a connection of its own.
pub async fn query_index(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let (did, _) = admin(&app, &headers, QUERY_INDEX).await?;
    let params = crate::read::checked(QUERY_INDEX, &uri)?;
    let sql = params.required("sql")?.to_string();
    let Some(path) = index.path().map(std::path::Path::to_path_buf) else {
        let why = "this server's index is held in memory";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let (began, asked) = (Instant::now(), sql.clone());
    let answer = tokio::task::spawn_blocking(move || run(&path, &asked, LONGEST));
    let answer = answer.await.expect("a query does not panic");
    tracing::info!(
        did,
        db.query.text = sql,
        rows = answer.as_ref().map_or(0, |a| a.rows.len()),
        duration_ms = began.elapsed().as_millis() as u64,
        "index queried"
    );
    let answer = answer.map_err(Failure::invalid)?;
    let columns = answer.columns.iter().map(|name| json!({"name": name}));
    let columns: Vec<Value> = columns.collect();
    Ok(Json(json!({
        "columns": columns,
        "rows": answer.rows,
        "truncated": answer.truncated,
    })))
}
