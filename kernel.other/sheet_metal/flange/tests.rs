use super::super::{EdgeFlange, FlangePosition, Measure, Relief, SheetOptions, recognize};
use super::plan::{Planned, SHORTEST, plan};
use crate::geom::{Point3, Rigid};
use crate::name::{Name, OpKey};
use crate::topo::Body;
use crate::{FlangeSize, SheetMetalError};
use core::f64::consts::{FRAC_PI_2, PI};

pub(super) const T: f64 = 0.001;
pub(super) const R: f64 = 0.0015;
/// The plate's extent along `x` and `y`.
pub(super) const LX: f64 = 0.04;
pub(super) const LY: f64 = 0.03;

/// A plate `LX × LY × T` from the origin.
pub(super) fn plate() -> Body {
    crate::primitive::block(OpKey(1), LX, LY, T, &Rigid::IDENTITY)
        .unwrap()
        .0
}

/// The name of the edge whose middle is nearest `p`.
pub(super) fn edge_at(b: &Body, p: Point3) -> Name {
    let e = b
        .edges()
        .min_by(|&x, &y| {
            let d = |e| super::super::shape::middle(b, e).distance(p);
            d(x).total_cmp(&d(y))
        })
        .unwrap();
    b.edges[e].name
}

/// The plate's top edge along its `+x` wall.
pub(super) fn east(b: &Body) -> Name {
    edge_at(b, Point3::new(LX, 0.5 * LY, T))
}

/// A square flange 10 mm long, material inside, on `edge`.
pub(super) fn square(edge: Name) -> EdgeFlange {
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

fn planned(b: &Body, specs: &[EdgeFlange]) -> Result<Vec<Planned>, SheetMetalError> {
    let m = recognize(b, &SheetOptions::default()).unwrap();
    plan(b, &m, specs, 1e-7)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12
}

#[test]
fn a_flange_is_planned_in_its_edges_frame() {
    let b = plate();
    let e = east(&b);
    let p = planned(&b, &[square(e)]).unwrap();
    assert_eq!(p.len(), 1);
    let p = &p[0];
    assert_eq!(p.edge, e);
    assert!(close(p.length, LY));
    assert!(close(p.thickness, T));
    // Folding up, out of the +x wall.
    assert!(close(p.normal.get().z, 1.0));
    assert!(close(p.out.get().x, 1.0));
    assert!(close(p.along.get().y.abs(), 1.0));
    assert!(close(p.trim, R + T));
    assert!(close(p.straight, 0.01));
    assert_eq!(p.span, [0.0, p.length]);
    // The wall's top edge at `x` = 0 and `h` = 0.
    let q = p.at(0.5 * LY, 0.0, 0.0);
    assert!(q.distance(Point3::new(LX, 0.5 * LY, T)) < 1e-12);
}

#[test]
fn positions_trim_and_measures_shorten() {
    let b = plate();
    let e = east(&b);
    let theta = PI / 3.0;
    let tan = crate::math::tan(0.5 * theta);
    for (position, trim) in [
        (FlangePosition::MaterialInside, R + T),
        (FlangePosition::MaterialOutside, R),
        (FlangePosition::BendOutside, 0.0),
    ] {
        for (measured, straight) in [
            (Measure::Tangent, 0.01),
            (Measure::OuterMould, 0.01 - (R + T) * tan),
            (Measure::InnerMould, 0.01 - R * tan),
        ] {
            let spec = EdgeFlange {
                angle: theta,
                measured,
                position,
                ..square(e)
            };
            let p = &planned(&b, &[spec]).unwrap()[0];
            assert!(close(p.trim, trim), "{position:?}");
            assert!(close(p.straight, straight), "{measured:?}");
        }
    }
}

#[test]
fn edges_and_sizes_out_of_range_are_refused() {
    let b = plate();
    let e = east(&b);
    let bad = |what| SheetMetalError::BadSize { what, edge: e };
    let cases = [
        (
            EdgeFlange {
                radius: 0.0,
                ..square(e)
            },
            bad(FlangeSize::Radius),
        ),
        (
            EdgeFlange {
                radius: f64::NAN,
                ..square(e)
            },
            bad(FlangeSize::Radius),
        ),
        (
            EdgeFlange {
                angle: 0.0,
                ..square(e)
            },
            bad(FlangeSize::Angle),
        ),
        (
            EdgeFlange {
                angle: 3.2,
                ..square(e)
            },
            bad(FlangeSize::Angle),
        ),
        (
            EdgeFlange {
                length: 0.0,
                ..square(e)
            },
            bad(FlangeSize::Length),
        ),
        (
            EdgeFlange {
                angle: PI,
                measured: Measure::OuterMould,
                ..square(e)
            },
            bad(FlangeSize::Length),
        ),
        (
            EdgeFlange {
                length: 0.002,
                measured: Measure::OuterMould,
                ..square(e)
            },
            bad(FlangeSize::Length),
        ),
        (
            EdgeFlange {
                setbacks: [-0.001, 0.0],
                ..square(e)
            },
            bad(FlangeSize::Setback),
        ),
        (
            EdgeFlange {
                setbacks: [0.02, 0.01],
                ..square(e)
            },
            bad(FlangeSize::Setback),
        ),
        (
            EdgeFlange {
                setbacks: [0.005, 0.0],
                reliefs: [
                    Relief::Rectangular {
                        width: 0.0,
                        depth: 0.001,
                    },
                    Relief::None,
                ],
                ..square(e)
            },
            bad(FlangeSize::Relief),
        ),
        (
            EdgeFlange {
                setbacks: [0.005, 0.0],
                reliefs: [
                    Relief::Obround {
                        width: 0.002,
                        depth: 0.0005,
                    },
                    Relief::None,
                ],
                ..square(e)
            },
            bad(FlangeSize::Relief),
        ),
    ];
    for (spec, want) in cases {
        assert_eq!(planned(&b, &[spec]), Err(want), "{spec:?}");
    }
    let n = Name::from_u128(5);
    assert_eq!(
        planned(&b, &[square(n)]),
        Err(SheetMetalError::NoSuchEdge { name: n })
    );
    assert_eq!(
        planned(&b, &[square(e), square(e)]),
        Err(SheetMetalError::DuplicateFlange { edge: e })
    );
    // A vertical edge of the plate is between two walls.
    let up = edge_at(&b, Point3::new(LX, LY, 0.5 * T));
    assert_eq!(
        planned(&b, &[square(up)]),
        Err(SheetMetalError::NotAFlangeEdge { edge: up })
    );
    // `side` naming the wall.
    let wall = b
        .faces()
        .map(|f| b.faces[f].name)
        .find(|&n| {
            let f = b.faces().find(|&f| b.faces[f].name == n).unwrap();
            super::super::shape::flat(&b, f).is_some_and(|p| p.normal.get().x > 0.5)
        })
        .unwrap();
    assert_eq!(
        planned(
            &b,
            &[EdgeFlange {
                side: Some(wall),
                ..square(e)
            }]
        ),
        Err(SheetMetalError::NotAFlangeEdge { edge: e })
    );
}

#[test]
fn a_setback_cutting_into_the_base_needs_a_relief() {
    let b = plate();
    let e = east(&b);
    let spec = EdgeFlange {
        setbacks: [0.005, 0.0],
        ..square(e)
    };
    let p = &planned(&b, &[spec]).unwrap_err();
    let SheetMetalError::ReliefNeeded { edge, vertex } = p else {
        panic!("{p:?}");
    };
    assert_eq!(*edge, e);
    // The start vertex.
    let v = b
        .vertices()
        .find(|&v| b.vertices[v].name == *vertex)
        .unwrap();
    let ed = b.edges().find(|&x| b.edges[x].name == e).unwrap();
    assert_eq!(v, b.edges[ed].start);
    // A bend outside cuts nothing: no relief needed, and one given isn't cut.
    let out = EdgeFlange {
        position: FlangePosition::BendOutside,
        reliefs: [Relief::Tear { width: 0.001 }; 2],
        ..spec
    };
    let p = &planned(&b, &[out]).unwrap()[0];
    assert_eq!(p.reliefs, [Relief::None; 2]);
    // With one, the start's relief is kept; the end has no setback.
    let ok = EdgeFlange {
        reliefs: [Relief::Rectangular {
            width: 0.001,
            depth: 0.001,
        }; 2],
        ..spec
    };
    let p = &planned(&b, &[ok]).unwrap()[0];
    assert_eq!(
        p.reliefs,
        [
            Relief::Rectangular {
                width: 0.001,
                depth: 0.001
            },
            Relief::None
        ]
    );
    assert!(close(p.span[0], 0.005));
}

#[test]
fn flanges_meeting_at_a_corner_are_refused_and_setbacks_part_them() {
    let b = plate();
    let e = east(&b);
    let n = edge_at(&b, Point3::new(0.5 * LX, LY, T));
    let corner = b
        .vertices()
        .find(|&v| b.vertices[v].point.distance(Point3::new(LX, LY, T)) < 1e-12)
        .map(|v| b.vertices[v].name)
        .unwrap();
    assert_eq!(
        planned(&b, &[square(e), square(n)]),
        Err(SheetMetalError::FlangesMeet { vertex: corner })
    );
    // Each set back from the corner past the other's trim and relief.
    let relief = Relief::Rectangular {
        width: 0.001,
        depth: 0.0005,
    };
    let back = |edge: Name, at_corner: usize| {
        let mut setbacks = [0.0; 2];
        let mut reliefs = [Relief::None; 2];
        setbacks[at_corner] = R + T + 0.0015 + SHORTEST;
        reliefs[at_corner] = relief;
        EdgeFlange {
            setbacks,
            reliefs,
            ..square(edge)
        }
    };
    let end = |edge: Name| {
        let ed = b.edges().find(|&x| b.edges[x].name == edge).unwrap();
        usize::from(
            b.edges[ed].end
                == b.vertices()
                    .find(|&v| b.vertices[v].name == corner)
                    .unwrap(),
        )
    };
    let specs = [back(e, end(e)), back(n, end(n))];
    assert_eq!(planned(&b, &specs).unwrap().len(), 2);
    // Two flanges on opposite edges never meet.
    let west = edge_at(&b, Point3::new(0.0, 0.5 * LY, T));
    assert_eq!(planned(&b, &[square(e), square(west)]).unwrap().len(), 2);
}

/// Whether `b` has a vertex at `p`.
fn has_vertex(b: &Body, p: Point3) -> bool {
    b.vertices()
        .any(|v| b.vertices[v].point.distance(p) < 1e-12)
}

#[test]
fn a_square_flanges_tools_sit_on_its_edge() {
    let b = plate();
    let p = &planned(&b, &[square(east(&b))]).unwrap()[0];
    let (t, r, e, d) = (T, R, 0.01, R + T);
    let bend = super::tools::bend(OpKey(2), p).unwrap();
    assert!(crate::check::check(&bend).is_empty());
    // Its start section on the bend line, through the sheet, at both ends
    // of the edge; its end section square to the plate, its outer side flush
    // with the wall.
    for s in [0.0, LY] {
        for q in [
            p.at(s, d, 0.0),
            p.at(s, d, -t),
            p.at(s, d - r, r),
            p.at(s, 0.0, r),
        ] {
            assert!(has_vertex(&bend, q), "{q:?}");
        }
    }
    let flange = super::tools::flange(OpKey(3), p).unwrap();
    assert!(crate::check::check(&flange).is_empty());
    assert_eq!(flange.vertices().count(), 8);
    for s in [0.0, LY] {
        for q in [p.at(s, d - r, r + e), p.at(s, 0.0, r + e)] {
            assert!(has_vertex(&flange, q), "{q:?}");
        }
    }
    let cut = super::tools::cut(OpKey(4), p).unwrap().unwrap();
    assert!(crate::check::check(&cut).is_empty());
    assert_eq!(cut.vertices().count(), 8);
    for q in [p.at(0.0, -t, t), p.at(LY, d, -2.0 * t)] {
        assert!(has_vertex(&cut, q), "{q:?}");
    }
    // A bend outside cuts nothing.
    let out = EdgeFlange {
        position: FlangePosition::BendOutside,
        ..square(east(&b))
    };
    let p = &planned(&b, &[out]).unwrap()[0];
    assert!(super::tools::cut(OpKey(4), p).unwrap().is_none());
}

#[test]
fn reliefs_are_cut_beside_the_bend() {
    let b = plate();
    let (w, dep, s0, s1) = (0.001, 0.002, 0.005, 0.004);
    let d = R + T;
    for (relief, n) in [
        (
            Relief::Rectangular {
                width: w,
                depth: dep,
            },
            16,
        ),
        (
            Relief::Obround {
                width: w,
                depth: dep,
            },
            16,
        ),
        (Relief::Tear { width: w }, 12),
    ] {
        let spec = EdgeFlange {
            setbacks: [s0, s1],
            reliefs: [relief; 2],
            ..square(east(&b))
        };
        let p = &planned(&b, &[spec]).unwrap()[0];
        let cut = super::tools::cut(OpKey(4), p).unwrap().unwrap();
        assert!(crate::check::check(&cut).is_empty(), "{relief:?}");
        assert_eq!(cut.vertices().count(), n, "{relief:?}");
        let reach = match relief {
            Relief::Rectangular { .. } => d + dep,
            Relief::Obround { .. } => d + dep - 0.5 * w,
            _ => d,
        };
        for q in [
            p.at(s0 - w, reach, T),
            p.at(LY - s1 + w, reach, T),
            p.at(s0, d, -2.0 * T),
            p.at(LY - s1, d, -2.0 * T),
        ] {
            assert!(has_vertex(&cut, q), "{relief:?} {q:?}");
        }
    }
}

#[test]
fn a_flange_at_any_angle_leaves_its_bend_tangentially() {
    let b = plate();
    let theta = PI / 3.0;
    let spec = EdgeFlange {
        angle: theta,
        position: FlangePosition::BendOutside,
        ..square(east(&b))
    };
    let p = &planned(&b, &[spec]).unwrap()[0];
    let (radial, dir) = super::tools::leaving(p);
    assert!(radial.dot(dir).abs() < 1e-15);
    assert!(dir.dot(p.along.get()).abs() < 1e-15);
    // Leaving at `θ` from the wall's outward normal, up.
    assert!((dir.dot(p.out.get()) - crate::math::cos(theta)).abs() < 1e-15);
    assert!(dir.dot(p.normal.get()) > 0.0);
    let flange = super::tools::flange(OpKey(3), p).unwrap();
    let o = p.at(0.0, 0.0, R);
    assert!(has_vertex(&flange, o + radial * R + dir * 0.01));
}

const KEY: OpKey = OpKey(40);

fn flanged(b: &Body, specs: &[EdgeFlange]) -> (Body, crate::name::Journal) {
    super::flange(KEY, b, specs, &SheetOptions::default()).unwrap()
}

#[test]
fn a_flange_adds_a_bend_in_every_position() {
    let b = plate();
    for position in [
        FlangePosition::MaterialInside,
        FlangePosition::MaterialOutside,
        FlangePosition::BendOutside,
    ] {
        let spec = EdgeFlange {
            position,
            ..square(east(&b))
        };
        let (out, journal) = flanged(&b, &[spec]);
        assert!(crate::check::check(&out).is_empty(), "{position:?}");
        let m = recognize(&out, &SheetOptions::default()).unwrap();
        assert_eq!(m.flanges.len(), 2, "{position:?}");
        assert_eq!(m.bends.len(), 1, "{position:?}");
        let bend = &m.bends[0];
        assert!(close(bend.radius, R));
        assert!(close(bend.angle, FRAC_PI_2));
        assert!(close(m.thickness, T));
        // The bend's faces are journalled as made.
        let made: Vec<Name> = journal
            .events()
            .iter()
            .filter_map(|e| match e {
                crate::name::Event::Created(n) => Some(*n),
                _ => None,
            })
            .collect();
        assert!(made.contains(&bend.inner[0]), "{position:?}");
        assert!(made.contains(&bend.outer[0]), "{position:?}");
        // The upright flange's outer side is flush with the old wall (inside),
        // its inner side is (outside), or it stands `r` out (bend outside).
        let x_out = match position {
            FlangePosition::MaterialInside => LX,
            FlangePosition::MaterialOutside => LX + T,
            FlangePosition::BendOutside => LX + R + T,
        };
        let xs = out.vertices().map(|v| out.vertices[v].point.x);
        let max = xs.fold(f64::NEG_INFINITY, f64::max);
        assert!((max - x_out).abs() < 1e-12, "{position:?}: {max}");
    }
}

#[test]
fn flanges_on_bodies_that_arent_sheet_metal_are_refused() {
    let b = crate::primitive::cylinder(OpKey(1), 0.01, 0.002, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let e = b.edges[b.edges().next().unwrap()].name;
    assert!(matches!(
        super::flange(KEY, &b, &[square(e)], &SheetOptions::default()),
        Err(crate::Error::InvalidSheetMetal(_))
    ));
}

/// The plate flanged square on its `+x` edge, material inside: an L
/// whose `+y` top edge runs from its free end to the bend's line.
fn l_bracket() -> Body {
    let b = plate();
    flanged(&b, &[square(east(&b))]).0
}

/// The L's top edge along its `+y` wall.
fn north(b: &Body) -> Name {
    edge_at(b, Point3::new(0.01, LY, T))
}

#[test]
fn an_end_on_a_bends_line_is_a_bend_end() {
    let b = l_bracket();
    let p = &planned(&b, &[square(north(&b))]).unwrap()[0];
    let on: Vec<usize> = (0..2).filter(|&k| p.bend_ends[k].is_some()).collect();
    assert_eq!(on.len(), 1, "{:?}", p.bend_ends);
    let k = on[0];
    let at = if k == 0 {
        p.start
    } else {
        p.at(p.length, 0.0, 0.0)
    };
    assert!((at.x - (LX - (R + T))).abs() < 1e-12, "{at:?}");
    let end = p.bend_ends[k].unwrap();
    assert!(close(end.radius, R));
    assert!(close(end.angle, FRAC_PI_2));
    // Set back from that end, it is no bend end.
    let mut spec = square(north(&b));
    spec.setbacks[k] = 0.005;
    spec.reliefs[k] = Relief::Rectangular {
        width: 0.001,
        depth: 0.001,
    };
    let p = &planned(&b, &[spec]).unwrap()[0];
    assert_eq!(p.bend_ends, [None, None]);
    // On the plate alone, no end lies on a bend.
    let plate = plate();
    let p = &planned(&plate, &[square(east(&plate))]).unwrap()[0];
    assert_eq!(p.bend_ends, [None, None]);
}

#[test]
fn a_relief_reaching_the_bend_its_end_lies_on_is_refused() {
    let b = l_bracket();
    let e = north(&b);
    let k = {
        let p = &planned(&b, &[square(e)]).unwrap()[0];
        (0..2).find(|&k| p.bend_ends[k].is_some()).unwrap()
    };
    let mut spec = square(e);
    spec.setbacks[k] = 0.001;
    spec.reliefs[k] = Relief::Rectangular {
        width: 0.001,
        depth: 0.0005,
    };
    let err = planned(&b, &[spec]).unwrap_err();
    let SheetMetalError::ReliefOnBend {
        edge, setback_nm, ..
    } = err
    else {
        panic!("{err:?}");
    };
    assert_eq!(edge, e);
    assert_eq!(setback_nm, ((0.001 + SHORTEST) * 1e9).ceil() as u64);
    // Set back past it, it plans, with no notch.
    spec.setbacks[k] = 0.0011;
    let p = &planned(&b, &[spec]).unwrap()[0];
    assert_eq!(p.bend_ends, [None, None]);
}

#[test]
fn a_tab_on_a_bends_end_notches_the_bend() {
    for position in [
        FlangePosition::MaterialInside,
        FlangePosition::MaterialOutside,
        FlangePosition::BendOutside,
    ] {
        let b = l_bracket();
        let spec = EdgeFlange {
            position,
            ..square(north(&b))
        };
        let (out, _) = super::flange(KEY, &b, &[spec], &SheetOptions::default())
            .unwrap_or_else(|e| panic!("{position:?}: {e:?}"));
        assert!(crate::check::check(&out).is_empty(), "{position:?}");
        let m = recognize(&out, &SheetOptions::default()).unwrap();
        assert_eq!((m.flanges.len(), m.bends.len()), (3, 2), "{position:?}");
        // The east bend's inner line now ends where the trim stops.
        let trim = match position {
            FlangePosition::MaterialInside => R + T,
            FlangePosition::MaterialOutside => R,
            FlangePosition::BendOutside => 0.0,
        };
        assert!(
            has_vertex(&out, Point3::new(LX - (R + T), LY - trim, T)),
            "{position:?}"
        );
    }
}

#[test]
fn bend_ends_names_the_ends_lying_on_bends() {
    let b = l_bracket();
    let ends = super::bend_ends(&b, &[square(north(&b))], &SheetOptions::default()).unwrap();
    assert_eq!(ends.len(), 1);
    let v = b
        .vertices()
        .find(|&v| b.vertices[v].name == ends[0])
        .unwrap();
    assert!((b.vertices[v].point.x - (LX - (R + T))).abs() < 1e-12);
    let p = plate();
    assert!(
        super::bend_ends(&p, &[square(east(&p))], &SheetOptions::default())
            .unwrap()
            .is_empty()
    );
}

/// Four flanges round a plate (#1464): set back past R + T but short of
/// the reliefs, every corner meets alike; past R + T + width + depth all
/// four plan.
#[test]
fn four_flanges_round_a_plate_meet_at_every_corner_alike() {
    let b = plate();
    let edges = [
        edge_at(&b, Point3::new(0.5 * LX, 0.0, T)),
        east(&b),
        edge_at(&b, Point3::new(0.5 * LX, LY, T)),
        edge_at(&b, Point3::new(0.0, 0.5 * LY, T)),
    ];
    let (w, d) = (0.001, 0.0005);
    let all = |s: f64| -> Vec<EdgeFlange> {
        edges
            .iter()
            .map(|&e| EdgeFlange {
                setbacks: [s; 2],
                reliefs: [Relief::Rectangular { width: w, depth: d }; 2],
                ..square(e)
            })
            .collect()
    };
    let short = all(R + T + 0.5 * w);
    assert!(matches!(
        planned(&b, &short),
        Err(SheetMetalError::FlangesMeet { .. })
    ));
    for i in 0..4 {
        let pair = [short[i], short[(i + 1) % 4]];
        assert!(
            matches!(planned(&b, &pair), Err(SheetMetalError::FlangesMeet { .. })),
            "corner {i}"
        );
    }
    assert_eq!(
        planned(&b, &all(R + T + w + d + SHORTEST)).unwrap().len(),
        4
    );
}
