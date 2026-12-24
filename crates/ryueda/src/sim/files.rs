//! A run's files (design 1144, 12.C; `sim run --out DIR`): for each
//! analysis that ran, its CSV (the scale, then each probe, a row a
//! point), its JSON (the same, structured) and its plot as SVG
//! (`ryu_draw::plot`), answered as text by the daemon. The CLI writes
//! them, and rasterises each SVG to a PNG beside it.
//!
//! Numbers are written in Rust's shortest form that reads back to the
//! same bits (`{:?}`: `1e-9`, `0.5`, `3.0`). An AC probe is two columns,
//! `<probe>.re` and `<probe>.im`. An operating point is one row of its
//! probes and has no plot. A transient or DC sweep plots voltages and
//! currents in panels of their own; an AC sweep plots each probe's
//! magnitude in dB over its phase in degrees, against frequency on a
//! logarithmic axis.

use super::bench::{AnalysisKind, Bench};
use super::circuit::Built;
use super::measure::{Data, db, unwrapped};
use super::run::{Ran, data, probe_values};
use crate::id::Id;
use ryu_draw::plot::{Axis, Figure, Panel, Trace};
use ryu_spice::analysis::Waveforms;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// The analysis's probes' data, in the testbench's order.
fn columns(built: &Built, w: &Waveforms) -> Vec<(Id, Data)> {
    built
        .probes
        .iter()
        .map(|(id, v)| (id.clone(), data(w, v)))
        .collect()
}

/// The analysis's CSV: a header, then a row a point.
pub fn csv(built: &Built, kind: AnalysisKind, w: &Waveforms) -> String {
    let cols = columns(built, w);
    let op = kind == AnalysisKind::Op;
    let mut head: Vec<String> = Vec::new();
    if !op {
        head.push(w.scale.clone());
    }
    for (id, d) in &cols {
        match d {
            Data::Real(_) => head.push(id.to_string()),
            Data::Complex(_) => {
                head.push(format!("{id}.re"));
                head.push(format!("{id}.im"));
            }
        }
    }
    let mut out = head.join(",");
    out.push('\n');
    let rows = if op { 1 } else { w.x.len() };
    for i in 0..rows {
        let mut row: Vec<String> = Vec::new();
        if !op {
            row.push(format!("{:?}", w.x[i]));
        }
        for (_, d) in &cols {
            match d {
                Data::Real(v) => row.push(v.get(i).map_or(String::new(), |x| format!("{x:?}"))),
                Data::Complex(v) => {
                    let (re, im) = v.get(i).map_or((String::new(), String::new()), |c| {
                        (format!("{:?}", c.re), format!("{:?}", c.im))
                    });
                    row.push(re);
                    row.push(im);
                }
            }
        }
        let _ = writeln!(out, "{}", row.join(","));
    }
    out
}

/// The analysis's JSON: the testbench, the analysis, its scale, the
/// sweep's values and each probe's vector, as canonical JSON.
pub fn json_text(sim: &Id, built: &Built, aid: &Id, kind: AnalysisKind, w: &Waveforms) -> String {
    let probes: serde_json::Map<String, Value> = built
        .probes
        .iter()
        .map(|(pid, v)| (pid.to_string(), probe_values(w, v)))
        .collect();
    crate::canonical::to_string(&json!({
        "sim": sim, "analysis": aid, "kind": kind,
        "scale": if kind == AnalysisKind::Op { "" } else { w.scale.as_str() },
        "x": w.x, "probes": probes,
    }))
}

fn axis(label: &str, unit: &str, log: bool, prefixed: bool) -> Axis {
    Axis {
        label: label.to_owned(),
        unit: unit.to_owned(),
        log,
        prefixed,
    }
}

/// The analysis's plot; none for an operating point.
pub fn figure(sim: &Id, b: &Bench, built: &Built, aid: &Id, w: &Waveforms) -> Option<Figure> {
    let a = b.analysis(aid)?;
    let title = format!("{} ({sim}): {aid}", b.name);
    let cols = columns(built, w);
    match a.kind {
        AnalysisKind::Op => None,
        AnalysisKind::Ac => {
            let mut mag = Vec::new();
            let mut phase = Vec::new();
            for (id, d) in &cols {
                let Data::Complex(h) = d else { continue };
                let p = unwrapped(h);
                mag.push(Trace {
                    name: id.to_string(),
                    points: w.x.iter().zip(h).map(|(f, c)| [*f, db(c.abs())]).collect(),
                });
                phase.push(Trace {
                    name: id.to_string(),
                    points: w.x.iter().zip(p).map(|(f, p)| [*f, p]).collect(),
                });
            }
            Some(Figure {
                title,
                x: axis("frequency", "Hz", true, true),
                panels: vec![
                    Panel {
                        y: axis("magnitude", "dB", false, false),
                        traces: mag,
                    },
                    Panel {
                        y: axis("phase", "deg", false, false),
                        traces: phase,
                    },
                ],
            })
        }
        AnalysisKind::Dc | AnalysisKind::Tran => {
            let x = if a.kind == AnalysisKind::Tran {
                axis("time", "s", false, true)
            } else {
                let unit = if b.sweep_dim(a) == Some(ryu_doc::units::Dim::CURRENT) {
                    "A"
                } else {
                    "V"
                };
                let label = a.source.as_ref().map_or(w.scale.as_str(), Id::as_str);
                axis(label, unit, false, true)
            };
            let mut volts = Vec::new();
            let mut amps = Vec::new();
            for (id, d) in &cols {
                let Data::Real(y) = d else { continue };
                let t = Trace {
                    name: id.to_string(),
                    points: w.x.iter().zip(y).map(|(x, y)| [*x, *y]).collect(),
                };
                if b.probe(id).is_some_and(|p| p.is_voltage()) {
                    volts.push(t);
                } else {
                    amps.push(t);
                }
            }
            let mut panels = Vec::new();
            if !volts.is_empty() || amps.is_empty() {
                panels.push(Panel {
                    y: axis("voltage", "V", false, true),
                    traces: volts,
                });
            }
            if !amps.is_empty() {
                panels.push(Panel {
                    y: axis("current", "A", false, true),
                    traces: amps,
                });
            }
            Some(Figure { title, x, panels })
        }
    }
}

/// Every file of a run: for each analysis that ran, in order,
/// `<analysis>.csv`, `<analysis>.json` and, but for an operating point,
/// `<analysis>.svg`, each `{name, text}`.
pub fn files(sim: &Id, b: &Bench, built: &Built, ran: &Ran) -> Vec<Value> {
    let mut out = Vec::new();
    for (aid, w) in built.analyses.iter().zip(&ran.waves) {
        let Some(kind) = b.analysis(aid).map(|a| a.kind) else {
            continue;
        };
        out.push(json!({"name": format!("{aid}.csv"), "text": csv(built, kind, w)}));
        out.push(
            json!({"name": format!("{aid}.json"), "text": json_text(sim, built, aid, kind, w)}),
        );
        if let Some(f) = figure(sim, b, built, aid, w) {
            out.push(json!({"name": format!("{aid}.svg"), "text": ryu_draw::plot::svg(&f)}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::circuit::Vector;
    use ryu_spice::core::C64;

    fn id(s: &str) -> Id {
        Id::parse(s, "test").unwrap()
    }

    fn bench(kind: &str) -> Bench {
        let mut a = json!({"id": "a", "kind": kind});
        if kind == "tran" {
            a["stop"] = json!("1 us");
        }
        serde_json::from_value(json!({
            "name": "RC", "design": "d", "ground": "rail:gnd",
            "analyses": [a],
            "probes": [{"id": "out", "net": "out"}, {"id": "gnd", "net": "rail:gnd"},
                       {"id": "iv", "source": "v1"}]
        }))
        .unwrap()
    }

    fn built() -> Built {
        let mut b = Built::for_tests("", &["a"], &[("out", "v(out)"), ("iv", "i(v1)")]);
        b.probes.insert(1, (id("gnd"), Vector::Ground));
        b
    }

    fn tran() -> Waveforms {
        Waveforms {
            analysis: "tran",
            scale: "time".into(),
            x: vec![0.0, 5e-7, 1e-6],
            real: vec![
                ("v(out)".into(), vec![0.0, 0.5, 0.75]),
                ("i(v1)".into(), vec![-1e-3, -5e-4, -2.5e-4]),
            ],
            ..Waveforms::default()
        }
    }

    #[test]
    fn a_transients_csv_is_its_scale_then_each_probe() {
        assert_eq!(
            csv(&built(), AnalysisKind::Tran, &tran()),
            "time,out,gnd,iv\n0.0,0.0,0.0,-0.001\n5e-7,0.5,0.0,-0.0005\n1e-6,0.75,0.0,-0.00025\n"
        );
    }

    #[test]
    fn an_ac_probe_is_two_columns_and_an_operating_point_one_row() {
        let w = Waveforms {
            analysis: "ac",
            scale: "frequency".into(),
            x: vec![1.0, 10.0],
            complex: vec![
                (
                    "v(out)".into(),
                    vec![C64 { re: 1.0, im: 0.0 }, C64 { re: 0.5, im: -0.5 }],
                ),
                ("i(v1)".into(), vec![C64 { re: 0.0, im: 0.0 }; 2]),
            ],
            ..Waveforms::default()
        };
        assert_eq!(
            csv(&built(), AnalysisKind::Ac, &w),
            "frequency,out.re,out.im,gnd.re,gnd.im,iv.re,iv.im\n\
             1.0,1.0,0.0,0.0,0.0,0.0,0.0\n10.0,0.5,-0.5,0.0,0.0,0.0,0.0\n"
        );
        let op = Waveforms {
            analysis: "op",
            real: vec![("v(out)".into(), vec![5.0]), ("i(v1)".into(), vec![-5e-4])],
            ..Waveforms::default()
        };
        assert_eq!(
            csv(&built(), AnalysisKind::Op, &op),
            "out,gnd,iv\n5.0,0.0,-0.0005\n"
        );
    }

    #[test]
    fn a_runs_files_are_its_csv_json_and_plot() {
        let b = bench("tran");
        let ran = Ran {
            waves: vec![tran()],
            warnings: Vec::new(),
            failed: None,
            stops: vec![None],
        };
        let f = files(&id("rc"), &b, &built(), &ran);
        let names: Vec<&str> = f.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a.csv", "a.json", "a.svg"]);
        let j: Value = serde_json::from_str(f[1]["text"].as_str().unwrap()).unwrap();
        assert_eq!(j["x"], json!([0.0, 5e-7, 1e-6]));
        assert_eq!(j["probes"]["out"], json!([0.0, 0.5, 0.75]));
        assert_eq!(
            (&j["sim"], &j["analysis"], &j["kind"]),
            (&json!("rc"), &json!("a"), &json!("tran"))
        );
        let svg = f[2]["text"].as_str().unwrap();
        assert_eq!(svg, files(&id("rc"), &b, &built(), &ran)[2]["text"]);
        // Voltages over currents, against time in microseconds, each in
        // the prefix its largest tick needs.
        for want in [
            ">RC (rc): a</text>",
            ">time (\u{b5}s)</text>",
            ">voltage (mV)</text>",
            ">current (mA)</text>",
        ] {
            assert!(svg.contains(want), "{want}: {svg}");
        }
        assert!(svg.contains(">-0.9</text>"), "{svg}");
    }
}
