//! An Altium board's rules (`Rules6`), classes (`Classes6`) and pairs
//! (`DifferentialPairs6`) mapped onto ryueda's rule sets, preset, pours
//! and design, where ryueda says the same thing (AltiumSharp
//! `PcbRule.cs`, `PcbRuleKinds.cs`, MIT; Altium's query documentation for
//! scopes; observed on the pinned boards, 517 rules). A rule whose kind
//! or scope ryueda can't say is `import_rule_dropped`, never
//! approximated; a disabled one is skipped.

use super::pcb::{self, PcbDoc};
use super::records::Props;
use super::units::{self, Rounding};
use crate::board::rules::{PairRule, PourRule, RuleSet, ViaInPad, ViaRule};
use crate::error::Code;
use crate::import::model::{Board, Design, NetRef, Note, ViaInPadFrom};
use std::collections::{BTreeMap, BTreeSet};

/// An Altium query, as far as ryueda's rules can say it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    All,
    Net(String),
    Class(String),
    PairClass(String),
}

/// `All`, `InNet('x')`, `InNetClass('x')`, `InDifferentialPairClass('x')`,
/// whitespace and case free; anything else (`AND`, `OR`, `NOT`, `On…`,
/// `Is…`, `InComponent`, `AsMils(…)`) is `None`.
pub fn scope(expr: &str) -> Option<Scope> {
    let e = expr.trim();
    if e.eq_ignore_ascii_case("All") {
        return Some(Scope::All);
    }
    let open = e.find('(')?;
    let close = e.rfind(')')?;
    if close + 1 != e.len() {
        return None;
    }
    let f = e[..open].trim().to_ascii_lowercase();
    let arg = e[open + 1..close].trim();
    let arg = arg.strip_prefix('\'')?.strip_suffix('\'')?;
    if arg.contains('\'') {
        return None;
    }
    let arg = arg.to_owned();
    match f.as_str() {
        "innet" => Some(Scope::Net(arg)),
        "innetclass" => Some(Scope::Class(arg)),
        "indifferentialpairclass" => Some(Scope::PairClass(arg)),
        _ => None,
    }
}

/// An Altium rule scope as a query (ryueda 16.C, #1549), or the first
/// clause no query can say. `or` binds loosest, then `and`, then `not`;
/// keywords and function names are case-free; an atom is a predicate
/// (`IsVia`), a function of one quoted argument (`InNet('GND')`) or a
/// parenthesised expression. `layer` maps Altium's layer names to
/// ryueda's position names.
pub fn query(
    expr: &str,
    layer: &dyn Fn(&str) -> Option<String>,
) -> Result<crate::query::Query, String> {
    let toks = lex(expr)?;
    let mut p = Parser {
        toks: &toks,
        at: 0,
        src: expr,
        layer,
    };
    let q = p.or()?;
    if p.at != toks.len() {
        return Err(p.rest());
    }
    Ok(q)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Open,
    Close,
}

fn lex(s: &str) -> Result<Vec<(Tok, usize)>, String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'(' => {
                out.push((Tok::Open, i));
                i += 1;
            }
            b')' => {
                out.push((Tok::Close, i));
                i += 1;
            }
            q @ (b'\'' | b'"') => {
                let end = s[i + 1..]
                    .find(q as char)
                    .ok_or_else(|| s[i..].trim().to_owned())?
                    + i
                    + 1;
                out.push((Tok::Str(s[i + 1..end].to_owned()), i));
                i = end + 1;
            }
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                out.push((Tok::Word(s[start..i].to_owned()), start));
            }
            // Anything else (`>`, `=`, `,`) is a word no atom takes: the
            // parser names the clause it stands in.
            _ => {
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push((Tok::Word(c.to_string()), i));
                i += c.len_utf8();
            }
        }
    }
    Ok(out)
}

struct Parser<'a> {
    toks: &'a [(Tok, usize)],
    at: usize,
    src: &'a str,
    layer: &'a dyn Fn(&str) -> Option<String>,
}

impl Parser<'_> {
    fn word(&self, w: &str) -> bool {
        matches!(self.toks.get(self.at), Some((Tok::Word(x), _)) if x.eq_ignore_ascii_case(w))
    }

    fn rest(&self) -> String {
        self.toks
            .get(self.at)
            .map(|(_, i)| self.src[*i..].trim().to_owned())
            .unwrap_or_default()
    }

    /// The source from token `a` to before token `b`.
    fn clause(&self, a: usize, b: usize) -> String {
        let from = self.toks[a].1;
        let to = self.toks.get(b).map_or(self.src.len(), |t| t.1);
        self.src[from..to].trim().to_owned()
    }

    fn or(&mut self) -> Result<crate::query::Query, String> {
        let mut v = vec![self.and()?];
        while self.word("or") {
            self.at += 1;
            v.push(self.and()?);
        }
        Ok(if v.len() == 1 {
            v.remove(0)
        } else {
            crate::query::Query::Any(v)
        })
    }

    fn and(&mut self) -> Result<crate::query::Query, String> {
        let mut v = vec![self.not()?];
        while self.word("and") {
            self.at += 1;
            v.push(self.not()?);
        }
        Ok(if v.len() == 1 {
            v.remove(0)
        } else {
            crate::query::Query::All(v)
        })
    }

    fn not(&mut self) -> Result<crate::query::Query, String> {
        if self.word("not") {
            self.at += 1;
            return Ok(crate::query::Query::Not(Box::new(self.not()?)));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<crate::query::Query, String> {
        use crate::query::{Kind, Query};
        let start = self.at;
        match self.toks.get(self.at).cloned() {
            Some((Tok::Open, _)) => {
                self.at += 1;
                let q = self.or()?;
                match self.toks.get(self.at) {
                    Some((Tok::Close, _)) => {
                        self.at += 1;
                        Ok(q)
                    }
                    _ => Err(self.rest()),
                }
            }
            Some((Tok::Word(w), _)) => {
                self.at += 1;
                let arg = if matches!(self.toks.get(self.at), Some((Tok::Open, _))) {
                    match (self.toks.get(self.at + 1), self.toks.get(self.at + 2)) {
                        (Some((Tok::Str(a), _)), Some((Tok::Close, _))) => {
                            self.at += 3;
                            Some(a.clone())
                        }
                        _ => {
                            // Not one quoted argument: the clause to its
                            // closing parenthesis.
                            let mut depth = 0;
                            let mut end = self.at;
                            while let Some((t, _)) = self.toks.get(end) {
                                match t {
                                    Tok::Open => depth += 1,
                                    Tok::Close => {
                                        depth -= 1;
                                        if depth == 0 {
                                            end += 1;
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                                end += 1;
                            }
                            return Err(self.clause(start, end));
                        }
                    }
                } else {
                    None
                };
                let q = match (w.to_ascii_lowercase().as_str(), arg) {
                    ("all", None) => Some(Query::Everything(true)),
                    ("innet", Some(a)) => Some(Query::Net(a)),
                    ("innetclass", Some(a)) => Some(Query::Class(a)),
                    ("incomponent", Some(a)) => Some(Query::Part(a)),
                    ("onlayer", Some(a)) => (self.layer)(&a).map(|l| Query::Layer(vec![l])),
                    ("isvia", None) => Some(Query::Kind(Kind::Via)),
                    ("ispad", None) => Some(Query::Kind(Kind::Pad)),
                    ("issmdpad", None) => Some(Query::Kind(Kind::SmdPad)),
                    ("isthrupad", None) => Some(Query::Kind(Kind::ThPad)),
                    ("istrack", None) => Some(Query::Kind(Kind::Track)),
                    ("isarc", None) => Some(Query::Kind(Kind::Arc)),
                    ("ispolygon", None) => Some(Query::Kind(Kind::Pour)),
                    // The outer layers by keyword, and a polygon's own
                    // copper (gbpp's polygon rules, #1549).
                    ("ontop", None) => (self.layer)("TopLayer").map(|l| Query::Layer(vec![l])),
                    ("onbottom", None) => {
                        (self.layer)("BottomLayer").map(|l| Query::Layer(vec![l]))
                    }
                    ("inpolygon", None) => Some(Query::Kind(Kind::Pour)),
                    _ => None,
                };
                q.ok_or_else(|| self.clause(start, self.at))
            }
            _ => Err(self.rest()),
        }
    }
}

/// A length value of a rule, nm.
fn len(p: &Props, key: &str, r: &mut Rounding) -> Option<i64> {
    p.get(key)
        .and_then(pcb::length)
        .map(|v| units::nm(v, r))
        .filter(|v| *v >= 0)
}

/// The rules mapped onto `b` (its rule sets, preset and pours) and the
/// classes and pairs onto `design`.
pub fn apply(
    doc: &PcbDoc,
    design: &mut Design,
    b: &mut Board,
    refs: &BTreeMap<u16, NetRef>,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> bool {
    let mut ring_rule = false;
    classes(doc, design, source, notes);
    let pair_classes = pair_classes(doc, design);
    // Rules by kind and scope, the winner the lowest PRIORITY.
    let mut chosen: BTreeMap<(String, Scope, Option<Scope>), &Props> = BTreeMap::new();
    // Rules whose scopes only a query says (ryueda 16.C).
    let mut compound: Vec<(
        &Props,
        &str,
        crate::query::Query,
        Option<crate::query::Query>,
    )> = Vec::new();
    let drop = |p: &Props, notes: &mut Vec<Note>, reason: &str| {
        notes.push(rule_note(p, source, reason));
    };
    const KINDS: [&str; 18] = [
        "Clearance",
        "Width",
        "RoutingVias",
        "HoleToHoleClearance",
        "BoardOutlineClearance",
        "ComponentClearance",
        "PolygonConnect",
        "PlaneConnect",
        "PlaneClearance",
        "DiffPairsRouting",
        "HoleSize",
        "SolderMaskExpansion",
        "PasteMaskExpansion",
        "MinimumAnnularRing",
        "ViasUnderSMD",
        // ryueda 23.C (#1763).
        "SilkToSilkClearance",
        "MinimumSolderMaskSliver",
        "SilkToSolderMaskClearance",
    ];
    // Silk to silk and the mask sliver are judged between two objects
    // too (ryueda 23.C review): a rule scoped on its second is that
    // scope's, never the board's.
    let two_scopes = |k: &str| {
        matches!(
            k,
            "Clearance"
                | "HoleToHoleClearance"
                | "ComponentClearance"
                | "PolygonConnect"
                | "SilkToSilkClearance"
                | "MinimumSolderMaskSliver"
        )
    };
    for p in &doc.rules {
        if p.get("ENABLED")
            .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
        {
            continue;
        }
        let kind = p.get("RULEKIND").unwrap_or("").to_owned();
        let Some(k) = KINDS.iter().find(|k| k.eq_ignore_ascii_case(&kind)) else {
            drop(p, notes, "kind");
            continue;
        };
        // A scope the simple forms can't say: a query, if it says it
        // (ryueda 16.C, #1549), a scoped rule after the rest.
        // Silk to mask (ryueda 23.C, plan 1561 Decision 2): Altium's first
        // object is the mask opening, every one of which ryueda judges;
        // the rule is scoped by its silk, the second.
        let e1 = if *k == "SilkToSolderMaskClearance" {
            let first = p.get("SCOPE1EXPRESSION").unwrap_or("All").trim();
            if !first.eq_ignore_ascii_case("All") && !first.eq_ignore_ascii_case("IsPad") {
                drop(p, notes, "scope");
                continue;
            }
            p.get("SCOPE2EXPRESSION").unwrap_or("All")
        } else {
            p.get("SCOPE1EXPRESSION").unwrap_or("All")
        };
        let e2 = two_scopes(k).then(|| p.get("SCOPE2EXPRESSION").unwrap_or("All"));
        if scope(e1).is_none() || e2.is_some_and(|e| scope(e).is_none()) {
            match (
                query(e1, &copper_named),
                e2.map(|e| query(e, &copper_named)).transpose(),
            ) {
                (Ok(q1), Ok(q2)) => compound.push((p, *k, q1, q2)),
                (Err(c), _) | (_, Err(c)) => {
                    notes.push(rule_note(p, source, "scope").with("condition", &c));
                }
            }
            continue;
        }
        let Some(s1) = scope(e1) else {
            drop(p, notes, "scope");
            continue;
        };
        // A plane's connect rule, whatever its scope: a scoped rule on
        // planes (ryueda 16.C), no longer the plane pours' own fields.
        if *k == "PlaneConnect" {
            use crate::query::Query;
            let q = match &s1 {
                Scope::All => Query::Everything(true),
                Scope::Net(n) => Query::Net(n.clone()),
                Scope::Class(c) => Query::Class(c.clone()),
                Scope::PairClass(_) => {
                    drop(p, notes, "scope");
                    continue;
                }
            };
            compound.push((p, *k, q, None));
            continue;
        }
        let s2 = if two_scopes(k) {
            match scope(p.get("SCOPE2EXPRESSION").unwrap_or("All")) {
                Some(s) => Some(s),
                None => {
                    drop(p, notes, "scope");
                    continue;
                }
            }
        } else {
            None
        };
        // One side `All`: the other's set; both classes or a net: none.
        let (s1, s2) = match (s1, s2) {
            (a, Some(Scope::All)) => (a, None),
            (Scope::All, Some(b)) => (b, None),
            (a, None) => (a, None),
            (a, Some(b)) => (a, Some(b)),
        };
        if s2.is_some() {
            drop(p, notes, "scope");
            continue;
        }
        let key = ((*k).to_owned(), s1, s2);
        match chosen.get(&key) {
            Some(held) if held.int("PRIORITY") <= p.int("PRIORITY") => {
                drop(p, notes, "lower_priority");
            }
            Some(held) => {
                drop(held, notes, "lower_priority");
                chosen.insert(key, p);
            }
            None => {
                chosen.insert(key, p);
            }
        }
    }
    // The narrowest track drawn per net, for widths.
    let mut narrow: BTreeMap<String, i64> = BTreeMap::new();
    for (_, _, pre, prim) in &doc.prims {
        if let (
            super::pcblib::Prim::Track { width, .. } | super::pcblib::Prim::Arc { width, .. },
            Some(n),
            None,
            None,
        ) = (prim, pre.net, pre.component, pre.polygon)
            && let Some(name) = doc.nets.get(usize::from(n)).and_then(|x| x.get("NAME"))
        {
            let w = units::nm(i64::from(*width), r);
            let e = narrow.entry(name.to_uppercase()).or_insert(w);
            *e = (*e).min(w);
        }
    }
    let class_nets = |c: &str, design: &Design| -> Vec<String> {
        design
            .blocks
            .values()
            .flat_map(|b| b.nets.values())
            .filter(|n| n.class.as_deref() == Some(c))
            .map(|n| n.name.to_uppercase())
            .collect()
    };
    for ((kind, s1, _), p) in &chosen {
        let set: &mut RuleSet = match s1 {
            Scope::All => &mut b.rules,
            Scope::Class(c) | Scope::PairClass(c) => {
                let c = if matches!(s1, Scope::PairClass(_)) {
                    match pair_classes.get(c) {
                        Some(name) => name.clone(),
                        None => {
                            drop(p, notes, "scope");
                            continue;
                        }
                    }
                } else {
                    c.clone()
                };
                if !design.classes.contains_key(&c) {
                    drop(p, notes, "scope");
                    continue;
                }
                b.class_rules.entry(c).or_default()
            }
            Scope::Net(_) => {
                if !matches!(kind.as_str(), "PolygonConnect" | "PlaneConnect") {
                    drop(p, notes, "scope");
                }
                continue;
            }
        };
        let all = matches!(s1, Scope::All);
        match kind.as_str() {
            "Clearance" => set.clearance_nm = len(p, "GAP", r),
            "Width" => {
                let pref = len(p, "PREFEREDWIDTH", r).or_else(|| len(p, "MINLIMIT", r));
                let min = len(p, "MINLIMIT", r).unwrap_or(0);
                let nets: Vec<String> = match s1 {
                    Scope::Class(c) => class_nets(c, design),
                    _ => narrow.keys().cloned().collect(),
                };
                let least = nets.iter().filter_map(|n| narrow.get(n)).min().copied();
                set.track_width_nm = match (pref, least) {
                    (Some(w), Some(l)) if l < w => {
                        notes.push(
                            Note::warning(
                                Code::ImportRuleDropped,
                                source,
                                p.get("NAME").unwrap_or(""),
                                "tracks drawn narrower than the rule's preferred width: the narrowest taken, so they pass",
                            )
                            .with("name", p.get("NAME").unwrap_or(""))
                            .with("kind", "Width")
                            .with("reason", "narrower_tracks"),
                        );
                        Some(l.max(min))
                    }
                    (w, _) => w,
                };
                if p.yes("IMPEDANCEPROFILEDRIVEN") {
                    drop(p, notes, "impedance_profile");
                }
            }
            "RoutingVias" => {
                if let (Some(drill_nm), Some(diameter_nm)) =
                    (len(p, "HOLEWIDTH", r), len(p, "WIDTH", r))
                {
                    set.via = Some(ViaRule {
                        drill_nm,
                        diameter_nm,
                    });
                }
            }
            // Hole to hole: the preset's spacing (ryueda's rule sets'
            // `hole_clearance_nm` is copper to a hole).
            "HoleToHoleClearance" if all => {
                if let Some(v) = len(p, "GAP", r) {
                    b.preset.hole_spacing_nm = b.preset.hole_spacing_nm.min(v);
                    b.preset.via_hole_spacing_nm = b.preset.via_hole_spacing_nm.min(v);
                }
            }
            "BoardOutlineClearance" if all => set.edge_clearance_nm = len(p, "GAP", r),
            "ComponentClearance" if all => set.courtyard_clearance_nm = len(p, "GAP", r),
            "PolygonConnect" => {
                let relief_style = !p
                    .get("CONNECTSTYLE")
                    .is_some_and(|v| v.eq_ignore_ascii_case("Direct"));
                if relief_style {
                    set.pour = Some(PourRule {
                        thermal_gap_nm: len(p, "AIRGAPWIDTH", r),
                        thermal_spoke_nm: len(p, "RELIEFCONDUCTORWIDTH", r),
                        ..set.pour.unwrap_or_default()
                    });
                    // Its entries and angle: the rule's, stated (ryueda
                    // 16.C), so the fill and DRC want what Altium did.
                    let (spokes, angle) = relief(p);
                    if spokes.is_some() || angle.is_some() {
                        set.connect = Some(crate::board::rules::ConnectRule {
                            spokes,
                            angle,
                            ..set.connect.unwrap_or_default()
                        });
                    }
                    if relief_unsaid(p) {
                        drop(p, notes, "constraint");
                    }
                }
            }
            "DiffPairsRouting" => {
                let gap = len(p, "MOSTFREQGAP", r).or_else(|| len(p, "TOPLAYER_PREFGAP", r));
                let width = len(p, "PREFEREDWIDTH", r).or_else(|| len(p, "TOPLAYER_PREFWIDTH", r));
                set.pair = Some(PairRule {
                    gap_nm: gap,
                    width_nm: width,
                    ..set.pair.unwrap_or_default()
                });
            }
            "HoleSize" if all => {
                if !p
                    .get("ABSOLUTEVALUES")
                    .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
                {
                    if let Some(v) = len(p, "MINLIMIT", r) {
                        b.preset.drill_min_nm = b.preset.drill_min_nm.min(v);
                    }
                    if let Some(v) = len(p, "MAXLIMIT", r) {
                        b.preset.drill_max_nm = b.preset.drill_max_nm.max(v);
                    }
                }
            }
            "SolderMaskExpansion" if all => {
                if let Some(v) = p.get("EXPANSION").and_then(pcb::length) {
                    b.preset.mask_expansion_nm = units::nm(v, r);
                }
            }
            "PasteMaskExpansion" if all => {
                if let Some(v) = p.get("EXPANSION").and_then(pcb::length) {
                    b.preset.paste_margin_nm = units::nm(v, r);
                }
            }
            // The source's pad ring (review of PR #1598): the preset's,
            // so the footprint-derived floor isn't needed.
            "MinimumAnnularRing" if all => match len(p, "MINIMUMRING", r) {
                Some(v) => {
                    b.preset.annular_ring_min_nm = v;
                    ring_rule = true;
                }
                None => drop(p, notes, "constraint"),
            },
            // Vias under SMD pads (ryueda 16.A, the owner's ruling of
            // 2026-12-16: a board's own rule decides): `ALLOWED=TRUE` lets
            // them in, otherwise forbidden, at the rule's scope.
            "ViasUnderSMD" => {
                set.via_in_pad = Some(if p.yes("ALLOWED") {
                    ViaInPad::Allowed
                } else {
                    ViaInPad::Forbidden
                });
            }
            // Altium's silk and mask-web rules (ryueda 23.C, #1763), at
            // the rule's scope.
            "SilkToSilkClearance" => match len(p, "SILKTOSILKCLEARANCE", r) {
                Some(v) => set.silk_to_silk_nm = Some(v),
                None => drop(p, notes, "constraint"),
            },
            "MinimumSolderMaskSliver" => match len(p, "MINSOLDERMASKWIDTH", r) {
                Some(v) => set.mask_sliver_min_nm = Some(v),
                None => drop(p, notes, "constraint"),
            },
            "SilkToSolderMaskClearance" => match len(p, "MINSILKSCREENTOMASKGAP", r) {
                Some(v) => set.silk_to_mask_nm = Some(v),
                None => drop(p, notes, "constraint"),
            },
            "PlaneConnect" | "PlaneClearance" => {}
            _ => drop(p, notes, "scope"),
        }
    }
    // Where the via-in-pad rule came from (ryueda 23.C, #1709): Altium
    // judges vias in pads only by a ViasUnderSMD rule.
    let said = chosen.keys().any(|(k, ..)| k == "ViasUnderSMD")
        || compound.iter().any(|(_, k, ..)| *k == "ViasUnderSMD");
    b.via_in_pad_from = Some(if said {
        ViaInPadFrom::Rule {
            source: source.to_owned(),
            said: "ViasUnderSMD".to_owned(),
        }
    } else {
        ViaInPadFrom::Unchecked {
            source: source.to_owned(),
            why: "Altium Designer doesn't check via-in-pad without a ViasUnderSMD rule".to_owned(),
        }
    });
    pours(doc, &chosen, b, refs, source, notes, r);
    scoped(doc, compound, b, refs, source, notes, r);
    preset(b, r);
    ring_rule
}

/// Altium's copper layer names as ryueda's positions, where the name
/// alone says it: `TopLayer` and `BottomLayer` (an inner layer's
/// position needs the stackup's order, and its clause is said instead).
fn copper_named(n: &str) -> Option<String> {
    match n.trim().to_ascii_lowercase().as_str() {
        "toplayer" => Some("top".to_owned()),
        "bottomlayer" => Some("bottom".to_owned()),
        _ => None,
    }
}

/// `altium-` and a rule's name, lowercased, with each run of anything
/// but `[a-z0-9]` one `-`.
fn slug(name: &str) -> String {
    let mut out = String::from("altium-");
    let mut dash = false;
    for c in name.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// A connect rule's relief entries and their angle (ryueda 16.C):
/// `RELIEFENTRIES` (2 to 4; Altium allows 2 and 4) and
/// `POLYGONRELIEFANGLE` (`45 Degree` or `90 Degree`, the latter on the
/// pad's axes). A value outside them isn't taken.
fn relief(p: &Props) -> (Option<u8>, Option<u16>) {
    let spokes = p
        .get("RELIEFENTRIES")
        .and_then(|v| v.trim().parse::<u8>().ok())
        .filter(|n| (2..=4).contains(n));
    let angle = p.get("POLYGONRELIEFANGLE").and_then(|v| {
        let v = v.trim().to_ascii_lowercase();
        // `45 Degree`, or `90 Angle` as gbpp's Altium wrote it (#1549).
        let v = v.trim_end_matches("degree").trim_end_matches("angle");
        match v.trim() {
            "45" => Some(45),
            "90" | "0" => Some(0),
            _ => None,
        }
    });
    (spokes, angle)
}

/// Whether a connect rule states relief entries or an angle ryueda's
/// rules can't hold (ryueda 16.C): noted, and the rest taken.
fn relief_unsaid(p: &Props) -> bool {
    let (spokes, angle) = relief(p);
    (p.get("RELIEFENTRIES").is_some() && spokes.is_none())
        || (p.get("POLYGONRELIEFANGLE").is_some() && angle.is_none())
}

/// What a rule of `kind` sets, scoped by query (ryueda 16.C): the kinds
/// whose fields a rule set holds per item. `None`: the kind is the
/// board's or the preset's alone, and its scope can't narrow it.
fn scoped_set(kind: &str, p: &Props, r: &mut Rounding) -> Option<RuleSet> {
    use crate::board::pour::Connect;
    use crate::board::rules::ConnectRule;
    let mut set = RuleSet::default();
    match kind {
        "Clearance" => set.clearance_nm = Some(len(p, "GAP", r)?),
        "Width" => {
            set.track_width_nm =
                Some(len(p, "PREFEREDWIDTH", r).or_else(|| len(p, "MINLIMIT", r))?);
        }
        "RoutingVias" => {
            set.via = Some(ViaRule {
                drill_nm: len(p, "HOLEWIDTH", r)?,
                diameter_nm: len(p, "WIDTH", r)?,
            });
        }
        "PolygonConnect" | "PlaneConnect" => {
            let plane = kind == "PlaneConnect";
            let style = p.get(if plane {
                "PLANECONNECTSTYLE"
            } else {
                "CONNECTSTYLE"
            });
            let style = match style.map(str::to_ascii_lowercase).as_deref() {
                Some("direct") => Connect::Solid,
                Some("noconnect") => Connect::None,
                _ => Connect::Thermal,
            };
            let thermal = style == Connect::Thermal;
            let (spokes, angle) = relief(p);
            set.connect = Some(ConnectRule {
                style: Some(style),
                gap_nm: thermal
                    .then(|| len(p, if plane { "RELIEFAIRGAP" } else { "AIRGAPWIDTH" }, r))
                    .flatten(),
                spoke_nm: thermal.then(|| len(p, "RELIEFCONDUCTORWIDTH", r)).flatten(),
                spokes: thermal.then_some(spokes).flatten(),
                angle: thermal.then_some(angle).flatten(),
            });
        }
        "PlaneClearance" => set.plane_clearance_nm = Some(len(p, "CLEARANCE", r)?),
        "DiffPairsRouting" => {
            set.pair = Some(PairRule {
                gap_nm: len(p, "MOSTFREQGAP", r).or_else(|| len(p, "TOPLAYER_PREFGAP", r)),
                width_nm: len(p, "PREFEREDWIDTH", r).or_else(|| len(p, "TOPLAYER_PREFWIDTH", r)),
                ..PairRule::default()
            });
        }
        "ViasUnderSMD" => {
            set.via_in_pad = Some(if p.yes("ALLOWED") {
                ViaInPad::Allowed
            } else {
                ViaInPad::Forbidden
            });
        }
        "SilkToSilkClearance" => set.silk_to_silk_nm = Some(len(p, "SILKTOSILKCLEARANCE", r)?),
        "MinimumSolderMaskSliver" => {
            set.mask_sliver_min_nm = Some(len(p, "MINSOLDERMASKWIDTH", r)?);
        }
        "SilkToSolderMaskClearance" => {
            set.silk_to_mask_nm = Some(len(p, "MINSILKSCREENTOMASKGAP", r)?);
        }
        _ => return None,
    }
    Some(set)
}

/// The rules whose scopes only a query says, as the board's scoped rules
/// (ryueda 16.C, #1549), in Altium's priority order: each kind's
/// priority 1 first, every rule its own priority, `1000 - k` for its
/// place `k`. A scope side of `All` is no scope. Each net its queries
/// name is given its reference by the board's nets (`refs`).
fn scoped(
    doc: &PcbDoc,
    mut compound: Vec<(
        &Props,
        &str,
        crate::query::Query,
        Option<crate::query::Query>,
    )>,
    b: &mut Board,
    refs: &BTreeMap<u16, NetRef>,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use crate::board::rules::Scoped;
    use crate::query::Query;
    compound.sort_by_key(|(p, ..)| p.int("PRIORITY"));
    // Each Altium net name (upper-cased) to the reference ryueda keys it by.
    let mut by_name: BTreeMap<String, NetRef> = BTreeMap::new();
    for (i, nr) in refs {
        if let Some(n) = doc.nets.get(usize::from(*i)).and_then(|n| n.get("NAME")) {
            by_name.insert(n.trim().to_uppercase(), nr.clone());
        }
    }
    fn nets_of(q: &Query, out: &mut Vec<String>) {
        match q {
            Query::Net(n) => out.push(n.clone()),
            Query::All(v) | Query::Any(v) => v.iter().for_each(|q| nets_of(q, out)),
            Query::Not(q) => nets_of(q, out),
            _ => {}
        }
    }
    let mut k = 0i64;
    for (p, kind, q1, q2) in compound {
        let Some(set) = scoped_set(kind, p, r) else {
            notes.push(rule_note(p, source, "scope"));
            continue;
        };
        let everything = Query::Everything(true);
        let (scope, scope2) = match (q1, q2) {
            (a, Some(b)) if b == everything => (a, None),
            (a, Some(b)) if a == everything => (b, None),
            (a, b) => (a, b),
        };
        // A plane's connect rule applies to planes alone, Altium's own
        // split (ryueda 16.C, Decision 4).
        let scope = match (kind, scope) {
            ("PlaneConnect", Query::Everything(true)) => Query::Kind(crate::query::Kind::Plane),
            ("PlaneConnect", q) => Query::All(vec![Query::Kind(crate::query::Kind::Plane), q]),
            (_, q) => q,
        };
        if matches!(kind, "PolygonConnect" | "PlaneConnect") && relief_unsaid(p) {
            notes.push(rule_note(p, source, "constraint"));
        }
        let mut names = Vec::new();
        nets_of(&scope, &mut names);
        if let Some(q) = &scope2 {
            nets_of(q, &mut names);
        }
        let mut nets = BTreeMap::new();
        let mut missing = None;
        for n in names {
            match by_name.get(&n.trim().to_uppercase()) {
                Some(nr) => {
                    nets.insert(n, nr.clone());
                }
                None => missing = Some(n),
            }
        }
        if let Some(n) = missing {
            notes.push(rule_note(p, source, "scope").with("condition", format!("InNet('{n}')")));
            continue;
        }
        let mut id = slug(p.get("NAME").unwrap_or(""));
        if b.scoped.contains_key(&id) {
            let base = id.clone();
            let mut n = 2;
            while b.scoped.contains_key(&format!("{base}-{n}")) {
                n += 1;
            }
            id = format!("{base}-{n}");
        }
        b.scoped.insert(
            id,
            crate::import::model::ScopedRule {
                rule: Scoped {
                    priority: 1000 - k,
                    scope,
                    scope2,
                    set,
                    label: Some(format!("Altium {}", p.get("NAME").unwrap_or(""))),
                },
                nets,
            },
        );
        k += 1;
    }
}

/// A note that `p` is a rule ryueda's rules don't hold (`reason`).
fn rule_note(p: &Props, source: &str, reason: &str) -> Note {
    Note::warning(
        Code::ImportRuleDropped,
        source,
        p.get("NAME").unwrap_or(""),
        &format!(
            "a {} rule ryueda's rules can't say ({}{})",
            p.get("RULEKIND").unwrap_or(""),
            p.get("SCOPE1EXPRESSION").unwrap_or(""),
            p.get("SCOPE2EXPRESSION")
                .map(|s| format!(", {s}"))
                .unwrap_or_default()
        ),
    )
    .with("name", p.get("NAME").unwrap_or(""))
    .with("kind", p.get("RULEKIND").unwrap_or(""))
    .with("expression", p.get("SCOPE1EXPRESSION").unwrap_or(""))
    .with("reason", reason)
}

/// Each pour's connection by the `PolygonConnect` rule that applies to
/// its net, a net's own before `All`, and a plane's clearance by
/// `PlaneClearance` (a plane's `PlaneConnect` is a scoped rule on planes
/// since ryueda 16.C). A pour's net is matched by its Altium names
/// (`refs`: the board's nets, each to the pad or rail ryueda keys it by),
/// so `InNet('GND')` finds GND's pour whatever keys it. A net's rule that
/// finds no pour is said (`no_pour`).
fn pours(
    doc: &PcbDoc,
    chosen: &BTreeMap<(String, Scope, Option<Scope>), &Props>,
    b: &mut Board,
    refs: &BTreeMap<u16, NetRef>,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use crate::board::pour::{Connect, ThermalRule};
    // Each net reference's Altium names (upper-cased).
    let mut names_of: BTreeMap<&NetRef, BTreeSet<String>> = BTreeMap::new();
    for (i, nr) in refs {
        if let Some(n) = doc.nets.get(usize::from(*i)).and_then(|n| n.get("NAME")) {
            names_of
                .entry(nr)
                .or_default()
                .insert(n.trim().to_uppercase());
        }
        if let NetRef::Rail(n) = nr {
            names_of.entry(nr).or_default().insert(n.to_uppercase());
        }
    }
    let mut used: BTreeSet<(String, Scope)> = BTreeSet::new();
    for (nr, pour) in b.pours.values_mut() {
        let names = names_of.get(&*nr).cloned().unwrap_or_default();
        let kind = if pour.whole {
            "PlaneConnect"
        } else {
            "PolygonConnect"
        };
        let own = chosen.iter().find(|((kd, s, _), _)| {
            kd == kind && matches!(s, Scope::Net(n) if names.contains(&n.trim().to_uppercase()))
        });
        if let Some(((kd, s, _), _)) = own {
            used.insert((kd.clone(), s.clone()));
        }
        let rule = own
            .or_else(|| {
                chosen
                    .iter()
                    .find(|((kd, s, _), _)| kd == kind && *s == Scope::All)
            })
            .map(|(_, p)| *p);
        if let Some(p) = rule {
            let style_key = if pour.whole {
                "PLANECONNECTSTYLE"
            } else {
                "CONNECTSTYLE"
            };
            if p.get(style_key)
                .is_some_and(|v| v.eq_ignore_ascii_case("Direct"))
            {
                pour.connect = Connect::Solid;
                pour.thermal = None;
            } else {
                let gap = if pour.whole {
                    "RELIEFAIRGAP"
                } else {
                    "AIRGAPWIDTH"
                };
                if let (Some(gap_nm), Some(spoke_nm)) =
                    (len(p, gap, r), len(p, "RELIEFCONDUCTORWIDTH", r))
                {
                    pour.thermal = Some(ThermalRule { gap_nm, spoke_nm });
                }
                // A net's own rule's entries and angle on its pour (ryueda
                // 16.C); `All`'s are the board's rule set's.
                if own.is_some() {
                    (pour.spokes, pour.spoke_angle) = relief(p);
                }
            }
        }
        if pour.whole
            && let Some(p) = chosen
                .iter()
                .find(|((kd, s, _), _)| kd == "PlaneClearance" && *s == Scope::All)
                .map(|(_, p)| *p)
        {
            pour.clearance_nm = len(p, "CLEARANCE", r);
        }
    }
    for ((kd, s, _), p) in chosen {
        if matches!(s, Scope::Net(_))
            && matches!(kd.as_str(), "PolygonConnect" | "PlaneConnect")
            && !used.contains(&(kd.clone(), s.clone()))
        {
            notes.push(rule_note(p, source, "no_pour"));
        }
    }
}

/// The preset no stricter than the board as drawn and its rules (as
/// 11.A's KiCad preset is): clearances, widths, drills and vias.
fn preset(b: &mut Board, _r: &mut Rounding) {
    let p = &mut b.preset;
    let sets: Vec<&RuleSet> = std::iter::once(&b.rules)
        .chain(b.class_rules.values())
        .chain(b.scoped.values().map(|x| &x.rule.set))
        .collect();
    for s in &sets {
        if let Some(c) = s.clearance_nm {
            p.clearance_nm = p.clearance_nm.min(c);
        }
        if let Some(w) = s.track_width_nm {
            p.track_width_min_nm = p.track_width_min_nm.min(w);
        }
        if let Some(v) = &s.via {
            p.drill_min_nm = p.drill_min_nm.min(v.drill_nm);
            p.via_diameter_min_nm = p.via_diameter_min_nm.min(v.diameter_nm);
        }
        if let Some(h) = s.hole_clearance_nm {
            p.hole_spacing_nm = p.hole_spacing_nm.min(h);
        }
        if let Some(e) = s.edge_clearance_nm {
            p.edge_clearance_nm = p.edge_clearance_nm.min(e);
        }
        // The source's mask sliver rule (ryueda 23.C, #1763): gbpp's is 0.
        if let Some(m) = s.mask_sliver_min_nm {
            p.mask_bridge_nm = p.mask_bridge_nm.min(m);
        }
    }
    for (_, t) in b.tracks.values() {
        p.track_width_min_nm = p.track_width_min_nm.min(t.width_nm);
    }
    for (_, pour) in b.pours.values() {
        if let Some(w) = pour.min_width_nm {
            p.track_width_min_nm = p.track_width_min_nm.min(w);
        }
        if let Some(c) = pour.clearance_nm {
            p.clearance_nm = p.clearance_nm.min(c);
        }
        if let Some(t) = &pour.thermal {
            p.clearance_nm = p.clearance_nm.min(t.gap_nm);
            p.track_width_min_nm = p.track_width_min_nm.min(t.spoke_nm);
        }
    }
    for s in &sets {
        if let Some(pr) = &s.pour {
            if let Some(g) = pr.thermal_gap_nm {
                p.clearance_nm = p.clearance_nm.min(g);
            }
            if let Some(w) = pr.thermal_spoke_nm {
                p.track_width_min_nm = p.track_width_min_nm.min(w);
            }
        }
    }
    for (_, h) in b.holes.values() {
        p.drill_min_nm = p.drill_min_nm.min(h.drill_nm);
        p.drill_max_nm = p.drill_max_nm.max(h.drill_nm);
    }
    for (_, v) in b.vias.values() {
        p.drill_min_nm = p.drill_min_nm.min(v.drill_nm);
        p.drill_max_nm = p.drill_max_nm.max(v.drill_nm);
        p.via_diameter_min_nm = p.via_diameter_min_nm.min(v.diameter_nm);
        p.via_annular_ring_min_nm = p
            .via_annular_ring_min_nm
            .min((v.diameter_nm - v.drill_nm) / 2);
    }
    if let Some(s) = &b.stackup {
        p.board_thickness_nm = s.thickness();
    }
}

/// `Classes6`' net classes (kind 0, not a superclass): each a class of
/// the design, its member nets in it (a net in a class already keeps its
/// first, noted). `DifferentialPairs6`' pairs: their nets paired.
fn classes(doc: &PcbDoc, design: &mut Design, source: &str, notes: &mut Vec<Note>) {
    for c in &doc.classes {
        if c.int("KIND") != 0 || c.yes("SUPERCLASS") {
            continue;
        }
        let Some(name) = c.get("NAME").map(str::trim).filter(|n| !n.is_empty()) else {
            continue;
        };
        let members: BTreeSet<String> = (0..10_000)
            .map_while(|i| c.get(&format!("M{i}")))
            .map(|m| m.trim().to_uppercase())
            .collect();
        if members.is_empty() {
            continue;
        }
        design.classes.entry(name.to_owned()).or_default();
        for b in design.blocks.values_mut() {
            for n in b.nets.values_mut() {
                if !members.contains(&n.name.to_uppercase()) {
                    continue;
                }
                match &n.class {
                    Some(held) if held != name => notes.push(
                        Note::warning(
                            Code::ImportIgnored,
                            source,
                            &n.name,
                            &format!("in classes {held} and {name}: ryueda's nets are in one, the first kept"),
                        )
                        .with("field", "net.class"),
                    ),
                    _ => n.class = Some(name.to_owned()),
                }
            }
        }
    }
    for p in &doc.pairs {
        let (Some(pos), Some(neg)) = (p.get("POSITIVENETNAME"), p.get("NEGATIVENETNAME")) else {
            continue;
        };
        let (pos, neg) = (pos.trim().to_uppercase(), neg.trim().to_uppercase());
        for b in design.blocks.values_mut() {
            let find = |name: &str| {
                b.nets
                    .iter()
                    .find(|(_, n)| n.name.to_uppercase() == name)
                    .map(|(k, _)| k.clone())
            };
            let (Some(kp), Some(kn)) = (find(&pos), find(&neg)) else {
                continue;
            };
            if let Some(n) = b.nets.get_mut(&kp) {
                n.pair = Some((kn.clone(), crate::conn::Polarity::P));
            }
            if let Some(n) = b.nets.get_mut(&kn) {
                n.pair = Some((kp.clone(), crate::conn::Polarity::N));
            }
        }
    }
}

/// `Classes6`' pair classes (kind 6): each a ryueda class of its pairs'
/// nets, for the pair rule (a net already in a class keeps it); by the
/// pair class's name.
fn pair_classes(doc: &PcbDoc, design: &mut Design) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let pair_nets: BTreeMap<String, [String; 2]> = doc
        .pairs
        .iter()
        .filter_map(|p| {
            Some((
                p.get("NAME")?.trim().to_uppercase(),
                [
                    p.get("POSITIVENETNAME")?.trim().to_uppercase(),
                    p.get("NEGATIVENETNAME")?.trim().to_uppercase(),
                ],
            ))
        })
        .collect();
    for c in &doc.classes {
        if c.int("KIND") != 6 || c.yes("SUPERCLASS") {
            continue;
        }
        let Some(name) = c.get("NAME").map(str::trim).filter(|n| !n.is_empty()) else {
            continue;
        };
        let nets: BTreeSet<String> = (0..10_000)
            .map_while(|i| c.get(&format!("M{i}")))
            .filter_map(|m| pair_nets.get(&m.trim().to_uppercase()))
            .flatten()
            .cloned()
            .collect();
        if nets.is_empty() {
            continue;
        }
        design.classes.entry(name.to_owned()).or_default();
        for b in design.blocks.values_mut() {
            for n in b.nets.values_mut() {
                if n.class.is_none() && nets.contains(&n.name.to_uppercase()) {
                    n.class = Some(name.to_owned());
                }
            }
        }
        out.insert(name.to_owned(), name.to_owned());
    }
    out
}

#[cfg(test)]
mod tests {

    /// ryueda 16.C (#1549): Altium's scope expressions become queries,
    /// or name the clause that can't be.
    #[test]
    fn altium_scopes_become_queries() {
        use crate::query::{Kind, Query};
        let l = |n: &str| match n {
            "TopLayer" => Some("top".to_owned()),
            "BottomLayer" => Some("bottom".to_owned()),
            _ => None,
        };
        assert_eq!(query("All", &l), Ok(Query::Everything(true)));
        assert_eq!(query("InNet('GND')", &l), Ok(Query::Net("GND".into())));
        assert_eq!(
            query("innetclass('Power')", &l),
            Ok(Query::Class("Power".into()))
        );
        assert_eq!(query("IsVia", &l), Ok(Query::Kind(Kind::Via)));
        assert_eq!(query("IsPad", &l), Ok(Query::Kind(Kind::Pad)));
        assert_eq!(query("IsPolygon", &l), Ok(Query::Kind(Kind::Pour)));
        assert_eq!(
            query("OnLayer('TopLayer')", &l),
            Ok(Query::Layer(vec!["top".into()]))
        );
        assert_eq!(query("InComponent('U1')", &l), Ok(Query::Part("U1".into())));
        // gbpp's polygon rules (#1549): the outer layers by keyword, and
        // a polygon's own copper.
        assert_eq!(query("OnTop", &l), Ok(Query::Layer(vec!["top".into()])));
        assert_eq!(
            query("OnBottom", &l),
            Ok(Query::Layer(vec!["bottom".into()]))
        );
        assert_eq!(query("InPolygon", &l), Ok(Query::Kind(Kind::Pour)));
        assert_eq!(
            query("InPolygon And (OnBottom Or OnTop)", &l),
            Ok(Query::All(vec![
                Query::Kind(Kind::Pour),
                Query::Any(vec![
                    Query::Layer(vec!["bottom".into()]),
                    Query::Layer(vec!["top".into()])
                ])
            ]))
        );
        assert_eq!(
            query("Not (OnTop  Or OnBottom )", &l),
            Ok(Query::Not(Box::new(Query::Any(vec![
                Query::Layer(vec!["top".into()]),
                Query::Layer(vec!["bottom".into()])
            ]))))
        );
        assert_eq!(
            query("InNet('GND') and (IsVia or IsPad)", &l),
            Ok(Query::All(vec![
                Query::Net("GND".into()),
                Query::Any(vec![Query::Kind(Kind::Via), Query::Kind(Kind::Pad)])
            ]))
        );
        assert_eq!(
            query("not IsVia", &l),
            Ok(Query::Not(Box::new(Query::Kind(Kind::Via))))
        );
        assert_eq!(
            query("NOT InNet('A') OR InNet('B') AND IsVia", &l),
            Ok(Query::Any(vec![
                Query::Not(Box::new(Query::Net("A".into()))),
                Query::All(vec![Query::Net("B".into()), Query::Kind(Kind::Via)])
            ]))
        );
        assert_eq!(
            query("InNet('GND') AND OnLayer('Mid9')", &l),
            Err("OnLayer('Mid9')".into())
        );
        assert_eq!(
            query("IsVia or HasFootprint('X')", &l),
            Err("HasFootprint('X')".into())
        );
        assert_eq!(
            query("InNet('GND') and AsMils(10) > 2", &l),
            Err("AsMils(10)".into())
        );
        assert_eq!(query("InNet('GND'", &l), Err("InNet('GND'".into()));
        assert_eq!(query("(IsVia", &l), Err(String::new()));
    }
    use super::*;
    use crate::import::model::{Block, Key, Net};

    fn props(s: &str) -> Props {
        Props(
            s.split('|')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_ascii_uppercase(), v.to_owned()))
                .collect(),
        )
    }

    /// gbpp writes its relief angle `90 Angle` (#1549); the fixture
    /// `45 Degree`.
    #[test]
    fn relief_angles_are_read_in_either_unit() {
        assert_eq!(
            relief(&props("RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle")),
            (Some(4), Some(0))
        );
        assert_eq!(
            relief(&props("POLYGONRELIEFANGLE=45 Angle")),
            (None, Some(45))
        );
        assert_eq!(
            relief(&props("POLYGONRELIEFANGLE=45 Degree")),
            (None, Some(45))
        );
        assert!(!relief_unsaid(&props(
            "RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle"
        )));
        assert!(relief_unsaid(&props("POLYGONRELIEFANGLE=30 Angle")));
    }

    #[test]
    fn scopes_are_read_as_far_as_ryueda_can_say_them() {
        assert_eq!(scope("All"), Some(Scope::All));
        assert_eq!(
            scope(" InNetClass('50R') "),
            Some(Scope::Class("50R".into()))
        );
        assert_eq!(scope("InNet('GND')"), Some(Scope::Net("GND".into())));
        assert_eq!(
            scope("InDifferentialPairClass('USB')"),
            Some(Scope::PairClass("USB".into()))
        );
        assert_eq!(scope("InNet('GND') AND InPoly"), None);
        assert_eq!(scope("InNetClass('50R') OR InNetClass('FANOUT')"), None);
        assert_eq!(scope("IsPad"), None);
    }

    fn design() -> Design {
        let mut b = Block::default();
        for n in ["VCC", "GND", "SIG"] {
            b.nets.insert(
                Key::new("net", n),
                Net {
                    name: n.into(),
                    ..Net::default()
                },
            );
        }
        Design {
            name: "d".into(),
            root: Key::new("block", "/"),
            blocks: [(Key::new("block", "/"), b)].into(),
            rails: Default::default(),
            classes: Default::default(),
            harnesses: Default::default(),
        }
    }

    fn board() -> Board {
        Board {
            name: "b".into(),
            outline: crate::board::file::Contour {
                start: [0, 0],
                edges: Vec::new(),
            },
            cutouts: Vec::new(),
            stackup: None,
            preset: crate::board::preset::base_for(2),
            rules: Default::default(),
            class_rules: BTreeMap::new(),
            scoped: BTreeMap::new(),
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            via_in_pad_from: None,
        }
    }

    #[test]
    fn a_nets_connect_rule_finds_its_pour_whatever_keys_the_net() {
        // GND has placed pads, so the import keys it by a pad, not a
        // rail: its own Direct rule still applies over All's relief, and
        // a net's rule that finds no pour is said.
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Connect, Pour};
        use crate::import::model::NetRef;
        let doc = PcbDoc {
            nets: vec![props("|NAME=GND"), props("|NAME=VCC")],
            rules: vec![
                props(
                    "|RULEKIND=PolygonConnect|NAME=PCAll|PRIORITY=3|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|AIRGAPWIDTH=10mil|RELIEFCONDUCTORWIDTH=10mil",
                ),
                props(
                    "|RULEKIND=PolygonConnect|NAME=PCGnd|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct",
                ),
                props(
                    "|RULEKIND=PolygonConnect|NAME=PCNope|PRIORITY=2|SCOPE1EXPRESSION=InNet('NOPE')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct",
                ),
            ],
            ..PcbDoc::default()
        };
        let pad = |c: &str| NetRef::Pad(vec![Key::new("component", c)], "1".into());
        let refs: BTreeMap<u16, NetRef> = [(0, pad("U1")), (1, pad("U2"))].into();
        let mut b = board();
        for (k, nr) in [("g", pad("U1")), ("v", pad("U2"))] {
            let mut p = Pour::whole("", CopperLayer::Top);
            p.whole = false;
            b.pours.insert(Key::new("pour", k), (nr, p));
        }
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut design(),
            &mut b,
            &refs,
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        let g = &b.pours[&Key::new("pour", "g")].1;
        let v = &b.pours[&Key::new("pour", "v")].1;
        assert_eq!(
            (g.connect, g.thermal),
            (Connect::Solid, None),
            "GND's own rule"
        );
        assert_eq!(v.connect, Connect::Thermal, "All's relief");
        assert!(v.thermal.is_some());
        let said: Vec<(&serde_json::Value, &serde_json::Value)> = notes
            .iter()
            .map(|n| (&n.0.error.details["name"], &n.0.error.details["reason"]))
            .collect();
        assert_eq!(said, [(&"PCNope".into(), &"no_pour".into())]);
    }

    #[test]
    fn a_minimum_annular_ring_rule_is_the_presets() {
        // Altium's MinimumAnnularRing, all-scoped and enabled, is the
        // preset's pad ring; apply says so, so the board doesn't put the
        // source's least ring in its place (review of PR #1598). Without
        // one, apply says it saw none.
        let ring = |rules: Vec<Props>| {
            let doc = PcbDoc {
                rules,
                ..PcbDoc::default()
            };
            let mut b = board();
            let took = apply(
                &doc,
                &mut design(),
                &mut b,
                &BTreeMap::new(),
                "b",
                &mut Vec::new(),
                &mut Rounding::default(),
            );
            (took, b.preset.annular_ring_min_nm)
        };
        let base = board().preset.annular_ring_min_nm;
        assert_eq!(ring(Vec::new()), (false, base));
        assert_eq!(
            ring(vec![props(
                "|RULEKIND=MinimumAnnularRing|NAME=AR|PRIORITY=1|SCOPE1EXPRESSION=All|MINIMUMRING=4mil",
            )]),
            (true, 101_600)
        );
        // Disabled, or scoped to less than all: not the preset's.
        assert!(!ring(vec![props(
            "|RULEKIND=MinimumAnnularRing|NAME=AR|PRIORITY=1|ENABLED=FALSE|SCOPE1EXPRESSION=All|MINIMUMRING=4mil",
        )])
        .0);
        assert!(!ring(vec![props(
            "|RULEKIND=MinimumAnnularRing|NAME=AR|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('PWR')|MINIMUMRING=4mil",
        )])
        .0);
    }

    #[test]
    fn rules_map_by_kind_and_scope_the_lowest_priority_winning() {
        let doc = PcbDoc {
            classes: vec![
                props("|KIND=0|NAME=PWR|M0=VCC|M1=GND"),
                props("|KIND=0|NAME=All Nets|SUPERCLASS=TRUE"),
            ],
            rules: vec![
                props(
                    "|RULEKIND=Clearance|NAME=C1|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=6mil",
                ),
                props(
                    "|RULEKIND=Clearance|NAME=C2|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('PWR')|SCOPE2EXPRESSION=All|GAP=20mil",
                ),
                props(
                    "|RULEKIND=Width|NAME=W1|PRIORITY=2|SCOPE1EXPRESSION=All|MINLIMIT=5mil|PREFEREDWIDTH=8mil",
                ),
                props(
                    "|RULEKIND=Width|NAME=W2|PRIORITY=1|SCOPE1EXPRESSION=All|MINLIMIT=4mil|PREFEREDWIDTH=6mil",
                ),
                props(
                    "|RULEKIND=RoomDefinition|NAME=R|PRIORITY=1|SCOPE1EXPRESSION=InComponentClass('x')",
                ),
                props(
                    "|RULEKIND=Clearance|NAME=C3|PRIORITY=3|ENABLED=FALSE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=1mil",
                ),
                props(
                    "|RULEKIND=RoutingVias|NAME=V|PRIORITY=1|SCOPE1EXPRESSION=All|WIDTH=24mil|HOLEWIDTH=12mil",
                ),
            ],
            ..PcbDoc::default()
        };
        let mut d = design();
        let mut b = board();
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut d,
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.clearance_nm, Some(152_400));
        assert_eq!(b.class_rules["PWR"].clearance_nm, Some(508_000));
        assert_eq!(b.rules.track_width_nm, Some(152_400), "W2 wins");
        assert_eq!(
            b.rules.via,
            Some(ViaRule {
                drill_nm: 304_800,
                diameter_nm: 609_600
            })
        );
        let net = |n: &str| {
            d.blocks.values().next().unwrap().nets[&Key::new("net", n)]
                .class
                .clone()
        };
        assert_eq!(net("VCC").as_deref(), Some("PWR"));
        assert_eq!(net("SIG"), None);
        let reasons: Vec<&str> = notes
            .iter()
            .map(|n| n.0.error.details["reason"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(
            reasons.iter().filter(|r| **r == "lower_priority").count(),
            1
        );
        assert_eq!(reasons.iter().filter(|r| **r == "kind").count(), 1);
        assert!(b.preset.clearance_nm <= 152_400);
    }

    #[test]
    fn vias_under_smd_is_the_via_in_pad_rule_at_its_scope() {
        // ryueda 16.A (work item 21385): Allowed becomes `allowed`, not
        // allowed `forbidden`; a class's rule is the class's.
        let doc = PcbDoc {
            classes: vec![props("|KIND=0|NAME=PWR|M0=VCC|M1=GND")],
            rules: vec![
                props(
                    "|RULEKIND=ViasUnderSMD|NAME=VU|PRIORITY=2|SCOPE1EXPRESSION=All|ALLOWED=FALSE",
                ),
                props(
                    "|RULEKIND=ViasUnderSMD|NAME=VUP|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('PWR')|ALLOWED=TRUE",
                ),
            ],
            ..PcbDoc::default()
        };
        let mut d = design();
        let mut b = board();
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut d,
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.via_in_pad, Some(ViaInPad::Forbidden));
        // ryueda 23.C (#1709): where the rule came from.
        assert_eq!(
            b.via_in_pad_from,
            Some(crate::import::model::ViaInPadFrom::Rule {
                source: "b".into(),
                said: "ViasUnderSMD".into(),
            })
        );
        assert_eq!(b.class_rules["PWR"].via_in_pad, Some(ViaInPad::Allowed));
        assert!(notes.is_empty(), "{notes:?}");
        // A disabled one is skipped, the preset's default kept.
        let doc = PcbDoc {
            rules: vec![props(
                "|RULEKIND=ViasUnderSMD|NAME=VU|PRIORITY=1|ENABLED=FALSE|SCOPE1EXPRESSION=All|ALLOWED=TRUE",
            )],
            ..PcbDoc::default()
        };
        let mut b = board();
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut Vec::new(),
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.via_in_pad, None);
        // ryueda 23.C (#1709): no rule, and Altium never judges them.
        assert_eq!(
            b.via_in_pad_from,
            Some(crate::import::model::ViaInPadFrom::Unchecked {
                source: "b".into(),
                why: "Altium Designer doesn't check via-in-pad without a ViasUnderSMD rule".into(),
            })
        );
    }

    #[test]
    fn silk_and_sliver_rules_are_carried_at_their_scope() {
        // ryueda 23.C (#1763): the owner's minimal-clean's two rules, a
        // class's too, and a compound scope as a scoped rule.
        let doc = PcbDoc {
            classes: vec![props("|KIND=0|NAME=PWR|M0=VCC|M1=GND")],
            rules: vec![
                props(
                    "|RULEKIND=SilkToSilkClearance|NAME=SS|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|SILKTOSILKCLEARANCE=10mil",
                ),
                props(
                    "|RULEKIND=MinimumSolderMaskSliver|NAME=MS|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MINSOLDERMASKWIDTH=10mil",
                ),
                props(
                    "|RULEKIND=MinimumSolderMaskSliver|NAME=MSP|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('PWR')|MINSOLDERMASKWIDTH=4mil",
                ),
                props(
                    "|RULEKIND=SilkToSilkClearance|NAME=SSV|PRIORITY=1|SCOPE1EXPRESSION=IsVia or IsPad|SILKTOSILKCLEARANCE=6mil",
                ),
                props("|RULEKIND=MinimumSolderMaskSliver|NAME=MSX|PRIORITY=2|SCOPE1EXPRESSION=All"),
            ],
            ..PcbDoc::default()
        };
        let mut d = design();
        let mut b = board();
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut d,
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.silk_to_silk_nm, Some(254_000));
        assert_eq!(b.rules.mask_sliver_min_nm, Some(254_000));
        assert_eq!(b.class_rules["PWR"].mask_sliver_min_nm, Some(101_600));
        let ssv = &b.scoped["altium-ssv"].rule;
        assert_eq!(ssv.set.silk_to_silk_nm, Some(152_400));
        // No value and a lower priority: MS wins, MSX is said.
        let reasons: Vec<(&str, &str)> = notes
            .iter()
            .map(|n| {
                (
                    n.0.error.details["item"].as_str().unwrap_or(""),
                    n.0.error.details["reason"].as_str().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(reasons, [("MSX", "lower_priority")], "{notes:?}");
    }

    #[test]
    fn silk_and_sliver_rules_keep_their_second_scope() {
        // ryueda 23.C review: Altium judges both between two objects, so
        // a rule scoped `All`/`InComponent('J1')` is J1's, never the
        // board's, and doesn't beat the board-wide rule on priority.
        let doc = PcbDoc {
            rules: vec![
                props(
                    "|RULEKIND=SilkToSilkClearance|NAME=SSA|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|SILKTOSILKCLEARANCE=10mil",
                ),
                props(
                    "|RULEKIND=SilkToSilkClearance|NAME=SSJ|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=InComponent('J1')|SILKTOSILKCLEARANCE=2mil",
                ),
                props(
                    "|RULEKIND=MinimumSolderMaskSliver|NAME=MSA|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MINSOLDERMASKWIDTH=10mil",
                ),
                props(
                    "|RULEKIND=MinimumSolderMaskSliver|NAME=MSJ|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=InComponent('J1')|MINSOLDERMASKWIDTH=2mil",
                ),
            ],
            ..PcbDoc::default()
        };
        let mut b = board();
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(b.rules.silk_to_silk_nm, Some(254_000));
        assert_eq!(b.rules.mask_sliver_min_nm, Some(254_000));
        let ssj = &b.scoped["altium-ssj"].rule;
        assert_eq!(ssj.scope, crate::query::Query::Part("J1".into()));
        assert_eq!(ssj.scope2, None);
        assert_eq!(ssj.set.silk_to_silk_nm, Some(50_800));
        let msj = &b.scoped["altium-msj"].rule;
        assert_eq!(msj.scope, crate::query::Query::Part("J1".into()));
        assert_eq!(msj.set.mask_sliver_min_nm, Some(50_800));
    }

    #[test]
    fn silk_to_mask_is_scoped_by_its_silk_side() {
        // ryueda 23.C (#1763, plan 1561 Decision 2): the first object is
        // the mask opening; `IsPad` or `All` there is every opening, and
        // the second scope is the silk's.
        let rule = |name: &str, s1: &str, s2: &str, gap: &str| {
            props(&format!(
                "|RULEKIND=SilkToSolderMaskClearance|NAME={name}|PRIORITY=1|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION={s2}|MINSILKSCREENTOMASKGAP={gap}|CLEARANCETOEXPOSEDCOPPER=TRUE"
            ))
        };
        let doc = PcbDoc {
            rules: vec![
                rule("SM", "IsPad", "All", "10mil"),
                rule("SMU", "IsPad", "InComponent('U1')", "4mil"),
                rule("SMV", "IsVia", "All", "2mil"),
            ],
            ..PcbDoc::default()
        };
        let mut b = board();
        let mut notes = Vec::new();
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.silk_to_mask_nm, Some(254_000));
        let u1 = &b.scoped["altium-smu"].rule;
        assert_eq!(u1.set.silk_to_mask_nm, Some(101_600));
        assert_eq!(u1.scope, crate::query::Query::Part("U1".into()));
        let dropped: Vec<&str> = notes
            .iter()
            .map(|n| n.0.error.details["item"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(dropped, ["SMV"], "{notes:?}");
    }

    #[test]
    fn fanout_under_pads_is_no_via_in_pad_rule() {
        // Design 1509 (23.C): Fanout Control's "Under Pads" is a fanout
        // preference, not a rule that vias may sit in pads.
        let doc = PcbDoc {
            rules: vec![props(
                "|RULEKIND=FanoutControl|NAME=FU|PRIORITY=1|SCOPE1EXPRESSION=All|FANOUTSTYLE=UnderPads|FANOUTDIRECTION=Alternating",
            )],
            ..PcbDoc::default()
        };
        let mut b = board();
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut Vec::new(),
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.via_in_pad, None);
        assert!(b.scoped.values().all(|s| s.rule.set.via_in_pad.is_none()));
    }

    #[test]
    fn the_preset_is_no_stricter_than_the_sources_sliver_rule() {
        // ryueda 23.C (#1763): gbpp states a 0 mil sliver; the board's
        // own preset's floor comes down to it, as for clearances, so the
        // rule isn't a fault under the preset.
        let doc = PcbDoc {
            rules: vec![props(
                "|RULEKIND=MinimumSolderMaskSliver|NAME=MS|PRIORITY=1|SCOPE1EXPRESSION=All|MINSOLDERMASKWIDTH=0mil",
            )],
            ..PcbDoc::default()
        };
        let mut b = board();
        assert!(b.preset.mask_bridge_nm > 0);
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut Vec::new(),
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.mask_sliver_min_nm, Some(0));
        assert_eq!(b.preset.mask_bridge_nm, 0);
    }
}
