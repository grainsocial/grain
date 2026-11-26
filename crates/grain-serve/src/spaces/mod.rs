//! Permissioned spaces as grain-serve answers for them: whether an
//! account's PDS serves them ([`support`]), and so whether its account
//! may post into a group's members-only pool ([`crate::groups`]).

pub mod support;

pub use support::{Support, support};

use crate::App;
use crate::xrpc::Failure;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use std::sync::Arc;

/// `router` with `getSpaceSupport`.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router.route(
        &format!("/xrpc/{}", support::GET),
        get(support::get_space_support),
    )
}

/// A host failing on the way, as `why` says.
pub fn upstream(why: String) -> Failure {
    Failure::new(StatusCode::BAD_GATEWAY, "UpstreamFailure", why)
}
