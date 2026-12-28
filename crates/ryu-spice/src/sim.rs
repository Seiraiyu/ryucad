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
//!
//! From text (`Simulator::from_circuit`, `run_netlist`): the circuit's
//! `.options` are read into `Options` (`read_options`), and the circuit
//! is kept so a sweep of a `.param` can flatten it again at each point.

use crate::Error;
use crate::analysis::{
    AcScale, AcSweep, Analysis, DcSweep, Partial, RunLog, TranSpec, Until, Waveforms,
};
use crate::circuit::{Flat, FlatKind};
use crate::core::{
    AcLoad, Accept, C64, Conv, Device, Init, Integration, Limits, Load, Method, Mode, Options,
    Sink, Trunc, Work,
};
use crate::dev::source::{Isource, Vsource};
use crate::dev::{self, Built};
use crate::flatten::{Overrides, flatten_capped};
use crate::matrix::{Pattern, Sparse};
use crate::netlist::{Circuit, Include, ParseOptions};
use rayon::prelude::*;

/// A flat circuit and its options, ready to run any analysis; and the
/// circuit as written, when it was made from one, for sweeps of a
/// parameter.
#[derive(Clone, Debug)]
pub struct Simulator {
    flat: Flat,
    options: Options,
    circuit: Option<Circuit>,
}

impl Simulator {
    /// A simulator of a flat circuit. It can't sweep a `.param`, having
    /// no text to flatten again: that is `from_circuit`'s.
    pub fn new(flat: Flat, options: Options) -> Simulator {
        Simulator {
            flat,
            options,
            circuit: None,
        }
    }

    /// A simulator of a circuit as written: flattened with no overrides,
    /// its `.options` read by `read_options` (whose warnings join the
    /// flat's), and the circuit kept so a parameter sweep flattens it
    /// again at each point. Within `Limits::default()`'s `elements`.
    pub fn from_circuit(c: &Circuit) -> Result<Simulator, Error> {
        Simulator::from_circuit_capped(c, &Limits::default())
    }

    /// `from_circuit`, flattening at most `limits.elements` element
    /// lines (`flatten::flatten_capped`).
    pub fn from_circuit_capped(c: &Circuit, limits: &Limits) -> Result<Simulator, Error> {
        let mut flat = flatten_capped(c, &Overrides::default(), limits.elements)?;
        let (options, warnings) = read_options(&c.options)?;
        flat.warnings.extend(warnings);
        Ok(Simulator {
            flat,
            options,
            circuit: Some(c.clone()),
        })
    }

    /// The circuit as written, when it was made from one.
    pub fn circuit(&self) -> Option<&Circuit> {
        self.circuit.as_ref()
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
            Analysis::Dc(s) => self.dc(s, work),
            Analysis::Ac(s) => self.ac(s, work),
            Analysis::Tran(s) => self.tran(s, work),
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

    fn dc(&self, sweep: &DcSweep, work: &Work) -> Result<Waveforms, Error> {
        let mut sweeps = vec![sweep];
        if let Some(outer) = &sweep.outer {
            sweeps.push(outer);
        }
        let mut values = Vec::new();
        for s in &sweeps {
            values.push(sweep_values(s)?);
        }
        let total = values.iter().map(|v| v.len() as u64).product::<u64>();
        if total > work.limits.sweep_points {
            return Err(Error::CapExceeded {
                cap: "sweep_points",
                limit: work.limits.sweep_points,
            });
        }
        if sweeps.iter().any(|s| s.param) {
            return self.dc_flattened(&sweeps, &values, work);
        }
        let mut e = self.engine(work, false)?;
        let swept: Vec<Swept> = sweeps
            .iter()
            .map(|s| Swept::find(&self.flat, &e.devices, &s.what))
            .collect::<Result<_, _>>()?;
        let outer_values = values.get(1).cloned().unwrap_or_else(|| vec![f64::NAN]);
        let mut xs = Vec::new();
        let mut rows = Vec::new();
        for &ov in &outer_values {
            if let Some(s) = swept.get(1) {
                e.set_source(&self.flat, s, ov);
            }
            for &v in &values[0] {
                e.set_source(&self.flat, &swept[0], v);
                if rows.is_empty() {
                    e.operating_point(Mode::Dc, "dc")?;
                } else {
                    let step = Step::new(Mode::Dc, Init::Float, self.options.itl2);
                    if e.newton(&step)?.is_err() {
                        e.operating_point(Mode::Dc, "dc")?;
                    }
                }
                xs.push(v);
                rows.push(e.x.clone());
            }
        }
        Ok(e.real(
            "dc",
            self.flat.elements[swept[0].element].name.clone(),
            xs,
            &rows,
        ))
    }

    /// A DC sweep with a parameter in it: at each point the circuit is
    /// flattened again with the point's values (parameters as
    /// `Overrides::params`, a source as `Overrides::sources`) and its
    /// devices built again. A point whose unknowns and states are the
    /// last point's starts from its solution and states (`itl2`
    /// iterations, then a full operating point); one whose aren't (a
    /// parameter that gives a device an internal node) takes a full
    /// operating point. The
    /// answer has every unknown any point has, in the order first met,
    /// and `NaN` where a point hasn't that unknown.
    fn dc_flattened(
        &self,
        sweeps: &[&DcSweep],
        values: &[Vec<f64>],
        work: &Work,
    ) -> Result<Waveforms, Error> {
        let Some(c) = &self.circuit else {
            let s = sweeps.iter().find(|s| s.param).map_or("", |s| &s.what);
            return Err(Error::Unsupported {
                line: 0,
                what: format!(
                    "a sweep of the parameter {s} without the circuit's text (Simulator::from_circuit)"
                ),
                file: None,
            });
        };
        let outer_values = values.get(1).cloned().unwrap_or_else(|| vec![f64::NAN]);
        let mut log = RunLog::default();
        let mut xs = Vec::new();
        let mut points: Vec<(Vec<String>, Vec<f64>)> = Vec::new();
        let mut states: Vec<f64> = Vec::new();
        for &ov in &outer_values {
            for &v in &values[0] {
                let mut o = Overrides::default();
                for (s, value) in sweeps.iter().zip([v, ov]) {
                    let name = s.what.to_ascii_lowercase();
                    if s.param {
                        o.params.insert(name, value);
                    } else {
                        o.sources.insert(name, value);
                    }
                }
                let flat = flatten_capped(c, &o, work.limits.elements)?;
                let point = Simulator::new(flat, self.options.clone());
                let mut e = point.engine(work, false)?;
                e.log = std::mem::take(&mut log);
                match points.last() {
                    Some((unknowns, x))
                        if *unknowns == e.unknowns && states.len() == e.states[0].len() =>
                    {
                        e.x.copy_from_slice(x);
                        e.states[0].copy_from_slice(&states);
                        let step = Step::new(Mode::Dc, Init::Float, self.options.itl2);
                        if e.newton(&step)?.is_err() {
                            e.operating_point(Mode::Dc, "dc")?;
                        }
                    }
                    _ => e.operating_point(Mode::Dc, "dc")?,
                }
                log = std::mem::take(&mut e.log);
                states = e.states[0].clone();
                xs.push(v);
                points.push((e.unknowns, e.x));
            }
        }
        let mut names: Vec<&String> = Vec::new();
        for (unknowns, _) in &points {
            for u in &unknowns[1..] {
                if !names.contains(&u) {
                    names.push(u);
                }
            }
        }
        let real = names
            .iter()
            .map(|&name| {
                let column = points
                    .iter()
                    .map(|(unknowns, x)| {
                        unknowns
                            .iter()
                            .position(|u| u == name)
                            .map_or(f64::NAN, |k| x[k])
                    })
                    .collect();
                (name.clone(), column)
            })
            .collect();
        Ok(Waveforms {
            analysis: "dc",
            scale: sweeps[0].what.to_ascii_lowercase(),
            x: xs,
            real,
            complex: Vec::new(),
            log,
        })
    }

    fn ac(&self, spec: &AcSweep, work: &Work) -> Result<Waveforms, Error> {
        let freqs = frequencies(spec, work.limits.freq_points)?;
        let mut e = self.engine(work, false)?;
        e.operating_point(Mode::Dc, "op")?;
        e.load(Mode::Dc, Init::Float, 0.0, Integration::default(), 1.0);
        let n = e.x.len() - 1;
        let mut pattern = Pattern::new(n);
        {
            let mut ctx = AcLoad {
                sink: Sink::Pattern(&mut pattern),
                x: &e.x,
                state0: &e.states[0],
                omega: 0.0,
            };
            for d in &e.devices {
                d.ac_load(&mut ctx);
            }
        }
        let (devices, x, state0, unknowns) = (&e.devices, &e.x, &e.states[0], &e.unknowns);
        let solved: Vec<Result<Vec<C64>, Error>> = (0..freqs.len())
            .into_par_iter()
            .map(|k| {
                work.poll()?;
                let mut m = Sparse::<C64>::new(&pattern);
                let mut b = vec![C64::ZERO; n];
                let mut ctx = AcLoad {
                    sink: Sink::Values(&mut m, &mut b),
                    x,
                    state0,
                    omega: 2.0 * std::f64::consts::PI * freqs[k],
                };
                for d in devices {
                    d.ac_load(&mut ctx);
                }
                m.solve(&mut b).map_err(|i| Error::Singular {
                    unknown: unknowns[i + 1].clone(),
                })?;
                Ok(b)
            })
            .collect();
        let mut rows = Vec::with_capacity(solved.len());
        for r in solved {
            rows.push(r?);
        }
        let complex = (1..=n)
            .map(|v| (unknowns[v].clone(), rows.iter().map(|r| r[v - 1]).collect()))
            .collect();
        Ok(Waveforms {
            analysis: "ac",
            scale: "frequency".into(),
            x: freqs,
            real: Vec::new(),
            complex,
            log: e.log.clone(),
        })
    }

    fn tran(&self, spec: &TranSpec, work: &Work) -> Result<Waveforms, Error> {
        check_tran(spec)?;
        let mut e = self.engine(work, spec.uic)?;
        transient(&mut e, spec, work, None).map(|(w, _)| w)
    }

    /// A transient that may stop before `spec.stop` (ryueda 22.E): at
    /// the first accepted point at or past each print point, `until`
    /// is asked whether the run may stop there. The answer is the
    /// waveforms up to that point and its time, or the whole run and
    /// `None` when `until` never says stop.
    pub fn tran_until(
        &self,
        spec: &TranSpec,
        work: &Work,
        until: &mut dyn Until,
    ) -> Result<(Waveforms, Option<f64>), Error> {
        work.poll()?;
        check_tran(spec)?;
        let mut e = self.engine(work, spec.uic)?;
        transient(&mut e, spec, work, Some(until))
    }
}

/// A transient on `e`'s circuit (`Simulator::tran`, after its checks).
fn transient(
    e: &mut Engine,
    spec: &TranSpec,
    work: &Work,
    mut until: Option<&mut dyn Until>,
) -> Result<(Waveforms, Option<f64>), Error> {
    let o = e.options;
    e.tstep = spec.step;
    e.tstop = spec.stop;
    if spec.uic {
        e.load(
            Mode::TranOp,
            Init::Junction,
            0.0,
            Integration::default(),
            1.0,
        );
    } else {
        e.operating_point(Mode::TranOp, "op")?;
    }
    for k in 1..4 {
        let (head, tail) = e.states.split_at_mut(k);
        tail[0].copy_from_slice(&head[0]);
    }
    let maxstep = spec
        .max_step
        .unwrap_or(spec.step.min((spec.stop - spec.start) / 50.0));
    let delmin = 1e-11 * maxstep;
    // A line's delay bounds every step, the first too.
    let device_max = e
        .devices
        .iter()
        .map(|d| d.max_step())
        .fold(f64::INFINITY, f64::min);
    let mut bps = Vec::new();
    for d in &e.devices {
        d.breakpoints(spec.step, spec.stop, &mut bps);
    }
    // The devices' own breakpoints, for an early stop's `since`.
    let mut sources = bps.clone();
    sources.retain(|t| *t > 0.0 && *t < spec.stop);
    sources.sort_by(f64::total_cmp);
    sources.dedup();
    bps.push(spec.stop);
    bps.retain(|t| *t > 0.0 && *t <= spec.stop);
    bps.sort_by(f64::total_cmp);
    bps.dedup();
    // The next print point an early stop is asked at.
    let mut print = 1u64;

    // ngspice 44.2's `DCtran` (XSPICE's breakpoint handling, which
    // its builds take): the first step, the step at and after a
    // breakpoint, the order raised only when a trial at order 2
    // allows a longer step, and one last try at `delmin`.
    let min_break = 10.0 * delmin;
    let mut delta = spec.step.min(spec.stop / 100.0) / 10.0;
    let mut save_delta = spec.stop / 50.0;
    let mut deltas = [maxstep; 4];
    let mut order = 1;
    let mut time = 0.0;
    // The breakpoint the last accepted point is at (time 0 is one).
    let mut at_break = Some(0.0);
    let mut first = true;
    let mut tried = 0u64;
    let mut bi = 0;
    let mut saved = e.x.clone();
    let mut xs = Vec::new();
    let mut rows = Vec::new();
    if spec.start <= 0.0 {
        xs.push(0.0);
        rows.push(e.x.clone());
    }
    while bi < bps.len() {
        // ngspice's `resume`: once per accepted point, the step cut
        // at a breakpoint and on the first step, and the step forced
        // onto the next breakpoint. A rejected step is retried below
        // (its inner loop) without passing here again.
        delta = delta.min(maxstep).min(device_max);
        if let Some(b) = at_break {
            // The first point after a breakpoint: order 1, and a
            // tenth of the step before it or of the gap to the next.
            order = 1;
            let gap = bps.get(bi).map_or(f64::INFINITY, |n| n - b);
            delta = delta.min(0.1 * save_delta.min(gap));
            if first {
                delta /= 10.0;
            }
        }
        while bi + 1 < bps.len() && bps[bi] <= time + min_break {
            bi += 1;
        }
        let bp = bps[bi];
        let mut landing = time + delta > bp;
        if landing {
            save_delta = delta;
            delta = bp - time;
        }
        let (t, newdelta) = loop {
            tried += 1;
            if tried > work.limits.time_points {
                return Err(Error::CapExceeded {
                    cap: "time_points",
                    limit: work.limits.time_points,
                });
            }
            work.poll()?;
            let t = if landing { bp } else { time + delta };
            deltas[0] = delta;
            let integration = Integration::new(o.method, order, delta, deltas[1]);
            let (s0, rest) = e.states.split_at_mut(1);
            s0[0].copy_from_slice(&rest[0]);
            let step = Step {
                time: t,
                integration,
                ..Step::new(Mode::Tran, Init::Float, o.itl4)
            };
            let olddelta = delta;
            // The next step if the point is accepted (ngspice keeps
            // the first point's), or the device Newton failed on.
            let outcome = match e.newton(&step)? {
                Err(f) => {
                    delta /= 8.0;
                    order = 1;
                    Err(f.device)
                }
                Ok(()) if first => Ok(delta),
                Ok(()) => {
                    let newdelta = e.trunc(&deltas, integration).min(2.0 * delta);
                    if newdelta > 0.9 * delta {
                        Ok(newdelta)
                    } else {
                        delta = newdelta;
                        Err(None)
                    }
                }
            };
            match outcome {
                Ok(mut newdelta) => {
                    // The order raised only when order 2's trial
                    // allows more than 1.05 of the step; the next
                    // step is the trial's either way.
                    if !first && order == 1 && o.maxord > 1 {
                        let two = Integration::new(o.method, 2, olddelta, deltas[1]);
                        newdelta = e.trunc(&deltas, two).min(2.0 * olddelta);
                        if newdelta > 1.05 * olddelta {
                            order = 2;
                        }
                    }
                    break (t, newdelta);
                }
                Err(device) => {
                    e.log.rejected += 1;
                    e.x.copy_from_slice(&saved);
                    landing = false;
                    if delta <= delmin {
                        if olddelta > delmin {
                            delta = delmin;
                        } else {
                            return Err(Error::TimestepTooSmall {
                                time,
                                step: delta,
                                device,
                            });
                        }
                    }
                }
            }
        };
        delta = newdelta;
        time = t;
        first = false;
        e.log.accepted += 1;
        {
            let ctx = Accept {
                time,
                x: &e.x,
                state0: &e.states[0],
            };
            for d in e.devices.iter_mut() {
                d.accept(&ctx);
            }
        }
        e.states.rotate_right(1);
        deltas.rotate_right(1);
        saved.copy_from_slice(&e.x);
        if time >= spec.start {
            xs.push(time);
            rows.push(e.x.clone());
        }
        if let Some(u) = until.as_deref_mut() {
            let next = |k: u64| spec.start + k as f64 * spec.step;
            if time >= next(print) && time < spec.stop {
                while next(print) <= time {
                    print += 1;
                }
                let k = sources.partition_point(|b| *b <= time);
                let since = if k == 0 { 0.0 } else { sources[k - 1] };
                let ahead = sources.get(k).copied();
                if u.stop(&Partial::new(time, since, ahead, &xs, &rows, &e.unknowns)) {
                    return Ok((e.real("tran", "time".into(), xs, &rows), Some(time)));
                }
            }
        }
        // At a breakpoint, or within delmin short of one before the
        // stop (ngspice's test at `resume`, which then passes that
        // breakpoint by; the stop itself is always landed on).
        at_break = if landing || (bp - time <= delmin && bi + 1 < bps.len()) {
            bi += 1;
            Some(bp)
        } else {
            None
        };
    }
    Ok((e.real("tran", "time".into(), xs, &rows), None))
}

/// Every analysis a netlist holds (a title line first), run in the order
/// written on its own circuit and options
/// (`Simulator::from_circuit_capped`, within `work`'s caps). `include`
/// gives the bytes of the files `.include` and `.lib` name. A text with
/// no analysis is `Error::Parse` at line 1; the first refusal of any
/// analysis is the answer.
pub fn run_netlist(bytes: &[u8], include: &Include, work: &Work) -> Result<Vec<Waveforms>, Error> {
    let c = crate::netlist::parse(
        bytes,
        &ParseOptions {
            title: true,
            include,
        },
    )?;
    if c.analyses.is_empty() {
        return Err(Error::Parse {
            line: 1,
            message: "no analysis".into(),
            file: None,
        });
    }
    let sim = Simulator::from_circuit_capped(&c, &work.limits)?;
    c.analyses.iter().map(|(a, _)| sim.run(a, work)).collect()
}

/// The largest iteration count an option may set (`itl1`, `itl2`,
/// `itl4`), so a text can't make a run's Newton unbounded.
pub const MAX_ITERATIONS: f64 = 1_000.0;

/// A circuit's `.options` (as `netlist::Circuit::options` holds them,
/// in the order written, a later one replacing an earlier) into
/// `Options`, starting from SPICE3's defaults: `reltol` (in `(0, 1)`),
/// `abstol`, `vntol`, `chgtol`, `trtol` (each positive), `gmin` (not
/// negative), `itl1`, `itl2`, `itl4` (whole, from 1 to
/// `MAX_ITERATIONS`), `method=gear` or `method=trap` (`trapezoidal`),
/// `maxord` (1 or 2). `temp` and `tnom` are `flatten`'s. A value an
/// option can't take is `Error::Invalid` naming `.options <name>`; an
/// option the engine doesn't know (`noacct`, `post`) is a warning,
/// `Error::Unsupported` at line 0 (the circuit keeps no line for an
/// option), never a refusal.
pub fn read_options(written: &[(String, f64)]) -> Result<(Options, Vec<Error>), Error> {
    let mut o = Options::default();
    let mut warnings = Vec::new();
    for (name, v) in written {
        let v = *v;
        let bad = |why: &str| Error::Invalid {
            element: format!(".options {name}"),
            message: format!("{v} {why}"),
        };
        let positive = |v: f64| {
            if v.is_finite() && v > 0.0 {
                Ok(v)
            } else {
                Err(bad("isn't a positive value"))
            }
        };
        let iterations = |v: f64| {
            if v.fract() == 0.0 && (1.0..=MAX_ITERATIONS).contains(&v) {
                Ok(v as usize)
            } else {
                Err(bad("isn't a whole number of iterations from 1 to 1000"))
            }
        };
        match name.as_str() {
            "reltol" => {
                o.reltol = positive(v)?;
                if o.reltol >= 1.0 {
                    return Err(bad("isn't below 1"));
                }
            }
            "abstol" => o.abstol = positive(v)?,
            "vntol" => o.vntol = positive(v)?,
            "chgtol" => o.chgtol = positive(v)?,
            "trtol" => o.trtol = positive(v)?,
            "gmin" => {
                if !(v.is_finite() && v >= 0.0) {
                    return Err(bad("isn't a conductance"));
                }
                o.gmin = v;
            }
            "itl1" => o.itl1 = iterations(v)?,
            "itl2" => o.itl2 = iterations(v)?,
            "itl4" => o.itl4 = iterations(v)?,
            "maxord" => {
                if v != 1.0 && v != 2.0 {
                    return Err(bad("isn't an order of 1 or 2"));
                }
                o.maxord = v as usize;
            }
            "method=gear" => o.method = Method::Gear,
            "method=trap" | "method=trapezoidal" => o.method = Method::Trapezoidal,
            "temp" | "tnom" => {}
            _ if name.starts_with("method") => {
                return Err(bad("names no integration method (gear, trap)"));
            }
            _ => warnings.push(Error::Unsupported {
                line: 0,
                what: format!(".options {name}"),
                file: None,
            }),
        }
    }
    Ok((o, warnings))
}

/// The values a sweep takes: `start + k·step` for
/// `k = 0..=floor((stop − start)/step + 1e-9)`; a step of the wrong sign,
/// zero or not finite is `Error::Invalid`.
fn sweep_values(s: &DcSweep) -> Result<Vec<f64>, Error> {
    let span = (s.stop - s.start) / s.step;
    if !(span.is_finite() && span >= 0.0 && s.start.is_finite()) {
        return Err(Error::Invalid {
            element: s.what.clone(),
            message: format!(
                "a sweep from {} to {} by {} has no points",
                s.start, s.stop, s.step
            ),
        });
    }
    let count = (span + 1e-9).floor() as u64 + 1;
    Ok((0..count).map(|k| s.start + k as f64 * s.step).collect())
}

/// An AC sweep's frequencies: `Dec` and `Oct` from `start`, multiplying
/// by `10^(1/points)` (`2^(1/points)`) as `start·exp(k·ln(base)/points)`
/// while not above `stop·(1 + 1e-12)`; `Lin` `points` evenly from
/// `start` to `stop`. More than `cap` is `Error::CapExceeded`.
pub fn frequencies(s: &AcSweep, cap: u64) -> Result<Vec<f64>, Error> {
    let low = if s.scale == AcScale::Lin {
        0.0
    } else {
        f64::MIN_POSITIVE
    };
    if !(s.points >= 1 && s.start >= low && s.stop >= s.start && s.stop.is_finite()) {
        return Err(Error::Invalid {
            element: "ac".into(),
            message: format!(
                "{} points from {} to {} Hz is no sweep",
                s.points, s.start, s.stop
            ),
        });
    }
    let too_many = Error::CapExceeded {
        cap: "freq_points",
        limit: cap,
    };
    match s.scale {
        AcScale::Lin => {
            if s.points > cap {
                return Err(too_many);
            }
            if s.points == 1 {
                return Ok(vec![s.start]);
            }
            let d = (s.stop - s.start) / (s.points - 1) as f64;
            Ok((0..s.points).map(|k| s.start + k as f64 * d).collect())
        }
        AcScale::Dec | AcScale::Oct => {
            let base = ryu_math::ln(if s.scale == AcScale::Dec { 10.0 } else { 2.0 });
            let limit = s.stop * (1.0 + 1e-12);
            let mut out = Vec::new();
            for k in 0u64.. {
                let f = s.start * ryu_math::exp(k as f64 * base / s.points as f64);
                if f > limit {
                    break;
                }
                if out.len() as u64 == cap {
                    return Err(too_many);
                }
                out.push(f);
            }
            Ok(out)
        }
    }
}

fn check_tran(s: &TranSpec) -> Result<(), Error> {
    let ok = s.step.is_finite()
        && s.step > 0.0
        && s.stop.is_finite()
        && s.stop > 0.0
        && s.start >= 0.0
        && s.start < s.stop
        && s.max_step.is_none_or(|m| m.is_finite() && m > 0.0);
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid {
            element: "tran".into(),
            message: format!(
                "step {} stop {} start {} max step {:?} is no transient",
                s.step, s.stop, s.start, s.max_step
            ),
        })
    }
}

/// A swept source: its flat element and its device.
struct Swept {
    element: usize,
    device: usize,
}

impl Swept {
    fn find(flat: &Flat, devices: &[Box<dyn Device>], name: &str) -> Result<Swept, Error> {
        let undefined = || Error::Undefined {
            line: 0,
            what: "source",
            name: name.to_owned(),
            file: None,
        };
        let element = flat
            .elements
            .iter()
            .position(|e| {
                e.name.eq_ignore_ascii_case(name)
                    && matches!(e.kind, FlatKind::V { .. } | FlatKind::I { .. })
            })
            .ok_or_else(undefined)?;
        let device = devices
            .iter()
            .position(|d| d.name() == flat.elements[element].name)
            .ok_or_else(undefined)?;
        Ok(Swept { element, device })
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
    /// Whether each `Var` is a voltage (a node, or a device's internal
    /// node, `v(…)`) rather than a branch current: voltages converge
    /// within `vntol` and take gmin stepping's diagonal, currents within
    /// `abstol`.
    voltage: Vec<bool>,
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
        let voltage = built
            .unknowns
            .iter()
            .enumerate()
            .map(|(v, name)| v > 0 && (v <= nodes || name.starts_with("v(")))
            .collect();
        Engine {
            devices: built.devices,
            unknowns: built.unknowns,
            voltage,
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
                for v in 1..self.voltage.len() {
                    if self.voltage[v] {
                        self.matrix.add(v - 1, v - 1, s.gdiag);
                    }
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
                let tol = if self.voltage[v] { o.vntol } else { o.abstol };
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
                    if converged && let Some(d) = self.conv_test(s) {
                        converged = false;
                        device = Some(d);
                    }
                    if converged {
                        self.check_states(s)?;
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

    /// The first device, in element order, whose currents at the new
    /// solution don't match its linearisation's (`Device::conv_test`).
    fn conv_test(&self, s: &Step) -> Option<String> {
        let o = self.options;
        let ctx = Conv {
            x: &self.x,
            state0: &self.states[0],
            time: if s.mode == Mode::Tran { s.time } else { 0.0 },
            gmin: o.gmin,
            reltol: o.reltol,
            abstol: o.abstol,
            vntol: o.vntol,
        };
        self.devices
            .iter()
            .find(|d| !d.conv_test(&ctx))
            .map(|d| d.name().to_owned())
    }

    /// A converged point's states must be finite: a device that keeps a
    /// value that isn't (a behavioural source's expression at the
    /// solution) is `Error::Invalid` naming it. States are placed in
    /// device order, so the owner is found by counting.
    fn check_states(&self, s: &Step) -> Result<(), Error> {
        let Some(k) = self.states[0].iter().position(|v| !v.is_finite()) else {
            return Ok(());
        };
        let mut first = 0;
        let owner = self
            .devices
            .iter()
            .find(|d| {
                first += d.states();
                k < first
            })
            .map_or("?", |d| d.name());
        let at = if s.mode == Mode::Tran {
            format!(" at {:e} s", s.time)
        } else {
            String::new()
        };
        Err(Error::Invalid {
            element: owner.to_owned(),
            message: format!(
                "a value it computes is {} at the solution{at}",
                self.states[0][k]
            ),
        })
    }

    /// SPICE3's `CKTop`: Newton, then gmin stepping, then source
    /// stepping, each continuation recorded in the log; refused as
    /// `analysis` when all fail.
    fn operating_point(&mut self, mode: Mode, analysis: &'static str) -> Result<(), Error> {
        let start = self.log.iterations;
        let tried = self.log.continuations.len();
        self.hold_history();
        let plain = Step::new(mode, Init::Junction, self.options.itl1);
        let mut fail = match self.newton(&plain)? {
            Ok(()) => return Ok(()),
            Err(f) => f,
        };
        let mut device = fail.device.take();
        self.log.continuations.push("gmin".into());
        match self.gmin_stepping(mode)? {
            Ok(()) => return Ok(()),
            Err(f) => fail = f,
        }
        device = fail.device.take().or(device);
        self.log.continuations.push("source".into());
        match self.source_stepping(mode)? {
            Ok(()) => return Ok(()),
            Err(f) => fail = f,
        }
        Err(Error::NoConvergence {
            analysis,
            node: fail.node,
            device: fail.device.or(device),
            iterations: (self.log.iterations - start) as usize,
            continuations: self.log.continuations[tried..].to_vec(),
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

    /// A conductance of `gmin·10^k` on every node's diagonal for
    /// `k = 10, 9, …, 0`, each from the last solution, then a solve
    /// without it (SPICE3's gmin stepping).
    fn gmin_stepping(&mut self, mode: Mode) -> Result<Result<(), Failure>, Error> {
        let mut init = Init::Junction;
        for k in (0..=10).rev() {
            let mut g = self.options.gmin;
            for _ in 0..k {
                g *= 10.0;
            }
            let step = Step {
                gdiag: g,
                ..Step::new(mode, init, self.options.itl1)
            };
            if let Err(f) = self.newton(&step)? {
                return Ok(Err(f));
            }
            init = Init::Float;
        }
        self.newton(&Step::new(mode, Init::Float, self.options.itl1))
    }

    /// Every independent source scaled from 0 to 1: a step of 0.1,
    /// halved after a failure (from the last solution that converged)
    /// down to 1e-4, doubled after a success up to 0.1 (SPICE3's source
    /// stepping, simplified).
    fn source_stepping(&mut self, mode: Mode) -> Result<Result<(), Failure>, Error> {
        let itl1 = self.options.itl1;
        let at0 = Step {
            src_factor: 0.0,
            ..Step::new(mode, Init::Junction, itl1)
        };
        if let Err(f) = self.newton(&at0)? {
            return Ok(Err(f));
        }
        let mut factor: f64 = 0.0;
        let mut step: f64 = 0.1;
        let mut good = (self.x.clone(), self.states[0].clone());
        while factor < 1.0 {
            let next = (factor + step).min(1.0);
            let s = Step {
                src_factor: next,
                ..Step::new(mode, Init::Float, itl1)
            };
            match self.newton(&s)? {
                Ok(()) => {
                    factor = next;
                    good = (self.x.clone(), self.states[0].clone());
                    step = (step * 2.0).min(0.1);
                }
                Err(f) => {
                    self.x.copy_from_slice(&good.0);
                    self.states[0].copy_from_slice(&good.1);
                    step /= 2.0;
                    if step < 1e-4 {
                        return Ok(Err(f));
                    }
                }
            }
        }
        Ok(Ok(()))
    }

    /// The largest next step every device's truncation error allows.
    fn trunc(&self, deltas: &[f64; 4], integration: Integration) -> f64 {
        let s = &self.states;
        let ctx = Trunc {
            states: [&s[0], &s[1], &s[2], &s[3]],
            deltas: *deltas,
            integration,
            options: self.options,
        };
        self.devices
            .iter()
            .map(|d| d.trunc(&ctx))
            .fold(f64::INFINITY, f64::min)
    }

    /// Sets the swept source's DC value: its device built again with
    /// the value, on the same branch.
    fn set_source(&mut self, flat: &Flat, s: &Swept, value: f64) {
        let e = &flat.elements[s.element];
        let mut d: Box<dyn Device> = match &e.kind {
            FlatKind::V { p, n, src } => Box::new(Vsource::new(
                &e.name,
                *p,
                *n,
                &crate::circuit::SourceValues {
                    dc: value,
                    ..src.clone()
                },
            )),
            FlatKind::I { p, n, src } => Box::new(Isource::new(
                &e.name,
                *p,
                *n,
                &crate::circuit::SourceValues {
                    dc: value,
                    ..src.clone()
                },
            )),
            _ => unreachable!("Swept::find takes only sources"),
        };
        if let Some(b) = self.devices[s.device].branch() {
            d.set_branches(b);
        }
        self.devices[s.device] = d;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::passive::Resistor;

    /// A device that won't converge: until it has loaded `after` times
    /// (its count in its state), or with `needs_source` until it has
    /// seen its sources scaled below 1.
    struct Stubborn {
        after: f64,
        needs_source: bool,
        s: usize,
    }

    impl Device for Stubborn {
        fn name(&self) -> &str {
            "x1.stubborn"
        }

        fn states(&self) -> usize {
            1
        }

        fn set_states(&mut self, first: usize) {
            self.s = first;
        }

        fn load(&self, ctx: &mut Load) {
            if self.needs_source {
                if ctx.src_factor < 1.0 {
                    ctx.state0[self.s] = 1.0;
                }
                if ctx.state0[self.s] == 0.0 {
                    ctx.unconverged(self.name());
                }
            } else {
                ctx.state0[self.s] += 1.0;
                if ctx.state0[self.s] < self.after {
                    ctx.unconverged(self.name());
                }
            }
        }

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}
    }

    /// An operating point of a resistor and `stub`: the log, or the
    /// refusal.
    fn op_with(stub: Stubborn) -> Result<RunLog, Error> {
        let built = Built {
            devices: vec![
                Box::new(Resistor::new("r1", 1, 0, 1e3).unwrap()),
                Box::new(stub),
            ],
            unknowns: vec!["0".into(), "v(a)".into()],
            states: 1,
        };
        let (options, work) = (Options::default(), Work::default());
        let mut e = Engine::new(built, 1, &options, &work, 27.0);
        e.operating_point(Mode::Dc, "op").map(|()| e.log.clone())
    }

    /// A device's internal node (`v(<name>#…)`) is a voltage, like a
    /// node: it converges within `vntol` and takes gmin stepping's
    /// diagonal; a branch current doesn't.
    #[test]
    fn internal_nodes_are_voltages() {
        let built = Built {
            devices: vec![Box::new(Resistor::new("r1", 1, 0, 1e3).unwrap())],
            unknowns: vec![
                "0".into(),
                "v(a)".into(),
                "v(d1#internal)".into(),
                "i(v1)".into(),
            ],
            states: 0,
        };
        let (options, work) = (Options::default(), Work::default());
        let e = Engine::new(built, 1, &options, &work, 27.0);
        assert_eq!(e.voltage, [false, true, true, false]);
    }

    #[test]
    fn gmin_stepping_rescues_a_slow_operating_point() {
        let log = op_with(Stubborn {
            after: 150.0,
            needs_source: false,
            s: 0,
        })
        .unwrap();
        assert_eq!(log.continuations, ["gmin"]);
    }

    #[test]
    fn source_stepping_follows_gmin_stepping() {
        let log = op_with(Stubborn {
            after: 0.0,
            needs_source: true,
            s: 0,
        })
        .unwrap();
        assert_eq!(log.continuations, ["gmin", "source"]);
    }

    #[test]
    fn an_operating_point_that_never_converges_names_its_device() {
        let e = op_with(Stubborn {
            after: f64::INFINITY,
            needs_source: false,
            s: 0,
        })
        .unwrap_err();
        // itl1 each: plain Newton, gmin's first step, source's first.
        assert_eq!(
            e,
            Error::NoConvergence {
                analysis: "op",
                node: "v(a)".into(),
                device: Some("x1.stubborn".into()),
                iterations: 300,
                continuations: vec!["gmin".into(), "source".into()],
                time: None,
            }
        );
    }

    #[test]
    fn sweep_points_include_the_stop() {
        let s = DcSweep {
            what: "v1".into(),
            param: false,
            start: 0.0,
            stop: 1.0,
            step: 0.1,
            outer: None,
        };
        let v = sweep_values(&s).unwrap();
        assert_eq!(v.len(), 11);
        let down = DcSweep {
            start: 1.0,
            stop: -1.0,
            step: -0.5,
            ..s.clone()
        };
        assert_eq!(sweep_values(&down).unwrap(), [1.0, 0.5, 0.0, -0.5, -1.0]);
        let wrong = DcSweep { step: -0.1, ..s };
        assert!(matches!(sweep_values(&wrong), Err(Error::Invalid { .. })));
    }

    fn sweep(scale: AcScale, points: u64, start: f64, stop: f64) -> AcSweep {
        AcSweep {
            scale,
            points,
            start,
            stop,
        }
    }

    #[test]
    fn a_decade_sweep_includes_both_ends() {
        let f = frequencies(&sweep(AcScale::Dec, 10, 1.0, 1e3), 1000).unwrap();
        assert_eq!(f.len(), 31);
        assert_eq!(f[0], 1.0);
        assert!((f[30] - 1e3).abs() < 1e-9);
        let o = frequencies(&sweep(AcScale::Oct, 1, 1.0, 8.0), 1000).unwrap();
        assert_eq!(o.len(), 4);
    }

    #[test]
    fn a_linear_sweep_spaces_its_points_evenly() {
        let f = frequencies(&sweep(AcScale::Lin, 5, 0.0, 4.0), 1000).unwrap();
        assert_eq!(f, [0.0, 1.0, 2.0, 3.0, 4.0]);
        let one = frequencies(&sweep(AcScale::Lin, 1, 7.0, 9.0), 1000).unwrap();
        assert_eq!(one, [7.0]);
    }

    #[test]
    fn too_many_frequencies_pass_the_cap() {
        assert_eq!(
            frequencies(&sweep(AcScale::Dec, 100, 1.0, 1e6), 50),
            Err(Error::CapExceeded {
                cap: "freq_points",
                limit: 50
            })
        );
    }
    /// A device whose currents never match its linearisation: its
    /// convergence test keeps every operating point open and is the
    /// device the refusal names, though its voltages settle at once.
    struct Doubting;

    impl Device for Doubting {
        fn name(&self) -> &str {
            "x1.doubting"
        }

        fn load(&self, _ctx: &mut Load) {}

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}

        fn conv_test(&self, _ctx: &Conv) -> bool {
            false
        }
    }

    #[test]
    fn a_failing_current_test_keeps_newton_open_and_is_named() {
        let built = Built {
            devices: vec![
                Box::new(Resistor::new("r1", 1, 0, 1e3).unwrap()),
                Box::new(Doubting),
            ],
            unknowns: vec!["0".into(), "v(a)".into()],
            states: 0,
        };
        let (options, work) = (Options::default(), Work::default());
        let mut e = Engine::new(built, 1, &options, &work, 27.0);
        let err = e.operating_point(Mode::Dc, "op").unwrap_err();
        assert!(
            matches!(&err, Error::NoConvergence { device: Some(d), .. } if d == "x1.doubting"),
            "{err:?}"
        );
    }

    /// A device whose transient Newton fails at the first `fails` time
    /// points it is solved at, each recorded.
    struct Balky {
        fails: usize,
        times: std::sync::Arc<std::sync::Mutex<Vec<f64>>>,
    }

    impl Device for Balky {
        fn name(&self) -> &str {
            "x1.balky"
        }

        fn load(&self, ctx: &mut Load) {
            if ctx.mode != Mode::Tran {
                return;
            }
            let mut times = self.times.lock().unwrap();
            if times.last() != Some(&ctx.time) {
                times.push(ctx.time);
            }
            if times.len() <= self.fails {
                ctx.unconverged(self.name());
            }
        }

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}
    }

    /// A device whose truncation error allows any step at order 1 and
    /// exactly the present one at order 2, so order 2's trial always
    /// fails.
    struct Picky;

    impl Device for Picky {
        fn name(&self) -> &str {
            "x1.picky"
        }

        fn load(&self, _ctx: &mut Load) {}

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}

        fn trunc(&self, ctx: &Trunc) -> f64 {
            if ctx.integration.order == 1 {
                f64::INFINITY
            } else {
                ctx.deltas[0]
            }
        }
    }

    /// A transient of a resistor and `device`, 1 µs steps to 1 ms: the
    /// first step 1e-7, cut to 1e-8 for the first point; `delmin` 1e-17.
    fn tran_with(device: Box<dyn Device>) -> Result<Waveforms, Error> {
        let built = Built {
            devices: vec![Box::new(Resistor::new("r1", 1, 0, 1e3).unwrap()), device],
            unknowns: vec!["0".into(), "v(a)".into()],
            states: 0,
        };
        let (options, work) = (Options::default(), Work::default());
        let mut e = Engine::new(built, 1, &options, &work, 27.0);
        let spec = TranSpec {
            step: 1e-6,
            stop: 1e-3,
            start: 0.0,
            max_step: None,
            uic: false,
        };
        transient(&mut e, &spec, &work, None).map(|(w, _)| w)
    }

    /// A first step whose Newton fails is retried at an eighth, once:
    /// the breakpoint's and the first step's cuts are made once per
    /// accepted point, as ngspice's `resume` makes them, not again for
    /// the retry (which would make it an eightieth).
    #[test]
    fn a_failed_first_step_is_retried_at_an_eighth() {
        let times = std::sync::Arc::default();
        let w = tran_with(Box::new(Balky {
            fails: 1,
            times: std::sync::Arc::clone(&times),
        }))
        .unwrap();
        let times = times.lock().unwrap();
        assert!((times[0] - 1e-8).abs() < 1e-20, "{times:?}");
        assert!((times[1] - 1e-8 / 8.0).abs() < 1e-20, "{times:?}");
        assert_eq!(w.x[1], times[1]);
    }

    /// The last try is at `delmin` itself (1e-17 here), then the step is
    /// refused as too small.
    #[test]
    fn the_last_try_is_at_delmin() {
        let times = std::sync::Arc::default();
        let err = tran_with(Box::new(Balky {
            fails: usize::MAX,
            times: std::sync::Arc::clone(&times),
        }))
        .unwrap_err();
        assert!(
            matches!(&err, Error::TimestepTooSmall { device: Some(d), .. } if d == "x1.balky"),
            "{err:?}"
        );
        let last = *times.lock().unwrap().last().unwrap();
        assert!((last - 1e-17).abs() < 1e-26, "{last:e}");
    }

    /// When order 2's trial allows no more than 1.05 of the step, the
    /// order stays 1 and the next step is the trial's (ngspice's
    /// `CKTdelta = newdelta` after the trial), not order 1's doubling:
    /// after the first point, 1e-8 apart.
    #[test]
    fn a_failed_order_trial_sets_the_next_step() {
        let w = tran_with(Box::new(Picky)).unwrap();
        for k in 1..8 {
            let t = k as f64 * 1e-8;
            assert!((w.x[k] - t).abs() < 1e-12 * t, "point {k}: {:e}", w.x[k]);
        }
    }

    /// A device with breakpoints whose truncation error steers the run to
    /// land a point exactly on `target`, a time that isn't one: order 2's
    /// steps double until about twenty are left, then divide what is left
    /// evenly. Each time point solved, with its order, is recorded.
    struct Steering {
        breaks: Vec<f64>,
        target: f64,
        now: std::sync::Mutex<f64>,
        solved: std::sync::Arc<std::sync::Mutex<Vec<(f64, usize)>>>,
    }

    impl Device for Steering {
        fn name(&self) -> &str {
            "x1.steering"
        }

        fn load(&self, ctx: &mut Load) {
            if ctx.mode != Mode::Tran {
                return;
            }
            *self.now.lock().unwrap() = ctx.time;
            let mut solved = self.solved.lock().unwrap();
            if solved.last().map(|s| s.0) != Some(ctx.time) {
                solved.push((ctx.time, ctx.integration.order));
            }
        }

        fn ac_load(&self, _ctx: &mut crate::core::AcLoad) {}

        fn breakpoints(&self, _tstep: f64, _tstop: f64, out: &mut Vec<f64>) {
            out.extend(&self.breaks);
        }

        fn trunc(&self, ctx: &Trunc) -> f64 {
            let left = self.target - *self.now.lock().unwrap();
            let steps = (left / ctx.deltas[0] - 1e-6).ceil();
            if left <= 0.0 || steps > 20.0 {
                f64::INFINITY
            } else {
                left / steps
            }
        }
    }

    /// `tran_with` steered to `target`, with every time point solved.
    fn steered(breaks: &[f64], target: f64) -> (Waveforms, Vec<(f64, usize)>) {
        let solved = std::sync::Arc::default();
        let w = tran_with(Box::new(Steering {
            breaks: breaks.to_vec(),
            target,
            now: std::sync::Mutex::new(0.0),
            solved: std::sync::Arc::clone(&solved),
        }))
        .unwrap();
        let solved = solved.lock().unwrap().clone();
        (w, solved)
    }

    /// `tran_with`'s `delmin`: 1e-11 of its longest step, 1 µs.
    const DELMIN: f64 = 1e-17;

    /// A point that ends within `delmin` short of a breakpoint is at it
    /// (#1829; ngspice 44.2's `breaks[0] - time <= delmin` at `resume`):
    /// the next step is order 1 and a tenth of the lesser of the step
    /// saved and the gap to the next breakpoint, and the breakpoint is no
    /// time point of its own.
    #[test]
    fn a_point_within_delmin_of_a_breakpoint_is_at_it() {
        let (bp, next) = (1e-4, 1.02e-4);
        let (w, solved) = steered(&[bp, next], bp - DELMIN / 2.0);
        let k = w.x.iter().position(|t| *t > bp - 1e-9).unwrap();
        let short = bp - w.x[k];
        assert!(short > 0.0 && short < DELMIN, "{short:e} short");
        // Order 2 up to the point, so order 1 after it is the rule's.
        let i = solved.iter().position(|s| s.0 == w.x[k]).unwrap();
        assert_eq!((solved[i].1, solved[i + 1].1), (2, 1));
        // No landing yet, so the step saved is the first, a fiftieth of
        // the 1 ms stop.
        let cut = 0.1 * f64::min(1e-3 / 50.0, next - bp);
        let step = w.x[k + 1] - w.x[k];
        assert!((step - cut).abs() < 1e-6 * cut, "{step:e}, not {cut:e}");
        assert!(!w.x.contains(&bp), "the breakpoint is passed by");
        assert!(w.x.contains(&next), "the next is landed on");
    }

    /// The same short of the stop isn't at it: one more point lands on
    /// the stop exactly.
    #[test]
    fn a_point_within_delmin_of_the_stop_still_lands_on_it() {
        let stop = 1e-3;
        let (w, _) = steered(&[], stop - DELMIN / 2.0);
        let [.., before, last] = w.x.as_slice() else {
            panic!("{:?}", w.x);
        };
        let short = stop - before;
        assert!(short > 0.0 && short < DELMIN, "{short:e} short");
        assert_eq!(*last, stop);
    }

    /// A linear circuit's devices keep the default test: its operating
    /// point takes the iterations it took before the test existed.
    #[test]
    fn linear_devices_pass_the_current_test() {
        let log = op_with(Stubborn {
            after: 0.0,
            needs_source: false,
            s: 0,
        })
        .unwrap();
        assert!(log.continuations.is_empty());
    }
}
