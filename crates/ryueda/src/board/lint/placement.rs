//! Board lint's placement rules (ryueda 16.H).

use super::super::drc::{Ctx, Finding};
use super::super::load::BoardFiles;
use super::super::occ::Occ;
use super::super::picmd::{Served, decoupling_loop};
use super::super::shapes::PadInfo;
use super::rows;
use crate::error::Code;
use ryu_board::geom::{Point, Rect};
use ryusch::layout::IdiomKind;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Every placement rule's findings on the check's board.
pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let pads = Pads::of(c);
    let mut out = decap_far(c, &pads);
    out.extend(idiom_apart(c, &pads));
    let placed = placed(c);
    out.extend(alignment(c, &placed));
    out.extend(off_grid(c, &placed));
    out.extend(pin1(c, &placed, &pads));
    out.extend(super::space::run(c));
    out
}

/// The parts whose placements an import wrote, by occurrence: the files
/// its record lists, moved since or not.
pub(crate) fn imported(p: &crate::project::Project, b: &BoardFiles) -> BTreeSet<String> {
    let dir = format!("{}/placements/", super::super::file::board_dir(&b.id));
    p.imports
        .values()
        .filter_map(|r| r.item.as_ref().ok())
        .flat_map(|r| {
            r.written
                .range(dir.clone()..)
                .map_while(|(f, _)| f.strip_prefix(dir.as_str()))
        })
        .filter_map(|f| super::super::file::occurrence_of(f.strip_suffix(".json")?))
        .collect()
}

/// Every part placed on the board, with its occurrence and footprint.
fn placed<'a>(c: &'a Ctx) -> Vec<(rows::Part, &'a Occ<'a>)> {
    c.occs
        .iter()
        .filter(|o| o.footprint.is_some())
        .filter_map(|o| {
            let pl = c.files.placements.get(&o.reference)?.item.as_ref().ok()?;
            Some((
                rows::Part {
                    label: o.label().to_owned(),
                    at: pl.at,
                    rotation_mdeg: pl.rotation_mdeg,
                    bottom: !pl.side.is_top(),
                    marked: c.marks.by.contains_key(&o.reference),
                },
                o,
            ))
        })
        .collect()
}

/// `pcb_rotation_mixed` and `pcb_out_of_line` (whole): a passive turned
/// unlike its row, or off the row's median line by more than the placement
/// grid. A part in a row and a column is judged in the longer.
fn alignment(c: &Ctx, placed: &[(rows::Part, &Occ)]) -> Vec<Finding> {
    let parts: Vec<rows::Part> = placed
        .iter()
        .filter(|(p, _)| rows::passive(&p.label))
        .map(|(p, _)| p.clone())
        .collect();
    let grid = c.rules.placement_grid().value;
    let mut out = Vec::new();
    // Both rules' rows are `pcb_rotation_mixed`'s: the row is one thing.
    let n = super::name(Code::PcbRotationMixed);
    let (tolerance, _) = c.lint.param(&n, "row_tolerance_nm");
    let (gap, _) = c.lint.param(&n, "row_gap_nm");
    let all = rows::rows(&parts, tolerance, gap);
    for code in [Code::PcbRotationMixed, Code::PcbOutOfLine] {
        let mut judged = BTreeSet::new();
        for row in &all {
            let fresh: BTreeSet<usize> = row
                .parts
                .iter()
                .copied()
                .filter(|i| judged.insert(*i))
                .collect();
            let names: Vec<&str> = row.parts.iter().map(|&i| parts[i].label.as_str()).collect();
            let listed = if names.len() > 6 {
                format!("{} and {} more", names[..6].join(", "), names.len() - 6)
            } else {
                names.join(", ")
            };
            let refs = |i: usize| vec![format!("{}:{}", c.board, parts[i].label)];
            if code == Code::PcbRotationMixed {
                for (i, r, most) in rows::turned(&parts, row) {
                    if !fresh.contains(&i) {
                        continue;
                    }
                    let label = &parts[i].label;
                    let off = (r - most).rem_euclid(360_000);
                    out.push(super::found(
                        c,
                        code,
                        refs(i),
                        format!(
                            "{label} is turned {}° where most of its row ({listed}) is at {}°",
                            r as f64 / 1e3,
                            most as f64 / 1e3
                        ),
                        1,
                        off.min(360_000 - off),
                        0,
                        "mdeg",
                        json!({"row": names, "rotation_mdeg": r, "most_mdeg": most}),
                    ));
                }
            } else {
                for (i, off) in rows::off_line(&parts, row, grid, tolerance) {
                    if !fresh.contains(&i) {
                        continue;
                    }
                    let label = &parts[i].label;
                    out.push(super::found(
                        c,
                        code,
                        refs(i),
                        format!(
                            "{label} is {:.3} mm off the line of its row ({listed})",
                            off as f64 / 1e6
                        ),
                        1,
                        off,
                        grid,
                        "nm",
                        json!({"row": names, "off_nm": off, "grid_nm": grid}),
                    ));
                }
            }
        }
    }
    out
}

/// `pcb_off_grid` (whole: a remainder a part): a placement off the
/// placement grid; an import's parts, on their source's grid, only when
/// `imported` is 1.
fn off_grid(c: &Ctx, placed: &[(rows::Part, &Occ)]) -> Vec<Finding> {
    let grid = c.rules.placement_grid().value;
    let every = c.lint.param(&super::name(Code::PcbOffGrid), "imported").0 != 0;
    let mut out = Vec::new();
    for (p, o) in placed {
        let off = rows::off_grid(p.at, grid);
        if off == 0 || (!every && c.imported.contains(&o.reference)) {
            continue;
        }
        out.push(super::found(
            c,
            Code::PcbOffGrid,
            vec![format!("{}:{}", c.board, p.label)],
            format!(
                "{} is {:.6} mm off the {} mm placement grid",
                p.label,
                off as f64 / 1e6,
                grid as f64 / 1e6
            ),
            1,
            off,
            0,
            "nm",
            json!({"at": p.at, "grid_nm": grid, "off_nm": off}),
        ));
    }
    out
}

/// `pcb_pin1_inconsistent` (whole): among one footprint's parts on one
/// side, those whose marked pad lies another way from the part than most.
fn pin1(c: &Ctx, placed: &[(rows::Part, &Occ)], pads: &Pads) -> Vec<Finding> {
    use super::super::document::marks::Mark;
    let mut kinds: BTreeMap<(&str, bool), Vec<(&rows::Part, &'static str)>> = BTreeMap::new();
    for (p, o) in placed {
        let Some(Mark::Pin1(n) | Mark::Cathode(n) | Mark::Plus(n)) = c.marks.by.get(&o.reference)
        else {
            continue;
        };
        let (Some(fp), Some(pad)) = (
            o.footprint_ref.as_deref(),
            pads.of_occ(&o.reference)
                .iter()
                .find(|x| x.number.as_ref() == Some(n)),
        ) else {
            continue;
        };
        let q = rows::quadrant(p.at, [pad.at.x, pad.at.y]);
        kinds.entry((fp, p.bottom)).or_default().push((p, q));
    }
    let mut out = Vec::new();
    for ((fp, _), of) in kinds {
        let qs: Vec<&'static str> = of.iter().map(|x| x.1).collect();
        for (i, most) in rows::unlike(&qs) {
            let (p, q) = of[i];
            let words = |q: &str| q.replace('_', " ");
            out.push(super::found(
                c,
                Code::PcbPin1Inconsistent,
                vec![format!("{}:{}", c.board, p.label)],
                format!(
                    "{}'s marked pad is at its {}, where most of the {} {fp} on its side have theirs at the {}",
                    p.label,
                    words(q),
                    of.len(),
                    words(most)
                ),
                1,
                1,
                0,
                "count",
                json!({"footprint": fp, "quadrant": q, "most": most}),
            ));
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::tests::{placed, placed_with};

    fn lint_of(p: &crate::project::Project, id: &crate::id::Id, code: Code) -> Vec<Finding> {
        crate::board::drc::check(p, &p.boards[id])
            .unwrap()
            .lint
            .iter()
            .filter(|f| f.code == code)
            .map(|f| (**f).clone())
            .collect()
    }

    /// A part 50 um off the 0.1 mm grid is found; one an import placed
    /// isn't, until the rule's `imported` is 1.
    #[test]
    fn off_grid_parts_but_not_an_imports() {
        let (_d, p, id) = placed();
        assert!(lint_of(&p, &id, Code::PcbOffGrid).is_empty());
        let (occ, pl) = p.boards[&id].placements.iter().next().unwrap();
        let mut pl = pl.item.clone().unwrap();
        pl.at[0] += 50_000;
        let file = format!(
            "boards/b/placements/{}.json",
            super::super::super::file::placement_name(occ)
        );
        let text = crate::doc::to_string(&pl, crate::board::PLACEMENT_KIND, 1);
        let (_d, mut p, id) = placed_with(&[(file.clone(), text.clone())]);
        let f = lint_of(&p, &id, Code::PcbOffGrid);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["off_nm"], 50_000);
        let record: crate::import::record::Record = serde_json::from_value(json!({
            "source": "kicad", "files": {}, "options": {"layout": "keep"}, "ryueda": "0", "written": {&file: ""},
        }))
        .unwrap();
        let item = crate::library::Loaded {
            item: Ok(record),
            faults: vec![],
        };
        p.imports
            .insert(crate::id::Id::parse("x", "import").unwrap(), item.clone());
        assert!(lint_of(&p, &id, Code::PcbOffGrid).is_empty());
        let prefs = super::super::Prefs {
            params: [("pcb_off_grid".into(), [("imported".into(), 1)].into())].into(),
            ..Default::default()
        };
        let lint = crate::doc::to_string(&prefs, super::super::KIND, super::super::FORMAT);
        let (_d, mut p, id) = placed_with(&[(file, text), ("boards/b/lint.json".into(), lint)]);
        p.imports
            .insert(crate::id::Id::parse("x", "import").unwrap(), item);
        assert_eq!(lint_of(&p, &id, Code::PcbOffGrid).len(), 1);
    }
}
