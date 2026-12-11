//! Permissioned spaces through grain-serve, against the reference PDS:
//! whether an account's PDS is found to serve them, which decides who may
//! post into a group's members-only pool; groups, read from their group
//! host ([`groups`]); one-to-one conversations, read as a member under
//! grain-serve's own DID ([`chat`]); and private accounts, read so too
//! ([`private`]).

use crate::{net, site};

#[path = "chat/mod.rs"]
mod chat;
#[path = "groups/mod.rs"]
mod groups;
#[path = "private/mod.rs"]
mod private;

use site::{Writer, local_site};

const SUPPORT: &str = "/xrpc/social.grain.server.getSpaceSupport";

#[tokio::test]
async fn a_pds_is_found_to_serve_spaces() {
    let site = local_site().await;
    let account = net::account().await;
    let me = Writer::new(&site, &account).await;
    let bearer = me.bearer(grain_serve::spaces::support::GET).await;
    let headers = [("authorization", bearer.as_str())];
    let (status, found) = site.served.get_headed(SUPPORT, &headers).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["supported"], true, "{found}");
    assert_eq!(found["pds"], net::net().pds.trim_end_matches('/'));
    assert_eq!(found["missing"], serde_json::json!([]));
    // A world with no moderation account names none.
    assert_eq!(found["moderators"], serde_json::json!([]), "{found}");
    assert!(found.get("moderation").is_none(), "{found}");
    let path = format!("{SUPPORT}?force=true");
    let (status, again) = site.served.get_headed(&path, &headers).await;
    assert_eq!(status, 200, "{again}");
    assert_ne!(again["checkedAt"], found["checkedAt"], "asked again");
    let path = format!("{SUPPORT}?force=yes");
    let (status, refused) = site.served.get_headed(&path, &headers).await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
    let (status, refused) = site.served.get(SUPPORT).await;
    assert_eq!(status, 401, "{refused}");
}
