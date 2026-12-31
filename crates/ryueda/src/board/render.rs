//! `board render`: a board's layers drawn by `ryu-board`'s renderer, PNG
//! or SVG, in fixed colours per layer on a dark background (ryudfm's
//! colours), the view framing the outline with a millimetre's margin;
//! from below it is mirrored. With `net`, that net's copper is
//! highlighted and the rest dimmed.

use super::shapes::BoardShapes;
use crate::error::{Code, Error, Result};
use ryu_board::geom::Rect;
use ryu_board::model::Polarity;
use ryu_board::render::{self, Ink, Layer, MAX_SIDE, Scene, View};
use ryu_board::shape::{Part, Piece, Shape};
use serde_json::{Value, json};

pub const DEFAULT_SIZE: u32 = 1600;
pub const BACKGROUND: [u8; 3] = [16, 20, 24];
const MARGIN_NM: i64 = 1_000_000;

/// Whether `name` names a layer a board document's `layers` view can
/// draw (ryueda 20.E): one of [`LAYERS`], `outline`, `drill`, an inner
/// copper layer (`copper.in<k>`) or a footprint's own layer (whatever
/// `BoardShapes.layers` may hold: lower case, dotted).
pub(crate) fn layer_name_ok(name: &str) -> bool {
    LAYERS.contains(&name)
        || name == "outline"
        || name == "drill"
        || name
            .strip_prefix("copper.in")
            .is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n >= 1))
        || (name.contains('.')
            && !name.starts_with('.')
            && !name.ends_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_'))
}

/// Every layer `board render` knows.
pub const LAYERS: [&str; 16] = [
    "copper.top",
    "copper.bottom",
    "mask.top",
    "mask.bottom",
    "paste.top",
    "paste.bottom",
    "silk.top",
    "silk.bottom",
    "fab.top",
    "fab.bottom",
    "courtyard.top",
    "courtyard.bottom",
    "keepout",
    "room",
    "drill",
    "outline",
];

/// Every layer `board render` knows on a board of `n` copper layers:
/// [`LAYERS`] with the inner copper layers after `copper.top`.
pub fn layers(n: usize) -> Vec<String> {
    let mut out: Vec<String> = LAYERS.iter().map(|s| (*s).to_owned()).collect();
    let names = super::stackup::names(n.max(2));
    let inner = &names[1..names.len() - 1];
    out.splice(1..1, inner.iter().cloned());
    out
}

/// Every layer of a board: those `board render` knows, and any other a
/// drawing is on.
pub(crate) fn known(s: &BoardShapes) -> Vec<String> {
    let mut known = layers(s.n());
    for l in s.layers.keys() {
        if !known.contains(l) {
            known.push(l.clone());
        }
    }
    known
}

/// Refuses a layer asked for that isn't `known` (#2464): nothing drawn or
/// near on it would read as nothing there.
pub(crate) fn known_layers(asked: &[String], known: &[String]) -> Result<()> {
    match asked.iter().find(|l| !known.contains(l)) {
        None => Ok(()),
        Some(bad) => Err(Error::new(
            Code::InvalidParam,
            format!("there is no layer {bad}; layers are {}", known.join(", ")),
        )
        .with("layer", bad)),
    }
}

/// The colours of inner copper layers, by layer number.
const INNER: [[u8; 3]; 4] = [
    [90, 180, 90],
    [190, 90, 190],
    [90, 190, 190],
    [200, 190, 80],
];

pub fn ink(layer: &str) -> Ink {
    let paint = |colour, alpha| Ink::Paint { colour, alpha };
    match layer {
        "copper.top" => paint([200, 130, 50], 230),
        "copper.bottom" => paint([70, 130, 210], 230),
        "mask.top" | "mask.bottom" => paint([30, 160, 90], 110),
        "paste.top" | "paste.bottom" => paint([170, 170, 180], 200),
        "silk.top" | "silk.bottom" => paint([235, 235, 235], 240),
        "fab.top" | "fab.bottom" => paint([170, 110, 210], 160),
        "courtyard.top" | "courtyard.bottom" => paint([230, 90, 200], 160),
        "keepout" => paint([220, 60, 60], 90),
        "room" => paint([220, 60, 60], 45),
        "drill" => Ink::Cut,
        "outline" => paint([240, 200, 40], 255),
        l if l.starts_with("copper.in") => {
            let k: usize = l["copper.in".len()..].parse().unwrap_or(1);
            paint(INNER[(k + 3) % 4], 230)
        }
        _ => paint([170, 110, 210], 160),
    }
}

const DIM: Ink = Ink::Paint {
    colour: [80, 80, 80],
    alpha: 200,
};
/// A hole's edge in the drill layer (ryueda 17.D's round).
const HOLE_EDGE: Ink = Ink::Paint {
    colour: [150, 150, 160],
    alpha: 255,
};
const HIGHLIGHT: Ink = Ink::Paint {
    colour: [255, 230, 40],
    alpha: 255,
};

pub fn default_layers(bottom: bool) -> Vec<String> {
    let s = if bottom { "bottom" } else { "top" };
    vec![
        format!("copper.{s}"),
        format!("mask.{s}"),
        format!("silk.{s}"),
        "drill".into(),
        "outline".into(),
    ]
}

pub(crate) fn hole_shape(h: &ryu_copper::layout::HoleShape) -> Shape {
    use ryu_copper::layout::HoleShape as H;
    let region = match h {
        H::Round { at, d } => ryu_board::shape::circle(*at, ryu_board::geom::half(*d))
            .ok()
            .map(ryu_board::geom::Region::solid),
        H::Slot { a, b, d } => {
            ryu_board::shape::line_outline(*a, *b, ryu_board::geom::Pen::Round(*d))
        }
    };
    Shape::regions(Polarity::Positive, region)
}

/// The outline's boundary drawn a tenth of a millimetre wide.
pub(crate) fn outline_drawn(s: &BoardShapes) -> Shape {
    Shape {
        parts: s
            .edges
            .parts
            .iter()
            .map(|p| match &p.piece {
                Piece::Stroke(st) => Part {
                    polarity: Polarity::Positive,
                    piece: Piece::Stroke(ryu_board::geom::Stroke {
                        path: st.path.clone(),
                        pen: ryu_board::geom::Pen::Round(100_000),
                    }),
                },
                other => Part {
                    polarity: p.polarity,
                    piece: other.clone(),
                },
            })
            .collect(),
        ..Shape::default()
    }
}

/// What to draw.
pub struct Ask<'a> {
    pub layers: &'a [String],
    pub bottom: bool,
    pub net: Option<&'a str>,
    pub window: Option<Rect>,
    pub size: u32,
    pub svg: bool,
    /// Unrouted connections, end to end, drawn over the layers (ryueda 7.E).
    pub ratsnest: &'a [(ryu_board::geom::Point, ryu_board::geom::Point)],
    /// Each finding's place, marked over the layers.
    pub findings: &'a [ryu_board::geom::Point],
    /// Each open comment's pins, numbered (ryueda 19.A).
    pub comments: &'a [Pinned],
    /// A compare drawn over the layers (plan 14.B).
    pub compare: Option<&'a Compared<'a>>,
}

/// An open comment's pin as a render marks it (ryueda 19.A): a ring at
/// `at` with the comment's number beside it, or an area's outline; an
/// assumption's in amber.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    pub at: ryu_board::geom::Point,
    pub number: u64,
    pub assumption: bool,
    pub area: Option<Rect>,
}

/// A compare to draw over the layers (plan 14.B): the working owners and
/// the revision's (each sorted by reference), the compare decided by
/// [`super::diff::compare`], and the diff colours (added, changed,
/// removed).
pub struct Compared<'a> {
    pub now: &'a [super::scene::Owner],
    pub then: &'a [super::scene::Owner],
    pub compare: &'a super::diff::Compare,
    pub diff: [[u8; 3]; 3],
}

/// Flattened polygons as one shape of positive regions; a ring too
/// small to be a contour is left out.
fn regions_of(polys: &[ryu_copper::poly::Polygon]) -> Shape {
    use ryu_board::geom::{Contour, Edge, Region};
    let ring = |r: &[ryu_board::geom::Point]| -> Option<Contour> {
        let n = r.len();
        (n >= 3)
            .then(|| Contour::new((0..n).map(|k| Edge::line(r[k], r[(k + 1) % n])).collect()).ok())
            .flatten()
    };
    let regions: Vec<Region> = polys
        .iter()
        .filter_map(|p| {
            Some(Region {
                outer: ring(&p.outer)?,
                holes: p.holes.iter().filter_map(|h| ring(h)).collect(),
            })
        })
        .collect();
    Shape::regions(Polarity::Positive, regions)
}

/// Dashes as round strokes [`super::diff::PEN_NM`] wide.
fn dash_shapes(d: &[super::diff::Dash]) -> Vec<Shape> {
    let pt = |p: [i64; 2]| ryu_board::geom::Point::new(p[0], p[1]);
    d.iter()
        .filter(|(a, b)| a != b)
        .map(|(a, b)| {
            stroke(
                vec![ryu_board::geom::Edge::line(pt(*a), pt(*b))],
                super::diff::PEN_NM,
            )
        })
        .collect()
}

/// A compare's own layers, in drawing order, each owning its shapes, with
/// its reference: on each of `layers`, each marked working owner filled
/// in its mark's colour (`<layer>:<mark>`) and each ghost's dashes
/// (`<layer>:ghost`), then each leader's dashes (`leader`).
fn compare_layers(x: &Compared, layers: &[String]) -> Vec<(String, Ink, String, Vec<Shape>)> {
    let mut out = Vec::new();
    let colour = |c: [u8; 3], alpha| Ink::Paint { colour: c, alpha };
    for l in layers {
        for o in x
            .now
            .iter()
            .filter(|o| x.compare.marks.contains_key(&o.reference))
        {
            let Some(polys) = o.layers.get(l) else {
                continue;
            };
            let m = x.compare.marks[&o.reference];
            let c = if m == super::diff::Mark::Added {
                x.diff[0]
            } else {
                x.diff[1]
            };
            out.push((
                format!("{l}:{}", m.name()),
                colour(c, 160),
                o.reference.clone(),
                vec![regions_of(polys)],
            ));
        }
        for o in x
            .then
            .iter()
            .filter(|o| x.compare.ghosts.contains(&o.reference))
        {
            if !o.layers.contains_key(l) {
                continue;
            }
            let dashes: Vec<super::diff::Dash> = super::diff::ghost_dashes(o)
                .into_iter()
                .filter(|(gl, _)| gl == l)
                .flat_map(|(_, d)| d)
                .collect();
            out.push((
                format!("{l}:ghost"),
                colour(x.diff[2], 255),
                o.reference.clone(),
                dash_shapes(&dashes),
            ));
        }
    }
    for (r, a, b) in &x.compare.leaders {
        out.push((
            "leader".into(),
            colour(x.diff[1], 255),
            r.clone(),
            dash_shapes(&super::diff::dashes(&[*a, *b], false)),
        ));
    }
    out
}

/// The ratsnest's lines: thin, light yellow.
const RATSNEST: Ink = Ink::Paint {
    colour: [240, 230, 140],
    alpha: 230,
};

/// Findings' marks: red rings.
const FINDING: Ink = Ink::Paint {
    colour: [230, 40, 40],
    alpha: 255,
};

/// A stroke along `path`, `w` wide.
fn stroke(path: Vec<ryu_board::geom::Edge>, w: i64) -> Shape {
    Shape {
        parts: vec![ryu_board::shape::Part {
            polarity: ryu_board::model::Polarity::Positive,
            piece: ryu_board::shape::Piece::Stroke(ryu_board::geom::Stroke {
                path,
                pen: ryu_board::geom::Pen::Round(w),
            }),
        }],
        ..Shape::default()
    }
}

/// Comments' marks: blue rings; assumptions' amber.
const COMMENT: Ink = Ink::Paint {
    colour: [64, 196, 255],
    alpha: 255,
};
const ASSUMPTION: Ink = Ink::Paint {
    colour: [255, 179, 0],
    alpha: 255,
};

/// Comments' and assumptions' marks (ryueda 19.A): each pin a 0.6 mm
/// ring 0.12 mm wide, its comment's number 0.9 mm high above its right,
/// an area's outline 0.1 mm wide.
fn comment_marks(pins: &[Pinned]) -> (Vec<Shape>, Vec<Shape>) {
    use ryu_board::geom::Edge;
    let (mut comments, mut assumptions) = (Vec::new(), Vec::new());
    for p in pins {
        let out = if p.assumption {
            &mut assumptions
        } else {
            &mut comments
        };
        if let Some(r) = p.area {
            let c = [
                r.min,
                ryu_board::geom::Point::new(r.max.x, r.min.y),
                r.max,
                ryu_board::geom::Point::new(r.min.x, r.max.y),
            ];
            out.push(stroke(
                (0..4).map(|k| Edge::line(c[k], c[(k + 1) % 4])).collect(),
                100_000,
            ));
        }
        if let Ok(k) = ryu_board::shape::circle(p.at, 600_000) {
            out.push(stroke(k.edges().to_vec(), 120_000));
        }
        if let Ok(t) = super::text::centred(
            &p.number.to_string(),
            [p.at.x + 1_100_000, p.at.y + 1_000_000],
            0,
            [700_000, 900_000],
            120_000,
            false,
        ) {
            out.push(t);
        }
    }
    (comments, assumptions)
}

/// The ratsnest's lines and the findings' rings, as shapes.
fn overlays(ask: &Ask) -> (Vec<Shape>, Vec<Shape>) {
    let lines = ask
        .ratsnest
        .iter()
        .filter(|(a, b)| a != b)
        .map(|(a, b)| stroke(vec![ryu_board::geom::Edge::line(*a, *b)], 100_000))
        .collect();
    let rings = ask
        .findings
        .iter()
        .filter_map(|c| ryu_board::shape::circle(*c, 300_000).ok())
        .map(|k| stroke(k.edges().to_vec(), 100_000))
        .collect();
    (lines, rings)
}

/// A layer's colour halfway to white: the edge round its pads and vias.
fn lighter(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| v + (255 - v) / 2)
}

/// The narrowest edge drawn round a pad or via: 20 µm.
const EDGE_NM: i64 = 20_000;

/// The boundaries of `shape`'s positive parts, stroked `w` wide: its
/// regions' contours, and a straight round stroke's outline. Other
/// strokes, which no pad or via is, have no edge.
fn edged(shape: &Shape, w: i64) -> Option<Shape> {
    use ryu_board::geom::{Edge, Pen, Stroke};
    let mut parts = Vec::new();
    let mut ring = |c: &ryu_board::geom::Contour| {
        parts.push(Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(Stroke {
                path: c.edges().to_vec(),
                pen: Pen::Round(w),
            }),
        });
    };
    for p in shape
        .parts
        .iter()
        .filter(|p| p.polarity == Polarity::Positive)
    {
        match &p.piece {
            Piece::Region(r) => {
                ring(&r.outer);
                r.holes.iter().for_each(&mut ring);
            }
            Piece::Stroke(st) => {
                if let ([Edge::Segment(sg)], Pen::Round(_)) = (st.path.as_slice(), st.pen)
                    && let Some(r) = ryu_board::shape::line_outline(sg.a, sg.b, st.pen)
                {
                    ring(&r.outer);
                }
            }
            Piece::Swept { .. } => {}
        }
    }
    (!parts.is_empty()).then(|| Shape {
        parts,
        ..Shape::default()
    })
}

/// Nanometres a pixel of `view` covers, at most, rounded up.
fn nm_per_pixel(view: &View) -> i64 {
    let w = i128::from(view.window.max.x) - i128::from(view.window.min.x);
    let h = i128::from(view.window.max.y) - i128::from(view.window.min.y);
    let per = |span: i128, px: u32| (span + i128::from(px) - 1) / i128::from(px.max(1));
    i64::try_from(per(w, view.width).max(per(h, view.height))).unwrap_or(i64::MAX / 4)
}

/// The window a board is drawn in when none is asked: its outline's box,
/// else what its layers draw, else a millimetre square, with the margin.
pub fn default_window(s: &BoardShapes) -> Rect {
    let b = s
        .outline
        .bounds()
        .or_else(|| render::bounds(s.layers.values().flatten().map(|(_, sh)| &**sh)));
    let b = b.unwrap_or(Rect::new(
        ryu_board::geom::Point::ORIGIN,
        ryu_board::geom::Point::new(1_000_000, 1_000_000),
    ));
    Rect {
        min: b.min.offset(-MARGIN_NM, -MARGIN_NM),
        max: b.max.offset(MARGIN_NM, MARGIN_NM),
    }
}

/// The picture's bytes and the answer's fields.
pub fn render(board: &str, s: &BoardShapes, ask: &Ask) -> Result<(Value, &'static str, Vec<u8>)> {
    if ask.size == 0 || ask.size > MAX_SIDE {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--size is 1 to {MAX_SIDE} pixels"),
        ));
    }
    let layers: Vec<String> = if ask.layers.is_empty() {
        default_layers(ask.bottom)
    } else {
        ask.layers.to_vec()
    };
    known_layers(&layers, &known(s))?;
    if let Some(n) = ask.net
        && !s.pads.iter().any(|p| p.net.as_deref() == Some(n))
        && !s.tracks.iter().any(|t| t.net == n)
        && !s.vias.iter().any(|v| v.net == n)
        && !s.pours.iter().any(|f| f.net == n && !f.regions.is_empty())
    {
        return Err(
            Error::new(
                Code::NotFound,
                format!("no placed pad, track or via, nor any pour, is on net {n}: `ryueda netlist` lists the design's nets, `rail:<name>` names a rail"),
            )
            .with("net", n),
        );
    }
    // A side view draws only the holes that reach its side: a blind via's
    // hole isn't seen from the side it never reaches (#1283).
    let side = if ask.bottom { s.n() - 1 } else { 0 };
    let holes: Vec<Shape> = s
        .holes
        .iter()
        .filter(|h| h.span.0 <= side && side <= h.span.1)
        .map(|h| hole_shape(&h.shape))
        .collect();
    // Each copper layer's holes, those whose span takes it in: cut
    // whether `drill` is asked or not, so a via in its own net's pour is
    // seen as its hole on every copper layer (#1174).
    let spanned: Vec<Vec<Shape>> = (0..s.n())
        .map(|i| {
            s.holes
                .iter()
                .filter(|h| h.span.0 <= i && i <= h.span.1)
                .map(|h| hole_shape(&h.shape))
                .collect()
        })
        .collect();
    let outline = outline_drawn(s);
    // The net's copper, per copper layer: its pads', pours', tracks' and
    // vias' (#1557).
    let n = s.n();
    let names = super::stackup::names(n);
    let net_copper = |index: Option<usize>| -> Vec<&Shape> {
        let Some((net, i)) = ask.net.zip(index) else {
            return Vec::new();
        };
        s.pours
            .iter()
            .filter(|f| f.net == net && f.layer == i)
            .flat_map(|f| f.regions.iter().map(|r| &**r))
            .chain(
                s.tracks
                    .iter()
                    .filter(|t| t.net == net && t.layer.index(n) == Some(i))
                    .map(|t| &*t.shape),
            )
            .chain(
                s.pads
                    .iter()
                    .filter(|p| p.net.as_deref() == Some(net))
                    .filter_map(|p| p.copper_on(i, n)),
            )
            .chain(
                s.vias
                    .iter()
                    .filter(|v| v.net == net)
                    .filter_map(|v| v.copper_on(i, n)),
            )
            .collect()
    };
    let window = ask.window.unwrap_or_else(|| default_window(s));
    let view = View::fitting(window, ask.size, ask.bottom);
    let (lines, rings) = overlays(ask);
    let (comment_shapes, assumption_shapes) = comment_marks(ask.comments);
    // Every pad's and via's edge on copper layer `i`, in a lighter tone of
    // its ink, so copper of one net still shows its pads (#1174).
    let pen = EDGE_NM.max(2 * nm_per_pixel(&view));
    let on_layer = |i: usize| -> Vec<Shape> {
        s.pads
            .iter()
            .filter_map(|p| p.copper_on(i, n))
            .chain(s.vias.iter().filter_map(|v| v.copper_on(i, n)))
            .filter_map(|sh| edged(sh, pen))
            .collect()
    };
    let mut edges: std::collections::BTreeMap<&String, ([u8; 3], Vec<Shape>)> =
        std::collections::BTreeMap::new();
    for l in &layers {
        if let Some(i) = names.iter().position(|x| x == l)
            && let Ink::Paint { colour, .. } = ink(l)
        {
            edges.insert(l, (lighter(colour), on_layer(i)));
        }
    }
    let hole_edges: Vec<Shape> = holes.iter().filter_map(|h| edged(h, pen)).collect();
    let mut scene_layers = Vec::new();
    for l in &layers {
        let shapes: Vec<&Shape> = match l.as_str() {
            "drill" => holes.iter().collect(),
            "outline" => vec![&outline],
            "keepout" => s.keepouts.iter().map(|k| &k.shape).collect(),
            "room" => s.rooms.iter().map(|r| &r.shape).collect(),
            other => s
                .layers
                .get(other)
                .map(|v| v.iter().map(|(_, sh)| &**sh).collect())
                .unwrap_or_default(),
        };
        let copper = l.starts_with("copper.");
        let ink = if ask.net.is_some() && copper {
            DIM
        } else {
            ink(l)
        };
        scene_layers.push(Layer {
            name: l.clone(),
            ink,
            shapes,
        });
        // The net's copper, then the layer's holes, then its pads' and
        // vias' edges: a highlighted pour shows its vias' rings (#1557).
        let index = names.iter().position(|x| x == l);
        if ask.net.is_some() && copper {
            scene_layers.push(Layer {
                name: format!("{l}:net"),
                ink: HIGHLIGHT,
                shapes: net_copper(index),
            });
        }
        if let Some(holes) = index.and_then(|i| spanned.get(i)).filter(|h| !h.is_empty()) {
            scene_layers.push(Layer {
                name: format!("{l}:holes"),
                ink: Ink::Cut,
                shapes: holes.iter().collect(),
            });
        }
        // Each hole's edge over its cut (ryueda 17.D's round): a cut is
        // the background's colour, so a hole off copper (an unplated leg)
        // is seen only by its edge.
        if l == "drill" && !hole_edges.is_empty() {
            scene_layers.push(Layer {
                name: "drill:edge".into(),
                ink: HOLE_EDGE,
                shapes: hole_edges.iter().collect(),
            });
        }
        if let Some((colour, shapes)) = edges.get(l).filter(|e| !e.1.is_empty()) {
            scene_layers.push(Layer {
                name: format!("{l}:edge"),
                ink: Ink::Paint {
                    colour: *colour,
                    alpha: 255,
                },
                shapes: shapes.iter().collect(),
            });
        }
    }
    // The compare's layers, over the board's and under its overlays, each
    // keyed by its owner's reference in SVG (plan 14.B).
    let compared = ask
        .compare
        .map(|x| compare_layers(x, &layers))
        .unwrap_or_default();
    let mut refs: Vec<Option<&str>> = vec![None; scene_layers.len()];
    for (name, ink, r, shapes) in &compared {
        scene_layers.push(Layer {
            name: name.clone(),
            ink: *ink,
            shapes: shapes.iter().collect(),
        });
        refs.push(Some(r.as_str()));
    }
    if !lines.is_empty() {
        scene_layers.push(Layer {
            name: "ratsnest".into(),
            ink: RATSNEST,
            shapes: lines.iter().collect(),
        });
    }
    if !rings.is_empty() {
        scene_layers.push(Layer {
            name: "findings".into(),
            ink: FINDING,
            shapes: rings.iter().collect(),
        });
    }
    for (name, ink, shapes) in [
        ("comments", COMMENT, &comment_shapes),
        ("assumptions", ASSUMPTION, &assumption_shapes),
    ] {
        if !shapes.is_empty() {
            scene_layers.push(Layer {
                name: name.into(),
                ink,
                shapes: shapes.iter().collect(),
            });
        }
    }
    let scene = Scene {
        view,
        background: BACKGROUND,
        layers: scene_layers,
    };
    let (mime, bytes) = if ask.svg {
        (
            "image/svg+xml",
            render::svg_with(&scene, &refs).into_bytes(),
        )
    } else {
        ("image/png", render::raster(&scene).png())
    };
    let v = json!({
        "board": format!("board/{board}"),
        "layers": layers,
        "side": if ask.bottom { "bottom" } else { "top" },
        "net": ask.net,
        "width": view.width,
        "height": view.height,
        "window": [window.min.x, window.min.y, window.max.x, window.max.y],
    });
    Ok((v, mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `layers` of `s` drawn as SVG, the defaults otherwise.
    fn render_svg_for_test(s: &BoardShapes, layers: &[&str]) -> String {
        let layers: Vec<String> = layers.iter().map(|l| (*l).to_owned()).collect();
        let (_, _, svg) = render(
            "b",
            s,
            &Ask {
                layers: &layers,
                bottom: false,
                net: None,
                window: None,
                size: 200,
                svg: true,
                ratsnest: &[],
                findings: &[],
                comments: &[],
                compare: None,
            },
        )
        .unwrap();
        String::from_utf8(svg).unwrap()
    }

    #[test]
    fn a_via_inside_its_own_pour_can_be_seen() {
        let (_d, p, b) = crate::board::shapes::tests::via_in_pour(); // a pour over a via of its net
        let s = crate::board::shapes::build(&p, &b).unwrap();
        let top = &s.layers["copper.top"];
        let first_pour = top.iter().position(|(o, _)| o.contains(":pour/")).unwrap();
        let via = top.iter().position(|(o, _)| o.contains(":via/")).unwrap();
        assert!(first_pour < via, "pours are drawn under what they connect");
        let svg = render_svg_for_test(&s, &["copper.top"]);
        assert!(
            svg.contains("data-layer=\"copper.top:edge\""),
            "pads and vias are edged"
        );
    }

    #[test]
    fn inner_layers_render_and_unknown_ones_are_refused() {
        use crate::board::testing::{MM, UM, board};
        let mut s = board(10 * MM, 5 * MM);
        s.layers(4).track(
            "t1",
            "a",
            crate::board::file::CopperLayer::Inner(1),
            250 * UM,
            &[(MM, MM), (9 * MM, MM)],
        );
        s.layers
            .entry("copper.in1".into())
            .or_default()
            .push(("b:track/t1".into(), s.tracks[0].shape.clone()));
        let ask = |l: &str| {
            let layers = vec![l.to_owned()];
            render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: None,
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
        };
        let (v, _, svg) = ask("copper.in1").unwrap();
        assert_eq!(v["layers"], serde_json::json!(["copper.in1"]));
        assert!(
            String::from_utf8(svg).unwrap().contains("<path"),
            "the track is drawn"
        );
        let e = ask("copper.in3").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(e.message.contains("copper.in2"), "{}", e.message);
        assert_eq!(layers(2), LAYERS.map(str::to_owned).to_vec());
    }

    #[test]
    fn a_side_view_draws_only_the_holes_that_reach_it() {
        use crate::board::testing::{MM, UM, board};
        // A through via and a blind one, top to in1 (#1283).
        let mut s = board(10 * MM, 5 * MM);
        s.layers(4)
            .via("v1", "a", (3 * MM, 2 * MM), 300 * UM, 600 * UM)
            .blind("v2", "a", (7 * MM, 2 * MM), 300 * UM, 600 * UM, (0, 1));
        let drawn = |bottom: bool| {
            let layers = vec!["drill".to_owned()];
            let (_, _, svg) = render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom,
                    net: None,
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
            .unwrap();
            let svg = String::from_utf8(svg).unwrap();
            let group = svg
                .split("<g data-layer=\"drill\"")
                .nth(1)
                .expect("a drill group");
            group[..group.find("</g>").unwrap()]
                .matches("<path")
                .count()
        };
        assert_eq!(drawn(false), 2, "seen from the top: both holes");
        assert_eq!(
            drawn(true),
            1,
            "seen from the bottom: the through via's alone"
        );
    }

    /// ryueda 17.D's round (finding 5): an unplated hole with no copper
    /// round it (a TC2030's leg) is seen in the drill layer: its edge is
    /// drawn in a light ink over its cut, which alone is the background's
    /// colour and so can't be seen off copper.
    #[test]
    fn an_unplated_hole_off_copper_is_seen() {
        use crate::board::testing::{MM, UM, board};
        let mut s = board(10 * MM, 5 * MM);
        s.layers(4).hole("h1", (5 * MM, 2 * MM), 2_375 * UM);
        let layers = vec!["drill".to_owned()];
        let (_, _, svg) = render(
            "b",
            &s,
            &Ask {
                layers: &layers,
                bottom: false,
                net: None,
                window: None,
                size: 200,
                svg: true,
                ratsnest: &[],
                findings: &[],
                comments: &[],
                compare: None,
            },
        )
        .unwrap();
        let svg = String::from_utf8(svg).unwrap();
        assert_eq!(group_paths(&svg, "drill:edge"), 1, "{svg}");
        let edge = svg.split("<g data-layer=\"drill:edge\"").nth(1).unwrap();
        assert!(
            !edge[..edge.find("</g>").unwrap()].contains("#101418"),
            "{svg}"
        );
    }

    /// The paths an SVG's group `layer` draws.
    fn group_paths(svg: &str, layer: &str) -> usize {
        svg.split(&format!("<g data-layer=\"{layer}\""))
            .nth(1)
            .map_or(0, |g| g[..g.find("</g>").unwrap()].matches("<path").count())
    }

    #[test]
    fn a_nets_highlight_holds_its_tracks_and_vias() {
        use crate::board::file::CopperLayer;
        use crate::board::testing::{MM, UM, board};
        // A net of a track on top and a through via, no pad (#1557).
        let mut s = board(10 * MM, 5 * MM);
        s.layers(4)
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(MM, MM), (5 * MM, MM)],
            )
            .via("v1", "a", (5 * MM, MM), 300 * UM, 600 * UM)
            .track(
                "t2",
                "b",
                CopperLayer::Top,
                250 * UM,
                &[(MM, 3 * MM), (5 * MM, 3 * MM)],
            );
        let draw = |layer: &str, net: &str| {
            let layers = vec![layer.to_owned()];
            render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: Some(net),
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
            .map(|(_, _, svg)| String::from_utf8(svg).unwrap())
        };
        let top = draw("copper.top", "a").expect("a net of tracks and vias is found");
        assert_eq!(
            group_paths(&top, "copper.top:net"),
            2,
            "its track and its via"
        );
        let inner = draw("copper.in1", "a").unwrap();
        assert_eq!(
            group_paths(&inner, "copper.in1:net"),
            1,
            "the via spans in1"
        );
        let other = draw("copper.top", "b").unwrap();
        assert_eq!(group_paths(&other, "copper.top:net"), 1, "b's track alone");
        let e = draw("copper.top", "c").unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert!(e.message.contains("track or via"), "{}", e.message);
    }

    #[test]
    fn copper_layers_cut_their_holes_under_the_edges_over_the_net() {
        use crate::board::testing::{MM, UM, board};
        // A through via and a blind one, top to in1, on a net, with no
        // drill asked (#1174).
        let mut s = board(10 * MM, 5 * MM);
        s.layers(4)
            .via("v1", "a", (3 * MM, 2 * MM), 300 * UM, 600 * UM)
            .blind("v2", "a", (7 * MM, 2 * MM), 300 * UM, 600 * UM, (0, 1));
        let draw = |layer: &str| {
            let layers = vec![layer.to_owned()];
            let (_, _, svg) = render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: Some("a"),
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
            .unwrap();
            String::from_utf8(svg).unwrap()
        };
        let top = draw("copper.top");
        assert_eq!(
            group_paths(&top, "copper.top:holes"),
            2,
            "both holes reach top"
        );
        let at = |l: &str| top.find(&format!("data-layer=\"{l}\"")).unwrap();
        assert!(
            at("copper.top:net") < at("copper.top:holes")
                && at("copper.top:holes") < at("copper.top:edge"),
            "the net, then the holes, then the edges"
        );
        assert_eq!(
            group_paths(&draw("copper.in2"), "copper.in2:holes"),
            1,
            "the through via's"
        );
        assert_eq!(
            group_paths(&draw("copper.bottom"), "copper.bottom:holes"),
            1
        );
        assert!(
            !top.contains("data-layer=\"drill\""),
            "no drill layer was asked"
        );
    }

    #[test]
    fn a_nets_highlight_holds_its_fill() {
        use crate::board::testing::{MM, board};
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r1", "2", (15 * MM, 5 * MM), (MM, MM), Some("sig"));
        let pours = vec![(
            crate::id::Id::parse("p1", "pour").unwrap(),
            crate::board::pour::Pour::whole("gnd", crate::board::file::CopperLayer::Top),
        )];
        let rules = crate::board::rules::Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            None,
            Default::default(),
        );
        let layers = vec!["copper.top".to_owned()];
        let draw = |s: &BoardShapes, net: &str| {
            let (_, _, svg) = render(
                "b",
                s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: Some(net),
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
            .unwrap();
            String::from_utf8(svg).unwrap()
        };
        let bare = draw(&s, "gnd");
        s.pours =
            crate::board::pour::fill_all(&pours, &s, &rules, &crate::board::preset::JLC_2L, &[]);
        let filled = draw(&s, "gnd");
        assert!(
            filled.matches("<path").count() > bare.matches("<path").count(),
            "the fill is highlighted"
        );
        // A net only a fill carries is still a net to highlight.
        s.pads.retain(|p| p.net.as_deref() != Some("gnd"));
        s.pours[0].net = "gnd".into();
        assert!(draw(&s, "gnd").contains("<path"));
    }

    #[test]
    fn keepouts_and_documentation_layers_render() {
        use crate::board::testing::{MM, board, rect};
        let mut s = board(10 * MM, 5 * MM);
        s.keepouts.push(crate::board::shapes::KeepoutInfo {
            max_height_nm: None,
            side: None,
            reference: "b:keepout/k1".into(),
            part: None,
            layers: vec![0],
            keeps: vec![crate::footprint::Keep::Vias],
            shape: rect(ryu_board::geom::Point::new(5 * MM, 2 * MM), 2 * MM, 2 * MM),
        });
        s.layers.entry("comments".into()).or_default().push((
            "b:drawing/d1".into(),
            std::sync::Arc::new(rect(ryu_board::geom::Point::new(2 * MM, 2 * MM), MM, MM)),
        ));
        let ask = |l: &str| {
            let layers = vec![l.to_owned()];
            render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: None,
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: &[],
                    findings: &[],
                    comments: &[],
                    compare: None,
                },
            )
        };
        for l in ["keepout", "comments"] {
            let (_, _, svg) = ask(l).unwrap();
            assert!(
                String::from_utf8(svg).unwrap().contains("<path"),
                "{l} is drawn"
            );
        }
        assert_eq!(
            ask("eco.1").unwrap_err().code,
            Code::InvalidParam,
            "a layer nothing uses is unknown"
        );
        assert!(layers(2).contains(&"keepout".to_owned()));
    }

    #[test]
    fn renders_are_the_same_bytes_on_any_thread_count() {
        let s = BoardShapes {
            outline: Shape::regions(
                Polarity::Positive,
                [ryu_board::geom::Region::solid(
                    ryu_board::shape::rect(
                        0,
                        0,
                        10_000_000,
                        5_000_000,
                        &ryu_board::symbol::Corners::SHARP,
                    )
                    .unwrap(),
                )],
            ),
            ..BoardShapes::default()
        };
        let ask = Ask {
            layers: &[],
            bottom: false,
            net: None,
            window: None,
            size: 200,
            svg: false,
            ratsnest: &[],
            findings: &[],
            comments: &[],
            compare: None,
        };
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| render("b", &s, &ask).unwrap().2)
        };
        assert_eq!(run(1), run(8));
        let ask = Ask { size: 0, ..ask };
        assert_eq!(render("b", &s, &ask).unwrap_err().code, Code::InvalidParam);
    }

    #[test]
    fn the_ratsnest_and_findings_draw_over_the_layers() {
        use crate::board::testing::{MM, board};
        use ryu_board::geom::Point;
        let mut s = board(10 * MM, 5 * MM);
        s.smd("r1", "1", (2 * MM, 2 * MM), (MM, MM), Some("a")).smd(
            "r2",
            "1",
            (8 * MM, 2 * MM),
            (MM, MM),
            Some("a"),
        );
        let layers = vec!["copper.top".to_owned()];
        let draw = |lines: &[(Point, Point)], marks: &[Point]| {
            let (_, _, svg) = render(
                "b",
                &s,
                &Ask {
                    layers: &layers,
                    bottom: false,
                    net: None,
                    window: None,
                    size: 200,
                    svg: true,
                    ratsnest: lines,
                    findings: marks,
                    comments: &[],
                    compare: None,
                },
            )
            .unwrap();
            String::from_utf8(svg).unwrap()
        };
        let bare = draw(&[], &[]);
        let both = draw(
            &[(Point::new(2 * MM, 2 * MM), Point::new(8 * MM, 2 * MM))],
            &[Point::new(5 * MM, 2 * MM)],
        );
        assert!(
            both.matches("<path").count() >= bare.matches("<path").count() + 2,
            "{both}"
        );
    }

    #[test]
    fn a_compare_render_draws_marks_ghosts_and_leaders_with_their_refs() {
        let (_d, p, b) = crate::board::shapes::tests::via_in_pour();
        let c = crate::board::drc::check(&p, &b).unwrap();
        let owners = crate::board::scene::owners(&c.shapes, &mut Default::default());
        let via = owners.iter().find(|o| o.kind == "via").unwrap().clone();
        let mut cmp = crate::board::diff::Compare::default();
        cmp.marks
            .insert(via.reference.clone(), crate::board::diff::Mark::Added);
        cmp.ghosts.insert(via.reference.clone());
        cmp.leaders
            .push((via.reference.clone(), [0, 0], [2_000_000, 0]));
        let drawn = Compared {
            now: &owners,
            then: &owners,
            compare: &cmp,
            diff: [[0, 255, 0], [255, 200, 0], [255, 0, 0]],
        };
        let ask = |compare| Ask {
            layers: &[],
            bottom: false,
            net: None,
            window: None,
            size: 400,
            svg: true,
            ratsnest: &[],
            findings: &[],
            comments: &[],
            compare,
        };
        let (_, _, bytes) = render("b", &c.shapes, &ask(Some(&drawn))).unwrap();
        let svg = String::from_utf8(bytes).unwrap();
        let r = &via.reference;
        assert!(
            svg.contains(&format!(r#"data-layer="copper.top:added" data-ref="{r}""#)),
            "{svg}"
        );
        assert!(
            svg.contains(&format!(r#"data-layer="copper.top:ghost" data-ref="{r}""#)),
            "a ghost"
        );
        assert!(
            svg.contains(&format!(r#"data-layer="leader" data-ref="{r}""#)),
            "a leader"
        );
        // Without a compare, no reference is drawn.
        let (_, _, before) = render("b", &c.shapes, &ask(None)).unwrap();
        assert!(!String::from_utf8(before).unwrap().contains("data-ref"));
        // The PNG draws the ghost's colour too.
        let png = Ask {
            svg: false,
            ..ask(Some(&drawn))
        };
        let (_, mime, _) = render("b", &c.shapes, &png).unwrap();
        assert_eq!(mime, "image/png");
    }
}
