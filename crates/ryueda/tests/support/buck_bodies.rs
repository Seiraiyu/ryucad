//! The buck's parts with bodies (ryueda 9.D, the enclosure round): a copy
//! of `buck_parts::footprints()` in which every footprint has its
//! `height_nm` and a box model sized to its part, from
//! `tests/data/models/body_*.step` (written by ryucad's `pcba_models.rs`).
//! Each box has its corner at its origin, so the model's offset centres
//! it on the body's middle. Every box stays inside its footprint's
//! courtyard, so a board DRC finds clean has no overlapping models. The
//! test point is a bare pad, 0.1 mm high, with no model. 9.B's
//! `buck_models.rs` placeholders stay for `board.buck.mcad`.

#![allow(dead_code)]

use super::buck_parts;
use std::path::Path;

/// A footprint's body: its ID, its model's stem (none for a bare pad),
/// the box's size (x, y, z) in µm, and the middle of the body in the
/// footprint's frame (x, y) in µm.
type Body = (&'static str, Option<&'static str>, [i64; 3], [i64; 2]);

const BODIES: &[Body] = &[
    ("r_0603", Some("body_r0603"), [1_600, 800, 500], [0, 0]),
    ("c_0603", Some("body_c0603"), [1_600, 800, 800], [0, 0]),
    ("c_0805", Some("body_c0805"), [2_000, 1_250, 1_250], [0, 0]),
    ("c_1206", Some("body_c1206"), [3_200, 1_600, 1_600], [0, 0]),
    (
        "l_srn6045",
        Some("body_l6045"),
        [6_000, 5_000, 4_500],
        [0, 0],
    ),
    ("d_sma", Some("body_sma"), [4_300, 2_200, 2_300], [0, 0]),
    ("tp_d1_5", None, [0, 0, 100], [0, 0]),
    (
        "pinheader_1x02",
        Some("body_hdr1x2"),
        [2_200, 4_740, 8_500],
        [0, -1_270],
    ),
    (
        "hsop8_ep",
        Some("body_hsop8"),
        [3_900, 4_900, 1_700],
        [0, 0],
    ),
];

fn bytes(stem: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/models")
            .join(format!("{stem}.step")),
    )
    .unwrap()
}

/// The model files: their paths within the project, and their bytes.
pub fn models() -> Vec<(String, Vec<u8>)> {
    BODIES
        .iter()
        .filter_map(|(_, m, _, _)| *m)
        .map(|m| (format!("library/models/{m}.step"), bytes(m)))
        .collect()
}

/// `buck_parts::footprints()`, each with its height and its body.
pub fn footprints() -> Vec<(String, String)> {
    buck_parts::footprints()
        .into_iter()
        .map(|(path, text)| {
            let id = path
                .strip_prefix("library/footprints/")
                .and_then(|p| p.strip_suffix(".json"))
                .unwrap_or_default()
                .to_owned();
            let (_, model, size, mid) = BODIES
                .iter()
                .find(|(f, ..)| *f == id)
                .unwrap_or_else(|| panic!("{id} has no body"));
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            v["height_nm"] = serde_json::json!(size[2] * 1_000);
            if let Some(m) = model {
                let b3 = blake3::hash(&bytes(m)).to_hex().to_string();
                let offset = [
                    (mid[0] - size[0] / 2) * 1_000,
                    (mid[1] - size[1] / 2) * 1_000,
                    0,
                ];
                v["models"] = serde_json::json!([{
                    "model": {"step": {"path": format!("library/models/{m}.step"), "blake3": b3}},
                    "offset_nm": offset,
                }]);
            }
            let mut out = ryueda::canonical::to_string(&v);
            if text.ends_with('\n') && !out.ends_with('\n') {
                out.push('\n');
            }
            (path, out)
        })
        .collect()
}
