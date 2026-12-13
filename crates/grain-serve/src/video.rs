//! Stories' clips, played from Bunny Stream: a story whose record has a
//! `video` keeps its clean clip on its author's PDS, and grain-serve gives
//! Bunny a copy to transcode for HLS, in the stories' library, and views
//! name it ([`crate::read::views`]) once Bunny says it plays.
//!
//! **Giving Bunny a clip.** A story a live path puts new or changed, public
//! or in a private account's space, is told to the keeper
//! ([`crate::index::video`]), which reads it from the index and, for a
//! clip within the policy ([`MOST_MILLIS`], [`MOST_BYTES`]) of a story
//! still in its day, fetches the clip's bytes itself (a public story's
//! from its author's PDS, `com.atproto.sync.getBlob`; a private one's from
//! the account's space, as grain-serve, a member, reads its pictures,
//! [`crate::spaces::member`]), makes a video in the library, uploads them
//! to it, and keeps which video it is. A clip past the policy, or of a
//! story past its day, is not given: the story is its cover. A story whose
//! clip changed has the old video deleted first; one whose clip is gone,
//! too. Backfill tells it nothing, as what it puts is not new. One clip
//! is given at a time, in the order told.
//!
//! **Bunny's word.** Bunny calls [`WEBHOOK`] as a video's status changes,
//! signed with the library's read-only API key (HMAC-SHA256 of the body,
//! hex, `X-BunnyStream-Signature`), and calls again, the same body, until
//! answered with a 2xx: what it says is kept by its `Timestamp`, so a
//! call again or out of order changes nothing ([`Index::video_said`]). The
//! first status 3 (finished) or 4 (a resolution finished) makes it play;
//! 5 (failed) is kept, and the story stays its cover. Once finished, the
//! keeper reads what Bunny has of it: the MP4 a player with no HLS plays,
//! and its length. A finish the keeper is too far behind to be told of is
//! answered 503, for Bunny to call again.
//!
//! **Deleting.** A story or account that leaves the index, or that an
//! admin takes down, has its videos deleted at Bunny, beside the CDN's
//! purge ([`crate::edge`]); so has a video given in place of another, or
//! one whose upload failed. Each is kept to delete in the index, in the
//! transaction that lets it go, and deleted by the keeper, which tries
//! again later, waiting twice as long each time up to [`LONGEST_WAIT`],
//! until Bunny says it is gone (or has none of it), after a restart too.
//! A story's video is kept while its record is, past its day too, as its
//! archive plays it: no sweeper deletes it.
//!
//! **Settings.** All of `BUNNY_STREAM_LIBRARY`, `BUNNY_STREAM_KEY`,
//! `BUNNY_STREAM_CDN`, `BUNNY_STREAM_TOKEN_KEY` and
//! `BUNNY_STREAM_WEBHOOK_SECRET`, or none ([`Library::given`]): with none,
//! nothing is given to Bunny, and a story with a clip is its cover.

use crate::App;
use crate::edge::Timing;
use crate::index::Index;
use crate::index::video::{Change, Found};
use anyhow::{Context, bail};
use atproto::blob::BlobRef;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use reqwest::header::RETRY_AFTER;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// How many clips to give, and finishes to read, wait for the keeper
/// before more are refused.
pub const QUEUED: usize = 1_000;
/// The longest a video that failed to delete at Bunny waits to be tried
/// again.
pub const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// How many videos kept to delete are taken at a time.
const DELETES_AT_ONCE: usize = 100;
/// Bunny Stream's API, unless `--bunny-stream-api` says.
pub const API: &str = "https://video.bunnycdn.com";
/// Where Bunny tells grain-serve of its videos.
pub const WEBHOOK: &str = "/bunny-stream/webhook";
/// The longest clip given to Bunny, in milliseconds, as its record says:
/// the composer's 15 seconds, and some.
pub const MOST_MILLIS: i64 = 20_000;
/// The largest clip given to Bunny, in bytes.
pub const MOST_BYTES: u64 = 30_000_000;
/// How long fetching a clip or uploading it may take.
const TAKES: Duration = Duration::from_secs(120);
/// The highest MP4 a view names, of those Bunny makes: a story fills a
/// phone, and its clip was recorded at 1080p at most.
const MP4_HEIGHT: u32 = 720;

/// The stories' library at Bunny Stream: its API and ID, and the keys it
/// takes; its CDN and the key its URLs are signed with
/// ([`crate::cdn::Cdn::with_videos`]); and the secret its webhook is
/// signed with, the library's read-only API key.
#[derive(Clone, PartialEq)]
pub struct Library {
    /// Such as [`API`].
    pub api: String,
    pub id: String,
    /// The library's API key, which makes, uploads and deletes videos.
    pub key: String,
    /// Its CDN, such as `https://vz-0123abcd-456.b-cdn.net`.
    pub cdn: String,
    /// Its CDN's token authentication key.
    pub token_key: String,
    /// What its webhook is signed with: the library's read-only API key.
    pub webhook_secret: String,
}

impl std::fmt::Debug for Library {
    /// Where it is, never its keys.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("api", &self.api)
            .field("id", &self.id)
            .field("cdn", &self.cdn)
            .finish()
    }
}

/// The environment's names for a [`Library`], each with what it holds.
pub const ENV: [(&str, &str); 5] = [
    ("BUNNY_STREAM_LIBRARY", "the stories' library's ID"),
    ("BUNNY_STREAM_KEY", "its API key"),
    ("BUNNY_STREAM_CDN", "its CDN, https://vz-….b-cdn.net"),
    (
        "BUNNY_STREAM_TOKEN_KEY",
        "its CDN's token authentication key",
    ),
    (
        "BUNNY_STREAM_WEBHOOK_SECRET",
        "its read-only API key, which signs its webhook",
    ),
];

impl Library {
    /// The library `get` names (an empty value as none), and
    /// `--bunny-stream-api`: all five of [`ENV`], or none, which gives
    /// Bunny nothing. Some without the rest is refused, naming the rest.
    pub fn given(get: impl Fn(&str) -> Option<String>) -> Result<Option<Library>, String> {
        let values = ENV.map(|(name, _)| get(name));
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let missing: Vec<&str> = ENV
            .iter()
            .zip(&values)
            .filter(|(_, v)| v.is_none())
            .map(|((name, _), _)| *name)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "Bunny Stream needs all of {}: {} not set",
                ENV.map(|(n, _)| n).join(", "),
                missing.join(", ")
            ));
        }
        let [id, key, cdn, token_key, webhook_secret] = values.map(Option::unwrap_or_default);
        if !cdn.starts_with("https://") && !cdn.starts_with("http://") {
            return Err("BUNNY_STREAM_CDN is a URL, https://vz-….b-cdn.net".into());
        }
        let api = get("--bunny-stream-api").unwrap_or_else(|| API.into());
        Ok(Some(Library {
            api: api.trim_end_matches('/').to_string(),
            id,
            key,
            cdn: cdn.trim_end_matches('/').to_string(),
            token_key,
            webhook_secret,
        }))
    }

    fn videos(&self) -> String {
        format!("{}/library/{}/videos", self.api, self.id)
    }
}

/// The keeper of stories' clips at Bunny, at work on a server's index.
pub struct Keeper {
    pub app: Arc<App>,
    /// How long a call Bunny failed waits to be tried again.
    pub timing: Timing,
    /// The most of a clip it reads: [`MOST_BYTES`].
    pub most_bytes: u64,
}

impl Keeper {
    /// Starts giving Bunny the clips the index says, and deleting there
    /// what it says, on the runtime this is called on: for a server with an
    /// index and a library. Whether it does.
    pub fn start(self) -> bool {
        let (Some(index), Some(library)) = (self.app.index.clone(), self.app.videos.clone()) else {
            return false;
        };
        let (to, from) = mpsc::channel(QUEUED);
        if !index.video_to(to) {
            return false;
        }
        tracing::info!(library = ?library, "giving stories' clips to Bunny Stream");
        tokio::spawn(self.run(index, library, from));
        true
    }

    /// Takes each change the index tells of, one after another, and
    /// deletes at Bunny what is kept to delete there as it falls due.
    async fn run(self, index: Arc<Index>, library: Arc<Library>, mut from: mpsc::Receiver<Change>) {
        let bunny = Bunny {
            http: self.app.ctx.http.clone(),
            library,
            timing: self.timing,
        };
        loop {
            let wait = match self.delete_due(&index, &bunny).await {
                Ok(wait) => wait,
                Err(e) => {
                    tracing::warn!(error = %e, "video: keeping what to delete at Bunny");
                    self.timing.retry
                }
            };
            tokio::select! {
                Some(change) = from.recv() => self.take(&index, &bunny, change).await,
                () = index.video_deletes_told() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// Does what `change` says.
    async fn take(&self, index: &Index, bunny: &Bunny, change: Change) {
        match change {
            Change::Upload(uri) => {
                if let Err(e) = self.upload(index, bunny, &uri).await {
                    tracing::warn!(%uri, error = %format!("{e:#}"), "video: giving Bunny a clip");
                }
            }
            Change::Finished(guid) => {
                if let Err(e) = rendered(index, bunny, &guid).await {
                    tracing::warn!(%guid, error = %format!("{e:#}"), "video: reading what Bunny made");
                }
            }
        }
    }

    /// Deletes at Bunny each video kept to delete that is due, forgetting
    /// it once Bunny says it is gone; one that failed is tried again
    /// later, twice as long after each failure, up to [`LONGEST_WAIT`].
    /// How long until the next is due.
    async fn delete_due(&self, index: &Index, bunny: &Bunny) -> rusqlite::Result<Duration> {
        let now = grain::keys::now_micros();
        for (guid, tries) in index.video_deletes_due(now, DELETES_AT_ONCE)? {
            match bunny.delete(&guid).await {
                Ok(()) => index.video_deleted(&guid)?,
                Err(e) => {
                    let wait = self.timing.retry.saturating_mul(1 << tries.min(20));
                    let wait = wait.min(LONGEST_WAIT);
                    tracing::warn!(%guid, tries = tries + 1, ?wait, error = %format!("{e:#}"), "video: deleting at Bunny, to try again");
                    let due = grain::keys::now_micros() + wait.as_micros() as u64;
                    index.video_delete_failed(&guid, due)?;
                }
            }
        }
        Ok(match index.video_delete_next()? {
            Some(due) => Duration::from_micros(due.saturating_sub(grain::keys::now_micros())),
            None => LONGEST_WAIT,
        })
    }

    /// Gives Bunny the clip of the story at `uri`, if it should play one
    /// ([`clip`]) that Bunny does not hold, deleting there any other it
    /// held of it.
    async fn upload(&self, index: &Index, bunny: &Bunny, uri: &str) -> anyhow::Result<()> {
        let found = index.found_story(uri)?;
        let clip = found.as_ref().and_then(clip);
        let held = index.held_video(uri)?;
        if let Some(held) = held {
            if clip
                .as_ref()
                .is_some_and(|c| c.cid.to_string() == held.file)
            {
                return Ok(());
            }
            index.drop_video(uri, &held.guid)?;
        }
        let (Some(found), Some(clip)) = (found, clip) else {
            return Ok(());
        };
        let file = clip.cid.to_string();
        let bytes = self.fetch(&found, &file).await?;
        let guid = bunny.create(uri).await?;
        index.hold_video(uri, &found.did, &file, &guid)?;
        let put = bunny.put(&guid, bytes).await;
        // Gone while it was given, or not given at all: not kept.
        let gone = index.found_story(uri)?.is_none();
        if put.is_err() || gone {
            index.drop_video(uri, &guid)?;
        }
        put
    }

    /// The bytes of the clip `cid` of `found`, a story: from its author's
    /// PDS, or the space of the private account that holds it. Read no
    /// further than [`Keeper::most_bytes`].
    async fn fetch(&self, found: &Found, cid: &str) -> anyhow::Result<Bytes> {
        let app = &self.app;
        let most = self.most_bytes;
        if let Some(account) = &found.account {
            let space = crate::private::sync::space_of(account);
            let reading = crate::spaces::member::Reading::new(app, &space, &[]).await?;
            let most = usize::try_from(most).unwrap_or(usize::MAX);
            let (_, bytes) = reading.blob(&found.did, cid, most).await?;
            return Ok(bytes);
        }
        let pds = grain::identity::resolve_pds(&app.ctx, &found.did).await?;
        let url = format!(
            "{}/xrpc/com.atproto.sync.getBlob",
            pds.trim_end_matches('/')
        );
        let mut res = app
            .ctx
            .guarded
            .get(&url)?
            .query(&[("did", found.did.as_str()), ("cid", cid)])
            .timeout(TAKES)
            .send()
            .await?;
        anyhow::ensure!(
            res.status().is_success(),
            "its PDS answered {}",
            res.status()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await? {
            bytes.extend_from_slice(&chunk);
            anyhow::ensure!(bytes.len() as u64 <= most, "past {most} bytes");
        }
        Ok(bytes.into())
    }
}

/// The clip of `found` that Bunny should play: its record's `video.file`,
/// within the policy, as its record says ([`MOST_MILLIS`], [`MOST_BYTES`]),
/// of a story still in its day; none otherwise.
pub fn clip(found: &Found) -> Option<BlobRef> {
    let story = &found.story;
    let video = &story.video.as_ref()?.0;
    let file = BlobRef::from_json(&video["file"])?;
    let live = story.created_at > crate::read::views::ago(crate::read::views::STORY_MICROS);
    let short = video["duration"]
        .as_i64()
        .is_none_or(|ms| ms <= MOST_MILLIS);
    let small = file.size.is_none_or(|size| size <= MOST_BYTES);
    (live && short && small).then_some(file)
}

/// Bunny Stream's API, for one library.
struct Bunny {
    http: reqwest::Client,
    library: Arc<Library>,
    timing: Timing,
}

/// A video Bunny made.
#[derive(Deserialize)]
struct Made {
    guid: String,
}

/// What Bunny has of a video.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Video {
    #[serde(default)]
    available_resolutions: Option<String>,
    #[serde(default, rename = "hasMP4Fallback")]
    has_mp4_fallback: bool,
    /// Its length, in seconds.
    #[serde(default)]
    length: Option<i64>,
}

impl Bunny {
    /// Sends what `request` makes, trying again while Bunny takes too many
    /// at once or fails, until [`Timing::attempts`]; its answer, or why
    /// none came.
    async fn send(
        &self,
        request: impl Fn() -> reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        let mut tried = 0;
        loop {
            tried += 1;
            let sent = request()
                .header("AccessKey", &self.library.key)
                .timeout(TAKES)
                .send()
                .await;
            let (wait, why) = match sent {
                Ok(res) if res.status().is_success() => return Ok(res),
                Ok(res) if again(res.status()) => {
                    let after = res.headers().get(RETRY_AFTER);
                    let after = after.and_then(|v| v.to_str().ok()?.parse().ok());
                    let wait = after.map_or(self.timing.retry, Duration::from_secs);
                    (wait, format!("answered {}", res.status()))
                }
                Ok(res) => return Ok(res),
                Err(e) => (self.timing.retry, e.to_string()),
            };
            if tried >= self.timing.attempts {
                bail!("{why}, {tried} times");
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// Makes a video in the library, titled `title`: its GUID.
    async fn create(&self, title: &str) -> anyhow::Result<String> {
        let body = serde_json::json!({ "title": title });
        let url = self.library.videos();
        let res = self.send(|| self.http.post(&url).json(&body)).await?;
        anyhow::ensure!(
            res.status().is_success(),
            "making a video: {}",
            res.status()
        );
        let made: Made = res.json().await.context("making a video")?;
        anyhow::ensure!(
            guid(&made.guid),
            "making a video: its GUID is {:?}",
            made.guid
        );
        Ok(made.guid)
    }

    /// Uploads `bytes` as the video `guid`.
    async fn put(&self, guid: &str, bytes: Bytes) -> anyhow::Result<()> {
        let url = format!("{}/{guid}", self.library.videos());
        let res = self
            .send(|| self.http.put(&url).body(bytes.clone()))
            .await?;
        anyhow::ensure!(res.status().is_success(), "uploading: {}", res.status());
        Ok(())
    }

    /// Deletes the video `guid`: one Bunny no longer has is deleted.
    async fn delete(&self, guid: &str) -> anyhow::Result<()> {
        let url = format!("{}/{guid}", self.library.videos());
        let res = self.send(|| self.http.delete(&url)).await?;
        let status = res.status();
        anyhow::ensure!(
            status.is_success() || status == StatusCode::NOT_FOUND,
            "answered {status}"
        );
        Ok(())
    }

    /// What Bunny has of the video `guid`.
    async fn video(&self, guid: &str) -> anyhow::Result<Video> {
        let url = format!("{}/{guid}", self.library.videos());
        let res = self.send(|| self.http.get(&url)).await?;
        anyhow::ensure!(res.status().is_success(), "answered {}", res.status());
        Ok(res.json().await?)
    }
}

/// Keeps what Bunny made of the video `guid`, once finished: its MP4 and
/// its length.
async fn rendered(index: &Index, bunny: &Bunny, guid: &str) -> anyhow::Result<()> {
    let video = bunny.video(guid).await?;
    let mp4 = match video.has_mp4_fallback {
        true => mp4(video.available_resolutions.as_deref().unwrap_or_default()),
        false => None,
    };
    let length = video.length.filter(|s| *s > 0).map(|s| s * 1000);
    index.video_rendered(guid, mp4.as_deref(), length)?;
    Ok(())
}

/// The MP4 a view names of those `resolutions` (`240p,360p,720p`) Bunny
/// made: the highest up to [`MP4_HEIGHT`], else the lowest above it.
fn mp4(resolutions: &str) -> Option<String> {
    let mut heights: Vec<u32> = resolutions
        .split(',')
        .filter_map(|r| r.trim().strip_suffix('p')?.parse().ok())
        .collect();
    heights.sort_unstable();
    let height = heights
        .iter()
        .rev()
        .find(|h| **h <= MP4_HEIGHT)
        .or(heights.first())?;
    Some(format!("play_{height}p.mp4"))
}

/// Whether `text` is a GUID as Bunny makes them, safe in a path.
fn guid(text: &str) -> bool {
    !text.is_empty() && text.len() <= 64 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Whether a call Bunny answered with `status` may go if tried again:
/// one it took too many of at once, or failed itself.
fn again(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// What Bunny's webhook says of a video.
#[derive(Deserialize)]
struct Said {
    #[serde(rename = "VideoLibraryId")]
    library: serde_json::Value,
    #[serde(rename = "VideoGuid")]
    guid: String,
    #[serde(rename = "Status")]
    status: i64,
    /// When it happened, which orders what it says of a video.
    #[serde(rename = "Timestamp", default)]
    timestamp: Option<String>,
}

/// The signature Bunny Stream gives a webhook's `body` under `secret`, v1:
/// the lowercase hex HMAC-SHA256 of the body.
pub fn signature(secret: &str, body: &[u8]) -> String {
    let mac = crate::cdn::hmac_sha256(secret.as_bytes(), &[body]);
    mac.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `headers` sign `body` as Bunny Stream signs a webhook, v1
/// ([`signature`]).
pub fn signed(secret: &str, headers: &HeaderMap, body: &[u8]) -> bool {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if header("x-bunnystream-signature-version") != Some("v1")
        || header("x-bunnystream-signature-algorithm") != Some("hmac-sha256")
    {
        return false;
    }
    let Some(signature) = header("x-bunnystream-signature") else {
        return false;
    };
    let want = self::signature(secret, body);
    // As long as each other: no early return on the first difference.
    want.len() == signature.len()
        && want
            .bytes()
            .zip(signature.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0
}

/// [`WEBHOOK`]: what Bunny says of a video of the stories' library, kept
/// once its signature holds ([`signed`]). Unsigned, 401, which Bunny does
/// not try again; a video the index does not hold, or of another library,
/// or a status of none of the five a clip goes through, 200, as nothing
/// is to be done; one the index failed to keep, 500, and a finish the
/// keeper is too far behind to be told of, 503, which Bunny tries again.
pub async fn webhook(State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes) -> StatusCode {
    let (Some(index), Some(library)) = (&app.index, &app.videos) else {
        return StatusCode::NOT_FOUND;
    };
    if !signed(&library.webhook_secret, &headers, &body) {
        return StatusCode::UNAUTHORIZED;
    }
    let Ok(said) = serde_json::from_slice::<Said>(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let ours = match &said.library {
        serde_json::Value::Number(n) => n.to_string() == library.id,
        serde_json::Value::String(s) => *s == library.id,
        _ => false,
    };
    if !ours || !(0..=5).contains(&said.status) {
        return StatusCode::OK;
    }
    let at = said.timestamp.unwrap_or_else(grain::keys::now_iso);
    match index.video_said(&said.guid, said.status, &at) {
        Ok(true) if said.status == 3 => match index.video_finished(&said.guid) {
            true => StatusCode::OK,
            false => StatusCode::SERVICE_UNAVAILABLE,
        },
        Ok(_) => StatusCode::OK,
        Err(e) => {
            tracing::warn!(guid = %said.guid, error = %e, "video: keeping what Bunny said");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_is_all_five_or_none() {
        let none = |_: &str| None;
        assert_eq!(Library::given(none), Ok(None));
        let all = |name: &str| match name {
            "BUNNY_STREAM_CDN" => Some("https://vz-1.b-cdn.net/".to_string()),
            "--bunny-stream-api" => None,
            name => Some(format!("{name}-value")),
        };
        let library = Library::given(all).unwrap().unwrap();
        assert_eq!(library.api, API);
        assert_eq!(library.id, "BUNNY_STREAM_LIBRARY-value");
        assert_eq!(library.cdn, "https://vz-1.b-cdn.net");
        assert_eq!(
            library.videos(),
            "https://video.bunnycdn.com/library/BUNNY_STREAM_LIBRARY-value/videos"
        );
        // Its keys are never shown.
        assert!(!format!("{library:?}").contains("KEY"), "{library:?}");
        let some = |name: &str| (name == "BUNNY_STREAM_KEY").then(|| "k".to_string());
        let why = Library::given(some).unwrap_err();
        assert!(why.ends_with("BUNNY_STREAM_LIBRARY, BUNNY_STREAM_CDN, BUNNY_STREAM_TOKEN_KEY, BUNNY_STREAM_WEBHOOK_SECRET not set"), "{why}");
        let host = |name: &str| match name {
            "BUNNY_STREAM_CDN" => Some("vz-1.b-cdn.net".to_string()),
            "--bunny-stream-api" => None,
            _ => Some("x".to_string()),
        };
        assert!(Library::given(host).is_err());
    }

    #[test]
    fn a_webhook_is_signed_as_bunny_signs_it() {
        let body = br#"{"VideoLibraryId":133,"VideoGuid":"657bb740-a71b-4529-a012-528021c31a92","Status":3}"#;
        let mac = crate::cdn::hmac_sha256(b"read-only", &[body]);
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        let headers = |version: &str, algorithm: &str, signature: &str| {
            let mut h = HeaderMap::new();
            h.insert("X-BunnyStream-Signature-Version", version.parse().unwrap());
            h.insert(
                "X-BunnyStream-Signature-Algorithm",
                algorithm.parse().unwrap(),
            );
            h.insert("X-BunnyStream-Signature", signature.parse().unwrap());
            h
        };
        assert!(signed(
            "read-only",
            &headers("v1", "hmac-sha256", &hex),
            body
        ));
        assert!(!signed("other", &headers("v1", "hmac-sha256", &hex), body));
        assert!(!signed(
            "read-only",
            &headers("v2", "hmac-sha256", &hex),
            body
        ));
        assert!(!signed(
            "read-only",
            &headers("v1", "hmac-sha1", &hex),
            body
        ));
        assert!(!signed(
            "read-only",
            &headers("v1", "hmac-sha256", &hex.to_uppercase()),
            body
        ));
        assert!(!signed(
            "read-only",
            &headers("v1", "hmac-sha256", &hex),
            b"{}"
        ));
        assert!(!signed("read-only", &HeaderMap::new(), body));
        // Its version and algorithm said, but no signature.
        let mut unsigned = headers("v1", "hmac-sha256", &hex);
        unsigned.remove("X-BunnyStream-Signature");
        assert!(!signed("read-only", &unsigned, body));
    }

    #[test]
    fn the_mp4_named_is_the_highest_up_to_720p() {
        assert_eq!(
            mp4("240p,360p,720p,1080p").as_deref(),
            Some("play_720p.mp4")
        );
        assert_eq!(mp4("360p, 480p").as_deref(), Some("play_480p.mp4"));
        assert_eq!(mp4("1080p").as_deref(), Some("play_1080p.mp4"));
        assert_eq!(mp4(""), None);
        assert!(guid("657bb740-a71b-4529-a012-528021c31a92"));
        assert!(!guid("../x") && !guid(""));
    }
}
