//! A story's clip, served by grain-serve itself until Bunny Stream plays
//! it ([`crate::video`]), so a story plays the moment it is posted: its
//! `storyView.video` names it at a URL grain-serve signed for a while
//! ([`crate::cdn::Cdn::clip_url`]), given only to a viewer the query let
//! see the story, and this serves it, for whoever holds the URL until it
//! lapses, from a copy grain-serve keeps on disk ([`copies`]), made from
//! where the clip is: a public story's from its author's PDS
//! (`com.atproto.sync.getBlob`), one in a private account's space or a
//! close friends' from that space as grain-serve, a member, reads it
//! ([`crate::spaces::member`]).
//!
//! Only the clip a story's record names in its `video.file`, within the
//! policy ([`crate::video::takes`]), and only while the story shows: one
//! deleted, taken down, or of an account taken down, gone, or, for one
//! in a space, whose space shows no more, answers 404, as does any URL it
//! did not
//! sign. The copy is the clip whole, its bytes held to its CID, no more
//! than its record says it is ([`crate::video::MOST_BYTES`] at most); it
//! is served whole, or a `Range` of it as a player seeking in it asks
//! (Safari and iOS's player ask for nothing else, a range at a time), each
//! from the file.
//!
//! **Checked first.** A clip is served, given to Bunny ([`crate::video`])
//! and named in its story's view only once every check of [`CHECKS`] has
//! passed it ([`crate::index::Index::clip_cleared`]): until then, and for
//! a clip one refused or held, its URL answers 404 and its story is its
//! cover. The one check is against known CSAM ([`crate::csam`]), of the
//! PDQ hashes of its frames ([`frames`]), read from its copy.

pub mod copies;
pub mod frames;

/// The checks that pass a clip before it is served, by name.
pub const CHECKS: &[&str] = &[crate::csam::CHECK];

pub use copies::Copies;

use crate::App;
use crate::index::video::Found;
use crate::private::Kind as Own;
use crate::read::Reader;
use crate::video::takes;
use atproto::blob::BlobRef;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use std::time::Duration;

/// Where a story is: public, or in a space of its account's own, a
/// private account's or its close friends'.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Public,
    Space(Own),
}

impl Kind {
    /// The kind a signed URL names: `public`, or a space's by its name
    /// (`private`, `friends`).
    fn named(kind: &str) -> Option<Kind> {
        match kind {
            "public" => Some(Kind::Public),
            space => Own::named(space).map(Kind::Space),
        }
    }
}

/// A story's clip, as a signed URL names it: `did`'s story `rkey`, of
/// `kind`, and the clip `cid` its record names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Clip {
    pub kind: Kind,
    pub did: String,
    pub rkey: String,
    pub cid: String,
}

impl Clip {
    /// The clip `cid` of `found`, the story at `uri`, as a URL would name
    /// it: none for a story in a space that another account than its own
    /// wrote, which no URL names.
    pub fn of(found: &Found, uri: &str, cid: &str) -> Option<Clip> {
        let kind = match &found.account {
            Some((_, account)) if *account != found.did => return None,
            Some((kind, _)) => Kind::Space(*kind),
            None => Kind::Public,
        };
        Some(Clip {
            kind,
            did: found.did.clone(),
            rkey: uri.rsplit('/').next()?.into(),
            cid: cid.into(),
        })
    }

    /// The URI of its story.
    fn story(&self) -> String {
        let Clip { did, rkey, .. } = self;
        match self.kind {
            Kind::Public => format!("at://{did}/{STORY}/{rkey}"),
            Kind::Space(kind) => crate::index::private::uri_of(kind, did, did, STORY, rkey),
        }
    }
}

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
    let Some(kind) = Kind::named(&kind) else {
        return gone();
    };
    let clip = Clip {
        kind,
        did,
        rkey,
        cid,
    };
    let Some(file) = named(&app, &clip) else {
        app.clips.remove(&clip);
        return gone();
    };
    if !cleared(&app, &clip.cid) {
        return gone();
    }
    let copy = match copies::open(&app, &clip, &file).await {
        Ok(copy) => copy,
        Err(e) => {
            let Clip { did, cid, .. } = &clip;
            tracing::info!(%did, %cid, error = %format!("{e:#}"), "a story's clip failed to come");
            return gone();
        }
    };
    let total = copy.size;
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
    let cache = match clip.kind {
        Kind::Space(_) => format!("private, max-age={left}"),
        Kind::Public => format!("public, max-age={left}"),
    };
    let mime = copy.mime.clone();
    let mut answer = Response::new(copy.range(start, len));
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

/// The clip `clip` names, where its story shows and its record names that
/// clip, within the policy; none otherwise.
fn named(app: &App, clip: &Clip) -> Option<BlobRef> {
    let file = story_clip(app, &clip.story())?;
    (file.cid.to_string() == clip.cid).then_some(file)
}

/// The clip of the story at `uri`, public or by its `at:space/` URI in a
/// private account's space, where the story shows and grain-serve takes
/// the clip ([`takes`]); none otherwise.
pub fn story_clip(app: &App, uri: &str) -> Option<BlobRef> {
    let index = app.index.as_ref()?;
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
            asks: None,
        };
        crate::read::story::clip_story(&reader, uri)
    });
    let found = found.inspect_err(|e| tracing::warn!(%uri, error = %e, "reading a story's clip"));
    let story = found.ok()??;
    takes(&story.record.video.as_ref()?.0)
}

/// How long `refreshRecords` waits, from when it is called, for the clips
/// of the stories it is told of to be checked ([`settled`]), so that the
/// author's app says a story is posted once it plays: production cleared
/// a 15 s clip about 3.4 s after its write (copied in about a second, its
/// frames read and answered for in under two). Under HUD's 10 s for a
/// call to an app's server (hud-core's `pds_call`), the read from the PDS
/// and the rest of the call included.
pub const WAIT: Duration = Duration::from_secs(8);

/// Waits until no check of [`CHECKS`] is left to say anything of any of
/// the clips `cids` ([`crate::index::Index::clips_settled`]), or until
/// `until`: whether none is. It holds nothing of the index meanwhile,
/// woken as each check passes, refuses or holds a clip
/// ([`crate::index::Index::clip_checks_told`]). An index that fails to
/// say ends it, logged, as none is.
pub async fn settled(
    index: &crate::index::Index,
    cids: &[&str],
    until: tokio::time::Instant,
) -> bool {
    let mut told = index.clip_checks_told();
    loop {
        let settled = match index.clips_settled(cids) {
            Ok(settled) => settled,
            Err(e) => {
                tracing::warn!(error = %e, "reading whether stories' clips were checked");
                return false;
            }
        };
        if cids.iter().all(|cid| settled.contains(*cid)) {
            return true;
        }
        // The index, which tells, outlives the wait: only time ends it.
        let changed = tokio::time::timeout_at(until, told.changed()).await;
        if changed.is_err() {
            return false;
        }
    }
}

/// Whether every check of [`CHECKS`] passed the clip `cid`
/// ([`crate::index::Index::clip_cleared`]): none did on a server with no
/// index.
pub fn cleared(app: &App, cid: &str) -> bool {
    let Some(index) = app.index.as_ref() else {
        return false;
    };
    let cleared = index.clip_cleared(cid);
    let cleared = cleared
        .inspect_err(|e| tracing::warn!(%cid, error = %e, "reading whether a clip was checked"));
    cleared.unwrap_or(false)
}

/// The clip `clip` names, a public story's from its author's PDS, or one
/// in a space from that space: the answer, its body unread.
async fn fetched(app: &App, clip: &Clip) -> anyhow::Result<reqwest::Response> {
    let Clip { did, cid, .. } = clip;
    if let Kind::Space(kind) = clip.kind {
        let space = kind.space(did);
        let reading = crate::spaces::member::Reading::new(app, &space, &[]).await?;
        return reading.blob_streamed(did, cid).await;
    }
    from_pds(app, did, cid).await
}

/// The blob `cid` of `did`'s, from its PDS (`com.atproto.sync.getBlob`),
/// or where it redirects to ([`grain::env::Ctx::blobs`]): an answer that
/// succeeded, its body left to read as it streams in.
pub async fn from_pds(app: &App, did: &str, cid: &str) -> anyhow::Result<reqwest::Response> {
    let pds = grain::identity::resolve_pds(&app.ctx, did).await?;
    let url = format!(
        "{}/xrpc/com.atproto.sync.getBlob",
        pds.trim_end_matches('/')
    );
    let res = app.ctx.blobs.get(&url)?;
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

    #[test]
    fn no_clip_is_cleared_on_a_server_with_no_index() {
        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        assert!(!cleared(
            &App::bare(ctx),
            "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m"
        ));
    }

    #[test]
    fn an_index_that_fails_names_no_clip_and_clears_none() {
        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        let index = Arc::new(crate::index::Index::memory().unwrap());
        let app = App {
            index: Some(index.clone()),
            ..App::bare(ctx)
        };
        let uri = "at://did:plc:a/social.grain.story/3l3qo2vuowo2a";
        let cid = "bafkreib7ytgp45cyodrmbwm7ohzq74dfnsg63va4yhl5hu3wwdn6nbpc6m";
        assert!(story_clip(&app, uri).is_none(), "no such story");
        index
            .writing(|db| db.execute_batch("DROP TABLE story; DROP TABLE clip_check"))
            .unwrap();
        assert!(story_clip(&app, uri).is_none());
        assert!(!cleared(&app, cid));
    }

    #[tokio::test]
    async fn a_wait_on_clips_ends_once_every_check_said_something_or_at_its_bound() {
        use crate::index::Index;
        use tokio::time::Instant;
        const NOW: &str = "2026-12-15T05:39:00.000Z";
        let index = Arc::new(Index::memory().unwrap());
        let check = crate::csam::CHECK;
        let (passing, refused, matching) = ("bafypassing", "bafyrefused", "bafymatching");
        // None checked: it waits to its bound, and says so.
        let soon = Instant::now() + Duration::from_millis(50);
        assert!(!settled(&index, &[passing], soon).await);
        assert!(Instant::now() >= soon);
        // Nothing to wait on.
        assert!(settled(&index, &[], soon).await);
        // Passed and refused while it waits: woken by each, it ends at once.
        index.clip_waits(passing, check).unwrap();
        let checking = index.clone();
        let checks = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            checking.clip_refused(refused, check, NOW).unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            checking.clip_passed(passing, check, NOW).unwrap();
        });
        let started = Instant::now();
        let bound = started + Duration::from_secs(30);
        assert!(settled(&index, &[passing, refused], bound).await);
        assert!(started.elapsed() < Duration::from_secs(5));
        checks.await.unwrap();
        // One of whose frames matched, held: it never plays, so is settled.
        index.clip_waits(matching, check).unwrap();
        let frames = ["a".to_string(), "b".to_string()];
        index
            .hashed(matching, &frames, NOW, crate::index::csam::FIRST)
            .unwrap();
        assert!(index.clips_settled(&[matching]).unwrap().is_empty());
        let due = index.due_scans(NOW, 10).unwrap();
        index.scanned(&due[0], Some("S"), NOW, NOW).unwrap();
        let all = index.clips_settled(&[passing, refused, matching]).unwrap();
        assert_eq!(all.len(), 3);
        // Clips are checked only once the scans are started.
        assert!(!index.checks_clips());
        let (to, _from) = tokio::sync::mpsc::channel(1);
        assert!(index.scan_to(to));
        assert!(index.checks_clips());
        // An index that fails to say: it ends, as none is.
        index
            .writing(|db| db.execute_batch("DROP TABLE clip_check"))
            .unwrap();
        assert!(!settled(&index, &[passing], bound).await);
    }
}
