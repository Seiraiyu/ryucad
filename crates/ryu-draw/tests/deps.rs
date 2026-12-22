//! `ryu-draw` is product-neutral: it depends on no kernel, no product and,
//! by default, no `serde`, so every product's drawings can build on it.
//! Its one optional dependency is `serde_json`, behind the `json` feature
//! (ryueda 20.F: the item writer the daemons share).

/// The names in one `[section]` of the manifest, optional ones only if
/// `optional`, the others only if not.
fn names<'a>(toml: &'a str, section: &str, optional: bool) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == section;
            continue;
        }
        if inside
            && !line.is_empty()
            && !line.starts_with('#')
            && line.contains("optional = true") == optional
        {
            out.push(line.split(['=', ' ']).next().unwrap_or(""));
        }
    }
    out
}

#[test]
fn depends_on_the_math_the_pdf_crates_and_nothing_else() {
    let manifest = include_str!("../Cargo.toml");
    assert_eq!(
        names(manifest, "[dependencies]", false),
        [
            "ryu-math",
            "pdf-writer",
            "subsetter",
            "ttf-parser",
            "miniz_oxide",
            "blake3"
        ]
    );
    assert_eq!(
        names(manifest, "[dependencies]", true),
        ["serde_json"],
        "only the json feature's serde_json is optional"
    );
}
