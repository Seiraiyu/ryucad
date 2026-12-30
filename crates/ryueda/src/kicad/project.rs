//! `.kicad_pro`, the project file (JSON): its net classes and how nets
//! are assigned to them, and its board's design rules (read by the board
//! mapping). Millimetres are JSON numbers here: each is read through its
//! shortest round-trip text, so `0.2` is exactly 200,000 nm.

use crate::conn::Polarity;
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::import::model::{self, Note};
use serde_json::Value;
use std::collections::BTreeMap;

/// A length in millimetres as KiCad's JSON writes it, in nanometres.
pub fn mm_value(v: &Value) -> Option<i64> {
    let f = v.as_f64()?;
    coord::exact(&format!("{f}"), 1_000_000).map(|(n, _)| n)
}

/// One net class as the project file gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetClass {
    pub name: String,
    /// Each length key the class sets (`clearance`, `track_width`,
    /// `via_diameter`, `via_drill`, `diff_pair_width`, `diff_pair_gap`),
    /// in nanometres.
    pub values: BTreeMap<String, i64>,
}

/// What the project file says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectFile {
    pub classes: Vec<NetClass>,
    /// `(pattern, class)`, in the file's order.
    pub patterns: Vec<(String, String)>,
    /// Net name to class, explicit (KiCad 7's `netclass_assignments`,
    /// KiCad 6's classes' `nets`).
    pub assignments: BTreeMap<String, String>,
    /// `board.design_settings`, as written.
    pub design_settings: Value,
}

/// Reads a `.kicad_pro`.
pub fn read(text: &str) -> Result<ProjectFile> {
    let v: Value = serde_json::from_str(text).map_err(|e| {
        Error::new(
            Code::KicadUnreadable,
            format!("the project file isn't JSON: {e}"),
        )
    })?;
    let ns = &v["net_settings"];
    let mut out = ProjectFile {
        design_settings: v["board"]["design_settings"].clone(),
        ..ProjectFile::default()
    };
    for c in ns["classes"].as_array().into_iter().flatten() {
        let name = c["name"].as_str().unwrap_or_default().to_owned();
        let mut values = BTreeMap::new();
        for k in [
            "clearance",
            "track_width",
            "via_diameter",
            "via_drill",
            "diff_pair_width",
            "diff_pair_gap",
        ] {
            if let Some(n) = c.get(k).and_then(mm_value) {
                values.insert(k.to_owned(), n);
            }
        }
        for n in c["nets"].as_array().into_iter().flatten() {
            if let Some(n) = n.as_str() {
                out.assignments.insert(n.to_owned(), name.clone());
            }
        }
        out.classes.push(NetClass { name, values });
    }
    for p in ns["netclass_patterns"].as_array().into_iter().flatten() {
        if let (Some(pat), Some(class)) = (p["pattern"].as_str(), p["netclass"].as_str()) {
            out.patterns.push((pat.to_owned(), class.to_owned()));
        }
    }
    if let Some(m) = ns["netclass_assignments"].as_object() {
        for (net, class) in m {
            // KiCad 8 writes a list of classes per net; the first counts.
            let c = match class {
                Value::String(s) => Some(s.clone()),
                Value::Array(a) => a.first().and_then(Value::as_str).map(str::to_owned),
                _ => None,
            };
            if let Some(c) = c {
                out.assignments.insert(net.clone(), c);
            }
        }
    }
    Ok(out)
}

/// KiCad's wildcard match: `*` any run, `?` one character.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut i, mut j) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// The class a net of `name` is in: its explicit assignment, else the
/// first pattern it matches (a pattern written `/…` matched against
/// `/name` too); `Default` is no class.
fn class_of(pf: &ProjectFile, name: &str) -> Option<String> {
    let c = pf
        .assignments
        .get(name)
        .or_else(|| pf.assignments.get(&format!("/{name}")))
        .cloned()
        .or_else(|| {
            pf.patterns.iter().find_map(|(pat, class)| {
                if is_regex(pat) {
                    return None;
                }
                (wildcard(pat, name) || wildcard(pat, &format!("/{name}"))).then(|| class.clone())
            })
        })?;
    (c != "Default").then_some(c)
}

/// KiCad 8's regular expression patterns: `/…/`.
fn is_regex(pat: &str) -> bool {
    pat.len() > 1 && pat.starts_with('/') && pat.ends_with('/')
}

/// The pair partners KiCad recognises: `X_P`/`X_N`, `X+`/`X-`, `XP`/`XN`.
fn partner(name: &str) -> Option<(String, Polarity)> {
    for (p, n) in [("_P", "_N"), ("+", "-"), ("P", "N")] {
        if let Some(base) = name.strip_suffix(p) {
            return Some((format!("{base}{n}"), Polarity::P));
        }
        if let Some(base) = name.strip_suffix(n) {
            return Some((format!("{base}{p}"), Polarity::N));
        }
    }
    None
}

/// Net classes and pairs on `design`'s nets: the classes the project
/// defines (but `Default`), each net's class, and each net whose partner
/// by KiCad's suffixes is in its block, paired.
pub fn apply(pf: &ProjectFile, design: &mut model::Design, notes: &mut Vec<Note>, source: &str) {
    for (pat, _) in &pf.patterns {
        if is_regex(pat) {
            notes.push(
                Note::warning(
                    Code::ImportRuleDropped,
                    source,
                    pat,
                    "a regular expression pattern: ryueda matches wildcards only",
                )
                .with("condition", pat)
                .with("reason", "scope"),
            );
        }
    }
    for c in &pf.classes {
        if c.name != "Default" {
            design.classes.insert(c.name.clone(), String::new());
        }
    }
    // Patterns can name nets of every class the file holds; one the file
    // names but doesn't define is defined bare.
    for c in pf
        .assignments
        .values()
        .chain(pf.patterns.iter().map(|(_, c)| c))
    {
        if c != "Default" {
            design.classes.entry(c.clone()).or_default();
        }
    }
    for block in design.blocks.values_mut() {
        let by_name: BTreeMap<String, model::Key> = block
            .nets
            .iter()
            .map(|(k, n)| (n.name.clone(), k.clone()))
            .collect();
        for net in block.nets.values_mut() {
            net.class = class_of(pf, &net.name);
            net.pair = partner(&net.name)
                .and_then(|(other, pol)| by_name.get(&other).map(|k| (k.clone(), pol)));
        }
    }
}

/// How many schematic and board files lie under `dir`, `depth` folders
/// down at most: the import's progress total.
fn kicad_files(dir: &std::path::Path, depth: usize) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                if depth > 0 {
                    kicad_files(&p, depth - 1)
                } else {
                    0
                }
            } else {
                usize::from(
                    p.extension()
                        .is_some_and(|x| x == "kicad_sch" || x == "kicad_pcb"),
                )
            }
        })
        .sum()
}

/// One sheet file read: its path, the sheet, its notes, and the symbols
/// it embeds by library key.
type SheetRead = (
    std::path::PathBuf,
    super::sch::Sheet,
    Vec<model::Note>,
    std::collections::BTreeMap<String, super::symbol::Item>,
);

/// A KiCad project's files: `<stem>.kicad_pro` beside the path given (a
/// `.kicad_pro`, `.kicad_sch` or `.kicad_pcb`), its root schematic and
/// every sheet it reaches, read into the import model. Every file read is
/// listed, for the import's record.
pub fn read_project(
    path: &std::path::Path,
    job: &ryu_session::job::Job,
) -> Result<(model::Import, Vec<std::path::PathBuf>)> {
    use super::hier::{self, Files};
    use super::{sch, symbol};
    use std::path::PathBuf;
    let dir = path.parent().map(PathBuf::from).unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| {
            Error::new(Code::InvalidParam, "a project file's name").with("param", "path")
        })?
        .to_owned();
    let mut list = Vec::new();
    let mut m = model::Import::new(model::SourceKind::Kicad);
    let read_text = |p: &std::path::Path| -> Result<String> {
        let bytes = std::fs::read(p).map_err(|e| Error::io(p, &e))?;
        String::from_utf8(bytes).map_err(|_| {
            Error::new(
                Code::KicadUnreadable,
                format!("{} isn't UTF-8", p.display()),
            )
            .with("path", p.to_string_lossy())
        })
    };
    let pro_path = dir.join(format!("{stem}.kicad_pro"));
    let pro = if pro_path.is_file() {
        list.push(pro_path.clone());
        Some(read(&read_text(&pro_path)?).map_err(|e| e.with("path", pro_path.to_string_lossy()))?)
    } else {
        None
    };
    // Progress: a step per file read, of the KiCad files under the
    // project's folder (what the hierarchy reaches is known only as it is
    // read).
    let stage = job.begin(
        ryu_session::job::Phase::Import,
        "files",
        kicad_files(&dir, 3),
    );
    let root = format!("{stem}.kicad_sch");
    let mut built_placed = None;
    if dir.join(&root).is_file() {
        let mut files = Files {
            name: stem.clone(),
            root: root.clone(),
            sheets: std::collections::BTreeMap::new(),
            symbols: std::collections::BTreeMap::new(),
        };
        // Read a level of the hierarchy at a time, its files in parallel;
        // each level's results are taken in its sorted order, so the notes
        // and the first refusal are the same however the threads ran.
        let read_sheet = |rel: &String| -> Result<SheetRead> {
            stage.step(|| rel.clone())?;
            let p = dir.join(rel);
            let text = read_text(&p)?;
            let (s, notes) = sch::read(&text).map_err(|e| e.with("path", rel))?;
            let mut out: Vec<model::Note> =
                notes.faults(rel).into_iter().map(model::Note).collect();
            // A project's embedded symbols merge KiCad's stacked pins.
            let mut sym_notes = super::Notes {
                stacked: Some(Default::default()),
                ..Default::default()
            };
            let mut items = std::collections::BTreeMap::new();
            if let Some(node) = &s.lib_symbols {
                for ((lib, name), it) in symbol::embedded(node, &mut sym_notes) {
                    let key = if lib.is_empty() {
                        name
                    } else {
                        format!("{lib}:{name}")
                    };
                    match it {
                        Ok(it) => {
                            items.insert(key, it);
                        }
                        Err(e) => {
                            // Refused unless a symbol draws it.
                            if s.symbols.iter().any(|x| x.lib_name == key) {
                                return Err(e.with("path", rel).with("item", &key));
                            }
                        }
                    }
                }
            }
            out.extend(sym_notes.faults(rel).into_iter().map(model::Note));
            Ok((p, s, out, items))
        };
        let mut level = vec![root.clone()];
        while !level.is_empty() {
            level.sort();
            level.dedup();
            level.retain(|rel| !files.sheets.contains_key(rel));
            let read: Vec<Result<SheetRead>> = {
                use rayon::prelude::*;
                level.par_iter().map(read_sheet).collect()
            };
            let mut next = Vec::new();
            for (rel, r) in level.drain(..).zip(read) {
                let (p, s, notes, items) = r?;
                list.push(p);
                for n in notes {
                    m.note(n);
                }
                for sh in &s.sheets {
                    next.push(sh.file.replace('\\', "/"));
                }
                files.symbols.insert(rel.clone(), items);
                files.sheets.insert(rel, s);
            }
            level = next;
        }
        let _s = crate::profile::stage("import.read.hier");
        let mut built = hier::build(&files)?;
        let mut notes = std::mem::take(&mut built.notes);
        let vars = crate::kicad::vars::Vars::of_machine(Some(&dir), &[]);
        m.library = super::libgroup::group(&mut built, &files.symbols, &dir, &vars, &mut notes);
        if let Some(pf) = &pro {
            let source = format!("{stem}.kicad_pro");
            apply(pf, &mut built.design, &mut notes, &source);
        }
        m.notes.extend(notes);
        m.design = Some(built.design);
        built_placed = Some((files, built.placed, built.comps));
    }
    // The board, joined to the design (a board with no schematic gets a
    // design of its own: its parts' symbols generated).
    let pcb_path = dir.join(format!("{stem}.kicad_pcb"));
    if pcb_path.is_file() {
        stage.step(|| format!("{stem}.kicad_pcb"))?;
        let source = format!("{stem}.kicad_pcb");
        let text = read_text(&pcb_path)?;
        let (pcb, notes) = super::pcb::read(&text).map_err(|e| e.with("path", &source))?;
        list.push(pcb_path);
        for f in notes.faults(&source) {
            m.note(model::Note(f));
        }
        let dru_path = dir.join(format!("{stem}.kicad_dru"));
        let mut notes = Vec::new();
        let dru = if dru_path.is_file() {
            list.push(dru_path.clone());
            Some(super::dru::read(
                &read_text(&dru_path)?,
                &format!("{stem}.kicad_dru"),
            )?)
        } else {
            None
        };
        let (files, placed, comps) = built_placed.unwrap_or_else(|| {
            (
                super::hier::Files {
                    name: stem.clone(),
                    root: String::new(),
                    sheets: Default::default(),
                    symbols: Default::default(),
                },
                Default::default(),
                Default::default(),
            )
        });
        let mut design = m.design.take().unwrap_or_else(|| model::Design {
            name: stem.clone(),
            root: model::Key::new("block", "/"),
            blocks: [(
                model::Key::new("block", "/"),
                model::Block {
                    name: stem.clone(),
                    ..Default::default()
                },
            )]
            .into(),
            rails: Default::default(),
            classes: Default::default(),
            harnesses: Default::default(),
        });
        let built = super::hier::Built {
            design: model::Design {
                name: String::new(),
                root: design.root.clone(),
                blocks: Default::default(),
                rails: Default::default(),
                classes: Default::default(),
                harnesses: Default::default(),
            },
            comps,
            notes: Vec::new(),
            placed,
        };
        let ctx = super::board::Ctx {
            source: &source,
            files: &files,
            built: &built,
            pf: pro.as_ref(),
            dru: dru.as_ref(),
        };
        let mut board = super::board::map(&pcb, &ctx, &mut m.library, &mut design, &mut notes)?;
        super::severity::apply(
            pro.as_ref(),
            &mut board,
            &format!("{stem}.kicad_pro"),
            &mut notes,
        );
        m.notes.extend(notes);
        m.design = Some(design);
        m.boards.insert(model::Key::new("board", source), board);
    }
    // Footprints no board or library holds.
    let held: std::collections::BTreeSet<String> = m.library.footprints.keys().cloned().collect();
    for (key, spec) in &mut m.library.components {
        let missing: Vec<String> = spec
            .footprints
            .iter()
            .filter(|f| !held.contains(*f))
            .cloned()
            .collect();
        for f in missing {
            m.notes.push(
                Note::warning(
                    Code::ImportFootprintMissing,
                    "library",
                    key,
                    "its footprint isn't in the project: no board places it",
                )
                .with("footprint", &f),
            );
        }
        spec.footprints.retain(|f| held.contains(f));
    }
    list.sort();
    list.dedup();
    Ok((m, list))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::model::{Block, Design, Key, Net};

    const PRO: &str = r#"{
      "board": {"design_settings": {"rules": {"min_clearance": 0.15}}},
      "net_settings": {
        "classes": [
          {"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3},
          {"name": "USB", "clearance": 0.2, "track_width": 0.3, "diff_pair_width": 0.2, "diff_pair_gap": 0.15}
        ],
        "netclass_patterns": [{"netclass": "USB", "pattern": "USB_D*"}, {"netclass": "X", "pattern": "/^A.*$/"}],
        "netclass_assignments": {"GND": "Power"}
      }
    }"#;

    #[test]
    fn classes_patterns_and_assignments_read_exactly() {
        let pf = read(PRO).unwrap();
        assert_eq!(pf.classes[1].values["diff_pair_gap"], 150_000);
        assert_eq!(pf.classes[0].values["track_width"], 250_000);
        assert_eq!(pf.assignments["GND"], "Power");
        assert_eq!(pf.design_settings["rules"]["min_clearance"], 0.15);
        assert!(wildcard("USB_D*", "USB_DP"));
        assert!(wildcard("U?B", "USB"));
        assert!(!wildcard("USB_D*", "XUSB_DP"));
    }

    #[test]
    fn nets_take_their_classes_and_pairs() {
        let pf = read(PRO).unwrap();
        let mut b = Block::default();
        for (k, n) in [("a", "USB_DP"), ("b", "USB_DN"), ("c", "GND"), ("d", "SDA")] {
            b.nets.insert(
                Key::new("net", k),
                Net {
                    name: n.into(),
                    ..Default::default()
                },
            );
        }
        let mut d = Design {
            name: "d".into(),
            root: Key::new("block", "/"),
            blocks: [(Key::new("block", "/"), b)].into(),
            rails: Default::default(),
            classes: Default::default(),
            harnesses: Default::default(),
        };
        let mut notes = Vec::new();
        apply(&pf, &mut d, &mut notes, "demo.kicad_pro");
        let b = &d.blocks[&Key::new("block", "/")];
        let n = |k: &str| &b.nets[&Key::new("net", k)];
        assert_eq!(n("a").class.as_deref(), Some("USB"));
        assert_eq!(n("a").pair, Some((Key::new("net", "b"), Polarity::P)));
        assert_eq!(n("b").pair, Some((Key::new("net", "a"), Polarity::N)));
        assert_eq!(n("c").class.as_deref(), Some("Power"));
        assert_eq!(n("d").class, None);
        assert!(d.classes.contains_key("USB") && d.classes.contains_key("Power"));
        assert!(!d.classes.contains_key("Default"));
        assert!(
            notes
                .iter()
                .any(|x| x.0.error.code == Code::ImportRuleDropped)
        );
    }
}
