//! The `assume` envelope (design 1087, ryucad 35.F): the uncertainty
//! marks a write makes in the same change, pinned to what it touched.
//! Everything that can refuse is checked before the write runs, and a
//! write that fails makes no mark. In a daemon the marks are written
//! through the same session before `answer_live` takes the files after
//! the write, so the activity log holds one entry and one undo takes
//! the write and its marks.

use crate::doc::annotation::Pin;
use crate::error::{Code, Error, Result};
use crate::live::Live;
use crate::proto::{AssumeArg, Request};
use crate::session::Session;
use serde_json::{Value, json};

/// What a write pins its marks to, as far as its request says.
enum Target {
    /// A feature; `id` is `None` for a `feature.add` with no ID (its
    /// answer names it). `fields`: whether marks may name a field.
    Feature {
        part: String,
        id: Option<String>,
        fields: bool,
    },
    /// The parameters a `param.set` sets: the project's or `part`'s.
    Params {
        part: Option<String>,
        names: Vec<String>,
    },
}

fn refuse(method: &str, why: &str) -> Error {
    Error::new(Code::InvalidParam, format!("assume: {why}"))
        .with("param", "assume")
        .with("pointer", "/assume")
        .with("method", method)
}

fn target(req: &Request) -> Result<Target> {
    let method = req.method();
    Ok(match req {
        Request::FeatureAdd { dry_run: true, .. } | Request::FeatureEdit { dry_run: true, .. } => {
            return Err(refuse(&method, "a dry run writes nothing to mark"));
        }
        Request::FeatureAdd { part, id, .. } => Target::Feature {
            part: part.clone(),
            id: id.clone(),
            fields: true,
        },
        Request::FeatureEdit { part, id, .. } => Target::Feature {
            part: part.clone(),
            id: Some(id.clone()),
            fields: true,
        },
        Request::SketchEdit { part, sketch, .. } => Target::Feature {
            part: part.clone(),
            id: Some(sketch.clone()),
            fields: false,
        },
        // The instance is the occurrence's feature in the assembly.
        Request::AssemblyMove { part, instance, .. } => Target::Feature {
            part: part.clone(),
            id: Some(instance.clone()),
            fields: false,
        },
        Request::ParamSet {
            part, parameters, ..
        } => Target::Params {
            part: part.clone(),
            names: parameters.keys().cloned().collect(),
        },
        _ => {
            return Err(refuse(
                &method,
                &format!(
                    "{method} touches nothing a mark can pin: feature.add, feature.edit, param.set, sketch.edit and assembly.move take it"
                ),
            ));
        }
    })
}

/// Each mark says what was assumed and what would confirm it, and names
/// a field only of a feature `feature.add` or `feature.edit` writes.
fn check(method: &str, t: &Target, assume: &[AssumeArg]) -> Result<()> {
    for (i, a) in assume.iter().enumerate() {
        let at = |k: &str| format!("/assume/{i}/{k}");
        if a.comment.trim().is_empty() {
            return Err(
                refuse(method, "say what was assumed: comment").with("pointer", at("comment"))
            );
        }
        if a.confirm.trim().is_empty() {
            return Err(
                refuse(method, "say what would confirm it: confirm").with("pointer", at("confirm"))
            );
        }
        if let Some(f) = &a.field {
            if !matches!(t, Target::Feature { fields: true, .. }) {
                return Err(refuse(
                    method,
                    "field is a feature's: feature.add and feature.edit take it",
                )
                .with("pointer", at("field")));
            }
            if !(f.is_empty() || f.starts_with('/')) {
                return Err(refuse(
                    method,
                    "field is a JSON pointer into the feature's file: /params/x",
                )
                .with("pointer", at("field")));
            }
        }
    }
    Ok(())
}

/// Runs `request`, then makes `assume`'s marks through the same session,
/// each by the caller and pinned to what the write touched; the answer
/// gains `assumed`, their IDs.
pub fn run(
    session: &mut Session,
    mut live: Option<&mut Live>,
    me: Option<&str>,
    request: Request,
    assume: Vec<AssumeArg>,
) -> Result<Value> {
    let method = request.method();
    let t = target(&request)?;
    check(&method, &t, &assume)?;
    let by = crate::annotation::author(live.as_deref(), me, None);
    let mut answer = crate::server::dispatch(session, live.as_deref_mut(), me, request)?;
    let pins: Vec<Pin> = match t {
        Target::Feature { part, id, .. } => {
            let id = id
                .or_else(|| answer["feature"]["id"].as_str().map(str::to_owned))
                .unwrap_or_default();
            vec![Pin::Feature {
                feature: format!("{part}/{id}"),
                field: None,
            }]
        }
        Target::Params { part, names } => {
            let part = part.as_deref().map(crate::part::part_id).transpose()?;
            names
                .into_iter()
                .map(|param| Pin::Param {
                    param,
                    part: part.clone(),
                })
                .collect()
        }
    };
    let mut made = Vec::new();
    for a in assume {
        let pins = pins
            .iter()
            .cloned()
            .map(|p| match (p, &a.field) {
                (Pin::Feature { feature, .. }, Some(f)) => Pin::Feature {
                    feature,
                    field: Some(f.clone()),
                },
                (p, _) => p,
            })
            .collect();
        made.push(crate::annotation::mark(
            session,
            by.clone(),
            pins,
            a.comment.trim().to_owned(),
            a.confirm.trim().to_owned(),
        )?);
    }
    if let Some(o) = answer.as_object_mut() {
        o.insert("assumed".into(), json!(made));
    }
    Ok(answer)
}
