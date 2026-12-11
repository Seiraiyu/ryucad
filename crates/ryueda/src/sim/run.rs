//! Running a testbench (design 1144, 12.C): its circuit's text parsed by
//! `ryu-spice` with the circuit's files as its includes, flattened within
//! the testbench's caps, and each analysis run in the order written, a
//! step of the session's job each, so a cancel stops between analyses
//! and, through the engine's flag, within one. The engine's refusals are
//! ryueda's (`refusal`), naming the project's nets, parts and files; what
//! the engine reads but doesn't simulate, model parameters no device
//! reads and parts left out are warnings beside the answer.
//!
//! A run writes nothing to the project. `sim netlist` answers the text a
//! run would run, its includes made absolute.

use super::bench::{AnalysisKind, Bench, Caps};
use super::circuit::{self, Built, Vector};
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

/// A run's waveforms, one per analysis in order, and its warnings.
#[derive(Debug)]
pub struct Ran {
    pub waves: Vec<Waveforms>,
    pub warnings: Vec<Fault>,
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
/// the job's cancel.
pub fn simulate(built: &Built, sim: &str, limits: Limits, job: &Job) -> Result<Ran> {
    let text = built.text();
    let include =
        |path: &str, _section: Option<&str>| built.includes.get(path).map(|f| f.bytes.to_vec());
    let c = parse(
        text.as_bytes(),
        &ParseOptions {
            title: true,
            include: &include,
        },
    )
    .map_err(|e| refusal(&e, sim, &built.names))?;
    let s =
        Simulator::from_circuit_capped(&c, &limits).map_err(|e| refusal(&e, sim, &built.names))?;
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
    for (k, (a, _line)) in c.analyses.iter().enumerate() {
        let id = built.analyses.get(k).map_or("", Id::as_str);
        stage.step(|| format!("{sim}/{id}"))?;
        let work = Work {
            limits,
            cancel: job.kernel_cancel(),
        };
        match s.run(a, &work) {
            Ok(w) => waves.push(w),
            Err(ryu_spice::Error::Cancelled) => {
                job.check()?;
                return Err(Error::new(
                    Code::Cancelled,
                    format!("testbench {sim} was cancelled"),
                ));
            }
            Err(e) => return Err(refusal(&e, sim, &built.names)),
        }
    }
    Ok(Ran { waves, warnings })
}

/// A probe's values in a run's waveforms: reals, or for an AC sweep the
/// real and imaginary parts.
fn probe_values(w: &Waveforms, v: &Vector) -> Value {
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

/// A run's answer: per analysis its points, scale, probes' vectors and
/// log; the parts inferred, excluded and left out; the warnings.
pub fn answer(p: &Project, id: &Id, b: &Bench, built: &Built, ran: &Ran) -> Value {
    let analyses: Vec<Value> = built
        .analyses
        .iter()
        .zip(&ran.waves)
        .map(|(aid, w)| {
            let kind = b.analysis(aid).map(|a| a.kind);
            let probes: serde_json::Map<String, Value> = built
                .probes
                .iter()
                .map(|(pid, v)| (pid.to_string(), probe_values(w, v)))
                .collect();
            json!({
                "id": aid,
                "kind": kind,
                "scale": if kind == Some(AnalysisKind::Op) { "" } else { w.scale.as_str() },
                "points": w.x.len().max(usize::from(kind == Some(AnalysisKind::Op))),
                "x": w.x,
                "probes": probes,
                "log": {
                    "iterations": w.log.iterations,
                    "continuations": w.log.continuations,
                    "accepted": w.log.accepted,
                    "rejected": w.log.rejected,
                },
            })
        })
        .collect();
    let warnings: Vec<&Error> = built
        .warnings
        .iter()
        .chain(&ran.warnings)
        .map(|f| &f.error)
        .collect();
    json!({
        "sim": id, "name": b.name, "design": b.design,
        "analyses": analyses,
        "inferred": built.inferred, "excluded": built.excluded, "missing": built.missing,
        "warnings": warnings,
        "revision": p.revision,
    })
}

/// Testbench `text` (by ID or name), judged, with its circuit built from
/// `n`, its design's netlist (`None`: flattened here).
fn built(p: &Project, text: &str, n: Option<&Netlist>) -> Result<(Id, Bench, Built)> {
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
    let c = circuit::build(p, n, &id, &b)?;
    Ok((id, b, c))
}

/// `sim.run`: testbench `sim` run in the working files.
pub fn run(session: &mut Session, sim: &str, job: &Job) -> Result<Value> {
    let p = session.project();
    let id = super::benchcmd::find(p, sim)?;
    let design = super::benchcmd::read(p, &id)?.design.clone();
    let n = session.netlist(&design)?;
    let p = session.project();
    let (id, b, c) = built(p, id.as_str(), Some(&n))?;
    let ran = simulate(&c, id.as_str(), limits(b.limits.as_ref()), job)?;
    Ok(answer(p, &id, &b, &c, &ran))
}

/// `sim.netlist`: the text a run of testbench `sim` runs, with its
/// top-level includes as absolute paths below `root`, and the files it
/// includes.
pub fn netlist(p: &Project, root: &std::path::Path, sim: &str) -> Result<Value> {
    let (id, b, c) = built(p, sim, None)?;
    let includes: Vec<Value> = c
        .includes
        .iter()
        .map(|(name, f)| {
            json!({"name": name, "path": f.path, "file": circuit::absolute(root, &f.path).display().to_string(),
                   "blake3": f.blake3})
        })
        .collect();
    let warnings: Vec<&Error> = c.warnings.iter().map(|f| &f.error).collect();
    Ok(json!({
        "sim": id, "name": b.name, "design": b.design,
        "text": c.text_absolute(root),
        "includes": includes,
        "inferred": c.inferred, "excluded": c.excluded, "missing": c.missing,
        "warnings": warnings,
        "revision": p.revision,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An RC's circuit, as `circuit::build` would write it, with two
    /// analyses.
    fn rc() -> Built {
        Built::for_tests(
            "* rc\nv_in in 0 dc 0 pulse(0 1 0 1e-9 1e-9 1 2)\nr_r1 in out 1000\nc_c1 out 0 1e-9\n\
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
        let e = simulate(&rc(), "rc", limits(Some(&caps)), &Job::default()).unwrap_err();
        assert_eq!(e.code, Code::SimCapExceeded);
        assert_eq!(e.details["sim"], "rc");
        assert_eq!(e.details["cap"], "time_points");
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
