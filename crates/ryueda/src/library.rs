//! A library: the `library/` folder of a project, or of a library project
//! another names by alias. Every object is read with what its checks
//! find; a fault fails only what reads that object. Library components
//! are judged once every library is read (see [`crate::project`]), since
//! they name symbols and footprints, perhaps in other libraries.

use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::footprint::{self, Footprint, Model};
use crate::id::Id;
use crate::libcomp::{self, LibComp};
use crate::source::{Kind, Source, join};
use crate::standards::{self, Standards};
use crate::symbol::{self, Symbol};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The folder of a project that holds its library.
pub const DIR: &str = "library";
pub const SYMBOLS: &str = "symbols";
pub const FOOTPRINTS: &str = "footprints";
pub const COMPONENTS: &str = "components";
pub const MODELS: &str = "models";
/// Title-block templates and their PNG logos (plan 18.A).
pub const TITLE_BLOCKS: &str = crate::title_block::FOLDER;
/// Harness types (plan 18.C).
pub const HARNESSES: &str = crate::harness::FOLDER;
/// A library's schematic rules (ryueda 18.D), `lib/<alias>:` in effect.
pub const RULES: &str = crate::rulelang::rule::DIR;
/// SPICE model files (ryueda 12.A), flat, named as their authors name them.
pub const SPICE: &str = "spice";

/// Touchstone files (ryueda 12.D), flat, named `<name>.s<N>p`.
pub const TOUCHSTONE: &str = "touchstone";

/// The extensions a SPICE file in `library/spice/` may have, any case.
pub const SPICE_EXTENSIONS: [&str; 8] = ["cir", "inc", "lib", "mod", "sp", "spi", "spice", "sub"];

/// What the protocol calls each kind of library object in references
/// (`lib/<alias>/<kind>/<id>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjKind {
    Symbol,
    Footprint,
    Libcomp,
}

impl ObjKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ObjKind::Symbol => "symbol",
            ObjKind::Footprint => "footprint",
            ObjKind::Libcomp => "libcomp",
        }
    }

    pub fn parse(s: &str) -> Option<ObjKind> {
        [ObjKind::Symbol, ObjKind::Footprint, ObjKind::Libcomp]
            .into_iter()
            .find(|k| k.as_str() == s)
    }

    /// The folder under `library/` its files are in.
    pub fn folder(self) -> &'static str {
        match self {
            ObjKind::Symbol => SYMBOLS,
            ObjKind::Footprint => FOOTPRINTS,
            ObjKind::Libcomp => COMPONENTS,
        }
    }
}

/// An object as read: the object, or why its file doesn't read, and what
/// its checks find.
#[derive(Clone, Debug)]
pub struct Loaded<T> {
    pub item: Result<T>,
    pub faults: Vec<Fault>,
}

impl<T> Loaded<T> {
    /// Whether it reads and its checks find no error.
    pub fn is_sound(&self) -> bool {
        self.item.is_ok() && !self.faults.iter().any(Fault::is_error)
    }
}

/// A model file under `library/models/`.
#[derive(Clone, Debug)]
pub struct ModelFile {
    pub blake3: String,
    pub len: usize,
    /// Why it isn't a STEP exchange structure, if it isn't.
    pub unreadable: Option<String>,
    /// Its bytes, kept only for a pinned library's snapshot (#1477): it
    /// has no working tree to read them from again.
    pub bytes: Option<Arc<[u8]>>,
}

/// A SPICE file under `library/spice/` (ryueda 12.A).
#[derive(Clone, Debug)]
pub struct SpiceFile {
    pub blake3: String,
    pub len: usize,
    /// What it defines and includes.
    pub deck: Arc<ryu_spice::deck::Deck>,
    /// Its bytes, which a testbench's run includes (12.C).
    pub bytes: Arc<[u8]>,
}

/// A Touchstone file under `library/touchstone/` (ryueda 12.D).
#[derive(Clone, Debug)]
pub struct TouchstoneFile {
    pub blake3: String,
    pub len: usize,
    /// Its port count, from its extension.
    pub ports: usize,
    /// Its network, or the refusal reading it gave (`si_touchstone_*`,
    /// its line).
    pub read: Result<Arc<ryu_si::touchstone::Read>, ryu_si::Error>,
}

/// The port count a Touchstone file's name gives (`usb.s4p` is 4), when
/// it is one: letters, digits, `.`, `_`, `-` and `+`, not starting with
/// `.`, ending in `.s<N>p` (any case) with N from 1 to 64.
pub fn touchstone_ports(name: &str) -> Option<usize> {
    let ok_chars = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
    let (stem, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    let n: usize = ext.strip_prefix('s')?.strip_suffix('p')?.parse().ok()?;
    (ok_chars
        && !name.starts_with('.')
        && !stem.is_empty()
        && (1..=ryu_si::network::MAX_PORTS).contains(&n))
    .then_some(n)
}

/// Each Touchstone file by BLAKE3, read once per process (as [`deck`]).
fn touchstone(
    blake3: &str,
    bytes: &[u8],
    ports: usize,
) -> Result<Arc<ryu_si::touchstone::Read>, ryu_si::Error> {
    type Seen =
        Mutex<BTreeMap<(String, usize), Result<Arc<ryu_si::touchstone::Read>, ryu_si::Error>>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    let key = (blake3.to_owned(), ports);
    if let Some(r) = seen.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
        return r.clone();
    }
    let r = match std::str::from_utf8(bytes) {
        Ok(t) => ryu_si::touchstone::read(t, Some(ports)).map(Arc::new),
        Err(e) => Err(ryu_si::Error::Parse {
            line: 1 + bytes[..e.valid_up_to()]
                .iter()
                .filter(|b| **b == b'\n')
                .count(),
            message: "not UTF-8 text".into(),
        }),
    };
    seen.lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, r.clone());
    r
}

/// Whether `name` may be a SPICE file's: letters, digits, `.`, `_`, `-`
/// and `+`, not starting with `.`, ending in a SPICE extension.
pub fn spice_name(name: &str) -> bool {
    let ok_chars = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
    let ext = name
        .rsplit_once('.')
        .map(|(stem, e)| (stem, e.to_ascii_lowercase()));
    ok_chars
        && !name.starts_with('.')
        && ext.is_some_and(|(stem, e)| !stem.is_empty() && SPICE_EXTENSIONS.contains(&e.as_str()))
}

/// Each deck by BLAKE3, read once per process (under a `Mutex` map, never
/// inside `OnceLock::get_or_init`, so no rayon job runs in the cell's
/// initialiser).
fn deck(blake3: &str, bytes: &[u8]) -> Arc<ryu_spice::deck::Deck> {
    type Seen = Mutex<BTreeMap<String, Arc<ryu_spice::deck::Deck>>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(d) = seen.lock().unwrap_or_else(|p| p.into_inner()).get(blake3) {
        return d.clone();
    }
    let d = Arc::new(ryu_spice::deck::read(bytes));
    seen.lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(blake3.to_owned(), d.clone());
    d
}

#[derive(Clone, Debug)]
pub struct Library {
    /// `self`, or the alias this project names it by.
    pub alias: String,
    /// The library project's folder relative to this project (`""` for
    /// this project's own library, `../passives` for an alias's).
    pub base: String,
    /// A hash of every file the library holds: writes are guarded by it.
    pub revision: String,
    pub symbols: BTreeMap<Id, Loaded<Symbol>>,
    pub footprints: BTreeMap<Id, Loaded<Footprint>>,
    pub components: BTreeMap<Id, Loaded<LibComp>>,
    /// By file name (`r_0402.step`).
    pub models: BTreeMap<String, ModelFile>,
    /// SPICE files by name (`opamp.lib`).
    pub spice: BTreeMap<String, SpiceFile>,
    /// Touchstone files by name (`usb_c.s4p`, ryueda 12.D).
    pub touchstone: BTreeMap<String, TouchstoneFile>,
    /// `library/standards.json` as read, if the library has one.
    pub standards: Option<Loaded<Standards>>,
    /// Title-block templates (plan 18.A), with their faults (an image
    /// named but missing or unreadable is one).
    pub title_blocks: BTreeMap<Id, Loaded<crate::title_block::Template>>,
    /// The PNG logos beside them, by file name.
    pub title_images: BTreeMap<String, Arc<[u8]>>,
    /// Harness types (plan 18.C), each with its own faults; the faults of
    /// nesting (cycles, types not there) are `check`'s, across libraries.
    pub harnesses: BTreeMap<Id, Loaded<crate::harness::Type>>,
    /// Schematic rules (ryueda 18.D), each with its own faults: a rule
    /// with an error is left out of the layers.
    pub rules: BTreeMap<Id, Loaded<crate::rulelang::rule::Rule>>,
    /// Files in the library that are none of these: a bad name, or a
    /// folder or file ryueda doesn't know.
    pub faults: Vec<Fault>,
}

/// Each Part 21 check by BLAKE3, so a model shared by many footprints, or
/// read again after an edit elsewhere, is parsed once per process.
fn parsed(blake3: &str, bytes: &[u8]) -> Option<String> {
    static SEEN: OnceLock<Mutex<BTreeMap<String, Option<String>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(r) = seen.lock().unwrap_or_else(|p| p.into_inner()).get(blake3) {
        return r.clone();
    }
    let r = ryu_part21::parse(bytes).err().map(|e| e.to_string());
    seen.lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(blake3.to_owned(), r.clone());
    r
}

/// A file of one folder: its name and bytes.
type Named = (String, Arc<[u8]>);

/// Feeds one length-prefixed piece to a revision hash.
fn piece(h: &mut blake3::Hasher, bytes: &[u8]) {
    h.update(&(bytes.len() as u64).to_le_bytes());
    h.update(bytes);
}

/// The ID a file is named by (`r.json` is `r`), if its name is one.
fn file_id(name: &str, ext: &str) -> Option<Id> {
    Id::parse(name.strip_suffix(ext)?, "library object").ok()
}

/// Reads the library of the project at `base` (relative to the project
/// being loaded, `""` for itself), named `alias`.
pub fn load(src: &dyn Source, alias: &str, base: &str) -> Result<Library> {
    let dir = join(base, DIR);
    let mut faults = Vec::new();
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"ryueda.library.1");
    // Every file, in path order, for the revision and the loaders.
    let mut files: BTreeMap<&'static str, Vec<Named>> = BTreeMap::new();
    let mut standards_bytes: Option<Arc<[u8]>> = None;
    for (name, kind) in src.list(&dir)? {
        let at = join(&dir, &name);
        if name == standards::FILE && kind == Kind::File {
            let bytes = src
                .read_shared(&at)?
                .ok_or_else(|| Error::new(Code::NotFound, format!("{at} vanished")))?;
            piece(&mut hasher, name.as_bytes());
            piece(&mut hasher, &bytes);
            standards_bytes = Some(bytes);
            continue;
        }
        let known = [
            SYMBOLS,
            FOOTPRINTS,
            COMPONENTS,
            MODELS,
            SPICE,
            TOUCHSTONE,
            TITLE_BLOCKS,
            HARNESSES,
            RULES,
        ]
        .into_iter()
        .find(|f| *f == name);
        let (Some(folder), Kind::Dir) = (known, kind) else {
            faults.push(unknown(&at));
            continue;
        };
        for (file, kind) in src.list(&at)? {
            let path = join(&at, &file);
            // A rule's test cases (ryueda 18.D): `lint test`'s, not the
            // library's.
            if folder == RULES && kind == Kind::Dir && file.ends_with(".test") {
                continue;
            }
            if kind != Kind::File {
                faults.push(unknown(&path));
                continue;
            }
            let bytes = src
                .read_shared(&path)?
                .ok_or_else(|| Error::new(Code::NotFound, format!("{path} vanished")))?;
            piece(&mut hasher, join(folder, &file).as_bytes());
            piece(&mut hasher, &bytes);
            files.entry(folder).or_default().push((file, bytes));
        }
    }
    let standards = standards_bytes.map(|bytes| {
        let path = join(&dir, standards::FILE);
        match doc::read::<Standards>(&bytes, &path, standards::KIND, standards::FORMAT) {
            Ok(s) => Loaded {
                faults: s
                    .check()
                    .into_iter()
                    .map(|f| f.with("path", &path))
                    .collect(),
                item: Ok(s),
            },
            Err(e) => Loaded {
                item: Err(e),
                faults: Vec::new(),
            },
        }
    });
    let take = |folder: &str| files.get(folder).cloned().unwrap_or_default();
    let symbols = read_all(&take(SYMBOLS), &dir, SYMBOLS, &mut faults, |b, p| {
        let s: Symbol = doc::read(b, p, symbol::KIND, symbol::FORMAT)?;
        let faults = s.check();
        Ok((s, faults))
    });
    let mut models = BTreeMap::new();
    for (file, bytes) in take(MODELS) {
        let is_step = file
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| ext == "step" && Id::parse(stem, "model").is_ok());
        if !is_step {
            faults.push(unknown(&join(&join(&dir, MODELS), &file)));
            continue;
        }
        let blake3 = blake3::hash(&bytes).to_hex().to_string();
        models.insert(
            file,
            ModelFile {
                unreadable: None,
                len: bytes.len(),
                blake3,
                bytes: None,
            },
        );
    }
    // Model files parse in parallel, each once per process.
    let model_bytes = take(MODELS);
    let checked: Vec<(String, Option<String>)> = model_bytes
        .par_iter()
        .filter_map(|(file, bytes)| {
            let m = models.get(file)?;
            Some((file.clone(), parsed(&m.blake3, bytes)))
        })
        .collect();
    for (file, why) in checked {
        models.get_mut(&file).expect("listed").unreadable = why;
    }
    let spice_files: Vec<Named> = take(SPICE)
        .into_iter()
        .filter(|(file, _)| {
            let ok = spice_name(file);
            if !ok {
                faults.push(unknown(&join(&join(&dir, SPICE), file)));
            }
            ok
        })
        .collect();
    let spice: BTreeMap<String, SpiceFile> = spice_files
        .par_iter()
        .map(|(file, bytes)| {
            let blake3 = blake3::hash(bytes).to_hex().to_string();
            let deck = deck(&blake3, bytes);
            (
                file.clone(),
                SpiceFile {
                    blake3,
                    len: bytes.len(),
                    deck,
                    bytes: bytes.clone(),
                },
            )
        })
        .collect();
    let touchstone_files: Vec<(Named, usize)> = take(TOUCHSTONE)
        .into_iter()
        .filter_map(|named| match touchstone_ports(&named.0) {
            Some(n) => Some((named, n)),
            None => {
                faults.push(unknown(&join(&join(&dir, TOUCHSTONE), &named.0)));
                None
            }
        })
        .collect();
    let touchstone: BTreeMap<String, TouchstoneFile> = touchstone_files
        .par_iter()
        .map(|((file, bytes), ports)| {
            let blake3 = blake3::hash(bytes).to_hex().to_string();
            let read = touchstone(&blake3, bytes, *ports);
            (
                file.clone(),
                TouchstoneFile {
                    blake3,
                    len: bytes.len(),
                    ports: *ports,
                    read,
                },
            )
        })
        .collect();
    let footprints = read_all(&take(FOOTPRINTS), &dir, FOOTPRINTS, &mut faults, |b, p| {
        let f: Footprint = doc::read(b, p, footprint::KIND, footprint::FORMAT)?;
        let mut faults = f.check();
        faults.extend(model_faults(&f, &models));
        Ok((f, faults))
    });
    let components = read_all(&take(COMPONENTS), &dir, COMPONENTS, &mut faults, |b, p| {
        let c: LibComp = doc::read(b, p, libcomp::KIND, libcomp::FORMAT)?;
        Ok((c, Vec::new()))
    });
    let mut title_images: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    let mut title_json: Vec<Named> = Vec::new();
    for (file, bytes) in take(TITLE_BLOCKS) {
        if crate::title_block::image_name_ok(&file) {
            title_images.insert(file, bytes);
        } else if file.ends_with(".json") {
            title_json.push((file, bytes));
        } else {
            faults.push(unknown(&join(&join(&dir, TITLE_BLOCKS), &file)));
        }
    }
    let mut title_blocks = read_all(&title_json, &dir, TITLE_BLOCKS, &mut faults, |b, p| {
        let t: crate::title_block::Template =
            doc::read(b, p, crate::title_block::KIND, crate::title_block::FORMAT)?;
        let faults = t.check();
        Ok((t, faults))
    });
    let harnesses = read_all(&take(HARNESSES), &dir, HARNESSES, &mut faults, |b, p| {
        let t: crate::harness::Type =
            doc::read(b, p, crate::harness::KIND, crate::harness::FORMAT)?;
        let faults = t.check();
        Ok((t, faults))
    });
    let rules = read_all(
        &take(RULES),
        &dir,
        RULES,
        &mut faults,
        crate::rulelang::rule::read,
    );
    // A logo named but not there, or not a PNG within the limits.
    for (id, l) in title_blocks.iter_mut() {
        let Ok(t) = &l.item else { continue };
        let path = join(&join(&dir, TITLE_BLOCKS), &format!("{id}.json"));
        for (v, d) in &t.variants {
            for (i, im) in d.images.iter().enumerate() {
                let why = match title_images.get(&im.file) {
                    None => Some(format!("{} isn't beside the template", im.file)),
                    Some(b) => crate::title_block::png_fault(b),
                };
                if let Some(why) = why {
                    l.faults.push(
                        Fault::error(Code::TitleBlockInvalid, why)
                            .with(
                                "pointer",
                                format!("/variants/{}/images/{i}/file", v.as_str()),
                            )
                            .with("path", &path),
                    );
                }
            }
        }
    }
    Ok(Library {
        alias: alias.to_owned(),
        base: base.to_owned(),
        revision: hasher.finalize().to_hex()[..32].to_owned(),
        symbols,
        footprints,
        components,
        models,
        spice,
        touchstone,
        standards,
        title_blocks,
        title_images,
        harnesses,
        rules,
        faults,
    })
}

fn unknown(path: &str) -> Fault {
    Fault::warning(
        Code::UnknownFile,
        format!("{path} isn't a file ryueda's library holds"),
    )
    .with("path", path)
}

/// Reads every `<id>.json` of one folder in parallel, each with its
/// faults and its path in their details.
fn read_all<T: Send>(
    files: &[Named],
    dir: &str,
    folder: &str,
    faults: &mut Vec<Fault>,
    read: impl Fn(&[u8], &str) -> Result<(T, Vec<Fault>)> + Sync,
) -> BTreeMap<Id, Loaded<T>> {
    let at = join(dir, folder);
    let mut named = Vec::new();
    for (file, bytes) in files {
        match file_id(file, ".json") {
            Some(id) => named.push((id, join(&at, file), bytes)),
            None => faults.push(unknown(&join(&at, file))),
        }
    }
    named
        .into_par_iter()
        .map(|(id, path, bytes)| {
            let loaded = match read(bytes, &path) {
                Ok((item, faults)) => Loaded {
                    item: Ok(item),
                    faults: faults.into_iter().map(|f| f.with("path", &path)).collect(),
                },
                Err(e) => Loaded {
                    item: Err(e),
                    faults: Vec::new(),
                },
            };
            (id, loaded)
        })
        .collect()
}

/// A ryucad model's project, judged without the disk (ryueda 9.B): a
/// relative path, `/`-separated. Whether the folder is there is
/// `board mcad`'s to find, where the disk is.
fn ryucad_model_fault(project: &str, i: usize) -> Option<Fault> {
    let absolute = project.is_empty()
        || project.starts_with('/')
        || project.contains('\\')
        || project.as_bytes().get(1) == Some(&b':');
    absolute.then(|| {
        Fault::error(
            Code::ModelProjectMissing,
            format!("{project:?} isn't a project folder relative to this project"),
        )
        .with("pointer", format!("/models/{i}/model/ryucad/project"))
        .with("project", project)
        .with("reason", "absolute")
    })
}

/// What a footprint's models find: a path outside `library/models/`, a
/// file that isn't there, isn't the bytes the footprint names, or isn't
/// STEP.
fn model_faults(f: &Footprint, models: &BTreeMap<String, ModelFile>) -> Vec<Fault> {
    let mut out = Vec::new();
    for (i, placed) in f.models.iter().enumerate() {
        let m = match &placed.model {
            Model::Step(m) => m,
            Model::Ryucad(r) => {
                out.extend(ryucad_model_fault(&r.project, i));
                continue;
            }
        };
        let ptr = format!("/models/{i}/model/step");
        let file = m
            .path
            .strip_prefix("library/models/")
            .filter(|f| !f.contains('/'));
        let Some(found) = file.and_then(|f| models.get(f)) else {
            out.push(
                Fault::error(
                    Code::ModelFileMissing,
                    format!("{} isn't a model file under library/models/", m.path),
                )
                .with("pointer", &ptr)
                .with("model", &m.path),
            );
            continue;
        };
        if found.blake3 != m.blake3 {
            out.push(
                Fault::error(
                    Code::ModelFileChanged,
                    format!(
                        "{} isn't the file the footprint was written against",
                        m.path
                    ),
                )
                .with("pointer", &ptr)
                .with("model", &m.path)
                .with("expected", &m.blake3)
                .with("found", &found.blake3),
            );
        } else if let Some(why) = &found.unreadable {
            out.push(
                Fault::error(
                    Code::ModelUnreadable,
                    format!("{} isn't STEP: {why}", m.path),
                )
                .with("pointer", &ptr)
                .with("model", &m.path)
                .with("reason", why),
            );
        }
    }
    out
}

impl Library {
    /// The path of an object's file, relative to the project.
    pub fn path(&self, kind: ObjKind, id: &Id) -> String {
        join(
            &join(&join(&self.base, DIR), kind.folder()),
            &format!("{id}.json"),
        )
    }

    /// The IDs of every object of `kind`, as files name them.
    pub fn ids(&self, kind: ObjKind) -> Vec<&Id> {
        match kind {
            ObjKind::Symbol => self.symbols.keys().collect(),
            ObjKind::Footprint => self.footprints.keys().collect(),
            ObjKind::Libcomp => self.components.keys().collect(),
        }
    }

    /// Whether any object of `kind` has the ID `id`.
    pub fn has(&self, kind: ObjKind, id: &str) -> bool {
        self.ids(kind).iter().any(|i| i.as_str() == id)
    }
}

/// Gives each component of `lib` the faults its checks find against the
/// symbol and footprints it names, all in `lib`: a pinned component's
/// library (a library project's files name only their own library, so a
/// reference to another is `library_nested`).
pub(crate) fn judge_own(lib: &mut Library) {
    let own = |r: &crate::libcomp::LibRef| {
        r.library
            .as_ref()
            .is_none_or(|l| l.as_str() == crate::project::SELF)
    };
    let nested = |r: &crate::libcomp::LibRef| {
        Error::new(
            Code::LibraryNested,
            format!(
                "a library project's files name only their own library, not {}'s",
                r.id
            ),
        )
    };
    let mut found = Vec::new();
    for (id, c) in &lib.components {
        let Ok(c) = &c.item else { continue };
        let symbol = if own(&c.symbol) {
            lib.symbols.get(&c.symbol.id).map_or_else(
                || {
                    Err(Error::new(
                        Code::NotFound,
                        format!("{} isn't in the library", c.symbol.id),
                    ))
                },
                |l| l.item.as_ref().map_err(Clone::clone),
            )
        } else {
            Err(nested(&c.symbol))
        };
        let fps: Vec<Result<&Footprint>> = c
            .footprints
            .iter()
            .map(|u| {
                if !own(&u.footprint) {
                    return Err(nested(&u.footprint));
                }
                lib.footprints.get(&u.footprint.id).map_or_else(
                    || {
                        Err(Error::new(
                            Code::NotFound,
                            format!("{} isn't in the library", u.footprint.id),
                        ))
                    },
                    |l| l.item.as_ref().map_err(Clone::clone),
                )
            })
            .collect();
        let path = lib.path(ObjKind::Libcomp, id);
        let sym = symbol.as_ref().ok().copied();
        let sim = crate::sim::check::check(c, sym, lib);
        let si = crate::si::binding::check(c, sym, lib);
        let faults: Vec<Fault> = c
            .check(symbol, &fps)
            .into_iter()
            .chain(c.check_data())
            .chain(sim)
            .chain(si)
            .chain(c.judge_jumper(sym))
            .map(|f| f.with("path", &path))
            .collect();
        found.push((id.clone(), faults));
    }
    for (id, faults) in found {
        lib.components.get_mut(&id).expect("judged").faults = faults;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::footprint::tests::r0402;
    use crate::libcomp::tests::r_100k;
    use crate::symbol::tests::resistor;

    #[test]
    fn a_file_the_library_doesnt_hold_is_unknown() {
        let mut files: std::collections::BTreeMap<String, Vec<u8>> = Default::default();
        files.insert("library/notes.txt".into(), b"x".to_vec());
        let lib = load(&files, "self", "").unwrap();
        assert!(
            lib.faults
                .iter()
                .any(|f| f.error.code == Code::UnknownFile && !f.is_error()),
            "{:?}",
            lib.faults
        );
    }

    #[test]
    fn a_library_loads_its_title_blocks_and_their_logos() {
        let tpl = crate::doc::to_string(
            &serde_json::json!({"name": "Acme", "variants": {"first": {
                "size": [100_000_000, 20_000_000],
                "images": [{"rect": [0, 0, 10_000_000, 10_000_000], "file": "acme.png"}]
            }}}),
            crate::title_block::KIND,
            crate::title_block::FORMAT,
        );
        let missing = crate::doc::to_string(
            &serde_json::json!({"name": "M", "variants": {"first": {
                "size": [10_000_000, 10_000_000],
                "images": [{"rect": [0, 0, 1_000_000, 1_000_000], "file": "gone.png"}]}}}),
            crate::title_block::KIND,
            crate::title_block::FORMAT,
        );
        let png = tiny_png();
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        files.insert("library/title_blocks/acme.json".into(), tpl.into_bytes());
        files.insert("library/title_blocks/acme.png".into(), png.clone());
        files.insert(
            "library/title_blocks/missing.json".into(),
            missing.into_bytes(),
        );
        let lib = load(&files, "acme_org", "").unwrap();
        let t = lib.title_blocks[&Id::parse("acme", "title_block").unwrap()]
            .item
            .as_ref()
            .unwrap();
        assert_eq!(t.name, "Acme");
        assert_eq!(&*lib.title_images["acme.png"], &png[..]);
        let m = &lib.title_blocks[&Id::parse("missing", "title_block").unwrap()];
        assert_eq!(
            m.faults[0].error.details["pointer"],
            "/variants/first/images/0/file"
        );
    }

    #[test]
    fn a_library_loads_its_harness_types() {
        let spi = crate::doc::to_string(
            &serde_json::json!({"name": "SPI", "members": [
                {"name": "SCK", "kind": "net"},
                {"name": "CS", "kind": "bus", "of": "CS[0..1]"}
            ]}),
            crate::harness::KIND,
            crate::harness::FORMAT,
        );
        let bad = crate::doc::to_string(
            &serde_json::json!({"name": "B", "members": [{"name": "H", "kind": "harness"}]}),
            crate::harness::KIND,
            crate::harness::FORMAT,
        );
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        files.insert("library/harnesses/spi.json".into(), spi.into_bytes());
        files.insert("library/harnesses/bad.json".into(), bad.into_bytes());
        let lib = load(&files, "self", "").unwrap();
        assert!(lib.faults.is_empty(), "{:?}", lib.faults);
        let t = lib.harnesses[&Id::parse("spi", "harness").unwrap()]
            .item
            .as_ref()
            .unwrap();
        assert_eq!(t.members.len(), 2);
        let b = &lib.harnesses[&Id::parse("bad", "harness").unwrap()];
        assert_eq!(b.faults[0].error.code, Code::HarnessInvalid);
        assert_eq!(b.faults[0].error.details["pointer"], "/members/0/of");
    }

    /// A 1 × 1 PNG, red.
    pub(crate) fn tiny_png() -> Vec<u8> {
        let mut px = resvg::tiny_skia::Pixmap::new(1, 1).unwrap();
        px.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        px.encode_png().unwrap()
    }

    /// A library's files, as a project holds them.
    pub fn files(step: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut f = r0402();
        let Model::Step(m) = &mut f.models[0].model else {
            unreachable!()
        };
        m.blake3 = blake3::hash(step).to_hex().to_string();
        [
            (
                "library/symbols/r.json",
                doc::to_string(&resistor(), symbol::KIND, 1).into_bytes(),
            ),
            (
                "library/footprints/r_0402_1005metric.json",
                doc::to_string(&f, footprint::KIND, 1).into_bytes(),
            ),
            (
                "library/components/r_100k.json",
                doc::to_string(&r_100k(), libcomp::KIND, 1).into_bytes(),
            ),
            ("library/models/r_0402_1005metric.step", step.to_vec()),
        ]
        .into_iter()
        .map(|(p, b)| (p.to_owned(), b))
        .collect()
    }

    #[test]
    fn spice_files_are_read_once_each_and_named_plainly() {
        let mut fs = files(STEP);
        fs.insert(
            "library/spice/Opamp.LIB".into(),
            b".subckt OP a b\n.ends\n".to_vec(),
        );
        fs.insert("library/spice/notes.txt".into(), b"x".to_vec());
        fs.insert("library/spice/sub/x.lib".into(), b"x".to_vec());
        let lib = load(&fs, "self", "").unwrap();
        let f = &lib.spice["Opamp.LIB"];
        assert_eq!(f.deck.subckts[0].name, "OP");
        assert_eq!(f.len, 21);
        let unknown: Vec<&str> = lib
            .faults
            .iter()
            .map(|f| f.error.details["path"].as_str().unwrap())
            .collect();
        // The folder is faulted while listing, the bad name after.
        assert_eq!(unknown, ["library/spice/sub", "library/spice/notes.txt"]);
        assert!(
            spice_name("a-b_c.1.sp")
                && spice_name("X.CIR")
                && !spice_name(".lib")
                && !spice_name("a b.lib")
                && !spice_name("x.txt")
        );
    }

    #[test]
    fn a_standards_file_is_read_with_its_faults_and_its_revision() {
        let plain = load(&files(STEP), "self", "").unwrap();
        assert!(plain.standards.is_none());
        let mut fs = files(STEP);
        fs.insert(
            "library/standards.json".into(),
            b"{\"format\": 1, \"kind\": \"ryueda.standards\", \"shapes\": \"iec\"}\n".to_vec(),
        );
        let lib = load(&fs, "self", "").unwrap();
        assert!(lib.faults.is_empty(), "{:?}", lib.faults);
        let st = lib.standards.as_ref().unwrap();
        assert_eq!(
            st.item.as_ref().unwrap().shapes,
            crate::standards::Shapes::Iec
        );
        assert_ne!(lib.revision, plain.revision);
        fs.insert(
            "library/standards.json".into(),
            b"{\"format\": 1, \"kind\": \"ryueda.standards\", \"grid_nm\": 0}\n".to_vec(),
        );
        let bad = load(&fs, "self", "").unwrap();
        let f = &bad.standards.as_ref().unwrap().faults[0];
        assert_eq!(f.error.code, Code::StandardsInvalid);
        assert_eq!(f.error.details["path"], "library/standards.json");
        assert_eq!(f.error.details["pointer"], "/grid_nm");
    }

    pub const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('r','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn a_library_reads_every_object_with_its_faults() {
        let lib = load(&files(STEP), "self", "").unwrap();
        assert_eq!(lib.symbols.len(), 1);
        assert!(lib.symbols.values().all(Loaded::is_sound));
        let f = &lib.footprints[&Id::parse("r_0402_1005metric", "f").unwrap()];
        assert!(f.is_sound(), "{:?}", f.faults);
        assert_eq!(lib.models["r_0402_1005metric.step"].len, STEP.len());
        assert!(lib.faults.is_empty());
        assert_eq!(lib.revision.len(), 32);
        assert_eq!(
            lib.path(ObjKind::Libcomp, &Id::parse("r_100k", "c").unwrap()),
            "library/components/r_100k.json"
        );
    }

    #[test]
    fn models_must_be_there_as_written_and_step() {
        let mut fs = files(STEP);
        fs.insert(
            "library/models/r_0402_1005metric.step".into(),
            b"not step".to_vec(),
        );
        let lib = load(&fs, "self", "").unwrap();
        let codes = |lib: &Library| -> Vec<Code> {
            lib.footprints
                .values()
                .flat_map(|f| f.faults.iter().map(|x| x.error.code))
                .collect()
        };
        assert_eq!(codes(&lib), [Code::ModelFileChanged]);
        let mut fs = files(b"not step");
        fs.insert(
            "library/models/r_0402_1005metric.step".into(),
            b"not step".to_vec(),
        );
        let lib = load(&fs, "self", "").unwrap();
        assert_eq!(codes(&lib), [Code::ModelUnreadable]);
        let mut fs = files(STEP);
        fs.remove("library/models/r_0402_1005metric.step");
        let lib = load(&fs, "self", "").unwrap();
        assert_eq!(codes(&lib), [Code::ModelFileMissing]);
        let f = &lib.footprints.values().next().unwrap().faults[0];
        assert_eq!(
            f.error.details["path"],
            "library/footprints/r_0402_1005metric.json"
        );
    }

    /// The library's files with the footprint's model a ryucad part at
    /// `project` (ryueda 9.B), written at the footprint's format 2.
    fn with_ryucad_model(project: &str) -> BTreeMap<String, Vec<u8>> {
        let mut fs = files(STEP);
        let mut f = r0402();
        f.models[0].model = Model::Ryucad(crate::footprint::RyucadModel {
            project: project.into(),
            part: "heatsink".into(),
            rev: "working".into(),
        });
        assert_eq!(footprint::format_of(&f), 2);
        fs.insert(
            "library/footprints/r_0402_1005metric.json".into(),
            doc::to_string(&f, footprint::KIND, footprint::format_of(&f)).into_bytes(),
        );
        fs
    }

    #[test]
    fn a_ryucad_part_is_a_model_judged_by_its_path() {
        let lib = load(&with_ryucad_model("../mech"), "self", "").unwrap();
        let f = lib.footprints.values().next().unwrap();
        assert!(f.is_sound(), "{:?}", f.faults);
        for (bad, reason) in [
            ("/abs/mech", "absolute"),
            ("C:\\mech", "absolute"),
            ("", "absolute"),
        ] {
            let lib = load(&with_ryucad_model(bad), "self", "").unwrap();
            let f = &lib.footprints.values().next().unwrap().faults[0];
            assert_eq!(f.error.code, Code::ModelProjectMissing, "{bad}");
            assert_eq!(f.error.details["reason"], reason, "{bad}");
            assert_eq!(f.error.details["pointer"], "/models/0/model/ryucad/project");
        }
        // A STEP-only footprint is still written at format 1.
        assert_eq!(footprint::format_of(&r0402()), 1);
    }

    #[test]
    fn the_revision_follows_every_file_and_bad_files_are_faults() {
        let a = load(&files(STEP), "self", "").unwrap();
        let mut fs = files(STEP);
        fs.insert("library/symbols/Bad Name.json".into(), b"{}".to_vec());
        fs.insert("library/notes.txt".into(), b"hi".to_vec());
        fs.insert("library/symbols/broken.json".into(), b"{".to_vec());
        let b = load(&fs, "self", "").unwrap();
        assert_ne!(a.revision, b.revision);
        assert_eq!(b.faults.len(), 2);
        let broken = &b.symbols[&Id::parse("broken", "s").unwrap()];
        assert_eq!(broken.item.as_ref().unwrap_err().code, Code::InvalidJson);
        // A library project's files sit under its own folder.
        let moved: BTreeMap<String, Vec<u8>> = files(STEP)
            .into_iter()
            .map(|(p, b)| (format!("../lib/{p}"), b))
            .collect();
        let c = load(&moved, "lib", "../lib").unwrap();
        assert_eq!(c.revision, a.revision);
        assert_eq!(
            c.path(ObjKind::Symbol, &Id::parse("r", "s").unwrap()),
            "../lib/library/symbols/r.json"
        );
    }
}
