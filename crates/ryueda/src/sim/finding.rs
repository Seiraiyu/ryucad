//! Testbenches' findings (design 1144, 12.C), in ERC's form
//! (`erc::Finding`) so `erc.json` sets their severities and waives them:
//!
//! - `sim_measure` (an error): a measure outside its limits, or one with
//!   no value, its ID `sim:<bench>:<measure>`;
//! - `sim_failed` (an error): a run the engine refused, its ID
//!   `sim:<bench>`, the refusal's code as `cause`;
//! - `sim_model_missing` (a warning): a placed part left out of the
//!   circuit for want of a model, its ID ERC's hash of the code, the
//!   design, the testbench and the part.
//!
//! The first two IDs are written from the testbench's files alone, so a
//! waiver names them before any run, and survives a run whose value
//! moved.

use super::bench::Bench;
use super::measure::{Outcome, Verdict};
use crate::erc::{CODES, Finding, finding_id};
use crate::error::{Code, Error};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::project::Project;
use serde_json::{Value, json};

/// A `sim_measure` finding's ID.
pub fn measure_id(sim: &Id, measure: &Id) -> String {
    format!("sim:{sim}:{measure}")
}

/// A `sim_failed` finding's ID.
pub fn failed_id(sim: &Id) -> String {
    format!("sim:{sim}")
}

/// The testbench and measure a `sim_measure` ID (`sim:<bench>:<measure>`)
/// names, or the testbench a `sim_failed` ID (`sim:<bench>`) names; none
/// for any other text.
pub fn parse_id(text: &str) -> Option<(Id, Option<Id>)> {
    let rest = text.strip_prefix("sim:")?;
    let mut parts = rest.split(':');
    let sim = Id::parse(parts.next()?, "sim").ok()?;
    let measure = match parts.next() {
        None => None,
        Some(m) => Some(Id::parse(m, "measure").ok()?),
    };
    if parts.next().is_some() {
        return None;
    }
    Some((sim, measure))
}

/// Whether a testbench finding's ID names what `p`'s files hold: its
/// testbench, which reads, and its measure. A waiver of one stands
/// without a run, as the ID is written from the files alone.
pub fn stands(p: &Project, text: &str) -> bool {
    let Some((sim, measure)) = parse_id(text) else {
        return false;
    };
    let Some(Ok(b)) = p.sims.get(&sim).map(|l| l.item.as_ref()) else {
        return false;
    };
    measure.is_none_or(|m| b.measures.iter().any(|x| x.id == m))
}

/// A code's default severity in `erc::CODES`.
fn severity(code: Code) -> Severity {
    CODES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or(Severity::Error, |(_, s)| *s)
}

fn word<T: serde::Serialize>(v: T) -> String {
    json!(v).as_str().unwrap_or_default().to_owned()
}

/// The finding of a measure that failed its limits or has no value;
/// none for one that passed, only reports, or didn't run.
pub fn measure(sim: &Id, b: &Bench, o: &Outcome) -> Option<Finding> {
    let what = word(o.what);
    let message = match (o.verdict, o.value) {
        (Verdict::Fail, Some(v)) => {
            let (side, limit) = match (o.min, o.max) {
                (Some(lo), _) if v < lo => ("below its min", lo),
                (_, Some(hi)) => ("above its max", hi),
                _ => ("outside its limits", v),
            };
            format!(
                "testbench {sim}: measure {} ({what}) is {v} {u}, {side} of {limit} {u}",
                o.id,
                u = o.unit
            )
        }
        (Verdict::Unmeasured, _) => format!(
            "testbench {sim}: measure {} ({what}) has no value: {}",
            o.id,
            o.message.as_deref().unwrap_or_default()
        ),
        _ => return None,
    };
    let mut details = json!({
        "sim": sim, "measure": o.id, "analysis": o.analysis, "what": what,
        "of": o.of, "unit": o.unit,
    });
    for (k, v) in [("value", o.value), ("min", o.min), ("max", o.max)] {
        if let Some(v) = v {
            details[k] = json!(v);
        }
    }
    if let Some(r) = o.reason {
        details["reason"] = json!(r);
    }
    Some(Finding {
        id: measure_id(sim, &o.id),
        code: Code::SimMeasure,
        severity: severity(Code::SimMeasure),
        design: b.design.clone(),
        refs: vec![format!("sim/{sim}"), format!("sim/{sim}/measure/{}", o.id)],
        message,
        details,
        waived: None,
    })
}

/// The finding of a run the engine refused (in `analysis`, when one
/// was running): the refusal whole in `error`, its code as `cause`.
pub fn failed(sim: &Id, b: &Bench, analysis: Option<&Id>, e: &Error) -> Finding {
    let mut refs = vec![format!("sim/{sim}")];
    let mut details = json!({"sim": sim, "cause": e.code, "error": e});
    if let Some(a) = analysis {
        refs.push(format!("sim/{sim}/analysis/{a}"));
        details["analysis"] = json!(a);
    }
    Finding {
        id: failed_id(sim),
        code: Code::SimFailed,
        severity: severity(Code::SimFailed),
        design: b.design.clone(),
        refs,
        message: format!("testbench {sim}: the run was refused: {}", e.message),
        details,
        waived: None,
    }
}

/// The finding of a `sim_model_missing` warning a circuit's building
/// raised; none for any other fault.
pub fn missing(sim: &Id, b: &Bench, f: &Fault) -> Option<Finding> {
    if f.error.code != Code::SimModelMissing {
        return None;
    }
    let component = f.error.details["component"].as_str().unwrap_or_default();
    let refs = vec![format!("sim/{sim}"), component.to_owned()];
    Some(Finding {
        id: finding_id(Code::SimModelMissing, &b.design, &refs),
        code: Code::SimModelMissing,
        severity: severity(Code::SimModelMissing),
        design: b.design.clone(),
        refs,
        message: f.error.message.clone(),
        details: f.error.details.clone(),
        waived: None,
    })
}

/// `findings` as `erc.json` configures them (severities, codes turned
/// off, waivers), and each outcome's `finding` set to the ID of its
/// finding when one is left.
pub fn configured(p: &Project, findings: Vec<Finding>, outcomes: &mut [Outcome]) -> Vec<Finding> {
    let findings = crate::erc::config(p).apply(findings);
    for o in outcomes {
        o.finding = findings
            .iter()
            .find(|f| f.code == Code::SimMeasure && f.details["measure"] == json!(o.id))
            .map(|f| f.id.clone());
    }
    findings
}

/// How many of an answer's `findings` are warnings no waiver accepts.
pub fn warnings(findings: &Value) -> usize {
    findings.as_array().map_or(0, |l| {
        l.iter()
            .filter(|f| f["severity"] == "warning" && f.get("waived").is_none())
            .count()
    })
}

/// What a set of findings says: `passed` when no error is left unwaived,
/// with the counts of unwaived errors and of waived findings.
pub fn summary(findings: &[Finding]) -> Value {
    let errors = findings
        .iter()
        .filter(|f| f.severity == Severity::Error && f.waived.is_none())
        .count();
    json!({
        "passed": errors == 0,
        "errors": errors,
        "waived": findings.iter().filter(|f| f.waived.is_some()).count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::bench::What;

    fn bench() -> Bench {
        serde_json::from_value(json!({"name": "I2C", "design": "board", "ground": "rail:gnd"}))
            .unwrap()
    }

    fn id(s: &str) -> Id {
        Id::parse(s, "test").unwrap()
    }

    fn outcome(verdict: Verdict, value: Option<f64>) -> Outcome {
        Outcome {
            id: id("rise"),
            what: What::RiseTime,
            of: id("sda"),
            analysis: id("tran"),
            unit: "ns".into(),
            value,
            min: None,
            max: Some(1000.0),
            verdict,
            reason: None,
            message: None,
            finding: None,
        }
    }

    #[test]
    fn a_measure_over_its_limit_is_sim_measure_with_its_id() {
        let f = measure(&id("i2c"), &bench(), &outcome(Verdict::Fail, Some(1234.5))).unwrap();
        assert_eq!(
            (f.id.as_str(), f.code, f.severity),
            ("sim:i2c:rise", Code::SimMeasure, Severity::Error)
        );
        assert_eq!(f.design.as_str(), "board");
        assert_eq!(f.refs, ["sim/i2c", "sim/i2c/measure/rise"]);
        assert_eq!(
            f.details,
            json!({"sim": "i2c", "measure": "rise", "analysis": "tran", "what": "rise_time",
                   "of": "sda", "unit": "ns", "value": 1234.5, "max": 1000.0})
        );
        assert_eq!(
            f.message,
            "testbench i2c: measure rise (rise_time) is 1234.5 ns, above its max of 1000 ns"
        );
        assert!(measure(&id("i2c"), &bench(), &outcome(Verdict::Pass, Some(900.0))).is_none());
        assert!(measure(&id("i2c"), &bench(), &outcome(Verdict::NotRun, None)).is_none());
    }

    #[test]
    fn a_measure_without_a_value_is_sim_measure_with_its_reason() {
        let mut o = outcome(Verdict::Unmeasured, None);
        o.reason = Some("no_crossing");
        o.message = Some("no crossing of the first threshold in the window".into());
        let f = measure(&id("i2c"), &bench(), &o).unwrap();
        assert_eq!(f.id, "sim:i2c:rise");
        assert_eq!(f.details["reason"], "no_crossing");
        assert!(f.details.get("value").is_none());
    }

    #[test]
    fn a_refused_run_is_sim_failed_with_its_cause() {
        let e =
            Error::new(Code::SimNoConvergence, "testbench i2c: no convergence").with("sim", "i2c");
        let f = failed(&id("i2c"), &bench(), Some(&id("tran")), &e);
        assert_eq!((f.id.as_str(), f.code), ("sim:i2c", Code::SimFailed));
        assert_eq!(f.details["cause"], "sim_no_convergence");
        assert_eq!(f.details["analysis"], "tran");
        assert_eq!(f.details["error"]["details"]["sim"], "i2c");
        assert_eq!(f.refs, ["sim/i2c", "sim/i2c/analysis/tran"]);
    }

    #[test]
    fn sim_finding_ids_name_a_testbench_and_a_measure() {
        assert_eq!(
            parse_id("sim:i2c:rise"),
            Some((id("i2c"), Some(id("rise"))))
        );
        assert_eq!(parse_id("sim:i2c"), Some((id("i2c"), None)));
        for bad in [
            "sim:",
            "sim:i2c:",
            "sim:i2c:rise:x",
            "sim:I 2C",
            "i2c:rise",
            "0123456789abcdef",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
        assert_eq!(
            parse_id(&measure_id(&id("i2c"), &id("rise"))),
            Some((id("i2c"), Some(id("rise"))))
        );
        assert_eq!(parse_id(&failed_id(&id("i2c"))), Some((id("i2c"), None)));
    }

    #[test]
    fn a_part_left_out_is_a_warning_finding() {
        let w = Fault::warning(Code::SimModelMissing, "left out")
            .with("sim", "i2c")
            .with("component", "board:j1");
        let f = missing(&id("i2c"), &bench(), &w).unwrap();
        assert_eq!(
            (f.code, f.severity),
            (Code::SimModelMissing, Severity::Warning)
        );
        assert_eq!(f.id.len(), 16);
        let other = Fault::warning(Code::SimModelUnsupported, "kf");
        assert!(missing(&id("i2c"), &bench(), &other).is_none());
        assert_eq!(
            summary(&[f]),
            json!({"passed": true, "errors": 0, "waived": 0})
        );
    }
}
