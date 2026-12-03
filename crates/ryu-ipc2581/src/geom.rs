//! ryu-board's pieces as IPC-2581's: a region is a `Contour` (an outer
//! `Polygon` and a `Cutout` per hole), a round-pen stroke a `Polyline`
//! with its `LineDesc`, a square pen's straight segment its swept
//! outline's `Contour`. Arcs stay arcs: `PolyStepCurve` takes the centre,
//! which ryu-board's arcs carry exactly. A full circle is two half arcs
//! split at its antipode (exact: twice the centre less the start).

use crate::Error;
use crate::fmt::mm;
use crate::xml::Xml;
use ryu_board::geom::{Contour, Dir, Edge, Pen, Point, Region, Stroke};
use ryu_board::shape::{Piece, line_outline};

/// What writes one feature, handed to a caller that wraps it.
pub(crate) type Writer<'a> = &'a dyn Fn(&mut Xml);

/// Called once per feature with its writer.
pub(crate) type Each<'a> = &'a mut dyn FnMut(Writer<'_>);

fn xy(p: Point) -> [String; 2] {
    [mm(p.x), mm(p.y)]
}

/// Each edge, a full circle split at its antipode.
fn steps(edges: &[Edge]) -> Vec<Edge> {
    let mut out = Vec::new();
    for e in edges {
        match e {
            Edge::Arc(a) if a.start == a.end => {
                let anti = Point::new(2 * a.centre.x - a.start.x, 2 * a.centre.y - a.start.y);
                let mut h = *a;
                h.end = anti;
                out.push(Edge::Arc(h));
                let mut k = *a;
                k.start = anti;
                out.push(Edge::Arc(k));
            }
            e => out.push(*e),
        }
    }
    out
}

/// `PolyBegin` and a `PolyStep` per edge.
pub(crate) fn path(x: &mut Xml, edges: &[Edge]) {
    let edges = steps(edges);
    let Some(first) = edges.first() else {
        return;
    };
    let [bx, by] = xy(first.start());
    x.empty("PolyBegin", &[("x", &bx), ("y", &by)]);
    for e in &edges {
        match e {
            Edge::Segment(s) => {
                let [ex, ey] = xy(s.b);
                x.empty("PolyStepSegment", &[("x", &ex), ("y", &ey)]);
            }
            Edge::Arc(a) => {
                let [ex, ey] = xy(a.end);
                let [cx, cy] = xy(a.centre);
                let cw = if a.dir == Dir::Cw { "true" } else { "false" };
                x.empty(
                    "PolyStepCurve",
                    &[
                        ("x", &ex),
                        ("y", &ey),
                        ("centerX", &cx),
                        ("centerY", &cy),
                        ("clockwise", cw),
                    ],
                );
            }
        }
    }
}

/// A contour as `tag` (`Polygon` or `Cutout`).
pub(crate) fn polygon(x: &mut Xml, tag: &str, c: &Contour) {
    x.open(tag, &[]);
    path(x, c.edges());
    x.close(tag);
}

/// A region as a `Contour`.
pub(crate) fn contour(x: &mut Xml, r: &Region) {
    x.open("Contour", &[]);
    polygon(x, "Polygon", &r.outer);
    for h in &r.holes {
        polygon(x, "Cutout", h);
    }
    x.close("Contour");
}

/// A piece as one or more features, each written by `each` (which wraps
/// it in what holds one feature): a region's `Contour`; a round-pen
/// stroke's `Polyline`; a square pen's segments' outlines, one `Contour`
/// each (IPC-2581's `SQUARE` line end squares the end along the line,
/// not to the axes as the pen is).
pub(crate) fn features(p: &Piece, each: Each<'_>) -> Result<(), Error> {
    match p {
        Piece::Region(r) => {
            each(&|x: &mut Xml| contour(x, r));
            Ok(())
        }
        Piece::Stroke(s) => stroke(s, each),
        Piece::Swept { .. } => Err(Error::Unsupported("a swept pen")),
    }
}

fn stroke(s: &Stroke, each: Each<'_>) -> Result<(), Error> {
    if s.path.is_empty() {
        return Err(Error::Unsupported("a stroke of no path"));
    }
    match s.pen {
        Pen::Round(w) if w > 0 => {
            let width = mm(w);
            each(&|x: &mut Xml| {
                x.open("Polyline", &[]);
                path(x, &s.path);
                x.empty("LineDesc", &[("lineEnd", "ROUND"), ("lineWidth", &width)]);
                x.close("Polyline");
            });
            Ok(())
        }
        Pen::Round(_) | Pen::Square(0) => Err(Error::Unsupported("a pen of no width")),
        Pen::Square(_) => {
            for e in &s.path {
                let Edge::Segment(seg) = e else {
                    return Err(Error::Unsupported("a square pen along an arc"));
                };
                let r = line_outline(seg.a, seg.b, s.pen)
                    .ok_or(Error::Unsupported("a pen of no width"))?;
                each(&|x: &mut Xml| contour(x, &r));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Arc;

    fn sq() -> Region {
        let p = [
            Point::new(0, 0),
            Point::new(1_000_000, 0),
            Point::new(1_000_000, 1_000_000),
            Point::new(0, 1_000_000),
        ];
        Region::solid(
            Contour::new((0..4).map(|i| Edge::line(p[i], p[(i + 1) % 4])).collect()).unwrap(),
        )
    }

    fn body(f: impl FnOnce(&mut Xml)) -> String {
        let mut x = Xml::new();
        f(&mut x);
        x.finish()
    }

    #[test]
    fn a_region_is_a_contour_and_its_holes_cutouts() {
        let t = body(|x| contour(x, &sq()));
        assert!(t.contains("<Contour>"));
        assert!(t.contains("<PolyBegin x=\"0\" y=\"0\"/>"));
        assert_eq!(t.matches("<PolyStepSegment").count(), 4);
        assert!(t.contains("<PolyStepSegment x=\"1\" y=\"0\"/>"));
    }

    #[test]
    fn a_full_circle_is_two_half_arcs() {
        let c = Contour::new(vec![Edge::Arc(Arc {
            start: Point::new(1_000, 0),
            end: Point::new(1_000, 0),
            centre: Point::ORIGIN,
            dir: Dir::Ccw,
        })])
        .unwrap();
        let t = body(|x| contour(x, &Region::solid(c)));
        assert_eq!(t.matches("<PolyStepCurve").count(), 2);
        assert!(t.contains("x=\"-0.001\" y=\"0\" centerX=\"0\" centerY=\"0\" clockwise=\"false\""));
    }

    #[test]
    fn a_round_stroke_is_a_polyline_and_a_square_one_its_outline() {
        let mut got = Vec::new();
        let round = Piece::Stroke(Stroke {
            path: vec![Edge::line(Point::new(0, 0), Point::new(1_000, 0))],
            pen: Pen::Round(200),
        });
        features(&round, &mut |f| got.push(body(|x| f(x)))).unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].contains("<LineDesc lineEnd=\"ROUND\" lineWidth=\"0.0002\"/>"));
        let square = Piece::Stroke(Stroke {
            path: vec![
                Edge::line(Point::new(0, 0), Point::new(1_000, 0)),
                Edge::line(Point::new(1_000, 0), Point::new(1_000, 1_000)),
            ],
            pen: Pen::Square(200),
        });
        got.clear();
        features(&square, &mut |f| got.push(body(|x| f(x)))).unwrap();
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|t| t.contains("<Contour>")));
        let none = Piece::Stroke(Stroke {
            path: vec![Edge::line(Point::new(0, 0), Point::new(1_000, 0))],
            pen: Pen::Round(0),
        });
        assert_eq!(
            features(&none, &mut |_| {}),
            Err(Error::Unsupported("a pen of no width"))
        );
    }
}
