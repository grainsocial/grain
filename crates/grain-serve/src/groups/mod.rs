//! Groups on group hosts (`org.atgrp`): accounts that declared themselves
//! a group (`org.atgrp.declaration`, from the network, in the index), each
//! run by the host its DID document names as its PDS, read the Atmosphere
//! Groups way.
//!
//! An admin of a group connects Grain once ([`connect`]): grain-serve, a
//! confidential OAuth client of the group's host, asks to read the group's
//! meta and members spaces and its pool, and to list who asked to join,
//! and the admin approves it at the host. The session as the group the
//! host gives for it ([`session`]) is kept in the index (`group_session`)
//! and refreshed as it lapses; one revoked or refused leaves the group not
//! connected.
//!
//! With it, grain-serve reads the group's spaces through
//! `com.atproto.space.*` ([`space`]): a delegation token from the session
//! buys a credential for each space, bound to a key of grain-serve's, which
//! reads the group's own repo there at its host and each member's at their
//! own PDS. What it reads ([`sync`]): the group's profile (`about`) and
//! how it is joined (`config`) from its meta space; its rules, roles,
//! memberships, confirmations and labels from its members space, which
//! only members read, so its rules are shown to its members alone; and,
//! where it has a members-only pool, whichever way it keeps new galleries
//! now, that pool: each member's
//! galleries, photos, items, favorites and comments there, and the
//! group's labels on them. Its admins' requests to join come from
//! `org.atgrp.listJoinRequests`, where the session was granted it. A group
//! not connected shows its profile alone, as its meta space gives it to
//! anyone.
//!
//! Each credential registers grain-serve to be told of its space's changes
//! (`notify`, [`notify`]), and is renewed before it lapses, ten minutes
//! on; a slow read of every group catches anything missed, and a caller
//! who just joined, left or asked to join at its host has it read again
//! at once ([`standing`]). The queries answer from the index alone
//! ([`crate::read::group`]).
//!
//! A group's galleries are kept two ways, and a group keeps those of both
//! it holds whichever way it keeps new ones ([`gallery_mode`]):
//!
//! - public galleries: a member's ordinary public gallery, and a
//!   `social.grain.group.submission` naming the group beside it in their
//!   own repo. It is in the group while its author is a member and the
//!   group has not labelled it or the submission `!takedown`.
//! - members-only galleries: a member's gallery, photos and items in their
//!   own repo inside the group's `social.grain.group.pool` space. A viewer
//!   reads them only as a member, and their pictures only through
//!   [`image`], at URLs grain-serve signs for a while.

pub mod connect;
pub mod gallery_mode;
pub mod host;
pub mod image;
pub mod notify;
pub mod session;
pub mod space;
pub mod standing;
pub mod sync;

use crate::App;
use atproto::oauth::client_jwk;
use atproto::space::{SpaceCheckpoint, SpaceUpdate};
use atproto_client::oauth::{Client, Credentials, StoreError};
use axum::Router;
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use grain::crypto::P256Key;
use grain::env::Ctx;
use grain::oauth;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The space type of a group's members-only pool.
pub use grain::space::POOL;

/// The key ID, in `oauth_key`, of the secret grain-serve signs its URLs of
/// groups' pictures and its notify tokens with, which nobody else sees.
/// The client's own key is kept beside it as [`oauth::KID`]: it was the
/// key grain-serve was a client of PDSes with, kept as it was.
pub const KID: &str = "groups";

/// The client of `id`, signing with `key` as [`oauth::KID`], its logins
/// waiting in memory: grain-serve's, of group hosts.
pub(crate) fn confidential(ctx: &Ctx, id: &str, key: &P256Key) -> anyhow::Result<Client> {
    let credentials = Credentials::private_key_jwt(key.keypair().clone(), oauth::KID)?;
    Ok(oauth::client(ctx, id, credentials))
}

/// The JWKS publishing `key` as [`oauth::KID`].
pub(crate) fn jwks(key: &P256Key) -> Value {
    json!({ "keys": [client_jwk(&key.public(), oauth::KID)] })
}

pub(crate) fn store_error(e: impl std::fmt::Display) -> StoreError {
    StoreError::Failed(format!("{e:#}").into())
}

/// `key` as a private JWK, as the index keeps it (`oauth_key`).
pub fn private_jwk(key: &P256Key) -> String {
    let mut jwk = key.jwk();
    jwk["d"] = URL_SAFE_NO_PAD.encode(key.to_bytes()).into();
    jwk.to_string()
}

/// The P-256 key a private JWK holds.
pub fn from_jwk(jwk: &str) -> anyhow::Result<P256Key> {
    let jwk: Value = serde_json::from_str(jwk)?;
    anyhow::ensure!(jwk["crv"] == "P-256", "a key not on P-256");
    let d = jwk["d"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("a JWK with no secret"))?;
    P256Key::from_bytes(&URL_SAFE_NO_PAD.decode(d)?)
}

/// Each group's reads ([`sync::Reads`]), by its DID, kept while a task
/// holds them.
#[derive(Default)]
struct Locks(Mutex<HashMap<String, Arc<sync::Reads>>>);

impl Locks {
    fn of(&self, key: &str) -> Arc<sync::Reads> {
        let mut held = self.0.lock().unwrap();
        held.retain(|_, lock| Arc::strong_count(lock) > 1);
        held.entry(key.to_string()).or_default().clone()
    }
}

/// grain-serve's side of the groups it reads.
pub struct Groups {
    /// Where group hosts reach grain-serve for groups, with no trailing
    /// slash: its group client's document and its notify endpoint
    /// ([`notify`]).
    pub url: String,
    /// Where browsers reach it to connect a group, with no trailing slash:
    /// the start and the return ([`connect`]), and so a page's Connect
    /// Grain link, which views hold to https. `url` unless
    /// [`Groups::with_browser`] says.
    pub browser: String,
    /// Where people browse Grain's pages, with no trailing slash: an
    /// admin back from connecting a group lands on its page there
    /// ([`connect::callback`]). `url` unless [`Groups::with_site`] says.
    pub site: String,
    /// grain-serve as a confidential client of group hosts.
    pub client: Client,
    /// The client's key, which its metadata publishes.
    key: P256Key,
    /// What signs each notify registration's token ([`notify::token`]).
    secret: Vec<u8>,
    reading: Locks,
    /// The credentials held, by space.
    credentials: Arc<space::Credentials>,
    /// Where grain-serve is in each space it has heard of: the last
    /// revision it saw, so that a notice after one it missed is told.
    checkpoints: Mutex<HashMap<String, SpaceCheckpoint>>,
    /// The services the group hosts it reads answer their members at.
    hosts: host::Hosts,
}

impl Groups {
    /// Groups reached at `url`, as the client `key` signs for, asking
    /// hosts as `ctx` does, its notify tokens signed under a key made from
    /// `secret`.
    pub fn new(ctx: &Ctx, url: &str, key: P256Key, secret: &[u8]) -> Groups {
        let url = url.trim_end_matches('/').to_string();
        let id = format!("{url}{}", connect::METADATA);
        let client = confidential(ctx, &id, &key);
        Groups {
            site: url.clone(),
            browser: url.clone(),
            url,
            client: client.expect("a P-256 key signs a client's assertions"),
            key,
            secret: crate::cdn::hmac_sha256(secret, &[b"grain-serve group notices"]).to_vec(),
            reading: Locks::default(),
            credentials: Arc::default(),
            checkpoints: Mutex::default(),
            hosts: host::Hosts::default(),
        }
    }

    /// These groups, with Grain's pages browsed at `site`.
    pub fn with_site(self, site: &str) -> Groups {
        let site = site.trim_end_matches('/').to_string();
        Groups { site, ..self }
    }

    /// These groups, connected by browsers at `browser`.
    pub fn with_browser(self, browser: &str) -> Groups {
        let browser = browser.trim_end_matches('/').to_string();
        Groups { browser, ..self }
    }

    /// When the credential held for `space` lapses, in seconds since the
    /// epoch, if one is held.
    pub fn credential_expires(&self, space: &str) -> Option<u64> {
        self.credentials.expires(space)
    }

    /// Forgets the credentials held for `group`'s spaces.
    fn forget_credentials(&self, group: &str) {
        self.credentials.forget_group(group);
    }

    /// Whether `update`, a notice of `space`'s, is one to read the group
    /// whole for: it came after an update grain-serve missed (its
    /// `prevSpaceRev` is not the revision last seen), or grain-serve's
    /// registration lapsed. One in step moves the checkpoint on.
    fn missed(&self, space: &str, update: &SpaceUpdate) -> bool {
        let now = grain::keys::now_secs();
        let mut held = self.checkpoints.lock().unwrap();
        let checkpoint = held
            .entry(space.to_string())
            .or_insert_with(|| SpaceCheckpoint::new(None, now));
        checkpoint.observe(update, now).is_some()
    }

    /// Notes that grain-serve read `space` as it stood at `space_rev`.
    fn seen(&self, space: &str, space_rev: &str) {
        let now = grain::keys::now_secs();
        let mut held = self.checkpoints.lock().unwrap();
        let checkpoint = held
            .entry(space.to_string())
            .or_insert_with(|| SpaceCheckpoint::new(None, now));
        checkpoint.advance(space_rev, now);
    }
}

/// `router` with the pictures of groups' spaces ([`image`]) and
/// connecting a group ([`connect`]); and, where `app` reads groups,
/// hearing of their spaces ([`notify`]).
pub fn routes(router: Router<Arc<App>>, app: &Arc<App>) -> Router<Arc<App>> {
    let router = router
        .route(image::PATH, get(image::picture))
        .route(connect::METADATA, get(connect::client_metadata))
        .route(connect::PATH, get(connect::connect))
        .route(connect::CALLBACK, get(connect::callback));
    match notify::notifications(app) {
        Some(notifications) => router.merge(notifications.router()),
        None => router,
    }
}

/// A group's members-only pool.
pub fn pool(group: &str) -> String {
    grain::space::pool(group)
}

/// A group's members space.
pub fn members(group: &str) -> String {
    grain::space::members(group)
}

/// A group's meta space: its own `org.atgrp.meta`, keyed `self`.
pub fn meta(group: &str) -> String {
    grain::space::meta(group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_as_private_jwks() {
        let key = P256Key::generate();
        let jwk = private_jwk(&key);
        assert_eq!(from_jwk(&jwk).unwrap().to_bytes(), key.to_bytes());
        let mut wrong: Value = serde_json::from_str(&jwk).unwrap();
        wrong["crv"] = "secp256k1".into();
        assert!(from_jwk(&wrong.to_string()).is_err());
        wrong["crv"] = "P-256".into();
        wrong.as_object_mut().unwrap().remove("d");
        assert!(from_jwk(&wrong.to_string()).is_err());
        assert!(from_jwk("{").is_err());
    }
}
