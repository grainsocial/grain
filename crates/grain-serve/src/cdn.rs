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
//! while ([`Cdn::space_url`]); and a story's clip, until Bunny Stream
//! plays it, streamed by grain-serve ([`crate::clip`]) at one signed under
//! the same key ([`Cdn::clip_url`]). Such a picture is drawn as it was put
//! there, or, asked for at a width of the ladder ([`Cdn::space_url_sized`]),
//! as a JPEG [`SMALL`]'s 640 or [`LARGE`]'s 1440 pixels wide where it is
//! wider, as imgproxy would draw it.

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

/// A story's clip's overlay, its text and stickers on a transparent image
/// drawn over the clip as it plays: imgproxy's `story_overlay` preset,
/// kept WebP (`ext:webp`), alpha and all, whatever is asked, its URL ending
/// bare as a twin's does. Bluesky's CDN draws it as a fullsize PNG.
pub const STORY_OVERLAY: &str = "story_overlay";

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
    STORY_OVERLAY,
];

/// Whether a URL drawn at `preset` ends bare, as one of a type whatever is
/// asked: an OpenGraph twin's (JPEG) or an overlay's (WebP).
fn bare(preset: &str) -> bool {
    preset.ends_with("_og") || preset == STORY_OVERLAY
}

/// Where blob URLs point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cdn {
    signing: Option<Signing>,
    spaces: Option<Spaces>,
    videos: Option<Videos>,
}

/// Where stories' clips play from, Bunny Stream's CDN for its library, and
/// the key its URLs are signed with: its pull zone's token authentication
/// key, as Bunny's advanced token authentication takes one.
#[derive(Clone, PartialEq)]
struct Videos {
    url: String,
    key: String,
}

impl std::fmt::Debug for Videos {
    /// The CDN, never the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Videos").field("url", &self.url).finish()
    }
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

/// When a URL signed now lapses, in seconds since 1970: the end of the
/// hour after this one ([`SPACE_HOUR`]).
fn until() -> u64 {
    (grain::keys::now_secs() / SPACE_HOUR + 2) * SPACE_HOUR
}

/// What a clip's signature is made under before its path, so that no
/// signature of a space's picture is one of a clip's, nor the other way.
const CLIP: &[u8] = b"story-clip/";

/// Whether `mac` is `want`, URL-safe base64, compared in as long as each
/// other takes: no early return on the first difference.
fn same(want: &[u8], mac: &str) -> bool {
    let want = URL_SAFE_NO_PAD.encode(want);
    want.len() == mac.len()
        && want
            .bytes()
            .zip(mac.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0
}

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
            videos: None,
        })
    }

    /// This CDN, with stories' clips played from Bunny Stream's CDN at
    /// `url`, their URLs signed with its token authentication `key`.
    pub fn with_videos(mut self, url: &str, key: &str) -> Cdn {
        let url = url.trim_end_matches('/').to_string();
        self.videos = Some(Videos {
            url,
            key: key.to_string(),
        });
        self
    }

    /// The URLs a client plays the video `guid` from, at Bunny Stream's
    /// CDN: its HLS playlist and, where it has one, its MP4 `mp4` (as
    /// `play_720p.mp4`), each signed until a while from now with a token
    /// for the video's own directory, written in the path, so that the
    /// playlist's segments, named beside it, go with it. None where this
    /// server plays no clips.
    pub fn video_urls(&self, guid: &str, mp4: Option<&str>) -> Option<(String, Option<String>)> {
        self.video_urls_until(guid, mp4, until())
    }

    fn video_urls_until(
        &self,
        guid: &str,
        mp4: Option<&str>,
        until: u64,
    ) -> Option<(String, Option<String>)> {
        let videos = self.videos.as_ref()?;
        let dir = format!("/{guid}/");
        // Bunny's advanced token: HMAC-SHA256 of the path signed (the
        // directory), the expiry, and the parameters signed, `token_path`
        // alone, as `key=value`.
        let signed = format!("{dir}{until}token_path={dir}");
        let mac = hmac_sha256(videos.key.as_bytes(), &[signed.as_bytes()]);
        let token = format!("HS256-{}", URL_SAFE_NO_PAD.encode(mac));
        let path: String = dir
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                b => format!("%{b:02X}"),
            })
            .collect();
        let base = format!(
            "{}/bcdn_token={token}&token_path={path}&expires={until}{dir}",
            videos.url
        );
        let file = mp4.map(|mp4| format!("{base}{mp4}"));
        Some((format!("{base}playlist.m3u8"), file))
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
    /// `repo` holds in `authority`'s space `kind`: a group's (`meta`,
    /// `pool` or `forum`) or a private account's (`private`); none where
    /// this server draws none. It is drawn as it was put there; see
    /// [`Cdn::space_url_sized`] for a smaller copy.
    pub fn space_url(&self, authority: &str, kind: &str, repo: &str, cid: &str) -> Option<String> {
        self.space_url_sized(authority, kind, repo, cid, None)
    }

    /// [`Cdn::space_url`], asking for the picture `width` pixels wide
    /// (`?w=`) where it is wider: at a width of the ladder,
    /// [`crate::spaces::picture::WIDTHS`], it is drawn so, as JPEG, and at
    /// any other as the original. The width is not signed: whoever holds
    /// the URL may ask for any.
    pub fn space_url_sized(
        &self,
        authority: &str,
        kind: &str,
        repo: &str,
        cid: &str,
        width: Option<u32>,
    ) -> Option<String> {
        let spaces = self.spaces.as_ref()?;
        let path = format!("{authority}/{kind}/{repo}/{cid}/{}", until());
        let mac = URL_SAFE_NO_PAD.encode(hmac_sha256(&spaces.key, &[path.as_bytes()]));
        let prefix = crate::spaces::picture::PREFIX;
        let url = format!("{}{prefix}/{path}/{mac}", spaces.url);
        Some(match width {
            Some(w) => format!("{url}?w={w}"),
            None => url,
        })
    }

    /// Whether `mac` signs `path` (`authority/kind/repo/cid/until`) as
    /// [`Cdn::space_url`] does.
    pub fn space_signed(&self, path: &str, mac: &str) -> bool {
        let Some(spaces) = &self.spaces else {
            return false;
        };
        same(&hmac_sha256(&spaces.key, &[path.as_bytes()]), mac)
    }

    /// The URL, signed until a while from now, at which grain-serve
    /// streams the clip `cid` of `did`'s story `rkey` ([`crate::clip`]):
    /// a public one (`kind` `public`), or one in its private account's
    /// space (`private`); none where this server draws no pictures of
    /// spaces, whose address and key it shares.
    pub fn clip_url(&self, kind: &str, did: &str, rkey: &str, cid: &str) -> Option<String> {
        self.clip_url_until(kind, did, rkey, cid, until())
    }

    /// [`Cdn::clip_url`], signed until `until`, in seconds since 1970.
    pub fn clip_url_until(
        &self,
        kind: &str,
        did: &str,
        rkey: &str,
        cid: &str,
        until: u64,
    ) -> Option<String> {
        let spaces = self.spaces.as_ref()?;
        let path = format!("{kind}/{did}/{rkey}/{cid}/{until}");
        let mac = hmac_sha256(&spaces.key, &[CLIP, path.as_bytes()]);
        let mac = URL_SAFE_NO_PAD.encode(mac);
        Some(format!(
            "{}{}/{path}/{mac}",
            spaces.url,
            crate::clip::PREFIX
        ))
    }

    /// Whether `mac` signs `path` (`kind/did/rkey/cid/until`) as
    /// [`Cdn::clip_url`] does.
    pub fn clip_signed(&self, path: &str, mac: &str) -> bool {
        let Some(spaces) = &self.spaces else {
            return false;
        };
        same(&hmac_sha256(&spaces.key, &[CLIP, path.as_bytes()]), mac)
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
                let ext = if bare(preset) { "" } else { ".jpg" };
                format!("{}/{}{path}{ext}", s.url, URL_SAFE_NO_PAD.encode(mac))
            }
            None => {
                let (preset, ext) = match preset.strip_suffix("_og").unwrap_or(preset) {
                    SMALL => (THUMBNAIL, "jpeg"),
                    LARGE | PANORAMA => (FULLSIZE, "jpeg"),
                    STORY_OVERLAY => (FULLSIZE, "png"),
                    preset => (preset, "jpeg"),
                };
                format!("https://cdn.bsky.app/img/{preset}/plain/{did}/{cid}@{ext}")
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

    /// A clip's URLs are signed as Bunny's own signer signs a directory
    /// token (BunnyWay/BunnyCDN.TokenAuthentication's `sign_url`, with
    /// `is_directory` and `path_allowed` the video's directory), so that
    /// the playlist's segments beside it pass with it.
    #[test]
    fn clips_are_signed_as_bunny_signs_a_directory() {
        const GUID: &str = "0a1b2c3d-0000-4000-8000-00000000abcd";
        assert_eq!(Cdn::default().video_urls(GUID, None), None);
        let cdn = Cdn::default().with_videos(
            "https://vz-test.b-cdn.net/",
            "4742a81b-bf15-42fe-8b1c-8fcb9024c550",
        );
        let (playlist, file) = cdn
            .video_urls_until(GUID, Some("play_720p.mp4"), 1798765200)
            .unwrap();
        let base = format!(
            "https://vz-test.b-cdn.net/bcdn_token=HS256-fDYWkhs7rvYZfMVI3oKsdBD0MHsxogaB_mKv2bKDqb4&token_path=%2F{GUID}%2F&expires=1798765200/{GUID}/"
        );
        assert_eq!(playlist, format!("{base}playlist.m3u8"));
        assert_eq!(file, Some(format!("{base}play_720p.mp4")));
        // Good to the end of the hour after this one.
        let (now, _) = cdn.video_urls(GUID, None).unwrap();
        let until: u64 = now.split("&expires=").nth(1).unwrap()[..10]
            .parse()
            .unwrap();
        let left = until - grain::keys::now_secs();
        assert!((SPACE_HOUR..=2 * SPACE_HOUR).contains(&left), "{left}");
        // Its key is never shown.
        assert!(!format!("{cdn:?}").contains("4742a81b"), "{cdn:?}");
    }

    /// An overlay is drawn bare, as WebP whatever is asked; on Bluesky's
    /// CDN, as a fullsize PNG, keeping its alpha.
    #[test]
    fn an_overlay_keeps_its_alpha() {
        let cdn = Cdn::new(Some("https://cdn.grain.social"), Some("00"), Some("00")).unwrap();
        let url = cdn.at("did:plc:alice", CID, STORY_OVERLAY);
        assert!(
            url.ends_with(&format!("/story_overlay/plain/did:plc:alice/{CID}")),
            "{url}"
        );
        assert_eq!(cdn.cached_at("did:plc:alice", CID, STORY_OVERLAY), [url]);
        assert!(PRESETS.contains(&STORY_OVERLAY));
        assert_eq!(
            Cdn::default().at("did:plc:alice", CID, STORY_OVERLAY),
            format!("https://cdn.bsky.app/img/feed_fullsize/plain/did:plc:alice/{CID}@png")
        );
    }

    /// A clip grain-serve streams is signed under the spaces' key, for a
    /// while, its signature none of a space's picture's of the same path;
    /// with no spaces, none is signed and none holds.
    #[test]
    fn a_clip_s_url_is_signed_apart_from_pictures() {
        assert_eq!(
            Cdn::default().clip_url("public", "did:plc:a", "s", CID),
            None
        );
        assert!(!Cdn::default().clip_signed("public/did:plc:a/s/c/1", "x"));
        let cdn = Cdn::default().with_spaces("https://grain.test/", b"k");
        let url = cdn.clip_url("public", "did:plc:a", "s1", CID).unwrap();
        let rest = url.strip_prefix("https://grain.test/story-clip/").unwrap();
        let (path, mac) = rest.rsplit_once('/').unwrap();
        assert!(
            path.starts_with(&format!("public/did:plc:a/s1/{CID}/")),
            "{path}"
        );
        assert!(cdn.clip_signed(path, mac));
        assert!(!cdn.space_signed(path, mac));
        assert!(!cdn.clip_signed(&path.replace("public", "private"), mac));
        let until: u64 = path.rsplit('/').next().unwrap().parse().unwrap();
        let left = until - grain::keys::now_secs();
        assert!((SPACE_HOUR..=2 * SPACE_HOUR).contains(&left), "{left}");
    }

    /// A space's picture asked for at a width is the URL signed for its
    /// original, the width past what is signed; with no spaces, none.
    #[test]
    fn a_space_s_picture_is_asked_for_at_a_width_past_its_signature() {
        let sized = |cdn: &Cdn, w| cdn.space_url_sized("did:plc:g", "pool", "did:plc:m", CID, w);
        assert_eq!(sized(&Cdn::default(), Some(640)), None);
        let cdn = Cdn::default().with_spaces("https://grain.test/", b"k");
        let url = sized(&cdn, Some(640)).unwrap();
        let signed = url.strip_suffix("?w=640").unwrap();
        assert_eq!(sized(&cdn, None).unwrap(), signed);
        let rest = signed
            .strip_prefix("https://grain.test/group-picture/")
            .unwrap();
        let (path, mac) = rest.rsplit_once('/').unwrap();
        assert!(path.starts_with(&format!("did:plc:g/pool/did:plc:m/{CID}/")));
        assert!(cdn.space_signed(path, mac));
    }
}
