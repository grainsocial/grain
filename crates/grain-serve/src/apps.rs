//! The iOS and Android apps' OAuth client. They log in at their own PDS,
//! not here: they are public clients, PKCE and DPoP, whose client ID is
//! the document this server serves at [`APP_METADATA`], under
//! `--public-url`, and they call this server through their PDS's
//! `atproto-proxy` ([`app_scope`]). This server holds none of their
//! sessions.

use crate::App;
use crate::xrpc::Failure;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use grain::oauth;
use serde_json::{Value, json};
use std::sync::Arc;

/// Where the apps' client metadata is: their client ID, under the public
/// URL.
pub const APP_METADATA: &str = "/oauth/app-client-metadata.json";
/// Where a PDS sends an app back to, under the scheme [`app_scheme`]
/// names.
pub const APP_CALLBACK: &str = "/oauth/callback";

/// What the apps' client metadata says they may ask for, less
/// [`app_calls`]: the scope grain.social registers, word for word. A PDS
/// that holds a request to it refuses one that asks past it, so with
/// [`oauth::SCOPE`] it holds the create-only Bluesky post scope older apps
/// still ask for, and the two `social.grain.authFull` grants of
/// conversations ([`crate::chat`]), as an app asks for them where its PDS
/// serves spaces: writing messages into a conversation of any authority,
/// and starting its own and naming who is in it.
pub const REGISTERED: &str = concat!(
    "atproto blob:image/* repo:social.grain.gallery repo:social.grain.gallery.item ",
    "repo:social.grain.photo repo:social.grain.photo.exif repo:social.grain.actor.profile ",
    "repo:social.grain.graph.follow repo:social.grain.favorite repo:social.grain.comment ",
    "repo:social.grain.story repo:social.grain.graph.block ",
    "repo:app.bsky.feed.post?action=create&action=update ",
    "repo:app.bsky.feed.post?action=create ",
    "space:social.grain.chat.convo?authority=*&collection=social.grain.chat.message",
    "&action=create&action=update&action=delete ",
    "space:social.grain.chat.convo?collection=social.grain.chat.message",
    "&action=create&action=update&action=delete&manage=create&manage=update&manage=delete",
);

/// The scheme a PDS sends an app back to a login under: the public URL's
/// host, reversed, as atproto asks of a native client's redirect, so
/// `https://grain.social` is `social.grain`.
pub fn app_scheme(public_url: &str) -> String {
    let host = public_url.split("://").nth(1).unwrap_or(public_url);
    let host = host.split([':', '/']).next().unwrap_or_default();
    host.rsplit('.').collect::<Vec<_>>().join(".")
}

/// What an app asks for: [`oauth::SCOPE`], and [`app_calls`].
pub fn app_scope(did: &str) -> String {
    format!("{} {}", oauth::SCOPE, app_calls(did))
}

/// To call this server, the service `did` names [`crate::did::APPVIEW`],
/// as the account through its PDS, any method, as Bluesky's apps call
/// theirs. The audience is a query value, which a PDS decodes: a port's
/// `%3A` in a `did:web` is escaped again so that it stays one.
pub fn app_calls(did: &str) -> String {
    let aud = format!("{did}{}", crate::did::APPVIEW);
    format!("rpc:*?aud={}", aud.replace('%', "%25").replace('#', "%23"))
}

/// The apps' client metadata document, which their client ID names: a
/// native public client, binding its tokens to a DPoP key of its own,
/// sent back under [`app_scheme`]. Its scope is [`REGISTERED`] and
/// [`app_calls`]: all an app may ask for. A server with no public URL
/// has none.
pub async fn app_client_metadata(State(app): State<Arc<App>>) -> Result<Json<Value>, Failure> {
    let (Some(public_url), Some(did)) = (&app.public_url, &app.did) else {
        let why = "this server has no public URL to name the apps' client by";
        let none = Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
        return Err(none);
    };
    let redirect = format!("{}:{APP_CALLBACK}", app_scheme(public_url));
    let scope = format!("{REGISTERED} {}", app_calls(did));
    Ok(Json(json!({
        "client_id": format!("{public_url}{APP_METADATA}"),
        "client_name": "grain",
        "client_uri": public_url,
        "application_type": "native",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "redirect_uris": [redirect],
        "scope": scope,
        "token_endpoint_auth_method": "none",
        "dpop_bound_access_tokens": true,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_come_back_under_their_host_reversed() {
        assert_eq!(app_scheme("https://grain.social"), "social.grain");
        assert_eq!(
            app_scheme("https://client.grain.internal:4433/"),
            "internal.grain.client"
        );
        assert_eq!(app_scheme("grain.social"), "social.grain");
    }

    #[test]
    fn apps_call_the_appview_through_their_pds() {
        let scope = app_scope("did:web:grain.social");
        assert!(scope.starts_with(oauth::SCOPE));
        assert!(scope.ends_with(" rpc:*?aud=did:web:grain.social%23grain_appview"));
        assert_eq!(
            app_calls("did:web:localhost%3A3000"),
            "rpc:*?aud=did:web:localhost%253A3000%23grain_appview"
        );
    }

    #[test]
    fn what_is_asked_is_registered() {
        let registered: Vec<&str> = REGISTERED.split(' ').collect();
        for scope in oauth::SCOPE.split(' ') {
            assert!(registered.contains(&scope), "{scope}");
        }
        assert!(!REGISTERED.contains("  ") && !REGISTERED.ends_with(' '));
    }
}
