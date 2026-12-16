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
//! An account's close friends are a space made the same way, of type
//! `social.grain.closeFriends` ([`CLOSE_FRIENDS`]), as docs/close-friends.md
//! has them: the stories it shares with the people on its list alone, and
//! their favorites and comments of those. Its list is its member list:
//! each friend a member writing and not reading, so Grain's appview is its
//! only reader. It is read, kept, shown, moderated and deleted by the code
//! that does a private account's, which takes which of the two it is
//! ([`Kind`]): what differs is what counts there ([`Kind::own`]), who is
//! one of its people ([`Kind::counts`]) and whom it shows to
//! ([`Kind::sees`]), behind HUD's `closeFriends` flag
//! ([`crate::flags::CLOSE_FRIENDS`]).
//!
//! An account's data in these spaces goes with
//! `social.grain.server.getAccountDeletionPlan`
//! ([`crate::gallery::private_deletion_plan`]), a private gallery with
//! `social.grain.gallery.getDeletionPlan`; reports and takedowns of what a
//! space holds are Grain's own ([`moderation`]).

pub mod moderation;
pub mod sync;

use crate::index::chat::Member;
use atproto::space::SpaceRef;

/// A private account's space type.
pub const KIND: &str = "social.grain.actor.private";

/// An account's close friends' space type.
pub const CLOSE_FRIENDS: &str = "social.grain.closeFriends";

/// The key of the one space of each [`Kind`] an account has.
pub const KEY: &str = "self";

/// What only a private account writes in its space that counts: its
/// galleries, their items, its photos, their EXIF and its stories.
pub const OWN: &[&str] = &[
    "social.grain.gallery",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.photo.exif",
    "social.grain.story",
];

/// A story's collection, all an account writes in its close friends'
/// space that counts.
const STORIES: &[&str] = &["social.grain.story"];

/// What any member who may write writes there that counts, of a record in
/// the same space: favorites and comments.
pub const REACTIONS: &[&str] = &["social.grain.favorite", "social.grain.comment"];

/// Every collection read of each writer in a private account's space.
pub const READ: &[&str] = &[
    "social.grain.gallery",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.photo.exif",
    "social.grain.story",
    "social.grain.favorite",
    "social.grain.comment",
];

/// Every collection read of each writer in a close friends' space.
const READ_OF_FRIENDS: &[&str] = &[
    "social.grain.story",
    "social.grain.favorite",
    "social.grain.comment",
];

/// Which space of an account's own, keyed [`KEY`], grain-serve reads as a
/// member and shows of its own accord: the one that makes it a private
/// account, or its close friends'. The index keeps each kind in tables of
/// its own ([`crate::index::private`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// `social.grain.actor.private`: what the account posts while private,
    /// for the followers it approved.
    Private,
    /// `social.grain.closeFriends`: the stories the account shares with
    /// its close friends alone.
    CloseFriends,
}

impl Kind {
    /// Each of them.
    pub const ALL: [Kind; 2] = [Kind::Private, Kind::CloseFriends];

    /// Its space type.
    pub fn nsid(self) -> &'static str {
        match self {
            Kind::Private => KIND,
            Kind::CloseFriends => CLOSE_FRIENDS,
        }
    }

    /// What its tables' names start with, and what a signed URL of a
    /// picture or clip in it names it by ([`crate::cdn`]).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Private => "private",
            Kind::CloseFriends => "friends",
        }
    }

    /// The kind a signed URL names `name`, if it names one.
    pub fn named(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The kind `space` is, if it is an account's own of either.
    pub fn of(space: &SpaceRef) -> Option<Kind> {
        let kind = Kind::ALL.into_iter().find(|kind| space.kind == kind.nsid());
        kind.filter(|_| space.skey == KEY)
    }

    /// The space of this kind of the account `did`.
    pub fn space(self, did: &str) -> SpaceRef {
        SpaceRef {
            authority: did.to_string(),
            kind: self.nsid().to_string(),
            skey: KEY.to_string(),
        }
    }

    /// The field of a view that names the space what it draws is in: a
    /// private account's as `space`, as published, a close friends' apart
    /// from it.
    pub fn field(self) -> &'static str {
        match self {
            Kind::Private => "space",
            Kind::CloseFriends => "closeFriendsSpace",
        }
    }

    /// What only the account writes there that counts.
    pub fn own(self) -> &'static [&'static str] {
        match self {
            Kind::Private => OWN,
            Kind::CloseFriends => STORIES,
        }
    }

    /// Every collection read of each writer there.
    pub fn read(self) -> &'static [&'static str] {
        match self {
            Kind::Private => READ,
            Kind::CloseFriends => READ_OF_FRIENDS,
        }
    }

    /// Whether `member`, whom `account`'s member list names, is one of
    /// the space's people: in a private account's, each it names; in a
    /// close friends', the account and its friends, those writing and not
    /// reading. Anyone else it names there, as another app it lets read,
    /// is no friend, and nothing of theirs counts.
    pub fn counts(self, account: &str, member: &Member) -> bool {
        self == Kind::Private || member.did == account || (member.write && !member.read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_known_by_its_space_and_its_name() {
        for kind in Kind::ALL {
            let space = kind.space("did:plc:a");
            assert_eq!(Kind::of(&space), Some(kind));
            assert_eq!(Kind::named(kind.name()), Some(kind));
            assert!(
                kind.read()
                    .iter()
                    .all(|c| { kind.own().contains(c) || REACTIONS.contains(c) })
            );
        }
        let friends = Kind::CloseFriends.space("did:plc:a");
        assert_eq!(
            friends.to_string(),
            "at:space/did:plc:a/social.grain.closeFriends/self"
        );
        assert_eq!(Kind::named("pool"), None);
        let convo = SpaceRef {
            skey: "3l2fhtq5xwk2a".into(),
            ..friends
        };
        assert_eq!(Kind::of(&convo), None, "keyed otherwise");
        assert_eq!(
            (Kind::Private.field(), Kind::CloseFriends.field()),
            ("space", "closeFriendsSpace")
        );
    }

    #[test]
    fn a_close_friends_people_are_the_account_and_those_writing_only() {
        let member = |did: &str, read, write| Member {
            did: did.into(),
            read,
            write,
        };
        let (a, b) = ("did:plc:a", "did:plc:b");
        let friends = Kind::CloseFriends;
        assert!(friends.counts(a, &member(a, true, true)));
        assert!(friends.counts(a, &member(b, false, true)));
        assert!(!friends.counts(a, &member(b, true, true)), "a reader");
        assert!(!friends.counts(a, &member(b, false, false)));
        assert!(Kind::Private.counts(a, &member(b, true, false)));
    }
}
