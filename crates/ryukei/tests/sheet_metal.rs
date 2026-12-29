//! Sheet metal against closed forms: bent strips recognized and unfolded,
//! their flats' lengths the textbook's, their patterns' outlines and bend
//! lines, and their flat maps through the codec.

use ryukei::Error;
use ryukei::SheetMetalError;
use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::codec::{decode_flat_map, encode_flat_map};
use ryukei::geom::{Frame, Point3, Rigid, Surface, Vector3};
use ryukei::measure::{Entity, MassOptions, Properties, mass, properties};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::{OpKey, ToolKey};
use ryukei::primitive::{block, cylinder, frustum};
use ryukei::sheet_metal::{
    Allowance, BendDirection, EdgeFlange, FlangePosition, Measure, RefoldSpec, Relief, SheetModel,
    SheetOptions, UnfoldSpec, flange, recognize, refold, unfold,
};
use ryukei::topo::{Body, EntityId, FaceId};
use ryukei_testkit::sheet_metal::{Leg, strip};
use std::f64::consts::{FRAC_PI_2, PI};

const K: OpKey = OpKey(11);
const T: f64 = 0.001;
const R: f64 = 0.0015;
const W: f64 = 0.012;

fn turn(angle: f64) -> Leg {
    Leg::Turn { angle, radius: R }
}

fn model(b: &Body) -> SheetModel {
    recognize(b, &SheetOptions::default()).unwrap()
}

/// The unfold spec holding still the flange the strip starts with, the
/// one along `x` from the origin.
fn from_start(m: &SheetModel, allowance: Allowance) -> UnfoldSpec {
    let first = m
        .flanges
        .iter()
        .find(|f| {
            f.sides.iter().any(|s| {
                s.plane.frame().z().get().y.abs() > 1.0 - 1e-12
                    && s.plane.frame().origin().y.abs() < 1e-12
            })
        })
        .expect("the first flange");
    UnfoldSpec {
        fixed: Some(first.sides[0].faces[0]),
        ..UnfoldSpec::all(allowance)
    }
}

/// The flat's reach along `x` from the fixed flange's start.
fn length(b: &Body) -> f64 {
    let xs: Vec<f64> = b.vertices().map(|v| b.vertex(v).unwrap().point.x).collect();
    xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - xs.iter().copied().fold(f64::INFINITY, f64::min)
}

/// An L bracket at any angle unfolds to `L₁ + L₂ - 2 (r + t) tan(θ / 2) +
/// ba`, its legs `L₁`, `L₂` to the outer mould line, `ba = θ (r + k t)`.
#[test]
fn brackets_unfold_to_the_textbook_length() {
    let (a, c) = (0.02, 0.015);
    for theta in [PI / 6.0, PI / 3.0, FRAC_PI_2, 0.75 * PI] {
        let b = strip(K, &[Leg::Run(a), turn(theta), Leg::Run(c)], T, W);
        let m = model(&b);
        assert_eq!(m.bends.len(), 1);
        assert!((m.bends[0].angle - theta).abs() < 1e-12);
        for k in [0.0, 0.44, 1.0] {
            let u = unfold(K, &b, &m, &from_start(&m, Allowance::KFactor(k))).unwrap();
            // The legs to the outer mould line, where the outer sides meet.
            let reach = (R + T) * ryukei::math::tan(0.5 * theta);
            let (l1, l2) = (a + reach, c + reach);
            let want = l1 + l2 - 2.0 * reach + theta * (R + k * T);
            let got = length(&u.body);
            assert!(
                (got - want).abs() < 1e-12,
                "θ {theta}, k {k}: {got} against {want}"
            );
        }
    }
}

#[test]
fn channels_fold_one_way_and_jogs_both() {
    let channel = strip(
        K,
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(FRAC_PI_2),
            Leg::Run(0.01),
        ],
        T,
        W,
    );
    let jog = strip(
        K,
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(-FRAC_PI_2),
            Leg::Run(0.01),
        ],
        T,
        W,
    );
    let ba = FRAC_PI_2 * (R + 0.4 * T);
    for (b, ways) in [
        (channel, [BendDirection::Down; 2]),
        (jog, [BendDirection::Down, BendDirection::Up]),
    ] {
        let m = model(&b);
        let u = unfold(K, &b, &m, &from_start(&m, Allowance::KFactor(0.4))).unwrap();
        assert!((length(&u.body) - (0.04 + 2.0 * ba)).abs() < 1e-12);
        let p = &u.pattern;
        assert_eq!(p.loops.len(), 1);
        assert!((p.loops[0].area() - (0.04 + 2.0 * ba) * W).abs() < 1e-15);
        let got: Vec<BendDirection> = p.bend_lines.iter().map(|l| l.direction).collect();
        assert_eq!(got, ways);
        for l in &p.bend_lines {
            assert!((l.length - ba).abs() < 1e-15);
            assert!((l.start.distance(l.end) - W).abs() < 1e-12);
        }
    }
}

#[test]
fn the_flat_map_goes_through_the_codec() {
    let b = strip(K, &[Leg::Run(0.02), turn(FRAC_PI_2), Leg::Run(0.01)], T, W);
    let m = model(&b);
    let u = unfold(K, &b, &m, &UnfoldSpec::all(Allowance::Length(0.003))).unwrap();
    let back = decode_flat_map(&encode_flat_map(&u.map)).unwrap();
    assert_eq!(back, u.map);
    assert_eq!(back.strips[0].length, 0.003);
    // The strip runs the width of the bend along its axis.
    let [y0, y1] = back.strips[0].span;
    assert!((y1 - y0 - W).abs() < 1e-15);
}

#[test]
fn a_hem_unfolds_onto_its_two_sides() {
    let hem = strip(K, &[Leg::Run(0.02), turn(PI), Leg::Run(0.01)], T, W);
    let m = model(&hem);
    let u = unfold(K, &hem, &m, &from_start(&m, Allowance::KFactor(0.5))).unwrap();
    assert!((length(&u.body) - (0.03 + PI * (R + 0.5 * T))).abs() < 1e-12);
    // Every vertex of the flat lies on one of its two sides.
    for v in u.body.vertices() {
        let p: Point3 = u.body.vertex(v).unwrap().point;
        assert!(p.y.abs() < 1e-12 || (p.y - T).abs() < 1e-12, "{p:?}");
    }
    let fixed = m.fixed;
    let refused = |spec: &UnfoldSpec| match unfold(K, &hem, &m, spec) {
        Err(Error::InvalidSheetMetal(e)) => e,
        other => panic!("{other:?}"),
    };
    let wrong = m.bends[0].inner[0];
    let spec = UnfoldSpec {
        fixed: Some(wrong),
        ..UnfoldSpec::all(Allowance::KFactor(0.5))
    };
    assert_eq!(refused(&spec), SheetMetalError::NoSuchFace { name: wrong });
    assert_eq!(m.fixed, fixed);
}

/// Every vertex of `a` named in `b`, within `tol` of where `b` has it,
/// and the same faces, edges and vertices by name.
fn same_shape(a: &Body, b: &Body, tol: f64) {
    let names = |x: &Body| {
        let mut n: Vec<_> = x
            .faces()
            .map(|f| x.face(f).unwrap().name)
            .chain(x.edges().map(|e| x.edge(e).unwrap().name))
            .chain(x.vertices().map(|v| x.vertex(v).unwrap().name))
            .collect();
        n.sort_unstable();
        n
    };
    assert_eq!(names(a), names(b));
    for v in a.vertices() {
        let va = a.vertex(v).unwrap();
        let Some(ryukei::topo::EntityId::Vertex(w)) = b.by_name(va.name) else {
            panic!("vertex {}", va.name);
        };
        let d = va.point.distance(b.vertex(w).unwrap().point);
        assert!(d <= tol, "vertex {} is {d} away", va.name);
    }
}

/// Refolding an unfolded body gives it back: its topology and names, its
/// points within ulps (not bit for bit: the fold map and its inverse
/// round); and unfolding that gives the same flat as closely.
#[test]
fn flats_refold_to_what_was_unfolded() {
    for legs in [
        &[Leg::Run(0.02), turn(FRAC_PI_2), Leg::Run(0.015)][..],
        &[Leg::Run(0.02), turn(2.0), Leg::Run(0.015)][..],
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(FRAC_PI_2),
            Leg::Run(0.01),
        ][..],
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(-FRAC_PI_2),
            Leg::Run(0.01),
        ][..],
        &[Leg::Run(0.02), turn(PI), Leg::Run(0.01)][..],
    ] {
        let b = strip(K, legs, T, W);
        let m = model(&b);
        let spec = from_start(&m, Allowance::KFactor(0.4));
        let u = unfold(K, &b, &m, &spec).unwrap();
        let (back, journal) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        same_shape(&b, &back, 1e-12);
        assert!(!journal.events().is_empty());
        let again = unfold(K, &back, &model(&back), &spec).unwrap();
        same_shape(&u.body, &again.body, 1e-12);
    }
}

/// An L bracket's flat, unfolded with a K-factor of a half, cut by `tool`
/// placed on its strip's near bend line `y` along it, turned by `turn`
/// about the flat's normal.
fn cut_flat(tool: &Body, y: f64, turn: f64) -> (Body, ryukei::sheet_metal::FlatMap) {
    let b = strip(
        K,
        &[Leg::Run(0.02), self::turn(FRAC_PI_2), Leg::Run(0.015)],
        T,
        W,
    );
    let m = model(&b);
    let u = unfold(K, &b, &m, &from_start(&m, Allowance::KFactor(0.5))).unwrap();
    let s = &u.map.strips[0];
    let at = s.frame.to_world(0.0, s.span[0] + y, -0.001);
    let (sn, cs) = ryukei::math::sin_cos(turn);
    let along = s.frame.x().get() * cs + s.frame.y().get() * sn;
    let frame = Frame::new(at, s.frame.z().get(), along).unwrap();
    let (flat, _) = boolean(
        OpKey(98),
        BooleanOp::Subtract,
        &u.body,
        &[Tool {
            key: ToolKey(1),
            body: tool,
            place: Rigid::from_frame(&frame),
        }],
    )
    .unwrap();
    (flat, u.map)
}

fn area(b: &Body, f: FaceId) -> (f64, f64) {
    match properties(b, Entity::Face(f)).unwrap() {
        Properties::Face { area, .. } => (area.value(), area.bound()),
        _ => unreachable!("a face"),
    }
}

/// A round hole and a slot at thirty degrees, cut in the flat across a
/// bend line, refold exactly: their walls in the bend are bent surfaces,
/// the result checks clean and meshes, keeps the flat's volume (a K-factor
/// of a half keeps volume), each side of the bend has its flat area
/// scaled by `(r + z) θ / ba`, and the part unfolds again.
#[test]
fn holes_and_slots_cut_across_a_bend_line_refold() {
    let hole = cylinder(OpKey(99), 0.0008, 0.003, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let slot = block(
        OpKey(99),
        0.004,
        0.0012,
        0.003,
        &Rigid::translation(Vector3::new(-0.002, -0.0006, 0.0)),
    )
    .unwrap()
    .0;
    for (tool, turn) in [(hole, 0.0), (slot, PI / 6.0)] {
        let (flat, map) = cut_flat(&tool, 0.005, turn);
        let (folded, _) = refold(K, &flat, &map, &RefoldSpec::default()).unwrap();
        assert!(folded.faces().any(|f| {
            let s = folded.face(f).unwrap().surface;
            matches!(folded.surface(s).unwrap(), Surface::Bent(_))
        }));
        let mesh = tessellate(&folded, &MeshParams::new(1e-5, 0.3)).unwrap();
        assert!(mesh.faults.is_empty(), "{:?}", mesh.faults);
        let volume = |b: &Body| mass(b, 1.0, &MassOptions::default()).unwrap().volume;
        let (a, c) = (volume(&flat), volume(&folded));
        assert!(
            (a.value() - c.value()).abs() <= a.bound() + c.bound(),
            "{a:?} against {c:?}"
        );
        let s = &map.strips[0];
        let kappa = s.angle / s.length;
        let mut sides = 0;
        for f in folded.faces() {
            let Surface::Cylinder(cy) = folded.surface(folded.face(f).unwrap().surface).unwrap()
            else {
                continue;
            };
            // The bend's sides, not the hole's wall.
            if (cy.radius() - R).abs() > 1e-12 && (cy.radius() - R - T).abs() > 1e-12 {
                continue;
            }
            let name = folded.face(f).unwrap().name;
            let Some(EntityId::Face(g)) = flat.by_name(name) else {
                panic!("the flat's side");
            };
            let ((fa, fb), (ga, gb)) = (area(&folded, f), area(&flat, g));
            let want = ga * cy.radius() * kappa;
            assert!(
                (fa - want).abs() <= fb + gb * cy.radius() * kappa,
                "{fa} against {want}"
            );
            sides += 1;
        }
        assert_eq!(sides, 2);
        // The refolded part is sheet metal again, its bent walls radial,
        // and unfolds back to the flat's volume.
        let m = model(&folded);
        let again = unfold(K, &folded, &m, &from_start(&m, Allowance::KFactor(0.5))).unwrap();
        let d = volume(&again.body);
        assert!(
            (a.value() - d.value()).abs() <= a.bound() + d.bound(),
            "{a:?} against {d:?}"
        );
    }
}

/// Folding one strip of a channel's two folds that bend and carries the
/// rest rigidly: the first flange's corner and the middle flange come
/// back, the second strip stays flat.
#[test]
fn a_partial_refold_folds_only_the_bends_named() {
    let b = strip(
        K,
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(FRAC_PI_2),
            Leg::Run(0.01),
        ],
        T,
        W,
    );
    let m = model(&b);
    let u = unfold(K, &b, &m, &from_start(&m, Allowance::KFactor(0.5))).unwrap();
    let first = u.map.strips[0].bend;
    let spec = RefoldSpec {
        bends: Some(vec![first]),
    };
    let (half, _) = refold(K, &u.body, &u.map, &spec).unwrap();
    let hm = model(&half);
    assert_eq!(hm.bends.len(), 1);
    // Unfolding what is left gives the whole flat again.
    let again = unfold(K, &half, &hm, &from_start(&hm, Allowance::KFactor(0.5))).unwrap();
    same_shape(&u.body, &again.body, 1e-12);
    let other = ryukei::name::Name::from_u128(3);
    assert_eq!(
        refold(
            K,
            &u.body,
            &u.map,
            &RefoldSpec {
                bends: Some(vec![other])
            }
        )
        .unwrap_err(),
        Error::from(SheetMetalError::NoSuchBend { name: other })
    );
}

/// A countersink cut across a bend line in the flat has no radial walls
/// in the bend; a flange lengthened in the flat until it folds through
/// another collides.
#[test]
fn refolds_that_cant_be_made_are_refused() {
    let sink = frustum(OpKey(99), 0.0004, 0.0016, 0.003, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let (flat, map) = cut_flat(&sink, 0.005, 0.0);
    assert!(matches!(
        refold(K, &flat, &map, &RefoldSpec::default()).unwrap_err(),
        Error::InvalidSheetMetal(SheetMetalError::NotRadial { .. })
    ));
    // A C: up, back half way and down, its last flange made long enough
    // in the flat to fold through its first.
    let c = strip(
        K,
        &[
            Leg::Run(0.02),
            turn(FRAC_PI_2),
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.005),
        ],
        T,
        W,
    );
    let m = model(&c);
    let u = unfold(K, &c, &m, &from_start(&m, Allowance::KFactor(0.5))).unwrap();
    let bx = u
        .body
        .vertices()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| {
            let x = u.body.vertex(v).unwrap().point.x;
            (a.0.min(x), a.1.max(x))
        });
    let tab = block(
        OpKey(99),
        0.03,
        T,
        W,
        &Rigid::translation(Vector3::new(bx.1 - 0.001, 0.0, 0.0)),
    )
    .unwrap()
    .0;
    let (long, _) = boolean(
        OpKey(98),
        BooleanOp::Unite,
        &u.body,
        &[Tool {
            key: ToolKey(1),
            body: &tab,
            place: Rigid::IDENTITY,
        }],
    )
    .unwrap();
    assert!(matches!(
        refold(K, &long, &u.map, &RefoldSpec::default()).unwrap_err(),
        Error::InvalidSheetMetal(SheetMetalError::FoldCollides { .. })
    ));
}

// Edge flanges on a plate `PX × PY × T` from the origin.

const PX: f64 = 0.04;
const PY: f64 = 0.03;

fn plate() -> Body {
    block(OpKey(1), PX, PY, T, &Rigid::IDENTITY).unwrap().0
}

/// The name of the edge whose middle is nearest `p`.
fn edge_at(b: &Body, p: Point3) -> ryukei::name::Name {
    let middle = |e| {
        let ed = b.edge(e).unwrap();
        b.curve(ed.curve)
            .unwrap()
            .point(0.5 * (ed.interval[0] + ed.interval[1]))
    };
    let e = b
        .edges()
        .min_by(|&x, &y| middle(x).distance(p).total_cmp(&middle(y).distance(p)))
        .unwrap();
    b.edge(e).unwrap().name
}

/// The plate's top edges, on its `+x`, `+y`, `-x` and `-y` walls.
fn top_edges(b: &Body) -> [ryukei::name::Name; 4] {
    [
        edge_at(b, Point3::new(PX, 0.5 * PY, T)),
        edge_at(b, Point3::new(0.5 * PX, PY, T)),
        edge_at(b, Point3::new(0.0, 0.5 * PY, T)),
        edge_at(b, Point3::new(0.5 * PX, 0.0, T)),
    ]
}

fn edge_flange(edge: ryukei::name::Name) -> EdgeFlange {
    EdgeFlange {
        edge,
        side: None,
        angle: FRAC_PI_2,
        length: 0.01,
        measured: Measure::Tangent,
        radius: R,
        position: FlangePosition::MaterialInside,
        setbacks: [0.0, 0.0],
        reliefs: [Relief::None; 2],
    }
}

fn flanged(b: &Body, specs: &[EdgeFlange]) -> Body {
    flange(K, b, specs, &SheetOptions::default()).unwrap().0
}

/// Unfolding every bend about the flange on the plate's bottom.
fn about_the_plate(m: &SheetModel, allowance: Allowance) -> UnfoldSpec {
    let base = m
        .flanges
        .iter()
        .find(|f| {
            f.sides.iter().any(|s| {
                s.plane.frame().z().get().z.abs() > 1.0 - 1e-12
                    && s.plane.frame().origin().z.abs() < 1e-12
            })
        })
        .expect("the plate's flange");
    UnfoldSpec {
        fixed: Some(base.sides[0].faces[0]),
        ..UnfoldSpec::all(allowance)
    }
}

/// A flange on the `+x` edge unfolds to `L₁ + L₂ - 2 (r + t) tan(θ / 2) +
/// ba`, `L₁` the plate's run to the outer mould line, `L₂` the flange's
/// length measured from it.
#[test]
fn edge_flanges_unfold_to_the_textbook_length() {
    let b = plate();
    let e = top_edges(&b)[0];
    let l2 = 0.012;
    for position in [
        FlangePosition::MaterialInside,
        FlangePosition::MaterialOutside,
        FlangePosition::BendOutside,
    ] {
        let trim = match position {
            FlangePosition::MaterialInside => R + T,
            FlangePosition::MaterialOutside => R,
            FlangePosition::BendOutside => 0.0,
        };
        for theta in [PI / 6.0, PI / 3.0, FRAC_PI_2, 0.75 * PI] {
            let spec = EdgeFlange {
                angle: theta,
                length: l2,
                measured: Measure::OuterMould,
                position,
                ..edge_flange(e)
            };
            let f = flanged(&b, &[spec]);
            let m = model(&f);
            assert_eq!(m.bends.len(), 1, "{position:?} θ {theta}");
            assert!((m.bends[0].angle - theta).abs() < 1e-12);
            let reach = (R + T) * ryukei::math::tan(0.5 * theta);
            let l1 = PX - trim + reach;
            for k in [0.0, 0.5] {
                let u = unfold(K, &f, &m, &about_the_plate(&m, Allowance::KFactor(k))).unwrap();
                let want = l1 + l2 - 2.0 * reach + theta * (R + k * T);
                let got = length(&u.body);
                assert!(
                    (got - want).abs() < 1e-12,
                    "{position:?} θ {theta} k {k}: {got} against {want}"
                );
            }
        }
    }
    // A hem, its length to the bend's end.
    let hem = EdgeFlange {
        angle: PI,
        length: 0.008,
        position: FlangePosition::BendOutside,
        ..edge_flange(e)
    };
    let f = flanged(&b, &[hem]);
    let m = model(&f);
    let u = unfold(K, &f, &m, &about_the_plate(&m, Allowance::KFactor(0.5))).unwrap();
    let want = PX + PI * (R + 0.5 * T) + 0.008;
    assert!((length(&u.body) - want).abs() < 1e-12);
}

/// Four flanges set back from the plate's corners, rectangular reliefs
/// beside their bends: a tray with open corners, which unfolds to the
/// plate less its cuts plus each flange's strip and keeps its volume at a
/// K-factor of a half.
#[test]
fn a_tray_of_four_flanges_unfolds_and_keeps_its_volume() {
    let b = plate();
    let (w, dep, len) = (0.001, 0.001, 0.008);
    let setback = R + T + dep + w + 0.0005;
    let relief = Relief::Rectangular {
        width: w,
        depth: dep,
    };
    let specs: Vec<EdgeFlange> = top_edges(&b)
        .into_iter()
        .map(|e| EdgeFlange {
            length: len,
            setbacks: [setback; 2],
            reliefs: [relief; 2],
            ..edge_flange(e)
        })
        .collect();
    let tray = flanged(&b, &specs);
    let mesh = tessellate(&tray, &MeshParams::new(1e-5, 0.3)).unwrap();
    assert!(mesh.faults.is_empty(), "{:?}", mesh.faults);
    let m = model(&tray);
    assert_eq!(m.flanges.len(), 5);
    assert_eq!(m.bends.len(), 4);
    assert!(m.is_tree());
    let u = unfold(K, &tray, &m, &about_the_plate(&m, Allowance::KFactor(0.5))).unwrap();
    let ba = FRAC_PI_2 * (R + 0.5 * T);
    let d = R + T;
    let mut area = PX * PY;
    for side in [PY, PX, PY, PX] {
        let span = side - 2.0 * setback;
        area += span * (ba + len) - span * d - 2.0 * w * (d + dep);
    }
    let volume = |b: &Body| mass(b, 1.0, &MassOptions::default()).unwrap().volume;
    let flat = volume(&u.body);
    assert!(
        (flat.value() - area * T).abs() <= 1e-15 + flat.bound(),
        "{flat:?} against {}",
        area * T
    );
    let folded = volume(&tray);
    assert!(
        (flat.value() - folded.value()).abs() <= flat.bound() + folded.bound(),
        "{flat:?} against {folded:?}"
    );
}

/// Trays with obround and tear reliefs, and set back on one end only.
#[test]
fn every_relief_makes_a_tray_that_unfolds() {
    let b = plate();
    for relief in [
        Relief::Obround {
            width: 0.0012,
            depth: 0.001,
        },
        Relief::Tear { width: 0.0005 },
    ] {
        let specs: Vec<EdgeFlange> = top_edges(&b)
            .into_iter()
            .map(|e| EdgeFlange {
                setbacks: [0.005; 2],
                reliefs: [relief; 2],
                ..edge_flange(e)
            })
            .collect();
        let tray = flanged(&b, &specs);
        let m = model(&tray);
        assert_eq!(m.bends.len(), 4, "{relief:?}");
        unfold(K, &tray, &m, &about_the_plate(&m, Allowance::KFactor(0.4))).unwrap();
    }
    // Set back from the edge's start only: its end runs to the plate's end.
    let e = top_edges(&b)[0];
    let one = EdgeFlange {
        setbacks: [0.006, 0.0],
        reliefs: [Relief::Tear { width: 0.0005 }, Relief::None],
        ..edge_flange(e)
    };
    let f = flanged(&b, &[one]);
    let m = model(&f);
    assert_eq!(m.bends.len(), 1);
    unfold(K, &f, &m, &about_the_plate(&m, Allowance::KFactor(0.4))).unwrap();
}

/// Every face's, edge's and vertex's name, sorted.
fn names(b: &Body) -> Vec<ryukei::name::Name> {
    let mut out = Vec::new();
    out.extend(b.faces().map(|f| b.face(f).unwrap().name));
    out.extend(b.edges().map(|e| b.edge(e).unwrap().name));
    out.extend(b.vertices().map(|v| b.vertex(v).unwrap().name));
    out.sort();
    out
}

/// A flange's radius, angle and length rename nothing; nor does the order
/// flanges are given in.
#[test]
fn resizing_a_flange_renames_nothing() {
    let b = plate();
    let e = top_edges(&b)[0];
    let spec = EdgeFlange {
        setbacks: [0.004, 0.003],
        reliefs: [Relief::Rectangular {
            width: 0.001,
            depth: 0.001,
        }; 2],
        ..edge_flange(e)
    };
    let before = names(&flanged(&b, &[spec]));
    for edit in [
        EdgeFlange {
            radius: 0.002,
            ..spec
        },
        EdgeFlange {
            angle: PI / 3.0,
            ..spec
        },
        EdgeFlange {
            length: 0.015,
            ..spec
        },
        EdgeFlange {
            setbacks: [0.006, 0.0025],
            ..spec
        },
    ] {
        assert_eq!(names(&flanged(&b, &[edit])), before, "{edit:?}");
    }
    let [x, _, w, _] = top_edges(&b);
    let (a, c) = (edge_flange(x), edge_flange(w));
    let one = flanged(&b, &[a, c]);
    let other = flanged(&b, &[c, a]);
    assert_eq!(
        ryukei::codec::encode_body(&one),
        ryukei::codec::encode_body(&other)
    );
}

/// A flange on a flange's free end: a channel's lip.
#[test]
fn a_flange_goes_on_a_flanges_end() {
    let b = plate();
    let l = flanged(&b, &[edge_flange(top_edges(&b)[0])]);
    // The upright's top edge on its inner side, facing -x: its end face is
    // at `z = T + R + 0.01`.
    let top = T + R + 0.01;
    let lip = edge_at(&l, Point3::new(PX - T, 0.5 * PY, top));
    let spec = EdgeFlange {
        length: 0.005,
        ..edge_flange(lip)
    };
    let c = flanged(&l, &[spec]);
    let m = model(&c);
    assert_eq!(m.bends.len(), 2);
    assert_eq!(m.flanges.len(), 3);
    unfold(K, &c, &m, &about_the_plate(&m, Allowance::KFactor(0.5))).unwrap();
}

/// Flanges meeting at a corner, a setback with no relief, two flanges
/// leaning over the plate into each other, and one leaning into an upright
/// made before it.
#[test]
fn flanges_that_cant_be_made_are_refused() {
    let b = plate();
    let [x, y, w, _] = top_edges(&b);
    let refusal =
        |b: &Body, specs: &[EdgeFlange]| match flange(K, b, specs, &SheetOptions::default()) {
            Err(Error::InvalidSheetMetal(e)) => e,
            other => panic!("expected a refusal, got {other:?}"),
        };
    assert!(matches!(
        refusal(&b, &[edge_flange(x), edge_flange(y)]),
        SheetMetalError::FlangesMeet { .. }
    ));
    let bare = EdgeFlange {
        setbacks: [0.005, 0.0],
        ..edge_flange(x)
    };
    assert!(matches!(
        refusal(&b, &[bare]),
        SheetMetalError::ReliefNeeded { edge, .. } if edge == x
    ));
    // Two leaning back over the plate cross above it.
    let lean = |e| EdgeFlange {
        angle: 5.0 * PI / 6.0,
        length: 0.03,
        ..edge_flange(e)
    };
    assert!(matches!(
        refusal(&b, &[lean(x), lean(w)]),
        SheetMetalError::FlangesMeet { .. }
    ));
    // One leaning back over the plate runs into an upright made before it,
    // 30 mm tall: it passes `x = 0.039` about 25 mm up.
    let upright = flanged(
        &b,
        &[EdgeFlange {
            length: 0.03,
            ..edge_flange(x)
        }],
    );
    let west = edge_at(&upright, Point3::new(0.0, 0.5 * PY, T));
    match flange(
        K,
        &upright,
        &[EdgeFlange {
            length: 0.06,
            ..lean(west)
        }],
        &SheetOptions::default(),
    ) {
        Err(Error::InvalidSheetMetal(SheetMetalError::NotSheetAfter { .. }))
        | Err(Error::InvalidBoolean(_)) => {}
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A flanged tray and a channel made of edge flanges unfold and refold to
/// what they were.
#[test]
fn flanged_parts_refold_to_what_was_unfolded() {
    let b = plate();
    let [x, y, w, z] = top_edges(&b);
    let relief = Relief::Rectangular {
        width: 0.001,
        depth: 0.001,
    };
    let tray: Vec<EdgeFlange> = [x, y, w, z]
        .into_iter()
        .map(|e| EdgeFlange {
            setbacks: [0.005; 2],
            reliefs: [relief; 2],
            ..edge_flange(e)
        })
        .collect();
    let channel = [
        EdgeFlange {
            angle: 2.0,
            ..edge_flange(x)
        },
        EdgeFlange {
            position: FlangePosition::BendOutside,
            ..edge_flange(w)
        },
    ];
    for specs in [&tray[..], &channel[..]] {
        let f = flanged(&b, specs);
        let m = model(&f);
        let spec = about_the_plate(&m, Allowance::KFactor(0.4));
        let u = unfold(K, &f, &m, &spec).unwrap();
        let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        same_shape(&f, &back, 1e-12);
        let again = unfold(K, &back, &model(&back), &spec).unwrap();
        same_shape(&u.body, &again.body, 1e-12);
    }
}

/// #1465: an L's web flanged at both its ends (each end cap's edge on the
/// web's inner side, ending on the L's bend line) builds in every
/// position, recognizes, unfolds and refolds to itself.
#[test]
fn tabs_on_a_bent_webs_ends_build_unfold_and_refold() {
    let l = strip(K, &[Leg::Run(0.02), turn(FRAC_PI_2), Leg::Run(0.02)], T, W);
    let ends = [
        edge_at(&l, Point3::new(0.01, T, 0.0)),
        edge_at(&l, Point3::new(0.01, T, W)),
    ];
    for position in [
        FlangePosition::MaterialInside,
        FlangePosition::MaterialOutside,
        FlangePosition::BendOutside,
    ] {
        let specs = ends.map(|e| EdgeFlange {
            position,
            length: 0.016,
            ..edge_flange(e)
        });
        let (out, _) = flange(K, &l, &specs, &SheetOptions::default())
            .unwrap_or_else(|e| panic!("{position:?}: {e:?}"));
        assert!(ryukei::check::check(&out).is_empty(), "{position:?}");
        let m = model(&out);
        assert_eq!((m.flanges.len(), m.bends.len()), (4, 3), "{position:?}");
        let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5)))
            .unwrap_or_else(|e| panic!("{position:?}: {e:?}"));
        let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default())
            .unwrap_or_else(|e| panic!("{position:?}: {e:?}"));
        same_shape(&back, &out, 1e-9);
    }
}

/// A tab bent outside on an L web's end (no trim, so no notch) unfolds:
/// the edge where its bend's end wall meets the L's bend's end wall moves
/// with the web, the flange both bends join. It refolds to itself.
#[test]
fn a_bend_outside_tab_beside_a_bend_unfolds_and_refolds() {
    let l = strip(K, &[Leg::Run(0.02), turn(FRAC_PI_2), Leg::Run(0.02)], T, W);
    let spec = EdgeFlange {
        position: FlangePosition::BendOutside,
        length: 0.016,
        ..edge_flange(edge_at(&l, Point3::new(0.01, T, 0.0)))
    };
    let (out, _) = flange(K, &l, &[spec], &SheetOptions::default()).unwrap();
    let m = model(&out);
    let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    assert!(ryukei::check::check(&u.body).is_empty());
    assert_eq!(u.pattern.loops.len(), 1);
    let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    same_shape(&back, &out, 1e-9);
}

/// A 200 × 150 mm plate `t` thick with square `notch`es at its corners,
/// `r` the inner radii of each side's bends: flanges on the walls `sides` marks (`+x`, `+y`,
/// `-x`, `-y`: 20 mm long on the first and third, 17 mm on the others),
/// with 16 mm returns, along the edges of their free ends facing the
/// plate, on those `returns` marks.
fn notched_tray(t: f64, r: [f64; 4], notch: f64, sides: [bool; 4], returns: [bool; 4]) -> Body {
    let (px, py) = (0.2, 0.15);
    let mut b = block(OpKey(1), px, py, t, &Rigid::IDENTITY).unwrap().0;
    for (i, (x, y)) in [(0.0, 0.0), (px, 0.0), (px, py), (0.0, py)]
        .into_iter()
        .enumerate()
    {
        let at = Rigid::translation(Vector3::new(x - notch, y - notch, -t));
        let key = 20 + i as u128;
        let cut = block(OpKey(key), 2.0 * notch, 2.0 * notch, 3.0 * t, &at)
            .unwrap()
            .0;
        let tool = Tool {
            key: ToolKey(key),
            body: &cut,
            place: Rigid::IDENTITY,
        };
        b = boolean(OpKey(key), BooleanOp::Subtract, &b, &[tool])
            .unwrap()
            .0;
    }
    // Each wall's middle, and the way into the plate from it.
    let walls = [
        (Point3::new(px, 0.5 * py, t), Vector3::new(-1.0, 0.0, 0.0)),
        (Point3::new(0.5 * px, py, t), Vector3::new(0.0, -1.0, 0.0)),
        (Point3::new(0.0, 0.5 * py, t), Vector3::new(1.0, 0.0, 0.0)),
        (Point3::new(0.5 * px, 0.0, t), Vector3::new(0.0, 1.0, 0.0)),
    ];
    let lengths = [0.02, 0.017, 0.02, 0.017];
    let spec = |edge, length, radius| EdgeFlange {
        length,
        measured: Measure::OuterMould,
        radius,
        ..edge_flange(edge)
    };
    let first: Vec<EdgeFlange> = (0..4)
        .filter(|&i| sides[i])
        .map(|i| spec(edge_at(&b, walls[i].0), lengths[i], r[i]))
        .collect();
    b = flanged(&b, &first);
    let second: Vec<EdgeFlange> = (0..4)
        .filter(|&i| returns[i])
        .map(|i| {
            let (p, inward) = walls[i];
            let tip = p + inward * t + Vector3::new(0.0, 0.0, lengths[i] - t);
            spec(edge_at(&b, tip), 0.016, r[i])
        })
        .collect();
    if !second.is_empty() {
        b = flange(OpKey(12), &b, &second, &SheetOptions::default())
            .unwrap()
            .0;
    }
    assert!(ryukei::check::check(&b).is_empty());
    b
}

/// #2282: a back flange whose end faces lie in the planes of the two side
/// flanges' outer faces, 1 mm behind them, is no sharp corner: its bend's
/// arcs end behind the side flanges, though their circles reach over them.
#[test]
fn a_flanges_ends_in_line_with_two_others_outer_faces_are_no_corners() {
    let (px, py, t, r) = (0.1, 0.08, 0.0015, 0.0015);
    let (y0, y1) = (0.0755, 0.0765);
    let mut b = block(OpKey(1), px, py, t, &Rigid::IDENTITY).unwrap().0;
    for (key, x) in [(20, -0.004), (21, px - 0.004)] {
        let at = Rigid::translation(Vector3::new(x, y0, -t));
        let cut = block(OpKey(key), 0.008, y1 - y0, 3.0 * t, &at).unwrap().0;
        let tool = Tool {
            key: ToolKey(key),
            body: &cut,
            place: Rigid::IDENTITY,
        };
        b = boolean(OpKey(key), BooleanOp::Subtract, &b, &[tool])
            .unwrap()
            .0;
    }
    let spec = |x, y, length| EdgeFlange {
        length,
        radius: r,
        ..edge_flange(edge_at(&b, Point3::new(x, y, t)))
    };
    let specs = [
        spec(px, 0.5 * y0, 0.028),
        spec(0.0, 0.5 * y0, 0.028),
        spec(0.5 * px, py, 0.048),
    ];
    let out = flanged(&b, &specs);
    let m = model(&out);
    assert_eq!((m.flanges.len(), m.bends.len()), (4, 3));
    let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    same_shape(&back, &out, 1e-9);
}

/// #2237: a corner notch's inner edge, where the end walls of two
/// flanges' bends meet, unfolds with the plate though one of those walls
/// runs on across a return's bend. The pattern is the plate less its
/// notches, each wall `reach` out from where its bend begins: `ba` and the
/// flange's straight, and the same again for a return. Whichever flange
/// is held still, the part refolds to itself.
#[test]
fn a_return_beside_a_flange_on_the_next_edge_unfolds_and_refolds() {
    let (px, py) = (0.2, 0.15);
    let all = [true; 4];
    let none = [false; 4];
    let ends = [true, false, true, false];
    for (t, r, notch, sides, returns) in [
        // The issue's own, and its table's rows.
        (
            0.002,
            0.002,
            0.005,
            [true, false, false, true],
            [true, false, false, false],
        ),
        (0.002, 0.002, 0.005, all, ends),
        (0.002, 0.002, 0.008, all, ends),
        (0.001, 0.001, 0.005, all, ends),
        (0.002, 0.002, 0.005, all, none),
        (0.002, 0.002, 0.005, ends, ends),
        // Returns on all four, which clear each other in a notch that
        // passes how far they reach in (16 mm).
        (0.002, 0.002, 0.018, all, all),
    ] {
        let case = format!("t {t} r {r} notch {notch} {sides:?} {returns:?}");
        let b = notched_tray(t, [r; 4], notch, sides, returns);
        let m = model(&b);
        let bends = sides.iter().chain(&returns).filter(|&&x| x).count();
        assert_eq!(m.bends.len(), bends, "{case}");
        let k = 0.35;
        let u = unfold(K, &b, &m, &about_the_plate(&m, Allowance::KFactor(k)))
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert!(ryukei::check::check(&u.body).is_empty(), "{case}");

        // Worked out by hand: how far each wall ends up from the plate's.
        let ba = FRAC_PI_2 * (r + k * t);
        let d = r + t;
        let out: Vec<f64> = (0..4)
            .map(|i| {
                let length = [0.02, 0.017, 0.02, 0.017][i];
                match (sides[i], returns[i]) {
                    (false, _) => 0.0,
                    (true, false) => -d + ba + (length - d),
                    (true, true) => -d + ba + (length - 2.0 * d) + ba + (0.016 - d),
                }
            })
            .collect();
        let (x0, x1, y0, y1) = (-out[2], px + out[0], -out[3], py + out[1]);
        let (nx, ny) = (px - notch, py - notch);
        let corners = [
            (notch, y0),
            (nx, y0),
            (nx, notch),
            (x1, notch),
            (x1, ny),
            (nx, ny),
            (nx, y1),
            (notch, y1),
            (notch, ny),
            (x0, ny),
            (x0, notch),
            (notch, notch),
        ];
        let area = px * py - 4.0 * notch * notch
            + (py - 2.0 * notch) * (out[0] + out[2])
            + (px - 2.0 * notch) * (out[1] + out[3]);
        assert_eq!(u.pattern.loops.len(), 1, "{case}");
        assert_eq!(u.pattern.bend_lines.len(), bends, "{case}");
        let outline = &u.pattern.loops[0];
        assert!(
            (outline.area() - area).abs() < 1e-12,
            "{case}: {} against {area}",
            outline.area()
        );
        let ends: Vec<Point3> = outline
            .segments
            .iter()
            .map(|s| {
                let q = s.curve.point(s.t0);
                u.pattern.frame.to_world(q.x, q.y, 0.0)
            })
            .collect();
        for (x, y) in corners {
            assert!(
                ends.iter()
                    .any(|q| (q.x - x).abs() < 1e-12 && (q.y - y).abs() < 1e-12),
                "{case}: no corner at {x}, {y} among {ends:?}"
            );
        }
        for q in &ends {
            assert!(
                x0 - 1e-12 < q.x && q.x < x1 + 1e-12 && y0 - 1e-12 < q.y && q.y < y1 + 1e-12,
                "{case}: {q:?}"
            );
        }

        for f in &m.flanges {
            let spec = UnfoldSpec {
                fixed: Some(f.sides[0].faces[0]),
                ..UnfoldSpec::all(Allowance::KFactor(k))
            };
            let u = unfold(K, &b, &m, &spec).unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert!((u.pattern.loops[0].area() - area).abs() < 1e-12, "{case}");
            let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default())
                .unwrap_or_else(|e| panic!("{case}: refold {e:?}"));
            same_shape(&b, &back, 1e-9);
        }
    }
}

/// #2249: at a 4 mm notch in 1.5 mm sheet, a 3 mm bend's end is welded to
/// the plate beside it (#2243) and has no flat, but left folded it holds
/// no other bend back. Every choice of the other bends unfolds, whichever
/// flange is held still, and refolds to the part.
#[test]
fn bends_unfold_beside_a_blocked_bend_left_folded() {
    let (px, t, k) = (0.2, 0.0015, 0.35);
    let (r, tight, notch) = (0.002, 0.003, 0.004);
    for (sides, returns) in [
        // The issue's own corner, and the blocked bend with its neighbour
        // on either side of it.
        ([true, true, false, true], [false; 4]),
        ([true, true, true, true], [false; 4]),
        // A neighbour's wall running on across its return's bend.
        ([true, true, true, true], [true, false, true, false]),
    ] {
        let b = notched_tray(t, [r, tight, r, tight], notch, sides, returns);
        let m = model(&b);
        let free: Vec<_> = m.bends.iter().filter(|o| o.radius < 0.0025).collect();
        assert_eq!(
            free.len(),
            [0, 2].iter().filter(|&&i| sides[i]).count() + returns.iter().filter(|&&x| x).count()
        );
        let plate = about_the_plate(&m, Allowance::KFactor(k)).fixed;
        for chosen in 1..1usize << free.len() {
            let bends: Vec<_> = (0..free.len())
                .filter(|i| chosen >> i & 1 == 1)
                .map(|i| free[i])
                .collect();
            let case = format!("{sides:?} {returns:?} {chosen:b}");
            let names: Vec<_> = bends.iter().map(|o| o.name).collect();
            for fixed in std::iter::once(plate).chain(
                m.flanges
                    .iter()
                    .map(|f| Some(f.sides[0].faces[0]))
                    .filter(|&f| f != plate),
            ) {
                let spec = UnfoldSpec {
                    fixed,
                    bends: Some(names.clone()),
                    ..UnfoldSpec::all(Allowance::KFactor(k))
                };
                let u = unfold(K, &b, &m, &spec).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                assert!(ryukei::check::check(&u.body).is_empty(), "{case}");
                assert!(
                    ryukei::check::check_intersections(&u.body).is_empty(),
                    "{case}"
                );
                let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default())
                    .unwrap_or_else(|e| panic!("{case}: refold {e:?}"));
                same_shape(&b, &back, 1e-9);
                if fixed != plate {
                    continue;
                }

                // By hand, about the plate: all that stands between the
                // notches, up to the 17 mm flanges' tips, stays where it
                // was, the notches' corners and the blocked bends with
                // their flanges. The returns' plates are above that.
                let mut still = 0;
                for v in b.vertices() {
                    let v = b.vertex(v).unwrap();
                    let p = v.point;
                    if p.x < notch - 1e-9 || p.x > px - notch + 1e-9 || p.z > 0.0175 {
                        continue;
                    }
                    let Some(ryukei::topo::EntityId::Vertex(w)) = u.body.by_name(v.name) else {
                        panic!("{case}: a vertex is gone");
                    };
                    let to = u.body.vertex(w).unwrap().point;
                    assert!(to.distance(p) < 1e-12, "{case}: {p:?} went to {to:?}");
                    still += 1;
                }
                assert!(still >= 8 + 2 * 8, "{case}: {still}");
            }
        }
    }
}

use ryukei::sheet_metal::{Form, FormShape, FormSpec, form, recognize_with};

fn form_at(key: u128, x: f64, y: f64, up: bool, shape: FormShape) -> FormSpec {
    FormSpec {
        key: ryukei::name::Name::from_u128(key),
        frame: Frame::new(
            Point3::new(x, y, T),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain: Vec::new(),
        open: Vec::new(),
    }
}

/// The faces each form made, from the journal's `Placed` events.
fn forms_of(j: &ryukei::name::Journal, specs: &[FormSpec]) -> Vec<Form> {
    specs
        .iter()
        .map(|s| {
            let mut faces: Vec<_> = j
                .events()
                .iter()
                .filter_map(|e| match e {
                    ryukei::name::Event::Placed { tool, to, .. } if tool.0 == s.key.to_u128() => {
                        Some(*to)
                    }
                    _ => None,
                })
                .collect();
            faces.sort();
            faces.dedup();
            Form {
                name: s.key,
                faces,
                open: Vec::new(),
            }
        })
        .collect()
}

const DIMPLE: FormShape = FormShape::Dimple {
    diameter: 0.008,
    depth: 0.0015,
    angle: FRAC_PI_2,
    hole: None,
};

#[test]
fn dimples_and_bridges_press_into_a_plate_that_stays_sheet_metal() {
    let b = plate();
    let specs = [
        form_at(1, 0.009, 0.015, false, DIMPLE),
        form_at(
            2,
            0.026,
            0.015,
            true,
            FormShape::LancedBridge {
                length: 0.016,
                width: 0.006,
                height: 0.004,
                run: 0.004,
                kerf: 0.0001,
                open: None,
            },
        ),
    ];
    let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[]).unwrap();
    assert!(ryukei::check::check(&out).is_empty());
    assert!(ryukei::check::check_intersections(&out).is_empty());
    let forms = forms_of(&j, &specs);
    assert!(forms.iter().all(|f| !f.faces.is_empty()));
    let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
    assert_eq!((m.flanges.len(), m.forms.len()), (1, 2));
    let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    assert_eq!(u.pattern.loops.len(), 1);
    let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    same_shape(&back, &out, 1e-9);
}

#[test]
fn forms_that_meet_or_leave_their_flange_are_refused() {
    let b = plate();
    let meet = [
        form_at(1, 0.012, 0.015, false, DIMPLE),
        form_at(2, 0.016, 0.015, false, DIMPLE),
    ];
    assert!(matches!(
        form(K, &b, &meet, &SheetOptions::default(), &[]),
        Err(Error::InvalidSheetMetal(SheetMetalError::FormsMeet { .. }))
    ));
    let off = [form_at(1, 0.001, 0.015, false, DIMPLE)];
    assert!(matches!(
        form(K, &b, &off, &SheetOptions::default(), &[]),
        Err(Error::InvalidSheetMetal(
            SheetMetalError::FormOffFlange { .. }
        ))
    ));
}

/// A pressed form's solid is the plate less its footprint plus its
/// piece, and a deeper or taller form renames no face the shallower one
/// had.
#[test]
fn a_forms_volume_is_the_plate_less_its_footprint_plus_its_piece_and_sizes_rename_nothing() {
    let b = plate();
    let vol = |x: &Body| {
        mass(x, 1.0, &MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    let names = |x: &Body| {
        x.faces()
            .map(|f| x.face(f).unwrap().name)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let shapes = [
        (louvre(Side::Left, 0.003), louvre(Side::Left, 0.0035)),
        (
            one_sided(Side::Right, 0.003),
            one_sided(Side::Right, 0.0035),
        ),
        (
            COLLAR,
            FormShape::ExtrudedHole {
                diameter: 0.004,
                height: 0.0035,
            },
        ),
        (
            FormShape::Dimple {
                diameter: 0.008,
                depth: 0.0015,
                angle: FRAC_PI_2,
                hole: Some(0.002),
            },
            FormShape::Dimple {
                diameter: 0.008,
                depth: 0.002,
                angle: FRAC_PI_2,
                hole: Some(0.002),
            },
        ),
        (
            FormShape::LancedBridge {
                length: 0.018,
                width: 0.006,
                height: 0.004,
                run: 0.004,
                kerf: 0.0001,
                open: None,
            },
            FormShape::LancedBridge {
                length: 0.018,
                width: 0.006,
                height: 0.005,
                run: 0.004,
                kerf: 0.0001,
                open: None,
            },
        ),
    ];
    for (shape, deeper) in shapes {
        let s = form_at(1, 0.02, 0.015, true, shape);
        let (out, _) = form(
            K,
            &b,
            std::slice::from_ref(&s),
            &SheetOptions::default(),
            &[],
        )
        .unwrap();
        let (piece, cut, _) = ryukei::sheet_metal::form_tools(&s, T).unwrap();
        // The cut is 3 t high: its footprint times t is a third of it.
        let footprint = vol(&cut) / 3.0;
        let want = vol(&b) - footprint + vol(&piece);
        assert!(
            (vol(&out) - want).abs() < 1e-12,
            "{shape:?}: {} {}",
            vol(&out),
            want
        );
        let (out2, _) = form(
            K,
            &b,
            &[form_at(1, 0.02, 0.015, true, deeper)],
            &SheetOptions::default(),
            &[],
        )
        .unwrap();
        assert_eq!(names(&out), names(&out2), "{shape:?}");
    }
}

#[test]
fn a_flange_beside_a_form_keeps_it() {
    let b = plate();
    let s = form_at(1, 0.012, 0.015, false, DIMPLE);
    let (formed, j) = form(
        K,
        &b,
        std::slice::from_ref(&s),
        &SheetOptions::default(),
        &[],
    )
    .unwrap();
    let forms = forms_of(&j, &[s]);
    let e = top_edges(&formed)[0];
    let (out, j2) = ryukei::sheet_metal::flange_with(
        OpKey(12),
        &formed,
        &[edge_flange(e)],
        &SheetOptions::default(),
        &forms,
    )
    .unwrap();
    let forms: Vec<Form> = forms
        .iter()
        .map(|x| ryukei::sheet_metal::form_renamed(x, &j2))
        .collect();
    let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
    assert_eq!((m.flanges.len(), m.bends.len(), m.forms.len()), (2, 1, 1));
}

use ryukei::sheet_metal::OpenSide as Side;

fn louvre(open: Side, height: f64) -> FormShape {
    FormShape::Louvre {
        length: 0.012,
        width: 0.005,
        height,
        kerf: 0.0001,
        open,
    }
}

fn one_sided(open: Side, height: f64) -> FormShape {
    FormShape::LancedBridge {
        length: 0.012,
        width: 0.005,
        height,
        run: 0.003,
        kerf: 0.0001,
        open: Some(open),
    }
}

const COLLAR: FormShape = FormShape::ExtrudedHole {
    diameter: 0.004,
    height: 0.003,
};

#[test]
fn louvres_one_sided_bridges_and_extruded_holes_press_recognize_unfold_and_refold() {
    let b = plate();
    let mut shapes = vec![COLLAR];
    for side in [Side::Left, Side::Right] {
        shapes.push(louvre(side, 0.003));
        shapes.push(one_sided(side, 0.003));
    }
    for shape in shapes {
        for up in [true, false] {
            let specs = [form_at(1, 0.02, 0.015, up, shape)];
            let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[])
                .unwrap_or_else(|e| panic!("{shape:?} {up}: {e:?}"));
            assert!(ryukei::check::check(&out).is_empty(), "{shape:?} {up}");
            assert!(
                ryukei::check::check_intersections(&out).is_empty(),
                "{shape:?} {up}"
            );
            let forms = forms_of(&j, &specs);
            assert!(!forms[0].faces.is_empty());
            let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
            assert_eq!((m.flanges.len(), m.forms.len()), (1, 1), "{shape:?} {up}");
            let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
            // The outline alone: a rim is no hole, and a collar's hole is
            // its own (its pilot is a mark, ryucad's).
            assert_eq!(u.pattern.loops.len(), 1, "{shape:?} {up}");
            let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
            same_shape(&back, &out, 1e-9);
        }
    }
}

fn big_plate() -> Body {
    block(OpKey(1), 0.12, 0.08, T, &Rigid::IDENTITY).unwrap().0
}

/// Each new kind: a bead along `bend_chain()` from (30, 20) mm, round
/// 5 × 1.5 and flat 10 × 1.5 mm; an offset 2 mm with a 2 mm run and a
/// flanged cut-out 3 mm, each round the 30 × 20 mm rounded rectangle
/// about (60, 40) mm.
fn path_forms() -> Vec<FormSpec> {
    use ryukei::sheet_metal::BeadProfile::{Flat, Round};
    let with = |x: f64, y: f64, chain: Vec<ryukei::sweep::Segment>, shape| FormSpec {
        chain,
        ..form_at(1, x, y, true, shape)
    };
    vec![
        with(
            0.03,
            0.02,
            bend_chain(),
            FormShape::Bead {
                width: 0.005,
                depth: 0.0015,
                profile: Round,
                ends: [ryukei::sheet_metal::BeadEnd::Round; 2],
            },
        ),
        with(
            0.03,
            0.02,
            bend_chain(),
            FormShape::Bead {
                width: 0.010,
                depth: 0.0015,
                profile: Flat,
                ends: [ryukei::sheet_metal::BeadEnd::Round; 2],
            },
        ),
        with(
            0.06,
            0.04,
            rounded_rect(0.0, 0.0, 0.03, 0.02, 0.005),
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
        ),
        with(
            0.06,
            0.04,
            rounded_rect(0.0, 0.0, 0.03, 0.02, 0.005),
            FormShape::FlangedCutout { height: 0.003 },
        ),
    ]
}

/// A 30 mm line, a 20 mm-radius left turn and a 20 mm line from the
/// frame's origin along its x (as `form/tests.rs`' `bend_chain`).
fn bend_chain() -> Vec<ryukei::sweep::Segment> {
    vec![
        seg_line(1, (0.0, 0.0), (0.03, 0.0)),
        seg_arc(2, (0.03, 0.02), 0.02, -FRAC_PI_2, 0.0),
        seg_line(3, (0.05, 0.02), (0.05, 0.04)),
    ]
}

/// A counterclockwise rounded rectangle `w` × `h` about `(cx, cy)`, its
/// corners `rc`.
fn rounded_rect(cx: f64, cy: f64, w: f64, h: f64, rc: f64) -> Vec<ryukei::sweep::Segment> {
    let (x0, x1, y0, y1) = (cx - 0.5 * w, cx + 0.5 * w, cy - 0.5 * h, cy + 0.5 * h);
    vec![
        seg_line(10, (x0 + rc, y0), (x1 - rc, y0)),
        seg_arc(11, (x1 - rc, y0 + rc), rc, -FRAC_PI_2, 0.0),
        seg_line(12, (x1, y0 + rc), (x1, y1 - rc)),
        seg_arc(13, (x1 - rc, y1 - rc), rc, 0.0, FRAC_PI_2),
        seg_line(14, (x1 - rc, y1), (x0 + rc, y1)),
        seg_arc(15, (x0 + rc, y1 - rc), rc, FRAC_PI_2, PI),
        seg_line(16, (x0, y1 - rc), (x0, y0 + rc)),
        seg_arc(17, (x0 + rc, y0 + rc), rc, PI, 1.5 * PI),
    ]
}

fn seg_line(k: u128, a: (f64, f64), b: (f64, f64)) -> ryukei::sweep::Segment {
    use ryukei::geom::{Curve2, Line2, Point2};
    let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
    ryukei::sweep::Segment {
        key: ryukei::sweep::SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    }
}

/// A counterclockwise arc about `c` from angle `a0` to `a1`.
fn seg_arc(k: u128, c: (f64, f64), rho: f64, a0: f64, a1: f64) -> ryukei::sweep::Segment {
    use ryukei::geom::{Circle2, Curve2, Frame2, Point2, Vector2};
    let (s, co) = ryukei::math::sin_cos(a0);
    let frame = Frame2::new(Point2::new(c.0, c.1), Vector2::new(co, s), true).unwrap();
    ryukei::sweep::Segment {
        key: ryukei::sweep::SegmentKey(k),
        curve: Curve2::Circle2(Circle2::new(frame, rho).unwrap()),
        t0: 0.0,
        t1: a1 - a0,
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore)]
fn beads_offsets_and_flanged_cutouts_press_recognize_unfold_and_refold() {
    let b = big_plate();
    for mut s in path_forms() {
        for up in [true, false] {
            s.up = up;
            let specs = [s.clone()];
            let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[])
                .unwrap_or_else(|e| panic!("{:?} {up}: {e:?}", s.shape));
            assert!(ryukei::check::check(&out).is_empty(), "{:?} {up}", s.shape);
            let forms = forms_of(&j, &specs);
            let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
            assert_eq!(
                (m.flanges.len(), m.forms.len()),
                (1, 1),
                "{:?} {up}",
                s.shape
            );
            let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
            assert_eq!(u.pattern.loops.len(), 1, "{:?} {up}", s.shape);
            let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
            same_shape(&back, &out, 1e-9);
        }
    }
}

/// A path or region form's solid is the plate less its footprint plus its
/// piece, and a deeper or taller one renames no face the other had.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn path_forms_volumes_are_the_plate_less_their_footprints_and_sizes_rename_nothing() {
    use ryukei::sheet_metal::BeadProfile::Round;
    let b = big_plate();
    let vol = |x: &Body| {
        mass(x, 1.0, &MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    let names = |x: &Body| {
        x.faces()
            .map(|f| x.face(f).unwrap().name)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let forms = path_forms();
    let deeper = [
        FormShape::Bead {
            width: 0.005,
            depth: 0.002,
            profile: Round,
            ends: [ryukei::sheet_metal::BeadEnd::Round; 2],
        },
        FormShape::Offset {
            height: 0.0025,
            run: 0.002,
        },
        FormShape::FlangedCutout { height: 0.0035 },
    ];
    for (s, other) in [&forms[0], &forms[2], &forms[3]].into_iter().zip(deeper) {
        let (out, _) = form(
            K,
            &b,
            std::slice::from_ref(s),
            &SheetOptions::default(),
            &[],
        )
        .unwrap();
        let (piece, cut, _) = ryukei::sheet_metal::form_tools(s, T).unwrap();
        let want = vol(&b) - vol(&cut) / 3.0 + vol(&piece);
        assert!(
            (vol(&out) - want).abs() < 1e-12,
            "{:?}: {} {}",
            s.shape,
            vol(&out),
            want
        );
        let s2 = FormSpec {
            shape: other,
            ..s.clone()
        };
        let (out2, _) = form(K, &b, &[s2], &SheetOptions::default(), &[]).unwrap();
        assert_eq!(names(&out), names(&out2), "{:?}", s.shape);
    }
}

use ryukei::sheet_metal::BeadEnd;

/// A 5 × 1.5 mm round (10 × 1.5 flat) bead at y = 40 mm on the 120 × 80
/// plate, along `chain` (from the frame at the plate's `x = 0` edge).
fn edge_bead(
    profile: ryukei::sheet_metal::BeadProfile,
    ends: [BeadEnd; 2],
    up: bool,
    chain: Vec<ryukei::sweep::Segment>,
) -> FormSpec {
    let width = match profile {
        ryukei::sheet_metal::BeadProfile::Round => 0.005,
        ryukei::sheet_metal::BeadProfile::Flat => 0.010,
    };
    FormSpec {
        chain,
        ..form_at(
            1,
            0.0,
            0.04,
            up,
            FormShape::Bead {
                width,
                depth: 0.0015,
                profile,
                ends,
            },
        )
    }
}

/// An offset strip 40 × 20 mm along the plate's `y = 0` edge, open
/// along it, its far corners 5 mm.
fn edge_strip(up: bool) -> FormSpec {
    let (x0, x1, h, rc) = (0.04, 0.08, 0.02, 0.005);
    FormSpec {
        chain: vec![
            seg_line(10, (x0, 0.0), (x1, 0.0)),
            seg_line(11, (x1, 0.0), (x1, h - rc)),
            seg_arc(12, (x1 - rc, h - rc), rc, 0.0, FRAC_PI_2),
            seg_line(13, (x1 - rc, h), (x0 + rc, h)),
            seg_arc(14, (x0 + rc, h - rc), rc, FRAC_PI_2, PI),
            seg_line(15, (x0, h - rc), (x0, 0.0)),
        ],
        open: vec![0],
        ..form_at(
            1,
            0.0,
            0.0,
            up,
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
        )
    }
}

/// The plate's `x = 0` wall: its one planar face whose outward normal is
/// `-x`.
fn x0_wall(b: &Body) -> ryukei::name::Name {
    b.faces()
        .find(|&f| {
            let face = b.face(f).unwrap();
            match b.surface(face.surface) {
                Some(Surface::Plane(p)) => {
                    let n = p.frame().z().get();
                    let n = if face.sense == ryukei::topo::Sense::Reversed {
                        n * -1.0
                    } else {
                        n
                    };
                    n.x < -0.5
                }
                _ => false,
            }
        })
        .map(|f| b.face(f).unwrap().name)
        .unwrap()
}

#[test]
fn an_open_end_off_its_wall_is_refused_at_once_naming_the_nearest_wall() {
    use BeadEnd::{Open, Round};
    use ryukei::sheet_metal::BeadProfile::Round as R;
    let b = big_plate();
    let wall = x0_wall(&b);
    for chain in [
        // 10 mm in from the wall.
        vec![seg_line(1, (0.01, 0.0), (0.03, 0.0))],
        // On the wall but not square to it.
        vec![seg_line(1, (0.0, 0.0), (0.03, 0.01))],
    ] {
        let s = edge_bead(R, [Open, Round], true, chain);
        let at = std::time::Instant::now();
        let e = form(K, &b, &[s], &SheetOptions::default(), &[]).unwrap_err();
        assert!(
            at.elapsed().as_secs_f64() < 1.0,
            "built tools before refusing"
        );
        match e {
            Error::InvalidSheetMetal(SheetMetalError::FormOffFlange { face, .. }) => {
                assert_eq!(face, wall)
            }
            other => panic!("{other:?}"),
        }
    }
    // A strip whose open stretch is 10 mm off the `y = 0` wall.
    let mut s = edge_strip(true);
    s.frame = form_at(1, 0.0, 0.01, true, DIMPLE).frame;
    assert!(matches!(
        form(K, &b, &[s], &SheetOptions::default(), &[]),
        Err(Error::InvalidSheetMetal(
            SheetMetalError::FormOffFlange { .. }
        ))
    ));
}

/// The forms `specs` made, as `form` reads them (its faces placed, its
/// open faces merged into a wall).
fn made(j: &ryukei::name::Journal, specs: &[FormSpec], out: &Body) -> Vec<Form> {
    ryukei::sheet_metal::forms_made(out, j, specs)
}

#[test]
fn a_strips_open_face_is_the_wall_the_union_merged_its_ends_into() {
    let b = big_plate();
    let specs = [edge_strip(true)];
    let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[]).unwrap();
    let f = made(&j, &specs, &out).remove(0);
    assert_eq!(f.open.len(), 1, "{f:?}");
    // The open face is a plane square to the plate, at y = 0.
    let Some(EntityId::Face(w)) = out.by_name(f.open[0]) else {
        panic!("no face");
    };
    let Some(Surface::Plane(p)) = out.surface(out.face(w).unwrap().surface) else {
        panic!("not a plane");
    };
    assert!(p.frame().z().get().z.abs() < 1e-12);
    assert!(p.frame().origin().y.abs() < 1e-12);
    // Recognition reads it as its flange's wall.
    let m = recognize_with(&out, &SheetOptions::default(), std::slice::from_ref(&f)).unwrap();
    assert_eq!((m.flanges.len(), m.forms.len()), (1, 1));
    assert_eq!(m.forms[0].open, f.open);
    assert!(m.flanges[0].faces.contains(&f.open[0]));
    // A closed form has none.
    let specs = [form_at(1, 0.06, 0.04, true, DIMPLE)];
    let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[]).unwrap();
    assert!(made(&j, &specs, &out)[0].open.is_empty());
}

#[test]
fn a_strip_along_an_edge_unfolds_to_the_blank_with_its_straight_edge() {
    let b = big_plate();
    for up in [true, false] {
        let specs = [edge_strip(up)];
        let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[]).unwrap();
        let forms = made(&j, &specs, &out);
        let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
        let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
        assert_eq!(u.pattern.loops.len(), 1, "{up}");
        // The blank: 120 × 80 mm, its edge straight across the mouth.
        assert!(
            (u.pattern.loops[0].area() - 0.12 * 0.08).abs() < 1e-12,
            "{up}"
        );
        assert!(
            u.pattern.loops[0]
                .segments
                .iter()
                .any(|s| s.edge == forms[0].open[0])
        );
        let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        same_shape(&back, &out, 1e-9);
    }
}

#[test]
fn could_open_names_a_closed_end_or_line_on_a_wall() {
    use BeadEnd::Round;
    use ryukei::sheet_metal::BeadProfile::Round as R;
    use ryukei::sheet_metal::{CouldOpen, could_open};
    let b = big_plate();
    let o = SheetOptions::default();
    // A round-ended bead starting on the x = 0 wall, square to it.
    let s = edge_bead(
        R,
        [Round, Round],
        true,
        vec![seg_line(1, (0.0, 0.0), (0.03, 0.0))],
    );
    assert_eq!(could_open(&b, &s, &o, &[]).unwrap().ends, [true, false]);
    // The strip with nothing open: its line on the y = 0 wall.
    let s = FormSpec {
        open: Vec::new(),
        ..edge_strip(true)
    };
    assert_eq!(could_open(&b, &s, &o, &[]).unwrap().stretches, vec![0]);
    // A dimple: nothing.
    assert_eq!(
        could_open(&b, &form_at(1, 0.06, 0.04, true, DIMPLE), &o, &[]).unwrap(),
        CouldOpen::default()
    );
}

/// Presses `s` into the 120 × 80 plate; recognizes, unfolds to one
/// outline of the blank (9600 mm²) and refolds to the same shape.
fn press_flat_refold(s: FormSpec) {
    let b = big_plate();
    let specs = [s];
    let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[])
        .unwrap_or_else(|e| panic!("{:?}: {e:?}", specs[0].shape));
    assert!(
        ryukei::check::check(&out).is_empty(),
        "{:?}",
        specs[0].shape
    );
    let forms = made(&j, &specs, &out);
    assert!(!forms[0].open.is_empty());
    let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
    assert_eq!((m.flanges.len(), m.forms.len()), (1, 1));
    let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    assert_eq!(u.pattern.loops.len(), 1, "{:?}", specs[0].shape);
    assert!((u.pattern.loops[0].area() - 0.12 * 0.08).abs() < 1e-12);
    let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    same_shape(&back, &out, 1e-9);
}

#[test]
fn beads_open_at_both_ends_across_the_plate_and_round_a_corner() {
    use BeadEnd::Open;
    use ryukei::sheet_metal::BeadProfile::{Flat, Round};
    for up in [true, false] {
        for p in [Round, Flat] {
            press_flat_refold(edge_bead(
                p,
                [Open, Open],
                up,
                vec![seg_line(1, (0.0, 0.0), (0.12, 0.0))],
            ));
        }
    }
    // From the x = 0 wall round a 20 mm turn to the y = 80 wall.
    press_flat_refold(edge_bead(
        Round,
        [Open, Open],
        true,
        vec![
            seg_line(1, (0.0, 0.0), (0.03, 0.0)),
            seg_arc(2, (0.03, 0.02), 0.02, -FRAC_PI_2, 0.0),
            seg_line(3, (0.05, 0.02), (0.05, 0.04)),
        ],
    ));
}

#[test]
fn offsets_open_along_an_edge_up_and_down() {
    for up in [true, false] {
        press_flat_refold(edge_strip(up));
    }
}

#[test]
fn a_bead_open_at_one_end_and_round_at_the_other() {
    use BeadEnd::{Open, Round};
    use ryukei::sheet_metal::BeadProfile::{Flat, Round as R};
    for (p, up) in [(R, true), (Flat, false)] {
        press_flat_refold(edge_bead(
            p,
            [Open, Round],
            up,
            vec![seg_line(1, (0.0, 0.0), (0.03, 0.0))],
        ));
    }
    // And the other way round: open at its end.
    press_flat_refold(edge_bead(
        R,
        [Round, Open],
        true,
        vec![seg_line(1, (0.09, 0.0), (0.12, 0.0))],
    ));
}

/// Changing a bead's start from round to open renames no face of its far
/// cap, and no face along its sweep but its leads (which the union with
/// a cap merges, and which merge into the plate's side when pressed).
#[test]
fn one_ends_kind_renames_nothing_at_the_other_or_along_the_sweep() {
    use BeadEnd::{Open, Round};
    use ryukei::sheet_metal::BeadProfile::Round as R;
    use std::collections::BTreeSet;
    let names = |ends| {
        let s = edge_bead(R, ends, true, vec![seg_line(1, (0.01, 0.0), (0.04, 0.0))]);
        let (piece, _, _) = ryukei::sheet_metal::form_tools(&s, T).unwrap();
        let (mut far, mut along) = (BTreeSet::new(), BTreeSet::new());
        for f in piece.faces() {
            let face = piece.face(f).unwrap();
            let xs: Vec<Point3> = piece
                .face_loops(f)
                .flat_map(|l| piece.loop_fins(l).collect::<Vec<_>>())
                .map(|fin| piece.vertex(piece.fin_start(fin).unwrap()).unwrap().point)
                .collect();
            // A lead: a plane in the sheet's top or bottom.
            let lead = matches!(piece.surface(face.surface), Some(Surface::Plane(_)))
                && xs
                    .iter()
                    .all(|p| (p.z - T).abs() < 1e-12 || p.z.abs() < 1e-12);
            if xs.iter().all(|p| p.x >= 0.04 - 1e-9) {
                far.insert(face.name);
            } else if !lead
                && xs.iter().any(|p| p.x <= 0.01 + 1e-9)
                && xs.iter().any(|p| p.x >= 0.04 - 1e-9)
            {
                along.insert(face.name);
            }
        }
        (far, along)
    };
    let (rr_far, rr_along) = names([Round, Round]);
    let (or_far, or_along) = names([Open, Round]);
    assert!(!rr_far.is_empty());
    assert_eq!(rr_far, or_far);
    assert_eq!(rr_along, or_along);
}

/// Presses `s` (a bead closed at both ends, inside the plate) into the
/// 120 × 80 plate; recognizes one flange with its form, unfolds to the
/// blank's one outline (9600 mm²) and refolds to the same shape.
fn press_closed_refold(s: FormSpec) {
    let b = big_plate();
    let specs = [s];
    let (out, j) = form(K, &b, &specs, &SheetOptions::default(), &[])
        .unwrap_or_else(|e| panic!("{:?}: {e:?}", specs[0].shape));
    assert!(
        ryukei::check::check(&out).is_empty(),
        "{:?}",
        specs[0].shape
    );
    let forms = made(&j, &specs, &out);
    assert!(forms[0].open.is_empty());
    let m = recognize_with(&out, &SheetOptions::default(), &forms).unwrap();
    assert_eq!((m.flanges.len(), m.forms.len()), (1, 1));
    let u = unfold(K, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    assert_eq!(u.pattern.loops.len(), 1, "{:?}", specs[0].shape);
    assert!((u.pattern.loops[0].area() - 0.12 * 0.08).abs() < 1e-12);
    let (back, _) = refold(K, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    same_shape(&back, &out, 1e-9);
}

/// #1509 in the kernel: a flat bead square at its start and ramped at
/// 45 deg at its end, standing up and down, and a round bead square at
/// both; each recognized as one flange with its form, unfolded to one
/// outline with no hole, and refolded to itself.
#[test]
fn square_and_ramp_ended_beads_recognize_unfold_and_refold() {
    use BeadEnd::{Ramp, Square};
    use ryukei::sheet_metal::BeadProfile::{Flat, Round};
    let run = 0.0015;
    for (p, ends, up) in [
        (Flat, [Square, Ramp { run }], true),
        (Flat, [Square, Ramp { run }], false),
        (Round, [Square, Square], true),
    ] {
        press_closed_refold(edge_bead(
            p,
            ends,
            up,
            vec![seg_line(1, (0.03, 0.0), (0.09, 0.0))],
        ));
    }
}

/// Changing a bead's end from square to ramp renames no face of its
/// square start.
#[test]
fn one_ends_kind_changed_renames_nothing_at_the_square_start() {
    use BeadEnd::{Ramp, Square};
    use ryukei::sheet_metal::BeadProfile::Flat;
    use std::collections::BTreeSet;
    let names = |ends| {
        let s = edge_bead(
            Flat,
            ends,
            true,
            vec![seg_line(1, (0.03, 0.0), (0.06, 0.0))],
        );
        let (piece, _, _) = ryukei::sheet_metal::form_tools(&s, T).unwrap();
        let mut start = BTreeSet::new();
        for f in piece.faces() {
            let face = piece.face(f).unwrap();
            let at_start = piece
                .face_loops(f)
                .flat_map(|l| piece.loop_fins(l).collect::<Vec<_>>())
                .map(|fin| piece.vertex(piece.fin_start(fin).unwrap()).unwrap().point)
                .all(|p| p.x <= 0.03 + 1e-9);
            if at_start {
                start.insert(face.name);
            }
        }
        start
    };
    let a = names([Square, Square]);
    let b = names([Square, Ramp { run: 0.0015 }]);
    assert!(a.len() >= 4, "{a:?}");
    assert_eq!(a, b);
}

/// #2243: a chamfer, or a notch shallower than the bend, at the end of a
/// flanged edge leaves plate beside the bend's end, welded to it: no flat
/// exists, and unfold says so, naming the plate's wall. Set back there
/// with a relief it unfolds, to the area worked out by hand; so does a
/// partial unfold that leaves the bend folded.
#[test]
fn plate_beside_a_bends_end_blocks_its_unfold_until_relieved() {
    let (px, py, k) = (0.2, 0.15, 0.35);
    // The front edge ends at `x1`; `corner` is what the plate has past it.
    let chamfer = |c: f64| (px - c, vec![(px, c)], 0.5 * c * c);
    let notch = |n: f64| (px - n, vec![(px - n, n), (px, n)], n * n);
    for (t, r, (x1, corner, gone), blocked) in [
        (0.0015, 0.003, notch(0.004), true),
        (0.0015, 0.003, notch(0.0044), true),
        (0.0015, 0.003, notch(0.0045), false),
        (0.002, 0.002, chamfer(0.003), true),
        (0.002, 0.002, chamfer(0.006), true),
        (0.002, 0.002, chamfer(0.02), true),
    ] {
        let mut pts = vec![(0.0, 0.0), (x1, 0.0)];
        pts.extend(corner);
        pts.extend([(px, py), (0.0, py)]);
        let segments = (0..pts.len())
            .map(|i| seg_line(i as u128 + 1, pts[i], pts[(i + 1) % pts.len()]))
            .collect();
        let profile = ryukei::sweep::ValidProfile::new(ryukei::sweep::Profile {
            frame: Frame::WORLD,
            loops: vec![ryukei::sweep::Loop {
                key: ryukei::sweep::LoopKey(1),
                segments,
            }],
        })
        .unwrap();
        let up = Vector3::new(0.0, 0.0, 1.0);
        let b = ryukei::sweep::extrude(OpKey(1), &profile, up, 0.0, t)
            .unwrap()
            .0;
        let edge = edge_at(&b, Point3::new(0.5 * x1, 0.0, t));
        let spec = EdgeFlange {
            length: 0.02,
            measured: Measure::OuterMould,
            radius: r,
            ..edge_flange(edge)
        };
        let d = r + t;
        let strip = FRAC_PI_2 * (r + k * t) + 0.02 - d;
        let area = |u: &ryukei::sheet_metal::Unfolded| u.pattern.loops[0].area();
        let case = format!("t {t} ends at {x1}");

        let f = flanged(&b, &[spec]);
        let m = model(&f);
        let all = UnfoldSpec::all(Allowance::KFactor(k));
        match unfold(K, &f, &m, &all) {
            Err(Error::InvalidSheetMetal(SheetMetalError::BendBlocked { bend, face })) => {
                assert!(blocked, "{case}");
                assert_eq!(bend, m.bends[0].name, "{case}");
                assert!(m.bends[0].walls.contains(&face), "{case}");
                // The plate's wall at the bend's end, facing back along x.
                let Some(EntityId::Face(id)) = f.by_name(face) else {
                    panic!("{case}: no face {face}")
                };
                let wall = f.face(id).unwrap();
                let Surface::Plane(p) = f.surface(wall.surface).unwrap() else {
                    panic!("{case}: not a plane")
                };
                let z = p.frame().z().get().x;
                let out = if wall.sense == ryukei::topo::Sense::Forward {
                    z
                } else {
                    -z
                };
                assert!((out + 1.0).abs() < 1e-12, "{case}");
                assert!((p.frame().origin().x - x1).abs() < 1e-9, "{case}");
            }
            Ok(u) => {
                assert!(!blocked, "{case}");
                let want = px * py - gone + x1 * (strip - d);
                assert!((area(&u) - want).abs() < 1e-12, "{case}");
            }
            Err(e) => panic!("{case}: {e:?}"),
        }
        let folded = UnfoldSpec {
            bends: Some(vec![]),
            ..all.clone()
        };
        unfold(K, &f, &m, &folded).unwrap_or_else(|e| panic!("{case}: {e:?}"));

        // Whichever end of the edge is the corner's, only a relief there.
        let (back, width, depth) = (1.5 * t, t, 0.5 * t);
        let relief = Relief::Rectangular { width, depth };
        let mut flat = 0;
        for end in 0..2 {
            let mut s = spec;
            s.setbacks[end] = back;
            s.reliefs[end] = relief;
            let f = flanged(&b, &[s]);
            match unfold(K, &f, &model(&f), &all) {
                Ok(u) => {
                    let span = x1 - back;
                    let want = px * py - gone + span * (strip - d) - width * (d + depth);
                    assert!((area(&u) - want).abs() < 1e-12, "{case}: {}", area(&u));
                    flat += 1;
                }
                Err(Error::InvalidSheetMetal(SheetMetalError::BendBlocked { .. })) => {}
                Err(e) => panic!("{case}: {e:?}"),
            }
        }
        assert_eq!(flat, if blocked { 1 } else { 2 }, "{case}");
    }
}
