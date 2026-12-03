//! The slides of an account's year on Grain ([`crate::read::wrapped`]),
//! at `/og/profile/<actor>/wrapped/<year>/<slide>`: each a picture as tall
//! as a phone's screen, on Grain's dark ground, its author along the foot,
//! each but the type drawn over one of the photos it shows, blurred.
//!
//! - `numbers`: what the year counts, and its photos in each month, over
//!   its busiest month's most favorited gallery.
//! - `top-nine`: the year's Top Nine, each gallery's first photo in a grid
//!   of three by three, with how many favorited it.
//! - `gear`: the cameras its photos name, the first on a card under a
//!   photo it took, with the focal length most used and its lens.
//! - `places`: the regions its galleries were in.
//! - `type`: its photographer type ([`crate::read::photographer`]), under
//!   a photo of it, with what it is by and the part the account plays.
//! - `soon`: how many photos the year has of the [`MINIMUM`] it needs,
//!   while it has fewer.
//! - `unshared`: that the account has not shared its year.
//!
//! At `/og/profile/<actor>/wrapped/<year>`, the card a link to the year
//! unfurls into, 1200 by 630 as every card: its Top Nine beside what it
//! is, once the year is shared, and that it is not shared before.
//!
//! As every card, a slide shows no photo a label stands on, and none of
//! an account with one.

use super::draw::{Font, Style, Svg, fit};
use super::{Card, Fetched, gallery_photos_sql};
use crate::cdn::{FULLSIZE_OG, THUMBNAIL_OG};
use crate::index::preferences::year_shared;
use crate::index::records::Photo;
use crate::read::Reader;
use crate::read::moderation::shown;
use crate::read::wrapped::{
    FIRST, Gear, HEIGHT, MINIMUM, MONTHS, Numbers, Places, WIDTH, Year, busiest, thousands,
};
use std::collections::HashMap;

/// A slide: whose year, and what it shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Slide {
    pub year: Year,
    pub name: String,
    pub handle: String,
    pub avatar: Option<String>,
    pub shows: Shows,
}

/// What a slide shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shows {
    /// The year's cover: its photos and galleries, and the first photo of
    /// its most favorited gallery that may show one.
    Cover(i64, i64, Option<String>),
    /// What the year counts, its photos in each month, and the photo of
    /// its busiest month's most favorited gallery, if it may show one.
    Numbers(Numbers, [i64; 12], Option<String>),
    /// The Top Nine: each gallery's first photo, if it may show one, and
    /// how many favorited it.
    TopNine(Vec<(Option<String>, i64)>),
    /// What the year was shot with, and the photo of the gallery its first
    /// camera shot that was the most favorited, if it may show one.
    Gear(Gear, Option<String>),
    /// Where the year's galleries were, and each place's cover.
    Places(Places, Vec<Option<String>>),
    /// The photographer's type, what it is by and the part the account
    /// plays, and the photo it is shown by, if it may show one.
    Type(String, Vec<String>, Option<String>),
    /// The photos the year has, short of [`MINIMUM`].
    Soon(i64),
    /// That the account has not shared its year.
    Unshared,
    /// The year on one card, to share: its Top Nine and what it was.
    Summary(Summary),
}

/// The year on one card: its Top Nine's covers, its photographer type,
/// its photos and galleries, its first camera, and how many countries it
/// was in, or regions where it was in one country, where it was in more
/// than one region; else its busiest month.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub tiles: Vec<Option<String>>,
    pub kind: Option<String>,
    pub photos: i64,
    pub galleries: i64,
    pub camera: Option<String>,
    pub regions: Option<(usize, usize)>,
    pub busiest: &'static str,
}

impl Slide {
    /// The URLs of the images it shows.
    pub fn urls(&self) -> Vec<&str> {
        let covers: Vec<&str> = match &self.shows {
            Shows::TopNine(tiles) => tiles.iter().filter_map(|(c, _)| c.as_deref()).collect(),
            Shows::Summary(s) => s.tiles.iter().filter_map(|c| c.as_deref()).collect(),
            Shows::Places(_, covers) => covers.iter().filter_map(|c| c.as_deref()).collect(),
            Shows::Type(_, _, photo)
            | Shows::Gear(_, photo)
            | Shows::Numbers(_, _, photo)
            | Shows::Cover(_, _, photo) => photo.iter().map(String::as_str).collect(),
            _ => vec![],
        };
        self.avatar
            .iter()
            .map(String::as_str)
            .chain(covers)
            .collect()
    }

    /// The URL of the photo it is drawn over, blurred, if it is drawn
    /// over one: one it shows already.
    fn backdrop(&self) -> Option<&str> {
        match &self.shows {
            Shows::Numbers(_, _, photo) | Shows::Gear(_, photo) => photo.as_deref(),
            Shows::TopNine(tiles) => tiles.first()?.0.as_deref(),
            Shows::Places(_, covers) => covers.first()?.as_deref(),
            _ => None,
        }
    }
}

impl Reader<'_> {
    /// The account `actor` names and the year `year`, where both are
    /// there to show.
    fn wrapped_year(&self, actor: &str, year: &str) -> rusqlite::Result<Option<(String, Year)>> {
        let Some(did) = self.resolve(actor)? else {
            return Ok(None);
        };
        let sql = format!("SELECT 1 WHERE {}", shown("?1"));
        if self.all::<(i64,)>(&sql, [&did])?.is_empty() {
            return Ok(None);
        }
        let year = year.parse::<i64>().ok().filter(|y| *y >= FIRST);
        Ok(year
            .and_then(|y| Year::asked(Some(y)).ok())
            .map(|year| (did, year)))
    }

    /// The URL of the gallery `uri`'s first photo, drawn at `preset`, where
    /// it may show one, and none of an account `labeled`.
    fn cover(&self, uri: &str, labeled: bool, preset: &str) -> rusqlite::Result<Option<String>> {
        if labeled || self.labeled(uri)? {
            return Ok(None);
        }
        let photo = self
            .rows::<Photo>(&gallery_photos_sql(), [uri])?
            .into_iter()
            .next();
        Ok(photo.and_then(|p| self.cdn.url(&p.did, &p.record.photo.0, preset)))
    }

    /// `did`'s Top Nine of `year`: each gallery's cover ([`Reader::cover`])
    /// and how many favorited it.
    fn tiles(
        &self,
        did: &str,
        year: Year,
        labeled: bool,
    ) -> rusqlite::Result<Vec<(Option<String>, i64)>> {
        let mut tiles = Vec::new();
        for (uri, favorites) in self.top_nine(did, year)? {
            tiles.push((self.cover(&uri, labeled, THUMBNAIL_OG)?, favorites));
        }
        Ok(tiles)
    }

    /// `did`'s year on one card ([`Summary`]), its photos and galleries
    /// already counted.
    fn summary(
        &self,
        did: &str,
        year: Year,
        labeled: bool,
        (galleries, photos): (i64, i64),
    ) -> rusqlite::Result<Summary> {
        let tiles = self.tiles(did, year, labeled)?;
        let places = self.year_places(did, year)?;
        Ok(Summary {
            tiles: tiles.into_iter().map(|(c, _)| c).collect(),
            kind: self
                .photographer(did, year)?
                .map(|(k, _)| k.signal.name.into()),
            photos,
            galleries,
            camera: self
                .year_gear(did, year)?
                .cameras
                .into_iter()
                .next()
                .map(|(c, _)| c),
            regions: (places.places > 1).then_some((places.places, places.countries)),
            busiest: MONTHS[busiest(&self.year_months(did, year)?)],
        })
    }

    /// The slide `slide` of `actor`'s year `year`.
    pub fn wrapped_card(&self, actor: &str, year: &str, slide: &str) -> rusqlite::Result<Card> {
        let Some((did, year)) = self.wrapped_year(actor, year)? else {
            return Ok(Card::Missing("Not found"));
        };
        let author = self.author(&did)?;
        let shows = match slide {
            "cover" => match self.year_counts(&did, year)? {
                (_, photos) if photos < MINIMUM => return Ok(Card::Missing("Slide not found")),
                (galleries, photos) => {
                    let mut photo = None;
                    for (uri, _) in self.top_nine(&did, year)? {
                        photo = self.cover(&uri, author.labeled, FULLSIZE_OG)?;
                        if photo.is_some() {
                            break;
                        }
                    }
                    Shows::Cover(photos, galleries, photo)
                }
            },
            "numbers" => {
                let counts = self.year_counts(&did, year)?;
                let numbers = self.year_numbers(&did, year, counts)?;
                let months = self.year_months(&did, year)?;
                let busiest = format!("{:02}", busiest(&months) + 1);
                let gallery = self.month_gallery(&did, year, &busiest)?;
                let photo = gallery.map(|uri| self.cover(&uri, author.labeled, THUMBNAIL_OG));
                Shows::Numbers(numbers, months, photo.transpose()?.flatten())
            }
            "top-nine" => Shows::TopNine(self.tiles(&did, year, author.labeled)?),
            "gear" => match self.year_gear(&did, year)? {
                gear if !gear.cameras.is_empty() => {
                    let gallery = self.camera_gallery(&did, year, &gear.cameras[0].0)?;
                    let photo = gallery.map(|uri| self.cover(&uri, author.labeled, FULLSIZE_OG));
                    Shows::Gear(gear, photo.transpose()?.flatten())
                }
                _ => return Ok(Card::Missing("Slide not found")),
            },
            "places" => match self.year_places(&did, year)? {
                places if !places.top.is_empty() => {
                    let mut covers = Vec::new();
                    for place in &places.top {
                        covers.push(self.cover(&place.gallery, author.labeled, THUMBNAIL_OG)?);
                    }
                    Shows::Places(places, covers)
                }
                _ => return Ok(Card::Missing("Slide not found")),
            },
            "type" => {
                let Some((kind, role)) = self.photographer(&did, year)? else {
                    return Ok(Card::Missing("Slide not found"));
                };
                let lines = [Some(kind.line("my ")), role.map(|r| r.line("my "))];
                let gallery = self.type_gallery(&did, year, kind.signal.key)?;
                let photo = gallery.map(|uri| self.cover(&uri, author.labeled, FULLSIZE_OG));
                let photo = photo.transpose()?.flatten();
                let lines = lines.into_iter().flatten().collect();
                Shows::Type(kind.signal.name.into(), lines, photo)
            }
            "soon" => match self.year_counts(&did, year)?.1 {
                photos if photos < MINIMUM => Shows::Soon(photos),
                _ => return Ok(Card::Missing("Slide not found")),
            },
            "summary" => match self.year_counts(&did, year)? {
                (_, photos) if photos < MINIMUM => return Ok(Card::Missing("Slide not found")),
                counts => Shows::Summary(self.summary(&did, year, author.labeled, counts)?),
            },
            "unshared" => Shows::Unshared,
            _ => return Ok(Card::Missing("Slide not found")),
        };
        Ok(Card::Wrapped(Slide {
            year,
            name: author.display_name.unwrap_or_else(|| author.handle.clone()),
            handle: author.handle,
            avatar: author.avatar,
            shows,
        }))
    }

    /// The card a link to `actor`'s year `year` unfurls into: its Top Nine,
    /// once it is shared and has its photos; that it is not shared
    /// otherwise.
    pub fn wrapped_link_card(&self, actor: &str, year: &str) -> rusqlite::Result<Card> {
        let Some((did, year)) = self.wrapped_year(actor, year)? else {
            return Ok(Card::Missing("Not found"));
        };
        let author = self.author(&did)?;
        let open =
            year_shared(self.db, &did, year.year)? && self.year_counts(&did, year)?.1 >= MINIMUM;
        let shows = match open {
            true => Shows::TopNine(self.tiles(&did, year, author.labeled)?),
            false => Shows::Unshared,
        };
        Ok(Card::WrappedLink(Slide {
            year,
            name: author.display_name.unwrap_or_else(|| author.handle.clone()),
            handle: author.handle,
            avatar: author.avatar,
            shows,
        }))
    }
}

const GROUND: &str = "#080b12";
const TEXT: &str = "#e2e8f0";
const MUTED: &str = "#94a3b8";
const ACCENT: &str = "#85a1ff";
/// The numbers' accent, and the cover's, as the slides' design has them.
const SKY: &str = "#7dd3fc";
const AMBER: &str = "#ffb547";
/// The places' accent.
const MINT: &str = "#86efac";
const TILE: &str = "#161d27";
const WHITE: &str = "#ffffff";

/// The slide's margin, and its width within it.
const PAD: f32 = 72.0;
const INNER: f32 = WIDTH as f32 - PAD * 2.0;

/// A picture `width` by `height` on Grain's dark ground, its blue glowing
/// down from the top.
fn ground(width: u32, height: u32) -> Svg {
    let mut svg = Svg::sized(GROUND, width, height);
    svg.raw(&format!(
        r##"<radialGradient id="glow" cx="0.15" cy="0" r="0.85"><stop offset="0" stop-color="#4a5df9" stop-opacity="0.5"/><stop offset="1" stop-color="#4a5df9" stop-opacity="0"/></radialGradient><rect width="{width}" height="{height}" fill="url(#glow)"/>"##
    ));
    svg
}

/// The SVG of `slide`, with the images it names, each fetched one of
/// `images` by its URL; one not fetched is left out.
pub fn svg(slide: &Slide, images: &HashMap<String, Fetched>) -> Svg {
    let mut svg = ground(WIDTH, HEIGHT);
    if let Some(photo) = slide.backdrop().and_then(|u| images.get(u)) {
        backdrop(&mut svg, photo);
    }
    match &slide.shows {
        Shows::Cover(photos, galleries, photo) => {
            let photo = photo.as_ref().and_then(|u| images.get(u));
            cover(&mut svg, slide.year, (*photos, *galleries), photo)
        }
        Shows::Numbers(n, months, _) => numbers(&mut svg, slide.year, n, months),
        Shows::TopNine(tiles) => top_nine(&mut svg, slide.year, tiles, images),
        Shows::Gear(g, photo) => {
            let photo = photo.as_ref().and_then(|u| images.get(u));
            gear(&mut svg, slide.year, g, photo)
        }
        Shows::Places(p, covers) => places(&mut svg, slide.year, p, covers, images),
        Shows::Type(name, lines, photo) => {
            let photo = photo.as_ref().and_then(|u| images.get(u));
            kind(&mut svg, slide.year, name, lines, photo)
        }
        Shows::Soon(photos) => soon(&mut svg, slide.year, *photos),
        Shows::Unshared => unshared(&mut svg, slide.year, &slide.name),
        Shows::Summary(s) => summary(&mut svg, slide.year, s, images),
    }
    let avatar = slide.avatar.as_ref().and_then(|u| images.get(u));
    let at = (PAD, WIDTH as f32 - PAD, 1740.0);
    foot(&mut svg, &slide.name, &slide.handle, avatar, at, 1.0);
    svg
}

/// The card a link to the year unfurls into, as [`draw::WIDTH`] by
/// [`draw::HEIGHT`] as every card: the Top Nine's grid at the left and
/// what it is beside it, or that it is not shared.
///
/// [`draw::WIDTH`]: super::draw::WIDTH
/// [`draw::HEIGHT`]: super::draw::HEIGHT
pub fn link_svg(slide: &Slide, images: &HashMap<String, Fetched>) -> Svg {
    const W: f32 = super::draw::WIDTH as f32;
    const H: f32 = super::draw::HEIGHT as f32;
    const EDGE: f32 = 36.0;
    let mut svg = ground(super::draw::WIDTH, super::draw::HEIGHT);
    let avatar = slide.avatar.as_ref().and_then(|u| images.get(u));
    let left = match &slide.shows {
        Shows::TopNine(tiles) => {
            let side = H - EDGE * 2.0;
            grid(&mut svg, tiles, images, (EDGE, EDGE, side), 0.6);
            let x = EDGE * 2.0 + side;
            let room = W - EDGE - x;
            let kick = Style {
                spacing: 3.0,
                ..Style::new(Font::Inter, 22.0, ACCENT)
            };
            svg.text(&kicker(slide.year), kick, (x, 110.0), 0.0);
            let size = fitted("Top Nine", Font::Syne, 96.0, room);
            svg.text(
                "Top Nine",
                Style::new(Font::Syne, size, WHITE),
                (x, 210.0),
                0.0,
            );
            let sub = Style::new(Font::Inter, 26.0, MUTED);
            let words = fit("The galleries people loved most", Font::Inter, 26.0, room);
            svg.text(&words, sub, (x, 256.0), 0.0);
            x
        }
        _ => {
            let size = fitted(&slide.name, Font::Syne, 64.0, W - EDGE * 2.0);
            let style = Style::new(Font::Syne, size, WHITE);
            svg.text(
                &fit(&slide.name, Font::Syne, size, W - EDGE * 2.0),
                style,
                (W / 2.0, 260.0),
                0.5,
            );
            let line = format!("hasn't shared their {} on Grain yet", slide.year.year);
            svg.text(
                &line,
                Style::new(Font::Inter, 30.0, MUTED),
                (W / 2.0, 320.0),
                0.5,
            );
            EDGE
        }
    };
    foot(
        &mut svg,
        &slide.name,
        &slide.handle,
        avatar,
        (left, W - EDGE, H - 70.0),
        0.6,
    );
    svg
}

/// `text` in `style`, centered across the slide on the baseline `y`, cut
/// to fit within its margins.
fn centered(svg: &mut Svg, text: &str, style: Style, y: f32) {
    let text = fit(text, style.font, style.size, INNER);
    svg.text(&text, style, (WIDTH as f32 / 2.0, y), 0.5);
}

/// The size `text` is set at in `font`, `size` at most, to fit `width`.
fn fitted(text: &str, font: Font, size: f32, width: f32) -> f32 {
    let wide = Style::new(font, size, WHITE).measure(text);
    if wide <= width {
        size
    } else {
        size * width / wide
    }
}

/// The year's words over a slide, in its author's voice, as it is shared:
/// "My 2025 on Grain", or "My 2026 so far" while it runs.
fn kicker(year: Year) -> String {
    match year.over {
        true => format!("MY {} ON GRAIN", year.year),
        false => format!("MY {} SO FAR", year.year),
    }
}

fn top_nine(
    svg: &mut Svg,
    year: Year,
    tiles: &[(Option<String>, i64)],
    images: &HashMap<String, Fetched>,
) {
    let kick = Style {
        spacing: 4.0,
        ..Style::new(Font::Inter, 34.0, ACCENT)
    };
    svg.text(&kicker(year), kick, (PAD, 230.0), 0.0);
    let size = fitted("Top Nine", Font::Syne, 150.0, INNER);
    svg.text(
        "Top Nine",
        Style::new(Font::Syne, size, WHITE),
        (PAD, 390.0),
        0.0,
    );
    let sub = Style::new(Font::Inter, 40.0, MUTED);
    svg.text("The galleries people loved most", sub, (PAD, 465.0), 0.0);
    grid(svg, tiles, images, (PAD, 540.0, INNER), 1.0);
}

/// `tiles`, three by three, in the square at `x`, `y`, `side` wide, each
/// its cover and how many favorited it, at `scale` of a slide's.
fn grid(
    svg: &mut Svg,
    tiles: &[(Option<String>, i64)],
    images: &HashMap<String, Fetched>,
    (left, top, size): (f32, f32, f32),
    scale: f32,
) {
    let (gap, round) = (12.0 * scale, 20.0 * scale);
    svg.raw(r##"<linearGradient id="shade" x1="0" y1="0" x2="0" y2="1"><stop offset="0.55" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity="0.7"/></linearGradient>"##);
    let side = (size - gap * 2.0) / 3.0;
    let count = Style::new(Font::Inter, 32.0 * scale, WHITE);
    for (i, (cover, favorites)) in tiles.iter().enumerate() {
        let x = left + (i % 3) as f32 * (side + gap);
        let y = top + (i / 3) as f32 * (side + gap);
        match cover.as_ref().and_then(|u| images.get(u)) {
            Some(image) => svg.rounded(image.bytes.clone(), (x, y, side, side), round),
            None => svg.raw(&format!(
                r#"<rect x="{x}" y="{y}" width="{side}" height="{side}" rx="{round}" fill="{TILE}"/>"#
            )),
        }
        if *favorites > 0 {
            svg.raw(&format!(
                r#"<rect x="{x}" y="{y}" width="{side}" height="{side}" rx="{round}" fill="url(#shade)"/>"#
            ));
            let at = (x + 20.0 * scale, y + side - 22.0 * scale);
            svg.text(&format!("♥ {favorites}"), count, at, 0.0);
        }
    }
}

/// The year on one card: its Top Nine edge to edge, in rows of three as
/// near their own shapes as the card has room for, then its type, and
/// four of what it counts two by two, in amber.
fn summary(svg: &mut Svg, year: Year, s: &Summary, images: &HashMap<String, Fetched>) {
    let bottom = collage(svg, &s.tiles, images);
    let label = Style {
        spacing: 4.0,
        ..Style::new(Font::Inter, 28.0, MUTED)
    };
    let mut y = bottom + 90.0;
    if let Some(kind) = &s.kind {
        let said = format!("PHOTOGRAPHER TYPE · {}", year.year);
        svg.text(&said, label, (PAD, y), 0.0);
        let size = fitted(kind, Font::Syne, 84.0, INNER);
        svg.text(
            kind,
            Style::new(Font::Syne, size, AMBER),
            (PAD, y + 85.0),
            0.0,
        );
        y += 180.0;
    }
    let place = match s.regions {
        Some((_, countries)) if countries > 1 => ("COUNTRIES", countries.to_string()),
        Some((regions, _)) => ("REGIONS", regions.to_string()),
        None => ("BUSIEST MONTH", s.busiest.to_string()),
    };
    // A camera's maker over its model, as "Fujifilm" over "X-E3".
    let camera: Vec<&str> = match s.camera.as_deref().map(maker) {
        Some(("", model)) => vec![model],
        Some((make, model)) => vec![make, model],
        None => vec!["–"],
    };
    let stats = [
        ("PHOTOS", vec![thousands(s.photos)]),
        ("GALLERIES", vec![thousands(s.galleries)]),
        ("SHOT ON", camera.into_iter().map(String::from).collect()),
        (place.0, vec![place.1]),
    ];
    let w = INNER / 2.0;
    for (i, (words, lines)) in stats.iter().enumerate() {
        let (x, top) = (PAD + (i % 2) as f32 * w, y + (i / 2) as f32 * 135.0);
        svg.text(words, label, (x, top), 0.0);
        for (j, line) in lines.iter().enumerate() {
            let size = fitted(line, Font::Syne, 56.0, w - 30.0);
            let at = (x, top + 62.0 + j as f32 * 56.0);
            svg.text(line, Style::new(Font::Syne, size, WHITE), at, 0.0);
        }
    }
}

/// `tiles` across the card's top, edge to edge, three to a row: each row
/// as tall as its photos' own shapes make it when they fill its width,
/// between [`ROW`]'s bounds, past which they are cropped to it. Answers
/// where they end.
fn collage(svg: &mut Svg, tiles: &[Option<String>], images: &HashMap<String, Fetched>) -> f32 {
    let gap = 6.0;
    let shapes: Vec<(Option<&Fetched>, f32)> = tiles
        .iter()
        .map(|c| {
            let image = c.as_ref().and_then(|u| images.get(u));
            (image, image.and_then(|i| shape(&i.bytes)).unwrap_or(1.0))
        })
        .collect();
    let mut y = 0.0;
    for row in shapes.chunks(3) {
        let room = WIDTH as f32 - gap * (row.len() - 1) as f32;
        let wide: f32 = row.iter().map(|(_, a)| a).sum();
        let high = (room / wide).clamp(ROW.0, ROW.1);
        let mut x = 0.0;
        for (image, a) in row {
            let w = room * a / wide;
            match image {
                Some(image) => svg.image(image.bytes.clone(), (x, y, w, high), true),
                None => svg.raw(&format!(
                    r#"<rect x="{x}" y="{y}" width="{w}" height="{high}" fill="{TILE}"/>"#
                )),
            }
            x += w + gap;
        }
        y += high + gap;
    }
    y - gap
}

/// The least and most a collage's row is tall.
const ROW: (f32, f32) = (220.0, 360.0);

/// An image's width over its height, read from its header.
fn shape(bytes: &[u8]) -> Option<f32> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    (h > 0).then(|| w as f32 / h as f32)
}

fn soon(svg: &mut Svg, year: Year, photos: i64) {
    let kick = Style {
        spacing: 4.0,
        ..Style::new(Font::Inter, 34.0, ACCENT)
    };
    centered(svg, &kicker(year), kick, 620.0);
    let count = format!("{photos}/{MINIMUM}");
    centered(svg, &count, Style::new(Font::Syne, 260.0, WHITE), 900.0);
    let more = MINIMUM - photos;
    let noun = if more == 1 { "photo" } else { "photos" };
    let line = format!("Post {more} more {noun}");
    let size = fitted(&line, Font::Syne, 72.0, INNER);
    centered(svg, &line, Style::new(Font::Syne, size, WHITE), 1060.0);
    let then = format!("to unwrap your {}", year.year);
    centered(svg, &then, Style::new(Font::Inter, 44.0, MUTED), 1140.0);
}

fn unshared(svg: &mut Svg, year: Year, name: &str) {
    let size = fitted(name, Font::Syne, 84.0, INNER);
    centered(svg, name, Style::new(Font::Syne, size, WHITE), 860.0);
    let line = format!("hasn't shared their {}", year.year);
    centered(svg, &line, Style::new(Font::Inter, 48.0, TEXT), 950.0);
    centered(
        svg,
        "on Grain yet",
        Style::new(Font::Inter, 48.0, MUTED),
        1015.0,
    );
}

/// The year's words at the head of a slide, in `accent`.
fn head(svg: &mut Svg, year: Year, accent: &'static str) {
    let kick = Style {
        spacing: 4.0,
        ..Style::new(Font::Inter, 34.0, accent)
    };
    svg.text(&kicker(year), kick, (PAD, 230.0), 0.0);
}

/// The noun for `count`: `one`, or `many`.
fn noun<'a>(count: i64, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 { one } else { many }
}

/// What the year counts: its photos large, the rest in tiles two by two,
/// those it has none of left out, and its months below, in sky blue.
fn numbers(svg: &mut Svg, year: Year, n: &Numbers, m: &[i64; 12]) {
    head(svg, year, SKY);
    let big = thousands(n.photos);
    let size = fitted(&big, Font::Syne, 220.0, INNER);
    svg.text(&big, Style::new(Font::Syne, size, WHITE), (PAD, 440.0), 0.0);
    let sub = format!(
        "{} in {} {}",
        noun(n.photos, "photo", "photos"),
        thousands(n.galleries),
        noun(n.galleries, "gallery", "galleries")
    );
    svg.text(&sub, Style::new(Font::Inter, 44.0, TEXT), (PAD, 520.0), 0.0);
    let tiles = [
        (n.favorites, noun(n.favorites, "favorite", "favorites")),
        (
            n.followers,
            noun(n.followers, "new follower", "new followers"),
        ),
        (n.stories, noun(n.stories, "story", "stories")),
        (n.comments, noun(n.comments, "comment", "comments")),
    ];
    let (gap, high) = (28.0, 220.0);
    let w = (INNER - gap) / 2.0;
    let value = Style::new(Font::Syne, 80.0, WHITE);
    let label = Style::new(Font::Inter, 38.0, MUTED);
    let shown = tiles.into_iter().filter(|(count, _)| *count > 0);
    for (i, (count, words)) in shown.enumerate() {
        let x = PAD + (i % 2) as f32 * (w + gap);
        let y = 600.0 + (i / 2) as f32 * (high + gap);
        svg.raw(&format!(
            r#"<rect x="{x}" y="{y}" width="{w}" height="{high}" rx="28" fill="{WHITE}" fill-opacity="0.07"/>"#
        ));
        let value = Style {
            size: fitted(&thousands(count), Font::Syne, 80.0, w - 80.0),
            ..value
        };
        svg.text(&thousands(count), value, (x + 40.0, y + 120.0), 0.0);
        svg.text(words, label, (x + 40.0, y + 178.0), 0.0);
    }
    months(svg, m, SKY);
}

/// The year's photos in each month above the foot, its busiest drawn in
/// `accent` and named below them.
fn months(svg: &mut Svg, m: &[i64; 12], accent: &'static str) {
    let top = m.iter().copied().max().unwrap_or(0);
    let most = busiest(m);
    let (base, tall, gap) = (1480.0, 260.0, 14.0);
    let w = (INNER - gap * 11.0) / 12.0;
    let letter = Style::new(Font::Inter, 28.0, MUTED);
    for (i, n) in m.iter().enumerate() {
        let h = (tall * *n as f32 / top.max(1) as f32).max(10.0);
        let x = PAD + i as f32 * (w + gap);
        let (fill, opacity) = if i == most {
            (accent, 1.0)
        } else {
            (WHITE, 0.22)
        };
        svg.raw(&format!(
            r#"<rect x="{x}" y="{}" width="{w}" height="{h}" rx="10" fill="{fill}" fill-opacity="{opacity}"/>"#,
            base - h
        ));
        svg.text(&MONTHS[i][..1], letter, (x + w / 2.0, base + 44.0), 0.5);
    }
    let said = format!("Most photos in {}", MONTHS[most]);
    svg.text(
        &said,
        Style::new(Font::Inter, 40.0, accent),
        (PAD, 1590.0),
        0.0,
    );
}

/// `photo`, blurred and darkened across the slide, under what it shows:
/// made small and blurred there, then drawn large, which costs a blur of
/// a few thousand pixels rather than of the slide's two million. One that
/// does not decode is left out.
fn backdrop(svg: &mut Svg, photo: &Fetched) {
    if let Some(soft) = softened(&photo.bytes) {
        svg.image(soft, (0.0, 0.0, WIDTH as f32, HEIGHT as f32), true);
        svg.raw(&format!(
            r##"<rect width="{WIDTH}" height="{HEIGHT}" fill="{GROUND}" fill-opacity="0.6"/><linearGradient id="settle" x1="0" y1="0" x2="0" y2="1"><stop offset="0.6" stop-color="{GROUND}" stop-opacity="0"/><stop offset="1" stop-color="{GROUND}" stop-opacity="0.7"/></linearGradient><rect width="{WIDTH}" height="{HEIGHT}" fill="url(#settle)"/>"##
        ));
    }
}

/// `photo` made small and soft, as a PNG.
fn softened(photo: &[u8]) -> Option<std::sync::Arc<Vec<u8>>> {
    let small = image::load_from_memory(photo)
        .ok()?
        .thumbnail(90, 160)
        .blur(3.0);
    let mut png = std::io::Cursor::new(Vec::new());
    small.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(std::sync::Arc::new(png.into_inner()))
}

/// The card a camera is drawn on, and its words.
const CREAM: &str = "#f8f5ee";
const INK: &str = "#111111";
const FAINT: &str = "#78716c";

/// Makers whose names are two words, as a card names a camera.
const MAKERS: [&str; 2] = ["Zenza Bronica", "Phase One"];

/// A camera, as a card names it, as its maker and its model: `Fujifilm`,
/// `X-E3`; a name of one word is its model alone.
pub fn maker(camera: &str) -> (&str, &str) {
    let two = MAKERS.iter().find(|m| camera.starts_with(&format!("{m} ")));
    let split = two.map_or_else(|| camera.find(' '), |m| Some(m.len()));
    match split {
        Some(at) => (&camera[..at], camera[at..].trim_start()),
        None => ("", camera),
    }
}

/// The gear slide: the first camera on a card, under `photo`, one it took,
/// its maker small and its model on one line, the share of photos it took,
/// the focal length most used and the lens used at it; the others below.
fn gear(svg: &mut Svg, year: Year, g: &Gear, photo: Option<&Fetched>) {
    head(svg, year, ACCENT);
    let (first, n) = g.cameras.first().cloned().unwrap_or_default();
    let (make, model) = maker(&first);
    let (x, y, w) = (PAD, 300.0, INNER);
    let (top, h) = (620.0, 1140.0);
    let turn = format!(
        r#"<g transform="rotate(-2 {} {})">"#,
        x + w / 2.0,
        y + h / 2.0
    );
    svg.raw(&turn);
    svg.raw(&format!(
        r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="40" fill="{CREAM}"/>"#
    ));
    match photo {
        Some(photo) => svg.rounded(photo.bytes.clone(), (x, y, w, top + 40.0), 40.0),
        None => svg.raw(&format!(
            r#"<rect x="{x}" y="{y}" width="{w}" height="{}" rx="40" fill="{TILE}"/>"#,
            top + 40.0
        )),
    }
    svg.raw(&format!(
        r#"<rect x="{x}" y="{}" width="{w}" height="40" fill="{CREAM}"/>"#,
        y + top
    ));
    let (left, room) = (x + 48.0, w - 96.0);
    let at = y + top;
    let label = |size: f32| Style {
        spacing: size * 0.15,
        ..Style::new(Font::Inter, size, FAINT)
    };
    svg.text(&make.to_uppercase(), label(32.0), (left, at + 90.0), 0.0);
    let size = fitted(model, Font::Syne, 130.0, room);
    svg.text(
        model,
        Style::new(Font::Syne, size, INK),
        (left, at + 220.0),
        0.0,
    );
    let share = format!("{}% of my photos", n * 100 / g.of.max(1));
    let said = Style::new(Font::Inter, 40.0, FAINT);
    svg.text(&share, said, (left, at + 290.0), 0.0);
    svg.raw(&format!(
        r##"<line x1="{left}" y1="{0}" x2="{1}" y2="{0}" stroke="#d6d3d1" stroke-width="3" stroke-dasharray="10 10"/>"##,
        at + 345.0,
        left + room
    ));
    let mut lens_at = left;
    if let Some(focal) = g.focal {
        let mm = format!("{focal}mm");
        let style = Style::new(Font::Syne, 72.0, INK);
        svg.text(&mm, style, (left, at + 440.0), 0.0);
        svg.text("MOST USED", label(26.0), (left, at + 490.0), 0.0);
        lens_at = left + style.measure(&mm) + 60.0;
    }
    if let Some(lens) = &g.lens {
        let space = left + room - lens_at;
        let style = Style::new(Font::Inter, 38.0, INK);
        for (i, row) in wrapped(lens, style, space).iter().take(2).enumerate() {
            let words = fit(row, Font::Inter, 38.0, space);
            svg.text(&words, style, (lens_at, at + 410.0 + i as f32 * 46.0), 0.0);
        }
        svg.text("LENS", label(26.0), (lens_at, at + 490.0), 0.0);
    }
    svg.raw("</g>");
    let rest: Vec<&str> = g.cameras.iter().skip(1).map(|(c, _)| c.as_str()).collect();
    if !rest.is_empty() {
        let words = Style::new(Font::Inter, 36.0, MUTED);
        svg.text("Also", words, (PAD, 1560.0), 0.0);
        let chip = Style::new(Font::Inter, 34.0, WHITE);
        let mut cx = PAD + words.measure("Also") + 24.0;
        for camera in rest {
            let w = (chip.measure(camera) + 56.0).min(WIDTH as f32 - PAD - cx);
            let shown = fit(camera, Font::Inter, 34.0, w - 56.0);
            svg.raw(&format!(
                r#"<rect x="{cx}" y="1512" width="{w}" height="64" rx="32" fill="{WHITE}" fill-opacity="0.14"/>"#
            ));
            svg.text(&shown, chip, (cx + w / 2.0, 1556.0), 0.5);
            cx += w + 16.0;
        }
    }
}

/// Where the year was: how many regions, large, in how many countries,
/// and its top places as stamps two by two, each its cover, its name and
/// what it has there, set a little askew, in mint.
fn places(
    svg: &mut Svg,
    year: Year,
    p: &Places,
    covers: &[Option<String>],
    images: &HashMap<String, Fetched>,
) {
    head(svg, year, MINT);
    let big = Style::new(Font::Syne, 150.0, WHITE);
    svg.text(&thousands(p.places as i64), big, (PAD, 390.0), 0.0);
    let word = noun(p.places as i64, "region", "regions");
    let size = fitted(word, Font::Syne, 150.0, INNER);
    svg.text(word, Style { size, ..big }, (PAD, 520.0), 0.0);
    if p.countries > 0 {
        let countries = p.countries as i64;
        let sub = format!(
            "in {} {}",
            thousands(countries),
            noun(countries, "country", "countries")
        );
        svg.text(&sub, Style::new(Font::Inter, 44.0, TEXT), (PAD, 600.0), 0.0);
    }
    let (gap, high, inset) = (40.0, 460.0, 24.0);
    let w = (INNER - gap) / 2.0;
    let room = w - inset * 2.0;
    let name = Style::new(Font::Syne, 38.0, WHITE);
    let detail = Style::new(Font::Inter, 32.0, MINT);
    for (i, place) in p.top.iter().enumerate() {
        let x = PAD + (i % 2) as f32 * (w + gap);
        let y = 690.0 + (i / 2) as f32 * (high + gap);
        let tilt = [-2.0, 1.5, 1.5, -1.5][i % 4];
        svg.raw(&format!(
            r#"<g transform="rotate({tilt} {} {})"><rect x="{x}" y="{y}" width="{w}" height="{high}" rx="28" fill="{WHITE}" fill-opacity="0.06" stroke="{WHITE}" stroke-opacity="0.16" stroke-width="2"/>"#,
            x + w / 2.0,
            y + high / 2.0
        ));
        let photo = (x + inset, y + inset, room, 230.0);
        match covers
            .get(i)
            .cloned()
            .flatten()
            .and_then(|u| images.get(&u))
        {
            Some(image) => svg.rounded(image.bytes.clone(), photo, 18.0),
            None => svg.raw(&format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="18" fill="{TILE}"/>"#,
                photo.0, photo.1, photo.2, photo.3
            )),
        }
        // Its name broken at spaces and hyphens ("AUVERGNE-RHÔNE-ALPES"),
        // smaller where it takes three lines ("DISTRICT OF COLUMBIA").
        let mut at = y + inset + 230.0 + 56.0;
        let named = place.name.to_uppercase().replace('-', "- ");
        let (mut style, mut step) = (name, 42.0);
        let mut lines = wrapped(&named, style, room);
        if lines.len() > 2 {
            (style.size, step) = (32.0, 38.0);
            lines = wrapped(&named, style, room);
        }
        for line in lines.iter().take(3) {
            let line = line.replace("- ", "-");
            let size = fitted(&line, Font::Syne, style.size, room);
            svg.text(&line, Style { size, ..style }, (x + inset, at), 0.0);
            at += step;
        }
        let words = format!(
            "{} {} · {} {}",
            thousands(place.galleries),
            noun(place.galleries, "gallery", "galleries"),
            thousands(place.photos),
            noun(place.photos, "photo", "photos")
        );
        let words = fit(&words, Font::Inter, 32.0, room);
        svg.text(&words, detail, (x + inset, at + 6.0), 0.0);
        svg.raw("</g>");
    }
}

/// `text` in lines of words that each fit `width` at `style`.
fn wrapped(text: &str, style: Style, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if style.measure(&format!("{line} {word}")) <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// How far down the type's photo reaches.
const PHOTO: f32 = 900.0;

/// The year's cover: `photo` across the slide, darkening toward its foot,
/// and over it the year, large, and how many photos it has in how many
/// galleries.
fn cover(svg: &mut Svg, year: Year, (photos, galleries): (i64, i64), photo: Option<&Fetched>) {
    if let Some(photo) = photo {
        svg.image(
            photo.bytes.clone(),
            (0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            true,
        );
        svg.raw(&format!(
            r##"<linearGradient id="dusk" x1="0" y1="0" x2="0" y2="1"><stop offset="0.3" stop-color="#000" stop-opacity="0.05"/><stop offset="0.55" stop-color="#000" stop-opacity="0.55"/><stop offset="1" stop-color="#000" stop-opacity="0.9"/></linearGradient><rect width="{WIDTH}" height="{HEIGHT}" fill="url(#dusk)"/>"##
        ));
    }
    let kick = Style {
        spacing: 6.0,
        ..Style::new(Font::Inter, 36.0, AMBER)
    };
    svg.text("MY YEAR ON GRAIN", kick, (PAD, 1110.0), 0.0);
    let big = Style {
        spacing: -0.04 * 340.0,
        ..Style::new(Font::Syne, 340.0, WHITE)
    };
    let short = format!("’{:02}", year.year % 100);
    svg.text(&short, big, (PAD - 10.0, 1420.0), 0.0);
    let lede = format!(
        "{} {} in {} {}",
        thousands(photos),
        noun(photos, "photo", "photos"),
        thousands(galleries),
        noun(galleries, "gallery", "galleries")
    );
    svg.text(
        &lede,
        Style::new(Font::Inter, 48.0, TEXT),
        (PAD, 1540.0),
        0.0,
    );
}

/// The photographer's type, `name`, under `photo` fading out into the
/// ground and its glow, and `lines`, what it is by and the part the
/// account plays.
fn kind(svg: &mut Svg, year: Year, name: &str, lines: &[String], photo: Option<&Fetched>) {
    if let Some(photo) = photo {
        // The photo's own alpha fades, by a mask, so what shows below it
        // is the ground as it is, glow and all, with no edge between.
        svg.raw(&format!(
            r##"<linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0.5" stop-color="#fff"/><stop offset="1" stop-color="#000"/></linearGradient><mask id="out"><rect width="{WIDTH}" height="{PHOTO}" fill="url(#fade)"/></mask><g mask="url(#out)">"##
        ));
        svg.image(photo.bytes.clone(), (0.0, 0.0, WIDTH as f32, PHOTO), true);
        svg.raw("</g>");
    }
    let label = Style {
        spacing: 4.0,
        ..Style::new(Font::Inter, 34.0, ACCENT)
    };
    let said = format!("MY PHOTOGRAPHER TYPE · {}", year.year);
    svg.text(&said, label, (PAD, PHOTO + 80.0), 0.0);
    let longest = name.split_whitespace().max_by(|a, b| {
        let measure = |w: &str| Style::new(Font::Syne, 150.0, WHITE).measure(w);
        measure(a).total_cmp(&measure(b))
    });
    let size = fitted(longest.unwrap_or(name), Font::Syne, 150.0, INNER);
    let title = Style::new(Font::Syne, size, WHITE);
    let mut y = PHOTO + 80.0 + size * 1.1;
    for row in wrapped(name, title, INNER) {
        svg.text(&row, title, (PAD, y), 0.0);
        y += size;
    }
    let words = Style::new(Font::Inter, 46.0, TEXT);
    y += 40.0;
    for line in lines {
        for row in wrapped(line, words, INNER) {
            svg.text(&row, words, (PAD, y), 0.0);
            y += 62.0;
        }
        y += 26.0;
    }
}

/// The foot, from `left` to `right` about the line `middle`, at `scale`
/// of a slide's: the avatar, the name above the handle, and grain's name
/// at the right, centered on one another.
fn foot(
    svg: &mut Svg,
    name: &str,
    handle: &str,
    avatar: Option<&Fetched>,
    (left, right, middle): (f32, f32, f32),
    scale: f32,
) {
    let face = 96.0 * scale;
    let gap = 24.0 * scale;
    let mut x = left;
    if let Some(avatar) = avatar {
        svg.round(avatar.bytes.clone(), (x + face / 2.0, middle, face / 2.0));
        x += face + gap;
    }
    let brand = Style {
        spacing: -0.02 * 64.0 * scale,
        ..Style::new(Font::Syne, 64.0 * scale, WHITE)
    };
    let (brand_ascent, brand_height) = brand.line();
    let y = middle - brand_height / 2.0 + brand_ascent;
    svg.text("grain", brand, (right, y), 1.0);
    let room = right - brand.measure("grain") - gap - x;
    let name_style = Style::new(Font::Inter, 40.0 * scale, WHITE);
    let handle_style = Style::new(Font::Inter, 32.0 * scale, MUTED);
    let (name_ascent, name_height) = name_style.line();
    let (handle_ascent, handle_height) = handle_style.line();
    let between = 6.0 * scale;
    let top = middle - (name_height + between + handle_height) / 2.0;
    let name = fit(name, Font::Inter, name_style.size, room);
    svg.text(&name, name_style, (x, top + name_ascent), 0.0);
    let handle = fit(&format!("@{handle}"), Font::Inter, handle_style.size, room);
    let below = top + name_height + between + handle_ascent;
    svg.text(&handle, handle_style, (x, below), 0.0);
}

#[cfg(test)]
mod tests {
    use super::maker;

    #[test]
    fn a_camera_is_its_maker_and_its_model() {
        assert_eq!(maker("Fujifilm X-E3"), ("Fujifilm", "X-E3"));
        assert_eq!(maker("Apple iPhone 17 Pro"), ("Apple", "iPhone 17 Pro"));
        assert_eq!(maker("Zenza Bronica SQ-Ai"), ("Zenza Bronica", "SQ-Ai"));
        assert_eq!(maker("Hasselblad"), ("", "Hasselblad"));
    }
}
