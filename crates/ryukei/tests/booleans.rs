//! Booleans against exact volumes: every result passes the checker and
//! the self-intersection check, meshes without faults, and encloses the
//! volume it should. The cases at other scales run in release only
//! (`cargo test -p ryukei --release --test booleans`).

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::Derive;
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use std::f64::consts::PI;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

/// The volume a sound body's mesh encloses.
fn volume(b: &Body) -> f64 {
    volume_at(b, 1.0)
}

/// [`volume`] of a body `scale` times the size, meshed as finely for
/// its size.
fn volume_at(b: &Body, scale: f64) -> f64 {
    assert_eq!(check(b), []);
    assert_eq!(check_intersections(b), []);
    let m = tessellate(b, &MeshParams::new(1e-3 * scale, 0.2)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn run(op: BooleanOp, target: &Body, tools: &[(&Body, Rigid)]) -> Body {
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, (b, place))| Tool {
            key: ToolKey(i as u128 + 1),
            body: b,
            place: *place,
        })
        .collect();
    boolean(OpKey(100), op, target, &tools).unwrap().0
}

fn near(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= 2e-3 * want.abs().max(1e-3),
        "{got} against {want}"
    );
}

#[test]
fn a_hole_through_a_plate() {
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let r = run(BooleanOp::Subtract, &plate, &[(&rod, at(2.0, 2.0, -1.0))]);
    near(volume(&r), 16.0 - PI * 0.25);
    let c = r.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (7, 14, 10));
    // The rod kept to the plate's thickness, and the two together.
    let i = run(BooleanOp::Intersect, &plate, &[(&rod, at(2.0, 2.0, -1.0))]);
    near(volume(&i), PI * 0.25);
    let u = run(BooleanOp::Unite, &plate, &[(&rod, at(2.0, 2.0, -1.0))]);
    near(volume(&u), 16.0 + PI * 0.25 * 2.0);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn results_dont_depend_on_scale() {
    // A millimetre plate drilled once failed: a point found to classify
    // the hole's wall stepped off it by a fraction of its length round,
    // in radians, which carried it out of a wall a few millimetres high.
    for s in [1e-3, 1e-2, 10.0] {
        let at_s = |x: f64, y: f64, z: f64| at(x * s, y * s, z * s);
        let vol = |b: &Body| volume_at(b, s) / (s * s * s);
        let plate = primitive::block(OpKey(1), 4.0 * s, 4.0 * s, 1.0 * s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        for (z, h) in [(-1.0, 3.0), (0.0, 1.0), (0.0, 3.0), (0.5, 3.0)] {
            let rod = primitive::cylinder(OpKey(2), 0.5 * s, h * s, &Rigid::IDENTITY)
                .unwrap()
                .0;
            let place = at_s(2.0, 2.0, z);
            // How far the rod runs inside the plate's thickness.
            let depth = (z + h).min(1.0) - z.max(0.0);
            let r = run(BooleanOp::Subtract, &plate, &[(&rod, place)]);
            near(vol(&r), 16.0 - PI * 0.25 * depth);
            let i = run(BooleanOp::Intersect, &plate, &[(&rod, place)]);
            near(vol(&i), PI * 0.25 * depth);
        }
        let c = primitive::cylinder(OpKey(1), s, 4.0 * s, &at_s(0.0, 0.0, -2.0))
            .unwrap()
            .0;
        let across = Rigid::rotation(Vector3::new(1.0, 0.0, 0.0).normalize().unwrap(), PI / 2.0);
        near(
            vol(&run(BooleanOp::Intersect, &c, &[(&c, across)])),
            16.0 / 3.0,
        );
        let t = primitive::torus(OpKey(1), 3.0 * s, s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let below = primitive::block(OpKey(2), 10.0 * s, 10.0 * s, 5.0 * s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let half = run(BooleanOp::Subtract, &t, &[(&below, at_s(-5.0, -5.0, -5.0))]);
        near(vol(&half), PI * PI * 3.0);
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn cross_bores_at_any_scale() {
    // A 20-unit cube bored through along z (radius 3), then across along
    // x: smaller through the middle, equal, and off the middle. At a
    // millimetre the walls between bores were classified from points
    // stepped off their arcs in the parameter plane, where a radian round
    // a 3 mm bore is 3 mm and a metre along it a metre: they landed off
    // the wall, and the result was refused as non-manifold.
    let along_x = |s: f64, y: f64| {
        Rigid::from_frame(
            &Frame::new(
                Point3::new(-10.0 * s, y * s, 10.0 * s),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        )
    };
    for s in [1e-3, 1e-2, 1.0] {
        let cube = primitive::block(OpKey(1), 20.0 * s, 20.0 * s, 20.0 * s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let bore = |r: f64| {
            primitive::cylinder(OpKey(2), r * s, 40.0 * s, &Rigid::IDENTITY)
                .unwrap()
                .0
        };
        let down = at(10.0 * s, 10.0 * s, -10.0 * s);
        let one = run(BooleanOp::Subtract, &cube, &[(&bore(3.0), down)]);
        let vol = |b: &Body| volume_at(b, s) / (s * s * s);
        near(vol(&one), 8000.0 - PI * 9.0 * 20.0);
        for (r, y) in [(2.0, 10.0), (3.0, 10.0), (2.0, 12.0)] {
            let two = boolean(
                OpKey(101),
                BooleanOp::Subtract,
                &one,
                &[Tool {
                    key: ToolKey(9),
                    body: &bore(r),
                    place: along_x(s, y),
                }],
            )
            .unwrap_or_else(|e| panic!("scale {s}, radius {r} at {y}: {e:?}"))
            .0;
            // Less than both bores apart, more than the larger alone.
            let v = vol(&two);
            assert!(
                v < vol(&one) - 1.0 && v > vol(&one) - PI * r * r * 20.0,
                "{s} {r} {y}: {v}"
            );
        }
    }
}

#[test]
fn crossing_blocks() {
    let a = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let b = primitive::block(OpKey(2), 2.0, 1.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let place = at(1.0, 0.5, 0.5);
    near(volume(&run(BooleanOp::Unite, &a, &[(&b, place)])), 9.0);
    near(volume(&run(BooleanOp::Subtract, &a, &[(&b, place)])), 7.0);
    near(volume(&run(BooleanOp::Intersect, &a, &[(&b, place)])), 1.0);
}

#[test]
fn a_lens_and_a_steinmetz_solid() {
    let s = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let lens = run(BooleanOp::Intersect, &s, &[(&s, at(1.0, 0.0, 0.0))]);
    near(volume(&lens), 5.0 * PI / 12.0);
    // Two cylinders of radius 1 crossing at right angles.
    let c = primitive::cylinder(OpKey(1), 1.0, 4.0, &at(0.0, 0.0, -2.0))
        .unwrap()
        .0;
    let across = Rigid::rotation(Vector3::new(1.0, 0.0, 0.0).normalize().unwrap(), PI / 2.0);
    let steinmetz = run(BooleanOp::Intersect, &c, &[(&c, across)]);
    near(volume(&steinmetz), 16.0 / 3.0);
}

#[test]
fn torus_and_cone_cuts() {
    let t = primitive::torus(OpKey(1), 3.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let below = primitive::block(OpKey(2), 10.0, 10.0, 5.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let half = run(BooleanOp::Subtract, &t, &[(&below, at(-5.0, -5.0, -5.0))]);
    near(volume(&half), PI * PI * 3.0);
    // A cone of radius 1 and height 2, its top half cut away: a frustum.
    let cone = primitive::cone(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let top = primitive::block(OpKey(2), 4.0, 4.0, 4.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let frustum = run(BooleanOp::Subtract, &cone, &[(&top, at(-2.0, -2.0, 1.0))]);
    near(volume(&frustum), PI * 2.0 / 3.0 - PI * 0.25 / 3.0);
}

#[test]
fn three_holes_at_once() {
    let plate = primitive::block(OpKey(1), 6.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.4, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools: Vec<(&Body, Rigid)> = (0..3)
        .map(|i| (&rod, at(1.0 + 2.0 * i as f64, 1.0, -1.0)))
        .collect();
    let r = run(BooleanOp::Subtract, &plate, &tools);
    near(volume(&r), 12.0 - 3.0 * PI * 0.16);
}

#[test]
fn faces_on_one_surface_merge() {
    // Two blocks overlapping side by side, flush top, bottom, front and
    // back: one box.
    let a = primitive::block(OpKey(1), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let u = run(BooleanOp::Unite, &a, &[(&a, at(1.0, 0.0, 0.0))]);
    near(volume(&u), 6.0);
    let c = u.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (6, 12, 8));
    // A pocket flush with the top.
    let block = primitive::block(OpKey(1), 4.0, 4.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cutter = primitive::block(OpKey(2), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pocket = run(BooleanOp::Subtract, &block, &[(&cutter, at(1.0, 1.0, 1.0))]);
    near(volume(&pocket), 28.0);
    let c = pocket.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (11, 24, 16));
    // Two cylinders end to end on one axis: one cylinder.
    let cyl = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let long = run(BooleanOp::Unite, &cyl, &[(&cyl, at(0.0, 0.0, 2.0))]);
    near(volume(&long), PI * 4.0);
    let c = long.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (3, 2, 2));
}

#[test]
fn a_box_cornered_on_a_sphere_s_centre() {
    // Issue #106: a box whose corner sits on a sphere's centre, one edge
    // along the sphere's polar axis, so both poles lie on its boundary.
    // The cut came back as the target unchanged.
    let cube = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ball = primitive::sphere(OpKey(2), 1.2, &at(1.0, 1.0, 1.0))
        .unwrap()
        .0;
    let corner = primitive::block(OpKey(3), 2.0, 2.0, 2.0, &at(1.0, 1.0, 1.0))
        .unwrap()
        .0;
    let lens = run(BooleanOp::Intersect, &cube, &[(&ball, Rigid::IDENTITY)]);
    let v = volume(&lens);
    let r = run(BooleanOp::Subtract, &lens, &[(&corner, Rigid::IDENTITY)]);
    near(volume(&r), v * 7.0 / 8.0);
    let r = run(BooleanOp::Subtract, &ball, &[(&corner, Rigid::IDENTITY)]);
    near(volume(&r), 4.0 / 3.0 * PI * (1.2 * 1.2 * 1.2) * 7.0 / 8.0);
}

#[test]
fn an_octant_off_a_ball_whatever_its_seam() {
    // Issue #106 again: the box's faces through the ball's poles meet it
    // in half circles cut at the poles, whose parameters run past the end
    // of the period wherever the seam lies between them. Turning the ball
    // about its axis, or laying the axis along another of the box's
    // edges, moves the seam round the cuts.
    let corner = primitive::block(OpKey(3), 2.0, 2.0, 2.0, &at(1.0, 1.0, 1.0))
        .unwrap()
        .0;
    let want = 4.0 / 3.0 * PI * (1.2 * 1.2 * 1.2) * 7.0 / 8.0;
    let c = Point3::new(1.0, 1.0, 1.0);
    let unit = |x: f64, y: f64, z: f64| Vector3::new(x, y, z);
    let mut frames = Vec::new();
    for deg in [30.0, 90.0, 135.0, 200.0, 300.0] {
        let a = deg * PI / 180.0;
        let x = unit(ryukei::math::cos(a), ryukei::math::sin(a), 0.0);
        frames.push(Frame::new(c, unit(0.0, 0.0, 1.0), x).unwrap());
    }
    frames.push(Frame::new(c, unit(1.0, 0.0, 0.0), unit(0.0, 1.0, 0.0)).unwrap());
    frames.push(Frame::new(c, unit(0.0, -1.0, 0.0), unit(0.0, 0.0, -1.0)).unwrap());
    for f in frames {
        let ball = primitive::sphere(OpKey(2), 1.2, &Rigid::from_frame(&f))
            .unwrap()
            .0;
        let r = run(BooleanOp::Subtract, &ball, &[(&corner, Rigid::IDENTITY)]);
        near(volume(&r), want);
        let i = run(BooleanOp::Intersect, &ball, &[(&corner, Rigid::IDENTITY)]);
        near(volume(&i), want / 7.0);
    }
}

#[test]
fn a_rim_touching_a_bore_at_a_point_is_refused() {
    // Issue #88: a block bored along x (radius 3), then cut by a pin
    // (radius 1) standing on the bore's middle plane, its bottom rim
    // touching the bore at one point. The voids would meet at that point
    // alone: the cut must be refused, as when the pin's wall touches.
    let block = primitive::block(OpKey(1), 20.0, 30.0, 10.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let along_x = Rigid::from_frame(
        &Frame::new(
            Point3::new(-10.0, 15.0, 4.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    );
    let rod = primitive::cylinder(OpKey(2), 3.0, 40.0, &along_x)
        .unwrap()
        .0;
    let bored = run(BooleanOp::Subtract, &block, &[(&rod, Rigid::IDENTITY)]);
    for (h, z) in [(6.0, 4.0), (8.0, 2.0)] {
        let pin = primitive::cylinder(OpKey(3), 1.0, h, &at(10.0, 19.0, z))
            .unwrap()
            .0;
        let tools = [Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::IDENTITY,
        }];
        match boolean(OpKey(100), BooleanOp::Subtract, &bored, &tools) {
            Err(ryukei::Error::InvalidBoolean(_)) => {}
            Err(e) => panic!("pin at {z}: {e:?}"),
            Ok((r, _)) => panic!("pin at {z}: built, crossing {:?}", check_intersections(&r)),
        }
    }
}

#[test]
fn neighbouring_blind_bores_meeting_at_their_bottoms() {
    // Issue #276: a cylinder (radius 60 mm) bored radially by two blind
    // bores (radius 15 mm, 40 mm deep) from 40 mm out, 40 degrees apart,
    // as a radial engine's crankcase is. Their bottoms overlap, and by
    // symmetry both caps and both walls meet at two points. With the
    // second bore's axis written to six decimals the caps' line between
    // those points is 96 nm long, along both rims within their
    // tolerances: it is a point, and both cuts build as the exactly
    // symmetric ones do, one at a time or together.
    let mm = 1e-3;
    let frame = |o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
        Rigid::from_frame(&Frame::new(Point3::new(o[0], o[1], o[2]), v(z), v(x)).unwrap())
    };
    let up = [0.0, 0.0, 1.0];
    let case = primitive::cylinder(OpKey(1), 60.0 * mm, 80.0 * mm, &at(0.0, 0.0, -40.0 * mm))
        .unwrap()
        .0;
    let bore = |k: u128, o: [f64; 3], z: [f64; 3]| {
        primitive::cylinder(OpKey(k), 15.0 * mm, 40.0 * mm, &frame(o, z, up))
            .unwrap()
            .0
    };
    let first = bore(2, [40.0 * mm, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let a = 40f64.to_radians();
    let (c, s) = (ryukei::math::cos(a), ryukei::math::sin(a));
    let exact = bore(3, [40.0 * mm * c, 40.0 * mm * s, 0.0], [c, s, 0.0]);
    let written = bore(
        3,
        [30.641778 * mm, 25.711504 * mm, 0.0],
        [0.766044, 0.642788, 0.0],
    );
    let id = Rigid::IDENTITY;
    let want = volume_at(
        &run(BooleanOp::Subtract, &case, &[(&first, id), (&exact, id)]),
        0.1,
    );
    let bored = run(BooleanOp::Subtract, &case, &[(&first, id)]);
    let one_by_one = run(BooleanOp::Subtract, &bored, &[(&written, id)]);
    let together = run(BooleanOp::Subtract, &case, &[(&first, id), (&written, id)]);
    for b in [one_by_one, together] {
        assert_eq!(b.faces().count(), 7);
        near(volume_at(&b, 0.1), want);
    }
}

#[test]
fn boxes_joined_flush_under_a_flange_past_its_rim() {
    // Issue #280: a radial crankcase's flange (radius 72 mm, z -48 to
    // -40 mm) joined onto its case (radius 60 mm), then eight 16 x 16 x
    // 6 mm pads joined flush under the flange in turn, each reaching past
    // its rim with its far edge's middle on it, their axes written to six
    // decimals. The rim touches each pad's far edge: pad-1 was refused as
    // Uncertain naming one tool face twice (the touch's arcs ordered by
    // their tangents at a vertex the touch made tolerant), and with that
    // ordered, pad-2 (its touch reaching a hundred times pad-1's vertex's
    // tolerance). The pads lie wholly under the flange, so each join is
    // sound and adds exactly its volume.
    let mm = 1e-3;
    let place = |o: [f64; 2], x: [f64; 2]| {
        let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
        Rigid::from_frame(
            &Frame::new(
                Point3::new(o[0] * mm, o[1] * mm, -54.0 * mm),
                v([0.0, 0.0, 1.0]),
                v([x[0], x[1], 0.0]),
            )
            .unwrap(),
        )
    };
    let pads = [
        ([54.798721, 14.039236], [0.92388, 0.382683]),
        ([28.821308, 48.675786], [0.382683, 0.92388]),
        ([-14.039236, 54.798721], [-0.382683, 0.92388]),
        ([-48.675786, 28.821308], [-0.92388, 0.382683]),
        ([-54.798721, -14.039236], [-0.92388, -0.382683]),
        ([-28.821308, -48.675786], [-0.382683, -0.92388]),
        ([14.039236, -54.798721], [0.382683, -0.92388]),
        ([48.675786, -28.821308], [0.92388, -0.382683]),
    ];
    let case = primitive::cylinder(OpKey(1), 60.0 * mm, 80.0 * mm, &at(0.0, 0.0, -40.0 * mm))
        .unwrap()
        .0;
    let flange = primitive::cylinder(OpKey(2), 72.0 * mm, 8.0 * mm, &at(0.0, 0.0, -48.0 * mm))
        .unwrap()
        .0;
    let id = Rigid::IDENTITY;
    let flanged = run(BooleanOp::Unite, &case, &[(&flange, id)]);
    let mut joined = flanged.clone();
    for (i, (o, x)) in pads.into_iter().enumerate() {
        let pad = primitive::block(
            OpKey(3 + i as u128),
            16.0 * mm,
            16.0 * mm,
            6.0 * mm,
            &place(o, x),
        )
        .unwrap()
        .0;
        let tools = [Tool {
            key: ToolKey(1),
            body: &pad,
            place: id,
        }];
        joined = match boolean(OpKey(100 + i as u128), BooleanOp::Unite, &joined, &tools) {
            Ok((b, _)) => b,
            Err(e) => panic!("pad-{}: {e:?}", i + 1),
        };
    }
    volume_at(&joined, 0.1);
    let vol = |b: &Body| {
        ryukei::measure::mass(b, 1.0, &Default::default())
            .unwrap()
            .volume
            .value()
    };
    let added = vol(&joined) - vol(&flanged);
    let want = 8.0 * 16.0 * 16.0 * 6.0 * mm * mm * mm;
    assert!(
        (added - want).abs() <= 1e-6 * want,
        "{added} against {want}"
    );
}

#[test]
fn a_ball_trimmed_through_its_poles_meshes() {
    // Issue #78, found by ryucad's feature fuzz target in millimetres: a
    // box cut by a ball whose pole lies on one of its faces, either the
    // face through the ball's centre and along its axis (a loop through
    // both poles) or the top touching the ball at its pole. Joining the
    // edges either side of a pole ran a pcurve past it, and the ball's
    // face was left out of the mesh as BadDomain.
    for s in [1.0, 1e-3] {
        let block = primitive::block(OpKey(1), 20.0 * s, 10.0 * s, 5.0 * s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tilted = Rigid::from_frame(
            &Frame::new(
                Point3::new(5.0 * s, 0.0, 2.0 * s),
                Vector3::new(5.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let cube = s * s * s;
        let ball = primitive::sphere(OpKey(2), 4.0 * s, &tilted).unwrap().0;
        let r = run(BooleanOp::Intersect, &block, &[(&ball, Rigid::IDENTITY)]);
        near(volume_at(&r, s) / cube, 205.0 * PI / 6.0);
        let ball = primitive::sphere(OpKey(2), 4.0 * s, &at(9.0 * s, 5.0 * s, s))
            .unwrap()
            .0;
        let r = run(BooleanOp::Intersect, &block, &[(&ball, Rigid::IDENTITY)]);
        near(volume_at(&r, s) / cube, 175.0 * PI / 3.0);
    }
}

/// A refusal names the same faces however the work is scheduled: the
/// boolean's parallel steps keep the first failure in their own order, not
/// whichever thread fails first. The `feature` fuzz target's interference
/// found it: a 20 × 10 × 5 mm block with a 2 mm pocket in its top edge,
/// against itself placed as a revolute mate at 12° leaves it, was
/// `Uncertain` at more than one pair of faces. That placement builds since
/// #478's fix; at 45° it is still refused, and serves.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn refusals_name_the_same_faces_on_any_number_of_threads() {
    use ryukei::geom::UnitVector3;
    let mm = 1e-3;
    let block = primitive::block(OpKey(1), 20.0 * mm, 10.0 * mm, 5.0 * mm, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pocket = primitive::block(
        OpKey(2),
        2.0 * mm,
        2.0 * mm,
        2.0 * mm,
        &at(9.0 * mm, 4.0 * mm, 4.0 * mm),
    )
    .unwrap()
    .0;
    let b = run(BooleanOp::Subtract, &block, &[(&pocket, Rigid::IDENTITY)]);
    let turn = |deg: f64| Rigid::rotation(UnitVector3::Z, deg * PI / 180.0);
    let shift = |x: f64| at(x, 0.0, 0.0);
    let turned = shift(5.0 * mm).then_after(&turn(45.0)).inverse();
    let refusal = |threads: usize| {
        let tools = [Tool {
            key: ToolKey(7),
            body: &b,
            place: turned,
        }];
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| boolean(OpKey(8), BooleanOp::Intersect, &b, &tools))
            .map(|_| ())
            .expect_err("refused")
    };
    let first = refusal(1);
    assert!(
        matches!(
            first,
            ryukei::Error::InvalidBoolean(ryukei::BooleanError::Uncertain { .. })
        ),
        "{first:?}"
    );
    for threads in [1, 8, 1, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8] {
        assert_eq!(refusal(threads), first, "on {threads} threads");
    }
}

/// A face on a swept surface takes part in a boolean like any other: a
/// block through a spline blob's side cuts it, and what the cut takes and
/// what it leaves make up the blob. A block inside it, which only the
/// planar caps meet, cuts its exact volume out.
#[test]
fn a_swept_face_takes_part() {
    use ryukei::geom::{Curve2, KnotVector, NurbsCurve2, Point2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::sync::Arc;
    // A blob: a periodic cubic round the origin, extruded 1 up.
    let n: u32 = 8;
    let pts: Vec<Point2> = (0..n)
        .map(|i| {
            let (s, c) = ryukei::math::sin_cos(2.0 * PI * f64::from(i) / f64::from(n));
            let k = [1.0, 0.8, 1.1, 0.9][i as usize % 4];
            Point2::new(k * c, k * s)
        })
        .collect();
    let knots: Vec<f64> = (0..=n).map(f64::from).collect();
    let kv = KnotVector::periodic(3, &knots, &vec![1; n as usize + 1]).unwrap();
    let blob = Curve2::Nurbs2(Arc::new(NurbsCurve2::new(kv, pts, None).unwrap()));
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: blob,
                t0: 0.0,
                t1: f64::from(n),
            }],
        }],
    })
    .unwrap();
    let (body, _) = extrude(OpKey(1), &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0).unwrap();
    let (through, _) = primitive::block(OpKey(2), 1.0, 1.0, 0.5, &at(0.5, -0.5, 0.25)).unwrap();
    let cut = run(BooleanOp::Subtract, &body, &[(&through, Rigid::IDENTITY)]);
    let kept = run(BooleanOp::Intersect, &body, &[(&through, Rigid::IDENTITY)]);
    near(volume(&cut) + volume(&kept), volume(&body));
    let (inside, _) = primitive::block(OpKey(4), 0.6, 0.6, 2.0, &at(-0.3, -0.3, -0.5)).unwrap();
    let r = run(BooleanOp::Subtract, &body, &[(&inside, Rigid::IDENTITY)]);
    assert!((volume(&body) - volume(&r) - 0.36).abs() <= 1e-3);
}

/// A rod through a block's face turned 30° about z, its axis a tenth of
/// a nanoradian off the face's normal (issue #157: a bore's axis given to
/// nine digits). The cosine rounds past 1, so the section's ellipse came
/// out with its axes swapped, was refused, and the near-axis spline path
/// cut a rim off the cylinder. Within resolution of square, the section
/// is a circle in the plane.
#[test]
fn a_rod_a_tenth_of_a_nanoradian_off_square_cuts_a_circle() {
    use ryukei::geom::Curve;
    let turn = Rigid::rotation(Vector3::new(0.0, 0.0, 1.0).normalize().unwrap(), -PI / 6.0);
    let block = primitive::block(OpKey(1), 0.2, 0.2, 0.06, &turn).unwrap().0;
    for z in [[0.5, 0.866025404, 0.0], [0.5, 0.8660254037844386, 0.0]] {
        let z = Vector3::new(z[0], z[1], z[2]);
        let centre = turn.apply_point(Point3::new(0.1, 0.1, 0.03));
        let f = Frame::new(
            centre - z.normalize().unwrap().get() * 0.15,
            z,
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap();
        let rod = primitive::cylinder(OpKey(2), 0.02, 0.2, &Rigid::from_frame(&f))
            .unwrap()
            .0;
        let cut = run(BooleanOp::Subtract, &block, &[(&rod, Rigid::IDENTITY)]);
        let rims = cut
            .edges()
            .filter(|&e| {
                matches!(
                    cut.curve(cut.edge(e).unwrap().curve),
                    Some(Curve::Circle(_))
                )
            })
            .count();
        assert_eq!(rims, 2);
        // A blind hole 0.15 deep: the rod starts outside and ends inside.
        near(volume(&cut), 0.2 * 0.2 * 0.06 - PI * 0.02 * 0.02 * 0.15);
    }
}

#[test]
fn a_notched_box_against_its_copy_turned_12_degrees() {
    // Issue #478: a box 20 × 10 × 5 mm notched by a 2 mm cube from its
    // top, against itself turned 12° about z and moved 5 mm along x, so
    // the copy's corner lies on the box's front edges. Where the copy's
    // side leaves the box's bottom and top along a line at 12°, the faces'
    // boxes overlap a few nanometres thick, so their line was clipped to a
    // sliver 75 nm long, taken for a point at its middle 38 nm from the
    // corner: a vertex of its own, and an edge 38 nm long the split
    // couldn't order (`Uncertain`). Both turns, each placement and its
    // inverse, whose intersections are congruent (`A ∩ P(A)` is `P` of
    // `P⁻¹(A) ∩ A`), so of one volume. (The differences leave a wedge
    // meeting the rest along the corner's vertical line: non-manifold.)
    let s = 1e-3;
    let b = primitive::block(OpKey(1), 20.0 * s, 10.0 * s, 5.0 * s, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let c = primitive::block(OpKey(2), 2.0 * s, 2.0 * s, 2.0 * s, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let notched = run(
        BooleanOp::Subtract,
        &b,
        &[(&c, at(9.0 * s, 4.0 * s, 4.0 * s))],
    );
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    for deg in [12.0f64, -12.0] {
        let turn = Rigid::rotation(z, deg.to_radians());
        let moved = at(5.0 * s, 0.0, 0.0).then_after(&turn);
        let [v, w] = [moved, moved.inverse()].map(|place| {
            volume_at(
                &run(BooleanOp::Intersect, &notched, &[(&notched, place)]),
                s,
            )
        });
        near(v / w, 1.0);
        let tool = [Tool {
            key: ToolKey(1),
            body: &notched,
            place: moved,
        }];
        let both = run(BooleanOp::Intersect, &notched, &[(&notched, moved)]);
        ryukei_testkit::right::assert_right(
            &format!("{deg} degrees"),
            BooleanOp::Intersect,
            &notched,
            &tool,
            &both,
        );
    }
}

/// The faces of a body that aren't planes in NURBS form, as a file writes
/// a chip's rounded edges.
fn spline_rounded(mut b: Body) -> Body {
    ryukei_testkit::nurbs::convert_where(&mut b, |s| !matches!(s, ryukei::geom::Surface::Plane(_)))
        .unwrap();
    b
}

/// Issue #436: a PCBA's parts are placed by poses a file wrote in single
/// precision (a quarter turn about x whose cosine is -4.37e-8, its axes
/// 1.75e-7 rad off), so a part standing on the board meets the board's
/// plane at that angle. Over the part's footprint its bottom lies within
/// a nanometre of the board's top, and a cylinder lying on the board (a
/// part's 5 µm edge round, a pin) stays tangent to it within resolution:
/// they touch, and the intersection is a touch or nothing, never
/// `Uncertain`; the union and the difference hold the volumes they
/// should.
#[test]
fn a_part_tilted_by_single_precision_stands_on_its_board() {
    use ryukei::{BooleanError, Error};
    let board = primitive::block(OpKey(1), 0.1, 0.08, 1.6e-3, &at(-0.05, -0.04, -1.6e-3))
        .unwrap()
        .0;
    let mm = 1e-3;
    // A 0603 resistor's body in its own frame (y up), and a pin lying
    // along x, each turned onto the board by the file's pose.
    let block = primitive::block(
        OpKey(2),
        1.6 * mm,
        0.45 * mm,
        0.8 * mm,
        &at(-0.8 * mm, 0.0, -0.4 * mm),
    )
    .unwrap()
    .0;
    let lying = |r: f64| {
        let frame = Frame::new(
            Point3::new(-0.5 * mm, r, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
        primitive::cylinder(OpKey(3), r, mm, &Rigid::from_frame(&frame))
            .unwrap()
            .0
    };
    // The block with the long edges of its bottom rounded at 5 µm, as a
    // chip's terminations are: rounds tangent to the bottom, which lies
    // on the board.
    let rounded = {
        use ryukei::blend::{BlendKind, EdgeBlend, blend};
        use ryukei::name::{FaceRole, Name, Role};
        let edge = |a: FaceRole, b: FaceRole| {
            let mut f = [
                Name::derive(OpKey(2), Role::Face(a), &[]),
                Name::derive(OpKey(2), Role::Face(b), &[]),
            ];
            f.sort();
            EdgeBlend {
                edge: Name::derive(OpKey(2), Role::Edge, &f),
                kind: BlendKind::Fillet { radius: 5e-6 },
            }
        };
        let edges = [
            edge(FaceRole::MinusY, FaceRole::PlusX),
            edge(FaceRole::MinusY, FaceRole::MinusX),
        ];
        blend(OpKey(4), &block, &edges).unwrap().0
    };
    let v_block = 1.6 * 0.45 * 0.8 * mm * mm * mm;
    let parts = [
        ("rounded", rounded, v_block),
        ("block", block, v_block),
        ("pin", lying(0.2 * mm), PI * 0.04 * mm * mm * mm),
        ("round", lying(5e-6), PI * 25e-12 * mm),
    ];
    let poses = [
        (
            Point3::new(0.049225082525937 - 0.05, 0.041125093777813 - 0.04, 0.0),
            Vector3::new(1.748455531469e-07, -1.0, -4.371140912996e-08),
            Vector3::new(1.0, 1.748455531469e-07, 0.0),
        ),
        (
            Point3::new(0.0123, -0.0071, 0.0),
            Vector3::new(0.0, -1.0, -4.371139e-08),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        (
            Point3::new(-0.021, 0.013, 0.0),
            Vector3::new(1.748455531469e-07, 1.0, -4.371140912996e-08),
            Vector3::new(-1.0, 1.748455531469e-07, 0.0),
        ),
        (
            Point3::new(0.025224945196836 - 0.05, 0.019424959500469 - 0.04, 0.0),
            Vector3::new(-8.742277657348e-08, 1.0, -4.371140912996e-08),
            Vector3::new(-1.0, -8.742277657348e-08, 0.0),
        ),
    ];
    let mut poses = poses.to_vec();
    for sx in [1.0, -1.0] {
        for sz in [1.0, -1.0] {
            for e in [4.371140912996e-08, 2.9e-7] {
                poses.push((
                    Point3::new(0.0031 * sx, -0.0027 * sz, 0.0),
                    Vector3::new(-8.742277657348e-08 * sx, sz, -e),
                    Vector3::new(-sz, -8.742277657348e-08 * sx, 0.0),
                ));
            }
        }
    }
    let slab = 0.1 * 0.08 * 1.6e-3;
    for (name, part, v_part) in &parts {
        for (i, &(o, z, x)) in poses.iter().enumerate() {
            let place = Rigid::from_frame(&Frame::new(o, z, x).unwrap());
            for op in [BooleanOp::Intersect, BooleanOp::Unite, BooleanOp::Subtract] {
                let r = boolean(
                    OpKey(10),
                    op,
                    &board,
                    &[Tool {
                        key: ToolKey(1),
                        body: part,
                        place,
                    }],
                );
                let close = |v: f64, want: f64| (v - want).abs() < 1e-6 * want;
                match (op, r) {
                    (BooleanOp::Intersect, Ok((b, _))) => {
                        assert!(
                            b.faces().next().is_none(),
                            "{name}, pose {i}: shares a volume"
                        )
                    }
                    (
                        BooleanOp::Intersect,
                        Err(Error::InvalidBoolean(BooleanError::NonManifold { .. })),
                    ) => {}
                    // A line contact leaves the union and the difference
                    // non-manifold too.
                    (_, Err(Error::InvalidBoolean(BooleanError::NonManifold { .. })))
                        if *name != "block" => {}
                    (BooleanOp::Unite, Ok((b, _))) => {
                        let v = volume(&b);
                        assert!(close(v, slab + v_part), "{name}, pose {i}: {v}");
                    }
                    (BooleanOp::Subtract, Ok((b, _))) => {
                        let v = volume(&b);
                        assert!(close(v, slab), "{name}, pose {i}: {v}");
                    }
                    (op, r) => panic!("{name}, pose {i}, {op:?}: {:?}", r.err()),
                }
            }
        }
    }
}

/// The rest of issue #436: a capacitor's spline round, tangent to the
/// capacitor's bottom along its edge, met by a pad standing on that bottom
/// (its bottom the capacitor's, tilted 4.4e-8 rad by a file's
/// single-precision pose) and holding the round's whole length. The pad's
/// bottom cuts the round a few hundredths of a nanometre deep, in an arc
/// between the edge's vertices a few resolutions beside it: a touch along
/// the edge, so the intersection is the block's end inside the pad.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn a_tilted_pad_under_a_spline_round_holds_the_rounded_end() {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    let mm = 1e-3;
    let r = 40e-6;
    let block = primitive::block(
        OpKey(2),
        1.6 * mm,
        0.45 * mm,
        0.8 * mm,
        &at(-0.8 * mm, 0.0, -0.4 * mm),
    )
    .unwrap()
    .0;
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [
            Name::derive(OpKey(2), Role::Face(a), &[]),
            Name::derive(OpKey(2), Role::Face(b), &[]),
        ];
        f.sort();
        EdgeBlend {
            edge: Name::derive(OpKey(2), Role::Edge, &f),
            kind: BlendKind::Fillet { radius: r },
        }
    };
    let edges = [
        edge(FaceRole::MinusY, FaceRole::PlusX),
        edge(FaceRole::MinusY, FaceRole::MinusX),
    ];
    let part = spline_rounded(blend(OpKey(4), &block, &edges).unwrap().0);
    // The pad: from `dx` along x past the block's end, up from its bottom,
    // past both sides along z.
    let pad = primitive::block(OpKey(5), 0.7 * mm, 0.4 * mm, 1.0 * mm, &Rigid::IDENTITY)
        .unwrap()
        .0;
    // Turned about z alone, the pad's bottom stands `tilt × (x - dx)`
    // above the block's: over the round's tangent edge (x = 0.76 mm) the
    // same height all along, so it cuts the round from end to end (a
    // positive tilt; 2.2e-11 m deep at the file's 4.37e-8) or clears it.
    for (tilt, dx) in [
        (4.371140912996e-08, 0.25),
        (-4.371140912996e-08, 0.25),
        (1.748455531469e-07, 0.3),
        (-1.748455531469e-07, 0.3),
    ] {
        let frame = Frame::new(
            Point3::new(dx * mm, 0.0, -0.5 * mm),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, tilt, 0.0),
        )
        .unwrap();
        let r0 = boolean(
            OpKey(10),
            BooleanOp::Intersect,
            &part,
            &[Tool {
                key: ToolKey(1),
                body: &pad,
                place: Rigid::from_frame(&frame),
            }],
        );
        let b = match r0 {
            Ok((b, _)) => b,
            Err(e) => panic!("tilt {tilt}: {e:?}"),
        };
        let want = (0.8 - dx) * 0.4 * 0.8 * mm * mm * mm - (1.0 - PI / 4.0) * r * r * 0.8 * mm;
        assert_eq!(check(&b), [], "tilt {tilt}");
        let v = ryukei::measure::mass(&b, 1.0, &Default::default())
            .unwrap()
            .volume
            .value();
        assert!(
            (v - want).abs() < 1e-6 * want,
            "tilt {tilt}: {v} against {want}"
        );
    }
}

/// Two 10 mm blocks, the second standing on the first's top, sides flush,
/// sunk `d` into it, both turned by `turn` about x: the first, and the
/// second placed.
fn sunk_blocks(d: f64, turn: f64) -> (Body, Body, Rigid) {
    let s = 0.01;
    let x = Vector3::new(1.0, 0.0, 0.0).normalize().unwrap();
    let r = Rigid::rotation(x, turn);
    let a = primitive::block(OpKey(1), s, s, s, &r).unwrap().0;
    let b = primitive::block(OpKey(2), s, s, s, &Rigid::IDENTITY)
        .unwrap()
        .0;
    (a, b, r.then_after(&at(0.0, 0.0, s - d)))
}

#[test]
fn blocks_sunk_into_each_other_by_less_than_a_touch_meet_in_nothing() {
    // Issue #558: blocks with flush sides sunk 30 to 80 nm into each
    // other were `Uncertain`. Their corners cluster into one vertex each
    // (within a touch's reach), but the edge of one's top and the line
    // where the other's bottom meets its side stayed two edges between
    // those vertices, which the split couldn't order; turned, at one
    // resolution apart, an edge was fitted onto the other's plane as a
    // spline its line's crossings couldn't settle; and in a debug build
    // the slab between them, two faces sharing every edge, failed the
    // check (`NotOutward`). They meet only within the tolerances now: the
    // intersection is empty, both ways round, square and turned.
    for turn in [0.0, PI / 6.0] {
        for d in [0.0, 10e-9, 20e-9, 30e-9, 50e-9, 80e-9] {
            let (a, b, place) = sunk_blocks(d, turn);
            let i = run(BooleanOp::Intersect, &a, &[(&b, place)]);
            assert_eq!(i.faces().count(), 0, "turn {turn} d {d}");
        }
        // Past the reach of a touch, the slab is a solid.
        let (a, b, place) = sunk_blocks(2e-6, turn);
        let i = run(BooleanOp::Intersect, &a, &[(&b, place)]);
        let v = volume(&i);
        assert!((v - 2e-10).abs() <= 1e-3 * 2e-10, "turn {turn}: {v}");
    }
}

/// #550: a file's solids united under the union scope, each face pair
/// met under its cap. A union no pair of which comes near the cap is the
/// plain union, bit for bit, and spends the same units.
#[test]
fn a_files_solids_unite_as_the_plain_union_does() {
    use ryukei::boolean::{boolean_with, unite_solids_with};
    use ryukei::work::Work;
    let (b, _) = primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
    let (c, _) = primitive::cylinder(OpKey(2), 0.3, 2.0, &Rigid::IDENTITY).unwrap();
    let tools = [Tool {
        key: ToolKey(1),
        body: &c,
        place: Rigid::translation(Vector3::new(0.5, 0.5, -0.5)),
    }];
    let (w1, w2) = (Work::unlimited(), Work::unlimited());
    let (plain, pj) = boolean_with(OpKey(3), BooleanOp::Unite, &b, &tools, &w1).unwrap();
    let (capped, cj) = unite_solids_with(OpKey(3), &b, &tools, &w2).unwrap();
    assert_eq!(capped.dump(), plain.dump());
    assert_eq!(cj, pj);
    assert_eq!(w2.spent(), w1.spent());
}

/// A boolean between the flat-span twin's prism and block (design 551,
/// #585): the prism's flat span lies on the block's top, so it is split
/// off and coincident there. The union is sound and holds both volumes,
/// and the journal has the split.
#[test]
fn a_spline_with_a_flat_span_on_a_tool_unites() {
    use ryukei::boolean::{BooleanOp, Tool, boolean};
    use ryukei::geom::Rigid;
    use ryukei::name::{Event, OpKey, ToolKey};
    let (prism, slab) = ryukei_testkit::nurbs::flat_span_twin();
    let (u, journal) = boolean(
        OpKey(51),
        BooleanOp::Unite,
        &prism,
        &[Tool {
            key: ToolKey(1),
            body: &slab,
            place: Rigid::IDENTITY,
        }],
    )
    .expect("united");
    assert_eq!(ryukei::check::check(&u), []);
    assert!(ryukei::check::check_intersections(&u).is_empty());
    let v = |b: &ryukei::topo::Body| {
        ryukei_testkit::mesh::volume_and_area(
            &ryukei::mesh::tessellate(b, &ryukei::mesh::MeshParams::new(1e-6, 0.3)).unwrap(),
        )
        .0
    };
    let (want, got) = (v(&prism) + v(&slab), v(&u));
    assert!((got - want).abs() <= 1e-3 * want, "{got} against {want}");
    assert!(
        journal
            .events()
            .iter()
            .any(|e| matches!(e, Event::Split { children, .. } if children.len() == 2))
    );
}

/// The intersection of #804's pair (two 20.4 mm blocks on a 20 mm pitch
/// along x, sharing a 0.4 mm slab, the second turned through `deg` about
/// `axis`), and the work it took.
fn slab_pair(axis: ryukei::geom::UnitVector3, deg: f64) -> u64 {
    use ryukei::boolean::boolean_with;
    use ryukei::work::Work;
    let s = 0.0204;
    let a = primitive::block(OpKey(1), s, s, s, &at(-0.0302, 0.0098, -0.0102))
        .unwrap()
        .0;
    let b = primitive::block(OpKey(2), s, s, s, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let corner = at(-0.0102, 0.0098, -0.0102);
    let w = Work::unlimited();
    let place = Rigid::rotation(axis, deg * PI / 180.0).then_after(&corner);
    let (i, _) = boolean_with(
        OpKey(3),
        BooleanOp::Intersect,
        &a,
        &[Tool {
            key: ToolKey(1),
            body: &b,
            place,
        }],
        &w,
    )
    .unwrap();
    assert!(i.faces().next().is_some(), "{axis:?} {deg}°: no overlap");
    w.spent()
}

/// #804: two 20.4 mm blocks on a 20 mm pitch along x share a 0.4 mm
/// slab; the second turned about x, in the plane of the faces they share
/// (ryucad 26.B's cube of layers). The intersection took ~830 ms against
/// ~4 ms for the same pair turned out of that plane: it is to take about
/// the same work.
#[test]
fn blocks_sharing_a_slab_turned_in_their_plane_take_a_tilts_work() {
    use ryukei::geom::UnitVector3;
    for deg in [1.0, 6.0] {
        let in_plane = slab_pair(UnitVector3::X, deg);
        let tilted = slab_pair(UnitVector3::Y, deg);
        eprintln!("{deg}°: in plane {in_plane} units, tilted {tilted}");
        assert!(
            in_plane <= 4 * tilted,
            "{deg}°: in plane {in_plane} units, tilted {tilted}"
        );
    }
}

/// #804's in-plane pair at 1°, twenty times, timed: for a profiler.
#[test]
#[ignore]
fn profile_804() {
    use ryukei::geom::UnitVector3;
    for (axis, name) in [(UnitVector3::X, "in plane"), (UnitVector3::Y, "tilted")] {
        let t = std::time::Instant::now();
        let mut units = 0;
        for _ in 0..20 {
            units = slab_pair(axis, 1.0);
        }
        eprintln!(
            "{name}: {units} units, {:.1} ms each",
            t.elapsed().as_secs_f64() * 50.0
        );
    }
}

/// ryukei 22.D's boolean twin (design 724): a pin subtracted from a
/// conical bore whose wall it grazes, and from one it crosses. Each
/// result checks clean, and 2,000 seeded points away from every surface
/// fall where the block, the bore and the pin say they should.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_pin_grazing_or_crossing_a_conical_bore_is_cut() {
    use ryukei::intersect::{Inclusion, point_in_body};
    use ryukei_testkit::ruled_pin::{BITE, CROSSING, bored, cut, expected, pin};
    for bite in [BITE, CROSSING] {
        let b = bored(bite);
        let (r, _) = cut(&b, &pin()).unwrap_or_else(|e| panic!("bite {bite:e}: {e:?}"));
        assert_eq!(check(&r), [], "bite {bite:e}");
        assert_eq!(check_intersections(&r), [], "bite {bite:e}");
        let mut rng = ryukei_testkit::Lcg::new(0x22d);
        let mut seen = 0;
        while seen < 2000 {
            let p = Point3::new(
                rng.next_f64(0.0, 0.04),
                rng.next_f64(0.0, 0.04),
                rng.next_f64(0.0, 0.03),
            );
            let Some(want) = expected(bite, p, 1e-5) else {
                continue;
            };
            seen += 1;
            let got = point_in_body(&r, p).unwrap();
            assert_eq!(got == Inclusion::Inside, want, "bite {bite:e} at {p:?}");
        }
    }
}

/// A box's corner quarter, its vertical edge on the axis (`z`) of a body
/// placed by `pose` and turned `turn` about it, cut from `target`.
fn quarter(
    op: BooleanOp,
    target: &Body,
    turn: f64,
    pose: &Rigid,
    h: f64,
) -> Result<Body, ryukei::Error> {
    use ryukei::geom::UnitVector3;
    let (b, _) = primitive::block(OpKey(20), 0.1, 0.1, h + 0.02, &Rigid::IDENTITY).unwrap();
    let place = pose
        .then_after(&Rigid::rotation(UnitVector3::Z, turn))
        .then_after(&at(0.0, 0.0, -0.01));
    let tool = Tool {
        key: ToolKey(1),
        body: &b,
        place,
    };
    boolean(OpKey(21), op, target, &[tool]).map(|(b, _)| b)
}

/// A sound body's volume from its mass at a coarse chord: its value is
/// the closed form's to rounding for these, its bound far wider. The
/// chord sets the bound and the time, not the value.
fn coarse_volume(b: &Body) -> f64 {
    let options = ryukei::measure::MassOptions {
        chord: Some(1e-2),
        ..Default::default()
    };
    ryukei::measure::mass(b, 1.0, &options)
        .unwrap()
        .volume
        .value()
}

/// #2337: a box's edge exactly on a cone's axis meets the cone at its tip
/// alone, but the plane of each side also cuts the ruling opposite, which
/// a steep cone keeps within the box's tolerance for many times it: a
/// stub taken for a vertex of its own, or an edge, and the cut refused.
///
/// The box is turned by each of `turns`, in steps of five degrees.
fn quarters_of_a_cone(r: f64, ratio: f64, pose: &Rigid, turns: &[u32], measured: bool) {
    let h = r * ratio;
    let whole = PI * r * r * h / 3.0;
    let (cone, _) = primitive::cone(OpKey(1), r, h, pose).unwrap();
    for &k in turns {
        let turn = PI * f64::from(k) / 36.0;
        for (op, part) in [(BooleanOp::Subtract, 0.75), (BooleanOp::Intersect, 0.25)] {
            let what = format!("radius {r}, {ratio} times, turn {k}, {op:?}, {pose:?}");
            let cut = quarter(op, &cone, turn, pose, h).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(check(&cut), [], "{what}");
            assert_eq!(check_intersections(&cut), [], "{what}");
            if measured {
                let v = coarse_volume(&cut);
                let want = whole * part;
                assert!((v - want).abs() <= 1e-9 * want, "{what}: {v} {want}");
            }
        }
    }
}

/// Every eighth of a turn, where most were refused; in a debug build two
/// heights and two turns.
#[test]
fn a_box_cornered_on_a_cones_axis_cuts_a_quarter() {
    let (ratios, turns): (&[f64], &[u32]) = if cfg!(debug_assertions) {
        (&[2.0, 5.0], &[0, 9])
    } else {
        (&[0.5, 2.0, 5.0, 20.0], &[0, 9, 18, 27, 36, 45, 54, 63])
    };
    for &ratio in ratios {
        quarters_of_a_cone(0.01, ratio, &Rigid::IDENTITY, turns, true);
    }
}

/// A needle's face takes many triangles at a display's quality, 142,506 at
/// 300 times, and is no face that can't be meshed (#2311).
#[test]
fn a_box_cornered_on_a_needles_axis_cuts_a_quarter() {
    for (r, ratio) in [
        (0.01, 270.0),
        (0.01, 300.0),
        (0.01, 1000.0),
        (0.001, 3000.0),
    ] {
        let h = r * ratio;
        let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        let cut = quarter(BooleanOp::Subtract, &cone, 0.0, &Rigid::IDENTITY, h)
            .unwrap_or_else(|e| panic!("{ratio} times: {e}"));
        assert_eq!(check(&cut), [], "{ratio} times");
        let (got, right) = (coarse_volume(&cut), PI * r * r * h / 4.0);
        assert!(
            (got - right).abs() <= 1e-9 * right,
            "{ratio} times: {got:e}, not {right:e}"
        );
    }
}

/// Nor is a cone's face with 1,604 holes cut in half through the tip.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build")]
fn a_cone_full_of_holes_is_cut_through_its_tip() {
    let cone = primitive::cone(OpKey(1), 0.05, 0.05, &at(0.0, 0.0, -0.05))
        .unwrap()
        .0;
    let pitch = 0.045 / 32.0;
    let pin = primitive::cylinder(OpKey(2), 0.3 * pitch, 0.2, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let holes: Vec<(&Body, Rigid)> = (-32..=32)
        .flat_map(|i| (0..=32).map(move |j| (f64::from(i) * pitch, (f64::from(j) + 0.5) * pitch)))
        .filter(|(x, y)| x * x + y * y < 0.045 * 0.045)
        .map(|(x, y)| (&pin, at(x, y, -0.1)))
        .collect();
    assert_eq!(holes.len(), 1604);
    let holed = run(BooleanOp::Subtract, &cone, &holes);
    let block = primitive::block(OpKey(3), 0.5, 0.5, 0.4, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let half = run(
        BooleanOp::Subtract,
        &holed,
        &[(&block, at(-0.25, -0.5, -0.2))],
    );
    assert_eq!(half.faces().count(), 1607);
}

/// The same for three radii and twelve heights, each also moved and
/// turned as a whole. Every body is cut at 0° and at a few of the other
/// steps of five degrees, spread so that the low cones between them, and
/// the tall ones, are cut at every step: a cut of a tall one takes up to a
/// second, whatever its turn.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_box_cornered_on_a_cones_axis_cuts_a_quarter_however_steep_and_turned() {
    use ryukei::geom::UnitVector3;
    const LOW: [f64; 8] = [0.1, 0.5, 1.02, 1.75, 1.8, 2.0, 5.0, 7.0];
    const TALL: [f64; 4] = [10.0, 20.0, 50.0, 300.0];
    let askew = at(0.013, -0.02, 0.007)
        .then_after(&Rigid::rotation(UnitVector3::X, 0.3))
        .then_after(&Rigid::rotation(UnitVector3::Z, 0.7));
    let poses = [Rigid::IDENTITY, askew];
    // 0° and every `step`th turn from `first`.
    let turns = |first: usize, step: usize| -> Vec<u32> {
        let some = (first..72).step_by(step).filter(|&k| k > 0);
        core::iter::once(0).chain(some).map(|k| k as u32).collect()
    };
    let turns = &turns;
    std::thread::scope(|s| {
        for (i, r) in [0.005, 0.01, 0.02].into_iter().enumerate() {
            s.spawn(move || {
                for (j, pose) in poses.iter().enumerate() {
                    for (k, ratio) in LOW.into_iter().enumerate() {
                        let first = (k + 3 * i + 4 * j) % 8;
                        quarters_of_a_cone(r, ratio, pose, &turns(first, 8), j == 0);
                    }
                    for (k, ratio) in TALL.into_iter().enumerate() {
                        let first = 12 * j + 4 * i + k;
                        let measured = j == 0 && ratio <= 10.0;
                        quarters_of_a_cone(r, ratio, pose, &turns(first, 24), measured);
                    }
                }
            });
        }
    });
}

/// The same with the cone a hole, and with the box's edge leaning through
/// the tip: the two sides make up the whole. The tall ones at fewer turns:
/// each cut of one takes a second or two.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_box_cornered_on_a_conical_hole_or_leaning_through_a_tip() {
    use ryukei::geom::UnitVector3;
    let r = 0.01;
    for ratio in [0.5, 2.0, 10.0, 20.0] {
        let h = r * ratio;
        let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        let slab = primitive::block(OpKey(3), 0.06, 0.06, h + 0.01, &at(-0.03, -0.03, 0.0))
            .unwrap()
            .0;
        let holed = run(BooleanOp::Subtract, &slab, &[(&cone, Rigid::IDENTITY)]);
        let half = ryukei::math::atan2(1.0, ratio);
        let sides = |what: &str, body: &Body, turn: f64, pose: &Rigid, z: f64| {
            [BooleanOp::Subtract, BooleanOp::Intersect].map(|op| {
                let b = quarter(op, body, turn, pose, z)
                    .unwrap_or_else(|e| panic!("{what}, {op:?}: {e}"));
                assert_eq!(check(&b), [], "{what}, {op:?}");
                assert_eq!(check_intersections(&b), [], "{what}, {op:?}");
                coarse_volume(&b)
            })
        };
        let whole = coarse_volume(&holed);
        let tall = ratio >= 10.0;
        for k in 0..12 {
            if tall && ![0, 1, 8].contains(&k) {
                continue;
            }
            let turn = PI * f64::from(k) / 6.0;
            let what = format!("a hole {ratio} times, turn {k}");
            let [a, b] = sides(&what, &holed, turn, &Rigid::IDENTITY, h);
            assert!(
                (a + b - whole).abs() <= 1e-9 * whole,
                "{what}: {a} {b} {whole}"
            );
        }
        let whole = coarse_volume(&cone);
        for (i, lean) in [1e-9, 1e-6, 0.3 * half].into_iter().enumerate() {
            // About the tip, the box from below its base to past it.
            let pose = at(0.0, 0.0, h)
                .then_after(&Rigid::rotation(UnitVector3::X, lean))
                .then_after(&at(0.0, 0.0, -h));
            for k in [0, 1, 4] {
                if tall && k == [4, 1, 4][i] {
                    continue;
                }
                let turn = PI * f64::from(k) / 12.0;
                let what = format!("leaning {lean}, {ratio} times, turn {k}");
                let [a, b] = sides(&what, &cone, turn, &pose, h);
                // Its sides' ellipses are fitted.
                assert!(
                    (a + b - whole).abs() <= 1e-6 * whole,
                    "{what}: {a} {b} {whole}"
                );
            }
        }
    }
}

/// What really touches itself at a tip, or along an axis, is still
/// refused at every height (#2337); the tall ones in release builds only.
#[test]
fn a_result_touching_itself_at_a_cones_tip_is_still_refused() {
    use ryukei::geom::UnitVector3;
    let r = 0.01;
    let refused = |what: &str, op: BooleanOp, target: &Body, tools: &[(&Body, Rigid)]| {
        let tools: Vec<Tool> = tools
            .iter()
            .enumerate()
            .map(|(i, (b, place))| Tool {
                key: ToolKey(i as u128 + 1),
                body: b,
                place: *place,
            })
            .collect();
        match boolean(OpKey(9), op, target, &tools) {
            Err(ryukei::Error::InvalidBoolean(
                ryukei::BooleanError::NonManifold { .. } | ryukei::BooleanError::Uncertain { .. },
            )) => {}
            other => panic!("{what}: {:?}", other.map(|_| "a body")),
        }
    };
    let ratios = [0.5, 1.8, 5.0, 10.0, 20.0, 300.0];
    let some = if cfg!(debug_assertions) { 3 } else { 6 };
    for ratio in &ratios[..some] {
        let h = r * ratio;
        let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        let (b, _) = primitive::block(OpKey(2), 0.1, 0.1, h + 0.02, &Rigid::IDENTITY).unwrap();
        let (other, _) = primitive::cone(OpKey(3), r, h, &Rigid::IDENTITY).unwrap();
        for turn in [0.0, PI / 12.0] {
            let g = Rigid::rotation(UnitVector3::Z, turn);
            let down = at(0.0, 0.0, -0.01);
            let near = g.then_after(&down);
            let far = g
                .then_after(&Rigid::rotation(UnitVector3::Z, PI))
                .then_after(&down);
            // Two opposite quarters away: the rest meet along the axis.
            refused(
                &format!("{ratio}: opposite quarters"),
                BooleanOp::Subtract,
                &cone,
                &[(&b, near), (&b, far)],
            );
            // A box standing on the tip by an edge.
            refused(
                &format!("{ratio}: a tip on an edge"),
                BooleanOp::Unite,
                &cone,
                &[(
                    &b,
                    at(0.0, 0.0, h)
                        .then_after(&g)
                        .then_after(&at(-0.05, 0.0, 0.0)),
                )],
            );
        }
        refused(
            &format!("{ratio}: a tip on a corner"),
            BooleanOp::Unite,
            &cone,
            &[(&b, at(0.0, 0.0, h))],
        );
        let over = at(0.0, 0.0, 2.0 * h).then_after(&Rigid::rotation(UnitVector3::X, PI));
        refused(
            &format!("{ratio}: tip to tip"),
            BooleanOp::Unite,
            &cone,
            &[(&other, over)],
        );
    }
}

/// A box so small that its cut at a cone's tip is within the touch rule's
/// reach may be refused, but where it was, it is never lost unseen: a
/// ruling leaving the box is dropped only where the cone is wider than
/// that reach before the box ends (#2337).
#[test]
fn a_pocket_too_small_to_tell_at_a_cones_tip_is_not_lost() {
    let r = 0.01;
    for (h, w) in [
        (0.0005, 1e-6),
        (0.003, 1e-7),
        (0.003, 3e-7),
        (0.003, 1e-6),
        (0.01, 1e-6),
        (0.1, 3e-7),
        (1.0, 3e-6),
    ] {
        let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        // One edge on the axis, its floor under the tip.
        let place = at(0.0, 0.0, h - 0.9 * w);
        let (b, _) = primitive::block(OpKey(2), w, w, 1.9 * w, &Rigid::IDENTITY).unwrap();
        let tool = Tool {
            key: ToolKey(1),
            body: &b,
            place,
        };
        if let Ok((cut, _)) = boolean(OpKey(9), BooleanOp::Subtract, &cone, &[tool]) {
            assert_eq!(check(&cut), []);
            assert!(cut.faces().count() > 2, "{h} high, {w} wide: lost");
        }
    }
}

/// A piece in one tool is settled whatever it is to another (#2355): a
/// wide cone lying over a flat one takes the piece at its tip, which a
/// thin cylinder standing 30 nm over the tip was held to cut badly.
/// Refused until the piece's place in the wide cone was asked.
#[test]
fn a_piece_at_a_cones_tip_in_one_tool_is_not_asked_of_another() {
    let h = 0.0004202676547932715;
    let c = primitive::cone(OpKey(1), 0.002702763441603101, h, &at(0.0, 0.0, -h))
        .unwrap()
        .0;
    let wide = primitive::cone(
        OpKey(2),
        0.026285109227235315,
        0.000632327550374174,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let thin = primitive::cylinder(
        OpKey(3),
        0.00043891563982768845,
        0.00022056360028382634,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let over = Frame::new(
        Point3::new(
            -1.369473996664659e-5,
            0.0004972044503410099,
            -0.0003251993869046364,
        ),
        Vector3::new(0.0, -0.8368892952587969, 0.5473721836933572),
        Vector3::new(0.0, -0.5473721836933572, -0.8368892952587969),
    )
    .unwrap();
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &wide,
            place: Rigid::from_frame(&over),
        },
        Tool {
            key: ToolKey(2),
            body: &thin,
            place: at(0.0, -5.370818534995981e-7, 2.9586939876443714e-8),
        },
    ];
    let run = |op, tools: &[Tool]| {
        let b = boolean(OpKey(9), op, &c, tools).unwrap().0;
        assert_eq!(check(&b), [], "{op:?}");
        coarse_volume(&b)
    };
    // The cylinder is all outside the flat cone, so with it or without it
    // the flat cone is cut the same.
    for op in [BooleanOp::Subtract, BooleanOp::Intersect] {
        let (one, both) = (run(op, &tools[..1]), run(op, &tools));
        assert!((one - both).abs() <= 1e-6 * one, "{op:?}: {one} {both}");
    }
    run(BooleanOp::Unite, &tools);
}

/// A long box with an edge on a slim cone's axis cuts it through the tip
/// (#2311, #2354): a quarter of the cone, however long the edge, and a mesh
/// at a display's quality in no more triangles than its size asks (it took
/// up to two million). The search placed the tip lower the longer the edge,
/// 30 nm a metre, so some of these were refused, and an edge metres long
/// left nothing in both. The same box a hair farther out, the tip outside
/// it, builds too. One of the six in a debug build, where they take minutes.
#[test]
fn a_slim_cone_cut_through_its_tip_by_a_long_edge_is_built_and_meshes() {
    let poses = [
        (0.0025, 0.1, 2.0, 315.0_f64),
        (0.0041, 0.2202, 1.0, 60.7),
        (0.0064, 0.3045, 1.0, 180.7),
        (0.0064, 0.3045, 0.51, 90.7),
        (0.002, 0.05, 2.0, 300.0),
        (0.0041, 0.2202, 5.0, 45.0),
    ];
    let some = if cfg!(debug_assertions) {
        1
    } else {
        poses.len()
    };
    for &(r, h, half, turn) in &poses[..some] {
        let cone = primitive::cone(OpKey(1), r, h, &at(0.0, 0.0, -h))
            .unwrap()
            .0;
        let block = primitive::block(OpKey(2), 0.5, 0.5, 2.0 * half, &Rigid::IDENTITY)
            .unwrap()
            .0;
        for (op, share) in [(BooleanOp::Subtract, 0.75), (BooleanOp::Intersect, 0.25)] {
            for off in [0.0, 1e-6] {
                let place = Rigid::rotation(UnitVector3::Z, turn.to_radians())
                    .then_after(&at(off, off, -half));
                let tool = Tool {
                    key: ToolKey(1),
                    body: &block,
                    place,
                };
                let what = format!("r {r} h {h} half {half} turn {turn} {op:?} off {off:e}");
                let (b, _) =
                    boolean(OpKey(9), op, &cone, &[tool]).unwrap_or_else(|e| panic!("{what}: {e}"));
                let got = coarse_volume(&b) / (PI * r * r * h / 3.0);
                // `off` moves less than its share of the radius across.
                let near = 1e-6 + 2.0 * off / r;
                assert!((got - share).abs() < near, "{what}: {got}");
                let size = b
                    .faces()
                    .map(|f| ryukei::intersect::face_box(&b, f))
                    .reduce(|x, y| x.union(&y))
                    .unwrap();
                let chord = (size.max() - size.min()).length() * 5e-4;
                let m = tessellate(&b, &MeshParams::new(chord, PI / 12.0)).unwrap();
                assert_eq!(m.faults, [], "{what}");
                assert!(m.triangles.len() < 50_000, "{what}: {}", m.triangles.len());
            }
        }
    }
}

/// A box's corner edge leaning from a cone's tip into the cone: what is in
/// both keeps the tip as a vertex of its own, and the cut's corner a
/// fraction of a micron below it. The corner's tolerance reaches round so
/// slim a cone, but it isn't the tip, and moving it there left the face
/// with no mesh: the cut was refused, where v0.13.5 built it. Rulings that
/// reach the corner on opposite sides of the cone asked for samples ever
/// nearer to it, inside its tolerance, and were refused after seconds (#2397).
#[test]
fn a_cone_cut_just_below_the_tip_it_keeps_builds() {
    let poses = [
        (0.0125, 0.5, 2.0, 1, -0.9),
        (0.0025, 0.1, 5.0, 2, -0.9),
        (0.0041, 0.2202, 5.0, 4, -0.9),
        (0.0064, 0.3045, 2.0, 8, -0.9),
        (0.0125, 0.5, 2.0, 5, -0.9),
        (0.0125, 0.5, 5.0, 7, -0.9),
        (0.0064, 0.3045, 5.0, 17, 0.0),
        (0.0064, 0.3045, 5.0, 21, 0.0),
        (0.0025, 0.1, 2.0, 8, -0.9),
        (0.0041, 0.2202, 5.0, 8, -0.9),
        (0.0025, 0.1, 5.0, 38, -0.9),
        (0.0125, 0.5, 2.0, 41, -0.9),
        (0.0064, 0.3045, 1.0, 43, -0.9),
        (0.0025, 0.1, 2.0, 44, -0.9),
        (0.0025, 0.1, 1.0, 47, -0.9),
        (0.0125, 0.5, 5.0, 47, -0.9),
    ];
    let some = if cfg!(debug_assertions) {
        7
    } else {
        poses.len()
    };
    for &(r, h, half, turn, lean) in &poses[..some] {
        let cone = primitive::cone(OpKey(1), r, h, &at(0.0, 0.0, -h))
            .unwrap()
            .0;
        let w = 4.0 * (r + h);
        let block = primitive::block(OpKey(2), w, w, 2.0 * half, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let place = Rigid::rotation(UnitVector3::Z, f64::from(turn) * PI / 24.0)
            .then_after(&Rigid::rotation(
                UnitVector3::X,
                lean * ryukei::math::atan2(r, h),
            ))
            .then_after(&at(0.0, 0.0, -half));
        let tool = Tool {
            key: ToolKey(1),
            body: &block,
            place,
        };
        let what = format!("r {r} h {h} half {half} turn {turn} lean {lean}");
        let (b, _) = boolean(OpKey(3), BooleanOp::Intersect, &cone, &[tool])
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(check(&b), [], "{what}");
        let m = tessellate(&b, &MeshParams::new(h * 5e-4, PI / 12.0)).unwrap();
        assert_eq!(m.faults, [], "{what}");
        check_mesh(&b, &m).unwrap();
        // The same share of the cone whichever way the box is turned, by
        // slices integrated apart from the kernel.
        let whole = PI * r * r * h / 3.0;
        let share = if lean == 0.0 { 0.25 } else { 0.49065 };
        let got = coarse_volume(&b) / whole;
        assert!((got - share).abs() < 1e-5, "{what}: {got}");
        // A mesh inscribed in the cone at 15 degrees falls short by 0.5%.
        let mut drawn = 0.0;
        for t in &m.triangles {
            let [p, q, s] =
                t.map(|c| m.positions[m.corners[c as usize].position as usize] - Point3::ORIGIN);
            drawn += p.dot(q.cross(s)) / 6.0;
        }
        assert!(
            (drawn / whole / share - 1.0).abs() < 0.01,
            "{what}: {drawn}"
        );
    }
}

/// Small boxes at a cone's tip, whose cuts are within the touch rule's
/// reach (#2355): each boolean is right or refused. `intersect` gave the
/// whole box and `unite` the bare cone, or `subtract` the whole cone and
/// `intersect` nothing, all as successes. Right is told without the
/// kernel: the box's points deepest in the cone and farthest out of it,
/// by the cone's own formula, are where each result says. The cones ten
/// times as tall as their radius and more in release builds only: their
/// cuts take seconds in a debug build.
#[test]
fn a_small_box_at_a_cones_tip_is_never_wholly_in_or_lost() {
    let axes = [UnitVector3::X, UnitVector3::Y];
    let mut built = 0;
    // The cone's radius and its height over that, the box, how far its
    // floor is under the tip, its turn about the cone's axis in degrees,
    // its lean over the half angle and about which axis, and its offsets.
    for (r, ratio, size, under, turn, (lean, axis), (off, slide)) in [
        // Refused now.
        (
            0.0137,
            31.0,
            [0.093, 2.5e-5, 0.056],
            0.028,
            270.0,
            (1.0, 1),
            (0.0, 0.0),
        ),
        (
            0.007,
            0.7,
            [0.065, 1.4e-4, 5e-3],
            3.8e-3,
            90.0,
            (0.0, 0),
            (2.3e-8, 0.0),
        ),
        (
            0.082,
            0.35,
            [1.6e-3, 4e-5, 4.8e-3],
            1e-3,
            318.0,
            (1.0, 1),
            (0.0, 0.0),
        ),
        (
            0.02,
            0.2,
            [1.3e-4, 9e-4, 0.054],
            0.044,
            180.0,
            (-0.7, 1),
            (2.9e-8, 0.0),
        ),
        (
            0.05,
            0.6,
            [2.6e-4, 1.4e-4, 2.7e-5],
            5e-8,
            180.0,
            (1.0, 0),
            (0.0, -1.3e-4),
        ),
        (
            0.077,
            0.2,
            [1e-5, 0.26, 0.23],
            0.15,
            90.0,
            (0.0, 0),
            (0.0, -0.07),
        ),
        (
            0.0024,
            0.12,
            [1.2e-4, 1.3e-5, 3.3e-5],
            2.2e-5,
            90.0,
            (1.0, 1),
            (1.3e-8, -1.2e-5),
        ),
        (
            0.003,
            20.0,
            [0.16, 0.061, 0.028],
            4.5e-3,
            77.0,
            (0.0, 0),
            (1.5e-8, 0.0),
        ),
        (
            0.0077,
            40.0,
            [1.2e-4, 0.11, 2.2e-5],
            2.3e-5,
            0.0,
            (1.0, 1),
            (0.0, 0.0),
        ),
        // Built right, and still built.
        (
            0.007,
            0.7,
            [0.065, 1.4e-4, 5e-3],
            3.8e-3,
            90.0,
            (0.0, 0),
            (0.0, 0.0),
        ),
        (
            0.0024,
            0.12,
            [1.2e-4, 1.3e-5, 3.3e-5],
            2.2e-5,
            90.0,
            (1.0, 0),
            (1.3e-8, -1.2e-5),
        ),
        (
            0.087,
            0.2,
            [8e-4, 1.1e-5, 0.017],
            7.4e-3,
            240.0,
            (1.0, 0),
            (2.4e-5, -9e-6),
        ),
        (
            0.087,
            0.2,
            [8e-4, 1.1e-5, 0.017],
            7.4e-3,
            240.0,
            (1.0, 1),
            (2.4e-5, -9e-6),
        ),
        (
            0.0012,
            0.9,
            [3e-3, 3.3e-5, 0.01],
            3.6e-3,
            90.0,
            (0.7, 0),
            (1.2e-8, 0.0),
        ),
    ] {
        if cfg!(debug_assertions) && ratio >= 10.0 {
            continue;
        }
        let h = r * ratio;
        let half = ryukei::math::atan2(1.0, ratio);
        // The tip at the origin, the cone under it.
        let (cone, _) = primitive::cone(OpKey(1), r, h, &at(0.0, 0.0, -h)).unwrap();
        let (b, _) =
            primitive::block(OpKey(2), size[0], size[1], size[2], &Rigid::IDENTITY).unwrap();
        let place = at(off, 0.0, 0.0)
            .then_after(&Rigid::rotation(UnitVector3::Z, turn * PI / 180.0))
            .then_after(&Rigid::rotation(axes[axis], lean * half))
            .then_after(&at(0.0, slide, -under));
        // How deep a point is in the cone, negative outside.
        let (sin, cos) = ryukei::math::sin_cos(half);
        let depth = |p: Point3| (-p.z * sin - ryukei::math::hypot(p.x, p.y) * cos).min(p.z + h);
        let n = 40;
        let grid = |i: usize, l: f64| (i as f64 + 0.5) / n as f64 * l;
        let points = (0..n * n * n).map(|i| {
            place.apply_point(Point3::new(
                grid(i % n, size[0]),
                grid(i / n % n, size[1]),
                grid(i / n / n, size[2]),
            ))
        });
        let mut ends: Vec<Point3> = Vec::new();
        for sign in [1.0, -1.0] {
            let far = points
                .clone()
                .max_by(|a, b| (sign * depth(*a)).total_cmp(&(sign * depth(*b))))
                .unwrap();
            // Nearer than this, either answer is right by tolerance.
            if sign * depth(far) > 1e-6 {
                ends.push(far);
            }
        }
        assert!(!ends.is_empty());
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            let tool = Tool {
                key: ToolKey(1),
                body: &b,
                place,
            };
            let Ok((body, _)) = boolean(OpKey(9), op, &cone, &[tool]) else {
                continue;
            };
            built += 1;
            for &p in &ends {
                let want = match op {
                    BooleanOp::Subtract => false,
                    BooleanOp::Intersect => depth(p) > 0.0,
                    BooleanOp::Unite => true,
                };
                let got = body.faces().next().is_some()
                    && point_in_body(&body, p).unwrap() == Inclusion::Inside;
                assert_eq!(got, want, "{op:?} of {size:?} at {r} x {h}, {:e}", depth(p));
            }
        }
    }
    assert!(built >= 15, "{built} built");
}

/// A ball and a rod or cone of its radius, end disc through its centre:
/// the rim is a great circle through both the ball's poles, where no edge
/// cuts it, and stays whole.
#[test]
fn a_rim_through_both_of_a_balls_poles_is_kept() {
    let r = 0.01;
    let (ball, _) = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap();
    let half = 2.0 * PI * r * r * r / 3.0;
    for rim in [0.0, PI / 4.0, PI / 2.0] {
        for spin in [0.0, 0.3, PI / 2.0] {
            let ((sr, cr), (ss, cs)) = (ryukei::math::sin_cos(rim), ryukei::math::sin_cos(spin));
            let axis = Vector3::new(cs, ss, 0.0);
            // Where the rim's vertex is, from a pole to the equator.
            let x = Vector3::new(-ss * sr, cs * sr, cr);
            let place = Rigid::from_frame(&Frame::new(Point3::ORIGIN, axis, x).unwrap());
            let (rod, _) = primitive::cylinder(OpKey(2), r, 0.03, &Rigid::IDENTITY).unwrap();
            near(
                volume(&run(BooleanOp::Subtract, &ball, &[(&rod, place)])),
                half,
            );
            near(
                volume(&run(BooleanOp::Intersect, &ball, &[(&rod, place)])),
                half,
            );
            let (cone, _) = primitive::cone(OpKey(3), r, 0.03, &Rigid::IDENTITY).unwrap();
            for op in [BooleanOp::Intersect, BooleanOp::Unite] {
                assert_eq!(check(&run(op, &ball, &[(&cone, place)])), []);
            }
        }
    }
}

/// #2337: only a refusal is looked at again, so a unite that always built
/// isn't refused for the rule that lets the subtract beside it build; and
/// what the second look gives in a refusal's place always meshes.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_leaning_box_through_a_cones_tip_builds_every_way_or_is_refused() {
    use ryukei::geom::UnitVector3;
    for (r, h) in [(0.001, 0.002), (0.01, 0.02), (0.1, 0.2)] {
        let (cone, _) = primitive::cone(OpKey(1), r, h, &at(0.0, 0.0, -h)).unwrap();
        let (whole, wide) = (PI * r * r * h / 3.0, 4.0 * (r + h));
        let (b, _) = primitive::block(OpKey(2), wide, wide, 0.6, &Rigid::IDENTITY).unwrap();
        for (axis, sign) in [
            (UnitVector3::X, 1.0),
            (UnitVector3::X, -1.0),
            (UnitVector3::Y, 1.0),
            (UnitVector3::Y, -1.0),
        ] {
            let lean = sign * 0.9 * ryukei::math::atan2(r, h);
            let place = Rigid::rotation(axis, lean).then_after(&at(0.0, 0.0, -0.3));
            let go = |op| {
                let tool = Tool {
                    key: ToolKey(1),
                    body: &b,
                    place,
                };
                boolean(OpKey(9), op, &cone, &[tool]).map(|x| x.0)
            };
            let what = format!("cone {r} {h}, {axis:?} {lean}");
            // Built before the rule too, and still.
            let both = go(BooleanOp::Unite).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(check(&both), [], "{what}");
            let common = coarse_volume(&go(BooleanOp::Intersect).unwrap());
            match go(BooleanOp::Subtract) {
                Ok(cut) => {
                    assert_eq!(check(&cut), [], "{what}");
                    let left = coarse_volume(&cut);
                    assert!((left + common - whole).abs() <= 1e-6 * whole, "{what}");
                }
                // Its corner is too far off the tip for the cone to mesh.
                Err(e) => assert!(axis == UnitVector3::X && sign < 0.0, "{what}: {e}"),
            }
        }
    }
}

/// #2343: a box far taller than the cone it cuts, its edge through the
/// tip, along the axis, a hair beside it or leaning: refused as uncertain
/// from a quarter of a metre each side of the tip.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_long_box_edge_through_a_cones_tip_cuts_as_a_short_one() {
    use ryukei::geom::UnitVector3;
    for (r, h) in [
        (0.001, 0.002),
        (0.01, 0.005),
        (0.01, 0.02),
        (0.01, 0.1),
        (0.1, 0.2),
    ] {
        // The tip at the origin.
        let (cone, _) = primitive::cone(OpKey(1), r, h, &at(0.0, 0.0, -h)).unwrap();
        let whole = PI * r * r * h / 3.0;
        let half = ryukei::math::atan2(r, h);
        for (off, lean) in [
            (0.0, 0.0),
            (1e-9, 0.0),
            (1e-7, 0.0),
            (0.0, 1e-6),
            (0.0, 0.3 * half),
            (0.0, 0.8),
        ] {
            let mut short: Option<[f64; 2]> = None;
            // The box holds the cone's whole height at every length.
            for long in [0.3, 1.0, 2.0, 10.0, 249.0] {
                let what = format!("cone {r} {h}, off {off}, leaning {lean}, {long} m each side");
                let wide = 4.0 * (r + h);
                let (b, _) =
                    primitive::block(OpKey(2), wide, wide, 2.0 * long, &at(0.0, 0.0, -long))
                        .unwrap();
                let place = at(off, 0.0, 0.0).then_after(&Rigid::rotation(UnitVector3::X, lean));
                let mut parts = [0.0; 2];
                let mut refused = 0;
                for (part, op) in parts
                    .iter_mut()
                    .zip([BooleanOp::Subtract, BooleanOp::Intersect])
                {
                    let tool = Tool {
                        key: ToolKey(1),
                        body: &b,
                        place,
                    };
                    let cut = match boolean(OpKey(9), op, &cone, &[tool]) {
                        Ok((cut, _)) => cut,
                        // A crossing within the touch rule's reach of the
                        // tip may be refused (#2355), never lost.
                        Err(ryukei::Error::InvalidBoolean(ryukei::BooleanError::Uncertain {
                            ..
                        })) if off == 1e-7 => {
                            refused += 1;
                            continue;
                        }
                        Err(e) => panic!("{what}, {op:?}: {e}"),
                    };
                    assert_eq!(check(&cut), [], "{what}, {op:?}");
                    assert_eq!(check_intersections(&cut), [], "{what}, {op:?}");
                    if cut.faces().next().is_none() {
                        // Only a box leaning past the cone's side, which
                        // touches the tip and shares nothing.
                        assert!(op == BooleanOp::Intersect && lean > half, "{what}, {op:?}");
                        continue;
                    }
                    *part = coarse_volume(&cut);
                }
                if refused > 0 {
                    assert_eq!(refused, 2, "{what}: one refused, the other built");
                    continue;
                }
                assert!(
                    (parts[0] + parts[1] - whole).abs() <= 1e-6 * whole,
                    "{what}: {parts:?} {whole}"
                );
                let first = *short.get_or_insert(parts);
                for (a, b) in parts.into_iter().zip(first) {
                    assert!((a - b).abs() <= 1e-6 * whole, "{what}: {parts:?} {first:?}");
                }
                if lean == 0.0 {
                    let quarter = whole / 4.0;
                    assert!(
                        (parts[1] - quarter).abs() <= 1e-3 * whole,
                        "{what}: {parts:?}"
                    );
                }
            }
        }
    }
}
