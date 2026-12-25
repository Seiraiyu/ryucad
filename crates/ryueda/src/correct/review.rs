//! Review's four built-in checks that answer to correctness rules
//! (ryueda 18.E, design 1362): moved here from `dreview::checks` beside
//! the rules, unchanged. They judge under their review codes, with
//! review's thresholds, messages and references, so a recorded review's
//! finding IDs (`finding_id(code, design, refs)`) stay what they were.
//! [`super::REVIEW_ALIASES`] names the rule each answers to.

use super::rules::{diode_to_rail, open_input, pullups};
use crate::dreview::checks::{INPUTS, OUTPUTS, Out, REGULATOR_CAP_F, USB_PINS, is};
use crate::dreview::model::{Model, words};
use crate::error::Code;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use serde_json::json;

/// I²C lines: nets whose name, or a pin's name on them, has the word SDA
/// or SCL.
pub(crate) fn bus_pullup(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewBusPullup);
    for (n, net) in m.nets.iter().enumerate() {
        if net.rail {
            continue;
        }
        let i2c = |s: &str| words(s).iter().any(|w| w == "SDA" || w == "SCL");
        let named = i2c(&net.name)
            || m.on[n].iter().any(|(c, i)| {
                m.nl.occurrences[*c].pins[*i]
                    .name
                    .as_deref()
                    .is_some_and(i2c)
            });
        if !named {
            continue;
        }
        o.judge(k, m.nl.nets[n].id.clone());
        let ups = pullups(m, n);
        let names: Vec<&str> = ups.iter().map(|r| m.comps[*r].refdes.as_str()).collect();
        let reason = match ups.len() {
            0 => "missing",
            1 => continue,
            _ => "two_sets",
        };
        let mut refs = vec![m.nl.nets[n].id.clone()];
        refs.extend(ups.iter().map(|r| m.comp_ref(*r)));
        o.add(
            Code::ReviewBusPullup,
            refs,
            match reason {
                "missing" => format!("I²C line {} has no pull-up to a rail", net.name),
                _ => format!(
                    "I²C line {} has {} pull-ups ({}): two sets load the bus",
                    net.name,
                    names.len(),
                    names.join(", ")
                ),
            },
            json!({"net": net.name, "reason": reason, "pullups": names}),
        );
    }
}

/// A capacitor of at least [`REGULATOR_CAP_F`] (its value known) from net
/// `n` to ground.
pub(crate) fn decoupled(m: &Model, n: usize) -> bool {
    m.across(n, Category::Capacitor).iter().any(|(c, other)| {
        m.nets[*other].ground
            && m.quantity(*c, Dim::CAPACITANCE, "capacitance")
                .is_some_and(|f| f >= REGULATOR_CAP_F * (1.0 - 1e-9))
    })
}

/// Regulators' input and output pins (by name) with no capacitor to
/// ground.
pub(crate) fn regulator_caps(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewRegulatorCaps);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Regulator) {
            continue;
        }
        let since = o.findings.len();
        let mut sides = 0;
        for (i, pin) in occ.pins.iter().enumerate() {
            let name = m.pin_name(c, i);
            let side = if INPUTS.contains(&name.as_str()) {
                "input"
            } else if OUTPUTS.contains(&name.as_str()) {
                "output"
            } else {
                continue;
            };
            sides += 1;
            let label = m.pin_label(c, i);
            if pin.net.is_some_and(|n| decoupled(m, n)) {
                continue;
            }
            o.add(
                Code::ReviewRegulatorCaps,
                vec![m.pin_ref(c, i)],
                format!(
                    "{}'s {side} ({label}) has no capacitor of 1 µF or more to ground",
                    m.comps[c].refdes
                ),
                json!({"regulator": m.comps[c].refdes, "side": side, "pin": label,
                       "net": pin.net.map(|n| m.nets[n].name.clone())}),
            );
        }
        if sides == 0 {
            o.coverage[k].skipped.push(json!({"ref": m.comp_ref(c),
                "reason": "no pin named as an input or an output (VIN, IN, VOUT, OUT)"}));
        } else {
            o.judged_since(k, m.comp_ref(c), since);
        }
    }
}

/// External connectors (tagged `external`, or USB's by their pins'
/// names): each signal net with no diode to a rail or ground.
pub(crate) fn connector_esd(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewConnectorEsd);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Connector) {
            continue;
        }
        let usb = (0..occ.pins.len()).any(|i| USB_PINS.contains(&m.pin_name(c, i).as_str()));
        if !usb && !m.comps[c].tags.iter().any(|t| t == "external") {
            continue;
        }
        let mut nets: Vec<usize> = occ
            .pins
            .iter()
            .filter_map(|p| p.net)
            .filter(|n| !m.nets[*n].rail)
            .collect();
        nets.sort();
        nets.dedup();
        for n in nets {
            o.judge(k, m.nl.nets[n].id.clone());
            let protected = diode_to_rail(m, n);
            if protected {
                continue;
            }
            let pins: Vec<usize> = (0..occ.pins.len())
                .filter(|i| occ.pins[*i].net == Some(n))
                .collect();
            let labels: Vec<String> = pins.iter().map(|i| m.pin_label(c, *i)).collect();
            o.add(
                Code::ReviewConnectorEsd,
                pins.iter().map(|i| m.pin_ref(c, *i)).collect(),
                format!(
                    "{} leaves the board at {} with no protection diode",
                    m.nets[n].name,
                    labels.join(", ")
                ),
                json!({"connector": m.comps[c].refdes, "pin": labels[0], "net": m.nets[n].name}),
            );
        }
    }
}

/// ICs' and regulators' input pins on no net and not marked NC.
pub(crate) fn unused_input(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewUnusedInput);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !(is(m, c, Category::Ic) || is(m, c, Category::Regulator)) {
            continue;
        }
        o.judge(k, m.comp_ref(c));
        for (i, pin) in occ.pins.iter().enumerate() {
            if open_input(pin) {
                let label = m.pin_label(c, i);
                o.add(
                    Code::ReviewUnusedInput,
                    vec![m.pin_ref(c, i)],
                    format!("{label} is an input left open: tie it or mark it no-connect"),
                    json!({"pin": label}),
                );
            }
        }
    }
}
