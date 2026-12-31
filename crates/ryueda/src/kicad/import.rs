//! `import.kicad`: KiCad libraries into this project's library, or with
//! `into` a library project's it names. Every file is read, every ID
//! worked out and every object checked before anything is written; then
//! the files that differ are written in one logged, undoable change,
//! guarded by the library's revision. IDs come from KiCad's names (the
//! library's and the item's), so importing again finds the same objects:
//! unchanged ones are left alone, changed ones written again, and nothing
//! is deleted.

use super::Notes;
use super::footprint::{self as kfp, ModelRef};
use super::spice::{SpiceStore, bind_from_file, sim_dropped};
use super::symbol::{self as ksym, Item};
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::footprint::{self, Footprint, Model, Placed, StepModel};
use crate::id::Id;
use crate::libcomp::{self, LibComp, LibRef, Offer, Use};
pub(crate) use crate::libimport::{Planned, Stored, refusal, store_model};
use crate::library::ObjKind;
use crate::name;
use crate::project::SELF;
use crate::server::check_revision;
use crate::session::Session;
use crate::symbol::{self, Symbol};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The line that keeps model files byte for byte in Git.
pub const MODELS_LINE: &str = "library/models/** binary";
/// The line that keeps SPICE files byte for byte in Git (no end-of-line
/// conversion: PDM hashes their bytes).
pub const SPICE_LINE: &str = "library/spice/** -text";
/// Where those lines go, beside the library project's manifest.
pub const GITATTRIBUTES: &str = crate::project::ATTRIBUTES;

/// What an import is asked to read, every path absolute.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// `.kicad_sym` files and `.kicad_symdir` folders (KiCad 10), `.pretty`
    /// folders (or `.kicad_mod` files in
    /// one) and `.3dshapes` folders.
    pub paths: Vec<PathBuf>,
    /// Where to look for footprints symbols name: folders holding
    /// `<library>.pretty` folders, or a `.pretty` folder itself.
    pub footprints: Vec<PathBuf>,
    /// Where KiCad's model variables (`${KICAD10_3DMODEL_DIR}`, …) point,
    /// tried first; [`import`] then tries the environment, KiCad's
    /// `kicad_common.json` and its default folders (`kicad::vars`).
    pub models: Vec<PathBuf>,
    /// What `Sim.Library` paths' variables stand for, and where relative
    /// ones are also looked for, after the symbol file's own folder.
    pub spice: Vec<PathBuf>,
    /// The library to write: this project's (`None`) or an alias's.
    pub into: Option<String>,
    pub dry_run: bool,
}

/// A source file's path as the answer shows it.
fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    String::from_utf8(bytes).map_err(|_| {
        Error::new(
            Code::KicadUnreadable,
            format!("{} isn't UTF-8", path.display()),
        )
        .with("path", path)
    })
}

/// The stem of `p`'s name with `ext` taken off, if it ends so.
fn stem<'a>(p: &'a Path, ext: &str) -> Option<&'a str> {
    p.file_name()?.to_str()?.strip_suffix(ext)
}

/// A footprint to read: its KiCad library (the `.pretty` folder's stem)
/// and name, and its file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FpSource {
    lib: String,
    name: String,
    file: PathBuf,
}

/// The `.kicad_mod` files of a `.pretty` folder, by name.
fn pretty(dir: &Path) -> Result<Vec<FpSource>> {
    let lib = stem(dir, ".pretty").unwrap_or_default().to_owned();
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| Error::io(dir, &e))? {
        let e = e.map_err(|e| Error::io(dir, &e))?;
        let file = e.path();
        if let Some(name) = stem(&file, ".kicad_mod") {
            out.push(FpSource {
                lib: lib.clone(),
                name: name.to_owned(),
                file: file.clone(),
            });
        }
    }
    out.sort();
    Ok(out)
}

/// What the positional paths are.
#[derive(Default)]
struct Sources {
    symbols: Vec<PathBuf>,
    footprints: Vec<FpSource>,
    pretties: Vec<PathBuf>,
    shapes: Vec<PathBuf>,
}

fn classify(paths: &[PathBuf]) -> Result<Sources> {
    let mut s = Sources::default();
    for p in paths {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        if !p.exists() {
            return Err(
                Error::new(Code::NotFound, format!("{} isn't there", p.display())).with("path", p),
            );
        }
        match (ext.as_deref(), p.is_dir()) {
            (Some("kicad_sym"), false) | (Some("kicad_symdir"), true) => s.symbols.push(p.clone()),
            (Some("pretty"), true) => {
                s.footprints.extend(pretty(p)?);
                s.pretties.push(p.clone());
            }
            (Some("kicad_mod"), false) => s.footprints.push(FpSource {
                lib: p
                    .parent()
                    .and_then(|d| stem(d, ".pretty"))
                    .unwrap_or_default()
                    .to_owned(),
                name: stem(p, ".kicad_mod").unwrap_or_default().to_owned(),
                file: p.clone(),
            }),
            (Some("3dshapes"), true) => s.shapes.push(p.clone()),
            (Some("lib" | "dcm" | "mod"), false) => {
                return Err(Error::new(
                    Code::KicadLegacyUnsupported,
                    format!(
                        "{} is a KiCad 5 library; open and save it in KiCad 6 or later",
                        p.display()
                    ),
                )
                .with("path", p));
            }
            _ => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "{} isn't a .kicad_sym file, a .kicad_symdir, .pretty or .3dshapes folder or a .kicad_mod file",
                        p.display()
                    ),
                )
                .with("path", p));
            }
        }
    }
    Ok(s)
}

/// `Lib:Name` as a symbol's `Footprint` property names it, found in the
/// positional `.pretty` folders, then in each `--footprints` folder.
fn find_footprint(lib: &str, name: &str, s: &Sources, dirs: &[PathBuf]) -> Option<FpSource> {
    let file = format!("{name}.kicad_mod");
    let pretty = format!("{lib}.pretty");
    let candidates = s
        .pretties
        .iter()
        .chain(dirs.iter())
        .flat_map(|d| {
            let own = d.file_name().is_some_and(|n| n == pretty.as_str());
            [
                own.then(|| d.join(&file)),
                Some(d.join(&pretty).join(&file)),
            ]
        })
        .flatten();
    for c in candidates {
        if c.is_file() {
            return Some(FpSource {
                lib: lib.to_owned(),
                name: name.to_owned(),
                file: c,
            });
        }
    }
    None
}

/// The ID an item takes: its readable form of `<library> <item>`,
/// numbered on a collision within this import.
fn id_for(lib: &str, item: &str, taken: &mut BTreeSet<String>) -> Id {
    let text = if lib.is_empty() {
        item.to_owned()
    } else {
        format!("{lib} {item}")
    };
    let id = name::free(&text, |s| taken.contains(s));
    taken.insert(id.to_string());
    id
}

/// A symbol's `Footprint` as a library and a name: `Lib:Name` as written,
/// or a bare name (vendor downloads write `PDIP8_300MC_MCH`) as the one
/// `.pretty` folder given in this import that holds it, as KiCad resolves
/// a bare name against the project's tables (#1738). `Err` holds the
/// candidates when none or several do.
fn footprint_name(
    fp: &str,
    given: &[FpSource],
) -> std::result::Result<(String, String), Vec<String>> {
    if let Some((l, n)) = fp.split_once(':') {
        return Ok((l.to_owned(), n.to_owned()));
    }
    let hits: Vec<&FpSource> = given.iter().filter(|s| s.name == fp).collect();
    match hits.as_slice() {
        [one] => Ok((one.lib.clone(), fp.to_owned())),
        many => Err(many
            .iter()
            .map(|s| format!("{}:{}", s.lib, s.name))
            .collect()),
    }
}

/// What a symbol's properties give a library component; the rest are
/// parameters, as written.
pub(crate) fn component(
    props: &[(String, String)],
    symbol: LibRef,
    footprints: Vec<Use>,
) -> LibComp {
    let squash = |k: &str| -> String {
        k.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    const MAKER: [&str; 5] = ["manufacturer", "mfr", "mf", "manufacturername", "mfrname"];
    const MPN: [&str; 7] = [
        "mpn",
        "manufacturerpartnumber",
        "mfrpn",
        "mfrpartnumber",
        "mfpn",
        "manufacturerpn",
        "partnumber",
    ];
    const OFFERS: [(&str, &[&str]); 3] = [
        (
            "LCSC",
            &[
                "lcsc",
                "lcscpart",
                "lcscpartnumber",
                "lcscpn",
                "jlcpcbpart",
                "jlcpcbpartnumber",
            ],
        ),
        (
            "DigiKey",
            &["digikey", "digikeypn", "digikeypartnumber", "dkpn"],
        ),
        ("Mouser", &["mouser", "mouserpn", "mouserpartnumber"]),
    ];
    let mut c = LibComp {
        symbol,
        prefix: "U".to_owned(),
        value: String::new(),
        description: String::new(),
        datasheet: String::new(),
        maker_datasheet: String::new(),
        parameters: BTreeMap::new(),
        manufacturer: String::new(),
        mpn: String::new(),
        offers: Vec::new(),
        category: None,
        alternates: Vec::new(),
        footprints,
        sim: None,
        si: None,
        jumper: None,
        pin_data: BTreeMap::new(),
        footprint_only: false,
        assembly: Default::default(),
    };
    let mut moved: BTreeMap<&'static str, String> = BTreeMap::new();
    for (k, v) in props {
        let key = squash(k);
        match k.as_str() {
            _ if crate::kicad::sim::consumed(k) => {}
            "Reference" => {
                let letters = prefix_letters(v);
                if !letters.is_empty() {
                    c.prefix = letters;
                }
            }
            "Value" => c.value = v.clone(),
            "Datasheet" => c.datasheet = if v == "~" { String::new() } else { v.clone() },
            "Description" | "ki_description" => c.description = v.clone(),
            "Footprint" => {}
            _ if v.is_empty() && MAKER.iter().chain(MPN.iter()).any(|m| *m == key) => {}
            _ if MAKER.contains(&key.as_str()) && c.manufacturer.is_empty() => {
                c.manufacturer = v.clone()
            }
            _ if MPN.contains(&key.as_str()) && c.mpn.is_empty() => c.mpn = v.clone(),
            _ => match OFFERS.iter().find(|(_, keys)| keys.contains(&key.as_str())) {
                Some((supplier, _)) if !v.is_empty() => {
                    if !c.offers.iter().any(|o| o.supplier == *supplier) {
                        c.offers.push(Offer {
                            supplier: (*supplier).to_owned(),
                            sku: v.clone(),
                        });
                    }
                }
                Some(_) => {}
                None => match ryueda_parts::param::name_for(k) {
                    // A known name takes the vocabulary's spelling, so a part
                    // from any source has the same names; the first a symbol
                    // gives wins (design 347). A blank value gives none, and
                    // a dielectric written as a temperature coefficient
                    // waits for one written as such (#2151).
                    Some(name) => match ryueda_parts::param::imported(name, v) {
                        Some((n, v)) if n == name => {
                            c.parameters.entry(n.to_owned()).or_insert(v);
                        }
                        Some((n, v)) => {
                            moved.entry(n).or_insert(v);
                        }
                        None => {}
                    },
                    None => {
                        c.parameters.insert(k.clone(), v.clone());
                    }
                },
            },
        }
    }
    for (n, v) in moved {
        c.parameters.entry(n.to_owned()).or_insert(v);
    }
    if let Some((_, fp)) = props.iter().find(|(k, _)| k == "Footprint") {
        if jumper_footprint(fp) {
            c.category = Some(ryueda_parts::category::Category::Jumper);
        }
        if let Some((l, name)) = fp.split_once(':')
            && l == "Jumper"
        {
            c.jumper = kicad_jumper(name);
        }
    }
    c
}

/// The jumper a KiCad `Jumper` library symbol or footprint name states
/// (ryueda 16.E): `SolderJumper…` a solder jumper, `Jumper…` a pin-header
/// one; `_Bridged`, `_NC` bridged and `_Open`, `_NO` open; `_Bridged12`,
/// `_Bridged123` the pads bridged. `None` for a name that states no
/// state.
pub(crate) fn kicad_jumper(name: &str) -> Option<crate::libcomp::Jumper> {
    use crate::libcomp::{Jumper, JumperKind, JumperState};
    let kind = if name.starts_with("SolderJumper") {
        JumperKind::Solder
    } else if name.starts_with("Jumper") {
        JumperKind::Header
    } else {
        return None;
    };
    name.split(['_', '-']).find_map(|t| {
        let (default, groups) = match t {
            "Open" | "NO" => (JumperState::Open, Vec::new()),
            "NC" => (JumperState::Bridged, Vec::new()),
            t => {
                let pads = t.strip_prefix("Bridged")?;
                if !pads.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let group: Vec<String> = pads.chars().map(String::from).collect();
                let groups = if group.len() >= 2 {
                    vec![group]
                } else {
                    Vec::new()
                };
                (JumperState::Bridged, groups)
            }
        };
        Some(Jumper {
            kind,
            default,
            groups,
        })
    })
}

/// Whether a KiCad symbol library is KiCad's own `Jumper` one (ryueda 16.E):
/// its parts are solder, wire and header jumpers.
pub(crate) fn jumper_symbol_library(library: &str) -> bool {
    library == "Jumper"
}

/// Whether a KiCad footprint ID, `<lib>:<name>`, is one of KiCad's solder
/// jumpers: the `Jumper` library, a name starting `SolderJumper` (ryueda 16.E).
pub(crate) fn jumper_footprint(lib_id: &str) -> bool {
    lib_id
        .split_once(':')
        .is_some_and(|(l, n)| l == "Jumper" && n.starts_with("SolderJumper"))
}

/// Where a model was found, or every place tried.
enum Found {
    /// The file, where it came from and the variable its path names.
    At(PathBuf, crate::kicad::vars::From, Option<String>),
    /// Not STEP, and no STEP file beside it.
    NotStep,
    Nowhere {
        variable: Option<String>,
        tried: Vec<crate::kicad::vars::Place>,
    },
}

/// Where a model's file is, by KiCad's path: a `${NAME}` path under each
/// place `vars` gives the name (ryueda 22.C), a relative one beside the
/// `.pretty` folder then each given folder, an absolute one itself; and
/// `<Lib>.3dshapes/<file>` in a `.3dshapes` folder given itself, as a path
/// or to `--models`.
fn find_model(
    m: &ModelRef,
    pretty_dir: Option<&Path>,
    s: &Sources,
    vars: &crate::kicad::vars::Vars,
) -> Found {
    use crate::kicad::vars::{From, Place, split};
    let path = m.path.replace('\\', "/");
    let (variable, rel, mut places): (Option<String>, String, Vec<Place>) = match split(&path) {
        Some((name, rest)) => (Some(name.to_owned()), rest.to_owned(), vars.places(name)),
        None if Path::new(&path).is_absolute() => (
            None,
            path.clone(),
            vec![Place {
                from: From::Given,
                dir: PathBuf::new(),
            }],
        ),
        None => {
            let mut v: Vec<Place> = pretty_dir
                .and_then(Path::parent)
                .map(|d| Place {
                    from: From::Project,
                    dir: d.to_path_buf(),
                })
                .into_iter()
                .collect();
            v.extend(vars.given.iter().map(|d| Place {
                from: From::Given,
                dir: d.clone(),
            }));
            (None, path.clone(), v)
        }
    };
    let mut candidates: Vec<(PathBuf, From)> = places
        .iter()
        .map(|p| (rel.split('/').fold(p.dir.clone(), |a, x| a.join(x)), p.from))
        .collect();
    if let Some((folder, file)) = rel.rsplit_once('/') {
        let folder = folder.rsplit('/').next().unwrap_or(folder);
        // `--models` given that library's folder itself (#2213), before the
        // environment's places, as every folder it names is.
        let own = |d: &&PathBuf| {
            folder.ends_with(".3dshapes") && d.file_name().is_some_and(|n| n == folder)
        };
        for d in vars.given.iter().filter(own).rev() {
            candidates.insert(0, (d.join(file), From::Given));
        }
        for sh in &s.shapes {
            if sh.file_name().is_some_and(|n| n == folder) {
                candidates.push((sh.join(file), From::Given));
                places.push(Place {
                    from: From::Given,
                    dir: sh.clone(),
                });
            }
        }
    }
    let is_step = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
    };
    for (c, from) in &candidates {
        if is_step(c) {
            if c.is_file() {
                return Found::At(c.clone(), *from, variable);
            }
            continue;
        }
        for ext in ["step", "stp", "STEP", "STP"] {
            let sibling = c.with_extension(ext);
            if sibling.is_file() {
                return Found::At(sibling, *from, variable);
            }
        }
    }
    if is_step(Path::new(&rel)) {
        Found::Nowhere {
            variable,
            tried: places,
        }
    } else {
        Found::NotStep
    }
}

/// Every fault an import found reading, for one file.
fn notes_for(path: &Path, notes: &Notes, power: &[String], demorgan: &[String]) -> Vec<Fault> {
    let p = shown(path);
    let mut out = notes.faults(&p);
    if !power.is_empty() {
        out.push(
            Fault::warning(
                Code::ImportPowerSkipped,
                format!(
                    "{p}: power symbols {} skipped: a rail is a net with intent, not a component",
                    power.join(", ")
                ),
            )
            .with("path", &p)
            .with("symbols", power),
        );
    }
    if !demorgan.is_empty() {
        out.push(
            Fault::warning(
                Code::ImportDemorganDropped,
                format!(
                    "{p}: the De Morgan body styles of {} dropped",
                    demorgan.join(", ")
                ),
            )
            .with("path", &p)
            .with("symbols", demorgan),
        );
    }
    out
}

/// `import.kicad`: [`plan`], then the write.
pub fn import(session: &mut Session, opts: &Options, expected: Option<&str>) -> Result<Value> {
    let vars = crate::kicad::vars::Vars::of_machine(None, &opts.models);
    import_with(session, opts, &vars, expected)
}

/// [`import`], KiCad's path variables as `vars` says (ryueda 22.C).
pub fn import_with(
    session: &mut Session,
    opts: &Options,
    vars: &crate::kicad::vars::Vars,
    expected: Option<&str>,
) -> Result<Value> {
    let alias = opts.into.clone().unwrap_or_else(|| SELF.to_owned());
    let lib = session.project().library(&alias)?;
    check_revision(&format!("library {alias}"), &lib.revision, expected)?;
    let plan = plan_with(session, opts, vars)?;
    crate::libimport::finish(session, plan, opts.dry_run, &crate::libimport::Gate::Write)
}

/// What an import of `opts` would write, read and checked, writing
/// nothing (`libcomp create --from` plans one footprint so, #1593).
pub fn plan(session: &mut Session, opts: &Options) -> Result<crate::libimport::Plan> {
    let vars = crate::kicad::vars::Vars::of_machine(None, &opts.models);
    plan_with(session, opts, &vars)
}

/// [`plan`], KiCad's path variables as `vars` says (ryueda 22.C).
pub fn plan_with(
    session: &mut Session,
    opts: &Options,
    vars: &crate::kicad::vars::Vars,
) -> Result<crate::libimport::Plan> {
    let p = session.project();
    let alias = opts.into.clone().unwrap_or_else(|| SELF.to_owned());
    let lib = p.library(&alias)?;
    let src = classify(&opts.paths)?;
    let mut notices: Vec<Fault> = Vec::new();
    let mut refused: Vec<Value> = Vec::new();

    // Symbol libraries, each read whole before anything else.
    let symbol_libs: Vec<(PathBuf, ksym::Library)> = src
        .symbols
        .par_iter()
        .map(|path| {
            ksym::read_path(path)
                .map(|l| (path.clone(), l))
                .map_err(|e| e.with("path", path))
        })
        .collect::<Result<_>>()?;

    // Footprints: those given, and those the symbols name and the
    // folders hold.
    let mut fp_sources: BTreeSet<FpSource> = src.footprints.iter().cloned().collect();
    let mut unresolved_fp: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    let mut named: BTreeMap<(String, String), Option<FpSource>> = BTreeMap::new();
    for (path, l) in &symbol_libs {
        for (_, it) in &l.items {
            let Ok(it) = it else { continue };
            let Some((_, fp)) = it.properties.iter().find(|(k, _)| k == "Footprint") else {
                continue;
            };
            if fp.is_empty() {
                continue;
            }
            let (flib, fname) = match footprint_name(fp, &src.footprints) {
                Ok(x) => x,
                Err(candidates) => {
                    let shown = if candidates.is_empty() {
                        fp.clone()
                    } else {
                        format!("{fp} (one of {})", candidates.join(", "))
                    };
                    unresolved_fp.entry(path.clone()).or_default().insert(shown);
                    continue;
                }
            };
            let (flib, fname) = (flib.as_str(), fname.as_str());
            let key = (flib.to_owned(), fname.to_owned());
            if named.contains_key(&key) {
                continue;
            }
            let found = fp_sources
                .iter()
                .find(|s| s.lib == flib && s.name == fname)
                .cloned()
                .or_else(|| find_footprint(flib, fname, &src, &opts.footprints));
            if let Some(f) = &found {
                fp_sources.insert(f.clone());
            }
            named.insert(key, found);
        }
    }

    // IDs, in the order of KiCad's names.
    let mut taken = BTreeSet::new();
    let fp_ids: BTreeMap<(String, String), Id> = fp_sources
        .iter()
        .map(|s| {
            (
                (s.lib.clone(), s.name.clone()),
                id_for(&s.lib, &s.name, &mut taken),
            )
        })
        .collect();
    let fp_list: Vec<FpSource> = fp_sources.into_iter().collect();
    let read_fps: Vec<(FpSource, Notes, Result<kfp::Read>)> = fp_list
        .into_par_iter()
        .map(|s| {
            let mut notes = Notes::default();
            let mut r = read_text(&s.file).and_then(|t| kfp::read(&t, &mut notes));
            // ryueda 16.G: KiCad's test point library's footprints.
            if s.lib == kfp::TESTPOINT_LIBRARY
                && let Ok(r) = r.as_mut()
            {
                kfp::mark_testpoint(&mut r.footprint);
            }
            (s, notes, r)
        })
        .collect();

    // Models, found and read; stored once by their bytes.
    let existing_models: BTreeMap<String, String> = lib
        .models
        .iter()
        .map(|(file, m)| (m.blake3.clone(), file.clone()))
        .collect();
    let mut model_files: BTreeMap<String, (String, Arc<[u8]>)> = BTreeMap::new();
    let mut model_names: BTreeSet<String> = lib.models.keys().cloned().collect();
    let mut models_added: Vec<String> = Vec::new();
    let mut models_reused = 0usize;
    let mut models_found: Vec<Value> = Vec::new();
    let mut planned: Vec<Planned> = Vec::new();
    let mut footprint_ok: BTreeSet<Id> = BTreeSet::new();
    for (s, notes, r) in read_fps {
        let id = fp_ids[&(s.lib.clone(), s.name.clone())].clone();
        let mut skipped = Vec::new();
        let mut unresolved = Vec::new();
        let mut vars_missing: BTreeSet<String> = BTreeSet::new();
        let mut tried_places: Vec<Value> = Vec::new();
        let read = match r {
            Ok(r) => r,
            Err(e) => {
                refused.push(refusal(&s.file, &s.name, ObjKind::Footprint, &e));
                notices.extend(notes.faults(&shown(&s.file)));
                continue;
            }
        };
        let mut f: Footprint = read.footprint;
        notices.extend(notes.faults(&shown(&s.file)));
        // Checked before its models are stored, so a footprint refused
        // leaves no model file behind.
        let errors: Vec<Fault> = f.check().into_iter().filter(Fault::is_error).collect();
        if let Some(first) = errors.first() {
            let e = first.error.clone().with("faults", fault::list(&errors));
            refused.push(refusal(&s.file, &s.name, ObjKind::Footprint, &e));
            continue;
        }
        for m in &read.models {
            let file = match find_model(m, s.file.parent(), &src, vars) {
                Found::At(file, from, variable) => {
                    models_found.push(serde_json::json!({
                        "model": m.path,
                        "from": from,
                        "variable": variable,
                        "path": shown(&file),
                    }));
                    file
                }
                Found::NotStep => {
                    skipped.push(m.path.clone());
                    continue;
                }
                Found::Nowhere { variable, tried } => {
                    unresolved.push(m.path.clone());
                    vars_missing.extend(variable);
                    for t in tried {
                        let place = serde_json::json!({"from": t.from, "dir": shown(&t.dir)});
                        if !tried_places.contains(&place) {
                            tried_places.push(place);
                        }
                    }
                    continue;
                }
            };
            let bytes: Arc<[u8]> = std::fs::read(&file)
                .map_err(|e| Error::io(&file, &e))?
                .into();
            let stem = file.file_stem().and_then(|x| x.to_str()).unwrap_or("model");
            let (stored, blake3, how) = store_model(
                &existing_models,
                &mut model_names,
                &mut model_files,
                bytes,
                stem,
            );
            match how {
                Stored::Held => models_reused += 1,
                Stored::Added => models_added.push(stored.clone()),
                Stored::Again => {}
            }
            f.models.push(Placed {
                model: Model::Step(StepModel {
                    path: format!("library/models/{stored}"),
                    blake3,
                }),
                offset_nm: m.offset_nm,
                rotation_mdeg: m.rotation_mdeg,
                scale_ppm: m.scale_ppm,
            });
        }
        let p_str = shown(&s.file);
        if !skipped.is_empty() {
            notices.push(
                Fault::warning(
                    Code::ImportModelSkipped,
                    format!(
                        "{p_str}: models {} aren't STEP and have no STEP file beside them",
                        skipped.join(", ")
                    ),
                )
                .with("path", &p_str)
                .with("models", &skipped),
            );
        }
        if !unresolved.is_empty() {
            notices.push(
                Fault::warning(
                    Code::ImportUnresolved,
                    format!(
                        "{p_str}: models {} aren't anywhere {} points ({} places tried); give their .3dshapes folder as a path of its own, or the folder that holds it with --models, or set the variable",
                        unresolved.join(", "),
                        if vars_missing.is_empty() {
                            "their paths".to_owned()
                        } else {
                            vars_missing.iter().cloned().collect::<Vec<_>>().join(", ")
                        },
                        tried_places.len()
                    ),
                )
                .with("path", &p_str)
                .with("kind", "model")
                .with("models", &unresolved)
                .with("variables", &vars_missing)
                .with("tried", &tried_places),
            );
        }
        footprint_ok.insert(id.clone());
        planned.push(Planned {
            kind: ObjKind::Footprint,
            text: doc::to_string(&f, footprint::KIND, footprint::format_of(&f)),
            id,
        });
    }

    // Symbols and their library components.
    let mut sym_items: Vec<(String, String, &PathBuf, &Result<Item>)> = Vec::new();
    for (path, l) in &symbol_libs {
        let klib = ksym::library_name(path).to_owned();
        for (n, it) in &l.items {
            sym_items.push((klib.clone(), n.clone(), path, it));
        }
    }
    sym_items.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut sym_taken = BTreeSet::new();
    let mut comp_taken = BTreeSet::new();
    let sym_ids: BTreeMap<(String, String), Id> = sym_items
        .iter()
        .filter(|(_, _, _, it)| it.as_ref().is_ok_and(|i| !i.power && i.extends.is_none()))
        .map(|(l, n, _, _)| ((l.clone(), n.clone()), id_for(l, n, &mut sym_taken)))
        .collect();
    let mut symbol_ok: BTreeSet<Id> = BTreeSet::new();
    let mut power: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let mut demorgan: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    // Symbols first, so a derived symbol knows whether its parent's
    // drawing was taken.
    for (klib, n, path, it) in &sym_items {
        let Ok(it) = it else { continue };
        if it.demorgan {
            demorgan
                .entry(path.to_path_buf())
                .or_default()
                .push(n.to_string());
        }
        let Some(s) = &it.symbol else { continue };
        let mut s = s.clone();
        let prop = |name: &str| {
            it.properties
                .iter()
                .find(|(k, _)| k == name)
                .map_or("", |(_, v)| v.as_str())
        };
        let prefix = match prefix_letters(prop("Reference")) {
            l if l.is_empty() => "U".to_owned(),
            l => l,
        };
        let words = format!(
            "{} {} {}",
            prop("ki_keywords"),
            prop("Description"),
            prop("ki_description")
        );
        s.class = crate::standards::Class::classify(&prefix, &words);
        if it.power {
            continue;
        }
        let id = sym_ids[&(klib.clone(), n.clone())].clone();
        let errors: Vec<Fault> = s.check().into_iter().filter(Fault::is_error).collect();
        if let Some(first) = errors.first() {
            let e = first.error.clone().with("faults", fault::list(&errors));
            refused.push(refusal(path, n, ObjKind::Symbol, &e));
            continue;
        }
        symbol_ok.insert(id.clone());
        planned.push(Planned {
            kind: ObjKind::Symbol,
            text: doc::to_string::<Symbol>(&s, symbol::KIND, symbol::format_of(&s)),
            id,
        });
    }
    let mut spice = SpiceStore::new(lib);
    let spice_vars = crate::kicad::vars::Vars {
        given: opts.spice.clone(),
        ..crate::kicad::vars::Vars::of_machine(None, &opts.spice)
    };
    for (klib, n, path, it) in &sym_items {
        let it = match it {
            Ok(it) => it,
            Err(e) => {
                refused.push(refusal(path, n, ObjKind::Symbol, e));
                continue;
            }
        };
        if it.power {
            power
                .entry(path.to_path_buf())
                .or_default()
                .push(n.to_string());
            continue;
        }
        // The drawing: its own, or for a derived symbol its parent's,
        // with the parent's properties under its own.
        let (drawn, props, drawing, parent_excluded) = match &it.extends {
            None => (n.clone(), it.properties.clone(), it.symbol.clone(), false),
            Some(parent) => {
                let found = symbol_libs
                    .iter()
                    .find(|(p, _)| p == *path)
                    .and_then(|(_, l)| l.items.iter().find(|(x, _)| x == parent))
                    .and_then(|(_, r)| r.as_ref().ok());
                if found.is_some_and(|pi| pi.power) {
                    power
                        .entry(path.to_path_buf())
                        .or_default()
                        .push(n.to_string());
                    continue;
                }
                let Some(pi) = found.filter(|pi| pi.symbol.is_some()) else {
                    let e = Error::new(
                        Code::NotFound,
                        format!("{n} extends {parent}, which the file doesn't draw"),
                    )
                    .with("extends", parent);
                    refused.push(refusal(path, n, ObjKind::Libcomp, &e));
                    continue;
                };
                let mut props = pi.properties.clone();
                for (k, v) in &it.properties {
                    match props.iter_mut().find(|(pk, _)| pk == k) {
                        Some(slot) => slot.1 = v.clone(),
                        None => props.push((k.clone(), v.clone())),
                    }
                }
                (
                    parent.clone(),
                    props,
                    pi.symbol.clone(),
                    pi.exclude_from_sim,
                )
            }
        };
        let sid = sym_ids[&(klib.clone(), drawn.clone())].clone();
        if !symbol_ok.contains(&sid) {
            let e = Error::new(
                Code::NotFound,
                format!("{n}'s drawing, {drawn}, wasn't imported"),
            );
            refused.push(refusal(path, n, ObjKind::Libcomp, &e));
            continue;
        }
        let mut uses = Vec::new();
        if let Some((_, fp)) = props.iter().find(|(k, _)| k == "Footprint")
            && let Ok((flib, fname)) = footprint_name(fp, &src.footprints)
        {
            let (flib, fname) = (flib.as_str(), fname.as_str());
            let key = (flib.to_owned(), fname.to_owned());
            let id = fp_ids
                .get(&key)
                .filter(|id| footprint_ok.contains(*id))
                .cloned()
                .or_else(|| {
                    let id = name::free(&format!("{flib} {fname}"), |_| false);
                    lib.footprints.contains_key(&id).then_some(id)
                });
            match id {
                Some(id) => uses.push(Use {
                    footprint: LibRef::local(id),
                    pins: BTreeMap::new(),
                }),
                None => {
                    unresolved_fp
                        .entry(path.to_path_buf())
                        .or_default()
                        .insert(fp.clone());
                }
            }
        }
        let mut c = component(&props, LibRef::local(sid), uses);
        if jumper_symbol_library(klib) {
            c.category = Some(ryueda_parts::category::Category::Jumper);
            // The symbol's name states the jumper over its footprint's.
            if let Some(j) = kicad_jumper(n) {
                c.jumper = Some(j);
            }
        }
        let symbol_pins: Vec<String> = drawing
            .as_ref()
            .map(|s| s.pins.keys().cloned().collect())
            .unwrap_or_default();
        let excluded = it.exclude_from_sim || parent_excluded;
        match crate::kicad::sim::plan(&props, excluded, &symbol_pins) {
            crate::kicad::sim::Plan::Nothing => {}
            crate::kicad::sim::Plan::Bind(s) => c.sim = Some(s),
            crate::kicad::sim::Plan::Drop { field, reason, why } => {
                notices.push(sim_dropped(path, n, &field, reason, &why))
            }
            crate::kicad::sim::Plan::File(f) => {
                c.sim = bind_from_file(&f, path, n, &spice_vars, &mut spice, &mut notices)?;
            }
        }
        let cid = id_for(klib, n, &mut comp_taken);
        planned.push(Planned {
            kind: ObjKind::Libcomp,
            text: doc::to_string(&c, libcomp::KIND, libcomp::format_of(&c)),
            id: cid,
        });
    }
    for (path, l) in &symbol_libs {
        notices.extend(notes_for(
            path,
            &l.notes,
            power.get(path).map_or(&[][..], Vec::as_slice),
            demorgan.get(path).map_or(&[][..], Vec::as_slice),
        ));
    }
    for (path, fps) in &unresolved_fp {
        let p = shown(path);
        let list: Vec<&String> = fps.iter().collect();
        notices.push(
            Fault::warning(
                Code::ImportUnresolved,
                format!(
                    "{p}: footprints {} aren't where the import looked (--footprints)",
                    list.iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .with("path", &p)
            .with("kind", "footprint")
            .with("footprints", &list),
        );
    }

    let plan = crate::libimport::Plan {
        alias,
        planned,
        model_files,
        models_added,
        models_reused,
        models_found,
        spice: Some(crate::libimport::SpiceWrites {
            written: spice.written,
            added: spice.added,
            reused: spice.reused.len(),
        }),
        notices,
        refused,
    };
    Ok(plan)
}

/// A KiCad `Reference`'s letters, after any `#`: a component's prefix.
pub(crate) fn prefix_letters(reference: &str) -> String {
    reference
        .trim_start_matches('#')
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect()
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;

    #[test]
    fn known_property_names_take_the_vocabularys_spelling() {
        let props: Vec<(String, String)> = [
            ("Reference", "C"),
            ("Voltage Rating", "16 V"),
            ("Voltage - Rated", "25 V"),
            ("Package", "0402"),
            ("Colour", "beige"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
        let c = component(
            &props,
            LibRef::local(crate::id::Id::parse("c", "symbol").unwrap()),
            Vec::new(),
        );
        // The first spelling a symbol gives wins.
        assert_eq!(
            c.parameters.get("voltage_rating").map(String::as_str),
            Some("16 V")
        );
        assert_eq!(
            c.parameters.get("package").map(String::as_str),
            Some("0402")
        );
        assert_eq!(
            c.parameters.get("Colour").map(String::as_str),
            Some("beige")
        );
        assert!(!c.parameters.contains_key("Voltage Rating"));
        assert_eq!(crate::libcomp::format_of(&c), 1);
    }

    /// #2151: a source's everyday and blank values raise no
    /// `parameter_invalid`; a dielectric given as such wins over one given
    /// as a temperature coefficient, whichever is written first.
    #[test]
    fn everyday_values_are_read_and_blank_ones_dropped() {
        let of = |props: &[(&str, &str)]| {
            let props: Vec<(String, String)> = props
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect();
            let c = component(
                &props,
                LibRef::local(crate::id::Id::parse("c", "symbol").unwrap()),
                Vec::new(),
            );
            assert_eq!(c.check_data(), [], "{:?}", c.parameters);
            c.parameters.into_iter().collect::<Vec<(String, String)>>()
        };
        let own = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        assert_eq!(
            of(&[
                ("Mounting Type", "Surface Mount, MLCC"),
                ("Power (Watts)", "0.1W, 1/10W"),
                ("Temperature Coefficient", "X7R"),
                ("Tolerance", "~"),
                ("Operating Temperature", "-"),
            ]),
            own(&[
                ("dielectric", "X7R"),
                ("mounting", "smd"),
                ("power_rating", "0.1W"),
            ])
        );
        assert_eq!(
            of(&[
                ("Temperature Coefficient", "C0G, NP0"),
                ("Dielectric", "X5R"),
                ("Tolerance", ""),
                ("Tolerance", "10%"),
            ]),
            own(&[("dielectric", "X5R"), ("tolerance", "10%")])
        );
    }

    #[test]
    fn kicads_jumper_symbols_and_footprints_give_the_jumper_category() {
        use ryueda_parts::category::Category;
        let props = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        let sym = || LibRef::local(crate::id::Id::parse("x", "symbol").unwrap());
        assert!(jumper_symbol_library("Jumper"));
        assert!(!jumper_symbol_library("Device"));
        let c = component(
            &props(&[
                ("Reference", "X"),
                (
                    "Footprint",
                    "Jumper:SolderJumper-2_P1.3mm_Open_RoundedPad1.0x1.5mm",
                ),
            ]),
            sym(),
            vec![],
        );
        assert_eq!(c.category, Some(Category::Jumper));
        assert_eq!(
            c.jumper.as_ref().map(|j| j.default),
            Some(crate::libcomp::JumperState::Open)
        );
        // A header jumper's footprint, or another library's, says nothing.
        for fp in [
            "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical",
            "Jumper:Jumper_2_P2.54mm",
            "Resistor_SMD:R_0402_1005Metric",
        ] {
            let c = component(
                &props(&[("Reference", "R"), ("Footprint", fp)]),
                sym(),
                vec![],
            );
            assert_eq!(c.category, None, "{fp}");
        }
    }

    #[test]
    fn kicads_solder_jumper_names_give_the_state() {
        use crate::libcomp::{Jumper, JumperKind, JumperState};
        let j = |kind, default, groups: &[&[&str]]| {
            Some(Jumper {
                kind,
                default,
                groups: groups
                    .iter()
                    .map(|g| g.iter().map(|x| (*x).to_owned()).collect())
                    .collect(),
            })
        };
        use JumperKind::{Header, Solder};
        use JumperState::{Bridged, Open};
        for (name, want) in [
            ("SolderJumper_2_Bridged", j(Solder, Bridged, &[])),
            ("SolderJumper_2_Open", j(Solder, Open, &[])),
            ("SolderJumper_3_Open", j(Solder, Open, &[])),
            (
                "SolderJumper_3_Bridged12",
                j(Solder, Bridged, &[&["1", "2"]]),
            ),
            (
                "SolderJumper_3_Bridged123",
                j(Solder, Bridged, &[&["1", "2", "3"]]),
            ),
            (
                "SolderJumper-2_P1.3mm_Bridged_RoundedPad1.0x1.5mm",
                j(Solder, Bridged, &[]),
            ),
            (
                "SolderJumper-3_P1.3mm_Bridged12_RoundedPad1.0x1.5mm",
                j(Solder, Bridged, &[&["1", "2"]]),
            ),
            ("Jumper_2_Open", j(Header, Open, &[])),
            ("Jumper_NC_Small", j(Header, Bridged, &[])),
            ("Jumper_NO_Small", j(Header, Open, &[])),
            ("Jumper_2_P2.54mm", None),
            ("R_0402", None),
        ] {
            assert_eq!(kicad_jumper(name), want, "{name}");
        }
        let props: Vec<(String, String)> = vec![
            ("Reference".into(), "JP".into()),
            (
                "Footprint".into(),
                "Jumper:SolderJumper-2_P1.3mm_Bridged_RoundedPad1.0x1.5mm".into(),
            ),
        ];
        let c = component(
            &props,
            LibRef::local(crate::id::Id::parse("x", "symbol").unwrap()),
            vec![],
        );
        assert_eq!(c.jumper, j(Solder, Bridged, &[]));
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    #[test]
    fn one_footprint_is_planned_with_its_model_and_nothing_written() {
        let (_d, mut s) = crate::libcmd::part_data_tests::session_with_capacitor();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib");
        let opts = Options {
            paths: vec![root.join("footprints/Package_TO_SOT_SMD.pretty/SOT-23-5.kicad_mod")],
            models: vec![root.join("3dmodels")],
            ..Default::default()
        };
        let before = s.snapshot();
        let pl = plan(&mut s, &opts).unwrap();
        assert_eq!(pl.planned.len(), 1);
        assert_eq!(pl.planned[0].id.as_str(), "package_to_sot_smd_sot-23-5");
        assert_eq!(pl.models_added, ["sot-23-5.step"]);
        assert!(pl.refused.is_empty());
        assert_eq!(s.snapshot(), before);
    }
}
