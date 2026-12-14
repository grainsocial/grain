//! Arachnid Shield, by the Canadian Centre for Child Protection (C3P),
//! checking hashes against Project Arachnid's list ([`super`]); its API, as
//! grain-serve asks it: PDQ hashes only, by
//! `POST /v1/pdq` (`{"hashes": [base64 PDQ, ...]}`, answered
//! `{"scanned_hashes": {hash: {classification, match_type?,
//! near_match_details?}}}`), with HTTP Basic auth of the API user C3P gave
//! Grain. Never `/v1/media` or `/v1/url`: what is sent there C3P keeps.
//! Its Rust SDK is not used: it sends by a reqwest of its own, an older
//! one, with OpenSSL.
//!
//! Its limits, as measured on 2026-12-12 with hashes of synthetic images:
//! a request of 10, 100, 500 or 1,000 hashes answered every one in under
//! 1.1 s, and each answer carries the IETF RateLimit headers,
//! `RateLimit-Policy: "burst";q=10000;w=60;qu="x-frames"` and
//! `RateLimit: "burst";r=<left>;t=<seconds to reset>`: 10,000 hashes a
//! minute, counted by the hash, not the request. A 429 is waited out for
//! as long as it says ([`Limited`]).

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;

/// What a report names this service as.
pub const NAME: &str = "Arachnid Shield";
/// Shield, unless `--arachnid-url` names another, as a test's.
pub const URL: &str = "https://shield.projectarachnid.com";
/// The flag naming another Shield.
pub const URL_FLAG: &str = "--arachnid-url";
/// Where hashes are sent.
pub const PDQ: &str = "/v1/pdq";
/// The API user's name, from the environment.
pub const USERNAME: &str = "ARACHNID_SHIELD_USERNAME";
/// The API user's password, from the environment.
pub const PASSWORD: &str = "ARACHNID_SHIELD_PASSWORD";
/// What Shield classifies a hash it knows nothing of as.
pub const NO_MATCH: &str = "no-known-match";

/// Shield, and the API user grain-serve asks it as.
#[derive(Clone, PartialEq)]
pub struct Config {
    /// Such as [`URL`], with no trailing `/`.
    pub url: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Config {
    /// The URL, never the user.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("url", &self.url).finish()
    }
}

impl Config {
    /// Shield as `given` names it: [`USERNAME`] and [`PASSWORD`] from the
    /// environment, and [`URL_FLAG`], none being [`URL`]. Neither user
    /// nor password, none: nothing is scanned. One without the other is
    /// refused, so that a half-made setting stops grain-serve starting
    /// rather than leave it scanning nothing unsaid.
    pub fn given(given: impl Fn(&str) -> Option<String>) -> Result<Option<Config>, String> {
        let get = |name: &str| given(name).filter(|v| !v.is_empty());
        match (get(USERNAME), get(PASSWORD)) {
            (Some(username), Some(password)) => Ok(Some(Config {
                url: get(URL_FLAG).map_or(URL.into(), |u| u.trim_end_matches('/').into()),
                username,
                password,
            })),
            (None, None) => Ok(None),
            _ => Err(format!("{USERNAME} and {PASSWORD} go together")),
        }
    }
}

/// What Shield says of a hash.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Scanned {
    /// `csam`, `harmful-abusive-material`, `test` (C3P's own test
    /// images), or [`NO_MATCH`].
    pub classification: String,
    /// `exact` or `near`, for a match.
    #[serde(default)]
    pub match_type: Option<String>,
}

impl Scanned {
    /// Whether it matched known media: classified as anything but
    /// [`NO_MATCH`], as C3P's SDK judges it.
    pub fn matched(&self) -> bool {
        self.classification != NO_MATCH
    }

    /// What it says, as a report gives it, naming the service and what
    /// matched: `Arachnid Shield: known CSAM, exact match`.
    pub fn said(&self) -> String {
        let what = match self.classification.as_str() {
            "csam" => "known CSAM",
            "harmful-abusive-material" => "known harmful-abusive material",
            "test" => "C3P's test image",
            other => other,
        };
        match self.match_type.as_deref() {
            Some(how) => format!("{NAME}: {what}, {how} match"),
            None => format!("{NAME}: {what}"),
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    scanned_hashes: HashMap<String, Scanned>,
}

/// Shield answered 429, too many hashes for now, and how long to wait
/// before the next request: as its `RateLimit` header's `t` says, or
/// `Retry-After`, the longer of the two where both are given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limited(pub Duration);

impl std::fmt::Display for Limited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secs = self.0.as_secs();
        write!(f, "Arachnid Shield answered 429: wait {secs}s")
    }
}

impl std::error::Error for Limited {}

/// How long `headers`, a 429's, say to wait: the `t` of the `RateLimit`
/// header (`"burst";r=0;t=12`), or `Retry-After` in seconds, the longer
/// where both are given; none where neither is.
pub fn wait_of(headers: &HeaderMap) -> Option<Duration> {
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let reset = text("ratelimit").and_then(|v| {
        let mut params = v.split(';').map(str::trim);
        params.find_map(|p| p.strip_prefix("t=")?.parse::<u64>().ok())
    });
    let after = text(RETRY_AFTER.as_str()).and_then(|v| v.trim().parse::<u64>().ok());
    reset.max(after).map(Duration::from_secs)
}

/// What Shield says of each of `hashes`, base64 PDQ hashes, by each, asked
/// with `http`. Fails where it answers no success, a 401 among them, which
/// the error names by its status alone; a 429 that says how long to wait,
/// with [`Limited`].
pub async fn scan(
    http: &reqwest::Client,
    config: &Config,
    hashes: &[&str],
) -> anyhow::Result<HashMap<String, Scanned>> {
    let res = http
        .post(format!("{}{PDQ}", config.url))
        .basic_auth(&config.username, Some(&config.password))
        .json(&json!({ "hashes": hashes }))
        .send()
        .await?;
    let status = res.status();
    if status == StatusCode::TOO_MANY_REQUESTS
        && let Some(wait) = wait_of(res.headers())
    {
        return Err(Limited(wait).into());
    }
    anyhow::ensure!(status.is_success(), "Arachnid Shield answered {status}");
    Ok(res.json::<Answer>().await?.scanned_hashes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An environment holding `vars`.
    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name: &str| {
            let found = vars.iter().find(|(n, _)| *n == name);
            found.map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn both_or_neither_and_never_shown() {
        let both = [(USERNAME, "grain"), (PASSWORD, "sekrit")];
        let config = Config::given(env(&both)).unwrap().unwrap();
        assert_eq!(config.url, URL);
        assert_eq!(
            (config.username.as_str(), config.password.as_str()),
            ("grain", "sekrit")
        );
        let shown = format!("{config:?}");
        assert!(
            !shown.contains("grain\"") && !shown.contains("sekrit"),
            "{shown}"
        );
        let at = [
            (USERNAME, "grain"),
            (PASSWORD, "sekrit"),
            (URL_FLAG, "http://127.0.0.1:9/"),
        ];
        assert_eq!(
            Config::given(env(&at)).unwrap().unwrap().url,
            "http://127.0.0.1:9"
        );
        assert_eq!(Config::given(env(&[])).unwrap(), None);
        let empty = [(USERNAME, ""), (PASSWORD, ""), (URL_FLAG, "http://x")];
        assert_eq!(Config::given(env(&empty)).unwrap(), None);
        for half in [[(USERNAME, "grain")], [(PASSWORD, "sekrit")]] {
            let refused = Config::given(env(&half)).unwrap_err();
            assert!(refused.contains("go together") && !refused.contains("sekrit"));
        }
    }

    #[test]
    fn a_429_says_how_long_by_ratelimit_or_retry_after() {
        let headers = |pairs: &[(&'static str, &'static str)]| {
            let mut h = HeaderMap::new();
            for (name, value) in pairs {
                h.insert(*name, value.parse().unwrap());
            }
            h
        };
        let secs = |s| Some(Duration::from_secs(s));
        let limit = ("ratelimit", "\"burst\";r=0;t=12");
        assert_eq!(wait_of(&headers(&[limit])), secs(12));
        assert_eq!(wait_of(&headers(&[("retry-after", "30")])), secs(30));
        assert_eq!(wait_of(&headers(&[limit, ("retry-after", "5")])), secs(12));
        assert_eq!(wait_of(&headers(&[("ratelimit", "\"burst\";r=0")])), None);
        assert_eq!(wait_of(&headers(&[])), None);
        let said = Limited(Duration::from_secs(12)).to_string();
        assert_eq!(said, "Arachnid Shield answered 429: wait 12s");
    }

    #[test]
    fn a_match_is_anything_but_no_known_match() {
        let said = |c: &str, m: Option<&str>| Scanned {
            classification: c.into(),
            match_type: m.map(Into::into),
        };
        assert!(!said(NO_MATCH, None).matched());
        assert!(said("csam", Some("exact")).matched());
        assert!(said("test", None).matched());
        let near = said("csam", Some("near")).said();
        assert_eq!(near, "Arachnid Shield: known CSAM, near match");
        let harmful = said("harmful-abusive-material", Some("exact")).said();
        assert_eq!(
            harmful,
            "Arachnid Shield: known harmful-abusive material, exact match"
        );
        assert_eq!(
            said("test", None).said(),
            "Arachnid Shield: C3P's test image"
        );
        assert_eq!(said("new-kind", None).said(), "Arachnid Shield: new-kind");
    }
}
