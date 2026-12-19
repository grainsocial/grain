//! Grain's feature flags, as HUD keeps them: an app's flags are HUD's
//! (`place.hud.getFlags`), declared in Grain's app file and set by HUD's
//! operators, and gate what HUD draws; grain-serve reads them too, for
//! what it does apart from any screen (a notification's row, the badge's
//! count, a push), and keeps them in its index (`flag`, `flag_member`)
//! for its queries to read ([`gate`]), every one HUD declares for Grain,
//! with each change to who it is on for as grain-serve saw it
//! (`flag_change`), for its admins to read (`social.grain.admin.getUsage`,
//! [`crate::usage`]).
//!
//! Each flag grain-serve gates on is one of [`GATED`], in code, so that
//! a flag is gated here from the build that gates it to the one that no
//! longer does, whatever HUD answers meanwhile:
//!
//! - with HUD named (`--hud-url`), a flag is off for everyone until HUD
//!   first answers, then as HUD says: on for all, or for the accounts it
//!   names; a flag HUD does not declare is off. What HUD last said stays
//!   while HUD does not answer;
//! - with no HUD, as tests and dev run, no flag gates anything.
//!
//! grain-serve asks as itself: a service token its `#atproto` key signs
//! ([`crate::admission::KID`]), from its DID to HUD's (`--hud-did`), for
//! `place.hud.getFlags`, which HUD answers for an app's own services.

use crate::index::Index;
use grain::crypto::P256Key;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

/// The flag the Moderation inbox is behind: the notices of grain's
/// moderators' decisions, as notifications and pushes.
pub const MODERATION_INBOX: &str = "moderationInbox";

/// The flag private accounts are behind ([`crate::private`]): an account
/// is private, its space read and shown to its members, and its follow
/// requests answered, only where it is on for it.
pub const PRIVATE_ACCOUNTS: &str = "privateAccounts";

/// The flag close friends are behind ([`crate::private::Kind::CloseFriends`]):
/// an account's close friends space is shown to those on its list, and
/// its list answered, only where it is on for it.
pub const CLOSE_FRIENDS: &str = "closeFriends";

/// The flag zines are behind ([`crate::read::zine`]): an account's zines
/// are shown only where it is on for it.
pub const ZINES: &str = "zines";

/// The flags grain-serve gates on.
pub const GATED: [&str; 4] = [MODERATION_INBOX, PRIVATE_ACCOUNTS, CLOSE_FRIENDS, ZINES];

/// The app whose flags grain-serve reads: Grain's, as its app file is
/// named (`web/grain.social.json`).
pub const APP: &str = "grain.social";

/// The method HUD answers an app's flags by.
pub const GET_FLAGS: &str = "place.hud.getFlags";

/// How often HUD is asked again.
pub const EVERY: Duration = Duration::from_secs(60);

/// SQL that holds where the flag `name` is on for the account `did` (a
/// column or parameter): no gate kept for it, or on for all, or for it.
pub fn gate(name: &str, did: &str) -> String {
    format!(
        "(NOT EXISTS (SELECT 1 FROM flag f WHERE f.name = '{name}')
          OR EXISTS (SELECT 1 FROM flag f WHERE f.name = '{name}' AND f.all_on = 1)
          OR EXISTS (SELECT 1 FROM flag_member m WHERE m.name = '{name}' AND m.did = {did}))"
    )
}

/// The HUD that keeps Grain's flags: where grain-serve reaches it, and
/// the DID a service token names it by.
#[derive(Debug, Clone, PartialEq)]
pub struct Hud {
    /// `--hud-url`, an origin, such as `http://hud-grain:8787`.
    pub url: String,
    /// `--hud-did`, the `aud` HUD takes: `did:web:` of its public host.
    pub did: String,
}

/// A flag's state as grain-serve keeps it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub all: bool,
    pub dids: Vec<String>,
}

#[derive(Deserialize)]
struct Answer {
    flags: Vec<Answered>,
}

#[derive(Deserialize)]
struct Answered {
    app: String,
    flag: String,
    state: AnsweredState,
}

#[derive(Deserialize, Default)]
struct AnsweredState {
    #[serde(default)]
    all: bool,
    #[serde(default)]
    dids: Vec<Did>,
}

#[derive(Deserialize)]
struct Did {
    did: String,
}

/// Each flag HUD declares for [`APP`] in its `answer` to `getFlags`, in
/// its order, then each of [`GATED`] it declares none of, off.
pub fn read(answer: &serde_json::Value) -> anyhow::Result<Vec<(String, State)>> {
    let answer = Answer::deserialize(answer)?;
    let mut states: Vec<(String, State)> = answer
        .flags
        .into_iter()
        .filter(|f| f.app == APP)
        .map(|f| {
            let dids = f.state.dids.into_iter().map(|d| d.did).collect();
            let state = State {
                all: f.state.all,
                dids,
            };
            (f.flag, state)
        })
        .collect();
    for name in GATED {
        if !states.iter().any(|(declared, _)| declared == name) {
            states.push((name.to_string(), State::default()));
        }
    }
    Ok(states)
}

/// Asks HUD for Grain's flags as `iss` (grain-serve's DID), signed with
/// `key`: each flag's state ([`read`]).
pub async fn ask(
    http: &reqwest::Client,
    hud: &Hud,
    iss: &str,
    key: &P256Key,
) -> anyhow::Result<Vec<(String, State)>> {
    let claims = atproto::service_auth::Claims::new(
        iss,
        &hud.did,
        Some(GET_FLAGS),
        grain::keys::now_secs(),
        atproto::service_auth::LIFETIME,
    );
    let token = atproto::service_auth::sign(key.keypair(), &claims);
    let url = format!("{}/xrpc/{GET_FLAGS}", hud.url.trim_end_matches('/'));
    let answer: serde_json::Value = http
        .get(url)
        .query(&[("app", APP)])
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    read(&answer)
}

/// Keeps Grain's flags as `hud` says, every [`EVERY`], on the runtime
/// this is called on: each of [`GATED`] off for everyone until HUD first
/// answers, then as it last answered. With no `hud`, gates nothing.
pub fn start(
    index: Arc<Index>,
    http: reqwest::Client,
    hud: Option<Hud>,
    iss: String,
    key: Option<P256Key>,
) -> anyhow::Result<bool> {
    let (Some(hud), Some(key)) = (hud, key) else {
        index.ungate(&GATED)?;
        return Ok(false);
    };
    index.gate(&GATED)?;
    tokio::spawn(async move {
        loop {
            if let Err(e) = refresh(&index, &http, &hud, &iss, &key).await {
                tracing::warn!(hud = %hud.url, error = %e, "flags: not read again");
            }
            tokio::time::sleep(EVERY).await;
        }
    });
    Ok(true)
}

/// Asks HUD once ([`ask`]) and keeps what it says.
async fn refresh(
    index: &Index,
    http: &reqwest::Client,
    hud: &Hud,
    iss: &str,
    key: &P256Key,
) -> anyhow::Result<()> {
    let states = ask(http, hud, iss, key).await?;
    index.set_flags(states.as_slice())?;
    Ok(())
}

#[cfg(test)]
mod tests;
