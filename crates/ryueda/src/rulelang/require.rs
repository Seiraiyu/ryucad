//! What a rule requires of each subject it selects (ryueda 18.D): one
//! form a requirement. Electrical forms are 12.F's checklist forms and
//! `connected_to`; naming forms judge names; drawing and placement, text
//! and style forms are judged on the committed layout.

use crate::dreview::checklist::To;
use crate::query::{Kind, Query};
use ryueda_parts::category::Category;
use serde::{Deserialize, Serialize};

/// Where a part goes beside another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    pub fn geom(self) -> ryusch::geom::Side {
        match self {
            Side::Left => ryusch::geom::Side::Left,
            Side::Right => ryusch::geom::Side::Right,
            Side::Above => ryusch::geom::Side::Up,
            Side::Below => ryusch::geom::Side::Down,
        }
    }
}

/// What parts line up by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignOn {
    Pins,
    Body,
}

/// How a net, bus or harness is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Drawn {
    Wire,
    Label,
    Port,
    Grouped,
    Bus,
    Harness,
}

impl Drawn {
    /// The net style it is, where it is one.
    pub fn style(self) -> Option<ryusch::layout::NetStyle> {
        use ryusch::layout::NetStyle;
        Some(match self {
            Drawn::Wire => NetStyle::Wire,
            Drawn::Label => NetStyle::Label,
            Drawn::Port => NetStyle::Port,
            Drawn::Grouped => NetStyle::Grouped,
            Drawn::Bus => NetStyle::Bus,
            Drawn::Harness => return None,
        })
    }
}

/// A naming convention the standards define.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Convention {
    ActiveLow,
}

/// Which way a label reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reads {
    Across,
}

/// Which parts a `near` requirement looks among.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NearOn {
    /// Parts with a pin on the subject's net (a component's: on a net
    /// of any of its pins).
    SameNet,
    /// Parts with a pin on a net of any pin of the subject's part.
    PinNet,
    /// Any part of the category.
    Any,
}

/// How a `near` distance is measured (ryueda 22.F).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NearBy {
    /// The exact closest distance between the two parts' pads, in the
    /// plane, as `board measure` measures.
    Edge,
    /// The decoupling loop through the copper, as PI's
    /// `pi_decoupling_far` measures it: from the subject's pad along its
    /// net to the part's pad on it, and from the part's other pad to the
    /// nearest via on that pad's net.
    Loop,
}

/// How a board rule measures between two things (ryueda 16.I).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DistanceBy {
    /// Between their closest points, as `board measure` does: a part's
    /// courtyard, anything else's copper.
    Edge,
    /// Between their centres.
    Centre,
}

/// The side of the board a thing is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnSide {
    Top,
    Bottom,
    /// The side of the nearest part the query selects.
    SameAs(Query),
}

/// The line two things lie on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// A row: their centres' Y alike.
    X,
    /// A column: their centres' X alike.
    Y,
}

/// A side of the board's outline, or the side a text is read from.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Which way a board's text reads, seen from its own side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum ReadsFrom {
    /// `across`: level, left to right.
    Across(Reads),
    /// From any of these sides; `bottom` and `right` are what DRC's
    /// `designator_orientation` calls `two`.
    Sides(Vec<Edge>),
}

/// What a net's vias are counted over.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Per {
    #[default]
    Net,
    Connection,
}

impl Per {
    fn is_net(&self) -> bool {
        *self == Per::Net
    }
}

/// An angle in degrees: a whole number, or `22.5` as text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Angle {
    Whole(i64),
    Text(String),
}

impl Angle {
    /// In millidegrees, `None` unless it reads and is in 0° to 360°.
    pub fn mdeg(&self) -> Option<i64> {
        let m = match self {
            Angle::Whole(d) => d.checked_mul(1000)?,
            Angle::Text(t) => {
                let t = t.trim();
                let t = t.strip_suffix("deg").or(t.strip_suffix('°')).unwrap_or(t);
                let (whole, part) = t.trim().split_once('.').unwrap_or((t.trim(), "0"));
                let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
                if !digits(whole) || !digits(part) || part.len() > 3 {
                    return None;
                }
                let part = format!("{part:0<3}").parse::<i64>().ok()?;
                whole.parse::<i64>().ok()?.checked_mul(1000)? + part
            }
        };
        (0..360_000).contains(&m).then_some(m)
    }
}

/// How a value is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueFormat {
    /// `4u7`, `100n`, `4k7`: the unit's prefix in place of the point.
    Rkm,
    /// `4.7uF`, `100nF`: SI, with its unit.
    Si,
}

/// One requirement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Require {
    /// A part of `category` from the subject's net to ground, a supply
    /// or anywhere, within the bounds given.
    PartOnNet {
        #[schemars(with = "crate::schema::foreign::Category")]
        category: Category,
        to: To,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// A component's `param` (`value` for its value) within bounds.
    Value {
        param: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// A resistor from the subject's net to the rail named `rail`.
    PulledTo { rail: String },
    /// A component the query selects on the subject's net.
    ConnectedTo(Query),
    /// A pin's I/O data (ryueda 18.E's): refused until that data exists.
    PinAttr(String),
    /// The subject's name matches the pattern.
    Name(String),
    /// The subject's name follows a convention of the standards.
    Naming(Convention),
    /// The part beside the first part `of` selects.
    Position {
        of: Query,
        side: Side,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within_steps: Option<u32>,
    },
    /// The part lined up with the first part `with` selects.
    Aligned { with: Query, on: AlignOn },
    /// The part turned (and mirrored) so.
    Orient {
        rotation: u16,
        #[serde(default)]
        mirror: bool,
    },
    /// The net, bus or harness drawn so.
    DrawnAs(Drawn),
    /// The part in the region whose title matches.
    InRegion(String),
    /// The part on the sheet whose name matches.
    OnSheet(String),
    /// The label read so.
    LabelReads(Reads),
    /// The text drawn within these heights (lengths).
    TextSize {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// The value written so.
    ValueFormat(ValueFormat),
    /// A part of `category` (its value within the bounds) within
    /// `within_mm` of the subject on the board (ryueda 22.F): judged in
    /// review, with a board.
    Near {
        #[schemars(with = "crate::schema::foreign::Category")]
        category: Category,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        on: NearOn,
        within_mm: String,
        by: NearBy,
    },
    /// Of a board from here on (ryueda 16.I). The nearest thing `of`
    /// selects (parts, unless it names another kind) at least `min` and at
    /// most `max` away.
    Distance {
        of: Query,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        by: DistanceBy,
    },
    /// The part turned to one of these angles, in degrees.
    Rotation(Vec<Angle>),
    /// The part, or the text, on that side of the board.
    OnSide(OnSide),
    /// Its centre within `within` of the line through the nearest thing
    /// `with` selects.
    LinedUp {
        with: Query,
        axis: Axis,
        within: String,
    },
    /// The board's outline at least `min` and at most `max` away; with
    /// `edge`, that side of it.
    BoardEdge {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<Edge>,
    },
    /// Copper on these layers only (`top`, `in1`, `bottom`).
    OnLayers(Vec<String>),
    /// The net with at most this many vias; `per: connection`, a signal
    /// net at most this many a connection, as `pcb_vias_per_net` counts.
    Vias {
        max: u32,
        #[serde(default, skip_serializing_if = "Per::is_net")]
        per: Per,
    },
    /// The net's connections at most `max` per mille of the direct
    /// distance, as `pcb_detour` measures them.
    LengthRatio { max: u32 },
    /// The net with at most this many corners, as `pcb_bends` counts them.
    Corners { max: u32 },
    /// The text read so.
    Reads(ReadsFrom),
    /// The text's height within these lengths.
    TextHeight {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
}

/// The kinds a board rule selects (and `net`, with a board requirement).
pub const BOARD: &[Kind] = &[
    Kind::Part,
    Kind::Track,
    Kind::Via,
    Kind::Pad,
    Kind::SmdPad,
    Kind::ThPad,
    Kind::Pour,
    Kind::Plane,
    Kind::Silk,
    Kind::Text,
];
/// Those with a place and a shape of their own.
const SHAPED: &[Kind] = &[
    Kind::Part,
    Kind::Track,
    Kind::Via,
    Kind::Pad,
    Kind::SmdPad,
    Kind::ThPad,
    Kind::Pour,
    Kind::Plane,
];
/// Those that are a part's, so a library's rule can say which are its own.
pub const OF_PARTS: &[Kind] = &[Kind::Part, Kind::Pad, Kind::SmdPad, Kind::ThPad, Kind::Silk];
const TEXTS: &[Kind] = &[Kind::Silk, Kind::Text];
const PLACED: &[Kind] = &[Kind::Part, Kind::Via];
const SIDED: &[Kind] = &[Kind::Part, Kind::Silk, Kind::Text];
const LAYERED: &[Kind] = &[Kind::Track, Kind::Via, Kind::Pour, Kind::Plane, Kind::Net];

/// The requirements judged on a board, and the kinds each takes.
pub const BOARD_FORMS: &[(&str, &[Kind])] = &[
    ("distance", SHAPED),
    ("rotation", &[Kind::Part]),
    ("on_side", SIDED),
    ("lined_up", PLACED),
    ("board_edge", SHAPED),
    ("on_layers", LAYERED),
    ("vias", &[Kind::Net]),
    ("length_ratio", &[Kind::Net]),
    ("corners", &[Kind::Net]),
    ("reads", TEXTS),
    ("text_height", TEXTS),
];

/// What a board rule may require of things of `kind`.
pub fn judging(kind: Kind) -> Vec<&'static str> {
    (BOARD_FORMS.iter())
        .filter(|(_, v)| v.contains(&kind))
        .map(|(k, _)| *k)
        .collect()
}

/// The query terms a board thing of `kind` answers: the same as a scope's
/// for it, so a rule's `select` and a scope mean one thing.
pub fn board_terms(kind: Kind) -> &'static [&'static str] {
    use crate::board::lint::Subject;
    match kind {
        // A part's designator answers for its part.
        Kind::Part | Kind::Silk => Subject::Part.terms(),
        Kind::Net => Subject::Net.terms(),
        Kind::Track => Subject::Track.terms(),
        Kind::Via => Subject::Via.terms(),
        Kind::Pad | Kind::SmdPad | Kind::ThPad => Subject::Pad.terms(),
        Kind::Pour | Kind::Plane => Subject::Pour.terms(),
        Kind::Text => &["layer", "side", "region", "touching"],
        _ => &[],
    }
}

/// What of a board rule's query a thing of `kind` can't answer, at its
/// pointer below the query.
pub fn board_fault(q: &Query, kind: Kind) -> Option<(String, String)> {
    let mut out = None;
    q.walk("", &mut |at, t| {
        if out.is_some() {
            return;
        }
        let why = match t {
            Query::All(_) | Query::Any(_) | Query::Not(_) | Query::Everything(_) => None,
            Query::Kind(_) => None,
            t => t.own_fault().or_else(|| {
                let terms = board_terms(kind);
                (!terms.contains(&t.key())).then(|| {
                    format!(
                        "a board's {} doesn't answer {}; it answers {}",
                        kind.as_str(),
                        t.key(),
                        terms.join(", ")
                    )
                })
            }),
        };
        if let Some(m) = why {
            out = Some((at.to_owned(), m));
        }
    });
    out
}

/// What another thing a requirement names is: its query's kind, a part
/// where it names none.
pub fn other_kind(q: &Query) -> Kind {
    super::rule::kind_of(q).unwrap_or(Kind::Part)
}

/// A pair of bounds' faults: each a length, at least one there, the least
/// not past the most.
fn bounds_fault(
    at: &str,
    min: &Option<String>,
    max: &Option<String>,
    out: &mut Vec<(String, String)>,
) {
    let read = |t: &Option<String>| t.as_deref().and_then(bound_nm);
    if min.is_none() && max.is_none() {
        out.push((at.to_owned(), "give min, max or both".into()));
    }
    for (k, b) in [("min", min), ("max", max)] {
        if b.is_some() && read(b).is_none() {
            out.push((
                format!("{at}/{k}"),
                "a bound is a length, 0 or more (2.5mm, 100mil)".into(),
            ));
        }
    }
    if let (Some(a), Some(b)) = (read(min), read(max))
        && a > b
    {
        out.push((format!("{at}/min"), "min is more than max".into()));
    }
}

/// A board requirement's bound in nanometres.
pub fn bound_nm(text: &str) -> Option<i64> {
    crate::coord::nm(&serde_json::Value::from(text), crate::units::Unit::Mm)
        .ok()
        .filter(|n| *n >= 0)
}

const ELECTRICAL: &[Kind] = &[Kind::Pin, Kind::Net, Kind::Rail];

fn takes(kinds: &[Kind], kind: Kind, form: &str) -> Option<String> {
    (!kinds.contains(&kind)).then(|| {
        format!(
            "{form} judges {}, not {}",
            kinds
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            kind.as_str()
        )
    })
}

fn length(text: &str) -> bool {
    crate::coord::nm(&serde_json::Value::from(text), crate::units::Unit::Mm).is_ok()
}

/// A `near` distance in nanometres: a length (a bare number is in
/// millimetres), `None` unless it reads and is positive.
pub fn near_nm(text: &str) -> Option<i64> {
    crate::coord::nm(&serde_json::Value::from(text), crate::units::Unit::Mm)
        .ok()
        .filter(|n| *n > 0)
}

impl Require {
    /// Its JSON key.
    pub fn key(&self) -> &'static str {
        match self {
            Require::PartOnNet { .. } => "part_on_net",
            Require::Value { .. } => "value",
            Require::PulledTo { .. } => "pulled_to",
            Require::ConnectedTo(_) => "connected_to",
            Require::PinAttr(_) => "pin_attr",
            Require::Name(_) => "name",
            Require::Naming(_) => "naming",
            Require::Position { .. } => "position",
            Require::Aligned { .. } => "aligned",
            Require::Orient { .. } => "orient",
            Require::DrawnAs(_) => "drawn_as",
            Require::InRegion(_) => "in_region",
            Require::OnSheet(_) => "on_sheet",
            Require::LabelReads(_) => "label_reads",
            Require::TextSize { .. } => "text_size",
            Require::ValueFormat(_) => "value_format",
            Require::Near { .. } => "near",
            Require::Distance { .. } => "distance",
            Require::Rotation(_) => "rotation",
            Require::OnSide(_) => "on_side",
            Require::LinedUp { .. } => "lined_up",
            Require::BoardEdge { .. } => "board_edge",
            Require::OnLayers(_) => "on_layers",
            Require::Vias { .. } => "vias",
            Require::LengthRatio { .. } => "length_ratio",
            Require::Corners { .. } => "corners",
            Require::Reads(_) => "reads",
            Require::TextHeight { .. } => "text_height",
        }
    }

    /// Whether it is judged on a board (ryueda 16.I): the kinds it takes.
    pub fn board(&self) -> Option<&'static [Kind]> {
        let key = self.key();
        BOARD_FORMS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    /// The queries it asks of other things.
    pub fn queries(&self) -> Option<&Query> {
        match self {
            Require::Distance { of: q, .. }
            | Require::OnSide(OnSide::SameAs(q))
            | Require::LinedUp { with: q, .. } => Some(q),
            _ => None,
        }
    }

    /// A board requirement's own faults for subjects of `kind`.
    fn board_faults(&self, kinds: &[Kind], kind: Kind) -> Vec<(String, String)> {
        let at = format!("/{}", self.key());
        let mut out = Vec::new();
        if let Some(m) = takes(kinds, kind, self.key()) {
            out.push((at.clone(), m));
        }
        let mut other = |key: &str, q: &Query, of: &[Kind]| {
            let k = other_kind(q);
            if !of.contains(&k) {
                out.push((
                    format!("{at}/{key}"),
                    format!(
                        "{key} selects {}, not {}",
                        of.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "),
                        k.as_str()
                    ),
                ));
            } else if let Some((p, m)) = board_fault(q, k) {
                out.push((format!("{at}/{key}{p}"), m));
            }
        };
        match self {
            Require::Distance { of, min, max, .. } => {
                other("of", of, SHAPED);
                bounds_fault(&at, min, max, &mut out);
            }
            Require::Rotation(all) => {
                if all.is_empty() {
                    out.push((at.clone(), "list the angles allowed".into()));
                }
                for (i, a) in all.iter().enumerate() {
                    if a.mdeg().is_none() {
                        out.push((
                            format!("{at}/{i}"),
                            "an angle is in degrees, from 0 to under 360 (90, \"22.5\")".into(),
                        ));
                    }
                }
            }
            Require::OnSide(OnSide::SameAs(q)) => other("same_as", q, &[Kind::Part]),
            Require::OnSide(_) => {}
            Require::LinedUp { with, within, .. } => {
                other("with", with, PLACED);
                if bound_nm(within).is_none() {
                    out.push((
                        format!("{at}/within"),
                        "within is a length, 0 or more (0.1mm)".into(),
                    ));
                }
            }
            Require::BoardEdge { min, max, .. } | Require::TextHeight { min, max } => {
                bounds_fault(&at, min, max, &mut out);
            }
            Require::OnLayers(l) => {
                if l.is_empty() || l.iter().any(|l| l.trim().is_empty()) {
                    out.push((at.clone(), "name the layers allowed (top, in1)".into()));
                }
            }
            Require::LengthRatio { max } => {
                if *max < 1000 {
                    out.push((
                        format!("{at}/max"),
                        "max is per mille of the direct distance: 1000 or more".into(),
                    ));
                }
            }
            Require::Reads(ReadsFrom::Sides(s)) if s.is_empty() => {
                out.push((at.clone(), "name the sides it may be read from".into()));
            }
            _ => {}
        }
        out
    }

    /// Whether it is judged on the layout's placement and drawing, and
    /// so may steer the engine (Task 21).
    pub fn steers(&self) -> bool {
        matches!(
            self,
            Require::Position { .. }
                | Require::Aligned { .. }
                | Require::Orient { .. }
                | Require::DrawnAs(_)
                | Require::InRegion(_)
                | Require::OnSheet(_)
        )
    }

    /// What is wrong with it for subjects of `kind`: a JSON pointer below
    /// `/require` and why.
    pub fn faults(&self, kind: Kind) -> Vec<(String, String)> {
        if let Some(kinds) = self.board() {
            return self.board_faults(kinds, kind);
        }
        let at = format!("/{}", self.key());
        let mut out = Vec::new();
        let mut push = |p: String, m: Option<String>| {
            if let Some(m) = m {
                out.push((p, m));
            }
        };
        let selects = |q: &Query, what: &str| -> Option<String> {
            if let Some((p, m)) = q.schematic_fault() {
                return Some(format!("{what}{p}: {m}"));
            }
            (super::rule::kind_of(q) != Some(Kind::Component) && super::rule::kind_of(q).is_some())
                .then(|| format!("{what} selects components"))
        };
        match self {
            Require::PartOnNet { min, max, .. } => {
                push(at.clone(), takes(ELECTRICAL, kind, "part_on_net"));
                for (k, b) in [("min", min), ("max", max)] {
                    if b.as_deref().is_some_and(|t| t.trim().is_empty()) {
                        push(format!("{at}/{k}"), Some("a bound can't be empty".into()));
                    }
                }
            }
            Require::Value { param, .. } => {
                push(
                    at.clone(),
                    takes(&[Kind::Component, Kind::Pin], kind, "value"),
                );
                if param.trim().is_empty() {
                    push(
                        format!("{at}/param"),
                        Some("name a parameter, or value".into()),
                    );
                }
            }
            Require::PulledTo { rail } => {
                push(at.clone(), takes(ELECTRICAL, kind, "pulled_to"));
                if rail.trim().is_empty() {
                    push(format!("{at}/rail"), Some("name the rail".into()));
                }
            }
            Require::ConnectedTo(q) => {
                push(at.clone(), takes(ELECTRICAL, kind, "connected_to"));
                if let Some((p, m)) = q.schematic_fault() {
                    push(format!("{at}{p}"), Some(m));
                }
            }
            Require::PinAttr(_) => push(
                at.clone(),
                Some("pin_attr needs pin I/O data (ryueda 18.E)".into()),
            ),
            Require::Name(p) => {
                if matches!(kind, Kind::Pin | Kind::Region | Kind::Sheet) || !kind.schematic() {
                    push(
                        at.clone(),
                        Some(format!("name doesn't judge {}", kind.as_str())),
                    );
                }
                push(at.clone(), super::pattern::fault(p));
            }
            Require::Naming(_) => push(
                at.clone(),
                takes(
                    &[Kind::Net, Kind::Rail, Kind::Port, Kind::Label],
                    kind,
                    "naming",
                ),
            ),
            Require::Position { of, .. } => {
                push(at.clone(), takes(&[Kind::Component], kind, "position"));
                push(format!("{at}/of"), selects(of, "of"));
            }
            Require::Aligned { with, .. } => {
                push(at.clone(), takes(&[Kind::Component], kind, "aligned"));
                push(format!("{at}/with"), selects(with, "with"));
            }
            Require::Orient { rotation, .. } => {
                push(at.clone(), takes(&[Kind::Component], kind, "orient"));
                if rotation % 90 != 0 || *rotation >= 360 {
                    push(
                        format!("{at}/rotation"),
                        Some("rotation is 0, 90, 180 or 270".into()),
                    );
                }
            }
            Require::DrawnAs(_) => push(
                at.clone(),
                takes(
                    &[Kind::Net, Kind::Rail, Kind::Bus, Kind::Harness],
                    kind,
                    "drawn_as",
                ),
            ),
            Require::InRegion(p) | Require::OnSheet(p) => {
                push(at.clone(), takes(&[Kind::Component], kind, self.key()));
                push(at.clone(), super::pattern::fault(p));
            }
            Require::LabelReads(_) => push(
                at.clone(),
                takes(&[Kind::Label, Kind::Net], kind, "label_reads"),
            ),
            Require::TextSize { min, max } => {
                push(
                    at.clone(),
                    takes(
                        &[Kind::Component, Kind::Label, Kind::Port],
                        kind,
                        "text_size",
                    ),
                );
                for (k, b) in [("min", min), ("max", max)] {
                    if b.as_deref().is_some_and(|t| !length(t)) {
                        push(
                            format!("{at}/{k}"),
                            Some("a bound is a length (2.5mm, 100mil)".into()),
                        );
                    }
                }
            }
            Require::ValueFormat(_) => {
                push(at.clone(), takes(&[Kind::Component], kind, "value_format"))
            }
            Require::Near {
                min,
                max,
                within_mm,
                ..
            } => {
                push(
                    at.clone(),
                    takes(&[Kind::Pin, Kind::Component], kind, "near"),
                );
                for (k, b) in [("min", min), ("max", max)] {
                    if b.as_deref().is_some_and(|t| t.trim().is_empty()) {
                        push(format!("{at}/{k}"), Some("a bound can't be empty".into()));
                    }
                }
                if near_nm(within_mm).is_none() {
                    push(
                        format!("{at}/within_mm"),
                        Some("within_mm is a positive length (3, 3mm, 120mil)".into()),
                    );
                }
            }
            // A board's, judged above.
            _ => {}
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_form_takes_its_kinds() {
        let r = |v| serde_json::from_value::<Require>(v).unwrap();
        assert!(r(json!({"name": "*_N"})).faults(Kind::Net).is_empty());
        assert!(
            r(json!({"naming": "active_low"}))
                .faults(Kind::Port)
                .is_empty()
        );
        assert!(
            r(json!({"position": {"of": {"idiom": "decoupling"}, "side": "left"}}))
                .faults(Kind::Component)
                .is_empty()
        );
        assert!(
            !r(json!({"position": {"of": {"kind": "net"}, "side": "left"}}))
                .faults(Kind::Net)
                .is_empty()
        );
        assert!(r(json!({"drawn_as": "label"})).faults(Kind::Net).is_empty());
        assert!(
            r(json!({"value_format": "rkm"}))
                .faults(Kind::Component)
                .is_empty()
        );
        assert!(
            r(json!({"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}))
                .faults(Kind::Pin)
                .is_empty()
        );
        let pin = r(json!({"pin_attr": "tolerant >= 5 V"})).faults(Kind::Pin);
        assert!(pin[0].1.contains("18.E"), "{pin:?}");
        let size = r(json!({"text_size": {"min": "tall"}})).faults(Kind::Component);
        assert_eq!(size[0].0, "/text_size/min");
        let o = r(json!({"orient": {"rotation": 45}})).faults(Kind::Component);
        assert_eq!(o[0].0, "/orient/rotation");
        assert!(r(json!({"orient": {"rotation": 90}})).steers());
        assert!(!r(json!({"name": "*"})).steers());
    }

    #[test]
    fn near_takes_pins_and_components_only() {
        let near = |within: &str| {
            serde_json::from_value::<Require>(json!({"near": {"category": "capacitor",
                "min": "100nF", "on": "same_net", "within_mm": within, "by": "loop"}}))
            .unwrap()
        };
        let r = near("3");
        assert!(r.faults(Kind::Pin).is_empty());
        assert!(r.faults(Kind::Component).is_empty());
        assert_eq!(r.faults(Kind::Net)[0].0, "/near");
        assert!(!r.steers());
        assert!(near("120mil").faults(Kind::Pin).is_empty());
        for bad in ["0", "-2mm", "far"] {
            let f = near(bad).faults(Kind::Pin);
            assert_eq!(f[0].0, "/near/within_mm", "{bad}: {f:?}");
        }
    }
}
