//! The symbol lint: a library's symbols judged against the standards that
//! apply to them (`Project::standards_for`). Its findings judge a symbol,
//! never a sheet: each costs the symbol's own score (100 less its
//! findings' points) in `lib check`, and `check` reports them. Every rule
//! carries what it finds, why, how to fix it and its evidence; its weight
//! and severity are `lint.json`'s, as the sheet lint's are.

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::library::{Library, ObjKind};
use crate::project::{Project, SELF, ref_text};
use crate::standards::{Class, Standards};
use crate::symbol::{Pin, PinType, Point, Side, Symbol};
use ryu_session::rpc::{Answer, Raw as Text};
use ryusch::geom::Rect;
use ryusch::lint::{Prefs, Rule, Severity};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// The old sheet rule whose judgement `sym_shape` took (plan 2.D):
/// `lint.json` and `lint configure` read it as the new one.
pub const ALIAS: (&str, &str) = ("sch_resistor_style", "sym_shape");

pub const RULES: [Rule; 9] = [
    Rule {
        code: "sym_pin_off_grid",
        weight: 2,
        unit: "a pin",
        what: "A pin's connection point isn't on the standards' grid (50 mil by default) from the symbol's origin.",
        why: "Wires meet pins on the grid; a pin off it takes a jog or a dangling end wherever the part is placed, and the engine places a part by its first pin.",
        fix: "Move the pin onto the grid (the finding's symbol edit ops), or set the grid the library draws to (standards set '{\"grid_nm\": …}').",
        evidence: "KiCad's library convention (KLC S4.1) puts every pin on a 100 mil grid and KiCad's schematic grid is 50 mil; ryusch places parts on the 50 mil grid and its sheet lint judges pins off it relative to each other (sch_pin_off_grid). A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_pin_side",
        weight: 3,
        unit: "a pin",
        what: "A pin stands on a side its class's standards don't put its role on: a supply off the top, ground off the bottom, an input on the right, an output on the left (a regulator's supply runs left to right).",
        why: "Readers expect power from above, ground below and signals flowing left to right; a pin on the wrong side sends its wire across the body or against the flow.",
        fix: "Move the pin to the free place the finding's ops name, or change the class's sides (standards set).",
        evidence: "IEEE 315 and the hand-drawn references put supplies up, ground down, inputs left and outputs right; phase 1's lint already faults sideways power (sch_power_sideways) and signals drawn against the flow, which a pin on the wrong side causes. A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_pin_inward",
        weight: 10,
        unit: "a pin",
        what: "A pin points into its own body: its connection point lies on the body's side of where the pin meets the body, so the pin runs back across it.",
        why: "Wires meet a pin at its end. From an end inside the body every wire crosses the body, so no layout of a block using the symbol keeps the engine's rule that no wire crosses a part (`through`), and the block is laid out again on every read (#802).",
        fix: "Turn the pin to point away from its body (the finding's op sets its side); its connection point stays where it is.",
        evidence: "ryusch's hard rule that no wire crosses a body. ryueda 3.B's generated 500-part block drew its resistor with both pins pointing inward and broke that rule 1,000 times; turned the right way it broke it none (ryueda 21.A). A drawing error, not a convention.",
    },
    Rule {
        code: "sym_pin_group",
        weight: 2,
        unit: "a group",
        what: "A function's pins (I2C, SPI, USB, GPIO, by the standards' groups) stand on more than one side or with other pins between them, or a numbered group isn't in order down its side.",
        why: "A bus's pins together read as one interface and their wires run as a bundle; split, each wire goes its own way, and GPIO12 above GPIO3 hides the one being looked for.",
        fix: "Reorder the side's pins as the finding's ops do; bring a split group to one side first.",
        evidence: "Design 348: pins grouped by function, GPIOs in numeric order, as the references' MCUs and KiCad's library draw them. A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_pin_length",
        weight: 1,
        unit: "a pin",
        what: "A pin of a part whose class judges lengths (an IC, a regulator, an op-amp) isn't the standards' length (100 mil by default).",
        why: "Pins of one length line a sheet's wires up at one distance from every body; a long or short pin reads as a different kind of pin.",
        fix: "Set the pin's length keeping where it meets the body (the finding's ops), or the standards' pin_length_nm.",
        evidence: "KiCad's library convention (KLC S4.2) draws pins 100 mil long; every IC of the corpus (tests/support/draw.rs) is drawn so. A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_shape",
        weight: 1,
        unit: "a symbol",
        what: "A resistor is drawn to the other standard than its library's: the IEC box under ANSI standards, or the US zigzag under IEC ones.",
        why: "Two styles of one symbol on a sheet make the reader wonder whether they are different parts.",
        fix: "Redraw the body to the standard (the finding's ops), or set the standards' shapes (standards set '{\"shapes\": \"iec\"}').",
        evidence: "IEEE 315 draws the zigzag, IEC 60617 the box; an organisation keeps to one, ANSI by default (the owner's answer, design 348). Until plan 2.D the sheet lint judged it (sch_resistor_style, which reads as this rule); in round 2's blind review (plan 1.D, three judges a pair) no rubric criterion covered it alone.",
    },
    Rule {
        code: "sym_body_margin",
        weight: 2,
        unit: "a pin",
        what: "A pin's name, as drawn, comes nearer its body's far edge, or another pin's name, than the standards' margin (25 mil by default).",
        why: "A name outside its body reads as a label of the net, and names that touch can't be read: the cause of the sheet lint's sch_pin_name_outside, judged once in the library rather than on every sheet.",
        fix: "Widen the body (the finding's ops move its far edge and the pins on that edge), or shorten the name.",
        evidence: "Every committed reference's symbols hold their pin names inside the body with room to spare; the corpus's symbols are sized so their names fit (tests/support/draw.rs). A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_units",
        weight: 2,
        unit: "a unit",
        what: "A unit of a symbol has more pins than its class draws in one (64 for an IC by default).",
        why: "A body with that many pins fills a sheet on its own and pulls every satellite far from its pin; drawn in units (power, ports, functions), each sits beside the circuit it serves.",
        fix: "Split the symbol into units in its library (symbol edit --units N, then each pin's unit): no op does it for you.",
        evidence: "The references draw large MCUs in units, power apart from I/O; design 143 asks for units past a pin count. A drafting convention; no round has judged it yet.",
    },
    Rule {
        code: "sym_active_low",
        weight: 2,
        unit: "a pin",
        what: "An active-low pin's name is written another way than the standards' active_low says: PB#, nPB or PB_N where the standard is the overline ~{PB}, or the reverse.",
        why: "One library writing active low three ways makes readers guess whether RESET#, nRESET and ~{RESET} mean the same; drawn with a bar, the datasheet's own notation reads at a glance.",
        fix: "Rename the pin as the finding's op does, or set the standards' active_low (standards set '{\"active_low\": \"suffix_n\"}').",
        evidence: "#1471: an LTC2955's PB, KILL, INT and EN are drawn with a bar in its datasheet, and KiCad writes them ~{PB}; the e2e library had to invent PB#. IEEE 91 marks active low with a bar or a polarity indicator. A drafting convention; no round has judged it yet.",
    },
];

/// A rule of the symbol lint, by code.
pub fn rule(code: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.code == code)
}

/// A rule's weight, and the preference that set it if one did.
pub fn weight(prefs: &Prefs, code: &str) -> (i64, Option<String>) {
    match prefs.weights.get(code) {
        Some(w) => (*w, Some(format!("weights.{code} = {w}"))),
        None => (rule(code).map_or(0, |r| r.weight), None),
    }
}

/// What a symbol is judged with.
pub struct Context<'a> {
    pub standards: &'a Standards,
    pub prefs: &'a Prefs,
    /// Where the standards come from: an alias, or `built_in`.
    pub from: &'a str,
}

/// One finding of a symbol.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub code: &'static str,
    /// The pins concerned, by number (none for the whole symbol or a
    /// unit).
    pub pins: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
    /// Its rule's weight.
    pub points: i64,
    pub severity: Severity,
    /// The preferences that drove it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prefs: Vec<String>,
    /// Batches of `symbol edit` ops that remove it, each tried first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<Vec<Value>>,
}

/// A finding before weights and severities.
struct Raw {
    code: &'static str,
    pins: Vec<String>,
    message: String,
    details: Value,
    fixes: Vec<Vec<Value>>,
    prefs: Vec<String>,
}

fn raw(code: &'static str, pins: Vec<String>, message: String, details: Value) -> Raw {
    Raw {
        code,
        pins,
        message,
        details,
        fixes: Vec::new(),
        prefs: Vec::new(),
    }
}

/// A symbol's score: 100 less its findings' points, at least 0.
pub fn score(found: &[Finding]) -> i64 {
    (100 - found.iter().map(|f| f.points).sum::<i64>()).max(0)
}

/// Which way a pin points from its body to its end.
fn dir(side: Side) -> Point {
    match side {
        Side::Left => [-1, 0],
        Side::Right => [1, 0],
        Side::Up => [0, 1],
        Side::Down => [0, -1],
    }
}

/// Where a pin meets its body: its connection point less its length.
pub fn base(p: &Pin) -> Point {
    let d = dir(p.side);
    [p.at[0] - d[0] * p.length_nm, p.at[1] - d[1] * p.length_nm]
}

/// The nearest multiple of `g` to `v`, halves away from zero.
fn snap(v: i64, g: i64) -> i64 {
    let h = g / 2;
    if v >= 0 {
        (v + h) / g * g
    } else {
        -((-v + h) / g * g)
    }
}

fn mm(v: i64) -> String {
    ryusch::geom::mm(v)
}

/// The unit common pins are drawn on: the first power pin's, else 1 (as
/// `schem::build` draws them).
pub fn home(s: &Symbol) -> u32 {
    s.pins
        .values()
        .find(|x| matches!(x.ty, PinType::PowerIn | PinType::PowerOut))
        .and_then(|x| x.unit)
        .unwrap_or(1)
}

/// The units that hold a pin (never more than the pins: a file may claim
/// billions of units).
pub fn units(s: &Symbol) -> BTreeSet<u32> {
    let h = home(s);
    s.pins.values().map(|p| p.unit.unwrap_or(h)).collect()
}

/// A unit's pins: its own and the common ones on its home unit.
pub fn unit_pins(s: &Symbol, unit: u32) -> Vec<(&String, &Pin)> {
    let h = home(s);
    s.pins
        .iter()
        .filter(|(_, p)| p.unit == Some(unit) || (p.unit.is_none() && unit == h))
        .collect()
}

/// The pins a per-pin rule judges: every pin, or (a fix's trial) only
/// those of the finding it tries to remove, which no other pin decides.
fn scoped<'a>(
    s: &'a Symbol,
    only: Option<&'a [String]>,
) -> Box<dyn Iterator<Item = (&'a String, &'a Pin)> + 'a> {
    match only {
        None => Box::new(s.pins.iter()),
        Some(ns) => Box::new(ns.iter().filter_map(|n| s.pins.get_key_value(n))),
    }
}

fn off_grid(s: &Symbol, only: Option<&[String]>, cx: &Context, out: &mut Vec<Raw>) {
    let g = cx.standards.grid_nm;
    for (n, p) in scoped(s, only) {
        if p.at[0] % g == 0 && p.at[1] % g == 0 {
            continue;
        }
        let to = [snap(p.at[0], g), snap(p.at[1], g)];
        let mut r = raw(
            "sym_pin_off_grid",
            vec![n.clone()],
            format!(
                "pin {n} is at ({}, {}) mm, off the {} mm grid",
                mm(p.at[0]),
                mm(p.at[1]),
                mm(g)
            ),
            json!({"at": p.at, "grid_nm": g}),
        );
        r.fixes
            .push(vec![json!({"op": "move", "pin": n, "at": to})]);
        out.push(r);
    }
}

fn length(
    s: &Symbol,
    only: Option<&[String]>,
    class: Option<Class>,
    cx: &Context,
    out: &mut Vec<Raw>,
) {
    let Some(class) = class else { return };
    if !cx.standards.rule(class).pin_length {
        return;
    }
    let want = cx.standards.pin_length_nm;
    for (n, p) in scoped(s, only) {
        if p.length_nm == want || reaching_supply(s, class, p, want) {
            continue;
        }
        let (b, d) = (base(p), dir(p.side));
        let at = [b[0] + d[0] * want, b[1] + d[1] * want];
        let mut r = raw(
            "sym_pin_length",
            vec![n.clone()],
            format!(
                "pin {n} is {} mm long; a {}'s pins are {} mm",
                mm(p.length_nm),
                class.as_str(),
                mm(want)
            ),
            json!({"length_nm": p.length_nm, "standard_nm": want}),
        );
        r.fixes.push(vec![
            json!({"op": "set", "pin": n, "length": want}),
            json!({"op": "move", "pin": n, "at": at}),
        ]);
        out.push(r);
    }
}

/// `sym_active_low` (plan 18.A): names in an active-low form other than
/// the standards'.
fn active_low(s: &Symbol, only: Option<&[String]>, cx: &Context, out: &mut Vec<Raw>) {
    let want = cx.standards.active_low;
    for (n, p) in scoped(s, only) {
        let Some((stem, form)) = crate::standards::ActiveLow::read(&p.name) else {
            continue;
        };
        if form == want {
            continue;
        }
        let new = want.write(&stem);
        let mut r = raw(
            "sym_active_low",
            vec![n.clone()],
            format!(
                "pin {n} is named {:?}; these standards write active low as {new:?}",
                p.name
            ),
            json!({"name": p.name, "want": new}),
        );
        r.fixes
            .push(vec![json!({"op": "set", "pin": n, "name": new})]);
        out.push(r);
    }
}

/// An op-amp's supply that runs from the triangle's slanted edge to the
/// standard length past its body's box (plan 3.A, #758): the supplies end
/// in one row outside the box, as KiCad's op-amps' do, so it is longer
/// than the standard where the edge is lower.
fn reaching_supply(s: &Symbol, class: Class, p: &Pin, want: i64) -> bool {
    if class != Class::Opamp
        || !matches!(p.ty, PinType::PowerIn | PinType::PowerOut)
        || p.length_nm < want
    {
        return false;
    }
    let b = body(s, p.unit.unwrap_or_else(|| home(s)));
    match p.side {
        Side::Up => p.at[1] == b.max[1] + want,
        Side::Down => p.at[1] == b.min[1] - want,
        _ => false,
    }
}

fn unit_size(s: &Symbol, class: Option<Class>, cx: &Context, out: &mut Vec<Raw>) {
    let Some(class) = class else { return };
    let Some(max) = cx.standards.rule(class).max_pins_per_unit else {
        return;
    };
    for unit in units(s) {
        let n = unit_pins(s, unit).len();
        if n > max as usize {
            out.push(raw(
                "sym_units",
                Vec::new(),
                format!(
                    "unit {unit} has {n} pins; a {} draws at most {max} in one unit",
                    class.as_str()
                ),
                json!({"unit": unit, "pins": n, "max": max}),
            ));
        }
    }
}

/// A unit's body as ryusch draws it: its graphics' boxes and its pins'
/// bases.
fn body(s: &Symbol, unit: u32) -> Rect {
    ryusch::shape::local(&crate::schem::unit_part(s, unit, String::new(), "U")).0
}

/// Down to a multiple of `p`, and up to one.
fn floor(v: i64, p: i64) -> i64 {
    v.div_euclid(p) * p
}
fn ceil(v: i64, p: i64) -> i64 {
    (v + p - 1).div_euclid(p) * p
}

/// The next free place on `side` of `unit`'s body for a pin `len` long:
/// a row (two grid steps) below the lowest pin there on the left and
/// right, a column (four) past the rightmost along the top and bottom, or
/// the body's first row or column when the side has none; `None` past the
/// body's end.
fn slot(s: &Symbol, unit: u32, side: Side, len: i64, g: i64) -> Option<Point> {
    let b = body(s, unit);
    let p = 2 * g;
    let on: Vec<Point> = unit_pins(s, unit)
        .iter()
        .filter(|(_, x)| x.side == side)
        .map(|(_, x)| x.at)
        .collect();
    match side {
        Side::Left | Side::Right => {
            let x = if side == Side::Left {
                b.min[0] - len
            } else {
                b.max[0] + len
            };
            let y = on
                .iter()
                .map(|a| a[1])
                .min()
                .map_or_else(|| floor(b.max[1], p) - p, |y| y - p);
            (y > b.min[1]).then_some([x, y])
        }
        Side::Up | Side::Down => {
            let y = if side == Side::Up {
                b.max[1] + len
            } else {
                b.min[1] - len
            };
            let x = on
                .iter()
                .map(|a| a[0])
                .max()
                .map_or_else(|| ceil(b.min[0], p) + p, |x| x + 2 * p);
            (x < b.max[0]).then_some([x, y])
        }
    }
}

fn side_word(s: Side) -> &'static str {
    match s {
        Side::Left => "left",
        Side::Right => "right",
        Side::Up => "top",
        Side::Down => "bottom",
    }
}

/// The side opposite `s`.
fn opposite(s: Side) -> Side {
    match s {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
        Side::Up => Side::Down,
        Side::Down => Side::Up,
    }
}

/// `sym_pin_inward` (ryueda 21.A, #802): a pin that points into its own
/// body, its end on the body's side of its base. The body is the box the
/// engine draws round it (`body`: its graphics and its pins' bases), and a
/// pin points in when it runs toward that box's centre. A pin whose base
/// is the centre (a one-pin symbol) points nowhere and is passed.
fn inward(s: &Symbol, only: Option<&[String]>, out: &mut Vec<Raw>) {
    let mut seen: BTreeSet<&String> = BTreeSet::new();
    for unit in units(s) {
        let c = body(s, unit).center();
        for (n, p) in unit_pins(s, unit) {
            if only.is_some_and(|o| !o.contains(n)) || !seen.insert(n) {
                continue;
            }
            let (b, d) = (base(p), dir(p.side));
            let toward = i128::from(d[0]) * i128::from(c[0] - b[0])
                + i128::from(d[1]) * i128::from(c[1] - b[1]);
            if toward <= 0 {
                continue;
            }
            let back = opposite(p.side);
            let mut r = raw(
                "sym_pin_inward",
                vec![n.clone()],
                format!(
                    "pin {n} points into its body: its end at ({}, {}) mm lies on the body's side; it should point {}",
                    mm(p.at[0]),
                    mm(p.at[1]),
                    side_word(back)
                ),
                json!({"at": p.at, "side": p.side, "wanted": back}),
            );
            r.fixes
                .push(vec![json!({"op": "set", "pin": n, "side": back})]);
            out.push(r);
        }
    }
}

fn sides(
    s: &Symbol,
    only: Option<&[String]>,
    class: Option<Class>,
    cx: &Context,
    out: &mut Vec<Raw>,
) {
    let Some(class) = class else { return };
    let rule = cx.standards.rule(class);
    for (n, p) in scoped(s, only) {
        let Some(role) = cx.standards.role(&p.name, p.ty) else {
            continue;
        };
        let Some(&want) = rule.sides.get(&role) else {
            continue;
        };
        if p.side == want {
            continue;
        }
        let mut r = raw(
            "sym_pin_side",
            vec![n.clone()],
            format!(
                "pin {n} ({}) is a {} pin on the {} side; a {} puts it on the {}",
                p.name,
                role.as_str(),
                side_word(p.side),
                class.as_str(),
                side_word(want)
            ),
            json!({"role": role, "side": p.side, "wanted": want}),
        );
        let unit = p.unit.unwrap_or_else(|| home(s));
        if let Some(at) = slot(s, unit, want, p.length_nm, cx.standards.grid_nm) {
            r.fixes.push(vec![
                json!({"op": "move", "pin": n, "at": at}),
                json!({"op": "set", "pin": n, "side": want}),
            ]);
        }
        out.push(r);
    }
}

/// How far along its side a pin stands, in reading order: down the left
/// and right, across the top and bottom.
fn along(p: &Pin) -> i64 {
    match p.side {
        Side::Left | Side::Right => -p.at[1],
        Side::Up | Side::Down => p.at[0],
    }
}

/// A group's pin: its number, the pin, and its number within a `#` group.
type GroupPin<'a> = (&'a String, &'a Pin, Option<u64>);

fn groups(s: &Symbol, class: Option<Class>, cx: &Context, out: &mut Vec<Raw>) {
    groups_in(s, class, cx, None, out)
}

/// [`groups`] on the units `only` names (`None`: every unit).
fn groups_in(
    s: &Symbol,
    class: Option<Class>,
    cx: &Context,
    only: Option<&BTreeSet<u32>>,
    out: &mut Vec<Raw>,
) {
    let Some(class) = class else { return };
    let st = cx.standards;
    let rule = st.rule(class);
    if !rule.groups {
        return;
    }
    for unit in units(s) {
        if only.is_some_and(|o| !o.contains(&unit)) {
            continue;
        }
        let pins = unit_pins(s, unit);
        // Each group's pins whose role has no side of its own.
        let mut by_group: std::collections::BTreeMap<&str, Vec<GroupPin>> = Default::default();
        for (n, p) in &pins {
            if st
                .role(&p.name, p.ty)
                .is_some_and(|r| rule.sides.contains_key(&r))
            {
                continue;
            }
            if let Some((g, num)) = st.group_of(&p.name) {
                by_group.entry(g).or_default().push((n, p, num));
            }
        }
        for (g, members) in by_group {
            if members.len() < 2 {
                continue;
            }
            let numbers: Vec<String> = members.iter().map(|m| m.0.clone()).collect();
            let number_of = |n: &String| members.iter().find(|m| m.0 == n).and_then(|m| m.2);
            let is_member = |n: &String| members.iter().any(|m| m.0 == n);
            let side0 = members[0].1.side;
            if members.iter().any(|m| m.1.side != side0) {
                out.push(raw(
                    "sym_pin_group",
                    numbers.clone(),
                    format!(
                        "{g}'s pins {} stand on more than one side",
                        numbers.join(", ")
                    ),
                    json!({"group": g, "split": true}),
                ));
                continue;
            }
            let mut on_side: Vec<(&String, &Pin)> = pins
                .iter()
                .filter(|(_, p)| p.side == side0)
                .copied()
                .collect();
            on_side.sort_by_key(|(n, p)| (along(p), (*n).clone()));
            let idx: Vec<usize> = on_side
                .iter()
                .enumerate()
                .filter(|(_, (n, _))| is_member(n))
                .map(|(i, _)| i)
                .collect();
            let (first, last) = (idx[0], idx[idx.len() - 1]);
            let contiguous = last - first + 1 == idx.len();
            let in_order: Vec<Option<u64>> = idx.iter().map(|&i| number_of(on_side[i].0)).collect();
            let ordered = in_order.windows(2).all(|w| w[0] <= w[1]);
            if contiguous && ordered {
                continue;
            }
            // The fix: the run from the group's first pin to its last, the
            // group first (in number order), then the others as they stand,
            // each pin keeping its distance from the body.
            let run = &on_side[first..=last];
            let slots: Vec<Point> = run.iter().map(|(_, p)| p.at).collect();
            let mut order: Vec<(&String, &Pin)> =
                run.iter().filter(|(n, _)| is_member(n)).copied().collect();
            order.sort_by_key(|(n, _)| number_of(n));
            order.extend(run.iter().filter(|(n, _)| !is_member(n)).copied());
            let ops: Vec<Value> = order
                .iter()
                .zip(&slots)
                .filter_map(|((n, p), slot)| {
                    let at = match side0 {
                        Side::Left | Side::Right => [p.at[0], slot[1]],
                        Side::Up | Side::Down => [slot[0], p.at[1]],
                    };
                    (at != p.at).then(|| json!({"op": "move", "pin": n, "at": at}))
                })
                .collect();
            let mut r = raw(
                "sym_pin_group",
                numbers.clone(),
                if contiguous {
                    format!(
                        "{g}'s pins aren't in number order along the {} side",
                        side_word(side0)
                    )
                } else {
                    format!(
                        "{g}'s pins have other pins between them on the {} side",
                        side_word(side0)
                    )
                },
                json!({"group": g, "contiguous": contiguous, "ordered": ordered}),
            );
            if !ops.is_empty() {
                r.fixes.push(ops);
            }
            out.push(r);
        }
    }
}

/// Where standards come from, in a message.
fn from_words(from: &str) -> String {
    if from == "built_in" {
        "the built-in standards".to_owned()
    } else {
        format!("{from}'s standards.json")
    }
}

fn shape(s: &Symbol, class: Option<Class>, cx: &Context, out: &mut Vec<Raw>) {
    use crate::standards::Shapes;
    use ryusch::lint::ResistorStyle;
    if class != Some(Class::Resistor) || s.pins.len() != 2 {
        return;
    }
    let part = crate::schem::unit_part(s, 1, String::new(), "R");
    let Some(drawn) = ryusch::lint::resistor_style(&part) else {
        return;
    };
    let drawn = match drawn {
        ResistorStyle::Us => Shapes::Ansi,
        ResistorStyle::Iec => Shapes::Iec,
    };
    let want = cx.standards.shapes;
    if drawn == want {
        return;
    }
    let word = |sh: Shapes| match sh {
        Shapes::Ansi => "the US zigzag (ANSI)",
        Shapes::Iec => "the IEC box",
    };
    let mut r = raw(
        "sym_shape",
        Vec::new(),
        format!(
            "the resistor is drawn as {}; {} draw {}",
            word(drawn),
            from_words(cx.from),
            word(want)
        ),
        json!({"drawn": drawn.as_str(), "standard": want.as_str(), "from": cx.from}),
    );
    if cx.from == "built_in" && cx.prefs.prefer.resistor == ResistorStyle::Iec {
        // The built-in standards draw the box because lint.json asks.
        r.message.push_str(" (prefer.resistor = iec)");
        r.prefs.push("prefer.resistor = iec".to_owned());
    }
    let pins: Vec<&Pin> = s.pins.values().collect();
    if let Some(body) = crate::template::resistor_body(want, base(pins[0]), base(pins[1])) {
        let mut ops: Vec<Value> = s
            .graphics
            .keys()
            .map(|id| json!({"op": "remove", "graphic": id}))
            .collect();
        ops.push(crate::template::add_op(&body));
        r.fixes.push(ops);
    }
    out.push(r);
}

fn far_grown(r: Rect, side: ryusch::geom::Side, m: i64) -> Rect {
    use ryusch::geom::Side as S;
    let mut r = r;
    match side {
        S::Left => r.max[0] += m,
        S::Right => r.min[0] -= m,
        S::Up => r.min[1] -= m,
        S::Down => r.max[1] += m,
    }
    r
}

fn margins(s: &Symbol, cx: &Context, out: &mut Vec<Raw>) {
    margins_in(s, cx, None, out)
}

/// [`margins`] on the units `only` names (`None`: every unit).
fn margins_in(s: &Symbol, cx: &Context, only: Option<&BTreeSet<u32>>, out: &mut Vec<Raw>) {
    let st = cx.standards;
    let m = st.body_margin_nm;
    let p = 2 * st.grid_nm;
    for unit in units(s) {
        if only.is_some_and(|o| !o.contains(&unit)) {
            continue;
        }
        let part = crate::schem::unit_part(s, unit, String::new(), "U");
        if !ryusch::paint::draws_names(&part) {
            continue;
        }
        let sh = ryusch::shape::Shape::of(&part, ryusch::geom::Place::new([0, 0], 0, false));
        let boxes: Vec<(usize, Rect)> = part
            .pins
            .iter()
            .enumerate()
            .filter(|(_, pin)| !pin.name.is_empty())
            .map(|(k, pin)| {
                let b = ryusch::paint::name_box_sized(&pin.name, &sh.pins[k], st.pin_name_size_nm);
                (k, far_grown(b, sh.pins[k].side, m))
            })
            .collect();
        for (i, (k, b)) in boxes.iter().enumerate() {
            let past = !sh.body.contains(b);
            let into = boxes[i + 1..].iter().find(|(_, o)| o.overlaps(b));
            if !past && into.is_none() {
                continue;
            }
            let pin = &part.pins[*k];
            let mut r = raw(
                "sym_body_margin",
                vec![pin.number.clone()],
                format!(
                    "pin {}'s name {} {} {} mm",
                    pin.number,
                    pin.name,
                    if past {
                        "comes nearer its body's edge than"
                    } else {
                        "comes nearer another pin's name than"
                    },
                    mm(m)
                ),
                json!({"past_edge": past, "margin_nm": m}),
            );
            // Widen the far edge by what it lacks, in two-grid steps, and
            // move the pins on that edge with it: only for a left or right
            // pin of a unit whose body is one rectangle.
            let over = match sh.pins[*k].side {
                ryusch::geom::Side::Left => {
                    let o = into.map_or(0, |(_, o)| b.max[0] - o.min[0]);
                    Some((b.max[0] - sh.body.max[0]).max(o))
                }
                ryusch::geom::Side::Right => {
                    let o = into.map_or(0, |(_, o)| o.max[0] - b.min[0]);
                    Some((sh.body.min[0] - b.min[0]).max(o))
                }
                _ => None,
            };
            let rects: Vec<(&crate::id::Id, &crate::symbol::Graphic)> = s
                .graphics
                .iter()
                .filter(|(_, g)| g.unit().is_none_or(|u| u == unit))
                .filter(|(_, g)| matches!(g, crate::symbol::Graphic::Rect { .. }))
                .collect();
            if let (Some(over), [(id, crate::symbol::Graphic::Rect { start, end, .. })]) =
                (over, rects.as_slice())
                && over > 0
            {
                let d = ceil(over, p);
                let r0 = Rect::new(*start, *end);
                let (far, moved, by) = if sh.pins[*k].side == ryusch::geom::Side::Left {
                    ([r0.min[0], r0.max[0] + d], Side::Right, d)
                } else {
                    ([r0.min[0] - d, r0.max[0]], Side::Left, -d)
                };
                let mut ops = vec![json!({
                    "op": "set", "graphic": id,
                    "start": [far[0], r0.max[1]], "end": [far[1], r0.min[1]],
                })];
                for (n, q) in unit_pins(s, unit) {
                    if q.side == moved {
                        ops.push(json!({"op": "move", "pin": n, "by": [by, 0]}));
                    }
                }
                r.fixes.push(ops);
            }
            out.push(r);
        }
    }
}

/// Every rule's raw findings, in the catalogue's order.
fn found(s: &Symbol, class: Option<Class>, cx: &Context) -> Vec<Raw> {
    let mut out = Vec::new();
    off_grid(s, None, cx, &mut out);
    sides(s, None, class, cx, &mut out);
    inward(s, None, &mut out);
    groups(s, class, cx, &mut out);
    shape(s, class, cx, &mut out);
    margins(s, cx, &mut out);
    active_low(s, None, cx, &mut out);
    length(s, None, class, cx, &mut out);
    unit_size(s, class, cx, &mut out);
    out
}

/// What the rule behind `code` finds on `s`: on `pins` alone where the
/// rule judges each pin by itself (a fix's trial needs no more).
fn found_by(
    s: &Symbol,
    class: Option<Class>,
    cx: &Context,
    code: &str,
    pins: &[String],
) -> Vec<Raw> {
    let mut out = Vec::new();
    match code {
        "sym_pin_off_grid" => off_grid(s, Some(pins), cx, &mut out),
        "sym_pin_side" => sides(s, Some(pins), class, cx, &mut out),
        "sym_pin_inward" => inward(s, Some(pins), &mut out),
        "sym_pin_length" => length(s, Some(pins), class, cx, &mut out),
        "sym_pin_group" => groups(s, class, cx, &mut out),
        "sym_shape" => shape(s, class, cx, &mut out),
        "sym_body_margin" => margins(s, cx, &mut out),
        "sym_units" => unit_size(s, class, cx, &mut out),
        "sym_active_low" => active_low(s, Some(pins), cx, &mut out),
        _ => out = found(s, class, cx),
    }
    out
}

/// A symbol's own errors, as a fix's trial compares them.
type ErrorKey = (Code, Option<Value>);

fn error_keys(s: &Symbol) -> Vec<ErrorKey> {
    s.check()
        .iter()
        .filter(|f| f.is_error())
        .map(|f| (f.error.code, f.error.details.get("pointer").cloned()))
        .collect()
}

/// Whether `ops` remove the finding `code` on `pins` from `s`, add no
/// `library_*` error (round 2's ask) and add no finding of any rule
/// (#712's review): a fix is offered only so. `before` is `s`'s own
/// errors (`error_keys`) and `before_found` its findings, each worked out
/// once a symbol.
#[allow(clippy::too_many_arguments)]
fn fixes_it(
    s: &Symbol,
    before: &[ErrorKey],
    before_found: &[(&'static str, Vec<String>)],
    class: Option<Class>,
    cx: &Context,
    code: &str,
    pins: &[String],
    ops: &[Value],
) -> bool {
    if ops.is_empty() {
        return false;
    }
    let mut t = s.clone();
    if crate::edit::apply(&mut t, ops, crate::units::Unit::Mm).is_err() {
        return false;
    }
    if error_keys(&t).iter().any(|k| !before.contains(k)) {
        return false;
    }
    if found_by(&t, class, cx, code, pins)
        .iter()
        .any(|r| r.code == code && r.pins == pins)
    {
        return false;
    }
    // Nothing it adds under any rule its edit can touch (#712's review):
    // every such finding after it was there before, the rules turned off
    // aside. The whole lint on every trial took a 1,924-pin Virtex-7 from
    // 2.8 s to 380 s, so the check is scoped to what `ops` change.
    touched(&t, class, cx, ops)
        .iter()
        .filter(|r| cx.prefs.severity(r.code).0 != Severity::Off)
        .all(|r| {
            before_found
                .iter()
                .any(|(c, p)| *c == r.code && *p == r.pins)
        })
}

/// What every rule an edit `ops` can change finds on `s` (the symbol after
/// it): the per-pin rules on the pins it names, groups and margins on
/// those pins' units (every unit when it reshapes a graphic shared by
/// all), the shape when it touches a graphic.
fn touched(s: &Symbol, class: Option<Class>, cx: &Context, ops: &[Value]) -> Vec<Raw> {
    let h = home(s);
    let pins: Vec<String> = ops
        .iter()
        .filter_map(|o| o["pin"].as_str().map(str::to_owned))
        .collect();
    let mut units: Option<BTreeSet<u32>> = Some(
        pins.iter()
            .filter_map(|n| s.pins.get(n))
            .map(|p| p.unit.unwrap_or(h))
            .collect(),
    );
    let mut graphic = false;
    for id in ops.iter().filter_map(|o| o["graphic"].as_str()) {
        graphic = true;
        let unit = s
            .graphics
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .and_then(|(_, g)| g.unit());
        match (unit, units.as_mut()) {
            (Some(u), Some(set)) => {
                set.insert(u);
            }
            (None, _) => units = None,
            _ => {}
        }
    }
    let mut out = Vec::new();
    off_grid(s, Some(&pins), cx, &mut out);
    sides(s, Some(&pins), class, cx, &mut out);
    length(s, Some(&pins), class, cx, &mut out);
    groups_in(s, class, cx, units.as_ref(), &mut out);
    margins_in(s, cx, units.as_ref(), &mut out);
    if graphic {
        shape(s, class, cx, &mut out);
    }
    out
}

/// `s`'s findings as `cx` judges a symbol of `class` (`None`: only the
/// rules every symbol answers to), weighted, severities applied (`off`
/// drops a rule), sorted by code then pins.
pub fn lint(s: &Symbol, class: Option<Class>, cx: &Context) -> Vec<Finding> {
    use rayon::prelude::*;
    let raw = found(s, class, cx);
    let before = if raw.iter().any(|r| !r.fixes.is_empty()) {
        error_keys(s)
    } else {
        Vec::new()
    };
    let keys: Vec<(&'static str, Vec<String>)> =
        raw.iter().map(|r| (r.code, r.pins.clone())).collect();
    // Every fix tried on its own copy, in parallel; kept in order.
    let kept: Vec<Vec<bool>> = raw
        .par_iter()
        .map(|r| {
            if cx.prefs.severity(r.code).0 == Severity::Off {
                return Vec::new();
            }
            r.fixes
                .iter()
                .map(|ops| fixes_it(s, &before, &keys, class, cx, r.code, &r.pins, ops))
                .collect()
        })
        .collect();
    let mut out = Vec::new();
    for (r, kept) in raw.into_iter().zip(kept) {
        let Raw {
            code,
            pins,
            message,
            details,
            fixes,
            prefs: rp,
        } = r;
        let (severity, sp) = cx.prefs.severity(code);
        if severity == Severity::Off {
            continue;
        }
        let (points, wp) = weight(cx.prefs, code);
        let mut message = message;
        if let Some(w) = &wp {
            message.push_str(&format!(" ({w})"));
        }
        let mut prefs = rp;
        prefs.extend(sp);
        prefs.extend(wp);
        let fixes = fixes
            .into_iter()
            .zip(kept)
            .filter_map(|(ops, k)| k.then_some(ops))
            .collect();
        out.push(Finding {
            code,
            pins,
            message,
            details,
            points,
            severity,
            prefs,
            fixes,
        });
    }
    out.sort_by(|a, b| (a.code, &a.pins).cmp(&(b.code, &b.pins)));
    out
}

/// A symbol's class: its own, else (`true`: inferred) what the prefix of
/// the first library component (by ID) of its library that places it
/// says.
pub fn class_of(lib: &Library, id: &crate::id::Id, s: &Symbol) -> (Option<Class>, bool) {
    if let Some(c) = s.class {
        return (Some(c), false);
    }
    let inferred = lib
        .components
        .values()
        .filter_map(|c| c.item.as_ref().ok())
        .find(|c| {
            c.symbol.id == *id && c.symbol.library.as_ref().is_none_or(|l| l.as_str() == SELF)
        })
        .and_then(|c| Class::infer(&c.prefix));
    (inferred, inferred.is_some())
}

/// A finding as an answer gives it: its fixes as `symbol edit`'s params,
/// run in the symbol's own project (`project`, for another library's).
fn shown(f: &Finding, id: &crate::id::Id, lib: &Library) -> Value {
    let mut v = json!(f);
    let fixes: Vec<Value> = f
        .fixes
        .iter()
        .map(|ops| {
            let mut x = json!({"symbol": id, "ops": ops});
            if lib.alias != SELF {
                x["project"] = json!(lib.base);
            }
            x
        })
        .collect();
    if !fixes.is_empty() {
        v["fixes"] = json!(fixes);
    }
    v
}

/// What `lib.check` lists besides its counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// Each symbol's counts by code, not its findings, and the library's
    /// counts by code (`by_code`).
    pub summary: bool,
    /// Only findings of these codes, and only symbols holding one (every
    /// finding still counts in `errors` and `warnings`).
    pub codes: Vec<String>,
}

/// Symbols judged at once: their entries are written as text before the
/// next are judged, so no more than these are ever held as `Value`s.
const CHUNK: usize = 256;

/// `lib.check`: a library's symbols (this project's own by default, or
/// one symbol) judged by the standards that apply to it, each with its
/// class (given or inferred), score and findings; `check_failed` (the
/// report in its details) when a finding is an error. The report is
/// written as text as it is made, never held as one `Value` tree (#711:
/// KiCad's 10,217 symbols made a 161 MB report that peaked at 6.1 GB).
pub fn library_check(
    p: &Project,
    library: Option<&str>,
    symbol: Option<&str>,
    footprint: Option<&str>,
    listing: &Listing,
) -> Result<Answer> {
    if symbol.is_some() && footprint.is_some() {
        return Err(Error::new(
            Code::InvalidParam,
            "--symbol and --footprint each judge one object; give one",
        )
        .with("param", "footprint"));
    }
    for c in &listing.codes {
        if rule(c).is_none() && crate::fplint::code(c).is_none() {
            return Err(
                Error::new(Code::InvalidParam, format!("{c} isn't a symbol lint code"))
                    .with("param", "code"),
            );
        }
    }
    let (alias, only) = match symbol {
        Some(t) => {
            let (a, id) = crate::libcmd::target(t, ObjKind::Symbol)?;
            if library.is_some_and(|l| l != a) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{t} isn't in library {}", library.unwrap_or_default()),
                )
                .with("param", "symbol"));
            }
            (a, Some(id))
        }
        None => (library.unwrap_or(SELF).to_owned(), None),
    };
    // One footprint (ryueda 7.F), as one symbol is named.
    let (alias, only_fp) = match footprint {
        Some(t) => {
            let (a, id) = crate::libcmd::target(t, ObjKind::Footprint)?;
            if library.is_some_and(|l| l != a) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{t} isn't in library {}", library.unwrap_or_default()),
                )
                .with("param", "footprint"));
            }
            (a, Some(id))
        }
        None => (alias, None),
    };
    let lib = p.library(&alias)?;
    if let Some(id) = &only_fp
        && !lib.footprints.contains_key(id)
    {
        let at = ref_text(&alias, ObjKind::Footprint, id);
        return Err(
            Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", at),
        );
    }
    if let Some(id) = &only
        && !lib.symbols.contains_key(id)
    {
        let at = ref_text(&alias, ObjKind::Symbol, id);
        return Err(
            Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", at),
        );
    }
    let (st, from) = p.standards_for(&alias)?;
    let prefs = crate::lint::prefs(p);
    let cx = Context {
        standards: &st,
        prefs: &prefs,
        from: &from,
    };
    use rayon::prelude::*;
    let picked: Vec<_> = lib
        .symbols
        .iter()
        .filter(|(id, _)| only.as_ref().is_none_or(|o| o == *id))
        .filter(|_| only_fp.is_none())
        .collect();
    let (mut errors, mut warnings) = (0u64, 0u64);
    let mut by_code: BTreeMap<&'static str, u64> = BTreeMap::new();
    // The symbols first, written straight into the answer as they are
    // judged; the counts after them (a reader takes keys in any order).
    let mut text = String::from(r#"{"symbols":["#);
    let mut first = true;
    for chunk in picked.chunks(CHUNK) {
        // Each symbol judged on its own, in parallel, and written as text.
        let judged: Vec<(Option<String>, u64, u64, Vec<&'static str>)> = chunk
            .par_iter()
            .map(|(id, l)| {
                let reference = ref_text(&alias, ObjKind::Symbol, id);
                let s = match &l.item {
                    Ok(s) => s,
                    Err(e) => {
                        let v = json!({"reference": reference, "error": e});
                        return (Some(v.to_string()), 0, 0, Vec::new());
                    }
                };
                let (class, inferred) = class_of(lib, id, s);
                let found = lint(s, class, &cx);
                let errors = found
                    .iter()
                    .filter(|f| f.severity == Severity::Error)
                    .count() as u64;
                let codes: Vec<&'static str> = found.iter().map(|f| f.code).collect();
                let wanted: Vec<&Finding> = found
                    .iter()
                    .filter(|f| {
                        listing.codes.is_empty() || listing.codes.iter().any(|c| c == f.code)
                    })
                    .collect();
                if !listing.codes.is_empty() && wanted.is_empty() {
                    return (None, errors, found.len() as u64 - errors, codes);
                }
                let mut v = json!({
                    "reference": reference,
                    "path": lib.path(ObjKind::Symbol, id),
                    "class": class,
                    "class_inferred": inferred,
                    "score": score(&found),
                });
                if listing.summary {
                    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
                    for f in &wanted {
                        *counts.entry(f.code).or_default() += 1;
                    }
                    v["counts"] = json!(counts);
                } else {
                    v["findings"] =
                        json!(wanted.iter().map(|f| shown(f, id, lib)).collect::<Vec<_>>());
                }
                (
                    Some(v.to_string()),
                    errors,
                    found.len() as u64 - errors,
                    codes,
                )
            })
            .collect();
        for (entry, e, w, codes) in judged {
            errors += e;
            warnings += w;
            for c in codes {
                *by_code.entry(c).or_default() += 1;
            }
            if let Some(entry) = entry {
                if !first {
                    text.push(',');
                }
                first = false;
                text.push_str(&entry);
            }
        }
    }
    text.push(']');
    let fps: Vec<_> = lib
        .footprints
        .iter()
        .filter(|(id, _)| only_fp.as_ref().is_none_or(|o| o == *id))
        .filter(|_| only.is_none())
        .collect();
    text.push_str(r#","footprints":["#);
    let mut first = true;
    for chunk in fps.chunks(CHUNK) {
        let judged: Vec<(Option<String>, u64, u64, Vec<&'static str>)> = chunk
            .par_iter()
            .map(|(id, l)| {
                let reference = ref_text(&alias, ObjKind::Footprint, id);
                let f = match &l.item {
                    Ok(f) => f,
                    Err(e) => {
                        return (
                            Some(json!({"reference": reference, "error": e}).to_string()),
                            0,
                            0,
                            Vec::new(),
                        );
                    }
                };
                let found = crate::fplint::lint(f);
                let name = |x: &Fault| {
                    crate::fplint::CODES
                        .iter()
                        .find(|(c, _)| *c == x.error.code)
                        .map_or("", |(_, n)| *n)
                };
                let errors = found.iter().filter(|x| x.is_error()).count() as u64;
                let codes: Vec<&'static str> = found.iter().map(name).collect();
                let wanted: Vec<&Fault> = found
                    .iter()
                    .filter(|x| {
                        listing.codes.is_empty() || listing.codes.iter().any(|c| c == name(x))
                    })
                    .collect();
                if !listing.codes.is_empty() && wanted.is_empty() {
                    return (None, errors, found.len() as u64 - errors, codes);
                }
                let mut v =
                    json!({"reference": reference, "path": lib.path(ObjKind::Footprint, id)});
                if listing.summary {
                    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
                    for x in &wanted {
                        *counts.entry(name(x)).or_default() += 1;
                    }
                    v["counts"] = json!(counts);
                } else {
                    let list: Vec<Fault> = wanted.into_iter().cloned().collect();
                    v["findings"] = crate::fault::list(&list);
                }
                (
                    Some(v.to_string()),
                    errors,
                    found.len() as u64 - errors,
                    codes,
                )
            })
            .collect();
        for (entry, e, w, codes) in judged {
            errors += e;
            warnings += w;
            for c in codes {
                *by_code.entry(c).or_default() += 1;
            }
            if let Some(entry) = entry {
                if !first {
                    text.push(',');
                }
                first = false;
                text.push_str(&entry);
            }
        }
    }
    text.push(']');
    if listing.summary {
        text.push_str(&format!(r#","by_code":{}"#, json!(by_code)));
    }
    text.push_str(&format!(
        r#","errors":{errors},"library":{},"revision":{},"standards":{},"warnings":{warnings}}}"#,
        json!(alias),
        json!(lib.revision),
        json!({"from": from}),
    ));
    if errors > 0 {
        return Ok(Answer::raw(Text::Error {
            code: Code::CheckFailed,
            message: format!("the library lint found {errors} error(s) and {warnings} warning(s)"),
            details: {
                // In place: no second copy of the report.
                text.insert_str(0, r#"{"report":"#);
                text.push('}');
                text
            },
        }));
    }
    Ok(Answer::raw(Text::Result(text)))
}

/// The symbols `check` judges, by library: every symbol of this project's
/// own library, and every symbol a design's component places, wherever
/// its library component finds it.
fn judged(p: &Project) -> BTreeMap<String, BTreeSet<crate::id::Id>> {
    let mut out: BTreeMap<String, BTreeSet<crate::id::Id>> = BTreeMap::new();
    if let Ok(lib) = p.library(SELF) {
        out.entry(SELF.to_owned())
            .or_default()
            .extend(lib.symbols.keys().cloned());
    }
    for b in p.conn.blocks.values() {
        for c in b.components.values() {
            let Ok(c) = &c.item else { continue };
            let lc_alias = c.of.library.as_ref().map_or(SELF, |l| l.as_str());
            let Ok((lc, _)) = crate::partcmd::placed(p, &c.of) else {
                continue;
            };
            let alias = lc.symbol.library.as_ref().map_or(lc_alias, |l| l.as_str());
            out.entry(alias.to_owned())
                .or_default()
                .insert(lc.symbol.id.clone());
        }
    }
    out
}

/// Every symbol finding `check` reports under lint preferences `prefs`,
/// as faults: the symbol's file and reference, a pointer to its first pin
/// (or its units), and its checked fixes. A library whose standards don't
/// read is skipped: its fault is already the project's.
pub fn faults(p: &Project, prefs: &Prefs) -> Vec<Fault> {
    let mut out = Vec::new();
    for (alias, ids) in judged(p) {
        let Ok(lib) = p.library(&alias) else { continue };
        let Ok((st, from)) = p.standards_with(&alias, prefs) else {
            continue;
        };
        let cx = Context {
            standards: &st,
            prefs,
            from: &from,
        };
        for id in ids {
            let Some(Ok(s)) = lib.symbols.get(&id).map(|l| l.item.as_ref()) else {
                continue;
            };
            let (class, _) = class_of(lib, &id, s);
            for f in lint(s, class, &cx) {
                let code: Code =
                    serde_json::from_value(json!(f.code)).expect("symbol lint codes are codes");
                let fault = match f.severity {
                    Severity::Error => Fault::error(code, f.message.clone()),
                    _ => Fault::warning(code, f.message.clone()),
                };
                // A pin's finding points at its first pin; the shape at the
                // drawing, a unit's size at the units.
                let pointer = match (f.code, f.pins.first()) {
                    (_, Some(n)) => format!("/pins/{}", crate::symbol::pointer_escape(n)),
                    ("sym_shape", None) => "/graphics".to_owned(),
                    (_, None) => "/units".to_owned(),
                };
                let mut fault = fault
                    .with("path", lib.path(ObjKind::Symbol, &id))
                    .with("symbol", ref_text(&alias, ObjKind::Symbol, &id))
                    .with("pointer", pointer)
                    .with("pins", &f.pins);
                let shown = shown(&f, &id, lib);
                if let Some(fixes) = shown.get("fixes") {
                    fault = fault.with("fixes", fixes);
                }
                out.push(fault);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standards::{Class, ClassRule, Standards};
    use crate::symbol::PinType;
    use crate::template::{PinSpec, template};

    pub(crate) fn inputs(n: usize) -> Vec<PinSpec> {
        (1..=n)
            .map(|i| PinSpec {
                number: i.to_string(),
                name: format!("IN{i}"),
                ty: PinType::Input,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            })
            .collect()
    }

    pub(crate) fn codes(found: &[Finding]) -> Vec<(&str, Vec<String>)> {
        found.iter().map(|f| (f.code, f.pins.clone())).collect()
    }

    #[test]
    fn active_low_names_are_held_to_the_standards_form() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let names = ["PB#", "nRST", "EN_N", "~{INT}", "VDD", "nc"];
        let specs: Vec<PinSpec> = names
            .iter()
            .enumerate()
            .map(|(i, n)| PinSpec {
                number: (i + 1).to_string(),
                name: (*n).to_owned(),
                ty: PinType::Input,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            })
            .collect();
        let s = template("U", Class::Ic, &specs, &st).unwrap();
        let found: Vec<(String, serde_json::Value)> = lint(&s, Some(Class::Ic), &cx)
            .into_iter()
            .filter(|f| f.code == "sym_active_low")
            .map(|f| (f.pins[0].clone(), f.fixes[0][0]["name"].clone()))
            .collect();
        assert_eq!(found.len(), 3, "{found:?}");
        for want in ["~{PB}", "~{RST}", "~{EN}"] {
            assert!(found.iter().any(|(_, n)| n == want), "{want}: {found:?}");
        }
        let st = Standards {
            active_low: crate::standards::ActiveLow::SuffixN,
            ..Standards::default()
        };
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let under_n: Vec<serde_json::Value> = lint(&s, Some(Class::Ic), &cx)
            .into_iter()
            .filter(|f| f.code == "sym_active_low")
            .map(|f| f.fixes[0][0]["name"].clone())
            .collect();
        assert!(under_n.contains(&serde_json::json!("INT_N")), "{under_n:?}");
        assert!(under_n.contains(&serde_json::json!("PB_N")), "{under_n:?}");
    }

    #[test]
    fn standards_without_active_low_write_as_before() {
        let text = crate::doc::to_string(
            &Standards::default(),
            crate::standards::KIND,
            crate::standards::FORMAT,
        );
        assert!(!text.contains("active_low"));
    }

    #[test]
    fn a_pin_pointing_into_its_body_is_found_with_its_fix() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let clean = template("U", Class::Ic, &inputs(4), &st).unwrap();
        let inward = |found: &[Finding]| -> Vec<Vec<String>> {
            found
                .iter()
                .filter(|f| f.code == "sym_pin_inward")
                .map(|f| f.pins.clone())
                .collect()
        };
        assert!(inward(&lint(&clean, Some(Class::Ic), &cx)).is_empty());
        // Pin 1 turned to point back across the body, its end kept.
        let mut s = clean.clone();
        let one = s.pins.get_mut("1").unwrap();
        let was = one.side;
        one.side = opposite(was);
        let found = lint(&s, Some(Class::Ic), &cx);
        assert_eq!(inward(&found), [vec!["1".to_owned()]]);
        let f = found.iter().find(|f| f.code == "sym_pin_inward").unwrap();
        // Its fix turns it back, and is offered: it adds no finding.
        assert_eq!(
            f.fixes,
            [vec![
                serde_json::json!({"op": "set", "pin": "1", "side": was})
            ]]
        );
        // A resistor drawn inside out, as ryueda 3.B's bars drew it: both
        // pins.
        let r: Symbol = serde_json::from_value(serde_json::json!({
            "name": "R", "units": 1, "pins": {
                "1": {"name": "~", "type": "passive", "at": [0, 3_810_000], "side": "down", "length_nm": 1_270_000},
                "2": {"name": "~", "type": "passive", "at": [0, -3_810_000], "side": "up", "length_nm": 1_270_000}
            }
        }))
        .unwrap();
        assert_eq!(
            inward(&lint(&r, None, &cx)),
            [vec!["1".to_owned()], vec!["2".to_owned()]]
        );
    }

    #[test]
    fn off_grid_long_pins_and_full_units_are_found_with_their_fixes() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let clean = template("U", Class::Ic, &inputs(4), &st).unwrap();
        assert_eq!(codes(&lint(&clean, Some(Class::Ic), &cx)), []);
        let mut s = clean.clone();
        let one = s.pins.get_mut("1").unwrap();
        one.at[1] += 100_000;
        let snapped = [one.at[0], one.at[1] - 100_000];
        // Pin 2 a step longer, its base where it was.
        let two = s.pins.get_mut("2").unwrap();
        two.length_nm += 1_270_000;
        two.at[0] -= 1_270_000;
        let found = lint(&s, Some(Class::Ic), &cx);
        assert_eq!(
            codes(&found),
            [
                ("sym_pin_length", vec!["2".to_owned()]),
                ("sym_pin_off_grid", vec!["1".to_owned()]),
            ]
        );
        assert_eq!(
            found[1].fixes,
            [vec![
                serde_json::json!({"op": "move", "pin": "1", "at": snapped})
            ]]
        );
        let back = found[0].fixes[0].clone();
        assert_eq!(back[0]["length"], 2_540_000);
        // Unclassed, only the grid judges it; each finding costs its weight.
        assert_eq!(
            codes(&lint(&s, None, &cx)),
            [("sym_pin_off_grid", vec!["1".to_owned()])]
        );
        assert_eq!(score(&found), 100 - 1 - 2);
        // A unit of more pins than its class allows.
        let mut tight = Standards::default();
        tight.classes.insert(
            Class::Ic,
            ClassRule {
                max_pins_per_unit: Some(3),
                ..st.rule(Class::Ic)
            },
        );
        let cx = Context {
            standards: &tight,
            prefs: &prefs,
            from: "self",
        };
        let found = lint(&clean, Some(Class::Ic), &cx);
        assert_eq!(codes(&found), [("sym_units", vec![])]);
        assert_eq!(found[0].details["pins"], 4);
        // A severity off drops a rule; a weight set says so.
        let mut prefs = Prefs::default();
        prefs
            .severity
            .insert("sym_units".into(), ryusch::lint::Severity::Off);
        let cx = Context {
            standards: &tight,
            prefs: &prefs,
            from: "self",
        };
        assert!(lint(&clean, Some(Class::Ic), &cx).is_empty());
        let mut prefs = Prefs::default();
        prefs.weights.insert("sym_units".into(), 9);
        let cx = Context {
            standards: &tight,
            prefs: &prefs,
            from: "self",
        };
        let f = &lint(&clean, Some(Class::Ic), &cx)[0];
        assert_eq!(
            (f.points, f.prefs.as_slice()),
            (9, ["weights.sym_units = 9".to_owned()].as_slice())
        );
        assert!(
            f.message.ends_with("(weights.sym_units = 9)"),
            "{}",
            f.message
        );
    }

    #[test]
    fn a_pin_on_the_wrong_side_moves_to_its_sides_next_free_place() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let pins = vec![
            PinSpec {
                number: "1".into(),
                name: "VDD".into(),
                ty: PinType::PowerIn,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
            PinSpec {
                number: "2".into(),
                name: "GND".into(),
                ty: PinType::PowerIn,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
            PinSpec {
                number: "3".into(),
                name: "EN".into(),
                ty: PinType::Input,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
            PinSpec {
                number: "4".into(),
                name: "OUT".into(),
                ty: PinType::Output,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
        ];
        let mut s = template("U", Class::Ic, &pins, &st).unwrap();
        // The output drawn on the left, under the input.
        let en = s.pins["3"].clone();
        let out = s.pins.get_mut("4").unwrap();
        out.side = Side::Left;
        out.at = [en.at[0], en.at[1] - 2 * st.grid_nm];
        let found = lint(&s, Some(Class::Ic), &cx);
        assert_eq!(codes(&found), [("sym_pin_side", vec!["4".to_owned()])]);
        assert_eq!(found[0].details["wanted"], "right");
        let ops = &found[0].fixes[0];
        assert_eq!(
            ops[1],
            serde_json::json!({"op": "set", "pin": "4", "side": "right"})
        );
        // The class decides: a regulator wants its supply on the left.
        let found = lint(
            &template("U", Class::Ic, &pins, &st).unwrap(),
            Some(Class::Regulator),
            &cx,
        );
        assert!(codes(&found).contains(&("sym_pin_side", vec!["1".to_owned()])));
    }

    #[test]
    fn a_groups_pins_stand_together_in_order() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let gpio = |n: &str, i: u32| PinSpec {
            number: n.into(),
            name: format!("GPIO{i}"),
            ty: PinType::Bidirectional,
            unit: None,
            side: None,
            group: None,
            alternates: Vec::new(),
        };
        let pins = vec![gpio("1", 0), gpio("2", 1), gpio("3", 2), gpio("4", 3)];
        let clean = template("U", Class::Ic, &pins, &st).unwrap();
        assert!(lint(&clean, Some(Class::Ic), &cx).is_empty());
        // GPIO2 and GPIO1 swapped: out of order.
        let mut s = clean.clone();
        let (a, b) = (s.pins["2"].at, s.pins["3"].at);
        s.pins.get_mut("2").unwrap().at = b;
        s.pins.get_mut("3").unwrap().at = a;
        let found = lint(&s, Some(Class::Ic), &cx);
        assert_eq!(
            codes(&found),
            [(
                "sym_pin_group",
                vec!["1".into(), "2".into(), "3".into(), "4".into()]
            )]
        );
        assert_eq!(found[0].details["ordered"], false);
        let mut fixed = s.clone();
        crate::edit::apply(&mut fixed, &found[0].fixes[0], crate::units::Unit::Mm).unwrap();
        assert_eq!(fixed, clean);
        // An ungrouped pin between them: not together.
        let mut s = clean.clone();
        s.pins.get_mut("2").unwrap().name = "XTAL".into();
        let found = lint(&s, Some(Class::Ic), &cx);
        let group = found.iter().find(|f| f.code == "sym_pin_group").unwrap();
        assert_eq!(group.pins, ["1", "3", "4"]);
        assert_eq!(group.details["contiguous"], false);
        // Split across sides: found, no fix.
        let mut s = clean.clone();
        let p = s.pins.get_mut("4").unwrap();
        p.side = Side::Right;
        p.at[0] = -p.at[0];
        let found = lint(&s, Some(Class::Ic), &cx);
        let group = found.iter().find(|f| f.code == "sym_pin_group").unwrap();
        assert_eq!(group.details["split"], true);
        assert!(group.fixes.is_empty());
    }

    #[test]
    fn a_resistor_drawn_to_the_other_standard_is_redrawn_between_its_pins() {
        let ansi = Standards::default();
        let iec = Standards {
            shapes: crate::standards::Shapes::Iec,
            ..Standards::default()
        };
        let prefs = Prefs::default();
        let zigzag = template("R", Class::Resistor, &[], &ansi).unwrap();
        let boxed = template("R", Class::Resistor, &[], &iec).unwrap();
        let cx = Context {
            standards: &ansi,
            prefs: &prefs,
            from: "self",
        };
        assert!(lint(&zigzag, Some(Class::Resistor), &cx).is_empty());
        let found = lint(&boxed, Some(Class::Resistor), &cx);
        assert_eq!(codes(&found), [("sym_shape", vec![])]);
        assert_eq!(found[0].details["drawn"], "iec");
        assert!(
            found[0].message.contains("self's standards.json"),
            "{}",
            found[0].message
        );
        let mut fixed = boxed.clone();
        crate::edit::apply(&mut fixed, &found[0].fixes[0], crate::units::Unit::Mm).unwrap();
        assert!(lint(&fixed, Some(Class::Resistor), &cx).is_empty());
        assert_eq!(fixed.pins, zigzag.pins);
        // Not a resistor, or not judged as one: nothing.
        assert!(lint(&boxed, None, &cx).is_empty());
        assert!(lint(&boxed, Some(Class::Capacitor), &cx).is_empty());
        // The built-in standards follow prefer.resistor, and say so.
        let mut prefs = Prefs::default();
        prefs.prefer.resistor = ryusch::lint::ResistorStyle::Iec;
        let cx = Context {
            standards: &iec,
            prefs: &prefs,
            from: "built_in",
        };
        let found = lint(&zigzag, Some(Class::Resistor), &cx);
        assert_eq!(found[0].prefs, ["prefer.resistor = iec"]);
    }

    #[test]
    fn names_keep_their_margin_from_the_edge_and_each_other() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        let wide = vec![
            PinSpec {
                number: "1".into(),
                name: "RESET_N_LONG_NAME".into(),
                ty: PinType::Input,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
            PinSpec {
                number: "2".into(),
                name: "IRQ".into(),
                ty: PinType::Output,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
            PinSpec {
                number: "3".into(),
                name: "VDD".into(),
                ty: PinType::PowerIn,
                unit: None,
                side: None,
                group: None,
                alternates: Vec::new(),
            },
        ];
        let clean = template("U", Class::Ic, &wide, &st).unwrap();
        assert!(
            lint(&clean, Some(Class::Ic), &cx).is_empty(),
            "{:?}",
            lint(&clean, Some(Class::Ic), &cx)
        );
        // The body narrowed: the long name runs into the right side's.
        let mut s = clean.clone();
        let (id, rect) = s.graphics.iter_mut().next().unwrap();
        let id = id.clone();
        let crate::symbol::Graphic::Rect { start, end, .. } = rect else {
            panic!()
        };
        let narrow = 2 * st.grid_nm * 2;
        start[0] += narrow;
        end[0] -= narrow;
        for p in s.pins.values_mut() {
            match p.side {
                Side::Left => p.at[0] += narrow,
                Side::Right => p.at[0] -= narrow,
                _ => {}
            }
        }
        let found = lint(&s, Some(Class::Ic), &cx);
        let margin: Vec<&Finding> = found
            .iter()
            .filter(|f| f.code == "sym_body_margin")
            .collect();
        assert_eq!(margin[0].pins, ["1"]);
        // Its fix widens the far edge and moves that edge's pins.
        let ops = &margin[0].fixes[0];
        assert_eq!(ops[0]["op"], "set");
        assert_eq!(ops[0]["graphic"], serde_json::json!(id));
        assert!(ops.iter().any(|o| o["pin"] == "2" && o["op"] == "move"));
        // A larger margin finds the template too narrow.
        let roomy = Standards {
            body_margin_nm: 5_000_000,
            ..Standards::default()
        };
        let cx = Context {
            standards: &roomy,
            prefs: &prefs,
            from: "self",
        };
        assert!(
            lint(&clean, Some(Class::Ic), &cx)
                .iter()
                .any(|f| f.code == "sym_body_margin")
        );
    }

    #[test]
    fn a_fixs_trial_judges_as_the_whole_lint_does() {
        // A fix is tried against its own rule alone, and a per-pin rule on
        // the finding's pins alone (a 1,924-pin FPGA took minutes trying
        // every fix against every rule): the answer must be the same.
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        let mut pins = inputs(12);
        for (k, p) in pins.iter_mut().enumerate() {
            p.name = format!("GPIO{k}");
            p.ty = PinType::Bidirectional;
        }
        pins[0].ty = PinType::Output;
        pins[1].ty = PinType::PowerIn;
        pins[1].name = "GND".into();
        let mut s = template("U", Class::Ic, &pins, &st).unwrap();
        let (a, c) = (s.pins["5"].at, s.pins["9"].at);
        s.pins.get_mut("5").unwrap().at = c;
        s.pins.get_mut("9").unwrap().at = a;
        s.pins.get_mut("3").unwrap().length_nm += 1_000_000;
        s.pins.get_mut("4").unwrap().at[1] += 1_000;
        s.pins.get_mut("1").unwrap().side = Side::Left;
        let class = Some(Class::Ic);
        let all = found(&s, class, &cx);
        let codes: BTreeSet<&str> = all.iter().map(|r| r.code).collect();
        assert!(codes.len() >= 3, "{codes:?}");
        let has = |v: &[Raw], code: &str, pins: &[String]| {
            v.iter().any(|r| r.code == code && r.pins == pins)
        };
        for r in &all {
            assert!(has(
                &found_by(&s, class, &cx, r.code, &r.pins),
                r.code,
                &r.pins
            ));
            for ops in &r.fixes {
                let mut t = s.clone();
                if crate::edit::apply(&mut t, ops, crate::units::Unit::Mm).is_err() {
                    continue;
                }
                assert_eq!(
                    has(&found_by(&t, class, &cx, r.code, &r.pins), r.code, &r.pins),
                    has(&found(&t, class, &cx), r.code, &r.pins),
                    "{} {:?}",
                    r.code,
                    r.pins
                );
            }
        }
    }

    #[test]
    fn a_fix_is_offered_only_when_it_removes_its_finding() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        // An output on the left of a body with no room on its right: the
        // pin_side fix's slot is outside the body, so none is offered; and
        // a fix that would leave the finding is dropped.
        let mut s = template("U", Class::Ic, &inputs(2), &st).unwrap();
        let one = s.pins.get_mut("1").unwrap();
        one.ty = PinType::Output;
        let found = lint(&s, Some(Class::Ic), &cx);
        let side = found.iter().find(|f| f.code == "sym_pin_side").unwrap();
        for ops in &side.fixes {
            let mut t = s.clone();
            crate::edit::apply(&mut t, ops, crate::units::Unit::Mm).unwrap();
            assert!(
                !lint(&t, Some(Class::Ic), &cx)
                    .iter()
                    .any(|f| f.code == "sym_pin_side" && f.pins == side.pins)
            );
        }
        // Every fix the lint offers anywhere in this module's cases removes
        // its finding and adds no library_* error.
        for f in &found {
            for ops in &f.fixes {
                let mut t = s.clone();
                crate::edit::apply(&mut t, ops, crate::units::Unit::Mm).unwrap();
                assert!(t.check().iter().all(|x| !x.is_error()));
            }
        }
    }

    #[test]
    fn fixes_that_change_nothing_are_not_offered() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        // A group "out of order" only by equal numbers can't be fixed by
        // moving: GPIO1 twice (two names, one number) is in order.
        let gp = |n: &str, name: &str| PinSpec {
            number: n.into(),
            name: name.into(),
            ty: PinType::Bidirectional,
            unit: None,
            side: None,
            group: None,
            alternates: Vec::new(),
        };
        let s = template(
            "U",
            Class::Ic,
            &[gp("1", "GPIO1"), gp("2", "GPIO1_ALT")],
            &st,
        )
        .unwrap();
        assert!(
            lint(&s, Some(Class::Ic), &cx)
                .iter()
                .all(|f| f.fixes.iter().all(|o| !o.is_empty()))
        );
    }

    /// Plan 3.A: an op-amp's supply may run from the triangle's edge to a
    /// pin length past its box; one that stops elsewhere is judged.
    #[test]
    fn an_op_amps_supply_reaches_past_its_box() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        let pins: Vec<PinSpec> = [
            ("2", "-", PinType::Input),
            ("3", "+", PinType::Input),
            ("1", "~", PinType::Output),
            ("8", "V+", PinType::PowerIn),
            ("4", "V-", PinType::PowerIn),
        ]
        .iter()
        .map(|(n, name, ty)| PinSpec {
            number: (*n).into(),
            name: (*name).into(),
            ty: *ty,
            unit: None,
            side: None,
            group: None,
            alternates: Vec::new(),
        })
        .collect();
        let mut s = template("A", Class::Opamp, &pins, &st).unwrap();
        assert!(s.pins["8"].length_nm > st.pin_length_nm);
        assert!(lint(&s, Some(Class::Opamp), &cx).is_empty());
        let p = s.pins.get_mut("8").unwrap();
        p.length_nm += st.grid_nm;
        p.at[1] += st.grid_nm;
        assert_eq!(
            codes(&lint(&s, Some(Class::Opamp), &cx)),
            [("sym_pin_length", vec!["8".to_owned()])]
        );
    }

    /// Every template, drawn to either standard, passes the lint it is
    /// drawn for: the templates are the standards' own examples.
    #[test]
    fn a_pin_table_lays_out_sides_groups_and_units_and_lints_clean() {
        let spec = |n: &str, name: &str, ty, unit: Option<u32>| PinSpec {
            number: n.into(),
            name: name.into(),
            ty,
            unit,
            side: None,
            group: None,
            alternates: Vec::new(),
        };
        let mut pins = vec![
            spec("1", "OUTA", PinType::Output, Some(1)),
            spec("2", "INA-", PinType::Input, Some(1)),
            spec("3", "INA+", PinType::Input, Some(1)),
            spec("5", "INB+", PinType::Input, Some(2)),
            spec("6", "INB-", PinType::Input, Some(2)),
            spec("7", "OUTB", PinType::Output, Some(2)),
            spec("4", "V-", PinType::PowerIn, Some(3)),
            spec("8", "V+", PinType::PowerIn, Some(3)),
        ];
        pins[1].side = Some(crate::symbol::Side::Right);
        pins[2].alternates = vec![crate::symbol::Alternate {
            name: "AIN".into(),
            ty: PinType::Input,
            shape: Default::default(),
        }];
        let st = Standards::default();
        let s = crate::template::from_pins("T", Class::Ic, &pins, &st).unwrap();
        assert_eq!(s.units, 3);
        assert_eq!(s.pins["2"].side, crate::symbol::Side::Right);
        assert_eq!(s.pins["3"].alternates.len(), 1);
        assert_eq!(s.pins["8"].unit, Some(3));
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "self",
        };
        // The table's own side is the person's call; the lint still says so.
        let found: Vec<_> = lint(&s, Some(Class::Ic), &cx)
            .into_iter()
            .filter(|f| f.code != "sym_pin_side")
            .collect();
        assert!(found.is_empty(), "{found:?}");
        // Some pins with a unit and some without is refused.
        pins[0].unit = None;
        let e = crate::template::from_pins("T", Class::Ic, &pins, &st).unwrap_err();
        assert_eq!(e.code, crate::error::Code::SymbolPinsInvalid);
        assert_eq!(e.details["pointer"], "/pins/0/unit");
    }

    #[test]
    fn every_template_lints_clean() {
        let mcu: Vec<PinSpec> = [
            ("1", "VDD", PinType::PowerIn),
            ("2", "IOVDD", PinType::PowerIn),
            ("3", "GND", PinType::PowerIn),
            ("4", "AGND", PinType::PowerIn),
            ("5", "RUN", PinType::Input),
            ("6", "TX", PinType::Output),
            ("7", "SDA", PinType::Bidirectional),
            ("8", "SCL", PinType::Bidirectional),
            ("9", "MOSI", PinType::Bidirectional),
            ("10", "MISO", PinType::Bidirectional),
            ("11", "SCK", PinType::Bidirectional),
            ("12", "CS", PinType::Bidirectional),
            ("13", "USB_D+", PinType::Bidirectional),
            ("14", "USB_D-", PinType::Bidirectional),
        ]
        .iter()
        .map(|(n, name, ty)| PinSpec {
            number: (*n).into(),
            name: (*name).into(),
            ty: *ty,
            unit: None,
            side: None,
            group: None,
            alternates: Vec::new(),
        })
        .chain((0..30).map(|i| PinSpec {
            number: format!("{}", 15 + i),
            name: format!("GPIO{}", 29 - i),
            ty: PinType::Bidirectional,
            unit: None,
            side: None,
            group: None,
            alternates: Vec::new(),
        }))
        .collect();
        // #758: the OPA1622, the worst case: an enable, two V- and GND.
        let amp: Vec<PinSpec> = [
            ("10", "IN-", PinType::Input, Some(1)),
            ("1", "IN+", PinType::Input, Some(1)),
            ("9", "OUT", PinType::Output, Some(1)),
            ("8", "EN", PinType::Input, Some(1)),
            ("6", "-", PinType::Input, Some(2)),
            ("5", "+", PinType::Input, Some(2)),
            ("7", "~", PinType::Output, Some(2)),
            ("2", "V+", PinType::PowerIn, None),
            ("4", "V-", PinType::PowerIn, None),
            ("11", "V-", PinType::PowerIn, None),
            ("3", "GND", PinType::PowerIn, None),
        ]
        .iter()
        .map(|(n, name, ty, unit)| PinSpec {
            number: (*n).into(),
            name: (*name).into(),
            ty: *ty,
            unit: *unit,
            side: None,
            group: None,
            alternates: Vec::new(),
        })
        .collect();
        let prefs = Prefs::default();
        for shapes in [
            crate::standards::Shapes::Ansi,
            crate::standards::Shapes::Iec,
        ] {
            let st = Standards {
                shapes,
                ..Standards::default()
            };
            let cx = Context {
                standards: &st,
                prefs: &prefs,
                from: "self",
            };
            for class in crate::template::TEMPLATES {
                let (pins, units): (&[PinSpec], u32) = match class {
                    Class::Ic | Class::Regulator | Class::Connector => (&mcu, 1),
                    Class::Opamp => (&amp, 2),
                    _ => (&[], 1),
                };
                let s = crate::template::template_units("T", class, units, pins, &st).unwrap();
                let found = lint(&s, Some(class), &cx);
                assert!(found.is_empty(), "{class:?} {shapes:?}: {found:?}");
            }
        }
    }

    /// A fix that would add a finding of another rule isn't offered
    /// (#712's review): a pin shorter than the standards' with its end on
    /// the grid; setting its length keeping its base would put its end
    /// off the grid.
    #[test]
    fn a_fix_that_adds_a_finding_is_not_offered() {
        let st = Standards::default();
        let prefs = Prefs::default();
        let cx = Context {
            standards: &st,
            prefs: &prefs,
            from: "built_in",
        };
        let mut s = template("U", Class::Ic, &inputs(4), &st).unwrap();
        s.pins.get_mut("2").unwrap().length_nm -= 540_000;
        let found = lint(&s, Some(Class::Ic), &cx);
        let length = found
            .iter()
            .find(|f| f.code == "sym_pin_length")
            .expect("pin 2 is short");
        assert!(
            !found.iter().any(|f| f.code == "sym_pin_off_grid"),
            "its end is on the grid"
        );
        assert_eq!(length.fixes, Vec::<Vec<Value>>::new(), "{:?}", length.fixes);
        // Every fix still offered anywhere adds nothing.
        for f in &found {
            for ops in &f.fixes {
                let mut t = s.clone();
                crate::edit::apply(&mut t, ops, crate::units::Unit::Mm).unwrap();
                let before = codes(&found);
                for g in lint(&t, Some(Class::Ic), &cx) {
                    assert!(
                        before.contains(&(g.code, g.pins.clone())),
                        "{} adds {}",
                        f.code,
                        g.code
                    );
                }
            }
        }
    }
}
