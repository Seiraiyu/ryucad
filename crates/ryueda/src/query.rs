//! The query language (design 1360, ryueda 16.A): what a scoped rule, and
//! stage 19's selection, says it applies to. Typed JSON, one key an
//! object; `all`, `any` and `not` combine. A query is matched against a
//! [`Subject`], the facts known about one item; a fact the subject
//! doesn't carry makes its term unknown, and only a known match applies.
//! Shared with ryueda 19 (#1584), which adds a text form that reads to
//! exactly this JSON and selection-only terms rule scopes refuse.

use serde::{Deserialize, Serialize};

/// What an item is. `pad` in a query takes either pad kind.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Track,
    Arc,
    Via,
    SmdPad,
    ThPad,
    Pad,
    Pour,
    Plane,
    Graphic,
    Text,
    Silk,
    Hole,
    Courtyard,
    Body,
    // Selection only (ryueda 19.C): what the window picks on a board…
    Part,
    Outline,
    Keepout,
    Drawing,
    // …and on a sheet.
    Pin,
    Wire,
    Net,
    Label,
    Port,
    Rail,
    Bus,
    Note,
    Region,
    Sheet,
    /// A schematic component (ryueda 18.D's rules; selection too).
    Component,
    /// A harness in a block (ryueda 18.D).
    Harness,
}

impl Kind {
    /// Whether a query naming `self` takes an item of kind `item`.
    pub fn takes(self, item: Kind) -> bool {
        self == item
            || (self == Kind::Pad && matches!(item, Kind::SmdPad | Kind::ThPad))
            // ryueda 16.C: a whole pour is a plane, and a pour too.
            || (self == Kind::Pour && item == Kind::Plane)
            || (self == Kind::Wire && item == Kind::Net)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Track => "track",
            Kind::Arc => "arc",
            Kind::Via => "via",
            Kind::SmdPad => "smd_pad",
            Kind::ThPad => "th_pad",
            Kind::Pad => "pad",
            Kind::Pour => "pour",
            Kind::Plane => "plane",
            Kind::Graphic => "graphic",
            Kind::Text => "text",
            Kind::Silk => "silk",
            Kind::Hole => "hole",
            Kind::Courtyard => "courtyard",
            Kind::Body => "body",
            Kind::Part => "part",
            Kind::Outline => "outline",
            Kind::Keepout => "keepout",
            Kind::Drawing => "drawing",
            Kind::Pin => "pin",
            Kind::Wire => "wire",
            Kind::Net => "net",
            Kind::Label => "label",
            Kind::Port => "port",
            Kind::Rail => "rail",
            Kind::Bus => "bus",
            Kind::Note => "note",
            Kind::Region => "region",
            Kind::Sheet => "sheet",
            Kind::Component => "component",
            Kind::Harness => "harness",
        }
    }

    /// Every kind, in the order `query_invalid` lists them.
    pub const ALL: &'static [Kind] = &[
        Kind::Track,
        Kind::Arc,
        Kind::Via,
        Kind::SmdPad,
        Kind::ThPad,
        Kind::Pad,
        Kind::Pour,
        Kind::Plane,
        Kind::Graphic,
        Kind::Text,
        Kind::Silk,
        Kind::Hole,
        Kind::Courtyard,
        Kind::Body,
        Kind::Part,
        Kind::Outline,
        Kind::Keepout,
        Kind::Drawing,
        Kind::Pin,
        Kind::Wire,
        Kind::Net,
        Kind::Label,
        Kind::Port,
        Kind::Rail,
        Kind::Bus,
        Kind::Note,
        Kind::Region,
        Kind::Sheet,
        Kind::Component,
        Kind::Harness,
    ];

    pub fn parse(word: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| k.as_str() == word)
    }

    /// A kind a schematic rule may select (ryueda 18.D).
    pub fn schematic(self) -> bool {
        matches!(
            self,
            Kind::Component
                | Kind::Pin
                | Kind::Net
                | Kind::Rail
                | Kind::Port
                | Kind::Label
                | Kind::Bus
                | Kind::Harness
                | Kind::Region
                | Kind::Sheet
        )
    }

    /// A kind only selection takes; a rule's scope refuses it.
    pub fn selection_only(self) -> bool {
        matches!(
            self,
            Kind::Part
                | Kind::Outline
                | Kind::Keepout
                | Kind::Drawing
                | Kind::Pin
                | Kind::Wire
                | Kind::Net
                | Kind::Label
                | Kind::Port
                | Kind::Rail
                | Kind::Bus
                | Kind::Note
                | Kind::Region
                | Kind::Sheet
                | Kind::Component
                | Kind::Harness
        )
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Bottom,
}

/// One query: exactly one key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    /// A net by name (a pattern: `*` any run, `#` digits, ASCII case aside).
    Net(String),
    /// A net class by ID.
    Class(String),
    /// A differential pair: a net with a partner, either half's name
    /// matching the pattern.
    DiffPair(String),
    /// Copper layers by position name (`top`, `in1`, `bottom`).
    Layer(Vec<String>),
    Side(Side),
    Kind(Kind),
    /// A footprint by its reference (`lib/<alias>/footprint/<id>`) or ID.
    Footprint(String),
    /// A part by designator.
    Part(String),
    All(Vec<Query>),
    Any(Vec<Query>),
    Not(Box<Query>),
    /// `true`: every item.
    Everything(bool),
    /// Selection only (ryueda 19.C): what an open finding of a code
    /// matching the pattern names.
    Finding(String),
    /// A component's or net's tag (`dnp`, `critical`), case aside.
    Tag(String),
    /// A part's value, by pattern.
    Value(String),
    /// A parameter compared as `parts search` compares it.
    Param(Param),
    /// A library component's category (a rule scope since ryueda 16.E).
    Category(String),
    /// A part class by ID (`rules.json`'s `part_classes`; ryueda 16.E).
    PartClass(String),
    /// Within a distance of what `of` matches (boards only).
    Within(Within),
    /// Schematic only (ryueda 18.D): a component's library component,
    /// `alias/id`, by pattern.
    Libcomp(String),
    /// Schematic only: the subject's name (a net's, a port's, a
    /// component's designator…), by pattern.
    Name(String),
    /// Schematic only: a pin's name, by pattern.
    PinName(String),
    /// Schematic only: a pin's electrical type (`input`, `power_in`…).
    PinType(String),
    /// Schematic only: an idiom the layout found the part or pin in
    /// (`decoupling`, `pull_up`…).
    Idiom(String),
    /// Schematic only: whether a component is marked do-not-populate.
    Dnp(bool),
    /// On a schematic, the region a component is drawn in, by its title (a
    /// pattern); on a board, a room by its ID (ryueda 16.E).
    Region(String),
    /// Board only: a room the item touches, by its ID (ryueda 16.E):
    /// `region` asks for one it lies wholly inside.
    Touching(String),
    /// Board only: whether the item's copper lies wholly inside a pour of
    /// its own net on its layer (ryueda 16.F).
    InPour(bool),
    /// Board only: a via whose drill, diameter and span are a via style's,
    /// by the style's ID (ryueda 16.F).
    ViaStyle(String),
    /// Schematic only: comparisons over the subject's attributes
    /// (`voltage > 3.6 V`, `pins >= 8`; [`crate::rulelang::cmp`]).
    Where(String),
}

/// `{name, op, value}`: `op` is `=`, `>=`, `<=`, `~` or `^` (`mpn` only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    pub op: String,
    pub value: String,
}

impl Param {
    /// As `parts search` reads it, or why it doesn't.
    pub fn condition(&self) -> std::result::Result<ryueda_parts::query::Condition, String> {
        if !matches!(self.op.as_str(), "=" | ">=" | "<=" | "~" | "^") {
            return Err(format!("{} isn't an operator: =, >=, <=, ~ or ^", self.op));
        }
        ryueda_parts::query::Condition::parse(&format!("{}{}{}", self.name, self.op, self.value))
            .map_err(|e| e.message)
    }
}

/// `{distance_nm, of}`. `near` is what the caller resolved (never
/// written): the references within reach.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Within {
    pub distance_nm: i64,
    pub of: Box<Query>,
    #[serde(skip)]
    pub near: Option<std::sync::Arc<std::collections::BTreeSet<String>>>,
}

impl PartialEq for Within {
    fn eq(&self, o: &Within) -> bool {
        self.distance_nm == o.distance_nm && self.of == o.of
    }
}

impl Eq for Within {}

/// What is known about one item; `None` where it isn't known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Subject<'a> {
    pub net: Option<&'a str>,
    pub class: Option<&'a str>,
    /// The pair partner's name, for a pair's half.
    pub diff_pair: Option<&'a str>,
    pub kind: Option<Kind>,
    /// A copper layer's position name.
    pub layer: Option<&'a str>,
    pub side: Option<Side>,
    pub part: Option<&'a str>,
    pub footprint: Option<&'a str>,
    /// Its reference, for `within` (ryueda 19.C).
    pub reference: Option<&'a str>,
    /// Every copper layer it is on, for a many-layer item (a via, a
    /// through pad, a part); `layer` wins when given.
    pub layers: Option<&'a [String]>,
    pub value: Option<&'a str>,
    pub tags: Option<&'a std::collections::BTreeSet<String>>,
    pub params: Option<&'a std::collections::BTreeMap<String, String>>,
    /// The codes of the open findings that name it.
    pub findings: Option<&'a std::collections::BTreeSet<String>>,
    pub category: Option<&'a str>,
    /// Schematic facts (ryueda 18.D).
    pub libcomp: Option<&'a str>,
    pub name: Option<&'a str>,
    pub pin_name: Option<&'a str>,
    pub pin_type: Option<&'a str>,
    pub idiom: Option<&'a [String]>,
    pub dnp: Option<bool>,
    pub region: Option<&'a str>,
    /// The part classes its part is in (ryueda 16.E).
    pub part_classes: Option<&'a [String]>,
    /// The rooms it lies in, by ID (ryueda 16.E): a board subject's
    /// regions, which `region` matches exactly.
    pub regions: Option<&'a [String]>,
    /// The rooms it touches, by ID (ryueda 16.E), the ones it lies in too.
    pub regions_touching: Option<&'a [String]>,
    /// Whether it lies wholly inside a pour of its own net (ryueda 16.F);
    /// known only once the check's fills are.
    pub in_pour: Option<bool>,
    /// The via styles a via is, by ID (ryueda 16.F).
    pub via_styles: Option<&'a [String]>,
    pub attrs: Option<&'a Attrs>,
}

/// A subject's attributes, for `where`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attrs(pub std::collections::BTreeMap<String, crate::rulelang::cmp::Attr>);

impl Eq for Attrs {}

impl Subject<'_> {
    /// The side: as given, else an outer layer's.
    fn side_known(&self) -> Option<Side> {
        self.side.or(match self.layer {
            Some("top") => Some(Side::Top),
            Some("bottom") => Some(Side::Bottom),
            _ => None,
        })
    }
}

/// A pattern term against a whole name: a glob, or a `/regex/`
/// (ryueda 18.D).
fn whole(pattern: &str, name: &str) -> bool {
    crate::rulelang::pattern::matches(pattern, name)
}

/// Whether every answer is yes: no as soon as one is no, unknown while
/// one is.
fn all_of(answers: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for a in answers {
        match a {
            Some(false) => return Some(false),
            None => unknown = true,
            Some(true) => {}
        }
    }
    (!unknown).then_some(true)
}

impl Query {
    /// `Some(true)` it applies, `Some(false)` it doesn't, `None` the
    /// subject lacks a fact it asks.
    pub fn eval(&self, s: &Subject) -> Option<bool> {
        match self {
            Query::Net(p) => s.net.map(|n| whole(p, n)),
            Query::Class(c) => s.net.map(|_| s.class == Some(c.as_str())),
            Query::DiffPair(p) => s
                .net
                .map(|n| s.diff_pair.is_some_and(|q| whole(p, n) || whole(p, q))),
            Query::Layer(ls) => match (s.layer, s.layers) {
                (Some(l), _) => Some(ls.iter().any(|x| x == l)),
                (None, Some(all)) => Some(all.iter().any(|l| ls.contains(l))),
                (None, None) => None,
            },
            Query::Finding(p) => s.findings.map(|f| f.iter().any(|c| whole(p, c))),
            Query::Tag(t) => s
                .tags
                .map(|ts| ts.iter().any(|x| x.eq_ignore_ascii_case(t))),
            Query::Value(p) => s.value.map(|v| whole(p, v)),
            Query::Param(p) => {
                let c = p.condition().ok()?;
                c.judge(s.params?.get(&p.name).map(String::as_str))
            }
            Query::Category(c) => s.category.map(|x| x.eq_ignore_ascii_case(c)),
            Query::Within(w) => match (&w.near, s.reference) {
                (Some(n), Some(r)) => Some(n.contains(r)),
                _ => None,
            },
            Query::Side(d) => s.side_known().map(|x| x == *d),
            Query::Kind(k) => s.kind.map(|x| k.takes(x)),
            Query::Footprint(p) => s
                .footprint
                .map(|f| whole(p, f) || f.rsplit('/').next().is_some_and(|id| whole(p, id))),
            Query::Part(p) => s.part.map(|r| whole(p, r)),
            Query::All(v) => all_of(v.iter().map(|q| q.eval(s))),
            Query::Any(v) => all_of(v.iter().map(|q| q.eval(s).map(|b| !b))).map(|b| !b),
            Query::Not(q) => q.eval(s).map(|b| !b),
            Query::Everything(b) => Some(*b),
            Query::Libcomp(p) => s.libcomp.map(|l| whole(p, l)),
            Query::Name(p) => s.name.map(|n| whole(p, n)),
            Query::PinName(p) => s.pin_name.map(|n| whole(p, n)),
            Query::PinType(t) => s.pin_type.map(|x| x.eq_ignore_ascii_case(t)),
            Query::Idiom(i) => s.idiom.map(|v| v.iter().any(|x| x.eq_ignore_ascii_case(i))),
            Query::Dnp(b) => s.dnp.map(|d| d == *b),
            Query::Region(p) => match (s.regions, s.region) {
                (Some(rooms), _) => Some(rooms.iter().any(|r| r == p)),
                (None, Some(r)) => Some(whole(p, r)),
                (None, None) => None,
            },
            Query::Touching(r) => s.regions_touching.map(|v| v.iter().any(|x| x == r)),
            Query::PartClass(c) => s.part_classes.map(|v| v.iter().any(|x| x == c)),
            Query::InPour(b) => s.in_pour.map(|x| x == *b),
            Query::ViaStyle(id) => match (s.via_styles, s.kind) {
                (Some(v), _) => Some(v.iter().any(|x| x == id)),
                // Only a via is of a style.
                (None, Some(k)) if k != Kind::Via => Some(false),
                (None, _) => None,
            },
            Query::Where(w) => {
                let w = crate::rulelang::cmp::Where::parse(w).ok()?;
                let attrs = s.attrs?;
                w.eval(&|n| attrs.0.get(n).cloned())
            }
        }
    }

    /// Whether it surely applies.
    pub fn matches(&self, s: &Subject) -> bool {
        self.eval(s) == Some(true)
    }

    /// [`Query::eval`] of what a probe could be put on (`testpoint_pads`,
    /// ryueda 27.A): a via answers a `layer` term only beside a
    /// `kind: via`, in its own `all` or one around it, as mask commonly
    /// covers a via and it has to be asked for. `asked` is whether what
    /// surrounds this query names vias.
    pub fn eval_probed(&self, s: &Subject, asked: bool) -> Option<bool> {
        match self {
            Query::Layer(_) if s.kind == Some(Kind::Via) && !asked => None,
            Query::All(v) => {
                let asked = asked || self.names_vias();
                all_of(v.iter().map(|q| q.eval_probed(s, asked)))
            }
            Query::Any(v) => {
                all_of(v.iter().map(|q| q.eval_probed(s, asked).map(|b| !b))).map(|b| !b)
            }
            Query::Not(q) => q.eval_probed(s, asked).map(|b| !b),
            _ => self.eval(s),
        }
    }

    /// Whether it asks for vias by `kind: via`, not under a `not`.
    pub fn names_vias(&self) -> bool {
        match self {
            Query::Kind(k) => *k == Kind::Via,
            Query::All(v) | Query::Any(v) => v.iter().any(Query::names_vias),
            _ => false,
        }
    }

    /// Whether every term asks only of a net, so any object of one net
    /// answers alike.
    pub fn of_nets(&self) -> bool {
        let mut nets = true;
        self.walk("", &mut |_, q| {
            nets &= matches!(
                q,
                Query::Net(_)
                    | Query::Class(_)
                    | Query::DiffPair(_)
                    | Query::Everything(_)
                    | Query::All(_)
                    | Query::Any(_)
                    | Query::Not(_)
            );
        });
        nets
    }

    /// Every term with its JSON pointer, `at` the query's own.
    pub fn walk(&self, at: &str, f: &mut dyn FnMut(&str, &Query)) {
        f(at, self);
        let key = match self {
            Query::All(_) => "all",
            Query::Any(_) => "any",
            Query::Not(_) => "not",
            Query::Within(_) => "within/of",
            _ => return,
        };
        match self {
            Query::All(v) | Query::Any(v) => {
                for (i, q) in v.iter().enumerate() {
                    q.walk(&format!("{at}/{key}/{i}"), f);
                }
            }
            Query::Not(q) => q.walk(&format!("{at}/{key}"), f),
            Query::Within(w) => w.of.walk(&format!("{at}/{key}"), f),
            _ => {}
        }
    }

    /// What is wrong with this term alone (not what it names: a class
    /// the design lacks is the caller's to judge).
    pub fn own_fault(&self) -> Option<String> {
        match self {
            Query::Net(p) | Query::DiffPair(p) | Query::Footprint(p) | Query::Part(p)
                if p.trim().is_empty() =>
            {
                Some("a pattern can't be empty".into())
            }
            Query::Layer(ls) if ls.is_empty() => Some("name at least one layer".into()),
            Query::Layer(ls) => ls
                .iter()
                .find(|l| !crate::board::rules::layer_name_ok(l))
                .map(|l| format!("{l} isn't a layer: top, in1 … or bottom")),
            Query::All(v) | Query::Any(v) if v.is_empty() => {
                Some("all and any need at least one query".into())
            }
            Query::Everything(false) => Some("everything is true, or leave it out".into()),
            Query::Finding(p) | Query::Tag(p) | Query::Value(p) if p.trim().is_empty() => {
                Some("a pattern can't be empty".into())
            }
            Query::Param(p) => p.condition().err(),
            Query::Category(c) if ryueda_parts::category::Category::parse(c).is_none() => {
                Some(format!(
                    "{c} isn't a category: {}",
                    ryueda_parts::category::Category::names().join(", ")
                ))
            }
            Query::Within(w) if !(0..=crate::board::near::NEAR_MAX_NM).contains(&w.distance_nm) => {
                Some("within reaches 0 to 50 mm".into())
            }
            Query::Net(p)
            | Query::DiffPair(p)
            | Query::Footprint(p)
            | Query::Part(p)
            | Query::Finding(p)
            | Query::Tag(p)
            | Query::Value(p)
            | Query::Libcomp(p)
            | Query::Name(p)
            | Query::PinName(p)
            | Query::Region(p) => {
                if p.trim().is_empty() {
                    Some("a pattern can't be empty".into())
                } else {
                    crate::rulelang::pattern::fault(p)
                }
            }
            Query::PinType(t) | Query::Idiom(t) if t.trim().is_empty() => Some("name one".into()),
            Query::PartClass(c) if c.trim().is_empty() => Some("name a part class".into()),
            Query::Touching(r) if r.trim().is_empty() => Some("name a room".into()),
            Query::ViaStyle(v) if v.trim().is_empty() => Some("name a via style".into()),
            Query::InPour(false) => {
                Some("in_pour is true; wrap it in not for copper outside".into())
            }
            Query::Where(w) => crate::rulelang::cmp::Where::parse(w).err(),
            _ => None,
        }
    }

    /// [`Query::own_fault`], and a selection term or kind, which a rule's
    /// scope can't use (ryueda 19.C). Rule files call this, never
    /// `own_fault`, on every term.
    pub fn scope_fault(&self) -> Option<String> {
        let term = match self {
            Query::Finding(_) => Some("finding"),
            Query::Tag(_) => Some("tag"),
            Query::Value(_) => Some("value"),
            Query::Param(_) => Some("param"),
            Query::Within(_) => Some("within"),
            Query::Libcomp(_)
            | Query::Name(_)
            | Query::PinName(_)
            | Query::PinType(_)
            | Query::Idiom(_)
            | Query::Dnp(_)
            | Query::Where(_) => {
                return Some(format!(
                    "{} is a schematic term; a board rule's scope can't use it",
                    self.key()
                ));
            }
            Query::Kind(k) if k.selection_only() => {
                return Some(format!(
                    "kind {} is a selection kind; a rule's scope takes track, arc, via, smd_pad, th_pad, pad, pour, plane, graphic, text, silk, hole, courtyard or body",
                    k.as_str()
                ));
            }
            _ => None,
        };
        term.map(|t| format!("{t} is a selection term; a rule's scope can't use it"))
            .or_else(|| self.own_fault())
    }

    /// The term's JSON key.
    pub fn key(&self) -> &'static str {
        match self {
            Query::Net(_) => "net",
            Query::Class(_) => "class",
            Query::DiffPair(_) => "diff_pair",
            Query::Layer(_) => "layer",
            Query::Side(_) => "side",
            Query::Kind(_) => "kind",
            Query::Footprint(_) => "footprint",
            Query::Part(_) => "part",
            Query::All(_) => "all",
            Query::Any(_) => "any",
            Query::Not(_) => "not",
            Query::Everything(_) => "everything",
            Query::Finding(_) => "finding",
            Query::Tag(_) => "tag",
            Query::Value(_) => "value",
            Query::Param(_) => "param",
            Query::Category(_) => "category",
            Query::Within(_) => "within",
            Query::Libcomp(_) => "libcomp",
            Query::Name(_) => "name",
            Query::PinName(_) => "pin_name",
            Query::PinType(_) => "pin_type",
            Query::Idiom(_) => "idiom",
            Query::Dnp(_) => "dnp",
            Query::Region(_) => "region",
            Query::Touching(_) => "touching",
            Query::InPour(_) => "in_pour",
            Query::ViaStyle(_) => "via_style",
            Query::PartClass(_) => "part_class",
            Query::Where(_) => "where",
        }
    }

    /// The first term a schematic rule's `select` can't use (a board
    /// term or kind), or a term's own fault, with its JSON pointer below
    /// the query (ryueda 18.D).
    pub fn schematic_fault(&self) -> Option<(String, String)> {
        let mut out = None;
        self.walk("", &mut |at, q| {
            if out.is_some() {
                return;
            }
            let why = match q {
                Query::Layer(_)
                | Query::Side(_)
                | Query::Footprint(_)
                | Query::DiffPair(_)
                | Query::Within(_)
                | Query::PartClass(_)
                | Query::InPour(_)
                | Query::ViaStyle(_)
                | Query::Finding(_) => Some(format!(
                    "{} is a board term; a schematic rule can't use it",
                    q.key()
                )),
                Query::Kind(k) if !k.schematic() => Some(format!(
                    "kind {} is a board kind; a schematic rule selects component, pin, net, rail, port, label, bus, harness, region or sheet",
                    k.as_str()
                )),
                _ => q.own_fault(),
            };
            if let Some(m) = why {
                out = Some((at.to_owned(), m));
            }
        });
        out
    }

    /// Fills every `within`'s reach, innermost first: `reach(distance,
    /// of)` answers the references within `distance` of what `of`
    /// matches (`of` already resolved).
    pub fn resolve_within(
        &mut self,
        reach: &mut dyn FnMut(
            i64,
            &Query,
        ) -> crate::error::Result<std::collections::BTreeSet<String>>,
    ) -> crate::error::Result<()> {
        match self {
            Query::All(v) | Query::Any(v) => {
                for q in v {
                    q.resolve_within(reach)?;
                }
            }
            Query::Not(q) => q.resolve_within(reach)?,
            Query::Within(w) => {
                w.of.resolve_within(reach)?;
                w.near = Some(std::sync::Arc::new(reach(w.distance_nm, &w.of)?));
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether it (or a term in it) is a `within`.
    pub fn has_within(&self) -> bool {
        let mut any = false;
        self.walk("", &mut |_, t| any |= matches!(t, Query::Within(_)));
        any
    }

    /// Every term's own fault as `query_invalid`, the first found.
    pub fn check(&self) -> crate::error::Result<()> {
        let mut first: Option<(String, String)> = None;
        self.walk("", &mut |at, t| {
            if first.is_none()
                && let Some(m) = t.own_fault()
            {
                first = Some((at.to_owned(), m));
            }
        });
        match first {
            None => Ok(()),
            Some((at, m)) => Err(
                crate::error::Error::new(crate::error::Code::QueryInvalid, m)
                    .with("term", if at.is_empty() { "/" } else { at.as_str() }),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn q(v: serde_json::Value) -> Query {
        serde_json::from_value(v).unwrap()
    }

    /// ryueda 16.E: a part class and a board room match a board subject,
    /// and both are rule scopes; so is a part's category.
    #[test]
    fn part_class_and_region_match_board_subjects() {
        let classes = vec!["passives".to_owned()];
        let rooms = vec!["power".to_owned()];
        let s = Subject {
            part_classes: Some(&classes),
            regions: Some(&rooms),
            ..Subject::default()
        };
        assert!(q(json!({"part_class": "passives"})).matches(&s));
        assert!(!q(json!({"part_class": "ics"})).matches(&s));
        assert!(q(json!({"region": "power"})).matches(&s));
        assert!(
            !q(json!({"region": "pow*"})).matches(&s),
            "a board region is a room's ID, not a pattern"
        );
        assert_eq!(q(json!({"region": "power"})).scope_fault(), None);
        assert_eq!(q(json!({"part_class": "passives"})).scope_fault(), None);
        assert_eq!(q(json!({"category": "resistor"})).scope_fault(), None);
        assert!(q(json!({"part_class": ""})).scope_fault().is_some());
        // Absent facts give no verdict, as every term's do.
        assert!(!q(json!({"part_class": "passives"})).matches(&Subject::default()));
        assert!(!q(json!({"region": "power"})).matches(&Subject::default()));
        // The schematic's region stays a title pattern.
        let t = Subject {
            region: Some("Power supply"),
            ..Subject::default()
        };
        assert!(q(json!({"region": "power*"})).matches(&t));
    }

    /// ryueda 16.C: `pour` takes a plane (a whole pour), `plane` only that.
    #[test]
    fn a_pour_query_takes_a_plane() {
        assert!(Kind::Pour.takes(Kind::Plane));
        assert!(Kind::Plane.takes(Kind::Plane));
        assert!(!Kind::Plane.takes(Kind::Pour));
    }
    #[test]
    fn schematic_terms_read_and_judge() {
        let sel = q(json!({"all": [
            {"kind": "component"}, {"libcomp": "stm32/*"}, {"dnp": false},
            {"where": "pins >= 8"}, {"idiom": "decoupling"}]}));
        assert!(sel.schematic_fault().is_none());
        let attrs = Attrs(
            [("pins".to_owned(), crate::rulelang::cmp::Attr::Count(20))]
                .into_iter()
                .collect(),
        );
        let idioms = vec!["decoupling".to_owned()];
        let s = Subject {
            kind: Some(Kind::Component),
            libcomp: Some("stm32/stm32g0"),
            dnp: Some(false),
            attrs: Some(&attrs),
            idiom: Some(&idioms),
            ..Default::default()
        };
        assert_eq!(sel.eval(&s), Some(true));
        // A fact the subject lacks is unknown.
        assert_eq!(q(json!({"pin_name": "VDD*"})).eval(&s), None);
        let text = crate::querytext::to_text(&sel);
        assert_eq!(crate::querytext::parse(&text).unwrap(), sel, "{text}");
    }

    #[test]
    fn a_board_term_is_refused_in_a_schematic_rule_and_back() {
        let sel = q(json!({"all": [{"kind": "pin"}, {"layer": ["top"]}]}));
        assert_eq!(sel.schematic_fault().unwrap().0, "/all/1");
        let via = q(json!({"kind": "via"}));
        assert!(via.schematic_fault().unwrap().1.contains("board kind"));
        let board = q(json!({"pin_name": "VDD*"}));
        assert!(board.scope_fault().unwrap().contains("schematic"));
        let bad = q(json!({"name": "/(/"}));
        assert_eq!(bad.schematic_fault().unwrap().0, "");
        assert!(q(json!({"where": "pins >> 2"})).own_fault().is_some());
    }

    #[test]
    fn queries_read_as_one_key_objects_and_write_back() {
        for v in [
            json!({"net": "GND"}),
            json!({"class": "power"}),
            json!({"layer": ["top", "in1"]}),
            json!({"kind": "smd_pad"}),
            json!({"all": [{"part": "U*"}, {"not": {"kind": "via"}}]}),
            json!({"any": [{"footprint": "*0603*"}, {"side": "bottom"}]}),
            json!({"everything": true}),
        ] {
            assert_eq!(serde_json::to_value(q(v.clone())).unwrap(), v);
        }
        assert!(serde_json::from_value::<Query>(json!({"net": "a", "class": "b"})).is_err());
        // A selection term reads, and a rule's scope refuses it.
        let f = q(json!({"finding": "x"}));
        assert!(f.scope_fault().unwrap().contains("selection"), "{f:?}");
    }

    #[test]
    fn matching_is_three_valued() {
        let s = Subject {
            net: Some("GND"),
            class: Some("power"),
            ..Subject::default()
        };
        assert_eq!(q(json!({"net": "gnd"})).eval(&s), Some(true), "case aside");
        assert_eq!(q(json!({"class": "signal"})).eval(&s), Some(false));
        // The lookup doesn't say what the item is: unknown, never a match.
        assert_eq!(q(json!({"kind": "via"})).eval(&s), None);
        assert_eq!(q(json!({"not": {"kind": "via"}})).eval(&s), None);
        assert!(!q(json!({"not": {"kind": "via"}})).matches(&s));
        assert_eq!(
            q(json!({"all": [{"net": "GND"}, {"kind": "via"}]})).eval(&s),
            None
        );
        assert_eq!(
            q(json!({"all": [{"net": "VCC"}, {"kind": "via"}]})).eval(&s),
            Some(false)
        );
        assert_eq!(
            q(json!({"any": [{"net": "GND"}, {"kind": "via"}]})).eval(&s),
            Some(true)
        );
        let pad = Subject {
            kind: Some(Kind::SmdPad),
            layer: Some("top"),
            part: Some("U1"),
            footprint: Some("lib/jlc/footprint/tssop-20"),
            ..s
        };
        assert!(
            q(json!({"kind": "pad"})).matches(&pad),
            "pad is either kind"
        );
        assert!(q(json!({"layer": ["top"]})).matches(&pad));
        assert!(q(json!({"part": "U#"})).matches(&pad));
        assert!(
            q(json!({"footprint": "tssop-*"})).matches(&pad),
            "by its ID"
        );
        assert!(
            q(json!({"footprint": "lib/jlc/*"})).matches(&pad),
            "or whole"
        );
        assert!(q(json!({"side": "top"})).matches(&pad), "from the layer");
        assert!(q(json!({"everything": true})).matches(&Subject::default()));
    }

    #[test]
    fn a_diff_pair_matches_either_half_by_name() {
        let s = Subject {
            net: Some("USB_DP"),
            diff_pair: Some("USB_DN"),
            ..Subject::default()
        };
        assert!(q(json!({"diff_pair": "USB_D*"})).matches(&s));
        assert!(q(json!({"diff_pair": "USB_DN"})).matches(&s));
        let lone = Subject {
            net: Some("USB_DP"),
            ..Subject::default()
        };
        assert_eq!(q(json!({"diff_pair": "USB_D*"})).eval(&lone), Some(false));
    }

    #[test]
    fn what_a_query_names_is_listed_for_the_files_faults() {
        let x = q(json!({"all": [{"class": "power"}, {"layer": ["top", "in9"]}, {"net": ""}]}));
        let mut classes = Vec::new();
        let mut faults = Vec::new();
        x.walk("/scope", &mut |at, t| match t {
            Query::Class(c) => classes.push((at.to_owned(), c.clone())),
            _ => faults.extend(t.own_fault().map(|m| (at.to_owned(), m))),
        });
        assert_eq!(classes, [("/scope/all/0".to_owned(), "power".to_owned())]);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert_eq!(faults[0].0, "/scope/all/2");
    }

    #[test]
    fn selection_terms_read_and_write_back() {
        for v in [
            json!({"finding": "drc_*"}),
            json!({"tag": "dnp"}),
            json!({"value": "100nF"}),
            json!({"param": {"name": "capacitance", "op": ">=", "value": "100nF"}}),
            json!({"category": "capacitor"}),
            json!({"within": {"distance_nm": 250000, "of": {"kind": "smd_pad"}}}),
            json!({"kind": "part"}),
            json!({"kind": "wire"}),
        ] {
            assert_eq!(serde_json::to_value(q(v.clone())).unwrap(), v);
        }
    }

    #[test]
    fn rule_scopes_refuse_selection_terms_and_kinds() {
        for v in [
            json!({"finding": "x"}),
            json!({"tag": "dnp"}),
            json!({"value": "1k"}),
            json!({"param": {"name": "resistance", "op": "=", "value": "1k"}}),
            json!({"within": {"distance_nm": 1, "of": {"kind": "via"}}}),
            json!({"kind": "part"}),
            json!({"kind": "label"}),
        ] {
            assert!(q(v.clone()).scope_fault().is_some(), "{v}");
        }
        // ryueda 16.E opens a part's category, its part classes and a
        // board's rooms to rule scopes (design 1360).
        for v in [
            json!({"kind": "via"}),
            json!({"net": "GND"}),
            json!({"category": "resistor"}),
            json!({"part_class": "passives"}),
            json!({"region": "power"}),
        ] {
            assert_eq!(q(v.clone()).scope_fault(), None, "{v}");
        }
        // own_fault judges the selection terms' own form.
        assert!(
            q(json!({"param": {"name": "colour", "op": "=", "value": "red"}}))
                .own_fault()
                .is_some()
        );
        assert!(
            q(json!({"param": {"name": "capacitance", "op": ">=", "value": "lots"}}))
                .own_fault()
                .is_some()
        );
        assert!(q(json!({"category": "teapot"})).own_fault().is_some());
        assert!(
            q(json!({"within": {"distance_nm": 60000000, "of": {"kind": "via"}}}))
                .own_fault()
                .is_some()
        );
        assert!(q(json!({"tag": ""})).own_fault().is_some());
    }

    #[test]
    fn selection_facts_match() {
        use std::collections::{BTreeMap, BTreeSet};
        let tags: BTreeSet<String> = ["dnp".to_owned()].into();
        let params: BTreeMap<String, String> =
            [("capacitance".to_owned(), "100nF".to_owned())].into();
        let found: BTreeSet<String> = ["drc_clearance".to_owned()].into();
        let layers = vec!["top".to_owned(), "in1".to_owned(), "bottom".to_owned()];
        let s = Subject {
            reference: Some("b:C1"),
            kind: Some(Kind::Part),
            part: Some("C1"),
            value: Some("100nF"),
            tags: Some(&tags),
            params: Some(&params),
            findings: Some(&found),
            category: Some("capacitor"),
            layers: Some(&layers),
            ..Subject::default()
        };
        assert!(q(json!({"tag": "DNP"})).matches(&s), "tags aside case");
        assert!(q(json!({"value": "100n*"})).matches(&s));
        assert!(
            q(json!({"param": {"name": "capacitance", "op": ">=", "value": "47nF"}})).matches(&s)
        );
        assert!(
            !q(json!({"param": {"name": "capacitance", "op": ">=", "value": "1uF"}})).matches(&s)
        );
        // A part lacking the parameter is unknown, never matched.
        assert_eq!(
            q(json!({"param": {"name": "resistance", "op": "=", "value": "1k"}})).eval(&s),
            None
        );
        assert!(q(json!({"finding": "drc_*"})).matches(&s));
        assert!(q(json!({"category": "capacitor"})).matches(&s));
        // A many-layer item takes a layer term on any of its layers.
        assert!(q(json!({"layer": ["in1"]})).matches(&s));
        assert!(!q(json!({"layer": ["in2"]})).matches(&s));
        // `within` before it is resolved is unknown; after, by reference.
        let mut w = q(json!({"within": {"distance_nm": 1, "of": {"kind": "via"}}}));
        assert_eq!(w.eval(&s), None);
        w.resolve_within(&mut |_, _| Ok(["b:C1".to_owned()].into()))
            .unwrap();
        assert!(w.matches(&s));
        // `wire` takes a net, `pad` either pad kind.
        let net = Subject {
            kind: Some(Kind::Net),
            ..Subject::default()
        };
        assert!(q(json!({"kind": "wire"})).matches(&net));
    }

    #[test]
    fn scopes_read_typed_and_point_inside_their_terms() {
        use crate::input::read;
        for v in [
            json!({"part": "R2"}),
            json!({"class": "ghost"}),
            json!({"all": [{"part": "U*"}, {"not": {"kind": "via"}}]}),
            json!({"any": [{"footprint": "*0603*"}, {"side": "bottom"}]}),
            json!({"layer": ["top", "in1"]}),
            json!({"everything": true}),
            json!({"within": {"distance_nm": 1000000, "of": {"part": "U1"}}}),
            json!({"param": {"name": "resistance", "op": ">=", "value": "10k"}}),
        ] {
            let q: Query = read(v.clone(), "/scope").unwrap();
            assert_eq!(serde_json::to_value(&q).unwrap(), v);
        }
        let e = read::<Query>(json!({"all": [{"net": "GND"}, {"kind": "viaa"}]}), "/scope")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/scope/all/1/kind", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("via")),
            "{e:?}"
        );
        let e = read::<Query>(json!({"nett": "GND"}), "/scope2").unwrap_err();
        assert_eq!(e.details["pointer"], "/scope2", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("net")),
            "{e:?}"
        );
        let e = read::<Query>(
            json!({"within": {"distance_nm": "1 mm", "of": {"part": "U1"}}}),
            "/scope",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/scope/within/distance_nm", "{e:?}");
    }
}
