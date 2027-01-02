//! A board's pours (design 924): `pours/<id>.json`, copper of one net on
//! one layer over a boundary (a contour, or the whole outline), filled by
//! `ryu_copper::fill` on every build. The fill is derived, never stored.

use super::file::{Contour, CopperLayer};
use super::preset::{HoleKind, Preset};
use super::rules::{PourRules, Rules};
use super::shapes::{BoardShapes, HoleOf};
use crate::error::Code;
use crate::fault::Fault;
use crate::id::Id;
use crate::query::Kind;
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::Shape;
use ryu_copper::fill::{self, Ask, BOUND, ThermalPad};
use ryu_copper::measure::{Body, BodyOptions};
use ryu_copper::poly::{self, Polygons};
use serde::{Deserialize, Serialize};

pub use super::file::{POUR_KIND, POURS};

/// How a pour meets its net's pads and vias (ryueda 16.C: `none` too, an
/// item left unconnected and cleared by the gap).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Connect {
    #[default]
    Thermal,
    Solid,
    None,
}

impl Connect {
    fn is_thermal(&self) -> bool {
        *self == Connect::Thermal
    }
}

/// The thermal spokes a pad wants when no rule sets a count (ryueda
/// 15.E, #1198): one place for the rules' default, the finding and its
/// documented `wanted`.
pub const WANTED_SPOKES: u8 = 2;

/// A pad or via a fill reaches by spokes (ryueda 16.C: what it wants
/// too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thermal {
    /// Its reference: `<board>:<refdes>/<pad>` or `<board>:via/<id>`.
    pub pad: String,
    pub kept: u8,
    pub wanted: u8,
    /// Where `wanted` came from ([`super::rules::ConnectOf::spokes_source`]).
    pub source: String,
    /// The connection's thermal gap and spoke width (ryueda 15.E, #1250).
    pub gap_nm: i64,
    pub spoke_nm: i64,
    /// What those were asked to be, when the pour holds more (#2677).
    pub gap_raised: Option<super::rules::Raised>,
    pub spoke_raised: Option<super::rules::Raised>,
}

/// A pour's subject to the rules (ryueda 16.C): its net, `plane` when
/// whole, its layer by position.
pub(crate) fn pour_subject<'a>(
    rules: &'a Rules,
    p: &'a Pour,
    layer: &'a str,
    reference: &str,
) -> crate::query::Subject<'a> {
    let mut s = rules.subject_net(Some(p.net.as_str()));
    s.kind = Some(if p.whole {
        crate::query::Kind::Plane
    } else {
        crate::query::Kind::Pour
    });
    s.layer = Some(layer);
    rules.in_rooms(&mut s, reference);
    s
}

/// An item's subject on a layer, as DRC's `subject_of` makes it (ryueda
/// 16.C), its rooms by its reference (#2216).
pub(crate) fn item_subject<'a>(
    rules: &'a Rules,
    net: Option<&'a str>,
    kind: crate::query::Kind,
    layer: &'a str,
    occ: Option<&str>,
    reference: &str,
) -> crate::query::Subject<'a> {
    let mut s = rules.subject_net(net);
    s.kind = Some(kind);
    s.layer = Some(layer);
    if let Some(p) = occ.and_then(|o| rules.parts.get(o)) {
        s.part = p.refdes.as_deref();
        s.footprint = p.footprint.as_deref();
        s.category = p.category.as_deref();
        s.part_classes = Some(&p.classes);
    }
    rules.in_rooms(&mut s, reference);
    s
}

/// What a pour does with copper its net doesn't reach.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Islands {
    #[default]
    Remove,
    Keep,
}

impl Islands {
    fn is_remove(&self) -> bool {
        *self == Islands::Remove
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThermalRule {
    pub gap_nm: i64,
    pub spoke_nm: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pour {
    pub net: String,
    pub layer: CopperLayer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contour: Option<Contour>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<Contour>,
    /// The board's outline, following its edits (a plane).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// Higher fills first; a lower pour clears it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub priority: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Connect::is_thermal")]
    pub connect: Connect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<ThermalRule>,
    /// ryueda 16.C: the spokes this pour's connections keep at most and
    /// want (2, 3 or 4); absent, as the rules say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spokes: Option<u8>,
    /// Their turn off the pads' axes, whole degrees: 0 or 45 (ryueda 16.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke_angle: Option<u16>,
    #[serde(default, skip_serializing_if = "Islands::is_remove")]
    pub islands: Islands,
}

impl Pour {
    /// A plane: `net` over the whole outline on `layer`, defaults else.
    pub fn whole(net: &str, layer: CopperLayer) -> Pour {
        Pour {
            net: net.to_owned(),
            layer,
            contour: None,
            cutouts: Vec::new(),
            whole: true,
            priority: 0,
            clearance_nm: None,
            min_width_nm: None,
            connect: Connect::Thermal,
            thermal: None,
            spokes: None,
            spoke_angle: None,
            islands: Islands::Remove,
        }
    }
}

fn contour_fault(c: &Contour, pointer: &str) -> Option<Fault> {
    let bad = |why: &str| {
        Some(
            Fault::error(Code::BoardContourInvalid, format!("a pour's contour {why}"))
                .with("pointer", pointer),
        )
    };
    match super::outline::contour(c) {
        Err(super::outline::Bad::OutOfRange) => bad("reaches past ±2^40 nm"),
        Err(super::outline::Bad::Invalid(why)) => bad(why),
        Ok(k) => {
            let r = super::outline::ring(&k);
            if r.len() < 3 || !super::outline::simple(&r) {
                bad("crosses or touches itself")
            } else {
                None
            }
        }
    }
}

/// A pour's faults on a board of `n` copper layers.
pub fn judge(p: &Pour, n: usize) -> Vec<Fault> {
    let mut out = Vec::new();
    let invalid = |msg: &str, ptr: &str| {
        Fault::error(Code::InvalidDocument, msg.to_owned()).with("pointer", ptr)
    };
    match (&p.contour, p.whole) {
        (Some(_), true) => out.push(invalid(
            "a pour is a contour or the whole board, not both",
            "/whole",
        )),
        (None, false) => out.push(invalid(
            "a pour needs a contour, or whole: true",
            "/contour",
        )),
        (Some(c), false) => out.extend(contour_fault(c, "/contour")),
        (None, true) => {}
    }
    for (i, c) in p.cutouts.iter().enumerate() {
        out.extend(contour_fault(c, &format!("/cutouts/{i}")));
    }
    if p.layer.index(n).is_none() {
        out.push(
            Fault::error(
                Code::BoardLayerNotFound,
                format!(
                    "the board has {n} copper layers and no {}; they are {}",
                    p.layer.short(),
                    super::load::layer_list(n)
                ),
            )
            .with("pointer", "/layer")
            .with("layer", p.layer.short()),
        );
    }
    for (v, ptr) in [
        (p.clearance_nm, "/clearance_nm"),
        (p.min_width_nm, "/min_width_nm"),
        (p.thermal.map(|t| t.gap_nm), "/thermal/gap_nm"),
        (p.thermal.map(|t| t.spoke_nm), "/thermal/spoke_nm"),
    ] {
        if v.is_some_and(|v| v <= 0) {
            out.push(invalid("a pour's lengths are positive", ptr));
        }
    }
    if let Some(k) = p.spokes
        && !(2..=4).contains(&k)
    {
        out.push(invalid("a pour's spokes are 2, 3 or 4", "/spokes"));
    }
    if let Some(a) = p.spoke_angle
        && a != 0
        && a != 45
    {
        out.push(invalid(
            "a pour's spokes turn 0 or 45 degrees",
            "/spoke_angle",
        ));
    }
    out
}

/// A pour's values under its preset's floor.
pub fn floors(p: &Pour, preset: &super::preset::Preset) -> Vec<Fault> {
    let mut out = Vec::new();
    let below = |what: &str, v: i64, floor: i64, ptr: &str| {
        Fault::error(
            Code::RuleBelowPreset,
            format!(
                "a pour's {what} of {v} nm is under {}'s {floor} nm",
                preset.name
            ),
        )
        .with("pointer", ptr)
    };
    if let Some(c) = p.clearance_nm.filter(|c| *c < preset.clearance_nm) {
        out.push(below("clearance", c, preset.clearance_nm, "/clearance_nm"));
    }
    if let Some(w) = p.min_width_nm.filter(|w| *w < preset.track_width_min_nm) {
        out.push(below(
            "least width",
            w,
            preset.track_width_min_nm,
            "/min_width_nm",
        ));
    }
    out
}

/// A pour as filled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PourInfo {
    pub id: Id,
    pub net: String,
    /// Whether it is a whole pour: a plane to rule scopes (ryueda 16.C).
    pub whole: bool,
    /// Its copper layer, by index.
    pub layer: usize,
    pub rules: PourRules,
    pub polygons: Polygons,
    /// What its designer drew: its boundary (its contour less its
    /// cutouts, or the board's outline for a plane) less the keepouts of
    /// pours on its layer, before any clearance. Acid traps are judged
    /// here, not on the fill (ryueda 16.D, the coxswain's ruling): a wedge
    /// the fill makes where a clearance arc meets its outline is no
    /// designer's trap.
    pub drawn: Polygons,
    /// Each kept polygon as a shape, in the polygons' order.
    pub regions: Vec<std::sync::Arc<Shape>>,
    /// Each region's tile corner and index in its tile (ryueda 7.E).
    pub places: Vec<(i64, i64, u32)>,
    pub islands_removed: usize,
    /// Regions (by index) whose contact with the net's copper was uncertain.
    pub uncertain: Vec<usize>,
    /// Each thermal pad's or via's reference, its kept spokes and those
    /// wanted (ryueda 16.C).
    pub thermals: Vec<Thermal>,
    /// The fill by tile (ryueda 7.E): the next fill reuses the tiles
    /// whose inputs held.
    pub tiled: fill::Tiled,
    /// What the fill grew: the next fill reuses each obstacle whose shape
    /// and growth held. Derived; never compared.
    pub grown: std::sync::Arc<Grown>,
    /// A hash of the pour's file and its resolved rules (ryueda 25.A):
    /// an edit keeps the fill whole only while it holds.
    pub source: [u8; 32],
    /// The box its fill can't leave ([`area_box`]), kept for the next
    /// fill while `source` holds (ryueda 25.A).
    pub area: Option<Rect>,
    /// The pours it was filled after, each with its own `source`, in the
    /// order they fill: all that other pours had to do with this fill. An
    /// edit keeps it only while the same pours, as they were, shape it
    /// (#2144's review: one that went, or left the layer, gives back what
    /// it cut).
    pub after: Vec<(Id, [u8; 32])>,
    /// What lint sums over the fill ([`PourInfo::sums`]). Derived; never
    /// compared.
    pub summed: Summed,
}

/// A fill's sums, made when first asked and carried with the pour while no
/// edit fills it again.
#[derive(Clone, Debug, Default)]
pub struct Summed(std::sync::OnceLock<Sums>);

impl PartialEq for Summed {
    fn eq(&self, _: &Summed) -> bool {
        true
    }
}

impl Eq for Summed {}

/// See [`PourInfo::sums`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sums {
    /// Twice the fill's area.
    pub area2: i128,
    /// How many pieces it is, its tiles' joined over their seams.
    pub pieces: usize,
}

impl PourInfo {
    /// Its area and pieces. Whole-board rules read every pour's on every
    /// write, and a write fills few of them again: a new fill is a new
    /// `PourInfo`, so the sums are never another fill's.
    pub fn sums(&self) -> Sums {
        let of = || Sums {
            area2: self.polygons.area2(),
            pieces: self.count(),
        };
        let s = *self.summed.0.get_or_init(of);
        debug_assert_eq!(s, of(), "a fill changed under its sums");
        s
    }

    fn count(&self) -> usize {
        if self.tiled.tiles.is_empty() {
            return self.polygons.polygons.len();
        }
        let mut at = std::collections::BTreeMap::<(Point, u32), usize>::new();
        for (t, i, _) in self.tiled.pieces() {
            let k = at.len();
            at.insert((self.tiled.tiles[t].at, i as u32), k);
        }
        let mut of: Vec<usize> = (0..at.len()).collect();
        fn root(of: &mut [usize], mut i: usize) -> usize {
            while of[i] != i {
                of[i] = of[of[i]];
                i = of[i];
            }
            i
        }
        let mut n = at.len();
        for (a, i, b, j) in &self.tiled.joins {
            let (Some(&a), Some(&b)) = (at.get(&(*a, *i)), at.get(&(*b, *j))) else {
                continue;
            };
            let (a, b) = (root(&mut of, a), root(&mut of, b));
            if a != b {
                of[a.max(b)] = a.min(b);
                n -= 1;
            }
        }
        n
    }
}

/// The hash a fill's [`PourInfo::source`] holds: the pour as its file
/// says it and the rules it resolved.
pub(crate) fn source_of(p: &Pour, r: &PourRules) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&serde_json::to_vec(p).expect("a pour serializes"));
    h.update(format!("{r:?}").as_bytes());
    *h.finalize().as_bytes()
}

/// Where an edit's copper lay (ryueda 25.A): a box, before or after the
/// edit, on one copper layer by index, or on all (`None`: a hole, or
/// copper whose layers aren't told). No box is the whole layer: a keepout, which every pour of its layers is
/// cut by, however far (the cut's error bound counts it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reached {
    pub rect: Option<Rect>,
    pub layer: Option<usize>,
    /// How much farther than [`keep_reach`] it reaches a pour: a pad's own
    /// thermal, since the board's bound no longer knows a pad that went;
    /// and, for a pad or via, a tile, since a pour's own net's pads and
    /// vias are obstacles to every tile it lies in, inside its area or
    /// not (their gaps move its error bound).
    pub by: i64,
}

/// How far from its area's box copper can lie and still change a pour's
/// fill (ryueda 25.A): a bound, wider than any need the fill asks, so a
/// pour no edit came this near is kept whole. Each term is the widest the
/// fill can grow by:
/// - another net's copper is cut out by the pair's need: the widest
///   clearance any rule sets (plane clearances among them), or the
///   pour's own, which nothing floors it under;
/// - a hole's wall by its hole clearance, a rule's or the preset's;
/// - a thermal pad's spokes leave its copper by the gap (never under the
///   clearance) and run a spoke (never under the least width) further,
///   past the area's edge for a pad beside it: so a pad a thermal off the
///   area has spokes into it, and copper by those spokes cuts them. Two
///   thermals and the widest need bound it.
///
/// The pads' own thermals are read from `s`, the shapes the fill reads.
pub fn keep_reach(rules: &Rules, preset: &Preset, s: &BoardShapes, p: &Pour) -> i64 {
    KeepBound::of(rules, preset, s).reach(&rules.pour(p))
}

/// [`keep_reach`]'s terms that are the board's, not a pour's: read once
/// for every pour of a fill.
struct KeepBound {
    clearance: i64,
    hole: i64,
    gap: i64,
    spoke: i64,
}

impl KeepBound {
    fn of(rules: &Rules, preset: &Preset, s: &BoardShapes) -> KeepBound {
        let clearance = rules.widest_clearance();
        let hole = [HoleKind::Via, HoleKind::Pth, HoleKind::Npth]
            .into_iter()
            .flat_map(|k| {
                [
                    preset.hole_clearance(k, false),
                    preset.hole_clearance(k, true),
                ]
            })
            .chain(rules.widest_of(|x| x.hole_clearance_nm))
            .max()
            .unwrap_or(0);
        let (pad_gap, pad_spoke) = s
            .pads
            .iter()
            .filter_map(|x| x.thermal)
            .fold((0, 0), |(g, k), (a, b)| (g.max(a), k.max(b)));
        let gap = [
            THERMAL_NM_DEFAULT,
            pad_gap,
            clearance,
            rules
                .widest_of(|x| x.connect.as_ref().and_then(|c| c.gap_nm))
                .unwrap_or(0),
            rules
                .widest_of(|x| x.pour.as_ref().and_then(|c| c.thermal_gap_nm))
                .unwrap_or(0),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let spoke = [
            THERMAL_NM_DEFAULT,
            pad_spoke,
            preset.track_width_min_nm,
            rules.widest_of(|x| x.track_width_nm).unwrap_or(0),
            rules
                .widest_of(|x| x.connect.as_ref().and_then(|c| c.spoke_nm))
                .unwrap_or(0),
            rules
                .widest_of(|x| x.pour.as_ref().and_then(|c| c.thermal_spoke_nm))
                .unwrap_or(0),
            rules
                .widest_of(|x| x.pour.as_ref().and_then(|c| c.min_width_nm))
                .unwrap_or(0),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        KeepBound {
            clearance,
            hole,
            gap,
            spoke,
        }
    }

    /// Where the spokes of a pad or via beside an edit lie (#2144's
    /// review): a spoke starts at its pad's centre and is judged whole, so
    /// copper beside a large pad's far end blocks a spoke of a pour well
    /// past the copper's own reach. The box of every spoke a pour of `rs`
    /// could give each pad and via of `s` that a box of `reached` comes
    /// near, on that box's layer. A pad the edit itself changed is in
    /// `reached`, before and after.
    fn spokes(&self, rs: &[PourRules], s: &BoardShapes, reached: &[Reached]) -> Vec<Reached> {
        let most = |get: fn(&PourRules) -> i64| rs.iter().map(get).max().unwrap_or(0);
        let need = reach(
            self.clearance
                .max(self.hole)
                .max(most(|r| r.clearance.value)),
        ) + 1;
        let gap = reach(self.gap.max(most(|r| r.gap.value))).max(need);
        let spoke = self
            .spoke
            .max(most(|r| r.spoke.value))
            .max(most(|r| r.min_width.value));
        let near = |a: &Rect, b: &Rect| {
            a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
        };
        let wide: Vec<(Rect, Option<usize>)> = reached
            .iter()
            .filter_map(|x| Some((widened(x.rect?, need + x.by), x.layer)))
            .collect();
        let Some(all) = wide.iter().map(|(b, _)| *b).reduce(|a, b| a.union(b)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut put = |at: Point, half: i64| {
            let d = half + gap + 2 * spoke;
            let b = widened(Rect::new(at, at), d);
            if near(&b, &all) {
                for (x, layer) in &wide {
                    let one = Reached {
                        rect: Some(b),
                        layer: *layer,
                        by: 0,
                    };
                    if near(&b, x) && out.last() != Some(&one) {
                        out.push(one);
                    }
                }
            }
        };
        // A pad's half diagonal is under its half sides together.
        for p in &s.pads {
            put(p.at, (p.size[0] + p.size[1]) / 2 + 1);
        }
        for v in &s.vias {
            let d = v.layers.iter().flatten().filter_map(|c| c.bounds());
            let d = d.map(|b| b.max.x - b.min.x).max().unwrap_or(0);
            put(v.at, d + 1);
        }
        out
    }

    /// The bound for a pour of rules `r`.
    fn reach(&self, r: &PourRules) -> i64 {
        let clearance = self.clearance.max(r.clearance.value);
        let gap = self.gap.max(r.gap.value).max(clearance);
        let spoke = self.spoke.max(r.spoke.value).max(r.min_width.value);
        reach(2 * (reach(gap) + spoke) + clearance.max(self.hole)) + 1
    }
}

/// `r` grown by `by` on every side.
pub(crate) fn widened(r: Rect, by: i64) -> Rect {
    Rect::new(
        Point::new(r.min.x - by, r.min.y - by),
        Point::new(r.max.x + by, r.max.y + by),
    )
}

const THERMAL_NM_DEFAULT: i64 = super::rules::THERMAL_NM;

/// What a fill grows into an obstacle: a shape, or a hole's wall, by how
/// far.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Grow {
    Shape(Shape, i64),
    Hole(ryu_copper::layout::HoleShape, i64),
    /// A shape flattened, not grown (ryueda 8.B): most of a grow's cost,
    /// and the same whatever the clearance.
    Flat(Shape),
}

/// [`Grow`] borrowed: looked up without cloning the shape.
#[derive(Clone, Copy, Debug, Hash)]
enum GrowRef<'a> {
    Shape(&'a Shape, i64),
    Hole(ryu_copper::layout::HoleShape, i64),
    Flat(&'a Shape),
}

impl GrowRef<'_> {
    fn print(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        // SipHash with fixed keys: the same on every run (only ever a
        // key into this process's cache; equal entries are compared).
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }

    fn is(&self, g: &Grow) -> bool {
        match (self, g) {
            (GrowRef::Shape(a, d), Grow::Shape(b, e)) => d == e && *a == b,
            (GrowRef::Hole(a, d), Grow::Hole(b, e)) => d == e && a == b,
            (GrowRef::Flat(a), Grow::Flat(b)) => *a == b,
            _ => false,
        }
    }

    fn owned(&self) -> Grow {
        match self {
            GrowRef::Shape(s, d) => Grow::Shape((*s).clone(), *d),
            GrowRef::Hole(h, d) => Grow::Hole(*h, *d),
            GrowRef::Flat(s) => Grow::Flat((*s).clone()),
        }
    }
}

/// Obstacles grown, by what and how far (ryueda 7.E): a refill grows
/// only the copper that changed. Keyed by a fingerprint; entries with one
/// are told apart by what they grew.
#[derive(Clone, Debug, Default)]
pub struct Grown(std::collections::HashMap<u64, Vec<(Grow, std::sync::Arc<Polygons>)>>);

impl Grown {
    fn get(&self, k: &GrowRef) -> Option<&(Grow, std::sync::Arc<Polygons>)> {
        self.0.get(&k.print())?.iter().find(|(g, _)| k.is(g))
    }
}

impl PartialEq for Grown {
    fn eq(&self, _: &Grown) -> bool {
        true
    }
}

impl Eq for Grown {}

/// A shape flattened at the fill's bound.
pub(crate) fn flat(shape: &Shape) -> Polygons {
    poly::merge_layer(&poly::flatten_shape(shape, &fill::opts()), &[])
}

/// The last fill's regions by place, each with its tile's key and
/// dropped pieces: a tile that holds both gives the same region there.
type KeptRegion<'a> = ([u8; 16], &'a [usize], std::sync::Arc<Shape>);

fn kept_regions(
    prev: Option<&PourInfo>,
) -> std::collections::HashMap<(i64, i64, u32), KeptRegion<'_>> {
    let Some(prev) = prev else {
        return std::collections::HashMap::new();
    };
    let tiles: std::collections::HashMap<(i64, i64), &fill::TileFill> = prev
        .tiled
        .tiles
        .iter()
        .map(|t| ((t.at.x, t.at.y), t))
        .collect();
    prev.places
        .iter()
        .zip(&prev.regions)
        .filter_map(|(&(x, y, n), r)| {
            let t = tiles.get(&(x, y))?;
            Some(((x, y, n), (t.key, t.dropped.as_slice(), r.clone())))
        })
        .collect()
}

/// A polygon as a region shape: its outer ring and holes as contours.
pub(crate) fn region(p: &poly::Polygon) -> Option<Shape> {
    region_of(p).map(|r| Shape::regions(Polarity::Positive, [r]))
}

/// A polygon as a region: its outer ring and holes as contours.
pub(crate) fn region_of(p: &poly::Polygon) -> Option<Region> {
    let outer = ryu_board::shape::polygon(&p.outer).ok()?;
    let holes = p
        .holes
        .iter()
        .filter_map(|h| ryu_board::shape::polygon(h).ok())
        .collect();
    Some(Region { outer, holes })
}

fn contour_polys(c: &super::file::Contour) -> Option<Polygons> {
    let k = super::outline::ccw(super::outline::contour(c).ok()?);
    Some(flat(&Shape::regions(
        Polarity::Positive,
        [Region::solid(k)],
    )))
}

/// How far an obstacle grows: its rule, the bound and a nanometre.
pub(crate) fn reach(rule: i64) -> i64 {
    // The tiles' seams snap the fill's outline by a nanometre more.
    rule + BOUND + 1 + fill::TILE_SNAP
}

/// A pour's outline before its fill: the board's outline for a plane,
/// else its contour less its cutouts.
pub(crate) fn boundary(p: &Pour, outline: &Polygons) -> Polygons {
    if p.whole {
        outline.clone()
    } else {
        let c = p
            .contour
            .as_ref()
            .and_then(contour_polys)
            .unwrap_or_default();
        let cuts: Vec<Polygons> = p.cutouts.iter().filter_map(contour_polys).collect();
        poly::difference(&c, &fill::union_all(&cuts))
    }
}

/// How far a fill grows an obstacle at most (#2519): no two points of a
/// board are farther apart than its box's diagonal, so grown by that much
/// or more it covers the board either way, and a rule of kilometres is no
/// slower than one of the board's size.
struct Extent<'a> {
    s: &'a BoardShapes,
    diagonal: std::sync::OnceLock<i64>,
}

impl<'a> Extent<'a> {
    /// What no board need be measured for.
    const NEAR: i64 = 100_000_000;

    fn new(s: &'a BoardShapes) -> Extent<'a> {
        Extent {
            s,
            diagonal: std::sync::OnceLock::new(),
        }
    }

    fn cap(&self, by: i64) -> i64 {
        if by <= Extent::NEAR {
            return by;
        }
        let far = *self.diagonal.get_or_init(|| {
            let s = self.s;
            let copper = (s.pads.iter())
                .map(|x| &x.copper)
                .chain(s.pads.iter().flat_map(|x| x.layers.iter().flatten()))
                .chain(s.vias.iter().map(|x| &x.shape))
                .chain(s.vias.iter().flat_map(|x| x.layers.iter().flatten()))
                .chain(s.tracks.iter().map(|x| &x.shape));
            let all = (copper.filter_map(|x| x.bounds()))
                .chain(s.copper_graphics.iter().filter_map(|x| x.shape.bounds()))
                .chain(s.holes.iter().map(|x| hole_box(&x.shape)))
                .chain(s.outline.bounds())
                .reduce(|a, b| a.union(b));
            // Both sides are more than the diagonal.
            all.map_or(0, |b| {
                (b.max.x - b.min.x)
                    .saturating_add(b.max.y - b.min.y)
                    .saturating_add(2 * reach(0))
            })
        });
        by.min(far.max(Extent::NEAR))
    }
}

/// A box that holds a hole's wall.
fn hole_box(h: &ryu_copper::layout::HoleShape) -> Rect {
    match *h {
        ryu_copper::layout::HoleShape::Round { at, d } => Rect::new(
            Point::new(at.x - d, at.y - d),
            Point::new(at.x + d, at.y + d),
        ),
        ryu_copper::layout::HoleShape::Slot { a, b, d } => Rect::new(
            Point::new(a.x.min(b.x) - d, a.y.min(b.y) - d),
            Point::new(a.x.max(b.x) + d, a.y.max(b.y) + d),
        ),
    }
}

/// One pour filled on its layer, after `done` (the layer's higher pours).
#[allow(clippy::too_many_arguments)]
fn fill_one(
    id: &Id,
    p: &Pour,
    l: usize,
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    outline: &Polygons,
    done: &[&PourInfo],
    prev: Option<&PourInfo>,
    shared: &std::sync::Mutex<Grown>,
    extent: &Extent,
    crop: bool,
) -> PourInfo {
    let made: std::sync::Mutex<Grown> = Default::default();
    // This pour's last fill's, else any pour's of this fill (ryueda 8.B:
    // the pours of a layer grow the same copper by the same clearances),
    // else made now. Flattening and growing give the same bits every
    // time, so where it came from changes nothing.
    let cached = |k: GrowRef, make: &dyn Fn() -> Polygons| -> std::sync::Arc<Polygons> {
        let found = prev
            .and_then(|x| x.grown.get(&k))
            .cloned()
            .or_else(|| shared.lock().unwrap().get(&k).cloned());
        let (key, g) = match found {
            Some((key, g)) => (key, g),
            None => {
                let g = std::sync::Arc::new(make());
                shared
                    .lock()
                    .unwrap()
                    .0
                    .entry(k.print())
                    .or_default()
                    .push((k.owned(), g.clone()));
                (k.owned(), g)
            }
        };
        made.lock()
            .unwrap()
            .0
            .entry(k.print())
            .or_default()
            .push((key, g.clone()));
        g
    };
    let grow = |k: GrowRef| -> std::sync::Arc<Polygons> {
        let k = match k {
            GrowRef::Shape(shape, d) => GrowRef::Shape(shape, extent.cap(d)),
            GrowRef::Hole(h, d) => GrowRef::Hole(h, extent.cap(d)),
            k => k,
        };
        cached(k, &|| match k {
            GrowRef::Shape(shape, d) => {
                let f = cached(GrowRef::Flat(shape), &|| flat(shape));
                poly::grow(&f, d, &fill::opts())
            }
            GrowRef::Flat(shape) => flat(shape),
            GrowRef::Hole(h, d) => poly::grow(
                &poly::simplify(
                    &poly::flatten_hole(&h, &fill::opts()),
                    poly::FillRule::NonZero,
                ),
                d,
                &fill::opts(),
            ),
        })
    };
    let n = s.n();
    let opts = fill::opts();
    let net = p.net.as_str();
    let prep = crate::profile::stage("pour.prep");
    let r = rules.pour(p);
    let inner = l != 0 && l + 1 != n;
    // The pour's and its items' layer, by position (`top`, `in1`, …),
    // and whether its neighbours' needs are judged by subject (ryueda 16.C).
    let lname_owned = position_name(l, n);
    let lname = lname_owned.as_str();
    // References only where some rule asks for rooms (#2216).
    let named = |kind: &str, id: &dyn std::fmt::Display| -> String {
        if rules.rooms.known {
            format!("{}:{kind}/{id}", s.id)
        } else {
            String::new()
        }
    };
    let me = pour_subject(rules, p, lname, &named("pour", id));
    let by_subject = rules.by_subject() || rules.has_planes();
    // The area, its edge kept back as DRC asks of the pour.
    let boundary = boundary(p, outline);
    let edge = if by_subject || rules.has_edge_by() {
        rules.edge_clearance_for(&me)
    } else {
        rules.edge_clearance(Some(net))
    };
    let limit = poly::shrink(outline, extent.cap(reach(edge.value)), &opts);
    let mut area = poly::intersection(&boundary, &limit);
    let mut cut: Vec<Polygons> = Vec::new();
    let mut kept_out: Vec<Polygons> = Vec::new();
    for k in &s.keepouts {
        let keeps = k.keeps.iter().any(|x| {
            matches!(
                x,
                crate::footprint::Keep::Pours | crate::footprint::Keep::Copper
            )
        });
        if keeps && k.layers.contains(&l) {
            cut.push(poly::grow(&flat(&k.shape), BOUND + 1, &opts));
            kept_out.push(flat(&k.shape));
        }
    }
    let drawn = if kept_out.is_empty() {
        boundary.clone()
    } else {
        poly::difference(&boundary, &fill::union_all(&kept_out))
    };
    let need_of = |their: Option<&str>, kind: Kind, occ: Option<&str>, of: &str| -> i64 {
        other_need(rules, &r, net, &me, by_subject, lname, their, kind, occ, of)
    };
    for d in done {
        if d.net == net {
            cut.push(d.polygons.clone());
        } else {
            let kind = if d.whole { Kind::Plane } else { Kind::Pour };
            let need = need_of(Some(d.net.as_str()), kind, None, &named("pour", &d.id));
            cut.push(poly::grow(&d.polygons, extent.cap(reach(need)), &opts));
        }
    }
    if !cut.is_empty() {
        area = poly::difference(&area, &fill::union_all(&cut));
    }
    // With `crop` (ryueda 8.B), copper whose box, grown as its obstacle
    // would be, doesn't meet the area's box is left out: its obstacle
    // can't cut the fill, and growing it was most of a small pour's
    // work. The order (`fill_in_order`) keeps everything, as the
    // reference the waves are checked against.
    let area_box = area.bounds();
    let meets = |a: Option<Rect>, b: Option<Rect>, by: i64| -> bool {
        match (a, b) {
            (Some(a), Some(b)) => {
                b.min.x - by <= a.max.x
                    && b.max.x + by >= a.min.x
                    && b.min.y - by <= a.max.y
                    && b.max.y + by >= a.min.y
            }
            (None, _) => false,
            (_, None) => true,
        }
    };
    let reaches = |b: Option<Rect>, by: i64| -> bool { !crop || meets(area_box, b, by) };
    // The obstacles, the spokes' obstacles, the thermals and the net's own copper.
    let mut obstacles = Vec::new();
    let mut blocked = Vec::new();
    let mut thermals = Vec::new();
    let mut names = Vec::new();
    let mut own = Vec::new();
    let body_opts = BodyOptions::default();
    // Another net's copper grown by the pair's clearance: an obstacle,
    // and in the spokes' way.
    let other = |shape: &Shape, need: i64| -> std::sync::Arc<Polygons> {
        grow(GrowRef::Shape(shape, reach(need)))
    };
    let pads_stage = crate::profile::stage("pour.pads");
    // Other nets' copper, grown in parallel below, in this order.
    let mut others: Vec<(&Shape, i64)> = Vec::new();
    for pd in s.pads.iter() {
        let Some(pc) = pd.copper_on(l, n) else {
            continue;
        };
        if pd.net.as_deref() != Some(net) {
            let need = need_of(
                pd.net.as_deref(),
                pd.kind(),
                Some(pd.occurrence.as_str()),
                &pd.reference,
            );
            others.push((pc, need));
            continue;
        }
        own.push(Body::of_shape(pc, &body_opts));
        // ryueda 16.C: the rules decide each connection, field by field.
        let kind = pd.kind();
        let occ = Some(pd.occurrence.as_str());
        let item = item_subject(rules, Some(net), kind, lname, occ, &pd.reference);
        let c = rules.connect_of(&item, &me, p, pd.connect, pd.thermal);
        let (gap, spoke) = (c.gap_nm, c.spoke_nm);
        if c.style == Connect::None {
            obstacles.push(grow(GrowRef::Shape(pc, reach(gap))));
            continue;
        }
        if c.style == Connect::Thermal {
            obstacles.push(grow(GrowRef::Shape(pc, reach(gap))));
            // Only a pad the area reaches within its spokes' length has
            // thermals: another's are no starved connection.
            let spokes_reach = grow(GrowRef::Shape(
                pc,
                reach(gap) + spoke.max(r.min_width.value),
            ));
            if poly::intersection(&spokes_reach, &area).is_empty() {
                continue;
            }
            thermals.push(ThermalPad {
                at: pd.at,
                rotation_mdeg: pd.rotation_mdeg,
                half: [pd.size[0] / 2, pd.size[1] / 2],
                gap,
                spoke,
                spokes: c.spokes,
                angle_mdeg: i64::from(c.angle) * 1_000,
            });
            names.push((pd.reference.clone(), c));
        }
    }
    for t in s.tracks.iter().filter(|t| t.layer.index(n) == Some(l)) {
        if t.net == net {
            own.push(Body::of_shape(&t.shape, &body_opts));
        } else {
            others.push((
                &t.shape,
                need_of(Some(&t.net), Kind::Track, None, &named("track", &t.id)),
            ));
        }
    }
    for v in s.vias.iter() {
        let Some(vc) = v.copper_on(l, n) else {
            continue;
        };
        if v.net != net {
            others.push((
                vc,
                need_of(Some(&v.net), Kind::Via, None, &named("via", &v.id)),
            ));
            continue;
        }
        own.push(Body::of_shape(vc, &body_opts));
        // ryueda 16.C: a via is solid unless the rules say otherwise.
        let item = item_subject(
            rules,
            Some(net),
            Kind::Via,
            lname,
            None,
            &named("via", &v.id),
        );
        let c = rules.connect_of(&item, &me, p, None, None);
        match c.style {
            Connect::Solid => {}
            Connect::None => obstacles.push(grow(GrowRef::Shape(vc, reach(c.gap_nm)))),
            Connect::Thermal => {
                obstacles.push(grow(GrowRef::Shape(vc, reach(c.gap_nm))));
                let spokes_reach = grow(GrowRef::Shape(
                    vc,
                    reach(c.gap_nm) + c.spoke_nm.max(r.min_width.value),
                ));
                if poly::intersection(&spokes_reach, &area).is_empty() {
                    continue;
                }
                let d = v.diameter_on_board(l);
                thermals.push(ThermalPad {
                    at: v.at,
                    rotation_mdeg: 0,
                    half: [d / 2, d / 2],
                    gap: c.gap_nm,
                    spoke: c.spoke_nm,
                    spokes: c.spokes,
                    angle_mdeg: i64::from(c.angle) * 1_000,
                });
                names.push((format!("{}:via/{}", s.id, v.id.as_str()), c));
            }
        }
    }
    // Copper graphics (#1381, #2053) claim no net: another's copper.
    for g in s.copper_graphics.iter().filter(|g| g.layer == l) {
        let need = need_of(None, Kind::Graphic, g.occurrence(), g.owner());
        others.push((&g.shape, need));
    }
    drop(pads_stage);
    let others_stage = crate::profile::stage("pour.others");
    // A thermal pad's spokes reach `half + gap + max(spoke, min_width)`
    // from its centre, past the area's edge for a pad on or beyond it,
    // and are judged whole against other nets' copper (review of 8.B):
    // the crop keeps whatever such a spoke can meet.
    // Each pad's box alone, not one around them all (#2176): copper in the
    // strip between two pads meets no spoke, and as an obstacle it would
    // move the fill's error bound where the keep rule (`KeepBound::spokes`,
    // pad by pad) says nothing did. A box inside the area's adds nothing.
    let spokes_boxes: Vec<Rect> = thermals
        .iter()
        .map(|th| {
            let d = th.half[0].max(th.half[1]) + th.gap + th.spoke.max(r.min_width.value) + 1;
            widened(Rect::new(th.at, th.at), d)
        })
        .filter(|b| {
            !area_box.is_some_and(|a| {
                a.min.x <= b.min.x && a.min.y <= b.min.y && a.max.x >= b.max.x && a.max.y >= b.max.y
            })
        })
        .collect();
    others.retain(|(shape, need)| {
        let (b, by) = (shape.bounds(), reach(*need) + 1);
        reaches(b, by) || spokes_boxes.iter().any(|x| meets(Some(*x), b, by))
    });
    let grown: Vec<std::sync::Arc<Polygons>> = others
        .par_iter()
        .map(|(shape, need)| other(shape, *need))
        .collect();
    obstacles.extend(grown.iter().cloned());
    blocked.extend(grown);
    drop(others_stage);
    let holes_stage = crate::profile::stage("pour.holes");
    // The pads and vias of the pour's net, each once (ryueda 21.B,
    // #1112): whether the net owns a hole is a lookup, not a scan of
    // every pad and via for every hole.
    let net_pads: std::collections::HashSet<(&str, &str)> = s
        .pads
        .iter()
        .filter(|x| x.net.as_deref() == Some(net))
        .map(|x| (x.occurrence.as_str(), x.pad.as_str()))
        .collect();
    let net_vias: std::collections::HashSet<&Id> = s
        .vias
        .iter()
        .filter(|x| x.net == net)
        .map(|x| &x.id)
        .collect();
    // A plated board hole's ring is a pad of no part (#2663).
    let net_holes: std::collections::HashSet<&Id> = (s.pads.iter())
        .filter(|x| x.net.as_deref() == Some(net))
        .filter_map(|x| x.hole.as_ref())
        .collect();
    // Each hole's net, where a rule may ask by it (#2608): DRC judges a gap
    // by the wider of the copper's rule and the hole's, and so must the fill.
    let ruled = rules.has_hole_rules();
    let mut pad_nets: std::collections::HashMap<(&str, &str), &str> = Default::default();
    let mut via_nets: std::collections::HashMap<&Id, &str> = Default::default();
    if ruled {
        pad_nets.extend(s.pads.iter().filter_map(|x| {
            let net = x.net.as_deref()?;
            Some(((x.occurrence.as_str(), x.pad.as_str()), net))
        }));
        via_nets.extend(s.vias.iter().map(|x| (&x.id, x.net.as_str())));
    }
    for h in s.holes.iter().filter(|h| h.span.0 <= l && l <= h.span.1) {
        let owned = h.plated
            && match &h.of {
                HoleOf::Pad { occ, pad } => net_pads.contains(&(occ.as_str(), pad.as_str())),
                HoleOf::Via(vid) => net_vias.contains(vid),
                HoleOf::Hole(id) => net_holes.contains(id),
            };
        if owned {
            continue;
        }
        let kind = match (&h.of, h.plated) {
            (HoleOf::Via(_), _) => HoleKind::Via,
            (HoleOf::Pad { .. }, true) => HoleKind::Pth,
            _ => HoleKind::Npth,
        };
        let hole = ruled.then(|| {
            let (theirs, occ) = match &h.of {
                HoleOf::Pad { occ, pad } if h.plated => (
                    pad_nets.get(&(occ.as_str(), pad.as_str())).copied(),
                    Some(occ.as_str()),
                ),
                HoleOf::Pad { occ, .. } => (None, Some(occ.as_str())),
                HoleOf::Via(id) => (via_nets.get(id).copied(), None),
                // A plated hole of no part has its ring's net (#1383).
                HoleOf::Hole(_) => (pad_nets.get(&(h.owner.as_str(), "")).copied(), None),
            };
            [
                me,
                item_subject(rules, theirs, Kind::Hole, lname, occ, &h.owner),
            ]
        });
        let of = hole.as_ref().map_or(&[][..], |x| x.as_slice());
        let rule = super::drc::hole_need(rules, kind, inner, of)
            .value
            .max(preset.hole_clearance(kind, inner));
        if !reaches(Some(hole_box(&h.shape)), reach(rule) + 1) {
            continue;
        }
        // In the spokes' way too: a thermal spoke of a pad beside the hole
        // must keep the hole clearance (ryueda 8.D, round 1's finding 4).
        let g = grow(GrowRef::Hole(h.shape, reach(rule)));
        blocked.push(g.clone());
        obstacles.push(g);
    }
    drop(holes_stage);
    let ask = Ask {
        area,
        obstacles,
        spoke_obstacles: blocked,
        thermals,
        min_width: r.min_width.value,
        own,
        keep_islands: p.islands == Islands::Keep,
    };
    drop(prep);
    let stage = crate::profile::stage("pour.tiled");
    let t = fill::fill_tiled(&ask, fill::TILE, prev.map(|x| &x.tiled));
    drop(stage);
    // Each kept piece is a region, tile by tile; an uncertain piece's
    // region index is its place among them.
    let pieces: Vec<(usize, usize)> = t.pieces().map(|(ti, i, _)| (ti, i)).collect();
    // A tile whose inputs and dropped islands held is the last fill's
    // tile, so its pieces are the same polygons: their regions keep the
    // last fill's `Arc`, which the layout's diff reads by pointer (21.C).
    let kept = kept_regions(prev);
    type Place = (i64, i64, u32);
    let (regions, places): (Vec<std::sync::Arc<Shape>>, Vec<Place>) = t
        .pieces()
        .filter_map(|(ti, i, p)| {
            let tile = &t.tiles[ti];
            let at = tile.at;
            let place = (at.x, at.y, i as u32);
            if let Some(r) = kept
                .get(&place)
                .filter(|(k, d, _)| *k == tile.key && *d == tile.dropped.as_slice())
            {
                return Some((r.2.clone(), place));
            }
            region(p).map(|r| (std::sync::Arc::new(r), place))
        })
        .unzip();
    let uncertain = t
        .uncertain
        .iter()
        .filter_map(|u| pieces.iter().position(|x| x == u))
        .collect();
    let source = source_of(p, &r);
    let area = self::area_box(p, outline);
    PourInfo {
        id: id.clone(),
        net: p.net.clone(),
        whole: p.whole,
        layer: l,
        rules: r,
        regions,
        places,
        islands_removed: t.islands_removed,
        uncertain,
        thermals: names
            .into_iter()
            .zip(t.spokes.iter().copied())
            .map(|((pad, c), kept)| Thermal {
                pad,
                kept,
                wanted: c.wanted,
                source: c.spokes_source,
                gap_nm: c.gap_nm,
                spoke_nm: c.spoke_nm,
                gap_raised: c.gap_raised,
                spoke_raised: c.spoke_raised,
            })
            .collect(),
        polygons: t.polygons(),
        drawn,
        tiled: t,
        grown: std::sync::Arc::new(made.into_inner().unwrap()),
        source,
        area,
        after: done.iter().map(|d| (d.id.clone(), d.source)).collect(),
        summed: Summed::default(),
    }
}

/// The pours by layer, in the order a layer fills them: priority
/// (higher first), then ID.
fn order(pours: &[(Id, Pour)], n: usize) -> Vec<(usize, &Id, &Pour)> {
    let mut list: Vec<(usize, &Id, &Pour)> = pours
        .iter()
        .filter_map(|(id, p)| Some((p.layer.index(n)?, id, p)))
        .collect();
    list.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.2.priority.cmp(&a.2.priority))
            .then_with(|| a.1.cmp(b.1))
    });
    list
}

/// The box a pour's fill can't leave: its contour's, or the outline's.
fn area_box(p: &Pour, outline: &Polygons) -> Option<Rect> {
    if p.whole {
        outline.bounds()
    } else {
        p.contour
            .as_ref()
            .and_then(contour_polys)
            .and_then(|c| c.bounds())
    }
}

/// Which earlier pours of its layer each pour waits for (#1189): those
/// whose area box, grown by what the later keeps from it, meets its own.
/// A higher pour touches a lower one only through the lower's cut: its
/// fill grown by `reach(need)`, which lies inside its area box grown as
/// much. (Design 1036 also named the longest spoke; spokes never leave
/// the lower pour's own area, so they don't couple two pours.)
#[cfg(test)]
fn deps(list: &[(usize, &Id, &Pour)], outline: &Polygons, rules: &Rules) -> Vec<Vec<usize>> {
    let boxes: Vec<Option<Rect>> = list.iter().map(|(_, _, p)| area_box(p, outline)).collect();
    let rs: Vec<PourRules> = list.iter().map(|(_, _, p)| rules.pour(p)).collect();
    deps_with(list, &boxes, &rs, rules)
}

/// [`deps`] over each pour's area box and rules, read once (ryueda
/// 25.A): each pair's clearance asked once per pair of nets.
fn deps_with(
    list: &[(usize, &Id, &Pour)],
    boxes: &[Option<Rect>],
    rs: &[PourRules],
    rules: &Rules,
) -> Vec<Vec<usize>> {
    let mut pair: std::collections::HashMap<(&str, &str), i64> = Default::default();
    // A scoped rule or a matrix may widen a gap by more than the nets say
    // (#2216): waiting for a pour further off changes nothing.
    let widest = if rules.by_subject() {
        rules.widest_clearance()
    } else {
        0
    };
    (0..list.len())
        .map(|j| {
            (0..j)
                .filter(|&i| {
                    if list[i].0 != list[j].0 {
                        return false;
                    }
                    let (Some(lb), Some(hb)) = (boxes[j], boxes[i]) else {
                        return false;
                    };
                    let (lower, higher) = (list[j].2, list[i].2);
                    let pc = *pair
                        .entry((lower.net.as_str(), higher.net.as_str()))
                        .or_insert_with(|| {
                            rules
                                .pair_clearance(&[lower.net.as_str()], &[higher.net.as_str()])
                                .value
                        });
                    let need = pc.max(rs[j].clearance.value).max(widest);
                    let g = reach(need);
                    hb.min.x - g <= lb.max.x
                        && hb.max.x + g >= lb.min.x
                        && hb.min.y - g <= lb.max.y
                        && hb.max.y + g >= lb.min.y
                })
                .collect()
        })
        .collect()
}

/// Each pour's wave: one past the latest of those it waits for.
fn waves(deps: &[Vec<usize>]) -> Vec<usize> {
    let mut wave = vec![0usize; deps.len()];
    for j in 0..deps.len() {
        wave[j] = deps[j].iter().map(|&i| wave[i] + 1).max().unwrap_or(0);
    }
    wave
}

/// Every pour filled: in waves of pours that can't reach each other,
/// each wave in parallel (#1189), each pour after the higher pours of its
/// layer it waits for. Bit for bit what [`fill_in_order`] gives. `pours`
/// are the board's readable, fault-free ones; `prev` are the last fills:
/// each pour reuses its own's tiles whose inputs held (ryueda 7.E).
pub fn fill_all(
    pours: &[(Id, Pour)],
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    prev: &[PourInfo],
) -> Vec<PourInfo> {
    fill_all_reached(pours, s, rules, preset, prev, None)
}

/// [`fill_all`], keeping whole each pour an edit didn't reach (ryueda
/// 25.A): `reached` holds where the edit's copper lay, before and after.
/// A pour is kept, its last fill cloned, only when nothing that shaped it
/// changed, before the edit or after: its last fill is of the same file
/// and rules ([`PourInfo::source`]) and after the same pours
/// ([`PourInfo::after`]), each of which was kept; and no box of `reached`
/// on its layer comes within [`keep_reach`] of its area's box, nor near a
/// pad whose spokes reach it. `None` fills every pour. The board's
/// outline, rules and preset are the last fill's: the caller assembles
/// whole when one moved.
pub fn fill_all_reached(
    pours: &[(Id, Pour)],
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    prev: &[PourInfo],
    reached: Option<&[Reached]>,
) -> Vec<PourInfo> {
    let st = crate::profile::stage("pour.outline");
    let outline = flat(&s.outline);
    drop(st);
    let list = order(pours, s.n());
    let st = crate::profile::stage("pour.deps");
    // Each pour's rules and source, and its area's box: its last fill's
    // while its source holds (ryueda 25.A).
    let rs: Vec<PourRules> = list.iter().map(|(_, _, p)| rules.pour(p)).collect();
    let sources: Vec<[u8; 32]> = list
        .iter()
        .zip(&rs)
        .map(|((_, _, p), r)| source_of(p, r))
        .collect();
    let olds: Vec<Option<&PourInfo>> = list
        .iter()
        .zip(&sources)
        .map(|((l, id, _), src)| {
            prev.iter()
                .find(|x| &x.id == *id && x.layer == *l && &x.source == src)
        })
        .collect();
    let boxes: Vec<Option<Rect>> = list
        .iter()
        .zip(&olds)
        .map(|((_, _, p), old)| match old {
            Some(o) => o.area,
            None => area_box(p, &outline),
        })
        .collect();
    let d = deps_with(&list, &boxes, &rs, rules);
    drop(st);
    let wave = waves(&d);
    let mut done: Vec<Option<PourInfo>> = (0..list.len()).map(|_| None).collect();
    let st = crate::profile::stage("pour.keepable");
    // Each pour's last fill, if it may be kept: of the same file and
    // rules, and no box of the edit within its reach.
    let bound = reached.map(|_| KeepBound::of(rules, preset, s));
    let spokes = match (&bound, reached) {
        (Some(b), Some(x)) => b.spokes(&rs, s, x),
        _ => Vec::new(),
    };
    // The pours that shape each now, as `after` holds them.
    let after = |j: usize| d[j].iter().map(|&i| (list[i].1, &sources[i]));
    let keepable: Vec<Option<&PourInfo>> = (0..list.len())
        .map(|j| {
            let l = list[j].0;
            let rects = reached?;
            let old = olds[j]?;
            if !after(j).eq(old.after.iter().map(|(id, src)| (id, src))) {
                return None;
            }
            let Some(b) = boxes[j] else {
                return Some(old);
            };
            let g = bound.as_ref()?.reach(&rs[j]);
            let meets = |x: &Reached, g: i64| {
                x.layer.is_none_or(|k| k == l)
                    && x.rect.is_none_or(|r| {
                        let g = g + x.by;
                        r.min.x - g <= b.max.x
                            && r.max.x + g >= b.min.x
                            && r.min.y - g <= b.max.y
                            && r.max.y + g >= b.min.y
                    })
            };
            let near = rects.iter().any(|x| meets(x, g)) || spokes.iter().any(|x| meets(x, 0));
            (!near).then_some(old)
        })
        .collect();
    drop(st);
    let mut kept = vec![false; list.len()];
    let shared: std::sync::Mutex<Grown> = Default::default();
    let extent = Extent::new(s);
    for w in 0..=wave.iter().copied().max().unwrap_or(0) {
        let now: Vec<usize> = (0..list.len()).filter(|&j| wave[j] == w).collect();
        const WAVES: [&str; 5] = [
            "pour.wave0",
            "pour.wave1",
            "pour.wave2",
            "pour.wave3",
            "pour.wave4+",
        ];
        let _wave = crate::profile::stage(WAVES[w.min(4)]);
        // Kept in wave order: a pour waits for earlier waves only.
        for &j in &now {
            if let Some(old) = keepable[j]
                && d[j].iter().all(|&i| kept[i])
            {
                drop(crate::profile::stage("pour.kept"));
                kept[j] = true;
                done[j] = Some(old.clone());
            }
        }
        let now: Vec<usize> = now.into_iter().filter(|&j| !kept[j]).collect();
        let fill = || -> Vec<PourInfo> {
            now.par_iter()
                .map(|&j| {
                    let (l, id, p) = list[j];
                    let before: Vec<&PourInfo> = d[j]
                        .iter()
                        .map(|&i| done[i].as_ref().expect("an earlier wave"))
                        .collect();
                    let old = prev.iter().find(|x| &x.id == id && x.layer == l);
                    fill_one(
                        id, p, l, s, rules, preset, &outline, &before, old, &shared, &extent, true,
                    )
                })
                .collect()
        };
        // While the first wave fills, the later waves' pours grow their
        // obstacles into the shared cache: those don't wait for any fill.
        let filled = if w == 0 {
            // A pour that may be kept isn't warmed: warming is only a
            // head start, and one left cold still fills the same.
            let later: Vec<usize> = (0..list.len())
                .filter(|&j| wave[j] > 0 && keepable[j].is_none())
                .collect();
            rayon::join(fill, || {
                later.par_iter().for_each(|&j| {
                    let (l, id, p) = list[j];
                    let old = prev.iter().find(|x| &x.id == id && x.layer == l);
                    warm(p, l, s, rules, &outline, old, &shared, &extent);
                })
            })
            .0
        } else {
            fill()
        };
        for (j, f) in now.into_iter().zip(filled) {
            done[j] = Some(f);
        }
    }
    done.into_iter()
        .map(|f| f.expect("every pour filled"))
        .collect()
}

/// What another net's copper needs of a pour (ryueda 16.C): by subject
/// (scoped rules, the clearance matrix, plane clearance) when the rules
/// call for it, copper with no net too (#2707), else by net as before;
/// never under the pour's own.
#[allow(clippy::too_many_arguments)]
fn other_need(
    rules: &Rules,
    r: &PourRules,
    net: &str,
    me: &crate::query::Subject,
    by_subject: bool,
    layer: &str,
    their: Option<&str>,
    kind: Kind,
    occ: Option<&str>,
    reference: &str,
) -> i64 {
    let need = if by_subject {
        let it = item_subject(rules, their, kind, layer, occ, reference);
        rules.pair_need(me, &it).value
    } else {
        rules
            .pair_clearance(&[net], &their.into_iter().collect::<Vec<_>>())
            .value
    };
    need.max(r.clearance.value)
}

/// The layer name of copper layer `l` of `n` by position (`top`, `in1`,
/// …, `bottom`).
fn position_name(l: usize, n: usize) -> String {
    super::stackup::names(n)
        .get(l)
        .map(|x| x.trim_start_matches("copper.").to_owned())
        .unwrap_or_default()
}

/// The obstacles of other nets' copper `p` will grow, grown into
/// `shared` ahead of its fill (ryueda 8.B): the same keys
/// [`fill_one`] asks, judged by the area before the higher pours' cuts
/// (a box that holds the cut area's), so the fill finds them made.
#[allow(clippy::too_many_arguments)]
fn warm(
    p: &Pour,
    l: usize,
    s: &BoardShapes,
    rules: &Rules,
    outline: &Polygons,
    prev: Option<&PourInfo>,
    shared: &std::sync::Mutex<Grown>,
    extent: &Extent,
) {
    let n = s.n();
    let net = p.net.as_str();
    let r = rules.pour(p);
    let boundary = if p.whole {
        outline.bounds()
    } else {
        p.contour
            .as_ref()
            .and_then(contour_polys)
            .and_then(|c| c.bounds())
    };
    let Some(a) = boundary else { return };
    let mut others: Vec<(&Shape, Option<&str>)> = Vec::new();
    // As in `fill_one`: what the net's own pads' spokes can reach, a box
    // round every one of them (a superset of the thermals it admits).
    let mut spokes: Option<Rect> = None;
    for pd in s.pads.iter() {
        let Some(pc) = pd.copper_on(l, n) else {
            continue;
        };
        if pd.net.as_deref() != Some(net) {
            others.push((pc, pd.net.as_deref()));
            continue;
        }
        let (gap, spoke) = pd.thermal.unwrap_or((r.gap.value, r.spoke.value));
        let d = pd.size[0].max(pd.size[1]) / 2 + gap + spoke.max(r.min_width.value) + 1;
        let b = Rect::new(
            Point::new(pd.at.x - d, pd.at.y - d),
            Point::new(pd.at.x + d, pd.at.y + d),
        );
        spokes = Some(match spokes {
            None => b,
            Some(x) => Rect::new(
                Point::new(x.min.x.min(b.min.x), x.min.y.min(b.min.y)),
                Point::new(x.max.x.max(b.max.x), x.max.y.max(b.max.y)),
            ),
        });
    }
    for t in s.tracks.iter().filter(|t| t.layer.index(n) == Some(l)) {
        if t.net != net {
            others.push((&t.shape, Some(&t.net)));
        }
    }
    for v in s.vias.iter() {
        let Some(vc) = v.copper_on(l, n) else {
            continue;
        };
        if v.net != net {
            others.push((vc, Some(&v.net)));
        }
    }
    // Copper graphics (#1381, #2053) claim no net: another's copper.
    for g in s.copper_graphics.iter().filter(|g| g.layer == l) {
        others.push((&g.shape, None));
    }
    others.par_iter().for_each(|(shape, their)| {
        let need = rules
            .pair_clearance(&[net], &their.iter().copied().collect::<Vec<_>>())
            .value
            .max(r.clearance.value);
        let by = extent.cap(reach(need));
        let Some(b) = shape.bounds() else { return };
        let apart = |a: Rect| {
            b.min.x - by - 1 > a.max.x
                || b.max.x + by + 1 < a.min.x
                || b.min.y - by - 1 > a.max.y
                || b.max.y + by + 1 < a.min.y
        };
        if apart(a) && spokes.is_none_or(apart) {
            return;
        }
        let key = GrowRef::Shape(shape, by);
        let known = |k: &GrowRef| {
            prev.and_then(|x| x.grown.get(k))
                .cloned()
                .or_else(|| shared.lock().unwrap().get(k).cloned())
        };
        if known(&key).is_some() {
            return;
        }
        let f = match known(&GrowRef::Flat(shape)) {
            Some((_, f)) => f,
            None => {
                let f = std::sync::Arc::new(flat(shape));
                let k = GrowRef::Flat(shape);
                shared
                    .lock()
                    .unwrap()
                    .0
                    .entry(k.print())
                    .or_default()
                    .push((k.owned(), f.clone()));
                f
            }
        };
        let g = std::sync::Arc::new(poly::grow(&f, by, &fill::opts()));
        shared
            .lock()
            .unwrap()
            .0
            .entry(key.print())
            .or_default()
            .push((key.owned(), g));
    });
}

/// Every pour filled in order on its layer, each after every higher pour
/// of its layer: the fill before #1189, kept as the waves' reference.
#[doc(hidden)]
pub fn fill_in_order(
    pours: &[(Id, Pour)],
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    prev: &[PourInfo],
) -> Vec<PourInfo> {
    let outline = flat(&s.outline);
    let list = order(pours, s.n());
    let mut out: Vec<PourInfo> = Vec::new();
    let shared: std::sync::Mutex<Grown> = Default::default();
    let extent = Extent::new(s);
    for &(l, id, p) in &list {
        let before: Vec<&PourInfo> = out.iter().filter(|x| x.layer == l).collect();
        let old = prev.iter().find(|x| &x.id == id && x.layer == l);
        let f = fill_one(
            id, p, l, s, rules, preset, &outline, &before, old, &shared, &extent, false,
        );
        out.push(f);
    }
    out
}

/// `pour_empty`, `pour_thermal_starved`, `pour_neck` (ryueda 16.C) and
/// The corners of a fill where the gap between its copper is sharper
/// than `least` millidegrees (ryueda 16.D's acid traps): each vertex
/// where the copper turns more than a half turn, judged against the
/// points at least 10 µm along each side of it (so a corner the fill
/// rounded is one corner), one per run of such vertices, the sharpest.
/// Tiled pieces are merged first. Ordered by point.
pub(crate) fn acid_traps(fill: &Polygons, least: i64) -> Vec<(Point, i64)> {
    const D: i128 = 10_000;
    let merged = poly::simplify(&fill.rings(), poly::FillRule::NonZero);
    let mut out = Vec::new();
    for p in &merged.polygons {
        for (k, ring) in std::iter::once(&p.outer).chain(&p.holes).enumerate() {
            let m = ring.len();
            if m < 3 {
                continue;
            }
            let area: i128 = (0..m)
                .map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % m]);
                    i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y)
                })
                .sum();
            // Copper lies left of an outer ring wound counterclockwise and
            // right of a hole wound so; `side` is +1 where copper is left.
            let side = if (area > 0) == (k == 0) { 1 } else { -1 };
            let far = |i: usize, step: isize| -> Option<Point> {
                let b = ring[i];
                (1..m)
                    .map(|j| ring[(i as isize + step * j as isize).rem_euclid(m as isize) as usize])
                    .find(|q| q.minus(b).len2() >= D * D)
            };
            let mut hits: Vec<(usize, i64)> = Vec::new();
            for (i, &b) in ring.iter().enumerate() {
                let (Some(a), Some(c)) = (far(i, -1), far(i, 1)) else {
                    continue;
                };
                // Turning against the copper: the gap is the narrow side.
                if ryu_board::geom::orient(a, b, c).signum() * side >= 0 {
                    continue;
                }
                let (u, v) = (a.minus(b), c.minus(b));
                if super::angle::below(u, v, least) {
                    hits.push((i, super::angle::mdeg(u, v)));
                }
            }
            // One a run of neighbours: the sharpest.
            let mut run: Option<(usize, usize, i64)> = None;
            let flush = |r: Option<(usize, usize, i64)>, out: &mut Vec<(Point, i64)>| {
                if let Some((_, best, angle)) = r {
                    out.push((ring[best], angle));
                }
            };
            for (i, angle) in hits {
                run = match run {
                    Some((last, best, a)) if i == last + 1 => {
                        Some((i, if angle < a { i } else { best }, a.min(angle)))
                    }
                    r => {
                        flush(r, &mut out);
                        Some((i, i, angle))
                    }
                };
            }
            flush(run, &mut out);
        }
    }
    out.sort_by_key(|(p, _)| (p.x, p.y));
    out
}

/// `copper_contact_uncertain` of each fill (a DRC rule).
pub fn findings(s: &BoardShapes, board: &str, rules: &Rules) -> Vec<super::drc::Finding> {
    use crate::fault::Severity;
    use serde_json::json;
    let mut out = Vec::new();
    let n = s.n();
    let necks = rules.has_necks();
    for f in &s.pours {
        let me = format!("{board}:pour/{}", f.id);
        let lname = position_name(f.layer, n);
        let kind = if f.whole { Kind::Plane } else { Kind::Pour };
        let subject =
            rules.subject_object(Some(&f.net), kind, super::rules::On::One(&lname), None, &me);
        if necks && let Some(least) = rules.plane_neck_min_of(&subject) {
            {
                for k in ryu_copper::fill::necks(&f.polygons, least.value) {
                    out.push(super::drc::finding(
                        Code::PourNeck,
                        Severity::Warning,
                        board,
                        vec![me.clone()],
                        format!(
                            "{me} narrows to {} at ({}, {}), under the {} it should hold \
                             ({}): move the copper or keepouts that pinch it, or set \
                             plane_neck_min lower",
                            crate::textconv::mm(k.width),
                            crate::textconv::mm(k.at.x),
                            crate::textconv::mm(k.at.y),
                            crate::textconv::mm(least.value),
                            least.source
                        ),
                        json!({"net": f.net, "layer": lname, "at": [k.at.x, k.at.y],
                               "width_nm": k.width, "rule_nm": least.value,
                               "rule": least.source, "rule_kind": "plane_neck_min"}),
                    ));
                }
            }
        }
        // Acid traps: a gap in the copper narrower than the least angle
        // at a corner (ryueda 16.D), whole-board as necks are.
        {
            let least = rules.acute_angle_min_of(&subject);
            if least.value > 0 {
                for (at, angle) in acid_traps(&f.drawn, least.value) {
                    out.push(super::drc::finding(
                        Code::CopperAcuteAngle,
                        Severity::Warning,
                        board,
                        vec![format!("{me}#corner/{},{}", at.x, at.y)],
                        format!(
                            "{me}'s copper meets at {}° round a gap at ({}, {}), under the {}° \
                             {} asks: an acid trap; move what cuts it, or set acute_angle_min",
                            super::angle::deg(angle),
                            crate::textconv::mm(at.x),
                            crate::textconv::mm(at.y),
                            super::angle::deg(least.value),
                            least.source
                        ),
                        json!({"net": f.net, "layer": lname, "at": [at.x, at.y],
                               "angle_mdeg": angle, "rule_mdeg": least.value,
                               "rule": least.source, "rule_kind": "acute_angle_min",
                               "with": "pour"}),
                    ));
                }
            }
        }
        if f.polygons.is_empty() {
            out.push(super::drc::finding(
                Code::PourEmpty,
                Severity::Warning,
                board,
                vec![me.clone()],
                format!("{me} fills nothing"),
                json!({"net": f.net, "islands_removed": f.islands_removed}),
            ));
        }
        for t in &f.thermals {
            if t.kept < t.wanted {
                let (pad, kept, wanted, source) = (&t.pad, t.kept, t.wanted, &t.source);
                let is = |nm: i64, raised: &Option<super::rules::Raised>, flag: &str| {
                    raised
                        .as_ref()
                        .map_or_else(|| crate::textconv::mm(nm), |r| r.says(flag, &me))
                };
                // No query names one pad: its part's pads on this net.
                let (of, one) = match pad.strip_prefix(&format!("{board}:")) {
                    Some(p) if !p.starts_with("via/") => {
                        let part = p.split_once('/').map_or(p, |x| x.0);
                        (json!({"part": part}), format!("{part}'s pads on {}", f.net))
                    }
                    _ => (json!({"kind": "via"}), format!("the vias of {}", f.net)),
                };
                let scope = json!({"all": [of, {"net": f.net}]});
                let mut details = json!({"spokes": kept, "wanted": wanted, "rule": source,
                                         "gap_nm": t.gap_nm, "spoke_nm": t.spoke_nm});
                for (key, raised) in [("gap", &t.gap_raised), ("spoke", &t.spoke_raised)] {
                    if let Some(r) = raised {
                        details[format!("{key}_asked_nm")] = json!(r.asked.value);
                        details[format!("{key}_held_by")] = json!(r.to.source);
                    }
                }
                out.push(super::drc::finding(
                    Code::PourThermalStarved,
                    Severity::Warning,
                    board,
                    vec![me.clone(), pad.clone()],
                    format!(
                        "{pad} meets {me} by {kept} thermal spoke(s), and at least {wanted} are \
                         wanted{}; its thermal gap is {} and its spokes' width is {}. Clear the \
                         copper or keepout blocking its other sides, or give {one} a smaller gap \
                         or narrower spokes (board rules add {board} thermal --scope '{scope}' \
                         --priority 10 connect.gap=… connect.spoke=…), or join them solid \
                         (connect.style=solid there), which takes more heat to solder",
                        if source == "ryueda" {
                            String::new()
                        } else {
                            format!(" ({source})")
                        },
                        is(t.gap_nm, &t.gap_raised, "clearance"),
                        is(t.spoke_nm, &t.spoke_raised, "min-width"),
                    ),
                    details,
                ));
            }
        }
        for k in &f.uncertain {
            out.push(super::drc::finding(
                Code::CopperContactUncertain,
                Severity::Warning,
                board,
                vec![format!("{me}#{k}")],
                format!("whether {me}'s region {k} touches its net's copper is within the bound"),
                json!({"region": k}),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::preset::JLC_2L;
    use crate::board::rules::Rules;
    use crate::board::testing::{MM, UM, board};
    use crate::doc;
    use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
    use serde_json::json;

    fn rules() -> Rules {
        Rules::from_parts(std::sync::Arc::new(JLC_2L), None, Default::default())
    }

    fn plane(net: &str) -> Pour {
        Pour::whole(net, CopperLayer::Top)
    }

    fn boxed(net: &str, x0: i64, prio: i64) -> Pour {
        let mut c = crate::board::file::Contour::rect(8 * MM, 8 * MM);
        c.start = [c.start[0] + x0, c.start[1] + MM];
        for e in &mut c.edges {
            if let crate::board::file::Op::Line { to } = e {
                *to = [to[0] + x0, to[1] + MM];
            }
        }
        Pour {
            whole: false,
            priority: prio,
            contour: Some(c),
            ..Pour::whole(net, CopperLayer::Top)
        }
    }

    /// The waves' fills are the order's: the same polygons, regions,
    /// places, islands, uncertain regions and thermals. Only the error
    /// bound may be tighter: a pour no longer inherits the bound of a
    /// higher pour it can't reach (its cut met nothing).
    /// `tiled` isn't compared: it holds the tiles' bounds and hashes,
    /// which only a later fill of the same pour reads.
    fn same_fill(got: &[PourInfo], want: &[PourInfo]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(
                (&g.id, g.layer, &g.polygons.polygons, &g.regions, &g.places),
                (&w.id, w.layer, &w.polygons.polygons, &w.regions, &w.places),
                "{}",
                g.id
            );
            assert_eq!(
                (g.islands_removed, &g.uncertain, &g.thermals),
                (w.islands_removed, &w.uncertain, &w.thermals),
                "{}",
                g.id
            );
            assert!(g.polygons.bound <= w.polygons.bound, "{}", g.id);
        }
    }

    /// #2663: a pour joins a plated board hole of its net as it does a
    /// through pad, a narrow ring too, and keeps its clearance from one of
    /// another net or none.
    #[test]
    fn a_pour_joins_its_nets_plated_board_hole_and_no_other() {
        use crate::board::drc;
        let at = Point::new(10 * MM, 5 * MM);
        let mut s = board(20 * MM, 10 * MM);
        s.plated_hole("h", (at.x, at.y), 800 * UM, MM, Some("a"))
            .smd("r1", "1", (2 * MM, 5 * MM), (MM, MM), Some("a"));
        let mut filled = |net: Option<&str>| {
            s.pads[0].net = net.map(Into::into);
            let pours = [(Id::parse("p", "pour").unwrap(), plane("a"))];
            let got = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
            let spokes = (got[0].thermals.iter())
                .find(|t| t.pad == "b:hole/h")
                .map(|t| t.kept);
            // The fill's nearest corner to the hole's centre.
            let near = (got[0].polygons.polygons.iter())
                .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes).flatten())
                .map(|q| ryu_math::hypot((q.x - at.x) as f64, (q.y - at.y) as f64))
                .fold(f64::MAX, f64::min);
            s.pours = got;
            let c = crate::board::connect::connect("b", &s);
            let near_hole = drc::hole_clearance(&c, &s, &rules(), drc::Scope::All);
            assert!(near_hole.is_empty(), "{net:?}: {near_hole:?}");
            s.pours.clear();
            (spokes, near)
        };
        let (spokes, near) = filled(Some("a"));
        assert_eq!(spokes, Some(4));
        assert!(near < 500_000.0, "the spokes reach the ring: {near}");
        // From the wall, a hole's clearance as DRC judges it.
        let wall = 400_000 + JLC_2L.hole_clearance(HoleKind::Npth, false);
        for net in [Some("b"), None] {
            let (spokes, near) = filled(net);
            assert_eq!(spokes, None, "{net:?}");
            assert!(near >= wall as f64, "{net:?}: {near} within {wall}");
        }
    }

    #[test]
    fn pours_apart_on_one_layer_fill_in_one_wave_and_a_plane_waits() {
        let mut s = board(30 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a")).smd(
            "r2",
            "1",
            (25 * MM, 5 * MM),
            (MM, MM),
            Some("b"),
        );
        let pours = vec![
            (Id::parse("pa", "pour").unwrap(), boxed("a", MM, 2)),
            (Id::parse("pb", "pour").unwrap(), boxed("b", 21 * MM, 1)),
            (Id::parse("pg", "pour").unwrap(), plane("gnd")),
        ];
        let list = order(&pours, s.n());
        let w = waves(&deps(&list, &flat(&s.outline), &rules()));
        assert_eq!(w, [0, 0, 1], "pa and pb apart; the plane waits for both");
        let got = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        same_fill(&got, &fill_in_order(&pours, &s, &rules(), &JLC_2L, &[]));
        // pa and pb reach their pads' nets; the gnd plane has no pad of
        // its net and drops its island.
        assert!(!got[0].regions.is_empty() && !got[1].regions.is_empty());
    }

    /// Review of 8.B: a thermal pad on or just past a pour's edge, with
    /// another net's track beyond it that only a spoke reaches. The crop
    /// keeps that track in the spokes' way, so the thermals are the
    /// order's (the reviewer's case: pad at 9 mm, track at 9.2 mm).
    #[test]
    fn spokes_past_the_area_meet_the_copper_the_order_meets() {
        let mut differ = Vec::new();
        for i in 0..10 {
            for j in 0..10 {
                let pad_x = 9 * MM - i * 150 * UM;
                let track_x = 9 * MM + j * 150 * UM;
                let mut s = board(20 * MM, 10 * MM);
                s.smd("r1", "1", (pad_x, 5 * MM), (MM, MM), Some("a"))
                    .track(
                        "t1",
                        "b",
                        CopperLayer::Top,
                        150 * UM,
                        &[(track_x, 2 * MM), (track_x, 8 * MM)],
                    );
                let pours = vec![(Id::parse("pa", "pour").unwrap(), boxed("a", MM, 0))];
                let got = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
                let want = fill_in_order(&pours, &s, &rules(), &JLC_2L, &[]);
                if got[0].thermals != want[0].thermals {
                    differ.push((
                        pad_x,
                        track_x,
                        got[0].thermals.clone(),
                        want[0].thermals.clone(),
                    ));
                }
                same_fill(&got, &want);
            }
        }
        assert!(differ.is_empty(), "{differ:?}");
    }

    #[test]
    fn seeded_pours_fill_in_waves_as_in_order_on_any_thread_count() {
        let mut parallel = 0;
        for seed in 0..24u64 {
            let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = move || {
                r ^= r << 13;
                r ^= r >> 7;
                r ^= r << 17;
                r
            };
            let mut s = board(40 * MM, 20 * MM);
            for (k, net) in ["a", "b", "gnd"].iter().enumerate() {
                let x = (next() % 36) as i64 * MM + 2 * MM;
                let y = (next() % 16) as i64 * MM + 2 * MM;
                s.smd(&format!("r{k}"), "1", (x, y), (MM, MM), Some(net));
            }
            let nets = ["a", "b", "gnd"];
            let n = 2 + (next() % 5) as usize;
            let mut pours: Vec<(Id, Pour)> = (0..n)
                .map(|k| {
                    let mut p = boxed(
                        nets[(next() % 3) as usize],
                        (next() % 30) as i64 * MM,
                        (next() % 4) as i64,
                    );
                    if let Some(c) = &mut p.contour {
                        let dy = (next() % 10) as i64 * MM;
                        c.start[1] += dy;
                        for e in &mut c.edges {
                            if let crate::board::file::Op::Line { to } = e {
                                to[1] += dy;
                            }
                        }
                    }
                    (Id::parse(&format!("p{k}"), "pour").unwrap(), p)
                })
                .collect();
            pours.push((
                Id::parse("plane", "pour").unwrap(),
                Pour::whole("gnd", CopperLayer::Bottom),
            ));
            let list = order(&pours, s.n());
            let w = waves(&deps(&list, &flat(&s.outline), &rules()));
            let top: Vec<usize> = list
                .iter()
                .zip(&w)
                .filter(|((l, _, _), _)| *l == 0)
                .map(|(_, w)| *w)
                .collect();
            if top
                .iter()
                .enumerate()
                .any(|(i, a)| top[i + 1..].contains(a))
            {
                parallel += 1;
            }
            let reference = fill_in_order(&pours, &s, &rules(), &JLC_2L, &[]);
            for threads in [1, 8] {
                let got = rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap()
                    .install(|| fill_all(&pours, &s, &rules(), &JLC_2L, &[]));
                same_fill(&got, &reference);
            }
        }
        println!("{parallel} of 24 seeds fill two pours of one layer in one wave");
        assert!(parallel > 0);
    }

    #[test]
    fn a_pour_reads_writes_and_is_judged() {
        let v = json!({"kind": POUR_KIND, "format": 1, "net": "rail:gnd", "layer": "in1", "whole": true,
                       "priority": 2, "connect": "solid", "islands": "keep",
                       "thermal": {"gap_nm": 300_000, "spoke_nm": 400_000}});
        let p: Pour = doc::from_value(v.clone(), "p.json", POUR_KIND, 1).unwrap();
        assert_eq!(doc::to_value(&p, POUR_KIND, 1), v);
        assert!(judge(&p, 4).is_empty());
        assert_eq!(judge(&p, 2)[0].error.code, Code::BoardLayerNotFound);
        let both = Pour {
            contour: Some(crate::board::file::Contour::rect(10, 10)),
            ..p.clone()
        };
        assert_eq!(judge(&both, 4)[0].error.code, Code::InvalidDocument);
        let neither = Pour {
            whole: false,
            ..p.clone()
        };
        assert_eq!(judge(&neither, 4)[0].error.code, Code::InvalidDocument);
        let open = Pour {
            whole: false,
            contour: Some(crate::board::file::Contour {
                start: [0, 0],
                edges: vec![crate::board::file::Op::Line { to: [5, 0] }],
            }),
            ..p.clone()
        };
        assert_eq!(judge(&open, 4)[0].error.code, Code::BoardContourInvalid);
        // Defaults are left out of the file.
        let bare: Pour = doc::from_value(
            json!({"kind": POUR_KIND, "format": 1, "net": "a", "layer": "top", "whole": true}),
            "p.json",
            POUR_KIND,
            1,
        )
        .unwrap();
        assert_eq!(bare.connect, Connect::Thermal);
        assert_eq!(bare.islands, Islands::Remove);
        assert_eq!(
            doc::to_value(&bare, POUR_KIND, 1)
                .as_object()
                .unwrap()
                .len(),
            5
        );
    }

    #[test]
    fn floors_are_the_presets() {
        let p = Pour {
            clearance_nm: Some(10),
            min_width_nm: Some(10),
            ..Pour::whole("a", crate::board::file::CopperLayer::Top)
        };
        let f = floors(&p, &crate::board::preset::JLC_2L);
        assert_eq!(
            f.iter()
                .filter(|x| x.error.code == Code::RuleBelowPreset)
                .count(),
            2
        );
    }

    /// ryueda 16.C: the rules decide each connection: with nothing said
    /// a pad is thermal and a via solid; a scoped rule makes vias thermal
    /// at two spokes and the board's makes pads solid; a pour's `none`
    /// leaves its pads cleared by the gap.
    #[test]
    fn the_fill_connects_as_the_rules_say() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("gnd"))
            .via("v1", "gnd", (12 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let of = |f: &PourInfo| -> Vec<(String, u8, u8)> {
            f.thermals
                .iter()
                .map(|t| (t.pad.clone(), t.kept, t.wanted))
                .collect()
        };
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        assert_eq!(of(&f[0]), [("b:r1/1".to_owned(), 4, 2)]);
        let file: super::super::rules::RulesFile = serde_json::from_str(
            r#"{"defaults":{"connect":{"style":"solid"}},"scoped":{"v":{"priority":1,"scope":{"kind":"via"},"set":{"connect":{"style":"thermal","spokes":2}}}}}"#,
        )
        .unwrap();
        let said = Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(file), Default::default());
        let f = fill_all(&pours, &s, &said, &JLC_2L, &[]);
        assert_eq!(of(&f[0]), [("b:via/v1".to_owned(), 2, 2)]);
        // The pour's `none`: no thermals, and the pad cleared by the gap.
        let mut none = plane("gnd");
        none.connect = Connect::None;
        let pours = vec![(Id::parse("p1", "pour").unwrap(), none)];
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        assert!(f[0].thermals.is_empty());
        let pad = Body::of_shape(&s.pads[0].copper, &BodyOptions::default());
        assert_eq!(measure::touches(&f[0].polygons.body(), &pad), Verdict::No);
    }

    /// #2608: the fill keeps from a hole what DRC asks there, the wider of
    /// the pour's rule and the hole's. Taking the pour's alone, a looser
    /// rule on its net brought it nearer another net's hole than allowed.
    #[test]
    fn the_fill_keeps_the_wider_of_its_rule_and_the_holes() {
        use crate::board::{connect::connect, drc};
        let mut s = board(40 * MM, 10 * MM);
        s.layers(4);
        s.via("v1", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .through("j1", "1", (15 * MM, 5 * MM), 1_700 * UM, MM, Some("a"))
            .hole("h1", (25 * MM, 5 * MM), 2 * MM)
            .plated_hole("h2", (35 * MM, 5 * MM), MM, 1_700 * UM, Some("a"))
            // The plane's own, which it keeps its copper for.
            .via("v2", "gnd", (39 * MM, 9 * MM), 300 * UM, 600 * UM);
        s.id = "b".into();
        let inner = CopperLayer::Inner(1);
        let pours = vec![(Id::parse("p1", "pour").unwrap(), Pour::whole("gnd", inner))];
        let gaps = |file: serde_json::Value| -> (Vec<i64>, usize) {
            let r = Rules::from_parts(
                std::sync::Arc::new(JLC_2L),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            );
            let mut s = s.clone();
            s.pours = fill_all(&pours, &s, &r, &JLC_2L, &[]);
            let fill = s.pours[0].polygons.body();
            let gaps = (s.holes[..4].iter())
                .map(|h| {
                    let wall = poly::flatten_hole(&h.shape, &fill::opts());
                    let wall = poly::simplify(&wall, poly::FillRule::NonZero).body();
                    measure::distance(&fill, &wall).unwrap().nm
                })
                .collect();
            let c = connect("b", &s);
            (gaps, drc::hole_clearance(&c, &s, &r, drc::Scope::All).len())
        };
        let loose = |scope: serde_json::Value| {
            json!({"defaults": {"hole_clearance_nm": 1_500 * UM},
                "scoped": {"x": {"priority": 1, "scope": scope,
                    "set": {"hole_clearance_nm": 50 * UM}}}})
        };
        let near = |got: i64, want: i64| (want..want + 5 * UM).contains(&got);
        // The pour's net asks less; the via's and the pad's ask 1.5 mm.
        for scope in [json!({"net": "gnd"}), json!({"kind": "pour"})] {
            let (g, faults) = gaps(loose(scope.clone()));
            assert!(
                near(g[0], 1_500 * UM) && near(g[1], 1_500 * UM),
                "{scope} {g:?}"
            );
            // A hole of no net asks nothing of its own: the preset's floor.
            assert!(g[2] < 1_500 * UM, "{scope} {g:?}");
            assert_eq!(faults, 0, "{scope}");
        }
        // Both ask less: the preset's floors.
        let (g, faults) = gaps(loose(json!({"everything": true})));
        assert!(g.iter().all(|g| *g < 1_500 * UM), "{g:?}");
        assert_eq!(faults, 0);
        // A rule on the holes alone is kept too, a hole's of no net with it.
        let (g, faults) = gaps(json!({"scoped": {"x": {"priority": 1,
            "scope": {"kind": "hole"}, "set": {"hole_clearance_nm": MM}}}}));
        assert!(g.iter().all(|g| near(*g, MM)), "{g:?}");
        assert_eq!(faults, 0);
    }

    /// #2707: a clearance rule reaches copper with no net, in the fill and
    /// in DRC alike: each kept the nets' clearance of it before, so neither
    /// said the rule was broken.
    #[test]
    fn a_clearance_rule_reaches_copper_with_no_net() {
        use crate::board::{connect::connect, drc};
        let mut s = board(40 * MM, 10 * MM);
        // A pad and a plated hole's ring, each once with a net and once
        // with none.
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("r1", "2", (12 * MM, 5 * MM), (MM, MM), None)
            .plated_hole("h1", (20 * MM, 5 * MM), MM, 2 * MM, Some("a"))
            .plated_hole("h2", (28 * MM, 5 * MM), MM, 2 * MM, None);
        s.id = "b".into();
        let mut pour = plane("gnd");
        pour.islands = Islands::Keep;
        let pours = vec![(Id::parse("p1", "pour").unwrap(), pour)];
        let fill = |r: &Rules| fill_all(&pours, &s, r, &JLC_2L, &[]);
        let of = |file: serde_json::Value| {
            Rules::from_parts(
                std::sync::Arc::new(JLC_2L),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            )
        };
        let plain = fill(&of(json!({})));
        let rule = |scope: serde_json::Value, set: serde_json::Value| {
            of(json!({"scoped": {"x": {"priority": 1, "scope": scope, "set": set}}}))
        };
        let wide = json!({"clearance_nm": 1_500 * UM});
        let by = json!({"clearance_by": {"pour/smd_pad": 1_500 * UM, "pour/th_pad": 1_500 * UM}});
        for (scope, set) in [
            (json!({"layer": ["top"]}), wide.clone()),
            (json!({"kind": "pad"}), wide),
            (json!({"layer": ["top"]}), by),
            (
                json!({"everything": true}),
                json!({"plane_clearance_nm": 1_500 * UM}),
            ),
        ] {
            let r = rule(scope.clone(), set.clone());
            let mut s = s.clone();
            // Filled by the rule: both of a kind lie as far off, and DRC
            // finds nothing.
            s.pours = fill(&r);
            let at = |layer: usize, shape: &Shape| {
                let f = s.pours.iter().find(|p| p.layer == layer).unwrap();
                let b = Body::of_shape(shape, &BodyOptions::default());
                measure::distance(&f.polygons.body(), &b).unwrap().nm
            };
            let gaps: Vec<i64> = s.pads.iter().map(|p| at(0, &p.copper)).collect();
            assert!(
                gaps.iter().all(|g| (1_500 * UM..1_505 * UM).contains(g)),
                "{scope} {set} {gaps:?}"
            );
            let judged = |s: &BoardShapes| drc::clearance(&connect("b", s), &r, drc::Scope::All);
            assert!(judged(&s).is_empty(), "{scope} {set}");
            // Filled without it, DRC says so of each, net or none.
            s.pours = plain.clone();
            let said = judged(&s);
            assert_eq!(said.len(), s.pads.len(), "{scope} {set} {said:?}");
            assert!(said.iter().all(|f| f.details["rule_nm"] == 1_500 * UM));
        }
        // A scope that asks for a net is of copper that has one.
        let r = rule(json!({"net": "a"}), json!({"clearance_nm": 1_500 * UM}));
        let mut s = s.clone();
        s.pours = plain;
        let said = drc::clearance(&connect("b", &s), &r, drc::Scope::All);
        assert_eq!(said.len(), 2, "{said:?}");
    }

    /// Review of #2718: a rule scoped by a part, its footprint, category
    /// or room is of the part's copper graphic too, in the fill as in DRC,
    /// so a fresh fill never breaks it. A board drawing is no part's.
    #[test]
    fn a_rule_scoped_by_a_part_reaches_its_copper_graphic() {
        use crate::board::testing::{rules_for_u1, scopes_of_u1};
        use crate::board::{connect::connect, drc};
        let mut s = board(40 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .copper_graphic("u1", "g1", 0, (15 * MM, 5 * MM), (MM, MM))
            .copper_drawing("d1", 0, (30 * MM, 5 * MM), (MM, MM));
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let plain = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        for scope in scopes_of_u1() {
            let r = rules_for_u1(&scope, 1_500 * UM);
            let mut s = s.clone();
            s.pours = fill_all(&pours, &s, &r, &JLC_2L, &[]);
            let f = s.pours.iter().find(|p| p.layer == 0).unwrap();
            let gap = |i: usize| {
                let b = Body::of_shape(&s.copper_graphics[i].shape, &BodyOptions::default());
                measure::distance(&f.polygons.body(), &b).unwrap().nm
            };
            assert!(
                (1_500 * UM..1_505 * UM).contains(&gap(0)),
                "{scope} {}",
                gap(0)
            );
            assert!(gap(1) < 200 * UM, "{scope} {}", gap(1));
            let judged = |s: &BoardShapes| drc::clearance(&connect("b", s), &r, drc::Scope::All);
            assert!(judged(&s).is_empty(), "{scope} {:?}", judged(&s));
            // Filled without the rule, DRC says so.
            s.pours = plain.clone();
            assert_eq!(judged(&s).len(), 1, "{scope}");
        }
    }

    /// #2519: a clearance of kilometres fills as one of the board's size
    /// does, and grows nothing further than that: its growing was what
    /// took tens of seconds.
    #[test]
    fn a_huge_rule_fills_as_the_boards_size_does() {
        let mut s = board(40 * MM, 20 * MM);
        s.via("v1", "a", (5 * MM, 5 * MM), 300 * UM, 600 * UM)
            .smd("r1", "1", (30 * MM, 5 * MM), (MM, 600 * UM), Some("gnd"))
            .hole("h1", (25 * MM, 5 * MM), 2 * MM);
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let km = 1_000_000 * MM;
        for (what, at) in [
            (
                "clearance_nm",
                json!({"scoped": {"x": {"priority": 1, "scope": {"net": "a"}}}}),
            ),
            ("hole_clearance_nm", json!({"defaults": {}})),
            ("edge_clearance_nm", json!({"defaults": {}})),
        ] {
            let filled = |nm: i64| {
                let mut file = at.clone();
                match file.pointer_mut("/scoped/x") {
                    Some(x) => x["set"] = json!({what: nm}),
                    None => file["defaults"][what] = json!(nm),
                }
                let file = serde_json::from_value(file).unwrap();
                let r =
                    Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(file), Default::default());
                let f = fill_all(&pours, &s, &r, &JLC_2L, &[]).remove(0);
                let far = (f.grown.0.values().flatten())
                    .map(|(g, _)| match g {
                        Grow::Shape(_, d) | Grow::Hole(_, d) => *d,
                        Grow::Flat(_) => 0,
                    })
                    .max();
                (f.polygons.polygons.clone(), f.regions.clone(), far)
            };
            let (huge, wide) = (filled(km), filled(90 * MM));
            assert_eq!((&huge.0, &huge.1), (&wide.0, &wide.1), "{what}");
            assert!(huge.2.unwrap() <= Extent::NEAR, "{what}: {:?}", huge.2);
        }
    }

    /// Review of #2718: a plated board hole's ring is a through pad to the
    /// fill and to DRC, with a net or none, and a pad with no name beside
    /// it is still the surface pad it is: a rule for one kind alone, or for
    /// each kind its own distance, is kept by a fresh fill.
    #[test]
    fn a_plated_holes_ring_is_a_through_pad_to_the_fill_and_drc() {
        use crate::board::{connect::connect, drc};
        let mut s = board(50 * MM, 10 * MM);
        s.plated_hole("h1", (5 * MM, 5 * MM), MM, 2 * MM, Some("a"))
            .plated_hole("h2", (13 * MM, 5 * MM), MM, 2 * MM, None)
            // A mounting tab, as a footprint's pad with no number is named.
            .smd("u1", "@p3", (21 * MM, 5 * MM), (MM, MM), None)
            .smd("u1", "2", (29 * MM, 5 * MM), (MM, MM), Some("a"))
            // Copper on both sides and no drill; a drill and copper on one.
            .smd("u1", "3", (37 * MM, 5 * MM), (MM, MM), None)
            .last_on(true, true, None)
            .smd("u1", "4", (45 * MM, 5 * MM), (MM, MM), None)
            .last_on(true, false, Some(500 * UM));
        s.pads[2].number = None;
        s.id = "b".into();
        let mut pour = plane("gnd");
        pour.islands = Islands::Keep;
        let pours = vec![(Id::parse("p1", "pour").unwrap(), pour)];
        let through = [true, true, false, false, true, false];
        for (scope, set, th, smd) in [
            (
                json!({"kind": "smd_pad"}),
                json!({"clearance_nm": 850 * UM}),
                100,
                850,
            ),
            (
                json!({"kind": "th_pad"}),
                json!({"clearance_nm": 850 * UM}),
                850,
                100,
            ),
            (
                json!({"everything": true}),
                json!({"clearance_by": {"pour/smd_pad": 700 * UM, "pour/th_pad": 1_300 * UM}}),
                1_300,
                700,
            ),
        ] {
            let file = json!({"scoped": {"x": {"priority": 1, "scope": scope, "set": set}}});
            let r = Rules::from_parts(
                std::sync::Arc::new(JLC_2L),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            );
            let mut s = s.clone();
            s.pours = fill_all(&pours, &s, &r, &JLC_2L, &[]);
            let f = s.pours.iter().find(|p| p.layer == 0).unwrap();
            for (p, through) in s.pads.iter().zip(through) {
                let b = Body::of_shape(&p.copper, &BodyOptions::default());
                let gap = measure::distance(&f.polygons.body(), &b).unwrap().nm;
                let need = if through { th } else { smd } * UM;
                assert!(
                    (need..need + 5 * UM).contains(&gap),
                    "{scope} {} {gap}",
                    p.reference
                );
            }
            let said = drc::clearance(&connect("b", &s), &r, drc::Scope::All);
            assert!(said.is_empty(), "{scope} {said:?}");
        }
    }

    /// Review of #2718: whatever two scoped rules say, a fresh fill keeps
    /// them as DRC judges them. Seeded boards of pads of every sort,
    /// plated holes, copper graphics and drawings, with a net and with
    /// none; a fill made without the rules breaks them on most.
    #[test]
    fn a_fresh_fill_keeps_every_scoped_rule() {
        let cases: Vec<(u64, bool)> = (0..400u64)
            .into_par_iter()
            .map(|seed| (seed, fresh_fill_bites(seed)))
            .collect();
        let bites = cases.iter().filter(|(_, b)| *b).count();
        assert!(bites >= 250, "the rules bite on {bites} boards of 400");
    }

    /// One board of [`a_fresh_fill_keeps_every_scoped_rule`]; whether a
    /// fill made without its rules breaks them.
    fn fresh_fill_bites(seed: u64) -> bool {
        use crate::board::testing::rules_for_u1;
        use crate::board::{connect::connect, drc};
        let mut st = 0x2718 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut next = move |n: i64| -> i64 {
            st = st.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((st >> 33) as i64).rem_euclid(n)
        };
        let mut s = board(60 * MM, 30 * MM);
        for k in 0..8i64 {
            let at = ((5 + 7 * k) * MM + next(MM), 8 * MM + next(14) * MM);
            let net = [None, Some("a"), Some("gnd"), None][next(4) as usize];
            let part = ["u1", "r1", "ch/u2"][next(3) as usize];
            let size = (300 * UM + next(MM), 300 * UM + next(MM));
            let side = next(2) as usize;
            let name = [k.to_string(), format!("@p{k}")][next(2) as usize].clone();
            match next(8) {
                0 | 1 => s.smd(part, &name, at, size, net),
                2 => s.smd(part, &name, at, size, net).last_on(true, true, None),
                3 => (s.smd(part, &name, at, size, net)).last_on(
                    side == 0,
                    side == 1,
                    Some(200 * UM),
                ),
                4 => s.plated_hole(&format!("h{k}"), at, 400 * UM, 900 * UM, net),
                5 | 6 => s.copper_graphic(part, &format!("g{k}"), side, at, size),
                _ => s.copper_drawing(&format!("d{k}"), side, at, size),
            };
        }
        s.id = "b".into();
        let scopes = [
            json!({"part": "U1"}),
            json!({"footprint": "lib:*"}),
            json!({"category": "module"}),
            json!({"region": "rf"}),
            json!({"layer": ["top"]}),
            json!({"kind": "graphic"}),
            json!({"kind": "pad"}),
            json!({"kind": "smd_pad"}),
            json!({"kind": "th_pad"}),
            json!({"net": "a"}),
            json!({"not": {"part": "U1"}}),
            json!({"any": [{"kind": "graphic"}, {"net": "a"}]}),
            json!({"all": [{"layer": ["bottom"]}, {"part": "U1"}]}),
            json!({"not": {"net": "a"}}),
            json!({"everything": true}),
        ];
        let mut some = || 50 * UM + next(1_400) * UM;
        let [a, b, c, d] = [some(), some(), some(), some()];
        let set = match next(4) {
            0 => json!({"plane_clearance_nm": a}),
            1 => json!({"clearance_by": {
                "pour/graphic": a, "pour/smd_pad": b, "pour/th_pad": c
            }}),
            _ => json!({"clearance_nm": a}),
        };
        let mut scope = || scopes[next(scopes.len() as i64) as usize].clone();
        let (one, two, pair) = (scope(), scope(), scope());
        let mut one = json!({"priority": 1 + next(3), "scope": one, "set": set});
        if next(3) == 0 {
            one["scope2"] = pair;
        }
        let two = json!({"priority": 2, "scope": two, "set": {"clearance_nm": d}});
        let file = json!({"scoped": {"x": one, "y": two}});
        let made = Rules::from_parts(
            std::sync::Arc::new(JLC_2L),
            Some(serde_json::from_value(file.clone()).unwrap()),
            Default::default(),
        );
        // The parts' and rooms' facts, with these rules.
        let mut r = rules_for_u1(&json!({"everything": true}), 200 * UM);
        (r.file, r.order) = (made.file, made.order);
        let mut u2 = r.parts["u1"].clone();
        u2.refdes = Some("U2".into());
        u2.footprint = Some("other:x".into());
        r.parts.insert("ch/u2".into(), u2);
        let mut pour = plane("gnd");
        pour.islands = Islands::Keep;
        if next(2) == 0 {
            pour.layer = crate::board::file::CopperLayer::Bottom;
        }
        let pours = vec![(Id::parse("p1", "pour").unwrap(), pour)];
        let broken = |s: &BoardShapes| -> Vec<_> {
            let mut said = drc::clearance(&connect("b", s), &r, drc::Scope::All);
            said.retain(|f| f.refs.iter().any(|x| x.contains(":pour/")));
            said
        };
        let plain = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        s.pours = fill_all(&pours, &s, &r, &JLC_2L, &[]);
        let said = broken(&s);
        assert!(said.is_empty(), "seed {seed}: {file} {said:?}");
        s.pours = plain;
        !broken(&s).is_empty()
    }

    /// ryueda 16.C: the fill's subjects are DRC's, so a rule the fill
    /// obeys is the rule DRC judges by.
    #[test]
    fn the_fills_subjects_are_drcs() {
        use crate::board::layout::Key;
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("gnd"))
            .via("v1", "gnd", (12 * MM, 5 * MM), 300 * UM, 600 * UM);
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let r = rules();
        s.pours = fill_all(&pours, &s, &r, &JLC_2L, &[]);
        let c = crate::board::connect::connect("b", &s);
        fn rule_part(x: crate::query::Subject<'_>) -> String {
            format!(
                "{:?}",
                (
                    x.net,
                    x.class,
                    x.diff_pair,
                    x.kind,
                    x.layer,
                    x.part,
                    x.footprint
                )
            )
        }
        let mut seen = 0;
        for (k, it) in &c.built.layout.items {
            if it.layer != 0 {
                continue;
            }
            let drc = rule_part(crate::board::drc::subject_of(&c, &r, k, 0));
            let ours = match k {
                Key::Pad { occ, .. } => {
                    item_subject(&r, Some("gnd"), Kind::SmdPad, "top", Some(occ.as_str()), "")
                }
                Key::Via(..) => item_subject(&r, Some("gnd"), Kind::Via, "top", None, ""),
                Key::Pour { .. } => pour_subject(&r, &pours[0].1, "top", ""),
                _ => continue,
            };
            assert_eq!(drc, rule_part(ours), "{k:?}");
            seen += 1;
        }
        assert!(seen >= 3, "{seen}");
    }

    /// ryueda 16.D: a keepout's 30° point cutting into a plane leaves a
    /// 30° gap in its copper, an acid trap: `copper_acute_angle` with
    /// `with: "pour"` at the point; none without the keepout.
    #[test]
    fn an_acid_trap_in_a_fill_is_an_acute_angle() {
        use ryu_board::geom::{Point, Region};
        use ryu_board::model::Polarity;
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (3 * MM, 5 * MM), (MM, MM), Some("gnd"));
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let acute = |s: &BoardShapes| -> Vec<serde_json::Value> {
            let mut s = s.clone();
            s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
            findings(&s, "b", &rules())
                .into_iter()
                .filter(|f| f.code == Code::CopperAcuteAngle)
                .map(|f| f.details)
                .collect()
        };
        assert!(acute(&s).is_empty(), "{:?}", acute(&s));
        // A 30° point at (10, 5), opening to the right past the board.
        let t = 3_215_390; // 12 mm · tan 15°
        let tri = ryu_board::shape::polygon(&[
            Point::new(10 * MM, 5 * MM),
            Point::new(22 * MM, 5 * MM - t),
            Point::new(22 * MM, 5 * MM + t),
        ])
        .unwrap();
        s.keepouts.push(crate::board::shapes::KeepoutInfo {
            reference: "b:keepout/k1".into(),
            part: None,
            layers: vec![0],
            keeps: vec![crate::footprint::Keep::Pours],
            shape: Shape::regions(Polarity::Positive, [Region::solid(tri)]),
            max_height_nm: None,
            side: None,
        });
        let got = acute(&s);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0]["with"], "pour");
        let (x, y) = (
            got[0]["at"][0].as_i64().unwrap() - 10 * MM,
            got[0]["at"][1].as_i64().unwrap() - 5 * MM,
        );
        assert!(x * x + y * y < (MM / 2) * (MM / 2), "{got:?}");
        let a = got[0]["angle_mdeg"].as_i64().unwrap();
        assert!((29_000..31_000).contains(&a), "{got:?}");
    }

    /// ryueda 16.D (the coxswain's ruling): acid traps are judged at the
    /// corners a pour's designer drew, not where the fill's clearances
    /// cut its copper: those wedges are silent; a 30° notch drawn in a pour's contour warns. Another net's
    /// via 0.7 mm from the board's edge cuts the plane's edge clearance, so
    /// the fill's copper meets itself in two 77° wedges either side of it.
    #[test]
    fn acid_traps_are_judged_at_drawn_corners_only() {
        let acute = |s: &BoardShapes, pours: &[(Id, Pour)]| {
            let mut s = s.clone();
            s.pours = fill_all(pours, &s, &rules(), &JLC_2L, &[]);
            let fill = s.pours[0].polygons.clone();
            let got: Vec<serde_json::Value> = findings(&s, "b", &rules())
                .into_iter()
                .filter(|f| f.code == Code::CopperAcuteAngle)
                .map(|f| f.details)
                .collect();
            (acid_traps(&fill, 90_000), got)
        };
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (3 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .via("v1", "sig", (10 * MM, 700 * UM), 300 * UM, 600 * UM);
        s.id = "b".into();
        let plane = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let (in_fill, got) = acute(&s, &plane);
        assert!(!in_fill.is_empty(), "the fill makes no wedge to judge");
        assert!(got.is_empty(), "{got:?}");
        // A pour whose contour has a 30° notch from its top edge, its tip
        // at (10, 5): 3 mm · tan 15° = 0.804 mm either side at the top.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (3 * MM, 3 * MM), (MM, MM), Some("gnd"));
        s.id = "b".into();
        let line = |x: i64, y: i64| crate::board::file::Op::Line { to: [x, y] };
        let notched = Pour {
            whole: false,
            contour: Some(crate::board::file::Contour {
                start: [2 * MM, 2 * MM],
                edges: vec![
                    line(18 * MM, 2 * MM),
                    line(18 * MM, 8 * MM),
                    line(10_803_848, 8 * MM),
                    line(10 * MM, 5 * MM),
                    line(9_196_152, 8 * MM),
                    line(2 * MM, 8 * MM),
                    line(2 * MM, 2 * MM),
                ],
            }),
            ..Pour::whole("gnd", CopperLayer::Top)
        };
        let (_, got) = acute(&s, &[(Id::parse("p1", "pour").unwrap(), notched)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0]["at"], serde_json::json!([10 * MM, 5 * MM]));
        let a = got[0]["angle_mdeg"].as_i64().unwrap();
        assert!((29_000..31_000).contains(&a), "{got:?}");
    }

    /// ryueda 16.C: a plane pinched between two other nets' pads is
    /// `pour_neck` under a 2 mm least, and nothing without one.
    #[test]
    fn a_planes_neck_is_found_under_its_least() {
        let mut s = board(20 * MM, 10 * MM);
        // Two pads of another net, 4 mm wide and running past the board's
        // top and bottom edges, leave a 2 mm gap across its middle; the plane narrows there to that less the
        // clearances, for longer than the least neck.
        s.smd("r1", "1", (10 * MM, 2 * MM), (4 * MM, 5 * MM), Some("sig"))
            .smd(
                "r1",
                "2",
                (10 * MM, 8500 * UM),
                (4 * MM, 4 * MM),
                Some("sig"),
            )
            // Its own net either side, so neither half is an island.
            .smd("r2", "1", (3 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r3", "1", (17 * MM, 5 * MM), (MM, MM), Some("gnd"));
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let necks = |r: &Rules| -> Vec<serde_json::Value> {
            let mut s = s.clone();
            s.pours = fill_all(&pours, &s, r, &JLC_2L, &[]);
            findings(&s, "b", r)
                .into_iter()
                .filter(|f| f.code == Code::PourNeck)
                .map(|f| f.details)
                .collect()
        };
        assert!(necks(&rules()).is_empty());
        let file: super::super::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"plane_neck_min_nm":2000000}}"#).unwrap();
        let said = Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(file), Default::default());
        let got = necks(&said);
        assert_eq!(got.len(), 1, "{got:?}");
        let w = got[0]["width_nm"].as_i64().unwrap();
        // The pads' 2 mm gap less a clearance each side.
        assert!((1_500_000..2_000_000).contains(&w), "{got:?}");
        assert_eq!(
            (&got[0]["rule_nm"], &got[0]["rule"], &got[0]["layer"]),
            (
                &serde_json::json!(2_000_000),
                &serde_json::json!("board"),
                &serde_json::json!("top")
            )
        );
    }

    /// ryueda 16.C (Q2102): a track over two pours of different nets on
    /// the layer below is `drc_reference_split`; a capacitor joining the
    /// two nets within `return_stitch_max` of the crossing answers it, and
    /// one farther off doesn't.
    #[test]
    fn a_stitched_split_is_answered() {
        use crate::board::file::CopperLayer;
        let mut s = board(20 * MM, 10 * MM);
        s.through("r2", "1", (3 * MM, 5 * MM), MM, 300 * UM, Some("gnd"))
            .through("r3", "1", (17 * MM, 5 * MM), MM, 300 * UM, Some("vin"))
            // At y = 8 mm, on a seam between the fill's tiles: each piece
            // holds its samples only uncertainly, and the pour still does.
            .track(
                "t",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 8 * MM), (17 * MM, 8 * MM)],
            );
        s.id = "b".into();
        let bottom = |net: &str, x0: i64| Pour {
            layer: CopperLayer::Bottom,
            ..boxed(net, x0, 0)
        };
        let pours = vec![
            (Id::parse("pa", "pour").unwrap(), bottom("gnd", MM)),
            (Id::parse("pb", "pour").unwrap(), bottom("vin", 10 * MM)),
        ];
        s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let splits = |s: &BoardShapes, r: &Rules| {
            super::super::controlled::splits(s, "b", r, None)
                .into_iter()
                .map(|f| f.details)
                .collect::<Vec<_>>()
        };
        let got = splits(&s, &rules());
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0]["pours"], serde_json::json!(["pa", "pb"]));
        assert_eq!(got[0]["nets"], serde_json::json!(["gnd", "vin"]));
        // C9 from gnd to vin, about 1.5 mm from the crossing at x = 9 mm.
        let mut stitched = s.clone();
        stitched
            .smd(
                "C9",
                "1",
                (9 * MM, 9 * MM),
                (500 * UM, 500 * UM),
                Some("gnd"),
            )
            .smd(
                "C9",
                "2",
                (10 * MM, 9 * MM),
                (500 * UM, 500 * UM),
                Some("vin"),
            );
        assert!(splits(&stitched, &rules()).is_empty());
        // Not a capacitor's designator: no answer.
        let mut resistor = s.clone();
        resistor
            .smd(
                "R9",
                "1",
                (9 * MM, 9 * MM),
                (500 * UM, 500 * UM),
                Some("gnd"),
            )
            .smd(
                "R9",
                "2",
                (10 * MM, 9 * MM),
                (500 * UM, 500 * UM),
                Some("vin"),
            );
        assert_eq!(splits(&resistor, &rules()).len(), 1);
        // Within 1 mm only: found again.
        let file: super::super::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"return_stitch_max_nm":1000000}}"#).unwrap();
        let near = Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(file), Default::default());
        assert_eq!(splits(&stitched, &near).len(), 1);
    }

    /// Review of ryueda 16.C: a split is a change of the reference's net,
    /// not of its pour. Two pours of one net under a track are continuous
    /// copper, and raise nothing.
    #[test]
    fn two_pours_of_one_net_are_no_split() {
        use crate::board::file::CopperLayer;
        let mut s = board(20 * MM, 10 * MM);
        s.through("r2", "1", (3 * MM, 5 * MM), MM, 300 * UM, Some("gnd"))
            .through("r3", "1", (17 * MM, 5 * MM), MM, 300 * UM, Some("gnd"))
            .track(
                "t",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 8 * MM), (17 * MM, 8 * MM)],
            );
        s.id = "b".into();
        let bottom = |net: &str, x0: i64| Pour {
            layer: CopperLayer::Bottom,
            ..boxed(net, x0, 0)
        };
        let pours = vec![
            (Id::parse("pa", "pour").unwrap(), bottom("gnd", MM)),
            (Id::parse("pb", "pour").unwrap(), bottom("gnd", 10 * MM)),
        ];
        s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let got = super::super::controlled::splits(&s, "b", &rules(), None);
        assert!(got.is_empty(), "{got:?}");
    }

    /// ryueda 16.C: a connection that states four spokes and keeps three
    /// is starved; one that states nothing wants two, as before.
    #[test]
    fn starved_by_the_resolved_count() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("gnd"))
            // Another net's track across the pad's +x spoke.
            .track(
                "t",
                "sig",
                CopperLayer::Top,
                200 * UM,
                &[(6 * MM, 3 * MM), (6 * MM, 7 * MM)],
            );
        s.id = "b".into();
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let starved = |s: &BoardShapes| -> Vec<serde_json::Value> {
            findings(s, "b", &rules())
                .into_iter()
                .filter(|f| f.code == Code::PourThermalStarved)
                .map(|f| f.details.clone())
                .collect()
        };
        assert_eq!(s.pours[0].thermals[0].kept, 3);
        assert!(starved(&s).is_empty());
        let file: super::super::rules::RulesFile =
            serde_json::from_str(r#"{"defaults":{"connect":{"spokes":4}}}"#).unwrap();
        let said = Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(file), Default::default());
        s.pours = fill_all(&pours, &s, &said, &JLC_2L, &[]);
        assert_eq!(
            starved(&s),
            [
                serde_json::json!({"spokes": 3, "wanted": 4, "rule": "board",
                                "gap_nm": 500_000, "spoke_nm": 500_000})
            ]
        );
    }

    #[test]
    fn a_plane_avoids_other_nets_and_reaches_its_own() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r1", "2", (15 * MM, 5 * MM), (MM, MM), Some("sig"));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        assert_eq!(f.len(), 1);
        let p = &f[0];
        assert!(!p.polygons.is_empty());
        let opts = BodyOptions::default();
        let fill = p.polygons.body();
        let sig = Body::of_shape(&s.pads[1].copper, &opts);
        // Exactly the clearance away from the other net's pad, at least.
        assert_eq!(measure::closer(&fill, &sig, 100 * UM), Verdict::No);
        // Its own pad by four spokes, and touching it.
        assert_eq!(
            p.thermals
                .iter()
                .map(|t| (t.pad.as_str(), t.kept, t.wanted))
                .collect::<Vec<_>>(),
            [("b:r1/1", 4, 2)]
        );
        let gnd = Body::of_shape(&s.pads[0].copper, &opts);
        assert_ne!(measure::touches(&fill, &gnd), Verdict::No);
        // Inside the edge clearance.
        let edges = Body::of_shape(&s.edges, &opts);
        assert_eq!(
            measure::closer(&fill, &edges, JLC_2L.edge_clearance_nm),
            Verdict::No
        );
    }

    /// #1381: a footprint's copper graphic claims no net, so a plane keeps
    /// clear of it as of another net's copper.
    #[test]
    fn a_plane_clears_a_footprints_copper_graphic() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .copper_graphic("u1", "g1", 0, (15 * MM, 5 * MM), (MM, MM));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let fill = f[0].polygons.body();
        let logo = Body::of_shape(&s.copper_graphics[0].shape, &BodyOptions::default());
        assert_eq!(measure::closer(&fill, &logo, 100 * UM), Verdict::No);
    }

    #[test]
    fn a_plane_clears_a_copper_drawing() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .copper_drawing("d1", 0, (15 * MM, 5 * MM), (MM, MM));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let fill = f[0].polygons.body();
        let logo = Body::of_shape(&s.copper_graphics[0].shape, &BodyOptions::default());
        assert_eq!(measure::closer(&fill, &logo, 100 * UM), Verdict::No);
    }

    #[test]
    fn higher_priority_fills_first_and_a_lower_clears_it() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a")).smd(
            "r1",
            "2",
            (15 * MM, 5 * MM),
            (MM, MM),
            Some("b"),
        );
        let hi = Pour {
            priority: 1,
            ..plane("a")
        };
        let lo = plane("b");
        let pours = vec![
            (Id::parse("lo", "pour").unwrap(), lo),
            (Id::parse("hi", "pour").unwrap(), hi),
        ];
        let f = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let a = f.iter().find(|x| x.net == "a").unwrap();
        let b = f.iter().find(|x| x.net == "b").unwrap();
        assert!(a.polygons.area2() > 0);
        // The lower pour is what is left: cleared from the higher's fill.
        assert_eq!(
            measure::closer(&a.polygons.body(), &b.polygons.body(), 100 * UM),
            Verdict::No
        );
    }

    #[test]
    fn fills_are_the_same_on_one_thread_and_eight() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .via("v1", "sig", (12 * MM, 5 * MM), 300 * UM, 600 * UM);
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| fill_all(&pours, &s, &rules(), &JLC_2L, &[]))
        };
        assert_eq!(run(1), run(8));
    }
    #[test]
    fn an_empty_fill_and_a_starved_pad_are_warnings() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"));
        // A contour too small to hold anything past its clearances.
        let tiny = Pour {
            whole: false,
            contour: Some(crate::board::file::Contour {
                start: [15 * MM, 5 * MM],
                edges: vec![
                    crate::board::file::Op::Line {
                        to: [15 * MM + 100, 5 * MM],
                    },
                    crate::board::file::Op::Line {
                        to: [15 * MM + 100, 5 * MM + 100],
                    },
                    crate::board::file::Op::Line {
                        to: [15 * MM, 5 * MM],
                    },
                ],
            }),
            ..plane("gnd")
        };
        let pours = vec![(Id::parse("p1", "pour").unwrap(), tiny)];
        s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let f = findings(&s, "b", &rules());
        assert_eq!(
            f.iter().map(|x| x.code).collect::<Vec<_>>(),
            [Code::PourEmpty]
        );
        assert_eq!(f[0].severity, crate::fault::Severity::Warning);
    }

    #[test]
    fn a_starved_thermal_wants_wanted_spokes() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r2", "1", (34 * MM / 10, 5 * MM), (MM, MM), Some("sig"))
            .smd("r3", "1", (5 * MM, 66 * MM / 10), (MM, MM), Some("sig"))
            .smd("r4", "1", (5 * MM, 34 * MM / 10), (MM, MM), Some("sig"));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        s.pours = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let f = findings(&s, "b", &rules());
        let starved: Vec<_> = f
            .iter()
            .filter(|x| x.code == Code::PourThermalStarved)
            .collect();
        assert_eq!(starved.len(), 1, "{f:?}");
        assert_eq!(starved[0].details["spokes"], 1);
        // It says what is wanted and the ways out (round 7.G, buck-1).
        assert_eq!(starved[0].details["wanted"], WANTED_SPOKES);
        assert!(
            starved[0]
                .message
                .contains(&format!("at least {WANTED_SPOKES}")),
            "{}",
            starved[0].message
        );
        assert!(
            starved[0].message.contains("connect.style=solid"),
            "{}",
            starved[0].message
        );
        // ryueda 15.E (#1250): the gap and spoke it was drawn with, and the
        // ways out in order (#2677): clear what blocks it, then its own
        // part's thermals, then solid.
        let d = &starved[0].details;
        assert!(d["gap_nm"].as_i64().is_some_and(|g| g > 0), "{d}");
        assert!(d["spoke_nm"].as_i64().is_some_and(|w| w > 0), "{d}");
        let m = &starved[0].message;
        let at = |k: &str| m.find(k).unwrap_or_else(|| panic!("{k} in {m}"));
        assert!(at("Clear the copper") < at("connect.spoke="), "{m}");
        assert!(at("connect.spoke=") < at("connect.style=solid"), "{m}");
        assert!(
            m.contains(r#"--scope '{"all":[{"part":"r1"},{"net":"gnd"}]}'"#),
            "{m}"
        );
        // Nothing was raised, and it says nothing of it.
        assert!(!m.contains("asked"), "{m}");
        assert!(d.get("spoke_asked_nm").is_none(), "{d}");
        assert!(starved[0].refs.contains(&"b:r1/1".to_owned()));
    }

    /// #2677: spokes asked narrower than the pour's least width are drawn
    /// at that width; the finding says so, and what would give way.
    #[test]
    fn a_starved_thermal_says_what_widened_its_spokes() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r2", "1", (34 * MM / 10, 5 * MM), (MM, MM), Some("sig"))
            .smd("r3", "1", (5 * MM, 66 * MM / 10), (MM, MM), Some("sig"))
            .smd("r4", "1", (5 * MM, 34 * MM / 10), (MM, MM), Some("sig"));
        let file: crate::board::rules::RulesFile = serde_json::from_value(json!({

            "defaults": {"pour": {"thermal_spoke_nm": 250_000}}
        }))
        .unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file),
            Default::default(),
        );
        let mut p = plane("gnd");
        p.min_width_nm = Some(500_000);
        let warned = rules.thermal_overridden("b:pour/p1", &p);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert_eq!(warned[0].details["set"], 250_000);
        assert_eq!(warned[0].details["used"], 500_000);
        assert_eq!(warned[0].details["source"], "pour");
        let pours = vec![(Id::parse("p1", "pour").unwrap(), p.clone())];
        s.pours = fill_all(&pours, &s, &rules, &JLC_2L, &[]);
        let f = findings(&s, "b", &rules);
        let t = f
            .iter()
            .find(|x| x.code == Code::PourThermalStarved)
            .expect("starved");
        assert_eq!(t.details["spoke_nm"], 500_000);
        assert_eq!(t.details["spoke_asked_nm"], 250_000);
        assert_eq!(t.details["spoke_held_by"], "pour");
        assert!(t.details.get("gap_asked_nm").is_none(), "{}", t.details);
        assert!(
            t.message
                .contains("board pour edit b p1 --min-width 0.25mm"),
            "{}",
            t.message
        );
        // The pour's own width at the spokes': nothing gives way.
        p.min_width_nm = Some(250_000);
        assert!(rules.thermal_overridden("b:pour/p1", &p).is_empty());
    }

    #[test]
    fn the_details_text_names_wanted_spokes() {
        // ryu-doc can't read the constant; this holds the two together.
        let k = crate::error::details::find(Code::PourThermalStarved, "wanted").unwrap();
        assert!(
            k.about.contains(&format!("else {WANTED_SPOKES}")),
            "{}",
            k.about
        );
    }

    /// Two boxed pours on top, a plane under them that waits for both,
    /// and a plane on the bottom: ryueda 25.A's keep tests' board.
    fn kept_board() -> (crate::board::shapes::BoardShapes, Vec<(Id, Pour)>) {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("r1", "2", (25 * MM, 5 * MM), (MM, MM), Some("b"))
            .smd("r2", "1", (35 * MM, 15 * MM), (MM, MM), Some("gnd"));
        let pours = vec![
            (Id::parse("pa", "pour").unwrap(), boxed("a", MM, 2)),
            (Id::parse("pb", "pour").unwrap(), boxed("b", 21 * MM, 1)),
            (Id::parse("pg", "pour").unwrap(), plane("gnd")),
            (
                Id::parse("ph", "pour").unwrap(),
                Pour::whole("gnd", CopperLayer::Bottom),
            ),
        ];
        (s, pours)
    }

    /// Whether `a` is `b` kept: its very regions, and its very grown
    /// obstacles, which a refill (reusing tiles) makes anew.
    fn same_regions(a: &PourInfo, b: &PourInfo) -> bool {
        std::sync::Arc::ptr_eq(&a.grown, &b.grown)
            && a.regions.len() == b.regions.len()
            && a.regions
                .iter()
                .zip(&b.regions)
                .all(|(x, y)| std::sync::Arc::ptr_eq(x, y))
    }

    #[test]
    fn a_pour_nothing_reached_is_kept() {
        let (s, pours) = kept_board();
        let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        let off = [Reached {
            rect: Some(Rect::new(
                Point::new(-90 * MM, -90 * MM),
                Point::new(-89 * MM, -89 * MM),
            )),
            layer: None,
            by: 0,
        }];
        let again = fill_all_reached(&pours, &s, &rules(), &JLC_2L, &first, Some(&off));
        assert_eq!(again, first);
        for (a, b) in again.iter().zip(&first) {
            assert!(same_regions(a, b), "{} kept whole", a.id);
        }
        // Nothing reached is no keep: `None` fills every pour.
        let fresh = fill_all_reached(&pours, &s, &rules(), &JLC_2L, &first, None);
        assert_eq!(fresh, first);
    }

    #[test]
    fn a_pour_reached_is_filled_again() {
        let (mut s, pours) = kept_board();
        let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        // Another net's track across pa's edge, on top.
        s.track(
            "t1",
            "x",
            CopperLayer::Top,
            300 * UM,
            &[(5 * MM, 0), (5 * MM, 6 * MM)],
        );
        let rect = s.tracks.last().unwrap().shape.bounds().unwrap();
        let reached = [Reached {
            rect: Some(rect),
            layer: Some(0),
            by: 0,
        }];
        let again = fill_all_reached(&pours, &s, &rules(), &JLC_2L, &first, Some(&reached));
        let fresh = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        same_fill(&again, &fresh);
        let by =
            |f: &[PourInfo], id: &str| f.iter().find(|x| x.id.as_str() == id).cloned().unwrap();
        assert_ne!(
            by(&again, "pa").polygons,
            by(&first, "pa").polygons,
            "pa cut"
        );
        assert!(
            !same_regions(&by(&again, "pa"), &by(&first, "pa")),
            "pa refilled"
        );
        assert!(
            same_regions(&by(&again, "pb"), &by(&first, "pb")),
            "pb kept"
        );
        assert!(
            same_regions(&by(&again, "ph"), &by(&first, "ph")),
            "the bottom kept"
        );
        assert_ne!(
            by(&again, "pg").polygons,
            by(&first, "pg").polygons,
            "the plane cut"
        );
    }

    #[test]
    fn a_kept_fill_equals_a_fresh_one() {
        let mut kept = 0;
        for seed in 0..32u64 {
            let (mut s, pours) = kept_board();
            let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
            let mut g = ryu_board::testing::Lcg::new(seed);
            let mut reached = Vec::new();
            for k in 0..g.range(1, 3) {
                let (x, y) = (g.range(-10, 50) * MM, g.range(-10, 30) * MM);
                let net = ["a", "b", "gnd", "x"][g.range(0, 3) as usize];
                let bottom = g.coin();
                if g.coin() {
                    let layer = if bottom {
                        CopperLayer::Bottom
                    } else {
                        CopperLayer::Top
                    };
                    let (dx, dy) = (g.range(-3, 3) * MM, g.range(-3, 3) * MM);
                    s.track(
                        &format!("t{k}"),
                        net,
                        layer,
                        250 * UM,
                        &[(x, y), (x + dx + 1, y + dy)],
                    );
                    reached.push(Reached {
                        rect: s.tracks.last().unwrap().shape.bounds(),
                        layer: Some(usize::from(bottom)),
                        by: 0,
                    });
                } else {
                    s.smd(&format!("u{k}"), "1", (x, y), (MM, MM), Some(net));
                    reached.push(Reached {
                        rect: s.pads.last().unwrap().copper.bounds(),
                        layer: Some(0),
                        by: fill::TILE,
                    });
                }
            }
            let again = fill_all_reached(&pours, &s, &rules(), &JLC_2L, &first, Some(&reached));
            let fresh = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
            same_fill(&again, &fresh);
            kept += again
                .iter()
                .zip(&first)
                .filter(|(a, b)| same_regions(a, b))
                .count();
        }
        assert!(kept > 16, "pours kept over 32 seeds: {kept}");
    }

    /// #2176: another net's track in the strip between two pads whose
    /// spokes reach the pour, beside its area and out of every spoke's
    /// way, is nothing to the fill: added or removed, the pour is kept,
    /// and holds the error bound a fresh fill does.
    #[test]
    fn a_track_between_two_pads_beside_a_pour_leaves_its_bound() {
        let mut s = board(60 * MM, 90 * MM);
        let x = 198 * MM / 10;
        s.smd("r1", "1", (x, 10 * MM), (10 * MM, 2 * MM), Some("a"))
            .smd("r1", "2", (x, 80 * MM), (10 * MM, 2 * MM), Some("a"));
        let at = |x: i64, y: i64| crate::board::file::Op::Line { to: [x, y] };
        let pour = Pour {
            whole: false,
            contour: Some(crate::board::file::Contour {
                start: [25 * MM, 5 * MM],
                edges: vec![
                    at(55 * MM, 5 * MM),
                    at(55 * MM, 85 * MM),
                    at(25 * MM, 85 * MM),
                    at(25 * MM, 5 * MM),
                ],
            }),
            ..plane("a")
        };
        let pours = vec![(Id::parse("p1", "pour").unwrap(), pour)];
        let fresh =
            |s: &crate::board::shapes::BoardShapes| fill_all(&pours, s, &rules(), &JLC_2L, &[]);
        let without = s.clone();
        assert!(!fresh(&without)[0].thermals.is_empty(), "spokes reach it");
        for x in 18..=22 {
            let mut with = without.clone();
            with.track(
                "t1",
                "x",
                CopperLayer::Top,
                250 * UM,
                &[(x * MM, 40 * MM), (x * MM, 50 * MM)],
            );
            let reached = [Reached {
                rect: with.tracks.last().unwrap().shape.bounds(),
                layer: Some(0),
                by: 0,
            }];
            for (was, now) in [(&without, &with), (&with, &without)] {
                let first = fresh(was);
                let again =
                    fill_all_reached(&pours, now, &rules(), &JLC_2L, &first, Some(&reached));
                assert!(same_regions(&again[0], &first[0]), "x {x}: kept");
                let want = fresh(now);
                same_fill(&again, &want);
                assert_eq!(again[0].polygons.bound, want[0].polygons.bound, "x {x}");
            }
        }
    }

    #[test]
    fn a_refill_reuses_the_tiles_an_edit_doesnt_reach() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r1", "2", (35 * MM, 15 * MM), (MM, MM), Some("sig"));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        assert!(
            first[0].tiled.tiles.len() > 8,
            "a 40 by 20 mm board in 8 mm tiles"
        );
        s.smd("r2", "1", (35 * MM, 5 * MM), (MM, MM), Some("sig"));
        let again = fill_all(&pours, &s, &rules(), &JLC_2L, &first);
        assert_eq!(again, fill_all(&pours, &s, &rules(), &JLC_2L, &[]));
        let changed = again[0]
            .tiled
            .tiles
            .iter()
            .filter(|t| {
                first[0]
                    .tiled
                    .tiles
                    .iter()
                    .find(|u| u.at == t.at)
                    .is_none_or(|u| u.key != t.key)
            })
            .count();
        assert!(
            (1..=4).contains(&changed),
            "{changed} tiles changed for one pad"
        );
    }

    /// A via added through two planes refills, on each, only the tiles
    /// whose windows meet it, and equals a fill from nothing (ryueda
    /// 21.D, #1277: design 1374's third via item). One via's pad, with the
    /// fill's reach, meets at most a 2 by 2 block of 8 mm tiles; with
    /// their neighbours' windows, 3 by 3. A via of the plane's own net
    /// changes nothing there.
    #[test]
    fn a_vias_planes_refill_only_its_tiles() {
        for (net, at) in [("sig", (20 * MM, 10 * MM)), ("gnd", (24 * MM, 8 * MM))] {
            let mut s = board(40 * MM, 20 * MM);
            s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
                .smd("r1", "2", (35 * MM, 15 * MM), (MM, MM), Some("sig"));
            let pours = vec![
                (Id::parse("p1", "pour").unwrap(), plane("gnd")),
                (
                    Id::parse("p2", "pour").unwrap(),
                    Pour::whole("gnd", CopperLayer::Bottom),
                ),
            ];
            let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
            s.via("v1", net, at, 300 * UM, 600 * UM);
            let again = fill_all(&pours, &s, &rules(), &JLC_2L, &first);
            assert_eq!(again, fill_all(&pours, &s, &rules(), &JLC_2L, &[]), "{net}");
            for (was, now) in first.iter().zip(&again) {
                let changed = now
                    .tiled
                    .tiles
                    .iter()
                    .filter(|t| {
                        was.tiled
                            .tiles
                            .iter()
                            .find(|u| u.at == t.at)
                            .is_none_or(|u| u.key != t.key)
                    })
                    .count();
                // A via of the plane's own net, connected solid, leaves the
                // plane as it was; another net's via clears a hole in it.
                let least = usize::from(net != "gnd");
                assert!(
                    (least..=9).contains(&changed),
                    "{net}: {changed} of {} tiles refilled for one via",
                    now.tiled.tiles.len()
                );
            }
        }
    }

    #[test]
    fn a_refill_keeps_the_regions_of_tiles_it_reused() {
        let mut s = board(40 * MM, 20 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r1", "2", (35 * MM, 15 * MM), (MM, MM), Some("sig"));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        s.smd("r2", "1", (35 * MM, 5 * MM), (MM, MM), Some("sig"));
        let again = fill_all(&pours, &s, &rules(), &JLC_2L, &first);
        let fresh = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        // Every region is what a fresh fill makes, place by place.
        assert_eq!(again, fresh);
        let (was, now) = (&first[0], &again[0]);
        let tile = |f: &PourInfo, x: i64, y: i64| {
            f.tiled
                .tiles
                .iter()
                .find(|t| (t.at.x, t.at.y) == (x, y))
                .map(|t| (t.key, t.dropped.clone()))
        };
        let (mut kept, mut made) = (0, 0);
        for (place, r) in now.places.iter().zip(&now.regions) {
            let old = was
                .places
                .iter()
                .position(|p| p == place)
                .map(|i| &was.regions[i]);
            let held = tile(was, place.0, place.1).is_some()
                && tile(was, place.0, place.1) == tile(now, place.0, place.1);
            if held {
                // A tile that held keeps the last fill's `Arc` there.
                assert!(
                    old.is_some_and(|o| std::sync::Arc::ptr_eq(o, r)),
                    "{place:?} held but its region is new"
                );
                kept += 1;
            } else {
                assert!(
                    old.is_none_or(|o| !std::sync::Arc::ptr_eq(o, r)),
                    "{place:?} refilled but kept its region"
                );
                made += 1;
            }
        }
        assert!(kept > 0 && made > 0, "kept {kept}, made {made}");
        // A fill without a last one shares nothing with it.
        assert!(
            fresh[0]
                .regions
                .iter()
                .all(|r| !was.regions.iter().any(|o| std::sync::Arc::ptr_eq(o, r)))
        );
    }

    #[test]
    fn the_pour_diff_puts_only_the_places_that_changed() {
        use super::super::layout::{put_pour, put_pour_changed};
        use std::collections::{BTreeMap, BTreeSet};
        let mut s = board(40 * MM, 20 * MM);
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("gnd"))
            .smd("r1", "2", (35 * MM, 15 * MM), (MM, MM), Some("sig"));
        let pours = vec![(Id::parse("p1", "pour").unwrap(), plane("gnd"))];
        let first = fill_all(&pours, &s, &rules(), &JLC_2L, &[]);
        s.smd("r2", "1", (35 * MM, 5 * MM), (MM, MM), Some("sig"));
        let again = fill_all(&pours, &s, &rules(), &JLC_2L, &first);
        // Whole: every place both ways, those alike dropped.
        let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
        put_pour(&first[0], &mut a);
        put_pour(&again[0], &mut b);
        let whole: BTreeSet<_> = a
            .keys()
            .chain(b.keys())
            .filter(|k| a.get(*k) != b.get(*k))
            .cloned()
            .collect();
        // By place: only the places whose `Arc` changed.
        let (mut c, mut d) = (BTreeMap::new(), BTreeMap::new());
        put_pour_changed(&first[0], &again[0], &mut c, &mut d);
        let by_place: BTreeSet<_> = c
            .keys()
            .chain(d.keys())
            .filter(|k| c.get(*k) != d.get(*k))
            .cloned()
            .collect();
        assert!(!whole.is_empty());
        assert_eq!(by_place, whole);
        assert!(
            c.len() + d.len() < a.len() + b.len(),
            "nothing was left out"
        );
        for (k, it) in &c {
            assert_eq!(a.get(k), Some(it));
        }
        for (k, it) in &d {
            assert_eq!(b.get(k), Some(it));
        }
    }
}
