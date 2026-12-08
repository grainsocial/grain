//! Permissioned spaces as grain-serve answers for them: whether an
//! account's PDS serves them ([`support`]), and so whether its account
//! may post into a group's members-only pool ([`crate::groups`]) or
//! message on Grain ([`crate::chat`]); grain-serve as a syncer of the
//! spaces it reads, groups', conversations' and private accounts' alike
//! ([`sync`]); as a member of those it reads under its own DID,
//! conversations and private accounts ([`member`]); and the pictures in
//! them, groups' and private accounts' ([`picture`]).

pub mod member;
pub mod picture;
pub mod support;
pub mod sync;

pub use support::{Support, support};

use crate::App;
use crate::xrpc::Failure;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use std::sync::Arc;

/// `router` with `getSpaceSupport` and the pictures of spaces.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router
        .route(
            &format!("/xrpc/{}", support::GET),
            get(support::get_space_support),
        )
        .route(picture::PATH, get(picture::picture))
}

/// A host failing on the way, as `why` says.
pub fn upstream(why: String) -> Failure {
    Failure::new(StatusCode::BAD_GATEWAY, "UpstreamFailure", why)
}
