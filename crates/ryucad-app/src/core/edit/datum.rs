//! A datum's, path's or helix's sizes, flip or reverse and hand in the property panel (ryucad's `datum` and `path` kinds).

use super::*;

/// A datum's, path's or helix's form (design 297): how it is built and
/// what from, shown as requests write it, never changed here (as a
/// mate's connectors are); its quantities, a point's coordinates, a
/// plane's or axis's flip, a path's reverse, a helix's hand, and a
/// coordinate system's translate and turns' angles, edited.
#[derive(Clone, Debug, PartialEq)]
pub struct DatumForm {
    /// `plane`, `axis`, `point`, `coordinate_system`, `path` or `helix`.
    pub kind: String,
    /// A datum's construction (`offset`, `angle`, …); empty for a path or
    /// a helix.
    pub by: String,
    /// What it is built from, by field.
    pub refs: Vec<(String, String)>,
    /// Its quantities, by field.
    pub sizes: Vec<Field>,
    /// A point's coordinates, x, y and z.
    pub coordinates: Option<[Field; 3]>,
    /// A plane's or an axis's flip, a path's reverse.
    pub flag: Option<Flag>,
    /// A helix's hand.
    pub hand: Option<Choice>,
    /// An offset coordinate system's translate, x, y and z.
    pub translate: Option<[Field; 3]>,
    /// An offset coordinate system's turns: each axis it turns about,
    /// shown, and its angle, edited.
    pub turns: Vec<(String, Field)>,
}

/// The quantities a datum, path or helix may have, in the order shown.
const DATUM_SIZES: [&str; 8] = [
    "distance", "angle", "fraction", "radius", "pitch", "turns", "height", "taper",
];

/// What a datum, path or helix may be built from, in the order shown.
const DATUM_REFS: [&str; 20] = [
    "from", "about", "through", "axis", "point", "points", "plane", "curve", "at", "between", "of",
    "in", "onto", "origin", "x", "z", "on_x", "in_xy", "start", "segments",
];

impl DatumForm {
    /// From a `feature.show` of a datum, a path or a helix.
    pub(super) fn from_show(v: &Value) -> DatumForm {
        let kind = text(&v["type"]);
        let one = |r: &Value| match r {
            Value::Object(o) if o.contains_key("curve") => match o.get("propagate") {
                Some(Value::Bool(true)) => format!("{} (propagated)", text(&o["curve"])),
                _ => text(&o["curve"]),
            },
            r => text(r),
        };
        // A point's `at` is its coordinates; a plane normal to a curve's
        // is where along it.
        let coordinates = v["at"].as_array().map(|at| {
            [0, 1, 2].map(|i| {
                Field::new(
                    &format!("{} coordinate", ["x", "y", "z"][i]),
                    text(at.get(i).unwrap_or(&Value::Null)),
                )
            })
        });
        let refs = DATUM_REFS
            .into_iter()
            .filter(|k| !(*k == "at" && coordinates.is_some()))
            .filter_map(|k| {
                let shown = match &v[k] {
                    Value::Null => return None,
                    Value::Array(a) => a.iter().map(one).collect::<Vec<_>>().join(", "),
                    r => one(r),
                };
                Some((k.to_owned(), shown))
            })
            .collect();
        let sizes = DATUM_SIZES
            .into_iter()
            .filter(|k| !v[k].is_null())
            .map(|k| Field::new(k, text(&v[k])))
            .collect();
        let flag = match kind.as_str() {
            "plane" | "axis" => Some("flip"),
            "path" => Some("reverse"),
            _ => None,
        }
        .map(|name| Flag {
            name: name.to_owned(),
            read: v[name] == true,
            chosen: v[name] == true,
        });
        let hand = (kind == "helix").then(|| {
            let read = v["hand"].as_str().unwrap_or("right");
            Choice::new("hand", &["right", "left"], read.to_owned())
        });
        let translate = v["translate"].as_array().map(|t| {
            [0, 1, 2].map(|i| {
                Field::new(
                    &format!("translate {}", ["x", "y", "z"][i]),
                    text(t.get(i).unwrap_or(&Value::Null)),
                )
            })
        });
        let turns = v["rotate"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                let about = text(&t["about"]);
                let f = Field::new(&format!("rotate about {about}"), text(&t["angle"]));
                (about, f)
            })
            .collect();
        DatumForm {
            by: text(&v["by"]),
            kind,
            refs,
            sizes,
            coordinates,
            flag,
            hand,
            translate,
            turns,
        }
    }

    pub(super) fn fields(&self) -> impl Iterator<Item = &Field> {
        self.sizes
            .iter()
            .chain(self.coordinates.iter().flatten())
            .chain(self.translate.iter().flatten())
            .chain(self.turns.iter().map(|(_, f)| f))
    }

    pub fn dirty(&self) -> bool {
        self.fields().any(Field::dirty)
            || self.flag.as_ref().is_some_and(Flag::dirty)
            || self.hand.as_ref().is_some_and(Choice::dirty)
    }

    pub(super) fn revert(&mut self) {
        for f in self
            .sizes
            .iter_mut()
            .chain(self.coordinates.iter_mut().flatten())
            .chain(self.translate.iter_mut().flatten())
            .chain(self.turns.iter_mut().map(|(_, f)| f))
        {
            f.text.clone_from(&f.read);
        }
        if let Some(f) = &mut self.flag {
            f.chosen = f.read;
        }
        if let Some(h) = &mut self.hand {
            h.chosen.clone_from(&h.read);
        }
    }

    /// What changed, as `feature.edit` takes it: each quantity typed, a
    /// point's three coordinates together.
    pub(super) fn given(&self, out: &mut FeatureFields) {
        for f in self.sizes.iter().filter(|f| f.dirty()) {
            let v = Some(json!(f.text.trim()));
            match f.name.as_str() {
                "distance" => out.distance = v,
                "angle" => out.angle = v,
                "fraction" => out.fraction = v,
                "radius" => out.radius = v,
                "pitch" => out.pitch = v,
                "turns" => out.turns = v,
                "height" => out.height = v,
                "taper" => out.taper = v,
                _ => {}
            }
        }
        if let Some(c) = self
            .coordinates
            .as_ref()
            .filter(|c| c.iter().any(Field::dirty))
        {
            out.coordinates = Some(c.iter().map(|f| json!(f.text.trim())).collect());
        }
        if let Some(f) = self.flag.as_ref().filter(|f| f.dirty()) {
            match self.kind.as_str() {
                "path" => out.reverse = Some(f.chosen),
                _ => out.flip = Some(f.chosen.into()),
            }
        }
        if let Some(h) = self.hand.as_ref().filter(|h| h.dirty()) {
            out.hand = Some(h.chosen.clone());
        }
        if let Some(t) = self
            .translate
            .as_ref()
            .filter(|t| t.iter().any(Field::dirty))
        {
            out.translate = Some(t.iter().map(|f| json!(f.text.trim())).collect());
        }
        if self.turns.iter().any(|(_, f)| f.dirty()) {
            out.rotate = Some(
                self.turns
                    .iter()
                    .map(|(a, f)| json!({"about": a, "angle": f.text.trim()}))
                    .collect(),
            );
        }
    }
}

impl FeatureForm for DatumForm {
    fn read(ty: &str, v: &Value) -> Option<DatumForm> {
        crate::core::datums::kind_of(ty).map(|_| DatumForm::from_show(v))
    }
    fn kind_fields(&self) -> Vec<&Field> {
        self.fields().collect()
    }
    fn kind_fields_mut(&mut self) -> Vec<&mut Field> {
        let mut out: Vec<&mut Field> = self.sizes.iter_mut().collect();
        out.extend(self.coordinates.iter_mut().flatten());
        out.extend(self.translate.iter_mut().flatten());
        out.extend(self.turns.iter_mut().map(|(_, f)| f));
        out
    }
    fn kind_dirty(&self) -> bool {
        self.dirty()
    }
    fn kind_slots(&mut self) -> Vec<Slot<'_>> {
        let mut out = slots(&mut self.sizes);
        out.extend(slots(self.coordinates.iter_mut().flatten()));
        out.extend(slots(self.translate.iter_mut().flatten()));
        out.extend(slots(self.turns.iter_mut().map(|(_, f)| f)));
        out.extend(slots(&mut self.flag));
        out.extend(slots(&mut self.hand));
        out
    }
    fn kind_revert(&mut self) {
        self.revert();
    }
    fn kind_given(&self, out: &mut FeatureFields) -> Result<(), Error> {
        self.given(out);
        Ok(())
    }
}

/// The tree's icon of a type this kind owns.
pub(crate) fn icon(ty: &str, _op: Option<&str>, _form: Option<&str>) -> Option<&'static str> {
    Some(match ty {
        "plane" => "datum-plane",
        "axis" => "datum-axis",
        "point" => "datum-point",
        "coordinate_system" => "coordinate-system",
        "path" | "helix" => "path",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_coordinate_systems_moves_and_turns_are_edited() {
        let shown = json!({"type": "coordinate_system", "by": "offset", "from": "p/cs1",
            "translate": [{"value": "0 mm"}, {"value": "0 mm"}, {"value": "5 mm"}],
            "rotate": [{"about": "z", "angle": {"value": "90 deg"}},
                       {"about": "x", "angle": {"value": "15 deg"}}]});
        let mut f = DatumForm::from_show(&shown);
        assert_eq!(f.kind, "coordinate_system");
        assert!(f.flag.is_none(), "a coordinate system has no flip");
        assert_eq!(f.refs, [("from".to_owned(), "p/cs1".to_owned())]);
        assert_eq!(f.translate.as_ref().unwrap()[2].text, "5 mm");
        assert_eq!(f.turns.len(), 2);
        assert_eq!(f.turns[1].0, "x");
        assert!(!f.dirty());
        f.turns[1].1.text = "20 deg".into();
        f.translate.as_mut().unwrap()[0].text = "1 mm".into();
        assert!(f.dirty());
        let mut out = FeatureFields::default();
        f.given(&mut out);
        assert_eq!(
            out.rotate,
            Some(vec![
                json!({"about": "z", "angle": "90 deg"}),
                json!({"about": "x", "angle": "20 deg"})
            ])
        );
        assert_eq!(
            out.translate,
            Some(vec![json!("1 mm"), json!("0 mm"), json!("5 mm")])
        );
        f.revert();
        assert!(!f.dirty());
        // An axes system shows its references, z among them.
        let f = DatumForm::from_show(&json!({"type": "coordinate_system", "by": "axes",
            "origin": "origin", "z": "p/b/abc", "x": "y"}));
        let names: Vec<&str> = f.refs.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["origin", "x", "z"]);
    }
}
