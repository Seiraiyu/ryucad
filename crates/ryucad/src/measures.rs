//! Saved measurements (design 1087, ryucad 35.E): `measures/<id>.json`,
//! `measure`'s spec kept with a name and a range, worked out on request
//! against the model as it is (or at a revision), and announced as
//! `measure.changed` when their results change while someone watches.

use crate::activity::Files;
use crate::doc::annotation::check_id;
use crate::doc::id::Id;
use crate::doc::measure::{self as file, Range, Saved};
use crate::error::{Code, Error, Result};
use crate::session::Session;
use crate::units::{Field, Quantity, Unit};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A range read: each limit in SI units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Whether `quantity` is an angle (its range reads angles).
pub fn angular(quantity: &str) -> bool {
    matches!(quantity, "angle" | "supplement") || quantity.ends_with("/angle")
}

/// The answer's value at `quantity` (a pointer without its slash), in SI
/// units with its bound: `m`, `rad`, `m2` or `m3`.
pub fn si_of(answer: &Value, quantity: &str) -> Option<(f64, f64)> {
    let v = answer.pointer(&format!("/{quantity}"))?;
    for (k, b) in [
        ("m", "bound_m"),
        ("rad", "bound_rad"),
        ("m2", "bound_m2"),
        ("m3", "bound_m3"),
    ] {
        if let Some(x) = v[k].as_f64() {
            return Some((x, v[b].as_f64().unwrap_or(0.0)));
        }
    }
    None
}

/// `pass` when the whole interval `value ± bound` lies in the limits,
/// `fail` when it lies wholly outside one, else `uncertain` (reported as
/// `failed`, `reason: uncertain`: question 1616).
pub fn judge((value, bound): (f64, f64), l: &Limits) -> &'static str {
    let (lo, hi) = (value - bound, value + bound);
    if l.min.is_some_and(|m| hi < m) || l.max.is_some_and(|m| lo > m) {
        return "fail";
    }
    if l.min.is_none_or(|m| lo >= m) && l.max.is_none_or(|m| hi <= m) {
        return "pass";
    }
    "uncertain"
}

/// A range's limits, read with the project's parameters in `unit` (or as
/// angles for an angular quantity).
pub fn limits(s: &Session, range: &Range, quantity: &str, unit: Unit) -> Result<Limits> {
    let env = &s.project().env;
    let lookup = |n: &str| env.get(n);
    let field = if angular(quantity) {
        Field::Angle
    } else {
        Field::Length(unit)
    };
    let read = |v: &Option<Value>, at: &str| -> Result<Option<f64>> {
        v.as_ref()
            .map(|v| {
                Quantity::from_json_as(v, field, &lookup)
                    .map(|q| {
                        if angular(quantity) {
                            q.radians()
                        } else {
                            q.meters()
                        }
                    })
                    .map_err(|e| e.with("pointer", format!("/range/{at}")))
            })
            .transpose()
    };
    Ok(Limits {
        min: read(&range.min, "min")?,
        max: read(&range.max, "max")?,
    })
}

/// Every saved measurement in `files`, by ID: read, or why not.
pub fn read_all(files: &Files) -> BTreeMap<Id, Result<Saved>> {
    let prefix = format!("{}/", file::MEASURES);
    files
        .range(prefix.clone()..)
        .take_while(|(p, _)| p.starts_with(&prefix))
        .filter(|(p, _)| file::is_measure_path(p))
        .map(|(p, bytes)| {
            let id = p[prefix.len()..p.len() - ".json".len()].to_owned();
            let id = check_id(&id).expect("a measurement's path");
            let read = std::str::from_utf8(bytes)
                .map_err(|_| Error::new(Code::InvalidJson, format!("{p} isn't UTF-8")))
                .and_then(crate::doc::canonical::parse)
                .and_then(|v| Saved::from_json(&v))
                .and_then(|m| match m.id == id {
                    true => Ok(m),
                    false => Err(Error::new(
                        Code::InvalidDocument,
                        format!("{p} holds measurement {}", m.id),
                    )
                    .with("pointer", "/id")),
                })
                .map_err(|e| e.with("file", p));
            (id, read)
        })
        .collect()
}

/// The IDs taken.
fn taken(s: &Session) -> std::collections::BTreeSet<String> {
    read_all(&s.snapshot())
        .keys()
        .map(|id| id.to_string())
        .collect()
}

/// One saved measurement, guarded by `expect` (its file's BLAKE3).
pub fn one(s: &Session, id: &str, expect: Option<&str>) -> Result<Saved> {
    let id = check_id(id).map_err(|_| file::not_found(id))?;
    let rel = file::rel(&id);
    let files = s.snapshot();
    let bytes = files
        .get(&rel)
        .ok_or_else(|| file::not_found(id.as_str()))?;
    if let Some(e) = expect
        && crate::annotation::hash(bytes) != e
    {
        return Err(Error::new(
            Code::Conflict,
            format!("measurement {id} changed since you read it; read it again and retry"),
        )
        .with("measure", id.as_str())
        .with("expected", e)
        .with("actual", crate::annotation::hash(bytes)));
    }
    read_all(&files).remove(&id).expect("listed")
}

/// `measure`'s arguments from a spec: at `rev`, shown to nobody.
fn args_of(spec: &Value, rev: Option<&str>) -> Result<crate::proto::MeasureArgs> {
    let mut a: crate::proto::MeasureArgs = serde_json::from_value(spec.clone()).map_err(|e| {
        Error::new(Code::InvalidParam, format!("a measurement's spec: {e}")).with("spec", spec)
    })?;
    a.rev = rev.map(str::to_owned);
    a.show = false;
    a.preview = false;
    Ok(a)
}

/// A saved measurement as listings give it: the file's fields (without
/// kind and format), its answer now, the range's quantity's value, and
/// its status: `pass`, `fail` or `failed` against a range, `measured`
/// without one, `outdated` when a pick no longer resolves.
pub fn entry(s: &mut Session, m: &Saved, rev: Option<&str>) -> Value {
    let mut v = m.to_json();
    if let Some(o) = v.as_object_mut() {
        o.remove("kind");
        o.remove("format");
    }
    let answer = args_of(&m.spec, rev).and_then(|a| crate::measure::run(s, &a, None));
    match answer {
        Err(e) => {
            let failed = e.code == Code::MeasureFailed;
            v["status"] = json!(if failed { "failed" } else { "outdated" });
            v["answer"] = Value::Null;
            v["error"] =
                json!({"code": e.code, "message": e.message, "reason": e.details["reason"]});
        }
        Ok(a) => {
            v["value"] = a
                .pointer(&format!("/{}", m.quantity()))
                .cloned()
                .unwrap_or(Value::Null);
            let status = match &m.range {
                None => "measured",
                Some(r) => {
                    let unit = s.project().manifest.default_unit;
                    match (limits(s, r, m.quantity(), unit), si_of(&a, m.quantity())) {
                        (Ok(l), Some(x)) => match judge(x, &l) {
                            "uncertain" => {
                                v["error"] = json!({"code": "measure_failed", "reason": "uncertain",
                                    "message": "its bound straddles a limit of the range"});
                                "failed"
                            }
                            j => j,
                        },
                        (Err(e), _) => {
                            v["error"] = json!({"code": e.code, "message": e.message});
                            "failed"
                        }
                        (_, None) => {
                            v["error"] = json!({"code": "invalid_param", "reason": "quantity",
                                "message": format!("the answer has no {}", m.quantity())});
                            "failed"
                        }
                    }
                }
            };
            v["status"] = json!(status);
            v["answer"] = a;
        }
    }
    v
}

/// `measure.save`: `spec` (or, with none, what the caller shows), run now
/// and kept with `name`, `range` and `quantity`.
pub fn save(
    s: &mut Session,
    shown: Option<Value>,
    spec: Option<Value>,
    name: Option<String>,
    range: Option<Value>,
    quantity: Option<String>,
    by: crate::doc::annotation::By,
) -> Result<Value> {
    let spec = spec.or(shown).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            "give a spec, or show a measurement first (measure --show)",
        )
    })?;
    // It must measure now, and name a part.
    let answer = crate::measure::run(s, &args_of(&spec, None)?, None)?;
    let spec = answer["spec"].clone();
    let part = spec["picks"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|p| {
            p.as_str()
                .or_else(|| p["ref"].as_str())
                .or_else(|| p["intersection"][0].as_str())
        })
        .and_then(|r| r.split('/').next())
        .map(str::to_owned)
        .ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                "a saved measurement needs a pick that names an entity",
            )
            .with("reason", "picks")
        })?;
    let taken = taken(s);
    let id = crate::annotation::new_id(|t| taken.contains(t))?;
    let m = Saved {
        name: name.unwrap_or_else(|| format!("Measure {id}")),
        id,
        by,
        at: crate::annotation::now(),
        part,
        spec,
        range: range.map(|r| range_of(&r)).transpose()?,
        quantity,
    };
    written(s, &m)
}

fn range_of(r: &Value) -> Result<Range> {
    let probe = json!({"kind": file::KIND, "format": 1, "id": "aaaaaaaaaa", "name": "", "by": {"participant": "x", "kind": "agent"},
                       "at": "2026-01-01T00:00:00Z", "part": "p", "spec": {"picks": []}, "range": r});
    Saved::from_json(&probe).map(|m| m.range.expect("a range"))
}

/// Writes `m` through the session and answers its entry; a range that
/// doesn't read is refused before anything is written.
fn written(s: &mut Session, m: &Saved) -> Result<Value> {
    Saved::from_json(&m.to_json())?;
    if let Some(r) = &m.range {
        let unit = s.project().manifest.default_unit;
        limits(s, r, m.quantity(), unit)?;
    }
    let path = file::path(s.root(), &m.id);
    s.write_json(&path, &m.to_json())?;
    s.reload()?;
    Ok(json!({"measure": entry(s, m, None)}))
}

/// `measure.get`: one, worked out now or at `rev`.
pub fn get(s: &mut Session, id: &str, rev: Option<&str>) -> Result<Value> {
    let m = one(s, id, None)?;
    Ok(json!({"measure": entry(s, &m, rev)}))
}

/// `measure.list`: every one, by ID, each worked out; a file that doesn't
/// read is listed with its error.
pub fn list(s: &mut Session, rev: Option<&str>) -> Result<Value> {
    let all = read_all(&s.snapshot());
    let mut out = Vec::new();
    for (id, m) in all {
        out.push(match m {
            Ok(m) => entry(s, &m, rev),
            Err(e) => json!({"id": id.as_str(), "error": {"code": e.code, "message": e.message}}),
        });
    }
    Ok(json!({"measures": out}))
}

/// `measure.edit`: its name, its range merged in (a limit given replaces
/// that limit, one given `null` removes it, `Some(None)` removes the
/// range) and its quantity, guarded by `expect`.
pub fn edit(
    s: &mut Session,
    id: &str,
    name: Option<String>,
    range: Option<Option<Value>>,
    quantity: Option<Option<String>>,
    expect: Option<&str>,
) -> Result<Value> {
    let mut m = one(s, id, expect)?;
    if let Some(n) = name {
        m.name = n;
    }
    if let Some(r) = range {
        m.range = match r {
            None => None,
            // Merged into the range as it is (#1312's review): a limit
            // given replaces that limit, `null` removes it.
            Some(Value::Object(patch)) => {
                let mut now = m.range.clone().unwrap_or(Range {
                    min: None,
                    max: None,
                });
                for (k, v) in &patch {
                    let slot = match k.as_str() {
                        "min" => &mut now.min,
                        "max" => &mut now.max,
                        _ => {
                            return Err(Error::new(
                                Code::InvalidParam,
                                format!("a range has a min and a max, not {k}"),
                            )
                            .with("param", "range")
                            .with("pointer", format!("/range/{k}")));
                        }
                    };
                    *slot = (!v.is_null()).then(|| v.clone());
                }
                (now.min.is_some() || now.max.is_some()).then_some(now)
            }
            Some(other) => Some(range_of(&other)?),
        };
    }
    if let Some(q) = quantity {
        m.quantity = q;
    }
    written(s, &m)
}

/// `measure.delete`, guarded by `expect`.
pub fn delete(s: &mut Session, id: &str, expect: Option<&str>) -> Result<Value> {
    let m = one(s, id, expect)?;
    let path = file::path(s.root(), &m.id);
    s.remove_file(&path)?;
    s.reload()?;
    Ok(json!({"deleted": m.id.as_str()}))
}

/// Saved measurement `id` as a dimension of view `view` of drawing
/// `drawing` (design 1087): one of the kinds drawings have, with view-
/// relative references, a copy rather than a link. `invalid_param` with
/// `reason` when no kind draws it: `picks` (free or snap points), `part`
/// (another part's entities), `mode` (max, clearance, along), `projected`
/// (a direction that is neither of the view's image axes).
pub fn dimension(
    s: &mut Session,
    part: &crate::doc::id::Id,
    drawing: &crate::doc::id::Id,
    view: &str,
    id: &str,
) -> Result<Value> {
    let m = one(s, id, None)?;
    let refuse = |reason: &str, why: String| {
        Error::new(Code::InvalidParam, why)
            .with("reason", reason)
            .with("measure", id)
    };
    let picks = m.spec["picks"].as_array().cloned().unwrap_or_default();
    let prefix = format!("{part}/");
    let mut refs = Vec::new();
    for p in &picks {
        let r = p.as_str().ok_or_else(|| {
            refuse(
                "picks",
                "a dimension needs entities: free and snap points have no dimension".into(),
            )
        })?;
        let local = r.strip_prefix(&prefix).ok_or_else(|| {
            refuse(
                "part",
                format!("{r} isn't an entity of {part}, which the drawing draws"),
            )
        })?;
        refs.push(local.to_owned());
    }
    let answer = crate::measure::run(s, &args_of(&m.spec, None)?, None)?;
    let mode = m.spec["mode"].as_str().unwrap_or("auto");
    let rule = answer["rule"].as_str().unwrap_or("");
    let offset = "10 mm";
    Ok(match (refs.as_slice(), mode, m.quantity()) {
        ([of], "auto", q) if matches!(rule, "circle" | "cylinder") => {
            let ty = if q == "radius" { "radius" } else { "diameter" };
            json!({"type": ty, "view": view, "of": of})
        }
        ([a, b], _, "angle" | "supplement") => {
            json!({"type": "angular", "view": view, "a": a, "b": b})
        }
        ([a, b], "auto" | "min" | "centre" | "min_arc" | "max_arc", _) => {
            json!({"type": "linear", "view": view, "a": a, "b": b, "along": "aligned", "offset": offset})
        }
        ([a, b], "projected", _) => {
            let d: Vec<f64> = answer["along"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .collect();
            let (x, y) = crate::drawing::view_axes(s, part, drawing, view)?;
            let dot = |u: [f64; 3]| d.iter().zip(u).map(|(a, b)| a * b).sum::<f64>().abs();
            let along = if dot(x) >= 1.0 - 1e-9 {
                "horizontal"
            } else if dot(y) >= 1.0 - 1e-9 {
                "vertical"
            } else {
                return Err(refuse(
                    "projected",
                    "its direction is neither of the view's axes".into(),
                ));
            };
            json!({"type": "linear", "view": view, "a": a, "b": b, "along": along, "offset": offset})
        }
        _ => {
            return Err(refuse(
                "mode",
                format!("no dimension draws {mode} with {} picks", refs.len()),
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, with_part};
    use serde_json::json;

    fn boxed() -> (tempfile::TempDir, Session, String, String) {
        let (dir, mut s) = with_part();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b",
            "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p"})).unwrap()["bodies"][0].clone();
        let big: Vec<String> = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
            .filter(|f| {
                let v = call(&mut s, "measure", json!({"entities": [f]})).unwrap();
                (v["area"]["m2"].as_f64().unwrap() - 6e-6).abs() < 1e-12
            })
            .collect();
        (dir, s, big[0].clone(), big[1].clone())
    }

    /// #1312's review: a limit given alone keeps the other; `null`
    /// removes one; a range left with none is gone.
    #[test]
    fn a_limit_given_alone_keeps_the_other() {
        let (_dir, mut s, a, b) = boxed();
        let r = save(
            &mut s,
            None,
            Some(json!({"picks": [a, b]})),
            None,
            Some(json!({"min": "0.5 mm", "max": "1.5 mm"})),
            None,
            crate::doc::annotation::By::agent("agent"),
        )
        .unwrap();
        let id = r["measure"]["id"].as_str().unwrap().to_owned();
        let r = edit(
            &mut s,
            &id,
            None,
            Some(Some(json!({"max": "0.8 mm"}))),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            r["measure"]["range"],
            json!({"min": "0.5 mm", "max": "0.8 mm"})
        );
        assert_eq!(r["measure"]["status"], "fail");
        let r = edit(
            &mut s,
            &id,
            None,
            Some(Some(json!({"max": null}))),
            None,
            None,
        )
        .unwrap();
        assert_eq!(r["measure"]["range"], json!({"min": "0.5 mm"}));
        let r = edit(
            &mut s,
            &id,
            None,
            Some(Some(json!({"min": null}))),
            None,
            None,
        )
        .unwrap();
        assert!(r["measure"]["range"].is_null(), "{r}");
        assert_eq!(r["measure"]["status"], "measured");
        let e = edit(
            &mut s,
            &id,
            None,
            Some(Some(json!({"middle": "1 mm"}))),
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_saved_measurement_is_worked_out_against_its_range() {
        let (_dir, mut s, a, b) = boxed();
        let spec = json!({"picks": [a, b]});
        let r = save(
            &mut s,
            None,
            Some(spec.clone()),
            Some("Wall".into()),
            Some(json!({"min": "0.5 mm", "max": "1.5 mm"})),
            None,
            crate::doc::annotation::By::agent("agent"),
        )
        .unwrap();
        let id = r["measure"]["id"].as_str().unwrap().to_owned();
        assert_eq!(r["measure"]["status"], "pass", "{r}");
        assert_eq!(r["measure"]["part"], "p");
        assert_eq!(r["measure"]["value"]["value"], "1 mm");
        assert!(s.root().join(format!("measures/{id}.json")).exists());
        // Out of range once the box grows.
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "b", "params": {"x": 2}}),
        )
        .unwrap();
        let g = get(&mut s, &id, None).unwrap();
        assert_eq!(g["measure"]["status"], "fail", "{g}");
        // A pick that no longer resolves is outdated, not an error.
        call(&mut s, "feature.delete", json!({"part": "p", "id": "b"})).unwrap();
        let l = list(&mut s, None).unwrap();
        let m = &l["measures"][0];
        assert_eq!(
            (m["status"].as_str(), m["answer"].is_null()),
            (Some("outdated"), true),
            "{l}"
        );
        assert!(m["error"]["code"].is_string());
        assert_eq!(
            get(&mut s, "zzzzzzzzzz", None).unwrap_err().code,
            Code::MeasureNotFound
        );
        // A spec that doesn't measure isn't saved.
        let e = save(
            &mut s,
            None,
            Some(json!({"picks": ["p/nothing/1"]})),
            None,
            None,
            None,
            crate::doc::annotation::By::agent("agent"),
        )
        .unwrap_err();
        assert_ne!(e.code, Code::MeasureNotFound);
    }

    #[test]
    fn a_value_passes_only_when_its_whole_bound_is_in_range() {
        let lim = |lo: Option<f64>, hi: Option<f64>| Limits { min: lo, max: hi };
        assert_eq!(judge((0.002, 0.0), &lim(Some(0.001), Some(0.003))), "pass");
        assert_eq!(judge((0.004, 0.0), &lim(Some(0.001), Some(0.003))), "fail");
        assert_eq!(judge((0.0005, 0.0), &lim(Some(0.001), None)), "fail");
        // The bound straddles a limit: neither pass nor fail.
        assert_eq!(judge((0.003, 1e-6), &lim(None, Some(0.003))), "uncertain");
        assert_eq!(judge((0.0029, 1e-6), &lim(None, Some(0.003))), "pass");
    }

    #[test]
    fn the_quantity_is_read_from_the_answer_by_pointer() {
        let a = json!({"distance": {"value": "2 mm", "m": 0.002, "exact": true},
                       "angle": {"value": "90 deg", "rad": core::f64::consts::FRAC_PI_2, "exact": true},
                       "components": {"dx": {"value": "1 mm", "m": 0.001, "bound_m": 1e-9}}});
        assert_eq!(si_of(&a, "distance"), Some((0.002, 0.0)));
        assert_eq!(si_of(&a, "components/dx"), Some((0.001, 1e-9)));
        assert_eq!(
            si_of(&a, "angle").map(|v| v.0),
            Some(core::f64::consts::FRAC_PI_2)
        );
        assert_eq!(si_of(&a, "diameter"), None);
        assert!(angular("angle") && angular("supplement") && !angular("components/dx"));
    }
    #[test]
    fn edits_and_deletes_are_guarded_by_the_files_hash() {
        let (_dir, mut s, a, b) = boxed();
        let by = crate::doc::annotation::By::agent("agent");
        let r = save(
            &mut s,
            None,
            Some(json!({"picks": [a, b]})),
            None,
            None,
            None,
            by.clone(),
        )
        .unwrap();
        let id = r["measure"]["id"].as_str().unwrap().to_owned();
        let bytes = std::fs::read(s.root().join(format!("measures/{id}.json"))).unwrap();
        let hash = crate::annotation::hash(&bytes);
        let e = edit(&mut s, &id, Some("x".into()), None, None, Some("0000")).unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        let r = edit(
            &mut s,
            &id,
            Some("Wall".into()),
            Some(Some(json!({"max": "0.5 mm"}))),
            None,
            Some(&hash),
        )
        .unwrap();
        assert_eq!(
            (
                r["measure"]["name"].as_str(),
                r["measure"]["status"].as_str()
            ),
            (Some("Wall"), Some("fail"))
        );
        // The range cleared: measured again.
        let r = edit(&mut s, &id, None, Some(None), None, None).unwrap();
        assert_eq!(r["measure"]["status"], "measured");
        // A range that doesn't read changes nothing.
        let e = edit(
            &mut s,
            &id,
            None,
            Some(Some(json!({"max": "five"}))),
            None,
            None,
        )
        .unwrap_err();
        assert_ne!(e.code, Code::Conflict);
        assert_eq!(delete(&mut s, &id, None).unwrap(), json!({"deleted": id}));
        assert_eq!(
            delete(&mut s, &id, None).unwrap_err().code,
            Code::MeasureNotFound
        );
    }

    /// The box's two faces square to x, as `measure`'s shapes say.
    fn x_faces(s: &mut Session) -> Vec<String> {
        let body = call(s, "inspect", json!({"part": "p"})).unwrap()["bodies"][0].clone();
        body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
            .filter(|f| {
                let v = call(s, "measure", json!({"entities": [f]})).unwrap();
                v["shape"]["normal"][0]
                    .as_f64()
                    .is_some_and(|x| x.abs() > 0.5)
            })
            .collect()
    }

    #[test]
    fn a_saved_measurement_becomes_a_dimension_of_the_kinds_drawings_have() {
        let views =
            json!({"v1": {"type": "base", "sheet": "s1", "orient": "front", "scale": "1:1"}});
        let (dir, mut s) = crate::drawing::tests::drawn(40.0, 20.0, 10.0, views);
        let (part, drawing) = (
            crate::doc::id::Id::parse("p", "part").unwrap(),
            crate::doc::id::Id::parse("d", "drawing").unwrap(),
        );
        let by = crate::doc::annotation::By::agent("agent");
        let faces = x_faces(&mut s);
        assert_eq!(faces.len(), 2);
        let auto = save(
            &mut s,
            None,
            Some(json!({"picks": faces})),
            None,
            None,
            None,
            by.clone(),
        )
        .unwrap();
        let auto_id = auto["measure"]["id"].as_str().unwrap().to_owned();
        let d = dimension(&mut s, &part, &drawing, "v1", &auto_id).unwrap();
        assert_eq!(
            (d["type"].as_str(), d["along"].as_str()),
            (Some("linear"), Some("aligned")),
            "{d}"
        );
        assert!(
            d["a"].as_str().unwrap().starts_with("b/"),
            "view-relative: {d}"
        );
        let along_x = save(
            &mut s,
            None,
            Some(json!({"picks": faces, "mode": "projected", "onto": "x"})),
            None,
            None,
            None,
            by.clone(),
        )
        .unwrap();
        let d = dimension(
            &mut s,
            &part,
            &drawing,
            "v1",
            along_x["measure"]["id"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(d["along"], "horizontal", "{d}");
        let max = save(
            &mut s,
            None,
            Some(json!({"picks": faces, "mode": "max"})),
            None,
            None,
            None,
            by,
        )
        .unwrap();
        let e = dimension(
            &mut s,
            &part,
            &drawing,
            "v1",
            max["measure"]["id"].as_str().unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["reason"].as_str()),
            (Code::InvalidParam, Some("mode"))
        );
        // Through drawing.edit: an ordinary dimension in the file, a copy.
        call(&mut s, "drawing.edit", json!({"part": "p", "drawing": "d",
            "ops": [{"op": "add", "kind": "annotation", "value": {"measure": auto_id, "view": "v1"}}]})).unwrap();
        let file = std::fs::read_to_string(dir.path().join("parts/p/drawings/d.json")).unwrap();
        assert!(file.contains("\"linear\""), "{file}");
        assert!(!file.contains("measure"), "a copy, not a link: {file}");
    }
}
