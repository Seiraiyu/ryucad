//! The outline reader on a CFF face: Inter 4.1's OpenType build, a
//! test-only file (crates/ryu-draw/fonts/LICENSES.md).

use ryu_draw::font::layout::{Align, Spec, VAlign, at, layout};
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

#[test]
fn cubic_ink_bounds_hold_the_outline_and_no_more() {
    let f = Font::from_bytes(OTF).unwrap();
    for text in ["O", "Sg", "Cubic 8&g", "MERRY\nCHRISTMAS"] {
        let spec = Spec {
            text,
            height: Some(0.007),
            width: None,
            align: Align::Start,
            valign: VAlign::Baseline,
            at: [0.0, 0.0],
            angle: 0.3,
            spacing: 0.0,
            line_spacing: None,
        };
        let l = layout(&f, &spec).unwrap();
        let (lo, hi) = l.ink_bounds().unwrap();
        let (mut slo, mut shi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in l
            .glyphs
            .iter()
            .flat_map(|g| &g.contours)
            .flat_map(|c| &c.runs)
            .flat_map(|r| r.pieces())
        {
            // 4,000 samples a piece: at 1,000 a cubic's extremum between
            // samples lies up to 1e-9 m inside the exact bound.
            for k in 0..=4000 {
                let q = at(&p, f64::from(k) / 4000.0);
                for a in 0..2 {
                    assert!(q[a] >= lo[a] - 1e-15 && q[a] <= hi[a] + 1e-15, "{text}");
                    slo[a] = slo[a].min(q[a]);
                    shi[a] = shi[a].max(q[a]);
                }
            }
        }
        for a in 0..2 {
            assert!(
                slo[a] - lo[a] <= 1e-9 && hi[a] - shi[a] <= 1e-9,
                "{text}: tight {a} {:e} {:e}",
                slo[a] - lo[a],
                hi[a] - shi[a]
            );
        }
    }
}
