//! Points placed in the operands' faces, one boolean's many against each.
//!
//! A tool drilled into a plate has its walls, its edges and their points
//! placed in the plate's two big faces, and [`point_in_face`] reads all of
//! a face's loops for every point: a plate with 400 holes took a hundred
//! times as long a pair as one with none, so a grid cut row by row grew
//! with the square of its holes (#2450). A face with many edges is read
//! once here, into a [`FaceIndex`], which answers the same.
//!
//! [`point_in_face`]: crate::intersect::point_in_face

use super::FaceRef;
use crate::geom::Point2;
use crate::intersect::{FaceIndex, Failure, Place, point_in_face_near};
use crate::topo::{Body, FaceId};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The fewest edges a face is indexed at. Below it reading the face's
/// loops for a point costs about what the index's own trees do, and a
/// point on the boundary, found first, reads no loop at all.
const INDEXED: usize = 24;

/// The operands' faces, each with many edges indexed the first time a
/// point is placed in it. It borrows the operands, so an index can't
/// outlive the faces it read: the next boolean, whose target has gained
/// this one's loops, builds its own.
pub(crate) struct Places<'a> {
    ops: &'a [Body],
    many: BTreeMap<FaceRef, OnceLock<FaceIndex>>,
}

impl<'a> Places<'a> {
    pub(crate) fn new(ops: &'a [Body], faces: &[FaceRef]) -> Self {
        let many = |f: &FaceRef| {
            let b = &ops[f.op];
            b.face_loops(f.face)
                .flat_map(|l| b.loop_fins(l))
                .nth(INDEXED - 1)
                .is_some()
        };
        Self {
            ops,
            many: faces
                .iter()
                .filter(|f| many(f))
                .map(|&f| (f, OnceLock::new()))
                .collect(),
        }
    }

    /// Where the point at `uv` lies against face `f`, exactly as
    /// [`point_in_face_near`] says with the same `slack`.
    pub(crate) fn place(&self, f: FaceRef, uv: Point2, slack: f64) -> Result<Place, Failure> {
        let body = &self.ops[f.op];
        match self.many.get(&f) {
            Some(index) => index
                .get_or_init(|| FaceIndex::new(body, f.face))
                .place(body, uv, slack),
            None => point_in_face_near(body, f.face, uv, slack),
        }
    }

    /// Face `f` as the pair intersections take one.
    pub(crate) fn face(&self, f: FaceRef) -> (&'a Body, FaceId) {
        (&self.ops[f.op], f.face)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::table::{Scope, build_capped};
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean, place};
    use crate::geom::{Point3, Rigid, Surface, Vector3};
    use crate::intersect::inface::LOOPS_WALKED;
    use crate::intersect::point_in_face;
    use crate::name::OpKey;
    use crate::primitive;
    use crate::work::Meter;

    const ROW: usize = 8;

    fn plate() -> Body {
        primitive::block(OpKey(1), 8.0, 8.0, 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0
    }

    fn rod() -> Body {
        primitive::cylinder(OpKey(2), 0.3, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0
    }

    /// A row of rods through the plate at `y = row + 0.5`.
    fn tools(rod: &Body, row: usize) -> Vec<Tool<'_>> {
        (0..ROW)
            .map(|k| Tool {
                key: ToolKey((row * ROW + k) as u128 + 1),
                body: rod,
                place: Rigid::translation(Vector3::new(k as f64 + 0.5, row as f64 + 0.5, -0.25)),
            })
            .collect()
    }

    /// The face in the plane `z = 0.5`, by a point no side's plane holds.
    fn top(body: &Body) -> FaceId {
        body.faces()
            .find(|&f| {
                let s = &body.surfaces[body.faces[f].surface];
                matches!(s, Surface::Plane(_)) && s.distance(Point3::new(4.0, 4.0, 0.5)) < 1e-12
            })
            .unwrap()
    }

    /// Cut row by row, the plate's top gains loops each time, and each
    /// boolean's index is of the face as that boolean finds it: every
    /// row's holes are outside the face once cut and inside it before,
    /// and all points are placed as [`point_in_face`] places them, whose
    /// loops it reads once a face.
    #[test]
    fn each_boolean_indexes_the_loops_its_target_has() {
        let rod = rod();
        let mut body = plate();
        for row in 0..5 {
            let ops = [body];
            let f = FaceRef {
                op: 0,
                face: top(&ops[0]),
            };
            assert_eq!(ops[0].face_loops(f.face).count(), 1 + row * ROW);
            let places = Places::new(&ops, &[f]);
            assert_eq!(places.many.is_empty(), row < 3, "row {row}");
            let surface = &ops[0].surfaces[ops[0].faces[f.face].surface];
            let at = |x: f64, y: f64| {
                let (u, v) = surface.project(Point3::new(x, y, 0.5)).param;
                Point2::new(u, v)
            };
            for r in 0..ROW {
                for k in 0..ROW {
                    let (x, y) = (k as f64 + 0.5, r as f64 + 0.5);
                    let middle = places.place(f, at(x, y), 0.0).unwrap();
                    assert_eq!(middle == Place::Outside, r < row, "row {row}: {x}, {y}");
                    // The middle, the rim, either side of it, and beyond.
                    for d in [0.0, 0.3 - 1e-6, 0.3, 0.3 + 1e-6, 0.45] {
                        let uv = at(x + d, y);
                        assert_eq!(
                            places.place(f, uv, 0.0),
                            point_in_face(&ops[0], f.face, uv),
                            "row {row}: {x} + {d}, {y}"
                        );
                    }
                }
            }
            let before = LOOPS_WALKED.with(|n| n.get());
            for k in 0..50 {
                places
                    .place(f, at(0.1 + 0.15 * k as f64, 7.9), 0.0)
                    .unwrap();
            }
            let walked = LOOPS_WALKED.with(|n| n.get()) - before;
            assert_eq!(walked, if row < 3 { 50 } else { 0 }, "row {row}");
            body = boolean(
                OpKey(10 + row as u128),
                BooleanOp::Subtract,
                &ops[0],
                &tools(&rod, row),
            )
            .unwrap()
            .0;
        }
    }

    /// The table places all its points through the index: a row cut into
    /// a plate with holes reads fewer loops than the same row cut into
    /// the plate with none, whose faces are too small to index.
    #[test]
    fn the_table_reads_a_big_faces_loops_once() {
        let rod = rod();
        let bare = plate();
        let mut holed = bare.clone();
        for row in 0..4 {
            holed = boolean(
                OpKey(10 + row as u128),
                BooleanOp::Subtract,
                &holed,
                &tools(&rod, row),
            )
            .unwrap()
            .0;
        }
        // The count is a thread's own.
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let walked = |target: &Body| {
            let ops = place::operands(target, &tools(&rod, 6)).unwrap();
            one.install(|| {
                let before = LOOPS_WALKED.with(|n| n.get());
                // unmetered: a test, its fixtures small and bounded
                build_capped(&ops, Scope::Operands, None, None, None, &Meter::free()).unwrap();
                LOOPS_WALKED.with(|n| n.get()) - before
            })
        };
        let (bare, holed) = (walked(&bare), walked(&holed));
        assert!(holed + 2 * ROW <= bare + 2, "{holed} against {bare}");
    }
}
