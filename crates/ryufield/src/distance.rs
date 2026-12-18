//! Fields from bodies (design 1480, "Fields from bodies"): the distance
//! to a triangle mesh, negative inside where the mesh is closed. The mesh
//! is the field's geometry: what it stands for (a B-rep body, some of its
//! faces) is within the caller's stated `error` of it, which ryufield
//! reports and never decides by.
//!
//! The interval over a box is the 1-Lipschitz bound about its centre,
//! `d(c) ± (r + ε)`; where that keeps clear of zero the box meets no
//! triangle, so its side is its centre's winding number's, exact
//! (`MeshTree::winding`, by `orient3d`), and the box's tape keeps it
//! ([`crate::tape::Choice::Side`]).

use crate::error::FieldError;
use crate::node::Aabb;
use ryukei::geom::Point3;
use ryukei::interval::Interval;
use ryukei::measure::MeshTree;

/// A bound on `MeshTree::nearest_point`'s rounding, relative to the
/// largest coordinate in play: its closest point is a convex combination
/// of a triangle's corners made in about a dozen operations (Ericson
/// 5.1.5), within `24u` of exact relative to that size, and its distance
/// a few `u` more (`u = 2^-53`). `2^-36` is over 4,000 times that.
pub const ROUND: f64 = 1.0 / (1u64 << 36) as f64;

/// Which side of a source a distance op gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Side {
    /// Negative inside, by the winding number at each point.
    Signed = 0,
    /// The distance itself, zero only on the mesh.
    Unsigned = 1,
    /// Signed, inside throughout: a cell proved it.
    Inside = 2,
    /// Signed, outside throughout: a cell proved it.
    Outside = 3,
}

/// A mesh a `distance` node measures to.
pub struct Source {
    tree: MeshTree,
    closed: bool,
    error: f64,
    key: [u8; 32],
    bounds: Aabb,
    /// The largest coordinate of the mesh's box, for [`ROUND`].
    size: f64,
}

impl core::fmt::Debug for Source {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Source({} triangles, closed {}, key {:02x}{:02x}..)",
            self.tree.triangles().len(),
            self.closed,
            self.key[0],
            self.key[1]
        )
    }
}

/// Two sources are the same field when their keys are.
impl PartialEq for Source {
    fn eq(&self, o: &Self) -> bool {
        self.key == o.key
    }
}

impl Source {
    /// `triangles` counterclockwise seen from outside when `closed`;
    /// `key` names them for caches (equal keys, equal meshes); `error`
    /// is the caller's bound between them and what they stand for.
    pub fn new(
        triangles: Vec<[Point3; 3]>,
        closed: bool,
        error: f64,
        key: [u8; 32],
    ) -> Result<Self, FieldError> {
        let finite = triangles
            .iter()
            .flatten()
            .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        if triangles.is_empty() || !finite {
            return Err(FieldError::InvalidNode {
                path: String::new(),
                reason: "a distance needs a mesh of finite triangles",
            });
        }
        let tree = MeshTree::new(triangles);
        let (lo, hi) = tree.bounds().expect("triangles");
        let bounds = Aabb {
            min: [lo.x, lo.y, lo.z],
            max: [hi.x, hi.y, hi.z],
        };
        let size = bounds
            .min
            .iter()
            .chain(&bounds.max)
            .fold(0.0f64, |m, x| m.max(x.abs()));
        Ok(Self {
            tree,
            closed,
            error,
            key,
            bounds,
            size,
        })
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn error(&self) -> f64 {
        self.error
    }

    pub fn key(&self) -> &[u8; 32] {
        &self.key
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    pub fn triangles(&self) -> usize {
        self.tree.triangles().len()
    }

    fn nearest(&self, p: [f64; 3]) -> f64 {
        self.tree
            .nearest_point(Point3::new(p[0], p[1], p[2]))
            .map_or(f64::INFINITY, |n| n.0)
    }

    /// `ε` at `p`: [`ROUND`] of the largest coordinate in play.
    fn round(&self, p: [f64; 3]) -> f64 {
        ROUND * p.iter().fold(self.size, |m, x| m.max(x.abs()))
    }

    /// Inside by the winding number: `None` on a triangle, or where
    /// every ray grazes an edge.
    fn inside(&self, p: [f64; 3]) -> Option<bool> {
        self.tree
            .winding(Point3::new(p[0], p[1], p[2]))
            .map(|w| w > 0)
    }

    /// The field at `p`, in f64: the same bits on every platform.
    pub fn point(&self, side: Side, p: [f64; 3]) -> f64 {
        let d = self.nearest(p);
        match side {
            Side::Unsigned | Side::Outside => d,
            Side::Inside => -d,
            Side::Signed => match self.inside(p) {
                Some(true) => -d,
                Some(false) => d,
                None => 0.0,
            },
        }
    }

    /// An interval holding the field at every point of the box `b`, and
    /// the side the box proved when it proved one.
    pub fn interval(&self, side: Side, b: [Interval; 3]) -> (Interval, Option<Side>) {
        let c = [0, 1, 2].map(|a| b[a].lo() + (b[a].hi() - b[a].lo()) / 2.0);
        // Each half-width from the rounded centre to the farther side, so
        // every point of the box is within `r` of `c`; rounded up.
        let h = [0, 1, 2].map(|a| (b[a].hi() - c[a]).max(c[a] - b[a].lo()));
        let up = 1.0 + 4.0 * f64::EPSILON;
        let r = ryukei::math::sqrt(h[0] * h[0] + h[1] * h[1] + h[2] * h[2]) * up;
        let d = self.nearest(c);
        let w = r + self.round(c);
        let iv = |lo: f64, hi: f64| Interval::new(lo, hi).expect("lo <= hi");
        match side {
            Side::Unsigned => (iv((d - w).max(0.0), d + w), None),
            Side::Outside => (iv(d - w, d + w), None),
            Side::Inside => (iv(-d - w, -d + w), None),
            Side::Signed if d > w => match self.inside(c) {
                Some(true) => (iv(-d - w, -d + w), Some(Side::Inside)),
                Some(false) => (iv(d - w, d + w), Some(Side::Outside)),
                None => (iv(-d - w, d + w), None),
            },
            Side::Signed => (iv(-d - w, d + w), None),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The unit cube `[0, 1]^3`, counterclockwise from outside.
    pub(crate) fn cube(at: [f64; 3], s: f64) -> Vec<[Point3; 3]> {
        let p = |i: usize| {
            Point3::new(
                at[0] + s * (i & 1) as f64,
                at[1] + s * ((i >> 1) & 1) as f64,
                at[2] + s * ((i >> 2) & 1) as f64,
            )
        };
        // Each face as two triangles, outward by the right hand.
        let quads = [
            [0, 2, 3, 1], // -z
            [4, 5, 7, 6], // +z
            [0, 1, 5, 4], // -y
            [2, 6, 7, 3], // +y
            [0, 4, 6, 2], // -x
            [1, 3, 7, 5], // +x
        ];
        quads
            .iter()
            .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
            .collect()
    }

    pub(crate) fn cube_source(at: [f64; 3], s: f64, closed: bool) -> Source {
        let mut key = [0u8; 32];
        key[..8].copy_from_slice(&at[0].to_bits().to_le_bytes());
        key[8..16].copy_from_slice(&s.to_bits().to_le_bytes());
        key[16] = u8::from(closed);
        Source::new(cube(at, s), closed, 0.0, key).unwrap()
    }

    #[test]
    fn a_cube_is_its_own_distance() {
        let s = cube_source([0.0; 3], 1.0, true);
        assert_eq!(s.point(Side::Signed, [0.5, 0.5, 0.25]), -0.25);
        assert_eq!(s.point(Side::Signed, [0.5, 0.5, 3.0]), 2.0);
        assert_eq!(s.point(Side::Unsigned, [0.5, 0.5, 0.25]), 0.25);
        assert_eq!(s.point(Side::Inside, [0.5, 0.5, 0.25]), -0.25);
        // On the mesh, the sign is no side's.
        assert_eq!(s.point(Side::Signed, [0.5, 0.5, 1.0]), 0.0);
    }

    /// Over seeded boxes of every size, the interval holds the point
    /// values sampled in the box, and a proved side is every sample's.
    #[test]
    fn intervals_hold_their_samples_and_proved_sides_hold() {
        let s = cube_source([-0.5; 3], 1.0, true);
        let mut seed = 0x6469_7374u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut proved = 0;
        for _ in 0..4000 {
            let w = next() * next() * 2.0;
            let lo = [0, 1, 2].map(|_| next() * 3.0 - 1.5);
            let b = lo.map(|l| Interval::new(l, l + w).unwrap());
            for side in [Side::Signed, Side::Unsigned] {
                let (i, got) = s.interval(side, b);
                for _ in 0..8 {
                    let q = [0, 1, 2].map(|a| (lo[a] + w * next()).min(b[a].hi()));
                    let v = s.point(side, q);
                    assert!(i.contains(v), "{side:?} {q:?}: {v} not in {i:?}");
                    match got {
                        Some(Side::Inside) => assert!(v <= 0.0),
                        Some(Side::Outside) => assert!(v >= 0.0),
                        _ => {}
                    }
                    if let Some(k) = got {
                        assert_eq!(s.point(k, q), v, "the side gives the same bits");
                        proved += 1;
                    }
                }
            }
        }
        assert!(proved > 1000, "{proved}");
    }

    #[test]
    fn a_source_needs_triangles() {
        assert!(Source::new(Vec::new(), true, 0.0, [0; 32]).is_err());
        let nan = vec![[Point3::new(f64::NAN, 0.0, 0.0); 3]];
        assert!(Source::new(nan, false, 0.0, [0; 32]).is_err());
    }
}
