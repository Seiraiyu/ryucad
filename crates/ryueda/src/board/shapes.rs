//! Every shape of a board, built once per revision in parallel (one task
//! per placement), the same bits on any thread count: each placement's
//! pads (copper per side, mask, paste, drills), graphics and text on
//! their layers, and the outline as a region and its boundary.

use super::file::{Board, CopperLayer};
use super::load::BoardFiles;
use super::occ::{self, Occ};
use super::{graphic, opening, pad, preset, text};
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::footprint::{Field, Footprint, Shape as Drawn};
use crate::pmap::PMap;
use crate::project::Project;
use rayon::prelude::*;
use ryu_board::geom::{Mdeg, Place, Point, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::layout::HoleShape;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// One group of a part's pads that its jumper or declared net tie joins
/// (ryueda 16.E): copper of the part's own joining these pads is the tie,
/// not a short, while the jumper is bridged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TieInfo {
    /// The placement's occurrence (`s1/u1`).
    pub occurrence: String,
    /// `<board>:<label>`.
    pub owner: String,
    pub state: crate::libcomp::JumperState,
    /// Each pad of the group: its name in the footprint, its number and
    /// its net.
    pub pads: Vec<(String, Option<String>, Option<String>)>,
}

impl TieInfo {
    /// The group's pad numbers, sorted, each once.
    pub fn numbers(&self) -> Vec<String> {
        let mut v: Vec<String> = self.pads.iter().filter_map(|p| p.1.clone()).collect();
        v.sort();
        v.dedup();
        v
    }
}

/// One pad as an agent routes by it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadInfo {
    /// `<board>:<refdes>/<number>` (see the plan's decisions).
    pub reference: String,
    pub occurrence: String,
    pub number: Option<String>,
    /// Its name in the footprint, as its reference ends (`1`, `1@p3`,
    /// `@p3`).
    pub pad: String,
    pub at: Point,
    pub rotation_mdeg: i64,
    pub size: [i64; 2],
    pub top: bool,
    pub bottom: bool,
    /// On every inner layer.
    pub inner: bool,
    pub net: Option<String>,
    pub copper: Arc<Shape>,
    /// Its solder mask openings on the top and bottom, placed.
    pub mask: [Option<Arc<Shape>>; 2],
    /// What its openings changed by, and what said so (ryueda 16.B).
    pub openings: PadOpenings,
    /// The footprint pad's own pour connection, when it sets one.
    pub connect: Option<crate::footprint::ZoneConnect>,
    /// The footprint pad's own thermal: (gap, spoke).
    pub thermal: Option<(i64, i64)>,
    /// Its copper per copper layer, by index: `None` where it has none
    /// (not on that side, or unused copper left out), placed.
    pub layers: Vec<Option<Arc<Shape>>>,
    pub unused: crate::footprint::Unused,
    /// `<occurrence>#<group>` for a pad in its footprint's jumper group
    /// (ryueda 22.C): joined inside the part.
    pub joined: Option<String>,
    /// The board hole whose ring this is, for a plated hole of no part
    /// (#1383): its reference and occurrence are the hole's own
    /// (`<board>:hole/<id>`), its pad name empty.
    pub hole: Option<crate::id::Id>,
    /// Why its footprint makes it a test point (ryueda 16.G): `footprint`
    /// (the footprint's `testpoint` flag) or `pad` (its own property);
    /// `None` otherwise. Its part's category and `testpoint_pads` are the
    /// rules' to add ([`super::rules::Rules::testpoint_of_pad`]).
    pub testpoint: Option<&'static str>,
}

/// A pad's openings as built (ryueda 16.B): each side's change and source
/// (board sides: 0 top, 1 bottom), `None` where it has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PadOpenings {
    pub mask: [Option<super::opening::Change>; 2],
    pub paste: [Option<super::opening::Change>; 2],
    /// Its footprint says it must never take paste.
    pub paste_forbidden: bool,
}

/// A drilled hole and what owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoleInfo {
    pub owner: String,
    pub shape: HoleShape,
    pub plated: bool,
    pub of: HoleOf,
    /// The copper layers it passes through, by index: the whole board
    /// but for a blind or buried via's.
    pub span: (usize, usize),
    /// The layers a back-drill strips its plating from, and the
    /// back-drill's diameter (ryueda 16.F).
    pub backdrilled: Option<((usize, usize), i64)>,
}

/// What a drill belongs to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HoleOf {
    Pad { occ: String, pad: String },
    Via(crate::id::Id),
    Hole(crate::id::Id),
}

/// A placement's courtyard, placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourtyardInfo {
    /// `<board>:<refdes>`.
    pub owner: String,
    pub occurrence: String,
    pub shape: Shape,
    /// Its graphics didn't close: this is their box.
    pub open: bool,
    /// The part is on the bottom.
    pub bottom: bool,
    /// Its box in the footprint's own frame, its corners placed on the
    /// board (ryueda 16.E): the frame a part's facing is judged in.
    pub frame: Vec<Point>,
    /// The heights its body spans above its side, `[standoff, height]`,
    /// when its footprint states a height (ryueda 16.E).
    pub span: Option<(i64, i64)>,
}

/// A designator as drawn (#1095): whose, on which layer, its strokes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignatorInfo {
    /// `<board>:<refdes>`, the placement's owner.
    pub owner: String,
    pub refdes: String,
    /// The silk layer it's drawn on, sided (`silk.top`, `silk.bottom`).
    pub layer: String,
    /// Its strokes, placed.
    pub shape: Shape,
    /// The occurrence it belongs to (`s1/u1`).
    pub occurrence: String,
    /// Its angle as read from its own side, millidegrees in [0, 360°).
    pub reading_mdeg: i64,
    /// Its field's rotation in the part's frame (`--ref-rotation`).
    pub field_mdeg: i64,
    /// Its field's offset from the part, in the part's frame
    /// (`--ref-at`), nanometres.
    pub field_at: [i64; 2],
    /// Its character width and height, and stroke.
    pub width_nm: i64,
    pub height_nm: i64,
    pub stroke_nm: i64,
    /// On the bottom side.
    pub bottom: bool,
    /// Its part's place: where `--ref-at` is measured from (#1488's
    /// frame), so a site can be drawn again from the part's frame.
    pub part_at: [i64; 2],
    pub part_mdeg: i64,
}

/// A designator's angle as read from its own side (ryueda 16.B): `Place`
/// mirrors before it turns, and the bottom is read from below, so a
/// bottom part's turn counts against its field's.
pub fn reading(field_mdeg: i64, part_mdeg: i64, bottom: bool) -> i64 {
    let t = if bottom {
        field_mdeg - part_mdeg
    } else {
        field_mdeg + part_mdeg
    };
    t.rem_euclid(360_000)
}

/// The turn a part's text is drawn with, in its footprint's frame: its own,
/// and half a turn more where its layer keeps it upright (#2415).
fn drawn_turn(layer: &str, own_mdeg: i64, mirrored: bool, place: &Place) -> i64 {
    let bottom = place.mirror;
    let read = reading(own_mdeg, i64::from(place.rot.get()), bottom);
    // A text drawn backwards is read from the other side.
    let read = if mirrored { -read } else { read };
    own_mdeg + text::upright(layer, read)
}

/// A room as drawn (ryueda 16.E).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomInfo {
    /// `<board>:room/<id>`.
    pub reference: String,
    pub id: String,
    pub shape: Shape,
    /// The sides it holds; empty is both.
    pub sides: Vec<super::file::PlacementSide>,
    pub strict: bool,
    pub parts: crate::query::Query,
}

/// A keepout as placed: the board's own, or a part's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepoutInfo {
    /// `<board>:keepout/<id>`, or `<board>:<label>#keepout/<id>`.
    pub reference: String,
    /// The part whose footprint holds it (its occurrence): its own pads
    /// and drills are exempt.
    pub part: Option<String>,
    /// Copper layers it covers, by index, sorted.
    pub layers: Vec<usize>,
    pub keeps: Vec<crate::footprint::Keep>,
    pub shape: Shape,
    /// A height keepout's height and side (ryueda 9.C).
    pub max_height_nm: Option<i64>,
    pub side: Option<super::keepout::Side>,
}

/// A graphic on a copper layer: a footprint's, placed (#1381: logos,
/// antennas, net-tie copper), or a board drawing (ryueda 25.B, #2053). It
/// claims no net: it joins whatever copper it touches, is written as
/// `NonConductor` copper, and DRC holds it clear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopperGraphicInfo {
    /// `<board>:<refdes>#graphic/<id>`, or `<board>:drawing/<id>`.
    pub reference: String,
    pub of: GraphicOf,
    /// The copper layer, by index.
    pub layer: usize,
    pub shape: Shape,
}

/// Whose copper graphic it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphicOf {
    Part {
        /// The placement's occurrence (`s1/u1`).
        occurrence: String,
        /// The placement's designator (its label), Gerber's `.C`.
        refdes: String,
        /// The graphic's ID in its footprint.
        graphic: String,
    },
    /// A board drawing's, by its ID.
    Drawing(crate::id::Id),
}

impl CopperGraphicInfo {
    /// The part whose footprint holds it; `None` for a board drawing.
    pub fn occurrence(&self) -> Option<&str> {
        match &self.of {
            GraphicOf::Part { occurrence, .. } => Some(occurrence),
            GraphicOf::Drawing(_) => None,
        }
    }

    /// What the rules know it by, as DRC's `subject_of` does (#2707): its
    /// part's reference, whose rooms are its own, or its drawing's.
    pub fn owner(&self) -> &str {
        match &self.of {
            GraphicOf::Part { .. } => {
                (self.reference.split_once('#')).map_or(&*self.reference, |(part, _)| part)
            }
            GraphicOf::Drawing(_) => &self.reference,
        }
    }
}

/// A track as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    pub id: crate::id::Id,
    pub net: String,
    pub layer: super::file::CopperLayer,
    pub width_nm: i64,
    pub shape: Arc<Shape>,
    /// Its shape's length ([`TrackInfo::length`]), its bits.
    length: u64,
    /// Its two ends and how far a stub from one can run
    /// ([`TrackInfo::ends`]).
    ends: Option<([Point; 2], i64)>,
    /// Never moved by a shove (ryueda 8.B reads it).
    pub locked: bool,
}

impl TrackInfo {
    pub fn new(
        id: crate::id::Id,
        net: String,
        layer: super::file::CopperLayer,
        width_nm: i64,
        shape: Arc<Shape>,
        locked: bool,
    ) -> TrackInfo {
        let mut t = TrackInfo {
            id,
            net,
            layer,
            width_nm,
            shape,
            length: 0,
            ends: None,
            locked,
        };
        t.length = t.measured().to_bits();
        t.ends = super::ends::ends_of(&t);
        t
    }

    fn measured(&self) -> f64 {
        ryu_route::length::edges_f(&super::pairs::edges(self))
    }

    /// Its centre line's length, nanometres, unrounded: measured once, when
    /// it was drawn. Whole-board rules read every track's on every write.
    pub fn length(&self) -> f64 {
        debug_assert_eq!(self.length, self.measured().to_bits(), "a shape changed");
        f64::from_bits(self.length)
    }
}

impl TrackInfo {
    /// Its first and last points and its edges' lengths together, each to
    /// the nanometre; `None` where it has no edge, or its ends meet.
    /// Kept as [`TrackInfo::length`] is: the antennae rule asks every
    /// track's on every write (#2192).
    pub(crate) fn ends(&self) -> Option<([Point; 2], i64)> {
        debug_assert_eq!(self.ends, super::ends::ends_of(self), "a shape changed");
        self.ends
    }
}

impl ViaInfo {
    /// Its copper on layer `l` of `n`, if it has copper there.
    pub fn copper_on(&self, l: usize, _n: usize) -> Option<&Shape> {
        (self.from <= l && l <= self.to)
            .then(|| self.layers.get(l - self.from))
            .flatten()
            .and_then(Option::as_ref)
            .map(|v| &**v)
    }

    /// Its diameter on layer `l` of its span (its own off the span).
    pub fn diameter_on(&self, l: usize) -> i64 {
        l.checked_sub(self.from)
            .and_then(|k| self.diameters.get(k))
            .copied()
            .unwrap_or(self.diameter_nm)
    }

    /// Its smallest diameter on a layer with copper (DRC's ring and
    /// minimum judge this one).
    pub fn smallest_flashed(&self) -> Option<i64> {
        (self.from..=self.to)
            .filter(|l| self.copper_on(*l, 0).is_some())
            .map(|l| self.diameter_on(l))
            .min()
    }
}

/// A via as drawn: a disc on every copper layer of its span and a plated
/// drill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViaInfo {
    pub id: crate::id::Id,
    /// Its span's first and last copper layers, by index.
    pub from: usize,
    pub to: usize,
    pub net: String,
    pub at: Point,
    pub drill_nm: i64,
    pub diameter_nm: i64,
    pub shape: Arc<Shape>,
    /// Never moved by a shove (ryueda 8.B reads it).
    pub locked: bool,
    /// Its copper per layer of its span, by index from `from`: `None`
    /// where unused copper was left out (`flashed`), else its disc there.
    pub layers: Vec<Option<Arc<Shape>>>,
    /// Its diameter per layer of its span, by index from `from`.
    pub diameters: Vec<i64>,
    pub unused: crate::footprint::Unused,
    /// How it is covered (ryueda 16.B); `tented` without rules.
    pub mask: super::rules::ViaMask,
}

impl ViaInfo {
    /// Its diameter on board copper layer `l` (its own where it has one).
    pub fn diameter_on_board(&self, l: usize) -> i64 {
        l.checked_sub(self.from)
            .and_then(|k| self.diameters.get(k).copied())
            .unwrap_or(self.diameter_nm)
    }
}

/// A track's copper: its edges (a polyline's, repeated points skipped, or
/// a path's lines and arcs) drawn with a round pen of its width; `None`
/// when the file can't give edges, which the loader faults.
pub fn track_shape(t: &super::file::Track) -> Option<Shape> {
    let path = t.edges().ok()?;
    Some(Shape {
        parts: vec![Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(ryu_board::geom::Stroke {
                path,
                pen: ryu_board::geom::Pen::Round(t.width_nm),
            }),
        }],
        ..Shape::default()
    })
}

/// A disc of diameter `d` at `at`; empty when `d` isn't positive.
pub fn disc(at: Point, d: i64) -> Shape {
    ryu_board::shape::circle(at, ryu_board::geom::half(d))
        .map(|c| Shape::regions(Polarity::Positive, [Region::solid(c)]))
        .unwrap_or_default()
}

/// Copper of a net on a layer that a via's or pad's copper may meet: a
/// track or arc (ryueda 22.B).
pub struct Reach {
    pub layer: usize,
    pub net: String,
    pub shape: Arc<Shape>,
    /// The shape's box, grown by [`REACH_MARGIN_NM`]: copper outside it
    /// is never measured.
    bounds: Option<ryu_board::geom::Rect>,
}

/// What a reach's box is grown by: more than any curve's approximation in
/// a body, so the box only ever spares measuring copper that can't touch.
const REACH_MARGIN_NM: i64 = 10_000;

impl Reach {
    pub fn new(layer: usize, net: String, shape: Arc<Shape>) -> Reach {
        let bounds = shape.bounds().map(|r| ryu_board::geom::Rect {
            min: r.min.offset(-REACH_MARGIN_NM, -REACH_MARGIN_NM),
            max: r.max.offset(REACH_MARGIN_NM, REACH_MARGIN_NM),
        });
        Reach {
            layer,
            net,
            shape,
            bounds,
        }
    }

    /// Whether its box meets `b`, closed: touching counts.
    fn may_meet(&self, b: &ryu_board::geom::Rect) -> bool {
        self.bounds.is_some_and(|r| {
            r.min.x <= b.max.x && b.min.x <= r.max.x && r.min.y <= b.max.y && b.min.y <= r.max.y
        })
    }
}

/// Whether a via's or through pad's copper is on layer `l` (design 1380,
/// #1402): always with `keep`; else when a track or arc of its net on `l`
/// touches `copper` (its copper there at full size), or a pour of its net
/// on `l` covers `at` by its outline before its fill (so flashing and
/// filling never wait on each other), or, with `remove_keep_ends`, `l` is
/// its span's first or last layer. An uncertain verdict keeps the copper:
/// copper left on is never an open. Shapes, DRC, the router, renders and
/// every writer read its answer through [`BoardShapes`]; nothing judges it
/// again.
#[allow(clippy::too_many_arguments)]
pub fn flashed(
    unused: crate::footprint::Unused,
    l: usize,
    span: (usize, usize),
    copper: &Shape,
    net: Option<&str>,
    reach: &[Reach],
    pours: &[(usize, String, ryu_copper::poly::Polygons)],
    at: Point,
) -> bool {
    use crate::footprint::Unused;
    use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
    match unused {
        Unused::Keep => return true,
        Unused::RemoveKeepEnds if l == span.0 || l == span.1 => return true,
        _ => {}
    }
    let Some(net) = net else {
        return false;
    };
    if pours
        .iter()
        .any(|(pl, pn, poly)| *pl == l && pn == net && poly.contains(at) != Verdict::No)
    {
        return true;
    }
    let Some(bounds) = copper.bounds() else {
        return false;
    };
    let opts = BodyOptions::default();
    // Only copper whose box meets the via's or pad's is measured, and the
    // own body built only if some does: a board's every track isn't made
    // a body for every via.
    let mut own = None;
    reach
        .iter()
        .filter(|r| r.layer == l && r.net == net && r.may_meet(&bounds))
        .any(|r| {
            let own = own.get_or_insert_with(|| Body::of_shape(copper, &opts));
            measure::touches(own, &Body::of_shape(&r.shape, &opts)) != Verdict::No
        })
}

/// Whether copper of `net` meets a disc of diameter `d` at `at` on layer
/// `l` (ryueda 16.F's back-drill refusal), as [`flashed`] judges it for
/// unused copper: a track or arc of the net on `l` touching it, or a
/// pour of the net on `l` covering `at` by its outline.
pub fn net_meets(
    s: &BoardShapes,
    pours: &[(usize, String, ryu_copper::poly::Polygons)],
    net: &str,
    at: Point,
    d: i64,
    l: usize,
) -> bool {
    let n = s.n();
    // ryueda 16.F's via stubs: a pad of the net on `l` meeting it too
    // (a via in a pad).
    let reach: Vec<Reach> = s
        .tracks
        .iter()
        .filter(|t| t.net == net && t.layer.index(n) == Some(l))
        .map(|t| Reach::new(l, t.net.clone(), t.shape.clone()))
        .chain(
            s.pads
                .iter()
                .filter(|p| p.net.as_deref() == Some(net) && p.on(l, n))
                .map(|p| Reach::new(l, net.to_owned(), p.copper.clone())),
        )
        .collect();
    flashed(
        crate::footprint::Unused::Remove,
        l,
        (0, n - 1),
        &disc(at, d),
        Some(net),
        &reach,
        pours,
        at,
    )
}

/// The board's pours' outlines by layer and net, before their fill, as
/// unused-copper flashing reads them (ryueda 16.F).
pub fn pour_outlines(
    s: &BoardShapes,
    b: &BoardFiles,
) -> Vec<(usize, String, ryu_copper::poly::Polygons)> {
    let n = s.n();
    let outline = super::pour::flat(&s.outline);
    b.pours
        .values()
        .filter(|x| fine(&x.faults))
        .filter_map(|x| x.item.as_ref().ok())
        .filter_map(|p| {
            Some((
                p.layer.index(n)?,
                p.net.clone(),
                super::pour::boundary(p, &outline),
            ))
        })
        .collect()
}

/// A layer's entry: the layer, its owner and the shape drawn.
pub type LayerEntry = (String, String, Arc<Shape>);

/// A board hole's drill, through every layer.
fn hole_info(board: &str, hid: &crate::id::Id, h: &super::file::Hole, n: usize) -> HoleInfo {
    HoleInfo {
        backdrilled: None,
        owner: format!("{board}:hole/{hid}"),
        shape: HoleShape::Round {
            at: Point::new(h.at[0], h.at[1]),
            d: h.drill_nm,
        },
        plated: h.plated,
        of: HoleOf::Hole(hid.clone()),
        span: (0, n - 1),
    }
}

/// A board hole as drawn (#1383): its drill and, when plated with a
/// ring, the ring as a pad of no part on every copper layer, its mask
/// opening the ring grown by `mask` on both sides (none when tented,
/// ryueda 25.B, or when the rules take it away), and the layers'
/// entries that draw them (owner `<board>:hole/<id>`).
pub fn board_hole(
    board: &str,
    hid: &crate::id::Id,
    h: &super::file::Hole,
    mask: Option<&super::opening::Change>,
    n: usize,
) -> (HoleInfo, Option<PadInfo>, Vec<LayerEntry>) {
    let at = Point::new(h.at[0], h.at[1]);
    let hole = hole_info(board, hid, h, n);
    let owner = hole.owner.clone();
    let Some(d) = h.pad_nm.filter(|_| h.plated) else {
        return (hole, None, Vec::new());
    };
    // Shrunk to nothing, it opens nothing.
    let change = mask
        .filter(|c| !h.tented && d + 2 * c.change_nm > 0)
        .cloned();
    let copper = Arc::new(disc(at, d));
    let mask = change
        .as_ref()
        .map(|c| Arc::new(disc(at, d + 2 * c.change_nm)));
    let mut layers: Vec<LayerEntry> = super::stackup::names(n)
        .into_iter()
        .map(|l| (l, owner.clone(), copper.clone()))
        .collect();
    for side in ["mask.top", "mask.bottom"] {
        layers.extend(
            mask.iter()
                .map(|m| (side.to_owned(), owner.clone(), m.clone())),
        );
    }
    let per_layer = vec![Some(copper.clone()); n];
    let pad = PadInfo {
        reference: owner.clone(),
        occurrence: owner,
        number: None,
        pad: String::new(),
        at,
        rotation_mdeg: 0,
        size: [d, d],
        top: true,
        bottom: true,
        inner: true,
        net: h.net.clone(),
        copper,
        mask: [mask.clone(), mask],
        openings: PadOpenings {
            mask: [change.clone(), change],
            ..PadOpenings::default()
        },
        connect: None,
        thermal: None,
        joined: None,
        hole: Some(hid.clone()),
        layers: per_layer,
        unused: h.unused,
        testpoint: None,
    };
    (hole, Some(pad), layers)
}

/// Everything a board draws.
#[derive(Clone, Debug, Default)]
pub struct BoardShapes {
    /// By layer (`copper.top`, `mask.top`, `paste.top`, `silk.top`,
    /// `fab.top`, `courtyard.top`, the same `.bottom`, and the
    /// footprints' other layers by their names), each with its owner.
    pub layers: BTreeMap<String, Vec<(String, Arc<Shape>)>>,
    pub holes: Vec<HoleInfo>,
    pub pads: Vec<PadInfo>,
    pub tracks: Vec<TrackInfo>,
    pub vias: Vec<ViaInfo>,
    pub courtyards: Vec<CourtyardInfo>,
    /// The parts' designators as drawn, shown ones only (#1095).
    pub designators: Vec<DesignatorInfo>,
    /// The board's keepouts and its parts' (ryueda 7.C).
    pub keepouts: Vec<KeepoutInfo>,
    /// The board's rooms (ryueda 16.E).
    pub rooms: Vec<RoomInfo>,
    /// Its parts' graphics on copper (#1381).
    pub copper_graphics: Vec<CopperGraphicInfo>,
    /// Its jumpers' and net ties' pad groups (ryueda 16.E).
    pub ties: Vec<TieInfo>,
    /// The board's pours as filled (ryueda 7.D).
    pub pours: Vec<super::pour::PourInfo>,
    /// The outline less its cutouts.
    pub outline: Shape,
    /// The outline's and cutouts' boundaries, zero width.
    pub edges: Shape,
    /// What couldn't be built, and characters the font lacks.
    pub notices: Vec<Fault>,
    /// How many copper layers the board has; 0 in shapes made by hand,
    /// read through [`BoardShapes::n`].
    pub copper_layers: usize,
    /// The board's name, for messages (#1169); empty in shapes made by
    /// hand.
    pub name: String,
    /// The board's id, as references start (`<id>:outline`); empty in
    /// shapes made by hand.
    pub id: String,
    /// Each net's flattened name by its local ID, for the scene and the
    /// app (#1587); read fresh with every build, in no hash.
    pub net_names: std::sync::Arc<BTreeMap<String, String>>,
    /// What [`flash`] left out, so [`unflash`] can put it back (ryueda
    /// 25.A): an edit splices the lists as its pieces hold them.
    pub(crate) flashed_off: Vec<FlashedOff>,
}

/// A via's or pad's copper on one layer that [`flash`] left out (ryueda
/// 25.A): its layer's list, where it stood there before anything was
/// taken off (pour regions not counted), its entry, and its slot.
#[derive(Clone, Debug)]
pub(crate) struct FlashedOff {
    layer: String,
    index: usize,
    owner: String,
    shape: Arc<Shape>,
    slot: Slot,
    key: FlashKey,
}

/// Whose copper a [`FlashedOff`] is, by reference: kept across edits,
/// where the slots' indices are not.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum FlashKey {
    Via(crate::id::Id),
    /// A pad by occurrence and name, the board hole it rings, if any,
    /// and its reference.
    Pad(String, String, Option<crate::id::Id>, String),
}

/// The vias and pads of a board's shapes that [`flash`] left copper out
/// of, as flashed (ryueda 25.A); every other via and pad has all the
/// copper its piece gives it.
#[derive(Clone, Debug, Default)]
pub struct FlashedCopper {
    pub vias: BTreeMap<crate::id::Id, ViaInfo>,
    pub pads: BTreeMap<(String, String), PadInfo>,
}

impl FlashedCopper {
    /// `None` when `s` left nothing out.
    pub fn of(s: &BoardShapes) -> Option<FlashedCopper> {
        if s.flashed_off.is_empty() {
            return None;
        }
        let mut out = FlashedCopper::default();
        for f in &s.flashed_off {
            match f.slot {
                Slot::Via(i, _) => {
                    if let Some(v) = s.vias.get(i) {
                        out.vias.entry(v.id.clone()).or_insert_with(|| v.clone());
                    }
                }
                Slot::Pad(i, _) => {
                    if let Some(p) = s.pads.get(i) {
                        out.pads
                            .entry((p.occurrence.clone(), p.pad.clone()))
                            .or_insert_with(|| p.clone());
                    }
                }
            }
        }
        Some(out)
    }
}

/// The via (by index in `vias`, and its layer slot from `from`) or the
/// pad (by index in `pads`, and its layer) a [`FlashedOff`] came from.
#[derive(Clone, Copy, Debug)]
enum Slot {
    Via(usize, usize),
    Pad(usize, usize),
}

impl BoardShapes {
    /// The board's copper layer count (two when unset).
    pub fn n(&self) -> usize {
        self.copper_layers.max(2)
    }
}

/// A pad's kind in the query's words, by the layers its copper is on: the
/// one place that says so, for the fill, DRC, `query` and a pad's openings
/// (#2734).
pub fn pad_kind(top: bool, bottom: bool, inner: bool) -> crate::query::Kind {
    if inner || (top && bottom) {
        crate::query::Kind::ThPad
    } else {
        crate::query::Kind::SmdPad
    }
}

impl PadInfo {
    /// What a rule's query knows it as (#2707's review): a through pad is
    /// one with copper on inner layers or on both sides, as the query's
    /// words say, whatever its drill is. The fill and DRC both ask here,
    /// so a plated board hole's ring is one to each.
    pub fn kind(&self) -> crate::query::Kind {
        pad_kind(self.top, self.bottom, self.inner)
    }

    /// Whether the pad has copper on layer `l` of `n` (after unused
    /// copper was left out).
    pub fn on(&self, l: usize, _n: usize) -> bool {
        self.layers.get(l).is_some_and(Option::is_some)
    }

    /// Its copper on layer `l` of `n`, placed, if it has copper there.
    pub fn copper_on(&self, l: usize, _n: usize) -> Option<&Shape> {
        self.layers.get(l).and_then(Option::as_ref).map(|v| &**v)
    }
}

/// The outline region (cutouts as holes) and its boundary.
pub(crate) fn outline_of_file(b: &Board) -> (Shape, Shape) {
    let Ok(outer) = super::outline::contour(&b.outline) else {
        return (Shape::default(), Shape::default());
    };
    let outer = super::outline::ccw(outer);
    let cuts: Vec<_> = b
        .cutouts
        .iter()
        .filter_map(|c| super::outline::contour(c).ok())
        .map(super::outline::ccw)
        .collect();
    let mut edges = Shape::default();
    for c in std::iter::once(&outer).chain(&cuts) {
        edges.parts.push(Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(ryu_board::geom::Stroke {
                path: c.edges().to_vec(),
                pen: ryu_board::geom::Pen::Round(0),
            }),
        });
    }
    let region = Region {
        outer,
        holes: cuts.into_iter().map(|c| c.reversed()).collect(),
    };
    (Shape::regions(Polarity::Positive, [region]), edges)
}

/// The board's effective outline (ryueda 9.A): its file's outline and
/// cutouts, cut by its parts' edge loops.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effective {
    pub region: Shape,
    pub edges: Shape,
    pub notices: Vec<Fault>,
}

/// A region's contours as zero-width strokes, as [`outline_of_file`]
/// draws them.
fn boundary(r: &Region) -> Shape {
    let mut edges = Shape::default();
    for c in std::iter::once(&r.outer).chain(&r.holes) {
        edges.parts.push(Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(ryu_board::geom::Stroke {
                path: c.edges().to_vec(),
                pen: ryu_board::geom::Pen::Round(0),
            }),
        });
    }
    edges
}

fn flatten_opts() -> ryu_copper::poly::FlattenOptions {
    ryu_copper::poly::FlattenOptions::new(super::outline::FLATTEN_NM)
}

/// A region's polygons at [`super::outline::FLATTEN_NM`].
fn polys_of(r: &Region) -> ryu_copper::poly::Polygons {
    use ryu_copper::poly;
    poly::merge_layer(
        &poly::flatten_shape(
            &Shape::regions(Polarity::Positive, [r.clone()]),
            &flatten_opts(),
        ),
        &[],
    )
}

/// The file's outline cut by `cuts`. A cut at least `FLATTEN_NM` inside
/// the board and apart from every other cut is one more hole, exactly;
/// every other cut meeting the board is taken away at `FLATTEN_NM` (the
/// explicit tolerance rule `outline::judge` uses for cutouts), and the
/// outline is then marked approximate to that. A cut outside is a
/// warning; a result that isn't one piece is refused and the file's
/// outline kept.
pub fn effective(file: &Board, cuts: &[(String, Region)]) -> Effective {
    use ryu_copper::poly;
    let (region, edges) = outline_of_file(file);
    let mut out = Effective {
        region,
        edges,
        notices: Vec::new(),
    };
    let Some(Piece::Region(board)) = out.region.parts.first().map(|p| p.piece.clone()) else {
        return out;
    };
    if cuts.is_empty() {
        return out;
    }
    let whole = polys_of(&board);
    let inner = poly::shrink(&whole, super::outline::FLATTEN_NM, &flatten_opts());
    let flat: Vec<poly::Polygons> = cuts.iter().map(|(_, r)| polys_of(r)).collect();
    let grown: Vec<poly::Polygons> = flat
        .iter()
        .map(|c| poly::grow(c, super::outline::FLATTEN_NM, &flatten_opts()))
        .collect();
    let mut exact = Vec::new();
    let mut joined = Vec::new();
    for (i, (owner, _)) in cuts.iter().enumerate() {
        let c = &flat[i];
        if poly::intersection(c, &whole).is_empty() {
            out.notices.push(
                Fault::warning(
                    Code::BoardEdgeCutOutside,
                    format!("{owner}'s edge cut lies outside the board and cuts nothing"),
                )
                .with("occurrence", owner),
            );
            continue;
        }
        let meets_other = flat
            .iter()
            .enumerate()
            .any(|(j, d)| j != i && !poly::intersection(&grown[i], d).is_empty());
        if poly::difference(c, &inner).is_empty() && !meets_other {
            exact.push(i);
        } else {
            joined.push(i);
        }
    }
    if exact.is_empty() && joined.is_empty() {
        return out;
    }
    let mut holes = board.holes.clone();
    holes.extend(exact.iter().map(|&i| cuts[i].1.outer.reversed()));
    let mut result = Region {
        outer: board.outer.clone(),
        holes,
    };
    let mut approximate = None;
    if !joined.is_empty() {
        let taken = joined.iter().fold(poly::Polygons::default(), |acc, &i| {
            poly::union(&acc, &flat[i])
        });
        let left = poly::difference(&polys_of(&result), &taken);
        match left.polygons.as_slice() {
            [one] => match super::pour::region_of(one) {
                Some(r) => {
                    result = r;
                    approximate = Some(super::outline::FLATTEN_NM);
                }
                None => {
                    out.notices.push(Fault::error(
                        Code::BoardOutlineInvalid,
                        "the board's edge cuts leave an outline that can't be drawn",
                    ));
                    return out;
                }
            },
            _ => {
                out.notices.push(
                    Fault::error(
                        Code::BoardOutlineInvalid,
                        format!(
                            "edge cuts split the board into {} pieces",
                            left.polygons.len()
                        ),
                    )
                    .with(
                        "occurrences",
                        joined
                            .iter()
                            .map(|&i| cuts[i].0.clone())
                            .collect::<Vec<_>>(),
                    ),
                );
                return out;
            }
        }
    }
    out.edges = boundary(&result);
    out.region = Shape {
        approximate,
        ..Shape::regions(Polarity::Positive, [result])
    };
    out
}

/// A footprint's sided layer on the board: as it is for a top part,
/// swapped (`silk.top` to `silk.bottom`, and back) for a bottom one.
fn sided(l: &str, flipped: bool) -> String {
    if !flipped {
        return l.to_owned();
    }
    match l.rsplit_once('.') {
        Some((kind, "top")) => format!("{kind}.bottom"),
        Some((kind, "bottom")) => format!("{kind}.top"),
        _ => l.to_owned(),
    }
}

/// Pad references within one footprint: the number when it is unique,
/// `<number>@<id>` when it repeats, `@<id>` with none.
fn pad_names(f: &Footprint) -> BTreeMap<String, String> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for p in f.pads.values() {
        if let Some(n) = &p.number {
            *count.entry(n).or_default() += 1;
        }
    }
    f.pads
        .iter()
        .map(|(id, p)| {
            let name = match &p.number {
                Some(n) if count[n.as_str()] == 1 => n.clone(),
                Some(n) => format!("{n}@{id}"),
                None => format!("@{id}"),
            };
            (id.to_string(), name)
        })
        .collect()
}

/// A footprint's field with a placement's overrides, key by key. A field
/// the footprint lacks comes from the override alone (silk.top, 1 mm,
/// 0.15 mm thick) when it says where.
fn field_with(f: Option<&Field>, over: Option<&super::file::FieldPlace>) -> Option<Field> {
    let mut out = match (f, over) {
        (Some(f), _) => f.clone(),
        (None, Some(o)) if o.at.is_some() => Field {
            layer: "silk.top".into(),
            at: [0, 0],
            rotation_mdeg: 0,
            size_nm: [1_000_000, 1_000_000],
            thickness_nm: 150_000,
            hidden: false,
            mirrored: None,
        },
        _ => return None,
    };
    if let Some(o) = over {
        if let Some(a) = o.at {
            out.at = a;
        }
        if let Some(r) = o.rotation_mdeg {
            out.rotation_mdeg = r;
        }
        if let Some(h) = o.hidden {
            out.hidden = h;
        }
        if let Some(s) = o.size_nm {
            out.size_nm = s;
        }
        if o.mirrored.is_some() {
            out.mirrored = o.mirrored;
        }
    }
    Some(out)
}

/// A board object (ryueda 7.E): what one file, or one placed occurrence,
/// adds to the board's shapes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Obj {
    /// By occurrence reference (`s1/u1`).
    Placement(String),
    Track(crate::id::Id),
    Via(crate::id::Id),
    Hole(crate::id::Id),
    Keepout(crate::id::Id),
    Drawing(crate::id::Id),
    /// Ryueda 16.E.
    Room(crate::id::Id),
}

/// What one object adds, in the order [`build`] adds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjShapes {
    pub layers: Vec<(String, String, Arc<Shape>)>,
    pub holes: Vec<HoleInfo>,
    pub pads: Vec<PadInfo>,
    pub tracks: Vec<TrackInfo>,
    pub vias: Vec<ViaInfo>,
    pub courtyards: Vec<CourtyardInfo>,
    /// Its designators as drawn, shown ones only (#1095).
    pub designators: Vec<DesignatorInfo>,
    pub keepouts: Vec<KeepoutInfo>,
    pub rooms: Vec<RoomInfo>,
    /// Its footprint's graphics on copper, placed (#1381).
    pub copper_graphics: Vec<CopperGraphicInfo>,
    /// Its jumper's or net tie's pad groups (ryueda 16.E).
    pub ties: Vec<TieInfo>,
    /// Its footprint's closed `edge` loops, placed (ryueda 9.A), each with
    /// its owner (`<board>:<label>`).
    pub cuts: Vec<(String, Region)>,
    pub notices: Vec<Fault>,
}

/// What one placement adds.
type One = ObjShapes;

/// A board's objects' shapes (ryueda 7.E): each with the hash of what it
/// was built from.
#[derive(Clone, Debug, Default)]
pub struct Pieces {
    /// What every piece depends on: the board file, its preset and its
    /// copper count. A different `base` reuses nothing.
    pub base: [u8; 32],
    /// Every object's hash and shapes, in [`build`]'s order: an [`Obj`]'s
    /// own (placements by occurrence, then tracks, vias, holes, keepouts
    /// and drawings, each by ID).
    pub by: PMap<Obj, ([u8; 32], std::sync::Arc<ObjShapes>)>,
    /// The board's files' hashes these were built from (ryueda 21.B).
    files: PMap<String, [u8; 32]>,
    /// The design they were built against.
    design: Option<crate::project::DesignToken>,
    /// Each net's flattened name by its local ID (ryueda 18.B): read with
    /// the occurrences, never hashed (names draw nothing).
    pub net_names: std::sync::Arc<BTreeMap<String, String>>,
}

fn unsupported(o: &Occ, why: &str) -> Fault {
    Fault::error(
        Code::BoardFootprintUnsupported,
        format!("{}'s footprint {why}; ryueda can't build it yet", o.label()),
    )
    .with("occurrence", &o.reference)
}

#[allow(clippy::too_many_arguments)]
fn one(
    board: &str,
    o: &Occ,
    f: &Footprint,
    place: Place,
    preset: &preset::Preset,
    n: usize,
    fields: &super::file::PartFields,
    open: Option<&Openings>,
) -> One {
    let mut out = One::default();
    let edges = super::cut::edge_graphics(f);
    if !edges.is_empty() {
        let got = super::cut::loops(&edges);
        if let Some(why) = got.open.first() {
            out.notices
                .push(unsupported(o, &format!("has {why} on the edge layer")));
            return out;
        }
        let owner = format!("{board}:{}", o.label());
        for r in got.regions {
            let placed = Shape::regions(Polarity::Positive, [r]).placed(&place, Polarity::Positive);
            for part in placed.parts {
                if let Piece::Region(r) = part.piece {
                    out.cuts
                        .push((owner.clone(), super::outline::ccw_region(r)));
                }
            }
        }
    }
    // A part is mirrored exactly when it is on the bottom.
    let flipped = place.mirror;
    let owner = format!("{board}:{}", o.label());
    let names = pad_names(f);
    let put = |out: &mut One, layer: &str, s: Shape| {
        if !s.parts.is_empty() {
            out.layers.push((
                layer.to_owned(),
                owner.clone(),
                Arc::new(s.placed(&place, Polarity::Positive)),
            ));
        }
    };
    for (id, p) in &f.pads {
        let Ok(copper) = pad::copper(p) else {
            out.notices.push(unsupported(
                o,
                &format!("has a pad ({id}) whose shape can't be built"),
            ));
            continue;
        };
        let (t, b, inner) = pad::copper_sides(p);
        let (top, bottom) = if flipped { (b, t) } else { (t, b) };
        let mut layers: Vec<Option<Shape>> = vec![None; n];
        // Its copper placed once: a pad with no stack has one shape on
        // every layer (ryueda 22.B kept this the common, cheap case).
        let placed = copper.placed(&place, Polarity::Positive);
        for (l, name) in super::stackup::names(n).iter().enumerate() {
            let on = if l == 0 {
                top
            } else if l + 1 == n {
                bottom
            } else {
                inner
            };
            if !on {
                continue;
            }
            if p.stack.is_none() {
                put(&mut out, name, copper.clone());
                layers[l] = Some(placed.clone());
                continue;
            }
            // The footprint's own layer: flipped, its bottom is the
            // board's top.
            let own = if flipped { n - 1 - l } else { l };
            let s = pad::copper_of(p, CopperLayer::at(own, n)).unwrap_or_else(|_| copper.clone());
            put(&mut out, name, s.clone());
            layers[l] = Some(s.placed(&place, Polarity::Positive));
        }
        let at = place.point(Point::new(p.at[0], p.at[1]));
        // A jumpered pad (ryueda 22.C) takes its group's net: its own pin's,
        // else the first a pad of the group has by number, so a pin on
        // such pads is one pin.
        let jumper = p.number.as_deref().and_then(|n| f.jumper_of(n));
        let net = p
            .number
            .as_ref()
            .and_then(|n| o.nets.get(n))
            .cloned()
            .or_else(|| {
                let g = &f.jumpers[jumper?];
                let mut nums: Vec<&String> = f
                    .pads
                    .values()
                    .filter_map(|q| q.number.as_ref())
                    .filter(|n| g.contains(n))
                    .collect();
                nums.sort();
                nums.into_iter().find_map(|n| o.nets.get(n).cloned())
            });
        let mut mask: [Option<Shape>; 2] = [None, None];
        let mut openings = PadOpenings {
            paste_forbidden: p.paste == Some(crate::footprint::PasteUse::Forbidden),
            ..Default::default()
        };
        // By its copper, as DRC has it (#2734). A hole with no copper, a
        // mounting hole's, has none to go by: its openings stay a through
        // pad's, though `query` calls it `smd_pad`.
        let kind = if !(top || bottom || inner) && pad::hole(p).is_some() {
            crate::query::Kind::ThPad
        } else {
            pad_kind(top, bottom, inner)
        };
        let rooms = open.and_then(|r| r.rooms(&placed, super::room::pad_sides(top, bottom)));
        for (i, side) in ["top", "bottom"].into_iter().enumerate() {
            // `i` is the footprint's side; the mask's index the board's.
            let on_board = if flipped { 1 - i } else { i };
            // ryueda 16.B: what the rules say of this pad on this side,
            // when the board's rules say anything of openings.
            let subject = open.map(|r| {
                let mut s = r.subject_net(net.as_deref());
                s.kind = Some(kind);
                s.layer = Some(["top", "bottom"][on_board]);
                s.side = Some(if on_board == 0 {
                    crate::query::Side::Top
                } else {
                    crate::query::Side::Bottom
                });
                s.part = o.refdes.as_deref();
                s.footprint = o.footprint_ref.as_deref();
                if let Some(f) = r.parts.get(&o.reference) {
                    s.category = f.category.as_deref();
                    s.part_classes = Some(&f.classes);
                }
                in_rooms(&mut s, rooms.as_ref());
                s
            });
            let ruled = open.zip(subject.as_ref());
            if p.layers.iter().any(|l| l == &format!("mask.{side}"))
                && !ruled.is_some_and(|(r, s)| r.mask_none_of(s))
            {
                let by = ruled.and_then(|(r, s)| r.mask_expansion_of(s));
                let ch = opening::mask_change(f, p, preset, by.as_ref());
                if let Ok(m) = opening::changed(p, ch.change_nm) {
                    mask[on_board] = Some(m.placed(&place, Polarity::Positive));
                    put(&mut out, &sided(&format!("mask.{side}"), flipped), m);
                    openings.mask[on_board] = Some(ch);
                }
            }
            if p.layers.iter().any(|l| l == &format!("paste.{side}"))
                && p.paste != Some(crate::footprint::PasteUse::None)
                && !ruled.is_some_and(|(r, s)| r.paste_none_of(s))
            {
                let (m, k) = match ruled {
                    Some((r, s)) => (r.paste_margin_of(s), r.paste_ratio_of(s)),
                    None => (None, None),
                };
                let ch = opening::paste_change(f, p, preset, m.as_ref(), k.as_ref());
                if let Ok(m) = opening::changed(p, ch.change_nm) {
                    put(&mut out, &sided(&format!("paste.{side}"), flipped), m);
                    openings.paste[on_board] = Some(ch);
                }
            }
        }
        if let Some((h, plated)) = pad::hole(p) {
            let shape = match h {
                HoleShape::Round { at, d } => HoleShape::Round {
                    at: place.point(at),
                    d,
                },
                HoleShape::Slot { a, b, d } => HoleShape::Slot {
                    a: place.point(a),
                    b: place.point(b),
                    d,
                },
            };
            out.holes.push(HoleInfo {
                backdrilled: None,
                owner: format!("{owner}/{}", names[&id.to_string()]),
                shape,
                plated,
                of: HoleOf::Pad {
                    occ: o.reference.clone(),
                    pad: names[&id.to_string()].clone(),
                },
                span: (0, n - 1),
            });
        }
        out.pads.push(PadInfo {
            reference: format!("{owner}/{}", names[&id.to_string()]),
            occurrence: o.reference.clone(),
            number: p.number.clone(),
            pad: names[&id.to_string()].clone(),
            at,
            // Both within a turn before they are combined: a file's pad
            // rotation may be any i64 (7.F's review, round 3).
            rotation_mdeg: {
                let pad_rot = i64::from(Mdeg::new(p.rotation_mdeg).get());
                let place_rot = i64::from(place.rot.get());
                i64::from(
                    Mdeg::new(if flipped {
                        place_rot - pad_rot
                    } else {
                        pad_rot + place_rot
                    })
                    .get(),
                )
            },
            size: p.size,
            top,
            bottom,
            inner,
            net,
            joined: jumper.map(|g| format!("{}#{g}", o.reference)),
            copper: Arc::new(placed),
            mask: mask.map(|m| m.map(Arc::new)),
            openings,
            connect: p.margins.zone_connect,
            thermal: p.thermal.as_ref().map(|t| (t.gap_nm, t.spoke_nm)),
            layers: layers.into_iter().map(|l| l.map(Arc::new)).collect(),
            unused: p.unused,
            hole: None,
            testpoint: if f.flags.contains(&crate::footprint::Flag::Testpoint) {
                Some("footprint")
            } else if p.property == Some(crate::footprint::PadProperty::Testpoint) {
                Some("pad")
            } else {
                None
            },
        });
    }
    let refdes = o.label().to_owned();
    let value = o.value.clone().unwrap_or_default();
    for (gid, g) in &f.graphics {
        let s = match &g.shape {
            Drawn::Text {
                text: t,
                at,
                rotation_mdeg,
                size_nm,
                thickness_nm,
                hidden,
                mirrored,
                justify: _,
                outline: _,
            } => {
                if *hidden {
                    continue;
                }
                // Mirrored in the footprint's frame; a bottom part's flip
                // mirrors it again (#1814).
                match text::centred(
                    &text::substitute(t, &refdes, &value),
                    *at,
                    drawn_turn(&g.layer, *rotation_mdeg, mirrored.unwrap_or(false), &place),
                    *size_nm,
                    *thickness_nm,
                    mirrored.unwrap_or(false),
                ) {
                    Ok(s) => s,
                    Err(_) => continue,
                }
            }
            other => graphic::drawn(other),
        };
        note_missing(&mut out.notices, o, &s);
        let layer = sided(&g.layer, flipped);
        // Copper on an outer layer (#1381); `copper.inner`/`copper.all`
        // graphics stay drawn only, as before.
        let on = match layer.as_str() {
            "copper.top" => Some(0),
            "copper.bottom" => Some(n - 1),
            _ => None,
        };
        if let Some(l) = on
            && !s.parts.is_empty()
        {
            out.copper_graphics.push(CopperGraphicInfo {
                reference: format!("{owner}#graphic/{gid}"),
                of: GraphicOf::Part {
                    occurrence: o.reference.clone(),
                    refdes: refdes.clone(),
                    graphic: gid.as_str().to_owned(),
                },
                layer: l,
                shape: s.placed(&place, Polarity::Positive),
            });
        }
        put(&mut out, &layer, s);
    }
    for (field, over, string, designator) in [
        (
            f.fields.reference.as_ref(),
            fields.reference.as_ref(),
            refdes.as_str(),
            true,
        ),
        (
            f.fields.value.as_ref(),
            fields.value.as_ref(),
            value.as_str(),
            false,
        ),
    ] {
        let Some(fl) = field_with(field, over) else {
            continue;
        };
        if fl.hidden || string.is_empty() {
            continue;
        }
        if let Ok(s) = text::centred(
            string,
            fl.at,
            drawn_turn(
                &fl.layer,
                fl.rotation_mdeg,
                fl.mirrored.unwrap_or(false),
                &place,
            ),
            fl.size_nm,
            fl.thickness_nm,
            fl.mirrored.unwrap_or(false),
        ) {
            note_missing(&mut out.notices, o, &s);
            let layer = sided(&fl.layer, flipped);
            if designator && layer.starts_with("silk.") && !s.parts.is_empty() {
                out.designators.push(DesignatorInfo {
                    owner: owner.clone(),
                    occurrence: o.reference.clone(),
                    refdes: refdes.clone(),
                    layer: layer.clone(),
                    shape: s.placed(&place, Polarity::Positive),
                    reading_mdeg: reading(fl.rotation_mdeg, i64::from(place.rot.get()), flipped),
                    field_mdeg: fl.rotation_mdeg,
                    field_at: fl.at,
                    width_nm: fl.size_nm[0],
                    height_nm: fl.size_nm[1],
                    stroke_nm: fl.thickness_nm,
                    bottom: flipped,
                    part_at: [place.at.x, place.at.y],
                    part_mdeg: i64::from(place.rot.get()),
                });
            }
            put(&mut out, &layer, s);
        }
    }
    let court: Vec<&crate::footprint::Graphic> = f
        .graphics
        .values()
        .filter(|g| g.layer == "courtyard.top")
        .collect();
    if let Some((shape, open)) = super::courtyard::of_graphics(&court) {
        let frame = shape
            .bounds()
            .map(|r| {
                [
                    r.min,
                    Point::new(r.max.x, r.min.y),
                    r.max,
                    Point::new(r.min.x, r.max.y),
                ]
                .into_iter()
                .map(|p| place.point(p))
                .collect()
            })
            .unwrap_or_default();
        out.courtyards.push(CourtyardInfo {
            owner: owner.clone(),
            occurrence: o.reference.clone(),
            shape: shape.placed(&place, Polarity::Positive),
            open,
            bottom: flipped,
            frame,
            span: f.height_nm.map(|h| (f.standoff_nm.unwrap_or(0), h)),
        });
    }
    for (kid, k) in &f.keepouts {
        let (layers, shape) = super::keepout::placed_footprint_keepout(k, place, n);
        if !shape.parts.is_empty() {
            out.keepouts.push(KeepoutInfo {
                reference: format!("{owner}#keepout/{kid}"),
                part: Some(o.reference.clone()),
                keeps: k.keeps.clone(),
                shape,
                // An access keepout's height (16.E), judged on the side
                // its one outer layer is, placed.
                max_height_nm: k.max_height_nm,
                side: match layers.as_slice() {
                    [0] => Some(super::keepout::Side::Top),
                    [l] if *l + 1 == n => Some(super::keepout::Side::Bottom),
                    _ => None,
                },
                layers,
            });
        }
    }
    out.ties = ties_of(o, f, &owner, &out.pads);
    out
}

/// A placement's tie groups (ryueda 16.E): the footprint's declared net
/// ties, else its library component's jumper groups. A declared net tie
/// with no jumper state is bridged: joining its nets is its purpose.
fn ties_of(o: &Occ, f: &Footprint, owner: &str, pads: &[PadInfo]) -> Vec<TieInfo> {
    let state = o.jumper.as_ref().map(|j| j.0);
    let (groups, state) = if !f.net_ties.is_empty() {
        (
            f.net_ties.clone(),
            state.unwrap_or(crate::libcomp::JumperState::Bridged),
        )
    } else {
        match &o.jumper {
            Some((s, g)) => (g.clone(), *s),
            None => return Vec::new(),
        }
    };
    groups
        .iter()
        .filter_map(|g| {
            let pads: Vec<_> = pads
                .iter()
                .filter(|p| p.number.as_ref().is_some_and(|n| g.contains(n)))
                .map(|p| (p.pad.clone(), p.number.clone(), p.net.clone()))
                .collect();
            (pads.len() >= 2).then(|| TieInfo {
                occurrence: o.reference.clone(),
                owner: owner.to_owned(),
                state,
                pads,
            })
        })
        .collect()
}

/// What one part would draw at `place`: its pads and its courtyard (the
/// legaliser's candidates).
pub(crate) fn part(
    board: &str,
    o: &Occ,
    f: &Footprint,
    place: Place,
    preset: &preset::Preset,
    n: usize,
    fields: &super::file::PartFields,
) -> (Vec<PadInfo>, Option<CourtyardInfo>) {
    let one = one(board, o, f, place, preset, n, fields, None);
    (one.pads, one.courtyards.into_iter().next())
}

/// A shape moved by `d`: exact, as a placement adds its offset last.
pub(crate) fn moved_shape(s: &Shape, d: Point) -> Shape {
    s.placed(&Place::at(d), Polarity::Positive)
}

impl PadInfo {
    /// This pad as its part would draw it moved by `d` (the legaliser's
    /// candidates, ryueda 26.B): the same, bit for bit, as drawing the
    /// part there (`a_part_drawn_moved_is_the_part_drawn_there`).
    pub(crate) fn moved(&self, d: Point) -> PadInfo {
        let sh = |x: &Arc<Shape>| Arc::new(moved_shape(x, d));
        PadInfo {
            at: Point::new(self.at.x + d.x, self.at.y + d.y),
            copper: sh(&self.copper),
            mask: [self.mask[0].as_ref().map(sh), self.mask[1].as_ref().map(sh)],
            layers: self.layers.iter().map(|l| l.as_ref().map(sh)).collect(),
            ..self.clone()
        }
    }
}

impl CourtyardInfo {
    /// [`PadInfo::moved`] for a courtyard.
    pub(crate) fn moved(&self, d: Point) -> CourtyardInfo {
        CourtyardInfo {
            shape: moved_shape(&self.shape, d),
            frame: self
                .frame
                .iter()
                .map(|q| Point::new(q.x + d.x, q.y + d.y))
                .collect(),
            ..self.clone()
        }
    }
}

impl DesignatorInfo {
    /// [`PadInfo::moved`] for a designator: its field stays where it is
    /// in the part's frame.
    pub(crate) fn moved(&self, d: Point) -> DesignatorInfo {
        DesignatorInfo {
            shape: moved_shape(&self.shape, d),
            part_at: [self.part_at[0] + d.x, self.part_at[1] + d.y],
            ..self.clone()
        }
    }
}

/// [`part`] as drawn, its designator with it.
pub(crate) struct PartDrawn {
    pub pads: Vec<PadInfo>,
    pub courtyard: Option<CourtyardInfo>,
    /// Its designator, if it shows one on silk (ryueda 26.B, #1813: the
    /// legaliser judges a candidate's own designator).
    pub designator: Option<DesignatorInfo>,
    /// The rest of its silk on the designator's layer (#2753).
    pub silk: Vec<Shape>,
}

/// [`part`] and its designator as drawn, with the silk it is held to.
pub(crate) fn part_drawn(
    board: &str,
    o: &Occ,
    f: &Footprint,
    place: Place,
    preset: &preset::Preset,
    n: usize,
    fields: &super::file::PartFields,
) -> PartDrawn {
    let one = one(board, o, f, place, preset, n, fields, None);
    let designator = one.designators.into_iter().next();
    let silk = designator.iter().flat_map(|d| {
        (one.layers.iter())
            .filter(|(layer, _, s)| *layer == d.layer && **s != d.shape)
            .map(|(.., s)| Shape::clone(s))
    });
    PartDrawn {
        silk: silk.collect(),
        pads: one.pads,
        courtyard: one.courtyards.into_iter().next(),
        designator,
    }
}

/// A footprint alone (ryueda 7.F), as a two-layer board draws it placed
/// at the origin on top: its layers, pads, holes, courtyard and keepouts,
/// for `footprint render` and the lint. Its reference reads `REF**` and
/// its value its name, as KiCad shows a footprint on its own.
pub fn footprint_alone(f: &Footprint) -> BoardShapes {
    let o = Occ::new(
        crate::board::occ::OccData {
            reference: "fp".into(),
            refdes: Some("REF**".into()),
            value: Some(f.name.clone()),
            footprint_ref: None,
            libraries: Vec::new(),
            footprint_error: None,
            nets: BTreeMap::new(),
            dnp: false,
            jumper: None,
            jumper_kind: None,
            assembly: Default::default(),
            unconnected: Default::default(),
        },
        Some(f),
    );
    let place = Place {
        at: Point::ORIGIN,
        rot: Mdeg::new(0),
        mirror: false,
        scale: None,
    };
    let one = one(
        "footprint",
        &o,
        f,
        place,
        preset::DEFAULT,
        2,
        &super::file::PartFields::default(),
        None,
    );
    let mut out = BoardShapes {
        copper_layers: 2,
        ..BoardShapes::default()
    };
    for (layer, owner, s) in one.layers {
        out.layers.entry(layer).or_default().push((owner, s));
    }
    out.holes = one.holes;
    out.pads = one.pads;
    out.courtyards = one.courtyards;
    out.keepouts = one.keepouts;
    out.copper_graphics = one.copper_graphics;
    out.ties = one.ties;
    out.notices = one.notices;
    out
}

fn note_missing(notices: &mut Vec<Fault>, o: &Occ, s: &Shape) {
    if !s.missing.is_empty() {
        notices.push(
            Fault::warning(
                Code::BoardTextMissingGlyph,
                format!(
                    "{}'s text has characters the stroke font lacks: {}",
                    o.label(),
                    s.missing.iter().collect::<String>()
                ),
            )
            .with("occurrence", &o.reference),
        );
    }
}

/// The board's shapes. A design that doesn't flatten refuses with its
/// faults; a board file that doesn't read refuses with its error.
pub fn build(p: &Project, b: &BoardFiles) -> Result<BoardShapes> {
    assemble(p, b, &pieces(p, b, None)?, &[])
}

/// A piece's hash: BLAKE3 over its inputs, each length-prefixed.
fn hash_of(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.board-piece.1");
    for p in parts {
        crate::design::piece(&mut h, p);
    }
    *h.finalize().as_bytes()
}

/// Anything serialisable, as JSON text, through one object-safe trait.
mod erased {
    pub trait Json {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

/// The board file, its preset and its copper count: what every piece is
/// built against.
fn base_of<'a>(
    p: &Project,
    b: &'a BoardFiles,
) -> Result<(&'a Board, std::sync::Arc<preset::Preset>, usize)> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let preset = preset::resolve(p, &file.preset).ok_or_else(|| {
        Error::new(
            Code::InvalidDocument,
            format!("preset {} isn't known", file.preset),
        )
    })?;
    let n = super::stackup::copper_count(&p.presets, file);
    Ok((file, preset, n))
}

/// A file is left out of the shapes when it has an error fault (`check`
/// reports them).
fn fine(faults: &[Fault]) -> bool {
    faults.iter().all(|f| !f.is_error())
}

/// An object's file's own hash, from the board's ([`BoardFiles::hashes`]):
/// its identity, never its JSON serialised again (ryueda 21.B, #1128).
fn file_of(b: &BoardFiles, key: &mut String, folder: &str, stem: &str) -> [u8; 32] {
    key.clear();
    key.push_str(folder);
    key.push('/');
    key.push_str(stem);
    key.push_str(".json");
    b.hashes.get(key.as_str()).copied().unwrap_or_default()
}

/// The object a file within a board's folder adds, if any.
fn obj_of(rel: &str) -> Option<Obj> {
    let (folder, name) = rel.split_once('/')?;
    let stem = name.strip_suffix(".json")?;
    let id = |what| crate::id::Id::parse(stem, what).ok();
    Some(match folder {
        super::file::PLACEMENTS => Obj::Placement(super::file::occurrence_of(stem)?),
        super::file::TRACKS => Obj::Track(id("track")?),
        super::file::VIAS => Obj::Via(id("via")?),
        super::file::HOLES => Obj::Hole(id("hole")?),
        super::file::KEEPOUTS => Obj::Keepout(id("keepout")?),
        super::file::DRAWINGS => Obj::Drawing(id("drawing")?),
        super::file::ROOMS => Obj::Room(id("room")?),
        _ => return None,
    })
}

/// A file's faults, as an object's hash takes them.
fn faults_of(f: &[Fault]) -> String {
    f.iter()
        .map(|x| format!("{:?}{};", x.error.code, x.is_error()))
        .collect()
}

/// Where a placement puts its part.
pub(crate) fn place_of(pl: &super::file::Placement) -> Place {
    Place {
        at: Point::new(pl.at[0], pl.at[1]),
        rot: Mdeg::new(pl.rotation_mdeg),
        mirror: pl.side == super::file::PlacementSide::Bottom,
        scale: None,
    }
}

/// An occurrence's footprint, hashed: its JSON, or why it can't be read.
fn footprint_hash(o: &Occ) -> [u8; 32] {
    match (&o.footprint, &o.footprint_error) {
        (Some(f), _) => hash_of(&[erased::Json::json(*f).as_bytes()]),
        (None, e) => hash_of(&[format!("{e:?}").as_bytes()]),
    }
}

/// A placed occurrence's hash: its placement file, its footprint and
/// what the design says of it.
fn placement_hash(
    base: &[u8; 32],
    o: &Occ,
    file: &[u8; 32],
    fp: &[u8; 32],
    open: Option<&Openings>,
) -> [u8; 32] {
    // ryueda 16.B: its pads' openings resolve on their nets' classes and
    // pairs, so those are in its hash: a net moved to another class never
    // reuses a piece with stale openings.
    let nets = open.map_or_else(String::new, |r| {
        o.nets
            .values()
            .map(|n| {
                let s = r.subject_net(Some(n));
                format!("{n}\u{1}{:?}\u{1}{:?}\u{2}", s.class, s.diff_pair)
            })
            .collect()
    });
    // And what they ask of the part (#2664).
    let part = open.map(|r| {
        let f = r.parts.get(&o.reference);
        format!("{:?}", f.map(|f| (&f.category, &f.classes)))
    });
    hash_of(&[
        b"placement",
        base,
        file,
        fp,
        o.reference.as_bytes(),
        format!(
            "{:?}{:?}{:?}{}{:?}",
            o.refdes, o.value, o.nets, o.dnp, o.jumper
        )
        .as_bytes(),
        o.footprint_ref.as_deref().unwrap_or_default().as_bytes(),
        nets.as_bytes(),
        part.unwrap_or_default().as_bytes(),
    ])
}

/// The openings fields of a rules file, as text (ryueda 16.B): what a
/// piece's openings were built from; empty without any.
fn openings_json(b: &BoardFiles) -> String {
    let f = b.rules.as_ref().and_then(|l| l.item.as_ref().ok());
    let Some(f) = f.filter(|f| super::rules::has_openings(f)) else {
        return String::new();
    };
    // Where a rule asks for rooms, what each room is (#2216): a room's
    // edit builds every piece again.
    let rooms = if super::rules::openings_ask_rooms(f) {
        rooms_of(b)
            .values()
            .map(|r| format!("{:?}", (&r.id, &r.shape, &r.sides)))
            .collect()
    } else {
        String::new()
    };
    let pick = |s: &super::rules::RuleSet| {
        // Every style, as a scope may ask which a via is of (#2664).
        serde_json::json!([s.mask, s.paste, s.via_mask, s.via_styles])
    };
    serde_json::json!({
        "part_classes": f.part_classes,
        "defaults": pick(&f.defaults),
        "classes": f
            .classes
            .iter()
            .map(|(k, s)| (k.to_string(), pick(s)))
            .collect::<BTreeMap<_, _>>(),
        "scoped": f
            .scoped
            .iter()
            .map(|(k, r)| (k.to_string(), serde_json::json!([r.priority, r.scope, pick(&r.set)])))
            .collect::<BTreeMap<_, _>>(),
    })
    .to_string()
        + &rooms
}

/// The rules a board's openings are built through, and its rooms where a
/// scoped one asks for them (#2216).
struct Openings {
    rules: super::rules::Rules,
    /// `None` where no rule asks: an item's rooms are then not known.
    rooms: Option<super::room::Areas>,
}

impl std::ops::Deref for Openings {
    type Target = super::rules::Rules;
    fn deref(&self) -> &super::rules::Rules {
        &self.rules
    }
}

impl Openings {
    /// The rooms copper lies in, as a check of the board says it does.
    fn rooms(&self, shape: &Shape, sides: [bool; 2]) -> Option<super::room::Rooms> {
        Some(self.rooms.as_ref()?.of_item(shape, sides))
    }
}

/// Puts an item's rooms, where they were asked for, in its subject.
fn in_rooms<'a>(s: &mut crate::query::Subject<'a>, rooms: Option<&'a super::room::Rooms>) {
    if let Some(r) = rooms {
        s.regions = Some(&r.inside);
        s.regions_touching = Some(&r.touching);
    }
}

/// The rules a board's openings are built through (ryueda 16.B): only
/// when its rules file says anything of openings, so other boards build
/// exactly as before.
fn opening_rules(
    p: &Project,
    b: &BoardFiles,
    design: &crate::id::Id,
    preset: &std::sync::Arc<preset::Preset>,
    netlist: &crate::netlist::Netlist,
    occs: &[Occ],
) -> Option<Openings> {
    let f = b.rules.as_ref().and_then(|l| l.item.as_ref().ok());
    f.filter(|f| super::rules::has_openings(f))
        .map(|f| Openings {
            // Its parts' categories and classes too (#2664).
            rules: super::rules::Rules::new(preset.clone(), Some(f), netlist)
                .with_parts(occs, &super::rules::part_categories(p, design, netlist)),
            rooms: super::rules::openings_ask_rooms(f)
                .then(|| super::room::Areas::of(rooms_of(b).into_values().collect())),
        })
}

/// A board's readable, fault-free rooms, by ID.
fn rooms_of(b: &BoardFiles) -> BTreeMap<&crate::id::Id, RoomInfo> {
    (b.rooms.iter())
        .filter(|(_, l)| fine(&l.faults))
        .filter_map(|(id, l)| Some((id, room_info(b, id, l.item.as_ref().ok()?)?)))
        .collect()
}

fn room_info(b: &BoardFiles, id: &crate::id::Id, room: &super::room::Room) -> Option<RoomInfo> {
    let c = super::outline::contour(&room.contour).ok()?;
    Some(RoomInfo {
        reference: format!("{}:room/{id}", b.id),
        id: id.to_string(),
        shape: Shape::regions(Polarity::Positive, [Region::solid(super::outline::ccw(c))]),
        sides: room.sides.clone(),
        strict: room.strict,
        parts: room.parts.clone(),
    })
}

/// What a placed occurrence adds.
fn placement_piece(
    board: &str,
    o: &Occ,
    place: Place,
    fields: &super::file::PartFields,
    preset: &preset::Preset,
    n: usize,
    open: Option<&Openings>,
) -> One {
    match (&o.footprint, &o.footprint_error) {
        (Some(f), _) => one(board, o, f, place, preset, n, fields, open),
        (None, e) => One {
            notices: vec![unsupported(
                o,
                &format!(
                    "can't be read ({})",
                    e.as_ref()
                        .map(|e| e.message.as_str())
                        .unwrap_or("none chosen")
                ),
            )],
            ..One::default()
        },
    }
}

/// A board file's object (not a placement): its hash, over its kind, its
/// file's hash and its faults, and its piece, `prev`'s when the hash
/// held. `None` when it adds nothing: a file with an error, a route off
/// the stackup, a shape that can't be drawn.
#[allow(clippy::too_many_arguments)]
fn file_entry(
    board: &str,
    n: usize,
    preset: &preset::Preset,
    base: &[u8; 32],
    b: &BoardFiles,
    k: &Obj,
    file: &[u8; 32],
    prev: Option<&Pieces>,
    open: Option<&Openings>,
) -> Option<([u8; 32], std::sync::Arc<ObjShapes>)> {
    let hash = |kind: &[u8], f: &[Fault]| hash_of(&[kind, base, file, faults_of(f).as_bytes()]);
    let kept = |h: &[u8; 32]| -> Option<std::sync::Arc<ObjShapes>> {
        let (g, piece) = prev?.by.get(k)?;
        (g == h).then(|| piece.clone())
    };
    let made = |h: [u8; 32], piece: ObjShapes| Some((h, Arc::new(piece)));
    match k {
        Obj::Placement(_) => None,
        Obj::Track(tid) => {
            let t = b.tracks.get(tid)?;
            let (Ok(track), true) = (&t.item, fine(&t.faults)) else {
                return None;
            };
            track.layer.index(n)?;
            let h = hash(b"track", &t.faults);
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            let shape = Arc::new(track_shape(track)?);
            made(
                h,
                ObjShapes {
                    layers: vec![(
                        track.layer.name(),
                        format!("{board}:track/{tid}"),
                        shape.clone(),
                    )],
                    tracks: vec![TrackInfo::new(
                        tid.clone(),
                        track.net.clone(),
                        track.layer,
                        track.width_nm,
                        shape,
                        track.locked,
                    )],
                    ..ObjShapes::default()
                },
            )
        }
        Obj::Via(vid) => {
            let v = b.vias.get(vid)?;
            let (Ok(via), true) = (&v.item, fine(&v.faults)) else {
                return None;
            };
            let (from, to) = via.span(n)?;
            // ryueda 16.B: its tenting, by the rules (tented without any).
            // ryueda 16.F: a style it matches with a mask sets it first.
            let at = Point::new(via.at[0], via.at[1]);
            let shape = disc(at, via.diameter_nm);
            let rooms = open.and_then(|r| r.rooms(&shape, super::room::via_sides(from, to, n)));
            let mask = open.map_or(super::rules::ViaMask::Tented, |r| {
                // Its layers and styles too (#2664).
                let span = super::rules::positions(n);
                let size = (via.drill_nm, via.diameter_nm);
                let styles = super::facts::via_styles(&r.file, size, (from, to), n);
                let mut s = r.subject_net(Some(&via.net));
                s.kind = Some(crate::query::Kind::Via);
                s.layers = span.get(from..=to);
                s.via_styles = Some(&styles);
                in_rooms(&mut s, rooms.as_ref());
                r.via_styles_of(&s)
                    .and_then(|(styles, _)| {
                        styles
                            .iter()
                            .find(|st| st.holds(via.drill_nm, via.diameter_nm, from, to, n))
                            .and_then(|st| st.mask)
                    })
                    .unwrap_or_else(|| r.via_mask_of(&s).0)
            });
            // Its tenting is in its hash, so a class change never reuses a
            // stale piece.
            let h = hash_of(&[
                b"via",
                base,
                file,
                faults_of(&v.faults).as_bytes(),
                mask.name().as_bytes(),
            ]);
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            let diameters: Vec<i64> = (from..=to).map(|l| via.diameter_on(l, n)).collect();
            // ryueda 16.F: no copper where a back-drill strips the barrel.
            let drilled = via.backdrilled(n);
            let layers: Vec<Option<Arc<Shape>>> = diameters
                .iter()
                .enumerate()
                .map(|(k, d)| {
                    let l = from + k;
                    (!drilled.is_some_and(|(a, b)| (a..=b).contains(&l)))
                        .then(|| Arc::new(disc(at, *d)))
                })
                .collect();
            let mut piece = ObjShapes::default();
            for (k, layer) in super::stackup::names(n)[from..=to].iter().enumerate() {
                if let Some(s) = &layers[k] {
                    piece
                        .layers
                        .push((layer.clone(), format!("{board}:via/{vid}"), s.clone()));
                }
            }
            if mask == super::rules::ViaMask::Untented {
                let grow = open.map_or(0, |r| r.preset.mask_expansion_nm);
                // Its outer sides only: a blind via's other end is inside.
                for (side, l) in [("mask.top", 0usize), ("mask.bottom", n - 1)] {
                    if (from..=to).contains(&l) {
                        piece.layers.push((
                            side.to_owned(),
                            format!("{board}:via/{vid}"),
                            disc(at, via.diameter_on(l, n) + 2 * grow).into(),
                        ));
                    }
                }
            }
            piece.holes.push(HoleInfo {
                owner: format!("{board}:via/{vid}"),
                shape: HoleShape::Round {
                    at,
                    d: via.drill_nm,
                },
                plated: true,
                of: HoleOf::Via(vid.clone()),
                span: (from, to),
                backdrilled: via.backdrilled(n).zip(via.backdrill_drill_nm()),
            });
            piece.vias.push(ViaInfo {
                id: vid.clone(),
                from,
                to,
                net: via.net.clone(),
                at,
                drill_nm: via.drill_nm,
                diameter_nm: via.diameter_nm,
                shape: Arc::new(shape),
                locked: via.locked,
                layers,
                diameters,
                unused: via.unused,
                mask,
            });
            made(h, piece)
        }
        Obj::Hole(hid) => {
            let l = b.holes.get(hid)?;
            let (Ok(hole), true) = (&l.item, fine(&l.faults)) else {
                return None;
            };
            // A plated hole's ring is a pad of no part (#1383), opened by
            // the rules a hole matches (#1922), else by the preset.
            let rooms = open.and_then(|r| {
                let ring = disc(Point::new(hole.at[0], hole.at[1]), hole.pad_nm?);
                r.rooms(&ring, super::room::pad_sides(true, true))
            });
            let mask = open
                .and_then(|r| {
                    let info = hole_info(board, hid, hole, n);
                    let mut s = r.subject_hole(&info, hole.net.as_deref());
                    in_rooms(&mut s, rooms.as_ref());
                    if r.mask_none_of(&s) {
                        return Some(None);
                    }
                    r.mask_expansion_of(&s).map(|v| {
                        Some(super::opening::Change {
                            change_nm: v.value,
                            source: v.source,
                        })
                    })
                })
                .unwrap_or_else(|| {
                    Some(super::opening::Change {
                        change_nm: preset.mask_expansion_nm,
                        source: format!("preset:{}", preset.name),
                    })
                });
            // Where the rules speak of openings, the one it takes is in its
            // hash: its net may move to another class.
            let h = if open.is_some() {
                hash_of(&[
                    b"hole",
                    base,
                    file,
                    faults_of(&l.faults).as_bytes(),
                    format!("{mask:?}").as_bytes(),
                ])
            } else {
                hash(b"hole", &l.faults)
            };
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            let (info, ring, layers) = board_hole(board, hid, hole, mask.as_ref(), n);
            made(
                h,
                ObjShapes {
                    holes: vec![info],
                    pads: ring.into_iter().collect(),
                    layers,
                    ..ObjShapes::default()
                },
            )
        }
        Obj::Keepout(kid) => {
            let k = b.keepouts.get(kid)?;
            let (Ok(ko), true) = (&k.item, fine(&k.faults)) else {
                return None;
            };
            let c = super::outline::contour(&ko.contour).ok()?;
            let h = hash(b"keepout", &k.faults);
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            made(
                h,
                ObjShapes {
                    keepouts: vec![KeepoutInfo {
                        reference: format!("{board}:keepout/{kid}"),
                        part: None,
                        layers: ko.indices(n),
                        keeps: ko.keeps.clone(),
                        shape: Shape::regions(
                            Polarity::Positive,
                            [Region::solid(super::outline::ccw(c))],
                        ),
                        max_height_nm: ko.max_height_nm,
                        side: ko.side,
                    }],
                    ..ObjShapes::default()
                },
            )
        }
        Obj::Room(rid) => {
            let r = b.rooms.get(rid)?;
            let (Ok(room), true) = (&r.item, fine(&r.faults)) else {
                return None;
            };
            let info = room_info(b, rid, room)?;
            let h = hash(b"room", &r.faults);
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            made(
                h,
                ObjShapes {
                    rooms: vec![info],
                    ..ObjShapes::default()
                },
            )
        }
        Obj::Drawing(did) => {
            let d = b.drawings.get(did)?;
            let (Ok(g), true) = (&d.item, fine(&d.faults)) else {
                return None;
            };
            let h = hash(b"drawing", &d.faults);
            if let Some(piece) = kept(&h) {
                return Some((h, piece));
            }
            let (shape, missing) = super::drawing::shape(g)?;
            let mut piece = ObjShapes::default();
            if !missing.is_empty() {
                piece.notices.push(
                    Fault::warning(
                        Code::BoardTextMissingGlyph,
                        format!(
                            "drawing {did}'s text has characters the stroke font lacks: {}",
                            missing.iter().collect::<String>()
                        ),
                    )
                    .with("drawing", did.as_str()),
                );
            }
            let reference = format!("{board}:drawing/{did}");
            // On a copper layer it is copper of no net (ryueda 25.B).
            if let Some(layer) = super::drawing::copper(&g.layer).and_then(|l| l.index(n))
                && !shape.parts.is_empty()
            {
                piece.copper_graphics.push(CopperGraphicInfo {
                    reference: reference.clone(),
                    of: GraphicOf::Drawing(did.clone()),
                    layer,
                    shape: shape.clone(),
                });
            }
            piece
                .layers
                .push((g.layer.clone(), reference, Arc::new(shape)));
            made(h, piece)
        }
    }
}

/// Each object's shapes, in [`build`]'s order. Objects whose inputs hash
/// as they did in `prev` keep `prev`'s pieces (Task 4 of ryueda 7.E).
/// Where `prev` was built against this project's design, shared
/// ([`crate::project::Project::shares_design`]), and the same base, only
/// the objects whose files changed are looked at (ryueda 21.B, #1128).
pub fn pieces(p: &Project, b: &BoardFiles, prev: Option<&Pieces>) -> Result<Pieces> {
    let (file, preset, n) = base_of(p, b)?;
    let board = b.id.to_string();
    let json = |v: &dyn erased::Json| v.json();
    let base = hash_of(&[
        b"base",
        json(file).as_bytes(),
        json(&*preset).as_bytes(),
        n.to_string().as_bytes(),
        board.as_bytes(),
        openings_json(b).as_bytes(),
    ]);
    let prev = prev.filter(|p| p.base == base);
    if let Some(pr) = prev.filter(|x| x.design.as_ref().is_some_and(|d| d.holds(p))) {
        return carried(p, b, pr, &board, &preset, n);
    }
    let _st = crate::profile::stage("pieces.all");
    let (nl, occs) = occ::occurrences(p, &file.design)?;
    let open = opening_rules(p, b, &file.design, &preset, &nl, &occs);
    let net_names = std::sync::Arc::new(crate::netref::Index::of(&nl).names());
    let mut key = String::new();
    let placed: Vec<(&Occ, Place, &super::file::PartFields)> = occs
        .iter()
        .filter_map(|o| {
            let pl = b.placements.get(&o.reference)?.item.as_ref().ok()?;
            Some((o, place_of(pl), &pl.fields))
        })
        .collect();
    let mut footprints: BTreeMap<String, [u8; 32]> = BTreeMap::new();
    let hashed: Vec<[u8; 32]> = placed
        .iter()
        .map(|(o, _, _)| {
            let fp = match o.footprint {
                Some(_) => *footprints
                    .entry(o.footprint_ref.clone().unwrap_or_default())
                    .or_insert_with(|| footprint_hash(o)),
                None => footprint_hash(o),
            };
            let at = file_of(
                b,
                &mut key,
                super::file::PLACEMENTS,
                &super::file::placement_name(&o.reference),
            );
            placement_hash(&base, o, &at, &fp, open.as_ref())
        })
        .collect();
    let kept = |k: &Obj, h: &[u8; 32]| -> Option<std::sync::Arc<ObjShapes>> {
        let (g, piece) = prev?.by.get(k)?;
        (g == h).then(|| piece.clone())
    };
    let parts: Vec<std::sync::Arc<One>> = placed
        .par_iter()
        .zip(&hashed)
        .map(|((o, place, fields), h)| {
            kept(&Obj::Placement(o.reference.clone()), h).unwrap_or_else(|| {
                Arc::new(placement_piece(
                    &board,
                    o,
                    *place,
                    fields,
                    &preset,
                    n,
                    open.as_ref(),
                ))
            })
        })
        .collect();
    let mut by: BTreeMap<Obj, ([u8; 32], std::sync::Arc<ObjShapes>)> = BTreeMap::new();
    for (((o, _, _), one), h) in placed.iter().zip(parts).zip(hashed) {
        by.insert(Obj::Placement(o.reference.clone()), (h, one));
    }
    let files = b
        .tracks
        .keys()
        .map(|i| (Obj::Track(i.clone()), super::file::TRACKS))
        .chain(
            b.vias
                .keys()
                .map(|i| (Obj::Via(i.clone()), super::file::VIAS)),
        )
        .chain(
            b.holes
                .keys()
                .map(|i| (Obj::Hole(i.clone()), super::file::HOLES)),
        )
        .chain(
            b.keepouts
                .keys()
                .map(|i| (Obj::Keepout(i.clone()), super::file::KEEPOUTS)),
        )
        .chain(
            b.drawings
                .keys()
                .map(|i| (Obj::Drawing(i.clone()), super::file::DRAWINGS)),
        )
        .chain(
            b.rooms
                .keys()
                .map(|i| (Obj::Room(i.clone()), super::file::ROOMS)),
        );
    for (k, folder) in files {
        let stem = match &k {
            Obj::Track(i)
            | Obj::Via(i)
            | Obj::Hole(i)
            | Obj::Keepout(i)
            | Obj::Drawing(i)
            | Obj::Room(i) => i.as_str(),
            Obj::Placement(_) => unreachable!("files only"),
        };
        let at = file_of(b, &mut key, folder, stem);
        if let Some(e) = file_entry(&board, n, &preset, &base, b, &k, &at, prev, open.as_ref()) {
            by.insert(k, e);
        }
    }
    Ok(Pieces {
        base,
        by: by.into(),
        files: b.hashes.clone(),
        design: Some(crate::project::DesignToken::of(p)),
        net_names,
    })
}

/// [`pieces`] carried from `pr` to `b`: only the objects whose files'
/// hashes moved are looked at (ryueda 21.B, #1128); the design is the
/// one `pr` was built against, so no other object's inputs moved.
fn carried(
    p: &Project,
    b: &BoardFiles,
    pr: &Pieces,
    board: &str,
    preset: &preset::Preset,
    n: usize,
) -> Result<Pieces> {
    let _st = crate::profile::stage("pieces.carried");
    let mut out = pr.clone();
    out.files = b.hashes.clone();
    let changed = pr.files.changed(&b.hashes);
    let mut occs = None;
    let mut open: Option<Option<Openings>> = None;
    for rel in changed {
        let Some(k) = obj_of(&rel) else { continue };
        let file = b.hashes.get(rel.as_str()).copied().unwrap_or_default();
        // ryueda 16.B: the rules openings are built through, read once and
        // only when a placement, a via or a hole changed and the rules say
        // anything of openings.
        if matches!(k, Obj::Placement(_) | Obj::Via(_) | Obj::Hole(_)) && open.is_none() {
            let file_rules = b.rules.as_ref().and_then(|l| l.item.as_ref().ok());
            open = Some(match file_rules.filter(|f| super::rules::has_openings(f)) {
                Some(_) => {
                    let design = &b.board.item.as_ref().map_err(Clone::clone)?.design;
                    let (netlist, occs) = occ::occurrences(p, design)?;
                    let preset = std::sync::Arc::new(preset.clone());
                    opening_rules(p, b, design, &preset, &netlist, &occs)
                }
                None => None,
            });
        }
        let open = open.as_ref().and_then(Option::as_ref);
        let entry = match &k {
            Obj::Placement(r) => {
                if occs.is_none() {
                    let design = &b.board.item.as_ref().map_err(Clone::clone)?.design;
                    occs = Some(occ::occurrences(p, design)?.1);
                }
                let occs = occs.as_ref().expect("read");
                let o = occs
                    .binary_search_by(|o| o.reference.as_str().cmp(r))
                    .ok()
                    .map(|i| &occs[i]);
                let pl = b.placements.get(r).and_then(|l| l.item.as_ref().ok());
                match (o, pl) {
                    (Some(o), Some(pl)) => {
                        let h = placement_hash(&pr.base, o, &file, &footprint_hash(o), open);
                        let piece = match pr.by.get(&k) {
                            Some((g, piece)) if *g == h => piece.clone(),
                            _ => Arc::new(placement_piece(
                                board,
                                o,
                                place_of(pl),
                                &pl.fields,
                                preset,
                                n,
                                open,
                            )),
                        };
                        Some((h, piece))
                    }
                    _ => None,
                }
            }
            _ => file_entry(board, n, preset, &pr.base, b, &k, &file, Some(pr), open),
        };
        match entry {
            Some(e) => {
                out.by.insert(k, e);
            }
            None => {
                out.by.remove(&k);
            }
        }
    }
    Ok(out)
}

/// Unused copper left out (`flashed`): each via and pad whose rule
/// isn't `keep` loses its copper on the layers nothing of its net meets,
/// in `layers` and in the board's layer lists, before the pours fill.
/// It runs on the assembled shapes, not on cached pieces, so a track
/// edit judges its net's vias and pads again with no cache key of its
/// own.
fn flash(out: &mut BoardShapes, b: &BoardFiles, n: usize, reuse: Option<&FlashReuse>) {
    use crate::footprint::Unused;
    if out.vias.iter().all(|v| v.unused == Unused::Keep)
        && out.pads.iter().all(|p| p.unused == Unused::Keep)
    {
        return;
    }
    let outline_shape = out.outline.clone();
    let make = || {
        let outline = super::pour::flat(&outline_shape);
        b.pours
            .values()
            .filter(|l| fine(&l.faults))
            .filter_map(|l| l.item.as_ref().ok())
            .filter_map(|p| {
                Some((
                    p.layer.index(n)?,
                    p.net.clone(),
                    super::pour::boundary(p, &outline),
                ))
            })
            .collect()
    };
    let pours: Vec<(usize, String, ryu_copper::poly::Polygons)> =
        if reuse.is_some() { Vec::new() } else { make() };
    // With a reuse, the pours' outlines are made only if some via or pad
    // is judged again.
    let lazy = std::cell::OnceCell::new();
    let pours_of = || -> &[(usize, String, ryu_copper::poly::Polygons)] {
        if reuse.is_some() {
            lazy.get_or_init(make)
        } else {
            &pours
        }
    };
    flash_with(out, &pours_of, n, reuse);
}

/// What an edit's [`flash`] reuses (ryueda 25.A): each via's and pad's
/// verdicts before the edit, the layers it left out of each (none for one
/// it left whole), and where the edit's copper lay. A via or pad no box
/// of the edit comes near, on a board whose pours' files held, keeps its
/// verdicts: what [`flashed`] reads of it (its copper, its net, its net's
/// tracks touching it, its net's pours' outlines) is as it was.
struct FlashReuse<'a> {
    before: std::collections::HashMap<&'a FlashKey, Vec<&'a str>>,
    reached: &'a [super::pour::Reached],
}

impl FlashReuse<'_> {
    /// The layers `key`'s copper was left out of, if its verdicts stand:
    /// no box of the edit meets `bounds` grown by [`REACH_MARGIN_NM`].
    fn standing(&self, key: &FlashKey, bounds: Option<ryu_board::geom::Rect>) -> Option<&[&str]> {
        let b = bounds?;
        let g = REACH_MARGIN_NM;
        // One with no box is a keepout: no verdict turns on those.
        let near = self.reached.iter().filter_map(|x| x.rect).any(|r| {
            r.min.x - g <= b.max.x
                && r.max.x + g >= b.min.x
                && r.min.y - g <= b.max.y
                && r.max.y + g >= b.min.y
        });
        if near {
            return None;
        }
        Some(self.before.get(key).map_or(&[][..], Vec::as_slice))
    }
}

/// The box of a via's or pad's copper on every layer it has.
fn copper_box<'a>(
    first: &Shape,
    layers: impl Iterator<Item = &'a Option<Arc<Shape>>>,
) -> Option<ryu_board::geom::Rect> {
    let mut b = first.bounds()?;
    for s in layers.flatten() {
        b = b.union(s.bounds()?);
    }
    Some(b)
}

/// [`flash`] over the pours' outlines given, by layer and net, reusing
/// the verdicts `reuse` says stand.
fn flash_with<'p>(
    out: &mut BoardShapes,
    pours: &dyn Fn() -> &'p [(usize, String, ryu_copper::poly::Polygons)],
    n: usize,
    reuse: Option<&FlashReuse>,
) {
    use crate::footprint::Unused;
    let names = super::stackup::names(n);
    let tracks = &out.tracks;
    let reach_cell = std::cell::OnceCell::new();
    let reach = || -> &Vec<Reach> {
        reach_cell.get_or_init(|| {
            tracks
                .iter()
                .filter_map(|t| {
                    Some(Reach::new(
                        t.layer.index(n)?,
                        t.net.clone(),
                        t.shape.clone(),
                    ))
                })
                .collect()
        })
    };
    // Whether each via's and pad's verdicts stand, asked apart from the
    // rest since none turns on another: most do after an edit.
    let via_stands: Vec<Option<&[&str]>> = match reuse {
        None => vec![None; out.vias.len()],
        Some(r) => out
            .vias
            .par_iter()
            .map(|v| {
                if v.unused == Unused::Keep {
                    return None;
                }
                r.standing(
                    &FlashKey::Via(v.id.clone()),
                    copper_box(&v.shape, v.layers.iter()),
                )
            })
            .collect(),
    };
    let mut gone: Vec<(String, String, Arc<Shape>, Slot, FlashKey)> = Vec::new();
    for (vi, v) in out
        .vias
        .iter_mut()
        .enumerate()
        .filter(|(_, v)| v.unused != Unused::Keep)
    {
        let (from, to) = (v.from, v.to);
        let standing = via_stands[vi];
        for (k, name) in names[from..=to].iter().enumerate() {
            let l = from + k;
            let Some(s) = v.layers[k].clone() else {
                continue;
            };
            let off = match &standing {
                Some(off) => off.contains(&name.as_str()),
                None => !flashed(
                    v.unused,
                    l,
                    (v.from, v.to),
                    &s,
                    Some(&v.net),
                    reach(),
                    pours(),
                    v.at,
                ),
            };
            if off {
                v.layers[k] = None;
                gone.push((
                    name.clone(),
                    format!("{}:via/{}", out.id, v.id),
                    s,
                    Slot::Via(vi, k),
                    FlashKey::Via(v.id.clone()),
                ));
            }
        }
    }
    for (pi, p) in out
        .pads
        .iter_mut()
        .enumerate()
        .filter(|(_, p)| p.unused != Unused::Keep)
    {
        // Its copper sits in the layer lists under its occurrence; a
        // plated hole's ring under the hole (#1383).
        let owner = if p.hole.is_some() {
            p.reference.clone()
        } else {
            p.reference
                .rsplit_once('/')
                .map_or(String::new(), |(o, _)| o.to_owned())
        };
        let key = FlashKey::Pad(
            p.occurrence.clone(),
            p.pad.clone(),
            p.hole.clone(),
            p.reference.clone(),
        );
        let standing = reuse.and_then(|r| r.standing(&key, copper_box(&p.copper, p.layers.iter())));
        for (l, name) in names.iter().enumerate() {
            let Some(s) = p.layers[l].clone() else {
                continue;
            };
            let off = match &standing {
                Some(off) => off.contains(&name.as_str()),
                None => !flashed(
                    p.unused,
                    l,
                    (0, n - 1),
                    &s,
                    p.net.as_deref(),
                    reach(),
                    pours(),
                    p.at,
                ),
            };
            if off {
                p.layers[l] = None;
                gone.push((
                    name.clone(),
                    owner.clone(),
                    s,
                    Slot::Pad(pi, l),
                    key.clone(),
                ));
            }
        }
    }
    // Each entry's place in its list as it stands, the first equal one
    // not already taken, then all taken off from the back, so
    // [`unflash`] can put each back where it was.
    let _place = crate::profile::stage("flash.place");
    // The layers don't turn on one another, so each is searched and cut
    // apart.
    let mut on: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (g, (layer, ..)) in gone.iter().enumerate() {
        on.entry(layer.as_str()).or_default().push(g);
    }
    let at: Vec<(usize, usize)> = out
        .layers
        .par_iter_mut()
        .filter_map(|(layer, list)| Some((on.get(layer.as_str())?, list)))
        .flat_map_iter(|(mine, list)| take_off(list, mine, &gone))
        .collect();
    drop(on);
    let mut index: Vec<Option<usize>> = vec![None; gone.len()];
    for (g, i) in at {
        index[g] = Some(i);
    }
    for ((layer, owner, shape, slot, key), index) in gone.into_iter().zip(index) {
        let Some(index) = index else { continue };
        out.flashed_off.push(FlashedOff {
            layer,
            index,
            owner,
            shape,
            slot,
            key,
        });
    }
}

/// Takes the entries `mine` of `gone` off their layer's list: each the
/// first equal one not already taken. Each one's place in `gone`, and
/// where it stood in the list before any was taken.
fn take_off(
    list: &mut Vec<(String, Arc<Shape>)>,
    mine: &[usize],
    gone: &[(String, String, Arc<Shape>, Slot, FlashKey)],
) -> Vec<(usize, usize)> {
    // The entries by owner: an owner's few are searched, not the list.
    let mut by: std::collections::HashMap<&str, Vec<usize>> = mine
        .iter()
        .map(|&g| (gone[g].1.as_str(), Vec::new()))
        .collect();
    for (i, (o, _)) in list.iter().enumerate() {
        if let Some(at) = by.get_mut(o.as_str()) {
            at.push(i);
        }
    }
    let mut taken = vec![false; list.len()];
    let mut found = Vec::with_capacity(mine.len());
    for &g in mine {
        let (_, owner, shape, ..) = &gone[g];
        let at = by[owner.as_str()]
            .iter()
            .copied()
            .find(|&i| !taken[i] && (Arc::ptr_eq(&list[i].1, shape) || list[i].1 == *shape));
        if let Some(i) = at {
            taken[i] = true;
            found.push((g, i));
        }
    }
    let mut taken = taken.into_iter();
    list.retain(|_| !taken.next().unwrap_or(false));
    found
}

/// [`flash`] undone (ryueda 25.A): every entry it left out put back where
/// it stood in its layer's list (after the pours' regions at the head,
/// when they're there), and each via's and pad's slot given its copper
/// again. The shapes are then their pieces' as concatenated.
pub(crate) fn unflash(out: &mut BoardShapes) {
    let names = super::stackup::names(out.n());
    let mut heads: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &out.pours {
        if let Some(name) = names.get(f.layer) {
            *heads.entry(name.as_str()).or_default() += f.regions.len();
        }
    }
    let mut off: BTreeMap<String, Vec<FlashedOff>> = BTreeMap::new();
    for f in std::mem::take(&mut out.flashed_off) {
        match f.slot {
            Slot::Via(i, k) => {
                if let Some(slot) = out.vias.get_mut(i).and_then(|v| v.layers.get_mut(k)) {
                    *slot = Some(f.shape.clone());
                }
            }
            Slot::Pad(i, l) => {
                if let Some(slot) = out.pads.get_mut(i).and_then(|p| p.layers.get_mut(l)) {
                    *slot = Some(f.shape.clone());
                }
            }
        }
        if !out.layers.contains_key(&f.layer) {
            out.layers.insert(f.layer.clone(), Vec::new());
        }
        off.entry(f.layer.clone()).or_default().push(f);
    }
    // Each layer's list in one walk, the layers apart.
    let lists: Vec<_> = out
        .layers
        .iter_mut()
        .filter_map(|(name, list)| {
            let head = heads.get(name.as_str()).copied().unwrap_or(0);
            Some((off.remove(name)?, head, list))
        })
        .collect();
    lists.into_par_iter().for_each(|(mut off, head, list)| {
        off.sort_by_key(|f| f.index);
        let mut old = std::mem::take(list).into_iter();
        let mut all = Vec::with_capacity(old.len() + off.len());
        for f in off {
            let short = (head + f.index).saturating_sub(all.len());
            all.extend(old.by_ref().take(short));
            all.push((f.owner, f.shape));
        }
        all.extend(old);
        *list = all;
    });
}

/// The board's shapes from its pieces, in their order, its pours filled
/// around them (`prev_pours`, the last fills, for Task 17's reuse) and put
/// first on their layers, and its outline.
pub fn assemble(
    p: &Project,
    b: &BoardFiles,
    ps: &Pieces,
    prev_pours: &[super::pour::PourInfo],
) -> Result<BoardShapes> {
    let (file, preset, n) = base_of(p, b)?;
    let board = b.id.to_string();
    let mut out = BoardShapes {
        copper_layers: n,
        name: file.name.clone(),
        id: board,
        net_names: ps.net_names.clone(),
        ..BoardShapes::default()
    };
    let mut notices = Vec::new();
    let concat = crate::profile::stage("assemble.concat");
    for (_, piece) in ps.by.values() {
        for (layer, owner, s) in &piece.layers {
            match out.layers.get_mut(layer.as_str()) {
                Some(v) => v.push((owner.clone(), s.clone())),
                None => {
                    out.layers
                        .insert(layer.clone(), vec![(owner.clone(), s.clone())]);
                }
            }
        }
        out.holes.extend(piece.holes.iter().cloned());
        out.pads.extend(piece.pads.iter().cloned());
        out.tracks.extend(piece.tracks.iter().cloned());
        out.vias.extend(piece.vias.iter().cloned());
        out.courtyards.extend(piece.courtyards.iter().cloned());
        out.designators.extend(piece.designators.iter().cloned());
        out.keepouts.extend(piece.keepouts.iter().cloned());
        out.rooms.extend(piece.rooms.iter().cloned());
        out.copper_graphics
            .extend(piece.copper_graphics.iter().cloned());
        out.ties.extend(piece.ties.iter().cloned());
        notices.extend(piece.notices.iter().cloned());
    }
    drop(concat);
    finish(
        p, b, ps, prev_pours, file, &preset, n, out, notices, None, None, None,
    )
}

/// What an edit already has of the board it assembles (ryueda 25.A): its
/// rules, while `live::rules_key` holds, and its outline.
pub struct Held {
    pub rules: super::rules::Rules,
    pub outline: Effective,
}

/// The outline [`assemble`] would give `ps`.
pub fn outline_of(p: &Project, b: &BoardFiles, ps: &Pieces) -> Result<Effective> {
    let (file, _, _) = base_of(p, b)?;
    Ok(effective(file, &cuts_of(ps)))
}

fn cuts_of(ps: &Pieces) -> Vec<(String, Region)> {
    ps.by
        .values()
        .flat_map(|(_, piece)| piece.cuts.iter().cloned())
        .collect()
}

/// How many entries each piece of a chunk adds to each of the shapes'
/// lists (21.C, #1130): a chunk kept whole moves this many of each.
#[derive(Clone, Debug, Default, PartialEq)]
struct Counts {
    holes: usize,
    pads: usize,
    tracks: usize,
    vias: usize,
    courtyards: usize,
    designators: usize,
    keepouts: usize,
    rooms: usize,
    copper_graphics: usize,
    ties: usize,
    notices: usize,
    /// By layer name, in name order.
    layers: Vec<(String, usize)>,
}

impl Counts {
    fn of<'a>(pieces: impl Iterator<Item = &'a ObjShapes>) -> Counts {
        let mut c = Counts::default();
        let mut layers: BTreeMap<&str, usize> = BTreeMap::new();
        for x in pieces {
            c.holes += x.holes.len();
            c.pads += x.pads.len();
            c.tracks += x.tracks.len();
            c.vias += x.vias.len();
            c.courtyards += x.courtyards.len();
            c.designators += x.designators.len();
            c.keepouts += x.keepouts.len();
            c.rooms += x.rooms.len();
            c.copper_graphics += x.copper_graphics.len();
            c.ties += x.ties.len();
            c.notices += x.notices.len();
            for (l, _, _) in &x.layers {
                *layers.entry(l.as_str()).or_default() += 1;
            }
        }
        c.layers = layers.into_iter().map(|(l, n)| (l.to_owned(), n)).collect();
        c
    }
}

type PieceChunk = crate::pmap::Chunk<Obj, ([u8; 32], Arc<ObjShapes>)>;

/// The pieces' chunks with their [`Counts`] (21.C): held beside the
/// pieces they were counted from, and read only while every chunk is
/// that very chunk.
#[derive(Clone, Debug, Default)]
pub struct Spans(Vec<(PieceChunk, Counts)>);

impl Spans {
    /// Every chunk of `ps` counted.
    pub fn of(ps: &Pieces) -> Spans {
        Spans(
            ps.by
                .chunks()
                .map(|c| {
                    let n = Counts::of(c.values().map(|(_, x)| &**x));
                    (c, n)
                })
                .collect(),
        )
    }

    #[cfg(test)]
    fn counts(&self) -> Vec<Counts> {
        self.0.iter().map(|(_, n)| n.clone()).collect()
    }

    /// Whether these are `ps`'s chunks, each the same one.
    pub(crate) fn fits(&self, ps: &Pieces) -> bool {
        self.0.len() == ps.by.chunks().len()
            && self
                .0
                .iter()
                .zip(ps.by.chunks())
                .all(|((c, _), d)| c.ptr_eq(&d))
    }

    /// These spans for `now`, whose keys and hashes are `was`'s (a write
    /// that changed nothing a piece is built from): the same counts on
    /// `now`'s chunks, else none.
    pub fn carried(&self, was: &Pieces, now: &Pieces) -> Spans {
        let chunks: Vec<PieceChunk> = now.by.chunks().collect();
        if !self.fits(was) || chunks.len() != self.0.len() {
            return Spans::default();
        }
        Spans(
            chunks
                .into_iter()
                .zip(&self.0)
                .map(|(c, (_, n))| (c, n.clone()))
                .collect(),
        )
    }
}

/// What an object, or a chunk of them, adds to the old shapes and the
/// new, in the pieces' order: kept (its hash held), dropped or added.
enum Step<'a> {
    /// A chunk both pieces share: this many of each list moved.
    Chunk(&'a Counts),
    Keep(&'a ObjShapes),
    Drop(&'a ObjShapes),
    Add(&'a ObjShapes),
}

/// The steps from `was` to `now`, by [`crate::pmap::PMap::walk`]: a
/// chunk both share is one step, read from `spans` (`was`'s).
fn steps<'a>(was: &'a Pieces, now: &'a Pieces, spans: &'a Spans) -> Vec<Step<'a>> {
    use crate::pmap::Walk;
    let mut out = Vec::new();
    for w in was.by.walk(&now.by) {
        match w {
            Walk::Shared(i, _) => out.push(Step::Chunk(&spans.0[i].1)),
            Walk::Entry(_, Some((g, x)), Some((h, y))) => {
                if g == h {
                    out.push(Step::Keep(x));
                } else {
                    out.push(Step::Drop(x));
                    out.push(Step::Add(y));
                }
            }
            Walk::Entry(_, Some((_, x)), None) => out.push(Step::Drop(x)),
            Walk::Entry(_, None, Some((_, y))) => out.push(Step::Add(y)),
            Walk::Entry(_, None, None) => {}
        }
    }
    out
}

/// Edits of a concatenation, in order: where in the old one, how many
/// old entries go, and the new ones that take their place.
type Edits<T> = Vec<(usize, usize, Vec<T>)>;

/// An edit at `at`, joined to the last when it starts where that ends (a
/// changed object's drop and add are one edit).
fn push_edit<T>(edits: &mut Edits<T>, at: usize, gone: usize, new: &[T])
where
    T: Clone,
{
    if gone == 0 && new.is_empty() {
        return;
    }
    if let Some(last) = edits.last_mut().filter(|l| l.0 + l.1 == at) {
        last.1 += gone;
        last.2.extend_from_slice(new);
        return;
    }
    edits.push((at, gone, new.to_vec()));
}

/// `old` cut to its first `end` entries and edited (21.C, #1130): a few
/// edits splice it in place, from the back, so what they don't reach
/// stays where it is; many build it again in one pass.
fn splice_all<T>(mut old: Vec<T>, end: usize, edits: Edits<T>) -> Vec<T> {
    old.truncate(end);
    if edits.len() <= 16 {
        for (at, gone, new) in edits.into_iter().rev() {
            old.splice(at..at + gone, new);
        }
        return old;
    }
    let mut out = Vec::with_capacity(old.len());
    let mut it = old.into_iter();
    let mut pos = 0;
    for (at, gone, new) in edits {
        out.extend(it.by_ref().take(at - pos));
        if gone > 0 {
            it.nth(gone - 1);
        }
        out.extend(new);
        pos = at + gone;
    }
    out.extend(it);
    out
}

/// `old`, a concatenation of the old pieces' `field`s, edited to the new
/// pieces': kept spans stay, dropped ones go, added ones are cloned in.
/// What follows the last piece's span (`old`'s tail) is dropped.
fn edit_field<T: Clone>(
    old: Vec<T>,
    steps: &[Step],
    count: impl Fn(&Counts) -> usize,
    field: impl Fn(&ObjShapes) -> &[T],
) -> Vec<T> {
    let mut pos = 0;
    let mut edits: Edits<T> = Vec::new();
    for st in steps {
        match st {
            Step::Chunk(c) => pos += count(c),
            Step::Keep(x) => pos += field(x).len(),
            Step::Drop(x) => {
                let n = field(x).len();
                push_edit(&mut edits, pos, n, &[]);
                pos += n;
            }
            Step::Add(y) => push_edit(&mut edits, pos, 0, field(y)),
        }
    }
    splice_all(old, pos, edits)
}

/// [`assemble`]`(p, b, now, &old.pours)`, built from `old`, the shapes
/// [`assemble`] gave `was` (21.C, #1130): each chunk of pieces both
/// share, and each object whose hash held, moves its entries over, so the
/// cost is in what changed. `spans` are `was`'s chunks counted, made
/// again when they aren't. Gives the old shapes' pours back too, for the
/// caller's delta and dirty set, and `now`'s spans. Not for boards that
/// leave unused copper out: `flash` there edits other objects' copper.
pub fn assemble_edit(
    p: &Project,
    b: &BoardFiles,
    was: &Pieces,
    now: &Pieces,
    old: BoardShapes,
    spans: &Spans,
) -> Result<(BoardShapes, Vec<super::pour::PourInfo>, Spans)> {
    assemble_edit_with(p, b, was, now, old, spans, None)
        .map(|(s, pours, spans, _)| (s, pours, spans))
}

/// A via or pad whose copper [`flash`] gave other layers after an edit
/// than before it (ryueda 25.A): its owner, its reference in the layout
/// (a via's ID, or a pad's occurrence and name), and the box of its copper.
#[derive(Clone, Debug, PartialEq)]
pub struct Reflashed {
    pub obj: Obj,
    /// As findings name it: `<board>:via/<id>`, or the pad's reference.
    pub reference: String,
    pub via: Option<crate::id::Id>,
    pub pad: Option<(String, String)>,
    pub bounds: Option<ryu_board::geom::Rect>,
}

/// [`assemble_edit`], also naming each via and pad present before and
/// after whose flashed layers moved (ryueda 25.A): on a board that leaves
/// unused copper out, an edit's copper can flash another object's, and
/// that object's copper changed too.
pub fn assemble_edit_with(
    p: &Project,
    b: &BoardFiles,
    was: &Pieces,
    now: &Pieces,
    mut old: BoardShapes,
    spans: &Spans,
    held: Option<Held>,
) -> Result<(
    BoardShapes,
    Vec<super::pour::PourInfo>,
    Spans,
    Vec<Reflashed>,
)> {
    let (file, preset, n) = base_of(p, b)?;
    // The lists are spliced as the pieces hold them: what flash left out
    // goes back first, and finish flashes the result again.
    let before: Vec<(FlashKey, String, Arc<Shape>)> = old
        .flashed_off
        .iter()
        .map(|f| (f.key.clone(), f.layer.clone(), f.shape.clone()))
        .collect();
    let st = crate::profile::stage("assemble.unflash");
    unflash(&mut old);
    drop(st);
    let concat = crate::profile::stage("assemble.concat");
    let made;
    let spans = if spans.fits(was) {
        spans
    } else {
        let _s = crate::profile::stage("assemble.spans");
        made = Spans::of(was);
        &made
    };
    let steps = steps(was, now, spans);
    // The pours' regions lie first on their layers: off, by count.
    let names = super::stackup::names(n);
    let mut under: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &old.pours {
        *under.entry(names[f.layer].as_str()).or_default() += f.regions.len();
    }
    for (name, k) in under {
        if let Some(v) = old.layers.get_mut(name) {
            v.drain(..k.min(v.len()));
        }
    }
    // Each layer's list, edited where the changed pieces' entries lie.
    struct Lane {
        name: String,
        old: Vec<(String, Arc<Shape>)>,
        pos: usize,
        edits: Edits<(String, Arc<Shape>)>,
    }
    let mut lanes: Vec<Lane> = std::mem::take(&mut old.layers)
        .into_iter()
        .map(|(name, old)| Lane {
            name,
            old,
            pos: 0,
            edits: Vec::new(),
        })
        .collect();
    let lane = |lanes: &mut Vec<Lane>, name: &str| -> usize {
        match lanes.iter().position(|l| l.name == name) {
            Some(i) => i,
            None => {
                lanes.push(Lane {
                    name: name.to_owned(),
                    old: Vec::new(),
                    pos: 0,
                    edits: Vec::new(),
                });
                lanes.len() - 1
            }
        }
    };
    for st in &steps {
        match st {
            Step::Chunk(c) => {
                for (layer, k) in &c.layers {
                    let i = lane(&mut lanes, layer);
                    lanes[i].pos += k;
                }
            }
            Step::Keep(x) => {
                for (layer, _, _) in &x.layers {
                    let i = lane(&mut lanes, layer);
                    lanes[i].pos += 1;
                }
            }
            Step::Drop(x) => {
                for (layer, _, _) in &x.layers {
                    let i = lane(&mut lanes, layer);
                    let l = &mut lanes[i];
                    push_edit(&mut l.edits, l.pos, 1, &[]);
                    l.pos += 1;
                }
            }
            Step::Add(y) => {
                for (layer, owner, s) in &y.layers {
                    let i = lane(&mut lanes, layer);
                    let l = &mut lanes[i];
                    push_edit(&mut l.edits, l.pos, 0, &[(owner.clone(), s.clone())]);
                }
            }
        }
    }
    type Lanes = Vec<(String, Vec<(String, Arc<Shape>)>)>;
    let lanes: Lanes = lanes
        .into_iter()
        .map(|l| (l.name, splice_all(l.old, l.pos, l.edits)))
        .collect();
    let pours = std::mem::take(&mut old.pours);
    macro_rules! edit {
        ($f:ident) => {
            edit_field(std::mem::take(&mut old.$f), &steps, |c| c.$f, |x| &x.$f)
        };
    }
    let out = BoardShapes {
        layers: lanes.into_iter().filter(|(_, v)| !v.is_empty()).collect(),
        holes: edit!(holes),
        pads: edit!(pads),
        tracks: edit!(tracks),
        vias: edit!(vias),
        courtyards: edit!(courtyards),
        designators: edit!(designators),
        keepouts: edit!(keepouts),
        rooms: edit!(rooms),
        copper_graphics: edit!(copper_graphics),
        ties: edit!(ties),
        copper_layers: n,
        name: file.name.clone(),
        id: b.id.to_string(),
        net_names: now.net_names.clone(),
        ..BoardShapes::default()
    };
    // The outline's notices follow the pieces': off with the tail.
    let notices = edit!(notices);
    // `now`'s spans: the shared chunks' counts, the rest counted.
    let mut shared: Vec<Option<usize>> = vec![None; now.by.chunks().len()];
    for w in was.by.walk(&now.by) {
        if let crate::pmap::Walk::Shared(i, j) = w {
            shared[j] = Some(i);
        }
    }
    let next = Spans(
        now.by
            .chunks()
            .zip(shared)
            .map(|(c, s)| {
                let n = match s {
                    Some(i) => spans.0[i].1.clone(),
                    None => Counts::of(c.values().map(|(_, x)| &**x)),
                };
                (c, n)
            })
            .collect(),
    );
    drop(concat);
    // Where the edit's copper lay, before and after (ryueda 25.A): a pour
    // none of it comes near is kept whole. The copper flash takes off or
    // gives back is added below, once flashed.
    let mut reached: Option<Vec<super::pour::Reached>> = Some(Vec::new());
    // A room's edit may move what any pour keeps from (#2216).
    let by_rooms = (b.rules.as_ref())
        .and_then(|l| l.item.as_ref().ok())
        .is_some_and(super::rules::fill_asks_rooms);
    for st in &steps {
        if let (Step::Drop(x) | Step::Add(x), Some(r)) = (st, reached.as_mut()) {
            if by_rooms && !x.rooms.is_empty() {
                reached = None;
                continue;
            }
            match reached_of(x, n) {
                Some(more) => r.extend(more),
                None => reached = None,
            }
        }
    }
    let out = finish(
        p,
        b,
        now,
        &pours,
        file,
        &preset,
        n,
        out,
        notices,
        Some(&|out: &BoardShapes| {
            let mut r = reached.clone()?;
            let again = reflashed(&out.id, &before, &out.flashed_off);
            for x in &again {
                r.push(super::pour::Reached {
                    rect: Some(x.bounds?),
                    layer: None,
                    by: ryu_copper::fill::TILE,
                });
            }
            Some(r)
        }),
        Some(FlashEdit {
            before: &before,
            reached: reached.as_deref(),
        }),
        held,
    )?;
    let reflashed = reflashed(&out.id, &before, &out.flashed_off);
    Ok((out, pours, next, reflashed))
}

/// What an edit hands [`finish`] for [`flash`] (ryueda 25.A): the old
/// shapes' flashed-off entries, and where the edit's copper lay (`None`:
/// copper of no box, so every verdict is judged again).
#[derive(Clone, Copy)]
struct FlashEdit<'a> {
    before: &'a [(FlashKey, String, Arc<Shape>)],
    reached: Option<&'a [super::pour::Reached]>,
}

/// Where an edit's copper lay, read from the shapes flash made (ryueda
/// 25.A): what [`finish`] hands the pours' fill.
type ReachOf<'a> = &'a dyn Fn(&BoardShapes) -> Option<Vec<super::pour::Reached>>;

/// Every box of a changed object's copper, holes and keepouts: what a
/// pour's fill reads of it (ryueda 25.A), each on its copper layer where
/// it has one, else on all. `None` when some has no box: then every pour
/// refills.
fn reached_of(o: &ObjShapes, n: usize) -> Option<Vec<super::pour::Reached>> {
    use super::pour::Reached;
    let mut out = Vec::new();
    let mut put = |b: Option<ryu_board::geom::Rect>, layer: Option<usize>, by| -> Option<()> {
        out.push(Reached {
            rect: Some(b?),
            layer,
            by,
        });
        Some(())
    };
    for x in &o.pads {
        let own = x.thermal.map_or(0, |(gap, spoke)| {
            super::pour::reach(gap.max(0)) + spoke.max(0)
        });
        let by = own + ryu_copper::fill::TILE;
        put(x.copper.bounds(), None, by)?;
        for s in x.layers.iter().flatten() {
            put(s.bounds(), None, by)?;
        }
    }
    for x in &o.vias {
        put(x.shape.bounds(), None, ryu_copper::fill::TILE)?;
        for s in x.layers.iter().flatten() {
            put(s.bounds(), None, ryu_copper::fill::TILE)?;
        }
    }
    for x in &o.tracks {
        put(x.shape.bounds(), x.layer.index(n), 0)?;
    }
    for x in &o.holes {
        let r = match x.shape {
            HoleShape::Round { at, d } => ryu_board::geom::Rect::new(
                ryu_board::geom::Point::new(at.x - d, at.y - d),
                ryu_board::geom::Point::new(at.x + d, at.y + d),
            ),
            HoleShape::Slot { a, b, d } => ryu_board::geom::Rect::new(
                ryu_board::geom::Point::new(a.x.min(b.x) - d, a.y.min(b.y) - d),
                ryu_board::geom::Point::new(a.x.max(b.x) + d, a.y.max(b.y) + d),
            ),
        };
        put(Some(r), None, 0)?;
    }
    for x in &o.copper_graphics {
        put(x.shape.bounds(), Some(x.layer), 0)?;
    }
    // A keepout cuts every pour of its layers, however far.
    out.extend(o.keepouts.iter().flat_map(|x| {
        x.layers.iter().map(|&l| Reached {
            rect: None,
            layer: Some(l),
            by: 0,
        })
    }));
    Some(out)
}

/// The vias and pads whose flashed layers differ between `old` and
/// `new`, shapes of one board (ryueda 25.A): what an edit assembled
/// whole re-flashed.
pub fn reflashed_between(old: &BoardShapes, new: &BoardShapes) -> Vec<Reflashed> {
    let before: Vec<(FlashKey, String, Arc<Shape>)> = old
        .flashed_off
        .iter()
        .map(|f| (f.key.clone(), f.layer.clone(), f.shape.clone()))
        .collect();
    reflashed(&new.id, &before, &new.flashed_off)
}

/// The vias and pads whose copper [`flash`] left out on other layers
/// after an edit than before it (`before`: the old shapes' entries), each
/// once, with the box of the copper that came or went.
fn reflashed(
    board: &str,
    before: &[(FlashKey, String, Arc<Shape>)],
    after: &[FlashedOff],
) -> Vec<Reflashed> {
    let was: std::collections::BTreeSet<(&FlashKey, &str)> =
        before.iter().map(|(k, l, _)| (k, l.as_str())).collect();
    let now: std::collections::BTreeSet<(&FlashKey, &str)> =
        after.iter().map(|f| (&f.key, f.layer.as_str())).collect();
    let mut moved: BTreeMap<&FlashKey, Option<ryu_board::geom::Rect>> = BTreeMap::new();
    let shapes = before
        .iter()
        .map(|(k, l, s)| (k, l.as_str(), s))
        .chain(after.iter().map(|f| (&f.key, f.layer.as_str(), &f.shape)));
    for (k, l, s) in shapes {
        if was.contains(&(k, l)) == now.contains(&(k, l)) {
            continue;
        }
        let b = moved.entry(k).or_insert(None);
        *b = match (*b, s.bounds()) {
            (Some(x), Some(y)) => Some(x.union(y)),
            (x, y) => x.or(y),
        };
    }
    moved
        .into_iter()
        .map(|(k, bounds)| match k {
            FlashKey::Via(id) => Reflashed {
                obj: Obj::Via(id.clone()),
                reference: format!("{board}:via/{id}"),
                via: Some(id.clone()),
                pad: None,
                bounds,
            },
            FlashKey::Pad(occ, pad, hole, reference) => Reflashed {
                obj: match hole {
                    Some(id) => Obj::Hole(id.clone()),
                    None => Obj::Placement(occ.clone()),
                },
                reference: reference.clone(),
                via: None,
                pad: Some((occ.clone(), pad.clone())),
                bounds,
            },
        })
        .collect()
}

/// What [`assemble`] and [`assemble_edit`] do after the concatenation:
/// the outline, flashed copper, the pours filled and put under, the
/// notices.
#[allow(clippy::too_many_arguments)]
fn finish(
    p: &Project,
    b: &BoardFiles,
    ps: &Pieces,
    prev_pours: &[super::pour::PourInfo],
    file: &Board,
    preset: &Arc<preset::Preset>,
    n: usize,
    mut out: BoardShapes,
    mut notices: Vec<Fault>,
    reached: Option<ReachOf<'_>>,
    edit: Option<FlashEdit<'_>>,
    held: Option<Held>,
) -> Result<BoardShapes> {
    let board = out.id.clone();
    // The effective outline (ryueda 9.A), before the pours that fill it.
    let st = crate::profile::stage("assemble.outline");
    let (outline, rules) = match held {
        Some(h) => (Some(h.outline), Some(h.rules)),
        None => (None, None),
    };
    let eff = outline.unwrap_or_else(|| effective(file, &cuts_of(ps)));
    drop(st);
    out.outline = eff.region;
    out.edges = eff.edges;
    notices.extend(eff.notices);
    let pours: Vec<(crate::id::Id, super::pour::Pour)> = b
        .pours
        .iter()
        .filter(|(_, l)| fine(&l.faults))
        .filter_map(|(id, l)| Some((id.clone(), l.item.as_ref().ok()?.clone())))
        .collect();
    let st = crate::profile::stage("assemble.rules");
    let rules = if b.pours.is_empty() {
        None
    } else {
        Some(match rules {
            Some(r) => r,
            None => super::rules::of(p, b)?,
        })
    };
    drop(st);
    // An edit's flash keeps the verdicts no box of it came near, while
    // every pour's file and rules held (ryueda 25.A): the pours'
    // outlines are what flash reads of them.
    let pours_held = || {
        let on: Vec<_> = pours
            .iter()
            .filter_map(|(id, x)| Some((id, x, x.layer.index(n)?)))
            .collect();
        on.len() == prev_pours.len()
            && on.iter().all(|(id, x, l)| {
                prev_pours.iter().any(|y| {
                    &y.id == *id
                        && y.layer == *l
                        && rules
                            .as_ref()
                            .is_some_and(|r| y.source == super::pour::source_of(x, &r.pour(x)))
                })
            })
    };
    let reuse = edit
        .and_then(|e| Some((e.before, e.reached?)))
        .filter(|_| pours_held())
        .map(|(before, reached)| {
            let mut m: std::collections::HashMap<&FlashKey, Vec<&str>> = Default::default();
            for (k, l, _) in before {
                m.entry(k).or_default().push(l.as_str());
            }
            FlashReuse { before: m, reached }
        });
    let st = crate::profile::stage("assemble.flash");
    flash(&mut out, b, n, reuse.as_ref());
    drop(st);
    if let Some(mut rules) = rules {
        let stage = crate::profile::stage("assemble.pours");
        // The rooms a fill's rules ask for (#2216), before any pour is.
        if super::rules::fill_asks_rooms(&rules.file) {
            let _s = crate::profile::stage("pour.rooms");
            let outline = super::pour::flat(&out.outline);
            let areas: Vec<_> = (pours.iter())
                .filter_map(|(id, x)| {
                    let l = x.layer.index(n)?;
                    Some((id.clone(), l, super::pour::boundary(x, &outline)))
                })
                .collect();
            rules.rooms = Arc::new(super::room::before_fill(&out, &areas));
        }
        // Where the edit reached, read once flash has run; `None` (no
        // edit, or copper of no box) fills every pour.
        let reached = reached.and_then(|f| f(&out));
        out.pours = super::pour::fill_all_reached(
            &pours,
            &out,
            &rules,
            preset,
            prev_pours,
            reached.as_deref(),
        );
        drop(stage);
        // Each copper layer's pours go under what is on it, so the pads
        // and vias they connect show over them (#1174). Gerbers merge by
        // polarity, so the order changes no file's coverage.
        let names = super::stackup::names(n);
        let mut under: BTreeMap<&str, Vec<(String, Arc<Shape>)>> = BTreeMap::new();
        for f in &out.pours {
            let name = names[f.layer].as_str();
            for r in &f.regions {
                under
                    .entry(name)
                    .or_default()
                    .push((format!("{board}:pour/{}", f.id), r.clone()));
            }
        }
        for (name, mut pours) in under {
            let rest = out.layers.entry(name.to_owned()).or_default();
            pours.append(rest);
            *rest = pours;
        }
    }
    out.notices = notices;
    Ok(out)
}

/// `board show --pads`' list: each pad's reference, place, size, copper
/// layers and net.
pub fn pads_json(s: &BoardShapes) -> Value {
    let pads: Vec<Value> = s
        .pads
        .iter()
        .map(|pd| {
            let n = s.n();
            let layers: Vec<String> = super::stackup::names(n)
                .into_iter()
                .enumerate()
                .filter(|(l, _)| pd.on(*l, n))
                .map(|(_, name)| name)
                .collect();
            json!({
                "reference": pd.reference,
                "occurrence": pd.occurrence,
                "number": pd.number,
                "at": [pd.at.x, pd.at.y],
                "rotation_mdeg": pd.rotation_mdeg,
                "size": pd.size,
                "layers": layers,
                "net": pd.net,
            })
        })
        .collect();
    json!(pads)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_designator_knows_how_it_reads_from_its_side() {
        assert_eq!(reading(0, 0, false), 0);
        assert_eq!(reading(90_000, 90_000, false), 180_000);
        // A bottom part is read from below: its turn counts the other way.
        assert_eq!(reading(0, 90_000, true), 270_000);
        assert_eq!(reading(90_000, 90_000, true), 0);
        assert_eq!(reading(-90_000, 0, false), 270_000);
        // The fixture's second part stands at 90°: its designator, unturned
        // in the footprint, reads bottom to top.
        let (_d, p, id) = placed();
        let s = crate::board::drc::check(&p, &p.boards[&id]).unwrap().shapes;
        let d = s
            .designators
            .iter()
            .find(|d| d.part_mdeg == 90_000)
            .unwrap_or_else(|| {
                panic!(
                    "{:?}",
                    s.designators
                        .iter()
                        .map(|d| (&d.occurrence, d.part_mdeg))
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(d.reading_mdeg, 90_000);
        assert!(!d.bottom);
        assert!(d.height_nm > 0 && d.stroke_nm > 0);
    }

    #[test]
    fn flashed_keeps_copper_where_its_net_meets_it_and_ends_when_asked() {
        use crate::footprint::Unused;
        use ryu_copper::poly::Polygons;
        let at = Point::new(5_000_000, 5_000_000);
        let copper = disc(at, 600_000);
        let track = |layer: usize, net: &str, x: i64| {
            Reach::new(
                layer,
                net.to_owned(),
                Arc::new(crate::board::testing::rect(
                    Point::new(x, 5_000_000),
                    2_000_000,
                    200_000,
                )),
            )
        };
        let tracks = vec![
            track(1, "a", 4_000_000),
            track(2, "b", 5_000_000),
            track(3, "a", 9_000_000),
        ];
        let pours: Vec<(usize, String, Polygons)> = Vec::new();
        let on =
            |u: Unused, l: usize| flashed(u, l, (0, 3), &copper, Some("a"), &tracks, &pours, at);
        // keep: everywhere.
        assert!((0..4).all(|l| on(Unused::Keep, l)));
        // remove: in1 holds a track of a ending inside; in2's is b's; in3's is far.
        assert!(!on(Unused::Remove, 0));
        assert!(on(Unused::Remove, 1));
        assert!(!on(Unused::Remove, 2));
        assert!(!on(Unused::Remove, 3));
        // remove_keep_ends: the span's ends stay.
        assert!(on(Unused::RemoveKeepEnds, 0) && on(Unused::RemoveKeepEnds, 3));
        assert!(!on(Unused::RemoveKeepEnds, 2));
        // A pour of a covering the centre by its outline keeps in2.
        let pour = crate::board::pour::flat(&crate::board::testing::rect(at, 4_000_000, 4_000_000));
        let pours = vec![(2, "a".to_owned(), pour)];
        assert!(flashed(
            Unused::Remove,
            2,
            (0, 3),
            &copper,
            Some("a"),
            &tracks,
            &pours,
            at
        ));
        // No net: nothing connects, so only the ends.
        assert!(!flashed(
            Unused::Remove,
            1,
            (0, 3),
            &copper,
            None,
            &tracks,
            &pours,
            at
        ));
    }

    /// The netlist fixture with a board placing every occurrence on a
    /// 5 mm grid.
    pub(crate) fn placed() -> (tempfile::TempDir, Project, crate::id::Id) {
        placed_with(&[])
    }

    /// [`placed`] with `extra` files (path, text) beside it.
    pub(crate) fn placed_with(
        extra: &[(String, String)],
    ) -> (tempfile::TempDir, Project, crate::id::Id) {
        placed_on(2, extra)
    }

    /// [`placed_with`] on a board of `layers` copper layers (an even
    /// stackup when more than two).
    pub(crate) fn placed_on(
        layers: usize,
        extra: &[(String, String)],
    ) -> (tempfile::TempDir, Project, crate::id::Id) {
        let (dir, p) = crate::netlist::tests::project(&[]);
        placed_in(dir, p, layers, extra)
    }

    /// [`placed_on`] for the project `p` in `dir`: every part placed, and
    /// `extra` files beside them.
    pub(crate) fn placed_in(
        dir: tempfile::TempDir,
        p: Project,
        layers: usize,
        extra: &[(String, String)],
    ) -> (tempfile::TempDir, Project, crate::id::Id) {
        let design = crate::netlist::one_design(&p, None).unwrap();
        let (_, occs) = occ::occurrences(&p, &design).unwrap();
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let board = super::super::file::Board {
            outlined_texts: false,
            mcad: None,
            name: "B".into(),
            design: design.clone(),
            preset: "jlc-2l".into(),
            outline: super::super::file::Contour::rect(50_000_000, 50_000_000),
            cutouts: vec![],
            stackup: (layers > 2).then(|| {
                super::super::stackup::even(&super::super::preset::JLC_2L, layers).unwrap()
            }),
        };
        let format = if layers > 2 { 2 } else { 1 };
        files.insert(
            "boards/b/board.json".into(),
            crate::doc::to_string(&board, super::super::BOARD_KIND, format).into_bytes(),
        );
        for (i, o) in occs.iter().filter(|o| o.footprint.is_some()).enumerate() {
            let pl = super::super::file::Placement {
                at: [5_000_000 * (i as i64 + 1), 10_000_000],
                rotation_mdeg: 90_000 * i as i64,
                side: super::super::file::PlacementSide::Top,
                ..super::super::file::Placement::default()
            };
            files.insert(
                format!(
                    "boards/b/placements/{}.json",
                    super::super::file::placement_name(&o.reference)
                ),
                crate::doc::to_string(&pl, super::super::PLACEMENT_KIND, 1).into_bytes(),
            );
        }
        for (path, text) in extra {
            files.insert(path.clone(), text.clone().into_bytes());
        }
        let (boards, _) = super::super::load::load(&files).unwrap();
        let mut p = p;
        p.boards = boards;
        (dir, p, crate::id::Id::parse("b", "board").unwrap())
    }

    /// [`placed`]'s board written into its project on disk, and a session
    /// open on it (ryueda 16.A's command tests).
    pub(crate) fn placed_session() -> (tempfile::TempDir, crate::session::Session, crate::id::Id) {
        let (dir, p, id) = placed();
        let root = dir.path().join("board");
        let b = &p.boards[&id];
        let mut files: Vec<(String, Vec<u8>)> = vec![(
            "boards/b/board.json".into(),
            crate::doc::to_string(b.board.item.as_ref().unwrap(), super::super::BOARD_KIND, 1)
                .into_bytes(),
        )];
        for (occ, pl) in &b.placements {
            files.push((
                format!(
                    "boards/b/placements/{}.json",
                    super::super::file::placement_name(occ)
                ),
                crate::doc::to_string(pl.item.as_ref().unwrap(), super::super::PLACEMENT_KIND, 1)
                    .into_bytes(),
            ));
        }
        for (rel, bytes) in files {
            let path = root.join(&rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let s = crate::session::Session::open(&root).unwrap();
        (dir, s, id)
    }

    /// [`placed_with`]'s board written into the project's folder, and the
    /// project read from it as a session reads it (ryueda 21.B's carried
    /// writes need the files on disk).
    pub(crate) fn placed_on_disk(
        extra: &[(String, String)],
    ) -> (tempfile::TempDir, Project, crate::id::Id) {
        let (dir, p, id) = placed_with(extra);
        let b = &p.boards[&id];
        let mut files: Vec<(String, String)> = vec![(
            "boards/b/board.json".into(),
            crate::doc::to_string(b.board.item.as_ref().unwrap(), super::super::BOARD_KIND, 1),
        )];
        for (occ, l) in b.placements.iter() {
            files.push((
                format!(
                    "boards/b/placements/{}.json",
                    super::super::file::placement_name(occ)
                ),
                crate::doc::to_string(l.item.as_ref().unwrap(), super::super::PLACEMENT_KIND, 1),
            ));
        }
        files.extend(extra.iter().cloned());
        for (path, text) in files {
            let at = p.root.join(&path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let p = Project::load(&p.root).unwrap();
        (dir, p, id)
    }

    /// A 10 by 10 mm two-layer board of the netlist fixture's design with
    /// nothing placed: one via at its centre on the design's first net, and a
    /// whole pour of that net on top (#1174). The directory holds the project.
    pub(crate) fn via_in_pour() -> (
        tempfile::TempDir,
        crate::project::Project,
        super::super::load::BoardFiles,
    ) {
        via_in_pour_at(5_000_000)
    }

    /// [`via_in_pour`] with its via a millimetre right of the centre.
    pub(crate) fn via_in_pour_moved() -> (
        tempfile::TempDir,
        crate::project::Project,
        super::super::load::BoardFiles,
    ) {
        via_in_pour_at(6_000_000)
    }

    /// [`via_in_pour`] with its via at `x`, `y` the board's centre.
    fn via_in_pour_at(
        x: i64,
    ) -> (
        tempfile::TempDir,
        crate::project::Project,
        super::super::load::BoardFiles,
    ) {
        let (dir, mut p) = crate::netlist::tests::project(&[]);
        let files = via_in_pour_files(&p, x);
        let (boards, _) = super::super::load::load(&files).unwrap();
        p.boards = boards;
        let b = p.boards[&crate::id::Id::parse(BOARD, "board").unwrap()].clone();
        (dir, p, b)
    }

    /// The board [`via_in_pour`]'s files hold.
    pub(crate) const BOARD: &str = "b";

    /// [`via_in_pour`]'s board files, relative to the project, its via at
    /// `x`.
    fn via_in_pour_files(p: &Project, x: i64) -> BTreeMap<String, Vec<u8>> {
        let design = crate::netlist::one_design(p, None).unwrap();
        let net = a_net(p);
        let board = super::super::file::Board {
            outlined_texts: false,
            mcad: None,
            name: "B".into(),
            design,
            preset: "jlc-2l".into(),
            outline: super::super::file::Contour::rect(10_000_000, 10_000_000),
            cutouts: vec![],
            stackup: None,
        };
        let via = super::super::file::Via {
            backdrill: None,
            layers: Default::default(),
            unused: Default::default(),
            net: net.clone(),
            at: [x, 5_000_000],
            drill_nm: 300_000,
            diameter_nm: 600_000,
            from: None,
            to: None,
            locked: false,
        };
        let pour = super::super::pour::Pour::whole(&net, super::super::file::CopperLayer::Top);
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        files.insert(
            "boards/b/board.json".into(),
            crate::doc::to_string(&board, super::super::BOARD_KIND, 1).into_bytes(),
        );
        files.insert(
            "boards/b/vias/v1.json".into(),
            crate::doc::to_string(&via, super::super::file::VIA_KIND, 1).into_bytes(),
        );
        files.insert(
            "boards/b/pours/p1.json".into(),
            crate::doc::to_string(&pour, super::super::file::POUR_KIND, 1).into_bytes(),
        );
        files
    }

    /// [`via_in_pour`]'s board written into its project, and a session
    /// open on it; the project is the temporary directory's `board`.
    pub(crate) fn session_with_via_in_pour() -> (tempfile::TempDir, crate::session::Session) {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let root = dir.path().join("board");
        for (rel, bytes) in via_in_pour_files(&p, 5_000_000) {
            let path = root.join(&rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let s = crate::session::Session::open(&root).unwrap();
        (dir, s)
    }

    /// [`session_with_via_in_pour`]'s via moved `dx` right on disk.
    pub(crate) fn move_via(dir: &std::path::Path, dx: i64) {
        let path = dir.join("board/boards/b/vias/v1.json");
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let x = v["at"][0].as_i64().unwrap();
        v["at"][0] = serde_json::json!(x + dx);
        std::fs::write(&path, crate::canonical::to_string(&v)).unwrap();
    }

    /// The first net any pad of the fixture's occurrences carries.
    pub(crate) fn a_net(p: &Project) -> String {
        let design = crate::netlist::one_design(p, None).unwrap();
        occ::occurrences(p, &design)
            .unwrap()
            .1
            .iter()
            .flat_map(|o| o.nets.values().cloned())
            .next()
            .unwrap()
    }

    #[test]
    fn locked_tracks_and_vias_say_so() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let extra = vec![
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"top","locked":true,"net":"{net}","points":[[1000000,1000000],[9000000,1000000]],"width_nm":250000}}"#
                ),
            ),
            (
                "boards/b/tracks/t2.json".to_owned(),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,3000000],[9000000,3000000]],"width_nm":250000}}"#
                ),
            ),
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[9000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":2,"kind":"ryueda.via","locked":true,"net":"{net}"}}"#
                ),
            ),
        ];
        let (_dir, p, id) = placed_with(&extra);
        let s = build(&p, &p.boards[&id]).unwrap();
        let t = |i: &str| s.tracks.iter().find(|t| t.id.as_str() == i).unwrap();
        assert!(t("t1").locked && !t("t2").locked);
        assert!(
            s.vias
                .iter()
                .find(|v| v.id.as_str() == "v1")
                .unwrap()
                .locked
        );
    }

    #[test]
    fn a_stacked_via_and_an_unused_through_pad_have_their_copper_per_layer() {
        // Four layers; v1 is 600 µm with 450 µm on in1 and unused removed;
        // a track of its net on in2 meets it.
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let via = format!(
            r#"{{"at":[4000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","layers":{{"in1":450000}},"net":"{net}","unused":"remove"}}"#
        );
        let track = format!(
            r#"{{"format":2,"kind":"ryueda.track","layer":"in2","net":"{net}","points":[[4000000,1000000],[6000000,1000000]],"width_nm":200000}}"#
        );
        let (_d, p, id) = placed_on(
            4,
            &[
                ("boards/b/vias/v1.json".into(), via),
                ("boards/b/tracks/t1.json".into(), track),
            ],
        );
        let s = build(&p, &p.boards[&id]).unwrap();
        let v = &s.vias[0];
        assert_eq!(v.copper_on(0, 4), None, "top: nothing of its net there");
        assert_eq!(v.copper_on(1, 4), None, "in1: nothing there either");
        assert_eq!(
            v.copper_on(2, 4),
            Some(&disc(v.at, 600_000)),
            "in2: the track"
        );
        assert_eq!(v.copper_on(3, 4), None, "bottom");
        assert_eq!(v.diameter_on(2), 600_000);
        assert_eq!(v.diameter_on(1), 450_000);
        let on = |l: &str| s.layers[l].iter().any(|(o, _)| o.ends_with("via/v1"));
        assert!(!on("copper.top") && !on("copper.in1") && on("copper.in2"));
        assert_eq!(v.smallest_flashed(), Some(600_000));
    }

    /// ryueda 25.A: flash's verdicts and places are found in parallel, and
    /// come out in one order whatever the threads: the lists, what was
    /// left out and where it stood, whole and on an edit, on one thread
    /// and on eight.
    #[test]
    fn flash_is_the_same_on_any_number_of_threads() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let files = |x0: i64| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = (0..400i64)
                .map(|i| {
                    let unused = ["remove", "remove_keep_ends", "keep"][i as usize % 3];
                    let (x, y) = (1_000_000 + i % 20 * 1_000_000, 1_000_000 + i / 20 * 1_000_000);
                    (
                        format!("boards/b/vias/v{i:03}.json"),
                        format!(
                            r#"{{"at":[{x},{y}],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"{unused}"}}"#
                        ),
                    )
                })
                .collect();
            v.push((
                "boards/b/tracks/t1.json".into(),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"in1","net":"{net}","points":[[{x0},1000000],[{},1000000]],"width_nm":200000}}"#,
                    x0 + 3_000_000
                ),
            ));
            v
        };
        let (_d1, p1, id) = placed_on(4, &files(1_000_000));
        let (_d2, p2, _) = placed_on(4, &files(9_000_000));
        let run = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let was = pieces(&p1, &p1.boards[&id], None).unwrap();
                let old = assemble(&p1, &p1.boards[&id], &was, &[]).unwrap();
                let b2 = &p2.boards[&id];
                let now = pieces(&p2, b2, Some(&was)).unwrap();
                let whole = assemble(&p2, b2, &now, &[]).unwrap();
                let (edited, _, _, reflashed) =
                    assemble_edit_with(&p2, b2, &was, &now, old.clone(), &Spans::of(&was), None)
                        .unwrap();
                assert!(old.flashed_off.len() > 200, "{}", old.flashed_off.len());
                assert!(!reflashed.is_empty());
                assert_eq!(edited.layers, whole.layers);
                let said = |s: &BoardShapes| {
                    format!(
                        "{:?} {:?} {:?} {:?}",
                        s.layers, s.flashed_off, s.vias, s.pads
                    )
                };
                assert_eq!(said(&edited), said(&whole));
                (said(&old), said(&edited), format!("{reflashed:?}"))
            })
        };
        let one = run(1);
        for _ in 0..4 {
            assert!(run(8) == one, "eight threads flash as one does");
        }
    }

    /// ryueda 25.A: [`unflash`] gives back the shapes as their pieces
    /// hold them. The same board with every via `keep` has the same
    /// entries (pours aside) and every via's copper on its whole span.
    #[test]
    fn unflash_gives_back_the_shapes_before_flash() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let files = |a: &str, b: &str| -> Vec<(String, String)> {
            let via = |id: &str, x: i64, unused: &str| {
                (
                    format!("boards/b/vias/{id}.json"),
                    format!(
                        r#"{{"at":[{x},1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"{unused}"}}"#
                    ),
                )
            };
            let mut pour = crate::board::pour::Pour::whole(&net, CopperLayer::Inner(2));
            pour.clearance_nm = Some(200_000);
            vec![
                via("v1", 4_000_000, a),
                via("v2", 8_000_000, b),
                via("v3", 12_000_000, a),
                (
                    "boards/b/tracks/t1.json".into(),
                    format!(
                        r#"{{"format":2,"kind":"ryueda.track","layer":"in1","net":"{net}","points":[[4000000,1000000],[6000000,1000000]],"width_nm":200000}}"#
                    ),
                ),
                (
                    "boards/b/pours/p1.json".into(),
                    crate::doc::to_string(&pour, crate::board::file::POUR_KIND, 1),
                ),
            ]
        };
        let (_d1, p1, id) = placed_on(4, &files("remove_keep_ends", "remove"));
        let (_d2, p2, _) = placed_on(4, &files("keep", "keep"));
        let mut flashed = build(&p1, &p1.boards[&id]).unwrap();
        let kept = build(&p2, &p2.boards[&id]).unwrap();
        assert!(
            !flashed.flashed_off.is_empty(),
            "the vias left copper out: {:?}",
            flashed.vias.iter().map(|v| &v.layers).collect::<Vec<_>>()
        );
        assert!(kept.flashed_off.is_empty());
        unflash(&mut flashed);
        assert!(flashed.flashed_off.is_empty());
        let not_pours = |s: &BoardShapes| -> BTreeMap<String, Vec<(String, Arc<Shape>)>> {
            s.layers
                .iter()
                .map(|(k, v)| {
                    let v: Vec<_> = v
                        .iter()
                        .filter(|(o, _)| !o.contains(":pour/"))
                        .cloned()
                        .collect();
                    (k.clone(), v)
                })
                .filter(|(_, v)| !v.is_empty())
                .collect()
        };
        assert_eq!(not_pours(&flashed), not_pours(&kept));
        let masks = |s: &BoardShapes| -> Vec<Vec<bool>> {
            s.vias
                .iter()
                .map(|v| v.layers.iter().map(Option::is_some).collect())
                .collect()
        };
        assert_eq!(masks(&flashed), masks(&kept));
        assert!(masks(&flashed).iter().flatten().all(|x| *x));
    }

    /// A through pad removing unused layers, with a track of its net
    /// only on the top: copper on the top alone; keeping its ends, on the
    /// bottom too.
    #[test]
    fn an_unused_through_pad_keeps_copper_where_its_net_meets_it() {
        use crate::footprint::Unused;
        let mut s = crate::board::testing::board(20_000_000, 10_000_000);
        s.layers(4)
            .through(
                "u1",
                "1",
                (5_000_000, 5_000_000),
                1_000_000,
                300_000,
                Some("a"),
            )
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200_000,
                &[(5_000_000, 5_000_000), (9_000_000, 5_000_000)],
            );
        for (unused, want) in [
            (Unused::Remove, [true, false, false, false]),
            (Unused::RemoveKeepEnds, [true, false, false, true]),
            (Unused::Keep, [true, true, true, true]),
        ] {
            let mut t = s.clone();
            t.pads[0].unused = unused;
            flash_with(&mut t, &|| &[], 4, None);
            let got: Vec<bool> = (0..4).map(|l| t.pads[0].on(l, 4)).collect();
            assert_eq!(got, want, "{unused:?}");
        }
    }

    #[test]
    fn four_layers_carry_tracks_vias_and_through_pads() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let extra = vec![
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"in2","net":"{net}","points":[[1000000,1000000],[9000000,1000000]],"width_nm":250000}}"#
                ),
            ),
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[9000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":2,"kind":"ryueda.via","net":"{net}","to":"in2"}}"#
                ),
            ),
            (
                "boards/b/vias/v2.json".to_owned(),
                format!(
                    r#"{{"at":[20000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
                ),
            ),
        ];
        let (_dir, p, id) = placed_on(4, &extra);
        let s = build(&p, &p.boards[&id]).unwrap();
        assert_eq!(s.n(), 4);
        let on = |l: &str, owner: &str| {
            s.layers
                .get(l)
                .is_some_and(|v| v.iter().any(|(o, _)| o == owner))
        };
        assert!(on("copper.in2", "b:track/t1") && !on("copper.top", "b:track/t1"));
        for (l, blind, through) in [
            ("copper.top", true, true),
            ("copper.in1", true, true),
            ("copper.in2", true, true),
            ("copper.bottom", false, true),
        ] {
            assert_eq!(on(l, "b:via/v1"), blind, "{l}");
            assert_eq!(on(l, "b:via/v2"), through, "{l}");
        }
        let v1 = s.vias.iter().find(|v| v.id.as_str() == "v1").unwrap();
        assert_eq!((v1.from, v1.to), (0, 2));
        let h1 = s.holes.iter().find(|h| h.owner == "b:via/v1").unwrap();
        assert_eq!(h1.span, (0, 2));
        // Surface pads stay on their side; nothing is unsupported.
        assert!(
            s.pads
                .iter()
                .all(|pd| pd.top && !pd.inner && !pd.bottom || pd.top && pd.inner && pd.bottom)
        );
        assert!(s.notices.is_empty(), "{:?}", s.notices);
        // On two layers the same board has only its two copper layers.
        let (_d2, p2, id2) = placed();
        let s2 = build(&p2, &p2.boards[&id2]).unwrap();
        assert_eq!(s2.n(), 2);
        assert!(s2.layers.keys().all(|k| !k.starts_with("copper.in")));
    }

    #[test]
    fn a_bottom_part_is_its_top_twin_mirrored_with_its_layers_swapped() {
        let (_d, p_top, id) = placed();
        let top = build(&p_top, &p_top.boards[&id]).unwrap();
        let occ = top.pads[0].occurrence.clone();
        let at = p_top.boards[&id].placements[&occ].item.as_ref().unwrap().at;
        let path = format!(
            "boards/b/placements/{}.json",
            crate::board::file::placement_name(&occ)
        );
        let flipped = format!(
            r#"{{"at":[{},{}],"format":2,"kind":"ryueda.placement","rotation_mdeg":0,"side":"bottom"}}"#,
            at[0], at[1]
        );
        let (_d2, p_bot, id2) = placed_with(&[(path, flipped)]);
        let bot = build(&p_bot, &p_bot.boards[&id2]).unwrap();
        let pads = |s: &BoardShapes| -> Vec<PadInfo> {
            s.pads
                .iter()
                .filter(|x| x.occurrence == occ)
                .cloned()
                .collect()
        };
        let (t, b) = (pads(&top), pads(&bot));
        assert_eq!(t.len(), b.len());
        for (x, y) in t.iter().zip(&b) {
            // Mirrored about the part's own y axis: x reflected about its origin.
            assert_eq!(y.at.x - at[0], -(x.at.x - at[0]), "{}", x.reference);
            assert_eq!(y.at.y, x.at.y);
            assert_eq!((y.top, y.bottom), (x.bottom, x.top));
            assert_eq!(y.mask[1].is_some(), x.mask[0].is_some());
            assert_eq!(y.net, x.net);
        }
        let owner = &t[0].reference[..t[0].reference.rfind('/').unwrap()];
        let has = |s: &BoardShapes, l: &str| {
            s.layers
                .get(l)
                .is_some_and(|v| v.iter().any(|(o, _)| o == owner))
        };
        for kind in ["copper", "mask", "paste", "silk", "fab", "courtyard"] {
            if has(&top, &format!("{kind}.top")) {
                assert!(
                    has(&bot, &format!("{kind}.bottom")) && !has(&bot, &format!("{kind}.top")),
                    "{kind}"
                );
            }
        }
        let c = bot.courtyards.iter().find(|c| c.occurrence == occ).unwrap();
        assert!(c.bottom);
        assert!(top.courtyards.iter().all(|c| !c.bottom));
        // Mirrored regions keep their orientation: counterclockwise outers.
        for (o, sh) in &bot.layers["copper.bottom"] {
            if o != owner {
                continue;
            }
            for part in &sh.parts {
                if let ryu_board::shape::Piece::Region(r) = &part.piece {
                    assert!(area2(&r.outer) > 0, "{o}");
                }
            }
        }
    }

    /// Twice a contour's signed area, by its edges' chords.
    fn area2(c: &ryu_board::geom::Contour) -> i128 {
        c.edges()
            .iter()
            .map(|e| {
                let (a, b) = (e.start(), e.end());
                i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y)
            })
            .sum()
    }

    /// #1383: a plated hole is its drill and a ring of no part on every
    /// layer, its mask the ring grown; an unplated one is its drill.
    #[test]
    fn a_plated_hole_is_a_ring_on_every_layer_and_its_mask() {
        let h = crate::board::file::Hole {
            at: [5_000_000, 5_000_000],
            drill_nm: 3_200_000,
            plated: true,
            pad_nm: Some(6_000_000),
            net: Some("n".into()),
            unused: Default::default(),
            tented: false,
            mcad: None,
        };
        let id = crate::id::Id::parse("m1", "hole").unwrap();
        let mask = super::super::opening::Change {
            change_nm: 50_000,
            source: "preset:jlc-2l".into(),
        };
        let (hole, ring, layers) = board_hole("b", &id, &h, Some(&mask), 4);
        assert!(hole.plated);
        assert_eq!((hole.owner.as_str(), hole.span), ("b:hole/m1", (0, 3)));
        let ring = ring.expect("a ring");
        let at = Point::new(5_000_000, 5_000_000);
        assert_eq!(ring.reference, "b:hole/m1");
        assert_eq!(ring.net.as_deref(), Some("n"));
        assert!((0..4).all(|l| ring.on(l, 4)));
        assert_eq!(*ring.copper, disc(at, 6_000_000));
        assert_eq!(
            ring.mask.clone().map(|m| m.map(|m| (*m).clone())),
            [Some(disc(at, 6_100_000)), Some(disc(at, 6_100_000))]
        );
        assert_eq!(ring.openings.mask, [Some(mask.clone()), Some(mask.clone())]);
        let names: Vec<&str> = layers.iter().map(|(l, _, _)| l.as_str()).collect();
        assert_eq!(
            names,
            [
                "copper.top",
                "copper.in1",
                "copper.in2",
                "copper.bottom",
                "mask.top",
                "mask.bottom"
            ]
        );
        // ryueda 25.B: tented, the same ring under the mask.
        let tented = crate::board::file::Hole {
            tented: true,
            ..h.clone()
        };
        let (_, ring, layers) = board_hole("b", &id, &tented, Some(&mask), 4);
        let ring = ring.expect("a ring");
        assert!((0..4).all(|l| ring.on(l, 4)));
        assert_eq!(
            (ring.mask, ring.openings.mask),
            ([None, None], [None, None])
        );
        assert!(layers.len() == 4 && layers.iter().all(|(l, _, _)| l.starts_with("copper.")));
        let plain = crate::board::file::Hole {
            plated: false,
            pad_nm: None,
            net: None,
            ..h
        };
        let (hole, ring, layers) = board_hole("b", &id, &plain, Some(&mask), 2);
        assert!(!hole.plated && ring.is_none() && layers.is_empty());
    }

    #[test]
    fn routes_are_drawn_on_their_layers_with_their_drills() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let extra = vec![
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"bottom","net":"{net}","points":[[1000000,1000000],[1000000,1000000],[9000000,1000000]],"width_nm":250000}}"#
                ),
            ),
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[9000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
                ),
            ),
            (
                "boards/b/holes/h1.json".to_owned(),
                r#"{"at":[40000000,40000000],"drill_nm":3200000,"format":1,"kind":"ryueda.hole"}"#
                    .to_owned(),
            ),
        ];
        let (_dir, p, id) = placed_with(&extra);
        let s = build(&p, &p.boards[&id]).unwrap();
        assert_eq!(s.tracks.len(), 1);
        assert_eq!(s.tracks[0].layer, super::super::file::CopperLayer::Bottom);
        let on = |layer: &str, owner: &str| {
            s.layers
                .get(layer)
                .is_some_and(|l| l.iter().any(|(o, _)| o == owner))
        };
        assert!(on("copper.bottom", "b:track/t1"));
        assert!(!on("copper.top", "b:track/t1"));
        assert!(on("copper.top", "b:via/v1") && on("copper.bottom", "b:via/v1"));
        let via = s.holes.iter().find(|h| h.owner == "b:via/v1").unwrap();
        assert!(via.plated);
        assert_eq!(
            via.of,
            HoleOf::Via(crate::id::Id::parse("v1", "via").unwrap())
        );
        let hole = s.holes.iter().find(|h| h.owner == "b:hole/h1").unwrap();
        assert!(!hole.plated);
        // The repeated point is skipped: one segment.
        match &s.tracks[0].shape.parts[0].piece {
            Piece::Stroke(st) => assert_eq!(st.path.len(), 1),
            other => panic!("{other:?}"),
        }
        // Each pad knows its name and its mask openings.
        for pd in &s.pads {
            assert!(pd.reference.ends_with(&format!("/{}", pd.pad)), "{pd:?}");
            assert_eq!(pd.mask[0].is_some(), pd.top, "{pd:?}");
        }
    }

    #[test]
    fn a_placed_board_builds_pads_text_and_its_outline() {
        let (_dir, p, id) = placed();
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(!s.pads.is_empty());
        assert!(s.layers["copper.top"].len() >= s.pads.len());
        assert!(s.layers.contains_key("mask.top"));
        assert!(
            s.layers.get("silk.top").is_some_and(|l| !l.is_empty()),
            "designators on silk"
        );
        assert!(
            s.notices
                .iter()
                .all(|n| n.error.code != Code::BoardFootprintUnsupported),
            "{:?}",
            s.notices
        );
        let b = s.outline.bounds().unwrap();
        assert_eq!((b.max.x, b.max.y), (50_000_000, 50_000_000));
        assert!(s.pads.iter().any(|p| p.net.is_some()));
    }

    #[test]
    fn a_board_is_its_pieces_assembled() {
        for (_d, p, id) in [placed(), placed_on(4, &[])] {
            let b = &p.boards[&id];
            let ps = pieces(&p, b, None).unwrap();
            assert!(ps.by.keys().any(|k| matches!(k, Obj::Placement(_))));
            assert_eq!(
                format!("{:?}", assemble(&p, b, &ps, &[]).unwrap()),
                format!("{:?}", build(&p, b).unwrap())
            );
        }
    }

    /// A track naming a net its design lacks is judged per route: its
    /// fault is kept by its folder and ID, and the board faults are the
    /// parts concatenated (ryueda 21.B).
    #[test]
    fn a_routes_net_fault_is_kept_by_route() {
        let track = r#"{"format":1,"kind":"ryueda.track","layer":"top","net":"no-such-net","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}"#;
        let (_d, p, id) = placed_on_disk(&[("boards/b/tracks/t9.json".into(), track.into())]);
        let t9 = crate::id::Id::parse("t9", "track").unwrap();
        let nets = &p.board_parts.judged[&id].nets;
        assert_eq!(nets.keys().collect::<Vec<_>>(), [&(0u8, t9)]);
        assert_eq!(
            format!("{:?}", p.board_faults),
            format!("{:?}", p.board_parts.all())
        );
        assert!(
            p.board_faults
                .iter()
                .any(|f| f.error.code == Code::BoardNetNotFound)
        );
    }

    /// A write to a board's files carries the project (ryueda 21.B): the
    /// design shared, the project equal to one read whole; any other
    /// path is left to a whole read.
    #[test]
    fn a_board_write_carries_the_project() {
        let (_d, p, _) = placed_on_disk(&[]);
        let net = a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
        );
        let base = crate::session::current(&p.root).unwrap();
        let path = "boards/b/tracks/t9.json";
        let over = BTreeMap::from([(path.to_owned(), Some(Arc::from(track.as_bytes())))]);
        let src = crate::source::Overlay {
            base: &base,
            over: &over,
        };
        let q = p
            .with_board_writes(&src, &[path])
            .unwrap()
            .expect("a board write is carried");
        assert!(q.shares_design(&p));
        let aliases = crate::project::resolve(&p.root, &p.manifest);
        let fresh = Project::load_from(&p.root, &src, &aliases, &crate::pin::NoPins).unwrap();
        assert_eq!(format!("{q:#?}"), format!("{fresh:#?}"));
        assert!(q.added_errors_since(&p).is_empty());
        for other in ["ryueda.json", "designs/d.json", "boards/x.json", "boards/"] {
            assert!(
                p.with_board_writes(&src, &[other]).unwrap().is_none(),
                "{other}"
            );
        }
    }

    /// A one-track write carried to the board's pieces builds that
    /// track's piece and no other (ryueda 21.B, #1128), and they assemble
    /// as a build from the files does.
    #[test]
    fn a_one_track_write_builds_one_piece() {
        let (_d, p, id) = placed();
        let first = pieces(&p, &p.boards[&id], None).unwrap();
        let net = a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
        );
        let base = crate::session::current(&p.root).unwrap();
        let path = "boards/b/tracks/t9.json";
        let over = BTreeMap::from([(path.to_owned(), Some(Arc::from(track.as_bytes())))]);
        let src = crate::source::Overlay {
            base: &base,
            over: &over,
        };
        let p2 = p
            .with_board_writes(&src, &[path])
            .unwrap()
            .expect("a board write is carried");
        let b2 = &p2.boards[&id];
        let again = pieces(&p2, b2, Some(&first)).unwrap();
        let built: Vec<&Obj> = again
            .by
            .iter()
            .filter(|(k, (_, piece))| {
                first
                    .by
                    .get(*k)
                    .is_none_or(|(_, old)| !Arc::ptr_eq(old, piece))
            })
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            built,
            [&Obj::Track(crate::id::Id::parse("t9", "track").unwrap())]
        );
        assert_eq!(
            format!("{:?}", assemble(&p2, b2, &again, &[]).unwrap()),
            format!("{:?}", build(&p2, b2).unwrap())
        );
    }

    /// Shapes edited from the old ones by the changed pieces (21.C,
    /// #1130) are the shapes assembled whole, field for field and in
    /// order, for each kind of edit, on a board with a pour; and the old
    /// pours come back as they were.
    #[test]
    fn assembled_by_edit_equals_assembled_whole() {
        let (_d0, p0, id) = placed();
        let net = a_net(&p0);
        let pour = super::super::pour::Pour::whole(&net, super::super::file::CopperLayer::Top);
        let pour = crate::doc::to_string(&pour, super::super::file::POUR_KIND, 1);
        let track = |at: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[{at},1000000],[{},1000000]],"width_nm":250000}}"#,
                at + 1_000_000
            )
        };
        let via = format!(
            r#"{{"at":[9000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":2,"kind":"ryueda.via","net":"{net}"}}"#
        );
        let keepout = |x: i64| {
            format!(
                r#"{{"contour":{{"edges":[{{"to":[{},0],"type":"line"}},{{"to":[{},2000000],"type":"line"}},{{"to":[{x},2000000],"type":"line"}},{{"to":[{x},0],"type":"line"}}],"start":[{x},0]}},"format":1,"keeps":["vias"],"kind":"ryueda.keepout","layers":["top"]}}"#,
                x + 2_000_000,
                x + 2_000_000
            )
        };
        // On copper (ryueda 25.B).
        let drawing = |x: i64| {
            format!(
                r#"{{"end":[{},3000000],"format":1,"kind":"ryueda.board-drawing","layer":"copper.top","start":[{x},3000000],"type":"line","width_nm":200000}}"#,
                x + 500_000
            )
        };
        let base: Vec<(String, String)> = vec![
            ("boards/b/pours/p1.json".into(), pour.clone()),
            ("boards/b/tracks/t1.json".into(), track(1_000_000)),
            ("boards/b/keepouts/k1.json".into(), keepout(0)),
            ("boards/b/drawings/d1.json".into(), drawing(2_000_000)),
        ];
        let (_d, p, _) = placed_with(&base);
        let b = &p.boards[&id];
        let first = pieces(&p, b, None).unwrap();
        let old = assemble(&p, b, &first, &[]).unwrap();
        assert_eq!(old.pours.len(), 1);
        let o = first
            .by
            .keys()
            .find_map(|k| match k {
                Obj::Placement(r) => Some(r.clone()),
                _ => None,
            })
            .unwrap();
        let placement = format!(
            "boards/b/placements/{}.json",
            super::super::file::placement_name(&o)
        );
        let with = |add: &[(&str, String)], drop: &[&str]| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = base
                .iter()
                .filter(|(k, _)| !drop.contains(&k.as_str()))
                .cloned()
                .collect();
            for (k, t) in add {
                v.retain(|(j, _)| j != k);
                v.push(((*k).to_owned(), t.clone()));
            }
            v
        };
        let edits: Vec<(&str, Vec<(String, String)>)> = vec![
            ("a track added", with(&[("boards/b/tracks/t2.json", track(5_000_000))], &[])),
            ("a track moved", with(&[("boards/b/tracks/t1.json", track(3_000_000))], &[])),
            ("a track deleted", with(&[], &["boards/b/tracks/t1.json"])),
            ("a via added", with(&[("boards/b/vias/v2.json", via.clone())], &[])),
            (
                "a part moved",
                with(
                    &[(
                        placement.as_str(),
                        r#"{"at":[1000000,1000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0}"#.to_owned(),
                    )],
                    &[],
                ),
            ),
            (
                "a keepout swapped",
                with(&[("boards/b/keepouts/k2.json", keepout(6_000_000))], &["boards/b/keepouts/k1.json"]),
            ),
            ("a copper drawing added", with(&[("boards/b/drawings/d2.json", drawing(6_000_000))], &[])),
            ("a copper drawing moved", with(&[("boards/b/drawings/d1.json", drawing(4_000_000))], &[])),
            ("a copper drawing deleted", with(&[], &["boards/b/drawings/d1.json"])),
            ("nothing", with(&[], &[])),
        ];
        for (what, files) in edits {
            let (_d2, p2, _) = placed_with(&files);
            let b2 = &p2.boards[&id];
            let now = pieces(&p2, b2, Some(&first)).unwrap();
            let whole = assemble(&p2, b2, &now, &old.pours).unwrap();
            // From counted spans and from none (counted on the way): the
            // same shapes, and `now`'s spans as counting them afresh.
            let (again, _, _) =
                assemble_edit(&p2, b2, &first, &now, old.clone(), &Spans::default()).unwrap();
            let (mut edited, pours, spans) =
                assemble_edit(&p2, b2, &first, &now, old.clone(), &Spans::of(&first)).unwrap();
            assert!(spans.fits(&now), "{what}");
            assert_eq!(spans.counts(), Spans::of(&now).counts(), "{what}");
            assert!(again.pours == edited.pours, "{what}");
            let mut again = again;
            again.pours.clear();
            // The pours by value (their grown obstacles are a cache in a
            // hash map, never compared), the rest field for field.
            assert!(edited.pours == whole.pours, "{what}");
            let mut whole = whole;
            edited.pours.clear();
            whole.pours.clear();
            assert_eq!(format!("{edited:?}"), format!("{whole:?}"), "{what}");
            assert_eq!(format!("{again:?}"), format!("{whole:?}"), "{what}");
            assert_eq!(pours, old.pours, "{what}");
        }
    }

    /// ryueda 25.A: on a board whose vias leave unused copper out, an
    /// edit gives what assembling whole gives, and names the vias whose
    /// copper it flashed on or off; a hole off the board names none.
    #[test]
    fn an_edit_of_a_flashing_board_equals_assemble() {
        let (_d0, p0, id) = placed();
        let net = a_net(&p0);
        let via = |vid: &str, x: i64| {
            (
                format!("boards/b/vias/{vid}.json"),
                format!(
                    r#"{{"at":[{x},1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"remove_keep_ends"}}"#
                ),
            )
        };
        let mut pour = super::super::pour::Pour::whole(&net, CopperLayer::Inner(2));
        pour.clearance_nm = Some(200_000);
        let base: Vec<(String, String)> = vec![
            via("v1", 4_000_000),
            via("v2", 12_000_000),
            (
                "boards/b/pours/p1.json".into(),
                crate::doc::to_string(&pour, super::super::file::POUR_KIND, 1),
            ),
        ];
        let in1 = (
            "boards/b/tracks/t1.json".to_owned(),
            format!(
                r#"{{"format":2,"kind":"ryueda.track","layer":"in1","net":"{net}","points":[[4000000,1000000],[6000000,1000000]],"width_nm":200000}}"#
            ),
        );
        let hole = (
            "boards/b/holes/h1.json".to_owned(),
            r#"{"at":[-90000000,-90000000],"drill_nm":1000000,"format":1,"kind":"ryueda.hole"}"#
                .to_owned(),
        );
        let with = |add: &[(String, String)]| -> Vec<(String, String)> {
            base.iter().chain(add).cloned().collect()
        };
        // Each edit from the state before it: what it is, its files, and
        // the vias it should name.
        type Step<'a> = (&'a str, Vec<(String, String)>, Vec<&'a str>);
        let steps: Vec<Step> = vec![
            (
                "a track on in1 meeting v1",
                with(std::slice::from_ref(&in1)),
                vec!["v1"],
            ),
            ("the track gone again", with(&[]), vec!["v1"]),
            (
                "a hole off the board",
                with(std::slice::from_ref(&hole)),
                vec![],
            ),
        ];
        let (_d, p, _) = placed_on(4, &base);
        let b = &p.boards[&id];
        let mut was = pieces(&p, b, None).unwrap();
        let mut old = assemble(&p, b, &was, &[]).unwrap();
        assert!(!old.flashed_off.is_empty(), "the vias leave copper out");
        let mut dirs = Vec::new();
        for (what, files, named) in steps {
            let (d2, p2, _) = placed_on(4, &files);
            let b2 = &p2.boards[&id];
            let now = pieces(&p2, b2, Some(&was)).unwrap();
            let whole = assemble(&p2, b2, &now, &old.pours).unwrap();
            let (mut edited, _, _, reflashed) =
                assemble_edit_with(&p2, b2, &was, &now, old.clone(), &Spans::of(&was), None)
                    .unwrap();
            let got: Vec<String> = reflashed
                .iter()
                .filter_map(|r| r.via.as_ref().map(|v| v.to_string()))
                .collect();
            assert_eq!(got, named, "{what}");
            assert!(edited.pours == whole.pours, "{what}");
            let mut whole_rest = whole.clone();
            edited.pours.clear();
            whole_rest.pours.clear();
            assert_eq!(format!("{edited:?}"), format!("{whole_rest:?}"), "{what}");
            was = now;
            old = whole;
            dirs.push((d2, p2));
        }
    }

    /// On a board of several chunks of pieces, a one-track edit moves the
    /// chunks it didn't touch whole, and gives what assembling whole gives
    /// (21.C, #1130).
    #[test]
    fn chunks_kept_whole_assemble_as_a_whole_build() {
        let (_d0, p0, id) = placed();
        let net = a_net(&p0);
        let track = |at: i64, y: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[{at},{y}],[{},{y}]],"width_nm":100000}}"#,
                at + 200_000
            )
        };
        let many: Vec<(String, String)> = (0..1_500i64)
            .map(|i| {
                (
                    format!("boards/b/tracks/t{i:04}.json"),
                    track(
                        1_000_000 + (i % 40) * 300_000,
                        1_000_000 + (i / 40) * 300_000,
                    ),
                )
            })
            .collect();
        let (_d, p, _) = placed_with(&many);
        let b = &p.boards[&id];
        let first = pieces(&p, b, None).unwrap();
        assert!(first.by.chunks().len() >= 2, "several chunks");
        let old = assemble(&p, b, &first, &[]).unwrap();
        let spans = Spans::of(&first);
        for (what, at) in [
            ("the first", 0usize),
            ("a middle", 700),
            ("the last", 1_499),
        ] {
            let mut files = many.clone();
            files[at].1 = track(500_000, 500_000);
            let (_d2, p2, _) = placed_with(&files);
            let b2 = &p2.boards[&id];
            // What `carried` gives a live session (the design held, so
            // only the changed file's piece is new): two loads never
            // share a design token, so it is put together by hand.
            let fresh = pieces(&p2, b2, None).unwrap();
            let moved = first.by.changed(&fresh.by);
            assert_eq!(moved.len(), 1, "{what}: one piece moved");
            let mut now = first.clone();
            now.by.insert(moved[0].clone(), fresh.by[&moved[0]].clone());
            now.files = fresh.files.clone();
            assert_eq!(now.by, fresh.by, "{what}: carried by hand");
            let shared = first
                .by
                .walk(&now.by)
                .iter()
                .filter(|w| matches!(w, crate::pmap::Walk::Shared(..)))
                .count();
            assert!(shared >= 1, "{what}: no chunk kept whole");
            let whole = assemble(&p2, b2, &now, &old.pours).unwrap();
            let (edited, _, next) =
                assemble_edit(&p2, b2, &first, &now, old.clone(), &spans).unwrap();
            assert_eq!(
                format!("{edited:?}"),
                format!("{whole:?}"),
                "{what} track moved"
            );
            assert_eq!(next.counts(), Spans::of(&now).counts(), "{what}");
        }
    }

    /// Edits spliced in place (few) or built again (many) give what
    /// applying them one by one to a copy gives (21.C, #1130).
    #[test]
    fn spliced_edits_equal_edits_built_again() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        for round in 0..200 {
            let len = 1 + next(300);
            let old: Vec<usize> = (0..len).collect();
            let end = len - next(len.min(5));
            let mut edits: Edits<usize> = Vec::new();
            let mut pos = 0;
            for _ in 0..next(40) {
                pos += next(8);
                if pos > end {
                    break;
                }
                let gone = next(3).min(end - pos);
                let new: Vec<usize> = (0..next(3)).map(|k| 1_000 + round * 10 + k).collect();
                push_edit(&mut edits, pos, gone, &new);
                pos += gone;
            }
            let mut want: Vec<usize> = Vec::new();
            let mut at = 0;
            for (e, gone, new) in &edits {
                want.extend(&old[at..*e]);
                want.extend(new);
                at = e + gone;
            }
            want.extend(&old[at..end]);
            assert_eq!(splice_all(old, end, edits), want, "round {round}");
        }
    }

    #[test]
    fn unchanged_objects_reuse_their_pieces() {
        let (_d, p, id) = placed();
        let b = &p.boards[&id];
        let first = pieces(&p, b, None).unwrap();
        let again = pieces(&p, b, Some(&first)).unwrap();
        for (k, (h, piece)) in &again.by {
            assert!(Arc::ptr_eq(piece, &first.by[k].1), "{k:?} built again");
            assert_eq!(h, &first.by[k].0);
        }
        // One placement moved: only its piece is new.
        let o = first
            .by
            .keys()
            .find_map(|k| match k {
                Obj::Placement(r) => Some(r.clone()),
                _ => None,
            })
            .unwrap();
        let path = format!(
            "boards/b/placements/{}.json",
            super::super::file::placement_name(&o)
        );
        let text =
            r#"{"at":[1000000,1000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0}"#;
        let (_d2, p2, _) = placed_with(&[(path, text.into())]);
        let b2 = &p2.boards[&id];
        let moved = pieces(&p2, b2, Some(&first)).unwrap();
        let fresh: Vec<&Obj> = moved
            .by
            .iter()
            .filter(|(k, (_, pc))| !Arc::ptr_eq(pc, &first.by[*k].1))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(fresh, vec![&Obj::Placement(o)]);
        assert_eq!(
            format!("{:?}", assemble(&p2, b2, &moved, &[]).unwrap()),
            format!("{:?}", build(&p2, b2).unwrap())
        );
    }

    #[test]
    fn a_placements_field_places_override_the_footprints() {
        let (_d, p0, id) = placed();
        let design = crate::netlist::one_design(&p0, None).unwrap();
        let (_, occs) = occ::occurrences(&p0, &design).unwrap();
        let o = occs.iter().find(|o| o.footprint.is_some()).unwrap();
        let owner = format!("b:{}", o.label());
        let silk = |s: &BoardShapes| -> Vec<Shape> {
            s.layers
                .get("silk.top")
                .into_iter()
                .flatten()
                .filter(|(w, _)| *w == owner)
                .map(|(_, sh)| (**sh).clone())
                .collect()
        };
        let before = silk(&build(&p0, &p0.boards[&id]).unwrap());
        assert!(
            !before.is_empty(),
            "the fixture's part draws its designator"
        );
        let path = format!(
            "boards/b/placements/{}.json",
            super::super::file::placement_name(&o.reference)
        );
        let with = |fields: &str| {
            let text = format!(
                r#"{{"at":[5000000,10000000],"fields":{{"reference":{fields}}},"format":2,"kind":"ryueda.placement","rotation_mdeg":0}}"#
            );
            let (d, p, _) = placed_with(&[(path.clone(), text)]);
            let s = build(&p, &p.boards[&id]).unwrap();
            (d, silk(&s))
        };
        let (_d1, moved) = with(r#"{"at":[0,5000000]}"#);
        assert_eq!(moved.len(), before.len());
        assert_ne!(moved, before, "the designator moved");
        let (_d2, hidden) = with(r#"{"hidden":true}"#);
        assert!(hidden.len() < before.len(), "the designator hidden");
        let (_d3, again) = with("{}");
        assert_eq!(again, before, "an empty override changes nothing");
    }

    /// #1814: a field's `mirrored` is in the footprint's frame and a
    /// bottom part's flip mirrors it again. With the designator on the
    /// part's own axis, a bottom part's flagged designator draws as the
    /// top part's plain one, and a top part's flagged one as the bottom
    /// part's plain one; the flag left out, or `false`, changes nothing.
    #[test]
    fn a_fields_mirror_and_its_parts_flip_compose() {
        let (_d, p0, id) = placed();
        let design = crate::netlist::one_design(&p0, None).unwrap();
        let (_, occs) = occ::occurrences(&p0, &design).unwrap();
        let o = occs.iter().find(|o| o.footprint.is_some()).unwrap();
        let path = format!(
            "boards/b/placements/{}.json",
            super::super::file::placement_name(&o.reference)
        );
        let drawn = |side: &str, flag: &str| {
            let text = format!(
                r#"{{"at":[5000000,10000000],"fields":{{"reference":{{"at":[0,2000000]{flag}}}}},"format":2,"kind":"ryueda.placement","rotation_mdeg":0,"side":"{side}"}}"#
            );
            let (_d, p, _) = placed_with(&[(path.clone(), text)]);
            let s = build(&p, &p.boards[&id]).unwrap();
            let d = s
                .designators
                .iter()
                .find(|d| d.occurrence == o.reference)
                .expect("the designator is drawn");
            (d.bottom, d.shape.clone())
        };
        let (_, top) = drawn("top", "");
        let (_, top_m) = drawn("top", r#","mirrored":true"#);
        let (b, bottom) = drawn("bottom", "");
        let (_, bottom_m) = drawn("bottom", r#","mirrored":true"#);
        assert!(b);
        assert_ne!(top, top_m, "the flag mirrors a top part's designator");
        assert_eq!(bottom_m, top, "the flip and the flag cancel");
        assert_eq!(top_m, bottom, "the flag alone reads as the flip");
        assert_eq!(drawn("top", r#","mirrored":false"#).1, top);
    }

    /// #2415: a part's text on its fab layer reads the same with the part
    /// turned over, on either side; its designator on silk turns with it.
    #[test]
    fn a_parts_fab_text_is_drawn_upright() {
        let (_d, p0, id) = placed();
        let design = crate::netlist::one_design(&p0, None).unwrap();
        let (_, occs) = occ::occurrences(&p0, &design).unwrap();
        let fab = |o: &&Occ| {
            let v = (o.footprint?.fields.value.as_ref())?;
            (v.layer == "fab.top" && o.value.is_some()).then_some(())
        };
        let o = occs.iter().find(|o| fab(o).is_some()).unwrap();
        let path = format!(
            "boards/b/placements/{}.json",
            super::super::file::placement_name(&o.reference)
        );
        let built = |side: &str, rot: i64, hidden: bool| {
            let text = format!(
                r#"{{"at":[5000000,10000000],"fields":{{"reference":{{"at":[0,0]}},"value":{{"at":[0,0],"hidden":{hidden}}}}},"format":1,"kind":"ryueda.placement","rotation_mdeg":{rot},"side":"{side}"}}"#
            );
            let (_d, p, _) = placed_with(&[(path.clone(), text)]);
            build(&p, &p.boards[&id]).unwrap()
        };
        let value = |side: &str, rot: i64| -> Vec<_> {
            let of = |hidden| built(side, rot, hidden).layers[&format!("fab.{side}")].clone();
            let without = of(true);
            let mut only = of(false);
            only.retain(|x| !without.contains(x));
            assert_eq!(only.len(), 1, "the value alone");
            only
        };
        let silk = |side: &str, rot: i64| {
            let s = built(side, rot, true);
            let d = s.designators.iter().find(|d| d.occurrence == o.reference);
            d.unwrap().shape.clone()
        };
        for side in ["top", "bottom"] {
            assert_eq!(value(side, 0), value(side, 180_000), "{side}");
            assert_eq!(value(side, 90_000), value(side, 270_000), "{side}");
            assert_ne!(value(side, 0), value(side, 90_000), "{side}");
            assert_ne!(silk(side, 0), silk(side, 180_000), "{side}");
        }
    }

    /// ryueda 26.B: the legaliser draws a part once at the origin and
    /// moves it to each candidate. Moved, its pads, openings, courtyard
    /// and designator are the part drawn there, bit for bit, at quarter
    /// and odd turns, on either side.
    #[test]
    fn a_part_drawn_moved_is_the_part_drawn_there() {
        let (_d, p0, _) = placed();
        let design = crate::netlist::one_design(&p0, None).unwrap();
        let (_, occs) = occ::occurrences(&p0, &design).unwrap();
        let o = occs.iter().find(|o| o.footprint.is_some()).unwrap();
        let f = o.footprint.unwrap();
        let fields = super::super::file::PartFields {
            reference: Some(super::super::file::FieldPlace {
                at: Some([0, 2_000_000]),
                ..Default::default()
            }),
            value: None,
        };
        let d = Point::new(3_141_593, -2_718_281);
        for (rot, mirror) in [(0, false), (90_000, false), (45_000, false), (30_000, true)] {
            let place = |at: Point| Place {
                at,
                rot: Mdeg::new(rot),
                mirror,
                scale: None,
            };
            let was = part_drawn("b", o, f, place(Point::ORIGIN), preset::DEFAULT, 2, &fields);
            let now = part_drawn("b", o, f, place(d), preset::DEFAULT, 2, &fields);
            assert!(
                !now.pads.is_empty() && now.designator.is_some(),
                "rot {rot}"
            );
            let moved: Vec<PadInfo> = was.pads.iter().map(|x| x.moved(d)).collect();
            assert_eq!(moved, now.pads, "pads, rot {rot} mirror {mirror}");
            let court = was.courtyard.map(|c| c.moved(d));
            assert_eq!(court, now.courtyard, "courtyard, rot {rot}");
            let designator = was.designator.map(|x| x.moved(d));
            assert_eq!(designator, now.designator, "designator, rot {rot}");
            let silk: Vec<Shape> = was.silk.iter().map(|x| moved_shape(x, d)).collect();
            assert_eq!(silk, now.silk, "silk, rot {rot}");
        }
    }

    #[test]
    fn a_boards_keepouts_are_in_its_shapes() {
        let k = r#"{"contour":{"edges":[{"to":[2000000,0],"type":"line"},{"to":[2000000,2000000],"type":"line"},{"to":[0,2000000],"type":"line"},{"to":[0,0],"type":"line"}],"start":[0,0]},"format":1,"keeps":["vias"],"kind":"ryueda.keepout","layers":["top"]}"#;
        let (_d, p, id) = placed_with(&[("boards/b/keepouts/k1.json".into(), k.into())]);
        let s = build(&p, &p.boards[&id]).unwrap();
        let ko = s
            .keepouts
            .iter()
            .find(|x| x.reference == "b:keepout/k1")
            .unwrap();
        assert_eq!(ko.layers, vec![0]);
        assert_eq!(ko.keeps, vec![crate::footprint::Keep::Vias]);
        assert!(ko.part.is_none());
        assert_eq!(ko.shape.bounds().unwrap().max.x, 2_000_000);
    }

    #[test]
    fn a_boards_rooms_are_in_its_shapes_and_a_bad_one_is_left_out() {
        let r = r#"{"contour":{"edges":[{"to":[2000000,0],"type":"line"},{"to":[2000000,2000000],"type":"line"},{"to":[0,2000000],"type":"line"},{"to":[0,0],"type":"line"}],"start":[0,0]},"format":1,"kind":"ryueda.room","parts":{"part":"U*"},"sides":["top"],"strict":true}"#;
        let bad = r#"{"contour":{"edges":[],"start":[0,0]},"format":1,"kind":"ryueda.room","parts":{"net":"GND"}}"#;
        let (_d, p, id) = placed_with(&[
            ("boards/b/rooms/r1.json".into(), r.into()),
            ("boards/b/rooms/r2.json".into(), bad.into()),
        ]);
        let b = &p.boards[&id];
        assert!(
            b.rooms[&crate::id::Id::parse("r2", "room").unwrap()]
                .faults
                .len()
                >= 2
        );
        let s = build(&p, b).unwrap();
        assert_eq!(s.rooms.len(), 1, "{:?}", s.rooms);
        let room = &s.rooms[0];
        assert_eq!(
            (room.reference.as_str(), room.id.as_str()),
            ("b:room/r1", "r1")
        );
        assert!(room.strict);
        assert_eq!(room.sides, [crate::board::file::PlacementSide::Top]);
        assert_eq!(room.shape.bounds().unwrap().max.x, 2_000_000);
    }

    #[test]
    fn a_boards_drawings_join_their_layers() {
        let d = r#"{"end":[3000000,1000000],"format":1,"kind":"ryueda.board-drawing","layer":"silk.top","start":[1000000,1000000],"type":"line","width_nm":150000}"#;
        let (_d, p, id) = placed_with(&[("boards/b/drawings/d1.json".into(), d.into())]);
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(
            s.layers["silk.top"]
                .iter()
                .any(|(o, _)| o == "b:drawing/d1")
        );
    }

    /// ryueda 25.B (#2053): a drawing on a copper layer is drawn there and
    /// is copper of no net; a hidden text is neither.
    #[test]
    fn a_copper_drawing_is_netless_copper_on_its_layer() {
        let text = |hidden: bool| {
            format!(
                r#"{{"at":[3000000,3000000],"format":1,"hidden":{hidden},"kind":"ryueda.board-drawing","layer":"copper.top","size_nm":[1000000,1000000],"text":"HI","thickness_nm":150000,"type":"text"}}"#
            )
        };
        let line = r#"{"end":[3000000,1000000],"format":1,"kind":"ryueda.board-drawing","layer":"copper.in1","start":[1000000,1000000],"type":"line","width_nm":150000}"#;
        let (_d, p, id) = placed_on(
            4,
            &[
                ("boards/b/drawings/d1.json".into(), text(false)),
                ("boards/b/drawings/d2.json".into(), line.into()),
                ("boards/b/drawings/d3.json".into(), text(true)),
            ],
        );
        let s = build(&p, &p.boards[&id]).unwrap();
        for (layer, name, did) in [(0, "copper.top", "d1"), (1, "copper.in1", "d2")] {
            let r = format!("b:drawing/{did}");
            let drawn: Vec<_> = s.layers[name].iter().filter(|(o, _)| *o == r).collect();
            assert_eq!(drawn.len(), 1, "{r}");
            let g: Vec<_> = s
                .copper_graphics
                .iter()
                .filter(|g| g.reference == r)
                .collect();
            assert_eq!(g.len(), 1, "{r}");
            assert_eq!((g[0].layer, g[0].occurrence()), (layer, None));
            assert_eq!(g[0].shape, *drawn[0].1);
        }
        assert_eq!(s.copper_graphics.len(), 2);
        assert!(
            !s.layers
                .values()
                .flatten()
                .any(|(o, _)| o == "b:drawing/d3")
        );
    }

    #[test]
    fn shapes_are_the_same_on_one_thread_and_eight() {
        let (_dir, p, id) = placed();
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let s = build(&p, &p.boards[&id]).unwrap();
                    format!("{:?}{:?}{:?}", s.layers, s.holes, s.pads)
                })
        };
        assert_eq!(run(1), run(8));
    }

    fn square_board(mm: i64) -> Board {
        Board {
            outlined_texts: false,
            mcad: None,
            name: "B".into(),
            design: crate::id::Id::parse("d", "design").unwrap(),
            preset: "jlc-2l".into(),
            outline: super::super::file::Contour::rect(mm * 1_000_000, mm * 1_000_000),
            cutouts: vec![],
            stackup: None,
        }
    }

    fn rect_cut(x0: i64, y0: i64, x1: i64, y1: i64) -> (String, Region) {
        let s =
            super::super::testing::rect(Point::new((x0 + x1) / 2, (y0 + y1) / 2), x1 - x0, y1 - y0);
        let Piece::Region(r) = s.parts[0].piece.clone() else {
            unreachable!()
        };
        ("b:J1".into(), r)
    }

    fn region(e: &Effective) -> Region {
        let Piece::Region(r) = &e.region.parts[0].piece else {
            panic!("{:?}", e.region)
        };
        r.clone()
    }

    #[test]
    fn a_cut_well_inside_is_an_exact_hole() {
        let e = effective(
            &square_board(10),
            &[rect_cut(4_000_000, 4_000_000, 6_000_000, 6_000_000)],
        );
        assert!(e.notices.is_empty(), "{:?}", e.notices);
        assert_eq!(region(&e).holes.len(), 1);
        assert_eq!(e.region.approximate, None);
        assert_eq!(e.edges.parts.len(), 2);
    }

    #[test]
    fn a_cut_across_the_edge_notches_the_outline() {
        let e = effective(
            &square_board(10),
            &[rect_cut(4_000_000, 9_000_000, 6_000_000, 11_000_000)],
        );
        assert!(e.notices.is_empty(), "{:?}", e.notices);
        let r = region(&e);
        assert!(r.holes.is_empty());
        assert_eq!(
            r.outer.edges().len(),
            8,
            "the square with a notch in its top"
        );
        assert_eq!(e.region.approximate, Some(10));
    }

    #[test]
    fn a_cut_touching_the_edge_from_inside_notches_it_too() {
        // Its top edge lies on the outline's: not 10 nm inside, so not a hole.
        let e = effective(
            &square_board(10),
            &[rect_cut(4_000_000, 8_000_000, 6_000_000, 10_000_000)],
        );
        let r = region(&e);
        assert!(r.holes.is_empty());
        assert_eq!(r.outer.edges().len(), 8);
    }

    #[test]
    fn a_cut_outside_is_a_warning_and_cuts_nothing() {
        let e = effective(
            &square_board(10),
            &[rect_cut(12_000_000, 0, 13_000_000, 1_000_000)],
        );
        assert_eq!(e.notices.len(), 1);
        assert_eq!(e.notices[0].error.code, Code::BoardEdgeCutOutside);
        assert_eq!(e.region, outline_of_file(&square_board(10)).0);
        assert_eq!(e.edges, outline_of_file(&square_board(10)).1);
    }

    #[test]
    fn a_cut_splitting_the_board_is_refused_and_the_file_outline_kept() {
        let e = effective(
            &square_board(10),
            &[rect_cut(4_000_000, -1_000_000, 6_000_000, 11_000_000)],
        );
        assert_eq!(e.notices[0].error.code, Code::BoardOutlineInvalid);
        assert_eq!(e.region, outline_of_file(&square_board(10)).0);
    }

    #[test]
    fn two_cuts_that_meet_are_cut_together() {
        let e = effective(
            &square_board(10),
            &[
                rect_cut(3_000_000, 3_000_000, 5_000_000, 5_000_000),
                rect_cut(4_000_000, 4_000_000, 6_000_000, 6_000_000),
            ],
        );
        assert!(e.notices.is_empty(), "{:?}", e.notices);
        assert_eq!(region(&e).holes.len(), 1, "one hole, their union");
    }

    /// ryueda 16.F: a via matching a style with a mask takes the
    /// style's; one matching none keeps `via_mask`'s (tented here).
    #[test]
    fn a_via_styles_mask_sets_its_vias_mask() {
        let (_d0, p0, _) = placed();
        let net = a_net(&p0);
        let via = |d: i64| {
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[30000000,30000000],"diameter_nm":{d},"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
                ),
            )
        };
        let rules = (
            "boards/b/rules.json".to_owned(),
            r#"{"defaults":{"via_styles":[{"diameter_nm":600000,"drill_nm":300000,"id":"open","mask":"untented"}]},"format":3,"kind":"ryueda.board-rules"}"#.to_owned(),
        );
        let (_d1, p1, id) = placed_with(&[via(600_000), rules.clone()]);
        let s = build(&p1, &p1.boards[&id]).unwrap();
        assert_eq!(s.vias[0].mask, crate::board::rules::ViaMask::Untented);
        let (_d2, p2, id) = placed_with(&[via(650_000), rules]);
        let s = build(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(s.vias[0].mask, crate::board::rules::ViaMask::Tented);
    }

    /// #2664: a via's mask follows a rule scoped by its style or a layer.
    #[test]
    fn a_vias_mask_follows_a_rule_by_its_style_or_layer() {
        use serde_json::json;
        let (_d0, p0, id) = placed();
        let net = a_net(&p0);
        let via = json!({"at": [30_000_000, 30_000_000], "diameter_nm": 600_000,
            "drill_nm": 300_000, "format": 1, "kind": "ryueda.via", "net": net});
        let mask = |scope: serde_json::Value| {
            let rules = json!({"format": 3, "kind": "ryueda.board-rules",
                "defaults": {"via_styles": [
                    {"id": "small", "diameter_nm": 600_000, "drill_nm": 300_000},
                    {"id": "big", "diameter_nm": 900_000, "drill_nm": 300_000}]},
                "scoped": {"open": {"priority": 1, "scope": scope,
                    "set": {"via_mask": "untented"}}}});
            let (_d, p, _) = placed_with(&[
                ("boards/b/vias/v1.json".into(), via.to_string()),
                ("boards/b/rules.json".into(), rules.to_string()),
            ]);
            build(&p, &p.boards[&id]).unwrap().vias[0].mask
        };
        use crate::board::rules::ViaMask::{Tented, Untented};
        assert_eq!(mask(json!({"via_style": "small"})), Untented);
        assert_eq!(mask(json!({"via_style": "big"})), Tented);
        assert_eq!(mask(json!({"layer": ["bottom"]})), Untented);
        // Which via is the rule's is asked, not guessed: `not` holds too.
        assert_eq!(mask(json!({"not": {"via_style": "big"}})), Untented);
    }

    #[test]
    fn an_untented_via_opens_the_mask_on_both_sides_and_others_dont() {
        let (_d0, p0, _) = placed();
        let net = a_net(&p0);
        let via = (
            "boards/b/vias/v1.json".to_owned(),
            format!(
                r#"{{"at":[30000000,30000000],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
            ),
        );
        let with = |mask: &str| {
            placed_with(&[
                via.clone(),
                (
                    "boards/b/rules.json".into(),
                    format!(
                        r#"{{"defaults":{{"via_mask":"{mask}"}},"format":3,"kind":"ryueda.board-rules"}}"#
                    ),
                ),
            ])
        };
        let (_d1, p1, id) = with("untented");
        let s = build(&p1, &p1.boards[&id]).unwrap();
        assert_eq!(s.vias[0].mask, crate::board::rules::ViaMask::Untented);
        for side in ["mask.top", "mask.bottom"] {
            let (_, sh) = s.layers[side]
                .iter()
                .find(|(o, _)| o == "b:via/v1")
                .unwrap_or_else(|| panic!("an opening on {side}"));
            let b = sh.bounds().unwrap();
            assert_eq!(b.max.x - b.min.x, 600_000, "jlc-2l opens 1:1");
        }
        let (_d2, p2, _) = with("plugged");
        let s = build(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(s.vias[0].mask, crate::board::rules::ViaMask::Plugged);
        assert!(
            s.layers
                .get("mask.top")
                .into_iter()
                .flatten()
                .all(|(o, _)| o != "b:via/v1")
        );
    }

    /// #1922: a plated hole's ring is opened as the mask rules say of it,
    /// the board's or one scoped to holes; its own `tented` wins over both.
    #[test]
    fn a_plated_holes_opening_follows_the_mask_rules() {
        let with = |tented: bool, rules: &str| {
            let hole = format!(
                r#"{{"at":[30000000,30000000],"drill_nm":3200000,"format":{},"kind":"ryueda.hole","pad_nm":6000000,"plated":true{}}}"#,
                if tented { 4 } else { 1 },
                if tented { r#","tented":true"# } else { "" }
            );
            let mut extra = vec![("boards/b/holes/h1.json".to_owned(), hole)];
            if !rules.is_empty() {
                extra.push((
                    "boards/b/rules.json".to_owned(),
                    format!(r#"{{"format":3,"kind":"ryueda.board-rules",{rules}}}"#),
                ));
            }
            let (_d, p, id) = placed_with(&extra);
            let s = build(&p, &p.boards[&id]).unwrap();
            let ring = s
                .pads
                .iter()
                .find(|x| x.reference == "b:hole/h1")
                .expect("the hole's ring");
            // Its opening's width and source on each side.
            [0, 1].map(|side| {
                ring.mask[side].as_ref().map(|m| {
                    let b = m.bounds().unwrap();
                    (
                        b.max.x - b.min.x,
                        ring.openings.mask[side].as_ref().unwrap().source.clone(),
                    )
                })
            })
        };
        let both = |w: i64, by: &str| [Some((w, by.to_owned())), Some((w, by.to_owned()))];
        let board = r#""defaults":{"mask":{"expansion_nm":100000}}"#;
        let holes = r#""scoped":{"h":{"priority":1,"scope":{"kind":"hole"},"set":{"mask":{"expansion_nm":100000}}}}"#;
        let none = r#""defaults":{"mask":{"none":true}}"#;
        assert_eq!(with(false, ""), both(6_000_000, "preset:jlc-2l"));
        assert_eq!(with(false, board), both(6_200_000, "board"));
        assert_eq!(with(false, holes), both(6_200_000, "rule:h"));
        assert_eq!(with(false, none), [None, None]);
        for rules in ["", board, holes, none] {
            assert_eq!(with(true, rules), [None, None], "{rules}");
        }
        // Rules that say nothing of openings leave it the preset's.
        let other = r#""defaults":{"clearance_nm":150000}"#;
        assert_eq!(with(false, other), with(false, ""));
    }

    /// #2664: a rule scoped by a part class or a category opens what one
    /// naming the part does; only the part's own name did.
    #[test]
    fn openings_follow_a_rule_scoped_by_what_its_part_is() {
        let (_d0, p0, id) = placed();
        let b0 = &p0.boards[&id];
        let design = &b0.board.item.as_ref().unwrap().design;
        let (nl, occs) = occ::occurrences(&p0, design).unwrap();
        let categories = crate::board::rules::part_categories(&p0, design, &nl);
        let o = (occs.iter())
            .find(|o| categories.contains_key(&o.reference))
            .expect("a part of a library component");
        let part = o.refdes.clone().unwrap();
        let category = &categories[&o.reference];
        // Every pad the rule opens, by the scope given.
        let opened = |scope: serde_json::Value, class: serde_json::Value| -> Vec<String> {
            let rules = serde_json::json!({"format": 3, "kind": "ryueda.board-rules",
                "part_classes": {"c": class},
                "scoped": {"grow": {"priority": 2, "scope": scope,
                    "set": {"mask": {"expansion_nm": 50_000}, "paste": {"margin_nm": -20_000}}}}});
            let (_d, p, _) = placed_with(&[("boards/b/rules.json".into(), rules.to_string())]);
            let s = build(&p, &p.boards[&id]).unwrap();
            let by = |c: &Option<super::super::opening::Change>| {
                c.as_ref().is_some_and(|c| c.source == "rule:grow")
            };
            (s.pads.iter())
                .filter(|x| x.openings.mask.iter().chain(&x.openings.paste).any(by))
                .map(|x| x.reference.clone())
                .collect()
        };
        use serde_json::json;
        let one = json!({"part": part});
        let want = opened(one.clone(), one.clone());
        assert!(!want.is_empty());
        assert_eq!(opened(json!({"part_class": "c"}), one.clone()), want);
        let of = json!({"category": category});
        let all = opened(of.clone(), one.clone());
        assert!(want.iter().all(|x| all.contains(x)), "{category}: {all:?}");
        // A class by category, and one whose members are others.
        assert_eq!(opened(json!({"part_class": "c"}), of), all);
        let others = opened(json!({"part_class": "c"}), json!({"not": one}));
        assert!(want.iter().all(|x| !others.contains(x)), "{others:?}");
    }

    fn drill(d: i64) -> Option<crate::footprint::Drill> {
        Some(crate::footprint::Drill::Round {
            diameter_nm: d,
            offset: Default::default(),
        })
    }

    /// [`placed`]'s board, built with `rules` and every pad 1 mm round,
    /// `made` so, drilled `drill`, on the `copper` layers, open to the mask
    /// on both sides and to paste on the top (#2734).
    fn round_pads(
        rules: Option<&str>,
        made: crate::footprint::PadKind,
        drill: Option<crate::footprint::Drill>,
        copper: &[&str],
    ) -> BoardShapes {
        let file = rules.map(|r| ("boards/b/rules.json".into(), r.into()));
        let (_d, mut p, id) = placed_with(&Vec::from_iter(file));
        for lib in Arc::make_mut(&mut p.libraries).values_mut().flatten() {
            for f in lib.footprints.values_mut() {
                for pad in f.item.as_mut().unwrap().pads.values_mut() {
                    pad.kind = made;
                    pad.shape = crate::footprint::PadShape::Circle;
                    pad.size = [1_000_000, 1_000_000];
                    pad.drill = drill.clone();
                    pad.stack = None;
                    pad.margins = Default::default();
                    pad.layers = (copper.iter())
                        .chain(&["mask.top", "mask.bottom", "paste.top"])
                        .map(|l| (*l).to_owned())
                        .collect();
                }
            }
        }
        build(&p, &p.boards[&id]).unwrap()
    }

    /// #2734: a mounting hole's mask and paste files are what they were
    /// before pads were sorted by their copper: a `th_pad` rule resizes its
    /// openings and an `smd_pad` rule doesn't.
    #[test]
    fn a_mounting_holes_mask_file_follows_th_pad_and_not_smd_pad() {
        let sw = ryu_gerber::Software {
            vendor: "v".into(),
            application: "a".into(),
            version: "0".into(),
        };
        let files = |scoped: serde_json::Value| -> Vec<String> {
            let rules = serde_json::json!({"format": 3, "kind": "ryueda.board-rules",
                "scoped": scoped});
            // As KiCad's footprints have one: a hole on the mask alone.
            let s = round_pads(
                Some(&rules.to_string()),
                crate::footprint::PadKind::Npth,
                drill(1_000_000),
                &[],
            );
            assert!((s.pads.iter()).all(|p| !p.top && !p.bottom && !p.inner));
            let names = ["mask-top", "mask-bottom", "paste-top"];
            let all = super::super::fab::layers("b", &s).unwrap();
            let some: Vec<_> = (all.into_iter())
                .filter(|f| names.contains(&f.function.as_str()))
                .map(|f| {
                    assert!(!f.layer.items.is_empty(), "{}", f.function);
                    format!("{:?}", ryu_gerber::gerber::write(&f.layer, &sw).unwrap())
                })
                .collect();
            assert_eq!(some.len(), 3);
            some
        };
        let rule = |kind: serde_json::Value, mask: i64| {
            serde_json::json!({"priority": mask, "scope": kind,
                "set": {"mask": {"expansion_nm": mask}, "paste": {"margin_nm": -mask}}})
        };
        use serde_json::json;
        let (smd, th) = (json!({"kind": "smd_pad"}), json!({"kind": "th_pad"}));
        let none = files(json!({}));
        assert_eq!(files(json!({"smd": rule(smd.clone(), 31_000)})), none);
        // Both, the surface rule the stronger: as one rule for every pad.
        let every = files(json!({"all": rule(json!({"kind": "pad"}), 73_000)}));
        assert_ne!(every, none);
        let both = json!({"smd": rule(smd, 90_000), "th": rule(th, 73_000)});
        assert_eq!(files(both), every);
    }

    /// #2734: a mask or paste rule scoped by `smd_pad` or `th_pad` sorts a
    /// pad by its copper, as DRC does, not by its drill. A hole with no
    /// copper stays `th_pad` to them, so a mounting hole's mask is what it
    /// was.
    #[test]
    fn openings_sort_pads_by_their_copper_as_drc_does() {
        use crate::footprint::PadKind as Made;
        use crate::query::Kind;
        let rules = r#"{"format":3,"kind":"ryueda.board-rules","scoped":{
            "smd":{"priority":1,"scope":{"kind":"smd_pad"},
                "set":{"mask":{"expansion_nm":31000},"paste":{"margin_nm":-11000}}},
            "th":{"priority":2,"scope":{"kind":"th_pad"},
                "set":{"mask":{"expansion_nm":73000},"paste":{"margin_nm":-17000}}}}}"#;
        // Each pad 1 mm round. Its rule, and the kind DRC has it as.
        for (what, made, drill, copper, rule, kind) in [
            (
                "surface",
                Made::Smd,
                None,
                &["copper.top"][..],
                "smd",
                Kind::SmdPad,
            ),
            (
                "plated through",
                Made::Through,
                drill(500_000),
                &["copper.all"],
                "th",
                Kind::ThPad,
            ),
            (
                "both sides, no drill",
                Made::Smd,
                None,
                &["copper.top", "copper.bottom"],
                "th",
                Kind::ThPad,
            ),
            (
                "unplated, copper on one side",
                Made::Npth,
                drill(500_000),
                &["copper.top"],
                "smd",
                Kind::SmdPad,
            ),
            // No copper: DRC never asks, and `query` says `smd_pad`.
            (
                "a mounting hole",
                Made::Npth,
                drill(1_000_000),
                &["copper.all"],
                "th",
                Kind::SmdPad,
            ),
        ] {
            let s = round_pads(Some(rules), made, drill, copper);
            assert!(!s.pads.is_empty(), "{what}");
            let (mask, paste) = match rule {
                "smd" => (31_000, -11_000),
                _ => (73_000, -17_000),
            };
            for x in &s.pads {
                assert_eq!(x.kind(), kind, "{what}");
                let said = |c: &Option<super::super::opening::Change>| {
                    c.as_ref().map(|c| (c.source.clone(), c.change_nm))
                };
                let want = Some((format!("rule:{rule}"), mask));
                assert_eq!(said(&x.openings.mask[0]), want, "{what}");
                assert_eq!(said(&x.openings.mask[1]), want, "{what}");
                let want = Some((format!("rule:{rule}"), paste));
                assert_eq!(said(&x.openings.paste[0]), want, "{what}");
            }
        }
    }

    /// ryueda 16.B: a scoped mask rule grows one part's openings,
    /// `mask.none` takes the others' away and shrinks their paste, and a
    /// board without opening rules builds as before.
    #[test]
    fn openings_follow_the_rules_and_only_when_there_are_some() {
        let (_d0, p0, id) = placed();
        let before = build(&p0, &p0.boards[&id]).unwrap();
        // A pad whose opening is the preset's (no margin of its own).
        let first = before
            .pads
            .iter()
            .find(|x| {
                x.openings.mask[0]
                    .as_ref()
                    .is_some_and(|c| c.source.starts_with("preset:"))
            })
            .expect("a pad opened by the preset")
            .clone();
        let part = first
            .reference
            .split(':')
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"grow":{{"priority":2,"scope":{{"part":"{part}"}},"set":{{"mask":{{"expansion_nm":50000}}}}}},"bare":{{"priority":1,"scope":{{"not":{{"part":"{part}"}}}},"set":{{"mask":{{"none":true}},"paste":{{"margin_nm":-20000}}}}}}}}}}"#
        );
        let (_d1, p1, _) = placed_with(&[("boards/b/rules.json".into(), rules)]);
        let after = build(&p1, &p1.boards[&id]).unwrap();
        let w = |sh: &Shape| {
            let b = sh.bounds().unwrap();
            b.max.x - b.min.x
        };
        let grown = after
            .pads
            .iter()
            .find(|x| x.reference == first.reference)
            .unwrap();
        // 50 µm a side wider, from its rule.
        assert_eq!(
            w(grown.mask[0].as_ref().unwrap()),
            w(first.mask[0].as_ref().unwrap()) + 100_000
        );
        assert_eq!(grown.openings.mask[0].as_ref().unwrap().source, "rule:grow");
        // Every other part's pads: no mask opening; paste 20 µm a side
        // smaller where the rule set it.
        let others: Vec<&PadInfo> = after
            .pads
            .iter()
            .filter(|x| !x.reference.contains(&format!(":{part}/")))
            .collect();
        assert!(!others.is_empty());
        for x in others {
            assert!(
                x.mask[0].is_none() && x.mask[1].is_none(),
                "{}",
                x.reference
            );
            for c in x.openings.paste.iter().flatten() {
                if c.source.starts_with("rule:") {
                    assert_eq!((c.change_nm, c.source.as_str()), (-20_000, "rule:bare"));
                }
            }
        }
        // Without opening rules, every shape is as before.
        let (_d2, p2, _) = placed_with(&[(
            "boards/b/rules.json".into(),
            r#"{"defaults":{"clearance_nm":120000},"format":1,"kind":"ryueda.board-rules"}"#.into(),
        )]);
        let plain = build(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(
            format!("{:?}", plain.layers),
            format!("{:?}", before.layers)
        );
    }

    /// The `i`th placement of board `b` given its designator at `at` in
    /// the part's frame (ryueda 16.B).
    pub(crate) fn with_ref_at(p: &mut Project, i: usize, at: [i64; 2]) {
        with_ref(p, i, |r| r.at = Some(at));
    }

    pub(crate) fn with_ref_rotation(p: &mut Project, i: usize, rot: i64) {
        with_ref(p, i, |r| r.rotation_mdeg = Some(rot));
    }

    fn with_ref(p: &mut Project, i: usize, f: impl Fn(&mut crate::board::file::FieldPlace)) {
        let id = crate::id::Id::parse("b", "board").unwrap();
        let b = p.boards.get_mut(&id).unwrap();
        let pl = b.placements.values_mut().nth(i).unwrap();
        let pl = pl.item.as_mut().unwrap();
        f(pl.fields.reference.get_or_insert_with(Default::default));
    }

    /// A footprint's `testpoint` flag marks every pad of it, a pad's own
    /// property only that pad; neither marks nothing (ryueda 16.G).
    #[test]
    fn a_pad_is_a_test_point_by_its_footprint_or_its_property() {
        let (_d, mut p, id) = placed();
        let plain = build(&p, &p.boards[&id]).unwrap();
        assert!(plain.pads.iter().all(|x| x.testpoint.is_none()));
        let each = |p: &mut Project, f: &dyn Fn(&mut crate::footprint::Footprint)| {
            for lib in std::sync::Arc::make_mut(&mut p.libraries)
                .values_mut()
                .flatten()
            {
                for x in lib.footprints.values_mut() {
                    if let Ok(x) = x.item.as_mut() {
                        f(x);
                    }
                }
            }
        };
        each(&mut p, &|f| {
            if let Some(pad) = f.pads.values_mut().next() {
                pad.property = Some(crate::footprint::PadProperty::Testpoint);
            }
        });
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(s.pads.iter().any(|x| x.testpoint == Some("pad")));
        assert!(s.pads.iter().any(|x| x.testpoint.is_none()));
        each(&mut p, &|f| f.flags.push(crate::footprint::Flag::Testpoint));
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(s.pads.iter().all(|x| x.testpoint == Some("footprint")));
    }

    /// Every footprint in `p` given the edge graphic `g` (ryueda 9.A).
    pub(crate) fn with_edge(p: &mut Project, g: serde_json::Value) {
        let mut g = g;
        g["layer"] = json!("edge");
        let g: crate::footprint::Graphic = serde_json::from_value(g).unwrap();
        for lib in std::sync::Arc::make_mut(&mut p.libraries)
            .values_mut()
            .flatten()
        {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    f.graphics
                        .insert(crate::id::Id::parse("edge1", "g").unwrap(), g.clone());
                }
            }
        }
    }

    /// Every footprint in `p` given the graphic `g` on `layer` (#1381).
    pub(crate) fn with_graphic(p: &mut Project, layer: &str, g: serde_json::Value) {
        let mut g = g;
        g["layer"] = json!(layer);
        let g: crate::footprint::Graphic = serde_json::from_value(g).unwrap();
        for lib in std::sync::Arc::make_mut(&mut p.libraries)
            .values_mut()
            .flatten()
        {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    f.graphics
                        .insert(crate::id::Id::parse("cu1", "g").unwrap(), g.clone());
                }
            }
        }
    }

    #[test]
    fn a_closed_edge_graphic_is_a_cut_placed_with_its_part() {
        let (_dir, mut p, id) = placed();
        with_edge(
            &mut p,
            json!({"type": "rect", "start": [-200_000, -200_000], "end": [200_000, 200_000], "width_nm": 50_000}),
        );
        let ps = pieces(&p, &p.boards[&id], None).unwrap();
        let s = assemble(&p, &p.boards[&id], &ps, &[]).unwrap();
        assert!(
            !s.notices
                .iter()
                .any(|n| n.error.code == Code::BoardFootprintUnsupported),
            "{:?}",
            s.notices
        );
        let placed: std::collections::BTreeSet<&str> =
            s.pads.iter().map(|p| p.occurrence.as_str()).collect();
        let cuts: Vec<&(String, Region)> =
            ps.by.values().flat_map(|(_, o)| o.cuts.iter()).collect();
        assert_eq!(cuts.len(), placed.len());
        // Each cut is the 0.4 mm square, centred on its part's place on
        // the 5 mm grid at y = 10 mm.
        for (_, r) in cuts {
            let b = r.outer.bounds();
            assert_eq!((b.max.x - b.min.x, b.max.y - b.min.y), (400_000, 400_000));
            assert_eq!((b.min.y + b.max.y) / 2, 10_000_000);
            assert_eq!(((b.min.x + b.max.x) / 2) % 5_000_000, 0);
            assert!(r.outer.area2() > 0.0, "counterclockwise");
        }
    }

    #[test]
    fn an_open_edge_graphic_still_leaves_its_part_out() {
        let (_dir, mut p, id) = placed();
        with_edge(
            &mut p,
            json!({"type": "line", "start": [0, 0], "end": [1_000_000, 0], "width_nm": 50_000}),
        );
        let s = build(&p, &p.boards[&id]).unwrap();
        let n = s
            .notices
            .iter()
            .find(|n| n.error.code == Code::BoardFootprintUnsupported)
            .unwrap();
        assert!(
            n.error.message.contains("doesn't close"),
            "{}",
            n.error.message
        );
    }

    #[test]
    fn pads_carry_their_own_pour_connections() {
        use crate::footprint::{Thermal, ZoneConnect};
        let (_dir, mut p, id) = placed();
        for lib in std::sync::Arc::make_mut(&mut p.libraries)
            .values_mut()
            .flatten()
        {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    let mut pads = f.pads.values_mut();
                    if let Some(a) = pads.next() {
                        a.margins.zone_connect = Some(ZoneConnect::Solid);
                    }
                    if let Some(b) = pads.next() {
                        b.thermal = Some(Thermal {
                            spoke_nm: 300_000,
                            gap_nm: 400_000,
                            angle_mdeg: None,
                        });
                    }
                }
            }
        }
        let s = build(&p, &p.boards[&id]).unwrap();
        assert!(s.pads.iter().any(|x| x.connect == Some(ZoneConnect::Solid)));
        assert!(s.pads.iter().any(|x| x.thermal == Some((400_000, 300_000))));
    }

    #[test]
    fn a_whole_pour_fills_its_layer() {
        let (_d, p0, id) = placed();
        let net = a_net(&p0);
        let pour = super::super::pour::Pour::whole(&net, super::super::file::CopperLayer::Top);
        let text = crate::doc::to_string(&pour, super::super::file::POUR_KIND, 1);
        let (_d, p, _) = placed_with(&[("boards/b/pours/p1.json".into(), text)]);
        let s = build(&p, &p.boards[&id]).unwrap();
        assert_eq!(s.pours.len(), 1);
        assert!(!s.pours[0].regions.is_empty());
        assert!(
            s.layers["copper.top"]
                .iter()
                .any(|(owner, _)| owner == "b:pour/p1")
        );
        let built = super::super::layout::build("b", &s);
        let items: Vec<_> = built
            .layout
            .items
            .iter()
            .filter(|(k, _)| matches!(k, super::super::layout::Key::Pour { id, .. } if id == "p1"))
            .collect();
        assert_eq!(items.len(), s.pours[0].regions.len());
        assert!(
            items
                .iter()
                .all(|(_, it)| it.net.as_deref() == Some(net.as_str()))
        );
    }
    #[test]
    fn a_footprint_alone_is_drawn_as_a_board_draws_it() {
        let f = crate::footprint::tests::r0402();
        let s = footprint_alone(&f);
        assert_eq!(s.n(), 2);
        assert_eq!(s.pads.len(), 2);
        assert_eq!(s.pads[0].reference, "footprint:REF**/1");
        assert!(s.layers["copper.top"].len() == 2 && s.layers.contains_key("courtyard.top"));
        assert_eq!(s.courtyards.len(), 1);
        assert!(s.notices.is_empty(), "{:?}", s.notices);
    }

    /// A pad's rotation at either end of the range, which a footprint's
    /// check refuses but a file may still hold, is reduced before a board
    /// adds its placement's (7.F's review, round 3).
    #[test]
    fn a_pad_rotation_at_the_ends_of_the_range_is_placed_safely() {
        for (r, mirror, place_rot) in [(i64::MIN, true, 0), (i64::MAX, false, 90_000)] {
            let mut f = crate::footprint::tests::r0402();
            f.pads
                .get_mut(&crate::id::Id::parse("p1", "pad").unwrap())
                .unwrap()
                .rotation_mdeg = r;
            let o = Occ::new(
                crate::board::occ::OccData {
                    reference: "u1".into(),
                    refdes: Some("U1".into()),
                    value: None,
                    footprint_ref: None,
                    libraries: Vec::new(),
                    footprint_error: None,
                    nets: BTreeMap::new(),
                    dnp: false,
                    jumper: None,
                    jumper_kind: None,
                    assembly: Default::default(),
                    unconnected: Default::default(),
                },
                Some(&f),
            );
            let place = Place {
                at: Point::ORIGIN,
                rot: Mdeg::new(place_rot),
                mirror,
                scale: None,
            };
            let one = one(
                "b",
                &o,
                &f,
                place,
                preset::DEFAULT,
                2,
                &super::super::file::PartFields::default(),
                None,
            );
            let pad = one.pads.iter().find(|p| p.pad == "1").unwrap();
            let reduced = i64::from(Mdeg::new(r).get());
            let expect = i64::from(
                Mdeg::new(if mirror {
                    place_rot - reduced
                } else {
                    reduced + place_rot
                })
                .get(),
            );
            assert_eq!(pad.rotation_mdeg, expect, "{r}");
        }
    }

    #[test]
    fn a_track_with_an_arc_is_one_stroke_with_an_arc_edge() {
        use super::super::file::{Contour, CopperLayer, Op, Track};
        let t = Track {
            net: "a".into(),
            layer: CopperLayer::Top,
            width_nm: 200_000,
            points: vec![],
            path: Some(Contour {
                start: [0, 0],
                edges: vec![
                    Op::Line { to: [1_000_000, 0] },
                    Op::Arc {
                        mid: [1_707_107, 292_893],
                        to: [2_000_000, 1_000_000],
                    },
                ],
            }),
            locked: false,
        };
        let s = track_shape(&t).unwrap();
        match &s.parts[0].piece {
            Piece::Stroke(st) => {
                assert_eq!(st.path.len(), 2);
                assert!(matches!(st.path[1], ryu_board::geom::Edge::Arc(_)));
                assert_eq!(st.pen, ryu_board::geom::Pen::Round(200_000));
            }
            other => panic!("{other:?}"),
        }
        let mut bad = t;
        bad.points = vec![[0, 0], [1, 1]];
        assert!(track_shape(&bad).is_none());
    }

    /// ryueda 16.F: a back-drilled span joins nothing there. A pad on
    /// top reaches a via, in2 runs to a second via, and top again to a
    /// second pad: one net, until the first via's in2 and bottom are
    /// drilled out, and then an open.
    #[test]
    fn a_backdrilled_span_joins_nothing_there() {
        use crate::board::file::CopperLayer;
        use crate::board::testing::{MM, UM, board};
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4)
            .smd("p1", "1", (MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd(
                "p2",
                "1",
                (15 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("a"),
            )
            .via("v", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .via("w", "a", (10 * MM, 5 * MM), 300 * UM, 600 * UM)
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(MM, 5 * MM), (5 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Inner(2),
                200 * UM,
                &[(5 * MM, 5 * MM), (10 * MM, 5 * MM)],
            )
            .track(
                "t3",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(10 * MM, 5 * MM), (15 * MM, 5 * MM)],
            );
        let opens = |s: &BoardShapes| crate::board::connect::connect("b", s).report.opens.len();
        assert_eq!(opens(&s), 0);
        let v = s
            .holes
            .iter_mut()
            .find(|h| h.of == HoleOf::Via(crate::id::Id::parse("v", "via").unwrap()))
            .unwrap();
        v.backdrilled = Some(((2, 3), 500 * UM));
        assert_eq!(opens(&s), 1, "in2 no longer joins v's barrel");
    }
}
