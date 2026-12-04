//! The service a group's members reach its host at: the host's DID and
//! [`FRAGMENT`], which a member's own PDS proxies their calls to
//! (`atproto-proxy`) as they ask to join, cancel, leave or report there.
//! The views name it beside each group (`host`), so each call goes to the
//! group's own host, wherever it runs.
//!
//! A group's DID document names its host only as its PDS, a URL. The host
//! names its own DID (`com.atproto.server.describeServer`), and that DID's
//! document must name the same URL as its `#atgrp` service: a server that
//! says it is another's DID is not taken at its word, or a group's PDS
//! could have its members' calls sent, with their service tokens, to a
//! service it is not.
//!
//! What is found is kept by host for [`KEPT_FOR`], as many groups share
//! one; a host that cannot be asked keeps what was last found of it.

use crate::App;
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Mutex;

/// The fragment of the service group hosts answer their members' calls
/// at, as group-host's own DID document names it.
pub const FRAGMENT: &str = "#atgrp";

/// How long what was found of a host is taken as it stands, in seconds.
pub const KEPT_FOR: u64 = 60 * 60;

/// What the hosts' services were found to be, by the host's URL: the
/// service, and when it was found.
#[derive(Default)]
pub struct Hosts(Mutex<HashMap<String, (String, u64)>>);

impl Hosts {
    /// The service of the group host at `host`, a group's PDS URL, as
    /// found within [`KEPT_FOR`], else found now ([`find`]); one found
    /// before where it cannot be found now.
    pub async fn service(&self, app: &App, host: &str) -> Result<String> {
        let host = host.trim_end_matches('/');
        let now = grain::keys::now_secs();
        let kept = self.0.lock().unwrap().get(host).cloned();
        if let Some((service, at)) = &kept
            && now.saturating_sub(*at) < KEPT_FOR
        {
            return Ok(service.clone());
        }
        match find(app, host).await {
            Ok(service) => {
                let found = (service.clone(), now);
                self.0.lock().unwrap().insert(host.to_string(), found);
                Ok(service)
            }
            Err(e) => kept.map(|(service, _)| service).ok_or(e),
        }
    }
}

/// The service of the group host at `host`: the DID it names itself,
/// with [`FRAGMENT`], if that DID's document names `host` there.
async fn find(app: &App, host: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Described {
        did: String,
    }
    let xrpc = grain::telemetry::xrpc(app.ctx.guarded.clone(), host);
    let nsid = "com.atproto.server.describeServer";
    let described: Described = xrpc.query(nsid, &[], None).await?;
    let doc = app.ctx.resolver.document(&described.did).await?;
    named(&described.did, &doc, host)
}

/// `did`'s service at [`FRAGMENT`], if `doc`, its document, names `host`
/// there.
fn named(did: &str, doc: &serde_json::Value, host: &str) -> Result<String> {
    if !atproto::syntax::is_did(did) {
        bail!("{host} names itself {did:?}, no DID");
    }
    let at = atproto::did::service(doc, FRAGMENT);
    match at.as_deref() == Some(host.trim_end_matches('/')) {
        true => Ok(format!("{did}{FRAGMENT}")),
        false => Err(anyhow!("{did} names {at:?} as its {FRAGMENT}, not {host}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(atgrp: &str) -> serde_json::Value {
        json!({"id": "did:web:groups.test", "service": [
            {"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": "https://groups.test"},
            {"id": "#atgrp", "type": "AtgrpGroupHost", "serviceEndpoint": atgrp},
        ]})
    }

    #[test]
    fn a_host_is_its_service_only_where_its_did_names_it() {
        let (did, host) = ("did:web:groups.test", "https://groups.test");
        let at = |doc: &serde_json::Value, host: &str| named(did, doc, host).ok();
        let service = Some(format!("{did}#atgrp"));
        assert_eq!(at(&doc("https://groups.test/"), host), service);
        assert_eq!(at(&doc(host), "https://groups.test/"), service);
        // The DID is another server's, or names no group host.
        assert_eq!(at(&doc("https://other.test"), host), None);
        assert_eq!(at(&json!({"id": did, "service": []}), host), None);
        let refused = named("groups.test", &doc(host), host).unwrap_err();
        assert!(refused.to_string().contains("no DID"), "{refused}");
    }
}
