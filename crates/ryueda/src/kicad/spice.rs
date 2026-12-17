//! SPICE files a KiCad import binds (`Sim.Library`, ryueda 12.A): where
//! a file is, through KiCad's path variables (`kicad::vars`), the store
//! that keeps each once in `library/spice/`, and the binding. Shared by
//! the library import and, since ryueda 22.C, the design import.

use super::vars::Vars;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::libcomp;
use crate::library::{self, Library};
use crate::name;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A source file's path as notices show it.
fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Where a `Sim.Library` file is: a variable (`${…}` or `$(…)`) stands
/// for each place `vars` gives it (the `--spice` folders first), then the
/// symbol file's folder; a relative path is the symbol file's folder's,
/// then each given folder's; an absolute path is itself.
pub(crate) fn find_spice(written: &str, sym_dir: &Path, vars: &Vars) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = match crate::kicad::vars::split(written) {
        Some((name, rest)) => vars
            .places(name)
            .into_iter()
            .map(|p| p.dir)
            .chain(std::iter::once(sym_dir.to_path_buf()))
            .map(|d| d.join(rest))
            .collect(),
        None if Path::new(written).is_absolute() => vec![PathBuf::from(written)],
        None => std::iter::once(sym_dir.join(written))
            .chain(vars.given.iter().map(|d| d.join(written)))
            .collect(),
    };
    candidates.into_iter().find(|p| p.is_file())
}

/// SPICE files an import writes into `library/spice/`, each stored once by
/// its bytes.
#[derive(Clone)]
pub(crate) struct SpiceStore {
    /// The library's files, BLAKE3 to name.
    pub(crate) existing: BTreeMap<String, String>,
    /// Names taken, in the library or by this import.
    pub(crate) names: BTreeSet<String>,
    /// This import's files, BLAKE3 to (name, bytes).
    pub(crate) written: BTreeMap<String, (String, Arc<[u8]>)>,
    pub(crate) added: Vec<String>,
    /// Library files these bytes already were, by name.
    pub(crate) reused: BTreeSet<String>,
}

impl SpiceStore {
    /// A store over no library's files (a design import's model, ryueda
    /// 22.C; the writer judges names against the project's library).
    pub(crate) fn empty() -> SpiceStore {
        SpiceStore {
            existing: BTreeMap::new(),
            names: BTreeSet::new(),
            written: BTreeMap::new(),
            added: Vec::new(),
            reused: BTreeSet::new(),
        }
    }

    pub(crate) fn new(lib: &Library) -> SpiceStore {
        SpiceStore {
            existing: lib
                .spice
                .iter()
                .map(|(n, f)| (f.blake3.clone(), n.clone()))
                .collect(),
            names: lib.spice.keys().cloned().collect(),
            written: BTreeMap::new(),
            added: Vec::new(),
            reused: BTreeSet::new(),
        }
    }

    /// The name `bytes` are stored under: the library's file with these
    /// bytes, else `want` when free (or the next `-n` with `fixed` false).
    /// `None` when `fixed` (an included file must keep its name) and the
    /// name holds other bytes.
    pub(crate) fn store(&mut self, want: &str, bytes: Arc<[u8]>, fixed: bool) -> Option<String> {
        let blake3 = blake3::hash(&bytes).to_hex().to_string();
        if let Some(n) = self.existing.get(&blake3)
            && (!fixed || n == want)
        {
            self.reused.insert(n.clone());
            return Some(n.clone());
        }
        if let Some((n, _)) = self.written.get(&blake3)
            && (!fixed || n == want)
        {
            return Some(n.clone());
        }
        let (stem, ext) = want.rsplit_once('.').unwrap_or((want, "lib"));
        let name = if fixed {
            if self.names.contains(want) {
                return None;
            }
            want.to_owned()
        } else {
            std::iter::once(want.to_owned())
                .chain((2u64..).map(|n| format!("{stem}-{n}.{ext}")))
                .find(|n| !self.names.contains(n))
                .expect("some name is free")
        };
        self.names.insert(name.clone());
        self.added.push(name.clone());
        self.written.insert(blake3, (name.clone(), bytes));
        Some(name)
    }
}

/// The name a source SPICE file is stored under: its own when it is one
/// `library/spice/` takes, else its readable form with its extension
/// lower-cased; `None` when its extension isn't a SPICE one.
pub(crate) fn spice_file_name(source: &Path) -> Option<String> {
    let name = source.file_name()?.to_str()?;
    if library::spice_name(name) {
        return Some(name.to_owned());
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    library::SPICE_EXTENSIONS
        .contains(&ext.as_str())
        .then(|| format!("{}.{ext}", name::readable(stem)))
}

/// A simulation model the import couldn't map, as a notice.
/// `reason` is a word agents branch on (`kicad::sim::REASONS`), `why`
/// the same in a sentence.
pub(crate) fn sim_dropped(path: &Path, item: &str, field: &str, reason: &str, why: &str) -> Fault {
    let p = shown(path);
    Fault::warning(
        Code::ImportSimModelDropped,
        format!("{p}: {item}'s simulation model isn't imported: {why}"),
    )
    .with("path", &p)
    .with("item", item)
    .with("field", field)
    .with("reason", reason)
    .with("source", &p)
}

/// Stores a `Sim.Library` file and the files it includes (breadth first,
/// each beside the one including it, under its own name), and binds the
/// model: the binding, or a notice saying why there is none.
pub(crate) fn bind_from_file(
    f: &crate::kicad::sim::FileModel,
    path: &Path,
    item: &str,
    vars: &Vars,
    store: &mut SpiceStore,
    notices: &mut Vec<Fault>,
) -> Result<Option<libcomp::Sim>> {
    let sym_dir = path.parent().unwrap_or(Path::new("."));
    let Some(source) = find_spice(&f.library, sym_dir, vars) else {
        let p = shown(path);
        notices.push(
            Fault::warning(
                Code::ImportUnresolved,
                format!(
                    "{p}: {item}'s Sim.Library {} isn't where the import looked (--spice)",
                    f.library
                ),
            )
            .with("path", &p)
            .with("kind", "spice")
            .with("files", [&f.library]),
        );
        return Ok(None);
    };
    let Some(want) = spice_file_name(&source) else {
        notices.push(sim_dropped(
            path,
            item,
            "Sim.Library",
            "extension",
            "not a SPICE file extension",
        ));
        return Ok(None);
    };
    let bytes: Arc<[u8]> = std::fs::read(&source)
        .map_err(|e| Error::io(&source, &e))?
        .into();
    let deck = ryu_spice::deck::read(&bytes);
    // Everything the file includes, found beside it, kept under its name.
    let mut includes: Vec<(String, PathBuf)> = Vec::new();
    let mut seen: BTreeSet<PathBuf> = BTreeSet::from([source.clone()]);
    let mut todo: std::collections::VecDeque<(PathBuf, ryu_spice::deck::Deck)> =
        std::collections::VecDeque::from([(source.clone(), deck.clone())]);
    while let Some((file, d)) = todo.pop_front() {
        let dir = file.parent().unwrap_or(Path::new("."));
        for inc in &d.includes {
            if inc.path.contains(['/', '\\', ':']) || !library::spice_name(&inc.path) {
                continue;
            }
            let at = dir.join(&inc.path);
            if !seen.insert(at.clone()) {
                continue;
            }
            if !at.is_file() {
                let p = shown(path);
                notices.push(
                    Fault::warning(
                        Code::ImportUnresolved,
                        format!(
                            "{p}: {} includes {}, which isn't beside it",
                            shown(&file),
                            inc.path
                        ),
                    )
                    .with("path", &p)
                    .with("kind", "spice")
                    .with("files", [&inc.path]),
                );
                continue;
            }
            let b = std::fs::read(&at).map_err(|e| Error::io(&at, &e))?;
            todo.push_back((at.clone(), ryu_spice::deck::read(&b)));
            includes.push((inc.path.clone(), at));
        }
    }
    let sim = match f.finish(&deck, &want) {
        Ok(s) => s,
        Err((reason, why)) => {
            notices.push(sim_dropped(path, item, "Sim.Name", reason, &why));
            return Ok(None);
        }
    };
    // Included files keep their names: a name holding other bytes drops
    // the binding, and nothing of it is written.
    let mut trial = store.clone();
    let stored = trial
        .store(&want, bytes, false)
        .expect("an unfixed name is always found");
    for (name, at) in &includes {
        let b: Arc<[u8]> = std::fs::read(at).map_err(|e| Error::io(at, &e))?.into();
        if trial.store(name, b, true).is_none() {
            notices.push(sim_dropped(
                path,
                item,
                "Sim.Library",
                "name_taken",
                &format!("{name} is taken by another file in library/spice/"),
            ));
            return Ok(None);
        }
    }
    *store = trial;
    let mut sim = sim;
    if let Some(m) = &mut sim.model {
        m.file = stored;
    }
    Ok(Some(sim))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spice_paths_resolve_like_kicads() {
        let dir = tempfile::tempdir().unwrap();
        let syms = dir.path().join("syms");
        let other = dir.path().join("spice");
        std::fs::create_dir_all(&syms).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(syms.join("a.lib"), "x").unwrap();
        std::fs::write(other.join("b.sp"), "y").unwrap();
        let dirs = Vars {
            given: vec![other.clone()],
            ..Default::default()
        };
        assert_eq!(find_spice("a.lib", &syms, &dirs), Some(syms.join("a.lib")));
        assert_eq!(
            find_spice("${KICAD9_SYMBOL_DIR}/b.sp", &syms, &dirs),
            Some(other.join("b.sp"))
        );
        assert_eq!(
            find_spice("$(X)/a.lib", &syms, &dirs),
            Some(syms.join("a.lib"))
        );
        assert_eq!(find_spice("nope.lib", &syms, &dirs), None);
    }

    #[test]
    fn a_spice_path_is_found_through_its_variable_then_beside_the_symbols() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("env")).unwrap();
        std::fs::write(d.path().join("env/m.lib"), ".model D1 D").unwrap();
        std::fs::write(d.path().join("local.lib"), ".model D2 D").unwrap();
        let vars = Vars {
            env: [(
                "MYSPICE".to_owned(),
                d.path().join("env").display().to_string(),
            )]
            .into(),
            ..Default::default()
        };
        assert_eq!(
            find_spice("${MYSPICE}/m.lib", d.path(), &vars),
            Some(d.path().join("env/m.lib"))
        );
        assert_eq!(
            find_spice("local.lib", d.path(), &vars),
            Some(d.path().join("local.lib"))
        );
        assert_eq!(find_spice("${NOPE}/x.lib", d.path(), &vars), None);
    }
}
