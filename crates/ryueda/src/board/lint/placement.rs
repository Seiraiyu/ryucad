//! Board lint's placement rules (ryueda 16.H).

use super::super::drc::{Ctx, Finding, Scope};
use super::super::load::BoardFiles;
use super::super::occ::Occ;
use super::super::picmd::{Served, return_half, supply_half};
use super::super::shapes::PadInfo;
use super::{read, rows};
use crate::error::Code;
use rayon::prelude::*;
use ryu_board::geom::{Point, Rect};
use ryu_copper::pi::Found;
use ryusch::layout::IdiomKind;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Every placement rule's findings on the check's board.
pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let pads = Pads::of(c);
    let (mut out, (placed, space)) = rayon::join(
        || {
            let mut out = super::timed("pcb.decap_far", || decap_far(c, &pads));
            out.extend(super::timed("pcb.idiom_apart", || idiom_apart(c, &pads)));
            out
        },
        || {
            rayon::join(
                || {
                    let placed = super::timed("pcb.placed", || placed(c));
                    let mut out = super::timed("pcb.alignment", || alignment(c, &placed));
                    out.extend(super::timed("pcb.off_grid", || off_grid(c, &placed)));
                    out.extend(super::timed("pcb.pin1", || pin1(c, &placed, &pads)));
                    out
                },
                || super::space::run(c),
            )
        },
    );
    out.extend(placed);
    out.extend(space);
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
fn placed<'a>(c: &'a Ctx) -> Vec<(rows::Part<'a>, &'a Occ<'a>)> {
    // Both are in occurrences' order: walked beside each other.
    debug_assert!(c.occs.is_sorted_by(|a, b| a.reference <= b.reference));
    let mut placements = c.files.placements.iter().peekable();
    c.occs
        .iter()
        .filter_map(|o| {
            while placements.next_if(|(k, _)| **k < o.reference).is_some() {}
            let (_, l) = placements.peek().filter(|(k, _)| **k == o.reference)?;
            o.footprint.is_some().then_some(())?;
            let pl = l.item.as_ref().ok()?;
            Some((
                rows::Part {
                    label: o.label(),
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
        .map(|(p, _)| *p)
        .filter(|p| rows::passive(p.label))
        .collect();
    let grid = c.rules.placement_grid().value;
    let mut out = Vec::new();
    // Both rules' rows are `pcb_rotation_mixed`'s: the row is one thing.
    let n = super::name(Code::PcbRotationMixed);
    let tolerance = c.lint.param(&n, "row_tolerance_nm").whole().value;
    let gap = c.lint.param(&n, "row_gap_nm").whole().value;
    let all = rows::rows(&parts, tolerance, gap);
    for code in [Code::PcbRotationMixed, Code::PcbOutOfLine] {
        let mut judged = vec![false; parts.len()];
        for row in &all {
            let (turned, off) = if code == Code::PcbRotationMixed {
                (rows::turned(&parts, row), Vec::new())
            } else {
                (Vec::new(), rows::off_line(&parts, row, grid, tolerance))
            };
            let fresh: BTreeSet<usize> = turned
                .iter()
                .map(|x| x.0)
                .chain(off.iter().map(|x| x.0))
                .filter(|&i| !judged[i])
                .collect();
            row.parts.iter().for_each(|&i| judged[i] = true);
            // The row's words are made only for a finding.
            if fresh.is_empty() {
                continue;
            }
            let names: Vec<&str> = row.parts.iter().map(|&i| parts[i].label).collect();
            let listed = if names.len() > 6 {
                format!("{} and {} more", names[..6].join(", "), names.len() - 6)
            } else {
                names.join(", ")
            };
            let refs = |i: usize| vec![format!("{}:{}", c.board, parts[i].label)];
            if code == Code::PcbRotationMixed {
                for (i, r, most) in turned {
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
                for (i, off) in off {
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
    let code = super::name(Code::PcbOffGrid);
    let every = c.lint.param(&code, "imported");
    let mut out = Vec::new();
    for (p, o) in placed {
        let off = rows::off_grid(p.at, grid);
        let me = format!("{}:{}", c.board, p.label);
        if off == 0
            || (c.imported.contains(&o.reference) && every.value(|| c.subjects.part(&me)) == 0)
        {
            continue;
        }
        out.push(super::found(
            c,
            Code::PcbOffGrid,
            vec![me],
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
pub(crate) struct Pads<'a> {
    pads: &'a [PadInfo],
    /// Made when first asked: most writes ask nothing of them.
    by: OnceLock<BTreeMap<&'a str, Vec<&'a PadInfo>>>,
}

impl<'a> Pads<'a> {
    pub(crate) fn of(c: &Ctx<'a>) -> Pads<'a> {
        Pads {
            pads: &c.shapes.pads,
            by: OnceLock::new(),
        }
    }

    /// An occurrence's pads.
    pub(crate) fn of_occ(&self, occ: &str) -> &[&'a PadInfo] {
        self.by
            .get_or_init(|| {
                let mut by: BTreeMap<&str, Vec<&PadInfo>> = BTreeMap::new();
                for p in self.pads.iter().filter(|p| p.hole.is_none()) {
                    by.entry(p.occurrence.as_str()).or_default().push(p);
                }
                by
            })
            .get(occ)
            .map_or(&[], Vec::as_slice)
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

/// Whether copper joins two of the board's items, by their references.
/// Asked before a loop's half is measured: only the widest window could
/// say that nothing joins its ends.
fn joined(c: &Ctx, a: &str, b: &str) -> bool {
    let of = |r: &str| -> BTreeSet<_> {
        c.conn
            .built
            .keys_named(r)
            .flat_map(|k| {
                (0..c.conn.copper.pieces(k)).filter_map(|i| {
                    c.conn
                        .copper
                        .island_of(&ryu_copper::connect::Node::Piece(k.clone(), i))
                })
            })
            .collect()
    };
    let x = of(a);
    !x.is_empty() && !of(b).is_disjoint(&x)
}

/// How far a pad's or a via's place may lie from the mesh's node for it
/// (PI's reach), with a cell to spare.
const OFF_NM: i64 = 600_000;

/// The box `b` grown `by` each way.
fn grown(b: Rect, by: i64) -> Rect {
    Rect {
        min: Point::new(b.min.x - by, b.min.y - by),
        max: Point::new(b.max.x + by, b.max.y + by),
    }
}

/// A half of a loop, nanometres.
#[derive(Clone, Copy)]
enum Half {
    Is(i64),
    /// Longer than this, and how long wasn't measured.
    Over(i64),
}

impl Half {
    /// The length it is, or is over.
    fn nm(self) -> i64 {
        match self {
            Half::Is(d) | Half::Over(d) => d,
        }
    }

    fn says(self) -> String {
        let over = if matches!(self, Half::Over(_)) {
            "over "
        } else {
            ""
        };
        format!("{over}{:.2} mm", self.nm() as f64 / 1e6)
    }
}

/// A half of a loop, nanometres, measured when no longer than `most`: `measure`d in the
/// copper of `net` in windows round `ends`, each wider than the last, until
/// one is wide enough for its answer to be the whole copper's. A way that
/// leaves a window runs at least `turns` times its margin (out, and back to
/// the other end), so an answer no longer than that is the shortest.
/// `least` is a length it can't be shorter than: narrower windows are left
/// out. PI's mesh, cell for cell, so its very lengths. `None` when the
/// copper can't be meshed, or it ends within the widest window: how long
/// the way is isn't known. Copper that goes on says the way is longer only
/// because PI's mesh joins copper wherever it touches (#2915).
fn half(
    c: &Ctx,
    net: &str,
    whole: &super::super::pi::Whole,
    ends: Rect,
    (least, most, turns): (i64, i64, i64),
    measure: impl Fn(&ryu_copper::pi::Paths, Rect, f64) -> Found,
) -> Option<Half> {
    if least > most {
        return Some(Half::Over(most));
    }
    let widest = most / turns + OFF_NM;
    let mut by = 1_500_000.max(least / turns + OFF_NM);
    loop {
        by = by.min(widest);
        let window = grown(ends, by);
        let k = super::super::pi::copper_in(
            c.shapes,
            &c.stackup,
            net,
            c.rules.pi_of(net).temperature_mc,
            super::super::pi::CELL_NM,
            Some((window, whole)),
        );
        let paths = ryu_copper::pi::Paths::new(&k.problem, &k.spans)?;
        let found = measure(&paths, window, (turns * (by - OFF_NM)) as f64);
        if let Some(d) = found.way() {
            return Some(Half::Is(d.round() as i64));
        }
        if by >= widest {
            // Copper that goes on, past the length or out of the window.
            let inside = grown(window, -2 * super::super::pi::CELL_NM);
            let on = match found {
                Found::Ends(r) => r.is_some_and(|r| inside.union(r) != inside),
                _ => true,
            };
            return on.then_some(Half::Over(most));
        }
        by *= 2;
    }
}

/// `pcb_decap_far` (regional): a decoupling capacitor whose loop to the
/// pin it serves, measured as PI measures it, is past `loop_max_nm`. A half
/// longer than `W` (the larger of the lint limit and PI's) is said to be
/// over it and measured no further (#2872): PI says how long. Nothing is
/// found for a supply no copper joins, which DRC says, or a return with no
/// via of its net within `W`, which PI says.
/// A half no longer stays within `W / 2` of its two pads, or `W` of the
/// pad a return starts at, which bounds what can move the verdict: an edit
/// judges again only the loops whose windows its marks meet, each in the
/// least window that settles it ([`half`]).
fn decap_far(c: &Ctx, pads: &Pads) -> Vec<Finding> {
    let code = super::name(Code::PcbDecapFar);
    let me = |s: &Served| format!("{}:{}", c.board, label(c, &s.part));
    let limits = c.lint.param(&code, "loop_max_nm");
    struct Loop<'a> {
        cap: &'a str,
        pin: &'a PadInfo,
        cs: &'a PadInfo,
        cg: &'a PadInfo,
        w: i64,
        /// The longest loop without points, for this capacitor.
        limit: i64,
        refs: Vec<String>,
        reach: i64,
        /// Whether the edit's scope holds it.
        scoped: bool,
    }
    let mut loops: Vec<Loop> = Vec::new();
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
        let own = pads.of_occ(&s.part);
        let (Some(cs), Some(cg)) = (
            own.iter().copied().find(|p| p.net.as_deref() == supply),
            own.iter()
                .copied()
                .find(|p| p.net.is_some() && p.net.as_deref() != supply),
        ) else {
            continue;
        };
        let Some(skey) = supply else { continue };
        let owner = me(s);
        let limit = limits.value(|| c.subjects.part(&owner));
        let w = limit.max(c.rules.pi_of(skey).decoupling_loop_max_nm).max(0);
        let window = grown(Rect::new(pin.at, cs.at), w / 2 + OFF_NM)
            .union(grown(Rect::of_point(cg.at), w + OFF_NM));
        let reach = [window.min, window.max]
            .iter()
            .map(|q| (q.x - pin.at.x).abs().max((q.y - pin.at.y).abs()))
            .max()
            .unwrap_or(0);
        let cap = label(c, &s.part);
        let refs = vec![
            format!("{}:{cap}", c.board),
            cs.reference.clone(),
            cg.reference.clone(),
            pin.reference.clone(),
        ];
        let scoped = c.scope.judges(&refs, pin.at, reach);
        loops.push(Loop {
            cap,
            pin,
            cs,
            cg,
            w,
            limit,
            refs,
            reach,
            scoped,
        });
    }
    let nets: BTreeSet<&str> = loops
        .iter()
        .flat_map(|l| [l.cs.net.as_deref(), l.cg.net.as_deref()])
        .flatten()
        .collect();
    let starts: BTreeMap<&str, Vec<Option<Point>>> = nets
        .into_iter()
        .map(|n| (n, super::super::pi::origins(c.shapes, n)))
        .collect();
    // Only where in a cell a mesh starts places its cells.
    let cell = super::super::pi::CELL_NM;
    let within = |p: &Point| (p.x.rem_euclid(cell), p.y.rem_euclid(cell));
    let origins = c.read.origins.get_or_init(|| {
        starts
            .iter()
            .map(|(n, o)| {
                let o = o.iter().map(|p| p.as_ref().map(within)).collect();
                ((*n).to_owned(), o)
            })
            .collect()
    });
    // What moved from beyond a loop's window (`read`'s inventory).
    let again = c.read.again(Code::PcbDecapFar, |last| {
        let mut out: BTreeSet<String> = read::moved(&last.served, &c.served)
            .into_iter()
            .filter(|s| s.kind == IdiomKind::Decoupling)
            .map(me)
            .collect();
        let joined: Vec<_> = match &c.scope {
            Scope::All => Vec::new(),
            Scope::Dirty(d) => {
                let ids: BTreeSet<&str> = d
                    .refs
                    .iter()
                    .filter_map(|r| r.strip_prefix(c.board)?.strip_prefix(":via/"))
                    .collect();
                c.shapes
                    .vias
                    .iter()
                    .filter(|v| !ids.is_empty() && ids.contains(v.id.as_str()))
                    .collect()
            }
        };
        let moved = |n: &str| last.origins.get(n) != origins.get(n);
        for l in &loops {
            let nets = [l.cs.net.as_deref(), l.cg.net.as_deref()];
            if nets.into_iter().flatten().any(moved)
                || joined
                    .iter()
                    .any(|v| Some(v.net.as_str()) == nets[1] && dist(v.at, l.cg.at) <= l.w + OFF_NM)
            {
                out.insert(format!("{}:{}", c.board, l.cap));
            }
        }
        out
    });
    loops.retain(|l| l.scoped || l.refs.iter().any(|r| again.contains(r)));
    loops.iter().for_each(|_| c.scope.judging());
    let judged: BTreeSet<&str> = loops
        .iter()
        .flat_map(|l| [l.cs.net.as_deref(), l.cg.net.as_deref()])
        .flatten()
        .collect();
    let wholes: BTreeMap<&str, _> = starts
        .into_iter()
        .filter(|(n, _)| judged.contains(n))
        .map(|(n, o)| (n, super::super::pi::whole(c.shapes, n, o)))
        .collect();
    let judge = |l: &Loop| -> Option<Finding> {
        let Loop {
            cap,
            pin,
            cs,
            cg,
            w,
            limit,
            reach,
            ..
        } = *l;
        let (skey, gkey) = (cs.net.as_deref()?, cg.net.as_deref()?);
        if !joined(c, &pin.reference, &cs.reference) {
            return None;
        }
        let a = half(
            c,
            skey,
            &wholes[skey],
            Rect::new(pin.at, cs.at),
            ((dist(pin.at, cs.at) - 2 * OFF_NM).max(0), w, 2),
            |p, _, most| supply_half(p, c.shapes.n(), pin, cs, most),
        )?;
        let mut vias: Vec<(i64, &str)> = c
            .shapes
            .vias
            .iter()
            .filter(|v| v.net == gkey)
            .map(|v| (dist(v.at, cg.at), v.id.as_str()))
            .filter(|v| v.0 <= w + OFF_NM)
            .collect();
        vias.sort_unstable();
        let (nearest, _) = vias
            .into_iter()
            .find(|(_, v)| joined(c, &cg.reference, &format!("{}:via/{v}", c.board)))?;
        let r = half(
            c,
            gkey,
            &wholes[gkey],
            Rect::of_point(cg.at),
            ((nearest - 2 * OFF_NM).max(0), w, 1),
            |p, window, most| return_half(p, c.shapes, cg, Some(window), most),
        )?;
        // Over a half's `W`, no less than `limit`, is over `limit`.
        let over: Vec<&str> = [("supply", a), ("return", r)]
            .into_iter()
            .filter(|(_, h)| matches!(h, Half::Over(_)))
            .map(|(name, _)| name)
            .collect();
        let total = a.nm() + r.nm();
        if over.is_empty() && total <= limit {
            return None;
        }
        let mut details = json!({
            "capacitor": cap,
            "loop_nm": total,
            "supply_nm": a.nm(),
            "return_nm": r.nm(),
            "at": [pin.at.x, pin.at.y],
            "reach_nm": reach,
        });
        if !over.is_empty() {
            details["over"] = json!(over);
        }
        let pin_name = pin.reference.split_once(':').map_or("", |x| x.1).to_owned();
        details["pin"] = json!(pin_name);
        Some(super::found(
            c,
            Code::PcbDecapFar,
            l.refs.clone(),
            format!(
                "decoupling capacitor {cap}'s loop to {pin_name} is {}{:.2} mm (supply {}, return {}), past lint's {:.2} mm",
                if over.is_empty() { "" } else { "over " },
                total as f64 / 1e6,
                a.says(),
                r.says(),
                limit as f64 / 1e6
            ),
            1,
            total,
            limit,
            "nm",
            details,
        ))
    };
    loops.par_iter().filter_map(judge).collect()
}

/// `pcb_idiom_apart` (scoped by the pads it names): a pull, a series
/// termination or a crystal's load capacitor whose nearest pad is past
/// `reach_nm` (`crystal_reach_nm` for a crystal's) from the pad it serves
/// (any of the crystal's).
fn idiom_apart(c: &Ctx, pads: &Pads) -> Vec<Finding> {
    let code = super::name(Code::PcbIdiomApart);
    let reach = c.lint.param(&code, "reach_nm");
    let crystal = c.lint.param(&code, "crystal_reach_nm");
    let kinds = [
        IdiomKind::PullUp,
        IdiomKind::PullDown,
        IdiomKind::SeriesTermination,
        IdiomKind::Crystal,
    ];
    // The parts whose pin served changed with nothing of theirs moved.
    let again = c.read.again(Code::PcbIdiomApart, |last| {
        read::moved(&last.served, &c.served)
            .into_iter()
            .filter(|s| kinds.contains(&s.kind))
            .map(|s| format!("{}:{}", c.board, label(c, &s.part)))
            .collect()
    });
    let mut out = Vec::new();
    for s in pairs(c, &kinds) {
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
        if !c.scope.any(&refs) && !refs.iter().any(|r| again.contains(r)) {
            continue;
        }
        c.scope.judging();
        let limit = if s.kind == IdiomKind::Crystal {
            &crystal
        } else {
            &reach
        }
        .value(|| c.subjects.part(&refs[0]));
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
