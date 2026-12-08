//! Private accounts, as docs/private.md has them: an account whose
//! galleries, photos and stories only the followers it approves see, each
//! a permissioned space of type `social.grain.actor.private` ([`KIND`]),
//! keyed `self`, on the account's own PDS, its authority the account: a
//! memberspace publishing its member list, whose members are the followers
//! it approved, reading and writing, Grain's appview, reading, and Grain's
//! moderation account, writing its labels.
//!
//! grain-serve is a member, and reads each space under its own DID
//! ([`crate::spaces::member`]), keeping a copy of what counts there in the
//! index apart from the public tables ([`sync`],
//! [`crate::index::private`]): the account's galleries, items, photos,
//! their EXIF and its stories ([`OWN`]), and its members' favorites and
//! comments of those ([`REACTIONS`]). Whether an account is private is
//! [`crate::index::private::private`]'s, behind HUD's `privateAccounts`
//! flag ([`crate::flags::PRIVATE_ACCOUNTS`]).
//!
//! Following one is a request until the account puts the follower in its
//! member list: `social.grain.graph.getFollowRequests` lists them
//! ([`crate::read::graph::get_follow_requests`]), and
//! `social.grain.graph.denyFollowRequest` denies one
//! ([`crate::graph::deny_follow_request`]).
//!
//! An account's data in private spaces goes with
//! `social.grain.server.getAccountDeletionPlan`
//! ([`crate::gallery::private_deletion_plan`]), a private gallery with
//! `social.grain.gallery.getDeletionPlan`; reports and takedowns of what a
//! space holds are Grain's own ([`moderation`]).

pub mod moderation;
pub mod sync;

/// A private account's space type.
pub const KIND: &str = "social.grain.actor.private";

/// The key of the one space of [`KIND`] an account has.
pub const KEY: &str = "self";

/// What only the account writes there that counts: its galleries, their
/// items, its photos, their EXIF and its stories.
pub const OWN: &[&str] = &[
    "social.grain.gallery",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.photo.exif",
    "social.grain.story",
];

/// What any member who may write writes there that counts, of a record in
/// the same space: favorites and comments.
pub const REACTIONS: &[&str] = &["social.grain.favorite", "social.grain.comment"];

/// Every collection read of each writer there.
pub const READ: &[&str] = &[
    "social.grain.gallery",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.photo.exif",
    "social.grain.story",
    "social.grain.favorite",
    "social.grain.comment",
];
