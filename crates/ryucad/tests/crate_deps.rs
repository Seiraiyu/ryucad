//! ryucad reads PCBA documents through `ryu-mcad` alone (ryueda 9.B,
//! design 1037): ryueda and its part data are never its dependencies.

#[test]
fn ryucad_reads_pcbas_through_ryu_mcad_alone() {
    let toml = include_str!("../Cargo.toml");
    let deps: Vec<&str> = toml
        .split("\n[dependencies]\n")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap()
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| !w.starts_with('#'))
        .collect();
    assert!(deps.contains(&"ryu-mcad"), "{deps:?}");
    for no in ["ryueda", "ryueda-parts"] {
        assert!(!deps.contains(&no), "{no} in {deps:?}");
    }
}
