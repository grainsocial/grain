//! What reads leave out, written once: every query a read runs builds its
//! filters from these.
//!
//! - An account an admin took down, or whose host says it is gone, is
//!   shown to no one ([`shown`]).
//! - A record carrying a label that hides ([`HIDDEN_LABELS`]) is left out
//!   of lists, from grain's labeler ([`unhidden`]) or its author
//!   ([`unhidden_by_author`]), though one asked for by its URI still
//!   answers, with its labels, for the client to warn of; but not one an
//!   admin took down ([`not_taken_down`]), which answers no one, nor one
//!   an open report holds while a person decides ([`unheld`]), as a
//!   known-CSAM match does ([`crate::csam`]).
//! - Accounts that block each other see nothing of one another
//!   ([`unblocked`]), and one the viewer muted is left out of feeds and
//!   lists of content ([`unmuted`]), as is a gallery in the pool of a
//!   group they muted, from feeds ([`unmuted_groups`]), but not of lists
//!   of who follows or favorited whom: a mute hides what someone says,
//!   not that they are there.
//! - A gallery or story labelled as adult content or nudity is left out
//!   of feeds and lists where the viewer's content filters hide it
//!   ([`unfiltered`]): adult content for anyone who did not turn it on, or
//!   is signed out. Asked for by its URI it still answers, with its
//!   labels, for the client to cover.
//!
//! The viewer is a parameter, bound as NULL for no one: `did = NULL` holds
//! for no row, so the same SQL leaves out nothing for a caller who did not
//! say who they are, but the adult content their filters would have let
//! them turn on.

use crate::index::preferences::CONTENT_FILTERS;
use crate::index::schema::honoured_stands;
pub use crate::index::schema::{HIDDEN_LABELS, not_taken_down, shown, unheld, unhidden};

/// SQL that holds where neither the account `did` nor `viewer` blocks
/// the other.
pub fn unblocked(did: &str, viewer: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM block WHERE did = {viewer} AND subject = {did})
         AND NOT EXISTS (SELECT 1 FROM block WHERE did = {did} AND subject = {viewer})"
    )
}

/// SQL that holds where `viewer` has not muted the account `did`.
pub fn unmuted(did: &str, viewer: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM mute WHERE did = {viewer} AND subject = {did})")
}

/// SQL that holds where the gallery `g` is in the public pool of no group
/// `viewer` muted: by a submission of its author's, a member of the group,
/// that the group did not take down ([`super::group::pooled`]), as one
/// naming another's gallery puts it in no group.
pub fn unmuted_groups(g: &str, viewer: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM group_submission ms JOIN mute mm ON mm.subject = ms.group_did
           WHERE ms.gallery = {g}.uri AND ms.did = {g}.did AND mm.did = {viewer} AND {})",
        super::group::pooled("ms")
    )
}

/// SQL that holds where the record `uri`'s author gave it no self-label
/// that hides. `gore` is not one: its author's word is a content warning,
/// which the viewer's filters decide ([`unfiltered`]).
pub fn unhidden_by_author(uri: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM self_label WHERE uri = {uri} AND val IN ({}))",
        hidden_list()
    )
}

/// The labels a viewer's content filters (`contentFiltersPref`) decide:
/// each its value, the filter's field that sets it, its setting where the
/// viewer set none, and whether it is adult content, hidden while the
/// viewer has adult content off whatever its setting, as Bluesky's
/// moderation does with its `adult` labels.
const FILTERED: [(&str, &str, &str, bool); 5] = [
    ("porn", "porn", "hide", true),
    ("sexual", "sexual", "warn", true),
    ("graphic-media", "graphicMedia", "warn", true),
    ("gore", "graphicMedia", "warn", true),
    ("nudity", "nudity", "warn", false),
];

/// Whether `val` is a label the viewer's content filters decide.
pub fn filtered(val: &str) -> bool {
    FILTERED.iter().any(|(v, ..)| *v == val)
}

/// SQL that holds where the viewer `viewer` (NULL for no one) sees the
/// record `uri` of `author` in a list: theirs, or carrying no label of
/// [`FILTERED`] standing, from grain's labeler on it or on its author's
/// account (as a repeat offender's, [`crate::automatic`]), a labeler
/// grain follows ([`crate::index::schema::honoured_stands`]) or its
/// author, that the viewer's content filters ([`CONTENT_FILTERS`]) hide.
/// Anyone signed out has adult content off.
pub fn unfiltered(uri: &str, author: &str, viewer: &str) -> String {
    let vals = filtered_list();
    // Its own aliases are its own: `{uri}` names a column of the outer
    // query, as `s.uri` of a story, which an inner `s` would shadow.
    let labels = format!(
        "SELECT cf_s.val FROM self_label cf_s WHERE cf_s.uri = {uri} AND cf_s.val IN ({vals})
         UNION ALL
         SELECT cf_l.val FROM label cf_l WHERE cf_l.uri IN ({uri}, {author})
           AND cf_l.val IN ({vals}) AND cf_l.neg = 0 AND NOT EXISTS (SELECT 1 FROM label cf_n
             WHERE cf_n.uri = cf_l.uri AND cf_n.val = cf_l.val AND cf_n.neg = 1
               AND cf_n.cts > cf_l.cts)
         UNION ALL
         SELECT cf_h.val FROM network_label cf_h WHERE cf_h.uri = {uri} AND cf_h.val IN ({vals})
           AND {}",
        honoured_stands("cf_h")
    );
    unfiltered_by(&labels, author, viewer)
}

/// [`unfiltered`], of `r`, a story in a private account's space or a
/// close friends' (a row of the records of `kind`): by the self-labels its
/// record carries, and Grain's own labels on it (`private_content_label`,
/// [`crate::index::classify`]).
pub fn unfiltered_private(kind: crate::private::Kind, r: &str, viewer: &str) -> String {
    let vals = filtered_list();
    let uri = kind.record_uri(r);
    let labels = format!(
        "SELECT json_extract(cf_s.value, '$.val') AS val
           FROM json_each({r}.value, '$.labels.values') cf_s
           WHERE json_extract(cf_s.value, '$.val') IN ({vals})
         UNION ALL
         SELECT cf_l.val FROM private_content_label cf_l WHERE cf_l.uri = {uri}
           AND cf_l.val IN ({vals}) AND {}",
        crate::index::moderation::private_standing("cf_l")
    );
    unfiltered_by(&labels, &format!("{r}.did"), viewer)
}

fn filtered_list() -> String {
    FILTERED.map(|(v, ..)| format!("'{v}'")).join(",")
}

/// SQL that holds where `author` is `viewer`, or none of the values
/// `labels` selects (`val`) is one the viewer's content filters hide.
fn unfiltered_by(labels: &str, author: &str, viewer: &str) -> String {
    let filters = format!(
        "(SELECT value FROM preference WHERE did = {viewer} AND key = '{CONTENT_FILTERS}')"
    );
    let pref = |field: &str| format!("json_extract({filters}, '$.{field}')");
    let adult_off = format!("coalesce({}, 0) = 0", pref("adultContent"));
    let cases: String = FILTERED
        .iter()
        .map(|(val, field, default, adult)| {
            let hides = format!("coalesce({}, '{default}') = 'hide'", pref(field));
            let hides = match adult {
                true => format!("{adult_off} OR {hides}"),
                false => hides,
            };
            format!(" WHEN '{val}' THEN {hides}")
        })
        .collect();
    format!(
        "({author} = {viewer} OR NOT EXISTS (SELECT 1 FROM ({labels}) filtered_label
         WHERE CASE filtered_label.val{cases} END))"
    )
}

/// SQL that holds where the story `uri` of `author` shows to `viewer`
/// (NULL for no one) while the classifiers score it: theirs, or not held,
/// or its hold lapsed ([`crate::index::Index::hold_stories`]).
pub fn unpending(uri: &str, author: &str, viewer: &str) -> String {
    format!(
        "({author} = {viewer} OR NOT EXISTS (SELECT 1 FROM story_hold sh WHERE sh.uri = {uri}
           AND sh.until > strftime('%Y-%m-%dT%H:%M:%fZ', 'now')))"
    )
}

/// SQL that holds where the comment `c` answers no comment since deleted.
pub fn not_orphaned(c: &str) -> String {
    format!("({c}.reply_to IS NULL OR EXISTS (SELECT 1 FROM comment p WHERE p.uri = {c}.reply_to))")
}

fn hidden_list() -> String {
    HIDDEN_LABELS
        .iter()
        .filter(|v| **v != "gore")
        .map(|v| format!("'{v}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// SQL that holds where no label of grain's stands on the subject `uri`,
/// whatever it says, and no report holds it ([`unheld`]): for what can
/// neither blur nor warn, such as a card.
pub fn unlabeled(uri: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM label l WHERE l.uri = {uri} AND l.neg = 0
           AND (l.exp IS NULL OR l.exp > strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
           AND NOT EXISTS (SELECT 1 FROM label n WHERE n.uri = l.uri AND n.val = l.val
             AND (n.cts > l.cts OR (n.cts = l.cts AND n.id > l.id))))
         AND {}",
        unheld(uri)
    )
}
