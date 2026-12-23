//! Designator sites (ryueda 16.B): where a part's designator can stand
//! clear of every silk rule and the outline, by geometry alone. DRC
//! attaches the first three to each designator finding as `fixes`;
//! `board find-site --designator` confirms its candidates by DRC.

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Polarity;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_copper::tree::grown;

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
        field_at: ref_at,
        ..d.clone()
    }
}

/// What a designator's site must clear, built once per board (ryueda
/// 16.B): each side's openings, tented vias, silk and courtyards, indexed.
pub struct World {
    /// Per side: (owner, what, body); `what` is the item's kind.
    avoid: [Vec<(String, What, Body)>; 2],
    index: [ryu_copper::index::Index<usize>; 2],
    /// The widest silk_to_silk any other owner asks.
    widest_theirs: i64,
    outline: Body,
    /// The outline's box: a site whose box leaves it is skipped unbuilt.
    outline_box: Option<ryu_board::geom::Rect>,
    edges: Body,
}

#[derive(Clone, Copy)]
enum What {
    Mask,
    Via,
    /// Another owner's silk, with its own silk_to_silk.
    Silk(i64),
    Courtyard,
}

impl World {
    pub fn new(s: &BoardShapes, board: &str, rules: &Rules) -> World {
        let opts = BodyOptions::default();
        let n = s.n();
        let labels = rules.labels();
        let mut widest_theirs = 0;
        let mut side_of = |side: usize| {
            let layer = ["silk.top", "silk.bottom"][side];
            let mut v: Vec<(String, What, Body)> = Vec::new();
            for o in openings_on(s, board, side, if side == 0 { 0 } else { n - 1 }) {
                v.push((o.reference, What::Mask, Body::of_shape(&o.shape, &opts)));
            }
            for via in s.vias.iter().filter(|v| v.mask == ViaMask::Tented) {
                if (side == 0 && via.from == 0) || (side == 1 && via.to == n - 1) {
                    v.push((String::new(), What::Via, Body::of_shape(&via.shape, &opts)));
                }
            }
            for (owner, sh) in s.layers.get(layer).into_iter().flatten() {
                let theirs = rules
                    .silk_to_silk_of(&rules.subject_part(owner, Kind::Silk, layer, &labels))
                    .value;
                widest_theirs = widest_theirs.max(theirs);
                v.push((owner.clone(), What::Silk(theirs), Body::of_shape(sh, &opts)));
            }
            for c in s.courtyards.iter().filter(|c| c.bottom == (side == 1)) {
                v.push((
                    c.owner.clone(),
                    What::Courtyard,
                    Body::of_shape(&c.shape, &opts),
                ));
            }
            v
        };
        let avoid = [side_of(0), side_of(1)];
        let index = [0, 1].map(|k| {
            ryu_copper::index::Index::from_bodies(
                1,
                avoid[k]
                    .iter()
                    .enumerate()
                    .map(|(i, (_, _, b))| (i, 0, b.clone()))
                    .collect(),
                opts,
            )
        });
        World {
            avoid,
            index,
            widest_theirs,
            outline: Body::of_shape(&s.outline, &opts),
            outline_box: s.outline.bounds(),
            edges: Body::of_shape(&s.edges, &opts),
        }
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
    sites_in(&World::new(s, board, rules), s, rules, d, count)
}

/// [`sites`] in a [`World`] built once for many designators.
pub fn sites_in(
    w: &World,
    s: &BoardShapes,
    rules: &Rules,
    d: &DesignatorInfo,
    count: usize,
) -> Vec<Site> {
    let opts = BodyOptions::default();
    let place = place_of(d);
    let layer = d.layer.as_str();
    let side = usize::from(d.bottom);
    let labels = rules.labels();
    let me = rules.subject_part(&d.owner, Kind::Silk, layer, &labels);
    let to_mask = rules.silk_to_mask_of(&me).value;
    let to_via = rules.silk_to_via_of(&me).value;
    let to_silk = rules.silk_to_silk_of(&me).value;
    let to_edge = rules.silk_to_edge_of(&me).value;
    let need = |what: What| match what {
        What::Mask => to_mask,
        What::Via => to_via,
        What::Silk(theirs) => to_silk.max(theirs),
        What::Courtyard => 0,
    };
    let reach = to_mask.max(to_via).max(to_silk).max(w.widest_theirs);
    let (avoid, index, outline, edges) = (&w.avoid[side], &w.index[side], &w.outline, &w.edges);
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
    // Each reading's text drawn once at the part frame's origin: a site
    // is it moved there, then placed with the part.
    let drawn: Vec<(i64, ryu_board::shape::Shape, i64, i64)> = [0, 90_000]
        .into_iter()
        .filter_map(|theta| {
            let rot = field_for(theta, d.part_mdeg, d.bottom);
            let text = super::text::centred(
                &d.refdes,
                [0, 0],
                rot,
                [d.width_nm, d.height_nm],
                d.stroke_nm,
            )
            .ok()?;
            let tb = text.bounds()?;
            Some((
                rot,
                text,
                (tb.max.x - tb.min.x) / 2,
                (tb.max.y - tb.min.y) / 2,
            ))
        })
        .collect();
    let mut out = Vec::new();
    for k in 0..=REACH_NM / STEP_NM {
        let gap = 100_000 + k * STEP_NM;
        for (rot, text, hw, hh) in &drawn {
            let (rot, hw, hh) = (*rot, *hw, *hh);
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
                let shift = Place {
                    at: Point::new(at[0], at[1]),
                    rot: Mdeg::new(0),
                    mirror: false,
                    scale: None,
                };
                let shape = text
                    .placed(&shift, Polarity::Positive)
                    .placed(&place, Polarity::Positive);
                if let (Some(b), Some(o)) = (shape.bounds(), w.outline_box)
                    && (b.min.x < o.min.x
                        || b.min.y < o.min.y
                        || b.max.x > o.max.x
                        || b.max.y > o.max.y)
                {
                    continue;
                }
                let body = Body::of_shape(&shape, &opts);
                let Some(bb) = body.bounds() else { continue };
                // Clear of what it avoids first, the cheaper refusal on a
                // dense board: the items whose boxes come within reach,
                // judged one by one until one is too near.
                let q = grown(&bb, reach + 2 * body.bound + 2 * opts.bound());
                let clear = index.in_box(0, &q).into_iter().all(|k| {
                    let (owner, what, b) = &avoid[k];
                    // Its own silk and courtyard are its own.
                    (matches!(what, What::Silk(_) | What::Courtyard) && *owner == d.owner)
                        || near_rule(&body, b, need(*what)) == Verdict::No
                });
                if !clear {
                    continue;
                }
                let inside = body
                    .solids
                    .iter()
                    .all(|x| measure::contains(outline, x.probe()).is_yes())
                    && near_rule(&body, edges, to_edge) == Verdict::No;
                if !inside {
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
                    *sh = moved.shape.clone().into();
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
