//! What kind of part a library component is: a fixed list, written as
//! `category` or inferred from its prefix. Later stages add categories;
//! these never change. 16.E added `jumper`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Resistor,
    Capacitor,
    Inductor,
    FerriteBead,
    Diode,
    /// A TVS or ESD protection diode (ryueda 18.E): what
    /// `sch_connector_unprotected` looks for. Prefix `D`, so set on the
    /// library component.
    Tvs,
    Led,
    Transistor,
    Regulator,
    Ic,
    Crystal,
    Connector,
    /// A test point (ryueda 18.E, prefix `TP`).
    TestPoint,
    Switch,
    Fuse,
    /// A solder, wire or header jumper (ryueda 16.E).
    Jumper,
    Other,
}

pub const ALL: [Category; 17] = [
    Category::Resistor,
    Category::Capacitor,
    Category::Inductor,
    Category::FerriteBead,
    Category::Diode,
    Category::Tvs,
    Category::Led,
    Category::Transistor,
    Category::Regulator,
    Category::Ic,
    Category::Crystal,
    Category::Connector,
    Category::TestPoint,
    Category::Switch,
    Category::Fuse,
    Category::Jumper,
    Category::Other,
];

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Resistor => "resistor",
            Category::Capacitor => "capacitor",
            Category::Inductor => "inductor",
            Category::FerriteBead => "ferrite_bead",
            Category::Diode => "diode",
            Category::Tvs => "tvs",
            Category::Led => "led",
            Category::Transistor => "transistor",
            Category::Regulator => "regulator",
            Category::Ic => "ic",
            Category::Crystal => "crystal",
            Category::Connector => "connector",
            Category::TestPoint => "test_point",
            Category::Switch => "switch",
            Category::Fuse => "fuse",
            Category::Jumper => "jumper",
            Category::Other => "other",
        }
    }

    pub fn parse(name: &str) -> Option<Category> {
        ALL.into_iter().find(|c| c.as_str() == name)
    }

    /// Every category's name, for messages.
    pub fn names() -> Vec<&'static str> {
        ALL.iter().map(|c| c.as_str()).collect()
    }

    /// The category a reference designator's letters imply (design 347):
    /// `R`, `C`, `L`, `FB`, `D`, `Q`, `Y`, `J`, `F`, `SW`, `TP`, `U`, and `JP`
    /// and `SJ` for jumpers (ryueda 16.E); anything else is `other`.
    pub fn from_prefix(prefix: &str) -> Category {
        match prefix.to_ascii_uppercase().as_str() {
            "JP" | "SJ" => Category::Jumper,
            "R" => Category::Resistor,
            "C" => Category::Capacitor,
            "L" => Category::Inductor,
            "FB" => Category::FerriteBead,
            "D" => Category::Diode,
            "Q" => Category::Transistor,
            "Y" => Category::Crystal,
            "J" => Category::Connector,
            "F" => Category::Fuse,
            "SW" => Category::Switch,
            "TP" => Category::TestPoint,
            "U" => Category::Ic,
            _ => Category::Other,
        }
    }

    /// Categories often generic (a header, a test point, a solder jumper):
    /// ERC asks them for a maker part number only when `erc.json` sets
    /// `part_unidentified`. Jumpers are, as `JP` was `other` before
    /// ryueda 16.E.
    pub fn often_generic(self) -> bool {
        matches!(
            self,
            Category::Connector | Category::TestPoint | Category::Other | Category::Jumper
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumpers_are_inferred_from_jp_and_sj() {
        assert_eq!(Category::from_prefix("JP"), Category::Jumper);
        assert_eq!(Category::from_prefix("SJ"), Category::Jumper);
        assert_eq!(
            Category::from_prefix("J"),
            Category::Connector,
            "J stays a connector"
        );
        assert_eq!(Category::parse("jumper"), Some(Category::Jumper));
        assert_eq!(Category::Jumper.as_str(), "jumper");
        assert!(
            Category::Jumper.often_generic(),
            "a solder jumper has no maker part"
        );
    }

    #[test]
    fn categories_by_name_and_from_prefixes() {
        for c in ALL {
            assert_eq!(Category::parse(c.as_str()), Some(c));
            assert_eq!(serde_json::to_value(c).unwrap(), c.as_str());
        }
        assert_eq!(Category::parse("valve"), None);
        for (prefix, c) in [
            ("R", Category::Resistor),
            ("C", Category::Capacitor),
            ("L", Category::Inductor),
            ("FB", Category::FerriteBead),
            ("D", Category::Diode),
            ("Q", Category::Transistor),
            ("Y", Category::Crystal),
            ("J", Category::Connector),
            ("F", Category::Fuse),
            ("SW", Category::Switch),
            ("U", Category::Ic),
            ("u", Category::Ic),
            ("TP", Category::TestPoint),
            ("XX", Category::Other),
        ] {
            assert_eq!(Category::from_prefix(prefix), c, "{prefix}");
        }
        assert!(Category::Connector.often_generic() && Category::Other.often_generic());
        assert!(!Category::Resistor.often_generic());
    }

    #[test]
    fn protection_and_test_points_are_categories() {
        assert_eq!(Category::from_prefix("TP"), Category::TestPoint);
        assert_eq!(serde_json::to_value(Category::Tvs).unwrap(), "tvs");
        assert_eq!(
            serde_json::to_value(Category::TestPoint).unwrap(),
            "test_point"
        );
        assert!(Category::TestPoint.often_generic());
        assert!(!Category::Tvs.often_generic());
        assert_eq!(ALL.len(), 17);
    }
}
