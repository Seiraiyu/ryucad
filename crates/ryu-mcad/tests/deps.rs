//! ryu-mcad is product-neutral: ryu-doc (and ryu-math beneath it) and
//! serde alone (design 1037).

#[test]
fn it_depends_on_ryu_doc_and_serde_alone() {
    let toml = include_str!("../Cargo.toml");
    let deps: Vec<&str> = toml
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(n, _)| n.trim()))
        .filter(|n| !n.is_empty() && !n.starts_with('#'))
        .collect();
    assert_eq!(deps, ["ryu-doc", "ryu-math", "serde", "serde_json"]);
}
