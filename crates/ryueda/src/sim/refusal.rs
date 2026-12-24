//! The engine's refusals as ryueda's (design 1144, 12.C). `ryu-spice`
//! names its refusals' codes as text and its objects as the circuit's
//! names: an include as the text wrote it, a node, an element through
//! its instances (`x1.r2`), an unknown (`v(n3)`, `i(v1)`). A testbench's
//! circuit is ryueda's own text, so ryueda knows what each of those
//! stands for, and [`refusal`] turns the engine's `Error` into a
//! `ryu-doc` one with the code it names and details that name the
//! project's objects: the model file as a project path, the net, the
//! placed part.

use crate::error::{Code, Error};
use serde_json::json;
use std::collections::BTreeMap;

/// What the names of a testbench's circuit stand for: filled by the
/// code that writes the circuit, read by [`refusal`]. Names are
/// lower-case, as the engine gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// Each file the text includes, as its `.include` or `.lib` names
    /// it, to its project path (`library/spice/ryu_i2c.lib`,
    /// `lib/passives/library/spice/r.lib`).
    pub files: BTreeMap<String, String>,
    /// Each node of the circuit to its net's flat reference
    /// (`board:sda`, `board:rail:gnd`).
    pub nodes: BTreeMap<String, String>,
    /// Each element or instance the text writes at its top level to what
    /// it stands for: a placed part's flat reference (`board:s1/u1`), or
    /// the testbench's own source or load (`sim/<bench>/source/v1`).
    pub elements: BTreeMap<String, String>,
    /// Each node that a part left out of the circuit (excluded, or
    /// missing a model) touches: the net as the testbench names it
    /// (`rail:vin`) and those parts, so a singular matrix there can name
    /// them (round sim-1).
    pub left_out: BTreeMap<String, LeftOutNet>,
}

/// A node's net and the parts left out of the circuit that touch it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftOutNet {
    /// The net, design-local (`rail:vin`).
    pub net: String,
    pub parts: Vec<LeftOut>,
}

/// A part left out of the circuit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// Its flat reference (`board:u2`).
    pub component: String,
    pub refdes: Option<String>,
    /// `excluded` or `missing`.
    pub how: &'static str,
}

impl LeftOut {
    pub(crate) fn json(&self) -> serde_json::Value {
        let mut v = json!({"component": self.component, "how": self.how});
        if let Some(r) = &self.refdes {
            v["refdes"] = json!(r);
        }
        v
    }
}

impl Names {
    /// `file` as a project path, or as written when the circuit's text
    /// didn't include it by that name (an include inside a model file).
    pub fn file(&self, file: &str) -> String {
        self.files
            .get(file)
            .cloned()
            .unwrap_or_else(|| file.to_owned())
    }

    /// The net an unknown is the voltage of (`v(n3)`), if it is a node
    /// of the text's top level.
    pub fn net(&self, unknown: &str) -> Option<&str> {
        let node = unknown.strip_prefix("v(")?.strip_suffix(')')?;
        self.nodes.get(node).map(String::as_str)
    }

    /// The parts left out that touch the node an unknown is the voltage
    /// of (`v(n3)`), if any.
    pub fn left_out(&self, unknown: &str) -> Option<&LeftOutNet> {
        let node = unknown.strip_prefix("v(")?.strip_suffix(')')?;
        self.left_out.get(node).filter(|l| !l.parts.is_empty())
    }

    /// What a device (`x1.r2`, `d1`), or an unknown of one (`i(v1)`,
    /// `i(l1#2)`, `v(d1#internal)`), stands for: its top-level element
    /// or instance's entry.
    pub fn component(&self, name: &str) -> Option<&str> {
        let inner = ["i(", "v("]
            .iter()
            .find_map(|p| name.strip_prefix(p).and_then(|r| r.strip_suffix(')')))
            .unwrap_or(name);
        let device = inner.split('#').next().unwrap_or(inner);
        let top = device.split('.').next().unwrap_or(device);
        self.elements.get(top).map(String::as_str)
    }
}

/// The `ryu-doc` code the engine names (`Error::code`).
pub fn code(e: &ryu_spice::Error) -> Code {
    serde_json::from_value(json!(e.code())).unwrap_or(Code::Internal)
}

/// `e`, from the run of testbench `sim`, as ryueda's refusal: the code
/// `e` names, its text, and its objects in `details` (the file a line is
/// in, as a project path; the net of an unknown; the placed part of a
/// device). `cancelled` has no details here: a run cancelled through the
/// session answers the job's own refusal, which names its token.
pub fn refusal(e: &ryu_spice::Error, sim: &str, names: &Names) -> Error {
    use ryu_spice::Error as E;
    let code = code(e);
    if code == Code::Cancelled {
        return Error::new(code, e.to_string());
    }
    let mut out = Error::new(code, format!("testbench {sim}: {e}")).with("sim", sim);
    let file = |out: Error| match e.file() {
        Some(f) => out.with("file", names.file(f)),
        None => out,
    };
    let device = |out: Error, device: &Option<String>| match device {
        Some(d) => {
            let out = out.with("device", d);
            match names.component(d) {
                Some(c) => out.with("component", c),
                None => out,
            }
        }
        None => out,
    };
    match e {
        E::Parse { line, .. } | E::Encrypted { line, .. } => {
            out = file(out.with("line", line));
        }
        E::Unsupported { line, what, .. } => {
            out = file(out.with("line", line).with("what", what));
        }
        E::Undefined {
            line, what, name, ..
        } => {
            // The text names the file as `name (in f)`; the detail is the
            // name alone.
            let bare = name.split(" (in ").next().unwrap_or(name);
            out = file(out.with("line", line).with("what", what).with("name", bare));
        }
        E::Invalid { element, .. } => {
            out = out.with("element", element);
            if let Some(c) = names.component(element) {
                out = out.with("component", c);
            }
        }
        E::NoConvergence {
            analysis,
            node,
            device: d,
            iterations,
            continuations,
            time,
        } => {
            out = out
                .with("analysis", analysis)
                .with("node", node)
                .with("iterations", iterations)
                .with("continuations", continuations);
            if let Some(n) = names.net(node) {
                out = out.with("net", n);
            }
            if let Some(t) = time {
                out = out.with("time", t);
            }
            out = device(out, d);
        }
        E::TimestepTooSmall {
            time,
            step,
            device: d,
        } => {
            out = device(out.with("time", time).with("step", step), d);
        }
        E::Singular { unknown } => {
            out = out.with("unknown", unknown);
            if let Some(n) = names.net(unknown) {
                out = out.with("net", n);
            } else if let Some(c) = names.component(unknown) {
                out = out.with("component", c);
            }
            // A net that a part left out touches may have lost its only
            // DC path with it: name the parts, and suggest a source.
            if let Some(l) = names.left_out(unknown) {
                let parts: Vec<String> = l
                    .parts
                    .iter()
                    .map(|p| {
                        format!(
                            "{} ({})",
                            p.refdes.as_deref().unwrap_or(&p.component),
                            p.how
                        )
                    })
                    .collect();
                let (them, verb) = if parts.len() == 1 {
                    ("the part", "is")
                } else {
                    ("the parts", "are")
                };
                out.message = format!(
                    "{}; {} {verb} left out of the circuit and touch{} {}, which may have no \
                     DC path without {}: add a source on {}, or bind {them}",
                    out.message,
                    parts.join(", "),
                    if parts.len() == 1 { "es" } else { "" },
                    l.net,
                    if parts.len() == 1 { "it" } else { "them" },
                    l.net,
                );
                out = out.with(
                    "left_out",
                    l.parts.iter().map(LeftOut::json).collect::<Vec<_>>(),
                );
            }
        }
        E::CapExceeded { cap, limit } => {
            out = out.with("cap", cap).with("limit", limit);
        }
        E::Cancelled => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_spice::Error as E;
    use serde_json::Value;

    fn names() -> Names {
        Names {
            files: [(
                "ryu_i2c.lib".to_owned(),
                "library/spice/ryu_i2c.lib".to_owned(),
            )]
            .into(),
            nodes: [
                ("sda".to_owned(), "board:sda".to_owned()),
                ("n3".to_owned(), "board:rail:v3v3".to_owned()),
            ]
            .into(),
            elements: [
                ("xu1".to_owned(), "board:s1/u1".to_owned()),
                ("r1".to_owned(), "board:r1".to_owned()),
                ("v1".to_owned(), "sim/i2c/source/v1".to_owned()),
            ]
            .into(),
            left_out: [(
                "rail_vin".to_owned(),
                LeftOutNet {
                    net: "rail:vin".to_owned(),
                    parts: vec![LeftOut {
                        component: "board:u2".to_owned(),
                        refdes: Some("U2".to_owned()),
                        how: "excluded",
                    }],
                },
            )]
            .into(),
        }
    }

    fn details(e: &Error) -> Value {
        ryu_doc::error::details::check(e);
        e.details.clone()
    }

    #[test]
    fn every_engine_refusal_takes_the_code_it_names() {
        let refusals = [
            E::Parse {
                line: 1,
                message: "no analysis".into(),
                file: None,
            },
            E::Unsupported {
                line: 2,
                what: ".control".into(),
                file: None,
            },
            E::Undefined {
                line: 3,
                what: "model",
                name: "dq".into(),
                file: None,
            },
            E::Encrypted {
                line: 4,
                file: None,
            },
            E::Invalid {
                element: "r1".into(),
                message: "resistance 0".into(),
            },
            E::NoConvergence {
                analysis: "op",
                node: "v(sda)".into(),
                device: None,
                iterations: 100,
                continuations: vec![],
                time: None,
            },
            E::TimestepTooSmall {
                time: 1e-6,
                step: 1e-18,
                device: None,
            },
            E::Singular {
                unknown: "v(sda)".into(),
            },
            E::CapExceeded {
                cap: "time_points",
                limit: 10,
            },
            E::Cancelled,
        ];
        for e in &refusals {
            let r = refusal(e, "i2c", &names());
            assert_eq!(json!(r.code), json!(e.code()), "{e:?}");
            assert_ne!(r.code, Code::Internal);
            details(&r);
        }
    }

    #[test]
    fn a_refusal_inside_a_model_file_names_the_file_as_a_project_path() {
        let e = E::Parse {
            line: 7,
            message: "ryu_i2c.lib: R1 has no value".into(),
            file: Some("ryu_i2c.lib".into()),
        };
        let r = refusal(&e, "i2c", &names());
        assert_eq!(r.code, Code::SimParse);
        assert_eq!(
            details(&r),
            json!({"sim": "i2c", "line": 7, "file": "library/spice/ryu_i2c.lib"})
        );
        assert_eq!(
            r.message,
            "testbench i2c: line 7: ryu_i2c.lib: R1 has no value"
        );
        // A file the text didn't include by name (an include of an
        // include) keeps the name its include wrote.
        let e = E::Undefined {
            line: 2,
            what: "model",
            name: "dx (in inner.lib)".into(),
            file: Some("inner.lib".into()),
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "line": 2, "what": "model", "name": "dx", "file": "inner.lib"})
        );
        // The text itself has no file.
        let e = E::Unsupported {
            line: 9,
            what: ".control".into(),
            file: None,
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "line": 9, "what": ".control"})
        );
    }

    #[test]
    fn unknowns_and_devices_name_their_nets_and_parts() {
        let e = E::NoConvergence {
            analysis: "tran",
            node: "v(sda)".into(),
            device: Some("xu1.d2".into()),
            iterations: 100,
            continuations: vec!["gmin".into(), "source".into()],
            time: Some(2e-6),
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "analysis": "tran", "node": "v(sda)", "net": "board:sda",
                "device": "xu1.d2", "component": "board:s1/u1", "iterations": 100,
                "continuations": ["gmin", "source"], "time": 2e-6})
        );
        let e = E::Singular {
            unknown: "i(v1)".into(),
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "unknown": "i(v1)", "component": "sim/i2c/source/v1"})
        );
        let e = E::Singular {
            unknown: "v(n3)".into(),
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names()))["net"],
            "board:rail:v3v3"
        );
        let e = E::Invalid {
            element: "r1".into(),
            message: "resistance 0".into(),
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "element": "r1", "component": "board:r1"})
        );
        let e = E::TimestepTooSmall {
            time: 1e-6,
            step: 1e-18,
            device: Some("xq9.q1".into()),
        };
        // A device of no part the text names keeps the engine's name alone.
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "time": 1e-6, "step": 1e-18, "device": "xq9.q1"})
        );
        let e = E::CapExceeded {
            cap: "elements",
            limit: 200,
        };
        assert_eq!(
            details(&refusal(&e, "i2c", &names())),
            json!({"sim": "i2c", "cap": "elements", "limit": 200})
        );
    }

    /// Round sim-1: a singular matrix at a net that a part left out
    /// touches names the part and suggests a source on the net.
    #[test]
    fn a_singular_net_names_the_parts_left_out_on_it() {
        let mut n = names();
        n.nodes
            .insert("rail_vin".to_owned(), "board:rail:vin".to_owned());
        let e = E::Singular {
            unknown: "v(rail_vin)".into(),
        };
        let r = refusal(&e, "i2c", &n);
        assert_eq!(
            details(&r),
            json!({"sim": "i2c", "unknown": "v(rail_vin)", "net": "board:rail:vin",
                "left_out": [{"component": "board:u2", "refdes": "U2", "how": "excluded"}]})
        );
        assert_eq!(
            r.message,
            "testbench i2c: singular matrix at v(rail_vin); U2 (excluded) is left out of the \
             circuit and touches rail:vin, which may have no DC path without it: add a source \
             on rail:vin, or bind the part"
        );
        // A net no left-out part touches keeps the plain refusal.
        let e = E::Singular {
            unknown: "v(sda)".into(),
        };
        let r = refusal(&e, "i2c", &n);
        assert_eq!(r.message, "testbench i2c: singular matrix at v(sda)");
        assert!(r.details.get("left_out").is_none());
    }

    #[test]
    fn the_component_of_a_name_is_its_top_level_entry() {
        let n = names();
        assert_eq!(n.component("xu1.x2.r1"), Some("board:s1/u1"));
        assert_eq!(n.component("i(r1#2)"), Some("board:r1"));
        assert_eq!(n.component("v(xu1#internal)"), Some("board:s1/u1"));
        assert_eq!(n.component("q7"), None);
        assert_eq!(n.net("v(sda)"), Some("board:sda"));
        assert_eq!(n.net("v(xu1.mid)"), None);
        assert_eq!(n.net("i(v1)"), None);
    }
}
