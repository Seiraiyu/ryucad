//! Components (ryucad 46.D, design 1404): a bought part's one feature,
//! a family's generated solid. `components place` writes one; so does
//! `feature.add`, and `feature.edit` changes its dimensions, thread,
//! supplier or note.

use super::{BodyUse, FeatureKind, Write};
use crate::doc::files::Feature;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use serde_json::{Value, json};

pub(crate) const FIELDS: [&str; 10] = [
    "family",
    "dimensions",
    "thread",
    "pitch",
    "tpi",
    "ends",
    "supplier",
    "series",
    "catalogue",
    "note",
];

/// Components.
pub(crate) struct Components;

impl FeatureKind for Components {
    fn types(&self) -> &'static [&'static str] {
        &["component"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        &FIELDS
    }

    fn body(&self, _ty: &str) -> BodyUse {
        BodyUse::FOUNDS
    }

    fn from_given(
        &self,
        _ty: &str,
        current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> Result<Feature> {
        let mut v = match current {
            Some(Feature::Component(c)) => c.fields(),
            _ => json!({}),
        };
        let o = v.as_object_mut().expect("an object");
        let f = &cx.given.fields;
        if let Some(x) = &f.family {
            o.insert("family".into(), json!(x));
        }
        if let Some(d) = &f.dimensions {
            let dims = o
                .entry("dimensions")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("dimensions are an object");
            for (k, x) in d {
                if x.is_null() {
                    dims.remove(k);
                } else {
                    dims.insert(k.clone(), x.clone());
                }
            }
        }
        // A thread as a hole's is given: STANDARD:SIZE, an object, or "".
        super::hole::thread_given(o, f, false)?;
        for (k, x) in [
            ("ends", &f.ends),
            ("supplier", &f.supplier),
            ("series", &f.series),
            ("catalogue", &f.catalogue),
        ] {
            match x {
                None => {}
                Some(Value::String(s)) if s.is_empty() => {
                    o.remove(k);
                }
                Some(x) => {
                    o.insert(k.into(), x.clone());
                }
            }
        }
        match f.note.as_deref() {
            None => {}
            Some("") => {
                o.remove("note");
            }
            Some(n) => {
                o.insert("note".into(), json!(n));
            }
        }
        let mut r = crate::doc::files::Obj::new(&v, "")?;
        let c = crate::doc::component::Component::from_fields(&mut r, cx.unit, cx.env)?;
        r.finish()?;
        let f = Feature::Component(Box::new(c));
        // Its solid is checked as it is written: a head no wider than its
        // shank, a socket breaking out, a thread with no major.
        let probe = crate::doc::id::Id::parse("component", "feature").expect("an ID");
        crate::component::build(cx.part, &probe, f.component().expect("a component"))?;
        Ok(f)
    }

    fn report(&self, _part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        match f {
            Feature::Component(c) => c.fields(),
            _ => json!({}),
        }
    }

    fn rebuild(&self, cx: &super::RebuildCx<'_>, f: &Feature) -> super::Outcome {
        let Feature::Component(c) = f else {
            unreachable!("a component")
        };
        super::founded(cx.id, crate::component::build(&cx.part.id, cx.id, c))
    }

    fn alone(
        &self,
        part: &crate::doc::id::Id,
        id: &crate::doc::id::Id,
        f: &Feature,
    ) -> Result<crate::rebuild::Built> {
        let Feature::Component(c) = f else {
            return Err(Error::new(Code::Internal, "not a component"));
        };
        crate::component::build(part, id, c)
    }
}
