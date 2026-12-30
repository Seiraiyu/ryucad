//! Three-way merges of ryucad's files, value by value, so that Git's line
//! merge never splices two people's JSON together. Each file is walked in
//! base, ours and theirs at once, by key: a key one side changed takes that
//! side, a key both changed alike takes it, and a key changed differently
//! is a conflict. "Changed" includes added and removed. Which keys there
//! are depends on the file's kind; see [`merge`].
//!
//! What can't be merged stays in the file as a conflict record: ours' value
//! in place at each conflict, and every conflict listed under a top-level
//! `conflicts` key by JSON pointer. The file is still canonical JSON, so
//! everything that reads ryucad's files can report on it; loading refuses
//! it (`merge_conflict`) until it is resolved.
//!
//! Nothing here knows of Git, other files or the kernel: the merge of three
//! given files is the same bytes on every platform.

use crate::doc::project::CONFLICTS;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub use ryu_git::value::{
    Conflict, Kind, Merged, Outcome, Walk, escape, place, record, text, unescape,
};
use ryu_git::value::{Rules, child};

/// What ryucad merges as one value wherever it sits: a reference and a
/// connector.
fn kept_whole(v: &Value) -> bool {
    is_reference(v) || is_connector(v)
}

fn no_atom(_: &str) -> bool {
    false
}

/// A walk with ryucad's rules: `atom`'s pointers, and references and
/// connectors anywhere, one value each.
pub(crate) fn walk(atom: Option<fn(&str) -> bool>) -> Walk {
    Walk::new(Rules {
        atom: atom.unwrap_or(no_atom),
        whole: kept_whole,
    })
}

/// A part's feature list, merged by identity ([`ryu_git::value::order`]
/// at `/features`).
pub fn order(walk: &mut Walk, base: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    ryu_git::value::order(walk, "/features", base, ours, theirs)
}

/// A reference to another feature's face, edge or vertex, or a
/// geometric reference to a whole feature (`{feature}`) or a sketch's
/// entity (`{feature, entity}`): one value, never merged field by field.
fn is_reference(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        o.get("feature").is_some_and(Value::is_string)
            && match o.len() {
                1 => true,
                2 => o.contains_key("name") || o.contains_key("entity"),
                3 => o.contains_key("name") && o.contains_key("solid"),
                _ => false,
            }
    })
}

/// Whether `v` is a mate's or an instance pattern's connector, which
/// merges as one value: `{instance, at, offset?}`.
pub fn is_connector(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|o| o.get("instance").is_some_and(Value::is_array) && o.contains_key("at"))
}

/// A manifest's dependency is one value: its name, URL and folder go
/// together.
fn manifest_atom(at: &str) -> bool {
    let seg: Vec<&str> = at.split('/').collect();
    matches!(seg.as_slice(), ["", "dependencies", _])
}

/// The newest format of each file kind this build reads; kinds it doesn't
/// model (ryupdm's) are merged by the generic rule at any format.
pub fn newest(kind: &str) -> Option<u64> {
    use crate::doc::files::{
        FEATURE_FORMAT, FEATURE_KIND, FORMAT, MANIFEST_FORMAT, PARAMETERS_KIND, PART_FORMAT,
        PART_KIND, PROJECT_KIND,
    };
    match kind {
        PROJECT_KIND => Some(MANIFEST_FORMAT),
        PART_KIND => Some(PART_FORMAT),
        PARAMETERS_KIND => Some(FORMAT),
        FEATURE_KIND => Some(FEATURE_FORMAT),
        crate::doc::materials::KIND => Some(crate::doc::materials::FORMAT),
        crate::doc::hole_standards::KIND => Some(crate::doc::hole_standards::FORMAT),
        crate::doc::components::KIND => Some(crate::doc::components::FORMAT),
        crate::doc::views::KIND => Some(crate::doc::views::FORMAT),
        crate::doc::appearance::KIND => Some(crate::doc::appearance::FORMAT),
        crate::doc::manufacture::KIND => Some(crate::doc::manufacture::FORMAT),
        crate::doc::lock::KIND => Some(crate::doc::lock::FORMAT),
        crate::doc::explode::KIND => Some(crate::doc::explode::FORMAT),
        crate::doc::motion::KIND => Some(crate::doc::motion::FORMAT),
        crate::doc::annotation::KIND => Some(crate::doc::annotation::FORMAT),
        crate::doc::measure::KIND => Some(crate::doc::measure::FORMAT),
        crate::doc::drawing::KIND => Some(crate::doc::drawing::FORMAT),
        crate::doc::drawing_template::KIND => Some(crate::doc::drawing_template::FORMAT),
        _ => None,
    }
}

/// `v` without its `format`, the one key the merge doesn't walk.
fn unformatted(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("format");
    }
    v
}

/// Merges three versions of one file of a kind ryucad writes: `base` is
/// `None` when both sides added it. All three are JSON objects of one kind.
///
/// - A feature whose `type` changes on either side is one value; a sketch
///   merges per entity and constraint (see [`sketch`]); any other feature
///   per JSON pointer to each leaf, a reference being one value.
/// - A part's `features` list merges as an ordered list (see [`order`]).
/// - Release and obsolete records are one value each: two different
///   records at one path are one conflict.
/// - A manifest's dependency and a lock's label are one value each, so
///   two branches locking one label at different commits conflict at
///   `/projects/<ID>/labels/<part>~1<label>`.
/// - Every other kind, and every key not named above, merges per key, an
///   array being one value.
///
/// The result is written at the lowest format that holds it, so merging
/// never churns formats.
pub fn merge(base: Option<&Value>, ours: &Value, theirs: &Value) -> Merged {
    let kind = ours["kind"].as_str().unwrap_or_default().to_owned();
    let (b, o, t) = (
        base.map(unformatted),
        unformatted(ours),
        unformatted(theirs),
    );
    let mut walk = walk(match kind.as_str() {
        crate::doc::files::PROJECT_KIND => Some(manifest_atom as fn(&str) -> bool),
        crate::doc::lock::KIND => Some(ryupdm::git::lock_atom),
        crate::doc::annotation::KIND => Some(annotation_atom),
        crate::doc::measure::KIND => Some(measure_atom),
        crate::doc::drawing::KIND => Some(drawing_atom),
        crate::doc::files::FEATURE_KIND => Some(feature_atom),
        _ => None,
    });
    let mut value = match kind.as_str() {
        k if ryupdm::git::whole(k) => walk.whole(b.as_ref(), &o, &t),
        crate::doc::files::FEATURE_KIND => feature(&mut walk, b.as_ref(), &o, &t),
        crate::doc::files::PART_KIND => part(&mut walk, b.as_ref(), &o, &t),
        crate::doc::annotation::KIND => annotation(&mut walk, b.as_ref(), &o, &t),
        crate::doc::drawing::KIND => drawing(&mut walk, b.as_ref(), &o, &t),
        _ => walk.value("", b.as_ref(), Some(&o), Some(&t)).unwrap_or(o),
    };
    let format = match kind.as_str() {
        crate::doc::files::FEATURE_KIND => json!(crate::doc::files::feature_format(&value)),
        crate::doc::files::PROJECT_KIND => json!(crate::doc::files::manifest_format(&value)),
        crate::doc::files::PART_KIND => json!(crate::doc::files::part_format(&value)),
        crate::doc::appearance::KIND => json!(crate::doc::appearance::format_of(&value)),
        crate::doc::hole_standards::KIND => json!(crate::doc::hole_standards::format_of(&value)),
        crate::doc::manufacture::KIND => json!(crate::doc::manufacture::format_of(&value)),
        _ => {
            let f = |v: &Value| v["format"].as_u64().unwrap_or(1);
            json!(f(ours).max(f(theirs)))
        }
    };
    if let Some(m) = value.as_object_mut() {
        m.insert("format".to_owned(), format);
    }
    // A whole file's sides are whole files, formats and all.
    if let Some(c) = walk.conflicts.get_mut("") {
        c.base = base.cloned();
        c.ours = Some(ours.clone());
        c.theirs = Some(theirs.clone());
    }
    Merged {
        value,
        conflicts: walk.conflicts,
    }
}

/// A feature file: one value when its type changes (or both sides added
/// it differently), or a datum's construction (`by`) does, a sketch per
/// member, a split's plane and flip and a draft's hinge one value each,
/// an instance pattern's places one value and its form the whole file,
/// a coordinate system's turns one value, else per key.
fn feature(walk: &mut Walk, base: Option<&Value>, ours: &Value, theirs: &Value) -> Value {
    let ty = |v: &Value| (v.get("type").cloned(), v.get("by").cloned());
    let same_type = match base {
        Some(b) => ty(b) == ty(ours) && ty(b) == ty(theirs),
        None => false,
    };
    match base {
        Some(b) if same_type && ty(b).0 == Some(json!("sketch")) => sketch(walk, b, ours, theirs),
        Some(b) if same_type && ty(b).0 == Some(json!("instance")) => {
            instance(walk, b, ours, theirs)
        }
        Some(b) if same_type && ty(b).0 == Some(json!("split")) => {
            paired(walk, b, ours, theirs, &["plane", "tool", "flip"], true)
        }
        // An insert's pin and its placement are one value each (design
        // 521); a delete's solids are one value, an array.
        Some(b) if same_type && ty(b).0 == Some(json!("insert")) => {
            insert_feature(walk, b, ours, theirs)
        }
        Some(b) if same_type && ty(b).0 == Some(json!("import")) => {
            import_feature(walk, b, ours, theirs)
        }
        Some(b) if same_type && ty(b).0 == Some(json!("draft")) => paired(
            walk,
            b,
            ours,
            theirs,
            &["neutral", "parting", "pull", "reverse"],
            false,
        ),
        // A planar face's profile is one value, as a sweep's is.
        Some(b)
            if same_type
                && matches!(
                    ty(b).0.as_ref().and_then(Value::as_str),
                    Some("sweep" | "planar")
                ) =>
        {
            sweep(walk, b, ours, theirs)
        }
        Some(b) if same_type && ty(b).0 == Some(json!("thicken")) => thicken(walk, b, ours, theirs),
        // A hole's thread is one value (its size and pitch go together),
        // and so are its fastener, its fit, its tolerance, its near
        // chamfer and its far side.
        Some(b) if same_type && ty(b).0 == Some(json!("hole")) => atomic(
            walk,
            b,
            ours,
            theirs,
            &["thread", "fastener", "fit", "tolerance", "near", "far"],
        ),
        // A form's ramp is one value: its angle and its run are one
        // choice (ryucad 42.B); a bead's ends and an offset's open_along
        // are one value each (ryucad 45.A).
        Some(b) if same_type && ty(b).0 == Some(json!("form")) => {
            atomic(walk, b, ours, theirs, &["ramp", "ends", "open_along"])
        }
        // A cosmetic thread's thread is one value, as a hole's is, and so is
        // its start.
        Some(b) if same_type && ty(b).0 == Some(json!("cosmetic_thread")) => {
            atomic(walk, b, ours, theirs, &["thread", "from"])
        }
        Some(b)
            if same_type
                && matches!(
                    ty(b).0.as_ref().and_then(Value::as_str),
                    Some("base_flange" | "flange" | "unfold" | "refold")
                ) =>
        {
            sheet_metal(walk, b, ours, theirs)
        }
        // An instance pattern's places are one value; a change of form
        // takes the whole file (design 521).
        Some(b) if same_type && ty(b).0 == Some(json!("instance_pattern")) => {
            let form = |v: &Value| v.get("form").cloned();
            if form(b) == form(ours) && form(b) == form(theirs) {
                atomic(walk, b, ours, theirs, &["on"])
            } else {
                walk.whole(Some(b), ours, theirs)
            }
        }
        // A coordinate system's turns are one value: their order is their
        // meaning (ryucad 46.C).
        Some(b) if same_type && ty(b).0 == Some(json!("coordinate_system")) => {
            atomic(walk, b, ours, theirs, &["rotate"])
        }
        // A field's tree merges node by node, each node's tag one value
        // (ryufield 1.B).
        Some(b) if same_type && ty(b).0 == Some(json!("field")) => {
            field_feature(walk, b, ours, theirs)
        }
        Some(b) if same_type => walk
            .value("", Some(b), Some(ours), Some(theirs))
            .unwrap_or_else(|| ours.clone()),
        _ => walk.whole(base, ours, theirs),
    }
}

/// A mate's limit on one value is one value: its min and max go
/// together, so two sides changing different bounds of one range
/// conflict.
fn feature_atom(at: &str) -> bool {
    let seg: Vec<&str> = at.split('/').collect();
    // A hole's place is one value (ryucad 28.C): its fields mean nothing
    // apart.
    matches!(
        seg.as_slice(),
        ["", "limits", "angle" | "distance"] | ["", "places", _]
    )
}

/// A drawing view's `orient` and `rev` are one value each: a standard
/// view's name and a face to look normal to are two shapes of one choice.
/// So are a section's `cut` (a plane, its offset, or the points it runs
/// through) and a detail's `centre`, and a section's `unsectioned` is one
/// list.
fn drawing_atom(at: &str) -> bool {
    let seg: Vec<&str> = at.split('/').collect();
    matches!(
        seg.as_slice(),
        [
            "",
            "views",
            _,
            "orient" | "rev" | "cut" | "centre" | "unsectioned"
        ] | [
            "",
            "annotations",
            _,
            "tolerance" | "rows" | "columns" | "at"
        ]
    )
}

/// A drawing: per member and field (a position, a list, a reference one
/// value), but a view whose `type` changes on either side while the other
/// changes it too, or that both sides added differently, is one value: its
/// fields mean other things.
fn drawing(walk: &mut Walk, base: Option<&Value>, ours: &Value, theirs: &Value) -> Value {
    let Some(base) = base else {
        return walk.whole(None, ours, theirs);
    };
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["views", "annotations"]);
    // Views and annotations by member: one retyped on either side, or
    // added by both differently, is one value.
    for group in ["views", "annotations"] {
        let members = |m: &Map<String, Value>| obj(m.get(group).unwrap_or(&Value::Null));
        let (bv, ov, tv) = (members(&b), members(&o), members(&t));
        let keys: BTreeSet<&String> = bv.keys().chain(ov.keys()).chain(tv.keys()).collect();
        let mut merged = Map::new();
        for k in keys {
            let at = format!("/{group}/{k}");
            let (bk, ok, tk) = (bv.get(k), ov.get(k), tv.get(k));
            let ty = |v: Option<&Value>| v.and_then(|v| v.get("type")).cloned();
            let retyped = match (bk, ok, tk) {
                // Retyped on one side and left alone on the other takes
                // the side that changed, as any value does.
                (Some(_), Some(_), Some(_)) => {
                    (ty(bk) != ty(ok) || ty(bk) != ty(tk)) && ok != bk && tk != bk && ok != tk
                }
                (None, Some(_), Some(_)) => ok != tk,
                _ => false,
            };
            let v = if retyped {
                let kind = if bk.is_none() {
                    Kind::IdCollision
                } else {
                    Kind::Value
                };
                walk.conflict(&at, kind, bk, ok, tk)
            } else {
                walk.value(&at, bk, ok, tk)
            };
            if let Some(v) = v {
                merged.insert(k.clone(), v);
            }
        }
        // Annotations are written only when there are some.
        if group == "views" || !merged.is_empty() {
            out.insert(group.to_owned(), Value::Object(merged));
        }
    }
    Value::Object(out)
}

/// A saved measurement (35.E) merges per key, each key one value: its
/// `spec` changed differently on both sides is one conflict at `/spec`.
fn measure_atom(at: &str) -> bool {
    at.matches('/').count() == 1
}

/// An annotation's `by`, `view`, `change`, pins and marks are one value
/// each: only an annotation's author edits its marks, so two sides
/// changing them is one person on two branches (design 423).
fn annotation_atom(at: &str) -> bool {
    matches!(at, "/by" | "/view" | "/change" | "/marks")
}

/// An annotation: per key, but its status, claim and resolution go
/// together (changed differently on both sides they are one conflict at
/// `/status`), and replies merge per reply, theirs' new reply under an ID
/// ours took (both number one past the largest) given the next free one.
/// A mark's `type` and `confirm` are one value each, and its trail is the
/// union of both sides' steps.
fn annotation(walk: &mut Walk, base: Option<&Value>, ours: &Value, theirs: &Value) -> Value {
    let Some(base) = base else {
        return walk.whole(None, ours, theirs);
    };
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let together = ["status", "claimed_by", "resolution"];
    let mut out = walk.object(
        "",
        &b,
        &o,
        &t,
        &["status", "claimed_by", "resolution", "replies", "trail"],
    );
    let state = |m: &Map<String, Value>| -> Value {
        json!(together.map(|k| m.get(k).cloned().unwrap_or(Value::Null)))
    };
    let (sb, so, st) = (state(&b), state(&o), state(&t));
    let chosen = if so == st || st == sb {
        so.clone()
    } else if so == sb {
        st.clone()
    } else {
        walk.conflict(
            "/status",
            Kind::Value,
            b.get("status"),
            o.get("status"),
            t.get("status"),
        );
        so.clone()
    };
    for (i, k) in together.iter().enumerate() {
        out.insert((*k).to_owned(), chosen[i].clone());
    }
    let replies = |m: &Map<String, Value>| {
        m.get("replies")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let (rb, ro, rt) = (replies(&b), replies(&o), replies(&t));
    let mut merged = Map::new();
    let mut theirs_new = Vec::new();
    let keys: BTreeSet<&String> = rb.keys().chain(ro.keys()).chain(rt.keys()).collect();
    for k in keys {
        let at = format!("/replies/{}", k.replace('~', "~0").replace('/', "~1"));
        match (rb.get(k), ro.get(k), rt.get(k)) {
            (None, Some(x), Some(y)) if x != y => {
                merged.insert(k.clone(), x.clone());
                theirs_new.push(y.clone());
            }
            (None, None, Some(y)) => {
                merged.insert(k.clone(), y.clone());
            }
            (bv, ov, tv) => {
                if let Some(v) = walk.value(&at, bv, ov, tv) {
                    merged.insert(k.clone(), v);
                }
            }
        }
    }
    for y in theirs_new {
        let n = merged
            .keys()
            .filter_map(|k| k.strip_prefix('r')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        merged.insert(format!("r{}", n + 1), y);
    }
    // A mark's trail is append-only (design 1087): both sides' steps, a
    // step both hold once, ordered by when, then who, then the status.
    if o.contains_key("trail") || t.contains_key("trail") {
        let list = |m: &Map<String, Value>| {
            m.get("trail")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let mut all: Vec<Value> = Vec::new();
        for s in list(&o).into_iter().chain(list(&t)) {
            if !all.contains(&s) {
                all.push(s);
            }
        }
        let key = |s: &Value| {
            (
                s["at"].as_str().unwrap_or_default().to_owned(),
                s["by"]["participant"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                s["status"].as_str().unwrap_or_default().to_owned(),
            )
        };
        all.sort_by_key(key);
        out.insert("trail".to_owned(), Value::Array(all));
    }
    out.insert("replies".to_owned(), Value::Object(merged));
    Value::Object(out)
}

/// A sweep: per key, but its profile is one value (its sketch or face and
/// the loops it narrows go together), and so are its law and direction (a
/// law changed alone would leave a direction it doesn't take): changed on
/// both sides, they conflict at `/law` and `/direction` together.
/// A thicken: per key, but its `from` (a sheet, or faces of one body) is
/// one value: two sides changing it conflict once at `/from`.
fn thicken(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["from"]);
    let (fb, fo, ft) = (b.get("from"), o.get("from"), t.get("from"));
    let from = if fo == ft || ft == fb {
        fo.cloned()
    } else if fo == fb {
        ft.cloned()
    } else {
        walk.conflict("/from", Kind::Value, fb, fo, ft)
    };
    if let Some(f) = from {
        out.insert("from".to_owned(), f);
    }
    Value::Object(out)
}

/// A feature merged per key, but each of `keys` as one value of its own:
/// changed on both sides, each conflicts once at `/<key>`.
fn atomic(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value, keys: &[&str]) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, keys);
    for k in keys {
        let (kb, ko, kt) = (b.get(*k), o.get(*k), t.get(*k));
        let v = if ko == kt || kt == kb {
            ko.cloned()
        } else if ko == kb {
            kt.cloned()
        } else {
            walk.conflict(&format!("/{k}"), Kind::Value, kb, ko, kt)
        };
        if let Some(v) = v {
            out.insert((*k).to_owned(), v);
        }
    }
    Value::Object(out)
}

/// A field feature: its tree merged node by node, each node's tag one
/// value (ryufield 1.B).
fn field_feature(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["node"]);
    if let Some(n) = field_node(walk, "/node", b.get("node"), o.get("node"), t.get("node")) {
        out.insert("node".into(), n);
    }
    Value::Object(out)
}

/// One node of a field's tree. When the three tags agree its fields merge
/// key by key and its children recurse (an `of` list element by element
/// when the three lengths agree); otherwise the node is one value, and a
/// change on both sides conflicts at its pointer.
fn field_node(
    walk: &mut Walk,
    at: &str,
    b: Option<&Value>,
    o: Option<&Value>,
    t: Option<&Value>,
) -> Option<Value> {
    let tag = |v: Option<&Value>| v.and_then(|v| v.get("node")).cloned();
    let same = tag(b).is_some() && tag(b) == tag(o) && tag(b) == tag(t);
    if !same {
        return if o == t || t == b {
            o.cloned()
        } else if o == b {
            t.cloned()
        } else {
            walk.conflict(at, Kind::Value, b, o, t)
        };
    }
    let obj = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
    let (bo, oo, to) = (obj(b), obj(o), obj(t));
    let mut out = Map::new();
    let keys: BTreeSet<&String> = bo.keys().chain(oo.keys()).chain(to.keys()).collect();
    for k in keys {
        let p = format!("{at}/{k}");
        let (kb, ko, kt) = (bo.get(k), oo.get(k), to.get(k));
        let v = match (k.as_str(), kb, ko, kt) {
            (
                "of" | "from" | "minus",
                Some(Value::Object(_)),
                Some(Value::Object(_)),
                Some(Value::Object(_)),
            ) => field_node(walk, &p, kb, ko, kt),
            ("of", Some(Value::Array(x)), Some(Value::Array(y)), Some(Value::Array(z)))
                if x.len() == y.len() && x.len() == z.len() =>
            {
                let items: Vec<Value> = (0..x.len())
                    .filter_map(|i| {
                        field_node(walk, &format!("{p}/{i}"), x.get(i), y.get(i), z.get(i))
                    })
                    .collect();
                Some(Value::Array(items))
            }
            _ if ko == kt || kt == kb => ko.cloned(),
            _ if ko == kb => kt.cloned(),
            _ => walk.conflict(&p, Kind::Value, kb, ko, kt),
        };
        if let Some(v) = v {
            out.insert(k.clone(), v);
        }
    }
    Some(Value::Object(out))
}

fn sweep(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["profile", "law", "direction"]);
    let (pb, po, pt) = (b.get("profile"), o.get("profile"), t.get("profile"));
    let profile = if po == pt || pt == pb {
        po.cloned()
    } else if po == pb {
        pt.cloned()
    } else {
        walk.conflict("/profile", Kind::Value, pb, po, pt)
    };
    if let Some(p) = profile {
        out.insert("profile".to_owned(), p);
    }
    let law = |m: &Map<String, Value>| (m.get("law").cloned(), m.get("direction").cloned());
    let (lb, lo, lt) = (law(&b), law(&o), law(&t));
    let (l, d) = if lo == lt || lt == lb {
        lo
    } else if lo == lb {
        lt
    } else {
        for (k, f) in [("law", 0), ("direction", 1)] {
            let pick =
                |x: &(Option<Value>, Option<Value>)| if f == 0 { x.0.clone() } else { x.1.clone() };
            walk.conflict(
                &format!("/{k}"),
                Kind::Value,
                pick(&lb).as_ref(),
                pick(&lo).as_ref(),
                pick(&lt).as_ref(),
            );
        }
        lo
    };
    if let Some(l) = l {
        out.insert("law".to_owned(), l);
    }
    if let Some(d) = d {
        out.insert("direction".to_owned(), d);
    }
    Value::Object(out)
}

/// A base flange or flange: per key, but its allowance and relief are one
/// value each (a form and its sizes go together: two sides changing an
/// obround's width and making it a tear conflict once, at `/relief`). Its
/// edges and ends are arrays, one value each already. An unfold's
/// allowance is one value as a base flange's is; its and a refold's
/// `only` and an unfold's `bends` are arrays, one value each.
fn sheet_metal(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["allowance", "relief"]);
    for k in ["allowance", "relief"] {
        let (xb, xo, xt) = (b.get(k), o.get(k), t.get(k));
        let x = if xo == xt || xt == xb {
            xo.cloned()
        } else if xo == xb {
            xt.cloned()
        } else {
            walk.conflict(&format!("/{k}"), Kind::Value, xb, xo, xt)
        };
        if let Some(x) = x {
            out.insert(k.to_owned(), x);
        }
    }
    Value::Object(out)
}

/// An instance: per key, but its revision is one value, and its pose is
/// solver state: the side that moved it, ours if both, never a conflict.
fn instance(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["pose", "rev"]);
    let (rb, ro, rt) = (b.get("rev"), o.get("rev"), t.get("rev"));
    let rev = if ro == rt || rt == rb {
        ro.cloned()
    } else if ro == rb {
        rt.cloned()
    } else {
        walk.conflict("/rev", Kind::Value, rb, ro, rt)
    };
    if let Some(rev) = rev {
        out.insert("rev".to_owned(), rev);
    }
    let pose = match o.get("pose") == b.get("pose") {
        true => t.get("pose"),
        false => o.get("pose"),
    };
    if let Some(pose) = pose.or(o.get("pose")) {
        out.insert("pose".to_owned(), pose.clone());
    }
    Value::Object(out)
}

/// An insert: per key, but its pin (`rev`) is one value and its
/// placement is one value, as a primitive's placement moves whole and an
/// instance's `rev` is one (design 521).
fn insert_feature(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["rev", "placement"]);
    for k in ["rev", "placement"] {
        let (vb, vo, vt) = (b.get(k), o.get(k), t.get(k));
        let v = if vo == vt || vt == vb {
            vo.cloned()
        } else if vo == vb {
            vt.cloned()
        } else {
            walk.conflict(&format!("/{k}"), Kind::Value, vb, vo, vt)
        };
        if let Some(v) = v {
            out.insert(k.to_owned(), v);
        }
    }
    Value::Object(out)
}

/// An import feature: per key, but a flattened body's place (its pose and
/// the usages it follows) is one value: a pose taken from one side and
/// usages from the other would place no occurrence of the file.
fn import_feature(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["place"]);
    let (pb, po, pt) = (b.get("place"), o.get("place"), t.get("place"));
    let place = if po == pt || pt == pb {
        po.cloned()
    } else if po == pb {
        pt.cloned()
    } else {
        walk.conflict("/place", Kind::Value, pb, po, pt)
    };
    if let Some(p) = place {
        out.insert("place".to_owned(), p);
    }
    Value::Object(out)
}

/// A feature merged per key but for `keys`, one value together: a side
/// changing any of them takes them all, and both changing them
/// differently is a conflict at each of them (with `differing`, only at
/// those the sides give differently), ours' standing in the file as ours'
/// value stands at every conflict, so taking one side at all of them gives
/// that side's whole. A split's plane or tool and flip (a flip changed
/// alone means the other side is kept), a draft's hinge (`neutral`,
/// `parting`, `pull` and `reverse`: a parting line changed alone leaves a
/// pull it doesn't take), as a sweep's law and direction are.
fn paired(
    walk: &mut Walk,
    base: &Value,
    ours: &Value,
    theirs: &Value,
    keys: &[&str],
    differing: bool,
) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, keys);
    let set = |m: &Map<String, Value>| keys.iter().map(|k| m.get(*k).cloned()).collect::<Vec<_>>();
    let (sb, so, st) = (set(&b), set(&o), set(&t));
    let side = if so == st || st == sb {
        so
    } else if so == sb {
        st
    } else {
        for k in keys {
            if differing && o.get(*k) == t.get(*k) {
                continue;
            }
            walk.conflict(
                &format!("/{k}"),
                Kind::Value,
                b.get(*k),
                o.get(*k),
                t.get(*k),
            );
        }
        so
    };
    for (k, v) in keys.iter().zip(side) {
        if let Some(v) = v {
            out.insert((*k).to_owned(), v);
        }
    }
    Value::Object(out)
}

/// The fields of a sketch entity or constraint that name another entity:
/// a curve's points, a constraint's entities, a text's anchor (ryucad
/// 55.B).
pub const NAMES: [&str; 7] = ["start", "end", "center", "a", "b", "about", "at"];

/// The fields that are solver state: a point's position, a circle's
/// radius.
pub const POSITIONS: [&str; 2] = ["m", "r_m"];

/// The entities a sketch member names.
pub fn names_in(member: &Value) -> Vec<&str> {
    NAMES
        .iter()
        .filter_map(|f| member.get(*f).and_then(Value::as_str))
        .collect()
}

/// A sketch: its entities and constraints per ID and, within one, per
/// field (see [`members`]), the rest per key. Then an entity one side
/// removed that something left in the merge still names (a constraint the
/// other side added on it, a line it changed to end there) is a
/// `delete_edit` conflict: ours' value in place, so it comes back when
/// theirs removed it.
fn sketch(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &["entities", "constraints"]);
    let groups = ["entities", "constraints"];
    for g in groups {
        let at = child("", g);
        let v = match (b.get(g), o.get(g), t.get(g)) {
            (Some(Value::Object(x)), Some(Value::Object(y)), Some(Value::Object(z))) => {
                Some(Value::Object(members(walk, &at, x, y, z)))
            }
            (x, y, z) => walk.value(&at, x, y, z),
        };
        if let Some(v) = v {
            out.insert(g.to_owned(), v);
        }
    }
    let (Some(Value::Object(bases)), Some(Value::Object(ourses)), Some(Value::Object(theirses))) =
        (b.get("entities"), o.get("entities"), t.get("entities"))
    else {
        return Value::Object(out);
    };
    // Entities brought back are named again in turn: until nothing changes.
    loop {
        let present: BTreeSet<String> = out
            .get("entities")
            .and_then(Value::as_object)
            .map(|e| e.keys().cloned().collect())
            .unwrap_or_default();
        let named: BTreeSet<String> = groups
            .iter()
            .filter_map(|g| out.get(*g).and_then(Value::as_object))
            .flat_map(|m| m.values())
            .flat_map(|m| names_in(m).into_iter().map(str::to_owned))
            .collect();
        let mut back = Vec::new();
        for id in named.iter().filter(|n| !present.contains(*n)) {
            let at = child("/entities", id);
            let Some(bv) = bases.get(id) else { continue };
            if walk.conflicts.contains_key(&at) {
                continue;
            }
            let (ov, tv) = (ourses.get(id), theirses.get(id));
            if let Some(v) = walk.conflict(&at, Kind::DeleteEdit, Some(bv), ov, tv) {
                back.push((id.clone(), v));
            }
        }
        if back.is_empty() {
            break;
        }
        let entities = out
            .entry("entities")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("entities are an object");
        entities.extend(back);
    }
    Value::Object(out)
}

/// A sketch's entities or constraints, merged by ID. One added by one side
/// is taken, two different ones added under one ID are an `id_collision`
/// (ours' kept), one removed on one side and changed on the other (beyond
/// its positions) is a `delete_edit`; one changed on both merges per field, positions
/// ([`POSITIONS`]) never conflicting: each takes the side that moved it,
/// ours if both did.
fn members(
    walk: &mut Walk,
    at: &str,
    base: &Map<String, Value>,
    ours: &Map<String, Value>,
    theirs: &Map<String, Value>,
) -> Map<String, Value> {
    let ids: BTreeSet<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    let mut out = Map::new();
    for id in ids {
        let at = child(at, id);
        let (b, o, t) = (base.get(id), ours.get(id), theirs.get(id));
        let v = match (b, o, t) {
            _ if o == t => o.cloned(),
            (None, Some(_), Some(_)) => walk.conflict(&at, Kind::IdCollision, b, o, t),
            (None, x, y) => x.or(y).cloned(),
            (Some(_), None, x) | (Some(_), x, None) if fixed(x) == fixed(b) => None,
            (Some(_), None, _) | (Some(_), _, None) => {
                walk.conflict(&at, Kind::DeleteEdit, b, o, t)
            }
            (Some(b), Some(o), Some(t)) => member(walk, &at, b, o, t),
        };
        if let Some(v) = v {
            out.insert(id.clone(), v);
        }
    }
    out
}

/// One entity or constraint changed on both sides: per field, positions
/// from the side that moved them, a text's font one value. Its `type`
/// changing makes the rest of it one value.
fn member(walk: &mut Walk, at: &str, base: &Value, ours: &Value, theirs: &Value) -> Option<Value> {
    let (Some(b), Some(o), Some(t)) = (base.as_object(), ours.as_object(), theirs.as_object())
    else {
        return walk.value(at, Some(base), Some(ours), Some(theirs));
    };
    let retyped = b.get("type") != o.get("type") || b.get("type") != t.get("type");
    let mut out = if retyped {
        // One value apart from positions: the side that changed it.
        let (fb, fo, ft) = (fixed(Some(base)), fixed(Some(ours)), fixed(Some(theirs)));
        let shape = if fo == fb {
            t
        } else if ft == fb || fo == ft {
            o
        } else {
            return walk.conflict(at, Kind::Value, Some(base), Some(ours), Some(theirs));
        };
        let mut out = shape.clone();
        out.retain(|k, _| !POSITIONS.contains(&k.as_str()));
        out
    } else {
        // A text's font is one value: its file and hash belong together.
        let mut out = walk.object(at, b, o, t, &[POSITIONS[0], POSITIONS[1], "font"]);
        let (fb, fo, ft) = (b.get("font"), o.get("font"), t.get("font"));
        let font = if fo == ft || ft == fb {
            fo.cloned()
        } else if fo == fb {
            ft.cloned()
        } else {
            walk.conflict(&format!("{at}/font"), Kind::Value, fb, fo, ft)
        };
        if let Some(f) = font {
            out.insert("font".to_owned(), f);
        }
        out
    };
    let shape = if retyped && fixed(Some(ours)) == fixed(Some(base)) {
        t
    } else {
        o
    };
    for k in POSITIONS {
        let v = if o.get(k) != b.get(k) {
            o.get(k)
        } else {
            t.get(k)
        };
        // A retyped member keeps only the positions its new type has.
        if let Some(v) = v.filter(|_| !retyped || shape.contains_key(k)) {
            out.insert(k.to_owned(), v.clone());
        }
    }
    Some(Value::Object(out))
}

/// A member without its positions: what it is apart from solver state.
fn fixed(v: Option<&Value>) -> Option<Value> {
    let mut v = v?.clone();
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| !POSITIONS.contains(&k.as_str()));
    }
    Some(v)
}

/// A list of distinct IDs, if `v` is one.
fn ids(v: Option<&Value>) -> Option<Vec<String>> {
    let list: Vec<String> = v?
        .as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let distinct: BTreeSet<&String> = list.iter().collect();
    (distinct.len() == list.len()).then_some(list)
}

/// A part file: its feature list by [`order`], the rest per key.
fn part(walk: &mut Walk, base: Option<&Value>, ours: &Value, theirs: &Value) -> Value {
    let empty = Map::new();
    let b = base.and_then(Value::as_object).unwrap_or(&empty);
    let (o, t) = (
        ours.as_object().expect("an object"),
        theirs.as_object().expect("an object"),
    );
    let mut out = walk.object("", b, o, t, &["features"]);
    let lists = (
        ids(b.get("features")).or(base.is_none().then(Vec::new)),
        ids(o.get("features")),
        ids(t.get("features")),
    );
    let features = match lists {
        (Some(bl), Some(ol), Some(tl)) => Some(json!(order(walk, &bl, &ol, &tl))),
        // A list that isn't one is one value.
        _ => walk.value(
            "/features",
            b.get("features"),
            o.get("features"),
            t.get("features"),
        ),
    };
    if let Some(f) = features {
        out.insert("features".to_owned(), f);
    }
    Value::Object(out)
}

/// A file's JSON if ryucad can merge it: UTF-8 JSON, an object with a
/// `kind`, no conflict record, and no format newer than this build reads.
/// It needn't be canonical: an agent that writes a file itself (on one
/// line, say) merges as the CLI's writes do, since the merge compares
/// values and writes the result canonical.
fn readable(bytes: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(bytes).ok()?;
    let v = crate::doc::canonical::parse(text).ok()?;
    if v.get(CONFLICTS).is_some() {
        return None;
    }
    let kind = v.get("kind")?.as_str()?;
    let format = v.get("format")?.as_u64()?;
    if newest(kind).is_some_and(|n| format > n) {
        return None;
    }
    Some(v)
}

/// Merges three versions of a file as Git hands them to a merge driver;
/// an empty base means both sides added the file. Files ryucad can read
/// merge by value (see [`merge`]) and come out canonical; if any version
/// can't be read, or they aren't of one kind, they merge as lines
/// instead, as `git merge-file` does.
pub fn bytes(base: &[u8], ours: &[u8], theirs: &[u8]) -> (Vec<u8>, Outcome) {
    let b = if base.is_empty() {
        Some(None)
    } else {
        readable(base).map(Some)
    };
    if let (Some(b), Some(o), Some(t)) = (b, readable(ours), readable(theirs)) {
        let kind = |v: &Value| v["kind"].clone();
        if kind(&o) == kind(&t) && b.as_ref().is_none_or(|b| kind(b) == kind(&o)) {
            let m = merge(b.as_ref(), &o, &t);
            let outcome = match m.conflicts.len() {
                0 => Outcome::Clean,
                n => Outcome::Conflicts(n),
            };
            return (
                crate::doc::canonical::to_string(&m.to_json()).into_bytes(),
                outcome,
            );
        }
    }
    let (out, n) = text(base, ours, theirs);
    (out, Outcome::Text(n))
}

/// Whether Git hands `path` (relative to the project) to ryucad's merge
/// driver, as [`crate::drivers::LINES`] say: the manifest, ryupdm's
/// settings, the material library, the hole standards, the project's
/// parameters, the lock,
/// JSON under `parts/` and `releases/`, and annotations.
pub fn driven(path: &str) -> bool {
    matches!(
        path,
        crate::doc::project::MANIFEST
            | "ryupdm.json"
            | "materials.json"
            | "hole_standards.json"
            | "components.json"
            | "parameters.json"
            | crate::doc::lock::LOCK
    ) || (path.ends_with(".json") && (path.starts_with("parts/") || path.starts_with("releases/")))
        || crate::doc::annotation::is_annotation_path(path)
        || crate::doc::measure::is_measure_path(path)
        || (path.starts_with("templates/")
            && path.ends_with(".json")
            && path.matches('/').count() == 1)
}

/// A merge of a project's files made in memory: what Git, with ryucad's
/// driver, leaves in the working files, and the paths it leaves unmerged
/// with each side's version, as the index's stages would hold them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MergedFiles {
    pub files: crate::activity::Files,
    pub unmerged: BTreeMap<String, crate::git::Unmerged>,
}

/// Merges a project's files as `git merge` does with ryucad's drivers
/// installed (and `merge.renames=false`, so no rename is followed): a file
/// only one side changed takes that side, one both changed alike takes
/// it; one both changed differently goes through the driver
/// ([`bytes`]) where Git would hand it there, through a line merge
/// ([`text`]) where it wouldn't, and stays ours where it is binary (an
/// imported file); one deleted on one side and changed on the other keeps
/// the changed version. Each that doesn't merge cleanly is unmerged.
pub fn files_merged(
    base: &crate::activity::Files,
    ours: &crate::activity::Files,
    theirs: &crate::activity::Files,
) -> MergedFiles {
    let mut out = MergedFiles::default();
    let paths: BTreeSet<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    for path in paths {
        let (b, o, t) = (base.get(path), ours.get(path), theirs.get(path));
        // One side's change, or both alike.
        let one = if o == t || b == t {
            Some(o)
        } else if b == o {
            Some(t)
        } else {
            None
        };
        if let Some(taken) = one {
            if let Some(x) = taken {
                out.files.insert(path.clone(), x.clone());
            }
            continue;
        }
        let sides = crate::git::Unmerged {
            base: b.map(|x| x.to_vec()),
            ours: o.map(|x| x.to_vec()),
            theirs: t.map(|x| x.to_vec()),
        };
        let (Some(o), Some(t)) = (o, t) else {
            // Deleted on one side, changed on the other.
            if let Some(kept) = o.or(t) {
                out.files.insert(path.clone(), kept.clone());
            }
            out.unmerged.insert(path.clone(), sides);
            continue;
        };
        let empty: &[u8] = &[];
        let b = b.map_or(empty, |x| &x[..]);
        let (bytes, clean) = if path.starts_with(&format!("{}/", crate::doc::project::IMPORTS)) {
            (o.to_vec(), false)
        } else if driven(path) {
            let (bytes, outcome) = self::bytes(b, o, t);
            (bytes, outcome == Outcome::Clean)
        } else {
            let (bytes, n) = text(b, o, t);
            (bytes, n == 0)
        };
        out.files.insert(path.clone(), bytes.into());
        if !clean {
            out.unmerged.insert(path.clone(), sides);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_inserted_solids_reference_merges_as_one_value() {
        let r = |n: &str| serde_json::json!({"feature": "board", "solid": "u1", "name": n});
        assert!(super::is_reference(&r(&"0".repeat(32))));
    }

    #[test]
    fn marks_are_one_value() {
        let marked = |x: f64| {
            let mut v = note(json!({}), "open");
            v["format"] = json!(2);
            v["view"] = json!({"eye_m": [1, 0, 0], "target_m": [0, 0, 0], "up": [0, 0, 1],
                               "projection": "perspective", "fov_deg": 40});
            v["marks"] = json!({"part": "p", "list": [{"kind": "line", "in": "view",
                                 "xy_m": [[0, 0], [x, 0]], "touches": []}]});
            v
        };
        let base = marked(0.01);
        let m = merge(Some(&base), &marked(0.02), &marked(0.03));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/marks"]);
        // One side's marks alone are taken whole, with the comment the other changed.
        let mut theirs = base.clone();
        theirs["comment"] = json!("other words");
        let m = merge(Some(&base), &marked(0.02), &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["marks"], marked(0.02)["marks"]);
        assert_eq!(m.value["comment"], "other words");
    }

    use super::*;

    fn note(replies: serde_json::Value, status: &str) -> Value {
        let mut v = json!({"kind": "ryucad.annotation", "format": 1, "id": "aaaaaaaaaa",
                           "by": {"participant": "agent", "kind": "agent"},
                           "at": "2026-11-05T14:02:11Z", "status": status,
                           "claimed_by": null, "pins": [], "comment": "c", "view": null,
                           "change": null, "replies": replies, "resolution": null});
        if status == "in_progress" {
            v["claimed_by"] = json!({"participant": "agent", "kind": "agent"});
        }
        if status == "done" {
            v["resolution"] = json!({"by": {"participant": "agent", "kind": "agent"},
                                     "at": "2026-11-05T15:00:00Z", "note": null,
                                     "applied": false});
        }
        v
    }

    fn reply(text: &str) -> Value {
        json!({"by": {"participant": "agent", "kind": "agent"},
               "at": "2026-11-05T14:30:00Z", "text": text})
    }

    fn marked(trail: Value, status: &str) -> Value {
        let mut v = note(json!({}), status);
        v["format"] = json!(3);
        v["type"] = json!("assumption");
        v["confirm"] = json!("the drawing");
        v["trail"] = trail;
        v
    }

    fn step(status: &str, by: &str, at: &str) -> Value {
        json!({"status": status, "by": {"participant": by, "kind": "agent"}, "at": at})
    }

    #[test]
    fn a_marks_trail_merges_as_the_union_of_both_sides() {
        let open = step("open", "a", "2026-11-05T14:00:00Z");
        let base = marked(json!([open]), "open");
        let ours = marked(
            json!([open, step("in_progress", "agent", "2026-11-05T15:00:00Z")]),
            "in_progress",
        );
        let theirs = marked(
            json!([open, step("done", "b", "2026-11-05T14:30:00Z")]),
            "done",
        );
        // A status changed both ways is one conflict; both sides' steps stay,
        // by when they were made.
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/status"]);
        let ats: Vec<&str> = m.value["trail"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["at"].as_str().unwrap())
            .collect();
        assert_eq!(
            ats,
            [
                "2026-11-05T14:00:00Z",
                "2026-11-05T14:30:00Z",
                "2026-11-05T15:00:00Z"
            ]
        );
        // One side alone: its steps; a step both sides hold, once.
        let m = merge(Some(&base), &base, &ours);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["trail"], ours["trail"]);
        let m = merge(Some(&base), &ours, &ours);
        assert_eq!(m.value["trail"].as_array().unwrap().len(), 2);
        // What would confirm it, changed both ways: one conflict there.
        let mut o = base.clone();
        o["confirm"] = json!("ours");
        let mut t = base.clone();
        t["confirm"] = json!("theirs");
        let m = merge(Some(&base), &o, &t);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/confirm"]);
    }

    #[test]
    fn replies_on_two_branches_both_stay() {
        let base = note(json!({"r1": reply("one")}), "open");
        let ours = note(json!({"r1": reply("one"), "r2": reply("ours")}), "open");
        let theirs = note(json!({"r1": reply("one"), "r2": reply("theirs")}), "open");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["replies"]["r2"], reply("ours"));
        assert_eq!(m.value["replies"]["r3"], reply("theirs"));
        // The same reply made on both sides is one.
        let m = merge(Some(&base), &ours, &ours);
        assert_eq!(m.value["replies"].as_object().unwrap().len(), 2);
    }

    #[test]
    fn a_status_changed_both_ways_is_one_conflict() {
        let base = note(json!({}), "open");
        let ours = note(json!({}), "in_progress");
        let theirs = note(json!({}), "done");
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/status"]);
        assert_eq!(m.value["status"], "in_progress");
        assert!(m.value["resolution"].is_null());
        // One side's change alone is taken whole.
        let m = merge(Some(&base), &base, &theirs);
        assert!(m.is_clean());
        assert_eq!(m.value["status"], "done");
        assert_eq!(m.value["resolution"], theirs["resolution"]);
    }

    #[test]
    fn annotations_are_driven_and_their_format_known() {
        assert!(driven("annotations/aaaaaaaaaa.json"));
        assert!(!driven("annotations/notes.txt"));
        assert_eq!(newest("ryucad.annotation"), Some(3));
    }

    #[test]
    fn a_sheet_metal_features_allowance_and_relief_are_one_value_each() {
        let base_flange = |extra: Value| {
            let mut v = json!({"format": 11, "kind": "ryucad.feature", "type": "base_flange",
                               "sketch": "s", "thickness": "1.5 mm", "radius": "1 mm",
                               "allowance": {"k_factor": "0.44"},
                               "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = base_flange(json!({}));
        // A K-factor each way: one conflict, at /allowance.
        let m = merge(
            Some(&base),
            &base_flange(json!({"allowance": {"k_factor": "0.4"}})),
            &base_flange(json!({"allowance": {"deduction": "2 mm"}})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/allowance"]);
        // A relief's kind one way and its width the other: one conflict, at
        // /relief, never inside it.
        let m = merge(
            Some(&base),
            &base_flange(
                json!({"relief": {"kind": "obround", "width": "1 mm", "depth": "0.5 mm"}}),
            ),
            &base_flange(
                json!({"relief": {"kind": "rectangular", "width": "2 mm", "depth": "0.5 mm"}}),
            ),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/relief"]);
        // Disjoint edits merge.
        let m = merge(
            Some(&base),
            &base_flange(json!({"thickness": "2 mm"})),
            &base_flange(json!({"radius": "3 mm"})),
        );
        assert!(m.conflicts.is_empty());
        assert_eq!(
            (m.value["thickness"].as_str(), m.value["radius"].as_str()),
            (Some("2 mm"), Some("3 mm"))
        );
        // A flange's edges and ends are one value each; its angle and length
        // per key.
        let r = |n: u8| json!({"feature": "plate", "name": format!("{n:032x}")});
        let flange = |extra: Value| {
            let mut v = json!({"format": 11, "kind": "ryucad.feature", "type": "flange",
                               "target": "plate", "edges": [r(1)], "angle": "90 deg", "length": "20 mm"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = flange(json!({}));
        let m = merge(
            Some(&base),
            &flange(json!({"edges": [r(1), r(2)]})),
            &flange(json!({"edges": [r(3)]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/edges"]);
        let m = merge(
            Some(&base),
            &flange(json!({"angle": "80 deg"})),
            &flange(json!({"length": "25 mm"})),
        );
        assert!(m.conflicts.is_empty());
    }

    #[test]
    fn a_forms_ramp_is_one_value_and_its_points_and_sizes_merge() {
        let form = |extra: Value| {
            let mut v = json!({"format": 29, "kind": "ryucad.feature", "type": "form",
                               "target": "plate", "sketch": "t", "points": ["p1"],
                               "shape": "lanced_bridge", "length": "25 mm", "width": "6 mm",
                               "height": "5 mm", "ramp": {"angle": "45 deg"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = form(json!({}));
        // An angle one way and a run the other: one conflict at /ramp.
        let m = merge(
            Some(&base),
            &form(json!({"ramp": {"angle": "50 deg"}})),
            &form(json!({"ramp": {"length": "4 mm"}})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/ramp"]);
        // Points one way and a size the other merge cleanly.
        let m = merge(
            Some(&base),
            &form(json!({"points": ["p1", "p2"]})),
            &form(json!({"height": "6 mm"})),
        );
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    }

    #[test]
    fn a_beads_path_is_one_value() {
        let bead = |path: Value| {
            json!({"format": 29, "kind": "ryucad.feature", "type": "form", "target": "plate",
                   "sketch": "t", "path": path, "shape": "bead",
                   "width": "6 mm", "depth": "2 mm"})
        };
        let m = merge(
            Some(&bead(json!(["l1"]))),
            &bead(json!(["l1", "a1"])),
            &bead(json!(["l1", "l2"])),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/path"]);
    }

    #[test]
    fn a_beads_ends_and_an_offsets_open_along_are_one_value_each() {
        let bead = |ends: Value| {
            json!({"format": 32, "kind": "ryucad.feature", "type": "form",
                   "target": "plate", "sketch": "t", "path": ["l1"],
                   "shape": "bead", "width": "6 mm", "depth": "2 mm",
                   "ends": ends})
        };
        let m = merge(
            Some(&bead(json!(["round", "open"]))),
            &bead(json!(["open", "open"])),
            &bead(json!(["round", "round"])),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/ends"]);
        let offset = |along: Value| {
            json!({"format": 32, "kind": "ryucad.feature", "type": "form",
                   "target": "plate", "sketch": "t", "loops": ["r1"],
                   "shape": "offset", "height": "3 mm",
                   "ramp": {"angle": "45 deg"}, "open_along": along})
        };
        let m = merge(
            Some(&offset(json!(["r1"]))),
            &offset(json!(["r1", "r5"])),
            &offset(json!(["r5"])),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/open_along"]);
    }

    #[test]
    fn a_beads_ends_and_its_ramp_merge_as_one_value_each() {
        let bead = |ends: Value, ramp: Value| {
            json!({"format": 32, "kind": "ryucad.feature", "type": "form",
                   "target": "plate", "sketch": "t", "path": ["l1"],
                   "shape": "bead", "profile": "flat", "width": "10 mm", "depth": "3 mm",
                   "ends": ends, "ramp": ramp})
        };
        let base = bead(json!(["ramp", "round"]), json!({"angle": "45 deg"}));
        // Ours changes the ends, theirs the ramp: both kept, no conflict.
        let m = merge(
            Some(&base),
            &bead(json!(["ramp", "square"]), json!({"angle": "45 deg"})),
            &bead(json!(["ramp", "round"]), json!({"length": "4 mm"})),
        );
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["ends"], json!(["ramp", "square"]));
        assert_eq!(m.value["ramp"], json!({"length": "4 mm"}));
        // Both change the ends, each its own way: a conflict on them.
        let m = merge(
            Some(&base),
            &bead(json!(["ramp", "square"]), json!({"angle": "45 deg"})),
            &bead(json!(["ramp", "open"]), json!({"angle": "45 deg"})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/ends"]);
    }

    #[test]
    fn a_louvres_open_side_and_height_merge_per_key() {
        let louvre = |extra: Value| {
            let mut v = json!({"format": 29, "kind": "ryucad.feature", "type": "form",
                               "target": "plate", "sketch": "t", "points": ["p1"],
                               "shape": "louvre", "length": "20 mm", "width": "6 mm",
                               "height": "3 mm", "open_side": "left"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let m = merge(
            Some(&louvre(json!({}))),
            &louvre(json!({"open_side": "right"})),
            &louvre(json!({"height": "4 mm"})),
        );
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["open_side"], "right");
        assert_eq!(m.value["height"], "4 mm");
    }

    #[test]
    fn an_unfolds_allowance_only_and_bends_are_one_value_each() {
        let r = |n: u8| json!({"feature": "f1", "name": format!("{n:032x}")});
        let unfold = |extra: Value| {
            let mut v = json!({"format": 14, "kind": "ryucad.feature", "type": "unfold",
                               "target": "tray", "allowance": {"k_factor": "0.44"},
                               "only": [r(1)], "bends": [{"bend": r(1), "deduction": "2 mm"}]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = unfold(json!({}));
        // A K-factor one way and a deduction the other: one conflict.
        let m = merge(
            Some(&base),
            &unfold(json!({"allowance": {"k_factor": "0.4"}})),
            &unfold(json!({"allowance": {"deduction": "2 mm"}})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/allowance"]);
        // `only` changed both ways: one conflict, never inside it.
        let m = merge(
            Some(&base),
            &unfold(json!({"only": [r(1), r(2)]})),
            &unfold(json!({"only": [r(3)]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/only"]);
        // An override's size changed both ways: one conflict at /bends.
        let m = merge(
            Some(&base),
            &unfold(json!({"bends": [{"bend": r(1), "deduction": "3 mm"}]})),
            &unfold(json!({"bends": [{"bend": r(1), "k_factor": "0.5"}]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/bends"]);
        // Disjoint edits merge.
        let m = merge(
            Some(&base),
            &unfold(json!({"fixed": r(9)})),
            &unfold(json!({"allowance": {"k_factor": "0.5"}})),
        );
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value["fixed"], r(9));
        assert_eq!(m.value["allowance"], json!({"k_factor": "0.5"}));
        // A refold's unfold and only per key.
        let refold = |extra: Value| {
            let mut v = json!({"format": 14, "kind": "ryucad.feature", "type": "refold",
                               "target": "tray", "unfold": "u1"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let m = merge(
            Some(&refold(json!({}))),
            &refold(json!({"unfold": "u2"})),
            &refold(json!({"only": [r(1)]})),
        );
        assert!(m.conflicts.is_empty());
        assert_eq!(
            (m.value["unfold"].as_str(), m.value["only"][0].clone()),
            (Some("u2"), r(1))
        );
    }

    /// An import feature file, `mode` reference when asked, against the
    /// file hashed `blake3`.
    fn import_file(mode: Option<&str>, blake3: &str) -> Value {
        let mut v = json!({"body": 0, "file": {"blake3": blake3, "path": "imports/b.step"},
                           "format": 5, "kind": "ryucad.feature", "type": "import"});
        if let Some(m) = mode {
            v["mode"] = json!(m);
            v["format"] = json!(13);
        }
        v
    }

    #[test]
    fn an_imports_mode_merges_per_key() {
        let h = "ab".repeat(32);
        let base = import_file(None, &h);
        let reference = import_file(Some("reference"), &h);
        let clean = |b: &Value, o: &Value, t: &Value| {
            let m = merge(Some(b), o, t);
            assert!(m.is_clean(), "{:?}", m.conflicts);
            m.value
        };
        // One side converts: taken, at the format that holds it.
        assert_eq!(clean(&base, &base, &reference), reference);
        assert_eq!(clean(&base, &reference, &base), reference);
        // Both sides convert alike: taken.
        assert_eq!(clean(&base, &reference, &reference), reference);
        // One side converts to a reference, the other updates the file:
        // both taken, at format 13.
        let rehashed = import_file(None, &"cd".repeat(32));
        let m = clean(&base, &reference, &rehashed);
        assert_eq!(m["mode"], "reference");
        assert_eq!(m["file"]["blake3"], "cd".repeat(32));
        assert_eq!(m["format"], 13);
        // Converted back to a solid on one side, kept on the other: the
        // field goes, and the format with it. `mode` has two values only
        // (a reference, or none), so two sides that both change it made
        // the same change: `/mode` never conflicts.
        let m = clean(&reference, &base, &reference);
        assert!(m.get("mode").is_none(), "{m}");
        assert_eq!(m["format"], 5);
    }

    #[test]
    fn an_imports_place_is_one_value() {
        let h = "ab".repeat(32);
        let base = import_file(Some("reference"), &h);
        let placed = |x: f64| {
            let mut v = base.clone();
            v["place"] = json!({
                "pose": {"origin_m": [x, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]},
                "via": [{"product": {"id": "P", "name": "P"}, "usage": "u1"}],
            });
            v["format"] = json!(17);
            v
        };
        let (o, t) = (placed(0.01), placed(0.02));
        let m = merge(Some(&base), &o, &t);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/place"], "{:?}", m.conflicts);
        // One side placed it: taken whole, at the format that holds it.
        let m = merge(Some(&base), &o, &base);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value, o);
        // One side moved it, the other updated the file: both taken.
        let mut rehashed = o.clone();
        rehashed["file"]["blake3"] = json!("cd".repeat(32));
        let m = merge(Some(&o), &placed(0.02), &rehashed);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["place"], placed(0.02)["place"]);
        assert_eq!(m.value["file"]["blake3"], "cd".repeat(32));
        // Cleared on one side: gone, and the format with it.
        let m = merge(Some(&o), &base, &o);
        assert!(m.value.get("place").is_none(), "{}", m.value);
        assert_eq!(m.value["format"], 13);
    }

    #[test]
    fn a_drafts_hinge_is_one_value_and_its_lists_merge_whole() {
        let n = |k: u8| json!({"feature": "b", "name": format!("{k:032x}")});
        let dr = |extra: Value| {
            let mut v = json!({"format": crate::doc::tweak::DRAFT_FORMAT, "kind": "ryucad.feature",
                               "type": "draft", "target": "b", "angle": "2 deg", "neutral": "xy",
                               "faces": [n(1)]});
            for (k, x) in extra.as_object().unwrap() {
                if x.is_null() {
                    v.as_object_mut().unwrap().remove(k);
                } else {
                    v[k] = x.clone();
                }
            }
            v
        };
        let base = dr(json!({}));
        let parting = dr(json!({"neutral": null, "parting": [n(2)], "pull": "z"}));
        // An angle on one side and a new hinge on the other: both.
        let m = merge(Some(&base), &dr(json!({"angle": "3 deg"})), &parting);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["angle"], "3 deg");
        assert!(m.value.get("neutral").is_none(), "{}", m.value);
        assert_eq!(
            (&m.value["parting"], &m.value["pull"]),
            (&json!([n(2)]), &json!("z"))
        );
        // A hinge changed differently on both sides: one conflict, at its
        // fields together, ours' hinge standing in the file.
        let m = merge(Some(&base), &dr(json!({"neutral": "yz"})), &parting);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/neutral", "/parting", "/pull", "/reverse"]
        );
        assert_eq!(m.value["neutral"], "yz");
        assert!(m.value.get("parting").is_none());
        // reverse goes with its hinge: turned on one side, the plane moved
        // on the other, is one conflict too.
        let m = merge(
            Some(&base),
            &dr(json!({"reverse": true})),
            &dr(json!({"neutral": "yz"})),
        );
        assert!(!m.is_clean());
        // Faces and flips are one value each.
        let m = merge(
            Some(&base),
            &dr(json!({"faces": [n(1), n(3)]})),
            &dr(json!({"faces": [n(1), n(4)]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/faces"]);
    }

    #[test]
    fn a_delete_merges_per_key_and_a_dropped_retrim_drops_the_format() {
        let r = |n: u128| json!({"feature": "b", "name": format!("{n:032x}")});
        let base = json!({"format": 20, "kind": "ryucad.feature", "type": "delete_face",
            "target": "b", "faces": [r(1)]});
        let mut ours = base.clone();
        ours["heal"] = json!("cap");
        let mut theirs = base.clone();
        theirs["seeds"] = json!([r(2)]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            (m.value["heal"].as_str(), &m.value["seeds"]),
            (Some("cap"), &json!([r(2)]))
        );
        // faces is one value: both sides changing it differently conflict.
        let mut a = base.clone();
        a["faces"] = json!([r(3)]);
        let mut b = base.clone();
        b["faces"] = json!([r(4)]);
        assert!(merge(Some(&base), &a, &b).conflicts.contains_key("/faces"));
        // A tweak whose one side drops topology: change, the other its
        // distance: ryucad 17's format again.
        let mv = json!({"format": 20, "kind": "ryucad.feature", "type": "move_face", "target": "b",
            "by": "translate", "direction": "z", "distance": "1 mm", "faces": [r(1)],
            "topology": "change"});
        let mut kept = mv.clone();
        kept.as_object_mut().unwrap().remove("topology");
        kept["format"] = json!(crate::doc::tweak::FORMAT);
        let mut moved = mv.clone();
        moved["distance"] = json!("2 mm");
        let m = merge(Some(&mv), &kept, &moved);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(m.value.get("topology").is_none());
        assert_eq!(m.value["format"], crate::doc::tweak::FORMAT);
    }

    #[test]
    fn a_moves_by_is_one_value_and_its_lists_merge_whole() {
        let n = |k: u8| json!({"feature": "b", "name": format!("{k:032x}")});
        let mv = |extra: Value| {
            let mut v = json!({"format": crate::doc::tweak::FORMAT, "kind": "ryucad.feature",
                               "type": "move_face", "target": "b", "by": "translate",
                               "direction": "z", "distance": "5 mm", "faces": [n(1)]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = mv(json!({}));
        // A distance on one side and tangency on the other: both.
        let m = merge(
            Some(&base),
            &mv(json!({"distance": "8 mm"})),
            &mv(json!({"tangent": false})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["distance"], &m.value["tangent"]),
            (&json!("8 mm"), &json!(false))
        );
        // Faces are one value: added differently on both sides, one conflict.
        let m = merge(
            Some(&base),
            &mv(json!({"faces": [n(1), n(2)]})),
            &mv(json!({"faces": [n(1), n(3)]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/faces"]);
        // A new `by` on one side: that side's move whole, the other's
        // distance edit with it gone, as a datum's construction.
        let turned = json!({"format": crate::doc::tweak::FORMAT, "kind": "ryucad.feature",
                            "type": "move_face", "target": "b", "by": "rotate", "axis": "x",
                            "angle": "3 deg", "faces": [n(1)]});
        let m = merge(Some(&base), &turned, &base);
        assert!(m.is_clean());
        assert_eq!(m.value, turned);
        let m = merge(Some(&base), &turned, &mv(json!({"distance": "8 mm"})));
        assert!(
            !m.is_clean(),
            "a new by against a changed field is one conflict"
        );
        // A replacement's groups are one value.
        let rp = |with: &str| {
            json!({"format": crate::doc::tweak::FORMAT, "kind": "ryucad.feature",
                                      "type": "replace_face", "target": "b",
                                      "groups": [{"with": with, "faces": [n(1)]}]})
        };
        let m = merge(Some(&rp("xy")), &rp("yz"), &rp("zx"));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/groups"]);
    }

    #[test]
    fn a_splits_tool_merges_with_its_plane_and_flip() {
        let split = |extra: Value| {
            let mut v = json!({"format": 19, "kind": "ryucad.feature", "type": "split",
                               "target": "h"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = split(json!({"plane": "xy"}));
        // Ours takes a tool, theirs flips: a conflict at each key they
        // give differently.
        let ours = split(json!({"tool": {"body": "parting"}}));
        let theirs = split(json!({"plane": "xy", "flip": true}));
        let m = merge(Some(&base), &ours, &theirs);
        let pointers: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert!(pointers.contains(&"/tool"), "{pointers:?}");
        assert!(pointers.contains(&"/plane"), "{pointers:?}");
        // Ours' tool stands in the file, without the base's plane.
        assert_eq!(m.value["tool"], json!({"body": "parting"}));
        assert!(m.value.get("plane").is_none());
        // One side changing the tool, the other the keep: clean.
        let theirs = split(json!({"plane": "xy", "keep": "behind"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (m.value["tool"]["body"].as_str(), m.value["keep"].as_str()),
            (Some("parting"), Some("behind"))
        );
        assert!(m.value.get("plane").is_none());
    }

    #[test]
    fn a_splits_plane_and_flip_are_one_value_and_a_mirrors_fields_merge_per_key() {
        let split = |extra: Value| {
            let mut v = json!({"format": 10, "kind": "ryucad.feature", "type": "split",
                               "target": "h", "plane": {"feature": "parting"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = split(json!({}));
        // One side flips, the other keeps one side: both.
        let m = merge(
            Some(&base),
            &split(json!({"flip": true})),
            &split(json!({"keep": "behind"})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["flip"], &m.value["keep"]),
            (&json!(true), &json!("behind"))
        );
        // One flips, the other moves the plane: a conflict at the plane and
        // the flip together, since the side kept is the pair's; ours' pair
        // stands, and either side taken at both is that side's split whole.
        let take = |m: &Merged, side: fn(&Conflict) -> &Option<Value>| {
            let mut v = m.value.clone();
            for (at, c) in &m.conflicts {
                let k = at.trim_start_matches('/');
                match side(c) {
                    Some(x) => v[k] = x.clone(),
                    None => {
                        v.as_object_mut().unwrap().remove(k);
                    }
                }
            }
            v
        };
        let (ours, theirs) = (split(json!({"flip": true})), split(json!({"plane": "xy"})));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/flip", "/plane"]);
        assert_eq!(m.value, ours);
        assert_eq!(take(&m, |c| &c.theirs), theirs);
        assert_eq!(take(&m, |c| &c.ours), ours);
        // Both change plane and flip, differently: each side whole again.
        let (ours, theirs) = (
            split(json!({"plane": "yz", "flip": true})),
            split(json!({"plane": "xy", "flip": false})),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/flip", "/plane"]);
        assert_eq!(take(&m, |c| &c.theirs), theirs);
        assert_eq!(take(&m, |c| &c.ours), ours);
        // Both flip: alike, clean.
        let m = merge(
            Some(&base),
            &split(json!({"flip": true})),
            &split(json!({"flip": true})),
        );
        assert!(m.is_clean());
        // A mirror: one side changes the plane, the other the operation.
        let mirror = |extra: Value| {
            let mut v = json!({"format": 10, "kind": "ryucad.feature", "type": "mirror",
                               "solid": "half", "plane": "yz", "operation": "join",
                               "targets": ["half"]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = mirror(json!({}));
        let m = merge(
            Some(&base),
            &mirror(json!({"plane": "zx"})),
            &mirror(json!({"operation": "cut"})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["plane"], &m.value["operation"]),
            (&json!("zx"), &json!("cut"))
        );
        // Both change the targets: the list is one value.
        let m = merge(
            Some(&base),
            &mirror(json!({"targets": ["a"]})),
            &mirror(json!({"targets": ["b"]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/targets"]);
        // #1517: one side drops a new copy's source, the other moves its
        // plane: keep merges per key, clean.
        let base = json!({"format": 10, "kind": "ryucad.feature", "type": "mirror",
                          "solid": "half", "plane": "yz", "operation": "new"});
        let mut ours = base.clone();
        ours["keep"] = json!(false);
        ours["format"] = json!(31);
        let mut theirs = base.clone();
        theirs["plane"] = json!("zx");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["keep"], &m.value["plane"], &m.value["format"]),
            (&json!(false), &json!("zx"), &json!(31))
        );
    }

    #[test]
    fn a_following_patterns_places_merge_as_one_value() {
        let base = json!({"format": 24, "kind": "ryucad.feature", "type": "instance_pattern",
                          "form": "feature", "instances": ["s0"],
                          "on": {"instance": ["lid"], "feature": "holes"}});
        let mut ours = base.clone();
        ours["on"]["feature"] = json!("grid");
        let mut theirs = base.clone();
        theirs["on"]["instance"] = json!(["lid2"]);
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/on"], "grid on lid2 is a place neither side chose");
        // One side's from, the other's seeds: both kept.
        let mut ours = base.clone();
        ours["from"] = json!("p2");
        let mut theirs = base.clone();
        theirs["instances"] = json!(["s0", "s1"]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["from"], &m.value["instances"]),
            (&json!("p2"), &json!(["s0", "s1"]))
        );
        // A form changed on one side and a field on the other: the file is one value.
        let mut ours = base.clone();
        ours["form"] = json!("points");
        ours["on"]["feature"] = json!("layout");
        let mut theirs = base.clone();
        theirs["from"] = json!("p2");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(!m.is_clean());
    }

    #[test]
    fn a_fills_skips_merge_as_one_value_and_its_margin_per_key() {
        let base = json!({"format": 26, "kind": "ryucad.feature", "type": "pattern",
            "form": "fill", "features": ["h"], "targets": ["b"],
            "face": {"feature": "b", "name": "0123456789abcdef0123456789abcdef"},
            "spacing": "20 mm"});
        let mut ours = base.clone();
        ours["margin"] = json!("2 mm");
        let mut theirs = base.clone();
        theirs["skip"] = json!([[-1, 0]]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["margin"], &m.value["skip"]),
            (&json!("2 mm"), &json!([[-1, 0]]))
        );
        let mut o = base.clone();
        o["skip"] = json!([[1, 1]]);
        let m = merge(Some(&base), &o, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/skip"]);
    }

    #[test]
    fn a_holes_places_merge_per_place() {
        let base = json!({"format": 26, "kind": "ryucad.feature", "type": "hole",
            "form": "simple", "diameter": "5 mm", "depth": "through_all", "targets": ["b"],
            "places": {"a": {"at": {"feature": "p1"}}}});
        let mut ours = base.clone();
        ours["places"]["b"] = json!({"at": {"feature": "p2"}});
        let mut theirs = base.clone();
        theirs["places"]["c"] = json!({"at": {"feature": "p3"}});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["places"].as_object().unwrap().len(), 3);
        // One place changed both ways, field by field, is one conflict at
        // the place: a place is one value.
        let mut o = base.clone();
        o["places"]["a"]["direction"] = json!("x");
        let mut t = base.clone();
        t["places"]["a"]["reverse"] = json!(true);
        let m = merge(Some(&base), &o, &t);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/places/a"]);
    }

    #[test]
    fn a_holes_thread_merges_as_one_value() {
        let base = json!({"format": 23, "kind": "ryucad.feature", "type": "hole", "sketch": "s",
                          "form": "simple", "thread": {"standard": "iso_metric", "size": "M6"},
                          "depth": "through_all", "targets": ["b"]});
        let mut ours = base.clone();
        ours["thread"] = json!({"standard": "iso_metric", "size": "M8"});
        let mut theirs = base.clone();
        theirs["thread"] = json!({"standard": "iso_metric", "size": "M6", "pitch": "0.75 mm"});
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(
            at,
            ["/thread"],
            "M8 with M6's fine pitch would be no thread at all"
        );
        // Changed on one side, it is taken whole; other keys merge as before.
        let mut theirs = base.clone();
        theirs["depth"] = json!({"blind": "10 mm"});
        theirs["thread"]["depth"] = json!("8 mm");
        let mut ours = base.clone();
        ours["fit"] = json!("H7");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (
                &m.value["thread"]["depth"],
                &m.value["fit"],
                &m.value["depth"]
            ),
            (&json!("8 mm"), &json!("H7"), &json!({"blind": "10 mm"}))
        );
    }

    #[test]
    fn a_thickens_from_is_one_value_and_a_fills_sides_one_sequence() {
        const A: &str = "0123456789abcdef0123456789abcdef";
        let n = crate::doc::surface::FORMAT;
        let th = |from: Value, front: &str| {
            json!({"format": n, "kind": "ryucad.feature",
            "type": "thicken", "from": from, "front": front, "back": "0 mm", "operation": "new"})
        };
        let face = json!({"faces": [{"feature": "b", "name": A}]});
        // One side moves to faces, the other changes the front: both taken.
        let m = merge(
            Some(&th(json!({"sheet": "s"}), "1 mm")),
            &th(face.clone(), "1 mm"),
            &th(json!({"sheet": "s"}), "2 mm"),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["from"], &m.value["front"]),
            (&face, &json!("2 mm"))
        );
        // Both change the source: one conflict at /from, never inside it.
        let m = merge(
            Some(&th(json!({"sheet": "s"}), "1 mm")),
            &th(face, "1 mm"),
            &th(json!({"sheet": "t"}), "1 mm"),
        );
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/from"]);
        // A fill's sides changed on both sides conflict once, as a sequence.
        let fill = |c: &str| {
            json!({"format": n, "kind": "ryucad.feature", "type": "fill",
            "sides": [{"curve": c}, {"curve": "y"}, {"curve": "z"}],
            "tolerance": "0.001 mm", "angle": "1 deg"})
        };
        let m = merge(Some(&fill("x")), &fill("u"), &fill("v"));
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/sides"]);
    }

    #[test]
    fn a_shells_open_faces_and_groups_are_one_value_each() {
        let n = |i: u8| json!({"feature": "base", "name": format!("{i:032x}")});
        let shell = |extra: Value| {
            let mut v = json!({"format": 9, "kind": "ryucad.feature", "type": "shell",
                               "target": "base", "thickness": "2 mm", "open": [n(1)]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = shell(json!({}));
        // One side thickens the wall, the other opens a second face: both.
        let m = merge(
            Some(&base),
            &shell(json!({"thickness": "3 mm"})),
            &shell(json!({"open": [n(1), n(2)]})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["thickness"], &m.value["open"]),
            (&json!("3 mm"), &json!([n(1), n(2)]))
        );
        // Both change the open faces: one conflict, the whole list.
        let m = merge(
            Some(&base),
            &shell(json!({"open": [n(2)]})),
            &shell(json!({"open": [n(3)]})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/open"]);
        // Both give a face a wall of its own: one conflict, every group.
        let g = |t: &str| json!([{"thickness": t, "faces": [n(4)]}]);
        let m = merge(
            Some(&base),
            &shell(json!({"faces": g("4 mm")})),
            &shell(json!({"faces": g("5 mm")})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/faces"]);
    }

    #[test]
    fn a_projects_files_merge_as_git_merges_them_with_the_driver() {
        let params = |wall: &str, rib: &str| -> Vec<u8> {
            crate::doc::canonical::to_string(&json!({"format": 1, "kind": "ryucad.parameters",
                "parameters": {"wall": wall, "rib": rib}}))
            .into_bytes()
        };
        let files = |list: &[(&str, &[u8])]| -> crate::activity::Files {
            list.iter()
                .map(|(p, b)| (p.to_string(), b.to_vec().into()))
                .collect()
        };
        let p = "parts/p/parameters.json";
        let q = "parts/q/parameters.json";
        let (attrs, step) = (".gitattributes", "imports/a.step");
        let base = files(&[
            (p, &params("1 mm", "1 mm")),
            (q, &params("1 mm", "1 mm")),
            ("parts/gone/part.json", b"x"),
            ("parts/kept/part.json", b"x"),
            (attrs, b"a\nb\nc\n"),
            (step, b"base"),
        ]);
        let ours = files(&[
            // Disjoint edits merge by value; the same edit on q conflicts.
            (p, &params("2 mm", "1 mm")),
            (q, &params("2 mm", "1 mm")),
            ("parts/kept/part.json", b"changed"),
            (attrs, b"a\nours\nc\n"),
            (step, b"ours"),
            ("parts/new/part.json", b"ours'"),
        ]);
        let theirs = files(&[
            (p, &params("1 mm", "3 mm")),
            (q, &params("3 mm", "1 mm")),
            ("parts/gone/part.json", b"x"),
            (attrs, b"a\nb\nc\nd\n"),
            (step, b"theirs"),
        ]);
        let m = files_merged(&base, &ours, &theirs);
        let read = |path: &str| -> Value { serde_json::from_slice(&m.files[path]).unwrap() };
        assert_eq!(
            read(p)["parameters"],
            json!({"wall": "2 mm", "rib": "3 mm"})
        );
        assert!(read(q)["conflicts"]["/parameters/wall"].is_object());
        // Deleted by ours and unchanged by theirs; added by ours alone.
        assert!(!m.files.contains_key("parts/gone/part.json"));
        assert_eq!(&m.files["parts/new/part.json"][..], b"ours'");
        // Changed by ours, deleted by theirs: kept, and unmerged.
        assert_eq!(&m.files["parts/kept/part.json"][..], b"changed");
        let kept = &m.unmerged["parts/kept/part.json"];
        assert_eq!(
            (kept.ours.as_deref(), kept.theirs.as_deref()),
            (Some(&b"changed"[..]), None)
        );
        // Lines merge as lines; imported bytes stay ours, unmerged.
        assert_eq!(&m.files[attrs][..], b"a\nours\nc\nd\n");
        assert_eq!(&m.files[step][..], b"ours");
        let unmerged: Vec<&String> = m.unmerged.keys().collect();
        assert_eq!(unmerged, [step, "parts/kept/part.json", q]);
        // Which files the driver takes.
        for (path, yes) in [
            ("ryucad.json", true),
            ("ryupdm.json", true),
            ("materials.json", true),
            ("ryucad.lock", true),
            ("parameters.json", true),
            ("parts/p/parameters.json", true),
            ("parts/p/features/b.json", true),
            ("releases/p/A.json", true),
            (".gitattributes", false),
            ("imports/a.step", false),
        ] {
            assert_eq!(driven(path), yes, "{path}");
        }
    }

    fn feature_json(radius: &str, x: [i64; 3]) -> Value {
        json!({
            "format": 1, "kind": "ryucad.feature", "type": "cylinder",
            "params": {"height": "40 mm", "radius": radius},
            "placement": {"origin": ["0 mm", "0 mm", "0 mm"], "x": x, "z": [0, 0, 1]},
        })
    }

    #[test]
    fn values_one_side_changed_merge() {
        let base = feature_json("10 mm", [1, 0, 0]);
        let ours = feature_json("12 mm", [1, 0, 0]);
        let theirs = feature_json("10 mm", [0, 1, 0]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value, feature_json("12 mm", [0, 1, 0]));
        // No change on one side gives the other.
        assert_eq!(merge(Some(&base), &base, &theirs).value, theirs);
        assert_eq!(merge(Some(&base), &ours, &base).value, ours);
        // The same change on both sides is that change.
        assert_eq!(merge(Some(&base), &ours, &ours).value, ours);
    }

    #[test]
    fn a_distances_body_and_chord_merge_by_key() {
        let base = json!({"format": 36, "kind": "ryucad.feature", "type": "field",
            "node": {"node": "offset", "by": "-1 mm",
                     "of": {"node": "distance", "body": "bracket"}}});
        let mut ours = base.clone();
        ours["node"]["of"]["chord"] = json!("0.02 mm");
        let mut theirs = base.clone();
        theirs["node"]["by"] = json!("-0.6 mm");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["node"]["of"]["chord"], json!("0.02 mm"));
        assert_eq!(m.value["node"]["by"], json!("-0.6 mm"));
    }

    #[test]
    fn a_field_nodes_kind_is_one_value() {
        let f = |inner: Value| {
            json!({"format": 36, "kind": "ryucad.feature", "type": "field",
                   "node": {"node": "intersect", "of": [inner,
                            {"node": "box", "size": ["1 mm", "1 mm", "1 mm"]}]}})
        };
        let ball = json!({"node": "ball", "radius": "1 mm"});
        let base = f(json!({"node": "sheet", "thickness": "1 mm", "of": ball}));
        // Ours thickens the sheet, theirs makes it a solid: one conflict at
        // the node, never inside it.
        let ours = f(json!({"node": "sheet", "thickness": "2 mm", "of": ball}));
        let theirs = f(json!({"node": "solid", "of": ball}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/node/of/0"]);
        assert_eq!(m.value, ours);
        // Different fields of the same nodes merge.
        let theirs = f(json!({"node": "sheet", "thickness": "1 mm",
                              "of": {"node": "ball", "radius": "3 mm"}}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["node"]["of"][0]["thickness"], json!("2 mm"));
        assert_eq!(m.value["node"]["of"][0]["of"]["radius"], json!("3 mm"));
        // A changed tag on one side only wins whole.
        let theirs = f(json!({"node": "solid", "of": ball}));
        let m = merge(Some(&base), &base, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value, theirs);
    }

    #[test]
    fn values_changed_differently_conflict_with_ours_in_place() {
        let base = feature_json("10 mm", [1, 0, 0]);
        let ours = feature_json("12 mm", [1, 0, 0]);
        let theirs = feature_json("15 mm", [1, 0, 0]);
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.value, ours);
        assert_eq!(
            m.to_json()[CONFLICTS],
            json!({"/params/radius": {"base": "10 mm", "kind": "value",
                                      "ours": "12 mm", "theirs": "15 mm"}})
        );
        // An array is one value.
        let theirs = feature_json("10 mm", [0, 1, 0]);
        let ours = feature_json("10 mm", [0, 0, 1]);
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/placement/x"]);
        // Removed on one side, changed on the other: the removing side has
        // no value.
        let mut gone = base.clone();
        gone["params"].as_object_mut().unwrap().remove("radius");
        let changed = feature_json("11 mm", [1, 0, 0]);
        let m = merge(Some(&base), &gone, &changed);
        let c = &m.conflicts["/params/radius"];
        assert_eq!((c.kind, c.ours.as_ref()), (Kind::Value, None));
        assert!(m.value["params"].get("radius").is_none());
        assert_eq!(record(&m.to_json()), m.conflicts);
    }

    #[test]
    fn references_are_one_value() {
        let at = |name: &str| {
            json!({
                "format": 2, "kind": "ryucad.feature", "type": "extrude", "sketch": "s1",
                "extent": {"type": "up_to", "target": {"feature": "box1", "name": name}},
            })
        };
        let a = "0".repeat(32);
        let (b, c) = ("1".repeat(32), "2".repeat(32));
        let m = merge(Some(&at(&a)), &at(&b), &at(&c));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/extent/target"]);
    }

    #[test]
    fn a_mates_limits_merge_per_value_each_range_as_one() {
        let mate = |limits: Value, angle: Option<&str>| {
            let mut v = json!({
                "format": 22, "kind": "ryucad.feature", "type": "mate", "form": "cylindrical",
                "a": {"instance": ["base"], "at": "origin"},
                "b": {"instance": ["pin"], "at": "origin"}, "limits": limits,
            });
            if let Some(a) = angle {
                v["angle"] = json!(a);
            }
            v
        };
        let base = mate(json!({"angle": {"min": "-6 deg", "max": "6 deg"}}), None);
        // Different bounds of one range: a conflict there.
        let m = merge(
            Some(&base),
            &mate(json!({"angle": {"min": "-6 deg", "max": "8 deg"}}), None),
            &mate(json!({"angle": {"min": "-8 deg", "max": "6 deg"}}), None),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/limits/angle"]);
        // A range on one side, the other value's range on the other: both.
        let m = merge(
            Some(&base),
            &mate(json!({"angle": {"min": "-6 deg", "max": "8 deg"}}), None),
            &mate(
                json!({"angle": {"min": "-6 deg", "max": "6 deg"},
                         "distance": {"max": "5 mm"}}),
                None,
            ),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["limits"],
            json!({"angle": {"min": "-6 deg", "max": "8 deg"}, "distance": {"max": "5 mm"}})
        );
        // Limits added on one side, an angle on the other: format 22.
        let mut plain = base.clone();
        plain.as_object_mut().unwrap().remove("limits");
        plain["format"] = json!(4);
        let m = merge(Some(&plain), &base, &{
            let mut t = plain.clone();
            t["angle"] = json!("3 deg");
            t
        });
        assert!(m.is_clean());
        assert_eq!(m.value["format"], 22);
    }

    #[test]
    fn connectors_are_one_value_and_forms_merge_with_other_edits() {
        let mate = |offset: &str, angle: &str, form: &str| {
            json!({
                "format": 4, "kind": "ryucad.feature", "type": "mate", "form": form,
                "a": {"instance": ["base"], "at": "origin",
                      "offset": {"origin": [offset, "0 mm", "0 mm"]}},
                "b": {"instance": ["pin"], "at": "origin"}, "angle": angle,
            })
        };
        let base = mate("20 mm", "0 deg", "revolute");
        // An offset on one side, the angle on the other: both stay.
        let m = merge(
            Some(&base),
            &mate("30 mm", "0 deg", "revolute"),
            &mate("20 mm", "10 deg", "revolute"),
        );
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value, mate("30 mm", "10 deg", "revolute"));
        // The connector changed both ways: one conflict, the whole
        // connector.
        let mut theirs = mate("20 mm", "0 deg", "revolute");
        theirs["a"]["at"] = json!({"feature": "slab", "name": "0".repeat(32)});
        let m = merge(Some(&base), &mate("30 mm", "0 deg", "revolute"), &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/a"]);
        // The form changed on both sides: a conflict at /form.
        let m = merge(
            Some(&base),
            &mate("20 mm", "0 deg", "cylindrical"),
            &mate("20 mm", "0 deg", "planar"),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/form"]);
        assert!(is_connector(&base["a"]) && !is_connector(&base));
    }

    #[test]
    fn a_connectors_turns_merge_as_one_value() {
        let side = |turns: Value| {
            json!({"format": 30, "kind": "ryucad.feature", "type": "mate", "form": "fastened",
                   "a": {"instance": ["p"], "at": "origin", "offset": {"rotate": turns}},
                   "b": {"instance": ["q"], "at": "origin"}})
        };
        let base = side(json!([{"about": "x", "angle": "90 deg"}]));
        let ours =
            side(json!([{"about": "x", "angle": "90 deg"}, {"about": "z", "angle": "5 deg"}]));
        let theirs = side(json!([{"about": "y", "angle": "90 deg"}]));
        assert!(is_connector(&ours["a"]));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/a"]);
        // One side alone turns it: that side's turns, whole.
        let m = merge(Some(&base), &ours, &base);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value, ours);
    }

    #[test]
    fn a_lofts_sections_are_one_value_and_its_tangents_merge_by_field() {
        let loft = |extra: Value| {
            let mut v = json!({"format": 8, "kind": "ryucad.feature", "type": "loft",
                "sections": [{"sketch": "a"}, {"sketch": "b"}],
                "start_tangent": {"direction": "normal"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = loft(json!({}));
        // One side pins a section's start, the other adds a section: one
        // conflict, the whole sequence.
        let ours = loft(json!({"sections": [{"sketch": "a", "loops": ["p2"]}, {"sketch": "b"}]}));
        let theirs = loft(json!({"sections": [{"sketch": "a"}, {"sketch": "b"}, {"sketch": "c"}]}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/sections"]);
        // One side weights the start tangent, the other turns it to z, and
        // a third field joins: all three.
        let ours = loft(json!({"start_tangent": {"direction": "normal", "weight": "2"}}));
        let theirs = loft(
            json!({"start_tangent": {"direction": "z"}, "operation": "join",
                                 "targets": ["s"]}),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["start_tangent"],
            json!({"direction": "z", "weight": "2"})
        );
        assert_eq!(m.value["operation"], "join");
        // Both sides change one section list alike: clean.
        let both = loft(json!({"sections": [{"sketch": "b"}, {"sketch": "a"}]}));
        assert!(merge(Some(&base), &both, &both).is_clean());
    }

    #[test]
    fn a_planars_profile_is_one_value_and_a_surface_flag_merges_per_key() {
        let base = json!({"format": 12, "kind": "ryucad.feature", "type": "planar",
                          "profile": {"sketch": "s", "loops": ["l1"]}});
        let mut ours = base.clone();
        ours["profile"]["loops"] = json!(["l2"]);
        let mut theirs = base.clone();
        theirs["profile"]["sketch"] = json!("t");
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/profile"]);
        // A surface flag one side sets and a length the other changes.
        let base = json!({"format": 2, "kind": "ryucad.feature", "type": "extrude",
                          "sketch": "s", "extent": {"type": "blind", "length": "20 mm"}});
        let mut ours = base.clone();
        ours["surface"] = json!(true);
        ours["format"] = json!(12);
        let mut theirs = base.clone();
        theirs["extent"]["length"] = json!("30 mm");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["surface"], true);
        assert_eq!(m.value["format"], 12);
        assert_eq!(m.value["extent"]["length"], "30 mm");
    }

    #[test]
    fn a_sweeps_profile_is_one_value_and_its_law_goes_with_its_direction() {
        let sweep = |extra: Value| {
            let mut v = json!({"format": 8, "kind": "ryucad.feature", "type": "sweep",
                "profile": {"sketch": "s"}, "path": {"feature": "h1"}, "law": "minimal"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = sweep(json!({}));
        // One side twists it, the other scales it: both.
        let m = merge(
            Some(&base),
            &sweep(json!({"twist": "90 deg"})),
            &sweep(json!({"scale": "0.5"})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["twist"], &m.value["scale"]),
            (&json!("90 deg"), &json!("0.5"))
        );
        // One narrows the profile's loops, the other takes another sketch:
        // one conflict, the whole profile.
        let ours = sweep(json!({"profile": {"sketch": "s", "loops": ["l1"]}}));
        let theirs = sweep(json!({"profile": {"sketch": "t"}}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/profile"]);
        // One makes it binormal about z, the other about x: the law and
        // the direction conflict together.
        let ours = sweep(json!({"law": "binormal", "direction": "z"}));
        let theirs = sweep(json!({"law": "binormal", "direction": "x"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/direction", "/law"]
        );
        // Binormal on one side alone: its direction comes with it.
        let m = merge(Some(&base), &ours, &sweep(json!({"twist": "1 deg"})));
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["law"], &m.value["direction"]),
            (&json!("binormal"), &json!("z"))
        );
        // Back to minimal on one side, a new direction on the other: the
        // pair conflicts rather than leaving a direction minimal can't take.
        let base = sweep(json!({"law": "binormal", "direction": "z"}));
        let m = merge(
            Some(&base),
            &sweep(json!({})),
            &sweep(json!({"law": "binormal", "direction": "y"})),
        );
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/direction", "/law"]
        );
    }

    #[test]
    fn a_paths_segments_are_one_value() {
        let path = |segments: Value, extra: Value| {
            let mut v = json!({"format": 7, "kind": "ryucad.feature", "type": "path",
                "segments": segments});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let (a, b) = (
            json!({"feature": "s", "entity": "l1"}),
            json!({"feature": "h1"}),
        );
        let base = path(json!([a, b]), json!({}));
        // One side reorders them, the other turns the path round: both.
        let ours = path(json!([b, a]), json!({}));
        let theirs = path(json!([a, b]), json!({"reverse": true}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["segments"], json!([b, a]));
        assert_eq!(m.value["reverse"], true);
        // Each changes them: one conflict, the whole list.
        let theirs = path(json!([a]), json!({}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/segments"]);
    }

    #[test]
    fn a_coordinate_systems_turns_are_one_value() {
        let cs = |extra: Value| {
            let mut v = json!({"format": 33, "kind": "ryucad.feature",
                "type": "coordinate_system", "by": "offset", "from": "world",
                "translate": ["0 mm", "0 mm", "5 mm"],
                "rotate": [{"about": "z", "angle": "90 deg"}]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = cs(json!({}));
        // One side turns it further, the other moves it: both land.
        let ours = cs(json!({"rotate": [{"about": "z", "angle": "90 deg"},
                                        {"about": "x", "angle": "10 deg"}]}));
        let theirs = cs(json!({"translate": ["0 mm", "0 mm", "8 mm"]}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["rotate"], ours["rotate"]);
        assert_eq!(m.value["translate"][2], "8 mm");
        // Both turn it, differently: one conflict at /rotate, never inside.
        let ours = cs(json!({"rotate": [{"about": "z", "angle": "60 deg"}]}));
        let theirs = cs(json!({"rotate": [{"about": "z", "angle": "45 deg"}]}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/rotate"]);
    }

    #[test]
    fn datums_merge_by_field_and_their_construction_is_one_value() {
        let plane = |by: &str, extra: Value| {
            let mut v = json!({"format": 7, "kind": "ryucad.feature", "type": "plane", "by": by,
                "from": {"feature": "d0"}, "distance": "5 mm"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = plane("offset", json!({}));
        // One side moves it, the other turns it over: both land.
        let ours = plane("offset", json!({"distance": "8 mm"}));
        let theirs = plane("offset", json!({"flip": true}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["distance"], &m.value["flip"]),
            (&json!("8 mm"), &json!(true))
        );
        // A plane it now starts from is one value, never field by field.
        let ours = plane("offset", json!({"from": {"feature": "d1"}}));
        let theirs = plane("offset", json!({"from": {"feature": "s", "entity": "l1"}}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/from"]);
        // Built another way on one side: the whole file is that side's,
        // and built another way on both is one conflict.
        let ours = plane("three_points", json!({"points": ["origin", "x", "y"]}));
        let ours = {
            let mut o = ours;
            o.as_object_mut().unwrap().remove("from");
            o.as_object_mut().unwrap().remove("distance");
            o
        };
        let theirs = plane("offset", json!({"distance": "9 mm"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), [""]);
        let m = merge(Some(&base), &ours, &base);
        assert!(m.is_clean());
        assert_eq!(m.value["by"], "three_points");
        assert!(m.value.get("distance").is_none());
    }

    #[test]
    fn a_type_change_makes_the_file_one_value() {
        let base = feature_json("10 mm", [1, 0, 0]);
        let mut sphere = json!({
            "format": 1, "kind": "ryucad.feature", "type": "sphere",
            "params": {"radius": "10 mm"},
            "placement": base["placement"].clone(),
        });
        let theirs = feature_json("15 mm", [1, 0, 0]);
        let m = merge(Some(&base), &sphere, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), [""]);
        assert_eq!(m.value, sphere);
        // Changed on one side only, it is that side.
        assert!(merge(Some(&base), &sphere, &base).is_clean());
        // Two files added at one path: an ID collision, unless the same.
        sphere["params"]["radius"] = json!("11 mm");
        let m = merge(None, &sphere, &theirs);
        assert_eq!(m.conflicts[""].kind, Kind::IdCollision);
        assert_eq!(m.conflicts[""].base, None);
        assert_eq!(m.conflicts[""].theirs.as_ref(), Some(&theirs));
        assert!(merge(None, &theirs, &theirs).is_clean());
    }

    #[test]
    fn approvals_merge_rules_whole_and_keys_per_key() {
        let cfg = |rules: Value, keys: Value| {
            json!({"approvals": {"keys": keys, "rules": rules}, "format": 2,
                   "kind": "ryupdm.config"})
        };
        let one = json!([{"count": 1, "from": ["alice"], "parts": ["*"]}]);
        let two = json!([{"count": 2, "from": ["alice", "bob"], "parts": ["*"]}]);
        let three = json!([{"count": 1, "from": ["carol"], "parts": ["*"]}]);
        let base = cfg(one.clone(), json!({"aaaaaaaaaaaaaaaa": "k1"}));
        let ours = cfg(
            two.clone(),
            json!({"aaaaaaaaaaaaaaaa": "k1", "bbbbbbbbbbbbbbbb": "k2"}),
        );
        let theirs = cfg(
            one.clone(),
            json!({"aaaaaaaaaaaaaaaa": "k1", "cccccccccccccccc": "k3"}),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["approvals"]["rules"], two);
        assert_eq!(
            m.value["approvals"]["keys"],
            json!({"aaaaaaaaaaaaaaaa": "k1", "bbbbbbbbbbbbbbbb": "k2", "cccccccccccccccc": "k3"})
        );
        // Both sides changing the rules differently: one conflict, the list whole.
        let theirs = cfg(three, json!({"aaaaaaaaaaaaaaaa": "k1"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/approvals/rules"]);
        // A side without approvals (format 1) merged with one adding them.
        let plain = json!({"format": 1, "kind": "ryupdm.config"});
        let m = merge(Some(&plain), &plain, &base);
        assert!(m.is_clean());
        assert_eq!(
            (&m.value["format"], &m.value["approvals"]["rules"]),
            (&json!(2), &one)
        );
    }

    #[test]
    fn a_revocation_merges_with_new_rules_and_takes_format_3() {
        let key = "ab".repeat(32);
        let cfg = |format: u64, rules: Value, entry: Value| {
            json!({"approvals": {"keys": {"aaaaaaaaaaaaaaaa": entry}, "rules": rules},
                   "format": format, "kind": "ryupdm.config"})
        };
        let one = json!([{"count": 1, "from": ["alice"], "parts": ["*"]}]);
        let team = json!([{"count": 1, "from": ["@acme/qa"], "parts": ["*"]}]);
        let base = cfg(2, one.clone(), json!(key));
        // Ours revokes the key; theirs names a team instead of alice.
        let ours = cfg(3, one, json!({"key": key, "revoked": "2026-11-10"}));
        let theirs = cfg(3, team.clone(), json!(key));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["format"], 3);
        assert_eq!(m.value["approvals"]["rules"], team);
        assert_eq!(
            m.value["approvals"]["keys"]["aaaaaaaaaaaaaaaa"]["revoked"],
            "2026-11-10"
        );
        // Both revoking on different days: one conflict, at the key.
        let later = cfg(
            3,
            json!([{"count": 1, "from": ["alice"], "parts": ["*"]}]),
            json!({"key": key, "revoked": "2026-11-11"}),
        );
        let m = merge(Some(&base), &ours, &later);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/approvals/keys/aaaaaaaaaaaaaaaa"]
        );
    }

    #[test]
    fn other_kinds_merge_per_key() {
        let params = |p: Value| json!({"format": 1, "kind": "ryucad.parameters", "parameters": p});
        let base = params(json!({"wall": "3 mm", "hole": "wall * 2"}));
        let ours = params(json!({"wall": "4 mm", "hole": "wall * 2", "gap": "1 mm"}));
        let theirs = params(json!({"wall": "3 mm", "slot": "2 mm"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean());
        assert_eq!(
            m.value["parameters"],
            json!({"wall": "4 mm", "gap": "1 mm", "slot": "2 mm"})
        );
        // Both adding one name differently is a value conflict.
        let a = params(json!({"wall": "3 mm", "hole": "wall * 2", "gap": "1 mm"}));
        let b = params(json!({"wall": "3 mm", "hole": "wall * 2", "gap": "2 mm"}));
        let m = merge(Some(&base), &a, &b);
        let c = &m.conflicts["/parameters/gap"];
        assert_eq!((c.kind, c.base.as_ref()), (Kind::Value, None));
        let unit = |u: &str| json!({"default_unit": u, "format": 1, "kind": "ryucad.project"});
        let m = merge(Some(&unit("mm")), &unit("in"), &unit("cm"));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/default_unit"]);
        // Keys with `/` and `~` are escaped in pointers.
        let odd = |v: &str| json!({"format": 1, "kind": "ryupdm.config", "a/b~c": v});
        let m = merge(Some(&odd("1")), &odd("2"), &odd("3"));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/a~1b~0c"]);
        assert_eq!(unescape("a~1b~0c"), "a/b~c");
    }

    #[test]
    fn release_records_are_whole_files() {
        let rec = |hash: &str| json!({"format": 1, "kind": "ryupdm.release", "label": "A", "content": hash});
        let m = merge(None, &rec("aa"), &rec("bb"));
        assert_eq!(m.conflicts[""].kind, Kind::IdCollision);
        assert!(merge(None, &rec("aa"), &rec("aa")).is_clean());
    }

    /// Merges three feature lists.
    fn lists(base: &[&str], ours: &[&str], theirs: &[&str]) -> (Vec<String>, Vec<String>) {
        let s = |l: &[&str]| -> Vec<String> { l.iter().map(|x| x.to_string()).collect() };
        let mut walk = Walk::default();
        let out = order(&mut walk, &s(base), &s(ours), &s(theirs));
        (out, walk.conflicts.keys().cloned().collect())
    }

    #[test]
    fn lists_merge_by_identity() {
        let ok = |b: &[&str], o: &[&str], t: &[&str], want: &[&str]| {
            let (out, conflicts) = lists(b, o, t);
            assert_eq!(out, want, "{b:?} {o:?} {t:?}");
            assert!(conflicts.is_empty(), "{conflicts:?}");
        };
        // Additions on both sides, after what they follow there.
        ok(
            &["a", "b"],
            &["a", "x", "b"],
            &["a", "b", "y"],
            &["a", "x", "b", "y"],
        );
        // At one spot: ours first, then theirs.
        ok(
            &["a", "b"],
            &["a", "x", "b"],
            &["a", "y", "b"],
            &["a", "x", "y", "b"],
        );
        ok(&["a"], &["x", "a"], &["y", "z", "a"], &["x", "y", "z", "a"]);
        // A chain of additions stays together.
        ok(
            &["a"],
            &["a", "x1", "x2"],
            &["a", "y"],
            &["a", "x1", "x2", "y"],
        );
        // Removals on either side.
        ok(
            &["a", "b", "c"],
            &["a", "c"],
            &["a", "b", "c", "d"],
            &["a", "c", "d"],
        );
        // A move on one side.
        ok(
            &["a", "b", "c"],
            &["c", "a", "b"],
            &["a", "b", "c", "d"],
            &["c", "a", "b", "d"],
        );
        ok(
            &["a", "b", "c"],
            &["a", "b", "c"],
            &["b", "a", "c"],
            &["b", "a", "c"],
        );
        // The same move, or the same addition at one place, on both.
        ok(
            &["a", "b", "c"],
            &["b", "c", "a"],
            &["b", "c", "a"],
            &["b", "c", "a"],
        );
        ok(&["a"], &["a", "x"], &["a", "x"], &["a", "x"]);
        // An addition after a feature the other side removed.
        ok(&["a", "b"], &["a", "b", "x"], &["a"], &["a", "x"]);
        // After a feature the other side moved earlier: still after all
        // that came before it.
        ok(
            &["a", "b", "c"],
            &["c", "a", "b"],
            &["a", "b", "c", "d"],
            &["c", "a", "b", "d"],
        );
        // Both new: a part both sides created.
        ok(&[], &["a"], &["b"], &["a", "b"]);
    }

    #[test]
    fn lists_conflict_on_order() {
        // Moved differently on both sides: ours' place, a conflict.
        let (out, c) = lists(&["a", "b", "c"], &["b", "a", "c"], &["b", "c", "a"]);
        assert_eq!(
            (out, c),
            (
                vec!["b".into(), "a".into(), "c".into()],
                vec!["/features/a".into()]
            )
        );
        // Moved on one side, removed on the other.
        let (out, c) = lists(&["a", "b", "c"], &["c", "a", "b"], &["a", "b"]);
        assert_eq!(
            (out, c),
            (
                vec!["c".into(), "a".into(), "b".into()],
                vec!["/features/c".into()]
            )
        );
        let (out, c) = lists(&["a", "b", "c"], &["a", "b"], &["c", "a", "b"]);
        assert_eq!(
            (out, c),
            (vec!["a".into(), "b".into()], vec!["/features/c".into()])
        );
        // Moves that pull against each other: ours puts b before a, theirs
        // c before b, and base keeps a before c. Placing each alone would
        // undo ours' move silently.
        let (out, c) = lists(&["a", "b", "c"], &["b", "a", "c"], &["a", "c", "b"]);
        assert_eq!(
            (out, c),
            (
                vec!["a".into(), "c".into(), "b".into()],
                vec!["/features/a".into()]
            )
        );
        // Added by both at different places.
        let (out, c) = lists(&["a", "b"], &["x", "a", "b"], &["a", "b", "x"]);
        assert_eq!(
            (out, c),
            (
                vec!["x".into(), "a".into(), "b".into()],
                vec!["/features/x".into()]
            )
        );
        let mut walk = Walk::default();
        let s = |l: &[&str]| -> Vec<String> { l.iter().map(|x| x.to_string()).collect() };
        order(
            &mut walk,
            &s(&["a", "b", "c"]),
            &s(&["b", "a", "c"]),
            &s(&["b", "c", "a"]),
        );
        assert_eq!(
            walk.conflicts["/features/a"].to_json(),
            json!({"kind": "order", "base": {"first": true}, "ours": {"after": "b"},
                   "theirs": {"after": "c"}})
        );
    }

    #[test]
    fn a_part_file_merges_its_list() {
        let part = |f: &[&str]| json!({"features": f, "format": 1, "kind": "ryucad.part"});
        let m = merge(Some(&part(&["a"])), &part(&["a", "x"]), &part(&["y", "a"]));
        assert!(m.is_clean());
        assert_eq!(m.value, part(&["y", "a", "x"]));
        // A list that isn't one is one value.
        let bad = json!({"features": ["a", "a"], "format": 1, "kind": "ryucad.part"});
        let m = merge(Some(&part(&["a"])), &bad, &part(&["b"]));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/features"]);
    }

    #[test]
    fn a_part_kind_merges_by_key_and_sets_the_format() {
        let part = |f: &[&str]| json!({"features": f, "format": 1, "kind": "ryucad.part"});
        let assembly = |f: &[&str]| json!({"features": f, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"});
        // One side makes it an assembly, the other adds a feature.
        let m = merge(Some(&part(&["a"])), &assembly(&["a"]), &part(&["a", "b"]));
        assert!(m.is_clean());
        assert_eq!(m.value, assembly(&["a", "b"]));
        // Theirs took it back to a part: format 1 again.
        let m = merge(
            Some(&assembly(&["a"])),
            &assembly(&["a", "b"]),
            &part(&["a"]),
        );
        assert!(m.is_clean());
        assert_eq!(m.value, part(&["a", "b"]));
    }

    #[test]
    fn item_numbers_merge_per_part_at_format_3() {
        let asm = |f: &[&str], items: Value| {
            let mut v = json!({"features": f, "format": 2, "kind": "ryucad.part",
                               "part_kind": "assembly"});
            if items.as_object().is_some_and(|o| !o.is_empty()) {
                v["items"] = items;
                v["format"] = json!(3);
            }
            v
        };
        let base = asm(&["a"], json!({"plate": 1}));
        // Each side adds a part: both numbers kept, even if they collide
        // (merge status reports that); the base's stays.
        let m = merge(
            Some(&base),
            &asm(&["a", "b"], json!({"plate": 1, "bolt": 2})),
            &asm(&["a", "c"], json!({"plate": 1, "nut": 2})),
        );
        assert!(m.is_clean());
        assert_eq!(m.value["items"], json!({"plate": 1, "bolt": 2, "nut": 2}));
        assert_eq!(m.value["format"], 3);
        // One part numbered differently on each side is a conflict at its key.
        let m = merge(
            Some(&base),
            &asm(&["a"], json!({"plate": 4})),
            &asm(&["a"], json!({"plate": 5})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/items/plate"]);
        // Items gone on one side: format 2 again.
        let m = merge(Some(&base), &asm(&["a"], json!({})), &base);
        assert!(m.is_clean());
        assert_eq!(
            (m.value.get("items"), &m.value["format"]),
            (None, &json!(2))
        );
    }

    /// A sketch on xy with the entities and constraints given.
    fn sketch_json(entities: Value, constraints: Value) -> Value {
        json!({"format": 2, "kind": "ryucad.feature", "type": "sketch", "plane": "xy",
               "entities": entities, "constraints": constraints})
    }

    /// Three points and a line from the first to the second, with a length.
    fn base_sketch() -> Value {
        sketch_json(
            json!({
                "p1": {"type": "point", "m": [0, 0]},
                "p2": {"type": "point", "m": [0.01, 0]},
                "p3": {"type": "point", "m": [0, 0.01]},
                "l1": {"type": "line", "start": "p1", "end": "p2"},
            }),
            json!({"d1": {"type": "length", "a": "l1", "value": "10 mm"}}),
        )
    }

    /// The base sketch with a text `t1` on `p3`.
    fn text_sketch() -> Value {
        let mut v = base_sketch();
        v["entities"]["t1"] =
            json!({"type": "text", "text": "MERRY", "at": "p3", "height": "7 mm"});
        v
    }

    #[test]
    fn a_texts_fields_merge_per_field_and_its_font_is_one_value() {
        let base = text_sketch();
        let mut ours = base.clone();
        ours["entities"]["t1"]["text"] = json!("MERRY CHRISTMAS");
        let mut theirs = base.clone();
        theirs["entities"]["t1"]["height"] = json!("8 mm");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["entities"]["t1"]["text"], "MERRY CHRISTMAS");
        assert_eq!(m.value["entities"]["t1"]["height"], "8 mm");
        // One side's font: all of it, path and hash together.
        let a = "aa".repeat(32);
        let b = "bb".repeat(32);
        let mut base = text_sketch();
        base["entities"]["t1"]["font"] = json!({"file": "fonts/A.ttf", "blake3": a});
        let mut ours = base.clone();
        ours["entities"]["t1"]["font"] = json!({"file": "fonts/B.ttf", "blake3": b});
        let theirs = base.clone();
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean());
        assert_eq!(
            m.value["entities"]["t1"]["font"],
            ours["entities"]["t1"]["font"]
        );
        // Both changed it: one conflict at the font, ours in place.
        let mut theirs = base.clone();
        theirs["entities"]["t1"]["font"] =
            json!({"file": "fonts/A.ttf", "blake3": "cc".repeat(32)});
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/entities/t1/font"]
        );
        assert_eq!(
            m.value["entities"]["t1"]["font"],
            ours["entities"]["t1"]["font"]
        );
    }

    #[test]
    fn a_point_a_text_still_names_comes_back() {
        let base = text_sketch();
        let mut ours = base.clone();
        ours["entities"].as_object_mut().unwrap().remove("p3");
        ours["entities"]["t1"]["at"] = json!("p1");
        let mut theirs = base.clone();
        theirs["entities"]["t1"]["text"] = json!("MERRY CHRISTMAS");
        // Ours moved the text off p3 and removed it, theirs changed the
        // string: both hold, and p3 stays gone.
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert!(m.value["entities"].get("p3").is_none(), "{}", m.value);
        assert_eq!(m.value["entities"]["t1"]["at"], "p1");
        assert_eq!(m.value["entities"]["t1"]["text"], "MERRY CHRISTMAS");
        // Theirs removed p3 while ours kept the text on it.
        let mut ours2 = base.clone();
        ours2["entities"]["t1"]["height"] = json!("9 mm");
        let mut theirs2 = base.clone();
        theirs2["entities"].as_object_mut().unwrap().remove("p3");
        let m = merge(Some(&base), &ours2, &theirs2);
        assert!(
            m.conflicts.contains_key("/entities/p3"),
            "{:?}",
            m.conflicts
        );
        assert_eq!(m.value["entities"]["p3"], base["entities"]["p3"]);
    }

    #[test]
    fn sketches_merge_per_entity_and_constraint() {
        let base = base_sketch();
        let mut ours = base.clone();
        ours["entities"]["p4"] = json!({"type": "point", "m": [0.02, 0]});
        ours["entities"]["l2"] = json!({"type": "line", "start": "p2", "end": "p4"});
        ours["constraints"]["c1"] = json!({"type": "horizontal", "a": "l2"});
        ours["entities"]["l1"]["construction"] = json!(true);
        let mut theirs = base.clone();
        theirs["entities"]["p5"] = json!({"type": "point", "m": [0, 0.02]});
        theirs["constraints"]["d1"]["value"] = json!("wall * 2");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        let e = &m.value["entities"];
        assert_eq!(e["p4"], ours["entities"]["p4"]);
        assert_eq!(e["p5"], theirs["entities"]["p5"]);
        assert_eq!(e["l1"]["construction"], true);
        assert_eq!(m.value["constraints"]["d1"]["value"], "wall * 2");
        assert_eq!(m.value["constraints"]["c1"]["a"], "l2");
        // A dimension changed differently on both sides conflicts.
        ours["constraints"]["d1"]["value"] = json!("12 mm");
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/constraints/d1/value"]
        );
        assert_eq!(m.value["constraints"]["d1"]["value"], "12 mm");
        // So does the plane.
        let mut a = base.clone();
        a["plane"] = json!("yz");
        let mut b = base.clone();
        b["plane"] = json!("zx");
        assert_eq!(
            merge(Some(&base), &a, &b)
                .conflicts
                .keys()
                .collect::<Vec<_>>(),
            ["/plane"]
        );
    }

    #[test]
    fn positions_never_conflict() {
        let base = base_sketch();
        let mut ours = base.clone();
        let mut theirs = base.clone();
        ours["entities"]["p1"]["m"] = json!([0.001, 0]);
        theirs["entities"]["p1"]["m"] = json!([0.002, 0]);
        theirs["entities"]["p2"]["m"] = json!([0.011, 0]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        // Ours where both moved it; theirs where only it did.
        assert_eq!(m.value["entities"]["p1"]["m"], json!([0.001, 0]));
        assert_eq!(m.value["entities"]["p2"]["m"], json!([0.011, 0]));
        // A point both moved and one side made construction: still per field.
        theirs["entities"]["p1"]["construction"] = json!(true);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean());
        assert_eq!(
            m.value["entities"]["p1"],
            json!({"type": "point", "m": [0.001, 0], "construction": true})
        );
    }

    #[test]
    fn a_member_whose_type_changes_is_one_value() {
        let base = base_sketch();
        let mut ours = base.clone();
        ours["constraints"]["d1"]["type"] = json!("distance");
        let mut theirs = base.clone();
        theirs["constraints"]["d1"]["value"] = json!("20 mm");
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/constraints/d1"]);
        assert_eq!(m.value["constraints"]["d1"], ours["constraints"]["d1"]);
        // A side that only moved it doesn't stand in the way.
        let mut ours = base.clone();
        ours["entities"]["p3"] = json!({"type": "circle", "m": [0, 0.01], "r_m": 0.002});
        let mut theirs = base.clone();
        theirs["entities"]["p3"]["m"] = json!([0, 0.02]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["entities"]["p3"],
            json!({"type": "circle", "m": [0, 0.02], "r_m": 0.002})
        );
    }

    #[test]
    fn a_member_only_moved_follows_its_removal() {
        let base = base_sketch();
        let mut ours = base.clone();
        ours["entities"].as_object_mut().unwrap().remove("p3");
        let mut theirs = base.clone();
        theirs["entities"]["p3"]["m"] = json!([0, 0.02]);
        theirs["constraints"]["d1"]["value"] = json!("12 mm");
        for (o, t) in [(&ours, &theirs), (&theirs, &ours)] {
            let m = merge(Some(&base), o, t);
            assert!(m.is_clean(), "{:?}", m.conflicts);
            assert!(m.value["entities"].get("p3").is_none());
            assert_eq!(m.value["constraints"]["d1"]["value"], "12 mm");
        }
    }

    #[test]
    fn removed_on_one_side_and_edited_or_used_on_the_other() {
        let base = base_sketch();
        // Ours removes the line and its length; theirs makes it construction.
        let mut ours = base.clone();
        ours["entities"].as_object_mut().unwrap().remove("l1");
        ours["constraints"].as_object_mut().unwrap().remove("d1");
        let mut theirs = base.clone();
        theirs["entities"]["l1"]["construction"] = json!(true);
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/entities/l1"]);
        let c = &m.conflicts["/entities/l1"];
        assert_eq!((c.kind, c.ours.as_ref()), (Kind::DeleteEdit, None));
        assert!(m.value["entities"].get("l1").is_none());
        // Theirs removes a point that ours puts a new constraint on: it
        // comes back, as ours has it, with a conflict.
        let mut ours = base.clone();
        ours["constraints"]["c2"] = json!({"type": "fix", "a": "p3"});
        let mut theirs = base.clone();
        theirs["entities"].as_object_mut().unwrap().remove("p3");
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/entities/p3"]);
        assert_eq!(m.conflicts["/entities/p3"].kind, Kind::DeleteEdit);
        assert_eq!(m.value["entities"]["p3"], base["entities"]["p3"]);
        // The other way round, ours' removal stays, and so does the use.
        let m = merge(Some(&base), &theirs, &ours);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/entities/p3"]);
        assert!(m.value["entities"].get("p3").is_none());
        // Theirs removes a line with its points; ours constrains the line:
        // the line comes back, and the points it needs with it.
        let mut theirs = base.clone();
        for e in ["l1", "p1", "p2"] {
            theirs["entities"].as_object_mut().unwrap().remove(e);
        }
        theirs["constraints"].as_object_mut().unwrap().remove("d1");
        let mut ours = base.clone();
        ours["constraints"]["c3"] = json!({"type": "horizontal", "a": "l1"});
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/entities/l1", "/entities/p1", "/entities/p2"]
        );
        for e in ["l1", "p1", "p2"] {
            assert_eq!(m.value["entities"][e], base["entities"][e], "{e}");
        }
        // Removed on both sides is simply gone.
        let m = merge(Some(&base), &theirs, &theirs);
        assert!(m.is_clean());
    }

    #[test]
    fn two_entities_added_under_one_id_collide() {
        let base = base_sketch();
        let mut ours = base.clone();
        ours["entities"]["p7"] = json!({"type": "point", "m": [0, 0]});
        let mut theirs = base.clone();
        theirs["entities"]["p7"] = json!({"type": "point", "m": [0.01, 0]});
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.to_json()[CONFLICTS],
            json!({"/entities/p7": {"kind": "id_collision",
                                    "ours": {"m": [0, 0], "type": "point"},
                                    "theirs": {"m": [0.01, 0], "type": "point"}}})
        );
        assert_eq!(m.value["entities"]["p7"], ours["entities"]["p7"]);
        // The same addition on both sides is no conflict.
        assert!(merge(Some(&base), &ours, &ours).is_clean());
    }

    fn canonical(v: &Value) -> Vec<u8> {
        crate::doc::canonical::to_string(v).into_bytes()
    }

    #[test]
    fn material_libraries_merge_by_material_and_field() {
        let lib = |m: Value| json!({"format": 1, "kind": "ryucad.materials", "materials": m});
        let base = lib(json!({"steel": {"density": "7850 kg/m^3"}}));
        let ours = lib(json!({"steel": {"density": "7850 kg/m^3"},
                              "brass": {"density": "8.5 g/cm^3"}}));
        let theirs = lib(json!({"steel": {"colour": "#888888", "density": "7850 kg/m^3"}}));
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        let both = lib(json!({"brass": {"density": "8.5 g/cm^3"},
                              "steel": {"colour": "#888888", "density": "7850 kg/m^3"}}));
        assert_eq!(out, canonical(&both));
        let other = lib(json!({"steel": {"density": "7.9 g/cm^3"}}));
        let mine = lib(json!({"steel": {"density": "7.8 g/cm^3"}}));
        let (_, o) = bytes(&canonical(&base), &canonical(&mine), &canonical(&other));
        assert_eq!(o, Outcome::Conflicts(1));
        // A newer library than this build reads merges as lines.
        let newer = json!({"format": 2, "kind": "ryucad.materials", "materials": {}});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&theirs)).1,
            Outcome::Text(_)
        ));
    }

    #[test]
    fn components_merge_by_series_size_and_field() {
        let base = json!({"format": 1, "kind": "ryucad.components",
            "series": {"EDLA": {"family": "socket_head_screw",
                "sizes": {"M3": {"head_diameter": "5.5 mm"}}}}});
        let mut ours = base.clone();
        ours["series"]["EDLA"]["sizes"]["M3"]["head_height"] = json!("3 mm");
        let mut theirs = base.clone();
        theirs["series"]["EDLA"]["sizes"]["M4"] = json!({"head_diameter": "7 mm"});
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        let mut both = ours.clone();
        both["series"]["EDLA"]["sizes"]["M4"] = json!({"head_diameter": "7 mm"});
        assert_eq!(out, canonical(&both));
        assert!(driven("components.json"));
    }

    #[test]
    fn hole_standards_merge_by_size_and_field() {
        let base = crate::doc::fixtures::house_standards();
        let mut ours = base.clone();
        ours["fasteners"]["house_cap"]["M5"]["clearance"]["close"] = json!("5.5 mm");
        let mut theirs = base.clone();
        theirs["threads"]["npt"]["1/8"]["tap_drill"] = json!("8.8 mm");
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        let mut both = ours.clone();
        both["threads"]["npt"]["1/8"]["tap_drill"] = json!("8.8 mm");
        assert_eq!(out, canonical(&both));
        assert!(driven("hole_standards.json"));
    }

    #[test]
    fn hole_standards_notes_merge_as_values_and_set_the_format() {
        let base = crate::doc::fixtures::house_standards();
        let mut ours = base.clone();
        ours["format"] = json!(2);
        ours["note"] = json!("house standard HS-12");
        let mut theirs = base.clone();
        theirs["threads"]["npt"]["1/8"]["tap_drill"] = json!("8.8 mm");
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        let mut both = ours.clone();
        both["threads"]["npt"]["1/8"]["tap_drill"] = json!("8.8 mm");
        assert_eq!(out, canonical(&both));
        // Taking the only note out goes back to format 1.
        let (out, _) = bytes(&canonical(&ours), &canonical(&base), &canonical(&ours));
        assert_eq!(out, canonical(&base));
        // Two different notes on one size are one conflict.
        let mut a = ours.clone();
        a["fasteners"]["house_cap"]["M5"]["note"] = json!("HS-12 table 4");
        let mut b = ours.clone();
        b["fasteners"]["house_cap"]["M5"]["note"] = json!("HS-12 table 5");
        let (_, o) = bytes(&canonical(&ours), &canonical(&a), &canonical(&b));
        assert_eq!(o, Outcome::Conflicts(1));
    }

    #[test]
    fn named_views_merge_by_field() {
        let view = |eye: [f64; 3], fov: f64| {
            json!({"eye_m": eye, "format": 1, "fov_deg": fov, "kind": "ryucad.view",
                   "projection": "perspective", "target_m": [0, 0, 0], "up": [0, 0, 1]})
        };
        let base = view([0.1, -0.1, 0.1], 30.0);
        let ours = view([0.2, -0.1, 0.1], 30.0);
        let theirs = view([0.1, -0.1, 0.1], 45.0);
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&view([0.2, -0.1, 0.1], 45.0)));
        // The eye moved both ways is one conflict: a point is one value.
        let other = view([0.1, -0.3, 0.1], 30.0);
        let (_, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&other));
        assert_eq!(o, Outcome::Conflicts(1));
        let newer = json!({"format": 3, "kind": "ryucad.view"});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&theirs)).1,
            Outcome::Text(_)
        ));
    }

    #[test]
    fn explodes_merge_their_steps_as_one_value() {
        let file = |z: &str| {
            json!({"format": 1, "kind": "ryucad.explode", "steps": [
                {"instances": ["lid"], "translate": ["0 mm", "0 mm", z]}
            ]})
        };
        let base = file("40 mm");
        let ours = file("50 mm");
        // One side's change is taken.
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&base));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&ours));
        // Both changing the steps is one conflict, however far apart: the
        // steps are one sequence.
        let theirs = json!({"format": 1, "kind": "ryucad.explode", "steps": [
            {"instances": ["lid"], "translate": ["0 mm", "0 mm", "40 mm"]},
            {"instances": ["base"], "translate": ["0 mm", "0 mm", "-40 mm"]}
        ]});
        let (_, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Conflicts(1));
        let newer = json!({"format": 2, "kind": "ryucad.explode"});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&ours)).1,
            Outcome::Text(_)
        ));
    }

    #[test]
    fn motions_merge_their_drives_as_one_value() {
        let file = |to: &str, steps: u32| {
            json!({"format": 1, "kind": "ryucad.motion", "steps": steps, "drives": [
                {"mate": "hinge", "angle": {"from": "-6 deg", "to": to}}
            ]})
        };
        let base = file("6 deg", 13);
        let ours = file("8 deg", 13);
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&base));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&ours));
        // Steps and drives are separate values: both sides' changes merge.
        let theirs = file("6 deg", 25);
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&file("8 deg", 25)));
        // Both changing the drives is one conflict.
        let (_, o) = bytes(
            &canonical(&base),
            &canonical(&ours),
            &canonical(&file("7 deg", 13)),
        );
        assert_eq!(o, Outcome::Conflicts(1));
        let newer = json!({"format": 2, "kind": "ryucad.motion"});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&ours)).1,
            Outcome::Text(_)
        ));
    }

    #[test]
    fn a_sections_cut_and_a_details_centre_are_one_value_each() {
        let file = |cut: Value, centre: Value| {
            json!({"format": 1, "kind": "ryucad.drawing", "name": "P",
            "sheets": {"s1": {"name": "Sheet 1", "size": "ansi_b"}},
            "views": {
                "v1": {"type": "base", "sheet": "s1", "orient": "top"},
                "v2": {"type": "section", "sheet": "s1", "from": "v1", "label": "A", "cut": cut},
                "v3": {"type": "detail", "sheet": "s1", "from": "v1", "label": "B",
                       "centre": centre, "radius": "4 mm"}
            }})
        };
        let base = file(json!({"plane": "zx"}), json!(["0 mm", "0 mm", "0 mm"]));
        // A plane moved on one side, made points on the other: one conflict.
        let ours = file(
            json!({"plane": "zx", "offset": "5 mm"}),
            json!(["0 mm", "0 mm", "0 mm"]),
        );
        let theirs = file(
            json!({"through": [["0 mm", "0 mm", "0 mm"], ["9 mm", "0 mm", "0 mm"]]}),
            json!(["1 mm", "0 mm", "0 mm"]),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/views/v2/cut"]);
        // A centre moved on one side alone is taken whole.
        let v = &m.value["views"]["v3"]["centre"];
        assert_eq!(v, &json!(["1 mm", "0 mm", "0 mm"]));
    }

    #[test]
    fn annotations_merge_by_member_and_field_a_tolerance_whole() {
        let n = "0123456789abcdef0123456789abcdef";
        let file = |annotations: Value| {
            json!({"format": 1, "kind": "ryucad.drawing", "name": "P",
                "sheets": {"s1": {"name": "Sheet 1", "size": "ansi_b"}},
                "views": {"v1": {"type": "base", "sheet": "s1", "orient": "top"}},
                "annotations": annotations})
        };
        let d = json!({"type": "linear", "view": "v1", "a": format!("b/{n}"), "along": "horizontal",
                       "offset": "10 mm", "tolerance": {"symmetric": "0.1 mm"}});
        let base = file(json!({"d1": d}));
        let mut ours = base.clone();
        ours["annotations"]["d1"]["offset"] = json!("18 mm");
        let mut theirs = base.clone();
        theirs["annotations"]["d1"]["precision"] = json!(3);
        theirs["annotations"]["n1"] = json!({"type": "note", "sheet": "s1", "text": "X"});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["annotations"]["d1"]["offset"], "18 mm");
        assert_eq!(m.value["annotations"]["d1"]["precision"], 3);
        assert_eq!(m.value["annotations"]["n1"]["text"], "X");
        assert!(crate::doc::drawing::DrawingFile::from_json(&m.value).is_ok());
        // Two tolerances: one conflict at the tolerance, never inside it.
        let mut a = base.clone();
        a["annotations"]["d1"]["tolerance"] = json!({"fit": "H7"});
        let mut b = base.clone();
        b["annotations"]["d1"]["tolerance"] = json!({"symmetric": "0.2 mm"});
        let m = merge(Some(&base), &a, &b);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/annotations/d1/tolerance"]
        );
        // A drawing with none on any side keeps none.
        let plain = file(json!({}));
        let mut p = plain.clone();
        p.as_object_mut().unwrap().remove("annotations");
        let m = merge(Some(&p), &p, &p);
        assert!(m.value.get("annotations").is_none());
    }

    #[test]
    fn drawings_merge_by_member_and_field_and_a_retyped_view_whole() {
        let file = |views: Value| {
            json!({"format": 1, "kind": "ryucad.drawing", "name": "P",
                "sheets": {"s1": {"name": "Sheet 1", "size": "ansi_b"}}, "views": views})
        };
        let base = file(json!({
            "v1": {"type": "base", "sheet": "s1", "at": ["100 mm", "100 mm"], "orient": "front"},
            "v2": {"type": "projected", "sheet": "s1", "from": "v1", "side": "top", "offset": "60 mm"}
        }));
        let mut ours = base.clone();
        ours["views"]["v1"]["hidden"] = json!("dashed");
        ours["views"]["v2"]["offset"] = json!("70 mm");
        let mut theirs = base.clone();
        theirs["views"]["v1"]["at"] = json!(["120 mm", "100 mm"]);
        theirs["views"]["v3"] =
            json!({"type": "projected", "sheet": "s1", "from": "v1", "side": "right"});
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        let v = crate::doc::canonical::parse(std::str::from_utf8(&out).unwrap()).unwrap();
        assert_eq!(v["views"]["v1"]["hidden"], "dashed");
        assert_eq!(v["views"]["v1"]["at"], json!(["120 mm", "100 mm"]));
        assert_eq!(v["views"]["v2"]["offset"], "70 mm");
        assert!(crate::doc::drawing::DrawingFile::from_json(&v).is_ok());
        // Both moving one view: one conflict at its `at`.
        let mut moved = base.clone();
        moved["views"]["v1"]["at"] = json!(["90 mm", "100 mm"]);
        let m = merge(Some(&base), &moved, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/views/v1/at"]);
        // A view made another type on one side and changed on the other is
        // one value.
        let mut retyped = base.clone();
        retyped["views"]["v2"] = json!({"type": "auxiliary", "sheet": "s1", "from": "v1",
            "normal_to": {"feature": "b", "name": "0123456789abcdef0123456789abcdef"}});
        let m = merge(Some(&base), &ours, &retyped);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/views/v2"]);
        // Retyped on one side and left alone on the other is that side's
        // (the merge fuzz target's find).
        let m = merge(Some(&base), &base, &retyped);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value, retyped);
        let m = merge(Some(&base), &retyped, &base);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value, retyped);
        // A named orient against a face's is one value.
        let mut normal = base.clone();
        normal["views"]["v1"]["orient"] =
            json!({"normal_to": {"feature": "b", "name": "0123456789abcdef0123456789abcdef"}});
        let mut top = base.clone();
        top["views"]["v1"]["orient"] = json!("top");
        let m = merge(Some(&base), &normal, &top);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/views/v1/orient"]);
    }

    #[test]
    fn manufacture_merges_field_by_field() {
        let file = |m: Value| {
            let mut v = json!({"format": 1, "kind": "ryucad.manufacture"});
            for (k, x) in m.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = file(json!({"process": "cnc"}));
        let ours = file(json!({"process": "cnc", "finish": "anodized"}));
        let theirs = file(json!({"process": "cnc", "material": "Aluminum 6061-T6"}));
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(
            out,
            canonical(&file(json!({"process": "cnc", "finish": "anodized",
                                   "material": "Aluminum 6061-T6"})))
        );
        // One field set two ways is one conflict.
        let a = file(json!({"process": "print"}));
        let b = file(json!({"process": "sheet_metal"}));
        let (_, o) = bytes(&canonical(&base), &canonical(&a), &canonical(&b));
        assert_eq!(o, Outcome::Conflicts(1));
        // A method makes the file format 2 (ryumfg 1), whichever side
        // brings it; two methods are one conflict.
        let made = |method: &str| json!({"format": 2, "kind": "ryucad.manufacture", "method": method, "process": "cnc"});
        let (milled, turned) = (made("milled"), made("turned"));
        let (out, o) = bytes(&canonical(&base), &canonical(&milled), &canonical(&theirs));
        let mut both = milled.clone();
        both["material"] = json!("Aluminum 6061-T6");
        assert_eq!((out, o), (canonical(&both), Outcome::Clean));
        let (_, o) = bytes(&canonical(&base), &canonical(&milled), &canonical(&turned));
        assert_eq!(o, Outcome::Conflicts(1));
        // Cleared again, it is format 1.
        let (out, o) = bytes(&canonical(&milled), &canonical(&base), &canonical(&milled));
        assert_eq!((out, o), (canonical(&base), Outcome::Clean));
        // A newer format than this build reads is merged as text.
        let newer = json!({"format": 3, "kind": "ryucad.manufacture"});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&theirs)).1,
            Outcome::Text(_)
        ));
    }

    #[test]
    fn appearance_merges_by_entry_and_field() {
        let file = |faces: Value| {
            json!({"faces": faces, "format": 1, "kind": "ryucad.appearance",
                   "part": {"colour": "#808080"}})
        };
        let (a, b) = (
            "box/0123456789abcdef0123456789abcdef",
            "box/fedcba9876543210fedcba9876543210",
        );
        let base = file(json!({a: {"colour": "#ff0000"}}));
        // Two people colouring different faces merge cleanly.
        let ours = file(json!({a: {"colour": "#ff0000"}, b: {"colour": "#00ff00"}}));
        let theirs = file(json!({a: {"colour": "#ff0000", "opacity": 0.5}}));
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(
            out,
            canonical(&file(json!({a: {"colour": "#ff0000", "opacity": 0.5},
                                   b: {"colour": "#00ff00"}})))
        );
        // One face coloured two ways is one conflict.
        let other = file(json!({a: {"colour": "#0000ff"}}));
        let mine = file(json!({a: {"colour": "#00ffff"}}));
        let (_, o) = bytes(&canonical(&base), &canonical(&mine), &canonical(&other));
        assert_eq!(o, Outcome::Conflicts(1));
        let newer = json!({"format": 3, "kind": "ryucad.appearance"});
        assert!(matches!(
            bytes(&canonical(&base), &canonical(&newer), &canonical(&theirs)).1,
            Outcome::Text(_)
        ));
        // One side turns the file layer off, the other colours a face:
        // both stay, at format 2; taken out again, format 1.
        let off = json!({"faces": {a: {"colour": "#ff0000"}}, "format": 2,
                         "kind": "ryucad.appearance",
                         "part": {"colour": "#808080", "file_styles": false}});
        let (out, o) = bytes(&canonical(&base), &canonical(&off), &canonical(&ours));
        assert_eq!(o, Outcome::Clean);
        let merged: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(merged["format"], 2);
        assert_eq!(merged["part"]["file_styles"], false);
        assert_eq!(merged["faces"][b]["colour"], "#00ff00");
        let (out, _) = bytes(&canonical(&off), &canonical(&off), &canonical(&base));
        let back: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(back["format"], 1, "{back}");
    }

    #[test]
    fn files_merge_by_bytes() {
        let base = feature_json("10 mm", [1, 0, 0]);
        let ours = feature_json("12 mm", [1, 0, 0]);
        let theirs = feature_json("10 mm", [0, 1, 0]);
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&theirs));
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&feature_json("12 mm", [0, 1, 0])));
        let clash = feature_json("15 mm", [1, 0, 0]);
        let (out, o) = bytes(&canonical(&base), &canonical(&ours), &canonical(&clash));
        assert_eq!(o, Outcome::Conflicts(1));
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(out, canonical(&v));
        assert_eq!(record(&v).len(), 1);
        // An empty base: both added the file.
        let (_, o) = bytes(b"", &canonical(&ours), &canonical(&clash));
        assert_eq!(o, Outcome::Conflicts(1));
        assert_eq!(
            bytes(b"", &canonical(&ours), &canonical(&ours)).1,
            Outcome::Clean
        );
    }

    #[test]
    fn json_written_by_hand_merges_by_value() {
        // Issue #52: one side's file written compactly by an agent, the
        // other's by the CLI, changing different values.
        let base = canonical(&feature_json("10 mm", [1, 0, 0]));
        let ours = serde_json::to_vec(&feature_json("12 mm", [1, 0, 0])).unwrap();
        let theirs = canonical(&feature_json("10 mm", [0, 1, 0]));
        let (out, o) = bytes(&base, &ours, &theirs);
        assert_eq!(o, Outcome::Clean);
        assert_eq!(out, canonical(&feature_json("12 mm", [0, 1, 0])));
        // Spaced oddly, with CRLF, on every side.
        let odd = |v: &[u8]| {
            String::from_utf8(v.to_vec())
                .unwrap()
                .replace(": ", ":  ")
                .replace('\n', "\r\n")
                .into_bytes()
        };
        let (out2, o) = bytes(&odd(&base), &odd(&ours), &odd(&theirs));
        assert_eq!((out2, o), (out, Outcome::Clean));
    }

    #[test]
    fn what_ryucad_cant_read_merges_as_lines() {
        let base = canonical(&feature_json("10 mm", [1, 0, 0]));
        let ours = canonical(&feature_json("12 mm", [1, 0, 0]));
        // A newer format, another kind, a conflict record, not JSON: each
        // falls back to lines.
        let mut newer = feature_json("12 mm", [1, 0, 0]);
        newer["format"] = json!(crate::doc::files::FEATURE_FORMAT + 1);
        let mut other = feature_json("12 mm", [1, 0, 0]);
        other["kind"] = json!("ryucad.part");
        let mut conflicted = feature_json("12 mm", [1, 0, 0]);
        conflicted[CONFLICTS] = json!({});
        for theirs in [
            canonical(&newer),
            canonical(&other),
            canonical(&conflicted),
            b"<<<<<<< x".to_vec(),
        ] {
            assert!(matches!(bytes(&base, &ours, &theirs).1, Outcome::Text(_)));
        }
    }

    #[test]
    fn lines_merge_as_git_merges_them() {
        let (out, n) = text(b"a\nb\nc\n", b"A\nb\nc\n", b"a\nb\nC\n");
        assert_eq!((out.as_slice(), n), (b"A\nb\nC\n".as_slice(), 0));
        let (out, n) = text(b"a\nb\nc\n", b"a\nB\nc\n", b"a\nX\nc\n");
        assert_eq!(
            (String::from_utf8(out).unwrap().as_str(), n),
            ("a\n<<<<<<< ours\nB\n=======\nX\n>>>>>>> theirs\nc\n", 1)
        );
        // The same change on both sides, and additions at the ends.
        let (out, n) = text(b"a\n", b"0\na\nb", b"0\na\n");
        assert_eq!((out.as_slice(), n), (b"0\na\nb".as_slice(), 0));
        // A last line without its newline still gets markers on their own
        // lines.
        let (out, n) = text(b"a", b"b", b"c");
        assert_eq!(
            (String::from_utf8(out).unwrap().as_str(), n),
            ("<<<<<<< ours\nb\n=======\nc\n>>>>>>> theirs\n", 1)
        );
        let (out, n) = text(b"", b"x\n", b"x\n");
        assert_eq!((out.as_slice(), n), (b"x\n".as_slice(), 0));
        // Doctor knows the markers.
        assert!(
            String::from_utf8(text(b"a", b"b", b"c").0)
                .unwrap()
                .contains(">>>>>>> ")
        );
    }

    #[test]
    fn the_format_is_the_lowest_that_holds_it() {
        // A literal on one side and an expression on the other: the merge
        // holds the expression, so format 2; undoing it goes back to 1.
        let base = feature_json("10 mm", [1, 0, 0]);
        let mut ours = feature_json("10 mm", [0, 1, 0]);
        let mut theirs = feature_json("wall * 2", [1, 0, 0]);
        theirs["format"] = json!(2);
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.value["format"], 2);
        ours["params"]["radius"] = json!("wall * 2");
        ours["format"] = json!(2);
        let lit = feature_json("10 mm", [0, 1, 0]);
        let m = merge(Some(&ours), &lit, &ours);
        assert_eq!(m.value["format"], 1);
        assert!(m.is_clean());
        // A manifest is format 2 while it holds a project ID.
        let unit = |u: &str| json!({"default_unit": u, "format": 1, "kind": "ryucad.project"});
        let mut with_id = unit("mm");
        with_id["project"] = json!("ab".repeat(16));
        with_id["format"] = json!(2);
        let m = merge(Some(&unit("mm")), &unit("in"), &with_id);
        assert_eq!(
            m.value,
            json!({"default_unit": "in", "format": 2, "kind": "ryucad.project",
                   "project": "ab".repeat(16)})
        );
        assert!(readable(&crate::doc::canonical::to_string(&with_id).into_bytes()).is_some());
    }

    #[test]
    fn an_instances_pose_never_conflicts_and_its_revision_is_one_value() {
        let inst = |rev: Value, x: f64, fixed: bool| {
            json!({"format": 4, "kind": "ryucad.feature", "type": "instance", "part": "bolt",
                   "rev": rev, "fixed": fixed,
                   "pose": {"origin_m": [x, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        };
        let base = inst(json!("working"), 0.0, false);
        // Both moved it: ours. Theirs fixed it: that merges.
        let m = merge(
            Some(&base),
            &inst(json!("working"), 0.01, false),
            &inst(json!("working"), 0.02, true),
        );
        assert!(m.is_clean());
        assert_eq!(m.value, inst(json!("working"), 0.01, true));
        // Only theirs moved it: theirs.
        let m = merge(Some(&base), &base, &inst(json!("working"), 0.02, false));
        assert_eq!(m.value["pose"]["origin_m"], json!([0.02, 0, 0]));
        // Pinned to two different labels: one conflict at /rev, ours in place.
        let m = merge(
            Some(&base),
            &inst(json!({"label": "A"}), 0.0, false),
            &inst(json!({"label": "B"}), 0.0, false),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/rev"]);
        assert_eq!(m.value["rev"], json!({"label": "A"}));
        // A label on one side, working left on the other: the label.
        let m = merge(Some(&base), &base, &inst(json!({"label": "B"}), 0.0, false));
        assert!(m.is_clean());
        assert_eq!(m.value["rev"], json!({"label": "B"}));
        assert_eq!(m.value["format"], 4);
    }

    #[test]
    fn a_lock_merges_per_label_and_dependencies_per_entry() {
        let lib = "7c1e9a0f3b2d4e5f8a9b0c1d2e3f4a5b";
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let content = "d".repeat(64);
        let lock = |labels: Value| {
            json!({"format": 1, "kind": "ryucad.lock", "projects": {lib: {
                "labels": labels, "path": "", "release_branch": "main", "url": "file:///f",
                "via": []}}})
        };
        let l = |commit: &str| json!({"commit": commit, "content": content});
        let base = lock(json!({"bolt/A": l(&a)}));
        // Each side locks a label of its own: both.
        let ours = lock(json!({"bolt/A": l(&a), "nut/A": l(&b)}));
        let theirs = lock(json!({"bolt/A": l(&a), "washer/A": l(&c)}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            lock(json!({"bolt/A": l(&a), "nut/A": l(&b), "washer/A": l(&c)}))
        );
        // One label locked at two commits: one conflict, at the label.
        let ours = lock(json!({"bolt/A": l(&b)}));
        let theirs = lock(json!({"bolt/A": l(&c)}));
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&String> = m.conflicts.keys().collect();
        assert_eq!(at, [&format!("/projects/{lib}/labels/bolt~1A")]);
        // A dependency renamed on one side and moved on the other: one value.
        let manifest = |name: &str, url: &str| {
            json!({"default_unit": "mm", "format": 3, "kind": "ryucad.project",
                   "dependencies": {lib: {"name": name, "path": "", "url": url}}})
        };
        let m = merge(
            Some(&manifest("f", "file:///f")),
            &manifest("fasteners", "file:///f"),
            &manifest("f", "file:///mirror"),
        );
        let at: Vec<&String> = m.conflicts.keys().collect();
        assert_eq!(at, [&format!("/dependencies/{lib}")]);
        assert_eq!(newest("ryucad.lock"), Some(1));
    }

    #[test]
    fn blend_edits_merge_per_key_and_groups_whole() {
        let r = |n: u128| json!({"feature": "b", "name": format!("{n:032x}")});
        let base = json!({"format": 20, "kind": "ryucad.feature", "type": "delete_blend",
            "target": "b", "below": "2 mm"});
        let mut ours = base.clone();
        ours["below"] = json!("3 mm");
        let mut theirs = base.clone();
        theirs["faces"] = json!([r(1)]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            (m.value["below"].as_str(), &m.value["faces"]),
            (Some("3 mm"), &json!([r(1)]))
        );
        // One side sets partial, the other edits below: both, at 27; one
        // side takes it away: format 20 again (plan 23.D).
        let mut part = base.clone();
        part["partial"] = json!(true);
        part["format"] = json!(27);
        let m = merge(Some(&base), &part, &ours);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["partial"], &m.value["format"], &m.value["below"]),
            (&json!(true), &json!(27), &json!("3 mm"))
        );
        let mut dropped = part.clone();
        dropped.as_object_mut().unwrap().remove("partial");
        dropped["format"] = json!(20);
        let m = merge(Some(&part), &dropped, &part);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(
            m.value.get("partial").is_none() && m.value["format"] == 20,
            "{}",
            m.value
        );
        let z = json!({"format": 20, "kind": "ryucad.feature", "type": "resize_blend",
            "target": "b", "groups": [{"radius": "3 mm", "faces": [r(1)]}]});
        let mut a = z.clone();
        a["groups"][0]["radius"] = json!("4 mm");
        let mut b = z.clone();
        b["groups"][0]["faces"] = json!([r(2)]);
        assert!(merge(Some(&z), &a, &b).conflicts.contains_key("/groups"));
        let mut t = z.clone();
        t["tolerance"] = json!("0.001 mm");
        let m = merge(Some(&z), &a, &t);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["groups"][0]["radius"], "4 mm");
        assert_eq!(m.value["tolerance"], "0.001 mm");
    }

    #[test]
    fn an_inserts_pin_and_placement_are_one_value_each_and_a_deletes_solids_one() {
        let ins = |rev: Value, z: &str| {
            json!({"format": 21, "kind": "ryucad.feature", "type": "insert",
            "part": "pcb", "rev": rev,
            "placement": {"origin": ["0 mm", "0 mm", z], "x": [1, 0, 0], "z": [0, 0, 1]}})
        };
        let base = ins(json!({"label": "A"}), "1 mm");
        // One side moves the pin, the other the placement: both kept.
        let m = merge(
            Some(&base),
            &ins(json!({"label": "B"}), "1 mm"),
            &ins(json!({"label": "A"}), "2 mm"),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["rev"], json!({"label": "B"}));
        assert_eq!(m.value["placement"]["origin"][2], "2 mm");
        // Both move the pin differently: one conflict at /rev.
        let m = merge(
            Some(&base),
            &ins(json!({"label": "B"}), "1 mm"),
            &ins(json!("working"), "1 mm"),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/rev"]);
        // Both move the placement differently: one conflict at /placement.
        let m = merge(
            Some(&base),
            &ins(json!({"label": "A"}), "2 mm"),
            &ins(json!({"label": "A"}), "3 mm"),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/placement"]);
        let del = |s: Value| json!({"format": 21, "kind": "ryucad.feature", "type": "delete_body", "solids": s});
        let m = merge(
            Some(&del(json!(["a"]))),
            &del(json!(["a", "b"])),
            &del(json!(["a", "c"])),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/solids"]);
    }

    #[test]
    fn near_and_far_merge_as_one_value_each() {
        let base = json!({"format": 25, "kind": "ryucad.feature", "type": "hole", "sketch": "s",
            "form": "simple", "diameter": "5 mm", "depth": "through_all", "targets": ["b"],
            "near": {"diameter": "7 mm"}});
        let mut ours = base.clone();
        ours["near"]["angle"] = json!("120 deg");
        let mut theirs = base.clone();
        theirs["near"]["diameter"] = json!("8 mm");
        // Both changed the chamfer: a conflict on `near` as a whole.
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/near"]);
        // One adds a far side, the other a near angle: both kept.
        let mut theirs = base.clone();
        theirs["far"] = json!({"counterbore": {"diameter": "8 mm", "depth": "1 mm"}});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["far"], theirs["far"]);
        assert_eq!(m.value["near"], ours["near"]);
    }

    #[test]
    fn the_walk_and_the_record_are_ryu_gits() {
        // One record format for every product, under one member name.
        assert_eq!(crate::doc::project::CONFLICTS, ryu_git::value::CONFLICTS);
        let w: ryu_git::value::Walk = super::walk(None);
        assert!(w.conflicts.is_empty());
        // ryucad's references and connectors stay one value in every kind.
        let r = json!({"feature": "f1", "name": "e1"});
        let m = merge(
            Some(
                &json!({"kind": "ryucad.test", "format": 1, "x": {"feature": "f0", "name": "e1"}}),
            ),
            &json!({"kind": "ryucad.test", "format": 1, "x": r}),
            &json!({"kind": "ryucad.test", "format": 1, "x": {"feature": "f0", "name": "e2"}}),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/x"]);
    }

    #[test]
    fn a_cosmetic_threads_thread_merges_as_one_value() {
        let face = |k: u8| json!({"feature": "shaft", "name": format!("{k:032x}")});
        let base = json!({"format": 25, "kind": "ryucad.feature", "type": "cosmetic_thread",
            "faces": [face(1)], "thread": {"standard": "iso_metric", "size": "M10"}});
        let mut ours = base.clone();
        ours["thread"]["class"] = json!("4h");
        let mut theirs = base.clone();
        theirs["thread"]["size"] = json!("M12");
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/thread"]);
        // A depth on one side and a face added on the other: both kept.
        let mut ours = base.clone();
        ours["depth"] = json!("12 mm");
        ours["from"] = face(3);
        let mut theirs = base.clone();
        theirs["faces"] = json!([face(1), face(2)]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["depth"], &m.value["faces"]),
            (&json!("12 mm"), &json!([face(1), face(2)]))
        );
    }

    #[test]
    fn saved_measurements_merge_per_key() {
        let base = json!({"kind": "ryucad.measure", "format": 1, "id": "abcdefgh23", "name": "Wall",
                          "by": {"participant": "agent", "kind": "agent"}, "at": "2026-12-02T10:00:00Z",
                          "part": "p", "spec": {"picks": ["p/b/1", "p/b/2"]}});
        let mut ours = base.clone();
        ours["name"] = json!("Wall thickness");
        let mut theirs = base.clone();
        theirs["range"] = json!({"max": "3 mm"});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            (m.value["name"].as_str(), &m.value["range"]),
            (Some("Wall thickness"), &json!({"max": "3 mm"}))
        );
        // The spec is one value: changed differently on both sides, it
        // conflicts there, not inside it.
        let mut ours = base.clone();
        ours["spec"] = json!({"picks": ["p/b/1", "p/b/3"], "mode": "max"});
        let mut theirs = base.clone();
        theirs["spec"] = json!({"picks": ["p/b/4", "p/b/2"]});
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/spec"],
            "{:?}",
            m.conflicts
        );
        assert!(driven("measures/abcdefgh23.json"));
    }
}
