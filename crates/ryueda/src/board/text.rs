//! Text on a board: a footprint's reference and value fields and its
//! text graphics, through `ryu-board`'s built-in stroke font. KiCad places
//! text by its centre, ryu-board by its first character's bottom left:
//! the origin moves back by half the drawn width and height in the text's
//! own frame.

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Text;
use ryu_board::shape::{BUILTIN_FONT, Shape, ShapeError, builtin_font, text_shape};

/// Lines of a text are this many character heights apart, in tenths
/// (ryueda's own choice, ryueda 11.F: 1.6 heights leaves a stroke
/// font's descenders and the next line's caps clear).
const LINE_PITCH_TENTHS: i64 = 16;

/// A centred text in the footprint's frame. A text of several lines
/// (`\n`) stacks them down the text's own frame, the first on top, each
/// centred, the block centred on the place (ryueda 11.F: KiCad's
/// multi-line board text came in as one line).
pub fn centred(
    string: &str,
    at: [i64; 2],
    rotation_mdeg: i64,
    size_nm: [i64; 2],
    thickness_nm: i64,
) -> Result<Shape, ShapeError> {
    if string.contains('\n') {
        let lines: Vec<&str> = string.split('\n').collect();
        let pitch = size_nm[1] * LINE_PITCH_TENTHS / 10;
        let turn = Place {
            at: Point::new(at[0], at[1]),
            rot: Mdeg::new(rotation_mdeg),
            mirror: false,
            scale: None,
        };
        let last = lines.len() as i64 - 1;
        let mut out = Shape::default();
        for (i, line) in lines.iter().enumerate() {
            // Twice the offset, halved once, so an even count stays exact.
            let dy2 = (last - 2 * i as i64) * pitch;
            let c = turn.point(Point::new(0, dy2 / 2));
            let s = centred(line, [c.x, c.y], rotation_mdeg, size_nm, thickness_nm)?;
            out.parts.extend(s.parts);
            out.missing.extend(s.missing);
        }
        out.missing.sort_unstable();
        out.missing.dedup();
        return Ok(out);
    }
    let f = builtin_font();
    let n = string.chars().count() as i128;
    if n == 0 {
        return Ok(Shape::default());
    }
    let [w, h] = size_nm;
    // Each character advances (width + offset) scaled to w; the last has
    // no offset after it.
    let advance = i128::from(f.width + f.offset) * i128::from(w) / i128::from(f.width);
    let drawn = advance * (n - 1) + i128::from(w);
    let turn = Place {
        at: Point::new(at[0], at[1]),
        rot: Mdeg::new(rotation_mdeg),
        mirror: false,
        scale: None,
    };
    let origin = turn.point(Point::new(-(drawn / 2) as i64, -h / 2));
    let text = Text {
        font: BUILTIN_FONT.into(),
        place: Place { at: origin, ..turn },
        width: w,
        height: h,
        line_width: thickness_nm.max(1),
        string: string.to_owned(),
    };
    text_shape(&text, f)
}

/// `${REFERENCE}` and `${VALUE}` in a footprint's text, filled in.
pub fn substitute(text: &str, refdes: &str, value: &str) -> String {
    text.replace("${REFERENCE}", refdes)
        .replace("${VALUE}", value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_centred_on_its_place() {
        // Centred by the characters' boxes, as KiCad does: `H` fills its
        // box, so its ink is centred too.
        let s = centred(
            "HH",
            [1_000_000, 2_000_000],
            0,
            [1_000_000, 1_000_000],
            150_000,
        )
        .unwrap();
        let b = s.bounds().unwrap();
        let cx = (b.min.x + b.max.x) / 2;
        let cy = (b.min.y + b.max.y) / 2;
        assert!((cx - 1_000_000).abs() <= 1, "{b:?}");
        assert!((cy - 2_000_000).abs() <= 1, "{b:?}");
        let turned = centred("R1", [0, 0], 90_000, [1_000_000, 1_000_000], 150_000).unwrap();
        let t = turned.bounds().unwrap();
        assert!(
            t.max.y - t.min.y > t.max.x - t.min.x,
            "turned text runs up: {t:?}"
        );
    }

    #[test]
    fn lines_stack_centred_on_the_place() {
        // KiCad's board text "GB-CART256K-A v1.2\nhttps://gekkio.fi" is two
        // lines centred on its place, not one running off the board
        // (ryueda 11.F, round gate-kicad-1).
        let size = [1_000_000, 1_000_000];
        let one = centred("HHHH", [0, 0], 0, size, 150_000)
            .unwrap()
            .bounds()
            .unwrap();
        let two = centred("HHHH\nHH", [0, 0], 0, size, 150_000)
            .unwrap()
            .bounds()
            .unwrap();
        // As wide as the longer line, and more than two lines tall.
        assert_eq!(two.max.x - two.min.x, one.max.x - one.min.x, "{two:?}");
        assert!(two.max.y - two.min.y > 2 * size[1], "{two:?}");
        // Centred on the place both ways.
        assert!((two.min.x + two.max.x).abs() <= 2, "{two:?}");
        assert!((two.min.y + two.max.y).abs() <= 2, "{two:?}");
        // The first line on top: the second's ink is the lower, narrower one.
        let second = centred("\nHH", [0, 0], 0, size, 150_000)
            .unwrap()
            .bounds()
            .unwrap();
        assert!(second.max.y < 0 && second.max.x - second.min.x < one.max.x - one.min.x);
    }

    #[test]
    fn fields_are_substituted() {
        assert_eq!(substitute("${REFERENCE} ${VALUE}", "R1", "4k7"), "R1 4k7");
    }
}
