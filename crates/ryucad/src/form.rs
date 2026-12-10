//! Forms (ryucad 42.B, design 1320): the `form` feature kind, its
//! rebuild through `ryukei::sheet_metal::form`, its origins, the forms a
//! solid holds (read from its faces' origins), and their frames, marks
//! and reading.

use crate::doc::files::Feature;
use crate::doc::form::Form;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::feature::{BodyUse, FeatureKind, Write, made};
use crate::proto::FeatureFields;
use serde_json::{Value, json};

/// The `form` feature kind.
pub(crate) struct Forms;

impl FeatureKind for Forms {
    fn types(&self) -> &'static [&'static str] {
        &["form"]
    }

    fn fields(&self, _ty: &str) -> &'static [&'static str] {
        crate::doc::form::REQUEST_FIELDS
    }

    fn body(&self, _ty: &str) -> BodyUse {
        BodyUse::SOLID
    }

    fn default_target(&self, ty: &str, cx: &mut Write<'_>) -> Result<()> {
        crate::sheet_metal::SheetMetal.default_target(ty, cx)
    }

    fn from_given(&self, _ty: &str, current: Option<&Feature>, cx: &mut Write<'_>) -> Result<Feature> {
        from_given(current, &cx.given.fields, cx.unit, cx.env)
    }

    fn report(&self, _part: &Part, _unit: crate::units::Unit, f: &Feature) -> Value {
        let Feature::Form(x) = f else {
            unreachable!("a form")
        };
        x.fields()
    }

    fn rechecks(&self, old: &Feature, new: &Feature) -> bool {
        new != old
    }

    fn rebuild(&self, cx: &crate::feature::RebuildCx<'_>, f: &Feature) -> crate::feature::Outcome {
        let Feature::Form(x) = f else {
            unreachable!("a form")
        };
        made(build(cx.part, cx.solids, cx.id, x, cx.before, cx.run))
    }

    fn reads<'f>(&self, f: &'f Feature) -> Vec<crate::kind::Read<'f>> {
        use crate::kind as k;
        k::targets(f, "targets", Some(k::Want::Solid), Some(k::SHEET_METAL))
    }
}

/// A form from a request: `current`'s fields (or none), each given field
/// over them (`""` drops one), read as a form file.
pub(crate) fn from_given(
    current: Option<&Feature>,
    f: &FeatureFields,
    unit: crate::units::Unit,
    env: &crate::expr::Env,
) -> Result<Feature> {
    let mut v = match current {
        Some(Feature::Form(x)) => x.fields(),
        _ => json!({}),
    };
    let o = v.as_object_mut().expect("fields are an object");
    let put = |o: &mut serde_json::Map<String, Value>, k: &str, x: &Option<Value>| match x {
        Some(Value::String(s)) if s.is_empty() => {
            o.remove(k);
        }
        Some(x) => {
            o.insert(k.into(), x.clone());
        }
        None => {}
    };
    match (&f.target, &f.targets) {
        (Some(_), Some(_)) => {
            return Err(Error::new(Code::Usage, "give a form's target once"));
        }
        (Some(t), None) => {
            o.insert("target".into(), json!(t));
        }
        (None, Some(ts)) => match ts.as_slice() {
            [t] => {
                o.insert("target".into(), json!(t));
            }
            _ => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("a form acts on one target, not {}", ts.len()),
                )
                .with("param", "targets"));
            }
        },
        (None, None) => {}
    }
    if let Some(s) = &f.sketch {
        o.insert("sketch".into(), json!(s));
    }
    if let Some(p) = &f.points {
        o.insert("points".into(), json!(p));
    }
    if let Some(s) = &f.shape {
        o.insert("shape".into(), json!(s));
    }
    for (k, x) in [
        ("length", &f.length),
        ("width", &f.width),
        ("height", &f.height),
        ("ramp", &f.ramp),
        ("kerf", &f.kerf),
        ("diameter", &f.diameter),
        ("depth", &f.depth),
        ("angle", &f.angle),
        ("hole_diameter", &f.hole_diameter),
        ("rotation", &f.rotation),
        ("radius", &f.radius),
    ] {
        put(o, k, x);
    }
    match f.direction.as_deref() {
        Some("down") => {
            o.insert("direction".into(), json!("down"));
        }
        Some("up") | Some("") => {
            o.remove("direction");
        }
        Some(other) => {
            return Err(Error::new(
                Code::InvalidParam,
                format!("a form's direction is up or down, not {other}"),
            )
            .with("param", "direction"));
        }
        None => {}
    }
    let mut r = crate::doc::files::Obj::new(&v, "")?;
    let x = Form::from_fields(&mut r, unit, env)?;
    r.finish()?;
    Ok(Feature::Form(Box::new(x)))
}

/// Builds a form: Task 17.
pub(crate) fn build(
    _part: &Part,
    _solids: &crate::solid::Solids,
    id: &Id,
    _x: &Form,
    _before: &dyn crate::rebuild::Results,
    _run: &crate::rebuild::Run,
) -> Result<crate::rebuild::Made> {
    Err(Error::new(
        Code::SheetMetalFailed,
        format!("form {id}: not built yet"),
    ))
}
