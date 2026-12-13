//! The engine's refusals (ryueda 12.B). `ryu-spice` doesn't depend on
//! `ryu-doc`, so each refusal names its code as text: the code ryueda
//! raises for it when it wraps a run (12.C adds them to `ryu-doc`).
//! Every refusal names the object at fault: a line, a node, a device, a
//! time or a cap.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// A line that doesn't read: `sim_parse`.
    Parse {
        line: usize,
        message: String,
        /// The included file `line` is in (the innermost, as its
        /// `.include` names it); `None` for the text itself (12.C).
        file: Option<String>,
    },
    /// An element, model, parameter or dot-command the engine doesn't
    /// take: `sim_model_unsupported`.
    Unsupported {
        line: usize,
        what: String,
        /// As `Parse`'s.
        file: Option<String>,
    },
    /// A name nothing defines (`what`: `model`, `subckt`, `param`,
    /// `source`, `inductor`, `node`): `sim_undefined`.
    Undefined {
        line: usize,
        what: &'static str,
        name: String,
        /// As `Parse`'s.
        file: Option<String>,
    },
    /// An encrypted block, never read: `sim_model_encrypted`.
    Encrypted {
        line: usize,
        /// As `Parse`'s.
        file: Option<String>,
    },
    /// A value the element can't take (a zero resistance, a negative
    /// capacitance, a coupling of 1 or more): `sim_value_invalid`.
    Invalid { element: String, message: String },
    /// Newton didn't converge after every continuation tried:
    /// `sim_no_convergence`. `node` is the unknown with the largest
    /// residual change, `device` the device that last reported itself
    /// unconverged, if any.
    NoConvergence {
        analysis: &'static str,
        node: String,
        device: Option<String>,
        iterations: usize,
        continuations: Vec<String>,
        time: Option<f64>,
    },
    /// The transient step fell below its floor: `sim_timestep_too_small`.
    TimestepTooSmall {
        time: f64,
        step: f64,
        device: Option<String>,
    },
    /// The matrix has no usable pivot for an unknown (a floating node, a
    /// loop of voltage sources): `sim_singular`.
    Singular { unknown: String },
    /// A cap passed (`time_points`, `newton`, `freq_points`,
    /// `sweep_points`, `elements`): `sim_cap_exceeded`.
    CapExceeded { cap: &'static str, limit: u64 },
    /// Cancelled through the caller's flag: `cancelled`.
    Cancelled,
}

impl Error {
    /// The `ryu-doc` code ryueda raises for it.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Parse { .. } => "sim_parse",
            Error::Unsupported { .. } => "sim_model_unsupported",
            Error::Undefined { .. } => "sim_undefined",
            Error::Encrypted { .. } => "sim_model_encrypted",
            Error::Invalid { .. } => "sim_value_invalid",
            Error::NoConvergence { .. } => "sim_no_convergence",
            Error::TimestepTooSmall { .. } => "sim_timestep_too_small",
            Error::Singular { .. } => "sim_singular",
            Error::CapExceeded { .. } => "sim_cap_exceeded",
            Error::Cancelled => "cancelled",
        }
    }

    /// The line of the text at fault, when there is one.
    pub fn line(&self) -> Option<usize> {
        match self {
            Error::Parse { line, .. }
            | Error::Unsupported { line, .. }
            | Error::Undefined { line, .. }
            | Error::Encrypted { line, .. } => Some(*line),
            _ => None,
        }
    }

    /// The included file the line at fault is in, as the `.include` or
    /// `.lib` that reached it names it; `None` for the text itself or a
    /// refusal with no line. The text names it as well, so this never
    /// changes what a refusal prints.
    pub fn file(&self) -> Option<&str> {
        match self {
            Error::Parse { file, .. }
            | Error::Unsupported { file, .. }
            | Error::Undefined { file, .. }
            | Error::Encrypted { file, .. } => file.as_deref(),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse { line, message, .. } => write!(f, "line {line}: {message}"),
            Error::Unsupported { line, what, .. } => {
                write!(f, "line {line}: {what} isn't supported")
            }
            Error::Undefined {
                line, what, name, ..
            } => {
                write!(f, "line {line}: no {what} {name}")
            }
            Error::Encrypted { line, .. } => {
                write!(f, "line {line}: an encrypted model, which is never read")
            }
            Error::Invalid { element, message } => write!(f, "{element}: {message}"),
            Error::NoConvergence {
                analysis,
                node,
                device,
                iterations,
                continuations,
                time,
            } => {
                write!(
                    f,
                    "{analysis}: no convergence after {iterations} iterations"
                )?;
                if let Some(t) = time {
                    write!(f, " at {t:e} s")?;
                }
                write!(f, ", largest change at {node}")?;
                if let Some(d) = device {
                    write!(f, ", {d} unconverged")?;
                }
                if !continuations.is_empty() {
                    write!(f, " (tried {})", continuations.join(", "))?;
                }
                Ok(())
            }
            Error::TimestepTooSmall { time, step, device } => {
                write!(f, "time step {step:e} s too small at {time:e} s")?;
                if let Some(d) = device {
                    write!(f, " ({d})")?;
                }
                Ok(())
            }
            Error::Singular { unknown } => write!(f, "singular matrix at {unknown}"),
            Error::CapExceeded { cap, limit } => write!(f, "more than {limit} {cap}"),
            Error::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_names_its_code_and_where() {
        let e = Error::Parse {
            line: 3,
            message: "R1 has no value".into(),
            file: None,
        };
        assert_eq!((e.code(), e.line(), e.file()), ("sim_parse", Some(3), None));
        assert_eq!(e.to_string(), "line 3: R1 has no value");
        let e = Error::Encrypted {
            line: 2,
            file: Some("enc.lib".into()),
        };
        assert_eq!((e.line(), e.file()), (Some(2), Some("enc.lib")));
        assert_eq!(
            e.to_string(),
            "line 2: an encrypted model, which is never read"
        );
        let e = Error::NoConvergence {
            analysis: "op",
            node: "v(out)".into(),
            device: Some("d1".into()),
            iterations: 100,
            continuations: vec!["gmin".into(), "source".into()],
            time: None,
        };
        assert_eq!(e.code(), "sim_no_convergence");
        assert_eq!(
            e.to_string(),
            "op: no convergence after 100 iterations, largest change at v(out), d1 unconverged (tried gmin, source)"
        );
        assert_eq!(
            Error::CapExceeded {
                cap: "time_points",
                limit: 10
            }
            .to_string(),
            "more than 10 time_points"
        );
    }
}
