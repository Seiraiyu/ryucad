//! `imports/<name>.json` (kind `ryueda.import`, format 1, 2 when its
//! options hold a resolved scope (ryueda 22.B), 3 when it holds its
//! boards' findings (ryueda 22.C), 4 when it holds the footprints of the
//! parts they name (ryueda 27.C), 5 when it holds gaps only its rounding
//! put under their rule (#2501)): what an import
//! read (each source file by its path from the project and its BLAKE3)
//! and wrote (each file by its path and the BLAKE3 of what it wrote), so
//! an update (ryueda 11.B) can tell the project's edits from the
//! source's. Small: no source content.

use crate::error::{Code, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::library::Loaded;
use crate::source::{Kind, Source, join};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use super::model::SourceKind;

pub const IMPORTS: &str = "imports";
pub const KIND: &str = "ryueda.import";
/// The newest format read; a record is written at 5 when it holds gaps
/// only its rounding made short (#2501), 4 when it holds the
/// footprints its findings' parts had (ryueda 27.C), 3 when it holds its
/// boards' findings (ryueda 22.C), 2 when only a resolved scope, else 1.
pub const FORMAT: u64 = 5;

/// A DRC finding the source's board carried as the import wrote it
/// (ryueda 22.C, #1552): by ID (code, board and references hashed, so it
/// survives moves that don't change what it names) and measurement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Carried {
    pub id: String,
    pub code: Code,
    pub refs: Vec<String>,
    /// `board::rules::measurement`'s, for codes that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<i64>,
}

/// How the source's schematic drawing was taken.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// The source's places as the formatter's starting layout.
    #[default]
    Keep,
    /// Laid out from nothing.
    Fresh,
}

impl Layout {
    pub fn is_keep(&self) -> bool {
        *self == Layout::Keep
    }
}

/// What the import was asked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub layout: Layout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// An EDIF design's IPC-2581 board (`--pcb`), as `files` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb: Option<String>,
    /// The net scope an Altium design resolved (ryueda 22.B): what the
    /// import found, not what it was asked; `import update` writes it
    /// again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<NetScope>,
}

/// The net identifier scope an Altium design import resolved (ryueda
/// 22.B, #1396): what the project file says, what it resolved to, and
/// why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetScope {
    /// `automatic`, `flat`, `hierarchical` or `global`.
    pub mode: String,
    /// `flat`, `hierarchical` or `global`.
    pub resolved: String,
    pub because: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub source: SourceKind,
    /// Each source file: its path relative to the project (with `..`
    /// where it lies outside it; absolute only where no relative path
    /// exists) and its BLAKE3.
    pub files: BTreeMap<String, String>,
    pub options: Options,
    /// The ryueda version that wrote it.
    pub ryueda: String,
    /// Each file the import owns: its path and the BLAKE3 of the source's
    /// version of it as last read (what was written, or, where an update
    /// kept the project's own, what would have been: ryueda 11.B).
    pub written: BTreeMap<String, String>,
    /// Its boards' DRC findings as the import wrote them, sorted by ID;
    /// `None` for an import with no board (ryueda 22.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<Carried>>,
    /// The footprint of each part those findings name, as the source's
    /// board placed it, by the part's reference (`<board>:R1`); `None`
    /// where they name none, and in a record from before ryueda 27.C. A
    /// finding on a part whose footprint is another now isn't the
    /// source's (#1918).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprints: Option<BTreeMap<String, String>>,
    /// The source's copper texts whose outline here isn't its own, by the
    /// drawing's file, and whether each came in (ryueda 27.C): an update
    /// says so only of one that is new or fares otherwise.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, TextFate>,
    /// Its boards' gaps that only the import's rounding put under their
    /// rule, sorted by ID (#2501): DRC leaves each out while its items and
    /// its rule are as they came in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounded: Vec<super::rounded::Rounded>,
}

/// Whether a copper text drawn otherwise than the source's came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextFate {
    Kept,
    LeftOut,
}

impl Record {
    /// The file an update reads again: the recorded project file, else
    /// its first schematic, else its first board (sorted paths).
    pub fn entry(&self) -> Option<&str> {
        let exts: &[&str] = match self.source {
            SourceKind::Kicad => &["kicad_pro", "kicad_sch", "kicad_pcb"],
            SourceKind::Altium => &["prjpcb", "schdoc", "pcbdoc"],
            SourceKind::Ipc2581 => &["xml", "cvg"],
            SourceKind::Edif => &["edf", "edn", "edif", "edo"],
        };
        exts.iter().find_map(|ext| {
            self.files
                .keys()
                .find(|p| {
                    p.rsplit_once('.')
                        .is_some_and(|(_, x)| x.eq_ignore_ascii_case(ext))
                })
                .map(String::as_str)
        })
    }
}

/// An import's record's path.
pub fn path_of(name: &Id) -> String {
    join(IMPORTS, &format!("{name}.json"))
}

pub fn read(bytes: &[u8], path: &str) -> Result<Record> {
    crate::doc::read::<Record>(bytes, path, KIND, FORMAT)
}

/// A project's import records, by name, each its record or why it can't
/// be read; and what doesn't belong in `imports/`.
#[allow(clippy::type_complexity)]
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, Loaded<Record>>, Vec<Fault>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    for (file, kind) in src.list(IMPORTS)? {
        let path = join(IMPORTS, &file);
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "import").ok());
        let (Kind::File, Some(id)) = (kind, id) else {
            faults.push(
                Fault::warning(
                    Code::UnknownFile,
                    format!("{path} isn't an import record (imports/<name>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        let loaded = match read(&bytes, &path) {
            Ok(r) => Loaded {
                item: Ok(r),
                faults: Vec::new(),
            },
            Err(e) => {
                let e = e.with("path", &path);
                faults.push(Fault {
                    severity: crate::fault::Severity::Error,
                    error: e.clone(),
                });
                Loaded {
                    item: Err(e),
                    faults: Vec::new(),
                }
            }
        };
        out.insert(id, loaded);
    }
    Ok((out, faults))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            findings: None,
            footprints: None,
            texts: Default::default(),
            rounded: Vec::new(),
            source: SourceKind::Kicad,
            files: [("../src/demo.kicad_pro".to_owned(), "ab".repeat(32))].into(),
            options: Options {
                layout: Layout::Keep,
                design: None,
                board: None,
                pcb: None,
                scope: None,
            },
            ryueda: "0.0.0".into(),
            written: [("designs/x.json".to_owned(), "cd".repeat(32))].into(),
        }
    }

    #[test]
    fn an_altium_record_reads_again_from_its_project() {
        let mut r = record();
        r.source = SourceKind::Altium;
        r.files = [
            ("../src/a/s1.SchDoc".to_owned(), "ab".repeat(32)),
            ("../src/a/b.PrjPcb".to_owned(), "ab".repeat(32)),
            ("../src/a/b.PcbDoc".to_owned(), "ab".repeat(32)),
        ]
        .into();
        assert_eq!(r.entry(), Some("../src/a/b.PrjPcb"));
        assert_eq!(serde_json::to_value(SourceKind::Altium).unwrap(), "altium");
        r.files.remove("../src/a/b.PrjPcb");
        assert_eq!(r.entry(), Some("../src/a/s1.SchDoc"));
    }

    #[test]
    fn a_record_with_a_scope_is_format_2_and_one_without_stays_1() {
        let mut r = record();
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(crate::conn::format_of(KIND, &v), 1);
        r.options.scope = Some(NetScope {
            mode: "automatic".into(),
            resolved: "flat".into(),
            because: "ports, no sheet entries".into(),
        });
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(crate::conn::format_of(KIND, &v), 2);
        let text = crate::doc::to_string(&v, KIND, 2);
        assert!(text.contains("\"resolved\": \"flat\""), "{text}");
        assert_eq!(read(text.as_bytes(), "imports/demo.json").unwrap(), r);
    }

    #[test]
    fn a_record_with_findings_is_format_3_and_reads_back() {
        let mut r = record();
        r.findings = Some(vec![Carried {
            id: "0123456789abcdef".into(),
            code: Code::DrcEdgeClearance,
            refs: vec!["b:P1/1".into()],
            measured: Some(400_000),
        }]);
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(crate::conn::format_of(KIND, &v), 3);
        let text = crate::doc::to_string(&v, KIND, 3);
        assert!(text.contains("\"measured\": 400000"), "{text}");
        assert_eq!(read(text.as_bytes(), "imports/demo.json").unwrap(), r);
        // With the footprints of the parts named it is format 4, which a
        // reader of format 3 refuses as too new.
        r.footprints = Some([("b:P1".to_owned(), "plug".to_owned())].into());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(crate::conn::format_of(KIND, &v), 4);
        let text = crate::doc::to_string(&v, KIND, 4);
        assert_eq!(read(text.as_bytes(), "imports/demo.json").unwrap(), r);
        let old = crate::doc::read::<Record>(text.as_bytes(), "imports/demo.json", KIND, 3);
        assert_eq!(old.unwrap_err().code, Code::FormatTooNew);
        r.footprints = None;
        // A clean board's record still says so: format 3, an empty list.
        r.findings = Some(Vec::new());
        assert_eq!(
            crate::conn::format_of(KIND, &serde_json::to_value(&r).unwrap()),
            3
        );
        r.findings = None;
        assert_eq!(
            crate::conn::format_of(KIND, &serde_json::to_value(&r).unwrap()),
            1
        );
    }

    #[test]
    fn a_record_reads_back_and_refuses_what_it_doesnt_know() {
        let r = record();
        let text = crate::doc::to_string(&r, KIND, FORMAT);
        assert_eq!(read(text.as_bytes(), "imports/demo.json").unwrap(), r);
        let bad = text.replace("\"source\"", "\"sauce\"");
        assert_eq!(
            read(bad.as_bytes(), "imports/demo.json").unwrap_err().code,
            Code::InvalidDocument
        );
    }

    #[test]
    fn a_project_loads_its_records_and_names_strays() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        std::fs::create_dir_all(root.join(IMPORTS)).unwrap();
        std::fs::write(
            root.join("imports/demo.json"),
            crate::doc::to_string(&record(), KIND, FORMAT),
        )
        .unwrap();
        std::fs::write(root.join("imports/notes.txt"), "x").unwrap();
        let p = crate::project::Project::load(&root).unwrap();
        assert!(
            p.imports[&Id::parse("demo", "import").unwrap()]
                .item
                .is_ok()
        );
        assert!(
            p.faults().iter().any(|f| f.error.code == Code::UnknownFile
                && f.error.details["path"] == "imports/notes.txt")
        );
        assert!(crate::git::project_file("imports/demo.json"));
        assert!(crate::session::tracks("imports/demo.json"));
    }

    #[test]
    fn the_entry_is_the_project_file_else_the_schematic_else_the_board() {
        let mut r = record();
        r.files = [
            ("../src/a.kicad_sch".to_owned(), String::new()),
            ("../src/demo.kicad_pcb".to_owned(), String::new()),
            ("../src/demo.kicad_pro".to_owned(), String::new()),
        ]
        .into();
        assert_eq!(r.entry(), Some("../src/demo.kicad_pro"));
        r.files.remove("../src/demo.kicad_pro");
        assert_eq!(r.entry(), Some("../src/a.kicad_sch"));
        r.files.remove("../src/a.kicad_sch");
        assert_eq!(r.entry(), Some("../src/demo.kicad_pcb"));
        r.files.clear();
        assert_eq!(r.entry(), None);
    }
}
