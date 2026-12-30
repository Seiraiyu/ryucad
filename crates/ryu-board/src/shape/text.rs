//! Text: its characters' strokes in its font, scaled, placed and drawn
//! with its line width.

use std::collections::BTreeSet;

use super::stroke::line_outline;
use super::{Part, Piece, Shape, ShapeError};
use crate::geom::{Edge, Pen, Point, Stroke, div_round};
use crate::model::{Font, Polarity, Text};

fn scale(v: i64, to: i64, from: i64) -> i64 {
    div_round(i128::from(v) * i128::from(to), i128::from(from)) as i64
}

/// Where a character of a text lies along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharPlace {
    /// The room it takes, from the text's start: its box, or its ink in a
    /// font that advances by it.
    pub left: i64,
    pub right: i64,
    /// How far its strokes move along, before scaling and after.
    font_dx: i64,
    dx: i64,
}

/// Each character of `string` drawn `width` wide in `font`: where it lies.
/// What draws a text and whatever measures one read its places here. The
/// `k`th character of a font without its characters' ink starts
/// `k × (font.width + font.offset)` along; one with it, after the ink of
/// those before ([`crate::model::Inked`]). A character such a font lacks
/// takes a whole box.
pub fn char_places(string: &str, font: &Font, width: i64) -> Vec<CharPlace> {
    let to = |v: i64| scale(v, width, font.width);
    let Some(inked) = &font.inked else {
        let advance = to(font.width + font.offset);
        return (0..string.chars().count() as i64)
            .map(|k| CharPlace {
                left: advance * k,
                right: advance * k + width,
                font_dx: 0,
                dx: advance * k,
            })
            .collect();
    };
    let mut pen = 0;
    string
        .chars()
        .map(|c| {
            let (left, ink, advance) = match inked.ink.get(&c) {
                Some(&(left, ink)) => (left, ink, ink.max(inked.least) + font.offset),
                None if c.is_whitespace() => (0, 0, inked.space),
                None => (0, font.width, font.width + font.offset),
            };
            let place = CharPlace {
                left: to(pen),
                right: to(pen + ink),
                font_dx: pen - left,
                dx: 0,
            };
            pen += advance;
            place
        })
        .collect()
}

/// A text's shape, positive, in board coordinates. Each character's
/// strokes are scaled from the font's box to the text's character size
/// (x by `width / font.width`, y by `height / font.height`), moved along
/// to their place ([`char_places`]), drawn with the text's line width (each stroke keeping its
/// round or square pen) and placed by the text's placement. A character
/// the font lacks is a gap, listed in `missing` unless it is white space.
pub fn text_shape(text: &Text, font: &Font) -> Result<Shape, ShapeError> {
    if font.width <= 0 || font.height <= 0 {
        return Err(ShapeError::BadParameters("a font needs a size"));
    }
    let places = char_places(&text.string, font, text.width);
    let mut shape = Shape::default();
    let mut missing = BTreeSet::new();
    for (ch, along) in text.string.chars().zip(places) {
        let Some(strokes) = font.chars.get(&ch) else {
            if !ch.is_whitespace() {
                missing.insert(ch);
            }
            continue;
        };
        let at = |p: Point| {
            Point::new(
                scale(p.x + along.font_dx, text.width, font.width) + along.dx,
                scale(p.y, text.height, font.height),
            )
        };
        for s in strokes {
            let pen = match s.pen {
                Pen::Round(_) => Pen::Round(text.line_width),
                Pen::Square(_) => Pen::Square(text.line_width),
            };
            let (a, b) = (at(s.a), at(s.b));
            let piece = match line_outline(a, b, pen) {
                Some(r) => Piece::Region(text.place.region(&r)),
                None => Piece::Stroke(text.place.stroke(&Stroke {
                    path: vec![Edge::line(a, b)],
                    pen,
                })),
            };
            shape.parts.push(Part {
                polarity: Polarity::Positive,
                piece,
            });
        }
    }
    shape.missing = missing.into_iter().collect();
    Ok(shape)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Place;
    use crate::model::FontStroke;
    use std::collections::BTreeMap;

    fn font() -> Font {
        // A font in a 1000 × 2000 box: `I` one upright, `L` two strokes.
        let stroke = |a: (i64, i64), b: (i64, i64)| FontStroke {
            a: Point::new(a.0, a.1),
            b: Point::new(b.0, b.1),
            pen: Pen::Round(1),
        };
        let mut chars = BTreeMap::new();
        chars.insert('I', vec![stroke((500, 0), (500, 2000))]);
        chars.insert(
            'L',
            vec![stroke((0, 0), (0, 2000)), stroke((0, 0), (1000, 0))],
        );
        Font {
            name: "standard".into(),
            width: 1000,
            height: 2000,
            offset: 250,
            chars,
            inked: None,
        }
    }

    fn text(s: &str) -> Text {
        Text {
            font: "standard".into(),
            place: Place::at(Point::new(10_000, 0)),
            width: 2000,
            height: 4000,
            line_width: 200,
            string: s.into(),
        }
    }

    #[test]
    fn characters_scale_and_advance() {
        let s = text_shape(&text("IL"), &font()).unwrap();
        assert_eq!(s.parts.len(), 3);
        let b = s.bounds().unwrap();
        // `L` starts one advance (1250 × 2 = 2500) along, from x 10,000.
        assert_eq!(b.min, Point::new(10_000 + 1000 - 100, -100));
        assert_eq!(b.max, Point::new(10_000 + 2500 + 2000 + 100, 4000 + 100));
        assert!(s.missing.is_empty());
    }

    #[test]
    fn missing_characters_are_gaps() {
        let s = text_shape(&text("I?I ?"), &font()).unwrap();
        assert_eq!(s.parts.len(), 2);
        assert_eq!(s.missing, vec!['?']);
    }
}
