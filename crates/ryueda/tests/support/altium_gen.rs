//! Altium libraries written by our own writer (ryueda 11.C): no
//! third-party Altium file is committed. `Ryu_Test.SchLib`,
//! `Ryu_Test.PcbLib` and `Ryu_Test.IntLib` in the layouts plan 1211's
//! tables give (AltiumSharp, MIT; python-altium, WTFPL), over ryu-cfb's
//! test-only writer.

#![allow(dead_code)]

use ryu_cfb::testing::Builder;
use std::path::{Path, PathBuf};

/// A text record: its length, the `|K=V|` text and a NUL (flag 0).
pub fn text(b: &[u8]) -> Vec<u8> {
    let mut out = ((b.len() + 1) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out.push(0);
    out
}

/// A binary pin record (flag 1): its unit, electrical type, orientation
/// and flags, length and body end in 10 mil units, name and number.
#[allow(clippy::too_many_arguments)]
pub fn pin(
    part: i16,
    electrical: u8,
    cong: u8,
    len: i16,
    x: i16,
    y: i16,
    name: &str,
    num: &str,
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&2i32.to_le_bytes());
    b.push(0);
    b.extend_from_slice(&part.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 0, 0]);
    b.push(0);
    b.push(1);
    b.push(electrical);
    b.push(cong);
    b.extend_from_slice(&len.to_le_bytes());
    b.extend_from_slice(&x.to_le_bytes());
    b.extend_from_slice(&y.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    for s in [name, num, "", "|&|", ""] {
        b.push(s.len() as u8);
        b.extend_from_slice(s.as_bytes());
    }
    let mut out = ((b.len() as u32) | 0x0100_0000).to_le_bytes().to_vec();
    out.extend_from_slice(&b);
    out
}

fn block(b: &[u8]) -> Vec<u8> {
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out
}

fn string_block(s: &str) -> Vec<u8> {
    let mut b = vec![s.len() as u8];
    b.extend_from_slice(s.as_bytes());
    block(&b)
}

fn params_block(s: &str) -> Vec<u8> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    block(&b)
}

fn prefix(layer: u8) -> Vec<u8> {
    let mut b = vec![layer, 0x0C, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    b.extend_from_slice(&[0; 4]);
    b
}

fn i32s(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Millimetres in Altium's units (1/10,000 mil), rounded to a unit.
pub fn mm(v: f64) -> i32 {
    (v * 1_000_000.0 / 2.54).round() as i32
}

pub fn track(layer: u8, a: [i32; 2], b: [i32; 2], w: i32) -> Vec<u8> {
    let mut x = prefix(layer);
    x.extend(i32s(&[a[0], a[1], b[0], b[1], w]));
    x.resize(45, 0);
    let mut out = vec![4];
    out.extend(block(&x));
    out
}

pub fn region(layer: u8, params: &str, pts: &[[f64; 2]]) -> Vec<u8> {
    let mut x = prefix(layer);
    x.push(0);
    x.extend(0u16.to_le_bytes());
    x.extend([0, 0]);
    x.extend(params_block(params));
    x.extend((pts.len() as u32).to_le_bytes());
    for p in pts {
        x.extend(p[0].to_le_bytes());
        x.extend(p[1].to_le_bytes());
    }
    let mut out = vec![11];
    out.extend(block(&x));
    out
}

pub fn body(layer: u8, params: &str) -> Vec<u8> {
    let mut x = prefix(layer);
    x.extend([0; 5]);
    x.extend(params_block(params));
    x.extend(0u32.to_le_bytes());
    let mut out = vec![12];
    out.extend(block(&x));
    out
}

pub fn label(layer: u8, at: [i32; 2], h: i32, s: &str) -> Vec<u8> {
    let mut x = prefix(layer);
    x.extend(i32s(&[at[0], at[1], h]));
    x.extend([0, 0]);
    x.extend(0f64.to_le_bytes());
    x.push(0);
    x.extend(i32s(&[mm(0.15)]));
    x.resize(115, 0);
    x.extend(i32s(&[-1]));
    x.resize(230, 0);
    let mut out = vec![5];
    out.extend(block(&x));
    out.extend(string_block(s));
    out
}

/// A pad, with its size-and-shape block when `sr6` says: (hole shape,
/// slot length, hole rotation, rounded-rect percent).
#[allow(clippy::too_many_arguments)]
pub fn pad(
    name: &str,
    layer: u8,
    at: [i32; 2],
    size: [i32; 2],
    hole: i32,
    shape: u8,
    plated: bool,
    sr6: Option<(u8, i32, f64, Option<u8>)>,
) -> Vec<u8> {
    let mut m = prefix(layer);
    m.extend(i32s(&[
        at[0], at[1], size[0], size[1], size[0], size[1], size[0], size[1], hole,
    ]));
    m.extend([shape, shape, shape]);
    m.extend(0f64.to_le_bytes());
    m.push(u8::from(plated));
    m.push(0);
    m.push(0);
    m.resize(120, 0);
    let mut out = vec![2];
    out.extend(string_block(name));
    out.extend(string_block(""));
    out.extend(string_block("|&|0"));
    out.extend(block(&[0]));
    out.extend(block(&m));
    match sr6 {
        None => out.extend(block(&[])),
        Some((hs, slot, rot, rr)) => {
            let mut s = vec![0u8; 596];
            s[262] = hs;
            s[263..267].copy_from_slice(&slot.to_le_bytes());
            s[267..275].copy_from_slice(&rot.to_le_bytes());
            if let Some(pct) = rr {
                s[531] = 1;
                s[532] = 9;
                s[564] = pct;
            }
            out.extend(block(&s));
        }
    }
    out
}

const HEADER: &[u8] = b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|FontIdCount=1|Size1=10";
pub const LONG: &str = "A VERY LONG COMPONENT NAME THAT NEEDS SECTIONKEYS";

/// `Ryu_Test.SchLib`'s bytes: NAND2 (two units, power pins on both),
/// R (an alias, a comment and maker data) and a component whose name
/// needs SectionKeys and whose text is UTF-8 and Windows-1252.
pub fn schlib() -> Vec<u8> {
    let mut b = Builder::default();
    let mut head = HEADER.to_vec();
    head.extend_from_slice(
        format!(
            "|CompCount=3|LibRef0=NAND2|PartCount0=3|LibRef1=R|PartCount1=2|AliasCount1=1|Comp1Alias0=R_ALT|LibRef2={LONG}|PartCount2=2"
        )
        .as_bytes(),
    );
    b.stream("FileHeader", &text(&head));
    b.stream(
        "SectionKeys",
        &text(format!("|KeyCount=1|LibRef0={LONG}|SectionKey0=LONGNAME").as_bytes()),
    );
    let mut nand = vec![
        text(b"|RECORD=1|LibReference=NAND2|ComponentDescription=Quad 2-input NAND|PartCount=3"),
        text(b"|RECORD=34|Text=U?|Name=Designator|OwnerPartId=-1"),
        text(b"|RECORD=41|Name=Comment|Text=74HC00|OwnerPartId=-1"),
    ];
    for unit in [1i16, 2] {
        let u = unit.to_string();
        nand.push(text(format!("|RECORD=14|OwnerPartId={u}|Location.X=-20|Location.Y=-30|Corner.X=20|Corner.Y=30|IsSolid=T").as_bytes()));
        nand.push(text(
            format!(
                "|RECORD=12|OwnerPartId={u}|Location.X=20|Radius=10|StartAngle=270|EndAngle=90"
            )
            .as_bytes(),
        ));
        nand.push(text(
            format!(
                "|RECORD=6|OwnerPartId={u}|LocationCount=3|X1=-20|Y1=10|X2=-10|Y2=0|X3=-20|Y3=-10"
            )
            .as_bytes(),
        ));
        nand.push(text(
            format!("|RECORD=4|OwnerPartId={u}|Text=&|FontID=1|Location.X=-5|Location.Y=-5")
                .as_bytes(),
        ));
        let base = (unit - 1) * 3;
        nand.push(pin(unit, 0, 2, 20, -20, 10, "A", &(base + 1).to_string()));
        nand.push(pin(unit, 0, 2, 20, -20, -10, "B", &(base + 2).to_string()));
        nand.push(pin(unit, 2, 0, 20, 30, 0, r"Y\", &(base + 3).to_string()));
    }
    nand.push(text(b"|RECORD=7|OwnerPartId=0|LocationCount=3|X1=-30|Y1=-30|X2=-25|Y2=-25|X3=-30|Y3=-25|IsSolid=T"));
    nand.push(text(
        b"|RECORD=5|OwnerPartId=0|LocationCount=4|X1=0|Y1=40|X2=5|Y2=45|X3=10|Y3=45|X4=15|Y4=40",
    ));
    nand.push(text(b"|RECORD=9|Radius=5"));
    nand.push(pin(0, 7, 3, 20, 0, -30, "GND", "7"));
    nand.push(pin(0, 7, 1, 20, 0, 30, "VCC", "14"));
    nand.push(text(b"|RECORD=44"));
    nand.push(text(
        b"|RECORD=45|ModelName=SOIC-14|ModelType=PCBLIB|IsCurrent=T",
    ));
    nand.push(text(b"|RECORD=45|ModelName=NAND2|ModelType=SIM"));
    b.stream("NAND2/Data", &nand.concat());
    let r = [
        text(b"|RECORD=1|LibReference=R|ComponentDescription=Resistor|PartCount=2"),
        text(b"|RECORD=34|Text=R?|Name=Designator|OwnerPartId=-1"),
        text(b"|RECORD=41|Name=Comment|Text=10k|OwnerPartId=-1"),
        text(b"|RECORD=41|Name=Manufacturer|Text=Yageo|OwnerPartId=-1"),
        text(b"|RECORD=41|Name=Manufacturer Part Number|Text=RC0402FR-0710KL|OwnerPartId=-1"),
        text(b"|RECORD=14|OwnerPartId=1|Location.X=-10|Location.Y=-4|Corner.X=10|Corner.Y=4"),
        pin(1, 4, 2, 10, -10, 0, "~", "1"),
        pin(1, 4, 0, 10, 10, 0, "~", "2"),
        text(b"|RECORD=44"),
        text(b"|RECORD=45|ModelName=R0402|ModelType=PCBLIB|IsCurrent=T"),
    ]
    .concat();
    b.stream("R/Data", &r);
    let mut long = text(
        format!("|RECORD=1|LibReference={LONG}|ComponentDescription=Thermistor|PartCount=2")
            .as_bytes(),
    );
    long.extend(text(b"|RECORD=34|Text=TH?|Name=Designator|OwnerPartId=-1"));
    long.extend(text(
        "|RECORD=41|Name=Range|%UTF8%Text=-40\u{b0}C|Text=-40?C|OwnerPartId=-1".as_bytes(),
    ));
    long.extend(text(
        b"|RECORD=41|Name=Tolerance|Text=\xB11%|OwnerPartId=-1",
    ));
    long.extend(pin(1, 4, 2, 10, -10, 0, "~", "1"));
    long.extend(pin(1, 4, 0, 10, 10, 0, "~", "2"));
    long.extend(text(b"|RECORD=13|OwnerPartId=1|Location.X=-10|Corner.X=10"));
    b.stream("LONGNAME/Data", &long);
    b.stream("Storage", &text(b"|HEADER=Icon storage"));
    b.build()
}

/// `Ryu_Test.PcbLib`'s bytes: R0402, SOIC-14 (rounded pads, a keep-out
/// region, a body with the embedded `box_1x2x3.step`), TO-220 (a slot)
/// and NPTH (an unplated hole).
pub fn pcblib(step: &[u8]) -> Vec<u8> {
    let mut b = Builder::default();
    let mut head = vec![27, 0, 0, 0, 27];
    head.extend_from_slice(b"PCB 6.0 Binary Library File");
    head.extend_from_slice(&5.01f64.to_le_bytes());
    head.extend(string_block("RYUTESTS"));
    b.stream("FileHeader", &head);
    let r0402 = [
        pad("1", 1, [mm(-0.5), 0], [mm(0.6), mm(0.6)], 0, 2, true, None),
        pad("2", 1, [mm(0.5), 0], [mm(0.6), mm(0.6)], 0, 2, true, None),
        track(33, [mm(-0.9), mm(0.5)], [mm(0.9), mm(0.5)], mm(0.12)),
        track(33, [mm(-0.9), mm(-0.5)], [mm(0.9), mm(-0.5)], mm(0.12)),
        label(33, [0, mm(1.2)], mm(1.0), ".Designator"),
    ]
    .concat();
    let mut soic = Vec::new();
    for k in 0..7 {
        let y = mm(3.81 - 1.27 * f64::from(k));
        soic.extend(pad(
            &(k + 1).to_string(),
            1,
            [mm(-2.7), y],
            [mm(1.5), mm(0.6)],
            0,
            2,
            true,
            Some((0, 0, 0.0, Some(25))),
        ));
        soic.extend(pad(
            &(14 - k).to_string(),
            1,
            [mm(2.7), y],
            [mm(1.5), mm(0.6)],
            0,
            2,
            true,
            Some((0, 0, 0.0, Some(25))),
        ));
    }
    let u = |v: f64| v * 1_000_000.0 / 2.54;
    soic.extend(region(
        56,
        "|KIND=0|V7_LAYER=KEEPOUT",
        &[
            [u(-1.0), u(-1.0)],
            [u(1.0), u(-1.0)],
            [u(1.0), u(1.0)],
            [u(-1.0), u(1.0)],
        ],
    ));
    soic.extend(track(69, [mm(-2.0), mm(4.4)], [mm(2.0), mm(4.4)], mm(0.1)));
    soic.extend(body(60, "|V7_LAYER=MECHANICAL4|MODELID={RYU-BOX}|MODEL.EMBED=TRUE|MODEL.3D.ROTZ=90|MODEL.3D.DZ=0mil|OVERALLHEIGHT=1.75mm"));
    let to220 = [
        pad(
            "1",
            74,
            [mm(-2.54), 0],
            [mm(1.8), mm(1.8)],
            mm(1.0),
            1,
            true,
            None,
        ),
        pad(
            "2",
            74,
            [0, 0],
            [mm(1.8), mm(3.0)],
            mm(1.0),
            1,
            true,
            Some((2, mm(2.0), 90.0, None)),
        ),
        pad(
            "3",
            74,
            [mm(2.54), 0],
            [mm(1.8), mm(1.8)],
            mm(1.0),
            2,
            true,
            None,
        ),
    ]
    .concat();
    let npth = pad("", 74, [0, 0], [mm(3.2), mm(3.2)], mm(3.2), 1, false, None);
    let fps: [(&str, Vec<u8>, &str); 4] = [
        (
            "R0402",
            r0402,
            "|PATTERN=R0402|HEIGHT=0.35mm|DESCRIPTION=0402 chip",
        ),
        ("SOIC-14", soic, "|PATTERN=SOIC-14|DESCRIPTION=SOIC 14 pins"),
        ("TO-220", to220, "|PATTERN=TO-220|HEIGHT=9mm"),
        ("NPTH", npth, "|PATTERN=NPTH"),
    ];
    let mut data = params_block("|KIND=Protel_Advanced_PCB_Library");
    data.extend((fps.len() as u32).to_le_bytes());
    for (name, ..) in &fps {
        data.extend(string_block(name));
    }
    b.stream("Library/Data", &data);
    for (name, prims, params) in &fps {
        let mut d = string_block(name);
        d.extend_from_slice(prims);
        b.stream(&format!("{name}/Data"), &d);
        b.stream(&format!("{name}/Parameters"), &params_block(params));
    }
    let mut m = b"EMBED=TRUE|ID={RYU-BOX}|NAME=box_1x2x3.step|ROTX=0|ROTY=0|ROTZ=0|DZ=0".to_vec();
    m.push(0);
    let mut mdata = (m.len() as u32).to_le_bytes().to_vec();
    mdata.extend(m);
    b.stream("Library/Models/Header", &1u32.to_le_bytes());
    b.stream("Library/Models/Data", &mdata);
    b.stream(
        "Library/Models/0",
        &miniz_oxide::deflate::compress_to_vec_zlib(step, 6),
    );
    b.build()
}

/// `Ryu_Test.IntLib`'s bytes: both, one zlib-compressed, one raw.
pub fn intlib(step: &[u8]) -> Vec<u8> {
    let mut b = Builder::default();
    let mut sch = vec![2];
    sch.extend(miniz_oxide::deflate::compress_to_vec_zlib(&schlib(), 6));
    let mut pcb = vec![0];
    pcb.extend(pcblib(step));
    b.stream("SchLib/0.schlib", &sch);
    b.stream("PCBLib/0.pcblib", &pcb);
    b.stream("Version.Txt", &[0, 2, 0, 0, 0]);
    b.build()
}

/// The three files in `dir`, with `tests/data/models/box_1x2x3.step` as
/// the model: SchLib, PcbLib and IntLib's paths.
pub fn write(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    std::fs::create_dir_all(dir).unwrap();
    let step = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
    )
    .unwrap();
    let paths = (
        dir.join("Ryu_Test.SchLib"),
        dir.join("Ryu_Test.PcbLib"),
        dir.join("Ryu_Test.IntLib"),
    );
    std::fs::write(&paths.0, schlib()).unwrap();
    std::fs::write(&paths.1, pcblib(&step)).unwrap();
    std::fs::write(&paths.2, intlib(&step)).unwrap();
    paths
}
