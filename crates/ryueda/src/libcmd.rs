//! The library's requests: symbols authored by batch edits, footprints
//! read, library components made and edited. Writes go to this project's
//! own library (`self`), each one logged, undoable change guarded by the
//! library's revision; a library project is edited by running ryueda in
//! it. Reads reach every library.

use crate::doc;
use crate::edit;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::id::Id;
use crate::library::{Library, ObjKind};
use crate::name;
use crate::project::{Project, SELF, ref_text};
use crate::server::check_revision;
use crate::session::{Session, path_of};
use crate::symbol::{self, Symbol};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The library and ID a request names an object of `kind` by: `<id>` in
/// this project's library, or `lib/<alias>/<kind>/<id>`.
pub fn target(text: &str, kind: ObjKind) -> Result<(String, Id)> {
    let bad = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "name a {} by its ID, or as lib/<alias>/{}/<id>",
                kind.as_str(),
                kind.as_str()
            ),
        )
        .with("reference", text)
    };
    let (alias, id) = match text.split('/').collect::<Vec<_>>().as_slice() {
        [id] => (SELF.to_owned(), *id),
        ["lib", alias, k, id] if *k == kind.as_str() => ((*alias).to_owned(), *id),
        _ => return Err(bad()),
    };
    Ok((alias, Id::parse(id, kind.as_str())?))
}

/// The library a write may change: this project's own.
/// A class as a request names it: one of the classes, or (`none_ok`)
/// `none` for no class.
fn class_param(text: &str, none_ok: bool) -> Result<Option<crate::standards::Class>> {
    if none_ok && text == "none" {
        return Ok(None);
    }
    crate::standards::Class::parse(text)
        .map(Some)
        .ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!(
                    "{text} isn't a class of part{}",
                    if none_ok { " (or none)" } else { "" }
                ),
            )
            .with("param", "class")
            .with("classes", crate::standards::Class::names())
        })
}

fn writable<'a>(p: &'a Project, alias: &str) -> Result<&'a Library> {
    if alias != SELF {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "writes go to this project's own library; edit {alias} by running ryueda in its library project"
            ),
        )
        .with("library", alias));
    }
    p.library(SELF)
}

/// Writes `t` as the file at `path` through the one write path, so a
/// library write can be dry (ryueda 15.A). The object's own check
/// (`f.check()` with [`added_errors`]) is its judgement, as before: what
/// it does to other files is reported against them, not refused
/// (`write::commit_own`).
fn save<T: Serialize>(
    session: &mut Session,
    path: &str,
    t: &T,
    kind: &str,
    format: u64,
) -> Result<()> {
    let mut w = crate::write::Writes::default();
    w.0.push((path.to_owned(), Some(doc::to_string(t, kind, format))));
    crate::write::commit_own(session, &format!("{kind} {path}"), w)
}

/// The errors in `after` that `before` doesn't have, by code and place.
fn added_errors(before: &[Fault], after: &[Fault]) -> Vec<Fault> {
    let key = |f: &Fault| (f.error.code, f.error.details.get("pointer").cloned());
    after
        .iter()
        .filter(|f| f.is_error() && !before.iter().any(|b| key(b) == key(f)))
        .cloned()
        .collect()
}

/// The refusal of a write that would add `errors`: the first's code, with
/// every one in the details.
fn refused(what: &str, errors: &[Fault]) -> Error {
    let first = &errors[0].error;
    Error::new(
        first.code,
        format!(
            "{what} would have {} fault(s): {}",
            errors.len(),
            first.message
        ),
    )
    .with("faults", fault::list(errors))
}

/// The components of this project's library that place symbol `id` of
/// it, by reference.
fn symbol_users(lib: &Library, id: &Id) -> Vec<String> {
    lib.components
        .iter()
        .filter(|(_, c)| {
            c.item.as_ref().is_ok_and(|c| {
                c.symbol.id == *id && c.symbol.library.as_ref().is_none_or(|l| l.as_str() == SELF)
            })
        })
        .map(|(cid, _)| ref_text(SELF, ObjKind::Libcomp, cid))
        .collect()
}

/// The design components that place library component `id` of this
/// project's library, as `<block>/<component>`.
fn placed_by(p: &Project, id: &Id) -> Vec<String> {
    let mut out = Vec::new();
    for (bid, b) in &p.conn.blocks {
        for (cid, c) in &b.components {
            let places = c.item.as_ref().is_ok_and(|c| {
                c.of.id == *id && c.of.library.as_ref().is_none_or(|l| l.as_str() == SELF)
            });
            if places {
                out.push(format!("{bid}/{cid}"));
            }
        }
    }
    out
}

/// The design pins (`<block>/<component>/<pin>`) among `pins` of the
/// components that place `libcomps` (references to this library's).
fn pins_connected(p: &Project, libcomps: &[String], pins: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for r in libcomps {
        let Some(Ok(id)) = r.rsplit('/').next().map(|i| Id::parse(i, "libcomp")) else {
            continue;
        };
        for c in placed_by(p, &id) {
            let (bid, cid) = c.split_once('/').expect("block/component");
            let comp = Id::parse(bid, "block")
                .ok()
                .and_then(|b| p.conn.blocks.get(&b))
                .and_then(|b| b.components.get(&Id::parse(cid, "component").ok()?))
                .and_then(|l| l.item.as_ref().ok());
            if let Some(comp) = comp {
                for pin in pins.iter().filter(|n| comp.pins.contains_key(*n)) {
                    out.push(format!("{c}/{pin}"));
                }
            }
        }
    }
    out
}

/// Each of `refs`' faults as they are now: what a write did to the
/// components that use what it changed.
fn faults_of(p: &Project, refs: &[String]) -> Value {
    let lib = p.library(SELF).ok();
    let list: Vec<Value> = refs
        .iter()
        .filter_map(|r| {
            let id = r.rsplit('/').next()?;
            let c = lib?.components.get(&Id::parse(id, "libcomp").ok()?)?;
            Some(json!({"reference": r, "faults": fault::list(&c.faults)}))
        })
        .collect();
    Value::Array(list)
}

fn symbol_json(lib: &Library, id: &Id) -> Result<Value> {
    let at = ref_text(&lib.alias, ObjKind::Symbol, id);
    let l = lib.symbols.get(id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let s = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    Ok(json!({
        "reference": at,
        "path": lib.path(ObjKind::Symbol, id),
        "symbol": s,
        "faults": fault::list(&l.faults),
        "revision": lib.revision,
    }))
}

/// `symbol.create`: a symbol called `name`, with `units` (1 by default)
/// and the batch `ops` applied to it.
#[allow(clippy::too_many_arguments)]
pub fn symbol_create(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    units: Option<u32>,
    class: Option<&str>,
    template: Option<&str>,
    pins: &[crate::template::PinSpec],
    pin_table: &[crate::template::PinSpec],
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let lib = writable(p, SELF)?;
    check_revision("library self", &lib.revision, expected)?;
    let id = match id {
        Some(t) => {
            let id = Id::parse(t, "symbol")?;
            if lib.has(ObjKind::Symbol, id.as_str()) {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("the library already has symbol {id}"),
                )
                .with("reference", ref_text(SELF, ObjKind::Symbol, &id)));
            }
            id
        }
        None => name::free(name, |s| lib.has(ObjKind::Symbol, s)),
    };
    if template.is_none() && !pins.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "pins are placed by a template: give --template",
        )
        .with("param", "pins"));
    }
    let class = class.map(|c| class_param(c, false)).transpose()?.flatten();
    if !pin_table.is_empty() && (template.is_some() || !pins.is_empty()) {
        return Err(Error::new(
            Code::InvalidParam,
            "a pin table is drawn alone: no --template or --pins",
        )
        .with("param", "pin_table"));
    }
    let mut s = if !pin_table.is_empty() {
        let (st, _) = p.standards_for(SELF)?;
        let s = crate::template::from_pins(
            name,
            class.unwrap_or(crate::standards::Class::Ic),
            pin_table,
            &st,
        )?;
        if units.is_some_and(|u| u != s.units) {
            return Err(Error::new(
                Code::InvalidParam,
                "a pin table's units are its pins' units; give no --units",
            )
            .with("param", "units"));
        }
        s
    } else {
        match template {
            Some(t) => {
                let Some(tc) = class_param(t, false)? else {
                    unreachable!("none is refused")
                };
                if class.is_some_and(|c| c != tc) {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("a {t} template draws a symbol of class {t}"),
                    )
                    .with("param", "template"));
                }
                let (st, _) = p.standards_for(SELF)?;
                crate::template::template_units(name, tc, units.unwrap_or(1), pins, &st)?
            }
            None => Symbol {
                name: name.to_owned(),
                units: units.unwrap_or(1),
                class,
                pins: Default::default(),
                graphics: Default::default(),
            },
        }
    };
    let applied = edit::apply(&mut s, ops, p.manifest.default_unit)?;
    let errors = added_errors(&[], &s.check());
    if !errors.is_empty() {
        return Err(refused(&format!("symbol {id}"), &errors));
    }
    let path = lib.path(ObjKind::Symbol, &id);
    save(session, &path, &s, symbol::KIND, symbol::format_of(&s))?;
    let lib = session.project().library(SELF)?;
    let mut v = symbol_json(lib, &id)?;
    v["added"] = json!(applied.added);
    Ok(v)
}

/// `symbol.edit`: a new name or unit count, and a batch of ops, applied
/// all or nothing.
pub fn symbol_edit(
    session: &mut Session,
    target: &str,
    name: Option<&str>,
    units: Option<u32>,
    class: Option<&str>,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Symbol)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Symbol, &id);
    let loaded = lib.symbols.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut s = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    if let Some(n) = name {
        s.name = n.to_owned();
    }
    if let Some(u) = units {
        s.units = u;
    }
    if let Some(c) = class {
        s.class = class_param(c, true)?;
    }
    let applied = edit::apply(&mut s, ops, p.manifest.default_unit)?;
    let users = symbol_users(lib, &id);
    if !applied.pins_gone.is_empty() && !users.is_empty() {
        // The library components that map the pins, then the design pins
        // connected through them.
        let mut dependents = users.clone();
        dependents.extend(pins_connected(p, &users, &applied.pins_gone));
        return Err(Error::new(
            Code::HasDependents,
            format!(
                "pin {} is mapped by {}; map the component's pins first, or remove it",
                applied.pins_gone.join(", "),
                users.join(", ")
            ),
        )
        .with("pins", &applied.pins_gone)
        .with("dependents", &dependents));
    }
    let errors = added_errors(&loaded.faults, &s.check());
    if !errors.is_empty() {
        return Err(refused(&format!("symbol {id}"), &errors));
    }
    let path = lib.path(ObjKind::Symbol, &id);
    save(session, &path, &s, symbol::KIND, symbol::format_of(&s))?;
    let p = session.project();
    let mut v = symbol_json(p.library(SELF)?, &id)?;
    v["added"] = json!(applied.added);
    v["components"] = faults_of(p, &users);
    Ok(v)
}

/// `symbol.show`: a symbol of any library, with its faults.
pub fn symbol_show(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Symbol)?;
    symbol_json(p.library(&alias)?, &id)
}

/// `symbol.list`: every symbol of a library (this project's by default).
pub fn symbol_list(p: &Project, library: Option<&str>) -> Result<Value> {
    let lib = p.library(library.unwrap_or(SELF))?;
    let list: Vec<Value> = lib
        .symbols
        .iter()
        .map(|(id, l)| {
            let mut v = json!({
                "id": id,
                "reference": ref_text(&lib.alias, ObjKind::Symbol, id),
                "faults": l.faults.len(),
            });
            match &l.item {
                Ok(s) => {
                    v["name"] = json!(s.name);
                    v["units"] = json!(s.units);
                    v["pins"] = json!(s.pins.len());
                }
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    Ok(json!({"library": lib.alias, "revision": lib.revision, "symbols": list}))
}

/// Deletes the library file at `path` (relative to the project) as a
/// write: judged, dry or kept, and noted for the watch by
/// `write::put_files` (ryueda 15.A).
fn delete(session: &mut Session, path: &str) -> Result<()> {
    let mut w = crate::write::Writes::default();
    w.delete(path.to_owned());
    crate::write::commit_own(session, &format!("delete {path}"), w)
}

/// `symbol.delete`: refused while a library component places it.
pub fn symbol_delete(session: &mut Session, target: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Symbol)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Symbol, &id);
    if !lib.symbols.contains_key(&id) {
        return Err(
            Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at),
        );
    }
    let users = symbol_users(lib, &id);
    if !users.is_empty() {
        return Err(Error::new(
            Code::HasDependents,
            format!(
                "{} place {at}; delete them or point them elsewhere first",
                users.join(", ")
            ),
        )
        .with("dependents", &users));
    }
    let rel = lib.path(ObjKind::Symbol, &id);
    delete(session, &rel)?;
    Ok(json!({
        "deleted": at,
        "revision": session.project().library(SELF)?.revision,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library file deleted is noted for the watch, as a file written
    /// is (#263, #1221's review): since ryueda 15.A through the one write
    /// path, whose deletes `activity::remove_file` notes. A write is
    /// noted under the session's root as it was opened, which a watch
    /// takes beside its canonical form (`fresh::Watch::start`): on macOS
    /// a temporary folder is `/var/…` opened and `/private/var/…`
    /// canonical, on Windows `C:\…` and `\\?\C:\…`, so the test takes
    /// both, as the watch does, and finds the path the session wrote.
    #[test]
    fn a_deleted_library_file_is_noted_for_the_watch() {
        let (_dir, mut s) = super::part_data_tests::session_with_capacitor();
        let root = s.root().to_path_buf();
        let roots = [root.clone(), root.canonicalize().unwrap()];
        let c = root.join("library/components/c_1u.json");
        crate::source::note_writes();
        libcomp_delete(&mut s, "c_1u", None).unwrap();
        assert!(!c.exists());
        let noted = crate::source::take_written(&roots);
        assert!(noted.contains(&c), "{noted:?}");
    }

    #[test]
    fn targets_are_ids_or_references() {
        assert_eq!(
            target("r", ObjKind::Symbol).unwrap(),
            ("self".into(), Id::parse("r", "s").unwrap())
        );
        assert_eq!(
            target("lib/passives/symbol/r", ObjKind::Symbol).unwrap().0,
            "passives"
        );
        for bad in ["lib/passives/footprint/r", "a/b", "lib/x/symbol", ""] {
            assert!(target(bad, ObjKind::Symbol).is_err(), "{bad}");
        }
        assert_eq!(
            target("R", ObjKind::Symbol).unwrap_err().code,
            Code::InvalidId
        );
    }
}

fn footprint_json(lib: &Library, id: &Id) -> Result<Value> {
    let at = ref_text(&lib.alias, ObjKind::Footprint, id);
    let l = lib.footprints.get(id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let f = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    let mut v = json!({
        "reference": at,
        "path": lib.path(ObjKind::Footprint, id),
        "footprint": f,
        "faults": fault::list(&l.faults),
        "revision": lib.revision,
    });
    let (court, bbox) = footprint_boxes(f);
    if !court.is_empty() {
        v["courtyard"] = Value::Object(court);
    }
    v["bbox"] = bbox;
    Ok(v)
}

/// A box as `[[x0, y0], [x1, y1]]`.
fn box_json(r: ryu_board::geom::Rect) -> Value {
    json!([[r.min.x, r.min.y], [r.max.x, r.max.y]])
}

/// A footprint's courtyard per side (`{box, open}`, none without one)
/// and its boxes (`{pads, all}`, null when nothing is there), in its own
/// frame (ryueda 8.A).
fn footprint_boxes(f: &crate::footprint::Footprint) -> (serde_json::Map<String, Value>, Value) {
    use crate::board::{courtyard, graphic, pad};
    use ryu_board::render::bounds;
    let mut court = serde_json::Map::new();
    let mut courts = Vec::new();
    for side in ["top", "bottom"] {
        let layer = format!("courtyard.{side}");
        let on: Vec<&crate::footprint::Graphic> =
            f.graphics.values().filter(|g| g.layer == layer).collect();
        if let Some((shape, open)) = courtyard::of_graphics(&on) {
            if let Some(b) = shape.bounds() {
                court.insert(side.into(), json!({"box": box_json(b), "open": open}));
            }
            courts.push(shape);
        }
    }
    let pads: Vec<_> = f
        .pads
        .values()
        .filter_map(|p| pad::copper(p).ok())
        .collect();
    let drawn: Vec<_> = f
        .graphics
        .values()
        .map(|g| graphic::drawn(&g.shape))
        .collect();
    let all = bounds(pads.iter().chain(&drawn).chain(&courts));
    let bbox = json!({
        "pads": bounds(&pads).map(box_json),
        "all": all.map(box_json),
    });
    (court, bbox)
}

/// `footprint.show`: a footprint of any library, with its faults.
pub fn footprint_show(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Footprint)?;
    footprint_json(p.library(&alias)?, &id)
}

/// `footprint.list`: every footprint of a library (this project's by
/// default).
pub fn footprint_list(p: &Project, library: Option<&str>) -> Result<Value> {
    let lib = p.library(library.unwrap_or(SELF))?;
    let list: Vec<Value> = lib
        .footprints
        .iter()
        .map(|(id, l)| {
            let mut v = json!({
                "id": id,
                "reference": ref_text(&lib.alias, ObjKind::Footprint, id),
                "faults": l.faults.len(),
            });
            match &l.item {
                Ok(f) => {
                    v["name"] = json!(f.name);
                    v["pads"] = json!(f.pads.len());
                    v["models"] = json!(f.models.len());
                }
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    Ok(json!({"library": lib.alias, "revision": lib.revision, "footprints": list}))
}

/// A footprint's mount as a request names it.
fn mount_param(text: &str) -> Result<crate::footprint::Mount> {
    serde_json::from_value(json!(text)).map_err(|_| {
        Error::new(
            Code::InvalidParam,
            format!("{text} isn't a mount: smd, through or unspecified"),
        )
        .with("param", "mount")
    })
}

/// A model file's BLAKE3, by its path in the project at `root`.
fn model_hash(root: &std::path::Path, path: &str) -> Result<String> {
    let full = path_of(root, path);
    let bytes = std::fs::read(&full).map_err(|_| {
        Error::new(Code::NotFound, format!("there is no model file {path}")).with("reference", path)
    })?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// `footprint.create` (ryueda 7.F): a footprint called `name` in this
/// project's library, mounted `mount`, with the batch `ops` applied; with
/// `from`, a copy of that footprint of any library first (#1574).
#[allow(clippy::too_many_arguments)]
pub fn footprint_create(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    from: Option<&str>,
    mount: Option<&str>,
    height: Option<&str>,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let lib = writable(p, SELF)?;
    check_revision("library self", &lib.revision, expected)?;
    let id = match id {
        Some(t) => {
            let id = Id::parse(t, "footprint")?;
            if lib.has(ObjKind::Footprint, id.as_str()) {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("the library already has footprint {id}"),
                )
                .with("reference", ref_text(SELF, ObjKind::Footprint, &id)));
            }
            id
        }
        None => name::free(name, |s| lib.has(ObjKind::Footprint, s)),
    };
    let (mut f, other) = match from {
        None => (
            serde_json::from_value::<crate::footprint::Footprint>(json!({"name": name}))
                .expect("a name is a footprint"),
            false,
        ),
        Some(t) => {
            let (alias, src) = self::target(t, ObjKind::Footprint)?;
            let reference = ref_text(&alias, ObjKind::Footprint, &src);
            let l = p.library(&alias)?.footprints.get(&src).ok_or_else(|| {
                Error::new(Code::NotFound, format!("there is no footprint {reference}"))
                    .with("reference", reference.clone())
            })?;
            let mut f = l.item.clone().map_err(|e| e.with("reference", reference))?;
            f.name = name.to_owned();
            (f, alias != SELF)
        }
    };
    if let Some(m) = mount {
        f.mount = mount_param(m)?;
    }
    if let Some(h) = height {
        f.height_nm = height_param(h, p.manifest.default_unit)?;
    }
    let root = session.root().to_path_buf();
    let copied: Vec<crate::footprint::Model> = f.models.iter().map(|m| m.model.clone()).collect();
    let applied = crate::fpedit::apply(&mut f, ops, p.manifest.default_unit, &|path| {
        model_hash(&root, path)
    })?;
    // A copy from another library keeps a model only where this project
    // has the same file: its path is the other library's.
    if other {
        // A ryucad project's path is relative to the library it is written
        // in: kept only where it is the same folder from here (#1946).
        let theirs = from
            .and_then(|t| self::target(t, ObjKind::Footprint).ok())
            .and_then(|(alias, _)| Id::parse(&alias, "library alias").ok())
            .and_then(|a| p.manifest.libraries.get(&a))
            .filter(|a| a.url.is_none())
            .map(|a| root.join(&a.path));
        for (i, m) in f.models.iter().enumerate() {
            // One the ops set is from here already.
            if let crate::footprint::Model::Ryucad(r) = &m.model
                && copied.contains(&m.model)
            {
                let real = |base: &std::path::Path| base.join(&r.project).canonicalize().ok();
                let same = theirs
                    .as_deref()
                    .and_then(real)
                    .is_some_and(|t| real(&root) == Some(t));
                if !same {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!(
                            "the copy's model is the ryucad project {}, a path from its own library; \
                             add {{\"op\": \"remove\", \"model\": {i}}} to --ops, and set the \
                             model from here",
                            r.project
                        ),
                    )
                    .with("pointer", format!("/models/{i}")));
                }
            }
            if let crate::footprint::Model::Step(st) = &m.model
                && model_hash(&root, &st.path).ok().as_deref() != Some(st.blake3.as_str())
            {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "the copy's model {} is its own library's, not this project's; \
                         add {{\"op\": \"remove\", \"model\": {i}}} to --ops, or add this \
                         library's copy of the file",
                        st.path
                    ),
                )
                .with("pointer", format!("/models/{i}")));
            }
        }
    }
    let errors = added_errors(&[], &f.check());
    if !errors.is_empty() {
        return Err(refused(&format!("footprint {id}"), &errors));
    }
    let path = lib.path(ObjKind::Footprint, &id);
    save(
        session,
        &path,
        &f,
        crate::footprint::KIND,
        crate::footprint::format_of(&f),
    )?;
    let mut v = footprint_json(session.project().library(SELF)?, &id)?;
    v["added"] = json!(applied.added);
    v["findings"] = fault::list(&crate::fplint::lint(&f));
    Ok(v)
}

/// The components of this project's library that list footprint `id` of
/// it, by reference.
fn footprint_users(lib: &Library, id: &Id) -> Vec<String> {
    lib.components
        .iter()
        .filter(|(_, c)| {
            c.item.as_ref().is_ok_and(|c| {
                c.footprints.iter().any(|u| {
                    u.footprint.id == *id
                        && u.footprint
                            .library
                            .as_ref()
                            .is_none_or(|l| l.as_str() == SELF)
                })
            })
        })
        .map(|(cid, _)| ref_text(SELF, ObjKind::Libcomp, cid))
        .collect()
}

/// The boards that place a footprint (`lib/<alias>/footprint/<id>`).
fn boards_placing(p: &Project, footprint: &str) -> Vec<Id> {
    p.boards
        .iter()
        .filter(|(_, b)| {
            b.board.item.as_ref().ok().is_some_and(|file| {
                crate::board::occ::occurrences(p, &file.design).is_ok_and(|(_, occs)| {
                    occs.iter()
                        .any(|o| o.footprint_ref.as_deref() == Some(footprint))
                })
            })
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// What `footprint.edit` changes besides its ops; each left out keeps
/// what the file has.
#[derive(Clone, Debug, Default)]
pub struct FootprintFields {
    pub name: Option<String>,
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
    pub mount: Option<String>,
    pub flags: Option<Vec<String>>,
    /// A length, or `none` to take it off (ryueda 9.C).
    pub height: Option<String>,
}

/// A footprint's height from its parameter: a length not below 0, or
/// `none`.
fn height_param(text: &str, unit: crate::units::Unit) -> Result<Option<i64>> {
    if text == "none" {
        return Ok(None);
    }
    let nm = crate::coord::nm(&json!(text), unit)?;
    if nm < 0 {
        return Err(Error::new(
            Code::InvalidParam,
            format!("a footprint's height {text} is below 0"),
        )
        .with("param", "height"));
    }
    Ok(Some(nm))
}

/// `footprint.edit` (ryueda 7.F): its fields and a batch of ops, all or
/// nothing. Refused while it would leave no pad of a number a component
/// of this library maps. The answer says what the edit did to each
/// board that places it.
pub fn footprint_edit(
    session: &mut Session,
    target: &str,
    e: &FootprintFields,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Footprint)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Footprint, &id);
    let loaded = lib.footprints.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut f = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    if let Some(n) = &e.name {
        f.name = n.clone();
    }
    if let Some(d) = &e.description {
        f.description = d.clone();
    }
    if let Some(t) = &e.tags {
        f.tags = t.clone();
    }
    if let Some(m) = &e.mount {
        f.mount = mount_param(m)?;
    }
    if let Some(h) = &e.height {
        f.height_nm = height_param(h, p.manifest.default_unit)?;
    }
    if let Some(list) = &e.flags {
        f.flags = list
            .iter()
            .map(|x| {
                serde_json::from_value(json!(x)).map_err(|_| {
                    Error::new(Code::InvalidParam, format!("{x} isn't a footprint flag"))
                        .with("param", "flag")
                })
            })
            .collect::<Result<_>>()?;
    }
    let before: std::collections::BTreeSet<String> =
        f.numbers().into_iter().map(str::to_owned).collect();
    let root = session.root().to_path_buf();
    let applied = crate::fpedit::apply(&mut f, ops, p.manifest.default_unit, &|path| {
        model_hash(&root, path)
    })?;
    let after: std::collections::BTreeSet<&str> = f.numbers();
    let gone: Vec<String> = before
        .iter()
        .filter(|n| !after.contains(n.as_str()))
        .cloned()
        .collect();
    let users = footprint_users(lib, &id);
    if !gone.is_empty() && !users.is_empty() {
        return Err(Error::new(
            Code::HasDependents,
            format!(
                "pad {} is mapped by {}; map the component's pins first, or remove it",
                gone.join(", "),
                users.join(", ")
            ),
        )
        .with("pads", &gone)
        .with("dependents", &users));
    }
    let errors = added_errors(&loaded.faults, &f.check());
    if !errors.is_empty() {
        return Err(refused(&format!("footprint {id}"), &errors));
    }
    let path = lib.path(ObjKind::Footprint, &id);
    let boards = boards_placing(p, &at);
    let was: Vec<(Id, Option<crate::board::drc::Found>)> = boards
        .into_iter()
        .map(|b| {
            let f = crate::board::drc::before(session, &b);
            (b, f)
        })
        .collect();
    save(
        session,
        &path,
        &f,
        crate::footprint::KIND,
        crate::footprint::format_of(&f),
    )?;
    let mut v = footprint_json(session.project().library(SELF)?, &id)?;
    v["added"] = json!(applied.added);
    v["findings"] = fault::list(&crate::fplint::lint(&f));
    v["components"] = faults_of(session.project(), &users);
    v["boards"] = Value::Array(
        was.into_iter()
            .map(|(b, before)| {
                let revision = session.project().boards.get(&b).map(|x| x.revision.clone());
                json!({
                    "board": format!("board/{b}"),
                    "revision": revision,
                    "drc": crate::board::drc::delta(session, &b, before),
                })
            })
            .collect(),
    );
    Ok(v)
}

/// `footprint.delete` (ryueda 7.F): refused while a library component
/// lists it.
pub fn footprint_delete(
    session: &mut Session,
    target: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Footprint)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Footprint, &id);
    if !lib.footprints.contains_key(&id) {
        return Err(
            Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at),
        );
    }
    let users = footprint_users(lib, &id);
    if !users.is_empty() {
        return Err(Error::new(
            Code::HasDependents,
            format!("{} list {at}; take it off them first", users.join(", ")),
        )
        .with("dependents", &users));
    }
    let rel = lib.path(ObjKind::Footprint, &id);
    delete(session, &rel)?;
    Ok(json!({"deleted": at, "revision": session.project().library(SELF)?.revision}))
}

/// `footprint.render` (ryueda 7.F): a footprint of any library alone,
/// through the board's shapes and renderer, as PNG or SVG.
pub fn footprint_render(
    p: &Project,
    target: &str,
    layers: &[String],
    side: Option<&str>,
    size: Option<u32>,
    format: &str,
) -> Result<ryu_session::rpc::Answer> {
    let (alias, id) = self::target(target, ObjKind::Footprint)?;
    let lib = p.library(&alias)?;
    let at = ref_text(&alias, ObjKind::Footprint, &id);
    let l = lib.footprints.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let f = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    // A footprint that fails its own checks isn't drawn: its faults first.
    let errors: Vec<Fault> = l.faults.iter().filter(|x| x.is_error()).cloned().collect();
    if !errors.is_empty() {
        return Err(refused(&format!("footprint {id}"), &errors));
    }
    let s = crate::board::shapes::footprint_alone(f);
    let ask = crate::board::render::Ask {
        layers,
        bottom: crate::board::cmd::side_param(side)?,
        net: None,
        window: None,
        size: size.unwrap_or(crate::board::render::DEFAULT_SIZE),
        svg: crate::board::cmd::svg_param(format)?,
        ratsnest: &[],
        findings: &[],
        comments: &[],
        compare: None,
    };
    let (mut v, mime, bytes) = crate::board::render::render("footprint", &s, &ask)?;
    if let Some(o) = v.as_object_mut() {
        o.remove("board");
        o.remove("net");
    }
    v["footprint"] = json!(at);
    v["notices"] = fault::list(&s.notices);
    v["revision"] = json!(lib.revision);
    Ok(ryu_session::rpc::Answer::bytes(v, mime, bytes))
}

/// `footprint.scene` (ryueda 19.E): a footprint of any library alone, in
/// `board.scene`'s shapes ([`crate::board::scene::alone`]), with the
/// footprint's reference, its library's revision, its notices, its
/// faults and its `facts` (pads, courtyard, height, models present or
/// missing). A footprint whose own checks fail isn't drawn: its faults
/// are the refusal, as `footprint render`'s, except its models' (a
/// missing model file doesn't change the drawing: `facts` says it).
pub fn footprint_scene(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Footprint)?;
    let lib = p.library(&alias)?;
    let at = ref_text(&alias, ObjKind::Footprint, &id);
    let l = lib.footprints.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let f = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    // A model's faults don't stop the drawing, which doesn't use them:
    // the page says the model is missing instead.
    let model = |x: &Fault| MODEL_CODES.contains(&x.error.code);
    let errors: Vec<Fault> = l
        .faults
        .iter()
        .filter(|x| x.is_error() && !model(x))
        .cloned()
        .collect();
    if !errors.is_empty() {
        return Err(refused(&format!("footprint {id}"), &errors));
    }
    let s = crate::board::shapes::footprint_alone(f);
    let mut v = crate::board::scene::alone(&s);
    v["footprint"] = json!(at);
    v["notices"] = fault::list(&s.notices);
    v["revision"] = json!(lib.revision);
    v["facts"] = footprint_facts(f, &l.faults);
    v["faults"] = fault::list(&l.faults);
    Ok(v)
}

/// The faults a footprint's 3D models find (`library::model_faults`).
const MODEL_CODES: [Code; 3] = [
    Code::ModelFileMissing,
    Code::ModelFileChanged,
    Code::ModelUnreadable,
];

/// What the Library tile says of a footprint beside its drawing: pads,
/// whether it has a courtyard, its height, and each model and whether
/// its file is there and the one it was written against.
fn footprint_facts(f: &crate::footprint::Footprint, faults: &[Fault]) -> Value {
    let models: Vec<Value> = f
        .models
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let ptr = format!("/models/{i}/model/step");
            let fault = faults.iter().find(|x| {
                MODEL_CODES.contains(&x.error.code)
                    && x.error.details.get("pointer").and_then(Value::as_str) == Some(&ptr)
            });
            let (kind, path) = match &m.model {
                crate::footprint::Model::Step(s) => ("step", s.path.clone()),
                crate::footprint::Model::Ryucad(r) => ("ryucad", r.project.clone()),
            };
            json!({
                "kind": kind,
                "path": path,
                "present": fault.is_none(),
                "fault": fault.map(|x| x.error.code),
            })
        })
        .collect();
    json!({
        "pads": f.pads.len(),
        "courtyard": f.graphics.values().any(|g| g.layer.starts_with("courtyard.")),
        "height_nm": f.height_nm,
        "models": models,
    })
}

/// A symbol of any library laid out alone (ryueda 19.E): each unit that
/// holds a pin a part of one block, `u<n>`, laid out by the engine on
/// one sheet. The symbol, its sheet's ID and the layout.
pub(crate) fn symbol_alone(
    p: &Project,
    target: &str,
) -> Result<(
    String,
    Id,
    String,
    ryusch::input::Block,
    ryusch::layout::Layout,
)> {
    let (alias, id) = self::target(target, ObjKind::Symbol)?;
    let lib = p.library(&alias)?;
    let at = ref_text(&alias, ObjKind::Symbol, &id);
    let l = lib.symbols.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let s = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    let errors: Vec<Fault> = l.faults.iter().filter(|x| x.is_error()).cloned().collect();
    if !errors.is_empty() {
        return Err(refused(&format!("symbol {id}"), &errors));
    }
    let parts: Vec<ryusch::input::Part> = crate::symlint::units(s)
        .into_iter()
        .map(|u| crate::schem::unit_part(s, u, format!("u{u}"), "U"))
        .collect();
    let block = ryusch::input::Block {
        name: s.name.clone(),
        sheet: [420 * 1_000_000, 297 * 1_000_000],
        parts,
        ..Default::default()
    };
    let out = ryusch::engine::lay_out(&block).map_err(|r| crate::schem::refusal(&id, r))?;
    let sid = ryusch::canvas::order(&out.layout)
        .into_iter()
        .next()
        .ok_or_else(|| Error::new(Code::Internal, format!("symbol {id} laid out no sheet")))?;
    Ok((at, id, sid, block, out.layout))
}

/// A lone symbol's sheet painted in `look`, without the region the
/// engine draws round its parts: that frame isn't the symbol's.
fn symbol_painted(
    block: &ryusch::input::Block,
    layout: &ryusch::layout::Layout,
    sid: &str,
    look: &ryusch::style::Look,
) -> ryusch::paint::Painted {
    let mut painted = ryusch::paint::sheet_in(block, layout, sid, look);
    let (items, keys): (Vec<_>, Vec<_>) = std::mem::take(&mut painted.items)
        .into_iter()
        .zip(std::mem::take(&mut painted.owners))
        .filter(|(_, k)| !k.as_deref().is_some_and(|k| k.starts_with("region:")))
        .unzip();
    painted.items = items;
    painted.owners = keys;
    painted
}

/// `symbol.render` (ryueda 19.E): a symbol of any library alone as SVG or
/// PNG, cropped to what it draws, in `theme`; PNG at `scale` pixels a
/// millimetre (4 by default), as `render` draws a sheet.
pub fn symbol_render(
    p: &Project,
    target: &str,
    theme: ryusch::style::Theme,
    format: crate::schemcmd::Format,
    scale: Option<f32>,
) -> Result<ryu_session::rpc::Answer> {
    let (at, _, sid, block, layout) = symbol_alone(p, target)?;
    let lib = p.library(&self::target(target, ObjKind::Symbol)?.0)?;
    let look = ryusch::style::Look::builtin(theme);
    // Fitted to the symbol: the region round it isn't drawn
    // (`symbol_painted`), so it takes no room.
    let mut alone = layout.clone();
    alone.regions.clear();
    let sheets = [sid.as_str()];
    let look_of = |_: &str| look.clone();
    let svg = ryusch::svg::draw_within(
        &block,
        &layout,
        &sheets,
        ryusch::svg::drawn(&block, &alone, &sheets, &look_of),
        &look_of,
        &|sid, look| symbol_painted(&block, &layout, sid, look),
        None,
    );
    let (mime, bytes, px) = crate::schemcmd::encoded(svg, format, scale)?;
    let mut v = json!({
        "symbol": at,
        "format": format,
        "theme": theme,
        "revision": lib.revision,
    });
    if let Some(px) = px {
        v["scale"] = json!(px);
    }
    Ok(ryu_session::rpc::Answer::bytes(v, mime, bytes))
}

/// `libcomp.datasheet` (ryueda 19.E): the datasheet to read for a library
/// component (`<id>`, `lib/<alias>/libcomp/<id>`) or a placed one
/// (`<block>/<component>`, its library component's): `url`, the maker's
/// where given else the distributor's (null with neither), `source`
/// (`maker`, `distributor`), both as written, and the library
/// component's reference.
pub fn libcomp_datasheet(p: &Project, text: &str) -> Result<Value> {
    let not_found = |what: String| Error::new(Code::NotFound, what).with("reference", text);
    let (at, c) = if text.starts_with("lib/") || !text.contains('/') {
        let (alias, id) = self::target(text, ObjKind::Libcomp)?;
        let at = ref_text(&alias, ObjKind::Libcomp, &id);
        let l = p
            .library(&alias)?
            .components
            .get(&id)
            .ok_or_else(|| not_found(format!("{at} isn't in the library")))?;
        let c = l
            .item
            .as_ref()
            .map_err(|e| e.clone().with("reference", &at))?;
        (at, c)
    } else {
        let (b, id) = crate::write::in_block(p, text, "component")?;
        let placed = b
            .components
            .get(&id)
            .ok_or_else(|| not_found(format!("block {} has no component {id}", b.id)))?
            .item
            .as_ref()
            .map_err(|e| e.clone().with("reference", text))?;
        let alias = placed.of.library.as_ref().map_or(SELF, Id::as_str);
        (
            ref_text(alias, ObjKind::Libcomp, &placed.of.id),
            p.libcomp(SELF, &placed.of)?,
        )
    };
    let (url, source) = match c.datasheet_url() {
        Some((u, s)) => (Some(u), Some(s)),
        None => (None, None),
    };
    Ok(json!({
        "libcomp": at,
        "url": url,
        "source": source,
        "maker_datasheet": c.maker_datasheet,
        "datasheet": c.datasheet,
    }))
}

/// `symbol.scene` (ryueda 19.E): a symbol of any library alone, its units
/// laid out on one sheet and painted as `scene` paints a sheet in
/// `theme`: the same `items` and `owners` (each unit's reference
/// `<symbol>/u<n>`), nanometres, y up, with the drawn `bbox`, the paper's
/// colours and its library's revision.
pub fn symbol_scene(p: &Project, target: &str, theme: ryusch::style::Theme) -> Result<Value> {
    use std::collections::BTreeSet;
    let (at, id, sid, block, layout) = symbol_alone(p, target)?;
    let lib = p.library(&self::target(target, ObjKind::Symbol)?.0)?;
    let look = ryusch::style::Look::builtin(theme);
    let painted = symbol_painted(&block, &layout, &sid, &look);
    let parts: BTreeSet<&str> = block.parts.iter().map(|x| x.key.as_str()).collect();
    let owned = crate::scene::owned(
        &id,
        &[],
        [0, 0],
        &painted,
        &parts,
        None,
        &BTreeSet::new(),
        &|_| None,
        &|_| (Vec::new(), Vec::new()),
    );
    const STEP: i64 = 2_540_000;
    let bbox_rect = painted
        .items
        .iter()
        .filter_map(crate::scene::item_box)
        .reduce(|a, b| a.union(b));
    let bbox = bbox_rect.map(|r| json!([[r.min[0], r.min[1]], [r.max[0], r.max[1]]]));
    let items: Value = serde_json::from_str(&owned.items)
        .map_err(|e| Error::new(Code::Internal, format!("a symbol's items: {e}")))?;
    let owners: Value = serde_json::from_str(&owned.owners)
        .map_err(|e| Error::new(Code::Internal, format!("a symbol's owners: {e}")))?;
    let name = layout
        .sheets
        .get(&sid)
        .map(|s| s.name.clone())
        .unwrap_or_default();
    // The paper is what it draws, a grid step round it: the window reads a
    // scene's paper as its extent.
    let paper = bbox_rect.map(|r| {
        [
            [r.min[0] - STEP, r.min[1] - STEP],
            [r.max[0] + STEP, r.max[1] + STEP],
        ]
    });
    Ok(json!({
        "schema": crate::OUTPUT_SCHEMA,
        "symbol": at,
        "block": id,
        "name": name,
        "units": block.parts.len(),
        "theme": theme,
        "sheet": sid,
        "sheets": [{"sheet": sid, "name": name}],
        "paper": {
            "size": paper.map(|[a, b]| [b[0] - a[0], b[1] - a[1]]),
            "rect": paper,
            "colour": look.role(ryusch::style::Role::Paper).hex(),
            "canvas": look.role(ryusch::style::Role::Canvas).hex(),
        },
        "pins": [],
        "findings": [],
        "bbox": bbox,
        "items": items,
        "owners": owners,
        "revision": lib.revision,
    }))
}

/// What a request gives of a library component: every field may be
/// left out (an edit keeps what it doesn't give).
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompFields {
    /// A part record (`lcsc:C1525`, `mpn:…`) whose identifiers to take:
    /// maker, part number, description, datasheet, category and its
    /// supplier offers, never its parameters (design 347). Fields given
    /// win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datasheet: Option<String>,
    /// The maker's datasheet, a URL (ryueda 19.E); `""` takes it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_datasheet: Option<String>,
    /// Merged into the parameters; `null` removes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// The whole list: `[{supplier, sku}]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<crate::schema::foreign::Offer>>")]
    pub offers: Option<Vec<crate::libcomp::Offer>>,
    /// One of the categories (`resistor`, `capacitor`, …); `""` puts it
    /// back to the one the prefix gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// The whole list of alternates, replacing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternates: Option<Vec<crate::libcomp::Alternate>>,
    /// Alternates to take off, by part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_alternates: Option<Vec<String>>,
    /// Alternates to add; one with a part number already listed replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_alternates: Option<Vec<crate::libcomp::Alternate>>,
    /// Offers for alternates, each naming its alternate's part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate_offers: Option<Vec<AlternateOffer>>,
    /// The whole list, the default first: `[{footprint, pins?}]`, each
    /// footprint `<id>` or `lib/<alias>/footprint/<id>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprints: Option<Vec<FootprintArg>>,
    /// Merged into the pin data by pin, then by field (ryueda 18.E):
    /// `{PIN: {domain, tolerant, vih, vil, voh, role}}`; a `null` field
    /// takes it off, a `null` pin takes the pin's off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_data: Option<serde_json::Map<String, Value>>,
    /// Placed for its copper alone, never bought (ryueda 18.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_only: Option<bool>,
    /// Its jumper, `{kind, default, groups?}` (ryueda 16.E); `null` takes
    /// it off.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub jumper: Option<Value>,
    /// Assembly corrections by form, merged into its own (ryueda 23.F,
    /// #1608): `{"jlc": "270deg"}`, each a quarter turn; `null` takes
    /// one off, and the footprint's applies again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assembly: Option<serde_json::Map<String, Value>>,
}

/// A field given, `null` included: `Some(Value::Null)`, where serde's own
/// `Option` would read `null` as left out.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    <Value as serde::Deserialize>::deserialize(d).map(Some)
}

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FootprintArg {
    pub footprint: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pins: std::collections::BTreeMap<String, Vec<String>>,
}

/// An offer for one of a component's alternates.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlternateOffer {
    pub mpn: String,
    pub supplier: String,
    pub sku: String,
}

/// A request's object reference as a file's: no `library` for this
/// project's own.
fn lib_ref(text: &str, kind: ObjKind) -> Result<crate::libcomp::LibRef> {
    let (alias, id) = target(text, kind)?;
    let library = (alias != SELF)
        .then(|| Id::parse(&alias, "library alias"))
        .transpose()?;
    Ok(crate::libcomp::LibRef { library, id })
}

/// `c` with `f`'s fields written over it.
fn fill(c: &mut crate::libcomp::LibComp, f: &CompFields) -> Result<()> {
    if let Some(s) = &f.symbol {
        if s.starts_with("kicad:") {
            return Err(Error::new(
                Code::InvalidParam,
                "a kicad: symbol is made by libcomp create --from: name one of a library here",
            )
            .with("param", "symbol"));
        }
        c.symbol = lib_ref(s, ObjKind::Symbol).map_err(|e| e.with("param", "symbol"))?;
    }
    for (field, into) in [
        (&f.prefix, &mut c.prefix),
        (&f.value, &mut c.value),
        (&f.description, &mut c.description),
        (&f.datasheet, &mut c.datasheet),
        (&f.maker_datasheet, &mut c.maker_datasheet),
        (&f.manufacturer, &mut c.manufacturer),
        (&f.mpn, &mut c.mpn),
    ] {
        if let Some(v) = field {
            *into = v.clone();
        }
    }
    if let Some(params) = &f.parameters {
        for (k, v) in params {
            match v {
                Value::Null => {
                    c.parameters.remove(k);
                }
                Value::String(s) => {
                    c.parameters.insert(k.clone(), s.clone());
                }
                v => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("parameter {k} is text (\"50 V\", \"X7R\"), not {v}"),
                    )
                    .with("param", format!("parameters/{k}")));
                }
            }
        }
    }
    if let Some(only) = f.footprint_only {
        c.footprint_only = only;
    }
    if let Some(by_form) = &f.assembly {
        for (form, v) in by_form {
            let param = format!("assembly/{form}");
            Id::parse(form, "assembly form").map_err(|e| e.with("param", &param))?;
            if v.is_null() {
                c.assembly.rotation_mdeg.remove(form);
                continue;
            }
            let mdeg = crate::coord::mdeg(v)
                .map_err(|e| e.with("param", &param))?
                .rem_euclid(360_000);
            if mdeg % 90_000 != 0 {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("the {form} correction is a quarter turn: 0, 90, 180 or 270 degrees"),
                )
                .with("param", &param)
                .with("wanted", json!(["0deg", "90deg", "180deg", "270deg"])));
            }
            c.assembly.rotation_mdeg.insert(form.clone(), mdeg);
        }
    }
    if let Some(pd) = &f.pin_data {
        for (pin, v) in pd {
            let bad = |why: String| {
                Error::new(Code::InvalidParam, why).with("param", format!("pin_data/{pin}"))
            };
            match v {
                Value::Null => {
                    c.pin_data.remove(pin);
                }
                Value::Object(given) => {
                    let mut now = match serde_json::to_value(
                        c.pin_data.get(pin).cloned().unwrap_or_default(),
                    ) {
                        Ok(Value::Object(m)) => m,
                        _ => serde_json::Map::new(),
                    };
                    for (k, fv) in given {
                        if fv.is_null() {
                            now.remove(k);
                        } else {
                            now.insert(k.clone(), fv.clone());
                        }
                    }
                    if now.is_empty() {
                        c.pin_data.remove(pin);
                    } else {
                        let d: crate::libcomp::PinData = serde_json::from_value(Value::Object(now))
                            .map_err(|e| bad(format!("pin_data for {pin} doesn't read: {e}")))?;
                        c.pin_data.insert(pin.clone(), d);
                    }
                }
                v => return Err(bad(format!("pin_data for {pin} is an object, not {v}"))),
            }
        }
    }
    if let Some(o) = &f.offers {
        c.offers = o.clone();
    }
    if let Some(list) = &f.footprints {
        c.footprints = list
            .iter()
            .enumerate()
            .map(|(i, u)| {
                Ok(crate::libcomp::Use {
                    footprint: lib_ref(&u.footprint, ObjKind::Footprint)
                        .map_err(|e| e.with("param", format!("footprints/{i}/footprint")))?,
                    pins: u.pins.clone(),
                })
            })
            .collect::<Result<_>>()?;
    }
    if let Some(cat) = &f.category {
        c.category = match cat.as_str() {
            "" => None,
            s => Some(crate::libcomp::Category::parse(s).ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!(
                        "{s} isn't a category: {}",
                        crate::libcomp::Category::names().join(", ")
                    ),
                )
                .with("param", "category")
            })?),
        };
    }
    if let Some(all) = &f.alternates {
        c.alternates = all.clone();
    }
    if let Some(j) = &f.jumper {
        c.jumper = match j {
            Value::Null => None,
            v => Some(serde_json::from_value(v.clone()).map_err(|e| {
                Error::new(
                    Code::InvalidParam,
                    format!("a jumper is {{kind, default, groups?}}: {e}"),
                )
                .with("param", "jumper")
            })?),
        };
    }
    for mpn in f.remove_alternates.iter().flatten() {
        let before = c.alternates.len();
        c.alternates.retain(|a| &a.mpn != mpn);
        if c.alternates.len() == before {
            return Err(Error::new(
                Code::NotFound,
                format!("no alternate has part number {mpn}"),
            )
            .with("param", "remove_alternates")
            .with("mpn", mpn));
        }
    }
    for a in f.add_alternates.iter().flatten() {
        match c.alternates.iter_mut().find(|x| x.mpn == a.mpn) {
            Some(x) => *x = a.clone(),
            None => c.alternates.push(a.clone()),
        }
    }
    for o in f.alternate_offers.iter().flatten() {
        let a = c
            .alternates
            .iter_mut()
            .find(|x| x.mpn == o.mpn)
            .ok_or_else(|| {
                Error::new(
                    Code::NotFound,
                    format!(
                        "no alternate has part number {}; add the alternate first",
                        o.mpn
                    ),
                )
                .with("param", "alternate_offers")
                .with("mpn", &o.mpn)
            })?;
        let offer = crate::libcomp::Offer {
            supplier: o.supplier.clone(),
            sku: o.sku.clone(),
        };
        if !a.offers.contains(&offer) {
            a.offers.push(offer);
        }
    }
    if c.prefix.is_empty() || !c.prefix.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return Err(Error::new(
            Code::InvalidParam,
            "a prefix is the reference designator's letters: R, C, U, SW",
        )
        .with("param", "prefix"));
    }
    Ok(())
}

/// What `c`'s checks find, as this project's library would hold it.
fn comp_faults(p: &Project, c: &crate::libcomp::LibComp) -> Vec<Fault> {
    let footprints: Vec<Result<&crate::footprint::Footprint>> = c
        .footprints
        .iter()
        .map(|u| p.footprint(SELF, &u.footprint))
        .collect();
    let mut out = c.check(p.symbol(SELF, &c.symbol), &footprints);
    out.extend(c.check_data());
    out.extend(c.judge_jumper(p.symbol(SELF, &c.symbol).ok()));
    if let Ok(lib) = p.library(SELF) {
        out.extend(crate::sim::check::check(
            c,
            p.symbol(SELF, &c.symbol).ok(),
            lib,
        ));
        out.extend(crate::si::binding::check(
            c,
            p.symbol(SELF, &c.symbol).ok(),
            lib,
        ));
    }
    out
}

fn comp_json(lib: &Library, id: &Id) -> Result<Value> {
    let at = ref_text(&lib.alias, ObjKind::Libcomp, id);
    let l = lib.components.get(id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let c = l
        .item
        .as_ref()
        .map_err(|e| e.clone().with("reference", &at))?;
    let (category, inferred) = c.category();
    Ok(json!({
        "reference": at,
        "path": lib.path(ObjKind::Libcomp, id),
        "libcomp": c,
        "category": category,
        "category_inferred": inferred,
        "faults": fault::list(&l.faults),
        "revision": lib.revision,
    }))
}

/// The one record `from` names, from this machine's sources but the
/// library: refused where none, or several, match.
pub fn record_from(
    p: &Project,
    from: &str,
    cats: &crate::parts::Catalogues,
) -> Result<ryueda_parts::record::Record> {
    let (mut recs, warnings, mut searched) = crate::parts::records_of(p, from, cats)?;
    let library = ryueda_parts::library::Library::NAME;
    recs.retain(|r| r.source != library);
    // By part number, only the number asked for makes a part: a source
    // compares letters and digits alone, and what it drops may be what
    // tells two parts apart (#1902, question 2646).
    let k = ryueda_parts::source::Key::parse(from)?;
    if k.is_mpn() && !recs.is_empty() {
        let (exact, near): (Vec<_>, Vec<_>) = recs.into_iter().partition(|r| r.is_mpn(&k.key));
        if exact.is_empty() {
            let near: Vec<Value> = near
                .iter()
                .map(|r| json!({"key": r.key_text(), "mpn": r.mpn}))
                .collect();
            return Err(Error::new(
                Code::PartsNotFound,
                format!(
                    "no source here has a part numbered exactly {}; {} near it: name one by its key if it is the part",
                    k.key,
                    near.len()
                ),
            )
            .with("key", from)
            .with("near", near)
            .with("warnings", warnings));
        }
        recs = exact;
    }
    searched.retain(|n| *n != library);
    // A distributor's records are fetched by `parts show` (with the
    // daemon's lock released) and kept a day; a write reads only those.
    let live: Vec<&str> = searched
        .iter()
        .copied()
        .filter(|n| ryueda_parts::distributor::distributor(n).is_some())
        .collect();
    match recs.len() {
        0 if !live.is_empty() => Err(Error::new(
            Code::PartsNotFound,
            format!("this machine keeps no record of {from}; run ryueda parts show {from} first"),
        )
        .with("key", from)
        .with("searched", searched)
        .with("warnings", warnings)
        .with("command", format!("ryueda parts show {from}"))),
        0 => Err(
            Error::new(Code::PartsNotFound, format!("no source here has {from}"))
                .with("key", from)
                .with("searched", searched)
                .with("warnings", warnings),
        ),
        1 => Ok(recs.remove(0)),
        n => Err(Error::new(
            Code::InvalidParam,
            format!("{from} names {n} parts; name one by its key"),
        )
        .with("param", "from")
        .with(
            "keys",
            recs.iter().map(|r| r.key_text()).collect::<Vec<_>>(),
        )),
    }
}

/// `f` with the record's identifiers where `f` doesn't give them.
fn from_record(f: &CompFields, r: &ryueda_parts::record::Record) -> CompFields {
    let mut out = f.clone();
    let take = |given: &mut Option<String>, have: &str| {
        if given.is_none() && !have.is_empty() {
            *given = Some(have.to_owned());
        }
    };
    take(&mut out.manufacturer, &r.manufacturer);
    take(&mut out.mpn, &r.mpn);
    take(&mut out.description, &r.description);
    take(&mut out.datasheet, &r.datasheet);
    if out.category.is_none() {
        out.category = r.category.map(|c| c.as_str().to_owned());
    }
    if out.offers.is_none() && !r.offers.is_empty() {
        out.offers = Some(r.offers.clone());
    }
    out
}

/// `have` with the offers of `record`'s suppliers (matched without regard
/// to case, as `catalogue::for_supplier` matches them) replaced by the
/// record's, where the first of them was, else after the rest; every
/// other supplier's offers kept as they are.
fn merged_offers(
    have: &[ryueda_parts::record::Offer],
    record: &[ryueda_parts::record::Offer],
) -> Vec<ryueda_parts::record::Offer> {
    let norm = |s: &str| s.trim().to_ascii_lowercase();
    let theirs: Vec<String> = record.iter().map(|o| norm(&o.supplier)).collect();
    let mut out = Vec::with_capacity(have.len() + record.len());
    let mut placed = false;
    for o in have {
        if theirs.contains(&norm(&o.supplier)) {
            if !placed {
                out.extend(record.iter().cloned());
                placed = true;
            }
        } else {
            out.push(o.clone());
        }
    }
    if !placed {
        out.extend(record.iter().cloned());
    }
    out
}

/// `r`'s text read in library `alias`: `lib/<alias>/<kind>/<id>`.
fn text_from(r: &crate::libcomp::LibRef, alias: &str, kind: ObjKind) -> String {
    let alias = r.library.as_ref().map_or(alias, |a| a.as_str());
    ref_text(alias, kind, &r.id)
}

/// What library components of `category` and `package` in every usable
/// library use most: the symbol, the first footprint and the prefix
/// (ties: the least), with how many use each.
struct Proposed {
    symbol: Option<(String, usize)>,
    footprint: Option<(String, usize)>,
    prefix: Option<(String, usize)>,
}

fn proposed(
    p: &Project,
    category: Option<crate::libcomp::Category>,
    package: Option<&str>,
) -> Proposed {
    let mut symbols: BTreeMap<String, usize> = BTreeMap::new();
    let mut footprints: BTreeMap<String, usize> = BTreeMap::new();
    let mut prefixes: BTreeMap<String, usize> = BTreeMap::new();
    for (alias, lib) in p.libraries.iter() {
        let Ok(lib) = lib else { continue };
        for l in lib.components.values() {
            let Ok(c) = &l.item else { continue };
            if Some(c.category().0) != category {
                continue;
            }
            let pkg = c.parameters.get("package").map(|x| x.trim().to_lowercase());
            if package
                .is_some_and(|want| pkg.as_deref() != Some(want.trim().to_lowercase().as_str()))
            {
                continue;
            }
            *symbols
                .entry(text_from(&c.symbol, alias, ObjKind::Symbol))
                .or_default() += 1;
            if let Some(u) = c.footprints.first() {
                *footprints
                    .entry(text_from(&u.footprint, alias, ObjKind::Footprint))
                    .or_default() += 1;
            }
            *prefixes.entry(c.prefix.clone()).or_default() += 1;
        }
    }
    let best = |m: BTreeMap<String, usize>| {
        m.into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
    };
    Proposed {
        symbol: best(symbols),
        footprint: best(footprints),
        prefix: best(prefixes),
    }
}

/// What `libcomp create --from` and `edit --from` answer of the record.
fn from_json(r: &ryueda_parts::record::Record) -> Value {
    let mut v = json!({
        "key": r.key_text(),
        "source": r.source,
        "parameters": r.parameters,
        "attribution": r.attribution,
        "fetched_at": r.fetched_at,
    });
    if !r.parameters.is_empty() {
        v["note"] =
            json!("the record's parameters aren't copied: give those you want with --param");
    }
    v
}

/// `libcomp.create`: a library component, its ID made from `name` unless
/// given, tying a symbol to its footprints. With `from`, a record's
/// identifiers fill what isn't given, and a symbol, footprint and prefix
/// left out are those the library's components of its category and
/// package use most.
pub fn libcomp_create(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    fields: &CompFields,
    expected: Option<&str>,
    cats: &crate::parts::Catalogues,
) -> Result<Value> {
    let p = session.project();
    let mut chose = serde_json::Map::new();
    let mut from = None;
    let filled;
    let fields = match &fields.from {
        None => fields,
        Some(key) => {
            let r = record_from(p, key, cats)?;
            let mut f = from_record(fields, &r);
            let pr = proposed(
                p,
                r.category,
                r.parameters.get("package").map(String::as_str),
            );
            if f.symbol.is_none() {
                let (sym, uses) = pr.symbol.clone().ok_or_else(|| {
                    Error::new(
                        Code::InvalidParam,
                        "no library component of this category and package to take a symbol from; give --symbol",
                    )
                    .with("param", "symbol")
                })?;
                chose.insert("symbol".into(), json!({"reference": sym, "uses": uses}));
                f.symbol = Some(sym);
            }
            if f.footprints.is_none()
                && let Some((fp, uses)) = pr.footprint.clone()
            {
                chose.insert("footprint".into(), json!({"reference": fp, "uses": uses}));
                f.footprints = Some(vec![FootprintArg {
                    footprint: fp,
                    pins: Default::default(),
                }]);
            }
            if f.prefix.is_none()
                && let Some((px, uses)) = pr.prefix.clone()
            {
                chose.insert("prefix".into(), json!({"prefix": px, "uses": uses}));
                f.prefix = Some(px);
            }
            from = Some(from_json(&r));
            filled = f;
            &filled
        }
    };
    let lib = writable(p, SELF)?;
    check_revision("library self", &lib.revision, expected)?;
    let id = match id {
        Some(t) => {
            let id = Id::parse(t, "libcomp")?;
            if lib.has(ObjKind::Libcomp, id.as_str()) {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("the library already has libcomp {id}"),
                )
                .with("reference", ref_text(SELF, ObjKind::Libcomp, &id)));
            }
            id
        }
        None => name::free(name, |s| lib.has(ObjKind::Libcomp, s)),
    };
    let symbol = fields.symbol.as_deref().ok_or_else(|| {
        Error::new(Code::InvalidParam, "a library component names its symbol")
            .with("param", "symbol")
    })?;
    let mut c = crate::libcomp::LibComp {
        symbol: lib_ref(symbol, ObjKind::Symbol)?,
        prefix: String::new(),
        value: String::new(),
        description: String::new(),
        datasheet: String::new(),
        maker_datasheet: String::new(),
        parameters: Default::default(),
        manufacturer: String::new(),
        mpn: String::new(),
        offers: Vec::new(),
        category: None,
        alternates: Vec::new(),
        footprints: Vec::new(),
        sim: None,
        si: None,
        jumper: None,
        pin_data: Default::default(),
        footprint_only: false,
        assembly: Default::default(),
    };
    fill(&mut c, fields)?;
    let errors = added_errors(&[], &comp_faults(p, &c));
    if !errors.is_empty() {
        return Err(refused(&format!("libcomp {id}"), &errors));
    }
    let path = lib.path(ObjKind::Libcomp, &id);
    let bare = c.parameters.is_empty();
    save(
        session,
        &path,
        &c,
        crate::libcomp::KIND,
        crate::libcomp::format_of(&c),
    )?;
    let mut v = comp_json(session.project().library(SELF)?, &id)?;
    if let Some(from) = from {
        v["from"] = from;
        v["chose"] = Value::Object(chose);
        v["warnings"] = json!(if bare {
            vec![json!({
                "code": "parameter_missing_from",
                "message": format!("{id} has no parameters: type them with --param (the record's are under from.parameters)"),
            })]
        } else {
            Vec::new()
        });
    }
    Ok(v)
}

/// What `libcomp create --from` makes besides the component (#1593).
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Make {
    #[serde(flatten)]
    pub ask: crate::partmake::Ask,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_findings: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

/// `libcomp.create` with `from` and making: the record's symbol,
/// footprint and model made from this machine's KiCad (`libs`), the
/// component tying them, all checked and linted in memory and written as
/// one change (or shown, on a dry run). Refused with the written objects'
/// `faults` when they would hold a library error, and with `findings`
/// when the new symbol has a lint finding, unless `allow_findings`.
#[allow(clippy::too_many_arguments)]
pub fn libcomp_create_made(
    session: &mut Session,
    name: &str,
    id: Option<&str>,
    fields: &CompFields,
    expected: Option<&str>,
    cats: &crate::parts::Catalogues,
    make: &Make,
    libs: &crate::kicadlib::Libraries,
) -> Result<Value> {
    use crate::partmake::{ModelPlan, SymbolPlan};
    let key = fields.from.as_deref().ok_or_else(|| {
        Error::new(Code::InvalidParam, "making a part takes --from").with("param", "from")
    })?;
    let p = session.project();
    let lib = writable(p, SELF)?;
    check_revision("library self", &lib.revision, expected)?;
    if let Some(t) = id
        && lib.has(ObjKind::Libcomp, t)
    {
        return Err(Error::new(
            Code::DuplicateId,
            format!("the library already has libcomp {t}"),
        )
        .with(
            "reference",
            ref_text(SELF, ObjKind::Libcomp, &Id::parse(t, "libcomp")?),
        ));
    }
    let mut r = record_from(p, key, cats)?;
    if let Some(m) = &fields.mpn {
        r.mpn = m.clone();
    }
    let ask = crate::partmake::Ask {
        has_symbol: fields.symbol.is_some(),
        ..make.ask.clone()
    };
    let d = crate::partmake::decide(&r, &ask, libs)?;
    let review = serde_json::to_value(&d.needs_review).expect("reviews serialize");
    let mut f = from_record(fields, &r);
    let mut made = serde_json::Map::new();
    let mut plan = crate::libimport::Plan {
        alias: SELF.to_owned(),
        planned: Vec::new(),
        model_files: Default::default(),
        models_added: Vec::new(),
        models_reused: 0,
        models_found: Vec::new(),
        spice: None,
        notices: Vec::new(),
        refused: Vec::new(),
    };
    // The footprint and its model, through the KiCad import's own plan.
    if let Some(fp) = &d.footprint {
        let file = libs
            .footprint_file(&fp.lib, &fp.name)
            .expect("decide checked it");
        let mut models: Vec<std::path::PathBuf> = libs.models.iter().cloned().collect();
        models.extend(libs.cache.as_ref().map(|c| c.join("models")));
        let opts = crate::kicad::import::Options {
            paths: vec![file.clone()],
            models: if make.ask.model { models } else { Vec::new() },
            ..Default::default()
        };
        // Only the folders found here: a model the caller didn't ask for
        // isn't looked for anywhere else (ryueda 22.C's variables).
        let vars = crate::kicad::vars::Vars {
            given: opts.models.clone(),
            ..Default::default()
        };
        let fplan = crate::kicad::import::plan_with(session, &opts, &vars)?;
        if !fplan.refused.is_empty() {
            return Err(Error::new(
                Code::InvalidDocument,
                format!("KiCad's {}:{} doesn't import", fp.lib, fp.name),
            )
            .with("path", file.display().to_string()));
        }
        let mut fplan = fplan;
        // Without a model asked for, no models folder is given, so the
        // footprint is planned without its model.
        let planned = fplan.planned.remove(0);
        let fid = planned.id.clone();
        let path = session
            .project()
            .library(SELF)?
            .path(ObjKind::Footprint, &fid);
        let have = session.snapshot().get(&path).cloned();
        let source = match have {
            // The library's own, kept (plan decision 5).
            Some(b) if *b != *planned.text.as_bytes() => "library",
            _ => {
                plan.planned.push(planned);
                plan.model_files = fplan.model_files;
                plan.models_added = fplan.models_added;
                plan.models_reused = fplan.models_reused;
                plan.notices = fplan.notices;
                "kicad"
            }
        };
        made.insert(
            "footprint".into(),
            json!({
                "from": source,
                "name": format!("{}:{}", fp.lib, fp.name),
                "reference": ref_text(SELF, ObjKind::Footprint, &fid),
            }),
        );
        let stored = !plan.models_added.is_empty() || plan.models_reused > 0;
        made.insert(
            "model".into(),
            match (&d.model, stored, source) {
                (ModelPlan::None, _, _) => json!({"state": "none"}),
                (_, _, "library") => json!({"state": "library"}),
                (_, true, _) => json!({"state": "stored"}),
                (_, false, _) => json!({"state": "missing"}),
            },
        );
        if f.footprints.is_none() {
            f.footprints = Some(vec![FootprintArg {
                footprint: fid.to_string(),
                pins: Default::default(),
            }]);
        }
    }
    // The symbol.
    let (st, from) = session.project().standards_for(SELF)?;
    let mut new_symbol = None;
    match &d.symbol {
        _ if f.symbol.is_some() => {}
        SymbolPlan::None => {
            return Err(Error::new(
                Code::InvalidParam,
                "no symbol to make for this part; give --symbol, or --pins from the datasheet",
            )
            .with("param", "symbol")
            .with("needs_review", review));
        }
        SymbolPlan::Template(class) => {
            let pr = proposed(
                session.project(),
                r.category,
                r.parameters.get("package").map(String::as_str),
            );
            match pr.symbol {
                Some((sym, uses)) => {
                    made.insert(
                        "symbol".into(),
                        json!({"from": "library", "reference": sym, "uses": uses}),
                    );
                    f.symbol = Some(sym);
                }
                None => {
                    let sid = Id::parse(class.as_str(), "symbol")?;
                    let lib = session.project().library(SELF)?;
                    if !lib.has(ObjKind::Symbol, sid.as_str()) {
                        let s = crate::template::template(class.as_str(), *class, &[], &st)?;
                        new_symbol = Some((sid.clone(), s));
                    }
                    made.insert(
                        "symbol".into(),
                        json!({
                            "from": "template",
                            "class": class.as_str(),
                            "reference": ref_text(SELF, ObjKind::Symbol, &sid),
                        }),
                    );
                    f.symbol = Some(sid.to_string());
                }
            }
        }
        SymbolPlan::Pins {
            name: sname,
            class,
            from: pins_from,
            pins,
        } => {
            let s = crate::template::from_pins(sname, *class, pins, &st)?;
            let lib = session.project().library(SELF)?;
            // A named symbol the library drew before is that one: a second
            // header doesn't bring a second `conn_01x02`.
            let first = name::free(sname, |_| false);
            let have = make.ask.symbol_name.is_some()
                && lib
                    .symbols
                    .get(&first)
                    .is_some_and(|l| l.item.as_ref().is_ok_and(|x| *x == s));
            let sid = if have {
                first
            } else {
                name::free(sname, |x| lib.has(ObjKind::Symbol, x))
            };
            let mut v = serde_json::to_value(pins_from).expect("serializes");
            if have {
                v = json!({"from": "library"});
            }
            v["name"] = json!(sname);
            v["reference"] = json!(ref_text(SELF, ObjKind::Symbol, &sid));
            made.insert("symbol".into(), v);
            f.symbol = Some(sid.to_string());
            if !have {
                new_symbol = Some((sid, s));
            }
        }
    }
    let mut noted = Vec::new();
    // The new symbol's lint, before anything is written.
    if let Some((sid, s)) = &new_symbol {
        let prefs = crate::lint::prefs(session.project());
        let cx = crate::symlint::Context {
            standards: &st,
            prefs: &prefs,
            from: &from,
        };
        // A side the pin table gives is the caller's: what the lint says
        // of it alone is answered, never a refusal (#1901).
        let sided: BTreeSet<&str> = (make.ask.pins.iter().flatten())
            .filter(|p| p.side.is_some())
            .map(|p| p.number.as_str())
            .collect();
        let (kept, findings): (Vec<_>, Vec<_>) = crate::symlint::lint(s, s.class, &cx)
            .into_iter()
            .partition(|x| {
                x.code == "sym_pin_side"
                    && !x.pins.is_empty()
                    && x.pins.iter().all(|n| sided.contains(n.as_str()))
            });
        noted = kept;
        if !findings.is_empty() && !make.allow_findings {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "the drawn symbol has {} lint finding(s); --allow-findings writes it anyway",
                    findings.len()
                ),
            )
            .with("param", "allow_findings")
            .with("reference", ref_text(SELF, ObjKind::Symbol, sid))
            .with("findings", findings));
        }
        plan.planned.push(crate::libimport::Planned {
            kind: ObjKind::Symbol,
            id: sid.clone(),
            text: doc::to_string(s, symbol::KIND, symbol::format_of(s)),
        });
    }
    if f.prefix.is_none() {
        f.prefix = Some(crate::partmake::prefix_for(r.category).to_owned());
    }
    // The component.
    let lib = session.project().library(SELF)?;
    let cid = match id {
        Some(t) => Id::parse(t, "libcomp")?,
        None => name::free(name, |x| lib.has(ObjKind::Libcomp, x)),
    };
    let mut c = crate::libcomp::LibComp {
        symbol: lib_ref(f.symbol.as_deref().expect("set above"), ObjKind::Symbol)?,
        prefix: String::new(),
        value: String::new(),
        description: String::new(),
        datasheet: String::new(),
        maker_datasheet: String::new(),
        parameters: Default::default(),
        manufacturer: String::new(),
        mpn: String::new(),
        offers: Vec::new(),
        category: None,
        alternates: Vec::new(),
        footprints: Vec::new(),
        sim: None,
        si: None,
        jumper: None,
        pin_data: Default::default(),
        footprint_only: false,
        assembly: Default::default(),
    };
    fill(&mut c, &f)?;
    plan.planned.push(crate::libimport::Planned {
        kind: ObjKind::Libcomp,
        id: cid.clone(),
        text: doc::to_string(&c, crate::libcomp::KIND, crate::libcomp::format_of(&c)),
    });
    let gate = if make.allow_findings {
        crate::libimport::Gate::Write
    } else {
        crate::libimport::Gate::RefuseErrors
    };
    let written = crate::libimport::finish(session, plan, make.dry_run, &gate)?;
    let mut v = if make.dry_run {
        json!({"libcomp": c, "reference": ref_text(SELF, ObjKind::Libcomp, &cid)})
    } else {
        comp_json(session.project().library(SELF)?, &cid)?
    };
    v["from"] = from_json(&r);
    v["made"] = Value::Object(made);
    v["needs_review"] = review;
    if !noted.is_empty() {
        v["findings"] = json!(noted);
    }
    v["dry_run"] = json!(make.dry_run);
    v["files"] = written["files"].clone();
    v["faults"] = written["faults"].clone();
    v["revision"] = written["revision"].clone();
    Ok(v)
}

/// `libcomp.edit`: the fields given replace the component's, its
/// parameters merged. With `from`, each of a record's identifiers the
/// fields don't give is taken where the component's differs (`changed`
/// names them); with nothing to change, nothing is written.
pub fn libcomp_edit(
    session: &mut Session,
    target: &str,
    fields: &CompFields,
    expected: Option<&str>,
    cats: &crate::parts::Catalogues,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    let loaded = lib.components.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut c = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    let (mut changed, mut from) = (Vec::new(), None);
    let filled;
    let fields = match &fields.from {
        None => fields,
        Some(key) => {
            let r = record_from(p, key, cats)?;
            let mut f = fields.clone();
            let mut take =
                |name: &'static str, given: &mut Option<String>, have: &str, now: &str| {
                    if given.is_none() && !have.is_empty() && have != now {
                        *given = Some(have.to_owned());
                        changed.push(name);
                    }
                };
            take(
                "manufacturer",
                &mut f.manufacturer,
                &r.manufacturer,
                &c.manufacturer,
            );
            take("mpn", &mut f.mpn, &r.mpn, &c.mpn);
            take(
                "description",
                &mut f.description,
                &r.description,
                &c.description,
            );
            take("datasheet", &mut f.datasheet, &r.datasheet, &c.datasheet);
            // Against the category the component has, inferred or not.
            if f.category.is_none()
                && let Some(rc) = r.category
                && rc != c.category().0
            {
                f.category = Some(rc.as_str().to_owned());
                changed.push("category");
            }
            if f.offers.is_none() && !r.offers.is_empty() {
                let merged = merged_offers(&c.offers, &r.offers);
                if merged != c.offers {
                    f.offers = Some(merged);
                    changed.push("offers");
                }
            }
            changed.sort_unstable();
            from = Some(from_json(&r));
            let only_from = CompFields {
                from: None,
                ..fields.clone()
            } == CompFields::default();
            if changed.is_empty() && only_from {
                let mut v = comp_json(lib, &id)?;
                v["changed"] = json!(changed);
                v["from"] = from.take().unwrap_or_default();
                return Ok(v);
            }
            filled = f;
            &filled
        }
    };
    // Only a fault the edit adds refuses it: one already in the file (a
    // KiCad import's `decoupling` field, say) blocks no unrelated edit.
    let had = crate::libcomp::pin_data_faults(&c);
    fill(&mut c, fields)?;
    if let Some((pointer, message)) = crate::libcomp::pin_data_faults(&c)
        .into_iter()
        .find(|f| !had.contains(f))
    {
        return Err(Error::new(Code::ParameterInvalid, message).with("pointer", pointer));
    }
    let errors = added_errors(&loaded.faults, &comp_faults(p, &c));
    if !errors.is_empty() {
        return Err(refused(&format!("libcomp {id}"), &errors));
    }
    let path = lib.path(ObjKind::Libcomp, &id);
    save(
        session,
        &path,
        &c,
        crate::libcomp::KIND,
        crate::libcomp::format_of(&c),
    )?;
    let mut v = comp_json(session.project().library(SELF)?, &id)?;
    if let Some(from) = from {
        v["changed"] = json!(changed);
        v["from"] = from;
    }
    Ok(v)
}

/// `libcomp.show`: a library component of any library, with its faults.
pub fn libcomp_show(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    comp_json(p.library(&alias)?, &id)
}

/// `libcomp.list`: every library component of a library (this project's
/// by default).
pub fn libcomp_list(p: &Project, library: Option<&str>) -> Result<Value> {
    let lib = p.library(library.unwrap_or(SELF))?;
    let list: Vec<Value> = lib
        .components
        .iter()
        .map(|(id, l)| {
            let mut v = json!({
                "id": id,
                "reference": ref_text(&lib.alias, ObjKind::Libcomp, id),
                "faults": l.faults.len(),
            });
            match &l.item {
                Ok(c) => {
                    v["prefix"] = json!(c.prefix);
                    v["value"] = json!(c.value);
                    v["mpn"] = json!(c.mpn);
                    // The Library tile filters by maker (ryueda 19.E).
                    v["manufacturer"] = json!(c.manufacturer);
                    v["footprints"] = json!(c.footprints.len());
                    v["category"] = json!(c.category().0);
                }
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    Ok(json!({"library": lib.alias, "revision": lib.revision, "libcomps": list}))
}

/// `libcomp.delete`: refused while a design places the component.
pub fn libcomp_delete(
    session: &mut Session,
    target: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    if !lib.components.contains_key(&id) {
        return Err(
            Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at),
        );
    }
    let placed = placed_by(p, &id);
    if !placed.is_empty() {
        return Err(Error::new(
            Code::HasDependents,
            format!(
                "{} place {at}; delete them or place another first",
                placed.join(", ")
            ),
        )
        .with("dependents", &placed));
    }
    let rel = lib.path(ObjKind::Libcomp, &id);
    delete(session, &rel)?;
    Ok(json!({
        "deleted": at,
        "revision": session.project().library(SELF)?.revision,
    }))
}

#[cfg(test)]
pub(crate) mod part_data_tests {
    use super::*;
    use crate::libcomp::Category;

    fn fields(v: Value) -> CompFields {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn fields_set_categories_and_alternates() {
        let mut c = crate::libcomp::tests::r_100k();
        let f = fields(json!({
            "category": "resistor",
            "add_alternates": [{"manufacturer": "Vishay", "mpn": "CRCW0402100KFKED"}],
            "alternate_offers": [{"mpn": "CRCW0402100KFKED", "supplier": "Mouser", "sku": "71-CRCW0402100KFKED"}]
        }));
        fill(&mut c, &f).unwrap();
        assert_eq!(c.category, Some(Category::Resistor));
        assert_eq!(c.alternates[0].offers.len(), 1);
        // The same again changes nothing.
        fill(&mut c, &f).unwrap();
        assert_eq!((c.alternates.len(), c.alternates[0].offers.len()), (1, 1));
        fill(
            &mut c,
            &fields(json!({"category": "", "remove_alternates": ["CRCW0402100KFKED"]})),
        )
        .unwrap();
        assert_eq!((c.category, c.alternates.len()), (None, 0));
        for (bad, code) in [
            (json!({"category": "valve"}), Code::InvalidParam),
            (json!({"remove_alternates": ["X"]}), Code::NotFound),
            (
                json!({"alternate_offers": [{"mpn": "X", "supplier": "LCSC", "sku": "C1"}]}),
                Code::NotFound,
            ),
        ] {
            assert_eq!(
                fill(&mut c, &fields(bad.clone())).unwrap_err().code,
                code,
                "{bad}"
            );
        }
    }

    /// A design project whose library holds the test library and `c_1u`,
    /// a 0402 capacitor drawn with symbol `r` on footprint
    /// `r_0402_1005metric`, open in a session.
    pub(crate) fn session_with_capacitor() -> (tempfile::TempDir, Session) {
        use crate::project::tests::{library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, crate::project::ProjectKind::Design, &[]);
        library_in(&board);
        let c = json!({
            "kind": crate::libcomp::KIND, "format": 2,
            "symbol": {"id": "r"}, "prefix": "C", "value": "1u", "category": "capacitor",
            "parameters": {"package": "0402"},
            "footprints": [{"footprint": {"id": "r_0402_1005metric"}}]
        });
        crate::source::write_atomic(
            &board.join("library/components/c_1u.json"),
            crate::canonical::to_string(&c),
        )
        .unwrap();
        let s = Session::open(&board).unwrap();
        (dir, s)
    }

    /// A library write in a dry run (ryueda 15.A): judged, answered, and
    /// nothing on disk; a create and a delete likewise.
    #[test]
    fn library_writes_run_dry() {
        let (dir, mut s) = session_with_capacitor();
        let fp = dir
            .path()
            .join("board/library/footprints/r_0402_1005metric.json");
        let before = std::fs::read(&fp).unwrap();
        s.begin_dry();
        footprint_edit(
            &mut s,
            "r_0402_1005metric",
            &FootprintFields {
                description: Some("Changed".into()),
                ..Default::default()
            },
            &[],
            None,
        )
        .unwrap();
        s.end_dry();
        assert_eq!(std::fs::read(&fp).unwrap(), before);
        let made = dir.path().join("board/library/footprints/tall.json");
        s.begin_dry();
        footprint_create(&mut s, "Tall", Some("tall"), None, None, None, &[], None).unwrap();
        s.end_dry();
        assert!(!made.exists());
        let c = dir.path().join("board/library/components/c_1u.json");
        s.begin_dry();
        libcomp_delete(&mut s, "c_1u", None).unwrap();
        s.end_dry();
        assert!(c.exists());
        // Out of the dry run the session is as it was: the edit is real.
        footprint_edit(
            &mut s,
            "r_0402_1005metric",
            &FootprintFields {
                description: Some("Changed".into()),
                ..Default::default()
            },
            &[],
            None,
        )
        .unwrap();
        assert_ne!(std::fs::read(&fp).unwrap(), before);
    }

    /// #1574: `footprint create --from` copies a footprint, canonical as
    /// ryueda writes it, and applies the ops to the copy.
    #[test]
    fn a_footprint_is_made_from_another() {
        let (dir, mut s) = session_with_capacitor();
        let v = footprint_create(
            &mut s,
            "R_0402_one",
            None,
            Some("r_0402_1005metric"),
            None,
            None,
            &[json!({"op": "remove", "pad": "p2"})],
            None,
        )
        .unwrap();
        assert_eq!(v["path"], "library/footprints/r_0402_one.json", "{v}");
        let root = dir.path().join("board");
        let rel = "library/footprints/r_0402_one.json";
        let text = std::fs::read_to_string(root.join(rel)).unwrap();
        let f: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(f["name"], "R_0402_one");
        assert_eq!(f["pads"].as_object().unwrap().len(), 1, "{f}");
        let p = crate::project::Project::load(&root).unwrap();
        assert!(
            crate::doctor::diagnose(&root, &p)
                .iter()
                .all(|i| !i.files.iter().any(|x| x == rel)),
            "doctor names the copy"
        );
        // A footprint that isn't there is not_found.
        let e =
            footprint_create(&mut s, "X", None, Some("nope"), None, None, &[], None).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    }

    /// Q2274, review: a copy from another library keeps a model only where
    /// this project has the same file at the same path; else it is refused
    /// at the model, and accepted with the model removed.
    #[test]
    fn a_footprint_copied_from_another_library_keeps_only_this_projects_models() {
        use crate::project::tests::{library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let (board, lib) = (dir.path().join("board"), dir.path().join("lib"));
        manifest(&lib, crate::project::ProjectKind::Library, &[]);
        let other_step = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        for (p, b) in crate::library::tests::files(other_step) {
            crate::source::write_atomic(&lib.join(p), b).unwrap();
        }
        manifest(
            &board,
            crate::project::ProjectKind::Design,
            &[("passives", "../lib")],
        );
        library_in(&board);
        let from = "lib/passives/footprint/r_0402_1005metric";
        let create = |s: &mut Session, name: &str, ops: &[Value]| {
            footprint_create(s, name, None, Some(from), None, None, ops, None)
        };
        let mut s = Session::open(&board).unwrap();
        // This project's file at that path holds other bytes: refused.
        let e = create(&mut s, "Copy", &[]).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(e.details["pointer"], "/models/0", "{e:?}");
        // With the model removed, accepted.
        let v = create(&mut s, "Bare", &[json!({"op": "remove", "model": 0})]).unwrap();
        let f: Value = serde_json::from_str(
            &std::fs::read_to_string(board.join(v["path"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        assert!(f.get("models").is_none_or(|m| m == &json!([])), "{f}");
        // The same file at the same path here: the model is kept.
        crate::source::write_atomic(
            &board.join("library/models/r_0402_1005metric.step"),
            other_step,
        )
        .unwrap();
        let mut s = Session::open(&board).unwrap();
        let v = create(&mut s, "Kept", &[]).unwrap();
        let f: Value = serde_json::from_str(
            &std::fs::read_to_string(board.join(v["path"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        assert_eq!(f["models"].as_array().map(Vec::len), Some(1), "{f}");
    }

    /// #1946: a ryucad model's path is relative to the library it is
    /// written in, so a copy keeps it only where it is the same project.
    #[test]
    fn a_copy_of_another_librarys_ryucad_model_is_refused() {
        use crate::project::tests::{library_in, manifest};
        let dir = tempfile::tempdir().unwrap();
        let (board, lib) = (dir.path().join("board"), dir.path().join("parts/lib"));
        std::fs::create_dir_all(&lib).unwrap();
        manifest(&lib, crate::project::ProjectKind::Library, &[]);
        library_in(&lib);
        std::fs::create_dir_all(dir.path().join("parts/case")).unwrap();
        std::fs::create_dir_all(dir.path().join("case")).unwrap();
        let at = lib.join("library/footprints/r_0402_1005metric.json");
        let mut f: Value = serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
        f["models"] = json!([{"model": {"ryucad": {
            "project": "../case", "part": "case", "rev": "A"}}}]);
        f["format"] = json!(2);
        crate::source::write_atomic(&at, f.to_string().as_bytes()).unwrap();
        manifest(
            &board,
            crate::project::ProjectKind::Design,
            &[("passives", "../parts/lib")],
        );
        library_in(&board);
        let mut s = Session::open(&board).unwrap();
        let from = "lib/passives/footprint/r_0402_1005metric";
        let create = |s: &mut Session, name: &str, ops: &[Value]| {
            footprint_create(s, name, None, Some(from), None, None, ops, None)
        };
        // `../case` is another folder from here.
        let e = create(&mut s, "Copy", &[]).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(e.details["pointer"], "/models/0", "{e:?}");
        create(&mut s, "Bare", &[json!({"op": "remove", "model": 0})]).unwrap();
        // One folder by both paths: kept.
        let near = dir.path().join("lib");
        std::fs::rename(&lib, &near).unwrap();
        manifest(
            &board,
            crate::project::ProjectKind::Design,
            &[("passives", "../lib")],
        );
        let mut s = Session::open(&board).unwrap();
        let v = create(&mut s, "Kept", &[]).unwrap();
        assert!(v.to_string().contains("../case"), "{v}");
    }

    /// A footprint's height (ryueda 9.C): set on create and edit, taken off
    /// with `none`, written at format 2 only while it has one.
    #[test]
    fn a_footprints_height_is_set_changed_and_taken_off() {
        let (dir, mut s) = session_with_capacitor();
        footprint_create(
            &mut s,
            "Tall",
            Some("tall"),
            None,
            None,
            Some("1.2mm"),
            &[],
            None,
        )
        .unwrap();
        let path = dir.path().join("board/library/footprints/tall.json");
        let read = |p: &std::path::Path| -> Value {
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
        };
        let v = read(&path);
        assert_eq!(
            (v["height_nm"].clone(), v["format"].clone()),
            (json!(1_200_000), json!(2)),
            "{v}"
        );
        let edit = |s: &mut Session, h: &str| {
            footprint_edit(
                s,
                "tall",
                &FootprintFields {
                    height: Some(h.into()),
                    ..Default::default()
                },
                &[],
                None,
            )
        };
        edit(&mut s, "3mm").unwrap();
        assert_eq!(read(&path)["height_nm"], 3_000_000);
        edit(&mut s, "none").unwrap();
        let v = read(&path);
        assert!(v.get("height_nm").is_none(), "{v}");
        assert_eq!(v["format"], 1);
        let e = edit(&mut s, "-1mm").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    /// The fixture catalogue synced into a cache of its own.
    pub(crate) fn synced_catalogue() -> (tempfile::TempDir, crate::parts::Catalogues) {
        let dir = tempfile::tempdir().unwrap();
        crate::parts::tests::synced(dir.path());
        let cats = crate::parts::Catalogues::at(dir.path(), 5_000, crate::parts::MAX_AGE);
        (dir, cats)
    }

    fn kicad_fixture() -> crate::kicadlib::Libraries {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
        crate::kicadlib::Libraries::find(&|_: &str| None, &[root], None).unwrap()
    }

    fn session_comp(s: &Session, id: &str) -> crate::libcomp::LibComp {
        let lib = s.project().library(SELF).unwrap();
        let l = &lib.components[&Id::parse(id, "libcomp").unwrap()];
        l.item.as_ref().unwrap().clone()
    }

    fn make() -> Make {
        Make {
            ask: crate::partmake::Ask::default(),
            allow_findings: false,
            dry_run: false,
        }
    }

    #[test]
    fn a_regulator_is_made_in_one_call() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let before = s.snapshot();
        let from = fields(json!({"from": "lcsc:C5446"}));
        let v = libcomp_create_made(
            &mut s,
            "ldo",
            None,
            &from,
            None,
            &cats,
            &make(),
            &kicad_fixture(),
        )
        .unwrap();
        assert_eq!(v["made"]["symbol"]["from"], "kicad", "{v}");
        assert_eq!(v["made"]["symbol"]["name"], "TPS7A20xxPDBV");
        assert_eq!(
            v["made"]["symbol"]["reference"],
            "lib/self/symbol/tps7a20xxpdbv"
        );
        assert_eq!(
            v["made"]["footprint"]["name"],
            "Package_TO_SOT_SMD:SOT-23-5"
        );
        assert_eq!(v["made"]["footprint"]["from"], "kicad");
        assert_eq!(v["made"]["model"]["state"], "stored");
        assert_eq!(v["dry_run"], false);
        let reasons: Vec<&str> = v["needs_review"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["reason"].as_str().unwrap())
            .collect();
        assert_eq!(reasons, ["pins_from_family", "land_pattern_unchecked"]);
        let c = &session_comp(&s, "ldo");
        assert_eq!(c.mpn, "TPS7A2033PDBVR");
        assert_eq!(c.prefix, "U");
        assert_eq!(
            c.footprints[0].footprint.id.as_str(),
            "package_to_sot_smd_sot-23-5"
        );
        // Four new files: the symbol, the footprint, its model and the
        // component (`.gitattributes` may gain its models line too).
        let added: Vec<String> = s
            .snapshot()
            .keys()
            .filter(|k| !before.contains_key(*k) && !k.ends_with(".gitattributes"))
            .cloned()
            .collect();
        assert_eq!(added.len(), 4, "{added:?}");
        // A dry run of another writes nothing.
        let dry = Make {
            dry_run: true,
            ..make()
        };
        let snap = s.snapshot();
        let v = libcomp_create_made(
            &mut s,
            "ldo2",
            None,
            &from,
            None,
            &cats,
            &dry,
            &kicad_fixture(),
        )
        .unwrap();
        assert_eq!(v["dry_run"], true);
        // The footprint and model are the library's already.
        assert_eq!(v["made"]["footprint"]["from"], "kicad");
        assert_eq!(s.snapshot(), snap);
    }

    #[test]
    fn a_capacitor_takes_the_librarys_symbol_and_kicads_footprint() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let from = fields(json!({"from": "lcsc:C1525", "parameters": {"capacitance": "100 nF"}}));
        let v = libcomp_create_made(
            &mut s,
            "100n",
            None,
            &from,
            None,
            &cats,
            &make(),
            &kicad_fixture(),
        )
        .unwrap();
        assert_eq!(v["made"]["symbol"]["from"], "library", "{v}");
        assert_eq!(
            v["made"]["footprint"]["name"],
            "Capacitor_SMD:C_0402_1005Metric"
        );
    }

    #[test]
    fn a_part_with_no_pin_source_is_refused_with_what_to_do() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let mut f = fields(json!({"from": "lcsc:C5446"}));
        f.mpn = Some("NOPE9000".into());
        let e = libcomp_create_made(
            &mut s,
            "x",
            None,
            &f,
            None,
            &cats,
            &make(),
            &kicad_fixture(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["needs_review"][0]["reason"], "no_pin_source");
        // With a pin table it is made.
        let mut m = make();
        m.ask.pins = Some(
            crate::pintable::read(
                "number,name,type\n1,IN,pwr\n2,GND,pwr\n3,EN,in\n4,NC,nc\n5,OUT,power_out\n",
            )
            .unwrap(),
        );
        let v =
            libcomp_create_made(&mut s, "x", None, &f, None, &cats, &m, &kicad_fixture()).unwrap();
        assert_eq!(v["made"]["symbol"]["from"], "pin_table", "{v}");
        assert!(v.get("findings").is_none(), "{v}");
    }

    /// #1901: a side the pin table gives is kept, what the lint says of it
    /// answered; any other finding still refuses.
    #[test]
    fn a_side_the_pin_table_gives_is_a_warning() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let f = fields(json!({"from": "lcsc:C5446", "mpn": "ZZTOP1234"}));
        let mut made = |name: &str, table: &str| {
            let mut m = make();
            m.ask.pins = Some(crate::pintable::read(table).unwrap());
            libcomp_create_made(&mut s, name, None, &f, None, &cats, &m, &kicad_fixture())
        };
        let v = made(
            "x",
            "number,name,type,side\n1,IN,pwr,bottom\n2,GND,pwr,\n3,EN,in,\n4,NC,nc,\n5,OUT,power_out,\n",
        )
        .unwrap();
        let l = v["findings"].as_array().unwrap();
        assert_eq!(l.len(), 1, "{v}");
        assert_eq!(
            (l[0]["code"].as_str(), l[0]["pins"].clone()),
            (Some("sym_pin_side"), json!(["1"]))
        );
        // A finding no side explains: an active-low name written another way.
        let e = made(
            "y",
            "number,name,type,side\n1,IN,pwr,bottom\n2,GND,pwr,\n3,EN#,in,\n4,NC,nc,\n5,OUT,power_out,\n",
        )
        .unwrap_err();
        assert_eq!(e.details["param"], "allow_findings");
        let codes: Vec<&str> = e.details["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["code"].as_str().unwrap())
            .collect();
        assert!(
            !codes.is_empty() && !codes.contains(&"sym_pin_side"),
            "{codes:?}"
        );
    }

    /// #1901: `--symbol kicad:<lib>:<name>` draws KiCad's symbol, once.
    #[test]
    fn a_part_takes_kicads_symbol_by_name() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let f = fields(json!({"from": "lcsc:C5446", "mpn": "ZZTOP1234"}));
        let mut m = make();
        m.ask.symbol_name = Some("Ryu_Parts:LMV358".into());
        m.allow_findings = true;
        let v =
            libcomp_create_made(&mut s, "a", None, &f, None, &cats, &m, &kicad_fixture()).unwrap();
        assert_eq!(v["made"]["symbol"]["how"], "named", "{v}");
        assert_eq!(v["made"]["symbol"]["reference"], "lib/self/symbol/lmv358");
        // Again: the library's own, not a second one.
        let v =
            libcomp_create_made(&mut s, "b", None, &f, None, &cats, &m, &kicad_fixture()).unwrap();
        assert_eq!(v["made"]["symbol"]["from"], "library", "{v}");
        assert_eq!(v["made"]["symbol"]["reference"], "lib/self/symbol/lmv358");
        // One source of pins.
        m.ask.pins = Some(crate::pintable::read("number,name,type\n1,A,in\n").unwrap());
        let e = libcomp_create_made(&mut s, "c", None, &f, None, &cats, &m, &kicad_fixture())
            .unwrap_err();
        assert_eq!(e.details["param"], "pins");
        // Only `create --from` makes one.
        let e = libcomp_edit(
            &mut s,
            "a",
            &fields(json!({"symbol": "kicad:Ryu_Parts:LMV358"})),
            None,
            &cats,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, &e.details["param"]),
            (Code::InvalidParam, &json!("symbol"))
        );
    }

    #[test]
    fn a_component_is_made_from_a_record_with_its_identifiers_only() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let from = fields(json!({"from": "lcsc:C1525"}));
        let v = libcomp_create(&mut s, "100n", None, &from, None, &cats).unwrap();
        let c = &v["libcomp"];
        assert_eq!(
            (c["mpn"].as_str(), c["manufacturer"].as_str()),
            (Some("CL05B104KO5NNNC"), Some("Samsung Electro-Mechanics"))
        );
        assert_eq!(c["offers"], json!([{"supplier": "LCSC", "sku": "C1525"}]));
        assert_eq!(
            (c["category"].as_str(), c["prefix"].as_str()),
            (Some("capacitor"), Some("C"))
        );
        assert!(
            c.get("parameters").is_none(),
            "no source's parameters are written"
        );
        assert_eq!(
            v["from"]["parameters"]["capacitance"], "100 nF",
            "they are listed for the agent"
        );
        assert_eq!(v["from"]["attribution"], ryueda_parts::jlc::ATTRIBUTION);
        assert_eq!(v["from"]["key"], "lcsc:C1525");
        assert!(
            v["from"]["note"]
                .as_str()
                .unwrap()
                .contains("aren't copied"),
            "{v}"
        );
        assert_eq!(v["chose"]["symbol"]["reference"], "lib/self/symbol/r");
        assert_eq!(v["chose"]["symbol"]["uses"], 1);
        assert_eq!(
            v["chose"]["footprint"]["reference"],
            "lib/self/footprint/r_0402_1005metric"
        );
        assert_eq!(v["warnings"][0]["code"], "parameter_missing_from");
        // Given fields win, and typed parameters are written.
        let f2 = fields(json!({"from": "lcsc:C1525", "description": "Mine",
                               "parameters": {"capacitance": "100 nF"}}));
        let v = libcomp_create(&mut s, "100n b", None, &f2, None, &cats).unwrap();
        assert_eq!(v["libcomp"]["description"], "Mine");
        assert_eq!(v["libcomp"]["parameters"]["capacitance"], "100 nF");
        assert!(v["warnings"].as_array().unwrap().is_empty());
        let e = libcomp_create(
            &mut s,
            "x",
            None,
            &fields(json!({"from": "lcsc:C9"})),
            None,
            &cats,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::PartsNotFound);
        // Nothing of the regulator's category and package to take a symbol from.
        let e = libcomp_create(
            &mut s,
            "ldo",
            None,
            &fields(json!({"from": "lcsc:C5446"})),
            None,
            &cats,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, &e.details["param"]),
            (Code::InvalidParam, &json!("symbol"))
        );
        // Without --from a symbol is still needed.
        let e = libcomp_create(&mut s, "y", None, &CompFields::default(), None, &cats).unwrap_err();
        assert_eq!(e.details["param"], "symbol");
    }

    /// #1902: only the part number asked for makes a part.
    #[test]
    fn a_near_part_number_makes_nothing() {
        let c = tempfile::tempdir().unwrap();
        let root = c.path().join("jlc");
        let female = ("C49661", "2.54-1*2P母", 5, false);
        ryueda_parts::jlc::testing::catalogue_of(&root, &[female], 5_000);
        let cats = crate::parts::Catalogues::at(c.path(), 5_000, crate::parts::MAX_AGE);
        let (_d, mut s) = session_with_capacitor();
        let f = fields(json!({"from": "mpn:2.54-1*2P针", "symbol": "r", "prefix": "J"}));
        let e = libcomp_create(&mut s, "h", None, &f, None, &cats).unwrap_err();
        assert_eq!(e.code, Code::PartsNotFound);
        assert_eq!(
            e.details["near"],
            json!([{"key": "lcsc:C49661", "mpn": "2.54-1*2P母"}])
        );
        // With the exact one there too, it is taken, no longer one of two.
        let male = ("C49662", "2.54-1*2P针", 5, false);
        ryueda_parts::jlc::testing::catalogue_of(&root, &[female, male], 5_000);
        let cats = crate::parts::Catalogues::at(c.path(), 5_000, crate::parts::MAX_AGE);
        let v = libcomp_create(&mut s, "h", None, &f, None, &cats).unwrap();
        assert_eq!(v["from"]["key"], "lcsc:C49662", "{v}");
    }

    #[test]
    fn edit_from_reapplies_only_identifiers_that_differ() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let f = fields(json!({"symbol": "r", "prefix": "C", "mpn": "OLD",
                              "parameters": {"capacitance": "100 nF"}}));
        libcomp_create(&mut s, "cap", Some("cap"), &f, None, &cats).unwrap();
        let from = fields(json!({"from": "lcsc:C1525"}));
        let v = libcomp_edit(&mut s, "cap", &from, None, &cats).unwrap();
        assert_eq!(v["libcomp"]["mpn"], "CL05B104KO5NNNC");
        assert_eq!(
            v["libcomp"]["parameters"]["capacitance"], "100 nF",
            "parameters stay the agent's"
        );
        assert_eq!(
            v["changed"],
            json!(["datasheet", "description", "manufacturer", "mpn", "offers"])
        );
        assert_eq!(v["from"]["attribution"], ryueda_parts::jlc::ATTRIBUTION);
        let revision = s.project().library(SELF).unwrap().revision.clone();
        let again = libcomp_edit(&mut s, "cap", &from, None, &cats).unwrap();
        assert_eq!(again["changed"], json!([]));
        assert_eq!(
            s.project().library(SELF).unwrap().revision,
            revision,
            "nothing written"
        );
        // A field given wins over the record's.
        let mine = fields(json!({"from": "lcsc:C1525", "description": "Mine"}));
        let v = libcomp_edit(&mut s, "cap", &mine, None, &cats).unwrap();
        assert_eq!(
            (v["libcomp"]["description"].as_str(), &v["changed"]),
            (Some("Mine"), &json!([]))
        );
    }

    #[test]
    fn edit_from_keeps_other_suppliers_offers() {
        let (_c, cats) = synced_catalogue();
        let (_d, mut s) = session_with_capacitor();
        let f = fields(json!({"symbol": "r", "prefix": "C",
                              "offers": [{"supplier": "DigiKey", "sku": "1276-1000-1-ND"},
                                         {"supplier": "LCSC", "sku": "C1"}]}));
        libcomp_create(&mut s, "cap", Some("cap"), &f, None, &cats).unwrap();
        let v = libcomp_edit(
            &mut s,
            "cap",
            &fields(json!({"from": "lcsc:C1525"})),
            None,
            &cats,
        )
        .unwrap();
        let offers = &v["libcomp"]["offers"];
        assert_eq!(offers[0]["supplier"], "DigiKey", "{offers}");
        assert_eq!(offers[0]["sku"], "1276-1000-1-ND");
        let lcsc: Vec<_> = offers
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["supplier"].as_str().unwrap().eq_ignore_ascii_case("lcsc"))
            .collect();
        assert_eq!(lcsc.len(), 1, "{offers}");
        assert_eq!(lcsc[0]["sku"], "C1525");
        assert!(
            !v["changed"]
                .as_array()
                .unwrap()
                .contains(&json!("category")),
            "the prefix already makes it a capacitor"
        );
    }

    #[test]
    fn merged_offers_replace_only_the_records_suppliers() {
        use ryueda_parts::record::Offer;
        let o = |s: &str, k: &str| Offer {
            supplier: s.into(),
            sku: k.into(),
        };
        let have = vec![
            o("Mouser", "m"),
            o("lcsc", "C1"),
            o("LCSC ", "C2"),
            o("DigiKey", "d"),
        ];
        assert_eq!(
            merged_offers(&have, &[o("LCSC", "C9")]),
            vec![o("Mouser", "m"), o("LCSC", "C9"), o("DigiKey", "d")]
        );
        assert_eq!(
            merged_offers(&[o("Mouser", "m")], &[o("LCSC", "C9")]),
            vec![o("Mouser", "m"), o("LCSC", "C9")]
        );
    }

    #[test]
    fn a_distributors_part_comes_from_its_kept_record() {
        let (cfg, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let live = crate::distributors::tests::fake(
            cfg.path(),
            cache.path(),
            std::sync::Arc::new(crate::distributors::NoNetwork),
            1_000,
        );
        let cats = crate::parts::Catalogues::at(cache.path(), 1_000, crate::parts::MAX_AGE)
            .with_live(live.clone());
        let (_p, p) = crate::netlist::tests::project(&[]);
        let e = record_from(&p, "digikey:1276-1001-1-ND", &cats).unwrap_err();
        assert_eq!(
            (e.code, e.details["command"].as_str()),
            (
                Code::PartsNotFound,
                Some("ryueda parts show digikey:1276-1001-1-ND")
            )
        );
        let r = ryueda_parts::digikey::record::record(
            &ryueda_parts::digikey::testing::product(ryueda_parts::digikey::testing::CAP),
            None,
            900,
        )
        .unwrap();
        live.keep(
            ryueda_parts::distributor::distributor("digikey").unwrap(),
            &[r],
        );
        let r = record_from(&p, "digikey:1276-1001-1-ND", &cats).unwrap();
        assert_eq!(
            (r.mpn.as_str(), r.offers[0].supplier.as_str()),
            ("CL05B104KO5NNNC", "DigiKey")
        );
    }
}

/// What `libcomp.sim.set` asks for: exactly one of `builtin`, `model`
/// (`FILE:NAME`) or `exclude` (ryueda 12.A).
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct SimFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude: bool,
    /// Symbol pins in the model's node order; the symbol's pins in
    /// natural order when left out and their count fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

impl SimFields {
    /// The binding asked for, its pins as given (or none yet).
    pub fn binding(&self) -> Result<crate::libcomp::Sim> {
        use crate::libcomp::{Builtin, ModelRef, Sim};
        let asked = usize::from(self.builtin.is_some())
            + usize::from(self.model.is_some())
            + usize::from(self.exclude);
        if asked != 1 {
            return Err(Error::new(
                Code::Usage,
                "give exactly one of --builtin, --model or --exclude",
            ));
        }
        let builtin = match &self.builtin {
            None => None,
            Some(b) => Some(Builtin::parse(b).ok_or_else(|| {
                Error::new(Code::InvalidParam, format!("{b:?} isn't a built-in model"))
                    .with("param", "builtin")
                    .with("value", b)
                    .with("known", Builtin::ALL.map(Builtin::as_str))
            })?),
        };
        let model = match &self.model {
            None => None,
            Some(m) => {
                let (file, name) = m
                    .split_once(':')
                    .filter(|(f, n)| !f.is_empty() && !n.is_empty())
                    .ok_or_else(|| {
                        Error::new(Code::InvalidParam, format!("{m:?} isn't FILE:NAME"))
                            .with("param", "model")
                    })?;
                Some(ModelRef {
                    file: file.to_owned(),
                    name: name.to_owned(),
                })
            }
        };
        Ok(Sim {
            builtin,
            model,
            exclude: self.exclude,
            pins: self.pins.clone().unwrap_or_default(),
            params: self.params.clone(),
        })
    }
}

/// Pin numbers in natural order: numbers by value, then the rest by text.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// A component's binding as `libcomp.sim.show` answers it.
fn sim_json(lib: &Library, c: &crate::libcomp::LibComp) -> Value {
    let Some(sim) = &c.sim else {
        return json!({"sim": null});
    };
    let mut v = json!({"sim": sim});
    match crate::sim::check::nodes(sim, lib) {
        Ok(Some(n)) => {
            let map: Vec<Value> = n
                .names
                .iter()
                .enumerate()
                .map(|(i, node)| json!({"node": node, "pin": sim.pins.get(i)}))
                .collect();
            v["nodes"] = json!(map);
        }
        Ok(None) => {}
        Err(f) => v["unresolved"] = f.to_json(),
    }
    if let Some(m) = &sim.model {
        v["files"] = json!(crate::sim::resolve::reached(lib, &m.file));
        if let Ok(found) = crate::sim::resolve::find(lib, &m.file, &m.name) {
            v["defined_in"] = json!(found.file);
            v["definition"] = json!(match found.def {
                crate::sim::resolve::Def::Subckt(_) => "subckt",
                crate::sim::resolve::Def::Model(_) => "model",
            });
        }
    }
    v
}

/// `libcomp.sim.set`: writes the binding, refused if it adds an error.
pub fn libcomp_sim_set(
    session: &mut Session,
    target: &str,
    fields: &SimFields,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    let loaded = lib.components.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut c = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    let mut sim = fields.binding()?;
    if fields.pins.is_none() && !sim.exclude {
        let mut pins: Vec<String> = p
            .symbol(SELF, &c.symbol)
            .map(|s| s.pins.keys().cloned().collect())
            .unwrap_or_default();
        pins.sort_by(|a, b| natural(a, b));
        // The model's own fault first: a missing file isn't a pin map
        // (#1484). A card the engine doesn't take has no node order to
        // fill pins in, so it asks for them.
        let fits = match crate::sim::check::nodes(&sim, lib) {
            Ok(Some(n)) => n.counts.contains(&pins.len()),
            Ok(None) => false,
            Err(f) if f.error.code == Code::SimModelUnsupported => {
                let mut e = f.error;
                e.message.push_str(": give --pins to bind it anyway");
                return Err(e);
            }
            Err(f) => return Err(f.error),
        };
        if !fits {
            return Err(Error::new(
                Code::SimPinMap,
                "the symbol's pins don't fit the model's nodes in order: give --pins",
            )
            .with("pins", &pins));
        }
        sim.pins = pins;
    }
    c.sim = Some(sim);
    let errors = added_errors(&loaded.faults, &comp_faults(p, &c));
    if !errors.is_empty() {
        return Err(refused(&format!("libcomp {id}"), &errors));
    }
    let path = lib.path(ObjKind::Libcomp, &id);
    save(
        session,
        &path,
        &c,
        crate::libcomp::KIND,
        crate::libcomp::format_of(&c),
    )?;
    libcomp_sim_show(session.project(), &at)
}

/// `libcomp.sim.clear`: removes the binding (a no-op answer when none).
pub fn libcomp_sim_clear(
    session: &mut Session,
    target: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    let loaded = lib.components.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut c = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    if c.sim.take().is_some() {
        let path = lib.path(ObjKind::Libcomp, &id);
        save(
            session,
            &path,
            &c,
            crate::libcomp::KIND,
            crate::libcomp::format_of(&c),
        )?;
    }
    libcomp_sim_show(session.project(), &at)
}

/// One SPICE file as `sim model check` reads it.
fn spice_json(lib: &Library, name: &str, f: &crate::library::SpiceFile) -> Value {
    let d = &f.deck;
    let subckts: Vec<Value> = d
        .subckts
        .iter()
        .map(|s| {
            let mut v = json!({"name": s.name, "ports": s.ports, "line": s.line});
            if let Some(sec) = &s.section {
                v["section"] = json!(sec);
            }
            v
        })
        .collect();
    let models: Vec<Value> = d
        .models
        .iter()
        .map(|m| {
            let mut v = json!({
                "name": m.name, "kind": m.kind, "line": m.line,
                "supported": crate::sim::check::card_nodes(&m.kind).is_some(),
            });
            if let Some(sec) = &m.section {
                v["section"] = json!(sec);
            }
            v
        })
        .collect();
    let includes: Vec<Value> = d
        .includes
        .iter()
        .map(|i| {
            let plain = !i.path.contains(['/', '\\', ':']);
            let mut v = json!({
                "path": i.path, "line": i.line,
                "found": plain && lib.spice.contains_key(&i.path), "plain": plain,
            });
            if let Some(sec) = &i.section {
                v["section"] = json!(sec);
            }
            v
        })
        .collect();
    let problems: Vec<Value> = d
        .problems
        .iter()
        .map(|p| json!({"line": p.line, "message": p.message}))
        .collect();
    let dir = crate::source::join(&lib.base, crate::library::DIR);
    let mut v = json!({
        "file": name,
        "path": crate::source::join(&crate::source::join(&dir, crate::library::SPICE), name),
        "blake3": f.blake3,
        "bytes": f.len,
        "subckts": subckts,
        "models": models,
        "includes": includes,
        "problems": problems,
    });
    if let Some(line) = d.encrypted {
        v["encrypted_at"] = json!(line);
    }
    v
}

/// `sim.model.check`: what each SPICE file of a library defines,
/// includes and lacks (one file with `file`: a name, or
/// `lib/<alias>/spice/<name>`).
pub fn sim_model_check(p: &Project, file: Option<&str>, library: Option<&str>) -> Result<Value> {
    let (alias, one) = match file {
        Some(f) => match f.strip_prefix("lib/").and_then(|r| r.split_once("/spice/")) {
            Some((a, n)) => (a.to_owned(), Some(n.to_owned())),
            None => (library.unwrap_or(SELF).to_owned(), Some(f.to_owned())),
        },
        None => (library.unwrap_or(SELF).to_owned(), None),
    };
    let lib = p.library(&alias)?;
    let files: Vec<Value> = match &one {
        Some(n) => {
            let f = lib.spice.get(n).ok_or_else(|| {
                Error::new(
                    Code::NotFound,
                    format!("{n} isn't in {alias}'s library/spice/"),
                )
                .with("path", format!("library/spice/{n}"))
            })?;
            vec![spice_json(lib, n, f)]
        }
        None => lib
            .spice
            .iter()
            .map(|(n, f)| spice_json(lib, n, f))
            .collect(),
    };
    Ok(json!({"library": lib.alias, "revision": lib.revision, "files": files}))
}

/// `libcomp.sim.show`: the binding, its nodes and pins, the files it
/// reaches and its faults.
pub fn libcomp_sim_show(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = p.library(&alias)?;
    let mut v = comp_json(lib, &id)?;
    let c = lib.components[&id].item.as_ref().map_err(Clone::clone)?;
    if let Some(s) = sim_json(lib, c).as_object() {
        for (k, x) in s {
            v[k] = x.clone();
        }
    }
    if let Some(o) = v.as_object_mut() {
        o.remove("libcomp");
    }
    Ok(v)
}

/// The binding `libcomp.si.set` asks for: a Touchstone file's name and
/// its ports in order, each `PIN:a` or `PIN:b`.
pub fn si_binding(file: &str, ports: &[String]) -> Result<crate::libcomp::Si> {
    use crate::libcomp::{Si, SiPort, Side};
    let ports = ports
        .iter()
        .map(|p| {
            let (pin, side) = p
                .rsplit_once(':')
                .filter(|(pin, _)| !pin.is_empty())
                .ok_or_else(|| {
                    Error::new(Code::InvalidParam, format!("{p:?} isn't PIN:a or PIN:b"))
                        .with("param", "port")
                })?;
            let side = match side {
                "a" => Side::A,
                "b" => Side::B,
                _ => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("{p:?}: a port faces side a or b"),
                    )
                    .with("param", "port"));
                }
            };
            Ok(SiPort {
                pin: pin.to_owned(),
                side,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Si {
        file: file.to_owned(),
        ports,
    })
}

/// `libcomp.si.set` (ryueda 12.D): binds a component to a Touchstone file
/// of its library, each port at a pin and a side; refused when the
/// binding finds an error (`si_port_map`, a file that doesn't read).
pub fn libcomp_si_set(
    session: &mut Session,
    target: &str,
    file: &str,
    ports: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    let loaded = lib.components.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut c = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    c.si = Some(si_binding(file, ports)?);
    let errors = added_errors(&loaded.faults, &comp_faults(p, &c));
    if !errors.is_empty() {
        return Err(refused(&format!("libcomp {id}"), &errors));
    }
    let path = lib.path(ObjKind::Libcomp, &id);
    save(
        session,
        &path,
        &c,
        crate::libcomp::KIND,
        crate::libcomp::format_of(&c),
    )?;
    libcomp_si_show(session.project(), &at)
}

/// `libcomp.si.clear`: removes the binding (a no-op answer when none).
pub fn libcomp_si_clear(
    session: &mut Session,
    target: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = writable(p, &alias)?;
    check_revision("library self", &lib.revision, expected)?;
    let at = ref_text(SELF, ObjKind::Libcomp, &id);
    let loaded = lib.components.get(&id).ok_or_else(|| {
        Error::new(Code::NotFound, format!("{at} isn't in the library")).with("reference", &at)
    })?;
    let mut c = loaded.item.clone().map_err(|e| e.with("reference", &at))?;
    if c.si.take().is_some() {
        let path = lib.path(ObjKind::Libcomp, &id);
        save(
            session,
            &path,
            &c,
            crate::libcomp::KIND,
            crate::libcomp::format_of(&c),
        )?;
    }
    libcomp_si_show(session.project(), &at)
}

/// A component's `si` binding (or `null`) and what it finds.
pub fn libcomp_si_show(p: &Project, target: &str) -> Result<Value> {
    let (alias, id) = self::target(target, ObjKind::Libcomp)?;
    let lib = p.library(&alias)?;
    let mut v = comp_json(lib, &id)?;
    let c = lib.components[&id].item.as_ref().map_err(Clone::clone)?;
    let faults = crate::si::binding::check(c, p.symbol(&alias, &c.symbol).ok(), lib);
    v["si"] = json!(c.si);
    v["si_faults"] = json!(
        faults
            .iter()
            .map(|f| json!({"severity": f.severity, "error": f.error}))
            .collect::<Vec<_>>()
    );
    if let Some(o) = v.as_object_mut() {
        o.remove("libcomp");
    }
    Ok(v)
}

#[cfg(test)]
mod sim_tests {
    use super::*;

    #[test]
    fn pins_sort_naturally_and_fields_build_a_binding() {
        let mut pins = vec!["10".to_owned(), "2".into(), "A".into(), "1".into()];
        pins.sort_by(|a, b| natural(a, b));
        assert_eq!(pins, ["1", "2", "10", "A"]);
        let f = SimFields {
            model: Some("opamp.lib:OP".into()),
            ..SimFields::default()
        };
        let s = f.binding().unwrap();
        assert_eq!(s.model.unwrap().name, "OP");
        assert_eq!(
            SimFields::default().binding().unwrap_err().code,
            Code::Usage
        );
        let two = SimFields {
            builtin: Some("r".into()),
            exclude: true,
            ..SimFields::default()
        };
        assert_eq!(two.binding().unwrap_err().code, Code::Usage);
        let bad = SimFields {
            builtin: Some("q".into()),
            ..SimFields::default()
        };
        assert_eq!(bad.binding().unwrap_err().code, Code::InvalidParam);
        let nameless = SimFields {
            model: Some("opamp.lib".into()),
            ..SimFields::default()
        };
        assert_eq!(nameless.binding().unwrap_err().code, Code::InvalidParam);
    }
}
