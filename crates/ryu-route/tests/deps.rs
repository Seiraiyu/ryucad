//! `ryu-route` builds on the engine only (design 1036): `ryu-board`,
//! `ryu-copper` and `ryu-math`, never a product, the kernel or an outside
//! crate; and nothing below it depends on it.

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
fn depends_on_the_engine_only() {
    let toml = include_str!("../Cargo.toml");
    assert_eq!(
        names(toml, "[dependencies]"),
        ["ryu-board", "ryu-copper", "ryu-math"]
    );
}

#[test]
fn nothing_below_it_depends_on_it() {
    for (name, toml) in [
        ("ryu-board", include_str!("../../ryu-board/Cargo.toml")),
        ("ryu-copper", include_str!("../../ryu-copper/Cargo.toml")),
        ("ryu-math", include_str!("../../ryu-math/Cargo.toml")),
        ("ryu-doc", include_str!("../../ryu-doc/Cargo.toml")),
        ("ryu-session", include_str!("../../ryu-session/Cargo.toml")),
        ("ryukei", include_str!("../../ryukei/Cargo.toml")),
        ("ryucad", include_str!("../../ryucad/Cargo.toml")),
    ] {
        assert!(!toml.contains("ryu-route"), "{name} depends on ryu-route");
    }
}
