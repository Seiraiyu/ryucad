//! Notes (design 1357, moved from ryucad's drawings): lines of text,
//! 3 mm (ASME) or 3.5 mm (ISO) high and 1.6 lines apart, with a leader
//! to a point where one is asked. Its fields are its caller's to fill.

use crate::dim::{ARROW, ARROW_W, Drawn, stroke, text_box, text_size};
use crate::geom::P;
use crate::item::{Anchor, Item};
use crate::place::{sub, unit};
use crate::style::{Colour, LineKind, Standard};
use crate::symbol::{self, Run};

/// `text`'s lines from `at` (the first's baseline start) down, and a
/// leader from its first line to `tip`.
pub fn draw(standard: Standard, text: &str, at: P, tip: Option<P>) -> Drawn {
    let sz = text_size(standard);
    let mut items = Vec::new();
    let mut boxes = Vec::new();
    for (i, l) in text.split('\n').enumerate() {
        let p = [at[0], at[1] - 1.6 * sz * i as f64];
        items.push(Item::Text {
            text: l.to_owned(),
            at: p,
            size: sz,
            angle: 0.0,
            anchor: Anchor::Start,
            colour: Colour::BLACK,
        });
        boxes.push(text_box(
            &[Run::Text(l.to_owned())],
            p,
            sz,
            0.0,
            Anchor::Start,
        ));
    }
    let mut lines = Vec::new();
    if let Some(tip) = tip {
        let from = [at[0] - 1.0, at[1] + sz * 0.36];
        items.push(stroke(
            standard,
            LineKind::Dimension,
            &[from, tip],
            Colour::BLACK,
        ));
        items.push(symbol::arrow(
            tip,
            unit(sub(tip, from)),
            ARROW,
            ARROW_W,
            Colour::BLACK,
        ));
        lines.push([from, tip]);
    }
    Drawn {
        items,
        lines,
        boxes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_a_text_a_line_and_a_leader_when_asked() {
        let d = draw(
            Standard::Iso,
            "REMOVE BURRS\nDO NOT SCALE",
            [10.0, 50.0],
            None,
        );
        assert_eq!((d.items.len(), d.boxes.len(), d.lines.len()), (2, 2, 0));
        let Item::Text { at, .. } = &d.items[1] else {
            panic!()
        };
        assert_eq!(*at, [10.0, 50.0 - 1.6 * 3.5]);
        let d = draw(Standard::Asme, "SEE NOTE", [10.0, 50.0], Some([0.0, 0.0]));
        assert_eq!(d.lines, vec![[[9.0, 50.0 + 3.0 * 0.36], [0.0, 0.0]]]);
        assert_eq!(d.items.len(), 3);
    }
}
