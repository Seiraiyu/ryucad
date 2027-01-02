//! A board for `generated::write`'s design, written as files: its chain
//! of resistors in a serpentine of rows, each joined to the next by
//! tracks (on top, or down a via, along the bottom and up again), and at
//! most one seeded fault (design 732's property tests and bars).

#![allow(dead_code)]

#[path = "generated.rs"]
pub mod generated;

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub const UM: i64 = 1_000;
pub const MM: i64 = 1_000_000;
/// A part's pads' offset from its centre.
pub const PAD: i64 = 480 * UM;
/// The outline's margin round the parts' centres.
pub const MARGIN: i64 = 3 * MM;
const VIA_OFFSET: i64 = 1_200 * UM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Connection `n`'s last point moved onto the next part's other pad.
    Short(usize),
    /// Part `n` moved up until its courtyard overlaps the row above's by 0.1 mm.
    Overlap(usize),
    /// Connection `n`'s first via left a nanometre short of its ring.
    ShrunkVia(usize),
    /// Connection `n`'s first via (by the bottom) ends at `in1`: a blind
    /// via, and the bottom leg cut off (ryueda 7.A).
    ViaToIn1(usize),
    /// Part `n` turned over to the bottom where it is, its routes left as
    /// they were (ryueda 7.A).
    Flip(usize),
    /// Connection `n`'s first via (by the bottom) made 400 µm across, and a
    /// stub of another net on `in1` 170 µm from its hole's wall and 120 µm
    /// from its ring (ryueda 7.A).
    HoleGap(usize),
    /// Connection `n` (on `in1`) with both its vias made blind, top to
    /// `in1`: their spans the only findings (ryueda 7.A).
    InnerBlind(usize),
    /// [`Fault::InnerBlind`] with the `in1` leg moved to `in2`, below the
    /// vias' spans: it meets neither, so its net opens (ryueda 7.A).
    InnerMove(usize),
    /// Connection `n`'s top-layer legs moved a nanometre towards the row
    /// above, still on their pads (ryueda 7.B: a waiver's limit exceeded).
    Nudge(usize),
    /// Connection `n`'s first via (by the bottom) moved to 60 µm from its
    /// pad's copper (ryueda 16.A: drc_same_net_spacing).
    ViaAtPad(usize),
    /// Connection `n`'s first via moved onto its pad's centre (ryueda
    /// 16.A: drc_via_in_pad on jlc-2l).
    ViaInPad(usize),
    /// Part `n`'s designator shown on its pad 1, reading at 0° (ryueda
    /// 16.B: silk_over_pad).
    RefOnPad(usize),
    /// Part `n`'s designator shown [`ABOVE`] it, reading at 180°
    /// (ryueda 16.B: designator_unreadable).
    RefTurned(usize),
    /// On a planes board: a pour of connection `n`'s own net on `in2` at
    /// priority 2 over its row, from the board's edge to a third of the
    /// way along its bottom leg (tied by its first via), so the leg's
    /// reference changes net under it, from `in2`'s plane's (connection
    /// 0's) to its own: `n` is not 0 (ryueda 16.C: drc_reference_split).
    SplitRef(usize),
    /// On a planes board: two keepouts of pours on `in1` across the board
    /// at x = [`neck_x`], leaving 0.3 mm of the `in1` plane between them
    /// half a pitch above the first row,
    /// and a least neck of 0.5 mm on `in1`'s plane (ryueda 16.C:
    /// pour_neck).
    Neck,
    /// On a planes board: four spokes stated for every connection (ryueda
    /// 16.C: pour_thermal_starved where fewer are kept).
    Starved,
    /// Connection `n` (a [`Spec::straight`] one) with a 1 mm stub of its
    /// net off its middle, its end on nothing (ryueda 16.D:
    /// copper_antenna).
    Antenna(usize),
    /// Connection `n` (straight) through two joints at a third and two
    /// thirds of its run, with a loop of its net between them below the
    /// row that leaves each at 30° (ryueda 16.D: copper_acute_angle).
    AcuteJoin(usize),
    /// The footprint's pad 1 with an 80 µm copper finger drawn off its
    /// edge, on every part (ryueda 16.D: copper_sliver).
    Sliver,
    /// On four layers: the board's rules allow vias from `top` to `in1`
    /// only, so every through via is outside its pairs (ryueda 16.D:
    /// drc_layer_pair).
    LayerPair,
    /// Connection `n` (straight), at the least track width, leaving its
    /// first pad straight for 180 µm past the pad's edge, then bending
    /// (ryueda 16.D: smd_to_corner).
    CornerBend(usize),
    /// Connection `n` (straight) drawn 600 µm wide, over its pads'
    /// narrower side (560 µm) but within the face it leaves by (ryueda
    /// 16.D: smd_neck).
    NeckDown(usize),
    /// Connection `n` (straight) leaving its first pad through the pad's
    /// corner (ryueda 16.D: smd_entry).
    CornerEntry(usize),
    /// On a planes board, every part a capacitor: connection `n` (by
    /// vias) with its first via gone, so its first pad's nearest via into
    /// the plane is its second, over 2 mm along (ryueda 16.D:
    /// smd_to_plane).
    FarCap(usize),
    /// The board's rules ask 5 mm between every two parts' bodies, more
    /// than any pitch leaves (ryueda 16.E: drc_component_spacing).
    SpacingTooClose,
    /// A scoped rule lets part `n` turn to 90° only (ryueda 16.E:
    /// placement_orientation).
    TurnedWrong(usize),
    /// A scoped rule puts part `n` on the bottom only; it is on the top
    /// (ryueda 16.E: placement_side).
    WrongSide(usize),
    /// A room for part `n` in the board's corner, away from it (ryueda
    /// 16.E: room_outside).
    OutOfRoom(usize),
    /// A strict room for `U*` (no part) round part `n` (ryueda 16.E:
    /// room_intruder).
    IntoStrictRoom(usize),
    /// The footprint's courtyard gains a finger 2 mm off its centre,
    /// reaching past the next row's tracks, so other rows' nets run
    /// under it (ryueda 16.E: drc_under_part, a warning by default).
    UnderPart,
    /// Every part an open solder jumper whose footprint bridges its pads
    /// with copper (ryueda 16.E: jumper_state_mismatch).
    OpenJumperBridged,
    /// The footprint 0.5 mm tall, and a top keepout of 0.3 mm round part
    /// `n` (ryueda 16.E: drc_keepout_height).
    LegsKeepout(usize),
    /// Connection `n` (by vias) under a rule routing its net on the top
    /// only: its bottom leg is off its layers (ryueda 16.F: route_layer).
    OffLayer(usize),
    /// Connection `n` (by vias) under a rule allowing its net only a
    /// 0.2/0.45 mm via (ryueda 16.F: drc_via_style).
    OddVia(usize),
    /// Connection `n` (by vias) under a rule allowing its net one via
    /// (ryueda 16.F: route_via_count).
    ManyVias(usize),
    /// Connection `n` (straight) drawn as one track stepping 0.4 mm down
    /// and back between a third and two thirds of its run, by right
    /// angles, under a rule of 45° corners for its net (ryueda 16.F:
    /// route_corner).
    RightAngle(usize),
    /// Connection `n` (straight) under a rule of at most 1 mm side by side
    /// within its row's pitch and a half, against every other net (ryueda
    /// 16.F: route_parallel).
    Parallel(usize),
    /// On four layers, connection `n` (on `in1`) under a via stub of at
    /// most 10 µm: its through vias leave the barrel below `in1` (ryueda
    /// 16.F: via_stub).
    ViaStub(usize),
    /// Connection `n`'s net (its block's `n<i>`, in every channel) in a
    /// class whose delay is at most 1 ps (ryueda 16.F: drc_delay).
    Delay(usize),
    /// Connection `n` (straight) and the next one's nets 2 mm apart over
    /// the surface at least, their pads 0.4 mm apart on part `n + 1`
    /// (ryueda 16.F: drc_creepage).
    Creepage(usize),
    /// Connection `n` (inner) and the next one's nets 5 mm apart through
    /// the board at least (ryueda 16.K: drc_layer_clearance).
    LayerClearance(usize),
    /// On one channel: the last part's pin 2 on no net, its pad bare
    /// (ryueda 16.F: pin_unconnected on the board).
    Unconnected,
    /// Part `n`'s pads test points (by `testpoint_pads`) under a least
    /// test point of 1 mm (ryueda 16.G: testpoint_style, its size).
    TpSmall(usize),
    /// Part `n`'s pads test points, 0.96 mm apart, under a spacing of 2 mm
    /// (ryueda 16.G: testpoint_style, its spacing).
    TpClose(usize),
    /// Part `n`'s pads test points under a distance to other parts'
    /// courtyards of a whole pitch, which no row leaves (ryueda 16.G:
    /// testpoint_style, to a part). The plan's `TpUnderPart`: a test
    /// point under another part needs parts that overlap, which is a
    /// fault of its own.
    TpNearPart(usize),
    /// Connection `n`'s net required to hold a test point, holding none
    /// (ryueda 16.G: testpoint_missing).
    TpMissing(usize),
    /// Parts `n` and `n + 1`'s pads test points, so connection `n`'s net
    /// holds two, under a most of one a net (ryueda 16.G:
    /// testpoint_extra).
    TpExtra(usize),
    /// Part `n` turned a further 90° in its row (ryueda 16.H:
    /// pcb_rotation_mixed).
    LintRotated(usize),
    /// Part `n` moved 50 µm along its row, off the placement grid (ryueda
    /// 16.H: pcb_off_grid).
    LintOffGrid(usize),
    /// Connection `n` (straight, in the first row) out, 1 mm off its row,
    /// along and back by right angles (ryueda 16.H: pcb_right_angle).
    LintRightAngle(usize),
    /// Part `n`'s designator shown 3 mm further off than [`ABOVE`] (ryueda
    /// 16.H: pcb_designator_far).
    LintDesignatorFar(usize),
    /// Connection `n` (straight, in the first row) 2.5 mm off its row and
    /// back by blunt corners: twice as long as straight, where `lint.json`
    /// allows 1.9 and the connections by vias take 1.8 (ryueda 16.H:
    /// pcb_detour).
    LintDetour(usize),
}

/// Where [`Fault::Neck`]'s slot crosses the board: half a pitch right of
/// the first column, between parts.
pub fn neck_x(s: &Spec) -> i64 {
    MARGIN + s.pitch.0 / 2
}

/// The generated parts' pads' width along a row (`generated::write`'s
/// footprint: 560 × 620 µm).
pub const PAD_W: i64 = 560 * UM;

/// Where a shown designator stands above its part (ryueda 16.B): 1.175 mm,
/// the first site DRC's fixes give. At 1.5 mm a 1 mm designator touches
/// the row above's courtyard on a 2.5 mm pitch.
pub const ABOVE: i64 = 1_175_000;

#[derive(Clone, Debug)]
pub struct Spec {
    pub channels: usize,
    pub parts: usize,
    pub cols: usize,
    pub pitch: (i64, i64),
    pub width: i64,
    /// Every n-th horizontal connection goes by the bottom; 0 for none.
    pub via_every: usize,
    pub via: (i64, i64),
    pub pieces: usize,
    pub fault: Option<Fault>,
    /// Copper layers: 2, or an even stackup of more, whose `in1` carries
    /// every third connection within a row (ryueda 7.A).
    pub layers: usize,
    /// Every n-th part on the bottom, its connections there too; 0 for
    /// none (ryueda 7.A).
    pub bottom_every: usize,
    /// The board's `rules.json`, when it has one (ryueda 7.B).
    pub rules: Option<Value>,
    /// Keepout files' bodies, written as `keepouts/k<i>.json` (ryueda 7.C).
    pub keepouts: Vec<Value>,
    /// Constraints added to part `n`'s placement (ryueda 7.C).
    pub constraints: Vec<(usize, Value)>,
    /// Drawing files' bodies, written as `drawings/d<i>.json` (ryueda 7.C).
    pub drawings: Vec<Value>,
    /// Pour files' bodies, written as `pours/p<i>.json` (ryueda 7.D).
    pub pours: Vec<Value>,
    /// Planes and pours on nets the chain's vias join to them (ryueda
    /// 7.E): `in2` and `in1` planes (needing four layers), a `bottom`
    /// plane and a `top` pour round the first row.
    pub planes: bool,
    /// Scoped rules at the preset's floors (ryueda 16.A), merged into
    /// `rules`: inert, so a clean board stays clean, while every lookup
    /// goes through scoped resolution and a pair through the matrix.
    pub scoped: bool,
    /// 64 scoped rules (ryueda 16.A's bar): 16 by part, 16 by layer and
    /// kind, 16 on planes or pours (ryueda 16.C: plane clearance and
    /// stated spokes) and 16 pair rules by kind, each at or over the
    /// preset's floors and under the board's gaps, so it stays clean.
    pub scoped_many: bool,
    /// Every part shows its designator [`ABOVE`] itself, reading at
    /// 0° (ryueda 16.B); otherwise the generated footprint shows none.
    pub designators: bool,
    /// Every via's `unused` (`remove`, `remove_keep_ends`), when set
    /// (ryueda 25.A): a board that leaves unused copper out.
    pub unused: Option<&'static str>,
}

impl Spec {
    /// The bars' board: 1,000 parts (2,000 pads), 2,000 tracks.
    pub fn bar() -> Spec {
        Spec {
            channels: 10,
            parts: 100,
            cols: 25,
            pitch: (5 * MM, 3 * MM),
            width: 250 * UM,
            via_every: 0,
            via: (300 * UM, 600 * UM),
            pieces: 2,
            fault: None,
            layers: 2,
            bottom_every: 0,
            rules: None,
            keepouts: Vec::new(),
            pours: Vec::new(),
            planes: false,
            constraints: Vec::new(),
            drawings: Vec::new(),
            scoped: false,
            scoped_many: false,
            designators: false,
            unused: None,
        }
    }

    /// Design 924's bars' board (ryueda 7.E): 5,000 parts (10,000 pads;
    /// the generated parts have two), 20,000 track segments, 4 layers,
    /// planes on `in1` and `in2`, a `bottom` plane and a `top` pour.
    pub fn scale() -> Spec {
        Spec {
            channels: 50,
            parts: 100,
            cols: 50,
            pieces: 4,
            layers: 4,
            via_every: 4,
            planes: true,
            ..Spec::bar()
        }
    }

    /// [`Spec::scale`] with every via keeping only its span's ends and
    /// the layers its net meets it on (ryueda 25.A, #2055).
    pub fn scale_flashing() -> Spec {
        Spec {
            unused: Some("remove_keep_ends"),
            ..Spec::scale()
        }
    }

    /// Part `n`'s occurrence (`c<k>/r<i>`).
    pub fn occurrence(&self, n: usize) -> String {
        format!("c{}/r{}", n / self.parts, n % self.parts)
    }

    /// Whether part `n` sits at the left of its row.
    pub fn leftmost(&self, n: usize) -> bool {
        let (row, col) = (n / self.cols, n % self.cols);
        if row % 2 == 0 {
            col == 0
        } else {
            col == self.cols - 1
        }
    }

    pub fn count(&self) -> usize {
        self.channels * self.parts
    }

    fn rows(&self) -> usize {
        self.count().div_ceil(self.cols)
    }

    /// Part `n`'s place and rotation.
    fn place(&self, n: usize) -> ((i64, i64), i64) {
        let (row, col) = (n / self.cols, n % self.cols);
        let c = if row % 2 == 0 {
            col
        } else {
            self.cols - 1 - col
        };
        let mut at = (
            MARGIN + c as i64 * self.pitch.0,
            MARGIN + row as i64 * self.pitch.1,
        );
        if self.fault == Some(Fault::Overlap(n)) {
            at.1 += self.pitch.1 - MM + 100 * UM;
        }
        let rot = if row % 2 == 0 { 0 } else { 180_000 };
        (at, rot)
    }

    /// Part `n`'s placement file: a bottom part is mirrored, and turned a
    /// further half turn so its pads stay where the top part's were.
    fn placement(&self, n: usize) -> Value {
        let (mut at, mut rot) = self.place(n);
        // ryueda 16.H: the part alone, its routes left as they were.
        if self.fault == Some(Fault::LintRotated(n)) {
            rot = (rot + 90_000) % 360_000;
        }
        if self.fault == Some(Fault::LintOffGrid(n)) {
            at.0 += 50 * UM;
        }
        let mut v = if self.bottom(n) || self.fault == Some(Fault::Flip(n)) {
            json!({"at": [at.0, at.1], "rotation_mdeg": (rot + 180_000) % 360_000, "side": "bottom"})
        } else {
            json!({"at": [at.0, at.1], "rotation_mdeg": rot})
        };
        let mine: Vec<&Value> = self
            .constraints
            .iter()
            .filter(|(k, _)| *k == n)
            .map(|(_, c)| c)
            .collect();
        if !mine.is_empty() {
            v["constraints"] = json!(mine);
        }
        // ryueda 16.B: designators shown where asked. A field's rotation
        // reads at `theta` from its side (see shapes::reading).
        let reading = |theta: i64| {
            let part = v["rotation_mdeg"].as_i64().unwrap_or(0);
            let bottom = v["side"] == "bottom";
            (if bottom { theta + part } else { theta - part }).rem_euclid(360_000)
        };
        let field = match self.fault {
            Some(Fault::RefOnPad(f)) if f == n => {
                Some(json!({"at": [-PAD, 0], "rotation_mdeg": reading(0)}))
            }
            Some(Fault::RefTurned(f)) if f == n => {
                Some(json!({"at": [0, ABOVE], "rotation_mdeg": reading(180_000)}))
            }
            Some(Fault::LintDesignatorFar(f)) if f == n => {
                Some(json!({"at": [0, ABOVE + 3 * MM], "rotation_mdeg": reading(0)}))
            }
            _ if self.designators => Some(json!({"at": [0, ABOVE], "rotation_mdeg": reading(0)})),
            _ => None,
        };
        if let Some(r) = field {
            v["fields"] = json!({"reference": r});
        }
        v
    }

    /// Part `n`'s pad (1 or 2) centre.
    fn pad(&self, n: usize, pad: u8) -> (i64, i64) {
        let ((x, y), rot) = self.place(n);
        let sign = if (pad == 2) == (rot == 0) { 1 } else { -1 };
        (x + sign * PAD, y)
    }

    /// Whether connection `n` runs straight along its row on the top
    /// layer: no vias, no inner layer, both parts on the top (ryueda 16.D's
    /// faults are drawn on these).
    pub fn straight(&self, n: usize) -> bool {
        n + 1 < self.count()
            && self.same_row(n)
            && !self.by_vias(n)
            && !self.inner(n)
            && !self.bottom(n)
            && !self.bottom(n + 1)
    }

    fn same_row(&self, n: usize) -> bool {
        n / self.cols == (n + 1) / self.cols
    }

    /// Whether connection `n` (part n to part n + 1) goes by the bottom.
    pub fn by_vias(&self, n: usize) -> bool {
        self.via_every > 0 && self.same_row(n) && n.is_multiple_of(self.via_every)
    }

    /// Whether part `n` sits on the bottom: every `bottom_every`-th, where
    /// both its connections run within a row on the outer layers.
    pub fn bottom(&self, n: usize) -> bool {
        self.bottom_every > 0
            && n % self.bottom_every == self.bottom_every - 1
            && n > 0
            && n + 1 < self.count()
            && [n - 1, n]
                .iter()
                .all(|&c| self.same_row(c) && !self.by_vias(c))
    }

    fn plain_inner(&self, n: usize) -> bool {
        self.layers > 2 && self.same_row(n) && !self.by_vias(n) && n % 3 == 1
    }

    /// Whether connection `n` runs on `in1`, through a via at each end.
    pub fn inner(&self, n: usize) -> bool {
        self.plain_inner(n) && !self.bottom(n) && !self.bottom(n + 1)
    }

    /// The board's size.
    fn size(&self) -> (i64, i64) {
        (
            2 * MARGIN + (self.cols as i64 - 1) * self.pitch.0,
            2 * MARGIN + (self.rows() as i64 - 1) * self.pitch.1,
        )
    }
}

fn put(dir: &Path, rel: &str, kind: &str, mut v: Value) {
    v["format"] = json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = json!(kind);
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, ryueda::canonical::to_string(&v)).unwrap();
}

/// The board's rules: `rules`, with [`Spec::scoped`]'s merged in.
fn rules_of(
    s: &Spec,
    label: &dyn Fn(usize) -> String,
    net: &dyn Fn(usize) -> String,
) -> Option<Value> {
    // ryueda 16.F's routing faults state their rules, on their net.
    let on = |n: usize, set: Value| {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        r["scoped"]["f16f"] = json!({"priority": 90, "scope": {"net": net(n)}, "set": set});
        Some(r)
    };
    match s.fault {
        Some(Fault::OffLayer(n)) => return on(n, json!({"layers_allowed": ["top"]})),
        Some(Fault::OddVia(n)) => {
            return on(
                n,
                json!({"via_styles": [{"id": "small", "drill_nm": 200_000, "diameter_nm": 450_000}]}),
            );
        }
        Some(Fault::ManyVias(n)) => return on(n, json!({"vias_max": 1})),
        Some(Fault::RightAngle(n)) => return on(n, json!({"corners": {"style": "45"}})),
        Some(Fault::Parallel(n)) => {
            return on(
                n,
                json!({"parallel": [{"gap_nm": s.pitch.1 * 3 / 2, "length_max_nm": MM}]}),
            );
        }
        Some(Fault::ViaStub(n)) => return on(n, json!({"via_stub_max_nm": 10 * UM})),
        Some(Fault::Delay(_)) => {
            let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
            r["classes"]["slow"] = json!({"length": {"delay_max_ps": 1}});
            return Some(r);
        }
        Some(Fault::LayerClearance(n)) => {
            let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
            r["scoped"]["f16k"] = json!({"priority": 90, "scope": {"net": net(n)},
                "scope2": {"net": net(n + 1)}, "set": {"layer_clearance_nm": 5 * MM}});
            return Some(r);
        }
        Some(Fault::Creepage(n)) => {
            let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
            r["scoped"]["f16f"] = json!({"priority": 90, "scope": {"net": net(n)},
                "scope2": {"net": net(n + 1)}, "set": {"creepage_nm": 2 * MM}});
            return Some(r);
        }
        _ => {}
    }
    // ryueda 16.G's test point faults state their rules.
    let tp = |parts: &[usize], set: Value| {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        let pads: Vec<Value> = parts.iter().map(|&n| json!({"part": label(n)})).collect();
        r["defaults"]["testpoint_pads"] = if pads.len() == 1 {
            pads[0].clone()
        } else {
            json!({"any": pads})
        };
        for (k, v) in set.as_object().unwrap() {
            r["defaults"][k] = v.clone();
        }
        Some(r)
    };
    match s.fault {
        Some(Fault::TpSmall(n)) => return tp(&[n], json!({"testpoint": {"size_min_nm": MM}})),
        Some(Fault::TpClose(n)) => {
            return tp(&[n], json!({"testpoint": {"spacing_min_nm": 2 * MM}}));
        }
        Some(Fault::TpNearPart(n)) => {
            return tp(
                &[n],
                json!({"testpoint": {"to_part_min_nm": s.pitch.0.max(s.pitch.1)}}),
            );
        }
        Some(Fault::TpMissing(n)) => {
            let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
            r["scoped"]["f16g"] = json!({"priority": 90, "scope": {"net": net(n)},
                "set": {"testpoint_required": "one"}});
            return Some(r);
        }
        Some(Fault::TpExtra(n)) => return tp(&[n, n + 1], json!({"testpoint_max": 1})),
        _ => {}
    }
    // ryueda 16.E's placement faults state their rules.
    let placed = match s.fault {
        Some(Fault::SpacingTooClose) => Some((
            "defaults",
            json!({"component_spacing":
            {"side_nm": 5 * MM, "end_nm": 5 * MM, "side_end_nm": 5 * MM}}),
        )),
        Some(Fault::TurnedWrong(n)) => Some((
            "scoped",
            json!({"turned": {"priority": 90,
            "scope": {"part": label(n)}, "set": {"orientations": [90_000]}}}),
        )),
        Some(Fault::WrongSide(n)) => Some((
            "scoped",
            json!({"side": {"priority": 90,
            "scope": {"part": label(n)}, "set": {"sides": ["bottom"]}}}),
        )),
        _ => None,
    };
    if let Some((at, v)) = placed {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        for (k, x) in v.as_object().unwrap() {
            r[at][k] = x.clone();
        }
        return Some(r);
    }
    if s.scoped_many {
        let p = ryueda::board::preset::JLC_2L;
        let floor = p.clearance_nm;
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        // ryueda 16.F: inert routing keys within the 64 (a via count no
        // net reaches, any corner, the outer layers, a creepage under
        // the pads' gap), so their lookups take the scoped path too.
        // ryueda 16.E: 16 part classes, a component spacing matrix, and
        // within the 64 rules part-class scopes, under_parts and region
        // scopes over the 8 rooms (Spec::bar()'s parts are 5 by 3 mm
        // apart, so 0.1 mm spacing finds nothing).
        r["defaults"]["component_spacing"] =
            json!({"side_nm": 100 * UM, "end_nm": 100 * UM, "side_end_nm": 100 * UM});
        for k in 0..16i64 {
            let c = floor + k * UM;
            r["part_classes"][format!("cls{k}")] = json!({"part": format!("R{}", k + 1)});
            r["scoped"][format!("part{k}")] = if k % 2 == 0 {
                json!({"priority": k, "scope": {"part_class": format!("cls{k}")},
                    "set": {"clearance_nm": c, "vias_max": 1000}})
            } else {
                // ryueda 16.G: a test point style and requirement too,
                // inert: the bar's board has no test points, and none is
                // required.
                json!({"priority": k, "scope": {"part": format!("R{}", k + 1)},
                    "set": {"clearance_nm": c, "under_parts": "warn",
                        "testpoint": {"size_min_nm": UM, "grid_nm": UM},
                        "testpoint_required": "none"}})
            };
            let layer = if k < 8 {
                json!({"all": [{"layer": ["top"]}, {"kind": "track"}]})
            } else {
                json!({"all": [{"region": format!("room{}", k - 8)}, {"kind": "track"}]})
            };
            r["scoped"][format!("layer{k}")] = json!({"priority": 16 + k,
                "scope": layer,
                "set": {"track_width_nm": p.track_width_min_nm + k * UM,
                    "corners": {"style": "any"}, "layers_allowed": ["top", "bottom"]}});
            // ryueda 16.C: 16 on planes and pours, with its plane keys, so
            // the fill and DRC take the by-subject path.
            let scope = if k % 2 == 0 {
                json!({"kind": "plane"})
            } else {
                // A channel the board has, or the rule would be dead (#2837).
                let own = k as usize % s.channels;
                json!({"all": [{"kind": "pour"}, {"net": format!("c{own}/n*")}]})
            };
            r["scoped"][format!("plane{k}")] = json!({"priority": 32 + k, "scope": scope,
                "set": {"plane_clearance_nm": c, "connect": {"spokes": 4, "angle": 45}}});
            r["scoped"][format!("pair{k}")] = json!({"priority": 48 + k,
                "scope": {"kind": "via"}, "scope2": {"kind": "smd_pad"},
                "set": {"clearance_by": {"smd_pad/via": c}, "creepage_nm": c}});
        }
        return Some(r);
    }
    // ryueda 16.C's plane faults state their rules.
    let fault_rules = match s.fault {
        Some(Fault::Neck) => Some(json!({"neck": {"priority": 90,
            "scope": {"all": [{"kind": "plane"}, {"layer": ["in1"]}]},
            "set": {"plane_neck_min_nm": 500_000}}})),
        _ => None,
    };
    if s.fault == Some(Fault::LayerPair) {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        r["defaults"]["layer_pairs"] = json!([["top", "in1"]]);
        return Some(r);
    }
    if s.fault == Some(Fault::Starved) {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        r["defaults"]["connect"] = json!({"spokes": 4});
        return Some(r);
    }
    if let Some(scoped) = fault_rules {
        let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
        r["scoped"] = scoped;
        return Some(r);
    }
    if !s.scoped {
        return s.rules.clone();
    }
    let p = ryueda::board::preset::JLC_2L;
    let floor = p.clearance_nm;
    let mut r = s.rules.clone().unwrap_or_else(|| json!({}));
    r["scoped"] = json!({
        "parts": {"priority": 1, "scope": {"part": "R*"}, "set": {"clearance_nm": floor}},
        "tracks": {"priority": 2, "scope": {"all": [{"kind": "track"}, {"layer": ["top", "bottom"]}]},
                   "set": {"clearance_nm": floor, "track_width_nm": p.track_width_min_nm}},
        "vias": {"priority": 3, "scope": {"kind": "via"}, "scope2": {"kind": "smd_pad"},
                 "set": {"clearance_by": {"smd_pad/via": floor}}}
    });
    Some(r)
}

/// `a` to `b` in `k` collinear pieces.
fn split(a: (i64, i64), b: (i64, i64), k: usize) -> Vec<((i64, i64), (i64, i64))> {
    let k = k.max(1) as i64;
    let at = |j: i64| (a.0 + (b.0 - a.0) * j / k, a.1 + (b.1 - a.1) * j / k);
    (0..k).map(|j| (at(j), at(j + 1))).collect()
}

/// Writes the design and its board `main` in `dir`; the occurrences in
/// chain order are `c<k>/r<i>`.
pub fn write(dir: &Path, s: &Spec) {
    generated::write(dir, s.channels, s.parts);
    if s.fault == Some(Fault::Sliver) {
        let pad = |n: &str, x: i64| {
            json!({"number": n, "kind": "smd", "shape": {"type": "rect"}, "at": [x, 0], "size": [560_000, 620_000],
                   "layers": ["copper.top", "mask.top", "paste.top"]})
        };
        put(
            dir,
            "library/footprints/r_0402.json",
            "ryueda.footprint",
            json!({"name": "R_0402", "mount": "smd",
                   "pads": {"p1": pad("1", -480_000), "p2": pad("2", 480_000)},
                   "graphics": {"g1": {"layer": "courtyard.top", "type": "rect", "start": [-1_000_000, 500_000],
                                       "end": [1_000_000, -500_000], "width_nm": 50_000},
                                "finger": {"layer": "copper.top", "type": "line", "start": [-480_000, 330_000],
                                           "end": [-480_000, 440_000], "width_nm": 80_000}}}),
        );
    }
    if matches!(s.fault, Some(Fault::FarCap(_))) {
        // Every part a capacitor, by its prefix.
        let path = dir.join("library/components/r.json");
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["prefix"], "R", "{v}");
        v["prefix"] = json!("C");
        let kind = v["kind"].as_str().unwrap().to_owned();
        let body: serde_json::Map<String, Value> = v
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| *k != "kind" && *k != "format")
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        put(dir, "library/components/r.json", &kind, Value::Object(body));
    }
    // ryueda 16.E: the footprint and library component patched.
    let patch = |rel: &str, f: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let path = dir.join(rel);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let kind = v["kind"].as_str().unwrap().to_owned();
        let mut body: serde_json::Map<String, Value> = v
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| *k != "kind" && *k != "format")
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        f(&mut body);
        put(dir, rel, &kind, Value::Object(body));
    };
    match s.fault {
        Some(Fault::UnderPart) => patch("library/footprints/r_0402.json", &|b| {
            b["graphics"]["finger"] = json!({"layer": "courtyard.top", "type": "rect",
                "start": [1_950_000, 600_000], "end": [2_050_000, 2_900_000], "width_nm": 50_000});
        }),
        Some(Fault::OpenJumperBridged) => {
            patch("library/footprints/r_0402.json", &|b| {
                b["graphics"]["bridge"] = json!({"layer": "copper.top", "type": "line",
                    "start": [-480_000, 0], "end": [480_000, 0], "width_nm": 200_000});
            });
            patch("library/components/r.json", &|b| {
                b.insert("category".into(), json!("jumper"));
                b.insert(
                    "jumper".into(),
                    json!({"kind": "solder", "default": "open"}),
                );
            });
        }
        Some(Fault::LegsKeepout(_)) => patch("library/footprints/r_0402.json", &|b| {
            b.insert("height_nm".into(), json!(500_000));
        }),
        // Connection n's net is part n's pin 2's: `n<i + 1>` of its block.
        Some(Fault::Delay(n)) => {
            let i = n % s.parts + 1;
            assert!(i < s.parts, "connection {n} joins two channels");
            patch(&format!("blocks/ch/nets/n{i}.json"), &|b| {
                b.insert("class".into(), json!("slow"));
            });
            put(
                dir,
                "classes/slow.json",
                "ryueda.class",
                json!({"name": "SLOW"}),
            );
        }
        Some(Fault::Unconnected) => {
            assert_eq!(s.channels, 1, "Unconnected is drawn on one channel");
            let last = s.parts - 1;
            patch(&format!("blocks/ch/components/r{last}.json"), &|b| {
                b["pins"].as_object_mut().unwrap().remove("2");
            });
        }
        _ => {}
    }
    let p = ryueda::project::Project::load(dir).unwrap();
    let design = ryueda::id::Id::parse("d", "design").unwrap();
    let (_, occs) = ryueda::board::occ::occurrences(&p, &design).unwrap();
    let nets: BTreeMap<String, BTreeMap<String, String>> = occs
        .iter()
        .map(|o| (o.reference.clone(), o.nets.clone()))
        .collect();
    let occ = |n: usize| format!("c{}/r{}", n / s.parts, n % s.parts);
    let (w, h) = s.size();
    let mut board = json!({
        "name": "Generated", "design": "d", "preset": "jlc-2l",
        "outline": {"start": [0, 0], "edges": [
            {"type": "line", "to": [w, 0]}, {"type": "line", "to": [w, h]},
            {"type": "line", "to": [0, h]}, {"type": "line", "to": [0, 0]}]},
    });
    if s.layers > 2 {
        let st = ryueda::board::stackup::even(&ryueda::board::preset::JLC_2L, s.layers).unwrap();
        board["stackup"] = serde_json::to_value(st).unwrap();
    }
    put(dir, "boards/main/board.json", "ryueda.board", board);
    for (i, k) in s.keepouts.iter().enumerate() {
        put(
            dir,
            &format!("boards/main/keepouts/k{i}.json"),
            "ryueda.keepout",
            k.clone(),
        );
    }
    for (i, p) in s.pours.iter().enumerate() {
        put(
            dir,
            &format!("boards/main/pours/p{i}.json"),
            "ryueda.pour",
            p.clone(),
        );
    }
    for (i, d) in s.drawings.iter().enumerate() {
        put(
            dir,
            &format!("boards/main/drawings/d{i}.json"),
            "ryueda.board-drawing",
            d.clone(),
        );
    }
    let label = |n: usize| {
        occs.iter()
            .find(|o| o.reference == occ(n))
            .map(|o| o.label().to_owned())
            .unwrap()
    };
    let net_of = |n: usize| nets[&occ(n)]["2"].clone();
    if let Some(r) = rules_of(s, &label, &net_of) {
        put(dir, "boards/main/rules.json", "ryueda.board-rules", r);
    }
    // ryueda 16.E: rooms and a height keepout.
    let square = |(x, y): (i64, i64), hw: i64, hh: i64| {
        json!({"start": [x - hw, y - hh], "edges": [
            {"type": "line", "to": [x + hw, y - hh]}, {"type": "line", "to": [x + hw, y + hh]},
            {"type": "line", "to": [x - hw, y + hh]}, {"type": "line", "to": [x - hw, y - hh]}]})
    };
    if s.scoped_many {
        for k in 0..8 {
            let n = k * 12;
            put(
                dir,
                &format!("boards/main/rooms/room{k}.json"),
                ryueda::board::file::ROOM_KIND,
                json!({"contour": square(s.place(n).0, 2200 * UM, 1300 * UM),
                       "parts": {"part": label(n)}}),
            );
        }
    }
    match s.fault {
        Some(Fault::OutOfRoom(n)) => put(
            dir,
            "boards/main/rooms/away.json",
            ryueda::board::file::ROOM_KIND,
            json!({"contour": square((MM, MM), 400 * UM, 400 * UM), "parts": {"part": label(n)}}),
        ),
        Some(Fault::IntoStrictRoom(n)) => put(
            dir,
            "boards/main/rooms/strict.json",
            ryueda::board::file::ROOM_KIND,
            json!({"contour": square(s.place(n).0, 2 * MM, MM), "parts": {"part": "U*"}, "strict": true}),
        ),
        Some(Fault::LegsKeepout(n)) => put(
            dir,
            "boards/main/keepouts/legs.json",
            "ryueda.keepout",
            json!({"contour": square(s.place(n).0, 1500 * UM, 800 * UM), "layers": ["top"],
                   "keeps": [], "max_height_nm": 300_000, "side": "top"}),
        ),
        _ => {}
    }
    for n in 0..s.count() {
        put(
            dir,
            &format!("boards/main/placements/{}.json", occ(n).replace('/', ".")),
            "ryueda.placement",
            s.placement(n),
        );
    }
    let preset = ryueda::board::preset::JLC_2L;
    let track = |id: String, net: &str, layer: &str, a: (i64, i64), b: (i64, i64)| {
        let nudged = matches!(s.fault, Some(Fault::Nudge(f)) if id.starts_with(&format!("t{f}_")))
            && layer == "top";
        let (a, b) = if nudged {
            ((a.0, a.1 - 1), (b.0, b.1 - 1))
        } else {
            (a, b)
        };
        // Over the pads' narrower side (560 µm), under the 620 µm face it
        // leaves by, so it spills over no corner (smd_entry's).
        let width = match s.fault {
            Some(Fault::NeckDown(f)) if id.starts_with(&format!("t{f}_")) => 600 * UM,
            // At the least width, so its bend 180 µm off the pad clears the
            // pad's mask opening by the preset's 90 µm.
            Some(Fault::CornerBend(f)) if id.starts_with(&format!("t{f}_")) => {
                preset.track_width_min_nm
            }
            _ => s.width,
        };
        put(
            dir,
            &format!("boards/main/tracks/{id}.json"),
            "ryueda.track",
            json!({"net": net, "layer": layer, "width_nm": width, "points": [[a.0, a.1], [b.0, b.1]]}),
        );
    };
    for n in 0..s.count() - 1 {
        let net = nets[&occ(n)]["2"].clone();
        let a = s.pad(n, 2);
        let b = if s.fault == Some(Fault::Short(n)) {
            s.pad(n + 1, 2)
        } else {
            s.pad(n + 1, 1)
        };
        let side = |p: usize| if s.bottom(p) { "bottom" } else { "top" };
        let (sa, sb) = (side(n), side(n + 1));
        let mut legs = vec![(sa, a, b)];
        if sa != sb {
            // A top part to a bottom one: down a via half way.
            let m = ((a.0 + b.0) / 2, a.1);
            legs = vec![(sa, a, m), (sb, m, b)];
            put(
                dir,
                &format!("boards/main/vias/v{n}_m.json"),
                "ryueda.via",
                json!({"net": net, "at": [m.0, m.1], "drill_nm": s.via.0, "diameter_nm": s.via.1}),
            );
        } else if s.by_vias(n) || s.inner(n) {
            let dir_x = if b.0 > a.0 { 1 } else { -1 };
            let va = match s.fault {
                // Its legs follow it, so its net stays whole.
                Some(Fault::ViaAtPad(f)) if f == n => {
                    (a.0 + dir_x * (PAD_W / 2 + 60 * UM + s.via.1 / 2), a.1)
                }
                Some(Fault::ViaInPad(f)) if f == n => a,
                _ => (a.0 + dir_x * VIA_OFFSET, a.1),
            };
            let vb = (s.pad(n + 1, 1).0 - dir_x * VIA_OFFSET, a.1);
            // FarCap: the first via gone, its legs to the second.
            let far = s.fault == Some(Fault::FarCap(n));
            let va = if far { vb } else { va };
            let blind =
                matches!(s.fault, Some(Fault::InnerBlind(f) | Fault::InnerMove(f)) if f == n);
            let middle = if s.fault == Some(Fault::InnerMove(n)) {
                "in2"
            } else if s.inner(n) {
                "in1"
            } else {
                "bottom"
            };
            legs = vec![("top", a, va), (middle, va, vb), ("top", vb, b)];
            for (k, at) in [("a", va), ("b", vb)] {
                if far && k == "a" {
                    continue;
                }
                let (mut drill, mut dia) = s.via;
                if k == "a" && s.fault == Some(Fault::ShrunkVia(n)) {
                    let ring = preset.via_annular_ring_min_nm;
                    drill = drill.max(preset.via_diameter_min_nm - 2 * ring + 2);
                    dia = drill + 2 * ring - 2;
                }
                let mut via =
                    json!({"net": net, "at": [at.0, at.1], "drill_nm": drill, "diameter_nm": dia});
                if (k == "a" && s.fault == Some(Fault::ViaToIn1(n))) || blind {
                    via["to"] = json!("in1");
                }
                if k == "a" && s.fault == Some(Fault::HoleGap(n)) {
                    via["diameter_nm"] = json!(400 * UM);
                    // Another net's stub on in1, its edge 320 µm from the
                    // via's centre: 120 µm from the 200 µm ring, 170 µm
                    // from the 150 µm wall.
                    let other = nets[&occ(n + 1)]["2"].clone();
                    let y = at.1 + 320 * UM + s.width / 2;
                    track(
                        format!("stub{n}"),
                        &other,
                        "in1",
                        (at.0 - 500 * UM, y),
                        (at.0 + 500 * UM, y),
                    );
                }
                put(
                    dir,
                    &format!("boards/main/vias/v{n}_{k}.json"),
                    "ryueda.via",
                    via,
                );
            }
        }
        // ryueda 16.D's faults on a straight connection.
        let dx = if b.0 > a.0 { 1 } else { -1 };
        let along = |d: i64, up: i64| (a.0 + dx * d, a.1 + up);
        let span = (b.0 - a.0).abs();
        match s.fault {
            Some(Fault::Antenna(f)) if f == n => {
                let m = along(span / 2, 0);
                legs.push(("top", m, (m.0, m.1 + MM)));
            }
            Some(Fault::AcuteJoin(f)) if f == n => {
                let (m, q) = (along(span / 3, 0), along(2 * span / 3, 0));
                // tan 30° = 577/1000: each side leaves at 30°.
                let half = (q.0 - m.0).abs() / 2;
                let p = ((m.0 + q.0) / 2, a.1 - half * 577 / 1000);
                legs = vec![
                    ("top", a, m),
                    ("top", m, q),
                    ("top", q, b),
                    ("top", m, p),
                    ("top", p, q),
                ];
            }
            Some(Fault::CornerBend(f)) if f == n => {
                // 180 µm past the pad's edge (280 µm from its centre),
                // under the 0.2 mm default, then shallow bends down, along
                // and back.
                let c = along(PAD_W / 2 + 180 * UM, 0);
                let d = (c.0 + dx * MM, c.1 - 200 * UM);
                let e = along(span / 2, -200 * UM);
                let g = (e.0 + dx * MM, a.1);
                legs = vec![
                    ("top", a, c),
                    ("top", c, d),
                    ("top", d, e),
                    ("top", e, g),
                    ("top", g, b),
                ];
            }
            Some(Fault::RightAngle(f)) if f == n => {
                let (m, q) = (along(span / 3, 0), along(2 * span / 3, 0));
                let down = 400 * UM;
                put(
                    dir,
                    &format!("boards/main/tracks/t{n}_steps.json"),
                    "ryueda.track",
                    json!({"net": net, "layer": "top", "width_nm": s.width, "points": [
                        [a.0, a.1], [m.0, m.1], [m.0, m.1 - down],
                        [q.0, q.1 - down], [q.0, q.1], [b.0, b.1]]}),
                );
                legs.clear();
            }
            Some(Fault::LintRightAngle(f) | Fault::LintDetour(f)) if f == n => {
                let detour = s.fault == Some(Fault::LintDetour(n));
                // Off the row's outer side, where nothing runs.
                let (up, lean) = if detour {
                    (-2_500 * UM, 400 * UM)
                } else {
                    (-MM, 0)
                };
                let out = 800 * UM;
                let points = [
                    along(0, 0),
                    along(out, 0),
                    along(out + lean, up),
                    along(span - out - lean, up),
                    along(span - out, 0),
                    along(span, 0),
                ];
                legs = points.windows(2).map(|w| ("top", w[0], w[1])).collect();
                if detour {
                    put(
                        dir,
                        "boards/main/lint.json",
                        ryueda::board::lint::KIND,
                        json!({"params": {"pcb_detour": {"ratio_max": 1900}}}),
                    );
                }
            }
            Some(Fault::CornerEntry(f)) if f == n => {
                // Out through the pad's corner (280 µm by 310 µm from its
                // centre), along, and back at 45°.
                let g = along(PAD_W, -620 * UM);
                let h = along(PAD_W + 840 * UM, -620 * UM);
                let i = along(PAD_W + 840 * UM + 620 * UM, 0);
                legs = vec![("top", a, g), ("top", g, h), ("top", h, i), ("top", i, b)];
            }
            _ => {}
        }
        // A via on its pad's centre (ViaInPad) meets the pad without a
        // leg: a track of one point isn't a track.
        legs.retain(|(_, x, y)| x != y);
        let mut j = 0;
        for (layer, x, y) in legs {
            for (p, q) in split(x, y, s.pieces) {
                track(format!("t{n}_{j}"), &net, layer, p, q);
                j += 1;
            }
        }
    }
    if let Some(Fault::SplitRef(n)) = s.fault {
        // The connection's own net, tied by its first via inside it.
        let net4 = nets[&occ(n)]["2"].clone();
        let a = s.pad(n, 2);
        let b = s.pad(n + 1, 1);
        let dir_x = if b.0 > a.0 { 1 } else { -1 };
        let (va, vb) = (a.0 + dir_x * VIA_OFFSET, b.0 - dir_x * VIA_OFFSET);
        let x = va + (vb - va) / 3;
        let y = a.1;
        let (y0, y1) = (y - s.pitch.1 / 2, y + s.pitch.1 / 2);
        let (x0, x1) = if dir_x > 0 { (0, x) } else { (x, s.size().0) };
        put(
            dir,
            "boards/main/pours/split.json",
            "ryueda.pour",
            json!({"net": net4, "layer": "in2", "priority": 2,
                "contour": {"start": [x0, y0], "edges": [
                    {"type": "line", "to": [x1, y0]}, {"type": "line", "to": [x1, y1]},
                    {"type": "line", "to": [x0, y1]}, {"type": "line", "to": [x0, y0]}]}}),
        );
    }
    if s.fault == Some(Fault::Neck) {
        let (_, h) = s.size();
        let x = neck_x(s);
        // Between the first two rows, clear of every row's copper.
        let ym = MARGIN + s.pitch.1 / 2;
        for (i, (y0, y1)) in [(-MM, ym - 150 * UM), (ym + 150 * UM, h + MM)]
            .into_iter()
            .enumerate()
        {
            put(
                dir,
                &format!("boards/main/keepouts/neck{i}.json"),
                "ryueda.keepout",
                json!({"layers": ["in1"], "keeps": ["pours"],
                    "contour": {"start": [x - 500 * UM, y0], "edges": [
                        {"type": "line", "to": [x + 500 * UM, y0]},
                        {"type": "line", "to": [x + 500 * UM, y1]},
                        {"type": "line", "to": [x - 500 * UM, y1]},
                        {"type": "line", "to": [x - 500 * UM, y0]}]}}),
            );
        }
    }
    if s.planes {
        // Connection 0 goes by through vias, 4 by `in1` and 8 by the
        // bottom (via_every 4); 1 is on the top.
        let net = |n: usize| nets[&occ(n)]["2"].clone();
        let (w, _) = s.size();
        let y = s.place(0).0.1;
        let (y0, y1) = (y - s.pitch.1 / 2, y + s.pitch.1 / 2);
        let row = json!({"start": [0, y0], "edges": [
            {"type": "line", "to": [w, y0]}, {"type": "line", "to": [w, y1]},
            {"type": "line", "to": [0, y1]}, {"type": "line", "to": [0, y0]}]});
        let mut pours = vec![
            json!({"net": net(0), "layer": "in2", "whole": true}),
            json!({"net": net(4), "layer": "in1", "whole": true}),
            json!({"net": net(8), "layer": "bottom", "whole": true}),
            json!({"net": net(1), "layer": "top", "contour": row, "priority": 1}),
        ];
        if s.layers <= 2 {
            pours.drain(..2);
        }
        for (i, p) in pours.into_iter().enumerate() {
            put(
                dir,
                &format!("boards/main/pours/plane{i}.json"),
                "ryueda.pour",
                p,
            );
        }
    }
    // ryueda 25.A: every via leaving its unused copper out, as asked.
    if let Some(unused) = s.unused {
        let vias = dir.join("boards/main/vias");
        if let Ok(rd) = std::fs::read_dir(&vias) {
            let mut paths: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
            paths.sort();
            for path in paths {
                let mut v: Value =
                    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                v["unused"] = json!(unused);
                let obj = v.as_object_mut().unwrap();
                obj.remove("format");
                obj.remove("kind");
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                put(dir, &rel, "ryueda.via", v);
            }
        }
    }
}

/// splitmix64.
pub fn next(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A seeded clean board's spec: 2 to 6 columns of 3 to 40 parts, tracks
/// at the minimum width up to 250 µm, some connections by vias.
pub fn seeded(seed: u64) -> Spec {
    let mut s = seed;
    let preset = ryueda::board::preset::JLC_2L;
    let cols = 3 + (next(&mut s) % 4) as usize;
    let parts = 2 * cols + (next(&mut s) % 10) as usize;
    let width = preset.track_width_min_nm
        + (next(&mut s) as i64).rem_euclid(250 * UM - preset.track_width_min_nm + 1);
    Spec {
        channels: 1 + (next(&mut s) % 2) as usize,
        parts,
        cols,
        pitch: (
            [5 * MM, 6 * MM][(next(&mut s) % 2) as usize],
            [2_500 * UM, 3 * MM][(next(&mut s) % 2) as usize],
        ),
        width,
        via_every: [2, 3, 4][(next(&mut s) % 3) as usize],
        via: (preset.default_via_drill_nm, preset.default_via_diameter_nm),
        pieces: 1 + (next(&mut s) % 2) as usize,
        fault: None,
        layers: 2,
        bottom_every: 0,
        rules: None,
        keepouts: Vec::new(),
        pours: Vec::new(),
        planes: false,
        constraints: Vec::new(),
        drawings: Vec::new(),
        scoped: false,
        scoped_many: false,
        designators: false,
        unused: None,
    }
}

/// [`seeded`] on 2, 4 or 6 copper layers, every third part on the bottom
/// or none (ryueda 7.A); its first draws are `seeded`'s.
pub fn seeded_multilayer(seed: u64) -> Spec {
    let mut s = seed ^ 0x6c61_7965_7273;
    Spec {
        layers: [2, 4, 6][(next(&mut s) % 3) as usize],
        bottom_every: [0, 3][(next(&mut s) % 2) as usize],
        ..seeded(seed)
    }
}

/// Every file under `dir` modified an hour ago: a session trusts a file's
/// stamp only once it is two seconds old, so a bar run just after
/// generating a board would read every file again on every request.
pub fn age(dir: &Path) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                f.set_modified(then).unwrap();
            }
        }
    }
}

/// Every file under `dir`, relative with `/` (ryueda 7.E's edit
/// sequences work on these, in memory).
pub fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                if e.file_name() != ".git" {
                    stack.push(path);
                }
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn put_in(files: &mut BTreeMap<String, Vec<u8>>, rel: &str, kind: &str, mut v: Value) {
    v["format"] = json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = json!(kind);
    files.insert(
        rel.to_owned(),
        ryueda::canonical::to_string(&v).into_bytes(),
    );
}

fn json_of(files: &BTreeMap<String, Vec<u8>>, rel: &str) -> Value {
    serde_json::from_slice(&files[rel]).unwrap()
}

/// The files of `folder` under `boards/main/`, by path.
fn under(files: &BTreeMap<String, Vec<u8>>, folder: &str) -> Vec<String> {
    let prefix = format!("boards/main/{folder}/");
    files
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .cloned()
        .collect()
}

/// Copper of no net and holes of ryueda 25.B on board `b`: a drawing on
/// copper `layer` near `(x, y)` (a line, a filled box or a text), or a
/// plated hole there with a ring, a tented ring or no ring; or one of
/// either taken away. IDs are few, so a drawing is often another's edit.
pub fn unnetted(
    files: &mut BTreeMap<String, Vec<u8>>,
    b: &str,
    (x, y): (i64, i64),
    layer: &str,
    r: &mut u64,
) {
    let (x, y) = (
        x + (next(r) % (2 * MM) as u64) as i64 - MM,
        y + (next(r) % (2 * MM) as u64) as i64 - MM,
    );
    let kind = next(r) % 6;
    let (dir, id) = if kind < 3 {
        ("drawings", "art")
    } else {
        ("holes", "bore")
    };
    let path = format!("boards/{b}/{dir}/{id}{}.json", next(r) % 3);
    if files.contains_key(&path) && next(r).is_multiple_of(3) {
        files.remove(&path);
        return;
    }
    let (kind_of, format, mut v) = match kind {
        0 => (
            "ryueda.board-drawing",
            1,
            json!({"type": "line", "start": [x, y],
            "end": [x + 2 * MM, y + MM], "width_nm": 200 * UM}),
        ),
        1 => (
            "ryueda.board-drawing",
            1,
            json!({"type": "rect", "start": [x, y],
            "end": [x + 2 * MM, y + MM], "fill": true, "width_nm": 0}),
        ),
        2 => (
            "ryueda.board-drawing",
            1,
            json!({"type": "text", "at": [x, y], "text": "HO",
            "size_nm": [MM, MM], "thickness_nm": 150 * UM}),
        ),
        3 => ("ryueda.hole", 3, json!({"pad_nm": 900 * UM})),
        4 => (
            "ryueda.hole",
            4,
            json!({"pad_nm": 900 * UM, "tented": true}),
        ),
        _ => ("ryueda.hole", 4, json!({})),
    };
    if kind < 3 {
        v["layer"] = json!(layer);
    } else {
        v["at"] = json!([x, y]);
        v["drill_nm"] = json!(500 * UM);
        v["plated"] = json!(true);
    }
    v["kind"] = json!(kind_of);
    v["format"] = json!(format);
    files.insert(path, ryueda::canonical::to_string(&v).into_bytes());
}

/// One seeded edit of a generated board's files (ryueda 7.E): `kind`
/// picks a track added (0), moved (1) or removed (2), a part moved (3) or
/// turned (4), a via added or removed (5), or a pour added or its least
/// width changed (6), or the design edited without the board (7): an
/// extra component on `n1`, added unplaced or removed again; or what a
/// shove writes (ryueda 8.B): a track's middle pushed 0.2 mm across, its
/// ends kept (8), or a via moved 0.3 mm with the tracks ending on it
/// following (9); or a via's or track's net changed to another the board's
/// copper names, its shape kept (10; ryueda 15.B). Kind 11, drawn only
/// when asked for by name, renames a net of the design (ryueda 18.B): a
/// design edit the board's files never see, whose findings name nets. Or
/// what reaches the kept islands and open nets (ryueda 21.C): a track of a
/// pour's net shifted whole by up to 2 mm, joining or leaving the pour's
/// islands (12), or a track cut short at its middle, opening its net
/// until an undo closes it (13). Or ryueda 16.E's (15, drawn only when
/// asked for by name): a part flipped to the other side where it is; a
/// room added round a part (for `R*`, strict or not), moved, or deleted;
/// or, where the parts are jumpers, a component's jumper state set or
/// cleared (a design edit). Or what board lint judges (ryueda 16.H; 16,
/// drawn only when asked for by name): a track's middle drawn as square
/// teeth 3 mm deep, or a designator shown 5 mm off its part. Or what a rule
/// may read besides copper and parts (ryueda 16.H; 17, drawn only when
/// asked for by name): a hole put on a track or a part, or taken away; a
/// stackup's core made thicker; the board's rules or its lint settings
/// changed; or a pour's, placement's, track's or the rules' file deleted by
/// hand. Or ryueda 25.B's copper of no net (18, likewise by name): a
/// drawing put on a copper layer over a track or a part, moved there or
/// deleted; or a plated hole added with a ring, a tented ring or none, or
/// deleted. Nothing to edit leaves the files as they are.
pub fn edit(files: &mut BTreeMap<String, Vec<u8>>, s: &Spec, kind: u64, r: &mut u64) {
    let pick = |v: &[String], r: &mut u64| -> Option<String> {
        (!v.is_empty()).then(|| v[(next(r) % v.len() as u64) as usize].clone())
    };
    let shift = |r: &mut u64, by: i64| (next(r) as i64).rem_euclid(2 * by + 1) - by;
    let tracks = under(files, "tracks");
    match kind {
        0 => {
            let Some(t) = pick(&tracks, r) else { return };
            let mut v = json_of(files, &t);
            let (dx, dy) = (shift(r, MM), shift(r, MM));
            for p in v["points"].as_array_mut().unwrap() {
                p[0] = json!(p[0].as_i64().unwrap() + dx);
                p[1] = json!(p[1].as_i64().unwrap() + dy);
            }
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            let id = format!("e{}", next(r) % 100_000);
            put_in(
                files,
                &format!("boards/main/tracks/{id}.json"),
                "ryueda.track",
                v,
            );
        }
        1 => {
            let Some(t) = pick(&tracks, r) else { return };
            let mut v = json_of(files, &t);
            let k = (next(r) % 2) as usize;
            let p = &mut v["points"][k];
            p[0] = json!(p[0].as_i64().unwrap() + shift(r, MM));
            p[1] = json!(p[1].as_i64().unwrap() + shift(r, MM));
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &t, "ryueda.track", v);
        }
        2 => {
            if let Some(t) = pick(&tracks, r) {
                files.remove(&t);
            }
        }
        3 | 4 => {
            let Some(pl) = pick(&under(files, "placements"), r) else {
                return;
            };
            let mut v = json_of(files, &pl);
            if kind == 3 {
                v["at"][0] = json!(v["at"][0].as_i64().unwrap() + shift(r, 2 * MM));
                v["at"][1] = json!(v["at"][1].as_i64().unwrap() + shift(r, 2 * MM));
            } else {
                v["rotation_mdeg"] =
                    json!((v["rotation_mdeg"].as_i64().unwrap_or(0) + 90_000) % 360_000);
            }
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &pl, "ryueda.placement", v);
        }
        5 => {
            let vias = under(files, "vias");
            if next(r).is_multiple_of(2)
                && let Some(v) = pick(&vias, r)
            {
                files.remove(&v);
                return;
            }
            let Some(t) = pick(&tracks, r) else { return };
            let tv = json_of(files, &t);
            let at = &tv["points"][0];
            let id = format!("e{}", next(r) % 100_000);
            put_in(
                files,
                &format!("boards/main/vias/{id}.json"),
                "ryueda.via",
                json!({"net": tv["net"], "at": [at[0], at[1]], "drill_nm": s.via.0, "diameter_nm": s.via.1}),
            );
        }
        8 => {
            let Some(t) = pick(&tracks, r) else { return };
            let mut v = json_of(files, &t);
            let Some(pts) = v["points"].as_array().cloned() else {
                return;
            };
            if pts.len() < 2 {
                return;
            }
            let at = |p: &Value| (p[0].as_i64().unwrap(), p[1].as_i64().unwrap());
            let (a, b) = (at(&pts[0]), at(&pts[1]));
            let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
            let l = (dx * dx + dy * dy).sqrt();
            if l < 1.0 {
                return;
            }
            let side = if next(r).is_multiple_of(2) { 1.0 } else { -1.0 };
            let (nx, ny) = (
                (-dy / l * 200_000.0 * side) as i64,
                (dx / l * 200_000.0 * side) as i64,
            );
            let third = |f: f64| (a.0 + (dx * f) as i64, a.1 + (dy * f) as i64);
            let (q1, q2) = (third(1.0 / 3.0), third(2.0 / 3.0));
            let mut out = vec![pts[0].clone()];
            out.push(json!([q1.0 + nx, q1.1 + ny]));
            out.push(json!([q2.0 + nx, q2.1 + ny]));
            out.extend(pts[1..].iter().cloned());
            v["points"] = json!(out);
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &t, "ryueda.track", v);
        }
        9 => {
            let Some(via) = pick(&under(files, "vias"), r) else {
                return;
            };
            let mut v = json_of(files, &via);
            let old = (v["at"][0].as_i64().unwrap(), v["at"][1].as_i64().unwrap());
            let new = (old.0 + 300_000, old.1);
            v["at"] = json!([new.0, new.1]);
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &via, "ryueda.via", v);
            for t in tracks {
                let mut tv = json_of(files, &t);
                let Some(pts) = tv["points"].as_array_mut() else {
                    continue;
                };
                let mut moved = false;
                for p in pts.iter_mut() {
                    if (p[0].as_i64(), p[1].as_i64()) == (Some(old.0), Some(old.1)) {
                        *p = json!([new.0, new.1]);
                        moved = true;
                    }
                }
                if moved {
                    tv.as_object_mut().unwrap().remove("format");
                    tv.as_object_mut().unwrap().remove("kind");
                    put_in(files, &t, "ryueda.track", tv);
                }
            }
        }
        11 => {
            let nets: Vec<String> = files
                .keys()
                .filter(|k| k.starts_with("blocks/") && k.contains("/nets/"))
                .cloned()
                .collect();
            let Some(n) = pick(&nets, r) else { return };
            let mut v = json_of(files, &n);
            v["name"] = json!(format!("RENAMED{}", next(r) % 1000));
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &n, "ryueda.net", v);
        }
        12 => {
            let net = under(files, "pours")
                .first()
                .map(|p| json_of(files, p)["net"].clone());
            let on: Vec<String> = tracks
                .iter()
                .filter(|t| net.as_ref().is_none_or(|n| json_of(files, t)["net"] == *n))
                .cloned()
                .collect();
            let Some(t) = pick(&on, r) else { return };
            let mut v = json_of(files, &t);
            let (dx, dy) = (shift(r, 2 * MM), shift(r, 2 * MM));
            for p in v["points"].as_array_mut().unwrap() {
                p[0] = json!(p[0].as_i64().unwrap() + dx);
                p[1] = json!(p[1].as_i64().unwrap() + dy);
            }
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &t, "ryueda.track", v);
        }
        13 => {
            let Some(t) = pick(&tracks, r) else { return };
            let mut v = json_of(files, &t);
            let Some(pts) = v["points"].as_array().cloned() else {
                return;
            };
            if pts.len() < 2 {
                return;
            }
            let at = |p: &Value| (p[0].as_i64().unwrap(), p[1].as_i64().unwrap());
            let (a, b) = (at(&pts[0]), at(&pts[1]));
            let mid = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
            if mid == a {
                return;
            }
            v["points"] = json!([pts[0].clone(), [mid.0, mid.1]]);
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &t, "ryueda.track", v);
        }
        14 => {
            // ryueda 16.D: a stub of a track's net off one of its ends, at
            // a seeded angle and length: an antenna, and by its angle an
            // acute join, or near a pad a bend or an entry; a later edit
            // or undo clears it.
            let Some(t) = pick(&tracks, r) else { return };
            let v = json_of(files, &t);
            let Some(pts) = v["points"].as_array().cloned() else {
                return;
            };
            let k = if next(r).is_multiple_of(2) {
                0
            } else {
                pts.len() - 1
            };
            let at = (pts[k][0].as_i64().unwrap(), pts[k][1].as_i64().unwrap());
            const DIRS: [(i64, i64); 8] = [
                (1000, 0),
                (707, 707),
                (0, 1000),
                (-707, 707),
                (966, 259),
                (259, 966),
                (-966, 259),
                (866, -500),
            ];
            let (ux, uy) = DIRS[(next(r) % 8) as usize];
            let sign = if next(r).is_multiple_of(2) { 1 } else { -1 };
            let len = 300 * UM + (next(r) % 1_200) as i64 * UM;
            let end = (at.0 + sign * ux * len / 1000, at.1 + sign * uy * len / 1000);
            let id = format!("s{}", next(r) % 100_000);
            put_in(
                files,
                &format!("boards/main/tracks/{id}.json"),
                "ryueda.track",
                json!({"net": v["net"], "layer": v["layer"], "width_nm": v["width_nm"],
                       "points": [[at.0, at.1], [end.0, end.1]]}),
            );
        }
        16 => {
            let shown: Vec<String> = under(files, "placements")
                .into_iter()
                .filter(|p| json_of(files, p)["fields"]["reference"].is_object())
                .collect();
            if next(r).is_multiple_of(2)
                && let Some(pl) = pick(&shown, r)
            {
                let mut v = json_of(files, &pl);
                v["fields"]["reference"]["at"] = json!([0, ABOVE + 5 * MM]);
                let o = v.as_object_mut().unwrap();
                o.remove("format");
                o.remove("kind");
                put_in(files, &pl, "ryueda.placement", v);
                return;
            }
            let Some(t) = pick(&tracks, r) else { return };
            let mut v = json_of(files, &t);
            let Some(pts) = v["points"].as_array().cloned() else {
                return;
            };
            if pts.len() < 2 {
                return;
            }
            let at = |p: &Value| (p[0].as_i64().unwrap(), p[1].as_i64().unwrap());
            let (a, b) = (at(&pts[0]), at(&pts[pts.len() - 1]));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            // Along the axis it runs most on, so its corners are square.
            let flat = dx.abs() >= dy.abs();
            let len = if flat { dx } else { dy };
            if len.abs() < 500 * UM {
                return;
            }
            let deep = if next(r).is_multiple_of(2) {
                3 * MM
            } else {
                -3 * MM
            };
            let q = |along: i64, off: i64| {
                if flat {
                    json!([a.0 + along, a.1 + off])
                } else {
                    json!([a.0 + off, a.1 + along])
                }
            };
            let mut out = vec![pts[0].clone()];
            for k in [0, 2] {
                let (x, y) = (len * (k + 1) / 5, len * (k + 2) / 5);
                out.extend([q(x, 0), q(x, deep), q(y, deep), q(y, 0)]);
            }
            out.push(pts[pts.len() - 1].clone());
            v["points"] = json!(out);
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &t, "ryueda.track", v);
        }
        18 => {
            let at = if next(r).is_multiple_of(2) {
                pick(&tracks, r).map(|t| json_of(files, &t)["points"][0].clone())
            } else {
                pick(&under(files, "placements"), r).map(|p| json_of(files, &p)["at"].clone())
            };
            let Some(at) = at else { return };
            let (x, y) = (at[0].as_i64().unwrap(), at[1].as_i64().unwrap());
            let layer = match next(r) % s.layers.max(2) as u64 {
                0 => "copper.top".to_owned(),
                l if l + 1 == s.layers.max(2) as u64 => "copper.bottom".to_owned(),
                l => format!("copper.in{l}"),
            };
            unnetted(files, "main", (x, y), &layer, r);
        }
        17 => {
            let bare = |mut v: Value| {
                let o = v.as_object_mut().unwrap();
                o.remove("format");
                o.remove("kind");
                v
            };
            match next(r) % 6 {
                0 | 1 => {
                    let holes = under(files, "holes");
                    if next(r).is_multiple_of(3)
                        && let Some(h) = pick(&holes, r)
                    {
                        files.remove(&h);
                        return;
                    }
                    let at = if next(r).is_multiple_of(2) {
                        pick(&tracks, r).map(|t| json_of(files, &t)["points"][0].clone())
                    } else {
                        pick(&under(files, "placements"), r)
                            .map(|p| json_of(files, &p)["at"].clone())
                    };
                    let Some(at) = at else { return };
                    let (x, y) = (at[0].as_i64().unwrap(), at[1].as_i64().unwrap());
                    let mut hole = json!({"at": [x + shift(r, MM / 2), y + shift(r, MM / 2)],
                        "drill_nm": 600 * UM});
                    if next(r).is_multiple_of(2) {
                        hole["plated"] = json!(true);
                        hole["pad_nm"] = json!(MM);
                    }
                    let id = format!("h{}", next(r) % 100_000);
                    put_in(
                        files,
                        &format!("boards/main/holes/{id}.json"),
                        "ryueda.hole",
                        hole,
                    );
                }
                2 => {
                    let mut v = bare(json_of(files, "boards/main/board.json"));
                    if !v["stackup"].is_object() {
                        let st = ryueda::board::stackup::even(
                            &ryueda::board::preset::JLC_2L,
                            s.layers.max(2),
                        );
                        v["stackup"] = serde_json::to_value(st.unwrap()).unwrap();
                    }
                    let l = v["stackup"]["layers"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|l| l["kind"] == "dielectric")
                        .unwrap();
                    l["thickness_nm"] = json!(l["thickness_nm"].as_i64().unwrap() + 50 * UM);
                    put_in(files, "boards/main/board.json", "ryueda.board", v);
                }
                3 => {
                    let path = "boards/main/rules.json";
                    let mut v = if files.contains_key(path) {
                        bare(json_of(files, path))
                    } else {
                        json!({})
                    };
                    let um = 100 + 50 * (next(r) % 5) as i64;
                    v["defaults"]["clearance_nm"] = json!(um * UM);
                    put_in(files, path, "ryueda.board-rules", v);
                }
                4 => {
                    let path = "boards/main/lint.json";
                    if files.remove(path).is_none() {
                        // The first length of each rule, halved.
                        let mut params = serde_json::Map::new();
                        for l in ryueda::board::lint::RULES {
                            if let Some(p) = l.params.iter().find(|p| p.unit == "nm") {
                                params.insert(
                                    l.rule.code.to_owned(),
                                    json!({p.name: (p.default / 2).max(p.min)}),
                                );
                            }
                        }
                        put_in(
                            files,
                            path,
                            ryueda::board::lint::KIND,
                            json!({"params": params}),
                        );
                    }
                }
                _ => {
                    let from = match next(r) % 4 {
                        0 => under(files, "pours"),
                        1 => under(files, "placements"),
                        2 => tracks,
                        _ => vec!["boards/main/rules.json".to_owned()],
                    };
                    if let Some(f) = pick(&from, r) {
                        files.remove(&f);
                    }
                }
            }
        }
        15 => match next(r) % 3 {
            0 => {
                let Some(pl) = pick(&under(files, "placements"), r) else {
                    return;
                };
                let mut v = json_of(files, &pl);
                let bottom = v["side"] == "bottom";
                let o = v.as_object_mut().unwrap();
                o.remove("format");
                o.remove("kind");
                if bottom {
                    o.remove("side");
                } else {
                    o.insert("side".into(), json!("bottom"));
                }
                put_in(files, &pl, "ryueda.placement", v);
            }
            1 => {
                let rooms = under(files, "rooms");
                match pick(&rooms, r) {
                    Some(room) if next(r).is_multiple_of(2) => {
                        files.remove(&room);
                    }
                    Some(room) => {
                        let mut v = json_of(files, &room);
                        let (dx, dy) = (shift(r, 2 * MM), shift(r, 2 * MM));
                        let at = |p: &Value| {
                            json!([p[0].as_i64().unwrap() + dx, p[1].as_i64().unwrap() + dy])
                        };
                        v["contour"]["start"] = at(&v["contour"]["start"]);
                        for e in v["contour"]["edges"].as_array_mut().unwrap() {
                            e["to"] = at(&e["to"]);
                        }
                        let o = v.as_object_mut().unwrap();
                        o.remove("format");
                        o.remove("kind");
                        put_in(files, &room, ryueda::board::file::ROOM_KIND, v);
                    }
                    None => {
                        let Some(pl) = pick(&under(files, "placements"), r) else {
                            return;
                        };
                        let at = &json_of(files, &pl)["at"];
                        let (x, y) = (at[0].as_i64().unwrap(), at[1].as_i64().unwrap());
                        let (hw, hh) = (2 * MM, MM);
                        let n = next(r) % 4;
                        put_in(
                            files,
                            &format!("boards/main/rooms/room{n}.json"),
                            ryueda::board::file::ROOM_KIND,
                            json!({"contour": {"start": [x - hw, y - hh], "edges": [
                                {"type": "line", "to": [x + hw, y - hh]}, {"type": "line", "to": [x + hw, y + hh]},
                                {"type": "line", "to": [x - hw, y + hh]}, {"type": "line", "to": [x - hw, y - hh]}]},
                                "parts": {"part": if n.is_multiple_of(2) { "R*" } else { "U*" }},
                                "strict": n % 2 == 1}),
                        );
                    }
                }
            }
            _ => {
                let comps: Vec<String> = files
                    .keys()
                    .filter(|k| k.starts_with("blocks/ch/components/r"))
                    .cloned()
                    .collect();
                if !s.fault.is_some_and(|f| f == Fault::OpenJumperBridged) {
                    return;
                }
                let Some(c) = pick(&comps, r) else { return };
                let mut v = json_of(files, &c);
                let o = v.as_object_mut().unwrap();
                o.remove("format");
                o.remove("kind");
                match next(r) % 3 {
                    0 => {
                        o.remove("jumper_state");
                    }
                    1 => {
                        o.insert("jumper_state".into(), json!("open"));
                    }
                    _ => {
                        o.insert("jumper_state".into(), json!("bridged"));
                    }
                }
                put_in(files, &c, "ryueda.component", v);
            }
        },
        7 => {
            let extra: Vec<String> = files
                .keys()
                .filter(|k| k.starts_with("blocks/ch/components/x"))
                .cloned()
                .collect();
            if let Some(x) = pick(&extra, r) {
                files.remove(&x);
                return;
            }
            if !files.contains_key("blocks/ch/nets/n1.json") {
                return;
            }
            let n = next(r) % 50;
            put_in(
                files,
                &format!("blocks/ch/components/x{n}.json"),
                "ryueda.component",
                json!({"of": {"id": "r"}, "refdes": format!("R{}", 900 + n), "pins": {"1": "n1", "2": "n1"}}),
            );
        }
        10 => {
            let mut nets: Vec<String> = tracks
                .iter()
                .chain(&under(files, "vias"))
                .filter_map(|t| json_of(files, t)["net"].as_str().map(str::to_owned))
                .collect();
            nets.sort();
            nets.dedup();
            let vias = under(files, "vias");
            let item = if vias.is_empty() || next(r).is_multiple_of(3) {
                pick(&tracks, r)
            } else {
                pick(&vias, r)
            };
            let Some(item) = item else { return };
            let mut v = json_of(files, &item);
            let others: Vec<String> = nets
                .into_iter()
                .filter(|n| Some(n.as_str()) != v["net"].as_str())
                .collect();
            let Some(net) = pick(&others, r) else { return };
            v["net"] = json!(net);
            let kind = v["kind"].as_str().unwrap().to_owned();
            v.as_object_mut().unwrap().remove("format");
            v.as_object_mut().unwrap().remove("kind");
            put_in(files, &item, &kind, v);
        }
        _ => {
            let pours = under(files, "pours");
            if let Some(p) = pours.first() {
                let mut v = json_of(files, p);
                v["min_width_nm"] = json!(100_000 + (next(r) % 5) as i64 * 50_000);
                // ryueda 16.C: its spokes, their angle, or `connect none`.
                match next(r) % 4 {
                    0 => v["spokes"] = json!(2 + next(r) % 3),
                    1 => v["spoke_angle"] = json!([0, 45][(next(r) % 2) as usize]),
                    2 => v["connect"] = json!(["none", "thermal", "solid"][(next(r) % 3) as usize]),
                    _ => {}
                }
                v.as_object_mut().unwrap().remove("format");
                v.as_object_mut().unwrap().remove("kind");
                put_in(files, p, "ryueda.pour", v);
                return;
            }
            let Some(t) = pick(&tracks, r) else { return };
            let tv = json_of(files, &t);
            let layer = ["top", "bottom"][(next(r) % 2) as usize];
            put_in(
                files,
                "boards/main/pours/p0.json",
                "ryueda.pour",
                json!({"net": tv["net"], "layer": layer, "whole": true}),
            );
        }
    }
}

/// The generated block's component `r<i>` marked DNP (ryueda 20.E): its
/// parameters gain `dnp`, as `generated::seeded` marks them, so every
/// channel's `c<k>/r<i>` is left off.
#[allow(dead_code)]
pub fn tag_dnp(dir: &Path, i: usize) {
    let path = dir.join(format!("blocks/ch/components/r{i}.json"));
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["parameters"]["dnp"] = json!("1");
    std::fs::write(&path, ryueda::canonical::to_string(&v)).unwrap();
}
