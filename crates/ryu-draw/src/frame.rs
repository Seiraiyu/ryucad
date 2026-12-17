//! Sheet frames (design 1357, moved from ryucad's compiled templates):
//! ASME Y14.1 and ISO 5457 borders, margins and zones for a sheet of any
//! [`Size`], and title blocks drawn as rows of cells. A product draws its
//! own title block's cells with [`block`] (ryucad's ASME and ISO 7200
//! blocks), or its own items (ryueda's organisation style).
//!
//! Lengths are sheet millimetres, y up from the sheet's lower left
//! corner. Texts may hold `{field}`s: a frame is geometry, and its user
//! fills them.

use crate::geom::P;
use crate::item::Anchor;
use crate::paper::{Orientation, Size};
use crate::style::Standard;

/// The text size of a title block's labels, and of its values.
pub const LABEL: f64 = 2.0;
pub const VALUE: f64 = 3.5;

/// One line of Inter on a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub at: P,
    pub size: f64,
    pub anchor: Anchor,
    pub text: String,
}

/// A sheet's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub size: Size,
    pub orientation: Orientation,
    /// Where views go: inside the border.
    pub area: [P; 2],
    /// Boxes in the area no view may cover (a title block).
    pub keep_out: Vec<[P; 2]>,
    /// Thick polylines: the border, a title block's frame.
    pub lines: Vec<Vec<P>>,
    /// Thin polylines: zone ticks, a title block's cells.
    pub thin: Vec<Vec<P>>,
    pub texts: Vec<Text>,
}

fn text(at: P, size: f64, anchor: Anchor, s: &str) -> Text {
    Text {
        at,
        size,
        anchor,
        text: s.to_owned(),
    }
}

/// A closed rectangle from `lo` to `hi`, as a polyline.
pub fn rect(lo: P, hi: P) -> Vec<P> {
    vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]], lo]
}

/// A title block's cells: its rows from the bottom, each a height and
/// cells of a width, a label and a value's text.
pub type Rows<'a> = &'a [(f64, &'a [(f64, &'a str, &'a str)])];

/// Draws `rows` as a block whose lower right corner is `corner`: its
/// frame thick, its cells thin, each label at its cell's upper left and
/// its value under it. The block's box.
pub fn block(f: &mut Frame, corner: P, width: f64, rows: Rows) -> [P; 2] {
    let height: f64 = rows.iter().map(|r| r.0).sum();
    let lo = [corner[0] - width, corner[1]];
    let hi = [corner[0], corner[1] + height];
    f.lines.push(rect(lo, hi));
    let mut y = corner[1];
    for (k, (h, cells)) in rows.iter().enumerate() {
        if k > 0 {
            f.thin.push(vec![[lo[0], y], [hi[0], y]]);
        }
        let mut x = lo[0];
        for (i, (w, label, value)) in cells.iter().enumerate() {
            if i > 0 {
                f.thin.push(vec![[x, y], [x, y + h]]);
            }
            f.texts.push(text(
                [x + 1.5, y + h - 1.5 - LABEL],
                LABEL,
                Anchor::Start,
                label,
            ));
            let size = if *h < 9.0 { LABEL * 1.25 } else { VALUE };
            f.texts
                .push(text([x + 1.5, y + 2.0], size, Anchor::Start, value));
            x += w;
        }
        y += h;
    }
    [lo, hi]
}

/// Zone marks round the border: columns numbered from the right and rows
/// lettered from the bottom (ASME Y14.1) or from the top (ISO 5457), each
/// zone about `zone` wide, marked in the margin between the trimmed edge
/// and the border.
fn zones(f: &mut Frame, paper: P, border: [P; 2], zone: f64, iso: bool) {
    let [lo, hi] = border;
    let w = hi[0] - lo[0];
    let h = hi[1] - lo[1];
    let cols = ((w / zone).round() as usize).max(2);
    let rows = ((h / zone).round() as usize).max(2);
    let letters = "ABCDEFGHJKLMNPRSTUVWXYZ".as_bytes();
    for i in 0..=cols {
        let x = lo[0] + w * i as f64 / cols as f64;
        if i > 0 && i < cols {
            f.thin.push(vec![[x, lo[1]], [x, lo[1] - 3.0]]);
            f.thin.push(vec![[x, hi[1]], [x, hi[1] + 3.0]]);
        }
        if i < cols {
            let mid = x + w / cols as f64 / 2.0;
            let n = if iso { i + 1 } else { cols - i };
            for y in [lo[1] / 2.0 - 1.2, (hi[1] + paper[1]) / 2.0 - 1.2] {
                f.texts
                    .push(text([mid, y], 2.5, Anchor::Middle, &n.to_string()));
            }
        }
    }
    for j in 0..=rows {
        let y = lo[1] + h * j as f64 / rows as f64;
        if j > 0 && j < rows {
            f.thin.push(vec![[lo[0], y], [lo[0] - 3.0, y]]);
            f.thin.push(vec![[hi[0], y], [hi[0] + 3.0, y]]);
        }
        if j < rows {
            let mid = y + h / rows as f64 / 2.0 - 1.2;
            let k = if iso { rows - 1 - j } else { j };
            let l = (letters[k % letters.len()] as char).to_string();
            for x in [lo[0] / 2.0, (hi[0] + paper[0]) / 2.0] {
                f.texts.push(text([x, mid], 2.5, Anchor::Middle, &l));
            }
        }
    }
}

/// The frame of a sheet of `size` turned `orientation` in `standard`:
/// its border at the standard's margins (ASME Y14.1's half inch on C and
/// larger, 10 mm on A and B; ISO 5457's 20 mm filing margin on the left
/// and 10 mm elsewhere) and its zones (none on an ANSI A or ISO A4
/// sheet, else about 50 mm). Its area is inside the border, with no
/// title block: add one with [`block`] at the area's lower right.
pub fn sheet(size: Size, orientation: Orientation, standard: Standard) -> Frame {
    let paper = size.paper(orientation);
    let iso = standard == Standard::Iso;
    let mut f = Frame {
        size,
        orientation,
        area: [[0.0, 0.0], paper],
        keep_out: Vec::new(),
        lines: Vec::new(),
        thin: Vec::new(),
        texts: Vec::new(),
    };
    let (left, other) = if iso {
        (20.0, 10.0)
    } else if matches!(size, Size::AnsiA | Size::AnsiB) {
        (10.0, 10.0)
    } else {
        (12.7, 12.7)
    };
    let lo = [left, other];
    let hi = [paper[0] - other, paper[1] - other];
    f.lines.push(rect(lo, hi));
    if !matches!(size, Size::AnsiA | Size::IsoA4) {
        zones(
            &mut f,
            paper,
            [lo, hi],
            if iso { 50.0 } else { 2.0 * 25.4 * 2.0 },
            iso,
        );
    }
    f.area = [lo, hi];
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::SIZES;

    #[test]
    fn every_frame_fits_its_paper_with_its_border_round_its_area() {
        for (_, size) in SIZES {
            for o in [Orientation::Landscape, Orientation::Portrait] {
                for standard in [Standard::Asme, Standard::Iso] {
                    let f = sheet(size, o, standard);
                    let paper = size.paper(o);
                    let inside =
                        |p: P| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= paper[0] && p[1] <= paper[1];
                    for l in f.lines.iter().chain(&f.thin) {
                        assert!(l.iter().all(|p| inside(*p)), "{size:?} {o:?}");
                    }
                    assert!(f.texts.iter().all(|t| inside(t.at)), "{size:?} {o:?}");
                    assert_eq!(f.lines[0], rect(f.area[0], f.area[1]));
                    assert!(f.keep_out.is_empty());
                    let zoned = !matches!(size, Size::AnsiA | Size::IsoA4);
                    assert_eq!(!f.thin.is_empty(), zoned, "{size:?}");
                }
            }
        }
        // ISO's filing margin; ASME's half inch on a C.
        let iso = sheet(Size::IsoA3, Orientation::Landscape, Standard::Iso);
        assert_eq!(iso.area, [[20.0, 10.0], [410.0, 287.0]]);
        let c = sheet(Size::AnsiC, Orientation::Landscape, Standard::Asme);
        assert_eq!(c.area[0], [12.7, 12.7]);
    }

    #[test]
    fn a_block_stands_on_its_corner_with_a_label_and_value_per_cell() {
        let mut f = sheet(Size::AnsiB, Orientation::Landscape, Standard::Asme);
        let corner = [f.area[1][0], f.area[0][1]];
        let lines = f.lines.len();
        let b = block(
            &mut f,
            corner,
            100.0,
            &[
                (8.0, &[(60.0, "A", "{a}"), (40.0, "B", "{b}")]),
                (14.0, &[(100.0, "T", "{t}")]),
            ],
        );
        assert_eq!(
            b,
            [
                [corner[0] - 100.0, corner[1]],
                [corner[0], corner[1] + 22.0]
            ]
        );
        assert_eq!(f.lines.len(), lines + 1);
        let tail: Vec<&str> = f.texts[f.texts.len() - 6..]
            .iter()
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(tail, ["A", "{a}", "B", "{b}", "T", "{t}"]);
    }
}
