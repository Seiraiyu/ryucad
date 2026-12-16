//! `ryu-name` is one value type that both the kernel and the file formats
//! use (ryucad 48). It depends on nothing, so a reader of files that
//! stores names never builds more than this.

#[test]
fn depends_on_nothing() {
    let toml = include_str!("../Cargo.toml");
    let mut inside = false;
    for line in toml.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.ends_with("dependencies]") && !line.contains("dev-");
            continue;
        }
        assert!(
            !inside || line.is_empty() || line.starts_with('#'),
            "ryu-name depends on {line}"
        );
    }
}
