//! `social.grain.unspecced.describePhoto`: alt text for a photo an account
//! is adding, written by a vision model, for it to read and change before
//! it posts. It is the procedure of a photos field's `describe` in HUD,
//! which a wand beside each photo's alt text in Grain's New gallery calls.
//!
//! The photo comes in the call (`image`, bytes), as the composer made it
//! small: one uploaded but not yet in a record cannot be read from its PDS.
//! It goes to the model and nowhere else. It is not kept, and not logged.
//!
//! The model is Gemma 4 on Workers AI ([`MODEL`]), asked through Workers
//! AI's OpenAI-compatible chat completions with grain's Workers AI account
//! and token, the ones Clef is asked with ([`crate::classify::clef`]).
//! `--describe-model` names another model, and `--describe-url` another
//! server, as tests do. Without the account and token, the method is not
//! implemented.
//!
//! An account may ask [`PER_HOUR`] times an hour, counted in memory, so a
//! restart forgets the count. An account whose writing may not be shown to
//! a model ([`crate::index::Index::may_classify`]: taken down, or anything
//! of it about the safety of children) is refused, as the classifiers pass
//! it over. What it refuses with says why in words for the person, which
//! HUD's composer shows under the photo.

use crate::App;
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use base64::Engine;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The method.
pub const DESCRIBE: &str = "social.grain.unspecced.describePhoto";

/// The model asked: Gemma 4's 26B mixture of experts, which reads images,
/// on Workers AI.
pub const MODEL: &str = "@cf/google/gemma-4-26b-a4b-it";

/// How many times an account may ask in an hour.
pub const PER_HOUR: usize = 60;

/// The most bytes a photo may be, as the lexicon says.
pub const IMAGE_MAX: usize = 1_000_000;

/// The most characters of alt text answered, as the lexicon's
/// `maxGraphemes` (a character is no more than a grapheme).
pub const ALT_MAX: usize = 1000;

/// How long a describe may take in all, the model asked once more within
/// it: under the 10 seconds HUD gives a call to grain-serve, so the person
/// is told why it failed rather than that grain-serve did not answer.
pub const BUDGET: Duration = Duration::from_secs(9);

/// How long the first ask of the model may take, leaving room in
/// [`BUDGET`] to ask once more. It answers in one to two seconds.
pub const FIRST: Duration = Duration::from_secs(6);

/// How many tokens the model may answer with: alt text of a few sentences
/// is a hundred or so.
const MAX_TOKENS: u64 = 300;

/// What the model is told to write. `{lang}` is the language asked for.
const PROMPT: &str = "You write alt text for photos on Grain, a photo sharing app for photographers. Describe what the photo shows for someone who cannot see it: the subject, what it is doing, the setting, and the light, colour and composition where they matter to the picture. Copy any text that is legible and matters. Write one to three plain sentences, under 300 characters. Do not begin with \"A photo of\", \"An image of\" or the like, do not guess who a person is or what they feel, and add no hashtags, quotes or commentary. Write in the language whose BCP 47 tag is {lang}. Answer with the alt text alone.";

/// base64, standard, its padding there or not, as atproto's `$bytes` may
/// be written.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Where the model is asked, and as whom.
#[derive(Clone, PartialEq)]
pub struct Config {
    /// The chat completions URL: Workers AI's for `CLOUDFLARE_ACCOUNT_ID`,
    /// unless `--describe-url` names another, as tests do.
    pub url: String,
    /// [`MODEL`], unless `--describe-model` names another.
    pub model: String,
    /// `CLOUDFLARE_AI_TOKEN`: a token for Workers AI and nothing else.
    pub token: String,
}

/// Its token is never written out.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("url", &self.url)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// The model as grain-serve's flags and environment name it, `get`
    /// reading each, if the environment names an account and a token, as
    /// Clef's does ([`crate::classify::clef::Config::given`]).
    pub fn given(get: impl Fn(&str) -> Option<String>) -> Option<Config> {
        let set = |name: &str| get(name).filter(|v| !v.is_empty());
        let (account, token) = (set("CLOUDFLARE_ACCOUNT_ID")?, set("CLOUDFLARE_AI_TOKEN")?);
        let model = set("--describe-model").unwrap_or_else(|| MODEL.into());
        let url = set("--describe-url").unwrap_or_else(|| {
            format!(
                "https://api.cloudflare.com/client/v4/accounts/{account}/ai/v1/chat/completions"
            )
        });
        Some(Config { url, model, token })
    }
}

/// The model, and how often each account asked it lately.
#[derive(Debug)]
pub struct Describer {
    pub config: Config,
    /// How many times an account may ask in an hour: [`PER_HOUR`].
    pub per_hour: usize,
    /// How long a describe may take in all: [`BUDGET`].
    pub budget: Duration,
    /// How long its first ask may take: [`FIRST`]. It is asked once more
    /// only with a third of that left of the budget.
    pub first: Duration,
    /// When each account asked in the last hour, by its DID.
    asked: Mutex<HashMap<String, Vec<Instant>>>,
}

impl Describer {
    pub fn new(config: Config) -> Describer {
        Describer {
            config,
            per_hour: PER_HOUR,
            budget: BUDGET,
            first: FIRST,
            asked: Mutex::default(),
        }
    }

    /// Whether `did` may ask at `now`, counted if it may. Those who asked
    /// nothing in the last hour are forgotten once many are kept.
    fn allow(&self, did: &str, now: Instant) -> bool {
        const HOUR: Duration = Duration::from_secs(3600);
        let mut asked = self.asked.lock().unwrap();
        if asked.len() > 10_000 {
            asked.retain(|_, times| times.iter().any(|t| now.duration_since(*t) < HOUR));
        }
        let times = asked.entry(did.to_string()).or_default();
        times.retain(|t| now.duration_since(*t) < HOUR);
        if times.len() >= self.per_hour {
            return false;
        }
        times.push(now);
        true
    }
}

#[derive(Deserialize)]
struct Asked {
    image: Bytes64,
    lang: Option<String>,
}

/// atproto's bytes in JSON: `{"$bytes": base64}`.
#[derive(Deserialize)]
struct Bytes64 {
    #[serde(rename = "$bytes")]
    bytes: String,
}

/// The type of the image `bytes` are, by their first bytes: a JPEG, a PNG
/// or a WebP; else none.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// The model's answer made alt text: what follows any reasoning it wrote
/// out, its whitespace collapsed, quotes round it and a label before it
/// taken off, at most [`ALT_MAX`] characters; none where nothing is left.
pub fn alt_of(said: &str) -> Option<String> {
    let said = said
        .rsplit_once("</think>")
        .map_or(said, |(_, after)| after);
    let words = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut alt = words.as_str();
    for label in ["Alt text:", "Alt-text:", "Alt:"] {
        let head = alt.get(..label.len());
        if head.is_some_and(|h| h.eq_ignore_ascii_case(label)) {
            alt = alt[label.len()..].trim_start();
        }
    }
    let alt = alt
        .trim_matches(|c| matches!(c, '"' | '\u{201C}' | '\u{201D}'))
        .trim();
    let alt: String = alt.chars().take(ALT_MAX).collect();
    (!alt.is_empty()).then_some(alt)
}

/// What the model answered a chat completion with, as text: its first
/// choice's message, a string or parts of text.
fn content_of(answer: &Value) -> String {
    match &answer["choices"][0]["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    }
}

/// The photo couldn't be described: the model failed or said nothing.
fn upstream() -> Failure {
    Failure::new(
        StatusCode::BAD_GATEWAY,
        "UpstreamFailure",
        "The photo couldn't be described just now. Try again, or write your own.",
    )
}

/// Asks `describer`'s model for alt text of `image` (of the type `mime`)
/// in `lang`, within its budget: once, and once more after a 408, 429,
/// 5xx, no answer at all or none in time, where a third of its first ask's
/// wait is left. Each ask is logged with how long it took.
async fn ask(
    http: &reqwest::Client,
    describer: &Describer,
    image: &[u8],
    mime: &str,
    lang: &str,
) -> Result<String, Failure> {
    let config = &describer.config;
    let url = format!("data:{mime};base64,{}", STANDARD.encode(image));
    let body = json!({
        "model": config.model,
        "messages": [
            { "role": "system", "content": PROMPT.replace("{lang}", lang) },
            { "role": "user", "content": [
                { "type": "text", "text": "Write the alt text for this photo." },
                { "type": "image_url", "image_url": { "url": url } }
            ] }
        ],
        "max_tokens": MAX_TOKENS,
        "temperature": 0.2,
        "chat_template_kwargs": { "enable_thinking": false }
    });
    let start = Instant::now();
    for attempt in 0..2 {
        let left = describer.budget.saturating_sub(start.elapsed());
        let wait = match attempt {
            0 => describer.first.min(left),
            _ => left,
        };
        if wait < describer.first / 3 {
            break;
        }
        let asked = Instant::now();
        let sent = http
            .post(&config.url)
            .bearer_auth(&config.token)
            .timeout(wait)
            .json(&body)
            .send()
            .await;
        let ms = || asked.elapsed().as_millis() as u64;
        let res = match sent {
            Ok(res) => res,
            Err(e) => {
                tracing::warn!(error = %e, attempt, ms = ms(), "describing a photo");
                continue;
            }
        };
        let status = res.status().as_u16();
        if !res.status().is_success() {
            let text = res.text().await.unwrap_or_default();
            let text: String = text.chars().take(200).collect();
            tracing::warn!(status, text, attempt, ms = ms(), "describing a photo");
            match status {
                408 | 429 | 500..=599 => continue,
                _ => break,
            }
        }
        let answer: Value = res.json().await.map_err(|_| upstream())?;
        let tokens = answer["usage"]["prompt_tokens"].as_i64().unwrap_or(0);
        let model = config.model.as_str();
        tracing::info!(model, tokens, attempt, ms = ms(), "described a photo");
        return alt_of(&content_of(&answer)).ok_or_else(upstream);
    }
    Err(upstream())
}

/// `social.grain.unspecced.describePhoto`: alt text for the photo the
/// caller sends, as the model writes it.
pub async fn describe_photo(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let Some(describer) = &app.describe else {
        let why = "this server describes no photos";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let did = crate::viewer::writer(&app, &headers, DESCRIBE).await?;
    let asked: Asked = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{image, lang?}}: {e}")))?;
    let image = BASE64
        .decode(&asked.image.bytes)
        .map_err(|_| Failure::invalid("image is not base64"))?;
    if image.len() > IMAGE_MAX {
        return Err(Failure::invalid(format!(
            "image is larger than {IMAGE_MAX} bytes"
        )));
    }
    let mime =
        image_type(&image).ok_or_else(|| Failure::invalid("image is no JPEG, PNG or WebP"))?;
    let lang = asked.lang.filter(|l| atproto::lexicon::is_language(l));
    if let Some(index) = &app.index
        && !index.may_classify(&did)?
    {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "NotDescribed",
            "Photos from this account aren't described.",
        ));
    }
    if !describer.allow(&did, Instant::now()) {
        return Err(Failure::new(
            StatusCode::TOO_MANY_REQUESTS,
            "RateLimitExceeded",
            "That's a lot of alt text for one hour. Try again later, or write your own.",
        ));
    }
    let lang = lang.as_deref().unwrap_or("en");
    let alt = ask(&app.ctx.http, describer, &image, mime, lang).await?;
    Ok(Json(json!({ "alt": alt })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_made_alt_text() {
        assert_eq!(
            alt_of("  \"A heron stands  in\nthe shallows at dawn.\"\n").as_deref(),
            Some("A heron stands in the shallows at dawn.")
        );
        assert_eq!(
            alt_of("<think>a bird, water</think>Alt text: A heron at dawn.").as_deref(),
            Some("A heron at dawn.")
        );
        assert_eq!(
            alt_of("ALT: \u{201C}Fog over a bridge.\u{201D}").as_deref(),
            Some("Fog over a bridge.")
        );
        assert_eq!(
            alt_of(&"é".repeat(ALT_MAX + 5)).map(|a| a.chars().count()),
            Some(ALT_MAX)
        );
        for nothing in ["", "   ", "\"\"", "<think>hm</think>  ", "Alt text:"] {
            assert_eq!(alt_of(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn a_completion_is_read_as_text() {
        let said = |content: Value| {
            content_of(&json!({ "choices": [{ "message": { "content": content } }] }))
        };
        assert_eq!(said(json!("A heron.")), "A heron.");
        assert_eq!(
            said(json!([{ "type": "text", "text": "A " }, { "type": "text", "text": "heron." }])),
            "A heron."
        );
        assert_eq!(said(json!(null)), "");
        assert_eq!(content_of(&json!({})), "");
    }

    #[test]
    fn images_are_told_by_their_first_bytes() {
        assert_eq!(image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"GIF89a"), None);
        assert_eq!(image_type(b""), None);
    }

    #[test]
    fn the_model_is_workers_ai_s_unless_named() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        let given = Config::given(env(&[
            ("CLOUDFLARE_ACCOUNT_ID", "acct"),
            ("CLOUDFLARE_AI_TOKEN", "tok"),
        ]))
        .unwrap();
        assert_eq!(
            given,
            Config {
                url: "https://api.cloudflare.com/client/v4/accounts/acct/ai/v1/chat/completions"
                    .into(),
                model: MODEL.into(),
                token: "tok".into(),
            }
        );
        assert!(!format!("{given:?}").contains("tok\""));
        let named = Config::given(env(&[
            ("CLOUDFLARE_ACCOUNT_ID", "acct"),
            ("CLOUDFLARE_AI_TOKEN", "tok"),
            (
                "--describe-model",
                "@cf/meta/llama-4-scout-17b-16e-instruct",
            ),
            ("--describe-url", "http://127.0.0.1:9/v1/chat/completions"),
        ]))
        .unwrap();
        assert_eq!(named.model, "@cf/meta/llama-4-scout-17b-16e-instruct");
        assert_eq!(named.url, "http://127.0.0.1:9/v1/chat/completions");
        assert_eq!(
            Config::given(env(&[
                ("CLOUDFLARE_ACCOUNT_ID", "acct"),
                ("CLOUDFLARE_AI_TOKEN", "")
            ])),
            None
        );
    }

    #[test]
    fn an_account_asks_so_often_an_hour() {
        let config = Config {
            url: String::new(),
            model: MODEL.into(),
            token: String::new(),
        };
        let mut describer = Describer::new(config);
        describer.per_hour = 2;
        let start = Instant::now();
        assert!(describer.allow("did:plc:a", start));
        assert!(describer.allow("did:plc:a", start + Duration::from_secs(1)));
        assert!(!describer.allow("did:plc:a", start + Duration::from_secs(2)));
        assert!(describer.allow("did:plc:b", start + Duration::from_secs(2)));
        assert!(describer.allow("did:plc:a", start + Duration::from_secs(3601)));
        // Once many are kept, those who asked nothing in the hour go.
        for n in 0..10_001 {
            describer
                .asked
                .lock()
                .unwrap()
                .insert(format!("did:plc:{n}"), vec![start]);
        }
        assert!(describer.allow("did:plc:c", start + Duration::from_secs(7200)));
        let mut kept: Vec<_> = describer.asked.lock().unwrap().keys().cloned().collect();
        kept.sort();
        // a asked 3599s before; b and the many, two hours before.
        assert_eq!(kept, ["did:plc:a", "did:plc:c"]);
    }
}
