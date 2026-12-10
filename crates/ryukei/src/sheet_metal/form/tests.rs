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
    let s = bent(&[Point2::new(0.0, 0.0), Point2::new(0.01, 0.0)], 0.001, 0.001, false).unwrap();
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
        assert!((r - 0.0005).abs() < 1e-15 || (r - 0.0015).abs() < 1e-15, "{r}");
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
    boolean(OpKey(4), BooleanOp::Unite, &plate, &tools).unwrap().0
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
    }
}

#[test]
fn a_forms_faces_are_set_aside_and_it_joins_its_flange() {
    let b = bossed();
    assert!(recognize(&b, &SheetOptions::default()).is_err());
    let form = boss_form(&b);
    assert_eq!(form.faces.len(), 5);
    let m = recognize_with(&b, &SheetOptions::default(), &[form.clone()]).unwrap();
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
    let m = recognize_with(&b, &SheetOptions::default(), &[form.clone()]).unwrap();
    let spec = super::super::UnfoldSpec::all(super::super::Allowance::KFactor(0.5));
    let u = super::super::unfold(OpKey(5), &b, &m, &spec).unwrap();
    let again =
        super::super::redraw_with(&u.body, &u.pattern, &SheetOptions::default(), &[form]).unwrap();
    assert_eq!(again, u.pattern);
}
