//! The pictures in groups' spaces, which no CDN can fetch and no one but a
//! reader of the space may see: a group's avatar in its meta space, and the
//! photos of its members-only pool. A view names each by a URL grain-serve
//! signed for a while ([`crate::cdn::Cdn::space_url`]), given only to a
//! viewer the query let read it; this draws the picture behind it, read
//! with a credential for the space (`com.atproto.space.getBlob`) where it
//! is, at the group's host or its author's PDS ([`super::space`]), for
//! whoever holds the URL until it lapses.

use super::space::Reading;
use crate::App;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// Where the pictures are, before `group/kind/repo/cid/until/mac`.
pub const PREFIX: &str = "/group-picture";

/// The route.
pub const PATH: &str = "/group-picture/{group}/{kind}/{repo}/{cid}/{until}/{mac}";

/// The space of `group` that `kind` names: its meta space or its pool.
fn space_of(group: &str, kind: &str) -> Option<String> {
    match kind {
        "pool" => Some(super::pool(group)),
        "meta" => Some(super::meta(group)),
        _ => None,
    }
}

/// The picture a signed URL names, while it lasts.
pub async fn picture(
    State(app): State<Arc<App>>,
    Path((group, kind, repo, cid, until, mac)): Path<(String, String, String, String, u64, String)>,
) -> Response {
    let gone = || (StatusCode::NOT_FOUND, "no such picture").into_response();
    let path = format!("{group}/{kind}/{repo}/{cid}/{until}");
    if !app.cdn.space_signed(&path, &mac) || until < grain::keys::now_secs() {
        return gone();
    }
    let Some(space) = space_of(&group, &kind) else {
        return gone();
    };
    let read = async {
        let reading = Reading::new(&app, &group).await?;
        reading.blob(&space, &repo, &cid).await
    };
    let (mime, bytes) = match read.await {
        Ok(got) => got,
        Err(e) => {
            tracing::info!(%group, %cid, error = %format!("{e:#}"), "a space's picture failed to come");
            return gone();
        }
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
