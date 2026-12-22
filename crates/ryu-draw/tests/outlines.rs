//! The outline reader on a CFF face: Inter 4.1's OpenType build, a
//! test-only file (crates/ryu-draw/fonts/LICENSES.md).

use ryu_draw::font::layout::{Align, Spec, VAlign, layout};
use ryu_draw::font::outline::{Font, Run};

const OTF: &[u8] = include_bytes!("data/Inter-Regular.otf");

#[test]
fn a_cff_face_lays_out_in_cubic_runs() {
    let f = Font::from_bytes(OTF).unwrap();
    assert!(f.cap_height() > 0.0);
    let o = f.contours(f.glyph('O').unwrap());
    assert!(
        o.iter()
            .flat_map(|c| &c.runs)
            .any(|r| matches!(r, Run::Spline { degree: 3, .. })),
        "CFF outlines are cubics"
    );
    let spec = Spec {
        text: "Cubic 8&g",
        height: Some(0.005),
        width: None,
        align: Align::Center,
        valign: VAlign::Middle,
        at: [0.01, 0.02],
        angle: 0.3,
        spacing: 0.0,
        line_spacing: None,
    };
    let l = layout(&f, &spec).unwrap();
    assert_eq!(l.glyphs.len(), 8);
    let (lo, hi) = l.ink_bounds().unwrap();
    assert!(lo[0] < 0.01 && hi[0] > 0.01);
}
