//! `.SchDoc`: Altium's schematic sheets, read into records and their
//! owners, and the parts placed on them.
//!
//! The container (AltiumSharp `SchDocReader.cs` 140–420, 560–700; MIT;
//! python-altium `format.md` 1–140, WTFPL; observed in the 47 SchDocs of
//! the pinned projects): `FileHeader`'s text records, the first the
//! header (`HEADER=Protel for Windows - Schematic Capture Binary File
//! Version 5.0`, `Weight` the count of the rest), then the sheet's
//! records numbered from 0, record 0 the sheet (`RECORD=31`); each names
//! its owner by `OwnerIndex` (absent: the sheet). `Additional` holds
//! harness and blanket records numbered on their own, as AltiumSharp
//! reads them (`OwnerIndexAdditionalList=T`; observed).

use super::Bad;
use super::records::{self, Props, Text};
use super::schlib::{self, BinPin};
use std::collections::BTreeMap;

/// A SchDoc record: its kind, its properties (a binary pin as its
/// fields), and its children's indices.
#[derive(Clone, Debug, PartialEq)]
pub struct Rec {
    pub kind: i64,
    pub props: Props,
    /// A binary pin record (none in 47 files, read as a SchLib's).
    pub pin: Option<BinPin>,
    pub owner: Option<usize>,
    pub children: Vec<usize>,
}

/// A schematic sheet, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SchDoc {
    /// `FileHeader`'s records after the header, index 0 the sheet.
    pub recs: Vec<Rec>,
    /// `Additional`'s, after its header, numbered on their own.
    pub additional: Vec<Rec>,
    /// Font sizes in points by ID (the sheet's `FontIdCount`, `Size<n>`),
    /// for 11.C's `symbol_of`.
    pub fonts: BTreeMap<i64, i64>,
    pub text: Text,
}

/// One stream's records after its header, owners joined.
fn stream_recs(
    c: &ryu_cfb::Cfb,
    name: &str,
    text: &mut Text,
    check_weight: bool,
) -> Result<Vec<Rec>, Bad> {
    let bytes = super::stream(c, name)?;
    let raw = records::records(name, &bytes)?;
    let Some(first) = raw.first().filter(|r| !r.binary) else {
        return Err(Bad::new(
            name,
            0,
            "not_compound",
            "not a schematic: no header record",
        ));
    };
    let head = records::props(name, first.at, first.bytes, text)?;
    if check_weight
        && !head
            .get("HEADER")
            .is_some_and(|v| v.starts_with("Protel for Windows - Schematic Capture"))
    {
        return Err(Bad::new(
            name,
            0,
            "not_compound",
            "not a schematic: its header",
        ));
    }
    let mut recs = Vec::with_capacity(raw.len() - 1);
    for r in &raw[1..] {
        let rec = if r.binary {
            let pin = schlib::bin_pin(name, r.at, r.bytes)?;
            Rec {
                kind: 2,
                props: Props::default(),
                pin: Some(pin),
                owner: None,
                children: Vec::new(),
            }
        } else {
            let props = records::props(name, r.at, r.bytes, text)?;
            Rec {
                kind: props.int("RECORD"),
                owner: props
                    .get("OwnerIndex")
                    .and_then(|v| v.trim().parse::<i64>().ok())
                    .and_then(|v| usize::try_from(v).ok()),
                props,
                pin: None,
                children: Vec::new(),
            }
        };
        recs.push(rec);
    }
    if check_weight
        && let Some(w) = head
            .get("Weight")
            .and_then(|w| w.trim().parse::<usize>().ok())
        && w != recs.len()
    {
        return Err(Bad::new(
            name,
            0,
            "count",
            format!(
                "the header counts {w} records, the stream holds {}",
                recs.len()
            ),
        ));
    }
    // Owners: absent is the sheet (record 0); the sheet owns nothing
    // above it. Each owner must exist, and no chain may loop.
    let n = recs.len();
    for (i, r) in recs.iter_mut().enumerate().skip(1) {
        let o = r.owner.unwrap_or(0);
        if o >= n || o == i {
            return Err(Bad::new(
                name,
                i,
                "owner",
                format!("record {i} names owner {o}, which isn't there"),
            ));
        }
        r.owner = Some(o);
    }
    // Each chain walked once (three states: unknown, on the walk being
    // made, known to reach the sheet), so a long chain costs its length,
    // not its length squared.
    const UNKNOWN: u8 = 0;
    const WALKING: u8 = 1;
    const ROOTED: u8 = 2;
    let mut state = vec![UNKNOWN; n];
    if n > 0 {
        state[0] = ROOTED;
    }
    let mut walk: Vec<usize> = Vec::new();
    for i in 1..n {
        walk.clear();
        let mut at = i;
        while state[at] == UNKNOWN {
            state[at] = WALKING;
            walk.push(at);
            at = recs[at].owner.unwrap_or(0);
        }
        if state[at] == WALKING {
            return Err(Bad::new(
                name,
                i,
                "owner",
                format!("record {i}'s owners go round in a loop"),
            ));
        }
        for &w in &walk {
            state[w] = ROOTED;
        }
    }
    let owners: Vec<usize> = recs.iter().skip(1).map(|r| r.owner.unwrap_or(0)).collect();
    for (i, o) in owners.into_iter().enumerate() {
        recs[o].children.push(i + 1);
    }
    Ok(recs)
}

/// A `.SchDoc` from its bytes.
pub fn read(bytes: &[u8]) -> Result<SchDoc, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    read_cfb(&c)
}

/// A `.SchDoc` (or `.SchDot`) from its container, parsed once.
pub fn read_cfb(c: &ryu_cfb::Cfb) -> Result<SchDoc, Bad> {
    let mut text = Text::default();
    let recs = stream_recs(c, "FileHeader", &mut text, true)?;
    if recs.first().map(|r| r.kind) != Some(31) {
        return Err(Bad::new(
            "FileHeader",
            0,
            "record",
            "the first record isn't the sheet",
        ));
    }
    let additional = if c.find("Additional").is_some() {
        let mut a = stream_recs(c, "Additional", &mut text, false)?;
        // `Additional`'s owners are its own records; one with no
        // `OwnerIndex` is free unless it says `OwnerIndexAdditionalList`:
        // then its owner is record 0, the index Altium leaves out (titan's
        // first connector's entries, plan 18.C).
        for r in &mut a {
            if r.props.get("OwnerIndex").is_none() && !r.props.yes("OwnerIndexAdditionalList") {
                r.owner = None;
            }
        }
        for r in &mut a {
            r.children.clear();
        }
        let owners: Vec<Option<usize>> = a.iter().map(|r| r.owner).collect();
        for (i, o) in owners.into_iter().enumerate() {
            if let Some(o) = o {
                a[o].children.push(i);
            }
        }
        a
    } else {
        Vec::new()
    };
    let sheet = &recs[0].props;
    let mut fonts = BTreeMap::new();
    for i in 1..=sheet.int("FontIdCount").clamp(0, 10_000) {
        fonts.insert(i, sheet.int(&format!("Size{i}")));
    }
    Ok(SchDoc {
        recs,
        additional,
        fonts,
        text,
    })
}

/// A raw schematic coordinate: `<key>` in DXP (10 mil) and `<key>_Frac`
/// in 1/100,000 of one, as internal units (1/10,000 mil).
/// A whole number from the file as `raw` bounds it (±10⁹), so a size or
/// distance scaled to raw units (×100,000, or ×1,000,000) never overflows.
pub fn count(p: &Props, key: &str) -> i64 {
    p.int(key).clamp(-1_000_000_000, 1_000_000_000)
}

pub fn raw(p: &Props, key: &str) -> i64 {
    p.int(key)
        .clamp(-1_000_000_000, 1_000_000_000)
        .saturating_mul(100_000)
        + p.int(&format!("{key}_Frac")).clamp(-10_000_000, 10_000_000)
}

/// A raw point (`<key>.X`, `<key>.Y`).
pub fn raw_point(p: &Props, key: &str) -> [i64; 2] {
    [raw(p, &format!("{key}.X")), raw(p, &format!("{key}.Y"))]
}

/// A placed part: one `RECORD=1` and the children placed with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub index: usize,
    pub unique_id: String,
    pub lib_ref: String,
    /// `SourceLibraryName`, else `LibraryIdentifier`.
    pub library: Option<String>,
    /// The designator record's text (child `RECORD=34`).
    pub designator: String,
    /// `CurrentPartId`, 1-based; `parts` = `PartCount − 1`.
    pub part: u32,
    pub parts: u32,
    pub display_mode: i64,
    /// `Orientation` (×90° counterclockwise) and `IsMirrored`.
    pub orientation: u8,
    pub mirrored: bool,
    /// `Location`, raw units, y up.
    pub at: [i64; 2],
    /// Children placed with this part (its own part's, or every part's,
    /// in its display mode), in record order.
    pub children: Vec<usize>,
    pub pins: Vec<Pin>,
}

/// A placed pin.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// Its record.
    pub index: usize,
    pub number: String,
    pub name: String,
    /// Where wires meet it: its body end plus its length along its placed
    /// orientation, raw units, y up.
    pub tip: [i64; 2],
    pub electrical: u8,
    pub hidden: bool,
    /// A hidden pin's `HiddenNetName`: a global net.
    pub hidden_net: Option<String>,
}

/// The unit vector of a pin's orientation (`PinConglomerate & 3`).
pub fn dir(conglomerate: i64) -> [i64; 2] {
    match conglomerate & 3 {
        0 => [1, 0],
        1 => [0, 1],
        2 => [-1, 0],
        _ => [0, -1],
    }
}

/// A placed pin from its record, `None` for a record that isn't one.
fn pin_of(doc: &SchDoc, i: usize) -> Option<Pin> {
    let r = &doc.recs[i];
    if r.kind != 2 {
        return None;
    }
    if let Some(b) = &r.pin {
        let d = dir(i64::from(b.conglomerate));
        let len = i64::from(b.length) * 100_000;
        let at = [i64::from(b.x) * 100_000, i64::from(b.y) * 100_000];
        return Some(Pin {
            index: i,
            number: b.designator.clone(),
            name: b.name.clone(),
            tip: [at[0] + d[0] * len, at[1] + d[1] * len],
            electrical: b.electrical,
            hidden: b.conglomerate & 0x04 != 0,
            hidden_net: None,
        });
    }
    let p = &r.props;
    let cong = p.int("PinConglomerate");
    let d = dir(cong);
    let len = raw(p, "PinLength");
    let at = raw_point(p, "Location");
    let hidden = p.yes("IsHidden") || cong & 0x04 != 0;
    Some(Pin {
        index: i,
        number: p.get("Designator").unwrap_or("").to_owned(),
        name: p.get("Name").unwrap_or("").to_owned(),
        tip: [at[0] + d[0] * len, at[1] + d[1] * len],
        electrical: u8::try_from(p.int("Electrical")).unwrap_or(0),
        hidden,
        hidden_net: p
            .get("HiddenNetName")
            .filter(|n| hidden && !n.trim().is_empty())
            .map(|n| n.trim().to_owned()),
    })
}

/// Whether child `c` of a part is placed with it: of its part (or of
/// every part: 0 or less) and of its display mode.
fn placed_with(c: &Rec, part: i64, mode: i64) -> bool {
    let (owner_part, owner_mode) = match &c.pin {
        Some(b) => (i64::from(b.owner_part), i64::from(b.display_mode)),
        None => (
            c.props.int("OwnerPartId"),
            c.props.int("OwnerPartDisplayMode"),
        ),
    };
    (owner_part <= 0 || owner_part == part) && owner_mode == mode
}

/// Every part placed on the sheet, in record order.
pub fn parts(doc: &SchDoc) -> Vec<Part> {
    let mut out = Vec::new();
    for (i, r) in doc.recs.iter().enumerate() {
        if r.kind != 1 {
            continue;
        }
        let p = &r.props;
        let part = p.int("CurrentPartId").max(1);
        let mode = p.int("DisplayMode");
        let children: Vec<usize> = r
            .children
            .iter()
            .copied()
            .filter(|&c| placed_with(&doc.recs[c], part, mode))
            .collect();
        let designator = r
            .children
            .iter()
            .map(|&c| &doc.recs[c])
            .find(|c| c.kind == 34)
            .and_then(|c| c.props.get("Text"))
            .unwrap_or("")
            .to_owned();
        let pins = children.iter().filter_map(|&c| pin_of(doc, c)).collect();
        out.push(Part {
            index: i,
            unique_id: p.get("UniqueID").unwrap_or("").to_owned(),
            lib_ref: p
                .get("LibReference")
                .or_else(|| p.get("DesignItemId"))
                .unwrap_or("")
                .to_owned(),
            library: p
                .get("SourceLibraryName")
                .or_else(|| p.get("LibraryIdentifier"))
                .filter(|l| !l.trim().is_empty() && *l != "*")
                .map(str::to_owned),
            designator,
            part: u32::try_from(part).unwrap_or(1),
            parts: u32::try_from(p.int("PartCount") - 1).unwrap_or(1).max(1),
            display_mode: mode,
            orientation: u8::try_from(p.int("Orientation").rem_euclid(4)).unwrap_or(0),
            mirrored: p.yes("IsMirrored"),
            at: raw_point(p, "Location"),
            children,
            pins,
        });
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::altium::schlib::text_record;

    /// A SchDoc of `recs` (each `|K=V…` text after the header), with an
    /// `Additional` stream of `extra` when given.
    pub fn schdoc(recs: &[&str], extra: Option<&[&str]>) -> Vec<u8> {
        let mut b = ryu_cfb::testing::Builder::default();
        let mut data = text_record(
            format!(
                "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|Weight={}",
                recs.len()
            )
            .as_bytes(),
        );
        for r in recs {
            data.extend(text_record(r.as_bytes()));
        }
        b.stream("FileHeader", &data);
        if let Some(extra) = extra {
            let mut data = text_record(
                b"|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0",
            );
            for r in extra {
                data.extend(text_record(r.as_bytes()));
            }
            b.stream("Additional", &data);
        }
        b.build()
    }

    const SHEET: &str = "|RECORD=31|FontIdCount=1|Size1=10|SheetStyle=0";

    #[test]
    fn records_join_their_owners() {
        let d = read(&schdoc(
            &[
                SHEET,
                "|RECORD=1|LibReference=R|CurrentPartId=1|PartCount=2|UniqueID=AAAA",
                "|RECORD=2|OwnerIndex=1|Location.X=10|Location.Y=20|PinLength=10|Designator=1",
                "|RECORD=34|OwnerIndex=1|Text=R1|Name=Designator",
                "|RECORD=27|LocationCount=2|X1=0|Y1=0|X2=10|Y2=0",
            ],
            Some(&[
                "|RECORD=215|Location.X=100|Location.Y=100",
                "|RECORD=216|OwnerIndex=0|OwnerIndexAdditionalList=T|Name=SCL",
                // Altium leaves out `OwnerIndex=0` (titan's first
                // connector): the list's flag still names record 0.
                "|RECORD=216|OwnerIndexAdditionalList=T|Name=SDA",
                "|RECORD=218|LocationCount=2|X1=0|Y1=0|X2=10|Y2=0",
            ]),
        ))
        .unwrap();
        assert_eq!(d.recs.len(), 5);
        assert_eq!(d.recs[1].children, [2, 3]);
        assert_eq!(d.recs[0].children, [1, 4]);
        assert_eq!(d.recs[2].kind, 2);
        assert_eq!(d.additional[1].props.get("OwnerIndex"), Some("0"));
        assert_eq!(d.additional[0].children, [1, 2]);
        assert_eq!(d.additional[0].owner, None);
        assert_eq!(d.additional[3].owner, None, "free");
        assert_eq!(d.fonts[&1], 10);
    }

    #[test]
    fn a_part_takes_its_own_parts_pins_and_their_tips() {
        let d = read(&schdoc(
            &[
                SHEET,
                "|RECORD=1|LibReference=U|PartCount=3|CurrentPartId=2|UniqueID=BBBB|Location.X=50|Location.Y=60",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=1|Location.X=0|Location.Y=0|PinLength=10|Designator=1",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=1|Location.X=0|Location.Y=10|PinLength=10|Designator=2",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=2|Location.X=100|Location.Y=200|PinLength=30|PinConglomerate=34|Designator=3",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=2|Location.X=100|Location.X_Frac=50000|Location.Y=210|PinLength=30|PinConglomerate=1|Designator=4",
                "|RECORD=6|OwnerIndex=1|OwnerPartId=0|LocationCount=2|X1=0|Y1=0|X2=1|Y2=1",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=2|OwnerPartDisplayMode=1|Location.X=0|Location.Y=0|Designator=5",
                "|RECORD=34|OwnerIndex=1|Text=U3",
                "|RECORD=2|OwnerIndex=1|OwnerPartId=2|IsHidden=T|HiddenNetName=VCC|Location.X=9|Location.Y=9|Designator=6",
            ],
            None,
        ))
        .unwrap();
        let p = &parts(&d)[0];
        assert_eq!((p.part, p.parts), (2, 2));
        assert_eq!(p.designator, "U3");
        assert_eq!(p.at, [5_000_000, 6_000_000]);
        let nums: Vec<&str> = p.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(nums, ["3", "4", "6"]);
        assert_eq!(p.pins[0].tip, [70 * 100_000, 200 * 100_000]);
        assert_eq!(p.pins[1].tip, [100 * 100_000 + 50_000, 240 * 100_000]);
        assert_eq!(p.pins[2].hidden_net.as_deref(), Some("VCC"));
        assert!(p.children.contains(&6), "the graphic of every part");
        assert!(!p.children.contains(&7), "another display mode");
    }

    #[test]
    fn a_long_chain_of_owners_reads_in_its_length() {
        // 100,000 records, each owned by the one before: the loop check
        // walks each chain once (it walked every chain to the sheet,
        // 10^10 steps). `parts::descendants` takes the chain on a stack
        // of its own (its test).
        const N: usize = 100_000;
        let mut recs: Vec<String> = vec![
            "|RECORD=31".into(),
            "|RECORD=1|LibReference=R|UniqueID=U|PartCount=2|CurrentPartId=1".into(),
        ];
        for i in 2..N {
            recs.push(format!("|RECORD=4|OwnerIndex={}|Text=x", i - 1));
        }
        let r: Vec<&str> = recs.iter().map(String::as_str).collect();
        let t = std::time::Instant::now();
        let doc = read(&schdoc(&r, None)).unwrap();
        let p = parts(&doc);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].children, [2], "its own child");
        assert!(
            t.elapsed() < std::time::Duration::from_secs(60),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn a_bad_owner_or_count_is_refused() {
        let e = read(&schdoc(&[SHEET, "|RECORD=4|OwnerIndex=99"], None)).unwrap_err();
        assert_eq!(e.reason, "owner");
        let e = read(&schdoc(
            &[SHEET, "|RECORD=4|OwnerIndex=2", "|RECORD=4|OwnerIndex=1"],
            None,
        ))
        .unwrap_err();
        assert_eq!(e.reason, "owner");
        let mut b = ryu_cfb::testing::Builder::default();
        let mut data = text_record(
            b"|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|Weight=5",
        );
        for r in [SHEET, "|RECORD=4", "|RECORD=4", "|RECORD=4"] {
            data.extend(text_record(r.as_bytes()));
        }
        b.stream("FileHeader", &data);
        assert_eq!(read(&b.build()).unwrap_err().reason, "count");
        let e = read(&schdoc(&["|RECORD=4"], None)).unwrap_err();
        assert_eq!(e.reason, "record");
    }

    #[test]
    fn old_files_upper_case_keys_read_alike() {
        let d = read(&schdoc(
            &[
                SHEET,
                "|RECORD=1|LIBREFERENCE=R",
                "|RECORD=34|OWNERINDEX=1|TEXT=R1",
            ],
            None,
        ))
        .unwrap();
        assert_eq!(d.recs[1].children, [2]);
        assert_eq!(d.recs[1].props.get("LibReference"), Some("R"));
    }
}
