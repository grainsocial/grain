//! The pictures in permissioned spaces, which no CDN can fetch and no one
//! but a reader of the space may see: a group's avatar in its meta space,
//! the photos of its members-only pool, those of its posts on redth.at in
//! its forum, and those of a private account's space ([`crate::private`]).
//! A view names each by a URL grain-serve signed for a while
//! ([`crate::cdn::Cdn::space_url`]), given only to a viewer the query let
//! read it; this draws the picture behind it, read with a credential for
//! the space (`com.atproto.space.getBlob`) where it is: a group's at its
//! host or its author's PDS ([`crate::groups::space`]), a private
//! account's at its author's PDS as Grain, a member ([`super::member`]);
//! for whoever holds the URL until it lapses. Asked for at a width of the
//! ladder (`?w=`, [`WIDTHS`]), it is drawn that wide as JPEG where it is
//! wider, as imgproxy draws a public photo ([`crate::cdn::SMALL`],
//! [`crate::cdn::LARGE`]), and kept so a while ([`Scaled`]).

use crate::App;
use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};

/// Where the pictures are, before `authority/kind/repo/cid/until/mac`.
pub const PREFIX: &str = "/group-picture";

/// The route.
pub const PATH: &str = "/group-picture/{authority}/{kind}/{repo}/{cid}/{until}/{mac}";

/// The widths a picture is drawn at besides its own: those imgproxy draws
/// a public photo at for grids ([`crate::cdn::SMALL`]) and for full views
/// ([`crate::cdn::LARGE`]).
pub const WIDTHS: [u32; 2] = [640, 1440];

/// How good a picture drawn smaller is kept, of JPEG's 100.
const QUALITY: u8 = 85;

/// How many bytes of pictures drawn smaller are kept, at most.
const KEEP: usize = 64 << 20;

/// What a picture's URL may ask besides its signed path: `w`, the width
/// it is wanted at. Any but one of [`WIDTHS`] asks for the original.
#[derive(Default, serde::Deserialize)]
pub struct Asked {
    w: Option<String>,
}

impl Asked {
    /// The width of [`WIDTHS`] asked for, if one is.
    fn width(&self) -> Option<u32> {
        let w = self.w.as_deref()?.parse().ok()?;
        WIDTHS.contains(&w).then_some(w)
    }
}

/// The file `cid` that `repo` holds in `authority`'s space of `kind`: a
/// group's meta space (`meta`), pool (`pool`) or forum on redth.at
/// (`forum`), or an account's own, a private account's (`private`) or its
/// close friends' (`friends`); none for any other kind. A pool or a forum
/// is read as Grain last read it ([`crate::groups::sync`]): as the group
/// where its session may, else as anyone. The scans against known CSAM
/// read an account's own spaces' pictures so too ([`crate::csam`]).
pub(crate) async fn blob(
    app: &App,
    authority: &str,
    kind: &str,
    repo: &str,
    cid: &str,
) -> Option<Result<(String, Bytes)>> {
    let group = match kind {
        "pool" => crate::groups::pool(authority),
        "meta" => crate::groups::meta(authority),
        "forum" => crate::groups::forum(authority),
        own => {
            let space = crate::private::Kind::named(own)?.space(authority);
            let read = async {
                let reading = super::member::Reading::new(app, &space, &[]).await?;
                reading.blob(repo, cid, atproto_client::xrpc::AT_MOST).await
            };
            return Some(read.await);
        }
    };
    let read = async {
        let reading = crate::groups::space::Reading::new(app, authority).await?;
        let index = app.index.as_ref();
        let heard = match index {
            Some(index) if kind == "pool" => index.heard_pool(authority)?.is_some(),
            Some(index) if kind == "forum" => index.heard_forum(authority)?.is_some(),
            _ => true,
        };
        match heard {
            true => reading.blob(&group, repo, cid).await,
            false => reading.anyone().blob(&group, repo, cid).await,
        }
    };
    Some(read.await)
}

/// The picture a signed URL names, while it lasts, at the width it asks
/// for where it is one of [`WIDTHS`].
pub async fn picture(
    State(app): State<Arc<App>>,
    Path((authority, kind, repo, cid, until, mac)): Path<(
        String,
        String,
        String,
        String,
        u64,
        String,
    )>,
    Query(asked): Query<Asked>,
) -> Response {
    let gone = || (StatusCode::NOT_FOUND, "no such picture").into_response();
    let path = format!("{authority}/{kind}/{repo}/{cid}/{until}");
    if !app.cdn.space_signed(&path, &mac) || until < grain::keys::now_secs() {
        return gone();
    }
    let (mime, bytes) = match blob(&app, &authority, &kind, &repo, &cid).await {
        Some(Ok(got)) => got,
        Some(Err(e)) => {
            tracing::info!(%authority, %kind, %cid, error = %format!("{e:#}"), "a space's picture failed to come");
            return gone();
        }
        None => return gone(),
    };
    if !drawable(&mime) {
        return gone();
    }
    let (mime, bytes) = match asked.width() {
        Some(width) => {
            let key = format!("{authority}/{kind}/{repo}/{cid}/{width}");
            smaller(&SCALED, key, width, (mime, bytes)).await
        }
        None => (mime, bytes),
    };
    let left = until.saturating_sub(grain::keys::now_secs());
    // A member's upload, served from grain-serve's own origin: nothing in
    // it may run, should a browser open it as a page.
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, format!("private, max-age={left}")),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox".into(),
        ),
    ];
    (headers, bytes).into_response()
}

/// Whether a picture of type `mime` is drawn: an image, but not SVG, a
/// document that can carry script.
fn drawable(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    let mime = mime.to_ascii_lowercase();
    mime.starts_with("image/") && mime != "image/svg+xml"
}

/// The pictures drawn smaller lately, kept for every URL that names them:
/// a CID names one file, whoever signed the URL.
static SCALED: LazyLock<Scaled> = LazyLock::new(|| Scaled::new(KEEP));

/// How many pictures are drawn smaller at once: one a core, as each takes
/// one, and each holds the whole picture decoded while it is.
static SCALING: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    tokio::sync::Semaphore::new(cores)
});

/// `original`, a picture's type and bytes, as a JPEG `width` wide, kept in
/// `scaled` under `key` (`authority/kind/repo/cid/width`); `original`
/// itself where it is no wider, or is no picture this server reads.
async fn smaller(
    scaled: &Scaled,
    key: String,
    width: u32,
    original: (String, Bytes),
) -> (String, Bytes) {
    let jpeg = |bytes| ("image/jpeg".to_string(), bytes);
    if let Some(kept) = scaled.get(&key) {
        return jpeg(kept);
    }
    let bytes = original.1.clone();
    let _turn = SCALING.acquire().await.expect("never closed");
    // A decoder that panics on what a member uploaded leaves the original.
    let drawn = tokio::task::spawn_blocking(move || scale(&bytes, width)).await;
    match drawn.ok().flatten() {
        Some(drawn) => {
            let drawn = Bytes::from(drawn);
            scaled.put(key, drawn.clone());
            jpeg(drawn)
        }
        None => original,
    }
}

/// `bytes`, a PNG, JPEG or WebP, as a JPEG `width` pixels wide, its aspect
/// kept, turned as its EXIF orientation says and laid on white where it is
/// clear; none where it is no wider as shown, or is no such picture.
fn scale(bytes: &[u8], width: u32) -> Option<Vec<u8>> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let (w, h) = decoder.dimensions();
    let turned = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let shown = if turned { h } else { w };
    if shown <= width {
        return None;
    }
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let image = image.resize(width, u32::MAX, image::imageops::FilterType::Lanczos3);
    let rgb = match image.color().has_alpha() {
        false => image.into_rgb8(),
        true => {
            let rgba = image.into_rgba8();
            image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
                let [r, g, b, a] = rgba.get_pixel(x, y).0;
                let on_white = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
                image::Rgb([on_white(r), on_white(g), on_white(b)])
            })
        }
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY);
    rgb.write_with_encoder(encoder).ok()?;
    Some(out.into_inner())
}

/// Pictures drawn smaller, by `authority/kind/repo/cid/width`, the oldest
/// dropped past as many bytes as it keeps.
struct Scaled {
    keep: usize,
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    by_key: HashMap<String, Bytes>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Scaled {
    fn new(keep: usize) -> Scaled {
        let kept = Mutex::default();
        Scaled { keep, kept }
    }

    fn get(&self, key: &str) -> Option<Bytes> {
        self.kept.lock().unwrap().by_key.get(key).cloned()
    }

    fn put(&self, key: String, picture: Bytes) {
        let mut kept = self.kept.lock().unwrap();
        let Kept {
            by_key,
            order,
            bytes,
        } = &mut *kept;
        *bytes += picture.len();
        match by_key.insert(key.clone(), picture) {
            Some(was) => *bytes -= was.len(),
            None => order.push_back(key),
        }
        while *bytes > self.keep {
            let oldest = order.pop_front().expect("bytes are kept");
            *bytes -= by_key.remove(&oldest).map_or(0, |b| b.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::session::tests::app;

    type Parts = (String, String, String, String, u64, String);

    /// The parts of the URL `app` signs for a picture in `group`'s `kind`.
    fn signed(app: &App, kind: &str) -> Parts {
        let url = app
            .cdn
            .space_url("did:plc:g", kind, "did:plc:m", "bafy")
            .unwrap();
        let p: Vec<&str> = url.rsplit('/').take(6).collect();
        let until = p[1].parse().unwrap();
        let s = |i: usize| p[i].to_string();
        (s(5), s(4), s(3), s(2), until, s(0))
    }

    #[tokio::test]
    async fn a_picture_is_drawn_only_from_a_space_it_reads() {
        let mut app = app(false, true);
        app.cdn = crate::cdn::Cdn::default().with_spaces("https://grain.test", b"k");
        let app = Arc::new(app);
        // No such space, and a group this server reads nothing of.
        for kind in ["avatar", "meta"] {
            let res = picture(
                State(app.clone()),
                Path(signed(&app, kind)),
                Query(Asked::default()),
            )
            .await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{kind}");
            // Nor at a width of the ladder.
            let small = Query(Asked {
                w: Some("640".into()),
            });
            let res = picture(State(app.clone()), Path(signed(&app, kind)), small).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{kind}");
        }
        assert!(!crate::cdn::Cdn::default().space_signed("a/b", "c"));
    }

    #[test]
    fn only_pictures_that_run_nothing_are_drawn() {
        assert!(drawable("image/jpeg"));
        assert!(drawable("image/webp"));
        assert!(!drawable("image/svg+xml"));
        assert!(!drawable("IMAGE/SVG+XML; charset=utf-8"));
        assert!(!drawable("text/html"));
    }

    #[test]
    fn only_the_ladders_widths_are_drawn() {
        let width = |w: Option<&str>| {
            Asked {
                w: w.map(str::to_string),
            }
            .width()
        };
        assert_eq!(width(Some("640")), Some(640));
        assert_eq!(width(Some("1440")), Some(1440));
        assert_eq!(width(Some("641")), None);
        assert_eq!(width(Some("big")), None);
        assert_eq!(width(None), None);
    }

    /// A PNG `w` by `h` pixels.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let image = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]));
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// The size of the JPEG `bytes`; panics on what is not one.
    fn jpeg_of(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
        let image = image::load_from_memory(bytes).unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn a_picture_wider_than_asked_is_drawn_that_wide_as_jpeg() {
        assert_eq!(jpeg_of(&scale(&png(2000, 1000), 640).unwrap()), (640, 320));
        assert_eq!(
            jpeg_of(&scale(&png(2000, 1000), 1440).unwrap()),
            (1440, 720)
        );
        // Clear where it is clear, laid on white.
        let clear = image::RgbaImage::from_pixel(1000, 10, image::Rgba([0, 0, 0, 0]));
        let mut out = std::io::Cursor::new(Vec::new());
        clear.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let drawn = image::load_from_memory(&scale(out.get_ref(), 640).unwrap()).unwrap();
        assert!(drawn.to_rgb8().get_pixel(5, 2).0.iter().all(|c| *c > 250));
        // No wider, or no picture: none, so the original is drawn.
        assert_eq!(scale(&png(300, 900), 640), None);
        assert_eq!(scale(&png(640, 900), 640), None);
        assert_eq!(scale(b"<html>", 640), None);
    }

    #[test]
    fn a_picture_is_drawn_as_its_exif_turns_it() {
        // 1000 by 2000 as stored, turned a quarter clockwise (EXIF 6): 2000
        // wide as shown.
        let stored = image::RgbImage::from_pixel(1000, 2000, image::Rgb([10, 200, 10]));
        let exif = [
            0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x12, 0x01, 0x03, 0x00,
            0x01, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let mut out = std::io::Cursor::new(Vec::new());
        let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut out);
        image::ImageEncoder::set_exif_metadata(&mut encoder, exif.to_vec()).unwrap();
        stored.write_with_encoder(encoder).unwrap();
        assert_eq!(jpeg_of(&scale(out.get_ref(), 640).unwrap()), (640, 320));
    }

    #[tokio::test]
    async fn a_picture_is_drawn_smaller_once_and_kept() {
        let scaled = Scaled::new(KEEP);
        let png_type = || "image/png".to_string();
        let big = (png_type(), Bytes::from(png(2000, 1000)));
        let (mime, drawn) = smaller(&scaled, "a/pool/r/c/640".into(), 640, big).await;
        assert_eq!((mime.as_str(), jpeg_of(&drawn)), ("image/jpeg", (640, 320)));
        // Asked again, it is the one kept, whatever came from the space.
        let again = (png_type(), Bytes::from_static(b"<html>"));
        let (mime, kept) = smaller(&scaled, "a/pool/r/c/640".into(), 640, again).await;
        assert_eq!((mime.as_str(), kept), ("image/jpeg", drawn));
        // One no wider is drawn as it came, and nothing is kept of it.
        let small = (png_type(), Bytes::from(png(300, 200)));
        let (mime, same) = smaller(&scaled, "a/pool/r/s/640".into(), 640, small.clone()).await;
        assert_eq!((mime, same), small);
        assert!(scaled.get("a/pool/r/s/640").is_none());
    }

    #[test]
    fn the_oldest_pictures_kept_are_dropped_past_the_bytes_kept() {
        let scaled = Scaled::new(10);
        let four = || Bytes::from_static(b"jpeg");
        scaled.put("a".into(), four());
        scaled.put("a".into(), four());
        scaled.put("b".into(), four());
        assert!(scaled.get("a").is_some() && scaled.get("b").is_some());
        scaled.put("c".into(), four());
        assert!(scaled.get("a").is_none(), "the oldest is dropped");
        assert!(scaled.get("b").is_some() && scaled.get("c").is_some());
        scaled.put("d".into(), Bytes::from_static(b"far too big"));
        assert!(["b", "c", "d"].iter().all(|k| scaled.get(k).is_none()));
        assert_eq!(scaled.kept.lock().unwrap().bytes, 0);
    }
}
