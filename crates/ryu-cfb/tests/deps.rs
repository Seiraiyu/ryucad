//! ryu-cfb is product-neutral and depends on nothing (design 1145).

#[test]
fn ryu_cfb_depends_on_nothing() {
    let toml = include_str!("../Cargo.toml");
    let deps = toml.split("[dependencies]").nth(1).unwrap_or("");
    let body = deps.split("\n[").next().unwrap_or("");
    assert!(
        body.lines()
            .all(|l| l.trim().is_empty() || l.trim().starts_with('#')),
        "ryu-cfb has dependencies: {body}"
    );
}
