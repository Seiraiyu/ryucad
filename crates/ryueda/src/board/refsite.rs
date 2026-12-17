//! Designator sites (ryueda 16.B): where a part's designator can stand
//! clear of every silk rule and the outline, by geometry alone. DRC
//! attaches the first three to each designator finding as `fixes`;
//! `board find-site --designator` confirms its candidates by DRC.

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Polarity;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};

use super::drc::{near_rule, openings_on};
use super::rules::{Rules, ViaMask};
use super::shapes::{BoardShapes, DesignatorInfo};
use crate::query::Kind;

/// How far out a site may stand from the part's box, and the step.
pub const STEP_NM: i64 = 250_000;
pub const REACH_NM: i64 = 3_000_000;

/// A designator site: where `--ref-at` puts it in the part's frame, its
/// field rotation, where it lands on the board, and how far out it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub ref_at: [i64; 2],
    pub rotation_mdeg: i64,
    pub board_at: [i64; 2],
    pub step_nm: i64,
}

/// The field rotation that reads at `theta` from the part's side.
pub fn field_for(theta: i64, part_mdeg: i64, bottom: bool) -> i64 {
    let f = if bottom {
        theta + part_mdeg
    } else {
        theta - part_mdeg
    };
    f.rem_euclid(360_000)
}

fn place_of(d: &DesignatorInfo) -> Place {
    Place {
        at: Point::new(d.part_at[0], d.part_at[1]),
        rot: Mdeg::new(d.part_mdeg),
        mirror: d.bottom,
        scale: None,
    }
}

/// A board point in the part's frame: `Place::point` undone.
fn to_part(p: Point, place: &Place) -> Point {
    let back = Place {
        at: Point::ORIGIN,
        rot: Mdeg::new(-i64::from(place.rot.get())),
        mirror: false,
        scale: None,
    };
    let q = back.point(Point::new(p.x - place.at.x, p.y - place.at.y));
    if place.mirror {
        Point::new(-q.x, q.y)
    } else {
        q
    }
}

/// The designator drawn at `ref_at`, field rotation `rot`, as
/// `shapes::one` draws it.
pub fn redraw(d: &DesignatorInfo, ref_at: [i64; 2], rot: i64) -> DesignatorInfo {
    let place = place_of(d);
    let text = super::text::centred(
        &d.refdes,
        ref_at,
        rot,
        [d.width_nm, d.height_nm],
        d.stroke_nm,
    )
    .expect("a drawn designator draws again");
    DesignatorInfo {
        shape: text.placed(&place, Polarity::Positive),
        reading_mdeg: super::shapes::reading(rot, d.part_mdeg, d.bottom),
        field_mdeg: rot,
        ..d.clone()
    }
}

/// Up to `count` sites for `d`'s designator, nearest first: round the
/// part's box in its own frame (north, south, east, west, then the
/// corners), reading at 0° then 90°, stepping out by `STEP_NM`. Each is
/// clear of every mask opening by `silk_to_mask`, tented vias by
/// `silk_to_via`, other owners' silk by `silk_to_silk`, other parts'
/// courtyards on its side, and inside the outline by `silk_to_edge`.
pub fn sites(
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    d: &DesignatorInfo,
    count: usize,
) -> Vec<Site> {
    let opts = BodyOptions::default();
    let place = place_of(d);
    let layer = d.layer.as_str();
    let side = usize::from(d.bottom);
    let n = s.n();
    let labels = rules.labels();
    let me = rules.subject_part(&d.owner, Kind::Silk, layer, &labels);
    let to_mask = rules.silk_to_mask_of(&me).value;
    let to_via = rules.silk_to_via_of(&me).value;
    let to_silk = rules.silk_to_silk_of(&me).value;
    let to_edge = rules.silk_to_edge_of(&me).value;
    let mut avoid: Vec<(Body, i64)> = Vec::new();
    for o in openings_on(s, board, side, if side == 0 { 0 } else { n - 1 }) {
        avoid.push((Body::of_shape(&o.shape, &opts), to_mask));
    }
    for v in s.vias.iter().filter(|v| v.mask == ViaMask::Tented) {
        if (side == 0 && v.from == 0) || (side == 1 && v.to == n - 1) {
            avoid.push((Body::of_shape(&v.shape, &opts), to_via));
        }
    }
    for (owner, sh) in s.layers.get(layer).into_iter().flatten() {
        if *owner != d.owner {
            let theirs = rules
                .silk_to_silk_of(&rules.subject_part(owner, Kind::Silk, layer, &labels))
                .value;
            avoid.push((Body::of_shape(sh, &opts), to_silk.max(theirs)));
        }
    }
    for c in s
        .courtyards
        .iter()
        .filter(|c| c.owner != d.owner && c.bottom == d.bottom)
    {
        avoid.push((Body::of_shape(&c.shape, &opts), 0));
    }
    let reach = avoid.iter().map(|x| x.1).max().unwrap_or(0);
    let index = ryu_copper::index::Index::from_bodies(
        1,
        avoid
            .iter()
            .enumerate()
            .map(|(i, (b, _))| (i, 0, b.clone()))
            .collect(),
        opts,
    );
    let outline = Body::of_shape(&s.outline, &opts);
    let edges = Body::of_shape(&s.edges, &opts);
    // The part's box in its own frame: its courtyard's, else its pads'.
    let own: Vec<Point> = s
        .courtyards
        .iter()
        .filter(|c| c.owner == d.owner)
        .filter_map(|c| c.shape.bounds())
        .chain(
            s.pads
                .iter()
                .filter(|p| p.occurrence == d.occurrence)
                .filter_map(|p| p.copper.bounds()),
        )
        .flat_map(|b| {
            [
                Point::new(b.min.x, b.min.y),
                Point::new(b.max.x, b.min.y),
                Point::new(b.min.x, b.max.y),
                Point::new(b.max.x, b.max.y),
            ]
        })
        .map(|p| to_part(p, &place))
        .collect();
    let (Some(x0), Some(x1), Some(y0), Some(y1)) = (
        own.iter().map(|p| p.x).min(),
        own.iter().map(|p| p.x).max(),
        own.iter().map(|p| p.y).min(),
        own.iter().map(|p| p.y).max(),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for k in 0..=REACH_NM / STEP_NM {
        let gap = 100_000 + k * STEP_NM;
        for theta in [0, 90_000] {
            let rot = field_for(theta, d.part_mdeg, d.bottom);
            let Some(tb) = redraw(
                &DesignatorInfo {
                    part_at: [0, 0],
                    part_mdeg: 0,
                    bottom: false,
                    ..d.clone()
                },
                [0, 0],
                rot,
            )
            .shape
            .bounds() else {
                continue;
            };
            let (hw, hh) = ((tb.max.x - tb.min.x) / 2, (tb.max.y - tb.min.y) / 2);
            let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
            for at in [
                [cx, y1 + gap + hh],
                [cx, y0 - gap - hh],
                [x1 + gap + hw, cy],
                [x0 - gap - hw, cy],
                [x1 + gap + hw, y1 + gap + hh],
                [x0 - gap - hw, y1 + gap + hh],
                [x1 + gap + hw, y0 - gap - hh],
                [x0 - gap - hw, y0 - gap - hh],
            ] {
                let moved = redraw(d, at, rot);
                let body = Body::of_shape(&moved.shape, &opts);
                let inside = body
                    .solids
                    .iter()
                    .all(|x| measure::contains(&outline, x.probe()).is_yes())
                    && near_rule(&body, &edges, to_edge) == Verdict::No;
                if !inside {
                    continue;
                }
                let clear = index.near_body(0, &body, reach).iter().all(|near| {
                    near_rule(&body, &avoid[near.key].0, avoid[near.key].1) == Verdict::No
                });
                if !clear {
                    continue;
                }
                let b = place.point(Point::new(at[0], at[1]));
                out.push(Site {
                    ref_at: at,
                    rotation_mdeg: rot,
                    board_at: [b.x, b.y],
                    step_nm: gap,
                });
                if out.len() >= count {
                    return out;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::preset;
    use crate::board::testing::{MM, UM, board};

    #[test]
    fn a_designator_on_a_pad_gets_sites_clear_of_every_silk_rule() {
        let mut s = board(30 * MM, 20 * MM);
        // R1 at (10, 10) mm, its pads ±0.5 mm, its designator on pad 1;
        // R2's art just above R1, so the north site is taken.
        s.smd(
            "R1",
            "1",
            (10 * MM - 500 * UM, 10 * MM),
            (600 * UM, 600 * UM),
            Some("a"),
        )
        .smd(
            "R1",
            "2",
            (10 * MM + 500 * UM, 10 * MM),
            (600 * UM, 600 * UM),
            Some("b"),
        )
        .courtyard("R1", (10 * MM, 10 * MM), (2 * MM, MM), false)
        .designator("R1", (10 * MM - 500 * UM, 10 * MM), "silk.top")
        .silk(
            "b:R2",
            (10 * MM, 11 * MM + 300 * UM),
            (4 * MM, 200 * UM),
            "silk.top",
        );
        let rules = Rules::plain(&preset::JLC_2L);
        let d = s.designators[0].clone();
        let got = sites(&s, "b", &rules, &d, 3);
        assert_eq!(got.len(), 3, "{got:#?}");
        // Nearest first; none north (R2's art); each reads at 0° or 90°.
        assert!(
            got.iter()
                .all(|x| x.board_at[1] <= 10 * MM + 500 * UM + 100 * UM || x.board_at[1] > 12 * MM),
            "{got:#?}"
        );
        assert!(
            got.iter().all(|x| [0, 90_000].contains(&x.rotation_mdeg)),
            "{got:#?}"
        );
        assert!(
            got.windows(2).all(|w| w[0].step_nm <= w[1].step_nm),
            "{got:#?}"
        );
        // Each site, drawn and judged by DRC's own silk rules, is clean.
        for site in &got {
            let mut t = s.clone();
            let moved = redraw(&d, site.ref_at, site.rotation_mdeg);
            t.designators[0] = moved.clone();
            for (o, sh) in t.layers.get_mut("silk.top").unwrap().iter_mut() {
                if o == "b:R1" {
                    *sh = moved.shape.clone();
                }
            }
            let f: Vec<_> =
                crate::board::drc::silk_over(&t, "b", &rules, crate::board::drc::Scope::All)
                    .into_iter()
                    .chain(crate::board::drc::silk_overlap(
                        &t,
                        "b",
                        &rules,
                        crate::board::drc::Scope::All,
                    ))
                    .chain(crate::board::drc::designator_faults(
                        &t,
                        "b",
                        &rules,
                        crate::board::drc::Scope::All,
                    ))
                    .collect();
            assert!(f.is_empty(), "{site:?}: {f:#?}");
        }
    }

    #[test]
    fn a_part_with_no_room_has_no_sites() {
        let mut s = board(3 * MM, 2 * MM);
        s.smd("R1", "1", (MM, MM), (600 * UM, 600 * UM), Some("a"))
            .courtyard("R1", (MM + 500 * UM, MM), (3 * MM, 2 * MM), false)
            .designator("R1", (MM, MM), "silk.top");
        let rules = Rules::plain(&preset::JLC_2L);
        let d = s.designators[0].clone();
        assert!(sites(&s, "b", &rules, &d, 3).is_empty());
    }
}
