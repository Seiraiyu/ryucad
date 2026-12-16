//! The bores a hole's drill is on (ryucad 46.B, #1463): a body's
//! internal cylinders coaxial with a drill and overlapping its span. A
//! hole place whose tool removes nothing because its drill is on a bore
//! of the size it takes threads that bore (it is claimed), and a face on
//! a hole's drill is that hole's in `holes.list`, whatever feature's
//! origin it carries.

use crate::rebuild::Built;
use ryukei::geom::{Point3, Surface, Vector3};
use ryukei::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use ryukei::topo::Sense;

/// A bore coaxial with a drill.
#[derive(Clone, Debug, PartialEq)]
pub struct Bore {
    /// The face's name.
    pub name: String,
    /// Metres.
    pub diameter: f64,
    /// Its extent along the drill's axis, metres from the mouth.
    pub span: (f64, f64),
}

/// How far a tapped hole's bore may stray from its class's range, each
/// way: `thread_size_mismatch`'s tolerance (0.1 mm).
pub const WIDEN: f64 = 1e-4;

/// The diameters, least and greatest in metres, of a bore a hole's drill
/// is on: a tapped hole's class's minor range with its drill, widened
/// 0.1 mm each way; one whose class gives no minor range (a project
/// thread with none, a tapered pipe thread), its drill widened so; any
/// other hole's drill, to the linear resolution.
pub fn takes(s: &crate::hole::derive::Sizes) -> [f64; 2] {
    let d = s.drill.si;
    match &s.thread {
        Some(t) => match (&t.minor, t.taper) {
            (Some([lo, hi]), None) => [lo.si.min(d) - WIDEN, hi.si.max(d) + WIDEN],
            _ => [d - WIDEN, d + WIDEN],
        },
        None => [d - LINEAR_RESOLUTION, d + LINEAR_RESOLUTION],
    }
}

/// One internal cylindrical face: its name, axis, radius and the
/// vertices of its loops.
struct Cylinder {
    name: String,
    origin: Point3,
    direction: Vector3,
    radius: f64,
    points: Vec<Point3>,
}

/// A body's internal cylindrical faces, read once for every drill asked
/// about.
pub struct Cylinders(Vec<Cylinder>);

impl Cylinders {
    pub fn of(b: &Built) -> Cylinders {
        let mut out = Vec::new();
        for f in b.body.faces() {
            let face = b.body.face(f).expect("a face of the body");
            // A cylinder's own normal points away from its axis: a face of
            // the same sense is a stud, never a bore.
            if face.sense == Sense::Forward {
                continue;
            }
            let surface = b.body.surface(face.surface);
            let (Some(Surface::Cylinder(k)), Some(frame)) =
                (surface, surface.and_then(Surface::frame))
            else {
                continue;
            };
            let mut points = Vec::new();
            for l in b.body.face_loops(f) {
                for fin in b.body.loop_fins(l) {
                    if let Some(v) = b.body.fin_start(fin).and_then(|v| b.body.vertex(v)) {
                        points.push(v.point);
                    }
                }
            }
            out.push(Cylinder {
                name: face.name.to_string(),
                origin: frame.origin(),
                direction: frame.z().get(),
                radius: k.radius(),
                points,
            });
        }
        Cylinders(out)
    }

    /// Every bore coaxial with the drill whose mouth is `at`, drilling
    /// along unit `axis`, that overlaps `(0, depth)` along it by more than
    /// the linear resolution, in the body's face order.
    pub fn coaxial(&self, at: Point3, axis: Vector3, depth: f64) -> Vec<Bore> {
        let mut out = Vec::new();
        for c in &self.0 {
            if c.direction.cross(axis).length() > ANGULAR_RESOLUTION {
                continue;
            }
            let d = c.origin - at;
            if (d - axis * d.dot(axis)).length() > LINEAR_RESOLUTION {
                continue;
            }
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in &c.points {
                let t = (*p - at).dot(axis);
                lo = lo.min(t);
                hi = hi.max(t);
            }
            if !(lo.is_finite() && hi.is_finite()) {
                continue;
            }
            let overlap = hi.min(depth) - lo.max(0.0);
            if overlap <= LINEAR_RESOLUTION {
                continue;
            }
            out.push(Bore {
                name: c.name.clone(),
                diameter: 2.0 * c.radius,
                span: (lo, hi),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hole::derive::derive;
    use crate::hole::derive::tests::hole;
    use serde_json::json;

    fn near(a: [f64; 2], b: [f64; 2]) {
        assert!(
            (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12,
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn what_a_drill_takes() {
        // M6x1-6H: its minor range 4.917 to 5.153 mm holds its 5 mm drill,
        // widened 0.1 mm each way.
        let h = hole(json!({"thread": {"standard": "iso_metric", "size": "M6"}}));
        near(takes(&derive(&h, None).unwrap()), [0.004817, 0.005253]);
        // A plain hole: its drill, to the resolution.
        let h = hole(json!({"diameter": "6.6 mm"}));
        let r = LINEAR_RESOLUTION;
        near(takes(&derive(&h, None).unwrap()), [0.0066 - r, 0.0066 + r]);
    }
    #[test]
    fn a_holes_depths() {
        let h = hole(json!({"diameter": "4 mm", "depth": {"blind": "6 mm"},
                            "bottom": {"drill": "90 deg"}}));
        let s = derive(&h, None).unwrap();
        let (shoulder, tip) = crate::hole::depths(&h, &s);
        assert!((shoulder - 0.006).abs() < 1e-15 && (tip - 0.008).abs() < 1e-12);
        // Through all: from its faces, so not a number here.
        let h = hole(json!({"diameter": "4 mm"}));
        let (shoulder, tip) = crate::hole::depths(&h, &derive(&h, None).unwrap());
        assert!(shoulder.is_nan() && tip.is_nan());
    }
}
