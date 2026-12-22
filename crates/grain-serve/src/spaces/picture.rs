//! The pictures in permissioned spaces, which no CDN can fetch and no one
//! but a reader of the space may see: a group's avatar in its meta space,
//! the photos of its members-only pool, those of its posts on redth.at in
//! its forum, and those of a private account's space ([`crate::private`]).
//! A view names each by a URL grain-serve signed for a while
//! ([`crate::cdn::Cdn::space_url`]), given only to a viewer the query let
//! read it; this draws the picture behind it, read with a credential for
//! the space (`com.atproto.space.getBlob`) where it is: a group's at its
//! host or its author's PDS ([`crate::groups::space`]), a private
//! account's at its author's PDS as Grain, a member ([`super::member`]);
//! for whoever holds the URL until it lapses.

use crate::App;
use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// Where the pictures are, before `authority/kind/repo/cid/until/mac`.
pub const PREFIX: &str = "/group-picture";

/// The route.
pub const PATH: &str = "/group-picture/{authority}/{kind}/{repo}/{cid}/{until}/{mac}";

/// The file `cid` that `repo` holds in `authority`'s space of `kind`: a
/// group's meta space (`meta`), pool (`pool`) or forum on redth.at
/// (`forum`), or an account's own, a private account's (`private`) or its
/// close friends' (`friends`); none for any other kind. A forum is read as
/// Grain last read it ([`crate::groups::sync`]): as the group where its
/// session may, else as anyone. The scans against known CSAM read an
/// account's own spaces' pictures so too ([`crate::csam`]).
pub(crate) async fn blob(
    app: &App,
    authority: &str,
    kind: &str,
    repo: &str,
    cid: &str,
) -> Option<Result<(String, Bytes)>> {
    let group = match kind {
        "pool" => crate::groups::pool(authority),
        "meta" => crate::groups::meta(authority),
        "forum" => crate::groups::forum(authority),
        own => {
            let space = crate::private::Kind::named(own)?.space(authority);
            let read = async {
                let reading = super::member::Reading::new(app, &space, &[]).await?;
                reading.blob(repo, cid, atproto_client::xrpc::AT_MOST).await
            };
            return Some(read.await);
        }
    };
    let read = async {
        let reading = crate::groups::space::Reading::new(app, authority).await?;
        let index = app.index.as_ref();
        let heard = match index {
            Some(index) if kind == "forum" => index.heard_forum(authority)?.is_some(),
            _ => true,
        };
        match heard {
            true => reading.blob(&group, repo, cid).await,
            false => reading.anyone().blob(&group, repo, cid).await,
        }
    };
    Some(read.await)
}

/// The picture a signed URL names, while it lasts.
pub async fn picture(
    State(app): State<Arc<App>>,
    Path((authority, kind, repo, cid, until, mac)): Path<(
        String,
        String,
        String,
        String,
        u64,
        String,
    )>,
) -> Response {
    let gone = || (StatusCode::NOT_FOUND, "no such picture").into_response();
    let path = format!("{authority}/{kind}/{repo}/{cid}/{until}");
    if !app.cdn.space_signed(&path, &mac) || until < grain::keys::now_secs() {
        return gone();
    }
    let (mime, bytes) = match blob(&app, &authority, &kind, &repo, &cid).await {
        Some(Ok(got)) => got,
        Some(Err(e)) => {
            tracing::info!(%authority, %kind, %cid, error = %format!("{e:#}"), "a space's picture failed to come");
            return gone();
        }
        None => return gone(),
    };
    if !drawable(&mime) {
        return gone();
    }
    let left = until.saturating_sub(grain::keys::now_secs());
    // A member's upload, served from grain-serve's own origin: nothing in
    // it may run, should a browser open it as a page.
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, format!("private, max-age={left}")),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox".into(),
        ),
    ];
    (headers, bytes).into_response()
}

/// Whether a picture of type `mime` is drawn: an image, but not SVG, a
/// document that can carry script.
fn drawable(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    let mime = mime.to_ascii_lowercase();
    mime.starts_with("image/") && mime != "image/svg+xml"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::session::tests::app;

    type Parts = (String, String, String, String, u64, String);

    /// The parts of the URL `app` signs for a picture in `group`'s `kind`.
    fn signed(app: &App, kind: &str) -> Parts {
        let url = app
            .cdn
            .space_url("did:plc:g", kind, "did:plc:m", "bafy")
            .unwrap();
        let p: Vec<&str> = url.rsplit('/').take(6).collect();
        let until = p[1].parse().unwrap();
        let s = |i: usize| p[i].to_string();
        (s(5), s(4), s(3), s(2), until, s(0))
    }

    #[tokio::test]
    async fn a_picture_is_drawn_only_from_a_space_it_reads() {
        let mut app = app(false, true);
        app.cdn = crate::cdn::Cdn::default().with_spaces("https://grain.test", b"k");
        let app = Arc::new(app);
        // No such space, and a group this server reads nothing of.
        for kind in ["avatar", "meta"] {
            let res = picture(State(app.clone()), Path(signed(&app, kind))).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{kind}");
        }
        assert!(!crate::cdn::Cdn::default().space_signed("a/b", "c"));
    }

    #[test]
    fn only_pictures_that_run_nothing_are_drawn() {
        assert!(drawable("image/jpeg"));
        assert!(drawable("image/webp"));
        assert!(!drawable("image/svg+xml"));
        assert!(!drawable("IMAGE/SVG+XML; charset=utf-8"));
        assert!(!drawable("text/html"));
    }
}
