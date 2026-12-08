//! Where a client fetches the images records name: grain's imgproxy CDN,
//! each path signed as imgproxy checks it, or Bluesky's CDN where grain
//! has none of its own.
//!
//! A signed URL is `<url>/<signature>/<preset>/plain/<did>/<cid>`, the
//! signature the URL-safe, unpadded base64 of HMAC-SHA256 under the key,
//! of the salt and then the path after it. The key and salt are hex, as
//! imgproxy takes them (`IMGPROXY_KEY`, `IMGPROXY_SALT`).
//!
//! A browser's URL ends in `.jpg`, past what is signed: Bunny varies the
//! type it keeps a copy in (AVIF or JPEG, as `Accept` asks) only on a path
//! that ends as an image's name does, and the origin strips it before
//! imgproxy checks the signature. Whatever it ends in, imgproxy answers
//! the type `Accept` takes. An OpenGraph twin's URL ends bare: it is
//! JPEG whatever is asked.
//!
//! A picture in a permissioned space, a group's or a private account's,
//! which no CDN can fetch, is drawn by
//! grain-serve itself ([`crate::spaces::picture`]), at a URL it signs for a
//! while ([`Cdn::space_url`]).

use anyhow::{Context, bail};
use atproto::blob::BlobRef;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The size an image is drawn at: an imgproxy preset, by the names
/// Bluesky's CDN gives them too, and the widths of a photo's ladder,
/// which Bluesky's CDN has not: there, [`SMALL`] is drawn as [`THUMBNAIL`]
/// and [`LARGE`] and [`PANORAMA`] as [`FULLSIZE`].
pub const AVATAR: &str = "avatar";
pub const AVATAR_THUMBNAIL: &str = "avatar_thumbnail";
/// A photo 640 pixels wide, for grids and small screens.
pub const SMALL: &str = "w640";
pub const THUMBNAIL: &str = "feed_thumbnail";
/// A photo 1440 pixels wide, for stories and dense screens.
pub const LARGE: &str = "w1440";
pub const FULLSIZE: &str = "feed_fullsize";
/// A panorama, a photo wider than 2:1, fit within 6000 by 1000 pixels:
/// as tall as a carousel pans it, which [`FULLSIZE`]'s 2000 box would
/// shrink to a sliver. Drawn for panoramas alone ([`is_panorama`]).
pub const PANORAMA: &str = "panorama";

/// Whether a photo of `aspect_ratio` (`{ width, height }`) is a panorama,
/// wider than 2:1, which a carousel pans across and [`PANORAMA`] draws.
pub fn is_panorama(aspect_ratio: &Value) -> bool {
    let side = |k: &str| aspect_ratio[k].as_f64().filter(|n| *n > 0.0);
    side("width")
        .zip(side("height"))
        .is_some_and(|(w, h)| w > 2.0 * h)
}

/// The same sizes for what grain-serve draws itself, the OpenGraph cards
/// and what the classifiers show Clef: each its namesake's twin in
/// imgproxy's `IMGPROXY_PRESETS`, kept JPEG (`ext:jpeg`) whatever a
/// browser's would become, as the `image` crate here reads no AVIF.
/// Bluesky's CDN, which has no such presets, draws their namesakes.
pub const AVATAR_OG: &str = "avatar_og";
pub const THUMBNAIL_OG: &str = "feed_thumbnail_og";
pub const FULLSIZE_OG: &str = "feed_fullsize_og";

/// Every preset grain signs a URL at: all an image may be cached at.
pub const PRESETS: &[&str] = &[
    AVATAR,
    AVATAR_THUMBNAIL,
    SMALL,
    THUMBNAIL,
    LARGE,
    FULLSIZE,
    PANORAMA,
    AVATAR_OG,
    THUMBNAIL_OG,
    FULLSIZE_OG,
];

/// Where blob URLs point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cdn {
    signing: Option<Signing>,
    spaces: Option<Spaces>,
}

/// Where grain-serve draws the pictures of groups' spaces, and the key it
/// signs their URLs with.
#[derive(Debug, Clone, PartialEq)]
struct Spaces {
    url: String,
    key: Vec<u8>,
}

/// How long a signed picture URL of a space lasts at least: each is good
/// to the end of the hour after the one it was signed in, so a page drawn
/// again within the hour names the same URL.
const SPACE_HOUR: u64 = 60 * 60;

#[derive(Debug, Clone, PartialEq)]
struct Signing {
    url: String,
    key: Vec<u8>,
    salt: Vec<u8>,
}

impl Cdn {
    /// grain's CDN at `url`, signed with `key` and `salt`, in hex; with
    /// no `url`, Bluesky's.
    pub fn new(url: Option<&str>, key: Option<&str>, salt: Option<&str>) -> anyhow::Result<Cdn> {
        let Some(url) = url else {
            return Ok(Cdn::default());
        };
        let (Some(key), Some(salt)) = (key, salt) else {
            bail!("--cdn needs GRAIN_CDN_KEY and GRAIN_CDN_SALT");
        };
        let key = hex(key).context("GRAIN_CDN_KEY is not hex")?;
        let salt = hex(salt).context("GRAIN_CDN_SALT is not hex")?;
        let url = url.trim_end_matches('/').to_string();
        Ok(Cdn {
            signing: Some(Signing { url, key, salt }),
            spaces: None,
        })
    }

    /// This CDN, with the pictures of spaces drawn at `url`, their
    /// URLs signed under a key made from `secret`.
    pub fn with_spaces(mut self, url: &str, secret: &[u8]) -> Cdn {
        let key = hmac_sha256(secret, &[b"grain-serve space pictures"]).to_vec();
        let url = url.trim_end_matches('/').to_string();
        self.spaces = Some(Spaces { url, key });
        self
    }

    /// The URL, signed until a while from now, of the picture `cid` that
    /// `repo` holds in `authority`'s space `kind`: a group's (`meta` or
    /// `pool`) or a private account's (`private`); none where this server
    /// draws none.
    pub fn space_url(&self, authority: &str, kind: &str, repo: &str, cid: &str) -> Option<String> {
        let spaces = self.spaces.as_ref()?;
        let now = grain::keys::now_secs();
        let until = (now / SPACE_HOUR + 2) * SPACE_HOUR;
        let path = format!("{authority}/{kind}/{repo}/{cid}/{until}");
        let mac = URL_SAFE_NO_PAD.encode(hmac_sha256(&spaces.key, &[path.as_bytes()]));
        Some(format!(
            "{}{}/{path}/{mac}",
            spaces.url,
            crate::spaces::picture::PREFIX
        ))
    }

    /// Whether `mac` signs `path` (`authority/kind/repo/cid/until`) as
    /// [`Cdn::space_url`] does.
    pub fn space_signed(&self, path: &str, mac: &str) -> bool {
        let Some(spaces) = &self.spaces else {
            return false;
        };
        let want = URL_SAFE_NO_PAD.encode(hmac_sha256(&spaces.key, &[path.as_bytes()]));
        // As long as each other: no early return on the first difference.
        want.len() == mac.len()
            && want
                .bytes()
                .zip(mac.bytes())
                .fold(0, |d, (a, b)| d | (a ^ b))
                == 0
    }

    /// Whether these are grain's own CDN's URLs, which it may warm and
    /// purge ([`crate::edge`]), rather than Bluesky's.
    pub fn own(&self) -> bool {
        self.signing.is_some()
    }

    /// The URL of the blob `blob`, a record's blob ref, in `did`'s repo,
    /// drawn at `preset`; none where it is no blob ref.
    pub fn url(&self, did: &str, blob: &Value, preset: &str) -> Option<String> {
        let blob = BlobRef::from_json(blob)?;
        Some(self.at(did, &blob.cid.to_string(), preset))
    }

    /// The URL of the blob `cid` in `did`'s repo, drawn at `preset`.
    pub fn at(&self, did: &str, cid: &str, preset: &str) -> String {
        match &self.signing {
            Some(s) => {
                let path = format!("/{preset}/plain/{did}/{cid}");
                let mac = hmac_sha256(&s.key, &[&s.salt, path.as_bytes()]);
                let ext = if preset.ends_with("_og") { "" } else { ".jpg" };
                format!("{}/{}{path}{ext}", s.url, URL_SAFE_NO_PAD.encode(mac))
            }
            None => {
                let preset = match preset.strip_suffix("_og").unwrap_or(preset) {
                    SMALL => THUMBNAIL,
                    LARGE | PANORAMA => FULLSIZE,
                    preset => preset,
                };
                format!("https://cdn.bsky.app/img/{preset}/plain/{did}/{cid}@jpeg")
            }
        }
    }

    /// Every URL the CDN may keep the blob `cid` in `did`'s repo at,
    /// drawn at `preset`: [`Cdn::at`]'s, and a browser's as it was signed
    /// before it ended in `.jpg`.
    pub fn cached_at(&self, did: &str, cid: &str, preset: &str) -> Vec<String> {
        let url = self.at(did, cid, preset);
        match url.strip_suffix(".jpg") {
            Some(bare) => vec![bare.to_string(), url],
            None => vec![url],
        }
    }
}

/// HMAC-SHA256 (RFC 2104) of `parts`, one after another, under `key`.
pub(crate) fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let mut inner = Sha256::new_with_prefix(pad(0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new_with_prefix(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn hex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = text
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect();
    let digits = digits.filter(|d| d.len() % 2 == 0)?;
    Some(digits.chunks(2).map(|p| (p[0] << 4) | p[1]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A raw CID, as a blob's is.
    const CID: &str = "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";

    fn blob() -> Value {
        json!({"$type": "blob", "ref": {"$link": CID}, "mimeType": "image/jpeg", "size": 1})
    }

    #[test]
    fn hmac_is_rfc_4231s() {
        let hex = |b: [u8; 32]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        // Test cases 2 and 6: a short key, and one longer than a block.
        let mac = hmac_sha256(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            hex(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let mac = hmac_sha256(
            &[0xaa; 131],
            &[b"Test Using Larger Than Block-Size Key - Hash Key First"],
        );
        assert_eq!(
            hex(mac),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn urls_are_signed_as_imgproxy_checks_them() {
        // imgproxy's own example: key "secret", salt "hello".
        let cdn = Cdn::new(
            Some("https://cdn.grain.social/"),
            Some("736563726574"),
            Some("68656c6c6f"),
        )
        .unwrap();
        let url = cdn.url("did:plc:alice", &blob(), AVATAR).unwrap();
        let path = format!("/avatar/plain/did:plc:alice/{CID}");
        let mac = hmac_sha256(b"secret", &[b"hello", path.as_bytes()]);
        let sig = URL_SAFE_NO_PAD.encode(mac);
        assert_eq!(url, format!("https://cdn.grain.social/{sig}{path}.jpg"));
        assert_eq!(cdn.url("did:plc:alice", &json!({"cid": "x"}), AVATAR), None);
        assert!(cdn.own());
        // A twin preset is signed by its own name.
        let og = cdn.at("did:plc:alice", "bafkreiblob", AVATAR_OG);
        assert!(
            og.ends_with("/avatar_og/plain/did:plc:alice/bafkreiblob"),
            "{og}"
        );
        assert_ne!(og.replace("avatar_og", "avatar"), url);
        // The CDN may keep a browser's at its bare URL too, from before
        // it was named; a twin, only at its own.
        let bare = url.strip_suffix(".jpg").unwrap().to_string();
        let cached = cdn.cached_at("did:plc:alice", CID, AVATAR);
        assert_eq!(cached, [bare, url]);
        assert_eq!(
            cdn.cached_at("did:plc:alice", "bafkreiblob", AVATAR_OG),
            [og]
        );
    }

    #[test]
    fn with_no_cdn_of_its_own_bluesky_draws_them() {
        let cdn = Cdn::new(None, None, None).unwrap();
        assert_eq!(cdn, Cdn::default());
        assert!(!cdn.own());
        assert_eq!(
            cdn.url("did:plc:alice", &blob(), THUMBNAIL).unwrap(),
            format!("https://cdn.bsky.app/img/feed_thumbnail/plain/did:plc:alice/{CID}@jpeg")
        );
        // Bluesky's has no twins: their namesakes draw them.
        assert_eq!(
            cdn.at("did:plc:alice", "bafkreiblob", FULLSIZE_OG),
            "https://cdn.bsky.app/img/feed_fullsize/plain/did:plc:alice/bafkreiblob@jpeg"
        );
        // Nor the ladder's widths: the nearest of theirs draw them.
        let at = |preset| cdn.at("did:plc:alice", "bafkreiblob", preset);
        assert_eq!(at(SMALL), at(THUMBNAIL));
        assert_eq!(at(LARGE), at(FULLSIZE));
        assert_eq!(at(PANORAMA), at(FULLSIZE));
        assert!(at(AVATAR_THUMBNAIL).contains("/img/avatar_thumbnail/"));
    }

    /// A panorama is a photo wider than 2:1; 2:1 itself, a tall one, and
    /// one whose ratio says no sides are not.
    #[test]
    fn a_panorama_is_wider_than_two_to_one() {
        let is = |v: Value| is_panorama(&v);
        assert!(is(serde_json::json!({ "width": 5500, "height": 1000 })));
        assert!(!is(serde_json::json!({ "width": 2000, "height": 1000 })));
        assert!(!is(serde_json::json!({ "width": 1000, "height": 5500 })));
        assert!(!is(serde_json::json!({ "width": 5500, "height": 0 })));
        assert!(!is(serde_json::json!({ "width": 5500 })));
    }

    #[test]
    fn a_cdn_needs_its_key_and_salt_in_hex() {
        let url = Some("https://cdn.grain.social");
        let why = |key, salt| Cdn::new(url, key, salt).unwrap_err().to_string();
        assert_eq!(
            why(Some("00"), None),
            "--cdn needs GRAIN_CDN_KEY and GRAIN_CDN_SALT"
        );
        assert_eq!(why(Some("0g"), Some("00")), "GRAIN_CDN_KEY is not hex");
        assert_eq!(why(Some("00"), Some("000")), "GRAIN_CDN_SALT is not hex");
    }
}
