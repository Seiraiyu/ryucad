//! Dimensions and leaders drawn from sheet-space points and lines
//! (design 1357, moved from ryucad's drawings, design 417): arrowheads,
//! extension gaps, text 3 mm (ASME) or 3.5 mm (ISO) high, arrows outside
//! where the text doesn't leave them room, and a value's text at its
//! decimals. What a dimension measures is its caller's: ryucad measures
//! a model's image, ryueda a board.
//!
//! Every length is in sheet millimetres.

use crate::geom::{P, Path};
use crate::item::{Anchor, Item};
use crate::place::{addp, scale, sub};
use crate::style::{Colour, LineKind, Standard};
use crate::symbol::{self, Run};

/// How far apart stacked dimensions stand (design 417).
pub const DIM_GAP: f64 = 8.0;

/// The gap between a feature and its extension line.
pub const EXT_GAP: f64 = 1.5;

/// An arrowhead's length and width.
pub const ARROW: f64 = 3.0;
pub const ARROW_W: f64 = 1.0;

/// A text's size in `standard`: ISO 3.5 mm, ASME 3 mm (0.12 in).
pub fn text_size(standard: Standard) -> f64 {
    match standard {
        Standard::Iso => 3.5,
        Standard::Asme => 3.0,
    }
}

/// How far an extension line runs past its dimension line.
pub fn ext_past(standard: Standard) -> f64 {
    match standard {
        Standard::Iso => 2.0,
        Standard::Asme => 3.0,
    }
}

/// A line item of `kind` through `pts`, in `colour`.
pub fn stroke(style: Standard, kind: LineKind, pts: &[P], colour: Colour) -> Item {
    let mut s = style.stroke(kind);
    s.colour = colour;
    Item::Path {
        path: Path::polyline(pts, false),
        stroke: Some(s),
        fill: None,
    }
}

/// The text box of `runs` at `at` (on its baseline at `anchor`), at
/// `angle`.
pub fn text_box(runs: &[Run], at: P, size: f64, angle: f64, anchor: Anchor) -> [P; 2] {
    let w = symbol::width(runs, size);
    let x0 = match anchor {
        Anchor::Start => 0.0,
        Anchor::Middle => -w / 2.0,
        Anchor::End => -w,
    };
    let (asc, desc) = crate::font::extent(size);
    let (s, c) = ryu_math::sin_cos(angle);
    let corners = [[x0, desc], [x0 + w, desc], [x0 + w, asc], [x0, asc]]
        .map(|q| [at[0] + c * q[0] - s * q[1], at[1] + s * q[0] + c * q[1]]);
    let mut lo = corners[0];
    let mut hi = corners[0];
    for q in corners {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    [lo, hi]
}

/// What a dimension's text says: the runs on its line, deviations
/// stacked after it (upper, lower), and whether it is boxed (basic).
#[derive(Clone, Copy, Debug)]
pub struct Label<'a> {
    pub runs: &'a [Run],
    pub stack: Option<&'a (String, String)>,
    pub boxed: bool,
}

/// What a dimension or leader drew: its items, its dimension, extension
/// and leader lines, and its text boxes (what a lint reads).
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub items: Vec<Item>,
    pub lines: Vec<[P; 2]>,
    pub boxes: Vec<[P; 2]>,
}

/// Ten to the `p`, exactly (`p` at most 6).
fn ten(p: u32) -> f64 {
    [1.0, 10.0, 100.0, 1e3, 1e4, 1e5, 1e6][p.min(6) as usize]
}

/// `x` at `places` decimals, rounded half to even, `-0` as `0`;
/// `drop_lead` drops a leading zero (`.500`, ASME's inches).
pub fn decimal(x: f64, places: u32, drop_lead: bool) -> String {
    let k = ten(places);
    let mut r = (x * k).round_ties_even() / k;
    if r == 0.0 {
        r = 0.0;
    }
    let mut s = format!("{r:.*}", places as usize);
    if drop_lead {
        if let Some(t) = s.strip_prefix("0.") {
            s = format!(".{t}");
        } else if let Some(t) = s.strip_prefix("-0.") {
            s = format!("-.{t}");
        }
    }
    s
}

/// The decimals `x` needs, at most 6: `0.005` three.
pub fn needs(x: f64) -> u32 {
    (0u32..=6)
        .find(|p| {
            let k = ten(*p);
            ((x * k).round() / k - x).abs() <= 1e-9 * x.abs().max(1e-9)
        })
        .unwrap_or(6)
}

/// Draws a dimension's text `label` with its baseline's middle at `mid`
/// along unit `along` (ISO: along it, reading from below or the right;
/// ASME: level), the text `lift` above its line. Its items and text box.
pub fn text(standard: Standard, label: Label, mid: P, along: P, lift: f64) -> (Vec<Item>, [P; 2]) {
    let sz = text_size(standard);
    let mut angle = match standard {
        Standard::Asme => 0.0,
        Standard::Iso => ryu_math::atan2(along[1], along[0]),
    };
    // Read from below or from the right.
    if angle > std::f64::consts::FRAC_PI_2 + 1e-9 {
        angle -= std::f64::consts::PI;
    } else if angle <= -std::f64::consts::FRAC_PI_2 + 1e-9 {
        angle += std::f64::consts::PI;
    }
    let (s, c) = ryu_math::sin_cos(angle);
    let up = [-s, c];
    let base = match standard {
        Standard::Iso => addp(mid, scale(up, lift)),
        // ASME: centred on the line, which is broken round it.
        Standard::Asme => sub(mid, [0.0, sz * 0.36]),
    };
    let stroke = standard.stroke(LineKind::Dimension);
    let mut items = symbol::draw(
        label.runs,
        base,
        sz,
        angle,
        Anchor::Middle,
        Colour::BLACK,
        &stroke,
    );
    let mut bx = text_box(label.runs, base, sz, angle, Anchor::Middle);
    let w = symbol::width(label.runs, sz);
    if let Some((u, l)) = label.stack {
        let small = sz * 0.7;
        let x = addp(base, [c * (w / 2.0 + 0.8), s * (w / 2.0 + 0.8)]);
        for (t, dy) in [(u, small * 0.55), (l, -small * 0.75)] {
            let at = addp(x, scale(up, dy));
            items.push(Item::Text {
                text: t.clone(),
                at,
                size: small,
                angle,
                anchor: Anchor::Start,
                colour: Colour::BLACK,
            });
            let b = text_box(&[Run::Text(t.clone())], at, small, angle, Anchor::Start);
            bx = [
                [bx[0][0].min(b[0][0]), bx[0][1].min(b[0][1])],
                [bx[1][0].max(b[1][0]), bx[1][1].max(b[1][1])],
            ];
        }
    }
    if label.boxed {
        let [lo, hi] = bx;
        let (lo, hi) = ([lo[0] - 1.0, lo[1] - 1.0], [hi[0] + 1.0, hi[1] + 1.0]);
        items.push(Item::Path {
            path: Path::polyline(&[lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]], true),
            stroke: Some(standard.stroke(LineKind::Dimension)),
            fill: None,
        });
        bx = [lo, hi];
    }
    (items, bx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_half_to_even_and_drop_a_lead_when_asked() {
        assert_eq!(decimal(0.125, 2, false), "0.12");
        assert_eq!(decimal(-0.0001, 2, false), "0.00");
        assert_eq!(decimal(0.5, 3, true), ".500");
        assert_eq!(decimal(-0.5, 1, true), "-.5");
        assert_eq!(needs(0.005), 3);
        assert_eq!(needs(12.0), 0);
        assert_eq!(text_size(Standard::Iso), 3.5);
        assert_eq!(ext_past(Standard::Asme), 3.0);
    }
}
