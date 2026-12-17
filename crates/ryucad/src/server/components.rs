//! `components.place` and `components.update` (ryucad 46.D): the
//! requests that write a component part and place it, through the
//! server's own part and feature writes. What they resolve (the table,
//! the part number, the families) is `crate::components`'s.

use crate::components::{Ask, Place, component_of, part_from_mpn, resolve, table, title};
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value, json};

/// `components.place`.
pub(crate) fn place(session: &mut crate::session::Session, p: Place) -> Result<Value> {
    use crate::doc::files::PartKind;
    use crate::feature::Given;
    use crate::proto::{FeatureFields, Position};
    let asm = crate::part::part_id(&p.into)?;
    let a = session.project().part(&asm)?;
    if !a.file.as_ref().is_ok_and(|f| f.kind == PartKind::Assembly) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{asm} is a part: a component is placed in an assembly"),
        )
        .with("reason", "not_an_assembly")
        .with("part", &asm)
        .with(
            "hint",
            format!(
                "to put a component's solid in {asm}, insert its part: ryucad feature add {asm} insert --part <component part>"
            ),
        ));
    }
    let t = table(session)?;
    let r = resolve(t.as_ref(), &p.ask)?;
    let pid = match (&p.part, &r.mpn) {
        (Some(x), _) => crate::part::part_id(x)?,
        (None, Some(m)) => part_from_mpn(m).ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("{m} makes no part ID: give --part"),
            )
            .with("param", "part")
        })?,
        (None, None) => {
            return Err(Error::new(
                Code::InvalidParam,
                "a component placed by SERIES:SIZE names its part: give --part",
            )
            .with("param", "part"));
        }
    };
    // The part, if it is there: a component part with its part number, or
    // something else.
    let existing = session
        .project()
        .parts
        .get(&pid)
        .map(|x| component_of(x).map(|(_, c)| c.supplier.as_ref().map(|s| s.mpn.clone())));
    let taken = |why: &str| {
        Error::new(Code::InvalidParam, format!("part {pid} {why}: give --part"))
            .with("reason", "part_taken")
            .with("param", "part")
            .with("part", &pid)
    };
    match &existing {
        Some(None) => return Err(taken("exists and isn't a component part")),
        Some(Some(had)) if r.mpn.is_some() && *had != r.mpn => {
            return Err(taken("is another component"));
        }
        _ => {}
    }
    let created = existing.is_none();
    if p.dry_run {
        return Ok(json!({"part": pid, "created": created, "into": asm,
                         "feature": r.fields, "sources": r.sources}));
    }
    if created {
        super::part::part_create(session, pid.as_str(), None)?;
        let f = &r.fields;
        let fields = FeatureFields {
            family: f["family"].as_str().map(str::to_owned),
            dimensions: f["dimensions"].as_object().cloned(),
            thread: f.get("thread").cloned(),
            ends: f.get("ends").cloned(),
            supplier: f.get("supplier").cloned(),
            series: f.get("series").cloned(),
            note: f["note"].as_str().map(str::to_owned),
            ..FeatureFields::default()
        };
        super::feature::feature_add(
            session,
            pid.as_str(),
            "component",
            Given {
                params: Map::new(),
                placement: None,
                fields,
            },
            Some("component"),
            &Position::default(),
            None,
            false,
        )?;
        let mut props = Map::new();
        props.insert("make_buy".into(), json!("buy"));
        props.insert("name".into(), json!(title(f)));
        props.insert(
            "description".into(),
            json!(match (&f["supplier"]["name"], &f["supplier"]["mpn"]) {
                (Value::String(n), Value::String(m)) => format!("{n} {m}"),
                _ => title(f),
            }),
        );
        crate::pdm::set(session, pid.as_str(), props, None)?;
    }
    let instance = super::feature::feature_add(
        session,
        asm.as_str(),
        "instance",
        Given {
            params: Map::new(),
            placement: p.placement,
            fields: FeatureFields {
                of: Some(pid.to_string()),
                ..FeatureFields::default()
            },
        },
        p.id.as_deref(),
        &Position::default(),
        p.expected.as_deref(),
        false,
    )?;
    Ok(json!({"part": pid, "created": created, "into": asm, "instance": instance}))
}

/// `components.update`.
pub(crate) fn update(
    session: &mut crate::session::Session,
    part: &str,
    given: Map<String, Value>,
    expected: Option<&str>,
    dry_run: bool,
) -> Result<Value> {
    use crate::feature::Given;
    use crate::proto::FeatureFields;
    let pid = crate::part::part_id(part)?;
    let p = session.project().part(&pid)?;
    let (fid, c) = component_of(p).ok_or_else(|| {
        Error::new(Code::InvalidParam, format!("{pid} isn't a component part"))
            .with("reason", "not_a_component")
            .with("part", &pid)
    })?;
    let (fid, current) = (fid.clone(), c.fields());
    let mut dims = current["dimensions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(s) = c.series.clone() {
        let t = table(session)?;
        let ask = Ask {
            source: format!("{}:{}", s.name, s.size),
            family: Some(c.family.clone()),
            dimensions: given.clone(),
            ends: current["ends"].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            }),
            thread: c.thread.as_ref().map(|t| t.text()),
            ..Ask::default()
        };
        let r = resolve(t.as_ref(), &ask)?;
        for (k, v) in r.fields["dimensions"].as_object().into_iter().flatten() {
            dims.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in &given {
        dims.insert(k.clone(), v.clone());
    }
    let changed: Vec<&String> = dims
        .iter()
        .filter(|(k, v)| current["dimensions"].get(k.as_str()) != Some(*v))
        .map(|(k, _)| k)
        .collect();
    let changed = json!(changed);
    if dry_run || changed.as_array().is_some_and(Vec::is_empty) {
        return Ok(json!({"part": pid, "changed": changed, "dimensions": dims}));
    }
    super::feature::feature_edit(
        session,
        pid.as_str(),
        fid.as_str(),
        Given {
            params: Map::new(),
            placement: None,
            fields: FeatureFields {
                dimensions: Some(dims.clone()),
                ..FeatureFields::default()
            },
        },
        &Map::new(),
        expected,
        false,
    )?;
    Ok(json!({"part": pid, "changed": changed, "dimensions": dims}))
}
