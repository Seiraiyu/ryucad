//! Solving an assembly: each component of its system by
//! `ryusketch::core`'s steps, piece by piece, from the stored poses; then
//! the diagnosis, read at the solved poses.

use crate::assembly::Kind;
use crate::assembly::{Assembly, Id, MateError};
use crate::pose::Pose;
use crate::report::MateState;
use crate::report::{Report, diagnose};
use crate::system::{System, pose_at};
use ryusketch::core::Equations;
use ryusketch::core::diagnose::WHOLE_LIMIT;
use ryusketch::core::solve::{component, component_within, in_pieces};
use ryusketch::{ANGLE_TOL, SOLVE_TOL};
use std::collections::{BTreeMap, BTreeSet};

/// A solved assembly: every body's pose, and what the solve found.
#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    /// Each body's pose. A body that didn't move has its stored pose, to
    /// the bit.
    pub poses: BTreeMap<Id, Pose>,
    pub report: Report,
    /// Whether some mates held only after a second start
    /// ([`solve_starting_anew`]).
    pub anew: bool,
}

impl Solved {
    /// `asm` with its bodies at their solved poses.
    pub fn assembly(&self, asm: &Assembly) -> Assembly {
        let mut out = asm.clone();
        for (id, b) in out.bodies.iter_mut() {
            b.pose = self.poses[id];
        }
        out
    }
}

/// Solves `asm`: every mate within `ryusketch::SOLVE_TOL` (lengths) or
/// `ANGLE_TOL` (angles) of holding, moving bodies as little as the solver
/// can, from their stored poses. Fails only when the assembly refers to
/// what isn't there or holds geometry it can't use
/// ([`Assembly::validate`]).
pub fn solve(asm: &Assembly) -> Result<Solved, MateError> {
    solve_with(asm, How::DEFAULT).map(|(s, _)| s)
}

/// [`solve`], but mates it can't make hold are tried from a few other
/// starts before they are said to fail. A start can be one no step leads
/// away from though the mates can hold: a point held to a pivot and
/// exactly opposite its target, where every small turn leaves the distance
/// the same (#2748). What [`solve`] solves is solved to the same bits, and
/// what no start solves is reported as it reports it.
pub fn solve_starting_anew(asm: &Assembly) -> Result<Solved, MateError> {
    let how = How {
        anew: true,
        ..How::DEFAULT
    };
    if asm.mates.values().all(|m| m.limits.is_none()) {
        return solve_with(asm, how).map(|(s, _)| s);
    }
    // With limits it takes rounds, each from where the last one showed a
    // value past its stop, so another start in one could lead the rest
    // somewhere else: only where the plain rounds fail.
    let plain = solve(asm)?;
    if plain.report.converged {
        return Ok(plain);
    }
    let (s, _) = solve_with(asm, how)?;
    Ok(if s.report.converged { s } else { plain })
}

/// [`solve`] with each component solved and diagnosed whole, never in
/// pieces: for comparing the two in tests and fuzzing.
#[doc(hidden)]
pub fn solve_whole(asm: &Assembly) -> Result<Solved, MateError> {
    let how = How {
        staged: false,
        ..How::DEFAULT
    };
    solve_with(asm, how).map(|(s, _)| s)
}

/// [`solve`] with under-determined pieces of more than `past` variables
/// diagnosed by their hubs, and how many were: for comparing the two readings.
#[doc(hidden)]
pub fn solve_hubs_past(asm: &Assembly, past: usize) -> Result<(Solved, usize), MateError> {
    let how = How {
        hubs_past: past,
        ..How::DEFAULT
    };
    solve_with(asm, how)
}

/// How components are solved and read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct How {
    /// In pieces where they can be.
    pub staged: bool,
    /// From other starts too where the first fails.
    pub anew: bool,
    /// Under-determined pieces of more variables than this diagnosed by
    /// their hubs; smaller ones keep the reading, and every bit, they had.
    pub hubs_past: usize,
}

impl How {
    const DEFAULT: How = How {
        staged: true,
        anew: false,
        hubs_past: WHOLE_LIMIT,
    };
}

/// The turn a body takes before solving when a mate on it starts with its
/// frames exactly opposite: a rotation vector a few hundredths of a
/// radian long, off every axis, so the residuals have a direction to go.
const UNFLIP: [f64; 3] = [0.01, 0.02, 0.03];

/// Turns the last free body each mate reads by [`UNFLIP`] where the mate
/// starts at a pose its rows can't judge (frames exactly opposite each
/// other, where a turn either way is as good), so a solve from there finds
/// the frames agreeing rather than failing.
fn unflip(sys: &System, comp: &ryusketch::core::Component, x: &mut [f64]) {
    for &e in &comp.eqs {
        if sys.misfit_at(e, x).is_finite() {
            continue;
        }
        let Some(b) = sys.eqs[e].bodies.last() else {
            continue;
        };
        let v = sys.var_of[b];
        if x[v + 3..v + 6].iter().all(|&w| w == 0.0) {
            x[v + 3..v + 6].copy_from_slice(&UNFLIP);
        }
    }
}

/// The turns the other starts begin with, rotation vectors a few
/// hundredths of a radian long: off every axis, and no direction square to
/// all of them.
const TURNS: [[f64; 3]; 3] = [[0.01, 0.02, 0.03], [0.03, -0.01, 0.02], [-0.02, 0.03, 0.01]];

/// Steps another start is given to show that it leads somewhere.
const TRIAL: u32 = 25;

/// Solves a component that [`in_pieces`] left failing at `x` from there
/// with some bodies turned a little: first those the failing mates are
/// on, then all of its, each unlike the one before so they turn against
/// one another. Mates that can't all hold bring every start back to about
/// the misfit it left, so one not clearly nearer after [`TRIAL`] steps is
/// given up. Returns the steps it took, or `None`, `x` as it was, when
/// no start holds.
fn start_anew(sys: &System, comp: &ryusketch::core::Component, x: &mut [f64]) -> Option<u32> {
    let stuck: Vec<f64> = comp.vars.iter().map(|&v| x[v]).collect();
    let failing: BTreeSet<Id> = comp
        .eqs
        .iter()
        .filter(|&&e| sys.misfit_at(e, x) > 1.0)
        .flat_map(|&e| sys.eqs[e].bodies.iter().copied())
        .collect();
    // The steps can run out of damping with every mate within tolerance but
    // not as far inside it as they aim: that holds, and is left as it is.
    if failing.is_empty() {
        return None;
    }
    let all: BTreeSet<Id> = comp.vars.iter().map(|&v| sys.owner[v].0).collect();
    let misfit = |x: &[f64]| -> f64 {
        let squares = comp.eqs.iter().map(|&e| {
            let r = sys.residual(e, x);
            r * r
        });
        squares.sum()
    };
    let before = misfit(x);
    let mut steps = 0;
    for (bodies, first) in [(&failing, 0), (&failing, 1), (&all, 2)] {
        for (k, b) in bodies.iter().enumerate() {
            let v = sys.var_of[b];
            let turn = TURNS[(first + k) % TURNS.len()];
            let way = if (k / TURNS.len()).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            for (at, t) in x[v + 3..v + 6].iter_mut().zip(turn) {
                *at += way * t;
            }
        }
        let (mut ok, n) = component_within(sys, comp, x, TRIAL);
        steps += n;
        if !ok && misfit(x) < 0.5 * before {
            let (held, n, _) = in_pieces(sys, comp, x);
            ok = held;
            steps += n;
        }
        if ok {
            return Some(steps);
        }
        for (&v, &s) in comp.vars.iter().zip(&stuck) {
            x[v] = s;
        }
    }
    None
}

fn solve_round(asm: &Assembly, how: How) -> Result<(Solved, usize), MateError> {
    asm.validate()?;
    let sys = System::new(asm);
    let mut x = vec![0.0; sys.owner.len()];
    let mut iterations = 0;
    let mut anew = false;
    for comp in &sys.components {
        unflip(&sys, comp, &mut x);
        let (ok, mut steps) = if how.staged {
            let (ok, steps, _) = in_pieces(&sys, comp, &mut x);
            (ok, steps)
        } else {
            component(&sys, comp, &mut x)
        };
        if !ok
            && how.anew
            && let Some(more) = start_anew(&sys, comp, &mut x)
        {
            steps += more;
            anew = true;
        }
        iterations += steps;
    }
    let poses: BTreeMap<Id, Pose> = asm
        .bodies
        .keys()
        .map(|&b| (b, pose_at(&sys, b, &x)))
        .collect();
    let changed = poses.iter().any(|(b, p)| *p != asm.bodies[b].pose);
    let mut solved = Solved {
        poses,
        report: Report::default(),
        anew,
    };
    // Read where the bodies now are, so what moves is told from there, and
    // whether each component holds is judged at the poses given back.
    let at = solved.assembly(asm);
    let (report, by_hubs) = diagnose(&at, how, iterations, changed);
    solved.report = report;
    Ok((solved, by_hubs))
}

/// The driven angle and distance of a kind, if it drives them.
fn driven(kind: &Kind) -> (Option<f64>, Option<f64>) {
    match *kind {
        Kind::Revolute { angle } => (angle, None),
        Kind::Slider { distance } => (None, distance),
        Kind::Cylindrical { angle, distance } => (angle, distance),
        Kind::Planar { angle, distance } => (angle, Some(distance)),
        Kind::Fastened | Kind::Ball => (None, None),
    }
}

/// Drives `kind`'s angle (`turn`) or distance to `v`: pins a value at a
/// stop, as the row the kind already has for it.
fn pin(kind: &mut Kind, turn: bool, v: f64) {
    match (kind, turn) {
        (Kind::Revolute { angle }, true)
        | (Kind::Cylindrical { angle, .. }, true)
        | (Kind::Planar { angle, .. }, true) => *angle = Some(v),
        (Kind::Slider { distance }, false) | (Kind::Cylindrical { distance, .. }, false) => {
            *distance = Some(v)
        }
        _ => unreachable!("validated: a limit is on a value its kind leaves free"),
    }
}

/// Every limited value of `asm` that isn't driven, of a mate that held
/// in `solved`, past a bound by more than its tolerance: by mate ID, the
/// angle first, each with the bound it passed.
fn past(asm: &Assembly, solved: &Solved) -> Vec<(Id, bool, f64)> {
    let mut out = Vec::new();
    for (id, m) in &asm.mates {
        if !matches!(
            solved.report.mates.get(id),
            Some(MateState::Well | MateState::Redundant)
        ) {
            continue;
        }
        let Some(v) = solved.report.values.get(id) else {
            continue;
        };
        let (da, dd) = driven(&m.kind);
        if let (Some(r), None, Some(x)) = (m.limits.angle, da, v.angle)
            && let Some(s) = r.past(x.value, ANGLE_TOL)
        {
            out.push((*id, true, r.bound(s).expect("past a bound it has")));
        }
        if let (Some(r), None, Some(x)) = (m.limits.distance, dd, v.distance)
            && let Some(s) = r.past(x.value, SOLVE_TOL)
        {
            out.push((*id, false, r.bound(s).expect("past a bound it has")));
        }
    }
    out
}

fn solve_with(asm: &Assembly, how: How) -> Result<(Solved, usize), MateError> {
    let (mut solved, mut by_hubs) = solve_round(asm, how)?;
    if asm.mates.values().all(|m| m.limits.is_none()) {
        return Ok((solved, by_hubs));
    }
    // Each round pins at least one more value at its stop and solves
    // again from the stored poses; a pinned value is never released.
    let mut pinned = asm.clone();
    let mut iterations = solved.report.iterations;
    loop {
        let found = past(&pinned, &solved);
        if found.is_empty() {
            break;
        }
        for (id, turn, bound) in found {
            pin(
                &mut pinned.mates.get_mut(&id).expect("a mate").kind,
                turn,
                bound,
            );
        }
        let anew = solved.anew;
        (solved, by_hubs) = solve_round(&pinned, how)?;
        solved.anew |= anew;
        iterations += solved.report.iterations;
    }
    solved.report.iterations = iterations;
    if pinned != *asm && solved.report.converged {
        // Held at its stops: freedom, states and stops as the mates say
        // without the pins (a limit takes no freedom away).
        let at = solved.assembly(asm);
        (solved.report, by_hubs) = diagnose(&at, how, iterations, solved.report.changed);
    }
    Ok((solved, by_hubs))
}
