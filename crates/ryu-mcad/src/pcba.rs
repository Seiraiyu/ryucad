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
}
