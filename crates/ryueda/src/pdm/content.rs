//! The `ryueda.content.1` hash of a design or a library component
//! (design 629): what a release record says was released.

use super::rules::{self, Rule};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::libcomp::{LibComp, LibRef};
use crate::project::{Manifest, ProjectKind};
use crate::source::Source;

/// The tag every ryueda content hash starts with.
pub const TAG: &str = "ryueda.content.1";

/// BLAKE3 over length-prefixed pieces, as design 44's hash is built.
pub(crate) struct Pieces {
    hasher: blake3::Hasher,
    rule: &'static Rule,
    /// A file hashed is of a kind or a format the rule's versions don't
    /// read, so none of them hashed it.
    too_new: bool,
}

impl Pieces {
    /// Pieces starting with `tag`, hashed by `rule`.
    pub(crate) fn with(tag: &str, rule: &'static Rule) -> Pieces {
        let mut p = Pieces {
            hasher: blake3::Hasher::new(),
            rule,
            too_new: false,
        };
        p.piece(tag.as_bytes());
        p
    }

    pub(crate) fn piece(&mut self, b: &[u8]) {
        self.hasher.update(&(b.len() as u64).to_le_bytes());
        self.hasher.update(b);
    }

    /// The file at `path` as two pieces, its path and its bytes; `false`
    /// when there is none (and nothing hashed).
    pub(crate) fn file(&mut self, src: &dyn Source, path: &str) -> Result<bool> {
        match src.read(path)? {
            Some(b) => {
                self.piece(path.as_bytes());
                self.piece(&b);
                self.too_new |= !self.rule.reads(&b);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// The file at `path`, which must be there.
    pub(crate) fn needed(&mut self, src: &dyn Source, path: &str) -> Result<()> {
        if self.file(src, path)? {
            Ok(())
        } else {
            Err(Error::new(Code::NotFound, format!("no {path}")).with("path", path))
        }
    }

    pub(crate) fn finish(self) -> Hashed {
        Hashed {
            hash: self.hasher.finalize().to_hex().to_string(),
            too_new: self.too_new,
        }
    }
}

/// A content hash by some rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hashed {
    pub(crate) hash: String,
    /// It covers a file no version of that rule could read.
    pub(crate) too_new: bool,
}

/// Where a library object of this project lives.
pub(crate) fn object_path(folder: &str, id: &Id) -> String {
    format!("{}/{folder}/{id}.json", crate::library::DIR)
}

/// The library component `id` of this project, read.
pub(crate) fn libcomp(src: &dyn Source, id: &Id) -> Result<LibComp> {
    let path = object_path(crate::library::COMPONENTS, id);
    let bytes = src
        .read(&path)?
        .ok_or_else(|| Error::new(Code::NotFound, format!("no {path}")).with("path", &path))?;
    crate::doc::read(&bytes, &path, crate::libcomp::KIND, crate::libcomp::FORMAT)
}

/// A reference to an object of this library, or `component_not_released`
/// for one in another project: a library component's objects are its own
/// library's (a design's placements of other projects are their pins,
/// read in [`design`]).
fn local<'a>(r: &'a LibRef, what: &str) -> Result<&'a Id> {
    match &r.library {
        None => Ok(&r.id),
        Some(alias) => Err(not_released(alias, &r.id, what)),
    }
}

/// `component_not_released` for `alias/id`.
pub(crate) fn not_released(alias: &Id, id: &Id, what: &str) -> Error {
    Error::new(
        Code::ComponentNotReleased,
        format!(
            "{what} places {alias}/{id} as it is (working): a release can only pin another project's components at a release label"
        ),
    )
    .with("alias", alias)
    .with("component", id)
}

/// A library component's symbol and footprints, in that order, then its
/// SPICE files and its Touchstone file (ryueda 12.D).
pub(crate) fn objects(h: &mut Pieces, src: &dyn Source, id: &Id, c: &LibComp) -> Result<()> {
    let what = format!("component {id}");
    h.needed(
        src,
        &object_path(crate::library::SYMBOLS, local(&c.symbol, &what)?),
    )?;
    for u in &c.footprints {
        h.needed(
            src,
            &object_path(crate::library::FOOTPRINTS, local(&u.footprint, &what)?),
        )?;
    }
    if !h.rule.sims {
        return Ok(());
    }
    if let Some(m) = c.sim.as_ref().and_then(|s| s.model.as_ref()) {
        for path in spice_files(src, &m.file)? {
            h.needed(src, &path)?;
        }
    }
    if let Some(si) = &c.si {
        h.needed(
            src,
            &crate::source::join(
                crate::library::DIR,
                &crate::source::join(crate::library::TOUCHSTONE, &si.file),
            ),
        )?;
    }
    Ok(())
}

/// Every SPICE file `file` reaches through its includes, as project
/// paths, sorted: the bound file and what it includes, following sections
/// as resolution does (`sim::resolve`): from the bound file's top level,
/// a `.lib <file> <section>` reaches only that section's includes, so a
/// file only an unreached section names isn't needed (#1484). A missing
/// one is `not_found`; a path with a folder is skipped, since `release
/// check` refuses its component's `sim_model_path` first.
pub(crate) fn spice_files(src: &dyn Source, file: &str) -> Result<Vec<String>> {
    let dir = format!("{}/{}", crate::library::DIR, crate::library::SPICE);
    let mut seen: std::collections::BTreeSet<(String, Option<String>)> = Default::default();
    let mut files = std::collections::BTreeSet::new();
    let mut todo: Vec<(String, Option<String>)> = vec![(file.to_owned(), None)];
    while let Some((f, section)) = todo.pop() {
        if f.contains(['/', '\\', ':']) || !seen.insert((f.clone(), section.clone())) {
            continue;
        }
        let path = format!("{dir}/{f}");
        let bytes = src
            .read(&path)?
            .ok_or_else(|| Error::new(Code::NotFound, format!("no {path}")).with("path", &path))?;
        files.insert(f);
        let visible = |s: &Option<String>| match (&section, s) {
            (None, None) => true,
            (Some(want), Some(s)) => want.eq_ignore_ascii_case(s),
            _ => false,
        };
        for inc in ryu_spice::deck::read(&bytes).includes {
            if visible(&inc.within) {
                todo.push((inc.path, inc.section));
            }
        }
    }
    Ok(files.into_iter().map(|f| format!("{dir}/{f}")).collect())
}

/// The content hash of `part` in the project `src` holds: a design's in
/// a design project, a library component's in a library project. Its
/// pieces are the tag, the default unit, then the part's files, each as
/// its path and its bytes.
pub fn hash(src: &dyn Source, part: &Id) -> Result<String> {
    hash_by(src, part, rules::today()).map(|h| h.hash)
}

/// [`hash`] by `rule`.
pub(crate) fn hash_by(src: &dyn Source, part: &Id, rule: &'static Rule) -> Result<Hashed> {
    let m = crate::pdm::manifest(src)?;
    let mut h = Pieces::with(TAG, rule);
    h.piece(
        serde_json::to_string(&m.default_unit)
            .expect("a unit")
            .as_bytes(),
    );
    match m.project_kind {
        ProjectKind::Library => {
            let c = libcomp(src, part)?;
            h.needed(src, &object_path(crate::library::COMPONENTS, part))?;
            objects(&mut h, src, part, &c)?;
        }
        ProjectKind::Design => design(&mut h, src, &m, part)?,
    }
    Ok(h.finish())
}

/// The tag every board content hash starts with (design 1035).
pub const BOARD_TAG: &str = "ryueda.board-content.1";

/// The content hash of the bare board `id` in the design project `src`
/// holds (design 1035, plan 14.D): the default unit, its files by path,
/// its resolved preset, its design's occurrences' references,
/// designators, values and pad nets, and each footprint it places, in the
/// order first placed: what its shapes and its fabrication read. A design
/// that doesn't flatten gives that error.
pub fn board_hash(src: &dyn Source, id: &Id) -> Result<String> {
    board_hash_by(src, id, rules::today()).map(|h| h.hash)
}

/// [`board_hash`] by `rule`.
pub(crate) fn board_hash_by(src: &dyn Source, id: &Id, rule: &'static Rule) -> Result<Hashed> {
    let m = crate::pdm::manifest(src)?;
    let mut h = Pieces::with(BOARD_TAG, rule);
    h.piece(
        serde_json::to_string(&m.default_unit)
            .expect("a unit")
            .as_bytes(),
    );
    let dir = format!("{}/{id}", crate::board::BOARDS);
    let mut paths = Vec::new();
    if src.is_dir(&dir)? {
        listed(src, &dir, &mut paths)?;
    }
    paths.sort();
    if paths.is_empty() {
        return Err(Error::new(Code::NotFound, format!("no board {id}")).with("part", id));
    }
    for p in &paths {
        h.needed(src, p)?;
    }
    // The project's own folder: its libraries' relative paths resolve
    // there, wherever this process runs (a Git hook runs at the
    // repository's top, #1410). A source that doesn't say its folder
    // resolves no library, and never this process's folder's (#2270).
    let none = std::collections::BTreeMap::new();
    let p = match src.root() {
        Some(root) => {
            let pins = crate::pin::Pins::default();
            crate::project::Project::load_from(&root, src, &none, &pins)?
        }
        None => {
            let root = std::path::Path::new("");
            let p = crate::project::Project::load_from(root, src, &none, &crate::pin::NoPins)?;
            if let Some(f) = p
                .faults()
                .iter()
                .find(|f| f.error.code == Code::NotAGitRepo)
            {
                return Err(f.error.clone());
            }
            p
        }
    };
    let bid = Id::parse(id.as_str(), "board")?;
    let b = p
        .boards
        .get(&bid)
        .ok_or_else(|| Error::new(Code::NotFound, format!("no board {id}")).with("part", id))?;
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    // Never the built-in presets' constants: they change between versions,
    // and what a released board was hashed with may not (#2266).
    h.piece(rule.preset(&p.presets, &file.preset).as_bytes());
    let (_, occs) = crate::board::occ::occurrences(&p, &file.design)?;
    let mut footprints: Vec<(&str, Option<&crate::footprint::Footprint>)> = Vec::new();
    for o in &occs {
        h.piece(o.reference.as_bytes());
        h.piece(o.refdes.as_deref().unwrap_or("-").as_bytes());
        h.piece(o.value.as_deref().unwrap_or("-").as_bytes());
        for (pad, net) in &o.nets {
            h.piece(pad.as_bytes());
            h.piece(net.as_bytes());
        }
        if let Some(r) = o.footprint_ref.as_deref()
            && !footprints.iter().any(|(x, _)| *x == r)
        {
            footprints.push((r, o.footprint));
        }
    }
    for (r, f) in footprints {
        h.piece(r.as_bytes());
        match f {
            Some(f) => {
                h.piece(
                    crate::canonical::to_string(&serde_json::to_value(f).expect("a footprint"))
                        .as_bytes(),
                );
                h.too_new |=
                    !rule.reads_format(crate::footprint::KIND, crate::footprint::format_of(f));
            }
            None => h.piece(b"-"),
        }
    }
    Ok(h.finish())
}

/// Every file under `dir`, by path.
fn listed(src: &dyn Source, dir: &str, out: &mut Vec<String>) -> Result<()> {
    for (name, kind) in src.list(dir)? {
        let at = format!("{dir}/{name}");
        match kind {
            crate::source::Kind::Dir => listed(src, &at, out)?,
            crate::source::Kind::File => out.push(at),
            _ => {}
        }
    }
    Ok(())
}

/// The blocks a design reaches from its root block through instances,
/// in ID order: what its content hash and readiness read.
pub(crate) fn reached(
    conn: &crate::design::Connectivity,
    root: &Id,
) -> std::collections::BTreeSet<Id> {
    let mut reached = std::collections::BTreeSet::new();
    let mut todo = vec![root.clone()];
    while let Some(b) = todo.pop() {
        if !reached.insert(b.clone()) {
            continue;
        }
        if let Some(files) = conn.blocks.get(&b) {
            todo.extend(
                files
                    .instances
                    .values()
                    .filter_map(|i| i.item.as_ref().ok())
                    .map(|i| i.of.clone()),
            );
        }
    }
    reached
}

/// The design `part`'s file, read.
pub(crate) fn design_of(src: &dyn Source, part: &Id) -> Result<(String, crate::conn::Design)> {
    use crate::conn::{DESIGN_KIND, DESIGNS};
    let at = crate::design::top_path(DESIGNS, part);
    let bytes = src
        .read(&at)?
        .ok_or_else(|| Error::new(Code::NotFound, format!("no design {part}")).with("path", &at))?;
    let d = crate::doc::read(&bytes, &at, DESIGN_KIND, crate::conn::newest(DESIGN_KIND))?;
    Ok((at, d))
}

/// A design's pieces (design 629's "Content hashes"): the manifest's
/// properties and schematic settings, the design file, each block it
/// reaches from its root in ID order (`block.json`, its components,
/// nets and instances by name, `layout.json`), the rails and classes
/// those name, `erc.json`, then each `self` library component placed,
/// in the order first placed, with its symbol and footprints.
fn design(h: &mut Pieces, src: &dyn Source, m: &Manifest, part: &Id) -> Result<()> {
    use crate::conn::{BLOCK_FILE, BLOCKS, CLASSES, COMPONENTS, INSTANCES, NETS, Node, RAILS};
    use std::collections::BTreeSet;
    h.piece(
        crate::canonical::to_string(&serde_json::json!({
            "properties": m.properties, "schematic": m.schematic,
        }))
        .as_bytes(),
    );
    let (at, d) = design_of(src, part)?;
    h.needed(src, &at)?;
    let conn = crate::design::load(src)?;
    let reached = reached(&conn, &d.root);
    let (mut rails, mut classes) = (BTreeSet::new(), BTreeSet::new());
    let mut placed: Vec<Id> = Vec::new();
    let mut others: Vec<(Id, Id)> = Vec::new();
    let what = format!("design {part}");
    let mut rail = |n: &Node| {
        if let Node::Rail(r) = n {
            rails.insert(r.clone());
        }
    };
    for b in &reached {
        let dir = format!("{BLOCKS}/{b}");
        h.needed(src, &format!("{dir}/{BLOCK_FILE}"))?;
        for sub in [COMPONENTS, NETS, INSTANCES] {
            let at = format!("{dir}/{sub}");
            let mut names: Vec<String> = src
                .list(&at)?
                .into_iter()
                .filter(|(n, k)| *k == crate::source::Kind::File && n.ends_with(".json"))
                .map(|(n, _)| n)
                .collect();
            names.sort();
            for n in names {
                h.needed(src, &format!("{at}/{n}"))?;
            }
        }
        h.file(src, &format!("{dir}/{}", crate::schem::LAYOUT))?;
        let Some(files) = conn.blocks.get(b) else {
            continue;
        };
        for c in files
            .components
            .values()
            .filter_map(|c| c.item.as_ref().ok())
        {
            c.pins.values().for_each(&mut rail);
            match &c.of.library {
                None if !placed.contains(&c.of.id) => placed.push(c.of.id.clone()),
                None => {}
                Some(alias) => {
                    let k = (alias.clone(), c.of.id.clone());
                    if !others.contains(&k) {
                        others.push(k);
                    }
                }
            }
        }
        for i in files
            .instances
            .values()
            .filter_map(|i| i.item.as_ref().ok())
        {
            i.ports.values().for_each(&mut rail);
        }
        for n in files.nets.values().filter_map(|n| n.item.as_ref().ok()) {
            if let Some(c) = &n.class {
                classes.insert(c.clone());
            }
        }
    }
    for r in &rails {
        if let Some(Ok(rail)) = conn.rails.get(r).map(|l| l.item.as_ref())
            && let Some(c) = &rail.class
        {
            classes.insert(c.clone());
        }
    }
    // A missing rail or class is no piece: a dangling name is ERC's fault,
    // and the name is in the bytes of what names it.
    for r in &rails {
        h.file(src, &crate::design::top_path(RAILS, r))?;
    }
    for c in &classes {
        h.file(src, &crate::design::top_path(CLASSES, c))?;
    }
    h.file(src, crate::project::ERC)?;
    for id in &placed {
        let c = libcomp(src, id)?;
        h.needed(src, &object_path(crate::library::COMPONENTS, id))?;
        objects(h, src, id, &c)?;
    }
    // Each other project's component placed, in the order first placed:
    // its pin (design 629). A same-repository pin names one immutable
    // record by (project, component, label); another repository's adds
    // the content hash `ryueda.lock` holds for it.
    for (alias, id) in &others {
        let pin = m
            .libraries
            .get(alias)
            .and_then(|a| Some((a, a.labels.get(id)?, a.project.as_ref()?)));
        let Some((a, label, project)) = pin else {
            return Err(not_released(alias, id, &what));
        };
        h.piece(b"pin");
        h.piece(project.to_string().as_bytes());
        h.piece(id.as_str().as_bytes());
        h.piece(label.as_bytes());
        if a.url.is_some() {
            h.piece(foreign_content(src, project, id, label)?.as_bytes());
        }
    }
    // Each board whose design is this one, in board ID order (design
    // 1035, plan 14.D): a design without boards keeps its hash.
    if h.rule.boards {
        for b in boards_of(src, part)? {
            h.piece(b"board");
            h.piece(b.as_str().as_bytes());
            let board = board_hash_by(src, &b, h.rule)?;
            h.piece(board.hash.as_bytes());
            h.too_new |= board.too_new;
        }
    }
    // Each testbench whose design is this one, by path (design 1144,
    // 12.C, Q3): a changed testbench is a new revision of its design,
    // and a design without testbenches keeps its hash.
    if h.rule.sims {
        for at in sims_of(src, part)? {
            h.piece(b"sim");
            h.needed(src, &at)?;
        }
    }
    Ok(())
}

/// Whether the JSON file `bytes` names `part` as its `design`.
fn names_design(bytes: &[u8], part: &Id) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .is_some_and(|v| v["design"].as_str() == Some(part.as_str()))
}

/// The boards whose design is `part`, in ID order.
pub(crate) fn boards_of(src: &dyn Source, part: &Id) -> Result<Vec<Id>> {
    use crate::board::{BOARD_FILE, BOARDS};
    let mut out: Vec<Id> = Vec::new();
    if !src.is_dir(BOARDS)? {
        return Ok(out);
    }
    for (name, kind) in src.list(BOARDS)? {
        if kind == crate::source::Kind::Dir
            && let Some(bytes) = src.read(&format!("{BOARDS}/{name}/{BOARD_FILE}"))?
            && names_design(&bytes, part)
            && let Ok(id) = Id::parse(&name, "part")
        {
            out.push(id);
        }
    }
    out.sort();
    Ok(out)
}

/// The testbenches whose design is `part`, as paths, sorted.
pub(crate) fn sims_of(src: &dyn Source, part: &Id) -> Result<Vec<String>> {
    let sims = crate::sim::bench::SIMS;
    let mut out: Vec<String> = Vec::new();
    if !src.is_dir(sims)? {
        return Ok(out);
    }
    for (name, kind) in src.list(sims)? {
        let at = format!("{sims}/{name}");
        if kind == crate::source::Kind::File
            && name.ends_with(".json")
            && let Some(bytes) = src.read(&at)?
            && names_design(&bytes, part)
        {
            out.push(at);
        }
    }
    out.sort();
    Ok(out)
}

/// The content hash `ryueda.lock` (in `src`) holds for `project`'s
/// `id`@`label`: `dependency_unlocked` when it holds none.
fn foreign_content(
    src: &dyn Source,
    project: &crate::id::ProjectId,
    id: &Id,
    label: &str,
) -> Result<String> {
    use crate::project::{LOCK, LOCK_KIND};
    let lock = src
        .read(LOCK)?
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| crate::canonical::parse(&t).ok())
        .and_then(|v| ryu_doc::lock::Lock::from_json_as(&v, LOCK_KIND).ok());
    lock.as_ref()
        .and_then(|l| l.label(project, id, label))
        .map(|l| l.content.clone())
        .ok_or_else(|| {
            Error::new(
                Code::DependencyUnlocked,
                format!("{id}@{label} of {project} isn't in {LOCK}: write it again (`ryueda lib update --offline`)"),
            )
            .with("project", project)
            .with("component", id)
            .with("label", label)
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pdm::tests::{board, id};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    /// The test design project with board `main` on design `d`, R1 placed
    /// (plan 14.D).
    pub(crate) fn breakout_with_board_source() -> BTreeMap<String, Vec<u8>> {
        let mut f = board(ProjectKind::Design);
        f.insert(
            "boards/main/board.json".into(),
            br#"{"design":"d","format":1,"kind":"ryueda.board","name":"Main","outline":{"edges":[{"to":[10000000,0],"type":"line"},{"to":[10000000,10000000],"type":"line"},{"to":[0,10000000],"type":"line"},{"to":[0,0],"type":"line"}],"start":[0,0]},"preset":"jlc-2l"}"#.to_vec(),
        );
        f.insert(
            "boards/main/placements/r1.json".into(),
            br#"{"at":[2000000,2000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0}"#
                .to_vec(),
        );
        f
    }

    #[test]
    fn a_designs_hash_covers_its_boards_only_when_it_has_them() {
        let with = breakout_with_board_source();
        let plain = board(ProjectKind::Design);
        let d = id("d");
        let first = hash(&with, &d).unwrap();
        assert_ne!(first, hash(&plain, &d).unwrap(), "its board is a piece");
        // A board edit modifies the design too.
        let mut moved = with.clone();
        let path = "boards/main/placements/r1.json";
        let mut v: Value = serde_json::from_slice(&moved[path]).unwrap();
        v["at"] = json!([1, 2]);
        moved.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
        assert_ne!(hash(&moved, &d).unwrap(), first);
        // A board of another design isn't.
        let mut other = plain.clone();
        let mut b: Value = serde_json::from_slice(&with["boards/main/board.json"]).unwrap();
        b["design"] = json!("other");
        other.insert(
            "boards/main/board.json".into(),
            crate::canonical::to_string(&b).into_bytes(),
        );
        assert_eq!(hash(&other, &d).unwrap(), hash(&plain, &d).unwrap());
    }

    #[test]
    fn a_designs_hash_covers_its_testbenches_only_when_it_has_them() {
        let plain = board(ProjectKind::Design);
        let d = id("d");
        let first = hash(&plain, &d).unwrap();
        let bench = |design: &str, ground: &str| {
            crate::canonical::to_string(&json!({"kind": "ryueda.sim", "format": 1,
                "name": "I2C", "design": design, "ground": ground}))
            .into_bytes()
        };
        let mut with = plain.clone();
        with.insert("sims/i2c.json".into(), bench("d", "rail:gnd"));
        let second = hash(&with, &d).unwrap();
        assert_ne!(second, first, "its testbench is a piece");
        // A testbench edit revises the design.
        with.insert("sims/i2c.json".into(), bench("d", "sda"));
        assert_ne!(hash(&with, &d).unwrap(), second);
        // Another design's testbench, or a file that isn't one, doesn't.
        let mut other = plain.clone();
        other.insert("sims/i2c.json".into(), bench("other", "rail:gnd"));
        other.insert("sims/notes.txt".into(), b"notes".to_vec());
        assert_eq!(hash(&other, &d).unwrap(), first);
    }

    #[test]
    fn a_boards_hash_covers_its_files_preset_and_occurrences_only() {
        let base = breakout_with_board_source();
        let h = |f: &BTreeMap<String, Vec<u8>>| board_hash(f, &id("main")).unwrap();
        let first = h(&base);
        assert_eq!(h(&base), first, "deterministic");
        let edited = |path: &str, edit: &dyn Fn(&mut Value)| {
            let mut f = base.clone();
            let mut v: Value = serde_json::from_slice(&f[path]).unwrap();
            edit(&mut v);
            f.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
            h(&f)
        };
        // A placement moved, a value on silk, a pin's net: revised.
        assert_ne!(
            edited("boards/main/placements/r1.json", &|v| v["at"] =
                json!([1, 2])),
            first
        );
        assert_ne!(
            edited("blocks/top/components/r1.json", &|v| v["value"] =
                json!("22k")),
            first
        );
        assert_ne!(
            edited("blocks/top/components/r1.json", &|v| v["pins"]["1"] =
                json!("nc")),
            first
        );
        // The component's MPN and a style: not.
        assert_eq!(
            edited("library/components/r_100k.json", &|v| v["mpn"] =
                json!("OTHER")),
            first
        );
        let mut styled = base.clone();
        styled.insert("style.json".into(), b"{}".to_vec());
        assert_eq!(h(&styled), first);
        assert!(board_hash(&base, &id("nope")).is_err());
    }

    #[test]
    fn a_pin_is_a_piece_and_an_unpinned_component_has_no_hash() {
        let f = board(ProjectKind::Design);
        let plain = hash(&f, &id("d")).unwrap();
        let path = "blocks/top/components/r1.json";
        let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
        v["of"] = serde_json::json!({"library": "passives", "id": "r_100k"});
        let mut g = f.clone();
        g.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
        let with_pin = |label: Option<&str>, url: bool, lock: Option<&str>| {
            let mut h = g.clone();
            let mut m = Manifest::read(&h["ryueda.json"]).unwrap();
            let mut a = crate::project::Alias::local("../passives");
            if let Some(l) = label {
                a.project = Some(crate::project::tests::pid(2));
                a.labels.insert(id("r_100k"), l.into());
            }
            if url {
                a.url = Some("file:///libs".into());
                a.path = String::new();
            }
            m.libraries.insert(id("passives"), a);
            h.insert("ryueda.json".into(), m.to_text().into_bytes());
            if let Some(content) = lock {
                let mut l = ryu_doc::lock::Lock::default();
                let mut locked = ryu_doc::lock::Locked {
                    url: "file:///libs".into(),
                    ..Default::default()
                };
                locked.labels.insert(
                    (id("r_100k"), "A".into()),
                    ryu_doc::lock::LockedLabel {
                        commit: "a".repeat(40),
                        content: content.repeat(64),
                    },
                );
                l.projects.insert(crate::project::tests::pid(2), locked);
                h.insert(
                    crate::project::LOCK.into(),
                    crate::canonical::to_string(&l.to_json_as(crate::project::LOCK_KIND))
                        .into_bytes(),
                );
            }
            hash(&h, &id("d"))
        };
        assert_eq!(
            with_pin(None, false, None).unwrap_err().code,
            Code::ComponentNotReleased
        );
        let a = with_pin(Some("A"), false, None).unwrap();
        let b = with_pin(Some("B"), false, None).unwrap();
        assert_ne!(a, b, "the label is a piece");
        assert_ne!(a, plain);
        // Another repository's: the locked content hash is a piece too.
        assert_eq!(
            with_pin(Some("A"), true, None).unwrap_err().code,
            Code::DependencyUnlocked
        );
        let c = with_pin(Some("A"), true, Some("c")).unwrap();
        let d = with_pin(Some("A"), true, Some("d")).unwrap();
        assert_ne!(c, d);
        assert_ne!(c, a);
        // A design without pins hashes as it did (its golden doesn't move).
        assert_eq!(hash(&f, &id("d")).unwrap(), plain);
    }

    #[test]
    fn a_components_hash_covers_it_its_symbol_and_footprints_only() {
        let l = board(ProjectKind::Library);
        let h = hash(&l, &id("r_100k")).unwrap();
        assert_eq!(h.len(), 64);
        assert_eq!(hash(&l, &id("r_100k")).unwrap(), h, "deterministic");
        let moved = |path: &str, key: &str| {
            let mut f = l.clone();
            let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
            v[key] = serde_json::json!("99k");
            f.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
            hash(&f, &id("r_100k")).unwrap() != h
        };
        assert!(moved("library/components/r_100k.json", "value"));
        assert!(moved("library/symbols/r.json", "zz_test"));
        assert!(moved(
            "library/footprints/r_0402_1005metric.json",
            "zz_test"
        ));
        // Standards, style and sourcing judge or draw it; they don't change it.
        let mut f = l.clone();
        f.insert("style.json".into(), b"{}\n".to_vec());
        f.insert("parts.json".into(), b"{}\n".to_vec());
        f.insert("library/standards.json".into(), b"{}\n".to_vec());
        assert_eq!(hash(&f, &id("r_100k")).unwrap(), h);
        // The unit is a piece.
        let mut inch = l.clone();
        let m = Manifest::new(
            crate::project::tests::pid(1),
            crate::units::Unit::In,
            ProjectKind::Library,
        );
        inch.insert("ryueda.json".into(), m.to_text().into_bytes());
        assert_ne!(hash(&inch, &id("r_100k")).unwrap(), h);
        assert_eq!(hash(&l, &id("nope")).unwrap_err().code, Code::NotFound);
    }

    #[test]
    fn a_bound_model_file_is_part_of_a_components_content() {
        let mut f = board(ProjectKind::Library);
        let unbound = hash(&f, &id("r_100k")).unwrap();
        let path = "library/components/r_100k.json";
        let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
        v["format"] = 3.into();
        v["sim"] = serde_json::json!({"model": {"file": "a.lib", "name": "X"}, "pins": ["1", "2"]});
        f.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
        f.insert("library/spice/a.lib".into(), b".include b.lib\n".to_vec());
        f.insert(
            "library/spice/b.lib".into(),
            b".subckt X 1 2\n.ends\n".to_vec(),
        );
        let bound = hash(&f, &id("r_100k")).unwrap();
        assert_ne!(bound, unbound);
        // A file it includes is a piece too.
        f.insert(
            "library/spice/b.lib".into(),
            b".subckt X 1 2\n* changed\n.ends\n".to_vec(),
        );
        assert_ne!(hash(&f, &id("r_100k")).unwrap(), bound);
        // A file nothing binds is no piece.
        let now = hash(&f, &id("r_100k")).unwrap();
        f.insert("library/spice/other.lib".into(), b".model Y D\n".to_vec());
        assert_eq!(hash(&f, &id("r_100k")).unwrap(), now);
        f.remove("library/spice/b.lib");
        assert_eq!(hash(&f, &id("r_100k")).unwrap_err().code, Code::NotFound);
    }

    #[test]
    fn a_bound_touchstone_file_is_part_of_a_components_content() {
        let mut f = board(ProjectKind::Library);
        let unbound = hash(&f, &id("r_100k")).unwrap();
        let path = "library/components/r_100k.json";
        let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
        v["format"] = 4.into();
        v["si"] = serde_json::json!({"file": "r.s2p", "ports": [
            {"pin": "1", "side": "a"}, {"pin": "2", "side": "b"}]});
        f.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
        f.insert(
            "library/touchstone/r.s2p".into(),
            b"# Hz S RI\n1 0 0 1 0 1 0 0 0\n".to_vec(),
        );
        let bound = hash(&f, &id("r_100k")).unwrap();
        assert_ne!(bound, unbound);
        f.insert(
            "library/touchstone/r.s2p".into(),
            b"# Hz S RI\n1 0 0 0.9 0 0.9 0 0 0\n".to_vec(),
        );
        assert_ne!(hash(&f, &id("r_100k")).unwrap(), bound);
        f.remove("library/touchstone/r.s2p");
        assert_eq!(hash(&f, &id("r_100k")).unwrap_err().code, Code::NotFound);
    }

    /// A vendor's corner library bound through one section: a file only
    /// another section includes isn't needed, nor hashed (#1484).
    #[test]
    fn includes_of_unreached_sections_arent_needed() {
        let mut f = board(ProjectKind::Library);
        let path = "library/components/r_100k.json";
        let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
        v["format"] = 3.into();
        v["sim"] = serde_json::json!({"model": {"file": "a.lib", "name": "X"}, "pins": ["1", "2"]});
        f.insert(path.into(), crate::canonical::to_string(&v).into_bytes());
        f.insert(
            "library/spice/a.lib".into(),
            b".lib corners.lib TT\n".to_vec(),
        );
        f.insert(
            "library/spice/corners.lib".into(),
            b".lib TT\n.include tt.lib\n.endl\n.lib FF\n.include ff_extra.lib\n.endl\n".to_vec(),
        );
        f.insert(
            "library/spice/tt.lib".into(),
            b".subckt X 1 2\n.ends\n".to_vec(),
        );
        // ff_extra.lib isn't shipped: the hash still holds.
        let h = hash(&f, &id("r_100k")).unwrap();
        assert_eq!(
            spice_files(&f, "a.lib").unwrap(),
            ["a.lib", "corners.lib", "tt.lib"].map(|n| format!("library/spice/{n}"))
        );
        // tt.lib, reached through TT, is a piece.
        f.insert(
            "library/spice/tt.lib".into(),
            b".subckt X 1 2\n* changed\n.ends\n".to_vec(),
        );
        assert_ne!(hash(&f, &id("r_100k")).unwrap(), h);
    }

    #[test]
    fn a_designs_hash_covers_what_it_reaches_and_not_style_or_sourcing() {
        let f = board(ProjectKind::Design);
        let h = hash(&f, &id("d")).unwrap();
        assert_eq!(hash(&f, &id("d")).unwrap(), h);
        let with = |path: &str, bytes: &[u8]| {
            let mut g = f.clone();
            g.insert(path.into(), bytes.to_vec());
            hash(&g, &id("d")).unwrap()
        };
        let edit = |path: &str, key: &str, value: serde_json::Value| {
            let mut v: serde_json::Value = serde_json::from_slice(&f[path]).unwrap();
            v[key] = value;
            with(path, crate::canonical::to_string(&v).as_bytes())
        };
        // What the design is: its file, its blocks' files, the rails and
        // classes they name, the self objects placed, erc.json.
        assert_ne!(edit("designs/d.json", "name", "Other".into()), h);
        assert_ne!(
            edit("blocks/top/components/r1.json", "refdes", "R9".into()),
            h
        );
        assert_ne!(edit("rails/v3v3.json", "voltage", "5 V".into()), h);
        assert_ne!(
            edit("library/components/r_100k.json", "value", "99k".into()),
            h
        );
        assert_ne!(
            with("erc.json", b"{\"format\": 1, \"kind\": \"ryueda.erc\"}\n"),
            h
        );
        // A rail no block names, style, sourcing and lint don't move it.
        assert_eq!(
            with(
                "rails/spare.json",
                b"{\"format\": 1, \"kind\": \"ryueda.rail\", \"name\": \"SPARE\"}\n"
            ),
            h
        );
        assert_eq!(with("style.json", b"{}\n"), h);
        assert_eq!(with("parts.json", b"{}\n"), h);
        assert_eq!(with("lint.json", b"{}\n"), h);
        // Another project's component at working has no hash.
        let mut v: serde_json::Value =
            serde_json::from_slice(&f["blocks/top/components/r1.json"]).unwrap();
        v["of"] = serde_json::json!({"library": "passives", "id": "r_100k"});
        let mut g = f.clone();
        g.insert(
            "blocks/top/components/r1.json".into(),
            crate::canonical::to_string(&v).into_bytes(),
        );
        assert_eq!(
            hash(&g, &id("d")).unwrap_err().code,
            Code::ComponentNotReleased
        );
    }
}
