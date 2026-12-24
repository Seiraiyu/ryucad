//! Running a testbench (design 1144, 12.C): its circuit's text parsed by
//! `ryu-spice` with the circuit's files as its includes, flattened within
//! the testbench's caps, and each analysis run in the order written, a
//! step of the session's job each, so a cancel stops between analyses
//! and, through the engine's flag, within one. The engine's refusals are
//! ryueda's (`refusal`), naming the project's nets, parts and files; what
//! the engine reads but doesn't simulate, model parameters no device
//! reads and parts left out are warnings beside the answer.
//!
//! A run the engine refuses isn't the request's refusal: the answer
//! holds the analyses that ran and a `sim_failed` finding naming the
//! refusal, as a measure outside its limits is a `sim_measure` one
//! (`finding`). Only a testbench or design that makes no circuit (a net
//! it no longer has, a model file gone) refuses the request.
//!
//! A run writes nothing to the project. `sim netlist` answers the text a
//! run would run, its includes made absolute.

use super::bench::{AnalysisKind, Bench, Caps};
use super::cache::{self, Cached, Disk, Memo};
use super::circuit::{self, Built, Vector};
use super::finding;
use super::measure::{self, Data, Outcome};
use super::refusal::refusal;
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::netlist::Netlist;
use crate::project::Project;
use crate::session::Session;
use ryu_session::job::{Job, Phase};
use ryu_spice::analysis::Waveforms;
use ryu_spice::core::{Limits, Work};
use ryu_spice::netlist::{Circuit, Model, ParseOptions, parse};
use ryu_spice::sim::Simulator;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The engine's caps, each the testbench's or the default.
pub fn limits(caps: Option<&Caps>) -> Limits {
    let d = Limits::default();
    let c = caps.copied().unwrap_or_default();
    Limits {
        time_points: c.time_points.unwrap_or(d.time_points),
        freq_points: c.freq_points.unwrap_or(d.freq_points),
        sweep_points: c.sweep_points.unwrap_or(d.sweep_points),
        elements: c.elements.unwrap_or(d.elements),
    }
}

/// A run's waveforms, one per analysis that ran, in order; its warnings;
/// and the engine's refusal, when it refused.
#[derive(Debug)]
pub struct Ran {
    pub waves: Vec<Waveforms>,
    pub warnings: Vec<Fault>,
    pub failed: Option<Failure>,
    /// One per wave: for a transient with `stop: "auto"` (22.E), the time
    /// it stopped at and whether its probes had settled there (else it
    /// ran to its `max`).
    pub stops: Vec<Option<(f64, bool)>>,
}

/// The engine's refusal of a run: the analysis it was running (none for
/// a refusal of the text or its flattening) and the refusal.
#[derive(Debug)]
pub struct Failure {
    pub analysis: Option<Id>,
    pub error: Error,
}

/// Every `.model` card the text and its files define, subcircuits'
/// included.
fn models(c: &Circuit) -> Vec<&Model> {
    fn walk<'a>(
        models: &'a [Model],
        subckts: &'a [ryu_spice::netlist::Subckt],
        out: &mut Vec<&'a Model>,
    ) {
        out.extend(models);
        for s in subckts {
            walk(&s.models, &s.subckts, out);
        }
    }
    let mut out = Vec::new();
    walk(&c.models, &c.subckts, &mut out);
    out
}

/// Warnings for model cards' parameters no device reads (a vendor's
/// `kf`, `af`): `sim_model_unsupported`, naming the card, its file and
/// line, and the parameters a run ignores.
pub fn unused_params(c: &Circuit, sim: &str, built: &Built) -> Vec<Fault> {
    let mut out = Vec::new();
    for m in models(c) {
        let level = m
            .params
            .iter()
            .find(|(k, _)| k == "level")
            .and_then(|(_, v)| match v {
                ryu_spice::expr::Expr::Num(x) => Some(*x as u32),
                _ => None,
            })
            .unwrap_or(1);
        let Some(known) = ryu_spice::dev::known_params(&m.kind, level) else {
            continue;
        };
        let unused: Vec<&str> = m
            .params
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| known.binary_search(k).is_err())
            .collect();
        if unused.is_empty() {
            continue;
        }
        let mut f = Fault::warning(
            Code::SimModelUnsupported,
            format!(
                "testbench {sim}: model {} doesn't use {}, which the run ignores",
                m.name,
                unused.join(", ")
            ),
        )
        .with("name", &m.name)
        .with("kind", &m.kind)
        .with("line", m.line)
        .with("params", &unused)
        .with("sim", sim);
        if let Some(file) = &m.file {
            f = f.with("file", built.names.file(file));
        }
        out.push(f);
    }
    out
}

/// Runs `built`, testbench `sim`'s circuit, within `limits`: each
/// analysis a step of `job` (phase `simulate`), the engine stopping at
/// the job's cancel. The engine's refusals are in the answer
/// ([`Ran::failed`]); only a cancel refuses.
pub fn simulate(built: &Built, sim: &str, limits: Limits, job: &Job) -> Result<Ran> {
    simulate_bench(None, built, sim, limits, job)
}

/// [`simulate`], testbench `b`'s transients with `stop: "auto"` stopped
/// by [`super::settle::Settle`] (22.E).
pub fn simulate_bench(
    b: Option<&Bench>,
    built: &Built,
    sim: &str,
    limits: Limits,
    job: &Job,
) -> Result<Ran> {
    let text = built.text();
    let include =
        |path: &str, _section: Option<&str>| built.includes.get(path).map(|f| f.bytes.to_vec());
    let refused =
        |e: &ryu_spice::Error, analysis: Option<&Id>, warnings: Vec<Fault>, waves, stops| Ran {
            waves,
            warnings,
            stops,
            failed: Some(Failure {
                analysis: analysis.cloned(),
                error: refusal(e, sim, &built.names),
            }),
        };
    let c = match parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &include,
        },
    ) {
        Ok(c) => c,
        Err(e) => return Ok(refused(&e, None, Vec::new(), Vec::new(), Vec::new())),
    };
    let s = match Simulator::from_circuit_capped(&c, &limits) {
        Ok(s) => s,
        Err(e) => return Ok(refused(&e, None, Vec::new(), Vec::new(), Vec::new())),
    };
    let mut warnings: Vec<Fault> = c
        .warnings
        .iter()
        .chain(&s.flat().warnings)
        .map(|e| Fault {
            severity: Severity::Warning,
            error: refusal(e, sim, &built.names),
        })
        .collect();
    warnings.extend(unused_params(&c, sim, built));
    let stage = job.begin(Phase::Simulate, "analyses", c.analyses.len());
    let mut waves = Vec::new();
    let mut stops = Vec::new();
    for (k, (a, _line)) in c.analyses.iter().enumerate() {
        let aid = built.analyses.get(k);
        let id = aid.map_or("", Id::as_str);
        stage.step(|| format!("{sim}/{id}"))?;
        let work = Work {
            limits,
            cancel: job.kernel_cancel(),
        };
        let auto = b.filter(|b| {
            aid.and_then(|i| b.analysis(i)).is_some_and(|x| {
                x.kind == AnalysisKind::Tran && x.stop.as_deref() == Some(super::bench::AUTO)
            })
        });
        let result = match (a, aid, auto) {
            (ryu_spice::analysis::Analysis::Tran(spec), Some(aid), Some(b)) => {
                let mut rule = super::settle::Settle {
                    b,
                    built,
                    analysis: aid.clone(),
                };
                s.tran_until(spec, &work, &mut rule).map(|(w, at)| {
                    stops.push(Some(match at {
                        Some(t) => (t, true),
                        None => (spec.stop, false),
                    }));
                    w
                })
            }
            _ => s.run(a, &work).inspect(|_| stops.push(None)),
        };
        match result {
            Ok(w) => waves.push(w),
            Err(ryu_spice::Error::Cancelled) => {
                job.check()?;
                return Err(Error::new(
                    Code::Cancelled,
                    format!("testbench {sim} was cancelled"),
                ));
            }
            Err(e) => return Ok(refused(&e, aid, warnings, waves, stops)),
        }
    }
    Ok(Ran {
        waves,
        warnings,
        failed: None,
        stops,
    })
}

/// A probe's vector in a run's waveforms, typed: reals, or complex
/// values for an AC sweep; zeros for the ground net.
pub fn data(w: &Waveforms, v: &Vector) -> Data {
    let n = w.x.len().max(1);
    let ac = !w.complex.is_empty();
    match v {
        Vector::Ground if ac => Data::Complex(vec![ryu_spice::core::C64 { re: 0.0, im: 0.0 }; n]),
        Vector::Ground => Data::Real(vec![0.0; n]),
        Vector::Named(name) => match w.complex(name) {
            Some(c) => Data::Complex(c.to_vec()),
            None => Data::Real(w.real(name).unwrap_or(&[]).to_vec()),
        },
    }
}

/// Each measure of `b` judged against the run: computed from its
/// analysis's waveforms when that analysis ran, rounded, and its limits
/// applied.
pub fn outcomes(b: &Bench, built: &Built, ran: &Ran) -> Vec<Outcome> {
    let probe = |w: &Waveforms, id: &Id| {
        built
            .probes
            .iter()
            .find(|(p, _)| p == id)
            .map(|(_, v)| data(w, v))
    };
    b.measures
        .iter()
        .map(|m| {
            let w = built
                .analyses
                .iter()
                .position(|a| *a == m.analysis)
                .and_then(|k| ran.waves.get(k));
            let computed = w.map(|w| {
                let of = probe(w, &m.of).ok_or_else(|| measure::Unmeasured {
                    reason: "bad_value",
                    message: format!("no probe {}", m.of),
                })?;
                let r = m.reference.as_ref().and_then(|r| probe(w, r));
                measure::compute(b, m, &w.x, &of, r.as_ref())
            });
            measure::judge(m, computed)
        })
        .collect()
}

/// A probe's values in a run's waveforms: reals, or for an AC sweep the
/// real and imaginary parts.
pub(crate) fn probe_values(w: &Waveforms, v: &Vector) -> Value {
    let n = w.x.len().max(1);
    match v {
        Vector::Ground if w.complex.is_empty() => json!(vec![0.0; n]),
        Vector::Ground => json!({"re": vec![0.0; n], "im": vec![0.0; n]}),
        Vector::Named(name) => {
            if let Some(c) = w.complex(name) {
                json!({
                    "re": c.iter().map(|x| x.re).collect::<Vec<_>>(),
                    "im": c.iter().map(|x| x.im).collect::<Vec<_>>(),
                })
            } else {
                json!(w.real(name).unwrap_or(&[]))
            }
        }
    }
}

/// What a run's answer holds beside its measures and findings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    /// Measures and verdicts only: no sweep values or probes' vectors, no
    /// parts lists and no warnings.
    pub brief: bool,
    /// Each analysis's CSV, JSON and plot's SVG as `files` (`--out`).
    pub files: bool,
    /// For each failing timing measure, a verified E24 value for its
    /// net's one resistor or capacitor (22.E).
    pub suggest: bool,
}

/// A run's answer: per analysis that ran its points, scale, probes'
/// vectors and log; each measure's value, verdict and finding; the
/// findings (`sim_failed`, `sim_measure`, `sim_model_missing`) as
/// `erc.json` configures them, and whether the testbench `passed` (no
/// error left unwaived); every part reached with how it simulates
/// (`parts`), and those inferred, excluded and left out; the other
/// warnings.
pub fn answer(p: &Project, id: &Id, b: &Bench, built: &Built, ran: &Ran, ask: Ask) -> Value {
    let analyses: Vec<Value> = built
        .analyses
        .iter()
        .zip(&ran.waves)
        .enumerate()
        .map(|(k, (aid, w))| {
            let kind = b.analysis(aid).map(|a| a.kind);
            let mut a = json!({
                "id": aid,
                "kind": kind,
                "scale": if kind == Some(AnalysisKind::Op) { "" } else { w.scale.as_str() },
                "points": w.x.len().max(usize::from(kind == Some(AnalysisKind::Op))),
                "log": {
                    "iterations": w.log.iterations,
                    "continuations": w.log.continuations,
                    "accepted": w.log.accepted,
                    "rejected": w.log.rejected,
                },
            });
            // An automatic stop, said even when brief (22.E).
            if let Some(Some((t, settled))) = ran.stops.get(k) {
                a["stopped_at"] = json!(t);
                a["stopped"] = json!(if *settled { "settled" } else { "max" });
            }
            if !ask.brief {
                let probes: serde_json::Map<String, Value> = built
                    .probes
                    .iter()
                    .map(|(pid, v)| (pid.to_string(), probe_values(w, v)))
                    .collect();
                a["x"] = json!(w.x);
                a["probes"] = json!(probes);
            }
            a
        })
        .collect();
    let mut outcomes = outcomes(b, built, ran);
    let mut found = Vec::new();
    if let Some(f) = &ran.failed {
        found.push(finding::failed(id, b, f.analysis.as_ref(), &f.error));
    }
    found.extend(outcomes.iter().filter_map(|o| finding::measure(id, b, o)));
    found.extend(
        built
            .warnings
            .iter()
            .filter_map(|w| finding::missing(id, b, w)),
    );
    let findings = finding::configured(p, found, &mut outcomes);
    // A transient that reached its max unsettled (22.E).
    let unsettled: Vec<Error> = built
        .analyses
        .iter()
        .zip(&ran.stops)
        .filter_map(|(aid, s)| match s {
            Some((t, false)) => Some(
                Error::new(
                    Code::SimUnsettled,
                    format!(
                        "testbench {id}: {aid} reached its max {t:e} s before its probes settled and its measures had values"
                    ),
                )
                .with("sim", id)
                .with("analysis", aid)
                .with("max", t),
            ),
            _ => None,
        })
        .collect();
    // Parts left out are findings; the other warnings stay warnings.
    let warnings: Vec<&Error> = built
        .warnings
        .iter()
        .chain(&ran.warnings)
        .map(|f| &f.error)
        .filter(|e| e.code != Code::SimModelMissing)
        .chain(&unsettled)
        .collect();
    let mut out = json!({
        "sim": id, "name": b.name, "design": b.design,
        "analyses": analyses,
        "measures": outcomes,
        "findings": findings,
        "parts": built.parts,
        "inferred": built.inferred, "excluded": built.excluded, "missing": built.missing,
        "warnings": warnings,
        "revision": p.revision,
    });
    // A tie changes the circuit, so it is answered even when brief.
    if !built.ties.is_empty() {
        out["ties"] = json!(built.ties);
    }
    if let (Some(o), Value::Object(s)) = (out.as_object_mut(), finding::summary(&findings)) {
        o.extend(s);
    }
    if ask.brief {
        // Brief means the verdicts alone (round sim-2): no parts lists
        // and no warnings beside the measures, the findings and whether
        // it passed.
        if let Some(o) = out.as_object_mut() {
            for k in ["parts", "inferred", "excluded", "missing", "warnings"] {
                o.remove(k);
            }
        }
    }
    if ask.files {
        out["files"] = json!(super::files::files(id, b, built, ran));
    }
    out
}

/// Testbench `text` (by ID or name), judged, with its circuit built from
/// `n`, its design's netlist (`None`: flattened here).
fn built(
    p: &Project,
    text: &str,
    n: Option<&Netlist>,
    values: &std::collections::BTreeMap<String, String>,
) -> Result<(Id, Bench, Built)> {
    let id = super::benchcmd::find(p, text)?;
    let b = super::benchcmd::read(p, &id)?.clone();
    super::benchcmd::judged(p, &id, &b)?;
    let flat;
    let n = match n {
        Some(n) => n,
        None => {
            flat = crate::netlist::flatten(p, &b.design)?;
            &flat
        }
    };
    let c = circuit::build_with(p, n, &id, &b, values)?;
    Ok((id, b, c))
}

/// A testbench run: the testbench, its circuit, its key, the run, and
/// where the run came from when the engine didn't make it now.
pub struct Run {
    pub id: Id,
    pub bench: Bench,
    pub built: Built,
    pub key: String,
    pub ran: Arc<Ran>,
    pub cached: Option<Cached>,
}

impl Run {
    /// Its answer ([`answer`]), with its key.
    pub fn answer(&self, p: &Project, ask: Ask) -> Value {
        let mut v = answer(p, &self.id, &self.bench, &self.built, &self.ran, ask);
        v["key"] = json!(self.key);
        v
    }
}

/// Testbench `text` (by ID or name) of `p` run, its circuit built from
/// `n`, its design's netlist (`None`: flattened here): from `memo` or
/// the disk cache when either holds its key ([`cache::key`]; the
/// testbench's text is its canonical form, as every write writes its
/// file), else by the engine, kept in both.
pub fn ran(
    p: &Project,
    text: &str,
    n: Option<&Netlist>,
    memo: &mut Memo,
    job: &Job,
) -> Result<Run> {
    ran_with(p, text, n, &std::collections::BTreeMap::new(), memo, job)
}

/// [`ran`], built-in parts' values overridden by `values` (flat
/// reference to value text; `--suggest`, 22.E), through the same caches.
pub fn ran_with(
    p: &Project,
    text: &str,
    n: Option<&Netlist>,
    values: &std::collections::BTreeMap<String, String>,
    memo: &mut Memo,
    job: &Job,
) -> Result<Run> {
    ran_or_cached(p, text, n, values, memo, job, false)
        .map(|r| r.expect("a run that may run always answers"))
}

/// [`ran_with`], or with `only_cached` the cached run alone, none when
/// none is cached.
fn ran_or_cached(
    p: &Project,
    text: &str,
    n: Option<&Netlist>,
    values: &std::collections::BTreeMap<String, String>,
    memo: &mut Memo,
    job: &Job,
    only_cached: bool,
) -> Result<Option<Run>> {
    let (id, bench, built) = built(p, text, n, values)?;
    let limits = limits(bench.limits.as_ref());
    let auto = bench
        .analyses
        .iter()
        .any(|a| a.stop.as_deref() == Some(super::bench::AUTO));
    let key = cache::key(
        &crate::doc::to_string(&bench, super::bench::KIND, super::bench::FORMAT),
        &built,
        &limits,
        auto,
    );
    let disk = Disk::open();
    let (ran, cached) = match only_cached {
        false => cache::cached(memo, disk.as_ref(), &key, || {
            simulate_bench(Some(&bench), &built, id.as_str(), limits, job)
        })?,
        true => match cache::peek(memo, disk.as_ref(), &key) {
            Some((r, c)) => (r, Some(c)),
            None => return Ok(None),
        },
    };
    Ok(Some(Run {
        id,
        bench,
        built,
        key,
        ran,
        cached,
    }))
}

/// Testbench `sim`'s run when a cache holds it at the working files
/// (ryueda 22.F), never running it: none when it would have to run.
pub fn cached_in(session: &mut Session, sim: &str) -> Result<Option<Run>> {
    let p = session.project();
    let id = super::benchcmd::find(p, sim)?;
    let design = super::benchcmd::read(p, &id)?.design.clone();
    let n = session.netlist(&design)?;
    let mut memo = std::mem::take(&mut session.sims);
    let r = ran_or_cached(
        session.project(),
        id.as_str(),
        Some(&n),
        &std::collections::BTreeMap::new(),
        &mut memo,
        &Job::default(),
        true,
    );
    session.sims = memo;
    r
}

/// Testbench `sim` of the working files run through the session's
/// caches ([`ran`]), its design's netlist the session's.
pub fn run_in(session: &mut Session, sim: &str, job: &Job) -> Result<Run> {
    let p = session.project();
    let id = super::benchcmd::find(p, sim)?;
    let design = super::benchcmd::read(p, &id)?.design.clone();
    let n = session.netlist(&design)?;
    let mut memo = std::mem::take(&mut session.sims);
    let r = ran(session.project(), id.as_str(), Some(&n), &mut memo, job);
    session.sims = memo;
    r
}

/// `sim.run`: testbench `sim` run in the working files, its answer with
/// its key, and where the run came from.
pub fn run(
    session: &mut Session,
    sim: &str,
    ask: Ask,
    job: &Job,
) -> Result<(Value, Option<Cached>)> {
    let r = run_in(session, sim, job)?;
    let mut v = r.answer(session.project(), ask);
    if ask.suggest {
        let n = session.netlist(&r.bench.design)?;
        let mut memo = std::mem::take(&mut session.sims);
        let s = suggestions(session.project(), &n, &r, &mut memo, job, &mut v);
        session.sims = memo;
        s?;
    }
    Ok((v, r.cached))
}

/// Each failing timing measure's `suggest` (22.E): see `suggest`.
fn suggestions(
    p: &Project,
    n: &Netlist,
    r: &Run,
    memo: &mut Memo,
    job: &Job,
    out: &mut Value,
) -> Result<()> {
    let outcomes = outcomes(&r.bench, &r.built, &r.ran);
    for (k, o) in outcomes.iter().enumerate() {
        let m = &r.bench.measures[k];
        if !super::suggest::timing(m.what)
            || !matches!(
                o.verdict,
                measure::Verdict::Fail | measure::Verdict::Unmeasured
            )
        {
            continue;
        }
        out["measures"][k]["suggest"] = suggest_one(p, n, r, k, o, memo, job)?;
    }
    Ok(())
}

fn suggest_one(
    p: &Project,
    n: &Netlist,
    r: &Run,
    k: usize,
    o: &Outcome,
    memo: &mut Memo,
    job: &Job,
) -> Result<Value> {
    use super::suggest::*;
    let m = &r.bench.measures[k];
    let Some(down) = down(o) else {
        return Ok(none("no_direction"));
    };
    let Some(net) = r.bench.probe(&m.of).and_then(|pr| pr.net.as_deref()) else {
        return Ok(none("not_a_net_probe"));
    };
    // By ID, else by name, as the circuit reads it.
    let local = match crate::netref::Index::of(n).find(net) {
        Ok(Some(x)) => x.local.clone(),
        _ => crate::board::occ::local(&r.bench.design, net),
    };
    let Some(i) = n
        .nets
        .iter()
        .position(|x| crate::board::occ::local(&r.bench.design, &x.id) == local)
    else {
        return Ok(none("not_a_design_net"));
    };
    let (part, kind, value) = match part_for(&r.built.parts, n, i) {
        Ok(x) => x,
        Err(why) => return Ok(none(why)),
    };
    let dim = if kind == "r" {
        ryu_doc::units::Dim::RESISTANCE
    } else {
        ryu_doc::units::Dim::CAPACITANCE
    };
    let Some(now) = super::value::read(&value, dim)
        .and_then(|d| format!("{}e{}", d.mantissa(), d.exp()).parse::<f64>().ok())
    else {
        return Ok(none("bad_value"));
    };
    let steps = ladder(now, down);
    let mut runs = 0;
    let mut trial = |text: &str, runs: &mut usize| -> Result<Outcome> {
        *runs += 1;
        let values = std::collections::BTreeMap::from([(part.clone(), text.to_owned())]);
        let again = ran_with(p, r.id.as_str(), Some(n), &values, memo, job)?;
        Ok(outcomes(&again.bench, &again.built, &again.ran).swap_remove(k))
    };
    // The farthest first: if two decades don't pass, nothing nearer does.
    let Some(last) = steps.last() else {
        return Ok(none("no_value_within_two_decades"));
    };
    let far = trial(&last.1, &mut runs)?;
    if far.verdict != measure::Verdict::Pass {
        return Ok(none("no_value_within_two_decades"));
    }
    // The nearest passing: `lo` fails or is now, `hi` passes.
    let (mut lo, mut hi, mut best) = (None::<usize>, steps.len() - 1, far);
    while hi > lo.map_or(0, |l| l + 1) && runs < RUNS {
        let mid = (lo.map_or(0, |l| l + 1) + hi - 1) / 2;
        let o = trial(&steps[mid].1, &mut runs)?;
        if o.verdict == measure::Verdict::Pass {
            hi = mid;
            best = o;
        } else {
            lo = Some(mid);
        }
    }
    Ok(found(
        &part,
        &steps[hi].1,
        best.value.unwrap_or(f64::NAN),
        runs,
    ))
}

/// A run as `check` lists it (12.C): the testbench, its design and key,
/// whether it passed, its unwaived errors and warnings, its waived
/// findings, and its findings.
pub fn summary(p: &Project, r: &Run) -> Value {
    let a = r.answer(
        p,
        Ask {
            brief: true,
            files: false,
            suggest: false,
        },
    );
    json!({
        "sim": a["sim"], "name": a["name"], "design": a["design"], "key": a["key"],
        "passed": a["passed"], "errors": a["errors"],
        "warnings": finding::warnings(&a["findings"]), "waived": a["waived"],
        "findings": a["findings"],
    })
}

/// The errors a `check` entry of a testbench counts: its run's unwaived
/// errors, or one when it didn't run.
pub fn errors(entry: &Value) -> u64 {
    match entry.get("error") {
        Some(_) => 1,
        None => entry["errors"].as_u64().unwrap_or(0),
    }
}

/// Every testbench of `p`, in ID order, run ([`ran`]) through `memo`,
/// each design's netlist from `nets` when it flattened: each as
/// [`summary`] gives it, or `{sim, design, error}` for one that makes no
/// circuit. A cancel stops them all.
fn section(
    p: &Project,
    nets: &BTreeMap<Id, Arc<Netlist>>,
    memo: &mut Memo,
    job: &Job,
) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for (id, l) in &p.sims {
        let b = match &l.item {
            Ok(b) => b,
            Err(e) => {
                out.push(json!({"sim": id, "error": e}));
                continue;
            }
        };
        let n = nets.get(&b.design).map(|n| &**n);
        match ran(p, id.as_str(), n, memo, job) {
            Ok(r) => out.push(summary(p, &r)),
            Err(e) if e.code == Code::Cancelled => return Err(e),
            Err(e) => out.push(json!({"sim": id, "design": b.design, "error": e})),
        }
    }
    Ok(out)
}

/// The designs `p`'s testbenches run on.
fn designs(p: &Project) -> std::collections::BTreeSet<Id> {
    p.sims
        .values()
        .filter_map(|l| l.item.as_ref().ok())
        .map(|b| b.design.clone())
        .collect()
}

/// Every testbench of the working files run through the session's
/// caches and netlists ([`section`]): `check --sims`.
pub fn all(session: &mut Session, job: &Job) -> Result<Vec<Value>> {
    let mut nets = BTreeMap::new();
    for d in designs(session.project()) {
        if let Ok(n) = session.netlist(&d) {
            nets.insert(d, n);
        }
    }
    let mut memo = std::mem::take(&mut session.sims);
    let out = section(session.project(), &nets, &mut memo, job);
    session.sims = memo;
    out
}

/// Every testbench of `p` (a revision's) run through the disk cache
/// alone ([`section`]): `check --sims --rev`.
pub fn all_in(p: &Project, job: &Job) -> Result<Vec<Value>> {
    let nets = designs(p)
        .into_iter()
        .filter_map(|d| {
            let n = crate::netlist::flatten(p, &d).ok()?;
            Some((d, Arc::new(n)))
        })
        .collect();
    section(p, &nets, &mut Memo::new(), job)
}

/// What stops a release (12.C, Q3): each testbench of `design` (every
/// testbench, for `None`) that reads, run through the session's caches,
/// gives its unwaived `sim_measure` and `sim_failed` errors as findings,
/// or its refusal when it makes no circuit; each with the testbench's
/// design. A cancel stops them all.
pub fn blocking(session: &mut Session, design: Option<&Id>, job: &Job) -> Result<Vec<(Id, Value)>> {
    let benches: Vec<(Id, Id)> = session
        .project()
        .sims
        .iter()
        .filter_map(|(id, l)| Some((id.clone(), l.item.as_ref().ok()?.design.clone())))
        .filter(|(_, d)| design.is_none_or(|x| x == d))
        .collect();
    let mut out = Vec::new();
    for (id, d) in benches {
        match run_in(session, id.as_str(), job) {
            Ok(r) => {
                let a = r.answer(
                    session.project(),
                    Ask {
                        brief: true,
                        files: false,
                        suggest: false,
                    },
                );
                for f in a["findings"].as_array().into_iter().flatten() {
                    let stops = matches!(f["code"].as_str(), Some("sim_measure" | "sim_failed"))
                        && f["severity"] == "error"
                        && f.get("waived").is_none();
                    if stops {
                        out.push((d.clone(), f.clone()));
                    }
                }
            }
            Err(e) if e.code == Code::Cancelled => return Err(e),
            Err(e) => out.push((d.clone(), json!(e))),
        }
    }
    Ok(out)
}

/// A design's testbenches' results for a release record (12.C, Q3):
/// for each testbench of `design` that reads, in ID order, `sim_<id>`,
/// BLAKE3 in hex of its measures' rounded values and verdicts and the
/// engine's refusal's code (`null` when it ran), so a run whose
/// judgement moved moves it and a renamed testbench doesn't. Run through
/// the disk cache; a testbench that makes no circuit is that error. A
/// design without testbenches has none, and its results are as before.
pub fn results(p: &Project, design: &Id, job: &Job) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mine: Vec<&Id> = p
        .sims
        .iter()
        .filter(|(_, l)| l.item.as_ref().is_ok_and(|b| b.design == *design))
        .map(|(id, _)| id)
        .collect();
    if mine.is_empty() {
        return Ok(out);
    }
    let n = crate::netlist::flatten(p, design)?;
    for id in mine {
        let r = ran(p, id.as_str(), Some(&n), &mut Memo::new(), job)?;
        let measures: Vec<Value> = outcomes(&r.bench, &r.built, &r.ran)
            .iter()
            .map(|o| json!({"id": o.id, "value": o.value, "verdict": o.verdict}))
            .collect();
        let failed = r.ran.failed.as_ref().map(|f| f.error.code);
        let v = json!({"measures": measures, "failed": failed});
        let hash = blake3::hash(crate::canonical::to_string(&v).as_bytes());
        out.insert(format!("sim_{id}"), hash.to_hex().to_string());
    }
    Ok(out)
}

/// That every file circuit `c` of testbench `sim` includes is, below
/// `root`, the bytes the run reads: a library pinned to a label is read
/// at that label, which its folder needn't hold, and a revision's files
/// needn't be the working copy's. Another simulator reading the text
/// would read other models, so such a file is refused
/// (`sim_model_path`), naming it: a netlist names files, never copies
/// of them (12.C).
pub fn on_disk(root: &std::path::Path, sim: &Id, c: &Built) -> Result<()> {
    for (name, f) in &c.includes {
        let at = circuit::absolute(root, &f.path);
        let same = std::fs::read(&at).is_ok_and(|b| *blake3::hash(&b).to_hex() == *f.blake3);
        if !same {
            return Err(Error::new(
                Code::SimModelPath,
                format!(
                    "testbench {sim}: the run reads {name} as its library's pinned label (or the revision asked) has it, and {} doesn't hold those bytes, so a netlist naming it would simulate other models: `ryueda sim run` runs the pinned ones; check the files out as the run reads them to write this netlist",
                    at.display()
                ),
            )
            .with("name", name)
            .with("file", &f.path)
            .with("path", at.display().to_string()));
        }
    }
    Ok(())
}

/// `sim.netlist`: the text a run of testbench `sim` runs, with its
/// top-level includes as absolute paths below `root`, and the files it
/// includes, each of which must hold there what the run reads
/// ([`on_disk`]).
pub fn netlist(p: &Project, root: &std::path::Path, sim: &str) -> Result<Value> {
    let (id, b, c) = built(p, sim, None, &std::collections::BTreeMap::new())?;
    on_disk(root, &id, &c)?;
    let includes: Vec<Value> = c
        .includes
        .iter()
        .map(|(name, f)| {
            json!({"name": name, "path": f.path, "file": circuit::absolute(root, &f.path).display().to_string(),
                   "blake3": f.blake3})
        })
        .collect();
    let warnings: Vec<&Error> = c.warnings.iter().map(|f| &f.error).collect();
    let mut out = json!({
        "sim": id, "name": b.name, "design": b.design,
        "text": c.text_absolute(root),
        "includes": includes,
        "parts": c.parts,
        "inferred": c.inferred, "excluded": c.excluded, "missing": c.missing,
        "warnings": warnings,
        "revision": p.revision,
    });
    if !c.ties.is_empty() {
        out["ties"] = json!(c.ties);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An RC's circuit, as `circuit::build` would write it, with two
    /// analyses.
    fn rc() -> Built {
        Built::for_tests(
            "* rc\nv_in in 0 pulse(0 1 0 1e-9 1e-9 1 2)\nr_r1 in out 1000\nc_c1 out 0 1e-9\n\
             .op\n.tran 1e-8 5e-6 0 1e-8\n.end\n",
            &["op", "tran"],
            &[("out", "v(out)")],
        )
    }

    #[test]
    fn an_rc_step_follows_its_closed_form() {
        let ran = simulate(&rc(), "rc", limits(None), &Job::default()).unwrap();
        assert_eq!(ran.waves.len(), 2);
        let w = &ran.waves[1];
        let out = w.real("v(out)").unwrap();
        for (t, v) in w.x.iter().zip(out) {
            let want = 1.0 - ryu_math::exp(-t / 1e-6);
            assert!((v - want).abs() < 5e-3, "t {t}: {v} against {want}");
        }
    }

    #[test]
    fn a_cancel_stops_between_analyses_and_names_its_progress() {
        let e = simulate(&rc(), "rc", limits(None), &Job::cancelled_at(2)).unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert_eq!(
            (&e.details["done"], &e.details["total"], &e.details["token"]),
            (&json!(1), &json!(2), &json!("test"))
        );
        let e = simulate(&rc(), "rc", limits(None), &Job::cancelled_at(1)).unwrap_err();
        assert_eq!((e.code, &e.details["done"]), (Code::Cancelled, &json!(0)));
    }

    #[test]
    fn a_cap_passed_is_the_engines_refusal_naming_the_testbench() {
        let caps = Caps {
            time_points: Some(10),
            ..Caps::default()
        };
        let ran = simulate(&rc(), "rc", limits(Some(&caps)), &Job::default()).unwrap();
        // The operating point ran; the transient was refused.
        assert_eq!(ran.waves.len(), 1);
        let f = ran.failed.unwrap();
        assert_eq!(f.analysis.as_ref().map(Id::as_str), Some("tran"));
        let e = f.error;
        assert_eq!(e.code, Code::SimCapExceeded);
        assert_eq!(e.details["sim"], "rc");
        assert_eq!(e.details["cap"], "time_points");
    }

    /// A testbench of the analyses and measures `json` gives, with probes
    /// `out` and `in`.
    fn bench(analyses: Value, measures: Value) -> Bench {
        serde_json::from_value(json!({
            "name": "RC", "design": "d", "ground": "rail:gnd",
            "analyses": analyses,
            "probes": [{"id": "out", "net": "out"}, {"id": "in", "net": "in"}],
            "measures": measures,
        }))
        .unwrap()
    }

    #[test]
    fn an_rcs_measures_through_the_engine_are_their_closed_forms() {
        // 1 kΩ into 1 nF: τ = 1 µs, stepped to 1 V, run for 20 τ.
        let built = Built::for_tests(
            "* rc\nv_in in 0 pulse(0 1 0 1e-12 1e-12 1 2)\nr_r1 in out 1000\nc_c1 out 0 1e-9\n\
             .tran 1e-8 2e-5 0 1e-8\n.end\n",
            &["tran"],
            &[("out", "v(out)"), ("in", "v(in)")],
        );
        let b = bench(
            json!([{"id": "tran", "kind": "tran", "stop": "20 us", "max_step": "10 ns"}]),
            json!([
                {"id": "rise", "of": "out", "what": "rise_time", "analysis": "tran", "unit": "ns",
                 "limits": {"max": 2000}},
                {"id": "i2c", "of": "out", "what": "rise_time", "analysis": "tran", "unit": "ns",
                 "low": 0.3, "high": 0.7},
                {"id": "settle", "of": "out", "what": "settling", "analysis": "tran", "unit": "us",
                 "band": 0.02},
                {"id": "half", "of": "out", "what": "crossing", "analysis": "tran", "unit": "ns",
                 "level": "0.5 V", "edge": "rise"},
                {"id": "late", "of": "out", "what": "crossing", "analysis": "tran", "unit": "ns",
                 "level": "2 V"}
            ]),
        );
        let ran = simulate(&built, "rc", limits(None), &Job::default()).unwrap();
        let o = outcomes(&b, &built, &ran);
        let value = |k: usize| o[k].value.unwrap();
        let ln = ryu_math::ln;
        // 10 % to 90 %: RC·ln 9, 2197.2 ns; over its 2000 ns limit.
        assert!((value(0) - 1000.0 * ln(9.0)).abs() < 2.0, "{:?}", o[0]);
        assert_eq!(o[0].verdict, measure::Verdict::Fail);
        // 30 % to 70 %: RC·ln(7/3), 847.3 ns; no limits, so reported.
        assert!(
            (value(1) - 1000.0 * ln(7.0 / 3.0)).abs() < 2.0,
            "{:?}",
            o[1]
        );
        assert_eq!(o[1].verdict, measure::Verdict::Report);
        // Within 2 % after RC·ln 50, 3.912 µs.
        assert!((value(2) - ln(50.0)).abs() < 0.01, "{:?}", o[2]);
        // Half way at RC·ln 2, 693.1 ns.
        assert!((value(3) - 1000.0 * ln(2.0)).abs() < 2.0, "{:?}", o[3]);
        // Rounded once: a whole number of picoseconds, in nanoseconds.
        let ps = value(3) * 1000.0;
        assert_eq!(ps, ps.round(), "{ps}");
        // A level the output never reaches has no value.
        assert_eq!(
            (o[4].verdict, o[4].reason),
            (measure::Verdict::Unmeasured, Some("no_crossing"))
        );
    }

    #[test]
    fn a_low_pass_through_the_engine_is_3_db_down_at_its_corner() {
        // 1 kΩ into 100 nF: fc = 1/(2πRC), 1591.55 Hz.
        let built = Built::for_tests(
            "* lp\nv_in in 0 dc 0 ac 1\nr_r1 in out 1000\nc_c1 out 0 1e-7\n.ac dec 20 1 1e7\n.end\n",
            &["ac"],
            &[("out", "v(out)"), ("in", "v(in)")],
        );
        let fc = 1.0 / (2.0 * std::f64::consts::PI * 1e-4);
        let b = bench(
            json!([{"id": "ac", "kind": "ac", "from": "1 Hz", "to": "10 MHz", "points_per_decade": 20}]),
            json!([
                {"id": "bw", "of": "out", "what": "bandwidth_3db", "analysis": "ac", "unit": "Hz",
                 "reference": "in", "limits": {"min": 1500}},
                {"id": "g", "of": "out", "what": "gain_at", "analysis": "ac", "unit": "dB",
                 "at": format!("{fc}"), "reference": "in"},
                {"id": "p", "of": "out", "what": "phase_at", "analysis": "ac", "unit": "deg",
                 "at": format!("{fc}")},
                {"id": "far", "of": "out", "what": "gain_at", "analysis": "ac", "unit": "dB",
                 "at": "100 MHz"}
            ]),
        );
        let ran = simulate(&built, "lp", limits(None), &Job::default()).unwrap();
        let o = outcomes(&b, &built, &ran);
        let bw = o[0].value.unwrap();
        assert!((bw / fc - 1.0).abs() < 5e-3, "{bw} against {fc}");
        assert_eq!(o[0].verdict, measure::Verdict::Pass);
        assert!((o[1].value.unwrap() + 3.01).abs() < 0.03, "{:?}", o[1]);
        assert!((o[2].value.unwrap() + 45.0).abs() < 0.3, "{:?}", o[2]);
        assert_eq!(o[3].reason, Some("outside_run"));
    }

    #[test]
    fn a_measure_of_an_analysis_that_didnt_run_isnt_judged() {
        let caps = Caps {
            time_points: Some(10),
            ..Caps::default()
        };
        let b = bench(
            json!([{"id": "op", "kind": "op"}, {"id": "tran", "kind": "tran", "stop": "5 us"}]),
            json!([
                {"id": "v", "of": "out", "what": "value_at", "analysis": "op", "unit": "V"},
                {"id": "rise", "of": "out", "what": "rise_time", "analysis": "tran", "unit": "ns"}
            ]),
        );
        let ran = simulate(&rc(), "rc", limits(Some(&caps)), &Job::default()).unwrap();
        let o = outcomes(&b, &rc(), &ran);
        assert_eq!(
            (o[0].verdict, o[0].value),
            (measure::Verdict::Report, Some(0.0))
        );
        assert_eq!(o[1].verdict, measure::Verdict::NotRun);
    }

    #[test]
    fn a_netlist_names_only_files_holding_what_the_run_reads() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("passives/library/spice");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("a.lib"), "* working\n").unwrap();
        let root = dir.path().join("board");
        std::fs::create_dir_all(&root).unwrap();
        let mut b = Built::for_tests("* t\n", &[], &[]);
        let pinned = b"* at label A\n";
        b.includes.insert(
            "lib/passives/spice/a.lib".into(),
            super::circuit::Included {
                path: "../passives/library/spice/a.lib".into(),
                blake3: blake3::hash(pinned).to_hex().to_string(),
                bytes: Arc::from(&pinned[..]),
            },
        );
        let sim = Id::parse("t", "t").unwrap();
        let e = on_disk(&root, &sim, &b).unwrap_err();
        assert_eq!(e.code, Code::SimModelPath);
        assert_eq!(
            (&e.details["name"], &e.details["file"]),
            (
                &json!("lib/passives/spice/a.lib"),
                &json!("../passives/library/spice/a.lib")
            )
        );
        // The working copy at the label's bytes: named.
        std::fs::write(lib.join("a.lib"), pinned).unwrap();
        on_disk(&root, &sim, &b).unwrap();
        std::fs::remove_file(lib.join("a.lib")).unwrap();
        assert_eq!(
            on_disk(&root, &sim, &b).unwrap_err().code,
            Code::SimModelPath
        );
    }

    #[test]
    fn unused_model_parameters_are_warnings() {
        let b = Built::for_tests(
            "* d\nv1 a 0 dc 1\nr1 a k 1000\nd1 k 0 dx\n.model dx d is=1e-14 kf=1e-12 af=1\n.op\n.end\n",
            &["op"],
            &[],
        );
        let ran = simulate(&b, "d", limits(None), &Job::default()).unwrap();
        let w: Vec<&Value> = ran
            .warnings
            .iter()
            .map(|f| &f.error.details["params"])
            .collect();
        assert_eq!(w, [&json!(["kf", "af"])]);
        assert_eq!(ran.warnings[0].error.code, Code::SimModelUnsupported);
    }
}
