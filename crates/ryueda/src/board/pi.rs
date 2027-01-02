//! Power integrity on a board (design 1144, ryueda 12.E): each rail's DC
//! voltages solved over its copper (`ryu_copper::pi`), its items'
//! currents against their capacity, and decoupling loops.
//!
//! - **A rail** is solved when it has a voltage (the rail's intent), a
//!   source on it (`pi.sources`), loads on it (`pi.loads`, else its
//!   power-input pins) and their currents (a load's own `=CURRENT`, else
//!   the rail's `current` intent shared equally, said so); otherwise it
//!   is `pi_no_data` naming what it lacks.
//! - **Its copper**: each layer's pads and pour regions on the net as a
//!   sheet, its tracks as strips (an arc by its chord), its vias as
//!   barrels of [`PLATING_NM`] plating between the layers' centres. The
//!   conductance comes from each layer's copper thickness and copper's
//!   resistivity, [`RHO_20`] Ω·m at 20 °C with [`ALPHA`] per °C, at
//!   `pi.temperature`.
//! - **The mesh's honesty**: solved at [`CELL_NM`], then at half the cell
//!   and half again while a load moves more than [`REFINE_MV`]; the last
//!   change is `refinement_mv`. A rail still moving at [`MIN_CELL_NM`], or
//!   past the node cap, is `pi_unconverged`, never a number.
//! - **Capacity**: IPC-2221's published form, `I = k·ΔT^0.44·A^0.725`
//!   (A in square mils; k 0.048 on an outer layer, 0.024 within), for a
//!   track's cross-section `w·t` and a via's barrel annulus (as within).
//! - **Decoupling**: a capacitor between a supply rail (a voltage above 0)
//!   and a ground rail (0 V, or a rail named GND, AGND, DGND or PGND)
//!   serves the nearest power-input pin on its supply rail; its loop is
//!   the way through the supply's copper from that pin's pad to the
//!   capacitor's, plus the way through the ground's copper from its other
//!   pad to the nearest ground via (`ryu_copper::pi::distance`).

use super::drc::{Finding, finding};
use super::shapes::{BoardShapes, PadInfo};
use super::stackup::{StackLayer, Stackup};
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Edge, Point};
use ryu_copper::layout::HoleShape;
use ryu_copper::pi::{Barrel, PiError, Problem, Sheet, Solution, Strip, Tap};
use ryu_doc::units::Dim;
use serde_json::{Value, json};

/// Copper's resistivity at 20 °C (annealed, IACS 100 %), Ω·m.
pub const RHO_20: f64 = 1.724e-8;
/// Its temperature coefficient, per °C.
pub const ALPHA: f64 = 0.00393;
/// A via barrel's plating, nanometres (IPC-6012 class 2's mean, 25 µm).
pub const PLATING_NM: i64 = 25_000;
/// The first mesh's cell.
pub const CELL_NM: i64 = 100_000;
/// The finest cell a refinement goes to.
pub const MIN_CELL_NM: i64 = 25_000;
/// How far halving the cell may move a load, millivolts.
pub const REFINE_MV: f64 = 1.0;
/// The most nodes a rail's mesh may have.
pub const MAX_NODES: usize = 4_000_000;

/// A load as resolved: its pad, where it is, and what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub pad: String,
    pub tap: Tap,
    pub amps: f64,
    pub shared: bool,
}

/// What a rail's solve gives.
#[derive(Clone, Debug, PartialEq)]
pub struct RailRun {
    /// The net's key on the board (`rail:v3v3`) and its name (`+3V3`).
    pub net: String,
    pub name: String,
    pub volts: f64,
    pub sources: Vec<String>,
    pub loads: Vec<Load>,
    pub solution: Solution,
    pub cell_nm: i64,
    pub refinement_mv: f64,
    /// Each strip's track and each barrel's via, in the solution's order.
    pub tracks: Vec<(String, usize, i64)>,
    pub vias: Vec<(String, i64, i64)>,
}

/// What a rail that isn't solved for want of data (`reason`, as
/// `pi_no_data` gives it) needs, as the command that supplies it (ryueda
/// 22.F): its voltage on the rail, its source pads and its loads in the
/// board's rules.
pub fn setup_hint(reason: &str, board: &str, rail: &str) -> String {
    match reason {
        "no_voltage" => {
            format!("give the rail its voltage: `ryueda rail edit {rail} --voltage \"3.3 V\"`")
        }
        "no_source" => format!(
            "name the pads that feed the rail (a regulator's output, a connector's supply pin): `ryueda board rules set {board} pi.sources=<REF/PAD>,…`"
        ),
        "no_load" => format!(
            "name the pads that draw from the rail: `ryueda board rules set {board} pi.loads=<REF/PAD=CURRENT>,…`, or give its parts a pi.current parameter"
        ),
        "no_current" => format!(
            "give the rail its current (`ryueda rail edit {rail} --current \"500 mA\"`), or each load its own: `ryueda board rules set {board} pi.loads=<REF/PAD=CURRENT>,…`"
        ),
        _ => format!("see `ryueda board pi run {board} --rail {rail}`"),
    }
}

/// Why a rail wasn't solved.
#[derive(Clone, Debug, PartialEq)]
pub enum NotRun {
    NoData(&'static str),
    Unconverged {
        reason: &'static str,
        refinement_mv: Option<f64>,
        iterations: Option<usize>,
    },
}

/// A pad's tap: its anchor on the first layer it is on.
pub fn tap(p: &PadInfo, n: usize) -> Tap {
    let layer = (0..n).find(|l| p.on(*l, n)).unwrap_or(0);
    Tap { at: p.at, layer }
}

/// Each copper layer's thickness, nm, top to bottom.
pub(crate) fn thicknesses(st: &Stackup) -> Vec<i64> {
    st.layers
        .iter()
        .filter_map(|l| match l {
            StackLayer::Copper { thickness_nm, .. } => Some(*thickness_nm),
            _ => None,
        })
        .collect()
}

fn depths(st: &Stackup) -> Vec<f64> {
    let (mut c, mut d) = (Vec::new(), Vec::new());
    for l in &st.layers {
        match l {
            StackLayer::Copper { thickness_nm, .. } => c.push(*thickness_nm),
            StackLayer::Dielectric { thickness_nm, .. } => d.push(*thickness_nm),
        }
    }
    ryu_route::length::depths(&c, &d)
}

/// Copper's resistivity at `t_mc` millidegrees.
pub fn rho(t_mc: i64) -> f64 {
    RHO_20 * (1.0 + ALPHA * (t_mc as f64 / 1000.0 - 20.0))
}

/// A net's copper as a problem with no taps yet: each strip's track (its
/// ID, layer and width), each barrel's via (its ID, drill and diameter)
/// and each barrel's spans' lengths (nm).
pub struct Copper {
    /// Its barrels are `vias`', then the plated pads' and board holes'.
    pub problem: Problem,
    pub tracks: Vec<(String, usize, i64)>,
    pub vias: Vec<(String, i64, i64)>,
    pub spans: Vec<Vec<f64>>,
}

/// `net`'s copper at `cell`.
pub fn copper(s: &BoardShapes, st: &Stackup, net: &str, t_mc: i64, cell: i64) -> Copper {
    copper_in(s, st, net, t_mc, cell, None)
}

/// [`copper`] within `window` when one is given (ryueda 16.H's lint): the
/// pads, tracks and vias whose boxes meet it, and the pours cut to it. A
/// subset of the net's copper holding all of it in the window, so a way
/// through it no longer than the window's margin around its ends is the
/// shortest way through the whole net's.
pub(crate) fn copper_in(
    s: &BoardShapes,
    st: &Stackup,
    net: &str,
    t_mc: i64,
    cell: i64,
    part: Option<(ryu_board::geom::Rect, &Whole)>,
) -> Copper {
    let window = part.map(|p| p.0);
    let meets = |b: Option<ryu_board::geom::Rect>| match (window, b) {
        (Some(w), Some(b)) => {
            b.min.x <= w.max.x && w.min.x <= b.max.x && b.min.y <= w.max.y && w.min.y <= b.max.y
        }
        (Some(_), None) => false,
        (None, _) => true,
    };
    let n = s.n();
    let r = rho(t_mc);
    let th = thicknesses(st);
    let z = depths(st);
    let g_of = |l: usize| th.get(l).copied().unwrap_or(35_000) as f64 * 1e-9 / r;
    let opts = ryu_copper::fill::opts();
    let mut sheets = Vec::new();
    for l in 0..n {
        let mut parts = Vec::new();
        for p in s
            .pads
            .iter()
            .filter(|p| p.net.as_deref() == Some(net) && p.on(l, n) && meets(p.copper.bounds()))
        {
            parts.extend(ryu_copper::poly::flatten_shape(&p.copper, &opts));
        }
        // A window's from the fill's own rings: flattening or copying every
        // region to cut most of it off is the most of the work.
        if let Some((w, whole)) = part {
            for (_, bound, rings) in whole.pieces.iter().filter(|x| x.0 == l) {
                let near = ryu_copper::poly::Rings {
                    rings: rings
                        .iter()
                        .filter(|(b, _)| meets(Some(*b)))
                        .map(|(_, r)| r.to_vec())
                        .collect(),
                    bound: *bound,
                };
                let cut = ryu_copper::poly::clip(&near, w);
                if !cut.rings.is_empty() {
                    parts.push((ryu_board::model::Polarity::Positive, cut));
                }
            }
        }
        let regions = s
            .pours
            .iter()
            .filter(|x| part.is_none() && x.net == net && x.layer == l);
        for pour in regions {
            for region in &pour.regions {
                parts.extend(ryu_copper::poly::flatten_shape(region, &opts));
            }
        }
        if parts.is_empty() {
            continue;
        }
        sheets.push(Sheet {
            layer: l,
            copper: match part {
                // Rings laid over one another wind round the same cells as
                // their union, which a mesh asks no more of.
                Some(_)
                    if parts
                        .iter()
                        .all(|(p, _)| *p == ryu_board::model::Polarity::Positive) =>
                {
                    ryu_copper::poly::Polygons {
                        bound: parts.iter().map(|x| x.1.bound).max().unwrap_or(0),
                        polygons: parts
                            .into_iter()
                            .flat_map(|(_, r)| r.rings)
                            .map(|outer| ryu_copper::poly::Polygon {
                                outer,
                                holes: Vec::new(),
                            })
                            .collect(),
                    }
                }
                _ => ryu_copper::poly::merge_layer(&parts, &[]),
            },
            g_square: g_of(l),
            origin: part.and_then(|(_, w)| w.origins.get(l).copied().flatten()),
        });
    }
    let mut strips = Vec::new();
    let mut tracks = Vec::new();
    for t in s.tracks.iter().filter(|t| t.net == net) {
        let l = t.layer.index(n).unwrap_or(0);
        let edges = super::pairs::edges(t);
        if window.is_some() {
            let half = t.width_nm / 2 + 1;
            let b = edges
                .iter()
                .map(ryu_board::geom::Rect::of_edge)
                .reduce(ryu_board::geom::Rect::union)
                .map(|r| ryu_board::geom::Rect {
                    min: Point::new(r.min.x - half, r.min.y - half),
                    max: Point::new(r.max.x + half, r.max.y + half),
                });
            if !meets(b) {
                continue;
            }
        }
        let mut path: Vec<Point> = edges.first().map(Edge::start).into_iter().collect();
        path.extend(edges.iter().map(Edge::end));
        tracks.push((t.id.to_string(), l, t.width_nm));
        strips.push(Strip {
            layer: l,
            path,
            width_nm: t.width_nm,
            g_square: g_of(l),
        });
    }
    let mut barrels = Vec::new();
    let mut vias = Vec::new();
    let mut spans = Vec::new();
    // A barrel drilled `drill` at `at`, through layers `from..=to`.
    let mut barrel = |at: Point, drill: i64, land_nm: i64, (from, to): (usize, usize)| {
        let layers: Vec<usize> = (from..=to).collect();
        let annulus = std::f64::consts::PI * (drill + PLATING_NM) as f64 * PLATING_NM as f64;
        let lens: Vec<f64> = layers
            .windows(2)
            .map(|w| (z[w[1]] - z[w[0]]).abs())
            .collect();
        let g = lens
            .iter()
            .map(|dz| annulus * 1e-9 / (r * dz.max(1.0)))
            .collect();
        spans.push(lens);
        barrels.push(Barrel {
            at,
            land_nm,
            layers,
            g,
        });
    };
    for v in s.vias.iter().filter(|v| {
        v.net == net
            && meets(Some(ryu_board::geom::Rect {
                min: Point::new(v.at.x - v.diameter_nm / 2, v.at.y - v.diameter_nm / 2),
                max: Point::new(v.at.x + v.diameter_nm / 2, v.at.y + v.diameter_nm / 2),
            }))
    }) {
        vias.push((v.id.to_string(), v.drill_nm, v.diameter_nm));
        barrel(v.at, v.drill_nm, v.diameter_nm, (v.from, v.to));
    }
    // A plated pad's or board hole's drill joins its layers as a via's does
    // (#2915): after the vias, which alone are reported.
    let pads: std::collections::BTreeSet<&str> = s
        .pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net) && meets(p.copper.bounds()))
        .map(|p| p.reference.as_str())
        .collect();
    for h in s.holes.iter().filter(|h| {
        h.plated
            && !matches!(h.of, super::shapes::HoleOf::Via(_))
            && pads.contains(h.owner.as_str())
    }) {
        let (at, d) = match h.shape {
            HoleShape::Round { at, d } => (at, d),
            HoleShape::Slot { a, b, d } => {
                (Point::new(a.x + (b.x - a.x) / 2, a.y + (b.y - a.y) / 2), d)
            }
        };
        barrel(at, d, d + 2 * PLATING_NM, h.span);
    }
    let p = Problem {
        sheets,
        strips,
        barrels,
        sources: Vec::new(),
        loads: Vec::new(),
        cell_nm: cell,
        reach_nm: 500_000,
        max_nodes: MAX_NODES,
    };
    Copper {
        problem: p,
        tracks,
        vias,
        spans,
    }
}

/// A polygon of a pour: its layer, its bound, and its rings with their
/// boxes.
type Piece<'a> = (usize, i64, Vec<(ryu_board::geom::Rect, &'a [Point])>);

/// What a window of a net's copper ([`copper_in`]) takes from the whole:
/// where each layer's mesh of it starts, so a window's has the same cells,
/// and its pours' rings.
pub(crate) struct Whole<'a> {
    origins: Vec<Option<Point>>,
    pieces: Vec<Piece<'a>>,
}

/// [`Whole`] of `net`, whose [`origins`] are given.
pub(crate) fn whole<'a>(s: &'a BoardShapes, net: &str, origins: Vec<Option<Point>>) -> Whole<'a> {
    let boxed = |r: &'a Vec<Point>| {
        let b = r
            .iter()
            .map(|p| ryu_board::geom::Rect::of_point(*p))
            .reduce(ryu_board::geom::Rect::union)?;
        Some((b, r.as_slice()))
    };
    Whole {
        origins,
        pieces: s
            .pours
            .iter()
            .filter(|p| p.net == net)
            .flat_map(|p| {
                let bound = p.polygons.bound;
                p.polygons
                    .polygons
                    .iter()
                    .map(move |q| (p.layer, bound, q.rings().filter_map(boxed).collect()))
            })
            .collect(),
    }
}

/// Where the mesh of all `net`'s copper starts on each layer: the least
/// corner of its pours and pads there.
pub(crate) fn origins(s: &BoardShapes, net: &str) -> Vec<Option<Point>> {
    use ryu_board::geom::Rect;
    let n = s.n();
    let opts = ryu_copper::fill::opts();
    let mut of: Vec<Option<Rect>> = vec![None; n];
    let grow = |b: &mut Option<Rect>, r: Option<Rect>| {
        *b = match (*b, r) {
            (Some(x), Some(y)) => Some(x.union(y)),
            (x, y) => x.or(y),
        };
    };
    for p in s.pours.iter().filter(|p| p.net == net && p.layer < n) {
        grow(&mut of[p.layer], p.polygons.bounds());
    }
    for p in s.pads.iter().filter(|p| p.net.as_deref() == Some(net)) {
        let Some(b) = p.copper.bounds() else { continue };
        let mut flat = None;
        for (_, whole) in of.iter_mut().enumerate().filter(|(l, _)| p.on(*l, n)) {
            // Only a pad past the least corner moves it.
            if whole.is_some_and(|w| b.min.x >= w.min.x && b.min.y >= w.min.y) {
                continue;
            }
            let r = *flat.get_or_insert_with(|| {
                ryu_copper::poly::flatten_shape(&p.copper, &opts)
                    .iter()
                    .flat_map(|(_, r)| &r.rings)
                    .flatten()
                    .map(|q| Rect::of_point(*q))
                    .reduce(Rect::union)
            });
            grow(whole, r);
        }
    }
    of.into_iter().map(|b| b.map(|b| b.min)).collect()
}

/// The rail `net`'s voltage, sources and loads, or what it lacks.
pub struct Rail {
    pub net: String,
    pub name: String,
    pub volts: f64,
    pub sources: Vec<(String, Tap)>,
    pub loads: Vec<Load>,
}

/// The mesh's limits: the first cell, the finest a refinement goes to,
/// how far halving the cell may move a load, and the node cap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mesh {
    pub cell_nm: i64,
    pub min_cell_nm: i64,
    pub refine_mv: f64,
    pub max_nodes: usize,
}

/// The limits every run takes.
pub const MESH: Mesh = Mesh {
    cell_nm: CELL_NM,
    min_cell_nm: MIN_CELL_NM,
    refine_mv: REFINE_MV,
    max_nodes: MAX_NODES,
};

/// A problem solved at `mesh.cell_nm`, then at half the cell while a load
/// moves more than `mesh.refine_mv`: the last solution, its cell and the
/// last change (mV). `at(cell)` gives the problem at a cell, taps and all;
/// the node cap is `mesh.max_nodes`. Still moving at `mesh.min_cell_nm`
/// is `Unconverged` (`refinement`); past the cap, `cells`.
pub fn refine(
    mesh: Mesh,
    mut at: impl FnMut(i64) -> Problem,
) -> Result<(Solution, i64, f64), NotRun> {
    let mut cell = mesh.cell_nm;
    let mut last: Option<(Solution, f64)> = None;
    loop {
        let mut p = at(cell);
        p.max_nodes = mesh.max_nodes;
        let solution = match &last {
            Some((l, _)) => ryu_copper::pi::solve_from(&p, &l.maps),
            None => ryu_copper::pi::solve(&p),
        };
        let solution = match solution {
            Ok(x) => x,
            Err(PiError::CapExceeded { .. }) => {
                return Err(NotRun::Unconverged {
                    reason: "cells",
                    refinement_mv: last.map(|l| l.1).filter(|x| x.is_finite()),
                    iterations: None,
                });
            }
            Err(PiError::Unconverged { iterations, .. }) => {
                return Err(NotRun::Unconverged {
                    reason: "iterations",
                    refinement_mv: None,
                    iterations: Some(iterations),
                });
            }
            Err(PiError::SourceOff { .. }) | Err(PiError::NoSource) => {
                return Err(NotRun::NoData("no_source"));
            }
        };
        let moved = last.as_ref().map(|(l, _)| {
            l.loads
                .iter()
                .zip(&solution.loads)
                .map(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() * 1000.0,
                    _ => 0.0,
                })
                .fold(0.0, f64::max)
        });
        match moved {
            Some(m) if m <= mesh.refine_mv => return Ok((solution, cell, m)),
            _ if cell / 2 < mesh.min_cell_nm => {
                return Err(NotRun::Unconverged {
                    reason: "refinement",
                    refinement_mv: moved,
                    iterations: None,
                });
            }
            _ => {
                cell /= 2;
                last = Some((solution, moved.unwrap_or(f64::INFINITY)));
            }
        }
    }
}

/// Solves a rail by [`refine`] at [`MESH`].
pub fn run(s: &BoardShapes, st: &Stackup, rail: &Rail, t_mc: i64) -> Result<RailRun, NotRun> {
    let (mut tracks, mut vias) = (Vec::new(), Vec::new());
    let (solution, cell, refinement_mv) = refine(MESH, |cell| {
        let c = copper(s, st, &rail.net, t_mc, cell);
        (tracks, vias) = (c.tracks, c.vias);
        let mut p = c.problem;
        p.sources = rail.sources.iter().map(|(_, t)| (*t, rail.volts)).collect();
        p.loads = rail.loads.iter().map(|l| (l.tap, l.amps)).collect();
        p
    })?;
    Ok(RailRun {
        net: rail.net.clone(),
        name: rail.name.clone(),
        volts: rail.volts,
        sources: rail.sources.iter().map(|x| x.0.clone()).collect(),
        loads: rail.loads.clone(),
        solution,
        cell_nm: cell,
        refinement_mv,
        tracks,
        vias,
    })
}

/// A rail's `pi_unconverged` finding, from why [`refine`] gave up.
pub fn unconverged(board: &str, net: &str, rail: &str, why: &NotRun) -> Option<Finding> {
    let NotRun::Unconverged {
        reason,
        refinement_mv,
        iterations,
    } = why
    else {
        return None;
    };
    Some(finding(
        Code::PiUnconverged,
        Severity::Error,
        board,
        vec![format!("{board}:net:{net}")],
        format!("rail {rail}'s solve didn't settle ({reason}), so it gives no drop"),
        json!({"rail": rail, "reason": reason,
               "refinement_mv": refinement_mv.filter(|x| x.is_finite()).map(round6),
               "iterations": iterations}),
    ))
}

/// A decoupling capacitor's `pi_decoupling_far` finding: its loop
/// (`supply_nm` + `return_nm`) past `limit_nm`, or no way through the
/// copper for either half (`no_supply`, else `no_return`).
pub fn decoupling_far(
    board: &str,
    capacitor: &str,
    pin: &str,
    rail: &str,
    limit_nm: i64,
    supply_nm: Option<f64>,
    return_nm: Option<f64>,
) -> Option<Finding> {
    let refs = vec![format!("{board}:{capacitor}"), format!("{board}:{pin}")];
    match (supply_nm, return_nm) {
        (Some(a), Some(b)) => {
            let total = (a + b).round() as i64;
            (total > limit_nm).then(|| {
                finding(
                    Code::PiDecouplingFar,
                    Severity::Warning,
                    board,
                    refs,
                    format!(
                        "{capacitor}'s loop to {pin} on {rail} is {} mm, past the {} mm allowed",
                        total as f64 / 1e6,
                        limit_nm as f64 / 1e6
                    ),
                    json!({"capacitor": capacitor, "pin": pin, "rail": rail, "loop_nm": total,
                           "limit_nm": limit_nm, "supply_nm": a.round() as i64,
                           "return_nm": b.round() as i64}),
                )
            })
        }
        _ => Some(finding(
            Code::PiDecouplingFar,
            Severity::Warning,
            board,
            refs,
            format!(
                "{capacitor} has no way through the copper to {pin} on {rail} and back to a via on its other net"
            ),
            json!({"capacitor": capacitor, "pin": pin, "rail": rail, "limit_nm": limit_nm,
                   "reason": if supply_nm.is_none() { "no_supply" } else { "no_return" }}),
        )),
    }
}

/// IPC-2221's capacity, A, of a cross-section of `area_mil2` at a rise of
/// `rise_c` °C, on an outer layer or within.
pub fn capacity(area_mil2: f64, rise_c: f64, outer: bool) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    k * ryu_math::pow(rise_c, 0.44) * ryu_math::pow(area_mil2, 0.725)
}

const MIL_NM: f64 = 25_400.0;

fn round6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

/// A run's findings: each load past the drop, each item past its capacity.
pub fn judge(
    board: &str,
    run: &RailRun,
    st: &Stackup,
    n: usize,
    drop_ppm: i64,
    rise_mc: i64,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let rail = &run.name;
    let key = &run.net;
    let limit = run.volts * drop_ppm as f64 / 1e6;
    for (l, v) in run.loads.iter().zip(&run.solution.loads) {
        let refs = vec![format!("{board}:net:{key}"), format!("{board}:{}", l.pad)];
        match v {
            None => out.push(finding(
                Code::PiIrDrop,
                Severity::Error,
                board,
                refs,
                format!(
                    "rail {rail}'s load {} isn't reached from its sources",
                    l.pad
                ),
                json!({"rail": rail, "pad": l.pad, "amps": l.amps, "shared": l.shared,
                       "limit_mv": round6(limit * 1000.0), "reason": "not_reached"}),
            )),
            Some(v) if run.volts - v > limit => {
                let drop = round6((run.volts - v) * 1000.0);
                out.push(finding(
                    Code::PiIrDrop,
                    Severity::Error,
                    board,
                    refs,
                    format!(
                        "rail {rail}'s load {} sees {} V, {drop} mV under its {} V, past the {} mV allowed",
                        l.pad,
                        round6(*v),
                        run.volts,
                        round6(limit * 1000.0)
                    ),
                    json!({"rail": rail, "pad": l.pad, "volts": round6(*v), "drop_mv": drop,
                           "limit_mv": round6(limit * 1000.0), "amps": l.amps, "shared": l.shared}),
                ));
            }
            _ => {}
        }
    }
    let rise = rise_mc as f64 / 1000.0;
    let th = thicknesses(st);
    for ((id, l, w), amps) in run.tracks.iter().zip(&run.solution.strips) {
        let t = th.get(*l).copied().unwrap_or(35_000) as f64;
        let area = (*w as f64 / MIL_NM) * (t / MIL_NM);
        let cap = capacity(area, rise, *l == 0 || *l + 1 == n);
        if *amps > cap {
            out.push(finding(
                Code::PiCurrentDensity,
                Severity::Warning,
                board,
                vec![format!("{board}:track/{id}")],
                format!(
                    "track {id} of rail {rail} carries {} A, past its {} A for a {rise} °C rise",
                    round6(*amps),
                    round6(cap)
                ),
                json!({"rail": rail, "item": format!("track/{id}"), "amps": round6(*amps),
                       "capacity_amps": round6(cap), "rise_c": rise, "area_mil2": round6(area)}),
            ));
        }
    }
    for ((id, drill, _), amps) in run.vias.iter().zip(&run.solution.barrels) {
        let r0 = *drill as f64 / 2.0 / MIL_NM;
        let r1 = (*drill + 2 * PLATING_NM) as f64 / 2.0 / MIL_NM;
        let area = std::f64::consts::PI * (r1 * r1 - r0 * r0);
        let cap = capacity(area, rise, false);
        if *amps > cap {
            out.push(finding(
                Code::PiCurrentDensity,
                Severity::Warning,
                board,
                vec![format!("{board}:via/{id}")],
                format!(
                    "via {id} of rail {rail} carries {} A, past its {} A for a {rise} °C rise",
                    round6(*amps),
                    round6(cap)
                ),
                json!({"rail": rail, "item": format!("via/{id}"), "amps": round6(*amps),
                       "capacity_amps": round6(cap), "rise_c": rise, "area_mil2": round6(area)}),
            ));
        }
    }
    out
}

/// A run's answer: each load's voltage and drop, the items carrying most,
/// the mesh.
pub fn answer(run: &RailRun) -> Value {
    let mut items: Vec<(String, f64)> = run
        .tracks
        .iter()
        .zip(&run.solution.strips)
        .map(|(t, a)| (format!("track/{}", t.0), *a))
        .chain(
            run.vias
                .iter()
                .zip(&run.solution.barrels)
                .map(|(v, a)| (format!("via/{}", v.0), *a)),
        )
        .collect();
    items.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    items.truncate(16);
    json!({
        "rail": run.name,
        "net": run.net,
        "volts": run.volts,
        "sources": run.sources,
        "loads": run.loads.iter().zip(&run.solution.loads).map(|(l, v)| json!({
            "pad": l.pad, "amps": l.amps, "shared": l.shared,
            "volts": v.map(round6),
            "drop_mv": v.map(|v| round6((run.volts - v) * 1000.0)),
        })).collect::<Vec<_>>(),
        "items": items.iter().map(|(i, a)| json!({"item": i, "amps": round6(*a)})).collect::<Vec<_>>(),
        "mesh": {"cell_nm": run.cell_nm, "nodes": run.solution.nodes,
                 "iterations": run.solution.iterations,
                 "refinement_mv": round6(run.refinement_mv)},
    })
}

/// A rail's drop map on each layer as SVG: each cell's drop from the
/// rail's voltage, shaded from none (white) to the worst (red), at most
/// 400 cells a side (the largest drop of each block of cells).
pub fn map_svg(run: &RailRun) -> Vec<(usize, String)> {
    let worst = run
        .solution
        .maps
        .iter()
        .flat_map(|m| m.volts.iter().flatten())
        .map(|v| run.volts - v)
        .fold(0.0, f64::max)
        .max(1e-12);
    run.solution
        .maps
        .iter()
        .map(|m| {
            let k = m.nx.max(m.ny).div_ceil(400).max(1);
            let (w, h) = (m.nx.div_ceil(k), m.ny.div_ceil(k));
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" shape-rendering=\"crispEdges\">\n"
            );
            for by in 0..h {
                for bx in 0..w {
                    let mut d: Option<f64> = None;
                    for j in by * k..((by + 1) * k).min(m.ny) {
                        for i in bx * k..((bx + 1) * k).min(m.nx) {
                            if let Some(v) = m.volts[j * m.nx + i] {
                                d = Some(d.map_or(run.volts - v, |x: f64| x.max(run.volts - v)));
                            }
                        }
                    }
                    if let Some(d) = d {
                        let f = (d / worst).clamp(0.0, 1.0);
                        let g = (255.0 * (1.0 - f)).round() as u8;
                        // y grows up on the board, down in SVG.
                        svg.push_str(&format!(
                            "<rect x=\"{bx}\" y=\"{}\" width=\"1\" height=\"1\" fill=\"#ff{g:02x}{g:02x}\"/>\n",
                            h - 1 - by
                        ));
                    }
                }
            }
            svg.push_str("</svg>\n");
            (m.layer, svg)
        })
        .collect()
}

/// A rail's voltage from its intent.
pub fn rail_volts(text: Option<&str>) -> Option<f64> {
    let t = text?;
    crate::si::channel::quantity(t, Dim::VOLTAGE)
}

/// Whether a rail is ground: 0 V, or named GND, AGND, DGND or PGND.
pub fn is_ground(name: &str, volts: Option<f64>) -> bool {
    volts == Some(0.0)
        || ["GND", "AGND", "DGND", "PGND"].contains(&name.to_ascii_uppercase().as_str())
}

#[cfg(test)]
mod setup_tests {
    use super::setup_hint;

    #[test]
    fn a_rail_with_no_data_says_how_to_set_it_up() {
        for (reason, command) in [
            ("no_voltage", "ryueda rail edit +3V3 --voltage"),
            ("no_source", "ryueda board rules set main pi.sources="),
            ("no_load", "ryueda board rules set main pi.loads="),
            ("no_current", "ryueda rail edit +3V3 --current"),
        ] {
            let h = setup_hint(reason, "main", "+3V3");
            assert!(h.contains(command), "{reason}: {h}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copper_resistivity_and_capacity_take_their_published_forms() {
        assert_eq!(rho(20_000), RHO_20);
        assert!((rho(70_000) / RHO_20 - (1.0 + 0.00393 * 50.0)).abs() < 1e-12);
        // IPC-2221: a 10 mil, 1 oz (1.378 mil) outer track at a 10 °C rise
        // carries 0.048 · 10^0.44 · 13.78^0.725 = 0.885 A.
        let c = capacity(13.78, 10.0, true);
        assert!(
            (c - 0.048 * ryu_math::pow(10.0, 0.44) * ryu_math::pow(13.78, 0.725)).abs() < 1e-12
        );
        assert!((c - 0.8855).abs() < 0.0001, "{c}");
        assert!((capacity(13.78, 10.0, false) - c / 2.0).abs() < 1e-12);
    }

    const MM: i64 = 1_000_000;
    /// 35 µm of copper at 20 °C: the conductance per square.
    const G: f64 = 35e-6 / RHO_20;

    /// A 4 mm square pour fed at one corner, drawing 5 A at the other, at
    /// `cell`: halving its cell moves the load by tenths of a millivolt.
    fn pour(cell: i64) -> Problem {
        let r = ryu_copper::poly::Rings {
            rings: vec![vec![
                Point::new(0, 0),
                Point::new(4 * MM, 0),
                Point::new(4 * MM, 4 * MM),
                Point::new(0, 4 * MM),
            ]],
            bound: 0,
        };
        Problem {
            sheets: vec![Sheet {
                layer: 0,
                copper: ryu_copper::poly::merge_layer(
                    &[(ryu_board::model::Polarity::Positive, r)],
                    &[],
                ),
                g_square: G,
                origin: None,
            }],
            strips: Vec::new(),
            barrels: Vec::new(),
            sources: vec![(
                Tap {
                    at: Point::new(MM / 10, MM / 10),
                    layer: 0,
                },
                3.3,
            )],
            loads: vec![(
                Tap {
                    at: Point::new(4 * MM - MM / 10, 4 * MM - MM / 10),
                    layer: 0,
                },
                5.0,
            )],
            cell_nm: cell,
            reach_nm: 500_000,
            max_nodes: MAX_NODES,
        }
    }

    #[test]
    fn a_rail_refines_until_its_loads_settle_else_is_unconverged() {
        // Settled within the run's bound: the cell halved at least once.
        let (s, cell, moved) = refine(MESH, pour).unwrap();
        assert!(cell < CELL_NM && moved <= REFINE_MV, "{cell} {moved}");
        assert!(s.loads[0].unwrap() < 3.3);
        // A bound no halving meets, and no finer cell than the second:
        // `refinement`, with the last change.
        let tight = Mesh {
            refine_mv: 1e-9,
            min_cell_nm: CELL_NM / 2,
            ..MESH
        };
        let why = refine(tight, pour).unwrap_err();
        let NotRun::Unconverged {
            reason,
            refinement_mv,
            ..
        } = &why
        else {
            panic!("{why:?}")
        };
        assert_eq!(*reason, "refinement");
        assert!(refinement_mv.is_some_and(|m| m > 1e-9), "{why:?}");
        let f = unconverged("b", "rail:v", "+3V3", &why).unwrap();
        assert_eq!((f.code, f.severity), (Code::PiUnconverged, Severity::Error));
        assert_eq!(
            (&f.details["rail"], &f.details["reason"]),
            (&json!("+3V3"), &json!("refinement"))
        );
        assert_eq!(f.refs, ["b:net:rail:v"]);
        // A node cap the first mesh passes: `cells`, no change yet.
        let capped = Mesh {
            max_nodes: 100,
            ..MESH
        };
        let why = refine(capped, pour).unwrap_err();
        assert_eq!(
            why,
            NotRun::Unconverged {
                reason: "cells",
                refinement_mv: None,
                iterations: None,
            }
        );
        let f = unconverged("b", "rail:v", "+3V3", &why).unwrap();
        assert_eq!(f.details["reason"], "cells");
        assert_eq!(
            unconverged("b", "rail:v", "+3V3", &NotRun::NoData("no_load")),
            None
        );
    }

    #[test]
    fn a_decoupling_loop_with_no_way_through_the_copper_says_which_half() {
        let f = |s, r| decoupling_far("b", "C1", "U1/2", "+5V", 10 * MM, s, r);
        let no_supply = f(None, Some(1e6)).unwrap();
        assert_eq!(
            (no_supply.code, &no_supply.details["reason"]),
            (Code::PiDecouplingFar, &json!("no_supply"))
        );
        assert_eq!(no_supply.refs, ["b:C1", "b:U1/2"]);
        assert_eq!(f(Some(1e6), None).unwrap().details["reason"], "no_return");
        assert_eq!(f(None, None).unwrap().details["reason"], "no_supply");
        // Under the limit, nothing; past it, the loop without a reason.
        assert_eq!(f(Some(4e6), Some(1e6)), None);
        let far = f(Some(9e6), Some(2e6)).unwrap();
        assert_eq!(far.details["loop_nm"], 11_000_000);
        assert!(far.details.get("reason").is_none());
    }

    #[test]
    fn ground_rails_and_voltages_read_as_written() {
        assert!(is_ground("GND", None) && is_ground("agnd", None) && is_ground("0V", Some(0.0)));
        assert!(!is_ground("+3V3", Some(3.3)));
        assert_eq!(rail_volts(Some("3.3 V")), Some(3.3));
        assert_eq!(rail_volts(None), None);
    }
}
