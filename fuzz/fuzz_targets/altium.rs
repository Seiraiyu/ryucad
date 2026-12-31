//! Altium libraries from bytes (ryueda 11.C): the bytes as a whole
//! `.SchLib`, `.PcbLib` and `.IntLib`, and the bytes as one stream (a
//! component's `Data`, a footprint's `Data`, `Library/Data`, a model, an
//! IntLib entry) inside a valid file built by ryu-cfb's writer, so the
//! record readers are reached. Each read gives a value or a typed fault,
//! and every component and footprint read is mapped. Any panic is a bug.
//!
//! Projects (ryueda 11.D): the bytes as a whole SchDoc or PcbDoc, as one
//! stream of the fixture project's (`FileHeader`, `Additional`,
//! `Board6/Data`, `Pads6/Data`, `Rules6/Data`, `Polygons6/Data`,
//! `WideStrings6/Data`, `Models/0`, `Components6/Data`), or as its
//! PrjPcb's text: read alone,
//! then swapped into the fixture project (`tests/data/altium/project`, the
//! generator's) and the project read whole.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_cfb::testing::Builder;
use ryueda::altium::units::Rounding;
use ryueda::altium::{intlib, pcb, pcblib, prjpcb, project, sch, schlib};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FIXTURE: [(&str, &[u8]); 4] = [
    (
        "gen.PrjPcb",
        include_bytes!("../../crates/ryueda/tests/data/altium/project/gen.PrjPcb"),
    ),
    (
        "top.SchDoc",
        include_bytes!("../../crates/ryueda/tests/data/altium/project/top.SchDoc"),
    ),
    (
        "chan.SchDoc",
        include_bytes!("../../crates/ryueda/tests/data/altium/project/chan.SchDoc"),
    ),
    (
        "gen.PcbDoc",
        include_bytes!("../../crates/ryueda/tests/data/altium/project/gen.PcbDoc"),
    ),
];

/// The fixture project written once, in a folder of this process's.
fn project_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("ryueda-fuzz-altium-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (name, bytes) in FIXTURE {
            std::fs::write(d.join(name), bytes).unwrap();
        }
        d
    })
}

/// The fixture project read with `name` holding `bytes`, then put back.
fn project_with(name: &str, bytes: &[u8]) {
    let dir = project_dir();
    std::fs::write(dir.join(name), bytes).unwrap();
    let _ = project::read(&dir.join("gen.PrjPcb"), &ryu_session::job::Job::default());
    let original = FIXTURE.iter().find(|f| f.0 == name).unwrap().1;
    std::fs::write(dir.join(name), original).unwrap();
}

/// A fixture file with its stream `path` replaced by `bytes` (or added).
fn with_stream(file: &[u8], path: &str, bytes: &[u8]) -> Vec<u8> {
    let c = ryu_cfb::Cfb::parse(file).unwrap();
    let mut b = Builder::default();
    let mut done = false;
    for (p, _) in c.walk() {
        if p == path {
            b.stream(path, bytes);
            done = true;
        } else if let Ok(s) = c.stream(&p) {
            b.stream(&p, &s);
        }
    }
    if !done {
        b.stream(path, bytes);
    }
    b.build()
}

/// Rules of the kinds and scopes the bytes choose (ryueda 16.J): each a
/// kind, a scope of words, and a value, as `Rules6/Data` records.
fn rules(bytes: &[u8]) -> Vec<u8> {
    const KINDS: [&str; 24] = [
        "Clearance", "Width", "RoutingVias", "DiffPairsRouting", "ComponentClearance",
        "PolygonConnect", "RoutingTopology", "RoutingPriority", "RoutingLayers", "LayerPairs",
        "RoutingCorners", "FanoutControl", "SMDNeckDown", "Length", "MatchedLengths", "ReturnPath",
        "Height", "FabricationTestpoint", "AssemblyTestPointUsage", "RoomDefinition",
        "NetAntennae", "ShortCircuit", "SolderMaskExpansion", "Unheard",
    ];
    const WORDS: [&str; 24] = [
        "All", "InNet('GND')", "InNet('*')", "InNetClass('PWR')", "InComponent('R1')",
        "InComponentClass('A')", "OnLayer('Top Layer')", "OnTop", "OnMid", "IsVia", "IsPad",
        "InPolygon", "InRoom('R')", "InDifferentialPair('D')", "HasFootprint('F')", "And", "Or",
        "Not", "(", ")", "ObjectKind = 'Via'", "ViaSize", "<= 21", "'",
    ];
    const VALUES: [&str; 8] = ["0", "1", "-1mil", "6mil", "1e30mil", "TRUE", "Tmm:0-Tr:1;", ""];
    let mut out = Vec::new();
    for c in bytes.chunks(8).take(64) {
        let b = |i: usize| usize::from(c.get(i).copied().unwrap_or(0));
        let scope = |at: usize| {
            [WORDS[b(at) % 24], WORDS[b(at + 1) % 24], WORDS[(b(at) + b(at + 1)) % 24]].join(" ")
        };
        let v = VALUES[b(6) % 8];
        let mut r = format!(
            "|RULEKIND={}|NAME=R{}|PRIORITY={}|ENABLED=TRUE|SCOPE1EXPRESSION={}|SCOPE2EXPRESSION={}",
            KINDS[b(0) % 24], b(1), b(1) % 4, scope(2), scope(4)
        );
        for key in [
            "GAP", "PREFEREDWIDTH", "WIDTH", "HOLEWIDTH", "MAXLIMIT", "MINLIMIT", "TOLERANCE",
            "TOPOLOGY", "ROUTINGPRIORITY", "PERCENT", "EXPANSION", "OBJECTCLEARANCES", "ALLOWED",
            "CORNERSTYLE", "FANOUTSTYLE", "MAXHEIGHT", "X1", "Y1", "KIND0", "VX0", "VY0",
        ] {
            r.push_str(&format!("|{key}={v}"));
        }
        out.extend(0u16.to_le_bytes());
        out.extend(text(r.as_bytes()));
    }
    out
}

fn exercise_project(which: u8, rest: &[u8]) {
    const SCH: [&str; 2] = ["FileHeader", "Additional"];
    const PCB: [&str; 7] = [
        "Board6/Data",
        "Pads6/Data",
        "Rules6/Data",
        "Polygons6/Data",
        "WideStrings6/Data",
        "Models/0",
        "Components6/Data",
    ];
    match which % 13 {
        0 => {
            if let Ok(d) = sch::read(rest) {
                let _ = sch::parts(&d);
            }
            project_with("chan.SchDoc", rest);
        }
        1 => {
            let _ = pcb::read(rest);
            project_with("gen.PcbDoc", rest);
        }
        k @ 2..=3 => {
            let f = with_stream(FIXTURE[2].1, SCH[usize::from(k - 2)], rest);
            if let Ok(d) = sch::read(&f) {
                let _ = sch::parts(&d);
            }
            project_with("chan.SchDoc", &f);
        }
        k @ 4..=10 => {
            let f = with_stream(FIXTURE[3].1, PCB[usize::from(k - 4)], rest);
            let _ = pcb::read(&f);
            project_with("gen.PcbDoc", &f);
        }
        11 => {
            let f = with_stream(FIXTURE[3].1, "Rules6/Data", &rules(rest));
            project_with("gen.PcbDoc", &f);
        }
        _ => {
            let _ = prjpcb::read(Path::new("gen.PrjPcb"), rest);
            project_with("gen.PrjPcb", rest);
        }
    }
}

fn text(b: &[u8]) -> Vec<u8> {
    let mut out = ((b.len() + 1) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out.push(0);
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

fn sch_file(data: &[u8]) -> Vec<u8> {
    let mut b = Builder::default();
    b.stream(
        "FileHeader",
        &text(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|FontIdCount=1|Size1=10|CompCount=1|LibRef0=C|AliasCount0=1|Comp0Alias0=D"),
    );
    b.stream("C/Data", data);
    b.build()
}

fn pcb_file(data: &[u8], library: Option<&[u8]>, model: Option<&[u8]>) -> Vec<u8> {
    let mut b = Builder::default();
    let mut head = vec![27, 0, 0, 0, 27];
    head.extend_from_slice(b"PCB 6.0 Binary Library File");
    b.stream("FileHeader", &head);
    let lib = library.map(<[u8]>::to_vec).unwrap_or_else(|| {
        let mut l = block(b"|KIND=x\0");
        l.extend(1u32.to_le_bytes());
        l.extend(string_block("F"));
        l
    });
    b.stream("Library/Data", &lib);
    let mut d = string_block("F");
    d.extend_from_slice(data);
    b.stream("F/Data", &d);
    b.stream("F/Parameters", &block(b"|HEIGHT=1mm\0"));
    if let Some(m) = model {
        let mut r = b"EMBED=TRUE|ID={M}|NAME=m.step".to_vec();
        r.push(0);
        let mut md = (r.len() as u32).to_le_bytes().to_vec();
        md.extend(r);
        b.stream("Library/Models/Data", &md);
        b.stream("Library/Models/0", m);
    }
    b.build()
}

fn exercise_sch(bytes: &[u8]) {
    if let Ok(l) = schlib::read(bytes) {
        for c in &l.components {
            let _ = schlib::symbol_of(c, &l.fonts, &mut Rounding::default());
        }
    }
}

fn exercise_pcb(bytes: &[u8]) {
    if let Ok(l) = pcblib::read(bytes) {
        let mech: pcblib::Mechanical = [(13, "fab".to_owned())].into();
        for f in &l.footprints {
            if let Ok((_, bodies)) = pcblib::to_footprint(
                f,
                &mech,
                &mut Rounding::default(),
                &mut pcblib::Noted::default(),
            ) {
                for b in bodies {
                    let _ = l.model_bytes(&b.model_id);
                }
            }
        }
        let _ = l.model_bytes("{M}");
    }
}

fn exercise_int(bytes: &[u8]) {
    if let Ok(l) = intlib::read(bytes) {
        for s in &l.schlibs {
            for c in &s.components {
                let _ = schlib::symbol_of(c, &s.fonts, &mut Rounding::default());
            }
        }
        for p in &l.pcblibs {
            for f in &p.footprints {
                let _ = pcblib::to_footprint(
                    f,
                    &pcblib::Mechanical::new(),
                    &mut Rounding::default(),
                    &mut pcblib::Noted::default(),
                );
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    // Libraries below 128, projects from 128.
    if which >= 128 {
        exercise_project(which - 128, rest);
        return;
    }
    match which % 7 {
        0 => exercise_sch(rest),
        1 => exercise_pcb(rest),
        2 => exercise_int(rest),
        3 => exercise_sch(&sch_file(rest)),
        4 => exercise_pcb(&pcb_file(rest, None, None)),
        5 => exercise_pcb(&pcb_file(&[], Some(rest), Some(rest))),
        _ => {
            let mut b = Builder::default();
            b.stream("SchLib/0.schlib", rest);
            let mut p = vec![0];
            p.extend(pcb_file(rest, None, None));
            b.stream("PCBLib/0.pcblib", &p);
            exercise_int(&b.build());
        }
    }
});
