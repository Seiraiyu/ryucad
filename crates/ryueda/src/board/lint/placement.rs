//! Board lint's placement rules (ryueda 16.H).

use super::super::drc::{Ctx, Finding};
use super::super::picmd::{Served, decoupling_loop};
use super::super::shapes::PadInfo;
use crate::error::Code;
use ryu_board::geom::{Point, Rect};
use ryusch::layout::IdiomKind;
use serde_json::json;
use std::collections::BTreeMap;

/// Every placement rule's findings on the check's board.
pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let pads = Pads::of(c);
    let mut out = decap_far(c, &pads);
    out.extend(idiom_apart(c, &pads));
    out
}

/// The board's pads by occurrence.
pub(crate) struct Pads<'a>(BTreeMap<&'a str, Vec<&'a PadInfo>>);

impl<'a> Pads<'a> {
    pub(crate) fn of(c: &Ctx<'a>) -> Pads<'a> {
        let mut by: BTreeMap<&str, Vec<&PadInfo>> = BTreeMap::new();
        for p in c.shapes.pads.iter().filter(|p| p.hole.is_none()) {
            by.entry(p.occurrence.as_str()).or_default().push(p);
        }
        Pads(by)
    }

    /// An occurrence's pads.
    pub(crate) fn of_occ(&self, occ: &str) -> &[&'a PadInfo] {
        self.0.get(occ).map_or(&[], Vec::as_slice)
    }

    /// The pads of `occ` named `names`, in their order.
    fn named(&self, occ: &str, names: &[String]) -> Vec<&'a PadInfo> {
        names
            .iter()
            .flat_map(|n| self.of_occ(occ).iter().filter(move |p| &p.pad == n))
            .copied()
            .collect()
    }
}

/// An occurrence's label on the board (its designator, else itself).
fn label<'a>(c: &'a Ctx, occ: &'a str) -> &'a str {
    c.occs
        .binary_search_by(|o| o.reference.as_str().cmp(occ))
        .ok()
        .map_or(occ, |i| c.occs[i].label())
}

fn dist(a: Point, b: Point) -> i64 {
    let (dx, dy) = ((a.x - b.x) as f64, (a.y - b.y) as f64);
    (dx * dx + dy * dy).sqrt().round() as i64
}

/// The served pairs of `kinds`.
fn pairs<'s>(c: &'s Ctx, kinds: &'s [IdiomKind]) -> impl Iterator<Item = &'s Served> {
    c.served.iter().filter(move |s| kinds.contains(&s.kind))
}

/// `pcb_decap_far` (regional): a decoupling capacitor whose loop to the
/// pin it serves, measured as PI measures it, is past `loop_max_nm`. Each
/// loop is measured in a window of the supply's and the return's copper,
/// `W` (the larger of the lint limit and PI's) round the pin and the
/// capacitor: a half no longer than `W` stays inside it, so it is exact
/// there; a half longer (or none) makes the loop past PI's own limit,
/// which PI reports, and lint finds nothing. The window bounds what can
/// move the verdict, so an edit judges again only the loops whose window
/// its marks meet.
fn decap_far(c: &Ctx, pads: &Pads) -> Vec<Finding> {
    let code = super::name(Code::PcbDecapFar);
    let (limit, _) = c.lint.param(&code, "loop_max_nm");
    let mut out = Vec::new();
    for s in pairs(c, &[IdiomKind::Decoupling]) {
        let Some((_, pin_pads)) = &s.pin else {
            continue;
        };
        let Some(pin) = pads
            .named(&s.served, pin_pads)
            .into_iter()
            .find(|p| p.net.is_some())
        else {
            continue;
        };
        let supply = pin.net.as_deref();
        let cap = pads.of_occ(&s.part);
        let (Some(cs), Some(cg)) = (
            cap.iter().find(|p| p.net.as_deref() == supply),
            cap.iter()
                .find(|p| p.net.is_some() && p.net.as_deref() != supply),
        ) else {
            continue;
        };
        let (Some(skey), Some(gkey)) = (supply, cg.net.as_deref()) else {
            continue;
        };
        let pi = c.rules.pi_of(skey);
        let w = limit.max(pi.decoupling_loop_max_nm).max(0);
        let b = Rect::new(pin.at, cs.at).with(cg.at);
        let window = Rect {
            min: Point::new(b.min.x - w, b.min.y - w),
            max: Point::new(b.max.x + w, b.max.y + w),
        };
        let reach = [window.min, window.max]
            .iter()
            .map(|q| (q.x - pin.at.x).abs().max((q.y - pin.at.y).abs()))
            .max()
            .unwrap_or(0);
        let cap_label = label(c, &s.part);
        let refs = vec![
            format!("{}:{cap_label}", c.board),
            cs.reference.clone(),
            cg.reference.clone(),
            pin.reference.clone(),
        ];
        if !c.scope.judges(&refs, pin.at, reach) {
            continue;
        }
        c.scope.judging();
        let paths = |net: &str| {
            let k = super::super::pi::copper_in(
                c.shapes,
                &c.stackup,
                net,
                pi.temperature_mc,
                super::super::pi::CELL_NM,
                Some(window),
            );
            ryu_copper::pi::Paths::new(&k.problem, &k.spans)
        };
        let (gs, gg) = (paths(skey), paths(gkey));
        let within = |x: Option<f64>| x.filter(|d| *d <= w as f64).map(|d| d.round() as i64);
        let (a, r) = decoupling_loop(gs.as_ref(), gg.as_ref(), c.shapes, pin, cs, cg);
        let (Some(a), Some(r)) = (within(a), within(r)) else {
            continue;
        };
        let total = a + r;
        if total <= limit {
            continue;
        }
        let pin_name = pin.reference.split_once(':').map_or("", |x| x.1).to_owned();
        out.push(super::found(
            c,
            Code::PcbDecapFar,
            refs,
            format!(
                "decoupling capacitor {cap_label}'s loop to {pin_name} is {:.2} mm (supply {:.2} mm, return {:.2} mm), past lint's {:.2} mm",
                total as f64 / 1e6,
                a as f64 / 1e6,
                r as f64 / 1e6,
                limit as f64 / 1e6
            ),
            1,
            total,
            limit,
            "nm",
            json!({
                "capacitor": cap_label,
                "pin": pin_name,
                "loop_nm": total,
                "supply_nm": a,
                "return_nm": r,
                "at": [pin.at.x, pin.at.y],
                "reach_nm": reach,
            }),
        ));
    }
    out
}

/// `pcb_idiom_apart` (scoped by the pads it names): a pull, a series
/// termination or a crystal's load capacitor whose nearest pad is past
/// `reach_nm` (`crystal_reach_nm` for a crystal's) from the pad it serves
/// (any of the crystal's).
fn idiom_apart(c: &Ctx, pads: &Pads) -> Vec<Finding> {
    let code = super::name(Code::PcbIdiomApart);
    let (reach, _) = c.lint.param(&code, "reach_nm");
    let (crystal, _) = c.lint.param(&code, "crystal_reach_nm");
    let mut out = Vec::new();
    for s in pairs(
        c,
        &[
            IdiomKind::PullUp,
            IdiomKind::PullDown,
            IdiomKind::SeriesTermination,
            IdiomKind::Crystal,
        ],
    ) {
        let own = pads.of_occ(&s.part);
        let serves: Vec<&PadInfo> = match &s.pin {
            Some((_, names)) => pads.named(&s.served, names),
            None => pads.of_occ(&s.served).to_vec(),
        };
        let Some((d, _, to)) = own
            .iter()
            .flat_map(|a| serves.iter().map(move |b| (dist(a.at, b.at), *a, *b)))
            .min_by(|x, y| {
                x.0.cmp(&y.0)
                    .then_with(|| x.1.reference.cmp(&y.1.reference))
                    .then_with(|| x.2.reference.cmp(&y.2.reference))
            })
        else {
            continue;
        };
        let mut refs = vec![format!("{}:{}", c.board, label(c, &s.part))];
        refs.extend(own.iter().map(|p| p.reference.clone()));
        refs.extend(serves.iter().map(|p| p.reference.clone()));
        if !c.scope.any(&refs) {
            continue;
        }
        c.scope.judging();
        let limit = if s.kind == IdiomKind::Crystal {
            crystal
        } else {
            reach
        };
        if d <= limit {
            continue;
        }
        let part = label(c, &s.part).to_owned();
        let served = to.reference.split_once(':').map_or("", |x| x.1).to_owned();
        out.push(super::found(
            c,
            Code::PcbIdiomApart,
            refs,
            format!(
                "{} {part} stands {:.2} mm from {served}, which it serves, past lint's {:.2} mm",
                s.kind.as_str().replace('_', " "),
                d as f64 / 1e6,
                limit as f64 / 1e6
            ),
            1,
            d,
            limit,
            "nm",
            json!({
                "part": part,
                "kind": s.kind.as_str(),
                "serves": served,
                "distance_nm": d,
            }),
        ));
    }
    out
}
