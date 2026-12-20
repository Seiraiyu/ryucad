//! `.PrjPcb`, Altium's project file: INI text listing the project's
//! documents and its compile options. Written from AltiumSharp's
//! `PrjPcbReader.cs`, `AltiumProject.cs`, `ProjectDocument.cs` and
//! `DocumentPaths.cs` (MIT) and Altium's *Project Options* page, and
//! checked against the eight pinned projects (observed: `HierarchyMode`
//! 0, 1, 2 and 3 against the boards' own netlists).

use super::records::cp1252;
use crate::error::{Code, Error};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The net identifier scope `[Design] HierarchyMode` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// 0 (or absent): resolved from the sheets as Altium resolves it
    /// (`design::join_of`): hierarchical when the top sheet's sheet
    /// symbols carry sheet entries, flat when there are ports but no
    /// sheet entries, else global.
    Automatic,
    /// 1: ports global by name, net labels local to their sheet (titan
    /// shows it; ryueda 22.B, #1396).
    Flat,
    /// 2: net labels local to their sheet, ports joined to sheet entries.
    Hierarchical,
    /// 3: net labels and ports global by name.
    Global,
}

/// What a project file says.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub scope: Scope,
    /// `PowerPortNamesTakePriority=1`.
    pub power_names_win: bool,
    /// `AllowPortNetNames=1`.
    pub port_names: bool,
    /// `AllowSheetEntryNetNames=1` (Altium's default).
    pub entry_names: bool,
    /// `AppendSheetNumberToLocalNets=1`.
    pub sheet_numbers: bool,
    /// `ChannelDesignatorFormatString` (default `$Component_$RoomName`).
    pub channel_format: String,
    /// `ChannelRoomLevelSeperator` (sic; default `_`).
    pub channel_separator: String,
    /// `[Parameter<n>]`: `Name` → `Value`, the outermost scope of `=Name`.
    pub parameters: BTreeMap<String, String>,
    /// `[Document<n>]` paths in their numeric order, by kind, each as the
    /// project writes it (Windows separators, relative to its folder).
    pub sheets: Vec<String>,
    pub boards: Vec<String>,
    pub libraries: Vec<String>,
    /// `.Harness` documents (plan 18.C).
    pub harness_files: Vec<String>,
    /// Their harness types, read by the caller (`project::read`).
    pub harnesses: super::harness_file::Defs,
}

/// An INI file's sections in order: name, then its keys in order.
type Sections = Vec<(String, Vec<(String, String)>)>;

fn sections(text: &str) -> Sections {
    let mut out: Sections = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.to_owned(), Vec::new()));
        } else if let Some((k, v)) = line.split_once('=')
            && let Some((_, keys)) = out.last_mut()
        {
            keys.push((k.to_owned(), v.to_owned()));
        }
    }
    out
}

/// The index of an indexed section (`Document12` with `Document` → 12).
fn indexed(name: &str, prefix: &str) -> Option<u32> {
    let rest = name.strip_prefix(prefix)?;
    (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        .then(|| rest.parse().ok())
        .flatten()
}

fn get<'a>(keys: &'a [(String, String)], key: &str) -> Option<&'a str> {
    keys.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// `path`'s extension, lowercased.
fn ext(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, x)| x.to_ascii_lowercase())
        .unwrap_or_default()
}

/// A project file's text: UTF-8 (a BOM skipped), else Windows-1252.
fn text(path: &Path, bytes: &[u8]) -> Result<String, Error> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(s.to_owned()),
        Err(_) => cp1252(bytes).map_err(|at| {
            super::Bad::new("", at, "text", "a byte Windows-1252 leaves undefined").error(path)
        }),
    }
}

/// The project file at `path`, its bytes `bytes`.
pub fn read(path: &Path, bytes: &[u8]) -> Result<Project, Error> {
    let secs = sections(&text(path, bytes)?);
    let design: &[(String, String)] = secs
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("Design"))
        .map(|(_, k)| k.as_slice())
        .unwrap_or(&[]);
    let flag = |key: &str, default: bool| {
        get(design, key).map_or(default, |v| {
            v.trim() == "1" || v.eq_ignore_ascii_case("true")
        })
    };
    let scope = match get(design, "HierarchyMode").map(str::trim) {
        None | Some("" | "0") => Scope::Automatic,
        Some("1") => Scope::Flat,
        Some("2") => Scope::Hierarchical,
        Some("3") => Scope::Global,
        Some(v) => {
            return Err(Error::new(
                Code::ImportUnsupported,
                format!(
                    "{}: HierarchyMode={v} names a net identifier scope ryueda hasn't seen in a file (it reads 0 automatic, 1 flat, 2 hierarchical and 3 global)",
                    path.display()
                ),
            )
            .with("path", path)
            .with("reason", "net_scope")
            .with("value", v));
        }
    };
    let mut docs: Vec<(u32, String)> = Vec::new();
    let mut params: Vec<(u32, String, String)> = Vec::new();
    for (name, keys) in &secs {
        if let Some(i) = indexed(name, "Document") {
            if let Some(p) = get(keys, "DocumentPath") {
                docs.push((i, p.to_owned()));
            }
        } else if let Some(i) = indexed(name, "Parameter")
            && let (Some(n), Some(v)) = (get(keys, "Name"), get(keys, "Value"))
        {
            params.push((i, n.to_owned(), v.to_owned()));
        }
    }
    docs.sort_by_key(|(i, _)| *i);
    params.sort_by_key(|(i, ..)| *i);
    let mut p = Project {
        scope,
        power_names_win: flag("PowerPortNamesTakePriority", false),
        port_names: flag("AllowPortNetNames", false),
        entry_names: flag("AllowSheetEntryNetNames", true),
        sheet_numbers: flag("AppendSheetNumberToLocalNets", false),
        channel_format: get(design, "ChannelDesignatorFormatString")
            .filter(|s| !s.is_empty())
            .unwrap_or("$Component_$RoomName")
            .to_owned(),
        channel_separator: get(design, "ChannelRoomLevelSeperator")
            .unwrap_or("_")
            .to_owned(),
        parameters: params.into_iter().map(|(_, n, v)| (n, v)).collect(),
        sheets: Vec::new(),
        boards: Vec::new(),
        libraries: Vec::new(),
        harness_files: Vec::new(),
        harnesses: Default::default(),
    };
    for (_, d) in docs {
        match ext(&d).as_str() {
            "schdoc" => p.sheets.push(d),
            "pcbdoc" => p.boards.push(d),
            "schlib" | "pcblib" | "intlib" => p.libraries.push(d),
            "harness" => p.harness_files.push(d),
            _ => {}
        }
    }
    Ok(p)
}

/// A document's path as the project names it, resolved against the
/// project's folder as Windows resolves it: `\` and `/` both separate,
/// `..` never climbs above the root, trailing dots and spaces leave the
/// last part, and a part that isn't there as written is found case-free
/// among its folder's entries (Altium's paths come from Windows).
pub fn resolve(folder: &Path, doc: &str) -> Result<PathBuf, Error> {
    let missing = |shown: &str| {
        Error::new(
            Code::ImportUnreadable,
            format!("the project names {shown}, which isn't there"),
        )
        .with("path", folder.join(doc.replace('\\', "/")))
        .with("reason", "document_missing")
    };
    let parts: Vec<&str> = doc.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    let mut at = folder.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        let part = if i + 1 == parts.len() {
            part.trim_end_matches(['.', ' '])
        } else {
            part
        };
        match part {
            "." | "" => continue,
            ".." => {
                if at
                    .components()
                    .next_back()
                    .is_some_and(|c| matches!(c, Component::Normal(_)))
                {
                    at.pop();
                }
                continue;
            }
            _ => {}
        }
        // The entry's name as the folder holds it, on every OS (a
        // case-free file system would take the project's spelling, and
        // the paths recorded would differ by OS): an exact match, else
        // the one case-free match.
        let names: Vec<String> = std::fs::read_dir(&at)
            .map_err(|_| missing(doc))?
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .collect();
        let found: Vec<&String> = match names.iter().find(|n| n.as_str() == part) {
            Some(n) => vec![n],
            None => names
                .iter()
                .filter(|n| n.eq_ignore_ascii_case(part))
                .collect(),
        };
        match found.as_slice() {
            [one] => at = at.join(one.as_str()),
            _ => return Err(missing(doc)),
        }
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\u{FEFF}[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\nPowerPortNamesTakePriority=1\r\nAllowSheetEntryNetNames=0\r\n\r\n[Document1]\r\nDocumentPath=sch\\Top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=..\\lib\\Parts.SchLib\r\n\r\n[Document3]\r\nDocumentPath=PCB\\Board.PcbDoc\r\n\r\n[Document10]\r\nDocumentPath=sch\\Child.SchDoc\r\n\r\n[Document4]\r\nDocumentPath=Out.OutJob\r\n\r\n[Parameter1]\r\nName=Rev\r\nValue=B\r\n";

    #[test]
    fn a_project_file_names_its_documents_and_options() {
        let p = read(Path::new("x.PrjPcb"), TEXT.as_bytes()).unwrap();
        assert_eq!(p.scope, Scope::Hierarchical);
        assert!(p.power_names_win);
        assert!(!p.entry_names);
        assert!(!p.port_names);
        assert_eq!(p.sheets, ["sch\\Top.SchDoc", "sch\\Child.SchDoc"]);
        assert_eq!(p.boards, ["PCB\\Board.PcbDoc"]);
        assert_eq!(p.libraries, ["..\\lib\\Parts.SchLib"]);
        assert_eq!(p.parameters["Rev"], "B");
        assert_eq!(p.channel_format, "$Component_$RoomName");
        assert_eq!(p.channel_separator, "_");
    }

    #[test]
    fn flat_is_read_strict_is_refused_and_automatic_is_the_default() {
        for (v, want) in [
            ("0", Scope::Automatic),
            ("1", Scope::Flat),
            ("3", Scope::Global),
        ] {
            let t = TEXT.replace("HierarchyMode=2", &format!("HierarchyMode={v}"));
            assert_eq!(read(Path::new("x"), t.as_bytes()).unwrap().scope, want);
        }
        let t = TEXT.replace("HierarchyMode=2\r\n", "");
        assert_eq!(
            read(Path::new("x"), t.as_bytes()).unwrap().scope,
            Scope::Automatic
        );
        for v in ["4", "9"] {
            let t = TEXT.replace("HierarchyMode=2", &format!("HierarchyMode={v}"));
            let e = read(Path::new("x"), t.as_bytes()).unwrap_err();
            assert_eq!(e.code, Code::ImportUnsupported);
            assert_eq!(e.details["reason"], "net_scope");
            assert_eq!(e.details["value"], v);
        }
    }

    #[test]
    fn a_windows_1252_project_reads_and_lf_endings_too() {
        let mut bytes =
            b"[Design]\nHierarchyMode=3\n[Parameter1]\nName=Ohm\nValue=10\xB5\n".to_vec();
        let p = read(Path::new("x"), &bytes).unwrap();
        assert_eq!(p.parameters["Ohm"], "10µ");
        bytes.push(0x81);
        let e = read(Path::new("x"), &bytes).unwrap_err();
        assert_eq!(e.code, Code::ImportUnreadable);
        assert_eq!(e.details["reason"], "text");
    }

    #[test]
    fn documents_resolve_as_windows_does_case_free() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(proj.join("sch")).unwrap();
        std::fs::create_dir_all(dir.path().join("lib")).unwrap();
        std::fs::write(proj.join("sch/Top.SchDoc"), "").unwrap();
        std::fs::write(dir.path().join("lib/Parts.SchLib"), "").unwrap();
        assert_eq!(
            resolve(&proj, "sch\\TOP.schdoc").unwrap(),
            proj.join("sch").join("Top.SchDoc")
        );
        assert_eq!(
            resolve(&proj, "..\\lib\\Parts.SchLib. ").unwrap(),
            dir.path().join("lib").join("Parts.SchLib")
        );
        let e = resolve(&proj, "sch\\Gone.SchDoc").unwrap_err();
        assert_eq!(e.code, Code::ImportUnreadable);
        assert_eq!(e.details["reason"], "document_missing");
    }
}
