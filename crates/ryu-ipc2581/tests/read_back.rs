//! What the writer writes reads back as written.

use ryu_ipc2581::doc::testing::{sw, two_layer};
use ryu_ipc2581::read;

#[test]
fn a_board_reads_back_feature_for_feature() {
    let b = two_layer();
    let t = ryu_ipc2581::write(&b, &sw()).unwrap();
    let got = read::read(&t).unwrap();
    assert_eq!(got.layers, ["top", "bottom", "d1"]);
    assert_eq!(
        got.components,
        [(
            "R1".to_owned(),
            "r0402".to_owned(),
            [1_000_000, 1_000_000],
            90_000,
            false
        )]
    );
    assert_eq!(got.nets["gnd"], [("R1".to_owned(), "1".to_owned())]);
    let top = &got.features["top"];
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].0.as_deref(), Some("gnd"));
    // The pad's contour, corner for corner, in nanometres: its start and
    // four steps back to it.
    assert_eq!(
        top[0].1,
        [vec![
            [700_000, 700_000],
            [1_300_000, 700_000],
            [1_300_000, 1_300_000],
            [700_000, 1_300_000],
            [700_000, 700_000]
        ]]
    );
    assert_eq!(
        got.holes["drill.pth"],
        [([5_000_000, 5_000_000], 300_000, "VIA".to_owned())]
    );
}

#[test]
fn a_bottom_part_reads_back_mirrored_at_its_rotation() {
    let mut b = two_layer();
    b.components[0].bottom = true;
    b.components[0].rotation_mdeg = 12_345;
    let got = read::read(&ryu_ipc2581::write(&b, &sw()).unwrap()).unwrap();
    assert_eq!((got.components[0].3, got.components[0].4), (12_345, true));
}
