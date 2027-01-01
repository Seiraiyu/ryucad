//! Lint preferences by scope and layer (ryueda 16.I, design 1360 phase 14).
//!
//! A preference may be the organisation's (its style's `lint.board`), the
//! project's (`lint.json`'s `board`) or the board's (`boards/<b>/lint.json`),
//! and in each may hold for the whole board or for what a query names.
//! [`Lints`] puts the three together. For one setting of one subject the
//! value is, first to last: the organisation's where it locks the setting;
//! the board's scoped ones by priority, then its own; the project's
//! likewise; the organisation's; the rule's default. A rule a layer calls
//! mandatory is that layer's whole: the weights, severities and thresholds
//! of the layers below aren't read, since a threshold loosened far enough
//! is the rule off.
//!
//! A scope the rule can't follow is a fault, never ignored: every rule says
//! what it is about ([`Subject`]), and a query may ask only what that knows.

use super::super::drc::Finding;
use super::super::load::BoardFiles;
use super::super::rules::{On, PartFacts, Rules};
use super::super::shapes::{BoardShapes, PadInfo, TrackInfo, ViaInfo};
use super::{BoardRule, NORMALISE_PER, Of, Param, Prefs, rule};
use crate::error::Code;
use crate::fault::Fault;
use crate::id::Id;
use crate::project::Project;
use crate::query::{Kind, Query, Subject as Facts};
use crate::rulelang::Effective;
use ryusch::lint::Severity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

/// What a rule's finding is about: what a scope is matched against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    Part,
    Net,
    Track,
    Pad,
    Via,
    Pour,
}

impl Subject {
    pub fn word(self) -> &'static str {
        match self {
            Subject::Part => "part",
            Subject::Net => "net",
            Subject::Track => "track",
            Subject::Pad => "pad",
            Subject::Via => "via",
            Subject::Pour => "pour",
        }
    }

    /// The query terms it answers.
    pub fn terms(self) -> &'static [&'static str] {
        match self {
            Subject::Part => &[
                "part",
                "footprint",
                "category",
                "part_class",
                "layer",
                "side",
                "region",
                "touching",
            ],
            Subject::Net => &["net", "class", "diff_pair"],
            Subject::Track => &[
                "net",
                "class",
                "diff_pair",
                "layer",
                "side",
                "kind",
                "region",
                "touching",
                "in_pour",
            ],
            Subject::Pad => &[
                "net",
                "class",
                "diff_pair",
                "layer",
                "side",
                "kind",
                "part",
                "footprint",
                "category",
                "part_class",
                "region",
                "touching",
                "in_pour",
            ],
            Subject::Via => &[
                "net",
                "class",
                "diff_pair",
                "layer",
                "kind",
                "region",
                "touching",
                "in_pour",
                "via_style",
            ],
            Subject::Pour => &[
                "net",
                "class",
                "diff_pair",
                "layer",
                "side",
                "kind",
                "region",
                "touching",
            ],
        }
    }

    /// The kinds a `kind` term may name for it.
    fn kinds(self) -> &'static [Kind] {
        match self {
            Subject::Part | Subject::Net => &[],
            Subject::Track => &[Kind::Track],
            Subject::Pad => &[Kind::SmdPad, Kind::ThPad, Kind::Pad],
            Subject::Via => &[Kind::Via],
            Subject::Pour => &[Kind::Pour, Kind::Plane],
        }
    }

    fn answers(self, q: &Query) -> bool {
        match q {
            Query::Kind(k) => self.kinds().contains(k),
            _ => self.terms().contains(&q.key()),
        }
    }
}

/// The terms any board can answer, whatever its rooms and classes: what an
/// organisation's or a project's scope may use.
const ANY_BOARD: &[&str] = &[
    "net",
    "diff_pair",
    "layer",
    "side",
    "kind",
    "part",
    "footprint",
    "category",
    "in_pour",
];

/// A rule's preference where its scope holds. The highest priority wins,
/// setting by setting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedPref {
    pub priority: i64,
    pub rule: String,
    pub scope: Query,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Which file a preference is in, the strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Board,
    Project,
    Org,
}

impl Layer {
    pub const ALL: [Layer; 3] = [Layer::Board, Layer::Project, Layer::Org];

    /// Which layer, as a request names it.
    pub fn word_of(self) -> &'static str {
        match self {
            Layer::Board => "board",
            l => l.word(),
        }
    }

    /// Its name in answers.
    pub fn word(self) -> &'static str {
        match self {
            Layer::Board => "lint.json",
            Layer::Project => "project",
            Layer::Org => "org",
        }
    }
}

/// Where a setting's value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source<'a> {
    Default,
    /// A layer's own value.
    Of(Layer),
    /// A layer's scoped preference.
    Scoped(Layer, &'a Id),
}

impl Source<'_> {
    /// `default`, `lint.json`, `project`, `org`, or `scoped:<id>` with the
    /// project's and the organisation's named before it.
    pub fn word(&self) -> String {
        match self {
            Source::Default => "default".into(),
            Source::Of(l) => l.word().into(),
            Source::Scoped(Layer::Board, id) => format!("scoped:{id}"),
            Source::Scoped(l, id) => format!("{}:scoped:{id}", l.word()),
        }
    }
}

/// A value offered for a setting: where (everywhere, when it has no
/// scope), what, and by whom.
#[derive(Clone, Copy, Debug)]
pub struct Offer<'a, T> {
    pub scope: Option<&'a Query>,
    pub value: T,
    pub source: Source<'a>,
}

/// Every value offered for one setting, the winner of a subject the first
/// whose scope holds it. The last has no scope, and none before it lacks
/// one.
#[derive(Clone, Debug)]
pub struct Offers<'a, T>(pub Vec<Offer<'a, T>>);

impl<'a, T: Copy> Offers<'a, T> {
    /// Whether some scope decides.
    pub fn scoped(&self) -> bool {
        self.0.len() > 1
    }

    /// The value with no scope: what the whole board has.
    pub fn whole(&self) -> &Offer<'a, T> {
        self.0.last().expect("a default")
    }

    /// The offer that holds for a subject.
    pub fn of(&self, s: &Facts) -> &Offer<'a, T> {
        (self.0.iter())
            .find(|o| o.scope.is_none_or(|q| q.matches(s)))
            .unwrap_or(self.whole())
    }

    /// The value for a subject, which is made only when some scope asks.
    pub fn value<'s>(&self, s: impl FnOnce() -> Facts<'s>) -> T {
        if self.scoped() {
            self.of(&s()).value
        } else {
            self.whole().value
        }
    }
}

impl<T: Copy + Ord> Offers<'_, T> {
    /// The largest value any subject may have.
    pub fn most(&self) -> T {
        self.0.iter().map(|o| o.value).max().expect("a default")
    }

    /// The least.
    pub fn least(&self) -> T {
        self.0.iter().map(|o| o.value).min().expect("a default")
    }
}

/// A setting of a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setting<'a> {
    Weight,
    Severity,
    Param(&'a str),
}

impl Setting<'_> {
    fn lock(self, code: &str) -> String {
        match self {
            Setting::Weight => format!("lint.board.weights.{code}"),
            Setting::Severity => format!("lint.board.severity.{code}"),
            Setting::Param(n) => format!("lint.board.params.{code}.{n}"),
        }
    }
}

/// Whether `lock` (less its `lint.board.`) names a setting of board lint.
pub fn lock_ok(lock: &str) -> bool {
    if let Some(c) = (lock.strip_prefix("weights.")).or_else(|| lock.strip_prefix("severity.")) {
        return rule(c).is_some();
    }
    lock.strip_prefix("params.")
        .and_then(|p| p.split_once('.'))
        .is_some_and(|(c, n)| rule(c).is_some_and(|r| r.param(n).is_some()))
}

/// Whether some of the queries asks `in_pour`, and `via_style`.
fn asks_in<'q>(all: impl Iterator<Item = &'q Query>) -> (bool, bool) {
    let (mut pour, mut style) = (false, false);
    for q in all {
        q.walk("", &mut |_, t| match t {
            Query::InPour(_) => pour = true,
            Query::ViaStyle(_) => style = true,
            _ => {}
        });
    }
    (pour, style)
}

/// [`asks_in`] of what the rules select.
pub(crate) fn asks_of<'e>(rules: impl Iterator<Item = &'e Effective>) -> (bool, bool) {
    asks_in(rules.flat_map(|r| std::iter::once(&r.rule.select).chain(r.rule.require.queries())))
}

/// A board's lint preferences, its project's and its organisation's put
/// together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lints {
    /// By [`Layer`], in its order.
    layers: [Prefs; 3],
    /// Each layer's scoped preferences, highest priority first.
    order: [Vec<(Id, ScopedPref)>; 3],
    /// The organisation's locks on board lint.
    locks: BTreeSet<String>,
    /// The organisation's, the libraries' and the project's own board
    /// rules, each at its weight and severity now.
    rules: Vec<Effective>,
}

impl From<Prefs> for Lints {
    /// A board's own preferences, under no others.
    fn from(p: Prefs) -> Lints {
        Lints::new(p, Prefs::default(), Prefs::default(), BTreeSet::new())
    }
}

impl Lints {
    pub fn new(board: Prefs, project: Prefs, org: Prefs, locks: BTreeSet<String>) -> Lints {
        let layers = [board, project, org];
        let order = layers.each_ref().map(|p| {
            let mut v: Vec<(Id, ScopedPref)> =
                (p.scoped.iter().map(|(k, s)| (k.clone(), s.clone()))).collect();
            // By priority, then by ID where a file's fault has two alike.
            v.sort_by(|a, b| (b.1.priority.cmp(&a.1.priority)).then_with(|| a.0.cmp(&b.0)));
            v
        });
        Lints {
            layers,
            order,
            locks,
            rules: Vec::new(),
        }
    }

    /// The board rules it judges by, each layer's.
    pub fn rules(&self) -> &[Effective] {
        &self.rules
    }

    /// With rule `e` in place of any of its full ID, as one tried is.
    pub(crate) fn with_rule(mut self, e: Effective) -> Lints {
        match self.rules.iter_mut().find(|r| r.full == e.full) {
            Some(r) => *r = e,
            None => self.rules.push(e),
        }
        self
    }

    /// The board rule of a full ID (`project:upright`).
    pub fn user(&self, full: &str) -> Option<&Effective> {
        self.rules.iter().find(|r| r.full == full)
    }

    /// A board's under its project's and organisation's. A file that
    /// doesn't read gives nothing: its fault is the file's.
    pub fn of(p: &Project, b: &BoardFiles) -> Lints {
        let own = match &b.lint {
            Some(crate::library::Loaded { item: Ok(p), .. }) => p.clone(),
            _ => Prefs::default(),
        };
        Lints::under(p, own)
    }

    /// `own`, a board's, under `p`'s project's and organisation's.
    pub fn under(p: &Project, own: Prefs) -> Lints {
        let org = (p.org_style.as_ref()).and_then(|o| o.style.item.as_ref().ok());
        let locks = (org.iter())
            .flat_map(|o| &o.locks)
            .filter(|l| l.starts_with("lint.board."))
            .cloned()
            .collect();
        let layer = org.map(|o| o.lint.board.clone()).unwrap_or_default();
        let mut out = Lints::new(own, p.lint_board.clone(), layer, locks);
        let has = |l: &crate::library::Library| !l.rules.is_empty();
        if !p.rules.is_empty() || p.libraries.iter().any(|(_, l)| l.as_ref().is_ok_and(has)) {
            // Never a person's: a check is the same whoever runs it.
            let all = crate::rulelang::cache::layers(p, None);
            out.rules = all.rules.iter().filter(|r| r.board()).cloned().collect();
        }
        out
    }

    /// `own`, `p`'s project's, under its organisation's.
    pub fn over(p: &Project, own: Prefs) -> Lints {
        let l = Lints::under(p, Prefs::default());
        let [_, _, org] = l.layers;
        Lints {
            rules: l.rules,
            ..Lints::new(Prefs::default(), own, org, l.locks)
        }
    }

    pub fn layer(&self, l: Layer) -> &Prefs {
        &self.layers[l as usize]
    }

    /// The layer whose word on a setting is the last: the organisation where
    /// it locks it, or the one that calls the rule mandatory.
    fn held_by(&self, code: &str, s: Setting) -> Option<Layer> {
        if !self.locks.is_empty() && self.locks.contains(&s.lock(code)) {
            return Some(Layer::Org);
        }
        self.mandatory(code)
    }

    /// The layer that makes `code` mandatory: the organisation before the
    /// project.
    pub fn mandatory(&self, code: &str) -> Option<Layer> {
        [Layer::Org, Layer::Project]
            .into_iter()
            .find(|l| self.layer(*l).mandatory.contains(code))
    }

    /// Every rule some layer makes mandatory, with the layer whose word
    /// holds.
    pub fn mandatories(&self) -> Vec<(Code, Layer)> {
        let mut codes: Vec<&String> = [Layer::Org, Layer::Project]
            .into_iter()
            .flat_map(|l| &self.layer(l).mandatory)
            .collect();
        codes.sort();
        codes.dedup();
        (codes.into_iter())
            .filter_map(|c| Some((super::code_of(c)?, self.mandatory(c)?)))
            .collect()
    }

    fn offers<'a, T: Copy>(
        &'a self,
        code: &str,
        s: Setting,
        own: impl Fn(&'a Prefs) -> Option<T>,
        scoped: impl Fn(&'a ScopedPref) -> Option<T>,
        default: T,
    ) -> Offers<'a, T> {
        let from = self.held_by(code, s).map_or(0, |l| l as usize);
        let mut out = Vec::new();
        for l in &Layer::ALL[from..] {
            for (id, p) in &self.order[*l as usize] {
                if p.rule == code
                    && let Some(value) = scoped(p)
                {
                    out.push(Offer {
                        scope: Some(&p.scope),
                        value,
                        source: Source::Scoped(*l, id),
                    });
                }
            }
            if let Some(value) = own(self.layer(*l)) {
                out.push(Offer {
                    scope: None,
                    value,
                    source: Source::Of(*l),
                });
                return Offers(out);
            }
        }
        out.push(Offer {
            scope: None,
            value: default,
            source: Source::Default,
        });
        Offers(out)
    }

    /// A rule's weight.
    pub fn weight(&self, code: &str) -> Offers<'_, i64> {
        self.offers(
            code,
            Setting::Weight,
            |p| p.weights.get(code).copied(),
            |p| p.weight,
            rule(code).map_or(0, |r| r.rule.weight),
        )
    }

    /// A rule's severity: a warning by default.
    pub fn severity(&self, code: &str) -> Offers<'_, Severity> {
        self.offers(
            code,
            Setting::Severity,
            |p| p.severity.get(code).copied(),
            |p| p.severity,
            Severity::Warning,
        )
    }

    /// A rule's threshold. Panics on one the rule doesn't have: a rule
    /// reads only its own.
    pub fn param(&self, code: &str, name: &str) -> Offers<'_, i64> {
        let p = rule(code)
            .and_then(|r| r.param(name))
            .unwrap_or_else(|| panic!("{code} has no parameter {name}"));
        self.offers(
            code,
            Setting::Param(name),
            |p| p.params.get(code).and_then(|m| m.get(name)).copied(),
            |p| p.params.get(name).copied(),
            p.default,
        )
    }

    /// Whether some scope decides one of the rule's thresholds.
    pub fn scopes_params(&self, r: &BoardRule) -> bool {
        self.order.iter().any(|l| !l.is_empty())
            && (r.params.iter()).any(|p| self.param(r.code(), p.name).scoped())
    }

    /// The parameters of `code` as a finding's details hold them, each the
    /// value `s` has.
    pub fn params_json(&self, code: &str, s: Option<&Facts>) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        for p in rule(code).iter().flat_map(|r| r.params) {
            let offers = self.param(code, p.name);
            let o = s.map_or(offers.whole(), |s| offers.of(s));
            m.insert(
                p.name.into(),
                serde_json::json!({"value": o.value, "source": o.source.word()}),
            );
        }
        serde_json::Value::Object(m)
    }

    pub fn normalise_per(&self) -> u32 {
        (self.layers.iter())
            .find_map(|p| p.normalise_per)
            .unwrap_or(NORMALISE_PER)
    }

    fn scopes(&self) -> impl Iterator<Item = &ScopedPref> {
        self.order.iter().flatten().map(|(_, s)| s)
    }

    /// Whether some scope or rule asks `in_pour`, and `via_style`.
    pub fn asks(&self) -> (bool, bool) {
        let (a, b) = asks_in(self.scopes().map(|s| &s.scope));
        let (c, d) = asks_of(self.rules.iter());
        (a || c, b || d)
    }

    /// What of it changes what the rules find, or DRC's findings, for the
    /// live state's rules key: thresholds, their scopes and locks, the
    /// mandatory rules, and which facts any scope asks. A weight or a
    /// severity only prices a finding, and isn't here. Empty where every
    /// rule is as it comes.
    pub fn key(&self) -> String {
        let params: Vec<_> = self.layers.iter().map(|p| &p.params).collect();
        let scoped: Vec<Vec<_>> = (self.order.iter())
            .map(|l| {
                (l.iter())
                    .filter(|(_, s)| !s.params.is_empty())
                    .map(|(id, s)| (id, &s.rule, &s.scope, &s.params))
                    .collect()
            })
            .collect();
        let mandatory = [Layer::Org, Layer::Project].map(|l| &self.layer(l).mandatory);
        let asks = self.asks();
        if params.iter().all(|p| p.is_empty())
            && scoped.iter().all(Vec::is_empty)
            && mandatory.iter().all(|m| m.is_empty())
            && asks == (false, false)
            && self.rules.is_empty()
        {
            return String::new();
        }
        let locks: Vec<_> = (self.locks.iter())
            .filter(|l| l.starts_with("lint.board.params."))
            .collect();
        // What each rule judges and says; a weight or a severity prices it.
        let rules: Vec<_> = (self.rules.iter())
            .map(|r| {
                let r2 = &r.rule;
                (&r.full, &r2.what, &r2.select, &r2.require, r.mandatory())
            })
            .collect();
        format!("{params:?} {scoped:?} {mandatory:?} {asks:?} {locks:?} {rules:?}")
    }

    /// The settings `layer`'s file makes that a stronger one holds: the
    /// pointer (below the file's board section), the lock, and why.
    pub fn broken(&self, layer: Layer) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        let mut say = |code: &str, s: Setting, ptr: String| {
            if let Some((lock, why)) = self.held(layer, code, s) {
                out.push((ptr, lock, why));
            }
        };
        let p = self.layer(layer);
        for c in p.weights.keys() {
            say(c, Setting::Weight, format!("/weights/{c}"));
        }
        for c in p.severity.keys() {
            say(c, Setting::Severity, format!("/severity/{c}"));
        }
        for (c, m) in &p.params {
            for n in m.keys() {
                say(c, Setting::Param(n), format!("/params/{c}/{n}"));
            }
        }
        for (id, s) in &p.scoped {
            if s.weight.is_some() {
                say(&s.rule, Setting::Weight, format!("/scoped/{id}/weight"));
            }
            if s.severity.is_some() {
                say(&s.rule, Setting::Severity, format!("/scoped/{id}/severity"));
            }
            for n in s.params.keys() {
                say(
                    &s.rule,
                    Setting::Param(n),
                    format!("/scoped/{id}/params/{n}"),
                );
            }
        }
        out
    }

    /// [`Lints::broken`] as faults of the file at `path`, where the
    /// preferences stand at `at`.
    pub fn locked(&self, layer: Layer, path: &str, at: &str) -> Vec<Fault> {
        (self.broken(layer).into_iter())
            .map(|(ptr, lock, why)| {
                Fault::error(Code::StyleLocked, why)
                    .with("path", path)
                    .with("pointer", format!("{at}{ptr}"))
                    .with("lock", lock)
            })
            .collect()
    }

    /// Why `layer` can't make a setting: the lock and its words.
    fn held(&self, layer: Layer, code: &str, s: Setting) -> Option<(String, String)> {
        let by = self.held_by(code, s).filter(|by| *by > layer)?;
        let lock = s.lock(code);
        if self.locks.contains(&lock) {
            let why = format!("the organisation's style locks {lock}");
            return Some((lock, why));
        }
        let who = if by == Layer::Org {
            "the organisation"
        } else {
            "the project"
        };
        Some((
            format!("lint.board.mandatory.{code}"),
            format!(
                "{who} makes {code} mandatory: its weight, severity and thresholds are {who}'s, and a finding is waived in rules.json"
            ),
        ))
    }
}

/// What is wrong with a layer's preferences as written: `at` is where they
/// stand in their file.
pub fn faults(p: &Prefs, layer: Layer, at: &str) -> Vec<Fault> {
    let mut out = Vec::new();
    let bad = |ptr: String, msg: String| {
        Fault::error(Code::InvalidDocument, msg).with("pointer", format!("{at}{ptr}"))
    };
    if layer == Layer::Board && !p.mandatory.is_empty() {
        out.push(bad(
            "/mandatory".into(),
            "a project (lint.json's board) or an organisation (its style's lint.board) makes a rule mandatory; for one board, its severity says error".into(),
        ));
    }
    for (i, c) in p.mandatory.iter().enumerate() {
        if rule(c).is_none() {
            out.push(bad(
                format!("/mandatory/{i}"),
                format!("{c} isn't a board lint rule"),
            ));
        }
        if p.severity.get(c) == Some(&Severity::Off) {
            out.push(bad(
                format!("/severity/{c}"),
                format!("{c} is mandatory here, so it can't be off"),
            ));
        }
    }
    let mut seen: BTreeMap<i64, &Id> = BTreeMap::new();
    for (id, s) in &p.scoped {
        let me = format!("/scoped/{id}");
        if s.priority < 0 {
            out.push(bad(
                format!("{me}/priority"),
                "a priority is 0 or more".into(),
            ));
        } else if let Some(other) = seen.insert(s.priority, id) {
            out.push(bad(
                format!("{me}/priority"),
                format!(
                    "preference {id} has preference {other}'s priority {}: priorities are unique",
                    s.priority
                ),
            ));
        }
        let Some(r) = rule(&s.rule) else {
            out.push(bad(
                format!("{me}/rule"),
                format!("{} isn't a board lint rule", s.rule),
            ));
            continue;
        };
        if s.weight.is_none() && s.severity.is_none() && s.params.is_empty() {
            out.push(bad(
                me.clone(),
                format!("preference {id} sets nothing: give a weight, a severity or params"),
            ));
        }
        if let Some(w) = s.weight.filter(|w| *w < 0) {
            out.push(bad(
                format!("{me}/weight"),
                format!("{}'s weight {w} is negative", s.rule),
            ));
        }
        if p.mandatory.contains(&s.rule) && s.severity == Some(Severity::Off) {
            out.push(bad(
                format!("{me}/severity"),
                format!("{} is mandatory here, so it can't be off", s.rule),
            ));
        }
        for (n, v) in &s.params {
            let ptr = format!("{me}/params/{n}");
            match r.param(n) {
                None => out.push(bad(
                    ptr,
                    format!("{} has no parameter {n}; it has {}", s.rule, super::names(r)),
                )),
                Some(p) if *v < p.min || *v > p.max => out.push(bad(
                    ptr,
                    format!(
                        "{}.{n} = {v} is out of its range {}..={} {}",
                        s.rule, p.min, p.max, p.unit
                    ),
                )),
                Some(p) if r.of.is_empty() || p.of == Of::Board => out.push(bad(
                    ptr,
                    format!(
                        "{}.{n} is about the whole board, so it can't be scoped: set it without a scope",
                        s.rule
                    ),
                )),
                Some(_) => {}
            }
        }
        out.extend(
            scope_faults(r, s, layer)
                .into_iter()
                .map(|(ptr, msg, terms)| {
                    let f = bad(format!("{me}/scope{ptr}"), msg);
                    if terms.is_empty() {
                        f
                    } else {
                        f.with("terms", terms)
                    }
                }),
        );
    }
    out
}

/// What is wrong with a board's own preferences beside the board: a scope
/// naming a class, layer, part class, via style or room it doesn't have,
/// and a setting a stronger layer holds.
pub fn judge(p: &Project, b: &BoardFiles, own: &Prefs, copper: usize) -> Vec<Fault> {
    let path = format!("{}/{}", super::super::file::board_dir(&b.id), super::FILE);
    let mut out = Lints::under(p, own.clone()).locked(Layer::Board, &path, "");
    if own.scoped.is_empty() {
        return out;
    }
    let none = super::super::rules::RulesFile::default();
    let rules = (b.rules.as_ref()).map_or(&none, |r| r.item.as_ref().unwrap_or(&none));
    let styles = super::super::facts::styles(rules);
    let classes: BTreeSet<Id> = p.conn.classes.keys().cloned().collect();
    for (id, s) in &own.scoped {
        let at = format!("/scoped/{id}/scope");
        let mut found = Vec::new();
        super::super::rules::query_faults(
            &s.scope, &at, rules, &styles, copper, &classes, &mut found,
        );
        // What a term says of itself is the file's own fault, said there.
        found.retain(|f| f.error.code != Code::InvalidDocument);
        s.scope.walk(&at, &mut |ptr, t| {
            let (Query::Touching(room) | Query::Region(room)) = t else {
                return;
            };
            if !b.rooms.keys().any(|k| k.as_str() == room) {
                found.push(
                    Fault::error(
                        Code::BoardRoomNotFound,
                        format!("the board has no room {room}"),
                    )
                    .with("pointer", ptr)
                    .with("room", room),
                );
            }
        });
        out.extend(found.into_iter().map(|f| f.with("path", &path)));
    }
    out
}

/// What of `s`'s scope its rule can't follow, by the pointer below the
/// scope, with the terms that would work.
fn scope_faults(
    r: &BoardRule,
    s: &ScopedPref,
    layer: Layer,
) -> Vec<(String, String, Vec<&'static str>)> {
    if r.of.is_empty() {
        return vec![(
            String::new(),
            format!(
                "{} is about the whole board, so nothing of it can be scoped: set it without a scope",
                r.code()
            ),
            Vec::new(),
        )];
    }
    // Every setting must have a subject that can answer: a weight or a
    // severity any of the rule's, a threshold its own.
    let mut asked: Vec<(String, Vec<Subject>)> = Vec::new();
    if s.weight.is_some() || s.severity.is_some() || s.params.is_empty() {
        asked.push((r.code().to_owned(), r.of.to_vec()));
    }
    for p in s.params.keys().filter_map(|n| r.param(n)) {
        let of = match p.of {
            Of::Rule => r.of.to_vec(),
            Of::Only(x) => vec![x],
            Of::Board => continue,
        };
        asked.push((format!("{}.{}", r.code(), p.name), of));
    }
    let mut out = Vec::new();
    s.scope.walk("", &mut |ptr, q| {
        if let Some(m) = q.own_fault() {
            out.push((ptr.to_owned(), m, Vec::new()));
            return;
        }
        if matches!(
            q,
            Query::All(_) | Query::Any(_) | Query::Not(_) | Query::Everything(_)
        ) {
            return;
        }
        for (what, of) in &asked {
            if of.iter().any(|x| x.answers(q)) {
                continue;
            }
            let mut terms: Vec<&str> = of.iter().flat_map(|x| x.terms()).copied().collect();
            if layer != Layer::Board {
                terms.retain(|t| ANY_BOARD.contains(t));
            }
            terms.sort_unstable();
            terms.dedup();
            let who: Vec<&str> = of.iter().map(|x| x.word()).collect();
            let asked = match q {
                Query::Kind(k) => format!("kind {}", k.as_str()),
                _ => q.key().to_owned(),
            };
            out.push((
                ptr.to_owned(),
                format!(
                    "{what} is judged by {}, which can't answer {asked}; it answers {}",
                    who.join(" or "),
                    terms.join(", ")
                ),
                terms,
            ));
            return;
        }
        if layer != Layer::Board && !ANY_BOARD.contains(&q.key()) {
            out.push((
                ptr.to_owned(),
                format!(
                    "{} names something of one board: a {}'s scope uses {}",
                    q.key(),
                    if layer == Layer::Org {
                        "organisation"
                    } else {
                        "project"
                    },
                    ANY_BOARD.join(", ")
                ),
                ANY_BOARD.to_vec(),
            ));
        }
    });
    out
}

/// What a board's rules, thresholds and prices ask of the board's items,
/// found by their references: one way to a subject, so a threshold and a
/// price never disagree about one.
pub struct Subjects<'a> {
    rules: &'a Rules,
    shapes: &'a BoardShapes,
    board: &'a str,
    labels: OnceLock<BTreeMap<&'a str, &'a PartFacts>>,
    /// Which side each part is on, by its owner: whether the bottom.
    sides: OnceLock<HashMap<&'a str, bool>>,
    tracks: OnceLock<HashMap<&'a str, &'a TrackInfo>>,
    vias: OnceLock<HashMap<&'a str, &'a ViaInfo>>,
    pads: OnceLock<HashMap<&'a str, &'a PadInfo>>,
    pours: OnceLock<HashMap<&'a str, &'a super::super::pour::PourInfo>>,
}

impl<'a> Subjects<'a> {
    pub fn new(rules: &'a Rules, shapes: &'a BoardShapes, board: &'a str) -> Subjects<'a> {
        Subjects {
            rules,
            shapes,
            board,
            labels: OnceLock::new(),
            sides: OnceLock::new(),
            tracks: OnceLock::new(),
            vias: OnceLock::new(),
            pads: OnceLock::new(),
            pours: OnceLock::new(),
        }
    }

    pub fn board(&self) -> &'a str {
        self.board
    }

    pub fn net<'s>(&'s self, net: &'s str) -> Facts<'s> {
        self.rules.subject_net(Some(net))
    }

    /// A part by its owner (`<board>:<label>`), on the side its courtyard,
    /// else its SMD pads, are on; one with neither has no known side.
    pub fn part<'s>(&'s self, owner: &'s str) -> Facts<'s> {
        let labels = self.labels.get_or_init(|| self.rules.labels());
        let sides = self.sides.get_or_init(|| {
            let mut m: HashMap<&str, bool> = HashMap::new();
            for p in &self.shapes.pads {
                if p.top != p.bottom
                    && p.hole.is_none()
                    && let Some((o, _)) = p.reference.rsplit_once('/')
                {
                    m.entry(o).or_insert(p.bottom);
                }
            }
            for c in &self.shapes.courtyards {
                m.insert(&c.owner, c.bottom);
            }
            m
        });
        match sides.get(owner) {
            Some(b) => self.rules.subject_placed(owner, labels, *b),
            None => self.rules.subject_owner(owner, labels),
        }
    }

    /// The object `reference` names (`<board>:track/<id>`, `…:via/<id>`,
    /// `…:pour/<id>`), `None` for one the board doesn't have.
    pub fn object<'s>(&'s self, reference: &'s str) -> Option<Facts<'s>> {
        let (kind, id) = (reference.strip_prefix(self.board)?)
            .strip_prefix(':')?
            .split_once('/')?;
        match kind {
            "track" => {
                let by = self.tracks.get_or_init(|| {
                    (self.shapes.tracks.iter().map(|t| (t.id.as_str(), t))).collect()
                });
                let t = by.get(id)?;
                let l = t.layer.index(self.shapes.n())?;
                let layer = self.rules.layer_names.get(l)?;
                Some(self.rules.subject_track(t, layer, reference))
            }
            "via" => {
                let by = self.vias.get_or_init(|| {
                    (self.shapes.vias.iter().map(|v| (v.id.as_str(), v))).collect()
                });
                Some(self.rules.subject_via(by.get(id)?, reference))
            }
            "pour" => {
                let by = self.pours.get_or_init(|| {
                    (self.shapes.pours.iter().map(|p| (p.id.as_str(), p))).collect()
                });
                let p = by.get(id)?;
                let kind = if p.whole { Kind::Plane } else { Kind::Pour };
                Some(self.rules.subject_object(
                    Some(&p.net),
                    kind,
                    On::One(self.rules.layer_names.get(p.layer)?),
                    None,
                    reference,
                ))
            }
            _ => None,
        }
    }

    pub fn pad<'s>(&'s self, reference: &'s str) -> Option<Facts<'s>> {
        let by = self
            .pads
            .get_or_init(|| (self.shapes.pads.iter().map(|p| (p.reference.as_str(), p))).collect());
        Some(self.rules.subject_pad(by.get(reference)?))
    }

    /// The object `full` (`<board>:R1`, `<board>:net:GND`,
    /// `<board>:track/<id>`, `<board>:R1/2`) as a subject of rule `r`,
    /// `None` where it isn't one.
    pub fn named<'s>(&'s self, full: &'s str, r: &BoardRule) -> Option<Facts<'s>> {
        let rest = full.strip_prefix(self.board)?.strip_prefix(':')?;
        for x in r.of {
            let got = match x {
                Subject::Part => (self.rules.labels().contains_key(rest)).then(|| self.part(full)),
                Subject::Net => {
                    let n = rest.strip_prefix("net:").unwrap_or(rest);
                    (self.shapes.pads.iter().any(|p| p.net.as_deref() == Some(n)))
                        .then(|| self.net(n))
                }
                Subject::Pad => self.pad(full),
                Subject::Track => self.object(full).filter(|_| rest.starts_with("track/")),
                Subject::Via => self.object(full).filter(|_| rest.starts_with("via/")),
                Subject::Pour => self.object(full).filter(|_| rest.starts_with("pour/")),
            };
            if got.is_some() {
                return got;
            }
        }
        None
    }

    /// What a finding of board lint is about; `None` for a rule about the
    /// whole board.
    pub fn of<T>(&self, f: &Finding, with: impl FnOnce(&Facts) -> T) -> Option<T> {
        let r = rule(&super::name(f.code))?;
        let d = &f.details;
        let said = |k: &str| (d[k].as_str()).or_else(|| d["drc_details"][k].as_str());
        let first = f.refs.first().map(String::as_str);
        let s = match r.of {
            [] => return None,
            [Subject::Part] => {
                // Those that name more than the part say which it is.
                let label = match f.code {
                    Code::PcbDecapFar => said("capacitor"),
                    Code::PcbIdiomApart | Code::PcbAccessBlocked | Code::PcbUnderPart => {
                        said("part")
                    }
                    _ => first,
                }?;
                let owner = if label.starts_with(&format!("{}:", self.board)) {
                    label.to_owned()
                } else {
                    format!("{}:{label}", self.board)
                };
                return Some(with(&self.part(&owner)));
            }
            [Subject::Net] => {
                let net = said("net")
                    .or_else(|| (first?.strip_prefix(self.board)?).strip_prefix(":net:"))?;
                self.net(net)
            }
            [Subject::Pad] => self.pad(said("pad")?)?,
            _ => self.object(first?)?,
        };
        Some(with(&s))
    }
}

/// A rule's parameter that a scope may set, for the ones that ask.
pub fn scopable(r: &BoardRule, p: &Param) -> bool {
    !r.of.is_empty() && p.of != Of::Board
}

#[cfg(test)]
mod tests {
    use super::super::RULES;
    use super::*;
    use serde_json::{Value, json};

    fn prefs(v: Value) -> Prefs {
        serde_json::from_value(v).unwrap()
    }

    /// `layer`'s faults of one scoped preference: pointers and words.
    fn told(layer: Layer, one: Value) -> Vec<(String, String)> {
        let p = prefs(json!({"scoped": {"s": one}}));
        faults(&p, layer, "")
            .into_iter()
            .map(|f| {
                assert!(f.is_error());
                let at = f.error.details["pointer"].as_str().unwrap().to_owned();
                (at, f.error.message)
            })
            .collect()
    }

    /// Every query term, once, with a value of its own.
    fn terms() -> Vec<Value> {
        vec![
            json!({"net": "GND"}),
            json!({"class": "hv"}),
            json!({"diff_pair": "USB"}),
            json!({"layer": ["top"]}),
            json!({"side": "top"}),
            json!({"footprint": "R0402"}),
            json!({"part": "R1"}),
            json!({"category": "resistor"}),
            json!({"part_class": "fine"}),
            json!({"region": "input"}),
            json!({"touching": "input"}),
            json!({"in_pour": true}),
            json!({"via_style": "std"}),
            json!({"kind": "track"}),
            json!({"kind": "smd_pad"}),
            json!({"kind": "via"}),
            json!({"kind": "pour"}),
            json!({"kind": "silk"}),
            json!({"tag": "hv"}),
            json!({"name": "A"}),
        ]
    }

    /// A rule's subjects are said, or it is one of the whole-board rules.
    fn net(n: &'static str) -> Facts<'static> {
        Facts {
            net: Some(n),
            ..Facts::default()
        }
    }

    #[test]
    fn every_rule_says_what_it_is_about() {
        let whole: Vec<&str> = (RULES.iter())
            .filter(|r| r.of.is_empty())
            .map(|r| r.code())
            .collect();
        assert_eq!(
            whole,
            [
                "pcb_crowded",
                "pcb_copper_imbalance",
                "pcb_board_text_missing"
            ]
        );
        for r in &RULES {
            for p in r.params {
                if let Of::Only(x) = p.of {
                    assert!(r.of.contains(&x), "{}.{}", r.code(), p.name);
                }
            }
        }
        let mut whole: Vec<String> = Vec::new();
        for r in RULES.iter().filter(|r| !r.of.is_empty()) {
            for p in r.params.iter().filter(|p| !scopable(r, p)) {
                whole.push(format!("{}.{}", r.code(), p.name));
            }
        }
        assert_eq!(
            whole,
            [
                "pcb_rotation_mixed.row_tolerance_nm",
                "pcb_rotation_mixed.row_gap_nm",
            ]
        );
    }

    /// All 28 rules against every term: a scope is taken exactly where the
    /// rule's subject answers it, and refused, at the scope, with the terms
    /// that would do, everywhere else. Never ignored.
    #[test]
    fn a_rule_takes_the_terms_its_subject_answers() {
        for r in &RULES {
            for q in terms() {
                let (key, value) = q.as_object().unwrap().iter().next().unwrap();
                let said = told(
                    Layer::Board,
                    json!({"priority": 1, "rule": r.code(), "scope": q, "weight": 2}),
                );
                let takes = r.of.iter().any(|s| match (key.as_str(), s) {
                    ("kind", s) => matches!(
                        (value.as_str().unwrap(), s),
                        ("track", Subject::Track)
                            | ("smd_pad", Subject::Pad)
                            | ("via", Subject::Via)
                            | ("pour", Subject::Pour)
                    ),
                    (k, s) => s.terms().contains(&k),
                });
                assert_eq!(said.is_empty(), takes, "{} {q}: {said:?}", r.code());
                if !takes {
                    assert_eq!(said[0].0, "/scoped/s/scope", "{} {q}", r.code());
                }
                // Above the board, only what any board can have.
                let above = told(
                    Layer::Org,
                    json!({"priority": 1, "rule": r.code(), "scope": q, "weight": 2}),
                );
                assert_eq!(
                    above.is_empty(),
                    takes && ANY_BOARD.contains(&key.as_str()),
                    "{} {q}: {above:?}",
                    r.code()
                );
            }
        }
        // Inside `not` and `all` too, at the term.
        let said = told(
            Layer::Board,
            json!({"priority": 1, "rule": "pcb_jog", "weight": 2,
                   "scope": {"all": [{"net": "A"}, {"not": {"region": "input"}}]}}),
        );
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, "/scoped/s/scope/all/1/not");
        assert!(
            said[0].1.contains("net, which can't answer region"),
            "{said:?}"
        );
        // Stitching's two thresholds each have their own subject.
        let stitch = |param: &str, q: Value| {
            told(
                Layer::Board,
                json!({"priority": 1, "rule": "pcb_stitching_sparse", "scope": q,
                       "params": {param: 1_000_000}}),
            )
            .is_empty()
        };
        assert!(stitch("reach_nm", json!({"via_style": "std"})));
        assert!(!stitch("pitch_nm", json!({"via_style": "std"})));
        assert!(stitch("pitch_nm", json!({"side": "top"})));
        assert!(!stitch("reach_nm", json!({"side": "top"})));
    }

    #[test]
    fn a_scoped_preferences_faults_are_at_their_pointers() {
        let ok = json!({"priority": 1, "rule": "pcb_decap_far", "scope": {"region": "input"},
                        "params": {"loop_max_nm": 8_000_000}});
        assert!(told(Layer::Board, ok.clone()).is_empty());
        for (patch, at, says) in [
            (
                json!({"rule": "pcb_nope"}),
                "/rule",
                "isn't a board lint rule",
            ),
            (json!({"priority": -1}), "/priority", "0 or more"),
            (json!({"params": {}}), "", "sets nothing"),
            (json!({"weight": -1}), "/weight", "negative"),
            (
                json!({"params": {"nope": 1}}),
                "/params/nope",
                "has no parameter nope",
            ),
            (
                json!({"params": {"loop_max_nm": -1}}),
                "/params/loop_max_nm",
                "out of its range",
            ),
            (
                json!({"rule": "pcb_crowded", "params": {"share_max": 500}}),
                "/params/share_max",
                "about the whole board",
            ),
            (
                json!({"scope": {"region": " "}}),
                "/scope",
                "can't be empty",
            ),
        ] {
            let mut v = ok.clone();
            for (k, x) in patch.as_object().unwrap() {
                v[k] = x.clone();
            }
            let said = told(Layer::Board, v);
            assert!(
                (said.iter()).any(|(p, m)| *p == format!("/scoped/s{at}") && m.contains(says)),
                "{patch}: {said:?}"
            );
        }
        let twice = prefs(json!({"scoped": {
            "a": {"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"}, "weight": 1},
            "b": {"priority": 1, "rule": "pcb_jog", "scope": {"net": "B"}, "weight": 2}}}));
        let f = faults(&twice, Layer::Board, "/board");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].error.details["pointer"], "/board/scoped/b/priority");
        // Mandatory: a project's or an organisation's word, never off.
        let must =
            prefs(json!({"mandatory": ["pcb_jog", "pcb_nope"], "severity": {"pcb_jog": "off"}}));
        let at = |l| -> Vec<Value> {
            (faults(&must, l, "").iter())
                .map(|f| f.error.details["pointer"].clone())
                .collect()
        };
        assert_eq!(at(Layer::Project), ["/severity/pcb_jog", "/mandatory/1"]);
        assert_eq!(
            at(Layer::Board),
            ["/mandatory", "/severity/pcb_jog", "/mandatory/1"]
        );
        assert!(serde_json::from_value::<ScopedPref>(json!({"priority": 1})).is_err());
    }

    fn layers(board: Value, project: Value, org: Value, locks: &[&str]) -> Lints {
        Lints::new(
            prefs(board),
            prefs(project),
            prefs(org),
            locks.iter().map(|l| (*l).to_owned()).collect(),
        )
    }

    /// The order under plan 1800's Decisions, one step a case: each layer
    /// taken away shows the next.
    #[test]
    fn a_setting_is_the_first_layers_that_says() {
        let one =
            |n: i64| json!({"params": {"pcb_jog": {"jog_max_nm": n}}, "weights": {"pcb_jog": n}});
        let with = |n: i64| {
            let mut v = one(n);
            v["scoped"] = json!({
                "low": {"priority": 1, "rule": "pcb_jog", "scope": {"net": "A*"},
                        "weight": n + 1, "params": {"jog_max_nm": n + 1}},
                "high": {"priority": 2, "rule": "pcb_jog", "scope": {"net": "AB"},
                         "weight": n + 2, "params": {"jog_max_nm": n + 2}},
                "other": {"priority": 3, "rule": "pcb_bends", "scope": {"net": "AB"}, "weight": 99}});
            v
        };
        let read = |l: &Lints, n: &'static str| {
            let (w, p) = (l.weight("pcb_jog"), l.param("pcb_jog", "jog_max_nm"));
            let (w, p) = (*w.of(&net(n)), *p.of(&net(n)));
            assert_eq!((w.value, w.source), (p.value, p.source));
            (w.value, w.source.word())
        };
        let said = |n: i64, w: &str| (n, w.to_owned());
        let all = layers(with(100), with(200), with(300), &[]);
        assert_eq!(read(&all, "AB"), said(102, "scoped:high"));
        assert_eq!(read(&all, "AC"), said(101, "scoped:low"));
        assert_eq!(read(&all, "B"), said(100, "lint.json"));
        let no = || json!({});
        let two = layers(no(), with(200), with(300), &[]);
        assert_eq!(read(&two, "AB"), said(202, "project:scoped:high"));
        assert_eq!(read(&two, "B"), said(200, "project"));
        let org = layers(no(), no(), with(300), &[]);
        assert_eq!(read(&org, "AC"), said(301, "org:scoped:low"));
        assert_eq!(read(&org, "B"), said(300, "org"));
        let none = Lints::default();
        assert_eq!(none.weight("pcb_jog").whole().source.word(), "default");
        assert!(!none.param("pcb_jog", "jog_max_nm").scoped());
        // The board's own beats the project's scoped.
        let own = layers(one(100), with(200), with(300), &[]);
        assert_eq!(read(&own, "AB"), said(100, "lint.json"));
        // Locked: the organisation's, scoped first, over both.
        let locks = [
            "lint.board.weights.pcb_jog",
            "lint.board.params.pcb_jog.jog_max_nm",
        ];
        let locked = layers(with(100), with(200), with(300), &locks);
        assert_eq!(read(&locked, "AB"), said(302, "org:scoped:high"));
        assert_eq!(read(&locked, "B"), said(300, "org"));
        // A lock the organisation sets no value for keeps the default.
        let bare = layers(with(100), with(200), no(), &locks[..1]);
        assert_eq!(
            bare.weight("pcb_jog").of(&net("AB")).source,
            Source::Default
        );
        assert_eq!(
            bare.param("pcb_jog", "jog_max_nm").of(&net("AB")).value,
            102
        );
        // Each setting falls through by itself.
        let half = prefs(json!({"scoped": {"s": {"priority": 1, "rule": "pcb_jog",
            "scope": {"net": "A"}, "severity": "error"}}}));
        let l = Lints::from(half);
        assert_eq!(l.severity("pcb_jog").of(&net("A")).value, Severity::Error);
        assert!(!l.weight("pcb_jog").scoped());
    }

    #[test]
    fn what_a_stronger_layer_holds_is_said_with_its_lock() {
        let set = json!({"weights": {"pcb_jog": 1}, "severity": {"pcb_jog": "off"},
            "params": {"pcb_jog": {"jog_max_nm": 1}},
            "scoped": {"s": {"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"},
                             "weight": 2, "params": {"jog_max_nm": 2}}}});
        let l = layers(
            set.clone(),
            set.clone(),
            json!({}),
            &[
                "lint.board.weights.pcb_jog",
                "lint.board.params.pcb_jog.jog_max_nm",
            ],
        );
        for at in [Layer::Board, Layer::Project] {
            let said: Vec<(String, String)> =
                l.broken(at).into_iter().map(|(p, k, _)| (p, k)).collect();
            let w = "lint.board.weights.pcb_jog".to_owned();
            let p = "lint.board.params.pcb_jog.jog_max_nm".to_owned();
            assert_eq!(
                said,
                [
                    ("/weights/pcb_jog".to_owned(), w.clone()),
                    ("/params/pcb_jog/jog_max_nm".to_owned(), p.clone()),
                    ("/scoped/s/weight".to_owned(), w),
                    ("/scoped/s/params/jog_max_nm".to_owned(), p),
                ]
            );
        }
        // Mandatory holds the threshold as it does the weight and severity.
        let l = layers(
            set.clone(),
            json!({"mandatory": ["pcb_jog"], "weights": {"pcb_jog": 7},
                "scoped": {"p": {"priority": 1, "rule": "pcb_jog", "scope": {"net": "B"},
                                 "params": {"jog_max_nm": 5}}}}),
            json!({}),
            &[],
        );
        assert!(l.broken(Layer::Project).is_empty(), "its own word");
        let said: Vec<String> = l.broken(Layer::Board).into_iter().map(|x| x.0).collect();
        assert_eq!(
            said,
            [
                "/weights/pcb_jog",
                "/severity/pcb_jog",
                "/params/pcb_jog/jog_max_nm",
                "/scoped/s/weight",
                "/scoped/s/params/jog_max_nm",
            ]
        );
        assert_eq!(l.weight("pcb_jog").whole().value, 7);
        assert_eq!(l.severity("pcb_jog").whole().value, Severity::Warning);
        // The project's own scopes still tune it; the board's don't.
        let jog = l.param("pcb_jog", "jog_max_nm");
        let default = rule("pcb_jog")
            .unwrap()
            .param("jog_max_nm")
            .unwrap()
            .default;
        assert_eq!(jog.whole().value, default);
        assert_eq!(
            (jog.of(&net("A")).value, jog.of(&net("B")).value),
            (default, 5)
        );
        assert_eq!(l.mandatories(), [(Code::PcbJog, Layer::Project)]);
        assert!(lock_ok("weights.pcb_jog") && lock_ok("params.pcb_jog.jog_max_nm"));
        for no in [
            "weights.pcb_nope",
            "params.pcb_jog",
            "params.pcb_jog.x",
            "colour",
        ] {
            assert!(!lock_ok(no), "{no}");
        }
    }

    #[test]
    fn format_2_is_only_for_what_format_1_cant_say() {
        let of = |v: Value| crate::conn::format_of(super::super::KIND, &json!(prefs(v)));
        assert_eq!(of(json!({"weights": {"pcb_jog": 1}})), 1);
        let s = json!({"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"}, "weight": 1});
        assert_eq!(of(json!({"scoped": {"s": s}})), 2);
        assert_eq!(of(json!({"scoped": {}})), 1);
    }
}
