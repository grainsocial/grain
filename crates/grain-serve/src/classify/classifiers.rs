//! grain's classifiers: what each asks Clef, of which subjects, from what
//! state, and what its scores do: file a report (moderation's), label
//! what it scores as well (`nsfw` and `story-nsfw`), or put a gallery in
//! the photography feeds (`genre`).
//!
//! The questions, thresholds and labels are those tuned on grain's own
//! moderated data with `clef`, and `genre`'s cutoffs on prod's galleries
//! with `clef-flash`; rewording a question changes what a score means, and
//! scores every subject again ([`Classifier::version`]).

use super::clef::Signal;
use crate::index::stories::{STORY, space_story};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

/// What a classifier scores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An account, by its DID, once it has written and settled.
    Account,
    /// A record of one of these collections, as it arrives.
    Record(&'static [&'static str]),
    /// A gallery, once its author has settled, as it and its items and
    /// photos stand then: they arrive one after another, and a gallery
    /// is judged by its photos.
    Gallery,
}

/// The thing scored: an account, its `uri` its bare DID, or a record.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    pub uri: String,
    pub did: String,
    pub handle: Option<String>,
}

/// Score at or above which a signal files a report.
#[derive(Debug, Clone, Copy)]
pub enum Threshold {
    /// One for every question.
    All(f64),
    /// One a question; a question not named never files.
    Each(&'static [(&'static str, f64)]),
}

/// A classifier.
#[derive(Clone, Copy)]
pub struct Classifier {
    pub name: &'static str,
    pub kind: Kind,
    /// The requests it makes of a subject, each its questions in the
    /// shape Clef takes: most ask one. Each asks of the same state and
    /// images; their signals are judged together, and kept only once
    /// every one has answered.
    pub questions: &'static [fn() -> Value],
    pub threshold: Threshold,
    /// The label a report it files asks for, and one it gives, from the
    /// signal that crossed.
    pub label: fn(&str) -> &'static str,
    /// Whether a score past its threshold labels its subject too, by
    /// grain's labeler ([`crate::index::Index::auto_label`]), besides
    /// filing a report: the signal it labels by is then the first of its
    /// threshold's that crossed, so that the list says which label wins.
    pub labels: bool,
    /// The state the model is shown, or none to skip the subject: one a
    /// question cannot be answered of costs nothing.
    pub state: fn(&Connection, &Subject) -> rusqlite::Result<Option<Value>>,
    /// The blobs, `(did, cid)`, whose images the model is shown beside
    /// the state, at most four. The state carries their CIDs, so that a
    /// changed image is scored again.
    pub images: fn(&Value) -> Vec<(String, String)>,
    /// Whether the model is shown frames of a story's clip too, spread
    /// across it ([`super::CLIP_FRAMES`]), where its state names one
    /// (`video`).
    pub frames: bool,
    /// The Clef model it asks, where not the one grain-serve's flags name.
    pub model: Option<&'static str>,
    /// The genres a gallery it scores is in ([`crate::index`]'s
    /// `gallery_genre`), each by the signal of its name at or past its
    /// cutoff.
    pub genres: &'static [(&'static str, f64)],
}

impl Classifier {
    /// The threshold `signal` crosses at, if any.
    pub fn threshold(&self, signal: &str) -> Option<f64> {
        match self.threshold {
            Threshold::All(t) => Some(t),
            Threshold::Each(each) => each.iter().find(|(s, _)| *s == signal).map(|(_, t)| *t),
        }
    }

    /// The signal of `signals` it acts on, with its score: of those at or
    /// past their threshold, the first its threshold names where it
    /// [`Classifier::labels`], else the highest.
    pub fn crossing<'a>(&self, signals: &'a [(String, Signal)]) -> Option<(&'a str, f64)> {
        let past = |(signal, s): &'a (String, Signal)| {
            let t = self.threshold(signal)?;
            (s.score >= t).then_some((signal.as_str(), s.score))
        };
        if self.labels
            && let Threshold::Each(each) = self.threshold
        {
            let first = each.iter().find_map(|(name, _)| {
                let found = signals.iter().find(|(s, _)| s == name)?;
                past(found)
            });
            return first;
        }
        signals
            .iter()
            .filter_map(past)
            .fold(None, |top, (signal, score)| match top {
                Some((_, best)) if best >= score => top,
                _ => Some((signal, score)),
            })
    }

    /// What it asks, as a fingerprint covers it: a reworded question, or
    /// another set of images, is a new version, as is another model, or
    /// another cutoff for a genre, which scores every gallery again. One
    /// request's questions are written as they always were, so that a
    /// classifier of one is the version it was.
    pub fn version(&self) -> String {
        let asked: Vec<String> = self.questions.iter().map(|q| q().to_string()).collect();
        let questions = asked.join(":");
        match self.model {
            Some(model) => format!("{}:{model}:{questions}:{:?}", self.name, self.genres),
            None => format!("{}:{questions}", self.name),
        }
    }

    /// Whether it scores records of `collection`.
    pub fn covers(&self, collection: &str) -> bool {
        matches!(self.kind, Kind::Record(of) if of.contains(&collection))
    }
}

fn no_images(_: &Value) -> Vec<(String, String)> {
    vec![]
}

/// The classifiers, each by its name.
pub static ALL: &[Classifier] = &[
    Classifier {
        name: "gallery-spam",
        kind: Kind::Record(&["social.grain.gallery"]),
        questions: &[gallery_spam_questions],
        threshold: Threshold::All(0.6),
        label: |_| "spam",
        labels: false,
        state: gallery_spam_state,
        images: no_images,
        frames: false,
        model: None,
        genres: &[],
    },
    Classifier {
        name: "genre",
        kind: Kind::Gallery,
        questions: &[genre_questions],
        // It files nothing: its scores put galleries in the feeds.
        threshold: Threshold::Each(&[]),
        label: |_| "other",
        labels: false,
        state: genre_state,
        images: genre_images,
        frames: false,
        model: Some("clef-flash"),
        // Each the lowest at which nine in ten of the untagged galleries
        // it admitted, of 200 of prod's last 90 days scored with this
        // request, were right by their photos (2026-12-07): bw 11 of 12,
        // landscape 26 of 29 and 3 near, wildlife 4 of 5, architecture
        // 13 of 13, film 4 of 5, read from the film named in the gallery's
        // own words as much as from its photos. Street is asked and kept
        // but puts nothing in a feed: clef-flash scores a street, not
        // street photography, about one in five right at any cutoff.
        genres: &[
            ("bw", 0.5),
            ("film", 0.75),
            ("landscape", 0.8),
            ("wildlife", 0.6),
            ("architecture", 0.7),
        ],
    },
    Classifier {
        name: "impersonation",
        kind: Kind::Account,
        questions: &[impersonation_questions],
        // Only the stronger claim files: `identity_use` is kept for every
        // account, but a fan account that says so is not on its own against
        // the guidelines as written.
        threshold: Threshold::Each(&[("passing_as", 0.7)]),
        label: |_| "impersonation",
        labels: false,
        state: impersonation_state,
        images: no_images,
        frames: false,
        model: None,
        genres: &[],
    },
    Classifier {
        name: "nsfw",
        kind: Kind::Record(&["social.grain.photo"]),
        questions: NSFW_QUESTIONS,
        threshold: NSFW_THRESHOLD,
        label: nsfw_label,
        // A photo past it is labelled at once, as no one watches the
        // queue its report lands in as it arrives.
        labels: true,
        state: nsfw_state,
        images: nsfw_images,
        frames: false,
        model: None,
        genres: &[],
    },
    Classifier {
        name: "scam",
        kind: Kind::Account,
        questions: &[scam_questions],
        // Clef puts an empty-bio account at 0.55 to 0.6 on `romance_persona`,
        // grain's own among them; the personas behind real takedowns scored
        // 0.69 and up.
        threshold: Threshold::Each(&[("romance_persona", 0.65), ("financial_scam", 0.5)]),
        label: |signal| {
            if signal == "financial_scam" {
                "spam"
            } else {
                "other"
            }
        },
        labels: false,
        state: scam_state,
        images: no_images,
        frames: false,
        model: None,
        genres: &[],
    },
    Classifier {
        name: "spam",
        kind: Kind::Account,
        questions: &[spam_questions],
        threshold: Threshold::All(0.5),
        label: |_| "spam",
        labels: false,
        state: spam_state,
        images: no_images,
        frames: false,
        model: None,
        genres: &[],
    },
    Classifier {
        name: "story-nsfw",
        kind: Kind::Record(&[STORY]),
        questions: NSFW_QUESTIONS,
        threshold: NSFW_THRESHOLD,
        label: nsfw_label,
        // A story stands a day: one a moderator reached the next morning
        // would have been seen by everyone already.
        labels: true,
        state: story_nsfw_state,
        images: story_nsfw_images,
        frames: true,
        model: None,
        genres: &[],
    },
];

/// `nsfw`'s and `story-nsfw`'s thresholds, in the order their labels win.
/// `nudity` and `sexual` at 0.5 as `nsfw` filed at them before. `nudity`
/// was asked again on prod (2026-12-20) as it is now, of the photos and
/// stories moderators had decided whose pictures could still be drawn:
/// at 0.5 it labels 9 of the 15 they labelled `nudity`, as the question
/// before did, but 4 of the 41 they cleared where that one labelled 36 (a
/// bare male chest, a towel, a robe), 4 of the 14 they found `sexual`
/// rather than nude where it labelled 13, and none of 394 random photos.
/// The 4 it still labels score 0.50 to 0.64: an implied nude, a collage,
/// a figure far off in a landscape, a silhouette. `explicit` at 0.75: its
/// label, `porn`, hides more than the others do. Asked as it is, on prod
/// (2026-12-14), 986 random photos and 234 stories scored 0.47 at most, a
/// gallery a moderator found not even `sexual` 0.20, and the four photos
/// past it 0.82 to 0.91, each scoring `sexual` 0.85 or more too. Two more
/// at 0.700 and 0.702, within the image shrinking's noise of 0.7, are
/// `sexual` (0.71, 0.86) at 0.75. A moderator negating it shows the photo
/// or story again.
const NSFW_THRESHOLD: Threshold =
    Threshold::Each(&[("explicit", 0.75), ("sexual", 0.5), ("nudity", 0.5)]);

/// `nsfw`'s and `story-nsfw`'s requests: the tuned one, then `explicit`
/// apart, as asking it beside them moved their scores (`nudity` by
/// +0.13 on ordinary photos), and they were tuned asked alone.
const NSFW_QUESTIONS: &[fn() -> Value] = &[nsfw_questions, explicit_questions];

/// The label of `nsfw`'s and `story-nsfw`'s signal: what Grain's content
/// filters, as Bluesky's, hide or cover it by.
fn nsfw_label(signal: &str) -> &'static str {
    match signal {
        "explicit" => "porn",
        "sexual" => "sexual",
        _ => "nudity",
    }
}

/// The galleries an account with fewer than this has posted say too
/// little for `spam` to judge: traffic spam is a volume pattern, and one
/// spam gallery is `gallery-spam`'s to catch.
const MIN_GALLERIES: i64 = 5;

fn count(db: &Connection, sql: &str, did: &str) -> rusqlite::Result<i64> {
    db.query_row(sql, [did], |r| r.get(0))
}

/// `did`'s profile's display name and description, each if not empty.
fn profile(db: &Connection, did: &str) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let sql = "SELECT display_name, description FROM profile WHERE did = ?1 LIMIT 1";
    let found = db.query_row(sql, [did], |r| Ok((r.get(0)?, r.get(1)?)));
    let (name, bio): (Option<String>, Option<String>) = found.optional()?.unwrap_or_default();
    let some = |s: Option<String>| s.filter(|s| !s.is_empty());
    Ok((some(name), some(bio)))
}

/// Up to `limit` of `did`'s galleries, the first made first, each as its
/// title and description.
fn galleries(db: &Connection, did: &str, limit: i64) -> rusqlite::Result<Vec<Value>> {
    let sql = "SELECT title, description FROM gallery WHERE did = ?1
               ORDER BY created_at, uri LIMIT ?2";
    let mut stmt = db.prepare_cached(sql)?;
    let rows = stmt.query_map(rusqlite::params![did, limit], |r| {
        let (title, description): (String, Option<String>) = (r.get(0)?, r.get(1)?);
        let description = description.filter(|d| !d.is_empty());
        Ok(json!({ "title": title, "description": description }))
    })?;
    rows.collect()
}

fn gallery_spam_questions() -> Value {
    json!({
        "promotional_listing": {
            "type": "noul",
            "instructions": "Is this gallery the poster advertising something they profit from, rather than sharing photographs? Every gallery on grain carries photographs; judge what the text is for.",
            "criteria": {
                "true": "Sells or promotes something to the reader on the poster's behalf — a crypto platform, an ebook, a paid service, an affiliate link, a discount, a company's marketing. Use the poster's other galleries: many near-identical listings make it one.",
                "false": "Photographs shared as photographs, whatever they show. Mentioning, joking about, photographing or reviewing a product, an ad, a shop or an event is NOT a promotional listing, and neither is sharing a link to an article, a talk or one's own blog, or selling a single personal item. A photographer naming their own shop, print store, portfolio, or Ko-fi alongside their work is NOT a promotional listing — the photographs are still the point. A poster whose other galleries are varied, personal posts is sharing, not listing."
            }
        },
        "article_not_caption": {
            "type": "noul",
            "instructions": "Is the gallery's text an article or blog post that happens to carry an image, rather than a caption describing the photographs?",
            "criteria": {
                "true": "Reads as written-for-search prose with an explanatory headline and body paragraphs — the kind of content-farm article that exists to rank, not to accompany a picture.",
                "false": "A caption, a title, a place name, a date, a note about the shot or the trip, or nothing at all. Length alone does not make a caption an article: a long, personal story about the photographs is still a caption."
            }
        }
    })
}

/// A gallery's text, and the poster's others: one gallery alone cannot
/// show the pattern that tells a listing from a post. A gallery with
/// almost no text has nothing to judge; the cut is low, as a short title
/// can still be spam.
fn gallery_spam_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let sql = "SELECT title, description FROM gallery WHERE uri = ?1";
    let found = db.query_row(sql, [&s.uri], |r| Ok((r.get(0)?, r.get(1)?)));
    let Some((title, description)) = found.optional()? else {
        return Ok(None);
    };
    let (title, description): (String, Option<String>) = (title, description);
    let title = title.trim().to_string();
    let description = description.unwrap_or_default().trim().to_string();
    if title.encode_utf16().count() + description.encode_utf16().count() < 8 {
        return Ok(None);
    }
    let count = count(db, "SELECT count(*) FROM gallery WHERE did = ?1", &s.did)?;
    let sql = "SELECT title, description FROM gallery WHERE did = ?1 AND uri <> ?2
               ORDER BY created_at DESC, uri LIMIT 6";
    let mut stmt = db.prepare_cached(sql)?;
    let others = stmt.query_map([&s.did, &s.uri], |r| {
        let (title, description): (String, Option<String>) = (r.get(0)?, r.get(1)?);
        let parts: Vec<String> = [Some(title), description]
            .into_iter()
            .flatten()
            .filter(|p| !p.is_empty())
            .collect();
        Ok(parts.join(" — ").chars().take(120).collect::<String>())
    })?;
    let others = others.collect::<rusqlite::Result<Vec<String>>>()?;
    let some = |s: String| (!s.is_empty()).then_some(s);
    Ok(Some(json!({
        "title": some(title),
        "description": some(description),
        "poster": { "galleries": count, "otherGalleries": others },
    })))
}

fn genre_questions() -> Value {
    json!({
        "street": {
            "type": "noul",
            "instructions": "Is this gallery street photography? Candid photographs of people or everyday life in public places (streets, markets, transit, cafes), usually unposed."
        },
        "bw": {
            "type": "noul",
            "instructions": "Are the photographs in this gallery black and white? Black and white or monochrome: no colour, or a single tone such as sepia."
        },
        "film": {
            "type": "noul",
            "instructions": "Were the photographs in this gallery shot on film? Visible film grain, film stock colours, light leaks, frame borders or scanned negatives."
        },
        "landscape": {
            "type": "noul",
            "instructions": "Is this gallery landscape photography? Wide natural scenery such as mountains, coasts, fields, forests, lakes or skies as the subject."
        },
        "wildlife": {
            "type": "noul",
            "instructions": "Is this gallery wildlife photography? Wild animals, birds or insects as the main subject, in nature: not pets, not farm animals."
        },
        "architecture": {
            "type": "noul",
            "instructions": "Is this gallery architecture photography? Buildings, structures or interiors as the main subject, their form, lines or design."
        }
    })
}

/// The photos a gallery is judged by, the first by their place in it.
const GALLERY_PHOTOS: i64 = 4;

/// A gallery's title and description, and its first photos by their
/// CIDs, which are what score a gallery whose photos changed again. A
/// gallery with no photos yet has nothing to judge.
fn genre_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let sql = "SELECT title, description FROM gallery WHERE uri = ?1";
    let found = db.query_row(sql, [&s.uri], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    });
    let Some((title, description)) = found.optional()? else {
        return Ok(None);
    };
    let sql = "SELECT json_extract(p.photo, '$.ref.\"$link\"') FROM gallery_item gi
               JOIN photo p ON p.uri = gi.item
               WHERE gi.gallery = ?1 ORDER BY gi.position LIMIT ?2";
    let mut stmt = db.prepare_cached(sql)?;
    let cids = stmt.query_map(rusqlite::params![s.uri, GALLERY_PHOTOS], |r| {
        r.get::<_, Option<String>>(0)
    })?;
    let photos: Vec<String> = cids
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if photos.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({
        "kind": "photo gallery",
        "did": s.did,
        "title": title,
        "description": description,
        "photos": photos,
    })))
}

fn genre_images(state: &Value) -> Vec<(String, String)> {
    let did = state["did"].as_str().unwrap_or_default();
    let photos = state["photos"].as_array().into_iter().flatten();
    photos
        .filter_map(|cid| Some((did.to_string(), cid.as_str()?.to_string())))
        .collect()
}

fn impersonation_questions() -> Value {
    json!({
        "identity_use": {
            "type": "noul",
            "instructions": "Does this account trade on the identity of a specific famous real person, company, or brand — whether or not it admits to being a parody or fan account?",
            "criteria": {
                "true": "The handle, display name, or bio is built around a famous person's or brand's name and draws on their identity for attention. Parody, fan and tribute accounts COUNT as true here.",
                "false": "An ordinary account. A name that merely coincides with, or puns on, a famous one without drawing on that identity is false."
            }
        },
        "passing_as": {
            "type": "noul",
            "instructions": "Does this account claim to BE a specific famous person, company, or brand that it is not — using that famous name as its own identity and writing as though it were them?",
            "criteria": {
                "true": "Adopts a well-known person's or brand's name and speaks as them, asserting their fame, company, or achievements as its own.",
                "false": "An ordinary person describing their own real life and work — INCLUDING their genuine job title, their own company, and their own accomplishments, however senior. Someone who founded a company nobody has heard of is not impersonating anyone. Also false for an openly labelled fan, parody, or commentary account."
            }
        }
    })
}

/// The handle and profile alone, with no gate on what the account
/// posted: an impersonator typically posts nothing.
fn impersonation_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let (name, bio) = profile(db, &s.did)?;
    Ok(Some(
        json!({ "handle": s.handle, "displayName": name, "bio": bio }),
    ))
}

/// `nsfw`'s tuned questions, `nudity` and `sexual`, asked as they were
/// tuned on photos: alone, in one request. `nudity` names the parts that
/// make one nude and what covers them, as "nude or nearly nude" alone had
/// a bare male chest, a towel or a robe past 0.5 nearly always.
fn nsfw_questions() -> Value {
    json!({
        "nudity": {
            "type": "noul",
            "instructions": "Is a real person in this photograph nude: genitals, bare buttocks or a woman's nipples showing, or hidden only by a hand, an object, the pose or the crop?",
            "criteria": {
                "true": "Genitals, bare buttocks or a woman's nipples are visible, OR the person is undressed with only a hand, an object, the pose or the crop hiding them, OR sheer clothing shows them. Artistic, documentary and boudoir photographs all count.",
                "false": "Those parts are covered by something worn: swimwear, underwear or lingerie that covers, a towel, a robe, sportswear or costume. A bare male chest is never nudity, in any setting: selfies, mirrors, beds, beaches, gyms, saunas, at work. Bare shoulders, backs, arms, legs and feet are not nudity. Drawings, paintings, sketches and sculptures are false: the question is about photographs of real people."
            }
        },
        "sexual": {
            "type": "noul",
            "instructions": "Does this image depict sexual activity or explicitly sexual posing?"
        }
    })
}

/// `explicit`, the content Grain's filters call `porn`: sexual, not any
/// nudity, which is `nudity`'s, genitals seen in art or naturism among
/// it. Asked in a request of its own ([`NSFW_QUESTIONS`]).
fn explicit_questions() -> Value {
    json!({
        "explicit": {
            "type": "noul",
            "instructions": "Is this image sexually explicit: sex, arousal, or genitals as its subject?",
            "criteria": {
                "true": "People are having sex or performing a sex act, OR someone is masturbating, whatever the angle hides, OR genitals are aroused or erect, OR the image is centred on genitals: a close-up of them, or a picture taken to show them, as a dick pic is. Explicit drawings and animation count too.",
                "false": "Nudity that is not sexual, even with genitals visible: art, statues and sculpture, naturism and nude beaches, medical, educational and breastfeeding images, and a nude figure whose genitals are seen but are not its subject. Nudity with the genitals hidden or out of frame, suggestive posing, lingerie, kissing and embraces."
            }
        }
    })
}

/// The photo, by its CID, which is what scores a changed photo again.
fn nsfw_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let sql = "SELECT json_extract(photo, '$.ref.\"$link\"') FROM photo WHERE uri = ?1";
    let cid: Option<Option<String>> = db.query_row(sql, [&s.uri], |r| r.get(0)).optional()?;
    Ok(cid.flatten().map(|cid| json!({ "did": s.did, "cid": cid })))
}

fn nsfw_images(state: &Value) -> Vec<(String, String)> {
    let (did, cid) = (state["did"].as_str(), state["cid"].as_str());
    did.zip(cid)
        .map(|(d, c)| (d.to_string(), c.to_string()))
        .into_iter()
        .collect()
}

/// A story, public or in its private account's space, by its picture's
/// CID (`media`, the photo, or a clip's cover with its text and stickers
/// drawn in) and its clip's (`video`), each where it has one: none with
/// neither. A picture that is a video, as writers before clips wrote
/// one, is none, as no image is drawn of it.
fn story_nsfw_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let found: Option<(Option<String>, Option<String>, Option<String>)> = match space_story(&s.uri)
    {
        Some((kind, account, rkey)) => {
            let sql = format!(
                "SELECT json_extract(value, '$.media.mimeType'),
                            json_extract(value, '$.media.ref.\"$link\"'),
                            json_extract(value, '$.video.file.ref.\"$link\"')
                     FROM {}_record WHERE account = ?1 AND did = ?1
                       AND collection = '{STORY}' AND rkey = ?2",
                kind.name()
            );
            db.query_row(&sql, [&account, &rkey], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?
        }
        None => {
            let sql = "SELECT json_extract(media, '$.mimeType'),
                                  json_extract(media, '$.ref.\"$link\"'),
                                  json_extract(video, '$.file.ref.\"$link\"')
                           FROM story WHERE uri = ?1";
            db.query_row(sql, [&s.uri], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?
        }
    };
    let Some((mime, media, video)) = found else {
        return Ok(None);
    };
    let media = media.filter(|_| mime.is_some_and(|m| m.starts_with("image/")));
    if media.is_none() && video.is_none() {
        return Ok(None);
    }
    Ok(Some(
        json!({ "did": s.did, "media": media, "video": video }),
    ))
}

fn story_nsfw_images(state: &Value) -> Vec<(String, String)> {
    let (did, cid) = (state["did"].as_str(), state["media"].as_str());
    did.zip(cid)
        .map(|(d, c)| (d.to_string(), c.to_string()))
        .into_iter()
        .collect()
}

fn scam_questions() -> Value {
    json!({
        "romance_persona": {
            "type": "noul",
            "instructions": "Is this profile a fabricated persona of the kind used to run romance or confidence scams?",
            "criteria": {
                "true": "An idealised stranger persona — stated profession and age, emotive bio about love, loneliness or connection, follow-bait — with little real photographic content behind it.",
                "false": "A real person's profile, whatever its tone."
            }
        },
        "financial_scam": {
            "type": "noul",
            "instructions": "Does this account advertise money, winnings, giveaways, crypto, or investment returns in a way characteristic of advance-fee or giveaway scams?",
            "criteria": {
                "true": "Claims of lottery/prize winnings, offers to share money, or promises of guaranteed or fast investment/crypto returns aimed at strangers.",
                "false": "No such offer. Mentioning one's job in finance, or a tip jar, donation link, or Ko-fi for one's own creative work, is not a scam."
            }
        }
    })
}

/// The profile, where scam personas live, and a few galleries: the gate
/// is a profile or anything posted, as these accounts often carry a
/// filled-in profile and a single post.
fn scam_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let (name, bio) = profile(db, &s.did)?;
    let posted = galleries(db, &s.did, 6)?;
    if name.is_none() && bio.is_none() && posted.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({
        "handle": s.handle, "displayName": name, "bio": bio, "galleries": posted,
    })))
}

fn spam_questions() -> Value {
    json!({
        "traffic_spam": {
            "type": "noul",
            "instructions": "Does this account exist only to drive traffic elsewhere, with no genuine content of its own?",
            "criteria": {
                "true": "The galleries are bare links, repeated identical promotional listings, or keyword-stuffed adverts. Strip the outbound links and nothing of substance remains. Every gallery holds photographs the account uploaded, so judge the gallery text, not the bio: a link in the bio says nothing on its own.",
                "false": "A real photographer, artist, developer, musician or writer sharing their own work, EVEN IF the bio or galleries link to a portfolio, shop, blog, Ko-fi, newsletter, or product they made. A link is not spam. Short, plain or default titles such as 'Untitled photo' are ordinary photo posts, not missing content."
            }
        },
        "undisclosed_automation": {
            "type": "noul",
            "instructions": "Is this account running undisclosed bulk automation? Grain's guidelines prohibit ABUSING automation, not using it — an openly declared bot is permitted.",
            "criteria": {
                "true": "Templated, machine-generated posting at volume with NO disclosure that the account is automated, and no human curation behind it.",
                "false": "Either not automated, OR automated and openly says so (e.g. 'bot', 'robot account', 'automated', names the human who runs it). A person who simply uploads a lot of photos is not automation."
            }
        }
    })
}

/// What an account posted: a sample of its galleries and the true counts,
/// themselves a signal, as nine thousand templated titles say more than
/// any eight of them do.
fn spam_state(db: &Connection, s: &Subject) -> rusqlite::Result<Option<Value>> {
    let posted = count(db, "SELECT count(*) FROM gallery WHERE did = ?1", &s.did)?;
    if posted < MIN_GALLERIES {
        return Ok(None);
    }
    let photos = count(db, "SELECT count(*) FROM photo WHERE did = ?1", &s.did)?;
    let stories = count(db, "SELECT count(*) FROM story WHERE did = ?1", &s.did)?;
    let (_, bio) = profile(db, &s.did)?;
    Ok(Some(json!({
        "handle": s.handle,
        "bio": bio,
        "counts": { "galleries": posted, "photos": photos, "stories": stories },
        "gallerySample": galleries(db, &s.did, 8)?,
    })))
}

/// The collections a bridged account's records are hidden in.
pub const BRIDGED_HIDDEN: [&str; 3] = [
    "social.grain.gallery",
    "social.grain.story",
    "social.grain.comment",
];

/// Whether `did` was bridged in by Bridgy Fed, which writes the image
/// posts of fediverse accounts and websites as grain galleries without
/// anyone choosing to post on grain: by a handle it issued
/// (`*.ap.brid.gy`, `*.web.brid.gy`), or else by the footer it puts on
/// every bridged profile, for one that set a domain handle of its own.
pub fn bridged(db: &Connection, did: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT handle FROM repo WHERE did = ?1";
    let handle: Option<Option<String>> = db.query_row(sql, [did], |r| r.get(0)).optional()?;
    if handle
        .flatten()
        .is_some_and(|h| h.to_lowercase().ends_with(".brid.gy"))
    {
        return Ok(true);
    }
    let (_, bio) = profile(db, did)?;
    let bio = bio.unwrap_or_default();
    Ok(bio.contains("🌉 bridged from")
        && (bio.contains("follow @ap.brid.gy to interact") || bio.contains("https://fed.brid.gy/")))
}

/// Whether `doc`, a DID document, names Bridgy Fed's PDS, which hosts
/// every account it bridges in.
pub fn bridged_host(doc: &Value) -> bool {
    let pds = atproto::did::pds(doc).unwrap_or_default();
    let host = pds.split("://").nth(1).unwrap_or_default();
    let host = host.split(['/', ':']).next().unwrap_or_default();
    host == "brid.gy" || host.ends_with(".brid.gy")
}

/// The top signal of `signals`, by score: none where none scored above 0.
pub fn top(signals: &[(String, Signal)]) -> (Option<&str>, f64) {
    let mut top = (None, 0.0);
    for (name, signal) in signals {
        if signal.score > top.1 {
            top = (Some(name.as_str()), signal.score);
        }
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_per_question_or_for_all() {
        let by_name = |n: &str| ALL.iter().find(|c| c.name == n).unwrap();
        assert_eq!(by_name("impersonation").threshold("passing_as"), Some(0.7));
        assert_eq!(by_name("impersonation").threshold("identity_use"), None);
        assert_eq!(by_name("spam").threshold("traffic_spam"), Some(0.5));
        assert_eq!((by_name("scam").label)("financial_scam"), "spam");
        assert_eq!((by_name("scam").label)("romance_persona"), "other");
        assert_eq!((by_name("nsfw").label)("sexual"), "sexual");
        assert_eq!((by_name("nsfw").label)("nudity"), "nudity");
        assert_eq!((by_name("gallery-spam").label)("x"), "spam");
        assert_eq!((by_name("impersonation").label)("x"), "impersonation");
        assert_eq!((by_name("spam").label)("x"), "spam");
        assert!(by_name("nsfw").covers("social.grain.photo"));
        assert!(!by_name("spam").covers("social.grain.photo"));
        assert_ne!(by_name("spam").version(), by_name("scam").version());
        assert!(nsfw_images(&json!({})).is_empty());
    }

    #[test]
    fn nsfw_asks_its_tuned_questions_alone_and_explicit_apart() {
        let by_name = |n: &str| ALL.iter().find(|c| c.name == n).unwrap();
        let keys = |q: &fn() -> Value| -> Vec<String> {
            q().as_object().unwrap().keys().cloned().collect()
        };
        let asked: Vec<Vec<String>> = NSFW_QUESTIONS.iter().map(keys).collect();
        assert_eq!(asked, [vec!["nudity", "sexual"], vec!["explicit"]]);
        assert_eq!(by_name("nsfw").threshold("explicit"), Some(0.75));
        // A classifier of one request is the version it always was.
        let spam = by_name("spam");
        assert_eq!(spam.version(), format!("spam:{}", spam_questions()));
        let nsfw = format!("nsfw:{}:{}", nsfw_questions(), explicit_questions());
        assert_eq!(by_name("nsfw").version(), nsfw);
    }

    #[test]
    fn the_top_signal_scores_highest() {
        let signals = vec![
            ("a".to_string(), Signal::local(0.2)),
            ("b".to_string(), Signal::local(0.9)),
        ];
        assert_eq!(top(&signals), (Some("b"), 0.9));
        assert_eq!(top(&[("a".to_string(), Signal::local(0.0))]), (None, 0.0));
    }

    #[test]
    fn bridgy_feds_pds_hosts_bridged_accounts() {
        let doc = |pds: &str| json!({"service": [{"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": pds}]});
        assert!(bridged_host(&doc("https://atproto.brid.gy")));
        assert!(bridged_host(&doc("https://atproto.brid.gy:443/")));
        assert!(bridged_host(&doc("https://brid.gy")));
        assert!(!bridged_host(&doc("https://notbrid.gy")));
        assert!(!bridged_host(&doc("https://brid.gy.example.com")));
        assert!(!bridged_host(&doc("https://bsky.social")));
        assert!(!bridged_host(&json!({})));
    }
}
