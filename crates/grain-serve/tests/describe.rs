//! Alt text written for a photo an account is adding
//! (`social.grain.unspecced.describePhoto`), as HUD's composer asks with a
//! service token from the account's PDS, the reference PDS: by a model of
//! the test's own, which keeps what it is sent and answers each request
//! with the next reply it was given, or else with alt text. Every answer
//! goes through `common`, so `harness/answers.mjs` holds it to its lexicon.

use crate::{common, net};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use grain::env::Ctx;
use grain::session::{self, Session};
use grain_serve::App;
use grain_serve::describe::{Config, DESCRIBE, Describer};
use grain_serve::index::Index;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const AUD: &str = "did:web:grain.test";
const PATH: &str = "/xrpc/social.grain.unspecced.describePhoto";
const TOKEN: &str = "workers-ai-token";
const MODEL: &str = "@cf/google/gemma-4-26b-a4b-it";

/// A model of the test's own: what it was sent, and what it answers.
#[derive(Default)]
struct Model {
    /// Each request: its `authorization` header and its body.
    asked: Mutex<Vec<(String, Value)>>,
    /// Replies to give first, in order: a status, a body as it is, and how
    /// long it waits before it answers.
    replies: Mutex<VecDeque<(u16, String, Duration)>>,
}

impl Model {
    fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }

    fn reply(&self, status: u16, body: impl Into<String>) {
        self.reply_late(status, body, Duration::ZERO);
    }

    fn reply_late(&self, status: u16, body: impl Into<String>, wait: Duration) {
        self.replies
            .lock()
            .unwrap()
            .push_back((status, body.into(), wait));
    }
}

/// A chat completion answering `text`, as Workers AI's OpenAI-compatible
/// endpoint answers one.
fn completion(text: &str) -> String {
    json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": text },
                      "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 812, "completion_tokens": 24 }
    })
    .to_string()
}

async fn answer(
    State(model): State<Arc<Model>>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let auth = headers[header::AUTHORIZATION].to_str().unwrap().to_string();
    let body: Value = serde_json::from_str(&body).unwrap();
    model.asked.lock().unwrap().push((auth, body));
    let next = model.replies.lock().unwrap().pop_front();
    let fine = (200, completion("A heron in the shallows."), Duration::ZERO);
    let (status, reply, wait) = next.unwrap_or(fine);
    tokio::time::sleep(wait).await;
    let json = [(header::CONTENT_TYPE, "application/json")];
    (StatusCode::from_u16(status).unwrap(), json, reply).into_response()
}

struct World {
    ctx: Ctx,
    /// An account adding photos, on the reference PDS.
    me: Session,
    /// Another.
    someone: Session,
    index: Arc<Index>,
    model: Arc<Model>,
    served: common::Served,
    _dir: tempfile::TempDir,
}

/// grain-serve asking a model of the test's own, each account asking it
/// `per_hour` times an hour; or, with `url`, a model there.
async fn world(per_hour: usize, url: Option<String>) -> World {
    world_with(url, move |d| d.per_hour = per_hour).await
}

/// grain-serve asking a model of the test's own, or the one at `url`, as
/// `tune` sets it.
async fn world_with(url: Option<String>, tune: impl FnOnce(&mut Describer)) -> World {
    let dir = tempfile::tempdir().unwrap();
    let ctx = net::ctx(dir.path(), &[]);
    let index = Arc::new(Index::memory().unwrap());
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let account = net::account().await;
        let me = session::create(&ctx, &account.did, &account.password);
        sessions.push(me.await.unwrap());
    }
    let (me, someone) = (sessions.remove(0), sessions.remove(0));
    let model = Arc::new(Model::default());
    let served_model = axum::Router::new()
        .route("/v1/chat/completions", axum::routing::post(answer))
        .with_state(model.clone());
    let at = common::clef::serve(served_model).await;
    let mut describer = Describer::new(Config {
        url: url.unwrap_or(format!("{at}/v1/chat/completions")),
        model: MODEL.into(),
        token: TOKEN.into(),
    });
    tune(&mut describer);
    let mut app = App::bare(net::ctx(&dir.path().join("serve"), &[]));
    app.index = Some(index.clone());
    app.did = Some(AUD.into());
    app.describe = Some(Arc::new(describer));
    let served = common::served_app(app).await;
    World {
        ctx,
        me,
        someone,
        index,
        model,
        served,
        _dir: dir,
    }
}

/// A small JPEG, as HUD's composer sends one.
fn jpeg() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(64, 48, image::Rgb([40, 90, 160]));
    image.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

impl World {
    /// `input` sent as `who`, with a service token for the method.
    async fn describe(&self, who: &Session, input: &Value) -> (u16, Value) {
        let token = who.service_token(&self.ctx, AUD, DESCRIBE, None);
        let token = token.await.unwrap();
        self.served.post_as(PATH, &token, input).await
    }
}

/// The photo goes to the model with the account's language, inline, as
/// Workers AI takes an image, its token the bearer; what the model writes
/// comes back as alt text, a label and quotes round it taken off.
#[tokio::test]
async fn a_photo_is_described_by_the_model() {
    let w = world(60, None).await;
    let photo = jpeg();
    w.model.reply(
        200,
        completion("Alt text: \"Ein Graureiher  steht im flachen Wasser.\""),
    );
    let input = json!({ "image": { "$bytes": STANDARD_NO_PAD.encode(&photo) }, "lang": "de" });
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(
        out,
        json!({ "alt": "Ein Graureiher steht im flachen Wasser." })
    );
    let asked = w.model.asked();
    assert_eq!(asked.len(), 1);
    let (auth, body) = &asked[0];
    assert_eq!(auth, &format!("Bearer {TOKEN}"));
    assert_eq!(body["model"], MODEL);
    let system = body["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("BCP 47 tag is de"), "{system}");
    let url = body["messages"][1]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap();
    let sent = url.strip_prefix("data:image/jpeg;base64,").unwrap();
    assert_eq!(STANDARD.decode(sent).unwrap(), photo);
    // Padded base64, and no language: English.
    let input = json!({ "image": { "$bytes": STANDARD.encode(&photo) } });
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!(
        (status, out),
        (200, json!({ "alt": "A heron in the shallows." }))
    );
    let system = w.model.asked()[1].1["messages"][0]["content"].clone();
    assert!(system.as_str().unwrap().contains("BCP 47 tag is en"));
}

/// What is not a photo, or too large to be one, is refused, and the model
/// is not asked; nor for no one, nor where the server has no model.
#[tokio::test]
async fn only_an_accounts_photo_is_described() {
    let w = world(60, None).await;
    let bytes = |b: &[u8]| json!({ "image": { "$bytes": STANDARD.encode(b) } });
    let mut large = vec![0xFF, 0xD8, 0xFF];
    large.resize(1_000_001, 0);
    for (input, said) in [
        (json!({ "lang": "en" }), "the input is not {image, lang?}"),
        (
            json!({ "image": { "$bytes": "not base64!" } }),
            "image is not base64",
        ),
        (bytes(&large), "image is larger than 1000000 bytes"),
        (
            bytes(b"GIF89a\x01\0\x01\0"),
            "image is no JPEG, PNG or WebP",
        ),
    ] {
        let (status, out) = w.describe(&w.me, &input).await;
        assert_eq!(
            (status, &out["error"]),
            (400, &json!("InvalidRequest")),
            "{out}"
        );
        assert!(out["message"].as_str().unwrap().starts_with(said), "{out}");
    }
    let (status, out) = w.served.post(PATH, &bytes(&jpeg())).await;
    assert_eq!(
        (status, &out["error"]),
        (401, &json!("AuthenticationRequired"))
    );
    assert!(w.model.asked().is_empty());
    // A server with no model describes nothing.
    let none = common::served().await;
    let (status, out) = none.post(PATH, &bytes(&jpeg())).await;
    assert_eq!(
        (status, &out["error"]),
        (501, &json!("MethodNotImplemented"))
    );
}

/// An account taken down is not described, as nothing of it is shown to
/// a model; and an account asks so often an hour, each apart.
#[tokio::test]
async fn an_account_asks_within_its_bounds() {
    let w = world(1, None).await;
    let input = json!({ "image": { "$bytes": STANDARD.encode(jpeg()) } });
    let (status, _) = w.describe(&w.me, &input).await;
    assert_eq!(status, 200);
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!((status, &out["error"]), (429, &json!("RateLimitExceeded")));
    assert!(out["message"].as_str().unwrap().contains("write your own"));
    let (status, _) = w.describe(&w.someone, &input).await;
    assert_eq!(status, 200);
    w.index.take_down(&w.someone.did).unwrap();
    let (status, out) = w.describe(&w.someone, &input).await;
    assert_eq!((status, &out["error"]), (403, &json!("NotDescribed")));
    assert_eq!(w.model.asked().len(), 2);
}

/// The model failing, or answering nothing to use, is said in words for
/// the person: one busy or down is asked once more, one that refuses is
/// not.
#[tokio::test]
async fn the_model_failing_is_said() {
    let w = world(60, None).await;
    let input = json!({ "image": { "$bytes": STANDARD.encode(jpeg()) } });
    let failed = |out: &Value| {
        assert_eq!(out["error"], "UpstreamFailure", "{out}");
        assert!(out["message"].as_str().unwrap().contains("write your own"));
    };
    // Busy, then down: asked twice.
    w.model.reply(429, "{}");
    w.model.reply(503, "{}");
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!(status, 502);
    failed(&out);
    assert_eq!(w.model.asked().len(), 2);
    // Busy, then answered.
    w.model.reply(503, "{}");
    let (status, _) = w.describe(&w.me, &input).await;
    assert_eq!((status, w.model.asked().len()), (200, 4));
    // Refused: asked once.
    w.model.reply(400, r#"{"errors":[{"message":"bad"}]}"#);
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!((status, w.model.asked().len()), (502, 5));
    failed(&out);
    // Answered with nothing to use, or with what is no JSON.
    for reply in [completion("  \"\" "), "not json".to_string()] {
        w.model.reply(200, reply);
        let (status, out) = w.describe(&w.me, &input).await;
        assert_eq!(status, 502);
        failed(&out);
    }
    // A model that cannot be reached.
    let gone = world(60, Some("http://127.0.0.1:9/v1/chat/completions".into())).await;
    let (status, out) = gone.describe(&gone.me, &input).await;
    assert_eq!(status, 502);
    failed(&out);
}

/// A describe keeps within its budget, under the wait HUD gives a call: a
/// model slow past its first ask's wait is asked once more in what is left,
/// and answered then or said to have failed; one that leaves too little of
/// the budget is not asked again.
#[tokio::test]
async fn a_describe_keeps_within_its_budget() {
    let input = json!({ "image": { "$bytes": STANDARD.encode(jpeg()) } });
    let ms = Duration::from_millis;
    let w = world_with(None, |d| {
        d.budget = ms(900);
        d.first = ms(400);
    })
    .await;
    // Slow, then answered at once.
    w.model.reply_late(200, completion("Too late."), ms(700));
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!(
        (status, out),
        (200, json!({ "alt": "A heron in the shallows." }))
    );
    assert_eq!(w.model.asked().len(), 2);
    // Slow both times: failed, within the budget.
    w.model.reply_late(200, completion("Too late."), ms(1500));
    w.model.reply_late(200, completion("Too late."), ms(1500));
    let started = std::time::Instant::now();
    let (status, out) = w.describe(&w.me, &input).await;
    assert_eq!((status, &out["error"]), (502, &json!("UpstreamFailure")));
    // Within the budget and a token's fetch, not the 3 s both would take.
    assert!(started.elapsed() < ms(2500), "{:?}", started.elapsed());
    assert_eq!(w.model.asked().len(), 4);
    // A first ask taking nearly all of the budget leaves no room for more.
    let tight = world_with(None, |d| {
        d.budget = ms(450);
        d.first = ms(400);
    })
    .await;
    tight
        .model
        .reply_late(200, completion("Too late."), ms(1000));
    let (status, _) = tight.describe(&tight.me, &input).await;
    assert_eq!((status, tight.model.asked().len()), (502, 1));
}
