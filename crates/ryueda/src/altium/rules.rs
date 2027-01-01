//! An Altium board's rules (`Rules6`), classes (`Classes6`) and pairs
//! (`DifferentialPairs6`) mapped onto ryueda's rule sets, preset, pours
//! and design, where ryueda says the same thing (AltiumSharp
//! `PcbRule.cs`, `PcbRuleKinds.cs`, MIT; Altium's query documentation for
//! scopes; observed on the pinned boards, 517 rules). A rule whose kind
//! or scope ryueda can't say is `import_rule_dropped`, never
//! approximated; a disabled one is skipped.

use super::kinds::{self, Read};
use super::pcb::{self, PcbDoc};
use super::records::Props;
use super::units::{self, Rounding};
use crate::board::file::CopperLayer;
use crate::board::rules::{
    ComponentSpacing, MaskRule, PairRule, PasteRule, PourRule, RuleSet, ViaInPad, ViaMask, ViaRule,
};
use crate::error::Code;
use crate::import::account::Account;
use crate::import::model::{Board, Design, Key, NetRef, Note, ViaInPadFrom};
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
    query_with(expr, layer, &|_, _| None)
}

/// What a word and its arguments mean on a board ([`Words`]).
type Extra<'a> = &'a dyn Fn(&str, &str) -> Option<crate::query::Query>;

/// [`query`], a word it doesn't know asked of `extra` by its lower-cased
/// name and one argument (ryueda 16.J); a word given several arguments is
/// any of them.
pub fn query_with(
    expr: &str,
    layer: &dyn Fn(&str) -> Option<String>,
    extra: Extra<'_>,
) -> Result<crate::query::Query, String> {
    let toks = lex(expr)?;
    let mut p = Parser {
        toks: &toks,
        at: 0,
        src: expr,
        layer,
        extra,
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
    extra: Extra<'a>,
}

impl Parser<'_> {
    /// The quoted arguments of a word whose parenthesis is at `at`,
    /// separated by commas, and the place past them.
    fn arguments(&self) -> Option<(Vec<String>, usize)> {
        let mut at = self.at + 1;
        let mut out = Vec::new();
        loop {
            match self.toks.get(at) {
                Some((Tok::Str(a), _)) => out.push(a.clone()),
                _ => return None,
            }
            match self.toks.get(at + 1) {
                Some((Tok::Close, _)) => return Some((out, at + 2)),
                Some((Tok::Word(w), _)) if w == "," => at += 2,
                _ => return None,
            }
        }
    }

    /// What word `w` means of one argument, or of none.
    fn named(&self, w: &str, arg: Option<String>) -> Option<crate::query::Query> {
        use crate::query::{Kind, Query};
        let layer = |n: &str| (self.layer)(n).map(|l| Query::Layer(vec![l]));
        match (w, arg) {
            ("all", None) => Some(Query::Everything(true)),
            ("innet", Some(a)) => Some(Query::Net(a)),
            ("innetclass", Some(a)) => Some(Query::Class(a)),
            ("incomponent", Some(a)) => Some(Query::Part(a)),
            ("onlayer", Some(a)) => layer(&a),
            ("isvia", None) => Some(Query::Kind(Kind::Via)),
            ("ispad", None) => Some(Query::Kind(Kind::Pad)),
            ("issmdpad", None) => Some(Query::Kind(Kind::SmdPad)),
            ("isthrupad", None) => Some(Query::Kind(Kind::ThPad)),
            ("istrack", None) => Some(Query::Kind(Kind::Track)),
            ("isarc", None) => Some(Query::Kind(Kind::Arc)),
            ("ispolygon", None) => Some(Query::Kind(Kind::Pour)),
            // The outer layers by keyword, and a polygon's own copper
            // (gbpp's polygon rules, #1549).
            ("ontop" | "ontoplayer", None) => layer("TopLayer"),
            ("onbottom" | "onbottomlayer", None) => layer("BottomLayer"),
            ("inpolygon", None) => Some(Query::Kind(Kind::Pour)),
            // Every pad there is: the class Altium keeps itself.
            ("inpadclass", Some(a)) if a.trim().eq_ignore_ascii_case("All Pads") => {
                Some(Query::Kind(Kind::Pad))
            }
            (w, a) => (self.extra)(w, a.as_deref().unwrap_or("")),
        }
    }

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
        use crate::query::Query;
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
                let args = if matches!(self.toks.get(self.at), Some((Tok::Open, _))) {
                    match self.arguments() {
                        Some((v, end)) => {
                            self.at = end;
                            v.into_iter().map(Some).collect()
                        }
                        None => {
                            // Not quoted arguments: the clause to its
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
                    vec![None]
                };
                let w = w.to_ascii_lowercase();
                let mut of: Option<Vec<Query>> =
                    args.into_iter().map(|a| self.named(&w, a)).collect();
                let q = of.as_mut().map(|v| match v.len() {
                    1 => v.remove(0),
                    _ => Query::Any(std::mem::take(v)),
                });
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

/// The kinds read here; the rest are [`kinds::read`]'s.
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
    let mut compound: Vec<Compound> = Vec::new();
    let drop = |p: &Props, notes: &mut Vec<Note>, reason: &str| {
        notes.push(rule_note(p, source, reason));
    };
    // What became of each rule (ryueda 16.J).
    let mut account = Account::new(source);
    let mut took: Took = BTreeMap::new();
    let layers = super::board::layers(
        &doc.board,
        source,
        &mut Vec::new(),
        &mut Rounding::default(),
    )
    .map_or_else(
        |_| [(1, CopperLayer::Top), (32, CopperLayer::Bottom)].into(),
        |l| l.copper,
    );
    let drill_pairs = kinds::drill_pairs(&doc.board, &layers);
    let words = Words::new(doc, &layers, &pair_classes);
    let layer = |n: &str| words.layer(n);
    let extra = |w: &str, a: &str| words.of(w, a);
    let query = |e: &str| query_with(e, &layer, &extra);
    let by_name = nets_by_name(doc, refs);
    rooms(doc, b, &query, &words, &mut took, source, notes, r);
    // Of each kind whose rules Altium ranks, the priority of its rule for
    // everything: one ranked below it applies to nothing.
    let mut over: BTreeMap<String, i64> = BTreeMap::new();
    for p in doc.rules.iter().filter(|p| enabled(p)) {
        let all = |k: &str| {
            p.get(k)
                .is_none_or(|v| v.trim().is_empty() || v.trim().eq_ignore_ascii_case("All"))
        };
        if all("SCOPE1EXPRESSION") && all("SCOPE2EXPRESSION") {
            let kind = p.get("RULEKIND").unwrap_or("").to_ascii_lowercase();
            let at = over.entry(kind).or_insert(i64::MAX);
            *at = (*at).min(p.int("PRIORITY"));
        }
    }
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
        let kind = p.get("RULEKIND").unwrap_or("").to_owned();
        let name = p.get("NAME").unwrap_or("");
        if !enabled(p) {
            account.disabled(name);
            continue;
        }
        took.entry(std::ptr::from_ref(p)).or_insert(false);
        account.open(name, &kind);
        if kind.eq_ignore_ascii_case("RoomDefinition") {
            continue;
        }
        // Lengths matched are each group's own, whatever its rank.
        if !kind.eq_ignore_ascii_case("MatchedLengths")
            && over
                .get(&kind.to_ascii_lowercase())
                .is_some_and(|at| p.int("PRIORITY") > *at)
        {
            drop(p, notes, "lower_priority");
            continue;
        }
        match kinds::read(&kind, p, &layers, &drill_pairs, r) {
            Read::Other => {}
            other => {
                match new_kind(other, p, b, &query, &words, &by_name, source, notes) {
                    New::Mapped => _ = took.insert(p, true),
                    New::Nothing => _ = took.remove(&std::ptr::from_ref(p)),
                    New::Dropped => {}
                    New::Scoped(q, set) => compound.push(Compound {
                        p,
                        kind: "",
                        q1: q,
                        q2: None,
                        set: Some(*set),
                    }),
                }
                continue;
            }
        }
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
            match (query(e1), e2.map(query).transpose()) {
                (Ok(q1), Ok(q2)) => compound.push(Compound::new(p, k, q1, q2)),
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
                _ => match query(e1) {
                    Ok(q) => q,
                    Err(c) => {
                        notes.push(rule_note(p, source, "scope").with("condition", &c));
                        continue;
                    }
                },
            };
            compound.push(Compound::new(p, k, q, None));
            continue;
        }
        // A polygon's connection by what it meets (`SMDPAD.CONNECTSTYLE`…):
        // a scoped rule for each (ryueda 16.J).
        if *k == "PolygonConnect" && p.0.keys().any(|k| per_object(k).is_some()) {
            match (query(e1), e2.map(query).transpose()) {
                (Ok(q1), Ok(q2)) => {
                    for (prefix, of) in PER_OBJECT {
                        let mut own = p.clone();
                        for (k, v) in &p.0 {
                            if let Some(key) = k.strip_prefix(prefix) {
                                own.0.insert(key.to_owned(), v.clone());
                            }
                        }
                        compound.push(Compound {
                            set: scoped_set(k, &own, r),
                            ..Compound::new(
                                p,
                                k,
                                crate::query::Query::All(vec![
                                    crate::query::Query::Kind(of),
                                    q1.clone(),
                                ]),
                                q2.clone(),
                            )
                        });
                    }
                }
                (Err(c), _) | (_, Err(c)) => {
                    notes.push(rule_note(p, source, "scope").with("condition", &c));
                }
            }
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
        // Two nets or classes, a net's own rule, or a class's of a kind no
        // class's set holds: a scoped rule (ryueda 16.J).
        let net = matches!(s1, Scope::Net(_)) && *k != "PolygonConnect";
        let class_only = matches!(s1, Scope::Class(_) | Scope::PairClass(_))
            && matches!(
                *k,
                "BoardOutlineClearance"
                    | "ComponentClearance"
                    | "PlaneClearance"
                    | "SolderMaskExpansion"
                    | "PasteMaskExpansion"
            );
        if s2.is_some() || net || class_only {
            match (query(e1), e2.map(query).transpose()) {
                (Ok(q1), Ok(q2)) => compound.push(Compound::new(p, k, q1, q2)),
                (Err(c), _) | (_, Err(c)) => {
                    notes.push(rule_note(p, source, "scope").with("condition", &c));
                }
            }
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
    // The nets of a pair, whose pair width is their least (ryueda 16.K).
    let paired: BTreeSet<String> = design
        .blocks
        .values()
        .flat_map(|b| b.nets.values())
        .filter(|n| n.pair.is_some())
        .map(|n| n.name.to_uppercase())
        .collect();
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
        let before = notes.len();
        let whole = |notes: &[Note]| {
            notes[before..].iter().any(|n| {
                let d = &n.0.error.details;
                d["reason"] == "scope"
                    || (d["reason"] == "constraint" && d["kind"] != "PolygonConnect")
            })
        };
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
            // A polygon's: on its pours (`pours`, below).
            Scope::Net(_) => {
                took.insert(*p, true);
                continue;
            }
        };
        let all = matches!(s1, Scope::All);
        match kind.as_str() {
            "Clearance" => {
                set.clearance_nm = len(p, "GAP", r);
                clearances(p, set, source, notes, r);
                if all {
                    b.in_file.whole_board =
                        (set.clearance_nm.is_some(), set.hole_clearance_nm.is_some());
                }
            }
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
                    uncoupled_max_nm: len(p, "MAXUNCOUPLEDLENGTH", r).filter(|v| *v > 0),
                    ..set.pair.unwrap_or_default()
                });
                let nets: Vec<String> = match s1 {
                    Scope::Class(c) => class_nets(c, design),
                    _ => paired.iter().cloned().collect(),
                };
                let least = nets
                    .iter()
                    .filter(|n| paired.contains(*n))
                    .filter_map(|n| narrow.get(n))
                    .min();
                narrow_pair(set, p, least.copied(), source, notes, r);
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
                } else {
                    // Shares of a pad, which ryueda's drills aren't.
                    drop(p, notes, "constraint");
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
                    b.preset.via_annular_ring_min_nm = b.preset.via_annular_ring_min_nm.min(v);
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
        if !whole(notes) {
            took.insert(*p, true);
        }
    }
    // Where the via-in-pad rule came from (ryueda 23.C, #1709): Altium
    // judges vias in pads only by a ViasUnderSMD rule.
    let said = chosen.keys().any(|(k, ..)| k == "ViasUnderSMD")
        || compound.iter().any(|c| c.kind == "ViasUnderSMD");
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
    let least = paired.iter().filter_map(|n| narrow.get(n)).min().copied();
    scoped(compound, b, &by_name, least, &mut took, source, notes, r);
    b.part_classes.extend(words.used.into_inner());
    let stated = b.rules.same_net.contains_key("smd_pad/via");
    preset(b, r);
    // The source states no such rule, so the import says where the value
    // comes from (#2429).
    if !stated && let Some(v) = b.rules.same_net.get("smd_pad/via") {
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                source,
                "the board's rules",
                "the board states no spacing between a via and an SMD pad of its own net, and its mask sliver rule isn't one: the preset's mask expansion and bridge set it",
            )
            .with("constraint", "same_net.smd_pad/via")
            .with("value_nm", *v)
            .with("reason", "from_preset"),
        );
    }
    floors_kept(b, &chosen, source, notes);
    settle(doc, account, &took, notes);
    ring_rule
}

/// A pair rule's width is the least its tracks may be, where Altium's
/// preferred one is only the router's (ryueda 16.K, #2385): with a track
/// drawn narrower (`drawn`, the narrowest of the nets it may be for), the
/// rule takes that track's width, never under Altium's own least.
fn narrow_pair(
    set: &mut RuleSet,
    p: &Props,
    drawn: Option<i64>,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    let min = ["MINLIMIT", "TOPLAYER_MINWIDTH"]
        .into_iter()
        .find_map(|k| len(p, k, r))
        .unwrap_or(0);
    let (Some(pair), Some(drawn)) = (&mut set.pair, drawn) else {
        return;
    };
    let Some(w) = pair.width_nm.filter(|w| drawn < *w) else {
        return;
    };
    let taken = drawn.max(min.min(w));
    pair.width_nm = Some(taken);
    let name = p.get("NAME").unwrap_or("");
    notes.push(
        Note::warning(
            Code::ImportRuleDropped,
            source,
            name,
            &format!("a pair's tracks are drawn {drawn} nm wide, under the rule's preferred {w} nm: its least is {taken} nm"),
        )
        .with("name", name)
        .with("kind", "DiffPairsRouting")
        .with("reason", "narrower_tracks")
        .with("taken_nm", taken),
    );
}

/// Which rules are the board's (`true`), and which aren't yet; one that
/// restricts nothing is in neither.
type Took = BTreeMap<*const Props, bool>;

/// A rule whose scopes are queries.
struct Compound<'a> {
    p: &'a Props,
    kind: &'a str,
    q1: crate::query::Query,
    q2: Option<crate::query::Query>,
    /// What it sets, when its reader said.
    set: Option<RuleSet>,
}

impl<'a> Compound<'a> {
    fn new(
        p: &'a Props,
        kind: &'a str,
        q1: crate::query::Query,
        q2: Option<crate::query::Query>,
    ) -> Compound<'a> {
        Compound {
            p,
            kind,
            q1,
            q2,
            set: None,
        }
    }
}

fn enabled(p: &Props) -> bool {
    !p.get("ENABLED")
        .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
}

/// What a polygon's connect rule says apart of through pads, SMD pads and
/// vias.
const PER_OBJECT: [(&str, crate::query::Kind); 3] = [
    ("THPAD.", crate::query::Kind::ThPad),
    ("SMDPAD.", crate::query::Kind::SmdPad),
    ("VIA.", crate::query::Kind::Via),
];

fn per_object(key: &str) -> Option<crate::query::Kind> {
    PER_OBJECT
        .iter()
        .find(|(p, _)| key.starts_with(p))
        .map(|(_, k)| *k)
}

/// Closes the account: each enabled rule, in the file's order, is the
/// board's, restricts nothing, or has a note naming it.
fn settle(doc: &PcbDoc, mut account: Account, took: &Took, notes: &mut Vec<Note>) {
    let said: BTreeSet<(String, String)> = notes
        .iter()
        .filter(|n| n.0.error.code == Code::ImportRuleDropped)
        .filter_map(|n| {
            let d = &n.0.error.details;
            Some((
                d.get("name")?.as_str()?.to_owned(),
                d.get("kind")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    for (rule, p) in account
        .all()
        .into_iter()
        .zip(doc.rules.iter().filter(|p| enabled(p)))
    {
        let of = |k: &str| p.get(k).unwrap_or("").to_owned();
        match took.get(&std::ptr::from_ref(p)) {
            Some(true) => account.mapped(rule),
            None => account.no_constraint(rule),
            Some(false) if said.contains(&(of("NAME"), of("RULEKIND"))) => account.said(rule),
            Some(false) => {}
        }
    }
    account.close(notes);
}

/// Each Altium net name (upper-cased) to the reference ryueda keys it by.
fn nets_by_name(doc: &PcbDoc, refs: &BTreeMap<u16, NetRef>) -> BTreeMap<String, NetRef> {
    refs.iter()
        .filter_map(|(i, nr)| {
            let n = doc.nets.get(usize::from(*i))?.get("NAME")?;
            Some((n.trim().to_uppercase(), nr.clone()))
        })
        .collect()
}

/// What Altium's query words name on one board (ryueda 16.J): its layers
/// by any of their names, its component classes, pairs, rooms and
/// footprints.
struct Words {
    layers: BTreeMap<String, String>,
    ids: BTreeMap<u8, String>,
    /// Each component class's and each footprint's designators.
    classes: BTreeMap<String, BTreeSet<String>>,
    footprints: BTreeMap<String, BTreeSet<String>>,
    /// Each net class's nets, upper-cased.
    net_classes: BTreeMap<String, BTreeSet<String>>,
    /// Each pair's nets, and the design class each pair class is.
    pairs: BTreeMap<String, [String; 2]>,
    pair_classes: BTreeMap<String, String>,
    rooms: BTreeSet<String>,
    /// The part classes the rules named, by ID.
    used: std::cell::RefCell<BTreeMap<String, crate::query::Query>>,
}

impl Words {
    fn new(
        doc: &PcbDoc,
        layers: &BTreeMap<u8, CopperLayer>,
        pair_classes: &BTreeMap<String, String>,
    ) -> Words {
        let up = |s: &str| s.trim().to_uppercase();
        let mut named = BTreeMap::new();
        for (id, l) in layers {
            if let Some(n) = doc.board.get(&format!("LAYER{id}NAME")) {
                named.insert(up(n), l.short());
            }
        }
        let mut k = 0;
        while let Some(n) = doc.board.get(&format!("V9_STACK_LAYER{k}_NAME")) {
            let id = doc.board.int(&format!("V9_STACK_LAYER{k}_LAYERID"));
            let (kind, low) = ((id >> 16) & 0xFFFF, id & 0xFFFF);
            let id = match kind {
                0x0100 if low == 0xFFFF => 32,
                0x0100 => low,
                0x0101 => 38 + low,
                _ => 0,
            };
            if let Some(l) = u8::try_from(id).ok().and_then(|id| layers.get(&id)) {
                named.insert(up(n), l.short());
            }
            k += 1;
        }
        let designators = super::board::designators(doc);
        let mut footprints: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (i, c) in doc.components.iter().enumerate() {
            if let (Some(f), Some(d)) = (c.get("PATTERN"), designators.get(&i)) {
                footprints.entry(up(f)).or_default().insert(d.clone());
            }
        }
        let classes = doc
            .classes
            .iter()
            .filter(|c| c.int("KIND") == 1 && !c.yes("SUPERCLASS"))
            .filter_map(|c| {
                Some((
                    up(c.get("NAME")?),
                    (0..10_000)
                        .map_while(|i| c.get(&format!("M{i}")))
                        .map(|m| m.trim().to_owned())
                        .filter(|m| crate::conn::refdes_ok(m))
                        .collect(),
                ))
            })
            .collect();
        Words {
            layers: named,
            ids: layers.iter().map(|(i, l)| (*i, l.short())).collect(),
            classes,
            footprints,
            net_classes: doc
                .classes
                .iter()
                .filter(|c| c.int("KIND") == 0 && !c.yes("SUPERCLASS"))
                .filter_map(|c| {
                    Some((
                        up(c.get("NAME")?),
                        (0..10_000)
                            .map_while(|i| c.get(&format!("M{i}")))
                            .map(up)
                            .collect(),
                    ))
                })
                .collect(),
            pairs: doc
                .pairs
                .iter()
                .filter_map(|p| {
                    Some((
                        up(p.get("NAME")?),
                        [
                            p.get("POSITIVENETNAME")?.trim().to_owned(),
                            p.get("NEGATIVENETNAME")?.trim().to_owned(),
                        ],
                    ))
                })
                .collect(),
            pair_classes: pair_classes
                .iter()
                .map(|(k, v)| (up(k), v.clone()))
                .collect(),
            rooms: doc
                .rules
                .iter()
                .filter(|p| enabled(p) && p.get("RULEKIND") == Some("RoomDefinition"))
                .filter_map(|p| Some(p.get("NAME")?.trim().to_owned()))
                .collect(),
            used: Default::default(),
        }
    }

    fn layer(&self, n: &str) -> Option<String> {
        self.layers
            .get(&n.trim().to_uppercase())
            .or_else(|| self.ids.get(&kinds::layer_id(n)?))
            .cloned()
    }

    /// The part class of these parts, made when first named.
    fn parts(&self, id: &str, parts: &BTreeSet<String>) -> Option<crate::query::Query> {
        use crate::query::Query;
        if parts.is_empty() {
            return None;
        }
        let mut v: Vec<Query> = parts.iter().map(|d| Query::Part(d.clone())).collect();
        let q = if v.len() == 1 {
            v.remove(0)
        } else {
            Query::Any(v)
        };
        self.used.borrow_mut().insert(id.to_owned(), q);
        Some(Query::PartClass(id.to_owned()))
    }

    fn of(&self, word: &str, arg: &str) -> Option<crate::query::Query> {
        use crate::query::Query;
        let key = arg.trim().to_uppercase();
        match word {
            "incomponentclass" => self.parts(&slug(arg), self.classes.get(&key)?),
            "hasfootprint" => self.parts(
                &slug(&format!("footprint-{arg}")),
                self.footprints.get(&key)?,
            ),
            "indifferentialpair" => {
                let [p, n] = self.pairs.get(&key)?;
                Some(Query::Any(vec![
                    Query::Net(p.clone()),
                    Query::Net(n.clone()),
                ]))
            }
            "indifferentialpairclass" => Some(Query::Class(self.pair_classes.get(&key)?.clone())),
            "inroom" | "touchesroom" => self
                .rooms
                .iter()
                .find(|r| r.to_uppercase() == key)
                .map(|r| Query::Touching(r.clone())),
            _ => None,
        }
    }
}

/// A clearance rule's matrix by the kinds it pairs, and what it says of
/// holes; an entry ryueda has no word for is named (ryueda 16.J).
fn clearances(p: &Props, set: &mut RuleSet, source: &str, notes: &mut Vec<Note>, r: &mut Rounding) {
    let Some(text) = p.get("OBJECTCLEARANCES").filter(|t| !t.trim().is_empty()) else {
        return;
    };
    let (by, hole, unsaid) = kinds::matrix(text, set.clearance_nm.unwrap_or(0), r);
    set.clearance_by = by;
    if hole.is_some() {
        set.hole_clearance_nm = hole;
    }
    if !unsaid.is_empty() {
        notes.push(partial(p, source, "OBJECTCLEARANCES").with("entries", unsaid));
    }
}

/// A note that the rest of `p` is the board's and its `field` isn't.
fn partial(p: &Props, source: &str, field: &str) -> Note {
    rule_note(p, source, "field").with("constraint", field)
}

/// The rooms (`RoomDefinition`), before the rules that name them.
#[allow(clippy::too_many_arguments)]
fn rooms(
    doc: &PcbDoc,
    b: &mut Board,
    query: &dyn Fn(&str) -> Result<crate::query::Query, String>,
    words: &Words,
    took: &mut Took,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use crate::query::Query;
    // A room's parts are named one by one: its query may hold no class.
    fn spelled(q: &mut Query, used: &BTreeMap<String, Query>) {
        match q {
            Query::PartClass(c) => {
                if let Some(parts) = used.get(c) {
                    *q = parts.clone();
                }
            }
            Query::All(v) | Query::Any(v) => v.iter_mut().for_each(|q| spelled(q, used)),
            Query::Not(q) => spelled(q, used),
            _ => {}
        }
    }
    for p in doc.rules.iter().filter(|p| {
        enabled(p)
            && p.get("RULEKIND")
                .is_some_and(|k| k.eq_ignore_ascii_case("RoomDefinition"))
    }) {
        took.insert(p, false);
        if let Read::Drop(why, field) = kinds::read("RoomDefinition", p, &BTreeMap::new(), &[], r) {
            notes.push(rule_note(p, source, why).with("constraint", field));
            continue;
        }
        let mut parts = match query(p.get("SCOPE1EXPRESSION").unwrap_or("All")) {
            Ok(q) => q,
            Err(c) => {
                notes.push(rule_note(p, source, "scope").with("condition", c));
                continue;
            }
        };
        spelled(&mut parts, &words.used.borrow());
        let contour = super::board::contour_of(&super::board::outline_edges(p), r)
            .filter(super::board::contour_ok);
        let Some(contour) = contour else {
            notes.push(rule_note(p, source, "contour"));
            continue;
        };
        let room = crate::board::room::Room {
            contour,
            sides: Vec::new(),
            parts,
            strict: false,
        };
        if !crate::board::room::judge(&room).is_empty() {
            notes.push(rule_note(p, source, "scope"));
            continue;
        }
        let key = Key::new("room", p.get("NAME").unwrap_or("").trim());
        if b.rooms.contains_key(&key) {
            notes.push(rule_note(p, source, "duplicate"));
            continue;
        }
        b.rooms.insert(key, room);
        took.insert(p, true);
    }
    // The classes only rooms named are spelled out in them.
    words.used.borrow_mut().clear();
}

enum New {
    Mapped,
    Nothing,
    Dropped,
    Scoped(crate::query::Query, Box<RuleSet>),
}

/// A rule of one of [`kinds`]' kinds put where its scope says: the
/// board's defaults, a class's set, or a scoped rule.
#[allow(clippy::too_many_arguments)]
fn new_kind(
    read: Read,
    p: &Props,
    b: &mut Board,
    query: &dyn Fn(&str) -> Result<crate::query::Query, String>,
    words: &Words,
    by_name: &BTreeMap<String, NetRef>,
    source: &str,
    notes: &mut Vec<Note>,
) -> New {
    use crate::query::Query;
    let (set, left) = match read {
        Read::Nothing => return New::Nothing,
        Read::Drop(why, field) => {
            let mut n = rule_note(p, source, why);
            if let Some(f) = field {
                n = n.with("constraint", f);
            }
            notes.push(n);
            return New::Dropped;
        }
        Read::Set(ref s, ref left) => ((**s).clone(), left.clone()),
        Read::Matched { .. } | Read::Height(_) | Read::Room | Read::Other => {
            (RuleSet::default(), Vec::new())
        }
    };
    let q = match query(p.get("SCOPE1EXPRESSION").unwrap_or("All")) {
        Ok(q) => q,
        Err(c) => {
            notes.push(rule_note(p, source, "scope").with("condition", c));
            return New::Dropped;
        }
    };
    match read {
        Read::Height(max) => return height(max, q, p, b, source, notes),
        Read::Matched {
            tolerance_nm,
            halves,
            others,
        } => {
            if others {
                match group(&q, words, by_name) {
                    Some((nets, pairs)) => {
                        let id = free(&slug(p.get("NAME").unwrap_or("")), |i| {
                            b.match_groups.contains_key(i)
                        });
                        b.match_groups.insert(
                            id,
                            crate::import::model::Matched {
                                nets,
                                pairs,
                                tolerance_nm,
                            },
                        );
                        if !halves {
                            return New::Mapped;
                        }
                    }
                    None => {
                        notes.push(rule_note(p, source, "scope").with(
                            "constraint",
                            if p.yes("CHECKOTHERS") {
                                "CHECKOTHERS"
                            } else {
                                "CHECKDIFFPAIRVSDIFFPAIR"
                            },
                        ));
                        if !halves {
                            return New::Dropped;
                        }
                    }
                }
            }
            return New::Scoped(q, Box::new(kinds::halves(tolerance_nm)));
        }
        _ => {}
    }
    for f in left {
        notes.push(partial(p, source, f));
    }
    // Lengths and fanout are a class's alone.
    if set.length.is_some() || set.fanout.is_some() {
        let target = match &q {
            Query::Class(c) => b.class_rules.entry(c.clone()).or_default(),
            Query::Everything(true) if set.fanout.is_some() => &mut b.rules,
            _ => {
                notes.push(rule_note(p, source, "scope"));
                return New::Dropped;
            }
        };
        target.length = target.length.or(set.length);
        target.fanout = target.fanout.or(set.fanout);
        return New::Mapped;
    }
    if q == Query::Everything(true) {
        merge(&mut b.rules, set);
        return New::Mapped;
    }
    New::Scoped(q, Box::new(set))
}

/// What `into` doesn't set, from `from`.
fn merge(into: &mut RuleSet, from: RuleSet) {
    into.topology = into.topology.take().or(from.topology);
    into.routing_priority = into.routing_priority.or(from.routing_priority);
    into.layers_allowed = into.layers_allowed.take().or(from.layers_allowed);
    into.layer_pairs = into.layer_pairs.take().or(from.layer_pairs);
    into.corners = into.corners.take().or(from.corners);
    into.smd_neck = into.smd_neck.take().or(from.smd_neck);
    into.return_path = into.return_path.or(from.return_path);
    into.testpoint = into.testpoint.take().or(from.testpoint);
    into.testpoint_required = into.testpoint_required.or(from.testpoint_required);
    into.testpoint_max = into.testpoint_max.or(from.testpoint_max);
}

/// The nets (alone) and pairs a query of nets names, two members or more.
fn group(
    q: &crate::query::Query,
    words: &Words,
    by_name: &BTreeMap<String, NetRef>,
) -> Option<(Vec<NetRef>, Vec<NetRef>)> {
    use crate::query::Query;
    fn names(
        q: &Query,
        words: &Words,
        all: &BTreeMap<String, NetRef>,
        out: &mut BTreeSet<String>,
    ) -> Option<()> {
        match q {
            Query::Net(n) => {
                let n = n.trim().to_uppercase();
                if all.contains_key(&n) {
                    out.insert(n);
                } else {
                    let hit: Vec<&String> = all
                        .keys()
                        .filter(|k| crate::rulelang::pattern::matches(&n, k))
                        .collect();
                    if hit.is_empty() {
                        return None;
                    }
                    out.extend(hit.into_iter().cloned());
                }
                Some(())
            }
            Query::Class(c) => {
                out.extend(
                    words
                        .net_classes
                        .get(&c.trim().to_uppercase())?
                        .iter()
                        .filter(|n| all.contains_key(*n))
                        .cloned(),
                );
                Some(())
            }
            Query::Any(v) => v.iter().try_for_each(|q| names(q, words, all, out)),
            _ => None,
        }
    }
    let mut named = BTreeSet::new();
    names(q, words, by_name, &mut named)?;
    let mut pairs = Vec::new();
    for [p, n] in words.pairs.values() {
        let (p, n) = (p.to_uppercase(), n.to_uppercase());
        if named.contains(&p) && named.contains(&n) {
            pairs.push(by_name.get(&p)?.clone());
            named.remove(&p);
            named.remove(&n);
        }
    }
    let nets: Vec<NetRef> = named.iter().map(|n| by_name[n].clone()).collect();
    (nets.len() + pairs.len() >= 2).then_some((nets, pairs))
}

/// `base`, or it with the first number that is free.
fn free(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .expect("some number is free")
}

/// A height for every part, or a side's: a keepout over the whole board.
fn height(
    max: i64,
    q: crate::query::Query,
    p: &Props,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) -> New {
    use crate::board::keepout::{Keepout, Side};
    use crate::query::Query;
    let side = match &q {
        Query::Everything(true) => None,
        Query::Layer(l) if l.as_slice() == ["top"] => Some(Side::Top),
        Query::Layer(l) if l.as_slice() == ["bottom"] => Some(Side::Bottom),
        _ => {
            notes.push(rule_note(p, source, "scope"));
            return New::Dropped;
        }
    };
    b.keepouts.insert(
        Key::new("keepout", format!("rule:{}", p.get("NAME").unwrap_or(""))),
        Keepout {
            contour: b.outline.clone(),
            layers: vec!["all".to_owned()],
            keeps: Vec::new(),
            max_height_nm: Some(max),
            side,
            mcad: None,
        },
    );
    New::Mapped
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
        "Clearance" => {
            let gap = len(p, "GAP", r)?;
            set.clearance_nm = Some(gap);
            if let Some(t) = p.get("OBJECTCLEARANCES") {
                set.clearance_by = kinds::matrix(t, gap, r).0;
            }
        }
        "BoardOutlineClearance" => set.edge_clearance_nm = Some(len(p, "GAP", r)?),
        "ComponentClearance" => {
            let gap = len(p, "GAP", r)?;
            set.component_spacing = Some(ComponentSpacing {
                side_nm: gap,
                end_nm: gap,
                side_end_nm: gap,
                vertical_nm: len(p, "VERTICALGAP", r),
            });
        }
        "SolderMaskExpansion" => {
            let e = p.get("EXPANSION").and_then(pcb::length)?;
            set.mask = Some(MaskRule {
                expansion_nm: Some(units::nm(e, r)),
                none: None,
            });
        }
        "PasteMaskExpansion" => {
            let e = p.get("EXPANSION").and_then(pcb::length)?;
            set.paste = Some(PasteRule {
                margin_nm: Some(units::nm(e, r)),
                ..PasteRule::default()
            });
        }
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
                uncoupled_max_nm: len(p, "MAXUNCOUPLEDLENGTH", r).filter(|v| *v > 0),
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
#[allow(clippy::too_many_arguments)]
fn scoped(
    mut compound: Vec<Compound>,
    b: &mut Board,
    by_name: &BTreeMap<String, NetRef>,
    pairs_drawn: Option<i64>,
    took: &mut Took,
    source: &str,
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) {
    use crate::board::rules::Scoped;
    use crate::query::{Kind, Query};
    compound.sort_by_key(|c| c.p.int("PRIORITY"));
    // From 1,000 down, or from their count where there are more, so none is
    // below 0.
    let top = i64::try_from(compound.len()).map_or(1_000, |n| n.max(1_000));
    let mut k = 0i64;
    for Compound {
        p,
        kind,
        q1,
        q2,
        set,
    } in compound
    {
        let Some(mut set) = set.or_else(|| scoped_set(kind, p, r)) else {
            notes.push(rule_note(p, source, "scope"));
            continue;
        };
        let everything = Query::Everything(true);
        let (scope, scope2) = match (q1, q2) {
            (a, Some(b)) if b == everything => (a, None),
            (a, Some(b)) if a == everything => (b, None),
            (a, b) => (a, b),
        };
        // Only what two items need of each other has two scopes.
        if scope2.is_some()
            && !matches!(kind, "Clearance" | "ComponentClearance" | "PolygonConnect")
        {
            notes.push(rule_note(p, source, "scope"));
            continue;
        }
        // A plane's connect rule applies to planes alone, Altium's own
        // split (ryueda 16.C, Decision 4).
        let mut scope = match (kind, scope) {
            ("PlaneConnect", Query::Everything(true)) => Query::Kind(Kind::Plane),
            ("PlaneConnect", q) => Query::All(vec![Query::Kind(Kind::Plane), q]),
            (_, q) => q,
        };
        let mut scope2 = scope2;
        if matches!(kind, "PolygonConnect" | "PlaneConnect") && relief_unsaid(p) {
            notes.push(rule_note(p, source, "constraint"));
        }
        if kind == "SolderMaskExpansion" && scope.names_vias() {
            // A via's mask is a style: tented, or open by the expansion.
            set.via_mask = Some(if p.yes("ISTENTINGTOP") {
                ViaMask::Tented
            } else {
                ViaMask::Untented
            });
        }
        if kind == "Clearance"
            && let Some(t) = p.get("OBJECTCLEARANCES")
        {
            let (_, hole, unsaid) = kinds::matrix(t, 0, r);
            if hole.is_some() || !unsaid.is_empty() {
                notes.push(partial(p, source, "OBJECTCLEARANCES").with("entries", unsaid));
            }
        }
        let mut nets = BTreeMap::new();
        if let Err(n) = resolve(&mut scope, by_name, &mut nets).and_then(|()| {
            scope2
                .as_mut()
                .map_or(Ok(()), |q| resolve(q, by_name, &mut nets))
        }) {
            notes.push(rule_note(p, source, "scope").with("condition", format!("InNet('{n}')")));
            continue;
        }
        narrow_pair(&mut set, p, pairs_drawn, source, notes, r);
        // What ryueda wouldn't judge in a room isn't written as if it
        // would be (ryueda 16.J, #2214).
        let never = unhonoured(&scope, scope2.as_ref(), &mut set);
        if set.is_empty() {
            notes.push(rule_note(p, source, "scope_not_honoured").with("constraint", never));
            continue;
        }
        if !never.is_empty() {
            notes.push(partial(p, source, "room").with("settings", never));
        }
        let id = free(&slug(p.get("NAME").unwrap_or("")), |i| {
            b.scoped.contains_key(i)
        });
        b.scoped.insert(
            id,
            crate::import::model::ScopedRule {
                rule: Scoped {
                    priority: top - k,
                    scope,
                    scope2,
                    set,
                    label: Some(format!("Altium {}", p.get("NAME").unwrap_or(""))),
                },
                nets,
            },
        );
        took.insert(p, true);
        k += 1;
    }
}

/// Each net `q` names given its reference, a name with a wildcard any of
/// the nets it matches; or the name no net has.
fn resolve(
    q: &mut crate::query::Query,
    by_name: &BTreeMap<String, NetRef>,
    nets: &mut BTreeMap<String, NetRef>,
) -> Result<(), String> {
    use crate::query::Query;
    match q {
        Query::Net(n) => {
            let up = n.trim().to_uppercase();
            if let Some(nr) = by_name.get(&up) {
                nets.insert(n.clone(), nr.clone());
                return Ok(());
            }
            let hit: Vec<(&String, &NetRef)> = if up.contains(['*', '?']) {
                by_name
                    .iter()
                    .filter(|(k, _)| crate::rulelang::pattern::matches(&up, k))
                    .collect()
            } else {
                Vec::new()
            };
            if hit.is_empty() {
                return Err(n.clone());
            }
            nets.extend(hit.iter().map(|(k, nr)| ((*k).clone(), (*nr).clone())));
            *q = Query::Any(
                hit.into_iter()
                    .map(|(k, _)| Query::Net(k.clone()))
                    .collect(),
            );
            Ok(())
        }
        Query::All(v) | Query::Any(v) => v.iter_mut().try_for_each(|q| resolve(q, by_name, nets)),
        Query::Not(q) => resolve(q, by_name, nets),
        _ => Ok(()),
    }
}

/// Takes out of `set` the settings a scope by a room is known not to
/// reach (`ROOM_POUR`), and names them.
pub fn unhonoured(
    scope: &crate::query::Query,
    scope2: Option<&crate::query::Query>,
    set: &mut RuleSet,
) -> Vec<String> {
    use crate::board::rules::{Honours, ROOM_POUR};
    use crate::query::Query;
    let mut room = false;
    for q in std::iter::once(scope).chain(scope2) {
        q.walk("", &mut |_, t| {
            room |= matches!(t, Query::Region(_) | Query::Touching(_));
        });
    }
    if !room {
        return Vec::new();
    }
    let mut v = serde_json::to_value(&*set).expect("serialises");
    let mut out = Vec::new();
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| {
            let keep = ROOM_POUR
                .iter()
                .any(|(n, h, _)| n == k && matches!(h, Honours::Yes | Honours::InPart));
            if !keep {
                out.push(k.clone());
            }
            keep
        });
    }
    if !out.is_empty() {
        *set = serde_json::from_value(v).expect("a set without some of its fields");
    }
    out
}

/// A note that `p` is a rule ryueda's rules don't hold (`reason`).
fn rule_note(p: &Props, source: &str, reason: &str) -> Note {
    Note::warning(
        Code::ImportRuleDropped,
        source,
        p.get("NAME").unwrap_or(""),
        &format!(
            "a {} rule {} ({}{})",
            p.get("RULEKIND").unwrap_or(""),
            if reason == "lower_priority" {
                "another of its kind outranks wherever it applies"
            } else {
                "ryueda's rules can't say"
            },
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

/// Says where the preset asks less than a rule for the whole board does:
/// a preset's holes, rings and spacings are only lowered by Altium's
/// rules, never raised, so a stricter one is named with what DRC holds the
/// board to (ryueda 16.J).
fn floors_kept(
    b: &Board,
    chosen: &BTreeMap<(String, Scope, Option<Scope>), &Props>,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let q = &b.preset;
    let mut r = Rounding::default();
    for ((kind, s1, _), p) in chosen {
        if *s1 != Scope::All {
            continue;
        }
        let over = p
            .get("ABSOLUTEVALUES")
            .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"));
        let of: Vec<(&str, &str, i64, bool)> = match kind.as_str() {
            "HoleSize" if !over => vec![
                ("MINLIMIT", "holes at least", q.drill_min_nm, false),
                ("MAXLIMIT", "holes at most", q.drill_max_nm, true),
            ],
            "MinimumAnnularRing" => vec![(
                "MINIMUMRING",
                "vias' rings at least",
                q.via_annular_ring_min_nm,
                false,
            )],
            "HoleToHoleClearance" => vec![(
                "GAP",
                "vias' holes apart by at least",
                q.via_hole_spacing_nm.min(q.hole_spacing_nm),
                false,
            )],
            _ => continue,
        };
        for (key, what, kept, most) in of {
            let Some(asked) = len(p, key, &mut r) else {
                continue;
            };
            if asked == kept || (asked < kept) != most {
                continue;
            }
            notes.push(
                Note::warning(
                    Code::ImportRuleDropped,
                    source,
                    p.get("NAME").unwrap_or(""),
                    &format!(
                        "its {asked} nm isn't enforced: DRC holds {what} {kept} nm, the preset's"
                    ),
                )
                .with("name", p.get("NAME").unwrap_or(""))
                .with("kind", kind)
                .with("constraint", key)
                .with("reason", "preset_floor")
                .with("altium_nm", asked)
                .with("taken_nm", kept),
            );
        }
    }
}

/// The preset no stricter than the board as drawn and its rules (as
/// 11.A's KiCad preset is): clearances, widths, drills and vias.
fn preset(b: &mut Board, _r: &mut Rounding) {
    let p = &mut b.preset;
    for s in std::iter::once(&b.rules)
        .chain(b.class_rules.values())
        .chain(b.scoped.values().map(|x| &x.rule.set))
    {
        if let Some(h) = s.hole_clearance_nm {
            p.hole_spacing_nm = p.hole_spacing_nm.min(h);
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
    // Then its rules', a floor lowered for one loosening nothing else.
    crate::import::floors::fit(b);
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
            severity: BTreeMap::new(),
            checks_off: Vec::new(),
            part_classes: BTreeMap::new(),
            match_groups: BTreeMap::new(),
            rooms: BTreeMap::new(),
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            in_file: Default::default(),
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
        assert_eq!(
            reasons.iter().filter(|r| **r == "scope").count(),
            1,
            "the room of a class the board lacks"
        );
        assert!(b.preset.clearance_nm <= 152_400);
    }

    /// #2385: a pair's preferred width is lowered to its narrowest track,
    /// never under Altium's own least, and only by a pair's tracks.
    #[test]
    fn a_pairs_width_is_no_more_than_its_narrowest_track() {
        // 10 mil preferred, 6 mil at least; widths drawn in 0.0001 mil.
        for (drawn, scope, want) in [
            (100_000, "All", 254_000),
            (80_000, "All", 203_200),
            (50_000, "All", 152_400),
            (80_000, "InNet('VCC')", 203_200),
            (50_000, "InNet('VCC')", 152_400),
        ] {
            let prim = |net: u16, width: i32| {
                (
                    Default::default(),
                    Default::default(),
                    super::super::pcblib::Prefix {
                        layer: 1,
                        flags: 0,
                        net: Some(net),
                        polygon: None,
                        component: None,
                    },
                    super::super::pcblib::Prim::Track {
                        layer: 1,
                        a: [0, 0],
                        b: [1_000_000, 0],
                        width,
                    },
                )
            };
            let doc = PcbDoc {
                nets: ["VCC", "GND", "SIG"]
                    .map(|n| props(&format!("|NAME={n}")))
                    .into(),
                rules: vec![props(&format!(
                    "|RULEKIND=DiffPairsRouting|NAME=DP|PRIORITY=1|SCOPE1EXPRESSION={scope}|MINLIMIT=6mil|PREFEREDWIDTH=10mil|MOSTFREQGAP=8mil",
                ))],
                // The single net's thinner track says nothing of the pair's.
                prims: vec![prim(0, drawn), prim(1, 100_000), prim(2, 40_000)],
                ..PcbDoc::default()
            };
            let mut d = design();
            for (n, q, p) in [
                ("VCC", "GND", crate::conn::Polarity::P),
                ("GND", "VCC", crate::conn::Polarity::N),
            ] {
                let nets = &mut d.blocks.values_mut().next().unwrap().nets;
                nets.get_mut(&Key::new("net", n)).unwrap().pair = Some((Key::new("net", q), p));
            }
            let mut b = board();
            let mut notes = Vec::new();
            apply(
                &doc,
                &mut d,
                &mut b,
                &[(
                    0,
                    NetRef::Pad(vec![Key::new("component", "U1")], "1".into()),
                )]
                .into(),
                "b",
                &mut notes,
                &mut Rounding::default(),
            );
            let set = match b.scoped.values().next() {
                Some(x) => &x.rule.set,
                None => &b.rules,
            };
            let width = set.pair.and_then(|p| p.width_nm);
            assert_eq!(width, Some(want), "{drawn} {scope}: {notes:?}");
            let said = notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "narrower_tracks");
            assert_eq!(said, want < 254_000, "{drawn} {scope}");
        }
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
        // J1's 2 mil sliver lowers the preset's bridge, so the via beside
        // a pad keeps the spacing it had (#2429), and nothing else is said.
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.details["reason"] == "from_preset"),
            "{notes:?}"
        );
        assert_eq!(notes.len(), 1);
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
        let mut notes = Vec::new();
        assert!(b.preset.mask_bridge_nm > 0);
        apply(
            &doc,
            &mut design(),
            &mut b,
            &BTreeMap::new(),
            "b",
            &mut notes,
            &mut Rounding::default(),
        );
        assert_eq!(b.rules.mask_sliver_min_nm, Some(0));
        assert_eq!(b.preset.mask_bridge_nm, 0);
        // The rule says nothing of a via beside a pad of its net: that
        // spacing is what it was before the floor came down (#2429).
        let before = board().preset;
        assert_eq!(
            b.rules.same_net.get("smd_pad/via"),
            Some(&(before.mask_expansion_nm + before.mask_bridge_nm))
        );
        // And the import says where the value comes from.
        let said: Vec<_> = notes
            .iter()
            .filter(|n| n.0.error.details.get("reason") == Some(&serde_json::json!("from_preset")))
            .collect();
        assert_eq!(said.len(), 1);
        assert_eq!(
            said[0].0.error.details["constraint"],
            "same_net.smd_pad/via"
        );
    }

    #[test]
    fn a_sliver_rule_no_lower_than_the_preset_leaves_the_same_net_default() {
        let doc = PcbDoc {
            rules: vec![props(
                "|RULEKIND=MinimumSolderMaskSliver|NAME=MS|PRIORITY=1|SCOPE1EXPRESSION=All|MINSOLDERMASKWIDTH=10mil",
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
        assert_eq!(b.rules.mask_sliver_min_nm, Some(254_000));
        assert!(b.rules.same_net.is_empty());
    }

    // ryueda 16.J: every scope word and every kind.

    fn board6() -> Props {
        props(
            "|LAYER1NEXT=2|LAYER2NEXT=10|LAYER10NEXT=32|LAYER1NAME=Top|LAYER2NAME=Ground 1|LAYER10NAME=Sig B|LAYER32NAME=Bot|LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=BOTTOM|LAYERPAIR1LOW=TOP|LAYERPAIR1HIGH=MID1",
        )
    }

    /// What `rules` make of a six-net board: the board and the notes.
    fn read_all(rules: &[&str]) -> (Board, Vec<Note>) {
        let doc = PcbDoc {
            board: board6(),
            nets: ["GND", "VCC", "DP", "DN", "DDR_1", "DDR_2"]
                .iter()
                .map(|n| props(&format!("|NAME={n}")))
                .collect(),
            classes: vec![
                props("|KIND=0|NAME=PWR|M0=VCC|M1=GND"),
                props("|KIND=0|NAME=USB|M0=DP|M1=DN"),
                props("|KIND=1|NAME=Caps|M0=C1|M1=C2|M2=C?"),
                props("|KIND=6|NAME=Fast|M0=D"),
            ],
            pairs: vec![props("|NAME=D|POSITIVENETNAME=DP|NEGATIVENETNAME=DN")],
            rules: rules.iter().map(|r| props(r)).collect(),
            ..PcbDoc::default()
        };
        let refs: BTreeMap<u16, NetRef> = (0..6)
            .map(|i| {
                (
                    i,
                    NetRef::Pad(vec![Key::new("component", format!("U{i}"))], "1".into()),
                )
            })
            .collect();
        let mut b = board();
        b.stackup = crate::board::preset::by_name("jlc-4l")
            .unwrap()
            .stackup
            .clone();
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
        (b, notes)
    }

    fn reasons(notes: &[Note]) -> Vec<(String, String)> {
        notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRuleDropped)
            .map(|n| {
                let d = &n.0.error.details;
                let of = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
                let what = match of("constraint") {
                    c if c.is_empty() => of("condition"),
                    c => c,
                };
                (of("reason"), what)
            })
            .collect()
    }

    #[test]
    fn every_scope_word_maps_or_names_its_clause() {
        use crate::query::{Kind, Query};
        let net = |n: &str| Query::Net(n.into());
        let layer = |l: &str| Query::Layer(vec![l.into()]);
        let class = |c: &str| Query::Class(c.into());
        let rows: Vec<(&str, Result<Query, &str>)> = vec![
            ("OnLayer('Mid-Layer 1')", Ok(layer("in1"))),
            ("OnLayer('MidLayer9')", Ok(layer("in2"))),
            ("OnLayer('Sig B')", Ok(layer("in2"))),
            ("OnLayer('Ground 1')", Ok(layer("in1"))),
            ("OnTopLayer", Ok(layer("top"))),
            ("OnBottomLayer", Ok(layer("bottom"))),
            (
                "OnLayer('Ground 1', 'Bot')",
                Ok(Query::Any(vec![layer("in1"), layer("bottom")])),
            ),
            ("OnLayer('Mid20')", Err("OnLayer('Mid20')")),
            ("InNet('vcc')", Ok(net("vcc"))),
            (
                "InNet('DDR_*')",
                Ok(Query::Any(vec![net("DDR_1"), net("DDR_2")])),
            ),
            ("InNet('NOPE')", Err("InNet('NOPE')")),
            (
                "InDifferentialPair('d')",
                Ok(Query::Any(vec![net("DP"), net("DN")])),
            ),
            ("InDifferentialPairClass('Fast')", Ok(class("Fast"))),
            (
                "InComponentClass('caps')",
                Ok(Query::PartClass("altium-caps".into())),
            ),
            ("InComponentClass('None')", Err("InComponentClass('None')")),
            ("HasFootprint('X')", Err("HasFootprint('X')")),
            ("InPadClass('All Pads')", Ok(Query::Kind(Kind::Pad))),
            ("InPadClass('Mine')", Err("InPadClass('Mine')")),
            ("IsVia And (Not IsTestpoint)", Err("IsTestpoint")),
            ("AsMils(ViaSize) <= 21", Err("AsMils(ViaSize)")),
        ];
        for (expr, want) in rows {
            let (b, notes) = read_all(&[&format!(
                "|RULEKIND=SilkToSilkClearance|NAME=R|PRIORITY=1|SCOPE1EXPRESSION={expr}|SCOPE2EXPRESSION=All|SILKTOSILKCLEARANCE=5mil"
            )]);
            let class_set = b.class_rules.values().find(|s| s.silk_to_silk_nm.is_some());
            match want {
                Ok(Query::Class(c)) if class_set.is_some() => {
                    assert!(b.class_rules.contains_key(&c), "{expr}");
                }
                Ok(q) => assert_eq!(b.scoped["altium-r"].rule.scope, q, "{expr}: {notes:?}"),
                Err(clause) => {
                    assert!(b.scoped.is_empty(), "{expr}");
                    assert_eq!(reasons(&notes), [("scope".into(), clause.into())], "{expr}");
                }
            }
            if expr.contains("caps") {
                assert_eq!(
                    b.part_classes["altium-caps"],
                    Query::Any(vec![Query::Part("C1".into()), Query::Part("C2".into())]),
                    "its unplaced C? left out"
                );
            }
        }
    }

    /// #1577 (ryueda 16.J): every kind an import maps has a case, in these
    /// tests or the generated project's: written as a rule's record, or as
    /// a table's row.
    #[test]
    fn every_mapped_kind_has_a_case() {
        let tests = |text: &str| {
            text.split_once("mod tests {")
                .map_or("", |t| t.1)
                .to_ascii_lowercase()
        };
        let text = [
            tests(include_str!("rules.rs")),
            tests(include_str!("kinds.rs")),
            include_str!("../../tests/support/altium_project.rs").to_ascii_lowercase(),
        ]
        .concat();
        let none: Vec<String> = KINDS
            .iter()
            .chain(&kinds::READ)
            .map(|k| k.to_ascii_lowercase())
            .filter(|k| {
                !text.contains(&format!("rulekind={k}|")) && !text.contains(&format!("\"{k}\""))
            })
            .collect();
        assert!(none.is_empty(), "no case for {none:?}");
    }

    /// [`kinds::READ`] is what `kinds::read` knows, neither more nor less.
    #[test]
    fn the_kinds_listed_are_the_kinds_read() {
        let read = |k: &str| {
            let p = Props(Default::default());
            let r = kinds::read(k, &p, &Default::default(), &[], &mut Rounding::default());
            !matches!(r, Read::Other)
        };
        for k in kinds::READ {
            assert!(read(k), "{k} isn't read");
        }
        for k in KINDS {
            assert!(!read(k), "{k} is read twice");
        }
    }

    #[test]
    fn each_read_kind_at_each_scope() {
        // Kind, its value, and what each scope gives: the setting's name in
        // the rule set that holds it, or the reason it is dropped.
        const SCOPES: [(&str, &str); 6] = [
            ("All", "All"),
            ("InNetClass('PWR')", "All"),
            ("InNet('VCC')", "All"),
            ("InComponent('U1')", "All"),
            ("InNetClass('PWR')", "InNetClass('USB')"),
            ("OnLayer('Ground 1')", "All"),
        ];
        let pairwise = ["defaults", "class", "scoped", "scoped", "scoped", "scoped"];
        let single = ["defaults", "class", "scoped", "scoped", "class", "scoped"];
        let floor = ["preset", "scope", "scope", "scope", "scope", "scope"];
        let rows: [(&str, &str, &str, [&str; 6]); 10] = [
            ("Clearance", "GAP=20mil", "clearance_nm", pairwise),
            ("Width", "PREFEREDWIDTH=20mil", "track_width_nm", single),
            ("RoutingVias", "HOLEWIDTH=20mil|WIDTH=40mil", "via", single),
            (
                "DiffPairsRouting",
                "MOSTFREQGAP=5mil|PREFEREDWIDTH=6mil|MAXUNCOUPLEDLENGTH=500mil",
                "pair",
                single,
            ),
            (
                "BoardOutlineClearance",
                "GAP=20mil",
                "edge_clearance_nm",
                ["defaults", "scoped", "scoped", "scoped", "scoped", "scoped"],
            ),
            (
                "ComponentClearance",
                "GAP=20mil|VERTICALGAP=10mil",
                "component_spacing",
                ["preset", "scoped", "scoped", "scoped", "scoped", "scoped"],
            ),
            (
                "SolderMaskExpansion",
                "EXPANSION=3mil",
                "mask",
                ["preset", "scoped", "scoped", "scoped", "scoped", "scoped"],
            ),
            (
                "PasteMaskExpansion",
                "EXPANSION=-1mil",
                "paste",
                ["preset", "scoped", "scoped", "scoped", "scoped", "scoped"],
            ),
            ("HoleToHoleClearance", "GAP=10mil", "", floor),
            ("MinimumAnnularRing", "MINIMUMRING=5mil", "", floor),
        ];
        for (kind, value, field, want) in rows {
            for ((s1, s2), want) in SCOPES.iter().zip(want) {
                let (b, notes) = read_all(&[&format!(
                    "|RULEKIND={kind}|NAME=R|PRIORITY=1|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION={s2}|{value}"
                )]);
                let at = format!("{kind} at {s1}, {s2}: {notes:?}");
                let holds = |s: &RuleSet| !serde_json::to_value(s).unwrap()[field].is_null();
                let dropped = reasons(&notes).iter().any(|(r, _)| {
                    !matches!(r.as_str(), "field" | "narrower_tracks" | "preset_floor")
                });
                match want {
                    "defaults" => assert!(holds(&b.rules), "{at}"),
                    "class" => assert!(holds(&b.class_rules["PWR"]), "{at}"),
                    "scoped" => assert!(
                        b.scoped.get("altium-r").is_some_and(|s| holds(&s.rule.set)),
                        "{at}"
                    ),
                    "preset" => assert!(b.scoped.is_empty() && !dropped, "{at}"),
                    why => {
                        assert_eq!(reasons(&notes)[0].0, why, "{at}");
                        assert!(b.scoped.is_empty(), "{at}");
                    }
                }
                if !matches!(want, "scope") {
                    assert!(!dropped, "{at}");
                }
            }
        }
    }

    #[test]
    fn a_clearance_matrix_is_by_kind() {
        let (b, notes) = read_all(&[
            "|RULEKIND=Clearance|NAME=C|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=10mil|OBJECTCLEARANCES=ClearanceObj_Track-ClearanceObj_Via:59055;ClearanceObj_Arc-ClearanceObj_Via:80000;ClearanceObj_SMDPad-ClearanceObj_Poly:200000;ClearanceObj_Track-ClearanceObj_Hole:120000;ClearanceObj_Track-ClearanceObj_Track:100000;ClearanceObj_Odd-ClearanceObj_Via:1",
        ]);
        assert_eq!(
            b.rules.clearance_by,
            [
                ("pour/smd_pad".to_owned(), 508_000),
                ("track/via".to_owned(), 203_200),
            ]
            .into()
        );
        assert_eq!(b.rules.hole_clearance_nm, Some(304_800));
        assert_eq!(
            reasons(&notes),
            [("field".into(), "OBJECTCLEARANCES".into())]
        );
    }

    #[test]
    fn a_hole_size_widens_the_presets_drills() {
        let preset = read_all(&[]).0.preset;
        let limits = |scope: &str| {
            let (b, notes) = read_all(&[&format!(
                "|RULEKIND=HoleSize|NAME=H|PRIORITY=1|SCOPE1EXPRESSION={scope}|MINLIMIT=1mil|MAXLIMIT=900mil"
            )]);
            ((b.preset.drill_min_nm, b.preset.drill_max_nm), notes)
        };
        assert_eq!(limits("All").0, (25_400, 22_860_000));
        let (kept, notes) = limits("InNetClass('PWR')");
        assert_eq!(kept, (preset.drill_min_nm, preset.drill_max_nm));
        assert_eq!(reasons(&notes)[0].0, "scope");
    }

    #[test]
    fn a_rule_ranked_below_one_for_everything_applies_to_nothing() {
        let (b, notes) = read_all(&[
            "|RULEKIND=Clearance|NAME=All|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=10mil",
            "|RULEKIND=Clearance|NAME=Pwr|PRIORITY=2|SCOPE1EXPRESSION=InNetClass('PWR')|SCOPE2EXPRESSION=All|GAP=20mil",
        ]);
        assert_eq!(b.rules.clearance_nm, Some(254_000));
        assert!(b.class_rules.get("PWR").is_none_or(RuleSet::is_empty));
        assert_eq!(reasons(&notes)[0].0, "lower_priority");
    }

    #[test]
    fn the_other_kinds_map_restrict_nothing_or_are_named() {
        // Kind, scope, its fields, and the setting (with the note a field
        // left out gives), "-" for one that restricts nothing, or `!` and
        // the reason.
        let rows: [(&str, &str, &str, &str); 37] = [
            ("RoutingTopology", "All", "TOPOLOGY=Shortest", "-"),
            (
                "RoutingTopology",
                "InNetClass('PWR')",
                "TOPOLOGY=Daisy-Simple",
                "topology",
            ),
            ("RoutingTopology", "All", "TOPOLOGY=Starburst", "topology"),
            ("RoutingTopology", "All", "TOPOLOGY=Vertical", "!constraint"),
            ("RoutingPriority", "All", "ROUTINGPRIORITY=0", "-"),
            (
                "RoutingPriority",
                "InNet('VCC')",
                "ROUTINGPRIORITY=7",
                "routing_priority",
            ),
            (
                "RoutingLayers",
                "All",
                "TOP LAYER_V5=TRUE|MID LAYER 1_V5=TRUE|MID LAYER 9_V5=TRUE|MID LAYER 12_V5=FALSE|BOTTOM LAYER_V5=TRUE",
                "-",
            ),
            (
                "RoutingLayers",
                "InNetClass('PWR')",
                "TOP LAYER_V5=TRUE|MID LAYER 1_V5=FALSE|MID LAYER 9_V5=FALSE|BOTTOM LAYER_V5=TRUE",
                "layers_allowed",
            ),
            ("LayerPairs", "All", "ENFORCE=TRUE", "layer_pairs"),
            ("LayerPairs", "All", "ENFORCE=FALSE", "-"),
            (
                "RoutingCorners",
                "All",
                "CORNERSTYLE=45-Degree|MINSETBACK=0mil",
                "corners",
            ),
            (
                "RoutingCorners",
                "All",
                "CORNERSTYLE=45-Degree|MINSETBACK=100mil",
                "corners+MINSETBACK",
            ),
            (
                "FanoutControl",
                "IsBGA",
                "FANOUTSTYLE=Auto|FANOUTDIRECTION=Alternating",
                "-",
            ),
            (
                "FanoutControl",
                "InNetClass('PWR')",
                "FANOUTSTYLE=Auto|FANOUTDIRECTION=OutOnly",
                "fanout",
            ),
            (
                "FanoutControl",
                "IsBGA",
                "FANOUTSTYLE=BGA|FANOUTDIRECTION=Alternating",
                "!constraint",
            ),
            ("SMDNeckDown", "All", "PERCENT=50.000", "smd_neck"),
            (
                "Length",
                "InNetClass('PWR')",
                "MINLIMIT=0mil|MAXLIMIT=1000mil",
                "length",
            ),
            ("Length", "All", "MINLIMIT=0mil|MAXLIMIT=1000mil", "!scope"),
            (
                "ReturnPath",
                "InNetClass('USB')",
                "_GAPLIMIT=0mil",
                "return_path",
            ),
            ("ShortCircuit", "All", "ALLOWED=FALSE", "-"),
            ("ShortCircuit", "All", "ALLOWED=TRUE", "!constraint"),
            ("UnRoutedNet", "All", "", "-"),
            ("UnpouredPolygon", "All", "", "-"),
            ("SilkToBoardRegionClearance", "All", "", "-"),
            ("NetAntennae", "All", "NETANTENNAETOLERANCE=0mil", "-"),
            (
                "NetAntennae",
                "Not InNet('VCC')",
                "NETANTENNAETOLERANCE=0mil",
                "!scope",
            ),
            (
                "Height",
                "All",
                "MINHEIGHT=0mil|MAXHEIGHT=1000mil",
                "!unused_default",
            ),
            (
                "Height",
                "OnBottomLayer",
                "MINHEIGHT=0mil|MAXHEIGHT=105mil",
                "keepout",
            ),
            (
                "FabricationTestpoint",
                "All",
                "MINSIZE=40mil|MAXSIZE=100mil|TESTPOINTGRID=1mil|USEGRID=TRUE",
                "!unused_default",
            ),
            (
                "AssemblyTestpoint",
                "All",
                "MINSIZE=30mil|ALLOWSIDETOP=TRUE|ALLOWSIDEBOTTOM=FALSE",
                "testpoint",
            ),
            (
                "FabricationTestPointUsage",
                "All",
                "VALID=0",
                "!unused_default",
            ),
            (
                "FabricationTestPointUsage",
                "InNetClass('PWR')",
                "VALID=0|ALLOWMULTIPLE=FALSE",
                "testpoint_required",
            ),
            ("UnConnectedPin", "All", "", "-"),
            (
                "AssemblyTestPointUsage",
                "InNet('VCC')",
                "VALID=0|ALLOWMULTIPLE=TRUE",
                "testpoint_required",
            ),
            (
                "PlaneClearance",
                "InNetClass('PWR')",
                "CLEARANCE=20mil",
                "plane_clearance_nm",
            ),
            ("Creepage", "All", "GAP=100mil", "!kind"),
            ("SupplyNets", "InNet('VCC')", "VOLTAGE=5", "!kind"),
        ];
        for (kind, scope, fields, want) in rows {
            let (b, notes) = read_all(&[&format!(
                "|RULEKIND={kind}|NAME=R|PRIORITY=1|SCOPE1EXPRESSION={scope}|SCOPE2EXPRESSION=All|{fields}"
            )]);
            let at = format!("{kind} {scope} {fields}: {notes:?}");
            let last = notes.last().map(|n| &n.0.error);
            if want == "-" {
                let last = last.expect(&at);
                assert_eq!(last.code, Code::ImportIgnored, "{at}");
                assert_eq!(
                    last.details["no_constraint"],
                    serde_json::json!(["R"]),
                    "{at}"
                );
                assert!(b.scoped.is_empty() && b.rules.is_empty(), "{at}");
            } else if let Some(why) = want.strip_prefix('!') {
                assert_eq!(reasons(&notes)[0].0, why, "{at}");
                assert_eq!(reasons(&notes).len(), 1, "{at}");
                assert!(b.scoped.is_empty() && b.rules.is_empty(), "{at}");
            } else if want == "keepout" {
                let k = b.keepouts.values().next().expect(&at);
                assert_eq!(k.max_height_nm, Some(2_667_000), "{at}");
                assert_eq!(k.side, Some(crate::board::keepout::Side::Bottom), "{at}");
            } else {
                let (field, left) = want.split_once('+').unwrap_or((want, ""));
                let held = std::iter::once(&b.rules)
                    .chain(b.class_rules.values())
                    .chain(b.scoped.values().map(|x| &x.rule.set))
                    .any(|s| !serde_json::to_value(s).unwrap()[field].is_null());
                assert!(held, "{at}");
                let said: Vec<String> = reasons(&notes).into_iter().map(|(_, f)| f).collect();
                assert_eq!(said.join(","), left, "{at}");
            }
        }
        let (b, _) = read_all(&[
            "|RULEKIND=RoutingLayers|NAME=R|PRIORITY=1|SCOPE1EXPRESSION=All|TOP LAYER_V5=TRUE|MID LAYER 1_V5=FALSE|MID LAYER 9_V5=TRUE|BOTTOM LAYER_V5=TRUE",
            "|RULEKIND=LayerPairs|NAME=L|PRIORITY=1|SCOPE1EXPRESSION=All|ENFORCE=TRUE",
        ]);
        let mut on = b.rules.layers_allowed.clone().unwrap();
        on.sort();
        assert_eq!(on, ["bottom", "in2", "top"]);
        assert_eq!(
            b.rules.layer_pairs.as_deref().unwrap(),
            [
                ["top".to_owned(), "bottom".to_owned()],
                ["top".into(), "in1".into()]
            ]
        );
    }

    #[test]
    fn matched_lengths_are_a_pairs_halves_or_a_group() {
        let (b, notes) = read_all(&[
            "|RULEKIND=MatchedLengths|NAME=Pair|PRIORITY=2|SCOPE1EXPRESSION=InNet('DP')|TOLERANCE=25mil|CHECKNETSINDIFFPAIR=TRUE",
            "|RULEKIND=MatchedLengths|NAME=Bus|PRIORITY=1|SCOPE1EXPRESSION=InNet('DDR_*')|TOLERANCE=50mil|CHECKOTHERS=TRUE",
            "|RULEKIND=MatchedLengths|NAME=Mixed|PRIORITY=3|SCOPE1EXPRESSION=InNetClass('PWR') or InNetClass('USB')|TOLERANCE=10mil|CHECKDIFFPAIRVSDIFFPAIR=TRUE|CHECKOTHERS=TRUE|CHECKNETSINDIFFPAIR=TRUE",
            "|RULEKIND=MatchedLengths|NAME=Every|PRIORITY=4|SCOPE1EXPRESSION=All|TOLERANCE=1000mil|CHECKOTHERS=TRUE",
        ]);
        assert_eq!(
            b.scoped["altium-pair"].rule.set.pair.unwrap().skew_max_nm,
            Some(635_000)
        );
        let bus = &b.match_groups["altium-bus"];
        assert_eq!(
            (bus.nets.len(), bus.pairs.len(), bus.tolerance_nm),
            (2, 0, 1_270_000)
        );
        let mixed = &b.match_groups["altium-mixed"];
        assert_eq!(
            (mixed.nets.len(), mixed.pairs.len()),
            (2, 1),
            "the pair once"
        );
        assert!(b.scoped.contains_key("altium-mixed"));
        assert_eq!(reasons(&notes), [("scope".into(), "CHECKOTHERS".into())]);
    }

    #[test]
    fn rooms_import_as_rooms() {
        use crate::query::Query;
        let at = "KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1=1000mil|VY1=0mil|KIND2=0|VX2=1000mil|VY2=500mil|KIND3=0|VX3=0mil|VY3=500mil|KIND4=0|VX4=0mil|VY4=0mil";
        let (b, notes) = read_all(&[
            &format!(
                "|RULEKIND=RoomDefinition|NAME=Analog|PRIORITY=1|SCOPE1EXPRESSION=InComponentClass('Caps')|CONFINEMENTSTYLE=ConfineIn|{at}"
            ),
            &format!(
                "|RULEKIND=RoomDefinition|NAME=Out|PRIORITY=2|SCOPE1EXPRESSION=InComponentClass('Caps')|CONFINEMENTSTYLE=ConfineOut|{at}"
            ),
            "|RULEKIND=Width|NAME=Thin|PRIORITY=1|SCOPE1EXPRESSION=InRoom('analog')|PREFEREDWIDTH=8mil",
            "|RULEKIND=PasteMaskExpansion|NAME=Paste|PRIORITY=1|SCOPE1EXPRESSION=InRoom('Analog')|EXPANSION=-1mil",
            "|RULEKIND=RoutingTopology|NAME=Star|PRIORITY=1|SCOPE1EXPRESSION=InRoom('Analog')|TOPOLOGY=Starburst",
        ]);
        let room = &b.rooms[&Key::new("room", "Analog")];
        assert_eq!(room.contour.edges.len(), 4);
        assert_eq!(
            room.parts,
            Query::Any(vec![Query::Part("C1".into()), Query::Part("C2".into())])
        );
        assert_eq!(
            b.scoped["altium-thin"].rule.scope,
            Query::Touching("Analog".into())
        );
        // A room reaches pastes (#2216), but no whole net, so no rule
        // pretends to.
        let paste = &b.scoped["altium-paste"].rule;
        assert_eq!(paste.scope, Query::Touching("Analog".into()));
        assert_eq!(paste.set.paste.unwrap().margin_nm, Some(-25_400));
        assert!(!b.scoped.contains_key("altium-star"));
        let why: Vec<String> = reasons(&notes).into_iter().map(|r| r.0).collect();
        assert_eq!(why, ["constraint", "scope_not_honoured"]);
    }

    #[test]
    fn a_polygons_connection_by_what_it_meets() {
        use crate::board::pour::Connect;
        let (b, _) = read_all(&[
            "|RULEKIND=PolygonConnect|NAME=P|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|THPAD.CONNECTSTYLE=Relief|THPAD.AIRGAPWIDTH=10mil|THPAD.RELIEFCONDUCTORWIDTH=12mil|THPAD.RELIEFENTRIES=4|SMDPAD.CONNECTSTYLE=Relief|SMDPAD.AIRGAPWIDTH=8mil|SMDPAD.RELIEFCONDUCTORWIDTH=8mil|VIA.CONNECTSTYLE=Direct",
        ]);
        let styles: Vec<_> = b
            .scoped
            .values()
            .map(|x| x.rule.set.connect.unwrap())
            .map(|c| (c.style.unwrap(), c.gap_nm))
            .collect();
        assert_eq!(
            styles,
            [
                (Connect::Thermal, Some(254_000)),
                (Connect::Thermal, Some(203_200)),
                (Connect::Solid, None),
            ]
        );
    }
}
