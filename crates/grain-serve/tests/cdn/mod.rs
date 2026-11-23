//! A CDN and a Bunny API of the test's own, for grain's CDN keeper
//! ([`grain_serve::edge`]) to warm and purge: the CDN answers every image
//! but [`FAILING`]'s, with an error, and [`HANGING`]'s, never; Bunny takes
//! purges with [`KEY`], refuses the first as too many at once, and fails
//! every purge of [`BROKEN`]'s.
#![allow(dead_code)]

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use grain_serve::cdn::{
    AVATAR, AVATAR_OG, AVATAR_THUMBNAIL, Cdn, FULLSIZE, FULLSIZE_OG, LARGE, SMALL, THUMBNAIL,
    THUMBNAIL_OG,
};
use grain_serve::edge::{Edge, Purge, Timing};
use grain_serve::index::Index;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The key the stand-in Bunny takes.
pub const KEY: &str = "bunny-key";
/// Blobs the stand-ins treat as said above: real CIDs, as the index takes
/// a blob only with one.
pub const FAILING: &str = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";
pub const HANGING: &str = "bafkreiehxpuhtr5f6v4eu4byjo2j7kkrhjvd7psmfu4imnpdzb3bdqb7vy";
pub const BROKEN: &str = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";

/// The presets a photo's image is warmed at, a story's, and an avatar.
pub const PHOTO: &[&str] = &[SMALL, THUMBNAIL, LARGE, FULLSIZE, THUMBNAIL_OG, FULLSIZE_OG];
pub const STORY: &[&str] = &[THUMBNAIL, LARGE, FULLSIZE_OG];
pub const AVATARS: &[&str] = &[AVATAR_THUMBNAIL, AVATAR, AVATAR_OG];

/// A request the CDN answered, or failed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Asked {
    pub preset: String,
    pub did: String,
    pub cid: String,
    pub accept: String,
}

#[derive(Default)]
struct Seen {
    asked: Mutex<Vec<Asked>>,
    /// The URLs Bunny purged.
    purged: Mutex<Vec<String>>,
    /// How many purges Bunny was asked for.
    purges: AtomicUsize,
}

/// The stand-ins, and grain's CDN at the stand-in.
pub struct Stand {
    pub cdn: Cdn,
    pub bunny: String,
    seen: Arc<Seen>,
}

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

async fn image(
    State(seen): State<Arc<Seen>>,
    Path((_, preset, did, cid)): Path<(String, String, String, String)>,
    headers: HeaderMap,
) -> Result<([(header::HeaderName, &'static str); 1], &'static [u8]), StatusCode> {
    let accept = headers.get(header::ACCEPT).map(|v| v.to_str().unwrap());
    // A browser's URL ends in `.jpg`, which the origin strips; a twin's
    // ends bare. One not so is kept as asked, matching no blob.
    let cid = match cid.strip_suffix(".jpg") {
        Some(bare) if !preset.ends_with("_og") => bare.to_string(),
        _ if preset.ends_with("_og") => cid,
        _ => format!("{cid} (not named .jpg)"),
    };
    let asked = Asked {
        preset,
        did,
        cid: cid.clone(),
        accept: accept.unwrap_or_default().to_string(),
    };
    seen.asked.lock().unwrap().push(asked);
    match cid.as_str() {
        FAILING => Err(StatusCode::BAD_GATEWAY),
        HANGING => {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            Err(StatusCode::GATEWAY_TIMEOUT)
        }
        _ => Ok((
            [(header::CONTENT_TYPE, "image/jpeg")],
            b"\xFF\xD8\xFF".as_slice(),
        )),
    }
}

async fn purge(
    State(seen): State<Arc<Seen>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> (StatusCode, [(header::HeaderName, &'static str); 1]) {
    let after = [(header::RETRY_AFTER, "0")];
    if headers.get("AccessKey").and_then(|v| v.to_str().ok()) != Some(KEY) {
        return (StatusCode::UNAUTHORIZED, after);
    }
    let url = query["url"].clone();
    if seen.purges.fetch_add(1, Ordering::SeqCst) == 0 {
        return (StatusCode::TOO_MANY_REQUESTS, after);
    }
    if url.contains(BROKEN) {
        return (StatusCode::INTERNAL_SERVER_ERROR, after);
    }
    seen.purged.lock().unwrap().push(url);
    (StatusCode::OK, after)
}

/// The stand-ins, serving.
pub async fn stand() -> Stand {
    let seen = Arc::new(Seen::default());
    let cdn = axum::Router::new()
        .route(
            "/{sig}/{preset}/plain/{did}/{cid}",
            axum::routing::get(image),
        )
        .with_state(seen.clone());
    let cdn = serve(cdn).await;
    let bunny = axum::Router::new()
        .route("/purge", axum::routing::post(purge))
        .with_state(seen.clone());
    let bunny = serve(bunny).await;
    Stand {
        cdn: Cdn::new(Some(&cdn), Some("00"), Some("00")).unwrap(),
        bunny,
        seen,
    }
}

/// Tries purges three times, waiting little.
pub const FAST: Timing = Timing {
    retry: Duration::from_millis(10),
    attempts: 3,
};

impl Stand {
    /// Purging by the stand-in Bunny with `key`.
    pub fn purging(&self, key: &str) -> Purge {
        Purge {
            api: self.bunny.clone(),
            key: key.into(),
        }
    }

    /// Starts keeping the stand-in CDN as `index` says, `at_once`
    /// requests warming it at a time, purging it by the stand-in Bunny.
    pub fn keep(&self, index: &Arc<Index>, at_once: usize) {
        let edge = Edge {
            index: index.clone(),
            http: reqwest::Client::new(),
            cdn: self.cdn.clone(),
            at_once,
            purge: Some(self.purging(KEY)),
            timing: FAST,
        };
        assert!(edge.start());
    }

    /// What the CDN was asked, in order.
    pub fn asked(&self) -> Vec<Asked> {
        let mut asked = self.seen.asked.lock().unwrap().clone();
        asked.sort();
        asked
    }

    /// What the CDN was asked, as it was asked.
    pub fn asked_in_turn(&self) -> Vec<Asked> {
        self.seen.asked.lock().unwrap().clone()
    }

    /// The URLs Bunny purged, in order.
    pub fn purged(&self) -> Vec<String> {
        let mut purged = self.seen.purged.lock().unwrap().clone();
        purged.sort();
        purged
    }

    /// What the CDN is asked for `cid` of `did`'s, warmed at `presets`:
    /// as AVIF and as JPEG, but an OpenGraph twin only as JPEG.
    pub fn warmed(did: &str, cid: &str, presets: &[&str]) -> Vec<Asked> {
        let mut asked: Vec<Asked> = presets
            .iter()
            .flat_map(|preset| {
                let accepts: &[&str] = match preset.ends_with("_og") {
                    true => &["image/jpeg"],
                    false => &["image/avif", "image/jpeg"],
                };
                accepts.iter().map(move |accept| Asked {
                    preset: preset.to_string(),
                    did: did.into(),
                    cid: cid.into(),
                    accept: accept.to_string(),
                })
            })
            .collect();
        asked.sort();
        asked
    }

    /// The URLs a purge of `cid` of `did`'s goes to, at every preset: a
    /// browser's both as `.jpg` and bare, as it was signed before.
    pub fn urls(&self, did: &str, cid: &str) -> Vec<String> {
        let mut urls = Vec::new();
        for preset in grain_serve::cdn::PRESETS {
            let url = self.cdn.at(did, cid, preset);
            if let Some(bare) = url.strip_suffix(".jpg") {
                urls.push(bare.to_string());
            }
            urls.push(url);
        }
        urls.sort();
        urls
    }

    /// Waits until `f` holds of the stand-ins, for at most ten seconds.
    pub async fn until(&self, f: impl Fn(&Stand) -> bool) {
        for _ in 0..400 {
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!(
            "never held: asked {:?}, purged {:?}",
            self.asked(),
            self.purged()
        );
    }
}
