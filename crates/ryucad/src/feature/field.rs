//! Field features (ryufield 1.B, design 1480): a tree of field nodes,
//! founding a field body when it has a resolution. `feature.add` writes
//! one from `node` and `resolution`; `feature.edit` replaces its tree or
//! its resolution.

use super::{BodyUse, Check, FeatureKind, Write};
use crate::doc::files::Feature;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use serde_json::{Value, json};

pub(crate) const FIELDS: [&str; 2] = ["node", "resolution"];

/// Field features.
pub(crate) struct Fields;

impl FeatureKind for Fields {
    fn types(&self) -> &'static [&'static str] {
        &["field"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        &FIELDS
    }

    fn body(&self, _ty: &str) -> BodyUse {
        // A field body is no solid: it founds nothing `Solids` holds.
        BodyUse::NONE
    }

    fn from_given(
        &self,
        _ty: &str,
        current: Option<&Feature>,
        cx: &mut Write<'_>,
    ) -> Result<Feature> {
        let mut v = match current {
            Some(Feature::Field(f)) => f.fields(),
            _ => json!({}),
        };
        let f = &cx.given.fields;
        if let Some(n) = &f.node {
            v["node"] = n.clone();
        } else if current.is_none() {
            return Err(Error::new(
                Code::InvalidParam,
                "a field gives its tree: node, a node object ({\"node\": \"tpms\", ...})",
            )
            .with("param", "node"));
        }
        match f.resolution.as_deref() {
            None => {}
            Some("") => {
                v.as_object_mut().expect("an object").remove("body");
            }
            Some(r) => v["body"] = json!({"resolution": r}),
        }
        let mut o = crate::doc::files::Obj::new(&v, "")?;
        let field = crate::doc::field::FieldFeature::from_fields(&mut o, cx.unit, cx.env)?;
        o.finish()?;
        Ok(Feature::Field(Box::new(field)))
    }

    fn report(&self, _part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        match f {
            Feature::Field(x) => x.fields(),
            _ => json!({}),
        }
    }

    fn always_checked(&self, _f: &Feature) -> bool {
        true
    }

    /// Its tree against the rebuild before it: a reused field that isn't
    /// one, an unbounded body, a box too deep, refused as it is written.
    fn check(&self, cx: &Check<'_>, f: &Feature) -> Result<()> {
        let Feature::Field(x) = f else {
            return Ok(());
        };
        let p = cx.proposed(f);
        let solids = crate::solid::Solids::of(&p);
        crate::field::build(&p, &solids, cx.id, x, cx.results).map(|_| ())
    }

    fn rebuild(&self, cx: &super::RebuildCx<'_>, f: &Feature) -> super::Outcome {
        let Feature::Field(x) = f else {
            unreachable!("a field")
        };
        (
            crate::field::build(cx.part, cx.solids, cx.id, x, cx.before)
                .map(|b| crate::rebuild::Output::Field(std::sync::Arc::new(b))),
            None,
        )
    }

    /// The solids its distance nodes measure to (its reused fields are
    /// features, not bodies).
    fn reads<'f>(&self, f: &'f Feature) -> Vec<crate::kind::Read<'f>> {
        let Feature::Field(x) = f else {
            return Vec::new();
        };
        x.bodies()
            .into_iter()
            .map(|(b, signed)| crate::kind::Read {
                role: "body",
                body: b,
                want: signed.then_some(crate::kind::Want::Solid),
                changes: false,
                hint: Some(crate::kind::DISTANCE),
            })
            .collect()
    }
}
