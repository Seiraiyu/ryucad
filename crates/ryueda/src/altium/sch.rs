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
    for i in 1..n {
        let mut at = i;
        let mut steps = 0;
        while let Some(o) = recs[at].owner.filter(|_| at != 0) {
            at = o;
            steps += 1;
            if steps > n {
                return Err(Bad::new(
                    name,
                    i,
                    "owner",
                    format!("record {i}'s owners go round in a loop"),
                ));
            }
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
    let mut text = Text::default();
    let recs = stream_recs(&c, "FileHeader", &mut text, true)?;
    if recs.first().map(|r| r.kind) != Some(31) {
        return Err(Bad::new(
            "FileHeader",
            0,
            "record",
            "the first record isn't the sheet",
        ));
    }
    let additional = if c.find("Additional").is_some() {
        let mut a = stream_recs(&c, "Additional", &mut text, false)?;
        // `Additional`'s owners are its own records; one with no
        // `OwnerIndexAdditionalList` and no owner is free.
        for r in &mut a {
            if r.props.get("OwnerIndex").is_none() {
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
            ]),
        ))
        .unwrap();
        assert_eq!(d.recs.len(), 5);
        assert_eq!(d.recs[1].children, [2, 3]);
        assert_eq!(d.recs[0].children, [1, 4]);
        assert_eq!(d.recs[2].kind, 2);
        assert_eq!(d.additional[1].props.get("OwnerIndex"), Some("0"));
        assert_eq!(d.additional[0].children, [1]);
        assert_eq!(d.additional[0].owner, None);
        assert_eq!(d.fonts[&1], 10);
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
