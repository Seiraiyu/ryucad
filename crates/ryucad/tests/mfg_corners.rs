//! Inner corners and gaps as their rules are told of them (ryumfg 1.B):
//! pockets, windows, steps, bosses and slots worked out by hand, the same
//! however the part is turned or mirrored, and what the check says of them.

mod common;

use common::{call, must, project};
use ryucad::doc::id::Id;
use ryucad::mfg::facts;
use ryucad::session::Session;
use ryucad::solid::Solids;
use ryukei::geom::Point3;
use ryumfg::{Access, Corners, Gap, Gaps, Spared};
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

    /// A cut 10 deep from the block's top, its outline through `at`.
    fn prism(&self, s: &mut Session, id: &str, at: &[[f64; 2]]) {
        self.prism_with(s, id, at, &[]);
    }

    /// The same with the side after each `arcs.0`th corner an arc about
    /// `arcs.1`, clockwise.
    fn prism_with(&self, s: &mut Session, id: &str, at: &[[f64; 2]], arcs: &[(usize, [f64; 2])]) {
        let origin = self.at([0.0, 0.0, 30.0]);
        let sketch = format!("{id}-s");
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": sketch,
                "placement": {"origin": origin, "z": self.z, "x": self.x}}),
        );
        let mut ops = Vec::new();
        for (i, [x, y]) in at.iter().enumerate() {
            let (p, y) = (format!("p{}", i + 1), if self.mirror { -y } else { *y });
            ops.push(json!({"op": "add", "id": p, "type": "point", "at": [x, y]}));
            ops.push(json!({"op": "add", "type": "fix", "a": p}));
        }
        for (k, [x, y]) in arcs {
            let y = if self.mirror { -y } else { *y };
            ops.push(json!({"op": "add", "id": format!("mid{k}"), "type": "point", "at": [x, y]}));
        }
        for i in 0..at.len() {
            let (id, p) = (format!("l{}", i + 1), format!("p{}", i + 1));
            let q = format!("p{}", (i + 1) % at.len() + 1);
            // Arcs go counterclockwise.
            ops.push(match arcs.iter().any(|(k, _)| *k == i) {
                true => {
                    let (p, q) = if self.mirror { (p, q) } else { (q, p) };
                    let c = format!("mid{i}");
                    json!({"op": "add", "id": id, "type": "arc", "center": c, "start": p, "end": q})
                }
                false => json!({"op": "add", "id": id, "type": "line", "start": p, "end": q}),
            });
        }
        must(
            s,
            "sketch.edit",
            json!({"part": "p", "sketch": sketch, "ops": ops}),
        );
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": "extrude", "id": id, "sketch": sketch,
                "operation": "cut", "targets": ["b"], "reverse": true,
                "extent": {"type": "blind", "length": "10 mm"}}),
        );
    }

    /// A post on the floor of a cut 10 deep, about `at`.
    fn post(&self, s: &mut Session, at: [f64; 2], radius: f64) {
        let y = if self.mirror { -at[1] } else { at[1] };
        let post = json!({"part": "p", "type": "cylinder", "id": "post",
            "operation": "join", "targets": ["b"],
            "params": {"radius": radius, "height": 10},
            "placement": {"origin": self.at([at[0], y, 20.0]), "z": self.z, "x": self.x}});
        must(s, "feature.add", post);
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

/// Whether `x`, metres, holds `mm` to the kernel's resolution.
fn is(x: &ryukei::interval::Interval, mm: f64) -> bool {
    x.lo() <= mm * 1e-3 + 1e-8 && mm * 1e-3 <= x.hi() + 1e-8
}

/// Whether `x`, metres, holds `mm` within the few micrometres a mesh tells.
fn about(x: &ryukei::interval::Interval, mm: f64) -> bool {
    let (lo, hi) = (x.lo() * 1e3, x.hi() * 1e3);
    lo <= mm + 1e-6 && mm <= hi + 1e-6 && hi - lo < 0.01
}

/// Part `p`, a 60 by 40 by 30 block, and what `cuts` does to it.
fn part(l: &Lay, cuts: impl Fn(&Lay, &mut Session)) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    l.brick(&mut s, "b", "new", [0.0; 3], [60.0, 40.0, 30.0]);
    cuts(l, &mut s);
    (dir, s)
}

fn corners(s: &mut Session) -> Corners {
    let c = facts::measure(s, &Id::parse("p", "part").unwrap(), None)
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

/// Plates between `z`s, joined by a wall at their back, with one window
/// through them all from `floor` up, its corners rounded 2.
fn plates(l: &Lay, s: &mut Session, z: &[[f64; 2]], floor: f64) {
    for (k, w) in z.windows(2).enumerate() {
        let (lo, hi) = ([5.0, -1.0, w[0][1]], [61.0, 41.0, w[1][0]]);
        l.brick(s, &format!("air{k}"), "cut", lo, hi);
    }
    l.brick(s, "w", "cut", [10.0, 10.0, floor], [30.0, 24.0, 31.0]);
    l.round(s, "r", 2.0, upright);
}

/// Pieces of a corner with air between are cut from both ends where both
/// are open, in the shares that need the shortest reach.
#[test]
fn a_corner_in_plates_set_apart_is_reached_from_each_side() {
    let two = [[0.0, 1.2], [28.8, 30.0]];
    let three = [[0.0, 2.0], [5.0, 9.0], [20.0, 30.0]];
    for l in lays() {
        for (z, deep) in [(&two[..], 1.2), (&three[..], 10.0)] {
            let (_dir, mut s) = part(&l, |l, s| plates(l, s, z, -1.0));
            let c = corners(&mut s);
            assert_eq!(told(&c), vec![vec![(2.0, deep, Open)]; 4], "{l:?}");
            assert!(c.corners.iter().all(|c| c.ways[0].each_side), "{c:?}");
        }
        // With a floor in the lowest, a tool comes from above alone and
        // reaches right down over the air.
        let (_dir, mut s) = part(&l, |l, s| plates(l, s, &[[0.0, 5.0], [28.8, 30.0]], 2.0));
        let c = corners(&mut s);
        let t = told(&c);
        assert_eq!(t.len(), 4, "{l:?}: {t:?}");
        assert!(t.iter().all(|w| w.contains(&(2.0, 28.0, Open))), "{t:?}");
        // One unbroken corner is as deep as it is long, open at both ends
        // or not.
        let (_dir, mut s) = part(&l, |l, s| plates(l, s, &[[0.0, 30.0]], -1.0));
        let whole = corners(&mut s);
        assert_eq!(told(&whole), vec![vec![(2.0, 30.0, Open)]; 4], "{l:?}");
        let ways = c.corners.iter().chain(&whole.corners).flat_map(|c| &c.ways);
        assert!(ways.into_iter().all(|w| !w.each_side), "{l:?}");
    }
}

/// A notch right through whose mouth is bridged at one height alone, wherever
/// that is: walls go all round its inner edges there (the Switchwire's
/// `guilder_a`, whose bridge a look at three heights went past).
#[test]
fn an_opening_closed_over_little_of_its_height_has_its_corners() {
    let notch = |l: &Lay, s: &mut Session| {
        l.brick(s, "w", "cut", [-1.0, 10.0, -1.0], [20.0, 24.0, 31.0]);
    };
    let deep = |s: &mut Session| {
        let t = told(&corners(s));
        t.iter().flatten().filter(|w| w.1 == 30.0).count()
    };
    for l in lays() {
        let (_dir, mut s) = part(&l, notch);
        assert_eq!(deep(&mut s), 0, "{l:?}");
        for (lo, hi) in [(7.0, 8.4), (0.3, 0.4), (13.0, 14.0), (28.0, 29.9)] {
            let (_dir, mut s) = part(&l, |l, s| {
                notch(l, s);
                l.brick(s, "bar", "join", [0.0, 10.0, lo], [5.0, 24.0, hi]);
            });
            assert_eq!(deep(&mut s), 2, "{l:?} {lo} to {hi}");
        }
        // A round bar has no corners of its own.
        let (_dir, mut s) = part(&l, |l, s| {
            notch(l, s);
            let y = if l.mirror { -25.0 } else { 9.0 };
            let bar = json!({"part": "p", "type": "cylinder", "id": "bar",
                "operation": "join", "targets": ["b"],
                "params": {"radius": 0.5, "height": 16},
                "placement": {"origin": l.at([3.0, y, 7.5]), "z": l.y, "x": l.x}});
            must(s, "feature.add", bar);
        });
        assert_eq!(deep(&mut s), 2, "{l:?} round");
    }
}

/// Edges a few micrometres long, with a corner elsewhere halfway along them
/// (the Voron's motor has 138): however thin, they are looked at.
#[test]
fn an_opening_through_foil_has_its_corners() {
    for l in lays() {
        let (_dir, mut s) = project();
        l.brick(&mut s, "b", "new", [0.0; 3], [60.0, 40.0, 0.004]);
        l.brick(&mut s, "w", "cut", [10.0, 10.0, -1.0], [30.0, 24.0, 1.0]);
        l.brick(&mut s, "n", "cut", [50.0, -1.0, 0.002], [61.0, 41.0, 1.0]);
        assert_eq!(told(&corners(&mut s)).len(), 4, "{l:?}");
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

/// The gaps narrower than 3.175 mm.
fn gaps(s: &mut Session) -> Gaps {
    facts::measure(s, &Id::parse("p", "part").unwrap(), Some(3.175e-3))
        .unwrap()
        .gaps
}

#[test]
fn a_slot_is_a_gap_when_it_is_under_the_limit() {
    for l in lays() {
        for (w, n) in [(3.174, 1), (3.175, 0), (3.176, 0), (0.4, 1)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [10.0, 10.0, 20.0], [40.0, 10.0 + w, 30.0]);
            });
            let g = gaps(&mut s);
            assert_eq!(
                (g.gaps.len(), g.unsure.len(), g.passed.len()),
                (n, 0, 0),
                "{l:?} {w}: {g:?}"
            );
            for g in &g.gaps {
                assert!(g.width.contains(w * 1e-3) || near(g.width.lo() * 1e3, w));
                assert!(g.width.hi() - g.width.lo() < 1e-8, "{g:?}");
                assert_eq!(
                    (g.members.len(), &g.features[..]),
                    (2, &["slot".into()][..])
                );
                assert!(near(
                    l.back(Point3::new(g.at[0], g.at[1], g.at[2]))[1],
                    10.0 + w / 2.0
                ));
            }
        }
    }
}

/// One slot, with a round at its floor or its ends, is one gap as wide as
/// its sides are apart.
#[test]
fn a_slots_rounding_is_part_of_it() {
    for l in lays() {
        for (r, floor) in [(1.0, true), (0.5, true), (0.9, false)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [10.0, 10.0, 20.0], [40.0, 12.5, 30.0]);
                l.round(s, "r", r, |p, q| {
                    let low = near(p[2], 20.0) && near(q[2], 20.0) && near(p[1], q[1]);
                    let up = near(p[0], q[0]) && near(p[1], q[1]) && p[0] > 5.0 && p[0] < 50.0;
                    let own = p[1] > 5.0 && p[1] < 30.0;
                    own && if floor { low } else { up }
                });
            });
            let g = gaps(&mut s);
            assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{l:?} {r}: {g:?}");
            let w = &g.gaps[0].width;
            assert!(is(w, 2.5) && w.hi() - w.lo() < 2e-6, "{g:?}");
        }
    }
}

/// At the limit its flat sides are clear. Its rounds bend away from the
/// limit where they begin, which no bound tells from just under it: those
/// can't be said, and never are a gap.
#[test]
fn a_rounded_slot_at_the_limit_is_no_gap() {
    for l in lays() {
        for (r, floor) in [(1.0, true), (0.9, false)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [10.0, 10.0, 20.0], [40.0, 13.175, 30.0]);
                l.round(s, "r", r, |p, q| {
                    let low = near(p[2], 20.0) && near(q[2], 20.0) && near(p[1], q[1]);
                    let up = near(p[0], q[0]) && near(p[1], q[1]) && p[0] > 5.0 && p[0] < 50.0;
                    let own = p[1] > 5.0 && p[1] < 30.0;
                    own && if floor { low } else { up }
                });
            });
            let g = gaps(&mut s);
            assert_eq!(g.gaps.len(), 0, "{l:?} {r}: {g:?}");
            let rounds = |u: &ryumfg::Unsure| u.features.contains(&"r".into());
            assert!(g.unsure.iter().all(rounds), "{l:?} {r}: {g:?}");
        }
    }
}

/// Straight across a slot's round end is a chord, shorter than the slot is
/// wide: it makes no gap of a slot that is wide enough.
#[test]
fn a_round_end_is_as_wide_as_its_slot() {
    for l in lays() {
        for (w, found) in [(3.5, false), (3.4, false), (3.1, true)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [10.0, 10.0, 20.0], [40.0, 10.0 + w, 30.0]);
                l.round(s, "r", 1.2, |p, q| {
                    let own = p[1] > 5.0 && p[1] < 30.0 && p[0] > 5.0 && p[0] < 50.0;
                    own && near(p[0], q[0]) && near(p[1], q[1])
                });
            });
            let g = gaps(&mut s);
            assert_eq!(
                (g.gaps.len(), g.unsure.len()),
                (usize::from(found), 0),
                "{l:?} {w}: {g:?}"
            );
            if let Some(g) = g.gaps.first() {
                assert!(is(&g.width, w), "{g:?}");
            }
        }
    }
}

/// The width is the widest tool's that cuts both sides, whose normal nearer
/// the way across says it. Over a flat wall a round side comes down past the
/// wall's end, so that they are nearest where neither faces the other, more
/// than 62 degrees off: only the places that slant tell. By the farther
/// normal each is at least 3.2 mm wide, by the nearer 2.65.
#[test]
fn a_slanting_way_across_is_as_wide_as_the_tool_that_cuts_both_sides() {
    for l in lays() {
        // The end's height over the wall's, and whether a tool fits.
        for (h, found) in [(3.4, true), (4.2, false)] {
            let of = |deg: f64| ryukei::math::sin_cos(deg.to_radians());
            let (sin, cos) = of(20.0);
            let c = [20.0 - 4.0 * sin, 15.0 + h - 4.0 * cos];
            let (sin, cos) = of(80.0);
            let low = [c[0] + 4.0 * sin, c[1] + 4.0 * cos];
            let cut = [
                [c[0], c[1] + 4.0],
                low,
                [40.0, low[1]],
                [40.0, 7.0],
                [12.0, 7.0],
                [12.0, 13.0],
                [20.0, 15.0],
                [10.0, 15.0],
                [10.0, 22.0],
            ];
            let (_dir, mut s) = part(&l, |l, s| l.prism_with(s, "cut", &cut, &[(0, c)]));
            let g = gaps(&mut s);
            assert_eq!(
                (g.gaps.len(), g.unsure.len()),
                (usize::from(found), 0),
                "{l:?} {h}: {g:?}"
            );
            if let Some(g) = g.gaps.first() {
                let hi = g.width.hi() * 1e3;
                assert!((2.6..3.175).contains(&hi), "{l:?}: {g:?}");
                assert!(g.straight.is_none_or(|d| d < g.width.hi()), "{g:?}");
                // Known from above only, which its message says.
                assert!(g.width.lo() < 0.99 * g.width.hi(), "{l:?}: {g:?}");
                let v = check(&mut s, "milled", "generic");
                let all = v["findings"].as_array().unwrap();
                let slot = all.iter().find(|f| f["rule"] == "slot_width").unwrap();
                let said = slot["message"].as_str().unwrap();
                assert!(said.contains(" is at most "), "{said}");
                assert!(
                    said.contains(", and how much narrower isn't settled; generic"),
                    "{said}"
                );
            }
        }
    }
}

/// A groove whose sides open out is as narrow as at its floor.
#[test]
fn a_vee_is_a_gap_when_its_floor_is_under_the_limit() {
    for l in lays() {
        for (w, found) in [(1.5, true), (3.1, true), (3.2, false)] {
            let vee = [
                [20.0, 10.0],
                [20.0 + w, 10.0],
                [23.0 + w, 22.0],
                [17.0, 22.0],
            ];
            let (_dir, mut s) = part(&l, |l, s| l.prism(s, "vee", &vee));
            let g = gaps(&mut s);
            assert_eq!(
                (g.gaps.len(), g.unsure.len()),
                (usize::from(found), 0),
                "{l:?} {w}: {g:?}"
            );
            if let Some(g) = g.gaps.first() {
                assert!(is(&g.width, w), "{l:?} {w}: {g:?}");
            }
        }
    }
}

#[test]
fn a_post_by_a_flat_wall_is_a_gap_where_they_are_nearest() {
    for l in lays() {
        for (w, found) in [(3.0, true), (3.3, false)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "pocket", "cut", [10.0, 10.0, 20.0], [50.0, 34.0, 30.0]);
                l.post(s, [30.0, 14.0 + w], 4.0);
            });
            let g = gaps(&mut s);
            assert_eq!(
                (g.gaps.len(), g.unsure.len()),
                (usize::from(found), 0),
                "{l:?} {w}: {g:?}"
            );
            if let Some(g) = g.gaps.first() {
                assert!(is(&g.width, w), "{l:?} {w}: {g:?}");
            }
        }
    }
}

/// Grooves side by side whose sides lean as a knurl's do. One's near side and
/// the next one's far side look at each other too, but through the tooth
/// between: that is no gap, however narrow.
#[test]
fn grooves_side_by_side_are_no_slot_through_their_teeth() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            for k in 0..3 {
                let x = 20.0 + 1.6 * f64::from(k);
                let cut = [[x, 10.0], [x + 0.5, 10.0], [x + 0.8, 14.0], [x - 0.3, 14.0]];
                l.prism(s, &format!("groove{k}"), &cut);
            }
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (3, 0), "{l:?}: {g:?}");
        assert!(g.gaps.iter().all(|g| is(&g.width, 0.5)), "{l:?}: {g:?}");
        let why = "no open way was found between two faces that would be a slot's sides";
        assert_eq!(g.passed.get(why), Some(&2), "{l:?}: {g:?}");
    }
}

/// The two sides of a wall look away from each other: it is thin, and that
/// is all.
#[test]
fn a_thin_wall_between_two_pockets_is_no_gap() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            l.brick(s, "one", "cut", [10.0, 10.0, 20.0], [20.0, 30.0, 30.0]);
            l.brick(s, "two", "cut", [21.0, 10.0, 20.0], [31.0, 30.0, 30.0]);
        });
        let g = gaps(&mut s);
        let told = (g.gaps.len(), g.unsure.len(), g.passed.len());
        assert_eq!(told, (0, 0, 0), "{l:?}: {g:?}");
    }
}

/// A slot is as wide as its sides are apart, whatever its floor.
///
/// A known gap: the far half of a floor that is a vee is nearer the other
/// side's foot, and 135 degrees from it, so it is taken for a side and this
/// 2 mm slot is told as 1.41 mm. When that is mended this panics no more,
/// and `should_panic` goes.
#[test]
#[should_panic(expected = "isn't as wide as its sides are apart")]
fn a_slot_whose_floor_is_a_vee_is_as_wide_as_its_sides() {
    for l in lays() {
        let cut = [
            [20.0, 12.0],
            [21.0, 11.0],
            [22.0, 12.0],
            [22.0, 24.0],
            [20.0, 24.0],
        ];
        let (_dir, mut s) = part(&l, |l, s| l.prism(s, "slot", &cut));
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{l:?}: {g:?}");
        let width = &g.gaps[0].width;
        assert!(
            about(width, 2.0),
            "it isn't as wide as its sides are apart: {l:?}: {g:?}"
        );
    }
}

/// A pin in a slot stands in the way only where it is: the slot is still
/// one, and what the pin leaves to either side is narrower.
#[test]
fn a_pin_in_a_slot_leaves_the_slot_and_two_narrower_gaps() {
    for l in lays() {
        for y in [20.0, 15.0] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [20.0, 10.0, 20.0], [22.5, 30.0, 30.0]);
                l.post(s, [21.25, y], 0.5);
            });
            let mut g = gaps(&mut s);
            g.gaps.sort_by(|a, b| a.width.lo().total_cmp(&b.width.lo()));
            assert_eq!((g.gaps.len(), g.unsure.len()), (3, 0), "{l:?} {y}: {g:?}");
            for (g, w) in g.gaps.iter().zip([0.75, 0.75, 2.5]) {
                assert!(about(&g.width, w), "{l:?} {y}: {g:?}");
            }
            assert!(g.passed.is_empty(), "{l:?} {y}: {g:?}");
        }
        // One that fills all of the way leaves its own two gaps, and the
        // sides have none of theirs.
        let (_dir, mut s) = part(&l, |l, s| {
            l.brick(s, "slot", "cut", [20.0, 10.0, 20.0], [23.0, 30.0, 30.0]);
            l.brick(s, "rib", "join", [21.0, 9.0, 19.0], [22.0, 31.0, 30.0]);
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (2, 0), "{l:?}: {g:?}");
        assert!(g.gaps.iter().all(|g| is(&g.width, 1.0)), "{l:?}: {g:?}");
        assert_eq!(g.passed.values().sum::<usize>(), 1, "{l:?}: {g:?}");
    }
}

/// How many pairs were let go for what stands between them.
fn stands_between(g: &Gaps) -> usize {
    let of = g.passed.iter().filter(|(k, _)| k.contains("open"));
    of.map(|(_, n)| n).sum()
}

/// Round features on one upright axis at `[30, 20]`, each an operation, a
/// kind, its radius and height, where it starts and which way it goes.
fn stack(l: &Lay, s: &mut Session, all: &[(&str, &str, [f64; 2], f64, f64)]) {
    let y = if l.mirror { -20.0 } else { 20.0 };
    for (k, (op, kind, [radius, height], z, up)) in all.iter().enumerate() {
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": kind, "id": format!("round{k}"), "operation": op,
                "targets": ["b"], "params": {"radius": radius, "height": height},
                "placement": {"origin": l.at([30.0, y, *z]), "z": l.z.map(|c| c * up),
                    "x": l.x}}),
        );
    }
}

/// A pin through a countersunk hole: 0.2 mm all round it, and the sink's
/// cone opens out from there.
#[test]
fn a_pin_in_a_countersunk_hole_is_a_gap_to_the_sink_too() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            let bore = ("cut", "cylinder", [1.5, 10.0], 20.0, 1.0);
            let sink = ("cut", "cone", [2.5, 2.5], 30.0, -1.0);
            let pin = ("join", "cylinder", [1.3, 10.0], 20.0, 1.0);
            stack(l, s, &[bore, sink, pin]);
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{l:?}: {g:?}");
        assert!(about(&g.gaps[0].width, 0.2), "{l:?}: {g:?}");
        assert!(g.gaps[0].members.len() >= 3, "{l:?}: {g:?}");
        assert_eq!(stands_between(&g), 0, "{l:?}: {g:?}");
    }
}

/// The same with the cone deep in a long bore, a step over it: few places
/// all along the pin come near the cone, which is a third of a millimetre
/// high.
#[test]
fn a_short_sink_round_a_long_pin_is_a_gap_too() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            let bore = ("cut", "cylinder", [2.5, 28.0], 2.0, 1.0);
            let sink = ("cut", "cone", [2.85, 2.85], 20.0, -1.0);
            let pin = ("join", "cylinder", [2.3, 29.0], 1.0, 1.0);
            stack(l, s, &[bore, sink, pin]);
        });
        let g = gaps(&mut s);
        // The bore over the step is another.
        assert_eq!((g.gaps.len(), g.unsure.len()), (2, 0), "{l:?}: {g:?}");
        assert!(g.gaps.iter().all(|g| about(&g.width, 0.2)), "{l:?}: {g:?}");
        let sunk = |g: &&Gap| g.members.len() == 3;
        assert_eq!(g.gaps.iter().filter(sunk).count(), 1, "{l:?}: {g:?}");
        assert_eq!(stands_between(&g), 0, "{l:?}: {g:?}");
    }
}

/// A post by a wall, joined to it at its foot and its top: the two still
/// face each other across 3.12 mm in between, where no corner of either is.
#[test]
fn a_gap_between_two_bridges_is_found() {
    for l in lays() {
        for (w, found) in [(3.12, true), (3.3, false)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "pocket", "cut", [10.0, 10.0, 20.0], [50.0, 34.0, 30.0]);
                l.post(s, [30.0, 14.0 + w], 4.0);
                l.brick(s, "low", "join", [28.0, 9.0, 19.0], [32.0, 15.0, 23.0]);
                l.brick(s, "high", "join", [28.0, 9.0, 27.0], [32.0, 15.0, 30.0]);
            });
            let g = gaps(&mut s);
            let told = (g.gaps.len(), g.unsure.len(), stands_between(&g));
            assert_eq!(told, (usize::from(found), 0, 0), "{l:?} {w}: {g:?}");
            if let Some(g) = g.gaps.first() {
                let (lo, hi) = (g.width.lo() * 1e3, g.width.hi() * 1e3);
                assert!(lo <= w && w <= hi && hi < 3.175, "{l:?}: {g:?}");
            }
        }
    }
}

/// A rib between a slot's sides, touching neither, hides them from each
/// other all but through a window: away from their corners, so it takes
/// looking all over the two to find it.
#[test]
fn sides_that_see_each_other_through_a_window_are_a_slot() {
    for l in lays() {
        for (at, seen) in [(None, 0), (Some(23.3), 1), (Some(33.1), 1)] {
            let (_dir, mut s) = part(&l, |l, s| {
                l.brick(s, "slot", "cut", [20.0, 5.0, 20.0], [23.0, 37.0, 30.0]);
                l.brick(s, "rib", "join", [21.0, 4.0, 19.0], [22.0, 38.0, 30.0]);
                if let Some(y) = at {
                    let hi = [22.5, y + 1.7, 26.9];
                    l.brick(s, "window", "cut", [20.5, y, 24.6], hi);
                }
            });
            let g = gaps(&mut s);
            assert_eq!(g.unsure.len(), 0, "{l:?}: {g:?}");
            assert_eq!(stands_between(&g), 1 - seen, "{l:?} {at:?}: {g:?}");
        }
    }
}

/// A slot narrowest at its mouth is measured along the edges of the side it
/// opens in: that way across is open.
#[test]
fn a_slot_is_open_at_its_mouth() {
    for l in lays() {
        let cut = [[20.5, -3.0], [21.0, -3.0], [22.5, 6.0], [19.0, 6.0]];
        let (_dir, mut s) = part(&l, |l, s| l.prism(s, "slot", &cut));
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{l:?}: {g:?}");
        assert!(is(&g.gaps[0].width, 1.5), "{l:?}: {g:?}");
        assert!(g.passed.is_empty(), "{l:?}: {g:?}");
    }
}

/// The corners of a tooth that comes down from `top` to a hollow of radius
/// 1.5 about `[x, y]`, `half` degrees of it to either side, from the left.
fn hollow([x, y]: [f64; 2], half: f64, top: f64) -> [[f64; 2]; 4] {
    let (sin, cos) = ryukei::math::sin_cos(half.to_radians());
    let (a, b) = (1.5 * sin, y + 1.5 * cos);
    // Its sides lean 15 degrees from upright, and face nothing across.
    let (s, c) = ryukei::math::sin_cos(15f64.to_radians());
    let out = a + (top - b) * s / c;
    [[x - out, top], [x - a, b], [x + a, b], [x + out, top]]
}

/// A tool as wide as the limit can't touch a wall hollow at 1.5 mm whatever
/// faces it, and here nothing flat beside it shows how narrow it is: it is
/// said that it wasn't judged.
#[test]
fn what_faces_a_hollow_from_farther_is_counted() {
    for l in lays() {
        // Two hollows 3.05 mm apart where they are deepest.
        let (up, down) = ([30.0, 20.025], [30.0, 19.975]);
        let top = hollow(up, 45.0, 28.0);
        let low = hollow([down[0], -down[1]], 45.0, -12.0).map(|[x, y]| [x, -y]);
        let mut cut = vec![[15.0, 28.0]];
        cut.extend(top);
        cut.extend([[45.0, 28.0], [45.0, 12.0]]);
        cut.extend(low.into_iter().rev());
        cut.push([15.0, 12.0]);
        let (_dir, mut s) = part(&l, |l, s| {
            l.prism_with(s, "cut", &cut, &[(2, up), (8, down)]);
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (0, 0), "{l:?}: {g:?}");
        assert_eq!(g.passed.values().sum::<usize>(), 1, "{l:?}: {g:?}");
    }
}

/// So is one that a post faces, unless its own ends come nearer than it is
/// wide: then those are the gap.
#[test]
fn a_post_by_a_hollow_is_a_gap_or_counted() {
    for l in lays() {
        for (half, found) in [(15.0, false), (45.0, true)] {
            let c = [30.0, 24.0];
            let mut cut = vec![[15.0, 32.0]];
            cut.extend(hollow(c, half, 32.0));
            cut.extend([[45.0, 32.0], [45.0, 6.0], [15.0, 6.0]]);
            let (_dir, mut s) = part(&l, |l, s| {
                l.prism_with(s, "cut", &cut, &[(2, c)]);
                l.post(s, [30.0, 25.5 - 3.05 - 4.0], 4.0);
            });
            let g = gaps(&mut s);
            let n = usize::from(found);
            let passed = g.passed.values().sum::<usize>();
            let told = (g.gaps.len(), g.unsure.len(), passed);
            assert_eq!(told, (n, 0, 1 - n), "{l:?} {half}: {g:?}");
        }
    }
}

#[test]
fn a_wedge_is_a_gap_where_it_is_narrowest() {
    for l in lays() {
        let wedge = [[10.0, 10.0], [40.0, 5.0], [40.0, 17.0], [10.0, 12.0]];
        let (_dir, mut s) = part(&l, |l, s| l.prism(s, "wedge", &wedge));
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{l:?}: {g:?}");
        let (lo, hi) = (g.gaps[0].width.lo() * 1e3, g.gaps[0].width.hi() * 1e3);
        // Sides that aren't parallel are measured on a mesh, to a micrometre
        // either way.
        assert!(lo <= 2.0 && 2.0 <= hi && hi - lo < 3e-3, "{g:?}");
    }
}

/// A sharp angle rounded at its point is a corner, judged by its radius.
#[test]
fn walls_that_close_in_on_a_rounded_corner_arent_a_slot() {
    for l in lays() {
        let acute = [[10.0, 12.0], [40.0, 5.0], [40.0, 19.0]];
        let (_dir, mut s) = part(&l, |l, s| {
            l.prism(s, "acute", &acute);
            l.round(s, "r", 1.0, |p, q| {
                near(p[0], 10.0) && near(q[0], 10.0) && near(p[1], 12.0)
            });
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (0, 0), "{l:?}: {g:?}");
        assert_eq!(g.passed.values().sum::<usize>(), 1, "{g:?}");
    }
}

/// Two faces of one plane that look opposite ways, side by side, only pass
/// each other: the way across lies along both.
#[test]
fn faces_side_by_side_in_one_plane_are_no_slot() {
    for l in lays() {
        let (_dir, mut s) = part(&l, |l, s| {
            l.brick(s, "back", "cut", [10.0, 20.0, 20.0], [15.0, 30.0, 30.0]);
            l.brick(s, "front", "cut", [17.0, 10.0, 20.0], [22.0, 20.0, 30.0]);
        });
        let g = gaps(&mut s);
        assert_eq!((g.gaps.len(), g.unsure.len()), (0, 0), "{l:?}: {g:?}");
    }
}

#[test]
fn a_ring_groove_is_a_gap_and_a_thin_wall_isnt() {
    let round = |s: &mut Session, id: &str, op: &str, r: f64| {
        let f = json!({"part": "p", "type": "cylinder", "id": id, "operation": op,
            "targets": ["b"], "params": {"radius": r, "height": 10},
            "placement": {"origin": [30, 20, 20]}});
        must(s, "feature.add", f);
    };
    let (_dir, mut s) = part(&FLAT, |_, s| {
        round(s, "outer", "cut", 10.0);
        round(s, "inner", "join", 8.0);
    });
    let g = gaps(&mut s);
    assert_eq!((g.gaps.len(), g.unsure.len()), (1, 0), "{g:?}");
    let (lo, hi) = (g.gaps[0].width.lo() * 1e3, g.gaps[0].width.hi() * 1e3);
    assert!(lo <= 2.0 && 2.0 <= hi && hi - lo < 3e-3, "{g:?}");
    // Two pockets with a millimetre between them.
    let (_dir, mut s) = part(&FLAT, |l, s| {
        l.brick(s, "one", "cut", [10.0, 10.0, 20.0], [20.0, 30.0, 30.0]);
        l.brick(s, "two", "cut", [21.0, 10.0, 20.0], [31.0, 30.0, 30.0]);
    });
    let g = gaps(&mut s);
    assert_eq!((g.gaps.len(), g.unsure.len()), (0, 0), "{g:?}");
}

/// A hole narrower than the limit is the drill rules' own.
#[test]
fn a_hole_is_no_gap() {
    let (_dir, mut s) = part(&FLAT, |_, s| {
        let f = json!({"part": "p", "type": "cylinder", "id": "h", "operation": "cut",
            "targets": ["b"], "params": {"radius": 1, "height": 30},
            "placement": {"origin": [20, 20, 0]}});
        must(s, "feature.add", f);
        // One drilled into its side.
        let f = json!({"part": "p", "type": "cylinder", "id": "x", "operation": "cut",
            "targets": ["b"], "params": {"radius": 1, "height": 20},
            "placement": {"origin": [20, 0, 15], "z": [0, 1, 0], "x": [1, 0, 0]}});
        must(s, "feature.add", f);
    });
    let g = gaps(&mut s);
    assert_eq!((g.gaps.len(), g.unsure.len()), (0, 0), "{g:?}");
}

fn check(s: &mut Session, method: &str, profile: &str) -> Value {
    let ask = json!({"part": "p", "process": "cnc", "method": method, "profile": profile});
    match call(s, "mfg.check", ask) {
        Ok(v) => v,
        Err(e) => {
            assert_eq!(json!(e.code), "check_failed", "{e:?}");
            e.details
        }
    }
}

fn row<'a>(v: &'a Value, rule: &str) -> &'a Value {
    let rows = v["rules"].as_array().unwrap();
    rows.iter().find(|r| r["rule"] == rule).unwrap()
}

#[test]
fn four_corners_of_a_pocket_are_one_finding_that_says_what_it_needs() {
    let (_dir, mut s) = part(&FLAT, |l, s| {
        pocket(l, s);
        l.round(s, "r", 1.0, upright);
    });
    let v = check(&mut s, "milled", "generic");
    let f = &v["findings"][0];
    assert_eq!(v["findings"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(
        (&f["code"], &f["count"], &f["severity"]),
        (
            &json!("mfg_inner_corner_radius"),
            &json!(4),
            &json!("warning")
        )
    );
    assert_eq!(
        f["message"],
        "4 inner corners of pocket, r, 10 mm deep, have a radius of 1 mm; generic advises at \
         least 2 mm (https://sendcutsend.com/guidelines/cnc-machining/)"
    );
    // JLCCNC's is the least it makes: 1.5 mm at 10 mm deep.
    let v = check(&mut s, "milled", "jlccnc");
    assert_eq!((&v["passed"], &v["errors"]), (&json!(false), &json!(1)));
    let said = v["findings"][0]["message"].as_str().unwrap();
    assert!(said.contains("jlccnc takes at least 1.5 mm"), "{said}");
}

/// A filleted corner's depth is known to twice its edges' tolerance, which
/// is wider than the resolution: one drawn at a step of a shop's table is at
/// it all the same, and one drawn a hair past it is never let through.
#[test]
fn a_corner_drawn_at_a_step_of_a_shops_table_is_at_it() {
    let radii = [0.499, 0.5, 0.6, 0.79, 0.801, 1.5875];
    let depths = [2.999, 3.0, 3.000_02, 3.001];
    let one = |l: &Lay, through: bool, radius: f64, depth: f64| {
        let (dir, mut s) = project();
        let [x, y] = [[10.0, 30.0], [10.0, 24.0]];
        let (top, floor) = match through {
            true => (depth, -1.0),
            false => (10.0, 10.0 - depth),
        };
        l.brick(&mut s, "b", "new", [0.0; 3], [60.0, 40.0, top]);
        let hi = [x[1], y[1], top + f64::from(u8::from(through))];
        l.brick(&mut s, "pocket", "cut", [x[0], y[0], floor], hi);
        l.round(&mut s, "r", radius, upright);
        for profile in ["jlccnc", "generic"] {
            let v = check(&mut s, "milled", profile);
            let said = row(&v, "inner_corner_radius")["verdict"].as_str().unwrap();
            // JLCCNC: 0.5 mm down to 3 mm deep, then a tenth of the depth
            // and 0.5 mm. The generic one: a sixteenth of an inch here.
            let need = |deep: f64| match profile {
                "jlccnc" if deep <= 3.0 => 0.5,
                "jlccnc" => deep / 10.0 + 0.5,
                _ => 1.5875,
            };
            // Nearer the step than the depth is known.
            let hair = depth == 3.000_02 && profile == "jlccnc";
            let want = if radius >= need(depth) {
                "clear"
            } else if hair && radius >= 0.5 {
                "cannot_say"
            } else {
                "fault"
            };
            let at = format!("{l:?} through {through} R{radius} {depth} deep, {profile}: {v}");
            assert_eq!(said, want, "{at}");
        }
        // It is the same size read from a file, as most parts come.
        if depth == 3.0 && radius == 0.5 {
            let file = dir.path().join("p.step");
            must(&mut s, "export", json!({"part": "p", "out": file}));
            let ask = json!({"path": file, "part": "back", "solid": true});
            must(&mut s, "import", ask);
            let ask = json!({"part": "back", "process": "cnc", "method": "milled",
                "profile": "jlccnc"});
            let v = must(&mut s, "mfg.check", ask);
            assert_eq!(row(&v, "inner_corner_radius")["verdict"], "clear", "{v}");
        }
    };
    std::thread::scope(|t| {
        for (i, l) in lays().into_iter().enumerate() {
            let one = &one;
            t.spawn(move || {
                for through in [false, true] {
                    // The other lays take the two ends of what the step decides.
                    let of = if i == 0 { &radii[..] } else { &[0.5, 0.79] };
                    for &radius in of {
                        for depth in depths {
                            one(&l, through, radius, depth);
                        }
                    }
                }
            });
        }
    });
}

/// An ordinary bracket, two flanges with a window through both: JLCCNC
/// makes it, though not a corner as deep as the flanges are far apart.
#[test]
fn two_flanges_with_air_between_are_no_deep_corner() {
    let two = [[0.0, 1.2], [28.8, 30.0]];
    let (_dir, mut s) = part(&FLAT, |l, s| plates(l, s, &two, -1.0));
    for profile in ["generic", "jlccnc"] {
        let v = check(&mut s, "milled", profile);
        assert_eq!(row(&v, "inner_corner_radius")["verdict"], "clear", "{v}");
    }
    // Plates thick enough to need more say where the depth is from.
    let thick = [[0.0, 12.0], [18.0, 30.0]];
    let (_dir, mut s) = part(&FLAT, |l, s| plates(l, s, &thick, -1.0));
    let v = check(&mut s, "milled", "generic");
    let f = &v["findings"][0];
    assert_eq!(
        f["message"],
        "4 inner corners of r, w, 12 mm deep from each side, have a radius of 2 mm; generic \
         advises at least 2.4 mm (https://sendcutsend.com/guidelines/cnc-machining/)"
    );
    assert_eq!(f["measured"]["each_side"], json!(true));
}

#[test]
fn the_method_decides_corners_and_slots() {
    let (_dir, mut s) = part(&FLAT, |l, s| {
        l.brick(s, "slot", "cut", [10.0, 10.0, 20.0], [40.0, 12.0, 30.0]);
    });
    let v = check(&mut s, "turned", "generic");
    for rule in ["inner_corner_radius", "slot_width"] {
        assert_eq!(row(&v, rule)["verdict"], "not_applicable", "{v}");
    }
    assert_eq!(v["verdict"], "clear");
    // It says no method: both rules find something, so it can't be said.
    let v = must(&mut s, "mfg.check", json!({"part": "p", "process": "cnc"}));
    let f = v["findings"].as_array().unwrap();
    assert_eq!((f.len(), &v["verdict"]), (1, &json!("cannot_say")), "{v}");
    assert_eq!(f[0]["rules"], json!(["inner_corner_radius", "slot_width"]));
    let fixes = f[0]["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 2);
    for (fix, n) in fixes.iter().zip([2, 0]) {
        must(&mut s, "manufacture.set", fix["params"].clone());
        let v = must(&mut s, "mfg.check", json!({"part": "p"}));
        assert_eq!(v["findings"].as_array().unwrap().len(), n, "{fix}: {v}");
    }
    let v = check(&mut s, "milled", "jlccnc");
    let slot = v["findings"].as_array().unwrap();
    let slot = slot.iter().find(|f| f["rule"] == "slot_width").unwrap();
    assert_eq!(
        (&slot["severity"], &slot["message"]),
        (
            &json!("warning"),
            &json!(
                "a gap of slot is 2 mm wide; generic advises at least 3.175 mm \
                 (https://sendcutsend.com/guidelines/cnc-machining/)"
            )
        )
    );
}

/// A block with nothing inside it is clear whatever it says, and what the
/// rules don't judge stands beside the verdict.
#[test]
fn a_clear_verdict_says_how_much_it_left_out() {
    let (_dir, mut s) = part(&FLAT, |_, _| {});
    let ask = json!({"part": "p", "process": "cnc"});
    let v = must(&mut s, "mfg.check", ask.clone());
    assert_eq!(v["verdict"], "clear");
    assert!(!v["message"].as_str().unwrap().contains("judged:"), "{v}");
    FLAT.brick(
        &mut s,
        "step",
        "cut",
        [-1.0, -1.0, 20.0],
        [20.0, 41.0, 31.0],
    );
    let v = must(&mut s, "mfg.check", ask);
    assert_eq!(
        (&v["verdict"], &v["parts"][0]["not_judged"]),
        (&json!("clear"), &json!(1))
    );
    let said = v["message"].as_str().unwrap();
    assert!(said.contains("1 place isn't judged"), "{said}");
}

#[test]
fn a_corner_nothing_can_mill_is_an_error_under_every_profile() {
    let (_dir, mut s) = part(&FLAT, |l, s| {
        l.brick(s, "c", "cut", [10.0, 10.0, 10.0], [30.0, 24.0, 20.0]);
    });
    for profile in ["generic", "jlccnc"] {
        let v = check(&mut s, "milled", profile);
        assert_eq!(
            (&v["passed"], &v["errors"]),
            (&json!(false), &json!(1)),
            "{v}"
        );
        let f = &v["findings"][0];
        assert_eq!((&f["severity"], &f["count"]), (&json!("error"), &json!(8)));
        let said = f["message"].as_str().unwrap();
        for way in ["no milling tool", "spark erosion", "broaching", "filing"] {
            assert!(said.contains(way), "{said}");
        }
    }
}

/// Facts kept by a session give the answer a fresh one does, and what
/// didn't change isn't measured again.
#[test]
fn kept_facts_are_the_ones_a_fresh_session_measures() {
    let (dir, mut s) = part(&FLAT, |l, s| {
        pocket(l, s);
        l.brick(s, "slot", "cut", [40.0, 10.0, 20.0], [42.0, 30.0, 30.0]);
        must(s, "part.create", json!({"part": "q"}));
        let f = json!({"part": "q", "type": "box", "id": "b", "params": {"x": 9, "y": 9, "z": 9}});
        must(s, "feature.add", f);
    });
    let same = |s: &mut Session| {
        for profile in ["generic", "jlccnc"] {
            let mut fresh = Session::open(dir.path()).unwrap();
            let (a, b) = (
                check(s, "milled", profile),
                check(&mut fresh, "milled", profile),
            );
            assert_eq!(a, b, "{profile}");
        }
    };
    same(&mut s);
    // The other profile asks for gaps no wider, so nothing is measured twice.
    assert_eq!(s.caches().mfg().made(), 1);
    let f = json!({"part": "q", "type": "box", "id": "c", "operation": "cut", "targets": ["b"],
        "params": {"x": 3, "y": 3, "z": 3}});
    must(&mut s, "feature.add", f);
    same(&mut s);
    assert_eq!(s.caches().mfg().made(), 1);
    FLAT.round(&mut s, "r", 3.0, upright);
    same(&mut s);
    assert_eq!(s.caches().mfg().made(), 2);
    must(&mut s, "feature.delete", json!({"part": "p", "id": "r"}));
    same(&mut s);
    assert_eq!(s.caches().mfg().made(), 2);
}

/// Sides that face each other at just 120 degrees are a slot's, as a
/// hexagon's and a dovetail's are; down to 118 they are too, and say so.
#[test]
fn sides_that_lean_apart_are_a_slot_to_the_limit_and_its_room() {
    for l in lays() {
        for (apart, found) in [
            (117.5, false),
            (118.5, true),
            (119.9, true),
            (120.0, true),
            (120.1, true),
            (124.0, true),
        ] {
            // A groove 1 mm wide at its floor that opens outward.
            let half = (90.0f64 - apart / 2.0).to_radians();
            let (sin, cos) = ryukei::math::sin_cos(half);
            let (x, y) = (12.0 * sin, 10.0 + 12.0 * cos);
            let groove = [[20.0, 10.0], [21.0, 10.0], [21.0 + x, y], [20.0 - x, y]];
            let (_dir, mut s) = part(&l, |l, s| l.prism(s, "groove", &groove));
            leans(
                &mut s,
                found,
                1.0,
                [apart, 90.0 - apart / 2.0],
                &format!("{l:?} {apart}"),
            );
        }
    }
}

/// So are sides past each other, up to 60 degrees off the way across, and
/// in the same room to 62.
#[test]
fn sides_past_each_other_are_a_slot_to_the_limit_and_its_room() {
    for l in lays() {
        for (off, found) in [
            (55.0, true),
            (59.9, true),
            (60.0, true),
            (60.1, true),
            (61.5, true),
            (62.5, false),
        ] {
            // The edge of a blade, 1 mm to the side of a wall that begins
            // further on.
            let (sin, cos) = ryukei::math::sin_cos(f64::to_radians(off));
            let on = 15.0 + sin / cos;
            let void = [
                [20.0, 5.0],
                [30.0, 5.0],
                [30.0, on],
                [21.0, on],
                [21.0, 25.0],
                [5.0, 25.0],
                [5.0, 5.0],
                [15.157, 5.0],
                [20.0, 15.0],
            ];
            let (_dir, mut s) = part(&l, |l, s| l.prism(s, "void", &void));
            // As wide as the way across is long, over how squarely it goes.
            let wide = 1.0 / (cos * cos);
            leans(&mut s, found, wide, [180.0, off], &format!("{l:?} {off}"));
        }
    }
}

/// One gap or none, no wider than `wide` millimetres, that says how its
/// sides look, `[apart, off]` degrees, when they are only in the room.
fn leans(s: &mut Session, found: bool, wide: f64, look: [f64; 2], at: &str) {
    let g = gaps(s);
    assert_eq!(
        (g.gaps.len(), g.unsure.len()),
        (usize::from(found), 0),
        "{at}: {g:?}"
    );
    let Some(gap) = g.gaps.first() else { return };
    let (lo, hi) = (gap.width.lo() * 1e3, gap.width.hi() * 1e3);
    assert!(
        lo <= wide + 1e-3 && hi <= wide + 1e-3 && hi > 0.99,
        "{at}: {gap:?}"
    );
    let room = look[0] < 120.0 || look[1] > 60.0;
    match gap.lean {
        Some(l) => {
            let near = l.iter().zip(look).all(|(a, b)| (a - b).abs() < 0.05);
            assert!(room && near, "{at}: {gap:?}");
        }
        None => assert!(!room, "{at}: {gap:?}"),
    }
}
