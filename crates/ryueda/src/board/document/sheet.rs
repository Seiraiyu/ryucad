//! A board document's sheet (design 1357): `ryu_draw::frame`'s border and
//! zones for its paper and standard, and ryueda's own title block
//! (`pdf::title_items`, as schematics draw it) in the frame's lower right,
//! moved from schematic nanometres to sheet millimetres.

use super::Sheet;
use ryu_draw::geom::Path;
use ryu_draw::{Anchor, Colour, Item, LineKind, P, Standard, Stroke};

/// A sheet's paper, the area inside its border, what no view or table may
/// cover (the title block), and the frame's items.
#[derive(Clone, Debug)]
pub struct Frame {
    pub paper: P,
    pub area: [P; 2],
    pub keep_out: Vec<[P; 2]>,
    pub items: Vec<Item>,
}

/// The title block's size, millimetres (`pdf::TITLE_W`, `TITLE_H`).
pub const TITLE: P = [
    crate::pdf::TITLE_W as f64 / 1e6,
    crate::pdf::TITLE_H as f64 / 1e6,
];

fn colour(c: ryusch::style::Rgb) -> Colour {
    Colour(c.0, c.1, c.2)
}

/// ryusch's paint items (nanometres) as `ryu_draw` items in millimetres,
/// moved by `by`. A title block holds polylines and text only.
pub fn from_paint(items: &[ryusch::paint::Item], by: P) -> Vec<Item> {
    use ryusch::paint::Item as I;
    let mm = |p: [i64; 2]| [p[0] as f64 / 1e6 + by[0], p[1] as f64 / 1e6 + by[1]];
    items
        .iter()
        .filter_map(|it| match it {
            I::Polyline {
                points,
                stroke,
                fill,
                width,
                dash,
            } => {
                let pts: Vec<P> = points.iter().map(|p| mm(*p)).collect();
                let closed = pts.len() > 2 && pts.first() == pts.last();
                Some(Item::Path {
                    path: Path::polyline(&pts[..pts.len() - usize::from(closed)], closed),
                    stroke: Some(Stroke {
                        colour: colour(*stroke),
                        width: *width as f64 / 1e6,
                        dash: if *dash { vec![1.0, 1.0] } else { Vec::new() },
                        kind: Some(LineKind::Thin),
                    }),
                    fill: fill.map(colour),
                })
            }
            I::Text {
                text,
                at,
                size,
                anchor,
                vertical,
                colour: c,
                ..
            } => Some(Item::Text {
                text: text.clone(),
                at: mm(*at),
                size: *size as f64 / 1e6,
                angle: if *vertical {
                    std::f64::consts::FRAC_PI_2
                } else {
                    0.0
                },
                anchor: match anchor {
                    ryusch::font::Anchor::Start => Anchor::Start,
                    ryusch::font::Anchor::Middle => Anchor::Middle,
                    ryusch::font::Anchor::End => Anchor::End,
                },
                colour: colour(*c),
            }),
            _ => None,
        })
        .collect()
}

/// `sheet`'s frame in `standard` with `title` in its block.
pub fn frame(sheet: &Sheet, standard: Standard, title: &crate::pdf::TitleBlock) -> Frame {
    let f = ryu_draw::frame::sheet(sheet.paper(), sheet.orientation.draw(), standard);
    let paper = f.size.paper(f.orientation);
    let line = |kind: LineKind, pts: &[P]| {
        let closed = pts.len() > 2 && pts.first() == pts.last();
        Item::Path {
            path: Path::polyline(&pts[..pts.len() - usize::from(closed)], closed),
            stroke: Some(standard.stroke(kind)),
            fill: None,
        }
    };
    let mut items: Vec<Item> = f.lines.iter().map(|l| line(LineKind::Visible, l)).collect();
    items.extend(f.thin.iter().map(|l| line(LineKind::Thin, l)));
    items.extend(f.texts.iter().map(|t| Item::Text {
        text: t.text.clone(),
        at: t.at,
        size: t.size,
        angle: 0.0,
        anchor: t.anchor,
        colour: Colour::BLACK,
    }));
    // `title_items` puts the block's lower right corner at the schematic
    // border (`schem::BORDER`) from the paper's: move it to the frame's.
    let border = crate::schem::BORDER as f64 / 1e6;
    let paper_nm = [
        (paper[0] * 1e6).round() as i64,
        (paper[1] * 1e6).round() as i64,
    ];
    let by = [f.area[1][0] - (paper[0] - border), f.area[0][1] - border];
    items.extend(from_paint(&crate::pdf::title_items(paper_nm, title), by));
    let corner = [f.area[1][0], f.area[0][1]];
    Frame {
        paper,
        area: f.area,
        keep_out: vec![[
            [corner[0] - TITLE[0], corner[1]],
            [corner[0], corner[1] + TITLE[1]],
        ]],
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_block_sits_in_the_frames_lower_right_corner() {
        for (size, std) in [
            ("ansi_b", Standard::Asme),
            ("ansi_c", Standard::Asme),
            ("iso_a3", Standard::Iso),
        ] {
            let sheet = Sheet {
                size: size.into(),
                orientation: Default::default(),
                scale: None,
            };
            let t = crate::pdf::TitleBlock {
                title: "Fab".into(),
                revision: "R7".into(),
                ..Default::default()
            };
            let f = frame(&sheet, std, &t);
            let k = f.keep_out[0];
            assert_eq!(k[1][0], f.area[1][0], "{size}");
            assert_eq!(k[0][1], f.area[0][1], "{size}");
            assert!(
                (k[1][0] - k[0][0] - 140.0).abs() < 1e-9 && (k[1][1] - k[0][1] - 16.0).abs() < 1e-9
            );
            // The title texts lie in its keep-out ("R7" isn't a zone letter).
            let texts: Vec<_> = f
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Text { text, at, .. } => Some((text.clone(), *at)),
                    _ => None,
                })
                .collect();
            assert!(texts.iter().any(|(t, _)| t == "R7"));
            for (t, at) in texts.iter().filter(|(t, _)| t == "R7" || t == "Fab") {
                assert!(
                    at[0] > k[0][0] && at[0] < k[1][0] && at[1] > k[0][1] && at[1] < k[1][1],
                    "{t}"
                );
            }
        }
    }
}
