//! ryu-ipc2581 is product-neutral: ryu-board and an XML parser alone
//! (designs 1037, 1145).

#[test]
fn it_depends_on_ryu_board_and_roxmltree_alone() {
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
    assert_eq!(deps, ["ryu-board", "roxmltree"]);
}
