//! Connecting Grain to a group: an admin of it approves, at the group's
//! host, a session as the group for grain-serve, a confidential OAuth
//! client of the host, whose metadata document it serves at [`METADATA`]
//! under [`super::Groups::url`], signing with the key it is a client of
//! PDSes with.
//!
//! `GET` [`PATH`]`?group=<did or handle>` pushes the request to the host
//! the group's DID document names, asking for [`SCOPE`], and sends the
//! browser to the host's approval page, marking it as the one that
//! started it. The host sends it back to [`CALLBACK`], which trades the
//! code for the session (atproto-client's, which takes it only from the
//! group's host, found again from its DID) and reads the group's roles
//! with it: only a session approved by a member who may configure the
//! group ([`configures`]) is kept (`group_session`), with what the host
//! granted and the member who approved it, where the host says
//! (the token response's `member`), and the group read with it
//! ([`super::sync`]); any other
//! is revoked at the host. Then it sends the browser to the group's page on
//! Grain's site, `?connect=` what came of it. The admin's roles decide what
//! the host grants: the pool only where the group has one, and
//! `listJoinRequests` only to an admin who may admit. Anyone signed in may
//! start it; the host refuses one without a role in the group, and Grain
//! one whose roles don't configure it, who comes back `?connect=refused`.

use super::space::Reading;
use crate::App;
use crate::xrpc::Failure;
use atproto::oauth::Callback;
use atproto_client::oauth::{Authorization, Authorize, PENDING_FOR};
use axum::Json;
use axum::extract::{Query, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use grain::session::{Grant, Session};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// Where the group client's metadata is: its client ID, under
/// [`super::Groups::url`].
pub const METADATA: &str = "/oauth/group-client-metadata.json";
/// Where an admin starts connecting a group.
pub const PATH: &str = "/groups/connect";
/// Where the host sends the browser back to.
pub const CALLBACK: &str = "/groups/connect/callback";
/// The cookie naming the connection a browser started.
const STARTED: &str = "grain_group_connect";

/// What Grain asks of a group: to read its meta and members spaces and
/// its members-only pool, and to list who asked to join, wherever its host
/// runs (`aud=*`). Its host keeps of each only what the approving admin's
/// roles hold.
pub const SCOPE: &str = concat!(
    "atproto space:org.atgrp.meta?action=read space:org.atgrp.members?action=read ",
    "space:social.grain.group.pool?action=read rpc:org.atgrp.listJoinRequests?aud=*",
);

fn groups(app: &App) -> Result<&super::Groups, Failure> {
    let why = "this server reads no groups";
    let none = || Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
    app.groups.as_deref().ok_or_else(none)
}

/// The group client's metadata document, which its ID names, its key in
/// it. Written out here rather than by `atproto::oauth::WebClient`, which
/// holds a client to https at a public name: grain-serve is a client of
/// group hosts wherever it runs, as on loopback in the tests of groups.
pub async fn client_metadata(State(app): State<Arc<App>>) -> Result<Json<Value>, Failure> {
    let groups = groups(&app)?;
    let callback = format!("{}{CALLBACK}", groups.browser);
    Ok(Json(json!({
        "client_id": groups.client.id(),
        "client_name": "grain",
        "client_uri": groups.url,
        "application_type": "web",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "redirect_uris": [callback],
        "scope": SCOPE,
        "token_endpoint_auth_method": "private_key_jwt",
        "token_endpoint_auth_signing_alg": "ES256",
        "dpop_bound_access_tokens": true,
        "jwks": crate::login::jwks(&groups.key),
    })))
}

#[derive(Deserialize)]
pub struct Start {
    group: String,
}

/// A page saying `what`, with `status`.
fn page(status: StatusCode, what: &str) -> Response {
    let escaped = what
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = format!("<!doctype html><meta charset=utf-8><title>Grain</title><p>{escaped}</p>");
    (status, Html(body)).into_response()
}

/// Starts connecting `group`: pushes the request to its host and sends the
/// browser there, marked as the one that started it.
pub async fn connect(State(app): State<Arc<App>>, Query(start): Query<Start>) -> Response {
    let Ok(groups) = groups(&app) else {
        return page(StatusCode::NOT_IMPLEMENTED, "This server reads no groups.");
    };
    let Some(index) = &app.index else {
        return page(StatusCode::NOT_IMPLEMENTED, "This server reads no groups.");
    };
    let named = start.group.trim().trim_start_matches('@');
    let Ok(id) = grain::identity::resolve(&app.ctx, named).await else {
        return page(
            StatusCode::BAD_REQUEST,
            &format!("No account answers to {named}."),
        );
    };
    if !index.known_group(&id.did).unwrap_or(false) {
        let why = format!("{named} is not a group Grain knows of yet.");
        return page(StatusCode::BAD_REQUEST, &why);
    }
    let group = id.did;
    let callback = format!("{}{CALLBACK}", groups.browser);
    let ask = Authorize {
        app_state: Some(&group),
        redirect_uri: &callback,
        scope: SCOPE,
        ..Authorize::default()
    };
    let pushed = groups.client.authorize(&group, &ask).await;
    let Authorization { url, state } = match pushed {
        Ok(pushed) => pushed,
        Err(e) => {
            tracing::info!(%group, error = %e, "connecting a group failed");
            let why = format!("The group's host refused to connect Grain: {e}");
            return page(StatusCode::BAD_GATEWAY, &why);
        }
    };
    let secure = ["", "; Secure"][usize::from(groups.browser.starts_with("https://"))];
    let cookie = format!(
        "{STARTED}={state}; Path={PATH}; Max-Age={PENDING_FOR}; HttpOnly; SameSite=Lax{secure}"
    );
    let mut res = Redirect::to(&url).into_response();
    let cookie = HeaderValue::from_str(&cookie).expect("a cookie is a header");
    res.headers_mut().append(header::SET_COOKIE, cookie);
    res
}

/// The cookie `name` the request holds.
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let all = headers.get_all(header::COOKIE).into_iter();
    let pairs = all
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'));
    pairs
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// What came of connecting a group, as its page is told
/// (`?connect=<outcome>`), for the web to say in a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Grain reads the group now.
    Connected,
    /// The host refused, the member declined, or approved but may not
    /// configure the group: only a group admin may connect Grain.
    Refused,
    /// Something else went wrong.
    Failed,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Connected => "connected",
            Outcome::Refused => "refused",
            Outcome::Failed => "failed",
        }
    }
}

/// The browser sent back to `group`'s page on Grain's site, told `outcome`.
fn back(groups: &super::Groups, group: &str, outcome: Outcome) -> Response {
    let to = format!(
        "{}/profile/{group}?connect={}",
        groups.site,
        outcome.as_str()
    );
    Redirect::to(&to).into_response()
}

/// Where the host sends the browser back to: trades the code for the
/// session as the group, keeps it, and reads the group with it, then sends
/// the browser to the group's page, saying what came of it ([`Outcome`]).
/// Only the browser that started it is answered.
pub async fn callback(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let (Ok(groups), Some(index)) = (groups(&app), &app.index) else {
        return page(StatusCode::NOT_IMPLEMENTED, "This server reads no groups.");
    };
    let query = query.unwrap_or_default();
    let params = Callback::parse(&query);
    let state = params.state.clone().unwrap_or_default();
    let mine = cookie(&headers, STARTED).is_some_and(|s| !s.is_empty() && s == state);
    let none = || {
        let why = "No connection is waiting for this in this browser.";
        page(StatusCode::BAD_REQUEST, why)
    };
    if !mine {
        return none();
    }
    // Redeemed unkept, and kept only once its approver is known to
    // configure the group.
    let login = match groups.client.callback_unkept(&query).await {
        Ok(login) => login,
        Err(e) => {
            let Some(group) = e.app_state() else {
                return none();
            };
            // The host refused, or the member declined: none of the
            // group's roles they hold may approve it.
            if let Some(error) = &params.error {
                let why = params.error_description.as_deref().unwrap_or_default();
                tracing::info!(%group, %error, %why, "connecting a group refused");
                return back(groups, group, Outcome::Refused);
            }
            tracing::info!(%group, error = %e, "connecting a group failed");
            return back(groups, group, Outcome::Failed);
        }
    };
    let Some(group) = login.app_state.clone() else {
        groups.client.discard(login.session).await;
        return none();
    };
    // The member who approved it, as a group host says beside its tokens.
    let member = login.extra.get("member").and_then(Value::as_str);
    let member = member.map(String::from);
    let scope = login.session.scope.clone();
    let session = Session {
        did: login.session.did.clone(),
        handle: String::new(),
        grant: Grant::OAuth {
            session: login.session.clone(),
            asked: None,
        },
    };
    let kept = async {
        // Reading the group with the session buys credentials, which a
        // read of it already under way would hold too.
        let lock = groups.reading.of(&group);
        let _turn = lock.lock().await;
        if !configures(&app, &group, &session, member.as_deref(), &scope).await? {
            tracing::info!(%group, ?member, %scope, "connecting a group refused: the approver doesn't configure it");
            return Ok(Outcome::Refused);
        }
        index.connect_group(&session, &scope, member.as_deref())?;
        anyhow::Ok(Outcome::Connected)
    };
    let outcome = kept.await.unwrap_or_else(|e| {
        tracing::info!(%group, error = %format!("{e:#}"), "a group's session not kept");
        Outcome::Failed
    });
    // What the session bought is the kept one's to buy again.
    groups.forget_credentials(&group);
    if outcome != Outcome::Connected {
        groups.client.discard(login.session).await;
        return back(groups, &group, outcome);
    }
    tracing::info!(%group, ?member, %scope, "a group connected");
    let read = super::sync::group(&app, &group).await;
    if let Err(e) = read {
        tracing::info!(%group, error = %format!("{e:#}"), "reading a group just connected");
    }
    back(groups, &group, Outcome::Connected)
}

/// Whether `member`, who approved `session` as `group`, may configure it,
/// so Grain may keep it. Where the host names them, as the group's roles
/// in its members space, read with the session, say
/// ([`super::sync::configures`]); a session that may not read them was not
/// approved by one who does. Where it doesn't, only if its `scope`, what
/// the host granted, holds the group's admin set, `authManageAdmin`:
/// listing who asked to join no longer tells, as `authManageMembers` gives
/// that to those who configure nothing.
async fn configures(
    app: &App,
    group: &str,
    session: &Session,
    member: Option<&str>,
    scope: &str,
) -> anyhow::Result<bool> {
    let Some(member) = member else {
        let admin = "include:org.atgrp.authManageAdmin";
        let manages = scope
            .split(' ')
            .any(|s| s == admin || s.starts_with(&format!("{admin}?")));
        return Ok(manages);
    };
    let mut r = Reading::with(app, group, session.clone()).await?;
    match r.records(&super::members(group), group, None).await {
        Ok(records) => Ok(super::sync::configures(&records, member)),
        Err(e) if super::space::no_such_space(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::session::tests::app;

    fn start(group: &str) -> Query<Start> {
        Query(Start {
            group: group.into(),
        })
    }

    #[tokio::test]
    async fn a_server_reading_no_groups_connects_none() {
        let none = Arc::new(app(false, true));
        let refused = client_metadata(State(none.clone())).await.unwrap_err();
        assert_eq!(refused.status, StatusCode::NOT_IMPLEMENTED);
        let started = connect(State(none.clone()), start("g.test")).await;
        assert_eq!(started.status(), StatusCode::NOT_IMPLEMENTED);
        let unindexed = Arc::new(app(true, false));
        let started = connect(State(unindexed), start("g.test")).await;
        assert_eq!(started.status(), StatusCode::NOT_IMPLEMENTED);
        let back = callback(State(none), HeaderMap::new(), RawQuery(None)).await;
        assert_eq!(back.status(), StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn only_a_browser_that_started_connecting_comes_back() {
        let app = Arc::new(app(true, true));
        let started = connect(State(app.clone()), start("@nobody.invalid")).await;
        assert_eq!(started.status(), StatusCode::BAD_REQUEST);
        let query = || RawQuery(Some("state=s".into()));
        let back = callback(State(app.clone()), HeaderMap::new(), query()).await;
        assert_eq!(back.status(), StatusCode::BAD_REQUEST);
        let mut theirs = HeaderMap::new();
        theirs.insert(
            header::COOKIE,
            HeaderValue::from_static("a=b; grain_group_connect=s"),
        );
        assert_eq!(cookie(&theirs, STARTED).as_deref(), Some("s"));
        let back = callback(State(app), theirs, query()).await;
        assert_eq!(back.status(), StatusCode::BAD_REQUEST, "none waiting");
        assert_eq!(Outcome::Failed.as_str(), "failed");
    }
}
