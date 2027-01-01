//! Scratch (#2824): design 192's project written to `ZZ_DIR/p`.
use ryucad::bench::scale::{Spec, write};
#[test]
#[ignore = "scratch"]
fn zz_make() {
    let dir = std::path::PathBuf::from(std::env::var_os("ZZ_DIR").unwrap());
    let spec = Spec {
        races: false,
        ..Spec::parts(std::env::var("ZZ_PARTS").map_or(10_000, |n| n.parse().unwrap()))
    };
    write(&dir.join("p"), &spec, &[]);
}
