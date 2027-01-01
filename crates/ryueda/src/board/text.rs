//! Text on a board: a footprint's reference and value fields and its
//! text graphics, through `ryu-board`'s built-in stroke font. KiCad places
//! text by its centre, ryu-board by its first character's bottom left:
//! the origin moves back by half the drawn width and height in the text's
//! own frame. KiCad's overbar markup (`~{RES}`) is a bar over its
//! characters (ryueda 11.F).

use crate::footprint::Justify;
use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Text;
use ryu_board::shape::{BUILTIN_FONT, Shape, ShapeError, builtin_font, char_places, text_shape};

/// Lines of a text are 1.61 of a character height apart (#2402), what
/// kicad-cli 9 draws of a board's text at every height and justification
/// measured. It was 5/3, from a Gerber KiCad 5.1.6 wrote.
const LINE_PITCH: (i64, i64) = (161, 100);

/// How much further a text on `layer` is turned about its centre so that it
/// doesn't read upside down (#2415): half a turn when it reads at more than
/// 90° and up to 270° on a fabrication or documentation layer, which people
/// read and nothing is made from. Silkscreen, copper and mask are drawn as
/// they are placed, since they are what is made.
pub fn upright(layer: &str, reading_mdeg: i64) -> i64 {
    let kind = layer.split('.').next().unwrap_or(layer);
    let read = matches!(kind, "fab" | "drawings" | "comments" | "eco" | "user");
    let upside_down = (90_001..=270_000).contains(&reading_mdeg.rem_euclid(360_000));
    if read && upside_down { 180_000 } else { 0 }
}

/// A centred text in the footprint's frame. A text of several lines
/// (`\n`) stacks them down the text's own frame, the first on top, each
/// centred, the block centred on the place (ryueda 11.F: KiCad's
/// multi-line board text came in as one line). `mirrored` draws it
/// reflected about its own vertical axis before it is turned, so it
/// reads backwards in place (#1814).
pub fn centred(
    string: &str,
    at: [i64; 2],
    rotation_mdeg: i64,
    size_nm: [i64; 2],
    thickness_nm: i64,
    mirrored: bool,
) -> Result<Shape, ShapeError> {
    aligned(
        string,
        at,
        rotation_mdeg,
        size_nm,
        thickness_nm,
        mirrored,
        None,
    )
}

/// `centred`, with the shorter of several lines moved to one edge of the
/// block, as the text reads (#2191). The block stays centred on `at`.
pub fn aligned(
    string: &str,
    at: [i64; 2],
    rotation_mdeg: i64,
    size_nm: [i64; 2],
    thickness_nm: i64,
    mirrored: bool,
    justify: Option<Justify>,
) -> Result<Shape, ShapeError> {
    if string.contains('\n') {
        let lines: Vec<&str> = string.split('\n').collect();
        let pitch = size_nm[1] * LINE_PITCH.0 / LINE_PITCH.1;
        let turn = Place {
            at: Point::new(at[0], at[1]),
            rot: Mdeg::new(rotation_mdeg),
            mirror: false,
            scale: None,
        };
        let last = lines.len() as i64 - 1;
        let mut out = Shape::default();
        let block = drawn_size(string, size_nm)[0];
        for (i, line) in lines.iter().enumerate() {
            // Twice the offset, halved once, so an even count stays exact.
            let dy2 = (last - 2 * i as i64) * pitch;
            // Halved as a line's own centring halves it, so edges meet
            // to the nanometre.
            let long = drawn_width(line, size_nm[0]);
            let dx = match justify {
                None => 0,
                Some(Justify::Left) => long / 2 - block / 2,
                Some(Justify::Right) => (block - block / 2) - (long - long / 2),
            };
            let c = turn.point(Point::new(if mirrored { -dx } else { dx }, dy2 / 2));
            let s = centred(
                line,
                [c.x, c.y],
                rotation_mdeg,
                size_nm,
                thickness_nm,
                mirrored,
            )?;
            out.parts.extend(s.parts);
            out.missing.extend(s.missing);
        }
        out.missing.sort_unstable();
        out.missing.dedup();
        return Ok(out);
    }
    let f = builtin_font();
    let (plain, bars) = overbars(string);
    let string = plain.as_str();
    let [w, h] = size_nm;
    let places = char_places(string, f, w);
    let Some(last) = places.last() else {
        return Ok(Shape::default());
    };
    let drawn = last.right;
    let turn = Place {
        at: Point::new(at[0], at[1]),
        rot: Mdeg::new(rotation_mdeg),
        mirror: mirrored,
        scale: None,
    };
    let origin = turn.point(Point::new(-(drawn / 2), -h / 2));
    let text = Text {
        font: BUILTIN_FONT.into(),
        place: Place { at: origin, ..turn },
        width: w,
        height: h,
        line_width: thickness_nm.max(1),
        string: string.to_owned(),
    };
    let mut shape = text_shape(&text, f)?;
    // Each bar over its characters' ink, a fifth of a height above them,
    // drawn with the text's line width.
    for (a, z) in bars {
        let x0 = places[a].left - drawn / 2;
        let x1 = places[z - 1].right - drawn / 2;
        let y = h / 2 + h / 5;
        let p = |x: i64| turn.point(Point::new(x, y));
        shape.parts.push(ryu_board::shape::Part {
            polarity: ryu_board::model::Polarity::Positive,
            piece: ryu_board::shape::Piece::Stroke(ryu_board::geom::Stroke {
                path: vec![ryu_board::geom::Edge::line(p(x0), p(x1))],
                pen: ryu_board::geom::Pen::Round(thickness_nm.max(1)),
            }),
        });
    }
    Ok(shape)
}

/// KiCad's overbar markup taken out of a text: the text as drawn, and each
/// barred run as its characters' range in it. `~{…}` is barred; a tilde
/// not followed by a brace, or a run never closed, is written as it is.
fn overbars(text: &str) -> (String, Vec<(usize, usize)>) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut n = 0;
    let mut bars = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '~'
            && chars.get(i + 1) == Some(&'{')
            && let Some(close) = chars[i + 2..].iter().position(|c| *c == '}')
        {
            let inner = &chars[i + 2..i + 2 + close];
            if !inner.is_empty() {
                bars.push((n, n + inner.len()));
            }
            out.extend(inner);
            n += inner.len();
            i += close + 3;
            continue;
        }
        out.push(chars[i]);
        n += 1;
        i += 1;
    }
    (out, bars)
}

/// The size `centred` draws a text at, characters' boxes only: the
/// longest line's width and every line's height with the pitch between
/// them (markup taken out).
pub fn drawn_size(string: &str, size_nm: [i64; 2]) -> [i64; 2] {
    let [w, h] = size_nm;
    let lines: Vec<&str> = string.split('\n').collect();
    let width = lines.iter().map(|l| drawn_width(l, w)).max().unwrap_or(0);
    let pitch = h * LINE_PITCH.0 / LINE_PITCH.1;
    [width, h + (lines.len() as i64 - 1) * pitch]
}

/// How long `string` is drawn at character width `w`: where its last
/// character's ink ends, from the first's (KiCad's overbar markup left
/// out, as `centred` draws it).
pub fn drawn_width(string: &str, w: i64) -> i64 {
    char_places(&overbars(string).0, builtin_font(), w)
        .last()
        .map_or(0, |c| c.right)
}

/// Where a string whose box's corner is `corner` is centred (#1685):
/// Altium places a string by its box's lower left in the text's own
/// frame, or its lower right when the string is mirrored, turned by its
/// rotation; ryueda by its centre. The box is the drawn length long and
/// `size_nm[1]` high (one line).
pub fn from_corner(
    string: &str,
    corner: [i64; 2],
    rotation_mdeg: i64,
    size_nm: [i64; 2],
    mirrored: bool,
) -> [i64; 2] {
    let half = drawn_width(string, size_nm[0]) / 2;
    let turn = Place {
        at: Point::new(corner[0], corner[1]),
        rot: Mdeg::new(rotation_mdeg),
        mirror: false,
        scale: None,
    };
    let c = turn.point(Point::new(
        if mirrored { -half } else { half },
        size_nm[1] / 2,
    ));
    [c.x, c.y]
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
    fn only_a_layer_people_read_is_kept_upright() {
        for layer in [
            "fab.top",
            "fab.bottom",
            "drawings",
            "comments",
            "eco.1",
            "user.45",
        ] {
            for (deg, turn) in [(0, 0), (90, 0), (91, 180), (180, 180), (270, 180), (271, 0)] {
                assert_eq!(upright(layer, deg * 1000), turn * 1000, "{layer} {deg}");
                assert_eq!(
                    upright(layer, (deg - 360) * 1000),
                    turn * 1000,
                    "{layer} {deg}"
                );
            }
            assert_eq!(upright(layer, 90_001), 180_000);
            assert_eq!(upright(layer, 270_001), 0);
        }
        for layer in [
            "silk.top",
            "silk.bottom",
            "copper.top",
            "copper.in1",
            "mask.top",
        ] {
            assert_eq!(upright(layer, 180_000), 0, "{layer}");
        }
    }

    /// #1814: a mirrored string is the plain one reflected about its own
    /// vertical axis through its centre, at any turn and over several
    /// lines. At 0°, 90°, 270° and 45° that axis is axis-aligned or
    /// diagonal, so each part's box reflects to a box.
    #[test]
    fn a_mirrored_string_is_its_mirror_image_about_its_centre_line() {
        let at = [3_000_000, -2_000_000];
        let boxes = |s: &Shape| {
            s.parts
                .iter()
                .map(|p| {
                    let one = Shape {
                        parts: vec![p.clone()],
                        ..Default::default()
                    };
                    let b = one.bounds().unwrap();
                    [b.min.x, b.min.y, b.max.x, b.max.y]
                })
                .collect::<Vec<_>>()
        };
        for text in ["R12", "R12\nVBAT+"] {
            // The reflection about the string's own vertical axis, R·M·R⁻¹,
            // as [[-cos 2θ, -sin 2θ], [-sin 2θ, cos 2θ]].
            for (deg, c2, s2) in [(0i64, 1, 0), (90, -1, 0), (270, -1, 0), (45, 0, 1)] {
                let plain =
                    centred(text, at, deg * 1000, [1_000_000, 1_000_000], 150_000, false).unwrap();
                let mirrored =
                    centred(text, at, deg * 1000, [1_000_000, 1_000_000], 150_000, true).unwrap();
                let reflect = |x: i64, y: i64| {
                    let (dx, dy) = (x - at[0], y - at[1]);
                    [at[0] - c2 * dx - s2 * dy, at[1] - s2 * dx + c2 * dy]
                };
                let mut want: Vec<[i64; 4]> = boxes(&plain)
                    .into_iter()
                    .map(|[x0, y0, x1, y1]| {
                        let [a, b] = reflect(x0, y0);
                        let [c, d] = reflect(x1, y1);
                        [a.min(c), b.min(d), a.max(c), b.max(d)]
                    })
                    .collect();
                let got = boxes(&mirrored);
                assert_eq!(got.len(), want.len(), "{text:?} at {deg}°");
                // Each box matched to one within 2 nm (the 45° turn rounds).
                for g in &got {
                    let i = want
                        .iter()
                        .position(|w| g.iter().zip(w).all(|(a, b)| (a - b).abs() <= 2))
                        .unwrap_or_else(|| panic!("{text:?} at {deg}°: {g:?} reflects nothing"));
                    want.swap_remove(i);
                }
                assert_ne!(boxes(&plain), boxes(&mirrored), "{text:?} at {deg}°");
            }
        }
    }

    /// `from_corner` turns Altium's corner into ryueda's centre (#1685):
    /// the gbpp strings of the table in plan 23.B, Task 5.
    #[test]
    fn a_corner_becomes_a_centre() {
        let size = [812_800, 812_800];
        let l = drawn_width("GND", size[0]);
        assert_eq!(
            from_corner("GND", [57_489_095, 45_803_094], 270_000, size, true),
            [57_489_095 + 406_400, 45_803_094 + l / 2]
        );
        let l = drawn_width("CHG5V", size[0]);
        assert_eq!(
            from_corner("CHG5V", [61_720_000, 47_750_000], 90_000, size, false),
            [61_720_000 - 406_400, 47_750_000 + l / 2]
        );
        let l = drawn_width("VBAT+", size[0]);
        assert_eq!(
            from_corner("VBAT+", [57_180_000, 39_590_000], 0, size, true),
            [57_180_000 - l / 2, 39_590_000 + 406_400]
        );
    }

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
            false,
        )
        .unwrap();
        let b = s.bounds().unwrap();
        let cx = (b.min.x + b.max.x) / 2;
        let cy = (b.min.y + b.max.y) / 2;
        assert!((cx - 1_000_000).abs() <= 1, "{b:?}");
        assert!((cy - 2_000_000).abs() <= 1, "{b:?}");
        let turned = centred("R1", [0, 0], 90_000, [1_000_000, 1_000_000], 150_000, false).unwrap();
        let t = turned.bounds().unwrap();
        assert!(
            t.max.y - t.min.y > t.max.x - t.min.x,
            "turned text runs up: {t:?}"
        );
    }

    /// #2191: a board's `07/2025` over `Rev. 1.0.1` start (or
    /// end) at one edge as they read, turned or mirrored; the block stays
    /// where it was.
    #[test]
    fn lines_align_to_the_edge_the_text_says() {
        let size = [1_000_000, 1_000_000];
        // The extent of a text's ink along the way it reads.
        let along = |text: &str, deg: i64, mirrored: bool, j: Option<Justify>| {
            let b = aligned(text, [0, 0], deg * 1000, size, 100_000, mirrored, j)
                .unwrap()
                .bounds()
                .unwrap();
            let (lo, hi) = match deg {
                0 => (b.min.x, b.max.x),
                90 => (b.min.y, b.max.y),
                180 => (-b.max.x, -b.min.x),
                _ => (-b.max.y, -b.min.y),
            };
            if mirrored { (-hi, -lo) } else { (lo, hi) }
        };
        for deg in [0, 90, 180, 270] {
            for mirrored in [false, true] {
                let of = |j| {
                    let whole = along("HH\nHHHHH", deg, mirrored, j);
                    let b = aligned("HH\nHHHHH", [0, 0], deg * 1000, size, 100_000, mirrored, j)
                        .unwrap();
                    // The first line's strokes come first, as many as it
                    // has alone.
                    let n = aligned("HH", [0, 0], 0, size, 100_000, false, None)
                        .unwrap()
                        .parts
                        .len();
                    let first = Shape {
                        parts: b.parts[..n].to_vec(),
                        ..Default::default()
                    };
                    let f = first.bounds().unwrap();
                    let (lo, hi) = match deg {
                        0 => (f.min.x, f.max.x),
                        90 => (f.min.y, f.max.y),
                        180 => (-f.max.x, -f.min.x),
                        _ => (-f.max.y, -f.min.y),
                    };
                    (whole, if mirrored { (-hi, -lo) } else { (lo, hi) })
                };
                let (w0, f0) = of(None);
                let (wl, fl) = of(Some(Justify::Left));
                let (wr, fr) = of(Some(Justify::Right));
                let at = format!("{deg} {mirrored}");
                assert!(
                    (w0.0 - wl.0).abs() <= 1 && (w0.1 - wl.1).abs() <= 1,
                    "{at}: {w0:?} {wl:?}"
                );
                assert!(
                    (w0.0 - wr.0).abs() <= 1 && (w0.1 - wr.1).abs() <= 1,
                    "{at}: {w0:?} {wr:?}"
                );
                assert!(f0.0 > w0.0 + 1_000_000, "{at}: centred {f0:?} in {w0:?}");
                assert!((fl.0 - wl.0).abs() <= 1, "{at}: left {fl:?} in {wl:?}");
                assert!((fr.1 - wr.1).abs() <= 1, "{at}: right {fr:?} in {wr:?}");
            }
        }
    }

    #[test]
    fn lines_stack_centred_on_the_place() {
        // KiCad's board text "GB-CART256K-A v1.2\nhttps://gekkio.fi" is two
        // lines centred on its place, not one running off the board
        // (ryueda 11.F, round gate-kicad-1).
        let size = [1_000_000, 1_000_000];
        let one = centred("HHHH", [0, 0], 0, size, 150_000, false)
            .unwrap()
            .bounds()
            .unwrap();
        let two = centred("HHHH\nHH", [0, 0], 0, size, 150_000, false)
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
        let second = centred("\nHH", [0, 0], 0, size, 150_000, false)
            .unwrap()
            .bounds()
            .unwrap();
        assert!(second.max.y < 0 && second.max.x - second.min.x < one.max.x - one.min.x);
    }

    #[test]
    fn lines_are_1_61_of_a_height_apart() {
        let foot = |text: &str, h: i64| {
            let s = centred(text, [0, 0], 0, [h, h], 100_000, false).unwrap();
            s.bounds().unwrap().min.y
        };
        for (h, pitch) in [(1_000_000, 1_610_000), (1_200_000, 1_932_000)] {
            // Each line drawn alone in its place among the others.
            for (upper, lower) in [("H\n", "\nH"), ("H\n\n", "\nH\n"), ("\nH\n", "\n\nH")] {
                assert_eq!(foot(upper, h) - foot(lower, h), pitch, "{upper:?} at {h}");
            }
            assert_eq!(drawn_size("H\nH\nH", [h, h])[1], h + 2 * pitch);
        }
    }

    #[test]
    fn an_overbar_is_drawn_over_its_characters() {
        // KiCad's `~{RES}` is RES with a bar over it, not the braces
        // (ryueda 11.F, round gate-kicad-1: "1/~{RES}" was drawn literally).
        let size = [1_000_000, 1_000_000];
        let plain = centred("1/RES", [0, 0], 0, size, 150_000, false).unwrap();
        let barred = centred("1/~{RES}", [0, 0], 0, size, 150_000, false).unwrap();
        let (p, b) = (plain.bounds().unwrap(), barred.bounds().unwrap());
        // As wide as the plain text, taller by the bar, centred alike.
        assert_eq!((b.min.x, b.max.x), (p.min.x, p.max.x), "{b:?} {p:?}");
        assert!(b.max.y > p.max.y, "{b:?} {p:?}");
        assert_eq!(b.min.y, p.min.y);
        assert!(barred.missing.is_empty(), "{:?}", barred.missing);
        assert_eq!(barred.parts.len(), plain.parts.len() + 1);
        // A tilde without its braces is a tilde: no bar.
        let ab = centred("AB", [0, 0], 0, size, 150_000, false)
            .unwrap()
            .bounds()
            .unwrap();
        for literal in ["A~B", "A~{B"] {
            let t = centred(literal, [0, 0], 0, size, 150_000, false).unwrap();
            assert!(t.bounds().unwrap().max.y <= ab.max.y, "{literal}");
        }
    }

    /// #2190: a bar lies over its own characters' ink and no other's,
    /// wide ones and narrow.
    #[test]
    fn an_overbar_covers_its_own_characters() {
        let w = 800_000;
        for (text, plain, a, z) in [
            ("I~{1.W}I", "I1.WI", 1, 4),
            ("~{W}ii", "Wii", 0, 1),
            ("ii~{l1}", "iil1", 2, 4),
        ] {
            let bar = centred(text, [0, 0], 0, [w, w], 100, false).unwrap();
            let bar = Shape {
                parts: vec![bar.parts.last().unwrap().clone()],
                ..Shape::default()
            };
            let b = bar.bounds().unwrap();
            let at = char_places(plain, builtin_font(), w);
            let half = drawn_width(text, w) / 2;
            assert_eq!(drawn_width(text, w), at.last().unwrap().right, "{text}");
            assert_eq!(
                (b.min.x + 50, b.max.x - 50),
                (at[a].left - half, at[z - 1].right - half),
                "{text}"
            );
            assert!(a == 0 || at[a - 1].right < at[a].left);
            assert!(z == at.len() || at[z - 1].right < at[z].left);
        }
    }

    #[test]
    fn fields_are_substituted() {
        assert_eq!(substitute("${REFERENCE} ${VALUE}", "R1", "4k7"), "R1 4k7");
    }
}
