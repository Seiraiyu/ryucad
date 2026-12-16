//! The query language (design 1360, ryueda 16.A): what a scoped rule, and
//! stage 19's selection, says it applies to. Typed JSON, one key an
//! object; `all`, `any` and `not` combine. A query is matched against a
//! [`Subject`], the facts known about one item; a fact the subject
//! doesn't carry makes its term unknown, and only a known match applies.
//! Shared with ryueda 19 (#1584), which adds a text form that reads to
//! exactly this JSON and selection-only terms rule scopes refuse.

use serde::{Deserialize, Serialize};

/// What an item is. `pad` in a query takes either pad kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
}

impl Kind {
    /// Whether a query naming `self` takes an item of kind `item`.
    pub fn takes(self, item: Kind) -> bool {
        self == item || (self == Kind::Pad && matches!(item, Kind::SmdPad | Kind::ThPad))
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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Bottom,
}

/// One query: exactly one key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
}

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
}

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

fn whole(pattern: &str, name: &str) -> bool {
    crate::standards::matches_whole(pattern, name)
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
            Query::Layer(ls) => s.layer.map(|l| ls.iter().any(|x| x == l)),
            Query::Side(d) => s.side_known().map(|x| x == *d),
            Query::Kind(k) => s.kind.map(|x| k.takes(x)),
            Query::Footprint(p) => s
                .footprint
                .map(|f| whole(p, f) || f.rsplit('/').next().is_some_and(|id| whole(p, id))),
            Query::Part(p) => s.part.map(|r| whole(p, r)),
            Query::All(v) => {
                let mut unknown = false;
                for q in v {
                    match q.eval(s) {
                        Some(false) => return Some(false),
                        None => unknown = true,
                        Some(true) => {}
                    }
                }
                (!unknown).then_some(true)
            }
            Query::Any(v) => {
                let mut unknown = false;
                for q in v {
                    match q.eval(s) {
                        Some(true) => return Some(true),
                        None => unknown = true,
                        Some(false) => {}
                    }
                }
                (!unknown).then_some(false)
            }
            Query::Not(q) => q.eval(s).map(|b| !b),
            Query::Everything(b) => Some(*b),
        }
    }

    /// Whether it surely applies.
    pub fn matches(&self, s: &Subject) -> bool {
        self.eval(s) == Some(true)
    }

    /// Every term with its JSON pointer, `at` the query's own.
    pub fn walk(&self, at: &str, f: &mut dyn FnMut(&str, &Query)) {
        f(at, self);
        let key = match self {
            Query::All(_) => "all",
            Query::Any(_) => "any",
            Query::Not(_) => "not",
            _ => return,
        };
        match self {
            Query::All(v) | Query::Any(v) => {
                for (i, q) in v.iter().enumerate() {
                    q.walk(&format!("{at}/{key}/{i}"), f);
                }
            }
            Query::Not(q) => q.walk(&format!("{at}/{key}"), f),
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
            _ => None,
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
        assert!(serde_json::from_value::<Query>(json!({"finding": "x"})).is_err());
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
}
