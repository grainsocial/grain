//! The apps' OAuth client against the reference PDS: its metadata, an
//! app logging in at its own PDS as the client it names, and calling
//! grain-serve through that PDS ([`grain_serve::apps`]).

#[path = "../../grain/tests/common/mod.rs"]
mod net;

mod common;
mod site;

use atproto_client::oauth::{Authorize, Credentials};
use grain_serve::apps;
use serde_json::{Value, json};
use site::{approve, site};

#[tokio::test]
async fn the_apps_client_is_a_native_public_one() {
    let site = site().await;
    let res = reqwest::Client::new()
        .get(format!("{}{}", site.served.base, apps::APP_METADATA))
        .send()
        .await
        .unwrap();
    let doc: Value = res.json().await.unwrap();
    let did = site.app.did.clone().unwrap();
    let scheme = apps::app_scheme(&site.url);
    assert_eq!(
        doc["client_id"],
        format!("{}{}", site.url, apps::APP_METADATA)
    );
    assert_eq!(doc["application_type"], "native");
    assert_eq!(doc["token_endpoint_auth_method"], "none");
    assert_eq!(doc["dpop_bound_access_tokens"], true);
    assert!(doc.get("jwks").is_none() && doc.get("jwks_uri").is_none());
    assert_eq!(
        doc["redirect_uris"],
        json!([format!("{scheme}:{}", apps::APP_CALLBACK)])
    );
    let registered: Vec<&str> = doc["scope"].as_str().unwrap().split(' ').collect();
    for scope in apps::app_scope(&did).split(' ') {
        assert!(registered.contains(&scope), "{scope}");
    }
}

/// An app's login, as the apps make one: at the account's own PDS, as the
/// public client [`apps::APP_METADATA`] names, coming back under the
/// app's scheme; then a write to that PDS, and this server told of it and
/// asked for the account's preferences, each through the PDS's
/// `atproto-proxy`, as the account. The server is `did:web:localhost`
/// with its port ([`site::local_site`]), which the PDS proxies to.
#[tokio::test]
async fn an_app_logs_in_at_its_pds_and_calls_through_it() {
    let site = site::local_site().await;
    let account = net::account().await;
    let did = site.app.did.clone().unwrap();
    let ctx = &site.app.ctx;
    let id = format!("{}{}", site.url, apps::APP_METADATA);
    let client = grain::oauth::client(ctx, &id, Credentials::None);
    let redirect = format!("{}:{}", apps::app_scheme(&site.url), apps::APP_CALLBACK);
    let scope = apps::app_scope(&did);
    let ask = Authorize {
        redirect_uri: &redirect,
        scope: &scope,
        ..Authorize::default()
    };
    let url = client.authorize(&account.handle, &ask).await.unwrap().url;
    let back = approve(&account, "", &url).await;
    let back = reqwest::Url::parse(&back).unwrap();
    assert_eq!(
        format!("{}:{}", back.scheme(), back.path()),
        redirect,
        "{back}"
    );
    let me = client
        .callback(back.query().unwrap())
        .await
        .unwrap()
        .session;
    assert_eq!(me.did, account.did);

    let mut proxied = reqwest::header::HeaderMap::new();
    let appview = format!("{did}{}", grain_serve::did::APPVIEW);
    proxied.insert("atproto-proxy", appview.parse().unwrap());
    let http = reqwest::Client::builder()
        .default_headers(proxied)
        .build()
        .unwrap();
    let pds = grain::telemetry::xrpc(ctx.http.clone(), &me.pds);
    let through = grain::telemetry::xrpc(http, &me.pds);
    let auth = client.auth(&me).unwrap();

    let follow = json!({
        "$type": "social.grain.graph.follow",
        "subject": "did:plc:bob",
        "createdAt": "2026-10-31T12:00:00.000Z",
    });
    let input =
        json!({"repo": me.did, "collection": "social.grain.graph.follow", "record": follow});
    let wrote: Value = pds
        .procedure("com.atproto.repo.createRecord", Some(&input), Some(&auth))
        .await
        .unwrap();
    let uri = wrote["uri"].as_str().unwrap();
    let told: Value = through
        .procedure(
            "social.grain.sync.refreshRecords",
            Some(&json!({ "uris": [uri] })),
            Some(&auth),
        )
        .await
        .unwrap();
    assert_eq!(
        told,
        json!({"records": [{"uri": uri, "cid": wrote["cid"]}]})
    );

    let prefs: Value = through
        .query("social.grain.actor.getPreferences", &[], Some(&auth))
        .await
        .unwrap();
    assert!(prefs.is_object(), "{prefs}");
}

#[tokio::test]
async fn a_server_with_no_public_url_names_no_client() {
    let served = common::served().await;
    let res = reqwest::get(format!("{}{}", served.base, apps::APP_METADATA))
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 501);
}
