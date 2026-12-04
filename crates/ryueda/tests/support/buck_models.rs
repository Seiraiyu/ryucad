//! The buck's footprints with 3D models (ryueda 9.B): a copy of
//! `buck_parts::footprints()` with a STEP model on the inductor
//! (`box_2x2x1`), the regulator (`box_1x2x3`) and the capacitors
//! (`cyl_5x10`), from `tests/data/models/`. The buck's own sections hash
//! `buck_parts::footprints()` unchanged; only `board.buck.mcad`, ryueda's
//! mcad CLI test and ryucad's PCBA tests use this copy.

#![allow(dead_code)]

use super::buck_parts;
use std::path::Path;

/// Which model each footprint gets, by footprint ID.
const MODELS: &[(&str, &str)] = &[
    ("l_srn6045", "box_2x2x1"),
    ("hsop8_ep", "box_1x2x3"),
    ("c_0603", "cyl_5x10"),
    ("c_0805", "cyl_5x10"),
    ("c_1206", "cyl_5x10"),
];

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ryueda/tests/data/models")
            .join(format!("{name}.step")),
    )
    .unwrap()
}

/// The model files: their paths within the project, and their bytes.
pub fn models() -> Vec<(String, Vec<u8>)> {
    let mut names: Vec<&str> = MODELS.iter().map(|(_, m)| *m).collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|n| (format!("library/models/{n}.step"), bytes(n)))
        .collect()
}

/// `buck_parts::footprints()` with each modelled footprint's model.
pub fn footprints() -> Vec<(String, String)> {
    buck_parts::footprints()
        .into_iter()
        .map(|(path, text)| {
            let id = path
                .strip_prefix("library/footprints/")
                .and_then(|p| p.strip_suffix(".json"))
                .unwrap_or_default();
            let Some((_, m)) = MODELS.iter().find(|(f, _)| *f == id) else {
                return (path, text);
            };
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            let b3 = blake3::hash(&bytes(m)).to_hex().to_string();
            v["models"] = serde_json::json!([{"model": {"step": {"path": format!("library/models/{m}.step"), "blake3": b3}}}]);
            let mut out = ryueda::canonical::to_string(&v);
            if text.ends_with('\n') && !out.ends_with('\n') {
                out.push('\n');
            }
            (path, out)
        })
        .collect()
}
