//! OpenGraph cards: the picture a link to a profile, a gallery, a story or
//! a zine unfurls into, at `/og/profile/<actor>`,
//! `/og/profile/<actor>/gallery/<rkey>`, `/og/profile/<actor>/story/<rkey>`
//! and `/og/profile/<actor>/zine/<rkey>`, the actor a handle or a DID, as
//! the web's pages name them in `og:image`.
//!
//! A profile's card scatters the first photo of each of its ten latest
//! galleries over the frame ([`collage`]), a group's of the ten latest put
//! in its public pool, a gallery's up to six of its photos, each above a
//! bar of the avatar, the name and handle, and grain's name. A gallery
//! with one photo to show is that photo, whole, as large as the card
//! holds it, the bar over its shaded foot; a card with none is its face
//! ([`face`]): the avatar, or the name's initial in its place, above the
//! name and handle. These are all on the web's dark ground, as a card has
//! one look wherever its link goes, and white glares in a dark app. A
//! story's is the story's photo, whole on black, its author along the
//! foot. A zine's is its cover on a plain ground, as sharing it to a story
//! draws it ([`zine`]). The images are the CDN's ([`crate::cdn`]), at the
//! presets kept JPEG for what grain-serve draws itself
//! ([`crate::cdn::AVATAR_OG`] and its twins), and a group's avatar
//! grain-serve's own ([`crate::cdn::Cdn::space_url`]), fetched as the card
//! is drawn.
//!
//! A card goes wherever the link does, and cannot blur or warn, so what a
//! label touches is left out of it: an account taken down, or gone from
//! its host, or a gallery, story or zine with a label that hides, has a
//! card that says it is not found; a gallery, story or zine with any label
//! standing, from grain's labeler or its author, shows no photos, and an
//! account with a label shows neither its photos nor its avatar. A zine's
//! card shows only the photos its page draws, and is not found where its
//! page is not.
//!
//! Each card is a JPEG, drawn once in five minutes at most: kept here by
//! its path for that long, and sent with `Cache-Control: public,
//! max-age=300`, which Cloudflare, in front, keeps it by too.
//!
//! The slides of an account's year on Grain are drawn here too, as tall
//! as a phone's screen ([`wrapped`]).

pub mod collage;
pub mod draw;
pub mod wrapped;
pub mod zine;

use crate::App;
use crate::cdn::{AVATAR_OG, FULLSIZE_OG, THUMBNAIL_OG};
use crate::index::Row;
use crate::index::records::{Gallery, Photo, Story, Zine};
use crate::read::Reader;
use crate::read::feed::listed;
use crate::read::group::pooled;
use crate::read::moderation::{shown, unhidden, unhidden_by_author, unlabeled};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use draw::{Font, Style, Svg, fit};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a card is kept, and may be cached.
pub const KEPT: Duration = Duration::from_secs(300);
/// How many cards are kept at once.
const KEEP: usize = 200;

/// The ground cards are drawn on: the web's dark theme's.
const GROUND: &str = "#080b12";
const INK: &str = "#f1f5f9";
const MUTED: &str = "#94a3b8";
/// A handle over a photo, where [`MUTED`] is lost.
const MUTED_OVER_PHOTO: &str = "#e2e8f0";
const WHITE: &str = "#ffffff";
/// Where a face has no avatar, the circle its initial is drawn on.
const BLANK: &str = "#1e293b";

/// `router` with the cards' routes.
pub fn routes(router: Router<Arc<App>>) -> Router<Arc<App>> {
    router
        .route("/og/profile/{actor}", get(profile))
        .route("/og/profile/{actor}/gallery/{rkey}", get(gallery))
        .route("/og/profile/{actor}/story/{rkey}", get(story))
        .route("/og/profile/{actor}/zine/{rkey}", get(zine_card))
        .route("/og/profile/{actor}/wrapped/{year}", get(wrapped_link))
        .route(
            "/og/profile/{actor}/wrapped/{year}/{slide}",
            get(wrapped_slide),
        )
}

/// What a card shows, read from the index; its images by URL.
#[derive(Debug, Clone, PartialEq)]
pub enum Card {
    /// A line of text: what was asked for is not there to show.
    Missing(&'static str),
    /// Photos scattered over the ground, above a bar.
    Collage {
        title: String,
        handle: String,
        avatar: Option<String>,
        /// Each photo's URL and its width over its height.
        photos: Vec<(String, f64)>,
    },
    /// A gallery's one photo, whole, the bar over its foot.
    Photo {
        title: String,
        handle: String,
        avatar: Option<String>,
        photo: String,
    },
    /// A story's photo on black, its author along the foot.
    Story {
        name: String,
        avatar: Option<String>,
        photo: Option<String>,
    },
    /// A slide of an account's year on Grain.
    Wrapped(wrapped::Slide),
    /// What a link to an account's year on Grain unfurls into.
    WrappedLink(wrapped::Slide),
    /// A zine's cover on a plain ground.
    Zine(zine::Cover),
}

impl Card {
    /// The URLs of the images it shows.
    fn urls(&self) -> Vec<&str> {
        match self {
            Card::Missing(_) => vec![],
            Card::Collage { avatar, photos, .. } => {
                let photos = photos.iter().map(|(url, _)| url.as_str());
                avatar.iter().map(String::as_str).chain(photos).collect()
            }
            Card::Photo { avatar, photo, .. } => {
                avatar.iter().chain([photo]).map(String::as_str).collect()
            }
            Card::Story { avatar, photo, .. } => avatar
                .iter()
                .chain(photo.iter())
                .map(String::as_str)
                .collect(),
            Card::Wrapped(slide) | Card::WrappedLink(slide) => slide.urls(),
            Card::Zine(cover) => cover.urls().collect(),
        }
    }
}

/// An image fetched: its media type, as its server named it, and bytes.
#[derive(Debug, Clone)]
pub struct Fetched {
    pub media_type: String,
    pub bytes: Arc<Vec<u8>>,
}

impl Fetched {
    /// The image as a `data:` URL, which a collage's seed is made of.
    fn data_url(&self) -> String {
        format!(
            "data:{};base64,{}",
            self.media_type,
            STANDARD.encode(&*self.bytes)
        )
    }
}

/// The account `actor` names, and how it reads on a card: its title, its
/// handle, its avatar's URL unless a label stands on it, and whether one
/// does.
struct Author {
    did: String,
    display_name: Option<String>,
    handle: String,
    avatar: Option<String>,
    labeled: bool,
}

impl Reader<'_> {
    /// The account `did`, as a card names it: a group with its face as it
    /// is to anyone, its own name and avatar rather than a Grain profile's,
    /// named by its handle where that face is its members' alone.
    fn author(&self, did: &str) -> rusqlite::Result<Author> {
        let mut actors = self.actors(&[did])?;
        let actor = actors.remove(did).expect("each account asked for");
        let profile_uri = format!("at://{did}/social.grain.actor.profile/self");
        let labeled = !self.labels(&[did, &profile_uri])?.is_empty();
        let handle = match actor.handle.as_str() {
            "handle.invalid" => did.chars().take(24).collect(),
            handle => handle.to_string(),
        };
        let profile = actor.profile.map(|p| p.record);
        let (display_name, avatar) = match self.group_kept(did)? {
            Some(g) => (
                g.display_name.clone().filter(|_| g.public),
                self.group_avatar(&g).filter(|_| g.public && !labeled),
            ),
            None => {
                let avatar = profile.as_ref().and_then(|p| p.avatar.as_ref());
                let avatar = avatar.filter(|_| !labeled);
                let avatar = avatar.and_then(|a| self.cdn.url(did, &a.0, AVATAR_OG));
                (profile.and_then(|p| p.display_name), avatar)
            }
        };
        Ok(Author {
            did: did.to_string(),
            display_name: display_name.filter(|n| !n.is_empty()),
            handle,
            avatar,
            labeled,
        })
    }

    /// Whether a label stands on the record `uri`, from grain's labeler or
    /// its author.
    fn labeled(&self, uri: &str) -> rusqlite::Result<bool> {
        let given = !self.labels(&[uri])?.is_empty();
        let sql = "SELECT 1 FROM self_label WHERE uri = ?1";
        Ok(given || !self.all::<(i64,)>(sql, [uri])?.is_empty())
    }

    /// Each photo of `rows`, at its URL in `preset`: the CDN's whole one
    /// for a photo on its own, its thumbnail for more.
    fn photo_urls(&self, rows: Vec<Row<Photo>>) -> Vec<(String, f64)> {
        let preset = if rows.len() == 1 {
            FULLSIZE_OG
        } else {
            THUMBNAIL_OG
        };
        rows.into_iter()
            .filter_map(|p| Some((self.cdn.url(&p.did, &p.record.photo.0, preset)?, ratio(&p))))
            .collect()
    }

    /// The card of the account `actor`: a group's with its face
    /// ([`Reader::author`]), and the photos of the galleries it posted
    /// itself, as its page lists them to anyone, with those of its public
    /// pool while it keeps new galleries there.
    pub fn profile_card(&self, actor: &str) -> rusqlite::Result<Card> {
        const MISSING: Card = Card::Missing("Profile not found");
        let Some(did) = self.resolve(actor)? else {
            return Ok(MISSING);
        };
        let sql = format!("SELECT 1 WHERE {}", shown("?1"));
        if self.all::<(i64,)>(&sql, [&did])?.is_empty() {
            return Ok(MISSING);
        }
        let author = self.author(&did)?;
        let group = self.group_kept(&did)?;
        let photos = match &group {
            _ if author.labeled => vec![],
            Some(g) => {
                let pool = g.public && g.galleries == "public";
                let mut seen = std::collections::HashSet::new();
                let sql = group_photos_sql();
                let mut rows = self.rows::<Photo>(&sql, rusqlite::params![did, pool])?;
                rows.retain(|p| seen.insert(p.uri.clone()));
                rows
            }
            None => self.rows::<Photo>(&profile_photos_sql(), [&did])?,
        };
        Ok(Card::Collage {
            title: author.display_name.unwrap_or_else(|| author.handle.clone()),
            handle: author.handle,
            avatar: author.avatar,
            photos: self.photo_urls(photos),
        })
    }

    /// The card of `actor`'s gallery `rkey`.
    pub fn gallery_card(&self, actor: &str, rkey: &str) -> rusqlite::Result<Card> {
        const MISSING: Card = Card::Missing("Gallery not found");
        let Some(did) = self.resolve(actor)? else {
            return Ok(MISSING);
        };
        let uri = format!("at://{did}/social.grain.gallery/{rkey}");
        let Some(gallery) = self.rows::<Gallery>(&gallery_sql(), [&uri])?.pop() else {
            return Ok(MISSING);
        };
        let author = self.author(&did)?;
        let photos = match author.labeled || self.labeled(&uri)? {
            true => vec![],
            false => self.rows::<Photo>(&gallery_photos_sql(), [&uri])?,
        };
        let title = crate::read::views::gallery_title(&gallery.record);
        let mut photos = self.photo_urls(photos);
        if photos.len() == 1 {
            return Ok(Card::Photo {
                title,
                handle: author.handle,
                avatar: author.avatar,
                photo: photos.remove(0).0,
            });
        }
        Ok(Card::Collage {
            title,
            handle: author.handle,
            avatar: author.avatar,
            photos,
        })
    }

    /// The card of `actor`'s story `rkey`.
    pub fn story_card(&self, actor: &str, rkey: &str) -> rusqlite::Result<Card> {
        const MISSING: Card = Card::Missing("Story not found");
        let Some(did) = self.resolve(actor)? else {
            return Ok(MISSING);
        };
        let uri = format!("at://{did}/social.grain.story/{rkey}");
        let Some(story) = self.rows::<Story>(&story_sql(), [&uri])?.pop() else {
            return Ok(MISSING);
        };
        let author = self.author(&story.did)?;
        // A story whose media is a video has no picture imgproxy draws.
        let video = crate::read::views::is_video(&story.record.media.0);
        let photo = match author.labeled || video || self.labeled(&uri)? {
            true => None,
            false => self
                .cdn
                .url(&author.did, &story.record.media.0, FULLSIZE_OG),
        };
        Ok(Card::Story {
            name: (author.display_name).unwrap_or_else(|| format!("@{}", author.handle)),
            avatar: author.avatar,
            photo,
        })
    }

    /// The card of `actor`'s zine `rkey`: its cover, with the photos on it
    /// its page draws, but none where a label stands on it or its author.
    pub fn zine_card(&self, actor: &str, rkey: &str) -> rusqlite::Result<Card> {
        const MISSING: Card = Card::Missing("Zine not found");
        let Some(did) = self.resolve(actor)? else {
            return Ok(MISSING);
        };
        let uri = format!("at://{did}/social.grain.zine/{rkey}");
        let Some(zine) = self.rows::<Zine>(&zine_sql(), [&uri])?.pop() else {
            return Ok(MISSING);
        };
        let cover = &zine.record.cover.0;
        let author = self.author(&did)?;
        let mut photos = HashMap::new();
        if !(author.labeled || self.labeled(&uri)?) {
            let items = cover["items"].as_array().into_iter().flatten();
            let placed: Vec<&str> = items.filter_map(|i| i["photo"]["uri"].as_str()).collect();
            let sql = crate::read::zine::photos_sql();
            let bound = rusqlite::params![crate::read::list(&placed), did];
            for p in self.rows::<Photo>(&sql, bound)? {
                if let Some(url) = self.cdn.url(&p.did, &p.record.photo.0, THUMBNAIL_OG) {
                    photos.insert(p.uri.clone(), (url, ratio(&p)));
                }
            }
        }
        let font = zine.record.font.as_deref();
        Ok(Card::Zine(zine::Cover::read(cover, font, &photos)))
    }
}

/// A photo's width over its height, as the lexicon has it: two integers
/// of at least one; 4:3 where it says none.
fn ratio(p: &Row<Photo>) -> f64 {
    let ratio = &p.record.aspect_ratio.0;
    let (w, h) = (ratio["width"].as_f64(), ratio["height"].as_f64());
    w.unwrap_or(4.0) / h.unwrap_or(3.0)
}

/// The zine `?1` as its page shows it ([`crate::read::zine::zine_sql`]),
/// with no label that hides.
fn zine_sql() -> String {
    format!(
        "{} AND {} AND {}",
        crate::read::zine::zine_sql(),
        unhidden("z.uri"),
        unhidden_by_author("z.uri")
    )
}

/// The gallery `?1`, of an account shown, with no label that hides.
fn gallery_sql() -> String {
    format!(
        "SELECT * FROM gallery g WHERE g.uri = ?1 AND {} AND {} AND {}",
        shown("g.did"),
        unhidden("g.uri"),
        unhidden_by_author("g.uri")
    )
}

/// The story `?1`, of an account shown, with no label that hides.
fn story_sql() -> String {
    format!(
        "SELECT * FROM story s WHERE s.uri = ?1 AND {} AND {} AND {}",
        shown("s.did"),
        unhidden("s.uri"),
        unhidden_by_author("s.uri")
    )
}

/// The first six photos of the gallery `?1` that carry no label.
fn gallery_photos_sql() -> String {
    format!(
        "SELECT p.* FROM gallery_item i JOIN photo p ON p.uri = i.item
         WHERE i.gallery = ?1 AND {} ORDER BY i.position, i.uri LIMIT 6",
        unlabeled("p.uri")
    )
}

/// The first photo of each of `?1`'s ten latest galleries that carry no
/// label, theirs or their author's.
fn profile_photos_sql() -> String {
    format!(
        "SELECT p.* FROM gallery g
           JOIN gallery_item i ON i.gallery = g.uri AND i.position = 0
           JOIN photo p ON p.uri = i.item
         WHERE g.did = ?1 AND {} AND {}
           AND NOT EXISTS (SELECT 1 FROM self_label s WHERE s.uri = g.uri)
         ORDER BY g.created_at DESC, g.uri LIMIT 10",
        unlabeled("g.uri"),
        unlabeled("p.uri")
    )
}

/// The first photo of each of the ten galleries latest on the page of the
/// group `?1` that carry no label, theirs or their author's: those it
/// posted itself, by when it posted them, and, with `?2`, those put in its
/// public pool by its members, by when they were put in; one put in twice
/// comes twice.
fn group_photos_sql() -> String {
    format!(
        "SELECT p.* FROM (
           SELECT * FROM (SELECT i.item, g.created_at AS at, g.uri AS tie FROM gallery g
             JOIN gallery_item i ON i.gallery = g.uri AND i.position = 0
             JOIN photo ph ON ph.uri = i.item
             WHERE g.did = ?1 AND {own}
             ORDER BY g.created_at DESC, g.uri LIMIT 10)
           UNION ALL
           SELECT * FROM (SELECT i.item, s.created_at AS at, s.uri AS tie FROM group_submission s
             JOIN gallery g ON g.uri = s.gallery
             JOIN gallery_item i ON i.gallery = g.uri AND i.position = 0
             JOIN photo ph ON ph.uri = i.item
             WHERE ?2 AND s.group_did = ?1 AND g.did = s.did AND {} AND {} AND {own}
             ORDER BY s.created_at DESC, s.uri LIMIT 10)
         ) x JOIN photo p ON p.uri = x.item
         ORDER BY x.at DESC, x.tie LIMIT 10",
        pooled("s"),
        listed("g"),
        own = format!(
            "{} AND {} AND NOT EXISTS (SELECT 1 FROM self_label sl WHERE sl.uri = g.uri)",
            unlabeled("g.uri"),
            unlabeled("ph.uri")
        ),
    )
}

/// The SVG of `card`, and the images it names, each fetched one of
/// `images` by its URL; one not fetched is left out.
pub fn svg(card: &Card, images: &HashMap<String, Fetched>) -> Svg {
    let image = |url: &Option<String>| url.as_ref().and_then(|u| images.get(u));
    match card {
        Card::Missing(what) => {
            let mut svg = Svg::new(GROUND);
            let style = Style::new(Font::Inter, 16.0, INK);
            let (ascent, height) = style.line();
            let y = draw::HEIGHT as f32 / 2.0 - height / 2.0 + ascent;
            svg.text(what, style, (draw::WIDTH as f32 / 2.0, y), 0.5);
            svg
        }
        Card::Collage {
            title,
            handle,
            avatar,
            photos,
        } => {
            let mut svg = Svg::new(GROUND);
            if photos.iter().any(|(url, _)| images.contains_key(url)) {
                collage(&mut svg, photos, images);
                bar(&mut svg, title, handle, image(avatar), MUTED);
            } else {
                face(&mut svg, title, handle, image(avatar));
            }
            svg
        }
        Card::Photo {
            title,
            handle,
            avatar,
            photo,
        } => {
            let mut svg = Svg::new(GROUND);
            let (w, h) = (draw::WIDTH as f32, draw::HEIGHT as f32);
            if let Some(photo) = images.get(photo) {
                svg.image(photo.bytes.clone(), (0.0, 0.0, w, h), false);
                shade(&mut svg, 200.0, 0.85);
                bar(&mut svg, title, handle, image(avatar), MUTED_OVER_PHOTO);
            } else {
                face(&mut svg, title, handle, image(avatar));
            }
            svg
        }
        Card::Story {
            name,
            avatar,
            photo,
        } => {
            let mut svg = Svg::new("#000000");
            let (w, h) = (draw::WIDTH as f32, draw::HEIGHT as f32);
            if let Some(photo) = image(photo) {
                svg.image(photo.bytes.clone(), (0.0, 0.0, w, h), false);
            }
            foot(&mut svg, name, image(avatar));
            svg
        }
        Card::Wrapped(slide) => wrapped::svg(slide, images),
        Card::Zine(cover) => cover.svg(images),
        Card::WrappedLink(slide) => wrapped::link_svg(slide, images),
    }
}

/// The frame photos are scattered in: the card less the bar, inset.
const PAD: f32 = 24.0;
const BAR: f32 = 100.0;

/// `photos`, those fetched, scattered over the frame above the bar.
fn collage(svg: &mut Svg, photos: &[(String, f64)], images: &HashMap<String, Fetched>) {
    let fetched: Vec<(&Fetched, f64)> = photos
        .iter()
        .filter_map(|(url, ratio)| Some((images.get(url)?, *ratio)))
        .collect();
    let items: Vec<collage::Item> = fetched
        .iter()
        .map(|(image, ratio)| collage::Item {
            key: image.data_url(),
            aspect_ratio: *ratio,
        })
        .collect();
    let width = draw::WIDTH as f32 - PAD * 2.0;
    let height = draw::HEIGHT as f32 - BAR - PAD * 2.0;
    for p in collage::layout(&items, width as f64, height as f64, 12.0) {
        let (x, y) = (p.x as f32 + PAD, p.y as f32 + PAD);
        let bytes = fetched[p.item].0.bytes.clone();
        svg.image(bytes, (x, y, p.width as f32, p.height as f32), true);
    }
}

/// The bar along a card's foot: the avatar, the title and the handle, in
/// `muted`, and grain's name at the right, centered on one another, 20
/// above the edge.
fn bar(svg: &mut Svg, title: &str, handle: &str, avatar: Option<&Fetched>, muted: &'static str) {
    const AVATAR: f32 = 56.0;
    const GAP: f32 = 16.0;
    let title_style = Style::new(Font::Inter, 36.0, INK);
    let handle_style = Style::new(Font::Inter, 20.0, muted);
    let brand = Style {
        spacing: -0.02 * 32.0,
        ..Style::new(Font::Syne, 32.0, INK)
    };
    let (title_ascent, title_height) = title_style.line();
    let (handle_ascent, handle_height) = handle_style.line();
    let (brand_ascent, brand_height) = brand.line();
    let text_height = title_height + 4.0 + handle_height;
    let row = AVATAR.max(text_height).max(brand_height);
    let middle = draw::HEIGHT as f32 - 20.0 - row / 2.0;

    let mut x = PAD;
    if let Some(avatar) = avatar {
        svg.round(
            avatar.bytes.clone(),
            (x + AVATAR / 2.0, middle, AVATAR / 2.0),
        );
        x += AVATAR + GAP;
    }
    let right = draw::WIDTH as f32 - PAD;
    let room = right - brand.measure("grain") - GAP - x;
    let top = middle - text_height / 2.0;
    let title = fit(title, Font::Inter, title_style.size, room);
    svg.text(&title, title_style, (x, top + title_ascent), 0.0);
    let handle = fit(&format!("@{handle}"), Font::Inter, handle_style.size, room);
    let below = top + title_height + 4.0 + handle_ascent;
    svg.text(&handle, handle_style, (x, below), 0.0);
    let y = middle - brand_height / 2.0 + brand_ascent;
    svg.text("grain", brand, (right, y), 1.0);
}

/// A card with no photo to show: the avatar, or on a circle in its place
/// the title's first letter, above the title and the handle, all centered,
/// and grain's name along the foot.
fn face(svg: &mut Svg, title: &str, handle: &str, avatar: Option<&Fetched>) {
    const AVATAR: f32 = 176.0;
    const GAP: f32 = 32.0;
    let (w, h) = (draw::WIDTH as f32, draw::HEIGHT as f32);
    let title_style = Style::new(Font::Inter, 64.0, INK);
    let handle_style = Style::new(Font::Inter, 28.0, MUTED);
    let brand = Style {
        spacing: -0.02 * 28.0,
        ..Style::new(Font::Syne, 28.0, INK)
    };
    let (title_ascent, title_height) = title_style.line();
    let (handle_ascent, handle_height) = handle_style.line();
    let (brand_ascent, brand_height) = brand.line();
    // The block centered in what the foot leaves above it.
    let foot = 28.0 + brand_height;
    let block = AVATAR + GAP + title_height + 8.0 + handle_height;
    let top = (h - foot - block) / 2.0 + 12.0;
    let (cx, r) = (w / 2.0, AVATAR / 2.0);
    let cy = top + r;
    match avatar {
        Some(avatar) => svg.round(avatar.bytes.clone(), (cx, cy, r)),
        None => {
            svg.raw(&format!(
                r#"<circle cx="{cx}" cy="{cy}" r="{r}" fill="{BLANK}"/>"#
            ));
            let initial: String = title.chars().take(1).flat_map(char::to_uppercase).collect();
            let style = Style::new(Font::Inter, 80.0, MUTED);
            let (ascent, height) = style.line();
            svg.text(&initial, style, (cx, cy - height / 2.0 + ascent), 0.5);
        }
    }
    let room = w - PAD * 8.0;
    let below = top + AVATAR + GAP;
    let title = fit(title, Font::Inter, title_style.size, room);
    svg.text(&title, title_style, (cx, below + title_ascent), 0.5);
    let handle = fit(&format!("@{handle}"), Font::Inter, handle_style.size, room);
    let below = below + title_height + 8.0 + handle_ascent;
    svg.text(&handle, handle_style, (cx, below), 0.5);
    let y = h - 28.0 - brand_height + brand_ascent;
    svg.text("grain", brand, (cx, y), 0.5);
}

/// A shade over the card's last `height`, from none to black at `opacity`
/// at its edge, for text over a photo to be read on.
fn shade(svg: &mut Svg, height: f32, opacity: f32) {
    let (w, h) = (draw::WIDTH as f32, draw::HEIGHT as f32);
    svg.raw(&format!(
        r##"<linearGradient id="shade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity="{opacity}"/></linearGradient><rect y="{}" width="{w}" height="{height}" fill="url(#shade)"/>"##,
        h - height
    ));
}

/// A story's foot: a shade, and over it the avatar, then the name above
/// grain's, their bottoms 16 above the edge.
fn foot(svg: &mut Svg, name: &str, avatar: Option<&Fetched>) {
    const AVATAR: f32 = 44.0;
    let (w, h) = (draw::WIDTH as f32, draw::HEIGHT as f32);
    shade(svg, 80.0, 0.7);
    let bottom = h - 16.0;
    let mut x = PAD;
    if let Some(avatar) = avatar {
        let r = AVATAR / 2.0;
        svg.round(avatar.bytes.clone(), (x + r, bottom - r, r));
        x += AVATAR + 12.0;
    }
    let name_style = Style::new(Font::Inter, 24.0, WHITE);
    let brand = Style {
        spacing: -0.02 * 16.0,
        ..Style::new(Font::Syne, 16.0, "rgba(255,255,255,0.7)")
    };
    let (name_ascent, name_height) = name_style.line();
    let (brand_ascent, brand_height) = brand.line();
    let top = bottom - brand_height - 2.0 - name_height;
    let name = fit(name, Font::Inter, name_style.size, w - PAD - x);
    svg.text(&name, name_style, (x, top + name_ascent), 0.0);
    let y = top + name_height + 2.0 + brand_ascent;
    svg.text("grain", brand, (x, y), 0.0);
}

/// Cards drawn, by path, until they are [`KEPT`] too long; the oldest
/// dropped past [`KEEP`].
#[derive(Default)]
pub struct Cards {
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    by_path: HashMap<String, (Instant, Bytes)>,
    order: VecDeque<String>,
}

impl Cards {
    fn get(&self, path: &str, now: Instant) -> Option<Bytes> {
        let kept = self.kept.lock().unwrap();
        let (at, card) = kept.by_path.get(path)?;
        (now.duration_since(*at) < KEPT).then(|| card.clone())
    }

    fn put(&self, path: &str, card: Bytes, now: Instant) {
        let mut kept = self.kept.lock().unwrap();
        let Kept { by_path, order } = &mut *kept;
        if by_path.insert(path.to_string(), (now, card)).is_none() {
            order.push_back(path.to_string());
        }
        while order.len() > KEEP {
            let oldest = order.pop_front().expect("longer than KEEP");
            by_path.remove(&oldest);
        }
    }
}

/// How many cards are drawn at once: one a core, as each takes one.
static DRAWING: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    tokio::sync::Semaphore::new(cores)
});

/// The image at `url`, if its server answers with one.
async fn fetch(http: &reqwest::Client, url: &str) -> Option<Fetched> {
    let res = http.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let media_type = res.headers().get(header::CONTENT_TYPE);
    let media_type = media_type
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg");
    let media_type = media_type.to_string();
    let bytes = res.bytes().await.ok()?;
    Some(Fetched {
        media_type,
        bytes: Arc::new(bytes.to_vec()),
    })
}

/// The card at `uri`, read from the index by `read`: kept, or drawn.
async fn answer(
    app: Arc<App>,
    uri: Uri,
    read: impl FnOnce(&Reader) -> rusqlite::Result<Card>,
) -> Response {
    let Some(index) = &app.index else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = uri.path().to_string();
    let jpeg = match app.cards.get(&path, Instant::now()) {
        Some(jpeg) => jpeg,
        None => {
            let card = index.read(|db| {
                read(&Reader {
                    db,
                    cdn: &app.cdn,
                    rankings: &app.rankings,
                    viewer: None,
                    service: None,
                    moderation: None,
                    groups: None,
                    public: None,
                    asks: None,
                })
            });
            let card = match card {
                Ok(card) => card,
                Err(e) => {
                    tracing::warn!(%path, error = %e, "og: reading a card");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            let fetches = card
                .urls()
                .into_iter()
                .map(|url| async { Some((url.to_string(), fetch(&app.ctx.http, url).await?)) });
            let images: HashMap<String, Fetched> = futures::future::join_all(fetches)
                .await
                .into_iter()
                .flatten()
                .collect();
            let (svg, images) = svg(&card, &images).finish();
            let _turn = DRAWING.acquire().await.expect("never closed");
            let jpeg: Bytes = tokio::task::spawn_blocking(move || draw::render(&svg, images))
                .await
                .expect("drawing a card does not panic")
                .into();
            app.cards.put(&path, jpeg.clone(), Instant::now());
            jpeg
        }
    };
    let headers = [
        (header::CONTENT_TYPE, "image/jpeg".to_string()),
        (
            header::CACHE_CONTROL,
            format!("public, max-age={}", KEPT.as_secs()),
        ),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".to_string()),
    ];
    (headers, jpeg).into_response()
}

async fn profile(State(app): State<Arc<App>>, Path(actor): Path<String>, uri: Uri) -> Response {
    answer(app, uri, |r| r.profile_card(&actor)).await
}

async fn gallery(
    State(app): State<Arc<App>>,
    Path((actor, rkey)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    answer(app, uri, |r| r.gallery_card(&actor, &rkey)).await
}

async fn story(
    State(app): State<Arc<App>>,
    Path((actor, rkey)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    answer(app, uri, |r| r.story_card(&actor, &rkey)).await
}

async fn zine_card(
    State(app): State<Arc<App>>,
    Path((actor, rkey)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    answer(app, uri, |r| r.zine_card(&actor, &rkey)).await
}

async fn wrapped_slide(
    State(app): State<Arc<App>>,
    Path((actor, year, slide)): Path<(String, String, String)>,
    uri: Uri,
) -> Response {
    answer(app, uri, |r| r.wrapped_card(&actor, &year, &slide)).await
}

async fn wrapped_link(
    State(app): State<Arc<App>>,
    Path((actor, year)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    answer(app, uri, |r| r.wrapped_link_card(&actor, &year)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_kept_for_five_minutes_and_the_newest_two_hundred() {
        let cards = Cards::default();
        let card = Bytes::from_static(b"jpeg");
        let now = Instant::now();
        cards.put("/a", card.clone(), now);
        cards.put("/a", card.clone(), now);
        assert!(cards.get("/a", now).is_some());
        assert!(cards.get("/a", now + KEPT).is_none());
        assert!(cards.get("/none", now).is_none());
        for i in 0..KEEP {
            cards.put(&format!("/{i}"), card.clone(), now);
        }
        assert!(cards.get("/a", now).is_none(), "the oldest is dropped");
        assert!(cards.get(&format!("/{}", KEEP - 1), now).is_some());
    }
}
