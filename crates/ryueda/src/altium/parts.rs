//! The library a project's sheets place: each device (a placed part, or
//! the parts of one multi-part device) taken back to its symbol's frame
//! and drawn by 11.C's `schlib::symbol_of`, symbols keyed `<library>
//! <LibReference>`, and library components grouped by kind of part as
//! 11.A's `libgroup` groups KiCad's.
//!
//! A placed part's children are stored in sheet coordinates, the
//! symbol's frame turned and then mirrored: `sheet = at + M·R(o)·local`
//! (`M` negating x). Observed on the pinned projects: taken back this
//! way, every mirrored placement of a symbol agrees with its unmirrored
//! ones (29 of 29); the other order disagrees on 9.

use super::records::Props;
use super::sch::{self, Part, SchDoc, dir};
use super::schlib::{self, BinPin, Component, Drawn, Rec};
use super::units::Rounding;
use crate::error::{Code, Error};
use crate::import::model::{LibCompSpec, Note};
use crate::symbol::Symbol;
use std::collections::{BTreeMap, BTreeSet};

/// One sheet's parts, for the library.
pub struct SheetIn<'a> {
    /// The sheet's name in notes (its file name).
    pub name: &'a str,
    pub doc: &'a SchDoc,
    pub parts: &'a [Part],
}

/// A device: the parts that are one component, its symbol's key, and
/// what drawing it gave (properties, prefix, footprints).
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// (sheet, part) indices, in sheet then record order.
    pub members: Vec<(usize, usize)>,
    pub designator: String,
    pub symbol: String,
    pub drawn: Drawn,
}

/// A part's frame: where it stands and how it turns.
#[derive(Clone, Copy, Debug)]
struct Frame {
    at: [i64; 2],
    o: u8,
    mirrored: bool,
}

/// `v` turned `q` quarter turns counterclockwise.
fn rot(v: [i64; 2], q: u8) -> [i64; 2] {
    let mut v = v;
    for _ in 0..(q % 4) {
        v = [-v[1], v[0]];
    }
    v
}

impl Frame {
    fn of(p: &Part) -> Frame {
        Frame {
            at: p.at,
            o: p.orientation,
            mirrored: p.mirrored,
        }
    }

    /// A direction on the sheet, in the symbol's frame.
    fn dir(&self, d: [i64; 2]) -> [i64; 2] {
        let m = if self.mirrored { [-d[0], d[1]] } else { d };
        rot(m, (4 - self.o % 4) % 4)
    }

    /// A point on the sheet, in the symbol's frame.
    fn point(&self, v: [i64; 2]) -> [i64; 2] {
        self.dir([v[0] - self.at[0], v[1] - self.at[1]])
    }

    /// An angle on the sheet (degrees), in the symbol's frame; arcs run
    /// counterclockwise, so a mirror swaps their ends.
    fn arc(&self, start: f64, end: f64) -> (f64, f64) {
        let (s, e) = if self.mirrored {
            (180.0 - end, 180.0 - start)
        } else {
            (start, end)
        };
        let q = 90.0 * f64::from(self.o % 4);
        let norm = |a: f64| (a - q).rem_euclid(360.0);
        (norm(s), norm(e))
    }
}

/// Writes a raw coordinate as DXP and its fraction.
fn set_raw(p: &mut Props, key: &str, raw: i64) {
    p.0.insert(
        key.to_ascii_uppercase(),
        raw.div_euclid(100_000).to_string(),
    );
    p.0.insert(
        format!("{}_FRAC", key.to_ascii_uppercase()),
        raw.rem_euclid(100_000).to_string(),
    );
}

fn set_point(p: &mut Props, key: &str, v: [i64; 2]) {
    set_raw(p, &format!("{key}.X"), v[0]);
    set_raw(p, &format!("{key}.Y"), v[1]);
}

/// A child record taken back to the symbol's frame.
fn local_props(src: &Props, f: &Frame) -> Props {
    let mut p = src.clone();
    let kind = src.int("RECORD");
    for key in ["Location", "Corner"] {
        if src.get(&format!("{key}.X")).is_some() || src.get(&format!("{key}.Y")).is_some() {
            set_point(&mut p, key, f.point(sch::raw_point(src, key)));
        }
    }
    for n in 1..=src.int("LocationCount").clamp(0, 100_000) {
        let v = f.point([
            sch::raw(src, &format!("X{n}")),
            sch::raw(src, &format!("Y{n}")),
        ]);
        set_raw(&mut p, &format!("X{n}"), v[0]);
        set_raw(&mut p, &format!("Y{n}"), v[1]);
    }
    if matches!(kind, 11 | 12) {
        let (s, e) = f.arc(src.real("StartAngle"), src.real("EndAngle"));
        p.0.insert("STARTANGLE".into(), format!("{s}"));
        p.0.insert("ENDANGLE".into(), format!("{e}"));
    }
    if matches!(kind, 8 | 11) && f.o % 2 == 1 {
        let (a, b) = (sch::raw(src, "Radius"), sch::raw(src, "SecondaryRadius"));
        set_raw(&mut p, "Radius", b);
        set_raw(&mut p, "SecondaryRadius", a);
    }
    if kind == 4 {
        let o = (src.int("Orientation") - i64::from(f.o)).rem_euclid(4);
        p.0.insert("ORIENTATION".into(), o.to_string());
    }
    p
}

/// The code of a unit direction (0 right, 1 up, 2 left, 3 down).
fn dir_code(d: [i64; 2]) -> u8 {
    match d {
        [1, 0] => 0,
        [0, 1] => 1,
        [-1, 0] => 2,
        _ => 3,
    }
}

/// A text pin record taken back to the symbol's frame as 11.C's binary
/// pin, and its fractions.
fn local_pin(src: &Props, f: &Frame) -> Option<(BinPin, [i32; 3])> {
    let cong = src.int("PinConglomerate");
    let d = f.dir(dir(cong));
    let body = f.point(sch::raw_point(src, "Location"));
    let len = sch::raw(src, "PinLength");
    let split = |v: i64| -> Option<(i16, i32)> {
        Some((
            i16::try_from(v.div_euclid(100_000)).ok()?,
            i32::try_from(v.rem_euclid(100_000)).ok()?,
        ))
    };
    let (x, fx) = split(body[0])?;
    let (y, fy) = split(body[1])?;
    let (l, fl) = split(len)?;
    Some((
        BinPin {
            owner_part: i16::try_from(src.int("OwnerPartId")).unwrap_or(0),
            display_mode: 0,
            inner_edge: u8::try_from(src.int("Symbol_InnerEdge")).unwrap_or(0),
            outer_edge: u8::try_from(src.int("Symbol_OuterEdge")).unwrap_or(0),
            inside: u8::try_from(src.int("Symbol_Inside")).unwrap_or(0),
            outside: u8::try_from(src.int("Symbol_Outside")).unwrap_or(0),
            electrical: u8::try_from(src.int("Electrical")).unwrap_or(0),
            conglomerate: u8::try_from((cong & !3 & 0xFF) | i64::from(dir_code(d))).unwrap_or(0),
            length: l,
            x,
            y,
            name: src.get("Name").unwrap_or("").to_owned(),
            designator: src.get("Designator").unwrap_or("").to_owned(),
        },
        [fx, fy, fl],
    ))
}

/// Every record under `i` (children, theirs, …), each before its own
/// children, siblings in record order: depth first on a stack of our own,
/// so a deep chain of owners can't overflow the thread's (the owners are
/// checked loop-free when read).
fn descendants(doc: &SchDoc, i: usize, out: &mut Vec<usize>) {
    let mut stack: Vec<usize> = doc.recs[i].children.iter().rev().copied().collect();
    while let Some(c) = stack.pop() {
        out.push(c);
        stack.extend(doc.recs[c].children.iter().rev().copied());
    }
}

/// A device's parts as one 11.C component in its symbol's frame: the
/// first part's record, then every part's children (a pin number
/// repeated within a part kept once, the rest counted in `repeated`).
fn component_of(sheets: &[SheetIn], members: &[(usize, usize)], repeated: &mut usize) -> Component {
    let (s0, p0) = members[0];
    let lead = &sheets[s0].parts[p0];
    let mut head = sheets[s0].doc.recs[lead.index].props.clone();
    // Every placed part's pins, whatever part the lead is.
    head.0.insert(
        "PARTCOUNT".into(),
        (members
            .iter()
            .map(|&(s, p)| sheets[s].parts[p].parts)
            .max()
            .unwrap_or(1)
            + 1)
        .to_string(),
    );
    let mut records = vec![Rec::Props(head)];
    let mut frac = BTreeMap::new();
    let mut pins_seen: BTreeSet<(i16, String)> = BTreeSet::new();
    let mut parts_seen: BTreeSet<u32> = BTreeSet::new();
    for (k, &(s, p)) in members.iter().enumerate() {
        let part = &sheets[s].parts[p];
        if !parts_seen.insert(part.part) {
            continue;
        }
        let doc = sheets[s].doc;
        let f = Frame::of(part);
        let mut all = Vec::new();
        for &c in &part.children {
            all.push(c);
            descendants(doc, c, &mut all);
        }
        for c in all {
            let rec = &doc.recs[c];
            // Properties and links once, from the lead part.
            if k > 0 && !matches!(rec.kind, 2..=14) {
                continue;
            }
            if rec.kind == 2 {
                let pin = match &rec.pin {
                    Some(b) => {
                        let mut b = b.clone();
                        let local = f.point([i64::from(b.x) * 100_000, i64::from(b.y) * 100_000]);
                        b.x = i16::try_from(local[0] / 100_000).unwrap_or(0);
                        b.y = i16::try_from(local[1] / 100_000).unwrap_or(0);
                        let d = f.dir(dir(i64::from(b.conglomerate)));
                        b.conglomerate = (b.conglomerate & !3) | dir_code(d);
                        Some((b, [0; 3]))
                    }
                    None => local_pin(&rec.props, &f),
                };
                let Some((mut b, fr)) = pin else { continue };
                if b.owner_part <= 0 && part.parts > 1 {
                    b.owner_part = i16::try_from(part.part).unwrap_or(1);
                }
                if !pins_seen.insert((b.owner_part, b.designator.clone())) {
                    *repeated += 1;
                    continue;
                }
                frac.insert(frac.len(), fr);
                records.push(Rec::Pin(b));
            } else {
                records.push(Rec::Props(local_props(&rec.props, &f)));
            }
        }
    }
    Component {
        lib_ref: lead.lib_ref.clone(),
        storage: String::new(),
        records,
        frac,
        aliases: Vec::new(),
    }
}

/// A library's name for keys: a path's stem (`C:\x\Passives.SchLib` →
/// `Passives`).
fn stem(library: &str) -> String {
    let name = library.rsplit(['\\', '/']).next().unwrap_or(library);
    match name.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s.to_owned(),
        _ => name.to_owned(),
    }
}

/// Whether a designator names one device (not `U?`, not empty).
fn annotated(d: &str) -> bool {
    !d.trim().is_empty() && !d.contains('?')
}

/// Every device of the sheets and the symbols they draw.
pub fn devices(
    sheets: &[SheetIn],
    notes: &mut Vec<Note>,
    r: &mut Rounding,
) -> Result<(BTreeMap<String, Symbol>, Vec<Device>), Error> {
    // Group placed parts into devices: by designator, LibReference and
    // library across the project (Altium's designators are the project's).
    let mut groups: BTreeMap<(String, String, String), Vec<(usize, usize)>> = BTreeMap::new();
    let mut order: Vec<(String, String, String)> = Vec::new();
    for (s, sh) in sheets.iter().enumerate() {
        for (p, part) in sh.parts.iter().enumerate() {
            let lib = part
                .library
                .as_deref()
                .map(stem)
                .unwrap_or_else(|| stem(sh.name));
            let key = if annotated(&part.designator) {
                (part.designator.clone(), part.lib_ref.clone(), lib)
            } else {
                (format!("\u{0}{s}:{p}"), part.lib_ref.clone(), lib)
            };
            let g = groups.entry(key.clone()).or_default();
            if g.is_empty() {
                order.push(key);
            }
            g.push((s, p));
        }
    }
    let mut symbols: BTreeMap<String, Symbol> = BTreeMap::new();
    let mut out = Vec::new();
    for key in order {
        let members = &groups[&key];
        let (designator, lib_ref, lib) = &key;
        let mut repeated = 0;
        let comp = component_of(sheets, members, &mut repeated);
        let item = |name: &str| {
            let (s, p) = members[0];
            format!(
                "{}: {}",
                sheets[s].name,
                if annotated(name) {
                    name
                } else {
                    &sheets[s].parts[p].lib_ref
                }
            )
        };
        if repeated > 0 {
            notes.push(
                Note::warning(
                    Code::ImportIgnored,
                    sheets[members[0].0].name,
                    &item(designator),
                    "a pin number repeated in one part: the first kept",
                )
                .with("field", "pin.repeated")
                .with("count", repeated),
            );
        }
        let drawn = schlib::symbol_of(&comp, &sheets[members[0].0].doc.fonts, r)
            .map_err(|e| e.with("item", item(designator)))?;
        let base = format!("{lib} {lib_ref}");
        let mut drawn = drawn;
        // Graphics ryueda's symbols refuse (a rectangle with no width)
        // leave the symbol, said; the pins are what connect.
        let bad: Vec<String> = drawn
            .symbol
            .check()
            .into_iter()
            .filter(|f| f.error.code == Code::LibraryGraphicInvalid)
            .filter_map(|f| {
                f.error.details["pointer"]
                    .as_str()
                    .and_then(|p| p.strip_prefix("/graphics/"))
                    .map(str::to_owned)
            })
            .collect();
        if !bad.is_empty() {
            drawn
                .symbol
                .graphics
                .retain(|id, _| !bad.iter().any(|b| b == id.as_str()));
            notes.push(
                Note::warning(
                    Code::ImportDropped,
                    sheets[members[0].0].name,
                    &item(designator),
                    "graphics ryueda's symbols can't hold (a rectangle with no width or height)",
                )
                .with("reason", "graphic")
                .with("count", bad.len()),
            );
        }
        let mut sym = drawn.symbol.clone();
        sym.name = lib_ref.clone();
        let mut k = base.clone();
        let mut n = 1;
        loop {
            match symbols.get(&k) {
                None => {
                    symbols.insert(k.clone(), sym);
                    if n > 1 {
                        notes.push(
                            Note::warning(
                                Code::ImportSymbolDiffers,
                                sheets[members[0].0].name,
                                &item(designator),
                                &format!("drawn unlike {base}'s first placement: imported as {k}"),
                            )
                            .with("kind", "symbol")
                            .with("symbol", &base),
                        );
                    }
                    break;
                }
                Some(held) if *held == sym => break,
                Some(_) => {
                    n += 1;
                    k = format!("{base}~{n}");
                }
            }
        }
        out.push(Device {
            members: members.clone(),
            designator: if annotated(designator) {
                designator.clone()
            } else {
                String::new()
            },
            symbol: k,
            drawn,
        });
    }
    Ok((symbols, out))
}

/// A device's library component's key and its own parameters.
pub type OfDevice = (String, BTreeMap<String, String>);

fn prop<'a>(props: &'a [(String, String)], name: &str) -> &'a str {
    props
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map_or("", |(_, v)| v.as_str())
}

/// Library components by kind of part (symbol, footprint, value, maker,
/// part number, offers), as 11.A's `libgroup` groups KiCad's: each
/// device's key and its parameters that differ from its group's.
pub fn components(
    devices: &[Device],
    footprint: impl Fn(&Device) -> Option<String>,
) -> (BTreeMap<String, LibCompSpec>, Vec<OfDevice>) {
    let fields_of = |props: &[(String, String)]| {
        let placeholder = crate::id::Id::parse("x", "placeholder").expect("an ID");
        crate::kicad::import::component(
            props,
            crate::libcomp::LibRef::local(placeholder),
            Vec::new(),
        )
    };
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut fps = Vec::new();
    for (i, d) in devices.iter().enumerate() {
        let c = fields_of(&d.drawn.props);
        let fp = footprint(d);
        let offers: Vec<String> = c
            .offers
            .iter()
            .map(|o| format!("{}={}", o.supplier, o.sku))
            .collect();
        let full = format!(
            "{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
            d.symbol,
            fp.clone().unwrap_or_default(),
            c.value,
            c.manufacturer,
            c.mpn,
            offers.join(",")
        );
        groups.entry(full).or_default().push(i);
        fps.push(fp);
    }
    let mut lib = BTreeMap::new();
    let mut per = vec![(String::new(), BTreeMap::new()); devices.len()];
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    for members in groups.values() {
        let first = &devices[members[0]];
        let value = prop(&first.drawn.props, "Value");
        let base = if value.is_empty() {
            first.symbol.clone()
        } else {
            format!("{} {value}", first.symbol)
        };
        let n = taken.entry(base.clone()).or_default();
        *n += 1;
        let key = if *n == 1 { base } else { format!("{base} {n}") };
        let fields = fields_of(&first.drawn.props);
        lib.insert(
            key.clone(),
            LibCompSpec {
                symbol: first.symbol.clone(),
                footprints: fps[members[0]].iter().cloned().collect(),
                fields: fields.clone(),
            },
        );
        for &i in members {
            let own = fields_of(&devices[i].drawn.props);
            let params: BTreeMap<String, String> = own
                .parameters
                .iter()
                .filter(|(k, v)| fields.parameters.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            per[i] = (key.clone(), params);
        }
    }
    (lib, per)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altium::sch::{parts, read, tests::schdoc};

    const SHEET: &str = "|RECORD=31|FontIdCount=1|Size1=10";

    /// A two-pin resistor `R` from `Passives.SchLib` placed at (x, y),
    /// orientation `o`, mirrored or not, as Altium stores it: its pins and
    /// a body line already in sheet coordinates.
    fn resistor(
        index: usize,
        des: &str,
        x: i64,
        y: i64,
        o: u8,
        m: bool,
        pin2_at: i64,
    ) -> Vec<String> {
        let f = Frame {
            at: [0, 0],
            o,
            mirrored: m,
        };
        // Forward: sheet = M·R(o)·local.
        let fwd = |v: [i64; 2]| {
            let r = rot(v, o);
            let r = if m { [-r[0], r[1]] } else { r };
            [r[0] + x, r[1] + y]
        };
        let _ = f;
        let fdir = |d: [i64; 2]| {
            let r = rot(d, o);
            if m { [-r[0], r[1]] } else { r }
        };
        let p1 = fwd([-10, 0]);
        let p2 = fwd([pin2_at, 0]);
        let c1 = dir_code(fdir([-1, 0]));
        let c2 = dir_code(fdir([1, 0]));
        let l0 = fwd([-5, 0]);
        let l1 = fwd([5, 0]);
        vec![
            format!(
                "|RECORD=1|LibReference=R|SourceLibraryName=Passives.SchLib|PartCount=2|CurrentPartId=1|UniqueID=U{index}|Location.X={x}|Location.Y={y}|Orientation={o}|IsMirrored={}",
                if m { "T" } else { "F" }
            ),
            format!(
                "|RECORD=2|OwnerIndex={index}|OwnerPartId=1|Location.X={}|Location.Y={}|PinLength=5|PinConglomerate={c1}|Designator=1|Electrical=4",
                p1[0], p1[1]
            ),
            format!(
                "|RECORD=2|OwnerIndex={index}|OwnerPartId=1|Location.X={}|Location.Y={}|PinLength=5|PinConglomerate={c2}|Designator=2|Electrical=4",
                p2[0], p2[1]
            ),
            format!(
                "|RECORD=13|OwnerIndex={index}|OwnerPartId=1|Location.X={}|Location.Y={}|Corner.X={}|Corner.Y={}",
                l0[0], l0[1], l1[0], l1[1]
            ),
            format!("|RECORD=34|OwnerIndex={index}|Text={des}"),
            format!("|RECORD=41|OwnerIndex={index}|Name=Value|Text=10k"),
        ]
    }

    fn sheet_of(recs: Vec<Vec<String>>) -> SchDoc {
        let mut all: Vec<String> = vec![SHEET.to_owned()];
        for r in recs {
            all.extend(r);
        }
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        read(&schdoc(&refs, None)).unwrap()
    }

    #[test]
    fn a_deep_chain_of_descendants_is_taken_without_the_threads_stack() {
        // 100,000 records each owned by the one before, under a part:
        // every one, in order, where recursion would overflow the stack.
        const N: usize = 100_000;
        let mut recs: Vec<String> = vec![
            "|RECORD=31".into(),
            "|RECORD=1|LibReference=R|UniqueID=U|PartCount=2|CurrentPartId=1".into(),
        ];
        for i in 2..N {
            recs.push(format!("|RECORD=4|OwnerIndex={}|Text=x", i - 1));
        }
        let r: Vec<&str> = recs.iter().map(String::as_str).collect();
        let doc = crate::altium::sch::read(&crate::altium::sch::tests::schdoc(&r, None)).unwrap();
        let mut out = Vec::new();
        // On a thread with a small stack, as rayon's workers have.
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                descendants(&doc, 1, &mut out);
                out
            })
            .unwrap()
            .join()
            .map(|out| assert_eq!(out, (2..N).collect::<Vec<_>>()))
            .unwrap();
    }

    #[test]
    fn placements_turned_and_mirrored_draw_one_symbol() {
        let a = sheet_of(vec![
            resistor(1, "R1", 100, 100, 0, false, 10),
            resistor(7, "R2", 300, 100, 1, true, 10),
            resistor(13, "R3", 500, 100, 3, false, 10),
        ]);
        let b = sheet_of(vec![resistor(1, "R4", 100, 100, 2, true, 20)]);
        let (pa, pb) = (parts(&a), parts(&b));
        let sheets = [
            SheetIn {
                name: "a.SchDoc",
                doc: &a,
                parts: &pa,
            },
            SheetIn {
                name: "b.SchDoc",
                doc: &b,
                parts: &pb,
            },
        ];
        let mut notes = Vec::new();
        let (syms, devs) = devices(&sheets, &mut notes, &mut Rounding::default()).unwrap();
        let keys: Vec<&str> = syms.keys().map(String::as_str).collect();
        assert_eq!(keys, ["Passives R", "Passives R~2"]);
        assert_eq!(devs.len(), 4);
        assert!(
            devs[..3].iter().all(|d| d.symbol == "Passives R"),
            "{devs:?}"
        );
        assert_eq!(devs[3].symbol, "Passives R~2");
        let pins = &syms["Passives R"].pins;
        assert_eq!(pins["1"].at, [-15 * 254_000, 0]);
        assert_eq!(pins["2"].at, [15 * 254_000, 0]);
        assert_eq!(
            notes
                .iter()
                .filter(|n| n.0.error.code == Code::ImportSymbolDiffers)
                .count(),
            1
        );
        let (lib, per) = components(&devs, |_| None);
        assert_eq!(
            lib.keys().collect::<Vec<_>>(),
            ["Passives R 10k", "Passives R~2 10k"]
        );
        assert_eq!(per[0].0, "Passives R 10k");
    }

    #[test]
    fn a_device_in_two_parts_on_two_sheets_is_one_symbol_of_two_units() {
        let part = |index: usize, n: u32, pin: &str| {
            vec![
                format!(
                    "|RECORD=1|LibReference=U|SourceLibraryName=Chips.SchLib|PartCount=3|CurrentPartId={n}|UniqueID=P{n}|Location.X=0|Location.Y=0"
                ),
                format!(
                    "|RECORD=2|OwnerIndex={index}|OwnerPartId={n}|Location.X=0|Location.Y=0|PinLength=10|Designator={pin}"
                ),
                format!("|RECORD=34|OwnerIndex={index}|Text=U1"),
            ]
        };
        let a = sheet_of(vec![part(1, 1, "1")]);
        let b = sheet_of(vec![part(1, 2, "2")]);
        let (pa, pb) = (parts(&a), parts(&b));
        let sheets = [
            SheetIn {
                name: "a.SchDoc",
                doc: &a,
                parts: &pa,
            },
            SheetIn {
                name: "b.SchDoc",
                doc: &b,
                parts: &pb,
            },
        ];
        let (syms, devs) = devices(&sheets, &mut Vec::new(), &mut Rounding::default()).unwrap();
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].members, [(0, 0), (1, 0)]);
        let s = &syms["Chips U"];
        assert_eq!(s.units, 2);
        assert_eq!(s.pins["1"].unit, Some(1));
        assert_eq!(s.pins["2"].unit, Some(2));
    }
}
