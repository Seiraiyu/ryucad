//! What 16.F's query terms ask of an item (ryueda 16.F): whether its
//! copper lies wholly inside a pour of its own net (`in_pour`), and which
//! via styles a via is (`via_style`). Built by each check from its shapes,
//! and only for the terms some scope asks.

use super::room::Area;
use super::rules::{ItemFacts, Rules, RulesFile, ViaStyle};
use super::shapes::BoardShapes;
use crate::query::Query;
use ryu_board::shape::Shape;
use ryu_copper::measure::{Body, BodyOptions};
use std::collections::BTreeMap;

/// Whether some scope of the file asks `in_pour`, and `via_style`.
pub fn asks(r: &RulesFile) -> (bool, bool) {
    let (mut pour, mut style) = (false, false);
    for s in r.scoped.values() {
        for q in std::iter::once(&s.scope).chain(s.scope2.as_ref()) {
            q.walk("", &mut |_, t| match t {
                Query::InPour(_) => pour = true,
                Query::ViaStyle(_) => style = true,
                _ => {}
            });
        }
    }
    (pour, style)
}

/// Every via style the file defines, by ID: the defaults', each class's
/// and each scoped rule's (an ID names one style wherever it is written:
/// the file's faults say so).
pub fn styles(r: &RulesFile) -> BTreeMap<&str, &ViaStyle> {
    let mut out = BTreeMap::new();
    let sets = std::iter::once(&r.defaults)
        .chain(r.classes.values())
        .chain(r.scoped.values().map(|s| &s.set));
    for set in sets {
        for v in set.via_styles.iter().flatten() {
            out.entry(v.id.as_str()).or_insert(v);
        }
    }
    out
}

/// The facts the rules' scopes ask of the board's items.
pub fn of(rules: &Rules, s: &BoardShapes, board: &str) -> ItemFacts {
    let (asks_in_pour, asks_via_style) = asks(&rules.file);
    let mut out = ItemFacts {
        asks_in_pour,
        asks_via_style,
        ..ItemFacts::default()
    };
    let n = s.n();
    if asks_via_style {
        let styles = styles(&rules.file);
        for v in &s.vias {
            let ids: Vec<String> = styles
                .values()
                .filter(|st| st.holds(v.drill_nm, v.diameter_nm, v.from, v.to, n))
                .map(|st| st.id.clone())
                .collect();
            if !ids.is_empty() {
                out.via_styles.insert(format!("{board}:via/{}", v.id), ids);
            }
        }
    }
    if asks_in_pour && !s.pours.is_empty() {
        let opts = BodyOptions::default();
        // Each layer's pour regions, by net.
        let mut areas: BTreeMap<(usize, &str), Vec<Area>> = BTreeMap::new();
        for p in &s.pours {
            let a = areas.entry((p.layer, p.net.as_str())).or_default();
            a.extend(p.regions.iter().map(|r| Area::of(r, &opts)));
        }
        let inside = |l: usize, net: &str, shape: &Shape| -> bool {
            let Some(a) = areas.get(&(l, net)) else {
                return false;
            };
            let body = Body::of_shape(shape, &opts);
            a.iter().any(|x| x.near(shape) && x.holds(&body))
        };
        for t in &s.tracks {
            if let Some(l) = t.layer.index(n)
                && inside(l, &t.net, &t.shape)
            {
                out.in_pour.insert(format!("{board}:track/{}", t.id));
            }
        }
        for v in &s.vias {
            if (v.from..=v.to).any(|l| v.copper_on(l, n).is_some_and(|c| inside(l, &v.net, c))) {
                out.in_pour.insert(format!("{board}:via/{}", v.id));
            }
        }
        for p in &s.pads {
            let Some(net) = p.net.as_deref() else {
                continue;
            };
            if (0..n).any(|l| p.copper_on(l, n).is_some_and(|c| inside(l, net, c))) {
                out.in_pour.insert(p.reference.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{Kind, Subject};
    use serde_json::json;

    fn style(id: &str, drill: i64, dia: i64) -> ViaStyle {
        serde_json::from_value(json!({"id": id, "drill_nm": drill, "diameter_nm": dia})).unwrap()
    }

    #[test]
    fn via_style_matches_by_drill_diameter_and_span() {
        let st = style("std", 300_000, 600_000);
        assert!(st.holds(300_000, 600_000, 0, 3, 4));
        assert!(!st.holds(300_001, 600_000, 0, 3, 4));
        assert!(!st.holds(300_000, 599_999, 0, 3, 4));
        // A through style isn't a blind via.
        assert!(!st.holds(300_000, 600_000, 0, 1, 4));
        let blind: ViaStyle = serde_json::from_value(
            json!({"id": "b", "drill_nm": 100_000, "diameter_nm": 250_000, "from": "top", "to": "in1"}),
        )
        .unwrap();
        assert!(blind.holds(100_000, 250_000, 0, 1, 4));
        assert!(!blind.holds(100_000, 250_000, 0, 3, 4));
        // The query: a via of a style, a via of none, and a track.
        let q: Query = serde_json::from_value(json!({"via_style": "std"})).unwrap();
        let ids = vec!["std".to_owned()];
        let via = |v: &'static [String]| Subject {
            kind: Some(Kind::Via),
            via_styles: Some(v),
            ..Subject::default()
        };
        let ids: &'static [String] = Box::leak(ids.into_boxed_slice());
        assert!(q.matches(&via(ids)));
        assert!(!q.matches(&via(&[])));
        let track = Subject {
            kind: Some(Kind::Track),
            ..Subject::default()
        };
        assert_eq!(q.eval(&track), Some(false));
    }

    #[test]
    fn styles_are_gathered_from_every_set() {
        let r: RulesFile = serde_json::from_value(json!({
            "defaults": {"via_styles": [{"id": "std", "drill_nm": 300000, "diameter_nm": 600000}]},
            "scoped": {"hv": {"priority": 1, "scope": {"net": "HV*"},
                "set": {"via_styles": [{"id": "big", "drill_nm": 400000, "diameter_nm": 800000}]}}},
        }))
        .unwrap();
        let s = styles(&r);
        assert_eq!(s.keys().copied().collect::<Vec<_>>(), ["big", "std"]);
        assert_eq!(asks(&r), (false, false));
    }

    /// ryueda 16.F: `in_pour` holds copper wholly inside a pour of its own
    /// net on its layer; not copper at the pour's edge, nor inside
    /// another net's pour.
    #[test]
    fn in_pour_matches_copper_wholly_inside_its_own_pour() {
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Pour, PourInfo};
        use crate::board::testing::{MM, UM, board};
        let mut s = board(30 * MM, 20 * MM);
        s.track(
            "in",
            "gnd",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 4 * MM), (8 * MM, 4 * MM)],
        )
        .track(
            "edge",
            "gnd",
            CopperLayer::Top,
            200 * UM,
            &[(10 * MM, 8 * MM), (20 * MM, 8 * MM)],
        )
        .track(
            "other",
            "sig",
            CopperLayer::Top,
            200 * UM,
            &[(4 * MM, 10 * MM), (8 * MM, 10 * MM)],
        );
        s.pours.push(PourInfo {
            source: [0; 32],
            area: None,
            after: Vec::new(),
            drawn: Default::default(),
            id: crate::id::Id::parse("p1", "pour").unwrap(),
            net: "gnd".into(),
            whole: false,
            layer: 0,
            rules: Rules::plain(&crate::board::preset::JLC_2L)
                .pour(&Pour::whole("gnd", CopperLayer::Top)),
            polygons: Default::default(),
            regions: vec![std::sync::Arc::new(crate::board::testing::rect(
                ryu_board::geom::Point::new(8 * MM, 8 * MM),
                14 * MM,
                14 * MM,
            ))],
            places: vec![(0, 0, 0)],
            islands_removed: 0,
            uncertain: vec![],
            thermals: vec![],
            tiled: Default::default(),
            grown: Default::default(),
            summed: Default::default(),
        });
        let file: RulesFile = serde_json::from_value(json!({
            "scoped": {"p": {"priority": 1, "scope": {"in_pour": true}, "set": {"clearance_nm": 100000}}},
        }))
        .unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        let f = of(&rules, &s, "b");
        assert!(f.asks_in_pour && !f.asks_via_style);
        assert_eq!(
            f.in_pour.iter().map(String::as_str).collect::<Vec<_>>(),
            ["b:track/in"],
            "{f:#?}"
        );
    }
}
