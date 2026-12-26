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
        }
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
                if matches!(kind, Kind::Pin | Kind::Region | Kind::Sheet) {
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
