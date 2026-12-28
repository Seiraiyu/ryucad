//! SVG of a block's sheets: what [`crate::paint`] says each draws, in
//! Inter at each text's measured width, on the block's canvas, in each
//! sheet's look (plan 2.E). Coordinates are written as exact
//! decimal millimetres, so the same layout gives the same bytes
//! everywhere.

use crate::font::{self, Font, SIZE, Weight};
use crate::geom::{GRID, Nm, Point, Rect, mm};
use crate::input::Block;
use crate::label;
use crate::layout::Layout;
use crate::paint::{DASH, Item};
use crate::shape::Shape;
use crate::style::{Look, Rgb, Role};
use std::fmt::Write;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Points on a sheet to the SVG's frame: y down from the canvas's top.
struct Frame {
    origin: Point,
    top: Nm,
}

impl Frame {
    fn x(&self, x: Nm) -> String {
        mm(self.origin[0] + x)
    }

    fn y(&self, y: Nm) -> String {
        mm(self.top - (self.origin[1] + y))
    }

    fn p(&self, p: Point) -> String {
        format!("{},{}", self.x(p[0]), self.y(p[1]))
    }
}

/// A text element: upright or turned a quarter (reading upwards).
#[allow(clippy::too_many_arguments)]
fn text_el(
    out: &mut String,
    f: &Frame,
    s: &str,
    at: Point,
    size: Nm,
    anchor: &str,
    vertical: bool,
    colour: Rgb,
    bold: bool,
) {
    let weight = if bold {
        Weight::SemiBold
    } else {
        Weight::Regular
    };
    let w = font::width_in(s, Font { size, weight }).max(1);
    let colour = colour.hex();
    let heavy = if bold { " font-weight=\"600\"" } else { "" };
    let (x, y) = (f.x(at[0]), f.y(at[1]));
    let turn = if vertical {
        format!(" transform=\"rotate(-90 {x} {y})\"")
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "<text x=\"{x}\" y=\"{y}\" font-size=\"{}\"{heavy} text-anchor=\"{anchor}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\" fill=\"{colour}\"{turn}>{}</text>",
        mm(size),
        mm(w),
        esc(s)
    );
}

#[allow(clippy::too_many_arguments)]
fn polyline_wide(
    out: &mut String,
    f: &Frame,
    pts: &[Point],
    stroke: Rgb,
    fill: Option<Rgb>,
    width: Nm,
    dash: bool,
) {
    let list: Vec<String> = pts.iter().map(|p| f.p(*p)).collect();
    let fill = fill.map_or_else(|| "none".to_owned(), Rgb::hex);
    let dashed = if dash {
        format!(" stroke-dasharray=\"{} {}\"", mm(DASH[0]), mm(DASH[1]))
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "<polyline points=\"{}\" fill=\"{fill}\" stroke=\"{}\" stroke-width=\"{}\"{dashed} stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
        list.join(" "),
        stroke.hex(),
        mm(width)
    );
}

/// The circle through three points, if they aren't on a line.
fn circle(a: Point, b: Point, c: Point) -> Option<([f64; 2], f64)> {
    let (ax, ay, bx, by, cx, cy) = (
        a[0] as f64,
        a[1] as f64,
        b[0] as f64,
        b[1] as f64,
        c[0] as f64,
        c[1] as f64,
    );
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d == 0.0 {
        return None;
    }
    let sq = |x: f64, y: f64| x * x + y * y;
    let ux = (sq(ax, ay) * (by - cy) + sq(bx, by) * (cy - ay) + sq(cx, cy) * (ay - by)) / d;
    let uy = (sq(ax, ay) * (cx - bx) + sq(bx, by) * (ax - cx) + sq(cx, cy) * (bx - ax)) / d;
    let r = ((ax - ux) * (ax - ux) + (ay - uy) * (ay - uy)).sqrt();
    Some(([ux, uy], r))
}

fn hex_or_none(c: &Option<Rgb>) -> String {
    c.map_or_else(|| "none".to_owned(), Rgb::hex)
}

/// Standard Base64 with padding: a logo's bytes in a data URI.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(ABC[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// One item, in the SVG's frame.
fn item(out: &mut String, f: &Frame, it: &Item) {
    match it {
        Item::Polyline {
            points,
            stroke,
            fill,
            width,
            dash,
        } => polyline_wide(out, f, points, *stroke, *fill, *width, *dash),
        Item::Bus {
            points,
            stroke,
            width,
        } => polyline_wide(out, f, points, *stroke, None, *width, false),
        Item::Circle {
            center,
            radius,
            stroke: Some(stroke),
            fill,
            width,
        } => {
            let _ = writeln!(
                out,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\"/>",
                f.x(center[0]),
                f.y(center[1]),
                mm(*radius),
                hex_or_none(fill),
                stroke.hex(),
                mm(*width)
            );
        }
        Item::Circle {
            center,
            radius,
            stroke: None,
            fill,
            ..
        } => {
            let _ = writeln!(
                out,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\"/>",
                f.x(center[0]),
                f.y(center[1]),
                mm(*radius),
                hex_or_none(fill),
            );
        }
        Item::Arc {
            start: a,
            mid: b,
            end: c,
            stroke,
            width,
        } => {
            let (a, b, c) = (*a, *b, *c);
            let Some((center, r)) = circle(a, b, c) else {
                polyline_wide(out, f, &[a, b, c], *stroke, None, *width, false);
                return;
            };
            // Counterclockwise here (y up) is clockwise on screen.
            let cross = |p: [f64; 2]| {
                (c[0] - a[0]) as f64 * (p[1] - a[1] as f64)
                    - (c[1] - a[1]) as f64 * (p[0] - a[0] as f64)
            };
            let mid = cross([b[0] as f64, b[1] as f64]);
            let sweep = i32::from(mid < 0.0);
            // More than half a turn when the middle point and the centre
            // are on the same side of the chord.
            let large = i32::from(mid * cross(center) > 0.0);
            let rr = mm(r.round() as Nm);
            let _ = writeln!(
                out,
                "<path d=\"M{} A{rr},{rr} 0 {large} {sweep} {}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"/>",
                f.p(a),
                f.p(c),
                stroke.hex(),
                mm(*width)
            );
        }
        Item::Bezier {
            points,
            stroke,
            width,
        } => {
            let p: Vec<String> = points.iter().map(|q| f.p(*q)).collect();
            let _ = writeln!(
                out,
                "<path d=\"M{} C{} {} {}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"/>",
                p[0],
                p[1],
                p[2],
                p[3],
                stroke.hex(),
                mm(*width)
            );
        }
        Item::Frame {
            rect,
            title_tab,
            stroke,
            paper,
            width,
            frame,
        } => {
            let corners = |r: &Rect| {
                vec![
                    r.min,
                    [r.max[0], r.min[1]],
                    r.max,
                    [r.min[0], r.max[1]],
                    r.min,
                ]
            };
            if *frame {
                let list: Vec<String> = corners(rect).iter().map(|p| f.p(*p)).collect();
                let _ = writeln!(
                    out,
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-dasharray=\"{} {}\"/>",
                    list.join(" "),
                    stroke.hex(),
                    mm(*width),
                    mm(DASH[0]),
                    mm(DASH[1]),
                );
            }
            if let Some(tab) = title_tab {
                polyline_wide(out, f, &corners(tab), *stroke, Some(*paper), *width, false);
            }
        }
        Item::Text {
            text,
            at,
            size,
            anchor,
            vertical,
            colour,
            bold,
        } => {
            let anchor = match anchor {
                font::Anchor::Start => "start",
                font::Anchor::Middle => "middle",
                font::Anchor::End => "end",
            };
            text_el(out, f, text, *at, *size, anchor, *vertical, *colour, *bold);
        }
        Item::Image { rect, png } => {
            let _ = writeln!(
                out,
                "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,{}\"/>",
                f.x(rect.min[0]),
                f.y(rect.max[1]),
                mm(rect.width()),
                mm(rect.height()),
                base64(png)
            );
        }
        Item::Begin(layer) => {
            let _ = writeln!(out, "<g data-layer=\"{}\">", layer.key());
        }
        Item::End => {
            let _ = writeln!(out, "</g>");
        }
    }
}

/// Draws the sheets `which` (all when empty) of a block's layout, side by
/// side as the canvas places them.
pub fn draw(block: &Block, layout: &Layout, which: &[&str]) -> String {
    draw_looks(block, layout, which, false, &|_| Look::default())
}

/// [`draw`] in each sheet's look (`look_of(sheet id)`), its view cropped
/// to what it draws when `fit`.
pub fn draw_looks(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    fit: bool,
    look_of: &dyn Fn(&str) -> Look,
) -> String {
    draw_with(
        block,
        layout,
        which,
        fit,
        look_of,
        &|sid, look| crate::paint::sheet_in(block, layout, sid, look),
        None,
    )
}

/// [`draw_looks`], each sheet painted by `paint_of` (a compare's marked
/// painting), and with `data_ref` each owner's items in a
/// `<g data-ref="…">` of its reference path (plan 4.B).
pub fn draw_with(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    fit: bool,
    look_of: &dyn Fn(&str) -> Look,
    paint_of: &dyn Fn(&str, &Look) -> crate::paint::Painted,
    data_ref: Option<&dyn Fn(&str) -> String>,
) -> String {
    let view = if fit {
        drawn(block, layout, which, look_of)
    } else {
        None
    };
    draw_in(block, layout, which, view, look_of, paint_of, data_ref)
}

/// Where the sheets `which` (all when empty) draw anything, on the
/// canvas: parts, text, labels, wires, regions' frames with their titles
/// and notes, a few steps round them. A frame its sheet's look doesn't
/// draw takes no room.
pub fn drawn(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    look_of: &dyn Fn(&str) -> Look,
) -> Option<Rect> {
    let on = |s: &str| which.is_empty() || which.contains(&s);
    let at = |s: &str| layout.sheets.get(s).map_or([0, 0], |x| x.at);
    let mut boxes: Vec<Rect> = Vec::new();
    for part in &block.parts {
        let Some(x) = layout.placed.get(&part.key).filter(|x| on(&x.sheet)) else {
            continue;
        };
        let o = at(&x.sheet);
        boxes.push(
            Shape::of(part, crate::geom::Place::new(x.at, x.rotation, x.mirror))
                .extent
                .shift(o),
        );
        if let Some(fields) = layout.text.get(&part.key) {
            for (field, line) in part.fields() {
                if let Some(p) = fields.get(field) {
                    boxes.push(line.boxed(*p).shift(o));
                }
            }
        }
    }
    for (key, list) in &layout.labels {
        for l in list.iter().filter(|l| on(&l.sheet)) {
            boxes.push(label::boxed(block, key, l).shift(at(&l.sheet)));
        }
    }
    for by_sheet in layout.routes.values() {
        for (s, runs) in by_sheet.iter().filter(|(s, _)| on(s)) {
            for run in runs {
                boxes.extend(Rect::of(run.iter().copied()).map(|r| r.shift(at(s))));
            }
        }
    }
    for (rid, r) in layout.regions.iter().filter(|(_, r)| on(&r.sheet)) {
        let b = crate::paint::region_box(rid, r, &look_of(&r.sheet));
        boxes.extend(b.map(|b| b.shift(at(&r.sheet))));
    }
    for (id, n) in layout.notes.iter().filter(|(_, n)| on(&n.sheet)) {
        if let Some(text) = block.note_text(id) {
            boxes.push(crate::paint::note_box(text, n.at).shift(at(&n.sheet)));
        }
    }
    boxes
        .into_iter()
        .reduce(Rect::union)
        .map(|r| r.grow(4 * GRID))
}

/// Where sheet `sheet` draws anything, from the sheet's own corner (its
/// place on the canvas taken off), as [`drawn`] grows it: so revisions
/// whose canvases place the sheet apart can be framed together. `None`
/// when the layout has no such sheet or it draws nothing. A region's frame
/// counts whatever the sheet's look, so the revisions' boxes compare.
pub fn drawn_on(block: &Block, layout: &Layout, sheet: &str) -> Option<Rect> {
    let at = layout.sheets.get(sheet)?.at;
    drawn(block, layout, &[sheet], &|_| Look::default()).map(|r| r.shift([-at[0], -at[1]]))
}

/// [`draw_with`] with its view given: `Some` a box on the canvas to crop
/// to (`render --frame`'s union), `None` the whole canvas.
pub fn draw_within(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    view: Option<Rect>,
    look_of: &dyn Fn(&str) -> Look,
    paint_of: &dyn Fn(&str, &Look) -> crate::paint::Painted,
    data_ref: Option<&dyn Fn(&str) -> String>,
) -> String {
    draw_in(block, layout, which, view, look_of, paint_of, data_ref)
}

/// [`draw`], its view cropped to what it draws ([`drawn`]).
pub fn draw_fit(block: &Block, layout: &Layout, which: &[&str]) -> String {
    draw_looks(block, layout, which, true, &|_| Look::default())
}

/// The canvas a picture of sheets `which` (all when empty) spans: their
/// areas, unioned, six grid steps round them.
fn canvas_bounds(block: &Block, layout: &Layout, which: &[&str]) -> Rect {
    let pad = 6 * GRID;
    layout
        .sheets
        .iter()
        .filter(|(id, _)| which.is_empty() || which.contains(&id.as_str()))
        .map(|(_, s)| {
            let a = block.area_of(s);
            Rect::new(s.at, [s.at[0] + a[0], s.at[1] + a[1]])
        })
        .reduce(Rect::union)
        .unwrap_or(Rect::new([0, 0], block.sheet))
        .grow(pad)
}

/// Where point `at` of sheet `sheet` (in the sheet's own frame) is in a
/// picture of sheets `which` (all when empty), in its SVG's user units
/// (millimetres, y down), whatever its view crops: so marks can be drawn
/// over a picture (ryueda 19.A's comment pins). `None` for a sheet the
/// layout hasn't.
pub fn picture_point(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    sheet: &str,
    at: [Nm; 2],
) -> Option<[f64; 2]> {
    let s = layout.sheets.get(sheet)?;
    let b = canvas_bounds(block, layout, which);
    let to_mm = |v: Nm| v as f64 / 1e6;
    Some([
        to_mm(s.at[0] + at[0] - b.min[0]),
        to_mm(b.max[1] - (s.at[1] + at[1])),
    ])
}

/// A sheet's page (plan 18.A): its paper's size, where the sheet's
/// drawing area's lower left sits on it, and what the paper draws there
/// (border, zones, title block) in the paper's frame.
pub struct SheetPaper {
    pub size: [Nm; 2],
    pub origin: Point,
    pub items: Vec<Item>,
}

/// The sheets `which` (all when empty) of a block, each on its paper as
/// a page, side by side in canvas order ([`crate::canvas::order`], the
/// PDF's), tops lined up, [`crate::canvas::GAP`] apart.
pub fn draw_on_paper(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    look_of: &dyn Fn(&str) -> Look,
    paint_of: &dyn Fn(&str, &Look) -> crate::paint::Painted,
    paper_of: &dyn Fn(&str) -> SheetPaper,
) -> String {
    let _ = block;
    let order: Vec<String> = crate::canvas::order(layout)
        .into_iter()
        .filter(|s| which.is_empty() || which.contains(&s.as_str()))
        .collect();
    let pages: Vec<(&String, SheetPaper)> = order.iter().map(|s| (s, paper_of(s))).collect();
    let pad = 6 * GRID;
    let gap = crate::canvas::GAP;
    let tallest = pages.iter().map(|(_, p)| p.size[1]).max().unwrap_or(0);
    let wide: Nm =
        pages.iter().map(|(_, p)| p.size[0]).sum::<Nm>() + gap * (pages.len() as Nm - 1).max(0);
    let (w, h) = (wide + 2 * pad, tallest + 2 * pad);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}mm\" height=\"{}mm\" font-family=\"Inter, sans-serif\">",
        mm(w),
        mm(h),
        mm(w),
        mm(h)
    );
    let canvas = order
        .first()
        .map_or_else(Look::default, |s| look_of(s))
        .role(Role::Canvas);
    let _ = writeln!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
        mm(w),
        mm(h),
        canvas.hex()
    );
    let mut x = pad;
    for (sid, sp) in &pages {
        let look = look_of(sid);
        let bottom = h - pad - sp.size[1];
        let paper = Frame {
            origin: [x, bottom],
            top: h,
        };
        let _ = writeln!(out, "<g id=\"sheet-{}\">", esc(sid));
        let _ = writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
            paper.x(0),
            paper.y(sp.size[1]),
            mm(sp.size[0]),
            mm(sp.size[1]),
            look.role(Role::Paper).hex()
        );
        for it in &sp.items {
            item(&mut out, &paper, it);
        }
        let sheet = Frame {
            origin: [x + sp.origin[0], bottom + sp.origin[1]],
            top: h,
        };
        for it in &paint_of(sid, &look).items {
            item(&mut out, &sheet, it);
        }
        let _ = writeln!(out, "</g>");
        x += sp.size[0] + gap;
    }
    let _ = writeln!(out, "</svg>");
    out
}

fn draw_in(
    block: &Block,
    layout: &Layout,
    which: &[&str],
    view: Option<Rect>,
    look_of: &dyn Fn(&str) -> Look,
    paint_of: &dyn Fn(&str, &Look) -> crate::paint::Painted,
    data_ref: Option<&dyn Fn(&str) -> String>,
) -> String {
    let sheets: Vec<(&String, &crate::layout::Sheet)> = layout
        .sheets
        .iter()
        .filter(|(id, _)| which.is_empty() || which.contains(&id.as_str()))
        .collect();
    let bounds = canvas_bounds(block, layout, which);
    let mut out = String::new();
    // The view: the whole canvas, or a box on it (y down from the top).
    let (vx, vy, vw, vh) = match view {
        Some(v) => (
            v.min[0] - bounds.min[0],
            bounds.max[1] - v.max[1],
            v.width(),
            v.height(),
        ),
        None => (0, 0, bounds.width(), bounds.height()),
    };
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}mm\" height=\"{}mm\" font-family=\"Inter, sans-serif\">",
        mm(vx),
        mm(vy),
        mm(vw),
        mm(vh),
        mm(vw),
        mm(vh)
    );
    let canvas = sheets
        .first()
        .map_or_else(Look::default, |(sid, _)| look_of(sid))
        .role(Role::Canvas);
    let _ = writeln!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
        mm(bounds.width()),
        mm(bounds.height()),
        canvas.hex()
    );
    for (sid, sheet) in sheets {
        let f = Frame {
            origin: [sheet.at[0] - bounds.min[0], sheet.at[1] - bounds.min[1]],
            top: bounds.height(),
        };
        let look = look_of(sid);
        let size = block.area_of(sheet);
        let _ = writeln!(out, "<g id=\"sheet-{}\">", esc(sid));
        let _ = writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
            f.x(0),
            f.y(size[1]),
            mm(size[0]),
            mm(size[1]),
            look.role(Role::Paper).hex()
        );
        text_el(
            &mut out,
            &f,
            &sheet.name,
            [0, size[1] + GRID],
            SIZE,
            "start",
            false,
            look.role(Role::Name),
            false,
        );
        let painted = paint_of(sid, &look);
        match data_ref {
            None => {
                for it in &painted.items {
                    item(&mut out, &f, it);
                }
            }
            Some(r) => {
                let mut open: Option<&str> = None;
                for (it, o) in painted.items.iter().zip(&painted.owners) {
                    let want = match it {
                        Item::Begin(_) | Item::End => None,
                        _ => o.as_deref(),
                    };
                    if want != open {
                        if open.is_some() {
                            out.push_str("</g>\n");
                        }
                        if let Some(k) = want {
                            let _ = writeln!(out, "<g data-ref=\"{}\">", esc(&r(k)));
                        }
                        open = want;
                    }
                    item(&mut out, &f, it);
                }
                if open.is_some() {
                    out.push_str("</g>\n");
                }
            }
        }
        let _ = writeln!(out, "</g>");
    }
    let _ = writeln!(out, "</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_paper_sheets_are_pages_side_by_side_with_their_paper_items() {
        let b = crate::testing::seeded(2, 4);
        let out = crate::engine::lay_out(&b).unwrap();
        let paper = |sid: &str| SheetPaper {
            size: [420_000_000, 297_000_000],
            origin: [10_000_000, 30_000_000],
            items: vec![Item::Text {
                text: format!("TB {sid}"),
                at: [300_000_000, 15_000_000],
                size: 2_500_000,
                anchor: crate::font::Anchor::Start,
                vertical: false,
                colour: Rgb(0, 0, 0),
                bold: false,
            }],
        };
        let svg = draw_on_paper(
            &b,
            &out.layout,
            &[],
            &|_| Look::default(),
            &|sid, look| crate::paint::sheet_in(&b, &out.layout, sid, look),
            &paper,
        );
        for sid in out.layout.sheets.keys() {
            assert!(svg.contains(&format!(">TB {sid}<")), "{sid}");
        }
        let n = out.layout.sheets.len() as i64;
        let pad = 6 * GRID;
        let want_w = n * 420_000_000 + (n - 1) * crate::canvas::GAP + 2 * pad;
        assert!(
            svg.contains(&format!("width=\"{}mm\"", mm(want_w))),
            "{}",
            &svg[..200]
        );
    }

    #[test]
    fn an_image_is_a_data_uri_in_its_rect() {
        let mut out = String::new();
        let f = Frame {
            origin: [0, 0],
            top: 20_000_000,
        };
        item(
            &mut out,
            &f,
            &Item::Image {
                rect: Rect::new([1_000_000, 2_000_000], [5_000_000, 4_000_000]),
                png: std::sync::Arc::from(&b"\x89PNG"[..]),
            },
        );
        assert_eq!(
            out,
            "<image x=\"1\" y=\"16\" width=\"4\" height=\"2\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,iVBORw==\"/>\n"
        );
    }

    #[test]
    fn base64_is_standard_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// #1091: text names Inter, then a generic fallback, so a viewer without
    /// Inter draws a sans-serif, not Times.
    #[test]
    fn text_names_inter_then_a_generic_fallback() {
        let b = crate::testing::seeded(2, 4);
        let out = crate::engine::lay_out(&b).unwrap();
        let svg = draw(&b, &out.layout, &[]);
        assert!(svg.contains("font-family=\"Inter, sans-serif\""), "{svg}");
        assert!(!svg.contains("font-family=\"Inter\""));
    }

    #[test]
    fn data_refs_group_items_by_owner_and_change_nothing_else() {
        let b = crate::testing::seeded(2, 4);
        let out = crate::engine::lay_out(&b).unwrap();
        let plain = draw(&b, &out.layout, &[]);
        let same = draw_with(
            &b,
            &out.layout,
            &[],
            false,
            &|_| Look::default(),
            &|sid, look| crate::paint::sheet_in(&b, &out.layout, sid, look),
            None,
        );
        assert_eq!(plain, same, "without refs, the same bytes");
        let r = |k: &str| format!("blk/{k}");
        let refs = draw_with(
            &b,
            &out.layout,
            &[],
            false,
            &|_| Look::default(),
            &|sid, look| crate::paint::sheet_in(&b, &out.layout, sid, look),
            Some(&r as &dyn Fn(&str) -> String),
        );
        let key = out.layout.placed.keys().next().unwrap();
        assert!(
            refs.contains(&format!("<g data-ref=\"blk/{key}\">")),
            "{refs}"
        );
        assert_eq!(
            refs.matches("<g").count(),
            refs.matches("</g>").count(),
            "balanced"
        );
    }

    /// #2148: a fitted view holds each region's frame and title, with the
    /// margin the rest has, though the title is longer than the frame.
    #[test]
    fn a_fitted_view_holds_the_regions_frames_and_titles() {
        let block = crate::testing::regions_block();
        let mut layout = crate::engine::lay_out(&block).unwrap().layout;
        assert!(!layout.regions.is_empty());
        for long in [false, true] {
            for r in layout.regions.values_mut().filter(|_| long) {
                r.title = "A title far longer than any frame of this block ".repeat(8);
            }
            let view = drawn(&block, &layout, &[], &|_| Look::default()).unwrap();
            for (sid, s) in &layout.sheets {
                let painted = crate::paint::sheet_in(&block, &layout, sid, &Look::default());
                for i in &painted.items {
                    let crate::paint::Item::Frame {
                        rect, title_tab, ..
                    } = i
                    else {
                        continue;
                    };
                    for b in [Some(*rect), *title_tab].into_iter().flatten() {
                        let b = b.shift(s.at).grow(4 * GRID);
                        assert!(view.contains(&b), "{view:?} cuts {b:?}");
                    }
                }
            }
        }
    }

    /// A look that draws no region frames keeps no room for them: an
    /// untitled region adds nothing to the fitted view.
    #[test]
    fn a_frame_the_look_leaves_out_takes_no_room() {
        let block = crate::testing::regions_block();
        let mut layout = crate::engine::lay_out(&block).unwrap().layout;
        for r in layout.regions.values_mut() {
            r.title.clear();
        }
        let rids: Vec<_> = layout.regions.keys().cloned().collect();
        let bare = |_: &str| {
            let mut look = Look::default();
            for rid in &rids {
                let pen = crate::style::Pen {
                    frame: false,
                    ..Default::default()
                };
                look.pens.insert(format!("region:{rid}"), pen);
            }
            look
        };
        let view = drawn(&block, &layout, &[], &bare).unwrap();
        let framed = drawn(&block, &layout, &[], &|_| Look::default()).unwrap();
        assert!(
            framed.contains(&view) && framed != view,
            "{framed:?} {view:?}"
        );
        layout.regions.clear();
        assert_eq!(drawn(&block, &layout, &[], &bare), Some(view));
    }

    /// Over `testing::seeded(2, 12)` laid out, its last sheet (the
    /// second or later when the block needs more than one: its corner
    /// is off the canvas's origin), as `render --frame` takes it.
    #[test]
    fn a_sheets_drawn_box_is_from_its_own_corner_and_a_given_view_crops() {
        let block = crate::testing::seeded(2, 12);
        let layout = crate::engine::lay_out(&block).unwrap().layout;
        let sheet = layout.sheets.keys().last().unwrap().clone();
        let at = layout.sheets[&sheet].at;
        let on = drawn_on(&block, &layout, &sheet).unwrap();
        assert_eq!(
            Some(on.shift(at)),
            drawn(&block, &layout, &[sheet.as_str()], &|_| Look::default())
        );
        // The fitted drawing is the drawing within its drawn box.
        let look = |_: &str| Look::default();
        let paint = |sid: &str, l: &Look| crate::paint::sheet_in(&block, &layout, sid, l);
        assert_eq!(
            draw_within(
                &block,
                &layout,
                &[sheet.as_str()],
                Some(on.shift(at)),
                &look,
                &paint,
                None
            ),
            draw_with(
                &block,
                &layout,
                &[sheet.as_str()],
                true,
                &look,
                &paint,
                None
            )
        );
        assert_eq!(drawn_on(&block, &layout, "no such sheet"), None);
    }
}
