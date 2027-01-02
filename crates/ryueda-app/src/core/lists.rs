//! The lists beside the canvas (design 519, The window): Properties,
//! Findings, Instructions and Activity, from `component.show`,
//! `libcomp.show`, `net.show`, `lint.get`, `erc`, `check`,
//! `layout.instructions` and `activity.log`. Read-only: the window
//! writes nothing but undo and redo.

use crate::core::activity::{can_redo, can_undo};
use crate::core::scene::Finding as SheetFinding;
use ryu_app::icon::{Icon, glyphs::Glyph};
use ryu_app::people::strings;
use serde_json::Value;
use std::collections::BTreeMap;

fn s(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What Properties asks about for a reference of a kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// `component.show` (and `libcomp.show`): `<block>/<component>`.
    Component(String),
    /// `net.show`: `<block>/<net>`.
    Net(String),
    /// A harness (plan 18.C), `<block>/harness:<id>`, and the member a
    /// reference to one names: the scene lists its members.
    Harness {
        harness: String,
        member: Option<String>,
    },
    /// Nothing more than the reference and the instructions naming it.
    Other,
}

/// The icon of a kind of thing on a sheet or a board (ryucad 59.B).
fn kind_icon(kind: &str) -> Option<Icon> {
    Some(Icon::Glyph(match kind {
        "component" | "pin" => Glyph::SchematicComponent,
        "part" | "pad" => Glyph::Footprint,
        "net" | "bus" | "label" | "port" | "rail" | "harness" => Glyph::Net,
        "track" | "via" => Glyph::Track,
        _ => return None,
    }))
}

/// The subject of `reference`, an owner of `kind` (or `pin`).
pub fn subject(reference: &str, kind: &str) -> Subject {
    let (block, rest) = reference.split_once('/').unwrap_or((reference, ""));
    match kind {
        "pin" => Subject::Component(format!(
            "{block}/{}",
            rest.split('/').next().unwrap_or(rest)
        )),
        "component" => Subject::Component(reference.to_owned()),
        "net" | "bus" => Subject::Net(reference.to_owned()),
        "harness" => {
            let (h, member) = match rest
                .strip_prefix("harness:")
                .and_then(|r| r.split_once('/'))
            {
                Some((id, leaf)) => (format!("{block}/harness:{id}"), Some(leaf.to_owned())),
                None => (
                    reference.strip_suffix("#1").unwrap_or(reference).to_owned(),
                    None,
                ),
            };
            Subject::Harness { harness: h, member }
        }
        "label" => rest
            .strip_prefix("label:")
            .and_then(|r| r.rsplit_once('@'))
            .map_or(Subject::Other, |(net, _)| {
                Subject::Net(format!("{block}/{net}"))
            }),
        _ => Subject::Other,
    }
}

/// The `libcomp.show` argument for a component's `of`: its ID in this
/// project's library, else `lib/<alias>/libcomp/<id>`.
pub fn libcomp_of(component: &Value) -> Option<String> {
    let of = &component["component"]["of"];
    let id = of["id"].as_str()?;
    Some(match of["lib"].as_str() {
        Some(lib) if lib != "self" => format!("lib/{lib}/libcomp/{id}"),
        _ => id.to_owned(),
    })
}

/// The Properties tile's contents for one reference.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Properties {
    pub reference: String,
    /// What people call it, when the scene names it (#1218).
    pub title: Option<String>,
    pub rows: Vec<(String, String)>,
    /// A component's pins and their nets, or a net's pins.
    pub pins: Vec<(String, String)>,
    /// The texts of the block's instructions that name it.
    pub naming: Vec<String>,
    /// A harness's members (plan 18.C), each a reference to highlight.
    pub members: Vec<(String, String)>,
    /// A component's datasheet links, title and URL, the maker's first
    /// (ryueda 19.E).
    pub links: Vec<(String, String)>,
}

impl Properties {
    pub fn new(reference: &str) -> Properties {
        Properties {
            reference: reference.to_owned(),
            ..Default::default()
        }
    }

    /// The icon of what is selected, by its kind.
    pub fn icon(&self) -> Option<Icon> {
        let (_, kind) = self.rows.iter().find(|(k, _)| k == "Kind")?;
        kind_icon(kind)
    }

    fn row(&mut self, k: &str, v: &Value) {
        let t = s(v);
        if !t.is_empty() {
            self.rows.push((k.to_owned(), t));
        }
    }

    /// A board's net by its name from the answer's `nets` (#1587), with
    /// its ID beside it when they differ.
    fn net_row(&mut self, answer: &Value, id: &Value) {
        let id = s(id);
        if !id.is_empty() {
            let names = crate::core::board::names(&answer["nets"]);
            self.rows
                .push(("Net".into(), crate::core::board::net_label(&names, &id)));
        }
    }

    /// `component.show`.
    pub fn component(&mut self, v: &Value) {
        let c = &v["component"];
        self.row("Designator", &c["refdes"]);
        self.row("Value", &c["value"]);
        self.row("Library part", &c["of"]["id"]);
        self.row("Footprint", &c["footprint"]);
        for (k, x) in c["parameters"].as_object().into_iter().flatten() {
            self.row(k, x);
        }
        // Each pin's node by name (#1218), else its reference.
        let names = &v["connection_names"];
        self.pins = v["connections"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(pin, net)| {
                let shown = names.get(pin).map_or_else(|| s(net), s);
                (pin.clone(), shown)
            })
            .collect();
    }

    /// `libcomp.show` of the component's library part.
    pub fn libcomp(&mut self, v: &Value) {
        let l = &v["libcomp"];
        self.links = crate::core::library::datasheets(v)
            .into_iter()
            .map(|(t, u)| (t.to_owned(), u))
            .collect();
        self.row("Manufacturer", &l["manufacturer"]);
        self.row("MPN", &l["mpn"]);
        let offers: Vec<String> = l["offers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| format!("{} {}", s(&o["supplier"]), s(&o["sku"])))
            .collect();
        if !offers.is_empty() {
            self.rows.push(("Offers".into(), offers.join(", ")));
        }
    }

    /// `net.show`.
    pub fn net(&mut self, v: &Value) {
        let n = &v["net"];
        self.row("Name", &n["name"]);
        self.row("Class", &n["class"]);
        for k in ["voltage", "current", "impedance"] {
            self.row(k, &n[k]);
        }
        // Its level and how it was found (ryueda 18.E); one per distinct
        // level its occurrences give.
        let levels: Vec<&Value> = match (&v["level"], v["levels"].as_array()) {
            (l, _) if l.is_object() => vec![l],
            (_, Some(list)) => list.iter().collect(),
            _ => Vec::new(),
        };
        for l in levels {
            self.rows.push((
                "Level".to_owned(),
                format!("{} ({})", s(&l["text"]), s(&l["from"])),
            ));
        }
        // Instance ports by name (#1105), else the references.
        let names = strings(&v["pin_names"]);
        self.pins = strings(&v["pins"])
            .into_iter()
            .enumerate()
            .map(|(i, r)| (names.get(i).cloned().unwrap_or(r), String::new()))
            .collect();
    }

    /// `board.show {pads, pours, tracks, vias}` for a board owner: a
    /// part's side, rotation, group and constraints (each held unless an
    /// unwaived finding says it isn't), a pad's net and part, a track's
    /// net, layer and width, a via's net, span, drill and pad, a pour's
    /// net, layer, priority and islands removed. One the answer doesn't
    /// list (a file that doesn't read) shows what the scene's `owner`
    /// says.
    pub fn board_owner(
        &mut self,
        v: &Value,
        owner: Option<&crate::core::board::Owner>,
        findings: &[crate::core::board::Finding],
    ) {
        let r = self.reference.clone();
        let board = s(&v["reference"]);
        let board = board.strip_prefix("board/").unwrap_or(&board).to_owned();
        let kind = owner.map_or_else(|| board_kind(&r), |o| o.kind.as_str());
        let copper = || -> Vec<String> {
            owner
                .map(|o| {
                    o.layers
                        .keys()
                        .filter(|l| l.starts_with("copper."))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        };
        let listed = |list: &str| {
            v[list]
                .as_array()
                .into_iter()
                .flatten()
                .find(|t| t["reference"].as_str() == Some(&r) && t["error"].is_null())
        };
        match kind {
            "part" => {
                let local = r.split_once(':').map_or(r.as_str(), |(_, l)| l);
                let Some(o) = v["occurrences"].as_array().into_iter().flatten().find(|o| {
                    o["refdes"].as_str() == Some(local) || o["reference"].as_str() == Some(local)
                }) else {
                    return;
                };
                self.row("Value", &o["value"]);
                self.row("Footprint", &o["footprint"]);
                let pl = &o["placement"];
                if pl.is_null() {
                    self.rows.push(("Placed".into(), "no".into()));
                    return;
                }
                let side = pl["side"].as_str().unwrap_or("top").to_owned();
                self.rows.push(("Side".into(), side));
                if let Some(m) = pl["rotation_mdeg"].as_i64() {
                    self.rows
                        .push(("Rotation".into(), format!("{}°", exact(m, 3))));
                }
                self.row("Group", &pl["group"]);
                for c in pl["constraints"].as_array().into_iter().flatten() {
                    let (words, other) = constraint(&board, c);
                    let unmet = findings.iter().any(|f| {
                        !f.waived
                            && f.code == "placement_constraint_unmet"
                            && f.refs.first() == Some(&r)
                            && f.refs.get(1) == Some(&other)
                    });
                    let state = if unmet { "unmet" } else { "holds" };
                    self.rows
                        .push(("Constraint".into(), format!("{words}: {state}")));
                }
            }
            "pad" => {
                if let Some(p) = v["pads"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["reference"].as_str() == Some(&r))
                {
                    self.net_row(v, &p["net"]);
                    self.row("Number", &p["number"]);
                } else if let Some(n) = owner.and_then(|o| o.net.clone()) {
                    self.net_row(v, &Value::from(n));
                }
                if let Some((part, _)) = r.rsplit_once('/') {
                    self.rows.push(("Part".into(), part.to_owned()));
                }
            }
            "track" if let Some(t) = listed("tracks") => {
                self.net_row(v, &t["net"]);
                self.row("Layer", &t["layer"]);
                if let Some(w) = t["width_nm"].as_i64() {
                    self.rows.push(("Width".into(), mm(w)));
                }
            }
            "via" if let Some(t) = listed("vias") => {
                self.net_row(v, &t["net"]);
                self.rows.push((
                    "Span".into(),
                    format!("{} to {}", s(&t["from"]), s(&t["to"])),
                ));
                for (k, f) in [("Drill", "drill_nm"), ("Pad", "diameter_nm")] {
                    if let Some(n) = t[f].as_i64() {
                        self.rows.push((k.into(), mm(n)));
                    }
                }
            }
            "track" => {
                if let Some(n) = owner.and_then(|o| o.net.clone()) {
                    self.net_row(v, &Value::from(n));
                }
                let layers = copper();
                if !layers.is_empty() {
                    self.rows.push(("Layer".into(), layers.join(", ")));
                }
            }
            "via" => {
                if let Some(n) = owner.and_then(|o| o.net.clone()) {
                    self.net_row(v, &Value::from(n));
                }
                // Copper layers by name: the span's ends are the first
                // and last in the board's own order (`copper` lists it).
                let layers = copper();
                let order = strings(&v["copper"]);
                let mut on: Vec<&String> = layers.iter().collect();
                on.sort_by_key(|l| order.iter().position(|o| o == *l).unwrap_or(usize::MAX));
                if let (Some(a), Some(b)) = (on.first(), on.last()) {
                    self.rows.push(("Span".into(), format!("{a} to {b}")));
                }
            }
            "pour" => {
                let id = r.split('#').next().unwrap_or(&r);
                if let Some(p) = v["pours"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["reference"].as_str() == Some(id))
                {
                    self.net_row(v, &p["net"]);
                    self.row("Layer", &p["layer"]);
                    self.row("Priority", &p["priority"]);
                    self.row("Islands removed", &p["islands_removed"]);
                }
            }
            "net" => {
                let Some(net) = crate::core::board::net_of(&r) else {
                    return;
                };
                self.net_row(v, &Value::from(net));
                if let Some(pads) = v["pads"].as_array() {
                    let n = pads
                        .iter()
                        .filter(|p| p["net"].as_str() == Some(net))
                        .count();
                    self.rows.push(("Pads".into(), n.to_string()));
                }
            }
            _ => {
                if let Some(n) = owner.and_then(|o| o.net.clone()) {
                    self.net_row(v, &Value::from(n));
                }
            }
        }
    }

    /// `board.measure` of the two board owners selected: the closest
    /// distance, the clearance the pair needs and the rule it comes from.
    pub fn measured(&mut self, other: &str, v: &Value) {
        let c = &v["closest"];
        self.rows.push(("Measured to".into(), other.to_owned()));
        if let Some(d) = c["distance_nm"].as_i64() {
            self.rows.push(("Distance".into(), mm(d)));
        }
        if let Some(n) = c["clearance"]["value"].as_i64() {
            self.rows.push(("Clearance".into(), mm(n)));
        }
        self.row("Rule", &c["clearance"]["source"]);
        if c["under"] == true {
            self.rows.push(("Under clearance".into(), "yes".into()));
        }
    }

    /// `layout.instructions` of its block: those naming it.
    pub fn instructions(&mut self, v: &Value) {
        let me = self.reference.clone();
        self.naming = v["instructions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|i| {
                strings(&i["refs"])
                    .iter()
                    .any(|r| *r == me || me.starts_with(&format!("{r}/")))
            })
            .map(|i| s(&i["text"]))
            .collect();
    }
}

/// Nanometres as millimetres, exactly, trailing zeros dropped: `4 mm`,
/// `0.2 mm`.
pub fn mm(nm: i64) -> String {
    format!("{} mm", exact(nm, 6))
}

/// `n` over `10^digits`, exactly, trailing zeros dropped.
fn exact(n: i64, digits: u32) -> String {
    let per = 10u64.pow(digits);
    let sign = if n < 0 { "-" } else { "" };
    let a = n.unsigned_abs();
    let (whole, frac) = (a / per, a % per);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let f = format!("{frac:0w$}", w = digits as usize);
    format!("{sign}{whole}.{}", f.trim_end_matches('0'))
}

/// What kind of board owner a reference names, by its shape:
/// `b:track/t1`, `b:via/v1`, `b:pour/p1#0`, `b:R1/1` (a pad), `b:R1`.
pub fn board_kind(reference: &str) -> &'static str {
    let rest = reference.split_once(':').map_or(reference, |(_, r)| r);
    if rest.starts_with("net:") {
        return "net";
    }
    for k in ["track", "via", "hole", "pour", "drawing", "keepout"] {
        if rest.starts_with(&format!("{k}/")) {
            return k;
        }
    }
    match rest {
        "outline" => "outline",
        r if r.contains('/') => "pad",
        _ => "part",
    }
}

/// A placement constraint as words, and the other reference a
/// `placement_constraint_unmet` finding names beside its part.
fn constraint(board: &str, c: &Value) -> (String, String) {
    let within = c["within_nm"].as_i64().map(mm).unwrap_or_default();
    if let Some(near) = c["near"].as_str() {
        let other = if near.contains(':') {
            near.to_owned()
        } else {
            format!("{board}:{near}")
        };
        (format!("within {within} of {near}"), other)
    } else if let Some(edge) = c["edge"].as_str() {
        (
            format!("within {within} of the {edge} edge"),
            format!("{board}:edge/{edge}"),
        )
    } else {
        let side = s(&c["side"]);
        (format!("on the {side}"), format!("{board}:side/{side}"))
    }
}

/// One finding of any source, as the Findings tile lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    /// `lint`, `erc` or `check`.
    pub source: &'static str,
    pub code: String,
    pub severity: String,
    pub message: String,
    pub refs: Vec<String>,
    pub what: String,
    pub why: String,
    pub fix: String,
    /// A user rule's finding (ryueda 18.D): its full ID, which the Lint
    /// rules tile lists it by.
    pub rule: Option<String>,
}

#[derive(Debug, Default)]
pub struct Findings {
    rules: BTreeMap<String, (String, String, String)>,
    lint: Vec<SheetFinding>,
    erc: Vec<Finding>,
    check: Vec<Finding>,
}

fn of_json(source: &'static str, f: &Value) -> Finding {
    Finding {
        source,
        code: s(&f["code"]),
        severity: s(&f["severity"]),
        message: s(&f["message"]),
        refs: strings(&f["refs"]),
        rule: f["details"]["rule"].as_str().map(str::to_owned),
        ..Default::default()
    }
}

/// Every object holding a `code` and a `message` under `v`, depth first.
fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) if m.contains_key("code") && m.contains_key("message") => out.push(v),
        Value::Object(m) => m.values().for_each(|x| walk(x, out)),
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}

impl Findings {
    /// `lint.get`: every rule's what, why and fix.
    pub fn rules(&mut self, v: &Value) {
        for r in v["rules"].as_array().into_iter().flatten() {
            self.rules
                .insert(s(&r["code"]), (s(&r["what"]), s(&r["why"]), s(&r["fix"])));
        }
    }

    /// The shown sheet's lint, from its scene.
    pub fn sheet(&mut self, found: &[SheetFinding]) {
        self.lint = found.to_vec();
    }

    /// `erc`: every design's findings and the project's, waived ones left
    /// out.
    pub fn erc(&mut self, v: &Value) {
        let mut out = Vec::new();
        for d in v["designs"].as_array().into_iter().flatten() {
            for f in d["findings"].as_array().into_iter().flatten() {
                if f["waived"].is_null() {
                    out.push(of_json("erc", f));
                }
            }
        }
        for f in v["findings"].as_array().into_iter().flatten() {
            out.push(of_json("erc", f));
        }
        self.erc = out;
    }

    /// `check`: its files' faults and supply findings. ERC's are the ERC
    /// list's.
    pub fn check(&mut self, v: &Value) {
        let mut v = v.clone();
        // A board's lint is listed with the board (ryueda 16.H), current
        // with its scene.
        for b in v["boards"].as_array_mut().into_iter().flatten() {
            if let Some(b) = b.as_object_mut() {
                b.remove("lint");
            }
        }
        let v = &v;
        let mut found = Vec::new();
        if let Some(m) = v.as_object() {
            for (k, x) in m {
                if k != "erc" && k != "designs" {
                    walk(x, &mut found);
                }
            }
        }
        self.check = found.into_iter().map(|f| of_json("check", f)).collect();
    }

    /// Lint, then ERC, then check, each with its rule's words where known.
    pub fn all(&self) -> Vec<Finding> {
        (0..self.len()).filter_map(|i| self.get(i)).collect()
    }

    pub fn len(&self) -> usize {
        self.lint.len() + self.erc.len() + self.check.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `i`th of [`Self::all`], alone: a list asks only those it shows.
    pub fn get(&self, i: usize) -> Option<Finding> {
        let lint = |f: &SheetFinding| {
            let (what, why, fix) = f.words.clone().unwrap_or_default();
            Finding {
                source: "lint",
                code: f.code.clone(),
                severity: f.severity.clone(),
                message: f.message.clone(),
                refs: f.refs.clone(),
                what,
                why,
                fix,
                rule: f.rule.clone(),
            }
        };
        let (l, e) = (self.lint.len(), self.erc.len());
        let mut f = if i < l {
            lint(&self.lint[i])
        } else if i < l + e {
            self.erc[i - l].clone()
        } else {
            self.check.get(i - l - e)?.clone()
        };
        if let Some((what, why, fix)) = self.rules.get(&f.code) {
            (f.what, f.why, f.fix) = (what.clone(), why.clone(), fix.clone());
        }
        Some(f)
    }
}

/// The lint rule that found `f`: a mandatory one's (which is DRC's error)
/// or a user rule's by its full ID, else `f`'s own code.
pub fn lint_rule_of(f: &crate::core::board::Finding) -> &str {
    (f.rule.as_ref())
        .and_then(Value::as_str)
        .filter(|_| matches!(f.code.as_str(), "lint_rule" | "lint_mandatory"))
        .unwrap_or(&f.code)
}

/// The what, why and fix of the lint rule that found `f`: a built-in one's
/// words, or a user rule's own from `rules`; none for DRC's.
pub fn board_words<'a>(
    f: &crate::core::board::Finding,
    rules: &'a crate::core::lintrules::LintRules,
) -> Option<[&'a str; 3]> {
    let of = lint_rule_of(f);
    match ryueda::board::lint::rule(of) {
        Some(r) => Some([r.rule.what, r.rule.why, r.rule.fix]),
        None => rules.words(of),
    }
}

/// The Findings tab's group of the shown board: its title and how many
/// rows it has ([`board_row`]).
pub fn board_group(b: &crate::core::board::Board) -> (String, usize) {
    let name = if b.name.is_empty() { &b.id } else { &b.name };
    let lint = b.lint.as_ref().map_or(0, |l| l.findings.len());
    (format!("Board {name}"), b.findings.len() + lint)
}

/// The `i`th finding of a board's group: its DRC's, then its lint's.
pub fn board_finding(
    b: &crate::core::board::Board,
    i: usize,
) -> Option<&crate::core::board::Finding> {
    let lint = b.lint.as_ref().map_or(&[][..], |l| &l.findings[..]);
    (b.findings.get(i)).or_else(|| lint.get(i.checked_sub(b.findings.len())?))
}

/// The `i`th row of a board's group: its finding with the words it leads
/// with (severity, code, and "waived"), its DRC's, a mandatory lint rule's
/// among them by its rule's name, and then its lint's, which lead with
/// `lint`.
pub fn board_row(
    b: &crate::core::board::Board,
    i: usize,
) -> Option<(String, crate::core::board::Finding)> {
    if let Some(f) = b.findings.get(i) {
        let mut head = format!("{} {}", f.severity, lint_rule_of(f));
        if f.code == "lint_mandatory" {
            head.push_str(" mandatory");
        }
        if f.waived {
            head.push_str(" waived");
        }
        return Some((head, f.clone()));
    }
    let f = b.lint.as_ref()?.findings.get(i - b.findings.len())?;
    Some((
        format!("lint {} {}", f.severity, lint_rule_of(f)),
        f.clone(),
    ))
}

/// A lasting instruction as the Instructions tile lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Instruction {
    pub id: String,
    pub text: String,
    pub state: String,
    pub why: Option<String>,
    pub refs: Vec<String>,
}

impl Instruction {
    /// `held`, `pulled` or `not held`.
    pub fn state_text(&self) -> &str {
        match self.state.as_str() {
            "not_held" => "not held",
            s => s,
        }
    }
}

/// `layout.instructions`.
pub fn instructions(v: &Value) -> Vec<Instruction> {
    v["instructions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| Instruction {
            id: s(&i["id"]),
            text: s(&i["text"]),
            state: s(&i["state"]),
            why: i["why"].as_str().map(str::to_owned),
            refs: strings(&i["refs"]),
        })
        .collect()
}

/// One activity entry as the tile lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    /// The request it logged (`merge.resolve`).
    pub method: String,
    /// `agent edited`.
    pub text: String,
    pub undo: bool,
    pub redo: bool,
}

/// `activity.log`, newest first.
pub fn activity(v: &Value) -> Vec<Entry> {
    use ryu_app::toast::Words;
    let mut out: Vec<Entry> = v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| Entry {
            seq: e["seq"].as_u64().unwrap_or(0),
            method: e["method"].as_str().unwrap_or_default().to_owned(),
            text: format!(
                "{} {}",
                e["participant"]["name"].as_str().unwrap_or("outside"),
                crate::core::product::Eda::verb(e["method"].as_str().unwrap_or(""), &e["kind"])
            ),
            undo: can_undo(e),
            redo: can_redo(e),
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.seq));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// #1218: a component's connections in Properties name what each pin
    /// meets; an older daemon's answer falls back to the references.
    /// Every kind a sheet's scene gives (`ryueda::scene`'s `kind_of`), a
    /// pin, and every one [`board_kind`] does.
    #[test]
    fn what_is_selected_has_its_kind_s_icon() {
        let mut p = Properties::new("div/r1");
        assert_eq!(p.icon(), None);
        p.rows.push(("Kind".into(), "component".into()));
        assert_eq!(p.icon().unwrap().name(), "schematic-component");
        for (kinds, icon) in [
            ("component pin", Some("schematic-component")),
            ("part pad", Some("footprint")),
            ("net bus label port rail harness", Some("net")),
            ("track via", Some("track")),
            (
                "instance region note hole pour drawing keepout outline",
                None,
            ),
        ] {
            for kind in kinds.split(' ') {
                assert_eq!(kind_icon(kind).map(Icon::name), icon, "{kind}");
            }
        }
    }

    #[test]
    fn a_components_pins_are_named() {
        let mut p = Properties::new("div/r1");
        p.component(&json!({
            "component": {"refdes": "R1_A"},
            "connections": {"1": "div/port:j4342swxl2", "2": "div/port:pokia74r6m"},
            "connection_names": {"1": "port IN", "2": "port OUT"}
        }));
        assert_eq!(
            p.pins,
            [
                ("1".to_owned(), "port IN".to_owned()),
                ("2".to_owned(), "port OUT".to_owned())
            ]
        );
        let mut old = Properties::new("div/r1");
        old.component(&json!({"component": {}, "connections": {"1": "div/port:j4342swxl2"}}));
        assert_eq!(
            old.pins,
            [("1".to_owned(), "div/port:j4342swxl2".to_owned())]
        );
    }

    /// ryueda 18.E: a net's level is a row, with how it was found.
    #[test]
    fn a_nets_level_is_a_row() {
        let mut p = Properties::new("mitayi/gpio25");
        p.net(&json!({
            "net": {"name": "GPIO25"},
            "level": {"text": "3.3 V", "volts": 3.3, "from": "supply U3 (+3V3, its highest)"}
        }));
        assert!(
            p.rows.contains(&(
                "Level".to_owned(),
                "3.3 V (supply U3 (+3V3, its highest))".to_owned()
            )),
            "{:?}",
            p.rows
        );
    }

    /// #1105: Properties lists a port by its name.
    #[test]
    fn properties_name_ports_by_name() {
        let mut p = Properties::default();
        p.net(&json!({
            "net": {"name": "SENSE_LOW"},
            "pins": ["top/r8/1", "top/b/ivdzdac4ry"],
            "pin_names": ["top/r8/1", "top/b/OUT"]
        }));
        assert!(p.pins.iter().any(|(n, _)| n == "top/b/OUT"), "{:?}", p.pins);
        assert!(!p.pins.iter().any(|(n, _)| n.contains("ivdzdac4ry")));
        // An older daemon's answer, without pin_names: the references.
        p.net(&json!({"net": {"name": "X"}, "pins": ["top/b/ivdzdac4ry"]}));
        assert_eq!(p.pins, [("top/b/ivdzdac4ry".to_owned(), String::new())]);
    }

    #[test]
    fn what_properties_ask_and_show() {
        assert_eq!(
            subject("top/r1/2", "pin"),
            Subject::Component("top/r1".into())
        );
        assert_eq!(
            subject("top/r1", "component"),
            Subject::Component("top/r1".into())
        );
        assert_eq!(
            subject("top/label:sda@r1/1", "label"),
            Subject::Net("top/sda".into())
        );
        assert_eq!(subject("top/sda", "net"), Subject::Net("top/sda".into()));
        assert_eq!(
            subject("top/harness:io/SPI.SCK", "harness"),
            Subject::Harness {
                harness: "top/harness:io".into(),
                member: Some("SPI.SCK".into())
            }
        );
        assert_eq!(
            subject("top/harness:io#1", "harness"),
            Subject::Harness {
                harness: "top/harness:io".into(),
                member: None
            }
        );
        assert_eq!(subject("top/region:power", "region"), Subject::Other);
        let mut p = Properties::new("top/r1");
        p.component(&json!({"reference": "top/r1", "component": {"of": {"id": "r_100k"}, "refdes": "R1", "value": "100k",
            "parameters": {"tolerance": "1%"}}, "connections": {"1": "sda", "2": "rail:v3v3"}}));
        p.libcomp(
            &json!({"libcomp": {"manufacturer": "Yageo", "mpn": "RC0402FR-07100KL",
            "offers": [{"supplier": "LCSC", "sku": "C1"}]}}),
        );
        p.instructions(&json!({"instructions": [
            {"id": "i1", "text": "beside R1 J1 right", "state": "held", "refs": ["top/j1", "top/r1"]},
            {"id": "i2", "text": "net SDA label", "state": "held", "refs": ["top/sda"]}]}));
        let rows: Vec<(&str, &str)> = p
            .rows
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert!(rows.contains(&("Designator", "R1")));
        assert!(rows.contains(&("Value", "100k")));
        assert!(rows.contains(&("tolerance", "1%")));
        assert!(rows.contains(&("MPN", "RC0402FR-07100KL")));
        assert!(rows.contains(&("Offers", "LCSC C1")));
        assert_eq!(
            p.pins,
            [
                ("1".to_owned(), "sda".to_owned()),
                ("2".to_owned(), "rail:v3v3".to_owned())
            ]
        );
        assert_eq!(p.naming, ["beside R1 J1 right"]);
        assert_eq!(
            libcomp_of(&json!({"component": {"of": {"id": "r_100k"}}})).as_deref(),
            Some("r_100k")
        );
        assert_eq!(
            libcomp_of(&json!({"component": {"of": {"lib": "parts", "id": "x"}}})).as_deref(),
            Some("lib/parts/libcomp/x")
        );
    }

    /// A user rule's finding (ryueda 18.D) names its rule and carries its
    /// own words; check's `lint_rule` names it by its details.
    #[test]
    fn a_rule_finding_names_its_rule() {
        let mut f = Findings::default();
        f.sheet(&[crate::core::scene::Finding {
            code: "user_caps".into(),
            severity: "warning".into(),
            message: "m".into(),
            refs: vec!["sda".into()],
            rule: Some("project:caps".into()),
            words: Some(("W".into(), "Y".into(), "F".into())),
        }]);
        f.check(&json!({"schematic": [{"code": "lint_rule", "message": "m",
            "details": {"rule": "org:upper"}}]}));
        let all = f.all();
        assert_eq!(all[0].rule.as_deref(), Some("project:caps"));
        assert_eq!((all[0].what.as_str(), all[0].fix.as_str()), ("W", "F"));
        assert_eq!(all[1].rule.as_deref(), Some("org:upper"));
    }

    #[test]
    fn findings_from_lint_erc_and_check_with_their_rules() {
        let mut f = Findings::default();
        f.rules(&json!({"rules": [{"code": "sch_crossing", "what": "W", "why": "Y", "fix": "F"}]}));
        f.sheet(&[crate::core::scene::Finding {
            code: "sch_crossing".into(),
            severity: "warning".into(),
            message: "m".into(),
            refs: vec!["top/r1".into()],
            rule: None,
            words: None,
        }]);
        f.erc(&json!({"designs": [{"design": "d", "findings": [
            {"code": "net_single_pin", "severity": "error", "message": "one pin", "refs": ["top/sda"], "waived": null},
            {"code": "x", "severity": "warning", "message": "waived", "refs": [], "waived": {"reason": "ok"}}]}],
            "findings": [{"code": "waiver_unused", "severity": "warning", "message": "w", "refs": ["waiver/w1"]}]}));
        f.check(&json!({"files": [{"faults": [{"code": "format_too_new", "message": "newer", "refs": ["blocks/top/block.json"]}]}],
            "erc": {"ignored": true}}));
        let all = f.all();
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(all[0].source, "lint");
        assert_eq!(
            (
                all[0].what.as_str(),
                all[0].why.as_str(),
                all[0].fix.as_str()
            ),
            ("W", "Y", "F")
        );
        assert_eq!(all[1].source, "erc");
        assert_eq!(all[1].refs, ["top/sda"]);
        assert_eq!(all[3].source, "check");
        assert_eq!(all[3].code, "format_too_new");
    }

    #[test]
    fn instructions_and_activity() {
        let i = instructions(&json!({"instructions": [
            {"id": "i1", "text": "near R1 U1", "holds": false, "state": "pulled", "why": "3.2 mm left; U2 in the way", "refs": ["top/r1"]}]}));
        assert_eq!(i[0].state_text(), "pulled");
        assert_eq!(i[0].why.as_deref(), Some("3.2 mm left; U2 in the way"));
        let a = activity(&json!({"entries": [
            {"seq": 1, "kind": "change", "method": "component.edit", "participant": {"name": "agent"}, "undone_by": null},
            {"seq": 2, "kind": "undo", "method": "component.edit", "participant": {"name": "Dana"}, "undone_by": null}]}));
        assert_eq!(a[0].seq, 2, "newest first");
        assert!(a[0].redo && !a[0].undo);
        assert!(a[1].undo && !a[1].redo);
        assert_eq!(a[1].text, "agent edited");
    }

    #[test]
    fn a_resolve_is_an_entry_with_its_method() {
        let v = json!({"entries": [
            {"seq": 4, "method": "merge.resolve", "kind": "change", "undone_by": null,
             "participant": {"name": "Dana"}},
            {"seq": 3, "method": "component.edit", "kind": "change", "undone_by": null,
             "participant": {"name": "agent"}}
        ]});
        let list = activity(&v);
        assert_eq!(list[0].method, "merge.resolve");
        assert_eq!(list[0].text, "Dana settled");
        assert!(list[0].undo);
    }

    #[test]
    fn board_findings_and_owners_in_words() {
        assert_eq!(mm(4_000_000), "4 mm");
        assert_eq!(mm(200_000), "0.2 mm");
        assert_eq!(mm(-1_250_000), "-1.25 mm");
        assert_eq!(board_kind("b:R1"), "part");
        assert_eq!(board_kind("b:R1/1"), "pad");
        assert_eq!(board_kind("b:track/t1"), "track");
        assert_eq!(board_kind("b:pour/p1#0"), "pour");
        assert_eq!(board_kind("b:net:rail:gnd"), "net");
        assert_eq!(board_kind("b:net:s1/sda"), "net");
        // A net picked on the board: its name and how many pads it has.
        let mut p = Properties::new("b:net:rail:gnd");
        p.board_owner(
            &json!({"reference": "board/b", "pads": [
                {"reference": "b:R1/1", "net": "rail:gnd"},
                {"reference": "b:R1/2", "net": "vin"},
                {"reference": "b:C1/2", "net": "rail:gnd"}
            ]}),
            None,
            &[],
        );
        assert_eq!(
            p.rows,
            vec![
                ("Net".to_string(), "rail:gnd".to_string()),
                ("Pads".to_string(), "2".to_string())
            ]
        );
        // #1587: a rail of a random ID is shown by its name, the ID beside
        // it; a pad's net likewise.
        let names = json!({"rail:xwgs4tvwj4": "GND", "s1/sda": "s1/sda"});
        let mut p = Properties::new("b:net:rail:xwgs4tvwj4");
        p.board_owner(
            &json!({"reference": "board/b", "nets": names, "pads": [
                {"reference": "b:R1/1", "net": "rail:xwgs4tvwj4", "number": "1"},
                {"reference": "b:R1/2", "net": "s1/sda", "number": "2"}
            ]}),
            None,
            &[],
        );
        assert_eq!(
            p.rows[0],
            ("Net".to_string(), "GND (rail:xwgs4tvwj4)".to_string())
        );
        let mut p = Properties::new("b:R1/2");
        p.board_owner(
            &json!({"reference": "board/b", "nets": names, "pads": [
                {"reference": "b:R1/2", "net": "s1/sda", "number": "2"}
            ]}),
            None,
            &[],
        );
        assert_eq!(p.rows[0], ("Net".to_string(), "s1/sda".to_string()));
        let b = crate::core::board::Board {
            nets: crate::core::board::names(&names),
            ..Default::default()
        };
        assert_eq!(b.net_name("rail:xwgs4tvwj4"), "GND");
        assert_eq!(b.net_name("rail:other"), "rail:other");
        let finding = |id: &str, code: &str, refs: &[&str], waived| crate::core::board::Finding {
            id: id.into(),
            code: code.into(),
            severity: "error".into(),
            message: "m".into(),
            refs: refs.iter().map(|r| r.to_string()).collect(),
            at: None,
            waived,
            rule: None,
        };
        let b = crate::core::board::Board {
            id: "b".into(),
            name: "buck".into(),
            findings: vec![
                finding("f1", "drc_clearance", &["b:R1/1"], false),
                finding("f2", "drc_clearance", &["b:R2/1"], true),
                finding(
                    "f3",
                    "placement_constraint_unmet",
                    &["b:R1", "b:edge/left"],
                    false,
                ),
            ]
            .into(),
            ..Default::default()
        };
        let group = |b: &crate::core::board::Board| {
            let (title, n) = board_group(b);
            assert!(board_row(b, n).is_none(), "{n} rows and no more");
            let rows: Vec<_> = (0..n).map(|i| board_row(b, i).unwrap()).collect();
            (title, rows)
        };
        // Its lint after them, as `lint` with its rule's words (16.H).
        let mut linted = b.clone();
        linted.lint = Some(crate::core::board::Lint {
            score: 90,
            leaves_out: Vec::new(),
            findings: vec![finding("l1", "pcb_jog", &["b:track/t1"], false)].into(),
        });
        let (_, rows) = group(&linted);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].0, "lint error pcb_jog");
        // A user rule's leads with its name and a mandatory one's says so
        // among DRC's, both in the rule's own words (16.I).
        let mut rules = crate::core::lintrules::LintRules::default();
        rules.set(&json!({"layers": [{"layer": "project", "rules": [
            {"full": "project:passives", "what": "W", "why": "Y", "fix": "F", "of": "board"}]}]}));
        let words = |f: &crate::core::board::Finding| board_words(f, &rules);
        assert!(words(&rows[3].1).is_some_and(|w| w.iter().all(|x| !x.is_empty())));
        assert_eq!(words(&rows[0].1), None);
        let by = |id: &str, code: &str, rule: &str| crate::core::board::Finding {
            rule: Some(json!(rule)),
            ..finding(id, code, &["b:R1"], false)
        };
        let mut ruled = linted.clone();
        *ruled.findings = vec![
            by("m1", "lint_mandatory", "pcb_jog"),
            by("m2", "lint_mandatory", "project:passives"),
            by("d1", "drc_clearance", "class:power"),
        ];
        *ruled.lint.as_mut().unwrap().findings = vec![by("u1", "lint_rule", "project:passives")];
        let (_, rows) = group(&ruled);
        let heads: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            heads,
            [
                "error pcb_jog mandatory",
                "error project:passives mandatory",
                "error drc_clearance",
                "lint error project:passives"
            ]
        );
        assert_eq!(
            words(&rows[0].1),
            board_words(&linted.lint.unwrap().findings[0], &rules)
        );
        assert_eq!(words(&rows[1].1), Some(["W", "Y", "F"]));
        assert_eq!(words(&rows[2].1), None);
        assert_eq!(words(&rows[3].1), Some(["W", "Y", "F"]));
        let (title, rows) = group(&b);
        assert_eq!(title, "Board buck");
        assert_eq!(rows[0].0, "error drc_clearance");
        assert_eq!(rows[1].0, "error drc_clearance waived");
        // A part: its side, rotation, group, and each constraint held or not.
        let mut p = Properties::new("b:R1");
        p.board_owner(
            &json!({"reference": "board/b", "occurrences": [{"reference": "s1/r1", "refdes": "R1",
                "value": "10k", "placement": {"at": [0, 0], "rotation_mdeg": 90_500, "side": "bottom",
                "group": "g1", "constraints": [
                    {"edge": "left", "within_nm": 2_000_000},
                    {"near": "U1", "within_nm": 5_000_000}]}}]}),
            None,
            &b.findings,
        );
        let rows: Vec<(&str, &str)> = p
            .rows
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Value", "10k"),
                ("Side", "bottom"),
                ("Rotation", "90.5°"),
                ("Group", "g1"),
                ("Constraint", "within 2 mm of the left edge: unmet"),
                ("Constraint", "within 5 mm of U1: holds"),
            ]
        );
        let rows = |p: &Properties| -> Vec<(String, String)> { p.rows.clone() };
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        // A pour: its net, layer, priority and islands removed.
        let mut p = Properties::new("b:pour/p1#0");
        p.board_owner(
            &json!({"reference": "board/b", "pours": [{"reference": "b:pour/p1", "net": "gnd",
                "layer": "copper.top", "priority": 3, "islands_removed": 2}]}),
            None,
            &[],
        );
        assert_eq!(
            rows(&p),
            [
                pair("Net", "gnd"),
                pair("Layer", "copper.top"),
                pair("Priority", "3"),
                pair("Islands removed", "2")
            ]
        );
        // A track: its net, layer and width; a via: its net, span, drill
        // and pad.
        let answer = json!({"reference": "board/b",
            "tracks": [{"reference": "b:track/t1", "net": "sda", "layer": "copper.bottom", "width_nm": 150_000}],
            "vias": [{"reference": "b:via/v1", "net": "gnd", "from": "copper.top", "to": "copper.bottom",
                "drill_nm": 300_000, "diameter_nm": 600_000}]});
        let mut p = Properties::new("b:track/t1");
        p.board_owner(&answer, None, &[]);
        assert_eq!(
            rows(&p),
            [
                pair("Net", "sda"),
                pair("Layer", "copper.bottom"),
                pair("Width", "0.15 mm")
            ]
        );
        let mut p = Properties::new("b:via/v1");
        p.board_owner(&answer, None, &[]);
        assert_eq!(
            rows(&p),
            [
                pair("Net", "gnd"),
                pair("Span", "copper.top to copper.bottom"),
                pair("Drill", "0.3 mm"),
                pair("Pad", "0.6 mm")
            ]
        );
    }
}
