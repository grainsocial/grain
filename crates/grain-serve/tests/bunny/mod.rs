//! A Bunny Stream of the test's own, on loopback, for the keeper of
//! stories' clips ([`grain_serve::video`]) to give clips to: its library
//! [`LIBRARY`], taking calls with [`KEY`], makes a video for each
//! `POST /library/<id>/videos`, keeps the bytes each `PUT` uploads,
//! deletes on `DELETE`, and says of any video, asked, that it has 360p
//! and 720p, with MP4s, and is twelve seconds long. As Bunny may, it is
//! busy the first time it is asked to make a video (503), and it refuses
//! what the tests mark: a video titled for a story keyed
//! [`REFUSED_MAKE`], an upload holding [`REFUSED_UPLOAD`]; and it says it
//! made no MP4 of a video whose GUID ends [`NO_MP4`], and knows none
//! ending [`UNKNOWN`], deleting none such (404). It fails as many deletes
//! as a test says ([`Stand::fail_deletes`]), as Bunny failing (500). And
//! Bunny's webhook, as it would call grain-serve: a body ([`said`]) and
//! its headers, signed ([`headers`]).
#![allow(dead_code)]

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use grain_serve::video::Library;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The library's ID, and the keys it takes and signs with.
pub const LIBRARY: &str = "4242";
pub const KEY: &str = "stream-key";
pub const TOKEN_KEY: &str = "token-key";
pub const SECRET: &str = "read-only-key";
/// The library's CDN, which no test asks.
pub const CDN: &str = "https://vz-test.b-cdn.net";
/// What the stand-in refuses: making a video for a story of this key,
/// and an upload of a clip holding these bytes.
pub const REFUSED_MAKE: &str = "refused-make";
pub const REFUSED_UPLOAD: &[u8] = b"REFUSE-THIS-UPLOAD";
/// The ends of GUIDs of videos it made no MP4 of, and knows nothing of.
pub const NO_MP4: &str = "beee";
pub const UNKNOWN: &str = "0404";

#[derive(Default)]
struct Seen {
    /// Each video made, its GUID and title, in order.
    made: Mutex<Vec<(String, String)>>,
    /// What was uploaded as each.
    uploaded: Mutex<HashMap<String, Vec<u8>>>,
    /// The GUIDs deleted, in order.
    deleted: Mutex<Vec<String>>,
    /// The GUIDs it was asked to delete, each time, failed or not.
    asked_to_delete: Mutex<Vec<String>>,
    /// How many deletes more it fails.
    failing: AtomicUsize,
    /// How many times it was asked to make a video.
    asked: AtomicUsize,
}

/// The stand-in, serving.
pub struct Stand {
    pub api: String,
    seen: Arc<Seen>,
}

fn keyed(headers: &HeaderMap, library: &str) -> Result<(), StatusCode> {
    if headers.get("AccessKey").and_then(|v| v.to_str().ok()) != Some(KEY) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    match library == LIBRARY {
        true => Ok(()),
        false => Err(StatusCode::NOT_FOUND),
    }
}

async fn make(
    State(seen): State<Arc<Seen>>,
    Path(library): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    keyed(&headers, &library)?;
    if seen.asked.fetch_add(1, Ordering::SeqCst) == 0 {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let title = body["title"].as_str().unwrap_or_default().to_string();
    if title.ends_with(&format!("/{REFUSED_MAKE}")) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut made = seen.made.lock().unwrap();
    let guid = format!("00000000-0000-4000-8000-{:012x}", made.len() + 1);
    made.push((guid.clone(), title));
    Ok(Json(
        json!({"guid": guid, "videoLibraryId": 4242, "status": 0}),
    ))
}

async fn upload(
    State(seen): State<Arc<Seen>>,
    Path((library, guid)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    keyed(&headers, &library)?;
    let made = seen.made.lock().unwrap().iter().any(|(g, _)| *g == guid);
    if !made {
        return Err(StatusCode::NOT_FOUND);
    }
    if body
        .windows(REFUSED_UPLOAD.len())
        .any(|w| w == REFUSED_UPLOAD)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    seen.uploaded.lock().unwrap().insert(guid, body.to_vec());
    Ok(Json(json!({"success": true, "statusCode": 200})))
}

async fn delete(
    State(seen): State<Arc<Seen>>,
    Path((library, guid)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    keyed(&headers, &library)?;
    seen.asked_to_delete.lock().unwrap().push(guid.clone());
    let failing = seen.failing.load(Ordering::SeqCst);
    if failing > 0 {
        seen.failing.store(failing - 1, Ordering::SeqCst);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    if guid.ends_with(UNKNOWN) {
        return Err(StatusCode::NOT_FOUND);
    }
    seen.deleted.lock().unwrap().push(guid);
    Ok(Json(json!({"success": true, "statusCode": 200})))
}

async fn video(
    Path((library, guid)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    keyed(&headers, &library)?;
    if guid.ends_with(UNKNOWN) {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(json!({
        "guid": guid,
        "status": 3,
        "length": 12,
        "availableResolutions": "360p,720p",
        "hasMP4Fallback": !guid.ends_with(NO_MP4),
    })))
}

/// The stand-in, serving.
pub async fn stand() -> Stand {
    let seen = Arc::new(Seen::default());
    let app = axum::Router::new()
        .route("/library/{library}/videos", axum::routing::post(make))
        .route(
            "/library/{library}/videos/{guid}",
            axum::routing::put(upload).delete(delete).get(video),
        )
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    Stand { api, seen }
}

/// Calls Bunny failed tried three times, waiting little.
pub const FAST: grain_serve::edge::Timing = grain_serve::edge::Timing {
    retry: Duration::from_millis(10),
    attempts: 3,
};

impl Stand {
    /// The library, at the stand-in.
    pub fn library(&self) -> Library {
        Library {
            api: self.api.clone(),
            id: LIBRARY.into(),
            key: KEY.into(),
            cdn: CDN.into(),
            token_key: TOKEN_KEY.into(),
            webhook_secret: SECRET.into(),
        }
    }

    /// Each video made, its GUID and title, in order.
    pub fn made(&self) -> Vec<(String, String)> {
        self.seen.made.lock().unwrap().clone()
    }

    /// How many times it was asked to make a video, refused or not.
    pub fn asked(&self) -> usize {
        self.seen.asked.load(Ordering::SeqCst)
    }

    /// What was uploaded as the video `guid`.
    pub fn uploaded(&self, guid: &str) -> Option<Vec<u8>> {
        self.seen.uploaded.lock().unwrap().get(guid).cloned()
    }

    /// The GUIDs deleted, sorted.
    pub fn deleted(&self) -> Vec<String> {
        let mut deleted = self.seen.deleted.lock().unwrap().clone();
        deleted.sort();
        deleted
    }

    /// Fails the next `n` deletes it is asked, as Bunny failing (500).
    pub fn fail_deletes(&self, n: usize) {
        self.seen.failing.store(n, Ordering::SeqCst);
    }

    /// How many times it was asked to delete the video `guid`, failed or
    /// not.
    pub fn asked_to_delete(&self, guid: &str) -> usize {
        let asked = self.seen.asked_to_delete.lock().unwrap();
        asked.iter().filter(|g| *g == guid).count()
    }

    /// Waits until `f` holds of the stand-in, for at most fifteen seconds.
    pub async fn until(&self, what: &str, f: impl Fn(&Stand) -> bool) {
        for _ in 0..600 {
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!(
            "{what}: never held: made {:?}, deleted {:?}",
            self.made(),
            self.deleted()
        );
    }
}

/// What Bunny's webhook says of the video `guid`: its status, as of `at`.
pub fn said(guid: &str, status: i64, at: &str) -> Vec<u8> {
    let body = json!({
        "IsLiveStreamWebhook": false,
        "VideoLibraryId": 4242,
        "VideoGuid": guid,
        "Status": status,
        "EventId": format!("{guid}-{status}-{at}"),
        "Timestamp": at,
    });
    body.to_string().into_bytes()
}

/// The headers Bunny sends `body` with, signed with `secret`.
pub fn headers(body: &[u8], secret: &str) -> Vec<(&'static str, String)> {
    vec![
        ("content-type", "application/json".into()),
        ("X-BunnyStream-Signature-Version", "v1".into()),
        ("X-BunnyStream-Signature-Algorithm", "hmac-sha256".into()),
        (
            "X-BunnyStream-Signature",
            grain_serve::video::signature(secret, body),
        ),
    ]
}

/// What grain-serve answers Bunny's webhook calling it with `body`, signed
/// with `secret`.
pub async fn call(served: &crate::common::Served, body: &[u8], secret: &str) -> u16 {
    let headers = headers(body, secret);
    let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, _) = served
        .post_bytes(grain_serve::video::WEBHOOK, &headers, body.to_vec())
        .await;
    status
}

/// Has every check of a clip ([`grain_serve::clip::CHECKS`]) pass the
/// clip `record`, a story, names, if it names one, as the checks would
/// once they read its frames: for the tests of what is done with a clip
/// once it may be served, whose clips are no video ffmpeg would read
/// (`tests/csam` checks real ones).
pub fn checked(index: &grain_serve::index::Index, record: &Value) {
    let Some(cid) = record["video"]["file"]["ref"]["$link"].as_str() else {
        return;
    };
    let now = grain::keys::now_iso();
    for check in grain_serve::clip::CHECKS {
        index.clip_passed(cid, check, &now).unwrap();
    }
}
