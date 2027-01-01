//! Every board's folder read from a [`Source`]: `board.json` and
//! `placements/*.json`, each with what its own checks find, and the
//! folder's revision (a set hash of its files' own hashes).

use super::file::*;
use crate::design::piece;
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::library::Loaded;
use crate::pmap::PMap;
use crate::source::{Kind, Source, join};
use std::collections::BTreeMap;

/// One board's files as read.
#[derive(Clone, Debug)]
pub struct BoardFiles {
    pub id: Id,
    /// BLAKE3 over the folder's files' paths and hashes ([`revision_of`]):
    /// board writes are guarded by it.
    pub revision: String,
    /// Each file's own hash ([`file_hash`]), by its path within the
    /// folder (`tracks/t1.json`): a write rehashes only what it wrote.
    pub hashes: PMap<String, [u8; 32]>,
    /// The hashes' [`digest_of`], kept so a write updates it.
    pub digest: [u8; 32],
    pub board: Loaded<Board>,
    /// By occurrence (`s1/u1`).
    pub placements: PMap<String, Loaded<Placement>>,
    /// By ID.
    pub tracks: PMap<Id, Loaded<Track>>,
    pub vias: PMap<Id, Loaded<Via>>,
    pub holes: PMap<Id, Loaded<Hole>>,
    /// `rules.json`, when the board has one (design 924).
    pub rules: Option<Loaded<super::rules::RulesFile>>,
    /// By ID (ryueda 7.C).
    pub keepouts: PMap<Id, Loaded<super::keepout::Keepout>>,
    /// By ID (ryueda 7.C).
    pub drawings: PMap<Id, Loaded<super::drawing::Graphic>>,
    /// By ID (ryueda 7.D).
    pub pours: PMap<Id, Loaded<super::pour::Pour>>,
    /// By ID (ryueda 12.D).
    pub channels: PMap<Id, Loaded<crate::si::channel::Channel>>,
    /// By ID (ryueda 20.D).
    pub documents: PMap<Id, Loaded<super::document::Document>>,
    /// By ID (ryueda 16.E).
    pub rooms: PMap<Id, Loaded<super::room::Room>>,
    /// `lint.json`, the board's lint preferences, when it has one (ryueda
    /// 16.H).
    pub lint: Option<Loaded<super::lint::Prefs>>,
}

fn unknown(path: &str) -> Fault {
    Fault::warning(
        Code::UnknownFile,
        format!("{path} isn't a file ryueda's boards hold"),
    )
    .with("path", path)
}

/// Board files read before, by their bytes (ryueda 7.E): a session's
/// sources share one buffer per file while it is unchanged, so the
/// buffer itself is the key (held, so its address can't be reused while
/// the entry lives) and nothing is hashed. Each load keeps the entries it
/// used and drops the rest, so the cache holds about one project's board
/// files; loads side by side only miss more.
struct Parsed {
    now: std::collections::HashMap<Key, Entry>,
    next: std::collections::HashMap<Key, Entry>,
}

type Key = (usize, usize, &'static str);
type Entry = (
    std::sync::Arc<[u8]>,
    std::sync::Arc<dyn std::any::Any + Send + Sync>,
);

static PARSED: std::sync::Mutex<Option<Parsed>> = std::sync::Mutex::new(None);

/// `bytes` read as a `T` of `kind`, or the copy parsed from the same
/// buffer before. Errors aren't kept: they parse again.
fn parse<T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(
    bytes: &std::sync::Arc<[u8]>,
    path: &str,
    kind: &'static str,
    newest: u64,
) -> Result<T> {
    let key = (bytes.as_ptr() as usize, bytes.len(), kind);
    {
        let mut g = PARSED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = g.as_mut() {
            let hit = c.next.get(&key).or_else(|| c.now.get(&key)).cloned();
            if let Some((b, v)) = hit
                && let Some(t) = v.downcast_ref::<T>()
            {
                let t = t.clone();
                c.next.insert(key, (b, v));
                return Ok(t);
            }
        }
    }
    let t: T = doc::read(bytes, path, kind, newest)?;
    let mut g = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    let c = g.get_or_insert_with(|| Parsed {
        now: Default::default(),
        next: Default::default(),
    });
    c.next
        .insert(key, (bytes.clone(), std::sync::Arc::new(t.clone())));
    Ok(t)
}

/// Ends a load: what it used is what the next one looks in first.
fn parsed_done() {
    let mut g = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = g.as_mut() {
        c.now = std::mem::take(&mut c.next);
    }
}

fn read(src: &dyn Source, path: &str) -> Result<std::sync::Arc<[u8]>> {
    src.read_shared(path)?
        .ok_or_else(|| Error::new(Code::NotFound, format!("{path} vanished")))
}

/// Every board under `boards/`, and the faults of files that aren't a
/// board's. A folder with no files (what undoing a creation leaves) is
/// no board.
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, BoardFiles>, Vec<Fault>)> {
    // No project's presets here: a board on one reads as the default's
    // copper (the project loads presets first, `load_parts`; #1617).
    let (boards, faults) = load_parts(src, &Default::default())?;
    Ok((boards, faults.into_values().flatten().collect()))
}

/// The boards by ID, and each entry of `boards/`'s own faults by its
/// name ([`load_parts`]).
pub type Parts = (BTreeMap<Id, BoardFiles>, BTreeMap<String, Vec<Fault>>);

/// [`load`], with the faults of each entry of `boards/` apart, by its
/// name (ryueda 21.B): a write re-judges only the boards it wrote, and
/// the entries concatenate in name order, as `boards/` lists them.
pub fn load_parts(src: &dyn Source, presets: &super::preset::Presets) -> Result<Parts> {
    let mut boards = BTreeMap::new();
    let mut faults = BTreeMap::new();
    for (name, kind) in src.list(BOARDS)? {
        let (b, f) = load_entry(src, &name, kind, presets)?;
        if let Some(b) = b {
            boards.insert(b.id.clone(), b);
        }
        faults.insert(name, f);
    }
    parsed_done();
    Ok((boards, faults))
}

/// One entry of `boards/`: its board, if it is one with files, and its
/// faults.
pub fn load_entry(
    src: &dyn Source,
    name: &str,
    kind: Kind,
    presets: &super::preset::Presets,
) -> Result<(Option<BoardFiles>, Vec<Fault>)> {
    let dir = join(BOARDS, name);
    let mut faults = Vec::new();
    let id = match (kind, Id::parse(name, "board")) {
        (Kind::Dir, Ok(id)) => id,
        _ => {
            faults.push(unknown(&dir));
            return Ok((None, faults));
        }
    };
    let b = load_one(src, id, &dir, &mut faults, presets)?;
    Ok((b, faults))
}

fn board_faults(b: &Board, path: &str) -> Vec<Fault> {
    super::outline::judge(b)
        .into_iter()
        .chain(b.stackup.iter().flat_map(super::stackup::judge))
        .map(|f| f.with("path", path))
        .collect()
}

fn load_one(
    src: &dyn Source,
    id: Id,
    dir: &str,
    faults: &mut Vec<Fault>,
    presets: &super::preset::Presets,
) -> Result<Option<BoardFiles>> {
    let mut hashes: BTreeMap<String, [u8; 32]> = BTreeMap::new();
    let mut board = None;
    let mut placements = BTreeMap::new();
    let mut tracks = BTreeMap::new();
    let mut vias = BTreeMap::new();
    let mut holes = BTreeMap::new();
    let mut rules = None;
    let mut lint = None;
    let mut keepouts = BTreeMap::new();
    let mut rooms = BTreeMap::new();
    let mut drawings = BTreeMap::new();
    let mut pours = BTreeMap::new();
    let mut channels = BTreeMap::new();
    let mut documents = BTreeMap::new();
    let mut any = false;
    for (name, kind) in src.list(dir)? {
        let path = join(dir, &name);
        match (name.as_str(), kind) {
            (BOARD_FILE, Kind::File) => {
                any = true;
                let bytes = read(src, &path)?;
                hashes.insert(name.clone(), file_hash(&bytes));
                board = Some(
                    match doc::read::<Board>(&bytes, &path, BOARD_KIND, super::file::BOARD_NEWEST) {
                        Ok(b) => Loaded {
                            faults: board_faults(&b, &path),
                            item: Ok(b),
                        },
                        Err(e) => Loaded {
                            item: Err(e),
                            faults: Vec::new(),
                        },
                    },
                );
            }
            (PLACEMENTS, Kind::Dir) => {
                for (file, kind) in src.list(&path)? {
                    let at = join(&path, &file);
                    let occ = file.strip_suffix(".json").and_then(occurrence_of);
                    let (Kind::File, Some(occ)) = (kind, occ) else {
                        faults.push(unknown(&at));
                        continue;
                    };
                    any = true;
                    let bytes = read(src, &at)?;
                    hashes.insert(join(PLACEMENTS, &file), file_hash(&bytes));
                    placements.insert(occ, read_placement(&bytes, &at));
                }
            }
            (TRACKS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    TRACKS,
                    TRACK_KIND,
                    "track",
                    &mut hashes,
                    faults,
                    &mut tracks,
                    track_faults,
                )?;
            }
            (VIAS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    VIAS,
                    VIA_KIND,
                    "via",
                    &mut hashes,
                    faults,
                    &mut vias,
                    via_faults,
                )?;
            }
            (HOLES, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    HOLES,
                    HOLE_KIND,
                    "hole",
                    &mut hashes,
                    faults,
                    &mut holes,
                    hole_faults,
                )?;
            }
            (DRAWINGS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    DRAWINGS,
                    DRAWING_KIND,
                    "drawing",
                    &mut hashes,
                    faults,
                    &mut drawings,
                    super::drawing::judge,
                )?;
            }
            (KEEPOUTS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    KEEPOUTS,
                    KEEPOUT_KIND,
                    "keepout",
                    &mut hashes,
                    faults,
                    &mut keepouts,
                    |_| Vec::new(),
                )?;
            }
            (ROOMS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    ROOMS,
                    ROOM_KIND,
                    "room",
                    &mut hashes,
                    faults,
                    &mut rooms,
                    super::room::judge,
                )?;
            }
            (POURS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    POURS,
                    POUR_KIND,
                    "pour",
                    &mut hashes,
                    faults,
                    &mut pours,
                    |_| Vec::new(),
                )?;
            }
            (crate::si::channel::CHANNELS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    crate::si::channel::CHANNELS,
                    crate::si::channel::KIND,
                    "channel",
                    &mut hashes,
                    faults,
                    &mut channels,
                    crate::si::channel::Channel::check,
                )?;
            }
            (super::document::DOCUMENTS, Kind::Dir) => {
                any |= routes(
                    src,
                    &path,
                    super::document::DOCUMENTS,
                    super::document::DOCUMENT_KIND,
                    "document",
                    &mut hashes,
                    faults,
                    &mut documents,
                    super::document::judge,
                )?;
            }
            (RULES_FILE, Kind::File) => {
                any = true;
                let bytes = read(src, &path)?;
                hashes.insert(name.clone(), file_hash(&bytes));
                rules = Some(
                    match doc::read::<super::rules::RulesFile>(
                        &bytes,
                        &path,
                        RULES_KIND,
                        super::rules::FORMAT,
                    ) {
                        Ok(r) => Loaded {
                            item: Ok(r),
                            faults: Vec::new(),
                        },
                        Err(e) => Loaded {
                            item: Err(e),
                            faults: Vec::new(),
                        },
                    },
                );
            }
            (super::lint::FILE, Kind::File) => {
                any = true;
                let bytes = read(src, &path)?;
                hashes.insert(name.clone(), file_hash(&bytes));
                lint = Some(match super::lint::read(&bytes, &path) {
                    Ok(l) => Loaded {
                        faults: l.check(&path),
                        item: Ok(l),
                    },
                    Err(e) => Loaded {
                        item: Err(e),
                        faults: Vec::new(),
                    },
                });
            }
            _ => faults.push(unknown(&path)),
        }
    }
    if !any {
        return Ok(None);
    }
    // Routes judged against the board's stackup.
    if let Some(Loaded { item: Ok(b), .. }) = &board {
        let n = super::stackup::copper_count(presets, b);
        for (kid, k) in keepouts.iter_mut() {
            judge_keepout(k, n, &route_path(&id, KEEPOUTS, kid));
        }
        for (pid, p) in pours.iter_mut() {
            judge_pour(p, n, &route_path(&id, POURS, pid));
        }
        for (tid, t) in tracks.iter_mut() {
            judge_track(t, n, &route_path(&id, TRACKS, tid));
        }
        for (did, d) in drawings.iter_mut() {
            judge_drawing(d, n, &route_path(&id, DRAWINGS, did));
        }
        for (vid, v) in vias.iter_mut() {
            judge_via(v, n, &route_path(&id, VIAS, vid));
        }
    }
    let digest = digest_of(&hashes);
    let board = board.unwrap_or_else(|| Loaded {
        item: Err(Error::new(
            Code::InvalidDocument,
            format!("{dir} has placements but no {BOARD_FILE}"),
        )
        .with("path", join(dir, BOARD_FILE))),
        faults: Vec::new(),
    });
    Ok(Some(BoardFiles {
        id,
        revision: revision_of(&digest, hashes.len()),
        digest,
        hashes: hashes.into(),
        board,
        placements: placements.into(),
        tracks: tracks.into(),
        vias: vias.into(),
        holes: holes.into(),
        rules,
        keepouts: keepouts.into(),
        drawings: drawings.into(),
        pours: pours.into(),
        channels: channels.into(),
        documents: documents.into(),
        rooms: rooms.into(),
        lint,
    }))
}

/// A file's own hash (ryueda 21.B): its board's revision is a hash over
/// these, so a write hashes only the files it wrote.
pub fn file_hash(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// One file's part of its board's revision: its path and its hash.
fn entry(path: &str, file: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    piece(&mut h, path.as_bytes());
    h.update(file);
    *h.finalize().as_bytes()
}

/// A set of files' entries combined: each [`entry`] XORed in, so one is
/// put in or taken out without the rest (ryueda 21.B, #1126). The paths
/// are distinct, so no entry cancels another.
pub fn digest_of<'a>(hashes: impl IntoIterator<Item = (&'a String, &'a [u8; 32])>) -> [u8; 32] {
    let mut d = [0u8; 32];
    for (path, file) in hashes {
        xor(&mut d, &entry(path, file));
    }
    d
}

fn xor(d: &mut [u8; 32], e: &[u8; 32]) {
    for (a, b) in d.iter_mut().zip(e) {
        *a ^= b;
    }
}

/// The board's [`digest_of`] without its documents' entries (ryueda
/// 20.E): what its shapes and check are built from, so writing a
/// document keeps the session's check. Documents are few, so their
/// entries are XORed back out rather than the rest hashed again.
pub fn digest_without_documents(b: &BoardFiles) -> [u8; 32] {
    let mut d = b.digest;
    let docs = digest_of(
        b.hashes
            .iter()
            .filter(|(path, _)| path.starts_with("documents/")),
    );
    xor(&mut d, &docs);
    d
}

/// A board's revision from its files' [`digest_of`] and their count.
pub fn revision_of(digest: &[u8; 32], files: usize) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.board.2");
    h.update(digest);
    h.update(&(files as u64).to_le_bytes());
    h.finalize().to_hex()[..32].to_owned()
}

/// A placement file as read, with its own checks' faults.
fn read_placement(bytes: &std::sync::Arc<[u8]>, at: &str) -> Loaded<Placement> {
    match parse::<Placement>(bytes, at, PLACEMENT_KIND, super::file::PLACEMENT_NEWEST) {
        Ok(p) => Loaded {
            faults: placement_faults(&p)
                .into_iter()
                .map(|f| f.with("path", at))
                .collect(),
            item: Ok(p),
        },
        Err(e) => Loaded {
            item: Err(e),
            faults: Vec::new(),
        },
    }
}

/// A route folder's file as read, with its own checks' faults (not yet
/// judged against the stackup).
fn read_route<T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(
    bytes: &std::sync::Arc<[u8]>,
    at: &str,
    kind: &'static str,
    check: fn(&T) -> Vec<Fault>,
) -> Loaded<T> {
    // Pours have no format 2 (drawings do with a mirror, #1814); holes and keepouts an
    // envelope wrote do (ryueda 9.C).
    let newest = if kind == DRAWING_KIND {
        super::file::DRAWING_NEWEST
    } else if [
        POUR_KIND,
        ROOM_KIND,
        crate::si::channel::KIND,
        super::document::DOCUMENT_KIND,
    ]
    .contains(&kind)
    {
        FORMAT
    } else if kind == HOLE_KIND {
        super::file::HOLE_NEWEST
    } else if kind == KEEPOUT_KIND {
        super::file::NEWEST_ITEM
    } else if kind == VIA_KIND {
        super::file::VIA_NEWEST
    } else {
        NEWEST
    };
    match parse::<T>(bytes, at, kind, newest) {
        Ok(x) => Loaded {
            faults: check(&x).into_iter().map(|f| f.with("path", at)).collect(),
            item: Ok(x),
        },
        Err(e) => Loaded {
            item: Err(e),
            faults: Vec::new(),
        },
    }
}

fn judge_keepout(k: &mut Loaded<super::keepout::Keepout>, n: usize, path: &str) {
    if let Ok(ko) = &k.item {
        k.faults.extend(
            super::keepout::judge(ko, n)
                .into_iter()
                .map(|f| f.with("path", path)),
        );
    }
}

fn judge_pour(p: &mut Loaded<super::pour::Pour>, n: usize, path: &str) {
    if let Ok(pour) = &p.item {
        p.faults.extend(
            super::pour::judge(pour, n)
                .into_iter()
                .map(|f| f.with("path", path)),
        );
    }
}

fn judge_track(t: &mut Loaded<Track>, n: usize, path: &str) {
    if let Ok(track) = &t.item
        && track.layer.index(n).is_none()
    {
        t.faults
            .push(no_layer(&track.layer.short(), n, "/layer").with("path", path));
    }
}

/// A copper drawing's layer is one of the board's (ryueda 25.B).
fn judge_drawing(d: &mut Loaded<super::drawing::Graphic>, n: usize, path: &str) {
    if let Ok(g) = &d.item
        && let Some(l) = super::drawing::copper(&g.layer)
        && l.index(n).is_none()
    {
        d.faults
            .push(no_layer(&l.short(), n, "/layer").with("path", path));
    }
}

fn judge_via(v: &mut Loaded<Via>, n: usize, path: &str) {
    let Ok(via) = &v.item else { return };
    let mut missing = false;
    for (l, pointer) in [(via.from, "/from"), (via.to, "/to")] {
        if let Some(l) = l
            && l.index(n).is_none()
        {
            missing = true;
            v.faults
                .push(no_layer(&l.short(), n, pointer).with("path", path));
        }
    }
    if !missing && via.span(n).is_none() {
        v.faults
            .push(invalid("a via runs from a layer to one below it", "/from").with("path", path));
    }
    if let Some((f, t)) = via.span(n) {
        for l in via.layers.keys() {
            if !l.index(n).is_some_and(|i| f <= i && i <= t) {
                v.faults.push(
                    invalid(
                        "a via's per-layer diameter names a copper layer outside its span",
                        &format!("/layers/{}", l.short()),
                    )
                    .with("path", path),
                );
            }
        }
    }
}

/// Board `old` carried to `src` after writes to `written` (paths within
/// its folder, `tracks/t1.json`), reading only those (ryueda 21.B,
/// #1126). `None` where only a whole read can say: the board file or its
/// rules written, a board file that doesn't read, or a path that isn't
/// one route or placement file; the caller reads the board whole.
pub fn update(
    src: &dyn Source,
    old: &BoardFiles,
    written: &[&str],
    presets: &super::preset::Presets,
) -> Result<Option<BoardFiles>> {
    let Ok(file) = &old.board.item else {
        return Ok(None);
    };
    let n = super::stackup::copper_count(presets, file);
    let dir = join(BOARDS, old.id.as_str());
    let mut b = old.clone();
    for rel in written {
        let Some((folder, name)) = rel.split_once('/') else {
            return Ok(None);
        };
        if name.contains('/') {
            return Ok(None);
        }
        let at = join(&dir, rel);
        let bytes = src.read_shared(&at)?;
        let now = bytes.as_ref().map(|bytes| file_hash(bytes));
        let was = match now {
            Some(h) => b.hashes.insert((*rel).to_owned(), h),
            None => b.hashes.remove(*rel),
        };
        for h in was.iter().chain(&now) {
            xor(&mut b.digest, &entry(rel, h));
        }
        let stem = name.strip_suffix(".json");
        macro_rules! route {
            ($map:ident, $what:literal, $kind:expr, $check:expr, $judge:expr) => {{
                let Some(id) = stem.and_then(|s| Id::parse(s, $what).ok()) else {
                    return Ok(None);
                };
                match &bytes {
                    Some(bytes) => {
                        let mut l = read_route(bytes, &at, $kind, $check);
                        let judge: fn(&mut Loaded<_>, usize, &str) = $judge;
                        judge(&mut l, n, &at);
                        b.$map.insert(id, l);
                    }
                    None => {
                        b.$map.remove(&id);
                    }
                }
            }};
        }
        fn none<T>(_: &mut Loaded<T>, _: usize, _: &str) {}
        match folder {
            PLACEMENTS => {
                let Some(occ) = stem.and_then(occurrence_of) else {
                    return Ok(None);
                };
                match &bytes {
                    Some(bytes) => {
                        b.placements.insert(occ, read_placement(bytes, &at));
                    }
                    None => {
                        b.placements.remove(&occ);
                    }
                }
            }
            TRACKS => route!(tracks, "track", TRACK_KIND, track_faults, judge_track),
            VIAS => route!(vias, "via", VIA_KIND, via_faults, judge_via),
            HOLES => route!(holes, "hole", HOLE_KIND, hole_faults, none),
            DRAWINGS => route!(
                drawings,
                "drawing",
                DRAWING_KIND,
                super::drawing::judge,
                judge_drawing
            ),
            KEEPOUTS => route!(
                keepouts,
                "keepout",
                KEEPOUT_KIND,
                |_| Vec::new(),
                judge_keepout
            ),
            POURS => route!(pours, "pour", POUR_KIND, |_| Vec::new(), judge_pour),
            ROOMS => route!(rooms, "room", ROOM_KIND, super::room::judge, none),
            crate::si::channel::CHANNELS => route!(
                channels,
                "channel",
                crate::si::channel::KIND,
                crate::si::channel::Channel::check,
                none
            ),
            super::document::DOCUMENTS => route!(
                documents,
                "document",
                super::document::DOCUMENT_KIND,
                super::document::judge,
                none
            ),
            _ => return Ok(None),
        }
    }
    b.revision = revision_of(&b.digest, b.hashes.len());
    Ok(Some(b))
}

/// One route folder's files, each `<id>.json`, hashed into the board's
/// revision; whether it held any.
#[allow(clippy::too_many_arguments)]
fn routes<T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(
    src: &dyn Source,
    dir: &str,
    folder: &str,
    kind: &'static str,
    what: &str,
    hashes: &mut BTreeMap<String, [u8; 32]>,
    faults: &mut Vec<Fault>,
    out: &mut BTreeMap<Id, Loaded<T>>,
    check: fn(&T) -> Vec<Fault>,
) -> Result<bool> {
    let mut any = false;
    for (file, k) in src.list(dir)? {
        let at = join(dir, &file);
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, what).ok());
        let (Kind::File, Some(id)) = (k, id) else {
            faults.push(unknown(&at));
            continue;
        };
        any = true;
        let bytes = read(src, &at)?;
        hashes.insert(join(folder, &file), file_hash(&bytes));
        out.insert(id, read_route(&bytes, &at, kind, check));
    }
    Ok(any)
}

fn out_of_range(p: &crate::symbol::Point) -> bool {
    let lim = ryu_board::geom::COORD_LIMIT;
    p[0].abs() > lim || p[1].abs() > lim
}

fn no_layer(layer: &str, n: usize, pointer: &str) -> Fault {
    Fault::error(
        Code::BoardLayerNotFound,
        format!(
            "the board has {n} copper layers and no {layer}; they are {}",
            layer_list(n)
        ),
    )
    .with("pointer", pointer)
    .with("layer", layer)
}

/// A board's copper layers by name, `top, in1, …, bottom`.
pub(crate) fn layer_list(n: usize) -> String {
    (0..n)
        .map(|i| CopperLayer::at(i, n).short())
        .collect::<Vec<_>>()
        .join(", ")
}

fn invalid(msg: &str, pointer: &str) -> Fault {
    Fault::error(Code::InvalidDocument, msg).with("pointer", pointer)
}

fn range(pointer: &str) -> Fault {
    Fault::error(Code::BoardOutOfRange, "a coordinate past ±2^40 nm").with("pointer", pointer)
}

fn track_faults(t: &Track) -> Vec<Fault> {
    let mut out = Vec::new();
    if t.width_nm <= 0 {
        out.push(invalid("a track's width is positive", "/width_nm"));
    }
    let pointer = if t.path.is_some() { "/path" } else { "/points" };
    if t.all_points().iter().any(out_of_range) {
        out.push(range(pointer));
    } else if let Err((msg, pointer)) = t.edges() {
        out.push(invalid(msg, pointer));
    }
    out
}

fn via_faults(v: &Via) -> Vec<Fault> {
    let mut out = Vec::new();
    if v.drill_nm <= 0 {
        out.push(invalid("a via's drill is positive", "/drill_nm"));
    }
    if v.diameter_nm <= 0 {
        out.push(invalid("a via's diameter is positive", "/diameter_nm"));
    }
    for (l, d) in &v.layers {
        if *d <= 0 {
            out.push(invalid(
                "a via's diameter on a layer is positive",
                &format!("/layers/{}", l.short()),
            ));
        }
    }
    if out_of_range(&v.at) {
        out.push(range("/at"));
    }
    out
}

fn hole_faults(h: &Hole) -> Vec<Fault> {
    let mut out = Vec::new();
    if h.drill_nm <= 0 {
        out.push(invalid("a hole's drill is positive", "/drill_nm"));
    }
    // #1383: a ring and a net are a plated hole's; its ring is wider than
    // its drill. An imported one may have no ring (ryueda 25.B), and then
    // nothing of a ring's.
    match (h.plated, h.pad_nm) {
        (false, Some(_)) => out.push(invalid("only a plated hole has a pad", "/pad_nm")),
        (true, Some(d)) if d <= h.drill_nm => out.push(invalid(
            "a plated hole's pad is wider than its drill",
            "/pad_nm",
        )),
        _ => {}
    }
    if h.net.is_some() && h.pad_nm.is_none() {
        out.push(invalid("only a plated hole's ring has a net", "/net"));
    }
    if !h.unused.is_keep() && h.plated && h.pad_nm.is_none() {
        out.push(invalid("only a ring may be left out unused", "/unused"));
    }
    if h.tented && h.pad_nm.is_none() {
        out.push(invalid("only a plated hole's ring is tented", "/tented"));
    }
    if out_of_range(&h.at) {
        out.push(range("/at"));
    }
    out
}

fn placement_faults(p: &Placement) -> Vec<Fault> {
    let lim = ryu_board::geom::COORD_LIMIT;
    let mut out = Vec::new();
    if p.at[0].abs() > lim || p.at[1].abs() > lim {
        out.push(
            Fault::error(Code::BoardOutOfRange, "a placement past ±2^40 nm").with("pointer", "/at"),
        );
    }
    if !crate::footprint::within_a_turn(p.rotation_mdeg) {
        out.push(crate::footprint::turn_fault(
            Code::BoardOutOfRange,
            "/rotation_mdeg",
        ));
    }
    for (i, c) in p.constraints.iter().enumerate() {
        let w = match c {
            Constraint::Near { within_nm, .. } | Constraint::Edge { within_nm, .. } => *within_nm,
            Constraint::Side { .. } => 0,
        };
        if !(0..=lim).contains(&w) {
            out.push(invalid(
                "a constraint's within_nm is 0 to 2^40 nm",
                &format!("/constraints/{i}/within_nm"),
            ));
        }
    }
    if let Some(g) = &p.group
        && (g.is_empty()
            || g.chars().count() > 64
            || g.contains('/')
            || g.chars().any(char::is_control))
    {
        out.push(invalid(
            "a group is 1 to 64 characters, without / or control characters",
            "/group",
        ));
    }
    for (name, f) in [
        ("reference", &p.fields.reference),
        ("value", &p.fields.value),
    ] {
        if let Some(f) = f
            && f.size_nm.is_some_and(|s| s[0] <= 0 || s[1] <= 0)
        {
            out.push(invalid(
                "a field's size is positive",
                &format!("/fields/{name}/size_nm"),
            ));
        }
        if let Some(f) = f
            && f.rotation_mdeg
                .is_some_and(|r| !crate::footprint::within_a_turn(r))
        {
            out.push(crate::footprint::turn_fault(
                Code::BoardOutOfRange,
                &format!("/fields/{name}/rotation_mdeg"),
            ));
        }
        if let Some(f) = f
            && f.at.is_some_and(|a| a[0].abs() > lim || a[1].abs() > lim)
        {
            out.push(
                Fault::error(Code::BoardOutOfRange, "a field's place past ±2^40 nm")
                    .with("pointer", format!("/fields/{name}/at")),
            );
        }
    }
    out
}

impl BoardFiles {
    /// Why each of the board's files that can't be read can't be (#2746).
    /// What such a file holds is missing from the board's shapes, or its
    /// rules from DRC, so DRC reports each and nothing is made from it.
    pub fn unreadable(&self) -> Vec<&Error> {
        let mut out: Vec<&Error> = Vec::new();
        out.extend(self.board.item.as_ref().err());
        out.extend(self.rules.iter().filter_map(|x| x.item.as_ref().err()));
        out.extend(self.lint.iter().filter_map(|x| x.item.as_ref().err()));
        macro_rules! each {
            ($($of:ident)*) => {
                $(out.extend(self.$of.values().filter_map(|x| x.item.as_ref().err()));)*
            };
        }
        each!(placements tracks vias holes keepouts rooms drawings pours channels documents);
        out
    }

    /// Whether a drawing of it holds a text's own outline, which
    /// `outlined_texts` says (#2331); `None` while none that can be read
    /// does and one can't be (#2814).
    pub fn outlined(&self) -> Option<bool> {
        let mut unread = false;
        for d in self.drawings.values() {
            match &d.item {
                Ok(g) if g.shape.has_outline() => return Some(true),
                Ok(_) => {}
                Err(_) => unread = true,
            }
        }
        (!unread).then_some(false)
    }

    /// `board.json`'s mark of an outlined text, where a merge left it
    /// behind the drawings.
    fn mark_fault(&self) -> Option<Fault> {
        let file = self.board.item.as_ref().ok()?;
        let outlined = self.outlined()?;
        if file.outlined_texts == outlined {
            return None;
        }
        let why = if outlined {
            "holds a text with its own outline but isn't marked as holding one: an older ryueda would export it without that text"
        } else {
            "is marked as holding a text with its own outline but holds none: an older ryueda refuses it for nothing"
        };
        let id = &self.id;
        Some(
            Fault::warning(
                Code::BoardOutlineMarkStale,
                format!(
                    "board {} ({id}) {why}. Any write to the board sets it right: `ryueda board edit {id} --name {:?}`",
                    file.name, file.name
                ),
            )
            .with("board", id)
            .with("path", super::file::board_path(id))
            .with("outlined_texts", outlined),
        )
    }

    /// Every fault of the board's files: unreadable files as errors, and
    /// what each file's checks find.
    pub fn faults(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        let mut one = |e: Option<&Error>, f: &[Fault]| {
            if let Some(e) = e {
                out.push(Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                });
            }
            out.extend(f.iter().cloned());
        };
        one(self.board.item.as_ref().err(), &self.board.faults);
        for p in self.placements.values() {
            one(p.item.as_ref().err(), &p.faults);
        }
        for t in self.tracks.values() {
            one(t.item.as_ref().err(), &t.faults);
        }
        for v in self.vias.values() {
            one(v.item.as_ref().err(), &v.faults);
        }
        for h in self.holes.values() {
            one(h.item.as_ref().err(), &h.faults);
        }
        if let Some(r) = &self.rules {
            one(r.item.as_ref().err(), &r.faults);
        }
        if let Some(l) = &self.lint {
            one(l.item.as_ref().err(), &l.faults);
        }
        for k in self.keepouts.values() {
            one(k.item.as_ref().err(), &k.faults);
        }
        for r in self.rooms.values() {
            one(r.item.as_ref().err(), &r.faults);
        }
        for d in self.drawings.values() {
            one(d.item.as_ref().err(), &d.faults);
        }
        for p in self.pours.values() {
            one(p.item.as_ref().err(), &p.faults);
        }
        for c in self.channels.values() {
            one(c.item.as_ref().err(), &c.faults);
        }
        for d in self.documents.values() {
            one(d.item.as_ref().err(), &d.faults);
        }
        out.extend(self.mark_fault());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1383: a ring and a net are a plated hole's, and its ring is wider
    /// than its drill.
    #[test]
    fn a_plated_holes_ring_and_net_are_checked() {
        let h = |plated: bool, pad: Option<i64>, net: Option<&str>| Hole {
            at: [0, 0],
            drill_nm: 3_200_000,
            plated,
            pad_nm: pad,
            net: net.map(Into::into),
            unused: Default::default(),
            tented: false,
            mcad: None,
        };
        let pointers = |x: Hole| -> Vec<String> {
            hole_faults(&x)
                .iter()
                .map(|f| f.error.details["pointer"].as_str().unwrap_or("").to_owned())
                .collect()
        };
        assert!(pointers(h(true, Some(6_000_000), Some("rail:gnd"))).is_empty());
        assert!(pointers(h(false, None, None)).is_empty());
        // No ring at all (ryueda 25.B), and so no net or tenting.
        assert!(pointers(h(true, None, None)).is_empty());
        assert_eq!(pointers(h(true, None, Some("rail:gnd"))), ["/net"]);
        assert_eq!(pointers(h(true, Some(3_200_000), None)), ["/pad_nm"]);
        assert_eq!(pointers(h(false, Some(6_000_000), None)), ["/pad_nm"]);
        assert_eq!(pointers(h(false, None, Some("rail:gnd"))), ["/net"]);
        let tented = |x: Hole| Hole { tented: true, ..x };
        assert!(pointers(tented(h(true, Some(6_000_000), None))).is_empty());
        assert_eq!(pointers(tented(h(false, None, None))), ["/tented"]);
        assert_eq!(pointers(tented(h(true, None, None))), ["/tented"]);
        let removed = |x: Hole| Hole {
            unused: crate::footprint::Unused::Remove,
            ..x
        };
        assert_eq!(pointers(removed(h(true, None, None))), ["/unused"]);
    }

    #[test]
    fn a_via_layer_outside_its_span_or_a_bad_diameter_is_a_fault() {
        let via = r#"{"at":[1000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","layers":{"in1":0},"net":"a"}"#;
        let (_d, p, id) = crate::board::shapes::tests::placed_with(&[(
            "boards/b/vias/v1.json".into(),
            via.into(),
        )]);
        let b = &p.boards[&id];
        let faults = &b.vias[&crate::id::Id::parse("v1", "via").unwrap()].faults;
        let ptrs: Vec<&str> = faults
            .iter()
            .filter_map(|f| f.error.details["pointer"].as_str())
            .collect();
        // A two-layer board has no in1, and 0 isn't positive.
        assert_eq!(ptrs, ["/layers/in1", "/layers/in1"], "{faults:?}");
    }
    use std::collections::BTreeMap as Files;

    fn files(list: &[(&str, &str)]) -> Files<String, Vec<u8>> {
        list.iter()
            .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
            .collect()
    }

    const BOARD: &str = r#"{"design":"d","format":1,"kind":"ryueda.board","name":"Main","outline":{"edges":[{"to":[10,0],"type":"line"},{"to":[10,10],"type":"line"},{"to":[0,10],"type":"line"},{"to":[0,0],"type":"line"}],"start":[0,0]},"preset":"jlc-2l"}"#;
    const PLACED: &str =
        r#"{"at":[1,2],"format":1,"kind":"ryueda.placement","rotation_mdeg":90000}"#;

    #[test]
    fn boards_and_their_placements_load() {
        let f = files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/placements/s1.u1.json", PLACED),
            ("boards/b/notes.txt", "x"),
            ("boards/b/placements/Bad.json", PLACED),
        ]);
        let (boards, faults) = load(&f).unwrap();
        let b = &boards[&Id::parse("b", "board").unwrap()];
        assert_eq!(b.board.item.as_ref().unwrap().name, "Main");
        assert!(b.faults().is_empty(), "{:?}", b.faults());
        assert_eq!(
            b.placements["s1/u1"].item.as_ref().unwrap().rotation_mdeg,
            90_000
        );
        let paths: Vec<_> = faults
            .iter()
            .map(|f| f.error.details["path"].clone())
            .collect();
        assert_eq!(
            paths,
            vec!["boards/b/notes.txt", "boards/b/placements/Bad.json"]
        );
        assert!(faults.iter().all(|f| f.error.code == Code::UnknownFile));
    }

    /// `boards/`'s entries keep their own faults, in name order, and
    /// together they are what `load` gives (ryueda 21.B).
    #[test]
    fn each_entry_of_boards_keeps_its_own_faults() {
        let f = files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/notes.txt", "x"),
            ("boards/notes.txt", "x"),
            ("boards/Bad Name/board.json", BOARD),
        ]);
        let (_, parts) = load_parts(&f, &Default::default()).unwrap();
        let names: Vec<&str> = parts.keys().map(String::as_str).collect();
        assert_eq!(names, ["Bad Name", "b", "notes.txt"]);
        assert_eq!(parts["b"].len(), 1);
        let all: Vec<Fault> = parts.into_values().flatten().collect();
        assert_eq!(format!("{all:?}"), format!("{:?}", load(&f).unwrap().1));
    }

    /// A board carried by its written files (ryueda 21.B) is the board
    /// read whole from the same files; the board file, its rules, a file
    /// of no kind and a name no object takes are left to a whole read.
    #[test]
    fn a_board_carried_by_its_written_files_is_the_board_read_whole() {
        let id = Id::parse("b", "board").unwrap();
        let before = files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/placements/s1.u1.json", PLACED),
            ("boards/b/tracks/t1.json", TRACK),
        ]);
        let old = load(&before).unwrap().0.remove(&id).unwrap();
        let whole = |f: &Files<String, Vec<u8>>| load(f).unwrap().0.remove(&id).unwrap();
        let mut after = before.clone();
        // A track on a layer the board lacks: its fault is judged too.
        let inner = TRACK
            .replace(r#""format":1"#, r#""format":2"#)
            .replace(r#""layer":"top""#, r#""layer":"in2""#);
        after.insert("boards/b/tracks/t2.json".into(), inner.into_bytes());
        after.insert("boards/b/vias/v1.json".into(), VIA.as_bytes().to_vec());
        after.insert(
            "boards/b/placements/s1.u1.json".into(),
            PLACED.replace("[1,2]", "[3,4]").into_bytes(),
        );
        after.remove("boards/b/tracks/t1.json");
        // A fabrication document (ryueda 20.D) is carried as a route is.
        after.insert(
            "boards/b/documents/fab.json".into(),
            br#"{"format":1,"kind":"ryueda.board-document","name":"Fab","sheets":{"s1":{"size":"ansi_b"}},"type":"fabrication"}"#.to_vec(),
        );
        let written = [
            "tracks/t2.json",
            "vias/v1.json",
            "placements/s1.u1.json",
            "tracks/t1.json",
            "documents/fab.json",
        ];
        let got = update(&after, &old, &written, &Default::default())
            .unwrap()
            .expect("carried");
        assert_eq!(format!("{got:?}"), format!("{:?}", whole(&after)));
        let t2 = &got.tracks[&Id::parse("t2", "track").unwrap()];
        assert!(!t2.faults.is_empty());
        assert!(
            got.documents[&Id::parse("fab", "document").unwrap()]
                .item
                .is_ok()
        );
        for w in [
            "board.json",
            "rules.json",
            "notes.txt",
            "tracks/Bad.json",
            "tracks/x/y.json",
            "other/z.json",
        ] {
            assert!(
                update(&before, &old, &[w], &Default::default())
                    .unwrap()
                    .is_none(),
                "{w}"
            );
        }
    }

    /// A board's revision is a set hash of its files' entries (ryueda
    /// 21.B): put in or taken out one by one it is the whole's, it
    /// doesn't follow the order they are listed in, and two files' bytes
    /// swapped move it.
    #[test]
    fn a_boards_revision_is_its_files_set_hash() {
        let h = |s: &str| file_hash(s.as_bytes());
        let a: BTreeMap<String, [u8; 32]> = [
            ("board.json".to_owned(), h("b")),
            ("tracks/t1.json".to_owned(), h("t1")),
        ]
        .into();
        let mut d = digest_of(&a);
        let mut b = a.clone();
        b.insert("tracks/t2.json".to_owned(), h("t2"));
        xor(&mut d, &entry("tracks/t2.json", &h("t2")));
        assert_eq!(d, digest_of(&b));
        assert_eq!(digest_of(b.iter().rev()), digest_of(&b));
        assert_ne!(
            revision_of(&d, b.len()),
            revision_of(&digest_of(&a), a.len())
        );
        xor(&mut d, &entry("tracks/t2.json", &h("t2")));
        assert_eq!(d, digest_of(&a));
        let mut c = b.clone();
        c.insert("tracks/t1.json".to_owned(), h("t2"));
        c.insert("tracks/t2.json".to_owned(), h("t1"));
        assert_ne!(digest_of(&c), digest_of(&b));
        assert_eq!(revision_of(&digest_of(&a), 2).len(), 32);
    }

    #[test]
    fn revisions_follow_the_boards_own_files() {
        let a = load(&files(&[("boards/b/board.json", BOARD)])).unwrap().0;
        let b = load(&files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/placements/r1.json", PLACED),
        ]))
        .unwrap()
        .0;
        let id = Id::parse("b", "board").unwrap();
        assert_ne!(a[&id].revision, b[&id].revision);
        let again = load(&files(&[("boards/b/board.json", BOARD)])).unwrap().0;
        assert_eq!(a[&id].revision, again[&id].revision);
    }

    #[test]
    fn bad_constraints_and_groups_are_faults() {
        for (body, pointer) in [
            (
                r#""constraints":[{"near":"U1","within_nm":-1}]"#,
                "/constraints/0/within_nm",
            ),
            (r#""group":"a/b""#, "/group"),
            (r#""group":"""#, "/group"),
            (
                r#""fields":{"reference":{"size_nm":[0,1]}}"#,
                "/fields/reference/size_nm",
            ),
        ] {
            let placed = format!(r#"{{"at":[1,2],"format":2,"kind":"ryueda.placement",{body}}}"#);
            let (boards, _) = load(&files(&[
                ("boards/b/board.json", BOARD),
                ("boards/b/placements/r1.json", &placed),
            ]))
            .unwrap();
            let f = boards[&Id::parse("b", "board").unwrap()].faults();
            assert!(
                f.iter().any(|x| x.error.details["pointer"] == pointer),
                "{body}: {f:?}"
            );
        }
    }

    #[test]
    fn placements_without_a_board_file_are_a_fault() {
        let (boards, _) = load(&files(&[("boards/b/placements/r1.json", PLACED)])).unwrap();
        let b = &boards[&Id::parse("b", "board").unwrap()];
        assert_eq!(b.faults()[0].error.code, Code::InvalidDocument);
    }

    #[test]
    fn a_bad_stackup_is_a_fault_and_a_good_one_reads() {
        let good = BOARD.replace(r#""format":1"#, r#""format":2"#).replace(
            r#""preset":"jlc-2l""#,
            r#""preset":"jlc-2l","stackup":{"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":1530000},{"kind":"copper","thickness_nm":35000}]}"#,
        );
        let (boards, _) = load(&files(&[("boards/b/board.json", &good)])).unwrap();
        let b = &boards[&Id::parse("b", "board").unwrap()];
        assert!(b.faults().is_empty(), "{:?}", b.faults());
        let bad = good.replace(r#"{"kind":"dielectric","thickness_nm":1530000},"#, "");
        let (boards, _) = load(&files(&[("boards/b/board.json", &bad)])).unwrap();
        let f = boards[&Id::parse("b", "board").unwrap()].faults();
        assert_eq!(f[0].error.code, Code::BoardStackupInvalid);
    }

    const TRACK: &str = r#"{"format":1,"kind":"ryueda.track","layer":"top","net":"sda","points":[[0,0],[10,0]],"width_nm":5}"#;
    const VIA: &str =
        r#"{"at":[1,1],"diameter_nm":6,"drill_nm":3,"format":1,"kind":"ryueda.via","net":"sda"}"#;
    const HOLE: &str = r#"{"at":[2,2],"drill_nm":3,"format":1,"kind":"ryueda.hole"}"#;

    const FOUR: &str = r#""stackup":{"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":400000},{"kind":"copper","thickness_nm":35000}]}"#;

    fn four() -> String {
        BOARD.replace(r#""format":1"#, r#""format":2"#).replace(
            r#""preset":"jlc-2l""#,
            &format!(r#""preset":"jlc-2l",{FOUR}"#),
        )
    }

    #[test]
    fn routes_are_judged_against_the_stackup() {
        let inner = TRACK
            .replace(r#""format":1"#, r#""format":2"#)
            .replace(r#""layer":"top""#, r#""layer":"in2""#);
        let blind = VIA
            .replace(r#""format":1"#, r#""format":2"#)
            .replace(r#""net":"sda""#, r#""net":"sda","to":"in1""#);
        let b4 = four();
        let ok = files(&[
            ("boards/b/board.json", &b4),
            ("boards/b/tracks/t1.json", &inner),
            ("boards/b/vias/v1.json", &blind),
        ]);
        let (boards, _) = load(&ok).unwrap();
        let id = Id::parse("b", "board").unwrap();
        assert!(
            boards[&id].faults().is_empty(),
            "{:?}",
            boards[&id].faults()
        );
        // The same routes on a two-layer board: the layers aren't there.
        let two = files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/tracks/t1.json", &inner),
            ("boards/b/vias/v1.json", &blind),
        ]);
        let f = load(&two).unwrap().0[&id].faults();
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f.iter().all(|x| x.error.code == Code::BoardLayerNotFound));
        assert_eq!(f[0].error.details["path"], "boards/b/tracks/t1.json");
        assert_eq!(f[0].error.details["pointer"], "/layer");
        assert_eq!(f[1].error.details["pointer"], "/to");
        // So is a copper drawing's layer (ryueda 25.B), read whole or alone.
        let line = r#"{"end":[2,0],"format":1,"kind":"ryueda.board-drawing","layer":"copper.in1","start":[0,0],"type":"line","width_nm":1}"#;
        let at = "boards/b/drawings/d1.json";
        for (board, faults) in [(b4.as_str(), 0), (BOARD, 1)] {
            let bare = files(&[("boards/b/board.json", board)]);
            let drawn = files(&[("boards/b/board.json", board), (at, line)]);
            let whole = load(&drawn).unwrap().0.remove(&id).unwrap();
            let f = whole.faults();
            assert_eq!(f.len(), faults, "{f:?}");
            for f in &f {
                assert_eq!(f.error.code, Code::BoardLayerNotFound);
                assert_eq!(f.error.details["pointer"], "/layer");
                assert_eq!(f.error.details["path"], at);
            }
            let old = load(&bare).unwrap().0.remove(&id).unwrap();
            let alone = update(&drawn, &old, &["drawings/d1.json"], &Default::default())
                .unwrap()
                .unwrap();
            assert_eq!(format!("{alone:?}"), format!("{whole:?}"));
        }
        // A span must run downwards and cover two layers.
        for (from, to) in [("in2", "in1"), ("in1", "in1"), ("bottom", "top")] {
            let v = VIA.replace(r#""format":1"#, r#""format":2"#).replace(
                r#""net":"sda""#,
                &format!(r#""from":"{from}","net":"sda","to":"{to}""#),
            );
            let f = load(&files(&[
                ("boards/b/board.json", &b4),
                ("boards/b/vias/v1.json", &v),
            ]))
            .unwrap()
            .0[&id]
                .faults();
            assert_eq!(f.len(), 1, "{from}-{to}: {f:?}");
            assert_eq!(f[0].error.code, Code::InvalidDocument);
            assert_eq!(f[0].error.details["pointer"], "/from");
        }
    }

    #[test]
    fn routes_load_with_their_board() {
        let f = files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/tracks/t1.json", TRACK),
            ("boards/b/vias/v1.json", VIA),
            ("boards/b/holes/h1.json", HOLE),
            ("boards/b/tracks/T-bad.json", TRACK),
        ]);
        let (boards, faults) = load(&f).unwrap();
        let b = &boards[&Id::parse("b", "board").unwrap()];
        assert_eq!(b.tracks.len(), 1);
        assert_eq!(b.vias.len(), 1);
        assert_eq!(b.holes.len(), 1);
        assert!(b.faults().is_empty(), "{:?}", b.faults());
        assert_eq!(
            faults.len(),
            1,
            "the badly named track is unknown: {faults:?}"
        );
        let without = load(&files(&[("boards/b/board.json", BOARD)])).unwrap().0;
        assert_ne!(
            without[&b.id].revision, b.revision,
            "routes move the revision"
        );
    }

    #[test]
    fn documents_load_with_their_board_and_move_its_revision() {
        let id = Id::parse("b", "board").unwrap();
        let before = load(&files(&[("boards/b/board.json", BOARD)])).unwrap().0[&id]
            .revision
            .clone();
        let doc = r#"{"format":1,"kind":"ryueda.board-document","name":"Fab","sheets":{"s1":{"size":"ansi_b"}},"type":"fabrication"}"#;
        let (boards, faults) = load(&files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/documents/fab.json", doc),
        ]))
        .unwrap();
        let b = &boards[&id];
        assert!(faults.is_empty(), "a documents folder is known: {faults:?}");
        assert_ne!(b.revision, before);
        assert!(
            b.documents[&Id::parse("fab", "document").unwrap()]
                .item
                .is_ok()
        );
        assert!(b.faults().is_empty(), "{:?}", b.faults());
        // A bad key is the document's fault, not unknown_file.
        let bad = doc.replace("\"s1\"", "\"x1\"");
        let f = load(&files(&[
            ("boards/b/board.json", BOARD),
            ("boards/b/documents/fab.json", &bad),
        ]))
        .unwrap()
        .0[&id]
            .faults();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].error.code, Code::InvalidDocument);
    }

    #[test]
    fn bad_routes_are_faults() {
        let cases = [
            (
                "boards/b/tracks/t1.json",
                TRACK.replace(r#""width_nm":5"#, r#""width_nm":0"#),
                "/width_nm",
            ),
            (
                "boards/b/tracks/t1.json",
                TRACK.replace("[10,0]", "[0,0]"),
                "/points",
            ),
            (
                "boards/b/tracks/t1.json",
                TRACK.replace("[10,0]", "[2000000000000,0]"),
                "/points",
            ),
            (
                "boards/b/vias/v1.json",
                VIA.replace(r#""drill_nm":3"#, r#""drill_nm":-3"#),
                "/drill_nm",
            ),
            (
                "boards/b/vias/v1.json",
                VIA.replace(r#""diameter_nm":6"#, r#""diameter_nm":0"#),
                "/diameter_nm",
            ),
            (
                "boards/b/holes/h1.json",
                HOLE.replace(r#""drill_nm":3"#, r#""drill_nm":0"#),
                "/drill_nm",
            ),
        ];
        for (path, text, pointer) in cases {
            let (boards, _) =
                load(&files(&[("boards/b/board.json", BOARD), (path, &text)])).unwrap();
            let b = &boards[&Id::parse("b", "board").unwrap()];
            let f = b.faults();
            assert_eq!(f.len(), 1, "{path}: {f:?}");
            assert_eq!(f[0].error.details["pointer"], pointer, "{path}");
            assert_eq!(f[0].error.details["path"], path);
        }
    }
}
