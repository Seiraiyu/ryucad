//! Where a binding's name is defined: its file in `library/spice/`, then
//! the files it includes, breadth first in the order written. A `.lib
//! <file> <section>` brings only that section's definitions and includes.
//! Names compare ASCII case-insensitively. A name defined twice among the
//! files reached is refused (`sim_model_ambiguous`), never one picked.

use crate::error::Code;
use crate::fault::Fault;
use crate::library::{Library, spice_name};
use ryu_spice::deck::{ModelCard, Subckt};
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug)]
pub enum Def<'a> {
    Subckt(&'a Subckt),
    Model(&'a ModelCard),
}

#[derive(Clone, Copy, Debug)]
pub struct Found<'a> {
    /// The file defining it.
    pub file: &'a str,
    pub def: Def<'a>,
}

/// A path an include may name: a plain file name.
fn plain(path: &str) -> bool {
    !path.contains(['/', '\\', ':']) && path != ".." && path != "."
}

struct Walked<'a> {
    files: Vec<String>,
    defs: Vec<Found<'a>>,
    encrypted: Option<(String, usize)>,
    fault: Option<Fault>,
}

/// A file to read, the section asked of it, and the include that named it.
type Todo = (String, Option<String>, Option<(String, usize)>);

fn walk<'a>(lib: &'a Library, file: &str, name: Option<&str>) -> Walked<'a> {
    let mut w = Walked {
        files: Vec::new(),
        defs: Vec::new(),
        encrypted: None,
        fault: None,
    };
    if !plain(file) || !spice_name(file) {
        w.fault = Some(
            Fault::error(
                Code::SimModelPath,
                format!("{file} isn't a file name in library/spice/"),
            )
            .with("file", file),
        );
        return w;
    }
    let mut seen: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    let mut todo: VecDeque<Todo> = VecDeque::from([(file.to_owned(), None, None)]);
    while let Some((f, section, by)) = todo.pop_front() {
        if !seen.insert((f.clone(), section.clone())) {
            continue;
        }
        let Some((key, sf)) = lib.spice.get_key_value(&f) else {
            let mut e = Fault::error(
                Code::SimModelNotFound,
                format!("{f} isn't in library/spice/"),
            )
            .with("file", &f);
            if let Some((by, _)) = &by {
                e = e.with("included_by", by);
            }
            w.fault.get_or_insert(e);
            continue;
        };
        if !w.files.contains(key) {
            w.files.push(key.clone());
        }
        if let Some(line) = sf.deck.encrypted {
            w.encrypted.get_or_insert((key.clone(), line));
        }
        let visible = |s: &Option<String>| match (&section, s) {
            (None, None) => true,
            (Some(want), Some(s)) => want.eq_ignore_ascii_case(s),
            _ => false,
        };
        if let Some(name) = name {
            for s in &sf.deck.subckts {
                if visible(&s.section) && s.name.eq_ignore_ascii_case(name) {
                    w.defs.push(Found {
                        file: key.as_str(),
                        def: Def::Subckt(s),
                    });
                }
            }
            for m in &sf.deck.models {
                if visible(&m.section) && m.name.eq_ignore_ascii_case(name) {
                    w.defs.push(Found {
                        file: key.as_str(),
                        def: Def::Model(m),
                    });
                }
            }
        }
        for inc in &sf.deck.includes {
            if !visible(&inc.within) {
                continue;
            }
            if !plain(&inc.path) {
                w.fault.get_or_insert(
                    Fault::error(
                        Code::SimModelPath,
                        format!(
                            "{key} includes {}, which isn't a file name in library/spice/",
                            inc.path
                        ),
                    )
                    .with("file", &inc.path)
                    .with("included_by", key)
                    .with("line", inc.line),
                );
                continue;
            }
            todo.push_back((
                inc.path.clone(),
                inc.section.clone(),
                Some((key.clone(), inc.line)),
            ));
        }
    }
    w
}

/// The definition of `name` reached from `file`.
pub fn find<'a>(lib: &'a Library, file: &str, name: &str) -> Result<Found<'a>, Fault> {
    let w = walk(lib, file, Some(name));
    match w.defs.as_slice() {
        [one] => return Ok(*one),
        [] => {}
        many => {
            let defined: Vec<String> = many
                .iter()
                .map(|f| {
                    let line = match f.def {
                        Def::Subckt(s) => s.line,
                        Def::Model(m) => m.line,
                    };
                    format!("{}:{line}", f.file)
                })
                .collect();
            return Err(Fault::error(
                Code::SimModelAmbiguous,
                format!(
                    "{name} is defined {} times among the files {file} reaches",
                    many.len()
                ),
            )
            .with("name", name)
            .with("defined", defined));
        }
    }
    if let Some(f) = w.fault {
        return Err(f.with("name", name));
    }
    if let Some((f, line)) = w.encrypted {
        return Err(Fault::error(
            Code::SimModelEncrypted,
            format!("{f} is encrypted from line {line}; ryueda never decrypts a model"),
        )
        .with("file", f)
        .with("line", line));
    }
    Err(Fault::error(
        Code::SimModelNotFound,
        format!("no file {file} reaches defines {name}"),
    )
    .with("file", file)
    .with("name", name)
    .with("searched", &w.files))
}

/// Every file `file` reaches, itself included, sorted: what
/// `libcomp sim show` lists.
pub fn reached(lib: &Library, file: &str) -> Vec<String> {
    let mut files = walk(lib, file, None).files;
    files.sort();
    files
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::library::{
        self,
        tests::{STEP, files},
    };
    use std::collections::BTreeMap;

    pub fn lib_with(extra: &[(&str, &str)]) -> Library {
        let mut fs: BTreeMap<String, Vec<u8>> = files(STEP);
        for (p, b) in extra {
            fs.insert(format!("library/spice/{p}"), b.as_bytes().to_vec());
        }
        library::load(&fs, "self", "").unwrap()
    }

    fn code(r: Result<Found<'_>, Fault>) -> Code {
        r.err().map(|f| f.error.code).unwrap_or(Code::Internal)
    }

    #[test]
    fn names_resolve_through_includes_and_sections() {
        let lib = lib_with(&[
            (
                "top.lib",
                ".include parts.lib\n.lib corners.lib TT\n.subckt OP a b c\n.ends\n",
            ),
            ("parts.lib", ".model D1 D\n"),
            (
                "corners.lib",
                ".lib TT\n.model QT npn\n.endl\n.lib FF\n.model QF npn\n.endl\n",
            ),
        ]);
        let f = find(&lib, "top.lib", "op").unwrap();
        assert!(matches!(f.def, Def::Subckt(s) if s.ports == ["a", "b", "c"]));
        assert_eq!(find(&lib, "top.lib", "D1").unwrap().file, "parts.lib");
        assert_eq!(find(&lib, "top.lib", "QT").unwrap().file, "corners.lib");
        assert_eq!(code(find(&lib, "top.lib", "QF")), Code::SimModelNotFound);
        assert_eq!(code(find(&lib, "nope.lib", "OP")), Code::SimModelNotFound);
        assert_eq!(
            reached(&lib, "top.lib"),
            ["corners.lib", "parts.lib", "top.lib"]
        );
    }

    #[test]
    fn a_files_bytes_are_kept_for_a_run() {
        let lib = lib_with(&[("m.lib", ".model DX D\n")]);
        assert_eq!(&*lib.spice["m.lib"].bytes, b".model DX D\n");
    }

    #[test]
    fn paths_twice_cycles_and_secrets() {
        let lib = lib_with(&[
            ("a.lib", ".include b.lib\n.model X D\n"),
            ("b.lib", ".include a.lib\n.model X D\n"),
            ("c.lib", ".include ../evil.lib\n"),
            ("e.lib", "$CDNENCSTART\nabcd\n$CDNENCFINISH\n"),
            ("f.lib", ".include e.lib\n"),
        ]);
        assert_eq!(code(find(&lib, "a.lib", "X")), Code::SimModelAmbiguous);
        assert_eq!(code(find(&lib, "c.lib", "Y")), Code::SimModelPath);
        assert_eq!(code(find(&lib, "f.lib", "Y")), Code::SimModelEncrypted);
        assert_eq!(code(find(&lib, "sub/x.lib", "Y")), Code::SimModelPath);
    }
}
