//! OAuth logins, as atproto profiles them, made by atproto-client's
//! [`Client`]: what grain asks for, and the command line's login.
//!
//! grain is two kinds of client. The `grain` command line is the loopback
//! client `http://localhost`, a public client the browser comes back to on
//! 127.0.0.1, its sessions kept in its files ([`crate::session::Files`]).
//! grain-serve is a confidential client of group hosts alone, whose
//! metadata document it serves itself and whose key signs an assertion of
//! who it is with every request to the host.

use crate::env::Ctx;
use crate::session::{Grant, Session};
use anyhow::{Context, Result};
use atproto::oauth::{loopback_client_id, parse_loopback_client_id};
use atproto_client::oauth::{Authorize, Client, Credentials, Loopback};
use atproto_client::xrpc::{Nonces, XrpcError};
use serde::Deserialize;
use std::sync::{Arc, LazyLock};

const CALLBACK: &str = "/callback";

/// Where the browser comes back to the loopback client, as its ID names
/// it: on any port.
const REDIRECT: &str = "http://127.0.0.1/callback";

/// What grain asks for on every login: to write the records it keeps in
/// an account, to upload the pictures they reference, and to cross-post a
/// gallery to Bluesky, which `putRecord` does so that a publish resumed
/// overwrites its own post, and so asks to update as well as create.
pub const SCOPE: &str = "atproto \
blob:image/* \
repo:social.grain.gallery \
repo:social.grain.gallery.item \
repo:social.grain.photo \
repo:social.grain.photo.exif \
repo:social.grain.actor.profile \
repo:social.grain.graph.follow \
repo:social.grain.favorite \
repo:social.grain.comment \
repo:social.grain.story \
repo:social.grain.graph.block \
repo:app.bsky.feed.post?action=create&action=update";

/// What the command line's loopback client asks for: [`SCOPE`], and to
/// call grain's appview as the account for what it reports and, for an
/// admin, how it moderates ([`crate::moderation::CALLED`]).
pub fn loopback_scope() -> String {
    let called = crate::moderation::CALLED.iter();
    let rpc = called.map(|lxm| format!(" rpc:{lxm}?aud=*"));
    format!("{SCOPE}{}", rpc.collect::<String>())
}

/// Whether `session` was asked for less than `asked`, what its client asks
/// for now: logging in again brings it up. A session stored before its
/// scope was kept is behind, unless it was the loopback client's, whose ID
/// names its scope; one by app password never is.
pub fn behind(session: &Session, asked: &str) -> bool {
    let Grant::OAuth {
        session,
        asked: was,
    } = &session.grant
    else {
        return false;
    };
    let was = was.clone().or_else(|| scope_named(&session.client_id));
    was.as_deref() != Some(asked)
}

/// The scope the loopback client ID `id` names.
pub(crate) fn scope_named(id: &str) -> Option<String> {
    parse_loopback_client_id(id).ok().map(|c| c.scope)
}

/// Whether `err` is a PDS refusing a call for want of scope
/// ([`XrpcError::scope_missing`]), or grain-serve saying so of one it
/// made for the account.
pub fn out_of_scope(err: &anyhow::Error) -> bool {
    crate::telemetry::refusal(err).is_some_and(XrpcError::scope_missing)
}

/// The loopback client's ID, which names its scope and redirect. The
/// redirect leaves out the port, so any port the listener gets matches.
pub fn client_id() -> String {
    loopback_client_id(&loopback_scope(), &[REDIRECT]).expect("grain's scope is atproto's")
}

/// The DPoP nonce each PDS last sent, by origin, which each session's
/// [`Session::auth`] proves its calls with.
pub static NONCES: LazyLock<Nonces> = LazyLock::new(Nonces::new);

/// The key ID a confidential client's assertions and JWKS name, which
/// stays what it is: a PDS binds each session to the key ID that
/// authenticated it, and refuses a refresh under another.
pub const KID: &str = "pds-client-auth-key";

/// The client `id`, proving who it is by `credentials`: asking the hosts a
/// login names as [`Ctx::guarded`] lets it, resolving accounts by
/// [`Ctx::resolver`], each request sent through grain's telemetry.
pub fn client(ctx: &Ctx, id: &str, credentials: Credentials) -> Client {
    let (guarded, resolver) = (ctx.guarded.clone(), ctx.resolver.clone());
    Client::new(id, credentials, guarded, resolver).sending(crate::telemetry::sender())
}

/// The command line's loopback client, keeping its sessions in its files.
pub fn loopback(ctx: &Ctx) -> Client {
    let files = Arc::new(crate::session::Files::new(ctx));
    client(ctx, &client_id(), Credentials::None).sessions(files)
}

/// `session`, a redeemed one, with its account's handle, as its PDS says.
pub async fn named(ctx: &Ctx, mut session: Session) -> Result<Session> {
    #[derive(Deserialize)]
    struct Who {
        handle: String,
    }
    let who: Who = crate::telemetry::xrpc(ctx.guarded.clone(), session.service())
        .query("com.atproto.server.getSession", &[], Some(&session.auth()))
        .await?;
    session.handle = who.handle;
    Ok(session)
}

/// A login waiting for the user to approve it in a browser.
pub struct Pending {
    /// The page where the user approves the login.
    pub url: String,
    /// Where the browser comes back to.
    back: Loopback,
    client: Client,
}

/// Starts logging in as `identifier`, a DID or a handle with or without
/// its `@`: pushes the authorization request and listens for the
/// browser's return.
pub async fn start(ctx: &Ctx, identifier: &str) -> Result<Pending> {
    let back = Loopback::bind(CALLBACK).await?;
    let client = loopback(ctx);
    let scope = loopback_scope();
    let ask = Authorize {
        redirect_uri: back.redirect_uri(),
        scope: &scope,
        ..Authorize::default()
    };
    let url = client.authorize(identifier, &ask).await?.url;
    Ok(Pending { url, back, client })
}

/// What the browser shows once it is back.
const DONE: &str = "<!doctype html><meta charset=utf-8><title>grain</title>\
<p>Back to grain: you can close this tab and return to your terminal.";

impl Pending {
    /// Where the browser comes back to.
    pub fn redirect_uri(&self) -> &str {
        self.back.redirect_uri()
    }

    /// Waits for the browser, trades the code for tokens, and stores the
    /// session, named, in place of the account's: one that cannot be
    /// named is revoked and forgotten.
    pub async fn finish(self, ctx: &Ctx) -> Result<Session> {
        let query = self.back.returned(|_| DONE.to_string()).await?;
        let granted = self.client.callback_unkept(&query).await?.session;
        let did = granted.did.clone();
        self.client.replace(&did, &granted).await?;
        let kept = crate::session::load(ctx, &did).context("the session granted was not kept")?;
        let session = match named(ctx, kept).await {
            Ok(session) => session,
            Err(e) => {
                // As far as its server lets: a token it cannot revoke now
                // expires on its own.
                let _ = self.client.revoke(&did).await;
                return Err(e);
            }
        };
        crate::session::save(ctx, &session)?;
        Ok(session)
    }
}

#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(not(target_os = "macos"))]
const OPENER: &str = "xdg-open";

/// Opens `url` in the user's browser: `GRAIN_BROWSER`, a command the URL
/// is added to, else the system's opener. Whether it opens or not, the URL
/// has been shown.
pub fn open(ctx: &Ctx, url: &str) {
    let command = ctx.env.browser.as_deref().unwrap_or(OPENER);
    let mut words = command.split_whitespace();
    if let Some(program) = words.next() {
        let _ = tokio::process::Command::new(program)
            .args(words)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atproto_client::oauth as login;

    fn session(client_id: &str, asked: Option<&str>) -> Session {
        let session = login::Session {
            did: "did:plc:a".into(),
            pds: String::new(),
            issuer: String::new(),
            client_id: client_id.into(),
            key: String::new(),
            access_token: String::new(),
            refresh_token: None,
            scope: "atproto".into(),
            expires_at: None,
            endpoints: None,
        };
        let asked = asked.map(String::from);
        let grant = Grant::OAuth { session, asked };
        Session {
            did: "did:plc:a".into(),
            handle: String::new(),
            grant,
        }
    }

    #[test]
    fn sessions_behind_what_is_asked() {
        let password = Session {
            grant: Grant::Password {
                service: String::new(),
                access_jwt: String::new(),
                refresh_jwt: String::new(),
            },
            ..session("", None)
        };
        assert!(!behind(&password, SCOPE), "an app password is never behind");
        let web = "https://grain.social/oauth-client-metadata.json";
        assert!(
            behind(&session(web, None), SCOPE),
            "kept before its scope was"
        );
        assert!(
            !behind(&session(&client_id(), None), &loopback_scope()),
            "the loopback client's ID names it"
        );
        assert!(behind(&session(web, Some("atproto")), SCOPE));
        assert!(!behind(&session(web, Some(SCOPE)), SCOPE));
    }

    #[test]
    fn refusals_for_want_of_scope() {
        let refused = |status, body: &str| {
            let headers = Default::default();
            XrpcError::from_answer(status, &headers, body.as_bytes(), 0)
        };
        let words = r#"{"error":"InvalidToken","message":"Scope does not permit create on social.grain.photo"}"#;
        let err = anyhow::Error::new(refused(403, words)).context("posting");
        assert!(out_of_scope(&err));
        let grain = refused(403, r#"{"error":"ScopeMissingError","message":"no"}"#);
        assert!(out_of_scope(&anyhow::Error::new(grain)));
        let theirs = refused(403, r#"{"error":"Forbidden","message":"not yours"}"#);
        assert!(!out_of_scope(&anyhow::Error::new(theirs)));
        assert!(!out_of_scope(&anyhow::anyhow!(
            "ScopeMissingError (403): no"
        )));
    }

    #[test]
    fn loopback_client() {
        let id = client_id();
        assert!(id.starts_with("http://localhost?scope=atproto+"), "{id}");
        assert!(
            id.ends_with("&redirect_uri=http%3A%2F%2F127.0.0.1%2Fcallback"),
            "{id}"
        );
        assert!(SCOPE.contains(" repo:social.grain.photo "));
        assert!(SCOPE.contains(" blob:image/* "));
        assert!(SCOPE.ends_with(" repo:app.bsky.feed.post?action=create&action=update"));
        assert!(!SCOPE.contains("transition:"));
        assert!(!SCOPE.contains("  "));
        // It may call the appview's moderation as the account, as the
        // web's client, which asks SCOPE alone, may not.
        let loopback = loopback_scope();
        assert!(loopback.starts_with(SCOPE));
        assert!(loopback.ends_with(" rpc:social.grain.admin.getUsage?aud=*"));
        assert!(loopback.contains(" rpc:social.grain.admin.resyncRepos?aud=*"));
        assert!(loopback.contains(" rpc:social.grain.admin.addRepos?aud=*"));
        assert!(loopback.contains(" rpc:com.atproto.moderation.createReport?aud=*"));
        assert!(
            id.contains("rpc%3Asocial.grain.admin.listReports%3Faud%3D*"),
            "{id}"
        );
        assert_eq!(scope_named(&id), Some(loopback));
        assert_eq!(scope_named("https://grain.social/client.json"), None);
    }
}
