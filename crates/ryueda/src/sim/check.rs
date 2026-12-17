//! A component's simulation binding against its symbol and its library's
//! SPICE files (design 1144, 12.A): exactly one of built-in, model or
//! excluded; pins naming the symbol's pins, once each, as many as the
//! model's nodes; a built-in's value in its unit; a model found.

use crate::error::Code;
use crate::fault::Fault;
use crate::libcomp::{Builtin, LibComp, Sim};
use crate::library::Library;
use crate::sim::resolve::{self, Def};
use crate::symbol::{Symbol, pointer_escape};
use ryu_doc::units::Dim;

/// A model's nodes: their names in order, and the counts it takes (a
/// BJT's substrate is optional).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nodes {
    pub names: Vec<String>,
    pub counts: Vec<usize>,
}

impl Nodes {
    fn fixed(names: &[&str]) -> Nodes {
        Nodes {
            names: names.iter().map(|s| s.to_string()).collect(),
            counts: vec![names.len()],
        }
    }
}

/// The nodes a `.model` card of `kind` takes; `None` for a kind the
/// engine doesn't simulate.
pub fn card_nodes(kind: &str) -> Option<Nodes> {
    match kind {
        "d" => Some(Nodes::fixed(&["A", "K"])),
        "npn" | "pnp" => Some(Nodes {
            names: ["C", "B", "E", "S"].map(str::to_owned).to_vec(),
            counts: vec![3, 4],
        }),
        "nmos" | "pmos" => Some(Nodes::fixed(&["D", "G", "S", "B"])),
        _ => None,
    }
}

/// The nodes a binding's model has, or why they can't be known: a
/// refusal, or `sim_model_unsupported` (a warning) for a card the engine
/// doesn't take. `Ok(None)` for an exclusion.
pub fn nodes(sim: &Sim, lib: &Library) -> Result<Option<Nodes>, Fault> {
    if let Some(b) = sim.builtin {
        return Ok(Some(Nodes::fixed(b.nodes())));
    }
    let Some(m) = &sim.model else { return Ok(None) };
    let found = resolve::find(lib, &m.file, &m.name)?;
    match found.def {
        Def::Subckt(s) => Ok(Some(Nodes {
            names: s.ports.clone(),
            counts: vec![s.ports.len()],
        })),
        Def::Model(card) => card_nodes(&card.kind).map(Some).ok_or_else(|| {
            Fault::warning(
                Code::SimModelUnsupported,
                format!(
                    "{} is a .model of type {}, which ryueda doesn't simulate",
                    card.name, card.kind
                ),
            )
            .with("file", found.file)
            .with("name", &card.name)
            .with("kind", &card.kind)
        }),
    }
}

/// The parameter a built-in's value may be given by, and its unit.
pub(crate) fn value_key(b: Builtin) -> Option<(&'static str, Dim, &'static str)> {
    match b {
        Builtin::R => Some(("r", Dim::RESISTANCE, "Ohm")),
        Builtin::C => Some(("c", Dim::CAPACITANCE, "F")),
        Builtin::L => Some(("l", Dim::INDUCTANCE, "H")),
        Builtin::V => Some(("dc", Dim::VOLTAGE, "V")),
        Builtin::I => Some(("dc", Dim::CURRENT, "A")),
        Builtin::D => None,
    }
}

fn identifier(k: &str) -> bool {
    let mut b = k.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// What a component's binding finds; nothing without one.
pub fn check(c: &LibComp, symbol: Option<&Symbol>, lib: &Library) -> Vec<Fault> {
    let Some(sim) = &c.sim else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let kinds = usize::from(sim.builtin.is_some())
        + usize::from(sim.model.is_some())
        + usize::from(sim.exclude);
    if kinds != 1 || (sim.exclude && (!sim.pins.is_empty() || !sim.params.is_empty())) {
        out.push(
            Fault::error(
                Code::InvalidDocument,
                "a simulation binding is exactly one of builtin, model or exclude, and an exclusion has no pins or params",
            )
            .with("pointer", "/sim"),
        );
        return out;
    }
    for (k, v) in &sim.params {
        if !identifier(k) || v.trim().is_empty() {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("parameter {k:?} needs a SPICE name and a value"),
                )
                .with("pointer", format!("/sim/params/{}", pointer_escape(k))),
            );
        }
    }
    if let Some(b) = sim.builtin
        && let Some((key, dim, unit)) = value_key(b)
    {
        let (text, ptr) = match sim.params.get(key) {
            Some(v) => (v.as_str(), format!("/sim/params/{key}")),
            None => (c.value.as_str(), "/value".to_owned()),
        };
        if !text.trim().is_empty() && crate::sim::value::read(text, dim).is_none() {
            // A library's value is often a placeholder each placement
            // replaces (KiCad's `Battery`), so the component's own is a
            // warning, judged again on the placed value when a testbench
            // runs (12.C); a binding's own parameter is an error.
            let msg = format!("{text:?} isn't a value in {unit}");
            let fault = if ptr == "/value" {
                Fault::warning(Code::SimValueInvalid, msg)
            } else {
                Fault::error(Code::SimValueInvalid, msg)
            };
            out.push(
                fault
                    .with("pointer", ptr)
                    .with("value", text)
                    .with("builtin", b.as_str())
                    .with("unit", unit),
            );
        }
    }
    let nodes = match nodes(sim, lib) {
        Ok(Some(n)) => n,
        Ok(None) => return out,
        Err(f) => {
            out.push(f.with("pointer", "/sim/model"));
            return out;
        }
    };
    let mut seen = std::collections::BTreeSet::new();
    for (i, pin) in sim.pins.iter().enumerate() {
        let missing = symbol.is_some_and(|s| !s.pins.contains_key(pin));
        if missing || !seen.insert(pin) {
            out.push(
                Fault::error(
                    Code::SimPinMap,
                    if missing {
                        format!("the symbol has no pin {pin}")
                    } else {
                        format!("pin {pin} is mapped twice")
                    },
                )
                .with("pointer", format!("/sim/pins/{i}"))
                .with("pin", pin)
                .with("pins", &sim.pins),
            );
        }
    }
    if !nodes.counts.contains(&sim.pins.len()) {
        out.push(
            Fault::error(
                Code::SimPinMap,
                format!(
                    "{} pins for a model of {:?} nodes",
                    sim.pins.len(),
                    nodes.counts
                ),
            )
            .with("pointer", "/sim/pins")
            .with("pins", &sim.pins)
            .with("expected", &nodes.counts)
            .with("nodes", &nodes.names),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libcomp::{Builtin, ModelRef, Sim, tests::r_100k};
    use crate::sim::resolve::tests::lib_with;
    use crate::symbol::tests::resistor;

    fn codes(sim: Sim, value: &str) -> Vec<(Code, bool, String)> {
        let lib = lib_with(&[(
            "m.lib",
            ".subckt OP a b\n.ends\n.model DX D\n.model QX npn\n.model JX njf\n",
        )]);
        let mut c = r_100k();
        c.value = value.into();
        c.sim = Some(sim);
        check(&c, Some(&resistor()), &lib)
            .into_iter()
            .map(|f| {
                (
                    f.error.code,
                    f.is_error(),
                    f.error.details["pointer"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    }

    fn b(builtin: Builtin, pins: &[&str]) -> Sim {
        Sim {
            builtin: Some(builtin),
            pins: pins.iter().map(|p| p.to_string()).collect(),
            ..Sim::default()
        }
    }

    fn m(name: &str, pins: &[&str]) -> Sim {
        Sim {
            model: Some(ModelRef {
                file: "m.lib".into(),
                name: name.into(),
            }),
            pins: pins.iter().map(|p| p.to_string()).collect(),
            ..Sim::default()
        }
    }

    #[test]
    fn sound_bindings_find_nothing() {
        assert_eq!(codes(b(Builtin::R, &["1", "2"]), "100k"), []);
        assert_eq!(codes(m("op", &["2", "1"]), ""), []);
        assert_eq!(codes(m("DX", &["1", "2"]), ""), []);
        assert_eq!(
            codes(
                Sim {
                    exclude: true,
                    ..Sim::default()
                },
                ""
            ),
            []
        );
        // An empty value is each placement's to give (12.C).
        assert_eq!(codes(b(Builtin::R, &["1", "2"]), ""), []);
    }

    #[test]
    fn faults_say_where() {
        let p = |s: &str| s.to_owned();
        assert_eq!(
            codes(b(Builtin::R, &["1", "3"]), "1k"),
            [(Code::SimPinMap, true, p("/sim/pins/1"))]
        );
        assert_eq!(
            codes(b(Builtin::R, &["1", "1"]), "1k"),
            [(Code::SimPinMap, true, p("/sim/pins/1"))]
        );
        assert_eq!(
            codes(b(Builtin::R, &["1"]), "1k"),
            [(Code::SimPinMap, true, p("/sim/pins"))]
        );
        assert_eq!(
            codes(b(Builtin::C, &["1", "2"]), "lots"),
            [(Code::SimValueInvalid, false, p("/value"))]
        );
        let mut with_param = b(Builtin::R, &["1", "2"]);
        with_param.params.insert("r".into(), "x".into());
        assert_eq!(
            codes(with_param, "1k"),
            [(Code::SimValueInvalid, true, p("/sim/params/r"))]
        );
        assert_eq!(
            codes(m("QX", &["1", "2"]), ""),
            [(Code::SimPinMap, true, p("/sim/pins"))]
        );
        assert_eq!(
            codes(m("JX", &["1", "2"]), ""),
            [(Code::SimModelUnsupported, false, p("/sim/model"))]
        );
        assert_eq!(
            codes(m("NONE", &["1", "2"]), ""),
            [(Code::SimModelNotFound, true, p("/sim/model"))]
        );
        assert_eq!(
            codes(Sim::default(), ""),
            [(Code::InvalidDocument, true, p("/sim"))]
        );
        let mut two = b(Builtin::R, &["1", "2"]);
        two.exclude = true;
        assert_eq!(codes(two, ""), [(Code::InvalidDocument, true, p("/sim"))]);
        let mut bad_key = b(Builtin::D, &["1", "2"]);
        bad_key.params.insert("1x".into(), "2".into());
        assert_eq!(
            codes(bad_key, ""),
            [(Code::InvalidDocument, true, p("/sim/params/1x"))]
        );
    }
}
