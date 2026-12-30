//! Inner corners as the corner rule is told of them (ryumfg 1.B): pockets,
//! windows, steps and bosses whose corners are worked out by hand, the same
//! however the part is turned or mirrored.

mod common;

use common::{must, project};
use ryucad::doc::id::Id;
use ryucad::mfg::facts;
use ryucad::session::Session;
use ryucad::solid::Solids;
use ryukei::geom::Point3;
use ryumfg::{Access, Corners, Spared};
use serde_json::{Value, json};

/// How a whole part is laid down: turned about a leaning axis, or mirrored
/// in y.
#[derive(Clone, Copy, Debug)]
struct Lay {
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
    mirror: bool,
}

const FLAT: Lay = Lay {
    x: [1.0, 0.0, 0.0],
    y: [0.0, 1.0, 0.0],
    z: [0.0, 0.0, 1.0],
    mirror: false,
};

fn lays() -> [Lay; 3] {
    // A rotation with every term set: 2/3, -1/3 and 2/3.
    let t = 1.0 / 3.0;
    [
        FLAT,
        Lay {
            mirror: true,
            ..FLAT
        },
        Lay {
            x: [2.0 * t, 2.0 * t, -t],
            y: [-t, 2.0 * t, 2.0 * t],
            z: [2.0 * t, -t, 2.0 * t],
            mirror: false,
        },
    ]
}

impl Lay {
    fn at(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| p[0] * self.x[i] + p[1] * self.y[i] + p[2] * self.z[i])
    }

    /// Where `p`, metres, was before.
    fn back(&self, p: Point3) -> [f64; 3] {
        let dot = |a: [f64; 3]| (p.x * a[0] + p.y * a[1] + p.z * a[2]) * 1e3;
        let y = dot(self.y);
        [dot(self.x), if self.mirror { -y } else { y }, dot(self.z)]
    }

    /// A box from `lo` to `hi`, millimetres.
    fn brick(&self, s: &mut Session, id: &str, op: &str, lo: [f64; 3], hi: [f64; 3]) {
        let (y0, y1) = match self.mirror {
            true => (-hi[1], -lo[1]),
            false => (lo[1], hi[1]),
        };
        let mut f = json!({"part": "p", "type": "box", "id": id,
            "params": {"x": hi[0] - lo[0], "y": y1 - y0, "z": hi[2] - lo[2]},
            "placement": {"origin": self.at([lo[0], y0, lo[2]]), "z": self.z, "x": self.x}});
        if op != "new" {
            f["operation"] = json!(op);
            f["targets"] = json!(["b"]);
        }
        must(s, "feature.add", f);
    }

    /// The edges of the block `keep` wants, by their two ends.
    fn edges(&self, s: &mut Session, keep: impl Fn([f64; 3], [f64; 3]) -> bool) -> Vec<String> {
        let id = Id::parse("p", "part").unwrap();
        let solids = Solids::of(s.project().part(&id).unwrap());
        let built = s.rebuilt(&id).unwrap().clone();
        let (_, b) = built.shown(&solids)[0].state.unwrap();
        let body = &b.body;
        body.edges()
            .map(|e| body.edge(e).unwrap())
            .filter(|e| {
                let at = |v| self.back(body.vertex(v).unwrap().point);
                keep(at(e.start), at(e.end))
            })
            .map(|e| format!("p/b/{}", e.name))
            .collect()
    }

    fn round(
        &self,
        s: &mut Session,
        id: &str,
        radius: f64,
        keep: impl Fn([f64; 3], [f64; 3]) -> bool,
    ) {
        let edges = self.edges(s, keep);
        assert!(!edges.is_empty());
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": "fillet", "id": id, "radius": radius, "edges": edges}),
        );
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// Part `p`, a 60 by 40 by 30 block, and what `cuts` does to it.
fn part(l: &Lay, cuts: impl Fn(&Lay, &mut Session)) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    l.brick(&mut s, "b", "new", [0.0; 3], [60.0, 40.0, 30.0]);
    cuts(l, &mut s);
    (dir, s)
}

fn corners(s: &mut Session) -> Corners {
    let c = facts::measure(s, &Id::parse("p", "part").unwrap())
        .unwrap()
        .corners;
    assert!(c.unsure.is_empty(), "{:?}", c.unsure);
    c
}

/// Each corner's ways: radius and depth in millimetres, and access, sorted.
fn told(c: &Corners) -> Vec<Vec<(f64, f64, Access)>> {
    let mm = |x: f64| (x * 1e6).round() / 1e3;
    let mut out: Vec<Vec<_>> = c
        .corners
        .iter()
        .map(|c| {
            let mut ways: Vec<_> = c
                .ways
                .iter()
                .map(|w| (mm(w.radius.lo()), mm(w.depth.lo()), w.access))
                .collect();
            ways.sort_by(|a, b| a.partial_cmp(b).unwrap());
            ways
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

fn aside(c: &Corners) -> usize {
    c.spared.iter().filter(|x| x.1 == Spared::Aside).count()
}

/// The pocket's: 20 by 14 and 10 deep.
const LO: [f64; 3] = [10.0, 10.0, 20.0];
const HI: [f64; 3] = [30.0, 24.0, 30.0];

fn pocket(l: &Lay, s: &mut Session) {
    l.brick(s, "pocket", "cut", LO, HI);
}

/// Whether an edge is one of the pocket's four uprights.
fn upright(p: [f64; 3], q: [f64; 3]) -> bool {
    near(p[0], q[0])
        && near(p[1], q[1])
        && (near(p[0], LO[0]) || near(p[0], HI[0]))
        && (near(p[1], LO[1]) || near(p[1], HI[1]))
}

use Access::{Closed, Open};

#[test]
fn a_pockets_corners_are_its_uprights() {
    for l in lays() {
        let (_dir, mut s) = part(&l, pocket);
        let c = corners(&mut s);
        let sharp = vec![(0.0, 10.0, Open), (0.0, 14.0, Closed), (0.0, 20.0, Closed)];
        assert_eq!(told(&c), vec![sharp; 4], "{l:?}");
        assert_eq!(aside(&c), 0);
        for r in [1.0, 5.0] {
            let (_dir, mut s) = part(&l, |l, s| {
                pocket(l, s);
                l.round(s, "r", r, upright);
            });
            let c = corners(&mut s);
            // The level edges start where the round ends.
            let one = vec![
                (0.0, 14.0 - r, Closed),
                (0.0, 20.0 - r, Closed),
                (r, 10.0, Open),
            ];
            assert_eq!(told(&c), vec![one; 4], "{l:?} {r}");
            // Named by the wall that rounds it, and the pocket it is in.
            let up = c.corners[0].ways.iter().find(|w| w.radius.lo() > 0.0);
            assert_eq!(up.unwrap().members.len(), 1);
            assert_eq!(up.unwrap().features, ["pocket", "r"]);
            // The floor rounded too: each edge has its radius, and the
            // depths go to the floor.
            l.round(&mut s, "floor", 0.5, |p, q| {
                near(p[2], LO[2]) && near(q[2], LO[2])
            });
            let one = vec![
                (0.5, 14.0 - r, Closed),
                (0.5, 20.0 - r, Closed),
                (r, 10.0, Open),
            ];
            let c = corners(&mut s);
            assert_eq!(told(&c), vec![one; 4], "{l:?} {r}, floor");
        }
    }
}

/// A ball-ended mill's pocket: the uprights' round and the floor's meet in
/// a ball, and the corner is still as deep as the floor.
#[test]
fn a_corner_that_ends_in_a_ball_is_as_deep_as_the_floor() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            pocket(l, s);
            l.round(s, "r", 3.0, |p, q| {
                upright(p, q) || near(p[2], LO[2]) && near(q[2], LO[2])
            });
        });
        let t = told(&corners(&mut s));
        assert_eq!(t.len(), 4, "{l:?}: {t:?}");
        for w in t {
            assert!(w.contains(&(3.0, 10.0, Open)), "{l:?}: {w:?}");
            assert_eq!(w.iter().filter(|w| w.2 != Closed).count(), 1, "{w:?}");
        }
    }
}

#[test]
fn an_l_shaped_pocket_has_five_corners() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            pocket(l, s);
            l.brick(s, "leg", "cut", [20.0, 10.0, 20.0], [30.0, 36.0, 30.0]);
        });
        let c = corners(&mut s);
        let t = told(&c);
        assert_eq!(t.len(), 5, "{l:?}: {t:?}");
        assert!(t.iter().all(|w| w.contains(&(0.0, 10.0, Open))), "{t:?}");
    }
}

/// A groove through a pocket's corner parts its upright: it is one corner
/// as deep as both pieces.
#[test]
fn a_corner_crossed_by_a_step_is_one() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            pocket(l, s);
            l.brick(s, "groove", "cut", [5.0, 5.0, 24.0], [15.0, 15.0, 27.0]);
        });
        let t = told(&corners(&mut s));
        let whole = t.iter().filter(|w| w.contains(&(0.0, 10.0, Open))).count();
        assert_eq!(whole, 4, "{l:?}: {t:?}");
        // The groove's own far corner is cut off from every side.
        let shut = |w: &Vec<(f64, f64, Access)>| w.iter().all(|w| w.2 == Closed);
        assert!(t.iter().any(shut), "{t:?}");
    }
}

#[test]
fn a_pocket_open_at_one_side_lets_a_tool_in_there() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            l.brick(s, "pocket", "cut", [-1.0, 10.0, 20.0], [20.0, 24.0, 30.0]);
        });
        let c = corners(&mut s);
        let one = vec![(0.0, 10.0, Open), (0.0, 14.0, Closed), (0.0, 20.0, Open)];
        assert_eq!(told(&c), vec![one; 2], "{l:?}");
    }
}

#[test]
fn a_windows_corners_are_as_deep_as_the_part() {
    for l in lays() {
        for r in [0.0, 2.0] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "w", "cut", [10.0, 10.0, -1.0], [30.0, 24.0, 31.0]);
                if r > 0.0 {
                    l.round(s, "r", r, upright);
                }
            });
            assert_eq!(told(&corners(&mut s)), vec![vec![(r, 30.0, Open)]; 4]);
            // A chamfered rim takes a millimetre off the top.
            let rim = l.edges(&mut s, |p, q| {
                [p, q].iter().all(|p| {
                    near(p[2], 30.0) && p[0] > 5.0 && p[0] < 35.0 && p[1] > 5.0 && p[1] < 30.0
                })
            });
            must(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "chamfer", "id": "c", "d": 1, "edges": rim}),
            );
            let t = told(&corners(&mut s));
            assert_eq!(t.len(), 4, "{t:?}");
            for w in t {
                assert!(w.contains(&(r, 29.0, Open)), "{l:?} {r}: {w:?}");
            }
        }
    }
}

/// What a flat-ended mill makes with its side and its end at once.
#[test]
fn a_step_a_boss_and_an_open_slot_have_no_corner() {
    for l in lays() {
        for (name, op, lo, hi, edges) in [
            ("step", "cut", [-1.0, -1.0, 20.0], [20.0, 41.0, 31.0], 1),
            ("boss", "join", [20.0, 10.0, 30.0], [30.0, 20.0, 40.0], 4),
            ("slot", "cut", [20.0, -1.0, 20.0], [26.0, 41.0, 31.0], 2),
        ] {
            let (_dir, mut s) = part(&l, |l, s| l.brick(s, "f", op, lo, hi));
            let c = corners(&mut s);
            assert_eq!((c.corners.len(), aside(&c)), (0, edges), "{l:?} {name}");
        }
    }
}

#[test]
fn a_cavity_nothing_reaches_is_closed_all_round() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            l.brick(s, "c", "cut", [10.0, 10.0, 10.0], [30.0, 24.0, 20.0]);
        });
        let t = told(&corners(&mut s));
        assert_eq!(t.len(), 8, "{l:?}");
        assert!(t.iter().flatten().all(|w| w.2 == Closed && w.0 == 0.0));
    }
}

/// A hole's own wall, and the floor it stands on, are the hole rules'.
#[test]
fn a_hole_is_no_corner() {
    let (_dir, mut s) = part(&FLAT, |_, s| {
        let f: Value = json!({"part": "p", "type": "cylinder", "id": "h", "operation": "cut",
            "targets": ["b"], "params": {"radius": 4, "height": 20},
            "placement": {"origin": [20, 20, 10]}});
        must(s, "feature.add", f);
    });
    let c = corners(&mut s);
    assert!(c.corners.is_empty(), "{c:?}");
    assert_eq!(c.spared.len(), 1);
    assert_eq!(c.spared[0].1, Spared::Hole);
}
