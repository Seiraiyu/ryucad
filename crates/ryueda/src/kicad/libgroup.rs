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
/// fields among them (ryueda 22.C binds them as the library import does).
fn merged(it: &Item, info: &CompInfo) -> Vec<(String, String)> {
    let mut props = it.properties.clone();
    for (k, v) in &info.properties {
        match props.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = v.clone(),
            None => props.push((k.clone(), v.clone())),
        }
    }
    props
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
    project: &std::path::Path,
    vars: &crate::kicad::vars::Vars,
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
        exclude: bool,
        /// Its symbol is from KiCad's `Jumper` library (ryueda 16.E), and
        /// the jumper its name states.
        jumper: Option<Option<crate::libcomp::Jumper>>,
    }
    let mut groups: BTreeMap<String, Vec<Part>> = BTreeMap::new();
    for (ck, info) in &built.comps {
        let it = &symbols[&info.file][&info.lib_name];
        let Some(sym) = sym_key.get(&(info.file.clone(), info.lib_name.clone())) else {
            continue;
        };
        let props = merged(it, info);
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
        // Parts that simulate differently are different parts; one without
        // simulation fields keeps the key it always had.
        let sim: Vec<String> = props
            .iter()
            .filter(|(k, _)| crate::kicad::sim::consumed(k))
            .map(|(k, v)| format!("{k}={v}"))
            .chain(it.exclude_from_sim.then(|| "exclude_from_sim".to_owned()))
            .collect();
        let mut full = format!(
            "{sym}\u{0}{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
            footprint.clone().unwrap_or_default(),
            c.value,
            c.manufacturer,
            c.mpn,
            offers.join(",")
        );
        if !sim.is_empty() {
            full.push('\u{0}');
            full.push_str(&sim.join("\u{1}"));
        }
        groups.entry(full).or_default().push(Part {
            ck: ck.clone(),
            props,
            sym: sym.clone(),
            footprint,
            exclude: it.exclude_from_sim,
            jumper: info
                .lib_id
                .split_once(':')
                .filter(|(l, _)| super::import::jumper_symbol_library(l))
                .map(|(_, n)| super::import::kicad_jumper(n)),
        });
    }
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    // SPICE files the bindings name, each kept once (ryueda 22.C).
    let mut store = crate::kicad::spice::SpiceStore::empty();
    // `bind_from_file` looks beside its file: the project's folder.
    let beside = project.join("project.kicad_sch");
    for (_full, parts) in groups {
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
        let mut fields = fields_of(&first.props);
        if let Some(j) = &first.jumper {
            fields.category = Some(ryueda_parts::category::Category::Jumper);
            if j.is_some() {
                fields.jumper = j.clone();
            }
        }
        let symbol_pins: Vec<String> = lib
            .symbols
            .get(&first.sym)
            .map(|s| s.pins.keys().cloned().collect())
            .unwrap_or_default();
        match crate::kicad::sim::plan(&first.props, first.exclude, &symbol_pins) {
            crate::kicad::sim::Plan::Nothing => {}
            crate::kicad::sim::Plan::Bind(s) => fields.sim = Some(s),
            crate::kicad::sim::Plan::Drop { field, reason, why } => notes.push(
                Note::warning(
                    Code::ImportSimModelDropped,
                    "library",
                    &key,
                    &format!("its simulation model isn't imported: {why}"),
                )
                .with("field", field)
                .with("reason", reason),
            ),
            crate::kicad::sim::Plan::File(f) => {
                let mut faults = Vec::new();
                match crate::kicad::spice::bind_from_file(
                    &f,
                    &beside,
                    &key,
                    vars,
                    &mut store,
                    &mut faults,
                ) {
                    Ok(Some(s)) => fields.sim = Some(s),
                    Ok(None) => {}
                    Err(e) => faults.push(
                        crate::fault::Fault::warning(Code::ImportUnresolved, e.message.clone())
                            .with("kind", "spice")
                            .with("item", &key),
                    ),
                }
                notes.extend(faults.into_iter().map(Note));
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
    lib.spice = store
        .written
        .into_values()
        .collect::<BTreeMap<String, std::sync::Arc<[u8]>>>();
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
        let lib = group(
            &mut built,
            &f.symbols,
            std::path::Path::new("."),
            &crate::kicad::vars::Vars::default(),
            &mut notes,
        );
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
        // R1 and R2's `Sim.Device R` binds the built-in resistor (ryueda
        // 22.C, #1495); nothing is dropped.
        let sim: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportSimModelDropped)
            .collect();
        assert!(sim.is_empty(), "{sim:?}");
        let bound = lib.components["Device R 10k"].fields.sim.as_ref();
        assert!(bound.is_some_and(|s| s.builtin.is_some()), "{bound:?}");
        assert!(lib.components["Device R 1k"].fields.sim.is_none());
        assert!(
            !lib.components["Device R 10k"]
                .fields
                .parameters
                .keys()
                .any(|k| k.starts_with("Sim."))
        );
    }

    #[test]
    fn a_design_imports_sim_fields_bind_as_the_library_import_does() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("models")).unwrap();
        std::fs::write(
            dir.path().join("models/diodes.lib"),
            ".model D1N4148 D(Is=2.52n N=1.752)\n",
        )
        .unwrap();
        let sim = |r: &str, uuid: &str, x: f64, fields: &str| {
            res(r, uuid, x, 50.0, &[("/r", r)]).replacen(
                "(instances",
                &format!("{fields} (instances"),
                1,
            )
        };
        // D1 from the project's own file; X1 a waveform source ryueda
        // can't map.
        let d1 = sim(
            "D1",
            "u1",
            10.0,
            r#"(property "Sim.Device" "D" (at 0 0 0)) (property "Sim.Library" "${KIPRJMOD}/models/diodes.lib" (at 0 0 0)) (property "Sim.Name" "D1N4148" (at 0 0 0))"#,
        )
        .replace("\"10k\"", "\"1N4148\"");
        let v1 = sim(
            "V1",
            "u2",
            30.0,
            r#"(property "Sim.Device" "V" (at 0 0 0)) (property "Sim.Type" "SIN" (at 0 0 0))"#,
        )
        .replace("\"10k\"", "\"SIN\"");
        let root = format!(r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {d1} {v1})"#);
        let f = files(&[("demo.kicad_sch", root)]);
        let mut built = crate::kicad::hier::build(&f).unwrap();
        let mut notes = Vec::new();
        let vars = crate::kicad::vars::Vars {
            project: Some(dir.path().to_path_buf()),
            ..Default::default()
        };
        let lib = group(&mut built, &f.symbols, dir.path(), &vars, &mut notes);
        let d = lib.components["Device R 1N4148"]
            .fields
            .sim
            .as_ref()
            .unwrap();
        assert_eq!(d.model.as_ref().unwrap().file, "diodes.lib");
        assert_eq!(lib.spice.keys().collect::<Vec<_>>(), ["diodes.lib"]);
        let reasons: Vec<&str> = notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportSimModelDropped)
            .map(|n| n.0.error.details["reason"].as_str().unwrap())
            .collect();
        assert_eq!(reasons, ["waveform"], "{notes:?}");
    }
}
