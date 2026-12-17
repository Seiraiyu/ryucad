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

/// One internal cylindrical face: its place, name, axis, radius and the
/// vertices of its loops.
struct Cylinder {
    /// Its place in the body's face order.
    index: usize,
    name: String,
    origin: Point3,
    direction: Vector3,
    radius: f64,
    points: Vec<Point3>,
}

/// A body's internal cylindrical faces, read once for every drill asked
/// about, sorted by [`foot`]'s x so that a drill tests only the few whose
/// axis lines pass near its own.
pub struct Cylinders(Vec<(f64, Cylinder)>);

/// Where the line through `p` along unit `u` comes closest to the origin.
/// Coaxial lines share it to within the resolutions times the size box
/// (about 2e-8 m), whichever way they point.
fn foot(p: Point3, u: Vector3) -> Point3 {
    let v = p - Point3::ORIGIN;
    p - u * v.dot(u)
}

/// How far apart two coaxial lines' [`foot`]s may be: fifty times what the
/// resolutions allow, so the index never drops a bore the exact test
/// would keep.
const NEAR: f64 = 1e-6;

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
            let (origin, direction) = (frame.origin(), frame.z().get());
            out.push((
                foot(origin, direction).x,
                Cylinder {
                    index: out.len(),
                    name: face.name.to_string(),
                    origin,
                    direction,
                    radius: k.radius(),
                    points,
                },
            ));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        Cylinders(out)
    }

    /// Every bore coaxial with the drill whose mouth is `at`, drilling
    /// along unit `axis`, that overlaps `(0, depth)` along it by more than
    /// the linear resolution, in the body's face order.
    pub fn coaxial(&self, at: Point3, axis: Vector3, depth: f64) -> Vec<Bore> {
        let mut out = Vec::new();
        let x = foot(at, axis).x;
        let from = self.0.partition_point(|(k, _)| *k < x - NEAR);
        let to = self.0.partition_point(|(k, _)| *k <= x + NEAR);
        let mut near: Vec<&Cylinder> = self.0[from..to].iter().map(|(_, c)| c).collect();
        // Answered in the body's face order, as before the index.
        near.sort_by_key(|c| c.index);
        for c in near {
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

/// A hole's warnings after its tools were applied, sorted (#1463): a
/// place whose tool removed nothing (`feature_no_effect` naming its
/// `point` and `target`) while its drill is on a bore of that target it
/// takes threads the bore. Its warning goes and its key is returned
/// (claimed). One whose drill is only in bores wider than it takes keeps
/// its warning with `reason: bore_too_large`, the narrowest such bore's
/// `diameter_m` and the `range_m` it takes. `lines` are the places'
/// keys, mouths and unit drilling directions; `depth` how deep the drill
/// reaches (its tip, or infinity for through and up-to holes).
pub fn claim(
    warnings: Vec<serde_json::Value>,
    targets: &[(&crate::doc::id::Id, &Built)],
    lines: &[(crate::doc::id::Id, Point3, Vector3)],
    depth: f64,
    s: &crate::hole::derive::Sizes,
) -> (Vec<serde_json::Value>, Vec<crate::doc::id::Id>) {
    use serde_json::json;
    let [lo, hi] = takes(s);
    let mut kept = Vec::with_capacity(warnings.len());
    let mut claimed = Vec::new();
    for mut w in warnings {
        let place = (w["code"] == "feature_no_effect")
            .then(|| Some((w["point"].as_str()?, w["target"].as_str()?)))
            .flatten();
        let line = place.and_then(|(p, _)| lines.iter().find(|(k, ..)| k.as_str() == p));
        let body = place.and_then(|(_, t)| targets.iter().find(|(id, _)| id.as_str() == t));
        let (Some((key, at, down)), Some((_, b))) = (line, body) else {
            kept.push(w);
            continue;
        };
        let bores = Cylinders::of(b).coaxial(*at, *down, depth);
        if bores.iter().any(|x| (lo..=hi).contains(&x.diameter)) {
            claimed.push(key.clone());
            continue;
        }
        if let Some(x) = bores
            .iter()
            .filter(|x| x.diameter > hi)
            .min_by(|a, b| a.diameter.total_cmp(&b.diameter))
        {
            let mm = |v: f64| crate::measure::number(v * 1e3);
            let message = format!(
                "{} (its drill is in a bore {} mm across, wider than the {} to {} mm it takes)",
                w["message"].as_str().unwrap_or_default(),
                mm(x.diameter),
                mm(lo),
                mm(hi)
            );
            w["reason"] = json!("bore_too_large");
            w["diameter_m"] = json!(x.diameter);
            w["range_m"] = json!([lo, hi]);
            w["message"] = json!(message);
        }
        kept.push(w);
    }
    (kept, claimed)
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
