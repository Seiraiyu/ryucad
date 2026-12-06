//! An Altium project's sheets joined into 11.A's design: the net
//! identifier scope applied (`HierarchyMode`: 0 automatic, 2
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
    /// Each sheet's translation, by key.
    pub translated: BTreeMap<String, Translated>,
}

/// The scope a project's sheets join by.
pub fn join_of(project: &Project, sheets: &[SheetFile]) -> Join {
    match project.scope {
        Scope::Hierarchical => Join::Hierarchical,
        Scope::Global => Join::Global,
        Scope::Automatic => {
            if sheets
                .iter()
                .any(|s| s.doc.recs.iter().any(|r| matches!(r.kind, 15 | 18)))
            {
                Join::Hierarchical
            } else {
                Join::Global
            }
        }
    }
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
fn aside(k: i64) -> [i64; 2] {
    [-(1 << 50) + k * 254_000_000, -(1 << 50)]
}

/// The sheets joined.
pub fn join(
    name: &str,
    project: &Project,
    sheets: &[SheetFile],
    notes: &mut Vec<Note>,
) -> Result<Joined, Error> {
    let join = join_of(project, sheets);
    let mut power: BTreeSet<String> = BTreeSet::new();
    for s in sheets {
        for r in &s.doc.recs {
            if r.kind == 17
                && !r.props.yes("IsCrossSheetConnector")
                && let Some(t) = r.props.get("Text").map(str::trim).filter(|t| !t.is_empty())
            {
                power.insert(t.to_owned());
            }
        }
    }
    let mut translated = BTreeMap::new();
    for s in sheets {
        translated.insert(
            s.key.clone(),
            connect::sheet(&s.key, &s.doc, &s.parts, join, &power)?,
        );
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
            match repeat(&sym.name) {
                Some((base_name, first, last)) => {
                    if last - first + 1 > 1_000 {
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
                    let mut s = sym;
                    s.file = child;
                    out.push(s);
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
    channels(&mut files, project);
    let mut built = hier::build(&files)?;
    notes.append(&mut built.notes);
    // Pins repeated on a part are one pin: their nets one.
    for (key, t) in &translated {
        for (uid, number, extra) in &t.stacked {
            stack(&mut built, key, uid, number, extra);
        }
    }
    Ok(Joined {
        files,
        built,
        join,
        translated,
    })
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
fn channels(files: &mut Files, project: &Project) {
    // Every occurrence: its file, its path (`/<root>/<symbol>…`), the
    // sheet symbol that placed it.
    let mut occ: Vec<(String, String, String)> = Vec::new();
    let root = files.root.clone();
    let mut stack = vec![(
        root.clone(),
        format!("/{}", files.sheets[&root].uuid),
        String::new(),
        0usize,
    )];
    while let Some((file, path, room, depth)) = stack.pop() {
        if depth > 64 {
            continue;
        }
        if let Some(s) = files.sheets.get(&file) {
            for sh in &s.sheets {
                stack.push((
                    sh.file.clone(),
                    format!("{path}/{}", sh.uuid),
                    sh.name.clone(),
                    depth + 1,
                ));
            }
        }
        occ.push((file, path, room));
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
}

/// A part's pin `number` and its repeats (`extra`) joined into one: the
/// repeats' nets replaced by the pin's in the block, the repeats gone.
fn stack(built: &mut Built, file: &str, uid: &str, number: &str, extra: &[String]) {
    let ck = Key::new("component", format!("{file}:{uid}"));
    for b in built.design.blocks.values_mut() {
        let Some(c) = b.components.get_mut(&ck) else {
            continue;
        };
        let Some(keep) = c.pins.get(number).cloned() else {
            continue;
        };
        let mut gone: Vec<To> = Vec::new();
        for e in extra {
            if let Some(t) = c.pins.remove(e)
                && t != keep
            {
                gone.push(t);
            }
        }
        // A rail wins over a net.
        let (keep, gone) = match gone.iter().position(|t| matches!(t, To::Rail(_))) {
            Some(i) if !matches!(keep, To::Rail(_)) => {
                let mut g = gone.clone();
                let r = g.remove(i);
                g.push(keep);
                (r, g)
            }
            _ => (keep, gone),
        };
        for c in b.components.values_mut() {
            for t in c.pins.values_mut() {
                if gone.contains(t) {
                    *t = keep.clone();
                }
            }
        }
        for i in b.instances.values_mut() {
            for t in i.ports.values_mut() {
                if gone.contains(t) {
                    *t = keep.clone();
                }
            }
        }
        for t in gone {
            if let To::Net(k) = t {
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
