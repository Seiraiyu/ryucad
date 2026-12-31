//! Holes as the app sees them: each part's `holes.list`, by face for
//! hover and the selection menu, by feature for the tree, and each
//! tapped hole's cosmetic thread as two dashed rings.

use serde_json::Value;
use std::collections::BTreeMap;

/// A tapped hole's rings: its axis, the ends' centres and the radius.
pub type RingAxis = ([f64; 3], [f64; 3], [f64; 3], f64);

#[derive(Clone, Debug, PartialEq)]
pub struct HoleRow {
    pub reference: String,
    pub spec: String,
    pub feature: String,
    pub faces: Vec<String>,
    pub ring: Option<RingAxis>,
}

/// A part's holes, at the revision they were listed at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoleTable {
    pub revision: String,
    pub rows: Vec<HoleRow>,
    by_face: BTreeMap<String, Vec<usize>>,
    /// Each cosmetic thread's feature (`p/t`), a face it is on, and its
    /// rings: at an internal thread's major diameter, an external one's
    /// minor.
    threads: Vec<(String, Option<String>, RingAxis)>,
}

fn point(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
    ])
}

impl HoleTable {
    /// From `holes.list`'s answer.
    pub fn from_list(v: &Value) -> HoleTable {
        let mut t = HoleTable::default();
        for r in v["holes"].as_array().into_iter().flatten() {
            let mut faces = Vec::new();
            for f in r["faces"].as_object().into_iter().flat_map(|o| o.values()) {
                match f {
                    Value::String(s) => faces.push(s.clone()),
                    Value::Array(a) => {
                        faces.extend(a.iter().filter_map(|x| x.as_str().map(str::to_owned)));
                    }
                    _ => {}
                }
            }
            let th = &r["thread"];
            let ring = (|| {
                Some((
                    point(&th["axis"])?,
                    point(&th["mouth"])?,
                    point(&th["end"])?,
                    th["major"].as_f64()? / 2.0,
                ))
            })();
            let i = t.rows.len();
            for f in &faces {
                let at = t.by_face.entry(f.clone()).or_default();
                if !at.contains(&i) {
                    at.push(i);
                }
            }
            t.rows.push(HoleRow {
                reference: r["ref"].as_str().unwrap_or_default().to_owned(),
                spec: r["spec"].as_str().unwrap_or_default().to_owned(),
                feature: r["feature"].as_str().unwrap_or_default().to_owned(),
                faces,
                ring,
            });
        }
        for c in v["threads"].as_array().into_iter().flatten() {
            let ring = (|| {
                let radius = if c["internal"].as_bool()? {
                    c["major"].as_f64()?
                } else {
                    c["minor"][0].as_f64()?
                } / 2.0;
                Some((
                    point(&c["axis"])?,
                    point(&c["mouth"])?,
                    point(&c["end"])?,
                    radius,
                ))
            })();
            if let Some(r) = ring {
                let feature = c["feature"].as_str().unwrap_or_default().to_owned();
                let face = c["faces"][0].as_str().map(str::to_owned);
                t.threads.push((feature, face, r));
            }
        }
        t
    }

    /// Every ring, labelled and with a face of its thread: the tapped
    /// holes', then the cosmetic threads'.
    fn labelled(&self) -> impl Iterator<Item = (&str, Option<&str>, RingAxis)> {
        let holes = (self.rows.iter())
            .filter_map(|r| Some((&*r.reference, r.faces.first().map(|f| &**f), r.ring?)));
        let threads = (self.threads.iter()).map(|(f, face, ring)| (&**f, face.as_deref(), *ring));
        holes.chain(threads)
    }

    /// Every ring: the tapped holes', then the cosmetic threads'.
    pub fn rings(&self) -> Vec<RingAxis> {
        self.labelled().map(|(_, _, r)| r).collect()
    }

    /// The first hole a face belongs to: what Select hole selects.
    pub fn by_face(&self, face: &str) -> Option<&HoleRow> {
        self.by_face
            .get(face)
            .and_then(|at| at.first())
            .map(|&i| &self.rows[i])
    }

    /// Every hole a face belongs to, in list order: more than one where
    /// holes share a wall (#1463).
    pub fn all_by_face(&self, face: &str) -> Vec<&HoleRow> {
        self.by_face
            .get(face)
            .into_iter()
            .flatten()
            .map(|&i| &self.rows[i])
            .collect()
    }

    /// How many holes a hole feature makes, its patterns' and mirrors'
    /// too.
    pub fn count(&self, feature: &str) -> usize {
        self.rows.iter().filter(|r| r.feature == feature).count()
    }

    /// Every face, once, of every hole of the features a face's holes
    /// belong to.
    pub fn siblings(&self, face: &str) -> Vec<String> {
        let features: Vec<&str> = self
            .all_by_face(face)
            .iter()
            .map(|r| r.feature.as_str())
            .collect();
        let mut out: Vec<String> = Vec::new();
        for r in self
            .rows
            .iter()
            .filter(|r| features.contains(&r.feature.as_str()))
        {
            for f in &r.faces {
                if !out.contains(f) {
                    out.push(f.clone());
                }
            }
        }
        out
    }
}

/// The hole a face reference (`<part>/<solid>/<face>`) is a face of, from
/// its part's listed holes.
pub fn hole<'a>(model: &'a crate::core::model::Model, face: &str) -> Option<&'a HoleRow> {
    let part = face.split('/').next()?;
    model.holes.get(part)?.by_face(face)
}

/// Every face of every hole the hole with `face` shares a feature with;
/// nothing for a face no hole has.
pub fn siblings(model: &crate::core::model::Model, face: &str) -> Vec<String> {
    let Some(part) = face.split('/').next() else {
        return Vec::new();
    };
    model
        .holes
        .get(part)
        .map(|t| t.siblings(face))
        .unwrap_or_default()
}

/// What hover says of a hole's face: each hole's spec and reference, a
/// line each.
pub fn line(model: &crate::core::model::Model, face: &str) -> Option<String> {
    let part = face.split('/').next()?;
    let rows = model.holes.get(part)?.all_by_face(face);
    (!rows.is_empty()).then(|| {
        rows.iter()
            .map(|h| format!("{} · {}", h.spec, h.reference))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// One ring: a closed polyline, dashed.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub hole: String,
    pub points: Vec<[f64; 3]>,
    pub dashed: bool,
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (l > 0.0 && l.is_finite()).then(|| a.map(|x| x / l))
}

/// A ring at each end of each tapped hole's thread, 64 segments each.
pub fn marks(t: &HoleTable) -> Vec<Ring> {
    marks_but(t, |_| false)
}

/// The rings of the threads the window draws, as renders draw them: those
/// of the parts it shows, less those of solids it hides. A part shown
/// before keeps its holes, so they come back with it (#2236).
pub fn drawn(model: &crate::core::model::Model) -> Vec<Ring> {
    let hidden = |face: &str| {
        !model.hidden.is_empty()
            && (face.rsplit_once('/')).is_some_and(|(solid, _)| model.hidden.contains(solid))
    };
    (model.shown().iter())
        .filter_map(|p| model.holes.get(*p))
        .flat_map(|t| marks_but(t, hidden))
        .collect()
}

/// [`marks`], less those of the threads on a face `leave` picks.
fn marks_but(t: &HoleTable, leave: impl Fn(&str) -> bool) -> Vec<Ring> {
    let mut out = Vec::new();
    for (label, face, (axis, mouth, end, radius)) in t.labelled() {
        if face.is_some_and(&leave) {
            continue;
        }
        let Some(n) = unit(axis) else {
            continue;
        };
        let seed = if n[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let Some(u) = unit(cross(n, seed)) else {
            continue;
        };
        let v = cross(n, u);
        for c in [mouth, end] {
            let points = (0..=64)
                .map(|i| {
                    let a = core::f64::consts::TAU * f64::from(i) / 64.0;
                    let (s, k) = ryu_math::sin_cos(a);
                    [0, 1, 2].map(|j| c[j] + radius * (k * u[j] + s * v[j]))
                })
                .collect();
            out.push(Ring {
                hole: label.to_owned(),
                points,
                dashed: true,
            });
        }
    }
    out
}

/// The window's thread rings ([`drawn`]) as bands, in the colour renders draw
/// them.
pub fn overlay(
    model: &crate::core::model::Model,
    pr: &crate::core::nav::Projector,
    size: [f64; 2],
    scale: f64,
) -> Vec<crate::core::sketch::Corner> {
    let mut out = Vec::new();
    let rings = drawn(model);
    crate::core::sketch::bands(
        rings
            .iter()
            .map(|r| (r.points.as_slice(), ryucad::render::THREAD, r.dashed)),
        pr,
        size,
        scale,
        crate::core::sketch::CURVE_WIDTH,
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> HoleTable {
        HoleTable::from_list(&json!({"holes": [
            {"ref": "p/h/p1", "spec": "M6x1.0-6H THRU", "feature": "h", "solid": "b",
             "faces": {"wall": "p/b/00aa"},
             "thread": {"designation": "M6x1.0-6H", "major": 0.006, "internal": true,
                        "axis": [0.0, 0.0, -1.0], "mouth": [0.0, 0.0, 0.012], "end": [0.0, 0.0, 0.0]}},
            {"ref": "p/row/h/p1/1", "spec": "M6x1.0-6H THRU", "feature": "h", "solid": "b",
             "pattern": {"feature": "row", "seed": "h", "instance": [1]},
             "faces": {"wall": ["p/b/00bb", "p/b/00cc"]}},
            {"ref": "p/c/p1", "spec": "DIA 6 THRU", "feature": "c", "solid": "b",
             "faces": {"wall": "p/b/00dd"}}
        ], "gone": []}))
    }

    #[test]
    fn holes_by_face_and_feature() {
        let t = table();
        assert_eq!(
            t.by_face("p/b/00cc").map(|r| r.reference.as_str()),
            Some("p/row/h/p1/1")
        );
        assert_eq!(t.count("h"), 2);
        assert_eq!(t.siblings("p/b/00aa"), ["p/b/00aa", "p/b/00bb", "p/b/00cc"]);
        assert!(t.by_face("p/b/00ee").is_none());
    }

    #[test]
    fn a_shared_wall_names_every_hole_on_it() {
        let t = HoleTable::from_list(&json!({"holes": [
            {"ref": "p/hb/c", "spec": "M6x1.0-6H 10 DEEP", "feature": "hb", "solid": "b",
             "faces": {"wall": ["p/b/00aa", "p/b/00bb"]}, "shared": ["p/ht/c"]},
            {"ref": "p/ht/c", "spec": "M6x1.0-6H THRU", "feature": "ht", "solid": "b",
             "faces": {"wall": ["p/b/00bb", "p/b/00cc"]}, "shared": ["p/hb/c"]}
        ], "gone": []}));
        // Select hole takes the first; every hole is named.
        assert_eq!(
            t.by_face("p/b/00bb").map(|r| r.reference.as_str()),
            Some("p/hb/c")
        );
        let all: Vec<&str> = t
            .all_by_face("p/b/00bb")
            .iter()
            .map(|r| r.reference.as_str())
            .collect();
        assert_eq!(all, ["p/hb/c", "p/ht/c"]);
        // Select siblings: every hole's, each face once.
        assert_eq!(t.siblings("p/b/00bb"), ["p/b/00aa", "p/b/00bb", "p/b/00cc"]);
        let mut m = crate::core::model::Model::default();
        m.holes.insert("p".into(), std::sync::Arc::new(t));
        assert_eq!(
            line(&m, "p/b/00bb").as_deref(),
            Some("M6x1.0-6H 10 DEEP · p/hb/c\nM6x1.0-6H THRU · p/ht/c")
        );
        assert_eq!(
            line(&m, "p/b/00aa").as_deref(),
            Some("M6x1.0-6H 10 DEEP · p/hb/c")
        );
    }

    #[test]
    fn a_holes_face_describes_its_spec_and_ref() {
        let mut m = crate::core::model::Model::default();
        m.holes.insert("p".into(), std::sync::Arc::new(table()));
        assert_eq!(
            line(&m, "p/b/00cc").as_deref(),
            Some("M6x1.0-6H THRU · p/row/h/p1/1")
        );
        assert_eq!(line(&m, "p/b/00ee"), None, "a face no hole has");
        assert_eq!(line(&m, "q/b/00aa"), None, "a part with no holes listed");
        assert_eq!(
            hole(&m, "p/b/00aa").map(|h| h.faces.clone()),
            Some(vec!["p/b/00aa".to_owned()])
        );
        assert_eq!(siblings(&m, "p/b/00dd"), ["p/b/00dd"]);
        assert_eq!(siblings(&m, "p/b/00bb").len(), 3);
        assert!(siblings(&m, "p/b/00ee").is_empty());
    }

    /// #2236: a part shown before keeps its holes, and its rings were
    /// drawn around whatever was shown next; a hidden solid's stayed too.
    #[test]
    fn only_what_is_shown_has_its_rings_drawn() {
        let mut m = crate::core::model::Model::default();
        for (part, solid) in [("p", "b"), ("plain", "b")] {
            m.apply_part(&json!({"part": part, "revision": "r", "features": [
                {"id": solid, "type": "box", "ok": true, "hash": "1"}],
                "solids": [{"solid": solid, "features": [solid], "hash": "1"}]}));
        }
        let shaft = json!({"holes": [], "threads": [{"feature": "p/t", "internal": false,
            "major": 0.010, "minor": [0.0084, 0.0084], "axis": [0.0, 0.0, -1.0],
            "mouth": [0.0, 0.0, 0.02], "end": [0.0, 0.0, 0.0], "faces": ["p/shaft/00aa"]}]});
        let mut t = table();
        t.threads = HoleTable::from_list(&shaft).threads;
        m.holes.insert("p".into(), std::sync::Arc::new(t));
        let camera = ryucad::view::frame(
            [-0.02; 3],
            [0.02; 3],
            ryucad::view::StandardView::Iso,
            ryucad::view::Projection::Orthographic { height: 1.0 },
        );
        let pr = crate::core::nav::Projector::new(&camera, 1.0, [0.0; 3], 0.05);
        let corners = |m: &crate::core::model::Model| overlay(m, &pr, [500.0, 500.0], 1.0).len();
        let all = corners(&m);
        assert!(all > 0, "with nothing in focus, both parts are shown");
        m.focus = Some("p".into());
        assert_eq!(corners(&m), all);
        m.focus = Some("plain".into());
        assert_eq!(corners(&m), 0, "another part's rings");
        // A tapped solid hidden: its shaft's rings stay, and the other way.
        m.focus = Some("p".into());
        m.hidden.insert("p/b".into());
        let shaft = corners(&m);
        assert!(shaft > 0 && shaft < all, "{shaft} of {all}");
        m.hidden = ["p/shaft".to_owned()].into();
        assert_eq!(corners(&m), all - shaft);
    }

    #[test]
    fn a_ring_at_each_end_of_each_thread() {
        let marks = marks(&table());
        assert_eq!(marks.len(), 2, "one thread, a ring at each end");
        for m in &marks {
            assert!(m.dashed);
            assert_eq!(m.points.len(), 65);
            for p in &m.points {
                let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
                assert!((r - 0.003).abs() < 1e-12, "a ring at the major diameter");
            }
        }
        assert_eq!(marks[0].points[0][2], 0.012);
        assert_eq!(marks[1].points[0][2], 0.0);
    }

    #[test]
    fn cosmetic_threads_give_rings_at_their_minor_diameter() {
        let t = HoleTable::from_list(&serde_json::json!({"holes": [], "threads": [{
            "feature": "p/t", "designation": "M10x1.5-6g", "internal": false,
            "major": 0.010, "minor": [0.008376, 0.008376],
            "axis": [0.0, 0.0, -1.0], "mouth": [0.04, 0.0, 0.02], "end": [0.04, 0.0, 0.008],
            "faces": ["p/shaft/00000000000000000000000000000001"]}]}));
        let rings = t.rings();
        assert_eq!(rings.len(), 1);
        assert!((rings[0].3 - 0.004188).abs() < 1e-12);
        let m = marks(&t);
        assert_eq!((m.len(), m[0].hole.as_str()), (2, "p/t"));
    }
}
