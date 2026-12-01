//! The server answers atproto's health check with its version, and its
//! DID document, and a method it does not serve as XRPC refuses one.

mod common;

use serde_json::json;

#[tokio::test]
async fn the_did_document_names_its_services_at_the_public_url() {
    let ctx = || grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
    let mut app = grain_serve::App::bare(ctx());
    app.did = Some("did:web:grain.test%3A8443".into());
    let s = common::served_app(app).await;
    let (status, doc) = s.get("/.well-known/did.json").await;
    assert_eq!(status, 200);
    let at = "https://grain.test:8443";
    assert_eq!(
        doc,
        json!({
            "@context": ["https://www.w3.org/ns/did/v1"],
            "id": "did:web:grain.test%3A8443",
            "service": [
                {"id": "#grain_appview", "type": "GrainAppView", "serviceEndpoint": at},
                {"id": "#atproto_labeler", "type": "AtprotoLabeler", "serviceEndpoint": at},
                {"id": "#mention_search", "type": "MentionSearchService", "serviceEndpoint": at},
            ],
        })
    );
    // A page on any site may read it.
    let res = reqwest::get(format!("{}/.well-known/did.json", s.base))
        .await
        .unwrap();
    assert_eq!(res.headers()["access-control-allow-origin"], "*");
    // A server with no public URL has no DID, and so no document.
    let (status, _) = common::served().await.get("/.well-known/did.json").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn health_names_the_version() {
    let s = common::served().await;
    let (status, body) = s.get("/xrpc/_health").await;
    assert_eq!(status, 200);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn queries_say_they_vary_by_who_asks_and_other_routes_do_not() {
    let s = common::served().await;
    let (_, answered, _) = s.get_answered("/xrpc/_health", &[]).await;
    let anyones = (vec!["authorization", "cookie"], None);
    assert_eq!(common::caching(&answered), anyones);
    let (_, answered, _) = s.get_answered("/oauth/session", &[]).await;
    assert_eq!(common::caching(&answered), (vec![], None));
}

#[tokio::test]
async fn a_method_not_served_is_not_implemented() {
    let s = common::served().await;
    for (status, body) in [
        s.get("/xrpc/social.grain.nothing").await,
        s.post("/xrpc/social.grain.nothing", &serde_json::json!({}))
            .await,
    ] {
        assert_eq!(status, 501);
        assert_eq!(body["error"], "MethodNotImplemented");
    }
}
