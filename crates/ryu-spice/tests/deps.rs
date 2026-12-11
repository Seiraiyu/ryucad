//! `ryu-spice` (design 1144) is product-neutral: it depends on
//! `ryu-math` and `rayon` alone, never a product, the kernel, `ryu-doc`,
//! `ryu-session` or `serde`; and nothing below ryueda depends on it.

fn names<'a>(toml: &'a str, section: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == section;
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            out.push(line.split(['=', ' ']).next().unwrap_or(""));
        }
    }
    out
}

#[test]
fn depends_on_nothing_a_product_owns() {
    let toml = include_str!("../Cargo.toml");
    let deps = names(toml, "[dependencies]");
    for never in [
        "ryu-doc",
        "ryu-session",
        "serde",
        "serde_json",
        "ryukei",
        "ryucad",
        "ryueda",
        "ryudfm",
    ] {
        assert!(
            !deps.contains(&never),
            "ryu-spice must not depend on {never}"
        );
    }
}

#[test]
fn nothing_below_it_depends_on_it() {
    for (name, toml) in [
        ("ryu-math", include_str!("../../ryu-math/Cargo.toml")),
        ("ryu-board", include_str!("../../ryu-board/Cargo.toml")),
        ("ryu-doc", include_str!("../../ryu-doc/Cargo.toml")),
        ("ryu-session", include_str!("../../ryu-session/Cargo.toml")),
        ("ryukei", include_str!("../../ryukei/Cargo.toml")),
        ("ryucad", include_str!("../../ryucad/Cargo.toml")),
    ] {
        assert!(!toml.contains("ryu-spice"), "{name} depends on ryu-spice");
    }
}
