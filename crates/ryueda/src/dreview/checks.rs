//! The built-in checks every design gets (design 1144, ryueda 12.F), each
//! with its stable code. A check judges only what its data lets it judge:
//! where a part's parameter or a rail's voltage is missing it is silent,
//! and its coverage says what it skipped and why. Every finding is a
//! warning: a reviewer records what they agree with (`review record`).

use super::model::{Model, words};
use crate::erc::{Finding, finding_id};
use crate::error::Code;
use crate::fault::Severity;
use crate::id::Id;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use serde::Serialize;
use serde_json::{Value, json};

/// The stray capacitance a crystal's load is taken to have beside its
/// two capacitors, picofarads (stated: a board's pads and the IC's pins).
pub const STRAY_PF: f64 = 5.0;
/// How far a crystal's load may be from its `load_capacitance`.
pub const CRYSTAL_TOLERANCE: f64 = 0.10;
/// A USB-C sink's CC pull-down, ohms, and how far a resistor may be off it.
pub const CC_OHMS: f64 = 5_100.0;
pub const CC_TOLERANCE: f64 = 0.05;
/// How far a divider's set voltage may be from its rail's.
pub const DIVIDER_TOLERANCE: f64 = 0.03;
/// The least capacitance that counts as a regulator's input or output
/// capacitor, farads: decoupling of 100 nF on the same rail doesn't.
pub const REGULATOR_CAP_F: f64 = 1e-6;

/// Input names a reset or an enable has (normalised).
const RESETS: &[&str] = &[
    "RUN", "RESET", "RST", "NRST", "NRESET", "RESETN", "MR", "NMR", "EN", "ENABLE", "CE", "SHDN",
    "NSHDN", "SHUTDOWN",
];
/// A regulator's input and output pins' names.
const INPUTS: &[&str] = &["VIN", "IN", "VI", "PVIN", "AVIN"];
const OUTPUTS: &[&str] = &["VOUT", "OUT", "VO"];
/// A regulator's feedback pins' names.
const FEEDBACK: &[&str] = &["FB", "ADJ", "VSNS", "VSENSE", "SENSE", "VFB"];
/// Pin names that make a connector USB's (normalised).
const USB_PINS: &[&str] = &["DP", "DM", "D", "CC1", "CC2", "CC", "VBUS"];

/// What a check judged and what it skipped for want of data.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Coverage {
    pub code: String,
    pub judged: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Value>,
}

/// The built-in checks' findings, sorted, and each check's coverage.
pub struct Ran {
    pub findings: Vec<Finding>,
    pub coverage: Vec<Coverage>,
}

struct Out<'a> {
    design: &'a Id,
    findings: Vec<Finding>,
    coverage: Vec<Coverage>,
}

impl Out<'_> {
    fn add(&mut self, code: Code, refs: Vec<String>, message: String, details: Value) {
        self.findings.push(Finding {
            id: finding_id(code, self.design, &refs),
            code,
            severity: Severity::Warning,
            design: self.design.clone(),
            refs,
            message,
            details,
            waived: None,
        });
    }

    fn cover(&mut self, code: Code) -> usize {
        self.coverage.push(Coverage {
            code: json!(code).as_str().unwrap_or_default().to_owned(),
            ..Coverage::default()
        });
        self.coverage.len() - 1
    }
}

/// Every built-in check of the design `m` is.
pub fn run(design: &Id, m: &Model) -> Ran {
    let mut o = Out {
        design,
        findings: Vec::new(),
        coverage: Vec::new(),
    };
    bus_pullup(&mut o, m);
    reset_floating(&mut o, m);
    regulator_caps(&mut o, m);
    crystal_load(&mut o, m);
    usb_c_cc(&mut o, m);
    connector_esd(&mut o, m);
    unused_input(&mut o, m);
    led_current(&mut o, m);
    divider_ratio(&mut o, m);
    o.findings
        .sort_by(|a, b| (a.code as u32, &a.refs).cmp(&(b.code as u32, &b.refs)));
    Ran {
        findings: o.findings,
        coverage: o.coverage,
    }
}

fn is(c: &Model, i: usize, cat: Category) -> bool {
    c.comps[i].category == Some(cat) && !c.comps[i].dnp
}

/// Resistors from net `n` to a rail with a voltage above zero.
fn pullups(m: &Model, n: usize) -> Vec<usize> {
    m.across(n, Category::Resistor)
        .into_iter()
        .filter(|(_, other)| m.supply(*other))
        .map(|(r, _)| r)
        .collect()
}

/// I²C lines: nets whose name, or a pin's name on them, has the word SDA
/// or SCL.
fn bus_pullup(o: &mut Out, m: &Model) {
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
        o.coverage[k].judged += 1;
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

/// Two-terminal parts that conduct at DC (a resistor, a 0 Ω jumper, an
/// inductor, a bead, a fuse): what can hold a net at a rail. A jumper
/// conducts unless its state is open (ryueda 16.E): one whose library
/// component gives no `jumper` reads as before, when `JP` was `other`.
fn conducts(m: &Model, c: usize) -> bool {
    let jumper_open = || {
        matches!(
            m.nl.occurrences[c].jumper,
            Some((crate::libcomp::JumperState::Open, _))
        )
    };
    let by_category = match m.comps[c].category {
        Some(
            Category::Resistor
            | Category::Inductor
            | Category::FerriteBead
            | Category::Fuse
            | Category::Other,
        ) => true,
        Some(Category::Jumper) => !jumper_open(),
        _ => false,
    };
    by_category && !m.comps[c].dnp
}

/// Whether net `n` has a defined state: a rail, a pin that drives (not a
/// connector's: what comes in from off the board isn't known), or a part
/// that conducts at DC to a rail or ground. A bridged jumper's nets are
/// one (ryueda 16.E): any of them defines them all.
fn defined(m: &Model, n: usize) -> bool {
    m.group(n).any(|g| defined_one(m, g))
}

fn defined_one(m: &Model, n: usize) -> bool {
    use crate::symbol::PinType;
    m.nets[n].rail
        || m.on[n].iter().any(|(c, i)| {
            matches!(
                m.nl.occurrences[*c].pins[*i].ty,
                Some(
                    PinType::Output
                        | PinType::PowerOut
                        | PinType::Bidirectional
                        | PinType::TriState
                        | PinType::OpenCollector
                        | PinType::OpenEmitter
                )
            ) && !m.comps[*c].dnp
                && m.comps[*c].category != Some(Category::Connector)
        })
        || m.on[n].iter().any(|(c, _)| {
            conducts(m, *c)
                && m.ends(*c).is_some_and(|(a, b)| {
                    let other = if a == n { b } else { a };
                    other != n && m.nets[other].rail
                })
        })
}

/// The pins (by name, normalised) a component's part pulls up inside it,
/// as its `review.pulled_up` parameter lists them (`RUN`, or `RUN, EN`):
/// the RP2040's RUN has an on-chip pull-up, so it is never floating.
pub const PULLED_UP: &str = "review.pulled_up";

fn pulled_up(m: &Model, c: usize) -> Vec<String> {
    m.comps[c]
        .params
        .get(PULLED_UP)
        .map(|v| {
            v.split(|ch: char| ch == ',' || ch.is_whitespace())
                .filter(|w| !w.is_empty())
                .map(super::model::norm)
                .collect()
        })
        .unwrap_or_default()
}

/// Reset and enable inputs (by name) with no defined state, unless their
/// part pulls them up inside ([`PULLED_UP`]).
fn reset_floating(o: &mut Out, m: &Model) {
    use crate::symbol::PinType;
    let k = o.cover(Code::ReviewResetFloating);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if m.comps[c].dnp {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if pin.ty != Some(PinType::Input) || !RESETS.contains(&m.pin_name(c, i).as_str()) {
                continue;
            }
            if pulled_up(m, c).contains(&m.pin_name(c, i)) {
                o.coverage[k].skipped.push(json!({"ref": m.pin_ref(c, i),
                    "reason": format!("pulled up inside its part ({PULLED_UP})")}));
                continue;
            }
            o.coverage[k].judged += 1;
            let floating = match pin.net {
                None => !pin.nc,
                Some(n) => !defined(m, n),
            };
            if floating {
                let label = m.pin_label(c, i);
                let name = pin.name.clone().unwrap_or_default();
                let net = pin.net.map(|n| m.nets[n].name.clone());
                o.add(
                    Code::ReviewResetFloating,
                    vec![m.pin_ref(c, i)],
                    format!(
                        "{label} ({name}) has no defined state: nothing drives {} and no resistor holds it",
                        net.as_deref().unwrap_or("it")
                    ),
                    json!({"pin": label, "net": net}),
                );
            }
        }
    }
}

/// A capacitor of at least [`REGULATOR_CAP_F`] (its value known) from net
/// `n` to ground.
fn decoupled(m: &Model, n: usize) -> bool {
    m.across(n, Category::Capacitor).iter().any(|(c, other)| {
        m.nets[*other].ground
            && m.quantity(*c, Dim::CAPACITANCE, "capacitance")
                .is_some_and(|f| f >= REGULATOR_CAP_F * (1.0 - 1e-9))
    })
}

/// Regulators' input and output pins (by name) with no capacitor to
/// ground.
fn regulator_caps(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewRegulatorCaps);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Regulator) {
            continue;
        }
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
            o.coverage[k].judged += 1;
        }
    }
}

/// Crystals' load: their two capacitors to ground in series, plus the
/// stray, against `load_capacitance`.
fn crystal_load(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewCrystalLoad);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Crystal) {
            continue;
        }
        let Some(cl) = m.param(c, "load_capacitance", Dim::CAPACITANCE) else {
            o.coverage[k].skipped.push(json!({"ref": m.comp_ref(c),
                "reason": "no load_capacitance parameter"}));
            continue;
        };
        let mut nets: Vec<usize> = occ
            .pins
            .iter()
            .filter_map(|p| p.net)
            .filter(|n| !m.nets[*n].rail)
            .collect();
        nets.sort();
        nets.dedup();
        let caps: Vec<Vec<usize>> = nets
            .iter()
            .map(|n| {
                m.across(*n, Category::Capacitor)
                    .into_iter()
                    .filter(|(_, other)| m.nets[*other].ground)
                    .map(|(x, _)| x)
                    .collect()
            })
            .collect();
        let pair: Vec<(usize, f64)> = caps
            .iter()
            .filter_map(|cs| match cs.as_slice() {
                [x] => Some((*x, m.quantity(*x, Dim::CAPACITANCE, "capacitance")?)),
                _ => None,
            })
            .collect();
        if nets.len() != 2 || pair.len() != 2 {
            o.coverage[k].skipped.push(json!({"ref": m.comp_ref(c),
                "reason": "not two signal pins each with one capacitor of known value to ground"}));
            continue;
        }
        o.coverage[k].judged += 1;
        let (c1, c2) = (pair[0].1 * 1e12, pair[1].1 * 1e12);
        let load = c1 * c2 / (c1 + c2) + STRAY_PF;
        let need = cl * 1e12;
        if (load - need).abs() > CRYSTAL_TOLERANCE * need {
            let names: Vec<&str> = pair.iter().map(|x| m.comps[x.0].refdes.as_str()).collect();
            let mut refs = vec![m.comp_ref(c)];
            refs.extend(pair.iter().map(|x| m.comp_ref(x.0)));
            o.add(
                Code::ReviewCrystalLoad,
                refs,
                format!(
                    "{}'s load is {} pF ({} in series plus {STRAY_PF} pF stray), not its {} pF",
                    m.comps[c].refdes,
                    round(load),
                    names.join(" and "),
                    round(need)
                ),
                json!({"crystal": m.comps[c].refdes, "load_pf": round(load), "required_pf": round(need),
                       "stray_pf": STRAY_PF, "capacitors": names}),
            );
        }
    }
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// USB-C CC pins (by name) without a 5.1 kΩ resistor to ground.
fn usb_c_cc(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewUsbCCc);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Connector) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            let name = m.pin_name(c, i);
            if name != "CC1" && name != "CC2" && name != "CC" {
                continue;
            }
            o.coverage[k].judged += 1;
            let label = m.pin_label(c, i);
            let downs: Vec<(usize, Option<f64>)> = pin
                .net
                .map(|n| {
                    m.across(n, Category::Resistor)
                        .into_iter()
                        .filter(|(_, other)| m.nets[*other].ground)
                        .map(|(r, _)| (r, m.quantity(r, Dim::RESISTANCE, "resistance")))
                        .collect()
                })
                .unwrap_or_default();
            let ok = downs
                .iter()
                .any(|(_, v)| v.is_some_and(|v| (v - CC_OHMS).abs() <= CC_TOLERANCE * CC_OHMS));
            if ok {
                continue;
            }
            let ohms = downs.first().and_then(|d| d.1);
            let reason = if downs.is_empty() { "missing" } else { "value" };
            o.add(
                Code::ReviewUsbCCc,
                vec![m.pin_ref(c, i)],
                match reason {
                    "missing" => format!("{label} has no 5.1 kΩ pull-down: a sink can't be seen"),
                    _ => format!(
                        "{label}'s pull-down is {} Ω, not 5.1 kΩ",
                        ohms.map_or("unknown".into(), |v| format!("{}", round(v)))
                    ),
                },
                json!({"connector": m.comps[c].refdes, "pin": label,
                       "net": pin.net.map(|n| m.nets[n].name.clone()), "reason": reason,
                       "ohms": ohms.map(round)}),
            );
        }
    }
}

/// External connectors (tagged `external`, or USB's by their pins'
/// names): each signal net with no diode to a rail or ground.
fn connector_esd(o: &mut Out, m: &Model) {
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
            o.coverage[k].judged += 1;
            let protected = m
                .across(n, Category::Diode)
                .iter()
                .any(|(_, other)| m.nets[*other].rail);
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
fn unused_input(o: &mut Out, m: &Model) {
    use crate::symbol::PinType;
    let k = o.cover(Code::ReviewUnusedInput);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !(is(m, c, Category::Ic) || is(m, c, Category::Regulator)) {
            continue;
        }
        o.coverage[k].judged += 1;
        for (i, pin) in occ.pins.iter().enumerate() {
            if pin.ty == Some(PinType::Input) && pin.net.is_none() && !pin.nc {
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

/// LEDs in series with one resistor between two rails: the current
/// `(V₁ − V₂ − Vf) / R` against `current_rating`.
fn led_current(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewLedCurrent);
    for c in 0..m.comps.len() {
        if !is(m, c, Category::Led) {
            continue;
        }
        let skip = |o: &mut Out, why: &str| {
            o.coverage[k]
                .skipped
                .push(json!({"ref": m.comp_ref(c), "reason": why}));
        };
        let (Some(vf), Some(rating)) = (
            m.param(c, "forward_voltage", Dim::VOLTAGE),
            m.param(c, "current_rating", Dim::CURRENT),
        ) else {
            skip(o, "no forward_voltage or current_rating parameter");
            continue;
        };
        let Some((a, b)) = m.ends(c) else {
            skip(o, "not two pins on nets");
            continue;
        };
        // One end on a rail, the other through one resistor to a rail.
        let chain = [(a, b), (b, a)].into_iter().find_map(|(rail_end, mid)| {
            let v1 = m.nets[rail_end]
                .volts
                .or(m.nets[rail_end].ground.then_some(0.0))?;
            match m.across(mid, Category::Resistor).as_slice() {
                [(r, far)] if m.on[mid].len() == 2 => {
                    let v2 = m.nets[*far].volts.or(m.nets[*far].ground.then_some(0.0))?;
                    Some((*r, (v1 - v2).abs()))
                }
                _ => None,
            }
        });
        let Some((r, volts)) = chain else {
            skip(
                o,
                "not one resistor between it and two rails of known voltage",
            );
            continue;
        };
        let Some(ohms) = m
            .quantity(r, Dim::RESISTANCE, "resistance")
            .filter(|v| *v > 0.0)
        else {
            skip(o, "its resistor's value isn't known");
            continue;
        };
        o.coverage[k].judged += 1;
        let amps = (volts - vf).max(0.0) / ohms;
        if amps > rating {
            o.add(
                Code::ReviewLedCurrent,
                vec![m.comp_ref(c), m.comp_ref(r)],
                format!(
                    "{} draws {} mA through {}, past its {} mA",
                    m.comps[c].refdes,
                    round(amps * 1000.0),
                    m.comps[r].refdes,
                    round(rating * 1000.0)
                ),
                json!({"led": m.comps[c].refdes, "resistor": m.comps[r].refdes,
                       "amps": round(amps * 1e6) / 1e6, "rating_amps": rating}),
            );
        }
    }
}

/// Resistors in series from `r` (leaving net `from` for `to`) through
/// nets that join only two resistors, to a rail with a voltage: the
/// resistors and the rail.
fn chain(m: &Model, r: usize, from: usize, to: usize) -> Option<(Vec<usize>, usize)> {
    let (mut rs, mut at, mut prev) = (vec![r], to, from);
    for _ in 0..8 {
        if m.supply(at) {
            return Some((rs, at));
        }
        let next: Vec<(usize, usize)> = m
            .across(at, Category::Resistor)
            .into_iter()
            .filter(|(x, _)| !rs.contains(x))
            .collect();
        match next.as_slice() {
            [(x, other)] if m.on[at].len() == 2 && *other != prev => {
                rs.push(*x);
                prev = at;
                at = *other;
            }
            _ => return None,
        }
    }
    None
}

/// Regulators' feedback pins (by name) on a divider: a resistor to ground
/// and resistors in series to a rail. `Vref · (1 + top / bottom)` against
/// the rail.
fn divider_ratio(o: &mut Out, m: &Model) {
    let k = o.cover(Code::ReviewDividerRatio);
    for (c, occ) in m.nl.occurrences.iter().enumerate() {
        if !is(m, c, Category::Regulator) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if !FEEDBACK.contains(&m.pin_name(c, i).as_str()) {
                continue;
            }
            let Some(n) = pin.net else { continue };
            let skip = |o: &mut Out, why: &str| {
                o.coverage[k]
                    .skipped
                    .push(json!({"ref": m.pin_ref(c, i), "reason": why}));
            };
            let Some(vref) = m.param(c, "reference_voltage", Dim::VOLTAGE) else {
                skip(o, "no reference_voltage parameter");
                continue;
            };
            let rs = m.across(n, Category::Resistor);
            let bottom = rs.iter().find(|(_, other)| m.nets[*other].ground);
            let top = rs
                .iter()
                .filter(|(_, other)| !m.nets[*other].ground)
                .find_map(|(r, other)| chain(m, *r, n, *other));
            let (Some((rb, _)), Some((top, rail))) = (bottom, top) else {
                skip(
                    o,
                    "not a resistor to ground and resistors in series to a rail of known voltage",
                );
                continue;
            };
            let names: Vec<&str> = top.iter().map(|r| m.comps[*r].refdes.as_str()).collect();
            let top_name = names.join("+");
            let (Some(b), Some(t)) = (
                m.quantity(*rb, Dim::RESISTANCE, "resistance"),
                top.iter()
                    .map(|r| m.quantity(*r, Dim::RESISTANCE, "resistance"))
                    .sum::<Option<f64>>(),
            ) else {
                skip(o, "a divider resistor's value isn't known");
                continue;
            };
            let rail = &rail;
            o.coverage[k].judged += 1;
            let set = vref * (1.0 + t / b);
            let want = m.nets[*rail].volts.unwrap_or(0.0);
            if (set - want).abs() > DIVIDER_TOLERANCE * want {
                let label = m.pin_label(c, i);
                o.add(
                    Code::ReviewDividerRatio,
                    std::iter::once(m.pin_ref(c, i))
                        .chain(top.iter().map(|r| m.comp_ref(*r)))
                        .chain(std::iter::once(m.comp_ref(*rb)))
                        .collect(),
                    format!(
                        "{}'s divider ({} over {}) sets {} V, not {}'s {} V",
                        m.comps[c].refdes,
                        top_name,
                        m.comps[*rb].refdes,
                        round(set),
                        m.nets[*rail].name,
                        want
                    ),
                    json!({"regulator": m.comps[c].refdes, "pin": label, "set_volts": round(set),
                           "rail": m.nets[*rail].name, "rail_volts": want,
                           "top": top_name, "bottom": m.comps[*rb].refdes}),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{Comp, Net};
    use super::*;
    use crate::netlist::{FlatNet, Netlist, Occurrence, PinOcc};
    use crate::symbol::PinType::{self, Bidirectional, Input, Passive, PowerIn, PowerOut};

    /// A part: refdes, category, value, parameters, and its pins as
    /// (name, type, net; "" for no net, "NC" for no-connect).
    #[derive(Clone)]
    struct Part {
        refdes: &'static str,
        cat: Category,
        value: Option<&'static str>,
        params: Vec<(&'static str, &'static str)>,
        pins: Vec<(&'static str, PinType, &'static str)>,
    }

    fn part(
        refdes: &'static str,
        cat: Category,
        params: &[(&'static str, &'static str)],
        pins: &[(&'static str, PinType, &'static str)],
    ) -> Part {
        Part {
            refdes,
            cat,
            value: None,
            params: params.to_vec(),
            pins: pins.to_vec(),
        }
    }

    fn r(refdes: &'static str, value: &'static str, a: &'static str, b: &'static str) -> Part {
        Part {
            value: Some(value),
            ..part(
                refdes,
                Category::Resistor,
                &[],
                &[("1", Passive, a), ("2", Passive, b)],
            )
        }
    }

    /// A capacitor from `a` to ground.
    fn c(refdes: &'static str, value: &'static str, a: &'static str) -> Part {
        Part {
            value: Some(value),
            ..part(
                refdes,
                Category::Capacitor,
                &[],
                &[("1", Passive, a), ("2", Passive, "GND")],
            )
        }
    }

    /// The rails: name and volts (0 is ground); every other net a signal.
    const RAILS: &[(&str, f64)] = &[("3V3", 3.3), ("5V", 5.0), ("GND", 0.0)];

    /// The built-in checks' findings of `parts`: each code and its details.
    fn found(parts: &[Part]) -> Vec<(String, Value)> {
        found_tied(parts, &[])
    }

    /// As [`found`], with each pair of nets in `ties` tied by a bridged
    /// jumper (ryueda 16.E).
    fn found_tied(parts: &[Part], ties: &[(&str, &str)]) -> Vec<(String, Value)> {
        let mut names: Vec<&str> = Vec::new();
        for p in parts {
            for (_, _, n) in &p.pins {
                if !n.is_empty() && *n != "NC" && !names.contains(n) {
                    names.push(n);
                }
            }
        }
        let block = Id::parse("top", "block").unwrap();
        let nl = Netlist {
            design: Id::parse("main", "design").unwrap(),
            root: block.clone(),
            occurrences: parts
                .iter()
                .map(|p| Occurrence {
                    reference: format!("top/{}", p.refdes.to_lowercase()),
                    block: block.clone(),
                    component: Id::parse(&p.refdes.to_lowercase(), "component").unwrap(),
                    refdes: Some(p.refdes.to_owned()),
                    refdes_error: None,
                    of: "lib/x/libcomp/x".into(),
                    footprint: None,
                    value: p.value.map(str::to_owned),
                    pins: p
                        .pins
                        .iter()
                        .enumerate()
                        .map(|(k, (name, ty, net))| PinOcc {
                            number: (k + 1).to_string(),
                            name: Some((*name).to_owned()),
                            text: None,
                            ty: Some(*ty),
                            pads: Vec::new(),
                            net: names.iter().position(|x| x == net),
                            nc: *net == "NC",
                            in_symbol: true,
                        })
                        .collect(),
                    library: None,
                    libcomp_faults: Vec::new(),
                    footprint_unlisted: false,
                    file: String::new(),
                    jumper: None,
                    jumper_from: None,
                })
                .collect(),
            nets: names
                .iter()
                .map(|n| FlatNet {
                    id: format!("top/{n}"),
                    name: (*n).to_owned(),
                    rail: None,
                    class: None,
                    pair: None,
                    impedance: None,
                    members: Vec::new(),
                    ports: Vec::new(),
                    voltages: Vec::new(),
                    net: None,
                })
                .collect(),
            ties: Vec::new(),
        };
        let mut on = vec![Vec::new(); names.len()];
        for (k, o) in nl.occurrences.iter().enumerate() {
            for (i, pin) in o.pins.iter().enumerate() {
                if let Some(n) = pin.net {
                    on[n].push((k, i));
                }
            }
        }
        let m = Model {
            nl: &nl,
            comps: parts
                .iter()
                .map(|p| Comp {
                    refdes: p.refdes.to_owned(),
                    category: Some(p.cat),
                    value: p.value.map(str::to_owned),
                    params: p
                        .params
                        .iter()
                        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                        .collect(),
                    tags: Vec::new(),
                    dnp: false,
                })
                .collect(),
            nets: names
                .iter()
                .map(|n| {
                    let rail = RAILS.iter().find(|r| r.0 == *n);
                    Net {
                        name: (*n).to_owned(),
                        volts: rail.map(|r| r.1),
                        rail: rail.is_some(),
                        ground: rail.is_some_and(|r| r.1 == 0.0),
                    }
                })
                .collect(),
            tie_of: {
                let at = |x: &str| names.iter().position(|n| *n == x).unwrap();
                let mut t: Vec<usize> = (0..names.len()).collect();
                for (a, b) in ties {
                    let (a, b) = (t[at(a)], t[at(b)]);
                    let (lo, hi) = (a.min(b), a.max(b));
                    for x in t.iter_mut() {
                        if *x == hi {
                            *x = lo;
                        }
                    }
                }
                t
            },
            on,
        };
        run(&nl.design, &m)
            .findings
            .into_iter()
            .map(|f| (json!(f.code).as_str().unwrap().to_owned(), f.details))
            .collect()
    }

    #[test]
    fn a_bus_needs_one_set_of_pullups() {
        let mcu = part(
            "U1",
            Category::Ic,
            &[],
            &[("SDA", Bidirectional, "SDA"), ("VDD", PowerIn, "3V3")],
        );
        let f = found(std::slice::from_ref(&mcu));
        assert_eq!(f[0].0, "review_bus_pullup");
        assert_eq!(f[0].1["reason"], "missing");
        assert!(found(&[mcu.clone(), r("R1", "4.7k", "SDA", "3V3")]).is_empty());
        let f = found(&[
            mcu,
            r("R1", "4.7k", "SDA", "3V3"),
            r("R2", "4.7k", "SDA", "3V3"),
        ]);
        assert_eq!(f[0].1["reason"], "two_sets");
        assert_eq!(f[0].1["pullups"], json!(["R1", "R2"]));
    }

    #[test]
    fn a_reset_input_needs_a_defined_state() {
        let mcu = part("U1", Category::Ic, &[], &[("RUN", Input, "RUN")]);
        // A resistor to a signal net holds nothing.
        let f = found(&[mcu.clone(), r("R1", "10k", "RUN", "X")]);
        assert_eq!(f[0].0, "review_reset_floating");
        assert_eq!(f[0].1["pin"], "U1/1");
        assert!(found(&[mcu, r("R1", "10k", "RUN", "3V3")]).is_empty());
    }

    #[test]
    fn a_reset_pulled_up_through_a_bridged_jumper_isnt_floating() {
        // ryueda 16.E: RUN reaches its pull-up's net X only through JP1.
        let mcu = part("U1", Category::Ic, &[], &[("RUN", Input, "RUN")]);
        let jp = part(
            "JP1",
            Category::Jumper,
            &[],
            &[("1", Passive, "RUN"), ("2", Passive, "X")],
        );
        let parts = [mcu, jp, r("R1", "10k", "X", "3V3")];
        assert!(found_tied(&parts, &[("RUN", "X")]).is_empty());
        let f = found(&parts);
        assert_eq!(f[0].0, "review_reset_floating", "{f:?}");
    }

    #[test]
    fn a_jumper_without_a_state_conducts_as_other_did() {
        // ryueda 16.E: JP now infers the jumper category; a jumper with no
        // state read still holds a net at a rail, as `other` did.
        let mcu = part("U1", Category::Ic, &[], &[("EN", Input, "EN")]);
        let jp = part(
            "JP1",
            Category::Jumper,
            &[],
            &[("1", Passive, "EN"), ("2", Passive, "3V3")],
        );
        assert!(found(&[mcu, jp]).is_empty());
    }

    #[test]
    fn a_reset_its_part_pulls_up_inside_is_defined() {
        // The RP2040's RUN has an on-chip pull-up: its library component
        // says so, and a bare RUN is no finding.
        let mcu = part(
            "U1",
            Category::Ic,
            &[("review.pulled_up", "RUN, nEN")],
            &[("RUN", Input, "RUN"), ("EN", Input, "EN2")],
        );
        let f = found(std::slice::from_ref(&mcu));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].1["pin"], "U1/2");
        let bare = part("U1", Category::Ic, &[], &[("RUN", Input, "RUN")]);
        assert_eq!(found(&[bare])[0].0, "review_reset_floating");
    }

    #[test]
    fn a_regulator_needs_a_capacitor_each_side() {
        let reg = part(
            "U2",
            Category::Regulator,
            &[],
            &[("VIN", PowerIn, "5V"), ("VOUT", PowerOut, "3V3")],
        );
        // 100 nF on the output is decoupling, not the regulator's.
        let f = found(&[reg.clone(), c("C1", "10u", "5V"), c("C2", "100n", "3V3")]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "review_regulator_caps");
        assert_eq!(f[0].1["side"], "output");
        assert!(found(&[reg, c("C1", "10u", "5V"), c("C2", "1u", "3V3")]).is_empty());
    }

    #[test]
    fn a_crystals_load_is_its_capacitors_in_series_plus_the_stray() {
        let pins = [("1", Passive, "XIN"), ("2", Passive, "XOUT")];
        let y = part(
            "Y1",
            Category::Crystal,
            &[("load_capacitance", "12pF")],
            &pins,
        );
        // 15 pF and 15 pF: 7.5 + 5 = 12.5 pF, within 10 % of 12.
        assert!(found(&[y.clone(), c("C1", "15p", "XIN"), c("C2", "15p", "XOUT")]).is_empty());
        let f = found(&[y, c("C1", "33p", "XIN"), c("C2", "33p", "XOUT")]);
        assert_eq!(f[0].0, "review_crystal_load");
        assert_eq!(f[0].1["load_pf"], json!(21.5));
        assert_eq!(f[0].1["required_pf"], json!(12.0));
        // Without its load capacitance a crystal isn't judged.
        let bare = part("Y1", Category::Crystal, &[], &pins);
        assert!(found(&[bare, c("C1", "33p", "XIN"), c("C2", "33p", "XOUT")]).is_empty());
    }

    #[test]
    fn a_usb_c_sinks_cc_pins_need_5k1_to_ground() {
        let j = part(
            "J1",
            Category::Connector,
            &[],
            &[
                ("CC1", Passive, "CC1"),
                ("CC2", Passive, "CC2"),
                ("VBUS", Passive, "5V"),
            ],
        );
        let cc = |f: Vec<(String, Value)>| -> Vec<Value> {
            f.into_iter()
                .filter(|x| x.0 == "review_usb_c_cc")
                .map(|x| x.1)
                .collect()
        };
        let f = cc(found(&[
            j.clone(),
            r("R1", "5.1k", "CC1", "GND"),
            r("R2", "10k", "CC2", "GND"),
        ]));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0]["reason"], "value");
        assert_eq!(f[0]["ohms"], json!(10000.0));
        let f = cc(found(&[j]));
        assert_eq!(f.len(), 2, "{f:?}");
        assert_eq!(f[0]["reason"], "missing");
    }

    #[test]
    fn a_usb_connectors_signals_need_a_diode() {
        let j = part(
            "J1",
            Category::Connector,
            &[],
            &[("DP", Passive, "DP"), ("VBUS", Passive, "5V")],
        );
        let f = found(std::slice::from_ref(&j));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "review_connector_esd");
        assert_eq!(f[0].1["net"], "DP");
        let d = part(
            "D1",
            Category::Diode,
            &[],
            &[("A", Passive, "GND"), ("K", Passive, "DP")],
        );
        assert!(found(&[j, d]).is_empty());
    }

    #[test]
    fn an_ics_input_left_open_is_found_unless_no_connect() {
        let u = part(
            "U1",
            Category::Ic,
            &[],
            &[
                ("A", Input, ""),
                ("B", Input, "NC"),
                ("VDD", PowerIn, "3V3"),
            ],
        );
        let f = found(&[u]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "review_unused_input");
        assert_eq!(f[0].1["pin"], "U1/1");
    }

    #[test]
    fn an_leds_current_is_its_rails_less_its_drop_over_its_resistor() {
        let led = part(
            "D1",
            Category::Led,
            &[("forward_voltage", "2V"), ("current_rating", "20mA")],
            &[("A", Passive, "LA"), ("K", Passive, "GND")],
        );
        // (5 − 2) / 100 Ω = 30 mA, past 20.
        let f = found(&[led.clone(), r("R1", "100", "5V", "LA")]);
        assert_eq!(f[0].0, "review_led_current");
        assert_eq!(f[0].1["amps"], json!(0.03));
        // (5 − 2) / 1 kΩ = 3 mA.
        assert!(found(&[led, r("R1", "1k", "5V", "LA")]).is_empty());
    }

    #[test]
    fn a_feedback_divider_sets_its_rail() {
        let reg = part(
            "U2",
            Category::Regulator,
            &[("reference_voltage", "0.8V")],
            &[
                ("VIN", PowerIn, "5V"),
                ("VOUT", PowerOut, "3V3"),
                ("FB", Input, "FB"),
            ],
        );
        // 0.8 · (1 + (20k + 11k) / 10k) = 3.28 V, within 3 % of 3.3.
        let mut parts = vec![
            reg,
            c("C1", "10u", "5V"),
            c("C2", "10u", "3V3"),
            r("R1", "20k", "3V3", "MID"),
            r("R2", "11k", "MID", "FB"),
            r("R3", "10k", "FB", "GND"),
        ];
        let f = found(&parts);
        assert!(f.is_empty(), "{f:?}");
        // 0.8 · (1 + 31k / 20k) = 2.04 V.
        parts[5] = r("R3", "20k", "FB", "GND");
        let f = found(&parts);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "review_divider_ratio");
        assert_eq!(f[0].1["set_volts"], json!(2.04));
        // The top is named from the feedback pin toward the rail.
        assert_eq!(f[0].1["top"], "R2+R1");
    }
}
