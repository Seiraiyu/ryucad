//! The `board.*` commands' handlers.

use super::file::*;
use super::load::BoardFiles;
use super::occ;
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::units::Unit;
use crate::write::{Writes, commit, new_id};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// The board a command names, or the project's only board when it names
/// none (ryueda 15.D, #1551), as `import::request::the_import` picks an
/// import: a name is looked up as [`find`] looks it up; with none, no
/// board is `not_found` saying how to make one, and several are
/// `invalid_param` naming each.
pub fn one_board(p: &Project, given: Option<&str>) -> Result<Id> {
    if let Some(text) = given {
        return Ok(find(p, text)?.id.clone());
    }
    let all: Vec<&BoardFiles> = p.boards.values().collect();
    match all.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => Err(Error::new(
            Code::NotFound,
            "the project has no board; `ryueda board create` makes one",
        )
        .with("param", "board")),
        many => {
            let named: Vec<String> = many
                .iter()
                .map(|b| match b.board.item.as_ref() {
                    Ok(x) => format!("{} ({})", b.id, x.name),
                    Err(_) => b.id.to_string(),
                })
                .collect();
            Err(Error::new(
                Code::InvalidParam,
                format!(
                    "the project has {} boards: name one ({})",
                    many.len(),
                    named.join(", ")
                ),
            )
            .with("param", "board")
            .with(
                "boards",
                many.iter().map(|b| b.id.to_string()).collect::<Vec<_>>(),
            ))
        }
    }
}

/// A board request with its board filled in (ryueda 15.D): the board it
/// names, else the project's only board ([`one_board`]). Where a board
/// is followed by a list or an optional single (`board track delete
/// [BOARD] <TRACKS>...`), the command line can't tell a missing board
/// from the list's first item, so the ID rule decides (question 2374):
/// a first value that names no board is the list's first item; one that
/// names a board and an item of the list's kind is `ambiguous_ref`.
pub fn fill(req: &mut crate::proto::Request, p: &Project) -> Result<()> {
    use crate::proto::{BoardArg, Request};
    fn items<'a>(
        p: &'a Project,
        of: impl Fn(&'a BoardFiles) -> Vec<&'a Id> + 'a,
    ) -> impl Fn(&str) -> bool + 'a {
        move |t: &str| {
            p.boards
                .values()
                .any(|b| of(b).iter().any(|k| k.as_str() == t))
        }
    }
    /// The board's text when it names no board but should be the list's.
    fn shift(
        p: &Project,
        board: &mut BoardArg,
        is_item: &dyn Fn(&str) -> bool,
    ) -> Result<Option<String>> {
        let Some(text) = board.0.clone() else {
            return Ok(None);
        };
        if find(p, &text).is_err() {
            board.0 = None;
            return Ok(Some(text));
        }
        if is_item(&text) {
            return Err(crate::refs::ambiguous_board(&text));
        }
        Ok(None)
    }
    fn list(
        p: &Project,
        board: &mut BoardArg,
        v: &mut Vec<String>,
        is_item: &dyn Fn(&str) -> bool,
    ) -> Result<()> {
        if let Some(t) = shift(p, board, is_item)? {
            v.insert(0, t);
        } else if board.is_none()
            && let Some(first) = v.first()
            && find(p, first).is_ok()
        {
            // The other way round (`rules set main --class c k=v`: a flag
            // between them, clap reads both as the list's): a first item
            // naming a board, and no board given, is the board.
            if is_item(first) {
                return Err(crate::refs::ambiguous_board(first));
            }
            board.0 = Some(v.remove(0));
        }
        Ok(())
    }
    fn single(
        p: &Project,
        board: &mut BoardArg,
        v: &mut Option<String>,
        is_item: &dyn Fn(&str) -> bool,
    ) -> Result<()> {
        if v.is_none()
            && let Some(t) = shift(p, board, is_item)?
        {
            *v = Some(t);
        }
        Ok(())
    }
    let none = |_: &str| false;
    let named = |t: &str| crate::refs::reads(p, t);
    match req {
        Request::BoardTrackDelete { board, tracks, .. } => {
            list(p, board, tracks, &items(p, |b| b.tracks.keys().collect()))?
        }
        Request::BoardViaDelete { board, vias, .. } => {
            list(p, board, vias, &items(p, |b| b.vias.keys().collect()))?
        }
        Request::BoardHoleDelete { board, holes, .. } => {
            list(p, board, holes, &items(p, |b| b.holes.keys().collect()))?
        }
        Request::BoardKeepoutDelete {
            board, keepouts, ..
        } => list(
            p,
            board,
            keepouts,
            &items(p, |b| b.keepouts.keys().collect()),
        )?,
        Request::BoardRoomDelete { board, rooms, .. } => {
            list(p, board, rooms, &items(p, |b| b.rooms.keys().collect()))?
        }
        Request::BoardPourDelete { board, pours, .. } => {
            list(p, board, pours, &items(p, |b| b.pours.keys().collect()))?
        }
        Request::BoardDrawingDelete {
            board, drawings, ..
        } => list(
            p,
            board,
            drawings,
            &items(p, |b| b.drawings.keys().collect()),
        )?,
        Request::BoardDocumentDelete {
            board, documents, ..
        } => list(
            p,
            board,
            documents,
            &items(p, |b| b.documents.keys().collect()),
        )?,
        Request::BoardSiChannelDelete {
            board, channels, ..
        } => list(
            p,
            board,
            channels,
            &items(p, |b| b.channels.keys().collect()),
        )?,
        Request::BoardRulesSet { board, set: v, .. }
        | Request::BoardRulesUnset { board, keys: v, .. }
        | Request::BoardRulesSeverity { board, set: v, .. } => list(p, board, v, &none)?,
        Request::BoardRulesRemove { board, ids, .. } => {
            let scoped = |t: &str| {
                p.boards.values().any(|b| {
                    b.rules
                        .as_ref()
                        .and_then(|r| r.item.as_ref().ok())
                        .is_some_and(|r| r.scoped.keys().any(|k| k.as_str() == t))
                })
            };
            list(p, board, ids, &scoped)?
        }
        Request::BoardRulesExplain { board, refs: v, .. }
        | Request::BoardDescribe { board, refs: v, .. }
        | Request::BoardUnroute { board, what: v, .. }
        | Request::BoardFanout {
            board, parts: v, ..
        } => list(p, board, v, &named)?,
        Request::BoardPlace { board, r#ref, .. } => single(p, board, r#ref, &named)?,
        Request::BoardDocumentLint {
            board, document, ..
        } => single(
            p,
            board,
            document,
            &items(p, |b| b.documents.keys().collect()),
        )?,
        _ => {}
    }
    // The project's or the organisation's preferences are every board's.
    if matches!(req, Request::BoardLintConfigure { layer, .. } if !layer.is_board()) {
        return Ok(());
    }
    if let Some(b) = req.board_arg_mut()
        && b.is_none()
    {
        *b = one_board(p, None)?.to_string().into();
    }
    Ok(())
}

/// The board `text` names: its ID, else its unique name.
pub fn find<'a>(p: &'a Project, text: &str) -> Result<&'a BoardFiles> {
    if let Ok(id) = Id::parse(text, "board")
        && let Some(b) = p.boards.get(&id)
    {
        return Ok(b);
    }
    let named: Vec<&BoardFiles> = p
        .boards
        .values()
        .filter(|b| b.board.item.as_ref().is_ok_and(|x| x.name == text))
        .collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] => Err(Error::new(
            Code::BoardNotFound,
            format!("there is no board {text}; `ryueda board list` lists them"),
        )
        .with("board", text)),
        _ => Err(Error::new(
            Code::InvalidParam,
            format!("several boards are named {text}; name one by ID"),
        )
        .with(
            "boards",
            named.iter().map(|b| b.id.to_string()).collect::<Vec<_>>(),
        )),
    }
}

/// The board's file, or why it doesn't read.
pub fn board_of(b: &BoardFiles) -> Result<&Board> {
    b.board.item.as_ref().map_err(Clone::clone)
}

/// A contour from JSON whose coordinates are lengths (a JSON integer is
/// nanometres, a string a quantity, a bare number in the project's unit).
pub fn contour_from(v: &Value, unit: Unit) -> Result<Contour> {
    let bad = |why: &str| {
        Error::new(
            Code::InvalidParam,
            format!(
                "an outline {why}; give {{start: [x, y], edges: [{{type: line, to: [x, y]}} | {{type: arc, mid: [x, y], to: [x, y]}}]}}"
            ),
        )
    };
    let start = coord::point(v.get("start").ok_or_else(|| bad("needs a start"))?, unit)?;
    let mut edges = Vec::new();
    for e in v
        .get("edges")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("needs edges"))?
    {
        let to = coord::point(e.get("to").ok_or_else(|| bad("edge needs a to"))?, unit)?;
        edges.push(match e.get("type").and_then(Value::as_str) {
            Some("line") => Op::Line { to },
            Some("arc") => Op::Arc {
                mid: coord::point(e.get("mid").ok_or_else(|| bad("arc needs a mid"))?, unit)?,
                to,
            },
            _ => return Err(bad("edge's type is line or arc")),
        });
    }
    Ok(Contour { start, edges })
}

fn named_elsewhere(p: &Project, name: &str, except: Option<&Id>) -> bool {
    p.boards
        .values()
        .any(|b| Some(&b.id) != except && b.board.item.as_ref().is_ok_and(|x| x.name == name))
}

/// The board's answer: its reference, file, revision and faults.
pub fn answer(p: &Project, id: &Id) -> Value {
    let b = &p.boards[id];
    let mut v = json!({
        "reference": format!("board/{id}"),
        "path": board_path(id),
        "revision": b.revision,
        "faults": fault::list(&b.faults()),
    });
    match &b.board.item {
        Ok(board) => v["board"] = super::file::value(board, BOARD_KIND),
        Err(e) => v["error"] = json!(e),
    }
    v
}

#[allow(clippy::too_many_arguments)]
pub fn create(
    session: &mut Session,
    name: &str,
    design: &str,
    rect: Option<&[String; 2]>,
    outline: Option<&Value>,
    envelope: Option<&str>,
    layers: Option<u32>,
    preset: Option<&str>,
    id: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let envelope = envelope.map(super::envelope::read).transpose()?;
    let p = session.project();
    check_revision("the project", &p.revision, expected)?;
    let preset_name = preset.unwrap_or(&super::preset::DEFAULT.name).to_owned();
    let chosen = super::preset::resolve(p, &preset_name).ok_or_else(|| {
        Error::new(
            Code::BoardPresetNotFound,
            format!(
                "there is no preset {preset_name}; presets are {}",
                super::preset::names_in(p)
            ),
        )
        .with("preset", &preset_name)
    })?;
    let unit = p.manifest.default_unit;
    let design = crate::netlist::one_design(p, Some(design))?;
    if named_elsewhere(p, name, None) {
        return Err(Error::new(
            Code::BoardExists,
            format!("a board is already named {name}"),
        )
        .with("name", name));
    }
    if let Some(asked) = id
        && let Ok(i) = Id::parse(asked, "board")
        && p.boards.contains_key(&i)
    {
        return Err(Error::new(
            Code::BoardExists,
            format!("there is already a board {asked}"),
        )
        .with("board", asked));
    }
    let outline = match (rect, outline, &envelope) {
        (Some([w, h]), None, None) => {
            Contour::rect(coord::nm(&json!(w), unit)?, coord::nm(&json!(h), unit)?)
        }
        (None, Some(o), None) => contour_from(o, unit)?,
        // A stand-in: the envelope's plan below writes its outline.
        (None, None, Some(_)) => Contour::rect(1, 1),
        _ => {
            return Err(Error::new(
                Code::InvalidParam,
                "give the outline as --rect W,H, --outline OPS or --envelope FILE, one of them",
            ));
        }
    };
    let stackup = match layers {
        None | Some(2) => None,
        Some(n) => Some(super::stackup::even(&chosen, n as usize)?),
    };
    let id = new_id(id, "board", |s| {
        Id::parse(s, "board").is_ok_and(|i| p.boards.contains_key(&i))
    })?;
    let board = Board {
        outlined_texts: false,
        mcad: None,
        name: name.to_owned(),
        design,
        preset: preset_name,
        outline,
        cutouts: Vec::new(),
        stackup,
    };
    let thick = envelope.as_ref().and_then(|(d, _, _)| d.thickness_nm);
    let w = match &envelope {
        // One change: the board as the envelope shapes it, its holes and
        // keepouts (ryueda 9.C).
        Some((d, file, b3)) => super::envelope::plan(p, &id, &board, d, file, b3)?.writes,
        None => {
            let mut w = Writes::default();
            w.put(board_path(&id), &board, BOARD_KIND);
            w
        }
    };
    commit(session, &format!("board {name}"), w)?;
    let mut v = answer(session.project(), &id);
    v["drc"] = super::drc::delta(session, &id, Some(super::drc::Found::default()));
    if let Some(t) = thick
        && let Ok(file) = board_of(&session.project().boards[&id])
        && let Some(w) =
            super::envelope::thickness_warning(&session.project().presets, &id, file, t)
    {
        v["warnings"] = json!([w.to_json()]);
    }
    Ok(v)
}

#[allow(clippy::too_many_arguments)]
pub fn edit(
    session: &mut Session,
    board: &str,
    name: Option<&str>,
    outline: Option<&Value>,
    cutouts: Option<&Value>,
    layers: Option<u32>,
    stackup: Option<&Value>,
    preset: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    let mut file = board_of(b)?.clone();
    if let Some(n) = name {
        if named_elsewhere(p, n, Some(&id)) {
            return Err(
                Error::new(Code::BoardExists, format!("a board is already named {n}"))
                    .with("name", n),
            );
        }
        file.name = n.to_owned();
    }
    // A preset's name: the board's rules resolve from it (#1487).
    if let Some(name) = preset {
        if super::preset::resolve(p, name).is_none() {
            return Err(Error::new(
                Code::BoardPresetNotFound,
                format!(
                    "there is no preset {name}; presets are {}",
                    super::preset::names_in(p)
                ),
            )
            .with("preset", name));
        }
        file.preset = name.to_owned();
    }
    // An envelope's outline and cutouts are MCAD's until detached.
    if file.mcad.is_some() {
        if outline.is_some() {
            return Err(super::envelope::owned(&id, &file, "outline"));
        }
        if cutouts.is_some() {
            return Err(super::envelope::owned(&id, &file, "cutouts"));
        }
    }
    if let Some(o) = outline {
        file.outline = contour_from(o, unit)?;
    }
    if let Some(c) = cutouts {
        let list = c
            .as_array()
            .ok_or_else(|| Error::new(Code::InvalidParam, "cutouts are a list of contours"))?;
        file.cutouts = list
            .iter()
            .map(|v| contour_from(v, unit))
            .collect::<Result<_>>()?;
    }
    if layers.is_some() && stackup.is_some() {
        return Err(
            Error::new(Code::InvalidParam, "give --layers or --stackup, not both")
                .with("param", "stackup"),
        );
    }
    let chosen = super::preset::resolve(p, &file.preset)
        .map_or_else(|| super::preset::DEFAULT.clone(), |a| (*a).clone());
    if let Some(n) = layers {
        file.stackup = (n != 2)
            .then(|| super::stackup::even(&chosen, n as usize))
            .transpose()?;
    }
    if let Some(v) = stackup {
        let now = super::stackup::of(&p.presets, &file);
        file.stackup = Some(match v.as_str().and_then(|t| t.strip_prefix("template:")) {
            Some(t) => template(&chosen, t, &now)?,
            None => stackup_from(v, unit)?,
        });
    }
    // ryueda 20.A: a stackup that leaves the envelope's plate says so.
    let warning = (layers.is_some() || stackup.is_some())
        .then(|| file.mcad.as_ref().and_then(|m| m.thickness_nm))
        .flatten()
        .and_then(|t| super::envelope::thickness_warning(&p.presets, &id, &file, t));
    // A copper count its preset isn't made for (#1487).
    let mut warnings = Vec::new();
    let has = super::stackup::copper_count(&p.presets, &file);
    let made = chosen.stackup().copper();
    if has != made {
        let presets: Vec<String> = super::preset::ALL
            .iter()
            .filter(|x| x.stackup().copper() == has)
            .map(|x| x.name.to_string())
            .collect();
        warnings.push(json!(
            Error::new(
                Code::PresetLayersMismatch,
                format!(
                    "board {id} has {has} copper layers, but its preset {} is made for {made}; `ryueda board edit {id} --preset NAME` takes one of: {}",
                    chosen.name,
                    presets.join(", ")
                ),
            )
            .with("preset", chosen.name.as_ref())
            .with("preset_layers", made)
            .with("layers", has)
            .with("presets", &presets)
        ));
    }
    let mut w = Writes::default();
    w.put(board_path(&id), &file, BOARD_KIND);
    let before = super::drc::before(session, &id);
    commit(session, &format!("board {id}"), w)?;
    let mut v = answer(session.project(), &id);
    v["drc"] = super::drc::delta(session, &id, before);
    if let Some(w) = warning {
        warnings.push(w.to_json());
    }
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

/// The build `id` a preset offers, as the stackup of a board whose
/// stackup is `now` (ryueda 19.D). The build gives the layers, so their
/// roles and plane nets are the build's (signal); what is the board's
/// across its layers stays: finish, colours, thickness tolerance and
/// roughness, and the spans when the build has as many copper layers
/// (#1752's e2e: a take dropped the finish its preview showed).
pub(crate) fn template(
    chosen: &super::preset::Preset,
    id: &str,
    now: &super::stackup::Stackup,
) -> Result<super::stackup::Stackup> {
    let keep = |t: super::stackup::Stackup| super::stackup::Stackup {
        spans: now.spans.clone().filter(|_| t.copper() == now.copper()),
        roughness_nm: now.roughness_nm,
        finish: now.finish,
        mask_colour: now.mask_colour,
        silk_colour: now.silk_colour,
        thickness_tolerance_ppm: now.thickness_tolerance_ppm,
        drawn: Vec::new(),
        ..t
    };
    chosen
        .template(id)
        .map(|t| keep(t.stackup()))
        .ok_or_else(|| {
            let offered: Vec<String> = chosen.templates().into_iter().map(|t| t.id).collect();
            Error::new(
                Code::InvalidParam,
                if offered.is_empty() {
                    format!("preset {} offers no builds", chosen.name)
                } else {
                    format!(
                        "preset {} offers no build {id}; it offers {}",
                        chosen.name,
                        offered.join(", ")
                    )
                },
            )
            .with("param", "stackup")
            .with("templates", &offered)
        })
}

/// A stackup from a request: thicknesses as `coord` reads lengths.
pub fn stackup_from(v: &Value, unit: Unit) -> Result<super::stackup::Stackup> {
    let mut v = v.clone();
    let layers = v
        .get_mut("layers")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            Error::new(Code::InvalidParam, "a stackup is {layers: [...]}").with("param", "stackup")
        })?;
    for l in layers {
        if let Some(t) = l.get("thickness_nm").cloned() {
            l["thickness_nm"] = json!(coord::nm(&t, unit)?);
        }
    }
    // A span's drill and diameter are lengths too (ryueda 19.D).
    if let Some(spans) = v.get_mut("spans").and_then(Value::as_array_mut) {
        for sp in spans {
            for k in ["drill_nm", "diameter_nm"] {
                if let Some(t) = sp.get(k).cloned() {
                    sp[k] = json!(coord::nm(&t, unit)?);
                }
            }
        }
    }
    let s: super::stackup::Stackup = serde_json::from_value(v).map_err(|e| {
        Error::new(Code::InvalidParam, format!("the stackup doesn't read: {e}"))
            .with("param", "stackup")
    })?;
    if let Some(f) = super::stackup::judge(&s).into_iter().next() {
        return Err(f.error);
    }
    Ok(s)
}

pub fn delete(session: &mut Session, board: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    // Every file of the board, whatever its kind (ryueda 15.A: SI
    // channels and other later kinds were left behind, so the delete was
    // refused for a board folder with no board.json).
    let dir = format!("{}/", board_dir(&id));
    let mut w = Writes::default();
    for path in session.snapshot().keys() {
        if path.starts_with(&dir) {
            w.delete(path.clone());
        }
    }
    commit(session, &format!("board {id}"), w)?;
    Ok(json!({"deleted": format!("board/{id}")}))
}

/// Counts of findings by code.
pub(crate) fn counts(f: &[super::drc::Finding]) -> Value {
    let mut by: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for x in f {
        *by.entry(json!(x.code).as_str().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    json!(by)
}

/// Why each file `b` is drawn or judged from can't be read, where one can't
/// (#2746): its own, and the project's net classes, whose rules DRC would
/// otherwise go without.
///
/// Each message begins with its file's path.
pub fn unreadable(p: &crate::project::Project, b: &BoardFiles) -> Vec<Error> {
    let classes = (p.conn.classes.values()).filter_map(|c| c.item.as_ref().err());
    (b.unreadable().into_iter().chain(classes))
        .map(|e| {
            let mut e = e.clone();
            if let Some(path) = e.details.get("path").and_then(|p| p.as_str())
                && !e.message.contains(path)
            {
                e.message = format!("{path}: {}", e.message);
            }
            e
        })
        .collect()
}

/// What a picture of `b` says it leaves out: the shapes' own `notices` and
/// every file that can't be read (#2746).
pub fn notices(p: &crate::project::Project, b: &BoardFiles, of_shapes: &[Fault]) -> Value {
    let mut all: Vec<Fault> = (unreadable(p, b).into_iter())
        .map(|mut e| {
            e.message.push_str(": what it holds isn't drawn");
            Fault {
                severity: fault::Severity::Error,
                error: e,
            }
        })
        .collect();
    all.extend(of_shapes.iter().cloned());
    fault::list(&all)
}

/// Adds [`notices`] to an answer that had none, where a file of `b` can't
/// be read.
pub fn say_unreadable(v: &mut Value, p: &crate::project::Project, b: &BoardFiles) {
    let lost = notices(p, b, &[]);
    if lost.as_array().is_some_and(|l| !l.is_empty()) {
        v["notices"] = lost;
    }
}

/// Each file of `b` that can't be read, as DRC's error (#2746).
pub fn lost(p: &crate::project::Project, b: &BoardFiles) -> Vec<super::drc::Finding> {
    (unreadable(p, b).into_iter())
        .map(|e| {
            let path = e.details.get("path").and_then(|p| p.as_str());
            super::drc::finding(
                e.code,
                fault::Severity::Error,
                b.id.as_str(),
                path.map(str::to_owned).into_iter().collect(),
                format!("{}: what it holds isn't checked", e.message),
                json!(e.details),
            )
        })
        .collect()
}

/// Whether every file of board `id` can be read ([`unreadable`]).
pub fn readable(p: &crate::project::Project, id: &crate::id::Id) -> bool {
    (p.boards.get(id)).is_none_or(|b| unreadable(p, b).is_empty())
}

/// Refuses to make anything from a board with a file that can't be read
/// (#2746): the first such file's own error, every one's in its details'
/// `unreadable`. DRC's errors can be allowed; a part or a hole that would
/// be missing without a word can't.
pub fn refuse_unreadable(p: &crate::project::Project, b: &BoardFiles) -> Result<()> {
    let bad = unreadable(p, b);
    let Some(first) = bad.first() else {
        return Ok(());
    };
    Err(first.clone().with("unreadable", json!(bad)))
}

/// `board drc`: the board's findings (those of `codes` when given); fails
/// with `check_failed`, the answer in its details, when one is an error.
pub fn drc(session: &mut Session, board: &str, codes: &[String], si: bool) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let c = session.board_check(&id)?;
    // The `si` group (ryueda 12.D): every channel run, on demand, its
    // findings with the board's waivers beside DRC's.
    let extra = if si {
        let mut f = crate::si::cmd::findings(session, &id)?;
        let waivers = c.rules.file.waivers.clone();
        super::rules::apply_waivers(&mut f, &waivers, id.as_str());
        f
    } else {
        Vec::new()
    };
    drc_of(
        session.project(),
        &session.project().boards[&id],
        &c,
        codes,
        session.brief,
        &extra,
    )
}

/// `board drc`'s answer for `b` (in the working files or a revision's
/// project), from its check `c`; counts and the first five when `brief`
/// (ryueda 8.A, #1170).
pub fn drc_of(
    p: &crate::project::Project,
    b: &BoardFiles,
    c: &super::drc::BoardCheck,
    codes: &[String],
    brief: bool,
    extra: &[super::drc::Finding],
) -> Result<Value> {
    let id = &b.id;
    let wanted: Vec<Code> = codes
        .iter()
        .map(|c| {
            serde_json::from_value::<Code>(json!(c)).map_err(|_| {
                Error::new(Code::InvalidParam, format!("{c} isn't a finding's code"))
                    .with("param", "code")
            })
        })
        .collect::<Result<_>>()?;
    // A file that can't be read is an error of its own (#2746): what it
    // holds isn't in the shapes the other findings judge.
    let lost = lost(p, b);
    let findings: Vec<&super::drc::Finding> = lost
        .iter()
        .chain(&c.findings)
        .chain(extra)
        // ryueda 16.B: `--code silk_ref_overlap` lists `silk_overlap`'s.
        .filter(|f| {
            wanted.is_empty()
                || wanted.contains(&f.code)
                || super::rules::alias_of(f.code).is_some_and(|a| wanted.contains(&a))
        })
        .collect();
    // #1358: a code's findings past the cap are counted, not listed.
    let cut: std::collections::BTreeMap<&String, &super::drc::Truncated> = c
        .truncated
        .iter()
        .filter(|(code, _)| wanted.is_empty() || wanted.iter().any(|w| json!(w) == json!(code)))
        .collect();
    let errors = findings.iter().filter(|f| f.is_error()).count()
        + cut.values().map(|t| t.errors).sum::<usize>();
    let mut owned: Vec<super::drc::Finding> = findings.iter().map(|f| (*f).clone()).collect();
    // ryueda 22.C (#1552): what each import's source carried, marked.
    let carried = crate::import::carried::mark(p, id, &mut owned);
    // ryueda 16.B: designator findings' fixes, where details are shown.
    if !brief {
        super::drc::with_fixes(c, id.as_str(), &mut owned);
    }
    // #1363: `by_code` in every report, brief or not, failed or not; the
    // same counts as `counts`, the findings past the cap too (#1358).
    let mut by_code = counts(&owned);
    for (code, t) in &cut {
        by_code[code.as_str()] =
            json!(by_code[code.as_str()].as_u64().unwrap_or(0) + t.count as u64);
    }
    let mut v = json!({
        "board": format!("board/{id}"),
        "revision": b.revision,
        "rules": c.preset.rules_json(),
        "findings": owned,
        "counts": by_code.clone(),
        "by_code": by_code,
        "errors": errors,
        "warnings": owned
            .iter()
            .filter(|f| f.severity == crate::fault::Severity::Warning)
            .count()
            + cut.values().map(|t| t.warnings).sum::<usize>(),
        "incomplete": c.incomplete,
    });
    if !cut.is_empty() {
        v["truncated"] = json!(
            cut.iter()
                .map(|(k, t)| ((*k).clone(), t.count))
                .collect::<std::collections::BTreeMap<String, usize>>()
        );
    }
    // ryueda 7.B: waived findings counted only when there are any, so
    // boards without waivers answer as before.
    // Those past the cap too (#1358).
    let waived = owned.iter().filter(|f| f.waived.is_some()).count()
        + cut.values().map(|t| t.waived).sum::<usize>();
    if waived > 0 {
        v["waived"] = json!(waived);
    }
    // #2501: what an import's rounding alone made short, said.
    if let Some(r) = c.import_rounding(&wanted, super::drc::CAP) {
        v["import_rounding"] = r;
    }
    // ryueda 16.A: codes the board's severities turned off, when any.
    if !c.off.is_empty() {
        v["off"] = json!(c.off);
    }
    // ryueda 16.B: notes on the rules (an old code's name), when any.
    if !c.notes.is_empty() {
        v["notes"] = json!(c.notes);
    }
    // ryueda 7.A's rules, shown for boards with a stackup of their own:
    // added to `rules` they would move every stage 5 answer.
    if board_of(b).is_ok_and(|f| f.stackup.is_some()) {
        v["layer_rules"] = c.preset.layer_rules_json();
    }
    // ryueda 7.B: the board's own rules, resolved, when it has them.
    if b.rules.is_some() {
        v["board_rules"] = c.rules.to_json();
    }
    // ryueda 8.A (#1170): counts and the first five, when asked.
    if brief {
        let counts = v["counts"].clone();
        let incomplete = v["incomplete"].clone();
        v = super::drc::brief(&v);
        v["counts"] = counts;
        v["incomplete"] = incomplete;
    }
    // Each import's carried findings counted, only where a record holds
    // some of this board's.
    if !carried.is_empty() {
        v["from_source"] = json!(carried);
    }
    if errors > 0 {
        return Err(Error::new(
            Code::CheckFailed,
            format!(
                "board {} ({id}) has {errors} DRC error(s){}",
                c.shapes.name,
                if cut.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", {} past the first {} of a code not listed (truncated)",
                        cut.values().map(|t| t.count).sum::<usize>(),
                        super::drc::CAP
                    )
                }
            ),
        )
        .with("report", v));
    }
    Ok(v)
}

/// `board.measure`: two items' exact distance on each copper layer they
/// share, with the clearance the board's rules ask of them.
pub fn measure(
    session: &mut Session,
    board: &str,
    a: &str,
    b: &str,
    layer: Option<&str>,
) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let (a, b) = {
        let p = session.project();
        let design = board_of(&p.boards[&id])?.design.clone();
        let mut both = super::route::net_refs(p, &design, id.as_str(), &[a, b])?;
        let b = both.pop().expect("two");
        (both.pop().expect("two"), b)
    };
    let (a, b) = (a.as_str(), b.as_str());
    let c = session.board_check(&id)?;
    let mut v = super::measure::measure(&c.conn, &c.shapes, &c.rules, a, b, layer)?;
    v["revision"] = json!(session.project().boards[&id].revision);
    Ok(v)
}

/// `board.near` (ryueda 17.A): what lies within a distance of a point or
/// a reference, nearest first, at most `NEAR_MAX_ITEMS` listed.
pub fn near(
    session: &mut Session,
    board: &str,
    at: &Value,
    within: &Value,
    kinds: &[String],
    layers: &[String],
    nets: &[String],
) -> Result<Value> {
    use super::near::{Filter, From, NEAR_MAX_ITEMS};
    let id = find(session.project(), board)?.id.clone();
    let unit = session.project().manifest.default_unit;
    let d = crate::coord::nm(within, unit).map_err(|e| e.with("param", "within"))?;
    let from = if at.is_array() {
        let [x, y] = crate::coord::point(at, unit)?;
        From::Point(ryu_board::geom::Point::new(x, y))
    } else {
        // Any form of a part, pad or net (ryueda 15.D).
        let p = session.project();
        let design = board_of(&p.boards[&id])?.design.clone();
        let r = at.as_str().unwrap_or_default();
        From::Ref(super::route::net_ref(p, &design, id.as_str(), r)?)
    };
    let nets = {
        let p = session.project();
        super::route::nets_named(p, &board_of(&p.boards[&id])?.design, nets)?
    };
    let c = session.board_check(&id)?;
    // A copper layer goes by its short name too (`top`, `in1`).
    let known = super::render::known(&c.shapes);
    let whole: Vec<String> = (layers.iter())
        .map(|l| match format!("copper.{l}") {
            copper if known.contains(&copper) => copper,
            _ => l.clone(),
        })
        .collect();
    super::render::known_layers(&whole, &known)?;
    let f = Filter {
        kinds: kinds.iter().cloned().collect(),
        layers: layers.iter().cloned().collect(),
        nets: nets.into_iter().collect(),
    };
    let got = super::near::within(&c.conn, &c.shapes, Some(&c.rules), &from, d, &f)?;
    let total = got.len();
    let items: Vec<Value> = got
        .iter()
        .take(NEAR_MAX_ITEMS)
        .map(super::near::Near::to_json)
        .collect();
    let mut v = json!({
        "board": format!("board/{id}"),
        "revision": session.project().boards[&id].revision,
        "within_nm": d,
        "items": items,
    });
    if total > NEAR_MAX_ITEMS {
        v["truncated"] = json!(total);
    }
    // Which of a part's shapes it was measured from (ryueda 27.D, #1915).
    if let From::Ref(r) = &from
        && let Some(by) = super::measure::target(&c.conn, &c.shapes, r)?.by()
    {
        v["by"] = json!(by);
    }
    Ok(v)
}

/// `board.overlaps` (ryueda 17.A): one kind's overlaps, optionally on one
/// copper layer.
pub fn overlaps(
    session: &mut Session,
    board: &str,
    kind: &str,
    layer: Option<&str>,
) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let k = super::near::Overlap::parse(kind)?;
    let c = session.board_check(&id)?;
    let n = c.shapes.n();
    let l = match layer {
        None => None,
        Some(t) => super::route::named_layer(t, n, "layer")?.index(n),
    };
    let list = super::near::overlaps(&c.conn, &c.shapes, &c.rules, k, l);
    Ok(json!({
        "board": format!("board/{id}"),
        "revision": session.project().boards[&id].revision,
        "kind": kind,
        "overlaps": list,
    }))
}

/// `board.describe` (ryueda 17.A): each part, each net and a summary of
/// the board, in words an agent can read without a render.
pub fn describe(
    session: &mut Session,
    board: &str,
    refs: &[String],
    nets: &[String],
) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let (nets, read) = {
        let p = session.project();
        let design = board_of(&p.boards[&id])?.design.clone();
        // A part in any form, as the board names it (ryueda 15.D).
        let mut read = Vec::with_capacity(refs.len());
        for r in refs {
            read.push(
                crate::refs::board_part(p, &design, id.as_str(), r)?.unwrap_or_else(|| r.clone()),
            );
        }
        (super::route::nets_named(p, &design, nets)?, read)
    };
    let refs = read.as_slice();
    let nets = nets.as_slice();
    let c = session.board_check(&id)?;
    let mut parts = super::describe::parts(&c.conn, &c.shapes, refs);
    // #1681: a --ref that names no placed part is refused, never
    // answered with no parts.
    for r in refs {
        let named = parts.iter().any(|p| {
            let owner = p["reference"].as_str().unwrap_or_default();
            owner == r.as_str()
                || owner.split_once(':').is_some_and(|(_, l)| l == r.as_str())
                || p["occurrence"] == r.as_str()
        });
        if !named {
            return Err(
                Error::new(Code::NotFound, format!("board {id} doesn't place {r}"))
                    .with("part", r.as_str()),
            );
        }
    }
    let links = connections(&c);
    for p in &mut parts {
        let pre = format!("{}/", p["reference"].as_str().unwrap_or_default());
        let open: Vec<Value> = links
            .iter()
            .filter(|x| {
                x["a"].as_str().is_some_and(|a| a.starts_with(&pre))
                    || x["b"].as_str().is_some_and(|b| b.starts_with(&pre))
            })
            .cloned()
            .collect();
        p["open"] = json!(open);
    }
    let mut by_code: std::collections::BTreeMap<String, usize> = Default::default();
    for f in &c.findings {
        *by_code
            .entry(json!(f.code).as_str().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    Ok(json!({
        "board": format!("board/{id}"),
        "revision": session.project().boards[&id].revision,
        "parts": parts,
        "nets": super::describe::nets(&c.conn, &c.shapes, nets),
        "summary": {
            "open": links.len(),
            "findings": by_code,
            "density": super::describe::density(&c.conn, &c.shapes),
        },
    }))
}

/// `board ratsnest` (design 924): each open net's unrouted connections,
/// the nearest links that would join its islands, narrowed to a net or
/// to the connections with an end on a part; and how many parts are
/// unplaced (they have no connections).
pub fn ratsnest(
    session: &mut Session,
    board: &str,
    asked: &[String],
    reference: Option<&str>,
) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let c = session.board_check(&id)?;
    let p = session.project();
    let b = &p.boards[&id];
    let file = board_of(b)?;
    // The nets asked, any of them (repeatable since ryueda 17.D's round).
    let mut wanted: Vec<String> = Vec::new();
    if !asked.is_empty() {
        let all = super::route::nets(p, &file.design)?;
        wanted = super::route::net_list(&all, &file.design, asked)?;
    }
    let (_, occs) = occ::occurrences(p, &file.design)?;
    // A part by its label (`R1`) or its occurrence path (`c0/r1`): its
    // pads' references are by label either way.
    let prefix = match reference {
        Some(r) => {
            let Some(o) = occs.iter().find(|o| o.label() == r || o.reference == r) else {
                return Err(crate::error::Error::new(
                    crate::error::Code::NotFound,
                    format!("board {id} has no part {r}"),
                )
                .with("reference", r));
            };
            Some(format!("{id}:{}/", o.label()))
        }
        None => None,
    };
    let out: Vec<Value> = connections(&c)
        .into_iter()
        .filter(|v| {
            wanted.is_empty() || wanted.iter().any(|n| v["net"].as_str() == Some(n.as_str()))
        })
        .filter(|v| {
            prefix.as_ref().is_none_or(|pre| {
                v["a"].as_str().is_some_and(|a| a.starts_with(pre.as_str()))
                    || v["b"].as_str().is_some_and(|b| b.starts_with(pre.as_str()))
            })
        })
        .collect();
    let unplaced = occs
        .iter()
        .filter(|o| o.footprint_ref.is_some() && !b.placements.contains_key(&o.reference))
        .count();
    Ok(json!({
        "board": format!("board/{id}"),
        "revision": b.revision,
        "connections": out,
        "unplaced": unplaced,
    }))
}

/// Every open net's unrouted connections, as `board ratsnest` lists
/// them, each with its net.
pub(crate) fn connections(c: &super::drc::BoardCheck) -> Vec<Value> {
    let mut out = Vec::new();
    for o in &c.conn.report.opens {
        // A net with a planned order (ryueda 16.F's topology) follows it.
        if let Some(links) = scheduled(c, o) {
            out.extend(links);
            continue;
        }
        for x in super::connect::connections(&c.conn, o) {
            let mut v = super::connect::connection_json(&c.conn, &x);
            v["net"] = json!(o.net);
            out.push(v);
        }
    }
    out
}

/// An open net's links by its topology's order (ryueda 16.F): each
/// consecutive pair of the order on different islands for a chain (a
/// daisy chain, a mid-driven one or a fly-by), each load off the
/// driver's island to the driver for a star, from pad anchor to pad
/// anchor. `None` when the net has no order, or when those links leave
/// some island unjoined (a schedule naming only some pads): the nearest
/// links' tree then, as for any net.
fn scheduled(
    c: &super::drc::BoardCheck,
    o: &ryu_copper::netlist::Open<super::layout::Key>,
) -> Option<Vec<Value>> {
    use super::topology::Kind;
    let (kind, order) = super::topology::planned(&c.shapes, &c.rules, &o.net)?;
    let built = &c.conn.built;
    // Each pad reference's island and key (its first, by the island's
    // sorted keys).
    let mut on: std::collections::BTreeMap<String, (usize, &super::layout::Key)> =
        Default::default();
    for (i, (_, keys)) in o.islands.iter().enumerate() {
        for k in keys {
            // A through-hole pad stands on its island by its drill.
            if matches!(
                k,
                super::layout::Key::Pad { .. } | super::layout::Key::PadDrill { .. }
            ) {
                on.entry(built.reference(k)).or_insert((i, k));
            }
        }
    }
    let at = |r: &str| {
        c.shapes
            .pads
            .iter()
            .find(|p| p.reference == r)
            .map(|p| p.at)
    };
    let pairs: Vec<(&String, &String)> = match kind {
        Kind::Star => order[1..].iter().map(|l| (&order[0], l)).collect(),
        _ => order.windows(2).map(|w| (&w[0], &w[1])).collect(),
    };
    let mut root: Vec<usize> = (0..o.islands.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    let mut out = Vec::new();
    for (a, b) in pairs {
        let (Some(&(ia, ka)), Some(&(ib, kb))) = (on.get(a), on.get(b)) else {
            continue;
        };
        if ia == ib {
            continue;
        }
        let (Some(pa), Some(pb)) = (at(a), at(b)) else {
            continue;
        };
        let (ra, rb) = (find(&mut root, ia), find(&mut root, ib));
        root[ra] = rb;
        let (dx, dy) = ((pb.x - pa.x) as f64, (pb.y - pa.y) as f64);
        out.push(json!({
            "a": a,
            "a_layer": built.layer_name(c.conn.layer_of(ka)),
            "a_at": [pa.x, pa.y],
            "b": b,
            "b_layer": built.layer_name(c.conn.layer_of(kb)),
            "b_at": [pb.x, pb.y],
            "distance_nm": ryu_math::sqrt(dx * dx + dy * dy).round() as i64,
            "net": o.net,
        }));
    }
    let r0 = find(&mut root, 0);
    (0..o.islands.len())
        .all(|i| find(&mut root, i) == r0)
        .then_some(out)
}

/// `<board>:<label>` of each occurrence the board doesn't place, as its
/// `board_unplaced` findings name them.
pub(crate) fn unplaced_refs(c: &super::drc::BoardCheck) -> Vec<String> {
    c.findings
        .iter()
        .filter(|f| f.code == Code::BoardUnplaced)
        .flat_map(|f| f.refs.iter().cloned())
        .collect()
}

/// `board status`: placed and unplaced parts, nets routed and open, and
/// findings by code.
pub fn status(session: &mut Session, board: &str) -> Result<Value> {
    let id = find(session.project(), board)?.id.clone();
    let c = session.board_check(&id)?;
    let b = &session.project().boards[&id];
    let mut pads_per_net: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    for pt in &c.conn.built.layout.points {
        *pads_per_net.entry(pt.net.as_str()).or_default() += 1;
    }
    let nets: Vec<&str> = pads_per_net
        .into_iter()
        .filter(|(_, n)| *n >= 2)
        .map(|(k, _)| k)
        .collect();
    let open: std::collections::BTreeSet<&str> =
        c.conn.report.opens.iter().map(|o| o.net.as_str()).collect();
    // Those past the cap too (#2769), as its totals are.
    let by_code = c.by_code();
    let unplaced = by_code.get("board_unplaced").copied().unwrap_or(0);
    let mut v = json!({
        "board": format!("board/{id}"),
        "revision": b.revision,
        "placed": b.placements.len(),
        "unplaced": unplaced,
        "nets": {"total": nets.len(), "open": open.len(), "routed": nets.len() - open.len()},
        "findings": by_code,
        "errors": c.errors(),
        "warnings": c.warnings(),
        "incomplete": c.incomplete,
    });
    if let Some(r) = c.import_rounding(&[], 0) {
        v["import_rounding"] = r;
    }
    if c.waived() > 0 {
        v["waived"] = json!(c.waived());
    }
    Ok(v)
}

pub fn list(p: &Project) -> Value {
    let boards: Vec<Value> = p
        .boards
        .values()
        .map(|b| {
            let mut v = json!({
                "id": b.id,
                "reference": format!("board/{}", b.id),
                "revision": b.revision,
                "placed": b.placements.len(),
            });
            match &b.board.item {
                Ok(x) => {
                    v["name"] = json!(x.name);
                    v["design"] = json!(x.design);
                }
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    json!({"boards": boards})
}

/// A rotation in millidegrees, within a turn: degrees as text (`"90"`),
/// whole millidegrees as a JSON integer (as `coord` reads angles), none
/// for 0.
/// A board point in a placement's frame: the inverse of how the part is
/// placed (mirrored for the bottom, turned, moved), so `--ref-at-board`
/// stores what `--ref-at` would (#1488). Quarter turns are exact; other
/// angles round to the nanometre.
fn part_frame(pl: &Placement, p: [i64; 2]) -> [i64; 2] {
    let (dx, dy) = (p[0] - pl.at[0], p[1] - pl.at[1]);
    let (x, y) = match pl.rotation_mdeg.rem_euclid(360_000) {
        0 => (dx, dy),
        90_000 => (dy, -dx),
        180_000 => (-dx, -dy),
        270_000 => (-dy, dx),
        m => {
            let (s, c) = ryu_math::sin_cos(-(m as f64) / 1000.0 * core::f64::consts::PI / 180.0);
            let (fx, fy) = (dx as f64, dy as f64);
            (
                (fx * c - fy * s).round() as i64,
                (fx * s + fy * c).round() as i64,
            )
        }
    };
    if pl.side == PlacementSide::Bottom {
        [-x, y]
    } else {
        [x, y]
    }
}

fn rotation(v: Option<&Value>) -> Result<i64> {
    match v {
        None | Some(Value::Null) => Ok(0),
        Some(v) => Ok(coord::mdeg(v)?.rem_euclid(360_000)),
    }
}

fn length(a: &Value, k: &str, unit: Unit) -> Result<Option<i64>> {
    a.get(k)
        .filter(|v| !v.is_null())
        .map(|v| coord::nm(v, unit))
        .transpose()
}

fn flag(a: &Value, k: &str) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn given<'a>(a: &'a Value, k: &str) -> Option<&'a Value> {
    a.get(k).filter(|v| !v.is_null())
}

fn side_of(text: Option<&str>) -> Result<PlacementSide> {
    match text {
        None | Some("top") => Ok(PlacementSide::Top),
        Some("bottom") => Ok(PlacementSide::Bottom),
        Some(x) => Err(Error::new(
            Code::InvalidParam,
            format!("--side is top or bottom, not {x}"),
        )
        .with("param", "side")),
    }
}

fn edge_side(text: &str) -> Result<EdgeSide> {
    serde_json::from_value(json!(text)).map_err(|_| {
        Error::new(
            Code::InvalidParam,
            format!("--edge is left, right, top, bottom or any, not {text}"),
        )
        .with("param", "edge")
    })
}

/// One constraint from a request: `within` a length.
fn constraint_of(v: &Value, unit: Unit) -> Result<Constraint> {
    let within = || {
        length(v, "within", unit)?.ok_or_else(|| {
            Error::new(Code::InvalidParam, "--near and --edge need --within")
                .with("param", "within")
        })
    };
    if let Some(n) = v.get("near").and_then(Value::as_str) {
        Ok(Constraint::Near {
            near: n.to_owned(),
            within_nm: within()?,
        })
    } else if let Some(e) = v.get("edge").and_then(Value::as_str) {
        Ok(Constraint::Edge {
            edge: edge_side(e)?,
            within_nm: within()?,
        })
    } else if let Some(s) = v.get("side").and_then(Value::as_str) {
        Ok(Constraint::Side {
            side: side_of(Some(s))?,
        })
    } else {
        Err(Error::new(
            Code::InvalidParam,
            "a constraint is {near, within}, {edge, within} or {side}",
        )
        .with("param", "constraints"))
    }
}

/// The least character size a field takes (#2142): far below any silk that
/// prints, so only a number missing its unit falls under it.
const MIN_CHAR_NM: i64 = 10_000;

/// A field's place from a request, merged key by key over `was` (ryueda
/// 16.B, #1175): `{at?, rotation?, hidden?, size?}`, and nothing else.
fn field_of(v: &Value, was: Option<&FieldPlace>, unit: Unit) -> Result<FieldPlace> {
    const KNOWN: [&str; 5] = ["at", "rotation", "size", "hidden", "mirrored"];
    if let Some(k) = v
        .as_object()
        .and_then(|o| o.keys().find(|k| !KNOWN.contains(&k.as_str())))
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("a field takes at, rotation, size, hidden, mirrored; not {k}"),
        )
        .with("param", "fields"));
    }
    let mut out = was.cloned().unwrap_or_default();
    if let Some(x) = given(v, "at") {
        out.at = Some(coord::point(x, unit)?);
    }
    if let Some(x) = given(v, "rotation") {
        out.rotation_mdeg = Some(rotation(Some(x))?);
    }
    if let Some(h) = v.get("hidden").and_then(Value::as_bool) {
        out.hidden = Some(h);
    }
    if let Some(x) = given(v, "size") {
        let size = coord::point(x, unit)?;
        if let Some(small) = size.iter().find(|&&n| n < MIN_CHAR_NM) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("a field's character can't be {small} nm: the least is {MIN_CHAR_NM} nm"),
            )
            .with("param", "size")
            .with(
                "hint",
                "a bare number is nanometres; write a unit, as in \"size\":[\"1 mm\",\"1 mm\"]",
            ));
        }
        out.size_nm = Some(size);
    }
    // Its own mirror (#1814); null goes back to the footprint's.
    match v.get("mirrored") {
        None => {}
        Some(Value::Null) => out.mirrored = None,
        Some(Value::Bool(m)) => out.mirrored = Some(*m),
        Some(_) => {
            return Err(Error::new(
                Code::InvalidParam,
                "a field's mirrored is true, false or null",
            )
            .with("param", "fields"));
        }
    }
    Ok(out)
}

/// What a constraint asks, for a message: `near U3/56`, `the left edge`.
fn constraint_text(c: &Constraint) -> String {
    match c {
        Constraint::Near { near, .. } => format!("near {near}"),
        Constraint::Edge {
            edge: EdgeSide::Any,
            ..
        } => "an edge".to_owned(),
        Constraint::Edge { edge, .. } => format!("the {} edge", edge.name()),
        Constraint::Side { side } => format!("the {}", side.name()),
    }
}

/// A point in millimetres for a message: `(20, 5.6) mm`.
fn mm_point(p: [i64; 2]) -> String {
    let mm = |nm: i64| crate::textconv::mm(nm).trim_end_matches(" mm").to_owned();
    format!("({}, {}) mm", mm(p[0]), mm(p[1]))
}

/// A placement as answers print it: what stage 5 printed, and the side,
/// constraints, group and field places only when set.
pub fn placement_json(pl: &Placement) -> Value {
    let mut v = json!({"at": pl.at, "rotation_mdeg": pl.rotation_mdeg});
    if !pl.side.is_top() {
        v["side"] = json!(pl.side.name());
    }
    if !pl.constraints.is_empty() {
        v["constraints"] = json!(pl.constraints);
    }
    if let Some(g) = &pl.group {
        v["group"] = json!(g);
    }
    if !pl.fields.is_empty() {
        v["fields"] = json!(pl.fields);
    }
    v
}

/// `board place`: one part, or several all or nothing. A placed part
/// keeps its constraints, group and field places unless the ask changes
/// them, and its side unless the ask moves it (`at`: top unless `side`
/// says bottom); without `at` it stays where it is when every constraint
/// asked holds there (and the ask neither turns nor flips it), else the
/// legaliser places it (`legalised`; a placed part that moves says
/// `moved_from`, and the answer lists it in `moved`, #1263); with no near
/// or edge constraint it stays where it is. Parts placed by
/// one request don't see each other's new places: place such parts in
/// turn.
pub fn place(
    session: &mut Session,
    board: &str,
    asks: Vec<Value>,
    expected: Option<&str>,
    prefer: Prefer,
) -> Result<Value> {
    let id = {
        let b = find(session.project(), board)?;
        check_revision(&format!("board {}", b.id), &b.revision, expected)?;
        b.id.clone()
    };
    let mut chosen = BTreeMap::new();
    let (w, placed, moved) = loop {
        match draft(session, &id, &asks, prefer, &chosen)? {
            Draft::Written(w, placed, moved) => break (w, placed, moved),
            Draft::Open(op, places) => {
                let one = choose(session, &id, places)?;
                chosen.insert(op, one);
            }
        }
    };
    // `draft` let its check go: the board's kept state edits its copper in
    // place only when nothing else holds it.
    let before = super::drc::before(session, &id);
    commit(session, &format!("board {id} place"), w)?;
    let b = &session.project().boards[&id];
    let mut v = json!({"board": format!("board/{id}"), "revision": b.revision, "placed": placed});
    if !moved.is_empty() {
        v["moved"] = json!(moved);
    }
    v["drc"] = super::drc::delta(session, &id, before);
    Ok(v)
}

/// How `board place` and `board route` choose between places as good
/// (ryueda 16.I).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Prefer {
    /// Between places just as near, the one that leaves the fewer lint
    /// points.
    #[default]
    Tied,
    /// The nearest, a tie to the lower x, then y; lint isn't asked.
    Nearest,
    /// The one that leaves the fewer lint points, of up to 8 no more than
    /// 1 mm farther than the nearest.
    Lint,
}

impl Prefer {
    /// The most places compared.
    pub const MOST: usize = 8;
    /// How much farther `lint` goes.
    pub const REACH_NM: i64 = 1_000_000;

    pub fn is_default(&self) -> bool {
        *self == Prefer::Tied
    }

    /// As a request or the command line writes it.
    pub fn parse(text: &str) -> std::result::Result<Prefer, String> {
        serde_json::from_value(json!(text))
            .map_err(|_| format!("{text:?} isn't tied, nearest or lint"))
    }

    fn take(self) -> super::place::Take {
        use super::place::Take;
        match self {
            Prefer::Tied => Take::Near(Prefer::MOST, 0),
            Prefer::Nearest => Take::First(1),
            Prefer::Lint => Take::Near(Prefer::MOST, Prefer::REACH_NM),
        }
    }
}

/// A place found for an op, and why it was taken before a nearer or equal
/// one.
#[derive(Clone)]
struct Chosen {
    site: super::place::LegalSite,
    searched_nm: i64,
    preferred: Option<Value>,
}

/// `board place`'s writes, or the op whose place is still to be chosen and
/// each place with the writes that would put it there.
enum Draft {
    Written(Writes, Vec<Value>, Vec<Value>),
    Open(usize, Vec<(Chosen, Writes)>),
}

/// The place that leaves the fewest lint points, ties to the first; one
/// that adds more errors than the first is no choice.
fn choose(session: &mut Session, id: &Id, places: Vec<(Chosen, Writes)>) -> Result<Chosen> {
    let old: std::collections::BTreeSet<String> = (super::drc::before(session, id).iter())
        .flat_map(|b| b.iter())
        .map(|x| x.id.clone())
        .collect();
    let points = {
        let p = session.project();
        super::lint::Points::of(p, &p.boards[id])
    };
    let mut best: Option<(i64, Chosen)> = None;
    let mut first: Option<(usize, i64, [i64; 2])> = None;
    for (c, w) in places {
        let (errors, n) = super::routecmd::as_if_nested(session, id, w, |p, after| {
            let errors = (after.findings.iter())
                .filter(|f| f.severity == crate::fault::Severity::Error && !old.contains(&f.id))
                .count();
            points.on(p, &p.boards[id], after).map(|n| (errors, n))
        })??;
        let (most, ..) = *first.get_or_insert((errors, n, [c.site.0.x, c.site.0.y]));
        if errors <= most && best.as_ref().is_none_or(|(m, _)| n < *m) {
            best = Some((n, c));
        }
    }
    let ((n, mut c), (_, was, at)) = best
        .zip(first)
        .ok_or_else(|| Error::new(Code::PlacementNoRoom, "no place to choose from"))?;
    if [c.site.0.x, c.site.0.y] != at {
        c.preferred = Some(json!({
            "by": "lint", "points": n, "instead_of": {"at": at, "points": was},
        }));
    }
    Ok(c)
}

/// The writes `asks` make, with the places `chosen` for them so far.
fn draft(
    session: &mut Session,
    id: &Id,
    asks: &[Value],
    prefer: Prefer,
    chosen: &BTreeMap<usize, Chosen>,
) -> Result<Draft> {
    // The board as it is, for the legaliser; strict when the guard will
    // judge what it places (#1813).
    let check = session.board_check(id).ok();
    let strict = !session.allow_errors;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[id];
    let design = board_of(b)?.design.clone();
    if asks.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "give REF with --at, --near or --edge, or --ops with a list of {ref, at?, …}",
        ));
    }
    let (_, occs) = occ::occurrences(p, &design)?;
    let mut w = Writes::default();
    let mut placed = Vec::new();
    let mut moved = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (i, a) in asks.iter().enumerate() {
        let r_text = a.get("ref").and_then(Value::as_str).ok_or_else(|| {
            Error::new(Code::InvalidParam, format!("op {i} needs a ref")).with("op", i)
        })?;
        let o = occ::resolve(&occs, &design, r_text)?;
        if o.footprint_ref.is_none() {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "{} has no footprint to place; choose one in the design",
                    o.reference
                ),
            )
            .with("ref", r_text));
        }
        if !seen.insert(o.reference.clone()) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{} is placed twice in one request", o.reference),
            )
            .with("ref", r_text));
        }
        let had = b
            .placements
            .get(&o.reference)
            .and_then(|l| l.item.as_ref().ok())
            .cloned();
        let mut pl = had.clone().unwrap_or_default();
        if let Some(r) = given(a, "rotation") {
            pl.rotation_mdeg = rotation(Some(r))?;
        }
        // A part placed for the first time is on the top unless it says
        // otherwise, as stage 5 placed parts; a placed part keeps its side
        // when moved (ryueda 17.D's round: a move without `side` put the
        // bottom C10 on the top).
        if given(a, "side").is_some() || (had.is_none() && given(a, "at").is_some()) {
            pl.side = side_of(a.get("side").and_then(Value::as_str))?;
        }
        // Constraints: any given replace the list.
        let mut asked: Vec<Constraint> = match given(a, "constraints") {
            Some(Value::Array(l)) => l
                .iter()
                .map(|c| constraint_of(c, unit))
                .collect::<Result<_>>()?,
            Some(_) => {
                return Err(Error::new(
                    Code::InvalidParam,
                    "constraints is a list of {near, within}, {edge, within} or {side}",
                )
                .with("param", "constraints"));
            }
            None => Vec::new(),
        };
        if let Some(n) = given(a, "near") {
            asked.push(constraint_of(
                &json!({"near": n, "within": a.get("within")}),
                unit,
            )?);
        }
        if let Some(e) = given(a, "edge") {
            asked.push(constraint_of(
                &json!({"edge": e, "within": a.get("within")}),
                unit,
            )?);
        }
        if flag(a, "hold_side") {
            asked.push(Constraint::Side { side: pl.side });
        }
        let constrained = !asked.is_empty();
        if constrained {
            pl.constraints = asked;
        }
        if flag(a, "unconstrain") {
            pl.constraints.clear();
        }
        if let Some(g) = a.get("group").and_then(Value::as_str) {
            pl.group = Some(g.to_owned());
        }
        if flag(a, "ungroup") {
            pl.group = None;
        }
        if let Some(f) = given(a, "fields") {
            if let Some(v) = given(f, "reference") {
                pl.fields.reference = Some(field_of(v, pl.fields.reference.as_ref(), unit)?);
            }
            if let Some(v) = given(f, "value") {
                pl.fields.value = Some(field_of(v, pl.fields.value.as_ref(), unit)?);
            }
        }
        {
            let r = pl.fields.reference.get_or_insert_with(FieldPlace::default);
            if let Some(at) = given(a, "ref_at") {
                r.at = Some(coord::point(at, unit)?);
            }
            if let Some(rot) = given(a, "ref_rotation") {
                r.rotation_mdeg = Some(rotation(Some(rot))?);
            }
            if flag(a, "ref_hide") {
                r.hidden = Some(true);
            }
            if flag(a, "ref_show") {
                r.hidden = Some(false);
            }
            // The designator's own mirror (#1814); null, the footprint's.
            match a.get("ref_mirror") {
                None => {}
                Some(Value::Null) => r.mirrored = None,
                Some(Value::Bool(m)) => r.mirrored = Some(*m),
                Some(_) => {
                    return Err(Error::new(
                        Code::InvalidParam,
                        "ref_mirror is true, false or null",
                    )
                    .with("param", "ref_mirror"));
                }
            }
            if *r == FieldPlace::default() {
                pl.fields.reference = None;
            }
        }
        // Where: asked; else kept where every constraint holds (#1263);
        // else found by the legaliser; else kept.
        let mut legalised = None;
        let mut moved_from = None;
        if let Some(at) = given(a, "at") {
            pl.at = coord::point(at, unit)?;
        } else if constrained
            && pl
                .constraints
                .iter()
                .any(|c| !matches!(c, Constraint::Side { .. }))
        {
            let c = check.as_ref().ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    format!("board {id} doesn't check, so the legaliser can't run; give --at"),
                )
            })?;
            // A placed part the ask neither turns nor flips keeps its place
            // when every constraint holds there, judged as DRC judges it.
            let holds = had.as_ref().is_some_and(|h| {
                h.side == pl.side
                    && h.rotation_mdeg == pl.rotation_mdeg
                    && pl.constraints.iter().all(|k| {
                        super::place::judge_one(
                            id.as_str(),
                            o.label(),
                            &o.reference,
                            &c.shapes,
                            &pl,
                            k,
                        )
                        .is_none()
                    })
            });
            if !holds {
                let ask = super::place::Ask {
                    occ: o,
                    rotation_mdeg: pl.rotation_mdeg,
                    side: pl.side,
                    constraints: &pl.constraints,
                    now: had.as_ref().map(|h| h.at),
                    fields: &pl.fields,
                    strict,
                };
                let on_board = given(a, "ref_at_board")
                    .map(|at| coord::point(at, unit))
                    .transpose()?;
                let one = match chosen.get(&i) {
                    Some(one) => one.clone(),
                    None => {
                        let (sites, searched_nm) = super::place::legal_sites(
                            id.as_str(),
                            &c.shapes,
                            &c.rules,
                            &c.preset,
                            &ask,
                            prefer.take(),
                        )?;
                        let mut all: Vec<Chosen> = (sites.into_iter())
                            .map(|site| Chosen {
                                site,
                                searched_nm,
                                preferred: None,
                            })
                            .collect();
                        if all.len() > 1 {
                            let path = placement_path(id, &o.reference);
                            let places = (all.into_iter())
                                .map(|one| {
                                    let mut at = pl.clone();
                                    stand(&mut at, &one.site, on_board);
                                    let mut w = w.clone();
                                    w.put(path.clone(), &at, PLACEMENT_KIND);
                                    (one, w)
                                })
                                .collect();
                            return Ok(Draft::Open(i, places));
                        }
                        all.remove(0)
                    }
                };
                stand(&mut pl, &one.site, on_board);
                let mut l = json!({"searched_nm": one.searched_nm, "tried": one.site.1});
                if let Some(why) = one.preferred {
                    l["preferred"] = why;
                }
                // Its designator moved clear where the part stands (#1813),
                // written as --ref-at and --ref-rotation write it; a
                // designator given on the board below stands instead.
                if let (Some(site), None) = (&one.site.2, on_board) {
                    l["designator"] = super::place::designator_json(site);
                }
                legalised = Some(l);
                moved_from = had.as_ref().map(|h| h.at).filter(|from| *from != pl.at);
            }
        } else if had.is_none() {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "{} isn't placed: give --at, or --near or --edge with --within",
                    o.reference
                ),
            )
            .with("ref", r_text));
        }
        // A designator given on the board (#1488): turned into the part's
        // frame at its final place, rotation and side, and stored as
        // `--ref-at` is.
        if let Some(at) = given(a, "ref_at_board") {
            if given(a, "ref_at").is_some() {
                return Err(Error::new(
                    Code::InvalidParam,
                    "give the designator's place once: --ref-at (in the part's frame) or --ref-at-board",
                )
                .with("param", "ref_at_board"));
            }
            let local = part_frame(&pl, coord::point(at, unit)?);
            let r = pl.fields.reference.get_or_insert_with(FieldPlace::default);
            r.at = Some(local);
        }
        w.put(placement_path(id, &o.reference), &pl, PLACEMENT_KIND);
        let mut entry = placement_json(&pl);
        entry["occurrence"] = json!(o.reference);
        entry["refdes"] = json!(o.refdes);
        if let Some(l) = legalised {
            entry["legalised"] = l;
        }
        if let Some(from) = moved_from {
            entry["moved_from"] = json!(from);
            let meets: Vec<String> = pl
                .constraints
                .iter()
                .filter(|c| !matches!(c, Constraint::Side { .. }))
                .map(constraint_text)
                .collect();
            moved.push(json!({
                "occurrence": o.reference,
                "refdes": o.refdes,
                "from": from,
                "to": pl.at,
                "message": format!(
                    "moved {} from {} to {} to meet {}",
                    o.label(),
                    mm_point(from),
                    mm_point(pl.at),
                    meets.join(" and ")
                ),
            }));
        }
        placed.push(entry);
    }
    Ok(Draft::Written(w, placed, moved))
}

/// A part stood at one of the legaliser's places: its designator moved
/// with it where it must, or kept at `on_board` where that was asked.
fn stand(pl: &mut Placement, (at, _, moved): &super::place::LegalSite, on_board: Option<[i64; 2]>) {
    pl.at = [at.x, at.y];
    if let Some(at) = on_board {
        let local = part_frame(pl, at);
        pl.fields
            .reference
            .get_or_insert_with(FieldPlace::default)
            .at = Some(local);
    } else if let Some(site) = moved {
        let r = pl.fields.reference.get_or_insert_with(FieldPlace::default);
        r.at = Some(site.ref_at);
        r.rotation_mdeg = Some(site.rotation_mdeg);
    }
}

/// `board unplace`: a placement's file removed. A placement whose
/// occurrence is gone is named by its occurrence reference.
pub fn unplace(
    session: &mut Session,
    board: &str,
    r: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let b = find(p, board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    let design = board_of(b)?.design.clone();
    let occurrence = match occ::occurrences(p, &design) {
        Ok((_, occs)) => match occ::resolve(&occs, &design, r) {
            Ok(o) => o.reference.clone(),
            Err(e) if e.code == Code::BoardRefAmbiguous => return Err(e),
            Err(_) => occ::local(&design, r),
        },
        Err(_) => occ::local(&design, r),
    };
    if !b.placements.contains_key(&occurrence) {
        return Err(
            Error::new(Code::NotFound, format!("{r} isn't placed on board {id}")).with("ref", r),
        );
    }
    let mut w = Writes::default();
    w.delete(placement_path(&id, &occurrence));
    let before = super::drc::before(session, &id);
    commit(session, &format!("board {id} unplace"), w)?;
    let b = &session.project().boards[&id];
    let mut v =
        json!({"board": format!("board/{id}"), "revision": b.revision, "unplaced": occurrence});
    v["drc"] = super::drc::delta(session, &id, before);
    Ok(v)
}

/// `board show`: the board's file and, per occurrence of its design with a
/// footprint, its placement or none; how many are unplaced, and the
/// placements whose occurrence is gone. Asked, its pads, pours, tracks
/// and vias.
pub fn show(
    p: &Project,
    board: &str,
    pads: bool,
    pours: bool,
    tracks: bool,
    vias: bool,
    only: &TrackFilter<'_>,
) -> Result<Value> {
    let b = find(p, board)?;
    let mut v = answer(p, &b.id);
    if tracks {
        let mut t = match only.at {
            None => tracks_json(b, None),
            Some(r) => tracks_json(b, Some(&pads_at(p, b, r)?)),
        };
        if let Some(n) = only.net {
            let design = board_of(b)?.design.clone();
            let local = super::route::nets_named(p, &design, &[n.to_owned()])?;
            keep_tracks(&mut t, |x| local.iter().any(|l| x["net"] == l.as_str()));
        }
        if let Some(r) = only.near {
            let boxes = near_boxes(p, b, r)?;
            keep_tracks(&mut t, |x| {
                let pts: Vec<ryu_board::geom::Point> = x["points"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|q| {
                        Some(ryu_board::geom::Point::new(q[0].as_i64()?, q[1].as_i64()?))
                    })
                    .collect();
                let one = pts.iter().map(|&p| (p, p));
                let legs = pts.windows(2).map(|w| (w[0], w[1]));
                one.chain(legs)
                    .any(|(a, z)| boxes.iter().any(|b| segment_meets(a, z, b)))
            });
        }
        v["tracks"] = t;
    } else if let Some(param) = only.given() {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--{param} filters --tracks: give both"),
        )
        .with("param", param));
    }
    if vias {
        v["vias"] = vias_json(b);
    }
    let Ok(file) = board_of(b) else {
        return Ok(v);
    };
    // Each net's name by its ID (#1587), when the design flattens.
    if let Ok(n) = super::route::nets(p, &file.design) {
        v["nets"] = json!(n.names());
    }
    if file.stackup.is_some() {
        let n = super::stackup::copper_count(&p.presets, file);
        v["layers"] = json!(
            (0..n)
                .map(|i| CopperLayer::at(i, n).short())
                .collect::<Vec<_>>()
        );
    }
    match occ::occurrences(p, &file.design) {
        Err(e) => v["design_error"] = json!(e),
        Ok((_, occs)) => {
            let mut unplaced = 0;
            let list: Vec<Value> = occs
                .iter()
                .filter(|o| o.footprint_ref.is_some())
                .map(|o| {
                    let placement = b
                        .placements
                        .get(&o.reference)
                        .and_then(|l| l.item.as_ref().ok());
                    if placement.is_none() {
                        unplaced += 1;
                    }
                    json!({
                        "reference": o.reference,
                        "refdes": o.refdes,
                        "value": o.value,
                        "footprint": o.footprint_ref,
                        "dnp": o.dnp,
                        "placement": placement.map(placement_json),
                    })
                })
                .collect();
            let orphans: Vec<&String> = b
                .placements
                .keys()
                .filter(|k| !occs.iter().any(|o| &o.reference == *k))
                .collect();
            v["occurrences"] = json!(list);
            v["unplaced"] = json!(unplaced);
            v["orphans"] = json!(orphans);
            // What can't be built, always; the pads when asked.
            match super::shapes::build(p, b) {
                Ok(s) => {
                    v["notices"] = notices(p, b, &s.notices);
                    if pads {
                        v["pads"] = super::shapes::pads_json(&s);
                    }
                    if pours {
                        v["pours"] = pours_json(&s, b);
                    }
                }
                Err(e) => v["shapes_error"] = json!(e),
            }
        }
    }
    Ok(v)
}

/// What `board show --tracks` keeps (ryueda 11.F, 15.E): tracks with an
/// end on a part's or pad's copper (`ref`), on a net (`net`, any form the
/// netlist reads), or with a leg touching a part's courtyard box or its
/// pads' copper boxes (`near`).
#[derive(Clone, Copy, Debug, Default)]
pub struct TrackFilter<'a> {
    pub at: Option<&'a str>,
    pub net: Option<&'a str>,
    pub near: Option<&'a str>,
}

impl TrackFilter<'_> {
    /// The first filter given, by its parameter's name.
    fn given(&self) -> Option<&'static str> {
        [("ref", self.at), ("net", self.net), ("near", self.near)]
            .into_iter()
            .find_map(|(k, v)| v.map(|_| k))
    }
}

/// Whether the segment `a`–`z` touches the closed box `r` (15.E's
/// review: `--near` judges a track's legs, not only its corners, so a
/// leg crossing a courtyard counts). An arc is judged by its chord.
fn segment_meets(
    a: ryu_board::geom::Point,
    z: ryu_board::geom::Point,
    r: &ryu_board::geom::Rect,
) -> bool {
    use ryu_board::geom::Point;
    if r.contains(a) || r.contains(z) {
        return true;
    }
    let side = |p: Point, q: Point, s: Point| -> i32 {
        let v = (q.x as i128 - p.x as i128) * (s.y as i128 - p.y as i128)
            - (q.y as i128 - p.y as i128) * (s.x as i128 - p.x as i128);
        v.signum() as i32
    };
    let within = |p: Point, q: Point, s: Point| {
        p.x.min(q.x) <= s.x && s.x <= p.x.max(q.x) && p.y.min(q.y) <= s.y && s.y <= p.y.max(q.y)
    };
    let crosses = |p: Point, q: Point, s: Point, t: Point| {
        let (d1, d2, d3, d4) = (side(s, t, p), side(s, t, q), side(p, q, s), side(p, q, t));
        (d1 * d2 < 0 && d3 * d4 < 0)
            || (d1 == 0 && within(s, t, p))
            || (d2 == 0 && within(s, t, q))
            || (d3 == 0 && within(p, q, s))
            || (d4 == 0 && within(p, q, t))
    };
    let c = [
        r.min,
        Point::new(r.max.x, r.min.y),
        r.max,
        Point::new(r.min.x, r.max.y),
    ];
    (0..4).any(|i| crosses(a, z, c[i], c[(i + 1) % 4]))
}

fn keep_tracks(t: &mut Value, keep: impl Fn(&Value) -> bool) {
    if let Some(a) = t.as_array_mut() {
        a.retain(|x| x.get("error").is_some() || keep(x));
    }
}

/// The boxes `--near` judges by: part `r`'s courtyard and its pads'
/// copper, `r` read as the board reads a part (`R1`, `main:R1`,
/// `breakout/r1`).
fn near_boxes(p: &Project, b: &BoardFiles, r: &str) -> Result<Vec<ryu_board::geom::Rect>> {
    let design = board_of(b)?.design.clone();
    let id = b.id.as_str();
    let full = match crate::refs::board_part(p, &design, id, r)? {
        Some(x) => x,
        None if r.starts_with(&format!("{id}:")) => r.to_owned(),
        None => format!("{id}:{r}"),
    };
    let s = super::shapes::build(p, b)?;
    let mut boxes: Vec<_> = s
        .courtyards
        .iter()
        .filter(|c| c.owner == full)
        .filter_map(|c| c.shape.bounds())
        .collect();
    boxes.extend(
        s.pads
            .iter()
            .filter(|pd| pd.reference.starts_with(&format!("{full}/")))
            .filter_map(|pd| pd.copper.bounds()),
    );
    if boxes.is_empty() {
        return Err(Error::new(
            Code::NotFound,
            format!(
                "board {id} has no placed part {r}; `ryueda board show {id} --pads` lists its pads"
            ),
        )
        .with("ref", r));
    }
    Ok(boxes)
}

/// The pads `board show --tracks --ref` names: a part's (`C4`) or one pad
/// (`C4/1`), each as its copper's bounds and the copper layers it is on.
pub struct PadsAt {
    n: usize,
    pads: Vec<(ryu_board::geom::Rect, Vec<usize>)>,
}

fn pads_at(p: &Project, b: &BoardFiles, r: &str) -> Result<PadsAt> {
    let file = board_of(b)?;
    let n = super::stackup::copper_count(&p.presets, file);
    let s = super::shapes::build(p, b)?;
    let full = if r.contains(':') {
        r.to_owned()
    } else {
        format!("{}:{r}", b.id)
    };
    let pads: Vec<_> = s
        .pads
        .iter()
        .filter(|pd| pd.reference == full || pd.reference.starts_with(&format!("{full}/")))
        .filter_map(|pd| {
            let mut layers = Vec::new();
            if pd.top {
                layers.push(0);
            }
            if pd.inner {
                layers.extend(1..n.saturating_sub(1));
            }
            if pd.bottom {
                layers.push(n - 1);
            }
            Some((pd.copper.bounds()?, layers))
        })
        .collect();
    if pads.is_empty() {
        return Err(Error::new(
            Code::NotFound,
            format!(
                "board {} has no part or pad {r}; `ryueda board show {} --pads` lists its pads",
                b.id, b.id
            ),
        )
        .with("ref", r));
    }
    Ok(PadsAt { n, pads })
}

/// A track's two ends: its points' first and last, or its path's start
/// and last edge's end.
fn track_ends(t: &Track) -> Option<[[i64; 2]; 2]> {
    if let (Some(a), Some(z)) = (t.points.first(), t.points.last()) {
        return Some([*a, *z]);
    }
    let c = t.path.as_ref()?;
    let z = match c.edges.last()? {
        Op::Line { to } | Op::Arc { to, .. } => *to,
    };
    Some([c.start, z])
}

/// A track's corner points, in order (a polyline's, or a path's start and
/// each edge's end), and its arcs: `{"edge": i, "mid": [x, y]}`, the arc
/// from `points[i]` to `points[i + 1]` through `mid`.
fn track_points(t: &Track) -> (Vec<[i64; 2]>, Vec<Value>) {
    let Some(c) = t.path.as_ref() else {
        return (t.points.clone(), Vec::new());
    };
    let mut points = vec![c.start];
    let mut arcs = Vec::new();
    for (i, e) in c.edges.iter().enumerate() {
        match e {
            Op::Line { to } => points.push(*to),
            Op::Arc { mid, to } => {
                arcs.push(json!({"edge": i, "mid": mid}));
                points.push(*to);
            }
        }
    }
    (points, arcs)
}

/// `board show --tracks`' list: each track's reference, net, layer,
/// width, points and ends; a track file that doesn't read, its error.
/// With `at`, only the tracks with an end on one of its pads' copper (by
/// the copper's bounds, on a layer the pad is on): what an agent deletes
/// before it re-routes a part (ryueda 11.F, round gate-kicad-1).
pub fn tracks_json(b: &BoardFiles, at: Option<&PadsAt>) -> Value {
    let id = &b.id;
    let on = |x: &Track| match at {
        None => true,
        Some(a) => {
            let Some(layer) = x.layer.index(a.n) else {
                return false;
            };
            track_ends(x).is_some_and(|ends| {
                ends.iter().any(|e| {
                    a.pads.iter().any(|(r, layers)| {
                        layers.contains(&layer)
                            && r.contains(ryu_board::geom::Point::new(e[0], e[1]))
                    })
                })
            })
        }
    };
    json!(
        b.tracks
            .iter()
            .filter(|(_, l)| at.is_none() || l.item.as_ref().is_ok_and(on))
            .map(|(t, l)| {
                let mut v = json!({"id": t, "reference": format!("{id}:track/{t}")});
                match &l.item {
                    Ok(x) => {
                        v["net"] = json!(x.net);
                        v["layer"] = json!(x.layer.name());
                        v["width_nm"] = json!(x.width_nm);
                        // ryueda 15.E (#1171): the corners themselves,
                        // in nm; a path's arcs by their mids beside them.
                        let (points, arcs) = track_points(x);
                        v["point_count"] = json!(points.len());
                        v["points"] = json!(points);
                        if !arcs.is_empty() {
                            v["arcs"] = json!(arcs);
                        }
                        if let Some(e) = track_ends(x) {
                            v["ends"] = json!(e);
                        }
                    }
                    Err(e) => v["error"] = json!(e),
                }
                v
            })
            .collect::<Vec<_>>()
    )
}

/// `board show --vias`' list: each via's reference, net, place, span
/// (its first and last copper layers), drill and diameter; a via file
/// that doesn't read, its error.
pub fn vias_json(b: &BoardFiles) -> Value {
    let id = &b.id;
    json!(
        b.vias
            .iter()
            .map(|(t, l)| {
                let mut v = json!({"id": t, "reference": format!("{id}:via/{t}")});
                match &l.item {
                    Ok(x) => {
                        v["net"] = json!(x.net);
                        v["at"] = json!(x.at);
                        v["from"] = json!(x.from.unwrap_or(CopperLayer::Top).name());
                        v["to"] = json!(x.to.unwrap_or(CopperLayer::Bottom).name());
                        v["drill_nm"] = json!(x.drill_nm);
                        v["diameter_nm"] = json!(x.diameter_nm);
                    }
                    Err(e) => v["error"] = json!(e),
                }
                v
            })
            .collect::<Vec<_>>()
    )
}

/// `board show --pours`' list: each fill's net, layer, priority,
/// regions, area, islands removed, thermals and resolved rules. The
/// area is a string: it can pass 2^53.
pub fn pours_json(s: &super::shapes::BoardShapes, b: &BoardFiles) -> Value {
    let id = &b.id;
    let names = super::stackup::names(s.n());
    let priority = |f: &crate::id::Id| {
        b.pours
            .get(f)
            .and_then(|l| l.item.as_ref().ok())
            .map_or(0, |p| p.priority)
    };
    json!(s
        .pours
        .iter()
        .map(|f| json!({"id": f.id, "reference": format!("{id}:pour/{}", f.id), "net": f.net,
            "layer": names[f.layer], "priority": priority(&f.id),
            "regions": (0..f.regions.len()).map(|k| format!("{id}:pour/{}#{k}", f.id)).collect::<Vec<_>>(),
            "area_nm2": (f.polygons.area2() / 2).to_string(),
            "islands_removed": f.islands_removed,
            "thermals": f.thermals.iter().map(|t| json!({"pad": t.pad, "spokes": t.kept})).collect::<Vec<_>>(),
            "rules": {"clearance_nm": f.rules.clearance, "min_width_nm": f.rules.min_width,
                      "thermal_gap_nm": f.rules.gap, "thermal_spoke_nm": f.rules.spoke}}))
        .collect::<Vec<_>>())
}

/// What `board render` draws over the layers (ryueda 7.E).
#[derive(Clone, Copy, Debug, Default)]
pub struct Marks {
    pub ratsnest: bool,
    pub findings: bool,
    /// Open comments' and assumptions' pins, numbered (ryueda 19.A).
    pub comments: bool,
}

type Point = ryu_board::geom::Point;

/// Where findings are, looked up together ([`Places::of`]): one pass over
/// the board's shapes, however many findings there are. A pass each cost
/// the scale board's scene 150 ms for its 1,000 findings (#2618).
pub(crate) struct Places<'a>(HashMap<&'a str, Option<ryu_board::geom::Rect>>);

/// A reference without its part after `#`.
fn whole_ref(r: &str) -> &str {
    r.split('#').next().unwrap_or(r)
}

#[cfg(test)]
thread_local! {
    /// How many passes over a board's shapes [`Places::of`] made here.
    pub(crate) static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<'a> Places<'a> {
    /// The places of whatever `refs` (each finding's) name in `s`.
    pub(crate) fn of(
        s: &super::shapes::BoardShapes,
        refs: impl IntoIterator<Item = &'a Vec<String>>,
    ) -> Places<'a> {
        let mut by: HashMap<&'a str, Option<ryu_board::geom::Rect>> = refs
            .into_iter()
            .flatten()
            .map(|r| (whole_ref(r), None))
            .collect();
        if by.is_empty() {
            return Places(by);
        }
        #[cfg(test)]
        PASSES.with(|n| n.set(n.get() + 1));
        let mut take = |owner: &str, shape: &ryu_board::shape::Shape| {
            if let Some(b) = by.get_mut(owner)
                && let Some(r) = shape.bounds()
            {
                *b = Some(b.map_or(r, |x| x.union(r)));
            }
        };
        for p in &s.pads {
            take(&p.reference, &p.copper);
        }
        for c in &s.courtyards {
            take(&c.owner, &c.shape);
        }
        for (owner, shape) in s.layers.values().flatten() {
            take(owner, shape);
        }
        Places(by)
    }

    /// Where a finding with `refs` is: the centre of the bounds of the
    /// shapes they name (pads, tracks, vias, holes, pours, courtyards by
    /// owner); none when they name no shape.
    pub(crate) fn at(&self, refs: &[String]) -> Option<Point> {
        let b = refs
            .iter()
            .filter_map(|r| self.0.get(whole_ref(r)).copied().flatten())
            .reduce(|a, b| a.union(b))?;
        Some(Point::new((b.min.x + b.max.x) / 2, (b.min.y + b.max.y) / 2))
    }
}

/// `--side`: top (the default) or bottom.
pub(crate) fn side_param(side: Option<&str>) -> Result<bool> {
    match side {
        None | Some("top") => Ok(false),
        Some("bottom") => Ok(true),
        Some(o) => Err(Error::new(
            Code::InvalidParam,
            format!("--side is top or bottom, not {o}"),
        )
        .with("param", "side")),
    }
}

/// A picture's format: png or svg (true).
pub(crate) fn svg_param(format: &str) -> Result<bool> {
    match format {
        "png" => Ok(false),
        "svg" => Ok(true),
        o => Err(Error::new(
            Code::InvalidParam,
            format!("{o} isn't a format: png or svg"),
        )
        .with("param", "format")),
    }
}

/// What `board render` is asked to draw, apart from the board.
pub struct RenderAsk<'a> {
    pub layers: &'a [String],
    pub side: Option<&'a str>,
    pub net: Option<&'a str>,
    pub window: Option<&'a [String; 4]>,
    pub size: Option<u32>,
    pub format: &'a str,
    pub marks: Marks,
    /// The working board marked against this Git revision (plan 14.B).
    pub compare: Option<&'a str>,
    /// `--frame`: the union of the board's default windows at the other
    /// revisions named (ryupdm 9.A); the view is its union with the
    /// drawn board's.
    pub frame: Option<ryu_board::geom::Rect>,
}

/// `board render --frame`'s window (ryupdm 9.A): the union of board
/// `id`'s default windows in `projects`. A project that hasn't the
/// board, or where it doesn't build, adds nothing: the picture of that
/// revision says why itself.
pub fn frame_window(projects: &[&Project], id: &crate::id::Id) -> Option<ryu_board::geom::Rect> {
    projects
        .iter()
        .filter_map(|p| {
            let b = p.boards.get(id)?;
            super::shapes::build(p, b).ok()
        })
        .map(|s| super::render::default_window(&s))
        .reduce(|a, b| a.union(b))
}

/// `board render`: the board's shapes (kept by the session) drawn.
pub fn render(
    session: &mut Session,
    board: &str,
    ask: &RenderAsk,
) -> Result<ryu_session::rpc::Answer> {
    let id = find(session.project(), board)?.id.clone();
    let shapes = session.board_shapes(&id)?;
    let check = if ask.marks.ratsnest || ask.marks.findings {
        Some(session.board_check(&id)?)
    } else {
        None
    };
    let Some(rev) = ask.compare else {
        return render_of(
            session.project(),
            &session.project().boards[&id],
            &shapes,
            check.as_deref(),
            ask,
            None,
        );
    };
    if ask.net.is_some() {
        return Err(Error::new(
            Code::InvalidParam,
            "--compare colours what changed; a highlighted --net would hide it: ask one or the other",
        )
        .with("param", "compare"));
    }
    let owners = session.board_scene_owners(&id)?;
    let against = super::scene::compared(session, &id, rev, &owners, !ask.layers.is_empty())?;
    let drawn = super::render::Compared {
        now: &owners,
        then: &against.then,
        compare: &against.compare,
        diff: against.diff,
    };
    let mut a = render_of(
        session.project(),
        &session.project().boards[&id],
        &shapes,
        check.as_deref(),
        ask,
        Some(&drawn),
    )?;
    let mut c =
        json!({"rev": against.rev, "commit": against.commit, "counts": against.compare.counts});
    if let Some(e) = &against.invalid {
        c["invalid"] = json!(e);
    }
    a.result["compare"] = c;
    Ok(a)
}

/// Each open comment's pins on board `id`, as `board render --comments`
/// marks them: by the comments' numbers, a reference's at the centre of
/// what it draws, an area's at its centre with its outline.
fn comment_pins(
    p: &Project,
    id: &crate::id::Id,
    shapes: &super::shapes::BoardShapes,
) -> Vec<super::render::Pinned> {
    let numbers = crate::comment::numbers(p);
    if numbers.is_empty() {
        return Vec::new();
    }
    let owners = crate::comment::Owners::of_shapes(id, shapes);
    let mut out = Vec::new();
    for (cid, l) in &p.comments {
        let (Ok(c), Some(n)) = (&l.item, numbers.get(cid)) else {
            continue;
        };
        for pin in &c.pins {
            let at = crate::comment::place(p, &owners, pin);
            if at["stands"] != true || at["board"] != id.as_str() {
                continue;
            }
            let Ok([[x0, y0], [x1, y1]]) =
                serde_json::from_value::<[[i64; 2]; 2]>(at["box"].clone())
            else {
                continue;
            };
            let (a, b) = (Point::new(x0, y0), Point::new(x1, y1));
            out.push(super::render::Pinned {
                at: Point::new(x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2),
                number: *n,
                assumption: c.kind == crate::comment::Type::Assumption,
                area: (at["area"] == true).then(|| ryu_board::geom::Rect::new(a, b)),
            });
        }
    }
    out
}

/// `board render`'s picture of `b`, a board of `p` (the working files or
/// a revision's), from its shapes; `check` is needed only for marks.
pub fn render_of(
    p: &Project,
    b: &BoardFiles,
    shapes: &super::shapes::BoardShapes,
    check: Option<&super::drc::BoardCheck>,
    ask: &RenderAsk,
    compare: Option<&super::render::Compared>,
) -> Result<ryu_session::rpc::Answer> {
    let unit = p.manifest.default_unit;
    let id = &b.id;
    let marks = ask.marks;
    let bottom = side_param(ask.side)?;
    let svg = svg_param(ask.format)?;
    let window = match ask.window {
        None => None,
        Some(w) => {
            let v: Vec<i64> = w
                .iter()
                .map(|x| coord::nm(&json!(x), unit))
                .collect::<Result<_>>()?;
            if v[2] <= v[0] || v[3] <= v[1] {
                return Err(Error::new(
                    Code::InvalidParam,
                    "--window is X0,Y0,X1,Y1 with X1 > X0 and Y1 > Y0",
                )
                .with("param", "window"));
            }
            Some(ryu_board::geom::Rect::new(
                ryu_board::geom::Point::new(v[0], v[1]),
                ryu_board::geom::Point::new(v[2], v[3]),
            ))
        }
    };
    let window = match (window, ask.frame) {
        (Some(_), Some(_)) => {
            return Err(Error::new(
                Code::InvalidParam,
                "--frame fits the board at several revisions and --window names the view itself: ask one or the other",
            )
            .with("param", "frame"));
        }
        (None, Some(f)) => Some(f.union(super::render::default_window(shapes))),
        (w, None) => w,
    };
    let (lines, points) = match check {
        Some(c) if marks.ratsnest || marks.findings => {
            let lines: Vec<(Point, Point)> = if marks.ratsnest {
                c.conn
                    .report
                    .opens
                    .iter()
                    .flat_map(|o| super::connect::connections(&c.conn, o))
                    .map(|x| (x.distance.a, x.distance.b))
                    .collect()
            } else {
                Vec::new()
            };
            let points: Vec<Point> = if marks.findings {
                let places = Places::of(shapes, c.findings.iter().map(|f| &f.refs));
                c.findings
                    .iter()
                    .filter_map(|f| places.at(&f.refs))
                    .collect()
            } else {
                Vec::new()
            };
            (lines, points)
        }
        _ => (Vec::new(), Vec::new()),
    };
    let pinned = if marks.comments {
        comment_pins(p, id, shapes)
    } else {
        Vec::new()
    };
    // A net by its ID or name, a rail by `rail:<name>` or `rail:<id>`, as
    // board commands take them (#1476). A text no net is passes through,
    // to be refused by name below; a name two nets share is refused
    // (net_ambiguous).
    let net: Option<String> = match (ask.net, board_of(b)) {
        (Some(t), Ok(file)) => match super::route::nets(p, &file.design) {
            Ok(n) => {
                Some(super::route::net_named(&n, &file.design, t)?.unwrap_or_else(|| t.to_owned()))
            }
            Err(_) => Some(t.to_owned()),
        },
        (t, _) => t.map(str::to_owned),
    };
    let ask = super::render::Ask {
        layers: ask.layers,
        bottom,
        net: net.as_deref(),
        window,
        size: ask.size.unwrap_or(super::render::DEFAULT_SIZE),
        svg,
        ratsnest: &lines,
        findings: &points,
        comments: &pinned,
        compare,
    };
    let (mut v, mime, bytes) = super::render::render(id.as_str(), shapes, &ask)?;
    v["notices"] = notices(p, b, &shapes.notices);
    v["revision"] = json!(b.revision);
    Ok(ryu_session::rpc::Answer::bytes(v, mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1946: a board point in a part's frame is where the part's own
    /// placement puts it back, at every quarter turn and between, on both
    /// sides.
    #[test]
    fn a_board_point_in_a_parts_frame_is_placed_back_where_it_was() {
        for bottom in [false, true] {
            for mdeg in [0, 90_000, 180_000, 270_000, 37_500] {
                let mut pl: Placement = serde_json::from_value(json!({
                    "at": [14_000_000, 10_000_000], "rotation_mdeg": mdeg,
                }))
                .unwrap();
                if bottom {
                    pl.side = PlacementSide::Bottom;
                }
                let p = [20_000_123, 14_999_877];
                let [x, y] = part_frame(&pl, p);
                let back =
                    crate::board::shapes::place_of(&pl).point(ryu_board::geom::Point::new(x, y));
                // A turn between quarters rounds to the nanometre twice.
                let slack = if mdeg % 90_000 == 0 { 0 } else { 2 };
                assert!(
                    (back.x - p[0]).abs() <= slack && (back.y - p[1]).abs() <= slack,
                    "{mdeg} bottom {bottom}: {back:?}"
                );
            }
        }
    }

    /// 15.E's review: `--near` judges a track's legs, so a straight leg
    /// through a courtyard with both ends outside it counts.
    #[test]
    fn a_leg_through_a_box_meets_it() {
        use ryu_board::geom::{Point, Rect};
        let r = Rect {
            min: Point::new(0, 0),
            max: Point::new(10, 10),
        };
        let p = Point::new;
        assert!(segment_meets(p(-5, 5), p(15, 5), &r), "straight through");
        assert!(segment_meets(p(-5, -5), p(15, 15), &r), "diagonal through");
        assert!(segment_meets(p(-5, 10), p(15, 10), &r), "along an edge");
        assert!(segment_meets(p(5, 5), p(5, 5), &r), "a point inside");
        assert!(!segment_meets(p(-5, 11), p(15, 11), &r), "just past");
        assert!(!segment_meets(p(-5, 4), p(4, -5), &r), "past a corner");
        assert!(segment_meets(p(-5, 5), p(5, -5), &r), "through the corner");
    }

    #[test]
    fn one_board_takes_the_only_board() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        assert_eq!(one_board(&p, None).unwrap(), id);
    }

    #[test]
    fn one_board_refuses_none_and_names_several() {
        let (_d, mut p, id) = crate::board::shapes::tests::placed();
        let mut second = p.boards[&id].clone();
        second.id = Id::parse("c", "board").unwrap();
        p.boards.insert(second.id.clone(), second);
        let e = one_board(&p, None).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert!(e.message.contains("b (B), c (B)"), "{}", e.message);
        assert_eq!(e.details["boards"], serde_json::json!(["b", "c"]));
        p.boards.clear();
        let e = one_board(&p, None).unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        assert!(e.message.contains("`ryueda board create`"), "{}", e.message);
    }

    /// The least value `schema` takes, following `$ref`s into `defs`.
    fn least(schema: &serde_json::Value, defs: &serde_json::Value) -> serde_json::Value {
        use serde_json::{Value, json};
        if let Some(r) = schema["$ref"].as_str() {
            let name = r.rsplit('/').next().unwrap_or_default();
            return least(&defs[name], defs);
        }
        if let Some(c) = schema.get("const") {
            return c.clone();
        }
        if let Some(e) = schema["enum"].as_array() {
            return e[0].clone();
        }
        for k in ["oneOf", "anyOf"] {
            if let Some(v) = schema[k].as_array() {
                let pick = v.iter().find(|x| x["type"] != "null").unwrap_or(&v[0]);
                return least(pick, defs);
            }
        }
        let ty = match &schema["type"] {
            Value::Array(t) => t
                .iter()
                .find(|x| *x != "null")
                .cloned()
                .unwrap_or(Value::Null),
            t => t.clone(),
        };
        match ty.as_str() {
            Some("string") => json!("x"),
            Some("integer" | "number") => json!(0),
            Some("boolean") => json!(false),
            Some("array") => {
                let n = schema["minItems"].as_u64().unwrap_or(0) as usize;
                Value::Array(vec![least(&schema["items"], defs); n])
            }
            Some("object") => {
                let mut o = serde_json::Map::new();
                for r in schema["required"].as_array().into_iter().flatten() {
                    let k = r.as_str().unwrap();
                    o.insert(k.into(), least(&schema["properties"][k], defs));
                }
                Value::Object(o)
            }
            _ => Value::Null,
        }
    }

    /// ryueda 15.D: every board request may leave its board out, and
    /// `fill` gives it the project's only board, so no handler meets an
    /// unfilled one.
    #[test]
    fn every_board_request_is_filled() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let mut filled = Vec::new();
        let mut bad = Vec::new();
        for (method, params) in crate::schema::PARAMS.iter() {
            if params["properties"].get("board").is_none() || !method.starts_with("board.") {
                continue;
            }
            let required: Vec<&str> = params["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r.as_str())
                .collect();
            if required.contains(&"board") {
                bad.push(format!("{method}: board is required"));
                continue;
            }
            let v = least(params, &params["$defs"]);
            let req = serde_json::json!({"method": method, "params": v});
            let mut req: crate::proto::Request = match serde_json::from_value(req.clone()) {
                Ok(r) => r,
                Err(e) => {
                    bad.push(format!("{method}: {e} ({req})"));
                    continue;
                }
            };
            fill(&mut req, &p).unwrap();
            match req.board_arg_mut() {
                Some(b) => assert_eq!(b.get(), id.as_str(), "{method}"),
                None => bad.push(format!("{method}: no board_arg_mut arm")),
            }
            filled.push(method.clone());
        }
        assert!(bad.is_empty(), "{bad:#?}");
        assert!(filled.len() >= 75, "{filled:?}");
    }

    #[test]
    fn a_named_board_is_used_as_given() {
        let (_d, mut p, id) = crate::board::shapes::tests::placed();
        let mut second = p.boards[&id].clone();
        second.id = Id::parse("c", "board").unwrap();
        p.boards.insert(second.id.clone(), second);
        assert_eq!(one_board(&p, Some("c")).unwrap().as_str(), "c");
        assert_eq!(one_board(&p, Some("b")).unwrap(), id);
        let e = one_board(&p, Some("nope")).unwrap_err();
        assert_eq!(e.code, Code::BoardNotFound, "{e:?}");
    }
}
