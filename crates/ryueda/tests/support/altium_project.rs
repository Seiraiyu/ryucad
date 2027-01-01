//! Altium projects written by our own writer (ryueda 11.D), in the
//! layouts plan 1215 reads (AltiumSharp, MIT; python-altium, WTFPL;
//! observed): no third-party Altium file is committed. A top sheet places
//! `channels` sheet symbols of one child sheet in a chain, each child a
//! series string of `parts` resistors between ports `IN` and `OUT`; the
//! chain runs from a power port `+3V3` to `GND`; a net class directive
//! sits on each child's `IN` wire. The board places every resistor
//! (their pads on their nets), tracks between them, a via, a GND plane,
//! a GND pour, rules and one embedded model.

#![allow(dead_code)]

use ryu_cfb::testing::Builder;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What to write.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub channels: u32,
    pub parts: u32,
    /// `HierarchyMode`: 0, 1, 2 or 3.
    pub scope: u8,
    pub board: bool,
    /// Every resistor's value (`1k` in the fixture).
    pub value: &'static str,
    /// The board's tracks' width, mil (10 in the fixture).
    pub track_mil: i64,
}

/// A text record framed: its payload and a NUL.
fn rec(s: &str) -> Vec<u8> {
    let mut out = ((s.len() + 1) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    out
}

/// A SchDoc of `recs` (after its header).
fn schdoc(recs: &[String]) -> Vec<u8> {
    let mut b = Builder::default();
    let mut data = rec(&format!(
        "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|Weight={}",
        recs.len()
    ));
    for r in recs {
        data.extend(rec(r));
    }
    b.stream("FileHeader", &data);
    b.build()
}

/// The designator of resistor `j` of channel `k`.
pub fn des(j: u32, k: u32) -> String {
    format!("R{j}_S{k}")
}

/// The child sheet: `IN` port, `parts` resistors in series, `OUT` port.
fn chan(parts: u32, value: &str, ports: bool) -> Vec<u8> {
    let mut r: Vec<String> = vec!["|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into()];
    let last = 200 + (i64::from(parts) - 1) * 100 + 40;
    if ports {
        r.push("|RECORD=18|Location.X=100|Location.Y=500|Width=50|Name=IN|IOType=2".into());
    }
    r.push("|RECORD=27|LocationCount=2|X1=150|Y1=500|X2=200|Y2=500".into());
    for j in 1..=parts {
        let x0 = 200 + (i64::from(j) - 1) * 100;
        let i = r.len();
        r.push(format!(
            "|RECORD=1|LibReference=R|SourceLibraryName=Gen.SchLib|UniqueID=R{j:07}|PartCount=2|CurrentPartId=1|Location.X={}|Location.Y=500",
            x0 + 20
        ));
        r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=500|PinLength=10|PinConglomerate=2|Designator=1|Name=1|Electrical=4", x0 + 10));
        r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=500|PinLength=10|PinConglomerate=0|Designator=2|Name=2|Electrical=4", x0 + 30));
        r.push(format!("|RECORD=14|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=495|Corner.X={}|Corner.Y=505", x0 + 10, x0 + 30));
        r.push(format!(
            "|RECORD=34|OwnerIndex={i}|Text=R{j}|Name=Designator"
        ));
        r.push(format!("|RECORD=41|OwnerIndex={i}|Name=Value|Text={value}"));
        let list = r.len();
        r.push(format!("|RECORD=44|OwnerIndex={i}"));
        r.push(format!(
            "|RECORD=45|OwnerIndex={list}|ModelName=R0402|ModelType=PCBLIB|IsCurrent=T"
        ));
        if j < parts {
            r.push(format!(
                "|RECORD=27|LocationCount=2|X1={}|Y1=500|X2={}|Y2=500",
                x0 + 40,
                x0 + 100
            ));
        }
    }
    r.push(format!(
        "|RECORD=27|LocationCount=2|X1={last}|Y1=500|X2={}|Y2=500",
        last + 60
    ));
    if ports {
        r.push(format!(
            "|RECORD=18|Location.X={}|Location.Y=500|Width=50|Name=OUT|IOType=1",
            last + 60
        ));
    }
    // A class directive on IN's wire.
    let i = r.len();
    r.push("|RECORD=43|Location.X=175|Location.Y=500".into());
    r.push(format!("|RECORD=41|OwnerIndex={i}|Name=ClassName|Text=SIG"));
    schdoc(&r)
}

/// The top sheet: the channels' sheet symbols chained from `+3V3` to
/// `GND`.
fn top(channels: u32, entries: bool) -> Vec<u8> {
    let mut r: Vec<String> = vec!["|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into()];
    for k in 1..=channels {
        let x = 200 * i64::from(k);
        let i = r.len();
        r.push(format!(
            "|RECORD=15|Location.X={x}|Location.Y=1000|XSize=100|YSize=60|UniqueID=S{k:07}"
        ));
        r.push(format!("|RECORD=32|OwnerIndex={i}|Text=S{k}"));
        r.push(format!("|RECORD=33|OwnerIndex={i}|Text=chan.SchDoc"));
        if entries {
            r.push(format!(
                "|RECORD=16|OwnerIndex={i}|Name=IN|DistanceFromTop=2|IOType=2"
            ));
            r.push(format!(
                "|RECORD=16|OwnerIndex={i}|Name=OUT|Side=1|DistanceFromTop=2|IOType=1"
            ));
        }
        let from = if k == 1 { x - 50 } else { x - 100 };
        r.push(format!(
            "|RECORD=27|LocationCount=2|X1={from}|Y1=980|X2={x}|Y2=980"
        ));
    }
    r.push("|RECORD=17|Location.X=150|Location.Y=980|Text=+3V3".into());
    let end = 200 * i64::from(channels) + 100;
    r.push(format!(
        "|RECORD=27|LocationCount=2|X1={end}|Y1=980|X2={}|Y2=980",
        end + 50
    ));
    r.push(format!(
        "|RECORD=17|Location.X={}|Location.Y=980|Text=GND",
        end + 50
    ));
    schdoc(&r)
}

/// The netlist Altium compiles: each net's pins, `designator.pin`.
pub fn netlist(spec: &Spec) -> BTreeSet<BTreeSet<String>> {
    let (n, p) = (spec.channels, spec.parts);
    let mut out = BTreeSet::new();
    let pin = |j: u32, k: u32, x: u32| format!("{}.{x}", des(j, k));
    out.insert([pin(1, 1, 1)].into());
    for k in 1..=n {
        for j in 1..p {
            out.insert([pin(j, k, 2), pin(j + 1, k, 1)].into());
        }
        if k < n {
            out.insert([pin(p, k, 2), pin(1, k + 1, 1)].into());
        }
    }
    out.insert([pin(p, n, 2)].into());
    out
}

// The board's binary records.

fn block(b: &[u8]) -> Vec<u8> {
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out
}

fn string_block(s: &str) -> Vec<u8> {
    let mut v = vec![s.len() as u8];
    v.extend_from_slice(s.as_bytes());
    block(&v)
}

fn prefix(layer: u8, net: u16, comp: u16, len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    b[0] = layer;
    b[1..3].copy_from_slice(&0x000Cu16.to_le_bytes());
    b[3..5].copy_from_slice(&net.to_le_bytes());
    b[5..7].copy_from_slice(&0xFFFFu16.to_le_bytes());
    b[7..9].copy_from_slice(&comp.to_le_bytes());
    b[9..13].copy_from_slice(&[0xFF; 4]);
    b
}

fn put(b: &mut [u8], at: usize, v: &[i32]) {
    for (k, x) in v.iter().enumerate() {
        b[at + 4 * k..at + 4 * k + 4].copy_from_slice(&x.to_le_bytes());
    }
}

/// An SMD pad on the top, of `comp`, on `net`.
fn pad(name: &str, at: [i32; 2], comp: u16, net: u16) -> Vec<u8> {
    let mut m = prefix(1, net, comp, 120);
    put(
        &mut m,
        13,
        &[
            at[0], at[1], 200_000, 240_000, 200_000, 240_000, 200_000, 240_000, 0,
        ],
    );
    m[49..52].copy_from_slice(&[2, 2, 2]);
    let mut out = vec![2];
    out.extend(string_block(name));
    out.extend(string_block(""));
    out.extend(string_block("|&|0"));
    out.extend(block(&[0]));
    out.extend(block(&m));
    out.extend(block(&[]));
    out
}

fn track(layer: u8, net: u16, comp: u16, a: [i32; 2], b: [i32; 2], w: i32) -> Vec<u8> {
    let mut m = prefix(layer, net, comp, 49);
    put(&mut m, 13, &[a[0], a[1], b[0], b[1], w]);
    let mut out = vec![4];
    out.extend(block(&m));
    out
}

fn via(net: u16, c: [i32; 2]) -> Vec<u8> {
    let mut m = prefix(74, net, 0xFFFF, 209);
    put(&mut m, 13, &[c[0], c[1], 240_000, 120_000]);
    m[29] = 1;
    m[30] = 32;
    let mut out = vec![3];
    out.extend(block(&m));
    out
}

fn designator(comp: u16, at: [i32; 2], s: &str) -> Vec<u8> {
    let mut m = prefix(33, 0xFFFF, comp, 252);
    put(&mut m, 13, &[at[0], at[1], 600_000]);
    m[41] = 1;
    m[115..119].copy_from_slice(&(-1i32).to_le_bytes());
    let mut out = vec![5];
    out.extend(block(&m));
    out.extend(string_block(s));
    out
}

fn body(comp: u16, params: &str) -> Vec<u8> {
    let mut m = prefix(57, 0xFFFF, comp, 18);
    let mut p = params.as_bytes().to_vec();
    p.push(0);
    m.extend(block(&p));
    m.extend(0u32.to_le_bytes());
    let mut out = vec![12];
    out.extend(block(&m));
    out
}

fn props(recs: &[String]) -> Vec<u8> {
    recs.iter().flat_map(|r| rec(r)).collect()
}

/// Altium's model checksum (as `altium::board::model_checksum`).
fn checksum(b: &[u8]) -> u32 {
    let mut s: u32 = 0;
    for (i, &x) in b.iter().enumerate() {
        s = s.wrapping_add(u32::from(x).wrapping_mul(if i == 0 { 1 } else { i as u32 }));
    }
    s
}

/// The board: a resistor every 200 mil, rows of `parts`.
fn board(spec: &Spec, step: &[u8]) -> Vec<u8> {
    ruled_board(spec, step, None, &[])
}

/// Six copper layers, the inner four named `Inner 1` to `Inner 4`, with
/// `rules` after the fixture's (ryueda 16.J) and `more` tracks.
fn ruled_board(spec: &Spec, step: &[u8], rules: Option<&[&str]>, more: &[Drawn]) -> Vec<u8> {
    let nets: Vec<BTreeSet<String>> = netlist(spec).into_iter().collect();
    let net_of = |pin: &str| {
        nets.iter()
            .position(|n| n.contains(pin))
            .expect("every pin") as u16
    };
    let net_name = |i: usize| -> String {
        let n = &nets[i];
        if n.contains(&format!("{}.1", des(1, 1))) {
            "+3V3".into()
        } else if n.contains(&format!("{}.2", des(spec.parts, spec.channels))) {
            "GND".into()
        } else {
            format!("NET{}", n.iter().next().expect("a pin").replace('.', "_"))
        }
    };
    let gnd = nets
        .iter()
        .position(|n| n.contains(&format!("{}.2", des(spec.parts, spec.channels))))
        .expect("GND") as u16;
    let (w, h) = (
        200 * i64::from(spec.parts) + 400,
        200 * i64::from(spec.channels) + 400,
    );
    let stack = if rules.is_some() {
        let mut s = String::from("|LAYER1NEXT=2|LAYER1DIELHEIGHT=5mil|LAYER1COPTHICK=1.4mil");
        for k in 2..=5 {
            let next = if k == 5 { 32 } else { k + 1 };
            s.push_str(&format!(
                "|LAYER{k}NAME=Inner {}|LAYER{k}NEXT={next}|LAYER{k}DIELHEIGHT=10mil|LAYER{k}COPTHICK=1.4mil",
                k - 1
            ));
        }
        s
    } else {
        "|LAYER1NEXT=39|LAYER39NEXT=32|PLANE1NETNAME=GND|LAYER1DIELHEIGHT=5mil|LAYER39DIELHEIGHT=50mil|LAYER1COPTHICK=1.4mil|LAYER39COPTHICK=1.4mil".to_owned()
    };
    let mut b = Builder::default();
    b.stream(
        "Board6/Data",
        &props(&[format!(
            "{stack}|LAYER32COPTHICK=1.4mil|KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1={w}mil|VY1=0mil|KIND2=0|VX2={w}mil|VY2={h}mil|KIND3=0|VX3=0mil|VY3={h}mil"
        )]),
    );
    b.stream(
        "Nets6/Data",
        &props(
            &(0..nets.len())
                .map(|i| format!("|NAME={}", net_name(i)))
                .collect::<Vec<_>>(),
        ),
    );
    let mut comps = Vec::new();
    let (mut pads, mut tracks, mut texts) = (Vec::new(), Vec::new(), Vec::new());
    let mil = |v: i64| (v * 10_000) as i32;
    let mut ci: u16 = 0;
    for k in 1..=spec.channels {
        for j in 1..=spec.parts {
            let (x, y) = (200 * i64::from(j), 200 * i64::from(k));
            comps.push(format!(
                "|PATTERN=R0402|SOURCEDESIGNATOR=R{j}|SOURCEUNIQUEID=\\S{k:07}\\R{j:07}|SOURCEHIERARCHICALPATH=Top\\S{k}|X={x}mil|Y={y}mil|ROTATION= 0.00000000000000E+0000|LAYER=TOP|NAMEON=TRUE|HEIGHT=20mil"
            ));
            let d = des(j, k);
            pads.extend(pad(
                "1",
                [mil(x - 20), mil(y)],
                ci,
                net_of(&format!("{d}.1")),
            ));
            pads.extend(pad(
                "2",
                [mil(x + 20), mil(y)],
                ci,
                net_of(&format!("{d}.2")),
            ));
            texts.extend(designator(ci, [mil(x - 20), mil(y + 40)], &d));
            tracks.extend(track(
                33,
                0xFFFF,
                ci,
                [mil(x - 40), mil(y - 20)],
                [mil(x + 40), mil(y - 20)],
                mil(5),
            ));
            if j < spec.parts {
                let n = net_of(&format!("{d}.2"));
                tracks.extend(track(
                    1,
                    n,
                    0xFFFF,
                    [mil(x + 20), mil(y)],
                    [mil(x + 180), mil(y)],
                    mil(spec.track_mil),
                ));
            }
            ci += 1;
        }
    }
    for (layer, pin, a, e, w) in more {
        tracks.extend(track(*layer, net_of(pin), 0xFFFF, *a, *e, *w));
    }
    b.stream("Components6/Data", &props(&comps));
    b.stream("Pads6/Data", &pads);
    b.stream("Tracks6/Data", &tracks);
    b.stream("Texts6/Data", &texts);
    let first = net_of(&format!("{}.2", des(1, 1)));
    b.stream("Vias6/Data", &via(first, [mil(300), mil(200)]));
    b.stream(
        "Polygons6/Data",
        &props(&[format!(
            "|LAYER=BOTTOM|NET={gnd}|POLYGONTYPE=Polygon|HATCHSTYLE=Solid|POURINDEX=0|REMOVEDEAD=TRUE|UNIQUEID=GNDPOUR|KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1={w}mil|VY1=0mil|KIND2=0|VX2={w}mil|VY2={h}mil|KIND3=0|VX3=0mil|VY3={h}mil"
        )]),
    );
    let extra = rules.unwrap_or_default();
    let mut rules = Vec::new();
    for r in [
        "|RULEKIND=Clearance|NAME=Clearance|PRIORITY=5|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=6mil",
        "|RULEKIND=Width|NAME=Width|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|MINLIMIT=8mil|PREFEREDWIDTH=10mil|MAXLIMIT=40mil",
        "|RULEKIND=RoutingVias|NAME=RoutingVias|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|WIDTH=24mil|HOLEWIDTH=12mil",
        "|RULEKIND=PolygonConnect|NAME=PolygonConnect|PRIORITY=5|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|AIRGAPWIDTH=10mil|RELIEFCONDUCTORWIDTH=10mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=45 Degree",
        "|RULEKIND=PlaneConnect|NAME=PlaneConnect|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|PLANECONNECTSTYLE=Relief|RELIEFAIRGAP=10mil|RELIEFCONDUCTORWIDTH=10mil|RELIEFENTRIES=2",
        // ryueda 16.C (#1549): rules whose scopes only a query says.
        "|RULEKIND=Clearance|NAME=GndViaClear|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('GND') and IsVia|SCOPE2EXPRESSION=All|GAP=12mil",
        "|RULEKIND=PolygonConnect|NAME=GndPadsSolid|PRIORITY=2|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('GND') AND IsPad|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct",
        // gbpp's shapes (#1549): an outer polygons' clearance, and vias
        // joined to the outer polygons by their second scope.
        "|RULEKIND=Clearance|NAME=PolyClearOuter|PRIORITY=3|ENABLED=TRUE|SCOPE1EXPRESSION=InPolygon And (OnBottom Or OnTop)|SCOPE2EXPRESSION=All|GAP=10mil",
        "|RULEKIND=PolygonConnect|NAME=ViasToOuter|PRIORITY=4|ENABLED=TRUE|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=(OnBottom Or OnTop)|CONNECTSTYLE=Direct",
    ]
    .iter()
    .chain(extra)
    {
        rules.extend(0u16.to_le_bytes());
        rules.extend(rec(r));
    }
    b.stream("Rules6/Data", &rules);
    b.stream(
        "Models/Data",
        &props(&[format!(
            "|ID={{GEN-BOX}}|NAME=box_1x2x3.step|EMBED=TRUE|ROTX=0|ROTY=0|ROTZ=0|DZ=0|CHECKSUM={}",
            checksum(step) as i32
        )]),
    );
    b.stream(
        "Models/0",
        &miniz_oxide::deflate::compress_to_vec_zlib(step, 6),
    );
    b.stream(
        "ComponentBodies6/Data",
        &body(0, "|V7_LAYER=MECHANICAL1|MODELID={GEN-BOX}|MODEL.EMBED=TRUE|MODEL.2D.X=200mil|MODEL.2D.Y=200mil|MODEL.3D.ROTZ=0|MODEL.3D.DZ=0mil|OVERALLHEIGHT=20mil"),
    );
    b.build()
}

/// What the top sheet and the child carry, so each Automatic resolution
/// can be written (ryueda 22.B): sheet entries on the top's symbols and
/// ports on the child (hierarchical); ports only (flat); neither
/// (global).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Entries,
    PortsOnly,
    Neither,
}

/// Writes `<dir>/gen.PrjPcb`, `top.SchDoc`, `chan.SchDoc` and (with a
/// board) `gen.PcbDoc`; gives the project's path and the netlist.
pub fn write(dir: &Path, spec: &Spec) -> (PathBuf, BTreeSet<BTreeSet<String>>) {
    write_shaped(dir, spec, Shape::Entries)
}

/// [`write`], its sheets carrying what `shape` says. The netlist given
/// is the hierarchical one's.
pub fn write_shaped(
    dir: &Path,
    spec: &Spec,
    shape: Shape,
) -> (PathBuf, BTreeSet<BTreeSet<String>>) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("top.SchDoc"),
        top(spec.channels, shape == Shape::Entries),
    )
    .unwrap();
    std::fs::write(
        dir.join("chan.SchDoc"),
        chan(spec.parts, spec.value, shape != Shape::Neither),
    )
    .unwrap();
    let mut prj = format!(
        "[Design]\r\nVersion=1.0\r\nHierarchyMode={}\r\nChannelDesignatorFormatString=$Component_$RoomName\r\nChannelRoomLevelSeperator=_\r\n\r\n[Document1]\r\nDocumentPath=top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=chan.SchDoc\r\n",
        spec.scope
    );
    if spec.board {
        let step = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
        )
        .unwrap();
        std::fs::write(dir.join("gen.PcbDoc"), board(spec, &step)).unwrap();
        prj.push_str("\r\n[Document3]\r\nDocumentPath=gen.PcbDoc\r\n");
    }
    let p = dir.join("gen.PrjPcb");
    std::fs::write(&p, prj).unwrap();
    (p, netlist(spec))
}

/// [`write`]'s project with its board of six layers and `rules` beside
/// the fixture's (ryueda 16.J).
#[allow(dead_code)]
pub fn ruled(dir: &Path, spec: &Spec, rules: &[&str]) -> PathBuf {
    ruled_drawn(dir, spec, rules, &[])
}

/// A free track: its layer, a pin on its net, its ends and its width, in
/// Altium's units.
pub type Drawn = (u8, &'static str, [i32; 2], [i32; 2], i32);

/// [`ruled`], with tracks of the caller's.
#[allow(dead_code)]
pub fn ruled_drawn(dir: &Path, spec: &Spec, rules: &[&str], more: &[Drawn]) -> PathBuf {
    let (p, _) = write(dir, spec);
    let step = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
    )
    .unwrap();
    std::fs::write(
        dir.join("gen.PcbDoc"),
        ruled_board(spec, &step, Some(rules), more),
    )
    .unwrap();
    p
}

/// A SchDoc of `recs` with an `Additional` stream of `extra` (harness
/// records, plan 18.C).
fn schdoc_with(recs: &[String], extra: &[String]) -> Vec<u8> {
    let mut b = Builder::default();
    let head = "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0";
    let mut data = rec(&format!("{head}|Weight={}", recs.len()));
    for r in recs {
        data.extend(rec(r));
    }
    b.stream("FileHeader", &data);
    let mut data = rec(head);
    for r in extra {
        data.extend(rec(r));
    }
    b.stream("Additional", &data);
    b.build()
}

/// A resistor `des` whose pin 1's tip is at (x, 0), pin 2's at (x + 40, 0).
fn resistor(r: &mut Vec<String>, des: &str, x: i64) {
    let i = r.len();
    r.push(format!(
        "|RECORD=1|LibReference=R|SourceLibraryName=Gen.SchLib|UniqueID={des}U|PartCount=2|CurrentPartId=1|Location.X={}|Location.Y=0",
        x + 20
    ));
    r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1|Name=1|Electrical=4", x + 10));
    r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=0|PinLength=10|PinConglomerate=0|Designator=2|Name=2|Electrical=4", x + 30));
    r.push(format!("|RECORD=14|OwnerIndex={i}|OwnerPartId=1|Location.X={}|Location.Y=-5|Corner.X={}|Corner.Y=5", x + 10, x + 30));
    r.push(format!(
        "|RECORD=34|OwnerIndex={i}|Text={des}|Name=Designator"
    ));
    r.push(format!("|RECORD=41|OwnerIndex={i}|Name=Value|Text=1k"));
}

/// A harness connector at (x, y) (its bundle point at (x, y - 50)) with
/// entries SCK (right side) and MOSI (`side`), a signal harness from
/// `from` to the bundle point.
fn connector(x: i64, y: i64, side: u8, from: [i64; 2]) -> Vec<String> {
    vec![
        format!(
            "|RECORD=218|LocationCount=2|X1={}|Y1={}|X2={x}|Y2={}",
            from[0],
            from[1],
            y - 50
        ),
        format!(
            "|RECORD=215|Location.X={x}|Location.Y={y}|XSize=40|YSize=100|PrimaryConnectionPosition=50"
        ),
        "|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name=SCK|Side=1|DistanceFromTop=2"
            .into(),
        format!(
            "|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name=MOSI|Side={side}|DistanceFromTop=4"
        ),
    ]
}

/// Writes `<dir>/harness.PrjPcb`, `top.SchDoc` and `child.SchDoc` (plan
/// 18.C): the child's harness port `SPI` to a connector of entries SCK
/// and MOSI wired to R1 and R2, the top's harness sheet entry `SPI` to a
/// connector of the same entries wired to R5 and R6. With `file`, the
/// child has no connector (its harness runs from the port to a nested
/// nothing) and `spi.Harness` (`SPI=SCK,MOSI`) gives the type, listed in
/// the project as titan lists its own. Gives the project's path.
pub fn harnessed(dir: &Path, file: bool) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let mut child: Vec<String> = vec![
        "|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into(),
        "|RECORD=18|Location.X=0|Location.Y=100|Width=50|Name=SPI|HarnessType=SPI".into(),
        "|RECORD=27|LocationCount=2|X1=120|Y1=130|X2=120|Y2=0".into(),
        "|RECORD=27|LocationCount=3|X1=80|Y1=110|X2=60|Y2=110|X3=60|Y3=0".into(),
    ];
    resistor(&mut child, "R1", 120);
    resistor(&mut child, "R2", 60);
    let mut extra = connector(80, 150, 0, [50, 100]);
    if file {
        extra.truncate(1);
    }
    std::fs::write(dir.join("child.SchDoc"), schdoc_with(&child, &extra)).unwrap();
    let mut top: Vec<String> = vec![
        "|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into(),
        "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
        "|RECORD=32|OwnerIndex=1|Text=S1".into(),
        "|RECORD=33|OwnerIndex=1|Text=child.SchDoc".into(),
        "|RECORD=16|OwnerIndex=1|Name=SPI|Side=1|DistanceFromTop=1|HarnessType=SPI".into(),
        "|RECORD=27|LocationCount=3|X1=140|Y1=520|X2=300|Y2=520|X3=300|Y3=0".into(),
        "|RECORD=27|LocationCount=3|X1=140|Y1=500|X2=400|Y2=500|X3=400|Y3=0".into(),
    ];
    resistor(&mut top, "R5", 300);
    resistor(&mut top, "R6", 400);
    let extra = connector(100, 540, 1, [50, 490]);
    std::fs::write(dir.join("top.SchDoc"), schdoc_with(&top, &extra)).unwrap();
    let mut prj = "[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\n\r\n[Document1]\r\nDocumentPath=top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=child.SchDoc\r\n".to_owned();
    if file {
        std::fs::write(dir.join("spi.Harness"), "SPI=SCK,MOSI\r\n").unwrap();
        prj.push_str("\r\n[Document3]\r\nDocumentPath=spi.Harness\r\n");
    }
    let p = dir.join("harness.PrjPcb");
    std::fs::write(&p, prj).unwrap();
    p
}

/// The members of `X[a..b]`, in the order it counts.
pub fn members((name, a, b): (&str, i64, i64)) -> Vec<String> {
    let n = (a - b).abs();
    (0..=n)
        .map(|k| format!("{name}{}", if a <= b { a + k } else { a - k }))
        .collect()
}

/// Writes `<dir>/bused.PrjPcb` (ryueda 25.C, #1396): as [`harnessed`],
/// but each sheet's connector has the one entry `entry`, a range, on a
/// bus of that sheet's own label, another name: `child`'s and `top`'s,
/// each a name and its range's ends. A wire labelled with each member, in
/// the order the label counts, runs to a resistor's pin 1: the child's to
/// `R1`, `R2`…, the top's to `R11`, `R12`….
pub fn bused(dir: &Path, entry: &str, child: (&str, i64, i64), top: (&str, i64, i64)) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    // A bus from (x, y) with its label, and its members' wires down to a
    // row of resistors from `des`.
    let bus = |r: &mut Vec<String>, x: i64, y: i64, label: (&str, i64, i64), des: usize| {
        let ms = members(label);
        let far = x + 100 * (ms.len() as i64 + 1);
        r.push(format!(
            "|RECORD=26|LocationCount=2|X1={x}|Y1={y}|X2={far}|Y2={y}"
        ));
        let (n, a, b) = label;
        r.push(format!(
            "|RECORD=25|Location.X={}|Location.Y={y}|Text={n}[{a}..{b}]",
            x + 10
        ));
        for (k, m) in ms.iter().enumerate() {
            let at = x + 100 * (k as i64 + 1);
            r.push(format!(
                "|RECORD=37|Location.X={}|Location.Y={y}|Corner.X={at}|Corner.Y={}",
                at - 10,
                y - 10
            ));
            r.push(format!(
                "|RECORD=27|LocationCount=2|X1={at}|Y1={}|X2={at}|Y2=0",
                y - 10
            ));
            r.push(format!("|RECORD=25|Location.X={at}|Location.Y=50|Text={m}"));
            resistor(r, &format!("R{}", des + k), at);
        }
    };
    let connector = |x, y, from| {
        let mut c = connector(x, y, 1, from);
        c.truncate(2);
        c.push(format!(
            "|RECORD=216|OwnerIndex=1|OwnerIndexAdditionalList=T|Name={entry}|Side=1|DistanceFromTop=2"
        ));
        c
    };
    let mut c: Vec<String> = vec![
        "|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into(),
        "|RECORD=18|Location.X=0|Location.Y=100|Width=50|Name=SPI|HarnessType=SPI".into(),
    ];
    bus(&mut c, 120, 130, child, 1);
    let extra = connector(80, 150, [50, 100]);
    std::fs::write(dir.join("child.SchDoc"), schdoc_with(&c, &extra)).unwrap();
    let mut t: Vec<String> = vec![
        "|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into(),
        "|RECORD=15|Location.X=0|Location.Y=500|XSize=50|YSize=50|UniqueID=S1".into(),
        "|RECORD=32|OwnerIndex=1|Text=S1".into(),
        "|RECORD=33|OwnerIndex=1|Text=child.SchDoc".into(),
        "|RECORD=16|OwnerIndex=1|Name=SPI|Side=1|DistanceFromTop=1|HarnessType=SPI".into(),
    ];
    bus(&mut t, 140, 520, top, 11);
    let extra = connector(100, 540, [50, 490]);
    std::fs::write(dir.join("top.SchDoc"), schdoc_with(&t, &extra)).unwrap();
    let p = dir.join("bused.PrjPcb");
    std::fs::write(&p, "[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\n\r\n[Document1]\r\nDocumentPath=top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=child.SchDoc\r\n").unwrap();
    p
}

/// Writes `<dir>/split.PrjPcb` (ryueda 25.C, #1396): `U1`, a part of two
/// units drawn on two sheets as titan's FPGA is, its first (pins 1 and 2,
/// ID `UMAIN`) on `main.SchDoc` with `R1` on pin 2, its second (pins 3
/// and 4, ID `UPWR`) on `power.SchDoc` with `R2` on pin 4; the top's
/// sheet symbols are `SMAIN` and `SPWR`. The board places all three and
/// names U1 by `uid` (its `SOURCEUNIQUEID`), R1 at `r1_x` mil.
pub fn split(dir: &Path, uid: &str, r1_x: i64) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    // A unit of U1 at x 100, a wire from its second pin to a resistor.
    let sheet = |unit: i64, id: &str, res: &str| {
        let mut r: Vec<String> = vec!["|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into()];
        let i = r.len();
        r.push(format!(
            "|RECORD=1|LibReference=U|SourceLibraryName=Gen.SchLib|UniqueID={id}|PartCount=3|CurrentPartId={unit}|Location.X=120|Location.Y=0"
        ));
        for u in 1..=2 {
            let (a, b) = (2 * u - 1, 2 * u);
            r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId={u}|Location.X=110|Location.Y=0|PinLength=10|PinConglomerate=2|Designator={a}|Name={a}|Electrical=4"));
            r.push(format!("|RECORD=2|OwnerIndex={i}|OwnerPartId={u}|Location.X=130|Location.Y=0|PinLength=10|PinConglomerate=0|Designator={b}|Name={b}|Electrical=4"));
            r.push(format!("|RECORD=14|OwnerIndex={i}|OwnerPartId={u}|Location.X=110|Location.Y=-5|Corner.X=130|Corner.Y=5"));
        }
        r.push(format!("|RECORD=34|OwnerIndex={i}|Text=U1|Name=Designator"));
        r.push(format!("|RECORD=41|OwnerIndex={i}|Name=Value|Text=FPGA"));
        r.push("|RECORD=27|LocationCount=2|X1=140|Y1=0|X2=200|Y2=0".into());
        resistor(&mut r, res, 200);
        schdoc(&r)
    };
    std::fs::write(dir.join("main.SchDoc"), sheet(1, "UMAIN", "R1")).unwrap();
    std::fs::write(dir.join("power.SchDoc"), sheet(2, "UPWR", "R2")).unwrap();
    let mut t: Vec<String> = vec!["|RECORD=31|SheetStyle=1|FontIdCount=1|Size1=10".into()];
    for (x, id, file) in [(0, "SMAIN", "main"), (200, "SPWR", "power")] {
        let i = t.len();
        t.push(format!(
            "|RECORD=15|Location.X={x}|Location.Y=500|XSize=50|YSize=50|UniqueID={id}"
        ));
        t.push(format!("|RECORD=32|OwnerIndex={i}|Text={file}"));
        t.push(format!("|RECORD=33|OwnerIndex={i}|Text={file}.SchDoc"));
    }
    std::fs::write(dir.join("top.SchDoc"), schdoc(&t)).unwrap();
    let mil = |v: i64| (v * 10_000) as i32;
    let mut b = Builder::default();
    b.stream(
        "Board6/Data",
        &props(&["|LAYER1NEXT=32|LAYER1DIELHEIGHT=50mil|LAYER1COPTHICK=1.4mil|LAYER32COPTHICK=1.4mil|KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1=1000mil|VY1=0mil|KIND2=0|VX2=1000mil|VY2=600mil|KIND3=0|VX3=0mil|VY3=600mil".into()]),
    );
    b.stream(
        "Nets6/Data",
        &props(&["|NAME=NETR1_1".into(), "|NAME=NETR2_1".into()]),
    );
    let (mut comps, mut pads, mut texts) = (Vec::new(), Vec::new(), Vec::new());
    let no = 0xFFFF;
    // Its designator, ID, footprint, place in mil and pads' nets.
    type Part<'a> = (&'a str, &'a str, &'a str, i64, i64, &'a [u16]);
    let list: [Part; 3] = [
        ("U1", uid, "QFN4", 200, 300, &[no, 0, no, 1]),
        ("R1", "\\SMAIN\\R1U", "R0402", r1_x, 300, &[0, no]),
        ("R2", "\\SPWR\\R2U", "R0402", 700, 300, &[1, no]),
    ];
    for (ci, (des, uid, pattern, x, y, nets)) in list.into_iter().enumerate() {
        let ci = ci as u16;
        comps.push(format!(
            "|PATTERN={pattern}|SOURCEDESIGNATOR={des}|SOURCEUNIQUEID={uid}|SOURCEHIERARCHICALPATH=Top|X={x}mil|Y={y}mil|ROTATION= 0.00000000000000E+0000|LAYER=TOP|NAMEON=TRUE|HEIGHT=20mil"
        ));
        for (k, &net) in nets.iter().enumerate() {
            let at = [mil(x - 20 + 40 * k as i64), mil(y)];
            pads.extend(pad(&format!("{}", k + 1), at, ci, net));
        }
        texts.extend(designator(ci, [mil(x - 20), mil(y + 40)], des));
    }
    b.stream("Components6/Data", &props(&comps));
    b.stream("Pads6/Data", &pads);
    b.stream("Texts6/Data", &texts);
    std::fs::write(dir.join("split.PcbDoc"), b.build()).unwrap();
    let mut prj = "[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\n".to_owned();
    for (i, f) in ["top.SchDoc", "main.SchDoc", "power.SchDoc", "split.PcbDoc"]
        .iter()
        .enumerate()
    {
        prj.push_str(&format!("\r\n[Document{}]\r\nDocumentPath={f}\r\n", i + 1));
    }
    let p = dir.join("split.PrjPcb");
    std::fs::write(&p, prj).unwrap();
    p
}
