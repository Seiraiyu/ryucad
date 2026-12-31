//! What the window draws see-through (ryucad 61, design 1838): in X-ray
//! everything but what is selected, highlighted or chosen in the tree, and
//! in X-ray or not the parts made see-through by hand.

use crate::core::model::{BodyKey, Model};
use std::collections::HashSet;

/// Which bodies are glass. Kept by the view as what it was last worked
/// out from says ([`crate::ui::view::View`]), never each frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Glass {
    /// X-ray: everything is glass but `solid`.
    pub all: bool,
    /// What a selection, a highlight or the tree's chosen row touches;
    /// empty out of X-ray.
    pub solid: HashSet<BodyKey>,
    /// Made see-through by hand: glass whatever else.
    pub through: HashSet<BodyKey>,
}

impl Glass {
    /// Whether `key`'s body is drawn see-through.
    pub fn is(&self, key: &BodyKey) -> bool {
        self.through.contains(key) || (self.all && !self.solid.contains(key))
    }

    /// Whether anything can be glass at all.
    pub fn any(&self) -> bool {
        self.all || !self.through.is_empty()
    }

    /// `model`'s glass, with `chosen` selected or highlighted: a whole
    /// body's reference makes it solid, an instance's everything it
    /// places, a face's, edge's or vertex's the body it is on. `row`, the
    /// row chosen in the tree, makes solid what choosing it frames
    /// ([`Model::framed`]): all under a sub-assembly, the solid a feature
    /// shows in (#2518).
    pub fn of(model: &Model, chosen: &[String], row: Option<&BodyKey>) -> Glass {
        let through = match model.see_through.is_empty() {
            true => HashSet::new(),
            false => (model.meshes.keys())
                .filter(|k| model.see_through.contains(&model.leaf(k)))
                .cloned()
                .collect(),
        };
        let mut solid = HashSet::new();
        if model.xray {
            let mut placed = Vec::new();
            for r in chosen {
                match model.body_named(r) {
                    Some(k) => drop(solid.insert(k)),
                    None => placed.push(r.as_str()),
                }
            }
            solid.extend(model.bodies_among(&placed).into_iter().map(|(k, _)| k));
            solid.extend(row.into_iter().flat_map(|k| model.framed(k)));
        }
        Glass {
            all: model.xray,
            solid,
            through,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An assembly `top` of a sub-assembly `s1` of two bolts, a bolt `b`
    /// beside it and one of a longer name, and the part `plate` of two
    /// solids.
    fn model() -> Model {
        let occurrence = |path: &str| {
            json!({"path": path, "part": "bolt", "solids": [{"solid": "shank", "hash": "h"}],
                   "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let mut m = Model::default();
        m.apply_part(
            &json!({"part": "top", "revision": "r", "kind": "assembly", "features": [],
            "occurrences": (["s1/b1", "s1/b2", "s10", "b"].map(occurrence))}),
        );
        m.apply_part(&json!({"part": "plate", "revision": "r", "features": [
                {"id": "base", "type": "box", "ok": true, "hash": "1"},
                {"id": "boss", "type": "cylinder", "ok": true, "hash": "2"}],
            "solids": [{"solid": "base", "features": ["base"], "hash": "1"},
                       {"solid": "boss", "features": ["boss"], "hash": "2"}]}));
        let mesh = std::sync::Arc::new(ryucad::mesh::WireBody {
            feature: "f".into(),
            hash: "h".into(),
            mesh: Err("no mesh".into()),
        });
        for (part, body) in ALL {
            (m.meshes).insert((part.into(), body.into()), std::sync::Arc::clone(&mesh));
        }
        m
    }

    const ALL: [(&str, &str); 6] = [
        ("plate", "base"),
        ("plate", "boss"),
        ("top", "b/shank"),
        ("top", "s1/b1/shank"),
        ("top", "s1/b2/shank"),
        ("top", "s10/shank"),
    ];

    /// The bodies that are glass, `chosen` being selected or highlighted.
    fn glass(m: &Model, chosen: &[&str]) -> Vec<String> {
        glass_with(m, chosen, None)
    }

    /// The same, with the row `(part, id)` chosen in the tree.
    fn glass_with(m: &Model, chosen: &[&str], row: Option<(&str, &str)>) -> Vec<String> {
        let chosen: Vec<String> = chosen.iter().map(|r| r.to_string()).collect();
        let row: Option<BodyKey> = row.map(|(p, id)| (p.into(), id.into()));
        let g = Glass::of(m, &chosen, row.as_ref());
        let is = |(p, b): &(&str, &str)| g.is(&((*p).into(), (*b).into()));
        let out: Vec<_> = (ALL.iter().filter(|k| is(k)))
            .map(|(p, b)| format!("{p}/{b}"))
            .collect();
        assert!(g.any() || out.is_empty());
        out
    }

    const FACE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn out_of_x_ray_only_what_was_made_see_through_is_glass() {
        let mut m = model();
        assert_eq!(glass(&m, &["top/s1"]), [""; 0]);
        // A leaf is an occurrence or a part's solid; selecting it, or a
        // face of it, leaves it see-through.
        m.see_through = ["top/s1/b1", "plate/boss"].map(String::from).into();
        let face = format!("top/s1/b1/shank/{FACE}");
        for chosen in [&[][..], &["top/s1", "plate/boss"], &[&face]] {
            assert_eq!(glass(&m, chosen), ["plate/boss", "top/s1/b1/shank"]);
        }
        // One whose part is deleted does nothing.
        m.see_through = ["top/gone".to_owned()].into();
        assert_eq!(glass(&m, &[]), [""; 0]);
        assert!(!Glass::of(&m, &[], None).any());
    }

    /// Every body but `solid`.
    fn but(solid: &[&str]) -> Vec<String> {
        (ALL.iter().map(|(p, b)| format!("{p}/{b}")))
            .filter(|k| !solid.contains(&k.as_str()))
            .collect()
    }

    #[test]
    fn in_x_ray_all_is_glass_but_what_is_chosen() {
        let mut m = model();
        m.xray = true;
        assert_eq!(glass(&m, &[]), but(&[]));
        // A sub-assembly: all under it, and not a longer name's.
        let s1 = ["top/s1/b1/shank", "top/s1/b2/shank"];
        assert_eq!(glass(&m, &["top/s1"]), but(&s1));
        // An occurrence, a solid, and the body a face is on.
        assert_eq!(glass(&m, &["top/b"]), but(&["top/b/shank"]));
        assert_eq!(glass(&m, &["plate/boss"]), but(&["plate/boss"]));
        let (on_top, on_plate) = (format!("top/b/shank/{FACE}"), format!("plate/base/{FACE}"));
        let faces = [on_top.as_str(), on_plate.as_str()];
        assert_eq!(glass(&m, &faces), but(&["top/b/shank", "plate/base"]));
        // What reaches nothing makes nothing solid.
        assert_eq!(glass(&m, &["top/gone", "nopart/x", "plate"]), but(&[]));
        // Made see-through by hand stays glass when chosen.
        m.see_through = ["top/s1/b1".to_owned()].into();
        assert_eq!(glass(&m, &["top/s1"]), but(&["top/s1/b2/shank"]));
    }

    /// Issue #2518: the tree's chosen row is solid as a selection is, and
    /// beside one.
    #[test]
    fn in_x_ray_the_trees_chosen_row_is_solid_too() {
        let mut m = model();
        let s1 = Some(("top", "s1"));
        assert_eq!(glass_with(&m, &[], s1), [""; 0], "X-ray off");
        m.xray = true;
        // A sub-assembly's row: all under it, and not a longer name's.
        let under = ["top/s1/b1/shank", "top/s1/b2/shank"];
        assert_eq!(glass_with(&m, &[], s1), but(&under));
        // An occurrence's, one inside a sub-assembly, a solid's.
        for (row, solid) in [
            (("top", "b"), "top/b/shank"),
            (("top", "s1/b1"), "top/s1/b1/shank"),
            (("plate", "boss"), "plate/boss"),
        ] {
            assert_eq!(glass_with(&m, &[], Some(row)), but(&[solid]));
        }
        // A row and a selection that differ: both.
        assert_eq!(
            glass_with(&m, &["plate/base"], Some(("top", "b"))),
            but(&["plate/base", "top/b/shank"])
        );
        // One with no body makes nothing solid.
        for row in [("top", "gone"), ("nopart", "x")] {
            assert_eq!(glass_with(&m, &[], Some(row)), but(&[]));
        }
        // Made see-through by hand stays glass when chosen.
        m.see_through = ["top/s1/b1".to_owned()].into();
        assert_eq!(glass_with(&m, &[], s1), but(&["top/s1/b2/shank"]));
    }
}
