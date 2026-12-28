//! Tweaks with `Topology::Change` (ryukei 13.A): faces grow over their
//! neighbours, shrink away and split; every result checks clean, meshes,
//! and holds its closed-form volume; refusals are typed.

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Point3, Rigid, Surface, UnitVector3, Vector3};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::Derive;
use ryukei::name::{Event, FaceRole, Name, OpKey, Role, ToolKey};
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::tweak::{
    Blends, DraftFace, DraftSpec, Hinge, MoveSpec, OffsetFacesSpec, Topology, draft, move_faces,
    offset_faces,
};
use ryukei::{Error, TweakError};

const K: OpKey = OpKey(0x13b0);
const T: OpKey = OpKey(0x13b1);

fn volume(b: &Body, chord: f64) -> f64 {
    assert_eq!(check(b), []);
    assert_eq!(check_intersections(b), []);
    let m = tessellate(b, &MeshParams::new(chord, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn near(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "{got} against {want}"
    );
}

fn face(key: OpKey, r: FaceRole) -> Name {
    Name::derive(key, Role::Face(r), &[])
}

fn block() -> Body {
    primitive::block(K, 1.0, 0.6, 0.4, &Rigid::IDENTITY)
        .unwrap()
        .0
}

/// The −x wall drafted 1.3 rad about the bottom: it meets the +x wall at
/// `1 / tan 1.3` high, so the top goes and the box is a wedge.
#[test]
fn a_wall_drafted_past_its_neighbour_is_a_wedge() {
    let b = block();
    let spec = DraftSpec {
        pull: UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        angle: 1.3,
        hinge: Hinge::Neutral {
            origin: Point3::ORIGIN,
        },
        faces: vec![DraftFace {
            face: face(K, FaceRole::MinusX),
            angle: None,
            flip: false,
        }],
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, j, _) = draft(T, &b, &spec).unwrap();
    let h = 1.0 / ryukei::math::tan(1.3);
    near(volume(&o, 1e-4), 0.6 * 0.5 * h, 1e-6);
    assert!(o.by_name(face(K, FaceRole::PlusZ)).is_none());
    assert!(
        j.events()
            .contains(&Event::Deleted(face(K, FaceRole::PlusZ)))
    );
    assert_eq!(o.faces().count(), 5);
}

/// A plate 1 × 1 × 0.2 with a groove 0.1 wide and 0.1 deep along y from
/// 0.2 to 0.8; both its end walls offset 0.3 into the material run it
/// through: the top splits in two, both y sides gain a notch, the end
/// walls go.
fn grooved() -> Body {
    let (plate, _) = primitive::block(K, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (cut, _) = primitive::block(OpKey(0x13b2), 0.1, 0.6, 0.2, &Rigid::IDENTITY).unwrap();
    boolean(
        OpKey(0x13b3),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &cut,
            place: Rigid::translation(Vector3::new(0.45, 0.2, 0.1)),
        }],
    )
    .unwrap()
    .0
}

#[test]
fn a_groove_run_through_splits_the_top() {
    let b = grooved();
    near(volume(&b, 1e-4), 0.2 - 0.1 * 0.6 * 0.1, 1e-9);
    // The groove's end walls: planes square to y inside the plate.
    let ends: Vec<Name> = b
        .faces()
        .filter(|&f| match b.surface(b.face(f).unwrap().surface).unwrap() {
            Surface::Plane(p) => {
                let y = p.frame().origin().y;
                p.frame().z().get().y.abs() > 0.9 && (y - 0.2).abs() < 1e-12
                    || (y - 0.8).abs() < 1e-12
            }
            _ => false,
        })
        .map(|f| b.face(f).unwrap().name)
        .collect();
    assert_eq!(ends.len(), 2);
    let spec = OffsetFacesSpec {
        faces: ends.iter().map(|&n| (n, -0.3)).collect(),
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, j) = offset_faces(T, &b, &spec).unwrap();
    near(volume(&o, 1e-4), 0.2 - 0.1 * 1.0 * 0.1, 1e-9);
    for n in &ends {
        assert!(o.by_name(*n).is_none());
    }
    let top = face(K, FaceRole::PlusZ);
    assert!(o.by_name(top).is_none());
    // The plate's sides and bottom are only re-trimmed: each keeps its
    // name (#691: the table split each side and the merge named it anew).
    for r in [
        FaceRole::MinusX,
        FaceRole::PlusX,
        FaceRole::MinusY,
        FaceRole::PlusY,
        FaceRole::MinusZ,
    ] {
        assert!(o.by_name(face(K, r)).is_some(), "{r:?}");
    }
    assert!(!j.events().iter().any(|e| matches!(
        e,
        Event::Merged { parents, .. } if parents.iter().any(|p| [FaceRole::MinusX, FaceRole::PlusX, FaceRole::MinusY, FaceRole::PlusY].iter().any(|&r| { let n = face(K, r); *p == n }))
    )));
    assert!(j.events().iter().any(
        |e| matches!(e, Event::Split { parent, children } if *parent == top && children.len() == 2)
    ));
}

/// A square pyramid (two prisms' intersection), one slanted face offset
/// out: its apex splits. The volume is the same intersection with that
/// prism's face moved, built by booleans.
#[test]
fn a_pyramids_apex_splits() {
    let (b, slanted) = pyramid(0.0);
    let spec = OffsetFacesSpec {
        faces: vec![(slanted, 0.02)],
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, _) = offset_faces(T, &b, &spec).unwrap();
    let (want, _) = pyramid(0.02);
    near(volume(&o, 1e-4), volume(&want, 1e-4), 1e-6);
    assert_eq!(o.vertices().count(), 6);
}

/// A pyramid as `tests/tweaks.rs` builds it, with the first prism's
/// slanted face moved `d` along its outward normal, and that face's name
/// (when `d` is 0).
fn pyramid(d: f64) -> (Body, Name) {
    use ryukei::geom::{Curve2, Frame, Line2, Point2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    // The side from (1, 0) to (0.5, 0.5), on u + v = 1, faces (1, 1) / sqrt 2:
    // moved `d` out it is u + v = 1 + sqrt 2 d, meeting the base v = 0 and
    // the other side u = v.
    let s = d / core::f64::consts::SQRT_2;
    let tri = |frame: Frame, base: u128, moved: bool| {
        let m = if moved { s } else { 0.0 };
        let pts = [(0.0, 0.0), (1.0 + 2.0 * m, 0.0), (0.5 + m, 0.5 + m)];
        let segments = (0..3)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % 3]);
                let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
                Segment {
                    key: SegmentKey(base + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect();
        ValidProfile::new(Profile {
            frame,
            loops: vec![Loop {
                key: LoopKey(base),
                segments,
            }],
        })
        .unwrap()
    };
    // Triangles in the yz plane (extruded along x) and the xz plane
    // (extruded along y), as `tests/tweaks.rs` builds them.
    let yz = Frame::new(
        Point3::ORIGIN,
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let xz = Frame::new(
        Point3::ORIGIN,
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let a = extrude(
        OpKey(0xd7),
        &tri(yz, 20, d != 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        0.0,
        1.0,
    )
    .unwrap()
    .0;
    // Moved, the slanted face reaches past y = 1, where the xz prism's cap
    // would cut it off: that prism runs on further.
    let (y0, y1) = if d == 0.0 { (-1.0, 0.0) } else { (-1.5, 0.5) };
    let c = extrude(
        OpKey(0xd8),
        &tri(xz, 30, false),
        Vector3::new(0.0, -1.0, 0.0),
        y0,
        y1,
    )
    .unwrap()
    .0;
    let b = boolean(
        OpKey(0xd9),
        BooleanOp::Intersect,
        &a,
        &[Tool {
            key: ToolKey(2),
            body: &c,
            place: Rigid::IDENTITY,
        }],
    )
    .unwrap()
    .0;
    // The yz prism's slanted face: outward normal up and towards +y.
    let slanted = b
        .faces()
        .find(|&f| {
            let face = b.face(f).unwrap();
            match b.surface(face.surface).unwrap() {
                Surface::Plane(p) => {
                    let n = p.frame().z().get();
                    let n = if face.sense == ryukei::topo::Sense::Forward {
                        n
                    } else {
                        -n
                    };
                    n.y > 0.1 && n.z > 0.1 && n.x.abs() < 1e-9
                }
                _ => false,
            }
        })
        .map(|f| b.face(f).unwrap().name)
        .expect("a slanted face");
    (b, slanted)
}

/// A boss slid half off its plate's edge: its overhang's floor is the
/// plate's top plane facing down (a reversed piece, Task 17), and the
/// body is the plate united with the moved boss.
#[test]
fn a_boss_slid_over_its_plates_edge() {
    let (plate, _) = primitive::block(K, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (boss, _) = primitive::cylinder(OpKey(0x13b4), 0.1, 0.15, &Rigid::IDENTITY).unwrap();
    let (b, _) = boolean(
        OpKey(0x13b5),
        BooleanOp::Unite,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &boss,
            place: Rigid::translation(Vector3::new(0.5, 0.5, 0.2)),
        }],
    )
    .unwrap();
    let boss_faces: Vec<Name> = b
        .faces()
        .filter(|&f| match b.surface(b.face(f).unwrap().surface).unwrap() {
            Surface::Cylinder(_) => true,
            Surface::Plane(p) => (p.frame().origin().z - 0.35).abs() < 1e-12,
            _ => false,
        })
        .map(|f| b.face(f).unwrap().name)
        .collect();
    let spec = MoveSpec {
        faces: boss_faces,
        motion: Rigid::translation(Vector3::new(-0.45, 0.0, 0.0)),
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, _) = move_faces(T, &b, &spec).unwrap();
    // The boss whole, now centred at x = 0.05: 0.05 of it overhangs.
    near(
        volume(&o, 1e-4),
        0.2 + core::f64::consts::PI * 0.01 * 0.15,
        1e-4,
    );
    // The plate's −x side stays whole (the boss meets it along its top
    // edge only), and that edge is cut where the boss's foot crosses it.
    assert!(o.by_name(face(K, FaceRole::MinusX)).is_some());
    assert!(o.edges().count() > b.edges().count());
}

fn refusal<X>(r: Result<X, Error>) -> TweakError {
    match r {
        Err(Error::InvalidTweak(e)) => e,
        Err(e) => panic!("not a tweak's refusal: {e:?}"),
        Ok(_) => panic!("not refused"),
    }
}

/// Every phase 9 tweak that builds builds the same bits under `Change`:
/// the fixed engine runs first and its result stands.
#[test]
fn phase_9s_tweaks_are_the_same_bits_under_change() {
    let b = block();
    let top = face(K, FaceRole::PlusZ);
    let side = face(K, FaceRole::PlusX);
    let up = Rigid::translation(Vector3::new(0.0, 0.0, 0.1));
    let both = |keep: MoveSpec| {
        let change = MoveSpec {
            topology: Topology::Change,
            blends: Default::default(),
            ..keep.clone()
        };
        let (a, ja) = move_faces(T, &b, &keep).unwrap();
        let (c, jc) = move_faces(T, &b, &change).unwrap();
        assert_eq!(
            ryukei::codec::encode_body(&a),
            ryukei::codec::encode_body(&c)
        );
        assert_eq!(ja, jc);
    };
    both(MoveSpec {
        faces: vec![top],
        motion: up,
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    });
    let keep = OffsetFacesSpec {
        faces: vec![(top, 0.05), (side, -0.1)],
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let (a, ja) = offset_faces(T, &b, &keep).unwrap();
    let (c, jc) = offset_faces(
        T,
        &b,
        &OffsetFacesSpec {
            topology: Topology::Change,
            blends: Default::default(),
            ..keep
        },
    )
    .unwrap();
    assert_eq!(
        ryukei::codec::encode_body(&a),
        ryukei::codec::encode_body(&c)
    );
    assert_eq!(ja, jc);
}

/// A refusal no change of topology answers stays the fixed engine's.
#[test]
fn a_broken_tangency_is_still_refused_under_change() {
    // `tests/tweaks.rs`' fillet case: a block with its top's +x edge
    // filleted, its top raised alone.
    let b = block();
    let mut f = [face(K, FaceRole::PlusZ), face(K, FaceRole::PlusX)];
    f.sort();
    let edge = Name::derive(K, Role::Edge, &f);
    let b = ryukei::blend::blend(
        OpKey(0x13b6),
        &b,
        &[ryukei::blend::EdgeBlend {
            edge,
            kind: ryukei::blend::BlendKind::Fillet { radius: 0.1 },
        }],
    )
    .unwrap()
    .0;
    let keep = MoveSpec {
        faces: vec![face(K, FaceRole::PlusZ)],
        motion: Rigid::translation(Vector3::new(0.0, 0.0, 0.05)),
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let kept = refusal(move_faces(T, &b, &keep));
    assert!(
        matches!(kept, TweakError::TangencyBroken { .. }),
        "{kept:?}"
    );
    let change = MoveSpec {
        topology: Topology::Change,
        blends: Default::default(),
        ..keep
    };
    assert_eq!(refusal(move_faces(T, &b, &change)), kept);
}

#[test]
fn one_thread_and_eight_alike() {
    let b = grooved();
    let ends: Vec<Name> = b
        .faces()
        .filter(|&f| match b.surface(b.face(f).unwrap().surface).unwrap() {
            Surface::Plane(p) => {
                let y = p.frame().origin().y;
                p.frame().z().get().y.abs() > 0.9
                    && ((y - 0.2).abs() < 1e-12 || (y - 0.8).abs() < 1e-12)
            }
            _ => false,
        })
        .map(|f| b.face(f).unwrap().name)
        .collect();
    let spec = OffsetFacesSpec {
        faces: ends.iter().map(|&n| (n, -0.3)).collect(),
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let run = |threads| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let (o, j) = offset_faces(T, &b, &spec).unwrap();
            (ryukei::codec::encode_body(&o), j)
        })
    };
    assert_eq!(run(1), run(8));
}

/// The `feature` fuzz target's box (20 × 10 × 5 mm, a 2 mm pocket in its
/// top), its top or bottom offset 30 mm into it, past the opposite face:
/// the solid between them would collapse, so the re-trim refuses
/// `FaceCollapses`, in debug builds too (#704: `repair::resolve` panicked
/// `NotOutward` on these two, faces `37b23efd` and `87f1d1ef`).
#[test]
fn an_offset_past_the_opposite_side_collapses() {
    let (b, _) = primitive::block(K, 0.02, 0.01, 0.005, &Rigid::IDENTITY).unwrap();
    let (pocket, _) =
        primitive::block(OpKey(0x704), 0.002, 0.002, 0.002, &Rigid::IDENTITY).unwrap();
    let (b, _) = boolean(
        OpKey(0x705),
        BooleanOp::Subtract,
        &b,
        &[Tool {
            key: ToolKey(1),
            body: &pocket,
            place: Rigid::translation(Vector3::new(0.009, 0.004, 0.004)),
        }],
    )
    .unwrap();
    for side in [FaceRole::MinusZ, FaceRole::PlusZ] {
        let spec = OffsetFacesSpec {
            faces: vec![(face(K, side), -0.03)],
            tangent: false,
            topology: Topology::Change,
            blends: Blends::Rebuild,
        };
        let r = offset_faces(T, &b, &spec);
        assert!(
            matches!(
                r,
                Err(Error::InvalidTweak(TweakError::FaceCollapses { face: f })) if f == face(K, side)
            ),
            "{side:?}: {:?}",
            r.map(|_| ())
        );
    }
}

/// ryukei 19.A's twin: the testkit's rod, pinned (`ROD_DUMP_HASH`): six
/// faces, a cylinder, a torus, a cylinder, two caps and the rim's torus.
#[test]
fn the_bent_rod_is_pinned() {
    use ryukei_testkit::held_seams::{ROD_DUMP_HASH, bent_rod, fnv};
    let rod = bent_rod();
    assert_eq!(rod.counts().faces, 6);
    assert_eq!(ryukei::check::check(&rod), []);
    let h = fnv(rod.dump_unnamed().as_bytes());
    assert_eq!(h, ROD_DUMP_HASH, "rod: {h:#018x}");
}

/// ryukei 19.A's twin (design 642): the bent rod's rim deleted through
/// the public `delete_blends`. Its straight run is carried past the bend,
/// where it crosses the bend's torus; stopped at their seam it is met
/// along it, and the rod ends square: every check clean, one face fewer,
/// the volume Pappus gives for a bar of radius 0.3 along 4 + π/2.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_bent_rods_rim_is_deleted() {
    use core::f64::consts::{FRAC_PI_2, PI};
    use ryukei::check::{check, check_intersections};
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei::name::OpKey;
    use ryukei::tweak::delete_blends;
    use ryukei_testkit::held_seams::{RADIUS, bent_rod, spec};
    let rod = bent_rod();
    let (o, _) = delete_blends(OpKey(0x19a3), &rod, &spec()).unwrap();
    assert_eq!(check(&o), []);
    assert_eq!(check_intersections(&o), []);
    assert_eq!(o.counts().faces, rod.counts().faces - 1);
    let m = tessellate(&o, &MeshParams::new(2e-4, 0.3)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    let (v, _) = ryukei_testkit::mesh::volume_and_area(&m);
    let want = PI * RADIUS * RADIUS * (4.0 + FRAC_PI_2);
    assert!((v - want).abs() <= 2e-3 * want, "{v} {want}");
}

/// ryukei 20.B's twin (design 669): the bar drilled from both ends, both
/// floors filleted, a channel from floor to floor. Ten faces drilled: the
/// bar's six, each hole's wall and floor; twelve with the two fillets;
/// thirteen with the channel's wall, which cuts both fillets.
#[test]
fn the_twin_is_drilled_and_filleted() {
    use ryukei_testkit::near_boxes::{deleted, drilled, drilled_bare, filleted};
    assert_eq!(drilled_bare().counts().faces, 10);
    assert_eq!(filleted().counts().faces, 12);
    let d = drilled();
    assert_eq!(d.counts().faces, 13);
    assert_eq!(check(&d), []);
    assert_eq!(deleted(&d).len(), 3);
}

/// The twin's carried pair (#652, #658): the fillets and the channel are
/// one set, so rung 0's box grows by about the bar's length; over it the
/// two walls touch at the bar's middle with no edge between them, and the
/// first build refuses `Uncertain`. Over their near boxes (each wall
/// touches only its own fillet) they never meet: the narrowed build
/// builds, and the result checks clean.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_twins_carried_pair_is_never_met() {
    use ryukei_testkit::near_boxes::{drilled, spec};
    let d = drilled();
    let r = ryukei::tweak::delete_faces(OpKey(0x20b5), &d, &spec(&d));
    let (o, _) = r.unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(check(&o), []);
    assert_eq!(check_intersections(&o), []);
    assert_eq!(o.counts().faces, 10);
}
/// ryukei 21.A's twin (design 683): the block with its +x top edge
/// rounded (seven faces) and the blind slot (five more).
#[test]
fn the_pinned_twin_is_rounded_and_slotted() {
    use ryukei_testkit::pinned_faces::{far_end, rounded, slotted};
    assert_eq!(rounded().counts().faces, 7);
    let s = slotted();
    assert_eq!(s.counts().faces, 12);
    assert_eq!(check(&s), []);
    let _ = far_end(&s);
}

/// The twin's untouched pair (#652): the slot's far end deleted, the slot
/// runs out through the round and the +x side, which no rung's region
/// holds until the ladder's rings bring them in, touching no change.
/// Pinned, they are cut and never met: the delete builds, checks clean,
/// and has the volume of the run-out slot. Twelve faces: the round splits
/// in two and the end is gone.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_pinned_twins_slot_runs_out() {
    use ryukei_testkit::pinned_faces::{run_out_volume, slotted, spec};
    let s = slotted();
    let r = ryukei::tweak::delete_faces(OpKey(0x21a5), &s, &spec(&s));
    let (o, _) = r.unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(check(&o), []);
    assert_eq!(check_intersections(&o), []);
    assert_eq!(o.counts().faces, 12);
    let m = tessellate(&o, &MeshParams::new(2e-5, 0.3)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    let (v, _) = ryukei_testkit::mesh::volume_and_area(&m);
    let want = run_out_volume();
    assert!((v - want).abs() <= 2e-3 * want, "{v} {want}");
}

/// #1824 (ryukei 36.D): every recipe a delete makes names the caller's
/// key, never the neutral one its re-trim ran under: `pinned_faces`' slot
/// end (six made pieces), `near_boxes`' channel and `held_seams`' rim.
/// Kept names carry their input's recipes (#2085), which name the input's
/// own keys, so only names the input lacks are read.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_deletes_recipes_name_the_callers_key() {
    let recipes = |b: &Body, input: &Body| -> Vec<String> {
        live_names(b)
            .into_iter()
            .filter(|&n| input.by_name(n).is_none())
            .filter_map(|n| b.recipe(n).map(String::from))
            .collect()
    };
    let mut seen = 0;
    let s = ryukei_testkit::pinned_faces::slotted();
    let d = ryukei_testkit::near_boxes::drilled();
    let rod = ryukei_testkit::held_seams::bent_rod();
    for (key, input, run) in delete_runs(&s, &d, &rod) {
        let (o, _) = run.unwrap_or_else(|e| panic!("{key:x}: {e:?}"));
        let mark = format!("#{key:x}(");
        for r in recipes(&o, input) {
            assert!(r.contains(&mark), "{key:x}: {r}");
            seen += 1;
        }
    }
    assert!(seen > 0);
}

/// Every live face, edge and vertex name of `b`.
fn live_names(b: &Body) -> Vec<ryukei::name::Name> {
    b.faces()
        .map(|f| b.face(f).unwrap().name)
        .chain(b.edges().map(|e| b.edge(e).unwrap().name))
        .chain(b.vertices().map(|v| b.vertex(v).unwrap().name))
        .collect()
}

/// The public deletes on `pinned_faces`' slot, `near_boxes`' drilled
/// block and `held_seams`' bent rod: each run's key, its input and its
/// result.
#[allow(clippy::type_complexity)]
fn delete_runs<'a>(
    s: &'a Body,
    d: &'a Body,
    rod: &'a Body,
) -> [(
    u128,
    &'a Body,
    Result<(Body, ryukei::name::Journal), ryukei::Error>,
); 3] {
    [
        (
            0x21a5,
            s,
            ryukei::tweak::delete_faces(OpKey(0x21a5), s, &ryukei_testkit::pinned_faces::spec(s)),
        ),
        (
            0x20b5,
            d,
            ryukei::tweak::delete_faces(OpKey(0x20b5), d, &ryukei_testkit::near_boxes::spec(d)),
        ),
        (
            0x19a0,
            rod,
            ryukei::tweak::delete_blends(OpKey(0x19a0), rod, &ryukei_testkit::held_seams::spec()),
        ),
    ]
}

/// #2085 (ryukei 38.A): a delete keeps its input's recipe for every name
/// it keeps, as booleans and blends do, on `pinned_faces`' slot end,
/// `near_boxes`' channel and `held_seams`' rim. `near_boxes`' recipes are
/// all its channel's, which the delete removes, so it has none to keep.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn deletes_keep_their_inputs_recipes() {
    let s = ryukei_testkit::pinned_faces::slotted();
    let d = ryukei_testkit::near_boxes::drilled();
    let rod = ryukei_testkit::held_seams::bent_rod();
    let mut kept = 0;
    for (key, input, run) in delete_runs(&s, &d, &rod) {
        let (o, _) = run.unwrap_or_else(|e| panic!("{key:x}: {e:?}"));
        for n in live_names(&o) {
            if input.by_name(n).is_none() {
                continue;
            }
            if let Some(want) = input.recipe(n) {
                assert_eq!(o.recipe(n), Some(want), "{key:x}: {n} lost its recipe");
                kept += 1;
            }
        }
    }
    assert!(kept > 0, "no kept name with a recipe");
}

/// ryukei 22.A's twin (design 724): `pinned_faces`' block with its slot
/// open through the -x side and ending farther before the round; eleven
/// faces (the slot's start end is gone, the top is one U).
#[test]
fn the_near_room_twin_is_rounded_and_slotted() {
    use ryukei_testkit::near_room::{far_end, slotted};
    let s = slotted();
    assert_eq!(s.counts().faces, 11);
    assert_eq!(check(&s), []);
    let _ = far_end(&s);
}

/// The twin's clipped face (#658): the slot's far end deleted. In rung 3's
/// narrowed build the near boxes round the end stop short of the round,
/// and the walk is clipped at the top (main refuses). Given room, the
/// top, the walls and then the floor reach the pinned round and side: the
/// delete builds one shell, checks clean, and has the volume of the
/// run-out slot. Twelve faces: the round and the +x side are notched, the
/// top split in two, the end gone.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_near_room_twins_slot_runs_out() {
    use ryukei_testkit::near_room::{run_out_volume, slotted, spec};
    let s = slotted();
    let r = ryukei::tweak::delete_faces(OpKey(0x22a5), &s, &spec(&s));
    let (o, _) = r.unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(check(&o), []);
    assert_eq!(check_intersections(&o), []);
    assert_eq!(o.counts().faces, 12);
    assert_eq!(o.counts().shells, s.counts().shells);
    let m = tessellate(&o, &MeshParams::new(2e-5, 0.3)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    let (v, _) = ryukei_testkit::mesh::volume_and_area(&m);
    let want = run_out_volume();
    assert!((v - want).abs() <= 2e-3 * want, "{v} {want}");
}

/// ryukei 22.C's twin (design 724): a block whose three edges at one
/// corner are filleted and meet in a ball; ten faces.
#[test]
fn the_slit_seeds_twin_is_a_rounded_corner() {
    use ryukei_testkit::slit_seeds::{ball, fillet, rounded};
    let b = rounded();
    assert_eq!(b.counts().faces, 10);
    assert_eq!(check(&b), []);
    assert_eq!(check_intersections(&b), []);
    let fillets = [fillet(&b, 0), fillet(&b, 1), fillet(&b, 2)];
    assert!(fillets[0] != fillets[1] && fillets[1] != fillets[2] && fillets[0] != fillets[2]);
    assert!(!fillets.contains(&ball(&b)));
}

/// The twin's slit ball (#652, #941; design 724, plan 22.C): two of the
/// corner's fillets deleted. The ball's one piece is its working sphere,
/// slit by its held seam with the kept fillet, which the fillet's piece
/// uses a third time; every seed set fails, and the ball's slit seed
/// yields in `attempt_with`'s seed retry (main refuses `HealAmbiguous`
/// at the ball, nothing yielding). The kept fillet runs out to the
/// corner along its whole edge and the ball is deleted: seven faces, one
/// shell, checking clean, with the run-out volume.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn the_slit_seeds_twins_ball_is_deleted() {
    use ryukei_testkit::slit_seeds::{ball, rounded, run_out_volume, spec};
    let b = rounded();
    let gone = b.face(ball(&b)).unwrap().name;
    let r = ryukei::tweak::delete_faces(OpKey(0x22c5), &b, &spec(&b));
    let (o, j) = r.unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(check(&o), []);
    assert_eq!(check_intersections(&o), []);
    assert_eq!(o.counts().faces, 7);
    assert_eq!(o.counts().shells, b.counts().shells);
    assert!(
        j.events().contains(&Event::Deleted(gone)),
        "{:?}",
        j.events()
    );
    let m = tessellate(&o, &MeshParams::new(2e-5, 0.3)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(&o, &m).unwrap();
    let (v, _) = ryukei_testkit::mesh::volume_and_area(&m);
    let want = run_out_volume();
    assert!((v - want).abs() <= 2e-3 * want, "{v} {want}");
}

/// ryukei 23.A's twin (design 919): `pinned_faces`' block with its blind
/// slot ending farther before the round; twelve faces, the slot's start
/// plane apart from its far end.
#[test]
fn the_released_pin_twin_is_rounded_and_slotted() {
    use ryukei_testkit::released_pin::{far_end, slotted, start_end};
    let s = slotted();
    assert_eq!(s.counts().faces, 12);
    assert_eq!(check(&s), []);
    assert_ne!(far_end(&s), start_end(&s));
}

/// The twin's wrong pin (#658, CTC 02 with PMI's shape): the slot's far
/// end deleted. In rung 3's narrowed build the walk fails at the pinned
/// start plane; plan 23.A builds the rung again with the plane released,
/// whose walk fails too (census VIII), so the delete refuses
/// `HealAmbiguous`, one capped build later. Until plan 25.C it named the
/// start plane; under neutral keys the walk's first failing piece is the
/// slot's +y wall's, the neutral order's choice, and the refusal names
/// it. The units are the release's guard: without the released build
/// they are main's, `MAIN_UNITS` (before 25.C). Update both deliberately,
/// as a golden. Run in debug, as CI runs it.
#[test]
fn the_released_pin_twin_asks_its_start_plane_released() {
    use ryukei::work::Work;
    use ryukei_testkit::pinned_faces::{SLOT_WIDTH, WIDTH};
    use ryukei_testkit::released_pin::{slotted, spec};
    /// Spent on main before plan 25.C (the release never asked): census
    /// VIII.
    const MAIN_UNITS: u64 = 70_462;
    /// Spent with the start plane released once (71,126 before plan 25.C).
    const UNITS: u64 = 71_236;
    let s = slotted();
    // The slot's +y wall: the plane face at y = (WIDTH + SLOT_WIDTH) / 2.
    let y = (WIDTH + SLOT_WIDTH) / 2.0;
    let wall = s
        .faces()
        .find(|&f| {
            let bx = ryukei::intersect::face_box(&s, f);
            (bx.min().y - y).abs() < 1e-9 && (bx.max().y - y).abs() < 1e-9
        })
        .map(|f| s.face(f).unwrap().name)
        .expect("the slot's +y wall");
    let w = Work::unlimited();
    let r = ryukei::tweak::delete_faces_with(OpKey(0x23a5), &s, &spec(&s), &w);
    println!("released_pin twin: {r:?}, {} units", w.spent());
    assert!(
        matches!(r, Err(Error::InvalidTweak(TweakError::HealAmbiguous { face })) if face == wall),
        "{r:?}"
    );
    assert_ne!(w.spent(), MAIN_UNITS, "the release wasn't built");
    assert_eq!(w.spent(), UNITS);
}
