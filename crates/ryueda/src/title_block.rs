//! Title-block templates (plan 18.A): `library/title_blocks/<id>.json`,
//! a company's block of cells, rules and logos drawn at the foot of every
//! page, with a block for the first sheet and another for the rest. Its
//! lengths are integer nanometres, its origin its lower left corner; the
//! block's lower right sits on the drawing frame's.

use crate::error::Code;
use crate::fault::Fault;
use ryusch::font::{Anchor, Font, Weight};
use ryusch::geom::{Nm, Point, Rect};
use ryusch::paint::Item;
use ryusch::style::{Look, Rgb, Role};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

pub const KIND: &str = "ryueda.title_block";
pub const FORMAT: u64 = 1;
/// The folder under a library's `library/`.
pub const FOLDER: &str = "title_blocks";
/// Room between the block's top and the drawing area above it.
pub const GAP: i64 = 4_000_000;
/// The largest block, either way: A4's short side less its border.
pub const MAX_SIDE: i64 = 190_000_000;
/// Cell text sizes: 1 mm to 10 mm.
pub const MIN_TEXT: i64 = 1_000_000;
pub const MAX_TEXT: i64 = 10_000_000;
/// A logo's bytes and pixels at most (design 1362).
pub const MAX_IMAGE_BYTES: usize = 1 << 20;
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// Shapes' points in one variant at most.
pub const MAX_SHAPE_POINTS: usize = 20_000;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    First,
    Continuation,
}

/// Read as a string, not an enum, so that as a template's `variants` key
/// a fault below it keeps the key in its pointer (`serde_path_to_error`
/// captures a map key only when it is read as a string; ryueda 15.C).
impl<'de> Deserialize<'de> for Variant {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        match s.as_str() {
            "first" => Ok(Variant::First),
            "continuation" => Ok(Variant::Continuation),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &["first", "continuation"],
            )),
        }
    }
}

impl Variant {
    pub fn as_str(self) -> &'static str {
        match self {
            Variant::First => "first",
            Variant::Continuation => "continuation",
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LineWeight {
    Thin,
    #[default]
    Normal,
    Heavy,
}

impl LineWeight {
    /// The style's widths (plan 2.E): 0.1, 0.15 and 0.3 mm.
    pub fn nm(self) -> i64 {
        match self {
            LineWeight::Thin => 100_000,
            LineWeight::Normal => 150_000,
            LineWeight::Heavy => 300_000,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TextWeight {
    #[default]
    Regular,
    Semibold,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Centre,
    Right,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Too wide: clipped with an ellipsis.
    #[default]
    Clip,
    /// Too wide: set smaller, a tenth of a millimetre at a time down to
    /// 1 mm, then clipped.
    Shrink,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A rule: a polyline in the block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub points: Vec<[i64; 2]>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub weight: LineWeight,
}

/// A cell: its label at its top left (1.5 mm), its text on a baseline
/// `baseline` above its foot (1.625 mm unless given).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    /// `[x0, y0, x1, y1]`.
    pub rect: [i64; 4],
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// A property template: `{title}`, `Sheet {page} of {pages}`.
    pub text: String,
    /// The text's size (its em).
    pub size: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub weight: TextWeight,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: Align,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fit: Fit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<i64>,
    /// A rule up its left side, drawn before its label (the built-in
    /// block's dividers).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left_rule: bool,
}

/// A PNG logo beside the template, scaled into `rect`, its aspect kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub rect: [i64; 4],
    /// Its file in `title_blocks/`: `acme-logo.png`.
    pub file: String,
}

/// A vector logo's path: an SVG converted when the template was written
/// (`title-block put --logo`), filled and/or stroked, colours `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub points: Vec<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub width: i64,
}

/// One block: the first sheet's, or the continuation sheets'.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub size: [i64; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<Cell>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
}

/// The file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub variants: BTreeMap<Variant, Drawing>,
}

/// Whether `f` can name a logo file: `[a-z0-9_-]{1,60}.png`.
pub fn image_name_ok(f: &str) -> bool {
    f.strip_suffix(".png").is_some_and(|stem| {
        (1..=60).contains(&stem.len())
            && stem
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    })
}

fn colour_ok(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Template {
    /// The block a sheet draws: the first page's (`first`), else the
    /// continuation's, either falling back on the other.
    pub fn variant(&self, first: bool) -> &Drawing {
        let (want, other) = if first {
            (Variant::First, Variant::Continuation)
        } else {
            (Variant::Continuation, Variant::First)
        };
        self.variants
            .get(&want)
            .or_else(|| self.variants.get(&other))
            .expect("checked: a template has a variant")
    }

    /// The tallest variant's height: the band is it and [`GAP`].
    pub fn height(&self) -> i64 {
        self.variants.values().map(|d| d.size[1]).max().unwrap_or(0)
    }

    /// Every image file it names, sorted, each once.
    pub fn images(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .variants
            .values()
            .flat_map(|d| d.images.iter().map(|i| i.file.as_str()))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// What `title_block_invalid` finds, each with its JSON pointer.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        let mut bad = |pointer: String, message: String| {
            out.push(Fault::error(Code::TitleBlockInvalid, message).with("pointer", pointer));
        };
        if !(1..=60).contains(&self.name.chars().count()) || self.name.contains('\n') {
            bad(
                "/name".into(),
                "a template's name is one line of 1 to 60 characters".into(),
            );
        }
        if self.variants.is_empty() {
            bad(
                "/variants".into(),
                "a template has a first or a continuation block".into(),
            );
        }
        for (v, d) in &self.variants {
            let at = format!("/variants/{}", v.as_str());
            let [w, h] = d.size;
            let size_ok = (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h);
            if !size_ok {
                bad(
                    format!("{at}/size"),
                    format!("a block is 1 nm to {} mm each way", MAX_SIDE / 1_000_000),
                );
            }
            let inside = |r: &[i64; 4]| {
                r[0] < r[2]
                    && r[1] < r[3]
                    && r[0] >= 0
                    && r[1] >= 0
                    && (!size_ok || (r[2] <= w && r[3] <= h))
            };
            for (i, l) in d.lines.iter().enumerate() {
                let ok = l.points.len() >= 2
                    && l.points
                        .iter()
                        .all(|p| (0..=w).contains(&p[0]) && (0..=h).contains(&p[1]));
                if !ok {
                    bad(
                        format!("{at}/lines/{i}/points"),
                        "a rule has two points or more, inside the block".into(),
                    );
                }
            }
            for (i, c) in d.cells.iter().enumerate() {
                let ca = format!("{at}/cells/{i}");
                if !inside(&c.rect) {
                    bad(
                        format!("{ca}/rect"),
                        "a cell's rect is [x0, y0, x1, y1] inside the block, x0 < x1 and y0 < y1"
                            .into(),
                    );
                }
                if let Err(e) = crate::props::Template::parse(&c.text) {
                    bad(
                        format!("{ca}/text"),
                        format!("the cell's text doesn't read: {}", e.message),
                    );
                }
                if !(MIN_TEXT..=MAX_TEXT).contains(&c.size) {
                    bad(
                        format!("{ca}/size"),
                        "a cell's text is 1 mm to 10 mm".into(),
                    );
                }
                if c.label.chars().count() > 40 || c.label.contains('\n') {
                    bad(
                        format!("{ca}/label"),
                        "a label is one line of 40 characters at most".into(),
                    );
                }
            }
            for (i, im) in d.images.iter().enumerate() {
                if !inside(&im.rect) {
                    bad(
                        format!("{at}/images/{i}/rect"),
                        "an image's rect is inside the block".into(),
                    );
                }
                if !image_name_ok(&im.file) {
                    bad(
                        format!("{at}/images/{i}/file"),
                        format!(
                            "{:?} isn't a logo file: [a-z0-9_-].png beside the template",
                            im.file
                        ),
                    );
                }
            }
            let points: usize = d.shapes.iter().map(|s| s.points.len()).sum();
            if points > MAX_SHAPE_POINTS {
                bad(
                    format!("{at}/shapes"),
                    format!("a block's shapes hold {MAX_SHAPE_POINTS} points at most"),
                );
            }
            for (i, s) in d.shapes.iter().enumerate() {
                let ok = s.points.len() >= 2
                    && s.fill.as_deref().is_none_or(colour_ok)
                    && s.stroke.as_deref().is_none_or(colour_ok)
                    && (s.fill.is_some() || s.stroke.is_some())
                    && s.width >= 0;
                if !ok {
                    bad(
                        format!("{at}/shapes/{i}"),
                        "a shape has two points or more, a fill or a stroke (#rrggbb), and a width of 0 or more".into(),
                    );
                }
            }
        }
        out
    }
}

/// The built-in template's ID, as a style names it.
pub const BUILTIN: &str = "ryu";

/// The built-in `ryu` template (plan 2.E's block, 140 × 16 mm): a top
/// row (Title, Number) over a bottom row (Organisation, Design · block,
/// Rev, Date, Sheet), each cell's label at its top left. Drawn by
/// [`block_items`] it gives `pdf::title_items_in`'s items in the same
/// order, so no PDF moves.
pub fn builtin() -> Template {
    const MM: i64 = 1_000_000;
    let (w, h, mid) = (140 * MM, 16 * MM, 7 * MM);
    #[allow(clippy::too_many_arguments)]
    fn cell(
        x0: i64,
        y0: i64,
        x1: i64,
        y1: i64,
        label: &str,
        text: &str,
        size: i64,
        semibold: bool,
    ) -> Cell {
        Cell {
            rect: [x0, y0, x1, y1],
            label: label.to_owned(),
            text: text.to_owned(),
            size,
            weight: if semibold {
                TextWeight::Semibold
            } else {
                TextWeight::Regular
            },
            align: Align::Left,
            fit: Fit::Clip,
            baseline: None,
            left_rule: x0 > 0,
        }
    }
    let mut cells = vec![
        cell(0, mid, 90 * MM, h, "Title", "{title}", 3_500_000, true),
        cell(90 * MM, mid, w, h, "Number", "{number}", 2_500_000, false),
    ];
    let mut x = 0;
    for (cw, label, text) in [
        (40, "Organisation", "{organisation}"),
        (50, "Design · block", "{design_block}"),
        (15, "Rev", "{revision}"),
        (20, "Date", "{date}"),
        (15, "Sheet", "{sheet_of}"),
    ] {
        cells.push(cell(x, 0, x + cw * MM, mid, label, text, 2_500_000, false));
        x += cw * MM;
    }
    Template {
        name: "ryu".into(),
        variants: BTreeMap::from([(
            Variant::First,
            Drawing {
                size: [w, h],
                lines: vec![
                    Line {
                        points: vec![[0, 0], [w, 0], [w, h], [0, h], [0, 0]],
                        weight: LineWeight::Normal,
                    },
                    Line {
                        points: vec![[0, mid], [w, mid]],
                        weight: LineWeight::Normal,
                    },
                ],
                cells,
                images: Vec::new(),
                shapes: Vec::new(),
            },
        )]),
    }
}

/// Why a logo's bytes can't be drawn (too large, not a PNG, too many
/// pixels), or `None`.
pub fn png_fault(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Some(format!("a logo is {MAX_IMAGE_BYTES} bytes at most"));
    }
    match resvg::tiny_skia::Pixmap::decode_png(bytes) {
        Err(e) => Some(format!("the logo isn't a PNG that reads: {e}")),
        Ok(p) if p.width() > MAX_IMAGE_SIDE || p.height() > MAX_IMAGE_SIDE => {
            Some(format!("a logo is {MAX_IMAGE_SIDE} pixels a side at most"))
        }
        Ok(_) => None,
    }
}

/// Whether `r` can name a template: `ryu`, `<id>` (this project's own
/// library) or `<alias>/<id>`.
pub fn ref_ok(r: &str) -> bool {
    let id_ok = |s: &str| crate::id::Id::parse(s, "title_block").is_ok();
    match r.split_once('/') {
        Some((alias, id)) => !alias.is_empty() && !alias.contains('/') && id_ok(id),
        None => id_ok(r),
    }
}

static BUILT_IN: LazyLock<Template> = LazyLock::new(builtin);
static NO_IMAGES: LazyLock<BTreeMap<String, Arc<[u8]>>> = LazyLock::new(BTreeMap::new);

/// What a project's pages draw: the template its style names (else the
/// built-in), the logos beside it, and why a named one couldn't be used
/// (then the built-in is drawn).
pub struct Resolved<'a> {
    pub name: String,
    pub template: &'a Template,
    pub images: &'a BTreeMap<String, Arc<[u8]>>,
    pub fault: Option<Fault>,
}

/// The template project `p`'s style names, resolved through its
/// libraries.
pub fn resolve(p: &crate::project::Project) -> Resolved<'_> {
    let (name, ..) =
        crate::cascade::Layers::of(p).title_field_from(crate::style::TitleField::Template);
    let builtin = |fault: Option<Fault>| Resolved {
        name: BUILTIN.to_owned(),
        template: &BUILT_IN,
        images: &NO_IMAGES,
        fault,
    };
    if name == BUILTIN {
        return builtin(None);
    }
    let (alias, id) = name
        .split_once('/')
        .unwrap_or((crate::project::SELF, name.as_str()));
    let missing = |why: String| {
        Fault::warning(Code::TemplateNotFound, why)
            .with("template", &name)
            .with("pointer", "/title_block/template")
    };
    let Ok(lib) = p.library(alias) else {
        return builtin(Some(missing(format!(
            "no library {alias} holds title block {id}: the built-in one is drawn"
        ))));
    };
    let Some(l) = crate::id::Id::parse(id, "title_block")
        .ok()
        .and_then(|i| lib.title_blocks.get(&i))
    else {
        return builtin(Some(missing(format!(
            "library {alias} has no title block {id}: the built-in one is drawn"
        ))));
    };
    match &l.item {
        Ok(t) if !l.faults.iter().any(Fault::is_error) => Resolved {
            name: name.clone(),
            template: t,
            images: &lib.title_images,
            fault: None,
        },
        _ => builtin(Some(missing(format!(
            "title block {name} has errors: the built-in one is drawn"
        )))),
    }
}

/// A label's size, and where it sits: a millimetre in from its cell's
/// top left (plan 2.E's block).
const LABEL: Nm = 1_500_000;
const PAD: Nm = 1_000_000;
/// A value's baseline above its cell's foot unless the cell says.
const BASELINE: Nm = 1_625_000;
const ELLIPSIS: char = '…';

/// What a page's cells read: the style's fields (`title`, `number`,
/// `revision`, `date`, `organisation`), the page's own (`design_block`,
/// `sheet_of`), the built-ins (`design`, `block`, `sheet`, `sheets`,
/// `page`, `pages`, `paper`, `commit_date`, `output_date`) and every
/// property the block's levels set. A name none sets reads as empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values(pub BTreeMap<String, String>);

impl Values {
    fn fill(&self, text: &str) -> String {
        crate::props::Template::parse(text)
            .and_then(|t| t.render(&|n| Some(self.0.get(n).cloned().unwrap_or_default())))
            .unwrap_or_default()
    }
}

/// A PNG's size in pixels, from its header.
pub fn png_size(bytes: &[u8]) -> Option<[u32; 2]> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let be = |i: usize| u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    Some([be(16), be(20)]).filter(|[w, h]| *w > 0 && *h > 0)
}

/// `text` at `size` in `weight` within `room`: as it is if it fits;
/// with `Fit::Shrink` set smaller a tenth of a millimetre at a time down
/// to [`MIN_TEXT`]; then clipped with an ellipsis.
fn fitted(text: &str, size: Nm, weight: Weight, fit: Fit, room: Nm) -> (String, Nm) {
    let w = |t: &str, s: Nm| ryusch::font::width_in(t, Font { size: s, weight });
    let mut size = size;
    if fit == Fit::Shrink {
        while w(text, size) > room && size - 100_000 >= MIN_TEXT {
            size -= 100_000;
        }
    }
    if w(text, size) <= room {
        return (text.to_owned(), size);
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t: String = chars.iter().chain([&ELLIPSIS]).collect();
        if w(&t, size) <= room {
            return (t, size);
        }
    }
    (String::new(), size)
}

/// Where a variant's block sits on a page of `paper`: its lower left, so
/// its lower right is the drawing frame's (plan 2.E's place).
pub fn origin(paper: [Nm; 2], d: &Drawing) -> Point {
    [
        paper[0] - crate::schem::BORDER - d.size[0],
        crate::schem::BORDER,
    ]
}

/// A variant's block on a page of `paper` as items in `look`: its rules,
/// its shapes, its logos, then each cell (its left rule, its label, its
/// text), in the paper's frame.
pub fn block_items(
    paper: [Nm; 2],
    d: &Drawing,
    v: &Values,
    images: &BTreeMap<String, Arc<[u8]>>,
    look: &Look,
) -> Vec<Item> {
    let o = origin(paper, d);
    let at = |p: [i64; 2]| -> Point { [o[0] + p[0], o[1] + p[1]] };
    let ink = look.role(Role::Text);
    let mut out = Vec::new();
    for l in &d.lines {
        out.push(Item::Polyline {
            points: l.points.iter().map(|p| at(*p)).collect(),
            stroke: ink,
            fill: None,
            width: l.weight.nm(),
            dash: false,
        });
    }
    for s in &d.shapes {
        let fill = s.fill.as_deref().and_then(Rgb::parse);
        let stroke = s.stroke.as_deref().and_then(Rgb::parse);
        out.push(Item::Polyline {
            points: s.points.iter().map(|p| at(*p)).collect(),
            stroke: stroke.or(fill).unwrap_or(ink),
            fill,
            width: if stroke.is_some() { s.width } else { 0 },
            dash: false,
        });
    }
    for im in &d.images {
        let Some(png) = images.get(&im.file) else {
            continue;
        };
        let Some([pw, ph]) = png_size(png) else {
            continue;
        };
        let r = im.rect;
        let (rw, rh) = (r[2] - r[0], r[3] - r[1]);
        // The largest box of the image's aspect inside the rect, centred.
        let (w, h) = if (rw as i128) * (ph as i128) <= (rh as i128) * (pw as i128) {
            (rw, (rw as i128 * ph as i128 / pw as i128) as i64)
        } else {
            ((rh as i128 * pw as i128 / ph as i128) as i64, rh)
        };
        let x = r[0] + (rw - w) / 2;
        let y = r[1] + (rh - h) / 2;
        out.push(Item::Image {
            rect: Rect::new(at([x, y]), at([x + w, y + h])),
            png: png.clone(),
        });
    }
    for c in &d.cells {
        let [x0, y0, x1, y1] = c.rect;
        if c.left_rule {
            out.push(Item::Polyline {
                points: vec![at([x0, y0]), at([x0, y1])],
                stroke: ink,
                fill: None,
                width: LineWeight::Normal.nm(),
                dash: false,
            });
        }
        if !c.label.is_empty() {
            out.push(Item::Text {
                text: c.label.clone(),
                at: at([x0 + PAD, y1 - PAD - LABEL]),
                size: LABEL,
                anchor: Anchor::Start,
                vertical: false,
                colour: look.role(Role::Name),
                bold: false,
            });
        }
        let weight = match c.weight {
            TextWeight::Regular => Weight::Regular,
            TextWeight::Semibold => Weight::SemiBold,
        };
        let (text, size) = fitted(&v.fill(&c.text), c.size, weight, c.fit, x1 - x0 - 2 * PAD);
        let (x, anchor) = match c.align {
            Align::Left => (x0 + PAD, Anchor::Start),
            Align::Centre => ((x0 + x1) / 2, Anchor::Middle),
            Align::Right => (x1 - PAD, Anchor::End),
        };
        out.push(Item::Text {
            text,
            at: at([x, y0 + c.baseline.unwrap_or(BASELINE)]),
            size,
            anchor,
            vertical: false,
            colour: ink,
            bold: weight == Weight::SemiBold,
        });
    }
    ryusch::markup::overline(&mut out, None);
    out
}

/// The dates a title block may read (plan 18.A): the last commit's that
/// touched the project (empty outside Git or with uncommitted changes)
/// and the one `output --date` gives (empty without it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dates {
    pub commit: String,
    pub output: String,
}

/// The zone marks and the title block on a page of `paper`: what a page
/// draws under its border.
pub fn under(paper: [Nm; 2], r: &Resolved, first: bool, v: &Values, look: &Look) -> Vec<Item> {
    let mut out = crate::pdf::zone_items_in(paper, look);
    out.extend(block_items(
        paper,
        r.template.variant(first),
        v,
        r.images,
        look,
    ));
    out
}

/// A day count since 1970-01-01 as an ISO date (Howard Hinnant's
/// `civil_from_days`, integers only).
pub fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

/// Whether anything a page's title block draws reads `name`: a cell of
/// the template, or one of the style's fields (so a date costs nothing
/// when no one reads it).
pub fn wants(p: &crate::project::Project, name: &str) -> bool {
    let needle = format!("{{{name}");
    let r = resolve(p);
    let layers = crate::cascade::Layers::of(p);
    r.template
        .variants
        .values()
        .any(|d| d.cells.iter().any(|c| c.text.contains(&needle)))
        || crate::style::TitleField::ALL
            .iter()
            .any(|f| layers.title_field(*f).contains(&needle))
}

/// `output --date`: `YYYY-MM-DD` as given, or `today` (UTC, the only
/// clock a title block reads, and only when asked).
pub fn output_date(text: &str) -> crate::error::Result<String> {
    if text == "today" {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        return Ok(civil(secs.div_euclid(86_400)));
    }
    let b = text.as_bytes();
    let ok = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if !ok {
        return Err(crate::error::Error::new(
            Code::InvalidParam,
            format!("--date is YYYY-MM-DD or today, not {text:?}"),
        )
        .with("param", "date"));
    }
    Ok(text.to_owned())
}

/// Standard Base64, padded: logos in SVG data URIs.
pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    };
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for c in b.chunks(4) {
        let pad = c.iter().rev().take_while(|x| **x == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for (i, x) in c.iter().enumerate() {
            n |= if *x == b'=' { 0 } else { val(*x)? } << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MM: i64 = 1_000_000;

    fn read(v: serde_json::Value) -> Template {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_template_reads_writes_and_checks_clean() {
        let t = read(json!({
            "name": "Acme A3",
            "variants": {
                "first": {
                    "size": [127 * MM, 30 * MM],
                    "lines": [{"points": [[0, 0], [127 * MM, 0], [127 * MM, 30 * MM], [0, 30 * MM], [0, 0]], "weight": "heavy"}],
                    "cells": [
                        {"rect": [0, 20 * MM, 127 * MM, 30 * MM], "label": "TITLE", "text": "{title}", "size": 3_500_000, "weight": "semibold", "fit": "shrink"},
                        {"rect": [0, 0, 40 * MM, 10 * MM], "label": "SIZE", "text": "{paper}", "size": 2_500_000}
                    ],
                    "images": [{"rect": [90 * MM, 0, 127 * MM, 10 * MM], "file": "acme-logo.png"}]
                },
                "continuation": {
                    "size": [127 * MM, 8 * MM],
                    "cells": [{"rect": [0, 0, 127 * MM, 8 * MM], "text": "{title} · Sheet {page} of {pages}", "size": 2_500_000, "align": "right"}]
                }
            }
        }));
        let text = crate::doc::to_string(&t, KIND, FORMAT);
        let back: Template = crate::doc::read(text.as_bytes(), "t.json", KIND, FORMAT).unwrap();
        assert_eq!(back, t);
        assert!(t.check().is_empty(), "{:?}", t.check());
        assert_eq!(t.height(), 30 * MM);
        assert_eq!(t.variant(true).size, [127 * MM, 30 * MM]);
        assert_eq!(t.variant(false).size, [127 * MM, 8 * MM]);
        assert_eq!(t.images(), ["acme-logo.png"]);
    }

    #[test]
    fn a_template_with_one_variant_uses_it_for_every_sheet() {
        let t = read(json!({"name": "One", "variants": {"first": {"size": [50 * MM, 10 * MM]}}}));
        assert_eq!(t.variant(false).size, [50 * MM, 10 * MM]);
    }

    #[test]
    fn checks_name_each_bad_value_by_pointer() {
        let t = read(json!({
            "name": "",
            "variants": {"first": {
                "size": [0, 500 * MM],
                "cells": [
                    {"rect": [0, 0, 600 * MM, 5 * MM], "text": "{oops", "size": 50 * MM},
                    {"rect": [5 * MM, 5 * MM, MM, MM], "text": "", "size": MM}
                ],
                "images": [{"rect": [0, 0, MM, MM], "file": "../logo.png"}]
            }}
        }));
        let pointers: Vec<String> = t
            .check()
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            pointers,
            [
                "/name",
                "/variants/first/size",
                "/variants/first/cells/0/text",
                "/variants/first/cells/0/size",
                "/variants/first/cells/1/rect",
                "/variants/first/images/0/file",
            ]
        );
        assert!(
            t.check()
                .iter()
                .all(|f| f.error.code == crate::error::Code::TitleBlockInvalid)
        );
    }

    #[test]
    fn a_template_needs_a_variant() {
        let t = read(json!({"name": "None", "variants": {}}));
        assert_eq!(t.check()[0].error.details["pointer"], "/variants");
    }

    #[test]
    fn the_builtin_template_is_todays_block() {
        let t = builtin();
        assert!(t.check().is_empty(), "{:?}", t.check());
        let d = t.variant(true);
        assert_eq!(d.size, [crate::pdf::TITLE_W, crate::pdf::TITLE_H]);
        assert_eq!(t.height() + GAP, crate::schem::TITLE_BAND);
        let labels: Vec<&str> = d.cells.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Title",
                "Number",
                "Organisation",
                "Design · block",
                "Rev",
                "Date",
                "Sheet"
            ]
        );
        let texts: Vec<&str> = d.cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "{title}",
                "{number}",
                "{organisation}",
                "{design_block}",
                "{revision}",
                "{date}",
                "{sheet_of}"
            ]
        );
        assert_eq!(t.variants.len(), 1);
    }

    fn values(pairs: &[(&str, &str)]) -> Values {
        Values(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn the_builtin_template_draws_the_pdfs_items_in_order() {
        let a3 = [420_000_000, 297_000_000];
        let t = crate::pdf::TitleBlock {
            title: "Sensor board".into(),
            number: "D-12".into(),
            organisation: "Acme".into(),
            design_block: "main · breakout".into(),
            revision: "B".into(),
            date: "2026-12-15".into(),
            sheet: "1/2".into(),
        };
        let v = values(&[
            ("title", "Sensor board"),
            ("number", "D-12"),
            ("organisation", "Acme"),
            ("design_block", "main · breakout"),
            ("revision", "B"),
            ("date", "2026-12-15"),
            ("sheet_of", "1/2"),
        ]);
        let look = ryusch::style::Look::default();
        assert_eq!(
            block_items(a3, builtin().variant(true), &v, &BTreeMap::new(), &look),
            crate::pdf::title_items_in(a3, &t, &look)
        );
    }

    #[test]
    fn a_cell_aligns_shrinks_and_clips() {
        let cell = |rect: [i64; 4],
                    text: &str,
                    size: i64,
                    align: Align,
                    fit: Fit,
                    baseline: Option<i64>| Cell {
            rect,
            label: String::new(),
            text: text.into(),
            size,
            weight: TextWeight::Regular,
            align,
            fit,
            baseline,
            left_rule: false,
        };
        let d = Drawing {
            size: [60 * MM, 10 * MM],
            cells: vec![
                cell(
                    [0, 0, 20 * MM, 10 * MM],
                    "{a}",
                    2_500_000,
                    Align::Right,
                    Fit::Clip,
                    None,
                ),
                cell(
                    [20 * MM, 0, 40 * MM, 10 * MM],
                    "{b}",
                    5_000_000,
                    Align::Centre,
                    Fit::Shrink,
                    Some(3 * MM),
                ),
                cell(
                    [40 * MM, 0, 60 * MM, 10 * MM],
                    "{b}",
                    2_500_000,
                    Align::Left,
                    Fit::Clip,
                    None,
                ),
            ],
            ..Drawing::default()
        };
        let long = "A very long organisation name that won't fit";
        let v = values(&[("a", "R"), ("b", long)]);
        let items = block_items(
            [297 * MM, 210 * MM],
            &d,
            &v,
            &BTreeMap::new(),
            &ryusch::style::Look::default(),
        );
        let texts: Vec<(&str, i64, i64, Anchor)> = items
            .iter()
            .filter_map(|i| match i {
                Item::Text {
                    text,
                    at,
                    size,
                    anchor,
                    ..
                } => Some((text.as_str(), at[0], *size, *anchor)),
                _ => None,
            })
            .collect();
        let x0 = 297 * MM - crate::schem::BORDER - 60 * MM;
        assert_eq!(texts[0], ("R", x0 + 19 * MM, 2_500_000, Anchor::End));
        assert_eq!(texts[1].1, x0 + 30 * MM);
        assert!(texts[1].2 < 5_000_000 && texts[1].2 >= MIN_TEXT);
        assert!(texts[2].0.ends_with('…'));
        assert!(ryusch::font::width(texts[2].0, 2_500_000) <= 18 * MM);
    }

    #[test]
    fn an_image_keeps_its_aspect_centred_in_its_rect() {
        let png = crate::library::tests::tiny_png();
        let d = Drawing {
            size: [40 * MM, 10 * MM],
            images: vec![Image {
                rect: [0, 0, 40 * MM, 10 * MM],
                file: "l.png".into(),
            }],
            ..Drawing::default()
        };
        let imgs = BTreeMap::from([("l.png".to_owned(), Arc::<[u8]>::from(png))]);
        let items = block_items(
            [297 * MM, 210 * MM],
            &d,
            &values(&[]),
            &imgs,
            &ryusch::style::Look::default(),
        );
        let Item::Image { rect, .. } = &items[0] else {
            panic!("{items:?}")
        };
        assert_eq!(rect.width(), 10 * MM);
        assert_eq!(rect.height(), 10 * MM);
        let x0 = 297 * MM - crate::schem::BORDER - 40 * MM;
        assert_eq!(rect.min[0], x0 + 15 * MM);
    }

    #[test]
    fn days_since_the_epoch_are_iso_dates() {
        assert_eq!(civil(0), "1970-01-01");
        assert_eq!(civil(20_437), "2025-12-15");
        assert_eq!(civil(11_016), "2000-02-29");
        assert!(output_date("15/12/2026").is_err());
        assert_eq!(output_date("2026-12-15").unwrap(), "2026-12-15");
    }

    /// ryueda 15.C: `title-block put --json` reads a template typed: every
    /// field written back as given, a fault pointing into it.
    #[test]
    fn a_put_template_reads_typed_with_pointers() {
        let _ = schemars::schema_for!(Template);
        for v in [
            json!({"name": "Acme", "variants": {"first": {"size": [100000000, 20000000], "cells": [{"rect": [0, 0, 60000000, 20000000], "label": "TITLE", "text": "{title}", "size": 3500000}]}}}),
            json!({"name": "Dated", "variants": {"first": {"size": [100000000, 20000000], "cells": [{"rect": [0, 0, 50000000, 20000000], "text": "C {commit_date}", "size": 3500000}, {"rect": [50000000, 0, 100000000, 20000000], "text": "O {output_date}", "size": 3500000}]}}}),
            json!({"name": "Full", "variants": {
                "first": {"size": [10, 10],
                    "lines": [{"points": [[0, 0], [10, 0]], "weight": "heavy"}],
                    "cells": [{"rect": [0, 0, 10, 10], "text": "x", "size": 1, "weight": "semibold", "align": "centre", "fit": "shrink", "baseline": 2, "left_rule": true}],
                    "images": [{"rect": [0, 0, 5, 5], "file": "a-logo-1.png"}],
                    "shapes": [{"points": [[0, 0], [1, 1]], "fill": "#003366", "stroke": "#000000", "width": 3}]},
                "continuation": {"size": [10, 5]}}}),
        ] {
            let t: Template = crate::input::read(v.clone(), "/template").unwrap();
            assert_eq!(serde_json::to_value(&t).unwrap(), v);
        }
        let e = crate::input::read::<Template>(
            json!({"name": "A", "variants": {"first": {"size": [1, 1], "cells": [{"rect": [0, 0, 1, 1], "text": "x", "size": 1, "align": "middle"}]}}}),
            "/template",
        )
        .unwrap_err();
        assert_eq!(
            e.details["pointer"],
            "/template/variants/first/cells/0/align"
        );
        assert_eq!(e.details["known"], json!(["left", "centre", "right"]));
        let e = crate::input::read::<Template>(
            json!({"name": "A", "variants": {"first": {"size": [1, 1], "celss": []}}}),
            "/template",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/template/variants/first/celss");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("cells")),
            "{e:?}"
        );
    }
}
