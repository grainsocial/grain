//! Moderating private accounts' spaces, and close friends', as
//! conversations are moderated ([`crate::moderation`], docs/chat.md's
//! "Moderation"): what is done about a record in one is Grain's own,
//! never its labeler's, as a label anyone may query would say the record
//! exists.
//!
//! - A report names a record there (`social.grain.actor.defs#privateRecordRef`,
//!   its `at:space/` URI), taken only from an account the space shows to
//!   ([`Kind::sees`]), of a record Grain holds, shown or not; it is kept
//!   with the record, and for a gallery the photos it places
//!   ([`KEPT_PHOTOS`] at most), as Grain holds them then, so that its
//!   author deleting it erases nothing a moderator needs.
//! - An admin takes down a record (`#privateRecordRef`), an account's
//!   records there or the space whole (`#privateSpaceRef`), by
//!   `private_takedown` or `friends_takedown` alone, which every read of
//!   the space leaves out ([`Kind::shown`]); resolving a report of a
//!   record takes it down so.

use super::Kind;
use crate::index::Index;
use crate::xrpc::Failure;
use atproto::space::{SpaceRecordUri, SpaceRef};
use axum::http::StatusCode;
use serde_json::{Value, json};

/// A record in a private account's space, as a report or a takedown names
/// it.
pub const RECORD_REF: &str = "social.grain.actor.defs#privateRecordRef";

/// A private account's space, or an account's records in it, as a
/// takedown names it.
pub const SPACE_REF: &str = "social.grain.actor.defs#privateSpaceRef";

/// The most photos of a reported gallery its report keeps.
pub const KEPT_PHOTOS: usize = 100;

/// The record `uri` names, if it names one in a private account's space
/// or a close friends', and which.
pub fn named(uri: &str) -> Option<(Kind, SpaceRecordUri)> {
    let at = SpaceRecordUri::parse(uri).ok()?;
    Some((Kind::of(&at.space)?, at))
}

/// The private account's space, or the close friends', `uri` names, if it
/// names one, and which.
pub fn space_named(uri: &str) -> Option<(Kind, SpaceRef)> {
    let space = SpaceRef::parse(uri).ok()?;
    Some((Kind::of(&space)?, space))
}

/// `at`'s URI, as the index builds it ([`crate::index::private::record_uri`]).
pub fn uri_of(at: &SpaceRecordUri) -> String {
    format!("{}/{}/{}/{}", at.space, at.author, at.collection, at.rkey)
}

/// What in a private account's space an admin's `subject` names, as
/// its takedowns keep it: a record (`#privateRecordRef`) by its URI, an
/// account's records there (`#privateSpaceRef` naming an `author`) by its
/// DID, or the space (`#privateSpaceRef`) by its URI; as `(the space's
/// kind, its account, what)`. None for a subject of another kind.
pub fn subject(subject: &Value) -> Result<Option<(Kind, String, String)>, Failure> {
    match subject["$type"].as_str() {
        Some(RECORD_REF) => {
            let at = named(subject["uri"].as_str().unwrap_or_default());
            let why = "a privateRecordRef names a record's at:space/ URI in a private account's space or a close friends'";
            let (kind, at) = at.ok_or_else(|| Failure::invalid(why))?;
            Ok(Some((kind, at.space.authority.clone(), uri_of(&at))))
        }
        Some(SPACE_REF) => {
            let space = space_named(subject["space"].as_str().unwrap_or_default());
            let why = "a privateSpaceRef names the at:space/ URI of a private account's space or a close friends'";
            let (kind, space) = space.ok_or_else(|| Failure::invalid(why))?;
            let account = space.authority.clone();
            match subject.get("author") {
                None => Ok(Some((kind, account, space.to_string()))),
                Some(author) => match author.as_str().filter(|d| atproto::syntax::is_did(d)) {
                    Some(did) => Ok(Some((kind, account, did.to_string()))),
                    None => Err(Failure::invalid("a privateSpaceRef's author is a did")),
                },
            }
        }
        _ => Ok(None),
    }
}

/// A report naming a record no space shows its reporter, or that Grain
/// does not hold: the same either way, so that a report says nothing of
/// what a space holds to one it does not show to.
fn not_found() -> Failure {
    let why = "Grain shows you no such record";
    Failure::new(StatusCode::BAD_REQUEST, "RecordNotFound", why)
}

/// What `by`'s report of the record `subject` (`#privateRecordRef`) is
/// about: `(its URI, its author, it and the photos of a gallery as a JSON
/// array)`. Refused unless its space shows to `by` and Grain holds the
/// record, shown or not.
pub fn reported(
    index: &Index,
    by: &str,
    subject: &Value,
) -> Result<(String, String, String), Failure> {
    let cid = subject.get("cid");
    let cid_ok = cid.is_none_or(|c| c.as_str().is_some_and(atproto::lexicon::is_cid_string));
    let at = named(subject["uri"].as_str().unwrap_or_default());
    let why = "a privateRecordRef names a record's at:space/ URI in a private account's space or a close friends', and a valid cid if any";
    let (kind, at) = at.filter(|_| cid_ok).ok_or_else(|| Failure::invalid(why))?;
    let account = at.space.authority.as_str();
    if !index.sees_private(kind, account, Some(by))? {
        return Err(not_found());
    }
    let held = index.private_held(kind, account, &at.author, &at.collection, &at.rkey)?;
    let held = held.ok_or_else(not_found)?;
    let uri = uri_of(&at);
    let view = |uri: &str, cid: &str, value: &Value, reported: bool| json!({"uri": uri, "cid": cid, "author": at.author, "value": value, "reported": reported});
    let value: Value = serde_json::from_str(&held.value).unwrap_or_default();
    let mut kept = vec![view(&uri, &held.cid, &value, true)];
    if at.collection == "social.grain.gallery" {
        let mine = index.read(|db| crate::index::private::mine(db, kind, account, &at.author))?;
        let photo = |rkey: &str| format!("{}/{}/social.grain.photo/{rkey}", at.space, at.author);
        let placed: Vec<&str> = mine
            .iter()
            .filter(|(c, _, v)| c == "social.grain.gallery.item" && v["gallery"] == uri.as_str())
            .filter_map(|(_, _, v)| v["item"].as_str())
            .collect();
        let photos = mine
            .iter()
            .filter(|(c, k, _)| c == "social.grain.photo" && placed.contains(&photo(k).as_str()))
            .take(KEPT_PHOTOS);
        for (_, rkey, value) in photos {
            let held = index.private_held(kind, account, &at.author, "social.grain.photo", rkey)?;
            let cid = held.map(|h| h.cid).unwrap_or_default();
            kept.push(view(&photo(rkey), &cid, value, false));
        }
    }
    Ok((uri, at.author.clone(), Value::from(kept).to_string()))
}

/// Whether an admin took down what `uri` names in a private account's
/// space or a close friends', as `com.atproto.admin.getSubjectStatus`
/// answers: a record Grain holds (`#privateRecordRef`), or the space
/// (`#privateSpaceRef`); as `(the subject, applied)`.
pub fn status(index: &Index, uri: &str) -> Result<(Value, bool), Failure> {
    if let Some((kind, at)) = named(uri) {
        let account = at.space.authority.as_str();
        let held = index.private_held(kind, account, &at.author, &at.collection, &at.rkey)?;
        let held = held.ok_or_else(|| {
            let why = format!("the index holds no record at {uri}");
            Failure::new(StatusCode::BAD_REQUEST, "RecordNotFound", why)
        })?;
        let uri = uri_of(&at);
        let applied = index.private_taken_down(kind, account, &uri)?;
        return Ok((
            json!({"$type": RECORD_REF, "uri": uri, "cid": held.cid}),
            applied,
        ));
    }
    let why = "uri names no private account's space, nor a close friends'";
    let (kind, space) = space_named(uri).ok_or_else(|| Failure::invalid(why))?;
    let named = space.to_string();
    let applied = index.private_taken_down(kind, &space.authority, &named)?;
    Ok((json!({"$type": SPACE_REF, "space": named}), applied))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: &str = "at:space/did:plc:a/social.grain.actor.private/self";

    #[test]
    fn a_subject_is_a_record_an_accounts_records_or_a_space() {
        let uri = format!("{SPACE}/did:plc:b/social.grain.comment/3l2fhtq5xwk2a");
        let record = json!({"$type": RECORD_REF, "uri": uri});
        let found = subject(&record).unwrap();
        let private = |what: &str| Some((Kind::Private, "did:plc:a".to_string(), what.to_string()));
        assert_eq!(found, private(&uri));
        let theirs = json!({"$type": SPACE_REF, "space": SPACE, "author": "did:plc:b"});
        let found = subject(&theirs).unwrap();
        assert_eq!(found, private("did:plc:b"));
        let whole = json!({"$type": SPACE_REF, "space": SPACE});
        let found = subject(&whole).unwrap();
        assert_eq!(found, private(SPACE));
        let friends = "at:space/did:plc:a/social.grain.closeFriends/self";
        let theirs = json!({"$type": SPACE_REF, "space": friends});
        let found = subject(&theirs).unwrap();
        let whole = (Kind::CloseFriends, "did:plc:a".into(), friends.into());
        assert_eq!(found, Some(whole));
        let other = json!({"$type": "com.atproto.admin.defs#repoRef", "did": "did:plc:a"});
        assert_eq!(subject(&other).unwrap(), None);
        let convo = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a";
        for wrong in [
            json!({"$type": RECORD_REF, "uri": SPACE}),
            json!({"$type": SPACE_REF, "space": convo}),
            json!({"$type": SPACE_REF, "space": SPACE, "author": 1}),
        ] {
            assert!(subject(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn status_names_a_private_record_or_space() {
        let index = Index::memory().unwrap();
        let at = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a";
        assert_eq!(status(&index, at).unwrap_err().error, "InvalidRequest");
        let (found, applied) = status(&index, SPACE).unwrap();
        assert_eq!(found, json!({"$type": SPACE_REF, "space": SPACE}));
        assert!(!applied);
    }
}
