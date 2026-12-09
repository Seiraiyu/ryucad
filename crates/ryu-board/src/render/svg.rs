//! The same scene as SVG: shapes as paths in micrometres, exact to the
//! nanometre (#1439) (y negated, and x too when seen from below), arcs as SVG arcs, a group per
//! layer at its opacity, and each run of negative parts a mask over what
//! the layer drew before it. The text is fixed by construction: layers and
//! parts in order, masks numbered in order, no time and nothing random.

use std::fmt::Write;

use super::flatten;
use super::{Ink, Map, Scene, View};
use crate::geom::{Arc, Contour, Dir, Edge, Nm, Pen, Point, round_nm};
use crate::model::Polarity;
use crate::shape::{Piece, Shape};

/// Writes `scene` as SVG.
pub fn svg(scene: &Scene) -> String {
    svg_with(scene, &[])
}

/// [`svg`], each layer whose `refs` entry (by the layer's index) names a
/// reference carrying it as `data-ref` on its group: what a board's
/// compare keys each owner's drawing by (ryueda 14.B). Without refs the
/// bytes are [`svg`]'s.
pub fn svg_with(scene: &Scene, refs: &[Option<&str>]) -> String {
    let v = scene.view;
    let mirror = v.mirror;
    let shown = v.visible();
    let (w, h) = (shown.max.x - shown.min.x, shown.max.y - shown.min.y);
    let vx = if mirror { -shown.max.x } else { shown.min.x };
    let vy = -shown.max.y;
    let (vx, vy, w, h) = (um(vx), um(vy), um(w), um(h));
    let mut out = String::new();
    writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{vx} {vy} {w} {h}">"#,
        v.width, v.height
    )
    .unwrap();
    // The background, and masks' white, are paths: browsers drew no
    // `rect` this large (Chrome's coordinates are 32-bit floats), but do
    // draw paths.
    let all = format!("M{vx} {vy} h{w} v{h} h-{w}Z");
    writeln!(out, r#"<path d="{all}" fill="{}"/>"#, hex(scene.background)).unwrap();
    let mut masks = 0usize;
    // Square pens and pens of their own are written as polygons, their
    // arcs as chords straying at most a quarter pixel, as the
    // rasterizer's do (but at least a nanometre).
    let tol = (0.25 / v.map(1.0).scale()).max(1.0);
    let map = Map::svg(mirror);
    for (i, layer) in scene.layers.iter().enumerate() {
        let (colour, opacity) = match layer.ink {
            Ink::Paint { colour, alpha } => (hex(colour), alpha),
            Ink::Cut => (hex(scene.background), 255),
        };
        let mut content = String::new();
        let mut negatives: Vec<String> = Vec::new();
        let close_mask = |content: &mut String, negatives: &mut Vec<String>, masks: &mut usize| {
            if negatives.is_empty() {
                return;
            }
            *masks += 1;
            let id = format!("m{masks}");
            let mut m = String::new();
            writeln!(
                m,
                r##"<mask id="{id}" maskUnits="userSpaceOnUse" x="{vx}" y="{vy}" width="{w}" height="{h}"><path d="{all}" fill="#fff"/>"##
            )
            .unwrap();
            for n in negatives.drain(..) {
                m.push_str(&n);
            }
            m.push_str("</mask>\n");
            *content = format!("{m}<g mask=\"url(#{id})\">\n{content}</g>\n");
        };
        for shape in layer.shapes.iter().filter(|s| View::shows(&shown, s)) {
            for part in &shape.parts {
                match part.polarity {
                    Polarity::Positive => {
                        close_mask(&mut content, &mut negatives, &mut masks);
                        content.push_str(&element(&part.piece, &colour, &map, tol));
                    }
                    Polarity::Negative => negatives.push(element(&part.piece, "#000", &map, tol)),
                }
            }
        }
        close_mask(&mut content, &mut negatives, &mut masks);
        let opacity = if opacity == 255 {
            String::new()
        } else {
            format!(" opacity=\"{}\"", alpha(opacity))
        };
        let reference = match refs.get(i).copied().flatten() {
            Some(r) => format!(" data-ref=\"{}\"", escape(r)),
            None => String::new(),
        };
        writeln!(
            out,
            "<g data-layer=\"{}\"{reference}{opacity}>\n{content}</g>",
            escape(&layer.name)
        )
        .unwrap();
    }
    out.push_str("</svg>\n");
    out
}

/// An opacity out of 255 as a decimal with three places.
fn alpha(a: u8) -> String {
    let thousandths = (u32::from(a) * 1000 + 127) / 255;
    format!("{}.{:03}", thousandths / 1000, thousandths % 1000)
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Nanometres as micrometres, exactly: up to three decimals, trailing
/// zeros dropped (`1234567` is `1234.567`, `-500` is `-0.5`). Browsers
/// draw paths only within about 1.7e7 user units (Firefox, #1439); in
/// micrometres a board a metre wide needs 1e6.
fn um(n: Nm) -> String {
    let a = n.unsigned_abs();
    let (whole, frac) = (a / 1000, a % 1000);
    let sign = if n < 0 { "-" } else { "" };
    if frac == 0 {
        format!("{sign}{whole}")
    } else {
        let f = format!("{frac:03}");
        format!("{sign}{whole}.{}", f.trim_end_matches('0'))
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Map {
    /// Board nanometres as SVG user units: y negated, and x too from
    /// below.
    fn svg(mirror: bool) -> Map {
        Map {
            x0: 0,
            y0: 0,
            k: 1.0,
            dx: 0.0,
            dy: 0.0,
            mirror,
        }
    }
}

/// A point as SVG coordinates.
fn xy(p: Point, mirror: bool) -> (Nm, Nm) {
    (if mirror { -p.x } else { p.x }, -p.y)
}

/// The SVG arc command to `arc`'s end: its radius in whole nanometres,
/// the large arc flag past half a turn, and the sweep flag, 1 where the
/// arc turns with SVG's angles (y down: a counterclockwise arc on the
/// board turns that way only when x is negated too).
fn arc_to(d: &mut String, a: &Arc, to: Point, mirror: bool, large: bool) {
    let r = um(round_nm(a.radius()).max(1));
    let sweep = u8::from((a.dir == Dir::Ccw) == mirror);
    let (x, y) = xy(to, mirror);
    write!(
        d,
        " A{r} {r} 0 {} {sweep} {} {}",
        u8::from(large),
        um(x),
        um(y)
    )
    .unwrap();
}

fn edge_to(d: &mut String, e: &Edge, mirror: bool) {
    match e {
        Edge::Segment(s) => {
            let (x, y) = xy(s.b, mirror);
            write!(d, " L{} {}", um(x), um(y)).unwrap();
        }
        Edge::Arc(a) if a.is_degenerate() => {
            let (x, y) = xy(a.end, mirror);
            write!(d, " L{} {}", um(x), um(y)).unwrap();
        }
        Edge::Arc(a) if a.is_full() => {
            // Two halves, through the point opposite the start.
            let far = Point::new(2 * a.centre.x - a.start.x, 2 * a.centre.y - a.start.y);
            arc_to(d, a, far, mirror, false);
            arc_to(d, a, a.end, mirror, false);
        }
        Edge::Arc(a) => arc_to(d, a, a.end, mirror, a.sweep() > std::f64::consts::PI),
    }
}

fn contour_d(d: &mut String, c: &Contour, mirror: bool) {
    let (x, y) = xy(c.edges()[0].start(), mirror);
    write!(d, "M{} {}", um(x), um(y)).unwrap();
    for e in c.edges() {
        edge_to(d, e, mirror);
    }
    d.push('Z');
}

fn path_d(d: &mut String, path: &[Edge], mirror: bool) {
    let (x, y) = xy(path[0].start(), mirror);
    write!(d, "M{} {}", um(x), um(y)).unwrap();
    for e in path {
        edge_to(d, e, mirror);
    }
}

/// Rings of image points as a path, rounded to whole nanometres.
fn rings_d(d: &mut String, rings: &[flatten::Ring]) {
    for ring in rings {
        for (i, p) in ring.iter().enumerate() {
            let c = if i == 0 { 'M' } else { 'L' };
            if i == 0 && !d.is_empty() {
                d.push(' ');
            }
            write!(d, "{c}{} {}", um(round_nm(p.0)), um(round_nm(p.1))).unwrap();
            if i + 1 < ring.len() {
                d.push(' ');
            }
        }
        d.push('Z');
    }
}

/// One part as an SVG element painted `paint`.
fn element(piece: &Piece, paint: &str, map: &Map, tol: f64) -> String {
    let mirror = map.mirror;
    match piece {
        Piece::Region(r) => {
            let mut d = String::new();
            for (i, c) in std::iter::once(&r.outer).chain(&r.holes).enumerate() {
                if i > 0 {
                    d.push(' ');
                }
                contour_d(&mut d, c, mirror);
            }
            format!("<path d=\"{d}\" fill=\"{paint}\"/>\n")
        }
        Piece::Stroke(s) if matches!(s.pen, Pen::Round(_)) => {
            let Pen::Round(w) = s.pen else { unreachable!() };
            let mut d = String::new();
            path_d(&mut d, &s.path, mirror);
            format!(
                "<path d=\"{d}\" fill=\"none\" stroke=\"{paint}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n",
                um(w)
            )
        }
        piece => {
            // Square pens keep their sides along the axes, and pens of
            // their own their shape, which SVG's strokes don't: their
            // sweeps as polygons.
            let one = Shape {
                parts: vec![crate::shape::Part {
                    polarity: Polarity::Positive,
                    piece: piece.clone(),
                }],
                ..Shape::default()
            };
            let mut d = String::new();
            for flat in flatten::shape(&one, map, tol) {
                for fill in &flat.fills {
                    rings_d(&mut d, fill);
                }
            }
            format!("<path d=\"{d}\" fill=\"{paint}\"/>\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Rect, Region, Stroke};
    use crate::render::{Layer, View};
    use crate::shape::{circle, rect};
    use crate::symbol::Corners;

    fn scene<'a>(layers: Vec<Layer<'a>>, mirror: bool) -> Scene<'a> {
        Scene {
            view: View {
                window: Rect::new(Point::new(0, 0), Point::new(1000, 500)),
                width: 200,
                height: 100,
                mirror,
            },
            background: [16, 20, 24],
            layers,
        }
    }

    #[test]
    fn regions_arcs_and_masks() {
        let back = Shape::regions(
            Polarity::Positive,
            [Region::solid(
                rect(0, 0, 1000, 500, &Corners::SHARP).unwrap(),
            )],
        );
        let hole = Shape::regions(
            Polarity::Negative,
            [Region::solid(circle(Point::new(500, 250), 100).unwrap())],
        );
        let s = svg(&scene(
            vec![Layer {
                name: "top & co".into(),
                ink: Ink::Paint {
                    colour: [200, 130, 50],
                    alpha: 230,
                },
                shapes: vec![&back, &hole],
            }],
            false,
        ));
        assert_eq!(
            s,
            concat!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\" viewBox=\"0 -0.5 1 0.5\">\n",
                "<path d=\"M0 -0.5 h1 v0.5 h-1Z\" fill=\"#101418\"/>\n",
                "<g data-layer=\"top &amp; co\" opacity=\"0.902\">\n",
                "<mask id=\"m1\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"-0.5\" width=\"1\" height=\"0.5\"><path d=\"M0 -0.5 h1 v0.5 h-1Z\" fill=\"#fff\"/>\n",
                "<path d=\"M0.6 -0.25 A0.1 0.1 0 0 0 0.4 -0.25 A0.1 0.1 0 0 0 0.6 -0.25Z\" fill=\"#000\"/>\n",
                "</mask>\n",
                "<g mask=\"url(#m1)\">\n",
                "<path d=\"M1 0 L1 -0.5 L0 -0.5 L0 0 L1 0Z\" fill=\"#c88232\"/>\n",
                "</g>\n",
                "</g>\n",
                "</svg>\n"
            )
        );
    }

    #[test]
    fn mirrored_arcs_keep_their_turn() {
        let c = Shape::regions(
            Polarity::Positive,
            [Region::solid(circle(Point::new(500, 250), 100).unwrap())],
        );
        let s = svg(&scene(
            vec![Layer {
                name: "drill".into(),
                ink: Ink::Cut,
                shapes: vec![&c],
            }],
            true,
        ));
        assert!(s.contains("viewBox=\"-1 -0.5 1 0.5\""), "{s}");
        assert!(
            s.contains("<path d=\"M-0.6 -0.25 A0.1 0.1 0 0 1 -0.4 -0.25 A0.1 0.1 0 0 1 -0.6 -0.25Z\" fill=\"#101418\"/>"),
            "{s}"
        );
    }

    #[test]
    fn pens_round_and_square() {
        let round = Shape {
            parts: vec![crate::shape::Part {
                polarity: Polarity::Positive,
                piece: Piece::Stroke(Stroke {
                    path: vec![Edge::line(Point::new(0, 0), Point::new(100, 0))],
                    pen: Pen::Round(20),
                }),
            }],
            ..Shape::default()
        };
        let square = Shape {
            parts: vec![crate::shape::Part {
                polarity: Polarity::Positive,
                piece: Piece::Stroke(Stroke {
                    path: vec![Edge::line(Point::new(0, 0), Point::new(100, 100))],
                    pen: Pen::Square(20),
                }),
            }],
            ..Shape::default()
        };
        let s = svg(&scene(
            vec![Layer {
                name: "silk".into(),
                ink: Ink::Paint {
                    colour: [255, 255, 255],
                    alpha: 255,
                },
                shapes: vec![&round, &square],
            }],
            false,
        ));
        assert!(s.contains("<path d=\"M0 0 L0.1 0\" fill=\"none\" stroke=\"#ffffff\" stroke-width=\"0.02\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"), "{s}");
        assert!(
            s.contains("<path d=\"M-0.01 -0.01 L0.09 -0.11 L0.11 -0.11 L0.11 -0.09 L0.01 0.01 L-0.01 0.01Z\" fill=\"#ffffff\"/>"),
            "{s}"
        );
    }

    #[test]
    fn a_layer_can_carry_a_reference() {
        let sq = Shape::regions(
            Polarity::Positive,
            [Region::solid(
                rect(0, 0, 500, 500, &Corners::SHARP).unwrap(),
            )],
        );
        let ink = |colour| Ink::Paint { colour, alpha: 255 };
        let layers = || {
            vec![
                Layer {
                    name: "a".into(),
                    ink: ink([255, 0, 0]),
                    shapes: vec![&sq],
                },
                Layer {
                    name: "b".into(),
                    ink: ink([0, 255, 0]),
                    shapes: vec![&sq],
                },
            ]
        };
        let plain = svg(&scene(layers(), false));
        assert_eq!(
            svg_with(&scene(layers(), false), &[]),
            plain,
            "no refs: the same bytes"
        );
        let tagged = svg_with(&scene(layers(), false), &[None, Some("b:R1 & co")]);
        assert!(
            tagged.contains("<g data-layer=\"b\" data-ref=\"b:R1 &amp; co\">"),
            "{tagged}"
        );
        assert!(tagged.contains("<g data-layer=\"a\">"), "{tagged}");
    }

    /// A board half a metre wide is written in micrometres, every number
    /// well inside what browsers draw (#1439: Firefox stopped at about
    /// 1.7e7 user units, so a board in nanometres was cut off past 17 mm).
    #[test]
    fn a_wide_boards_numbers_stay_small() {
        let wide = Shape::regions(
            Polarity::Positive,
            [Region::solid(
                rect(0, 0, 500_000_000, 100_000_000, &Corners::SHARP).unwrap(),
            )],
        );
        let s = svg(&Scene {
            view: View {
                window: Rect::new(Point::new(0, 0), Point::new(500_000_000, 100_000_000)),
                width: 1000,
                height: 200,
                mirror: false,
            },
            background: [0, 0, 0],
            layers: vec![Layer {
                name: "edge".into(),
                ink: Ink::Paint {
                    colour: [255, 255, 255],
                    alpha: 255,
                },
                shapes: vec![&wide],
            }],
        });
        assert!(s.contains("viewBox=\"0 -100000 500000 100000\""), "{s}");
        let big = s
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter_map(|t| t.parse::<f64>().ok())
            .fold(0.0_f64, f64::max);
        assert!(big <= 1e6, "the largest number is {big}");
    }

    #[test]
    fn micrometres_are_exact() {
        for (nm, um) in [
            (0, "0"),
            (1, "0.001"),
            (-500, "-0.5"),
            (2000, "2"),
            (1_234_567, "1234.567"),
            (-1_000_010, "-1000.01"),
        ] {
            assert_eq!(super::um(nm), um, "{nm}");
        }
    }
}
