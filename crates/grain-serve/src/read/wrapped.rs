//! `social.grain.unspecced.getYearInReview`: an account's year on Grain,
//! its Wrapped, as slides, each a picture grain-serve draws
//! ([`crate::og::wrapped`]) at a URL this answers.
//!
//! A year is the galleries the account posted in it, by the year their
//! `createdAt` names, that have photos and its feed lists ([`listed`]).
//! It is unwrapped once they hold [`MINIMUM`] photos; short of that, its
//! slide says how many more it needs. A year is anyone's to see, as all it
//! counts is public on the network, and so is the card a link to it
//! unfurls into, its Top Nine once unwrapped. An account once shared a year
//! (`social.grain.unspecced.shareYearInReview`) before anyone saw it; the
//! procedure still answers, for the app builds that call it, but nothing
//! reads what it keeps.
//!
//! To its own account, the year answers the Bluesky post sharing it, its
//! slides as a gallery, and each slide as a story, as records to write,
//! each picture an `{"$upload": <its URL>}` the writer uploads in its
//! place.
//!
//! The Top Nine are the galleries of the year the most accounts
//! favorited, as a gallery's view counts them, the latest first among
//! equals.

use super::actor::withheld;
use super::feed::listed;
use super::moderation::shown;
use super::{Params, Reader};
use crate::App;
use crate::index::preferences::notice_dismissed;
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// The procedure that once shared a year, or stopped sharing it: kept for
/// the app builds that call it, though every year is anyone's to see.
pub const SHARE: &str = "social.grain.unspecced.shareYearInReview";

/// The photos a year needs to be unwrapped.
pub const MINIMUM: i64 = 5;

/// How many galleries the Top Nine shows.
pub const TOP: i64 = 9;

/// The first year Grain had, as the lexicon's `year` has its minimum.
pub const FIRST: i64 = 2024;

/// A slide's size: a phone's screen, as a story's.
pub const WIDTH: u32 = 1080;
pub const HEIGHT: u32 = 1920;

/// A year asked about, and whether it is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Year {
    pub year: i64,
    pub over: bool,
}

impl Year {
    /// The year `asked`, or by default the year now in December and the
    /// one before it otherwise, the latest whose Wrapped is out: refused
    /// where it has not begun.
    pub fn asked(asked: Option<i64>) -> Result<Year, Failure> {
        let now = grain::keys::now_iso();
        let this: i64 = now[..4].parse().expect("an ISO time starts with its year");
        let december = &now[5..7] == "12";
        let year = asked.unwrap_or(if december { this } else { this - 1 });
        if year > this {
            return Err(Failure::invalid(format!("{year} has not begun")));
        }
        Ok(Year {
            year,
            over: year < this,
        })
    }

    /// The year on offer on `today` (an ISO time): the year itself all
    /// December, and through January the year just over.
    pub fn season(today: &str) -> Option<Year> {
        let this: i64 = today[..4].parse().ok()?;
        match &today[5..7] {
            "12" => Some(Year {
                year: this,
                over: false,
            }),
            "01" => Some(Year {
                year: this - 1,
                over: true,
            }),
            _ => None,
        }
    }

    /// The bounds of a `createdAt` in it, as text: from its number up to
    /// the next year's.
    pub(super) fn bounds(self) -> (String, String) {
        (self.year.to_string(), (self.year + 1).to_string())
    }
}

/// The announcement of Home's card offering `year`, as an account
/// dismisses it.
pub fn notice(year: i64) -> String {
    format!("yearInReview-{year}")
}

/// The listed galleries `?1` posted from `?2` up to `?3`, and the photos
/// in them.
pub fn counts_sql() -> String {
    format!(
        "SELECT count(DISTINCT g.uri), count(DISTINCT i.item) FROM gallery g
           JOIN gallery_item i ON i.gallery = g.uri
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}",
        listed("g")
    )
}

/// The `?4` listed galleries `?1` posted from `?2` up to `?3` the most
/// accounts favorited, each with how many, the latest first among equals.
pub fn top_sql() -> String {
    format!(
        "SELECT g.uri, (SELECT count(DISTINCT f.did) FROM favorite f WHERE f.subject = g.uri) AS n
         FROM gallery g
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
         ORDER BY n DESC, g.created_at DESC, g.uri DESC LIMIT ?4",
        listed("g")
    )
}

/// The stories `?1` posted from `?2` up to `?3`.
const STORIES_SQL: &str =
    "SELECT count(*) FROM story s WHERE s.did = ?1 AND s.created_at >= ?2 AND s.created_at < ?3";

/// The favorites, and the comments, others gave the listed galleries `?1`
/// posted from `?2` up to `?3`, by accounts shown.
pub fn given_sql() -> String {
    format!(
        "SELECT
           (SELECT count(DISTINCT f.did || ' ' || f.subject) FROM gallery g
              JOIN favorite f ON f.subject = g.uri
            WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
              AND f.did <> ?1 AND {}),
           (SELECT count(*) FROM gallery g JOIN comment c ON c.subject = g.uri
            WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
              AND c.did <> ?1 AND {})",
        listed("g"),
        shown("f.did"),
        listed("g"),
        shown("c.did"),
    )
}

/// The accounts that began following `?1` from `?2` up to `?3`, of
/// follows that count ([`crate::index::private::counts`]).
pub fn followers_sql() -> String {
    format!(
        "SELECT count(DISTINCT f.did) FROM follow f
         WHERE f.subject = ?1 AND f.created_at >= ?2 AND f.created_at < ?3 AND {}",
        crate::index::private::counts("f")
    )
}

/// The EXIF of each photo in the listed galleries `?1` posted from `?2`
/// up to `?3`: its make and model, lens and focal length in 35mm, as
/// records keep them.
pub fn gear_sql() -> String {
    format!(
        "SELECT e.make, e.model, e.lens_model, e.focal_length_in35mm_format
         FROM gallery g JOIN gallery_item i ON i.gallery = g.uri
           JOIN photo_exif e ON e.photo = i.item
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}",
        listed("g")
    )
}

/// The photos `?1` posted from `?2` up to `?3` in listed galleries, by
/// the month of the gallery's `createdAt`, `01` to `12`.
pub fn months_sql() -> String {
    format!(
        "SELECT substr(g.created_at, 6, 2), count(DISTINCT i.item) FROM gallery g
           JOIN gallery_item i ON i.gallery = g.uri
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
         GROUP BY 1",
        listed("g")
    )
}

/// The listed galleries with a place `?1` posted from `?2` up to `?3`:
/// each one's URI and address, its photos, and how many accounts
/// favorited it.
pub fn places_sql() -> String {
    format!(
        "SELECT g.uri, g.address,
           (SELECT count(*) FROM gallery_item i WHERE i.gallery = g.uri),
           (SELECT count(DISTINCT f.did) FROM favorite f WHERE f.subject = g.uri)
         FROM gallery g
         WHERE g.did = ?1 AND g.created_at >= ?2 AND g.created_at < ?3 AND {}
           AND g.location IS NOT NULL",
        listed("g")
    )
}

/// A region a year's galleries were in: the state or province its
/// address names, or, naming none, its country. Never a town or the
/// place a gallery was tagged with, which can be a street or a café: a
/// card that is shared names no more than a region.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub galleries: i64,
    pub photos: i64,
    /// Its gallery the most accounts favorited, to show it by.
    pub gallery: String,
    favorites: i64,
}

/// Where a year's galleries were.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// Its four places with the most photos.
    pub top: Vec<Place>,
    /// How many regions, and countries, it was in.
    pub places: usize,
    pub countries: usize,
}

/// What a year counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Numbers {
    pub photos: i64,
    pub galleries: i64,
    pub stories: i64,
    /// Others' favorites of the year's galleries.
    pub favorites: i64,
    /// Others' comments on them.
    pub comments: i64,
    /// The accounts that began following it in the year.
    pub followers: i64,
}

/// What a year was shot with, by its photos' EXIF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gear {
    /// Its three cameras the most photos were taken with, as a card names
    /// them ([`super::camera::clean`]), and how many each: scanners left
    /// out, which a film photo names in its camera's place.
    pub cameras: Vec<(String, i64)>,
    /// The photos that name their camera.
    pub of: i64,
    /// The focal length in 35mm most used, and the lens most used at it.
    pub focal: Option<i64>,
    pub lens: Option<String>,
}

/// Whether a camera, as a card names it, is a scanner, which a film photo
/// names in its camera's place.
pub fn scanner(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "scanner",
        "plustek",
        "opticfilm",
        "perfection",
        "coolscan",
        "noritsu",
        "frontier",
        "pakon",
        "flextight",
        "imacon",
        "canoscan",
    ]
    .iter()
    .any(|s| name.contains(s))
}

/// Whether a lens's name says which lens it is: a lens with no chip names
/// its aperture `f/--`.
fn named_lens(lens: &str) -> bool {
    !lens.trim().is_empty() && !lens.contains("--")
}

/// The value most of `values` are, the least among equals.
fn most<T: Ord>(values: impl Iterator<Item = T>) -> Option<T> {
    let mut tally = std::collections::BTreeMap::new();
    for v in values {
        *tally.entry(v).or_insert(0) += 1;
    }
    let top = tally.values().copied().max()?;
    tally.into_iter().find(|(_, n)| *n == top).map(|(v, _)| v)
}

/// A whole EXIF value (an ISO, a focal length in 35mm) as a record keeps
/// it: scaled by a million, or, under a million, as written
/// ([`super::views::exif_view`]).
pub(super) fn whole(v: i64) -> Option<i64> {
    match v {
        v if v <= 0 => None,
        v if v < 1_000_000 => Some(v),
        v => Some((v as f64 / 1_000_000.0).round() as i64),
    }
}

/// An f-number as a record keeps it, scaled by a million.
pub(super) fn aperture_of(v: i64) -> Option<f64> {
    (v > 0).then_some(v as f64 / 1_000_000.0)
}

impl Reader<'_> {
    /// How many listed galleries `did` posted in `year`, and the photos
    /// in them.
    pub fn year_counts(&self, did: &str, year: Year) -> rusqlite::Result<(i64, i64)> {
        let (from, to) = year.bounds();
        let counts: Vec<(i64, i64)> = self.all(&counts_sql(), params![did, from, to])?;
        Ok(counts.into_iter().next().unwrap_or_default())
    }

    /// `did`'s Top Nine of `year`: each gallery's URI, and how many
    /// accounts favorited it.
    pub fn top_nine(&self, did: &str, year: Year) -> rusqlite::Result<Vec<(String, i64)>> {
        let (from, to) = year.bounds();
        self.all(&top_sql(), params![did, from, to, TOP])
    }

    /// What `did`'s `year` counts, its photos and galleries already
    /// counted ([`Reader::year_counts`]).
    pub fn year_numbers(
        &self,
        did: &str,
        year: Year,
        (galleries, photos): (i64, i64),
    ) -> rusqlite::Result<Numbers> {
        let (from, to) = year.bounds();
        let one = |sql: &str| -> rusqlite::Result<i64> {
            let n: Vec<(i64,)> = self.all(sql, params![did, from, to])?;
            Ok(n.first().map_or(0, |(n,)| *n))
        };
        let given: Vec<(i64, i64)> = self.all(&given_sql(), params![did, from, to])?;
        let (favorites, comments) = given.into_iter().next().unwrap_or_default();
        Ok(Numbers {
            photos,
            galleries,
            stories: one(STORIES_SQL)?,
            favorites,
            comments,
            followers: one(&followers_sql())?,
        })
    }

    /// What `did`'s `year` was shot with.
    pub fn year_gear(&self, did: &str, year: Year) -> rusqlite::Result<Gear> {
        type Exif = (Option<String>, Option<String>, Option<String>, Option<i64>);
        let (from, to) = year.bounds();
        let rows: Vec<Exif> = self.all(&gear_sql(), params![did, from, to])?;
        let mut cameras: Vec<(String, i64)> = Vec::new();
        let mut shot = Vec::new();
        for (make, model, lens, focal) in &rows {
            let raw = [make.as_deref(), model.as_deref()].into_iter().flatten();
            let name = super::camera::clean(&raw.collect::<Vec<_>>().join(" "));
            if scanner(&name) {
                continue;
            }
            shot.push((
                lens.as_deref().filter(|l| named_lens(l)),
                focal.and_then(whole),
            ));
            if model.is_none() || name.is_empty() {
                continue;
            }
            match cameras.iter_mut().find(|(n, _)| *n == name) {
                Some((_, count)) => *count += 1,
                None => cameras.push((name, 1)),
            }
        }
        let of = cameras.iter().map(|(_, n)| n).sum();
        cameras.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        cameras.truncate(3);
        let focal = most(shot.iter().filter_map(|(_, f)| *f));
        let at = shot.iter().filter(|(_, f)| focal.is_none() || *f == focal);
        Ok(Gear {
            cameras,
            of,
            focal,
            lens: most(at.filter_map(|(l, _)| l.map(str::to_string))),
        })
    }

    /// The photos `did` posted in each month of `year`, January first.
    pub fn year_months(&self, did: &str, year: Year) -> rusqlite::Result<[i64; 12]> {
        let (from, to) = year.bounds();
        let rows: Vec<(String, i64)> = self.all(&months_sql(), params![did, from, to])?;
        let mut months = [0; 12];
        for (month, n) in rows {
            if let Some(m) = month.parse::<usize>().ok().filter(|m| (1..=12).contains(m)) {
                months[m - 1] = n;
            }
        }
        Ok(months)
    }

    /// Where `did`'s galleries of `year` were.
    pub fn year_places(&self, did: &str, year: Year) -> rusqlite::Result<Places> {
        use crate::index::records::Json as Kept;
        type Row = (String, Option<Kept>, i64, i64);
        let (from, to) = year.bounds();
        let rows: Vec<Row> = self.all(&places_sql(), params![did, from, to])?;
        let mut places: Vec<Place> = Vec::new();
        let mut countries = std::collections::BTreeSet::new();
        for (uri, address, photos, favorites) in rows {
            let address = address.map(|a| a.0).unwrap_or_default();
            let part = |key: &str| {
                let v = address[key].as_str().map(str::trim);
                v.filter(|v| !v.is_empty()).map(str::to_string)
            };
            let country = part("country").and_then(|c| super::place::country_code(&c));
            if let Some(code) = &country {
                countries.insert(code.clone());
            }
            let country = country.map(|code| {
                let named = super::place::REGIONS.iter().find(|(c, _)| *c == code);
                named.map_or(code, |(_, name)| name.to_string())
            });
            let Some(name) = part("region").or(country) else {
                continue;
            };
            let place = match places.iter_mut().find(|p| p.name == name) {
                Some(place) => place,
                None => {
                    places.push(Place {
                        name,
                        ..Place::default()
                    });
                    places.last_mut().expect("just pushed")
                }
            };
            place.galleries += 1;
            place.photos += photos;
            if place.gallery.is_empty() || favorites > place.favorites {
                (place.gallery, place.favorites) = (uri, favorites);
            }
        }
        let count = places.len();
        places.sort_by(|a, b| b.photos.cmp(&a.photos).then_with(|| a.name.cmp(&b.name)));
        places.truncate(4);
        Ok(Places {
            top: places,
            places: count,
            countries: countries.len(),
        })
    }

    /// `did`'s year on Grain on offer `today`, as its own profile names it
    /// for Home's card (`social.grain.actor.defs#yearInReview`): in
    /// [`Year::season`], once it has its photos, to the account itself
    /// alone.
    pub fn year_offered(&self, did: &str, today: &str) -> rusqlite::Result<Option<Value>> {
        let Some(year) = Year::season(today) else {
            return Ok(None);
        };
        if self.viewer != Some(did) || self.year_counts(did, year)?.1 < MINIMUM {
            return Ok(None);
        }
        let notice = notice(year.year);
        let dismissed = notice_dismissed(self.db, did, &notice)?;
        // Every year is anyone's to see: `shared` stays, as published.
        Ok(Some(json!({
            "year": year.year,
            "final": year.over,
            "shared": true,
            "dismissed": dismissed,
            "notice": notice,
        })))
    }
}

/// `social.grain.unspecced.getYearInReview`, on a server with a public
/// URL to draw the slides at.
pub fn get_year_in_review(r: &Reader, p: &Params) -> Result<Value, Failure> {
    let Some(public) = r.public else {
        let why = "this server has no public URL to draw slides at";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let did = r.actor(p)?;
    withheld(r, &did)?;
    let asked = match p.get("year") {
        Some(year) => Some(
            year.parse::<i64>()
                .ok()
                .filter(|y| *y >= FIRST)
                .ok_or_else(|| Failure::invalid(format!("year must be a year from {FIRST}")))?,
        ),
        None => None,
    };
    let year = Year::asked(asked)?;
    let actor = r
        .profiles(&[did.as_str()])?
        .remove(&did)
        .expect("a view of each account asked");
    let name = actor["displayName"]
        .as_str()
        .filter(|n| !n.is_empty())
        .or(actor["handle"].as_str())
        .unwrap_or_default()
        .to_string();
    let own = r.viewer == Some(did.as_str());
    // The year's page, on each slide, where the slide's ⋯ copies it.
    let at = actor["handle"]
        .as_str()
        .filter(|h| *h != "handle.invalid")
        .unwrap_or(&did);
    let link = format!("{public}/profile/{at}/wrapped/{}", year.year);
    let slide = |id: &str, alt: String| {
        let image = format!("{public}/og/profile/{did}/wrapped/{}/{id}", year.year);
        let aspect_ratio = json!({"width": WIDTH, "height": HEIGHT});
        let mut slide = json!({
            "id": id,
            "image": image,
            "alt": alt,
            "aspectRatio": aspect_ratio,
            "link": link,
        });
        if own {
            slide["story"] = json!({
                "$type": "social.grain.story",
                "media": {"$upload": image},
                "aspectRatio": aspect_ratio,
            });
        }
        slide
    };
    let mut answer = json!({
        "actor": actor,
        "year": year.year,
        "final": year.over,
        // Every year is anyone's to see: `shared` stays, as published.
        "shared": true,
        "minimum": MINIMUM,
        "card": format!("{public}/og/profile/{did}/wrapped/{}", year.year),
        "viewer": {"own": own},
    });
    let (galleries, photos) = r.year_counts(&did, year)?;
    answer["galleryCount"] = galleries.into();
    answer["photoCount"] = photos.into();
    answer["counts"] = format!(
        "{} in {}.",
        counted(photos, "photo", "photos"),
        counted(galleries, "gallery", "galleries")
    )
    .into();
    if photos < MINIMUM {
        // Nothing to show but, to its account, how many more it needs.
        answer["slides"] = match own {
            true => {
                let alt = format!(
                    "{photos} of {MINIMUM} photos in your {}: post {} more to unwrap it.",
                    year.year,
                    MINIMUM - photos
                );
                json!([slide("soon", alt)])
            }
            false => json!([]),
        };
        return Ok(answer);
    }
    let top = r.top_nine(&did, year)?;
    let uris: Vec<&str> = top.iter().map(|(uri, _)| uri.as_str()).collect();
    let views = r.galleries_at(&uris)?;
    let titles: Vec<String> = top
        .iter()
        .filter_map(|(uri, n)| {
            let view = views.iter().find(|v| v["uri"] == uri.as_str())?;
            let title = view["title"].as_str().unwrap_or_default();
            let noun = if *n == 1 { "favorite" } else { "favorites" };
            Some(format!("{title}, {n} {noun}"))
        })
        .collect();
    let whose = if own {
        "Your".into()
    } else {
        format!("{name}'s")
    };
    let so_far = if year.over { "" } else { " so far" };
    let alt = format!(
        "{whose} Top Nine of {}{so_far}, the galleries people loved most: {}.",
        year.year,
        titles.join("; ")
    );
    let numbers = r.year_numbers(&did, year, (galleries, photos))?;
    let gear = r.year_gear(&did, year)?;
    let months = r.year_months(&did, year)?;
    let counts = format!(
        "{} {}",
        numbers_alt(&whose, year, &numbers),
        months_said(&months)
    );
    let cover = format!(
        "{whose} year on Grain, {}: {} in {}.",
        named(year),
        counted(numbers.photos, "photo", "photos"),
        counted(numbers.galleries, "gallery", "galleries")
    );
    let mut slides = vec![
        slide("cover", cover),
        slide("numbers", counts),
        slide("top-nine", alt),
    ];
    if let Some(alt) = gear_alt(&whose, year, &gear) {
        slides.push(slide("gear", alt));
    }
    let places = r.year_places(&did, year)?;
    if let Some(alt) = places_alt(&whose, year, &places) {
        slides.push(slide("places", alt));
    }
    let picked = r.photographer(&did, year)?;
    if let Some((kind, role)) = &picked {
        let mut alt = format!(
            "{whose} photographer type of {}: {}. {}.",
            named(year),
            kind.signal.name,
            kind.line("")
        );
        if let Some(role) = role {
            alt += &format!(" {}.", role.line(""));
        }
        slides.push(slide("type", alt));
    }
    let mut said = vec![format!(
        "{} in {}",
        counted(photos, "photo", "photos"),
        counted(galleries, "gallery", "galleries")
    )];
    if let Some((first, _)) = gear.cameras.first() {
        said.push(format!("shot on the {first}"));
    }
    said.push(match places.places {
        n if n > 1 => format!(
            "in {} of {}",
            counted(n as i64, "region", "regions"),
            counted(places.countries as i64, "country", "countries")
        ),
        _ => format!("the most in {}", MONTHS[busiest(&months)]),
    });
    let kind = picked.map_or(String::new(), |(k, _)| format!(" {},", k.signal.name));
    let alt = format!(
        "{whose} {} on Grain on one card, under its Top Nine:{kind} {}.",
        named(year),
        said.join(", ")
    );
    slides.push(slide("summary", alt));
    if own {
        answer["post"] = post(r, year, &link, &slides)?;
    }
    answer["slides"] = slides.into();
    answer["topNine"] = views.into();
    Ok(answer)
}

/// The Bluesky post sharing `year`, linked to at `link`: its `slides` but
/// the summary as a gallery, each picture to be uploaded from its URL,
/// and no `createdAt`, which its writer stamps.
fn post(r: &Reader, year: Year, link: &str, slides: &[Value]) -> Result<Value, Failure> {
    let text = super::cross_post::text(link, &format!("My {} on Grain", year.year), "");
    let items: Vec<Value> = slides
        .iter()
        .filter(|s| s["id"] != "summary")
        .take(super::cross_post::MAX_GALLERY)
        .map(|s| {
            json!({
                "$type": "app.bsky.embed.gallery#image",
                "image": {"$upload": s["image"]},
                "alt": s["alt"],
                "aspectRatio": s["aspectRatio"],
            })
        })
        .collect();
    Ok(json!({
        "$type": "app.bsky.feed.post",
        "text": text,
        "facets": super::cross_post::facets(r, &text)?,
        "tags": ["grainsocial"],
        "embed": {"$type": "app.bsky.embed.gallery", "items": items},
    }))
}

/// The month, January as 0, the most photos were posted in, the first
/// among equals.
pub fn busiest(months: &[i64; 12]) -> usize {
    let top = months.iter().copied().max().unwrap_or(0);
    months.iter().position(|n| *n == top).unwrap_or(0)
}

/// The months of a year, by name.
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `n`, a count, as words write it, its thousands set apart: `1,223`.
pub fn thousands(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `n` and its noun, one or many.
fn counted(n: i64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// The year as words name it: `2025`, or `2026 so far` while it runs.
fn named(year: Year) -> String {
    match year.over {
        true => year.year.to_string(),
        false => format!("{} so far", year.year),
    }
}

/// What the numbers slide says, for whoever cannot see it: what it counts
/// none of left out, as the slide leaves it out.
fn numbers_alt(whose: &str, year: Year, n: &Numbers) -> String {
    let mut parts = vec![format!(
        "{} in {}",
        counted(n.photos, "photo", "photos"),
        counted(n.galleries, "gallery", "galleries")
    )];
    if n.stories > 0 {
        parts.push(counted(n.stories, "story", "stories"));
    }
    let given = [
        (n.favorites, counted(n.favorites, "favorite", "favorites")),
        (n.comments, counted(n.comments, "comment", "comments")),
    ];
    let given: Vec<String> = given
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(_, w)| w)
        .collect();
    if !given.is_empty() {
        parts.push(format!("{} on them", given.join(" and ")));
    }
    if n.followers > 0 {
        parts.push(counted(n.followers, "new follower", "new followers"));
    }
    let last = parts.pop().expect("its photos, at least");
    let said = match parts.len() {
        0 => last,
        1 => format!("{} and {last}", parts[0]),
        _ => format!("{}, and {last}", parts.join(", ")),
    };
    format!("{whose} {} on Grain in numbers: {said}.", named(year))
}

/// What the gear slide says, where the year's photos name a camera.
fn gear_alt(whose: &str, year: Year, g: &Gear) -> Option<String> {
    let ((first, n), rest) = g.cameras.split_first()?;
    let mut alt = format!(
        "{whose} camera of {}: {first}, {}% of photos",
        named(year),
        n * 100 / g.of.max(1)
    );
    if !rest.is_empty() {
        let rest: Vec<&str> = rest.iter().map(|(c, _)| c.as_str()).collect();
        alt += &format!(", then {}", rest.join(" and "));
    }
    alt += &match (g.focal, &g.lens) {
        (Some(f), Some(lens)) => format!(". Most often at {f}mm, on {lens}"),
        (Some(f), None) => format!(". Most often at {f}mm"),
        (None, Some(lens)) => format!(". Most often on {lens}"),
        (None, None) => String::new(),
    };
    Some(alt + ".")
}

/// What the places slide says, where the year's galleries name a region.
fn places_alt(whose: &str, year: Year, p: &Places) -> Option<String> {
    let (first, rest) = p.top.split_first()?;
    let mut alt = format!(
        "{whose} {} around the world: {}",
        named(year),
        counted(p.places as i64, "region", "regions")
    );
    if p.countries > 1 {
        alt += &format!(
            " in {}",
            counted(p.countries as i64, "country", "countries")
        );
    }
    alt += &format!(
        ", the most in {} ({}, {})",
        first.name,
        counted(first.galleries, "gallery", "galleries"),
        counted(first.photos, "photo", "photos")
    );
    if !rest.is_empty() {
        let rest: Vec<&str> = rest.iter().map(|p| p.name.as_str()).collect();
        alt += &format!(", then {}", rest.join(", "));
    }
    Some(alt + ".")
}

/// What the numbers slide's months say, for whoever cannot see them.
fn months_said(months: &[i64; 12]) -> String {
    let most = busiest(months);
    format!(
        "Most photos in {}: {}.",
        MONTHS[most],
        thousands(months[most])
    )
}

#[derive(Deserialize)]
struct Sharing {
    year: i64,
    shared: bool,
}

/// `social.grain.unspecced.shareYearInReview`: the caller's year marked
/// shared, once it has its photos, or no longer, as old app builds ask;
/// every year is anyone's to see whatever it keeps.
pub async fn share_year_in_review(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let Some(index) = &app.index else {
        let why = "this server keeps no index";
        return Err(Failure::new(
            StatusCode::NOT_IMPLEMENTED,
            "MethodNotImplemented",
            why,
        ));
    };
    let did = crate::viewer::writer(&app, &headers, SHARE).await?;
    let input: Sharing = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{year, shared}}: {e}")))?;
    if input.year < FIRST {
        return Err(Failure::invalid(format!("year must be at least {FIRST}")));
    }
    let year = Year::asked(Some(input.year))?;
    if input.shared {
        let (_, photos) = index.read(|db| {
            let reader = Reader {
                db,
                cdn: &app.cdn,
                rankings: &app.rankings,
                viewer: Some(&did),
                service: app.did.as_deref(),
                moderation: app.moderation.as_deref(),
                groups: None,
                public: app.public_url.as_deref(),
                asks: None,
            };
            reader.year_counts(&did, year)
        })?;
        if photos < MINIMUM {
            let why = format!(
                "{} has {photos} of the {MINIMUM} photos it needs to be shared",
                year.year
            );
            return Err(Failure::invalid(why));
        }
    }
    index.share_year(&did, year.year, input.shared, &grain::keys::now_iso())?;
    Ok(Json(json!({"year": year.year, "shared": input.shared})))
}

/// The SQL these run, for the plan check.
#[cfg(test)]
pub fn queries() -> Vec<String> {
    vec![
        counts_sql(),
        top_sql(),
        STORIES_SQL.into(),
        given_sql(),
        followers_sql(),
        gear_sql(),
        months_sql(),
        places_sql(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdn::Cdn;
    use crate::index::Index;

    #[test]
    fn a_year_is_refused_until_it_begins() {
        let this: i64 = grain::keys::now_iso()[..4].parse().unwrap();
        assert!(Year::asked(Some(this + 1)).is_err());
        let now = Year::asked(Some(this)).unwrap();
        assert!(!now.over, "the year now is not over");
        assert!(Year::asked(Some(this - 1)).unwrap().over);
    }

    #[test]
    fn a_year_is_on_offer_from_december_through_january() {
        let season = |today: &str| Year::season(today).map(|y| (y.year, y.over));
        assert_eq!(season("2026-11-30T23:59:59.999Z"), None);
        assert_eq!(season("2026-12-01T00:00:00.000Z"), Some((2026, false)));
        assert_eq!(season("2026-12-31T23:59:59.999Z"), Some((2026, false)));
        assert_eq!(season("2027-01-31T23:59:59.999Z"), Some((2026, true)));
        assert_eq!(season("2027-02-01T00:00:00.000Z"), None);
        assert_eq!(season("2026-07-04T12:00:00.000Z"), None);
    }

    #[test]
    fn a_year_in_one_region_names_it_alone() {
        let year = Year {
            year: 2025,
            over: true,
        };
        let places = Places {
            top: vec![Place {
                name: "Oregon".into(),
                galleries: 1,
                photos: 1,
                ..Place::default()
            }],
            places: 1,
            countries: 1,
        };
        assert_eq!(
            places_alt("Your", year, &places).as_deref(),
            Some("Your 2025 around the world: 1 region, the most in Oregon (1 gallery, 1 photo).")
        );
    }

    #[test]
    fn a_running_year_with_one_camera_and_no_settings_reads_so() {
        let year = Year {
            year: 2026,
            over: false,
        };
        let gear = Gear {
            cameras: vec![("Ricoh GR II".into(), 3)],
            of: 3,
            ..Gear::default()
        };
        assert_eq!(
            gear_alt("Your", year, &gear).as_deref(),
            Some("Your camera of 2026 so far: Ricoh GR II, 100% of photos.")
        );
        assert_eq!(gear_alt("Your", year, &Gear::default()), None);
        let focal = Gear {
            focal: Some(28),
            ..gear.clone()
        };
        let alt = gear_alt("Your", year, &focal).unwrap();
        assert!(
            alt.ends_with(", 100% of photos. Most often at 28mm."),
            "{alt}"
        );
        let lens = Gear {
            lens: Some("GR LENS".into()),
            ..gear
        };
        let alt = gear_alt("Your", year, &lens).unwrap();
        assert!(
            alt.ends_with(", 100% of photos. Most often on GR LENS."),
            "{alt}"
        );
        assert!(scanner("Epson Perfection V600") && !scanner("Ricoh GR II"));
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(999), "999");
    }

    #[test]
    fn a_years_numbers_leave_out_what_it_has_none_of() {
        let year = Year {
            year: 2025,
            over: true,
        };
        let alt = |n: Numbers| numbers_alt("Your", year, &n);
        let only = Numbers {
            photos: 5,
            galleries: 1,
            ..Numbers::default()
        };
        assert_eq!(
            alt(only),
            "Your 2025 on Grain in numbers: 5 photos in 1 gallery."
        );
        let favorited = Numbers {
            favorites: 3,
            ..only
        };
        assert_eq!(
            alt(favorited),
            "Your 2025 on Grain in numbers: 5 photos in 1 gallery and 3 favorites on them."
        );
        let followed = Numbers {
            comments: 1,
            followers: 2,
            ..only
        };
        assert_eq!(
            alt(followed),
            "Your 2025 on Grain in numbers: 5 photos in 1 gallery, 1 comment on them, and 2 new followers."
        );
    }

    const ME: &str = "did:plc:me";
    const YOU: &str = "did:plc:you";

    /// An index where `ME` posted `photos` photos in 2026.
    fn posted(photos: usize) -> Index {
        let index = Index::memory().unwrap();
        let put = |uri: String, record: Value| {
            let cid = atproto::Cid::of_cbor(uri.as_bytes()).to_string();
            index
                .put_at(&uri, &cid, &record, "2026-06-01T12:00:00.000Z")
                .unwrap();
        };
        let blob = json!({"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"}, "mimeType": "image/jpeg", "size": 1});
        let gallery = format!("at://{ME}/social.grain.gallery/g");
        let made = "2026-06-01T12:00:00.000Z";
        put(
            gallery.clone(),
            json!({"$type": "social.grain.gallery", "title": "g", "createdAt": made}),
        );
        for n in 0..photos {
            let photo = format!("at://{ME}/social.grain.photo/p{n}");
            let record = json!({"$type": "social.grain.photo", "photo": blob, "alt": "", "aspectRatio": {"width": 1, "height": 1}, "createdAt": made});
            put(photo.clone(), record);
            let item = json!({"$type": "social.grain.gallery.item", "gallery": gallery, "item": photo, "position": n, "createdAt": made});
            put(format!("at://{ME}/social.grain.gallery.item/i{n}"), item);
        }
        index
    }

    /// `ME`'s year on offer `today`, asked by `viewer`.
    fn offered(index: &Index, viewer: Option<&str>, today: &str) -> Option<Value> {
        let (cdn, rankings) = (Cdn::default(), Default::default());
        index.read(|db| {
            let reader = Reader {
                db,
                cdn: &cdn,
                rankings: &rankings,
                viewer,
                service: None,
                moderation: None,
                groups: None,
                public: Some("https://grain.test"),
                asks: None,
            };
            reader.year_offered(ME, today).unwrap()
        })
    }

    #[test]
    fn a_year_is_offered_to_its_account_alone() {
        let december = "2026-12-20T12:00:00.000Z";
        let index = posted(5);
        let mine = offered(&index, Some(ME), december).unwrap();
        assert_eq!(
            mine,
            json!({"year": 2026, "final": false, "shared": true, "dismissed": false, "notice": "yearInReview-2026"})
        );
        assert_eq!(offered(&index, Some(YOU), december), None);
        assert_eq!(offered(&index, None, december), None);
        assert_eq!(offered(&index, Some(ME), "2026-11-20T12:00:00.000Z"), None);
        // Dismissed from Home, it says so; still to no one else.
        let notices = r#"[{"notice":"yearInReview-2026"}]"#;
        index
            .writing(|db| {
                db.execute(
                    "INSERT INTO preference VALUES (?1, 'dismissedNotices', ?2, ?3)",
                    params![ME, notices, december],
                )
            })
            .unwrap();
        let january = offered(&index, Some(ME), "2027-01-10T12:00:00.000Z").unwrap();
        let flags = ["final", "shared", "dismissed"].map(|k| january[k].as_bool());
        assert_eq!(flags, [Some(true); 3]);
        assert_eq!(offered(&index, Some(YOU), december), None);
        // A year short of its photos is offered to no one.
        assert_eq!(offered(&posted(4), Some(ME), december), None);
    }
}
