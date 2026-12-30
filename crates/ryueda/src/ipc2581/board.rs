//! An IPC-2581 board mapped onto the import model: its copper layers and
//! stackup, outline, footprints, placements, tracks, vias and pours.
//!
//! Written from the IPC-2581 Consortium's schema and the files its
//! members' tools wrote (ryueda 11.E, design 1145); no other reader was
//! read.

use crate::board::file::{Contour, CopperLayer, Op, Placement, PlacementSide};
use crate::board::stackup::{MAX_COPPER, Role, StackLayer, Stackup, judge};
use crate::error::{Code, Error};
use crate::import::model::Note;
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::geom::{Drawn, Path, Point, Step};
use ryu_ipc2581::parse::step::{Component, Function, StackupLayer};
use std::collections::{BTreeMap, BTreeSet};

/// A copper layer's thickness when the file gives none: 1 oz.
const COPPER_NM: i64 = 35_000;

/// The board's copper, top to bottom, by the file's layer names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    /// The file's copper layer names, top to bottom.
    pub order: Vec<String>,
    /// Each copper layer name → ryueda's layer.
    pub copper: BTreeMap<String, CopperLayer>,
    /// The copper layers the file calls `PLANE`.
    pub planes: BTreeSet<String>,
    /// The stackup, when the file's makes one ryueda holds.
    pub stackup: Option<Stackup>,
}

/// Dielectrics between two copper layers, merged as 11.A merges KiCad's
/// and 11.D Altium's: thicknesses summed, εr and loss weighted by
/// thickness (exactly, in millionths, ties to even), the first material.
fn dielectric(subs: &[&StackupLayer]) -> StackLayer {
    let t: i64 = subs.iter().map(|s| s.thickness.unwrap_or(0)).sum();
    let weighted = |f: fn(&StackupLayer) -> Option<i64>| {
        if t <= 0 || subs.iter().any(|s| f(s).is_none()) {
            return None;
        }
        let sum: i128 = subs
            .iter()
            .map(|s| i128::from(f(s).unwrap_or(0)) * i128::from(s.thickness.unwrap_or(0)))
            .sum();
        Some(ryu_board::geom::div_round(sum, i128::from(t)) as i64)
    };
    StackLayer::Dielectric {
        thickness_nm: t,
        form: None,
        material: subs.iter().find_map(|s| s.material.clone()),
        er_ppm: weighted(|s| s.er_ppm),
        loss_ppm: weighted(|s| s.loss_ppm),
        // IPC-2581's specs give no measurement frequency.
        er_at_hz: None,
    }
}

/// The file's stackup between its first and last copper layer, or why
/// it makes none: copper and dielectrics only (masks, paste and the rest
/// are left out), each run of dielectrics between two copper layers one.
fn stackup(doc: &Doc, copper: &[String]) -> Result<Stackup, &'static str> {
    let function: BTreeMap<&str, &Function> = doc
        .layers
        .iter()
        .map(|l| (l.name.as_str(), &l.function))
        .collect();
    let mut layers = Vec::new();
    let mut seen = Vec::new();
    let mut subs: Vec<&StackupLayer> = Vec::new();
    for s in &doc.stackup {
        match function.get(s.layer.as_str()) {
            Some(Function::Copper { .. }) => {
                if !seen.is_empty() {
                    if subs.is_empty() {
                        return Err("no dielectric between two copper layers");
                    }
                    layers.push(dielectric(&subs));
                }
                subs.clear();
                layers.push(StackLayer::copper(
                    s.thickness.filter(|t| *t > 0).unwrap_or(COPPER_NM),
                ));
                seen.push(s.layer.clone());
            }
            Some(Function::Dielectric) if !seen.is_empty() => {
                if s.thickness.is_none_or(|t| t <= 0) {
                    return Err("a dielectric with no thickness");
                }
                subs.push(s);
            }
            // Revision A names its dielectrics only in the stackup, by
            // materialType (`FR-4`); `AIR` and empty layers are none.
            None if !seen.is_empty()
                && s.thickness.is_some_and(|t| t > 0)
                && s.material.as_deref().is_some_and(|m| {
                    !m.eq_ignore_ascii_case("AIR") && !m.eq_ignore_ascii_case("COPPER")
                }) =>
            {
                subs.push(s);
            }
            _ => {}
        }
    }
    if seen.is_empty() {
        return Err("no copper in the stackup");
    }
    if seen != copper {
        return Err("the stackup's copper isn't the board's");
    }
    // IPC-2581 carries no copper roughness ryueda reads.
    let s = Stackup {
        layers,
        ..Stackup::default()
    };
    if judge(&s).is_empty() {
        Ok(s)
    } else {
        Err("not a stackup ryueda holds")
    }
}

/// The board's copper layers in stack order (the first `Top`, the last
/// `Bottom`, the rest `Inner(1..)`), its planes and its stackup. A
/// stackup the file doesn't give, or gives in a way ryueda can't hold, is
/// left to the preset for that copper count, said.
pub fn layers(doc: &Doc, source: &str, notes: &mut Vec<Note>) -> Result<Layers, Error> {
    let order: Vec<String> = doc
        .layers
        .iter()
        .filter(|l| matches!(l.function, Function::Copper { .. }))
        .map(|l| l.name.clone())
        .collect();
    if order.is_empty() || order.len() > MAX_COPPER {
        return Err(Error::new(
            Code::ImportUnsupported,
            format!(
                "{source}: {} copper layers: ryueda holds 1 to {MAX_COPPER}",
                order.len()
            ),
        )
        .with("format", "ipc2581")
        .with("files", [source])
        .with("reason", "copper_count"));
    }
    let last = order.len() - 1;
    let copper = order
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let l = if i == 0 {
                CopperLayer::Top
            } else if i == last {
                CopperLayer::Bottom
            } else {
                CopperLayer::Inner(u8::try_from(i).expect("at most 32"))
            };
            (name.clone(), l)
        })
        .collect();
    let planes: BTreeSet<String> = doc
        .layers
        .iter()
        .filter(|l| l.function == Function::Copper { plane: true })
        .map(|l| l.name.clone())
        .collect();
    let mut stackup = match stackup(doc, &order) {
        Ok(s) => Some(s),
        Err(why) => {
            if order.len() > 2 || !doc.stackup.is_empty() {
                notes.push(
                    Note::warning(
                        Code::ImportStackupGuessed,
                        source,
                        "stackup",
                        &format!(
                            "{why}: {} copper layers evenly in the preset's board thickness",
                            order.len()
                        ),
                    )
                    .with("copper", order.len()),
                );
            }
            // The preset's own for two copper layers; more take the
            // preset's copper and thickness, evenly (`--layers N`'s).
            (order.len() > 2)
                .then(|| {
                    crate::board::stackup::even(
                        &crate::board::preset::base_for(order.len()),
                        order.len(),
                    )
                    .ok()
                })
                .flatten()
        }
    };
    // The layers the file calls planes are what lines are referenced to
    // (#2393). Its nets aren't said here: the file names them on copper.
    let copper_layers = stackup
        .iter_mut()
        .flat_map(|s| &mut s.layers)
        .filter_map(|l| match l {
            StackLayer::Copper { role, .. } => Some(role),
            StackLayer::Dielectric { .. } => None,
        });
    for (role, name) in copper_layers.zip(&order) {
        if planes.contains(name) {
            *role = Role::Plane;
        }
    }
    Ok(Layers {
        order,
        copper,
        planes,
        stackup,
    })
}

/// The point at `turn` (radians, counterclockwise) on the circle about
/// `c` through `a`, through `ryu_math` (the same bits everywhere).
fn on_circle(c: Point, a: Point, turn: f64) -> Point {
    let (dx, dy) = ((a[0] - c[0]) as f64, (a[1] - c[1]) as f64);
    let (s, k) = ryu_math::sin_cos(turn);
    [
        c[0] + (dx * k - dy * s).round_ties_even() as i64,
        c[1] + (dx * s + dy * k).round_ties_even() as i64,
    ]
}

/// `a` turned a quarter about `c`, exactly: counterclockwise or not.
fn quarter(c: Point, a: Point, ccw: bool) -> Point {
    let (dx, dy) = (a[0] - c[0], a[1] - c[1]);
    if ccw {
        [c[0] - dy, c[1] + dx]
    } else {
        [c[0] + dy, c[1] - dx]
    }
}

/// An IPC-2581 arc from `a` to `b` about `c` as ryueda's edges: one arc
/// through its middle, or two halves for a whole circle (`a` is `b`).
/// Half and whole turns are exact; other middles go through `ryu_math`.
pub fn arc_ops(a: Point, b: Point, c: Point, clockwise: bool) -> Vec<Op> {
    let ccw = !clockwise;
    if a == b {
        let opposite = [2 * c[0] - a[0], 2 * c[1] - a[1]];
        return vec![
            Op::Arc {
                mid: quarter(c, a, ccw),
                to: opposite,
            },
            Op::Arc {
                mid: quarter(c, opposite, ccw),
                to: b,
            },
        ];
    }
    if [a[0] + b[0], a[1] + b[1]] == [2 * c[0], 2 * c[1]] {
        return vec![Op::Arc {
            mid: quarter(c, a, ccw),
            to: b,
        }];
    }
    let angle = |p: Point| ryu_math::atan2((p[1] - c[1]) as f64, (p[0] - c[0]) as f64);
    let tau = 2.0 * std::f64::consts::PI;
    let ccw_sweep = (angle(b) - angle(a)).rem_euclid(tau);
    let sweep = if ccw { ccw_sweep } else { ccw_sweep - tau };
    vec![Op::Arc {
        mid: on_circle(c, a, sweep / 2.0),
        to: b,
    }]
}

/// A closed IPC-2581 path as a contour (a last point back on the start
/// closes it, as every writer writes them; one that doesn't is closed
/// with a line). `None` for a path of no area.
pub fn contour_of(path: &Path) -> Option<Contour> {
    let mut edges = Vec::new();
    let mut here = path.start;
    for step in &path.steps {
        match *step {
            Step::Line(to) => {
                if to != here {
                    edges.push(Op::Line { to });
                }
                here = to;
            }
            Step::Arc {
                to,
                center,
                clockwise,
            } => {
                if center != here {
                    edges.extend(arc_ops(here, to, center, clockwise));
                }
                here = to;
            }
        }
    }
    if here != path.start {
        edges.push(Op::Line { to: path.start });
    }
    (edges.len() >= 2).then_some(Contour {
        start: path.start,
        edges,
    })
}

/// Every point the step's copper and holes reach: their paths' points
/// and pads' and holes' places.
fn extent(doc: &Doc) -> Option<[i64; 4]> {
    let mut pts: Vec<Point> = Vec::new();
    let path = |p: &Path, pts: &mut Vec<Point>| {
        pts.push(p.start);
        pts.extend(p.steps.iter().map(Step::to));
    };
    for f in &doc.step.features {
        for set in &f.sets {
            for d in &set.features {
                match d {
                    Drawn::Stroke { path: p, .. } => path(p, &mut pts),
                    Drawn::Area { contour, .. } => path(&contour.outer, &mut pts),
                    Drawn::Shape { xform, .. } => pts.push(xform.offset),
                    Drawn::Primitive { at, .. } => pts.push(*at),
                }
            }
            pts.extend(set.pads.iter().map(|p| p.at));
            pts.extend(set.holes.iter().map(|h| h.at));
        }
    }
    for s in &doc.step.stacks {
        pts.extend(s.pads.iter().map(|(_, p)| p.at));
    }
    pts.extend(doc.step.components.iter().map(|c| c.at));
    let first = *pts.first()?;
    Some(
        pts.iter()
            .fold([first[0], first[1], first[0], first[1]], |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            }),
    )
}

/// The board's outline and cutouts, from the step's `Profile`. A file
/// with none takes the box of everything on it, a millimetre out, said
/// (`import_dropped`, reason `no_profile`). A cutout that isn't a simple
/// closed outline is left out and said; an outline that isn't one is
/// refused.
pub fn outline(
    doc: &Doc,
    source: &str,
    notes: &mut Vec<Note>,
) -> Result<(Contour, Vec<Contour>), Error> {
    let bad = |m: &str| {
        Error::new(Code::BoardOutlineInvalid, format!("{source}: {m}")).with("path", source)
    };
    let Some(profile) = &doc.step.profile else {
        let [x0, y0, x1, y1] =
            extent(doc).ok_or_else(|| bad("no Profile and nothing on the board"))?;
        let m = 1_000_000;
        let (x0, y0, x1, y1) = (x0 - m, y0 - m, x1 + m, y1 + m);
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "profile",
                "the file has no Profile: the board is the box of what is on it, 1 mm out",
            )
            .with("reason", "no_profile"),
        );
        let outline = Contour {
            start: [x0, y0],
            edges: vec![
                Op::Line { to: [x1, y0] },
                Op::Line { to: [x1, y1] },
                Op::Line { to: [x0, y1] },
                Op::Line { to: [x0, y0] },
            ],
        };
        return Ok((outline, Vec::new()));
    };
    let outline = contour_of(&profile.outer)
        .filter(crate::altium::board::contour_ok)
        .ok_or_else(|| bad("the Profile isn't a simple closed outline"))?;
    let mut cutouts = Vec::new();
    for (k, h) in profile.holes.iter().enumerate() {
        match contour_of(h).filter(crate::altium::board::contour_ok) {
            Some(c) => cutouts.push(c),
            None => notes.push(
                Note::warning(
                    Code::ImportDropped,
                    source,
                    &format!("cutout {}", k + 1),
                    "a Profile cutout that isn't a simple closed outline",
                )
                .with("reason", "cutout"),
            ),
        }
    }
    // Cutouts that reach out of the outline, touch it or meet another
    // (Allegro's testcase6) are left out, said.
    let keep = crate::board::outline::keepable_cutouts(&outline, &cutouts);
    let dropped = keep.iter().filter(|k| !**k).count();
    if dropped > 0 {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "cutouts",
                &format!("{dropped} Profile cutouts that leave the outline, touch it or meet another: left out"),
            )
            .with("reason", "cutout")
            .with("count", dropped),
        );
    }
    let cutouts = cutouts
        .into_iter()
        .zip(keep)
        .filter_map(|(c, k)| k.then_some(c))
        .collect();
    Ok((outline, cutouts))
}

/// A component's placement. It sits on the bottom when its `Xform`
/// mirrors it or its layer is the bottom copper (or a bottom-side
/// layer). IPC-2581 turns a package before mirroring it (`Mx·R(r)`,
/// Allegro and KiCad agree); ryueda mirrors first (`R(r')·Mx`), so a
/// bottom part's turn is `(360° − r) mod 360°`, as ryueda's own writer
/// writes it (#1422).
pub fn placement_of(doc: &Doc, layers: &Layers, c: &Component) -> Placement {
    let bottom_layer = layers.copper.get(&c.layer) == Some(&CopperLayer::Bottom)
        || doc
            .layers
            .iter()
            .any(|l| l.name == c.layer && l.side.eq_ignore_ascii_case("BOTTOM"));
    let bottom = c.xform.mirror || bottom_layer;
    let r = c.xform.rotation_mdeg.rem_euclid(360_000);
    Placement {
        at: c.at,
        rotation_mdeg: if bottom {
            (360_000 - r).rem_euclid(360_000)
        } else {
            r
        },
        side: if bottom {
            PlacementSide::Bottom
        } else {
            PlacementSide::Top
        },
        ..Placement::default()
    }
}

/// Every component whose package is a footprint, with its placement, in
/// the file's order; one whose package isn't is left out and said
/// (`import_footprint_missing`).
pub fn placements<'d>(
    doc: &'d Doc,
    layers: &Layers,
    footprints: &BTreeMap<String, crate::import::model::LibFootprint>,
    source: &str,
    notes: &mut Vec<Note>,
) -> Vec<(&'d Component, Placement)> {
    let mut out = Vec::new();
    for c in &doc.step.components {
        if !footprints.contains_key(&c.package) {
            notes.push(
                Note::warning(
                    Code::ImportFootprintMissing,
                    source,
                    &c.refdes,
                    &format!("its package {:?} isn't in the file: left out", c.package),
                )
                .with("footprint", &c.package),
            );
            continue;
        }
        out.push((c, placement_of(doc, layers, c)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_ipc2581::parse::{parse, samples};

    #[test]
    fn copper_layers_come_top_to_bottom_with_their_dielectrics() {
        let doc = parse(samples::STACK_DOC).unwrap();
        let mut notes = Vec::new();
        let l = layers(&doc, "board.xml", &mut notes).unwrap();
        assert_eq!(l.order, ["TOP", "GND", "IS1", "IS2", "VCC", "BOTTOM"]);
        assert_eq!(l.copper["TOP"], CopperLayer::Top);
        assert_eq!(l.copper["IS1"], CopperLayer::Inner(2));
        assert_eq!(l.copper["BOTTOM"], CopperLayer::Bottom);
        assert_eq!(
            l.planes.iter().map(String::as_str).collect::<Vec<_>>(),
            ["GND", "VCC"]
        );
        let s = l.stackup.unwrap();
        assert_eq!(s.layers.len(), 11);
        assert_eq!(s.layers[0], StackLayer::copper(25_400));
        // IS1 and IS2 lie side by side: each is referenced to GND and VCC.
        for l in [2, 3] {
            assert_eq!(crate::board::stackup::references(&s, l), [Some(1), Some(4)]);
        }
        assert_eq!(
            s.layers[1],
            StackLayer::Dielectric {
                thickness_nm: 203_200,
                form: None,
                material: Some("FR-4".into()),
                er_ppm: Some(4_200_000),
                loss_ppm: Some(20_000),
                er_at_hz: None,
            }
        );
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn dielectrics_between_two_copper_layers_merge_by_thickness() {
        let a = StackupLayer {
            thickness: Some(100),
            er_ppm: Some(4_000_000),
            loss_ppm: Some(10_000),
            material: Some("core".into()),
            ..StackupLayer::default()
        };
        let b = StackupLayer {
            thickness: Some(300),
            er_ppm: Some(3_000_000),
            loss_ppm: None,
            ..StackupLayer::default()
        };
        assert_eq!(
            dielectric(&[&a, &b]),
            StackLayer::Dielectric {
                thickness_nm: 400,
                form: None,
                material: Some("core".into()),
                er_ppm: Some(3_250_000),
                loss_ppm: None,
                er_at_hz: None,
            }
        );
    }

    #[test]
    fn revision_as_dielectrics_are_named_only_in_its_stackup() {
        // testcase3 in revision A: no Layer for a dielectric, its
        // material in materialType.
        let a = samples::STACK_DOC
            .replace(r#"<Layer name="D2" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>"#, "")
            .replace(r#"layerOrGroupRef="D2" thickness="0.008" tolPlus="0" tolMinus="0" sequence="2"><SpecRef id="FR4"/><SpecRef id="Z50"/>"#,
                r#"layerOrGroupRef="D2" materialType="FR-4" thickness="0.008" tolPlus="0" tolMinus="0" sequence="2">"#);
        assert!(!a.contains(r#"name="D2""#));
        let mut notes = Vec::new();
        let l = layers(&parse(&a).unwrap(), "board.xml", &mut notes).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        let s = l.stackup.unwrap();
        assert_eq!(
            s.layers[1],
            StackLayer::Dielectric {
                thickness_nm: 203_200,
                form: None,
                material: Some("FR-4".into()),
                er_ppm: None,
                loss_ppm: None,
                er_at_hz: None,
            }
        );
    }

    #[test]
    fn a_stackup_ryueda_cant_hold_is_an_even_one_said() {
        // A dielectric with no thickness.
        let odd = samples::STACK_DOC.replacen(
            r#"layerOrGroupRef="D2" thickness="0.008""#,
            r#"layerOrGroupRef="D2""#,
            1,
        );
        let mut notes = Vec::new();
        let l = layers(&parse(&odd).unwrap(), "board.xml", &mut notes).unwrap();
        let even = l.stackup.unwrap();
        assert_eq!(even.copper(), 6);
        assert!(judge(&even).is_empty());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0.error.code, Code::ImportStackupGuessed);
        assert_eq!(notes[0].0.error.details["copper"], 6);
        // No stackup at all.
        let i = samples::STACK_DOC.find("<Stackup ").unwrap();
        let j = samples::STACK_DOC.find("</Stackup>").unwrap() + "</Stackup>".len();
        let bare = format!("{}{}", &samples::STACK_DOC[..i], &samples::STACK_DOC[j..]);
        let mut notes = Vec::new();
        let l = layers(&parse(&bare).unwrap(), "board.xml", &mut notes).unwrap();
        assert_eq!(
            (l.order.len(), l.stackup.map(|s| s.copper()), notes.len()),
            (6, Some(6), 1)
        );
    }

    #[test]
    fn arcs_keep_their_middles_halves_and_circles_exactly() {
        // A quarter turn counterclockwise from (10, 0) to (0, 10) about
        // the origin: its middle at 45°.
        let [Op::Arc { mid, to }] = arc_ops([10_000, 0], [0, 10_000], [0, 0], false)[..] else {
            panic!()
        };
        assert_eq!((mid, to), ([7_071, 7_071], [0, 10_000]));
        // The same ends clockwise: the long way round, through 225°.
        let [Op::Arc { mid, .. }] = arc_ops([10_000, 0], [0, 10_000], [0, 0], true)[..] else {
            panic!()
        };
        assert_eq!(mid, [-7_071, -7_071]);
        // A half turn, exactly, each way.
        let [Op::Arc { mid, .. }] = arc_ops([3, 0], [-3, 0], [0, 0], false)[..] else {
            panic!()
        };
        assert_eq!(mid, [0, 3]);
        let [Op::Arc { mid, .. }] = arc_ops([3, 0], [-3, 0], [0, 0], true)[..] else {
            panic!()
        };
        assert_eq!(mid, [0, -3]);
        // A whole circle: two halves.
        let ops = arc_ops([5, 2], [5, 2], [2, 2], false);
        assert_eq!(
            ops,
            [
                Op::Arc {
                    mid: [2, 5],
                    to: [-1, 2]
                },
                Op::Arc {
                    mid: [2, -1],
                    to: [5, 2]
                },
            ]
        );
    }

    #[test]
    fn the_outline_and_cutouts_come_from_the_profile() {
        let doc = parse(&samples::step_doc()).unwrap();
        let mut notes = Vec::new();
        let (o, cuts) = outline(&doc, "board.xml", &mut notes).unwrap();
        assert_eq!(o.start, [0, -6_350_000]);
        assert_eq!(o.edges.len(), 4);
        assert_eq!(cuts.len(), 1);
        // The cutout is a whole circle: two halves about (1.05, 1) in.
        assert_eq!(cuts[0].edges.len(), 2);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn no_profile_is_the_box_of_the_board_said() {
        let doc = parse(samples::SETS_DOC).unwrap();
        let mut notes = Vec::new();
        let (o, cuts) = outline(&doc, "board.xml", &mut notes).unwrap();
        assert!(cuts.is_empty());
        // The sets reach x 1.0 to 3.0 in and y 0.387 to 1.0 in.
        assert_eq!(o.start, [25_400_000 - 1_000_000, 0 - 1_000_000]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0.error.details["reason"], "no_profile");
    }

    #[test]
    fn a_self_crossing_profile_is_refused() {
        let doc = samples::step_doc().replace(
            r#"<PolyStepSegment x="3.250" y="2.0"/><PolyStepSegment x="0.0" y="2.0"/>"#,
            r#"<PolyStepSegment x="0.0" y="2.0"/><PolyStepSegment x="3.250" y="2.0"/>"#,
        );
        let e = outline(&parse(&doc).unwrap(), "board.xml", &mut Vec::new()).unwrap_err();
        assert_eq!(e.code, Code::BoardOutlineInvalid);
    }

    /// Each pad of a placed footprint, placed by ryueda's `Place`, lands
    /// where IPC-2581's placement puts its pin: U11 (bottom, 82.601°)
    /// and a top part turned 35.096°, exactly but for one nanometre of
    /// rounding.
    #[test]
    fn a_placed_packages_pins_land_where_the_file_places_them() {
        use ryu_board::geom::{Mdeg, Place, Point as P};
        let text = samples::step_doc().replace(
            "<LayerFeature ",
            r#"<Component refDes="U10" packageRef="PLCC28" layerRef="TOP" part="100E151" mountType="SMT"><Xform rotation="35.096"/><Location x="2.150" y="1.350"/></Component><Component refDes="X1" packageRef="NOPE" layerRef="TOP"><Location x="0" y="0"/></Component><LayerFeature "#,
        );
        let doc = parse(&text).unwrap();
        let mut notes = Vec::new();
        let l = layers(&doc, "board.xml", &mut notes).unwrap();
        let fps = crate::ipc2581::footprint::footprints(&doc, &l, "board.xml", &mut notes);
        let placed = placements(&doc, &l, &fps, "board.xml", &mut notes);
        assert_eq!(placed.len(), 3);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].0.error.code, Code::ImportFootprintMissing);
        for (c, pl) in placed.iter().filter(|(c, _)| c.package == "PLCC28") {
            assert_eq!(pl.side.is_top(), c.refdes == "U10");
            let fp = &fps[&c.package].footprint;
            let pkg = &doc.step.packages[&c.package];
            for pad in fp.pads.values() {
                let place = Place {
                    at: P::new(pl.at[0], pl.at[1]),
                    rot: Mdeg::new(pl.rotation_mdeg),
                    mirror: !pl.side.is_top(),
                    scale: None,
                };
                let got = place.point(P::new(pad.at[0], pad.at[1]));
                let pin = pkg
                    .pins
                    .iter()
                    .find(|p| Some(&p.number) == pad.number.as_ref())
                    .unwrap();
                let x = ryu_ipc2581::parse::geom::Xform {
                    offset: c.at,
                    ..c.xform
                };
                let want = ryu_ipc2581::parse::geom::place(pin.at, &x);
                assert!(
                    (got.x - want[0]).abs() <= 1 && (got.y - want[1]).abs() <= 1,
                    "{} pin {:?}: {got:?} against {want:?}",
                    c.refdes,
                    pad.number
                );
            }
        }
        let u11 = &placed.iter().find(|(c, _)| c.refdes == "U11").unwrap().1;
        assert_eq!(u11.rotation_mdeg, 277_399);
    }

    #[test]
    fn no_copper_or_too_much_is_unsupported() {
        let none = r#"<IPC-2581><Ecad><CadData><Layer name="SM" layerFunction="SOLDERMASK" side="TOP" polarity="POSITIVE"/></CadData></Ecad></IPC-2581>"#;
        let e = layers(&parse(none).unwrap(), "a.xml", &mut Vec::new()).unwrap_err();
        assert_eq!(
            (e.code, e.details["reason"].as_str()),
            (Code::ImportUnsupported, Some("copper_count"))
        );
        let many: String = (0..33)
            .map(|k| format!(r#"<Layer name="L{k}" layerFunction="CONDUCTOR" side="INTERNAL" polarity="POSITIVE"/>"#))
            .collect();
        let doc = format!("<IPC-2581><Ecad><CadData>{many}</CadData></Ecad></IPC-2581>");
        let e = layers(&parse(&doc).unwrap(), "a.xml", &mut Vec::new()).unwrap_err();
        assert!(e.message.contains("33 copper layers"), "{}", e.message);
    }
}
