//! Every long entry point under a work budget and a cancel (plan 15.A):
//! it charges, the same units on one thread and eight, a budget of what it
//! spends is enough, one unit less is `BudgetExceeded` (judged alike on
//! every thread count), and a cancel set before it starts is `Cancelled`.

use ryukei::Error;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::name::Derive;
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::work::Work;
use std::sync::atomic::AtomicBool;

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

/// What `call` spends, after checking the rules above.
fn bounded<T>(name: &str, call: impl Fn(&Work) -> Result<T, Error> + Sync) -> u64
where
    T: Send + std::fmt::Debug,
{
    let free = Work::unlimited();
    if let Err(e) = call(&free) {
        panic!("{name}: {e:?}");
    }
    let spent = free.spent();
    assert!(spent > 0, "{name} charged nothing");
    let mut over = Vec::new();
    for threads in [1, 8] {
        let pool = pool(threads);
        let w = Work::unlimited();
        pool.install(|| call(&w)).unwrap();
        assert_eq!(w.spent(), spent, "{name} on {threads} threads");
        let w = Work::unlimited().with_budget(spent);
        assert!(
            pool.install(|| call(&w)).is_ok(),
            "{name}: a budget of what it spends"
        );
        let w = Work::unlimited().with_budget(spent - 1);
        match pool.install(|| call(&w)) {
            Err(Error::BudgetExceeded { spent: s, budget }) => {
                assert_eq!(budget, spent - 1);
                assert!(s > budget);
                over.push(s);
            }
            other => panic!("{name} on {threads} threads, one unit short: {other:?}"),
        }
    }
    assert_eq!(
        over[0], over[1],
        "{name}: where it stops depends on threads"
    );
    let flag = AtomicBool::new(true);
    let w = Work::unlimited().with_cancel(&flag);
    assert!(
        matches!(call(&w), Err(Error::Cancelled)),
        "{name}: cancelled"
    );
    spent
}

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

/// A 10 mm cube with a 3 mm rod through it: a boolean of a few traces.
fn drilled() -> Body {
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let (rod, _) = primitive::cylinder(OpKey(2), 0.0015, 0.02, &at(0.005, 0.005, -0.005)).unwrap();
    let tool = Tool {
        key: ToolKey(1),
        body: &rod,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(3), BooleanOp::Subtract, &cube, &[tool])
        .unwrap()
        .0
}

#[test]
fn the_check_is_bounded() {
    let body = drilled();
    let spent = bounded("check_intersections", |w| {
        ryukei::check::check_intersections_with(&body, w)
    });
    let w = Work::unlimited();
    assert_eq!(
        ryukei::check::check_intersections_with(&body, &w).unwrap(),
        ryukei::check::check_intersections(&body)
    );
    eprintln!("check_intersections: {spent} units");
}

#[test]
fn a_boolean_is_bounded() {
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let (rod, _) = primitive::cylinder(OpKey(2), 0.0015, 0.02, &at(0.005, 0.005, -0.005)).unwrap();
    let (ball, _) = primitive::sphere(OpKey(4), 0.003, &at(0.01, 0.01, 0.01)).unwrap();
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &rod,
            place: Rigid::IDENTITY,
        },
        Tool {
            key: ToolKey(2),
            body: &ball,
            place: Rigid::IDENTITY,
        },
    ];
    let plain = boolean(OpKey(3), BooleanOp::Subtract, &cube, &tools)
        .unwrap()
        .0;
    let spent = bounded("boolean", |w| {
        ryukei::boolean::boolean_with(OpKey(3), BooleanOp::Subtract, &cube, &tools, w)
    });
    let w = Work::unlimited();
    let (with, _) =
        ryukei::boolean::boolean_with(OpKey(3), BooleanOp::Subtract, &cube, &tools, &w).unwrap();
    assert_eq!(with.dump(), plain.dump());
    eprintln!("boolean: {spent} units");
}

#[test]
fn a_mesh_is_bounded() {
    use ryukei::mesh::{MeshParams, tessellate, tessellate_with};
    let body = drilled();
    let params = MeshParams::new(1e-5, 0.3);
    let plain = tessellate(&body, &params).unwrap();
    let spent = bounded("tessellate", |w| tessellate_with(&body, &params, w));
    let w = Work::unlimited();
    let with = tessellate_with(&body, &params, &w).unwrap();
    assert_eq!(with.positions, plain.positions);
    eprintln!("tessellate: {spent} units");
}

#[test]
fn healing_is_bounded() {
    use ryukei::heal::{HealOptions, heal, heal_with, seamed};
    let body = drilled();
    let shape = seamed(&body, 1e-7).unwrap();
    let plain = heal(OpKey(7), &shape, &HealOptions::default()).unwrap().0;
    let spent = bounded("heal", |w| {
        heal_with(OpKey(7), &shape, &HealOptions::default(), w)
    });
    let w = Work::unlimited();
    let with = heal_with(OpKey(7), &shape, &HealOptions::default(), &w)
        .unwrap()
        .0;
    assert_eq!(with.dump(), plain.dump());
    eprintln!("heal: {spent} units");
}

#[test]
fn a_reference_is_bounded() {
    use ryukei::heal::{ReferenceOptions, reference, reference_with, seamed};
    let body = drilled();
    let shape = seamed(&body, 1e-7).unwrap();
    let opts = ReferenceOptions::default();
    let plain = reference(OpKey(7), &shape, &opts).unwrap().0;
    let spent = bounded("reference", |w| reference_with(OpKey(7), &shape, &opts, w));
    let w = Work::unlimited();
    let with = reference_with(OpKey(7), &shape, &opts, &w).unwrap().0;
    assert_eq!(with.dump(), plain.dump());
    eprintln!("reference: {spent} units");
}

#[test]
fn a_blend_is_bounded() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend, blend_with};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let edge = cube.edges().next().unwrap();
    let blends = [EdgeBlend {
        edge: cube.edge(edge).unwrap().name,
        kind: BlendKind::Fillet { radius: 0.002 },
    }];
    let plain = blend(OpKey(5), &cube, &blends).unwrap().0;
    let spent = bounded("blend", |w| blend_with(OpKey(5), &cube, &blends, w));
    let w = Work::unlimited();
    assert_eq!(
        blend_with(OpKey(5), &cube, &blends, &w).unwrap().0.dump(),
        plain.dump()
    );
    eprintln!("blend: {spent} units");
}

#[test]
fn offsets_and_shells_are_bounded() {
    use ryukei::offset::{OffsetSpec, ShellSpec, offset_body_with, shell_with};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let grown = OffsetSpec {
        distance: 0.001,
        faces: vec![],
    };
    let spent = bounded("offset_body", |w| {
        offset_body_with(OpKey(8), &cube, &grown, w)
    });
    eprintln!("offset_body: {spent} units");
    let hollow = ShellSpec {
        thickness: 0.001,
        outward: false,
        open: vec![],
        faces: vec![],
    };
    let spent = bounded("shell", |w| shell_with(OpKey(9), &cube, &hollow, w));
    eprintln!("shell: {spent} units");
}

#[test]
fn tweaks_are_bounded() {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{
        MoveSpec, OffsetFacesSpec, ReplaceSpec, Topology, move_faces_with, offset_faces_with,
        replace_faces_with,
    };
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let top = Name::derive(OpKey(1), Role::Face(FaceRole::PlusZ), &[]);
    let side = Name::derive(OpKey(1), Role::Face(FaceRole::PlusX), &[]);
    let up = MoveSpec {
        faces: vec![top],
        motion: Rigid::translation(ryukei::geom::Vector3::new(0.0, 0.0, 0.002)),
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let spent = bounded("move_faces", |w| move_faces_with(OpKey(8), &cube, &up, w));
    eprintln!("move_faces: {spent} units");
    let out = OffsetFacesSpec {
        faces: vec![(top, 0.001), (side, 0.002)],
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let spent = bounded("offset_faces", |w| {
        offset_faces_with(OpKey(8), &cube, &out, w)
    });
    eprintln!("offset_faces: {spent} units");
    let plane = ryukei::geom::Surface::Plane(ryukei::geom::Plane::new(
        ryukei::geom::Frame::new(
            ryukei::geom::Point3::new(0.0, 0.0, 0.012),
            ryukei::geom::Vector3::new(0.0, 0.0, 1.0),
            ryukei::geom::Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let flush = ReplaceSpec {
        faces: vec![(top, plane)],
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let spent = bounded("replace_faces", |w| {
        replace_faces_with(OpKey(8), &cube, &flush, w)
    });
    eprintln!("replace_faces: {spent} units");
}

#[test]
fn drafts_are_bounded() {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{DraftFace, DraftSpec, Hinge, Topology, draft_with};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let walls = [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
    ]
    .map(|r| Name::derive(OpKey(1), Role::Face(r), &[]));
    let spec = DraftSpec {
        pull: ryukei::geom::UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        angle: 0.05,
        hinge: Hinge::Neutral {
            origin: ryukei::geom::Point3::ORIGIN,
        },
        faces: walls
            .iter()
            .map(|&face| DraftFace {
                face,
                angle: None,
                flip: false,
            })
            .collect(),
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let spent = bounded("draft", |w| draft_with(OpKey(8), &cube, &spec, w));
    eprintln!("draft: {spent} units");
}

#[test]
fn re_trims_are_bounded() {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{DraftFace, DraftSpec, Hinge, Topology, draft_with};
    // A small box's −x wall drafted past its +x wall: the fixed engine
    // refuses and the re-trim builds a wedge.
    let (b, _) = primitive::block(OpKey(1), 0.01, 0.006, 0.004, &Rigid::IDENTITY).unwrap();
    let wall = Name::derive(OpKey(1), Role::Face(FaceRole::MinusX), &[]);
    let spec = DraftSpec {
        pull: ryukei::geom::UnitVector3::exact(ryukei::geom::Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        angle: 1.3,
        hinge: Hinge::Neutral {
            origin: ryukei::geom::Point3::ORIGIN,
        },
        faces: vec![DraftFace {
            face: wall,
            angle: None,
            flip: false,
        }],
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let spent = bounded("re-trim", |w| draft_with(OpKey(8), &b, &spec, w));
    eprintln!("re-trim: {spent} units");
}

/// The near boxes' twin (plan 20.B): bounded, the same units on one
/// thread and eight, each rung build within its cap.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_near_boxes_twin_is_bounded() {
    use ryukei_testkit::near_boxes::{drilled, spec};
    let d = drilled();
    let spec = spec(&d);
    let spent = bounded("near boxes' twin", |w| {
        ryukei::tweak::delete_faces_with(OpKey(0x20b5), &d, &spec, w)
    });
    println!("near boxes' twin: {spent} units");
}

/// The pinned faces' twin (plan 21.A): bounded, the same units on one
/// thread and eight, each rung build within its cap.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_pinned_faces_twin_is_bounded() {
    use ryukei_testkit::pinned_faces::{slotted, spec};
    let b = slotted();
    let spec = spec(&b);
    let spent = bounded("pinned faces' twin", |w| {
        ryukei::tweak::delete_faces_with(OpKey(0x21a5), &b, &spec, w)
    });
    println!("pinned faces' twin: {spent} units");
}

/// The near_room twin (plan 22.A): bounded, the same units on one thread
/// and eight, each rung build and each adjusted build within its cap.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_near_room_twin_is_bounded() {
    use ryukei_testkit::near_room::{slotted, spec};
    let b = slotted();
    let spec = spec(&b);
    let spent = bounded("near_room twin", |w| {
        ryukei::tweak::delete_faces_with(OpKey(0x22a5), &b, &spec, w)
    });
    println!("near_room twin: {spent} units");
}

/// The slit_seeds twin (plan 22.C): bounded, the same units on one
/// thread and eight, each rung build within its cap and the seed retry's
/// walk charged.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_slit_seeds_twin_is_bounded() {
    use ryukei_testkit::slit_seeds::{rounded, spec};
    let b = rounded();
    let spec = spec(&b);
    let spent = bounded("slit_seeds twin", |w| {
        ryukei::tweak::delete_faces_with(OpKey(0x22c5), &b, &spec, w)
    });
    println!("slit_seeds twin: {spent} units");
}

/// The ruled_pin twin (plan 22.D): bounded, the same units on one thread
/// and eight, the closed form's charts, roots and spans charged.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_ruled_pin_twin_is_bounded() {
    use ryukei::boolean::boolean_with;
    use ryukei_testkit::ruled_pin::{BITE, bored, pin};
    let (b, p) = (bored(BITE), pin());
    let spent = bounded("ruled_pin twin", |w| {
        let tools = [Tool {
            key: ToolKey(2),
            body: &p,
            place: Rigid::IDENTITY,
        }];
        boolean_with(OpKey(0x22d4), BooleanOp::Subtract, &b, &tools, w)
    });
    println!("ruled_pin twin: {spent} units");
}

/// The released_pin twin (plan 23.A): bounded, the same units on one
/// thread and eight, each rung build, adjusted build and released build
/// within its cap. The delete refuses `HealAmbiguous` (census VIII), the
/// answer it is bounded to; any other refusal fails.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_released_pin_twin_is_bounded() {
    use ryukei::TweakError;
    use ryukei_testkit::released_pin::{slotted, spec};
    let b = slotted();
    let spec = spec(&b);
    let spent = bounded(
        "released_pin twin",
        |w| match ryukei::tweak::delete_faces_with(OpKey(0x23a5), &b, &spec, w) {
            Err(Error::InvalidTweak(TweakError::HealAmbiguous { .. })) => Ok(()),
            r => r.map(|_| ()),
        },
    );
    println!("released_pin twin: {spent} units");
}

/// A delete that can't be made (plan 23.B): a slab's side, which no rung
/// closes. Bounded like any call: the same units on one thread and eight,
/// a budget of what it spends refuses as unbudgeted, one unit short
/// answers `BudgetExceeded`, a cancel answers `Cancelled`. Its refusal is
/// the answer bounded.
#[test]
fn a_refused_delete_is_bounded() {
    use ryukei::TweakError;
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{DeleteSpec, Heal, delete_faces_with};
    let (b, _) = primitive::block(OpKey(0x23b0), 0.01, 0.006, 0.004, &Rigid::IDENTITY).unwrap();
    let spec = DeleteSpec {
        faces: vec![Name::derive(
            OpKey(0x23b0),
            Role::Face(FaceRole::PlusX),
            &[],
        )],
        heal: Heal::Grow,
    };
    let spent = bounded("a slab's side", |w| {
        match delete_faces_with(OpKey(0x23b1), &b, &spec, w) {
            Err(Error::InvalidTweak(TweakError::GapNotHealed { .. })) => Ok(()),
            r => r.map(|_| ()),
        }
    });
    println!("a slab's side: {spent} units");
}

/// The partial_deletes twin (plan 23.C): bounded like any call. The same
/// units and body on one thread and eight; a budget of what it spends
/// answers as unbudgeted; a cancel answers `Cancelled`. One unit short
/// keeps the unit being settled with `BudgetExceeded` (the partial delete
/// settles its own budget), so `bounded`'s `BudgetExceeded` rule is
/// replaced by that check here.
#[test]
fn the_partial_deletes_twin_is_bounded() {
    use ryukei::tweak::{DeleteBlends, delete_blends_partial_with};
    use ryukei_testkit::partial_deletes::{MAX_SIZE, body};
    let b = body();
    let spec = DeleteBlends {
        max_size: Some(MAX_SIZE),
        ..Default::default()
    };
    let key = OpKey(0x23cb);
    let free = Work::unlimited();
    let (o, j, r) = delete_blends_partial_with(key, &b, &spec, &free).unwrap();
    let spent = free.spent();
    for threads in [1, 8] {
        let w = Work::unlimited();
        let (o2, j2, r2) = pool(threads)
            .install(|| delete_blends_partial_with(key, &b, &spec, &w))
            .unwrap();
        assert_eq!(w.spent(), spent, "{threads} threads");
        assert_eq!(o.dump(), o2.dump(), "{threads} threads");
        assert_eq!((&j, &r), (&j2, &r2), "{threads} threads");
        let w = Work::unlimited().with_budget(spent);
        let (o3, _, r3) = pool(threads)
            .install(|| delete_blends_partial_with(key, &b, &spec, &w))
            .unwrap();
        assert_eq!(
            (o.dump(), &r),
            (o3.dump(), &r3),
            "{threads} threads: a budget of all"
        );
        let w = Work::unlimited().with_budget(spent - 1);
        let (_, _, r1) = pool(threads)
            .install(|| delete_blends_partial_with(key, &b, &spec, &w))
            .unwrap();
        assert!(
            r1.kept
                .iter()
                .any(|k| matches!(k.cause, Error::BudgetExceeded { .. })),
            "{threads} threads: {:?}",
            r1.kept
        );
    }
    let flag = AtomicBool::new(true);
    let w = Work::unlimited().with_cancel(&flag);
    assert!(matches!(
        delete_blends_partial_with(key, &b, &spec, &w),
        Err(Error::Cancelled)
    ));
    println!("partial_deletes twin: {spent} units");
}

#[test]
fn thickening_a_sheet_is_bounded() {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::offset::{ThickenSpec, thicken_with};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let top = Name::derive(OpKey(1), Role::Face(FaceRole::PlusZ), &[]);
    let (open, _) = ryukei::sheet::remove(OpKey(2), &cube, &[top]).unwrap();
    let spec = ThickenSpec {
        front: 0.001,
        back: 0.0005,
        faces: vec![],
    };
    let spent = bounded("thicken", |w| thicken_with(OpKey(10), &open, &spec, w));
    eprintln!("thicken: {spent} units");
}

#[test]
fn blending_a_sheet_is_bounded() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend_with};
    use ryukei::name::{FaceRole, Name, Role};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let face = |r| Name::derive(OpKey(1), Role::Face(r), &[]);
    let (open, _) = ryukei::sheet::remove(OpKey(2), &cube, &[face(FaceRole::PlusZ)]).unwrap();
    // An upright edge, ending in a ball corner and at the open rim.
    let mut faces = [face(FaceRole::PlusX), face(FaceRole::PlusY)];
    faces.sort();
    let blends: Vec<EdgeBlend> = [
        Name::derive(OpKey(1), Role::Edge, &faces),
        {
            let mut f = [face(FaceRole::MinusZ), face(FaceRole::PlusX)];
            f.sort();
            Name::derive(OpKey(1), Role::Edge, &f)
        },
        {
            let mut f = [face(FaceRole::MinusZ), face(FaceRole::PlusY)];
            f.sort();
            Name::derive(OpKey(1), Role::Edge, &f)
        },
    ]
    .map(|edge| EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius: 0.001 },
    })
    .to_vec();
    let spent = bounded("blend a sheet", |w| {
        blend_with(OpKey(10), &open, &blends, w)
    });
    eprintln!("blend a sheet: {spent} units");
}

#[test]
fn filling_is_bounded() {
    use ryukei::fill::{FillBoundary, FillOptions, FillSide, fill_with};
    use ryukei::geom::{Curve, Cylinder, Frame, KnotVector, NurbsCurve, Point3, Surface};
    use ryukei::name::{Name, Role, SheetRole};
    use std::sync::Arc;
    // A quad tangent to a quarter cylinder sheet's side: the correction is
    // fitted and every side's angle certified.
    let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
    let (sheet, _) = ryukei::sheet::from_surface(
        OpKey(1),
        &cyl,
        [[0.0, core::f64::consts::FRAC_PI_2], [0.0, 1.0]],
    )
    .unwrap();
    let face = Name::derive(OpKey(1), Role::Sheet(SheetRole::Face), &[]);
    let side = Name::derive(OpKey(1), Role::Sheet(SheetRole::SideU1), &[face]);
    let p = Point3::new;
    let bezier = |pts: &[Point3]| {
        let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        FillSide::Curve {
            curve: Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts.to_vec(), None).unwrap())),
            range: [0.0, 1.0],
        }
    };
    let boundary = FillBoundary {
        sides: vec![
            FillSide::Edge {
                body: &sheet,
                edge: side,
                tangent: true,
            },
            bezier(&[p(0.0, 1.0, 1.0), p(-0.5, 1.0, 1.0), p(-1.0, 0.5, 1.0)]),
            bezier(&[p(-1.0, 0.5, 1.0), p(-1.2, 0.1, 0.5), p(-1.0, 0.5, 0.0)]),
            bezier(&[p(-1.0, 0.5, 0.0), p(-0.5, 1.0, 0.0), p(0.0, 1.0, 0.0)]),
        ],
    };
    let options = FillOptions {
        tolerance: 1e-7,
        angle: 0.01,
    };
    let spent = bounded("fill", |w| fill_with(OpKey(10), &boundary, &options, w));
    eprintln!("fill: {spent} units");
}

/// A square of side `s` in `frame`, its loop keyed `lp` and its segments
/// from `first`, as `tests/along.rs` and `tests/loft.rs` make them.
fn square_in(
    frame: ryukei::geom::Frame,
    lp: u128,
    first: u128,
    s: f64,
) -> ryukei::sweep::ValidProfile {
    use ryukei::geom::{Curve2, Line2, Point2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
    let h = s / 2.0;
    let pts = [(-h, -h), (h, -h), (h, h), (-h, h)];
    let segments = (0..4)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % 4]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(first + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(lp),
            segments,
        }],
    })
    .unwrap()
}

#[test]
fn sweeps_along_paths_and_lofts_are_bounded() {
    use core::f64::consts::FRAC_PI_2;
    use ryukei::geom::{Circle, Curve, Frame, Line, Point3};
    use ryukei::sweep::{AlongOptions, LoftOptions, Path, PathSegment, SegmentKey};
    let part = |key: u128, curve: Curve, range: [f64; 2]| PathSegment {
        key: SegmentKey(key),
        curve,
        range,
    };
    let line = |from: Point3, dir: Vector3| Curve::Line(Line::new(from, dir).unwrap());
    // Along x by 2, a quarter turn of radius 1 towards y, along y by 2:
    // `tests/along.rs`'s bent path.
    let f = Frame::new(
        Point3::new(2.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let path = Path {
        segments: vec![
            part(
                1,
                line(Point3::ORIGIN, Vector3::new(1.0, 0.0, 0.0)),
                [0.0, 2.0],
            ),
            part(
                2,
                Curve::Circle(Circle::new(f, 1.0).unwrap()),
                [-FRAC_PI_2, 0.0],
            ),
            part(
                3,
                line(Point3::new(3.0, 1.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
                [0.0, 2.0],
            ),
        ],
    };
    let across = Frame::new(
        Point3::ORIGIN,
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let profile = square_in(across, 1, 10, 0.4);
    let opts = AlongOptions::default();
    let spent = bounded("along", |w| {
        ryukei::sweep::along_with(OpKey(10), &profile, &path, &opts, w)
    });
    eprintln!("along: {spent} units");
    // A frustum: `tests/loft.rs`'s first loft, which checks itself.
    let at = |h: f64| {
        Frame::new(
            Point3::new(0.0, 0.0, h),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    };
    let sections = [
        square_in(at(0.0), 1, 10, 2.0),
        square_in(at(1.0), 1, 20, 1.0),
    ];
    let opts = LoftOptions::default();
    let spent = bounded("loft", |w| {
        ryukei::sweep::loft_with(OpKey(11), &sections, &opts, w)
    });
    eprintln!("loft: {spent} units");
}

#[test]
fn mass_and_distance_are_bounded() {
    use ryukei::measure::{DistanceOptions, Entity, MassOptions, distance_with, mass_with};
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let (ball, _) = primitive::sphere(OpKey(4), 0.003, &at(0.03, 0.0, 0.0)).unwrap();
    let spent = bounded("mass", |w| {
        mass_with(&ball, 7850.0, &MassOptions::default(), w)
    });
    eprintln!("mass: {spent} units");
    let spent = bounded("distance", |w| {
        distance_with(
            (&cube, Entity::Body, &Rigid::IDENTITY),
            (&ball, Entity::Body, &Rigid::IDENTITY),
            &DistanceOptions::default(),
            w,
        )
    });
    eprintln!("distance: {spent} units");
}

/// Every `Meter::free()` says why it is unmetered, and none is left
/// waiting for a task of plan 15.A.
#[test]
fn every_free_meter_says_why() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut bad = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if l.contains("until Task") {
                bad.push(format!("{}:{}: {l}", f.display(), i + 1));
            }
            if l.contains("Meter::free()") && !l.contains("fn free()") {
                let said = l.contains("// unmetered:")
                    || (i > 0 && lines[i - 1].contains("// unmetered:"));
                if !said {
                    bad.push(format!("{}:{}: {l}", f.display(), i + 1));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
#[test]
fn silhouettes_are_bounded() {
    use ryukei::project::{View, silhouettes_with};
    let (torus, _) = primitive::torus(OpKey(12), 0.03, 0.01, &Rigid::IDENTITY).unwrap();
    let v = View::new(Vector3::new(1.0, 0.2, 1.0), Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let spent = bounded("silhouettes", |w| silhouettes_with(&torus, &v, w));
    eprintln!("silhouettes: {spent} units");
}

#[test]
fn views_are_bounded() {
    use ryukei::project::{Placed, View, ViewOptions, view_with};
    let (block, _) = primitive::block(OpKey(13), 0.02, 0.02, 0.02, &Rigid::IDENTITY).unwrap();
    let (ball, _) = primitive::sphere(OpKey(14), 0.005, &Rigid::IDENTITY).unwrap();
    let placed = [
        Placed {
            body: &block,
            place: Rigid::IDENTITY,
        },
        Placed {
            body: &ball,
            place: Rigid::translation(Vector3::new(0.01, 0.04, 0.01)),
        },
    ];
    let v = View::new(Vector3::new(1.0, -2.0, 1.5), Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let spent = bounded("view", |w| {
        view_with(&placed, &v, &ViewOptions::default(), w)
    });
    eprintln!("view: {spent} units");
}

#[test]
fn sections_are_bounded() {
    use ryukei::geom::{Frame, Plane, Point3};
    use ryukei::project::section_with;
    let (ball, _) = primitive::sphere(OpKey(15), 0.01, &Rigid::IDENTITY).unwrap();
    let plane = Plane::new(
        Frame::new(
            Point3::new(0.0, 0.0, 0.002),
            Vector3::new(0.0, 0.3, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let spent = bounded("section", |w| section_with(OpKey(16), &ball, &plane, w));
    eprintln!("section: {spent} units");
}

/// A unit costs about the same time whichever surfaces it encloses
/// (#353): the drilled block's check, its NURBS twin's, and #260's first
/// sweep find (sides on sweep surfaces, built and checked) spend units
/// within a factor of 8 of each other's rates. Unweighted, the sweep's
/// units were each about 18 times the block's (cox-worker-2: 103,000
/// against 1,900,000 a second). A ratio of rates, but still of times, so
/// it is asserted only with `RYUKEI_BARS=1`, on a quiet machine; the
/// rates and ratios are always printed (`full.yml` runs it in release).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn units_follow_time_across_surfaces() {
    let analytic = drilled();
    let mut spline = analytic.clone();
    ryukei_testkit::nurbs::convert_body(&mut spline).unwrap();
    let timed = |f: &(dyn Fn(&Work) + Sync)| {
        pool(1).install(|| {
            let w = Work::unlimited();
            let t = std::time::Instant::now();
            f(&w);
            w.spent() as f64 / t.elapsed().as_secs_f64()
        })
    };
    let check_analytic = |w: &Work| {
        ryukei::check::check_intersections_with(&analytic, w).unwrap();
    };
    let check_spline = |w: &Work| {
        ryukei::check::check_intersections_with(&spline, w).unwrap();
    };
    let hex = concat!(
        "0adfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf0000000000000008dfdfdfdfdfdfdfdfdfdfdf",
        "dfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf",
        "dfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf",
    );
    let data: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let sweep = |w: &Work| {
        let (made, _, _) = ryukei_testkit::along_bytes::outcome_with(&data, w).expect("a sweep");
        made.expect("builds");
    };
    // The best of three of the quick ones: the least disturbed by the
    // machine; the sweep takes seconds.
    let best = |f: &(dyn Fn(&Work) + Sync)| (0..3).map(|_| timed(f)).fold(0.0, f64::max);
    let ra = best(&check_analytic);
    for (what, r) in [("spline", best(&check_spline)), ("sweep", timed(&sweep))] {
        eprintln!("{what} {r:.0}/s, analytic {ra:.0}/s, ratio {:.2}", ra / r);
        assert!(
            std::env::var("RYUKEI_BARS").as_deref() != Ok("1")
                || (r / ra > 1.0 / 8.0 && r / ra < 8.0),
            "{what} {r:.0}/s, analytic {ra:.0}/s"
        );
    }
}

#[test]
fn deleting_faces_is_bounded() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::geom::Surface;
    use ryukei::tweak::{DeleteSpec, Heal, delete_faces_with};
    let not_plane = |b: &Body| {
        b.faces()
            .filter(|&f| {
                !matches!(
                    b.surface(b.face(f).unwrap().surface).unwrap(),
                    Surface::Plane(_)
                )
            })
            .map(|f| b.face(f).unwrap().name)
            .collect::<Vec<_>>()
    };
    // The drilled cube's bore, capped.
    let b = drilled();
    let spec = DeleteSpec {
        faces: not_plane(&b),
        heal: Heal::Auto,
    };
    let capped = bounded("delete (cap)", |w| {
        delete_faces_with(OpKey(9), &b, &spec, w)
    });
    // A cube's filleted edge, grown back.
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let edge = cube.edge(cube.edges().next().unwrap()).unwrap().name;
    let (r, _) = blend(
        OpKey(4),
        &cube,
        &[EdgeBlend {
            edge,
            kind: BlendKind::Fillet { radius: 0.002 },
        }],
    )
    .unwrap();
    let spec = DeleteSpec {
        faces: not_plane(&r),
        heal: Heal::Auto,
    };
    let grown = bounded("delete (grow)", |w| {
        delete_faces_with(OpKey(9), &r, &spec, w)
    });
    eprintln!("delete: cap {capped} units, grow {grown} units");
}

#[test]
fn recognising_and_editing_blends_is_bounded() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::tweak::{
        DeleteBlends, RecogniseOptions, delete_blends_with, recognise_blends_with,
        resize_blends_with,
    };
    // A cube with one edge filleted.
    let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
    let edge = cube.edge(cube.edges().next().unwrap()).unwrap().name;
    let kind = BlendKind::Fillet { radius: 0.002 };
    let (r, _) = blend(OpKey(4), &cube, &[EdgeBlend { edge, kind }]).unwrap();
    let opts = RecogniseOptions::default();
    let read = bounded("recognise blends", |w| recognise_blends_with(&r, &opts, w));
    let spec = DeleteBlends {
        max_size: Some(0.003),
        ..Default::default()
    };
    let deleted = bounded("delete blends", |w| {
        delete_blends_with(OpKey(9), &r, &spec, w)
    });
    let face = recognise_blends_with(&r, &opts, &Work::unlimited())
        .unwrap()
        .blends[0]
        .faces[0];
    let bigger = [(face, BlendKind::Fillet { radius: 0.003 })];
    let resized = bounded("resize blends", |w| {
        resize_blends_with(OpKey(9), &r, &bigger, &opts, w)
    });
    eprintln!("blends: recognise {read} units, delete {deleted}, resize {resized}");
}

/// A delete that builds its rung again with stops (design 642): the bent
/// rod's rim, the same units on one thread and on eight.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_stopped_delete_is_bounded() {
    use ryukei::tweak::delete_blends_with;
    use ryukei_testkit::held_seams::{bent_rod, spec};
    let rod = bent_rod();
    let spec = spec();
    let spent = bounded("delete (stopped)", |w| {
        delete_blends_with(OpKey(9), &rod, &spec, w)
    });
    eprintln!("delete (stopped): {spent} units");
    // Its first build's held torus/cylinder pair is tangent all along
    // its seam and withheld, so it isn't traced whole (plan 26.A), and
    // each part of the two rails searches its ladder runs is charged
    // five units (plan 26.B); faces tangent along a shared edge try the
    // section plane first (plan 28.A): 945,342 units (1,036,484 before
    // 28.A, 437,572 at one unit a part). Traced whole, the pair ran to
    // `Scope::Meet` for 8,652,978 (plan 25.D) and unbounded for
    // 9,871,290.
    assert!(
        (900_000..1_000_000).contains(&spent),
        "the bent rod's delete: {spent} units"
    );
}

/// What a call gives, as text: a body's dump and its journal, or the
/// error; and the units it spent.
fn outcome(built: Result<(Body, ryukei::name::Journal), Error>, w: &Work) -> (String, u64) {
    let text = match built {
        Ok((b, j)) => format!("{}\n{j:?}", b.dump()),
        Err(e) => format!("{e:?}"),
    };
    (text, w.spent())
}

/// Ryukei 38.E: an operation remembers enclosures (#1963, #2073), and
/// nothing it gives may depend on that. A wall shrunk past its folds, a
/// shell of rail pipes, an offset built whole and a tilted rim's check
/// give the same body, journal, error and units with the tables and
/// without, on one thread and on four. The first two stop at a budget:
/// they take minutes to finish without the tables.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn remembering_changes_nothing() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::check::check_intersections_with;
    use ryukei::offset::{OffsetSpec, offset_body_with, shell_with};
    use ryukei_testkit::offset_bytes::{Op, offset_case, offset_case_past};
    let whole = |distance: f64| OffsetSpec {
        distance,
        faces: Vec::new(),
    };
    let fold = ryukei_testkit::folds::fold_prism(OpKey(0xf0), 2, 2.0).unwrap();
    let past = fold.min_radius + 0.3 * (fold.inradius - fold.min_radius);
    let shelled = offset_case_past(&[0x83, 0xfb, 0x83]).unwrap();
    let Op::Shell(shell) = &shelled.op else {
        panic!("a shell");
    };
    // `global_offset_props`' seed 47, which builds.
    let mut rng = ryukei_testkit::Lcg::new(0x14d);
    let seeded = (0..48)
        .map(|_| {
            let bytes: Vec<u8> = (0..64).map(|_| (rng.next_u64() >> 56) as u8).collect();
            offset_case(&bytes)
        })
        .last()
        .flatten()
        .unwrap();
    let Op::Shell(seeded_by) = &seeded.op else {
        panic!("a shell");
    };
    let axis = Vector3::new(0.3, -0.5, 0.8).normalize().unwrap();
    let place = Rigid::rotation(axis, 1.1);
    let prism = ryukei_testkit::blend_bytes::elliptic_prism(2.0, 1.2, 1.5, &place).unwrap();
    let rim = prism
        .edges()
        .find(|&e| {
            let x = prism.edge(e).unwrap();
            let top = |v| {
                let p = prism.vertex(v).unwrap().point;
                place.inverse().apply_point(p).z > 1.0
            };
            top(x.start) && top(x.end)
        })
        .unwrap();
    let fillet = EdgeBlend {
        edge: prism.edge(rim).unwrap().name,
        kind: BlendKind::Fillet { radius: 0.2 },
    };
    let rounded = blend(OpKey(0xb1), &prism, &[fillet]).unwrap().0;

    type Call<'a> = Box<dyn Fn(&Work) -> (String, u64) + Sync + 'a>;
    let calls: [(&str, u64, Call); 4] = [
        (
            "a wall past its folds",
            20_000_000,
            Box::new(|w| {
                outcome(
                    offset_body_with(OpKey(0xf1), &fold.body, &whole(-past), w),
                    w,
                )
            }),
        ),
        (
            "a shell of rail pipes",
            300_000,
            Box::new(|w| outcome(shell_with(OpKey(0x5e1), &shelled.body, shell, w), w)),
        ),
        (
            "an offset built",
            u64::MAX,
            Box::new(|w| {
                let spec = whole(-seeded_by.thickness);
                outcome(offset_body_with(OpKey(0x14ff), &seeded.body, &spec, w), w)
            }),
        ),
        (
            "a tilted rim's check",
            u64::MAX,
            Box::new(|w| {
                let found = check_intersections_with(&rounded, w);
                (format!("{found:?}"), w.spent())
            }),
        ),
    ];
    for (name, budget, call) in &calls {
        let work = || Work::unlimited().with_budget(*budget);
        let started = std::time::Instant::now();
        let want = pool(4).install(|| call(&work().remembering_nothing()));
        let without = started.elapsed();
        for threads in [1, 4] {
            let started = std::time::Instant::now();
            let got = pool(threads).install(|| call(&work()));
            eprintln!(
                "{name}: {} units, {:.2?} on {threads} threads, {without:.2?} without tables on 4",
                got.1,
                started.elapsed(),
            );
            assert_eq!(got.1, want.1, "{name} on {threads} threads");
            assert!(got.0 == want.0, "{name} on {threads} threads: {}", got.0);
        }
    }
}

/// The fifth of the elliptic prisms ryukei 34.A tilted (#1835), its top
/// rim filleted, upright or tilted: a plane fillet's boundary is
/// thousands of pieces long once it lies across the parameter lines.
fn a_filleted_rim(tilted: bool) -> Body {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    let mut g = ryukei_testkit::Lcg::new(0x3441_7069_7065);
    let mut rim = || {
        let mut part =
            |r: f64| Vector3::new(g.next_f64(-r, r), g.next_f64(-r, r), g.next_f64(-r, r));
        let axis = loop {
            let v = part(1.0);
            if v.length() > 0.2 {
                break v.normalize().unwrap();
            }
        };
        let to = part(3.0);
        let turn = Rigid::rotation(axis, g.next_f64(0.0, core::f64::consts::PI));
        let a = g.next_f64(1.5, 3.0);
        let b = a * g.next_f64(0.4, 0.8);
        let h = g.next_f64(1.0, 2.0);
        g.next_f64(0.5, 0.9);
        (a, b, h, Rigid::translation(to).then_after(&turn))
    };
    let (a, b, h, place) = (0..5).map(|_| rim()).last().unwrap();
    let place = if tilted { place } else { Rigid::IDENTITY };
    let prism = ryukei_testkit::blend_bytes::elliptic_prism(a, b, h, &place).unwrap();
    let top = prism
        .edges()
        .find(|&e| {
            let x = prism.edge(e).unwrap();
            [x.start, x.end].iter().all(|&v| {
                let p = prism.vertex(v).unwrap().point;
                (place.inverse().apply_point(p).z - h).abs() < 1e-9
            })
        })
        .unwrap();
    let fillet = EdgeBlend {
        edge: prism.edge(top).unwrap().name,
        kind: BlendKind::Fillet {
            radius: b * b / a * 0.3,
        },
    };
    blend(OpKey(0xb1), &prism, &[fillet]).unwrap().0
}

/// Ryukei 38.E (#1954, #2189): a check's units follow the boundary pieces
/// its rays read, so a tilted rim, which takes several times an upright
/// one's time, charges at least twice its units (1.07 times before).
#[test]
#[cfg_attr(debug_assertions, ignore = "a minute in a debug build")]
fn a_long_boundary_is_charged() {
    use ryukei::check::check_intersections_with;
    let upright = Work::unlimited();
    let faults = check_intersections_with(&a_filleted_rim(false), &upright).unwrap();
    assert!(faults.is_empty(), "{faults:?}");
    let twice = Work::unlimited().with_budget(2 * upright.spent());
    let got = check_intersections_with(&a_filleted_rim(true), &twice);
    assert!(
        matches!(got, Err(Error::BudgetExceeded { .. })),
        "{} units upright, {} tilted: {got:?}",
        upright.spent(),
        twice.spent()
    );
}

/// `global_offset_props`' body and offset for `seed`.
fn seeded_offset(seed: usize) -> (Body, ryukei::offset::OffsetSpec) {
    use ryukei_testkit::offset_bytes::{Op, offset_case};
    let mut rng = ryukei_testkit::Lcg::new(0x14d);
    let case = (0..=seed)
        .map(|_| {
            let bytes: Vec<u8> = (0..64).map(|_| (rng.next_u64() >> 56) as u8).collect();
            offset_case(&bytes)
        })
        .last()
        .flatten()
        .unwrap();
    let distance = match &case.op {
        Op::Offset(s) => s.distance,
        Op::Shell(s) => -s.thickness,
    };
    let spec = ryukei::offset::OffsetSpec {
        distance,
        faces: Vec::new(),
    };
    (case.body, spec)
}

/// Ryukei 38.E (#1980): a spline face's offset past its focal surface in
/// part reads thousands of cells to find its folds, several seconds in
/// which nothing looked at the cancel: `global_offset_props`' seed 36 ran
/// 94 s past its deadline and still answered. Cancelled before it starts
/// or partway, it stops within a second. And those cells are charged, so
/// a budget stops it too. Seed 36's own chamfer, 46.9 mm on a rim that
/// bends 35.3 mm tight, is refused since #2459: this is its wall under one
/// of 30 mm, offset as far.
#[test]
#[cfg_attr(debug_assertions, ignore = "timed, release builds only")]
fn a_fold_stops_when_cancelled() {
    use ryukei::offset::offset_body_with;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let mut rng = ryukei_testkit::Lcg::new(0x14d);
    let bytes: Vec<u8> = (0..64 * 37)
        .map(|_| (rng.next_u64() >> 56) as u8)
        .skip(64 * 36 + 1)
        .collect();
    let mut case = ryukei_testkit::blend_bytes::blend_case(&bytes).unwrap();
    for b in &mut case.blends {
        b.kind =
            ryukei::blend::BlendKind::Chamfer(ryukei::blend::Chamfer::Equal { distance: 0.03 });
    }
    let body = ryukei::blend::blend(OpKey(0x0ff), &case.body, &case.blends)
        .unwrap()
        .0;
    let spec = ryukei::offset::OffsetSpec {
        distance: -0.023_257_933_899_521_303,
        faces: Vec::new(),
    };
    let run = |w: &Work| offset_body_with(OpKey(0x14d0 + 36), &body, &spec, w).map(|_| ());
    for after in [0, 50, 200, 400].map(Duration::from_millis) {
        let flag = AtomicBool::new(after.is_zero());
        let (got, late) = std::thread::scope(|s| {
            let cancelled = s.spawn(|| {
                std::thread::sleep(after);
                flag.store(true, Ordering::Relaxed);
                Instant::now()
            });
            let got = run(&Work::unlimited().with_cancel(&flag));
            let ended = Instant::now();
            (
                got,
                ended.saturating_duration_since(cancelled.join().unwrap()),
            )
        });
        assert!(
            matches!(got, Err(Error::Cancelled)),
            "cancelled after {after:?}: {got:?}"
        );
        assert!(
            late < Duration::from_secs(1),
            "cancelled after {after:?}, it ran {late:?} more"
        );
    }
    let short = Work::unlimited().with_budget(5_000);
    let got = run(&short);
    assert!(matches!(got, Err(Error::BudgetExceeded { .. })), "{got:?}");
}

/// Ryukei 38.E: fitting a closing edge solves each span's middle, which
/// may project onto two offsets, a second or more each, and nothing
/// looked at the cancel between them (`global_offset_props`' seed 3 ran
/// 40 s past its deadline). Cancelled there, only the solve in hand is
/// finished.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_closing_edges_fit_stops_between_projections() {
    use ryukei::offset::offset_body_with;
    use std::sync::atomic::Ordering;
    let (body, spec) = seeded_offset(3);
    // Before the poll, 18 more projections followed a cancel at 45 or 80.
    let cancelled = |from: u64| {
        let flag = AtomicBool::new(false);
        let w = Work::unlimited().with_cancel(&flag);
        std::thread::scope(|s| {
            let at = s.spawn(|| {
                while w.projections() < from {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                flag.store(true, Ordering::Relaxed);
                w.projections()
            });
            let got = pool(1).install(|| offset_body_with(OpKey(0x14d0 + 3), &body, &spec, &w));
            let at = at.join().unwrap();
            (got.map(|_| ()), at, w.projections() - at)
        })
    };
    let cancelled = &cancelled;
    std::thread::scope(|s| {
        let runs = [1, 45, 80].map(|from| s.spawn(move || cancelled(from)));
        for run in runs {
            let (got, at, more) = run.join().unwrap();
            assert!(matches!(got, Err(Error::Cancelled)), "{got:?}");
            assert!(
                more <= 2,
                "cancelled at {at} projections, it made {more} more"
            );
        }
    });
}
