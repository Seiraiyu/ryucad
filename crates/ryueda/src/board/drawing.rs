//! A board's drawings (design 924): `drawings/<id>.json`, the footprint
//! format's `Graphic` (a layer and one shape, text included) on the
//! board's silk, fab, mask, documentation and copper layers. Text is
//! centred on its place, and mirrored about it on a bottom layer. On a
//! copper layer it is copper of no net (ryueda 25.B, #2053).

use crate::error::Code;
use crate::fault::Fault;
pub use crate::footprint::Graphic;
use crate::footprint::Shape as Drawn;
use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Polarity;
use ryu_board::shape::Shape;

use super::file::CopperLayer;
pub use super::file::{DRAWING_KIND, DRAWINGS};

/// The copper layer a drawing's `layer` names (`copper.top`,
/// `copper.in1`, `copper.bottom`): one layer, never `copper.inner` or
/// `copper.all`.
pub fn copper(layer: &str) -> Option<CopperLayer> {
    CopperLayer::parse(layer).filter(|_| layer.starts_with("copper."))
}

/// Whether a drawing may go on `layer`: silk, fab and mask, either side,
/// the documentation and user layers, and any one copper layer. Whether
/// the board has that copper layer is judged against its stackup.
pub fn layer_ok(layer: &str) -> bool {
    if copper(layer).is_some() {
        return true;
    }
    if !crate::footprint::layer_known(layer) {
        return false;
    }
    let kind = layer.split('.').next().unwrap_or(layer);
    !matches!(
        kind,
        "copper" | "paste" | "courtyard" | "adhesive" | "edge" | "margin"
    )
}

/// A drawing's faults.
pub fn judge(g: &Graphic) -> Vec<Fault> {
    let mut out = Vec::new();
    if !layer_ok(&g.layer) {
        out.push(
            Fault::error(
                Code::InvalidDocument,
                format!("a board drawing can't go on {}: silk, fab and mask (top or bottom), one copper layer (copper.top, copper.in1 …, copper.bottom), drawings, comments, eco.1, eco.2 or user.1 to user.45", g.layer),
            )
            .with("pointer", "/layer"),
        );
    }
    if let Drawn::Text { rotation_mdeg, .. } = &g.shape
        && !crate::footprint::within_a_turn(*rotation_mdeg)
    {
        out.push(crate::footprint::turn_fault(
            Code::BoardOutOfRange,
            "/rotation_mdeg",
        ));
    }
    if let Drawn::Text {
        outline: Some(o), ..
    } = &g.shape
        && let Some(why) = super::outlined::fault(o)
    {
        out.push(
            Fault::error(
                Code::InvalidDocument,
                format!("a text's outline that can't be drawn: {why}"),
            )
            .with("pointer", "/outline/polygons"),
        );
    }
    if let Some(why) = crate::footprint::undrawable(&g.shape) {
        out.push(
            Fault::error(
                Code::InvalidDocument,
                format!("a drawing that can't be drawn: {why}"),
            )
            .with("pointer", "/"),
        );
    }
    out
}

/// A drawing's shape on the board, and the characters the font lacks.
pub fn shape(g: &Graphic) -> Option<(Shape, Vec<char>)> {
    let s = match &g.shape {
        Drawn::Text {
            text,
            at,
            rotation_mdeg,
            size_nm,
            thickness_nm,
            hidden,
            mirrored,
            justify,
            outline: _,
        } => {
            if *hidden {
                return None;
            }
            // Read mirrored, in the board's frame: a bottom layer's text
            // unless it says otherwise (#1814). Turned, then mirrored.
            let bottom = mirrored.unwrap_or(g.layer.ends_with(".bottom"));
            let at0 = match g.shape.outline() {
                Some(o) => super::outlined::shape(o)?,
                None => {
                    super::text::aligned(text, [0, 0], 0, *size_nm, *thickness_nm, false, *justify)
                        .ok()?
                }
            };
            // Reduced before it is turned or negated: a file's may be
            // i64::MIN. Read from its own side, it reads at its own turn.
            let own = i64::from(Mdeg::new(*rotation_mdeg).get());
            let over = super::text::upright(&g.layer, own);
            // Half a turn about its own middle, which an outline need not
            // have on the text's place, as ryueda's own strokes do (#2331).
            let at0 = match at0.bounds() {
                Some(b) if over != 0 && g.shape.has_outline() => {
                    let about = Place {
                        at: Point::new(b.min.x + b.max.x, b.min.y + b.max.y),
                        rot: Mdeg::new(over),
                        mirror: false,
                        scale: None,
                    };
                    at0.placed(&about, Polarity::Positive)
                }
                _ => at0,
            };
            let turn = own + if g.shape.has_outline() { 0 } else { over };
            let place = Place {
                at: Point::new(at[0], at[1]),
                rot: Mdeg::new(if bottom { -turn } else { turn }),
                mirror: bottom,
                scale: None,
            };
            let missing = at0.missing.clone();
            return Some((at0.placed(&place, Polarity::Positive), missing));
        }
        other => super::graphic::drawn(other),
    };
    (!s.parts.is_empty()).then_some((s, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::footprint::Shape as Drawn;

    fn text(layer: &str) -> Graphic {
        Graphic {
            layer: layer.into(),
            shape: Drawn::Text {
                text: "HH".into(),
                at: [10_000_000, 10_000_000],
                rotation_mdeg: 0,
                size_nm: [1_000_000, 1_000_000],
                thickness_nm: 150_000,
                hidden: false,
                mirrored: None,
                justify: None,
                outline: None,
            },
        }
    }

    fn flagged(layer: &str, rotation_mdeg: i64, flag: Option<bool>) -> Graphic {
        let mut g = text(layer);
        if let Drawn::Text {
            rotation_mdeg: r,
            mirrored,
            text,
            ..
        } = &mut g.shape
        {
            *r = rotation_mdeg;
            *mirrored = flag;
            *text = "R12".into();
        }
        g
    }

    /// #2415: a text is upright on a layer people read, on either side,
    /// and as it was placed on one that is made.
    #[test]
    fn a_text_on_a_layer_people_read_is_upright() {
        let draw = |layer: &str, rot| shape(&flagged(layer, rot, None)).unwrap().0;
        for layer in ["fab.top", "fab.bottom", "drawings", "user.1"] {
            for (turned, upright) in [(180_000, 0), (270_000, 90_000), (135_000, -45_000)] {
                assert_eq!(
                    draw(layer, turned),
                    draw(layer, upright),
                    "{layer} {turned}"
                );
            }
            assert_ne!(draw(layer, 90_000), draw(layer, 0), "{layer}");
        }
        for layer in ["silk.top", "silk.bottom", "copper.top", "mask.top"] {
            assert_ne!(draw(layer, 180_000), draw(layer, 0), "{layer}");
        }
    }

    /// An outlined text is turned upright about its own middle (#2331),
    /// though its outline lies to one side of its place.
    #[test]
    fn an_outlined_text_is_upright_about_its_own_middle() {
        let draw = |layer: &str, rot: i64| {
            let mut g = flagged(layer, rot, None);
            let Drawn::Text {
                text,
                size_nm,
                thickness_nm,
                justify,
                outline,
                ..
            } = &mut g.shape
            else {
                unreachable!()
            };
            // An L right of its place: 3 by 2 mm, from x 1 mm.
            let l = [[1, 0], [4, 0], [4, 1], [2, 1], [2, 2], [1, 2]];
            *outline = Some(Box::new(crate::footprint::Outline {
                text: text.clone(),
                size_nm: *size_nm,
                thickness_nm: *thickness_nm,
                justify: *justify,
                polygons: vec![vec![l.map(|p| p.map(|v| v * 1_000_000)).to_vec()]],
            }));
            shape(&g).unwrap().0
        };
        for layer in ["fab.top", "fab.bottom"] {
            for rot in [180_000, 135_000, 270_000] {
                let (kept, turned) = (draw("silk.top", rot), draw(layer, rot));
                if layer == "fab.top" && rot % 90_000 == 0 {
                    // The same box, the other way up (an L's own box at 45°
                    // isn't the same both ways up).
                    assert_eq!(kept.bounds(), turned.bounds(), "{rot}");
                }
                assert_ne!(kept, turned, "{layer} {rot}");
            }
            let silk = layer.replace("fab", "silk");
            assert_eq!(draw(layer, 0), draw(&silk, 0), "{layer}");
        }
    }

    /// #1814: `mirrored` says how a drawing reads in the board's frame,
    /// over its layer's default: a bottom string told `false` draws as
    /// the top's, a top string told `true` as the bottom's, at any turn.
    #[test]
    fn a_drawings_flag_overrides_its_layers_mirror() {
        for rot in [0, 90_000, 135_000, 270_000] {
            let draw = |g: &Graphic| shape(g).unwrap().0;
            assert_eq!(
                draw(&flagged("silk.bottom", rot, Some(false))),
                draw(&flagged("silk.top", rot, None)),
                "{rot}"
            );
            assert_eq!(
                draw(&flagged("silk.top", rot, Some(true))),
                draw(&flagged("silk.bottom", rot, None)),
                "{rot}"
            );
            assert_eq!(
                draw(&flagged("silk.bottom", rot, Some(true))),
                draw(&flagged("silk.bottom", rot, None)),
                "{rot}"
            );
            assert_ne!(
                draw(&flagged("silk.top", rot, None)),
                draw(&flagged("silk.bottom", rot, None)),
                "{rot}"
            );
        }
    }

    #[test]
    fn drawings_go_on_one_layer_each_copper_included() {
        for ok in [
            "silk.top",
            "silk.bottom",
            "fab.top",
            "mask.bottom",
            "drawings",
            "comments",
            "eco.1",
            "user.7",
            "copper.top",
            "copper.in1",
            "copper.bottom",
        ] {
            assert!(judge(&text(ok)).is_empty(), "{ok}");
        }
        for bad in [
            "copper.inner",
            "copper.all",
            "copper.in0",
            "copper",
            "top",
            "paste.top",
            "courtyard.top",
            "edge",
            "margin",
            "adhesive.top",
            "silk",
        ] {
            let f = judge(&text(bad));
            assert_eq!(f[0].error.code, Code::InvalidDocument, "{bad}");
            assert_eq!(f[0].error.details["pointer"], "/layer");
        }
        let neg = Graphic {
            layer: "silk.top".into(),
            shape: Drawn::Line {
                start: [0, 0],
                end: [1, 1],
                width_nm: -1,
            },
        };
        assert_eq!(judge(&neg)[0].error.details["pointer"], "/");
    }

    #[test]
    fn text_on_the_bottom_is_its_top_twin_mirrored_about_its_place() {
        let (top, _) = shape(&text("silk.top")).unwrap();
        let (bottom, _) = shape(&text("silk.bottom")).unwrap();
        let (t, b) = (top.bounds().unwrap(), bottom.bounds().unwrap());
        assert_eq!(
            (b.min.x, b.max.x),
            (20_000_000 - t.max.x, 20_000_000 - t.min.x)
        );
        assert_eq!((b.min.y, b.max.y), (t.min.y, t.max.y));
    }
}
