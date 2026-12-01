//! XRPC failures as grain-serve answers them: atproto-server's [`Error`],
//! a status and atproto's `{error, message}`, as the reference server
//! answers them, which the index failing converts to.

use atproto_server::Error;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// A call refused, or one that failed on the way: atproto-server's
/// [`Error`], which `?` makes of the index failing to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub Error);

impl Failure {
    /// `status`, named `error`: one the method's lexicon declares, or one
    /// of XRPC's own, such as `InvalidRequest`.
    pub fn new(status: StatusCode, error: &'static str, message: impl Into<String>) -> Failure {
        Failure(Error::new(status, error, message))
    }

    /// A method only an account may call, called by no one: 401
    /// `AuthenticationRequired`.
    pub fn authentication_required() -> Failure {
        Failure(Error::authentication_required(
            "a service token is required",
        ))
    }

    /// A request that does not say what it must: 400 `InvalidRequest`.
    pub fn invalid(message: impl Into<String>) -> Failure {
        Failure(Error::invalid_request(message))
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Failure {
        Failure(e)
    }
}

/// Its status, name and message, as [`Error`] holds them.
impl std::ops::Deref for Failure {
    type Target = Error;

    fn deref(&self) -> &Error {
        &self.0
    }
}

/// The index failing to answer: 500, its cause logged, not told.
impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Failure {
        tracing::error!(error = %e, "reading the index");
        Failure(Error::internal("the index failed to answer"))
    }
}

/// The answer, which keeps the [`Error`] for the line logged of the
/// request ([`crate::telemetry`]).
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        self.0.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_failing_is_the_servers_fault() {
        let Failure(e) = Failure::from(rusqlite::Error::InvalidQuery);
        assert_eq!(e.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(e.error, "InternalServerError");
        assert_eq!(e.body()["message"], "Internal Server Error");
    }
}
