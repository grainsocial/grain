//! grain-serve's DID document, at `/.well-known/did.json`: the `did:web`
//! of its public URL ([`crate::service_did`]), the one service tokens name
//! it by in `aud`, and the services it answers there.
//!
//! - [`APPVIEW`], `GrainAppView`: the queries and procedures, for a PDS to
//!   proxy an app's calls to, as an app names it in `atproto-proxy`
//!   (`did:web:grain.social#grain_appview`), as `#bsky_appview` is
//!   Bluesky's.
//! - [`LABELER`], `AtprotoLabeler`: the labels it gives out
//!   (`com.atproto.label.queryLabels`), as atproto finds a labeler's.
//! - [`MENTION_SEARCH`], `MentionSearchService`: Leaflet's mention search,
//!   `parts.page.mention.search`, which its editor asks for grain's
//!   accounts and galleries to mention. grain-serve does not answer it yet:
//!   until it does, the call is refused as any it does not serve.
//!
//! Each is at the address the document is read from: `did:web` resolves at
//! `https://<host>`, or the scheme `GRAIN_DID_WEB_SCHEME` names.
//!
//! It names one key, `#atproto`, as a service that signs does: the key it
//! signs the admissions it vouches for people to start groups with
//! ([`crate::admission`]), which a group host checks against it.
//!
//! Public, and read by pages on other sites, so any origin may read it.

use crate::App;
use atproto_server::auth::ServiceAuth;
use atproto_server::did::{DidDocument, document};
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// The service PDSes proxy grain's calls to.
pub const APPVIEW: &str = "#grain_appview";

/// The service that gives out grain's labels.
pub const LABELER: &str = "#atproto_labeler";

/// The service Leaflet asks for grain's accounts and galleries to mention.
pub const MENTION_SEARCH: &str = "#mention_search";

/// What checks the service tokens calling `app`, if it has a DID: one
/// naming it by its DID, or by its DID and [`APPVIEW`], as a PDS proxying
/// an app's call does.
pub fn auth(app: &App) -> Option<ServiceAuth> {
    let did = app.did.as_deref()?;
    Some(ServiceAuth::new(app.ctx.resolver.clone(), did).service(APPVIEW))
}

/// `/.well-known/did.json`: the server's DID document, or 404 for a server
/// with no public URL, which has no DID. It names its `#atproto` key where
/// it keeps one, as a server with an index does.
pub async fn did_document(State(app): State<Arc<App>>) -> Response {
    let Some(did) = &app.did else {
        let why = "this server has no public URL, and so no DID";
        return (StatusCode::NOT_FOUND, why).into_response();
    };
    let host = atproto::did::web_host(did).expect("a did:web this server made");
    let endpoint = format!("{}://{host}", app.ctx.env.did_web_scheme);
    let services = [
        (APPVIEW, "GrainAppView", endpoint.as_str()),
        (LABELER, "AtprotoLabeler", endpoint.as_str()),
        (MENTION_SEARCH, "MentionSearchService", endpoint.as_str()),
    ];
    let key = app.admission.key.as_ref().map(|key| key.public());
    let cached = [(header::CACHE_CONTROL, "public, max-age=3600")];
    (cached, DidDocument(document(did, key.as_ref(), &services))).into_response()
}
