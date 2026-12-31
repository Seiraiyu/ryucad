//! Sections (design 326, plan 10.C): bodies cut by planes against closed
//! forms, a sheet trimmed, a section view, one thread and eight.

use core::f64::consts::{PI, TAU};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Axis, Curve2, Frame, Line2, Plane, Point2, Point3, Rigid, Surface, Vector3};
use ryukei::measure::{Entity, MassOptions, Properties, mass, properties};
use ryukei::name::OpKey;
use ryukei::project::{Placed, Source, View, ViewOptions, Visibility, section, view};
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, revolve};
use ryukei::topo::{Body, FaceId};
use ryukei::{check, primitive, sheet};

fn plane(origin: Point3, normal: Vector3) -> Plane {
    let hint = if normal.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    Plane::new(Frame::new(origin, normal, hint).unwrap())
}

fn area(b: &Body, f: FaceId) -> f64 {
    match properties(b, Entity::Face(f)).unwrap() {
        Properties::Face { area, .. } => area.value(),
        p => panic!("{p:?}"),
    }
}

/// A 40 × 30 × 10 mm plate with a 4 mm bore through its middle.
fn drilled() -> Body {
    let plate = primitive::block(OpKey(1), 0.04, 0.03, 0.01, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pin = primitive::cylinder(OpKey(2), 0.004, 0.02, &Rigid::IDENTITY)
        .unwrap()
        .0;
    boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::translation(Vector3::new(0.02, 0.015, -0.005)),
        }],
    )
    .unwrap()
    .0
}

#[test]
fn a_drilled_plates_cap_is_its_section_less_the_bore() {
    let b = drilled();
    let s = section(
        OpKey(4),
        &b,
        &plane(Point3::new(0.02, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
    )
    .unwrap();
    assert_eq!(check::check(&s.body), []);
    assert_eq!(s.faces.len(), 2, "the bore parts the cap in two");
    let caps: f64 = s.faces.iter().map(|&f| area(&s.body, f)).sum();
    assert!((caps - (0.03 - 0.008) * 0.01).abs() < 1e-15, "{caps}");
}

#[test]
fn a_balls_cap_through_its_middle_is_a_disc() {
    let (ball, _) = primitive::sphere(OpKey(5), 0.02, &Rigid::IDENTITY).unwrap();
    let s = section(
        OpKey(6),
        &ball,
        &plane(Point3::ORIGIN, Vector3::new(0.0, 0.0, 1.0)),
    )
    .unwrap();
    assert_eq!(check::check(&s.body), []);
    assert_eq!(s.faces.len(), 1);
    let a = match properties(&s.body, Entity::Face(s.faces[0])).unwrap() {
        Properties::Face { area, .. } => area,
        p => panic!("{p:?}"),
    };
    assert!(a.holds(PI * 0.02 * 0.02, 1e-12), "{a:?}");
}

#[test]
fn a_cylinder_cut_along_its_axis_caps_a_rectangle() {
    let (c, _) = primitive::cylinder(OpKey(7), 0.01, 0.03, &Rigid::IDENTITY).unwrap();
    let s = section(
        OpKey(8),
        &c,
        &plane(Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0)),
    )
    .unwrap();
    assert_eq!(check::check(&s.body), []);
    assert_eq!(s.faces.len(), 1);
    assert!((area(&s.body, s.faces[0]) - 0.02 * 0.03).abs() < 1e-15);
}

#[test]
fn a_sheet_is_trimmed_and_caps_nothing() {
    let patch = Surface::Plane(Plane::new(Frame::WORLD));
    let (sh, _) = sheet::from_surface(OpKey(9), &patch, [[0.0, 1.0], [0.0, 1.0]]).unwrap();
    let s = section(
        OpKey(10),
        &sh,
        &plane(Point3::new(0.5, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
    )
    .unwrap();
    assert!(s.faces.is_empty());
    match properties(&s.body, Entity::Body).unwrap() {
        Properties::Sheet { area } => assert!(area.holds(0.5, 1e-12), "{area:?}"),
        p => panic!("{p:?}"),
    }
}

#[test]
fn a_section_view_sees_every_edge_of_its_cap() {
    let b = drilled();
    let s = section(
        OpKey(4),
        &b,
        &plane(Point3::new(0.02, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
    )
    .unwrap();
    // Looking at the cap: from the side cut away.
    let v = View::new(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let p = view(
        &[Placed {
            body: &s.body,
            place: Rigid::IDENTITY,
        }],
        &v,
        &ViewOptions::default(),
    )
    .unwrap();
    let cap_edges: Vec<_> = s
        .faces
        .iter()
        .flat_map(|&f| {
            s.body
                .face_loops(f)
                .flat_map(|l| s.body.loop_fins(l).map(|fin| s.body.fin(fin).unwrap().edge))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(cap_edges.len(), 8);
    for q in &p.pieces {
        if let Source::Edge { edge, .. } = q.source
            && cap_edges.contains(&edge)
        {
            assert_eq!(q.visibility, Visibility::Visible, "{q:?}");
        }
    }
}

#[test]
fn one_thread_and_eight_cut_alike() {
    let b = drilled();
    let p = plane(Point3::new(0.013, 0.0, 0.0), Vector3::new(1.0, 0.2, 0.1));
    let cut = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| section(OpKey(11), &b, &p).unwrap())
    };
    let (one, eight) = (cut(1), cut(8));
    assert_eq!(one.body.dump(), eight.body.dump());
    assert_eq!(one.journal, eight.journal);
    assert_eq!(one.faces, eight.faces);
}

/// How deep the 118° point of a drill of radius `r` runs past its wall.
fn point(r: f64) -> f64 {
    r / ryukei::math::tan(59f64.to_radians())
}

/// The 40 × 20 × 20 mm block of issue #2285 with a hole 4 mm across and
/// 10 mm deep, its bottom 118°, drilled from `at` against `out`. The
/// drill is a profile turned about its axis, as ryucad makes one: `x` is
/// the way its profile lies, where its cone's seam is.
fn block_drilled(at: Point3, out: Vector3, x: Vector3) -> Body {
    let (r, deep) = (0.002, 0.01);
    let corners = [
        Point2::new(0.0, 0.001),
        Point2::new(0.0, -deep - point(r)),
        Point2::new(r, -deep),
        Point2::new(r, 0.001),
    ];
    let segments = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            Segment {
                key: SegmentKey(i as u128 + 1),
                curve: Curve2::Line2(Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::new(at, x.cross(out), x).unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(at, out).unwrap();
    let drill = revolve(OpKey(20), &profile, axis, 0.0, TAU).unwrap().0;
    let block = primitive::block(OpKey(21), 0.04, 0.02, 0.02, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &drill,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(22), BooleanOp::Subtract, &block, &[tool])
        .unwrap()
        .0
}

fn volume(b: &Body) -> ryukei::measure::Value {
    match properties(b, Entity::Body).unwrap() {
        Properties::Body { volume, .. } => volume,
        p => panic!("{p:?}"),
    }
}

/// #2285: a cut holding a drilled hole's axis runs two rulings of the
/// drill's cone into its apex, and was refused as non-manifold there
/// whenever the cone's seam lay on the side cut away. Every way round the
/// hole's profile, from both sides, gives half the block.
#[test]
fn a_cut_through_a_drilled_holes_axis_halves_it_whichever_way_its_seam_lies() {
    let at = Point3::new(0.04, 0.01, 0.01);
    let out = Vector3::new(1.0, 0.0, 0.0);
    let (r, deep) = (0.002, 0.01);
    let half = (0.04 * 0.02 * 0.02 - PI * r * r * (deep + point(r) / 3.0)) / 2.0;
    let cap = 0.04 * 0.02 - 2.0 * r * deep - r * point(r);
    // Along the cut and square to it exactly, and in between.
    let mut turns: Vec<Vector3> = vec![
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
    ];
    turns.extend((0..5).map(|k| {
        let (s, c) = ryukei::math::sin_cos(0.1 + TAU * f64::from(k) / 5.0);
        Vector3::new(0.0, c, s)
    }));
    for x in turns {
        let b = block_drilled(at, out, x);
        for side in [1.0, -1.0] {
            let s = section(OpKey(23), &b, &plane(at, Vector3::new(0.0, side, 0.0)))
                .unwrap_or_else(|e| panic!("{x:?} {side}: {e}"));
            assert_eq!(check::check(&s.body), []);
            assert_eq!(s.faces.len(), 1, "{x:?} {side}");
            assert!((area(&s.body, s.faces[0]) - cap).abs() < 1e-15);
            let v = volume(&s.body);
            assert!(v.holds(half, 1e-15), "{x:?} {side}: {v:?} {half}");
        }
    }
}

/// The same with the hole askew in the block and the cut turned about its
/// axis, so nothing lies along the world's axes; and a cut through the
/// apex off the axis, steeper than the cone's side, which cuts two
/// rulings too. The two sides of each cut make up the block.
#[test]
fn cuts_through_an_askew_drills_point_part_the_block() {
    let at = Point3::new(0.04, 0.009, 0.011);
    let out = Vector3::new(1.0, 0.2, -0.3).normalize().unwrap().get();
    let across = out.cross(Vector3::new(0.0, 0.0, 1.0)).normalize().unwrap();
    let (e1, e2) = (across.get(), out.cross(across.get()));
    let apex = at - out * (0.01 + point(0.002));
    for turn in [0.0, 2.5] {
        let (s, c) = ryukei::math::sin_cos(turn);
        let b = block_drilled(at, out, e1 * c + e2 * s);
        let whole = volume(&b);
        for k in 0..4 {
            let (s, c) = ryukei::math::sin_cos(PI * f64::from(k) / 4.0);
            for lean in [0.0, 0.3] {
                let n = e1 * c + e2 * s + out * lean;
                let [front, back] = [n, -n].map(|n| {
                    let s = section(OpKey(24), &b, &plane(apex, n))
                        .unwrap_or_else(|e| panic!("{turn} {k} {lean}: {e}"));
                    assert_eq!(check::check(&s.body), []);
                    volume(&s.body)
                });
                // Each volume is known to its own bound.
                let gap = (front.value() + back.value() - whole.value()).abs();
                let bound = front.bound() + back.bound() + whole.bound();
                assert!(bound < 1e-9, "{turn} {k} {lean}: {bound}");
                assert!(gap <= bound, "{turn} {k} {lean}: {gap} {bound}");
            }
        }
    }
}

/// #2293: a cut holding a cone's axis was refused as uncertified when the
/// cone is steeper than 45° and its tip is in the body: the two rulings
/// it cuts were ordered about the tip by their directions square to one
/// ruling's normal, where past 45° the other ruling points the wrong way.
/// Any height, any way round, and as a hole: the two sides are halves.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_cut_along_a_cones_axis_halves_it_however_steep() {
    let r = 0.01;
    for h in [0.0005, 0.0099, 0.01, 0.0101, 0.0173, 0.2] {
        let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        let (block, _) = primitive::block(
            OpKey(2),
            0.03,
            0.03,
            h + 0.01,
            &Rigid::translation(Vector3::new(-0.015, -0.015, 0.0)),
        )
        .unwrap();
        let tool = Tool {
            key: ToolKey(1),
            body: &cone,
            place: Rigid::IDENTITY,
        };
        let drilled = boolean(OpKey(3), BooleanOp::Subtract, &block, &[tool])
            .unwrap()
            .0;
        let solid = PI * r * r * h / 3.0;
        let bodies = [
            (&cone, solid, r * h),
            (
                &drilled,
                0.03 * 0.03 * (h + 0.01) - solid,
                0.03 * (h + 0.01) - r * h,
            ),
        ];
        for k in [0, 1, 3] {
            // Along the cone's seam, between, and square to it.
            let (s, c) = ryukei::math::sin_cos(PI * f64::from(k) / 6.0);
            let square = k % 3 == 0;
            for (b, whole, cap) in bodies {
                for n in [Vector3::new(c, s, 0.0), Vector3::new(-c, -s, 0.0)] {
                    let cut = section(OpKey(4), b, &plane(Point3::ORIGIN, n))
                        .unwrap_or_else(|e| panic!("height {h}, turn {k}: {e}"));
                    assert_eq!(check::check(&cut.body), []);
                    let Properties::Body { volume, .. } =
                        properties(&cut.body, Entity::Body).unwrap()
                    else {
                        panic!("a solid's section is a solid");
                    };
                    let (v, bound) = (volume.value(), volume.bound());
                    assert!(bound < whole * 1e-2, "{h} {k}: {bound}");
                    assert!(
                        (v - whole / 2.0).abs() <= bound + 1e-15,
                        "{h} {k}: {v} {whole}"
                    );
                    if square {
                        let caps: f64 = cut.faces.iter().map(|&f| area(&cut.body, f)).sum();
                        assert!((caps - cap).abs() < 1e-14, "{h} {k}: {caps} {cap}");
                    }
                }
            }
        }
    }
}

/// A nose turned about `z`: its profile a quadratic from `(r, 0)` to the
/// tip at `(0, h)`, its middle control point at `(r lean, h up)`.
fn turned_nose(r: f64, h: f64, lean: f64, up: f64) -> Body {
    use ryukei::geom::{KnotVector, NurbsCurve2};
    let kv = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
    let pts = vec![
        Point2::new(r, 0.0),
        Point2::new(r * lean, h * up),
        Point2::new(0.0, h),
    ];
    let nose = Curve2::Nurbs2(std::sync::Arc::new(
        NurbsCurve2::new(kv, pts, None).unwrap(),
    ));
    let line = |k: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    let (o, base, tip) = (Point2::ORIGIN, Point2::new(r, 0.0), Point2::new(0.0, h));
    let segments = vec![
        line(1, o, base),
        Segment {
            key: SegmentKey(2),
            curve: nose,
            t0: 0.0,
            t1: 1.0,
        },
        line(3, tip, o),
    ];
    let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
    let profile = ValidProfile::new(Profile {
        frame: Frame::new(Point3::ORIGIN, x.cross(z), x).unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(Point3::ORIGIN, z).unwrap();
    revolve(OpKey(5), &profile, axis, 0.0, TAU).unwrap().0
}

/// The same at the tip of a turned spline, a nose blunter and steeper
/// than 45° there, cut along its seam and square to it: valid halves,
/// each cap the profile and its mirror image.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_cut_along_a_turned_noses_axis_halves_it() {
    for (h, lean) in [(0.01, 0.4), (0.03, 0.4)] {
        let r = 0.01;
        let b = turned_nose(r, h, lean, 0.7);
        // The profile's area, twice: `r h (2/5 + lean/3)` each.
        let want = 2.0 * r * h * (0.4 + lean / 3.0);
        for turn in [0.0, PI / 2.0] {
            let (s, c) = ryukei::math::sin_cos(turn);
            for n in [Vector3::new(c, s, 0.0), Vector3::new(-c, -s, 0.0)] {
                let cut = section(OpKey(6), &b, &plane(Point3::ORIGIN, n))
                    .unwrap_or_else(|e| panic!("height {h}, lean {lean}, turn {turn}: {e}"));
                assert_eq!(check::check(&cut.body), []);
                let caps: f64 = cut.faces.iter().map(|&f| area(&cut.body, f)).sum();
                assert!(
                    (caps - want).abs() < 1e-9,
                    "{h} {lean} {turn}: {caps} {want}"
                );
            }
        }
    }
}

/// A tolerant cone's tip vertex lies off the surface's tip, and may touch
/// the cutting plane past its own tolerance, within the plane's: the cut
/// gives a valid body or is refused, never an invalid one (#2314).
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
#[allow(clippy::approx_constant)] // The issue's own turns, in radians.
fn a_cut_through_a_tolerant_cones_tip_is_valid() {
    use ryukei_testkit::{Lcg, euler_script, tolerant_bytes::tolerant};
    // The refusals left: a tip that only touches the plane, and rulings
    // the split can't order.
    for (h, seeds, most) in [(0.006, 77..89, 5), (0.02, 77..89, 8), (0.04, 0..24, 0)] {
        let cone = primitive::cone(OpKey(1), 0.01, h, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let mut refused = 0;
        for by in [1e-7, 1e-6, 1e-5] {
            for seed in seeds.clone() {
                let mut r = Lcg::new(seed);
                let bytes: Vec<u8> = (0..256).map(|_| (r.next_u64() >> 56) as u8).collect();
                let t =
                    tolerant(OpKey(7), &cone, by, &mut euler_script::Bytes::new(&bytes)).unwrap();
                assert_eq!(check::check(&t), []);
                for turn in [0.0, 0.5236, 1.0472] {
                    let (s, c) = ryukei::math::sin_cos(turn);
                    for side in [1.0, -1.0] {
                        let n = Vector3::new(c, s, 0.0) * side;
                        let x = Vector3::new(-s, c, 0.0);
                        let p = Plane::new(Frame::new(Point3::new(0.0, 0.0, h), n, x).unwrap());
                        let at = format!("{h} by {by}, seed {seed}, turn {turn}, side {side}");
                        match section(OpKey(9), &t, &p) {
                            Ok(cut) => {
                                assert_eq!(check::check(&cut.body), [], "{at}");
                                // Half the cone, to what the edges moved.
                                let coarse = MassOptions {
                                    chord: Some(1e-5),
                                    ..MassOptions::default()
                                };
                                let v = mass(&cut.body, 1.0, &coarse).unwrap().volume.value();
                                let half = PI * 1e-4 * h / 6.0;
                                let slack = 4e-4 * by.max(1e-7);
                                assert!((v - half).abs() <= slack, "{at}: {v} against {half}");
                            }
                            Err(_) => refused += 1,
                        }
                    }
                }
            }
        }
        println!("{h}: {refused} refused");
        assert!(refused <= most, "{h}: {refused} refused");
    }
}

/// A vertex's tolerance grows only to its distance from a face it bounds,
/// so cuts don't add up: the same cut again changes nothing, and planes
/// turning about the tip or just missing it stay within how far off the
/// tip the vertex is (#2314).
#[test]
#[allow(clippy::approx_constant)] // The issue's own turn, in radians.
fn cutting_again_doesnt_widen_a_tip() {
    use ryukei_testkit::{Lcg, euler_script, tolerant_bytes::tolerant};
    let h = 0.02;
    let cone = primitive::cone(OpKey(1), 0.01, h, &Rigid::IDENTITY)
        .unwrap()
        .0;
    // The issue's twin, whose tip is 1.1e-8 m off the plane it is cut by.
    let mut r = Lcg::new(81);
    let bytes: Vec<u8> = (0..256).map(|_| (r.next_u64() >> 56) as u8).collect();
    let t = tolerant(OpKey(7), &cone, 1e-7, &mut euler_script::Bytes::new(&bytes)).unwrap();
    let own = t
        .vertices()
        .map(|v| t.vertex(v).unwrap().point)
        .find(|p| p.z > h / 2.0)
        .unwrap();
    // The twin's tip vertex's tolerance, while a cut leaves it. (The
    // vertex the rulings end at is another, clustered: #2319.)
    let tip = |b: &Body| {
        b.vertices()
            .map(|v| b.vertex(v).unwrap())
            .find(|v| v.point.distance(own) < 1e-12)
            .map(|v| v.tolerance.get())
    };
    let cut = |b: &Body, k: u32, turn: f64, off: f64| {
        let (s, c) = ryukei::math::sin_cos(turn);
        let n = Vector3::new(c, s, 0.0);
        let o = Point3::new(0.0, 0.0, h) + n * off;
        let p = Plane::new(Frame::new(o, n, Vector3::new(-s, c, 0.0)).unwrap());
        section(OpKey(100 + u128::from(k)), b, &p).unwrap().body
    };
    let first = cut(&t, 0, 0.5236, 0.0);
    let was = tip(&first).unwrap();
    // It grew to its distance from the plane, 1.118e-8 m.
    assert!(was > 1.1e-8 && was < 1.2e-8, "{was:e}");
    // Every plane through the axis is nearer the twin's tip than the
    // cone's own tip is, whatever the turn: no growth passes that.
    let most = own.distance(Point3::new(0.0, 0.0, h));
    assert!(most < 5e-8, "{most:e}");
    for (what, turn, step) in [
        ("same", 0.0, 0.0),
        ("turning", 0.1, 0.0),
        ("missing", 0.0, 0.9e-8),
    ] {
        let mut b = first.clone();
        for k in 1..=10 {
            let i = f64::from(k);
            b = cut(&b, k, 0.5236 + turn * i, step * i);
            assert_eq!(check::check(&b), [], "{what} {k}");
            match (what, tip(&b)) {
                ("same", now) => assert_eq!(now, Some(was), "{k}"),
                (_, now) => assert!(now.is_none_or(|t| t <= most), "{what} {k}: {now:?}"),
            }
        }
    }
    // Planes over the tip, each within the touch's reach were it to have
    // grown for the last: none leaves a face, so none widens it.
    let was = tip(&t);
    let mut b = t;
    for k in 1..=10 {
        let o = Point3::new(0.0, 0.0, h + 0.9e-8 * f64::from(k));
        let over = plane(o, Vector3::new(0.0, 0.0, 1.0));
        b = section(OpKey(300 + k as u128), &b, &over).unwrap().body;
        assert_eq!(tip(&b), was, "over {k}");
    }
}

/// A nose cut 9.9 nm off its tip, on a plane along its axis (#2583): the
/// fit puts a sample between one beside the tip, where the normals say
/// nothing of the way the cut runs, and one that knows. It was refused
/// when the one spoke for both.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_cut_a_hair_off_a_noses_tip_is_made() {
    let (r, h) = (0.044020664600420215, 0.041822648016343875);
    let (lean, up) = (0.4600499877527983, 0.8770039921155723);
    let b = turned_nose(r, h, lean, up);
    let off = 9.891964145224894e-9;
    let x = Vector3::new(1.0, 0.0, 0.0);
    let frame = Frame::new(Point3::new(off, 0.0, h), x, Vector3::new(0.0, 1.0, 0.0)).unwrap();
    let cut = section(OpKey(6), &b, &Plane::new(frame)).unwrap().body;
    assert!(check::check(&cut).is_empty(), "invalid");
    // Half the nose, by its profile: `π ∫ radius² dz` over the quadratic.
    let n = 20_000;
    let whole: f64 = (0..n)
        .map(|i| {
            let t = (f64::from(i) + 0.5) / f64::from(n);
            let radius = (1.0 - t) * ((1.0 - t) * r + 2.0 * t * r * lean);
            let dz = 2.0 * (1.0 - 2.0 * t) * h * up + 2.0 * t * h;
            PI * radius * radius * dz / f64::from(n)
        })
        .sum();
    let options = MassOptions {
        chord: Some(1e-4),
        ..MassOptions::default()
    };
    let got = mass(&cut, 1.0, &options).unwrap().volume.value();
    assert!(
        (got - whole / 2.0).abs() < 1e-5 * whole,
        "{got} for half {whole}"
    );
}
