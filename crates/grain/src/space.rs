//! Permissioned spaces, as grain names those of groups.
//!
//! A space is `at:space/<authority>/<type>/<skey>` ([`SpaceRef`]), and a
//! record in one `at:space/<authority>/<type>/<skey>/<author>/<collection>/<rkey>`
//! ([`SpaceRecordUri`]): its authority is the account it is anchored on,
//! and each member who writes there has a repo of their own inside it, on
//! their own PDS. A group's spaces are run by its group host (`org.atgrp`),
//! which grain-serve reads with a session as the group an admin approved;
//! a member writes their own records into a group's pool at their own PDS.

use atproto::space::{SpaceRecordUri, SpaceRef};

/// A group's members-only pool's space type (`social.grain.group.pool`):
/// one a group, keyed `self`, anchored on the group, where each member
/// writes their own galleries, favorites and comments.
pub const POOL: &str = "social.grain.group.pool";

/// A group's members space on its group host (`org.atgrp`): its roles,
/// memberships, rules and labels, which only its members, and the sessions
/// as the group they approved, may read.
pub const MEMBERS: &str = "org.atgrp.members";

/// A group's meta space on its group host: its `about` and `config`,
/// which anyone may read.
pub const META: &str = "org.atgrp.meta";

/// A group's forum on redth.at (`at.redth.forum`): one a group, keyed
/// `self`, anchored on the group, where each member writes their own
/// posts (`at.redth.forum.post`), comments and votes, and the group its
/// topics and labels. redth.at's, which Grain reads to show a group's
/// posts with pictures beside its galleries.
pub const FORUM: &str = "at.redth.forum";

/// A post in a group's forum, by its author.
pub const FORUM_POST: &str = "at.redth.forum.post";

/// The space of type `kind` keyed `self` on `group`.
pub fn space(group: &str, kind: &str) -> SpaceRef {
    SpaceRef {
        authority: group.to_string(),
        kind: kind.to_string(),
        skey: "self".to_string(),
    }
}

/// A group's pool.
pub fn pool(group: &str) -> String {
    space(group, POOL).to_string()
}

/// A group's members space.
pub fn members(group: &str) -> String {
    space(group, MEMBERS).to_string()
}

/// A group's meta space.
pub fn meta(group: &str) -> String {
    space(group, META).to_string()
}

/// A group's forum.
pub fn forum(group: &str) -> String {
    space(group, FORUM).to_string()
}

/// The URI of `author`'s record `rkey` of `collection` in `space`.
pub fn record(space: &SpaceRef, author: &str, collection: &str, rkey: &str) -> String {
    SpaceRecordUri {
        space: space.clone(),
        author: author.to_string(),
        collection: collection.to_string(),
        rkey: rkey.to_string(),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_are_named() {
        assert_eq!(
            pool("did:plc:g"),
            "at:space/did:plc:g/social.grain.group.pool/self"
        );
        assert_eq!(
            members("did:plc:g"),
            "at:space/did:plc:g/org.atgrp.members/self"
        );
        assert_eq!(meta("did:plc:g"), "at:space/did:plc:g/org.atgrp.meta/self");
        assert_eq!(forum("did:plc:g"), "at:space/did:plc:g/at.redth.forum/self");
        let rule = record(
            &space("did:plc:g", MEMBERS),
            "did:plc:g",
            "org.atgrp.rule",
            "3k",
        );
        assert_eq!(
            rule,
            "at:space/did:plc:g/org.atgrp.members/self/did:plc:g/org.atgrp.rule/3k"
        );
        assert!(SpaceRecordUri::parse(&rule).is_ok());
    }
}
