//! A drafted sheet's items as a window reads and paints them (ryueda
//! 20.F, from ryucad-app's Drawings tile): what `ryu_draw::json` writes
//! (ryucad's `drawing.get --items`, ryueda's `board.document.show
//! --items`) read back, curves cut into polylines at the screen's chord,
//! boxes for picking, and the egui painter both products' sheet tiles
//! draw with. Coordinates are sheet millimetres, y up.

use crate::canvas::{P, arc_steps, bezier_at};
use serde_json::Value;

/// The point `[x, y]` written as JSON.
pub fn point(v: &Value) -> Option<P> {
    Some([v[0].as_f64()?, v[1].as_f64()?])
}

/// A range of items written `[start, end]`.
pub fn range(v: &Value) -> std::ops::Range<usize> {
    let a = v[0].as_u64().unwrap_or(0) as usize;
    let b = v[1].as_u64().unwrap_or(0) as usize;
    a..b.max(a)
}

/// One piece of a path, as `ryu_draw::json` writes it.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Line(P),
    Arc {
        centre: P,
        radius: f64,
        from: f64,
        sweep: f64,
    },
    Ellipse {
        centre: P,
        a: P,
        b: P,
        from: f64,
        sweep: f64,
    },
    Bezier {
        points: Vec<P>,
        weights: Option<Vec<f64>>,
    },
}

/// Where a text's point is along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// One item of the sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Path {
        start: P,
        segments: Vec<Segment>,
        closed: bool,
        /// Stroke colour, width (mm) and dash pattern (mm), if stroked.
        stroke: Option<([u8; 3], f64, Vec<f64>)>,
        fill: Option<[u8; 3]>,
    },
    Text {
        text: String,
        at: P,
        size: f64,
        angle: f64,
        anchor: Anchor,
        colour: [u8; 3],
    },
}

fn colour(v: &Value) -> [u8; 3] {
    let t = v.as_str().unwrap_or("#000000").trim_start_matches('#');
    let h = |i: usize| u8::from_str_radix(t.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    [h(0), h(2), h(4)]
}

fn segment(v: &Value) -> Option<Segment> {
    if let Some(p) = point(&v["line"]) {
        return Some(Segment::Line(p));
    }
    if let Some(a) = v.get("arc") {
        return Some(Segment::Arc {
            centre: point(&a["centre"])?,
            radius: a["radius"].as_f64()?,
            from: a["from"].as_f64()?,
            sweep: a["sweep"].as_f64()?,
        });
    }
    if let Some(e) = v.get("ellipse") {
        return Some(Segment::Ellipse {
            centre: point(&e["centre"])?,
            a: point(&e["a"])?,
            b: point(&e["b"])?,
            from: e["from"].as_f64()?,
            sweep: e["sweep"].as_f64()?,
        });
    }
    let b = v.get("bezier")?;
    let points: Vec<P> = b["points"].as_array()?.iter().filter_map(point).collect();
    let weights = b["weights"]
        .as_array()
        .map(|w| w.iter().filter_map(Value::as_f64).collect());
    Some(Segment::Bezier { points, weights })
}

/// One item from its JSON; `None` when it doesn't read.
pub fn item(v: &Value) -> Option<Item> {
    if let Some(p) = v.get("path") {
        let stroke = v.get("stroke").map(|st| {
            let dash = st["dash"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .collect();
            (
                colour(&st["colour"]),
                st["width"].as_f64().unwrap_or(0.25),
                dash,
            )
        });
        return Some(Item::Path {
            start: point(&p["start"])?,
            segments: p["segments"]
                .as_array()?
                .iter()
                .filter_map(segment)
                .collect(),
            closed: p["closed"] == true,
            stroke,
            fill: v.get("fill").map(colour),
        });
    }
    let text = v["text"].as_str()?.to_owned();
    Some(Item::Text {
        text,
        at: point(&v["at"])?,
        size: v["size"].as_f64()?,
        angle: v["angle"].as_f64().unwrap_or(0.0),
        anchor: match v["anchor"].as_str() {
            Some("middle") => Anchor::Middle,
            Some("end") => Anchor::End,
            _ => Anchor::Start,
        },
        colour: colour(&v["colour"]),
    })
}

/// Each item of `raw`; one that doesn't read still takes its place (an
/// empty text), so ranges into the list stay the daemon's.
pub fn items(raw: &[Value]) -> Vec<Item> {
    raw.iter()
        .map(|r| {
            item(r).unwrap_or(Item::Text {
                text: String::new(),
                at: [0.0, 0.0],
                size: 0.0,
                angle: 0.0,
                anchor: Anchor::Start,
                colour: [0, 0, 0],
            })
        })
        .collect()
}

/// The box round `items[r]`, if any of them draws.
pub fn bounds_of(items: &[Item], r: std::ops::Range<usize>) -> Option<[P; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for it in &items[r.start.min(items.len())..r.end.min(items.len())] {
        for q in outline(it, 0.05) {
            lo = [lo[0].min(q[0]), lo[1].min(q[1])];
            hi = [hi[0].max(q[0]), hi[1].max(q[1])];
        }
    }
    (lo[0] <= hi[0]).then_some([lo, hi])
}

/// A path's points, each curve cut so no chord strays more than `chord`
/// (sheet mm) from it; a text's corners.
pub fn outline(it: &Item, chord: f64) -> Vec<P> {
    match it {
        Item::Path {
            start, segments, ..
        } => {
            let mut out = vec![*start];
            let mut at = *start;
            for s in segments {
                match s {
                    Segment::Line(p) => out.push(*p),
                    Segment::Arc {
                        centre,
                        radius,
                        from,
                        sweep,
                    } => {
                        let n = arc_steps(*radius, *sweep, chord);
                        for i in 1..=n {
                            let t = from + sweep * i as f64 / n as f64;
                            let (s, c) = ryu_math::sin_cos(t);
                            out.push([centre[0] + radius * c, centre[1] + radius * s]);
                        }
                    }
                    Segment::Ellipse {
                        centre,
                        a,
                        b,
                        from,
                        sweep,
                    } => {
                        let r = ryu_math::hypot(a[0], a[1]).max(ryu_math::hypot(b[0], b[1]));
                        let n = arc_steps(r, *sweep, chord);
                        for i in 1..=n {
                            let t = from + sweep * i as f64 / n as f64;
                            let (s, c) = ryu_math::sin_cos(t);
                            out.push([
                                centre[0] + a[0] * c + b[0] * s,
                                centre[1] + a[1] * c + b[1] * s,
                            ]);
                        }
                    }
                    Segment::Bezier { points, weights } => {
                        let mut ctrl = vec![at];
                        ctrl.extend(points.iter().copied());
                        let w = weights.clone().unwrap_or_else(|| vec![1.0; ctrl.len()]);
                        let len: f64 = ctrl
                            .windows(2)
                            .map(|p| ryu_math::hypot(p[1][0] - p[0][0], p[1][1] - p[0][1]))
                            .sum();
                        let n = ((len / chord.max(1e-9)).sqrt().ceil() as usize * 2).clamp(2, 256);
                        for i in 1..=n {
                            out.push(bezier_at(&ctrl, &w, i as f64 / n as f64));
                        }
                    }
                }
                at = *out.last().unwrap_or(&at);
            }
            out
        }
        Item::Text {
            text,
            at,
            size,
            angle,
            anchor,
            ..
        } => {
            // Inter's advance is about 0.55 em a character: picking
            // and boxes only.
            let w = 0.55 * size * text.chars().count() as f64;
            let x0 = match anchor {
                Anchor::Start => 0.0,
                Anchor::Middle => -w / 2.0,
                Anchor::End => -w,
            };
            let (s, c) = ryu_math::sin_cos(*angle);
            [
                [x0, -0.25 * size],
                [x0 + w, -0.25 * size],
                [x0 + w, 0.75 * size],
                [x0, 0.75 * size],
            ]
            .map(|q| [at[0] + c * q[0] - s * q[1], at[1] + s * q[0] + c * q[1]])
            .to_vec()
        }
    }
}

fn color([r, g, b]: [u8; 3]) -> egui::Color32 {
    egui::Color32::from_rgb(r, g, b)
}

/// The accent in a shade seen on white paper, for what is chosen on a
/// sheet: a selection's own text colour isn't, in high contrast.
pub fn on_paper(ui: &egui::Ui) -> egui::Color32 {
    use crate::style::{ON_BACKGROUND, held, palette, rgb};
    held(rgb(palette(ui).accent), egui::Color32::WHITE, ON_BACKGROUND)
}

/// Paints one item: a path's outline at `chord`, its stroke at least a
/// point wide; text as Inter at its size. `to` takes a sheet point to the
/// screen; `over` paints it chosen, in that colour and a little wider.
pub fn paint(
    painter: &egui::Painter,
    it: &Item,
    chord: f64,
    zoom: f64,
    to: &dyn Fn(P) -> egui::Pos2,
    over: Option<egui::Color32>,
) {
    use egui::{Pos2, Stroke};
    match it {
        Item::Path { stroke, fill, .. } => {
            let pts: Vec<Pos2> = outline(it, chord).into_iter().map(to).collect();
            if let Some(f) = fill
                && pts.len() >= 3
            {
                painter.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    over.unwrap_or(color(*f)),
                    Stroke::NONE,
                ));
            }
            if let Some((c, w, dash)) = stroke {
                let s = Stroke::new(
                    ((w * zoom) as f32).max(1.0) + if over.is_some() { 1.5 } else { 0.0 },
                    over.unwrap_or(color(*c)),
                );
                if dash.len() >= 2 && pts.len() >= 2 {
                    let d = ((dash[0] * zoom) as f32).max(1.0);
                    let g = ((dash[1] * zoom) as f32).max(1.0);
                    painter.extend(egui::Shape::dashed_line(&pts, s, d, g));
                } else {
                    painter.add(egui::Shape::line(pts, s));
                }
            }
        }
        Item::Text {
            text,
            at,
            size,
            angle,
            anchor,
            colour: c,
        } => {
            let pt = (size * zoom) as f32;
            if pt < 2.0 {
                return;
            }
            let colour = over.unwrap_or(color(*c));
            let galley =
                painter.layout_no_wrap(text.clone(), egui::FontId::proportional(pt), colour);
            // The baseline at `at`: up by the ascent, along by the anchor,
            // turned about it.
            let w = galley.size().x;
            let dx = match anchor {
                Anchor::Start => 0.0,
                Anchor::Middle => -w / 2.0,
                Anchor::End => -w,
            };
            let rows = galley
                .rows
                .first()
                .map_or(pt * 0.8, |r| r.row.size.y * 0.78);
            let a = -*angle as f32;
            let (s, co) = (a.sin(), a.cos());
            let o = to(*at);
            let local = egui::vec2(dx, -rows);
            let pos = o + egui::vec2(co * local.x - s * local.y, s * local.x + co * local.y);
            painter.add(egui::epaint::TextShape::new(pos, galley, colour).with_angle(a));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What `ryu_draw::json` writes reads back; an item that doesn't
    /// keeps its place, so ranges stay the daemon's.
    #[test]
    fn items_read_back_and_one_that_doesnt_keeps_its_place() {
        let raw = vec![
            json!({"path": {"start": [0.0, 0.0], "segments": [{"line": [10.0, 0.0]}], "closed": false},
                   "stroke": {"colour": "#c04000", "width": 0.35, "dash": []}}),
            json!({"nonsense": true}),
            json!({"text": "R1", "at": [5.0, 5.0], "size": 2.5, "angle": 0.0, "anchor": "middle", "colour": "#000000"}),
        ];
        let it = items(&raw);
        assert_eq!(it.len(), 3);
        assert_eq!(
            it[0],
            Item::Path {
                start: [0.0, 0.0],
                segments: vec![Segment::Line([10.0, 0.0])],
                closed: false,
                stroke: Some(([0xc0, 0x40, 0x00], 0.35, vec![])),
                fill: None,
            }
        );
        assert!(matches!(&it[1], Item::Text { text, .. } if text.is_empty()));
        assert!(matches!(
            &it[2],
            Item::Text {
                anchor: Anchor::Middle,
                ..
            }
        ));
        // The line's box, and the text's estimated at 0.55 em a character.
        assert_eq!(bounds_of(&it, 0..1), Some([[0.0, 0.0], [10.0, 0.0]]));
        let [lo, hi] = bounds_of(&it, 2..3).unwrap();
        assert!((hi[0] - lo[0] - 0.55 * 2.5 * 2.0).abs() < 1e-9);
        assert_eq!(range(&json!([2, 1])), 2..2);
    }

    /// A painted sheet: a filled path is a polygon under its stroked
    /// line, a text a text shape; one below 2 pt is left out, and a
    /// chosen item takes the accent.
    #[test]
    fn paint_makes_a_shape_for_each_thing_drawn() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let accent = egui::Color32::from_rgb(0, 120, 255);
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let to = |p: P| egui::pos2(p[0] as f32, p[1] as f32);
            let square = Item::Path {
                start: [0.0, 0.0],
                segments: vec![
                    Segment::Line([10.0, 0.0]),
                    Segment::Line([10.0, 10.0]),
                    Segment::Line([0.0, 10.0]),
                ],
                closed: true,
                stroke: Some(([0, 0, 0], 0.35, vec![])),
                fill: Some([200, 200, 200]),
            };
            let text = |size| Item::Text {
                text: "A".into(),
                at: [1.0, 1.0],
                size,
                angle: 0.0,
                anchor: Anchor::Start,
                colour: [0, 0, 0],
            };
            paint(&painter, &square, 0.05, 2.0, &to, None);
            paint(&painter, &text(3.0), 0.05, 2.0, &to, Some(accent));
            paint(&painter, &text(0.5), 0.05, 2.0, &to, None);
        });
        out.textures_delta.clear();
        let kinds: Vec<&str> = out
            .shapes
            .iter()
            .map(|c| match &c.shape {
                egui::Shape::Path(_) => "polygon",
                egui::Shape::LineSegment { .. } => "line",
                egui::Shape::Text(t) => {
                    assert_eq!(t.fallback_color, accent);
                    "text"
                }
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["polygon", "polygon", "text"]);
    }

    /// What is chosen is drawn on white paper in every look, high contrast
    /// ones included.
    #[test]
    fn what_is_chosen_is_seen_on_the_paper_in_every_look() {
        use crate::style::{Contrast, Look, apply, contrast};
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for high in [Contrast::Normal, Contrast::High] {
                for theme in [egui::Theme::Light, egui::Theme::Dark] {
                    let ctx = egui::Context::default();
                    apply(&ctx, look, high);
                    ctx.set_theme(theme);
                    let mut seen = 0.0;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        seen = contrast(on_paper(ui), egui::Color32::WHITE);
                    });
                    out.textures_delta.clear();
                    assert!(seen >= 3.0, "{look:?} {high:?} {theme:?}: {seen}");
                }
            }
        }
    }
}
