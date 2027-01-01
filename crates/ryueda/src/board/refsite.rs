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
use crate::error::Code;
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
        false,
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
    /// Per side, beside `avoid`: the occurrence whose pad an opening is,
    /// so a part judged away from where the board has it skips its own
    /// stale openings (ryueda 26.B, #1813).
    occ: [Vec<Option<String>>; 2],
    index: [ryu_copper::index::Index<usize>; 2],
    /// The widest silk_to_silk any other owner asks.
    widest_theirs: i64,
    /// The widest silk_to_mask any owner's silk asks.
    widest_mask: i64,
    outline: Body,
    /// The outline's box: a site whose box leaves it is skipped unbuilt.
    outline_box: Option<ryu_board::geom::Rect>,
    edges: Body,
}

#[derive(Clone, Copy)]
enum What {
    Mask,
    Via,
    /// An owner's silk, with its silk_to_silk and silk_to_mask, and
    /// whether it is its designator.
    Silk(i64, i64, bool),
    Courtyard,
}

impl World {
    pub fn new(s: &BoardShapes, board: &str, rules: &Rules) -> World {
        let opts = BodyOptions::default();
        let n = s.n();
        let labels = rules.labels();
        let mut widest_theirs = 0;
        let mut widest_mask = 0;
        let silk = super::drc::silk_items(s);
        let mut side_of = |side: usize| {
            let layer = ["silk.top", "silk.bottom"][side];
            let mut v: Vec<(String, What, Body)> = Vec::new();
            let mut occ: Vec<Option<String>> = Vec::new();
            for o in openings_on(s, board, side, if side == 0 { 0 } else { n - 1 }) {
                occ.push(match &o.key {
                    super::layout::Key::Pad { occ, .. } => Some(occ.clone()),
                    _ => None,
                });
                v.push((o.reference, What::Mask, Body::of_shape(&o.shape, &opts)));
            }
            for via in s.vias.iter().filter(|v| v.mask == ViaMask::Tented) {
                if (side == 0 && via.from == 0) || (side == 1 && via.to == n - 1) {
                    v.push((
                        format!("{board}:via/{}", via.id),
                        What::Via,
                        Body::of_shape(&via.shape, &opts),
                    ));
                }
            }
            for item in silk.iter().filter(|i| i.side == side) {
                let owner = item.owner;
                let subject = rules.subject_part(owner, Kind::Silk, layer, &labels);
                let theirs = rules.silk_to_silk_of(&subject).value;
                let to_mask = rules.silk_to_mask_of(&subject).value;
                widest_theirs = widest_theirs.max(theirs);
                widest_mask = widest_mask.max(to_mask);
                v.push((
                    owner.to_owned(),
                    What::Silk(theirs, to_mask, item.designator),
                    Body::of_shape(item.shape, &opts),
                ));
            }
            for c in s.courtyards.iter().filter(|c| c.bottom == (side == 1)) {
                v.push((
                    c.owner.clone(),
                    What::Courtyard,
                    Body::of_shape(&c.shape, &opts),
                ));
            }
            // The openings come first, so `occ` is a prefix of `v`.
            (v, occ)
        };
        let (a0, o0) = side_of(0);
        let (a1, o1) = side_of(1);
        let avoid = [a0, a1];
        let occ = [o0, o1];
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
            occ,
            index,
            widest_theirs,
            widest_mask,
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
/// `silk_to_via`, other silk, the rest of its own part's too (#2753), by
/// `silk_to_silk`, other parts'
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
    let Some(own) = own_of(s, d) else {
        return Vec::new();
    };
    sites_with(w, rules, d, &own, count)
}

/// `d`'s part where the board has it.
pub fn own_of(s: &BoardShapes, d: &DesignatorInfo) -> Option<Own> {
    let place = place_of(d);
    // The part's box in its own frame: its courtyard's and its pads'.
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
        .flat_map(corners)
        .map(|p| to_part(p, &place))
        .collect();
    Own::of(&own, Vec::new(), Vec::new(), false)
}

fn corners(b: ryu_board::geom::Rect) -> [Point; 4] {
    [
        Point::new(b.min.x, b.min.y),
        Point::new(b.max.x, b.min.y),
        Point::new(b.min.x, b.max.y),
        Point::new(b.max.x, b.max.y),
    ]
}

/// The part a designator belongs to, as a site judges it: its box in its
/// own frame, its own pads' mask openings and the rest of its own silk on
/// the designator's side, and whether it is judged away from where the board has it (ryueda 26.B,
/// #1813: the legaliser's candidates). Moved, the board's openings of
/// its occurrence and its silk are stale and skipped, and `masks` and
/// `silk` stand for them.
pub struct Own {
    x0: i64,
    x1: i64,
    y0: i64,
    y1: i64,
    masks: Vec<Body>,
    silk: Vec<Body>,
    moved: bool,
}

impl Own {
    fn of(own: &[Point], masks: Vec<Body>, silk: Vec<Body>, moved: bool) -> Option<Own> {
        Some(Own {
            x0: own.iter().map(|p| p.x).min()?,
            x1: own.iter().map(|p| p.x).max()?,
            y0: own.iter().map(|p| p.y).min()?,
            y1: own.iter().map(|p| p.y).max()?,
            masks,
            silk,
            moved,
        })
    }

    /// A part drawn at a place it isn't on the board (the legaliser's
    /// candidate): its pads, courtyard and the rest of its silk on `d`'s
    /// layer as `shapes::part_drawn` draws them.
    pub fn drawn(
        d: &DesignatorInfo,
        pads: &[super::shapes::PadInfo],
        courtyard: Option<&super::shapes::CourtyardInfo>,
        silk: &[ryu_board::shape::Shape],
    ) -> Option<Own> {
        let opts = BodyOptions::default();
        let place = place_of(d);
        let side = usize::from(d.bottom);
        let own: Vec<Point> = courtyard
            .and_then(|c| c.shape.bounds())
            .into_iter()
            .chain(pads.iter().filter_map(|p| p.copper.bounds()))
            .flat_map(corners)
            .map(|p| to_part(p, &place))
            .collect();
        let masks = pads
            .iter()
            .filter_map(|p| p.mask[side].as_ref())
            .map(|m| Body::of_shape(m, &opts))
            .collect();
        let silk = silk.iter().map(|x| Body::of_shape(x, &opts)).collect();
        Own::of(&own, masks, silk, true)
    }
}

/// What a designator's silk must clear, by its rules.
struct Need {
    to_mask: i64,
    to_via: i64,
    to_silk: i64,
    to_edge: i64,
    reach: i64,
}

impl Need {
    fn of(w: &World, rules: &Rules, d: &DesignatorInfo) -> Need {
        let labels = rules.labels();
        let me = rules.subject_part(&d.owner, Kind::Silk, d.layer.as_str(), &labels);
        let to_mask = rules.silk_to_mask_of(&me).value;
        let to_via = rules.silk_to_via_of(&me).value;
        let to_silk = rules.silk_to_silk_of(&me).value;
        let to_edge = rules.silk_to_edge_of(&me).value;
        Need {
            to_mask,
            to_via,
            to_silk,
            to_edge,
            reach: to_mask.max(to_via).max(to_silk).max(w.widest_theirs),
        }
    }

    fn of_what(&self, what: What) -> i64 {
        match what {
            What::Mask => self.to_mask,
            What::Via => self.to_via,
            What::Silk(theirs, ..) => self.to_silk.max(theirs),
            What::Courtyard => 0,
        }
    }
}

/// What keeps `shape`, `d`'s designator drawn on the board, from being a
/// site, if anything: a silk rule it breaks, or the outline it leaves;
/// by its code and what it met.
fn stops(
    w: &World,
    need: &Need,
    d: &DesignatorInfo,
    own: &Own,
    shape: &ryu_board::shape::Shape,
) -> Option<(Code, String)> {
    let opts = BodyOptions::default();
    let side = usize::from(d.bottom);
    let board = d.owner.split_once(':').map_or("", |x| x.0);
    let edge = || Some((Code::SilkOffBoard, format!("{board}:edge")));
    if let (Some(b), Some(o)) = (shape.bounds(), w.outline_box)
        && (b.min.x < o.min.x || b.min.y < o.min.y || b.max.x > o.max.x || b.max.y > o.max.y)
    {
        return edge();
    }
    let body = Body::of_shape(shape, &opts);
    let Some(bb) = body.bounds() else {
        return edge();
    };
    // Clear of what it avoids first, the cheaper refusal on a dense
    // board: the items whose boxes come within reach, judged one by one
    // until one is too near.
    let q = grown(&bb, need.reach + 2 * body.bound + 2 * opts.bound());
    let (avoid, occ) = (&w.avoid[side], &w.occ[side]);
    let met = w.index[side].in_box(0, &q).into_iter().find(|&k| {
        let (owner, what, b) = &avoid[k];
        // Itself and its courtyard are its own; moved, its own openings
        // and silk on the board are where it was.
        let its = match what {
            What::Silk(.., designator) => *designator || own.moved,
            What::Courtyard => true,
            What::Mask | What::Via => false,
        };
        !((its && *owner == d.owner)
            || (own.moved && occ.get(k).and_then(Option::as_deref) == Some(d.occurrence.as_str()))
            || near_rule(&body, b, need.of_what(*what)) == Verdict::No)
    });
    if let Some(k) = met {
        let (owner, what, _) = &avoid[k];
        let code = match what {
            What::Mask => Code::SilkOverPad,
            What::Via => Code::SilkOverVia,
            What::Silk(..) => Code::SilkOverlap,
            What::Courtyard => Code::DesignatorUnderPart,
        };
        return Some((code, owner.clone()));
    }
    let clear_of_own = (own.masks.iter()).all(|m| near_rule(&body, m, need.to_mask) == Verdict::No);
    if !clear_of_own {
        return Some((Code::SilkOverPad, d.owner.clone()));
    }
    if (own.silk.iter()).any(|x| near_rule(&body, x, need.to_silk) != Verdict::No) {
        return Some((Code::SilkOverlap, d.owner.clone()));
    }
    let inside = (body.solids.iter()).all(|x| measure::contains(&w.outline, x.probe()).is_yes())
        && near_rule(&body, &w.edges, need.to_edge) == Verdict::No;
    if inside { None } else { edge() }
}

/// The first other owner whose silk a part drawn at a candidate place
/// (its `pads`) would come within that silk's `silk_to_mask` of, by its
/// mask openings on either side: DRC's `silk_over_pad`, which the guard
/// refuses (ryueda 26.B, #1813). `owner`'s own silk on the board is
/// where the part was, and is skipped.
pub fn pads_in_silk(w: &World, owner: &str, pads: &[super::shapes::PadInfo]) -> Option<String> {
    masks_in_silk(
        w,
        owner,
        (0..2).flat_map(|side| {
            pads.iter()
                .filter_map(move |p| p.mask[side].as_deref().map(|m| (side, m)))
        }),
    )
}

/// [`pads_in_silk`] over mask openings by side (0 top, 1 bottom), in
/// order: the legaliser asks it of a candidate's openings before it
/// draws the candidate (ryueda 26.B).
pub fn masks_in_silk<'a>(
    w: &World,
    owner: &str,
    masks: impl IntoIterator<Item = (usize, &'a ryu_board::shape::Shape)>,
) -> Option<String> {
    let opts = BodyOptions::default();
    // A body lies within `opts.bound()` of its shape, so the shape's box
    // grown by the widest rule and that bound, twice over, holds every
    // box the exact query below can reach: where it holds no other
    // owner's silk, the body needn't be built (most candidates).
    let reach = w.widest_mask + 4 * opts.bound() + 2;
    let theirs = |side: usize, q: &ryu_board::geom::Rect| {
        w.index[side].in_box(0, q).into_iter().any(|k| {
            let (them, what, _) = &w.avoid[side][k];
            matches!(what, What::Silk(..)) && them != owner
        })
    };
    for (side, m) in masks {
        let Some(sb) = m.bounds() else {
            continue;
        };
        if !theirs(side, &grown(&sb, reach)) {
            continue;
        }
        let body = Body::of_shape(m, &opts);
        let Some(bb) = body.bounds() else {
            continue;
        };
        let q = grown(&bb, w.widest_mask + 2 * body.bound + 2 * opts.bound());
        for k in w.index[side].in_box(0, &q) {
            let (them, what, b) = &w.avoid[side][k];
            if let What::Silk(_, to_mask, _) = what
                && them != owner
                && near_rule(&body, b, *to_mask) != Verdict::No
            {
                return Some(them.clone());
            }
        }
    }
    None
}

/// Whether `d`'s designator, where it is drawn, is clear as a site must
/// be (ryueda 26.B, #1813: the legaliser's own designator).
pub fn clear_at(w: &World, rules: &Rules, d: &DesignatorInfo, own: &Own) -> bool {
    stops(w, &Need::of(w, rules, d), d, own, &d.shape).is_none()
}

/// Up to `count` sites for `d`'s designator round `own`, nearest first.
pub fn sites_with(
    w: &World,
    rules: &Rules,
    d: &DesignatorInfo,
    own: &Own,
    count: usize,
) -> Vec<Site> {
    sites_counted(w, rules, d, own, count, None)
}

/// [`sites_with`], counting in `stopped` each place turned down on the
/// way by what stopped it (ryueda 27.D, #1914).
pub fn sites_counted(
    w: &World,
    rules: &Rules,
    d: &DesignatorInfo,
    own: &Own,
    count: usize,
    mut stopped: Option<&mut super::tally::Tally>,
) -> Vec<Site> {
    let place = place_of(d);
    let need = Need::of(w, rules, d);
    let (x0, x1, y0, y1) = (own.x0, own.x1, own.y0, own.y1);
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
                false,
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
                if let Some((code, by)) = stops(w, &need, d, own, &shape) {
                    if let Some(t) = stopped.as_deref_mut() {
                        t.add(code, [by]);
                    }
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

    /// #2753: no site is on the part's own silk, where the board has the
    /// part or drawn as a candidate, whose silk on the board is stale.
    #[test]
    fn a_site_is_clear_of_its_own_parts_silk() {
        let at = |bar_y: i64| {
            let mut s = board(30 * MM, 20 * MM);
            s.courtyard("R1", (10 * MM, 10 * MM), (2 * MM, MM), false)
                .designator("R1", (10 * MM, 10 * MM), "silk.top")
                .silk("b:R1", (10 * MM, bar_y), (4 * MM, 100 * UM), "silk.top");
            s
        };
        let rules = Rules::plain(&preset::JLC_2L);
        let north = |got: &[Site]| got[0].board_at[1] > 10 * MM;
        // The bar well off: north is the first site. On it: another is.
        let off = at(2 * MM);
        let d = off.designators[0].clone();
        assert!(north(&sites(&off, "b", &rules, &d, 1)));
        let on = at(11 * MM);
        let got = sites(&on, "b", &rules, &d, 1);
        assert!(!north(&got), "{got:#?}");
        // A candidate: the silk it is drawn with counts, the board's not.
        let bar = |y: i64| at(y).layers["silk.top"][1].1.as_ref().clone();
        let drawn = |silk: &[ryu_board::shape::Shape]| {
            let own = Own::drawn(&d, &[], on.courtyards.first(), silk).unwrap();
            sites_with(&World::new(&on, "b", &rules), &rules, &d, &own, 1)
        };
        assert!(north(&drawn(&[bar(2 * MM)])));
        assert!(!north(&drawn(&[bar(11 * MM)])));
    }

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
        // ryueda 27.D (#1914): and each of the 208 places tried (13 steps
        // out, two readings, eight ways) says it leaves the board.
        let mut stopped = crate::board::tally::Tally::default();
        let own = own_of(&s, &d).unwrap();
        let w = World::new(&s, "b", &rules);
        assert!(sites_counted(&w, &rules, &d, &own, 3, Some(&mut stopped)).is_empty());
        assert_eq!(
            stopped.json(),
            serde_json::json!([{"code": "silk_off_board", "count": 208, "refs": ["b:edge"]}])
        );
    }
}
