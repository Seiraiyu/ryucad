//! A mate's form, driven values and offsets in the property panel (ryucad's `mate` kind).

use super::*;

/// A connector's offset as typed: its origin's three quantities, its
/// turns about x, then y, then z (each empty for none), and whether it is
/// turned over. A list of turns the three can't hold in that order is
/// `fixed`: shown as read, and kept unless a turn is typed.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetForm {
    pub origin: [Field; 3],
    pub turns: [Field; 3],
    pub fixed: Option<Value>,
    pub flip: Flag,
}

const AXES: [&str; 3] = ["x", "y", "z"];

impl OffsetForm {
    /// From a connector as `feature.show` gives it; `side` is `a` or `b`.
    fn from_connector(side: &str, c: &Value) -> OffsetForm {
        let o = &c["offset"];
        let mut read: [String; 3] = Default::default();
        let mut fixed = None;
        match &o["rotate"] {
            Value::Array(list) => {
                let mut last: Option<usize> = None;
                for t in list {
                    match AXES.iter().position(|a| t["about"] == *a) {
                        Some(k) if last.is_none_or(|l| k > l) => {
                            read[k] = text(&t["angle"]);
                            last = Some(k);
                        }
                        _ => {
                            fixed = Some(o["rotate"].clone());
                            read = Default::default();
                            break;
                        }
                    }
                }
            }
            Value::Null => {}
            z => read[2] = text(z),
        }
        OffsetForm {
            origin: [0, 1, 2]
                .map(|i| Field::new(&format!("{side} offset {}", AXES[i]), text(&o["origin"][i]))),
            turns: [0, 1, 2]
                .map(|i| Field::new(&format!("{side} turn about {}", AXES[i]), read[i].clone())),
            fixed,
            flip: Flag {
                name: format!("{side} turned over"),
                read: o["flip"] == true,
                chosen: o["flip"] == true,
            },
        }
    }

    fn fields(&self) -> impl Iterator<Item = &Field> {
        self.origin.iter().chain(self.turns.iter())
    }

    pub fn dirty(&self) -> bool {
        self.fields().any(Field::dirty) || self.flip.dirty()
    }

    fn revert(&mut self) {
        for f in self.origin.iter_mut().chain(self.turns.iter_mut()) {
            f.text.clone_from(&f.read);
        }
        self.flip.chosen = self.flip.read;
    }

    /// The turn field a refusal at `rotate`'s `steps` lands on: a bare
    /// angle's is z; a list's `n`th turn is the `n`th field typed.
    fn turn_at(&mut self, steps: &[&str]) -> Option<&mut Field> {
        match steps {
            [] => Some(&mut self.turns[2]),
            [n, ..] => {
                let n: usize = n.parse().ok()?;
                let k = (0..3)
                    .filter(|&k| !self.turns[k].text.trim().is_empty())
                    .nth(n)?;
                Some(&mut self.turns[k])
            }
        }
    }

    /// The whole offset as typed, as `feature.edit` takes it: what is
    /// left empty is left out (`{}`: none).
    fn json(&self) -> Value {
        let mut v = json!({});
        if self.origin.iter().any(|f| !f.text.trim().is_empty()) {
            let q = |f: &Field| match f.text.trim() {
                "" => json!("0 mm"),
                t => json!(t),
            };
            v["origin"] = json!(self.origin.each_ref().map(q));
        }
        let typed: Vec<(usize, &str)> = (0..3)
            .map(|k| (k, self.turns[k].text.trim()))
            .filter(|(_, t)| !t.is_empty())
            .collect();
        match (&self.fixed, typed.as_slice()) {
            (Some(list), []) => v["rotate"] = list.clone(),
            (_, []) => {}
            (_, [(2, z)]) => v["rotate"] = json!(z),
            (_, ts) => {
                v["rotate"] = json!(
                    ts.iter()
                        .map(|(k, a)| json!({"about": AXES[*k], "angle": a}))
                        .collect::<Vec<_>>()
                );
            }
        }
        if self.flip.chosen {
            v["flip"] = json!(true);
        }
        v
    }
}

/// A mate's form, its driven angle and distance, each connector's offset,
/// and its connectors as read (shown, never changed here).
#[derive(Clone, Debug, PartialEq)]
pub struct MateForm {
    pub form: Choice,
    pub angle: Field,
    pub distance: Field,
    /// The axis of its connectors' frames it works along (ryucad 43.A),
    /// `z` when the file writes none.
    pub axis: Choice,
    /// Its stops as typed: angle min, angle max, distance min, distance
    /// max; empty for none.
    pub limits: [Field; 4],
    pub a: OffsetForm,
    pub b: OffsetForm,
    /// Each connector by side, as requests give it.
    pub connectors: Vec<(String, String)>,
}

impl MateForm {
    /// From a `feature.show` of a mate.
    pub(super) fn from_show(v: &Value) -> MateForm {
        MateForm {
            form: Choice::new(
                "form",
                &[
                    "fastened",
                    "revolute",
                    "slider",
                    "cylindrical",
                    "planar",
                    "ball",
                ],
                text(&v["form"]),
            ),
            angle: Field::new("angle", text(&v["angle"])),
            distance: Field::new("distance", text(&v["distance"])),
            axis: Choice::new(
                "axis",
                &["z", "x", "y"],
                match text(&v["axis"]) {
                    t if t.is_empty() => "z".to_owned(),
                    t => t,
                },
            ),
            limits: [
                ("angle min", &v["limits"]["angle"]["min"]),
                ("angle max", &v["limits"]["angle"]["max"]),
                ("distance min", &v["limits"]["distance"]["min"]),
                ("distance max", &v["limits"]["distance"]["max"]),
            ]
            .map(|(name, x)| Field::new(name, text(x))),
            a: OffsetForm::from_connector("a", &v["a"]),
            b: OffsetForm::from_connector("b", &v["b"]),
            connectors: ["a", "b"]
                .into_iter()
                .map(|k| (k.to_owned(), text(&v[k]["text"])))
                .collect(),
        }
    }

    /// Whether the chosen form takes a driven angle, and a distance.
    pub fn takes(&self) -> (bool, bool) {
        let f = self.form.chosen.as_str();
        (
            matches!(f, "revolute" | "cylindrical" | "planar"),
            matches!(f, "slider" | "cylindrical" | "planar"),
        )
    }

    /// Whether the chosen form works along an axis it may choose.
    pub fn takes_axis(&self) -> bool {
        matches!(
            self.form.chosen.as_str(),
            "revolute" | "slider" | "cylindrical" | "planar"
        )
    }

    /// Whether the chosen form may stop its angle, and its distance (a
    /// planar mate's distance is always driven).
    pub fn takes_limits(&self) -> (bool, bool) {
        let f = self.form.chosen.as_str();
        (
            matches!(f, "revolute" | "cylindrical" | "planar"),
            matches!(f, "slider" | "cylindrical"),
        )
    }

    pub(super) fn fields(&self) -> impl Iterator<Item = &Field> {
        [&self.angle, &self.distance]
            .into_iter()
            .chain(self.limits.iter())
            .chain(self.a.fields())
            .chain(self.b.fields())
    }

    pub fn dirty(&self) -> bool {
        self.form.dirty()
            || self.axis.dirty()
            || self.angle.dirty()
            || self.distance.dirty()
            || self.limits.iter().any(Field::dirty)
            || self.a.dirty()
            || self.b.dirty()
    }

    pub(super) fn revert(&mut self) {
        self.form.chosen.clone_from(&self.form.read);
        self.axis.chosen.clone_from(&self.axis.read);
        for f in [&mut self.angle, &mut self.distance]
            .into_iter()
            .chain(self.limits.iter_mut())
        {
            f.text.clone_from(&f.read);
        }
        self.a.revert();
        self.b.revert();
    }

    /// What changed, as `feature.edit` takes it: an angle or distance
    /// emptied lets it go, an offset goes whole.
    pub(super) fn given(&self, out: &mut FeatureFields) {
        if self.form.dirty() {
            out.form = Some(self.form.chosen.clone());
        }
        // Only for a form that takes one: a form without an axis drops it.
        if self.axis.dirty() && self.takes_axis() {
            out.axis = Some(self.axis.chosen.clone());
        }
        if self.angle.dirty() {
            out.angle = Some(json!(self.angle.text.trim()));
        }
        if self.distance.dirty() {
            out.distance = Some(json!(self.distance.text.trim()));
        }
        // Each changed bound, laid over what the mate has ("" clears it).
        let mut limits = json!({});
        for (k, f) in self.limits.iter().enumerate() {
            if f.dirty() {
                let value = if k < 2 { "angle" } else { "distance" };
                let bound = if k % 2 == 0 { "min" } else { "max" };
                limits[value][bound] = json!(f.text.trim());
            }
        }
        if limits.as_object().is_some_and(|o| !o.is_empty()) {
            out.limits = Some(limits);
        }
        if self.a.dirty() {
            out.a_offset = Some(self.a.json());
        }
        if self.b.dirty() {
            out.b_offset = Some(self.b.json());
        }
    }
}

impl FeatureForm for MateForm {
    fn read(ty: &str, v: &Value) -> Option<MateForm> {
        (ty == "mate").then(|| MateForm::from_show(v))
    }
    fn kind_fields(&self) -> Vec<&Field> {
        self.fields().collect()
    }
    fn kind_fields_mut(&mut self) -> Vec<&mut Field> {
        let mut out: Vec<&mut Field> = vec![&mut self.angle, &mut self.distance];
        for o in [&mut self.a, &mut self.b] {
            out.extend(o.origin.iter_mut());
            out.extend(o.turns.iter_mut());
        }
        out
    }
    fn kind_dirty(&self) -> bool {
        self.dirty()
    }
    fn kind_slots(&mut self) -> Vec<Slot<'_>> {
        let mut out = slots([&mut self.form, &mut self.axis]);
        out.extend(slots([&mut self.angle, &mut self.distance]));
        out.extend(slots(&mut self.limits));
        for o in [&mut self.a, &mut self.b] {
            out.extend(slots(&mut o.origin));
            out.extend(slots(&mut o.turns));
            out.push((&mut o.flip).into());
        }
        out
    }
    fn kind_revert(&mut self) {
        self.revert();
    }
    fn kind_given(&self, out: &mut FeatureFields) -> Result<(), Error> {
        self.given(out);
        Ok(())
    }
    fn kind_at_pointer(&mut self, steps: &[&str]) -> Option<&mut Field> {
        let [side @ ("a" | "b"), "offset", rest @ ..] = steps else {
            return None;
        };
        let o = if *side == "a" {
            &mut self.a
        } else {
            &mut self.b
        };
        match rest {
            ["origin", n] => o.origin.get_mut(n.parse::<usize>().ok()?),
            ["rotate", rest @ ..] => o.turn_at(rest),
            _ => None,
        }
    }
}

/// The tree's icon of a type this kind owns.
pub(crate) fn icon(ty: &str, _op: Option<&str>, _form: Option<&str>) -> Option<&'static str> {
    (ty == "mate").then_some("mates")
}
