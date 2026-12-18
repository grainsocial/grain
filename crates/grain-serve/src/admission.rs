//! Starting groups: grain vouching for a person to its group host, which
//! then lets them start groups there (they become its founder), with a
//! short-lived admission it signs (docs/groups.md, "Starting a group").
//!
//! - [`ELIGIBILITY`], `social.grain.group.getFounderEligibility`: whether
//!   grain vouches for the caller, and which of its conditions they meet
//!   ([`Standing`]): an account at least a week old on the network, by the
//!   first operation of its PLC history ([`Admission::age`]), and no `spam`
//!   label from grain's labeler.
//! - [`ADMISSION`], `social.grain.group.getFounderAdmission`: for a caller
//!   who meets them, checked again as it asks, the admission ([`sign`]) in
//!   the address the caller is sent to, `<group host>/new?admit=<jwt>`.
//!   Grain's Start a group view (`web/views/grain-group-start.json`) asks
//!   for it as it is drawn, and links to that address.
//!
//! The admission is atproto's service-auth JWT with `sub`, the person
//! admitted: from grain's DID to the host's (`did:web` of its URL), for
//! the host's `org.atgrp.internal.redeemAdmission` ([`REDEEM`]), lasting
//! thirty minutes ([`LIFETIME`]). It is signed with the key grain's DID
//! document names `#atproto` ([`crate::did`]): a P-256 key of its own,
//! made on first start and kept in the index (`oauth_key`'s [`KID`]),
//! apart from the key it is an OAuth client with, which a group's session
//! is bound to. The host checks it against that document; grain never
//! calls the host.

use crate::App;
use crate::index::Index;
use crate::xrpc::Failure;
use atproto::service_auth::Claims;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use grain::crypto::P256Key;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

/// Whether grain vouches for the caller, as a token for it names it.
pub const ELIGIBILITY: &str = "social.grain.group.getFounderEligibility";
/// The caller's admission, as a token for it names it.
pub const ADMISSION: &str = "social.grain.group.getFounderAdmission";
/// The host's method an admission is for, its `lxm`.
pub const REDEEM: &str = "org.atgrp.internal.redeemAdmission";
/// The key the DID document names `#atproto`, as `oauth_key` keeps it.
pub const KID: &str = "atproto";
/// How long an admission lasts, in seconds: thirty minutes, as it is made
/// when the view is drawn and its person may stay on it a while before
/// they go on to the host.
pub const LIFETIME: u64 = 1_800;
/// How old an account must be before grain vouches for it, in days, unless
/// `--founder-age-days` says: a week.
pub const OLD_DAYS: u64 = 7;
/// The label that keeps grain from vouching for an account.
pub const SPAM: &str = "spam";
/// How long the PLC directory may take to give an account's history.
const ASKING_PLC: Duration = Duration::from_secs(10);
/// How many accounts' first operations are kept: past it, they are let go
/// and asked again ([`Made`]).
const KEPT: usize = 100_000;

/// What grain vouches with: its `#atproto` key and the group host it
/// vouches to. A server lacking either vouches for no one.
pub struct Admission {
    /// The key the DID document names `#atproto`, for a server with a DID
    /// and an index, which keeps it.
    pub key: Option<P256Key>,
    /// `--group-host-url` and `--group-host-did`: the group host it vouches
    /// to.
    pub host: Option<Host>,
    /// `--founder-age-days`: how old, in days, an account must be before
    /// it vouches for it, [`OLD_DAYS`] unless set.
    pub old_days: u64,
    /// When each account asked of was made, by DID: the first operation of
    /// its PLC history, which never changes.
    pub made: Made,
}

impl Default for Admission {
    /// Vouching for no one, asking an account to be [`OLD_DAYS`] old.
    fn default() -> Admission {
        Admission {
            key: None,
            host: None,
            old_days: OLD_DAYS,
            made: Made::default(),
        }
    }
}

/// When accounts were made, by DID, as their PLC histories say: at most
/// so many, all let go once there are.
pub struct Made {
    most: usize,
    kept: Mutex<HashMap<String, String>>,
}

impl Default for Made {
    fn default() -> Made {
        Made::holding(KEPT)
    }
}

impl Made {
    /// Keeping at most `most` accounts.
    pub fn holding(most: usize) -> Made {
        Made {
            most,
            kept: Mutex::default(),
        }
    }

    /// When `did` was made, if it is kept.
    pub fn get(&self, did: &str) -> Option<String> {
        self.kept.lock().unwrap().get(did).cloned()
    }

    /// Keeps that `did` was made at `made`, letting the rest go first
    /// where it holds as many as it may.
    pub fn keep(&self, did: &str, made: &str) {
        let mut kept = self.kept.lock().unwrap();
        if kept.len() >= self.most {
            kept.clear();
        }
        kept.insert(did.to_string(), made.to_string());
    }
}

/// How old an account is, as its PLC history says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Age {
    /// Made when the first operation of its PLC history was, in UTC.
    Made(String),
    /// It has no PLC history, as a `did:web` has none.
    NoHistory,
    /// The PLC directory did not say just now.
    Unknown,
}

impl Admission {
    /// How old `did` is: when the first operation of its audit log at the
    /// PLC directory `plc` was made, asked with `http` once, then kept.
    pub async fn age(&self, http: &reqwest::Client, plc: &str, did: &str) -> Age {
        if !did.starts_with("did:plc:") {
            return Age::NoHistory;
        }
        if let Some(made) = self.made.get(did) {
            return Age::Made(made);
        }
        match first_operation(http, plc, did).await {
            Ok(made) => {
                self.made.keep(did, &made);
                Age::Made(made)
            }
            Err(why) => {
                tracing::warn!(%did, %why, "an account's PLC history not read");
                Age::Unknown
            }
        }
    }
}

/// When the first operation of `did`'s audit log at `plc` was made, a UTC
/// datetime; why not, where the directory does not say.
async fn first_operation(http: &reqwest::Client, plc: &str, did: &str) -> Result<String, String> {
    let url = format!("{}/{did}/log/audit", plc.trim_end_matches('/'));
    let asked = http.get(&url).timeout(ASKING_PLC).send().await;
    let asked = asked.map_err(|e| format!("{url} unreachable: {e}"))?;
    if !asked.status().is_success() {
        return Err(format!("{url} answered {}", asked.status()));
    }
    let log: Value = asked.json().await.map_err(|e| format!("{url}: {e}"))?;
    let made = log.get(0).and_then(|op| op["createdAt"].as_str());
    let made = made.ok_or_else(|| format!("{url} names no first operation"))?;
    match atproto::lexicon::is_datetime(made) && made.ends_with('Z') {
        true => Ok(made.to_string()),
        false => Err(format!("{url}: not a UTC datetime: {made}")),
    }
}

/// A group host: where its console is, and its DID, the `did:web` of that.
#[derive(Debug, Clone, PartialEq)]
pub struct Host {
    pub url: String,
    pub did: String,
}

impl Host {
    /// The host at `url`, its DID `did` where given, else the `did:web` of
    /// `url`, as a host whose service DID is its console's.
    pub fn at(url: &str, did: Option<&str>) -> anyhow::Result<Host> {
        let url = url.trim_end_matches('/').to_string();
        let did = match did {
            Some(did) if atproto::syntax::is_did(did) => did.to_string(),
            Some(did) => anyhow::bail!("--group-host-did: not a DID: {did}"),
            None => crate::service_did(&url)?,
        };
        Ok(Host { url, did })
    }
}

/// Which of grain's conditions an account meets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// How old it is.
    pub age: Age,
    /// How old, in days, it must be ([`Admission::old_days`]).
    pub old_days: u64,
    /// grain's labeler labels it, or one of its records, [`SPAM`].
    pub labeled_spam: bool,
}

impl Standing {
    /// Where `did` stands now: its labels as `index` has them from
    /// `app`'s labeler, its own DID (which any caller it knows has: a
    /// server with none takes no service token), and its age
    /// ([`Admission::age`]).
    pub async fn of(app: &App, index: &Index, did: &str) -> rusqlite::Result<Standing> {
        let labeler = app.did.as_deref();
        let labels = index.labels_on(did)?;
        let labeled_spam =
            (labels.iter()).any(|l| Some(l.src.as_str()) == labeler && l.val == SPAM);
        let (http, plc) = (&app.ctx.http, &app.ctx.env.plc_url);
        let age = app.admission.age(http, plc, did).await;
        let old_days = app.admission.old_days;
        Ok(Standing {
            age,
            old_days,
            labeled_spam,
        })
    }

    /// When it is [`Standing::old_days`] old, to the second, where its age
    /// is known.
    pub fn old_enough_at(&self) -> Option<String> {
        let Age::Made(made) = &self.age else {
            return None;
        };
        let days = i64::try_from(self.old_days).ok()?.checked_mul(86_400)?;
        let at = utc_secs(made)?.checked_add(days)?.checked_mul(1_000)?;
        Some(atproto::time::iso(at))
    }

    /// Whether it was made at least [`Standing::old_days`] ago.
    pub fn old_enough(&self) -> bool {
        let now = grain::keys::now_iso();
        // Each a UTC datetime, to the second.
        self.old_enough_at()
            .is_some_and(|at| at.get(..19) <= now.get(..19))
    }

    /// Whether grain vouches for the account.
    pub fn eligible(&self) -> bool {
        self.old_enough() && !self.labeled_spam
    }
}

/// The seconds since 1970 of a UTC datetime, `2026-01-01T00:00:00.000Z`,
/// to the second: days from its date as Howard Hinnant's `days_from_civil`
/// counts them.
pub(crate) fn utc_secs(at: &str) -> Option<i64> {
    let n = |from: usize, to: usize| at.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let secs = n(11, 13)? * 3_600 + n(14, 16)? * 60 + n(17, 19)?;
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year = y - era * 400;
    let day = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = year * 365 + year / 4 - year / 100 + day;
    Some((era * 146_097 + days - 719_468) * 86_400 + secs)
}

/// An admission of `sub` from `iss` to `aud`, the host, made at `now`
/// (seconds since 1970), signed with `key`: atproto's service-auth JWT,
/// as `atproto::service_auth::sign` writes one, with `sub`, which it
/// does not write.
pub fn sign(key: &P256Key, iss: &str, aud: &str, sub: &str, now: u64) -> String {
    let claims = Claims::new(iss, aud, Some(REDEEM), now, LIFETIME);
    let keypair = key.keypair();
    let header = json!({"typ": "JWT", "alg": keypair.curve().alg()});
    let payload = json!({
        "iss": claims.iss,
        "aud": claims.aud,
        "sub": sub,
        "lxm": REDEEM,
        "iat": now,
        "exp": claims.exp,
        "jti": claims.jti,
    });
    let body = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(payload.to_string())
    );
    let signature = URL_SAFE_NO_PAD.encode(keypair.sign(body.as_bytes()));
    format!("{body}.{signature}")
}

fn index(app: &App) -> Result<&Arc<Index>, Failure> {
    app.index.as_ref().ok_or_else(|| {
        let why = "this server keeps no index";
        Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why)
    })
}

/// `social.grain.group.getFounderEligibility`: where the caller stands,
/// and the host grain vouches to, where it vouches for anyone.
pub async fn get_founder_eligibility(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::viewer(&app, &headers, ELIGIBILITY).await?;
    let did = did.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    crate::read::checked(ELIGIBILITY, &uri)?;
    let standing = Standing::of(&app, index, &did).await?;
    let mut answer = json!({
        "eligible": standing.eligible(),
        "oldEnough": standing.old_enough(),
        "minimumAgeDays": standing.old_days,
        "labeledSpam": standing.labeled_spam,
    });
    let age = match &standing.age {
        Age::Made(_) => "known",
        Age::NoHistory => "noHistory",
        Age::Unknown => "unknown",
    };
    answer["accountAge"] = age.into();
    if let Age::Made(made) = &standing.age {
        answer["accountCreatedAt"] = made.clone().into();
    }
    if let Some(at) = standing.old_enough_at() {
        answer["oldEnoughAt"] = at.into();
    }
    if let Some(host) = vouching(&app) {
        answer["host"] = host.url.clone().into();
    }
    Ok(Json(answer))
}

/// The host `app` vouches to, where it has all it vouches with.
fn vouching(app: &App) -> Option<&Host> {
    let a = &app.admission;
    let ready = a.key.is_some() && app.did.is_some();
    a.host.as_ref().filter(|_| ready)
}

/// `social.grain.group.getFounderAdmission`: for a caller grain vouches
/// for, as it stands when it asks, the address of the host's page for
/// starting a group with their admission.
pub async fn get_founder_admission(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::viewer(&app, &headers, ADMISSION).await?;
    let did = did.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    // A `turnstile`, which the page before the view sent, is let be.
    crate::read::checked(ADMISSION, &uri)?;
    let a = &app.admission;
    let (Some(host), Some(key), Some(issuer)) = (vouching(&app), &a.key, &app.did) else {
        let why = "this server vouches for no one to start groups";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let standing = Standing::of(&app, index, &did).await?;
    if standing.age == Age::Unknown && !standing.labeled_spam {
        let why = "grain could not read the account's PLC history just now: try again";
        let unknown = Failure::new(StatusCode::SERVICE_UNAVAILABLE, "AccountAgeUnknown", why);
        return Err(unknown);
    }
    if !standing.eligible() {
        let why = "grain does not vouch for this account to start groups yet";
        return Err(Failure::new(StatusCode::FORBIDDEN, "NotEligible", why));
    }
    let admission = sign(key, issuer, &host.did, &did, grain::keys::now_secs());
    tracing::info!(%did, host = %host.did, "an admission signed");
    let url = format!("{}/new?admit={admission}", host.url);
    Ok(Json(json!({ "url": url })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_admission_is_a_service_token_with_its_subject() {
        let key = P256Key::generate();
        let now = grain::keys::now_secs();
        let jwt = sign(
            &key,
            "did:web:grain.test",
            "did:web:groups.test",
            "did:plc:alice",
            now,
        );
        let claims = atproto::service_auth::verify(&jwt, &key.public(), now).unwrap();
        let checked = atproto::service_auth::check(&claims, "did:web:groups.test", REDEEM);
        assert_eq!(checked.unwrap(), "did:web:grain.test");
        assert_eq!((claims.iat, claims.exp), (Some(now), now + LIFETIME));
        let jti = claims.jti.unwrap();
        assert!(jti.len() == 32 && jti.bytes().all(|b| b.is_ascii_hexdigit()));
        let part = |n: usize| -> Value {
            let part = jwt.split('.').nth(n).unwrap();
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
        };
        assert_eq!(part(0), json!({"typ": "JWT", "alg": "ES256"}));
        assert_eq!(part(1)["sub"], "did:plc:alice");
        let later = atproto::service_auth::verify(&jwt, &key.public(), now + LIFETIME);
        assert!(later.is_err(), "lapsed after thirty minutes");
        let other = P256Key::generate().public();
        assert!(atproto::service_auth::verify(&jwt, &other, now).is_err());
    }

    #[test]
    fn a_hosts_did_is_its_did_web_unless_named() {
        let host = Host::at("https://groups.grain.social/", None).unwrap();
        assert_eq!(host.url, "https://groups.grain.social");
        assert_eq!(host.did, "did:web:groups.grain.social");
        assert!(Host::at("groups.grain.social", None).is_err());
        let named = Host::at("https://console.test", Some("did:web:opensocial.fyi")).unwrap();
        assert_eq!(named.did, "did:web:opensocial.fyi");
        let wrong = Host::at("https://console.test", Some("opensocial.fyi")).unwrap_err();
        assert_eq!(
            wrong.to_string(),
            "--group-host-did: not a DID: opensocial.fyi"
        );
    }

    #[test]
    fn the_accounts_kept_are_let_go_at_the_most() {
        let made = Made::holding(2);
        made.keep("did:plc:a", "2026-01-01T00:00:00.000Z");
        made.keep("did:plc:b", "2026-01-02T00:00:00.000Z");
        assert_eq!(
            made.get("did:plc:a").as_deref(),
            Some("2026-01-01T00:00:00.000Z")
        );
        made.keep("did:plc:c", "2026-01-03T00:00:00.000Z");
        assert_eq!(made.get("did:plc:a"), None, "let go with the rest");
        assert_eq!(made.get("did:plc:b"), None);
        assert_eq!(
            made.get("did:plc:c").as_deref(),
            Some("2026-01-03T00:00:00.000Z")
        );
    }

    #[test]
    fn an_account_is_old_enough_its_days_after_it_was_made() {
        assert_eq!(utc_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(utc_secs("2000-03-01T00:00:00.000Z"), Some(951_868_800));
        assert_eq!(utc_secs("not a datetime"), None);
        let standing = |made: &str, old_days: u64| Standing {
            age: Age::Made(made.into()),
            old_days,
            labeled_spam: false,
        };
        // Over a leap day, and a year's end, to the second.
        let leap = standing("2028-02-27T10:30:00.500Z", 2);
        assert_eq!(
            leap.old_enough_at().as_deref(),
            Some("2028-02-29T10:30:00.000Z")
        );
        let new_year = standing("2025-12-29T23:59:59.000Z", 7);
        assert_eq!(
            new_year.old_enough_at().as_deref(),
            Some("2026-01-05T23:59:59.000Z")
        );
        assert!(new_year.old_enough(), "long since");
        let now = standing(&grain::keys::now_iso(), 7);
        assert!(!now.old_enough());
        assert!(!standing("2026-01-01T00:00:00.000Z", u64::MAX).old_enough());
        let unknown = Standing {
            age: Age::Unknown,
            ..now
        };
        assert_eq!(unknown.old_enough_at(), None);
    }
}
