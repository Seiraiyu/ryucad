//! KiCad 7–9's `Sim.*` symbol fields as a simulation binding (ryueda
//! 12.A). Built-ins bind at once; a model in a file waits for the file's
//! deck (its ports give a subcircuit's node order); what ryueda can't
//! simulate, or can't map exactly, is dropped with the field and the
//! reason (`import_sim_model_dropped`), never kept as parameters.
//!
//! KiCad 9's own libraries name pins `+ -` (R, C, L, V, I), `K A` (D),
//! `C B E` (NPN, PNP), `D G S B` (NMOS, PMOS), and a subcircuit's ports by
//! name; `Sim.Enable "0"` disables a symbol, and `kicad_builtin_*` names
//! are KiCad's own models.

use crate::libcmd::natural;
use crate::libcomp::{Builtin, ModelRef, Sim};
use crate::sim::check::card_nodes;
use std::collections::BTreeMap;

/// Whether a property is KiCad's simulation data (taken here, never a
/// parameter).
pub fn consumed(key: &str) -> bool {
    key.starts_with("Sim.") || key.starts_with("Spice_")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// No simulation fields.
    Nothing,
    Bind(Sim),
    /// A model in `library`, bound once its deck is read.
    File(FileModel),
    Drop {
        field: String,
        /// A word agents branch on: `import_sim_model_dropped`'s
        /// `details.reason` (see [`REASONS`]).
        reason: &'static str,
        /// The same in a sentence, for the message.
        why: String,
    },
}

/// Every word an `import_sim_model_dropped` from a KiCad import gives as
/// its reason.
pub const REASONS: &[&str] = &[
    "spice6",
    "no_device",
    "kicad_builtin",
    "unreadable",
    "waveform",
    "pin_map",
    "no_library",
    "unsupported",
    "not_defined",
    "kind_mismatch",
    "extension",
    "name_taken",
    // Altium's SIM models, kept in model files no pinned project lists
    // (ryueda 22.C, question altium-sim).
    "no_model_file",
];

#[derive(Clone, Debug, PartialEq)]
pub struct FileModel {
    /// `Sim.Library` as written.
    pub library: String,
    pub name: String,
    /// `SUBCKT`, or a device (`D`, `NPN` …) bound to a `.model` card.
    pub device: String,
    /// `Sim.Pins`: symbol pin to model pin, or `None` for KiCad's default.
    pub map: Option<Vec<(String, String)>>,
    pub symbol_pins: Vec<String>,
    pub params: BTreeMap<String, String>,
}

/// `k=v` pairs, whitespace-separated, values optionally in double quotes.
pub fn pairs(text: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (k, after) = rest.split_once('=')?;
        let k = k.trim();
        if k.is_empty() || k.contains(char::is_whitespace) {
            return None;
        }
        let after = after.trim_start();
        let (v, next) = if let Some(q) = after.strip_prefix('"') {
            let end = q.find('"')?;
            (&q[..end], &q[end + 1..])
        } else {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        out.push((k.to_owned(), v.to_owned()));
        rest = next.trim_start();
    }
    Some(out)
}

fn drop(field: &str, reason: &'static str, why: impl Into<String>) -> Plan {
    debug_assert!(REASONS.contains(&reason), "{reason}");
    Plan::Drop {
        field: field.to_owned(),
        reason,
        why: why.into(),
    }
}

/// Symbol pins in the order of `nodes`, from `map` (model pin names
/// compared ASCII case-insensitively) or the symbol's pins in natural
/// order; `counts` the node counts allowed (the leading nodes are taken).
fn order(
    map: &Option<Vec<(String, String)>>,
    symbol_pins: &[String],
    nodes: &[String],
    counts: &[usize],
) -> Result<Vec<String>, String> {
    match map {
        Some(map) => {
            let mut out = Vec::new();
            for node in nodes {
                match map.iter().find(|(_, m)| m.eq_ignore_ascii_case(node)) {
                    Some((pin, _)) => out.push(pin.clone()),
                    None => break,
                }
            }
            if counts.contains(&out.len()) && out.len() == map.len() {
                Ok(out)
            } else {
                Err(format!(
                    "Sim.Pins doesn't map the model's nodes {nodes:?} in a count it takes {counts:?}"
                ))
            }
        }
        None => {
            let mut pins = symbol_pins.to_vec();
            pins.sort_by(|a, b| natural(a, b));
            if counts.contains(&pins.len()) {
                Ok(pins)
            } else {
                Err(format!(
                    "{} symbol pins for a model of {counts:?} nodes",
                    pins.len()
                ))
            }
        }
    }
}

fn lower(params: Vec<(String, String)>) -> BTreeMap<String, String> {
    params
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .collect()
}

/// What a symbol's properties ask for.
pub fn plan(props: &[(String, String)], exclude: bool, symbol_pins: &[String]) -> Plan {
    let get = |k: &str| props.iter().find(|(p, _)| p == k).map(|(_, v)| v.as_str());
    if exclude || get("Sim.Enable") == Some("0") {
        return Plan::Bind(Sim {
            exclude: true,
            ..Sim::default()
        });
    }
    let Some(device) = get("Sim.Device").map(str::to_ascii_uppercase) else {
        return match props.iter().find(|(k, _)| consumed(k)) {
            Some((k, _)) if k.starts_with("Spice_") => drop(
                k,
                "spice6",
                "KiCad 6's Spice fields aren't read; KiCad 7 and later convert them to Sim.*",
            ),
            Some((k, _)) => drop(k, "no_device", "Sim fields without Sim.Device"),
            None => Plan::Nothing,
        };
    };
    let ty = get("Sim.Type").unwrap_or("").to_ascii_uppercase();
    let library = get("Sim.Library").filter(|s| !s.is_empty());
    let name = get("Sim.Name").filter(|s| !s.is_empty());
    if name.is_some_and(|n| n.starts_with("kicad_builtin_")) {
        return drop(
            "Sim.Name",
            "kicad_builtin",
            "KiCad's own built-in model, which has no SPICE text",
        );
    }
    let Some(params) = pairs(get("Sim.Params").unwrap_or("")) else {
        return drop(
            "Sim.Params",
            "unreadable",
            "Sim.Params isn't name=value pairs",
        );
    };
    let map = match get("Sim.Pins") {
        None => None,
        Some(t) => match pairs(t) {
            Some(m) => Some(m),
            None => return drop("Sim.Pins", "unreadable", "Sim.Pins isn't pin=node pairs"),
        },
    };
    let builtin = match (device.as_str(), ty.as_str(), library) {
        ("R", "", None) => Some(Builtin::R),
        ("C", "", None) => Some(Builtin::C),
        ("L", "", None) => Some(Builtin::L),
        ("V", "" | "DC", None) => Some(Builtin::V),
        ("I", "" | "DC", None) => Some(Builtin::I),
        ("D", "", None) => Some(Builtin::D),
        ("V" | "I", _, None) => {
            return drop(
                "Sim.Type",
                "waveform",
                format!(
                    "a source of Sim.Type {ty}: its waveform belongs in a testbench (ryueda 12.C)"
                ),
            );
        }
        _ => None,
    };
    if let Some(b) = builtin {
        let nodes: Vec<String> = b.nodes().iter().map(|s| s.to_string()).collect();
        return match order(&map, symbol_pins, &nodes, &[2]) {
            Ok(pins) => Plan::Bind(Sim {
                builtin: Some(b),
                pins,
                params: lower(params),
                ..Sim::default()
            }),
            Err(why) => drop("Sim.Pins", "pin_map", why),
        };
    }
    match (device.as_str(), library, name) {
        ("D" | "NPN" | "PNP" | "NMOS" | "PMOS" | "SUBCKT", None, _) if ty.is_empty() => drop(
            "Sim.Device",
            "no_library",
            format!(
                "a {device} with no model file (Sim.Library): bind one with libcomp sim set --model FILE:NAME"
            ),
        ),
        ("D" | "NPN" | "PNP" | "NMOS" | "PMOS" | "SUBCKT", Some(l), Some(n)) => {
            Plan::File(FileModel {
                library: l.to_owned(),
                name: n.to_owned(),
                device: device.clone(),
                map,
                symbol_pins: symbol_pins.to_vec(),
                params: lower(params),
            })
        }
        _ => drop(
            "Sim.Device",
            "unsupported",
            format!(
                "ryueda has no model for Sim.Device {device}{}{ty}",
                if ty.is_empty() { "" } else { " of Sim.Type " }
            ),
        ),
    }
}

impl FileModel {
    /// The binding, once the file's deck is read and stored as `file`;
    /// else the reason's word (see [`REASONS`]) and a sentence.
    pub fn finish(
        &self,
        deck: &ryu_spice::deck::Deck,
        file: &str,
    ) -> Result<Sim, (&'static str, String)> {
        let (nodes, counts): (Vec<String>, Vec<usize>) = if self.device == "SUBCKT" {
            let s = deck.subckt(&self.name).ok_or_else(|| {
                (
                    "not_defined",
                    format!("{file} defines no subcircuit {}", self.name),
                )
            })?;
            (s.ports.clone(), vec![s.ports.len()])
        } else {
            let card = deck
                .models
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(&self.name))
                .ok_or_else(|| {
                    (
                        "not_defined",
                        format!("{file} defines no .model {}", self.name),
                    )
                })?;
            if card.kind != self.device.to_ascii_lowercase() {
                return Err((
                    "kind_mismatch",
                    format!(
                        "{} is a .model {}, not {}",
                        self.name, card.kind, self.device
                    ),
                ));
            }
            let n = card_nodes(&card.kind).ok_or_else(|| {
                (
                    "unsupported",
                    format!("ryueda doesn't simulate .model {}", card.kind),
                )
            })?;
            (n.names, n.counts)
        };
        let pins =
            order(&self.map, &self.symbol_pins, &nodes, &counts).map_err(|w| ("pin_map", w))?;
        Ok(Sim {
            model: Some(ModelRef {
                file: file.to_owned(),
                name: self.name.clone(),
            }),
            pins,
            params: self.params.clone(),
            ..Sim::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libcomp::Builtin;

    fn props(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    fn pins(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn built_ins_bind_at_once() {
        let p = plan(
            &props(&[
                ("Sim.Device", "R"),
                ("Sim.Pins", "1=+ 2=-"),
                ("Sim.Params", "r=10k"),
            ]),
            false,
            &pins(&["1", "2"]),
        );
        let Plan::Bind(s) = p else { panic!("{p:?}") };
        assert_eq!(
            (s.builtin, s.pins.clone(), s.params["r"].as_str()),
            (Some(Builtin::R), pins(&["1", "2"]), "10k")
        );
        let Plan::Bind(d) = plan(
            &props(&[("Sim.Device", "D"), ("Sim.Pins", "1=K 2=A")]),
            false,
            &pins(&["1", "2"]),
        ) else {
            panic!()
        };
        assert_eq!((d.builtin, d.pins), (Some(Builtin::D), pins(&["2", "1"])));
        let Plan::Bind(v) = plan(
            &props(&[
                ("Sim.Device", "V"),
                ("Sim.Type", "DC"),
                ("Sim.Params", "dc=\"3.3\""),
            ]),
            false,
            &pins(&["1", "2"]),
        ) else {
            panic!()
        };
        assert_eq!(v.params["dc"], "3.3");
        let Plan::Bind(x) = plan(&props(&[("Sim.Enable", "0")]), false, &pins(&["1"])) else {
            panic!()
        };
        assert!(x.exclude);
        let Plan::Bind(y) = plan(&[], true, &pins(&["1"])) else {
            panic!()
        };
        assert!(y.exclude);
        assert!(matches!(
            plan(&props(&[("Value", "10k")]), false, &pins(&["1", "2"])),
            Plan::Nothing
        ));
    }

    #[test]
    fn files_wait_for_their_deck() {
        let p = plan(
            &props(&[
                ("Sim.Device", "SUBCKT"),
                ("Sim.Library", "op.lib"),
                ("Sim.Name", "OP"),
                ("Sim.Pins", "1=out 2=in- 3=in+"),
            ]),
            false,
            &pins(&["1", "2", "3"]),
        );
        let Plan::File(f) = p else { panic!("{p:?}") };
        let deck = ryu_spice::deck::read(b".subckt OP in+ in- out\n.ends\n");
        let s = f.finish(&deck, "op.lib").unwrap();
        assert_eq!(s.pins, pins(&["3", "2", "1"]));
        assert_eq!(s.model.unwrap().file, "op.lib");
        let q = plan(
            &props(&[
                ("Sim.Device", "NPN"),
                ("Sim.Library", "q.lib"),
                ("Sim.Name", "Q1"),
                ("Sim.Pins", "1=E 2=B 3=C"),
            ]),
            false,
            &pins(&["1", "2", "3"]),
        );
        let Plan::File(f) = q else { panic!() };
        assert_eq!(
            f.finish(&ryu_spice::deck::read(b".model Q1 npn\n"), "q.lib")
                .unwrap()
                .pins,
            pins(&["3", "2", "1"])
        );
        assert!(
            f.finish(&ryu_spice::deck::read(b".model Q2 npn\n"), "q.lib")
                .is_err()
        );
    }

    #[test]
    fn what_cant_map_is_dropped_with_its_field() {
        // Each with the word agents branch on, never a sentence (#1484).
        for (list, field, word) in [
            (
                vec![("Sim.Device", "V"), ("Sim.Type", "SIN")],
                "Sim.Type",
                "waveform",
            ),
            (
                vec![("Sim.Device", "NPN"), ("Sim.Type", "GUMMELPOON")],
                "Sim.Device",
                "unsupported",
            ),
            (vec![("Sim.Device", "SPICE")], "Sim.Device", "unsupported"),
            (vec![("Sim.Device", "NPN")], "Sim.Device", "no_library"),
            (
                vec![
                    ("Sim.Device", "SUBCKT"),
                    ("Sim.Name", "kicad_builtin_opamp_dual"),
                ],
                "Sim.Name",
                "kicad_builtin",
            ),
            (vec![("Spice_Primitive", "R")], "Spice_Primitive", "spice6"),
            (vec![("Sim.Pins", "1=+")], "Sim.Pins", "no_device"),
            (
                vec![("Sim.Device", "R"), ("Sim.Params", "r")],
                "Sim.Params",
                "unreadable",
            ),
            (
                vec![("Sim.Device", "R"), ("Sim.Pins", "1=x 2=y")],
                "Sim.Pins",
                "pin_map",
            ),
        ] {
            let p = plan(&props(&list), false, &pins(&["1", "2"]));
            let Plan::Drop {
                field: f, reason, ..
            } = &p
            else {
                panic!("{list:?}: {p:?}")
            };
            assert_eq!((f.as_str(), *reason), (field, word), "{list:?}");
            assert!(REASONS.contains(reason));
        }
        let f = FileModel {
            library: "q.lib".into(),
            name: "Q1".into(),
            device: "NPN".into(),
            map: None,
            symbol_pins: pins(&["1", "2", "3"]),
            params: BTreeMap::new(),
        };
        for (deck, word) in [
            (&b".model Q2 npn\n"[..], "not_defined"),
            (b".model Q1 pnp\n", "kind_mismatch"),
            (b".model Q1 npn\n", "ok"),
        ] {
            let got = f.finish(&ryu_spice::deck::read(deck), "q.lib");
            assert_eq!(got.err().map_or("ok", |e| e.0), word);
        }
        let g = FileModel {
            device: "SUBCKT".into(),
            ..f.clone()
        };
        let got = g.finish(&ryu_spice::deck::read(b".subckt Q1 a b\n.ends\n"), "q.lib");
        assert_eq!(got.unwrap_err().0, "pin_map");
        assert!(consumed("Sim.Device") && consumed("Spice_Model") && !consumed("Simulator"));
    }
}
