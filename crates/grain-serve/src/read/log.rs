//! `social.grain.getLog`: what is addressed to the viewer that changed
//! since a cursor, as the index logged it to them ([`crate::index::log`]):
//! hints for a client to read its screens and counts again, never their
//! content.

use super::{Params, Reader};
use crate::index::log::{Entry, Kind, log};
use crate::xrpc::Failure;
use serde_json::{Value, json};

/// An entry as the lexicon has it: its `$type`, `rev`, and what it is
/// about, a conversation's `convo`, a notification's `uri` and `reason`,
/// or a private account's space's account, `did`.
fn entry(e: Entry) -> Value {
    let mut out = json!({ "$type": e.kind.def(), "rev": e.rev.to_string() });
    let about = match e.kind {
        Kind::Notification => "uri",
        Kind::Space => "did",
        _ => "convo",
    };
    if let Some(subject) = e.subject {
        out[about] = subject.into();
    }
    if let Some(author) = e.author {
        out["author"] = author.into();
    }
    if let Some(reason) = e.reason {
        out["reason"] = reason.into();
    }
    if e.deleted {
        out["deleted"] = true.into();
    }
    out
}

/// `social.grain.getLog`.
pub fn get_log(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let viewer = r.signed_in()?;
    let after = match p.get("cursor") {
        None => None,
        Some(cursor) => Some(
            cursor
                .parse()
                .map_err(|_| Failure::invalid("malformed cursor"))?,
        ),
    };
    let log = log(r.db, viewer, after, p.limit())?;
    let logs: Vec<Value> = log.entries.into_iter().map(entry).collect();
    let mut out = json!({ "logs": logs, "cursor": log.cursor.to_string() });
    if log.gap {
        out["gap"] = true.into();
    }
    Ok(out)
}
