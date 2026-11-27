//! Permissioned spaces through grain-serve, against the reference PDS on
//! the spaces alpha: whether an account's PDS is found to serve them,
//! which decides who may post into a group's members-only pool; and
//! groups, read from their group host ([`groups`]).

#[path = "../../grain/tests/common/mod.rs"]
mod net;

mod common;
mod groups;
mod web;

use grain::oauth;
use grain::session::Grant;
use reqwest::header::COOKIE;
use web::{Jar, site};

const SUPPORT: &str = "/xrpc/social.grain.server.getSpaceSupport";

#[tokio::test]
async fn a_pds_is_found_to_serve_spaces() {
    if !net::spaces() {
        return;
    }
    let site = site().await;
    let account = net::account().await;
    let mut jar = Jar::default();
    site.log_in(&mut jar, &account).await;
    let kept = site.index.web_session(&account.did).unwrap().unwrap();
    let asked = match &kept.session.grant {
        Grant::OAuth { asked, .. } => asked.clone(),
        Grant::Password { .. } => None,
    };
    assert_eq!(asked.as_deref(), Some(oauth::SCOPE));

    let cookie = jar.header();
    let headers = [(COOKIE.as_str(), cookie.as_str())];
    let (status, found) = site.served.get_headed(SUPPORT, &headers).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["supported"], true, "{found}");
    assert_eq!(found["pds"], net::net().pds.trim_end_matches('/'));
    assert_eq!(found["missing"], serde_json::json!([]));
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
