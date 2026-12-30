//! Board lint's silk and documentation rules (ryueda 16.H).

use super::super::document::marks::Mark;
use super::super::drc::{Ctx, Finding};
use crate::error::Code;
use crate::footprint::{Footprint, Shape as Drawn};
use ryu_board::geom::{Contour, Edge, Point, Rect, Region};
use ryu_board::model::Polarity;
use ryu_board::shape::{Piece, Shape};
use ryu_copper::measure::{self, Body, BodyOptions};
use serde_json::json;
use std::collections::BTreeMap;

/// Every silk rule's findings on the check's board.
pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let mut out = far(c);
    out.extend(style(c));
    out.extend(unmarked(c));
    out.extend(texts(c));
    out
}

fn region(p: [Point; 4]) -> Shape {
    let e = (0..4).map(|i| Edge::line(p[i], p[(i + 1) % 4])).collect();
    match Contour::new(e) {
        Ok(c) => Shape::regions(Polarity::Positive, [Region::solid(c)]),
        Err(_) => Shape::default(),
    }
}

/// What a measured gap may round over [`corner`]'s, with room to spare.
const CORNER_SLACK_NM: i64 = 1_000;

/// How far `b` is from the nearest corner of a shape's outlines: no less
/// than from the shape, whose corners are its own. `None` where something
/// is cut out of it, a corner perhaps.
fn corner(s: &Shape, b: &Rect) -> Option<i64> {
    if s.parts.iter().any(|p| p.polarity != Polarity::Positive) {
        return None;
    }
    s.parts
        .iter()
        .filter_map(|p| match &p.piece {
            Piece::Region(r) => Some(r.outer.edges()),
            _ => None,
        })
        .flatten()
        .map(|e| {
            let q = e.start();
            let dx = (b.min.x - q.x).max(q.x - b.max.x).max(0) as f64;
            let dy = (b.min.y - q.y).max(q.y - b.max.y).max(0) as f64;
            ryu_math::sqrt(dx * dx + dy * dy).ceil() as i64
        })
        .min()
}

/// `pcb_designator_far` (scoped): a designator whose text's box stands
/// more than `reach_nm` from its part's courtyard.
fn far(c: &Ctx) -> Vec<Finding> {
    let reaches = c
        .lint
        .param(&super::name(Code::PcbDesignatorFar), "reach_nm");
    let opts = BodyOptions::default();
    let s = c.shapes;
    let mut yards = None;
    let mut out = Vec::new();
    for d in &s.designators {
        if !c.scope.reference(&d.owner) {
            continue;
        }
        let yards: &BTreeMap<&str, &Shape> = yards.get_or_insert_with(|| {
            s.courtyards
                .iter()
                .map(|y| (y.occurrence.as_str(), &y.shape))
                .collect()
        });
        let Some(yard) = yards.get(d.occurrence.as_str()) else {
            continue;
        };
        let (Some(b), Some(y)) = (d.shape.bounds(), yard.bounds()) else {
            continue;
        };
        // On its part, where most stand.
        if b.min.x <= y.max.x && y.min.x <= b.max.x && b.min.y <= y.max.y && y.min.y <= b.max.y {
            continue;
        }
        let reach = reaches.value(|| c.subjects.part(&d.owner));
        // A corner of the courtyard's near enough settles it unmeasured.
        if corner(yard, &b).is_some_and(|near| near + CORNER_SLACK_NM <= reach) {
            continue;
        }
        let Rect { min, max } = b;
        let text = region([min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)]);
        let gap = measure::distance(&Body::of_shape(&text, &opts), &Body::of_shape(yard, &opts));
        let Some(gap) = gap.map(|d| d.nm).filter(|g| *g > reach) else {
            continue;
        };
        out.push(super::found(
            c,
            Code::PcbDesignatorFar,
            vec![d.owner.clone()],
            format!(
                "designator {} stands {:.2} mm from its part, past lint's {:.2} mm",
                d.refdes,
                gap as f64 / 1e6,
                reach as f64 / 1e6
            ),
            1,
            gap,
            reach,
            "nm",
            json!({"refdes": d.refdes, "gap_nm": gap}),
        ));
    }
    out
}

/// `pcb_designator_style`: a designator of another height or stroke than
/// most of its side's (the larger, of two as common).
fn style(c: &Ctx) -> Vec<Finding> {
    let mut out = Vec::new();
    for bottom in [false, true] {
        let mine = || c.shapes.designators.iter().filter(|d| d.bottom == bottom);
        let mut count: BTreeMap<(i64, i64), usize> = BTreeMap::new();
        for d in mine() {
            *count.entry((d.height_nm, d.stroke_nm)).or_default() += 1;
        }
        let Some((&(height, stroke), _)) = count.iter().max_by_key(|(k, n)| (**n, **k)) else {
            continue;
        };
        for d in mine().filter(|d| (d.height_nm, d.stroke_nm) != (height, stroke)) {
            let mm = crate::textconv::mm;
            out.push(super::found(
                c,
                Code::PcbDesignatorStyle,
                vec![d.owner.clone()],
                format!(
                    "designator {} is {} high in a {} stroke where most of its side are {} in {}",
                    d.refdes,
                    mm(d.height_nm),
                    mm(d.stroke_nm),
                    mm(height),
                    mm(stroke)
                ),
                1,
                d.height_nm,
                height,
                "nm",
                json!({"refdes": d.refdes, "height_nm": d.height_nm, "most_nm": height}),
            ));
        }
    }
    out
}

/// How near a footprint's own art marks pad `number`: the least gap to it
/// of a graphic on silk or fab nearer it than every other pad (by 10 µm: an
/// outline runs as near its neighbour). A text is judged at its place; one
/// a field fills (`${REFERENCE}`) marks nothing. `None` without one.
pub(crate) fn marked(f: &Footprint, number: &str) -> Option<i64> {
    let opts = BodyOptions::default();
    let pads: Vec<(bool, Body)> = f
        .pads
        .values()
        .map(|p| {
            let (w, h) = (p.size[0] / 2, p.size[1] / 2);
            let a = p.rotation_mdeg as f64 / 1000.0 * std::f64::consts::PI / 180.0;
            let (s, k) = ryu_math::sin_cos(a);
            let at = |x: i64, y: i64| {
                let (x, y) = (x as f64, y as f64);
                Point::new(
                    p.at[0] + (x * k - y * s).round() as i64,
                    p.at[1] + (x * s + y * k).round() as i64,
                )
            };
            let r = region([at(-w, -h), at(w, -h), at(w, h), at(-w, h)]);
            (
                p.number.as_deref() == Some(number),
                Body::of_shape(&r, &opts),
            )
        })
        .collect();
    f.graphics
        .values()
        .filter(|g| g.layer.starts_with("silk") || g.layer.starts_with("fab"))
        .filter_map(|g| {
            let body = match &g.shape {
                Drawn::Text {
                    text, at, hidden, ..
                } => {
                    if *hidden || text.contains('%') || text.contains("${") {
                        return None;
                    }
                    Body::point(Point::new(at[0], at[1]))
                }
                other => Body::of_shape(&super::super::graphic::drawn(other), &opts),
            };
            let gap = |mine: bool| {
                pads.iter()
                    .filter(|(m, _)| *m == mine)
                    .filter_map(|(_, p)| measure::distance(p, &body))
                    .map(|d| d.nm)
                    .min()
            };
            let near = gap(true)?;
            (gap(false).is_none_or(|o| near + 10_000 < o)).then_some(near)
        })
        .min()
}

/// `pcb_polarity_mark_missing`: a part with a pin 1, cathode or plus to
/// tell, whose footprint has no mark of it within `reach_nm` of the pad.
fn unmarked(c: &Ctx) -> Vec<Finding> {
    let reaches = c
        .lint
        .param(&super::name(Code::PcbPolarityMarkMissing), "reach_nm");
    let mut out = Vec::new();
    for o in c.occs {
        let (Some(mark), Some(f)) = (c.marks.by.get(&o.reference), o.footprint) else {
            continue;
        };
        if !c.files.placements.contains_key(&o.reference)
            || (c.marks.drawn.get(&o.reference)).is_some_and(|d| {
                let me = format!("{}:{}", c.board, o.label());
                *d <= reaches.value(|| c.subjects.part(&me))
            })
        {
            continue;
        }
        let (kind, pad, what) = match mark {
            Mark::Pin1(p) => ("pin1", p, "pin 1"),
            Mark::Cathode(p) => ("cathode", p, "the cathode"),
            Mark::Plus(p) => ("plus", p, "the plus side"),
            Mark::None => continue,
        };
        out.push(super::found(
            c,
            Code::PcbPolarityMarkMissing,
            vec![format!("{}:{}", c.board, o.label())],
            format!(
                "{}'s footprint {} marks {what} (pad {pad}) neither on silk nor on fab",
                o.label(),
                f.name
            ),
            1,
            0,
            1,
            "count",
            json!({"footprint": f.name, "mark": kind, "pad": pad}),
        ));
    }
    out
}

/// `pcb_board_text_missing`: no silk text with the board's name, and none
/// with "rev".
fn texts(c: &Ctx) -> Vec<Finding> {
    let Ok(board) = c.files.board.item.as_ref() else {
        return Vec::new();
    };
    let said: Vec<String> = c
        .files
        .drawings
        .values()
        .filter_map(|d| d.item.as_ref().ok())
        .filter(|g| g.layer.starts_with("silk"))
        .filter_map(|g| match &g.shape {
            Drawn::Text { text, hidden, .. } if !hidden => Some(text.to_lowercase()),
            _ => None,
        })
        .collect();
    let has = |what: &str| said.iter().any(|t| t.contains(what));
    [
        ("name", has(&board.name.to_lowercase()), "its name"),
        ("revision", has("rev"), "its revision (\"Rev A\")"),
    ]
    .into_iter()
    .filter(|(_, held, _)| !held)
    .map(|(missing, _, what)| {
        super::found(
            c,
            Code::PcbBoardTextMissing,
            vec![format!("{}:text/{missing}", c.board)],
            format!("no silk text on board {} gives {what}", board.name),
            1,
            0,
            1,
            "count",
            json!({"missing": missing}),
        )
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::BoardShapes;
    use crate::board::shapes::tests::{placed, placed_with};

    const MM: i64 = 1_000_000;

    fn found(
        extra: &[(String, String)],
        code: Code,
        edit: impl Fn(&mut BoardShapes),
    ) -> Vec<Finding> {
        let (_d, p, id) = if extra.is_empty() {
            placed()
        } else {
            placed_with(extra)
        };
        let b = &p.boards[&id];
        let base = crate::board::drc::check(&p, b).unwrap();
        let mut s = (*base.shapes).clone();
        edit(&mut s);
        let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
        crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None)
            .unwrap()
            .lint
            .iter()
            .filter(|f| f.code == code)
            .map(|f| (**f).clone())
            .collect()
    }

    fn square(x0: i64, y0: i64, x1: i64, y1: i64) -> Shape {
        region([(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point::new(x, y)))
    }

    #[test]
    fn a_designator_far_from_its_part() {
        let judge = |gap: i64| {
            let f = found(&[], Code::PcbDesignatorFar, |s| {
                let mut d = s.designators[0].clone();
                let mut y = s.courtyards[0].clone();
                (y.owner, y.occurrence) = (d.owner.clone(), d.occurrence.clone());
                y.shape = square(0, 0, 4 * MM, 4 * MM);
                d.shape = square(4 * MM + gap, 0, 6 * MM + gap, MM);
                s.designators = vec![d];
                s.courtyards = [y].into_iter().collect();
            });
            f.first().map(|f| f.details["gap_nm"].as_i64().unwrap())
        };
        assert_eq!(judge(3 * MM), Some(3 * MM));
        assert_eq!(judge(2 * MM + 1), Some(2 * MM + 1));
        assert_eq!(judge(2 * MM), None, "at the limit");
        assert_eq!(judge(MM), None);
        assert_eq!(judge(-MM), None, "over it");
    }

    #[test]
    fn a_designator_unlike_its_sides() {
        let judge = |sizes: &[(i64, i64, bool)]| {
            found(&[], Code::PcbDesignatorStyle, |s| {
                let like = s.designators[0].clone();
                s.designators = sizes
                    .iter()
                    .enumerate()
                    .map(|(i, (h, w, bottom))| {
                        let mut d = like.clone();
                        d.refdes = format!("X{i}");
                        d.owner = format!("b:X{i}");
                        (d.height_nm, d.stroke_nm, d.bottom) = (*h, *w, *bottom);
                        d
                    })
                    .collect();
            })
            .iter()
            .map(|f| f.details["refdes"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
        };
        let most = (MM, 150_000, false);
        let mut v = vec![most; 5];
        assert!(judge(&v).is_empty());
        v.push((800_000, 150_000, false));
        assert_eq!(judge(&v), ["X5"]);
        v.push((MM, 100_000, false));
        assert_eq!(judge(&v), ["X5", "X6"], "by its stroke");
        assert!(
            judge(&[most, (800_000, 150_000, true)]).is_empty(),
            "a side at a time"
        );
        assert_eq!(judge(&[most, (800_000, 150_000, false)]), ["X1"], "a tie");
    }

    fn diode(graphics: serde_json::Value) -> Footprint {
        let pad = |x: i64, n: &str| {
            json!({"number": n, "kind": "smd", "shape": {"type": "rect"}, "at": [x, 0],
                   "size": [MM, MM], "layers": ["copper.top"]})
        };
        serde_json::from_value(json!({
            "name": "D", "pads": {"p1": pad(-2 * MM, "1"), "p2": pad(2 * MM, "2")},
            "graphics": graphics,
        }))
        .unwrap()
    }

    #[test]
    fn a_mark_is_art_nearer_its_pad_than_the_others() {
        let line = |a: [i64; 2], b: [i64; 2], layer: &str| json!({"layer": layer, "type": "line", "start": a, "end": b, "width_nm": 100_000});
        // An outline runs as near both.
        let top = line([-3 * MM, MM], [3 * MM, MM], "silk.top");
        assert_eq!(marked(&diode(json!({"g1": top})), "1"), None);
        let bar = |layer| line([-3 * MM, -MM], [-3 * MM, MM], layer);
        // A bar 0.5 mm out from pad 1, less half its width.
        let f = diode(json!({"g1": top, "g2": bar("silk.top")}));
        assert_eq!(marked(&f, "1"), Some(450_000));
        assert_eq!(marked(&f, "2"), None, "the other's");
        assert_eq!(
            marked(&diode(json!({"g2": bar("fab.top")})), "1"),
            Some(450_000)
        );
        assert_eq!(
            marked(&diode(json!({"g2": bar("courtyard.top")})), "1"),
            None
        );
        let text = |t: &str| {
            json!({"g1": {"layer": "silk.top", "type": "text", "text": t, "at": [-3 * MM, 0],
                          "size_nm": [MM, MM]}})
        };
        assert_eq!(marked(&diode(text("K")), "1"), Some(500_000));
        assert_eq!(marked(&diode(text("${REFERENCE}")), "1"), None);
    }

    #[test]
    fn a_board_says_its_name_and_revision() {
        let judge = |texts: &[(&str, &str)]| {
            let files: Vec<(String, String)> = texts
                .iter()
                .enumerate()
                .map(|(i, (layer, t))| {
                    (
                        format!("boards/b/drawings/d{i}.json"),
                        json!({"format": 1, "kind": "ryueda.board-drawing", "layer": layer,
                               "type": "text", "text": t, "at": [MM, MM],
                               "size_nm": [MM, MM], "thickness_nm": 150_000})
                        .to_string(),
                    )
                })
                .collect();
            found(&files, Code::PcbBoardTextMissing, |_| {})
                .iter()
                .map(|f| f.details["missing"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let (_d, p, id) = placed();
        let name = p.boards[&id].board.item.as_ref().unwrap().name.clone();
        assert_eq!(judge(&[]), ["name", "revision"]);
        let both = format!("{} Rev A", name.to_uppercase());
        assert!(judge(&[("silk.top", &both)]).is_empty());
        assert_eq!(judge(&[("silk.bottom", &name)]), ["revision"]);
        assert_eq!(judge(&[("fab.top", &both)]), ["name", "revision"]);
    }
}
