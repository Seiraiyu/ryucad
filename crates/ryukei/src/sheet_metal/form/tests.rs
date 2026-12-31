use super::section::bent;
use crate::geom::Point2;
use core::f64::consts::FRAC_PI_4;

fn closes(s: &[crate::sweep::Segment]) {
    for (a, b) in s.iter().zip(s.iter().cycle().skip(1)) {
        let (p, q) = (a.curve.point(a.t1), b.curve.point(b.t0));
        assert!(p.distance(q) < 1e-12, "{p:?} {q:?}");
    }
}

#[test]
fn a_straight_section_is_a_rectangle() {
    let s = bent(
        &[Point2::new(0.0, 0.0), Point2::new(0.01, 0.0)],
        0.001,
        0.001,
        false,
    )
    .unwrap();
    assert_eq!(s.len(), 4);
    closes(&s);
}

#[test]
fn each_corner_takes_two_arcs_about_one_centre() {
    // Flat, down 45 deg, flat: the material on the right (below).
    let d = 0.002;
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(0.005, 0.0),
        Point2::new(0.005 + d, -d),
        Point2::new(0.012, -d),
    ];
    let s = bent(&pts, 0.001, 0.0005, false).unwrap();
    // 3 lines and 2 arcs a side, two end caps.
    assert_eq!(s.len(), 12);
    closes(&s);
    let arcs: Vec<_> = s
        .iter()
        .filter_map(|x| match &x.curve {
            crate::geom::Curve2::Circle2(c) => Some((c.radius(), x.t1 - x.t0)),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 4);
    for (r, a) in arcs {
        assert!((a - FRAC_PI_4).abs() < 1e-12, "{a}");
        assert!(
            (r - 0.0005).abs() < 1e-15 || (r - 0.0015).abs() < 1e-15,
            "{r}"
        );
    }
}

#[test]
fn a_corner_that_eats_a_line_is_refused() {
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(0.0001, 0.0),
        Point2::new(0.0002, -0.01),
    ];
    assert!(bent(&pts, 0.001, 0.001, false).is_none());
}

use super::super::{Form, SheetOptions, recognize, recognize_with};
use crate::boolean::{BooleanOp, Tool, boolean};
use crate::geom::{Rigid, Vector3};
use crate::name::{Name, OpKey, ToolKey};
use crate::topo::Body;

const T: f64 = 0.001;

/// A 30 × 20 × 1 mm plate with a 4 × 4 mm boss 2 mm tall on its top,
/// clear of its edges: the boss stands for a form.
fn bossed() -> Body {
    let plate = crate::primitive::block(OpKey(1), 0.03, 0.02, T, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let boss = crate::primitive::block(
        OpKey(2),
        0.004,
        0.004,
        2.0 * T,
        &Rigid::translation(Vector3::new(0.013, 0.008, T)),
    )
    .unwrap()
    .0;
    let tools = [Tool {
        key: ToolKey(3),
        body: &boss,
        place: Rigid::IDENTITY,
    }];
    boolean(OpKey(4), BooleanOp::Unite, &plate, &tools)
        .unwrap()
        .0
}

/// The faces of `b` reaching above the plate's top.
fn boss_faces(b: &Body) -> Vec<Name> {
    let mut out: Vec<Name> = b
        .faces()
        .filter(|&f| {
            super::super::shape::edges_of(b, f).iter().any(|&e| {
                super::super::shape::ends(b, e)
                    .iter()
                    .any(|p| p.z > T + 1e-9)
            })
        })
        .map(|f| b.faces[f].name)
        .collect();
    out.sort();
    out
}

fn boss_form(b: &Body) -> Form {
    Form {
        name: Name::from_u128(77),
        faces: boss_faces(b),
        open: Vec::new(),
    }
}

#[test]
fn a_forms_faces_are_set_aside_and_it_joins_its_flange() {
    let b = bossed();
    assert!(recognize(&b, &SheetOptions::default()).is_err());
    let form = boss_form(&b);
    assert_eq!(form.faces.len(), 5);
    let m = recognize_with(&b, &SheetOptions::default(), std::slice::from_ref(&form)).unwrap();
    assert_eq!(m.flanges.len(), 1);
    assert_eq!(m.forms.len(), 1);
    assert_eq!(m.forms[0].flange, 0);
    assert_eq!(m.forms[0].name, form.name);
    assert!((m.thickness - T).abs() < 1e-15);
    // With no forms, the model's Debug text has no `forms`.
    let plate = crate::primitive::block(OpKey(1), 0.03, 0.02, T, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let m = recognize(&plate, &SheetOptions::default()).unwrap();
    assert!(!format!("{m:?}").contains("forms"));
}

#[test]
fn a_form_unfolds_with_its_flange_and_its_rim_is_no_hole() {
    let b = bossed();
    let m = recognize_with(&b, &SheetOptions::default(), &[boss_form(&b)]).unwrap();
    let spec = super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5));
    let u = super::super::unfold(OpKey(5), &b, &m, &spec).unwrap();
    assert!(crate::check::check(&u.body).is_empty());
    // The plate's outline only: the boss's rim isn't a hole.
    assert_eq!(u.pattern.loops.len(), 1, "{:?}", u.pattern.loops.len());
}

#[test]
fn a_flat_with_a_form_redraws_without_its_rim() {
    let b = bossed();
    let form = boss_form(&b);
    let m = recognize_with(&b, &SheetOptions::default(), std::slice::from_ref(&form)).unwrap();
    let spec = super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5));
    let u = super::super::unfold(OpKey(5), &b, &m, &spec).unwrap();
    let again =
        super::super::redraw_with(&u.body, &u.pattern, &SheetOptions::default(), &[form]).unwrap();
    assert_eq!(again, u.pattern);
}

use super::super::{FormShape, FormSpec};
use crate::geom::{Frame, Point3};

fn at(x: f64, y: f64, up: bool, shape: FormShape) -> FormSpec {
    FormSpec {
        key: Name::from_u128(9),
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

const DIMPLE: FormShape = FormShape::Dimple {
    diameter: 0.008,
    depth: 0.0015,
    angle: core::f64::consts::FRAC_PI_2,
    hole: None,
};

#[test]
fn a_dimples_piece_is_sound_and_meets_its_cut_at_its_rim() {
    for up in [true, false] {
        let s = at(0.015, 0.02, up, DIMPLE);
        let (piece, cut, rim) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        // The rim: the mouth's radius, the larger bend's trim and a
        // thickness, whichever way the dimple stands.
        let trim = (0.0005 + T) * crate::math::tan(0.25 * core::f64::consts::FRAC_PI_2);
        assert!((rim - (0.004 + trim + T)).abs() < 1e-12, "{up}: {rim}");
    }
    let holed = FormShape::Dimple {
        diameter: 0.008,
        depth: 0.0015,
        angle: core::f64::consts::FRAC_PI_2,
        hole: Some(0.002),
    };
    let (piece, _, _) =
        super::tools::tools(OpKey(3), OpKey(4), &at(0.015, 0.02, false, holed), T).unwrap();
    assert!(crate::check::check(&piece).is_empty());
}

#[test]
fn a_dimples_sizes_out_of_range_are_refused() {
    let bad = FormShape::Dimple {
        diameter: 0.008,
        depth: 0.0,
        angle: 1.0,
        hole: None,
    };
    assert!(matches!(
        super::tools::tools(OpKey(3), OpKey(4), &at(0.0, 0.0, true, bad), T),
        Err(crate::Error::InvalidSheetMetal(
            SheetMetalError::BadFormSize {
                what: crate::FormSize::Depth,
                ..
            }
        ))
    ));
}

use crate::SheetMetalError;

const BRIDGE: FormShape = FormShape::LancedBridge {
    length: 0.025,
    width: 0.006,
    height: 0.005,
    run: 0.005,
    kerf: 0.0001,
    open: None,
};

#[test]
fn a_bridges_piece_is_sound_and_its_cut_is_its_footprint() {
    for up in [true, false] {
        let s = at(0.04, 0.02, up, BRIDGE);
        let (piece, cut, half) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        assert!(half > 0.0125, "{half}");
    }
    let narrow = FormShape::LancedBridge {
        length: 0.025,
        width: 0.006,
        height: 0.005,
        run: 0.005,
        kerf: 0.0,
        open: None,
    };
    assert!(matches!(
        super::tools::tools(OpKey(3), OpKey(4), &at(0.04, 0.02, true, narrow), T),
        Err(crate::Error::InvalidSheetMetal(
            SheetMetalError::BadFormSize {
                what: crate::FormSize::Kerf,
                ..
            }
        ))
    ));
}

use super::super::OpenSide as Side;

#[test]
fn a_bridge_open_on_both_sides_is_the_one_42b_built() {
    // `open: None` is 42.B's bridge, bit for bit: the same piece.
    let s = at(0.04, 0.02, true, BRIDGE);
    let (piece, cut, half) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
    assert!(crate::check::check(&piece).is_empty() && crate::check::check(&cut).is_empty());
    assert!(half > 0.0125);
    assert_ne!(Side::Left, Side::Right);
}

#[test]
fn a_cheek_closes_under_its_section_either_way() {
    use crate::geom::{Frame, Point3, Vector3};
    use crate::sweep::{Loop, LoopKey, Profile, ValidProfile};
    let t = 0.001;
    // A straight section: its cheek is the strip it stands on, `t` deep.
    for up in [true, false] {
        let sec = bent(
            &[Point2::new(0.0, 0.0), Point2::new(0.01, 0.0)],
            t,
            0.0005,
            false,
        )
        .unwrap();
        let c = super::section::cheek(&sec, up, t, 0.01).unwrap();
        assert_eq!(c.len(), 4, "{up}");
        closes(&c);
    }
    // A hood: lead, a bend, an incline; out past its tip.
    for (up, sign) in [(true, 1.0), (false, -1.0)] {
        let pts = [
            Point2::new(-0.01, 0.0),
            Point2::new(-0.003, 0.0),
            Point2::new(0.003, sign * 0.003),
        ];
        let sec = bent(&pts, t, 0.0005, false).unwrap();
        let c = super::section::cheek(&sec, up, t, 0.0045).unwrap();
        closes(&c);
        for k in [502, 503, 504] {
            assert!(c.iter().any(|s| s.key.0 == k), "{up}: {k}");
        }
        let frame = Frame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        ValidProfile::new(Profile {
            frame,
            loops: vec![Loop {
                key: LoopKey(1),
                segments: c,
            }],
        })
        .unwrap();
    }
}

fn louvre(open: Side) -> FormShape {
    FormShape::Louvre {
        length: 0.02,
        width: 0.006,
        height: 0.003,
        kerf: 0.0001,
        open,
    }
}

#[test]
fn a_louvres_piece_is_one_sound_body_and_its_cut_reaches_its_cheeks() {
    for open in [Side::Left, Side::Right] {
        for up in [true, false] {
            let s = at(0.04, 0.02, up, louvre(open));
            let (piece, cut, half) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
            assert!(crate::check::check(&piece).is_empty(), "{open:?} {up}");
            assert!(crate::check::check(&cut).is_empty(), "{open:?} {up}");
            // Its length and a cheek each side.
            assert!((half - (0.01 + T)).abs() < 1e-15, "{half}");
        }
    }
}

#[test]
fn a_louvres_sizes_out_of_range_are_refused() {
    let size =
        |shape| match super::tools::tools(OpKey(3), OpKey(4), &at(0.04, 0.02, true, shape), T) {
            Err(crate::Error::InvalidSheetMetal(SheetMetalError::BadFormSize { what, .. })) => {
                Some(what)
            }
            _ => None,
        };
    let l = |length, width, height, kerf| FormShape::Louvre {
        length,
        width,
        height,
        kerf,
        open: Side::Left,
    };
    assert_eq!(
        size(l(0.02, 0.006, T, 0.0001)),
        Some(crate::FormSize::Height)
    );
    assert_eq!(
        size(l(0.02, 0.006, 0.003, 0.0)),
        Some(crate::FormSize::Kerf)
    );
    assert_eq!(
        size(l(0.0, 0.006, 0.003, 0.0001)),
        Some(crate::FormSize::Length)
    );
    assert_eq!(
        size(l(0.02, 0.0005, 0.003, 0.0001)),
        Some(crate::FormSize::Width)
    );
}

#[test]
fn a_one_sided_bridges_piece_takes_a_cheek_and_its_cut_takes_room_for_it() {
    let bridge = |open| FormShape::LancedBridge {
        length: 0.012,
        width: 0.006,
        height: 0.003,
        run: 0.003,
        kerf: 0.0001,
        open,
    };
    let vol = |b: &Body| {
        crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    for open in [Side::Left, Side::Right] {
        for up in [true, false] {
            let s = at(0.04, 0.02, up, bridge(Some(open)));
            let (piece, cut, _) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
            assert!(crate::check::check(&piece).is_empty(), "{open:?} {up}");
            // The cut: the strip, a kerf on the open side and a thickness
            // on the closed one.
            let both = at(0.04, 0.02, up, bridge(None));
            let (_, cut2, _) = super::tools::tools(OpKey(3), OpKey(4), &both, T).unwrap();
            let grew = (vol(&cut) - vol(&cut2)) / (3.0 * T);
            let half = 0.006 + (0.0005 + T) + T;
            assert!(
                (grew - 2.0 * half * (T - 0.0001)).abs() < 1e-12,
                "{open:?} {up}: {grew}"
            );
        }
    }
}

#[test]
fn an_extruded_holes_piece_is_a_collar_and_its_rim_clears_its_bend() {
    for up in [true, false] {
        let s = at(
            0.04,
            0.02,
            up,
            FormShape::ExtrudedHole {
                diameter: 0.006,
                height: 0.003,
            },
        );
        let (piece, cut, rim) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        // Hole, collar, bend, a thickness past it.
        assert!(
            (rim - (0.003 + T + 0.0005 + T)).abs() < 1e-15,
            "{up}: {rim}"
        );
    }
    let size =
        |shape| match super::tools::tools(OpKey(3), OpKey(4), &at(0.04, 0.02, true, shape), T) {
            Err(crate::Error::InvalidSheetMetal(SheetMetalError::BadFormSize { what, .. })) => {
                Some(what)
            }
            _ => None,
        };
    assert_eq!(
        size(FormShape::ExtrudedHole {
            diameter: 0.0,
            height: 0.003
        }),
        Some(crate::FormSize::Diameter)
    );
    assert_eq!(
        size(FormShape::ExtrudedHole {
            diameter: 0.006,
            height: T
        }),
        Some(crate::FormSize::Height)
    );
}

#[test]
fn a_pilot_is_the_plate_edge_less_the_bend_and_the_collar() {
    let (t, r) = (0.002, 0.001);
    let ba = core::f64::consts::FRAC_PI_2 * (r + 0.44 * t);
    // Up: the collar outside the hole, its bend's drawn side r.
    let up = super::pilot_radius(0.008, 0.004, true, t, r, ba);
    assert!(
        (up - (0.004 + t + r - ba - (0.004 - r))).abs() < 1e-15,
        "{up}"
    );
    // Down: the collar at the hole, its bend's drawn side r + t.
    let down = super::pilot_radius(0.008, 0.004, false, t, r, ba);
    assert!(
        (down - (0.004 + r + t - ba - (0.004 - r - t))).abs() < 1e-15,
        "{down}"
    );
}

#[test]
fn louvres_whose_cheeks_meet_are_refused_and_apart_they_are_not() {
    let l = FormShape::Louvre {
        length: 0.01,
        width: 0.004,
        height: 0.002,
        kerf: 0.0001,
        open: Side::Left,
    };
    let two = |dx: f64| {
        let mut b = at(0.02 + dx, 0.02, true, l);
        b.key = Name::from_u128(10);
        [at(0.02, 0.02, true, l), b]
    };
    // Each reaches 6 mm along: its length's half and a cheek.
    let reach = [0.006, 0.006];
    let refs = |s: &[FormSpec; 2]| [s[0].clone(), s[1].clone()];
    let meets = |s: [FormSpec; 2], r: &[f64]| super::meets(&[&s[0], &s[1]], r, T);
    assert!(matches!(
        meets(refs(&two(0.0115)), &reach),
        Err(crate::Error::InvalidSheetMetal(
            SheetMetalError::FormsMeet { .. }
        ))
    ));
    assert!(meets(refs(&two(0.0125)), &reach).is_ok());
    // A one-sided bridge's cheek side reaches a thickness, its open side
    // a kerf: side by side across, closed sides facing, they meet sooner.
    let b = |open| FormShape::LancedBridge {
        length: 0.012,
        width: 0.004,
        height: 0.002,
        run: 0.002,
        kerf: 0.0001,
        open: Some(open),
    };
    let pair = |dy: f64, lo: Side, hi: Side| {
        let mut q = at(0.02, 0.02 + dy, true, b(hi));
        q.key = Name::from_u128(10);
        [at(0.02, 0.02, true, b(lo)), q]
    };
    let r = [0.0085, 0.0085];
    // Closed sides facing: 2 + 1 + 1 + 2 mm, so 6.05 mm apart is clear.
    assert!(meets(pair(0.00605, Side::Right, Side::Left), &r).is_ok());
    assert!(meets(pair(0.00595, Side::Right, Side::Left), &r).is_err());
}

#[test]
fn a_section_along_a_crown_closes_and_offsets_its_arcs() {
    use super::chain::{round_drawn, section_of};
    for up in [true, false] {
        let (drawn, half) = round_drawn(0.005, 0.0015, T, 0.0005, up, false).unwrap();
        assert!(half > 0.0025, "{half}");
        let sec = section_of(&drawn, T, false).unwrap();
        closes(&sec);
        // Each drawn arc and its offset share a centre, `t` apart.
        let arcs: Vec<_> = sec
            .iter()
            .filter_map(|s| match &s.curve {
                crate::geom::Curve2::Circle2(c) => Some((s.key.0, c.frame().origin(), c.radius())),
                _ => None,
            })
            .collect();
        for (k, c, r) in arcs.iter().filter(|a| (100..200).contains(&a.0)) {
            let (_, c2, r2) = arcs.iter().find(|a| a.0 == k + 100).unwrap();
            assert!(
                c.distance(*c2) < 1e-15 && ((r - r2).abs() - T).abs() < 1e-15,
                "{up} {k}"
            );
        }
        // The half-section starts on the axis, at the crown.
        let (h, _) = round_drawn(0.005, 0.0015, T, 0.0005, up, true).unwrap();
        assert!(h[0].curve.point(h[0].t0).x.abs() < 1e-15);
    }
}

fn rounded_rect(
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
    rc: f64,
    ccw: bool,
) -> Vec<crate::sweep::Segment> {
    use super::section::{arc, line};
    let (x0, x1, y0, y1) = (cx - 0.5 * w, cx + 0.5 * w, cy - 0.5 * h, cy + 0.5 * h);
    let p = Point2::new;
    let lp = vec![
        line(10, p(x0 + rc, y0), p(x1 - rc, y0)).unwrap(),
        arc(
            11,
            p(x1 - rc, y0 + rc),
            rc,
            p(x1 - rc, y0),
            p(x1, y0 + rc),
            true,
        )
        .unwrap(),
        line(12, p(x1, y0 + rc), p(x1, y1 - rc)).unwrap(),
        arc(
            13,
            p(x1 - rc, y1 - rc),
            rc,
            p(x1, y1 - rc),
            p(x1 - rc, y1),
            true,
        )
        .unwrap(),
        line(14, p(x1 - rc, y1), p(x0 + rc, y1)).unwrap(),
        arc(
            15,
            p(x0 + rc, y1 - rc),
            rc,
            p(x0 + rc, y1),
            p(x0, y1 - rc),
            true,
        )
        .unwrap(),
        line(16, p(x0, y1 - rc), p(x0, y0 + rc)).unwrap(),
        arc(
            17,
            p(x0 + rc, y0 + rc),
            rc,
            p(x0, y0 + rc),
            p(x0 + rc, y0),
            true,
        )
        .unwrap(),
    ];
    if ccw {
        lp
    } else {
        lp.iter()
            .rev()
            .enumerate()
            .map(|(k, s)| super::chain::reversed(s, 20 + k as u128).unwrap())
            .collect()
    }
}

#[test]
fn a_loop_offset_in_and_out_keeps_its_corners_concentric() {
    use super::chain::{area2, counterclockwise, offset, sample};
    for ccw in [true, false] {
        let lp = counterclockwise(&rounded_rect(0.06, 0.04, 0.03, 0.02, 0.005, ccw), 10).unwrap();
        assert!(area2(&sample(&lp)) > 0.0, "{ccw}");
        closes(&lp);
        // Inward 2 mm (left of a counterclockwise loop): 26 × 16 with 3 mm corners.
        let inner = offset(&lp, 0.002, 30).unwrap();
        closes(&inner);
        let want = 0.026 * 0.016 - (4.0 - core::f64::consts::PI) * 0.003 * 0.003;
        assert!((0.5 * area2(&sample(&inner)) - want).abs() < 2e-7, "{ccw}");
        // Inward past the corners' radius: refused.
        assert!(offset(&lp, 0.006, 30).is_none());
        // Outward 2 mm: 34 × 24 with 7 mm corners.
        let outer = offset(&lp, -0.002, 30).unwrap();
        closes(&outer);
    }
}

#[test]
fn a_path_form_without_its_path_is_refused_as_its_length() {
    let s = at(
        0.04,
        0.02,
        true,
        FormShape::Bead {
            width: 0.006,
            depth: 0.0015,
            profile: super::super::BeadProfile::Round,
            ends: [super::super::BeadEnd::Round; 2],
        },
    );
    assert!(matches!(
        super::tools::tools(OpKey(3), OpKey(4), &s, T),
        Err(crate::Error::InvalidSheetMetal(
            SheetMetalError::BadFormSize {
                what: crate::FormSize::Length,
                ..
            }
        ))
    ));
}

/// A 30 mm line, a 20 mm-radius left turn and a 20 mm line, from the
/// frame's origin along its x.
fn bend_chain() -> Vec<crate::sweep::Segment> {
    use super::section::{arc, line};
    let p = Point2::new;
    vec![
        line(1, p(0.0, 0.0), p(0.03, 0.0)).unwrap(),
        arc(2, p(0.03, 0.02), 0.02, p(0.03, 0.0), p(0.05, 0.02), true).unwrap(),
        line(3, p(0.05, 0.02), p(0.05, 0.04)).unwrap(),
    ]
}

fn bead_at(up: bool, width: f64, profile: super::super::BeadProfile) -> FormSpec {
    FormSpec {
        chain: bend_chain(),
        ..at(
            0.03,
            0.02,
            up,
            FormShape::Bead {
                width,
                depth: 0.0015,
                profile,
                ends: [super::super::BeadEnd::Round; 2],
            },
        )
    }
}

#[test]
fn a_beads_piece_is_one_sound_body_round_or_flat() {
    use super::super::BeadProfile::{Flat, Round};
    for up in [true, false] {
        for (w, p) in [(0.005, Round), (0.010, Flat)] {
            let (piece, cut, half) =
                super::tools::tools(OpKey(3), OpKey(4), &bead_at(up, w, p), T).unwrap();
            assert!(crate::check::check(&piece).is_empty(), "{up} {p:?}");
            assert!(crate::check::check(&cut).is_empty(), "{up} {p:?}");
            assert!(half > 0.5 * w, "{half}");
        }
    }
}

#[test]
fn a_flat_bead_too_narrow_for_its_ends_is_refused_as_its_width() {
    let s = bead_at(true, 0.005, super::super::BeadProfile::Flat);
    assert!(matches!(
        super::tools::tools(OpKey(3), OpKey(4), &s, T),
        Err(crate::Error::InvalidSheetMetal(
            SheetMetalError::BadFormSize {
                what: crate::FormSize::Width,
                ..
            }
        ))
    ));
}

fn region_at(up: bool, shape: FormShape) -> FormSpec {
    FormSpec {
        chain: rounded_rect(0.0, 0.0, 0.03, 0.02, 0.005, true),
        ..at(0.06, 0.04, up, shape)
    }
}

#[test]
fn an_offsets_piece_is_a_ramp_round_a_raised_plate() {
    for up in [true, false] {
        let s = region_at(
            up,
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
        );
        let (piece, cut, reach) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        assert!(
            (reach - (0.002 + (0.0005 + T) + T)).abs() < 1e-15,
            "{reach}"
        );
    }
    // A region too tight for the plate inside its ramp.
    let tight = FormSpec {
        chain: rounded_rect(0.0, 0.0, 0.004, 0.004, 0.0015, true),
        ..region_at(
            true,
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
        )
    };
    assert!(super::tools::tools(OpKey(3), OpKey(4), &tight, T).is_err());
}

#[test]
fn a_flanged_cutouts_piece_is_a_collar_round_its_loop() {
    for up in [true, false] {
        let s = region_at(up, FormShape::FlangedCutout { height: 0.003 });
        let (piece, cut, rim) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        let want = T + 0.0005 + T;
        assert!((rim - want).abs() < 1e-15, "{up}: {rim}");
    }
}

/// A sketch's circle: one segment, a whole turn from `start`, walked
/// backwards when `back` (`t0 > t1`, as a profile's clockwise loop holds
/// it). From 2.96, `start + 2π − start` misses 2π by a rounding.
fn whole_circle(r: f64, back: bool, start: f64) -> Vec<crate::sweep::Segment> {
    let (a, b) = (start, start + core::f64::consts::TAU);
    let frame = crate::geom::Frame2::new(
        Point2::new(0.0, 0.0),
        crate::geom::Vector2::new(1.0, 0.0),
        true,
    )
    .unwrap();
    vec![crate::sweep::Segment {
        key: crate::sweep::SegmentKey(1),
        curve: crate::geom::Curve2::Circle2(crate::geom::Circle2::new(frame, r).unwrap()),
        t0: if back { b } else { a },
        t1: if back { a } else { b },
    }]
}

#[test]
fn an_offset_and_a_flanged_cutout_go_round_a_whole_circle() {
    for (up, back, start) in [
        (true, false, 0.0),
        (false, false, 0.0),
        (true, true, 0.0),
        (false, true, 0.0),
        (true, false, 2.96),
        (false, true, 2.96),
    ] {
        for shape in [
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
            FormShape::FlangedCutout { height: 0.003 },
        ] {
            let s = FormSpec {
                chain: whole_circle(0.009, back, start),
                ..at(0.06, 0.04, up, shape)
            };
            let (piece, cut, _) = super::tools::tools(OpKey(3), OpKey(4), &s, T)
                .unwrap_or_else(|e| panic!("{up} {back} {start} {shape:?}: {e}"));
            assert!(crate::check::check(&piece).is_empty(), "{up} {shape:?}");
            assert!(crate::check::check(&cut).is_empty(), "{up} {shape:?}");
        }
    }
}

#[test]
fn a_bead_and_a_dimple_meet_by_their_outlines() {
    let mut b = bead_at(true, 0.005, super::super::BeadProfile::Round);
    b.key = Name::from_u128(10);
    // The bead's first leg runs along y = 20 mm from x = 30 mm; its
    // footprint reaches about 5.3 mm either side.
    let half = super::tools::tools(OpKey(3), OpKey(4), &b, T).unwrap().2;
    let rim = super::tools::tools(OpKey(3), OpKey(4), &at(0.04, 0.0, true, DIMPLE), T)
        .unwrap()
        .2;
    let gap = |y: f64| {
        let d = at(0.04, y, true, DIMPLE);
        super::meets(&[&b, &d], &[half, rim], T)
    };
    assert!(gap(0.02 - half - rim - 0.0005).is_ok());
    assert!(gap(0.02 - half - rim + 0.0005).is_err());
}

#[test]
fn a_chain_walked_backwards_is_made_forward() {
    use super::chain::{ends, forward};
    let back: Vec<crate::sweep::Segment> = bend_chain()
        .iter()
        .rev()
        .map(|s| crate::sweep::Segment {
            t0: s.t1,
            t1: s.t0,
            ..s.clone()
        })
        .collect();
    let f = forward(&back).unwrap();
    for w in f.windows(2) {
        assert!(ends(&w[0]).1.distance(ends(&w[1]).0) < 1e-15);
    }
    for (a, b) in f.iter().zip(&back) {
        assert!(a.t0 < a.t1);
        let (p, q) = (ends(a), ends(b));
        assert!(p.0.distance(q.0) < 1e-15 && p.1.distance(q.1) < 1e-15);
    }
}

#[test]
fn a_path_forms_outline_reaches_as_its_tools_do() {
    use super::super::BeadProfile::{Flat, Round};
    for up in [true, false] {
        let mut specs = vec![
            region_at(
                up,
                FormShape::Offset {
                    height: 0.002,
                    run: 0.002,
                },
            ),
            region_at(up, FormShape::FlangedCutout { height: 0.003 }),
        ];
        specs.push(bead_at(up, 0.005, Round));
        specs.push(bead_at(up, 0.010, Flat));
        for s in specs {
            let reach = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap().2;
            // The same points, to a rounding: the two walk a bead's round
            // ends by different arithmetic, an ulp apart in places (every
            // platform's release build; the v0.13.0 gate, release 13; #1973).
            let (a, b) = (
                super::form_outline(&s, T).unwrap(),
                super::footprint(&s, reach, T),
            );
            assert_eq!(a.len(), b.len(), "{:?} {up}", s.shape);
            for (p, q) in a.iter().zip(&b) {
                assert!(p.distance(*q) < 1e-12, "{:?} {up}: {p:?} {q:?}", s.shape);
            }
        }
    }
}

#[test]
fn a_model_of_closed_forms_reads_as_before_and_open_faces_show_when_held() {
    let mut x = super::super::FormIn {
        name: Name::from_u128(7),
        faces: vec![Name::from_u128(8)],
        flange: 0,
        open: Vec::new(),
        cuts: Vec::new(),
    };
    assert_eq!(
        format!("{x:?}"),
        format!(
            "FormIn {{ name: {:?}, faces: [{:?}], flange: 0 }}",
            x.name, x.faces[0]
        )
    );
    x.open.push(Name::from_u128(9));
    assert!(format!("{x:?}").ends_with(&format!("open: [{:?}] }}", x.open[0])));
    assert_eq!(
        super::super::BeadEnd::default(),
        super::super::BeadEnd::Round
    );
}

/// A straight 30 mm bead from the frame's origin along its x, its ends
/// `ends`.
fn open_bead_at(
    up: bool,
    profile: super::super::BeadProfile,
    ends: [super::super::BeadEnd; 2],
) -> FormSpec {
    use super::section::line;
    let width = match profile {
        super::super::BeadProfile::Round => 0.005,
        super::super::BeadProfile::Flat => 0.010,
    };
    FormSpec {
        chain: vec![line(1, Point2::new(0.0, 0.0), Point2::new(0.03, 0.0)).unwrap()],
        ..at(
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

#[test]
fn a_bead_open_at_both_ends_is_its_sweep_and_its_cut_runs_past_both() {
    use super::super::BeadEnd::Open;
    use super::super::BeadProfile::{Flat, Round};
    for up in [true, false] {
        for p in [Round, Flat] {
            let s = open_bead_at(up, p, [Open, Open]);
            let (piece, cut, half) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
            assert!(crate::check::check(&piece).is_empty(), "{up} {p:?}");
            assert!(crate::check::check(&cut).is_empty(), "{up} {p:?}");
            // The piece spans the path exactly; the cut `2t` past each end.
            let span = |b: &Body| {
                b.vertices()
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| {
                        let x = b.vertex(v).unwrap().point.x;
                        [lo.min(x), hi.max(x)]
                    })
            };
            let [lo, hi] = span(&piece);
            assert!(lo.abs() < 1e-12 && (hi - 0.03).abs() < 1e-12, "{lo} {hi}");
            let [lo, hi] = span(&cut);
            assert!(
                (lo + 2.0 * T).abs() < 1e-12 && (hi - 0.03 - 2.0 * T).abs() < 1e-12,
                "{lo} {hi}"
            );
            assert!(half > 0.0025);
        }
    }
}

/// A flat bead too narrow for a round end (its end's torus would be a
/// spindle) is no trouble open at both ends.
#[test]
fn a_narrow_flat_bead_open_at_both_ends_builds() {
    use super::super::BeadEnd::Open;
    let mut s = open_bead_at(true, super::super::BeadProfile::Flat, [Open, Open]);
    if let FormShape::Bead { width, .. } = &mut s.shape {
        *width = 0.005;
    }
    super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
}

/// A strip along the sheet's `y = 0` edge: from (40, 0) along the edge
/// to (80, 0) (open), up the side to a 5 mm corner, across at y = 20 and
/// down again, counterclockwise, keys 10-15, `open` its first line.
fn edge_strip(up: bool) -> FormSpec {
    use super::section::{arc, line};
    let p = Point2::new;
    let (x0, x1, h, rc) = (0.04, 0.08, 0.02, 0.005);
    FormSpec {
        chain: vec![
            line(10, p(x0, 0.0), p(x1, 0.0)).unwrap(),
            line(11, p(x1, 0.0), p(x1, h - rc)).unwrap(),
            arc(
                12,
                p(x1 - rc, h - rc),
                rc,
                p(x1, h - rc),
                p(x1 - rc, h),
                true,
            )
            .unwrap(),
            line(13, p(x1 - rc, h), p(x0 + rc, h)).unwrap(),
            arc(
                14,
                p(x0 + rc, h - rc),
                rc,
                p(x0 + rc, h),
                p(x0, h - rc),
                true,
            )
            .unwrap(),
            line(15, p(x0, h - rc), p(x0, 0.0)).unwrap(),
        ],
        open: vec![0],
        ..at(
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

#[test]
fn an_offset_open_along_an_edge_has_no_ramp_there_and_its_cut_runs_past_it() {
    for up in [true, false] {
        let s = edge_strip(up);
        let (piece, cut, reach) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        assert!(crate::check::check(&piece).is_empty(), "{up}");
        assert!(crate::check::check(&cut).is_empty(), "{up}");
        let lo_y = |b: &Body| {
            b.vertices()
                .map(|v| b.vertex(v).unwrap().point.y)
                .fold(f64::INFINITY, f64::min)
        };
        // The piece stops in the wall's plane; the cut `2t` past it.
        assert!(lo_y(&piece).abs() < 1e-12, "{}", lo_y(&piece));
        assert!((lo_y(&cut) + 2.0 * T).abs() < 1e-12, "{}", lo_y(&cut));
        assert!((reach - (0.002 + (0.0005 + T) + T)).abs() < 1e-15);
    }
}

#[test]
fn an_open_stretch_must_be_a_lone_line_and_not_the_whole_loop() {
    let width = |s: &FormSpec| {
        matches!(
            super::tools::tools(OpKey(3), OpKey(4), s, T),
            Err(crate::Error::InvalidSheetMetal(
                SheetMetalError::BadFormSize {
                    what: crate::FormSize::Width,
                    ..
                }
            ))
        )
    };
    // An arc.
    assert!(width(&FormSpec {
        open: vec![2],
        ..edge_strip(true)
    }));
    // Two neighbours.
    assert!(width(&FormSpec {
        open: vec![0, 1],
        ..edge_strip(true)
    }));
    // Out of range.
    assert!(width(&FormSpec {
        open: vec![6],
        ..edge_strip(true)
    }));
}

#[test]
fn an_open_footprint_ends_on_its_wall_and_names_its_open_sides() {
    use super::super::BeadEnd::{Open, Round};
    use super::super::BeadProfile::Round as R;
    // A bead open at its start (x = 0 in the frame: the sheet's x = 0).
    let s = open_bead_at(true, R, [Open, Round]);
    let (pts, open) = super::form_footprint(&s, T).unwrap();
    assert!(pts.iter().all(|p| p.x >= -1e-12), "{pts:?}");
    assert_eq!(open.len(), 1);
    let k = open[0];
    let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
    assert!(a.x.abs() < 1e-12 && b.x.abs() < 1e-12, "{a:?} {b:?}");
    // Open at both ends: two open sides, the polygon all between.
    let (pts, open) = super::form_footprint(&open_bead_at(true, R, [Open, Open]), T).unwrap();
    assert_eq!(open.len(), 2);
    assert!(pts.iter().all(|p| p.x >= -1e-12 && p.x <= 0.03 + 1e-12));
    // A strip: its one open side on y = 0, nothing below it.
    let (pts, open) = super::form_footprint(&edge_strip(true), T).unwrap();
    assert!(pts.iter().all(|p| p.y >= -1e-12));
    assert_eq!(open.len(), 1);
    let k = open[0];
    assert!(pts[k].y.abs() < 1e-12 && pts[(k + 1) % pts.len()].y.abs() < 1e-12);
    // A closed form has none.
    let (_, open) = super::form_footprint(&open_bead_at(true, R, [Round, Round]), T).unwrap();
    assert!(open.is_empty());
}

#[test]
fn a_beads_ends_take_square_and_ramp_and_round_stays_the_default() {
    use super::super::BeadEnd;
    assert_eq!(BeadEnd::default(), BeadEnd::Round);
    let ramp = BeadEnd::Ramp { run: 0.003 };
    assert_ne!(ramp, BeadEnd::Square);
    assert_eq!(ramp, BeadEnd::Ramp { run: 0.003 });
}

/// A square end adds `4 A x̄` (Pappus, against a round cap's `π A x̄`):
/// each end's side walls `2 ∫ |y| dA` and its end wall `2 ∫ x dA` over
/// the half section.
#[test]
fn a_square_end_is_its_half_section_mitred_and_four_over_pi_a_round_cap() {
    use super::super::BeadEnd::{Open, Square};
    use super::super::BeadProfile::{Flat, Round};
    let vol = |b: &Body| {
        crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    for up in [true, false] {
        for p in [Round, Flat] {
            let s = open_bead_at(up, p, [Square, Square]);
            let (piece, cut, _) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
            assert!(crate::check::check(&piece).is_empty(), "{up} {p:?}");
            assert!(crate::check::check(&cut).is_empty(), "{up} {p:?}");
            let o = open_bead_at(up, p, [Open, Open]);
            let (open, _, _) = super::tools::tools(OpKey(3), OpKey(4), &o, T).unwrap();
            let sign = if up { 1.0 } else { -1.0 };
            let (_, half, _) = super::tools::bead_sections(&s, T, sign).unwrap();
            let profile = crate::sweep::ValidProfile::new(crate::sweep::Profile {
                frame: Frame::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, -1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                loops: vec![crate::sweep::Loop {
                    key: crate::sweep::LoopKey(1),
                    segments: half,
                }],
            })
            .unwrap();
            let axis =
                crate::geom::Axis::new(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))
                    .unwrap();
            let (cap, _) =
                crate::sweep::revolve(OpKey(5), &profile, axis, 0.0, core::f64::consts::PI)
                    .unwrap();
            let want = vol(&open) + 2.0 * 4.0 / core::f64::consts::PI * vol(&cap);
            assert!(((vol(&piece) - want) / want).abs() < 1e-6, "{up} {p:?}");
        }
    }
}

#[test]
fn a_square_ends_cut_is_a_box_reaching_its_half_width_past_the_path() {
    use super::super::BeadEnd::Square;
    use super::super::BeadProfile::{Flat, Round};
    for p in [Round, Flat] {
        let s = open_bead_at(true, p, [Square, Square]);
        let (_, cut, half) = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
        let xs: Vec<f64> = cut
            .vertices()
            .map(|v| cut.vertex(v).unwrap().point.x)
            .collect();
        let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (lo + half).abs() < 1e-12 && (hi - 0.03 - half).abs() < 1e-12,
            "{lo} {hi}"
        );
        // Planes only: a box swept on and its boxed ends.
        assert!(cut.faces().all(|f| matches!(
            cut.surface(cut.face(f).unwrap().surface),
            Some(crate::geom::Surface::Plane(_))
        )));
    }
}

/// Ramp ends on a straight flat bead, up and down, at 35 and 45 deg: one
/// sound body reaching the kink, the run and the lead past the end, the
/// other (open) end where it was.
/// A ramp end's bends are drawn, not blended (ryucad 45.B, #1711): the
/// same ramp builds whatever the form's name, standing up or down, at
/// either end or both, steep or shallow; it reaches its kink, run and
/// lead past the path's end, and its middle lies on the line from the
/// floor at the kink down to the sheet.
#[test]
fn a_ramp_ended_flat_bead_builds_for_any_name_up_or_down_steep_or_shallow() {
    use super::super::BeadEnd::{Open, Ramp};
    use super::super::BeadProfile::Flat;
    use crate::intersect::{Inclusion, point_in_body};
    let xs = |b: &Body| {
        b.vertices()
            .map(|v| b.vertex(v).unwrap().point.x)
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
                [lo.min(x), hi.max(x)]
            })
    };
    let depth = 0.0015;
    for deg in [45.0_f64, 15.0] {
        let run = depth / crate::math::tan(deg.to_radians());
        let r = Ramp { run };
        for up in [true, false] {
            for ends in [[Open, r], [r, Open], [r, r]] {
                // 2 and 6 failed when the ramp was blended (#1711).
                for key in [2u128, 6] {
                    let mut s = open_bead_at(up, Flat, ends);
                    s.key = Name::from_u128(key);
                    let what = format!("{deg} {up} {ends:?} {key}");
                    let (piece, cut, _) = super::tools::tools(OpKey(3), OpKey(4), &s, T)
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                    assert!(crate::check::check(&piece).is_empty(), "{what}");
                    assert!(crate::check::check(&cut).is_empty(), "{what}");
                    let kink = super::tools::ramp_kink(depth, run, T, up);
                    let reach = kink + run + (0.0005 + T) + T;
                    let [lo, hi] = xs(&piece);
                    let lo_want = if ends[0] == Open { 0.0 } else { -reach };
                    assert!((lo - lo_want).abs() < 1e-9, "{what} {lo}");
                    let hi_want = 0.03 + if ends[1] == Open { 0.0 } else { reach };
                    assert!((hi - hi_want).abs() < 1e-9, "{what} {hi}");
                    // The drawn surface halfway down a ramp, on the axis.
                    let sd = if up { depth } else { -depth };
                    let x = if ends[1] == Open {
                        -(kink + 0.5 * run)
                    } else {
                        0.03 + kink + 0.5 * run
                    };
                    let at = |dz: f64| {
                        let p = Point3::new(x, 0.04, T + 0.5 * sd + dz);
                        point_in_body(&piece, p).unwrap()
                    };
                    assert_eq!(at(0.1 * T), Inclusion::Outside, "{what}");
                    assert_eq!(at(-0.5 * T), Inclusion::Inside, "{what}");
                }
            }
        }
    }
}

#[test]
fn ramps_and_square_ends_out_of_size_are_refused_by_what_is_wrong() {
    use super::super::BeadEnd::{Open, Ramp, Square};
    use super::super::BeadProfile::{Flat, Round};
    let what = |s: &FormSpec| match super::tools::tools(OpKey(3), OpKey(4), s, T) {
        Err(crate::Error::InvalidSheetMetal(SheetMetalError::BadFormSize { what, .. })) => {
            Some(what)
        }
        _ => None,
    };
    // A ramp on a round bead (question 1940).
    assert_eq!(
        what(&open_bead_at(true, Round, [Open, Ramp { run: 0.003 }])),
        Some(crate::FormSize::Ramp)
    );
    // No run, or a run too short for its two bends: (2r + t) tan(φ/2)
    // past the ramp's slope.
    for run in [0.0, -0.001, f64::NAN, 0.0001] {
        assert_eq!(
            what(&open_bead_at(true, Flat, [Open, Ramp { run }])),
            Some(crate::FormSize::Ramp),
            "{run}"
        );
    }
    // A flat bead too narrow for a square end: its half section's inner
    // run longer than its reach crosses the other half at the mitre.
    let mut s = open_bead_at(true, Flat, [Square, Open]);
    if let FormShape::Bead { width, .. } = &mut s.shape {
        *width = 0.0031;
    }
    assert!(matches!(
        what(&s),
        Some(crate::FormSize::Width | crate::FormSize::Depth)
    ));
}

#[test]
fn a_square_or_ramp_footprint_is_square_across_at_its_reach() {
    use super::super::BeadEnd::{Ramp, Square};
    use super::super::BeadProfile::Flat;
    let run = 0.002;
    let s = open_bead_at(true, Flat, [Square, Ramp { run }]);
    let (pts, open) = super::form_footprint(&s, T).unwrap();
    assert!(open.is_empty());
    let (_, _, h) = super::tools::bead_sections(&s, T, 1.0).unwrap();
    let lo = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let hi = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let reach = super::tools::ramp_kink(0.0015, run, T, true) + run + (0.0005 + T) + T;
    assert!(
        (lo + h).abs() < 1e-12 && (hi - 0.03 - reach).abs() < 1e-12,
        "{lo} {hi}"
    );
    // Square: no point of a round cap past the corners.
    assert!(pts.iter().all(|p| (p.y - 0.04).abs() <= h + 1e-12));
}

/// A 20 mm line then a 15 mm-radius left turn, ending in the arc.
fn arc_ending_chain() -> Vec<crate::sweep::Segment> {
    use super::section::{arc, line};
    let p = Point2::new;
    vec![
        line(1, p(0.0, 0.0), p(0.02, 0.0)).unwrap(),
        arc(
            2,
            p(0.02, 0.015),
            0.015,
            p(0.02, 0.0),
            p(0.035, 0.015),
            true,
        )
        .unwrap(),
    ]
}

/// A square or ramp end after an arc runs on straight first (#1715,
/// question 2034): its pieces meet the sweep on a straight run's
/// cylinders and planes, never tangent to its tori. At either end, round
/// or flat, up or down: built, sound, and inside its footprint's box (the
/// lead-out with it).
#[test]
fn square_and_ramp_ends_close_a_path_ending_in_an_arc() {
    use super::super::BeadEnd::{Open, Ramp, Square};
    use super::super::BeadProfile::{Flat, Round};
    let run = 0.0015;
    let mut res = Vec::new();
    for up in [true, false] {
        for (p, end) in [(Round, Square), (Flat, Square), (Flat, Ramp { run })] {
            for ends in [[Open, end], [end, Open]] {
                let s = FormSpec {
                    chain: arc_chain_at(ends[0] != Open),
                    ..open_bead_at(up, p, ends)
                };
                let r = super::tools::tools(OpKey(3), OpKey(4), &s, T);
                let (fp, _) = super::form_footprint(&s, T).unwrap();
                let bx = |f: fn(f64, f64) -> f64, g: fn(&Point3) -> f64, z: f64| {
                    fp.iter().map(g).fold(z, f)
                };
                let (x0, x1) = (bx(f64::min, |p| p.x, 1.0), bx(f64::max, |p| p.x, -1.0));
                let (y0, y1) = (bx(f64::min, |p| p.y, 1.0), bx(f64::max, |p| p.y, -1.0));
                let ok = r.as_ref().is_ok_and(|(piece, cut, _)| {
                    let inside = piece.vertices().all(|v| {
                        let q = piece.vertex(v).unwrap().point;
                        q.x >= x0 - 1e-9 && q.x <= x1 + 1e-9 && q.y >= y0 - 1e-9 && q.y <= y1 + 1e-9
                    });
                    inside
                        && crate::check::check(piece).is_empty()
                        && crate::check::check(cut).is_empty()
                });
                res.push(format!("{up} {p:?} {ends:?}: {ok} {:?}", r.err()));
            }
        }
    }
    assert!(res.iter().all(|r| r.contains(": true")), "{res:#?}");
}

/// The arc-ending path, or run the other way so the arc comes first.
fn arc_chain_at(arc_first: bool) -> Vec<crate::sweep::Segment> {
    let chain = arc_ending_chain();
    if !arc_first {
        return chain;
    }
    chain
        .iter()
        .rev()
        .map(|g| super::chain::reversed(g, g.key.0).unwrap())
        .collect()
}

/// The lead-out's length at each end (#1715): a sheet's thickness before
/// a square end, and a ramp's back besides; none after a line, at a
/// round or open end, or on another form.
#[test]
fn a_lead_out_is_a_thickness_and_a_ramps_back() {
    use super::super::BeadEnd::{Open, Ramp, Round, Square};
    use super::super::BeadProfile::Flat;
    let run = 0.0015;
    let at = |arc_first: bool, ends| FormSpec {
        chain: arc_chain_at(arc_first),
        ..open_bead_at(true, Flat, ends)
    };
    assert_eq!(
        super::bead_lead_outs(&at(false, [Open, Square]), T),
        [None, Some(T)]
    );
    assert_eq!(
        super::bead_lead_outs(&at(true, [Square, Open]), T),
        [Some(T), None]
    );
    let s = at(false, [Square, Ramp { run }]);
    let back = super::tools::ramp_back(&s, T, run);
    assert!(back > T);
    // The line end has none; the ramp after the arc its back besides.
    assert_eq!(super::bead_lead_outs(&s, T), [None, Some(T + back)]);
    assert_eq!(
        super::bead_lead_outs(&at(false, [Open, Round]), T),
        [None, None]
    );
    // A path ending in lines has none at all.
    let straight = open_bead_at(true, Flat, [Square, Ramp { run }]);
    assert_eq!(super::bead_lead_outs(&straight, T), [None, None]);
}

/// Round ends glued (ryukei 37, #1541) give the old join's tools: equal
/// counts and face names, volumes, both checks clean, no wider edges.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "the old join's tangent unions: minutes in debug"
)]
fn round_ends_glued_match_the_old_join() {
    use super::super::{BeadEnd, BeadProfile};
    use super::tools::JOIN_ONLY;
    let straight =
        || vec![super::section::line(1, Point2::new(0.0, 0.0), Point2::new(0.06, 0.0)).unwrap()];
    let vol = |b: &Body| {
        crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default())
            .unwrap()
            .volume
            .value()
    };
    let widest = |b: &Body| {
        b.edges()
            .map(|e| b.edges[e].tolerance.get())
            .fold(0.0, f64::max)
    };
    let names = |b: &Body| {
        let mut n: Vec<_> = b.faces().map(|f| b.faces[f].name).collect();
        n.sort();
        n
    };
    for (path, chain) in [("line", straight()), ("arc", bend_chain())] {
        for (w, profile) in [(0.005, BeadProfile::Round), (0.010, BeadProfile::Flat)] {
            for up in [true, false] {
                for ends in [
                    [BeadEnd::Round, BeadEnd::Round],
                    [BeadEnd::Round, BeadEnd::Open],
                    [BeadEnd::Square, BeadEnd::Round],
                ] {
                    let mut s = bead_at(up, w, profile);
                    s.chain = chain.clone();
                    if let FormShape::Bead { ends: e, .. } = &mut s.shape {
                        *e = ends;
                    }
                    let what = format!("{path} {profile:?} up {up} {ends:?}");
                    let t0 = std::time::Instant::now();
                    let glued = super::tools::tools(OpKey(3), OpKey(4), &s, T).unwrap();
                    let tg = t0.elapsed();
                    JOIN_ONLY.with(|j| j.set(true));
                    let t1 = std::time::Instant::now();
                    let joined = super::tools::tools(OpKey(3), OpKey(4), &s, T);
                    let tj = t1.elapsed();
                    JOIN_ONLY.with(|j| j.set(false));
                    let joined = joined.unwrap();
                    eprintln!("{what}: glued {tg:?}, joined {tj:?}");
                    for (g, j) in [(&glued.0, &joined.0), (&glued.1, &joined.1)] {
                        assert_eq!(g.faces().count(), j.faces().count(), "{what}");
                        assert_eq!(g.edges().count(), j.edges().count(), "{what}");
                        assert_eq!(g.vertices().count(), j.vertices().count(), "{what}");
                        assert_eq!(names(g), names(j), "{what}");
                        let (vg, vj) = (vol(g), vol(j));
                        assert!((vg - vj).abs() <= 1e-12 * vj, "{what}: {vg} {vj}");
                        assert!(crate::check::check(g).is_empty(), "{what}");
                        assert!(crate::check::check_intersections(g).is_empty(), "{what}");
                        assert!(
                            widest(g) <= widest(j) * 1.0001,
                            "{what}: {} {}",
                            widest(g),
                            widest(j)
                        );
                    }
                }
            }
        }
    }
}

/// `region_at`'s plate, 120 × 80 × 1 mm, with an offset 2 mm high pressed
/// into it and `cut` taken out, and the offset as the part then holds it.
fn cut_offset(up: bool, cut: &Body) -> (Body, Form) {
    let plate = crate::primitive::block(OpKey(1), 0.12, 0.08, T, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let spec = region_at(
        up,
        FormShape::Offset {
            height: 0.002,
            run: 0.002,
        },
    );
    let options = SheetOptions::default();
    let (formed, j) = super::form(
        OpKey(6),
        &plate,
        core::slice::from_ref(&spec),
        &options,
        &[],
    )
    .unwrap();
    let made = super::forms_made(&formed, &j, [&spec]).remove(0);
    let tools = [Tool {
        key: ToolKey(8),
        body: cut,
        place: Rigid::IDENTITY,
    }];
    let (out, j) = boolean(OpKey(9), BooleanOp::Subtract, &formed, &tools).unwrap();
    let made = super::form_renamed(&made, &j);
    (out, made)
}

/// #2244: a hole through an offset's raised plate is the form's: the part
/// is still a sheet, and the flat shows the hole, seen from either side.
#[test]
fn a_hole_through_an_offsets_floor_is_read_and_drawn() {
    let r = 0.0015;
    let hole = crate::primitive::cylinder(
        OpKey(7),
        r,
        0.02,
        &Rigid::translation(Vector3::new(0.06, 0.04, -0.01)),
    )
    .unwrap()
    .0;
    let slot = crate::primitive::block(
        OpKey(7),
        0.004,
        0.003,
        0.02,
        &Rigid::translation(Vector3::new(0.058, 0.0385, -0.01)),
    )
    .unwrap()
    .0;
    let options = SheetOptions::default();
    for up in [true, false] {
        for (cut, area, walls) in [
            (&hole, core::f64::consts::PI * r * r, 1),
            (&slot, 0.004 * 0.003, 4),
        ] {
            let (b, form) = cut_offset(up, cut);
            let m = recognize_with(&b, &options, core::slice::from_ref(&form)).unwrap();
            assert_eq!((m.flanges.len(), m.forms.len()), (1, 1), "{up}");
            assert_eq!(m.forms[0].cuts.len(), walls, "{up}");
            assert!((m.thickness - T).abs() < 1e-12);
            let spec = super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5));
            let u = super::super::unfold(OpKey(5), &b, &m, &spec).unwrap();
            // The plate's outline and the cut, and no rim.
            assert_eq!(u.pattern.loops.len(), 2, "{up}: {:?}", u.pattern.loops);
            assert!(u.pattern.loops[0].outer && !u.pattern.loops[1].outer);
            let got = u.pattern.loops[1].area();
            assert!((got + area).abs() < 1e-12, "{up}: {got} {area}");
            let again = super::super::redraw_with(
                &u.body,
                &u.pattern,
                &options,
                core::slice::from_ref(&form),
            )
            .unwrap();
            assert_eq!(again, u.pattern, "{up}");
        }
    }
}

/// `region_at`'s plate with `cut` taken out, then its offset pressed: the
/// part, the offset as it holds it, and the first cut's wall's name.
fn offset_over(up: bool, cut: &Body) -> (Result<(Body, Form), crate::Error>, Body) {
    let plate = crate::primitive::block(OpKey(1), 0.12, 0.08, T, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [Tool {
        key: ToolKey(8),
        body: cut,
        place: Rigid::IDENTITY,
    }];
    let (holed, _) = boolean(OpKey(9), BooleanOp::Subtract, &plate, &tools).unwrap();
    let shape = FormShape::Offset {
        height: 0.002,
        run: 0.002,
    };
    let spec = region_at(up, shape);
    let options = SheetOptions::default();
    let specs = core::slice::from_ref(&spec);
    let out = super::form(OpKey(6), &holed, specs, &options, &[]);
    let out = out.map(|(b, j)| {
        let made = super::forms_made(&b, &j, [&spec]).remove(0);
        (b, made)
    });
    (out, holed)
}

fn drill(r: f64, x: f64, y: f64) -> Body {
    let at = Rigid::translation(Vector3::new(x, y, -0.01));
    crate::primitive::cylinder(OpKey(7), r, 0.02, &at)
        .unwrap()
        .0
}

/// #2639: a hole wholly under the raised plate goes up with it, as if cut
/// after the form: the same volume, faces and flat.
#[test]
fn an_offset_pressed_over_holes_is_as_if_they_were_cut_after() {
    let slot = crate::primitive::block(
        OpKey(7),
        0.004,
        0.003,
        0.02,
        &Rigid::translation(Vector3::new(0.058, 0.0385, -0.01)),
    )
    .unwrap()
    .0;
    let options = SheetOptions::default();
    let vol = |b: &Body| {
        let m = crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default());
        m.unwrap().volume.value()
    };
    for up in [true, false] {
        for (cut, walls) in [(&drill(0.0015, 0.06, 0.04), 1), (&slot, 4)] {
            let (b, form) = offset_over(up, cut).0.unwrap();
            let (after, form_after) = cut_offset(up, cut);
            assert!(crate::check::check(&b).is_empty(), "{up}");
            assert!((vol(&b) - vol(&after)).abs() < 1e-15, "{up}");
            assert_eq!(b.faces().count(), after.faces().count(), "{up}");
            let flat = |b: &Body, form: &Form| {
                let m = recognize_with(b, &options, core::slice::from_ref(form)).unwrap();
                assert_eq!(m.forms[0].cuts.len(), walls, "{up}");
                let spec = super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5));
                let u = super::super::unfold(OpKey(5), b, &m, &spec).unwrap();
                u.pattern.loops.iter().map(|l| l.area()).collect::<Vec<_>>()
            };
            let (got, want) = (flat(&b, &form), flat(&after, &form_after));
            assert_eq!(got.len(), 2, "{up}");
            for (g, w) in got.iter().zip(&want) {
                assert!((g - w).abs() < 1e-12, "{up}: {g} {w}");
            }
        }
    }
}

/// #2639: a hole under the ramp, or across its edge with the plate, has no
/// true shape once pressed. It is refused, naming the hole's wall.
#[test]
fn an_offset_over_a_hole_its_ramp_reaches_is_refused_by_the_hole() {
    // The plate's flat part ends `lead` = 2.5 mm inside x = 75 mm.
    for x in [0.0755, 0.0725] {
        let (out, holed) = offset_over(true, &drill(0.001, x, 0.04));
        let round = |f: &crate::topo::FaceId| {
            let s = &holed.surfaces[holed.faces[*f].surface];
            matches!(s, crate::geom::Surface::Cylinder(_))
        };
        let wall = holed.faces[holed.faces().find(round).unwrap()].name;
        let e = out.unwrap_err();
        let crate::Error::InvalidSheetMetal(SheetMetalError::FormOffFlange { face, .. }) = e else {
            panic!("{e:?}");
        };
        assert_eq!(face, wall, "{x}");
    }
}

/// #2639: an earlier form under the raised plate isn't a hole in the
/// sheet, though the sheet is missing there.
#[test]
fn an_offset_over_an_earlier_form_is_still_refused() {
    let plate = crate::primitive::block(OpKey(1), 0.12, 0.08, T, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let options = SheetOptions::default();
    let dimple = FormSpec {
        key: Name::from_u128(77),
        ..at(0.06, 0.04, false, DIMPLE)
    };
    let specs = core::slice::from_ref(&dimple);
    let (b, j) = super::form(OpKey(6), &plate, specs, &options, &[]).unwrap();
    let made = super::forms_made(&b, &j, [&dimple]);
    let shape = FormShape::Offset {
        height: 0.002,
        run: 0.002,
    };
    let e = super::form(OpKey(10), &b, &[region_at(true, shape)], &options, &made).unwrap_err();
    assert!(
        matches!(
            e,
            crate::Error::InvalidSheetMetal(SheetMetalError::FormOffFlange { .. })
        ),
        "{e:?}"
    );
}

/// A cut that reaches the offset's ramp has no true shape in the flat, and
/// is refused as before.
#[test]
fn a_cut_into_an_offsets_ramp_is_still_refused() {
    let slot = crate::primitive::block(
        OpKey(7),
        0.006,
        0.003,
        0.02,
        &Rigid::translation(Vector3::new(0.071, 0.0385, -0.01)),
    )
    .unwrap()
    .0;
    let (b, form) = cut_offset(true, &slot);
    assert!(recognize_with(&b, &SheetOptions::default(), &[form]).is_err());
}

/// Review probe: pressed over holes against holes cut after, at random.
#[test]
fn zz_review_over_is_after() {
    use ryukei_testkit::Lcg;
    use std::collections::BTreeMap;
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|x| x.parse().ok()).unwrap_or(d);
    let (n, shard) = (env("N", 60), env("SHARD", 0));
    let mut tally: BTreeMap<String, u32> = BTreeMap::new();
    let options = SheetOptions::default();
    for seed in shard * 1_000_000..shard * 1_000_000 + n {
        let mut g = Lcg::new((0x2725 + seed).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut f = |lo: f64, hi: f64| lo + (hi - lo) * g.next_f64(0., 1.);
        let up = f(0., 1.) < 0.5;
        let open = f(0., 1.) < 0.3;
        let (height, run) = (f(0.0012, 0.004), f(0.001, 0.004));
        let radius = f(0.0002, 0.0012);
        let shape = FormShape::Offset { height, run };
        // the loop's box in the world
        let (spec, [x0, x1, y0, y1], rc) = if open {
            let s = FormSpec { shape, radius, ..edge_strip(up) };
            let mut b = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
            for g in &s.chain {
                for p in [g.curve.point(g.t0), g.curve.point(g.t1)] {
                    b = [b[0].min(p.x), b[1].max(p.x), b[2].min(p.y), b[3].max(p.y)];
                }
            }
            (s, b, 0.004)
        } else {
            let (w, h, rc) = (f(0.02, 0.04), f(0.018, 0.03), f(0.0045, 0.008));
            let s = FormSpec { radius, chain: rounded_rect(0., 0., w, h, rc, f(0., 1.) < 0.5), ..at(0.06, 0.04, up, shape) };
            (s, [0.06 - 0.5 * w, 0.06 + 0.5 * w, 0.04 - 0.5 * h, 0.04 + 0.5 * h], rc)
        };
        let lead = radius + 2.0 * T;
        let plate = crate::primitive::block(OpKey(1), 0.12, 0.08, T, &Rigid::IDENTITY).unwrap().0;
        let lift = if up { height } else { -height };
        let count = 1 + (f(0., 2.999) as usize);
        let (mut flat_tools, mut up_tools, mut clear, mut what) = (vec![], vec![], f64::INFINITY, String::new());
        for k in 0..count {
            let kind = (f(0., 6.999)) as u32;
            let (hx, hy) = (f(0.0005, 0.004), f(0.0005, 0.004));
            let edgy = f(0., 1.) < 0.35;
            let (mut cx, mut cy) = (f(x0 + lead + hx, x1 - lead - hx), f(y0 + lead + hy, y1 - lead - hy));
            if edgy {
                // against the plate's edge, by a hair or by a lot
                let d = [0., 1e-9, -1e-9, 2e-8, -2e-8, 1e-6, -1e-6, 1e-4, -1e-4, -3e-3, -8e-3][(f(0., 10.999)) as usize];
                if f(0., 1.) < 0.5 { cx = x1 - lead - hx - d } else { cy = y1 - lead - hy - d }
            }
            if open && kind == 5 { cy = 0.0 }
            let at = |z: f64| Rigid::translation(Vector3::new(cx, cy, z));
            let key = OpKey(700 + k as u128);
            let block = |z: f64, h: f64| crate::primitive::block(key, 2. * hx, 2. * hy, h, &Rigid::translation(Vector3::new(cx - hx, cy - hy, z))).unwrap().0;
            let (b, lifted) = match kind {
                0 | 1 => (crate::primitive::cylinder(key, hx, 0.04, &at(-0.02)).unwrap().0, false),
                2 | 3 | 5 => (block(-0.02, 0.04), false),
                4 => (block(-0.02, 0.0205), true), // a blind pocket from below
                _ => (crate::primitive::frustum(key, hx, hx + 0.003, 0.003, &at(-0.001)).unwrap().0, true),
            };
            let reach = if kind == 6 { hx + 0.003 } else { hx };
            let ry = if kind < 2 { hx } else if kind == 6 { reach } else { hy };
            let round_corner = (rc - lead).max(0.) * 0.3;
            let mut c = (cx - reach - x0 - lead).min(x1 - lead - cx - reach).min(y1 - lead - cy - ry);
            if !open { c = c.min(cy - ry - y0 - lead) }
            clear = clear.min(c - round_corner);
            what += &format!(" k{kind}@{cx:.6},{cy:.6}±{reach:.6},{ry:.6}");
            flat_tools.push((k, b.clone(), 0.0));
            up_tools.push((k, b, if lifted { lift } else { 0.0 }));
        }
        let place = |v: &'_ [(usize, Body, f64)]| -> Vec<(ToolKey, Body, Rigid)> {
            v.iter().map(|(k, b, z)| (ToolKey(50 + *k as u128), b.clone(), Rigid::translation(Vector3::new(0., 0., *z)))).collect()
        };
        let cut = |a: &Body, v: &[(usize, Body, f64)]| {
            let t = place(v);
            let t: Vec<Tool> = t.iter().map(|(key, body, place)| Tool { key: *key, body, place: *place }).collect();
            boolean(OpKey(9), BooleanOp::Subtract, a, &t)
        };
        let Ok((holed, _)) = cut(&plate, &flat_tools) else { *tally.entry("cut refused".into()).or_default() += 1; continue };
        let specs = core::slice::from_ref(&spec);
        let over = super::form(OpKey(6), &holed, specs, &options, &[]);
        let plain = match super::form(OpKey(6), &plate, specs, &options, &[]) {
            Ok(x) => x,
            Err(_) => { *tally.entry(format!("form refused; over ok {}", over.is_ok())).or_default() += 1; continue }
        };
        let after = cut(&plain.0, &up_tools);
        let tag = format!("seed {seed} up{up} open{open} clear {clear:.3e}{what}");
        let (b, j) = match over {
            Err(e) => {
                let e: String = format!("{e:?}").chars().take(60).collect();
                let sheet = recognize(&holed, &options).is_ok();
                let k = if !sheet { "refused, holed isn't a sheet".into() } else if clear > 1e-7 { println!("OVER-REFUSED {tag} {e}"); format!("OVER-REFUSED {e}") } else { "refused, not clear".to_string() };
                *tally.entry(k).or_default() += 1;
                continue;
            }
            Ok(x) => x,
        };
        let made = super::forms_made(&b, &j, [&spec]);
        let mut bad = vec![];
        if !crate::check::check(&b).is_empty() { bad.push("check".to_string()) }
        match after {
            Err(e) => bad.push(format!("after refused {e:?}").chars().take(80).collect()),
            Ok((a, j2)) => {
                let vol = |b: &Body| crate::measure::mass(b, 1.0, &crate::measure::MassOptions::default()).unwrap().volume.value();
                let dv = vol(&b) - vol(&a);
                if dv.abs() > 1e-14 { bad.push(format!("volume {dv:e} of {:e}", vol(&a))) }
                let c = |b: &Body| (b.faces().count(), b.edges().count(), b.vertices().count());
                if c(&b) != c(&a) { bad.push(format!("counts {:?} {:?}", c(&b), c(&a))) }
                for _ in 0..300 {
                    let p = Point3::new(f(x0 - 0.008, x1 + 0.008), f((y0 - 0.008).max(-0.001), y1 + 0.008), f(-height - T, height + 2. * T));
                    use crate::intersect::{Inclusion, point_in_body};
                    if let (Ok(p1), Ok(p2)) = (point_in_body(&b, p), point_in_body(&a, p))
                        && p1 != p2 && p1 != Inclusion::On && p2 != Inclusion::On { bad.push(format!("point {p:?} {p1:?} {p2:?}")); break }
                }
                let fa = vec![super::form_renamed(&super::forms_made(&plain.0, &plain.1, [&spec])[0], &j2)];
                let flat = |b: &Body, m: &[Form]| -> Result<Vec<f64>, String> {
                    let m = recognize_with(b, &options, m).map_err(|e| format!("{e:?}"))?;
                    let u = super::super::unfold(OpKey(5), b, &m, &super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5))).map_err(|e| format!("{e:?}"))?;
                    let mut v: Vec<f64> = u.pattern.loops.iter().map(|l| l.area()).collect();
                    v.sort_by(f64::total_cmp);
                    Ok(v)
                };
                match (flat(&b, &made), flat(&a, &fa)) {
                    (Ok(x), Ok(y)) => if x.len() != y.len() || x.iter().zip(&y).any(|(a, b)| (a - b).abs() > 1e-11) { bad.push(format!("flat {x:?} {y:?}")) },
                    (Err(_), Err(_)) => bad.push("both flats refused".into()),
                    (x, y) => bad.push(format!("flat over {x:?} after {y:?}").chars().take(200).collect()),
                }
            }
        }
        let k = if bad.is_empty() { if clear < -2e-8 { println!("ACCEPTED-UNCLEAR {tag}"); "accepted and same, though not clear" } else { "accepted and same" } } else { println!("DIFFERENT {tag} {bad:?}"); "DIFFERENT" };
        *tally.entry(k.into()).or_default() += 1;
    }
    println!("TALLY {tally:#?}");
}
