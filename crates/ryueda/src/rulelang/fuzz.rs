//! The rule fuzz target's body (ryueda 18.D), here so `fuzz/` reaches it
//! without a feature: bytes as a rule (JSON when they read as it, else a
//! rule drawn from them), judged, and when it judges, judged on the
//! RP2040's `mitayi` block, laid out once. Any panic is a bug; the text
//! it returns is the same for the same bytes.

use super::{Layers, rule};
use crate::project::Project;
use serde_json::{Value, json};
use std::sync::OnceLock;

type Laid = (
    Project,
    crate::design::BlockFiles,
    crate::schem::Laid,
    crate::netlist::Netlist,
);

/// The RP2040's committed CLI fixture, laid out once.
fn rp2040() -> Option<&'static Laid> {
    static LAID: OnceLock<Option<Laid>> = OnceLock::new();
    LAID.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/cli-fixtures/rp2040/board");
        let p = Project::load(&dir).ok()?;
        let id = crate::id::Id::parse("mitayi", "block").ok()?;
        let b = p.conn.blocks.get(&id)?.clone();
        let laid = crate::schem::lay(&p, &b, None, &[], ryusch::input::Relayout::None).ok()?;
        let d = p.conn.designs.keys().next()?.clone();
        let nl = crate::netlist::flatten(&p, &d).ok()?;
        Some((p, b, laid, nl))
    })
    .as_ref()
}

const KINDS: &[&str] = &[
    "component",
    "pin",
    "net",
    "rail",
    "port",
    "label",
    "bus",
    "harness",
    "region",
    "sheet",
    "track",
];
const PATTERNS: &[&str] = &[
    "*",
    "U#",
    "R*",
    "VDD*",
    "/^[A-Z0-9_]+$/",
    "/(/",
    "/a{99999}/",
    "~{*}",
    "QSPI_*",
    "",
];

/// A rule drawn from bytes: a kind, two terms, one requirement.
fn drawn(data: &[u8]) -> Value {
    let at = |i: usize| usize::from(data.get(i).copied().unwrap_or(0));
    let pat = |i: usize| PATTERNS[at(i) % PATTERNS.len()];
    let term = |i: usize| match at(i) % 9 {
        0 => json!({"name": pat(i + 1)}),
        1 => json!({"pin_name": pat(i + 1)}),
        2 => json!({"libcomp": pat(i + 1)}),
        3 => json!({"idiom": (["decoupling", "pull_up", "crystal"][at(i + 1) % 3])}),
        4 => json!({"dnp": at(i + 1) % 2 == 0}),
        5 => json!({"category": (["capacitor", "resistor", "ic"][at(i + 1) % 3])}),
        6 => {
            json!({"where": (["pins >= 8", "voltage > 3 V", "value < 1uF", "pins >"][at(i + 1) % 4])})
        }
        7 => json!({"layer": ["top"]}),
        _ => json!({"region": pat(i + 1)}),
    };
    let side = ["left", "right", "above", "below"][at(9) % 4];
    let require = match at(8) % 13 {
        0 => json!({"name": pat(9)}),
        1 => json!({"naming": "active_low"}),
        2 => json!({"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}),
        3 => json!({"pulled_to": {"rail": "3V3"}}),
        4 => json!({"value": {"param": "value", "max": "10uF"}}),
        5 => {
            json!({"position": {"of": {"name": pat(10)}, "side": side, "within_steps": at(11) % 8}})
        }
        6 => json!({"aligned": {"with": {"name": pat(10)}, "on": (["pins", "body"][at(11) % 2])}}),
        7 => json!({"orient": {"rotation": (at(10) % 5) * 90, "mirror": at(11) % 2 == 1}}),
        8 => json!({"drawn_as": (["wire", "label", "port", "bus", "harness"][at(10) % 5])}),
        9 => json!({"text_size": {"min": (["1mm", "5mm", "tall"][at(10) % 3])}}),
        10 => json!({"value_format": (["rkm", "si"][at(10) % 2])}),
        11 => json!({"near": {"category": "capacitor", "min": "100nF",
            "on": (["same_net", "pin_net", "any"][at(10) % 3]),
            "within_mm": (["3", "0", "2.5mm", "far"][at(11) % 4]),
            "by": (["edge", "loop"][at(9) % 2])}}),
        _ => json!({"connected_to": {"category": "capacitor"}}),
    };
    json!({
        "id": format!("r{}", at(12) % 8),
        "what": "drawn",
        "severity": (["off", "warning", "error", "preference"][at(13) % 4]),
        "weight": i64::try_from(at(14)).unwrap_or(0) - 8,
        "select": {"all": [{"kind": KINDS[at(0) % KINDS.len()]}, term(1), term(4)]},
        "require": require,
    })
}

/// A board rule drawn from bytes (ryueda 16.I): a kind of thing on a
/// board, two terms, and one requirement with a limit good or bad.
#[doc(hidden)]
pub fn board_rule(data: &[u8]) -> Value {
    let at = |i: usize| usize::from(data.get(i).copied().unwrap_or(0));
    let kinds = [
        "part", "pad", "smd_pad", "via", "track", "pour", "plane", "net", "silk", "text",
    ];
    let term = |i: usize| match at(i) % 8 {
        0 => json!({"part": (["R*", "C*", "U1", "R1"][at(i + 1) % 4])}),
        1 => json!({"net": (["*", "GND", "N*"][at(i + 1) % 3])}),
        2 => json!({"layer": [(["top", "bottom", "in7"][at(i + 1) % 3])]}),
        3 => json!({"side": (["top", "bottom"][at(i + 1) % 2])}),
        4 => json!({"category": (["capacitor", "resistor"][at(i + 1) % 2])}),
        5 => json!({"in_pour": at(i + 1) % 2 == 0}),
        6 => json!({"region": (["room0", "nope"][at(i + 1) % 2])}),
        _ => json!({"kind": kinds[at(i + 1) % kinds.len()]}),
    };
    let mm = ["1mm", "0.2mm", "0mm", "20mm", "-1mm", "wide"][at(6) % 6];
    let other = json!({"part": (["U1", "R1", "R*", "nope"][at(7) % 4])});
    let edge = ["left", "right", "top", "bottom"][at(7) % 4];
    let least = ["min", "max"][at(8) % 2];
    let require = match at(5) % 12 {
        0 => json!({"distance": {"of": other, least: mm, "by": (["edge", "centre"][at(9) % 2])}}),
        1 => json!({"rotation": [(at(7) % 9) * 45, (at(8) % 9) * 45]}),
        2 => json!({"on_side": (["top", "bottom"][at(7) % 2])}),
        3 => json!({"on_side": {"same_as": other}}),
        4 => {
            json!({"lined_up": {"with": other, "axis": (["x", "y"][at(8) % 2]), "within": mm}})
        }
        5 => json!({"board_edge": {least: mm, "edge": edge}}),
        6 => json!({"on_layers": [(["top", "in1", "in7"][at(7) % 3])]}),
        7 => json!({"vias": {"max": at(7) % 4, "per": (["net", "connection"][at(8) % 2])}}),
        8 => json!({"length_ratio": {"max": 900 + 100 * (at(7) % 20)}}),
        9 => json!({"corners": {"max": at(7) % 6}}),
        10 => json!({"reads": [edge]}),
        _ => json!({"text_height": {least: mm}}),
    };
    let mut select = vec![json!({"kind": kinds[at(0) % kinds.len()]})];
    if at(1) % 2 == 0 {
        select.push(term(2));
    }
    if at(1) % 3 == 0 {
        select.push(json!({"not": term(3)}));
    }
    json!({
        "id": "drawn",
        "what": "drawn",
        "severity": (["off", "warning", "error"][at(10) % 3]),
        "weight": at(11) % 100,
        "mandatory": at(4) % 4 == 0,
        "select": {"all": select},
        "require": require,
    })
}

type Checked = (
    Project,
    crate::board::load::BoardFiles,
    crate::board::drc::BoardCheck,
);

/// The buck's committed CLI fixture, checked once.
fn buck() -> Option<&'static Checked> {
    static CHECKED: OnceLock<Option<Checked>> = OnceLock::new();
    CHECKED
        .get_or_init(|| {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/cli-fixtures/buck-board/board");
            let p = Project::load(&dir).ok()?;
            let b = p.boards.values().next()?.clone();
            let c = crate::board::drc::check(&p, &b).ok()?;
            Some((p, b, c))
        })
        .as_ref()
}

/// A board rule's findings on the buck.
fn board_judged(r: rule::Rule) -> String {
    let Some((p, b, c)) = buck() else {
        return "no fixture".into();
    };
    let e = super::Effective::project(r);
    match crate::board::lint::asked(p, b, c, &[&e]) {
        Ok(found) => crate::canonical::to_string(&json!(found)),
        Err(e) => format!("{:?}: {}", e.code, e.message),
    }
}

/// The canonical text of what `data` judges to: the rule's faults, or
/// its findings on the RP2040.
#[doc(hidden)]
pub fn rule_bytes(data: &[u8]) -> String {
    let v = std::str::from_utf8(data)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| match data.split_first() {
            // A board's (ryueda 16.I); any other first byte is a sheet's,
            // so older inputs read as they did.
            Some((0xff, rest)) => board_rule(rest),
            _ => drawn(data),
        });
    let r: rule::Rule = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return format!("unread: {e}"),
    };
    let faults = rule::judge(&r);
    if !faults.is_empty() {
        return faults
            .iter()
            .map(|f| format!("{} {}", f.pointer, f.message))
            .collect::<Vec<_>>()
            .join("\n");
    }
    if r.board() {
        return board_judged(r);
    }
    let Some((p, b, laid, nl)) = rp2040() else {
        return "no fixture".into();
    };
    let mut l = Layers::default();
    l.rules.push(super::Effective::project(r));
    let found = super::judge_block(p, b, laid, nl, &l);
    let (_, lint) = crate::schem::lint(laid, &crate::lint::prefs(p));
    let scores = super::scored(lint, &found);
    let text = json!({"found": found, "scores": scores.iter().map(|s| (s.score, s.penalty)).collect::<Vec<_>>()});
    crate::canonical::to_string(&text)
}
