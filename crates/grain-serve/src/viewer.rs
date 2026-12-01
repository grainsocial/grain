//! Who is asking: the account a query answers for, whose follows, mutes,
//! blocks and favorites fill its views' `viewer` fields.
//!
//! The apps and the command line say who they are with a service token
//! from their own PDS, for grain-serve's DID and the method called, sent
//! direct or through their PDS's `atproto-proxy`. The web says it with
//! the session cookie its login set ([`crate::login`]), when it sends no
//! token. Each way of saying it is one arm of [`viewer`], and nothing past
//! it asks how the viewer was known.
//!
//! What a query answers depends on who asks, so each answer says so to
//! caches ([`answers`]): every one varies by `authorization` and `cookie`,
//! one with an asker is theirs alone to keep (`private, no-cache`), and one
//! that read what is theirs alone is kept by no cache at all (`private,
//! no-store`, [`unshared`]).

use crate::App;
use crate::xrpc::Failure;
use atproto_server::Error;
use atproto_server::auth::bearer;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Who the query being answered found asking, and whether it read what is
/// theirs alone.
#[derive(Default)]
struct Asked {
    viewer: Mutex<Option<String>>,
    unshared: AtomicBool,
}

tokio::task_local! {
    static ASKED: Asked;
}

/// The account calling `lxm`, from `headers`; none for a caller who
/// says nothing, or whose cookie no longer holds, whom the queries answer
/// as anyone. One whose token does not hold is refused, as Bluesky's
/// appview refuses them, rather than answered as no one: checked as the
/// reference checks one ([`atproto_server::auth::ServiceAuth`]), named
/// [`invalid_token`].
pub async fn viewer(app: &App, headers: &HeaderMap, lxm: &str) -> Result<Option<String>, Failure> {
    if !headers.contains_key(header::AUTHORIZATION) {
        return Ok(asked(crate::login::viewer(app, headers)));
    }
    let token = match bearer(headers).map_err(invalid_token)? {
        Some(token) => token,
        // A kind the reference passes over (`Basic`, `DPoP`), which this
        // server takes none of.
        None => {
            let why = "authorization is a Bearer service token";
            return Err(invalid_token(Error::authentication_required(why)));
        }
    };
    let Some(auth) = crate::did::auth(app) else {
        let why = "this server has no DID to take service tokens for";
        return Err(invalid_token(Error::authentication_required(why)));
    };
    let now = grain::keys::now_secs();
    let caller = auth.verify(token, lxm, now).await;
    caller.map(|c| asked(Some(c.did))).map_err(invalid_token)
}

/// A service token refused, as grain-serve names every such refusal:
/// 401 `InvalidToken`, in the reference's words. One that could not be
/// judged now, its issuer's document not read, is the server's failure.
pub fn invalid_token(e: Error) -> Failure {
    match e.status.is_server_error() {
        true => Failure(e),
        false => Failure(
            Error {
                status: StatusCode::UNAUTHORIZED,
                ..e
            }
            .named("InvalidToken"),
        ),
    }
}

/// `did`, kept as who asks the query being answered, if it is someone.
fn asked(did: Option<String>) -> Option<String> {
    if let Some(did) = &did {
        let _ = ASKED.try_with(|a| *a.viewer.lock().unwrap() = Some(did.clone()));
    }
    did
}

/// Marks the query being answered as reading what is its asker's alone,
/// for no cache to keep.
pub fn unshared() {
    let _ = ASKED.try_with(|a| a.unshared.store(true, Ordering::Relaxed));
}

/// The answer to `req`, and, for a query, what caches may do with it: it
/// varies by `authorization` and `cookie` always; it is for anyone's cache
/// if no one asks, the asker's alone if someone does, and no cache's at all
/// if it read what is theirs alone ([`unshared`]).
pub async fn answers(req: Request, next: Next) -> Response {
    let query = req.method() == Method::GET && req.uri().path().starts_with("/xrpc/");
    if !query {
        return next.run(req).await;
    }
    let (res, asked) = ASKED
        .scope(Asked::default(), async {
            let res = next.run(req).await;
            let asker = ASKED.with(|a| a.viewer.lock().unwrap().is_some());
            let unshared = ASKED.with(|a| a.unshared.load(Ordering::Relaxed));
            (res, (asker, unshared))
        })
        .await;
    cached(res, asked)
}

/// `res` as a query's answer, with an asker or none, that read what is
/// theirs alone or not.
fn cached(mut res: Response, (asker, unshared): (bool, bool)) -> Response {
    let cache = match (asker, unshared) {
        (false, false) => None,
        (true, false) => Some("private, no-cache"),
        (_, true) => Some("private, no-store"),
    };
    let headers = res.headers_mut();
    headers.append(header::VARY, HeaderValue::from_static("authorization"));
    headers.append(header::VARY, HeaderValue::from_static("cookie"));
    if let Some(cache) = cache {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    res
}

/// The account calling `lxm`, a procedure, as [`viewer`] finds it, or a
/// refusal: a procedure the cookie calls is refused unless a page of this
/// site sends it ([`crate::login::same_site`]), as one another site's page
/// sends would carry the cookie too.
pub async fn writer(app: &App, headers: &HeaderMap, lxm: &str) -> Result<String, Failure> {
    let did = viewer(app, headers, lxm).await?;
    let by_cookie = !headers.contains_key(header::AUTHORIZATION);
    if by_cookie && did.is_some() && !crate::login::same_site(app, headers) {
        let why = "not from a page of this site";
        return Err(Failure::new(StatusCode::FORBIDDEN, "Forbidden", why));
    }
    did.ok_or_else(Failure::authentication_required)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_token_refused_is_named_invalid_token() {
        let app = App::bare(grain::env::Ctx::new(grain::env::Env::from_vars(|_| None)));
        // Malformed, of a kind taken by none, and a token this server,
        // with no DID, takes none of.
        for authorization in ["Bearer a b", "Basic YWxpY2U6c2VjcmV0", "Bearer abc"] {
            let mut headers = HeaderMap::new();
            let given = HeaderValue::from_static(authorization);
            headers.insert(header::AUTHORIZATION, given);
            let refused = viewer(&app, &headers, "x.y.z").await.unwrap_err();
            assert_eq!(
                (refused.status, &*refused.error),
                (StatusCode::UNAUTHORIZED, "InvalidToken"),
                "{authorization}"
            );
        }
        // One that could not be judged now is the server's failure.
        let failed = invalid_token(Error::internal("no answer"));
        assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
