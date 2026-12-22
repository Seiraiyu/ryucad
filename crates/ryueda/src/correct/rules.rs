//! The twelve correctness rules: their table and their judges.

use super::{Cx, Hit};
use crate::netlist::drives;
use crate::symbol::PinType;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use ryusch::lint::Rule;
use serde_json::json;

/// Every rule's hits over the design, in the table's order.
pub fn all(cx: &Cx) -> Vec<Hit> {
    let mut out = Vec::new();
    input_floating(cx, &mut out);
    decoupling_missing(cx, &mut out);
    pull_missing(cx, &mut out);
    level_mismatch(cx, &mut out);
    input_overvoltage(cx, &mut out);
    cap_rating(cx, &mut out);
    resistor_power(cx, &mut out);
    regulator_input(cx, &mut out);
    connector_unprotected(cx, &mut out);
    testpoint_missing(cx, &mut out);
    name_convention(cx, &mut out);
    part_sourcing(cx, &mut out);
    out
}

/// The category of occurrence `o`.
pub fn cat(cx: &Cx, o: usize) -> Option<Category> {
    cx.m.comps[o].category
}

/// Whether net `n` is a rail.
pub fn rail(cx: &Cx, n: usize) -> bool {
    cx.nl.nets[n].rail.is_some()
}

/// Present pins on net `n`: (occurrence, pin), DNP parts left out.
pub fn on<'c>(cx: &'c Cx, n: usize) -> impl Iterator<Item = (usize, usize)> + 'c {
    cx.m.on[n].iter().copied().filter(|(o, _)| !cx.absent[*o])
}

/// Resistors from net `n` to a rail with a voltage above zero.
pub(crate) fn pullups(m: &crate::dreview::model::Model, n: usize) -> Vec<usize> {
    m.across(n, Category::Resistor)
        .into_iter()
        .filter(|(_, other)| m.supply(*other))
        .map(|(r, _)| r)
        .collect()
}

/// Whether a diode joins net `n` to a rail: review's `connector_esd`
/// protection, and half of [`protected`]'s.
pub(crate) fn diode_to_rail(m: &crate::dreview::model::Model, n: usize) -> bool {
    m.across(n, Category::Diode)
        .iter()
        .any(|(_, other)| m.nets[*other].rail)
}

/// An input on no net and not marked not connected: review's
/// `unused_input`, and [`input_floating`]'s no-net half.
pub(crate) fn open_input(pin: &crate::netlist::PinOcc) -> bool {
    pin.ty == Some(PinType::Input) && pin.net.is_none() && !pin.nc
}

/// Whether a present two-terminal part of one of `cats` joins net `n`
/// to a rail.
pub fn to_rail(cx: &Cx, n: usize, cats: &[Category]) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    on(cx, n).any(|(c, _)| {
        seen.insert(c)
            && cat(cx, c).is_some_and(|k| cats.contains(&k))
            && cx.m.ends(c).is_some_and(|(a, b)| {
                let other = if a == n { b } else { a };
                other != n && rail(cx, other)
            })
    })
}

/// The parts that pull or tie a net to a rail: a resistor, a ferrite or
/// inductor, a fuse, or an `other` two-terminal part (a 0 Ω jumper).
pub const PULLS: [Category; 5] = [
    Category::Resistor,
    Category::FerriteBead,
    Category::Inductor,
    Category::Fuse,
    Category::Other,
];

/// Whether a resistor or a link joins net `n` to a rail (a pull).
pub fn pulled(cx: &Cx, n: usize) -> bool {
    to_rail(cx, n, &PULLS)
}

/// Whether a present resistor joins net `n` to a supply above 0 V (a
/// pull-up, as review's [`pullups`] has it): a resistor to ground is a
/// pull-down, and holds no open collector high.
pub fn pulled_up(cx: &Cx, n: usize) -> bool {
    pullups(cx.m, n).into_iter().any(|r| !cx.absent[r])
}

/// Whether something sets net `n`'s level: a rail, an edge port, a
/// connector's pin (the net leaves the board), a pin that drives or pulls
/// it (open collector or emitter), or a pull.
pub fn set(cx: &Cx, n: usize) -> bool {
    rail(cx, n)
        || !cx.nl.nets[n].ports.is_empty()
        || on(cx, n).any(|(o, i)| {
            let t = cx.nl.occurrences[o].pins[i].ty;
            drives(t)
                || matches!(t, Some(PinType::OpenCollector | PinType::OpenEmitter))
                || cat(cx, o) == Some(Category::Connector)
        })
        || pulled(cx, n)
}

/// Whether pin `i` of occurrence `o` is one a capacitor holds: its
/// pin_data's role is analog, bypass or reference.
pub fn held(cx: &Cx, o: usize, i: usize) -> bool {
    crate::netlist::pin_data(cx.p, &cx.nl.occurrences[o], i)
        .and_then(|d| d.role)
        .is_some_and(|r| r.held_by_capacitor())
}

/// A pin as a message names it: `U3/26 (RUN)`.
pub fn pin_text(cx: &Cx, o: usize, i: usize) -> String {
    let pin = &cx.nl.occurrences[o].pins[i];
    let label = cx.m.pin_label(o, i);
    match pin.text.as_deref().or(pin.name.as_deref()) {
        Some(n) if n != pin.number => format!("{label} ({n})"),
        _ => label,
    }
}

/// A logic input of a part that isn't generic (connectors, test points,
/// other) with no net and no `nc` mark, or on a net nothing sets (and no
/// capacitor holds, for an analog pin).
fn input_floating(cx: &Cx, out: &mut Vec<Hit>) {
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) || cat(cx, o).is_some_and(|c| c.often_generic()) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if pin.ty != Some(PinType::Input) || pin.nc {
                continue;
            }
            let (floating, no_net) = match pin.net {
                None => (open_input(pin), true),
                // A capacitor to a rail holds a pin its pin_data calls
                // analog, bypass or reference (a regulator's BP), never
                // a logic input.
                Some(n) => (
                    !set(cx, n) && !(held(cx, o, i) && to_rail(cx, n, &[Category::Capacitor])),
                    false,
                ),
            };
            if !floating {
                continue;
            }
            let what = pin_text(cx, o, i);
            out.push(Hit {
                code: "sch_input_floating",
                occ: o,
                pins: vec![i],
                also: Vec::new(),
                message: if no_net {
                    format!("input {what} is on no net: tie it, or mark it not connected")
                } else {
                    format!("input {what} is on a net nothing drives or pulls")
                },
                details: json!({"no_net": no_net}),
            });
        }
    }
}

/// A `decoupling` parameter: `2x100nF+1x4.7uF`, capacitors per supply
/// net of the part, each at least its value (less 20%).
#[derive(Clone, Debug, PartialEq)]
pub struct Spec(pub Vec<(usize, f64)>);

impl Spec {
    pub fn read(text: &str) -> Option<Spec> {
        let mut v = Vec::new();
        for term in text.split('+') {
            let (n, val) = term.trim().split_once(['x', '×'])?;
            let n: usize = n.trim().parse().ok()?;
            let f = crate::si::channel::quantity(val.trim(), Dim::CAPACITANCE)?;
            if n == 0 || f.is_nan() || f <= 0.0 {
                return None;
            }
            v.push((n, f));
        }
        (!v.is_empty()).then_some(Spec(v))
    }

    /// Whether `caps` (farads) meet it: the largest wants matched first,
    /// each by a capacitor of at least 80% of its value.
    pub fn met(&self, caps: &[f64]) -> bool {
        let mut left: Vec<f64> = caps.to_vec();
        left.sort_by(|a, b| b.total_cmp(a));
        let mut want: Vec<f64> = self
            .0
            .iter()
            .flat_map(|(n, f)| std::iter::repeat_n(*f, *n))
            .collect();
        want.sort_by(|a, b| b.total_cmp(a));
        for w in want {
            // The smallest capacitor that meets it, so larger ones are
            // left for larger wants.
            let Some(k) = left.iter().rposition(|c| *c >= w * 0.8) else {
                return false;
            };
            left.remove(k);
        }
        true
    }
}

/// Each non-ground supply net of the ICs and regulators: its capacitors
/// to ground, pooled, against the sum of what the parts on it want (each
/// part's `decoupling`, else one per supply pin on that net, of any
/// value). A capacitor counts once: the wants are matched largest first,
/// each by the smallest capacitor left that meets it, and a part with a
/// want left unmet is the finding.
///
/// By connection, not by where they are drawn: layouts and people draw
/// bypass capacitors on a power sheet apart from their part (the
/// RP2040's nine on +3V3 are), and the board, not the drawing, says how
/// near they sit.
fn decoupling_missing(cx: &Cx, out: &mut Vec<Hit>) {
    use std::collections::BTreeMap;
    // Net -> part -> its supply pins on the net.
    let mut parts: BTreeMap<usize, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) || !matches!(cat(cx, o), Some(Category::Ic | Category::Regulator)) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if pin.ty == Some(PinType::PowerIn)
                && let Some(n) = pin.net
                && !cx.m.nets[n].ground
            {
                parts.entry(n).or_default().entry(o).or_default().push(i);
            }
        }
    }
    for (n, on_net) in parts {
        let caps: Vec<f64> =
            cx.m.across(n, Category::Capacitor)
                .iter()
                .filter(|(c, other)| cx.subject(*c) && cx.m.nets[*other].ground)
                .map(|(c, _)| {
                    cx.m.quantity(*c, Dim::CAPACITANCE, "capacitance")
                        .unwrap_or(0.0)
                })
                .collect();
        // Every part's wants: (farads, 0 for any; part), largest first.
        let mut wants: Vec<(f64, usize)> = Vec::new();
        let mut want_text: BTreeMap<usize, String> = BTreeMap::new();
        for (&o, pins) in &on_net {
            let text = cx.m.comps[o].params.get("decoupling");
            match text.and_then(|t| Spec::read(t)) {
                Some(s) => {
                    for (k, f) in &s.0 {
                        wants.extend(std::iter::repeat_n((*f, o), *k));
                    }
                    want_text.insert(o, text.cloned().unwrap_or_default());
                }
                None => {
                    wants.extend(std::iter::repeat_n((0.0, o), pins.len()));
                    want_text.insert(o, format!("{}x any", pins.len()));
                }
            }
        }
        wants.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut left = caps.clone();
        left.sort_by(|a, b| b.total_cmp(a));
        let mut got: BTreeMap<usize, usize> = BTreeMap::new();
        let mut short: BTreeMap<usize, usize> = BTreeMap::new();
        for (w, o) in wants {
            match left.iter().rposition(|c| *c >= w * 0.8) {
                Some(k) => {
                    left.remove(k);
                    *got.entry(o).or_default() += 1;
                }
                None => *short.entry(o).or_default() += 1,
            }
        }
        let shared = on_net.len() > 1;
        for (o, missing) in short {
            let want = &want_text[&o];
            let found = got.get(&o).copied().unwrap_or(0);
            let mut message = format!(
                "{}'s supply {} has {found} capacitor(s) to ground for it; it wants {want}",
                cx.m.comps[o].refdes, cx.nl.nets[n].name
            );
            if shared {
                message.push_str(&format!(
                    " (the net's {} capacitor(s) are shared by {} parts)",
                    caps.len(),
                    on_net.len()
                ));
            }
            out.push(Hit {
                code: "sch_decoupling_missing",
                occ: o,
                pins: on_net[&o].clone(),
                also: on_net.keys().copied().filter(|k| *k != o).collect(),
                message,
                details: json!({
                    "want": want,
                    "found": format!("{found} of {}", found + missing),
                }),
            });
        }
    }
}

/// Names of reset, enable and boot pins, matched whole (normalised: case
/// and punctuation aside, an active-low `N` before or after).
const ROLE_NAMES: [&str; 7] = ["RESET", "RST", "RUN", "EN", "ENABLE", "BOOT", "BOOTSEL"];

/// Whether pin `i` of occurrence `o` is a reset, enable or boot pin: by
/// its pin_data's role, else by its name.
pub fn role_pin(cx: &Cx, o: usize, i: usize) -> bool {
    if let Some(r) = crate::netlist::pin_data(cx.p, &cx.nl.occurrences[o], i).and_then(|d| d.role) {
        return matches!(
            r,
            crate::libcomp::PinRole::Reset
                | crate::libcomp::PinRole::Enable
                | crate::libcomp::PinRole::Boot
        );
    }
    let pin = &cx.nl.occurrences[o].pins[i];
    let Some(name) = pin.text.as_deref().or(pin.name.as_deref()) else {
        return false;
    };
    let name = crate::dreview::model::norm(name);
    let forms = [
        Some(name.as_str()),
        name.strip_prefix('N'),
        name.strip_suffix('N'),
        name.strip_suffix('B'),
    ];
    forms.into_iter().flatten().any(|f| ROLE_NAMES.contains(&f))
}

/// Open-collector (open-drain) nets with no pull-up; reset, enable and
/// boot inputs on a net that nothing sets. An input with no net is
/// `sch_input_floating`'s.
fn pull_missing(cx: &Cx, out: &mut Vec<Hit>) {
    for (n, net) in cx.nl.nets.iter().enumerate() {
        if rail(cx, n) {
            continue;
        }
        let ocs: Vec<(usize, usize)> = on(cx, n)
            .filter(|(o, i)| {
                cx.subject(*o) && cx.nl.occurrences[*o].pins[*i].ty == Some(PinType::OpenCollector)
            })
            .collect();
        if let Some(&(o, i)) = ocs.first()
            && !pulled_up(cx, n)
            && !on(cx, n).any(|(c, _)| cat(cx, c) == Some(Category::Connector))
        {
            out.push(Hit {
                code: "sch_pull_missing",
                occ: o,
                pins: vec![i],
                also: ocs.iter().skip(1).map(|(o, _)| *o).collect(),
                message: format!(
                    "{} is open collector ({}) with no pull-up to a rail",
                    net.name,
                    pin_text(cx, o, i)
                ),
                details: json!({"net": net.name}),
            });
        }
    }
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if pin.ty != Some(PinType::Input) || !role_pin(cx, o, i) {
                continue;
            }
            let Some(n) = pin.net else { continue };
            if !set(cx, n) {
                out.push(Hit {
                    code: "sch_pull_missing",
                    occ: o,
                    pins: vec![i],
                    also: Vec::new(),
                    message: format!(
                        "{} has neither a pull nor a driver on {}",
                        pin_text(cx, o, i),
                        cx.nl.nets[n].name
                    ),
                    details: json!({"net": cx.nl.nets[n].name}),
                });
            }
        }
    }
}

use crate::netlist::volts_text;

/// A pin's working voltage (its domain rail, else its part's highest
/// supply): `netlist::pin_supply`.
pub fn pin_v(cx: &Cx, o: usize, i: usize) -> Option<(f64, String)> {
    crate::netlist::pin_supply(cx.p, &cx.nl.occurrences, &cx.nl.nets, o, i)
}

/// Each signal net driven at a known level: every input of another part
/// on it that the level doesn't reach. With the input's `vih`, the level
/// must clear it by LEVEL_MARGIN; else it may sit at most LEVEL_MARGIN
/// under the input's working voltage. A level above what an input takes
/// is `sch_input_overvoltage`'s.
fn level_mismatch(cx: &Cx, out: &mut Vec<Hit>) {
    for (n, net) in cx.nl.nets.iter().enumerate() {
        if rail(cx, n) {
            continue;
        }
        let Some(level) = &net.level else { continue };
        let drivers: Vec<usize> = on(cx, n)
            .filter(|(o, i)| drives(cx.nl.occurrences[*o].pins[*i].ty))
            .map(|(o, _)| o)
            .collect();
        for (o, i) in on(cx, n) {
            let pin = &cx.nl.occurrences[o].pins[i];
            if !cx.subject(o) || pin.ty != Some(PinType::Input) || drivers.contains(&o) {
                continue;
            }
            let Some((v, from)) = pin_v(cx, o, i) else {
                continue;
            };
            let vih =
                crate::netlist::pin_data(cx.p, &cx.nl.occurrences[o], i).and_then(|d| d.vih_v());
            let (low, input_level, against) = match vih {
                Some(t) => (
                    level.volts < t * (1.0 + super::LEVEL_MARGIN),
                    volts_text(t),
                    format!("its VIH is {}", volts_text(t)),
                ),
                None => (
                    level.volts < v * (1.0 - super::LEVEL_MARGIN),
                    volts_text(v),
                    format!("it works at {} ({from})", volts_text(v)),
                ),
            };
            if !low {
                continue;
            }
            out.push(Hit {
                code: "sch_level_mismatch",
                occ: o,
                pins: vec![i],
                also: drivers.clone(),
                message: format!(
                    "{} drives {} at {} and {against}; put a level shifter between",
                    net.name,
                    pin_text(cx, o, i),
                    volts_text(level.volts)
                ),
                details: json!({
                    "driver": level.from,
                    "driver_level": volts_text(level.volts),
                    "input_level": input_level,
                }),
            });
        }
    }
}

/// An input or bidirectional pin on a net whose level is above what it
/// takes: its `tolerant`, else its working voltage + OVERVOLTAGE_MARGIN_V.
fn input_overvoltage(cx: &Cx, out: &mut Vec<Hit>) {
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) {
            continue;
        }
        for (i, pin) in occ.pins.iter().enumerate() {
            if !matches!(pin.ty, Some(PinType::Input | PinType::Bidirectional)) {
                continue;
            }
            let Some(level) = pin.net.and_then(|n| cx.nl.nets[n].level.as_ref()) else {
                continue;
            };
            let tolerant = crate::netlist::pin_data(cx.p, occ, i).and_then(|d| d.tolerant_v());
            let (limit, limit_from) = match tolerant {
                Some(t) => (t, "pin_data tolerant".to_owned()),
                None => match pin_v(cx, o, i) {
                    Some((v, from)) => (
                        v + super::OVERVOLTAGE_MARGIN_V,
                        format!("{from} + {}", volts_text(super::OVERVOLTAGE_MARGIN_V)),
                    ),
                    None => continue,
                },
            };
            if level.volts > limit + 1e-9 {
                out.push(Hit {
                    code: "sch_input_overvoltage",
                    occ: o,
                    pins: vec![i],
                    also: Vec::new(),
                    message: format!(
                        "{} sees {} ({}); it takes at most {} ({limit_from})",
                        pin_text(cx, o, i),
                        volts_text(level.volts),
                        level.from,
                        volts_text(limit)
                    ),
                    details: json!({
                        "level": volts_text(level.volts),
                        "limit": volts_text(limit),
                        "limit_from": limit_from,
                    }),
                });
            }
        }
    }
}

/// A power as messages give it: `250 mW`, `1.5 W`.
fn watts_text(w: f64) -> String {
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    if w < 1.0 {
        format!("{} mW", r(w * 1e3))
    } else {
        format!("{} W", r(w))
    }
}

/// Both ends' levels of a two-ended part, when both are known.
fn ends_levels(cx: &Cx, o: usize) -> Option<(f64, f64)> {
    let (a, b) = cx.m.ends(o)?;
    let la = cx.nl.nets[a].level.as_ref()?.volts;
    let lb = cx.nl.nets[b].level.as_ref()?.volts;
    Some((la, lb))
}

/// A capacitor whose `voltage_rating` is under CAP_RATING_FACTOR times
/// the voltage across it.
fn cap_rating(cx: &Cx, out: &mut Vec<Hit>) {
    for o in 0..cx.nl.occurrences.len() {
        if !cx.subject(o) || cat(cx, o) != Some(Category::Capacitor) {
            continue;
        }
        let Some(rating) = cx.m.param(o, "voltage_rating", Dim::VOLTAGE) else {
            continue;
        };
        let Some((a, b)) = ends_levels(cx, o) else {
            continue;
        };
        let across = (a - b).abs();
        if rating + 1e-9 < super::CAP_RATING_FACTOR * across {
            out.push(Hit {
                code: "sch_cap_rating",
                occ: o,
                pins: Vec::new(),
                also: Vec::new(),
                message: format!(
                    "{} is rated {} with {} across it; it wants {} or more",
                    cx.m.comps[o].refdes,
                    volts_text(rating),
                    volts_text(across),
                    volts_text(super::CAP_RATING_FACTOR * across)
                ),
                details: json!({
                    "rating": volts_text(rating),
                    "across": volts_text(across),
                    "factor": super::CAP_RATING_FACTOR,
                }),
            });
        }
    }
}

/// A resistor straight between two rails dissipating more than
/// RESISTOR_POWER_FACTOR of its `power_rating`. A signal net's level is
/// its driver's high level, not a steady voltage, so only rails count.
fn resistor_power(cx: &Cx, out: &mut Vec<Hit>) {
    for o in 0..cx.nl.occurrences.len() {
        if !cx.subject(o) || cat(cx, o) != Some(Category::Resistor) {
            continue;
        }
        let Some((na, nb)) = cx.m.ends(o) else {
            continue;
        };
        if !(rail(cx, na) && rail(cx, nb)) {
            continue;
        }
        let (Some(r), Some(rating)) = (
            cx.m.quantity(o, Dim::RESISTANCE, "resistance"),
            cx.m.param(o, "power_rating", Dim::POWER),
        ) else {
            continue;
        };
        let Some((a, b)) = ends_levels(cx, o) else {
            continue;
        };
        if r <= 0.0 {
            continue;
        }
        let v = (a - b).abs();
        let w = v * v / r;
        if w > rating * super::RESISTOR_POWER_FACTOR + 1e-12 {
            out.push(Hit {
                code: "sch_resistor_power",
                occ: o,
                pins: Vec::new(),
                also: Vec::new(),
                message: format!(
                    "{} dissipates {} between {} and {}; rated {}, it wants at most {}",
                    cx.m.comps[o].refdes,
                    watts_text(w),
                    cx.nl.nets[na].name,
                    cx.nl.nets[nb].name,
                    watts_text(rating),
                    watts_text(rating * super::RESISTOR_POWER_FACTOR)
                ),
                details: json!({
                    "dissipates": watts_text(w),
                    "rating": watts_text(rating),
                    "factor": super::RESISTOR_POWER_FACTOR,
                }),
            });
        }
    }
}

/// A regulator whose input pin's net (a pin named as review's
/// `regulator_caps` reads one: VIN, IN, VI, PVIN, AVIN) is above its
/// `max_input_voltage`.
fn regulator_input(cx: &Cx, out: &mut Vec<Hit>) {
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) || cat(cx, o) != Some(Category::Regulator) {
            continue;
        }
        let Some(max) = cx.m.param(o, "max_input_voltage", Dim::VOLTAGE) else {
            continue;
        };
        for (i, pin) in occ.pins.iter().enumerate() {
            if !crate::dreview::checks::INPUTS.contains(&cx.m.pin_name(o, i).as_str()) {
                continue;
            }
            let Some(n) = pin.net else { continue };
            let Some(level) = cx.nl.nets[n].level.as_ref() else {
                continue;
            };
            if level.volts > max + 1e-9 {
                out.push(Hit {
                    code: "sch_regulator_input",
                    occ: o,
                    pins: vec![i],
                    also: Vec::new(),
                    message: format!(
                        "{} is on {} ({}); the regulator takes at most {}",
                        pin_text(cx, o, i),
                        cx.nl.nets[n].name,
                        volts_text(level.volts),
                        volts_text(max)
                    ),
                    details: json!({"level": volts_text(level.volts), "max": volts_text(max)}),
                });
            }
        }
    }
}

/// Whether signal net `n` is protected where it leaves the board: a part
/// of category tvs (or a diode) from it to a rail, or a series resistor,
/// ferrite or inductor that is its only way on to an active pin.
fn protected(cx: &Cx, n: usize) -> bool {
    let to_rail = |c: Category| {
        cx.m.across(n, c)
            .iter()
            .any(|(_, other)| cx.m.nets[*other].rail)
    };
    if to_rail(Category::Tvs) || diode_to_rail(cx.m, n) {
        return true;
    }
    // Series: no active (IC, regulator) pin on the net itself, and a
    // two-ended passive leads on.
    let active = on(cx, n).any(|(c, _)| {
        matches!(
            cx.m.comps[c].category,
            Some(Category::Ic | Category::Regulator)
        )
    });
    let series = [
        Category::Resistor,
        Category::Inductor,
        Category::FerriteBead,
    ]
    .iter()
    .any(|c| {
        cx.m.across(n, *c)
            .iter()
            .any(|(_, other)| !cx.m.nets[*other].rail)
    });
    !active && series
}

/// Whether connector occurrence `o` leaves the board as review's
/// `connector_esd` reads it: a USB connector (a pin named DP, DM, D, CC1,
/// CC2, CC or VBUS) or one tagged `external`. A pin header between boards
/// isn't judged unless it is tagged.
fn external(cx: &Cx, o: usize) -> bool {
    let occ = &cx.nl.occurrences[o];
    (0..occ.pins.len())
        .any(|i| crate::dreview::checks::USB_PINS.contains(&cx.m.pin_name(o, i).as_str()))
        || cx.m.comps[o].tags.iter().any(|t| t == "external")
}

/// Each external connector's signal net (not a rail) that isn't
/// `protected`. Net classes don't say which nets leave the board yet
/// (design 1362's "class by net class" waits for them), so the
/// connector's scope is review's.
fn connector_unprotected(cx: &Cx, out: &mut Vec<Hit>) {
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if !cx.subject(o) || cat(cx, o) != Some(Category::Connector) || !external(cx, o) {
            continue;
        }
        let mut nets: Vec<usize> = occ
            .pins
            .iter()
            .filter_map(|p| p.net)
            .filter(|n| !cx.m.nets[*n].rail)
            .collect();
        nets.sort();
        nets.dedup();
        for n in nets {
            if protected(cx, n) {
                continue;
            }
            let pins: Vec<usize> = (0..occ.pins.len())
                .filter(|i| occ.pins[*i].net == Some(n))
                .collect();
            let pin = &occ.pins[pins[0]];
            let label = pin
                .text
                .clone()
                .or_else(|| pin.name.clone())
                .unwrap_or_else(|| pin.number.clone());
            out.push(Hit {
                code: "sch_connector_unprotected",
                occ: o,
                pins: pins.clone(),
                also: Vec::new(),
                message: format!(
                    "{} leaves the board at {} with no ESD part or series element",
                    cx.nl.nets[n].name,
                    pin_text(cx, o, pins[0])
                ),
                details: json!({
                    "connector": cx.m.comps[o].refdes,
                    "pin": label,
                    "net": cx.nl.nets[n].name,
                }),
            });
        }
    }
}

/// Names of nets that want a test point besides rails: reset and debug.
const TEST_NETS: &[&str] = &[
    "RESET", "RST", "NRST", "RUN", "SWCLK", "SWDIO", "SWD", "SWO", "TCK", "TMS", "TDI", "TDO",
];

/// Whether net `n` wants a test point: a rail (not ground), or a reset
/// or debug net by name.
fn wants_test_point(cx: &Cx, n: usize) -> bool {
    let net = &cx.m.nets[n];
    if net.ground {
        return false;
    }
    if net.rail {
        return true;
    }
    let name = &cx.nl.nets[n].name;
    let up = name.to_ascii_uppercase();
    let stem = crate::standards::ActiveLow::read(name)
        .map_or_else(|| up.clone(), |(s, _)| s.to_ascii_uppercase());
    TEST_NETS
        .iter()
        .any(|t| stem == *t || up.ends_with(&format!("/{t}")) || up.starts_with(&format!("{t}_")))
}

/// A rail, reset or debug net with no test point on it (a test_point
/// part, or a footprint-only one such as a Tag-Connect's pads). One
/// finding a net, on its first subject occurrence by index.
fn testpoint_missing(cx: &Cx, out: &mut Vec<Hit>) {
    for n in 0..cx.nl.nets.len() {
        if !wants_test_point(cx, n) {
            continue;
        }
        let on: Vec<usize> = cx.m.on[n].iter().map(|(c, _)| *c).collect();
        let has = on.iter().any(|&c| {
            !cx.absent[c] && (cat(cx, c) == Some(Category::TestPoint) || cx.footprint_only[c])
        });
        if has {
            continue;
        }
        let Some(&first) = on.iter().filter(|&&c| cx.subject(c)).min() else {
            continue;
        };
        let pin = cx.nl.occurrences[first]
            .pins
            .iter()
            .position(|p| p.net == Some(n));
        out.push(Hit {
            code: "sch_testpoint_missing",
            occ: first,
            pins: pin.into_iter().collect(),
            also: Vec::new(),
            message: format!("{} has no test point", cx.nl.nets[n].name),
            details: json!({"net": cx.nl.nets[n].name}),
        });
    }
}

/// Names against the standards: each net with an active-low stem in
/// another form than `active_low`'s; each rail (not ground) whose name
/// doesn't match `naming.rail` whole; each subject whose designator's
/// letters aren't its category's prefix. A net's finding is on the first
/// subject occurrence on it.
fn name_convention(cx: &Cx, out: &mut Vec<Hit>) {
    let st = &cx.standards;
    let rail_re = regex_lite::Regex::new(&st.naming.rail).ok();
    for n in 0..cx.nl.nets.len() {
        let name = &cx.nl.nets[n].name;
        let Some(o) = cx.m.on[n]
            .iter()
            .map(|(c, _)| *c)
            .filter(|&c| cx.subject(c))
            .min()
        else {
            continue;
        };
        let pin: Vec<usize> = cx.nl.occurrences[o]
            .pins
            .iter()
            .position(|p| p.net == Some(n))
            .into_iter()
            .collect();
        if let Some((stem, form)) = crate::standards::ActiveLow::read(name)
            && form != st.active_low
        {
            let want = st.active_low.write(&stem);
            out.push(Hit {
                code: "sch_name_convention",
                occ: o,
                pins: pin.clone(),
                also: Vec::new(),
                message: format!(
                    "{name} is written active low another way; the standard writes {want}"
                ),
                details: json!({"kind": "active_low", "name": name, "want": want}),
            });
        }
        let net = &cx.m.nets[n];
        let ground = net.ground
            || st
                .ground
                .iter()
                .any(|g| crate::standards::matches_whole(g, name));
        if net.rail && !ground && rail_re.as_ref().is_some_and(|re| !re.is_match(name)) {
            out.push(Hit {
                code: "sch_name_convention",
                occ: o,
                pins: pin,
                also: Vec::new(),
                message: format!(
                    "rail {name} doesn't match the standard's {}",
                    st.naming.rail
                ),
                details: json!({"kind": "rail", "name": name, "want": st.naming.rail}),
            });
        }
    }
    for o in 0..cx.nl.occurrences.len() {
        if !cx.subject(o) {
            continue;
        }
        let Some(c) = cx.m.comps[o].category else {
            continue;
        };
        let Some(want) = st.naming.prefixes.get(&c) else {
            continue;
        };
        let refdes = &cx.m.comps[o].refdes;
        let letters: String = refdes
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect();
        if letters != *want {
            out.push(Hit {
                code: "sch_name_convention",
                occ: o,
                pins: Vec::new(),
                also: Vec::new(),
                message: format!("{refdes} is a {} whose designators are {want}…", c.as_str()),
                details: json!({"kind": "prefix", "name": refdes, "want": want}),
            });
        }
    }
}

/// Supply's codes carried while designing (no data, out of stock,
/// lifecycle, extended, a mismatch), and single source: a part with an
/// mpn and no alternates. Each on every subject occurrence of the library
/// component it is about, keyed as supply keys it (`lib/<alias>/libcomp/<id>`).
fn part_sourcing(cx: &Cx, out: &mut Vec<Hit>) {
    use std::collections::BTreeMap;
    let mut of: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (o, occ) in cx.nl.occurrences.iter().enumerate() {
        if cx.subject(o) {
            of.entry(occ.of.as_str()).or_default().push(o);
        }
    }
    let mut push = |lc: &str, kind: &str, message: String, extra: serde_json::Value| {
        for &o in of.get(lc).into_iter().flatten() {
            let mut details = json!({"libcomp": lc, "kind": kind});
            if let (Some(d), Some(e)) = (details.as_object_mut(), extra.as_object()) {
                d.extend(e.clone());
            }
            out.push(Hit {
                code: "sch_part_sourcing",
                occ: o,
                pins: Vec::new(),
                also: Vec::new(),
                message: message.clone(),
                details,
            });
        }
    };
    let ids: Vec<String> = of.keys().map(|k| (*k).to_owned()).collect();
    for id in &ids {
        let Some(lc) = crate::erc::placed_libcomp(cx.p, id).and_then(|l| l.item.as_ref().ok())
        else {
            continue;
        };
        if !lc.mpn.is_empty() && lc.alternates.is_empty() {
            push(
                id,
                "single_source",
                format!(
                    "{id} has one source ({} {}) and no alternates",
                    lc.manufacturer, lc.mpn
                ),
                json!({"mpn": lc.mpn}),
            );
        }
    }
    for f in &cx.supply {
        let (Some(code), Some(lc)) = (f["code"].as_str(), f["details"]["libcomp"].as_str()) else {
            continue;
        };
        // Supply judges each design apart: another design's finding (its
        // count, its shortfall) is not this netlist's.
        if f["details"]["design"].as_str() != Some(cx.nl.design.as_str()) {
            continue;
        }
        push(
            lc,
            code,
            f["message"].as_str().unwrap_or_default().to_owned(),
            json!({"supply_code": code}),
        );
    }
}

pub const RULES: [Rule; 12] = [
    Rule {
        code: "sch_input_floating",
        weight: 10,
        unit: "an input pin",
        what: "An input pin is on no net, or on a net that nothing drives: no output, no rail, no pull resistor, no connector pin.",
        why: "A floating CMOS input drifts between the thresholds, draws shoot-through current and can oscillate; the part behaves differently from board to board.",
        fix: "Tie the input to a rail, a pull resistor or the output that should drive it (connect), or mark it not connected if its datasheet allows.",
        evidence: "CMOS inputs left floating drift, draw shoot-through current and oscillate (TI SCBA004, 'Implications of slow or floating CMOS inputs'); every logic family's datasheet asks that unused inputs be tied.",
    },
    Rule {
        code: "sch_decoupling_missing",
        weight: 5,
        unit: "a part",
        what: "A part's supply pins have fewer bypass capacitors between their rail and ground than its decoupling parameter asks for (one per supply rail when it has none).",
        why: "Without local bypassing a digital part's switching current comes through the rail's inductance: its supply rings, its outputs jitter and it may reset.",
        fix: "Add a capacitor (100 nF unless the datasheet says otherwise) from each supply rail of the part to ground, placed beside its pins on the board.",
        evidence: "Every digital IC's datasheet asks for a bypass capacitor at each supply pin (the RP2040 datasheet §2.9 asks for 100 nF on each IOVDD).",
    },
    Rule {
        code: "sch_pull_missing",
        weight: 5,
        unit: "a net",
        what: "An open-drain or open-collector output, or a reset, enable or boot pin, is on a net with no pull resistor to a rail.",
        why: "An open-drain net with no pull-up never goes high; a reset, enable or boot pin with no pull sits at whatever it floats to at power-up.",
        fix: "Add a resistor (a few kilohms) from the net to the rail its level should rest at.",
        evidence: "I²C (NXP UM10204 §7.1) and every open-drain output's datasheet need an external pull-up; reset and boot-strap pins' datasheets name the pull they need at power-up.",
    },
    Rule {
        code: "sch_level_mismatch",
        weight: 8,
        unit: "an input pin",
        what: "An input's high threshold is above, or within ten percent under, the level of the output that drives its net.",
        why: "A driver whose high level doesn't clear the receiver's VIH by a margin reads as low or as noise: the link works on the bench and fails hot, cold or on another batch.",
        fix: "Add a level shifter, power both parts from the same rail, or choose a receiver whose VIH the driver clears.",
        evidence: "Logic families' VIH/VOH tables (TI SCYA051 'Logic Guide'): a 3.3 V CMOS VOH misses a 5 V CMOS VIH of 0.7·VDD (3.5 V).",
    },
    Rule {
        code: "sch_input_overvoltage",
        weight: 10,
        unit: "an input pin",
        what: "A pin's net sits more than 0.3 V above the pin's limit: its tolerant voltage, or its domain's supply when it has none.",
        why: "A pin driven past its supply forward-biases its protection diode: current flows into the part's rail, back-powering it, and in time destroys the pin.",
        fix: "Add a divider, a series resistor and clamp or a level shifter, or choose a part whose pin is tolerant of the level.",
        evidence: "Absolute maximum ratings put an I/O pin at VDD + 0.3 V unless the pin is marked tolerant (RP2040 datasheet §5.5.1; STM32 'FT' pins).",
    },
    Rule {
        code: "sch_cap_rating",
        weight: 5,
        unit: "a capacitor",
        what: "A capacitor's voltage rating is under 1.5 times the voltage across it, from its two nets' levels.",
        why: "Ceramic capacitors lose most of their capacitance near their rating (DC bias), and any capacitor run at its rating ages fast and fails short.",
        fix: "Choose a capacitor rated at least 1.5 times the voltage across it (set its voltage_rating, or its library component's).",
        evidence: "Manufacturers' DC bias curves (Murata, TDK) and derating guides (KEMET, AVX) put ceramic and tantalum capacitors at 50% of their rating or less.",
    },
    Rule {
        code: "sch_resistor_power",
        weight: 5,
        unit: "a resistor",
        what: "A resistor straight between two rails dissipates more than half its power rating.",
        why: "A resistor run near its rating runs hot, drifts and shortens its life; its neighbours on the board heat with it.",
        fix: "Choose a larger package or a resistor with a higher power_rating, or raise its resistance.",
        evidence: "Resistor manufacturers' derating curves (Vishay, Yageo) and IPC-9592 put resistors at 50% of rated power.",
    },
    Rule {
        code: "sch_regulator_input",
        weight: 10,
        unit: "a regulator",
        what: "A regulator's input pin is on a net whose level is above the regulator's max_input_voltage.",
        why: "A regulator past its input rating breaks down at power-up or the first transient, and takes its load with it.",
        fix: "Choose a regulator rated for the input's level, or feed it from a lower rail.",
        evidence: "Every regulator's datasheet gives an absolute maximum input voltage (e.g. AP2112 6.5 V); the design's rail level is known from its voltage.",
    },
    Rule {
        code: "sch_connector_unprotected",
        weight: 3,
        unit: "a connector pin",
        what: "An external connector's signal pin (a USB connector, or one tagged external) is on a net with no TVS or diode to a rail and no series resistor, ferrite or inductor before the parts behind it.",
        why: "A connector is where people and cables touch the board: an ESD strike there reaches the parts behind it unless something clamps it first.",
        fix: "Add a TVS or ESD protection diode from the net to ground beside the connector, or waive it for an internal connector.",
        evidence: "IEC 61000-4-2 contact discharge (±8 kV) at a product's external connectors; protection parts' application notes (Nexperia, TI SLVA680) place the clamp at the connector.",
    },
    Rule {
        code: "sch_testpoint_missing",
        weight: 1,
        unit: "a net",
        what: "A rail (not ground), or a reset or debug net (RESET, RUN, SWCLK, SWDIO, TCK and the like), has no test point on it: a test_point part or a footprint-only one.",
        why: "A net with no test point can't be probed in bring-up or on a bed of nails in production.",
        fix: "Add a test point (category test_point, prefix TP) on the net.",
        evidence: "Design-for-test guides ask for a probe point on every rail and programming net (IPC-2221 §9.2, flying-probe and ICT vendors' DFT rules). Off by default: not every design is tested on fixtures.",
    },
    Rule {
        code: "sch_name_convention",
        weight: 2,
        unit: "a name",
        what: "A net's, rail's or component's name doesn't follow the project's naming convention in standards.json.",
        why: "Names are how a reader, a layout and an agent find a net; a design that mixes conventions hides which nets are the same kind.",
        fix: "Rename it as the convention asks (net edit --name, rail edit --name, component edit --refdes), or change the convention.",
        evidence: "A drafting convention: the project's own standards.json names it (IEEE 315 and ASME Y14.44 ask for consistent reference designators and signal names).",
    },
    Rule {
        code: "sch_part_sourcing",
        weight: 2,
        unit: "a part",
        what: "A part's library component has one maker's part number and no alternates (single source), or the parts cache this machine keeps says it is out of stock, at end of life, extended or without data.",
        why: "A part that can't be bought stops the build when it is ordered, not when it is drawn.",
        fix: "Give the library component a buyable MPN, or choose an alternate (parts refresh, then libcomp edit).",
        evidence: "The parts cache's distributor data (stock and lifecycle); ERC's part_unsourced and the supply codes say the same for check.",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_reads_and_matches_largest_first() {
        let s = Spec::read("2x100nF+1x4.7uF").unwrap();
        assert_eq!(s.0.len(), 2);
        assert_eq!(s.0[0].0, 2);
        assert!((s.0[0].1 - 1e-7).abs() < 1e-12);
        assert!((s.0[1].1 - 4.7e-6).abs() < 1e-12);
        assert!(s.met(&[4.7e-6, 1e-7, 1e-7]));
        assert!(!s.met(&[1e-7, 1e-7, 1e-7]));
        // A larger capacitor can stand in for a smaller want.
        assert!(Spec::read("1x100nF").unwrap().met(&[1e-6]));
        assert_eq!(Spec::read("lots"), None);
        assert_eq!(Spec::read("0x100nF"), None);
        assert_eq!(Spec::read(""), None);
    }

    /// The review of #1929: supply's findings come one per design, and a
    /// netlist's occurrences carry only their own design's.
    #[test]
    fn sourcing_carries_only_its_own_designs_supply_findings() {
        let (_dir, p, design) = crate::netlist::tests::fixture("rp2040");
        let nl = crate::netlist::flatten(&p, &design).unwrap();
        let m = crate::dreview::model::Model::new(&p, &nl);
        let mut cx = super::super::Cx::new(&p, &nl, &m, None);
        let o = (0..nl.occurrences.len()).find(|&o| cx.subject(o)).unwrap();
        let lc = nl.occurrences[o].of.clone();
        let finding = |message: &str, design: &str| {
            json!({"code": "part_out_of_stock", "message": message,
                   "details": {"libcomp": lc, "design": design}})
        };
        cx.supply = vec![
            finding("mine", design.as_str()),
            finding("theirs", "another_design"),
        ];
        let mut out = Vec::new();
        part_sourcing(&cx, &mut out);
        let messages: Vec<&str> = out
            .iter()
            .filter(|h| h.details["supply_code"] == "part_out_of_stock")
            .map(|h| h.message.as_str())
            .collect();
        assert!(messages.contains(&"mine"), "{messages:?}");
        assert!(!messages.contains(&"theirs"), "{messages:?}");
    }
}
