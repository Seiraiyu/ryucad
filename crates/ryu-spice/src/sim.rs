//! The simulator (ryueda 12.B): SPICE3's analyses over the devices of a
//! flat circuit (Nagel 1975; Quarles 1989: `NIiter`, `CKTop`,
//! `DCtrCurv`, `ACan`, `DCtran`, `CKTterr`).
//!
//! Every run builds its devices afresh (`dev::build`), so runs never
//! share state, and the same circuit and options give the same bits.
//!
//! What a device does in `load`, which nonlinear devices rely on:
//! - `ctx.state0` holds, when `load` starts, the states the device
//!   wrote on the previous iteration (it is never cleared between
//!   iterations; at a new time point it starts as the last accepted
//!   point's). A junction reads its last voltage there before writing
//!   the new one, to limit the step (SPICE3's `DEVpnjlim`).
//! - `Init::Junction` (the first iteration of an operating point, of a
//!   gmin or source-stepping run, and the start of every continuation's
//!   first step): junctions take their critical voltage, or 0 when
//!   `off`, instead of the iterate. `Init::Fix`: until an iteration
//!   converges, `off` devices are held off. `Init::Float`: the iterate.
//!   Time points and DC sweep points start in `Float`.
//! - `ctx.gmin` across every junction, always, so no node is left
//!   without a conductance; the simulator adds its own diagonal only
//!   while gmin stepping.
//! - `ctx.unconverged(name)` whenever limiting changed a voltage (or a
//!   switch changed state): the iteration isn't accepted however small
//!   its change.
//! - For AC, the small-signal values at the operating point stored in
//!   states on every load: after the operating point converges the
//!   simulator loads once more at the solution (`Mode::Dc`,
//!   `Init::Float`; SPICE3's `MODEINITSMSIG`), and `ac_load` reads them
//!   from `ctx.state0`.
//! - For the truncation error, each charge as a pair of states (the
//!   charge, then its current, written by `Load::integrate`), and
//!   `trunc` the least of `Trunc::terr` over them.
//!
//! Simplified relative to SPICE3:
//! - No predictor (`MODEINITPRED`): a time point's Newton starts from
//!   the last accepted solution and states.
//! - Device convergence is only what devices report through
//!   `unconverged`; there is no separate `CKTconvTest` of currents.
//! - A zero pivot is `Error::Singular` at once, without a reorder or a
//!   continuation: devices put gmin across every junction, so a zero
//!   pivot is the circuit's topology, not the iterate's.
//! - Gmin stepping is SPICE3's classic stepping (ten decades down, one
//!   at a time), not ngspice's dynamic one; source stepping starts at a
//!   step of 0.1, halves it on a failure (down to 1e-4) and doubles it
//!   after a success, never past 0.1.
//! - The transient's order rises to `maxord` on every accepted step
//!   away from a breakpoint, without SPICE3's trial of the higher
//!   order's error; a rejected step keeps its order (a Newton failure
//!   drops it to 1).
//! - The first time point after the start isn't judged by its
//!   truncation error, as in SPICE3 (its history is the operating
//!   point alone).
//! - Answers are the accepted time points at or after `start`, never
//!   interpolated to the printing step.

use crate::Error;
use crate::analysis::{Analysis, RunLog, Waveforms};
use crate::circuit::Flat;
use crate::core::{Device, Init, Integration, Load, Mode, Options, Sink, Work};
use crate::dev::{self, Built};
use crate::matrix::{Pattern, Sparse};

/// A flat circuit and its options, ready to run any analysis.
#[derive(Clone, Debug)]
pub struct Simulator {
    flat: Flat,
    options: Options,
}

impl Simulator {
    pub fn new(flat: Flat, options: Options) -> Simulator {
        Simulator { flat, options }
    }

    /// The circuit it runs.
    pub fn flat(&self) -> &Flat {
        &self.flat
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    /// Runs `analysis` within `work`'s caps, polling its cancel flag on
    /// every Newton iteration and time step.
    pub fn run(&self, analysis: &Analysis, work: &Work) -> Result<Waveforms, Error> {
        work.poll()?;
        match analysis {
            Analysis::Op => self.op(work),
            _ => Err(Error::Unsupported {
                line: 0,
                what: "this analysis (a later 12.B task)".into(),
            }),
        }
    }

    fn engine<'a>(&'a self, work: &'a Work<'a>, uic: bool) -> Result<Engine<'a>, Error> {
        let built = dev::build_with(&self.flat, &work.limits, uic)?;
        Ok(Engine::new(
            built,
            self.flat.nodes.len() - 1,
            &self.options,
            work,
            self.flat.temp,
        ))
    }

    fn op(&self, work: &Work) -> Result<Waveforms, Error> {
        let mut e = self.engine(work, false)?;
        e.operating_point(Mode::Dc, "op")?;
        let rows = vec![e.x.clone()];
        Ok(e.real("op", String::new(), Vec::new(), &rows))
    }
}

/// A Newton run's settings.
#[derive(Clone, Copy)]
struct Step {
    mode: Mode,
    init: Init,
    maxiter: usize,
    time: f64,
    integration: Integration,
    /// A conductance on every node's diagonal (gmin stepping), or 0.
    gdiag: f64,
    src_factor: f64,
}

impl Step {
    fn new(mode: Mode, init: Init, maxiter: usize) -> Step {
        Step {
            mode,
            init,
            maxiter,
            time: 0.0,
            integration: Integration::default(),
            gdiag: 0.0,
            src_factor: 1.0,
        }
    }
}

/// Why Newton stopped short.
struct Failure {
    /// The unknown with the largest change on the last iteration.
    node: String,
    /// The last device that marked an iteration unconverged.
    device: Option<String>,
}

/// One run's devices, matrix, solution and states.
struct Engine<'a> {
    devices: Vec<Box<dyn Device>>,
    unknowns: Vec<String>,
    /// Node unknowns are `1..=nodes`; branches follow.
    nodes: usize,
    options: &'a Options,
    work: &'a Work<'a>,
    temp: f64,
    matrix: Sparse<f64>,
    rhs: Vec<f64>,
    /// The solution by `Var`; `x[0]` is ground.
    x: Vec<f64>,
    /// `states[0]` the present iteration's, `states[k]` k accepted
    /// points back.
    states: [Vec<f64>; 4],
    tstep: f64,
    tstop: f64,
    log: RunLog,
}

impl<'a> Engine<'a> {
    /// The engine for `built`, its pattern found by one load in pattern
    /// mode.
    fn new(
        built: Built,
        nodes: usize,
        options: &'a Options,
        work: &'a Work<'a>,
        temp_c: f64,
    ) -> Engine<'a> {
        let n = built.unknowns.len() - 1;
        let x = vec![0.0; n + 1];
        let zeros = vec![0.0; built.states];
        let mut scratch = zeros.clone();
        let temp = temp_c + 273.15;
        let mut pattern = Pattern::new(n);
        {
            let mut ctx = Load {
                sink: Sink::Pattern(&mut pattern),
                x: &x,
                state0: &mut scratch,
                state1: &zeros,
                state2: &zeros,
                mode: Mode::Dc,
                init: Init::Junction,
                time: 0.0,
                tstep: 0.0,
                tstop: 0.0,
                integration: Integration::default(),
                gmin: options.gmin,
                src_factor: 1.0,
                temp,
                unconverged: None,
            };
            for d in &built.devices {
                d.load(&mut ctx);
            }
        }
        Engine {
            devices: built.devices,
            unknowns: built.unknowns,
            nodes,
            options,
            work,
            temp,
            matrix: Sparse::new(&pattern),
            rhs: vec![0.0; n],
            x,
            states: [zeros.clone(), zeros.clone(), zeros.clone(), zeros],
            tstep: 0.0,
            tstop: 0.0,
            log: RunLog::default(),
        }
    }

    /// Clears the matrix and right-hand side and loads every device at
    /// `x`; the device that marked itself unconverged, if any.
    fn load(
        &mut self,
        mode: Mode,
        init: Init,
        time: f64,
        integration: Integration,
        src_factor: f64,
    ) -> Option<String> {
        self.matrix.clear();
        self.rhs.iter_mut().for_each(|r| *r = 0.0);
        let [s0, s1, s2, _] = &mut self.states;
        let mut ctx = Load {
            sink: Sink::Values(&mut self.matrix, &mut self.rhs),
            x: &self.x,
            state0: s0,
            state1: s1,
            state2: s2,
            mode,
            init,
            time,
            tstep: self.tstep,
            tstop: self.tstop,
            integration,
            gmin: self.options.gmin,
            src_factor,
            temp: self.temp,
            unconverged: None,
        };
        for d in &self.devices {
            d.load(&mut ctx);
        }
        ctx.unconverged.take()
    }

    /// SPICE3's `NIiter`: `Ok(Ok(()))` converged, `Ok(Err(_))` not within
    /// `maxiter` iterations, `Err` a refusal (a zero pivot, a cancel).
    fn newton(&mut self, s: &Step) -> Result<Result<(), Failure>, Error> {
        let o = self.options;
        let mut init = s.init;
        let mut device = None;
        let mut worst = 0;
        for iter in 1..=s.maxiter {
            self.work.poll()?;
            self.log.iterations += 1;
            let unconverged = self.load(s.mode, init, s.time, s.integration, s.src_factor);
            if s.gdiag > 0.0 {
                for v in 0..self.nodes {
                    self.matrix.add(v, v, s.gdiag);
                }
            }
            let unknowns = &self.unknowns;
            self.matrix
                .solve(&mut self.rhs)
                .map_err(|i| Error::Singular {
                    unknown: unknowns[i + 1].clone(),
                })?;
            let mut converged = unconverged.is_none() && iter > 1;
            let mut largest = -1.0;
            for (k, &new) in self.rhs.iter().enumerate() {
                let v = k + 1;
                let old = self.x[v];
                let change = (new - old).abs();
                let tol = if v <= self.nodes { o.vntol } else { o.abstol };
                // A NaN never converges.
                if change.is_nan() || change > o.reltol * new.abs().max(old.abs()) + tol {
                    converged = false;
                }
                if change.is_nan() || change > largest {
                    largest = change;
                    worst = v;
                }
            }
            self.x[1..].copy_from_slice(&self.rhs);
            if unconverged.is_some() {
                device = unconverged;
            }
            match init {
                Init::Junction => init = Init::Fix,
                Init::Fix => {
                    if converged {
                        init = Init::Float;
                    }
                }
                Init::Float => {
                    if converged {
                        return Ok(Ok(()));
                    }
                }
            }
        }
        Ok(Err(Failure {
            node: self.unknowns[worst].clone(),
            device,
        }))
    }

    /// SPICE3's `CKTop`: Newton from the junctions' starting voltages,
    /// refused as `analysis` when it doesn't converge (Task 4 adds the
    /// continuations).
    fn operating_point(&mut self, mode: Mode, analysis: &'static str) -> Result<(), Error> {
        let start = self.log.iterations;
        self.hold_history();
        let plain = Step::new(mode, Init::Junction, self.options.itl1);
        let fail = match self.newton(&plain)? {
            Ok(()) => return Ok(()),
            Err(f) => f,
        };
        Err(Error::NoConvergence {
            analysis,
            node: fail.node,
            device: fail.device,
            iterations: (self.log.iterations - start) as usize,
            continuations: Vec::new(),
            time: None,
        })
    }

    /// In `Dc` and `TranOp` the history is the starting state.
    fn hold_history(&mut self) {
        let (s0, rest) = self.states.split_at_mut(1);
        for s in rest {
            s.copy_from_slice(&s0[0]);
        }
    }

    /// Real waveforms: one vector per unknown but ground, from `rows`
    /// (each a solution by `Var`).
    fn real(
        &self,
        analysis: &'static str,
        scale: String,
        x: Vec<f64>,
        rows: &[Vec<f64>],
    ) -> Waveforms {
        let real = (1..self.unknowns.len())
            .map(|v| {
                (
                    self.unknowns[v].clone(),
                    rows.iter().map(|r| r[v]).collect(),
                )
            })
            .collect();
        Waveforms {
            analysis,
            scale,
            x,
            real,
            complex: Vec::new(),
            log: self.log.clone(),
        }
    }
}
