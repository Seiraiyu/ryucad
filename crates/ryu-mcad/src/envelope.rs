//! The envelope (ryueda 9.C, design 1037): a board's shape as MCAD wants
//! it, written by `ryucad envelope` from a planar face and keepout
//! sketches, applied by `ryueda board envelope apply`. Every contour is in
//! the board's frame (the face's plane, its normal outwards), in
//! nanometres, y up.

use crate::pcba::{Contour, Fault, Frame, closed, contour, invalid, point, unit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KIND: &str = "ryu.envelope";
/// The newest format read: 2 when the document carries `thickness_nm`
/// (ryueda 20.A, #1380), else written at 1 so older readers keep
/// reading it.
pub const FORMAT: u64 = 2;

/// The format `d` is written at.
pub fn format_of(d: &Envelope) -> u64 {
    if d.thickness_nm.is_some() { 2 } else { 1 }
}

/// What made the document, so `ryucad envelope --again` makes it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// ryucad's project ID.
    pub project: String,
    pub part: String,
    /// As given: `working`, a Git revision, `label:<L>`.
    pub rev: String,
    /// The face's reference, as given.
    pub face: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_axis: Option<String>,
    /// Each `--keepout` argument, as given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keepouts: Vec<String>,
    /// The writer's version.
    pub ryucad: String,
}

/// A contour with its stable ID; `approximate_nm` when some edge was
/// flattened to lines within that distance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub id: String,
    pub contour: Contour,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate_nm: Option<i64>,
}

/// An inner loop that is one whole circle: ryueda drills it when it is at
/// most its preset's largest drill, else routes it as a cutout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Circle {
    pub id: String,
    pub at: [i64; 2],
    pub diameter_nm: i64,
}

/// The board sides a keepout keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    Top,
    Bottom,
    Both,
}

/// A keepout region: with `max_height_nm`, parts taller than it on its
/// side are kept out (`0` keeps out every part); without, placements are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keepout {
    pub id: String,
    pub contour: Contour,
    pub side: Sides,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate_nm: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub source: Source,
    /// The board frame's pose in the part's coordinates.
    pub frame: Frame,
    pub outline: Shape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<Shape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub circles: Vec<Circle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keepouts: Vec<Keepout>,
    /// The body's thickness behind the face along its normal, where the
    /// body is a straight slab under it (ryueda 20.A, #1380).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_nm: Option<i64>,
}

/// The document's canonical JSON, with `kind` and `format`.
pub fn to_text(d: &Envelope) -> String {
    let mut v = serde_json::to_value(d).expect("a document serialises");
    v["kind"] = KIND.into();
    v["format"] = format_of(d).into();
    ryu_doc::canonical::to_string(&v)
}

/// A document from its bytes, judged.
pub fn read(bytes: &[u8]) -> Result<Envelope, Fault> {
    let mut v: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| invalid("", &e.to_string()))?;
    if v.get("kind").and_then(|k| k.as_str()) != Some(KIND) {
        return Err(invalid("/kind", "not a ryu.envelope document"));
    }
    match v.get("format").and_then(|f| f.as_u64()) {
        Some(f) if f > FORMAT => return Err(Fault::TooNew(f)),
        Some(_) => {}
        None => return Err(invalid("/format", "no format")),
    }
    let o = v.as_object_mut().expect("an object, its kind read");
    o.remove("kind");
    o.remove("format");
    let d: Envelope = serde_json::from_value(v).map_err(|e| invalid("", &e.to_string()))?;
    judge(&d)?;
    Ok(d)
}

/// What serde can't say: bounded and closed contours, unique IDs,
/// positive diameters, heights not below 0, a unit quaternion.
pub fn judge(d: &Envelope) -> Result<(), Fault> {
    point(&d.frame.origin_nm, "/frame/origin_nm")?;
    unit(&d.frame)?;
    let mut ids = BTreeSet::new();
    let mut fresh = |id: &str, pointer: String| {
        if ids.insert(id.to_owned()) {
            Ok(())
        } else {
            Err(invalid(&pointer, "an ID another item has"))
        }
    };
    let shape = |s: &Shape, at: &str| -> Result<(), Fault> {
        contour(&s.contour, &format!("{at}/contour"))?;
        closed(&s.contour, &format!("{at}/contour"))
    };
    shape(&d.outline, "/outline")?;
    fresh(&d.outline.id, "/outline/id".into())?;
    for (i, c) in d.cutouts.iter().enumerate() {
        shape(c, &format!("/cutouts/{i}"))?;
        fresh(&c.id, format!("/cutouts/{i}/id"))?;
    }
    for (i, c) in d.circles.iter().enumerate() {
        point(&c.at, &format!("/circles/{i}/at"))?;
        if c.diameter_nm <= 0 || c.diameter_nm > 1_000_000_000_000 {
            return Err(invalid(
                &format!("/circles/{i}/diameter_nm"),
                "not a diameter",
            ));
        }
        fresh(&c.id, format!("/circles/{i}/id"))?;
    }
    for (i, k) in d.keepouts.iter().enumerate() {
        contour(&k.contour, &format!("/keepouts/{i}/contour"))?;
        closed(&k.contour, &format!("/keepouts/{i}/contour"))?;
        if k.max_height_nm
            .is_some_and(|h| !(0..=1_000_000_000_000).contains(&h))
        {
            return Err(invalid(
                &format!("/keepouts/{i}/max_height_nm"),
                "not a height",
            ));
        }
        fresh(&k.id, format!("/keepouts/{i}/id"))?;
    }
    if d.thickness_nm
        .is_some_and(|t| !(1..=1_000_000_000_000).contains(&t))
    {
        return Err(invalid("/thickness_nm", "not a thickness"));
    }
    Ok(())
}

/// Documents for tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;
    use crate::pcba::Edge;

    fn rect(x: i64, y: i64, w: i64, h: i64) -> Contour {
        Contour {
            start: [x, y],
            edges: vec![
                Edge::Line { to: [x + w, y] },
                Edge::Line { to: [x + w, y + h] },
                Edge::Line { to: [x, y + h] },
                Edge::Line { to: [x, y] },
            ],
        }
    }

    /// The buck's 32 by 26 mm board as an enclosure wants it: a 6 by 3 mm
    /// notch in its left edge, an 8 mm round cutout, four 3.2 mm mounting
    /// holes 3.5 mm in from the corners, and a 6 by 4 mm keepout on top
    /// for parts over 2 mm.
    pub fn plate() -> Envelope {
        let mm = 1_000_000;
        let outline = Contour {
            start: [0, 0],
            edges: vec![
                Edge::Line { to: [32 * mm, 0] },
                Edge::Line {
                    to: [32 * mm, 26 * mm],
                },
                Edge::Line { to: [0, 26 * mm] },
                Edge::Line { to: [0, 16 * mm] },
                Edge::Line {
                    to: [3 * mm, 16 * mm],
                },
                Edge::Line {
                    to: [3 * mm, 10 * mm],
                },
                Edge::Line { to: [0, 10 * mm] },
                Edge::Line { to: [0, 0] },
            ],
        };
        let round = Contour {
            start: [20 * mm, 13 * mm],
            edges: vec![
                Edge::Arc {
                    mid: [24 * mm, 17 * mm],
                    to: [28 * mm, 13 * mm],
                },
                Edge::Arc {
                    mid: [24 * mm, 9 * mm],
                    to: [20 * mm, 13 * mm],
                },
            ],
        };
        let at = |x: i64, y: i64, i: usize| Circle {
            id: format!("circle/{i}"),
            at: [x, y],
            diameter_nm: 3_200_000,
        };
        Envelope {
            source: Source {
                project: "0".repeat(32),
                part: "plate".into(),
                rev: "working".into(),
                face: "plate/b/top".into(),
                x_axis: None,
                keepouts: vec!["lid:top@2mm".into()],
                ryucad: "0.0.0".into(),
            },
            frame: Frame {
                origin_nm: [0; 3],
                rotation_q30: [1 << 30, 0, 0, 0],
            },
            outline: Shape {
                id: "loop/outline".into(),
                contour: outline,
                approximate_nm: None,
            },
            cutouts: vec![Shape {
                id: "loop/round".into(),
                contour: round,
                approximate_nm: None,
            }],
            circles: vec![
                at(3_500_000, 3_500_000, 0),
                at(28_500_000, 3_500_000, 1),
                at(28_500_000, 22_500_000, 2),
                at(3_500_000, 22_500_000, 3),
            ],
            keepouts: vec![Keepout {
                id: "keepout/lid/1".into(),
                contour: rect(13 * mm, 11 * mm, 6 * mm, 4 * mm),
                side: Sides::Top,
                max_height_nm: Some(2 * mm),
                approximate_nm: None,
            }],
            thickness_nm: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer(r: Result<Envelope, Fault>) -> String {
        match r {
            Err(Fault::Invalid { pointer, .. }) => pointer,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_plate_reads_back_as_written() {
        let d = testing::plate();
        let text = to_text(&d);
        assert!(ryu_doc::canonical::is_canonical(&text));
        assert!(text.contains("\"kind\": \"ryu.envelope\""), "{text}");
        assert!(text.contains("\"format\": 1"));
        let back = read(text.as_bytes()).unwrap();
        assert_eq!(back, d);
        assert_eq!(to_text(&back), text);
    }

    #[test]
    fn a_newer_format_is_too_new() {
        let text = to_text(&testing::plate()).replacen("\"format\": 1", "\"format\": 3", 1);
        assert!(matches!(read(text.as_bytes()), Err(Fault::TooNew(3))));
    }

    #[test]
    fn faults_say_where() {
        let mut d = testing::plate();
        d.outline.contour.edges.pop();
        assert_eq!(pointer(read(to_text(&d).as_bytes())), "/outline/contour");

        let mut d = testing::plate();
        d.circles[1].id = d.circles[0].id.clone();
        assert_eq!(pointer(read(to_text(&d).as_bytes())), "/circles/1/id");

        let mut d = testing::plate();
        d.circles[2].diameter_nm = 0;
        assert_eq!(
            pointer(read(to_text(&d).as_bytes())),
            "/circles/2/diameter_nm"
        );

        let mut d = testing::plate();
        d.keepouts[0].max_height_nm = Some(-1);
        assert_eq!(
            pointer(read(to_text(&d).as_bytes())),
            "/keepouts/0/max_height_nm"
        );

        let mut d = testing::plate();
        d.circles[0].at[1] = 500_000_000_001;
        assert_eq!(pointer(read(to_text(&d).as_bytes())), "/circles/0/at/1");

        let mut d = testing::plate();
        d.frame.rotation_q30 = [1 << 29, 0, 0, 0];
        assert_eq!(pointer(read(to_text(&d).as_bytes())), "/frame/rotation_q30");
    }

    #[test]
    fn a_pcba_is_not_an_envelope() {
        let text = crate::pcba::to_text(&crate::pcba::testing::two_parts());
        assert_eq!(pointer(read(text.as_bytes())), "/kind");
    }

    #[test]
    fn a_thickness_is_written_at_format_2_and_none_at_1() {
        let mut d = testing::plate();
        assert!(
            to_text(&d).contains("\"format\": 1"),
            "no thickness, format 1"
        );
        d.thickness_nm = Some(1_600_000);
        let t = to_text(&d);
        assert!(
            t.contains("\"format\": 2") && t.contains("\"thickness_nm\": 1600000"),
            "{t}"
        );
        assert_eq!(read(t.as_bytes()).unwrap(), d);
    }

    #[test]
    fn a_thickness_must_be_a_thickness() {
        for bad in [0, -1, 1_000_000_000_001] {
            let mut d = testing::plate();
            d.thickness_nm = Some(bad);
            match judge(&d) {
                Err(Fault::Invalid { pointer, .. }) => assert_eq!(pointer, "/thickness_nm"),
                other => panic!("{bad}: {other:?}"),
            }
        }
    }
}
