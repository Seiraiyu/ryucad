//! Fonts from bytes laid out with text from bytes (ryucad 55.A): every
//! answer is a typed refusal or a layout whose glyphs are closed, finite
//! and inside their ink bounds. Mode 0 reads the bytes as a font; mode 1
//! flips bytes of the bundled Inter at the fuzzer's offsets, which reach
//! far deeper into the reader. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_draw::font::layout::{Align, Spec, VAlign, layout};
use ryu_draw::font::outline::{Bundled, Font};

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let (mode, n) = (data[0] % 2, usize::from(data[1] % 32));
    let rest = &data[2..];
    let (text_bytes, font_bytes) = rest.split_at(n.min(rest.len()));
    let text = String::from_utf8_lossy(text_bytes);
    let owned: Vec<u8> = if mode == 0 {
        font_bytes.to_vec()
    } else {
        let mut b = Bundled::InterRegular.bytes().to_vec();
        for w in font_bytes.chunks(4) {
            if w.len() == 4 {
                let at = (usize::from(w[0]) << 16 | usize::from(w[1]) << 8 | usize::from(w[2]))
                    % b.len();
                b[at] ^= w[3];
            }
        }
        b
    };
    let Ok(font) = Font::from_bytes(&owned) else {
        return;
    };
    let spec = Spec {
        text: &text,
        height: Some(0.007),
        width: None,
        align: Align::Center,
        valign: VAlign::Middle,
        at: [0.0, 0.0],
        angle: 0.5,
        spacing: 0.0,
        line_spacing: None,
    };
    let Ok(l) = layout(&font, &spec) else { return };
    let Some((lo, hi)) = l.ink_bounds() else {
        return;
    };
    for g in &l.glyphs {
        for c in &g.contours {
            let pieces: Vec<_> = c.runs.iter().flat_map(|r| r.pieces()).collect();
            for (a, b) in pieces.iter().zip(pieces.iter().cycle().skip(1)) {
                assert_eq!(a.end(), b.start(), "contours close");
            }
            for p in &pieces {
                for q in p.points() {
                    assert!(q[0].is_finite() && q[1].is_finite());
                }
                for q in [p.start(), p.end()] {
                    assert!(q[0] >= lo[0] && q[0] <= hi[0] && q[1] >= lo[1] && q[1] <= hi[1]);
                }
            }
        }
    }
});
