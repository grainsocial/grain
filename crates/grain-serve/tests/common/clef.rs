//! A Clef of the test's own, which keeps every request it is sent and
//! answers each with the next reply it was given, or else with the scores
//! it was set to give, after the wait it was set to take, or with a 503
//! while it is down, or a 400 to a request asking the question it was
//! set to refuse; and a CDN that serves every image as a large red PNG
//! but [`MISSING`]'s, which it has not, keeping what it was asked for.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use grain_serve::cdn::Cdn;
use grain_serve::classify::clef::Config;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The token the fake Clef is asked with.
pub const TOKEN: &str = "workers-ai-token";
/// A blob the CDN has not: a real CID, as the index takes a blob only
/// with one.
pub const MISSING: &str = "bafkreih7uy2yhx5gobvypuuexbvq22j2cypeqqfk2lc46225e7b3syq7pu";

/// What the fake Clef was sent, and what it answers.
#[derive(Default)]
pub struct Fake {
    /// Each request: its `authorization` header and its body.
    asked: Mutex<Vec<(String, Value)>>,
    /// Replies to give first, in order: a status, a `retry-after`, a body.
    replies: Mutex<VecDeque<(u16, Option<&'static str>, Value)>>,
    /// The score every question is answered with once `replies` is empty,
    /// but those `each` names.
    score: Mutex<f64>,
    each: Mutex<HashMap<String, f64>>,
    /// How long it waits before it answers.
    slow: Mutex<Duration>,
    /// Whether it answers every request 503.
    down: AtomicBool,
    /// The question a request asking it is refused for, outright.
    refusing: Mutex<Option<String>>,
}

impl Fake {
    pub fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }

    pub fn reply(&self, status: u16, after: Option<&'static str>, body: Value) {
        self.replies
            .lock()
            .unwrap()
            .push_back((status, after, body));
    }

    /// Answers every question `score`, and none apart.
    pub fn scores(&self, score: f64) {
        *self.score.lock().unwrap() = score;
        self.each.lock().unwrap().clear();
    }

    /// Answers `question` `score`, apart from the rest.
    pub fn score(&self, question: &str, score: f64) {
        self.each.lock().unwrap().insert(question.into(), score);
    }

    pub fn slow(&self, wait: Duration) {
        *self.slow.lock().unwrap() = wait;
    }

    pub fn down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// Refuses, 400, every request asking `question`; none with `None`.
    pub fn refuse(&self, question: Option<&str>) {
        *self.refusing.lock().unwrap() = question.map(Into::into);
    }
}

async fn answer(
    State(fake): State<Arc<Fake>>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let body: Value = serde_json::from_str(&body).unwrap();
    let auth = headers[header::AUTHORIZATION].to_str().unwrap().to_string();
    fake.asked.lock().unwrap().push((auth, body.clone()));
    let wait = *fake.slow.lock().unwrap();
    tokio::time::sleep(wait).await;
    if fake.down.load(Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({}))).into_response();
    }
    let refusing = fake.refusing.lock().unwrap().clone();
    if refusing.is_some_and(|q| body["questions"].get(&q).is_some()) {
        let refused = json!({"errors": [{"message": "refused"}]});
        return (StatusCode::BAD_REQUEST, axum::Json(refused)).into_response();
    }
    if let Some((status, after, reply)) = fake.replies.lock().unwrap().pop_front() {
        let mut res = (StatusCode::from_u16(status).unwrap(), axum::Json(reply)).into_response();
        if let Some(after) = after {
            res.headers_mut()
                .insert("retry-after", after.parse().unwrap());
        }
        return res;
    }
    let score = *fake.score.lock().unwrap();
    let each = fake.each.lock().unwrap().clone();
    let answers: serde_json::Map<String, Value> = body["questions"]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| {
            let score = each.get(k).copied().unwrap_or(score);
            (k.clone(), json!({"type": "noul", "noul": score}))
        })
        .collect();
    let result = json!({"answers": answers, "model": "clef-test", "usage": {"input_tokens": 12}});
    axum::Json(json!({"result": result, "success": true, "errors": []})).into_response()
}

/// A PNG `w` by `h`, all red.
pub fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(w, h, image::Rgb([255, 0, 0]));
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// `app` serving on a free port until the test's runtime ends: its URL.
pub async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

/// A fake Clef, serving: it, and how to ask it.
pub async fn clef() -> (Arc<Fake>, Config) {
    let fake = Arc::new(Fake::default());
    let url = serve(
        axum::Router::new()
            .route("/clef", axum::routing::post(answer))
            .with_state(fake.clone()),
    )
    .await;
    let config = Config {
        url: format!("{url}/clef"),
        model: "clef".into(),
        token: TOKEN.into(),
    };
    (fake, config)
}

/// The images a CDN was asked for, by preset and CID.
pub type Drawn = Arc<Mutex<Vec<(String, String)>>>;

/// A CDN, serving: it, and what it was asked for.
pub async fn cdn() -> (Cdn, Drawn) {
    let drawn: Drawn = Arc::default();
    let seen = drawn.clone();
    let cdn = axum::Router::new().route(
        "/{sig}/{preset}/plain/{did}/{cid}",
        axum::routing::get(
            move |Path((_, preset, _, cid)): Path<(String, String, String, String)>| async move {
                seen.lock().unwrap().push((preset, cid.clone()));
                match cid.as_str() {
                    MISSING => Err(StatusCode::NOT_FOUND),
                    _ => Ok(([(header::CONTENT_TYPE, "image/png")], png(1000, 750))),
                }
            },
        ),
    );
    let url = serve(cdn).await;
    let cdn = Cdn::new(Some(&url), Some("00"), Some("00")).unwrap();
    (cdn, drawn)
}
