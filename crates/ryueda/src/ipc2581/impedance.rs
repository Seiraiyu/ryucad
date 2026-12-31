//! IPC-2581's impedance specs on nets (ryueda 16.J): the target each net
//! naming one is controlled to, and how far off it a line may be. The rest
//! of a board's rules an IPC-2581 file doesn't carry.

use super::{board::Layers, copper};
use crate::board::rules::{Level, RuleSet, Scoped};
use crate::error::Code;
use crate::import::model::{Board, Design, Key, NetRef, Note, ScopedRule, To};
use crate::query::Query;
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::step::{Function, Impedance};
use std::collections::{BTreeMap, BTreeSet};

/// How far off its target a line may be where no rule says (`RuleSet`'s
/// `impedance_tolerance_ppm`).
const TOLERANCE_PPM: i64 = 100_000;

/// A spec's target in milliohms and its tolerance in millionths, the
/// wider side of it; or why it is neither.
fn read(z: &Impedance) -> Result<(i64, Option<i64>), &'static str> {
    if !z
        .unit
        .as_deref()
        .is_none_or(|u| matches!(u.to_ascii_uppercase().as_str(), "OHM" | "OHMS"))
    {
        return Err("unit");
    }
    let milli = |t: &str| crate::coord::exact(t, 1_000).map(|v| v.0);
    let value = z
        .value
        .as_deref()
        .and_then(milli)
        .filter(|v| *v > 0)
        .ok_or("value")?;
    let mut wide: Option<i64> = None;
    for t in [&z.tol_plus, &z.tol_minus].into_iter().flatten() {
        let t = milli(t).filter(|v| *v >= 0).ok_or("tolerance")?;
        // A thousandth of a percent is ten millionths.
        let ppm = if z.percent {
            t.checked_mul(10)
        } else {
            i64::try_from(i128::from(t) * 1_000_000 / i128::from(value)).ok()
        };
        wide = wide.max(Some(ppm.ok_or("tolerance")?));
    }
    Ok((value, wide.filter(|t| *t > 0)))
}

/// `50 Ohm`, `49.9 Ohm`.
fn ohms(milli: i64) -> String {
    let s = format!("{}.{:03}", milli / 1_000, milli % 1_000);
    format!("{} Ohm", s.trim_end_matches('0').trim_end_matches('.'))
}

fn dropped(source: &str, item: &str, reason: &str, message: &str, nets: &[String]) -> Note {
    let mut n = Note::warning(Code::ImportRuleDropped, source, item, message)
        .with("constraint", "impedance")
        .with("reason", reason);
    if !nets.is_empty() {
        n = n.with("nets", nets);
    }
    n
}

/// The plane layers drawn as negative artwork that came in with no copper
/// (#2477): their features are what is cleared, which isn't read yet. A
/// file may say so of a plane it draws as areas (testcase5), whose pours
/// are its copper.
fn empty_planes(doc: &Doc, layers: &Layers, b: &Board) -> Vec<String> {
    doc.layers
        .iter()
        .filter(|l| !l.positive && l.function == Function::Copper { plane: true })
        .filter(|l| {
            layers
                .copper
                .get(&l.name)
                .is_some_and(|at| b.pours.values().all(|(_, p)| p.layer != *at))
        })
        .map(|l| l.name.clone())
        .collect()
}

/// Turns `drc_reference_void` off where a controlled board's planes came
/// in with no copper: every track beside one would be a finding, and none
/// of them true. Said first, like a check a KiCad project ignores.
fn without_planes(planes: &[String], b: &mut Board, source: &str, notes: &mut Vec<Note>) {
    if planes.is_empty() {
        return;
    }
    let code = "drc_reference_void".to_owned();
    notes.push(
        Note::warning(
            Code::ImportIgnored,
            source,
            "negative planes",
            &format!(
                "{} plane layer(s) are drawn as negative artwork, which isn't read (#2477): {} came in with no copper. {code} is turned off on this board, since every controlled track beside them would be one: pour the planes, then set its severity to error",
                planes.len(),
                planes.join(", ")
            ),
        )
        .with("reason", "checks_off")
        .with("checks", [&code])
        .with("codes", [&code])
        .with("layers", planes),
    );
    b.severity.insert(code.clone(), Level::Off);
    b.checks_off.push(code);
}

/// The file's impedance specs put on `design`'s nets and `b`'s rules, and
/// what the file says no rule for.
pub fn apply(
    doc: &Doc,
    layers: &Layers,
    occ: &BTreeMap<String, Vec<Key>>,
    design: &mut Design,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let refs = copper::net_refs(doc, occ, &design.rails);
    let (mut set, mut by_tolerance) = (0usize, BTreeMap::<i64, BTreeMap<String, NetRef>>::new());
    // What can't be taken, by why and which spec, with its nets.
    let mut left: BTreeMap<(&'static str, String), Vec<String>> = BTreeMap::new();
    for (net, z) in &doc.step.impedances {
        let spec = format!(
            "{} {}",
            z.value.as_deref().unwrap_or("?"),
            z.unit.as_deref().unwrap_or("Ohm")
        );
        let mut drop = |why| {
            left.entry((why, spec.clone()))
                .or_default()
                .push(net.clone())
        };
        // Two lines' impedance is a pair's, one line's a lone net's.
        let coupled = matches!(
            z.transmission.as_deref(),
            Some("EdgeCoupled" | "BroadsideCoupled")
        );
        let (value, tolerance) = match read(z) {
            Ok(v) => v,
            Err(why) => {
                drop(why);
                continue;
            }
        };
        let Some(at) = refs.get(net) else {
            drop("no_net");
            continue;
        };
        let NetRef::Pad(path, pin) = at else {
            drop("rail");
            continue;
        };
        let to = path.last().and_then(|c| {
            design
                .blocks
                .iter()
                .find_map(|(k, x)| Some((k.clone(), x.components.get(c)?.pins.get(pin)?.clone())))
        });
        let target = match to {
            Some((block, To::Net(k))) => design
                .blocks
                .get_mut(&block)
                .and_then(|x| x.nets.get_mut(&k)),
            Some((_, To::Rail(_))) => {
                drop("rail");
                continue;
            }
            _ => None,
        };
        let Some(target) = target else {
            drop("no_net");
            continue;
        };
        if coupled != target.pair.is_some() {
            drop("pair");
            continue;
        }
        let text = ohms(value);
        if target.impedance.as_ref().is_some_and(|v| *v != text) {
            drop("two_targets");
            continue;
        }
        let name = target.name.clone();
        target.impedance = Some(text);
        set += 1;
        if let Some(t) = tolerance.filter(|t| *t != TOLERANCE_PPM) {
            by_tolerance.entry(t).or_default().insert(name, at.clone());
        }
    }
    if set > 0 {
        without_planes(&empty_planes(doc, layers, b), b, source, notes);
    }
    let rules = by_tolerance.len();
    for (k, (ppm, nets)) in by_tolerance.into_iter().enumerate() {
        let any: Vec<Query> = nets.keys().map(|n| Query::Net(n.clone())).collect();
        b.scoped.insert(
            format!("ipc2581-impedance-{ppm}ppm"),
            ScopedRule {
                rule: Scoped {
                    priority: 1_000 - i64::try_from(k).unwrap_or(0),
                    scope: Query::Any(any),
                    scope2: None,
                    set: RuleSet {
                        impedance_tolerance_ppm: Some(ppm),
                        ..RuleSet::default()
                    },
                    label: Some("IPC-2581 impedance tolerance".to_owned()),
                },
                nets,
            },
        );
    }
    for ((why, spec), nets) in left {
        let said = match why {
            "pair" => "for a pair on nets that are none, or for one line of a pair",
            "rail" => "on a rail, which has no target here",
            "no_net" => "on nets no placed pad is on",
            "two_targets" => "a second target for nets that have one",
            "unit" => "in no unit of impedance",
            "tolerance" => "with a tolerance that is no number",
            _ => "with no value above zero",
        };
        notes.push(dropped(
            source,
            &format!("impedance {spec}"),
            why,
            &format!("an impedance spec of {spec} {said}: left out"),
            &nets,
        ));
    }
    let sided = doc
        .step
        .impedances
        .values()
        .filter(|z| z.tol_plus != z.tol_minus)
        .count();
    if sided > 0 {
        notes.push(dropped(
            source,
            "impedance tolerance",
            "one_sided",
            &format!(
                "{sided} net(s) allow more on one side of their impedance than the other: the wider is taken for both"
            ),
            &[],
        ));
    }
    let what = if set == 0 {
        "an IPC-2581 board carries no design rules ryueda reads".to_owned()
    } else {
        format!(
            "of an IPC-2581 board's design rules ryueda reads its nets' impedance: {set} net(s) have a target, and {rules} tolerance rule(s) apply to them"
        )
    };
    notes.push(
        Note::warning(
            Code::ImportRuleDropped,
            source,
            "rules",
            &format!(
                "{what}; every other rule is the preset's, {}",
                b.preset.name
            ),
        )
        .with("constraint", "every other")
        .with("reason", "not_in_source")
        .with("impedance_nets", set),
    );
    let mut said = BTreeSet::new();
    for s in &doc.stackup {
        if let Some(z) = &s.impedance
            && said.insert(&s.layer)
        {
            notes.push(
                dropped(
                    source,
                    &format!("impedance {}", s.layer),
                    "layer",
                    "an impedance spec on a stackup layer names no net: ryueda's controlled impedance is set on nets",
                    &[],
                )
                .with("value", z.value.as_deref().unwrap_or("")),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_specs_value_and_tolerance_are_read_or_refused() {
        let z = |v: &str, unit: &str, plus: &str, minus: &str, percent| Impedance {
            value: Some(v.into()),
            unit: (!unit.is_empty()).then(|| unit.into()),
            tol_plus: (!plus.is_empty()).then(|| plus.into()),
            tol_minus: (!minus.is_empty()).then(|| minus.into()),
            percent,
            transmission: None,
        };
        for (z, want) in [
            (
                z("50.000000", "OHMS", "10.0", "10.0", true),
                Ok((50_000, Some(100_000))),
            ),
            (z("49.9", "", "", "", false), Ok((49_900, None))),
            (
                z("50", "ohm", "2.5", "5", false),
                Ok((50_000, Some(100_000))),
            ),
            (z("90", "OHM", "7", "5", true), Ok((90_000, Some(70_000)))),
            (z("50", "OHM", "0.0", "0.0", true), Ok((50_000, None))),
            (z("50", "MM", "", "", false), Err("unit")),
            (z("0", "OHM", "", "", false), Err("value")),
            (z("x", "OHM", "", "", false), Err("value")),
            (z("50", "OHM", "-1", "", false), Err("tolerance")),
        ] {
            assert_eq!(read(&z), want, "{z:?}");
        }
        assert_eq!(ohms(50_000), "50 Ohm");
        assert_eq!(ohms(49_900), "49.9 Ohm");
        assert_eq!(ohms(100_000), "100 Ohm");
    }
}
