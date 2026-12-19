//! `social.grain.feed.sendInteractions`: what the caller saw of grain's
//! feeds, in `app.bsky.feed.sendInteractions`'s shape, as a client tells a
//! feed generator. What was seen (`#interactionSeen`) the index keeps for
//! the caller alone ([`crate::index::seen`]), and For You puts it below
//! what they have not seen ([`crate::read::foryou`]). Any other event is
//! taken and kept nowhere, so that a client may send each it knows.
//!
//! The apps and the web call it with a service token
//! ([`crate::viewer::writer`]).

use crate::App;
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// The method, as a service token for it names it in `lxm`.
pub const SEND: &str = "social.grain.feed.sendInteractions";

/// The event of an item seen, as `app.bsky.feed.defs` names it.
const SEEN: &str = "app.bsky.feed.defs#interactionSeen";

/// The most interactions one call sends, as the lexicon allows.
pub const MOST_INTERACTIONS: usize = 100;

#[derive(Deserialize)]
struct Input {
    feed: String,
    interactions: Vec<Interaction>,
}

#[derive(Deserialize)]
struct Interaction {
    item: String,
    event: String,
}

/// `social.grain.feed.sendInteractions`: each gallery of `interactions` the
/// caller saw kept as seen by them, a private account's by its `at:space/`
/// URI where they see it. One the index does not hold, or the caller's
/// own, is passed over.
pub async fn send(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let Some(index) = &app.index else {
        let why = "this server keeps no index";
        let refused = Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
        return Err(refused);
    };
    let did = crate::viewer::writer(&app, &headers, SEND).await?;
    let input: Input = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{feed, interactions}}: {e}")))?;
    let n = input.interactions.len();
    if n == 0 || n > MOST_INTERACTIONS {
        let why = format!("interactions holds 1 to {MOST_INTERACTIONS} interactions, not {n}");
        return Err(Failure::invalid(why));
    }
    let items = input.interactions.iter().map(|i| &i.item);
    if let Some(wrong) = std::iter::once(&input.feed)
        .chain(items)
        .find(|u| !atproto::lexicon::is_at_uri(u))
    {
        return Err(Failure::invalid(format!("not an at-uri: {wrong}")));
    }
    let seen = input.interactions.iter().filter(|i| i.event == SEEN);
    let uris: Vec<&str> = seen.map(|i| i.item.as_str()).collect();
    index.mark_seen(&did, &uris, grain::keys::now_micros())?;
    Ok(Json(json!({})))
}
