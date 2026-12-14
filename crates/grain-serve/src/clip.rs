//! A story's clip, streamed by grain-serve itself until Bunny Stream plays
//! it ([`crate::video`]), so a story plays the moment it is posted: its
//! `storyView.video` names it at a URL grain-serve signed for a while
//! ([`crate::cdn::Cdn::clip_url`]), given only to a viewer the query let
//! see the story, and this streams it from where it is, a public story's
//! from its author's PDS (`com.atproto.sync.getBlob`), a private
//! account's from its space as grain-serve, a member, reads it
//! ([`crate::spaces::member`]), for whoever holds the URL until it lapses.
//!
//! Only the clip a story's record names in its `video.file`, within the
//! policy ([`crate::video::takes`]), and only while the story shows: one
//! deleted, taken down, or of an account taken down, gone, or no longer
//! private for a private one, answers 404, as does any URL it did not
//! sign. The bytes come as they arrive, never held whole, no more than
//! its record says it is ([`crate::video::MOST_BYTES`] at most), a `Range`
//! of them as a player seeking in it asks (Safari asks for nothing else).

use crate::App;
use crate::private::{KEY, KIND};
use crate::read::Reader;
use crate::video::{MOST_BYTES, takes};
use atproto::blob::BlobRef;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use std::time::Duration;

/// Where the clips are, before `kind/did/rkey/cid/until/mac`.
pub const PREFIX: &str = "/story-clip";

/// The route.
pub const PATH: &str = "/story-clip/{kind}/{did}/{rkey}/{cid}/{until}/{mac}";

/// How long fetching a clip from where it is may take, its bytes and all.
pub const TAKES: Duration = Duration::from_secs(120);

/// How long a browser may keep a clip, at most: a few minutes, so that one
/// taken down stops playing soon after.
const KEPT: u64 = 5 * 60;

/// The story collection.
const STORY: &str = "social.grain.story";

type Parts = (String, String, String, String, u64, String);

/// The clip a signed URL names, while it lasts: whole, or the `Range` of
/// it asked.
pub async fn clip(
    State(app): State<Arc<App>>,
    Path((kind, did, rkey, cid, until, mac)): Path<Parts>,
    headers: HeaderMap,
) -> Response {
    let gone = || (StatusCode::NOT_FOUND, "no such clip").into_response();
    let path = format!("{kind}/{did}/{rkey}/{cid}/{until}");
    if !app.cdn.clip_signed(&path, &mac) || until < grain::keys::now_secs() {
        return gone();
    }
    let Some(file) = named(&app, &kind, &did, &rkey, &cid) else {
        return gone();
    };
    let res = match fetched(&app, &kind, &did, &cid).await {
        Ok(res) => res,
        Err(e) => {
            tracing::info!(%did, %cid, error = %format!("{e:#}"), "a story's clip failed to come");
            return gone();
        }
    };
    let served = res.headers().get(header::CONTENT_TYPE);
    let served = served.and_then(|v| v.to_str().ok()).map(str::to_string);
    let mime = served.filter(|m| playable(m)).unwrap_or(file.mime_type);
    let total = file.size.or(res.content_length());
    let (Some(total), true) = (total.filter(|t| *t <= MOST_BYTES), playable(&mime)) else {
        return gone();
    };
    let (status, start, len) = match asked(headers.get(header::RANGE), total) {
        Asked::Whole => (StatusCode::OK, 0, total),
        Asked::Part(start, end) => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        Asked::Past => {
            let range = format!("bytes */{total}");
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, range)],
            )
                .into_response();
        }
    };
    let left = until.saturating_sub(grain::keys::now_secs()).min(KEPT);
    let cache = match kind.as_str() {
        "private" => format!("private, max-age={left}"),
        _ => format!("public, max-age={left}"),
    };
    let mut answer = Response::new(cut(res, start, len));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    let mut set = |name: header::HeaderName, value: String| {
        if let Ok(value) = HeaderValue::try_from(value) {
            headers.insert(name, value);
        }
    };
    set(header::CONTENT_TYPE, mime);
    set(header::CONTENT_LENGTH, len.to_string());
    set(header::ACCEPT_RANGES, "bytes".into());
    if status == StatusCode::PARTIAL_CONTENT {
        let end = start + len - 1;
        set(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        );
    }
    set(header::CACHE_CONTROL, cache);
    // An author's upload, served from grain-serve's own origin: nothing in
    // it may run, should a browser open it as a page.
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff".into());
    set(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox".into(),
    );
    answer
}

/// The clip `cid` of `did`'s story `rkey`, public (`kind` `public`) or in
/// its private account's space (`private`), where the story shows and
/// its record names that clip, within the policy; none otherwise.
fn named(app: &App, kind: &str, did: &str, rkey: &str, cid: &str) -> Option<BlobRef> {
    let index = app.index.as_ref()?;
    let uri = match kind {
        "public" => format!("at://{did}/{STORY}/{rkey}"),
        "private" => format!("at:space/{did}/{KIND}/{KEY}/{did}/{STORY}/{rkey}"),
        _ => return None,
    };
    let found = index.read(|db| {
        let reader = Reader {
            db,
            cdn: &app.cdn,
            rankings: &app.rankings,
            viewer: None,
            service: app.did.as_deref(),
            moderation: app.moderation.as_deref(),
            groups: None,
            public: None,
        };
        crate::read::story::clip_story(&reader, &uri)
    });
    let story = match found {
        Ok(story) => story?,
        Err(e) => {
            tracing::warn!(%uri, error = %e, "reading a story for its clip");
            return None;
        }
    };
    let file = takes(&story.record.video.as_ref()?.0)?;
    (file.cid.to_string() == cid).then_some(file)
}

/// The clip `cid` of `did`'s, a public story's (`kind` `public`) from its
/// PDS, or a private one's from its space: the answer, its body unread.
async fn fetched(app: &App, kind: &str, did: &str, cid: &str) -> anyhow::Result<reqwest::Response> {
    if kind == "private" {
        let space = crate::private::sync::space_of(did);
        let reading = crate::spaces::member::Reading::new(app, &space, &[]).await?;
        return reading.blob_streamed(did, cid).await;
    }
    from_pds(app, did, cid).await
}

/// The blob `cid` of `did`'s, from its PDS (`com.atproto.sync.getBlob`):
/// an answer that succeeded, its body left to read as it streams in.
pub async fn from_pds(app: &App, did: &str, cid: &str) -> anyhow::Result<reqwest::Response> {
    let pds = grain::identity::resolve_pds(&app.ctx, did).await?;
    let url = format!(
        "{}/xrpc/com.atproto.sync.getBlob",
        pds.trim_end_matches('/')
    );
    let res = app.ctx.guarded.get(&url)?;
    let res = res.query(&[("did", did), ("cid", cid)]).timeout(TAKES);
    let res = res.send().await?;
    anyhow::ensure!(
        res.status().is_success(),
        "its PDS answered {}",
        res.status()
    );
    Ok(res)
}

/// Whether a file of type `mime` is played: a video, and nothing a
/// browser would run.
fn playable(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    mime.to_ascii_lowercase().starts_with("video/")
}

/// What a request's `Range` asks of a clip `total` bytes long.
#[derive(Debug, PartialEq)]
enum Asked {
    /// All of it: no range asked, one this does not take (a set of them,
    /// or another unit), or one written wrong, as RFC 9110 lets a server
    /// answer them.
    Whole,
    /// From the first byte to the last, both in it.
    Part(u64, u64),
    /// None of it: a range starting past its end.
    Past,
}

/// What `range`, a request's `Range`, asks of a clip `total` bytes long:
/// one range, `bytes=a-b`, `bytes=a-` or the last `n` (`bytes=-n`).
fn asked(range: Option<&HeaderValue>, total: u64) -> Asked {
    let spec = range.and_then(|v| v.to_str().ok());
    let Some(spec) = spec.and_then(|s| s.trim().strip_prefix("bytes=")) else {
        return Asked::Whole;
    };
    let Some((first, last)) = spec.split_once('-').filter(|_| !spec.contains(',')) else {
        return Asked::Whole;
    };
    let (first, last) = (first.trim(), last.trim());
    let number = |s: &str| s.parse::<u64>().ok();
    let (start, end) = match (number(first), number(last)) {
        (None, Some(n)) if first.is_empty() && n > 0 => (total.saturating_sub(n), total),
        (None, Some(_)) if first.is_empty() => return Asked::Past,
        (Some(a), None) if last.is_empty() => (a, total),
        (Some(a), Some(b)) if a <= b => (a, b.min(total.saturating_sub(1))),
        _ => return Asked::Whole,
    };
    if start >= total {
        return Asked::Past;
    }
    Asked::Part(start, end.min(total - 1))
}

/// The body `res` streams, its first `skip` bytes left out and no more
/// than `len` passed on: cut short with an error where it ends before
/// them, so a player is not given a clip shorter than it was told.
fn cut(res: reqwest::Response, skip: u64, len: u64) -> Body {
    let stream = futures::stream::unfold(Some((res, skip, len)), |state| async move {
        let (mut res, mut skip, left) = state.filter(|(_, _, left)| *left > 0)?;
        loop {
            let ended = std::io::ErrorKind::UnexpectedEof;
            let chunk = match res.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => return Some((Err(std::io::Error::from(ended)), None)),
                Err(e) => return Some((Err(std::io::Error::other(e)), None)),
            };
            let n = chunk.len() as u64;
            if skip >= n {
                skip -= n;
                continue;
            }
            let take = (n - skip).min(left);
            let part = chunk.slice(skip as usize..(skip + take) as usize);
            return Some((Ok(part), Some((res, 0, left - take))));
        }
    });
    Body::from_stream(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(v: &str) -> Asked {
        asked(Some(&HeaderValue::from_str(v).unwrap()), 100)
    }

    #[test]
    fn a_range_is_one_of_bytes_within_the_clip() {
        assert_eq!(asked(None, 100), Asked::Whole);
        assert_eq!(range("bytes=0-1"), Asked::Part(0, 1));
        assert_eq!(range("bytes=10-19"), Asked::Part(10, 19));
        assert_eq!(range("bytes=90-"), Asked::Part(90, 99));
        assert_eq!(range("bytes=90-500"), Asked::Part(90, 99));
        assert_eq!(range("bytes=-10"), Asked::Part(90, 99));
        assert_eq!(range("bytes=-500"), Asked::Part(0, 99));
        assert_eq!(range(" bytes= 5 - 6 "), Asked::Part(5, 6));
        // Past its end, or none of it.
        assert_eq!(range("bytes=100-"), Asked::Past);
        assert_eq!(range("bytes=100-200"), Asked::Past);
        assert_eq!(range("bytes=-0"), Asked::Past);
        assert_eq!(
            asked(Some(&HeaderValue::from_static("bytes=0-")), 0),
            Asked::Past
        );
        // What this does not take, or written wrong: all of it.
        for whole in [
            "items=0-1",
            "bytes=0-1,5-6",
            "bytes=5-1",
            "bytes=a-b",
            "bytes=-",
            "bytes=1",
        ] {
            assert_eq!(range(whole), Asked::Whole, "{whole}");
        }
    }

    #[test]
    fn only_videos_are_played() {
        assert!(playable("video/mp4"));
        assert!(playable("Video/WebM; codecs=vp9"));
        assert!(!playable("text/html"));
        assert!(!playable("image/svg+xml"));
        assert!(!playable(""));
    }
}
