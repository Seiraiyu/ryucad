//! The PCBA document (design 1037): a board's mechanical description as
//! ryueda writes it and ryucad imports it. Canonical JSON with `kind`
//! `ryu.pcba` and a `format`; lengths in nanometres, angles in
//! millidegrees, unknown fields refused.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KIND: &str = "ryu.pcba";
pub const FORMAT: u64 = 1;

/// A point in nanometres.
pub type Nm2 = [i64; 2];

/// A contour as ryueda's files write one: from `start`, lines and
/// three-point arcs, closed when the last `to` is `start`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contour {
    pub start: Nm2,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edge {
    Line { to: Nm2 },
    Arc { mid: Nm2, to: Nm2 },
}

/// Where the document came from: what `--check` compares, and what
/// ryucad's answers name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub project: String,
    pub board: String,
    pub name: String,
    pub board_revision: String,
    pub project_revision: String,
    pub libraries: BTreeMap<String, String>,
    pub ryueda: String,
}

/// What a hole belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleKind {
    Pad,
    Via,
    Hole,
}

/// A drilled hole: round, or a slot from `at` to `to`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hole {
    /// Stable across writes: `pad/<occ>/<pad>`, `via/<id>`, `hole/<id>`.
    pub key: String,
    pub at: Nm2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Nm2>,
    pub drill_nm: i64,
    pub plated: bool,
    pub kind: HoleKind,
}

/// The bare board.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bare {
    pub outline: Contour,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<Contour>,
    pub thickness_nm: i64,
    pub holes: Vec<Hole>,
    /// Whether the vias' holes are among `holes` (`--vias`).
    pub vias: bool,
}

/// Which face of the board a part is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Top,
    Bottom,
}

/// A model as the footprint names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelRef {
    /// `models/<blake3>.step` beside the document.
    Step { file: String, blake3: String },
    /// A ryucad project's part: `project` relative to the ryueda
    /// project's root, `rev` as ryucad's instances take it.
    Ryucad {
        project: String,
        part: String,
        rev: String,
    },
}

/// A model and the footprint's transform of it, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub model: ModelRef,
    pub offset_nm: [i64; 3],
    pub rotation_mdeg: [i64; 3],
    pub scale_ppm: [i64; 3],
}

/// A placed occurrence with its footprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub designator: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    pub footprint: String,
    pub at: Nm2,
    pub rotation_mdeg: i64,
    #[serde(default, skip_serializing_if = "is_top")]
    pub side: Side,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dnp: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Model>,
}

fn is_top(s: &Side) -> bool {
    *s == Side::Top
}

/// An occurrence left out, and why (`unplaced`, `footprint_unreadable`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftOut {
    pub occurrence: String,
    pub designator: String,
    pub why: String,
}

/// The board's placement in its mechanical parent (design 1037): an
/// origin in nanometres and a unit quaternion `[w, x, y, z]` in parts
/// per 2^30, exact integers. Written by 9.C, when an envelope set the
/// board's outline; absent, the identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub origin_nm: [i64; 3],
    pub rotation_q30: [i64; 4],
}

/// The PCBA document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pcba {
    pub source: Source,
    /// Absent: the board's own frame, its top face at z = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    pub board: Bare,
    /// By occurrence (`s1/u1`).
    pub parts: BTreeMap<String, Part>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
}

/// Why a document can't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A newer format than this build reads.
    TooNew(u64),
    /// Not a document, or one a rule here refuses, at its JSON pointer.
    Invalid { pointer: String, why: String },
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::TooNew(n) => write!(f, "format {n} is newer than this build reads ({FORMAT})"),
            Fault::Invalid { pointer, why } if pointer.is_empty() => write!(f, "{why}"),
            Fault::Invalid { pointer, why } => write!(f, "{pointer}: {why}"),
        }
    }
}

pub(crate) fn invalid(pointer: &str, why: &str) -> Fault {
    Fault::Invalid {
        pointer: pointer.to_owned(),
        why: why.to_owned(),
    }
}

/// A key as a JSON pointer's token (`~` and `/` escaped).
pub(crate) fn token(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

/// The document's canonical JSON, with `kind` and `format`.
pub fn to_text(d: &Pcba) -> String {
    let mut v = serde_json::to_value(d).expect("a document serialises");
    v["kind"] = KIND.into();
    v["format"] = FORMAT.into();
    ryu_doc::canonical::to_string(&v)
}

/// A document from its bytes, judged.
pub fn read(bytes: &[u8]) -> Result<Pcba, Fault> {
    let mut v: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| invalid("", &e.to_string()))?;
    if v.get("kind").and_then(|k| k.as_str()) != Some(KIND) {
        return Err(invalid("/kind", "not a ryu.pcba document"));
    }
    match v.get("format").and_then(|f| f.as_u64()) {
        Some(f) if f > FORMAT => return Err(Fault::TooNew(f)),
        Some(_) => {}
        None => return Err(invalid("/format", "no format")),
    }
    let o = v.as_object_mut().expect("an object, its kind read");
    o.remove("kind");
    o.remove("format");
    let d: Pcba = serde_json::from_value(v).map_err(|e| invalid("", &e.to_string()))?;
    judge(&d)?;
    Ok(d)
}

/// A frame's quaternion is a unit one, within its rounding.
pub(crate) fn unit(f: &Frame) -> Result<(), Fault> {
    let n: i128 = f
        .rotation_q30
        .iter()
        .map(|&q| i128::from(q) * i128::from(q))
        .sum();
    if (n - (1i128 << 60)).abs() > 1i128 << 31 {
        return Err(invalid("/frame/rotation_q30", "not a unit quaternion"));
    }
    Ok(())
}

/// What serde can't say: positive sizes, closed contours, model files
/// beside the document, a unit quaternion.
pub fn judge(d: &Pcba) -> Result<(), Fault> {
    bounded(d)?;
    if let Some(f) = &d.frame {
        unit(f)?;
    }
    if d.board.thickness_nm <= 0 {
        return Err(invalid("/board/thickness_nm", "not positive"));
    }
    closed(&d.board.outline, "/board/outline")?;
    for (i, c) in d.board.cutouts.iter().enumerate() {
        closed(c, &format!("/board/cutouts/{i}"))?;
    }
    for (i, h) in d.board.holes.iter().enumerate() {
        if h.drill_nm <= 0 {
            return Err(invalid(
                &format!("/board/holes/{i}/drill_nm"),
                "not positive",
            ));
        }
    }
    for (occ, p) in &d.parts {
        for (i, m) in p.models.iter().enumerate() {
            if let ModelRef::Step { file, .. } = &m.model {
                let ok = file.strip_prefix("models/").is_some_and(|f| {
                    f.ends_with(".step") && !f.contains(['/', '\\']) && !f.starts_with('.')
                });
                if !ok {
                    return Err(invalid(
                        &format!("/parts/{}/models/{i}/model/step/file", token(occ)),
                        "not models/<file>.step",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Every coordinate within ryukei's size box (±500 m) and every angle
/// within a turn either way, so no pose or blank arithmetic overflows.
const BOX_NM: i64 = 500_000_000_000;
const TURN_MDEG: i64 = 360_000;

fn within(v: i64, limit: i64, pointer: &str) -> Result<(), Fault> {
    if v.checked_abs().is_none_or(|a| a > limit) {
        return Err(invalid(
            pointer,
            if limit == TURN_MDEG {
                "an angle past a whole turn"
            } else {
                "outside ±500 m"
            },
        ));
    }
    Ok(())
}

pub(crate) fn point(p: &[i64], pointer: &str) -> Result<(), Fault> {
    for (i, v) in p.iter().enumerate() {
        within(*v, BOX_NM, &format!("{pointer}/{i}"))?;
    }
    Ok(())
}

pub(crate) fn contour(c: &Contour, pointer: &str) -> Result<(), Fault> {
    point(&c.start, &format!("{pointer}/start"))?;
    for (i, e) in c.edges.iter().enumerate() {
        match e {
            Edge::Line { to } => point(to, &format!("{pointer}/edges/{i}/to"))?,
            Edge::Arc { mid, to } => {
                point(mid, &format!("{pointer}/edges/{i}/mid"))?;
                point(to, &format!("{pointer}/edges/{i}/to"))?;
            }
        }
    }
    Ok(())
}

fn bounded(d: &Pcba) -> Result<(), Fault> {
    if let Some(f) = &d.frame {
        point(&f.origin_nm, "/frame/origin_nm")?;
    }
    within(d.board.thickness_nm, BOX_NM, "/board/thickness_nm")?;
    contour(&d.board.outline, "/board/outline")?;
    for (i, c) in d.board.cutouts.iter().enumerate() {
        contour(c, &format!("/board/cutouts/{i}"))?;
    }
    for (i, h) in d.board.holes.iter().enumerate() {
        point(&h.at, &format!("/board/holes/{i}/at"))?;
        if let Some(to) = &h.to {
            point(to, &format!("/board/holes/{i}/to"))?;
        }
        within(h.drill_nm, BOX_NM, &format!("/board/holes/{i}/drill_nm"))?;
    }
    for (occ, p) in &d.parts {
        let at = format!("/parts/{}", token(occ));
        point(&p.at, &format!("{at}/at"))?;
        within(p.rotation_mdeg, TURN_MDEG, &format!("{at}/rotation_mdeg"))?;
        for (i, m) in p.models.iter().enumerate() {
            point(&m.offset_nm, &format!("{at}/models/{i}/offset_nm"))?;
            for (k, r) in m.rotation_mdeg.iter().enumerate() {
                within(*r, TURN_MDEG, &format!("{at}/models/{i}/rotation_mdeg/{k}"))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn closed(c: &Contour, pointer: &str) -> Result<(), Fault> {
    let last = c.edges.last().map(|e| match e {
        Edge::Line { to } | Edge::Arc { to, .. } => *to,
    });
    if last != Some(c.start) {
        return Err(invalid(
            pointer,
            "not closed: the last edge doesn't end at the start",
        ));
    }
    Ok(())
}

/// Documents for tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;

    fn rect(w: i64, h: i64) -> Contour {
        Contour {
            start: [0, 0],
            edges: vec![
                Edge::Line { to: [w, 0] },
                Edge::Line { to: [w, h] },
                Edge::Line { to: [0, h] },
                Edge::Line { to: [0, 0] },
            ],
        }
    }

    /// A 20 by 10 mm board 1.6 mm thick with one via's hole: U1 on top
    /// at (5, 5) mm, its STEP model turned a quarter about z and raised
    /// 0.1 mm; R1 on the bottom at (15, 5) mm with no model.
    pub fn two_parts() -> Pcba {
        let mut parts = BTreeMap::new();
        parts.insert(
            "s1/u1".to_owned(),
            Part {
                designator: "U1".into(),
                value: "TPS54331".into(),
                footprint: "lib/self/footprint/soic8".into(),
                at: [5_000_000, 5_000_000],
                rotation_mdeg: 0,
                side: Side::Top,
                dnp: false,
                models: vec![Model {
                    model: ModelRef::Step {
                        file: "models/box_1x2x3.step".into(),
                        blake3: "00".repeat(32),
                    },
                    offset_nm: [0, 0, 100_000],
                    rotation_mdeg: [0, 0, 90_000],
                    scale_ppm: [1_000_000; 3],
                }],
            },
        );
        parts.insert(
            "r1".to_owned(),
            Part {
                designator: "R1".into(),
                value: "10k".into(),
                footprint: "lib/self/footprint/r0402".into(),
                at: [15_000_000, 5_000_000],
                rotation_mdeg: 0,
                side: Side::Bottom,
                dnp: false,
                models: vec![],
            },
        );
        Pcba {
            source: Source {
                project: "0123456789abcdef0123456789abcdef".into(),
                board: "b".into(),
                name: "two".into(),
                board_revision: "br".into(),
                project_revision: "pr".into(),
                libraries: BTreeMap::new(),
                ryueda: "0.0.0".into(),
            },
            frame: None,
            board: Bare {
                outline: rect(20_000_000, 10_000_000),
                cutouts: vec![],
                thickness_nm: 1_600_000,
                holes: vec![Hole {
                    key: "via/v1".into(),
                    at: [10_000_000, 5_000_000],
                    to: None,
                    drill_nm: 300_000,
                    plated: true,
                    kind: HoleKind::Via,
                }],
                vias: true,
            },
            parts,
            left_out: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_reads_back_as_written() {
        let d = testing::two_parts();
        let text = serde_json::to_string(&d).unwrap();
        let back: Pcba = serde_json::from_str(&text).unwrap();
        assert_eq!(back, d);
        let mut framed = d.clone();
        framed.frame = Some(Frame {
            origin_nm: [1, 2, 3],
            rotation_q30: [1 << 30, 0, 0, 0],
        });
        let text = serde_json::to_string(&framed).unwrap();
        assert!(text.contains("\"frame\""));
        assert_eq!(serde_json::from_str::<Pcba>(&text).unwrap(), framed);
        assert!(!serde_json::to_string(&d).unwrap().contains("\"frame\""));
    }

    #[test]
    fn canonical_bytes_carry_kind_and_format_and_read_back() {
        let d = testing::two_parts();
        let text = to_text(&d);
        assert!(text.starts_with('{'));
        assert!(text.contains("\"kind\": \"ryu.pcba\""), "{text}");
        assert!(text.contains("\"format\": 1"));
        assert!(ryu_doc::canonical::is_canonical(&text));
        assert_eq!(read(text.as_bytes()).unwrap(), d);
        assert_eq!(to_text(&read(text.as_bytes()).unwrap()), text, "canonical");
    }

    fn mutated(f: &dyn Fn(&mut serde_json::Value)) -> Fault {
        let mut v: serde_json::Value =
            serde_json::from_str(&to_text(&testing::two_parts())).unwrap();
        f(&mut v);
        read(v.to_string().as_bytes()).unwrap_err()
    }

    fn at(f: Fault) -> String {
        match f {
            Fault::Invalid { pointer, .. } => pointer,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn coordinates_and_angles_past_their_bounds_are_refused_where_they_are() {
        let mut d = testing::two_parts();
        d.parts.get_mut("s1/u1").unwrap().models[0].rotation_mdeg[0] = i64::MIN;
        match read(to_text(&d).as_bytes()) {
            Err(Fault::Invalid { pointer, .. }) => {
                assert_eq!(pointer, "/parts/s1~1u1/models/0/rotation_mdeg/0")
            }
            other => panic!("{other:?}"),
        }
        let mut d = testing::two_parts();
        d.board.holes[0].at[1] = 500_000_000_001;
        match read(to_text(&d).as_bytes()) {
            Err(Fault::Invalid { pointer, .. }) => assert_eq!(pointer, "/board/holes/0/at/1"),
            other => panic!("{other:?}"),
        }
        let mut d = testing::two_parts();
        d.parts.get_mut("r1").unwrap().rotation_mdeg = -360_000;
        assert!(
            read(to_text(&d).as_bytes()).is_ok(),
            "a whole turn either way is fine"
        );
    }

    #[test]
    fn faults_say_where() {
        assert_eq!(mutated(&|v| v["format"] = 2.into()), Fault::TooNew(2));
        assert_eq!(
            mutated(&|v| v["kind"] = "x".into()),
            Fault::Invalid {
                pointer: "/kind".into(),
                why: "not a ryu.pcba document".into()
            }
        );
        assert_eq!(
            at(mutated(&|v| v["board"]["thickness_nm"] = 0.into())),
            "/board/thickness_nm"
        );
        assert_eq!(
            at(mutated(
                &|v| v["board"]["outline"]["edges"] = serde_json::json!([])
            )),
            "/board/outline"
        );
        assert_eq!(
            at(mutated(
                &|v| v["board"]["holes"][0]["drill_nm"] = (-1).into()
            )),
            "/board/holes/0/drill_nm"
        );
        assert_eq!(
            at(mutated(
                &|v| v["parts"]["s1/u1"]["models"][0]["model"]["step"]["file"] = "../x.step".into()
            )),
            "/parts/s1~1u1/models/0/model/step/file"
        );
        assert_eq!(
            at(mutated(
                &|v| v["frame"] =
                    serde_json::json!({"origin_nm": [0, 0, 0], "rotation_q30": [1, 0, 0, 0]})
            )),
            "/frame/rotation_q30"
        );
        assert!(matches!(read(b"{"), Err(Fault::Invalid { .. })));
        assert!(matches!(
            mutated(&|v| v["extra"] = 1.into()),
            Fault::Invalid { .. }
        ));
    }

    #[test]
    fn a_unit_quaternion_frame_reads() {
        let mut d = testing::two_parts();
        // A quarter turn about z: w = z = 2^30 / sqrt 2, rounded.
        d.frame = Some(Frame {
            origin_nm: [1_000_000, 0, 0],
            rotation_q30: [759_250_125, 0, 0, 759_250_125],
        });
        assert_eq!(read(to_text(&d).as_bytes()).unwrap(), d);
    }
}
