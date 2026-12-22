//! The links on a profile (`social.grain.actor.profile`'s `links`), as
//! Bluesky's appview shows a profile's: Edit profile refuses the links
//! left out here as they are written, but any client can write a record.

use serde_json::{Value, json};

/// The most links a profile shows, as its lexicon holds.
const MOST: usize = 10;

/// General-purpose URL shorteners, which hide where a link goes, as
/// Bluesky's app lists them (`src/features/profileLinks/providers.ts`) and
/// HUD's links field refuses them
/// (`web/renderer/src/tree/compose/links.ts`). A brand's own short links
/// (youtu.be, amzn.to) lead only to that brand, so are not here.
const SHORTENERS: &[&str] = &[
    "aceimg.in",
    "acel.me",
    "adf.ly",
    "bit.ly",
    "bitly.com",
    "bl.ink",
    "buff.ly",
    "clck.ru",
    "cutt.ly",
    "fc-lc.xyz",
    "goo.gl",
    "goto.now",
    "is.gd",
    "link2.fm",
    "ln.run",
    "lnk.ua",
    "lnkd.in",
    "n9.cl",
    "onlylinks.cc",
    "ow.ly",
    "psee.io",
    "rb.gy",
    "rebrand.ly",
    "rg.by",
    "s.id",
    "short.do",
    "short.gy",
    "shorten.as",
    "shorten.ee",
    "shorten.is",
    "shorten.so",
    "shorten.tv",
    "shorten.world",
    "shorter.me",
    "shortn.icu",
    "shorturl.at",
    "shorturl.lt",
    "shorturl.ly",
    "slicedrve.in",
    "slnt.to",
    "smarturl.lt",
    "smarturl.my",
    "sprl.me",
    "sw.run",
    "t.co",
    "t.ly",
    "tiny.cc",
    "tinyurl.com",
    "urlr.me",
    "v.gd",
    "vdey.in",
    "videy.at",
    "videy.lt",
    "videy.my",
    "x.gd",
    "zig.ht",
];

/// Whether `host` is a URL shortener's or under one's, never a lookalike's.
fn shortened(host: &str) -> bool {
    SHORTENERS.iter().any(|s| {
        host.strip_suffix(s)
            .is_some_and(|under| under.is_empty() || under.ends_with('.'))
    })
}

/// The links of a profile's `links` that are shown
/// (`social.grain.actor.defs#linkView`), in its order; none where it has
/// none to show.
pub fn shown(links: &Value) -> Option<Value> {
    let shown: Vec<Value> = links
        .as_array()?
        .iter()
        .filter_map(|link| {
            let url = link["url"].as_str()?;
            let parsed = reqwest::Url::parse(url).ok()?;
            let host = parsed.host_str().filter(|_| parsed.scheme() == "https")?;
            if shortened(host) {
                return None;
            }
            let domain = host.strip_prefix("www.").unwrap_or(host);
            let mut view = json!({ "url": url, "domain": domain });
            let title = link["title"].as_str().map(str::trim);
            if let Some(title) = title.filter(|t| !t.is_empty()) {
                view["title"] = title.into();
            }
            Some(view)
        })
        .take(MOST)
        .collect();
    (!shown.is_empty()).then_some(shown.into())
}
