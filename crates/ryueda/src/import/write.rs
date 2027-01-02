//! The writer: an import model into ryueda's files. Library items take
//! stage 0's readable IDs (an equal item already held is reused, a
//! different one takes the next free `-n`); design and board objects take
//! IDs derived from the import's name and their source identity
//! ([`super::ident`]). The plan is judged by the caller as one write
//! ([`crate::write::commit_with`]), its STEP models as blobs.

use super::ident::derived;
use super::model::{self, Import, Key, Note, To};
use super::record::Options;
use super::record::TextFate;
use crate::conn::{self, Node};
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::footprint::{self, Model, StepModel};
use crate::id::Id;
use crate::kicad::import::{MODELS_LINE, Stored, store_model};
use crate::libcomp::{self, LibRef, Use};
use crate::library::{self, Library, ObjKind};
use crate::name;
use crate::project::{Project, SELF};
use crate::session::Session;
use crate::source::join;
use crate::symbol;
use crate::write::Writes;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What an import writes, and what it called everything.
#[derive(Clone, Debug, Default)]
pub struct Planned {
    pub writes: Writes,
    /// STEP models: written first, judged with the writes.
    pub blobs: Vec<(String, Arc<[u8]>)>,
    /// Library items' IDs by their model keys.
    pub symbols: BTreeMap<String, Id>,
    pub footprints: BTreeMap<String, Id>,
    pub components: BTreeMap<String, Id>,
    /// Design and board objects' IDs by their model keys.
    pub objects: BTreeMap<Key, Id>,
    /// Library items by kind: added, reused unchanged.
    pub tally: BTreeMap<&'static str, (Vec<String>, usize)>,
    pub models: (Vec<String>, usize),
    pub notes: Vec<Note>,
    /// The planned drawings in the outlines of their own nets' pours,
    /// till `import::areas::add_nothing` judges them.
    pub(crate) in_pours: Vec<super::areas::InPour>,
    /// Library files an item was drawn differently from, and so is
    /// written beside under another name.
    beside: Vec<String>,
    /// The planned copper texts whose outline here isn't the source's, and
    /// what `import::areas::clear_texts` made of each.
    pub(crate) texts: Vec<super::areas::Text>,
}

/// The ID of a design or board object.
pub fn id_of(name: &Id, key: &Key) -> Id {
    derived(name.as_str(), key.kind, &key.key)
}

/// An occurrence as a board names it, from its instances' and component's
/// keys.
pub(super) fn occ_ref(name: &Id, path: &[Key]) -> String {
    path.iter()
        .map(|k| id_of(name, k).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// The design's ID: the one asked for (`--design`), else derived.
pub fn design_id(name: &Id, design: &str, opts: &Options) -> Result<Id> {
    match &opts.design {
        Some(d) => Id::parse(d, "design"),
        None => Ok(id_of(name, &Key::new("design", design))),
    }
}

/// The `n`th board's ID: the first the one asked for (`--board`), else
/// derived.
pub fn board_id(name: &Id, key: &Key, n: usize, opts: &Options) -> Result<Id> {
    match (&opts.board, n) {
        (Some(b), 0) => Id::parse(b, "board"),
        _ => Ok(id_of(name, key)),
    }
}

/// The plan of `m` imported as `name` into project `p`'s own library and
/// designs. Nothing is judged here: the caller commits the plan.
pub fn plan(session: &Session, name: &Id, m: &Import, opts: &Options) -> Result<Planned> {
    plan_over(session, name, m, opts, &Writes::default())
}

/// The deletions that make a project's baseline for an import (ryueda
/// 11.B): every path its record says it owns, `.gitattributes` aside
/// (planned again as the first import planned it).
pub fn baseline(rec: &super::record::Record) -> Writes {
    let mut w = Writes::default();
    for p in rec.written.keys() {
        if p != crate::project::ATTRIBUTES {
            w.delete(p.clone());
        }
    }
    w
}

/// [`plan`] over the project with `base` applied first (an update's or a
/// check's baseline): `out.writes` starts as `base`, so every proposed
/// project the planner judges is the baseline and what it planned, and
/// library reuse, rails and classes joined by name and taken IDs are
/// judged as at the first import.
pub fn plan_over(
    session: &Session,
    name: &Id,
    m: &Import,
    opts: &Options,
    base: &Writes,
) -> Result<Planned> {
    let base_project;
    let p = if base.0.is_empty() {
        session.project()
    } else {
        base_project = crate::write::proposed(session, base)?;
        &base_project
    };
    let lib = p.library(SELF)?;
    let mut out = Planned {
        writes: base.clone(),
        ..Planned::default()
    };
    {
        let _s = crate::profile::stage("import.plan.library");
        plan_library(lib, m, &mut out)?;
    }
    if let Some(d) = &m.design {
        {
            let _s = crate::profile::stage("import.plan.design");
            plan_design(
                p,
                session.project(),
                name,
                d,
                &m.footprint_names,
                opts,
                &mut out,
            )?;
        }
        {
            let _s = crate::profile::stage("import.plan.layouts");
            plan_layouts(session, name, d, opts, &mut out)?;
        }
        if !m.boards.is_empty() {
            let _s = crate::profile::stage("import.plan.boards");
            plan_boards(session, name, d, m, opts, &mut out)?;
            super::areas::clear_texts(session, &mut out)?;
            super::areas::add_nothing(session, &mut out)?;
        }
    }
    Ok(out)
}

/// The deletions that make a first import's baseline (#2954): every file in
/// the folders and at the paths this import writes, as [`baseline`] has a
/// record's. An import stopped before its record (#2933) left them, unless
/// [`resumed`] finds otherwise. A rail or class is among them only as this
/// import writes it: any other is joined by name. Empty where nothing of
/// the import's is there.
pub fn own(session: &Session, name: &Id, m: &Import, opts: &Options) -> Result<Writes> {
    use crate::board::{file as bf, preset};
    let files = session.files();
    let mut w = Writes::default();
    let mut folder = |dir: String| {
        let dir = format!("{dir}/");
        for (p, _) in files.range(dir.clone()..) {
            if !p.starts_with(&dir) {
                break;
            }
            w.delete(p.clone());
        }
    };
    let Some(d) = &m.design else {
        return Ok(w);
    };
    for k in d.blocks.keys() {
        folder(join(conn::BLOCKS, id_of(name, k).as_str()));
    }
    let mut singles = vec![crate::design::top_path(
        conn::DESIGNS,
        &design_id(name, &d.name, opts)?,
    )];
    for (n, k) in m.boards.keys().enumerate() {
        folder(bf::board_dir(&board_id(name, k, n, opts)?));
        singles.push(join(
            preset::PRESETS,
            &format!("{}.json", preset_name(name, n)),
        ));
    }
    singles.extend((d.harnesses.keys()).map(|k| harness_path(&id_of(name, k))));
    for p in singles {
        if files.contains_key(&p) {
            w.delete(p);
        }
    }
    let mut fresh = Writes::default();
    for r in &d.rails {
        let id = id_of(name, &rail_key(r));
        let path = crate::design::top_path(conn::RAILS, &id);
        fresh.put(path, &rail(r), conn::RAIL_KIND);
    }
    for (c, description) in &d.classes {
        let id = id_of(name, &class_key(c));
        let path = crate::design::top_path(conn::CLASSES, &id);
        fresh.put(path, &class(c, description), conn::CLASS_KIND);
    }
    for (p, t) in fresh.0 {
        if (files.get(&p)).is_some_and(|now| t.is_some_and(|t| now[..] == *t.as_bytes())) {
            w.delete(p);
        }
    }
    Ok(w)
}

/// A plan over [`own`] held to the files there, once nothing more is to be
/// added to it: how many of its files are there byte for byte as it writes
/// them, its deletions dropped. Otherwise every file there that it would
/// write differently, or not at all.
pub fn resumed(
    session: &Session,
    out: &mut Planned,
) -> std::result::Result<usize, BTreeSet<String>> {
    let files = session.files();
    let mut same = 0;
    let mut differ: BTreeSet<String> = BTreeSet::new();
    for (path, text) in final_state(&out.writes) {
        match (files.get(&path), text) {
            (None, _) => {}
            (Some(now), Some(t)) if now[..] == *t.as_bytes() => same += 1,
            (Some(_), _) => {
                differ.insert(path);
            }
        }
    }
    for (path, bytes) in &out.blobs {
        if files.get(path).is_some_and(|now| now[..] != **bytes) {
            differ.insert(path.clone());
        }
    }
    if !differ.is_empty() {
        return Err(differ);
    }
    out.writes.0.retain(|(_, t)| t.is_some());
    Ok(same)
}

/// [`own`]'s paths with the library files `out` was written beside: where
/// one of those was edited after the import stopped, a plan over these
/// finds that file differing alone, not everything that names it.
pub fn with_library(own: &Writes, out: &Planned) -> Option<Writes> {
    if out.beside.is_empty() {
        return None;
    }
    let mut w = own.clone();
    for p in &out.beside {
        w.delete(p.clone());
    }
    Some(w)
}

/// What a first import is refused with where `differ` aren't its own: as
/// [`plan`] refuses it, where that names one of them, every one in `files`.
pub fn not_own(
    session: &Session,
    name: &Id,
    m: &Import,
    opts: &Options,
    differ: BTreeSet<String>,
) -> Error {
    let plain = plan(session, name, m, opts).err().filter(|e| {
        let of = |k: &str| e.details.get(k).and_then(|x| x.as_str());
        let path = match of("path") {
            Some(p) => p.to_owned(),
            // A preset's.
            None => join(
                crate::board::preset::PRESETS,
                &format!("{}.json", of("id").unwrap_or_default()),
            ),
        };
        e.code == Code::ImportIdTaken && differ.contains(&path)
    });
    let e = plain.unwrap_or_else(|| {
        let path = differ.first().expect("one differs");
        Error::new(
            Code::ImportIdTaken,
            format!("{path} exists and isn't as this import writes it"),
        )
        .with("path", path)
    });
    e.with("files", differ.into_iter().collect::<Vec<_>>())
}

fn rail_key(name: &str) -> Key {
    Key::new("rail", name.to_owned())
}

/// A rail as an import writes it.
fn rail(name: &str) -> conn::Rail {
    conn::Rail {
        name: name.to_owned(),
        class: None,
        voltage: None,
        current: None,
        impedance: None,
        tags: BTreeSet::new(),
    }
}

fn class_key(name: &str) -> Key {
    Key::new("class", name.to_owned())
}

fn class(name: &str, description: &str) -> conn::Class {
    conn::Class {
        name: name.to_owned(),
        description: description.to_owned(),
    }
}

fn harness_path(id: &Id) -> String {
    format!("library/{}/{id}.json", crate::harness::FOLDER)
}

/// The `n`th board's preset's name.
fn preset_name(name: &Id, n: usize) -> String {
    if n == 0 {
        name.to_string()
    } else {
        format!("{name}-{}", n + 1)
    }
}

/// A plan's writes folded to the last per path (`None` deletes).
pub fn final_state(w: &Writes) -> BTreeMap<String, Option<String>> {
    w.0.iter().cloned().collect()
}

/// Each drawn block laid out: over a seed of the source's places
/// (`Layout::Keep`), else from nothing; parts the seed can't keep noted.
fn plan_layouts(
    session: &Session,
    name: &Id,
    d: &model::Design,
    opts: &Options,
    out: &mut Planned,
) -> Result<()> {
    use super::record::Layout;
    use crate::schem::{layout_path, layout_text};
    let drawn: Vec<(&Key, &model::Block)> = d
        .blocks
        .iter()
        .filter(|(_, b)| b.drawing.is_some())
        .collect();
    if drawn.is_empty() {
        return Ok(());
    }
    let after = crate::write::proposed_with(session, &out.writes, &out.blobs)?;
    if opts.layout == Layout::Keep {
        for (bk, b) in &drawn {
            let bid = id_of(name, bk);
            let Some(bf) = after.conn.blocks.get(&bid) else {
                continue;
            };
            let _s = crate::profile::stage("import.layouts.seed");
            let built = crate::schem::build(&after, bf)?;
            let units: BTreeMap<String, u32> = built
                .input
                .parts
                .iter()
                .filter_map(|p| {
                    let (c, u) = p.key.split_once(':')?;
                    Some((c.to_owned(), u.parse().ok()?))
                })
                .collect();
            let keys: BTreeMap<(Key, Option<u32>), String> = b
                .drawing
                .as_ref()
                .map(|dr| {
                    dr.parts
                        .keys()
                        .map(|(k, u)| {
                            let id = id_of(name, k).to_string();
                            let multi = units.contains_key(&id);
                            let key = match u {
                                Some(u) if multi => format!("{id}:{u}"),
                                _ => id,
                            };
                            ((k.clone(), *u), key)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let drawing = b.drawing.as_ref().expect("drawn");
            let (seed, left, _snapped) = super::seed::layout(&built.input, drawing, &keys);
            // The parts by designator: their keys are IDs the import has
            // just made up (#2150).
            let named: BTreeMap<&str, &str> = built
                .input
                .parts
                .iter()
                .map(|p| (p.key.as_str(), p.refdes.as_str()))
                .collect();
            for x in left {
                let rule = x.rule;
                let refdes = |w: &str| {
                    // `<key>`, `<key>.<field>` or `<key>'s`.
                    let (k, end) = w.split_at(w.find(['.', '\'']).unwrap_or(w.len()));
                    named.get(k).map_or(w.to_owned(), |r| format!("{r}{end}"))
                };
                let why = x.why.split(' ').map(refdes).collect::<Vec<_>>().join(" ");
                let parts: Vec<String> = x
                    .refs
                    .iter()
                    .filter(|r| named.contains_key(r.as_str()))
                    .map(|r| refdes(r))
                    .collect();
                let refdes = refdes(&x.part);
                out.notes.push(
                    Note::warning(
                        Code::ImportPartMoved,
                        &b.name,
                        &refdes,
                        &format!(
                            "where the source drew it breaks the schematic's hard rule {rule} here ({why}): placed by the formatter"
                        ),
                    )
                    .with("block", bid.as_str())
                    .with("rule", rule)
                    .with("parts", parts),
                );
            }
            out.writes
                .0
                .push((layout_path(&bid), Some(layout_text(&seed))));
        }
    }
    // The seeds are written as they are, never laid out here (the owner's
    // choice, ryueda 11.B): a seed is a stale layout, laid out over when a
    // sheet is first shown (`ryueda layout`) or edited (`keep_current`), as
    // any block's. lpddr4-test-board's largest sheet took 137 s to lay
    // out; its import without them takes about 5 s. `--layout fresh`
    // writes no layout: the blocks are never laid out until shown.
    Ok(())
}

/// The boards: each its preset, board file, rules, placements and
/// routes, nets named as `board::occ` names them in the design as
/// written.
fn plan_boards(
    session: &Session,
    name: &Id,
    d: &model::Design,
    m: &Import,
    opts: &Options,
    out: &mut Planned,
) -> Result<()> {
    use crate::board::file::{self as bf, Board};
    use crate::board::{preset, rules::RulesFile};
    let design = design_id(name, &d.name, opts)?;
    let after = crate::write::proposed_with(session, &out.writes, &out.blobs)?;
    let (_, occs) = crate::board::occ::occurrences(&after, &design)?;
    let by_ref: BTreeMap<&str, &crate::board::occ::Occ> =
        occs.iter().map(|o| (o.reference.as_str(), o)).collect();
    let occ_ref = |path: &[Key]| occ_ref(name, path);
    let rail_ids: BTreeMap<String, Id> = after
        .conn
        .rails
        .iter()
        .filter_map(|(id, l)| Some((l.item.as_ref().ok()?.name.clone(), id.clone())))
        .collect();
    let net_of = |r: &model::NetRef| -> Option<String> {
        match r {
            model::NetRef::Pad(path, pad) => {
                by_ref.get(occ_ref(path).as_str())?.nets.get(pad).cloned()
            }
            model::NetRef::Rail(n) => Some(format!("rail:{}", rail_ids.get(n)?)),
        }
    };
    let class_ids: BTreeMap<String, Id> = after
        .conn
        .classes
        .iter()
        .filter_map(|(id, l)| Some((l.item.as_ref().ok()?.name.clone(), id.clone())))
        .collect();
    for (n, (bk, b)) in m.boards.iter().enumerate() {
        let bid = board_id(name, bk, n, opts)?;
        out.objects.insert(bk.clone(), bid.clone());
        // Taken when its board file is there: a folder holding only files
        // an update kept as ours (a track whose source changed key, as
        // Altium's content-keyed tracks do) is still this import's board.
        if after.boards.get(&bid).is_some_and(|b| b.board.item.is_ok()) {
            return Err(taken(&bid, bk, &bf::board_path(&bid)));
        }
        let preset_name = preset_name(name, n);
        let preset_id = Id::parse(&preset_name, "preset")?;
        if after.presets.contains_key(&preset_id) || preset::by_name(&preset_name).is_some() {
            return Err(Error::new(
                Code::ImportIdTaken,
                format!("the project has a preset {preset_name} already"),
            )
            .with("id", &preset_name)
            .with("kind", "preset")
            .with("key", &bk.key));
        }
        let mut pr = b.preset.clone();
        pr.name = std::borrow::Cow::Owned(preset_name.clone());
        out.writes.put(
            join(preset::PRESETS, &format!("{preset_name}.json")),
            &pr,
            preset::KIND,
        );
        out.writes.put(
            bf::board_path(&bid),
            &Board {
                mcad: None,
                name: b.name.clone(),
                design: design.clone(),
                preset: preset_name.clone(),
                outline: b.outline.clone(),
                cutouts: b.cutouts.clone(),
                stackup: b.stackup.clone(),
                // Set as it is written (`write::commit`), never recorded.
                outlined_texts: false,
            },
            bf::BOARD_KIND,
        );
        let rooms: BTreeMap<&str, Id> = b
            .rooms
            .keys()
            .map(|k| (k.key.as_str(), id_of(name, k)))
            .collect();
        let mut rules = RulesFile {
            defaults: b.rules.clone(),
            classes: b
                .class_rules
                .iter()
                .filter_map(|(c, r)| Some((class_ids.get(c)?.clone(), r.clone())))
                .collect(),
            scoped: b
                .scoped
                .iter()
                .filter_map(|(id, x)| {
                    let mut rule = x.rule.clone();
                    let nets: BTreeMap<&str, String> = x
                        .nets
                        .iter()
                        .map(|(n, r)| Some((n.as_str(), net_of(r)?)))
                        .collect::<Option<_>>()?;
                    let ok = named_ids(&mut rule.scope, &nets, &class_ids, &rooms)
                        && rule
                            .scope2
                            .as_mut()
                            .is_none_or(|q| named_ids(q, &nets, &class_ids, &rooms));
                    if !ok {
                        return None;
                    }
                    Some((Id::parse(id, "rule").ok()?, rule))
                })
                .collect(),
            severity: b.severity.clone(),
            part_classes: b
                .part_classes
                .iter()
                .filter_map(|(id, q)| Some((Id::parse(id, "part class").ok()?, q.clone())))
                .collect(),
            match_groups: b
                .match_groups
                .iter()
                .filter_map(|(id, g)| {
                    let of =
                        |v: &[model::NetRef]| v.iter().map(&net_of).collect::<Option<Vec<_>>>();
                    Some((
                        Id::parse(id, "match group").ok()?,
                        crate::board::rules::MatchGroup {
                            nets: of(&g.nets)?,
                            pairs: of(&g.pairs)?,
                            tolerance_nm: Some(g.tolerance_nm),
                            tolerance_ps: None,
                            vias_match: None,
                        },
                    ))
                })
                .collect(),
            waivers: BTreeMap::new(),
        };
        let lost = b
            .scoped
            .keys()
            .filter(|id| !rules.scoped.keys().any(|k| k.as_str() == *id))
            .chain(
                b.match_groups
                    .keys()
                    .filter(|id| !rules.match_groups.keys().any(|k| k.as_str() == *id)),
            );
        for id in lost {
            out.notes.push(
                Note::warning(
                    Code::ImportRuleDropped,
                    &bk.key,
                    id,
                    "a rule naming a net, class or room the design doesn't have: left out",
                )
                .with("constraint", "scope")
                .with("reason", "no_net"),
            );
        }
        super::floors::settle(
            &mut rules,
            &pr,
            &after.conn.classes.keys().cloned().collect(),
            b.stackup
                .as_ref()
                .map_or_else(|| pr.stackup().copper(), |s| s.copper()),
            &bk.key,
            &mut out.notes,
        );
        if rules != RulesFile::default() {
            out.writes.put(
                join(&bf::board_dir(&bid), bf::RULES_FILE),
                &rules,
                bf::RULES_KIND,
            );
        }
        for (path, pl) in &b.placements {
            let r = occ_ref(path);
            if !by_ref.contains_key(r.as_str()) {
                return Err(Error::new(
                    Code::Internal,
                    format!("a placement names no occurrence of the design ({r})"),
                ));
            }
            out.writes
                .put(bf::placement_path(&bid, &r), pl, bf::PLACEMENT_KIND);
        }
        let mut dropped = |k: &Key, what: &str| {
            out.notes.push(
                Note::warning(
                    Code::ImportDropped,
                    &bk.key,
                    &k.key,
                    &format!("a {what} on a net no pad or rail of the design is on: left out"),
                )
                .with("reason", "no_net"),
            );
        };
        let mut routes = Vec::new();
        for (k, (r, t)) in &b.tracks {
            match net_of(r) {
                Some(net) => routes.push((
                    k,
                    bf::TRACKS,
                    crate::board::file::value(&bf::Track { net, ..t.clone() }, bf::TRACK_KIND),
                )),
                None => dropped(k, "track"),
            }
        }
        for (k, (r, v)) in &b.vias {
            match net_of(r) {
                Some(net) => routes.push((
                    k,
                    bf::VIAS,
                    crate::board::file::value(&bf::Via { net, ..v.clone() }, bf::VIA_KIND),
                )),
                None => dropped(k, "via"),
            }
        }
        for (k, (r, p)) in &b.pours {
            match net_of(r) {
                Some(net) => routes.push((
                    k,
                    bf::POURS,
                    crate::board::file::value(
                        &crate::board::pour::Pour { net, ..p.clone() },
                        bf::POUR_KIND,
                    ),
                )),
                None => dropped(k, "pour"),
            }
        }
        for (k, (r, h)) in &b.holes {
            // A plated hole's net (#1383): one no pad or rail is on leaves
            // its ring of no net.
            let net = r.as_ref().and_then(net_of);
            if r.is_some() && net.is_none() {
                out.notes.push(
                    Note::warning(
                        Code::ImportDropped,
                        &bk.key,
                        &k.key,
                        "a plated hole on a net no pad or rail of the design is on: its ring kept, of no net",
                    )
                    .with("reason", "no_net"),
                );
            }
            routes.push((
                k,
                bf::HOLES,
                crate::board::file::value(&bf::Hole { net, ..h.clone() }, bf::HOLE_KIND),
            ));
        }
        for (k, x) in &b.keepouts {
            routes.push((
                k,
                bf::KEEPOUTS,
                crate::board::file::value(x, bf::KEEPOUT_KIND),
            ));
        }
        for (k, x) in &b.rooms {
            routes.push((k, bf::ROOMS, crate::board::file::value(x, bf::ROOM_KIND)));
        }
        for (k, g) in &b.drawings {
            routes.push((
                k,
                bf::DRAWINGS,
                crate::board::file::value(g, bf::DRAWING_KIND),
            ));
        }
        for (k, folder, v) in routes {
            let id = id_of(name, k);
            if folder == bf::DRAWINGS
                && let Some(net) = b.in_pours.get(k).and_then(net_of)
            {
                out.in_pours.push(super::areas::InPour {
                    board: bid.clone(),
                    source: bk.key.clone(),
                    drawing: id.clone(),
                    net,
                });
            }
            if folder == bf::DRAWINGS
                && let (Some(why), Some(g)) = (b.approximate.get(k), b.drawings.get(k))
                && let crate::footprint::Shape::Text { text, .. } = &g.shape
            {
                out.texts.push(super::areas::Text {
                    board: bid.clone(),
                    source: bk.key.clone(),
                    drawing: id.clone(),
                    layer: g.layer.clone(),
                    text: text.clone(),
                    why,
                    fate: TextFate::Kept,
                });
            }
            out.objects.insert(k.clone(), id.clone());
            out.writes.0.push((
                bf::route_path(&bid, folder, &id),
                Some(crate::canonical::to_string(&v)),
            ));
        }
    }
    Ok(())
}

/// `import_id_taken`: a derived ID an object not of this import holds.
fn taken(id: &Id, key: &Key, path: &str) -> Error {
    Error::new(
        Code::ImportIdTaken,
        format!(
            "{path} exists: the {} {} would be written there; is another import or object using its ID?",
            key.kind, key.key
        ),
    )
    .with("id", id.as_str())
    .with("kind", key.kind)
    .with("key", &key.key)
    .with("path", path)
}

/// The one footprint named `want` in the project's own library or a
/// library it names, as a reference; `None` when none or several are.
/// `held`, what the component names now (an update's), wins while it
/// still names a footprint called `want` (ryueda 22.C, #1426), so a
/// second footprint of that name appearing changes nothing.
fn footprint_by_name(p: &Project, want: &str, held: Option<&LibRef>) -> Option<LibRef> {
    let names = |r: &LibRef| {
        let alias = r
            .library
            .as_ref()
            .map_or(crate::project::SELF, |l| l.as_str());
        p.libraries
            .get(alias)
            .and_then(|l| l.as_ref().ok())
            .and_then(|l| l.footprints.get(&r.id))
            .is_some_and(|f| f.item.as_ref().is_ok_and(|f| f.name == want))
    };
    if let Some(h) = held.filter(|h| names(h)) {
        return Some(h.clone());
    }
    let mut found = Vec::new();
    for (alias, lib) in p.libraries.iter() {
        let Ok(lib) = lib else { continue };
        for (id, f) in &lib.footprints {
            if f.item.as_ref().is_ok_and(|f| f.name == want) {
                found.push(if alias == crate::project::SELF {
                    LibRef::local(id.clone())
                } else {
                    LibRef {
                        library: Id::parse(alias, "library").ok(),
                        id: id.clone(),
                    }
                });
            }
        }
    }
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// The footprint the component file at `path` names now, if any.
fn held_footprint(p: &Project, path: &str) -> Option<LibRef> {
    let bytes = std::fs::read(p.root.join(path)).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    serde_json::from_value(v.get("footprint")?.clone()).ok()
}

#[allow(clippy::too_many_arguments)]
fn plan_design(
    p: &Project,
    held: &Project,
    name: &Id,
    d: &model::Design,
    names: &BTreeMap<(Key, Key), (String, String)>,
    opts: &Options,
    out: &mut Planned,
) -> Result<()> {
    use crate::design::{Part, block_path, part_path, top_path};
    let objects = &mut out.objects;
    let mut id_for = |k: &Key| -> Id {
        let id = id_of(name, k);
        objects.insert(k.clone(), id.clone());
        id
    };
    // Rails and classes: joined by name where the project has them.
    let mut rails: BTreeMap<String, Id> = BTreeMap::new();
    for r in &d.rails {
        let held = p
            .conn
            .rails
            .iter()
            .find(|(_, l)| l.item.as_ref().is_ok_and(|x| x.name == *r));
        let id = match held {
            Some((id, _)) => id.clone(),
            None => {
                let key = rail_key(r);
                let id = id_for(&key);
                let path = top_path(conn::RAILS, &id);
                if p.conn.rails.contains_key(&id) {
                    return Err(taken(&id, &key, &path));
                }
                out.writes.put(path, &rail(r), conn::RAIL_KIND);
                id
            }
        };
        rails.insert(r.clone(), id);
    }
    let mut classes: BTreeMap<String, Id> = BTreeMap::new();
    for (c, description) in &d.classes {
        let held = p
            .conn
            .classes
            .iter()
            .find(|(_, l)| l.item.as_ref().is_ok_and(|x| x.name == *c));
        let id = match held {
            Some((id, _)) => id.clone(),
            None => {
                let key = class_key(c);
                let id = id_for(&key);
                let path = top_path(conn::CLASSES, &id);
                if p.conn.classes.contains_key(&id) {
                    return Err(taken(&id, &key, &path));
                }
                out.writes
                    .put(path, &class(c, description), conn::CLASS_KIND);
                id
            }
        };
        classes.insert(c.clone(), id);
    }
    // Every block's objects' IDs first: instances name other blocks.
    for (bk, b) in &d.blocks {
        id_for(bk);
        for k in b
            .ports
            .keys()
            .chain(b.nets.keys())
            .chain(b.buses.keys())
            .chain(b.harnesses.keys())
            .chain(b.components.keys())
            .chain(b.instances.keys())
        {
            id_for(k);
        }
    }
    // Harness types (plan 18.C): written to the project's own library.
    for k in d.harnesses.keys() {
        id_for(k);
    }
    let ids = out.objects.clone();
    let of = |k: &Key| ids[k].clone();
    // A key the model names but no block declares (a reader's slip, #1354's
    // kind): an internal error naming it, never a panic.
    let get = |k: &Key| -> Result<Id> {
        ids.get(k).cloned().ok_or_else(|| {
            Error::new(
                Code::Internal,
                format!(
                    "the import model names {} {}, which no block declares",
                    k.kind, k.key
                ),
            )
            .with("kind", k.kind)
            .with("key", &k.key)
        })
    };
    let node = |t: &To| -> Result<Node> {
        Ok(match t {
            To::Net(k) => Node::Net(get(k)?),
            To::Port(k) => Node::Port(get(k)?),
            To::Bus(k) => Node::Bus(get(k)?),
            To::Harness(k) => Node::Harness(get(k)?),
            To::Rail(r) => Node::Rail(rails.get(r).cloned().ok_or_else(|| {
                Error::new(
                    Code::Internal,
                    format!("rail {r} isn't in the design's rails"),
                )
            })?),
            To::Nc => Node::Nc,
        })
    };
    for (k, t) in &d.harnesses {
        let id = of(k);
        let path = harness_path(&id);
        if p.library(SELF).is_ok_and(|l| l.harnesses.contains_key(&id)) {
            return Err(taken(&id, k, &path));
        }
        out.writes.put(
            path,
            &crate::harness::Type {
                name: t.name.clone(),
                members: t
                    .members
                    .iter()
                    .map(|m| {
                        Ok(crate::harness::Member {
                            name: m.name.clone(),
                            kind: m.kind,
                            of: m.of.as_ref().map(get).transpose()?.map(|i| i.to_string()),
                        })
                    })
                    .collect::<Result<_>>()?,
            },
            crate::harness::KIND,
        );
    }
    let design_key = Key::new("design", d.name.clone());
    let design_id = design_id(name, &d.name, opts)?;
    out.objects.insert(design_key.clone(), design_id.clone());
    let path = top_path(conn::DESIGNS, &design_id);
    if p.conn.designs.contains_key(&design_id) {
        return Err(taken(&design_id, &design_key, &path));
    }
    out.writes.put(
        path,
        &conn::Design {
            name: d.name.clone(),
            root: get(&d.root)?,
        },
        conn::DESIGN_KIND,
    );
    // Placeholders (`R?`, an import's `CHG?`) numbered past the
    // designators taken, in the blocks' and components' order, as the
    // notes promise (ryueda 11.F, round gate-altium-1: gbpp's `CHG?`
    // failed ERC).
    let numbered = number_placeholders(d, &mut out.notes);
    for (bk, b) in &d.blocks {
        let bid = of(bk);
        // As a board's: a folder holding only files the user added (a part,
        // a net) is still this import's block.
        if p.conn
            .blocks
            .get(&bid)
            .is_some_and(|b| b.block.item.is_ok())
        {
            return Err(taken(&bid, bk, &block_path(&bid)));
        }
        out.writes.put(
            block_path(&bid),
            &conn::Block {
                name: b.name.clone(),
                description: String::new(),
                ports: b
                    .ports
                    .iter()
                    .map(|(k, x)| {
                        let mut port = conn::Port::net(x.name.clone(), x.direction, None);
                        // A bus or harness port (plan 18.C): its bus or
                        // harness, of this block.
                        match &x.bus {
                            Some(h) if h.kind == "harness" => {
                                port.kind = conn::PortKind::Harness;
                                port.harness = Some(get(h)?);
                            }
                            Some(b) => {
                                port.kind = conn::PortKind::Bus;
                                port.bus = Some(get(b)?);
                            }
                            None => {}
                        }
                        Ok((of(k), port))
                    })
                    .collect::<Result<_>>()?,
                buses: b
                    .buses
                    .iter()
                    .map(|(k, x)| {
                        Ok((
                            of(k),
                            conn::Bus {
                                name: x.name.clone(),
                                nets: x
                                    .nets
                                    .iter()
                                    .map(|k| get(k).map(conn::Node::Net))
                                    .collect::<Result<_>>()?,
                            },
                        ))
                    })
                    .collect::<Result<_>>()?,
                harnesses: b
                    .harnesses
                    .iter()
                    .map(|(k, h)| {
                        Ok((
                            of(k),
                            conn::HarnessUse {
                                name: h.name.clone(),
                                ty: get(&h.ty)?.to_string(),
                                bind: h
                                    .bind
                                    .iter()
                                    .map(|(leaf, n)| Ok((leaf.clone(), get(n)?)))
                                    .collect::<Result<_>>()?,
                            },
                        ))
                    })
                    .collect::<Result<_>>()?,
                // Title fields the source's sheet set (plan 18.A): names
                // the files may hold, the built-ins aside.
                properties: b
                    .properties
                    .iter()
                    .filter(|(k, _)| {
                        crate::props::name_ok(k) && !crate::props::BUILT_IN.contains(&k.as_str())
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            },
            conn::BLOCK_KIND,
        );
        for (k, n) in &b.nets {
            out.writes.put(
                part_path(&bid, Part::Net, &of(k)),
                &conn::Net {
                    name: n.name.clone(),
                    class: n.class.as_ref().and_then(|c| classes.get(c).cloned()),
                    voltage: None,
                    current: None,
                    impedance: n.impedance.clone(),
                    pair: n
                        .pair
                        .as_ref()
                        .map(|(with, polarity)| {
                            Ok::<_, Error>(conn::Pair {
                                with: get(with)?,
                                polarity: *polarity,
                            })
                        })
                        .transpose()?,
                    tags: BTreeSet::new(),
                },
                conn::NET_KIND,
            );
        }
        for (k, c) in &b.components {
            let libcomp = out.components.get(&c.of).cloned().ok_or_else(|| {
                Error::new(
                    Code::Internal,
                    format!("component {} names no library component {}", c.refdes, c.of),
                )
            })?;
            let footprint = match &c.footprint {
                Some(f) => Some(LibRef::local(out.footprints.get(f).cloned().ok_or_else(
                    || {
                        Error::new(
                            Code::Internal,
                            format!("component {} names no footprint {f}", c.refdes),
                        )
                    },
                )?)),
                None => match names.get(&(bk.clone(), k.clone())) {
                    Some((want, source)) => {
                        let now = held_footprint(held, &part_path(&bid, Part::Component, &of(k)));
                        let found = footprint_by_name(p, want, now.as_ref());
                        if found.is_none() {
                            out.notes.push(
                                Note::warning(
                                    Code::ImportFootprintMissing,
                                    source,
                                    &c.refdes,
                                    &format!(
                                        "its PCB Footprint {want:?} is neither in the import nor, as one footprint of that name, in the project's libraries: give its board with --pcb, or place one"
                                    ),
                                )
                                .with("footprint", want.as_str()),
                            );
                        }
                        found
                    }
                    None => None,
                },
            };
            let pins = c
                .pins
                .iter()
                .map(|(n, t)| Ok((n.clone(), node(t)?)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            out.writes.put(
                part_path(&bid, Part::Component, &of(k)),
                &conn::Component {
                    of: LibRef::local(libcomp),
                    refdes: numbered
                        .get(&(bk.clone(), k.clone()))
                        .or((!c.refdes.is_empty()).then_some(&c.refdes))
                        .cloned(),
                    footprint,
                    value: c.value.clone(),
                    parameters: c.parameters.clone(),
                    pins,
                    tags: c.tags.clone(),
                    refdes_locked: false,
                    jumper_state: None,
                },
                conn::COMPONENT_KIND,
            );
        }
        for (k, i) in &b.instances {
            let ports = i
                .ports
                .iter()
                .map(|(pk, t)| Ok((get(pk)?, node(t)?)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            out.writes.put(
                part_path(&bid, Part::Instance, &of(k)),
                &conn::Instance {
                    of: get(&i.of)?,
                    ports,
                    refdes: None,
                    properties: Default::default(),
                    overrides: i
                        .overrides
                        .iter()
                        .map(|(path, r)| {
                            let p: Vec<String> = path
                                .iter()
                                .map(|k| get(k).map(|id| id.to_string()))
                                .collect::<Result<_>>()?;
                            Ok((p.join("/"), r.clone()))
                        })
                        .collect::<Result<_>>()?,
                },
                conn::INSTANCE_KIND,
            );
        }
    }
    Ok(())
}

/// One kind of library item: each by the stage 0 ID of its key, reused
/// when the library holds it equal, else the next free `-n`.
fn place_items<T>(
    kind: ObjKind,
    held: &BTreeMap<Id, crate::library::Loaded<T>>,
    items: Vec<(String, String)>,
    lib: &Library,
    out: &mut Planned,
) -> BTreeMap<String, Id> {
    let mut ids = BTreeMap::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let label = kind.as_str();
    for (key, text) in items {
        let base = name::readable(&key);
        let mut differs = false;
        let mut found = None;
        for candidate in
            std::iter::once(base.clone()).chain((2u64..).map(|n| format!("{base}-{n}")))
        {
            if taken.contains(&candidate) {
                continue;
            }
            let id = Id::parse(&candidate, "library object").expect("readable IDs are IDs");
            if !held.contains_key(&id) {
                found = Some((id, true));
                break;
            }
            if held_text(lib, kind, &id).as_deref() == Some(text.as_str()) {
                found = Some((id, false));
                break;
            }
            differs = true;
        }
        let (id, write) = found.expect("some ID is free");
        if differs {
            if write {
                let first = Id::parse(&base, "library object").expect("readable IDs are IDs");
                out.beside.push(lib.path(kind, &first));
            }
            out.notes.push(
                Note::warning(
                    Code::ImportSymbolDiffers,
                    "library",
                    &key,
                    &format!("the library's {base} is drawn differently; imported as {id}"),
                )
                .with("id", id.as_str()),
            );
        }
        taken.insert(id.to_string());
        let entry = out.tally.entry(label).or_default();
        if write {
            entry.0.push(id.to_string());
            out.writes.0.push((lib.path(kind, &id), Some(text)));
        } else {
            entry.1 += 1;
        }
        ids.insert(key, id);
    }
    ids
}

/// An item's canonical text as the library holds it, if it reads.
fn held_text(lib: &Library, kind: ObjKind, id: &Id) -> Option<String> {
    match kind {
        ObjKind::Symbol => {
            let s = lib.symbols.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(s, symbol::KIND, symbol::format_of(s)))
        }
        ObjKind::Footprint => {
            let f = lib.footprints.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(f, footprint::KIND, footprint::format_of(f)))
        }
        ObjKind::Libcomp => {
            let c = lib.components.get(id)?.item.as_ref().ok()?;
            Some(doc::to_string(c, libcomp::KIND, libcomp::format_of(c)))
        }
    }
}

fn plan_library(lib: &Library, m: &Import, out: &mut Planned) -> Result<()> {
    // Symbols.
    let items: Vec<(String, String)> = m
        .library
        .symbols
        .iter()
        .map(|(k, s)| {
            (
                k.clone(),
                doc::to_string(s, symbol::KIND, symbol::format_of(s)),
            )
        })
        .collect();
    out.symbols = place_items(ObjKind::Symbol, &lib.symbols, items, lib, out);
    // Models, stored once by their bytes; then the footprints naming them.
    let models_dir = join(&join(&lib.base, library::DIR), library::MODELS);
    let existing: BTreeMap<String, String> = lib
        .models
        .iter()
        .map(|(file, mf)| (mf.blake3.clone(), file.clone()))
        .collect();
    let mut names: BTreeSet<String> = lib.models.keys().cloned().collect();
    let mut stored: BTreeMap<String, (String, Arc<[u8]>)> = BTreeMap::new();
    let mut fps = Vec::new();
    for (key, lf) in &m.library.footprints {
        let mut f = lf.footprint.clone();
        if f.models.len() != lf.models.len() {
            return Err(Error::new(
                Code::Internal,
                format!(
                    "footprint {key}: {} models placed, {} read",
                    f.models.len(),
                    lf.models.len()
                ),
            ));
        }
        for (placed, (bytes, from)) in f.models.iter_mut().zip(&lf.models) {
            let stem = std::path::Path::new(from)
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("model");
            let (file, blake3, how) =
                store_model(&existing, &mut names, &mut stored, bytes.clone(), stem);
            match how {
                Stored::Held => out.models.1 += 1,
                Stored::Added => {
                    let plain = format!("{}.step", name::readable(stem));
                    if file != plain && lib.models.contains_key(&plain) {
                        out.beside.push(join(&models_dir, &plain));
                    }
                    out.models.0.push(file.clone());
                }
                Stored::Again => {}
            }
            placed.model = Model::Step(StepModel {
                path: format!("library/models/{file}"),
                blake3,
            });
        }
        fps.push((
            key.clone(),
            doc::to_string(&f, footprint::KIND, footprint::format_of(&f)),
        ));
    }
    out.footprints = place_items(ObjKind::Footprint, &lib.footprints, fps, lib, out);
    for (file, bytes) in stored.into_values() {
        out.blobs.push((join(&models_dir, &file), bytes));
    }
    out.models.0.sort();
    // SPICE files (ryueda 22.C): each kept by its name, or, where the
    // project's library holds that name with other bytes, the next `-n`
    // free, every binding naming it renamed. A file another one includes
    // keeps its name, as the library import keeps it (the `.include` names
    // it): where that name is taken, every binding reaching it is dropped
    // with `name_taken`, and only what the bindings kept reach is written.
    let spice = &m.library.spice;
    let includes: BTreeMap<&str, Vec<String>> = spice
        .iter()
        .map(|(name, bytes)| {
            let d = ryu_spice::deck::read(bytes);
            let inc = d
                .includes
                .into_iter()
                .map(|i| i.path)
                .filter(|n| spice.contains_key(n))
                .collect();
            (name.as_str(), inc)
        })
        .collect();
    let differs = |name: &str, bytes: &[u8]| {
        lib.spice
            .get(name)
            .is_some_and(|f| f.blake3 != blake3::hash(bytes).to_hex().as_str())
    };
    // A model file and every file it includes, transitively.
    let reach = |root: &str| -> BTreeSet<String> {
        let mut seen = BTreeSet::from([root.to_owned()]);
        let mut todo = vec![root.to_owned()];
        while let Some(f) = todo.pop() {
            for n in includes.get(f.as_str()).into_iter().flatten() {
                if seen.insert(n.clone()) {
                    todo.push(n.clone());
                }
            }
        }
        seen
    };
    let mut dropped: BTreeMap<String, String> = BTreeMap::new();
    let mut needed: BTreeSet<String> = BTreeSet::new();
    for (key, spec) in &m.library.components {
        let Some(model) = spec.fields.sim.as_ref().and_then(|s| s.model.as_ref()) else {
            continue;
        };
        if !spice.contains_key(&model.file) {
            continue;
        }
        let files = reach(&model.file);
        let taken = files
            .iter()
            .filter(|n| **n != model.file && differs(n, &spice[n.as_str()]))
            .min();
        match taken {
            Some(n) => {
                dropped.insert(key.clone(), n.clone());
            }
            None => needed.extend(files),
        }
    }
    let spice_dir = join(&join(&lib.base, library::DIR), library::SPICE);
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for name in &needed {
        let bytes = &spice[name];
        let file = if differs(name, bytes) {
            let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "lib"));
            (2u64..)
                .map(|n| format!("{stem}-{n}.{ext}"))
                // One kept under that name already, by an import stopped
                // since (#2954), is this file.
                .find(|n| !spice.contains_key(n) && !differs(n, bytes))
                .expect("a free name")
        } else {
            name.clone()
        };
        if !lib.spice.contains_key(&file) {
            out.blobs.push((join(&spice_dir, &file), bytes.clone()));
            if file != *name {
                out.beside.push(join(&spice_dir, name));
            }
        }
        if file != *name {
            renamed.insert(name.clone(), file);
        }
    }
    // Library components, their symbol and footprints by the IDs above.
    let mut comps = Vec::new();
    for (key, spec) in &m.library.components {
        let sym = out.symbols.get(&spec.symbol).ok_or_else(|| {
            Error::new(
                Code::Internal,
                format!("component {key} names no imported symbol {}", spec.symbol),
            )
        })?;
        let mut c = spec.fields.clone();
        if let Some(taken) = dropped.get(key) {
            c.sim = None;
            out.notes.push(
                Note::warning(
                    Code::ImportSimModelDropped,
                    "library",
                    key,
                    &format!(
                        "its simulation model isn't imported: {taken} is taken by another file in library/spice/"
                    ),
                )
                .with("field", "Sim.Library")
                .with("reason", "name_taken"),
            );
        }
        if let Some(model) = c.sim.as_mut().and_then(|s| s.model.as_mut())
            && let Some(to) = renamed.get(&model.file)
        {
            model.file = to.clone();
        }
        c.symbol = LibRef::local(sym.clone());
        c.footprints = spec
            .footprints
            .iter()
            .filter_map(|f| out.footprints.get(f))
            .map(|id| Use {
                footprint: LibRef::local(id.clone()),
                pins: BTreeMap::new(),
            })
            .collect();
        comps.push((
            key.clone(),
            doc::to_string(&c, libcomp::KIND, libcomp::format_of(&c)),
        ));
    }
    out.components = place_items(ObjKind::Libcomp, &lib.components, comps, lib, out);
    Ok(())
}

/// The `.gitattributes` text with the lines the plan's blobs need (models
/// binary, SPICE files byte for byte: ryueda 22.C), if the project lacks
/// any of them.
pub fn models_line(attributes: Option<&str>, out: &Planned) -> Option<String> {
    let under = |dir: &str| {
        out.blobs
            .iter()
            .any(|(p, _)| p.split('/').any(|x| x == dir) && p.contains("library/"))
    };
    let now = attributes.unwrap_or_default();
    let missing: Vec<&str> = [
        (under(library::MODELS), MODELS_LINE),
        (under(library::SPICE), crate::kicad::import::SPICE_LINE),
    ]
    .into_iter()
    .filter(|(want, line)| *want && !now.lines().any(|l| l.trim() == *line))
    .map(|(_, l)| l)
    .collect();
    if missing.is_empty() {
        return None;
    }
    let mut text = now.to_owned();
    for line in missing {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(line);
        text.push('\n');
    }
    Some(text)
}

/// Each placeholder designator's number: by (block, component), the
/// next free of its prefix past every designator the design takes
/// (components' and instances' overrides), each said `import_renamed`.
fn number_placeholders(d: &model::Design, notes: &mut Vec<Note>) -> BTreeMap<(Key, Key), String> {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for b in d.blocks.values() {
        taken.extend(
            b.components
                .values()
                .map(|c| c.refdes.clone())
                .filter(|r| !conn::refdes_placeholder(r)),
        );
        for i in b.instances.values() {
            taken.extend(i.overrides.values().cloned());
        }
    }
    let mut next: BTreeMap<String, u64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (bk, b) in &d.blocks {
        for (ck, c) in &b.components {
            if !conn::refdes_placeholder(&c.refdes) {
                continue;
            }
            let prefix = c.refdes.trim_end_matches('?');
            let n = next.entry(prefix.to_owned()).or_insert(1);
            let Some(to) = crate::annotate::next_free(prefix, "", n, &taken) else {
                continue;
            };
            taken.insert(to.clone());
            notes.push(
                Note::warning(
                    Code::ImportRenamed,
                    &d.name,
                    &c.refdes,
                    &format!("a placeholder designator: numbered {to}"),
                )
                .with("to", &to),
            );
            out.insert((bk.clone(), ck.clone()), to);
        }
    }
    out
}

/// A scoped rule's query with its source's net and class names as the
/// project's IDs (ryueda 16.C): `false` when it names one the design
/// doesn't have.
fn named_ids(
    q: &mut crate::query::Query,
    nets: &BTreeMap<&str, String>,
    classes: &BTreeMap<String, Id>,
    rooms: &BTreeMap<&str, Id>,
) -> bool {
    use crate::query::Query;
    match q {
        Query::Net(n) => match nets.get(n.as_str()) {
            Some(id) => {
                *n = id.clone();
                true
            }
            None => false,
        },
        Query::Class(c) => match classes.get(c.as_str()) {
            Some(id) => {
                *c = id.to_string();
                true
            }
            None => false,
        },
        Query::Region(r) | Query::Touching(r) => match rooms.get(r.as_str()) {
            Some(id) => {
                *r = id.to_string();
                true
            }
            None => false,
        },
        Query::All(v) | Query::Any(v) => v.iter_mut().all(|q| named_ids(q, nets, classes, rooms)),
        Query::Not(q) => named_ids(q, nets, classes, rooms),
        _ => true,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::import::model::{LibFootprint, SourceKind};

    fn id(s: &str) -> Id {
        Id::parse(s, "import").unwrap()
    }

    fn project() -> (tempfile::TempDir, crate::session::Session) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let s = crate::session::Session::open(&root).unwrap();
        (dir, s)
    }

    fn with_resistor() -> Import {
        let mut m = Import::new(SourceKind::Kicad);
        m.library
            .symbols
            .insert("Device R".into(), crate::symbol::tests::resistor());
        m
    }

    #[test]
    fn library_items_take_stage_0s_ids_and_differing_copies_the_next() {
        let (_dir, mut s) = project();
        let m = with_resistor();
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.writes.paths().contains(&"library/symbols/device_r.json"));
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        // Again: held equal, so reused and not written.
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.writes.0.is_empty());
        assert_eq!(p.symbols["Device R"].as_str(), "device_r");
        assert_eq!(p.tally["symbol"].1, 1);
        // Drawn differently: the next free ID, noted.
        let mut other = m.clone();
        let sym = other.library.symbols.get_mut("Device R").unwrap();
        sym.name = "R2".into();
        let p = plan(&s, &id("demo"), &other, &Options::default()).unwrap();
        assert!(
            p.writes
                .paths()
                .contains(&"library/symbols/device_r-2.json")
        );
        let n = p
            .notes
            .iter()
            .find(|n| n.0.error.code == Code::ImportSymbolDiffers)
            .unwrap();
        assert_eq!(n.0.error.details["id"], "device_r-2");
    }

    fn k(kind: &'static str, key: &str) -> Key {
        Key::new(kind, key)
    }

    fn comp(refdes: &str, pins: &[(&str, To)]) -> model::Component {
        model::Component {
            of: "Device R".into(),
            refdes: refdes.into(),
            footprint: None,
            value: None,
            parameters: BTreeMap::new(),
            tags: BTreeSet::new(),
            pins: pins
                .iter()
                .map(|(n, t)| (n.to_string(), t.clone()))
                .collect(),
        }
    }

    /// A root block with R1 (pin 1 on rail VCC, pin 2 on MID) and R2
    /// (pin 1 on MID, pin 2 on port OUT), and a child block placed twice
    /// (A and B), its R10 between its port IN and rail GND, called R11
    /// under B.
    pub(crate) fn two_level_model() -> Import {
        let mut m = with_resistor();
        m.library.components.insert(
            "Device R".into(),
            model::LibCompSpec {
                symbol: "Device R".into(),
                footprints: Vec::new(),
                fields: crate::libcomp::tests::r_100k(),
            },
        );
        let root = k("block", "/");
        let chan = k("block", "chan.kicad_sch");
        let mid = k("net", "/:mid");
        let out_port = k("port", "/:OUT");
        let sig_a = k("net", "/:sig_a");
        let sig_b = k("net", "/:sig_b");
        let mut rootb = model::Block {
            name: "demo".into(),
            ..Default::default()
        };
        rootb.ports.insert(
            out_port.clone(),
            model::Port {
                bus: None,
                name: "OUT".into(),
                direction: conn::Direction::Out,
            },
        );
        for (key, n) in [(&mid, "MID"), (&sig_a, "SIG_A"), (&sig_b, "SIG_B")] {
            rootb.nets.insert(
                key.clone(),
                model::Net {
                    name: n.into(),
                    ..Default::default()
                },
            );
        }
        rootb.components.insert(
            k("component", "/:r1"),
            comp(
                "R1",
                &[("1", To::Rail("VCC".into())), ("2", To::Net(mid.clone()))],
            ),
        );
        rootb.components.insert(
            k("component", "/:r2"),
            comp(
                "R2",
                &[
                    ("1", To::Net(mid.clone())),
                    ("2", To::Port(out_port.clone())),
                ],
            ),
        );
        let in_port = k("port", "chan.kicad_sch:IN");
        let r10 = k("component", "chan.kicad_sch:r10");
        for (name, net) in [("A", &sig_a), ("B", &sig_b)] {
            let mut overrides = BTreeMap::new();
            if name == "B" {
                overrides.insert(vec![r10.clone()], "R11".to_owned());
            }
            rootb.instances.insert(
                k("instance", &format!("/{name}")),
                model::Instance {
                    of: chan.clone(),
                    name: name.into(),
                    ports: [(in_port.clone(), To::Net(net.clone()))].into(),
                    overrides,
                },
            );
        }
        let mut chanb = model::Block {
            name: "chan".into(),
            ..Default::default()
        };
        chanb.ports.insert(
            in_port.clone(),
            model::Port {
                bus: None,
                name: "IN".into(),
                direction: conn::Direction::In,
            },
        );
        chanb.components.insert(
            r10,
            comp(
                "R10",
                &[("1", To::Port(in_port)), ("2", To::Rail("GND".into()))],
            ),
        );
        m.design = Some(model::Design {
            name: "demo".into(),
            root: root.clone(),
            blocks: [(root, rootb), (chan, chanb)].into(),
            rails: ["GND".to_owned(), "VCC".to_owned()].into(),
            classes: BTreeMap::new(),
            harnesses: Default::default(),
        });
        m
    }

    /// A netlist as sets of `(designator, pin)` per net: what every
    /// import test compares, so naming never decides one.
    pub(crate) fn pin_sets(nl: &crate::netlist::Netlist) -> BTreeSet<BTreeSet<(String, String)>> {
        let mut by: BTreeMap<usize, BTreeSet<(String, String)>> = BTreeMap::new();
        for o in &nl.occurrences {
            for pin in &o.pins {
                if let Some(n) = pin.net {
                    by.entry(n)
                        .or_default()
                        .insert((o.refdes.clone().unwrap_or_default(), pin.number.clone()));
                }
            }
        }
        by.into_values().collect()
    }

    fn set(items: &[(&str, &str)]) -> BTreeSet<(String, String)> {
        items
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_design_is_written_with_derived_ids_and_judged() {
        let (_dir, mut s) = project();
        let m = two_level_model();
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        let root = derived("demo", "block", "/");
        let block = format!("blocks/{root}/block.json");
        assert!(p.writes.paths().contains(&block.as_str()));
        assert_eq!(
            p.writes
                .paths()
                .iter()
                .filter(|x| x.starts_with("rails/"))
                .count(),
            2
        );
        crate::write::commit(&mut s, "import demo", p.writes).unwrap();
        let design = derived("demo", "design", "demo");
        let nl = crate::netlist::flatten(s.project(), &design).unwrap();
        let want: BTreeSet<_> = [
            set(&[("R1", "1")]),
            set(&[("R1", "2"), ("R2", "1")]),
            set(&[("R2", "2")]),
            set(&[("R10", "1")]),
            set(&[("R11", "1")]),
            set(&[("R10", "2"), ("R11", "2")]),
        ]
        .into();
        assert_eq!(pin_sets(&nl), want);
    }

    #[test]
    fn placeholders_are_numbered_past_the_designators_taken() {
        // gbpp's "CHG IN" became `CHG?`, left a placeholder: ERC's
        // refdes_missing failed `ryueda check` (ryueda 11.F, round
        // gate-altium-1). Each is numbered past its prefix's designators
        // already taken, in the blocks' and components' order, and said.
        let (_dir, mut s) = project();
        let mut m = two_level_model();
        let d = m.design.as_mut().unwrap();
        let root = d.blocks.get_mut(&k("block", "/")).unwrap();
        root.components
            .get_mut(&k("component", "/:r2"))
            .unwrap()
            .refdes = "R?".into();
        root.components
            .insert(k("component", "/:chg"), comp("CHG?", &[]));
        root.components
            .insert(k("component", "/:r9"), comp("R?", &[]));
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        let renamed: Vec<(String, String)> = p
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRenamed)
            .map(|n| {
                (
                    n.0.error.details["item"].as_str().unwrap().to_owned(),
                    n.0.error.details["to"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        // R1, R10 and R11 are taken; /:chg, /:r2 and /:r9 in key order.
        assert_eq!(
            renamed,
            [
                ("CHG?".to_owned(), "CHG1".to_owned()),
                ("R?".to_owned(), "R2".to_owned()),
                ("R?".to_owned(), "R3".to_owned()),
            ]
        );
        crate::write::commit(&mut s, "import demo", p.writes).unwrap();
        let design = derived("demo", "design", "demo");
        let nl = crate::netlist::flatten(s.project(), &design).unwrap();
        let mut refs: Vec<String> = nl
            .occurrences
            .iter()
            .filter_map(|o| o.refdes.clone())
            .collect();
        refs.sort();
        assert_eq!(refs, ["CHG1", "R1", "R10", "R11", "R2", "R3"]);
    }

    #[test]
    fn a_rail_or_class_already_held_is_joined_by_name() {
        let (_dir, mut s) = project();
        let mut w = crate::write::Writes::default();
        w.put(
            "rails/held_gnd.json".into(),
            &conn::Rail {
                name: "GND".into(),
                class: None,
                voltage: None,
                current: None,
                impedance: None,
                tags: BTreeSet::new(),
            },
            conn::RAIL_KIND,
        );
        crate::write::commit(&mut s, "t", w).unwrap();
        let p = plan(&s, &id("demo"), &two_level_model(), &Options::default()).unwrap();
        let rails: Vec<&str> = p
            .writes
            .paths()
            .into_iter()
            .filter(|x| x.starts_with("rails/"))
            .collect();
        assert_eq!(rails.len(), 1, "{rails:?}");
        let chan = derived("demo", "block", "chan.kicad_sch");
        let r10 = derived("demo", "component", "chan.kicad_sch:r10");
        let text = &p
            .writes
            .0
            .iter()
            .find(|(x, _)| *x == format!("blocks/{chan}/components/{r10}.json"))
            .unwrap()
            .1;
        assert!(text.as_deref().unwrap().contains("held_gnd"), "{text:?}");
    }

    /// `with_board` holding every kind of rule a source can state
    /// (ryueda 16.J).
    fn with_rules() -> Import {
        use crate::board::rules::{Level, Scoped};
        use crate::query::Query;
        let mut m = with_board();
        let b = m.boards.values_mut().next().unwrap();
        let mid = b.tracks.values().next().unwrap().0.clone();
        b.rooms.insert(
            k("room", "Analog"),
            crate::board::room::Room {
                contour: rect(10_000_000, 10_000_000),
                sides: Vec::new(),
                parts: Query::Part("R1".into()),
                strict: false,
            },
        );
        b.part_classes
            .insert("passives".into(), Query::Part("R*".into()));
        b.severity.insert("silk_over_pad".into(), Level::Off);
        b.match_groups.insert(
            "ddr".into(),
            model::Matched {
                nets: vec![mid],
                pairs: Vec::new(),
                tolerance_nm: 100_000,
            },
        );
        b.scoped.insert(
            "in-room".into(),
            model::ScopedRule {
                rule: Scoped {
                    priority: 1,
                    scope: Query::All(vec![
                        Query::Touching("Analog".into()),
                        Query::PartClass("passives".into()),
                    ]),
                    scope2: None,
                    set: crate::board::rules::RuleSet {
                        track_width_nm: Some(300_000),
                        ..Default::default()
                    },
                    label: None,
                },
                nets: BTreeMap::new(),
            },
        );
        for n in m
            .design
            .as_mut()
            .unwrap()
            .blocks
            .values_mut()
            .flat_map(|b| b.nets.values_mut())
        {
            n.impedance = Some("50 Ohm".into());
        }
        m
    }

    #[test]
    fn a_board_with_every_kind_of_rule_is_written() {
        let (_dir, mut s) = project();
        let p = plan(&s, &id("demo"), &with_rules(), &Options::default()).unwrap();
        let said: Vec<_> = p
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRuleDropped)
            .collect();
        assert!(said.is_empty(), "{said:?}");
        crate::write::commit_with(&mut s, "t", p.writes, p.blobs).unwrap();
        let b = s.project().boards.values().next().unwrap();
        let rules = b.rules.as_ref().unwrap().item.as_ref().unwrap();
        let room = derived("demo", "room", "Analog").to_string();
        assert_eq!(
            b.rooms.keys().map(|r| r.to_string()).collect::<Vec<_>>(),
            std::slice::from_ref(&room)
        );
        let scoped = &rules.scoped.values().next().unwrap().scope;
        assert!(
            serde_json::to_string(scoped).unwrap().contains(&room),
            "the rule names the room by its ID: {scoped:?}"
        );
        assert_eq!(rules.part_classes.len(), 1);
        assert_eq!(
            rules.severity["silk_over_pad"],
            crate::board::rules::Level::Off
        );
        let g = rules.match_groups.values().next().unwrap();
        assert_eq!((g.nets.len(), g.tolerance_nm), (1, Some(100_000)));
        let design = b.board.item.as_ref().unwrap().design.clone();
        let nets = crate::board::occ::occurrences(s.project(), &design)
            .unwrap()
            .1;
        assert!(
            nets.iter()
                .any(|o| o.nets.values().any(|n| *n == g.nets[0]))
        );
        let net = s
            .project()
            .conn
            .blocks
            .values()
            .flat_map(|b| b.nets.values())
            .find_map(|n| n.item.as_ref().ok()?.impedance.clone());
        assert_eq!(net.as_deref(), Some("50 Ohm"));
    }

    #[test]
    fn a_rule_naming_what_the_design_lacks_is_said() {
        let (_dir, s) = project();
        let mut m = with_rules();
        let b = m.boards.values_mut().next().unwrap();
        b.rooms.clear();
        b.match_groups.get_mut("ddr").unwrap().nets = vec![model::NetRef::Rail("NOPE".into())];
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        let mut said: Vec<String> = p
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportRuleDropped)
            .map(|n| n.0.error.details["item"].as_str().unwrap().to_owned())
            .collect();
        said.sort();
        assert_eq!(said, ["ddr", "in-room"]);
    }

    #[test]
    fn a_key_no_block_declares_is_an_internal_error_not_a_panic() {
        let (_dir, s) = project();
        let mut m = two_level_model();
        let d = m.design.as_mut().unwrap();
        let c = d
            .blocks
            .values_mut()
            .flat_map(|b| b.components.values_mut())
            .next()
            .unwrap();
        c.pins
            .insert("1".into(), To::Port(k("port", "nowhere:carried:X")));
        let e = plan(&s, &id("demo"), &m, &Options::default()).unwrap_err();
        assert_eq!(e.code, Code::Internal);
        assert_eq!(e.details["key"], "nowhere:carried:X");
    }

    #[test]
    fn an_id_held_by_another_object_is_refused() {
        let (_dir, mut s) = project();
        let p = plan(&s, &id("demo"), &two_level_model(), &Options::default()).unwrap();
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        let e = plan(&s, &id("demo"), &two_level_model(), &Options::default()).unwrap_err();
        assert_eq!(e.code, Code::ImportIdTaken);
    }

    #[test]
    fn planned_again_over_its_baseline_an_import_writes_the_same_files() {
        let (_dir, mut s) = project();
        let m = with_board();
        let first = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        crate::write::commit_with(&mut s, "t", first.writes.clone(), first.blobs.clone()).unwrap();
        let rec = crate::import::record::Record {
            findings: None,
            footprints: None,
            texts: Default::default(),
            rounded: Vec::new(),
            source: crate::import::record::SourceKind::Kicad,
            files: Default::default(),
            options: Options::default(),
            ryueda: "0.0.0".into(),
            written: first
                .writes
                .0
                .iter()
                .filter_map(|(p, t)| {
                    Some((
                        p.clone(),
                        blake3::hash(t.as_ref()?.as_bytes()).to_hex().to_string(),
                    ))
                })
                .chain(
                    first
                        .blobs
                        .iter()
                        .map(|(p, b)| (p.clone(), blake3::hash(b).to_hex().to_string())),
                )
                .collect(),
        };
        assert_eq!(
            plan(&s, &id("demo"), &m, &Options::default())
                .unwrap_err()
                .code,
            Code::ImportIdTaken,
            "planned plainly, its own files are taken"
        );
        let base = baseline(&rec);
        let again = plan_over(&s, &id("demo"), &m, &Options::default(), &base).unwrap();
        let puts = |w: &crate::write::Writes| -> BTreeMap<String, String> {
            final_state(w)
                .into_iter()
                .filter_map(|(p, t)| Some((p, t?)))
                .collect()
        };
        assert_eq!(puts(&again.writes), puts(&first.writes));
        assert_eq!(again.blobs, first.blobs);
    }

    fn rect(w: i64, h: i64) -> crate::board::file::Contour {
        use crate::board::file::{Contour, Op};
        Contour {
            start: [0, 0],
            edges: vec![
                Op::Line { to: [w, 0] },
                Op::Line { to: [w, h] },
                Op::Line { to: [0, h] },
                Op::Line { to: [0, 0] },
            ],
        }
    }

    /// Task 7's design with a footprint, and a board: R1 and R2 placed
    /// (R2 on the bottom, turned), a track between them on MID, a via on
    /// MID, a GND pour, a keepout and a class's rules.
    pub(crate) fn with_board() -> Import {
        use crate::board::file::{CopperLayer, Placement, PlacementSide, Track, Via};
        let mut m = two_level_model();
        m.library.footprints.insert(
            "Lib R_0402".into(),
            model::LibFootprint {
                footprint: {
                    let mut f = crate::footprint::tests::r0402();
                    f.models.clear();
                    f
                },
                models: Vec::new(),
            },
        );
        m.library
            .components
            .get_mut("Device R")
            .unwrap()
            .footprints
            .push("Lib R_0402".into());
        let d = m.design.as_mut().unwrap();
        d.classes.insert("Power".into(), String::new());
        let r1 = vec![k("component", "/:r1")];
        let r2 = vec![k("component", "/:r2")];
        let mm = 1_000_000;
        let mut b = model::Board {
            name: "demo".into(),
            outline: rect(30 * mm, 20 * mm),
            cutouts: Vec::new(),
            stackup: None,
            preset: crate::board::preset::by_name("jlc-2l").unwrap().clone(),
            rules: Default::default(),
            class_rules: BTreeMap::new(),
            scoped: BTreeMap::new(),
            severity: BTreeMap::new(),
            checks_off: Vec::new(),
            part_classes: BTreeMap::new(),
            match_groups: BTreeMap::new(),
            rooms: BTreeMap::new(),
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            in_file: Default::default(),
            via_in_pad_from: None,
        };
        b.class_rules.insert(
            "Power".into(),
            crate::board::rules::RuleSet {
                track_width_nm: Some(400_000),
                ..Default::default()
            },
        );
        b.placements.insert(
            r1.clone(),
            Placement {
                at: [5 * mm, 5 * mm],
                ..Default::default()
            },
        );
        b.placements.insert(
            r2.clone(),
            Placement {
                at: [15 * mm, 5 * mm],
                rotation_mdeg: 90_000,
                side: PlacementSide::Bottom,
                ..Default::default()
            },
        );
        b.tracks.insert(
            k("track", "t1"),
            (
                model::NetRef::Pad(r1.clone(), "2".into()),
                Track::straight(
                    String::new(),
                    CopperLayer::Top,
                    250_000,
                    vec![[5 * mm + 510_000, 5 * mm], [10 * mm, 5 * mm]],
                ),
            ),
        );
        b.tracks.insert(
            k("track", "t2"),
            (
                model::NetRef::Pad(vec![k("component", "/:nope")], "1".into()),
                Track::straight(
                    String::new(),
                    CopperLayer::Top,
                    250_000,
                    vec![[0, 0], [mm, 0]],
                ),
            ),
        );
        b.vias.insert(
            k("via", "v1"),
            (
                model::NetRef::Pad(r1, "2".into()),
                Via {
                    backdrill: None,
                    layers: Default::default(),
                    unused: Default::default(),
                    net: String::new(),
                    at: [10 * mm, 5 * mm],
                    drill_nm: 300_000,
                    diameter_nm: 600_000,
                    from: None,
                    to: None,
                    locked: false,
                },
            ),
        );
        b.pours.insert(
            k("pour", "gnd"),
            (
                model::NetRef::Rail("GND".into()),
                crate::board::pour::Pour::whole("", CopperLayer::Bottom),
            ),
        );
        m.boards.insert(k("board", "demo.kicad_pcb"), b);
        m
    }

    #[test]
    fn a_board_is_written_with_its_nets_named_as_the_design_names_them() {
        let (_dir, mut s) = project();
        let m = with_board();
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.writes.paths().contains(&"presets/demo.json"));
        let dropped: Vec<&str> = p
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportDropped)
            .filter_map(|n| n.0.error.details["item"].as_str())
            .collect();
        assert_eq!(dropped, ["t2"]);
        crate::write::commit(&mut s, "import demo", p.writes).unwrap();
        let b = derived("demo", "board", "demo.kicad_pcb");
        let files = &s.project().boards[&b];
        assert_eq!(files.placements.len(), 2);
        assert_eq!(files.tracks.len(), 1);
        assert_eq!(files.vias.len(), 1);
        let t = files.tracks.values().next().unwrap().item.as_ref().unwrap();
        let mid = derived("demo", "net", "/:mid");
        assert_eq!(t.net, mid.as_str());
        let pour = files.pours.values().next().unwrap().item.as_ref().unwrap();
        assert!(pour.net.starts_with("rail:"), "{}", pour.net);
        let rules = files.rules.as_ref().unwrap().item.as_ref().unwrap();
        assert_eq!(rules.classes.len(), 1);
        let check = crate::board::drc::check(s.project(), files).unwrap();
        assert!(
            check
                .findings
                .iter()
                .all(|f| f.code != Code::BoardNetNotFound),
            "{:?}",
            check.findings
        );
    }

    #[test]
    fn models_are_stored_once_by_their_bytes() {
        let (_dir, mut s) = project();
        let step: Arc<[u8]> = Arc::from(crate::library::tests::STEP);
        let mut m = Import::new(SourceKind::Kicad);
        for name in ["Lib A", "Lib B"] {
            let mut f = crate::footprint::tests::r0402();
            f.name = name.into();
            m.library.footprints.insert(
                name.into(),
                LibFootprint {
                    footprint: f,
                    models: vec![(step.clone(), "/x/R_0402.step".into())],
                },
            );
        }
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        assert_eq!(p.blobs.len(), 1);
        assert_eq!(p.blobs[0].0, "library/models/r_0402.step");
        assert_eq!(p.models.0, ["r_0402.step"]);
        crate::write::commit_with(&mut s, "t", p.writes, p.blobs).unwrap();
        // Held now: no blob again.
        let p = plan(&s, &id("demo"), &m, &Options::default()).unwrap();
        assert!(p.blobs.is_empty());
        assert_eq!(p.models.1, 2);
    }
}
