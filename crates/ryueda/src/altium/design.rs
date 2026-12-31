//! An Altium project's sheets joined into 11.A's design: the net
//! identifier scope applied (`HierarchyMode`: 0 automatic, 1 flat, 2
//! hierarchical, 3 global; proven against the pinned projects' boards),
//! each sheet translated (`connect`), sheet symbols resolved to their
//! files, `Repeat` channels expanded, the top found, and 11.A's
//! `kicad::hier` building blocks, instances, nets, rails and ports by
//! KiCad's rules, which are Altium's once the scope has chosen each
//! label's kind (Altium's *Project Options* and *Multi-sheet &
//! Hierarchical Designs*; AltiumSharp `SchSheetSymbol.cs` 255–353 for
//! `Repeat`).

use super::connect::{self, Join, Translated};
use super::prjpcb::{Project, Scope};
use super::sch::{Part, SchDoc};
use crate::error::{Code, Error};
use crate::import::model::{Key, Note, To};
use crate::import::record::NetScope;
use crate::kicad::hier::{self, Built, Files};
use crate::kicad::sch::{Label, LabelKind, Sheet, SheetSym};
use std::collections::{BTreeMap, BTreeSet};

/// One sheet of the project, read.
pub struct SheetFile {
    /// Its path from the project's folder, `/` between parts.
    pub key: String,
    pub doc: SchDoc,
    pub parts: Vec<Part>,
}

/// The design built, and what built it.
pub struct Joined {
    pub files: Files,
    pub built: Built,
    pub join: Join,
    /// What the project's net scope resolved to, and why (ryueda 22.B).
    pub scope: NetScope,
    /// Each sheet's translation, by key.
    pub translated: BTreeMap<String, Translated>,
}

/// A sheet's file name as sheet symbols name it: its last part, lowercased.
fn base(name: &str) -> String {
    let n = name.replace('\\', "/");
    n.rsplit('/').next().unwrap_or(&n).to_ascii_lowercase()
}

fn has(s: &SheetFile, kind: i64) -> bool {
    s.doc.recs.iter().any(|r| r.kind == kind)
}

/// The sheets a sheet's sheet symbols place, by their file names.
fn placed_by(s: &SheetFile) -> impl Iterator<Item = String> + '_ {
    s.doc
        .recs
        .iter()
        .filter_map(|r| match r.kind {
            33 => r.props.get("Text"),
            15 => r.props.get("FileName"),
            _ => None,
        })
        .map(base)
}

/// The scope a project's sheets join by, and why. Automatic is resolved
/// as Altium resolves it: hierarchical when the top sheet's hierarchy
/// (the top and every sheet it places, down) carries sheet entries, flat
/// when there are ports but no sheet entries, global when there are
/// neither. mems-instrumentation's top places its sheet symbols without
/// entries and the sheet below them carries them, and its board is
/// hierarchical. The top is the sheet no sheet symbol names; when
/// several are, the project's first decides, and an
/// `import_scope_ambiguous` note says so if another would decide
/// otherwise.
pub fn join_of(project: &Project, sheets: &[SheetFile], notes: &mut Vec<Note>) -> (Join, NetScope) {
    let said = |j: Join| {
        (
            j,
            NetScope {
                mode: j.word().to_owned(),
                resolved: j.word().to_owned(),
                because: "the project file says so".to_owned(),
            },
        )
    };
    match project.scope {
        Scope::Flat => return said(Join::Flat),
        Scope::Hierarchical => return said(Join::Hierarchical),
        Scope::Global => return said(Join::Global),
        Scope::Automatic => {}
    }
    let placed: BTreeSet<String> = sheets.iter().flat_map(placed_by).collect();
    let tops: Vec<&SheetFile> = sheets
        .iter()
        .filter(|s| !placed.contains(&base(&s.key)))
        .collect();
    let ports = sheets.iter().any(|s| has(s, 18));
    // Whether a sheet or one it places, down, carries sheet entries.
    let entries_under = |top: &SheetFile| {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![top];
        while let Some(s) = todo.pop() {
            if !seen.insert(s.key.clone()) {
                continue;
            }
            if has(s, 16) {
                return true;
            }
            let kids: BTreeSet<String> = placed_by(s).collect();
            todo.extend(sheets.iter().filter(|c| kids.contains(&base(&c.key))));
        }
        false
    };
    let decide = |top: &SheetFile| {
        if entries_under(top) {
            Join::Hierarchical
        } else if ports {
            Join::Flat
        } else {
            Join::Global
        }
    };
    let first = tops.first().copied().or(sheets.first());
    let join = first.map_or(Join::Global, decide);
    if tops.iter().any(|t| decide(t) != join) {
        let names: Vec<&str> = tops.iter().map(|t| t.key.as_str()).collect();
        notes.push(
            Note::warning(
                Code::ImportScopeAmbiguous,
                first.map_or("", |s| s.key.as_str()),
                "HierarchyMode",
                &format!(
                    "Automatic scope: the sheets {} are each a top and would resolve it differently; {} decides ({})",
                    names.join(", "),
                    names[0],
                    join.word()
                ),
            )
            .with("tops", &names)
            .with("resolved", join.word()),
        );
    }
    let because = match join {
        Join::Hierarchical => "sheet entries under the top sheet",
        Join::Flat => "ports, no sheet entries",
        Join::Global => "no ports or sheet entries",
    };
    (
        join,
        NetScope {
            mode: "automatic".to_owned(),
            resolved: join.word().to_owned(),
            because: because.to_owned(),
        },
    )
}

/// `Repeat(Name, First, Last)`, case-free, bounds swapped when reversed.
pub fn repeat(text: &str) -> Option<(String, i64, i64)> {
    let t = text.trim();
    let inner = t
        .get(..7)
        .filter(|h| h.eq_ignore_ascii_case("repeat("))
        .and_then(|_| t[7..].strip_suffix(')'))?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    match parts.as_slice() {
        [name, a, b] if !name.is_empty() => {
            let (a, b): (i64, i64) = (a.parse().ok()?, b.parse().ok()?);
            Some((name.to_string(), a.min(b), a.max(b)))
        }
        _ => None,
    }
}

/// `Repeat(Name)` on a sheet entry.
fn repeat_entry(text: &str) -> Option<String> {
    let t = text.trim();
    t.get(..7)
        .filter(|h| h.eq_ignore_ascii_case("repeat("))
        .and_then(|_| t[7..].strip_suffix(')'))
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty() && !n.contains(','))
}

/// A point far off every sheet, unique for `k`: where a channel's own
/// entry meets its own net.
pub(super) fn aside(k: i64) -> [i64; 2] {
    [-(1 << 50) + k * 254_000_000, -(1 << 50)]
}

/// The sheets joined.
pub fn join(
    name: &str,
    project: &Project,
    sheets: &[SheetFile],
    notes: &mut Vec<Note>,
) -> Result<Joined, Error> {
    let (join, scope) = join_of(project, sheets, notes);
    let mut power: BTreeSet<String> = BTreeSet::new();
    for s in sheets {
        for r in &s.doc.recs {
            if r.kind == 17
                && !r.props.yes("IsCrossSheetConnector")
                && let Some(t) = r.props.get("Text").map(str::trim).filter(|t| !t.is_empty())
            {
                power.insert(t.to_uppercase());
            }
        }
    }
    let renamed = reused(sheets, notes);
    let mut translated = BTreeMap::new();
    for s in sheets {
        let parts: Vec<Part> = s
            .parts
            .iter()
            .map(|p| {
                let mut p = p.clone();
                if let Some(d) = renamed.get(&(s.key.clone(), p.index)) {
                    p.designator = d.clone();
                }
                p
            })
            .collect();
        let t = connect::sheet(&s.key, &s.doc, &parts, join, &power, &project.harnesses)?;
        for (entry, label) in &t.unmatched {
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    &s.key,
                    entry,
                    &format!(
                        "the bus it sits on is labelled {label}, a range of another length or counting the other way, so the two aren't joined: `net join` joins the members that are one net"
                    ),
                )
                .with("reason", "bus_range")
                .with("entry", entry)
                .with("label", label),
            );
        }
        translated.insert(s.key.clone(), t);
    }
    // Sheet symbols name their child by file name; the project's sheets
    // by path.
    let by_name: BTreeMap<String, Vec<String>> = {
        let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for s in sheets {
            let n = s
                .key
                .rsplit('/')
                .next()
                .unwrap_or(&s.key)
                .to_ascii_lowercase();
            m.entry(n).or_default().push(s.key.clone());
        }
        m
    };
    // Each child's harness ports' group texts, by port name: a harness
    // sheet entry takes its port's (`NAME{A B}`), so its members meet.
    let groups: BTreeMap<String, BTreeMap<String, String>> = translated
        .iter()
        .map(|(k, t)| {
            let m = t
                .sheet
                .labels
                .iter()
                .filter(|l| l.kind != LabelKind::Local)
                .filter_map(|l| {
                    let (base, rest) = l.text.split_once('{')?;
                    rest.ends_with('}')
                        .then(|| (base.to_owned(), l.text.clone()))
                })
                .collect();
            (k.clone(), m)
        })
        .collect();
    let mut aside_k = 0i64;
    for (key, t) in &mut translated {
        let mut out: Vec<SheetSym> = Vec::new();
        let mut labels: Vec<Label> = Vec::new();
        for sym in std::mem::take(&mut t.sheet.sheets) {
            let file = sym.file.replace('\\', "/");
            let base = file
                .rsplit('/')
                .next()
                .unwrap_or(&file)
                .to_ascii_lowercase();
            let child = match by_name.get(&base).map(Vec::as_slice) {
                Some([one]) => one.clone(),
                Some(many) => {
                    // Two sheets of one name: the one at the path given,
                    // from this sheet's folder.
                    let folder = key.rsplit_once('/').map_or("", |(f, _)| f);
                    let want = if folder.is_empty() {
                        file.to_ascii_lowercase()
                    } else {
                        format!("{folder}/{file}").to_ascii_lowercase()
                    };
                    many.iter()
                        .find(|k| k.to_ascii_lowercase() == want)
                        .cloned()
                        .unwrap_or_else(|| many[0].clone())
                }
                None => {
                    return Err(Error::new(
                        Code::ImportUnreadable,
                        format!(
                            "{key}: sheet symbol {} places {}, which the project doesn't list",
                            sym.name, sym.file
                        ),
                    )
                    .with("path", key)
                    .with("item", &sym.name)
                    .with("reason", "document_missing"));
                }
            };
            let mut sym = sym;
            if let Some(g) = groups.get(&child) {
                for p in &mut sym.pins {
                    if let Some(text) = g.get(&p.name) {
                        p.name = text.clone();
                    }
                }
            }
            match repeat(&sym.name) {
                Some((base_name, first, last)) => {
                    // `first <= last`; the width saturates at the i64 ends.
                    if last.saturating_sub(first) >= 1_000 {
                        return Err(Error::new(
                            Code::ImportUnsupported,
                            format!("{key}: {} repeats more than 1,000 channels", sym.name),
                        )
                        .with("item", &sym.name)
                        .with("reason", "channels"));
                    }
                    for i in first..=last {
                        let mut s = sym.clone();
                        s.uuid = format!("{}:{i}", sym.uuid);
                        s.name = format!("{base_name}{i}");
                        s.file = child.clone();
                        for p in &mut s.pins {
                            if let Some(n) = repeat_entry(&p.name) {
                                aside_k += 1;
                                p.at = aside(aside_k);
                                p.name = n.clone();
                                labels.push(Label {
                                    kind: LabelKind::Local,
                                    text: format!("{n}{i}"),
                                    at: p.at,
                                    shape: None,
                                    uuid: format!("repeat:{}:{i}:{n}", sym.uuid),
                                });
                            }
                        }
                        out.push(s);
                    }
                }
                None => {
                    sym.file = child;
                    out.push(sym);
                }
            }
        }
        t.sheet.sheets = out;
        t.sheet.labels.extend(labels);
    }
    // The top: the sheets no sheet symbol places; several hang under a
    // root of the project's own.
    let placed: BTreeSet<&str> = translated
        .values()
        .flat_map(|t| t.sheet.sheets.iter().map(|s| s.file.as_str()))
        .collect();
    let tops: Vec<String> = sheets
        .iter()
        .map(|s| s.key.clone())
        .filter(|k| !placed.contains(k.as_str()))
        .collect();
    let mut files = Files {
        name: name.to_owned(),
        root: String::new(),
        sheets: BTreeMap::new(),
        symbols: BTreeMap::new(),
    };
    for (key, t) in &translated {
        files.sheets.insert(key.clone(), t.sheet.clone());
        files.symbols.insert(key.clone(), t.items.clone());
    }
    files.root = match tops.as_slice() {
        [] => {
            return Err(Error::new(
                Code::ImportConnectionAmbiguous,
                format!("{name}: every sheet is placed by another: which is the top?"),
            )
            .with("source", name)
            .with("item", name)
            .with("reason", "no_top"));
        }
        [one] => one.clone(),
        many => {
            let root = format!("{name}.PrjPcb");
            let sheet = Sheet {
                version: 20250114,
                uuid: format!("altium:{root}"),
                sheets: many
                    .iter()
                    .map(|k| SheetSym {
                        uuid: format!("top:{k}"),
                        name: k.rsplit('/').next().unwrap_or(k).to_owned(),
                        file: k.clone(),
                        at: [0, 0],
                        size: [0, 0],
                        pins: Vec::new(),
                    })
                    .collect(),
                ..Sheet::default()
            };
            files.sheets.insert(root.clone(), sheet);
            files.symbols.insert(root.clone(), BTreeMap::new());
            root
        }
    };
    channels(&mut files, project)?;
    let mut built = hier::build(&files)?;
    // The directive markers are ours, not the source's.
    built.notes.retain(|n| {
        !n.0.error.details["item"]
            .as_str()
            .is_some_and(|i| i.starts_with("#DIR"))
    });
    notes.append(&mut built.notes);
    // Pins repeated on a part are one pin: their nets one.
    stack(&mut built);
    apply_directives(&mut built, &translated, notes);
    harnessed(&mut built.design, &translated);
    let mut templates: BTreeSet<String> = BTreeSet::new();
    for s in sheets {
        // A sheet template (plan 18.A): imported apart, as a title block,
        // noted once a file.
        if let Some(t) = s.doc.recs[0]
            .props
            .get("TemplateFileName")
            .filter(|t| !t.trim().is_empty() && templates.insert(t.to_ascii_lowercase()))
        {
            let file = t.rsplit(['\\', '/']).next().unwrap_or(t);
            notes.push(
                Note::warning(
                    Code::TemplateNotFound,
                    &s.key,
                    "template",
                    &format!(
                        "the sheet's template {file} isn't imported with the design: ryueda import altium {file} makes it a title block, and style title-block set --template draws it"
                    ),
                )
                .with("template", file),
            );
        }
        let unannotated: Vec<&str> = s
            .parts
            .iter()
            .filter(|p| p.designator.contains('?') || p.designator.trim().is_empty())
            .map(|p| p.designator.as_str())
            .collect();
        if !unannotated.is_empty() {
            notes.push(
                Note::warning(
                    Code::ImportIgnored,
                    &s.key,
                    "designators",
                    &format!(
                        "{} parts aren't annotated (`{}`): ryueda annotates them",
                        unannotated.len(),
                        unannotated[0]
                    ),
                )
                .with("field", "designator.unannotated")
                .with("count", unannotated.len()),
            );
        }
    }
    drawings(&mut built, &files, &translated, sheets);
    let order: Vec<String> = sheets.iter().map(|s| s.key.clone()).collect();
    names(&mut built, project, &order, &files.root, &translated, notes);
    Ok(Joined {
        files,
        built,
        join,
        scope,
        translated,
    })
}

/// Each block's drawing: its sheet on ryueda's paper nearest the
/// source's, each part where Altium draws it (its `Location`, y up from
/// the sheet's lower left as Altium's is) turned and mirrored as placed
/// (`M·R(o)`: KiCad's `matrix(90·o, Mirror::Y)`), each sheet symbol at
/// its corner; wires, labels and text never (question 1577).
fn drawings(
    built: &mut Built,
    files: &Files,
    translated: &BTreeMap<String, Translated>,
    sheets: &[SheetFile],
) {
    for s in sheets {
        let bk = if s.key == files.root {
            Key::new("block", "/")
        } else {
            Key::new("block", &s.key)
        };
        let Some(block) = built.design.blocks.get_mut(&bk) else {
            continue;
        };
        let t = &translated[&s.key];
        let (size, _) = hier::paper_of(t.sheet.paper.as_ref());
        let mut d = crate::import::model::Drawing {
            sheets: vec![(block.name.clone(), size.to_owned())],
            parts: BTreeMap::new(),
        };
        let mut r = super::units::Rounding::default();
        let ksheet = &files.sheets[&s.key];
        for (ck, unit, i) in built.placed.get(&s.key).into_iter().flatten() {
            if !block.components.contains_key(ck) {
                continue;
            }
            let uuid = &ksheet.symbols[*i].uuid;
            let Some(pi) = t.uids.iter().position(|u| u == uuid) else {
                continue;
            };
            let part = &s.parts[pi];
            let mirror = if part.mirrored {
                crate::kicad::sch::Mirror::Y
            } else {
                crate::kicad::sch::Mirror::None
            };
            d.parts.insert(
                (ck.clone(), *unit),
                crate::import::model::Drawn {
                    sheet: 0,
                    at: [
                        super::units::nm(part.at[0], &mut r),
                        super::units::nm(part.at[1], &mut r),
                    ],
                    matrix: crate::kicad::place::matrix(u16::from(part.orientation) * 90, mirror),
                },
            );
        }
        for sym in &ksheet.sheets {
            let ik = Key::new("instance", format!("{}:{}", s.key, sym.uuid));
            if block.instances.contains_key(&ik) {
                d.parts.insert(
                    (ik, None),
                    crate::import::model::Drawn {
                        sheet: 0,
                        at: sym.at,
                        matrix: [[1, 0], [0, 1]],
                    },
                );
            }
        }
        block.drawing = Some(d);
    }
}

/// Directives taken from their markers: `ClassName` puts the net in that
/// class, `DifferentialPair` on two nets `<x>_P` and `<x>_N` pairs them,
/// `Rule` is a rule ryueda's design can't hold (noted); the markers go.
fn apply_directives(
    built: &mut Built,
    translated: &BTreeMap<String, Translated>,
    notes: &mut Vec<Note>,
) {
    let mut paired: Vec<(Key, Key)> = Vec::new();
    let mut ruled: BTreeSet<(String, String)> = BTreeSet::new();
    for (file, t) in translated {
        for (uid, params) in &t.directives {
            let ck = Key::new("component", format!("{file}:{uid}"));
            for (bk, b) in built.design.blocks.iter_mut() {
                let Some(c) = b.components.remove(&ck) else {
                    continue;
                };
                if let Some(d) = &mut b.drawing {
                    d.parts.retain(|(k, _), _| *k != ck);
                }
                let Some(To::Net(k)) = c.pins.get("1").cloned() else {
                    continue;
                };
                let used = b
                    .components
                    .values()
                    .any(|c| c.pins.values().any(|t| *t == To::Net(k.clone())))
                    || b.instances
                        .values()
                        .any(|i| i.ports.values().any(|t| *t == To::Net(k.clone())));
                if !used {
                    b.nets.remove(&k);
                    continue;
                }
                for (name, value) in params {
                    if name.eq_ignore_ascii_case("ClassName") && !value.trim().is_empty() {
                        if let Some(n) = b.nets.get_mut(&k) {
                            n.class = Some(value.trim().to_owned());
                        }
                        built
                            .design
                            .classes
                            .entry(value.trim().to_owned())
                            .or_default();
                    } else if name.eq_ignore_ascii_case("DifferentialPair")
                        && value.trim().eq_ignore_ascii_case("true")
                    {
                        paired.push((bk.clone(), k.clone()));
                    } else if name.eq_ignore_ascii_case("Rule")
                        && ruled.insert((file.clone(), value.clone()))
                    {
                        notes.push(
                            Note::warning(
                                Code::ImportRuleDropped,
                                file,
                                value,
                                "a schematic rule directive: ryueda's rules are the board's",
                            )
                            .with("name", name)
                            .with("kind", "directive")
                            .with("reason", "schematic"),
                        );
                    }
                }
            }
            built.comps.remove(&ck);
        }
    }
    // Pairs: `<x>_P` with `<x>_N` in one block.
    for (bk, k) in &paired {
        let Some(b) = built.design.blocks.get(bk) else {
            continue;
        };
        let Some(name) = b.nets.get(k).map(|n| n.name.to_uppercase()) else {
            continue;
        };
        let Some(base) = name.strip_suffix("_P") else {
            continue;
        };
        let other = paired.iter().find(|(b2, k2)| {
            b2 == bk
                && b.nets
                    .get(k2)
                    .is_some_and(|n| n.name.to_uppercase() == format!("{base}_N"))
        });
        if let Some((_, nk)) = other.cloned() {
            let b = built.design.blocks.get_mut(bk).expect("held");
            if let Some(n) = b.nets.get_mut(k) {
                n.pair = Some((nk.clone(), crate::conn::Polarity::P));
            }
            if let Some(n) = b.nets.get_mut(&nk) {
                n.pair = Some((k.clone(), crate::conn::Polarity::N));
            }
        }
    }
}

/// Net names as Altium gives them (observed on the pinned projects'
/// boards): upper-cased; a net no label names is `Net<designator>_<pin>`
/// of its first pin (designators by prefix and number, then pins);
/// with `AppendSheetNumberToLocalNets`, a net a local label names takes
/// `_<n>`, its sheet's place in the project's documents; rails upper-cased
/// alike. Then 11.A's rules for names ryueda takes.
fn names(
    built: &mut Built,
    project: &Project,
    order: &[String],
    root: &str,
    translated: &BTreeMap<String, Translated>,
    notes: &mut Vec<Note>,
) {
    let upper = |n: &str| n.to_uppercase();
    // Rails.
    let rails: BTreeMap<String, String> = built
        .design
        .rails
        .iter()
        .map(|r| (r.clone(), upper(r)))
        .collect();
    built.design.rails = rails.values().cloned().collect();
    for (bk, b) in &mut built.design.blocks {
        let file = if bk.key == "/" {
            root.to_owned()
        } else {
            bk.key.clone()
        };
        let locals: BTreeSet<&str> = translated
            .get(&file)
            .map(|t| {
                t.sheet
                    .labels
                    .iter()
                    .filter(|l| l.kind == LabelKind::Local)
                    .map(|l| l.text.as_str())
                    .collect()
            })
            .unwrap_or_default();
        let sheet_no = order.iter().position(|k| *k == file).map(|i| i + 1);
        // Each net's first pin.
        let mut first: BTreeMap<Key, (String, String)> = BTreeMap::new();
        for c in b.components.values() {
            for (pin, t) in &c.pins {
                if let To::Net(k) = t {
                    let cand = (c.refdes.clone(), pin.clone());
                    let e = first.entry(k.clone()).or_insert_with(|| cand.clone());
                    if crate::kicad::names::by_designator(&cand, e) == std::cmp::Ordering::Less {
                        *e = cand;
                    }
                }
            }
        }
        for (k, n) in &mut b.nets {
            let auto = first
                .get(k)
                .is_some_and(|(r, p)| n.name == format!("N_{r}_{p}"));
            if auto {
                let (r, p) = &first[k];
                n.name = upper(&format!("Net{r}_{p}"));
                continue;
            }
            let local = locals.contains(n.name.as_str());
            n.name = upper(&n.name);
            if local
                && project.sheet_numbers
                && let Some(no) = sheet_no
            {
                n.name = format!("{}_{no}", n.name);
            }
        }
        for c in b.components.values_mut() {
            for t in c.pins.values_mut() {
                if let To::Rail(r) = t {
                    *r = upper(r);
                }
            }
        }
        for i in b.instances.values_mut() {
            for t in i.ports.values_mut() {
                if let To::Rail(r) = t {
                    *r = upper(r);
                }
            }
        }
        // A net named as a rail (a port's or entry's name, as Altium
        // keeps it apart) is renamed: ryueda's names are one namespace.
        for n in b.nets.values_mut() {
            if built.design.rails.contains(&n.name) {
                let to = format!("{}_NET", n.name);
                notes.push(
                    Note::warning(Code::ImportRenamed, &file, &n.name, "a net named as a rail")
                        .with("to", &to),
                );
                n.name = to;
            }
        }
        // A port named as a rail is renamed: ryueda's names are one
        // namespace.
        for p in b.ports.values_mut() {
            let up = upper(&p.name);
            if built.design.rails.contains(&up) {
                let to = format!("{up}_PORT");
                notes.push(
                    Note::warning(
                        Code::ImportRenamed,
                        &file,
                        &p.name,
                        "a port named as a rail",
                    )
                    .with("to", &to),
                );
                p.name = to;
            }
        }
        crate::kicad::names::unique(&file, b, notes);
    }
}

/// Designators two different parts share (titan's U1, an FPGA's units on
/// three sheets and a regulator on a fourth): Altium keeps them apart by
/// their unique IDs, where the join takes one designator as one part. The
/// units of one part are those of one library reference and part count,
/// each unit once; the first such part (sheets in order, then records)
/// keeps the designator and each other takes its prefix's next free number,
/// said (a board's designators then go over them). By (sheet, part record).
fn reused(sheets: &[SheetFile], notes: &mut Vec<Note>) -> BTreeMap<(String, usize), String> {
    let split = |t: &str| {
        let d = t.trim_end_matches(|c: char| c.is_ascii_digit());
        (d.to_owned(), t[d.len()..].parse::<u64>().ok())
    };
    // A part's units: (sheet, record, library reference, part count, unit).
    type Unit<'a> = (&'a str, usize, &'a str, u32, u32);
    let mut by: BTreeMap<&str, Vec<Unit>> = BTreeMap::new();
    let mut next: BTreeMap<String, u64> = BTreeMap::new();
    for s in sheets {
        for p in &s.parts {
            if !crate::conn::refdes_ok(&p.designator) {
                continue;
            }
            let (pre, n) = split(&p.designator);
            let n = n.unwrap_or(0);
            let e = next.entry(pre).or_insert(0);
            *e = (*e).max(n);
            by.entry(p.designator.as_str()).or_default().push((
                s.key.as_str(),
                p.index,
                p.lib_ref.as_str(),
                p.parts,
                p.part,
            ));
        }
    }
    let mut out = BTreeMap::new();
    for (des, units) in by {
        if units.len() < 2 {
            continue;
        }
        // Each unit into the first part that can take it.
        let mut parts: Vec<Vec<Unit>> = Vec::new();
        for u in units {
            let fits = |g: &Vec<Unit>| {
                g[0].2 == u.2 && g[0].3 == u.3 && u.3 > 1 && g.iter().all(|x| x.4 != u.4)
            };
            match parts.iter_mut().find(|g| fits(g)) {
                Some(g) => g.push(u),
                None => parts.push(vec![u]),
            }
        }
        for g in &parts[1..] {
            let (pre, _) = split(des);
            let n = next.entry(pre.clone()).or_insert(0);
            // A designator numbered at u64's end has no next number: the
            // part keeps its designator (and the join takes it as one).
            let Some(m) = n.checked_add(1) else {
                continue;
            };
            *n = m;
            let to = format!("{pre}{m}");
            notes.push(
                Note::warning(
                    Code::ImportRenamed,
                    g[0].0,
                    des,
                    &format!(
                        "names a different part too (on {}): this one is {to}",
                        parts[0][0].0
                    ),
                )
                .with("reason", "designator_reused")
                .with("to", &to),
            );
            for u in g {
                out.insert((u.0.to_owned(), u.1), to.clone());
            }
        }
    }
    out
}

/// A designator in a channel, by the project's
/// `ChannelDesignatorFormatString`: `$Component`, `$ComponentPrefix`,
/// `$ComponentIndex`, `$RoomName`, `$ChannelPrefix`, `$ChannelIndex`,
/// `$ChannelAlpha` (AltiumSharp `ProjectHierarchy.cs` 20–36, 1500–1521);
/// the room is the sheet symbol the channel is placed by.
pub fn channel_designator(format: &str, designator: &str, room: &str, index: usize) -> String {
    let split = |t: &str| {
        let d = t.trim_end_matches(|c: char| c.is_ascii_digit());
        (d.to_owned(), t[d.len()..].to_owned())
    };
    let (cp, ci) = split(designator);
    let (rp, ri) = split(room);
    let ri = if ri.is_empty() { index.to_string() } else { ri };
    let alpha = {
        let mut n = index.max(1);
        let mut out = Vec::new();
        while n > 0 {
            n -= 1;
            out.push(char::from(b'A' + (n % 26) as u8));
            n /= 26;
        }
        out.iter().rev().collect::<String>()
    };
    // Longest tokens first, so `$Component` doesn't eat `$ComponentIndex`.
    format
        .replace("$ComponentPrefix", &cp)
        .replace("$ComponentIndex", &ci)
        .replace("$Component", designator)
        .replace("$RoomName", room)
        .replace("$ChannelPrefix", &rp)
        .replace("$ChannelIndex", &ri)
        .replace("$ChannelAlpha", &alpha)
}

/// Each part's designator at each occurrence of a sheet placed more than
/// once (a channel): the project's channel format over its designator
/// and the sheet symbol placing it, as KiCad's instances hold them.
/// The most sheet occurrences a project may have (the corpus's most is
/// LimeSDR's 15).
const MAX_OCCURRENCES: usize = 100_000;

fn channels(files: &mut Files, project: &Project) -> Result<(), Error> {
    // Every occurrence: its file, its path (`/<root>/<symbol>…`), the
    // sheet symbol that placed it. A sheet placing itself, at any depth,
    // is `hier::build`'s `block_cycle`, refused here before its
    // occurrences multiply (a sheet placing itself twice is 2^n of them).
    let mut occ: Vec<(String, String, String)> = Vec::new();
    let root = files.root.clone();
    let mut stack = vec![(
        root.clone(),
        format!("/{}", files.sheets[&root].uuid),
        String::new(),
        vec![root.clone()],
    )];
    while let Some((file, path, room, chain)) = stack.pop() {
        if let Some(s) = files.sheets.get(&file) {
            for sh in &s.sheets {
                if chain.contains(&sh.file) {
                    return Err(Error::new(
                        Code::BlockCycle,
                        format!("{file} places {}, which places it again", sh.file),
                    )
                    .with("path", &file));
                }
                let mut c = chain.clone();
                c.push(sh.file.clone());
                stack.push((
                    sh.file.clone(),
                    format!("{path}/{}", sh.uuid),
                    sh.name.clone(),
                    c,
                ));
            }
        }
        occ.push((file, path, room));
        // Placements that multiply without a cycle (a sheet placing one
        // twice that places another twice…) are bounded too.
        if occ.len() > MAX_OCCURRENCES {
            return Err(Error::new(
                Code::ImportUnsupported,
                format!(
                    "the project's sheets occur more than {MAX_OCCURRENCES} times: ryueda imports fewer"
                ),
            )
            .with("reason", "occurrences")
            .with("count", MAX_OCCURRENCES));
        }
    }
    occ.sort();
    let mut by_file: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (f, p, r) in occ {
        by_file.entry(f).or_default().push((p, r));
    }
    for (file, occs) in by_file {
        if occs.len() < 2 {
            continue;
        }
        let Some(s) = files.sheets.get_mut(&file) else {
            continue;
        };
        for si in &mut s.symbols {
            if si.lib_name == connect::POWER {
                continue;
            }
            let des = si.property("Reference").unwrap_or("").to_owned();
            si.instances = occs
                .iter()
                .enumerate()
                .map(|(i, (path, room))| crate::kicad::sch::InstanceRef {
                    path: path.clone(),
                    reference: channel_designator(&project.channel_format, &des, room, i + 1),
                    unit: Some(si.unit),
                    value: None,
                    footprint: None,
                })
                .collect();
        }
    }
    Ok(())
}

/// A part's repeated pins (`<n>\u{1}<k>`, `connect`'s) joined to the
/// pin they repeat: their nets replaced by its net in the block, the
/// repeats gone.
/// Harness bundles as harnesses (plan 18.C, #1396): each bus port the
/// hierarchy made of a harness port's group (`NAME{A B}`) becomes a
/// harness port over a harness of its type, its leaves bound to the
/// bus's nets in order, and each instance's bus on it a harness of the
/// parent's over the same nets; a bus nothing names after is dropped.
/// The nets are the buses' own, so the netlist is what it was.
fn harnessed(d: &mut crate::import::model::Design, translated: &BTreeMap<String, Translated>) {
    use crate::harness::MemberKind;
    use crate::import::model::{Harness, HarnessMember, HarnessType};
    // The types the sheets name, first sheet first.
    let mut named: BTreeMap<String, connect::HarnessType> = BTreeMap::new();
    for t in translated.values() {
        for ty in t.harness_types.values() {
            named.entry(ty.name.clone()).or_insert_with(|| ty.clone());
        }
    }
    if named.is_empty() {
        return;
    }
    let type_key = |name: &str| Key::new("harness", format!("type:{name}"));
    // A type's leaves (`SPI.SCK`), nested types after their member's
    // name.
    fn leaves(
        named: &BTreeMap<String, connect::HarnessType>,
        name: &str,
        depth: usize,
    ) -> Vec<String> {
        let Some(t) = named.get(name) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for m in &t.members {
            if named.contains_key(m) && m != name && depth > 0 {
                out.extend(
                    leaves(named, m, depth - 1)
                        .into_iter()
                        .map(|l| format!("{m}.{l}")),
                );
            } else if let Some(ms) = crate::busname::members(m, &BTreeMap::new()) {
                out.extend(ms);
            } else {
                out.push(m.clone());
            }
        }
        out
    }
    let mut used: BTreeSet<String> = BTreeSet::new();
    // Child ports first: (block, port) → (type, each bus place's leaf).
    let mut carried: BTreeMap<(Key, Key), (Key, Vec<String>)> = BTreeMap::new();
    for (bk, b) in d.blocks.iter_mut() {
        let Some(t) = translated.get(&bk.key) else {
            continue;
        };
        let ports: Vec<(Key, String, Key)> = b
            .ports
            .iter()
            .filter_map(|(pk, p)| {
                let bus = p.bus.as_ref().filter(|k| k.kind == "bus")?;
                Some((pk.clone(), p.name.clone(), bus.clone()))
            })
            .collect();
        for (pk, text, bus) in ports {
            let Some(ty) = t.harness_types.get(&text) else {
                continue;
            };
            let all: BTreeSet<String> = leaves(&named, &ty.name, crate::harness::MAX_DEPTH)
                .into_iter()
                .collect();
            let Some(nets) = b.buses.get(&bus).map(|x| x.nets.clone()) else {
                continue;
            };
            // Each bus place's leaf, by its net's name (`SPI.SCK`, the
            // group's member, or `SCK`).
            let base = format!("{}.", crate::busname::base(&text).to_uppercase());
            let ls: Vec<String> = nets
                .iter()
                .filter_map(|n| {
                    let name = b.nets.get(n)?.name.to_uppercase();
                    let leaf = name.strip_prefix(&base).unwrap_or(&name).to_owned();
                    all.contains(&leaf).then_some(leaf)
                })
                .collect();
            if ls.len() != nets.len() || ls.iter().collect::<BTreeSet<_>>().len() != ls.len() {
                continue;
            }
            used.insert(ty.name.clone());
            let hk = Key::new("harness", format!("{}:harness_port:{text}", bk.key));
            b.harnesses.insert(
                hk.clone(),
                Harness {
                    name: unique(&ty.name, b.harnesses.values().map(|h| h.name.as_str())),
                    ty: type_key(&ty.name),
                    bind: ls.iter().cloned().zip(nets).collect(),
                },
            );
            if let Some(p) = b.ports.get_mut(&pk) {
                p.bus = Some(hk);
            }
            carried.insert((bk.clone(), pk), (type_key(&ty.name), ls));
        }
    }
    // Then each instance's bus on one: the parent's harness over the
    // bus's nets, one per type and nets.
    for (bk, b) in d.blocks.iter_mut() {
        let mut changes: Vec<(Key, Key, Key, BTreeMap<String, Key>)> = Vec::new();
        for (ik, i) in &b.instances {
            for (pk, to) in &i.ports {
                let (To::Bus(pbus), Some((ty, ls))) =
                    (to, carried.get(&(i.of.clone(), pk.clone())))
                else {
                    continue;
                };
                let Some(nets) = b.buses.get(pbus).map(|x| &x.nets) else {
                    continue;
                };
                if nets.len() != ls.len() {
                    continue;
                }
                let bind: BTreeMap<String, Key> = ls.iter().cloned().zip(nets.clone()).collect();
                changes.push((ik.clone(), pk.clone(), ty.clone(), bind));
            }
        }
        for (ik, pk, ty, bind) in changes {
            let found = b
                .harnesses
                .iter()
                .find(|(_, h)| h.ty == ty && h.bind == bind)
                .map(|(k, _)| k.clone());
            let hk = match found {
                Some(k) => k,
                None => {
                    let k = Key::new("harness", format!("{}:{}:{}", bk.key, ik.key, pk.key));
                    let base = ty.key.strip_prefix("type:").unwrap_or(&ty.key).to_owned();
                    let name = unique(&base, b.harnesses.values().map(|h| h.name.as_str()));
                    b.harnesses.insert(k.clone(), Harness { name, ty, bind });
                    k
                }
            };
            if let Some(i) = b.instances.get_mut(&ik) {
                i.ports.insert(pk, To::Harness(hk));
            }
        }
        // Buses nothing names now.
        let named_buses: BTreeSet<Key> = b
            .ports
            .values()
            .filter_map(|p| p.bus.clone())
            .chain(b.instances.values().flat_map(|i| {
                i.ports.values().filter_map(|t| match t {
                    To::Bus(k) => Some(k.clone()),
                    _ => None,
                })
            }))
            .collect();
        // A stand-in: a bus over exactly a harness's nets (the port's, the
        // bundle's group label's, an instance's).
        let sets: Vec<BTreeSet<&Key>> = b
            .harnesses
            .values()
            .map(|h| h.bind.values().collect())
            .collect();
        b.buses.retain(|k, x| {
            named_buses.contains(k) || !sets.iter().any(|s| *s == x.nets.iter().collect())
        });
    }
    // The types used, and the types they nest.
    let mut todo: Vec<String> = used.iter().cloned().collect();
    while let Some(n) = todo.pop() {
        let Some(t) = named.get(&n) else { continue };
        let members = t
            .members
            .iter()
            .map(|m| {
                let nested = named.contains_key(m) && *m != n;
                if nested && used.insert(m.clone()) {
                    todo.push(m.clone());
                }
                HarnessMember {
                    name: m.clone(),
                    kind: if nested {
                        MemberKind::Harness
                    } else if crate::busname::members(m, &BTreeMap::new()).is_some() {
                        MemberKind::Bus
                    } else {
                        MemberKind::Net
                    },
                    of: nested.then(|| type_key(m)),
                }
            })
            .collect();
        d.harnesses.insert(
            type_key(&n),
            HarnessType {
                name: n.clone(),
                members,
            },
        );
    }
}

/// `base`, else `base_2`, `base_3`… : the first not in `taken`.
fn unique<'a>(base: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while taken.clone().any(|t| t == name) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

fn stack(built: &mut Built) {
    for b in built.design.blocks.values_mut() {
        let mut merges: Vec<(To, To)> = Vec::new();
        for c in b.components.values_mut() {
            let extra: Vec<String> = c
                .pins
                .keys()
                .filter(|k| k.contains('\u{1}'))
                .cloned()
                .collect();
            for e in extra {
                let t = c.pins.remove(&e).expect("listed");
                let base = e.split('\u{1}').next().unwrap_or(&e).to_owned();
                match c.pins.get(&base) {
                    Some(keep) if *keep != t => merges.push((keep.clone(), t)),
                    Some(_) => {}
                    None => {
                        c.pins.insert(base, t);
                    }
                }
            }
        }
        for (keep, gone) in merges {
            // A rail wins over a net.
            let (keep, gone) = if matches!(gone, To::Rail(_)) && !matches!(keep, To::Rail(_)) {
                (gone, keep)
            } else {
                (keep, gone)
            };
            if keep == gone {
                continue;
            }
            for c in b.components.values_mut() {
                for t in c.pins.values_mut() {
                    if *t == gone {
                        *t = keep.clone();
                    }
                }
            }
            for i in b.instances.values_mut() {
                for t in i.ports.values_mut() {
                    if *t == gone {
                        *t = keep.clone();
                    }
                }
            }
            if let To::Net(k) = gone {
                b.nets.remove(&k);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::altium::prjpcb;
    use crate::altium::sch::{parts, read, tests::schdoc};

    fn r(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }

    pub fn sheet_file(key: &str, recs: &[&str]) -> SheetFile {
        let doc = read(&schdoc(recs, None)).unwrap();
        let parts = parts(&doc);
        SheetFile {
            key: key.to_owned(),
            doc,
            parts,
        }
    }

    pub fn project(mode: u8) -> Project {
        prjpcb::read(
            std::path::Path::new("p.PrjPcb"),
            format!("[Design]\nHierarchyMode={mode}\n").as_bytes(),
        )
        .unwrap()
    }

    /// A resistor `des` whose pins' tips are at (x, 0) and (x + 20, 0),
    /// with a net label `label` on a wire from pin 1's tip.
    pub fn resistor(i: usize, des: &str, x: i64, label: &str) -> Vec<String> {
        vec![
            format!(
                "|RECORD=1|LibReference=R|UniqueID={des}U|PartCount=2|CurrentPartId=1|Location.X={x}"
            ),
            format!(
                "|RECORD=2|OwnerIndex={i}|Location.X={}|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1",
                x + 10
            ),
            format!(
                "|RECORD=2|OwnerIndex={i}|Location.X={}|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=2",
                x + 10
            ),
            format!("|RECORD=34|OwnerIndex={i}|Text={des}"),
            format!("|RECORD=27|LocationCount=2|X1={x}|Y1=0|X2={x}|Y2=-30"),
            format!("|RECORD=25|Location.X={x}|Location.Y=-30|Text={label}"),
        ]
    }

    fn net_of(j: &Joined, block: &str, des: &str, pin: &str) -> To {
        let b = &j.built.design.blocks[&Key::new("block", block)];
        b.components
            .values()
            .find(|c| c.refdes == des)
            .unwrap_or_else(|| panic!("{des} in {block}"))
            .pins[pin]
            .clone()
    }

    fn two_children(mode: u8) -> Joined {
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
            "|RECORD=15|Location.X=200|Location.Y=500|XSize=50|YSize=50|UniqueID=S2".into(),
            "|RECORD=33|OwnerIndex=3|Text=b.SchDoc".into(),
        ];
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        a.push("|RECORD=17|Location.X=20|Location.Y=0|Text=+3V3".into());
        let mut b = vec!["|RECORD=31".to_owned()];
        b.extend(resistor(1, "R2", 0, "A"));
        b.push("|RECORD=17|Location.X=20|Location.Y=0|Text=+3V3".into());
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("sch/a.SchDoc", &r(&a)),
            sheet_file("sch/b.SchDoc", &r(&b)),
        ];
        join("p", &project(mode), &sheets, &mut Vec::new()).unwrap()
    }

    /// A top sheet placing `a.SchDoc`, with sheet entries or not; the
    /// child with a port or not.
    fn automatic(entries: bool, port: bool) -> Joined {
        let mut top = vec![
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        if entries {
            top.push("|RECORD=16|OwnerIndex=1|Name=A|DistanceFromTop=1".into());
        }
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        if port {
            a.push("|RECORD=18|Location.X=200|Location.Y=0|Width=50|Name=A|IOType=2".into());
        }
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("a.SchDoc", &r(&a)),
        ];
        join("p", &project(0), &sheets, &mut Vec::new()).unwrap()
    }

    #[test]
    fn automatic_resolves_by_the_top_sheets_entries_then_ports() {
        for (entries, port, join, because) in [
            (
                true,
                true,
                Join::Hierarchical,
                "sheet entries under the top sheet",
            ),
            (false, true, Join::Flat, "ports, no sheet entries"),
            (false, false, Join::Global, "no ports or sheet entries"),
        ] {
            let j = automatic(entries, port);
            assert_eq!(j.join, join, "{entries} {port}");
            assert_eq!(j.scope.mode, "automatic");
            assert_eq!(j.scope.resolved, join.word());
            assert_eq!(j.scope.because, because);
        }
        let j = two_children(2);
        assert_eq!(
            (
                j.scope.mode.as_str(),
                j.scope.resolved.as_str(),
                j.scope.because.as_str()
            ),
            ("hierarchical", "hierarchical", "the project file says so")
        );
    }

    /// mems-instrumentation's shape: the top places a sheet without
    /// sheet entries, and that sheet places the child with them.
    #[test]
    fn entries_below_the_top_sheet_make_it_hierarchical() {
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=mid.SchDoc".into(),
        ];
        let mid = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S2".into(),
            "|RECORD=16|OwnerIndex=1|Name=A|DistanceFromTop=1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        a.push("|RECORD=18|Location.X=200|Location.Y=0|Width=50|Name=A|IOType=2".into());
        let sheets = vec![
            sheet_file("a.SchDoc", &r(&a)),
            sheet_file("mid.SchDoc", &r(&mid)),
            sheet_file("top.SchDoc", &r(&top)),
        ];
        let mut notes = Vec::new();
        let j = join("p", &project(0), &sheets, &mut notes).unwrap();
        assert_eq!(j.join, Join::Hierarchical);
        assert_eq!(j.scope.because, "sheet entries under the top sheet");
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.code != Code::ImportScopeAmbiguous)
        );
    }

    #[test]
    fn two_tops_that_resolve_differently_are_noted() {
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=16|OwnerIndex=1|Name=A|DistanceFromTop=1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        let mut b = vec!["|RECORD=31".to_owned()];
        b.extend(resistor(1, "R2", 0, "B"));
        b.push("|RECORD=18|Location.X=200|Location.Y=0|Width=50|Name=B|IOType=2".into());
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("a.SchDoc", &r(&a)),
            sheet_file("other.SchDoc", &r(&b)),
        ];
        let mut notes = Vec::new();
        let j = join("p", &project(0), &sheets, &mut notes).unwrap();
        assert_eq!(
            j.join,
            Join::Hierarchical,
            "the project's first top decides"
        );
        let n = notes
            .iter()
            .find(|n| n.0.error.code == Code::ImportScopeAmbiguous)
            .expect("noted");
        assert_eq!(
            n.0.error.details["tops"],
            serde_json::json!(["top.SchDoc", "other.SchDoc"])
        );
        assert_eq!(n.0.error.details["resolved"], "hierarchical");
    }

    #[test]
    fn hostile_repeats_and_designators_neither_overflow_nor_panic() {
        // A Repeat over all of i64: refused, as more than 1,000 channels.
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=32|OwnerIndex=1|Text=Repeat(C,-9223372036854775808,9223372036854775807)"
                .into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        let a = vec!["|RECORD=31".to_owned()];
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("a.SchDoc", &r(&a)),
        ];
        let e = join("p", &project(2), &sheets, &mut Vec::new())
            .err()
            .unwrap();
        assert_eq!(e.code, Code::ImportUnsupported, "{e:?}");
        // A designator at u64's end reused across two sheets: no next
        // number, no panic.
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
            "|RECORD=15|Location.X=200|Location.Y=500|XSize=50|YSize=50|UniqueID=S2".into(),
            "|RECORD=33|OwnerIndex=3|Text=b.SchDoc".into(),
        ];
        let big = "R18446744073709551615";
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, big, 0, "A"));
        let mut b = vec!["|RECORD=31".to_owned()];
        b.extend(resistor(1, big, 0, "B"));
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("sch/a.SchDoc", &r(&a)),
            sheet_file("sch/b.SchDoc", &r(&b)),
        ];
        let _ = join("p", &project(2), &sheets, &mut Vec::new());
    }

    #[test]
    fn a_sheet_placing_itself_is_a_block_cycle() {
        // Placed twice by itself, it would occur 2^n times before
        // `hier::build`'s check: refused as that check refuses it.
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        let a = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=A1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
            "|RECORD=15|Location.X=200|Location.Y=500|XSize=50|YSize=50|UniqueID=A2".into(),
            "|RECORD=33|OwnerIndex=3|Text=a.SchDoc".into(),
        ];
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("a.SchDoc", &r(&a)),
        ];
        let e = join("p", &project(2), &sheets, &mut Vec::new())
            .err()
            .unwrap();
        assert_eq!(e.code, Code::BlockCycle, "{e:?}");
        // A Repeat of itself likewise.
        let a = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=A1".into(),
            "|RECORD=32|OwnerIndex=1|Text=Repeat(C,1,4)".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
        ];
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("a.SchDoc", &r(&a)),
        ];
        let e = join("p", &project(2), &sheets, &mut Vec::new())
            .err()
            .unwrap();
        assert_eq!(e.code, Code::BlockCycle, "{e:?}");
    }

    #[test]
    fn labels_are_local_under_a_hierarchical_scope_and_power_global_always() {
        let j = two_children(2);
        assert_eq!(j.join, Join::Hierarchical);
        let a = net_of(&j, "sch/a.SchDoc", "R1", "1");
        let b = net_of(&j, "sch/b.SchDoc", "R2", "1");
        assert!(matches!(a, To::Net(_)), "{a:?}");
        assert!(matches!(b, To::Net(_)), "{b:?}");
        assert_eq!(
            net_of(&j, "sch/a.SchDoc", "R1", "2"),
            To::Rail("+3V3".into())
        );
        assert_eq!(
            net_of(&j, "sch/b.SchDoc", "R2", "2"),
            To::Rail("+3V3".into())
        );
        let j = two_children(3);
        assert_eq!(j.join, Join::Global);
        let a = net_of(&j, "sch/a.SchDoc", "R1", "1");
        let b = net_of(&j, "sch/b.SchDoc", "R2", "1");
        // Global labels are carried: each block's port of the one net.
        assert!(matches!(a, To::Port(_)), "{a:?}");
        assert!(matches!(b, To::Port(_)), "{b:?}");
        let root = &j.built.design.blocks[&Key::new("block", "/")];
        let tos: BTreeSet<&To> = root
            .instances
            .values()
            .flat_map(|i| i.ports.values())
            .collect();
        assert_eq!(tos.len(), 1, "both carried to one root net: {tos:?}");
    }

    #[test]
    fn automatic_is_global_with_no_sheet_symbol_or_port_and_flat_sheets_hang_under_a_root() {
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        let mut b = vec!["|RECORD=31".to_owned()];
        b.extend(resistor(1, "R2", 0, "A"));
        let sheets = vec![
            sheet_file("a.SchDoc", &r(&a)),
            sheet_file("b.SchDoc", &r(&b)),
        ];
        let j = join("p", &project(0), &sheets, &mut Vec::new()).unwrap();
        assert_eq!(j.join, Join::Global);
        assert_eq!(j.files.root, "p.PrjPcb");
        assert_eq!(
            j.built.design.blocks[&Key::new("block", "/")]
                .instances
                .len(),
            2
        );
    }

    #[test]
    fn repeat_makes_channels_and_repeated_entries_each_their_net() {
        assert_eq!(repeat("Repeat(CH, 3, 1)"), Some(("CH".into(), 1, 3)));
        assert_eq!(repeat("REPEAT(x,1,2)"), Some(("x".into(), 1, 2)));
        assert_eq!(repeat("CH1"), None);
        let top = [
            "|RECORD=31",
            "|RECORD=15|Location.X=0|Location.Y=100|XSize=50|YSize=50|UniqueID=S1",
            "|RECORD=32|OwnerIndex=1|Text=Repeat(CH,1,3)",
            "|RECORD=33|OwnerIndex=1|Text=chan.SchDoc",
            "|RECORD=16|OwnerIndex=1|Name=Repeat(IN)|DistanceFromTop=1",
            "|RECORD=16|OwnerIndex=1|Name=GNDX|DistanceFromTop=2",
        ];
        let chan = [
            "|RECORD=31",
            "|RECORD=1|LibReference=R|UniqueID=RU|PartCount=2|CurrentPartId=1",
            "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1",
            "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=2",
            "|RECORD=34|OwnerIndex=1|Text=R1",
            "|RECORD=18|Location.X=-50|Location.Y=0|Width=50|Name=IN",
            "|RECORD=18|Location.X=20|Location.Y=0|Width=50|Name=GNDX",
        ];
        let sheets = vec![
            sheet_file("top.SchDoc", &top),
            sheet_file("chan.SchDoc", &chan),
        ];
        let j = join("p", &project(2), &sheets, &mut Vec::new()).unwrap();
        let root = &j.built.design.blocks[&Key::new("block", "/")];
        assert_eq!(root.instances.len(), 3);
        let mut ins: Vec<To> = Vec::new();
        let mut gnds: BTreeSet<To> = BTreeSet::new();
        for i in root.instances.values() {
            for (pk, t) in &i.ports {
                if pk.key.ends_with("IN") {
                    ins.push(t.clone());
                } else {
                    gnds.insert(t.clone());
                }
            }
        }
        ins.sort();
        ins.dedup();
        assert_eq!(ins.len(), 3, "each channel's IN its own net: {ins:?}");
        let names: BTreeSet<&str> = root.nets.values().map(|n| n.name.as_str()).collect();
        for n in ["IN1", "IN2", "IN3"] {
            assert!(names.contains(n), "{names:?}");
        }
        let _ = gnds;
        let chan = &j.built.design.blocks[&Key::new("block", "chan.SchDoc")];
        let mut refs: BTreeSet<String> =
            chan.components.values().map(|c| c.refdes.clone()).collect();
        for i in root.instances.values() {
            refs.extend(i.overrides.values().cloned());
        }
        assert_eq!(
            refs,
            ["R1_CH1", "R1_CH2", "R1_CH3"].map(str::to_owned).into(),
            "channel designators"
        );
    }

    /// The root's net an instance's port meets, by the port's name.
    fn carried(j: &Joined, inst: &str, port: &str) -> To {
        let root = &j.built.design.blocks[&Key::new("block", "/")];
        let i = root
            .instances
            .iter()
            .find(|(k, _)| k.key.ends_with(inst))
            .map(|(_, i)| i)
            .unwrap_or_else(|| panic!("{inst}: {:?}", root.instances.keys()));
        i.ports
            .iter()
            .find(|(k, _)| k.key.ends_with(port))
            .map(|(_, t)| t.clone())
            .unwrap_or_else(|| panic!("{port}: {:?}", i.ports.keys()))
    }

    #[test]
    fn a_bus_port_carries_its_members_to_the_parents_labels() {
        // Child: R1.1's tip at (0,0) on a wire labelled D0; a port D[0..1]
        // on a bus. Parent: entry D[0..1] on a bus labelled D[0..1]; R5.1
        // on a wire labelled D0.
        let mut child = vec!["|RECORD=31".to_owned()];
        child.extend(resistor(1, "R1", 0, "D0"));
        child.push("|RECORD=26|LocationCount=2|X1=-100|Y1=-30|X2=-100|Y2=100".into());
        child.push("|RECORD=18|Location.X=-150|Location.Y=100|Width=50|Name=D[0..1]".into());
        let mut top = vec![
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=500|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=child.SchDoc".into(),
            "|RECORD=16|OwnerIndex=1|Name=D[0..1]|DistanceFromTop=1".into(),
            "|RECORD=26|LocationCount=2|X1=500|Y1=490|X2=400|Y2=490".into(),
            "|RECORD=25|Location.X=450|Location.Y=490|Text=D[0..1]".into(),
        ];
        top.extend(resistor(top.len(), "R5", 100, "D0"));
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("child.SchDoc", &r(&child)),
        ];
        let j = join("p", &project(2), &sheets, &mut Vec::new()).unwrap();
        let inner = net_of(&j, "child.SchDoc", "R1", "1");
        let outer = net_of(&j, "/", "R5", "1");
        // Plan 18.C: the port is one bus port over the child's member
        // nets, carried to a bus of the parent's in the same order.
        let To::Net(nk) = &inner else {
            panic!("the child's D0 is a member net: {inner:?}")
        };
        let child = &j.built.design.blocks[&Key::new("block", "child.SchDoc")];
        let (pk, port) = child
            .ports
            .iter()
            .find(|(_, p)| p.bus.is_some())
            .expect("a bus port");
        let j0 = child.buses[port.bus.as_ref().unwrap()]
            .nets
            .iter()
            .position(|n| n == nk)
            .expect("D0 is a member");
        let To::Bus(pb) = carried(&j, "S1", pk.key.rsplit(':').next().unwrap()) else {
            panic!("carried to a bus")
        };
        let root = &j.built.design.blocks[&Key::new("block", "/")];
        assert_eq!(To::Net(root.buses[&pb].nets[j0].clone()), outer);
    }

    /// A child's harness port SPI to a connector of entries SCK (right)
    /// and MOSI (left) wired to R1 and R2; the top's harness sheet entry SPI to a
    /// connector of the same entries wired to R5 and R6. With `file`,
    /// the child's connector is gone and the type comes from a
    /// `.Harness` file's line instead.
    fn harnessed_pair(file: bool) -> Joined {
        let mut child = vec![
            "|RECORD=31".to_owned(),
            "|RECORD=18|Location.X=0|Location.Y=100|Width=50|Name=SPI|HarnessType=SPI".into(),
            "|RECORD=27|LocationCount=2|X1=120|Y1=130|X2=120|Y2=0".into(),
            "|RECORD=27|LocationCount=3|X1=80|Y1=110|X2=60|Y2=110|X3=60|Y3=0".into(),
        ];
        child.extend(resistor(child.len(), "R1", 120, "A"));
        child.extend(resistor(child.len(), "R2", 60, "B"));
        let connector = |x: i64, y: i64, side: u8| {
            [
                "|RECORD=218|LocationCount=2|X1=50|Y1=100|X2=80|Y2=100".replace("Y1=100|X2=80|Y2=100", &format!("Y1={}|X2={x}|Y2={}", y - 50, y - 50)),
                format!("|RECORD=215|Location.X={x}|Location.Y={y}|XSize=40|YSize=100|PrimaryConnectionPosition=50"),
                "|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name=SCK|Side=1|DistanceFromTop=2".into(),
                format!("|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name=MOSI|Side={side}|DistanceFromTop=4"),
            ]
        };
        let mut c_extra = connector(80, 150, 0).to_vec();
        if file {
            // No connector: the port's harness runs to nothing but the
            // type is known, so its members are the file's.
            c_extra.truncate(1);
        }
        let c_extra = r(&c_extra);
        let cdoc = read(&schdoc(&r(&child), Some(&c_extra))).unwrap();
        let mut top = vec![
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=child.SchDoc".into(),
            "|RECORD=16|OwnerIndex=1|Name=SPI|Side=1|DistanceFromTop=1|HarnessType=SPI".into(),
            "|RECORD=27|LocationCount=3|X1=140|Y1=520|X2=300|Y2=520|X3=300|Y3=0".into(),
            "|RECORD=27|LocationCount=3|X1=140|Y1=500|X2=400|Y2=500|X3=400|Y3=0".into(),
        ];
        top.extend(resistor(top.len(), "R5", 300, "C"));
        top.extend(resistor(top.len(), "R6", 400, "D"));
        let mut t_extra = connector(100, 540, 1).to_vec();
        t_extra[0] = "|RECORD=218|LocationCount=2|X1=50|Y1=490|X2=100|Y2=490".into();
        let t_extra = r(&t_extra);
        let tdoc = read(&schdoc(&r(&top), Some(&t_extra))).unwrap();
        let sheets = vec![
            SheetFile {
                key: "top.SchDoc".into(),
                parts: parts(&tdoc),
                doc: tdoc,
            },
            SheetFile {
                key: "child.SchDoc".into(),
                parts: parts(&cdoc),
                doc: cdoc,
            },
        ];
        let mut p = project(2);
        if file {
            let (defs, _) = super::super::harness_file::read("SPI=SCK,MOSI\r\n");
            p.harnesses = defs
                .into_iter()
                .map(|d| (d.name.to_uppercase(), d))
                .collect();
        }
        join("p", &p, &sheets, &mut Vec::new()).unwrap()
    }

    #[test]
    fn harness_ports_import_as_harnesses() {
        let j = harnessed_pair(false);
        let d = &j.built.design;
        let ty = &d.harnesses[&Key::new("harness", "type:SPI")];
        let names: Vec<&str> = ty.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["SCK", "MOSI"]);
        let child = &d.blocks[&Key::new("block", "child.SchDoc")];
        let root = &d.blocks[&Key::new("block", "/")];
        for b in [child, root] {
            assert_eq!(b.harnesses.len(), 1, "{:?}", b.harnesses);
            assert!(
                b.buses.values().all(|x| x.name != "SPI"),
                "no stand-in bus: {:?}",
                b.buses
            );
        }
        let port = child
            .ports
            .values()
            .find(|p| p.bus.is_some())
            .expect("a harness port");
        assert_eq!(port.bus.as_ref().unwrap().kind, "harness");
        let (ch, rh) = (
            child.harnesses.values().next().unwrap(),
            root.harnesses.values().next().unwrap(),
        );
        for (leaf, cdes, rdes) in [("SCK", "R1", "R5"), ("MOSI", "R2", "R6")] {
            assert_eq!(
                To::Net(ch.bind[leaf].clone()),
                net_of(&j, "child.SchDoc", cdes, "1")
            );
            assert_eq!(To::Net(rh.bind[leaf].clone()), net_of(&j, "/", rdes, "1"));
        }
        let To::Harness(h) = carried(&j, "S1", "MOSI}") else {
            panic!("carried to a harness")
        };
        assert!(root.harnesses.contains_key(&h));
    }

    #[test]
    fn a_harness_file_gives_a_bare_ports_members() {
        let j = harnessed_pair(true);
        let d = &j.built.design;
        let child = &d.blocks[&Key::new("block", "child.SchDoc")];
        let port = child
            .ports
            .values()
            .find(|p| p.bus.is_some())
            .expect("a harness port");
        assert!(port.name.starts_with("SPI{"), "{}", port.name);
        assert_eq!(port.bus.as_ref().unwrap().kind, "harness");
        assert!(d.harnesses.contains_key(&Key::new("harness", "type:SPI")));
    }

    #[test]
    fn harnesses_join_their_entries_of_one_name_across_sheets() {
        // Each child: a harness port EXP (0,100)–(50,100), a signal
        // harness to a connector's bundle point (80,100), its entry SCL at
        // (120,130) wired to R's pin 1 tip at (120,0).
        let child = |des: &str| {
            let mut v = vec![
                "|RECORD=31".to_owned(),
                "|RECORD=18|Location.X=0|Location.Y=100|Width=50|Name=EXP|HarnessType=X".into(),
                "|RECORD=27|LocationCount=2|X1=120|Y1=130|X2=120|Y2=0".into(),
            ];
            v.extend(resistor(v.len(), des, 120, "UNUSED"));
            v
        };
        let additional = [
            "|RECORD=218|LocationCount=2|X1=50|Y1=100|X2=80|Y2=100",
            "|RECORD=215|Location.X=80|Location.Y=150|XSize=40|YSize=100|PrimaryConnectionPosition=50",
            "|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name=SCL|Side=1|DistanceFromTop=2",
        ];
        let with_extra = |recs: &[String]| {
            let refs = r(recs);
            let doc = read(&schdoc(&refs, Some(&additional))).unwrap();
            let parts = parts(&doc);
            (doc, parts)
        };
        let (da, pa) = with_extra(&child("R1"));
        let (db, pb) = with_extra(&child("R2"));
        let top = [
            "|RECORD=31",
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=SA",
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc",
            "|RECORD=16|OwnerIndex=1|Name=EXP|Side=1|DistanceFromTop=1|HarnessType=X",
            "|RECORD=15|Location.X=200|Location.Y=500|XSize=50|YSize=50|UniqueID=SB",
            "|RECORD=33|OwnerIndex=4|Text=b.SchDoc",
            "|RECORD=16|OwnerIndex=4|Name=EXP|DistanceFromTop=1|HarnessType=X",
        ];
        let topdoc = read(&schdoc(
            &top,
            Some(&["|RECORD=218|LocationCount=2|X1=50|Y1=490|X2=200|Y2=490"]),
        ))
        .unwrap();
        let sheets = vec![
            SheetFile {
                key: "top.SchDoc".into(),
                parts: parts(&topdoc),
                doc: topdoc,
            },
            SheetFile {
                key: "a.SchDoc".into(),
                doc: da,
                parts: pa,
            },
            SheetFile {
                key: "b.SchDoc".into(),
                doc: db,
                parts: pb,
            },
        ];
        let j = join("p", &project(2), &sheets, &mut Vec::new()).unwrap();
        let a = net_of(&j, "a.SchDoc", "R1", "1");
        let b = net_of(&j, "b.SchDoc", "R2", "1");
        let (To::Port(ka), To::Port(kb)) = (&a, &b) else {
            panic!("harness members are ports: {a:?} {b:?}")
        };
        let name = |k: &Key| k.key.rsplit(':').next().unwrap().to_owned();
        assert_eq!(carried(&j, "SA", &name(ka)), carried(&j, "SB", &name(kb)));
    }

    #[test]
    fn nets_are_named_as_altium_names_them() {
        // R10.2 and R9.1 joined by a wire with no label; R1.1 on a label
        // `clk`; R3.2 on a power port `Vcc`.
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "clk"));
        let mut more = vec![
            "|RECORD=1|LibReference=R|UniqueID=X10|PartCount=2|CurrentPartId=1".to_owned(),
            "|RECORD=2|OwnerIndex=7|Location.X=310|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=2".into(),
            "|RECORD=34|OwnerIndex=7|Text=R10".into(),
            "|RECORD=1|LibReference=R|UniqueID=X9|PartCount=2|CurrentPartId=1".into(),
            "|RECORD=2|OwnerIndex=10|Location.X=390|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=1".into(),
            "|RECORD=34|OwnerIndex=10|Text=R9".into(),
            "|RECORD=27|LocationCount=2|X1=300|Y1=0|X2=400|Y2=0".into(),
            "|RECORD=17|Location.X=20|Location.Y=0|Text=Vcc".into(),
        ];
        a.append(&mut more);
        let sheets = vec![
            sheet_file("x.SchDoc", &r(&a)),
            sheet_file("a.SchDoc", &r(&a)),
        ];
        let j = join("p", &project(3), &sheets[1..], &mut Vec::new()).unwrap();
        let b = &j.built.design.blocks[&Key::new("block", "/")];
        let names: BTreeSet<&str> = b.nets.values().map(|n| n.name.as_str()).collect();
        assert!(names.contains("CLK"), "{names:?}");
        assert!(names.contains("NETR9_1"), "{names:?}");
        assert!(j.built.design.rails.contains("VCC"));
        assert_eq!(net_of(&j, "/", "R1", "2"), To::Rail("VCC".into()));
        let mut p = project(2);
        p.sheet_numbers = true;
        // Two top sheets, labels local: the second sheet's net is `_2`.
        let j = join("p", &p, &sheets, &mut Vec::new()).unwrap();
        let b = &j.built.design.blocks[&Key::new("block", "a.SchDoc")];
        let names: BTreeSet<&str> = b.nets.values().map(|n| n.name.as_str()).collect();
        assert!(names.contains("CLK_2"), "{names:?}");
    }

    #[test]
    fn directives_put_nets_in_classes_and_pairs() {
        // Two resistors' pin-1 wires labelled USB_P and USB_N; a parameter
        // set ClassName=50R on USB_P's wire; a blanket over both wires with
        // a parameter set on its edge, DifferentialPair=True; a Rule.
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "USB_P"));
        a.extend(resistor(7, "R2", 100, "USB_N"));
        a.push("|RECORD=43|Location.X=0|Location.Y=-10".into());
        a.push("|RECORD=41|OwnerIndex=13|Name=ClassName|Text=50R".into());
        a.push("|RECORD=43|Location.X=-20|Location.Y=-5".into());
        a.push("|RECORD=41|OwnerIndex=15|Name=DifferentialPair|Text=True".into());
        a.push("|RECORD=41|OwnerIndex=15|Name=Rule|Text=Width{}MinWidth=10mil".into());
        let refs = r(&a);
        let doc = read(&schdoc(
            &refs,
            Some(&[
                "|RECORD=225|LocationCount=4|X1=-20|Y1=-25|X2=150|Y2=-25|X3=150|Y3=-5|X4=-20|Y4=-5",
            ]),
        ))
        .unwrap();
        let ps = parts(&doc);
        let mut notes = Vec::new();
        let j = join(
            "p",
            &project(2),
            &[SheetFile {
                key: "a.SchDoc".into(),
                doc,
                parts: ps,
            }],
            &mut notes,
        )
        .unwrap();
        let b = &j.built.design.blocks[&Key::new("block", "/")];
        assert!(b.components.values().all(|c| !c.refdes.starts_with('#')));
        let net = |n: &str| {
            b.nets
                .values()
                .find(|x| x.name == n)
                .unwrap_or_else(|| panic!("{n}"))
        };
        assert_eq!(net("USB_P").class.as_deref(), Some("50R"));
        assert_eq!(net("USB_N").class, None);
        assert_eq!(
            net("USB_P").pair.as_ref().map(|p| p.1),
            Some(crate::conn::Polarity::P)
        );
        assert_eq!(
            net("USB_N").pair.as_ref().map(|p| p.1),
            Some(crate::conn::Polarity::N)
        );
        assert!(j.built.design.classes.contains_key("50R"));
        assert_eq!(
            notes
                .iter()
                .filter(|n| n.0.error.code == Code::ImportRuleDropped)
                .count(),
            1
        );
    }

    #[test]
    fn a_sheets_parts_are_drawn_where_altium_draws_them() {
        let a = [
            "|RECORD=31|SheetStyle=1",
            "|RECORD=1|LibReference=R|UniqueID=RU|PartCount=2|CurrentPartId=1|Location.X=100|Location.Y=200|Orientation=1|IsMirrored=T",
            "|RECORD=2|OwnerIndex=1|Location.X=100|Location.Y=210|PinLength=10|PinConglomerate=1|Designator=1",
            "|RECORD=34|OwnerIndex=1|Text=R1",
        ];
        let j = join(
            "p",
            &project(3),
            &[sheet_file("a.SchDoc", &a)],
            &mut Vec::new(),
        )
        .unwrap();
        let b = &j.built.design.blocks[&Key::new("block", "/")];
        let d = b.drawing.as_ref().unwrap();
        assert_eq!(d.sheets[0].1, "a3");
        let (_, drawn) = d.parts.iter().next().unwrap();
        assert_eq!(drawn.at, [25_400_000, 50_800_000]);
        assert_eq!(
            drawn.matrix,
            crate::kicad::place::matrix(90, crate::kicad::sch::Mirror::Y)
        );
    }

    #[test]
    fn a_designator_two_parts_share_is_two_parts() {
        // Titan: U1 an FPGA's units on several sheets and a regulator on
        // another; here R1 twice, each its unit 1, so two parts.
        let top = [
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=a.SchDoc".into(),
            "|RECORD=15|Location.X=200|Location.Y=500|XSize=50|YSize=50|UniqueID=S2".into(),
            "|RECORD=33|OwnerIndex=3|Text=b.SchDoc".into(),
        ];
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "A"));
        let mut b = vec!["|RECORD=31".to_owned()];
        b.extend(resistor(1, "R1", 0, "B"));
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("sch/a.SchDoc", &r(&a)),
            sheet_file("sch/b.SchDoc", &r(&b)),
        ];
        let mut notes = Vec::new();
        let j = join("p", &project(2), &sheets, &mut notes).unwrap();
        assert!(matches!(net_of(&j, "sch/a.SchDoc", "R1", "1"), To::Net(_)));
        assert!(matches!(net_of(&j, "sch/b.SchDoc", "R2", "1"), To::Net(_)));
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "designator_reused"),
            "{notes:?}"
        );
    }

    /// A child whose port V_IN+ sits on its power net VSRC, placed by a
    /// parent whose wire from the entry meets R5 (and `extra`).
    fn rail_through_a_port(extra: &[&str], notes: &mut Vec<Note>) -> Joined {
        let child = [
            "|RECORD=31",
            "|RECORD=1|LibReference=R|UniqueID=RU|PartCount=2|CurrentPartId=1",
            "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1",
            "|RECORD=34|OwnerIndex=1|Text=R1",
            "|RECORD=17|Location.X=0|Location.Y=0|Text=VSRC",
            "|RECORD=18|Location.X=-50|Location.Y=0|Width=50|Name=V_IN+",
        ];
        let mut top = vec![
            "|RECORD=31".to_owned(),
            "|RECORD=15|Location.X=500|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
            "|RECORD=33|OwnerIndex=1|Text=child.SchDoc".into(),
            "|RECORD=16|OwnerIndex=1|Name=V_IN+|DistanceFromTop=1".into(),
            "|RECORD=27|LocationCount=2|X1=500|Y1=490|X2=100|Y2=490".into(),
        ];
        top.extend(
            resistor(top.len(), "R5", 100, "UNUSED")
                .into_iter()
                .map(|r| {
                    r.replace("Location.Y=0", "Location.Y=490")
                        .replace("Y1=0|X2=100|Y2=-30", "Y1=490|X2=100|Y2=460")
                }),
        );
        top.extend(extra.iter().map(|x| (*x).to_owned()));
        let sheets = vec![
            sheet_file("top.SchDoc", &r(&top)),
            sheet_file("child.SchDoc", &child),
        ];
        join("p", &project(2), &sheets, notes).unwrap()
    }

    #[test]
    fn a_port_on_a_power_net_carries_the_rail_up() {
        // MiroCard: the child's port V_IN+ sits on its VSRC power net; the
        // parent's net through the sheet entry is VSRC too.
        let j = rail_through_a_port(&[], &mut Vec::new());
        assert_eq!(
            net_of(&j, "child.SchDoc", "R1", "1"),
            To::Rail("VSRC".into())
        );
        assert_eq!(net_of(&j, "/", "R5", "1"), To::Rail("VSRC".into()));
    }

    #[test]
    fn a_rail_carried_up_to_another_rail_is_that_rail() {
        // Titan: the regulator's VOUT through its sheet entry on 3.3V,
        // which its board holds as one net.
        let mut notes = Vec::new();
        let j = rail_through_a_port(
            &["|RECORD=17|Location.X=300|Location.Y=490|Text=3V3"],
            &mut notes,
        );
        assert_eq!(
            net_of(&j, "child.SchDoc", "R1", "1"),
            To::Rail("3V3".into())
        );
        assert_eq!(net_of(&j, "/", "R5", "1"), To::Rail("3V3".into()));
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "rails_joined"),
            "{notes:?}"
        );
    }

    #[test]
    fn net_labels_join_whatever_their_case() {
        // odrive's Top: `nRST` on one wire, `NRST` on another (Altium's
        // names are case-free: its board joins them).
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R1", 0, "nRST"));
        a.extend(resistor(7, "R2", 100, "NRST"));
        let j = join(
            "p",
            &project(2),
            &[sheet_file("a.SchDoc", &r(&a))],
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(net_of(&j, "/", "R1", "1"), net_of(&j, "/", "R2", "1"));
    }

    #[test]
    fn an_unannotated_part_is_noted() {
        let mut a = vec!["|RECORD=31".to_owned()];
        a.extend(resistor(1, "R?", 0, "A"));
        let mut notes = Vec::new();
        join(
            "p",
            &project(3),
            &[sheet_file("a.SchDoc", &r(&a))],
            &mut notes,
        )
        .unwrap();
        assert!(
            notes
                .iter()
                .any(|n| n.0.error.details["field"] == "designator.unannotated"),
            "{notes:?}"
        );
    }

    #[test]
    fn channels_take_the_projects_designator_format() {
        let f = "$Component_$RoomName";
        assert_eq!(channel_designator(f, "C10", "C3", 3), "C10_C3");
        assert_eq!(
            channel_designator(
                "$ComponentPrefix$ChannelIndex$ComponentIndex",
                "R12",
                "CH4",
                4
            ),
            "R412"
        );
        assert_eq!(
            channel_designator("$Component$ChannelAlpha", "R1", "X", 28),
            "R1AB"
        );
    }

    #[test]
    fn repeated_pin_numbers_are_one_net() {
        let a = [
            "|RECORD=31",
            "|RECORD=1|LibReference=U|UniqueID=UU|PartCount=2|CurrentPartId=1",
            "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=5",
            "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=50|PinLength=10|PinConglomerate=2|Designator=5",
            "|RECORD=34|OwnerIndex=1|Text=U1",
            "|RECORD=17|Location.X=0|Location.Y=50|Text=GND",
            "|RECORD=1|LibReference=R|UniqueID=RU|PartCount=2|CurrentPartId=1|Location.X=0",
            "|RECORD=2|OwnerIndex=6|Location.X=-10|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=1",
            "|RECORD=34|OwnerIndex=6|Text=R1",
        ];
        let j = join(
            "p",
            &project(3),
            &[sheet_file("a.SchDoc", &a)],
            &mut Vec::new(),
        )
        .unwrap();
        let b = &j.built.design.blocks[&Key::new("block", "/")];
        let u = b.components.values().find(|c| c.refdes == "U1").unwrap();
        assert_eq!(u.pins.len(), 1);
        assert_eq!(u.pins["5"], To::Rail("GND".into()));
        let r = b.components.values().find(|c| c.refdes == "R1").unwrap();
        assert_eq!(
            r.pins["1"],
            To::Rail("GND".into()),
            "the repeat's net joined"
        );
    }
}
