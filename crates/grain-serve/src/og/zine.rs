//! A zine's card: its cover as sharing it to a story draws it (HUD's
//! `web/renderer/src/tree/zine/paint.ts`), three wide to four tall in the
//! middle of a plain ground, a shadow under it: dark paper on a light
//! ground, light paper on a dark one. On the cover, its paper, then each
//! photo and line of words where the record keeps them, in ten-thousandths
//! of its width and height, each over those before; a photo the card may
//! not draw ([`crate::read::zine::photos_sql`]), or that was not fetched,
//! leaves its place on the paper bare, as a reader does.

use super::Fetched;
use super::draw::{self, Font, Style, Svg};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write;

/// The ground under light paper, and under dark (paper of this color).
const DARK: &str = "#0d1424";
const LIGHT: &str = "#e6e9f1";
/// The cover's height on the card; its width is three quarters of it.
const COVER: f32 = 546.0;
/// The shadow as the story's picture has it (a blur of 60, 24 down, for a
/// cover 1040 tall), at the card's scale.
const BLUR: f32 = 30.0 * COVER / 1040.0;
const DROP: f32 = 24.0 * COVER / 1040.0;

/// A zine's cover, read from its record: what a card draws of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    /// The paper, as `#rrggbb`.
    pub paper: String,
    pub items: Vec<Item>,
    pub lettering: Lettering,
}

/// What is on the cover, in ten-thousandths of its width and height but
/// where said otherwise.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Photo(Photo),
    Words {
        text: String,
        at: (f32, f32),
        /// In ten-thousandths of the cover's width.
        size: f32,
        color: String,
        vertical: bool,
        /// A letter under a letter, each upright, on a line as tall as
        /// its size, as HUD's `Sheet.svelte` stacks them.
        upright: bool,
        /// A tab of paper behind them, as `#rrggbb`.
        background: Option<String>,
        shadow: bool,
    },
}

/// How tall a stacked letter's line is, in its size.
const STACKED: f32 = 1.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    /// The CDN's picture of it, and its width over its height.
    pub url: String,
    pub ratio: f64,
    /// Its box: x, y, width and height.
    pub area: [f32; 4],
    /// The point kept in view where the box crops it, 0 to 1 each way.
    pub focus: (f32, f32),
    /// Degrees turned clockwise about the box's middle.
    pub rotation: f32,
    pub print: Option<Print>,
    pub multiply: bool,
    /// Its border's width, in ten-thousandths of the cover's width, and
    /// color.
    pub border: Option<(f32, String)>,
}

/// How a photo is printed, as the maker's `effect`s are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Print {
    BlackAndWhite,
    Photocopy,
}

impl Print {
    /// Its filter's id and contrast and brightness, after it is made
    /// grey, as HUD's `PRINTS` has them.
    fn of(self) -> (&'static str, f32, f32) {
        match self {
            Print::BlackAndWhite => ("blackAndWhite", 1.25, 1.0),
            Print::Photocopy => ("photocopy", 1.5, 1.15),
        }
    }
}

/// The face a zine's words are set in, by its record's `font`, and its
/// letter spacing in its own size, as HUD's `FONTS` has them; heavy, the
/// app's display face, where it names none of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lettering {
    pub font: Font,
    pub spacing: f32,
}

impl Lettering {
    pub fn of(font: Option<&str>) -> Lettering {
        let (font, spacing) = match font {
            Some("poster") => (Font::Anton, 0.0),
            Some("handcut") => (Font::Bangers, 0.01),
            Some("typewriter") => (Font::SpecialElite, 0.0),
            Some("marker") => (Font::PermanentMarker, 0.0),
            _ => (Font::Syne, -0.02),
        };
        Lettering { font, spacing }
    }
}

/// A color as `#rrggbb`, the only form drawn; none for anything else.
fn hex(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let digits = s.strip_prefix('#')?;
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_string())
}

fn number(v: &Value) -> Option<f32> {
    v.as_f64().map(|n| n as f32)
}

impl Cover {
    /// The cover of a zine's record, `sheet`, set in `font`: each photo
    /// on it that `photos` has, by its URI, with its picture's URL and its
    /// width over its height; what is not a photo or words, or lacks what
    /// they need, left out.
    pub fn read(
        sheet: &Value,
        font: Option<&str>,
        photos: &HashMap<String, (String, f64)>,
    ) -> Cover {
        let items = sheet["items"].as_array().into_iter().flatten();
        let items = items.filter_map(|item| match item["$type"].as_str()? {
            "social.grain.zine#photo" => {
                let (url, ratio) = photos.get(item["photo"]["uri"].as_str()?)?;
                let b = &item["box"];
                let area = [&b["x"], &b["y"], &b["width"], &b["height"]].map(number);
                let area = [area[0]?, area[1]?, area[2]?, area[3]?];
                let focus = &item["focus"];
                let border = &item["border"];
                Some(Item::Photo(Photo {
                    url: url.clone(),
                    ratio: *ratio,
                    area,
                    focus: (
                        number(&focus["x"]).unwrap_or(5000.0) / 10_000.0,
                        number(&focus["y"]).unwrap_or(5000.0) / 10_000.0,
                    ),
                    rotation: number(&item["rotation"]).unwrap_or(0.0),
                    print: match item["effect"].as_str() {
                        Some("blackAndWhite") => Some(Print::BlackAndWhite),
                        Some("photocopy") => Some(Print::Photocopy),
                        _ => None,
                    },
                    multiply: item["blend"] == "multiply",
                    border: number(&border["width"]).map(|width| {
                        (
                            width,
                            hex(&border["color"]).unwrap_or_else(|| "#000000".into()),
                        )
                    }),
                }))
            }
            "social.grain.zine#words" => Some(Item::Words {
                text: item["text"].as_str()?.to_string(),
                at: (number(&item["at"]["x"])?, number(&item["at"]["y"])?),
                size: number(&item["size"])?,
                color: hex(&item["color"]).unwrap_or_else(|| "#000000".into()),
                vertical: item["vertical"] == true,
                upright: item["upright"] == true,
                background: hex(&item["background"]),
                shadow: item["shadow"] == true,
            }),
            _ => None,
        });
        Cover {
            paper: hex(&sheet["paper"]).unwrap_or_else(|| "#ffffff".into()),
            items: items.collect(),
            lettering: Lettering::of(font),
        }
    }

    /// The URLs of the pictures it shows.
    pub fn urls(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|item| match item {
            Item::Photo(p) => Some(p.url.as_str()),
            Item::Words { .. } => None,
        })
    }

    /// The card, each picture it shows one of `images`, by its URL.
    pub fn svg(&self, images: &HashMap<String, Fetched>) -> Svg {
        let ground = if self.paper.eq_ignore_ascii_case(DARK) {
            LIGHT
        } else {
            DARK
        };
        let mut svg = Svg::new(ground);
        let (w, h) = (COVER * 3.0 / 4.0, COVER);
        let x = (draw::WIDTH as f32 - w) / 2.0;
        let y = (draw::HEIGHT as f32 - h) / 2.0;
        let paper = &self.paper;
        let mut defs = format!(
            r#"<defs><filter id="shadow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{}"/></filter><clipPath id="cover"><rect width="{w}" height="{h}"/></clipPath>"#,
            BLUR / 2.0
        );
        for print in [Print::BlackAndWhite, Print::Photocopy] {
            let (id, contrast, brightness) = print.of();
            let intercept = 0.5 - 0.5 * contrast;
            let funcs = |slope: f32, intercept: f32| {
                ["R", "G", "B"]
                    .map(|c| {
                        format!(
                            r#"<feFunc{c} type="linear" slope="{slope}" intercept="{intercept}"/>"#
                        )
                    })
                    .concat()
            };
            write!(
                defs,
                r#"<filter id="{id}" x="0" y="0" width="1" height="1" color-interpolation-filters="sRGB"><feColorMatrix type="saturate" values="0"/><feComponentTransfer>{}</feComponentTransfer><feComponentTransfer>{}</feComponentTransfer></filter>"#,
                funcs(contrast, intercept),
                funcs(brightness, 0.0)
            )
            .unwrap();
        }
        defs.push_str("</defs>");
        svg.raw(&defs);
        svg.raw(&format!(
            r#"<rect x="{x}" y="{}" width="{w}" height="{h}" fill-opacity="0.35" filter="url(#shadow)"/>"#,
            y + DROP
        ));
        // Cut to the paper, which what is on it may run off; what blends
        // meets the paper alone.
        svg.raw(&format!(
            r#"<g transform="translate({x} {y})"><g clip-path="url(#cover)" style="isolation:isolate"><rect width="{w}" height="{h}" fill="{paper}"/>"#
        ));
        for (i, item) in self.items.iter().enumerate() {
            match item {
                Item::Photo(p) => {
                    if let Some(image) = images.get(&p.url) {
                        photo(&mut svg, p, image, i, (w, h));
                    }
                }
                Item::Words {
                    text,
                    at,
                    size,
                    color,
                    vertical,
                    upright,
                    background,
                    shadow,
                } => {
                    let size = size / 10_000.0 * w;
                    let mut place =
                        format!("translate({} {})", at.0 / 10_000.0 * w, at.1 / 10_000.0 * h);
                    if *vertical {
                        write!(place, " translate({size} 0) rotate(90)").unwrap();
                    }
                    let style = Style {
                        spacing: if *upright {
                            0.0
                        } else {
                            self.lettering.spacing * size
                        },
                        ..Style::new(self.lettering.font, size, color)
                    };
                    // A line box of its own size, its words in the middle,
                    // as the page sets them (`line-height: 1`).
                    let (ascent, height) = style.line();
                    svg.raw(&format!(r#"<g transform="{place}">"#));
                    if let Some(tab) = background {
                        // The tab, its padding as the page's: the words set in
                        // from its corner.
                        svg.raw(&format!(
                            r#"<rect width="{}" height="{}" fill="{tab}"/><g transform="translate({} {})">"#,
                            style.measure(text) + 0.6 * size,
                            1.1 * size,
                            0.3 * size,
                            0.08 * size
                        ));
                    }
                    if *shadow {
                        // A soft shadow, as the page's `text-shadow` is.
                        svg.raw(&format!(
                            r##"<filter id="words{i}" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="0" dy="{}" stdDeviation="{}" flood-color="#000000" flood-opacity="0.6"/></filter><g filter="url(#words{i})">"##,
                            0.03 * size,
                            0.07 * size
                        ));
                    }
                    if *upright {
                        for (n, letter) in text.chars().enumerate() {
                            let middle = (n as f32 + 0.5) * STACKED * size;
                            svg.text(
                                &letter.to_string(),
                                style,
                                (size / 2.0, middle - height / 2.0 + ascent),
                                0.5,
                            );
                        }
                    } else {
                        svg.text(text, style, (0.0, (size - height) / 2.0 + ascent), 0.0);
                    }
                    if *shadow {
                        svg.raw("</g>");
                    }
                    if background.is_some() {
                        svg.raw("</g>");
                    }
                    svg.raw("</g>");
                }
            }
        }
        svg.raw("</g></g>");
        svg
    }
}

/// `p` drawn on a cover `w` by `h`, the `i`th thing on it: its picture
/// filling its box less its border, cropped about its focus, as
/// `object-fit: cover` crops it, then turned and blended as it says.
fn photo(svg: &mut Svg, p: &Photo, image: &Fetched, i: usize, (w, h): (f32, f32)) {
    let [bx, by, bw, bh] = p.area;
    let (x, y) = (bx / 10_000.0 * w, by / 10_000.0 * h);
    let (bw, bh) = (bw / 10_000.0 * w, bh / 10_000.0 * h);
    let border = p
        .border
        .as_ref()
        .map_or(0.0, |(width, _)| width / 10_000.0 * w);
    let (ix, iy) = (x + border, y + border);
    let (iw, ih) = ((bw - 2.0 * border).max(1.0), (bh - 2.0 * border).max(1.0));
    let ratio = p.ratio as f32;
    let dw = iw.max(ih * ratio);
    let dh = dw / ratio;
    let (dx, dy) = (ix - (dw - iw) * p.focus.0, iy - (dh - ih) * p.focus.1);
    let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
    let blend = if p.multiply {
        r#" style="mix-blend-mode:multiply""#
    } else {
        ""
    };
    let mut out = format!(r#"<g transform="rotate({} {cx} {cy})"{blend}>"#, p.rotation);
    if let Some((_, color)) = &p.border {
        write!(
            out,
            r#"<rect x="{x}" y="{y}" width="{bw}" height="{bh}" fill="{color}"/>"#
        )
        .unwrap();
    }
    let filter = p
        .print
        .map(|print| format!(r#" filter="url(#{})""#, print.of().0))
        .unwrap_or_default();
    let key = svg.keyed(image.bytes.clone());
    write!(
        out,
        r#"<clipPath id="photo{i}"><rect x="{ix}" y="{iy}" width="{iw}" height="{ih}"/></clipPath><g clip-path="url(#photo{i})"><image href="{key}" x="{dx}" y="{dy}" width="{dw}" height="{dh}" preserveAspectRatio="xMidYMid slice"{filter}/></g></g>"#
    )
    .unwrap();
    svg.raw(&out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a card cannot draw, or would write into its SVG as it is, is
    /// left out or drawn as a reader draws it: a color that is not
    /// `#rrggbb`, an item of a kind it does not know or lacking what it
    /// needs, and a photo it may not show.
    #[test]
    fn a_cover_reads_only_what_it_can_draw() {
        let photos =
            HashMap::from([("at://a/p/1".to_string(), ("https://cdn/1".to_string(), 1.5))]);
        let sheet = json!({"paper": "#12345g", "items": [
            {"$type": "social.grain.zine#photo", "photo": {"uri": "at://a/p/1"},
             "box": {"x": -100, "y": 0, "width": 5000, "height": 20000},
             "focus": {"x": 0, "y": 10000}, "rotation": -4, "effect": "blackAndWhite",
             "border": {"width": 80}},
            {"$type": "social.grain.zine#photo", "photo": {"uri": "at://a/p/2"},
             "box": {"x": 0, "y": 0, "width": 1, "height": 1}},
            {"$type": "social.grain.zine#photo", "photo": {"uri": "at://a/p/1"}},
            {"$type": "social.grain.zine#words", "text": "A", "at": {"x": 1, "y": 2},
             "size": 900, "color": "#000\" onload=\"x", "vertical": true},
            {"$type": "social.grain.zine#words", "text": "B", "at": {"x": 1, "y": 2}},
            {"$type": "social.grain.zine#sticker"},
        ]});
        let cover = Cover::read(&sheet, Some("typewriter"), &photos);
        assert_eq!(cover.paper, "#ffffff");
        assert_eq!(
            cover.items,
            [
                Item::Photo(Photo {
                    url: "https://cdn/1".into(),
                    ratio: 1.5,
                    area: [-100.0, 0.0, 5000.0, 20000.0],
                    focus: (0.0, 1.0),
                    rotation: -4.0,
                    print: Some(Print::BlackAndWhite),
                    multiply: false,
                    border: Some((80.0, "#000000".into())),
                }),
                Item::Words {
                    text: "A".into(),
                    at: (1.0, 2.0),
                    size: 900.0,
                    color: "#000000".into(),
                    vertical: true,
                    upright: false,
                    background: None,
                    shadow: false,
                },
            ]
        );
        assert_eq!(cover.urls().collect::<Vec<_>>(), ["https://cdn/1"]);
        // Its words drawn turned, in the face named, and the rest as said.
        let (svg, images) = cover.svg(&HashMap::new()).finish();
        assert!(images.is_empty(), "a picture not fetched is not drawn");
        assert!(
            svg.contains("rotate(90)") && svg.contains(r#"font-family="Special Elite""#),
            "{svg}"
        );
        assert!(!svg.contains("onload"), "{svg}");
    }

    /// Words stacked upright are a letter under a letter, each centred on
    /// its column; a tab is drawn under its words and a shadow under them,
    /// a tab's color only where it is `#rrggbb`.
    #[test]
    fn stacked_words_are_a_letter_under_a_letter() {
        let sheet = json!({"paper": "#f58fb3", "items": [
            {"$type": "social.grain.zine#words", "text": "FOG", "at": {"x": 400, "y": 400},
             "size": 1000, "upright": true, "shadow": true},
            {"$type": "social.grain.zine#words", "text": "Tab", "at": {"x": 800, "y": 7900},
             "size": 600, "background": "#f4efe4"},
            {"$type": "social.grain.zine#words", "text": "No", "at": {"x": 1, "y": 1},
             "size": 600, "background": "red\" onload=\"x"},
        ]});
        let cover = Cover::read(&sheet, None, &HashMap::new());
        assert!(matches!(
            &cover.items[0],
            Item::Words {
                upright: true,
                shadow: true,
                ..
            }
        ));
        assert!(matches!(
            &cover.items[2],
            Item::Words {
                background: None,
                ..
            }
        ));
        let (svg, _) = cover.svg(&HashMap::new()).finish();
        for letter in [">F<", ">O<", ">G<"] {
            assert!(svg.contains(letter), "{letter} {svg}");
        }
        assert!(!svg.contains(">FOG<"), "{svg}");
        assert!(
            svg.contains(r##"fill="#f4efe4""##) && svg.contains("feDropShadow"),
            "{svg}"
        );
        assert!(!svg.contains("onload"), "{svg}");
    }

    /// Each face a zine names is set as HUD sets it; heavy where it names
    /// none of them.
    #[test]
    fn each_face_is_the_one_its_record_names() {
        for (name, font) in [
            (Some("poster"), Font::Anton),
            (Some("handcut"), Font::Bangers),
            (Some("typewriter"), Font::SpecialElite),
            (Some("marker"), Font::PermanentMarker),
            (Some("heavy"), Font::Syne),
            (Some("comic"), Font::Syne),
            (None, Font::Syne),
        ] {
            assert_eq!(Lettering::of(name).font, font, "{name:?}");
        }
        assert_eq!(Lettering::of(None).spacing, -0.02);
    }

    /// Dark paper stands on a light ground.
    #[test]
    fn dark_paper_stands_on_a_light_ground() {
        let cover = Cover::read(
            &json!({"paper": "#0D1424", "items": []}),
            None,
            &HashMap::new(),
        );
        let (svg, _) = cover.svg(&HashMap::new()).finish();
        assert!(svg.contains(&format!(r#"fill="{LIGHT}""#)), "{svg}");
    }
}
