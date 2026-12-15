//! Keeping grain's CDN in step with the index: what arrives is warmed,
//! and what leaves or is taken down is purged. The index says which
//! ([`crate::index::edge`]); this keeps the CDN, off the path of the
//! request or the stream that brought it, so that neither waits on it.
//!
//! **Warming.** A photo, story or avatar a live path puts new or changed in
//! the index is fetched through the CDN at once, at each preset the views
//! and grain-serve's own cards draw it at ([`shown_at`]), so that the
//! first to see it is not the first to ask: a miss costs seconds, the
//! PDS's blob fetched and imgproxy's encode, and a story lives a day, seen
//! by few, each usually the first where they are. Each URL is asked for
//! each type it may be drawn in ([`accepts`]), as the CDN keeps a copy for
//! each type it varies on: one after another, so that where both are drawn
//! alike, the second is the CDN's copy of the first and not a second miss
//! at the origin. At most `at_once` URLs are warmed at a time; a request
//! that fails is logged and dropped, and the image is drawn when it is
//! first asked for, as before.
//!
//! **Purging.** An account or a record an admin takes down, an account its
//! host suspends or takes down ([`crate::jetstream`]), and an account or a
//! record a labeler grain follows comes to hide ([`crate::labeler`])
//! ([`Index::uncache`]), the image of a record or an account that leaves
//! the index, live or found gone by backfill, and the image a record
//! changed no longer has, as an avatar replaced, is purged from Bunny, the
//! CDN in front of imgproxy,
//! at every URL of every preset grain signs one at ([`cdn::PRESETS`],
//! [`Cdn::cached_at`]), by Bunny's API
//! with the key in `BUNNY_API_KEY`: the CDN keeps an image for a year, and
//! one who kept its URL would see it there all that while. Purges go one
//! at a time, as Bunny allows about five a second, and one Bunny refuses
//! for that (429), or fails, is tried again after [`Timing::retry`], or
//! `Retry-After`, up to [`Timing::attempts`] times, then logged and dropped.
//!
//! Only grain's own CDN is kept ([`Cdn::own`]): Bluesky's is not ours to
//! warm or purge.

use crate::cdn::{
    self, AVATAR, AVATAR_OG, AVATAR_THUMBNAIL, Cdn, FULLSIZE, FULLSIZE_OG, LARGE, SMALL, THUMBNAIL,
    THUMBNAIL_OG,
};
use crate::index::edge::{Change, Image};
use crate::index::{Index, record_uri};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, RETRY_AFTER};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore, mpsc};

/// How many changes wait for the keeper before more are dropped.
pub const QUEUED: usize = 10_000;
/// How many requests warm the CDN at once, unless `--cdn-warm` says.
pub const AT_ONCE: usize = 4;
/// Bunny's API, which purges, unless `--bunny-api` says.
pub const BUNNY_API: &str = "https://api.bunny.net";
/// The types a browser's URL is warmed for, as `Accept` asks them, in
/// order: AVIF for those that take it, and JPEG for the rest. Until
/// imgproxy answers AVIF to those that take it and the CDN varies on it,
/// both are drawn as JPEG, and the second is a hit.
pub const ACCEPTS: &[&str] = &["image/avif", "image/jpeg"];

/// The types `preset` is warmed for: an OpenGraph twin is JPEG whatever
/// is asked ([`cdn::AVATAR_OG`]), and grain-serve asks it as no browser.
fn accepts(preset: &str) -> &'static [&'static str] {
    match preset.ends_with("_og") {
        true => &["image/jpeg"],
        false => ACCEPTS,
    }
}

/// The presets the images of `collection`'s records are drawn at: as the
/// views draw an avatar, and a photo or a story in the feeds, grids and
/// stories ([`crate::read::views`]), and as grain-serve's cards draw them
/// ([`crate::og`]).
fn shown_at(collection: &str) -> &'static [&'static str] {
    match collection {
        "social.grain.actor.profile" => &[AVATAR_THUMBNAIL, AVATAR, AVATAR_OG],
        "social.grain.story" => &[THUMBNAIL, LARGE, FULLSIZE_OG],
        _ => &[SMALL, THUMBNAIL, LARGE, FULLSIZE, THUMBNAIL_OG, FULLSIZE_OG],
    }
}

/// How long purging waits.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long a purge that failed waits to be tried again, unless Bunny
    /// says how long.
    pub retry: Duration,
    /// How many times a purge is tried before it is dropped.
    pub attempts: u32,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            retry: Duration::from_secs(1),
            attempts: 10,
        }
    }
}

/// Bunny's API, and the key it takes, to purge with.
#[derive(Clone, PartialEq)]
pub struct Purge {
    /// Such as [`BUNNY_API`].
    pub api: String,
    pub key: String,
}

impl std::fmt::Debug for Purge {
    /// The API, never the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Purge").field("api", &self.api).finish()
    }
}

/// The CDN's keeper, at work on an index.
pub struct Edge {
    pub index: Arc<Index>,
    /// What the CDN and Bunny are asked with.
    pub http: reqwest::Client,
    /// grain's own CDN, whose URLs are warmed and purged.
    pub cdn: Cdn,
    /// How many requests warm it at once; none warms nothing.
    pub at_once: usize,
    /// Bunny's API, if purges go to it; none purges nothing.
    pub purge: Option<Purge>,
    pub timing: Timing,
}

impl Edge {
    /// Starts keeping the CDN as the index says, on the runtime this is
    /// called on; whether it was not kept already.
    pub fn start(self) -> bool {
        let (to, from) = mpsc::channel(QUEUED);
        if !self.index.edge_to(to) {
            return false;
        }
        tokio::spawn(Arc::new(self).run(from));
        true
    }

    /// Takes each change the index tells of, until its sender is gone.
    async fn run(self: Arc<Self>, mut from: mpsc::Receiver<Change>) {
        let turns = Arc::new(Semaphore::new(self.at_once));
        let purging = Arc::new(Mutex::new(()));
        while let Some(change) = from.recv().await {
            match change {
                Change::Warm(uri) if self.at_once > 0 => self.warm(&uri, &turns),
                Change::Warm(_) => {}
                Change::Purge(images) => {
                    if let Some(purge) = self.purge.clone() {
                        let (edge, purging) = (self.clone(), purging.clone());
                        tokio::spawn(async move {
                            let _turn = purging.lock().await;
                            edge.purge(&purge, &images).await;
                        });
                    }
                }
            }
        }
    }

    /// Warms the image of the record at `uri`, which the index says is
    /// one with an image, each URL in turn of `turns`, for each of its
    /// types one after another.
    fn warm(self: &Arc<Self>, uri: &str, turns: &Arc<Semaphore>) {
        let collection = record_uri(uri).map_or("", |(_, c, _)| c);
        let images = match self.index.shown_images(uri) {
            Ok(images) => images,
            Err(e) => {
                tracing::warn!(%uri, error = %e, "cdn: reading what to warm");
                return;
            }
        };
        for Image { did, cid } in images {
            for preset in shown_at(collection) {
                let url = self.cdn.at(&did, &cid, preset);
                let (edge, turns) = (self.clone(), turns.clone());
                tokio::spawn(async move {
                    let _turn = turns.acquire().await.expect("never closed");
                    for accept in accepts(preset) {
                        if let Err(e) = edge.fetch(&url, accept).await {
                            tracing::warn!(%url, accept, error = %e, "cdn: warming");
                        }
                    }
                });
            }
        }
    }

    /// Asks the CDN for `url` as a client taking `accept` does, reading
    /// the answer whole so that the CDN has all of it to keep.
    async fn fetch(&self, url: &str, accept: &str) -> anyhow::Result<()> {
        let mut res = self.http.get(url).header(ACCEPT, accept).send().await?;
        let status = res.status();
        while res.chunk().await?.is_some() {}
        anyhow::ensure!(status.is_success(), "answered {status}");
        Ok(())
    }

    /// Purges every URL of `images` from Bunny, one after another.
    async fn purge(&self, purge: &Purge, images: &[Image]) {
        for Image { did, cid } in images {
            for preset in cdn::PRESETS {
                for url in self.cdn.cached_at(did, cid, preset) {
                    if let Err(e) = self.purge_one(purge, &url).await {
                        tracing::warn!(%url, error = %e, "cdn: purging, dropped");
                    }
                }
            }
        }
    }

    /// Purges `url` from Bunny, trying again while it fails, until
    /// [`Timing::attempts`].
    async fn purge_one(&self, purge: &Purge, url: &str) -> anyhow::Result<()> {
        let endpoint = format!("{}/purge", purge.api);
        let mut tried = 0;
        loop {
            tried += 1;
            let sent = self
                .http
                .post(&endpoint)
                .query(&[("url", url)])
                .header("AccessKey", &purge.key)
                .send()
                .await;
            let (wait, why) = match sent {
                Ok(res) if res.status().is_success() => return Ok(()),
                Ok(res) if again(res.status()) => {
                    let after = res.headers().get(RETRY_AFTER);
                    let after = after.and_then(|v| v.to_str().ok()?.parse().ok());
                    let wait = after.map_or(self.timing.retry, Duration::from_secs);
                    (wait, format!("answered {}", res.status()))
                }
                Ok(res) => anyhow::bail!("answered {}", res.status()),
                Err(e) => (self.timing.retry, e.to_string()),
            };
            if tried >= self.timing.attempts {
                anyhow::bail!("{why}, {tried} times");
            }
            tokio::time::sleep(wait).await;
        }
    }
}

/// Whether a purge Bunny answered with `status` may go if tried again:
/// one it took too many of at once, or failed itself.
fn again(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_keeper_ends_when_its_sender_is_gone() {
        let edge = Edge {
            index: Arc::new(Index::memory().unwrap()),
            http: reqwest::Client::new(),
            cdn: Cdn::new(Some("https://cdn.grain.social/"), Some("00"), Some("00")).unwrap(),
            at_once: 0,
            purge: None,
            timing: Timing::default(),
        };
        let (to, from) = mpsc::channel(1);
        to.send(Change::Warm("at://did:plc:alice/x/y".into()))
            .await
            .unwrap();
        drop(to);
        Arc::new(edge).run(from).await;
    }
}
