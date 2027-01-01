//! The route commands (design 732): tracks, vias and holes added, edited
//! and deleted. A point is `[x, y]` (lengths) or a pad's or via's
//! reference standing for its centre; the file holds the coordinates.

use super::cmd::{board_of, find};
use super::file::*;
use super::load::BoardFiles;
use super::shapes::BoardShapes;
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::server::check_revision;
use crate::session::Session;
use crate::units::Unit;
use crate::write::{Writes, commit, new_id};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

/// A field of an ask, absent when missing or null.
pub(crate) fn field<'a>(a: &'a Value, k: &str) -> Option<&'a Value> {
    a.get(k).filter(|v| !v.is_null())
}

/// The design's nets as boards name them: [`crate::netref`]'s index
/// (ryueda 18.B), its IDs local (less `<design>:`). A rail by its name
/// (`rail:GND`, `rail:+5V` or `GND`, any case) and a net by its own name
/// where no other net has it (ryueda 11.F: an imported project's rails
/// and nets have derived IDs).
pub type Nets = crate::netref::Index;

/// The design's nets as the board names them, made once a netlist
/// (ryueda 25.A): kept in the project's memo beside it.
pub fn nets(p: &Project, design: &Id) -> Result<Arc<Nets>> {
    if let Some(x) = p.memo.index(design) {
        return Ok(x);
    }
    let _s = crate::profile::stage("board.nets");
    // The project value's memo (ryueda 21.B): a write's flatten, once
    // (ryueda 21.D).
    let flat = crate::netlist::flattened(p, design)?;
    let x = Arc::new(crate::netref::Index::of(&flat));
    p.memo.put_index(design, Arc::clone(&x));
    Ok(x)
}

/// The net `text` names, as boards store it: `None` when it names none,
/// `net_ambiguous` when it names more than one.
pub fn net_named(nets: &Nets, _design: &Id, text: &str) -> Result<Option<String>> {
    Ok(nets.find(text)?.map(|n| n.local.clone()))
}

/// Each of `texts` read as `net_of` reads it, for commands that take a
/// list of nets (ryueda 18.B); none given, none read.
pub fn nets_named(p: &Project, design: &Id, texts: &[String]) -> Result<Vec<String>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let n = nets(p, design)?;
    net_list(&n, design, texts)
}

/// A board reference with its net read as `net_of` reads it (ryueda
/// 18.B): `net:<text>` and `<board>:net:<text>` name the net by its ID
/// after; any other reference is itself.
pub fn net_ref(p: &Project, design: &Id, board: &str, r: &str) -> Result<String> {
    Ok(net_refs(p, design, board, &[r])?.remove(0))
}

/// [`net_ref`] of each of `refs`, the design's nets read once, and only
/// when one of them names a net (#1757).
pub fn net_refs(p: &Project, design: &Id, board: &str, refs: &[&str]) -> Result<Vec<String>> {
    let mut nets_read: Option<Arc<Nets>> = None;
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        let (head, text) = if let Some(t) = r.strip_prefix("net:") {
            ("net:".to_owned(), t)
        } else if let Some(t) = r.strip_prefix(board).and_then(|x| x.strip_prefix(":net:")) {
            (format!("{board}:net:"), t)
        } else {
            // A component or pin in a form the board doesn't read, as
            // the board names it (ryueda 15.D).
            if let Some(x) = crate::refs::board_part(p, design, board, r)? {
                out.push(x);
                continue;
            }
            // Net text with no `net:` (`SDA`, `rail:3V3`, `breakout/sda`),
            // where it names no placed part.
            if !r.contains(':') || r.starts_with("rail:") || r.contains("/rail:") {
                let head = r.split('/').next().unwrap_or(r);
                let part = crate::netlist::flattened(p, design).is_ok_and(|nl| {
                    nl.occurrences
                        .iter()
                        .any(|o| o.refdes.as_deref() == Some(head))
                });
                if !part {
                    if nets_read.is_none() {
                        nets_read = Some(nets(p, design)?);
                    }
                    let n = nets_read.as_ref().expect("read above");
                    if let Some(id) = net_named(n, design, r)? {
                        let c = format!("net:{id}");
                        crate::refs::note(r, &c, None);
                        out.push(c);
                        continue;
                    }
                }
            }
            out.push((*r).to_owned());
            continue;
        };
        if nets_read.is_none() {
            nets_read = Some(nets(p, design)?);
        }
        let n = nets_read.as_ref().expect("read above");
        out.push(format!("{head}{}", net_of(n, design, text)?));
    }
    Ok(out)
}

/// The net `text` names: its ID (with or without the design's prefix),
/// else a rail's name after `rail:` or a net's own name, in any case.
pub fn net_of(nets: &Nets, design: &Id, text: &str) -> Result<String> {
    if let Some(id) = net_named(nets, design, text)? {
        return Ok(id);
    }
    Err(Error::new(
        Code::BoardNetNotFound,
        format!("design {design} has no net {text}; `ryueda netlist` lists its nets (a rail by its name, `rail:<name>` or `rail:<id>`) and `ryueda board show B --pads` each pad's"),
    )
    .with("net", text))
}

/// Each of `texts` read as `net_of` reads it, but a text that names no
/// net and holds commas is read as a list (#1706): `--net rail:gnd,SDA`
/// as two repeats. A whole text naming a net is that net, so a net whose
/// name holds a comma still works; a part of a list that names none is
/// refused by its own name.
pub fn net_list(nets: &Nets, design: &Id, texts: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for t in texts {
        if let Some(id) = net_named(nets, design, t)? {
            out.push(id);
            continue;
        }
        if !t.contains(',') {
            out.push(net_of(nets, design, t)?);
            continue;
        }
        for part in t.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match net_named(nets, design, part)? {
                Some(id) => out.push(id),
                None => {
                    return Err(Error::new(
                        Code::BoardNetNotFound,
                        format!("design {design} has no net {part} (in the list {t}); `ryueda netlist` lists its nets, and a net whose name holds a comma takes a --net of its own"),
                    )
                    .with("net", part));
                }
            }
        }
    }
    Ok(out)
}

fn layer_of(v: Option<&Value>, n: usize) -> Result<CopperLayer> {
    let text = v
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("a track needs --layer (top, in1 …, bottom)", "layer"))?;
    named_layer(text, n, "layer")
}

/// A copper layer the board has, by name.
pub(crate) fn named_layer(text: &str, n: usize, param: &str) -> Result<CopperLayer> {
    let list = super::load::layer_list(n);
    let layer = CopperLayer::parse(text)
        .ok_or_else(|| invalid(format!("--{param} is one of {list}, not {text}"), param))?;
    match layer.index(n) {
        Some(_) => Ok(layer),
        None => Err(Error::new(
            Code::BoardLayerNotFound,
            format!("the board has {n} copper layers and no {text}; they are {list}"),
        )
        .with("layer", text)),
    }
}

/// A length that must be positive.
pub(crate) fn positive(v: &Value, unit: Unit, param: &str) -> Result<i64> {
    let n = coord::nm(v, unit)?;
    if n <= 0 {
        return Err(invalid(format!("--{param} is a positive length"), param));
    }
    Ok(n)
}

/// `LAYER=SIZE` pairs (or an object of layer to size, as `--ops` gives
/// them) as pairs of text.
fn pairs_of(v: Option<&Value>) -> Result<Vec<String>> {
    match v {
        None => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("--diameter-on takes LAYER=SIZE", "diameter-on"))
            })
            .collect(),
        Some(Value::Object(o)) => Ok(o
            .iter()
            .map(|(l, v)| match v {
                Value::String(t) => format!("{l}={t}"),
                Value::Null => format!("{l}="),
                other => format!("{l}={other}"),
            })
            .collect()),
        Some(_) => Err(invalid(
            "diameter_on is LAYER=SIZE pairs or an object of layer to size",
            "diameter-on",
        )),
    }
}

/// `LAYER=SIZE` pairs into a via's per-layer diameters (ryueda 22.B); an
/// empty SIZE takes a layer's out (edit only).
fn diameters_on(
    pairs: &[String],
    unit: Unit,
    n: usize,
    into: &mut std::collections::BTreeMap<CopperLayer, i64>,
) -> Result<()> {
    for p in pairs {
        let (layer, size) = p.split_once('=').ok_or_else(|| {
            invalid(
                format!("--diameter-on takes LAYER=SIZE, not {p}"),
                "diameter-on",
            )
        })?;
        let l = named_layer(layer, n, "diameter-on")?;
        if size.is_empty() {
            into.remove(&l);
        } else {
            let v = match size.parse::<i64>() {
                Ok(nm) => Value::from(nm),
                Err(_) => Value::String(size.into()),
            };
            into.insert(l, positive(&v, unit, "diameter-on")?);
        }
    }
    Ok(())
}

/// `--unused`: keep, remove or remove_keep_ends (ryueda 22.B).
fn unused_of(v: Option<&str>) -> Result<Option<crate::footprint::Unused>> {
    v.map(|t| {
        crate::footprint::Unused::parse(t).ok_or_else(|| {
            invalid(
                format!("--unused is keep, remove or remove_keep_ends, not {t}"),
                "unused",
            )
        })
    })
    .transpose()
}

/// A via's per-layer diameters all on its span.
fn stack_on_span(v: &Via, n: usize) -> Result<()> {
    let Some((f, t)) = v.span(n) else {
        return Ok(());
    };
    if v.layers
        .keys()
        .any(|l| !l.index(n).is_some_and(|i| f <= i && i <= t))
    {
        return Err(invalid(
            "--diameter-on names a layer outside the via's span",
            "diameter-on",
        ));
    }
    Ok(())
}

/// Whether any ask names a point by reference: then the shapes are needed.
fn by_reference(asks: &[Value], key: &str) -> bool {
    asks.iter().any(|a| match field(a, key) {
        Some(Value::String(_)) => true,
        Some(Value::Array(l)) => l.iter().any(Value::is_string),
        _ => false,
    })
}

/// A point: `[x, y]` lengths, or a pad's (`R1/1`, `<board>:R1/1`) or
/// via's (`via/<id>`) reference standing for its centre.
fn point(
    v: &Value,
    unit: Unit,
    board: &Id,
    shapes: Option<&BoardShapes>,
    b: &BoardFiles,
) -> Result<[i64; 2]> {
    let Some(text) = v.as_str() else {
        return coord::point(v, unit);
    };
    let full = if text.contains(':') {
        text.to_owned()
    } else {
        format!("{board}:{text}")
    };
    if let Some(pd) = shapes.and_then(|s| s.pads.iter().find(|p| p.reference == full)) {
        return Ok([pd.at.x, pd.at.y]);
    }
    if let Some(vid) = full.strip_prefix(&format!("{board}:via/"))
        && let Ok(i) = Id::parse(vid, "via")
        && let Some(Ok(via)) = b.vias.get(&i).map(|l| l.item.as_ref())
    {
        return Ok(via.at);
    }
    Err(Error::new(
        Code::NotFound,
        format!("board {board} has no pad or via {text}; `ryueda board show {board} --pads` lists its pads"),
    )
    .with("point", text))
}

/// The findings before a write, if the board checks.
pub(crate) type Before = Option<super::drc::Found>;

/// The board a write names, checked against `expected`, and its findings
/// before the write.
pub(crate) fn start(
    session: &mut Session,
    board: &str,
    expected: Option<&str>,
) -> Result<(Id, Before)> {
    let b = find(session.project(), board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    let before = {
        let _s = crate::profile::stage("before");
        super::drc::now(session, &id)
    };
    Ok((id, before))
}

/// [`start`] for a write whose `before` only feeds its answer's delta:
/// none in a batch's op ([`super::drc::before`]). The route family's
/// certifications need the findings, and keep [`start`].
pub(crate) fn begin(
    session: &mut Session,
    board: &str,
    expected: Option<&str>,
) -> Result<(Id, Before)> {
    let b = find(session.project(), board)?;
    check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    let id = b.id.clone();
    let before = {
        let _s = crate::profile::stage("before");
        super::drc::before(session, &id)
    };
    Ok((id, before))
}

/// A write's answer: the board, its revision, what the write made and
/// what it did to the board's findings.
pub(crate) fn answer(session: &mut Session, id: &Id, made: Value, before: Before) -> Value {
    let mut v = made;
    v["board"] = json!(format!("board/{id}"));
    v["revision"] = json!(session.project().boards.get(id).map(|b| b.revision.clone()));
    v["drc"] = {
        let _s = crate::profile::stage("delta");
        super::drc::delta(session, id, before)
    };
    v
}

/// `board track add`: one track or several (all or nothing).
pub fn track_add(
    session: &mut Session,
    board: &str,
    asks: Vec<Value>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    if asks.is_empty() {
        return Err(invalid("give --net, --layer and --path, or --ops", "ops"));
    }
    let shapes: Option<Arc<BoardShapes>> = if by_reference(&asks, "path") {
        Some(session.board_shapes(&id)?)
    } else {
        None
    };
    // The rules the last check of this board resolved, which `begin` read;
    // resolved here only in a batch or for a board that doesn't check.
    let checked = if session.batching {
        None
    } else {
        session.board_check(&id).ok().map(|c| c.rules.resolved())
    };
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let rules = match checked {
        Some(r) => r,
        None => super::rules::of(p, b)?,
    };
    let nets = nets(p, &file.design)?;
    let mut taken: BTreeSet<String> = b.tracks.keys().map(ToString::to_string).collect();
    let mut w = Writes::default();
    let mut made = Vec::new();
    for (i, a) in asks.iter().enumerate() {
        let net = field(a, "net")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("track {i} needs a net"), "net"))?;
        let net = net_of(&nets, &file.design, net)?;
        let copper = super::stackup::copper_count(&p.presets, file);
        let layer = layer_of(field(a, "layer"), copper)?;
        let width = match field(a, "width") {
            None => {
                let l = layer.index(copper).unwrap_or(0);
                rules.track_width_on(Some(net.as_str()), l).value
            }
            Some(v) => positive(v, unit, "width")?,
        };
        // A path with arcs is a contour object (ryueda 8.A).
        let contour = match field(a, "path") {
            Some(c @ Value::Object(_)) => Some(super::cmd::contour_from(c, unit)?),
            _ => None,
        };
        let points = match &contour {
            Some(_) => Vec::new(),
            None => field(a, "path")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    invalid(
                        format!("track {i} needs a path of two or more points"),
                        "path",
                    )
                })?
                .iter()
                .map(|v| point(v, unit, &id, shapes.as_deref(), b))
                .collect::<Result<Vec<_>>>()?,
        };
        let tid = new_id(field(a, "id").and_then(Value::as_str), "track", |s| {
            taken.contains(s)
        })?;
        taken.insert(tid.to_string());
        let mut t = Track::straight(net, layer, width, points);
        t.path = contour;
        w.put(route_path(&id, TRACKS, &tid), &t, TRACK_KIND);
        made.push(json!({"id": tid, "reference": format!("{id}:track/{tid}"), "track": super::file::value(&t, TRACK_KIND)}));
    }
    drop(shapes);
    commit(session, &format!("board {id} track"), w)?;
    Ok(answer(session, &id, json!({"tracks": made}), before))
}

/// `board track edit`: the fields given replaced.
#[allow(clippy::too_many_arguments)]
pub fn track_edit(
    session: &mut Session,
    board: &str,
    track: &str,
    net: Option<&str>,
    layer: Option<&str>,
    width: Option<&str>,
    path: Option<&Value>,
    lock: Option<bool>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    let refs = path
        .and_then(Value::as_array)
        .is_some_and(|l| l.iter().any(Value::is_string));
    let shapes = if refs {
        Some(session.board_shapes(&id)?)
    } else {
        None
    };
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let tid = Id::parse(track, "track")?;
    let mut t = b
        .tracks
        .get(&tid)
        .ok_or_else(|| {
            Error::new(Code::NotFound, format!("board {id} has no track {track}"))
                .with("track", track)
        })?
        .item
        .clone()?;
    if let Some(n) = net {
        t.net = net_of(&*nets(p, &file.design)?, &file.design, n)?;
    }
    if let Some(l) = layer {
        t.layer = layer_of(
            Some(&json!(l)),
            super::stackup::copper_count(&p.presets, file),
        )?;
    }
    if let Some(wd) = width {
        t.width_nm = positive(&json!(wd), unit, "width")?;
    }
    match path {
        Some(Value::Array(list)) => {
            t.points = list
                .iter()
                .map(|v| point(v, unit, &id, shapes.as_deref(), b))
                .collect::<Result<_>>()?;
            t.path = None;
        }
        Some(c @ Value::Object(_)) => {
            t.path = Some(super::cmd::contour_from(c, unit)?);
            t.points = Vec::new();
        }
        Some(_) => {
            return Err(invalid(
                "a path is a list of points or a {start, edges} path",
                "path",
            ));
        }
        None => {}
    }
    if let Some(l) = lock {
        t.locked = l;
    }
    let mut w = Writes::default();
    w.put(route_path(&id, TRACKS, &tid), &t, TRACK_KIND);
    commit(session, &format!("board {id} track {tid}"), w)?;
    let made = json!({"tracks": [{"id": tid, "reference": format!("{id}:track/{tid}"), "track": super::file::value(&t, TRACK_KIND)}]});
    Ok(answer(session, &id, made, before))
}

/// Deletes routes of one folder by ID, all or nothing.
pub(crate) fn delete(
    session: &mut Session,
    board: &str,
    folder: &str,
    what: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    if ids.is_empty() {
        return Err(invalid(format!("name the {what}s to delete"), what));
    }
    let b = &session.project().boards[&id];
    let mut w = Writes::default();
    for text in ids {
        let rid = Id::parse(text, what)?;
        let held = match folder {
            TRACKS => b.tracks.contains_key(&rid),
            VIAS => b.vias.contains_key(&rid),
            KEEPOUTS => b.keepouts.contains_key(&rid),
            DRAWINGS => b.drawings.contains_key(&rid),
            super::file::POURS => b.pours.contains_key(&rid),
            crate::si::channel::CHANNELS => b.channels.contains_key(&rid),
            crate::board::document::DOCUMENTS => b.documents.contains_key(&rid),
            super::file::ROOMS => b.rooms.contains_key(&rid),
            _ => b.holes.contains_key(&rid),
        };
        if !held {
            // A room has its own code (ryueda 16.E).
            let code = if folder == super::file::ROOMS {
                Code::BoardRoomNotFound
            } else {
                Code::NotFound
            };
            return Err(Error::new(code, format!("board {id} has no {what} {text}"))
                .with(what, text.as_str()));
        }
        // A hole or keepout an envelope wrote is MCAD's until detached.
        let item = match folder {
            KEEPOUTS => b.keepouts[&rid]
                .item
                .as_ref()
                .ok()
                .and_then(|k| k.mcad.clone()),
            HOLES => b.holes[&rid]
                .item
                .as_ref()
                .ok()
                .and_then(|h| h.mcad.clone()),
            _ => None,
        };
        if let Some(m) = item {
            let file = board_of(b)?;
            return Err(super::envelope::owned(&id, file, &m.item));
        }
        w.delete(route_path(&id, folder, &rid));
    }
    commit(session, &format!("board {id} {what} delete"), w)?;
    Ok(answer(
        session,
        &id,
        json!({"deleted": ids.iter().map(|r| format!("{id}:{what}/{r}")).collect::<Vec<_>>()}),
        before,
    ))
}

pub fn track_delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    delete(session, board, TRACKS, "track", ids, expected)
}

/// `board via edit`: a via locked against shoves, or unlocked (ryueda
/// 8.A); its per-layer diameters and unused rule (ryueda 22.B).
#[allow(clippy::too_many_arguments)]
pub fn via_edit(
    session: &mut Session,
    board: &str,
    via: &str,
    net: Option<&str>,
    lock: Option<bool>,
    diameter_on: &[String],
    unused: Option<&str>,
    backdrill: Backdrilling,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    let shapes = match backdrill {
        Backdrilling::To { .. } => Some(session.board_shapes(&id)?),
        _ => None,
    };
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let n = super::stackup::copper_count(&p.presets, board_of(b)?);
    let vid = Id::parse(via, "via")?;
    let mut v = b
        .vias
        .get(&vid)
        .ok_or_else(|| {
            Error::new(Code::NotFound, format!("board {id} has no via {via}")).with("via", via)
        })?
        .item
        .clone()?;
    let unused = unused_of(unused)?;
    if net.is_none()
        && lock.is_none()
        && diameter_on.is_empty()
        && unused.is_none()
        && backdrill == Backdrilling::Keep
    {
        return Err(invalid(
            "give --net, --lock, --unlock, --diameter-on, --unused, --backdrill or --no-backdrill",
            "lock",
        ));
    }
    if let Some(n) = net {
        let file = board_of(b)?;
        v.net = net_of(&*nets(p, &file.design)?, &file.design, n)?;
    }
    if let Some(l) = lock {
        v.locked = l;
    }
    diameters_on(diameter_on, unit, n, &mut v.layers)?;
    if let Some(u) = unused {
        v.unused = u;
    }
    stack_on_span(&v, n)?;
    set_backdrill(&mut v, backdrill, shapes.as_deref(), b, unit, n, &vid)?;
    let mut w = Writes::default();
    w.put(route_path(&id, VIAS, &vid), &v, VIA_KIND);
    commit(session, &format!("board {id} via {vid}"), w)?;
    let made = json!({"vias": [{"id": vid, "reference": format!("{id}:via/{vid}"), "via": super::file::value(&v, VIA_KIND)}]});
    Ok(answer(session, &id, made, before))
}

/// What a via edit or add does to its back-drill (ryueda 16.F).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Backdrilling {
    /// Leaves it as it is (none on a new via).
    #[default]
    Keep,
    /// Takes it out.
    Remove,
    /// Drills to `layer` (the layer the barrel still reaches), `drill`
    /// its diameter when given.
    To { layer: String, drill: Option<Value> },
}

impl Backdrilling {
    pub fn of(layer: Option<&str>, drill: Option<&Value>, none: bool) -> Result<Backdrilling> {
        match (layer, none) {
            (Some(_), true) => Err(invalid(
                "give --backdrill or --no-backdrill, not both",
                "backdrill",
            )),
            (Some(l), false) => Ok(Backdrilling::To {
                layer: l.to_owned(),
                drill: drill.cloned(),
            }),
            (None, _) if drill.is_some() => Err(invalid(
                "--backdrill-drill needs --backdrill",
                "backdrill_drill",
            )),
            (None, true) => Ok(Backdrilling::Remove),
            (None, false) => Ok(Backdrilling::Keep),
        }
    }
}

/// `v`'s back-drill as `how` asks (ryueda 16.F): refused when it would
/// remove nothing of its span, or a layer its net meets it on (the net
/// would open there).
fn set_backdrill(
    v: &mut Via,
    how: Backdrilling,
    shapes: Option<&super::shapes::BoardShapes>,
    b: &BoardFiles,
    unit: crate::units::Unit,
    n: usize,
    vid: &Id,
) -> Result<()> {
    let (layer, drill) = match how {
        Backdrilling::Keep => return Ok(()),
        Backdrilling::Remove => {
            v.backdrill = None;
            return Ok(());
        }
        Backdrilling::To { layer, drill } => (layer, drill),
    };
    let from = named_layer(&layer, n, "backdrill")?;
    let drill_nm = drill
        .map(|d| positive(&d, unit, "backdrill_drill"))
        .transpose()?;
    v.backdrill = Some(super::file::Backdrill { from, drill_nm });
    let Some((a, z)) = v.backdrilled(n) else {
        return Err(invalid(
            format!("a back-drill to {layer} removes nothing of via {vid}'s span"),
            "backdrill",
        ));
    };
    if let Some(d) = drill_nm
        && d <= v.drill_nm
    {
        return Err(invalid(
            "--backdrill-drill is larger than the via's drill",
            "backdrill_drill",
        ));
    }
    let names = super::stackup::names(n);
    let at = ryu_board::geom::Point::new(v.at[0], v.at[1]);
    if let Some(s) = shapes {
        let pours = super::shapes::pour_outlines(s, b);
        for (l, name) in names.iter().enumerate().take(z + 1).skip(a) {
            if super::shapes::net_meets(s, &pours, &v.net, at, v.diameter_on(l, n), l) {
                return Err(invalid(
                    format!(
                        "a back-drill to {layer} removes {name}, where {} meets via {vid}",
                        v.net
                    ),
                    "backdrill",
                )
                .with("layer", name.as_str()));
            }
        }
    }
    Ok(())
}

pub fn via_delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    delete(session, board, VIAS, "via", ids, expected)
}

pub fn hole_delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    delete(session, board, HOLES, "hole", ids, expected)
}

/// `board via add`: one via or several (all or nothing).
pub fn via_add(
    session: &mut Session,
    board: &str,
    asks: Vec<Value>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    if asks.is_empty() {
        return Err(invalid("give --net and --at, or --ops", "ops"));
    }
    // ryueda 16.F: a back-drill is checked against the copper too.
    let shapes =
        if by_reference(&asks, "at") || asks.iter().any(|a| field(a, "backdrill").is_some()) {
            Some(session.board_shapes(&id)?)
        } else {
            None
        };
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let rules = super::rules::of(p, b)?;
    let nets = nets(p, &file.design)?;
    let mut taken: BTreeSet<String> = b.vias.keys().map(ToString::to_string).collect();
    let mut w = Writes::default();
    let mut made = Vec::new();
    for (i, a) in asks.iter().enumerate() {
        let net = field(a, "net")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("via {i} needs a net"), "net"))?;
        let net = net_of(&nets, &file.design, net)?;
        let at = point(
            field(a, "at").ok_or_else(|| invalid(format!("via {i} needs --at"), "at"))?,
            unit,
            &id,
            shapes.as_deref(),
            b,
        )?;
        // ryueda 16.F: a style's sizes and span where none is given.
        let style = super::routecmd::via_style_of(
            &rules,
            &net,
            field(a, "via_style").and_then(Value::as_str),
        )?;
        let (dflt, _) = rules.via_default(Some(net.as_str()));
        let drill = match field(a, "drill") {
            None => style.as_ref().map_or(dflt.drill_nm, |s| s.drill_nm),
            Some(v) => positive(v, unit, "drill")?,
        };
        let diameter = match field(a, "diameter") {
            None => style.as_ref().map_or(dflt.diameter_nm, |s| s.diameter_nm),
            Some(v) => positive(v, unit, "diameter")?,
        };
        let asked = field(a, "via_style").is_some();
        let vid = new_id(field(a, "id").and_then(Value::as_str), "via", |s| {
            taken.contains(s)
        })?;
        taken.insert(vid.to_string());
        let n = super::stackup::copper_count(&p.presets, file);
        let end = |param: &str| -> Result<Option<CopperLayer>> {
            field(a, param)
                .map(|v| {
                    let text = v.as_str().ok_or_else(|| {
                        invalid(format!("--{param} is a copper layer's name"), param)
                    })?;
                    named_layer(text, n, param)
                })
                .transpose()
        };
        let mut v = Via {
            backdrill: None,
            layers: Default::default(),
            unused: Default::default(),
            net,
            at,
            drill_nm: drill,
            diameter_nm: diameter,
            from: end("from")?,
            to: end("to")?,
            locked: false,
        };
        // An asked style's span where --from and --to aren't given.
        if let Some(s) = style.as_ref().filter(|_| asked) {
            let named = |l: &Option<String>| {
                l.as_deref()
                    .map(|t| named_layer(t, n, "via_style"))
                    .transpose()
            };
            if v.from.is_none() {
                v.from = named(&s.from)?;
            }
            if v.to.is_none() {
                v.to = named(&s.to)?;
            }
        }
        if v.span(n).is_none() {
            return Err(invalid("--from lies above --to", "from"));
        }
        // Its stack and unused rule (ryueda 22.B).
        diameters_on(&pairs_of(field(a, "diameter_on"))?, unit, n, &mut v.layers)?;
        if let Some(u) = unused_of(field(a, "unused").and_then(Value::as_str))? {
            v.unused = u;
        }
        stack_on_span(&v, n)?;
        let bd = Backdrilling::of(
            field(a, "backdrill").and_then(Value::as_str),
            field(a, "backdrill_drill").filter(|x| !x.is_null()),
            false,
        )?;
        set_backdrill(&mut v, bd, shapes.as_deref(), b, unit, n, &vid)?;
        w.put(route_path(&id, VIAS, &vid), &v, VIA_KIND);
        made.push(json!({"id": vid, "reference": format!("{id}:via/{vid}"), "via": super::file::value(&v, VIA_KIND)}));
    }
    drop(shapes);
    commit(session, &format!("board {id} via"), w)?;
    Ok(answer(session, &id, json!({"vias": made}), before))
}

/// `board hole add`: one hole or several (all or nothing).
pub fn hole_add(
    session: &mut Session,
    board: &str,
    asks: Vec<Value>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = begin(session, board, expected)?;
    if asks.is_empty() {
        return Err(invalid("give --at and --drill, or --ops", "ops"));
    }
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let nets = nets(p, &file.design)?;
    let mut taken: BTreeSet<String> = b.holes.keys().map(ToString::to_string).collect();
    let mut w = Writes::default();
    let mut made = Vec::new();
    for (i, a) in asks.iter().enumerate() {
        let at = coord::point(
            field(a, "at").ok_or_else(|| invalid(format!("hole {i} needs --at"), "at"))?,
            unit,
        )?;
        let drill = positive(
            field(a, "drill").ok_or_else(|| invalid(format!("hole {i} needs --drill"), "drill"))?,
            unit,
            "drill",
        )?;
        // #1383: plated, with a ring and perhaps a net.
        let plated = field(a, "plated").and_then(Value::as_bool).unwrap_or(false);
        let pad = field(a, "pad")
            .filter(|v| !v.is_null())
            .map(|v| positive(v, unit, "pad"))
            .transpose()?;
        let net = field(a, "net")
            .and_then(Value::as_str)
            .map(|n| net_of(&nets, &file.design, n))
            .transpose()?;
        match (plated, pad) {
            (true, None) => {
                return Err(invalid(
                    format!("hole {i} is plated: give --pad, its ring's diameter"),
                    "pad",
                ));
            }
            (false, Some(_)) => {
                return Err(invalid(
                    format!("hole {i}: --pad is a plated hole's (add --plated)"),
                    "pad",
                ));
            }
            (true, Some(d)) if d <= drill => {
                return Err(invalid(
                    format!("hole {i}'s --pad is wider than its --drill"),
                    "pad",
                ));
            }
            _ => {}
        }
        if net.is_some() && !plated {
            return Err(invalid(
                format!("hole {i}: --net is a plated hole's (add --plated)"),
                "net",
            ));
        }
        let unused = match field(a, "unused").and_then(Value::as_str) {
            None => crate::footprint::Unused::Keep,
            Some(text) => crate::footprint::Unused::parse(text).ok_or_else(|| {
                invalid(
                    format!("--unused is keep, remove or remove_keep_ends, not {text}"),
                    "unused",
                )
            })?,
        };
        if !unused.is_keep() && !plated {
            return Err(invalid(
                format!("hole {i}: --unused is a plated hole's (add --plated)"),
                "unused",
            ));
        }
        let tented = field(a, "tented").and_then(Value::as_bool).unwrap_or(false);
        if tented && !plated {
            return Err(invalid(
                format!("hole {i}: --tented is a plated hole's (add --plated)"),
                "tented",
            ));
        }
        let hid = new_id(field(a, "id").and_then(Value::as_str), "hole", |s| {
            taken.contains(s)
        })?;
        taken.insert(hid.to_string());
        let h = Hole {
            mcad: None,
            at,
            drill_nm: drill,
            plated,
            pad_nm: pad,
            net,
            unused,
            tented,
        };
        w.put(route_path(&id, HOLES, &hid), &h, HOLE_KIND);
        made.push(json!({"id": hid, "reference": format!("{id}:hole/{hid}"), "hole": super::file::value(&h, HOLE_KIND)}));
    }
    commit(session, &format!("board {id} hole"), w)?;
    Ok(answer(session, &id, json!({"holes": made}), before))
}

/// The asks a request carries: `ops`' list, else the one its fields make.
pub fn asks(ops: Option<Value>, one: Value) -> Result<Vec<Value>> {
    match ops {
        None => Ok(vec![one]),
        Some(Value::Array(l)) if !l.is_empty() => Ok(l),
        Some(_) => Err(invalid(
            "--ops is a JSON list of one or more objects",
            "ops",
        )),
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;

    fn nets() -> Nets {
        let rail = |s: &str| Some(Id::parse(s, "rail").unwrap());
        crate::netref::Index::from_nets(
            "ch7buwfeyl",
            [
                ("rail:i5wsvrhnoy", "+5V", rail("i5wsvrhnoy")),
                ("rail:vutgvrxr72", "GND", rail("vutgvrxr72")),
                ("j6qwo25f7w", "A0", None),
                ("s1/k2", "SDA", None),
                ("s2/k2", "SDA", None),
            ]
            .map(|(id, name, r)| (format!("ch7buwfeyl:{id}"), name.to_owned(), r)),
        )
    }

    /// A board's nets read twice flatten the design once (ryueda 21.D:
    /// `board.nets` was 74-87 ms of a scale-board write, twice in a route).
    #[test]
    fn the_nets_read_twice_flatten_once() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let design = super::board_of(&p.boards[&id]).unwrap().design.clone();
        let count = || crate::netlist::FLATTENS.with(|c| c.get());
        let before = count();
        super::nets(&p, &design).unwrap();
        let once = count();
        super::nets(&p, &design).unwrap();
        assert!(
            once - before <= 1,
            "{} flattens for one read",
            once - before
        );
        assert_eq!(count(), once, "the second read flattened again");
    }

    #[test]
    fn a_net_is_named_by_its_id_a_rail_by_its_name() {
        // gate-kicad-1: `--net rail:+5V` and `rail:GND` were refused.
        let d = Id::parse("ch7buwfeyl", "design").unwrap();
        let n = nets();
        assert_eq!(
            net_of(&n, &d, "rail:i5wsvrhnoy").unwrap(),
            "rail:i5wsvrhnoy"
        );
        assert_eq!(net_of(&n, &d, "rail:+5V").unwrap(), "rail:i5wsvrhnoy");
        assert_eq!(net_of(&n, &d, "rail:gnd").unwrap(), "rail:vutgvrxr72");
        assert_eq!(
            net_of(&n, &d, "ch7buwfeyl:rail:GND").unwrap(),
            "rail:vutgvrxr72"
        );
        assert_eq!(net_of(&n, &d, "a0").unwrap(), "j6qwo25f7w");
        // A rail by its bare name too (ryueda 18.B); a net's name isn't
        // a rail's.
        assert_eq!(net_of(&n, &d, "GND").unwrap(), "rail:vutgvrxr72");
        assert!(net_of(&n, &d, "rail:A0").is_err());
    }

    /// #1706: a list's text that names no net is read as nets by commas;
    /// a whole text naming a net is that net; a missing part is named.
    #[test]
    fn a_net_list_reads_commas() {
        let d = Id::parse("ch7buwfeyl", "design").unwrap();
        let n = nets();
        assert_eq!(
            net_list(&n, &d, &["a0,rail:gnd".into()]).unwrap(),
            [
                net_of(&n, &d, "a0").unwrap(),
                net_of(&n, &d, "rail:gnd").unwrap()
            ]
        );
        assert_eq!(
            net_list(&n, &d, &["a0".into(), "rail:gnd".into()]).unwrap(),
            net_list(&n, &d, &["a0, rail:gnd".into()]).unwrap()
        );
        let e = net_list(&n, &d, &["a0,nope".into()]).unwrap_err();
        assert_eq!(e.code, Code::BoardNetNotFound);
        assert_eq!(e.details["net"], "nope");
        assert!(e.message.contains("--net"), "{}", e.message);
    }

    #[test]
    fn a_name_two_nets_share_is_refused_by_name() {
        let d = Id::parse("ch7buwfeyl", "design").unwrap();
        let e = net_of(&nets(), &d, "SDA").unwrap_err();
        assert_eq!(e.code, Code::NetAmbiguous);
        assert_eq!(e.details["nets"].as_array().unwrap().len(), 2);
        assert_eq!(net_of(&nets(), &d, "s1/k2").unwrap(), "s1/k2");
        // As `board render --net` takes it: unknown is None (its own
        // refusal follows), a shared name refused (review of PR #1598).
        assert_eq!(net_named(&nets(), &d, "nope").unwrap(), None);
        assert_eq!(
            net_named(&nets(), &d, "SDA").unwrap_err().code,
            Code::NetAmbiguous
        );
        assert_eq!(
            net_named(&nets(), &d, "rail:gnd").unwrap().as_deref(),
            Some("rail:vutgvrxr72")
        );
    }
}
