//! A KiCad project's library: each embedded symbol a ryueda symbol, and
//! a library component per kind of part its instances are. Instances
//! group by symbol, footprint, value, maker, part number and offers, so a
//! generic `Device:R` used at three values gives three library
//! components, each with its value and part number, as ryueda's BOM and
//! part data expect.

use super::hier::{Built, CompInfo};
use super::import::{component, prefix_letters};
use super::symbol::Item;
use crate::error::Code;
use crate::import::model::{Key, LibCompSpec, Library, Note};
use crate::libcomp::LibRef;
use std::collections::BTreeMap;

/// The text stage 0 makes a library item's ID from: `<lib> <name>`.
pub fn item_key(lib_id: &str) -> String {
    match lib_id.split_once(':') {
        Some((l, n)) => format!("{l} {n}"),
        None => lib_id.to_owned(),
    }
}

/// An instance's properties over its symbol's, KiCad's simulation
/// fields taken out (and named).
fn merged(it: &Item, info: &CompInfo) -> (Vec<(String, String)>, Vec<String>) {
    let mut props = it.properties.clone();
    for (k, v) in &info.properties {
        match props.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = v.clone(),
            None => props.push((k.clone(), v.clone())),
        }
    }
    let sim: Vec<String> = props
        .iter()
        .filter(|(k, _)| k.starts_with("Sim.") || k.starts_with("Spice_"))
        .map(|(k, _)| k.clone())
        .collect();
    props.retain(|(k, _)| !(k.starts_with("Sim.") || k.starts_with("Spice_")));
    (props, sim)
}

/// What stage 0 makes of properties: value, maker, part number, offers
/// and parameters (its symbol and footprints are the writer's).
fn fields_of(props: &[(String, String)]) -> crate::libcomp::LibComp {
    let placeholder = crate::id::Id::parse("x", "placeholder").expect("an ID");
    component(props, LibRef::local(placeholder), Vec::new())
}

fn prop<'a>(props: &'a [(String, String)], name: &str) -> &'a str {
    props
        .iter()
        .find(|(k, _)| k == name)
        .map_or("", |(_, v)| v.as_str())
}

/// The library and each component's library component, filled into
/// `built`'s design; `symbols` each file's embedded items.
pub fn group(
    built: &mut Built,
    symbols: &BTreeMap<String, BTreeMap<String, Item>>,
    notes: &mut Vec<Note>,
) -> Library {
    let mut lib = Library::default();
    // Symbols, by their library and name; a second drawing under one name
    // (two files embedding it differently) takes its file's name too.
    let mut sym_key: BTreeMap<(String, String), String> = BTreeMap::new();
    for info in built.comps.values() {
        let it = &symbols[&info.file][&info.lib_name];
        let Some(sym) = &it.symbol else { continue };
        let key = item_key(&info.lib_name);
        let mut s = sym.clone();
        let prefix = match prefix_letters(prop(&it.properties, "Reference")) {
            l if l.is_empty() => "U".to_owned(),
            l => l,
        };
        let words = format!(
            "{} {} {}",
            prop(&it.properties, "ki_keywords"),
            prop(&it.properties, "Description"),
            prop(&it.properties, "ki_description")
        );
        s.class = crate::standards::Class::classify(&prefix, &words);
        let key = match lib.symbols.get(&key) {
            Some(held) if *held != s => {
                let stem = info.file.trim_end_matches(".kicad_sch");
                format!("{key} {stem}")
            }
            _ => key,
        };
        lib.symbols.entry(key.clone()).or_insert(s);
        sym_key.insert((info.file.clone(), info.lib_name.clone()), key);
    }
    // Library components by kind of part.
    struct Part {
        ck: Key,
        props: Vec<(String, String)>,
        sym: String,
        footprint: Option<String>,
    }
    let mut groups: BTreeMap<String, Vec<Part>> = BTreeMap::new();
    let mut sim_noted: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (ck, info) in &built.comps {
        let it = &symbols[&info.file][&info.lib_name];
        let Some(sym) = sym_key.get(&(info.file.clone(), info.lib_name.clone())) else {
            continue;
        };
        let (props, sim) = merged(it, info);
        let c = fields_of(&props);
        let footprint = match prop(&props, "Footprint") {
            "" => None,
            f => Some(item_key(f)),
        };
        let offers: Vec<String> = c
            .offers
            .iter()
            .map(|o| format!("{}={}", o.supplier, o.sku))
            .collect();
        let full = format!(
            "{sym}\u{0}{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
            footprint.clone().unwrap_or_default(),
            c.value,
            c.manufacturer,
            c.mpn,
            offers.join(",")
        );
        if !sim.is_empty() {
            sim_noted.entry(full.clone()).or_insert(sim);
        }
        groups.entry(full).or_default().push(Part {
            ck: ck.clone(),
            props,
            sym: sym.clone(),
            footprint,
        });
    }
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    for (full, parts) in groups {
        let first = &parts[0];
        let value = prop(&first.props, "Value");
        let base = if value.is_empty() {
            first.sym.clone()
        } else {
            format!("{} {value}", first.sym)
        };
        let n = taken.entry(base.clone()).or_default();
        *n += 1;
        let key = if *n == 1 { base } else { format!("{base} {n}") };
        let fields = fields_of(&first.props);
        if let Some(sim) = sim_noted.get(&full) {
            for field in sim {
                notes.push(
                    Note::warning(
                        Code::ImportSimModelDropped,
                        "library",
                        &key,
                        "a simulation field: the design import doesn't bind simulation models yet; `ryueda import kicad --spice DIR` on the symbol library does",
                    )
                    .with("field", field)
                    .with("reason", "no_binding"),
                );
            }
        }
        lib.components.insert(
            key.clone(),
            LibCompSpec {
                symbol: first.sym.clone(),
                footprints: first.footprint.iter().cloned().collect(),
                fields: fields.clone(),
            },
        );
        for p in &parts {
            let own = fields_of(&p.props);
            let params: BTreeMap<String, String> = own
                .parameters
                .iter()
                .filter(|(k, v)| fields.parameters.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for b in built.design.blocks.values_mut() {
                if let Some(c) = b.components.get_mut(&p.ck) {
                    c.of = key.clone();
                    c.parameters = params.clone();
                }
            }
        }
    }
    lib
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::hier::tests::{LIB, files, power, res};

    fn with_mpn(r: &str, uuid: &str, x: f64, value: &str, mpn: Option<&str>) -> String {
        let base = res(r, uuid, x, 50.0, &[("/r", r)]).replace("\"10k\"", &format!("\"{value}\""));
        match mpn {
            Some(m) => base.replacen(
                "(instances",
                &format!("(property \"MPN\" \"{m}\" (at 0 0 0)) (property \"Sim.Device\" \"R\" (at 0 0 0)) (instances"),
                1,
            ),
            None => base,
        }
    }

    #[test]
    fn instances_group_by_kind_of_part() {
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {a} {b} {c} {g})"#,
            a = with_mpn("R1", "u1", 10.0, "10k", Some("RC0402FR-0710KL")),
            b = with_mpn("R2", "u2", 30.0, "10k", Some("RC0402FR-0710KL")),
            c = with_mpn("R3", "u3", 50.0, "1k", None),
            g = power("GND", "p1", 0.0, 0.0),
        );
        let f = files(&[("demo.kicad_sch", root)]);
        let mut built = crate::kicad::hier::build(&f).unwrap();
        let mut notes = Vec::new();
        let lib = group(&mut built, &f.symbols, &mut notes);
        let keys: Vec<&str> = lib.components.keys().map(String::as_str).collect();
        assert_eq!(keys, ["Device R 10k", "Device R 1k"]);
        assert_eq!(lib.components["Device R 10k"].fields.mpn, "RC0402FR-0710KL");
        assert_eq!(lib.components["Device R 1k"].fields.mpn, "");
        assert_eq!(lib.symbols.keys().collect::<Vec<_>>(), ["Device R"]);
        let root = &built.design.blocks[&built.design.root];
        for c in root.components.values() {
            let want = if c.refdes == "R3" {
                "Device R 1k"
            } else {
                "Device R 10k"
            };
            assert_eq!(c.of, want);
        }
        let sim: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportSimModelDropped)
            .collect();
        assert_eq!(sim.len(), 1);
        assert_eq!(sim[0].0.error.details["field"], "Sim.Device");
    }
}
