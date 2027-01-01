//! Pour fills (design 924): an area less grown obstacles, opened to a
//! least width, joined to thermal pads by spokes, its islands dropped.
//! Product-neutral: the caller grows each obstacle by its rule (plus
//! [`BOUND`] and a nanometre) and says which copper is the pour's own.
//! Exact integer booleans throughout (`poly`); the same polygons on
//! every machine and thread count.

use crate::measure::{self, Body, Verdict};
use crate::poly::{self, FillRule, FlattenOptions, Op, Polygons, Rings};
use crate::tree;
use rayon::prelude::*;
use ryu_board::geom::{Mdeg, Nm, Place, Point, Rect};

/// The bound fills are flattened at (ryueda 7.E, question 1305: 1 µm;
/// 7.D's 10 nm put a plane's time in its round corners' vertices, 9.9 s
/// against 0.64 s on the bars' board). Obstacles grow by their rule plus
/// this and a nanometre, so a fill is exactly clear of copper by its rule
/// either way.
pub const BOUND: Nm = 1_000;

/// The flattening fills use.
pub fn opts() -> FlattenOptions {
    FlattenOptions::new(BOUND)
}

/// What of a fill lies outside its area by more than the grid rounds:
/// empty for every fill. The fill is clipped to its area, but a second
/// boolean (this difference) rounds their shared edges through other hot
/// pixels, so the bare difference may keep slivers under 2 nm wide where
/// an edge of the area isn't on the grid (fuzzed: `copper`).
pub fn outside(fill: &Polygons, area: &Polygons) -> Polygons {
    poly::shrink(&poly::difference(fill, area), 1, &FlattenOptions::new(1))
}

/// A pad the fill reaches by thermal spokes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThermalPad {
    pub at: Point,
    /// Its axes' angle, millidegrees counterclockwise.
    pub rotation_mdeg: i64,
    /// Half its extent along its own x and y axes.
    pub half: [Nm; 2],
    pub gap: Nm,
    pub spoke: Nm,
    /// How many spokes are kept at most, opposite ones first (2 to 4;
    /// ryueda 16.C).
    pub spokes: u8,
    /// Their turn off the pad's axes, millidegrees (0 or 45°; ryueda 16.C).
    pub angle_mdeg: i64,
}

/// The order spokes are taken in when fewer than four are kept: opposite
/// ones first (ryueda 16.C).
const ORDER: [usize; 4] = [0, 2, 1, 3];

/// Of the candidates `kept` (a bit each: a side's long spoke at `k`, its
/// short one at `k + 4`, as [`chosen`] gives them), the first `n` sides
/// in [`ORDER`].
fn limit(kept: u8, n: u8) -> u8 {
    let mut out = 0u8;
    for k in ORDER {
        if out.count_ones() as u8 >= n {
            break;
        }
        out |= kept & ((1 << k) | (1 << (k + 4)));
    }
    out
}

/// What to fill.
#[derive(Clone, Debug)]
pub struct Ask {
    /// Where the fill may go.
    pub area: Polygons,
    /// What it must avoid, each already grown by its rule.
    pub obstacles: Vec<std::sync::Arc<Polygons>>,
    /// Other nets' copper grown by its clearance: spokes must miss it.
    pub spoke_obstacles: Vec<std::sync::Arc<Polygons>>,
    pub thermals: Vec<ThermalPad>,
    /// No neck or sliver narrower than this is left (0: none removed).
    pub min_width: Nm,
    /// The pour's net's copper on the layer: an island touching none of
    /// it is dropped.
    pub own: Vec<Body>,
    pub keep_islands: bool,
}

/// What a fill came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fill {
    pub polygons: Polygons,
    pub islands_removed: usize,
    /// Polygons (by index) whose contact with the pour's copper the
    /// bodies' bounds couldn't decide: kept.
    pub uncertain: Vec<usize>,
    /// Spokes kept per thermal pad, in the ask's order.
    pub spokes: Vec<u8>,
}

/// Every ring of `ps`, as one operand.
fn all_rings(ps: &[Polygons]) -> Rings {
    let mut rings = Rings::default();
    for p in ps {
        let r = p.rings();
        rings.bound = rings.bound.max(r.bound);
        rings.rings.extend(r.rings);
    }
    rings
}

/// The union of `ps`.
pub fn union_all(ps: &[Polygons]) -> Polygons {
    poly::simplify(&all_rings(ps), FillRule::Positive)
}

/// A thermal pad's candidate spokes along its axes (turned by its angle)
/// from its centre, a diagonal one from its corner (ryueda 16.C): four
/// long ones (past its gap by the spoke's width or the least width,
/// whichever is more), then the four short ones (past the gap by the
/// least width alone), each the fallback for its side's long one where
/// that meets another net's copper. KiCad's spoke ends at the fill:
/// osm-l-bmc-som's C186.1 has its spoke 0.3 mm past the gap only where
/// nothing is (#1385).
fn spokes(t: &ThermalPad, min_width: Nm) -> Vec<Polygons> {
    let w = t.spoke / 2;
    let diagonal = t.angle_mdeg.rem_euclid(90_000) != 0;
    let corner = ryu_board::geom::ceil_sqrt(
        i128::from(t.half[0]) * i128::from(t.half[0])
            + i128::from(t.half[1]) * i128::from(t.half[1]),
    ) as Nm;
    (0..8)
        .map(|k| {
            let past = if k < 4 {
                min_width.max(t.spoke)
            } else {
                min_width.max(1)
            };
            let reach = if diagonal { corner } else { t.half[k % 2] };
            let length = reach + t.gap + past;
            let place = Place {
                at: t.at,
                rot: Mdeg::new(t.rotation_mdeg + t.angle_mdeg + 90_000 * (k % 4) as i64),
                mirror: false,
                scale: None,
            };
            let ring: Vec<Point> = [(0, -w), (length, -w), (length, w), (0, w)]
                .iter()
                .map(|&(x, y)| place.point(Point::new(x, y)))
                .collect();
            // A turn off the axes rounds each corner to the nanometre.
            poly::simplify(&Rings::new(vec![ring], 1), FillRule::NonZero)
        })
        .collect()
}

/// Which of a pad's eight [`spokes`] are kept, a bit each: each side's long
/// one where it is kept, else its short one where that is.
fn chosen(spokes: &[Polygons], opened: &Rings, blocked: &[(&Polygons, Option<Rect>)]) -> u8 {
    let mut bits = 0u8;
    for k in 0..4 {
        if spoke_kept(&spokes[k], opened, blocked) {
            bits |= 1 << k;
        } else if spoke_kept(&spokes[k + 4], opened, blocked) {
            bits |= 1 << (k + 4);
        }
    }
    bits
}

/// The area less `obstacles`, opened by half `min_width`. The opening's
/// shrink goes through the difference, (A - U O) shrunk by d being A
/// shrunk by d less each O grown by d: the area is simple and the
/// obstacles small and grown in parallel, so no plane-sized polygon is
/// shrunk. One boolean for the difference (a union first would be a
/// second pass over a plane's thousands of obstacles).
fn opened_of(area: &Polygons, obstacles: &[&Polygons], min_width: Nm) -> Polygons {
    let d = min_width / 2;
    if min_width > 1 {
        let grown: Vec<Polygons> = obstacles
            .par_iter()
            .map(|o| poly::grow(o, d, &opts()))
            .collect();
        let grown: Vec<&Polygons> = grown.iter().collect();
        opened_grown(area, &grown, min_width)
    } else {
        opened_of_plain(area, obstacles)
    }
}

/// [`opened_of`] with the obstacles already grown by half the least
/// width (a tiled fill grows each once, for every window it is in).
fn opened_grown(area: &Polygons, grown: &[&Polygons], min_width: Nm) -> Polygons {
    let d = min_width / 2;
    {
        let mut rings = Rings::default();
        for o in grown {
            let r = o.rings();
            rings.bound = rings.bound.max(r.bound);
            rings.rings.extend(r.rings);
        }
        let shrunk = poly::boolean(
            &poly::shrink(area, d, &opts()).rings(),
            FillRule::NonZero,
            &rings,
            FillRule::NonZero,
            Op::Difference,
        );
        poly::grow(&shrunk, d, &opts())
    }
}

/// The area less the obstacles, not opened (a least width of 1 nm or none).
fn opened_of_plain(area: &Polygons, obstacles: &[&Polygons]) -> Polygons {
    {
        let mut rings = Rings::default();
        for o in obstacles {
            let r = o.rings();
            rings.bound = rings.bound.max(r.bound);
            rings.rings.extend(r.rings);
        }
        poly::boolean(
            &area.rings(),
            FillRule::NonZero,
            &rings,
            FillRule::NonZero,
            Op::Difference,
        )
    }
}

/// Whether a spoke is kept: it reaches the opened fill (cut to the
/// spoke's box: a nanometre's rounding at the box's edges, outside the
/// spoke, not a boolean of the whole plane) and misses, exactly, every
/// other net's copper whose box meets it.
fn spoke_kept(s: &Polygons, opened: &Rings, blocked: &[(&Polygons, Option<Rect>)]) -> bool {
    let Some(b) = s.bounds() else {
        return false;
    };
    let near = poly::clip(opened, tree::grown(&b, 2));
    let reaches = !poly::boolean(
        &s.rings(),
        FillRule::NonZero,
        &near,
        FillRule::NonZero,
        Op::Intersection,
    )
    .is_empty();
    reaches
        && blocked
            .iter()
            .filter(|(_, ob)| ob.is_some_and(|ob| tree::meets(&ob, &b)))
            .all(|(o, _)| poly::intersection(s, o).is_empty())
}

/// A place a fill narrows below a width (ryueda 16.C's `pour_neck`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neck {
    /// A point of the narrow piece.
    pub at: Point,
    /// Its width, to 1 µm below: the widest opening that keeps any of it.
    pub width: Nm,
}

/// The necks of `fill` narrower than `width`: the pieces the opening by
/// `width` removes that touch two or more of the pieces it keeps, so that
/// current crossing them passes through less than `width` of copper.
/// Corners the opening rounds touch one kept piece and aren't necks. A
/// passage shorter than `width` isn't one either: the copper either side
/// reaches across it. A tiled fill's pieces are merged first. Ordered by point, so the answer is the same everywhere.
pub fn necks(fill: &Polygons, width: Nm) -> Vec<Neck> {
    let o = opts();
    // A tiled fill's pieces meet at the seams: one figure first.
    let fill = &poly::simplify(&fill.rings(), FillRule::NonZero);
    let opened = poly::open(fill, width / 2, &o);
    let lost = poly::difference(fill, &opened);
    let touch = opened.bound + lost.bound + 2;
    // Each kept piece's rings and box, made once: a plane's are asked by
    // every piece it lost.
    let kept: Vec<(Rings, Rect)> = opened
        .polygons
        .iter()
        .map(|p| {
            let rings = Rings {
                rings: p.rings().cloned().collect(),
                bound: opened.bound,
            };
            (rings, p.bounds())
        })
        .collect();
    let judged = |p: &poly::Polygon| {
        let piece = Polygons {
            polygons: vec![p.clone()],
            bound: lost.bound,
        };
        let near = poly::grow(&piece, touch, &o);
        let nb = near.bounds()?;
        let rings = near.rings();
        let touches = kept
            .iter()
            .filter(|(_, kb)| tree::meets(kb, &nb))
            .filter(|(k, _)| touches(&rings, &nb, k))
            .take(2)
            .count();
        (touches == 2).then(|| Neck {
            at: inside(&piece, p),
            width: widest_opening(&piece, width, &o),
        })
    };
    let mut out: Vec<Neck> = lost.polygons.par_iter().filter_map(judged).collect();
    out.sort_by_key(|n| (n.at.x, n.at.y, n.width));
    out
}

/// Whether `near`, whose box is `nb`, meets `kept`: only the kept copper
/// beside it is read (cut to the box and two nanometres round it, so the
/// cut's own rounding lies outside `near`), not a whole plane's rings.
fn touches(near: &Rings, nb: &Rect, kept: &Rings) -> bool {
    let beside = poly::clip(kept, tree::grown(nb, 2));
    !poly::boolean(
        near,
        FillRule::NonZero,
        &beside,
        FillRule::NonZero,
        Op::Intersection,
    )
    .is_empty()
}

/// The widest opening under `width` that keeps any of `piece`, to 1 µm
/// below.
fn widest_opening(piece: &Polygons, width: Nm, o: &FlattenOptions) -> Nm {
    let (mut lo, mut hi) = (0, width);
    while hi - lo > 1_000 {
        let mid = lo + (hi - lo) / 2;
        if poly::open(piece, mid / 2, o).is_empty() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo
}

/// A point of `p`: its box's centre where `piece` surely holds it, else
/// its first vertex.
fn inside(piece: &Polygons, p: &poly::Polygon) -> Point {
    let b = p.bounds();
    let c = Point::new(b.min.x / 2 + b.max.x / 2, b.min.y / 2 + b.max.y / 2);
    if piece.contains(c) == Verdict::Yes {
        c
    } else {
        p.outer[0]
    }
}

/// A piece of copper narrower than a width ([`slivers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sliver {
    /// A point of the piece.
    pub at: Point,
    /// Its width, to 1 µm below: the widest opening that keeps any of it.
    pub width: Nm,
    /// The piece's box.
    pub bounds: Rect,
}

/// Copper of `fill` narrower than `width` (ryueda 16.D's `copper_sliver`):
/// the pieces the opening by `width` removes whose box's longer side
/// exceeds `width`. A convex corner of at least 90° leaves a remnant
/// within a `width/2` box, so rounded corners aren't slivers; a corner
/// sharper than about 50° leaves a longer one, which is a sliver of copper
/// as much as an acid trap is. Necks ([`necks`]) are slivers too. Width
/// to 1 µm below, as `necks`; ordered by point.
pub fn slivers(fill: &Polygons, width: Nm) -> Vec<Sliver> {
    let o = opts();
    let fill = &poly::simplify(&fill.rings(), FillRule::NonZero);
    let opened = poly::open(fill, width / 2, &o);
    let lost = poly::difference(fill, &opened);
    let mut out = Vec::new();
    for p in &lost.polygons {
        let b = p.bounds();
        if (b.max.x - b.min.x).max(b.max.y - b.min.y) <= width {
            continue;
        }
        let piece = Polygons {
            polygons: vec![p.clone()],
            bound: lost.bound,
        };
        out.push(Sliver {
            at: inside(&piece, p),
            width: widest_opening(&piece, width, &o),
            bounds: b,
        });
    }
    out.sort_by_key(|n| (n.at.x, n.at.y, n.width));
    out
}

/// The fill.
pub fn fill(ask: &Ask) -> Fill {
    let obstacles: Vec<&Polygons> = ask.obstacles.iter().map(|o| &**o).collect();
    let opened = opened_of(&ask.area, &obstacles, ask.min_width);
    let opened_rings = opened.rings();
    let blocked: Vec<(&Polygons, Option<Rect>)> = ask
        .spoke_obstacles
        .iter()
        .map(|o| (&**o, o.bounds()))
        .collect();
    let mut kept = opened_rings.clone();
    let mut counts = Vec::with_capacity(ask.thermals.len());
    for t in &ask.thermals {
        let all = spokes(t, ask.min_width);
        let bits = limit(chosen(&all, &opened_rings, &blocked), t.spokes);
        for (k, s) in all.iter().enumerate() {
            if bits & (1 << k) != 0 {
                let r = s.rings();
                kept.bound = kept.bound.max(r.bound);
                kept.rings.extend(r.rings);
            }
        }
        counts.push(bits.count_ones() as u8);
    }
    // The fill and its spokes joined and clipped to the area in one
    // boolean: the opening's grow and the spokes may reach past it (by a
    // flattening bound, or a spoke's length near its edge).
    let joined = poly::boolean(
        &kept,
        FillRule::NonZero,
        &ask.area.rings(),
        FillRule::NonZero,
        Op::Intersection,
    );
    let mut out = Vec::new();
    let mut uncertain = Vec::new();
    let mut removed = 0;
    for p in &joined.polygons {
        let one = Polygons {
            polygons: vec![p.clone()],
            bound: joined.bound,
        };
        match own_contact(&ask.own, &one.body()) {
            Verdict::Yes => out.push(p.clone()),
            Verdict::Uncertain => {
                uncertain.push(out.len());
                out.push(p.clone());
            }
            Verdict::No if ask.keep_islands => out.push(p.clone()),
            Verdict::No => removed += 1,
        }
    }
    Fill {
        polygons: Polygons {
            polygons: out,
            bound: joined.bound,
        },
        islands_removed: removed,
        uncertain,
        spokes: counts,
    }
}

/// Whether a body touches any of the pour's own copper.
fn own_contact(own: &[Body], body: &Body) -> Verdict {
    own.iter()
        .map(|o| measure::touches(o, body))
        .fold(Verdict::No, |acc, v| match (acc, v) {
            (Verdict::Yes, _) | (_, Verdict::Yes) => Verdict::Yes,
            (Verdict::Uncertain, _) | (_, Verdict::Uncertain) => Verdict::Uncertain,
            _ => Verdict::No,
        })
}

/// The tiles' side: fills by tile are cut into squares of it aligned to
/// the origin, each filled from what lies within reach of it (ryueda
/// 7.E, #1067).
pub const TILE: Nm = 8_000_000;

/// How far a tile's seam can move its fill's outline: the exact
/// boolean's snap of the crossings to the nanometre. Callers grow
/// obstacles by this more for tiled fills.
pub const TILE_SNAP: Nm = 1;

/// One tile's fill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileFill {
    /// Its lower-left corner (a multiple of the side).
    pub at: Point,
    /// The hash of what its window's fill and spoke choices read.
    pub key_a: [u8; 16],
    /// The hash of everything its fill read: `key_a` and the kept spokes
    /// reaching it.
    pub key: [u8; 16],
    /// Its polygons, inside the tile, before islands are dropped.
    pub fill: Polygons,
    /// Each of its thermal pads' spoke choices (by the pad's hash), one
    /// bit a spoke.
    pub choices: Vec<([u8; 16], u8)>,
    /// Its polygons (by index) dropped as islands.
    pub dropped: Vec<usize>,
    /// Each polygon's body, built once with the fill and carried with it
    /// while the tile is reused (ryueda 21.D).
    pub bodies: std::sync::Arc<Vec<Body>>,
}

/// A fill by tiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tiled {
    pub side: Nm,
    pub tiles: Vec<TileFill>,
    /// Regions (joined across seams) dropped as islands.
    pub islands_removed: usize,
    /// Pieces (tile, polygon) whose contact with the pour's copper the
    /// bounds couldn't decide: kept.
    pub uncertain: Vec<(usize, usize)>,
    /// Spokes kept per thermal pad, in the ask's order.
    pub spokes: Vec<u8>,
    /// The seam joins between neighbouring tiles' pieces: (tile corner,
    /// piece, tile corner, piece), the first corner the lesser, sorted
    /// (ryueda 21.D: a pair of reused tiles keeps its joins).
    pub joins: Vec<(Point, u32, Point, u32)>,
}

impl Tiled {
    /// Every kept piece, tile by tile (not merged across seams).
    pub fn polygons(&self) -> Polygons {
        let mut out = Polygons::default();
        for t in &self.tiles {
            out.bound = out.bound.max(t.fill.bound);
            for (i, p) in t.fill.polygons.iter().enumerate() {
                if !t.dropped.contains(&i) {
                    out.polygons.push(p.clone());
                }
            }
        }
        out
    }

    /// Every kept piece with its tile and index, in tile order.
    pub fn pieces(&self) -> impl Iterator<Item = (usize, usize, &poly::Polygon)> {
        self.tiles.iter().enumerate().flat_map(|(ti, t)| {
            t.fill
                .polygons
                .iter()
                .enumerate()
                .filter(move |(i, _)| !t.dropped.contains(i))
                .map(move |(i, p)| (ti, i, p))
        })
    }
}

static TILES_FILLED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many tiles' fills have been computed rather than reused, in this
/// process: for tests and bars.
pub fn tiles_filled() -> usize {
    TILES_FILLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// A rectangle as polygons: what [`poly::simplify`] makes of its ring,
/// built directly (ryueda 21.B: twice per tile, every fill, 14,743
/// booleans on the scale board's track write). The ring as `simplify`
/// gives it: counter-clockwise from its least corner; nothing when the
/// rectangle has no area. Its bound is a boolean's, a nanometre.
fn rect_polys(r: &Rect) -> Polygons {
    // A boolean's bound: its snap rounding's nanometre.
    if r.min.x >= r.max.x || r.min.y >= r.max.y {
        return Polygons {
            polygons: Vec::new(),
            bound: 1,
        };
    }
    let outer = vec![
        r.min,
        Point::new(r.max.x, r.min.y),
        r.max,
        Point::new(r.min.x, r.max.y),
    ];
    Polygons {
        polygons: vec![poly::Polygon {
            outer,
            holes: Vec::new(),
        }],
        bound: 1,
    }
}

/// A figure clipped to many small rectangles, each ring's box worked out
/// once. A ring that comes nowhere near a rectangle changes nothing inside
/// it, so each clip is given the others alone: a pour cut by a plane's
/// thousand clearance holes was read whole, twice a tile (#2907).
struct Clipped<'a> {
    of: &'a Polygons,
    /// Each polygon's outer box, and its holes'.
    boxes: Vec<(Rect, Vec<Rect>)>,
}

impl<'a> Clipped<'a> {
    fn new(of: &'a Polygons) -> Self {
        let boxes = (of.polygons.iter())
            .map(|p| {
                let holes = p.holes.iter().map(|h| poly::ring_bounds(h)).collect();
                (poly::ring_bounds(&p.outer), holes)
            })
            .collect();
        Clipped { of, boxes }
    }

    /// The figure's share of `r`, as `poly::intersection` with it gives.
    fn clip(&self, r: &Rect) -> Polygons {
        poly::intersection(&self.near(r), &rect_polys(r))
    }

    /// The figure but for the rings that come nowhere near `r`.
    fn near(&self, r: &Rect) -> Polygons {
        // Further than snapping moves a point.
        let w = tree::grown(r, 4 * BOUND);
        let polygons = (self.of.polygons.iter().zip(&self.boxes))
            .filter(|(_, (outer, _))| tree::meets(outer, &w))
            .map(|(p, (_, holes))| poly::Polygon {
                outer: p.outer.clone(),
                holes: (p.holes.iter().zip(holes))
                    .filter(|(_, b)| tree::meets(b, &w))
                    .map(|(h, _)| h.clone())
                    .collect(),
            })
            .collect();
        Polygons {
            polygons,
            bound: self.of.bound,
        }
    }
}

#[cfg(test)]
mod rect_tests {
    use super::*;

    /// The direct rectangle is the general path's, bit for bit, at every
    /// scale, degenerate ones included.
    #[test]
    fn rect_polys_are_simplifys() {
        let general = |r: &Rect| {
            let ring = vec![
                r.min,
                Point::new(r.max.x, r.min.y),
                r.max,
                Point::new(r.min.x, r.max.y),
            ];
            poly::simplify(&Rings::new(vec![ring], 0), FillRule::NonZero)
        };
        let mut s = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |m: i64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % (2 * m as u64 + 1)) as i64 - m
        };
        let mut rects = vec![
            Rect::new(Point::new(0, 0), Point::new(0, 0)),
            Rect::new(Point::new(0, 0), Point::new(5, 0)),
            Rect::new(Point::new(0, 0), Point::new(0, 5)),
            Rect::new(Point::new(-1, -1), Point::new(1, 1)),
            Rect::new(Point::new(0, 0), Point::new(8_000_000, 8_000_000)),
        ];
        for scale in [3, 1_000, 1_000_000, 1_000_000_000] {
            for _ in 0..200 {
                let (x, y) = (next(scale), next(scale));
                let (w, h) = (next(scale).abs(), next(scale).abs());
                rects.push(Rect::new(Point::new(x, y), Point::new(x + w, y + h)));
            }
        }
        for r in &rects {
            assert_eq!(rect_polys(r), general(r), "{r:?}");
        }
    }

    /// A clip that leaves out the rings far from its rectangle is the whole
    /// figure's, bit for bit, whatever lies on or beside the rectangle's
    /// edges; and it reads only the rings near it (#2907).
    #[test]
    fn a_clip_by_near_rings_is_the_whole_figures() {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |m: i64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % m as u64) as i64
        };
        for case in 0..60 {
            // A plate, and islands beside it, cut by eight-sided holes; some
            // of them touch the grid's lines or each other.
            let side = [40_000, 1_000_000, 8_000_000][case % 3];
            let mut holes = Vec::new();
            for _ in 0..60 {
                let on = next(3) == 0;
                let c = [next(8 * side) - side, next(6 * side) - side];
                let c = if on { c.map(|v| v / side * side) } else { c };
                let (a, b) = (1 + next(side / 2), 1 + next(side / 4));
                holes.push(vec![
                    Point::new(c[0] + a, c[1] - b),
                    Point::new(c[0] + a, c[1] + b),
                    Point::new(c[0] + b, c[1] + a),
                    Point::new(c[0] - b, c[1] + a),
                    Point::new(c[0] - a, c[1] + b),
                    Point::new(c[0] - a, c[1] - b),
                    Point::new(c[0] - b, c[1] - a),
                    Point::new(c[0] + b, c[1] - a),
                ]);
            }
            let cut = poly::simplify(&Rings::new(holes, 0), FillRule::NonZero);
            let plate = rect_polys(&Rect::new(
                Point::new(-side / 3, 0),
                Point::new(5 * side, 4 * side + 7),
            ));
            let of = match case % 4 {
                0 => cut,
                1 => poly::xor(&plate, &cut),
                _ => poly::difference(&plate, &cut),
            };
            let clipped = Clipped::new(&of);
            for j in -1..6 {
                for i in -1..7 {
                    let at = Point::new(i * side, j * side);
                    let t = Rect::new(at, at.offset(side, side));
                    for r in [t, tree::grown(&t, side / 7 + next(3))] {
                        let whole = poly::intersection(&of, &rect_polys(&r));
                        assert_eq!(clipped.clip(&r), whole, "case {case}, {r:?}");
                    }
                }
            }
        }
        // A plate of a thousand holes: a tile reads its own few.
        let hole = |k: i64| {
            let (x, y) = (k % 40 * 1_000_000, k / 40 * 1_000_000);
            rect_polys(&Rect::new(
                Point::new(x + 400_000, y + 400_000),
                Point::new(x + 600_000, y + 600_000),
            ))
        };
        let holes = (0..1_000).flat_map(|k| hole(k).polygons).map(|p| p.outer);
        let cut = poly::simplify(&Rings::new(holes.collect(), 0), FillRule::NonZero);
        let plate = rect_polys(&Rect::new(
            Point::new(0, 0),
            Point::new(40_000_000, 25_000_000),
        ));
        let of = poly::difference(&plate, &cut);
        let at = Point::new(8_000_000, 8_000_000);
        let near = Clipped::new(&of).near(&Rect::new(at, at.offset(4_000_000, 4_000_000)));
        assert_eq!(near.polygons[0].holes.len(), 16);
    }
}

/// A 128-bit fingerprint of a tile's inputs: two independent 64-bit
/// multiply-xorshift streams over their integers. Not cryptographic (no
/// one chooses a board to collide with another); the same on every
/// machine.
#[derive(Clone, Copy)]
struct Print(u64, u64);

impl Print {
    fn new(tag: &str) -> Print {
        let mut p = Print(0x9e37_79b9_7f4a_7c15, 0xc2b2_ae3d_27d4_eb4f);
        for b in tag.bytes() {
            p.word(u64::from(b));
        }
        p
    }

    fn word(&mut self, v: u64) {
        let mix = |h: u64, v: u64, k: u64| {
            let x = (h ^ v).wrapping_mul(k);
            x ^ (x >> 29)
        };
        self.0 = mix(self.0, v, 0xff51_afd7_ed55_8ccd);
        self.1 = mix(self.1.rotate_left(17), v, 0xc4ce_b9fe_1a85_ec53);
    }

    fn int(&mut self, v: i64) {
        self.word(v as u64);
    }

    fn print(&mut self, p: &[u8; 16]) {
        self.word(u64::from_le_bytes(p[..8].try_into().unwrap()));
        self.word(u64::from_le_bytes(p[8..].try_into().unwrap()));
    }

    fn finish(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&self.0.to_le_bytes());
        out[8..].copy_from_slice(&self.1.to_le_bytes());
        out
    }
}

fn hash_rings(h: &mut Print, p: &Polygons) {
    h.int(p.bound);
    for poly in &p.polygons {
        for r in poly.rings() {
            h.int(r.len() as i64);
            for q in r {
                h.int(q.x);
                h.int(q.y);
            }
        }
        h.int(-1);
    }
}

fn thermal_hash(t: &ThermalPad) -> [u8; 16] {
    let mut h = Print::new("thermal");
    for v in [
        t.at.x,
        t.at.y,
        t.rotation_mdeg,
        t.half[0],
        t.half[1],
        t.gap,
        t.spoke,
        i64::from(t.spokes),
        t.angle_mdeg,
    ] {
        h.int(v);
    }
    h.finish()
}

/// The fill by tiles of `side`, each filled from the ask within reach of
/// it, in parallel; `prev`'s tiles are reused where their inputs hash the
/// same. Spokes are chosen in the tile holding their pad's centre, from
/// that tile's window; islands are found across seams by the pieces'
/// contacts.
pub fn fill_tiled(ask: &Ask, side: Nm, prev: Option<&Tiled>) -> Tiled {
    fill_tiled_counted(ask, side, prev).0
}

/// `cell`'s value, computed by `f` if it has none yet, never waiting for
/// another computation of it. `f` runs a parallel boolean, and a thread
/// waiting inside it may steal another tile's job that asks for the same
/// cell; behind `OnceLock::get_or_init` that thread waited on itself
/// (7.G). Two threads may each grow it once: `poly::grow` gives the same
/// bits every time, so whichever `set` lands first is the same value.
fn grown_once(cell: &std::sync::OnceLock<Polygons>, f: impl FnOnce() -> Polygons) -> &Polygons {
    if let Some(v) = cell.get() {
        return v;
    }
    let _ = cell.set(f());
    cell.get().expect("set above or by another thread")
}

/// [`fill_tiled`], and how many tiles it filled rather than reused.
pub fn fill_tiled_counted(ask: &Ask, side: Nm, prev: Option<&Tiled>) -> (Tiled, usize) {
    let filled = std::sync::atomic::AtomicUsize::new(0);
    let side = side.max(1);
    let prev = prev.filter(|p| p.side == side);
    let longest = ask
        .thermals
        .iter()
        .map(|t| t.half[0].max(t.half[1]) + t.gap + t.spoke.max(ask.min_width))
        .max()
        .unwrap_or(0);
    // A tile's fill reads what lies within the least width (the opening),
    // a spoke's length (its pads' spokes, from a centre inside it, chosen
    // against its window) and the bounds of it.
    let reach = ask.min_width + longest + 4 * BOUND + 2;
    let Some(bounds) = ask.area.bounds() else {
        return (
            Tiled {
                side,
                tiles: Vec::new(),
                islands_removed: 0,
                uncertain: Vec::new(),
                spokes: vec![0; ask.thermals.len()],
                joins: Vec::new(),
            },
            0,
        );
    };
    let lo = |v: Nm| v.div_euclid(side);
    let corners: Vec<Point> = (lo(bounds.min.y)..=lo(bounds.max.y))
        .flat_map(|j| {
            (lo(bounds.min.x)..=lo(bounds.max.x)).map(move |i| Point::new(i * side, j * side))
        })
        .collect();
    let tile_rect = |at: Point| Rect {
        min: at,
        max: at.offset(side, side),
    };
    let obstacle_boxes: Vec<Option<Rect>> = ask.obstacles.iter().map(|o| o.bounds()).collect();
    let blocked: Vec<(&Polygons, Option<Rect>)> = ask
        .spoke_obstacles
        .iter()
        .map(|o| (&**o, o.bounds()))
        .collect();
    let within = Clipped::new(&ask.area);
    let tile_of = |p: Point| Point::new(lo(p.x) * side, lo(p.y) * side);
    // Each tile's obstacles and spoke obstacles, by index in the ask's
    // order: those whose boxes meet its window (a superset, by tile index,
    // then judged exactly by box), so no tile looks at them all.
    let bucket = |boxes: &[Option<Rect>]| {
        let mut out: std::collections::HashMap<(i64, i64), Vec<usize>> =
            std::collections::HashMap::new();
        for (k, b) in boxes.iter().enumerate() {
            let Some(b) = b else { continue };
            let g = tree::grown(b, reach);
            for j in lo(g.min.y) - 1..=lo(g.max.y) {
                for i in lo(g.min.x) - 1..=lo(g.max.x) {
                    out.entry((i, j)).or_default().push(k);
                }
            }
        }
        out
    };
    let obstacle_tiles = bucket(&obstacle_boxes);
    let blocked_boxes: Vec<Option<Rect>> = blocked.iter().map(|(_, b)| *b).collect();
    let blocked_tiles = bucket(&blocked_boxes);
    let near = |tiles: &std::collections::HashMap<(i64, i64), Vec<usize>>,
                boxes: &[Option<Rect>],
                at: Point,
                w: &Rect|
     -> Vec<usize> {
        tiles
            .get(&(lo(at.x), lo(at.y)))
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|&k| boxes[k].is_some_and(|b| tree::meets(&b, w)))
                    .collect()
            })
            .unwrap_or_default()
    };
    // Each obstacle grown by half the least width once, when a window
    // first needs it.
    let grown: Vec<std::sync::OnceLock<Polygons>> = (0..ask.obstacles.len())
        .map(|_| std::sync::OnceLock::new())
        .collect();
    let open_window = |window_area: &Polygons, idx: &[usize]| -> Polygons {
        if ask.min_width > 1 {
            let d = ask.min_width / 2;
            let g: Vec<&Polygons> = idx
                .iter()
                .map(|&k| grown_once(&grown[k], || poly::grow(&ask.obstacles[k], d, &opts())))
                .collect();
            opened_grown(window_area, &g, ask.min_width)
        } else {
            let o: Vec<&Polygons> = idx.iter().map(|&k| &*ask.obstacles[k]).collect();
            opened_of_plain(window_area, &o)
        }
    };
    let prev_at: std::collections::BTreeMap<(i64, i64), &TileFill> = prev
        .map(|p| p.tiles.iter().map(|t| ((t.at.x, t.at.y), t)).collect())
        .unwrap_or_default();
    // Phase A: each tile's window cut and opened, its pads' spokes chosen.
    struct A {
        at: Point,
        key_a: [u8; 16],
        area: Polygons,
        opened: Option<Polygons>,
        choices: Vec<([u8; 16], u8)>,
    }
    let phase_a = |at: Point| -> Option<A> {
        let t = tile_rect(at);
        let w = tree::grown(&t, reach);
        let area = within.clip(&t);
        if area.is_empty() {
            return None;
        }
        let window_area = within.clip(&w);
        let idx = near(&obstacle_tiles, &obstacle_boxes, at, &w);
        let obstacles: Vec<&Polygons> = idx.iter().map(|&k| &*ask.obstacles[k]).collect();
        let mine: Vec<&ThermalPad> = ask
            .thermals
            .iter()
            .filter(|th| tile_of(th.at) == at)
            .collect();
        let mut h = Print::new("ryu-copper.tile-a.2");
        h.int(side);
        h.int(ask.min_width);
        h.int(BOUND);
        hash_rings(&mut h, &window_area);
        for o in &obstacles {
            hash_rings(&mut h, o);
        }
        h.int(-2);
        for k in near(&blocked_tiles, &blocked_boxes, at, &w) {
            hash_rings(&mut h, blocked[k].0);
        }
        h.int(-3);
        for th in &mine {
            h.print(&thermal_hash(th));
        }
        let key_a = h.finish();
        if let Some(old) = prev_at.get(&(at.x, at.y))
            && old.key_a == key_a
        {
            return Some(A {
                at,
                key_a,
                area,
                opened: None,
                choices: old.choices.clone(),
            });
        }
        let opened = open_window(&window_area, &idx);
        let rings = opened.rings();
        let choices = mine
            .iter()
            .map(|th| {
                (
                    thermal_hash(th),
                    chosen(&spokes(th, ask.min_width), &rings, &blocked),
                )
            })
            .collect();
        Some(A {
            at,
            key_a,
            area,
            opened: Some(opened),
            choices,
        })
    };
    let a: Vec<A> = corners.par_iter().filter_map(|at| phase_a(*at)).collect();
    // Every kept spoke, with its box.
    let chosen: std::collections::BTreeMap<[u8; 16], u8> =
        a.iter().flat_map(|x| x.choices.iter().cloned()).collect();
    let mut counts = Vec::with_capacity(ask.thermals.len());
    let mut kept_spokes: Vec<(Polygons, Rect)> = Vec::new();
    for th in &ask.thermals {
        let bits = limit(
            chosen.get(&thermal_hash(th)).copied().unwrap_or(0),
            th.spokes,
        );
        counts.push(bits.count_ones() as u8);
        for (k, s) in spokes(th, ask.min_width).into_iter().enumerate() {
            if bits & (1 << k) != 0
                && let Some(b) = s.bounds()
            {
                kept_spokes.push((s, b));
            }
        }
    }
    // Phase B: each tile's opened fill and the kept spokes reaching it,
    // clipped to its share of the area.
    let tiles: Vec<TileFill> = a
        .into_par_iter()
        .map(|x| {
            let t = tile_rect(x.at);
            let mine: Vec<&(Polygons, Rect)> = kept_spokes
                .iter()
                .filter(|(_, b)| tree::meets(b, &t))
                .collect();
            let mut h = Print::new("ryu-copper.tile.2");
            h.print(&x.key_a);
            for (s, _) in &mine {
                hash_rings(&mut h, s);
            }
            let key = h.finish();
            if let Some(old) = prev_at.get(&(x.at.x, x.at.y))
                && old.key == key
            {
                return TileFill {
                    at: x.at,
                    key_a: x.key_a,
                    key,
                    fill: old.fill.clone(),
                    choices: x.choices,
                    dropped: Vec::new(),
                    bodies: old.bodies.clone(),
                };
            }
            let opened = match x.opened {
                Some(o) => o,
                None => {
                    // Its spokes' choices held but a neighbour's spoke into
                    // it changed: its window is filled again.
                    let w = tree::grown(&t, reach);
                    let window_area = within.clip(&w);
                    let idx = near(&obstacle_tiles, &obstacle_boxes, x.at, &w);
                    open_window(&window_area, &idx)
                }
            };
            TILES_FILLED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            filled.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut kept = opened.rings();
            for (s, _) in &mine {
                let r = s.rings();
                kept.bound = kept.bound.max(r.bound);
                kept.rings.extend(r.rings);
            }
            let fill = poly::boolean(
                &kept,
                FillRule::NonZero,
                &x.area.rings(),
                FillRule::NonZero,
                Op::Intersection,
            );
            TileFill {
                at: x.at,
                key_a: x.key_a,
                key,
                bodies: bodies_of(&fill),
                fill,
                choices: x.choices,
                dropped: Vec::new(),
            }
        })
        .collect();
    let mut out = Tiled {
        side,
        tiles,
        islands_removed: 0,
        uncertain: Vec::new(),
        spokes: counts,
        joins: Vec::new(),
    };
    islands_across(&mut out, ask, prev);
    (out, filled.into_inner())
}

/// Each of a tile's polygons' bodies, built with its fill.
fn bodies_of(fill: &Polygons) -> std::sync::Arc<Vec<Body>> {
    std::sync::Arc::new(
        fill.polygons
            .iter()
            .map(|p| {
                Polygons {
                    polygons: vec![p.clone()],
                    bound: fill.bound,
                }
                .body()
            })
            .collect(),
    )
}

/// Joins the tiles' pieces into regions by their contacts across seams,
/// and drops the regions no copper of the pour's net touches (unless the
/// ask keeps islands). A pair of neighbouring tiles both reused from
/// `prev` (their keys held) keeps the joins `prev` judged between them
/// (ryueda 21.D); the contact with the pour's copper is judged again.
fn islands_across(t: &mut Tiled, ask: &Ask, prev: Option<&Tiled>) {
    // Each piece, its body (carried with its tile's fill) and its box.
    let bodies: Vec<std::sync::Arc<Vec<Body>>> = t.tiles.iter().map(|x| x.bodies.clone()).collect();
    let pieces: Vec<(usize, usize, &Body, Rect)> = t
        .tiles
        .iter()
        .enumerate()
        .flat_map(|(ti, tile)| {
            let bodies = &bodies[ti];
            tile.fill
                .polygons
                .iter()
                .enumerate()
                .map(move |(i, p)| (ti, i, &bodies[i], p.bounds()))
        })
        .collect();
    // The tiles whose fills `prev` had, unchanged.
    let prev_keys: std::collections::HashMap<Point, [u8; 16]> = prev
        .map(|p| p.tiles.iter().map(|x| (x.at, x.key)).collect())
        .unwrap_or_default();
    let held: Vec<bool> = t
        .tiles
        .iter()
        .map(|x| prev_keys.get(&x.at) == Some(&x.key))
        .collect();
    let prev_joins: &[(Point, u32, Point, u32)] = prev.map(|p| &p.joins[..]).unwrap_or(&[]);
    let n = pieces.len();
    let mut root: Vec<usize> = (0..n).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    // Pieces of neighbouring tiles (the eight round each, and only those)
    // whose boxes meet, touching. The regions come out the same whatever
    // order the joins are made in: each takes its least piece as root.
    let side = t.side;
    let mut by_tile: std::collections::HashMap<(i64, i64), Vec<usize>> =
        std::collections::HashMap::new();
    for (k, p) in pieces.iter().enumerate() {
        let at = t.tiles[p.0].at;
        by_tile
            .entry((at.x.div_euclid(side), at.y.div_euclid(side)))
            .or_default()
            .push(k);
    }
    let ps = &pieces;
    let tiles = &t.tiles;
    let by = &by_tile;
    let joins: Vec<(usize, usize)> = (0..n)
        .into_par_iter()
        .flat_map_iter(|a| {
            let pa = &ps[a];
            let at = tiles[pa.0].at;
            let (ix, iy) = (at.x.div_euclid(side), at.y.div_euclid(side));
            let mut out = Vec::new();
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if (dx, dy) == (0, 0) {
                        continue;
                    }
                    for &b in by.get(&(ix + dx, iy + dy)).into_iter().flatten() {
                        let pb = &ps[b];
                        if b <= a {
                            continue;
                        }
                        let joined = if held[pa.0] && held[pb.0] {
                            prev_joins.binary_search(&join_key(tiles, pa, pb)).is_ok()
                        } else {
                            tree::meets(&tree::grown(&pa.3, 1), &pb.3)
                                && measure::touches(pa.2, pb.2) != Verdict::No
                        };
                        if joined {
                            out.push((a, b));
                        }
                    }
                }
            }
            out
        })
        .collect();
    let mut kept: Vec<(Point, u32, Point, u32)> = joins
        .iter()
        .map(|&(a, b)| join_key(tiles, &ps[a], &ps[b]))
        .collect();
    kept.sort_unstable();
    for (a, b) in joins {
        let (ra, rb) = (find(&mut root, a), find(&mut root, b));
        if ra != rb {
            root[ra.max(rb)] = ra.min(rb);
        }
    }
    // The pour's own copper by an index: each piece meets only what is
    // near it.
    let own = crate::index::Index::from_bodies(
        1,
        ask.own
            .iter()
            .enumerate()
            .map(|(k, b)| (k, 0, b.clone()))
            .collect(),
        crate::measure::BodyOptions::default(),
    );
    let contact: Vec<Verdict> = pieces
        .par_iter()
        .map(|p| {
            own.near_body(0, p.2, 0)
                .into_iter()
                .map(|x| x.verdict)
                .fold(Verdict::No, |acc, v| match (acc, v) {
                    (Verdict::Yes, _) | (_, Verdict::Yes) => Verdict::Yes,
                    (Verdict::Uncertain, _) | (_, Verdict::Uncertain) => Verdict::Uncertain,
                    _ => Verdict::No,
                })
        })
        .collect();
    let mut region: std::collections::BTreeMap<usize, Verdict> = std::collections::BTreeMap::new();
    for (k, c) in contact.iter().enumerate() {
        let r = find(&mut root, k);
        let v = region.entry(r).or_insert(Verdict::No);
        *v = match (*v, *c) {
            (Verdict::Yes, _) | (_, Verdict::Yes) => Verdict::Yes,
            (Verdict::Uncertain, _) | (_, Verdict::Uncertain) => Verdict::Uncertain,
            _ => Verdict::No,
        };
    }
    let mut removed = std::collections::BTreeSet::new();
    for k in 0..n {
        let r = find(&mut root, k);
        match region[&r] {
            Verdict::No if !ask.keep_islands => {
                removed.insert(r);
                t.tiles[pieces[k].0].dropped.push(pieces[k].1);
            }
            Verdict::Uncertain if contact[k] == Verdict::Uncertain => {
                t.uncertain.push((pieces[k].0, pieces[k].1));
            }
            _ => {}
        }
    }
    t.islands_removed = removed.len();
    t.joins = kept;
}

/// A seam join's key: (tile corner, piece, tile corner, piece), the lesser
/// corner first.
fn join_key(
    tiles: &[TileFill],
    a: &(usize, usize, &Body, Rect),
    b: &(usize, usize, &Body, Rect),
) -> (Point, u32, Point, u32) {
    let (x, y) = ((tiles[a.0].at, a.1 as u32), (tiles[b.0].at, b.1 as u32));
    let (x, y) = if x <= y { (x, y) } else { (y, x) };
    (x.0, x.1, y.0, y.1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const MM: Nm = 1_000_000;

    /// An axis-aligned rectangle as polygons.
    pub(crate) fn rect(x0: Nm, y0: Nm, x1: Nm, y1: Nm) -> Polygons {
        let ring = vec![
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ];
        poly::simplify(&Rings::new(vec![ring], 0), FillRule::NonZero)
    }

    #[test]
    fn a_thin_finger_is_a_sliver_and_a_rounded_corner_isnt() {
        const UM: Nm = 1_000;
        // A 4 mm square with a 0.1 mm × 2 mm finger off its right side.
        let square = rect(0, 0, 4 * MM, 4 * MM);
        let finger = rect(4 * MM, 2 * MM - 50 * UM, 6 * MM, 2 * MM + 50 * UM);
        let copper = union_all(&[square.clone(), finger]);
        let got = slivers(&copper, 150 * UM);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].at.x > 4 * MM && got[0].at.x < 6 * MM, "{got:?}");
        assert!((99 * UM..=100 * UM).contains(&got[0].width), "{got:?}");
        // The square alone: its corners round, nothing is a sliver.
        assert!(slivers(&square, 150 * UM).is_empty());
        // A neck between two squares is a sliver too.
        let necked = union_all(&[
            rect(0, 0, 4 * MM, 4 * MM),
            rect(4 * MM, 2 * MM - 50 * UM, 5 * MM, 2 * MM + 50 * UM),
            rect(5 * MM, 0, 9 * MM, 4 * MM),
        ]);
        assert_eq!(slivers(&necked, 150 * UM).len(), 1);
    }

    pub(crate) fn ask(area: Polygons) -> Ask {
        Ask {
            area,
            obstacles: Vec::new(),
            spoke_obstacles: Vec::new(),
            thermals: Vec::new(),
            min_width: 0,
            own: Vec::new(),
            keep_islands: true,
        }
    }

    /// A tile split far from its seam renumbers its pieces while its
    /// neighbour is reused: the seam's joins are judged again, not taken
    /// from the last fill by the old pieces' numbers (ryueda 21.D).
    #[test]
    fn a_tile_split_far_from_its_seam_joins_its_pieces_again() {
        let side = 4 * MM;
        let a = ask(rect(0, 0, 2 * side, MM));
        let first = fill_tiled(&a, side, None);
        assert_eq!(first.joins.len(), 1, "{:?}", first.joins);
        // A strip across the left tile at 1 mm, far from the seam at 4 mm.
        let mut b = a.clone();
        b.obstacles
            .push(std::sync::Arc::new(rect(MM, -MM, MM + MM / 10, 2 * MM)));
        let again = fill_tiled(&b, side, Some(&first));
        assert_eq!(again.tiles[0].fill.polygons.len(), 2);
        assert_eq!(
            again.tiles[1].key, first.tiles[1].key,
            "the right tile is reused"
        );
        assert_eq!(again, fill_tiled(&b, side, None));
        assert_eq!(
            again.joins[0].1, 1,
            "the right piece of the split tile meets the seam"
        );
    }

    /// A tile's grown obstacle asked for again while it is being grown:
    /// the growing thread, waiting on the parallel boolean inside, steals
    /// another tile's job that needs the same obstacle. Behind a blocking
    /// `OnceLock::get_or_init` the thread waited on itself (7.G: the buck's
    /// daemon hung under load). It must finish, with the value grown.
    #[test]
    fn a_grown_obstacle_asked_for_while_growing_never_deadlocks() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let cell = std::sync::OnceLock::new();
            let got = grown_once(&cell, || {
                let inner = grown_once(&cell, || rect(0, 0, MM, MM)).clone();
                assert_eq!(inner, rect(0, 0, MM, MM));
                rect(0, 0, MM, MM)
            })
            .clone();
            tx.send(got).unwrap();
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the cell asked for from its own init: a deadlock");
        assert_eq!(got, rect(0, 0, MM, MM));
    }

    #[test]
    fn the_area_less_its_obstacles() {
        let mut a = ask(rect(0, 0, 10 * MM, 10 * MM));
        a.obstacles
            .push(rect(4 * MM, 4 * MM, 6 * MM, 6 * MM).into());
        a.obstacles
            .push(rect(5 * MM, 5 * MM, 7 * MM, 7 * MM).into());
        let f = fill(&a);
        assert_eq!(f.polygons.polygons.len(), 1);
        assert_eq!(
            f.polygons.polygons[0].holes.len(),
            1,
            "two obstacles, one hole"
        );
        // 100 mm² less the two 4 mm² squares overlapping by 1 mm².
        assert_eq!(
            f.polygons.area2(),
            2 * (100 - 7) * i128::from(MM) * i128::from(MM)
        );
        assert!(fill(&ask(Polygons::default())).polygons.is_empty());
    }
    /// ryueda 16.C: a pad in an open fill keeps the spokes it is allowed,
    /// opposite ones first, tiled or not; at 45° each spoke reaches past
    /// the pad's corner grown by the gap.
    #[test]
    fn spokes_by_count_and_angle() {
        let pad = |spokes: u8, angle_mdeg: i64| ThermalPad {
            at: Point::new(0, 0),
            rotation_mdeg: 0,
            half: [MM / 2, 3 * MM / 10],
            gap: MM / 4,
            spoke: MM / 5,
            spokes,
            angle_mdeg,
        };
        let body = rect(-MM / 2, -3 * MM / 10, MM / 2, 3 * MM / 10);
        for (n, angle) in [(4, 0), (3, 0), (2, 0), (4, 45_000), (2, 45_000)] {
            let mut a = ask(rect(-5 * MM, -5 * MM, 5 * MM, 5 * MM));
            a.obstacles.push(poly::grow(&body, MM / 4, &opts()).into());
            a.thermals.push(pad(n, angle));
            a.min_width = MM / 10;
            assert_eq!(fill(&a).spokes, [n], "{n} at {angle}");
            assert_eq!(
                fill_tiled(&a, 2 * MM, None).spokes,
                [n],
                "tiled, {n} at {angle}"
            );
        }
        // Two spokes are opposite: along the pad's x axis, both ways.
        assert_eq!(limit(0b1111, 2), 0b0101);
        assert_eq!(limit(0b1111, 3), 0b0111);
        assert_eq!(limit(0b1110, 2), 0b0110);
        // A side's short spoke stands for it where its long one is blocked.
        assert_eq!(limit(0b1110_0001, 2), 0b0100_0001);
        let d = spokes(&pad(4, 45_000), MM / 10);
        let corner = ryu_board::geom::ceil_sqrt(
            i128::from(MM / 2) * i128::from(MM / 2)
                + i128::from(3 * MM / 10) * i128::from(3 * MM / 10),
        );
        let b = d[0].bounds().unwrap();
        let far = i128::from(b.max.x).pow(2) + i128::from(b.max.y).pow(2);
        assert!(far > (corner + i128::from(MM / 4)).pow(2), "{b:?}");
        // At 0°, spoke 0 runs along +x past the half width and gap.
        let s0 = spokes(&pad(4, 0), MM / 10)[0].bounds().unwrap();
        assert!(s0.max.x > MM / 2 + MM / 4, "{s0:?}");
    }

    /// ryueda 16.C: two plates joined by a 0.3 mm bridge have one neck at
    /// the bridge, 0.3 mm wide; under 0.2 mm least there is none, and a
    /// plain plate has none.
    #[test]
    fn a_bridge_is_a_neck() {
        let plate = union_all(&[
            rect(-5 * MM, -2 * MM, -MM / 2, 2 * MM),
            rect(MM / 2, -2 * MM, 5 * MM, 2 * MM),
            rect(-MM / 2 - 1, -150_000, MM / 2 + 1, 150_000),
        ]);
        let n = necks(&plate, MM / 2);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(
            n[0].at.x.abs() <= MM / 2 && n[0].at.y.abs() <= 150_000,
            "{n:?}"
        );
        assert!((n[0].width - 300_000).abs() <= 2_000, "{n:?}");
        assert!(necks(&plate, MM / 5).is_empty());
        assert!(necks(&rect(0, 0, 4 * MM, 4 * MM), MM).is_empty());
    }

    /// The kept copper beside a lost piece says whether they touch as the
    /// whole of it does (ryueda 16.H): seeded plates cut by slots and
    /// discs, whose lost pieces touch none, one or several kept ones.
    #[test]
    fn beside_a_piece_is_as_the_whole_plane() {
        let mut x = 7u64;
        let mut next = |n: i64| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((x >> 33) as i64).rem_euclid(n)
        };
        let o = opts();
        let (mut yes, mut no) = (0, 0);
        for _ in 0..24 {
            let cuts: Vec<Polygons> = (0..14)
                .map(|_| {
                    let (cx, cy) = (next(10 * MM), next(6 * MM));
                    let (w, h) = (MM / 10 + next(2 * MM), MM / 10 + next(MM));
                    let r = rect(cx, cy, cx + w, cy + h);
                    if next(2) == 0 {
                        r
                    } else {
                        poly::grow(&r, MM / 5, &o)
                    }
                })
                .collect();
            let plate = poly::difference(&rect(0, 0, 10 * MM, 6 * MM), &union_all(&cuts));
            let opened = poly::open(&plate, MM / 4, &o);
            let lost = poly::difference(&plate, &opened);
            let touch = opened.bound + lost.bound + 2;
            for p in &lost.polygons {
                let piece = Polygons {
                    polygons: vec![p.clone()],
                    bound: lost.bound,
                };
                let near = poly::grow(&piece, touch, &o);
                let nb = near.bounds().unwrap();
                for k in &opened.polygons {
                    let k = Polygons {
                        polygons: vec![k.clone()],
                        bound: opened.bound,
                    };
                    let whole = !poly::intersection(&near, &k).is_empty();
                    assert_eq!(touches(&near.rings(), &nb, &k.rings()), whole, "{nb:?}");
                    if whole { yes += 1 } else { no += 1 }
                }
            }
        }
        assert!(yes > 50 && no > 50, "{yes} touch, {no} don't");
    }

    #[test]
    fn necks_under_the_least_width_go() {
        // Two 4 mm squares joined by a 0.1 mm neck.
        let area = union_all(&[
            rect(0, 0, 4 * MM, 4 * MM),
            rect(6 * MM, 0, 10 * MM, 4 * MM),
            rect(4 * MM - 1, 2 * MM - MM / 20, 6 * MM + 1, 2 * MM + MM / 20),
        ]);
        let mut a = ask(area);
        a.min_width = MM / 5;
        assert_eq!(fill(&a).polygons.polygons.len(), 2, "the neck is gone");
        a.min_width = MM / 20;
        assert_eq!(
            fill(&a).polygons.polygons.len(),
            1,
            "a wide enough neck stays"
        );
    }
    fn thermal(at: Point) -> ThermalPad {
        ThermalPad {
            at,
            rotation_mdeg: 0,
            half: [MM / 2, MM / 2],
            gap: MM / 2,
            spoke: MM / 4,
            spokes: 4,
            angle_mdeg: 0,
        }
    }

    #[test]
    fn a_thermal_pad_gets_four_spokes_and_loses_one_per_blocked_side() {
        let pad = rect(9 * MM / 2, 9 * MM / 2, 11 * MM / 2, 11 * MM / 2);
        let mut a = ask(rect(0, 0, 10 * MM, 10 * MM));
        // The pad's own gap: the pad grown by 0.5 mm.
        a.obstacles.push(poly::grow(&pad, MM / 2, &opts()).into());
        a.thermals.push(thermal(Point::new(5 * MM, 5 * MM)));
        a.min_width = MM / 5;
        let f = fill(&a);
        assert_eq!(f.spokes, [4]);
        assert_eq!(f.polygons.polygons.len(), 1);
        assert!(
            f.polygons
                .contains(Point::new(5 * MM, 5 * MM + 3 * MM / 4))
                .is_yes(),
            "the up spoke crosses the gap"
        );
        // Another net's copper to the right, in the spoke's way.
        let other = rect(6 * MM + MM / 10, 4 * MM, 7 * MM, 6 * MM);
        a.obstacles.push(other.clone().into());
        a.spoke_obstacles.push(other.into());
        assert_eq!(fill(&a).spokes, [3]);
    }
    #[test]
    fn a_spoke_blocked_past_the_gap_falls_back_to_a_short_one() {
        // osm-l-bmc-som's C186.1 (#1385): another net's copper 0.21 mm past
        // the pad's gap, inside the long spoke's reach (0.25 mm past it) but
        // beyond a short one's (the least width, 0.2 mm): KiCad's spoke ends
        // at the fill, so the pad keeps that side's spoke.
        let pad = rect(9 * MM / 2, 9 * MM / 2, 11 * MM / 2, 11 * MM / 2);
        let mut a = ask(rect(0, 0, 10 * MM, 10 * MM));
        a.obstacles.push(poly::grow(&pad, MM / 2, &opts()).into());
        a.thermals.push(thermal(Point::new(5 * MM, 5 * MM)));
        a.min_width = MM / 5;
        // The gap ends at x = 6 mm; the other net's copper from 6.21 mm.
        let other = rect(6 * MM + 21 * MM / 100, 4 * MM, 7 * MM, 6 * MM);
        a.obstacles.push(other.clone().into());
        a.spoke_obstacles.push(other.into());
        let f = fill(&a);
        assert_eq!(f.spokes, [4], "the right side's short spoke");
        assert!(
            f.polygons
                .contains(Point::new(6 * MM - MM / 10, 5 * MM))
                .is_yes(),
            "copper across the gap to the right"
        );
        // The tiled fill chooses the same.
        let t = fill_tiled(&a, 2 * MM, None);
        assert_eq!(t.spokes, [4]);
    }

    #[test]
    fn spokes_stop_at_the_area() {
        // A pad 1.2 mm from the area's left edge: its left spoke, 1.25 mm
        // long, would reach past it.
        let at = Point::new(6 * MM / 5, 5 * MM);
        let pad = rect(at.x - MM / 2, at.y - MM / 2, at.x + MM / 2, at.y + MM / 2);
        let mut a = ask(rect(0, 0, 10 * MM, 10 * MM));
        a.obstacles.push(poly::grow(&pad, MM / 2, &opts()).into());
        a.thermals.push(thermal(at));
        let f = fill(&a);
        assert_eq!(f.spokes, [4]);
        assert!(outside(&f.polygons, &a.area).is_empty());
    }

    /// The fuzzer's `copper` find: a spoke to a pad outside a triangle
    /// crosses its sloped edge off the grid, and the difference with the
    /// area keeps a sliver a nanometre wide, nothing wider.
    #[test]
    fn a_spoke_across_a_sloped_edge_stays_within_a_nanometre() {
        let s = 100_000;
        let a = Rings::new(
            vec![vec![
                Point::new(39 * s, s),
                Point::new(61 * s, 63 * s),
                Point::new(2 * s, 63 * s),
            ]],
            0,
        );
        let area = poly::simplify(&a, FillRule::NonZero);
        let mut x = ask(area.clone());
        x.thermals = vec![ThermalPad {
            at: Point::new(s, 61 * s),
            rotation_mdeg: 255 * 1_411,
            half: [s, 2 * s],
            gap: s,
            spoke: s,
            spokes: 4,
            angle_mdeg: 0,
        }];
        x.min_width = s;
        x.own = vec![area.body()];
        let f = fill(&x);
        assert!(!poly::difference(&f.polygons, &area).is_empty());
        assert!(outside(&f.polygons, &area).is_empty());
    }
    /// The fuzz nightly's #1124 (`copper`, run 46102497959, input
    /// `f5 50 50 50 8e 8e 11 8e`): a thermal pad on a triangle's corner,
    /// its spokes turned off the axes. The bare difference with the area
    /// keeps two slivers a nanometre wide along the sloped edges, which
    /// the fuzz target read as fill outside its area before #1131 judged
    /// through [`outside`]; nothing wider is outside.
    #[test]
    fn a_pad_on_a_corner_leaves_nothing_outside_its_area() {
        let s = 100_000;
        let a = Rings::new(
            vec![vec![
                Point::new(16 * s, 16 * s),
                Point::new(16 * s, 14 * s),
                Point::new(14 * s, 17 * s),
            ]],
            0,
        );
        let area = poly::simplify(&a, FillRule::NonZero);
        let mut x = ask(area.clone());
        x.thermals = vec![ThermalPad {
            at: Point::new(16 * s, 16 * s),
            rotation_mdeg: 142 * 1_411,
            half: [s, 2 * s],
            gap: s,
            spoke: s,
            spokes: 4,
            angle_mdeg: 0,
        }];
        x.min_width = s;
        x.own = vec![area.body()];
        let f = fill(&x);
        assert!(poly::faults(&f.polygons).is_empty());
        assert!(!poly::difference(&f.polygons, &area).is_empty());
        assert!(outside(&f.polygons, &area).is_empty());
    }
    #[test]
    fn islands_without_own_copper_go_unless_kept() {
        let area = union_all(&[rect(0, 0, 4 * MM, 4 * MM), rect(6 * MM, 0, 10 * MM, 4 * MM)]);
        let mut a = ask(area);
        a.keep_islands = false;
        // A via of the pour's net on the left square only.
        a.own.push(Body::of_shape(
            &ryu_board::shape::Shape::regions(
                ryu_board::model::Polarity::Positive,
                [ryu_board::geom::Region::solid(
                    ryu_board::shape::circle(Point::new(2 * MM, 2 * MM), MM / 4).unwrap(),
                )],
            ),
            &crate::measure::BodyOptions::default(),
        ));
        let f = fill(&a);
        assert_eq!((f.polygons.polygons.len(), f.islands_removed), (1, 1));
        assert!(f.polygons.contains(Point::new(MM, MM)).is_yes());
        a.keep_islands = true;
        assert_eq!(fill(&a).polygons.polygons.len(), 2);
        a.own.clear();
        a.keep_islands = false;
        assert!(fill(&a).polygons.is_empty(), "no own copper: nothing kept");
    }
}
