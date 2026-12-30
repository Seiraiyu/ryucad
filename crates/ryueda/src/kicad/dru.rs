//! `.kicad_dru`, KiCad's custom design rules, as ryueda's (ryueda 16.J):
//! a rule with no condition sets the board's defaults, one for a net class
//! that class's, and any other is a rule scoped by query ([`cond`]). A
//! constraint ryueda has no setting for, and a condition no query says, is
//! dropped with the rule named, never approximated. KiCad takes the last
//! rule that matches: later rules rank higher here, and what a later rule
//! for as much or more overrides is left out, and said. A rule between a
//! via and a pad with a positive physical clearance forbids vias in pads
//! (ryueda 23.C).

use super::Notes;
use super::cond::{self, Names, Scopes};
use super::sexpr::{self, Sexpr};
use crate::board::pour::Connect;
use crate::board::rules::{
    ConnectRule, LengthRule, PairRule, RuleSet, SilkTextRule, UnderParts, ViaInPad, ViaRule,
};
use crate::error::{Code, Result};
use crate::import::account::Account;
use crate::import::model::Note;
use crate::query::{Kind, Query};
use std::collections::BTreeMap;

/// The file's rules as it writes them, in its order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dru {
    /// The file's name, for the notes.
    pub source: String,
    pub rules: Vec<Custom>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Custom {
    pub name: String,
    pub condition: Option<String>,
    pub layer: Option<String>,
    pub severity: Option<String>,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Constraint {
    pub kind: String,
    /// Its bare words: `disallow`'s, `zone_connection`'s, an assertion.
    pub words: Vec<String>,
    /// `min`, `opt` and `max`, as written.
    pub values: BTreeMap<String, String>,
}

/// What a file's rules set on a board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    pub defaults: RuleSet,
    pub classes: BTreeMap<String, RuleSet>,
    /// By query, the least important first.
    pub scoped: Vec<ByQuery>,
    /// The least hole size it asks.
    pub hole_min: Option<i64>,
    /// The least annular ring it asks of the whole board.
    pub ring_min: Option<i64>,
    /// The last rule that set `via_in_pad` (ryueda 23.C), by its name,
    /// for the import's note.
    pub via_in_pad_rule: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ByQuery {
    pub name: String,
    pub scope: Query,
    pub scope2: Option<Query>,
    pub set: RuleSet,
    /// Its track width is only the router's (`opt` and no `min`), which
    /// KiCad's DRC doesn't judge.
    pub wished: bool,
}

/// Reads a `.kicad_dru`.
pub fn read(text: &str, source: &str) -> Result<Dru> {
    let top = sexpr::parse(&format!("(dru {text}\n)"))?;
    let word = |n: Option<&Sexpr>| {
        n.and_then(|n| n.items().first().and_then(Sexpr::text))
            .map(str::to_owned)
    };
    let rules = top
        .children("rule")
        .map(|rule| Custom {
            name: rule.arg(0, "the rule's name").unwrap_or("").to_owned(),
            condition: word(rule.child("condition")).filter(|c| !c.trim().is_empty()),
            layer: word(rule.child("layer")),
            severity: word(rule.child("severity")),
            constraints: rule
                .children("constraint")
                .map(|c| {
                    let mut out = Constraint::default();
                    for k in c.items() {
                        match (k.head(), k.text()) {
                            (Some(h), _) => {
                                let v = k.items().first().and_then(Sexpr::text).unwrap_or("");
                                out.values.insert(h.to_owned(), v.to_owned());
                            }
                            (None, Some(t)) if out.kind.is_empty() => out.kind = t.to_owned(),
                            (None, Some(t)) => out.words.push(t.to_owned()),
                            _ => {}
                        }
                    }
                    out
                })
                .collect(),
        })
        .collect();
    Ok(Dru {
        source: source.to_owned(),
        rules,
    })
}

/// A length as KiCad's rules write them: `0.14mm`, `5.5 mil`, `0.1in`,
/// `100um`; a bare number is millimetres. `None` for anything else.
fn length(text: &str, n: &mut Notes) -> Option<i64> {
    let t = text.trim();
    let at = t
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
        .unwrap_or(t.len());
    let scale = match t[at..].trim().to_ascii_lowercase().as_str() {
        "" | "mm" => 1_000_000,
        "mil" | "mils" | "thou" => 25_400,
        "in" | "\"" => 25_400_000,
        "um" | "µm" => 1_000,
        _ => return None,
    };
    let (v, rounded) = crate::coord::exact(&t[..at], scale)?;
    if rounded {
        n.rounded.insert(t.to_owned());
    }
    Some(v)
}

/// What a constraint is here.
enum Take {
    Set {
        set: Box<RuleSet>,
        /// Which of its parts ryueda has no setting for.
        left: Vec<String>,
        wished: bool,
    },
    Hole(i64),
    Ring(i64),
    /// It asks no more than ryueda always does.
    Nothing,
    /// Not one of ryueda's: what of it.
    Drop(&'static str, String),
}

/// Where a rule applies.
struct Where<'a> {
    a: Option<Query>,
    b: Option<Query>,
    /// It names layers, which `a` holds.
    layered: bool,
    names: &'a dyn Names,
}

impl Where<'_> {
    fn everywhere(&self) -> bool {
        self.a.is_none() && self.b.is_none()
    }

    /// The parts whose courtyards alone it names.
    fn under(&self) -> Option<Query> {
        let part = |q: &Query| match q {
            Query::Touching(r) => self.names.part_of(r).map(Query::Part),
            _ => None,
        };
        if self.b.is_some() || self.layered {
            return None;
        }
        match self.a.as_ref()? {
            Query::Any(v) => v
                .iter()
                .map(part)
                .collect::<Option<Vec<_>>>()
                .map(Query::Any),
            q => part(q),
        }
    }
}

fn take(c: &Constraint, at: &Where, n: &mut Notes) -> Take {
    let mut read: BTreeMap<&str, i64> = BTreeMap::new();
    for (k, v) in &c.values {
        // A flag beside the values, `skew`'s `within_diff_pairs`.
        if !matches!(k.as_str(), "min" | "opt" | "max") {
            return Take::Drop("constraint", k.clone());
        }
        let got = if c.kind == "via_count" {
            v.trim().parse().ok()
        } else {
            length(v, n)
        };
        let Some(got) = got else {
            return Take::Drop("value", format!("{k} {v}"));
        };
        read.insert(k, got);
    }
    let [min, opt, max] = ["min", "opt", "max"].map(|k| read.get(k).copied());
    let set = |set: RuleSet, used: &[&str]| Take::Set {
        set: Box::new(set),
        left: read
            .keys()
            .filter(|k| !used.contains(k))
            .map(|k| (*k).to_owned())
            .collect(),
        wished: false,
    };
    let base = RuleSet::default;
    // The least it may be, or what KiCad aims at where it says no least.
    let (low, low_by) = if min.is_some() {
        (min, ["min"])
    } else {
        (opt, ["opt"])
    };
    let (high, high_by) = if max.is_some() {
        (max, ["max"])
    } else {
        (low, low_by)
    };
    let pair = |p: PairRule, used: &[&str]| {
        set(
            RuleSet {
                pair: Some(p),
                ..base()
            },
            used,
        )
    };
    let connect = |r: ConnectRule, used: &[&str]| {
        set(
            RuleSet {
                connect: Some(r),
                ..base()
            },
            used,
        )
    };
    let none = |what: &str| Take::Drop("constraint", what.to_owned());
    match (c.kind.as_str(), low, high) {
        ("clearance", v @ Some(_), _) => set(
            RuleSet {
                clearance_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("creepage", v @ Some(_), _) => set(
            RuleSet {
                creepage_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("hole_clearance", v @ Some(_), _) => set(
            RuleSet {
                hole_clearance_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("edge_clearance", v @ Some(_), _) => set(
            RuleSet {
                edge_clearance_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("silk_clearance", v @ Some(_), _) => set(
            RuleSet {
                silk_to_mask_nm: v,
                silk_to_silk_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("courtyard_clearance", v @ Some(_), _) if at.everywhere() => set(
            RuleSet {
                courtyard_clearance_nm: v,
                ..base()
            },
            &low_by,
        ),
        ("courtyard_clearance" | "annular_width", Some(_), _) if !at.everywhere() => {
            Take::Drop("scope", "the whole board's in ryueda".to_owned())
        }
        ("annular_width", Some(v), _) if max.is_none() => Take::Ring(v),
        ("track_width", Some(v), _) => match set(
            RuleSet {
                track_width_nm: Some(v),
                ..base()
            },
            &low_by,
        ) {
            Take::Set { set, left, .. } => Take::Set {
                set,
                left,
                wished: min.is_none(),
            },
            t => t,
        },
        ("via_diameter", Some(d), _) => set(
            RuleSet {
                via: Some(ViaRule {
                    drill_nm: d / 2,
                    diameter_nm: d,
                }),
                ..base()
            },
            &low_by,
        ),
        ("hole_size", Some(v), _) => Take::Hole(v),
        ("text_height", Some(v), _) => set(
            RuleSet {
                silk_text: Some(SilkTextRule {
                    height_min_nm: Some(v),
                    stroke_min_nm: None,
                }),
                ..base()
            },
            &low_by,
        ),
        ("text_thickness", Some(v), _) => set(
            RuleSet {
                silk_text: Some(SilkTextRule {
                    height_min_nm: None,
                    stroke_min_nm: Some(v),
                }),
                ..base()
            },
            &low_by,
        ),
        ("diff_pair_gap", v @ Some(_), _) => pair(
            PairRule {
                gap_nm: v,
                ..PairRule::default()
            },
            &low_by,
        ),
        ("diff_pair_uncoupled", _, v @ Some(_)) => pair(
            PairRule {
                uncoupled_max_nm: v,
                ..PairRule::default()
            },
            &high_by,
        ),
        ("skew", _, v @ Some(_)) => pair(
            PairRule {
                skew_max_nm: v,
                ..PairRule::default()
            },
            &high_by,
        ),
        ("length", ..) if min.is_some() || max.is_some() => set(
            RuleSet {
                length: Some(LengthRule {
                    min_nm: min,
                    max_nm: max,
                    ..LengthRule::default()
                }),
                ..base()
            },
            &["min", "max"],
        ),
        ("via_count", ..) if max.is_some() => match u32::try_from(max.unwrap_or(-1)) {
            Ok(v) => set(
                RuleSet {
                    vias_max: Some(v),
                    ..base()
                },
                &["max"],
            ),
            Err(_) => Take::Drop("value", format!("max {}", max.unwrap_or(-1))),
        },
        ("thermal_relief_gap", v @ Some(_), _) => connect(
            ConnectRule {
                gap_nm: v,
                ..ConnectRule::default()
            },
            &low_by,
        ),
        ("thermal_spoke_width", v @ Some(_), _) => connect(
            ConnectRule {
                spoke_nm: v,
                ..ConnectRule::default()
            },
            &low_by,
        ),
        ("min_resolved_spokes", ..) => match c.words.first().map(|w| w.trim()) {
            // Two are what ryueda always wants of a pad's spokes, and four
            // all it draws; it can't want three and draw four.
            Some("2") => Take::Nothing,
            Some("4") => connect(
                ConnectRule {
                    spokes: Some(4),
                    ..ConnectRule::default()
                },
                &[],
            ),
            w => none(w.unwrap_or("")),
        },
        ("zone_connection", ..) => {
            let style = match c.words.first().map(String::as_str) {
                Some("solid") => Connect::Solid,
                Some("thermal_reliefs") => Connect::Thermal,
                Some("none") => Connect::None,
                w => return none(w.unwrap_or("")),
            };
            connect(
                ConnectRule {
                    style: Some(style),
                    ..ConnectRule::default()
                },
                &[],
            )
        }
        ("disallow", ..) => disallow(c, at),
        _ => none(&c.kind),
    }
}

/// `disallow`: tracks on some layers are the layers they may take; vias,
/// none of them; tracks under a part, `under_parts`.
fn disallow(c: &Constraint, at: &Where) -> Take {
    let mut set = RuleSet::default();
    let mut left = Vec::new();
    for w in &c.words {
        match w.as_str() {
            "track" | "via" if at.under().is_some() => set.under_parts = Some(UnderParts::Forbid),
            "track" if at.layered && at.b.is_none() => {
                let mut of = Vec::new();
                if let Some(q) = &at.a {
                    q.walk("", &mut |_, t| {
                        if let Query::Layer(l) = t {
                            of.extend(l.clone());
                        }
                    });
                }
                let rest: Vec<String> = at
                    .names
                    .layers("*.Cu")
                    .into_iter()
                    .filter(|l| !of.contains(l))
                    .collect();
                if rest.is_empty() {
                    left.push(w.clone());
                } else {
                    set.layers_allowed = Some(rest);
                }
            }
            "via" if !at.layered && at.b.is_none() => set.vias_max = Some(0),
            _ => left.push(w.clone()),
        }
    }
    if set.is_empty() {
        Take::Drop("constraint", left.join(" "))
    } else {
        Take::Set {
            set: Box::new(set),
            left,
            wished: false,
        }
    }
}

/// Whether two items' queries are a via and a pad (ryueda 23.C, #1709).
fn via_and_pad(s: &Scopes) -> bool {
    fn pad(q: &Query) -> bool {
        match q {
            Query::Kind(Kind::Pad | Kind::SmdPad) => true,
            Query::All(v) => v.iter().all(pad),
            _ => false,
        }
    }
    let via = |q: &Query| *q == Query::Kind(Kind::Via);
    match (&s.a, &s.b) {
        (Some(a), Some(b)) => via(a) && pad(b) || via(b) && pad(a),
        _ => false,
    }
}

/// Where a kept constraint goes.
#[derive(Clone, Debug, PartialEq)]
enum To {
    Board,
    Class(String),
    Query(Query, Option<Query>),
}

struct Kept {
    rule: usize,
    to: To,
    /// What it sets, by the constraint's name.
    parts: BTreeMap<String, (RuleSet, bool)>,
}

/// The rules on a board whose names `names` are.
pub fn apply(d: &Dru, names: &dyn Names, notes: &mut Vec<Note>) -> Applied {
    let mut out = Applied::default();
    let mut n = Notes::default();
    let mut account = Account::new(&d.source);
    let mut kept: Vec<Kept> = Vec::new();
    for (i, rule) in d.rules.iter().enumerate() {
        let opened = account.open(&rule.name, "custom rule");
        let note = |reason: &str, message: &str| {
            let mut x = Note::warning(Code::ImportRuleDropped, &d.source, &rule.name, message)
                .with("name", &rule.name)
                .with("reason", reason);
            if let Some(c) = &rule.condition {
                x = x.with("condition", c);
            }
            if let Some(l) = &rule.layer {
                x = x.with("layer", l);
            }
            x
        };
        if rule.constraints.is_empty() {
            account.no_constraint(opened);
            continue;
        }
        match rule.severity.as_deref() {
            Some("ignore") => {
                account.dropped(
                    opened,
                    note("severity", "a rule KiCad ignores: left out"),
                    notes,
                );
                continue;
            }
            Some(s) => notes.push(
                note(
                    "severity",
                    "its own severity: ryueda's are by check, not by rule, so it has the check's",
                )
                .with("severity", s),
            ),
            None => {}
        }
        let scopes = match cond::scopes(rule.condition.as_deref().unwrap_or(""), names) {
            Ok(s) => s,
            Err(clause) => {
                account.dropped(
                    opened,
                    note("scope", "a condition ryueda's queries can't say").with("clause", clause),
                    notes,
                );
                continue;
            }
        };
        if via_and_pad(&scopes) && rule.layer.is_none() {
            // KiCad applies a physical clearance within a net, so vias stay
            // out of pads.
            let mut said = false;
            for c in &rule.constraints {
                if matches!(
                    c.kind.as_str(),
                    "physical_clearance" | "physical_hole_clearance"
                ) && c
                    .values
                    .get("min")
                    .and_then(|v| length(v, &mut n))
                    .is_some_and(|v| v > 0)
                {
                    out.defaults.via_in_pad = Some(ViaInPad::Forbidden);
                    out.via_in_pad_rule = Some(rule.name.clone());
                    said = true;
                }
            }
            if said {
                account.mapped(opened);
                continue;
            }
        }
        let every = |q: Option<Query>| q.filter(|q| *q != Query::Everything(true));
        let (mut a, mut b) = (every(scopes.a), every(scopes.b));
        if a.is_none() {
            (a, b) = (b, None);
        }
        if let Some(l) = &rule.layer {
            let on = names.layers(l);
            if on.is_empty() {
                account.dropped(
                    opened,
                    note("scope", "a layer that is no copper layer of the board"),
                    notes,
                );
                continue;
            }
            a = cond::both(a, Some(Query::Layer(on)));
        }
        let at = Where {
            a,
            b,
            layered: rule.layer.is_some(),
            names,
        };
        let mut parts: BTreeMap<String, (RuleSet, bool, To)> = BTreeMap::new();
        for c in &rule.constraints {
            let drop = |reason: &str, what: &str| {
                note(
                    reason,
                    &format!("its {} isn't one ryueda's rules hold: left out", c.kind),
                )
                .with("constraint", &c.kind)
                .with("left", what)
            };
            let pairwise = matches!(
                c.kind.as_str(),
                "clearance"
                    | "creepage"
                    | "thermal_relief_gap"
                    | "thermal_spoke_width"
                    | "min_resolved_spokes"
                    | "zone_connection"
            );
            let (set, left, wished) = match take(c, &at, &mut n) {
                Take::Set { set, left, wished } => (*set, left, wished),
                Take::Hole(v) => {
                    // With a via's diameter, the drill of its size; else
                    // the least the board's fabricator drills.
                    if let Some((s, ..)) = parts.get_mut("via_diameter")
                        && let Some(via) = &mut s.via
                    {
                        via.drill_nm = v;
                    } else if rule.constraints.iter().any(|c| c.kind == "via_diameter") {
                        parts.insert(
                            "hole_size".into(),
                            (
                                RuleSet {
                                    via: Some(ViaRule {
                                        drill_nm: v,
                                        diameter_nm: 0,
                                    }),
                                    ..RuleSet::default()
                                },
                                false,
                                To::Board,
                            ),
                        );
                    } else if !matches!(&at.a, None | Some(Query::Class(_))) || at.b.is_some() {
                        account.dropped(opened, drop("scope", "min"), notes);
                        continue;
                    }
                    if matches!(&at.a, None | Some(Query::Class(_))) {
                        out.hole_min = Some(out.hole_min.map_or(v, |h: i64| h.min(v)));
                    }
                    account.mapped(opened);
                    continue;
                }
                Take::Ring(v) => {
                    out.ring_min = Some(v);
                    account.mapped(opened);
                    continue;
                }
                Take::Nothing => {
                    account.no_constraint(opened);
                    continue;
                }
                Take::Drop(reason, what) => {
                    account.dropped(opened, drop(reason, &what), notes);
                    continue;
                }
            };
            if set.under_parts.is_some() {
                notes.push(
                    note(
                        "partial",
                        "ryueda judges copper under a part of nets the part has no pad on, not of its own nets",
                    )
                    .with("constraint", &c.kind),
                );
            }
            // What two items need of each other has two scopes; the rest
            // are one item's, which both must then be.
            let two = match &at.b {
                Some(b) if pairwise => Some(b.clone()),
                Some(b) if at.a.as_ref() != Some(b) => {
                    account.dropped(opened, drop("scope", "two items"), notes);
                    continue;
                }
                _ => None,
            };
            let under = set.under_parts.is_some().then(|| at.under()).flatten();
            let to = match (under, &at.a, two) {
                (Some(q), ..) => To::Query(q, None),
                (None, None, _) => To::Board,
                (None, Some(Query::Class(c)), None) => To::Class(c.clone()),
                (None, Some(q), two) => To::Query(q.clone(), two),
            };
            // Lengths are a class's alone.
            if set.length.is_some() && !matches!(to, To::Class(_)) {
                account.dropped(opened, drop("scope", "a class's in ryueda"), notes);
                continue;
            }
            if !left.is_empty() {
                notes.push(
                    note(
                        "partial",
                        &format!("part of its {} isn't one ryueda's rules hold", c.kind),
                    )
                    .with("constraint", &c.kind)
                    .with("left", left),
                );
            }
            parts.insert(c.kind.clone(), (set, wished, to));
        }
        // A drill that came before its diameter.
        if let Some((s, ..)) = parts.remove("hole_size")
            && let Some((d, ..)) = parts.get_mut("via_diameter")
            && let (Some(from), Some(via)) = (s.via, &mut d.via)
        {
            via.drill_nm = from.drill_nm;
        }
        for (kind, (set, wished, to)) in parts {
            // KiCad takes the last rule that matches.
            let mut over: Vec<usize> = Vec::new();
            let mut ranked = false;
            for k in &mut kept {
                if k.rule == i || !k.parts.contains_key(&kind) {
                    continue;
                }
                if to == To::Board || k.to == to {
                    k.parts.remove(&kind);
                    over.push(k.rule);
                } else {
                    ranked |= matches!((&k.to, &to), (To::Query(..), To::Class(_)));
                }
            }
            for r in over {
                notes.push(
                    Note::warning(
                        Code::ImportRuleDropped,
                        &d.source,
                        &d.rules[r].name,
                        &format!(
                            "its {kind} never applies: the later rule {:?} covers all it does",
                            rule.name
                        ),
                    )
                    .with("name", &d.rules[r].name)
                    .with("constraint", &kind)
                    .with("by", &rule.name)
                    .with("reason", "lower_priority"),
                );
            }
            // A class's rule after one by query ranks above it only as one
            // by query itself.
            let to = match to {
                To::Class(c) if ranked && set.length.is_none() => To::Query(Query::Class(c), None),
                to => to,
            };
            match kept.iter_mut().find(|k| k.rule == i && k.to == to) {
                Some(k) => _ = k.parts.insert(kind, (set, wished)),
                None => kept.push(Kept {
                    rule: i,
                    to,
                    parts: [(kind, (set, wished))].into(),
                }),
            }
        }
    }
    let opened = account.all();
    for k in kept {
        if k.parts.is_empty() {
            account.said(opened[k.rule]);
            continue;
        }
        let mut set = RuleSet::default();
        let mut wished = false;
        for (s, w) in k.parts.values() {
            set = over(&set, s);
            wished |= w;
        }
        let name = &d.rules[k.rule].name;
        match k.to {
            To::Board => out.defaults = over(&out.defaults, &set),
            To::Class(c) => {
                let e = out.classes.entry(c).or_default();
                *e = over(e, &set);
            }
            To::Query(scope, scope2) => {
                let never = crate::altium::rules::unhonoured(&scope, scope2.as_ref(), &mut set);
                if !never.is_empty() {
                    notes.push(
                        Note::warning(
                            Code::ImportRuleDropped,
                            &d.source,
                            name,
                            "scoped by a room, which ryueda's checks of these settings don't follow: left out",
                        )
                        .with("name", name)
                        .with("settings", never)
                        .with("reason", "scope_not_honoured"),
                    );
                }
                if set.is_empty() {
                    account.said(opened[k.rule]);
                    continue;
                }
                out.scoped.push(ByQuery {
                    name: name.clone(),
                    scope,
                    scope2,
                    set,
                    wished,
                });
            }
        }
        account.mapped(opened[k.rule]);
    }
    notes.extend(n.faults(&d.source).into_iter().map(Note));
    account.close(notes);
    out
}

/// `b` laid over `a`: what `b` sets wins, a rule within a setting (a
/// pair's gap, a connection's spokes) at a time.
pub fn over(a: &RuleSet, b: &RuleSet) -> RuleSet {
    let json = |s: &RuleSet| match serde_json::to_value(s).expect("serialises") {
        serde_json::Value::Object(o) => o,
        _ => unreachable!("a set is an object"),
    };
    let mut out = json(a);
    for (k, v) in json(b) {
        let nested = matches!(
            k.as_str(),
            "pair" | "connect" | "silk_text" | "clearance_by" | "same_net"
        );
        match (out.get_mut(&k), v) {
            (Some(serde_json::Value::Object(x)), serde_json::Value::Object(v)) if nested => {
                x.extend(v);
            }
            (_, v) => _ = out.insert(k, v),
        }
    }
    serde_json::from_value(out.into()).expect("a set of both's settings")
}

#[cfg(test)]
mod tests {
    use super::super::cond::tests::Demo;
    use super::*;

    fn on(text: &str) -> (Applied, Vec<Note>) {
        let mut notes = Vec::new();
        let d = apply(&read(text, "demo.kicad_dru").unwrap(), &Demo, &mut notes);
        (d, notes)
    }

    /// Each dropped rule and why.
    fn dropped(notes: &[Note]) -> Vec<(String, String)> {
        notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRuleDropped)
            .map(|n| {
                let of = |k: &str| n.0.error.details[k].as_str().unwrap_or("").to_owned();
                (of("item"), of("reason"))
            })
            .collect()
    }

    const DRU: &str = r#"(version 1)
      (rule "w" (constraint track_width (min 0.15mm)))
      (rule "c" (condition "A.NetClass == 'HV'") (constraint clearance (min 0.2mm)))
      (rule "both" (condition "A.NetClass == 'HV' && B.NetClass == 'HV'") (constraint diff_pair_gap (opt 0.15mm)))
      (rule "hole" (constraint hole_size (min 0.3mm)))
      (rule "inner" (layer inner) (constraint clearance (min 0.3mm)))
      (rule "area" (condition "A.insideArea('X')") (constraint clearance (min 0.5mm)))
      (rule "thermal" (constraint thermal_spoke_width (min 0.2mm)))
      (rule "none" (layer inner) (condition "A.NetClass == 'HV'"))"#;

    #[test]
    fn a_plain_class_rule_writes_what_it_did() {
        let (d, notes) = on(DRU);
        assert_eq!(d.defaults.track_width_nm, Some(150_000));
        assert_eq!(d.classes["HV"].clearance_nm, Some(200_000));
        assert_eq!(d.classes["HV"].pair.unwrap().gap_nm, Some(150_000));
        assert_eq!(d.classes.len(), 1);
        assert_eq!(d.hole_min, Some(300_000));
        // Since 16.J: a layer's rule is by query, and spokes are ryueda's.
        assert_eq!(d.scoped.len(), 1);
        assert_eq!(
            d.scoped[0].scope,
            Query::Layer(vec!["in1".into(), "in2".into()])
        );
        assert_eq!(d.scoped[0].set.clearance_nm, Some(300_000));
        assert_eq!(d.defaults.connect.unwrap().spoke_nm, Some(200_000));
        assert_eq!(dropped(&notes), [("area".into(), "scope".into())]);
        // The one with no constraint is said to be one.
        let all = notes.last().unwrap();
        assert_eq!(all.0.error.code, Code::ImportIgnored);
        assert_eq!(
            all.0.error.details["no_constraint"],
            serde_json::json!(["none"])
        );
        let merged = over(
            &RuleSet {
                clearance_nm: Some(1),
                track_width_nm: Some(2),
                ..RuleSet::default()
            },
            &d.defaults,
        );
        assert_eq!(
            (merged.clearance_nm, merged.track_width_nm),
            (Some(1), Some(150_000))
        );
    }

    /// One row a constraint of KiCad 9's: what it sets with no condition,
    /// or why it is dropped.
    #[test]
    fn every_constraint_maps_or_is_said() {
        use serde_json::{Value, json};
        const MM: i64 = 1_000_000;
        let rows: Vec<(&str, std::result::Result<Value, &str>)> = vec![
            ("clearance (min 0.2mm)", Ok(json!({"clearance_nm": MM / 5}))),
            ("clearance (min 8mil)", Ok(json!({"clearance_nm": 203_200}))),
            ("creepage (min 8mm)", Ok(json!({"creepage_nm": 8 * MM}))),
            (
                "hole_clearance (min 0.25mm)",
                Ok(json!({"hole_clearance_nm": MM / 4})),
            ),
            (
                "edge_clearance (min 0.5mm)",
                Ok(json!({"edge_clearance_nm": MM / 2})),
            ),
            (
                "silk_clearance (min 0.1mm)",
                Ok(json!({"silk_to_mask_nm": MM / 10, "silk_to_silk_nm": MM / 10})),
            ),
            (
                "courtyard_clearance (min 0.5mm)",
                Ok(json!({"courtyard_clearance_nm": MM / 2})),
            ),
            (
                "track_width (opt 0.1mm)",
                Ok(json!({"track_width_nm": MM / 10})),
            ),
            (
                "via_diameter (min 0.6mm)",
                Ok(json!({"via": {"drill_nm": 3 * MM / 10, "diameter_nm": 6 * MM / 10}})),
            ),
            (
                "text_height (min 1mm)",
                Ok(json!({"silk_text": {"height_min_nm": MM}})),
            ),
            (
                "text_thickness (min 0.15mm)",
                Ok(json!({"silk_text": {"stroke_min_nm": 150_000}})),
            ),
            (
                "diff_pair_gap (opt 0.14mm)",
                Ok(json!({"pair": {"gap_nm": 140_000}})),
            ),
            (
                "diff_pair_uncoupled (max 5mm)",
                Ok(json!({"pair": {"uncoupled_max_nm": 5 * MM}})),
            ),
            (
                "skew (max 0.1in)",
                Ok(json!({"pair": {"skew_max_nm": 2_540_000}})),
            ),
            ("via_count (max 3)", Ok(json!({"vias_max": 3}))),
            (
                "thermal_relief_gap (min 0.3mm)",
                Ok(json!({"connect": {"gap_nm": 3 * MM / 10}})),
            ),
            (
                "thermal_spoke_width (opt 0.4mm)",
                Ok(json!({"connect": {"spoke_nm": 4 * MM / 10}})),
            ),
            (
                "min_resolved_spokes 4",
                Ok(json!({"connect": {"spokes": 4}})),
            ),
            ("min_resolved_spokes 2", Ok(json!({}))),
            ("min_resolved_spokes 3", Err("constraint")),
            (
                "zone_connection solid",
                Ok(json!({"connect": {"style": "solid"}})),
            ),
            (
                "zone_connection thermal_reliefs",
                Ok(json!({"connect": {"style": "thermal"}})),
            ),
            (
                "zone_connection none",
                Ok(json!({"connect": {"style": "none"}})),
            ),
            ("disallow via", Ok(json!({"vias_max": 0}))),
            ("disallow track", Err("constraint")),
            ("disallow micro_via", Err("constraint")),
            ("disallow buried_via", Err("constraint")),
            ("length (max 20mm)", Err("scope")),
            ("physical_clearance (min 1mm)", Err("constraint")),
            ("physical_hole_clearance (min 1mm)", Err("constraint")),
            ("assertion \"A.Size_X > 1mm\"", Err("constraint")),
            ("solder_mask_expansion (opt 0.1mm)", Err("constraint")),
            ("clearance (min 10ps)", Err("value")),
            ("skew (max 1mm) (within_diff_pairs)", Err("constraint")),
        ];
        for (text, want) in rows {
            let (d, notes) = on(&format!("(rule \"r\" (constraint {text}))"));
            assert!(d.scoped.is_empty() && d.classes.is_empty(), "{text}");
            let set = serde_json::to_value(&d.defaults).unwrap();
            match want {
                Ok(v) => {
                    assert_eq!(set, v, "{text}");
                    assert!(dropped(&notes).is_empty(), "{text}: {notes:?}");
                }
                Err(why) => {
                    assert_eq!(set, json!({}), "{text}");
                    assert_eq!(dropped(&notes), [("r".into(), why.to_owned())], "{text}");
                }
            }
        }
        let (d, _) = on(r#"(rule "r" (constraint annular_width (min 0.1mm)))"#);
        assert_eq!(d.ring_min, Some(100_000));
        // What a setting can't hold beside what it does is said.
        let (d, notes) =
            on(r#"(rule "r" (constraint track_width (min 0.1mm) (opt 0.2mm) (max 1mm)))"#);
        assert_eq!(d.defaults.track_width_nm, Some(100_000));
        assert_eq!(notes[0].0.error.details["left"], json!(["max", "opt"]));
        // A drill beside its diameter, in either order.
        for text in [
            "(constraint via_diameter (min 0.5mm)) (constraint hole_size (min 0.2mm))",
            "(constraint hole_size (min 0.2mm)) (constraint via_diameter (min 0.5mm))",
        ] {
            let (d, _) = on(&format!(
                r#"(rule "r" (condition "A.Type == 'Via'") {text})"#
            ));
            let via = d.scoped[0].set.via.unwrap();
            assert_eq!(
                (via.drill_nm, via.diameter_nm),
                (200_000, 500_000),
                "{text}"
            );
        }
    }

    #[test]
    fn a_rule_by_query_holds_its_scopes() {
        // Pairwise, both items; one item's, both must be the same.
        let (d, notes) = on(r#"
          (rule "two" (condition "A.NetClass == 'HV' && B.Type == 'Pad'") (constraint clearance (min 1mm)))
          (rule "one" (condition "A.NetClass == 'HV' && B.Type == 'Pad'") (constraint track_width (min 1mm)))
          (rule "b" (condition "B.Type == 'Via'") (constraint clearance (min 1mm)))
          (rule "within" (condition "A.NetClass == 'HV' && B.NetClass == 'HV'") (constraint clearance (min 0.1mm)))"#);
        let hv = Query::Class("HV".into());
        let got: Vec<_> = d
            .scoped
            .iter()
            .map(|s| (s.name.as_str(), s.scope.clone(), s.scope2.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("two", hv.clone(), Some(Query::Kind(Kind::Pad))),
                ("b", Query::Kind(Kind::Via), None),
                ("within", hv.clone(), Some(hv)),
            ]
        );
        assert_eq!(dropped(&notes), [("one".into(), "scope".into())]);

        // Copper under a part, and copper on a layer.
        let (d, notes) = on(r#"
          (rule "u" (condition "A.insideCourtyard('U2')") (constraint disallow track via))
          (rule "l" (layer "In1.Cu") (constraint disallow track buried_via))"#);
        assert_eq!(d.scoped[0].scope, Query::Part("U2".into()));
        assert_eq!(d.scoped[0].set.under_parts, Some(UnderParts::Forbid));
        assert_eq!(d.scoped[1].scope, Query::Layer(vec!["in1".into()]));
        assert_eq!(
            d.scoped[1].set.layers_allowed,
            Some(vec!["top".into(), "in2".into(), "bottom".into()])
        );
        assert_eq!(
            dropped(&notes),
            [
                ("u".into(), "partial".into()),
                ("l".into(), "partial".into())
            ]
        );

        // A room says what its checks don't follow.
        let (d, notes) = on(r#"(rule "r" (condition "A.insideCourtyard('U2')")
            (constraint clearance (min 0.1mm)) (constraint diff_pair_gap (opt 0.1mm)))"#);
        assert_eq!(d.scoped[0].set.clearance_nm, Some(100_000));
        assert_eq!(d.scoped[0].set.pair, None);
        assert_eq!(dropped(&notes), [("r".into(), "scope_not_honoured".into())]);

        // A layer that isn't copper, an ignored rule, one with a severity.
        let (d, notes) = on(r#"
          (rule "silk" (layer "F.SilkS") (constraint clearance (min 1mm)))
          (rule "off" (severity ignore) (constraint clearance (min 1mm)))
          (rule "warn" (severity warning) (constraint clearance (min 1mm)))"#);
        assert_eq!(d.defaults.clearance_nm, Some(1_000_000));
        assert_eq!(
            dropped(&notes),
            [
                ("silk".into(), "scope".into()),
                ("off".into(), "severity".into()),
                ("warn".into(), "severity".into())
            ]
        );
    }

    #[test]
    fn the_last_rule_that_matches_wins() {
        // A later rule for everything covers the earlier ones' same
        // constraint, and leaves them their others.
        let (d, notes) = on(r#"
          (rule "class" (condition "A.NetClass == 'HV'") (constraint clearance (min 1mm)) (constraint track_width (min 1mm)))
          (rule "layer" (layer outer) (constraint clearance (min 2mm)))
          (rule "all" (constraint clearance (min 3mm)))"#);
        assert_eq!(d.defaults.clearance_nm, Some(3_000_000));
        assert_eq!(d.classes["HV"].clearance_nm, None);
        assert_eq!(d.classes["HV"].track_width_nm, Some(1_000_000));
        assert!(d.scoped.is_empty());
        assert_eq!(
            dropped(&notes),
            [
                ("class".into(), "lower_priority".into()),
                ("layer".into(), "lower_priority".into())
            ]
        );
        // One for a class after one by query is by query too, and later
        // ones come later.
        let (d, _) = on(r#"
          (rule "layer" (layer outer) (constraint clearance (min 2mm)))
          (rule "class" (condition "A.NetClass == 'HV'") (constraint clearance (min 1mm)) (constraint track_width (min 1mm)))"#);
        assert_eq!(d.classes["HV"].clearance_nm, None);
        assert_eq!(d.classes["HV"].track_width_nm, Some(1_000_000));
        let names: Vec<&str> = d.scoped.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["layer", "class"]);
        assert_eq!(d.scoped[1].scope, Query::Class("HV".into()));
    }

    #[test]
    fn over_carries_every_setting() {
        let set = |v: serde_json::Value| serde_json::from_value::<RuleSet>(v).unwrap();
        let a = set(serde_json::json!({
            "via_in_pad": "allowed", "creepage_nm": 1, "pair": {"gap_nm": 1, "width_nm": 2}
        }));
        let b = set(serde_json::json!({
            "via_in_pad": "forbidden", "vias_max": 3, "pair": {"gap_nm": 5}
        }));
        assert_eq!(
            over(&a, &b),
            set(serde_json::json!({
                "via_in_pad": "forbidden", "creepage_nm": 1, "vias_max": 3,
                "pair": {"gap_nm": 5, "width_nm": 2}
            }))
        );
        assert_eq!(over(&a, &RuleSet::default()), a);
    }

    #[test]
    fn a_via_to_pad_physical_clearance_forbids_vias_in_pads() {
        // ryueda 23.C (#1709, plan 1561 Decision 4): KiCad applies
        // physical clearances within a net, so one between a via and a
        // pad keeps vias out of pads.
        let (d, notes) = on(r#"(version 1)
          (rule "no via in pad" (constraint physical_hole_clearance (min 0.1mm))
            (condition "A.Type == 'Via' && B.Type == 'Pad' && B.Pad_Type == 'SMD'"))
          (rule "other way" (constraint physical_clearance (min 0.05mm))
            (condition "A.Type == 'Pad' && B.Type == 'Via'"))
          (rule "zero" (constraint physical_clearance (min 0mm))
            (condition "A.Type == 'Via' && B.Type == 'Pad'"))"#);
        assert_eq!(d.defaults.via_in_pad, Some(ViaInPad::Forbidden));
        assert_eq!(d.via_in_pad_rule.as_deref(), Some("other way"));
        // `zero` says nothing: dropped as before.
        assert_eq!(
            dropped(&notes),
            [("zero".into(), "constraint".into())],
            "{notes:?}"
        );
        // Pad to pad is no via rule.
        let (d, _) = on(
            r#"(rule "p" (constraint physical_clearance (min 0.1mm)) (condition "A.Type == 'Pad' && B.Type == 'Pad'"))"#,
        );
        assert_eq!(d.defaults.via_in_pad, None);
    }
}
