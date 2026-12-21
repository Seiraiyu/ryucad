//! A board document's dimensions and datums (design 1357): what each
//! measures on the board, as sheet feet and a value in board nanometres
//! ([`geometry`]), drawn by `ryu_draw::dim` ([`draw`]). Layout and drawing
//! share the geometry, so a written offset is the drawn one.

use super::refs::Ref;
use super::resolve::{Board, Feature, resolve, unresolved};
use super::view::Map;
use super::{Along, AnnType, Annotation, Axis, DocUnit};
use crate::error::{Error, Result};
use ryu_draw::dim::{self, Drawn, Label};
use ryu_draw::place::Clearance;
use ryu_draw::symbol::{Run, Symbol};
use ryu_draw::{Item, LineKind, P, Standard};

/// What a dimension measures, on the sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Geom {
    Linear {
        feet: [P; 2],
        dir: P,
        normal: P,
        value: f64,
    },
    Ordinate {
        foot: P,
        horizontal: bool,
        value: f64,
    },
    Radial {
        centre: P,
        r: f64,
        value: f64,
        diameter: bool,
    },
}

fn feature(b: &Board, role: &str, text: &str) -> Result<Feature> {
    let r = Ref::parse(text).ok_or_else(|| unresolved(role, text, Vec::new()))?;
    resolve(b, &r).map_err(|c| unresolved(role, text, c))
}

/// What `a` measures through `m`, or why a reference doesn't resolve.
pub fn geometry(a: &Annotation, b: &Board, m: &Map) -> Result<Geom> {
    let sgn = if m.mirror { -1.0 } else { 1.0 };
    match a.kind {
        AnnType::Linear => {
            if let (Some("outline"), Some(axis)) = (a.a.as_deref(), a.extent) {
                let Feature::Rect(lo, hi) = feature(b, "a", "outline")? else {
                    unreachable!("the outline resolves to its extent")
                };
                return Ok(match axis {
                    Axis::X => Geom::Linear {
                        feet: [m.p(lo), m.p([hi[0], lo[1]])],
                        dir: [sgn, 0.0],
                        normal: [0.0, 1.0],
                        value: (hi[0] - lo[0]) as f64,
                    },
                    Axis::Y => Geom::Linear {
                        feet: [m.p([hi[0], lo[1]]), m.p(hi)],
                        dir: [0.0, 1.0],
                        normal: [sgn, 0.0],
                        value: (hi[1] - lo[1]) as f64,
                    },
                });
            }
            let pa = feature(b, "a", a.a.as_deref().unwrap_or_default())?.point();
            let pb = feature(b, "b", a.b.as_deref().unwrap_or_default())?.point();
            let (dx, dy) = ((pb[0] - pa[0]) as f64, (pb[1] - pa[1]) as f64);
            let along = a.along.unwrap_or(if dx.abs() >= dy.abs() {
                Along::Horizontal
            } else {
                Along::Vertical
            });
            let (fa, fb) = (m.p(pa), m.p(pb));
            Ok(match along {
                Along::Horizontal => Geom::Linear {
                    feet: [fa, fb],
                    dir: [1.0, 0.0],
                    normal: [0.0, 1.0],
                    value: dx.abs(),
                },
                Along::Vertical => Geom::Linear {
                    feet: [fa, fb],
                    dir: [0.0, 1.0],
                    normal: [1.0, 0.0],
                    value: dy.abs(),
                },
                Along::Aligned => {
                    let u = ryu_draw::place::unit([fb[0] - fa[0], fb[1] - fa[1]]);
                    Geom::Linear {
                        feet: [fa, fb],
                        dir: u,
                        normal: [-u[1], u[0]],
                        value: ryu_math::hypot(dx, dy),
                    }
                }
            })
        }
        AnnType::Ordinate => {
            let origin = match a.datum {
                Some(g) => b.datums.get(&g).copied().ok_or_else(|| {
                    unresolved(
                        "datum",
                        &format!("datum/{g}"),
                        b.datums.keys().map(|k| format!("datum/{k}")).collect(),
                    )
                })?,
                None => [0, 0],
            };
            let p = feature(b, "of", a.of.as_deref().unwrap_or_default())?.point();
            let horizontal = a.along != Some(Along::Vertical);
            let value = if horizontal {
                p[0] - origin[0]
            } else {
                p[1] - origin[1]
            } as f64;
            Ok(Geom::Ordinate {
                foot: m.p(p),
                horizontal,
                value,
            })
        }
        AnnType::Radius | AnnType::Diameter => {
            let of = a.of.as_deref().unwrap_or_default();
            let (centre, r) = match feature(b, "of", of)? {
                Feature::Circle { centre, d } => (centre, d as f64 / 2.0),
                Feature::Arc { centre, r } => (centre, r),
                _ => {
                    return Err(unresolved("of", of, Vec::new()).with(
                        "reason",
                        "a radius or diameter measures a hole, a via or an arc edge",
                    ));
                }
            };
            let diameter = a.kind == AnnType::Diameter;
            Ok(Geom::Radial {
                centre: m.p(centre),
                r: r * m.k,
                value: if diameter { 2.0 * r } else { r },
                diameter,
            })
        }
        _ => unreachable!("only dimensions have geometry"),
    }
}

/// A value in board nanometres as the document prints it: in its unit at
/// its precision, ASME's inches without a leading zero.
pub fn text(nm: f64, unit: DocUnit, precision: u32, standard: Standard) -> String {
    dim::decimal(
        nm / unit.nm(),
        precision,
        unit == DocUnit::In && standard == Standard::Asme,
    )
}

/// `a` drawn: its geometry with its written offset or place.
pub fn draw(
    a: &Annotation,
    g: &Geom,
    m: &Map,
    unit: DocUnit,
    precision: u32,
    standard: Standard,
    room: &dyn Fn() -> Clearance<'static>,
) -> Drawn {
    let written = a.at.map(|w| [w[0] as f64 / 1e6, w[1] as f64 / 1e6]);
    let off = |fallback: f64| a.offset.map_or(fallback, |o| o as f64 / 1e6);
    let pv = m.place();
    match g {
        Geom::Linear {
            feet,
            dir,
            normal,
            value,
        } => {
            let runs = [Run::Text(text(*value, unit, precision, standard))];
            let side = dim::linear_side(&pv, *feet, *normal);
            let o = off(dim::linear_offset(&pv, *feet, *normal, side, 0));
            let label = Label {
                runs: &runs,
                stack: None,
                boxed: false,
            };
            dim::linear(standard, label, &pv, *feet, *dir, *normal, o, written).0
        }
        Geom::Ordinate {
            foot,
            horizontal,
            value,
        } => {
            let runs = [Run::Text(text(*value, unit, precision, standard))];
            let o = off(dim::ordinate_offset(&pv, *foot, *horizontal));
            dim::ordinate(standard, &runs, *foot, *horizontal, o).0
        }
        Geom::Radial {
            centre,
            r,
            value,
            diameter,
        } => {
            let v = text(*value, unit, precision, standard);
            let runs = if *diameter {
                vec![Run::Symbol(Symbol::Diameter), Run::Text(v)]
            } else {
                vec![Run::Text(format!("R{v}"))]
            };
            dim::radial(standard, room, &pv, &runs, *centre, *r, written).0
        }
    }
}

/// A datum's mark at `at` on the sheet: a circle with a cross and its
/// key beside it.
pub fn datum(at: P, key: &str, standard: Standard) -> Drawn {
    let stroke = standard.stroke(LineKind::Thin);
    let r = 1.5;
    let mut items = vec![
        Item::Path {
            path: ryu_draw::Path::circle(at, r),
            stroke: Some(stroke.clone()),
            fill: None,
        },
        Item::Path {
            path: ryu_draw::Path::polyline(
                &[[at[0] - 2.0 * r, at[1]], [at[0] + 2.0 * r, at[1]]],
                false,
            ),
            stroke: Some(stroke.clone()),
            fill: None,
        },
        Item::Path {
            path: ryu_draw::Path::polyline(
                &[[at[0], at[1] - 2.0 * r], [at[0], at[1] + 2.0 * r]],
                false,
            ),
            stroke: Some(stroke),
            fill: None,
        },
    ];
    let sz = dim::text_size(standard);
    let t = [at[0] + 2.5 * r, at[1] + 2.5 * r];
    items.push(Item::Text {
        text: format!("DATUM {key}"),
        at: t,
        size: sz,
        angle: 0.0,
        anchor: ryu_draw::Anchor::Start,
        colour: ryu_draw::Colour::BLACK,
    });
    let tb = dim::text_box(
        &[Run::Text(format!("DATUM {key}"))],
        t,
        sz,
        0.0,
        ryu_draw::Anchor::Start,
    );
    Drawn {
        items,
        lines: Vec::new(),
        boxes: vec![tb],
    }
}

/// A dimension's or datum's error as a finding: the annotation's key on it.
pub fn finding(key: &str, e: Error) -> crate::fault::Fault {
    crate::fault::Fault {
        severity: crate::fault::Severity::Error,
        error: e.with("annotation", key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::{AnnType, Annotation, Axis, Content, Key, Scale, Side, View};

    #[test]
    fn the_overall_extent_measures_the_outline_and_an_ordinate_its_datum() {
        let (file, shapes) = crate::board::document::resolve::tests::fixture();
        let v = View {
            sheet: Key {
                kind: 's',
                number: 1,
            },
            at: Some([200_000_000, 150_000_000]),
            scale: Some(Scale { sheet: 1, board: 1 }),
            side: Side::Top,
            content: Content::Fabrication,
            outlines: None,
            designators: None,
            values: None,
            pin1: None,
            polarity: None,
            dnp: None,
        };
        let m = crate::board::document::view::Map::of(&v, &file).unwrap();
        let b = crate::board::document::resolve::Board {
            id: "b",
            file: &file,
            shapes: &shapes,
            placements: &Default::default(),
            datums: Default::default(),
        };
        let mut x = Annotation::of(AnnType::Linear);
        x.a = Some("outline".into());
        x.extent = Some(Axis::X);
        let g = geometry(&x, &b, &m).unwrap();
        let Geom::Linear {
            feet,
            value,
            normal,
            ..
        } = g
        else {
            panic!()
        };
        assert_eq!(value, 40_000_000.0);
        assert_eq!(feet, [[180.0, 135.0], [220.0, 135.0]]);
        assert_eq!(normal, [0.0, 1.0]);
        assert_eq!(
            text(
                value,
                crate::board::document::DocUnit::Mm,
                2,
                Standard::Asme
            ),
            "40.00"
        );
        assert_eq!(
            text(
                value,
                crate::board::document::DocUnit::In,
                3,
                Standard::Asme
            ),
            "1.575"
        );
        assert_eq!(
            text(5e6, crate::board::document::DocUnit::In, 3, Standard::Asme),
            ".197"
        );
        let mut o = Annotation::of(AnnType::Ordinate);
        o.of = Some("hole/m2".into());
        let Geom::Ordinate {
            value, horizontal, ..
        } = geometry(&o, &b, &m).unwrap()
        else {
            panic!()
        };
        assert_eq!((value, horizontal), (37_000_000.0, true));
        let mut r = Annotation::of(AnnType::Diameter);
        r.of = Some("hole/m1".into());
        let Geom::Radial {
            r: rr,
            value,
            diameter,
            ..
        } = geometry(&r, &b, &m).unwrap()
        else {
            panic!()
        };
        assert!((rr - 1.6).abs() < 1e-12);
        assert_eq!((value, diameter), (3_200_000.0, true));
        r.of = Some("hole/nope".into());
        let e = geometry(&r, &b, &m).unwrap_err();
        assert_eq!(e.code, crate::error::Code::DrawingReferenceUnresolved);
        assert_eq!(e.details["role"], "of");
    }
}
