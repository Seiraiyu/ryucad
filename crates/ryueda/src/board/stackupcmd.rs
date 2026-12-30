//! `board stackup` (ryueda 19.D): a board's stackup as a table, with each
//! copper layer's weight, role and plane nets, the via spans, the finish
//! and colours, the solved widths of each impedance class per signal
//! layer, and the stackup's warnings; or the same for a proposed stackup,
//! written nowhere, as the Stackup tile asks while a person edits.

use serde_json::{Value, json};

use super::stackup::{Role, StackLayer, Stackup};
use crate::error::Result;
use crate::session::Session;

/// One ounce of copper per square foot, in nanometres (34.8 µm).
pub const OZ_NM: i64 = 34_800;

/// A copper thickness's weight in ounces, to two places (`1.01`).
pub fn weight_oz(thickness_nm: i64) -> String {
    let hundredths = (thickness_nm * 100 + OZ_NM / 2) / OZ_NM;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// The codes a stackup's warnings carry.
const CODES: [crate::error::Code; 4] = [
    crate::error::Code::BoardStackupUnoffered,
    crate::error::Code::StackupRole,
    crate::error::Code::StackupPlaneEmpty,
    crate::error::Code::DrcViaSpan,
];

/// `board.stackup`: the board's stackup, or `proposed` (a stackup's JSON
/// or `template:<id>`) in its place.
pub fn show(session: &mut Session, board: &str, proposed: Option<&Value>) -> Result<Value> {
    let id = super::cmd::find(session.project(), board)?.id.clone();
    let check = session.board_check(&id)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let file = super::cmd::board_of(&p.boards[&id])?;
    let preset = check.rules.preset.clone();
    let own = super::stackup::on(&p.presets, &p.boards[&id], file);
    let mut s = match proposed {
        None => own.clone(),
        Some(v) => match v.as_str().and_then(|t| t.strip_prefix("template:")) {
            Some(t) => super::cmd::template(&preset, t, &own)?,
            None => super::cmd::stackup_from(v, unit)?,
        },
    };
    let n = s.copper();
    // A proposed stackup is read with what the board draws on its layers.
    if own.copper() == n {
        s.drawn = own.drawn;
    }
    let rules = check.rules.clone().with_stackup(&s);
    let board_ref = id.to_string();
    let warnings: Vec<Value> = if proposed.is_none() {
        check
            .findings
            .iter()
            .filter(|f| CODES.contains(&f.code))
            .map(|f| serde_json::to_value(f).unwrap_or_default())
            .collect()
    } else {
        super::drc::unoffered(&board_ref, &preset, &s)
            .into_iter()
            .chain(super::drc::planes(&check.shapes, &board_ref, &s))
            .chain(super::drc::via_spans(
                &check.shapes,
                &board_ref,
                &preset,
                s.spans.as_deref(),
                super::drc::Scope::All,
            ))
            .map(|f| serde_json::to_value(&f).unwrap_or_default())
            .collect()
    };
    let mut copper = 0usize;
    let layers: Vec<Value> = s
        .layers
        .iter()
        .map(|l| match l {
            StackLayer::Copper {
                thickness_nm,
                role,
                nets,
            } => {
                let name = super::file::CopperLayer::at(copper, n).short();
                copper += 1;
                json!({"kind": "copper", "layer": name, "thickness_nm": thickness_nm,
                       "weight_oz": weight_oz(*thickness_nm), "role": role.word(), "nets": nets})
            }
            StackLayer::Dielectric { .. } => serde_json::to_value(l).unwrap_or_default(),
        })
        .collect();
    let template = preset
        .templates()
        .into_iter()
        .find(|t| t.offers(&s))
        .map(|t| t.id);
    let offered: Vec<String> = preset.templates().into_iter().map(|t| t.id).collect();
    let mut v = json!({
        "board": format!("board/{id}"),
        "revision": p.boards[&id].revision,
        "preset": preset.name,
        "own": file.stackup.is_some(),
        "layers": layers,
        "copper": n,
        "thickness_nm": s.thickness(),
        "preset_thickness_nm": preset.board_thickness_nm,
        "template": template,
        "offered": offered,
        "spans": spans_json(&s, &preset),
        "impedance": impedance(&rules, &s),
        "warnings": warnings,
    });
    for (k, x) in [
        ("finish", json!(s.finish)),
        ("mask_colour", json!(s.mask_colour)),
        ("silk_colour", json!(s.silk_colour)),
        ("thickness_tolerance_ppm", json!(s.thickness_tolerance_ppm)),
        ("roughness_nm", json!(s.roughness_nm)),
    ] {
        if !x.is_null() {
            v[k] = x;
        }
    }
    if proposed.is_some() {
        v["proposed"] = json!(true);
    }
    Ok(v)
}

/// The spans the board may make: its own, declared; else what its preset
/// allows (through, and blind or buried at will when it makes them).
fn spans_json(s: &Stackup, preset: &super::preset::Preset) -> Value {
    match &s.spans {
        Some(sp) => json!({"declared": true, "spans": sp}),
        None => json!({"declared": false, "through_only": !preset.blind_vias}),
    }
}

/// Each impedance class's solve on every signal or mixed layer: one net
/// stands for each class, target and pairing (its nets solve alike).
fn impedance(rules: &super::rules::Rules, s: &Stackup) -> Value {
    let roles: Vec<Role> = s
        .layers
        .iter()
        .filter_map(|l| match l {
            StackLayer::Copper { role, .. } => Some(*role),
            StackLayer::Dielectric { .. } => None,
        })
        .collect();
    let n = roles.len();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (net, target) in &rules.target_of {
        let class = rules.class_of.get(net).map(ToString::to_string);
        let pair = rules.pair_of.contains_key(net);
        if !seen.insert((class.clone(), *target, pair)) {
            continue;
        }
        let layers: Vec<Value> = (0..n)
            .filter(|l| roles[*l] != Role::Plane)
            .filter_map(|l| {
                let x = rules.solved.get(&(net.clone(), l))?;
                let mut v = x.to_json();
                v["layer"] = json!(super::file::CopperLayer::at(l, n).short());
                Some(v)
            })
            .collect();
        out.push(json!({"class": class, "net": net, "target_mohm": target, "pair": pair, "layers": layers}));
    }
    json!(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn copper_weights_read_in_ounces() {
        assert_eq!(super::weight_oz(35_000), "1.01");
        assert_eq!(super::weight_oz(34_800), "1.00");
        assert_eq!(super::weight_oz(17_400), "0.50");
        assert_eq!(super::weight_oz(15_200), "0.44");
        assert_eq!(super::weight_oz(70_000), "2.01");
    }
}
