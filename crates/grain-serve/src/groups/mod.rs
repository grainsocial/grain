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
//! where its galleries are members-only, its pool: each member's
//! galleries, photos, items, favorites and comments there, and the
//! group's labels on them. Its admins' requests to join come from
//! `org.atgrp.listJoinRequests`, where the session was granted it. A group
//! not connected shows its profile alone, as its meta space gives it to
//! anyone.
//!
//! Each credential registers grain-serve to be told of its space's changes
//! (`notify`, [`notify`]), and is renewed before it lapses, ten minutes
//! on; a slow read of every group catches anything missed. The queries
//! answer from the index alone ([`crate::read::group`]).
//!
//! A group's galleries are connected one of two ways:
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
pub mod image;
pub mod notify;
pub mod session;
pub mod space;
pub mod sync;

use crate::App;
use crate::login::Waiting;
use atproto::space::SpaceRef;
use atproto_client::oauth::Client;
use axum::Router;
use axum::routing::{get, post};
use grain::crypto::P256Key;
use grain::env::Ctx;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The space type of a group's members-only pool.
pub use grain::space::POOL;

/// The key ID, in `oauth_key`, of the secret grain-serve signs its URLs of
/// groups' pictures and its notify tokens with, which nobody else sees.
pub const KID: &str = "groups";

/// Locks by key, each held while one task does what may not be done twice
/// at once: a group's read, or its session's refresh.
#[derive(Default)]
struct Locks(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

impl Locks {
    fn of(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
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
    /// grain-serve as a confidential client of group hosts, its
    /// connections waiting in `waiting`.
    pub client: Client,
    waiting: Arc<Waiting>,
    /// The client's key, which its metadata publishes.
    key: P256Key,
    /// What signs each notify registration's token ([`notify::token`]).
    secret: Vec<u8>,
    refreshing: Locks,
    reading: Locks,
    /// The credentials held, by space.
    credentials: Mutex<HashMap<String, space::Credential>>,
}

impl Groups {
    /// Groups reached at `url`, as the client `key` signs for, asking
    /// hosts as `ctx` does, its notify tokens signed under a key made from
    /// `secret`.
    pub fn new(ctx: &Ctx, url: &str, key: P256Key, secret: &[u8]) -> Groups {
        let url = url.trim_end_matches('/').to_string();
        let id = format!("{url}{}", connect::METADATA);
        let waiting = Arc::new(Waiting::default());
        let client = crate::login::confidential(ctx, &id, &key, waiting.clone());
        Groups {
            site: url.clone(),
            browser: url.clone(),
            url,
            client: client.expect("a P-256 key signs a client's assertions"),
            waiting,
            key,
            secret: crate::cdn::hmac_sha256(secret, &[b"grain-serve group notices"]).to_vec(),
            refreshing: Locks::default(),
            reading: Locks::default(),
            credentials: Mutex::new(HashMap::new()),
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
        let held = self.credentials.lock().unwrap();
        held.get(space).map(|c| c.expires)
    }

    /// Forgets the credentials held for `group`'s spaces.
    fn forget_credentials(&self, group: &str) {
        let theirs = |space: &str| SpaceRef::parse(space).is_ok_and(|s| s.authority == group);
        let mut held = self.credentials.lock().unwrap();
        held.retain(|space, _| !theirs(space));
    }
}

/// `router` with the pictures of groups' spaces ([`image`]), connecting a
/// group ([`connect`]), and hearing of its spaces ([`notify`]).
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router
        .route(image::PATH, get(image::picture))
        .route(connect::METADATA, get(connect::client_metadata))
        .route(connect::PATH, get(connect::connect))
        .route(connect::CALLBACK, get(connect::callback))
        .route(
            &format!("/xrpc/{}", notify::CONFIRM),
            post(notify::confirm_registration),
        )
        .route(
            &format!("/xrpc/{}", notify::UPDATE),
            post(notify::notify_space_update),
        )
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
