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
use crate::place::{self, Clearance, View, addp, dotp, scale, sub, unit};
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

/// Which side of `feet` a linear dimension with no offset written stands:
/// `1` along `normal` where their middle lies that side of the view's
/// centre (or on it), else `-1`.
pub fn linear_side(view: &View, feet: [P; 2], normal: P) -> f64 {
    let mid = scale(addp(feet[0], feet[1]), 0.5);
    if dotp(sub(mid, view.at), normal) >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// The offset a linear dimension takes on `side` (from [`linear_side`])
/// as the `slot`th of its view's dimensions stacked that way: past the
/// view's box by [`DIM_GAP`] a slot, to a micrometre.
pub fn linear_offset(view: &View, feet: [P; 2], normal: P, side: f64, slot: usize) -> f64 {
    let reach = |s: f64| -> f64 {
        // How far along `s * normal` the view's box reaches past the feet.
        let corners = [
            view.bounds[0],
            [view.bounds[1][0], view.bounds[0][1]],
            view.bounds[1],
            [view.bounds[0][0], view.bounds[1][1]],
        ];
        let box_most = corners
            .iter()
            .map(|c| s * dotp(*c, normal))
            .fold(f64::NEG_INFINITY, f64::max);
        let feet_most = feet
            .iter()
            .map(|f| s * dotp(*f, normal))
            .fold(f64::NEG_INFINITY, f64::max);
        (box_most - feet_most).max(0.0)
    };
    let o = side * (reach(side) + DIM_GAP * (slot as f64 + 1.0));
    (o * 1000.0).round() / 1000.0
}

/// A linear dimension between `feet`, measured along unit `dir`, its line
/// standing along `normal` from them by `offset`; its text at `written`
/// (from the view's centre, slid onto the line), else between the
/// arrows, else past the second. What it drew, and its text's middle.
#[allow(clippy::too_many_arguments)]
pub fn linear(
    standard: Standard,
    label: Label,
    view: &View,
    feet: [P; 2],
    dir: P,
    normal: P,
    offset: f64,
    written: Option<P>,
) -> (Drawn, P) {
    let st = standard;
    let sz = text_size(standard);
    let s = if offset >= 0.0 { 1.0 } else { -1.0 };
    let line_at = feet
        .iter()
        .map(|f| s * dotp(*f, normal))
        .fold(f64::NEG_INFINITY, f64::max)
        * s
        + offset;
    let d = feet.map(|f| addp(f, scale(normal, line_at - dotp(f, normal))));
    let mut items = Vec::new();
    let mut lines = Vec::new();
    // Extension lines, from a gap off each foot to past the line.
    for (f, p) in feet.iter().zip(d.iter()) {
        let run = dotp(sub(*p, *f), normal) * s;
        if run > EXT_GAP {
            let a = addp(*f, scale(normal, s * EXT_GAP));
            let b = addp(*p, scale(normal, s * ext_past(standard)));
            items.push(stroke(st, LineKind::Dimension, &[a, b], Colour::BLACK));
            lines.push([a, b]);
        }
    }
    let span = sub(d[1], d[0]);
    let len = ryu_math::hypot(span[0], span[1]);
    let u = if len > 0.0 {
        scale(span, 1.0 / len)
    } else {
        dir
    };
    let tw = symbol::width(label.runs, sz);
    // Arrows inside where the text and both fit, else outside.
    let inside = len >= tw + 2.0 * ARROW + 2.0;
    let mid = match written {
        Some(w) => {
            let p = addp(view.at, w);
            let t = dotp(sub(p, d[0]), u);
            addp(d[0], scale(u, t))
        }
        None if inside => scale(addp(d[0], d[1]), 0.5),
        None => addp(d[1], scale(u, ARROW + 2.0 + tw / 2.0)),
    };
    let lift = 1.0;
    let (text_items, tb) = text(standard, label, mid, u, lift);
    // The dimension line, broken round ASME's level text.
    let mut segs: Vec<[P; 2]> = Vec::new();
    let (a0, a1) = if inside {
        (d[0], d[1])
    } else {
        (
            sub(d[0], scale(u, ARROW + 3.0)),
            addp(d[1], scale(u, ARROW + 3.0)),
        )
    };
    // Run on to the text when it stands outside.
    let (lo_t, hi_t) = {
        let t = dotp(sub(mid, d[0]), u);
        (t - tw / 2.0 - 1.0, t + tw / 2.0 + 1.0)
    };
    let (mut t0, mut t1) = (dotp(sub(a0, d[0]), u), dotp(sub(a1, d[0]), u));
    t0 = t0.min(lo_t + 1.0).min(0.0);
    t1 = t1.max(hi_t - 1.0).max(len);
    if standard == Standard::Asme {
        if lo_t > t0 {
            segs.push([addp(d[0], scale(u, t0)), addp(d[0], scale(u, lo_t))]);
        }
        if hi_t < t1 {
            segs.push([addp(d[0], scale(u, hi_t)), addp(d[0], scale(u, t1))]);
        }
    } else {
        segs.push([addp(d[0], scale(u, t0)), addp(d[0], scale(u, t1))]);
    }
    for sgm in &segs {
        items.push(stroke(st, LineKind::Dimension, sgm, Colour::BLACK));
        lines.push(*sgm);
    }
    let (in0, in1) = if inside {
        (scale(u, -1.0), u)
    } else {
        (u, scale(u, -1.0))
    };
    items.push(symbol::arrow(d[0], in0, ARROW, ARROW_W, Colour::BLACK));
    items.push(symbol::arrow(d[1], in1, ARROW, ARROW_W, Colour::BLACK));
    items.extend(text_items);
    (
        Drawn {
            items,
            lines,
            boxes: vec![tb],
        },
        mid,
    )
}

/// The way an ordinate's leader runs from its foot: up for a horizontal
/// ordinate, right for a vertical one.
fn ordinate_normal(horizontal: bool) -> P {
    if horizontal { [0.0, 1.0] } else { [1.0, 0.0] }
}

/// The offset an ordinate from `foot` takes with none written: to
/// [`DIM_GAP`] past the view's box (above it for a horizontal ordinate,
/// right of it for a vertical one), to a micrometre.
pub fn ordinate_offset(view: &View, foot: P, horizontal: bool) -> f64 {
    let n = ordinate_normal(horizontal);
    let edge = if horizontal {
        view.bounds[1][1]
    } else {
        view.bounds[1][0]
    };
    ((edge - dotp(foot, n) + DIM_GAP) * 1000.0).round() / 1000.0
}

/// The offset that puts an ordinate's text at `written` (from the view's
/// centre): its leader runs on to it, as a linear dimension's text slides
/// along its line. Not rounded.
pub fn ordinate_written(view: &View, foot: P, horizontal: bool, written: P) -> f64 {
    let n = ordinate_normal(horizontal);
    let t = dotp(sub(addp(view.at, written), foot), n);
    let s = if t >= 0.0 { 1.0 } else { -1.0 };
    t - s * 1.0
}

/// An ordinate dimension: a leader from `foot` square to its measuring
/// direction, to `offset`, with `runs` at its end. What it drew, and its
/// text's place.
pub fn ordinate(
    standard: Standard,
    runs: &[Run],
    foot: P,
    horizontal: bool,
    offset: f64,
) -> (Drawn, P) {
    let st = standard;
    let n = ordinate_normal(horizontal);
    let s = if offset >= 0.0 { 1.0 } else { -1.0 };
    let a = addp(foot, scale(n, s * EXT_GAP));
    let b = addp(foot, scale(n, offset));
    let mut items = vec![stroke(st, LineKind::Dimension, &[a, b], Colour::BLACK)];
    let angle = if horizontal {
        std::f64::consts::FRAC_PI_2
    } else {
        0.0
    };
    let sz = text_size(standard);
    let at = addp(b, scale(n, s * 1.0));
    let at = [
        at[0] + if horizontal { sz * 0.36 } else { 0.0 },
        at[1] - if horizontal { 0.0 } else { sz * 0.36 },
    ];
    let anchor = if s > 0.0 { Anchor::Start } else { Anchor::End };
    let stroke_d = st.stroke(LineKind::Dimension);
    items.extend(symbol::draw(
        runs,
        at,
        sz,
        angle,
        anchor,
        Colour::BLACK,
        &stroke_d,
    ));
    let tb = text_box(runs, at, sz, angle, anchor);
    (
        Drawn {
            items,
            lines: vec![[a, b]],
            boxes: vec![tb],
        },
        at,
    )
}

/// A leader from `tip` to a shoulder at `t`, `lines` of text `sz` high
/// past it.
pub fn leader(standard: Standard, lines: &[Vec<Run>], tip: P, t: P, sz: f64) -> Drawn {
    let st = standard;
    let right = t[0] >= tip[0];
    let shoulder_end = addp(t, [if right { 3.0 } else { -3.0 }, 0.0]);
    let mut items = vec![stroke(
        st,
        LineKind::Dimension,
        &[tip, t, shoulder_end],
        Colour::BLACK,
    )];
    items.push(symbol::arrow(
        tip,
        unit(sub(tip, t)),
        ARROW,
        ARROW_W,
        Colour::BLACK,
    ));
    let anchor = if right { Anchor::Start } else { Anchor::End };
    let x = addp(shoulder_end, [if right { 1.0 } else { -1.0 }, 0.0]);
    let stroke_d = st.stroke(LineKind::Dimension);
    let mut boxes = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let at = [x[0], x[1] - sz * 0.36 - 1.6 * sz * i as f64];
        items.extend(symbol::draw(
            l,
            at,
            sz,
            0.0,
            anchor,
            Colour::BLACK,
            &stroke_d,
        ));
        boxes.push(text_box(l, at, sz, 0.0, anchor));
    }
    Drawn {
        items,
        boxes,
        lines: vec![[tip, t], [t, shoulder_end]],
    }
}

/// Lines of text past a shoulder at `written` (from the view's centre);
/// else 12 mm out and up from `tip`, away from the view's centre, moved
/// clear of the sheet's `room` where that isn't (#662). A leader goes to
/// `tip`, ending in an arrow. What it drew, and its shoulder's place from
/// the view's centre.
pub fn leader_at<'s>(
    standard: Standard,
    room: &dyn Fn() -> Clearance<'s>,
    view: &View,
    lines: &[Vec<Run>],
    tip: P,
    written: Option<P>,
    sz: f64,
) -> (Drawn, P) {
    let away = unit(sub(tip, view.at));
    let away = if away[0].abs() < 1e-9 && away[1].abs() < 1e-9 {
        [1.0, 1.0]
    } else {
        away
    };
    let t = match written {
        Some(w) => addp(view.at, w),
        None => {
            let first = addp(
                tip,
                [
                    12.0 * away[0].signum().max(-1.0),
                    12.0 * if away[1] >= 0.0 { 1.0 } else { -1.0 },
                ],
            );
            let room = room();
            place::leader(view, tip, first, |t| {
                let d = leader(standard, lines, tip, t, sz);
                room.clear(&d.boxes, &d.lines)
            })
        }
    };
    (leader(standard, lines, tip, t, sz), sub(t, view.at))
}

/// A radius or diameter on a circle seen as one, of centre `centre` and
/// radius `r` on the sheet: a leader from outside to the circle, its
/// arrow on the circle, its text past a shoulder at `written` (from the
/// view's centre), else up and right, clear of `room`. What it drew, and
/// its shoulder's place from the view's centre.
#[allow(clippy::too_many_arguments)]
pub fn radial<'s>(
    standard: Standard,
    room: &dyn Fn() -> Clearance<'s>,
    view: &View,
    runs: &[Run],
    centre: P,
    r: f64,
    written: Option<P>,
) -> (Drawn, P) {
    let sz = text_size(standard);
    let lines = [runs.to_vec()];
    // The leader runs from the centre towards the text, so a written place
    // decides the tip too: each candidate is laid with the tip it will
    // have once its place is written back (#662).
    let tip_for = |t: P| addp(centre, scale(unit(sub(t, centre)), r));
    let t = match written {
        Some(w) => addp(view.at, w),
        None => {
            let w = [
                std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
            ];
            let tip = addp(centre, scale(w, r));
            let first = addp(centre, scale(w, r + 10.0));
            let room = room();
            place::leader(view, tip, first, |t| {
                let d = leader(standard, &lines, tip_for(t), t, sz);
                room.clear(&d.boxes, &d.lines)
            })
        }
    };
    leader_at(
        standard,
        room,
        view,
        &lines,
        tip_for(t),
        Some(sub(t, view.at)),
        sz,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(t: &str) -> Vec<Run> {
        vec![Run::Text(t.into())]
    }

    const VIEW: View = View {
        at: [100.0, 100.0],
        bounds: [[50.0, 50.0], [150.0, 150.0]],
    };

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

    #[test]
    fn a_linear_dimension_stacks_past_its_view_with_arrows_inside_where_they_fit() {
        let feet = [[50.0, 150.0], [150.0, 150.0]];
        let normal = [0.0, 1.0];
        let side = linear_side(&VIEW, feet, normal);
        assert_eq!(side, 1.0);
        assert_eq!(linear_offset(&VIEW, feet, normal, side, 0), DIM_GAP);
        assert_eq!(linear_offset(&VIEW, feet, normal, side, 1), 2.0 * DIM_GAP);
        let r = runs("100");
        let label = Label {
            runs: &r,
            stack: None,
            boxed: false,
        };
        let (d, mid) = linear(
            Standard::Iso,
            label,
            &VIEW,
            feet,
            [1.0, 0.0],
            normal,
            8.0,
            None,
        );
        assert_eq!(mid, [100.0, 158.0]);
        // Two extension lines and one unbroken ISO line.
        assert_eq!(d.lines.len(), 3);
        assert_eq!(d.boxes.len(), 1);
        // ASME breaks its line round the level text.
        let (a, _) = linear(
            Standard::Asme,
            label,
            &VIEW,
            feet,
            [1.0, 0.0],
            normal,
            8.0,
            None,
        );
        assert_eq!(a.lines.len(), 4);
        // A short span puts its arrows and text outside.
        let short = [[100.0, 150.0], [101.0, 150.0]];
        let (_, mid) = linear(
            Standard::Iso,
            label,
            &VIEW,
            short,
            [1.0, 0.0],
            normal,
            8.0,
            None,
        );
        assert!(mid[0] > 101.0);
    }

    #[test]
    fn an_ordinate_runs_past_its_view_and_takes_a_written_place() {
        let foot = [80.0, 150.0];
        let o = ordinate_offset(&VIEW, foot, true);
        assert_eq!(o, DIM_GAP);
        let (d, at) = ordinate(Standard::Asme, &runs("30"), foot, true, o);
        assert_eq!(d.lines, vec![[[80.0, 151.5], [80.0, 158.0]]]);
        assert_eq!(at[1], 159.0);
        assert_eq!(ordinate_written(&VIEW, foot, true, [-20.0, 70.0]), 19.0);
    }

    #[test]
    fn a_leader_takes_its_written_place_or_one_clear_of_the_room() {
        let room = || Clearance::new(&[], Vec::new(), [[0.0, 0.0], [400.0, 300.0]], &[]);
        let lines = [runs("4X ⌀5")];
        let (d, at) = leader_at(
            Standard::Asme,
            &room,
            &VIEW,
            &lines,
            [150.0, 150.0],
            None,
            3.0,
        );
        assert_eq!(at, [62.0, 62.0]);
        assert_eq!(d.lines[0], [[150.0, 150.0], [162.0, 162.0]]);
        let (_, at) = leader_at(
            Standard::Asme,
            &room,
            &VIEW,
            &lines,
            [150.0, 150.0],
            Some([10.0, 70.0]),
            3.0,
        );
        assert_eq!(at, [10.0, 70.0]);
        let (d, at) = radial(
            Standard::Iso,
            &room,
            &VIEW,
            &runs("R5"),
            [100.0, 100.0],
            5.0,
            None,
        );
        assert!((at[0] - (5.0 + 10.0) * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        // Its arrow stands on the circle.
        let tip = d.lines[0][0];
        assert!((ryu_math::hypot(tip[0] - 100.0, tip[1] - 100.0) - 5.0).abs() < 1e-9);
    }
}
